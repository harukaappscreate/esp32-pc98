//! PC-9800 Step 5 integration tests: 5 MB extended RAM, A20 gate, IDE HDD, PM+Paging+IDE boot.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use i386::{Bus, CS, DS, ES, SS};
use pc98_core::bios::{build_hle_bios_rom, BDA_DISK_EQUIP, BDA_EXPMMSZ};
use pc98_core::bus::{DEFAULT_EXT_RAM_5MB, DEFAULT_RAM_SIZE, EXT_RAM_BASE, ROM_SIZE};
use pc98_core::render::scrape_text_lines;
use pc98_core::{IdeDisk, Machine};

fn make_hdi_image(cyls: u32, heads: u32, spt: u32) -> Vec<u8> {
    let data_size = cyls * heads * spt * 512;
    let mut img = vec![0u8; 4096 + data_size as usize];
    img[0x08..0x0C].copy_from_slice(&4096u32.to_le_bytes());
    img[0x0C..0x10].copy_from_slice(&data_size.to_le_bytes());
    img[0x10..0x14].copy_from_slice(&512u32.to_le_bytes());
    img[0x14..0x18].copy_from_slice(&spt.to_le_bytes());
    img[0x18..0x1C].copy_from_slice(&heads.to_le_bytes());
    img[0x1C..0x20].copy_from_slice(&cyls.to_le_bytes());
    img
}

fn make_nhd_image(cyls: u32, heads: u16, spt: u16) -> Vec<u8> {
    let data_size = cyls * heads as u32 * spt as u32 * 512;
    let mut img = vec![0u8; 512 + data_size as usize];
    img[..14].copy_from_slice(b"T98HDDIMAGE.R0");
    img[0x110..0x114].copy_from_slice(&512u32.to_le_bytes());
    img[0x114..0x118].copy_from_slice(&cyls.to_le_bytes());
    img[0x118..0x11A].copy_from_slice(&heads.to_le_bytes());
    img[0x11A..0x11C].copy_from_slice(&spt.to_le_bytes());
    img[0x11C..0x11E].copy_from_slice(&512u16.to_le_bytes());
    img
}

#[test]
fn test_5mb_extended_ram_and_a20_gate() {
    let mut m = Machine::new_386_5mb(build_hle_bios_rom());
    assert_eq!(m.bus.ram.len(), DEFAULT_RAM_SIZE);
    assert_eq!(m.bus.ext_ram.len(), DEFAULT_EXT_RAM_5MB);

    let top = (EXT_RAM_BASE + DEFAULT_EXT_RAM_5MB - 4) as u32;
    m.bus.write_u32(EXT_RAM_BASE as u32, 0x1122_3344);
    m.bus.write_u32(top, 0xAABB_CCDD);
    assert_eq!(m.bus.read_u32(EXT_RAM_BASE as u32), 0x1122_3344);
    assert_eq!(m.bus.read_u32(top), 0xAABB_CCDD);

    // Disable A20 via port 0xF6 (0x03 = disable): 0x100000 wraps to 0x000000.
    m.bus.write_u32(0x0000, 0xDEAD_BEEF);
    m.bus.io_write_u8(0xF6, 0x03);
    assert_eq!(m.bus.io_read_u8(0xF2), 0x01);
    assert_eq!(m.bus.read_u32(0x10_0000), 0xDEAD_BEEF);

    // Re-enable A20 via port 0xF2 write: 0x100000 returns ext_ram value again.
    m.bus.io_write_u8(0xF2, 0x00);
    assert_eq!(m.bus.io_read_u8(0xF2), 0x00);
    assert_eq!(m.bus.read_u32(0x10_0000), 0x1122_3344);
}

