//! Offline integration tests for Step 4: FDD, clean-room HLE BIOS, IRQ1 multi-byte FIFO,
//! PIT Ch0 IRQ0 + HLT deadline advancement, and YM2203 OPN SSG sound.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use i386::Bus;
use pc98_core::beep::{SAMPLES_PER_FRAME, SAMPLE_RATE};
use pc98_core::bus::{DEFAULT_RAM_SIZE, Pc98Bus};
use pc98_core::{FloppyDisk, Machine};

fn read_tvram_ascii(m: &Machine, row: usize, col: usize, len: usize) -> String {
    let mut s = String::with_capacity(len);
    for i in 0..len {
        let w = m.bus.read_tvram_char_u16(row * 80 + col + i);
        s.push((w & 0xFF) as u8 as char);
    }
    s
}

#[test]
fn test_fdd_hdm_and_fdi_geometry_and_multisector_rw() {
    // 1.25 MB raw 2HD (.hdm)
    let mut raw = vec![0u8; 1_261_568];
    raw[0] = 0xAA;
    raw[1024] = 0xBB; // sector 2
    let mut disk = FloppyDisk::from_bytes(raw).expect("valid 2HD raw image");
    assert_eq!(disk.geom.cylinders, 77);
    assert_eq!(disk.geom.heads, 2);
    assert_eq!(disk.geom.sectors_per_track, 8);
    assert_eq!(disk.geom.sector_size, 1024);
    assert_eq!(disk.geom.default_daua, 0x90);

    let mut buf = [0u8; 2048];
    disk.read_chs(0, 0, 1, &mut buf).unwrap();
    assert_eq!(buf[0], 0xAA);
    assert_eq!(buf[1024], 0xBB);

    // Cross-track write & readback (head 0 sec 8 -> head 1 sec 1).
    let pattern = vec![0x5Au8; 2048];
    disk.write_chs(0, 0, 8, &pattern).unwrap();
    let mut rb = [0u8; 1024];
    disk.read_chs(0, 1, 1, &mut rb).unwrap();
    assert!(rb.iter().all(|&b| b == 0x5A));

    // Anex86 .fdi wrapper (4096-byte header + 1.44 MB data)
    let data_size = 1_474_560usize;
    let mut fdi = vec![0u8; 4096 + data_size];
    fdi[0x08..0x0C].copy_from_slice(&4096u32.to_le_bytes());
    fdi[0x0C..0x10].copy_from_slice(&(data_size as u32).to_le_bytes());
    fdi[0x10..0x14].copy_from_slice(&512u32.to_le_bytes());
    fdi[0x14..0x18].copy_from_slice(&18u32.to_le_bytes());
    fdi[0x18..0x1C].copy_from_slice(&2u32.to_le_bytes());
    fdi[0x1C..0x20].copy_from_slice(&80u32.to_le_bytes());
    fdi[4096] = 0x77;
    let fdi_disk = FloppyDisk::from_bytes(fdi).expect("valid .fdi image");
    assert_eq!(fdi_disk.geom.sector_size, 512);
    assert_eq!(fdi_disk.geom.sectors_per_track, 18);
    assert_eq!(fdi_disk.geom.default_daua, 0x30);
    assert!(fdi_disk.geom.is_144);
    let mut sec1 = [0u8; 512];
    fdi_disk.read_chs(0, 0, 1, &mut sec1).unwrap();
    assert_eq!(sec1[0], 0x77);
}

