//! One-shot integrity check of the loaded Linux image.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Just before the guest jumps to the 32-bit kernel (frame 129 of a Linux boot), compare extended
//! RAM with checksums computed by the PC build. If RAM is wrong, re-check RAM once more and then the
//! file in Flash, so a single log tells "bad Flash contents" from "bad PSRAM contents".

use crate::storage::{self, Fs};
use crate::{console_say, StackBuf};
use core::fmt::Write as _;
use pc98_core::Machine;

/// Guest frame at which the kernel is fully loaded but has not started.
pub const CHECK_FRAME: u32 = 129;
const BLOCK: usize = 256 * 1024;
const PAGE: usize = 4096;
/// CRC-32 of `build/LINUX98.S98` (2,732,632 bytes).
const S98_SIZE: u32 = 2_732_632;
const S98_CRC: u32 = 0x9A08_F0FF;
/// CRC-32 of each 256 KB block of extended RAM at `CHECK_FRAME`, from the PC build.
const WANT: [u32; 18] = [
    0x3F1E5539, 0x6315131D, 0x6F30FBE5, 0xBACBEC6C, 0x21FED165, 0xD453DB6B, 0x4345BEBC, 0xAFC1AB6E,
    0x62A06930, 0xE20EEA22, 0xE20EEA22, 0xE20EEA22, 0xE20EEA22, 0xE20EEA22, 0xE20EEA22, 0xE20EEA22,
    0xE20EEA22, 0xE20EEA22,
];

fn table() -> [u32; 256] {
    let mut t = [0u32; 256];
    for (i, e) in t.iter_mut().enumerate() {
        let mut c = i as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
        *e = c;
    }
    t
}

fn update(t: &[u32; 256], mut c: u32, data: &[u8]) -> u32 {
    for &b in data {
        c = t[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8);
    }
    c
}

fn crc(t: &[u32; 256], data: &[u8]) -> u32 {
    !update(t, !0, data)
}

fn say(sb: &StackBuf) {
    console_say(core::str::from_utf8(sb.as_bytes()).unwrap_or("[crc] ?\r\n"));
}

/// CRC-32 of a file in Flash, read through the same path as the emulated disk.
fn file_crc(t: &[u32; 256], fs: &mut Fs, name: &str) -> Option<(u32, u32)> {
    let mut part = fs.part.borrow_mut();
    let entry = fs.vol.find(&mut *part, name).ok()??;
    let file = pc98_flashfs::File::open(&fs.vol, &mut *part, &entry).ok()?;
    let mut buf = [0u8; PAGE];
    let (mut off, mut c) = (0u32, !0u32);
    while off < file.size {
        let n = ((file.size - off) as usize).min(PAGE);
        if !file.read_at(&mut *part, off, &mut buf[..n]) {
            return None;
        }
        c = update(t, c, &buf[..n]);
        off += n as u32;
    }
    Some((file.size, !c))
}

/// Run the check and print the verdict. Takes well under a second when RAM is correct.
pub fn check_linux_image(m: &Machine, fs: &mut Option<Fs>) {
    let prev = storage::c0_phase();
    storage::set_c0_phase(6); // Exempt from the Core 1 watchdog, like the POST chime.
    let t = table();
    let ram = &m.bus.ext_ram;
    let mut bad = 0u32;
    for (i, block) in ram.chunks(BLOCK).enumerate().take(WANT.len()) {
        if crc(&t, block) != WANT[i] {
            bad |= 1 << i;
        }
    }
    if bad == 0 {
        console_say("[crc] kernel in RAM: OK (18/18 blocks match the PC)\r\n");
        storage::set_c0_phase(prev);
        return;
    }
    let mut sb = StackBuf::new();
    let _ = write!(sb, "[crc] kernel in RAM: NG bad_blocks={:05X}\r\n", bad);
    say(&sb);
    let mut shown = 0;
    for (i, block) in ram.chunks(BLOCK).enumerate().take(WANT.len()) {
        if bad & (1 << i) == 0 {
            continue;
        }
        let mut sb = StackBuf::new();
        let _ = write!(
            sb,
            "[crc] block {} @{:06X} want={:08X} reread={:08X}\r\n",
            i, 0x10_0000 + i * BLOCK, WANT[i], crc(&t, block)
        );
        say(&sb);
        // Low 16 bits of each 4 KB page CRC, to locate the damage on the PC side.
        if shown < 2 {
            shown += 1;
            let mut sb = StackBuf::new();
            let _ = write!(sb, "[crc] pages {}:", i);
            for page in block.chunks(PAGE) {
                let _ = write!(sb, " {:04X}", crc(&t, page) & 0xFFFF);
            }
            let _ = write!(sb, "\r\n");
            say(&sb);
        }
    }
    let mut sb = StackBuf::new();
    match fs.as_mut().and_then(|f| file_crc(&t, f, "LINUX98.S98")) {
        Some((size, c)) => {
            let ok = size == S98_SIZE && c == S98_CRC;
            let _ = write!(
                sb,
                "[crc] LINUX98.S98 in Flash: {} size={} crc={:08X} want={:08X} retry={}\r\n",
                if ok { "OK -> PSRAM side is wrong" } else { "NG -> rewrite pc98_fs.img" },
                size, c, S98_CRC, storage::flash_read_retries()
            );
        }
        None => {
            let _ = write!(sb, "[crc] LINUX98.S98 in Flash: read error\r\n");
        }
    }
    say(&sb);
    storage::set_c0_phase(prev);
}
