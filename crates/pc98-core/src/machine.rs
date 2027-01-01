//! High-level PC-9800 machine runner.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use alloc::vec::Vec;
use i386::Cpu;

use crate::beep::SAMPLES_PER_FRAME;
use crate::bios::{ascii_to_pc98_scancode, build_hle_bios_rom};
use crate::bus::{Pc98Bus, DEFAULT_EXT_RAM_5MB, DEFAULT_RAM_SIZE};
use crate::demo_rom::{build_hello_pc98_rom, build_pegc_demo_rom, build_step3_demo_rom};
use crate::fdd::FloppyDisk;
use crate::ide::IdeDisk;
use crate::pit::CPU_CYCLES_PER_PIT_TICK;

/// Approximate CPU cycles per 56.4 Hz PC-98 frame (at ~8 MHz baseline).
pub const CYCLES_PER_FRAME: u64 = 140_000;
/// Active display portion of the frame before the VSYNC pulse window.
pub const ACTIVE_CYCLES_PER_FRAME: u64 = 128_000;

pub struct Machine {
    pub cpu: Cpu,
    pub bus: Pc98Bus,
}

impl Machine {
    pub fn new(ram_size: usize, rom: Vec<u8>) -> Self {
        Self::new_with_ext_ram(ram_size, 0, rom)
    }

    pub fn new_with_ext_ram(ram_size: usize, ext_ram_size: usize, rom: Vec<u8>) -> Self {
        let mut cpu = Cpu::new();
        cpu.reset();
        let bus = Pc98Bus::new_with_ext_ram(ram_size, ext_ram_size, rom);
        Self { cpu, bus }
    }

    /// Step 5 clean-room i386 machine with 5 MiB total RAM (640 KB conv + 4.5 MB ext).
    pub fn new_386_5mb(rom: Vec<u8>) -> Self {
        Self::new_with_ext_ram(DEFAULT_RAM_SIZE, DEFAULT_EXT_RAM_5MB, rom)
    }

    /// Step 2 clean-room text demo ("Hello PC-98!").
    pub fn new_hello_demo() -> Self {
        Self::new(DEFAULT_RAM_SIZE, build_hello_pc98_rom())
    }

    /// Step 3 clean-room demo (16-color GVRAM + GRCG + 8251 KB + "ピポッ！" BEEP).
    pub fn new_step3_demo() -> Self {
        Self::new(DEFAULT_RAM_SIZE, build_step3_demo_rom())
    }

    /// Step 4 clean-room HLE BIOS machine (boots from FDD0 via `INT 1Bh`).
    pub fn new_hle_bios() -> Self {
        Self::new(DEFAULT_RAM_SIZE, build_hle_bios_rom())
    }

    /// Step 6b clean-room PC-9821 PEGC 256-color demo (`640x400` LFB @ `0xF000_0000`).
    pub fn new_pegc_demo() -> Self {
        Self::new(DEFAULT_RAM_SIZE, build_pegc_demo_rom())
    }

    /// Insert a floppy disk image into drive `unit` (0..=3).
    pub fn insert_floppy(&mut self, unit: usize, disk: FloppyDisk) {
        self.bus.fdd.insert(unit, disk);
    }

    /// Attach an IDE HDD image to drive `unit` (0..=1).
    pub fn insert_hdd(&mut self, unit: usize, disk: IdeDisk) {
        self.bus.ide.insert(unit, disk);
    }

    /// Inject a PC-98 keyboard scan code event (raises Master PIC IRQ1).
    pub fn key(&mut self, code: u8, pressed: bool) {
        if self.bus.kb.push_key(code, pressed) {
            self.bus.pic.raise_irq(1);
        }
    }

    /// Inject an ASCII character press/release using PC-98 scan codes (with SHIFT if needed).
    pub fn type_ascii(&mut self, ch: char) {
        if let Some((scan, shift)) = ascii_to_pc98_scancode(ch) {
            if shift {
                self.key(0x70, true);
            }
            self.key(scan, true);
            self.key(scan, false);
            if shift {
                self.key(0x70, false);
            }
        }
    }

