//! PC-9800 640x400 composited line renderer (16-color GVRAM + transparent Text VRAM).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use crate::bus::{Pc98Bus, GVRAM_PAGE_SIZE};
use crate::font::FontRom;
use crate::pegc::{PEGC_PAGE_STRIDE, PEGC_VRAM_SIZE};

pub const SCREEN_W: u32 = 640;
pub const SCREEN_H: u32 = 400;
pub const HALF_W: u32 = 320;
pub const HALF_H: u32 = 200;
pub const COLS: usize = 80;
pub const ROWS: usize = 25;
pub const CELL_H: u32 = 16;

/// Authentic PC-9800 digital 8-color GRB palette in RGB565.
/// Attribute bits: bit 7 = G, bit 6 = R, bit 5 = B.
const PALETTE_GRB_565: [u16; 8] = [
    0x0000, // 0: Black
    0x001F, // 1: Blue
    0xF800, // 2: Red
    0xF81F, // 3: Magenta
    0x07E0, // 4: Green
    0x07FF, // 5: Cyan
    0xFFE0, // 6: Yellow
    0xFFFF, // 7: White
];

#[inline(always)]
fn decode_color_rgb565(attr: u8) -> u16 {
    let g = ((attr >> 7) & 1) << 2;
    let r = ((attr >> 6) & 1) << 1;
    let b = (attr >> 5) & 1;
    PALETTE_GRB_565[(g | r | b) as usize]
}

/// Snapshot of display registers and palettes so rendering can run on Core 1
/// without holding a reference to `Pc98Bus`.
#[derive(Clone)]
pub struct RenderState {
    pub graphics_enabled: bool,
    pub analog_mode: bool,
    pub display_page: usize,
    pub frame_count: u32,
    pub palette_rgb565: [u16; 16],
    pub gvram_dirty: bool,
    pub pegc_enabled: bool,
    pub pegc_palette_rgb565: [u16; 256],
    pub gdc_display_enabled: bool,
    pub gdc_cursor_enabled: bool,
    pub gdc_cursor_blink: bool,
    pub gdc_cursor_addr: u16,
    pub gdc_cursor_start: u8,
    pub gdc_cursor_end: u8,
    pub gdc_scroll_start: u16,
    pub gdc_pitch: u8,
}

impl RenderState {
    pub fn from_bus(bus: &Pc98Bus) -> Self {
        Self {
            graphics_enabled: bus.graphics_enabled,
            analog_mode: bus.analog_mode,
            display_page: bus.display_page,
            frame_count: bus.frame_count,
            palette_rgb565: bus.palette_rgb565,
            gvram_dirty: bus.gvram_dirty,
            pegc_enabled: bus.pegc.enabled,
            pegc_palette_rgb565: bus.pegc.palette_rgb565,
            gdc_display_enabled: bus.gdc.display_enabled,
            gdc_cursor_enabled: bus.gdc.cursor_enabled,
            gdc_cursor_blink: bus.gdc.cursor_blink,
            gdc_cursor_addr: bus.gdc.cursor_addr,
            gdc_cursor_start: bus.gdc.cursor_start,
            gdc_cursor_end: bus.gdc.cursor_end,
            gdc_scroll_start: bus.gdc.scroll_start,
            gdc_pitch: bus.gdc.pitch,
        }
    }
}

