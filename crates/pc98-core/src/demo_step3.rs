//! Clean-room x86 demo ROM for Step 3 (16-color GVRAM + GRCG + 8251 KB + "ピポッ！" BEEP).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use alloc::vec;
use alloc::vec::Vec;

use crate::bus::ROM_SIZE;

struct Asm {
    code: Vec<u8>,
}

impl Asm {
    fn new() -> Self {
        Self { code: Vec::new() }
    }
    fn pos(&self) -> usize {
        self.code.len()
    }
    fn emit(&mut self, bytes: &[u8]) {
        self.code.extend_from_slice(bytes);
    }
    fn u8(&mut self, v: u8) {
        self.code.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.code.extend_from_slice(&v.to_le_bytes());
    }
    fn mov_ax_imm(&mut self, v: u16) { self.u8(0xB8); self.u16(v); }
    fn mov_bx_imm(&mut self, v: u16) { self.u8(0xBB); self.u16(v); }
    fn mov_cx_imm(&mut self, v: u16) { self.u8(0xB9); self.u16(v); }
    fn mov_si_imm(&mut self, v: u16) { self.u8(0xBE); self.u16(v); }
    fn mov_di_imm(&mut self, v: u16) { self.u8(0xBF); self.u16(v); }
    fn mov_sp_imm(&mut self, v: u16) { self.u8(0xBC); self.u16(v); }
    fn mov_al_imm(&mut self, v: u8)  { self.u8(0xB0); self.u8(v); }
    fn mov_ds_ax(&mut self) { self.emit(&[0x8E, 0xD8]); }
    fn mov_es_ax(&mut self) { self.emit(&[0x8E, 0xC0]); }
    fn mov_ss_ax(&mut self) { self.emit(&[0x8E, 0xD0]); }
    fn out_imm(&mut self, port: u8, val: u8) {
        self.mov_al_imm(val);
        self.u8(0xE6);
        self.u8(port);
    }
    fn in_imm(&mut self, port: u8) {
        self.u8(0xE4);
        self.u8(port);
    }
    fn set_grcg_color(&mut self, color: u8, rmw: bool) {
        self.out_imm(0x7C, if rmw { 0xC0 } else { 0x80 });
        for p in 0..4u8 {
            let tile = if (color & (1 << p)) != 0 { 0xFF } else { 0x00 };
            self.out_imm(0x7E, tile);
        }
    }
    fn fill_rect_bytes(&mut self, y0: u16, y1: u16, x_byte: u16, w_bytes: u16, color: u8) {
        self.set_grcg_color(color, false);
        self.mov_ax_imm(0xA800);
        self.mov_es_ax();
        self.mov_di_imm(y0 * 80 + x_byte);
        self.mov_bx_imm(y1 - y0);
        let row_loop = self.pos();
        self.mov_cx_imm(w_bytes);
        self.emit(&[0xF3, 0xAA]); // REP STOSB (TDW ignores AL and writes tile)
        self.emit(&[0x81, 0xC7]); // ADD DI, 80 - w_bytes
        self.u16(80 - w_bytes);
        self.u8(0x4B); // DEC BX
        self.jnz_rel8_to(row_loop);
    }
    fn jz_rel8_to(&mut self, target: usize) {
        let rel = (target as isize - (self.pos() + 2) as isize) as i8;
        self.emit(&[0x74, rel as u8]);
    }
    fn jnz_rel8_to(&mut self, target: usize) {
        let rel = (target as isize - (self.pos() + 2) as isize) as i8;
        self.emit(&[0x75, rel as u8]);
    }
    fn jmp_rel16_to(&mut self, target: usize) {
        let rel = (target as isize - (self.pos() + 3) as isize) as i16;
        self.u8(0xE9);
        self.u16(rel as u16);
    }
    fn loop_to(&mut self, target: usize) {
        let rel = (target as isize - (self.pos() + 2) as isize) as i8;
        self.emit(&[0xE2, rel as u8]);
    }
    fn call_rel16_placeholder(&mut self) -> usize {
        self.u8(0xE8);
        let p = self.pos();
        self.u16(0);
        p
    }
    fn patch_rel16(&mut self, patch_pos: usize, target: usize) {
        let rel = (target as isize - (patch_pos + 2) as isize) as i16;
        self.code[patch_pos..patch_pos + 2].copy_from_slice(&rel.to_le_bytes());
    }
    fn patch_rel8(&mut self, patch_pos: usize, target: usize) {
        let rel = (target as isize - (patch_pos + 1) as isize) as i8;
        self.code[patch_pos] = rel as u8;
    }
}