    /// Borrow interleaved 16-bit stereo PCM audio generated so far without allocating.
    #[inline(always)]
    pub fn audio_samples(&self) -> &[i16] {
        &self.bus.audio_buf
    }

    /// Clear buffered PCM audio while retaining the allocated capacity.
    #[inline(always)]
    pub fn clear_audio(&mut self) {
        self.bus.audio_buf.clear();
    }

    /// Drain interleaved 16-bit stereo PCM audio generated so far.
    pub fn drain_audio(&mut self) -> Vec<i16> {
        core::mem::take(&mut self.bus.audio_buf)
    }

    /// Run a clean-room PC-98 style memory check and authentic "ピポッ！" chime
    /// (8253 PIT Ch1: ~2000 Hz -> ~1000 Hz, 48 frames ≈ 0.85 s at 56.4 Hz).
    /// Invokes `on_frame` after each rendered POST frame so callers can push LCD/audio live.
    pub fn run_pipo_post(&mut self, mut on_frame: impl FnMut(&mut Self)) {
        use core::fmt::Write as _;
        use i386::Bus;

        let saved_gfx = self.bus.graphics_enabled;
        let saved_pegc = self.bus.pegc.enabled;
        let saved_cur = self.bus.gdc.cursor_enabled;

        self.bus.gdc.display_enabled = true;
        self.bus.gdc.cursor_enabled = false;
        self.bus.graphics_enabled = false;
        self.bus.pegc.enabled = false;

        // Clear TVRAM to spaces with white attribute (0xE1).
        for cell in 0..2000 {
            self.bus.write_tvram_char_u16(cell, b' ' as u16);
            let off = cell * 2;
            self.bus.tvram_attr[off] = 0xE1;
            self.bus.tvram_attr[off + 1] = 0;
        }

        let ext_kb = self.bus.ext_ram.len() / 1024;
        let mut line = alloc::string::String::with_capacity(40);

        for f in 0..48usize {
            line.clear();
            if f < 18 {
                let conv = (((f + 1) * 640) / 18).min(640);
                let _ = write!(line, "MEMORY {:3}KB", conv);
            } else if ext_kb > 0 && f < 30 {
                let ext = (((f - 17) * ext_kb) / 12).min(ext_kb);
                if f >= 29 {
                    let _ = write!(line, "MEMORY 640KB + {}KB OK", ext_kb);
                } else {
                    let _ = write!(line, "MEMORY 640KB + {}KB", ext);
                }
            } else if ext_kb > 0 {
                let _ = write!(line, "MEMORY 640KB + {}KB OK", ext_kb);
            } else {
                let _ = write!(line, "MEMORY 640KB OK");
            }

            // Write row 0 starting at col 0.
            for col in 0..40 {
                let ch = line.as_bytes().get(col).copied().unwrap_or(b' ');
                self.bus.write_tvram_char_u16(col, ch as u16);
                self.bus.tvram_attr[col * 2] = 0xE1;
            }

            // Authentic PC-98 "ピポッ！" via 8253 PIT Ch1 (1.9968 MHz / reload) + PPI Port C bit 3.
            if f == 30 {
                self.bus.io_write_u8(0x77, 0x76); // Ch1 mode 3 square wave
                self.bus.io_write_u8(0x73, (998 & 0xFF) as u8);
                self.bus.io_write_u8(0x73, (998 >> 8) as u8); // ~2000.8 Hz ("ピ")
                self.bus.io_write_u8(0x37, 0x06); // BEEP ON
            } else if f == 36 {
                self.bus.io_write_u8(0x77, 0x76);
                self.bus.io_write_u8(0x73, (1997 & 0xFF) as u8);
                self.bus.io_write_u8(0x73, (1997 >> 8) as u8); // ~1000.0 Hz ("ポッ")
            } else if f == 42 {
                self.bus.io_write_u8(0x37, 0x07); // BEEP OFF
            }

            self.bus.beep.render_samples(SAMPLES_PER_FRAME, &mut self.bus.audio_buf);
            self.bus.frame_count = self.bus.frame_count.wrapping_add(1);
            on_frame(self);
        }

        // Ensure BEEP is off and restore display state cleanly.
        self.bus.io_write_u8(0x37, 0x07);
        self.bus.graphics_enabled = saved_gfx;
        self.bus.pegc.enabled = saved_pegc;
        self.bus.gdc.cursor_enabled = saved_cur;
    }

