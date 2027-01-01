//! Clean-room NEC PC-9800 HLE BIOS (INT 08h/09h/0Ah/18h/19h/1Ah/1Bh/1Ch/1Fh).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! ROM stub layout (`F000:0000..0500`):
//! - `F000:0000`: `INT 0xF0; db 0xFF` (POST + FDD boot loader)
//! - `F000:0100 + vec * 4`: `INT 0xF0; db vec; IRET` (allows hooked `PUSHF; CALL FAR` chains!)
//! - `F000:FFF0`: `JMP FAR F000:0000` (real 386 reset vector)

use alloc::vec;
use alloc::vec::Vec;
use i386::{Bus, Cpu, CS, DS, ES, FLAG_CF, FLAG_IF, FLAG_ZF, SS};

use crate::bus::{Pc98Bus, ROM_SIZE};

pub const HLE_TRAP_VEC: u8 = 0xF0;
pub const STUB_BASE_OFF: u16 = 0x0100;

// PC-98 BDA (BIOS Data Area) addresses in segment 0000h.
pub const BDA_EXPMMSZ: u32 = 0x0401;     // u8 (extended RAM above 1 MB in 128 KB units)
pub const BDA_BIOS_FLAG0: u32 = 0x0500;
pub const BDA_BIOS_FLAG1: u32 = 0x0501;
pub const BDA_KB_BUF: u32 = 0x0502;      // 16 x u16 ring buffer (0x0502..0x0521)
pub const BDA_KB_HEAD: u32 = 0x0524;     // u16
pub const BDA_KB_TAIL: u32 = 0x0526;     // u16
pub const BDA_KB_COUNT: u32 = 0x0528;    // u8
pub const BDA_KEY_MATRIX: u32 = 0x052A;  // 15 bytes (0x052A..0x0538)
pub const BDA_SHIFT_STS: u32 = 0x053A;   // u8
pub const BDA_CRT_STS: u32 = 0x053C;     // u8
pub const BDA_CRT_RASTER: u32 = 0x054C;  // u8
pub const BDA_DISK_EQUIP: u32 = 0x055C;  // u16
pub const BDA_DISK_BOOT: u32 = 0x0584;   // u8 (DA/UA of boot device)
pub const BDA_TICK_COUNT: u32 = 0x058C;  // u32 timer ticks

/// Build the 64 KB clean-room HLE BIOS ROM image.
pub fn build_hle_bios_rom() -> Vec<u8> {
    let mut rom = vec![0xCFu8; ROM_SIZE]; // Default IRET everywhere
    // F000:0000: POST & IPL boot trap (INT 0xF0; db 0xFF; HLT)
    rom[0] = 0xCD;
    rom[1] = HLE_TRAP_VEC;
    rom[2] = 0xFF;
    rom[3] = 0xF4;

    // F000:0100 + vec * 4: 4-byte stub for each vector `INT 0xF0; db vec; IRET`
    for v in 0..=255u16 {
        let off = STUB_BASE_OFF as usize + (v as usize) * 4;
        rom[off] = 0xCD;
        rom[off + 1] = HLE_TRAP_VEC;
        rom[off + 2] = v as u8;
        rom[off + 3] = 0xCF;
    }

    // F000:FFF0: Reset vector -> far JMP F000:0000
    rom[0xFFF0..0xFFF5].copy_from_slice(&[0xEA, 0x00, 0x00, 0x00, 0xF0]);
    rom
}

/// Update stacked caller FLAGS word (`SS:[SP+4]`) so `IRET` preserves CF/ZF/etc.
fn sync_iret_flags(bus: &mut Pc98Bus, cpu: &Cpu, cf: bool, zf: Option<bool>) {
    let sp = cpu.sp() as u32;
    let flags_addr = cpu.linear_addr(SS, sp.wrapping_add(4));
    let mut flags = bus.read_u16(flags_addr);
    if cf {
        flags |= FLAG_CF as u16;
    } else {
        flags &= !(FLAG_CF as u16);
    }
    if let Some(z) = zf {
        if z {
            flags |= FLAG_ZF as u16;
        } else {
            flags &= !(FLAG_ZF as u16);
        }
    }
    bus.write_u16(flags_addr, flags);
}

