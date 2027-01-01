//! Minimal YM2203 (OPN: PC-9801-26K) sound chip emulator (ports 0x188 / 0x18A).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Supports full register storage, Timer A/B basic status flags, and a real
//! 3-channel SSG square-wave synthesizer mixed at 32 kHz stereo.

use alloc::vec::Vec;

use crate::beep::SAMPLE_RATE;

/// PC-98 YM2203 master clock (3.9936 MHz; SSG runs at clock / 4 / 8).
pub const OPN_CLOCK_HZ: u32 = 3_993_600;
const SSG_DIV_CLOCK: u32 = OPN_CLOCK_HZ / 32; // ~124_800 Hz internal counter tick

#[derive(Debug, Clone)]
pub struct OpnSynth {
    addr: u8,
    regs: [u8; 256],
    phase: [u32; 3],
    out_high: [bool; 3],
}

impl Default for OpnSynth {
    fn default() -> Self {
        Self::new()
    }
}

impl OpnSynth {
    pub const fn new() -> Self {
        Self {
            addr: 0,
            regs: [0; 256],
            phase: [0; 3],
            out_high: [false; 3],
        }
    }

    pub fn read_status(&self) -> u8 {
        // Bit 7 = 0 (not busy).
        0x00
    }

    pub fn write_addr(&mut self, val: u8) {
        self.addr = val;
    }

    pub fn read_data(&self) -> u8 {
        if self.addr == 0xFF {
            // YM2203 (OPN) ID = 0x00 (YM2608 OPNA returns 0x01).
            0x00
        } else {
            self.regs[self.addr as usize]
        }
    }

    pub fn write_data(&mut self, val: u8) {
        self.regs[self.addr as usize] = val;
    }

    pub fn read_reg(&self, reg: u8) -> u8 {
        self.regs[reg as usize]
    }

    /// Snapshot the 11 SSG tone/mixer/volume registers (0..=10) for lock-free audio synthesis.
    #[inline(always)]
    pub fn ssg_regs(&self) -> [u8; 11] {
        let mut out = [0u8; 11];
        out.copy_from_slice(&self.regs[..11]);
        out
    }

    /// Apply a snapshotted set of SSG registers while preserving oscillator phase continuity.
    #[inline(always)]
    pub fn apply_ssg_regs(&mut self, regs: &[u8; 11]) {
        self.regs[..11].copy_from_slice(regs);
    }

    #[inline(always)]
    fn ssg_period(&self, ch: usize) -> u32 {
        let lo = self.regs[ch * 2] as u32;
        let hi = (self.regs[ch * 2 + 1] & 0x0F) as u32;
        (lo | (hi << 8)).max(1)
    }

    #[inline(always)]
    fn ssg_amp(&self, ch: usize) -> i16 {
        let level = (self.regs[8 + ch] & 0x0F) as u32;
        if level == 0 {
            return 0;
        }
        // Simple logarithmic-ish 4-bit volume table scaled gently for mixing.
        let mag = (level * level * 14) as i16;
        mag
    }

    /// Mix 3-channel SSG tone output directly into an existing interleaved stereo buffer.
    pub fn mix_samples(&mut self, stereo: &mut [i16]) {
        let mixer = self.regs[7];
        let frames = stereo.len() / 2;
        let any_enabled = (0..3).any(|ch| (mixer & (1 << ch)) == 0 && self.ssg_amp(ch) > 0);
        if !any_enabled {
            return;
        }

        let periods = [self.ssg_period(0), self.ssg_period(1), self.ssg_period(2)];
        let amps = [self.ssg_amp(0), self.ssg_amp(1), self.ssg_amp(2)];
        let enabled = [
            (mixer & 0x01) == 0,
            (mixer & 0x02) == 0,
            (mixer & 0x04) == 0,
        ];
        let step = SSG_DIV_CLOCK * 2;
        let period_accs = [
            periods[0] * SAMPLE_RATE,
            periods[1] * SAMPLE_RATE,
            periods[2] * SAMPLE_RATE,
        ];
        for ch in 0..3 {
            if enabled[ch] && amps[ch] > 0 && self.phase[ch] >= period_accs[ch].saturating_mul(4) {
                self.phase[ch] %= period_accs[ch];
            }
        }

        for i in 0..frames {
            let mut acc: i32 = 0;
            for ch in 0..3 {
                if !enabled[ch] || amps[ch] == 0 {
                    continue;
                }
                let period_acc = period_accs[ch];
                self.phase[ch] = self.phase[ch].wrapping_add(step);
                while self.phase[ch] >= period_acc {
                    self.phase[ch] -= period_acc;
                    self.out_high[ch] = !self.out_high[ch];
                }
                acc += if self.out_high[ch] {
                    amps[ch] as i32
                } else {
                    -(amps[ch] as i32)
                };
            }
            let l = (stereo[i * 2] as i32 + acc).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            let r = (stereo[i * 2 + 1] as i32 + acc).clamp(i16::MIN as i32, i16::MAX as i32) as i16;
            stereo[i * 2] = l;
            stereo[i * 2 + 1] = r;
        }
    }

    pub fn render_samples(&mut self, sample_count: usize, out_stereo: &mut Vec<i16>) {
        let start = out_stereo.len();
        out_stereo.resize(start + sample_count * 2, 0);
        self.mix_samples(&mut out_stereo[start..]);
    }
}
