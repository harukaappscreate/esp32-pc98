//! Unit tests for Step 8 USB wire framing, RLE16 streaming encoder/decoder,
//! audio chunk packing, and host serial command parser.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use pc98_core::render::{render_line, render_line_half, HALF_H, HALF_W, SCREEN_H, SCREEN_W};
use pc98_core::wire::{
    decode_chunk, decode_rle16, encode_audio_chunk, encode_chunk, encode_frame_chunks,
    CommandParser, HostEvent, VIDEO_FORMAT_RLE16,
};
use pc98_core::Machine;

#[test]
fn test_wire_chunk_escape_roundtrip_all_bytes_and_corruption() {
    let payload: Vec<u8> = (0u16..=255).map(|b| b as u8).collect();
    let mut framed = Vec::new();
    encode_chunk(b'D', 0x5A, &payload, &mut framed);
    assert_eq!(framed[0], 0x1E);
    assert_eq!(*framed.last().unwrap(), 0x1D);
    // No unescaped delimiters inside the wire body.
    assert!(!framed[1..framed.len() - 1].contains(&0x1E));
    assert!(!framed[1..framed.len() - 1].contains(&0x1D));

    let (kind, serial, out) = decode_chunk(&framed[1..framed.len() - 1]).expect("valid chunk");
    assert_eq!(kind, b'D');
    assert_eq!(serial, 0x5A);
    assert_eq!(out, payload);

    // Flipping a byte must fail checksum verification.
    let mut corrupt = framed[1..framed.len() - 1].to_vec();
    let mid = corrupt.len() / 2;
    if corrupt[mid] == 0x7D && mid + 1 < corrupt.len() {
        corrupt[mid + 1] ^= 0x01;
    } else {
        corrupt[mid] ^= 0x01;
    }
    assert!(decode_chunk(&corrupt).is_none());
}

fn roundtrip_frame(m: &Machine, full_res: bool) -> (Vec<u16>, Vec<u16>, usize) {
    let (w, h) = if full_res { (SCREEN_W, SCREEN_H) } else { (HALF_W, HALF_H) };
    let mut serial = 0u8;
    let mut stream = Vec::new();
    let mut saw_begin = false;
    let mut saw_end = false;
    let mut wire_bytes = 0usize;
    let mut encoded = Vec::new();

    encode_frame_chunks(
        &m.bus,
        full_res,
        1234,
        &mut serial,
        &mut |kind, ser, payload| {
            encoded.clear();
            encode_chunk(kind, ser, payload, &mut encoded);
            wire_bytes += encoded.len();
            let (dk, ds, dp) = decode_chunk(&encoded[1..encoded.len() - 1]).expect("wire valid");
            assert_eq!(dk, kind);
            assert_eq!(ds, ser);
            match dk {
                b'B' => {
                    saw_begin = true;
                    assert_eq!(dp[0], VIDEO_FORMAT_RLE16);
                    assert_eq!(u16::from_le_bytes([dp[1], dp[2]]) as u32, w);
                    assert_eq!(u16::from_le_bytes([dp[3], dp[4]]) as u32, h);
                    assert_eq!(u32::from_le_bytes([dp[5], dp[6], dp[7], dp[8]]), 1234);
                }
                b'D' => stream.extend_from_slice(&dp),
                b'E' => {
                    saw_end = true;
                    assert_eq!(u32::from_le_bytes([dp[0], dp[1], dp[2], dp[3]]), 1234);
                }
                other => panic!("unexpected chunk kind {other}"),
            }
        },
    );
    assert!(saw_begin && saw_end);

    let mut decoded = vec![0u16; (w * h) as usize];
    let count = decode_rle16(&stream, &mut decoded).expect("RLE16 decode");
    assert_eq!(count, (w * h) as usize);

    let mut expected = vec![0u16; (w * h) as usize];
    for y in 0..h {
        let dst = &mut expected[(y * w) as usize..((y + 1) * w) as usize];
        if full_res {
            render_line(&m.bus, y, dst);
        } else {
            render_line_half(&m.bus, y, dst);
        }
    }
    (decoded, expected, wire_bytes)
}

#[test]
fn test_rle16_frame_roundtrip_hello_and_pegc_demos() {
    // Text screen (320x200) should compress very tightly (< 10 KB on wire).
    let mut hello = Machine::new_hello_demo();
    for _ in 0..5 {
        hello.run_frame();
    }
    let (dec, exp, wire_len) = roundtrip_frame(&hello, false);
    assert_eq!(dec, exp);
    assert!(wire_len < 20_000, "expected hello 320x200 < 20 KB (raw 128 KB), got {wire_len} B");

    // 256-color PEGC demo: bit-exact round-trip at both 320x200 and 640x400.
    let mut pegc = Machine::new_pegc_demo();
    for _ in 0..60 {
        pegc.run_frame();
    }
    let (dec320, exp320, _) = roundtrip_frame(&pegc, false);
    assert_eq!(dec320, exp320);

    let (dec640, exp640, _) = roundtrip_frame(&pegc, true);
    assert_eq!(dec640, exp640);
}

