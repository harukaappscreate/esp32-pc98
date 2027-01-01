//! Shared USB CDC wire protocol, streaming RGB565 RLE16 video encoder,
//! audio chunk packer, and host command parser (`esp32-pc98`).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! `#![no_std]` with `alloc`, zero external dependencies.
//!
//! Wire framing (board -> browser, interleaved safely with plain text logs):
//! - Wrapped in `0x1E` (`RS`, begin) ... `0x1D` (`GS`, end).
//! - Unescaped body is `[kind, serial, payload..., sum_lo, sum_hi]` where
//!   `sum` is a 16-bit rotating sum (`sum = sum.rotate_left(1).wrapping_add(b)`).
//! - Each raw byte is XORed with `0x20`, then escaped if needed:
//!   - `< 0x20` -> `0x7D, 0x40 | b`
//!   - `0x7F`   -> `0x7D, 0x60`
//!   - `0xFF`   -> `0x7D, 0x61`
//!   - `0x7D`   -> `0x7D, 0x62`
//!
//! Chunk kinds:
//! - `b'B'`: frame header `[1u8 /* fmt */, w_lo, w_hi, h_lo, h_hi, ms_le(4)]`
//! - `b'D'`: RLE16 RGB565 pixel stream bytes
//! - `b'E'`: frame footer `[ms_le(4)]`
//! - `b'A'`: audio chunk `[first:u32 LE, ms:u32 LE, rate:u16 LE, pcm_i16_le...]`

use alloc::vec::Vec;

use crate::bus::Pc98Bus;
use crate::font::FontRom;
use crate::pegc::{PEGC_PAGE_STRIDE, PEGC_VRAM_SIZE};
use crate::render::{
    render_line, render_line_from_state, render_line_half, RenderState, COLS, HALF_H, HALF_W,
    ROWS, SCREEN_H, SCREEN_W,
};

pub const WIRE_BEGIN: u8 = 0x1E; // RS
pub const WIRE_END: u8 = 0x1D;   // GS
pub const WIRE_ESC: u8 = 0x7D;
pub const VIDEO_FORMAT_RLE16: u8 = 1;
pub const VIDEO_FORMAT_TEXT: u8 = 2;
pub const VIDEO_FORMAT_PAL8: u8 = 3;
pub const VIDEO_FORMAT_PAL8_V2: u8 = 4;

const DATA_CHUNK_FLUSH_LEN: usize = 1024;
const DATA_CHUNK_MAX_LEN: usize = 1400;

#[inline]
pub fn checksum16(bytes: &[u8]) -> u16 {
    let mut sum: u16 = 0;
    for &b in bytes {
        sum = sum.rotate_left(1).wrapping_add(b as u16);
    }
    sum
}

#[inline]
fn push_escaped(raw: u8, out: &mut Vec<u8>) {
    let x = raw ^ 0x20;
    match x {
        0x00..=0x1F => {
            out.push(WIRE_ESC);
            out.push(0x40 | x);
        }
        0x7F => {
            out.push(WIRE_ESC);
            out.push(0x60);
        }
        0xFF => {
            out.push(WIRE_ESC);
            out.push(0x61);
        }
        WIRE_ESC => {
            out.push(WIRE_ESC);
            out.push(0x62);
        }
        _ => out.push(x),
    }
}

/// Encode a single framed chunk (`0x1E ... 0x1D`) onto `out`.
pub fn encode_chunk(kind: u8, serial: u8, payload: &[u8], out: &mut Vec<u8>) {
    out.reserve(payload.len() + 16);
    out.push(WIRE_BEGIN);
    let mut sum: u16 = 0;
    for b in [kind, serial].iter().copied().chain(payload.iter().copied()) {
        sum = sum.rotate_left(1).wrapping_add(b as u16);
        push_escaped(b, out);
    }
    let cs = sum.to_le_bytes();
    push_escaped(cs[0], out);
    push_escaped(cs[1], out);
    out.push(WIRE_END);
}