#[test]
fn test_ide_identify_lba28_rw_irq9_and_hdi_nhd_formats() {
    let hdi = make_hdi_image(4, 2, 16);
    let mut hdi_disk = IdeDisk::from_bytes(hdi).expect("parse .hdi");
    assert_eq!(hdi_disk.geom.cylinders, 4);
    assert_eq!(hdi_disk.geom.heads, 2);
    assert_eq!(hdi_disk.geom.sectors_per_track, 16);
    assert_eq!(hdi_disk.geom.total_sectors, 128);
    let pattern = [0x5Au8; 512];
    hdi_disk.write_lba(5, &pattern).unwrap();
    let mut verify = [0u8; 512];
    hdi_disk.read_lba(5, &mut verify).unwrap();
    assert_eq!(verify, pattern);

    let nhd = make_nhd_image(8, 4, 17);
    let nhd_disk = IdeDisk::from_bytes(nhd).expect("parse .nhd");
    assert_eq!(nhd_disk.geom.cylinders, 8);
    assert_eq!(nhd_disk.geom.heads, 4);
    assert_eq!(nhd_disk.geom.sectors_per_track, 17);
    assert_eq!(nhd_disk.geom.total_sectors, 544);

    // Test PC-98 IDE PIO task file + 16-bit data port + IRQ9
    let mut m = Machine::new_386_5mb(build_hle_bios_rom());
    m.insert_hdd(0, hdi_disk);
    assert_eq!(m.bus.io_read_u8(0x430) & 0x40, 0x40, "IDE presence bit");

    // Unmask Master IRQ7 (cascade) and Slave IRQ9 (line 1)
    m.bus.pic.write_port(0x02, 0x7F);
    m.bus.pic.write_port(0x0A, 0xFD);

    // Issue IDENTIFY DEVICE (0xEC)
    m.bus.io_write_u8(0x64C, 0xA0);
    m.bus.io_write_u8(0x64E, 0xEC);
    assert!(m.bus.ide.irq_pending);
    assert_eq!(m.bus.pic.poll_irq(), Some(0x11), "IRQ9 -> Slave vector 0x11");
    // Read Status (0x64E) clears IRQ9
    let sts = m.bus.io_read_u8(0x64E);
    assert_eq!(sts & 0x49, 0x48, "DRDY=1, DRQ=1, ERR=0");
    assert!(!m.bus.ide.irq_pending);

    let mut id_words = [0u16; 256];
    for w in &mut id_words {
        *w = m.bus.io_read_u16(0x640);
    }
    assert_eq!(id_words[1], 4, "cylinders");
    assert_eq!(id_words[3], 2, "heads");
    assert_eq!(id_words[6], 16, "sectors per track");
    assert_eq!(id_words[60], 128, "LBA28 total sectors");
    assert_eq!(id_words[49] & 0x0200, 0x0200, "LBA supported");

    // Write LBA 10 with 16-bit PIO
    m.bus.io_write_u8(0x644, 1);
    m.bus.io_write_u8(0x646, 10);
    m.bus.io_write_u8(0x648, 0);
    m.bus.io_write_u8(0x64A, 0);
    m.bus.io_write_u8(0x64C, 0xE0); // LBA mode, drive 0
    m.bus.io_write_u8(0x64E, 0x30); // WRITE SECTORS
    for i in 0..256u16 {
        m.bus.io_write_u16(0x640, 0xA000 + i);
    }
    assert!(m.bus.ide.irq_pending);
    let _ = m.bus.io_read_u8(0x64E);

    // Suppress IRQ with DevCtrl.nIEN = 1, then read back LBA 10
    m.bus.io_write_u8(0x74C, 0x02);
    m.bus.io_write_u8(0x644, 1);
    m.bus.io_write_u8(0x646, 10);
    m.bus.io_write_u8(0x648, 0);
    m.bus.io_write_u8(0x64A, 0);
    m.bus.io_write_u8(0x64C, 0xE0);
    m.bus.io_write_u8(0x64E, 0x20); // READ SECTORS
    assert!(!m.bus.ide.irq_pending, "nIEN must suppress IRQ9");
    for i in 0..256u16 {
        assert_eq!(m.bus.io_read_u16(0x640), 0xA000 + i);
    }
}