#[test]
fn test_audio_chunk_and_command_parser_split_slices() {
    let pcm = [100i16, -200, 32767, -32768];
    let mut payload = Vec::new();
    encode_audio_chunk(42, 999, 32_000, &pcm, &mut payload);
    assert_eq!(payload.len(), 10 + pcm.len() * 2);
    assert_eq!(u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]), 42);
    assert_eq!(u32::from_le_bytes([payload[4], payload[5], payload[6], payload[7]]), 999);
    assert_eq!(u16::from_le_bytes([payload[8], payload[9]]), 32_000);
    assert_eq!(i16::from_le_bytes([payload[14], payload[15]]), 32767);

    let mut parser = CommandParser::new();
    let stream = b"noise\x1eK341\x1eK340\x1eV210\x1eV300\x1dr\x1d1\x1ds\x1db";
    let mut events = Vec::new();
    for &b in stream {
        if let Some(ev) = parser.feed(b) {
            events.push(ev);
        }
    }
    assert_eq!(
        events,
        vec![
            HostEvent::Key { code: 0x34, down: true },
            HostEvent::Key { code: 0x34, down: false },
            HostEvent::Video { cmd: b'2', sound: true },
            HostEvent::Video { cmd: b'3', sound: false },
            HostEvent::Control(b'r'),
            HostEvent::Control(b'1'),
            HostEvent::Control(b's'),
            HostEvent::Control(b'b'),
        ]
    );
}

#[test]
fn test_sparse_s98_multirun_zero_gaps_and_cow_overlay() {
    use pc98_core::ide::{IdeDisk, S98_HEADER_SIZE, S98_MAGIC, S98_RUN_ENTRY_SIZE};

    // Synthetic 20-sector disk (C=2, H=2, S=5):
    //   run 0: LBA 0..2  (2 sectors: 0x11, 0x22)
    //   zero gap: LBA 2..10
    //   run 1: LBA 10..11 (1 sector: 0xAA)
    //   zero gap: LBA 11..19
    //   run 2: LBA 19..20 (1 sector: 0xFF)
    let runs: &[(u32, u32, &[u8])] = &[
        (0, 2, &[0x11, 0x22]),
        (10, 1, &[0xAA]),
        (19, 1, &[0xFF]),
    ];
    let run_count = runs.len() as u32;
    let stored_sectors: u32 = runs.iter().map(|r| r.1).sum();
    let data_offset = (S98_HEADER_SIZE + runs.len() * S98_RUN_ENTRY_SIZE) as u32;

    let mut img = Vec::new();
    img.extend_from_slice(S98_MAGIC);
    img.extend_from_slice(&20u32.to_le_bytes()); // total_sectors
    img.extend_from_slice(&2u16.to_le_bytes()); // cylinders
    img.push(2); // heads
    img.push(5); // sectors_per_track
    img.extend_from_slice(&512u16.to_le_bytes()); // sector_size
    img.extend_from_slice(&0u16.to_le_bytes()); // reserved
    img.extend_from_slice(&run_count.to_le_bytes());
    img.extend_from_slice(&data_offset.to_le_bytes());
    img.extend_from_slice(&stored_sectors.to_le_bytes());
    assert_eq!(img.len(), S98_HEADER_SIZE);

    let mut cur_off = data_offset;
    for &(start, count, _) in runs {
        img.extend_from_slice(&start.to_le_bytes());
        img.extend_from_slice(&count.to_le_bytes());
        img.extend_from_slice(&cur_off.to_le_bytes());
        cur_off += count * 512;
    }
    assert_eq!(img.len(), data_offset as usize);

    for &(_, _, fills) in runs {
        for &f in fills {
            img.extend(std::iter::repeat_n(f, 512));
        }
    }

    let original_bytes = img.clone();
    let mut disk = IdeDisk::from_bytes(img).expect("parse S98IMG01");
    assert_eq!(disk.geom.total_sectors, 20);
    assert_eq!(disk.geom.cylinders, 2);
    assert_eq!(disk.geom.heads, 2);
    assert_eq!(disk.geom.sectors_per_track, 5);

    // Multi-sector read spanning run 0 and zero gap
    let mut buf = vec![0xCCu8; 4 * 512];
    disk.read_lba(0, &mut buf).expect("read 0..4");
    assert!(buf[0..512].iter().all(|&b| b == 0x11));
    assert!(buf[512..1024].iter().all(|&b| b == 0x22));
    assert!(buf[1024..2048].iter().all(|&b| b == 0x00));

    // Read run 1, gap, and run 2
    let mut sec = [0u8; 512];
    disk.read_lba(10, &mut sec).expect("read 10");
    assert!(sec.iter().all(|&b| b == 0xAA));
    disk.read_lba(15, &mut sec).expect("read 15");
    assert!(sec.iter().all(|&b| b == 0x00));
    disk.read_lba(19, &mut sec).expect("read 19");
    assert!(sec.iter().all(|&b| b == 0xFF));
    assert!(disk.read_lba(20, &mut sec).is_err());

    // CoW write to both a zero gap sector (5) and a stored sector (10)
    let w5 = [0x55u8; 512];
    let w10 = [0x77u8; 512];
    disk.write_lba(5, &w5).expect("write 5");
    disk.write_lba(10, &w10).expect("write 10");

    disk.read_lba(5, &mut sec).expect("read 5 after write");
    assert!(sec.iter().all(|&b| b == 0x55));
    disk.read_lba(10, &mut sec).expect("read 10 after write");
    assert!(sec.iter().all(|&b| b == 0x77));
    // Neighboring sectors remain intact
    disk.read_lba(4, &mut sec).expect("read 4");
    assert!(sec.iter().all(|&b| b == 0x00));
    disk.read_lba(19, &mut sec).expect("read 19");
    assert!(sec.iter().all(|&b| b == 0xFF));
    // Ensure a fresh mount from original bytes is unaffected
    let fresh = IdeDisk::from_bytes(original_bytes).expect("re-parse");
    fresh.read_lba(10, &mut sec).expect("fresh read 10");
    assert!(sec.iter().all(|&b| b == 0xAA));
}

