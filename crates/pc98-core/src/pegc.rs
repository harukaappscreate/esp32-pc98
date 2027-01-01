//! Clean-room NEC PC-9821 PEGC 256-color packed-pixel graphics controller.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Supports:
//! - Mode FF2 (`0x6A`) unlock (`0x07`/`0x06`), 256-color mode (`0x21`/`0x20`),
//!   and linear framebuffer toggle (`0x69`/`0x68`).
//! - Lazy 512 KB VRAM allocation (`2` pages × `256 KB` stride for `640×400×8bpp`)
//!   so text / Linux / 16-color sessions pay 0 bytes of PSRAM.
//! - Banked 32 KB windows at `0xA8000` (bank 0) and `0xB0000` (bank 1),
//!   controlled via MMIO `0xE0004` / `0xE0006`.
//! - Linear framebuffer window at `0xF000_0000..0xF008_0000`.
//! - Full 256-entry 8-bit GRB palette (`0xA8` index, `0xAA` G, `0xAC` R, `0xAE` B).

use alloc::vec;
use alloc::vec::Vec;

pub const PEGC_LFB_BASE: u32 = 0xF000_0000;
pub const PEGC_PAGE_STRIDE: usize = 0x4_0000; // 256 KB per 640x400 8bpp page
pub const PEGC_VRAM_SIZE: usize = 2 * PEGC_PAGE_STRIDE; // 512 KB total
pub const PEGC_BANK_SIZE: usize = 0x8000; // 32 KB bank window

const DEFAULT_16_GRB: [[u8; 3]; 16] = [
    [0, 0, 0],
    [0, 0, 170],
    [0, 170, 0],
    [0, 170, 170],
    [170, 0, 0],
    [170, 0, 170],
    [170, 170, 0],
    [170, 170, 170],
    [85, 85, 85],
    [0, 0, 255],
    [0, 255, 0],
    [0, 255, 255],
    [255, 0, 0],
    [255, 0, 255],
    [255, 255, 0],
    [255, 255, 255],
];

#[inline(always)]
pub fn rgb888_to_rgb565(r: u8, g: u8, b: u8) -> u16 {
    (((r as u16) & 0xF8) << 8) | (((g as u16) & 0xFC) << 3) | ((b as u16) >> 3)
}

#[repr(C)]
pub struct Pegc {
    pub vram: Vec<u8>,
    pub enabled: bool,
    pub lfb_enabled: bool,
    pub mode_ff2_unlock: bool,
    pub packed_mode: bool,
    pub palette_index: u8,
    pub bank: [u16; 2],
    pub palette_grb: [[u8; 3]; 256],
    pub palette_rgb565: [u16; 256],
}

impl Default for Pegc {
    fn default() -> Self {
        Self::new()
    }
}

impl Pegc {
    pub fn new() -> Self {
        let mut palette_grb = [[0u8; 3]; 256];
        let mut palette_rgb565 = [0u16; 256];

        // 0..16: Standard PC-98 16 colors
        for (i, &[g, r, b]) in DEFAULT_16_GRB.iter().enumerate() {
            palette_grb[i] = [g, r, b];
            palette_rgb565[i] = rgb888_to_rgb565(r, g, b);
        }

        // 16..232: 6x6x6 RGB color cube
        let levels = [0u8, 51, 102, 153, 204, 255];
        let mut idx = 16usize;
        for &r in &levels {
            for &g in &levels {
                for &b in &levels {
                    palette_grb[idx] = [g, r, b];
                    palette_rgb565[idx] = rgb888_to_rgb565(r, g, b);
                    idx += 1;
                }
            }
        }

        // 232..256: 24-step grayscale ramp
        for s in 0..24u8 {
            let v = 8 + s * 10;
            palette_grb[232 + s as usize] = [v, v, v];
            palette_rgb565[232 + s as usize] = rgb888_to_rgb565(v, v, v);
        }

        Self {
            mode_ff2_unlock: false,
            enabled: false,
            lfb_enabled: false,
            packed_mode: true,
            bank: [0, 1],
            palette_grb,
            palette_rgb565,
            palette_index: 0,
            vram: Vec::new(), // Lazily allocated on first enable
        }
    }

