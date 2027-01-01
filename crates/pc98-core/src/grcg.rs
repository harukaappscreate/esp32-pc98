//! PC-9801 Graphic Charger (GRCG) — TDW, RMW, and TCR modes.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Ports:
//! - 0x7C (write): mode register
//!   - bit 7: CG enable (1 = GRCG active)
//!   - bit 6: MODE (0 = TDW/TCR, 1 = RMW)
//!   - bits 0..3: plane **disable** mask (0 = enabled, 1 = masked) for B, R, G, I
//! - 0x7E (write): tile registers (4 bytes sequential: B, R, G, I)

#[derive(Debug, Clone)]
pub struct Grcg {
    pub mode: u8,
    pub tiles: [u8; 4],
    tile_idx: usize,
}

impl Default for Grcg {
    fn default() -> Self {
        Self::new()
    }
}

impl Grcg {
    pub const fn new() -> Self {
        Self {
            mode: 0,
            tiles: [0; 4],
            tile_idx: 0,
        }
    }

    #[inline(always)]
    pub fn enabled(&self) -> bool {
        (self.mode & 0x80) != 0
    }

    #[inline(always)]
    pub fn is_rmw(&self) -> bool {
        (self.mode & 0x40) != 0
    }

    #[inline(always)]
    pub fn plane_enabled(&self, plane: usize) -> bool {
        (self.mode & (1u8 << plane)) == 0
    }

    pub fn write_mode(&mut self, val: u8) {
        self.mode = val;
        self.tile_idx = 0;
    }

    pub fn write_tile(&mut self, val: u8) {
        self.tiles[self.tile_idx & 3] = val;
        self.tile_idx = (self.tile_idx + 1) & 3;
    }

    /// Tile Compare Read (TCR): bit `b` is 1 iff every enabled plane equals `tiles[p]` at bit `b`.
    pub fn read(&self, gvram: &[u8], page_base: usize, off: usize) -> u8 {
        let mut match_bits = 0xFFu8;
        for p in 0..4 {
            if self.plane_enabled(p) {
                let data = gvram[page_base + p * 0x8000 + off];
                match_bits &= !(data ^ self.tiles[p]);
            }
        }
        match_bits
    }

    /// Tile Direct Write (TDW) or Read-Modify-Write (RMW).
    pub fn write(&self, gvram: &mut [u8], page_base: usize, off: usize, val: u8) {
        if self.is_rmw() {
            for p in 0..4 {
                if self.plane_enabled(p) {
                    let idx = page_base + p * 0x8000 + off;
                    let dst = gvram[idx];
                    gvram[idx] = (dst & !val) | (self.tiles[p] & val);
                }
            }
        } else {
            for p in 0..4 {
                if self.plane_enabled(p) {
                    gvram[page_base + p * 0x8000 + off] = self.tiles[p];
                }
            }
        }
    }
}