/// Render a single 640-pixel scanline (RGB565) from a decoupled `RenderState` + VRAM slices.
/// Returns `true` if any visible text pixel or opaque text background was drawn on this line.
#[allow(clippy::too_many_arguments)]
pub fn render_line_from_state(
    st: &RenderState,
    tvram_char: &[u8; 0x2000],
    tvram_attr: &[u8; 0x2000],
    gvram: &[u8],
    pegc_vram: &[u8],
    font: &FontRom,
    y: u32,
    out: &mut [u16],
) -> bool {
    if y >= SCREEN_H {
        out[..SCREEN_W as usize].fill(0);
        return false;
    }

    // 1. Graphics layer: PC-9821 PEGC 256-color packed-pixel OR 4-plane 16-color GVRAM.
    if st.graphics_enabled && st.pegc_enabled && pegc_vram.len() >= PEGC_VRAM_SIZE {
        let page_base = (st.display_page & 1) * PEGC_PAGE_STRIDE;
        let row_off = page_base + (y as usize) * (SCREEN_W as usize);
        let row = &pegc_vram[row_off..row_off + SCREEN_W as usize];
        let pal = &st.pegc_palette_rgb565;
        for (x, &idx) in row.iter().enumerate() {
            out[x] = pal[idx as usize];
        }
    } else if st.graphics_enabled && !st.gvram_dirty {
        out[..SCREEN_W as usize].fill(st.palette_rgb565[0]);
    } else if st.graphics_enabled {
        let page_base = (st.display_page & 1) * GVRAM_PAGE_SIZE;
        let row_off = (y as usize) * COLS;
        let use_i = st.analog_mode;
        for byte_x in 0..COLS {
            let b = gvram[page_base + row_off + byte_x];
            let r = gvram[page_base + 0x8000 + row_off + byte_x];
            let g = gvram[page_base + 0x10000 + row_off + byte_x];
            let i = if use_i {
                gvram[page_base + 0x18000 + row_off + byte_x]
            } else {
                0
            };
            let px_base = byte_x * 8;
            for bit in 0..8 {
                let shift = 7 - bit;
                let idx = (((b >> shift) & 1)
                    | (((r >> shift) & 1) << 1)
                    | (((g >> shift) & 1) << 2)
                    | (((i >> shift) & 1) << 3)) as usize;
                out[px_base + bit] = st.palette_rgb565[idx];
            }
        }
    } else {
        out[..SCREEN_W as usize].fill(0);
    }

    // 2. Text layer overlay (transparent background except when reverse or cursor is active).
    if !st.gdc_display_enabled {
        return false;
    }

    let char_row = (y / CELL_H) as usize;
    let glyph_row = (y % CELL_H) as u8;
    let blink_on = ((st.frame_count / 16) & 1) == 0;
    let cur_blink_on = !st.gdc_cursor_blink || (((st.frame_count / 12) & 1) == 0);
    let pitch = (st.gdc_pitch as usize).max(COLS);
    let row_base = (st.gdc_scroll_start as usize).wrapping_add(char_row * pitch);
    let mut any_text = false;

    for col in 0..COLS {
        let cell_addr = (row_base + col) & 0x0FFF;
        let off = cell_addr * 2;
        let ch_lo = tvram_char[off];
        let ch_hi = tvram_char[off + 1];
        let attr = tvram_attr[off];

        let st_visible = (attr & 0x01) != 0;
        let blink = (attr & 0x02) != 0;
        let reverse = (attr & 0x04) != 0;
        let underline = (attr & 0x08) != 0;
        let vline = (attr & 0x10) != 0;
        let fg = decode_color_rgb565(attr);

        let mut bits: u8 = if !st_visible || (blink && !blink_on) {
            0x00
        } else if ch_hi == 0 {
            font.ank_row(ch_lo, glyph_row)
        } else {
            let jis_hi = (ch_lo & 0x7F).wrapping_add(0x20);
            let jis_lo = ch_hi & 0x7F;
            let right_half = (ch_lo & 0x80) != 0;
            let row16 = font.kanji_row(jis_hi, jis_lo, glyph_row);
            if right_half {
                (row16 & 0xFF) as u8
            } else {
                (row16 >> 8) as u8
            }
        };

        if underline && glyph_row == 15 {
            bits = 0xFF;
        }
        if vline {
            bits |= 0x80;
        }
        let cursor_here = st.gdc_cursor_enabled
            && cur_blink_on
            && (cell_addr as u16) == st.gdc_cursor_addr
            && glyph_row >= st.gdc_cursor_start
            && glyph_row <= st.gdc_cursor_end;
        let opaque_bg = reverse || cursor_here;
        if reverse {
            bits = !bits;
        }
        if cursor_here {
            bits = !bits;
        }

        if bits == 0 && !opaque_bg {
            continue;
        }

        any_text = true;
        let px_base = col * 8;
        for bit in 0..8 {
            let on = (bits & (0x80 >> bit)) != 0;
            if on {
                out[px_base + bit] = fg;
            } else if opaque_bg {
                out[px_base + bit] = 0x0000;
            }
        }
    }
    any_text
}

/// Render a single 640-pixel scanline (RGB565) with 16-color graphics + text overlay.
pub fn render_line(bus: &Pc98Bus, y: u32, out: &mut [u16]) {
    let st = RenderState::from_bus(bus);
    let _ = render_line_from_state(
        &st,
        &bus.tvram_char,
        &bus.tvram_attr,
        &bus.gvram,
        &bus.pegc.vram,
        &bus.font,
        y,
        out,
    );
}

#[inline(always)]
fn avg4_rgb565(a: u16, b: u16, c: u16, d: u16) -> u16 {
    let r = (((a >> 11) & 0x1F) + ((b >> 11) & 0x1F) + ((c >> 11) & 0x1F) + ((d >> 11) & 0x1F) + 2) >> 2;
    let g = (((a >> 5) & 0x3F) + ((b >> 5) & 0x3F) + ((c >> 5) & 0x3F) + ((d >> 5) & 0x3F) + 2) >> 2;
    let bl = ((a & 0x1F) + (b & 0x1F) + (c & 0x1F) + (d & 0x1F) + 2) >> 2;
    ((r & 0x1F) << 11) | ((g & 0x3F) << 5) | (bl & 0x1F)
}