/// Decode the interior bytes between `WIRE_BEGIN` (`0x1E`) and `WIRE_END` (`0x1D`).
/// Returns `Some((kind, serial, payload))` if escaping and checksum are valid.
pub fn decode_chunk(wire_body: &[u8]) -> Option<(u8, u8, Vec<u8>)> {
    let mut raw = Vec::with_capacity(wire_body.len());
    let mut i = 0;
    while i < wire_body.len() {
        let mut c = wire_body[i];
        i += 1;
        if c == WIRE_ESC {
            if i >= wire_body.len() {
                return None;
            }
            let d = wire_body[i];
            i += 1;
            c = match d {
                0x40..=0x5F => d & 0x1F,
                0x60 => 0x7F,
                0x61 => 0xFF,
                0x62 => WIRE_ESC,
                _ => return None,
            };
        }
        raw.push(c ^ 0x20);
    }
    if raw.len() < 4 {
        return None;
    }
    let body_len = raw.len() - 2;
    let expect = u16::from_le_bytes([raw[body_len], raw[body_len + 1]]);
    if checksum16(&raw[..body_len]) != expect {
        return None;
    }
    let kind = raw[0];
    let serial = raw[1];
    Some((kind, serial, raw[2..body_len].to_vec()))
}

/// Encode a scanline of RGB565 pixels using RLE16:
/// - `0..=127`: `(c + 1)` literal little-endian `u16` pixels follow
/// - `128..=255`: `(c - 128 + 2)` copies (`2..=129`) of the next little-endian `u16` pixel
pub fn encode_rle16_row(pixels: &[u16], out: &mut Vec<u8>) {
    let n = pixels.len();
    let mut i = 0;
    while i < n {
        // Count identical pixel run starting at i.
        let p = pixels[i];
        let rest = &pixels[i + 1..n.min(i + 129)];
        let run = 1 + rest.iter().position(|&q| q != p).unwrap_or(rest.len());
        if run >= 2 {
            out.push((128 + run - 2) as u8);
            out.extend_from_slice(&p.to_le_bytes());
            i += run;
            continue;
        }
        // Gather literal run until a repeated pair starts or 128 literals reached.
        // Literals stop before the next pair of equal pixels, or after 128.
        let lit_start = i;
        let tail = &pixels[i + 1..];
        let mut before = p;
        let stop = tail.iter().take(128).position(|&q| core::mem::replace(&mut before, q) == q);
        i = match stop {
            Some(k) => i + k,
            None => n.min(lit_start + 128),
        };
        let lit_len = i - lit_start;
        out.push((lit_len - 1) as u8);
        for &px in &pixels[lit_start..i] {
            out.extend_from_slice(&px.to_le_bytes());
        }
    }
}

/// Decode an RLE16 byte stream into `dst`, returning total pixels written.
pub fn decode_rle16(rle: &[u8], dst: &mut [u16]) -> Option<usize> {
    let mut src = 0usize;
    let mut out = 0usize;
    while src < rle.len() {
        let c = rle[src];
        src += 1;
        if c < 128 {
            let count = (c as usize) + 1;
            let bytes = count * 2;
            if src + bytes > rle.len() || out + count > dst.len() {
                return None;
            }
            for k in 0..count {
                dst[out + k] = u16::from_le_bytes([rle[src + k * 2], rle[src + k * 2 + 1]]);
            }
            src += bytes;
            out += count;
        } else {
            let count = (c as usize) - 128 + 2;
            if src + 2 > rle.len() || out + count > dst.len() {
                return None;
            }
            let px = u16::from_le_bytes([rle[src], rle[src + 1]]);
            src += 2;
            for slot in &mut dst[out..out + count] {
                *slot = px;
            }
            out += count;
        }
    }
    Some(out)
}

/// Encode a scanline of 8-bit palette indices using RLE8:
/// - `0..=127`: `(c + 1)` literal bytes follow
/// - `128..=255`: `(c - 128 + 2)` copies (`2..=129`) of the next byte
pub fn encode_rle8_row(pixels: &[u8], out: &mut Vec<u8>) {
    let n = pixels.len();
    let mut i = 0;
    while i < n {
        let p = pixels[i];
        let mut run = 1usize;
        while i + run < n && pixels[i + run] == p && run < 129 {
            run += 1;
        }
        if run >= 2 {
            out.push((128 + run - 2) as u8);
            out.push(p);
            i += run;
            continue;
        }
        let lit_start = i;
        i += 1;
        while i < n && (i - lit_start) < 128 {
            if i + 1 < n && pixels[i] == pixels[i + 1] {
                break;
            }
            i += 1;
        }
        let lit_len = i - lit_start;
        out.push((lit_len - 1) as u8);
        out.extend_from_slice(&pixels[lit_start..i]);
    }
}