fn push_kb_entry(bus: &mut Pc98Bus, scan: u8, ascii: u8) {
    let count = bus.read_u8(BDA_KB_COUNT);
    if count >= 16 {
        return;
    }
    let tail = bus.read_u16(BDA_KB_TAIL);
    let word = (ascii as u16) | ((scan as u16) << 8);
    bus.write_u16(tail as u32, word);
    let mut next_tail = tail + 2;
    if next_tail >= (BDA_KB_BUF as u16) + 32 {
        next_tail = BDA_KB_BUF as u16;
    }
    bus.write_u16(BDA_KB_TAIL, next_tail);
    bus.write_u8(BDA_KB_COUNT, count + 1);
}

fn peek_kb_entry(bus: &mut Pc98Bus) -> Option<u16> {
    if bus.read_u8(BDA_KB_COUNT) == 0 {
        return None;
    }
    let head = bus.read_u16(BDA_KB_HEAD);
    Some(bus.read_u16(head as u32))
}

fn pop_kb_entry(bus: &mut Pc98Bus) -> Option<u16> {
    let count = bus.read_u8(BDA_KB_COUNT);
    if count == 0 {
        return None;
    }
    let head = bus.read_u16(BDA_KB_HEAD);
    let word = bus.read_u16(head as u32);
    let mut next_head = head + 2;
    if next_head >= (BDA_KB_BUF as u16) + 32 {
        next_head = BDA_KB_BUF as u16;
    }
    bus.write_u16(BDA_KB_HEAD, next_head);
    bus.write_u8(BDA_KB_COUNT, count - 1);
    Some(word)
}

/// Convert PC-98 make scan code + shift state to ASCII character.
pub fn pc98_scancode_to_ascii(scan: u8, shift: bool) -> u8 {
    match scan {
        0x00 => 0x1B, // ESC
        0x01 => if shift { b'!' } else { b'1' },
        0x02 => if shift { b'"' } else { b'2' },
        0x03 => if shift { b'#' } else { b'3' },
        0x04 => if shift { b'$' } else { b'4' },
        0x05 => if shift { b'%' } else { b'5' },
        0x06 => if shift { b'&' } else { b'6' },
        0x07 => if shift { b'\'' } else { b'7' },
        0x08 => if shift { b'(' } else { b'8' },
        0x09 => if shift { b')' } else { b'9' },
        0x0A => b'0',
        0x0B => if shift { b'=' } else { b'-' },
        0x0C => if shift { b'`' } else { b'^' },
        0x0D => if shift { b'|' } else { b'\\' },
        0x0E => 0x08, // BS
        0x0F => 0x09, // TAB
        0x10 => if shift { b'Q' } else { b'q' },
        0x11 => if shift { b'W' } else { b'w' },
        0x12 => if shift { b'E' } else { b'e' },
        0x13 => if shift { b'R' } else { b'r' },
        0x14 => if shift { b'T' } else { b't' },
        0x15 => if shift { b'Y' } else { b'y' },
        0x16 => if shift { b'U' } else { b'u' },
        0x17 => if shift { b'I' } else { b'i' },
        0x18 => if shift { b'O' } else { b'o' },
        0x19 => if shift { b'P' } else { b'p' },
        0x1A => if shift { b'~' } else { b'@' },
        0x1B => if shift { b'{' } else { b'[' },
        0x1C => 0x0D, // Enter (CR)
        0x1D => if shift { b'A' } else { b'a' },
        0x1E => if shift { b'S' } else { b's' },
        0x1F => if shift { b'D' } else { b'd' },
        0x20 => if shift { b'F' } else { b'f' },
        0x21 => if shift { b'G' } else { b'g' },
        0x22 => if shift { b'H' } else { b'h' },
        0x23 => if shift { b'J' } else { b'j' },
        0x24 => if shift { b'K' } else { b'k' },
        0x25 => if shift { b'L' } else { b'l' },
        0x26 => if shift { b'+' } else { b';' },
        0x27 => if shift { b'*' } else { b':' },
        0x28 => if shift { b'}' } else { b']' },
        0x29 => if shift { b'Z' } else { b'z' },
        0x2A => if shift { b'X' } else { b'x' },
        0x2B => if shift { b'C' } else { b'c' },
        0x2C => if shift { b'V' } else { b'v' },
        0x2D => if shift { b'B' } else { b'b' },
        0x2E => if shift { b'N' } else { b'n' },
        0x2F => if shift { b'M' } else { b'm' },
        0x30 => if shift { b'<' } else { b',' },
        0x31 => if shift { b'>' } else { b'.' },
        0x32 => if shift { b'?' } else { b'/' },
        0x33 => b'_',
        0x34 => b' ',
        _ => 0x00,
    }
}

