//! The PC-98 of this project for a web page: a few plain functions for `index.html`.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! The page has one machine. It copies a disk to `disk(len)`, calls `start`, and then again and
//! again `run`, `sound` and `picture`.

use core::sync::atomic::Ordering::Relaxed;
use std::cell::RefCell;

use pc98_core::bios::build_hle_bios_rom;
use pc98_core::render::{render_line, SCREEN_H, SCREEN_W};
use pc98_core::{IdeDisk, Machine};

struct Page {
    machine: Option<Machine>,
    disk: Vec<u8>,
    rgba: Vec<u8>,
}

thread_local! {
    static PAGE: RefCell<Page> = const { RefCell::new(Page { machine: None, disk: Vec::new(), rgba: Vec::new() }) };
}

fn with_machine<T: Default>(f: impl FnOnce(&mut Machine) -> T) -> T {
    PAGE.with_borrow_mut(|p| p.machine.as_mut().map(f).unwrap_or_default())
}

/// Room for a disk image of `len` bytes.
#[no_mangle]
pub extern "C" fn disk(len: usize) -> *mut u8 {
    PAGE.with_borrow_mut(|p| {
        p.disk = vec![0; len];
        p.disk.as_mut_ptr()
    })
}

/// Switch on, with the disk as the first hard disk. Returns 1, or 0 if it is not a disk.
#[no_mangle]
pub extern "C" fn start() -> u32 {
    PAGE.with_borrow_mut(|p| {
        let Ok(disk) = IdeDisk::from_bytes(p.disk.clone()) else { return 0 };
        let mut m = Machine::new_386_5mb(build_hle_bios_rom());
        m.insert_hdd(0, disk);
        p.machine = Some(m);
        1
    })
}

/// The clock of the 386 in steps of about 2 MHz; the board has 4.
#[no_mangle]
pub extern "C" fn clock(steps: u32) {
    with_machine(|m| m.set_clock_steps(steps));
}

/// A key of the PC-98 goes down (1) or up (0).
#[no_mangle]
pub extern "C" fn key(code: u32, down: u32) {
    with_machine(|m| m.key(code as u8, down != 0));
}

/// Run for `frames` frames (56.4 are a second). Returns how many samples `sound` has now.
#[no_mangle]
pub extern "C" fn run(frames: u32) -> usize {
    with_machine(|m| {
        m.clear_audio();
        for _ in 0..frames {
            m.run_frame();
        }
        m.audio_samples().len()
    })
}

/// What `run` played: left and right in turn, 16 bits, 32,000 a second.
#[no_mangle]
pub extern "C" fn sound() -> *const i16 {
    with_machine(|m| m.audio_samples().as_ptr() as usize) as *const i16
}

/// How many pictures the software has shown with its two pages so far.
#[no_mangle]
pub extern "C" fn pictures() -> u32 {
    with_machine(|m| m.bus.display_page_seq.load(Relaxed) as u32)
}

/// The screen, 640 x 400, as RGBA.
#[no_mangle]
pub extern "C" fn picture() -> *const u8 {
    PAGE.with_borrow_mut(|p| {
        p.rgba.resize((SCREEN_W * SCREEN_H * 4) as usize, 0xFF);
        if let Some(m) = &p.machine {
            let mut line = [0u16; SCREEN_W as usize];
            for (y, row) in p.rgba.chunks_exact_mut(SCREEN_W as usize * 4).enumerate() {
                render_line(&m.bus, y as u32, &mut line);
                for (dot, c) in row.chunks_exact_mut(4).zip(line) {
                    let (r, g, b) = (c >> 11, (c >> 5) & 63, c & 31);
                    dot[0] = (r << 3 | r >> 2) as u8;
                    dot[1] = (g << 2 | g >> 4) as u8;
                    dot[2] = (b << 3 | b >> 2) as u8;
                }
            }
        }
        p.rgba.as_ptr()
    })
}