/// Decode an RLE8 byte stream into `dst`, returning total bytes written.
pub fn decode_rle8(rle: &[u8], dst: &mut [u8]) -> Option<usize> {
    let mut src = 0usize;
    let mut out = 0usize;
    while src < rle.len() {
        let c = rle[src];
        src += 1;
        if c < 128 {
            let count = (c as usize) + 1;
            if src + count > rle.len() || out + count > dst.len() {
                return None;
            }
            dst[out..out + count].copy_from_slice(&rle[src..src + count]);
            src += count;
            out += count;
        } else {
            let count = (c as usize) - 128 + 2;
            if src >= rle.len() || out + count > dst.len() {
                return None;
            }
            let px = rle[src];
            src += 1;
            dst[out..out + count].fill(px);
            out += count;
        }
    }
    Some(out)
}

#[inline]
fn flush_stage(stage: &mut Vec<u8>, serial: &mut u8, force: bool, emit: &mut impl FnMut(u8, u8, &[u8])) {
    while stage.len() >= DATA_CHUNK_FLUSH_LEN || (force && !stage.is_empty()) {
        let take = stage.len().min(DATA_CHUNK_MAX_LEN);
        let s = *serial;
        *serial = serial.wrapping_add(1);
        emit(b'D', s, &stage[..take]);
        stage.drain(..take);
    }
}

/// Stream a razor-sharp native 640x400 ANK text frame (`VIDEO_FORMAT_TEXT`).
/// Returns `false` (emitting nothing) if any visible cell contains Kanji (`ch_hi != 0`),
/// so the caller can fall back to `encode_state_rle16_frame_chunks`.
pub fn encode_text_frame_chunks(
    st: &RenderState,
    tvram_char: &[u8; 0x2000],
    tvram_attr: &[u8; 0x2000],
    ms: u32,
    serial: &mut u8,
    emit: &mut impl FnMut(u8, u8, &[u8]),
) -> bool {
    let pitch = (st.gdc_pitch as usize).max(COLS);
    let scroll = st.gdc_scroll_start as usize;

    // Abort early if any visible cell uses Kanji.
    if st.gdc_display_enabled {
        for r in 0..ROWS {
            let row_base = scroll.wrapping_add(r * pitch);
            for c in 0..COLS {
                let cell_addr = (row_base + c) & 0x0FFF;
                let off = cell_addr * 2;
                let attr = tvram_attr[off];
                if (attr & 0x01) != 0 && tvram_char[off + 1] != 0 {
                    return false;
                }
            }
        }
    }

    let ms_bytes = ms.to_le_bytes();
    let w_bytes = (SCREEN_W as u16).to_le_bytes();
    let h_bytes = (SCREEN_H as u16).to_le_bytes();
    let header = [
        VIDEO_FORMAT_TEXT,
        w_bytes[0],
        w_bytes[1],
        h_bytes[0],
        h_bytes[1],
        ms_bytes[0],
        ms_bytes[1],
        ms_bytes[2],
        ms_bytes[3],
    ];
    let s = *serial;
    *serial = serial.wrapping_add(1);
    emit(b'B', s, &header);

    let bg = if st.graphics_enabled { st.palette_rgb565[0] } else { 0 };
    let blink_on = ((st.frame_count / 16) & 1) == 0;
    let cur_blink_on = !st.gdc_cursor_blink || (((st.frame_count / 12) & 1) == 0);
    let cur_rel = ((st.gdc_cursor_addr as usize).wrapping_sub(scroll)) & 0x0FFF;
    let cur_row = cur_rel / pitch;
    let cur_col = cur_rel % pitch;
    let cur_visible = st.gdc_display_enabled
        && st.gdc_cursor_enabled
        && cur_blink_on
        && cur_row < ROWS
        && cur_col < COLS;

    let mut flags = 0u8;
    if st.gdc_display_enabled { flags |= 1; }
    if blink_on { flags |= 2; }
    if cur_visible { flags |= 4; }

    let mut stage = Vec::with_capacity(DATA_CHUNK_MAX_LEN + 256);
    let bg_b = bg.to_le_bytes();
    stage.extend_from_slice(&[
        bg_b[0],
        bg_b[1],
        flags,
        if cur_visible { cur_col as u8 } else { 0 },
        if cur_visible { cur_row as u8 } else { 0 },
        st.gdc_cursor_start,
        st.gdc_cursor_end,
    ]);

    let mut cells = [0u16; COLS];
    for r in 0..ROWS {
        let row_base = scroll.wrapping_add(r * pitch);
        for c in 0..COLS {
            let cell_addr = (row_base + c) & 0x0FFF;
            let off = cell_addr * 2;
            cells[c] = (tvram_char[off] as u16) | ((tvram_attr[off] as u16) << 8);
        }
        encode_rle16_row(&cells, &mut stage);
        flush_stage(&mut stage, serial, false, emit);
    }
    flush_stage(&mut stage, serial, true, emit);

    let s = *serial;
    *serial = serial.wrapping_add(1);
    emit(b'E', s, &ms_bytes);
    true
}