#[test]
fn test_e2e_pm_paging_ide_pio_to_tvram_and_bda() {
    // 1. Verify BDA EXPMMSZ and HDD0 equipment bit via HLE BIOS boot.
    let mut hdd = IdeDisk::new_blank(4, 4, 16);
    let greeting = b"PC98-386-PM-PAGING-IDE-OK!";
    let mut sec0 = [0u8; 512];
    sec0[..greeting.len()].copy_from_slice(greeting);
    // Put HLT at byte 0 if booted directly via BIOS test
    hdd.write_lba(0, &sec0).unwrap();

    // Separate test for HLE BIOS HDD boot & BDA
    let mut bios_hdd = IdeDisk::new_blank(4, 4, 16);
    let mut boot_sec = [0u8; 512];
    // INT 1Bh AH=0x04 AL=0x80 (Sense HDD0) then HLT
    boot_sec[..5].copy_from_slice(&[0xB8, 0x80, 0x04, 0xCD, 0x1B]);
    boot_sec[5] = 0xF4;
    bios_hdd.write_lba(0, &boot_sec).unwrap();

    let mut m_bios = Machine::new_386_5mb(build_hle_bios_rom());
    m_bios.insert_hdd(0, bios_hdd);
    m_bios.run_frame();
    assert_eq!(m_bios.cpu.segs[CS].selector, 0x1FE0);
    assert_eq!(m_bios.bus.read_u8(BDA_EXPMMSZ), 36, "4608 KB / 128 KB = 36");
    assert_eq!(m_bios.bus.read_u16(BDA_DISK_EQUIP) & 0x0100, 0x0100);
    assert_eq!(m_bios.cpu.ah(), 0x00, "INT 1Bh Sense HDD0 must succeed");
    assert_eq!(m_bios.cpu.cx(), 4, "cylinders");
    assert_eq!(m_bios.cpu.reg8(6), 4, "heads");
    assert_eq!(m_bios.cpu.reg8(2), 16, "spt");
    assert_eq!(m_bios.cpu.bx(), 512, "sector size");

    // 2. End-to-end 32-bit PM + Paging (0xC000_0000 -> 0x0010_0000) + IDE PIO (0x640) -> TVRAM!
    let mut rom = vec![0xF4u8; ROM_SIZE];
    // Reset vector F000:FFF0 -> JMP FAR F000:0000
    rom[0xFFF0..0xFFF5].copy_from_slice(&[0xEA, 0x00, 0x00, 0x00, 0xF0]);

    // Real-mode code at F000:0000 (linear 0xF0000): copy 32-bit payload to 0x4000? Simpler:
    // put GDT & tables via Machine setup, boot directly into real-mode LGDT -> CR0.PE -> PM.
    let mut m = Machine::new_386_5mb(rom);
    m.insert_hdd(0, hdd);

    // GDT at 0x1000
    let write_desc = |m: &mut Machine, idx: u32, access: u8| {
        let lo = 0x0000_FFFFu32;
        let hi = ((access as u32) << 8) | 0x00CF_0000;
        m.bus.write_u32(0x1000 + idx * 8, lo);
        m.bus.write_u32(0x1000 + idx * 8 + 4, hi);
    };
    write_desc(&mut m, 1, 0x9A); // 0x08 R0 code
    write_desc(&mut m, 2, 0x92); // 0x10 R0 data
    m.bus.write_u16(0x1020, 23);
    m.bus.write_u32(0x1022, 0x1000);

    // Page Directory at 0x10000, identity PT at 0x11000 (0..4 MB), high PT at 0x12000 (0xC000_0000 -> 0x0010_0000)
    m.bus.write_u32(0x10000, 0x11007);
    m.bus.write_u32(0x10000 + 0x300 * 4, 0x12007);
    for i in 0..256u32 {
        m.bus.write_u32(0x11000 + i * 4, (i * 0x1000) | 0x07);
    }
    m.bus.write_u32(0x12000, (EXT_RAM_BASE as u32) | 0x07);

    // Real-mode bootstrap at 0x4000
    let boot: &[u8] = &[
        0x0F, 0x01, 0x16, 0x20, 0x10,             // lgdt [0x1020]
        0x0F, 0x20, 0xC0,                         // mov eax, cr0
        0x0C, 0x01,                               // or al, 1
        0x0F, 0x22, 0xC0,                         // mov cr0, eax
        0x66, 0xEA, 0x20, 0x40, 0x00, 0x00, 0x08, 0x00, // jmp far 0x08:0x4020
    ];
    for (i, &b) in boot.iter().enumerate() {
        m.bus.write_u8(0x4000 + i as u32, b);
    }

    // 32-bit PM code at 0x4020: enable paging, read IDE LBA 0 via 16-bit IN AX, DX into 0xC000_0000,
    // then copy 26 ASCII chars to TVRAM (0xA0000) with attribute 0xE1.
    let pm_code: &[u8] = &[
        0x66, 0xB8, 0x10, 0x00,                   // mov ax, 0x10
        0x8E, 0xD8,                               // mov ds, ax
        0x8E, 0xC0,                               // mov es, ax
        0x8E, 0xD0,                               // mov ss, ax
        0xBC, 0x00, 0x80, 0x00, 0x00,             // mov esp, 0x8000
        0xB8, 0x00, 0x00, 0x01, 0x00,             // mov eax, 0x10000
        0x0F, 0x22, 0xD8,                         // mov cr3, eax
        0x0F, 0x20, 0xC0,                         // mov eax, cr0
        0x0D, 0x00, 0x00, 0x00, 0x80,             // or eax, 0x80000000
        0x0F, 0x22, 0xC0,                         // mov cr0, eax
        // Issue IDE READ LBA 0 (1 sector, LBA mode 0xE0)
        0xBA, 0x44, 0x06, 0x00, 0x00,             // mov edx, 0x644
        0xB0, 0x01, 0xEE,                         // mov al, 1; out dx, al
        0xBA, 0x46, 0x06, 0x00, 0x00,             // mov edx, 0x646
        0xB0, 0x00, 0xEE,                         // mov al, 0; out dx, al
        0xBA, 0x48, 0x06, 0x00, 0x00,             // mov edx, 0x648
        0xEE,                                     // out dx, al
        0xBA, 0x4A, 0x06, 0x00, 0x00,             // mov edx, 0x64A
        0xEE,                                     // out dx, al
        0xBA, 0x4C, 0x06, 0x00, 0x00,             // mov edx, 0x64C
        0xB0, 0xE0, 0xEE,                         // mov al, 0xE0; out dx, al
        0xBA, 0x4E, 0x06, 0x00, 0x00,             // mov edx, 0x64E
        0xB0, 0x20, 0xEE,                         // mov al, 0x20; out dx, al
        // rep insw from 0x640 into ES:EDI = 0xC000_0000 (backed by ext_ram @ 0x10_0000)
        0xBA, 0x40, 0x06, 0x00, 0x00,             // mov edx, 0x640
        0xBF, 0x00, 0x00, 0x00, 0xC0,             // mov edi, 0xC0000000
        0xB9, 0x00, 0x01, 0x00, 0x00,             // mov ecx, 256
        0xFC,                                     // cld
        0xF3, 0x66, 0x6D,                         // rep insw
        // Copy 26 chars from 0xC000_0000 to TVRAM 0xA0000 (u16 char + attr 0xE1)
        0xBE, 0x00, 0x00, 0x00, 0xC0,             // mov esi, 0xC0000000
        0xBF, 0x00, 0x00, 0x0A, 0x00,             // mov edi, 0xA0000
        0xBB, 0x00, 0x20, 0x0A, 0x00,             // mov ebx, 0xA2000
        0xB9, 26, 0x00, 0x00, 0x00,               // mov ecx, 26
        // loop (-16 bytes):
        0x0F, 0xB6, 0x06,                         // movzx eax, byte [esi]
        0x66, 0x89, 0x07,                         // mov [edi], ax
        0xC6, 0x03, 0xE1,                         // mov byte [ebx], 0xE1
        0x46,                                     // inc esi
        0x83, 0xC7, 0x02,                         // add edi, 2
        0x83, 0xC3, 0x02,                         // add ebx, 2
        0xE2, 0xEE,                               // loop -18
        0xF4,                                     // hlt
    ];
    for (i, &b) in pm_code.iter().enumerate() {
        m.bus.write_u8(0x4020 + i as u32, b);
    }

    m.cpu.load_seg_real(CS, 0x0000);
    m.cpu.load_seg_real(DS, 0x0000);
    m.cpu.load_seg_real(ES, 0x0000);
    m.cpu.load_seg_real(SS, 0x0000);
    m.cpu.eip = 0x4000;
    for _ in 0..2000 {
        if m.cpu.halted {
            break;
        }
        m.cpu.step(&mut m.bus);
    }

    assert!(m.cpu.halted);
    assert!(m.cpu.pm());
    assert!(m.cpu.paging_enabled());
    assert_eq!(&m.bus.ext_ram[..greeting.len()], greeting);
    let lines = scrape_text_lines(&m.bus);
    assert!(lines[0].starts_with("PC98-386-PM-PAGING-IDE-OK!"), "row 0 was: {:?}", lines[0]);
}