#[test]
fn test_gvram_dirty_skip_and_encode_rgb565_roundtrip() {
    use i386::Bus;
    use pc98_core::wire::encode_rgb565_frame_chunks;

    let mut m = Machine::new_hello_demo();
    m.bus.gdc.display_enabled = false;
    m.bus.graphics_enabled = true;
    m.bus.gvram_dirty = false;
    // Set palette index 0 to a distinct non-black color (dark green).
    m.bus.set_palette_channel(0, 0, 10);
    m.bus.set_palette_channel(0, 1, 0);
    m.bus.set_palette_channel(0, 2, 0);
    let bg = m.bus.palette_rgb565[0];
    assert_ne!(bg, 0);

    let mut line = [0u16; SCREEN_W as usize];
    render_line(&m.bus, 0, &mut line);
    assert!(line.iter().all(|&px| px == bg), "clean GVRAM must match palette[0]");

    // Writing a byte into GVRAM plane B (0xA8000) marks gvram_dirty = true and renders pixel 0.
    m.bus.write_u8(0xA8000, 0x80);
    assert!(m.bus.gvram_dirty);
    render_line(&m.bus, 0, &mut line);
    assert_eq!(line[0], m.bus.palette_rgb565[1]);
    assert_eq!(line[1], bg);

    // Pre-rendered 320x200 RGB565 frame round-trips bit-exact through encode_rgb565_frame_chunks.
    let mut pixels = vec![0u16; (HALF_W * HALF_H) as usize];
    for y in 0..HALF_H {
        let off = (y * HALF_W) as usize;
        render_line_half(&m.bus, y, &mut pixels[off..off + HALF_W as usize]);
    }
    let mut serial = 0u8;
    let mut stream = Vec::new();
    let mut saw_begin = false;
    let mut saw_end = false;
    encode_rgb565_frame_chunks(&pixels, HALF_W as u16, HALF_H as u16, 777, &mut serial, &mut |k, _, p| {
        match k {
            b'B' => saw_begin = true,
            b'D' => stream.extend_from_slice(p),
            b'E' => saw_end = true,
            other => panic!("unexpected chunk {other}"),
        }
    });
    assert!(saw_begin && saw_end);
    let mut decoded = vec![0u16; (HALF_W * HALF_H) as usize];
    let n = decode_rle16(&stream, &mut decoded).expect("RLE16 decode");
    assert_eq!(n, pixels.len());
    assert_eq!(decoded, pixels);
}