/// Stream a razor-sharp native 640x400 256-color PEGC frame (`VIDEO_FORMAT_PAL8`).
pub fn encode_pal8_frame_chunks(
    st: &RenderState,
    pegc_vram: &[u8],
    ms: u32,
    serial: &mut u8,
    emit: &mut impl FnMut(u8, u8, &[u8]),
) {
    let ms_bytes = ms.to_le_bytes();
    let w_bytes = (SCREEN_W as u16).to_le_bytes();
    let h_bytes = (SCREEN_H as u16).to_le_bytes();
    let header = [
        VIDEO_FORMAT_PAL8,
        w_bytes[0],
        w_bytes[1],
        h_bytes[0],
        h_bytes[1],
        ms_bytes[0],
        ms_bytes[1],
        ms_bytes[2],
        ms_bytes[3],
    ];
    let s = *serial;
    *serial = serial.wrapping_add(1);
    emit(b'B', s, &header);

    let mut stage = Vec::with_capacity(DATA_CHUNK_MAX_LEN + 512);
    for &c in &st.pegc_palette_rgb565 {
        stage.extend_from_slice(&c.to_le_bytes());
    }
    flush_stage(&mut stage, serial, false, emit);

    let page_base = (st.display_page & 1) * PEGC_PAGE_STRIDE;
    if pegc_vram.len() >= PEGC_VRAM_SIZE {
        for y in 0..SCREEN_H as usize {
            let start = page_base + y * (SCREEN_W as usize);
            encode_rle8_row(&pegc_vram[start..start + SCREEN_W as usize], &mut stage);
            flush_stage(&mut stage, serial, false, emit);
        }
    }
    flush_stage(&mut stage, serial, true, emit);

    let s = *serial;
    *serial = serial.wrapping_add(1);
    emit(b'E', s, &ms_bytes);
}

/// Stream a lossless row-adaptive native 640x400 256-color PEGC frame (`VIDEO_FORMAT_PAL8_V2`).
/// Each scanline starts with a 1-byte mode tag:
/// - `0x00`: repeat previous scanline (no payload)
/// - `0x01`: full 640-byte RLE8 scanline
/// - `0x02`: 2x-horizontally-doubled 320-byte RLE8 scanline
pub fn encode_pal8v2_frame_chunks(
    st: &RenderState,
    pegc_vram: &[u8],
    ms: u32,
    serial: &mut u8,
    emit: &mut impl FnMut(u8, u8, &[u8]),
) {
    encode_pal8v2_frame_steps(st, pegc_vram, ms, serial, &mut |step| {
        if let FrameStep::Chunk(kind, serial, payload) = step {
            emit(kind, serial, payload);
        }
        true
    });
}

