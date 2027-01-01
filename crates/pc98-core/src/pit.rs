//! Intel 8253/8254 Programmable Interval Timer (PC-9800 wiring).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Ports: 0x71 (Ch0), 0x73 (Ch1), 0x75 (Ch2), 0x77 (Control).
//! Mirror ports: 0x3FD9 (Ch0), 0x3FDB (Ch1), 0x3FDD (Ch2), 0x3FDF (Control).
//! Event-driven: advances lazily on `advance_to(cpu_cycles)` and computes `next_deadline()`.

/// PC-9800 PIT input clock (~1.9968 MHz for 5/10 MHz line; 2.4576 MHz for 8 MHz line).
pub const PIT_CLOCK_HZ: u32 = 1_996_800;
/// CPU cycles per PIT tick at the standard clock (~8 MHz CPU / ~1.9968 MHz PIT ≈ 4).
pub const CPU_CYCLES_PER_PIT_TICK: u64 = 4;

#[derive(Debug, Clone)]
pub struct PitChannel {
    pub reload: u32,
    pub count: u32,
    pub latch: u16,
    pub latched: bool,
    pub mode: u8,
    pub access: u8, // 1=lo, 2=hi, 3=lo/hi
    pub read_hi: bool,
    pub write_hi: bool,
    pub write_lo_buf: u8,
    pub active: bool,
    pub output: bool,
    pub irq_fired: bool,
}

impl PitChannel {
    pub const fn new() -> Self {
        Self {
            reload: 0x10000,
            count: 0x10000,
            latch: 0,
            latched: false,
            mode: 2,
            access: 3,
            read_hi: false,
            write_hi: false,
            write_lo_buf: 0,
            active: false,
            output: true,
            irq_fired: false,
        }
    }

    fn set_reload(&mut self, val: u16) {
        let r = if val == 0 { 0x10000 } else { val as u32 };
        self.reload = r;
        self.count = r;
        self.active = true;
        self.irq_fired = false;
        self.output = self.mode != 0;
    }

    fn read_byte(&mut self) -> u8 {
        let val = if self.latched {
            self.latch
        } else {
            (self.count & 0xFFFF) as u16
        };
        match self.access {
            1 => {
                self.latched = false;
                val as u8
            }
            2 => {
                self.latched = false;
                (val >> 8) as u8
            }
            _ => {
                if !self.read_hi {
                    self.read_hi = true;
                    val as u8
                } else {
                    self.read_hi = false;
                    self.latched = false;
                    (val >> 8) as u8
                }
            }
        }
    }