/// Convert an ASCII character into `(pc98_scan_code, needs_shift)`.
pub fn ascii_to_pc98_scancode(ch: char) -> Option<(u8, bool)> {
    let pair = match ch {
        '\x1B' => (0x00, false),
        '1' => (0x01, false), '!' => (0x01, true),
        '2' => (0x02, false), '"' => (0x02, true),
        '3' => (0x03, false), '#' => (0x03, true),
        '4' => (0x04, false), '$' => (0x04, true),
        '5' => (0x05, false), '%' => (0x05, true),
        '6' => (0x06, false), '&' => (0x06, true),
        '7' => (0x07, false), '\'' => (0x07, true),
        '8' => (0x08, false), '(' => (0x08, true),
        '9' => (0x09, false), ')' => (0x09, true),
        '0' => (0x0A, false),
        '-' => (0x0B, false), '=' => (0x0B, true),
        '^' => (0x0C, false), '`' => (0x0C, true),
        '\\' => (0x0D, false), '|' => (0x0D, true),
        '\x08' => (0x0E, false),
        '\t' => (0x0F, false),
        'q' => (0x10, false), 'Q' => (0x10, true),
        'w' => (0x11, false), 'W' => (0x11, true),
        'e' => (0x12, false), 'E' => (0x12, true),
        'r' => (0x13, false), 'R' => (0x13, true),
        't' => (0x14, false), 'T' => (0x14, true),
        'y' => (0x15, false), 'Y' => (0x15, true),
        'u' => (0x16, false), 'U' => (0x16, true),
        'i' => (0x17, false), 'I' => (0x17, true),
        'o' => (0x18, false), 'O' => (0x18, true),
        'p' => (0x19, false), 'P' => (0x19, true),
        '@' => (0x1A, false), '~' => (0x1A, true),
        '[' => (0x1B, false), '{' => (0x1B, true),
        '\r' | '\n' => (0x1C, false),
        'a' => (0x1D, false), 'A' => (0x1D, true),
        's' => (0x1E, false), 'S' => (0x1E, true),
        'd' => (0x1F, false), 'D' => (0x1F, true),
        'f' => (0x20, false), 'F' => (0x20, true),
        'g' => (0x21, false), 'G' => (0x21, true),
        'h' => (0x22, false), 'H' => (0x22, true),
        'j' => (0x23, false), 'J' => (0x23, true),
        'k' => (0x24, false), 'K' => (0x24, true),
        'l' => (0x25, false), 'L' => (0x25, true),
        ';' => (0x26, false), '+' => (0x26, true),
        ':' => (0x27, false), '*' => (0x27, true),
        ']' => (0x28, false), '}' => (0x28, true),
        'z' => (0x29, false), 'Z' => (0x29, true),
        'x' => (0x2A, false), 'X' => (0x2A, true),
        'c' => (0x2B, false), 'C' => (0x2B, true),
        'v' => (0x2C, false), 'V' => (0x2C, true),
        'b' => (0x2D, false), 'B' => (0x2D, true),
        'n' => (0x2E, false), 'N' => (0x2E, true),
        'm' => (0x2F, false), 'M' => (0x2F, true),
        ',' => (0x30, false), '<' => (0x30, true),
        '.' => (0x31, false), '>' => (0x31, true),
        '/' => (0x32, false), '?' => (0x32, true),
        '_' => (0x33, false),
        ' ' => (0x34, false),
        _ => return None,
    };
    Some(pair)
}

fn clear_tvram(bus: &mut Pc98Bus, ch: u8, attr: u8) {
    for cell in 0..2000 {
        bus.write_tvram_char_u16(cell, ch as u16);
        let off = cell * 2;
        bus.tvram_attr[off] = attr;
        bus.tvram_attr[off + 1] = 0;
    }
}

fn write_banner_line(bus: &mut Pc98Bus, row: usize, col: usize, s: &str, attr: u8) {
    for (i, b) in s.bytes().enumerate() {
        let cell = row * 80 + col + i;
        bus.write_tvram_char_u16(cell, b as u16);
        bus.tvram_attr[cell * 2] = attr;
    }
}