#[test]
fn test_hle_bios_boots_synthetic_floppy_and_calls_int18_1b_1c() {
    // Build a synthetic 1.25 MB 2HD floppy:
    // - Sector 1 (boot sector loaded to 1FC0:0000):
    //   1. Calls INT 1Bh AH=56h (read sector 2 into 2000:0000)
    //   2. Calls INT 1Ch AH=00h (read BCD clock into 2000:0100)
    //   3. Copies loaded signature bytes from 2000:0000 to TVRAM row 0 col 0
    //   4. Reads 3 blocking keys via INT 18h AH=00h ('h', 'i', '\r') and echoes to row 1
    //   5. Executes HLT loop with IF=1 (verifies PIT Ch0 IRQ0 + HLT never hangs!)
    let mut img = vec![0u8; 1_261_568];
    // Sector 2: signature "OK98"
    img[1024..1028].copy_from_slice(b"OK98");

    let boot: Vec<u8> = vec![
        // Read sector 2 (C=0, H=0, R=2, N=3, 1024 bytes) to ES:BP = 2000:0000
        0xB8, 0x00, 0x20,       // MOV AX, 0x2000
        0x8E, 0xC0,             // MOV ES, AX
        0x31, 0xED,             // XOR BP, BP
        0xBB, 0x00, 0x04,       // MOV BX, 1024
        0xB9, 0x00, 0x03,       // MOV CX, 0x0300 (CH=3, CL=0)
        0xBA, 0x02, 0x00,       // MOV DX, 0x0002 (DH=0, DL=2)
        0xB8, 0x90, 0x56,       // MOV AX, 0x5690 (AH=56h read, AL=90h FD0)
        0xCD, 0x1B,             // INT 1Bh

        // Read RTC BCD into ES:BX = 2000:0100
        0xBB, 0x00, 0x01,       // MOV BX, 0x0100
        0xB4, 0x00,             // MOV AH, 0x00
        0xCD, 0x1C,             // INT 1Ch

        // Copy 4 bytes from 2000:0000 to TVRAM A000:0000
        0xB8, 0x00, 0x20,       // MOV AX, 0x2000
        0x8E, 0xD8,             // MOV DS, AX
        0xB8, 0x00, 0xA0,       // MOV AX, 0xA000
        0x8E, 0xC0,             // MOV ES, AX
        0x31, 0xF6,             // XOR SI, SI
        0x31, 0xFF,             // XOR DI, DI
        0xB9, 0x04, 0x00,       // MOV CX, 4
        // copy_loop:
        0xAC,                   // LODSB
        0xB4, 0x00,             // MOV AH, 0
        0xAB,                   // STOSW
        0xE2, 0xFA,             // LOOP copy_loop

        // Read 3 blocking keys via INT 18h AH=00h and write to TVRAM row 1
        0xBF, 160, 0,           // MOV DI, 160
        0xB9, 0x03, 0x00,       // MOV CX, 3
        // key_loop:
        0xB4, 0x00,             // MOV AH, 0x00
        0xCD, 0x18,             // INT 18h
        0xB4, 0x00,             // MOV AH, 0
        0xAB,                   // STOSW
        0xE2, 0xF7,             // LOOP key_loop (-9 bytes)

        // Done: STI; loop: HLT; JMP loop
        0xFB,                   // STI
        0xF4,                   // HLT
        0xEB, 0xFD,             // JMP -3
    ];
    img[..boot.len()].copy_from_slice(&boot);

    let mut m = Machine::new_hle_bios();
    m.insert_floppy(0, FloppyDisk::from_bytes(img).unwrap());

    // Run 3 frames: boot sector runs, reads sector 2 & RTC, blocks in INT 18h AH=00h.
    for _ in 0..3 {
        m.run_frame();
    }
    assert_eq!(read_tvram_ascii(&m, 0, 0, 4), "OK98");
    // RTC year BCD 0x26 written to 2000:0100.
    assert_eq!(m.bus.read_u8(0x20100), 0x26);
    // PIT Ch0 timer ticks advanced without hanging.
    assert!(m.bus.read_u32(pc98_core::bios::BDA_TICK_COUNT) > 0);

    // Type "hi\n" (tests multi-byte make+break IRQ1 re-assert!)
    m.type_ascii('h');
    m.run_frame();
    m.type_ascii('i');
    m.run_frame();
    m.type_ascii('\n');
    for _ in 0..5 {
        m.run_frame();
    }
    assert_eq!(read_tvram_ascii(&m, 1, 0, 2), "hi");
    assert_eq!(m.bus.read_tvram_char_u16(82), 0x000D);
}

#[test]
fn test_opn_ym2203_probe_and_ssg_tone() {
    let mut bus = Pc98Bus::new(DEFAULT_RAM_SIZE, vec![]);
    // YM2203 ID probe (reg 0xFF -> 0x00)
    bus.io_write_u8(0x188, 0xFF);
    assert_eq!(bus.io_read_u8(0x18A), 0x00);

    // Enable SSG Ch A tone at ~440 Hz (124800 / 440 ≈ 284 = 0x011C).
    bus.io_write_u8(0x188, 0x00); bus.io_write_u8(0x18A, 0x1C);
    bus.io_write_u8(0x188, 0x01); bus.io_write_u8(0x18A, 0x01);
    bus.io_write_u8(0x188, 0x07); bus.io_write_u8(0x18A, 0xFE); // tone A on
    bus.io_write_u8(0x188, 0x08); bus.io_write_u8(0x18A, 0x0F); // max vol

    let mut stereo = Vec::new();
    bus.opn.render_samples(SAMPLES_PER_FRAME * 10, &mut stereo);
    assert!(stereo.iter().any(|&s| s != 0));

    let mut crossings = 0usize;
    let mut prev = stereo[0];
    for i in (2..stereo.len()).step_by(2) {
        let cur = stereo[i];
        if (prev < 0 && cur >= 0) || (prev >= 0 && cur < 0) {
            crossings += 1;
        }
        prev = cur;
    }
    let secs = (SAMPLES_PER_FRAME * 10) as f32 / SAMPLE_RATE as f32;
    let hz = (crossings as f32 / 2.0) / secs;
    assert!((410.0..=470.0).contains(&hz), "expected ~440 Hz SSG, got {hz:.1} Hz");
}