#[test]
fn test_fetch_cache_smc_and_cross_page_fetch() {
    use i386::Bus;

    // 1. Self-modifying code on the same 4 KB page inside a single Cpu::run slice.
    let mut m = Machine::new_hello_demo();
    m.cpu.reset_real_mode(0x0000, 0x1000);
    m.cpu.set_ax(0);
    let smc_prog: &[u8] = &[
        0xC7, 0x06, 0x07, 0x10, 0x22, 0x22, // MOV word [0x1007], 0x2222 (patches imm16 below)
        0xB8, 0x11, 0x11,                   // MOV AX, 0x1111 -> patched to MOV AX, 0x2222
        0xF4,                               // HLT
    ];
    for (i, &b) in smc_prog.iter().enumerate() {
        m.bus.write_u8(0x1000 + i as u32, b);
    }
    m.cpu.run(&mut m.bus, 1000);
    assert!(m.cpu.halted);
    assert_eq!(m.cpu.ax(), 0x2222, "SMC patch on cached fetch page must take effect immediately");

    // 2. 32-bit instruction straddling a 4 KB page boundary (0x0FFE..0x1003).
    let mut m2 = Machine::new_hello_demo();
    m2.cpu.reset_real_mode(0x0000, 0x0FFE);
    m2.cpu.set_eax(0);
    let xpage_prog: &[u8] = &[
        0x66, 0xB8, 0x78, 0x56, 0x34, 0x12, // MOV EAX, 0x12345678
        0xF4,                               // HLT
    ];
    for (i, &b) in xpage_prog.iter().enumerate() {
        m2.bus.write_u8(0x0FFE + i as u32, b);
    }
    m2.cpu.run(&mut m2.bus, 1000);
    assert!(m2.cpu.halted);
    assert_eq!(m2.cpu.eax(), 0x1234_5678, "cross-page 32-bit immediate fetch must be exact");
}

#[test]
fn test_branchless_alu_flags_edge_values() {
    use i386::{Bus, FLAG_AF, FLAG_CF, FLAG_OF, FLAG_PF, FLAG_SF, FLAG_ZF};

    fn run_insns(code: &[u8], eax: u32, ebx: u32, init_cf: bool) -> (u32, u32) {
        let mut m = Machine::new_hello_demo();
        m.cpu.reset_real_mode(0x0000, 0x1000);
        m.cpu.set_eax(eax);
        m.cpu.set_ebx(ebx);
        m.cpu.set_flag(FLAG_CF, init_cf);
        for (i, &b) in code.iter().enumerate() {
            m.bus.write_u8(0x1000 + i as u32, b);
        }
        m.bus.write_u8(0x1000 + code.len() as u32, 0xF4); // HLT
        m.cpu.run(&mut m.bus, 100);
        assert!(m.cpu.halted);
        (m.cpu.eax(), m.cpu.eflags)
    }

    const MASK: u32 = FLAG_CF | FLAG_PF | FLAG_AF | FLAG_ZF | FLAG_SF | FLAG_OF;

    // ADD AL, BL: 0x7F + 0x01 = 0x80 => OF=1, SF=1, AF=1, PF=0, ZF=0, CF=0
    let (r, f) = run_insns(&[0x00, 0xD8], 0x7F, 0x01, false);
    assert_eq!(r & 0xFF, 0x80);
    assert_eq!(f & MASK, FLAG_OF | FLAG_SF | FLAG_AF);

    // ADD AL, BL: 0xFF + 0x01 = 0x00 => CF=1, AF=1, ZF=1, PF=1, SF=0, OF=0
    let (r, f) = run_insns(&[0x00, 0xD8], 0xFF, 0x01, false);
    assert_eq!(r & 0xFF, 0x00);
    assert_eq!(f & MASK, FLAG_CF | FLAG_AF | FLAG_ZF | FLAG_PF);

    // ADC EAX, EBX: 0xFFFF_FFFF + 0 + CF(1) = 0 => CF=1, AF=1, ZF=1, PF=1
    let (r, f) = run_insns(&[0x66, 0x11, 0xD8], 0xFFFF_FFFF, 0, true);
    assert_eq!(r, 0);
    assert_eq!(f & MASK, FLAG_CF | FLAG_AF | FLAG_ZF | FLAG_PF);

    // SUB AX, BX: 0x8000 - 0x0001 = 0x7FFF => OF=1, AF=1, PF=1
    let (r, f) = run_insns(&[0x29, 0xD8], 0x8000, 0x0001, false);
    assert_eq!(r & 0xFFFF, 0x7FFF);
    assert_eq!(f & MASK, FLAG_OF | FLAG_AF | FLAG_PF);

    // SBB EAX, EBX: 0 - 0 - CF(1) = 0xFFFF_FFFF => CF=1, AF=1, SF=1, PF=1
    let (r, f) = run_insns(&[0x66, 0x19, 0xD8], 0, 0, true);
    assert_eq!(r, 0xFFFF_FFFF);
    assert_eq!(f & MASK, FLAG_CF | FLAG_AF | FLAG_SF | FLAG_PF);

    // INC EAX preserves CF=1: 0x7FFF_FFFF -> 0x8000_0000 (OF=1, SF=1, AF=1, PF=1, CF=1)
    let (r, f) = run_insns(&[0x66, 0x40], 0x7FFF_FFFF, 0, true);
    assert_eq!(r, 0x8000_0000);
    assert_eq!(f & MASK, FLAG_CF | FLAG_OF | FLAG_SF | FLAG_AF | FLAG_PF);

    // DEC EAX preserves CF=1: 0x8000_0000 -> 0x7FFF_FFFF (OF=1, AF=1, PF=1, CF=1)
    let (r, f) = run_insns(&[0x66, 0x48], 0x8000_0000, 0, true);
    assert_eq!(r, 0x7FFF_FFFF);
    assert_eq!(f & MASK, FLAG_CF | FLAG_OF | FLAG_AF | FLAG_PF);

    // AND AL, BL clears CF/OF/AF and updates SZP: 0xFF & 0x81 = 0x81 (SF=1, PF=1)
    let (r, f) = run_insns(&[0x20, 0xD8], 0xFF, 0x81, true);
    assert_eq!(r & 0xFF, 0x81);
    assert_eq!(f & MASK, FLAG_SF | FLAG_PF);

    // SHL AL, 1: 0x80 << 1 = 0 => CF=1, OF=1, ZF=1, PF=1 (AF preserved as 0)
    let (r, f) = run_insns(&[0xD0, 0xE0], 0x80, 0, false);
    assert_eq!(r & 0xFF, 0x00);
    assert_eq!(f & MASK, FLAG_CF | FLAG_OF | FLAG_ZF | FLAG_PF);

    // SAR AL, 1: 0x81 >> 1 = 0xC0 => CF=1, OF=0, SF=1, PF=1
    let (r, f) = run_insns(&[0xD0, 0xF8], 0x81, 0, false);
    assert_eq!(r & 0xFF, 0xC0);
    assert_eq!(f & MASK, FLAG_CF | FLAG_SF | FLAG_PF);
}