fn push_ascii(data: &mut Vec<u8>, row: u8, col: u8, attr: u8, s: &str) {
    data.push(row);
    data.push(col);
    data.push(attr);
    data.push(s.len() as u8);
    data.extend_from_slice(s.as_bytes());
}

fn push_kanji_words(data: &mut Vec<u8>, row: u8, col: u8, attr: u8, jis_codes: &[u16]) {
    data.push(row);
    data.push(col);
    data.push(attr);
    data.push((jis_codes.len() * 2) as u8);
    for &jis in jis_codes {
        let jis_hi = ((jis >> 8) & 0x7F) as u8;
        let jis_lo = (jis & 0x7F) as u8;
        let tv_lo = jis_hi - 0x20;
        data.push(tv_lo);
        data.push(jis_lo);
        data.push(tv_lo | 0x80);
        data.push(jis_lo);
    }
}

/// Custom PC-98 16-color twilight/synthwave analog palette (`[G, R, B]` 0..=15).
const STEP3_PALETTE: [[u8; 3]; 16] = [
    [0, 0, 1],    // 0: Deep night navy (panels)
    [1, 1, 4],    // 1: Midnight indigo (sky/floor)
    [1, 3, 7],    // 2: Twilight blue
    [2, 5, 9],    // 3: Dusk violet
    [4, 9, 8],    // 4: Sunset magenta
    [6, 13, 5],   // 5: Coral pink
    [9, 15, 2],   // 6: Sunset orange
    [12, 15, 1],  // 7: Golden amber
    [15, 15, 6],  // 8: Bright sun yellow
    [15, 15, 15], // 9: Pure white
    [14, 2, 14],  // 10: Neon cyan
    [4, 15, 13],  // 11: Hot magenta
    [14, 2, 5],   // 12: Emerald green
    [2, 15, 3],   // 13: Crimson red
    [2, 2, 15],   // 14: Cobalt blue
    [8, 8, 10],   // 15: Slate gray
];