/// Render a 320-pixel scanline (RGB565) from a decoupled `RenderState` + VRAM slices.
#[allow(clippy::too_many_arguments)]
pub fn render_line_half_from_state(
    st: &RenderState,
    tvram_char: &[u8; 0x2000],
    tvram_attr: &[u8; 0x2000],
    gvram: &[u8],
    pegc_vram: &[u8],
    font: &FontRom,
    y_half: u32,
    out: &mut [u16],
    fast_pegc: bool,
) {
    if fast_pegc
        && st.graphics_enabled
        && st.pegc_enabled
        && pegc_vram.len() >= PEGC_VRAM_SIZE
        && !st.gdc_display_enabled
    {
        let y = y_half * 2;
        if y < SCREEN_H {
            let page_base = (st.display_page & 1) * PEGC_PAGE_STRIDE;
            let row_off = page_base + (y as usize) * (SCREEN_W as usize);
            let row = &pegc_vram[row_off..row_off + SCREEN_W as usize];
            let pal = &st.pegc_palette_rgb565;
            for x in 0..HALF_W as usize {
                out[x] = pal[row[x * 2] as usize];
            }
            return;
        }
    }

    let mut line0 = [0u16; SCREEN_W as usize];
    let mut line1 = [0u16; SCREEN_W as usize];
    let any0 = render_line_from_state(st, tvram_char, tvram_attr, gvram, pegc_vram, font, y_half * 2, &mut line0);
    let any1 = render_line_from_state(st, tvram_char, tvram_attr, gvram, pegc_vram, font, y_half * 2 + 1, &mut line1);
    if !any0 && !any1 && !st.pegc_enabled && (!st.graphics_enabled || !st.gvram_dirty) {
        let fill = if st.graphics_enabled { st.palette_rgb565[0] } else { 0 };
        out[..HALF_W as usize].fill(fill);
        return;
    }
    for x in 0..HALF_W as usize {
        let sx = x * 2;
        out[x] = avg4_rgb565(line0[sx], line0[sx + 1], line1[sx], line1[sx + 1]);
    }
}

/// Render a 320-pixel scanline (RGB565) by averaging a 2x2 block from the 640x400 image.
pub fn render_line_half(bus: &Pc98Bus, y_half: u32, out: &mut [u16]) {
    let st = RenderState::from_bus(bus);
    render_line_half_from_state(
        &st,
        &bus.tvram_char,
        &bus.tvram_attr,
        &bus.gvram,
        &bus.pegc.vram,
        &bus.font,
        y_half,
        out,
        false,
    );
}

/// Fast 320-pixel scanline sampler for real-time LCD output on ESP32-S3.
/// Avoids 2x2 averaging and extra PSRAM reads in pure PEGC 256-color mode.
pub fn render_line_half_fast(bus: &Pc98Bus, y_half: u32, out: &mut [u16]) {
    let st = RenderState::from_bus(bus);
    render_line_half_from_state(
        &st,
        &bus.tvram_char,
        &bus.tvram_attr,
        &bus.gvram,
        &bus.pegc.vram,
        &bus.font,
        y_half,
        out,
        true,
    );
}

/// Scrape all 25 rows of PC-98 Text VRAM as printable ASCII strings (for debugging/CLI).
pub fn scrape_text_lines(bus: &Pc98Bus) -> alloc::vec::Vec<alloc::string::String> {
    let mut lines = alloc::vec::Vec::with_capacity(ROWS);
    let pitch = (bus.gdc.pitch as usize).max(COLS);
    for row in 0..ROWS {
        let mut s = alloc::string::String::with_capacity(COLS);
        let row_base = (bus.gdc.scroll_start as usize).wrapping_add(row * pitch);
        for col in 0..COLS {
            let cell = (row_base + col) & 0x0FFF;
            let off = cell * 2;
            let lo = bus.tvram_char[off];
            let hi = bus.tvram_char[off + 1];
            if hi == 0 {
                if (0x20..=0x7E).contains(&lo) {
                    s.push(lo as char);
                } else {
                    s.push(' ');
                }
            } else {
                // Non-ASCII kanji half-cell placeholder
                s.push(if (lo & 0x80) == 0 { '#' } else { ' ' });
            }
        }
        lines.push(s);
    }
    lines
}
