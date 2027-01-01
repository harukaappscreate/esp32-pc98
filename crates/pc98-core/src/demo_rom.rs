//! Clean-room x86 demo ROM for Step 2 ("Hello PC-98!").
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Executes directly from real 80386 power-on reset (`0xFFFF_FFF0` -> `F000:0000`),
//! initializes the PIC, PIT, and Text GDC via real I/O instructions, draws an
//! ASCII + Japanese Kanji + 8-color GRB palette screen into PC-98 TVRAM
//! (`A000:0000` / `A200:0000`), and increments a live frame counter on every
//! VSYNC (polling GDC port `0x60` bit 5).

use alloc::vec;
use alloc::vec::Vec;

use crate::bus::ROM_SIZE;

pub use crate::demo_pegc::build_pegc_demo_rom;
pub use crate::demo_step3::build_step3_demo_rom;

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
    fn jmp_rel8_placeholder(&mut self) -> usize {
        self.u8(0xEB);
        let p = self.pos();
        self.u8(0);
        p
    }
    fn jz_rel8_to(&mut self, target: usize) {
        let end = self.pos() + 2;
        let rel = (target as isize - end as isize) as i8;
        self.emit(&[0x74, rel as u8]);
    }
    fn jnz_rel8_to(&mut self, target: usize) {
        let end = self.pos() + 2;
        let rel = (target as isize - end as isize) as i8;
        self.emit(&[0x75, rel as u8]);
    }
    fn jmp_rel8_to(&mut self, target: usize) {
        let end = self.pos() + 2;
        let rel = (target as isize - end as isize) as i8;
        self.emit(&[0xEB, rel as u8]);
    }
    fn loop_to(&mut self, target: usize) {
        let end = self.pos() + 2;
        let rel = (target as isize - end as isize) as i8;
        self.emit(&[0xE2, rel as u8]);
    }
    fn call_rel16(&mut self, target: usize) {
        let end = self.pos() + 3;
        let rel = (target as isize - end as isize) as i16;
        self.u8(0xE8);
        self.u16(rel as u16);
    }
    fn patch_rel8(&mut self, patch_pos: usize, target: usize) {
        let end = patch_pos + 1;
        let rel = (target as isize - end as isize) as i8;
        self.code[patch_pos] = rel as u8;
    }
}

/// Write an ASCII string entry into the static data table for the demo ROM:
/// format: `[row: u8, col: u8, attr: u8, len: u8, bytes...]`.
fn push_ascii(data: &mut Vec<u8>, row: u8, col: u8, attr: u8, s: &str) {
    data.push(row);
    data.push(col);
    data.push(attr);
    data.push(s.len() as u8);
    data.extend_from_slice(s.as_bytes());
}

/// Write a sequence of 16-bit PC-98 TVRAM kanji codewords (each kanji takes 2 cells).
fn push_kanji_words(data: &mut Vec<u8>, row: u8, col: u8, attr: u8, jis_codes: &[u16]) {
    data.push(row);
    data.push(col);
    data.push(attr);
    data.push((jis_codes.len() * 2) as u8);
    for &jis in jis_codes {
        let jis_hi = ((jis >> 8) & 0x7F) as u8;
        let jis_lo = (jis & 0x7F) as u8;
        let tv_lo = jis_hi - 0x20;
        // Left half
        data.push(tv_lo);
        data.push(jis_lo);
        // Right half
        data.push(tv_lo | 0x80);
        data.push(jis_lo);
    }
}

