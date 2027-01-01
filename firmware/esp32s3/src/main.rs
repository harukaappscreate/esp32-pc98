//! `esp32-pc98` dual-core firmware for ESP32-S3 (N16R8) + ILI9341 LCD + USB browser screen/audio.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! - Display: ILI9341 320x240 on SPI2 (SCK=41, MOSI=42, DC=2, RESET=1, CS=3).
//! - USB: native USB-OTG FS (GPIO20 D+, GPIO19 D-) Composite CDC-ACM + UAC 1.0 Audio IN (32 kHz stereo).
//! - Internal Flash: `"pc98"` FAT16 partition (built by `tools/make_flashfs.py`).
//!   Boot preference: `LINUX98.S98` (Linux 7.2 streamed from Flash, 5 MB RAM)
//!   -> `DEEPER98.IMG` (HDD0, 5 MB RAM) -> first floppy image -> built-in 256-color PEGC demo.

#![no_std]
#![no_main]

extern crate alloc;

mod diag;
mod display;
mod storage;
mod usb_composite;

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::{Cell, RefCell};
use core::fmt::Write as _;
use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};
use critical_section::Mutex;
use display::Lcd;
use esp_hal::clock::CpuClock;
use esp_hal::delay::Delay;
use esp_hal::gpio::{Level, Output, OutputConfig};
use esp_hal::main;
use esp_hal::psram::{FlashFreq, Psram, PsramConfig, PsramMode, SpiRamFreq};
use esp_hal::spi::master::{Config as SpiConfig, Spi};
use esp_hal::spi::Mode;
use esp_hal::system::{CpuControl, Stack};
use esp_hal::time::{Duration, Instant, Rate};
use esp_hal::usb::otg::Usb;
use esp_hal::{dma_rx_buffer, dma_tx_buffer};
use esp_println::Printer;
use esp_storage::FlashStorage;
use pc98_core::beep::{BeepSynth, SAMPLE_RATE};
use pc98_core::bios::build_hle_bios_rom;
use pc98_core::font::FontRom;
use pc98_core::opn::OpnSynth;
use pc98_core::pegc::{PEGC_PAGE_STRIDE, PEGC_VRAM_SIZE};
use pc98_core::render::{render_line_half_from_state, RenderState, HALF_H, HALF_W, SCREEN_H, SCREEN_W};
use pc98_core::wire::{
    encode_audio_chunk, encode_chunk, encode_pal8v2_frame_chunks, encode_pal8v2_frame_steps, FrameStep,
    encode_state_rle16_frame_chunks, encode_text_frame_chunks, CommandParser, HostEvent,
};
use pc98_core::{FloppyDisk, IdeDisk, Machine};
use storage::Fs;
use usb_composite::UsbComposite;

esp_bootloader_esp_idf::esp_app_desc!();

const LCD_MHZ: u32 = 40;
/// One captured picture before framing (DEEPER needs up to ~70 KB; plain noise would not fit).
const VIDEO_BUF_BYTES: usize = 128 * 1024;
/// Guest CPU clock steps (~2 MHz each): the standard 8 MHz, and the most AUTO will use.
const CLOCK_STD: u32 = pc98_core::pit::CPU_CYCLES_PER_PIT_TICK as u32;
const CLOCK_MAX: u32 = 12;
/// Core 0 time per 17.73 ms frame that guest execution may use in AUTO.
const CLOCK_BUDGET_US: u64 = 16_800;
const VIDEO_TIMEOUT_MS: u64 = 3000;
const AUDIO_CHUNK_FRAMES: usize = 320;
const FRAME_PIXELS: usize = (HALF_W * HALF_H) as usize;

const COL_BLUE: u16 = 0x001F;
const COL_GREEN: u16 = 0x07E0;
const COL_YELLOW: u16 = 0xFFE0;

/// Short IRAM spin loop (~60 us at 240 MHz) so Core 1 polls USB responsively
/// without thrashing the shared Flash I-Cache.
#[esp_hal::ram]
fn core1_short_spin() {
    let mut n = 4_000u32;
    while n != 0 {
        core::hint::black_box(n);
        n -= 1;
    }
}

#[derive(Clone)]
struct DisplaySnapshot {
    state: RenderState,
    page_seq: u32,
    display_page_seq: *const AtomicU32,
    tvram_char: *const u8,
    tvram_attr: *const u8,
    gvram: *const u8,
    gvram_len: usize,
    pegc_vram: *const u8,
    pegc_vram_len: usize,
}

unsafe impl Send for DisplaySnapshot {}

fn make_snapshot(m: &Machine) -> DisplaySnapshot {
    let page_seq = m.bus.display_page_seq.load(Ordering::Acquire);
    DisplaySnapshot {
        state: RenderState::from_bus(&m.bus),
        page_seq,
        display_page_seq: &m.bus.display_page_seq as *const AtomicU32,
        tvram_char: m.bus.tvram_char.as_ptr(),
        tvram_attr: m.bus.tvram_attr.as_ptr(),
        gvram: m.bus.gvram.as_ptr(),
        gvram_len: m.bus.gvram.len(),
        pegc_vram: m.bus.pegc.vram.as_ptr(),
        pegc_vram_len: m.bus.pegc.vram.len(),
    }
}

#[derive(Clone, Copy)]
struct AudioRegsSnapshot {
    beep_enabled: bool,
    beep_reload: u32,
    beep_amp: i16,
    opn_regs: [u8; 11],
}

impl AudioRegsSnapshot {
    const fn silence() -> Self {
        Self {
            beep_enabled: false,
            beep_reload: 998,
            beep_amp: 5000,
            opn_regs: [0; 11],
        }
    }
}

static mut APP_CORE_STACK: Stack<16384> = Stack::new();
static DISPLAY_SNAP: Mutex<RefCell<Option<DisplaySnapshot>>> = Mutex::new(RefCell::new(None));
static AUDIO_SNAP: Mutex<Cell<AudioRegsSnapshot>> = Mutex::new(Cell::new(AudioRegsSnapshot::silence()));
static NEED_SNAPSHOT: AtomicBool = AtomicBool::new(true);
static CORE1_PAUSE_REQ: AtomicBool = AtomicBool::new(false);
static CORE1_PAUSED: AtomicBool = AtomicBool::new(false);
static LIVE_VIDEO: AtomicBool = AtomicBool::new(false);
static LIVE_SOUND: AtomicBool = AtomicBool::new(false);
static STILL_REQ: AtomicBool = AtomicBool::new(false);
static WIRE_SERIAL: AtomicU8 = AtomicU8::new(0);
static CORE1_ALIVE: AtomicU32 = AtomicU32::new(0);
static CORE1_DRAWS: AtomicU32 = AtomicU32::new(0);
static CORE1_DRAW_MS: AtomicU32 = AtomicU32::new(0);
static BOOT_MS_BASE: AtomicU32 = AtomicU32::new(0);
/// `millis()` when Core 0 last saw the guest show another page.
static PAGE_FLIP_MS: AtomicU32 = AtomicU32::new(0);
/// How long the page before that one stayed up.
static PAGE_LIFE_MS: AtomicU32 = AtomicU32::new(0);
/// Core 1 asks Core 0 to keep the guest still for one capture, and Core 0 confirms it.
static VIDEO_HOLD: AtomicBool = AtomicBool::new(false);
static VIDEO_HELD: AtomicBool = AtomicBool::new(false);
static VIDEO_SENT: AtomicU32 = AtomicU32::new(0);
static VIDEO_MISSED: AtomicU32 = AtomicU32::new(0);
static VIDEO_ENC_US: AtomicU32 = AtomicU32::new(0);
static C0_FRAME: AtomicU32 = AtomicU32::new(0);
static C0_EIP: AtomicU32 = AtomicU32::new(0);
static C0_CR0: AtomicU32 = AtomicU32::new(0);

#[inline(always)]
fn millis() -> u32 {
    Instant::now().duration_since_epoch().as_millis() as u32
}

/// A captured picture: payloads of all chunks, and what goes around them.
struct Shot {
    data: Vec<u8>,
    heads: Vec<(u8, u8, u16)>,
}

impl Shot {
    fn new() -> Self {
        Self {
            data: Vec::with_capacity(VIDEO_BUF_BYTES),
            heads: Vec::with_capacity(VIDEO_BUF_BYTES / 1024 + 8),
        }
    }
}

/// Hands captured pictures to USB a chunk at a time, alongside everything else. While one of the two
/// `Shot`s is going out, the other one can be filled.
struct VideoTx {
    active: bool,
    still: bool,
    framed: bool,
    shot: usize,
    waiting: Option<bool>,
    next: usize,
    off: usize,
    since: Instant,
}

impl VideoTx {
    fn new() -> Self {
        Self { active: false, still: false, framed: false, shot: 0, waiting: None, next: 0, off: 0, since: Instant::now() }
    }