#[test]
fn test_pc98_ipl1_8h17s_geometry_and_live_pit_read() {
    // Raw image with PC-98 "IPL1" signature and exact multiple of 8H*17S sectors.
    let total_sectors = 2u32 * 8 * 17;
    let mut raw = vec![0u8; total_sectors as usize * 512];
    raw[4..8].copy_from_slice(b"IPL1");
    raw[510..512].copy_from_slice(&[0x55, 0xAA]);
    let disk = IdeDisk::from_bytes(raw).expect("parse PC-98 IPL1 raw image");
    assert_eq!(disk.geom.cylinders, 2);
    assert_eq!(disk.geom.heads, 8);
    assert_eq!(disk.geom.sectors_per_track, 17);
    assert_eq!(disk.geom.total_sectors, total_sectors);

    // Explicit CHS override helper
    let raw2 = vec![0u8; 4 * 17 * 512];
    let disk2 = IdeDisk::from_raw_chs(raw2, 4, 17).expect("parse raw CHS image");
    assert_eq!(disk2.geom.cylinders, 1);
    assert_eq!(disk2.geom.heads, 4);
    assert_eq!(disk2.geom.sectors_per_track, 17);

    // Live PIT polling via IN AL, 0x71 must advance across CPU instructions (calls set_time).
    let mut rom = vec![0xF4u8; ROM_SIZE];
    rom[0xFFF0..0xFFF5].copy_from_slice(&[0xEA, 0x00, 0x00, 0x00, 0xF0]);
    let code: &[u8] = &[
        0xB0, 0x34, 0xE6, 0x77, // out 0x77, 0x34 (Ch0 mode 2 lo/hi)
        0xB0, 0x00, 0xE6, 0x71, // reload = 0x10000
        0xE6, 0x71,
        0xE4, 0x71,             // read lo -> bl
        0x88, 0xC3,
        0xE4, 0x71,             // read hi -> bh
        0x88, 0xC7,
        0xB9, 0x20, 0x00,       // delay loop
        0xE2, 0xFE,
        0xE4, 0x71,             // read lo -> al
        0xE4, 0x71,             // read hi -> ah
        0xF4,                   // hlt
    ];
    rom[..code.len()].copy_from_slice(code);
    let mut m = Machine::new_386_5mb(rom);
    for _ in 0..200 {
        if m.cpu.halted {
            break;
        }
        m.cpu.step(&mut m.bus);
    }
    assert!(m.cpu.halted);
    assert_ne!(m.cpu.ax(), m.cpu.bx(), "PIT counter must advance during live IN AL, 0x71 polling");
}