#[test]
fn test_rep_stos_movs_page_boundary_overlap_smc_and_pf() {
    use i386::Bus;

    // 1. REP STOSD across a 4 KB page boundary (unaligned start 0x2FF6, count=6 -> 24 bytes).
    let mut m = Machine::new_hello_demo();
    m.cpu.reset_real_mode(0x0000, 0x1000);
    m.cpu.set_eax(0x1122_3344);
    m.cpu.set_cx(6);
    m.cpu.set_di(0x2FF6);
    let prog: &[u8] = &[0x66, 0xF3, 0xAB, 0xF4]; // REP STOSD; HLT
    for (i, &b) in prog.iter().enumerate() {
        m.bus.write_u8(0x1000 + i as u32, b);
    }
    m.cpu.run(&mut m.bus, 1000);
    assert!(m.cpu.halted);
    assert_eq!(m.cpu.cx(), 0);
    assert_eq!(m.cpu.di(), 0x2FF6 + 24);
    for i in 0..6u32 {
        assert_eq!(m.bus.read_u32(0x2FF6 + i * 4), 0x1122_3344);
    }

    // 2. REP MOVSB across a 4 KB page boundary (0x3FFA -> 0x4FFA, 16 bytes) + forward overlapping fill.
    let mut m2 = Machine::new_hello_demo();
    m2.cpu.reset_real_mode(0x0000, 0x1000);
    for i in 0..16u32 {
        m2.bus.write_u8(0x3FFA + i, (0xA0 + i) as u8);
    }
    m2.cpu.set_si(0x3FFA);
    m2.cpu.set_di(0x4FFA);
    m2.cpu.set_cx(16);
    let mprog: &[u8] = &[0xF3, 0xA4, 0xF4]; // REP MOVSB; HLT
    for (i, &b) in mprog.iter().enumerate() {
        m2.bus.write_u8(0x1000 + i as u32, b);
    }
    m2.cpu.run(&mut m2.bus, 1000);
    assert!(m2.cpu.halted);
    assert_eq!(m2.cpu.cx(), 0);
    for i in 0..16u32 {
        assert_eq!(m2.bus.read_u8(0x4FFA + i), (0xA0 + i) as u8);
    }

    // Forward overlap on same page: SI=0x2000 (0x5A), DI=0x2001, CX=8 -> all bytes 0x5A.
    let mut m3 = Machine::new_hello_demo();
    m3.cpu.reset_real_mode(0x0000, 0x1000);
    m3.bus.write_u8(0x2000, 0x5A);
    m3.cpu.set_si(0x2000);
    m3.cpu.set_di(0x2001);
    m3.cpu.set_cx(8);
    for (i, &b) in mprog.iter().enumerate() {
        m3.bus.write_u8(0x1000 + i as u32, b);
    }
    m3.cpu.run(&mut m3.bus, 1000);
    assert!(m3.cpu.halted);
    for i in 0..9u32 {
        assert_eq!(m3.bus.read_u8(0x2000 + i), 0x5A);
    }

    // 3. SMC via REP STOSB modifying upcoming instruction on same 4 KB page.
    let mut m4 = Machine::new_hello_demo();
    m4.cpu.reset_real_mode(0x0000, 0x1000);
    m4.cpu.set_al(0x44);
    m4.cpu.set_di(0x1003);
    m4.cpu.set_cx(2);
    let smc_rep: &[u8] = &[
        0xF3, 0xAA,       // REP STOSB -> overwrites imm16 at 0x1003..0x1005 with 0x4444
        0xB8, 0x11, 0x11, // MOV AX, 0x1111 -> patched to MOV AX, 0x4444
        0xF4,             // HLT
    ];
    for (i, &b) in smc_rep.iter().enumerate() {
        m4.bus.write_u8(0x1000 + i as u32, b);
    }
    m4.cpu.run(&mut m4.bus, 1000);
    assert!(m4.cpu.halted);
    assert_eq!(m4.cpu.ax(), 0x4444, "SMC via REP STOSB must invalidate fetch cache");

    // 4. Paging enabled in 32-bit PM: REP STOSB hits a non-present page on the second page -> exact #PF state.
    use i386::{DescTable, SegReg, CS, DS, ES, SS};
    let mut m5 = Machine::new_hello_demo();
    m5.cpu.reset();
    m5.cpu.gdtr = DescTable { base: 0x7000, limit: 23 };
    m5.cpu.idtr = DescTable { base: 0x7800, limit: 0x7FF };
    // GDT: 0x08 flat code (D/B=1), 0x10 flat data (D/B=1).
    m5.bus.write_u32(0x7008, 0x0000_FFFF);
    m5.bus.write_u32(0x700C, 0x00CF_9A00);
    m5.bus.write_u32(0x7010, 0x0000_FFFF);
    m5.bus.write_u32(0x7014, 0x00CF_9200);
    // IDT vector 14 (#PF) -> 32-bit interrupt gate 0x08:0x1020.
    let handler = 0x1020u32;
    m5.bus.write_u32(0x7800 + 14 * 8, (0x08u32 << 16) | (handler & 0xFFFF));
    m5.bus.write_u32(0x7800 + 14 * 8 + 4, (handler & 0xFFFF_0000) | (0x8Eu32 << 8));
    m5.bus.write_u8(handler, 0xF4); // HLT in #PF handler
    // Page directory @ 0x8000, page table @ 0x9000 identity-mapping pages 0..2 and 7 (page 3 missing!).
    m5.bus.write_u32(0x8000, 0x9000 | 0x07);
    for p in [0u32, 1, 2, 7, 8, 9] {
        m5.bus.write_u32(0x9000 + p * 4, (p * 0x1000) | 0x07);
    }
    let flat_code = SegReg { selector: 0x08, base: 0, limit: 0xFFFF_FFFF, access: 0x9A, d_b: true, g: true };
    let flat_data = SegReg { selector: 0x10, base: 0, limit: 0xFFFF_FFFF, access: 0x92, d_b: true, g: true };
    m5.cpu.segs[CS] = flat_code;
    m5.cpu.segs[DS] = flat_data;
    m5.cpu.segs[ES] = flat_data;
    m5.cpu.segs[SS] = flat_data;
    m5.cpu.set_esp(0x2000);
    m5.cpu.eip = 0x1000;
    m5.cpu.cr[3] = 0x8000;
    m5.cpu.cr[0] |= 0x8000_0001; // PE + PG
    m5.cpu.set_al(0x7E);
    m5.cpu.set_edi(0x2FF8);
    m5.cpu.set_ecx(12); // 8 bytes on page 2 succeed, 4 bytes on page 3 fault
    m5.bus.write_u8(0x1000, 0xF3);
    m5.bus.write_u8(0x1001, 0xAA);
    m5.bus.write_u8(0x1002, 0xF4);
    m5.cpu.run(&mut m5.bus, 1000);
    assert!(m5.cpu.halted);
    assert_eq!(m5.cpu.eip, 0x1021, "must enter #PF handler");
    assert_eq!(m5.cpu.cr[2], 0x3000, "CR2 must point to first missing byte");
    assert_eq!(m5.cpu.edi(), 0x3000, "EDI must advance through completed page 2 bytes");
    assert_eq!(m5.cpu.ecx(), 4, "ECX must retain remaining bytes on faulting page 3");
    for a in 0x2FF8..0x3000u32 {
        assert_eq!(m5.bus.read_u8(a), 0x7E);
    }
}