    /// The `Shot` that may be filled now.
    fn free(&self) -> Option<usize> {
        if self.waiting.is_some() { None } else { Some(self.shot ^ 1) }
    }

    /// The free `Shot` is complete: send it now or right after the one on its way.
    fn submit(&mut self, still: bool) {
        self.waiting = Some(still);
        self.turn();
    }

    fn turn(&mut self) {
        if !self.active {
            if let Some(still) = self.waiting.take() {
                *self = Self { active: true, still, shot: self.shot ^ 1, ..Self::new() };
            }
        }
    }

    fn cancel_live(&mut self) {
        if !self.still {
            self.active = false;
        }
        if self.waiting == Some(false) {
            self.waiting = None;
        }
    }

    /// Queue up to two chunks if they fit now; never waits, so USB polling and audio stay on time.
    /// Gives the picture up after 300 ms without room (the page simply drops an unfinished picture
    /// when the next one begins). `shot` must be the one numbered `self.shot`.
    fn pump(&mut self, shot: &Shot, wire: &mut Vec<u8>) {
        for _ in 0..2 {
            if !self.active {
                return;
            }
            let Some(&(kind, serial, len)) = shot.heads.get(self.next) else {
                self.active = false;
                VIDEO_SENT.fetch_add(1, Ordering::Relaxed);
                return;
            };
            let end = self.off + len as usize;
            if !self.framed {
                wire.clear();
                encode_chunk(kind, serial, &shot.data[self.off..end], wire);
                self.framed = true;
            }
            let queued = if self.still {
                usb_composite::stream_push_chunk(wire)
            } else {
                usb_composite::stream_push_video_chunk(wire)
            };
            if !queued {
                if self.since.elapsed() > Duration::from_millis(300) {
                    self.active = false;
                }
                return;
            }
            self.since = Instant::now();
            self.framed = false;
            self.off = end;
            self.next += 1;
        }
    }
}

/// Zero-allocation fixed stack formatter shared by panic handler and Core 1 watchdog.
struct StackBuf {
    buf: [u8; 512],
    len: usize,
}

impl StackBuf {
    const fn new() -> Self {
        Self { buf: [0u8; 512], len: 0 }
    }

    fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

impl core::fmt::Write for StackBuf {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let avail = self.buf.len().saturating_sub(self.len);
        let bytes = s.as_bytes();
        let n = bytes.len().min(avail);
        self.buf[self.len..self.len + n].copy_from_slice(&bytes[..n]);
        self.len += n;
        Ok(())
    }
}

fn publish_snapshot(m: &Machine) {
    let snap = make_snapshot(m);
    critical_section::with(|cs| {
        *DISPLAY_SNAP.borrow(cs).borrow_mut() = Some(snap);
    });
    NEED_SNAPSHOT.store(false, Ordering::Release);
}

#[inline(always)]
fn publish_audio_snap(m: &Machine) {
    let snap = AudioRegsSnapshot {
        beep_enabled: m.bus.beep.enabled,
        beep_reload: m.bus.beep.reload,
        beep_amp: m.bus.beep.amplitude,
        opn_regs: m.bus.opn.ssg_regs(),
    };
    critical_section::with(|cs| {
        AUDIO_SNAP.borrow(cs).set(snap);
    });
}

fn publish_audio_silence() {
    critical_section::with(|cs| {
        AUDIO_SNAP.borrow(cs).set(AudioRegsSnapshot::silence());
    });
}

#[inline(always)]
fn hash_pal_rgb565(pal: &[u16; 256]) -> u32 {
    let mut h: u32 = 0x811C_9DC5;
    for &c in pal {
        h = (h ^ (c as u32)).wrapping_mul(0x0100_0193);
    }
    h
}

/// ESP32-S3 EXTMEM cache performance counter helpers (read-only).
mod extmem {
    const BASE: usize = 0x600C_4000;
    const DCACHE_CTRL: usize = BASE + 0x00;
    const ICACHE_CTRL: usize = BASE + 0x60;
    const IBUS_ACS_MISS_CNT: usize = BASE + 0xC8;
    const IBUS_ACS_CNT: usize = BASE + 0xCC;
    const DBUS_ACS_FLASH_MISS_CNT: usize = BASE + 0xD0;
    const DBUS_ACS_SPIRAM_MISS_CNT: usize = BASE + 0xD4;
    const DBUS_ACS_CNT: usize = BASE + 0xD8;
    const CACHE_CONF_MISC: usize = BASE + 0x14C;

    #[inline(always)]
    fn read_reg(addr: usize) -> u32 {
        unsafe { (addr as *const u32).read_volatile() }
    }

    pub fn ctrl_regs() -> (u32, u32, u32) {
        (read_reg(ICACHE_CTRL), read_reg(DCACHE_CTRL), read_reg(CACHE_CONF_MISC))
    }

    #[derive(Clone, Copy, Default)]
    pub struct CacheSnap {
        pub ibus_miss: u32,
        pub ibus_cnt: u32,
        pub dbus_flash_miss: u32,
        pub dbus_spiram_miss: u32,
        pub dbus_cnt: u32,
    }

    impl CacheSnap {
        pub fn read() -> Self {
            Self {
                ibus_miss: read_reg(IBUS_ACS_MISS_CNT),
                ibus_cnt: read_reg(IBUS_ACS_CNT),
                dbus_flash_miss: read_reg(DBUS_ACS_FLASH_MISS_CNT),
                dbus_spiram_miss: read_reg(DBUS_ACS_SPIRAM_MISS_CNT),
                dbus_cnt: read_reg(DBUS_ACS_CNT),
            }
        }
    }

    #[derive(Clone, Copy, Default)]
    pub struct CacheAcc {
        pub ibus_miss: u64,
        pub ibus_cnt: u64,
        pub dbus_flash_miss: u64,
        pub dbus_spiram_miss: u64,
        pub dbus_cnt: u64,
    }

    impl CacheAcc {
        pub fn add_delta(&mut self, prev: CacheSnap, cur: CacheSnap) {
            self.ibus_miss += cur.ibus_miss.wrapping_sub(prev.ibus_miss) as u64;
            self.ibus_cnt += cur.ibus_cnt.wrapping_sub(prev.ibus_cnt) as u64;
            self.dbus_flash_miss += cur.dbus_flash_miss.wrapping_sub(prev.dbus_flash_miss) as u64;
            self.dbus_spiram_miss += cur.dbus_spiram_miss.wrapping_sub(prev.dbus_spiram_miss) as u64;
            self.dbus_cnt += cur.dbus_cnt.wrapping_sub(prev.dbus_cnt) as u64;
        }
    }
}

/// Format ratio `num / den` as tenths of a percent (`X.Y%`) without floats.
fn pct_x10(num: u64, den: u64) -> (u64, u64) {
    if den == 0 {
        return (0, 0);
    }
    let tp = num.saturating_mul(1000) / den;
    (tp / 10, tp % 10)
}

/// Format ratio `num / den` as basis points (`X.YY%`) without floats.
fn pct_x100(num: u64, den: u64) -> (u64, u64) {
    if den == 0 {
        return (0, 0);
    }
    let bp = num.saturating_mul(10_000) / den;
    (bp / 100, bp % 100)
}

/// Return `"SRAM"` for internal ESP32-S3 RAM (`0x3FC0_0000+`) or `"PSRAM"`.
fn ptr_region(p: *const u8) -> &'static str {
    if (p as usize) >= 0x3FC0_0000 { "SRAM" } else { "PSRAM" }
}

fn log_ptrs(m: &Machine) {
    let mp = m as *const Machine as *const u8;
    let ram_p = m.bus.ram.as_ptr();
    let ext_p = m.bus.ext_ram.as_ptr();
    let gv_p = m.bus.gvram.as_ptr();
    let (ic, dc, mc) = extmem::ctrl_regs();
    let pegc_msg = if m.bus.pegc.vram.is_empty() {
        String::from("none")
    } else {
        let pp = m.bus.pegc.vram.as_ptr();
        format!("{:p}({})", pp, ptr_region(pp))
    };
    let msg = format!(
        "[ptrs] machine={:p}({}) ram={:p}({}) ext={:p}({}/{}K) gvram={:p}({}) pegc={}\r\n[mem] sizeof(M/Cpu/Bus)={}/{}/{} heap_free={} cache IC={:08X} DC={:08X} MISC={:08X}\r\n",
        mp, ptr_region(mp),
        ram_p, ptr_region(ram_p),
        ext_p, ptr_region(ext_p), m.bus.ext_ram.len() / 1024,
        gv_p, ptr_region(gv_p),
        pegc_msg,
        core::mem::size_of::<Machine>(),
        core::mem::size_of::<i386::Cpu>(),
        core::mem::size_of::<pc98_core::bus::Pc98Bus>(),
        esp_alloc::HEAP.free(),
        ic, dc, mc,
    );
    console_say(&msg);
}