/// Clean-room HLE POST & FDD IPL loader (called by `F000:0000`).
fn hle_post_and_boot(bus: &mut Pc98Bus, cpu: &mut Cpu) {
    // Initialize IVT: point every vector to its F000 stub.
    for v in 0..=255u16 {
        let ivt = (v as u32) * 4;
        bus.write_u16(ivt, STUB_BASE_OFF + v * 4);
        bus.write_u16(ivt + 2, 0xF000);
    }

    // Initialize Master & Slave 8259A PIC (PC-98 defaults: 0x08 / 0x10, cascade IRQ7).
    bus.pic.write_port(0x00, 0x11);
    bus.pic.write_port(0x02, 0x08);
    bus.pic.write_port(0x02, 0x80);
    bus.pic.write_port(0x02, 0x01);
    bus.pic.write_port(0x02, 0x7C); // unmask IRQ0 (timer), IRQ1 (KB), IRQ7 (cascade)

    bus.pic.write_port(0x08, 0x11);
    bus.pic.write_port(0x0A, 0x10);
    bus.pic.write_port(0x0A, 0x07);
    bus.pic.write_port(0x0A, 0x01);
    bus.pic.write_port(0x0A, 0xFF);

    // Initialize PIT Ch0 (~100 Hz tick) and Ch1 (BEEP muted).
    bus.pit.write_port(0x77, 0x34);
    bus.pit.write_port(0x71, 0xE0); // ~19968 = 100 Hz
    bus.pit.write_port(0x71, 0x4D);
    bus.pit.write_port(0x77, 0x76);
    bus.io_write_u8(0x37, 0x07); // BEEP OFF

    // Clear BDA work area 0x0400..0x0600.
    for a in 0x0400..0x0600 {
        bus.write_u8(a, 0);
    }
    bus.write_u8(BDA_BIOS_FLAG0, 0x63);
    bus.write_u8(BDA_BIOS_FLAG1, 0x04); // 640 KB, Normal mode (bit 3 MUST be 0: 1 = Hi-Reso 0xE000!)
    let ext_128k = (bus.ext_ram.len() / (128 * 1024)).min(255) as u8;
    bus.write_u8(BDA_EXPMMSZ, ext_128k);
    bus.write_u16(BDA_KB_HEAD, BDA_KB_BUF as u16);
    bus.write_u16(BDA_KB_TAIL, BDA_KB_BUF as u16);
    bus.write_u8(BDA_KB_COUNT, 0);
    bus.write_u8(BDA_CRT_STS, 0x80); // 80x25 color
    bus.write_u8(BDA_CRT_RASTER, 0x0F);
    let equip = bus.fdd.disk_equip_mask() | bus.ide.disk_equip_mask();
    bus.write_u16(BDA_DISK_EQUIP, equip);

    // Text screen defaults.
    bus.gdc.display_enabled = true;
    bus.gdc.cursor_enabled = true;
    bus.gdc.cursor_addr = 0;
    bus.gdc.pitch = 80;
    bus.graphics_enabled = false;
    clear_tvram(bus, b' ', 0xE1);

    // Boot from FDD0 -> load CHS (0, 0, 1) to 1FC0:0000.
    if let (Some(disk), Some(daua)) = (bus.fdd.disk(0), bus.fdd.boot_daua(0)) {
        let sec_size = disk.geom.sector_size as usize;
        let mut buf = vec![0u8; sec_size];
        if disk.read_chs(0, 0, 1, &mut buf).is_ok() {
            bus.write_u8(BDA_DISK_BOOT, daua);
            for (i, &b) in buf.iter().enumerate() {
                bus.write_u8(0x1FC00 + (i as u32), b);
            }
            cpu.regs = [0; 8];
            cpu.set_al(daua);
            cpu.set_reg8(2, daua); // DL
            cpu.load_seg_real(CS, 0x1FC0);
            cpu.load_seg_real(DS, 0x0000);
            cpu.load_seg_real(ES, 0x1FC0);
            cpu.load_seg_real(SS, 0x0000);
            cpu.set_sp(0x7C00);
            cpu.eip = 0x0000;
            cpu.set_flag(FLAG_IF, true);
            return;
        }
    }

    // Fallback: boot from HDD0 -> load LBA 0 (512 bytes) to 1FE0:0000.
    if let Some(hdd) = bus.ide.disk(0) {
        let mut buf = [0u8; 512];
        if hdd.read_lba(0, &mut buf).is_ok() {
            let daua = 0x80u8;
            bus.write_u8(BDA_DISK_BOOT, daua);
            for (i, &b) in buf.iter().enumerate() {
                bus.write_u8(0x1FE00 + (i as u32), b);
            }
            cpu.regs = [0; 8];
            cpu.set_al(daua);
            cpu.set_reg8(2, daua); // DL
            cpu.load_seg_real(CS, 0x1FE0);
            cpu.load_seg_real(DS, 0x0000);
            cpu.load_seg_real(ES, 0x1FE0);
            cpu.load_seg_real(SS, 0x0000);
            cpu.set_sp(0x7C00);
            cpu.eip = 0x0000;
            cpu.set_flag(FLAG_IF, true);
            return;
        }
    }

    write_banner_line(bus, 1, 2, "esp32-pc98 HLE BIOS: No bootable FDD0 or HDD0.", 0xC1);
    cpu.halted = true;
}