    /// Set the guest CPU clock in steps of ~2 MHz (4 = the standard ~8 MHz). Video frames, the PIT,
    /// and sound keep real time; the guest just gets more CPU cycles in each frame.
    pub fn set_clock_steps(&mut self, steps: u32) {
        let steps = steps.max(1) as u64;
        if steps != self.bus.pit.cycles_per_tick() {
            if self.bus.pit.advance_to(self.cpu.cycles) {
                self.bus.pic.raise_irq(0);
            }
            self.bus.pit.set_cycles_per_tick(steps);
        }
    }

    /// Execute CPU and peripherals for one 56.4 Hz video frame (active display + VSYNC).
    pub fn run_frame_cpu(&mut self) {
        let steps = self.bus.pit.cycles_per_tick();
        let frame_start = self.cpu.cycles;

        // Active display region (VSYNC = 0). Keep IRQ2 latched until the CPU acknowledges it
        // or re-arms port 0x64 (real 8259A edge-triggered behavior).
        self.bus.gdc.vsync_active = false;
        let active_end = frame_start.saturating_add(ACTIVE_CYCLES_PER_FRAME / CPU_CYCLES_PER_PIT_TICK * steps);
        self.bus.set_frame_deadline(active_end);
        while self.cpu.cycles < active_end {
            if self.cpu.run(&mut self.bus, active_end - self.cpu.cycles) == 0 {
                break;
            }
        }

        // VSYNC pulse region (VSYNC = 1, raise IRQ2 if armed).
        self.bus.gdc.vsync_active = true;
        if self.bus.vsync_irq_armed {
            self.bus.vsync_irq_armed = false;
            self.bus.pic.raise_irq(2);
        }
        let frame_end = frame_start.saturating_add(CYCLES_PER_FRAME / CPU_CYCLES_PER_PIT_TICK * steps);
        self.bus.set_frame_deadline(frame_end);
        while self.cpu.cycles < frame_end {
            if self.cpu.run(&mut self.bus, frame_end - self.cpu.cycles) == 0 {
                break;
            }
        }
    }

    /// Synthesize `sample_count` frames of BEEP + YM2203 SSG audio (32 kHz stereo)
    /// and advance the video frame counter.
    pub fn run_frame_audio_samples(&mut self, sample_count: usize) {
        if sample_count > 0 {
            let audio_start = self.bus.audio_buf.len();
            self.bus.beep.render_samples(sample_count, &mut self.bus.audio_buf);
            self.bus.opn.mix_samples(&mut self.bus.audio_buf[audio_start..]);
        }
        self.bus.gdc.vsync_active = false;
        self.bus.frame_count = self.bus.frame_count.wrapping_add(1);
    }

    /// Synthesize one frame of BEEP + YM2203 SSG audio (32 kHz stereo) and advance frame counter.
    pub fn run_frame_audio(&mut self) {
        self.run_frame_audio_samples(SAMPLES_PER_FRAME);
    }

    /// Advance video frame state without synthesizing PCM on Core 0
    /// (used when Core 1 synthesizes continuous real-time audio from register snapshots).
    pub fn advance_frame_no_audio(&mut self) {
        self.bus.gdc.vsync_active = false;
        self.bus.frame_count = self.bus.frame_count.wrapping_add(1);
    }

    /// Execute one full 56.4 Hz video frame (active display + VSYNC pulse + BEEP/OPN audio).
    pub fn run_frame(&mut self) {
        self.run_frame_cpu();
        self.run_frame_audio();
    }
}
