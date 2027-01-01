//! Host interface traits (mirroring `esp32-x68k` design).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use alloc::vec;

use crate::machine::Machine;
use crate::render;

/// Receives rendered scanlines (RGB565).
pub trait Display {
    fn begin_frame(&mut self, width: u32, height: u32);
    fn wants_line(&self, _y: u32) -> bool {
        true
    }
    fn line(&mut self, y: u32, pixels: &[u16]);
    fn end_frame(&mut self);
}

/// Receives signed 16-bit interleaved stereo PCM samples (Step 3+).
pub trait AudioOut {
    fn samples(&mut self, data: &[i16]);
}

/// A keyboard event (scan code + pressed state).
#[derive(Clone, Copy, Debug)]
pub struct KeyEvent {
    pub code: u8,
    pub pressed: bool,
}

/// Supplies host input events (Step 3+).
pub trait Input {
    fn poll(&mut self) -> Option<KeyEvent>;
}

/// Present the full 640x400 PC-98 screen line-by-line to `display`.
pub fn present(m: &Machine, display: &mut dyn Display) {
    let w = render::SCREEN_W;
    let h = render::SCREEN_H;
    display.begin_frame(w, h);
    let mut line = vec![0u16; w as usize];
    for y in 0..h {
        if display.wants_line(y) {
            render::render_line(&m.bus, y, &mut line);
            display.line(y, &line);
        }
    }
    display.end_frame();
}
