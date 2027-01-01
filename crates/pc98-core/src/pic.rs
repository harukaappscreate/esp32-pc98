//! Dual Intel 8259A Programmable Interrupt Controller (PC-9800 wiring).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Master ports: 0x00 (cmd/status), 0x02 (data/IMR). Vector base default: 0x08.
//! Slave  ports: 0x08 (cmd/status), 0x0A (data/IMR). Vector base default: 0x10.
//! Cascade: Slave INT feeds Master IRQ7 on PC-9801! Wait: on PC-9801/9821
//! Slave PIC cascades into **Master IRQ7** (INT3). We support standard
//! cascade line via ICW3 so any PC-98 configuration works cleanly.

#[derive(Debug, Clone)]
pub struct Pic8259 {
    pub irr: u8,
    pub isr: u8,
    pub imr: u8,
    pub icw_step: u8,
    pub icw1: u8,
    pub vector_base: u8,
    pub icw3: u8,
    pub icw4: u8,
    pub read_isr: bool,
    pub auto_eoi: bool,
    pub special_mask: bool,
}

impl Pic8259 {
    pub const fn new(default_base: u8) -> Self {
        Self {
            irr: 0,
            isr: 0,
            imr: 0xFF,
            icw_step: 0,
            icw1: 0,
            vector_base: default_base,
            icw3: 0,
            icw4: 0,
            read_isr: false,
            auto_eoi: false,
            special_mask: false,
        }
    }

    pub fn read_cmd(&self) -> u8 {
        if self.read_isr {
            self.isr
        } else {
            self.irr
        }
    }

    pub fn read_data(&self) -> u8 {
        self.imr
    }

    pub fn write_cmd(&mut self, val: u8) {
        if (val & 0x10) != 0 {
            // ICW1
            self.icw1 = val;
            self.icw_step = 1;
            self.imr = 0;
            self.isr = 0;
            self.irr = 0;
            self.read_isr = false;
            self.auto_eoi = false;
            self.special_mask = false;
        } else if (val & 0x08) == 0 {
            // OCW2
            let eoi_cmd = (val >> 5) & 7;
            let level = val & 7;
            match eoi_cmd {
                1 => {
                    // Non-specific EOI: clear highest-priority ISR bit.
                    if self.isr != 0 {
                        let bit = self.isr.trailing_zeros();
                        self.isr &= !(1u8 << bit);
                    }
                }
                3 => {
                    // Specific EOI
                    self.isr &= !(1u8 << level);
                }
                _ => {}
            }
        } else {
            // OCW3
            if (val & 0x02) != 0 {
                self.read_isr = (val & 0x01) != 0;
            }
            if (val & 0x40) != 0 {
                self.special_mask = (val & 0x20) != 0;
            }
        }
    }

    pub fn write_data(&mut self, val: u8) {
        match self.icw_step {
            1 => {
                // ICW2: interrupt vector base (low 3 bits ignored)
                self.vector_base = val & 0xF8;
                if (self.icw1 & 0x02) == 0 {
                    self.icw_step = 2; // cascade mode -> expect ICW3
                } else if (self.icw1 & 0x01) != 0 {
                    self.icw_step = 3; // single mode, ICW4 needed
                } else {
                    self.icw_step = 0;
                }
            }
            2 => {
                // ICW3
                self.icw3 = val;
                if (self.icw1 & 0x01) != 0 {
                    self.icw_step = 3;
                } else {
                    self.icw_step = 0;
                }
            }
            3 => {
                // ICW4
                self.icw4 = val;
                self.auto_eoi = (val & 0x02) != 0;
                self.icw_step = 0;
            }
            _ => {
                // OCW1: IMR
                self.imr = val;
            }
        }
    }

    #[inline(always)]
    pub fn raise(&mut self, line: u8) {
        if line < 8 {
            self.irr |= 1u8 << line;
        }
    }

    #[inline(always)]
    pub fn lower(&mut self, line: u8) {
        if line < 8 {
            self.irr &= !(1u8 << line);
        }
    }

    /// Return the highest-priority pending unmasked line if it outranks `isr`.
    pub fn pending_line(&self) -> Option<u8> {
        let active = self.irr & !self.imr;
        if active == 0 {
            return None;
        }
        let highest_req = active.trailing_zeros() as u8;
        if self.isr != 0 && !self.special_mask {
            let highest_isr = self.isr.trailing_zeros() as u8;
            if highest_isr <= highest_req {
                return None;
            }
        }
        Some(highest_req)
    }

    pub fn ack_line(&mut self, line: u8) -> u8 {
        let mask = 1u8 << line;
        self.irr &= !mask;
        if !self.auto_eoi {
            self.isr |= mask;
        }
        self.vector_base.wrapping_add(line)
    }
}

/// Master + Slave 8259A pair (PC-9800 default: cascade on Master line 7).
#[derive(Debug, Clone)]
pub struct PicPair {
    pub master: Pic8259,
    pub slave: Pic8259,
}

impl Default for PicPair {
    fn default() -> Self {
        Self::new()
    }
}

impl PicPair {
    pub const fn new() -> Self {
        let mut master = Pic8259::new(0x08);
        let mut slave = Pic8259::new(0x10);
        // PC-9800 defaults: slave cascades on Master IRQ7 (bit 7).
        master.icw3 = 0x80;
        slave.icw3 = 0x07;
        Self { master, slave }
    }

    #[inline(always)]
    pub fn cascade_line(&self) -> u8 {
        if self.master.icw3 != 0 {
            self.master.icw3.trailing_zeros() as u8
        } else {
            7
        }
    }

    pub fn raise_irq(&mut self, irq: u8) {
        if irq < 8 {
            self.master.raise(irq);
        } else if irq < 16 {
            self.slave.raise(irq - 8);
            self.sync_cascade();
        }
    }

    pub fn lower_irq(&mut self, irq: u8) {
        if irq < 8 {
            self.master.lower(irq);
        } else if irq < 16 {
            self.slave.lower(irq - 8);
            self.sync_cascade();
        }
    }

    fn sync_cascade(&mut self) {
        let casc = self.cascade_line();
        if self.slave.pending_line().is_some() {
            self.master.raise(casc);
        } else {
            self.master.lower(casc);
        }
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn poll_irq(&mut self) -> Option<u8> {
        if (self.master.irr & !self.master.imr) == 0 {
            return None;
        }
        self.sync_cascade();
        let m_line = self.master.pending_line()?;
        if m_line == self.cascade_line() {
            if let Some(s_line) = self.slave.pending_line() {
                let _ = self.master.ack_line(m_line);
                let vec = self.slave.ack_line(s_line);
                self.sync_cascade();
                return Some(vec);
            }
        }
        Some(self.master.ack_line(m_line))
    }

    pub fn read_port(&self, port: u16) -> u8 {
        match port {
            0x00 => self.master.read_cmd(),
            0x02 => self.master.read_data(),
            0x08 => self.slave.read_cmd(),
            0x0A => self.slave.read_data(),
            _ => 0xFF,
        }
    }

    pub fn write_port(&mut self, port: u16, val: u8) {
        match port {
            0x00 => self.master.write_cmd(val),
            0x02 => self.master.write_data(val),
            0x08 => self.slave.write_cmd(val),
            0x0A => self.slave.write_data(val),
            _ => {}
        }
        self.sync_cascade();
    }
}
