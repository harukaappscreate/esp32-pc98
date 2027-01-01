//! PC-9821 PEGC 256-color packed-pixel graphics tests (Step 6b).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use std::collections::BTreeSet;

use i386::Bus;
use pc98_core::pegc::{rgb888_to_rgb565, PEGC_BANK_SIZE, PEGC_LFB_BASE, PEGC_PAGE_STRIDE};
use pc98_core::render::{render_line, scrape_text_lines, SCREEN_H, SCREEN_W};
use pc98_core::Machine;

#[test]
fn test_pegc_mode_ff2_unlock_lazy_alloc_and_palette256() {
    let mut m = Machine::new_hle_bios();
    // Lazy VRAM allocation: zero bytes before PEGC is enabled.
    assert!(!m.bus.pegc.enabled);
    assert!(m.bus.pegc.vram.is_empty());

    // Without Mode FF2 unlock (0x07), PEGC commands must be ignored.
    m.bus.io_write_u8(0x6A, 0x21);
    assert!(!m.bus.pegc.enabled);
    assert!(m.bus.pegc.vram.is_empty());

    // Unlock, enable PEGC 256-color mode, lock again.
    m.bus.io_write_u8(0x6A, 0x07);
    m.bus.io_write_u8(0x6A, 0x21);
    m.bus.io_write_u8(0x6A, 0x06);
    assert!(m.bus.pegc.enabled);
    assert_eq!(m.bus.pegc.vram.len(), 2 * PEGC_PAGE_STRIDE);

    // Full 8-bit 256-entry GRB palette R/W.
    m.bus.io_write_u8(0xA8, 200);
    m.bus.io_write_u8(0xAA, 0x80); // G
    m.bus.io_write_u8(0xAC, 0xF8); // R
    m.bus.io_write_u8(0xAE, 0x40); // B
    assert_eq!(m.bus.io_read_u8(0xA8), 200);
    assert_eq!(m.bus.io_read_u8(0xAA), 0x80);
    assert_eq!(m.bus.io_read_u8(0xAC), 0xF8);
    assert_eq!(m.bus.io_read_u8(0xAE), 0x40);
    assert_eq!(m.bus.pegc.palette_rgb565[200], rgb888_to_rgb565(0xF8, 0x80, 0x40));
}

#[test]
fn test_pegc_lfb_banked_windows_and_double_buffer_render() {
    let mut m = Machine::new_hle_bios();
    // Write a marker byte to 16-color GVRAM B-plane first to verify isolation.
    m.bus.write_u8(0xA8000, 0xAA);

    // Enable PEGC 256-color + LFB.
    m.bus.io_write_u8(0x6A, 0x07);
    m.bus.io_write_u8(0x6A, 0x21);
    m.bus.io_write_u8(0x6A, 0x69);
    m.bus.io_write_u8(0x6A, 0x06);
    m.bus.io_write_u8(0xA2, 0x0D);
    m.bus.gdc.display_enabled = false;

    // Write page 0 pixel (0, 0) via LFB and confirm via banked 0xA8000 (bank 0).
    m.bus.write_u8(PEGC_LFB_BASE, 42);
    assert_eq!(m.bus.read_u8(0xA8000), 42);

    // Select bank 8 (page 1 start = 256 KB / 32 KB) in bank slot 1 (0xB0000) via MMIO 0xE0006.
    m.bus.write_u16(0xE0006, 8);
    assert_eq!(m.bus.read_u16(0xE0006), 8);
    m.bus.write_u8(0xB0000, 99);
    assert_eq!(m.bus.read_u8(PEGC_LFB_BASE + PEGC_PAGE_STRIDE as u32), 99);
    assert_eq!(m.bus.read_u8(PEGC_LFB_BASE + (8 * PEGC_BANK_SIZE) as u32), 99);

    // Render page 0 vs page 1 via OUT 0xA4.
    let mut line = [0u16; SCREEN_W as usize];
    m.bus.io_write_u8(0xA4, 0);
    render_line(&m.bus, 0, &mut line);
    assert_eq!(line[0], m.bus.pegc.palette_rgb565[42]);

    m.bus.io_write_u8(0xA4, 1);
    render_line(&m.bus, 0, &mut line);
    assert_eq!(line[0], m.bus.pegc.palette_rgb565[99]);

    // Disable PEGC -> 16-color GVRAM B-plane must still hold 0xAA untouched.
    m.bus.io_write_u8(0x6A, 0x07);
    m.bus.io_write_u8(0x6A, 0x20);
    m.bus.io_write_u8(0x6A, 0x06);
    assert_eq!(m.bus.read_u8(0xA8000), 0xAA);
}

#[test]
fn test_pegc_32bit_demo_rom_boots_and_renders_256_colors() {
    let mut m = Machine::new_pegc_demo();
    for _ in 0..80 {
        m.run_frame();
        if m.cpu.halted {
            break;
        }
    }
    assert!(m.cpu.halted, "PEGC demo should finish rendering and HLT");
    assert!(m.cpu.pm(), "PEGC demo must run in 32-bit protected mode");
    assert!(m.bus.pegc.enabled);
    assert!(m.bus.pegc.lfb_enabled);

    let mut colors = BTreeSet::new();
    let mut line = [0u16; SCREEN_W as usize];
    for y in 0..SCREEN_H {
        render_line(&m.bus, y, &mut line);
        for &px in &line {
            colors.insert(px);
        }
    }
    assert!(
        colors.len() > 100,
        "Expected rich 256-color output (>100 unique RGB565 colors), got {}",
        colors.len()
    );

    let lines = scrape_text_lines(&m.bus);
    assert!(
        lines[1].contains("256-COLOR PEGC MODE"),
        "Expected header text on row 1, got {:?}",
        lines[1]
    );
}