    fn write_byte(&mut self, val: u8) {
        match self.access {
            1 => self.set_reload(val as u16),
            2 => self.set_reload((val as u16) << 8),
            _ => {
                if !self.write_hi {
                    self.write_lo_buf = val;
                    self.write_hi = true;
                } else {
                    self.write_hi = false;
                    let full = (self.write_lo_buf as u16) | ((val as u16) << 8);
                    self.set_reload(full);
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct Pit {
    pub channels: [PitChannel; 3],
    last_cycle: u64,
    rem_cycles: u64,
    cycles_per_tick: u64,
}

impl Default for Pit {
    fn default() -> Self {
        Self::new()
    }
}

impl Pit {
    pub const fn new() -> Self {
        Self {
            channels: [PitChannel::new(), PitChannel::new(), PitChannel::new()],
            last_cycle: 0,
            rem_cycles: 0,
            cycles_per_tick: CPU_CYCLES_PER_PIT_TICK,
        }
    }

    /// CPU cycles that currently make up one PIT tick (4 = ~8 MHz CPU).
    #[inline(always)]
    pub fn cycles_per_tick(&self) -> u64 {
        self.cycles_per_tick
    }

    /// Change the CPU clock without disturbing PIT time. Call `advance_to(now)` first.
    pub fn set_cycles_per_tick(&mut self, n: u64) {
        self.rem_cycles = self.rem_cycles * n / self.cycles_per_tick;
        self.cycles_per_tick = n;
    }

    pub fn read_port(&mut self, port: u16) -> u8 {
        match port {
            0x71 | 0x3FD9 => self.channels[0].read_byte(),
            0x73 | 0x3FDB => self.channels[1].read_byte(),
            0x75 | 0x3FDD => self.channels[2].read_byte(),
            _ => 0xFF,
        }
    }

    pub fn write_port(&mut self, port: u16, val: u8) {
        match port {
            0x71 | 0x3FD9 => self.channels[0].write_byte(val),
            0x73 | 0x3FDB => self.channels[1].write_byte(val),
            0x75 | 0x3FDD => self.channels[2].write_byte(val),
            0x77 | 0x3FDF => {
                let ch_idx = ((val >> 6) & 3) as usize;
                if ch_idx == 3 {
                    return; // read-back command not needed yet
                }
                let access = (val >> 4) & 3;
                let ch = &mut self.channels[ch_idx];
                if access == 0 {
                    // Counter latch command
                    if !ch.latched {
                        ch.latch = (ch.count & 0xFFFF) as u16;
                        ch.latched = true;
                        ch.read_hi = false;
                    }
                } else {
                    ch.access = access;
                    ch.mode = (val >> 1) & 7;
                    if ch.mode >= 6 {
                        ch.mode -= 4;
                    }
                    ch.read_hi = false;
                    ch.write_hi = false;
                    ch.latched = false;
                    ch.active = false;
                    ch.irq_fired = false;
                    ch.output = ch.mode != 0;
                }
            }
            _ => {}
        }
    }

    /// Advance timer state to `cpu_cycles`. Returns `true` if Ch0 fired IRQ0.
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn advance_to(&mut self, cpu_cycles: u64) -> bool {
        if cpu_cycles <= self.last_cycle {
            return false;
        }
        let elapsed = cpu_cycles - self.last_cycle + self.rem_cycles;
        self.last_cycle = cpu_cycles;
        // 32-bit division: a single instruction on the ESP32-S3, and `elapsed` is a slice length.
        let (ticks, rem) = match u32::try_from(elapsed) {
            Ok(e) => {
                let n = self.cycles_per_tick as u32;
                ((e / n) as u64, (e % n) as u64)
            }
            Err(_) => (elapsed / self.cycles_per_tick, elapsed % self.cycles_per_tick),
        };
        self.rem_cycles = rem;
        if ticks == 0 {
            return false;
        }

        let mut fired_irq0 = false;
        for (idx, ch) in self.channels.iter_mut().enumerate() {
            if !ch.active {
                continue;
            }
            let reload = ch.reload.max(1) as u64;
            let count = ch.count as u64;
            if ticks >= count {
                if idx == 0 {
                    match ch.mode {
                        0 => {
                            if !ch.irq_fired {
                                ch.irq_fired = true;
                                ch.output = true;
                                fired_irq0 = true;
                            }
                            let left = (ticks - count) % 0x10000;
                            ch.count = (0x10000 - left) as u32;
                        }
                        2 | 3 => {
                            fired_irq0 = true;
                            ch.output = true;
                            let left = (ticks - count) % reload;
                            ch.count = (reload - left) as u32;
                        }
                        _ => {
                            let left = (ticks - count) % reload;
                            ch.count = (reload - left) as u32;
                        }
                    }
                } else {
                    let left = (ticks - count) % reload;
                    ch.count = (reload - left) as u32;
                }
            } else {
                ch.count = (count - ticks) as u32;
            }
        }
        fired_irq0
    }

    /// Return current reload divisor for Channel 1 (BEEP tone generator).
    #[inline(always)]
    pub fn ch1_reload(&self) -> u32 {
        self.channels[1].reload
    }

    /// Return the next CPU cycle count when Ch0 could raise IRQ0.
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn next_deadline(&self) -> u64 {
        let ch0 = &self.channels[0];
        if !ch0.active || (ch0.mode == 0 && ch0.irq_fired) {
            return u64::MAX;
        }
        let ticks_left = ch0.count.max(1) as u64;
        let cycles_left = ticks_left
            .saturating_mul(self.cycles_per_tick)
            .saturating_sub(self.rem_cycles);
        self.last_cycle.saturating_add(cycles_left.max(1))
    }
}