/// Build the 64 KB clean-room Step 2 demo ROM image.
pub fn build_hello_pc98_rom() -> Vec<u8> {
    let mut rom = vec![0x90u8; ROM_SIZE];
    let mut a = Asm::new();

    // ---- 0x0000: Entry point (reached from reset vector at 0xFFF0) ----
    a.u8(0xFA); // CLI
    a.u8(0xFC); // CLD

    // Set up stack at 0000:7C00 and DS = CS (0xF000) for reading ROM data.
    a.mov_ax_imm(0x0000);
    a.mov_ss_ax();
    a.mov_sp_imm(0x7C00);
    a.mov_ax_imm(0xF000);
    a.mov_ds_ax();

    // Initialize Master 8259A PIC (vector base 0x08, cascade on IRQ7).
    a.out_imm(0x00, 0x11); // ICW1
    a.out_imm(0x02, 0x08); // ICW2
    a.out_imm(0x02, 0x80); // ICW3
    a.out_imm(0x02, 0x01); // ICW4
    a.out_imm(0x02, 0xFB); // Mask all except IRQ2 (VSYNC)

    // Initialize Text GDC (enable display, cursor at row 20 col 16).
    a.out_imm(0x62, 0x0D); // START
    a.out_imm(0x62, 0x47); // PITCH
    a.out_imm(0x60, 80);
    a.out_imm(0x62, 0x4B); // CSRFORM: enabled, start=14, end=15
    a.out_imm(0x60, 0x8F);
    a.out_imm(0x60, 14);
    a.out_imm(0x60, (15u8 << 3) | 0x00);
    a.out_imm(0x62, 0x49); // CSRW
    let cur_pos: u16 = 20 * 80 + 20;
    a.out_imm(0x60, (cur_pos & 0xFF) as u8);
    a.out_imm(0x60, (cur_pos >> 8) as u8);

    // Clear Text VRAM chars (A000:0000) and attrs (A200:0000).
    a.mov_ax_imm(0xA000);
    a.mov_es_ax();
    a.mov_di_imm(0);
    a.mov_cx_imm(2000);
    a.mov_ax_imm(0x0020); // space
    a.emit(&[0xF3, 0xAB]); // REP STOSW

    a.mov_ax_imm(0xA200);
    a.mov_es_ax();
    a.mov_di_imm(0);
    a.mov_cx_imm(2000);
    a.mov_ax_imm(0x00E1); // white, visible
    a.emit(&[0xF3, 0xAB]); // REP STOSW

    // Draw ASCII strings from data table (patched below).
    let ascii_tbl_patch = a.pos() + 1;
    a.mov_si_imm(0);
    let draw_ascii_call_patch = a.pos() + 1;
    a.call_rel16(0);

    // Draw Kanji strings from data table (patched below).
    let kanji_tbl_patch = a.pos() + 1;
    a.mov_si_imm(0);
    let draw_kanji_call_patch = a.pos() + 1;
    a.call_rel16(0);

    // Draw an ASCII box border using simple chars across row 1 and row 23.
    // Set ES = 0xA000, store '+' corners and '-' edges.
    a.mov_ax_imm(0xA000);
    a.mov_es_ax();
    // Row 1 (offset 160), col 2..78
    let draw_border_row = |a: &mut Asm, row: u16| {
        let base = row * 160 + 4;
        a.mov_di_imm(base);
        a.mov_ax_imm(b'+' as u16);
        a.emit(&[0xAB]); // STOSW
        a.mov_cx_imm(74);
        a.mov_ax_imm(b'-' as u16);
        a.emit(&[0xF3, 0xAB]);
        a.mov_ax_imm(b'+' as u16);
        a.emit(&[0xAB]);
        // Color cyan (0xA1)
        a.mov_ax_imm(0xA200);
        a.mov_es_ax();
        a.mov_di_imm(base);
        a.mov_cx_imm(76);
        a.mov_ax_imm(0x00A1);
        a.emit(&[0xF3, 0xAB]);
        a.mov_ax_imm(0xA000);
        a.mov_es_ax();
    };
    draw_border_row(&mut a, 1);
    draw_border_row(&mut a, 23);

    // Side '|' bars on rows 2..22 at col 2 and col 77.
    for row in 2u16..23 {
        let l = row * 160 + 4;
        let r = row * 160 + 77 * 2;
        a.mov_di_imm(l);
        a.mov_ax_imm(b'|' as u16);
        a.emit(&[0xAB]);
        a.mov_di_imm(r);
        a.emit(&[0xAB]);
    }
    a.mov_ax_imm(0xA200);
    a.mov_es_ax();
    for row in 2u16..23 {
        let l = row * 160 + 4;
        let r = row * 160 + 77 * 2;
        a.mov_di_imm(l);
        a.mov_ax_imm(0x00A1);
        a.emit(&[0xAB]);
        a.mov_di_imm(r);
        a.emit(&[0xAB]);
    }

    // ---- Main VSYNC loop: wait VSYNC low -> high, increment 6-digit counter in TVRAM ----
    // Initialize counter digits at 0000:0500 (6 ASCII bytes '0').
    a.mov_ax_imm(0x0000);
    a.mov_es_ax();
    a.mov_di_imm(0x0500);
    a.mov_cx_imm(6);
    a.mov_al_imm(b'0');
    a.emit(&[0xF3, 0xAA]); // REP STOSB

    let main_loop = a.pos();
    // Wait until VSYNC == 0
    let wait_low = a.pos();
    a.in_imm(0x60);
    a.emit(&[0x24, 0x20]); // AND AL, 0x20
    a.jnz_rel8_to(wait_low);
    // Wait until VSYNC == 1
    let wait_high = a.pos();
    a.in_imm(0x60);
    a.emit(&[0x24, 0x20]); // AND AL, 0x20
    a.jz_rel8_to(wait_high);

    // Increment 6-digit decimal counter at ES:0x0500 (ES=0x0000).
    a.mov_ax_imm(0x0000);
    a.mov_es_ax();
    a.mov_di_imm(0x0505); // least significant digit
    a.mov_cx_imm(6);
    let inc_loop = a.pos();
    a.emit(&[0x26, 0xFE, 0x05]); // INC byte ES:[DI]
    a.emit(&[0x26, 0x80, 0x3D, b'9' + 1]); // CMP byte ES:[DI], ':'
    let no_carry = a.jmp_rel8_placeholder();
    // Wait: if != ':', jump to done; else set '0' and decrement DI.
    // Redo cleanly: replace jump with JNE.
    a.code.truncate(no_carry - 1);
    let jne_pos = a.pos();
    a.emit(&[0x75, 0x00]); // JNE inc_done
    a.emit(&[0x26, 0xC6, 0x05, b'0']); // MOV byte ES:[DI], '0'
    a.u8(0x4F); // DEC DI
    a.loop_to(inc_loop);
    let inc_done = a.pos();
    a.patch_rel8(jne_pos + 1, inc_done);

    // Copy 6 digits from 0000:0500 into TVRAM row 20, col 13..18 (offset 20*160 + 26).
    a.mov_ax_imm(0x0000);
    a.mov_ds_ax();
    a.mov_ax_imm(0xA000);
    a.mov_es_ax();
    a.mov_si_imm(0x0500);
    a.mov_di_imm(20 * 160 + 13 * 2);
    a.mov_cx_imm(6);
    let copy_loop = a.pos();
    a.u8(0xAC); // LODSB
    a.u8(0xB4); // MOV AH, 0
    a.u8(0x00);
    a.u8(0xAB); // STOSW
    a.loop_to(copy_loop);

    // Restore DS = CS (0xF000) and loop forever.
    a.mov_ax_imm(0xF000);
    a.mov_ds_ax();
    a.jmp_rel8_to(main_loop);

    // ---- Helper: draw_ascii_table (DS:SI -> list terminated by row=0xFF) ----
    let draw_ascii_fn = a.pos();
    let ascii_outer = a.pos();
    a.u8(0xAC); // LODSB (row)
    a.emit(&[0x3C, 0xFF]); // CMP AL, 0xFF
    let ascii_done_j = a.pos();
    a.emit(&[0x74, 0x00]); // JE done
    // DI = (row * 80 + col) * 2
    a.emit(&[0xB4, 0x00]); // MOV AH, 0
    a.mov_bx_imm(160);
    a.emit(&[0xF7, 0xE3]); // MUL BX -> AX = row*160
    a.u8(0x97); // XCHG AX, DI
    a.u8(0xAC); // LODSB (col)
    a.emit(&[0xB4, 0x00]); // MOV AH, 0
    a.emit(&[0xD1, 0xE0]); // SHL AX, 1
    a.emit(&[0x01, 0xC7]); // ADD DI, AX
    a.u8(0xAC); // LODSB (attr)
    a.emit(&[0x88, 0xC2]); // MOV DL, AL
    a.u8(0xAC); // LODSB (len)
    a.emit(&[0x88, 0xC1]); // MOV CL, AL
    a.emit(&[0xB5, 0x00]); // MOV CH, 0
    let ascii_inner = a.pos();
    a.u8(0xAC); // LODSB (ch)
    a.emit(&[0xB4, 0x00]); // MOV AH, 0
    a.mov_bx_imm(0xA000);
    a.mov_es_ax();
    // Wait: mov_es_ax clobbered AX! Save AX first with PUSH/POP or store char in BL.
    a.code.truncate(ascii_inner);
    a.u8(0xAC); // LODSB (ch)
    a.emit(&[0x88, 0xC3]); // MOV BL, AL
    a.mov_ax_imm(0xA000);
    a.mov_es_ax();
    a.emit(&[0x88, 0xD8, 0xB4, 0x00]); // MOV AL, BL; MOV AH, 0
    a.emit(&[0x26, 0x89, 0x05]); // MOV ES:[DI], AX
    a.mov_ax_imm(0xA200);
    a.mov_es_ax();
    a.emit(&[0x88, 0xD0, 0xB4, 0x00]); // MOV AL, DL; MOV AH, 0
    a.emit(&[0x26, 0x89, 0x05]); // MOV ES:[DI], AX
    a.emit(&[0x83, 0xC7, 0x02]); // ADD DI, 2
    a.loop_to(ascii_inner);
    a.jmp_rel8_to(ascii_outer);
    let ascii_done = a.pos();
    a.patch_rel8(ascii_done_j + 1, ascii_done);
    a.u8(0xC3); // RET

    // ---- Helper: draw_kanji_table (DS:SI -> list terminated by row=0xFF) ----
    // Entry: [row, col, attr, cell_count, (lo, hi) * cell_count]
    let draw_kanji_fn = a.pos();
    let kanji_outer = a.pos();
    a.u8(0xAC); // LODSB (row)
    a.emit(&[0x3C, 0xFF]); // CMP AL, 0xFF
    let kanji_done_j = a.pos();
    a.emit(&[0x74, 0x00]); // JE done
    a.emit(&[0xB4, 0x00]);
    a.mov_bx_imm(160);
    a.emit(&[0xF7, 0xE3]);
    a.u8(0x97); // DI = row*160
    a.u8(0xAC); // col
    a.emit(&[0xB4, 0x00, 0xD1, 0xE0, 0x01, 0xC7]); // DI += col*2
    a.u8(0xAC); // attr
    a.emit(&[0x88, 0xC2]); // DL = attr
    a.u8(0xAC); // cell_count
    a.emit(&[0x88, 0xC1, 0xB5, 0x00]); // CX = cell_count
    let kanji_inner = a.pos();
    a.u8(0xAD); // LODSW -> AX = (lo, hi)
    a.u8(0x93); // XCHG AX, BX
    a.mov_ax_imm(0xA000);
    a.mov_es_ax();
    a.emit(&[0x26, 0x89, 0x1D]); // MOV ES:[DI], BX
    a.mov_ax_imm(0xA200);
    a.mov_es_ax();
    a.emit(&[0x88, 0xD0, 0xB4, 0x00]);
    a.emit(&[0x26, 0x89, 0x05]); // MOV ES:[DI], AX
    a.emit(&[0x83, 0xC7, 0x02]); // ADD DI, 2
    a.loop_to(kanji_inner);
    a.jmp_rel8_to(kanji_outer);
    let kanji_done = a.pos();
    a.patch_rel8(kanji_done_j + 1, kanji_done);
    a.u8(0xC3); // RET

    // ---- Static text tables ----
    let ascii_tbl_pos = a.pos();
    let mut ascii_data = Vec::new();
    // Title banner (green/yellow/white)
    push_ascii(&mut ascii_data, 3, 6, 0xC1, "NEC PC-9800  |  esp32-pc98  |  Step 2: Text Screen"); // Yellow
    push_ascii(&mut ascii_data, 4, 6, 0x81, "Clean-room Rust i386 core (no_std) running from reset vector"); // Green
    // Big clear greeting
    push_ascii(&mut ascii_data, 7, 6, 0xE1, "Hello PC-98!"); // White
    push_ascii(&mut ascii_data, 7, 22, 0xA1, "ESP32-S3 N16R8 + ILI9341 320x240"); // Cyan
    // Label for Japanese row
    push_ascii(&mut ascii_data, 10, 6, 0xE1, "JAPANESE:");
    // 8-color GRB palette showcase (attr bits: G=7, R=6, B=5, V=0, RV=2, UL=3)
    push_ascii(&mut ascii_data, 13, 6, 0xE1, "PC-98 GRB PALETTE:");
    push_ascii(&mut ascii_data, 14, 6, 0xE1, " BLK "); // Black bg label
    push_ascii(&mut ascii_data, 14, 13, 0x25, " BLU "); // Blue bar
    push_ascii(&mut ascii_data, 14, 20, 0x45, " RED "); // Red bar
    push_ascii(&mut ascii_data, 14, 27, 0x65, " MAG "); // Magenta bar
    push_ascii(&mut ascii_data, 14, 34, 0x85, " GRN "); // Green bar
    push_ascii(&mut ascii_data, 14, 41, 0xA5, " CYN "); // Cyan bar
    push_ascii(&mut ascii_data, 14, 48, 0xC5, " YEL "); // Yellow bar
    push_ascii(&mut ascii_data, 14, 55, 0xE5, " WHT "); // White bar
    // Text attributes showcase
    push_ascii(&mut ascii_data, 16, 6, 0xE1, "NORMAL  ");
    push_ascii(&mut ascii_data, 16, 15, 0xE5, " REVERSE ");
    push_ascii(&mut ascii_data, 16, 26, 0xA9, "UNDERLINE");
    push_ascii(&mut ascii_data, 16, 38, 0xC3, "BLINK");
    // Status & frame counter label
    push_ascii(&mut ascii_data, 18, 6, 0x81, "VSYNC COUNTER (real x86 loop polling GDC port 0x60 bit 5):");
    push_ascii(&mut ascii_data, 20, 6, 0xC1, "FRAME:");
    push_ascii(&mut ascii_data, 20, 13, 0xE1, "000000");
    push_ascii(&mut ascii_data, 21, 6, 0xA1, "Next: Step 3 (16-color GVRAM + GRCG + input + BEEP)");
    ascii_data.push(0xFF);
    a.emit(&ascii_data);

    let kanji_tbl_pos = a.pos();
    let mut kanji_data = Vec::new();
    // 日本語テキスト画面 起動成功！ (verified JIS X 0208 codes)
    let jp_line1 = [
        0x467C, // 日
        0x4B5C, // 本
        0x386C, // 語
        0x2546, // テ
        0x252D, // キ
        0x2539, // ス
        0x2548, // ト
        0x3268, // 画
        0x4C4C, // 面
        0x352F, // 起
        0x4630, // 動
        0x402E, // 成
        0x3879, // 功
        0x212A, // ！
    ];
    push_kanji_words(&mut kanji_data, 10, 17, 0xC1, &jp_line1);
    kanji_data.push(0xFF);
    a.emit(&kanji_data);

    // Patch pointers and CALL targets.
    let p_ascii = ascii_tbl_pos as u16;
    a.code[ascii_tbl_patch..ascii_tbl_patch + 2].copy_from_slice(&p_ascii.to_le_bytes());
    let p_kanji = kanji_tbl_pos as u16;
    a.code[kanji_tbl_patch..kanji_tbl_patch + 2].copy_from_slice(&p_kanji.to_le_bytes());
    let rel_ascii = (draw_ascii_fn as isize - (draw_ascii_call_patch as isize + 2)) as i16;
    a.code[draw_ascii_call_patch..draw_ascii_call_patch + 2].copy_from_slice(&rel_ascii.to_le_bytes());
    let rel_kanji = (draw_kanji_fn as isize - (draw_kanji_call_patch as isize + 2)) as i16;
    a.code[draw_kanji_call_patch..draw_kanji_call_patch + 2].copy_from_slice(&rel_kanji.to_le_bytes());

    assert!(a.code.len() < 0xFFF0, "demo ROM exceeded 64KB");
    rom[..a.code.len()].copy_from_slice(&a.code);

    // Reset vector at 0xFFF0 (physical 0xFFFF_FFF0): far JMP 0xF000:0x0000
    rom[0xFFF0..0xFFF5].copy_from_slice(&[0xEA, 0x00, 0x00, 0x00, 0xF0]);

    rom
}
