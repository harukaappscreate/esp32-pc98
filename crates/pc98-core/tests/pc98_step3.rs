//! Integration tests for Step 3: GRCG, 16-color analog GVRAM, 8251 KB IRQ1, and BEEP "ピポッ！".
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use i386::Bus;
use pc98_core::beep::{SAMPLES_PER_FRAME, SAMPLE_RATE};
use pc98_core::bus::{grb4_to_rgb565, DEFAULT_RAM_SIZE, Pc98Bus};
use pc98_core::render::{render_line, SCREEN_W};
use pc98_core::Machine;

fn read_tvram_ascii(m: &Machine, row: usize, col: usize, len: usize) -> String {
    let mut s = String::with_capacity(len);
    for i in 0..len {
        let w = m.bus.read_tvram_char_u16(row * 80 + col + i);
        s.push((w & 0xFF) as u8 as char);
    }
    s
}

#[test]
fn test_grcg_tdw_rmw_tcr_and_plane_mask() {
    let mut bus = Pc98Bus::new(DEFAULT_RAM_SIZE, vec![]);
    bus.io_write_u8(0x6A, 0x01); // analog mode (enable I plane)

    // TDW mode (0x80): all 4 planes enabled, tile = color 0x0A (R=1, I=1 -> B=00, R=FF, G=00, I=FF).
    bus.io_write_u8(0x7C, 0x80);
    bus.io_write_u8(0x7E, 0x00); // B
    bus.io_write_u8(0x7E, 0xFF); // R
    bus.io_write_u8(0x7E, 0x00); // G
    bus.io_write_u8(0x7E, 0xFF); // I
    bus.write_u8(0xA8000, 0x55); // value ignored in TDW

    // Disable GRCG to inspect raw planes.
    bus.io_write_u8(0x7C, 0x00);
    assert_eq!(bus.read_u8(0xA8000), 0x00); // B
    assert_eq!(bus.read_u8(0xB0000), 0xFF); // R
    assert_eq!(bus.read_u8(0xB8000), 0x00); // G
    assert_eq!(bus.read_u8(0xE0000), 0xFF); // I

    // RMW mode (0xC0) with plane 0 (B) DISABLED (bit 0 = 1 => 0xC1).
    bus.io_write_u8(0x7C, 0xC1);
    bus.io_write_u8(0x7E, 0xFF); // B (masked)
    bus.io_write_u8(0x7E, 0x00); // R
    bus.io_write_u8(0x7E, 0xFF); // G
    bus.io_write_u8(0x7E, 0x00); // I
    bus.write_u8(0xA8000, 0x0F); // Modify low nibble only

    // TCR check (read returns bits matching tile register on enabled planes).
    assert_eq!(bus.read_u8(0xA8000) & 0x0F, 0x0F);
    assert_eq!(bus.read_u8(0xA8000) & 0xF0, 0x00);

    // Raw plane inspection after RMW:
    bus.io_write_u8(0x7C, 0x00);
    assert_eq!(bus.read_u8(0xA8000), 0x00); // B stayed 0 (masked)
    assert_eq!(bus.read_u8(0xB0000), 0xF0); // R cleared low nibble
    assert_eq!(bus.read_u8(0xB8000), 0x0F); // G set low nibble
    assert_eq!(bus.read_u8(0xE0000), 0xF0); // I cleared low nibble
}

#[test]
fn test_analog_16color_palette_and_4plane_render() {
    let mut bus = Pc98Bus::new(DEFAULT_RAM_SIZE, vec![]);
    bus.io_write_u8(0x6A, 0x01); // analog mode
    bus.io_write_u8(0xA2, 0x0D); // graphics ON
    bus.gdc.display_enabled = false;

    // Program palette entry 13 (B=1, R=0, G=1, I=1) to [G=12, R=4, B=15].
    bus.io_write_u8(0xA8, 13);
    bus.io_write_u8(0xAA, 12);
    bus.io_write_u8(0xAC, 4);
    bus.io_write_u8(0xAE, 15);
    let expected = grb4_to_rgb565(12, 4, 15);

    // Set pixel (x=0, y=0) to color index 13 = 0b1101 (B=1, R=0, G=1, I=1).
    bus.write_u8(0xA8000, 0x80); // B
    bus.write_u8(0xB0000, 0x00); // R
    bus.write_u8(0xB8000, 0x80); // G
    bus.write_u8(0xE0000, 0x80); // I

    let mut line = [0u16; SCREEN_W as usize];
    render_line(&bus, 0, &mut line);
    assert_eq!(line[0], expected);
    assert_eq!(line[1], bus.palette_rgb565[0]);
}

#[test]
fn test_keyboard_8251_irq1_updates_demo_tvram() {
    let mut m = Machine::new_step3_demo();
    for _ in 0..8 {
        m.run_frame();
    }
    assert_eq!(read_tvram_ascii(&m, 23, 30, 2), "--");

    // Press PC-98 Right arrow (0x3C) -> IRQ1 ISR updates RAM & TVRAM readout.
    m.key(0x3C, true);
    for _ in 0..4 {
        m.run_frame();
    }
    assert_eq!(read_tvram_ascii(&m, 23, 30, 2), "3C");
}

fn measure_freq_hz(stereo: &[i16], start_frame: usize, end_frame: usize) -> f32 {
    let s0 = start_frame * SAMPLES_PER_FRAME * 2;
    let s1 = end_frame * SAMPLES_PER_FRAME * 2;
    let slice = &stereo[s0..s1];
    let mut crossings = 0usize;
    let mut prev = slice[0];
    for i in (2..slice.len()).step_by(2) {
        let cur = slice[i];
        if (prev < 0 && cur >= 0) || (prev >= 0 && cur < 0) {
            crossings += 1;
        }
        prev = cur;
    }
    let samples = (end_frame - start_frame) * SAMPLES_PER_FRAME;
    let secs = samples as f32 / SAMPLE_RATE as f32;
    (crossings as f32 / 2.0) / secs
}

#[test]
fn test_beep_pipo_chime_frequencies() {
    let mut m = Machine::new_step3_demo();
    for _ in 0..20 {
        m.run_frame();
    }
    let audio = m.drain_audio();
    assert_eq!(audio.len(), 20 * SAMPLES_PER_FRAME * 2);

    // Frames 2..6: "ピ" (~2000 Hz)
    let f_pi = measure_freq_hz(&audio, 2, 6);
    assert!(
        (1850.0..=2150.0).contains(&f_pi),
        "expected 'ピ' ~2000 Hz, got {f_pi:.1} Hz"
    );

    // Frames 8..12: "ポ" (~1000 Hz)
    let f_po = measure_freq_hz(&audio, 8, 12);
    assert!(
        (900.0..=1100.0).contains(&f_po),
        "expected 'ポ' ~1000 Hz, got {f_po:.1} Hz"
    );

    // Frames 15..20: muted (all zeros)
    let tail = &audio[15 * SAMPLES_PER_FRAME * 2..];
    assert!(tail.iter().all(|&s| s == 0), "expected silence after 'ピポッ！'");
}