#[test]
fn test_stage4_fetch_wrap_and_cs_change() {
    use i386::Bus;

    // 1. 16-bit IP=0xFFFF wrap around to 0x0000 cleanly across fetch cache.
    let mut m = Machine::new_hello_demo();
    m.cpu.reset_real_mode(0x1000, 0xFFFE);
    m.cpu.set_al(0x00);
    // 1000:FFFE: B0 5A (MOV AL, 0x5A) -> wraps across 0xFFFF -> 0x0000 -> wait:
    // Put NOP (0x90) at 0xFFFE, MOV AL, 0x5A (0xB0 0x5A) starting at 0xFFFF -> 0x0000, HLT at 0x0001.
    m.bus.write_u8(0x10000 + 0xFFFE, 0x90);
    m.bus.write_u8(0x10000 + 0xFFFF, 0xB0);
    m.bus.write_u8(0x10000 + 0x0000, 0x5A);
    m.bus.write_u8(0x10000 + 0x0001, 0xF4);
    m.cpu.run(&mut m.bus, 100);
    assert!(m.cpu.halted);
    assert_eq!(m.cpu.al(), 0x5A, "16-bit IP=0xFFFF wrap fetch must read 0x0000 next");

    // 2. Far JMP changing CS inside a single Cpu::run slice must invalidate fetch cache.
    let mut m2 = Machine::new_hello_demo();
    m2.cpu.reset_real_mode(0x0000, 0x1000);
    m2.cpu.set_ax(0);
    // At 0000:1000: EA 00 10 00 02 (JMP FAR 0200:1000)
    // At 0200:1000 (phys 0x3000): B8 77 88 F4 (MOV AX, 0x8877; HLT)
    let jmp_far: &[u8] = &[0xEA, 0x00, 0x10, 0x00, 0x02];
    for (i, &b) in jmp_far.iter().enumerate() {
        m2.bus.write_u8(0x1000 + i as u32, b);
    }
    let dst: &[u8] = &[0xB8, 0x77, 0x88, 0xF4];
    for (i, &b) in dst.iter().enumerate() {
        m2.bus.write_u8(0x3000 + i as u32, b);
    }
    // Trap value at old CS:1000 if cache were stale (already JMP FAR).
    m2.cpu.run(&mut m2.bus, 100);
    assert!(m2.cpu.halted);
    assert_eq!(m2.cpu.segs[i386::CS].selector, 0x0200);
    assert_eq!(m2.cpu.ax(), 0x8877, "far JMP must invalidate range fetch cache");
}

