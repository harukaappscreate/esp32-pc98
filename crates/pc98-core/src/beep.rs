//! PC-9801 8253 Ch1 + 8255 PPI Port C BEEP square-wave synthesizer.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use alloc::vec::Vec;

pub const SAMPLE_RATE: u32 = 32_000;
pub const PIT_CLOCK_HZ: u32 = 1_996_800;
/// Stereo sample frames per 56.4 Hz PC-98 video frame (`32_000 / 56.4 ≈ 567`).
pub const SAMPLES_PER_FRAME: usize = 567;

#[derive(Debug, Clone)]
pub struct BeepSynth {
    pub enabled: bool,
    pub reload: u32,
    phase: u64,
    high: bool,
    pub amplitude: i16,
}

impl Default for BeepSynth {
    fn default() -> Self {
        Self::new()
    }
}

impl BeepSynth {
    pub const fn new() -> Self {
        Self {
            enabled: false,
            reload: 998, // ~2000 Hz default ("ピ")
            phase: 0,
            high: false,
            amplitude: 5000,
        }
    }

    /// Render interleaved stereo frames directly into `stereo` (zero allocation).
    pub fn render_into(&mut self, stereo: &mut [i16]) {
        let frames = stereo.len() / 2;
        if !self.enabled || self.reload == 0 {
            stereo.fill(0);
            return;
        }
        let step = (PIT_CLOCK_HZ as u64) * 2;
        let period_acc = (self.reload as u64) * (SAMPLE_RATE as u64);
        if self.phase >= period_acc.saturating_mul(4) {
            self.phase %= period_acc;
        }
        let amp = self.amplitude;
        for i in 0..frames {
            self.phase += step;
            while self.phase >= period_acc {
                self.phase -= period_acc;
                self.high = !self.high;
            }
            let s = if self.high { amp } else { -amp };
            stereo[i * 2] = s;
            stereo[i * 2 + 1] = s;
        }
    }

    /// Append `sample_count` stereo frames (`sample_count * 2` `i16` values).
    pub fn render_samples(&mut self, sample_count: usize, out_stereo: &mut Vec<i16>) {
        let start = out_stereo.len();
        out_stereo.resize(start + sample_count * 2, 0);
        self.render_into(&mut out_stereo[start..]);
    }
}