/// Build the 64 KB clean-room Step 3 demo ROM.
pub fn build_step3_demo_rom() -> Vec<u8> {
    let mut rom = vec![0x90u8; ROM_SIZE];
    let mut a = Asm::new();

    // ---- 0x0000: Entry point ----
    a.u8(0xFA); // CLI
    a.u8(0xFC); // CLD
    a.mov_ax_imm(0x0000);
    a.mov_ss_ax();
    a.mov_sp_imm(0x7C00);
    a.mov_es_ax();

    // Initialize Master 8259A PIC (vector base 0x08, cascade IRQ7, unmask IRQ1 keyboard).
    a.out_imm(0x00, 0x11);
    a.out_imm(0x02, 0x08);
    a.out_imm(0x02, 0x80);
    a.out_imm(0x02, 0x01);
    a.out_imm(0x02, 0xFD); // only IRQ1 enabled

    // Initialize PIT Ch1 (mode 3 square wave, lo/hi) and ensure BEEP starts muted.
    a.out_imm(0x77, 0x76);
    a.out_imm(0x37, 0x07); // Port C bit 3 = 1 (OFF)

    // Initialize state in RAM 0000:0500..0520:
    //   0500..0505: 6 ASCII frame counter digits ('0')
    //   0508..0509: u16 frame counter (0)
    //   0510: last key scan code (0xFF = none)
    //   0511: marker byte X (default 58)
    //   0512..0513: marker Y (default 244)
    a.mov_di_imm(0x0500);
    a.mov_cx_imm(6);
    a.mov_al_imm(b'0');
    a.emit(&[0xF3, 0xAA]);
    a.emit(&[0x26, 0xC7, 0x06]); a.u16(0x0508); a.u16(0);
    a.emit(&[0x26, 0xC6, 0x06]); a.u16(0x0510); a.u8(0xFF);
    a.emit(&[0x26, 0xC6, 0x06]); a.u16(0x0511); a.u8(58);
    a.emit(&[0x26, 0xC7, 0x06]); a.u16(0x0512); a.u16(244);

    // Install IRQ1 keyboard ISR at IVT vector 0x09 (0000:0024).
    let kb_isr_patch = a.pos() + 5;
    a.emit(&[0x26, 0xC7, 0x06]); a.u16(0x0024); a.u16(0);
    a.emit(&[0x26, 0xC7, 0x06]); a.u16(0x0026); a.u16(0xF000);

    // Enable Text GDC + Analog 16-color Graphics GDC.
    a.out_imm(0x62, 0x0D); // Text GDC START
    a.out_imm(0x62, 0x47); a.out_imm(0x60, 80); // PITCH 80
    a.out_imm(0x62, 0x4B); a.out_imm(0x60, 0x00); // Hide cursor on graphic demo
    a.out_imm(0x6A, 0x01); // Analog 16-color mode
    a.out_imm(0xA2, 0x0D); // Graphics GDC START
    a.out_imm(0xA4, 0x00); // display page 0
    a.out_imm(0xA6, 0x00); // access page 0

    // Load 16-color analog palette.
    for (idx, &[g, r, b]) in STEP3_PALETTE.iter().enumerate() {
        a.out_imm(0xA8, idx as u8);
        a.out_imm(0xAA, g);
        a.out_imm(0xAC, r);
        a.out_imm(0xAE, b);
    }

    // ---- Draw 640x400 16-color scene using GRCG TDW ----
    a.fill_rect_bytes(0, 54, 0, 80, 0);     // Header backdrop
    a.fill_rect_bytes(54, 56, 0, 80, 10);   // Header neon cyan line
    a.fill_rect_bytes(56, 84, 0, 80, 1);    // Twilight band 1
    a.fill_rect_bytes(84, 112, 0, 80, 2);   // Twilight band 2
    a.fill_rect_bytes(112, 140, 0, 80, 3);  // Twilight band 3
    a.fill_rect_bytes(140, 168, 0, 80, 4);  // Twilight band 4
    a.fill_rect_bytes(168, 196, 0, 80, 5);  // Twilight band 5
    a.fill_rect_bytes(196, 224, 0, 80, 6);  // Twilight band 6

    // Glowing multi-band sunset disc (centered at x=320, y=184, r=56 px).
    let cy: i32 = 184;
    let r: i32 = 56;
    let mut y = 128i32;
    while y < 224 {
        // Leave classic retro horizontal scanline gaps in the lower half of the sun.
        if y >= 184 && ((y - 184) % 8 == 0 || (y - 184) % 8 == 1) {
            y += 2;
            continue;
        }
        let dy = y - cy;
        let dx_sq = r * r - dy * dy;
        if dx_sq > 0 {
            let mut dx = 0i32;
            while (dx + 1) * (dx + 1) <= dx_sq {
                dx += 1;
            }
            let x_byte_start = ((320 - dx) / 8).max(0) as u16;
            let x_byte_end = ((320 + dx + 7) / 8).min(80) as u16;
            let color = if y < 154 { 8 } else if y < 178 { 7 } else if y < 200 { 6 } else { 5 };
            let h_end = (y + 2).min(224) as u16;
            a.fill_rect_bytes(y as u16, h_end, x_byte_start, x_byte_end - x_byte_start, color);
        }
        y += 2;
    }

    // Horizon line & perspective floor grid (y = 224..328).
    a.fill_rect_bytes(224, 227, 0, 80, 11); // Hot magenta horizon glow
    a.fill_rect_bytes(227, 328, 0, 80, 1);  // Floor navy
    for &gy in &[236u16, 248, 263, 281, 303, 326] {
        a.fill_rect_bytes(gy, gy + 2, 0, 80, 10);
    }
    // Vertical grid lines (byte-aligned neon cyan via GRCG RMW!)
    a.set_grcg_color(10, true);
    a.mov_ax_imm(0xA800);
    a.mov_es_ax();
    for &col_b in &[8u16, 16, 24, 32, 40, 48, 56, 64, 72] {
        a.mov_di_imm(227 * 80 + col_b);
        a.mov_cx_imm(101);
        a.mov_al_imm(0xC0); // 2-pixel crisp vertical stripe
        let gl = a.pos();
        a.emit(&[0x26, 0x88, 0x05]); // MOV ES:[DI], AL (RMW)
        a.emit(&[0x83, 0xC7, 80]);   // ADD DI, 80
        a.loop_to(gl);
    }

    // Footer panel + 16-color palette swatch strip (y = 328..400).
    a.fill_rect_bytes(328, 330, 0, 80, 10); // Neon cyan divider
    a.fill_rect_bytes(330, 400, 0, 80, 0);  // Footer dark panel
    for c in 0..16u16 {
        let xb = 8 + c * 4;
        a.fill_rect_bytes(334, 349, xb, 3, c as u8);
    }
    // Disable GRCG before text/normal work.
    a.out_imm(0x7C, 0x00);

    // ---- Clear Text VRAM ----
    a.mov_ax_imm(0xA000);
    a.mov_es_ax();
    a.mov_di_imm(0);
    a.mov_cx_imm(2000);
    a.mov_ax_imm(0x0020);
    a.emit(&[0xF3, 0xAB]);

    a.mov_ax_imm(0xA200);
    a.mov_es_ax();
    a.mov_di_imm(0);
    a.mov_cx_imm(2000);
    a.mov_ax_imm(0x00E1);
    a.emit(&[0xF3, 0xAB]);

    // Draw ASCII + Kanji text overlay.
    a.mov_ax_imm(0xF000);
    a.mov_ds_ax();
    let ascii_tbl_patch = a.pos() + 1;
    a.mov_si_imm(0);
    let draw_ascii_call = a.call_rel16_placeholder();
    let kanji_tbl_patch = a.pos() + 1;
    a.mov_si_imm(0);
    let draw_kanji_call = a.call_rel16_placeholder();

    // Enable hardware interrupts for 8251 keyboard IRQ1!
    a.u8(0xFB); // STI

    // ---- Main VSYNC loop ----
    let main_loop = a.pos();
    let wait_low = a.pos();
    a.in_imm(0x60);
    a.emit(&[0x24, 0x20]);
    a.jnz_rel8_to(wait_low);
    let wait_high = a.pos();
    a.in_imm(0x60);
    a.emit(&[0x24, 0x20]);
    a.jz_rel8_to(wait_high);

    // Increment u16 frame counter at 0000:0508 and drive "ピポッ！" chime.
    a.mov_ax_imm(0x0000);
    a.mov_ds_ax();
    a.emit(&[0xFF, 0x06]); a.u16(0x0508); // INC word [0x0508]
    a.emit(&[0xA1]); a.u16(0x0508);       // MOV AX, [0x0508]

    // Frame 1: "ピ" (~2000 Hz, PIT Ch1 = 998 = 0x03E6), BEEP ON.
    a.emit(&[0x3D]); a.u16(1);
    let j_not1 = a.pos();
    a.emit(&[0x75, 0x00]);
    a.out_imm(0x73, 0xE6);
    a.out_imm(0x73, 0x03);
    a.out_imm(0x37, 0x06); // PPI Port C bit 3 = 0 (ON)
    let after1 = a.pos();
    a.patch_rel8(j_not1 + 1, after1);

    // Frame 7: "ポ" (~1000 Hz, PIT Ch1 = 1997 = 0x07CD).
    a.emit(&[0x3D]); a.u16(7);
    let j_not7 = a.pos();
    a.emit(&[0x75, 0x00]);
    a.out_imm(0x73, 0xCD);
    a.out_imm(0x73, 0x07);
    let after7 = a.pos();
    a.patch_rel8(j_not7 + 1, after7);

    // Frame 13: BEEP OFF.
    a.emit(&[0x3D]); a.u16(13);
    let j_not13 = a.pos();
    a.emit(&[0x75, 0x00]);
    a.out_imm(0x37, 0x07); // PPI Port C bit 3 = 1 (OFF)
    let after13 = a.pos();
    a.patch_rel8(j_not13 + 1, after13);

    // Increment 6-digit ASCII counter at 0000:0500.
    a.mov_ax_imm(0x0000);
    a.mov_es_ax();
    a.mov_di_imm(0x0505);
    a.mov_cx_imm(6);
    let inc_loop = a.pos();
    a.emit(&[0x26, 0xFE, 0x05]); // INC byte ES:[DI]
    a.emit(&[0x26, 0x80, 0x3D, b'9' + 1]);
    let inc_jne = a.pos();
    a.emit(&[0x75, 0x00]);
    a.emit(&[0x26, 0xC6, 0x05, b'0']);
    a.u8(0x4F); // DEC DI
    a.loop_to(inc_loop);
    let inc_done = a.pos();
    a.patch_rel8(inc_jne + 1, inc_done);

    // Copy 6 digits to TVRAM row 23 col 10.
    a.mov_ax_imm(0xA000);
    a.mov_es_ax();
    a.mov_si_imm(0x0500);
    a.mov_di_imm(23 * 160 + 10 * 2);
    a.mov_cx_imm(6);
    let copy_cnt = a.pos();
    a.u8(0xAC); // LODSB
    a.emit(&[0xB4, 0x00]);
    a.u8(0xAB); // STOSW
    a.loop_to(copy_cnt);

    // Display last keyboard scan code as 2 hex digits at row 23 col 30 if != 0xFF.
    a.emit(&[0xA0]); a.u16(0x0510); // MOV AL, [0x0510]
    a.emit(&[0x3C, 0xFF]);
    let j_nokey = a.pos();
    a.emit(&[0x74, 0x00]);
    a.mov_di_imm(23 * 160 + 30 * 2);
    let hex_call = a.call_rel16_placeholder();
    let after_key = a.pos();
    a.patch_rel8(j_nokey + 1, after_key);

    // Draw a bright animated diamond/box marker on the horizon floor using GRCG RMW.
    a.set_grcg_color(12, true); // Emerald green
    a.mov_ax_imm(0xA800);
    a.mov_es_ax();
    // Compute row_addr = 244 * 80 + marker_x (0000:0511).
    a.emit(&[0xA0]); a.u16(0x0511);
    a.emit(&[0xB4, 0x00]);
    a.mov_di_imm(244 * 80);
    a.emit(&[0x01, 0xC7]); // ADD DI, AX
    a.mov_cx_imm(12);
    let mk_loop = a.pos();
    a.emit(&[0x26, 0xC7, 0x05, 0xFF, 0xFF]); // 16px wide green marker
    a.emit(&[0x83, 0xC7, 80]);
    a.loop_to(mk_loop);
    a.out_imm(0x7C, 0x00);

    a.jmp_rel16_to(main_loop);

    // ---- IRQ1 Keyboard ISR ----
    let kb_isr_fn = a.pos();
    a.u8(0x50); // PUSH AX
    a.u8(0x1E); // PUSH DS
    a.mov_ax_imm(0x0000);
    a.mov_ds_ax();
    a.in_imm(0x41); // Read scan code
    a.emit(&[0xA2]); a.u16(0x0510); // Store last scan code
    // Move marker X left/right on PC-98 Left (0x3B) / Right (0x3C)
    a.emit(&[0x3C, 0x3B]);
    let j_not_left = a.pos();
    a.emit(&[0x75, 0x00]);
    a.emit(&[0x80, 0x2E]); a.u16(0x0511); a.u8(2); // SUB byte [0x0511], 2
    let after_left = a.pos();
    a.patch_rel8(j_not_left + 1, after_left);
    a.emit(&[0x3C, 0x3C]);
    let j_not_right = a.pos();
    a.emit(&[0x75, 0x00]);
    a.emit(&[0x80, 0x06]); a.u16(0x0511); a.u8(2); // ADD byte [0x0511], 2
    let after_right = a.pos();
    a.patch_rel8(j_not_right + 1, after_right);
    a.out_imm(0x00, 0x20); // EOI to Master PIC
    a.u8(0x1F); // POP DS
    a.u8(0x58); // POP AX
    a.u8(0xCF); // IRET

    // ---- Helper: write_hex_byte (AL -> two ASCII hex chars at ES:DI) ----
    let hex_fn = a.pos();
    a.u8(0x50); // PUSH AX
    a.emit(&[0xC0, 0xE8, 0x04]); // SHR AL, 4
    let nib1 = a.call_rel16_placeholder();
    a.u8(0x58); // POP AX
    a.emit(&[0x24, 0x0F]); // AND AL, 0x0F
    let nib2 = a.call_rel16_placeholder();
    a.u8(0xC3); // RET

    let nib_fn = a.pos();
    a.emit(&[0x04, b'0']); // ADD AL, '0'
    a.emit(&[0x3C, b'9']); // CMP AL, '9'
    let nib_ok = a.pos();
    a.emit(&[0x76, 0x00]); // JBE ok
    a.emit(&[0x04, 7]);    // ADD AL, 7 ('A' - '9' - 1)
    let nib_done = a.pos();
    a.patch_rel8(nib_ok + 1, nib_done);
    a.emit(&[0xB4, 0x00]);
    a.u8(0xAB); // STOSW
    a.u8(0xC3); // RET

    // ---- Helper: draw_ascii_table ----
    let draw_ascii_fn = a.pos();
    let ascii_outer = a.pos();
    a.u8(0xAC);
    a.emit(&[0x3C, 0xFF]);
    let ascii_done_j = a.pos();
    a.emit(&[0x74, 0x00]);
    a.emit(&[0xB4, 0x00]);
    a.mov_bx_imm(160);
    a.emit(&[0xF7, 0xE3]);
    a.u8(0x97);
    a.u8(0xAC);
    a.emit(&[0xB4, 0x00, 0xD1, 0xE0, 0x01, 0xC7]);
    a.u8(0xAC);
    a.emit(&[0x88, 0xC2]); // DL = attr
    a.u8(0xAC);
    a.emit(&[0x88, 0xC1, 0xB5, 0x00]); // CX = len
    let ascii_inner = a.pos();
    a.u8(0xAC);
    a.emit(&[0x88, 0xC3]);
    a.mov_ax_imm(0xA000);
    a.mov_es_ax();
    a.emit(&[0x88, 0xD8, 0xB4, 0x00, 0x26, 0x89, 0x05]);
    a.mov_ax_imm(0xA200);
    a.mov_es_ax();
    a.emit(&[0x88, 0xD0, 0xB4, 0x00, 0x26, 0x89, 0x05]);
    a.emit(&[0x83, 0xC7, 0x02]);
    a.loop_to(ascii_inner);
    a.jmp_rel16_to(ascii_outer);
    let ascii_done = a.pos();
    a.patch_rel8(ascii_done_j + 1, ascii_done);
    a.u8(0xC3);

    // ---- Helper: draw_kanji_table ----
    let draw_kanji_fn = a.pos();
    let kanji_outer = a.pos();
    a.u8(0xAC);
    a.emit(&[0x3C, 0xFF]);
    let kanji_done_j = a.pos();
    a.emit(&[0x74, 0x00]);
    a.emit(&[0xB4, 0x00]);
    a.mov_bx_imm(160);
    a.emit(&[0xF7, 0xE3]);
    a.u8(0x97);
    a.u8(0xAC);
    a.emit(&[0xB4, 0x00, 0xD1, 0xE0, 0x01, 0xC7]);
    a.u8(0xAC);
    a.emit(&[0x88, 0xC2]);
    a.u8(0xAC);
    a.emit(&[0x88, 0xC1, 0xB5, 0x00]);
    let kanji_inner = a.pos();
    a.u8(0xAD);
    a.u8(0x93);
    a.mov_ax_imm(0xA000);
    a.mov_es_ax();
    a.emit(&[0x26, 0x89, 0x1D]);
    a.mov_ax_imm(0xA200);
    a.mov_es_ax();
    a.emit(&[0x88, 0xD0, 0xB4, 0x00, 0x26, 0x89, 0x05]);
    a.emit(&[0x83, 0xC7, 0x02]);
    a.loop_to(kanji_inner);
    a.jmp_rel16_to(kanji_outer);
    let kanji_done = a.pos();
    a.patch_rel8(kanji_done_j + 1, kanji_done);
    a.u8(0xC3);

    // ---- Static text tables ----
    let ascii_tbl_pos = a.pos();
    let mut ascii_data = Vec::new();
    push_ascii(&mut ascii_data, 0, 3, 0xC1, "NEC PC-9800  |  esp32-pc98  |  Step 3: 16-Color + GRCG + KB + BEEP");
    push_ascii(&mut ascii_data, 1, 3, 0xA1, "640x400 4-Plane Analog GVRAM  |  8251 Keyboard IRQ1  |  PI-PO! Chime");
    push_ascii(&mut ascii_data, 2, 3, 0xE1, "JAPANESE:");
    push_ascii(&mut ascii_data, 22, 8, 0x81, "16-COLOR ANALOG PALETTE (0..15)  [GRCG TDW/RMW]");
    push_ascii(&mut ascii_data, 23, 3, 0xC1, "FRAME:");
    push_ascii(&mut ascii_data, 23, 10, 0xE1, "000000");
    push_ascii(&mut ascii_data, 23, 20, 0xA1, "LAST KEY:");
    push_ascii(&mut ascii_data, 23, 30, 0xE1, "--");
    push_ascii(&mut ascii_data, 23, 36, 0x81, "BEEP: PI(2kHz) -> PO(1kHz)");
    ascii_data.push(0xFF);
    a.emit(&ascii_data);

    let kanji_tbl_pos = a.pos();
    let mut kanji_data = Vec::new();
    let jp_line1 = [
        0x467C, 0x4B5C, 0x386C, 0x2546, 0x252D, 0x2539, 0x2548,
        0x3268, 0x4C4C, 0x352F, 0x4630, 0x402E, 0x3879, 0x212A,
    ];
    push_kanji_words(&mut kanji_data, 2, 14, 0xC1, &jp_line1);
    kanji_data.push(0xFF);
    a.emit(&kanji_data);

    // Patch all offsets.
    let kb_addr = kb_isr_fn as u16;
    a.code[kb_isr_patch..kb_isr_patch + 2].copy_from_slice(&kb_addr.to_le_bytes());
    let p_ascii = ascii_tbl_pos as u16;
    a.code[ascii_tbl_patch..ascii_tbl_patch + 2].copy_from_slice(&p_ascii.to_le_bytes());
    let p_kanji = kanji_tbl_pos as u16;
    a.code[kanji_tbl_patch..kanji_tbl_patch + 2].copy_from_slice(&p_kanji.to_le_bytes());
    a.patch_rel16(draw_ascii_call, draw_ascii_fn);
    a.patch_rel16(draw_kanji_call, draw_kanji_fn);
    a.patch_rel16(hex_call, hex_fn);
    a.patch_rel16(nib1, nib_fn);
    a.patch_rel16(nib2, nib_fn);

    assert!(a.code.len() < 0xFFF0, "Step 3 demo ROM exceeded 64KB");
    rom[..a.code.len()].copy_from_slice(&a.code);
    rom[0xFFF0..0xFFF5].copy_from_slice(&[0xEA, 0x00, 0x00, 0x00, 0xF0]);
    rom
}
