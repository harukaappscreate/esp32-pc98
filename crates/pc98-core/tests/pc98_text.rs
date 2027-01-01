//! Integration tests for minimal PC-9800 machine, PIC, PIT, GDC, TVRAM, and renderer.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use pc98_core::pic::PicPair;
use pc98_core::pit::Pit;
use pc98_core::render::{render_line, render_line_half, HALF_W, SCREEN_H, SCREEN_W};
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
fn test_hello_demo_boots_from_386_reset_and_renders() {
    let mut m = Machine::new_hello_demo();
    // Verify real 80386 power-on reset state.
    assert_eq!(m.cpu.segs[i386::CS].base, 0xFFFF_0000);
    assert_eq!(m.cpu.eip, 0xFFF0);

    // Run 10 frames (~56.4 Hz).
    for _ in 0..10 {
        m.run_frame();
    }

    // Confirm CPU jumped into F000:xxxx and wrote "Hello PC-98!" at row 7 col 6.
    assert_eq!(m.cpu.segs[i386::CS].selector, 0xF000);
    assert_eq!(read_tvram_ascii(&m, 7, 6, 12), "Hello PC-98!");
    assert_eq!(read_tvram_ascii(&m, 10, 6, 9), "JAPANESE:");

    // Confirm Japanese Kanji TVRAM encoding for '日' (JIS 0x467C -> left lo=0x26 hi=0x7C, right lo=0xA6 hi=0x7C).
    let left = m.bus.read_tvram_char_u16(10 * 80 + 17);
    let right = m.bus.read_tvram_char_u16(10 * 80 + 18);
    assert_eq!(left, 0x7C26);
    assert_eq!(right, 0x7CA6);

    // Confirm VSYNC frame counter advanced from "000000".
    let c1 = read_tvram_ascii(&m, 20, 13, 6);
    let n1: u32 = c1.parse().expect("frame counter must be decimal digits");
    assert!(n1 >= 5, "expected counter >= 5 after 10 frames, got {c1}");

    for _ in 0..5 {
        m.run_frame();
    }
    let c2 = read_tvram_ascii(&m, 20, 13, 6);
    let n2: u32 = c2.parse().expect("frame counter must be decimal digits");
    assert!(n2 > n1, "expected counter to increase ({n1} -> {n2})");

    // Verify 640x400 full render contains expected GRB colors.
    let mut line = [0u16; SCREEN_W as usize];
    let mut has_white = false;
    let mut has_cyan = false;
    let mut has_yellow = false;
    let mut has_green = false;
    let mut has_red = false;
    let mut has_blue = false;
    for y in 0..SCREEN_H {
        render_line(&m.bus, y, &mut line);
        for &px in &line {
            match px {
                0xFFFF => has_white = true,
                0x07FF => has_cyan = true,
                0xFFE0 => has_yellow = true,
                0x07E0 => has_green = true,
                0xF800 => has_red = true,
                0x001F => has_blue = true,
                _ => {}
            }
        }
    }
    assert!(has_white && has_cyan && has_yellow && has_green && has_red && has_blue);

    // Verify 320x200 half-scale renderer emits non-black blended pixels.
    let mut half = [0u16; HALF_W as usize];
    let mut half_nonzero = 0usize;
    for y in 0..200 {
        render_line_half(&m.bus, y, &mut half);
        half_nonzero += half.iter().filter(|&&p| p != 0).count();
    }
    assert!(half_nonzero > 500, "half-scale screen looks empty ({half_nonzero} lit px)");
}

#[test]
fn test_pic_icw_imr_eoi_and_cascade() {
    let mut pic = PicPair::new();
    // Initialize Master (base 0x08, cascade on IRQ7)
    pic.write_port(0x00, 0x11);
    pic.write_port(0x02, 0x08);
    pic.write_port(0x02, 0x80);
    pic.write_port(0x02, 0x01);
    // Unmask IRQ0, IRQ2, and cascade IRQ7
    pic.write_port(0x02, !(0x01 | 0x04 | 0x80));

    // Initialize Slave (base 0x10, ID 7)
    pic.write_port(0x08, 0x11);
    pic.write_port(0x0A, 0x10);
    pic.write_port(0x0A, 0x07);
    pic.write_port(0x0A, 0x01);
    // Unmask Slave IRQ1 (system IRQ9)
    pic.write_port(0x0A, !(1 << 1));

    pic.raise_irq(2);
    assert_eq!(pic.poll_irq(), Some(0x0A)); // base 0x08 + 2
    // Lower-priority IRQ7 blocked while ISR bit 2 is set
    pic.raise_irq(9);
    assert_eq!(pic.poll_irq(), None);
    // Non-specific EOI clears IRQ2
    pic.write_port(0x00, 0x20);
    assert_eq!(pic.poll_irq(), Some(0x11)); // Slave base 0x10 + 1
    // EOI slave then master
    pic.write_port(0x08, 0x20);
    pic.write_port(0x00, 0x20);
    assert_eq!(pic.poll_irq(), None);
}

#[test]
fn test_pit_mode2_periodic_irq0() {
    let mut pit = Pit::new();
    // Ch0, lo/hi, mode 2 (rate generator)
    pit.write_port(0x77, 0x34);
    pit.write_port(0x71, 100); // reload low
    pit.write_port(0x71, 0);   // reload high => 100 PIT ticks = 400 CPU cycles
    assert_eq!(pit.next_deadline(), 400);
    assert!(!pit.advance_to(399));
    assert!(pit.advance_to(400));
    assert_eq!(pit.next_deadline(), 800);
}