/// What `encode_pal8v2_frame_steps` hands to its caller.
pub enum FrameStep<'a> {
    /// Kind, serial number, payload of the next chunk.
    Chunk(u8, u8, &'a [u8]),
    /// Screen row `y` (640 color indices), about to be encoded.
    Row(usize, &'a [u8]),
}

/// `encode_pal8v2_frame_chunks` that also shows every row to `step`, so that one pass over the
/// picture can serve the LCD too. Encoding stops (and returns `false`) when a `Row` step does.
pub fn encode_pal8v2_frame_steps(
    st: &RenderState,
    pegc_vram: &[u8],
    ms: u32,
    serial: &mut u8,
    step: &mut impl FnMut(FrameStep<'_>) -> bool,
) -> bool {
    let ms_bytes = ms.to_le_bytes();
    let w_bytes = (SCREEN_W as u16).to_le_bytes();
    let h_bytes = (SCREEN_H as u16).to_le_bytes();
    let header = [
        VIDEO_FORMAT_PAL8_V2,
        w_bytes[0],
        w_bytes[1],
        h_bytes[0],
        h_bytes[1],
        ms_bytes[0],
        ms_bytes[1],
        ms_bytes[2],
        ms_bytes[3],
    ];
    let s = *serial;
    *serial = serial.wrapping_add(1);
    step(FrameStep::Chunk(b'B', s, &header));

    let mut stage = Vec::with_capacity(DATA_CHUNK_MAX_LEN + 512);
    for &c in &st.pegc_palette_rgb565 {
        stage.extend_from_slice(&c.to_le_bytes());
    }
    flush_stage(&mut stage, serial, false, &mut |k: u8, s: u8, p: &[u8]| _ = step(FrameStep::Chunk(k, s, p)));

    let page_base = (st.display_page & 1) * PEGC_PAGE_STRIDE;
    let w = SCREEN_W as usize;
    let h = SCREEN_H as usize;
    // Rows are copied to internal RAM once and then compared and halved a word at a time.
    const ROW_WORDS: usize = (SCREEN_W / 4) as usize;
    let mut half = [0u16; ROW_WORDS];
    let mut rows = [[0u32; ROW_WORDS]; 2];
    if pegc_vram.len() >= PEGC_VRAM_SIZE {
        for y in 0..h {
            let start = page_base + y * w;
            let (first, second) = rows.split_at_mut(1);
            let (cur, prev) = if (y & 1) == 0 { (&mut first[0], &second[0]) } else { (&mut second[0], &first[0]) };
            words_as_bytes_mut(cur).copy_from_slice(&pegc_vram[start..start + w]);
            if !step(FrameStep::Row(y, words_as_bytes_mut(cur))) {
                return false;
            }
            if y > 0 && cur == prev {
                stage.push(0x00);
            } else {
                let mut is_2x = true;
                for (h, &v) in half.iter_mut().zip(cur.iter()) {
                    let v = u32::from_le(v);
                    if (v ^ (v >> 8)) & 0x00FF_00FF != 0 {
                        is_2x = false;
                        break;
                    }
                    *h = ((v & 0xFF) | ((v >> 8) & 0xFF00)) as u16;
                    *h = h.to_le();
                }
                if is_2x {
                    stage.push(0x02);
                    encode_rle8_row(halves_as_bytes(&half), &mut stage);
                } else {
                    stage.push(0x01);
                    encode_rle8_row(words_as_bytes_mut(cur), &mut stage);
                }
            }
            flush_stage(&mut stage, serial, false, &mut |k: u8, s: u8, p: &[u8]| _ = step(FrameStep::Chunk(k, s, p)));
        }
    }
    flush_stage(&mut stage, serial, true, &mut |k: u8, s: u8, p: &[u8]| _ = step(FrameStep::Chunk(k, s, p)));

    let s = *serial;
    *serial = serial.wrapping_add(1);
    step(FrameStep::Chunk(b'E', s, &ms_bytes));
    true
}

fn words_as_bytes_mut(w: &mut [u32]) -> &mut [u8] {
    // SAFETY: any bit pattern is valid for both types and `u8` has no alignment requirement.
    unsafe { core::slice::from_raw_parts_mut(w.as_mut_ptr() as *mut u8, w.len() * 4) }
}

fn halves_as_bytes(w: &[u16]) -> &[u8] {
    // SAFETY: as above.
    unsafe { core::slice::from_raw_parts(w.as_ptr() as *const u8, w.len() * 2) }
}

/// Decode a `VIDEO_FORMAT_PAL8_V2` payload (after the 512-byte palette) into `dst_indices`.
pub fn decode_pal8v2(data: &[u8], w: usize, h: usize, dst_indices: &mut [u8]) -> Option<usize> {
    if data.len() < 512 || (w & 1) != 0 || dst_indices.len() < w * h {
        return None;
    }
    let mut src = 512usize;
    let mut half = alloc::vec![0u8; w / 2];
    for y in 0..h {
        if src >= data.len() {
            return None;
        }
        let mode = data[src];
        src += 1;
        let row_off = y * w;
        match mode {
            0x00 => {
                if y == 0 {
                    return None;
                }
                let prev_off = (y - 1) * w;
                dst_indices.copy_within(prev_off..prev_off + w, row_off);
            }
            0x01 => {
                let mut out = 0usize;
                while out < w {
                    if src >= data.len() {
                        return None;
                    }
                    let c = data[src];
                    src += 1;
                    if c < 128 {
                        let count = (c as usize) + 1;
                        if src + count > data.len() || out + count > w {
                            return None;
                        }
                        dst_indices[row_off + out..row_off + out + count]
                            .copy_from_slice(&data[src..src + count]);
                        src += count;
                        out += count;
                    } else {
                        let count = (c as usize) - 128 + 2;
                        if src >= data.len() || out + count > w {
                            return None;
                        }
                        let px = data[src];
                        src += 1;
                        dst_indices[row_off + out..row_off + out + count].fill(px);
                        out += count;
                    }
                }
            }
            0x02 => {
                let hw = w / 2;
                let mut out = 0usize;
                while out < hw {
                    if src >= data.len() {
                        return None;
                    }
                    let c = data[src];
                    src += 1;
                    if c < 128 {
                        let count = (c as usize) + 1;
                        if src + count > data.len() || out + count > hw {
                            return None;
                        }
                        half[out..out + count].copy_from_slice(&data[src..src + count]);
                        src += count;
                        out += count;
                    } else {
                        let count = (c as usize) - 128 + 2;
                        if src >= data.len() || out + count > hw {
                            return None;
                        }
                        let px = data[src];
                        src += 1;
                        half[out..out + count].fill(px);
                        out += count;
                    }
                }
                for (k, &px) in half.iter().enumerate() {
                    dst_indices[row_off + k * 2] = px;
                    dst_indices[row_off + k * 2 + 1] = px;
                }
            }
            _ => return None,
        }
    }
    Some(w * h)
}

/// Stream a full 640x400 RGB565 RLE16 frame directly from a decoupled `RenderState`.
#[allow(clippy::too_many_arguments)]
pub fn encode_state_rle16_frame_chunks(
    st: &RenderState,
    tvram_char: &[u8; 0x2000],
    tvram_attr: &[u8; 0x2000],
    gvram: &[u8],
    pegc_vram: &[u8],
    font: &FontRom,
    ms: u32,
    serial: &mut u8,
    emit: &mut impl FnMut(u8, u8, &[u8]),
) {
    let ms_bytes = ms.to_le_bytes();
    let w_bytes = (SCREEN_W as u16).to_le_bytes();
    let h_bytes = (SCREEN_H as u16).to_le_bytes();
    let header = [
        VIDEO_FORMAT_RLE16,
        w_bytes[0],
        w_bytes[1],
        h_bytes[0],
        h_bytes[1],
        ms_bytes[0],
        ms_bytes[1],
        ms_bytes[2],
        ms_bytes[3],
    ];
    let s = *serial;
    *serial = serial.wrapping_add(1);
    emit(b'B', s, &header);

    let mut stage = Vec::with_capacity(DATA_CHUNK_MAX_LEN + 256);
    let mut row = [0u16; SCREEN_W as usize];
    for y in 0..SCREEN_H {
        let _ = render_line_from_state(st, tvram_char, tvram_attr, gvram, pegc_vram, font, y, &mut row);
        encode_rle16_row(&row, &mut stage);
        flush_stage(&mut stage, serial, false, emit);
    }
    flush_stage(&mut stage, serial, true, emit);

    let s = *serial;
    *serial = serial.wrapping_add(1);
    emit(b'E', s, &ms_bytes);
}

/// Stream a PC-98 video frame (`320x200` live or `640x400` still) via `emit(kind, serial, payload)`.
/// Never allocates a full-frame buffer: renders and RLE16-encodes one scanline at a time.
pub fn encode_frame_chunks(
    bus: &Pc98Bus,
    full_res: bool,
    ms: u32,
    serial: &mut u8,
    emit: &mut impl FnMut(u8, u8, &[u8]),
) {
    let (w, h) = if full_res { (SCREEN_W, SCREEN_H) } else { (HALF_W, HALF_H) };
    let ms_bytes = ms.to_le_bytes();
    let w_bytes = (w as u16).to_le_bytes();
    let h_bytes = (h as u16).to_le_bytes();
    let header = [
        VIDEO_FORMAT_RLE16,
        w_bytes[0],
        w_bytes[1],
        h_bytes[0],
        h_bytes[1],
        ms_bytes[0],
        ms_bytes[1],
        ms_bytes[2],
        ms_bytes[3],
    ];
    let s = *serial;
    *serial = serial.wrapping_add(1);
    emit(b'B', s, &header);

    let mut stage = Vec::with_capacity(DATA_CHUNK_MAX_LEN + 256);
    if full_res {
        let mut row = [0u16; SCREEN_W as usize];
        for y in 0..SCREEN_H {
            render_line(bus, y, &mut row);
            encode_rle16_row(&row, &mut stage);
            while stage.len() >= DATA_CHUNK_FLUSH_LEN {
                let take = stage.len().min(DATA_CHUNK_MAX_LEN);
                let s = *serial;
                *serial = serial.wrapping_add(1);
                emit(b'D', s, &stage[..take]);
                stage.drain(..take);
            }
        }
    } else {
        let mut row = [0u16; HALF_W as usize];
        for y in 0..HALF_H {
            render_line_half(bus, y, &mut row);
            encode_rle16_row(&row, &mut stage);
            while stage.len() >= DATA_CHUNK_FLUSH_LEN {
                let take = stage.len().min(DATA_CHUNK_MAX_LEN);
                let s = *serial;
                *serial = serial.wrapping_add(1);
                emit(b'D', s, &stage[..take]);
                stage.drain(..take);
            }
        }
    }
    while !stage.is_empty() {
        let take = stage.len().min(DATA_CHUNK_MAX_LEN);
        let s = *serial;
        *serial = serial.wrapping_add(1);
        emit(b'D', s, &stage[..take]);
        stage.drain(..take);
    }

    let s = *serial;
    *serial = serial.wrapping_add(1);
    emit(b'E', s, &ms_bytes);
}

/// RLE16-encode an already-rendered RGB565 frame (`w * h`) using the same
/// `b'B'` / `b'D'` / `b'E'` wire framing as `encode_frame_chunks`.
pub fn encode_rgb565_frame_chunks(
    pixels: &[u16],
    w: u16,
    h: u16,
    ms: u32,
    serial: &mut u8,
    emit: &mut impl FnMut(u8, u8, &[u8]),
) {
    let ms_bytes = ms.to_le_bytes();
    let w_bytes = w.to_le_bytes();
    let h_bytes = h.to_le_bytes();
    let header = [
        VIDEO_FORMAT_RLE16,
        w_bytes[0],
        w_bytes[1],
        h_bytes[0],
        h_bytes[1],
        ms_bytes[0],
        ms_bytes[1],
        ms_bytes[2],
        ms_bytes[3],
    ];
    let s = *serial;
    *serial = serial.wrapping_add(1);
    emit(b'B', s, &header);

    let mut stage = Vec::with_capacity(DATA_CHUNK_MAX_LEN + 256);
    let stride = w as usize;
    for y in 0..h as usize {
        let start = y * stride;
        let end = start + stride;
        if end > pixels.len() {
            break;
        }
        encode_rle16_row(&pixels[start..end], &mut stage);
        while stage.len() >= DATA_CHUNK_FLUSH_LEN {
            let take = stage.len().min(DATA_CHUNK_MAX_LEN);
            let s = *serial;
            *serial = serial.wrapping_add(1);
            emit(b'D', s, &stage[..take]);
            stage.drain(..take);
        }
    }
    while !stage.is_empty() {
        let take = stage.len().min(DATA_CHUNK_MAX_LEN);
        let s = *serial;
        *serial = serial.wrapping_add(1);
        emit(b'D', s, &stage[..take]);
        stage.drain(..take);
    }

    let s = *serial;
    *serial = serial.wrapping_add(1);
    emit(b'E', s, &ms_bytes);
}

/// Pack interleaved stereo `i16` PCM frames into a `b'A'` chunk payload.
pub fn encode_audio_chunk(
    first_sample: u32,
    ms: u32,
    rate: u16,
    stereo_i16: &[i16],
    out_payload: &mut Vec<u8>,
) {
    out_payload.clear();
    out_payload.reserve(10 + stereo_i16.len() * 2);
    out_payload.extend_from_slice(&first_sample.to_le_bytes());
    out_payload.extend_from_slice(&ms.to_le_bytes());
    out_payload.extend_from_slice(&rate.to_le_bytes());
    for &s in stereo_i16 {
        out_payload.extend_from_slice(&s.to_le_bytes());
    }
}

/// Parsed command received from the browser over USB CDC serial.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostEvent {
    Key { code: u8, down: bool },
    Video { cmd: u8, sound: bool },
    Control(u8),
}

#[derive(Debug, Clone, Copy)]
enum ParseState {
    Idle,
    Ctrl,
    PacketKind,
    KeyHi,
    KeyLo(u8),
    KeyState(u8),
    VideoCmd,
    VideoSound(u8),
    VideoPad(u8, bool),
}

/// Streaming byte-by-byte parser for host -> board serial commands.
#[derive(Debug, Clone, Copy)]
pub struct CommandParser {
    state: ParseState,
}

impl Default for CommandParser {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

impl CommandParser {
    pub const fn new() -> Self {
        Self { state: ParseState::Idle }
    }

    pub fn feed(&mut self, b: u8) -> Option<HostEvent> {
        // Frame delimiters always reset packet state cleanly.
        if b == WIRE_BEGIN {
            self.state = ParseState::PacketKind;
            return None;
        }
        match self.state {
            ParseState::Idle => {
                if b == WIRE_END {
                    self.state = ParseState::Ctrl;
                }
                None
            }
            ParseState::Ctrl => {
                self.state = ParseState::Idle;
                Some(HostEvent::Control(b))
            }
            ParseState::PacketKind => {
                self.state = match b {
                    b'K' => ParseState::KeyHi,
                    b'V' => ParseState::VideoCmd,
                    _ => ParseState::Idle,
                };
                None
            }
            ParseState::KeyHi => {
                if let Some(hi) = hex_val(b) {
                    self.state = ParseState::KeyLo(hi);
                } else {
                    self.state = ParseState::Idle;
                }
                None
            }
            ParseState::KeyLo(hi) => {
                if let Some(lo) = hex_val(b) {
                    self.state = ParseState::KeyState((hi << 4) | lo);
                } else {
                    self.state = ParseState::Idle;
                }
                None
            }
            ParseState::KeyState(code) => {
                self.state = ParseState::Idle;
                match b {
                    b'1' => Some(HostEvent::Key { code, down: true }),
                    b'0' => Some(HostEvent::Key { code, down: false }),
                    _ => None,
                }
            }
            ParseState::VideoCmd => {
                if matches!(b, b'0'..=b'3') {
                    self.state = ParseState::VideoSound(b);
                } else {
                    self.state = ParseState::Idle;
                }
                None
            }
            ParseState::VideoSound(cmd) => {
                self.state = ParseState::VideoPad(cmd, b == b'1');
                None
            }
            ParseState::VideoPad(cmd, sound) => {
                self.state = ParseState::Idle;
                Some(HostEvent::Video { cmd, sound })
            }
        }
    }
}
