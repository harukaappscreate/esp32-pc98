//! Clean-room 32-bit x86 PEGC 256-color demo ROM (`--demo pegc`).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Boots from real 80386 reset vector (`F000:FFF0`), enters 32-bit flat
//! protected mode, unlocks PC-9821 PEGC 256-color mode + linear framebuffer
//! (`0xF000_0000`), programs a vibrant 256-entry RGB palette, renders:
//! - Full-screen smooth twilight/aurora horizon & perspective grid backdrop,
//! - Left side: 16×16 (`256`-color) palette showcase grid (`12×12` px tiles),
//! - Right side: framed `256×256` radial plasma/tunnel viewport (exact `DEEPER` size!),
//! - Crisp TVRAM header & footer overlay.

use alloc::vec;
use alloc::vec::Vec;

use crate::bus::ROM_SIZE;

fn build_gdt_and_gdtr() -> ([u8; 24], [u8; 6]) {
    let mut gdt = [0u8; 24];
    // 0x08: Ring 0 32-bit flat code (base=0, limit=4GB, access=0x9A, flags=0xC)
    gdt[8..16].copy_from_slice(&[0xFF, 0xFF, 0x00, 0x00, 0x00, 0x9A, 0xCF, 0x00]);
    // 0x10: Ring 0 32-bit flat data (base=0, limit=4GB, access=0x92, flags=0xC)
    gdt[16..24].copy_from_slice(&[0xFF, 0xFF, 0x00, 0x00, 0x00, 0x92, 0xCF, 0x00]);

    let mut gdtr = [0u8; 6];
    gdtr[0..2].copy_from_slice(&23u16.to_le_bytes());
    gdtr[2..6].copy_from_slice(&0x0000_1000u32.to_le_bytes());
    (gdt, gdtr)
}