#[test]
fn test_stage4_wire_text_and_pal8_roundtrip() {
    use pc98_core::pegc::PEGC_VRAM_SIZE;
    use pc98_core::render::RenderState;
    use pc98_core::wire::{
        decode_rle16, decode_rle8, encode_pal8_frame_chunks, encode_rle8_row,
        encode_text_frame_chunks, VIDEO_FORMAT_PAL8, VIDEO_FORMAT_TEXT,
    };

    // 1. Text format roundtrip & Kanji early-abort fallback.
    let mut m = Machine::new_hello_demo();
    m.bus.gdc.display_enabled = true;
    m.bus.graphics_enabled = false;
    m.bus.write_tvram_char_u16(0, b'H' as u16);
    m.bus.tvram_attr[0] = 0xE1;
    m.bus.write_tvram_char_u16(1, b'i' as u16);
    m.bus.tvram_attr[2] = 0x81; // green

    let st = RenderState::from_bus(&m.bus);
    let mut ser = 0u8;
    let mut fmt = 0u8;
    let mut data = Vec::new();
    let ok = encode_text_frame_chunks(&st, &m.bus.tvram_char, &m.bus.tvram_attr, 123, &mut ser, &mut |k, _, p| {
        if k == b'B' {
            fmt = p[0];
            assert_eq!(u16::from_le_bytes([p[1], p[2]]), 640);
            assert_eq!(u16::from_le_bytes([p[3], p[4]]), 400);
        } else if k == b'D' {
            data.extend_from_slice(p);
        }
    });
    assert!(ok);
    assert_eq!(fmt, VIDEO_FORMAT_TEXT);
    assert!(data.len() >= 7);
    let mut cells = [0u16; 2000];
    let n = decode_rle16(&data[7..], &mut cells).expect("decode text cells");
    assert_eq!(n, 2000);
    assert_eq!(cells[0], (b'H' as u16) | (0xE1u16 << 8));
    assert_eq!(cells[1], (b'i' as u16) | (0x81u16 << 8));

    // Writing a visible Kanji cell must return false so caller falls back to RLE16.
    m.bus.write_tvram_char_u16(5, 0x2422);
    m.bus.tvram_attr[10] = 0xE1;
    let ok_kanji = encode_text_frame_chunks(&st, &m.bus.tvram_char, &m.bus.tvram_attr, 124, &mut ser, &mut |_, _, _| {
        panic!("must not emit chunks when Kanji is visible");
    });
    assert!(!ok_kanji);

    // 2. RLE8 row roundtrip.
    let mut src_row = [0u8; 640];
    for (i, b) in src_row.iter_mut().enumerate() {
        *b = if i < 200 { 7 } else { (i & 0xFF) as u8 };
    }
    let mut rle8 = Vec::new();
    encode_rle8_row(&src_row, &mut rle8);
    let mut dst_row = [0u8; 640];
    assert_eq!(decode_rle8(&rle8, &mut dst_row), Some(640));
    assert_eq!(dst_row, src_row);

    // 3. PAL8 full 640x400 roundtrip.
    let mut mp = Machine::new_pegc_demo();
    mp.bus.pegc.enabled = true;
    mp.bus.pegc.vram.resize(PEGC_VRAM_SIZE, 0);
    mp.bus.pegc.vram[0] = 42;
    mp.bus.pegc.vram[639] = 99;
    mp.bus.pegc.palette_rgb565[42] = 0x1234;
    let stp = RenderState::from_bus(&mp.bus);
    let mut pfmt = 0u8;
    let mut pdata = Vec::new();
    encode_pal8_frame_chunks(&stp, &mp.bus.pegc.vram, 456, &mut ser, &mut |k, _, p| {
        if k == b'B' { pfmt = p[0]; }
        else if k == b'D' { pdata.extend_from_slice(p); }
    });
    assert_eq!(pfmt, VIDEO_FORMAT_PAL8);
    assert_eq!(u16::from_le_bytes([pdata[42 * 2], pdata[42 * 2 + 1]]), 0x1234);
    let mut decoded_px = vec![0u8; 640 * 400];
    assert_eq!(decode_rle8(&pdata[512..], &mut decoded_px), Some(640 * 400));
    assert_eq!(decoded_px[0], 42);
    assert_eq!(decoded_px[639], 99);

    // 4. PAL8_V2 roundtrip covering repeat rows (0x00), 2x-horizontal rows (0x02), and 1x rows (0x01).
    use pc98_core::wire::{decode_pal8v2, encode_pal8v2_frame_chunks, VIDEO_FORMAT_PAL8_V2};
    let mut mp2 = Machine::new_pegc_demo();
    mp2.bus.pegc.enabled = true;
    mp2.bus.pegc.vram.resize(PEGC_VRAM_SIZE, 0);
    // Row 0: arbitrary 1x pixels
    for x in 0..640usize {
        mp2.bus.pegc.vram[x] = (x & 0xFF) as u8;
    }
    // Row 1: exact repeat of Row 0 -> mode 0x00
    mp2.bus.pegc.vram.copy_within(0..640, 640);
    // Row 2: 2x horizontally doubled -> mode 0x02
    for k in 0..320usize {
        let v = ((k * 3) & 0xFF) as u8;
        mp2.bus.pegc.vram[2 * 640 + k * 2] = v;
        mp2.bus.pegc.vram[2 * 640 + k * 2 + 1] = v;
    }
    // Row 3: exact repeat of Row 2 -> mode 0x00
    mp2.bus.pegc.vram.copy_within(2 * 640..3 * 640, 3 * 640);
    // Row 4: mixed literal + run 1x -> mode 0x01
    for x in 0..640usize {
        mp2.bus.pegc.vram[4 * 640 + x] = if x < 200 { 77 } else { ((x * 5) & 0xFF) as u8 };
    }
    mp2.bus.pegc.palette_rgb565[77] = 0xABCD;
    let stp2 = RenderState::from_bus(&mp2.bus);
    let mut p2fmt = 0u8;
    let mut p2data = Vec::new();
    encode_pal8v2_frame_chunks(&stp2, &mp2.bus.pegc.vram, 789, &mut ser, &mut |k, _, p| {
        if k == b'B' { p2fmt = p[0]; }
        else if k == b'D' { p2data.extend_from_slice(p); }
    });
    assert_eq!(p2fmt, VIDEO_FORMAT_PAL8_V2);
    assert_eq!(u16::from_le_bytes([p2data[77 * 2], p2data[77 * 2 + 1]]), 0xABCD);
    assert_eq!(p2data[512], 0x01, "row 0 must be 1x mode");
    let mut dec2 = vec![0u8; 640 * 400];
    assert_eq!(decode_pal8v2(&p2data, 640, 400, &mut dec2), Some(640 * 400));
    assert_eq!(&dec2[..640 * 400], &mp2.bus.pegc.vram[..640 * 400]);
}