    pub fn ensure_vram(&mut self) {
        if self.vram.is_empty() {
            self.vram = vec![0u8; PEGC_VRAM_SIZE];
        }
    }

    /// Handle PC-9821 PEGC Mode FF2 (`0x6A`) commands.
    /// Returns `true` if `val` was consumed by PEGC, `false` to fall back to 16-color Mode FF2.
    pub fn write_mode_ff2(&mut self, val: u8) -> bool {
        match val {
            0x06 => {
                self.mode_ff2_unlock = false;
                true
            }
            0x07 => {
                self.mode_ff2_unlock = true;
                true
            }
            0x20 if self.mode_ff2_unlock => {
                self.enabled = false;
                true
            }
            0x21 if self.mode_ff2_unlock => {
                self.ensure_vram();
                self.enabled = true;
                self.packed_mode = true;
                true
            }
            0x68 if self.mode_ff2_unlock => {
                self.lfb_enabled = false;
                true
            }
            0x69 if self.mode_ff2_unlock => {
                self.ensure_vram();
                self.lfb_enabled = true;
                true
            }
            _ => false,
        }
    }

    #[inline(always)]
    pub fn set_palette_channel(&mut self, channel: usize, val8: u8) {
        let i = self.palette_index as usize;
        self.palette_grb[i][channel] = val8;
        let [g, r, b] = self.palette_grb[i];
        self.palette_rgb565[i] = rgb888_to_rgb565(r, g, b);
    }

    #[inline(always)]
    pub fn get_palette_channel(&self, channel: usize) -> u8 {
        self.palette_grb[self.palette_index as usize][channel]
    }

    /// Read PEGC MMIO register relative to `0xE0000`.
    pub fn read_mmio(&self, off: usize) -> u8 {
        match off {
            0x004 => (self.bank[0] & 0xFF) as u8,
            0x005 => (self.bank[0] >> 8) as u8,
            0x006 => (self.bank[1] & 0xFF) as u8,
            0x007 => (self.bank[1] >> 8) as u8,
            0x100 => if self.packed_mode { 0x00 } else { 0x01 },
            0x102 => if self.lfb_enabled { 0x01 } else { 0x00 },
            _ => 0x00,
        }
    }

    /// Write PEGC MMIO register relative to `0xE0000`.
    pub fn write_mmio(&mut self, off: usize, val: u8) {
        match off {
            0x004 => self.bank[0] = (self.bank[0] & 0xFF00) | (val as u16),
            0x005 => self.bank[0] = (self.bank[0] & 0x00FF) | (((val as u16) & 0x0F) << 8),
            0x006 => self.bank[1] = (self.bank[1] & 0xFF00) | (val as u16),
            0x007 => self.bank[1] = (self.bank[1] & 0x00FF) | (((val as u16) & 0x0F) << 8),
            0x100 => self.packed_mode = (val & 0x01) == 0,
            0x102 => {
                let en = (val & 0x01) != 0;
                if en {
                    self.ensure_vram();
                }
                self.lfb_enabled = en;
            }
            _ => {}
        }
    }

    #[inline(always)]
    pub fn read_bank(&self, slot: usize, off: usize) -> u8 {
        if self.vram.is_empty() || off >= PEGC_BANK_SIZE {
            return 0xFF;
        }
        let bank_idx = (self.bank[slot & 1] & 0x0F) as usize;
        let addr = bank_idx * PEGC_BANK_SIZE + off;
        if addr < self.vram.len() { self.vram[addr] } else { 0xFF }
    }

    #[inline(always)]
    pub fn write_bank(&mut self, slot: usize, off: usize, val: u8) {
        if self.vram.is_empty() || off >= PEGC_BANK_SIZE {
            return;
        }
        let bank_idx = (self.bank[slot & 1] & 0x0F) as usize;
        let addr = bank_idx * PEGC_BANK_SIZE + off;
        if addr < self.vram.len() {
            self.vram[addr] = val;
        }
    }

    #[inline(always)]
    pub fn read_lfb(&self, off: usize) -> u8 {
        self.vram.get(off).copied().unwrap_or(0xFF)
    }

    #[inline(always)]
    pub fn write_lfb(&mut self, off: usize, val: u8) {
        if let Some(slot) = self.vram.get_mut(off) {
            *slot = val;
        }
    }
}