/// Build the 64 KB clean-room PC-9821 PEGC 256-color demo ROM image.
pub fn build_pegc_demo_rom() -> Vec<u8> {
    let mut rom = vec![0x90u8; ROM_SIZE];

    // Copy 32-bit GDT + GDTR + text strings into fixed ROM offsets (linear 0xF0000 + off)
    let (gdt, gdtr) = build_gdt_and_gdtr();
    rom[0x1000..0x1018].copy_from_slice(&gdt);
    rom[0x1020..0x1026].copy_from_slice(&gdtr);

    let title = b"esp32-pc98 | 256-COLOR PEGC MODE (640x400 LFB @ F0000000h)";
    let pal_lbl = b"256-COLOR PALETTE (16x16)";
    let vp_lbl = b"DEEPER VIEWPORT (256x256)";
    let footer = b"esp32-pc98 Step 6b | Pure Rust i386 PM + PEGC | Press any key / Ready";
    rom[0x1100..0x1100 + title.len()].copy_from_slice(title);
    rom[0x1180..0x1180 + pal_lbl.len()].copy_from_slice(pal_lbl);
    rom[0x1200..0x1200 + vp_lbl.len()].copy_from_slice(vp_lbl);
    rom[0x1280..0x1280 + footer.len()].copy_from_slice(footer);

    // Build a smooth 256-color palette table in ROM at 0x1400 (256 * 3 bytes: [G, R, B])
    for i in 0..256usize {
        let (r, g, b): (u8, u8, u8) = if i < 64 {
            // Smooth deep-space twilight sky -> magenta sunset -> warm gold horizon
            let t = i as u32;
            let r = (10 + t * 245 / 63).min(255) as u8;
            let g = (14 + (t * t) * 180 / (63 * 63)).min(255) as u8;
            let b = (48 + (if t < 32 { t * 140 / 31 } else { (63 - t) * 188 / 31 })).min(255) as u8;
            (r, g, b)
        } else if i < 128 {
            // Neon cyan -> electric blue -> violet -> hot magenta spectrum
            let t = (i - 64) as u32;
            let r = if t < 32 { (t * 60 / 31) as u8 } else { (60 + (t - 32) * 195 / 31) as u8 };
            let g = if t < 32 { (255 - t * 190 / 31) as u8 } else { (65 - (t - 32) * 55 / 31) as u8 };
            let b = 255u8;
            (r, g, b)
        } else if i < 192 {
            // Warm emerald -> lime -> gold -> orange -> crimson ramp
            let t = (i - 128) as u32;
            let r = if t < 32 { (t * 255 / 31) as u8 } else { 255u8 };
            let g = if t < 32 { (200 + t * 55 / 31) as u8 } else { (255 - (t - 32) * 215 / 31) as u8 };
            let b = if t < 16 { (140 - t * 120 / 15) as u8 } else { 20u8 };
            (r, g, b)
        } else {
            // High-contrast smooth cyclic plasma/portal palette (192..256: deep blue -> cyan -> magenta -> gold -> blue)
            let t = (i - 192) as u32;
            let (r, g, b) = if t < 16 {
                (t * 2, 20 + t * 14, 70 + t * 11)
            } else if t < 32 {
                let u = t - 16;
                (32 + u * 14, 244 - u * 12, 246 - u * 2)
            } else if t < 48 {
                let u = t - 32;
                (255, 52 + u * 11, 214 - u * 12)
            } else {
                let u = t - 48;
                (255 - u * 16, 228 - u * 13, 22 + u * 3)
            };
            (r.min(255) as u8, g.min(255) as u8, b.min(255) as u8)
        };
        let off = 0x1400 + i * 3;
        rom[off] = g;
        rom[off + 1] = r;
        rom[off + 2] = b;
    }

    // 16-bit real-mode entry at F000:0000 (linear 0xF0000):
    // Copy GDT from 0xF1000 to 0x1000, GDTR from 0xF1020 to 0x1020, LGDT, enter 32-bit PM.
    let mut rm: Vec<u8> = Vec::new();
    // cli
    rm.push(0xFA);
    // ds = 0xF000, es = 0x0000
    rm.extend_from_slice(&[0xB8, 0x00, 0xF0, 0x8E, 0xD8]);
    rm.extend_from_slice(&[0x31, 0xC0, 0x8E, 0xC0]);
    // copy 64 bytes from F000:1000 to 0000:1000
    rm.extend_from_slice(&[0xBE, 0x00, 0x10, 0xBF, 0x00, 0x10, 0xB9, 0x40, 0x00, 0xFC, 0xF3, 0xA4]);
    // ds = 0x0000; lgdt [0x1020]
    rm.extend_from_slice(&[0x31, 0xC0, 0x8E, 0xD8, 0x0F, 0x01, 0x16, 0x20, 0x10]);
    // cr0 |= 1
    rm.extend_from_slice(&[0x0F, 0x20, 0xC0, 0x0C, 0x01, 0x0F, 0x22, 0xC0]);
    // far jmp 0x08:0x000F_0100 (32-bit offset!)
    rm.extend_from_slice(&[0x66, 0xEA]);
    rm.extend_from_slice(&0x000F_0100u32.to_le_bytes());
    rm.extend_from_slice(&0x0008u16.to_le_bytes());
    rom[..rm.len()].copy_from_slice(&rm);

    // 32-bit protected-mode demo code at linear 0x000F_0100 (ROM offset 0x0100)
    let mut pm: Vec<u8> = Vec::new();
    let emit_out = |v: &mut Vec<u8>, port: u8, val: u8| {
        v.extend_from_slice(&[0xB0, val, 0xE6, port]);
    };

    // Load flat 32-bit segments DS=ES=SS=0x10, ESP=0x0008_0000
    pm.extend_from_slice(&[0x66, 0xB8, 0x10, 0x00, 0x8E, 0xD8, 0x8E, 0xC0, 0x8E, 0xD0]);
    pm.extend_from_slice(&[0xBC]);
    pm.extend_from_slice(&0x0008_0000u32.to_le_bytes());

    // Clear Text VRAM (2000 cells) with spaces attr 0xE1
    pm.extend_from_slice(&[0xBF]);
    pm.extend_from_slice(&0x000A_0000u32.to_le_bytes());
    pm.extend_from_slice(&[0xB9]);
    pm.extend_from_slice(&2000u32.to_le_bytes());
    pm.extend_from_slice(&[0x66, 0xB8, b' ', 0x00, 0xFC, 0xF3, 0x66, 0xAB]);

    pm.extend_from_slice(&[0xBF]);
    pm.extend_from_slice(&0x000A_2000u32.to_le_bytes());
    pm.extend_from_slice(&[0xB9]);
    pm.extend_from_slice(&2000u32.to_le_bytes());
    pm.extend_from_slice(&[0x66, 0xB8, 0xE1, 0x00, 0xF3, 0x66, 0xAB]);

    // Enable GDC text display + graphics + PEGC 256-color LFB @ 0xF000_0000
    emit_out(&mut pm, 0x62, 0x0D); // GDC display ON
    emit_out(&mut pm, 0x6A, 0x07); // Mode FF2 unlock
    emit_out(&mut pm, 0x6A, 0x21); // PEGC 256-color ON
    emit_out(&mut pm, 0x6A, 0x69); // LFB ON
    emit_out(&mut pm, 0x6A, 0x06); // Mode FF2 lock
    emit_out(&mut pm, 0xA2, 0x0D); // Graphics display ON
    emit_out(&mut pm, 0xA4, 0x00); // Display page 0

    // Program 256-color palette from 0x000F_1400 via ports 0xA8 / 0xAA / 0xAC / 0xAE
    pm.extend_from_slice(&[0xBE]);
    pm.extend_from_slice(&0x000F_1400u32.to_le_bytes());
    pm.extend_from_slice(&[0x31, 0xDB]); // xor ebx, ebx (idx = 0..255)
    let pal_loop = pm.len();
    pm.extend_from_slice(&[0x88, 0xD8, 0xE6, 0xA8]); // mov al, bl; out 0xA8, al
    pm.extend_from_slice(&[0xAC, 0xE6, 0xAA]);       // lodsb; out 0xAA, al (G)
    pm.extend_from_slice(&[0xAC, 0xE6, 0xAC]);       // lodsb; out 0xAC, al (R)
    pm.extend_from_slice(&[0xAC, 0xE6, 0xAE]);       // lodsb; out 0xAE, al (B)
    pm.extend_from_slice(&[0x43, 0x81, 0xFB, 0x00, 0x01, 0x00, 0x00]); // inc ebx; cmp ebx, 256
    let pal_rel = (pal_loop as isize - (pm.len() + 2) as isize) as i8;
    pm.extend_from_slice(&[0x75, pal_rel as u8]); // jne pal_loop

    // 1) Fill 640x400 LFB @ 0xF000_0000 with smooth 256-color twilight gradient (rows 0..400 -> idx 0..63)
    pm.extend_from_slice(&[0xBF]);
    pm.extend_from_slice(&0xF000_0000u32.to_le_bytes());
    pm.extend_from_slice(&[0x31, 0xD2]); // xor edx, edx (y = 0)
    let bg_y = pm.len();
    // color = (y * 63) / 399 ≈ (y >> 3) + (y >> 5) clamped to 63 (pure shifts, super crisp!)
    pm.extend_from_slice(&[0x89, 0xD0, 0xC1, 0xE8, 0x03]); // mov eax, edx; shr eax, 3
    pm.extend_from_slice(&[0x89, 0xD1, 0xC1, 0xE9, 0x05]); // mov ecx, edx; shr ecx, 5
    pm.extend_from_slice(&[0x01, 0xC8]);                   // add eax, ecx
    pm.extend_from_slice(&[0x3C, 0x3F, 0x76, 0x02, 0xB0, 0x3F]); // cmp al, 63; jbe +2; mov al, 63
    // Subtle deep-indigo floor below y=280 (idx 1) so neon grid lines pop cleanly
    pm.extend_from_slice(&[0x81, 0xFA, 0x18, 0x01, 0x00, 0x00, 0x72, 0x02, 0xB0, 0x01]); // cmp edx, 280; jb +2; mov al, 1
    pm.extend_from_slice(&[0xB9]);
    pm.extend_from_slice(&640u32.to_le_bytes());
    pm.extend_from_slice(&[0xF3, 0xAA]); // rep stosb
    pm.extend_from_slice(&[0x42, 0x81, 0xFA]);
    pm.extend_from_slice(&400u32.to_le_bytes());
    let bg_rel = (bg_y as isize - (pm.len() + 2) as isize) as i8;
    pm.extend_from_slice(&[0x75, bg_rel as u8]);

    // 2) Draw horizontal neon horizon & perspective grid lines below y=280
    for &(hy, col) in &[(280u32, 127u8), (281, 64), (296, 82), (316, 74), (340, 68), (368, 64)] {
        let addr = 0xF000_0000u32 + hy * 640;
        pm.extend_from_slice(&[0xBF]);
        pm.extend_from_slice(&addr.to_le_bytes());
        pm.extend_from_slice(&[0xB0, col, 0xB9]);
        pm.extend_from_slice(&640u32.to_le_bytes());
        pm.extend_from_slice(&[0xF3, 0xAA]);
    }

    // 3) Draw 16x16 palette showcase grid at (x=48, y=76), tile size 12x12 px (192x192 total)
    pm.extend_from_slice(&[0x31, 0xDB]); // ebx = idx (0..255)
    let tile_loop = pm.len();
    // tx = ebx & 15, ty = ebx >> 4
    pm.extend_from_slice(&[0x89, 0xD8, 0x83, 0xE0, 0x0F]); // eax = tx
    pm.extend_from_slice(&[0x6B, 0xC0, 12, 0x05, 48, 0x00, 0x00, 0x00]); // x = 48 + tx*12
    pm.extend_from_slice(&[0x89, 0xD9, 0xC1, 0xE9, 0x04]); // ecx = ty
    pm.extend_from_slice(&[0x6B, 0xC9, 12, 0x83, 0xC1, 76]); // y = 76 + ty*12
    pm.extend_from_slice(&[0x69, 0xC9]);
    pm.extend_from_slice(&640u32.to_le_bytes());           // y * 640
    pm.extend_from_slice(&[0x01, 0xC1, 0x81, 0xC1]);
    pm.extend_from_slice(&0xF000_0000u32.to_le_bytes());   // edi = 0xF000_0000 + y*640 + x
    pm.extend_from_slice(&[0x89, 0xCF]);
    pm.extend_from_slice(&[0xB0, 0x00]); // placeholder replaced below
    pm.pop();
    pm.pop();
    pm.extend_from_slice(&[0x88, 0xD8]); // mov al, bl
    pm.extend_from_slice(&[0xBA, 11, 0x00, 0x00, 0x00]); // 11 inner rows (+ 1px border)
    let t_row = pm.len();
    pm.extend_from_slice(&[0xB9, 11, 0x00, 0x00, 0x00]);
    pm.extend_from_slice(&[0xF3, 0xAA]); // rep stosb
    pm.extend_from_slice(&[0x81, 0xC7]);
    pm.extend_from_slice(&(640u32 - 11).to_le_bytes());
    pm.extend_from_slice(&[0x4A]);
    let tr_rel = (t_row as isize - (pm.len() + 2) as isize) as i8;
    pm.extend_from_slice(&[0x75, tr_rel as u8]);
    pm.extend_from_slice(&[0x43, 0x81, 0xFB, 0x00, 0x01, 0x00, 0x00]);
    let tl_rel = (tile_loop as isize - (pm.len() + 2) as isize) as i8;
    pm.extend_from_slice(&[0x75, tl_rel as u8]);

    // 4) Draw 256x256 radial tunnel / plasma preview box at (x=336, y=76) — exact DEEPER resolution!
    // Outer cyan border (258x258) at (335, 75)
    pm.extend_from_slice(&[0xBF]);
    pm.extend_from_slice(&(0xF000_0000u32 + 75 * 640 + 335).to_le_bytes());
    pm.extend_from_slice(&[0xB0, 64, 0xB9]);
    pm.extend_from_slice(&258u32.to_le_bytes());
    pm.extend_from_slice(&[0xF3, 0xAA]);
    pm.extend_from_slice(&[0xBF]);
    pm.extend_from_slice(&(0xF000_0000u32 + 332 * 640 + 335).to_le_bytes());
    pm.extend_from_slice(&[0xB0, 64, 0xB9]);
    pm.extend_from_slice(&258u32.to_le_bytes());
    pm.extend_from_slice(&[0xF3, 0xAA]);

    // Inner 256x256 pixels: silky-smooth concentric radial spectrum (index = 192 + (((dx*dx + dy*dy) >> 8) & 63))
    pm.extend_from_slice(&[0x31, 0xD2]); // y = 0..255
    let vp_y = pm.len();
    // edi = 0xF000_0000 + (76 + y) * 640 + 336
    pm.extend_from_slice(&[0x8D, 0x42, 76]);               // eax = y + 76
    pm.extend_from_slice(&[0x69, 0xC0]);
    pm.extend_from_slice(&640u32.to_le_bytes());
    pm.extend_from_slice(&[0x05]);
    pm.extend_from_slice(&(0xF000_0000u32 + 335).to_le_bytes());
    pm.extend_from_slice(&[0x89, 0xC7]);
    // Left 1px cyan border
    pm.extend_from_slice(&[0xC6, 0x07, 64, 0x47]);
    // ebx = (y - 128)^2
    pm.extend_from_slice(&[0x8D, 0x9A]);
    pm.extend_from_slice(&(-128i32).to_le_bytes());
    pm.extend_from_slice(&[0x0F, 0xAF, 0xDB]); // imul ebx, ebx
    pm.extend_from_slice(&[0x31, 0xC9]); // x = 0..255
    let vp_x = pm.len();
    // eax = (x - 128)^2 + ebx
    pm.extend_from_slice(&[0x8D, 0x81]);
    pm.extend_from_slice(&(-128i32).to_le_bytes());
    pm.extend_from_slice(&[0x0F, 0xAF, 0xC0]); // imul eax, eax
    pm.extend_from_slice(&[0x01, 0xD8]);       // add eax, ebx
    pm.extend_from_slice(&[0xC1, 0xE8, 0x08]); // shr eax, 8 (smooth concentric rings)
    pm.extend_from_slice(&[0x24, 0x3F, 0x04, 192]); // index = 192 + (eax & 63)
    pm.extend_from_slice(&[0x88, 0x07, 0x47]); // mov [edi], al; inc edi
    pm.extend_from_slice(&[0x41, 0x81, 0xF9, 0x00, 0x01, 0x00, 0x00]);
    let vpx_rel = (vp_x as isize - (pm.len() + 2) as isize) as i8;
    pm.extend_from_slice(&[0x75, vpx_rel as u8]);
    // Right 1px cyan border
    pm.extend_from_slice(&[0xC6, 0x07, 64]);
    pm.extend_from_slice(&[0x42, 0x81, 0xFA, 0x00, 0x01, 0x00, 0x00]);
    let vpy_rel = (vp_y as isize - (pm.len() + 2) as isize) as i8;
    pm.extend_from_slice(&[0x75, vpy_rel as u8]);

    // Helper to copy ASCII string from esi (len=ecx) to TVRAM row/col (edi) with attr dl
    let emit_str = |v: &mut Vec<u8>, src: u32, row: u32, col: u32, len: usize, attr: u8| {
        v.extend_from_slice(&[0xBE]);
        v.extend_from_slice(&src.to_le_bytes());
        let cell = (row * 80 + col) * 2;
        v.extend_from_slice(&[0xBF]);
        v.extend_from_slice(&(0x000A_0000u32 + cell).to_le_bytes());
        v.extend_from_slice(&[0xBB]);
        v.extend_from_slice(&(0x000A_2000u32 + cell).to_le_bytes());
        v.extend_from_slice(&[0xB9]);
        v.extend_from_slice(&(len as u32).to_le_bytes());
        let lp = v.len();
        v.extend_from_slice(&[0xAC, 0xB4, 0x00, 0x66, 0xAB, 0xC6, 0x03, attr, 0x83, 0xC3, 0x02]);
        let rel = (lp as isize - (v.len() + 2) as isize) as i8;
        v.extend_from_slice(&[0xE2, rel as u8]);
    };

    // Disable hardware cursor blink (GDC CSRFORM cmd 0x4B, byte0 = 0x0F -> bit 7 = 0 off)
    emit_out(&mut pm, 0x62, 0x4B);
    emit_out(&mut pm, 0x60, 0x0F);

    emit_str(&mut pm, 0x000F_1100, 1, 11, title.len(), 0xE1);
    emit_str(&mut pm, 0x000F_1180, 3, 6, pal_lbl.len(), 0xC1);
    emit_str(&mut pm, 0x000F_1200, 3, 42, vp_lbl.len(), 0xA1);
    emit_str(&mut pm, 0x000F_1280, 23, 5, footer.len(), 0xE1);

    // Halt cleanly with interrupts off
    pm.push(0xF4);
    rom[0x0100..0x0100 + pm.len()].copy_from_slice(&pm);

    // Reset vector at F000:FFF0 -> far JMP F000:0000
    rom[0xFFF0..0xFFF5].copy_from_slice(&[0xEA, 0x00, 0x00, 0x00, 0xF0]);
    rom
}