fn dump_guest_state(m: &Machine, tag: &str, frames: u32) {
    use i386::{CS, EAX, EBP, EBX, ECX, EDI, EDX, ESI, ESP};
    let msg = format!(
        "\r\n[{}] f={} CS:EIP={:04X}:{:08X} EFLAGS={:08X} CR0={:08X} CR2={:08X} CR3={:08X} CPL={} fl_retry={}\r\n[regs] EAX={:08X} EBX={:08X} ECX={:08X} EDX={:08X} ESI={:08X} EDI={:08X} EBP={:08X} ESP={:08X}\r\n",
        tag,
        frames,
        m.cpu.segs[CS].selector,
        m.cpu.eip,
        m.cpu.eflags,
        m.cpu.cr[0],
        m.cpu.cr[2],
        m.cpu.cr[3],
        m.cpu.cpl,
        storage::flash_read_retries(),
        m.cpu.regs[EAX],
        m.cpu.regs[EBX],
        m.cpu.regs[ECX],
        m.cpu.regs[EDX],
        m.cpu.regs[ESI],
        m.cpu.regs[EDI],
        m.cpu.regs[EBP],
        m.cpu.regs[ESP],
    );
    console_say(&msg);
    if let Some((vec, eip, err)) = m.cpu.shutdown {
        let mut sb = StackBuf::new();
        let _ = write!(sb, "[shutdown] first fault: vec={} eip={:08X} err={:X} code:", vec, eip, err);
        if (m.cpu.cr[0] & 0x8000_0000) == 0 {
            let lin = m.cpu.segs[CS].base.wrapping_add(eip) as usize;
            for a in lin..lin.saturating_add(16) {
                let b = match a.checked_sub(0x10_0000) {
                    Some(off) => m.bus.ext_ram.get(off),
                    None => m.bus.ram.get(a),
                };
                let _ = write!(sb, " {:02X}", b.copied().unwrap_or(0xFF));
            }
        }
        let _ = write!(sb, "\r\n");
        console_say(core::str::from_utf8(sb.as_bytes()).unwrap_or(""));
    }
    let mut line = String::with_capacity(80);
    for row in 0..25usize {
        line.clear();
        for col in 0..80usize {
            let ch = m.bus.tvram_char[(row * 80 + col) * 2];
            if (0x20..=0x7E).contains(&ch) {
                line.push(ch as char);
            } else {
                line.push(' ');
            }
        }
        let trimmed = line.trim_end();
        if !trimmed.is_empty() {
            let row_msg = format!("[tv{:02}] {}\r\n", row, trimmed);
            console_say(&row_msg);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BootMode {
    Linux,
    Hdd,
    Fdd,
    PegcDemo,
}

fn console_say(s: &str) {
    if usb_composite::USB_CDC_ACTIVE.load(Ordering::Acquire) {
        usb_composite::cdc_write(s.as_bytes());
    } else {
        Printer::write_bytes(s.as_bytes());
    }
}

fn mark(lcd: &mut Lcd<'_>, idx: usize, color: u16) {
    lcd.rect(8 + idx * 32, 8, 24, 24, color);
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    storage::force_release_flash_pause();
    CORE1_PAUSE_REQ.store(false, Ordering::Release);
    let delay = Delay::new();
    let mut sb = StackBuf::new();
    let _ = writeln!(sb, "\r\n*** PANIC(c{}): {}\r", esp_hal::system::Cpu::current() as u8, info);
    let msg = core::str::from_utf8(sb.as_bytes()).unwrap_or("\r\n*** PANIC\r\n");
    loop {
        console_say(msg);
        let _ = writeln!(Printer, "{}", msg);
        delay.delay_millis(5000);
    }
}

fn build_machine(fs: &mut Option<Fs>, mode: BootMode) -> (Box<Machine>, BootMode, String) {
    if let Some(ref mut f) = fs {
        let (linux_entry, hdd_entry, fdd_entry) = f.find_boot_media();
        if mode == BootMode::Linux {
            if let Some(entry) = linux_entry {
                if let Some(disk) = f.open_sparse_hdd(&entry.name) {
                    let mut m = Box::new(Machine::new_386_5mb(build_hle_bios_rom()));
                    m.insert_hdd(0, disk);
                    let kind = if entry.name.eq_ignore_ascii_case("LINUX98.S98") { "Linux" } else { "HDD" };
                    return (m, BootMode::Linux, format!("{}: {}", kind, entry.name));
                }
            }
        }
        if matches!(mode, BootMode::Linux | BootMode::Hdd) {
            if let Some(entry) = hdd_entry {
                let mut m = Box::new(Machine::new_386_5mb(build_hle_bios_rom()));
                if let Some(bytes) = f.read_file(&entry.name) {
                    if let Ok(disk) = IdeDisk::from_bytes(bytes) {
                        m.insert_hdd(0, disk);
                        return (m, BootMode::Hdd, format!("HDD: {}", entry.name));
                    }
                }
            }
        }
        if matches!(mode, BootMode::Linux | BootMode::Hdd | BootMode::Fdd) {
            if let Some(entry) = fdd_entry {
                if let Some(bytes) = f.read_file(&entry.name) {
                    if let Ok(disk) = FloppyDisk::from_bytes(bytes) {
                        let mut m = Box::new(Machine::new_hle_bios());
                        m.insert_floppy(0, disk);
                        return (m, BootMode::Fdd, format!("FDD: {}", entry.name));
                    }
                }
            }
        }
    }
    (
        Box::new(Machine::new_pegc_demo()),
        BootMode::PegcDemo,
        String::from("256-color PEGC demo"),
    )
}

#[allow(clippy::large_stack_frames)]
#[main]
fn main() -> ! {
    let peripherals = esp_hal::init(esp_hal::Config::default().with_cpu_clock(CpuClock::max()));
    Printer::write_bytes(b"esp32-pc98 start\r\n");

    // Internal SRAM heap for LCD DMA wrapper + startup structures.
    esp_alloc::heap_allocator!(#[esp_hal::ram(reclaimed)] size: 65536);

    // Initialize ILI9341 LCD on SPI2 @ 40 MHz.
    let dc = Output::new(peripherals.GPIO2, Level::High, OutputConfig::default());
    let rst = Output::new(peripherals.GPIO1, Level::High, OutputConfig::default());
    let spi = Spi::new(
        peripherals.SPI2,
        SpiConfig::default()
            .with_frequency(Rate::from_mhz(LCD_MHZ))
            .with_mode(Mode::_0),
    )
    .unwrap()
    .with_sck(peripherals.GPIO41)
    .with_mosi(peripherals.GPIO42)
    .with_cs(peripherals.GPIO3)
    .with_dma(peripherals.DMA_CH0)
    .with_buffers(dma_rx_buffer!(64).unwrap(), dma_tx_buffer!(64).unwrap());

    let tx_a = dma_tx_buffer!(display::BAND_BYTES).unwrap();
    let tx_b = dma_tx_buffer!(display::BAND_BYTES).unwrap();
    let mut lcd = Box::new(Lcd::new(spi, dc, rst, tx_a, tx_b));
    lcd.init();
    lcd.fill_screen(COL_BLUE);

    // Initialize 8 MB Octal PSRAM @ 40 MHz.
    let psram = Psram::new(
        peripherals.PSRAM,
        PsramConfig {
            mode: PsramMode::OctalSpi,
            flash_frequency: FlashFreq::FlashFreq40m,
            ram_frequency: SpiRamFreq::Freq40m,
            ..Default::default()
        },
    );
    let (_start, psram_size) = psram.raw_parts();
    if psram_size == 0 {
        panic!("PSRAM not found");
    }
    esp_alloc::psram_allocator!(&psram);
    mark(&mut lcd, 0, COL_GREEN);

    // Mount internal FAT16 "pc98" partition (optional: falls back to built-in demo if empty).
    let mut fs = match Fs::open_and_mount(FlashStorage::new(peripherals.FLASH)) {
        Ok(mounted) => {
            mark(&mut lcd, 1, COL_GREEN);
            Some(mounted)
        }
        Err(_) => {
            mark(&mut lcd, 1, COL_YELLOW);
            None
        }
    };

    // Pre-allocate Core 1's permanent heap buffers at the bottom of PSRAM before the first
    // Machine allocation so mode switches/resets never fragment the 4.5 MB ext_ram region.
    let mut local_frame = Box::new([0u16; FRAME_PIXELS]);
    let mut framed_tmp_c1: Vec<u8> = Vec::with_capacity(3072);

    let mut shots = [Shot::new(), Shot::new()];
    let mut c1_video_wire: Vec<u8> = Vec::with_capacity(3072);
    let mut c1_audio_framed: Vec<u8> = Vec::with_capacity(3072);
    let mut c1_audio_accum: Vec<i16> = Vec::with_capacity(AUDIO_CHUNK_FRAMES * 8);
    let mut c1_audio_payload: Vec<u8> = Vec::with_capacity(AUDIO_CHUNK_FRAMES * 4 + 32);

    let (m_init, mut current_mode, mut label) = build_machine(&mut fs, BootMode::Linux);
    let mut machine: Option<Box<Machine>> = Some(m_init);
    mark(&mut lcd, 2, COL_GREEN);

    // Publish initial display snapshot before starting Core 1.
    publish_snapshot(machine.as_ref().unwrap());
    let boot_instant = Instant::now();
    BOOT_MS_BASE.store(boot_instant.duration_since_epoch().as_millis() as u32, Ordering::Release);

    // Spawn Core 1: USB Composite (CDC + UAC 1.0 Audio) + 320x200 render + ILI9341 LCD + live RLE16 stream.
    let usb_periph = Usb::new_fs(peripherals.USB_FS, peripherals.GPIO20, peripherals.GPIO19);
    let mut cpu_ctrl = CpuControl::new(peripherals.CPU_CTRL);
    let _core1_guard = cpu_ctrl
        .start_app_core(unsafe { &mut *core::ptr::addr_of_mut!(APP_CORE_STACK) }, move || {
            let mut usb = UsbComposite::new(usb_periph);
            usb_composite::USB_CDC_ACTIVE.store(true, Ordering::Release);
            let font = FontRom::new();
            let mut c1_beep = BeepSynth::new();
            let mut c1_opn = OpnSynth::new();
            let mut c1_pcm_buf = [0i16; AUDIO_CHUNK_FRAMES * 2];
            let mut c1_audio_origin = Instant::now();
            let mut c1_audio_frames: u64 = 0;
            let mut c1_audio_pos: u32 = 0;
            let mut last_draw = Instant::now();
            let mut last_snap_req = Instant::now();
            let mut last_video_send = Instant::now();
            let mut last_sent_was_pegc = false;
            let mut last_sent_pegc_seq: u32 = u32::MAX;
            let mut last_sent_pegc_pal_hash: u32 = 0;
            let mut last_lcd_was_pegc = false;
            let mut last_lcd_pegc_seq: u32 = u32::MAX;
            let mut last_lcd_pegc_pal_hash: u32 = 0;
            let mut want_fresh_pegc = false;
            let mut video_tx = VideoTx::new();
            let mut video_misses: u32 = 0;
            let mut pass_ms: u32 = 35;
            let mut wdog_last_f: u32 = u32::MAX;
            let mut wdog_since = Instant::now();
            let mut wdog_last_emit = Instant::now();

            let mut tick_c1_audio = |usb: &mut UsbComposite,
                                     f_tmp: &mut Vec<u8>,
                                     a_acc: &mut Vec<i16>,
                                     a_pay: &mut Vec<u8>,
                                     a_pos: &mut u32,
                                     a_origin: &mut Instant,
                                     a_frames: &mut u64,
                                     beep: &mut BeepSynth,
                                     opn: &mut OpnSynth| {
                let target_frames = a_origin
                    .elapsed()
                    .as_micros()
                    .saturating_mul(SAMPLE_RATE as u64)
                    / 1_000_000;
                if target_frames > a_frames.saturating_add(4800) {
                    *a_origin = Instant::now();
                    *a_frames = 0;
                    a_acc.clear();
                    return;
                }
                let need_uac = usb_composite::USB_AUDIO_STREAMING.load(Ordering::Acquire);
                let need_cdc = LIVE_VIDEO.load(Ordering::Acquire) && LIVE_SOUND.load(Ordering::Acquire);
                if !need_uac && !need_cdc {
                    *a_frames = target_frames;
                    if !a_acc.is_empty() {
                        a_acc.clear();
                    }
                    return;
                }
                let mut want = target_frames.saturating_sub(*a_frames) as usize;
                let min_step = if need_uac { 32 } else { 160 };
                if want >= min_step {
                    let asnap = critical_section::with(|cs| AUDIO_SNAP.borrow(cs).get());
                    beep.enabled = asnap.beep_enabled;
                    beep.reload = asnap.beep_reload;
                    beep.amplitude = asnap.beep_amp;
                    opn.apply_ssg_regs(&asnap.opn_regs);
                    let mut iters = 0u32;
                    while want >= min_step && iters < 4 {
                        let step = want.min(AUDIO_CHUNK_FRAMES);
                        let slice = &mut c1_pcm_buf[..step * 2];
                        beep.render_into(slice);
                        opn.mix_samples(slice);
                        *a_frames = a_frames.saturating_add(step as u64);
                        want -= step;
                        if need_uac {
                            usb_composite::push_pcm_from_core0(slice);
                        }
                        if need_cdc {
                            a_acc.extend_from_slice(slice);
                        }
                        iters += 1;
                    }
                }
                if need_cdc {
                    while a_acc.len() >= AUDIO_CHUNK_FRAMES * 2 {
                        let take = AUDIO_CHUNK_FRAMES * 2;
                        let now_ms = Instant::now()
                            .duration_since_epoch()
                            .as_millis()
                            .wrapping_sub(BOOT_MS_BASE.load(Ordering::Acquire) as u64) as u32;
                        encode_audio_chunk(*a_pos, now_ms, SAMPLE_RATE as u16, &a_acc[..take], a_pay);
                        f_tmp.clear();
                        let s = WIRE_SERIAL.fetch_add(1, Ordering::Relaxed);
                        encode_chunk(b'A', s, a_pay, f_tmp);
                        if !usb_composite::stream_push_chunk(f_tmp) {
                            let max_backlog = AUDIO_CHUNK_FRAMES * 2 * 4;
                            if a_acc.len() > max_backlog {
                                let drop_n = (a_acc.len() - max_backlog) & !1;
                                a_acc.drain(..drop_n);
                                *a_pos = a_pos.wrapping_add((drop_n / 2) as u32);
                            }
                            break;
                        }
                        *a_pos = a_pos.wrapping_add(AUDIO_CHUNK_FRAMES as u32);
                        a_acc.drain(..take);
                        usb.poll();
                    }
                }
            };

            let push_video_chunk_c1 = |usb: &mut UsbComposite,
                                       framed: &[u8],
                                       is_still: bool,
                                       pump: &mut dyn FnMut(&mut UsbComposite)|
             -> bool {
                pump(usb);
                let t0 = Instant::now();
                let limit = if is_still { Duration::from_millis(250) } else { Duration::from_millis(40) };
                loop {
                    storage::poll_flash_pause();
                    let pushed = if is_still {
                        usb_composite::stream_push_chunk(framed)
                    } else {
                        usb_composite::stream_push_video_chunk(framed)
                    };
                    if pushed {
                        break;
                    }
                    if CORE1_PAUSE_REQ.load(Ordering::Acquire)
                        || (!is_still && !LIVE_VIDEO.load(Ordering::Acquire))
                    {
                        return false;
                    }
                    if t0.elapsed() > limit {
                        return false;
                    }
                    usb.poll();
                    pump(usb);
                }
                usb.poll();
                true
            };

            storage::set_core1_ready();
            loop {
                storage::poll_flash_pause();
                if CORE1_PAUSE_REQ.load(Ordering::Acquire) {
                    video_tx = VideoTx::new();
                    video_misses = 0;
                    CORE1_PAUSED.store(true, Ordering::Release);
                    while CORE1_PAUSE_REQ.load(Ordering::Acquire) {
                        storage::poll_flash_pause();
                        usb.poll();
                        core1_short_spin();
                    }
                    c1_audio_origin = Instant::now();
                    c1_audio_frames = 0;
                    c1_audio_accum.clear();
                    c1_beep = BeepSynth::new();
                    c1_opn = OpnSynth::new();
                    last_sent_was_pegc = false;
                    last_sent_pegc_seq = u32::MAX;
                    last_lcd_was_pegc = false;
                    last_lcd_pegc_seq = u32::MAX;
                    last_lcd_pegc_pal_hash = 0;
                    want_fresh_pegc = false;
                    last_snap_req = Instant::now();
                    last_draw = Instant::now();
                    wdog_last_f = u32::MAX;
                    wdog_since = Instant::now();
                    CORE1_PAUSED.store(false, Ordering::Release);
                    continue;
                }
                usb.poll();
                tick_c1_audio(
                    &mut usb, &mut c1_audio_framed, &mut c1_audio_accum, &mut c1_audio_payload,
                    &mut c1_audio_pos, &mut c1_audio_origin, &mut c1_audio_frames,
                    &mut c1_beep, &mut c1_opn,
                );
                let cur_c0_f = C0_FRAME.load(Ordering::Relaxed);
                let cur_c0_ph = storage::c0_phase();
                if cur_c0_f != wdog_last_f || cur_c0_ph == 6 {
                    wdog_last_f = cur_c0_f;
                    wdog_since = Instant::now();
                } else if wdog_since.elapsed() >= Duration::from_secs(3)
                    && wdog_last_emit.elapsed() >= Duration::from_secs(3)
                {
                    let (fl_cnt, fl_off, fp_req, fp_ack) = storage::flash_diag();
                    let mut sb = StackBuf::new();
                    let _ = write!(
                        sb,
                        "[wdog] c0 stalled {}s: f={} ph={} cr0={:08X} eip={:08X} fl={}@{:06X} retry={} fp={}/{} c1={}\r\n",
                        wdog_since.elapsed().as_secs(),
                        cur_c0_f,
                        cur_c0_ph,
                        C0_CR0.load(Ordering::Relaxed),
                        C0_EIP.load(Ordering::Relaxed),
                        fl_cnt,
                        fl_off,
                        storage::flash_read_retries(),
                        fp_req as u8,
                        fp_ack as u8,
                        CORE1_ALIVE.load(Ordering::Relaxed),
                    );
                    usb_composite::cdc_write(sb.as_bytes());
                    wdog_last_emit = Instant::now();
                }
                CORE1_ALIVE.fetch_add(1, Ordering::Relaxed);
                if !LIVE_VIDEO.load(Ordering::Acquire) {
                    last_sent_was_pegc = false;
                    video_misses = 0;
                    video_tx.cancel_live();
                }
                video_tx.turn();
                video_tx.pump(&shots[video_tx.shot], &mut c1_video_wire);
                let still_now = STILL_REQ.swap(false, Ordering::AcqRel);
                let need_snap = last_snap_req.elapsed() >= Duration::from_millis(25);
                if !still_now && !need_snap && !want_fresh_pegc {
                    core1_short_spin();
                    continue;
                }
                let snap = critical_section::with(|cs| {
                    DISPLAY_SNAP.borrow(cs).borrow().clone()
                });
                if need_snap {
                    NEED_SNAPSHOT.store(true, Ordering::Release);
                    last_snap_req = Instant::now();
                }
                if let Some(snap) = snap {
                    if CORE1_PAUSE_REQ.load(Ordering::Acquire) {
                        continue;
                    }
                    // SAFETY: Core 0 pauses Core 1 via CORE1_PAUSE_REQ/CORE1_PAUSED before dropping Machine.
                    let tvram_char = unsafe { &*(snap.tvram_char as *const [u8; 0x2000]) };
                    let tvram_attr = unsafe { &*(snap.tvram_attr as *const [u8; 0x2000]) };
                    let gvram = unsafe { core::slice::from_raw_parts(snap.gvram, snap.gvram_len) };
                    let pegc_vram = if snap.pegc_vram_len > 0 {
                        unsafe { core::slice::from_raw_parts(snap.pegc_vram, snap.pegc_vram_len) }
                    } else {
                        &[]
                    };
                    let is_pure_pegc = snap.state.graphics_enabled
                        && snap.state.pegc_enabled
                        && pegc_vram.len() >= PEGC_VRAM_SIZE
                        && !snap.state.gdc_display_enabled;
                    let pal_hash = if is_pure_pegc {
                        hash_pal_rgb565(&snap.state.pegc_palette_rgb565)
                    } else {
                        0
                    };
                    if is_pure_pegc {
                        let live_seq = unsafe { (*snap.display_page_seq).load(Ordering::Acquire) };
                        if live_seq != snap.page_seq {
                            NEED_SNAPSHOT.store(true, Ordering::Release);
                            want_fresh_pegc = true;
                            if still_now {
                                STILL_REQ.store(true, Ordering::Release);
                            }
                            core1_short_spin();
                            continue;
                        }
                    }
                    if is_pure_pegc {
                        // One pass over the picture serves both the LCD and the browser.
                        let mut snap = snap;
                        let lcd_elapsed = last_draw.elapsed();
                        let lcd_due = !last_lcd_was_pegc
                            || snap.page_seq != last_lcd_pegc_seq
                            || (pal_hash != last_lcd_pegc_pal_hash && lcd_elapsed >= Duration::from_millis(50))
                            || lcd_elapsed >= Duration::from_millis(250);
                        let video_elapsed = last_video_send.elapsed();
                        let video_due = still_now
                            || (LIVE_VIDEO.load(Ordering::Acquire)
                                && (!last_sent_was_pegc
                                    || snap.page_seq != last_sent_pegc_seq
                                    || (pal_hash != last_sent_pegc_pal_hash && video_elapsed >= Duration::from_millis(120))
                                    || video_elapsed >= Duration::from_millis(400)));
                        let slot = if video_due { video_tx.free() } else { None };
                        if still_now && slot.is_none() {
                            // Both are taken by earlier pictures: take the photo a little later.
                            STILL_REQ.store(true, Ordering::Release);
                        }
                        if !lcd_due && slot.is_none() {
                            want_fresh_pegc = false;
                            continue;
                        }
                        let still = still_now && slot.is_some();
                        // Start while the page will still be up long enough, else wait for the next one.
                        // After two misses (or for a photo) Core 0 holds the guest for one picture.
                        let hold = still || video_misses >= 2;
                        let age = millis().wrapping_sub(PAGE_FLIP_MS.load(Ordering::Acquire));
                        let life = PAGE_LIFE_MS.load(Ordering::Relaxed);
                        if !hold && age > 8 && age < 150 && age + pass_ms + 8 > life {
                            want_fresh_pegc = true;
                            NEED_SNAPSHOT.store(true, Ordering::Release);
                            core1_short_spin();
                            continue;
                        }
                        if hold {
                            VIDEO_HOLD.store(true, Ordering::Release);
                            let t = Instant::now();
                            while !VIDEO_HELD.load(Ordering::Acquire)
                                && !CORE1_PAUSE_REQ.load(Ordering::Acquire)
                                && t.elapsed() < Duration::from_millis(60)
                            {
                                storage::poll_flash_pause();
                                usb.poll();
                                core1_short_spin();
                            }
                            if let Some(held) = critical_section::with(|cs| DISPLAY_SNAP.borrow(cs).borrow().clone()) {
                                snap = held;
                            }
                        }
                        let t_pass = Instant::now();
                        let mut pal_be = [0u16; 256];
                        for (be, &c) in pal_be.iter_mut().zip(&snap.state.pegc_palette_rgb565) {
                            *be = c.to_be();
                        }
                        let (low, high) = shots.split_at_mut(1);
                        let (mut fill, going) = match slot {
                            Some(0) => (Some(&mut low[0]), &high[0]),
                            Some(_) => (Some(&mut high[0]), &low[0]),
                            None => (None, if video_tx.shot == 0 { &low[0] } else { &high[0] }),
                        };
                        lcd.stream_begin();
                        let mut on_row = |y: usize, row: &[u8]| -> bool {
                            if (y & 1) == 0 {
                                lcd.stream_line(|line| {
                                    for (px, dots) in line.iter_mut().zip(row.chunks_exact(4)) {
                                        *px = pal_be[dots[0] as usize] as u32 | (pal_be[dots[2] as usize] as u32) << 16;
                                    }
                                });
                            }
                            if (y & 3) == 3 {
                                storage::poll_flash_pause();
                                usb.poll();
                                video_tx.pump(going, &mut c1_video_wire);
                            }
                            if (y & 15) != 15 {
                                return true;
                            }
                            tick_c1_audio(
                                &mut usb, &mut c1_audio_framed, &mut c1_audio_accum, &mut c1_audio_payload,
                                &mut c1_audio_pos, &mut c1_audio_origin, &mut c1_audio_frames,
                                &mut c1_beep, &mut c1_opn,
                            );
                            !CORE1_PAUSE_REQ.load(Ordering::Acquire)
                                && unsafe { (*snap.display_page_seq).load(Ordering::Acquire) } == snap.page_seq
                        };
                        let mut fits = true;
                        let now_ms = millis().wrapping_sub(BOOT_MS_BASE.load(Ordering::Acquire));
                        let complete = if let Some(fill) = &mut fill {
                            let mut ser = WIRE_SERIAL.load(Ordering::Relaxed);
                            fill.data.clear();
                            fill.heads.clear();
                            let complete = encode_pal8v2_frame_steps(&snap.state, pegc_vram, now_ms, &mut ser, &mut |step| {
                                let (k, s, p) = match step {
                                    FrameStep::Row(y, row) => return on_row(y, row),
                                    FrameStep::Chunk(k, s, p) => (k, s, p),
                                };
                                if fill.data.len() + p.len() <= fill.data.capacity() && fill.heads.len() < fill.heads.capacity() {
                                    fill.data.extend_from_slice(p);
                                    fill.heads.push((k, s, p.len() as u16));
                                } else {
                                    fits = false;
                                }
                                true
                            });
                            WIRE_SERIAL.store(ser, Ordering::Relaxed);
                            complete
                        } else {
                            let page = (snap.state.display_page & 1) * PEGC_PAGE_STRIDE;
                            (0..SCREEN_H as usize).all(|y| {
                                let at = page + y * SCREEN_W as usize;
                                on_row(y, &pegc_vram[at..at + SCREEN_W as usize])
                            })
                        };
                        lcd.stream_end();
                        VIDEO_HOLD.store(false, Ordering::Release);
                        let us = t_pass.elapsed().as_micros() as u32;
                        if slot.is_some() {
                            VIDEO_ENC_US.fetch_add(us, Ordering::Relaxed);
                        }
                        if !complete {
                            if slot.is_some() {
                                VIDEO_MISSED.fetch_add(1, Ordering::Relaxed);
                            }
                            video_misses += 1;
                            NEED_SNAPSHOT.store(true, Ordering::Release);
                            want_fresh_pegc = true;
                            if still {
                                STILL_REQ.store(true, Ordering::Release);
                            }
                            continue;
                        }
                        video_misses = 0;
                        want_fresh_pegc = false;
                        pass_ms = us / 1000;
                        let drawn_pal = hash_pal_rgb565(&snap.state.pegc_palette_rgb565);
                        CORE1_DRAWS.fetch_add(1, Ordering::Relaxed);
                        CORE1_DRAW_MS.fetch_add(us / 1000, Ordering::Relaxed);
                        last_draw = Instant::now();
                        last_lcd_was_pegc = true;
                        last_lcd_pegc_seq = snap.page_seq;
                        last_lcd_pegc_pal_hash = drawn_pal;
                        if slot.is_none() {
                            continue;
                        }
                        if fits {
                            video_tx.submit(still);
                        } else {
                            // Too detailed to hold in memory: send it as it is encoded instead. It may
                            // show a page change halfway down, which beats showing nothing.
                            let mut ser = WIRE_SERIAL.load(Ordering::Relaxed);
                            let mut send_ok = true;
                            encode_pal8v2_frame_chunks(&snap.state, pegc_vram, now_ms, &mut ser, &mut |k: u8, s: u8, p: &[u8]| {
                                storage::poll_flash_pause();
                                if send_ok {
                                    framed_tmp_c1.clear();
                                    encode_chunk(k, s, p, &mut framed_tmp_c1);
                                    let mut do_pump = |u: &mut UsbComposite| {
                                        tick_c1_audio(
                                            u, &mut c1_audio_framed, &mut c1_audio_accum, &mut c1_audio_payload,
                                            &mut c1_audio_pos, &mut c1_audio_origin, &mut c1_audio_frames,
                                            &mut c1_beep, &mut c1_opn,
                                        );
                                    };
                                    send_ok = push_video_chunk_c1(&mut usb, &framed_tmp_c1, still, &mut do_pump);
                                }
                            });
                            WIRE_SERIAL.store(ser, Ordering::Relaxed);
                        }
                        last_video_send = Instant::now();
                        last_sent_was_pegc = true;
                        last_sent_pegc_seq = snap.page_seq;
                        last_sent_pegc_pal_hash = drawn_pal;
                        continue;
                    }
                    want_fresh_pegc = false;
                    let lcd_elapsed = last_draw.elapsed();
                    if lcd_elapsed >= Duration::from_millis(25) {
                        let mut aborted = false;
                        for y in 0..HALF_H {
                            if y % 8 == 0 {
                                storage::poll_flash_pause();
                            }
                            if y % 16 == 0 {
                                if CORE1_PAUSE_REQ.load(Ordering::Acquire) {
                                    aborted = true;
                                    break;
                                }
                                usb.poll();
                                video_tx.pump(&shots[video_tx.shot], &mut c1_video_wire);
                                tick_c1_audio(
                                    &mut usb, &mut c1_audio_framed, &mut c1_audio_accum, &mut c1_audio_payload,
                                    &mut c1_audio_pos, &mut c1_audio_origin, &mut c1_audio_frames,
                                    &mut c1_beep, &mut c1_opn,
                                );
                            }
                            let off = (y * HALF_W) as usize;
                            render_line_half_from_state(
                                &snap.state,
                                tvram_char,
                                tvram_attr,
                                gvram,
                                pegc_vram,
                                &font,
                                y,
                                &mut local_frame[off..off + HALF_W as usize],
                                true,
                            );
                        }
                        if aborted {
                            continue;
                        }
                        let t0 = Instant::now();
                        let mut band_idx: u32 = 0;
                        lcd.draw_rgb565_frame(&local_frame, || {
                            storage::poll_flash_pause();
                            usb.poll();
                            video_tx.pump(&shots[video_tx.shot], &mut c1_video_wire);
                            band_idx = band_idx.wrapping_add(1);
                            if (band_idx & 3) == 0 {
                                tick_c1_audio(
                                    &mut usb, &mut c1_audio_framed, &mut c1_audio_accum, &mut c1_audio_payload,
                                    &mut c1_audio_pos, &mut c1_audio_origin, &mut c1_audio_frames,
                                    &mut c1_beep, &mut c1_opn,
                                );
                            }
                        });
                        let draw_ms = t0.elapsed().as_millis() as u32;
                        CORE1_DRAWS.fetch_add(1, Ordering::Relaxed);
                        CORE1_DRAW_MS.fetch_add(draw_ms, Ordering::Relaxed);
                        last_draw = Instant::now();
                        last_lcd_was_pegc = false;
                    }

                    let want_live_send =
                        LIVE_VIDEO.load(Ordering::Acquire) && last_video_send.elapsed() >= Duration::from_millis(60);
                    if still_now || want_live_send {
                        // Never mix the rest of a 256-color picture into a text one.
                        video_tx = VideoTx::new();
                        let now_ms = millis().wrapping_sub(BOOT_MS_BASE.load(Ordering::Acquire));
                        let mut ser = WIRE_SERIAL.load(Ordering::Relaxed);
                        let mut send_ok = true;
                        let mut emit = |k: u8, s: u8, p: &[u8]| {
                            storage::poll_flash_pause();
                            if !send_ok {
                                return;
                            }
                            framed_tmp_c1.clear();
                            encode_chunk(k, s, p, &mut framed_tmp_c1);
                            let mut do_pump = |u: &mut UsbComposite| {
                                tick_c1_audio(
                                    u, &mut c1_audio_framed, &mut c1_audio_accum, &mut c1_audio_payload,
                                    &mut c1_audio_pos, &mut c1_audio_origin, &mut c1_audio_frames,
                                    &mut c1_beep, &mut c1_opn,
                                );
                            };
                            send_ok = push_video_chunk_c1(&mut usb, &framed_tmp_c1, still_now, &mut do_pump);
                        };
                        if !snap.state.pegc_enabled && (!snap.state.graphics_enabled || !snap.state.gvram_dirty) {
                            last_sent_was_pegc = false;
                            if !encode_text_frame_chunks(&snap.state, tvram_char, tvram_attr, now_ms, &mut ser, &mut emit) {
                                encode_state_rle16_frame_chunks(
                                    &snap.state, tvram_char, tvram_attr, gvram, pegc_vram, &font, now_ms, &mut ser, &mut emit,
                                );
                            }
                        } else {
                            last_sent_was_pegc = false;
                            encode_state_rle16_frame_chunks(
                                &snap.state, tvram_char, tvram_attr, gvram, pegc_vram, &font, now_ms, &mut ser, &mut emit,
                            );
                        }
                        WIRE_SERIAL.store(ser, Ordering::Relaxed);
                        last_video_send = Instant::now();
                    }
                }
            }
        })
        .expect("start app core");

    while !storage::is_core1_ready() {}

    let boot_msg = format!(
        "\r\nesp32-pc98 v{} ready ({}, PSRAM {} MB)\r\n",
        env!("CARGO_PKG_VERSION"),
        label,
        psram_size / (1024 * 1024)
    );
    console_say(&boot_msg);
    log_ptrs(machine.as_ref().unwrap());

    let mut parser = CommandParser::new();
    let mut live_video = false;
    let mut video_last_ping = Instant::now();
    let mut ptrs_logged_since_connect = false;

    // Helper: push PC-98 POST memory check + exact real-time "ピポッ！" chime.
    // Core 1 synthesizes continuous 32 kHz audio from AUDIO_SNAP with zero blocking.
    let play_pipo = |m: &mut Machine| {
        storage::set_c0_phase(6);
        let post_start = Instant::now();
        let mut f_idx: u64 = 0;
        m.run_pipo_post(|mm| {
            mm.clear_audio();
            publish_audio_snap(mm);
            let need_draw = f_idx == 0 || (f_idx < 30 && f_idx % 6 == 0) || f_idx == 29;
            if need_draw {
                publish_snapshot(mm);
            }
            f_idx += 1;
            let target = Duration::from_millis(f_idx * 18);
            while post_start.elapsed() < target {}
        });
        publish_audio_snap(m);
        storage::set_c0_phase(0);
    };

    // Show PC-98 memory check + "ピポッ！" chime on startup.
    play_pipo(machine.as_mut().unwrap());

    let mut frames: u32 = 0;
    // Frames since this Machine was built (unlike `frames`, restarts on reset / mode switch).
    let mut guest_frames: u32 = 0;
    // The image check compares against a standard-clock boot, so skip it once the clock changed.
    let mut std_clock_boot = true;
    let mut halt_dumped = false;
    let mut logged_boot32 = false;
    let mut logged_paging = false;
    let mut last_pub_page_seq: u32 = machine.as_ref().unwrap().bus.display_page_seq.load(Ordering::Relaxed);
    let mut pace_8mhz = true;
    let mut pace_origin_time = Instant::now();
    // Guest time since `pace_origin_time`, in standard-clock cycles whatever the CPU clock is.
    let mut pace_cycles: u64 = 0;
    // Guest CPU clock in ~2 MHz steps. With `auto_clock`, spare Core 0 time raises it.
    let mut auto_clock = false;
    let mut clock_steps: u32 = CLOCK_STD;
    let mut auto_us: u64 = 0;
    let mut auto_n: u32 = 0;
    let pace_delay = Delay::new();
    let mut wait_us_acc: u64 = 0;
    let mut stat_late: u32 = 0;
    let mut stat_time = Instant::now();
    let mut stat_frames: u32 = 0;
    let mut stat_start_cycles: u64 = machine.as_ref().unwrap().cpu.cycles;
    let mut cpu_us: u64 = 0;
    let mut audio_us: u64 = 0;
    let mut render_us: u64 = 0;
    let mut wire_us: u64 = 0;
    let mut stat_c1_draws: u32 = CORE1_DRAWS.load(Ordering::Relaxed);
    let mut stat_c1_ms: u32 = CORE1_DRAW_MS.load(Ordering::Relaxed);
    let mut last_cache = extmem::CacheSnap::read();
    let mut cache_acc = extmem::CacheAcc::default();

    loop {
        if usb_composite::USB_BOOTLOADER_REQ.load(Ordering::Acquire) {
            usb_composite::enter_download_mode();
        }

        // Drain browser serial commands.
        let mut reset_stat_window = false;
        while let Some(b) = usb_composite::cdc_read_byte() {
            if let Some(ev) = parser.feed(b) {
                match ev {
                    HostEvent::Key { code, down } => {
                        machine.as_mut().unwrap().key(code, down);
                    }
                    HostEvent::Video { cmd, sound } => {
                        LIVE_SOUND.store(sound, Ordering::Release);
                        video_last_ping = Instant::now();
                        match cmd {
                            b'0' => {
                                live_video = false;
                                LIVE_VIDEO.store(false, Ordering::Release);
                                LIVE_SOUND.store(false, Ordering::Release);
                                usb_composite::stream_clear();
                            }
                            b'1' => {
                                live_video = true;
                                LIVE_VIDEO.store(true, Ordering::Release);
                            }
                            b'2' => {
                                live_video = true;
                                LIVE_VIDEO.store(true, Ordering::Release);
                                ptrs_logged_since_connect = false;
                            }
                            b'3' => {
                                publish_snapshot(machine.as_ref().unwrap());
                                STILL_REQ.store(true, Ordering::Release);
                            }
                            _ => {}
                        }
                    }
                    HostEvent::Control(c) => match c {
                        b'b' => usb_composite::enter_download_mode(),
                        b'r' | b'0' | b'1' | b'2' | b'3' => {
                            let target = match c {
                                b'0' => BootMode::Linux,
                                b'1' => BootMode::Hdd,
                                b'2' => BootMode::Fdd,
                                b'3' => BootMode::PegcDemo,
                                _ => current_mode,
                            };
                            // Pause Core 1 before dropping Machine so raw display pointers stay valid.
                            publish_audio_silence();
                            CORE1_PAUSE_REQ.store(true, Ordering::Release);
                            while !CORE1_PAUSED.load(Ordering::Acquire) {}
                            STILL_REQ.store(false, Ordering::Release);
                            usb_composite::stream_clear();
                            critical_section::with(|cs| {
                                *DISPLAY_SNAP.borrow(cs).borrow_mut() = None;
                            });
                            drop(machine.take());
                            label.clear();
                            label.shrink_to_fit();
                            let (m, mode, lbl) = build_machine(&mut fs, target);
                            machine = Some(m);
                            current_mode = mode;
                            label = lbl;
                            publish_snapshot(machine.as_ref().unwrap());
                            publish_audio_snap(machine.as_ref().unwrap());
                            CORE1_PAUSE_REQ.store(false, Ordering::Release);
                            let tag = if c == b'r' { "reset" } else { "boot" };
                            let msg = format!("\r\n[{}] {}\r\n", tag, label);
                            console_say(&msg);
                            log_ptrs(machine.as_ref().unwrap());
                            play_pipo(machine.as_mut().unwrap());
                            halt_dumped = false;
                            guest_frames = 0;
                            std_clock_boot = true;
                            reset_stat_window = true;
                        }
                        b'd' => {
                            dump_guest_state(machine.as_ref().unwrap(), "dump", frames);
                        }
                        b'p' => {
                            console_say("\r\n[pipo] memory check + chime\r\n");
                            play_pipo(machine.as_mut().unwrap());
                            reset_stat_window = true;
                        }
                        b't' => {
                            pace_8mhz = !pace_8mhz;
                            pace_origin_time = Instant::now();
                            pace_cycles = 0;
                            console_say(if pace_8mhz {
                                "\r\n[speed] 8MHz (56.4Hz cap ON)\r\n"
                            } else {
                                "\r\n[speed] MAX (full speed)\r\n"
                            });
                        }
                        b'c' => {
                            auto_clock = !auto_clock;
                            clock_steps = CLOCK_STD;
                            auto_us = 0;
                            auto_n = 0;
                            console_say(if auto_clock {
                                "\r\n[clock] AUTO (faster CPU when there is time to spare)\r\n"
                            } else {
                                "\r\n[clock] 8MHz\r\n"
                            });
                        }
                        b's' => {
                            let msg = format!(
                                "\r\n[status] mode={} pace={} frames={} eip={:08X} c1={}\r\n",
                                label,
                                if pace_8mhz { "8MHz" } else { "MAX" },
                                frames,
                                machine.as_ref().unwrap().cpu.eip,
                                CORE1_ALIVE.load(Ordering::Relaxed)
                            );
                            console_say(&msg);
                            log_ptrs(machine.as_ref().unwrap());
                            ptrs_logged_since_connect = true;
                        }
                        _ => {}
                    },
                }
            }
        }

        if reset_stat_window {
            pace_origin_time = Instant::now();
            pace_cycles = 0;
            wait_us_acc = 0;
            stat_late = 0;
            stat_time = Instant::now();
            stat_frames = 0;
            stat_start_cycles = machine.as_ref().unwrap().cpu.cycles;
            cpu_us = 0;
            audio_us = 0;
            render_us = 0;
            wire_us = 0;
            stat_c1_draws = CORE1_DRAWS.load(Ordering::Relaxed);
            stat_c1_ms = CORE1_DRAW_MS.load(Ordering::Relaxed);
            last_cache = extmem::CacheSnap::read();
            cache_acc = extmem::CacheAcc::default();
            last_pub_page_seq = machine.as_ref().unwrap().bus.display_page_seq.load(Ordering::Relaxed);
            logged_boot32 = false;
            logged_paging = false;
        }

        if live_video && video_last_ping.elapsed() > Duration::from_millis(VIDEO_TIMEOUT_MS) {
            live_video = false;
            LIVE_VIDEO.store(false, Ordering::Release);
            LIVE_SOUND.store(false, Ordering::Release);
            usb_composite::stream_clear();
        }

        std_clock_boot &= clock_steps == CLOCK_STD;
        if guest_frames == diag::CHECK_FRAME && std_clock_boot && label.starts_with("Linux") {
            diag::check_linux_image(machine.as_ref().unwrap(), &mut fs);
        }
        guest_frames = guest_frames.saturating_add(1);

        let m = machine.as_mut().unwrap();
        C0_FRAME.store(frames, Ordering::Relaxed);
        C0_EIP.store(m.cpu.eip, Ordering::Relaxed);
        C0_CR0.store(m.cpu.cr[0], Ordering::Relaxed);
        storage::set_c0_phase(1);
        m.set_clock_steps(clock_steps);
        let c_before = m.cpu.cycles;
        let t_cpu = Instant::now();
        m.run_frame_cpu();
        let frame_us = t_cpu.elapsed().as_micros();
        cpu_us = cpu_us.saturating_add(frame_us);
        pace_cycles += (m.cpu.cycles - c_before) * CLOCK_STD as u64 / clock_steps as u64;
        if auto_clock {
            auto_us += frame_us;
            auto_n += 1;
            if auto_n == 4 {
                // Largest clock whose frame still fits in real time; rise one step at a time.
                let fit = clock_steps as u64 * CLOCK_BUDGET_US * 4 / auto_us.max(1);
                let fit = fit.clamp(CLOCK_STD as u64, CLOCK_MAX as u64) as u32;
                clock_steps = fit.min(clock_steps + 1);
                auto_us = 0;
                auto_n = 0;
            }
        }
        C0_EIP.store(m.cpu.eip, Ordering::Relaxed);
        C0_CR0.store(m.cpu.cr[0], Ordering::Relaxed);
        storage::set_c0_phase(5);

        if !logged_boot32 && m.cpu.segs[i386::CS].d_b {
            logged_boot32 = true;
            let (fl_cnt, _, _, _) = storage::flash_diag();
            let msg = format!(
                "[boot32] f={} CS:EIP={:04X}:{:08X} CR0={:08X} fl={} retry={}\r\n",
                frames,
                m.cpu.segs[i386::CS].selector,
                m.cpu.eip,
                m.cpu.cr[0],
                fl_cnt,
                storage::flash_read_retries(),
            );
            console_say(&msg);
        }
        if !logged_paging && (m.cpu.cr[0] & 0x8000_0000) != 0 {
            logged_paging = true;
            let (fl_cnt, _, _, _) = storage::flash_diag();
            let msg = format!(
                "[paging] f={} CS:EIP={:04X}:{:08X} CR0={:08X} CR3={:08X} fl={} retry={}\r\n",
                frames,
                m.cpu.segs[i386::CS].selector,
                m.cpu.eip,
                m.cpu.cr[0],
                m.cpu.cr[3],
                fl_cnt,
                storage::flash_read_retries(),
            );
            console_say(&msg);
        }

        if !halt_dumped && m.cpu.halted && (m.cpu.eflags & 0x200) == 0 {
            halt_dumped = true;
            dump_guest_state(m, "halt", frames);
        }

        // Publish lightweight audio register snapshot (~<1 us); Core 1 synthesizes continuous 32 kHz PCM.
        let t_aud = Instant::now();
        m.advance_frame_no_audio();
        publish_audio_snap(m);
        audio_us = audio_us.saturating_add(t_aud.elapsed().as_micros());

        // Publish lightweight register/palette snapshot on page flip or Core 1 request (~<5 us).
        let cur_page_seq = m.bus.display_page_seq.load(Ordering::Relaxed);
        if cur_page_seq != last_pub_page_seq || NEED_SNAPSHOT.load(Ordering::Acquire) {
            let t_rnd = Instant::now();
            if cur_page_seq != last_pub_page_seq {
                let now = millis();
                PAGE_LIFE_MS.store(now.wrapping_sub(PAGE_FLIP_MS.load(Ordering::Relaxed)), Ordering::Relaxed);
                PAGE_FLIP_MS.store(now, Ordering::Release);
            }
            publish_snapshot(m);
            last_pub_page_seq = cur_page_seq;
            render_us = render_us.saturating_add(t_rnd.elapsed().as_micros());
        }

        if VIDEO_HOLD.load(Ordering::Acquire) {
            // The guest flips pages faster than Core 1 can capture one: stand still for one picture.
            publish_snapshot(m);
            VIDEO_HELD.store(true, Ordering::Release);
            let t = Instant::now();
            while VIDEO_HOLD.load(Ordering::Acquire) && t.elapsed() < Duration::from_millis(80) {}
            VIDEO_HELD.store(false, Ordering::Release);
        }

        if pace_8mhz {
            // 140,000 cycles per 56.4 Hz frame = 7,896,000 Hz => 125 / 987 us per cycle.
            let emu_us = pace_cycles.saturating_mul(125) / 987;
            let real_us = pace_origin_time.elapsed().as_micros();
            if emu_us > real_us {
                let w = (emu_us - real_us).min(50_000);
                pace_delay.delay_micros(w as u32);
                wait_us_acc = wait_us_acc.saturating_add(w);
            } else if real_us > emu_us + 30_000 {
                pace_origin_time = Instant::now();
                pace_cycles = 0;
                stat_late = stat_late.saturating_add(1);
            }
        }

        let cur_cache = extmem::CacheSnap::read();
        cache_acc.add_delta(last_cache, cur_cache);
        last_cache = cur_cache;

        frames = frames.wrapping_add(1);
        C0_FRAME.store(frames, Ordering::Relaxed);
        storage::set_c0_phase(0);
        stat_frames += 1;
        if stat_time.elapsed() >= Duration::from_secs(3) {
            let total_us = stat_time.elapsed().as_micros().max(1);
            let cyc = m.cpu.cycles.wrapping_sub(stat_start_cycles).max(1);
            let khz = cyc.saturating_mul(1000) / total_us;
            let target_khz = (pc98_core::machine::CYCLES_PER_FRAME * 564) / 10_000;
            let (rt_p, rt_f) = pct_x10(khz, target_khz);
            let fps_x10 = (stat_frames as u64).saturating_mul(10_000_000) / total_us;
            let tot_ns_x10 = total_us.saturating_mul(10_000) / cyc;
            let other_us = total_us.saturating_sub(cpu_us + audio_us + render_us + wire_us + wait_us_acc);
            let (cpu_p, cpu_f) = pct_x10(cpu_us, total_us);
            let (aud_p, aud_f) = pct_x10(audio_us, total_us);
            let (rnd_p, rnd_f) = pct_x10(render_us, total_us);
            let (wir_p, wir_f) = pct_x10(wire_us, total_us);
            let (wai_p, wai_f) = pct_x10(wait_us_acc, total_us);
            let (oth_p, oth_f) = pct_x10(other_us, total_us);
            let c1_now_d = CORE1_DRAWS.load(Ordering::Relaxed);
            let c1_now_m = CORE1_DRAW_MS.load(Ordering::Relaxed);
            let c1_d = c1_now_d.wrapping_sub(stat_c1_draws);
            let c1_m = c1_now_m.wrapping_sub(stat_c1_ms);
            let c1_avg = if c1_d > 0 { c1_m / c1_d } else { 0 };
            // Browser pictures: sent + missed, and the average capture time.
            let vid_d = VIDEO_SENT.swap(0, Ordering::Relaxed);
            let vid_miss = VIDEO_MISSED.swap(0, Ordering::Relaxed);
            let vid_ms = VIDEO_ENC_US.swap(0, Ordering::Relaxed) / 1000 / (vid_d + vid_miss).max(1);
            let (im_p, im_f) = pct_x100(cache_acc.ibus_miss, cache_acc.ibus_cnt);
            let (dm_p, dm_f) = pct_x100(cache_acc.dbus_spiram_miss, cache_acc.dbus_cnt);
            let msg = format!(
                "[perf] f={} fps={}.{} ({}kHz {}.{}%) tot={}.{}ns/c | cpu={}.{}% aud={}.{}% rnd={}.{}% wire={}.{}% wait={}.{}% oth={}.{}% | c1={}x/{}ms vid={}+{}/{}ms | pace={} clk={}MHz late={} eip={:08X}\r\n[cache] ibus_miss={}/{}({}.{:02}%) dbus_psram={}/{}({}.{:02}%) dbus_flash={} fl_retry={}\r\n",
                frames,
                fps_x10 / 10, fps_x10 % 10,
                khz, rt_p, rt_f,
                tot_ns_x10 / 10, tot_ns_x10 % 10,
                cpu_p, cpu_f,
                aud_p, aud_f,
                rnd_p, rnd_f,
                wir_p, wir_f,
                wai_p, wai_f,
                oth_p, oth_f,
                c1_d, c1_avg,
                vid_d, vid_miss, vid_ms,
                if pace_8mhz { "8MHz" } else { "MAX" },
                clock_steps * 2,
                stat_late,
                m.cpu.eip,
                cache_acc.ibus_miss, cache_acc.ibus_cnt, im_p, im_f,
                cache_acc.dbus_spiram_miss, cache_acc.dbus_cnt, dm_p, dm_f,
                cache_acc.dbus_flash_miss,
                storage::flash_read_retries(),
            );
            console_say(&msg);
            if !ptrs_logged_since_connect {
                log_ptrs(m);
                ptrs_logged_since_connect = true;
            }
            stat_time = Instant::now();
            stat_frames = 0;
            stat_start_cycles = m.cpu.cycles;
            cpu_us = 0;
            audio_us = 0;
            render_us = 0;
            wire_us = 0;
            wait_us_acc = 0;
            stat_late = 0;
            stat_c1_draws = c1_now_d;
            stat_c1_ms = c1_now_m;
            cache_acc = extmem::CacheAcc::default();
        }
    }
}