/// Handle `INT 0xF0` issued from the `F000` HLE BIOS ROM stubs.
pub fn handle_hle_trap(bus: &mut Pc98Bus, cpu: &mut Cpu) -> bool {
    if cpu.segs[CS].selector != 0xF000 {
        return false;
    }
    let vec = cpu.mem_read_u8(bus, CS, cpu.eip);
    cpu.eip = cpu.eip.wrapping_add(1);

    if vec == 0xFF {
        hle_post_and_boot(bus, cpu);
        return true;
    }

    dispatch_bios_int(bus, cpu, vec);
    true
}

fn record_trace(bus: &mut Pc98Bus, vec: u8, ax: u16) {
    if bus.bios_trace.len() < 64 {
        let entry = (vec, ax);
        if !bus.bios_trace.contains(&entry) {
            bus.bios_trace.push(entry);
        }
    }
}

fn dispatch_bios_int(bus: &mut Pc98Bus, cpu: &mut Cpu, vec: u8) {
    match vec {
        // ---- INT 08h: IRQ0 Timer ----
        0x08 => {
            let t = bus.read_u32(BDA_TICK_COUNT);
            bus.write_u32(BDA_TICK_COUNT, t.wrapping_add(1));
            bus.pic.write_port(0x00, 0x20);
        }

        // ---- INT 09h: IRQ1 Keyboard ----
        0x09 => {
            let (raw, has_more) = bus.kb.read_data();
            let pressed = (raw & 0x80) == 0;
            let scan = raw & 0x7F;
            let group = (scan >> 3) as u32;
            let bit = 1u8 << (scan & 7);
            if group < 15 {
                let addr = BDA_KEY_MATRIX + group;
                let cur = bus.read_u8(addr);
                bus.write_u8(addr, if pressed { cur | bit } else { cur & !bit });
            }
            // Shift status at 0x053A (bit 0 = SHIFT, bit 2 = CAPS, bit 4 = CTRL).
            let mut shift_sts = bus.read_u8(BDA_SHIFT_STS);
            match scan {
                0x70 => {
                    if pressed { shift_sts |= 0x01; } else { shift_sts &= !0x01; }
                }
                0x71 => {
                    if pressed { shift_sts ^= 0x04; }
                }
                0x74 => {
                    if pressed { shift_sts |= 0x10; } else { shift_sts &= !0x10; }
                }
                _ => {}
            }
            bus.write_u8(BDA_SHIFT_STS, shift_sts);

            if pressed && scan < 0x70 {
                let shifted = (shift_sts & 0x01) != 0;
                let mut ch = pc98_scancode_to_ascii(scan, shifted);
                if (shift_sts & 0x10) != 0 && ch.is_ascii_alphabetic() {
                    ch = ch.to_ascii_uppercase() - b'A' + 1; // Ctrl+A..Z
                }
                push_kb_entry(bus, scan, ch);
            }

            if has_more {
                bus.pic.raise_irq(1);
            } else {
                bus.pic.lower_irq(1);
            }
            bus.pic.write_port(0x00, 0x20);
        }

        // ---- INT 0Ah: IRQ2 VSYNC ----
        0x0A => {
            bus.pic.write_port(0x00, 0x20);
        }

        // ---- INT 18h: Keyboard & CRT BIOS ----
        0x18 => {
            let ah = cpu.ah();
            match ah {
                0x00 => {
                    // Blocking key read: if empty, rewind IP to `INT 0xF0; db 0x18` and HLT.
                    if let Some(word) = pop_kb_entry(bus) {
                        cpu.set_ax(word);
                    } else {
                        cpu.eip = cpu.eip.wrapping_sub(3);
                        cpu.set_flag(FLAG_IF, true);
                        cpu.halted = true;
                    }
                }
                0x01 => {
                    if let Some(word) = peek_kb_entry(bus) {
                        cpu.set_ax(word);
                        cpu.set_reg8(7, 1); // BH = 1 (available)
                    } else {
                        cpu.set_reg8(7, 0); // BH = 0 (empty)
                    }
                }
                0x02 => {
                    let s = bus.read_u8(BDA_SHIFT_STS);
                    cpu.set_al(s);
                }
                0x03 => {
                    bus.write_u16(BDA_KB_HEAD, BDA_KB_BUF as u16);
                    bus.write_u16(BDA_KB_TAIL, BDA_KB_BUF as u16);
                    bus.write_u8(BDA_KB_COUNT, 0);
                }
                0x04 => {
                    let grp = cpu.al();
                    let val = if grp < 15 { bus.read_u8(BDA_KEY_MATRIX + grp as u32) } else { 0 };
                    cpu.set_ah(val);
                }
                0x05 => {
                    if let Some(word) = pop_kb_entry(bus) {
                        cpu.set_ax(word);
                        cpu.set_reg8(7, 1);
                    } else {
                        cpu.set_reg8(7, 0);
                    }
                }
                0x0A => {
                    bus.write_u8(BDA_CRT_STS, cpu.al());
                }
                0x0B => {
                    let s = bus.read_u8(BDA_CRT_STS);
                    cpu.set_al(s);
                }
                0x0C => bus.gdc.display_enabled = true,
                0x0D => bus.gdc.display_enabled = false,
                0x0E => {
                    bus.gdc.scroll_start = cpu.dx() / 2;
                }
                0x0F => {
                    // Set multiple display areas (ignore beyond area 0)
                }
                0x10 => {
                    bus.gdc.cursor_blink = cpu.al() == 0;
                }
                0x11 => bus.gdc.cursor_enabled = true,
                0x12 => bus.gdc.cursor_enabled = false,
                0x13 => {
                    bus.gdc.cursor_addr = cpu.dx() / 2;
                }
                0x14 => {
                    // Read font pattern into BX:CX for code DX.
                    let seg = cpu.bx() as u32;
                    let off = cpu.cx() as u32;
                    let base = (seg << 4).wrapping_add(off);
                    let dx = cpu.dx();
                    if (dx >> 8) == 0 {
                        let ch = dx as u8;
                        bus.write_u8(base, 0x01);
                        bus.write_u8(base + 1, 0x02);
                        for r in 0..16u8 {
                            let row = bus.font.ank_row(ch, r);
                            bus.write_u8(base + 2 + r as u32, row);
                        }
                    } else {
                        let jis_hi = (dx >> 8) as u8;
                        let jis_lo = (dx & 0xFF) as u8;
                        bus.write_u8(base, 0x02);
                        bus.write_u8(base + 1, 0x02);
                        for r in 0..16u8 {
                            let w = bus.font.kanji_row(jis_hi, jis_lo, r);
                            bus.write_u8(base + 2 + (r as u32) * 2, (w >> 8) as u8);
                            bus.write_u8(base + 3 + (r as u32) * 2, w as u8);
                        }
                    }
                }
                0x16 => {
                    clear_tvram(bus, cpu.reg8(2), cpu.reg8(6)); // DL char, DH attr
                }
                0x17 => bus.io_write_u8(0x37, 0x06), // BEEP ON
                0x18 => bus.io_write_u8(0x37, 0x07), // BEEP OFF
                0x40 => bus.graphics_enabled = true,
                0x41 => bus.graphics_enabled = false,
                0x42 => {
                    bus.analog_mode = (cpu.reg8(5) & 0xC0) == 0xC0; // CH
                }
                _ => {
                    record_trace(bus, vec, cpu.ax());
                }
            }
        }

        // ---- INT 19h (RS-232C) / INT 1Ah (Printer) ----
        0x19 | 0x1A => {
            cpu.set_ah(0x00);
            sync_iret_flags(bus, cpu, false, None);
        }

        // ---- INT 1Bh: Disk BIOS (FDD + IDE HDD) ----
        0x1B => {
            let ah = cpu.ah();
            let al = cpu.al();
            let cmd = ah & 0x0F;
            let kind = al & 0xF0;

            // IDE HDD DA/UA 0x80..=0x81 (and reject unsupported SCSI 0xA0/0xC0).
            if kind == 0x80 {
                let hdd_unit = (al & 0x01) as usize;
                let err: Option<u8> = match cmd {
                    0x00 | 0x01 | 0x03 | 0x07 | 0x0E => {
                        if bus.ide.disk(hdd_unit).is_some() { None } else { Some(0x60) }
                    }
                    // Sense drive status (AH=0x04 or 0x84: returns CHS geometry in CX/DX/BX)
                    0x04 => {
                        if let Some(d) = bus.ide.disk(hdd_unit) {
                            let cyls = d.geom.cylinders;
                            let heads = d.geom.heads;
                            let spt = d.geom.sectors_per_track;
                            let ss = d.geom.sector_size;
                            cpu.set_bx(ss);
                            cpu.set_cx(cyls);
                            cpu.set_reg8(6, heads); // DH = heads
                            cpu.set_reg8(2, spt);   // DL = sectors per track
                            cpu.set_ah(0x00);
                            sync_iret_flags(bus, cpu, false, None);
                            return;
                        }
                        Some(0x60)
                    }
                    // Write Data (ES:BP, BX=bytes, LBA if bit 7 of AH set, else CHS)
                    0x05 => {
                        let len = cpu.bx() as usize;
                        let base = cpu.linear_addr(ES, cpu.bp() as u32);
                        let mut buf = vec![0u8; len];
                        for i in 0..len {
                            buf[i] = bus.read_u8(base.wrapping_add(i as u32));
                        }
                        if (ah & 0x80) != 0 {
                            let lba = (cpu.cx() as u32) | ((cpu.dx() as u32) << 16);
                            match bus.ide.disk_mut(hdd_unit) {
                                Some(d) => d.write_lba(lba, &buf).err(),
                                None => Some(0x60),
                            }
                        } else {
                            let c = cpu.cx();
                            let h = cpu.reg8(6); // DH
                            let s = cpu.reg8(2).saturating_add(1); // DL (0-based in PC-98 HDD INT 1Bh)
                            match bus.ide.disk_mut(hdd_unit) {
                                Some(d) => d.write_chs(c, h, s, &buf).err(),
                                None => Some(0x60),
                            }
                        }
                    }
                    // Read Data (ES:BP, BX=bytes, LBA if bit 7 of AH set, else CHS)
                    0x06 => {
                        let len = cpu.bx() as usize;
                        let base = cpu.linear_addr(ES, cpu.bp() as u32);
                        let mut buf = vec![0u8; len];
                        let res = if (ah & 0x80) != 0 {
                            let lba = (cpu.cx() as u32) | ((cpu.dx() as u32) << 16);
                            match bus.ide.disk(hdd_unit) {
                                Some(d) => d.read_lba(lba, &mut buf),
                                None => Err(0x60),
                            }
                        } else {
                            let c = cpu.cx();
                            let h = cpu.reg8(6); // DH
                            let s = cpu.reg8(2).saturating_add(1); // DL (0-based in PC-98 HDD INT 1Bh)
                            match bus.ide.disk(hdd_unit) {
                                Some(d) => d.read_chs(c, h, s, &mut buf),
                                None => Err(0x60),
                            }
                        };
                        match res {
                            Ok(()) => {
                                for (i, &b) in buf.iter().enumerate() {
                                    bus.write_u8(base.wrapping_add(i as u32), b);
                                }
                                None
                            }
                            Err(e) => Some(e),
                        }
                    }
                    _ => {
                        record_trace(bus, vec, cpu.ax());
                        Some(0x20)
                    }
                };
                if let Some(code) = err {
                    cpu.set_ah(code);
                    sync_iret_flags(bus, cpu, true, None);
                } else {
                    cpu.set_ah(0x00);
                    sync_iret_flags(bus, cpu, false, None);
                }
                return;
            }
            if kind == 0xA0 || kind == 0xC0 {
                cpu.set_ah(0x60);
                sync_iret_flags(bus, cpu, true, None);
                return;
            }
            let unit = (al & 0x03) as usize;

            let err: Option<u8> = match cmd {
                // Seek, Verify, Initialize, Recalibrate, Set mode
                0x00 | 0x01 | 0x03 | 0x07 | 0x0E => {
                    if bus.fdd.disk(unit).is_some() { None } else { Some(0x60) }
                }
                // Sense drive status
                0x04 => {
                    if let Some(d) = bus.fdd.disk(unit) {
                        let status = if d.geom.is_144 { 0x01 } else { 0x00 };
                        cpu.set_ah(status);
                        sync_iret_flags(bus, cpu, false, None);
                        return;
                    }
                    Some(0x60)
                }
                // Write Data (`ES:BP` buffer, `BX` byte length, `CL`=C, `DH`=H, `DL`=R, `CH`=N)
                0x05 => {
                    let len = cpu.bx() as usize;
                    let c = cpu.reg8(1) as u16; // CL
                    let h = cpu.reg8(6);        // DH
                    let r = cpu.reg8(2);        // DL
                    let base = cpu.linear_addr(ES, cpu.bp() as u32);
                    let mut buf = vec![0u8; len];
                    for i in 0..len {
                        buf[i] = bus.read_u8(base.wrapping_add(i as u32));
                    }
                    bus.fdd.write_chs(unit, c, h, r, &buf).err()
                }
                // Read Data (`ES:BP` buffer, `BX` byte length, `CL`=C, `DH`=H, `DL`=R, `CH`=N)
                0x06 => {
                    let len = cpu.bx() as usize;
                    let c = cpu.reg8(1) as u16; // CL
                    let h = cpu.reg8(6);        // DH
                    let r = cpu.reg8(2);        // DL
                    let base = cpu.linear_addr(ES, cpu.bp() as u32);
                    let mut buf = vec![0u8; len];
                    match bus.fdd.read_chs(unit, c, h, r, &mut buf) {
                        Ok(()) => {
                            for (i, &b) in buf.iter().enumerate() {
                                bus.write_u8(base.wrapping_add(i as u32), b);
                            }
                            None
                        }
                        Err(e) => Some(e),
                    }
                }
                // Read ID
                0x0A => {
                    if let Some(d) = bus.fdd.disk(unit) {
                        cpu.set_reg8(5, d.geom.n_code); // CH = N
                        cpu.set_reg8(1, 0);             // CL = C
                        cpu.set_reg8(6, 0);             // DH = H
                        cpu.set_reg8(2, 1);             // DL = R
                        None
                    } else {
                        Some(0x60)
                    }
                }
                _ => {
                    record_trace(bus, vec, cpu.ax());
                    Some(0x20)
                }
            };

            if let Some(code) = err {
                cpu.set_ah(code);
                sync_iret_flags(bus, cpu, true, None);
            } else {
                cpu.set_ah(0x00);
                sync_iret_flags(bus, cpu, false, None);
            }
        }

        // ---- INT 1Ch: Calendar / Clock BIOS ----
        0x1C => match cpu.ah() {
            0x00 => {
                // Write 6 BCD bytes to ES:BX (year, month<<4|dow, day, hour, min, sec).
                let base = cpu.linear_addr(ES, cpu.bx() as u32);
                let secs = ((bus.frame_count / 56) % 60) as u8;
                let sec_bcd = ((secs / 10) << 4) | (secs % 10);
                bus.rtc_bcd[5] = sec_bcd;
                for i in 0..6 {
                    let b = bus.rtc_bcd[i];
                    bus.write_u8(base.wrapping_add(i as u32), b);
                }
            }
            0x01 => {
                let base = cpu.linear_addr(ES, cpu.bx() as u32);
                for i in 0..6 {
                    bus.rtc_bcd[i] = bus.read_u8(base.wrapping_add(i as u32));
                }
            }
            _ => {
                record_trace(bus, vec, cpu.ax());
            }
        },

        // ---- INT 1Fh: Extended BIOS ----
        0x1F => {
            sync_iret_flags(bus, cpu, true, None);
        }

        // ---- Other vectors: clean no-op ----
        _ => {
            record_trace(bus, vec, cpu.ax());
        }
    }
}
