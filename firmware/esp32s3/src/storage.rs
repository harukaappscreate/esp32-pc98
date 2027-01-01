//! Read-only FAT16 access to the internal `"pc98"` flash partition.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use alloc::boxed::Box;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::sync::atomic::{fence, AtomicBool, AtomicU32, AtomicU8, Ordering};
use esp_bootloader_esp_idf::partitions;
use esp_storage::FlashStorage;
use pc98_core::ide::{
    parse_s98_header, parse_s98_run, IdeDisk, SparseReader, S98_HEADER_SIZE, S98_RUN_ENTRY_SIZE,
};
use pc98_flashfs::{DirEntry, File, Storage, Volume};

pub const PARTITION_LABEL: &str = "pc98";

static CORE1_READY: AtomicBool = AtomicBool::new(false);
static FLASH_PAUSE_REQ: AtomicBool = AtomicBool::new(false);
static FLASH_PAUSED: AtomicBool = AtomicBool::new(false);
static FLASH_READ_RETRIES: AtomicU32 = AtomicU32::new(0);
static C0_PHASE: AtomicU8 = AtomicU8::new(0);
static FLASH_READ_COUNT: AtomicU32 = AtomicU32::new(0);
static FLASH_LAST_OFF: AtomicU32 = AtomicU32::new(0);

pub fn set_core1_ready() {
    CORE1_READY.store(true, Ordering::Release);
}

pub fn is_core1_ready() -> bool {
    CORE1_READY.load(Ordering::Acquire)
}

pub fn flash_read_retries() -> u32 {
    FLASH_READ_RETRIES.load(Ordering::Relaxed)
}

#[inline(always)]
pub fn set_c0_phase(p: u8) {
    C0_PHASE.store(p, Ordering::Relaxed);
}

#[inline(always)]
pub fn c0_phase() -> u8 {
    C0_PHASE.load(Ordering::Relaxed)
}

pub fn flash_diag() -> (u32, u32, bool, bool) {
    (
        FLASH_READ_COUNT.load(Ordering::Relaxed),
        FLASH_LAST_OFF.load(Ordering::Relaxed),
        FLASH_PAUSE_REQ.load(Ordering::Relaxed),
        FLASH_PAUSED.load(Ordering::Relaxed),
    )
}

/// Immediately release a Core 1 flash-pause request (used from panic handler).
pub fn force_release_flash_pause() {
    FLASH_PAUSE_REQ.store(false, Ordering::Release);
}

/// Pure-IRAM wait loop for Core 1 while Core 0 performs an SPI1 flash read.
/// Executes with Core 1 interrupts masked, drains any in-flight SPI0 cache fill,
/// executes zero Flash `.text` calls, touches zero PSRAM, and holds zero locks.
#[esp_hal::ram]
fn core1_flash_wait() {
    esp_hal::xtensa_lx::interrupt::free(|| {
        fence(Ordering::SeqCst);
        let mut drain = 64u32;
        while drain != 0 {
            core::hint::black_box(drain);
            drain -= 1;
        }
        fence(Ordering::SeqCst);
        FLASH_PAUSED.store(true, Ordering::Release);
        while FLASH_PAUSE_REQ.load(Ordering::Acquire) {
            core::hint::spin_loop();
        }
        FLASH_PAUSED.store(false, Ordering::Release);
    });
}

/// Lightweight Core 1 yield point called frequently across all Core 1 loops.
#[inline(always)]
pub fn poll_flash_pause() {
    if FLASH_PAUSE_REQ.load(Ordering::Acquire) {
        core1_flash_wait();
    }
}

/// Brief pure-IRAM MSPI settle so any in-flight SPI0 cache fill/eviction drains
/// before Core 0 initiates an SPI1 `esp_rom_spiflash_read`.
#[esp_hal::ram]
fn core0_mspi_settle() {
    fence(Ordering::SeqCst);
    let mut n = 384u32;
    while n != 0 {
        core::hint::black_box(n);
        n -= 1;
    }
    fence(Ordering::SeqCst);
}

#[inline(always)]
fn ptr_in_internal_sram(p: *const u8) -> bool {
    let a = p as usize;
    (0x3FC8_0000..0x3FD0_0000).contains(&a)
}

/// Byte-addressed read-only view of the `"pc98"` flash partition.
pub struct Partition {
    flash: FlashStorage<'static>,
    base: u32,
    len: u32,
}

impl Storage for Partition {
    fn read(&mut self, offset: u32, buf: &mut [u8]) -> bool {
        if (offset as u64) + (buf.len() as u64) > (self.len as u64) {
            return false;
        }
        if buf.is_empty() {
            return true;
        }
        let prev_phase = C0_PHASE.load(Ordering::Relaxed);
        FLASH_READ_COUNT.fetch_add(1, Ordering::Relaxed);
        FLASH_LAST_OFF.store(offset, Ordering::Relaxed);

        const CHUNK: usize = 4096;
        let need_park = CORE1_READY.load(Ordering::Acquire);
        let in_sram = ptr_in_internal_sram(buf.as_ptr());
        // SAFETY: Core 0 is the sole caller of `Partition::read`.
        let verify = unsafe { &mut *core::ptr::addr_of_mut!(SPARSE_VERIFY_BUF) };
        let mut sram_a = [0u8; CHUNK];
        let mut all_ok = true;
        let mut pos = 0usize;
        while pos < buf.len() {
            let chunk_len = (buf.len() - pos).min(CHUNK);
            let cur_off = offset + (pos as u32);
            let mut chunk_ok = false;
            for _ in 0..4 {
                if need_park {
                    C0_PHASE.store(2, Ordering::Relaxed);
                    while FLASH_PAUSED.load(Ordering::Acquire) {}
                    FLASH_PAUSE_REQ.store(true, Ordering::Release);
                    C0_PHASE.store(3, Ordering::Relaxed);
                    while !FLASH_PAUSED.load(Ordering::Acquire) {}
                    core0_mspi_settle();
                }
                C0_PHASE.store(4, Ordering::Relaxed);
                let ok2 = if in_sram {
                    let dst = &mut buf[pos..pos + chunk_len];
                    let ok1 = self.flash.read(self.base + cur_off, dst).is_ok();
                    ok1 && self.flash.read(self.base + cur_off, &mut verify[..chunk_len]).is_ok()
                } else {
                    let ok1 = self.flash.read(self.base + cur_off, &mut sram_a[..chunk_len]).is_ok();
                    ok1 && self.flash.read(self.base + cur_off, &mut verify[..chunk_len]).is_ok()
                };
                if need_park {
                    FLASH_PAUSE_REQ.store(false, Ordering::Release);
                }
                let matched = if in_sram {
                    ok2 && buf[pos..pos + chunk_len] == verify[..chunk_len]
                } else {
                    ok2 && sram_a[..chunk_len] == verify[..chunk_len]
                };
                if matched {
                    if !in_sram {
                        buf[pos..pos + chunk_len].copy_from_slice(&sram_a[..chunk_len]);
                    }
                    chunk_ok = true;
                    break;
                }
                FLASH_READ_RETRIES.fetch_add(1, Ordering::Relaxed);
            }
            if !chunk_ok {
                all_ok = false;
                break;
            }
            pos += chunk_len;
        }
        C0_PHASE.store(prev_phase, Ordering::Relaxed);
        all_ok
    }
}

/// 8 KB read-ahead cache + 4 KB verify buffer in internal SRAM `.bss` for Flash-backed sparse `S98IMG01` reads.
const READ_CACHE_SIZE: usize = 8 * 1024;
static mut SPARSE_READ_CACHE: [u8; READ_CACHE_SIZE] = [0u8; READ_CACHE_SIZE];
static mut SPARSE_VERIFY_BUF: [u8; 4096] = [0u8; 4096];

struct ReadCache {
    base: u32,
    len: usize,
}

impl ReadCache {
    fn new() -> Self {
        Self { base: 0, len: 0 }
    }

    #[inline(always)]
    fn buf(&self) -> &[u8] {
        // SAFETY: Core 0 is the sole owner of Fs/FlashSparseReader and drops any old Machine
        // before opening a new one, so only one ReadCache instance accesses SPARSE_READ_CACHE.
        unsafe { &*core::ptr::addr_of!(SPARSE_READ_CACHE) }
    }

    #[inline(always)]
    fn buf_mut(&mut self) -> &mut [u8] {
        // SAFETY: Same single-owner Core 0 invariant as `buf()`.
        unsafe { &mut *core::ptr::addr_of_mut!(SPARSE_READ_CACHE) }
    }
}

/// Streaming Flash-backed reader for lossless sparse `S98IMG01` HDD images.
/// Keeps the entire multi-megabyte image in Flash (zero PSRAM copy) with an internal-SRAM
/// 16 KB read-ahead buffer so SPI1 Flash reads never share MSPI with PSRAM writebacks.
struct FlashSparseReader {
    part: Rc<RefCell<Partition>>,
    file: File,
    cache: RefCell<ReadCache>,
}

impl SparseReader for FlashSparseReader {
    fn read_at(&self, offset: u32, out: &mut [u8]) -> Result<(), u8> {
        if out.is_empty() {
            return Ok(());
        }
        if out.len() > READ_CACHE_SIZE {
            let mut part = self.part.borrow_mut();
            return if self.file.read_at(&mut *part, offset, out) {
                Ok(())
            } else {
                Err(0x60)
            };
        }
        let mut c = self.cache.borrow_mut();
        if offset >= c.base {
            let rel = (offset - c.base) as usize;
            if rel.saturating_add(out.len()) <= c.len {
                out.copy_from_slice(&c.buf()[rel..rel + out.len()]);
                return Ok(());
            }
        }
        if (offset as u64) + (out.len() as u64) > (self.file.size as u64) {
            return Err(0x60);
        }
        let start = offset & !0xFFF;
        let max_avail = (self.file.size - start) as usize;
        let want = max_avail.min(READ_CACHE_SIZE);
        let ok = {
            let mut part = self.part.borrow_mut();
            self.file.read_at(&mut *part, start, &mut c.buf_mut()[..want])
        };
        if !ok {
            c.len = 0;
            return Err(0x60);
        }
        c.base = start;
        c.len = want;
        let rel = (offset - start) as usize;
        if rel + out.len() <= c.len {
            out.copy_from_slice(&c.buf()[rel..rel + out.len()]);
            Ok(())
        } else {
            Err(0x60)
        }
    }
}

pub struct Fs {
    pub part: Rc<RefCell<Partition>>,
    pub vol: Volume,
}

impl Fs {
    pub fn open_and_mount(flash: FlashStorage<'static>) -> Result<Self, String> {
        // Core 0 is the only core accessing flash (Core 1 stays in USB/LCD loop, never writes flash).
        let mut flash = unsafe { flash.multicore_ignore() };
        let mut buf = [0u8; partitions::PARTITION_TABLE_MAX_LEN];
        let table = partitions::read_partition_table(&mut flash, &mut buf)
            .map_err(|e| format!("partition table: {:?}", e))?;
        let mut found = None;
        for p in table.iter() {
            if p.label_as_str() == PARTITION_LABEL {
                found = Some((p.offset(), p.len()));
            }
        }
        let (base, len) = found.ok_or_else(|| format!("no \"{}\" partition", PARTITION_LABEL))?;
        let mut part = Partition { flash, base, len };
        let vol = Volume::mount(&mut part).map_err(|e| format!("FAT16 mount: {:?}", e))?;
        Ok(Self {
            part: Rc::new(RefCell::new(part)),
            vol,
        })
    }

    pub fn list(&mut self) -> Vec<DirEntry> {
        let mut part = self.part.borrow_mut();
        self.vol.list(&mut *part).unwrap_or_default()
    }

    pub fn read_file(&mut self, name: &str) -> Option<Vec<u8>> {
        let mut part = self.part.borrow_mut();
        let entry = self.vol.find(&mut *part, name).ok()??;
        let file = File::open(&self.vol, &mut *part, &entry).ok()?;
        file.read_all(&mut *part)
    }

    /// Open a lossless sparse `S98IMG01` HDD image directly from Flash (no full RAM copy).
    pub fn open_sparse_hdd(&mut self, name: &str) -> Option<IdeDisk> {
        let file = {
            let mut part = self.part.borrow_mut();
            let entry = self.vol.find(&mut *part, name).ok()??;
            File::open(&self.vol, &mut *part, &entry).ok()?
        };
        if (file.size as usize) < S98_HEADER_SIZE {
            return None;
        }
        let mut hdr = [0u8; S98_HEADER_SIZE];
        {
            let mut part = self.part.borrow_mut();
            if !file.read_at(&mut *part, 0, &mut hdr) {
                return None;
            }
        }
        let (geom, run_count, data_offset, stored_sectors) = parse_s98_header(&hdr).ok()?;
        let table_bytes = (run_count as usize).checked_mul(S98_RUN_ENTRY_SIZE)?;
        let expected_end = (data_offset as u64) + (stored_sectors as u64) * 512;
        if (file.size as u64) < expected_end {
            return None;
        }
        let mut table = vec![0u8; table_bytes];
        {
            let mut part = self.part.borrow_mut();
            if !file.read_at(&mut *part, S98_HEADER_SIZE as u32, &mut table) {
                return None;
            }
        }
        let mut runs = Vec::with_capacity(run_count as usize);
        for chunk in table.chunks_exact(S98_RUN_ENTRY_SIZE) {
            runs.push(parse_s98_run(chunk));
        }
        let reader = FlashSparseReader {
            part: Rc::clone(&self.part),
            file,
            cache: RefCell::new(ReadCache::new()),
        };
        IdeDisk::from_sparse_reader(geom, runs, Box::new(reader)).ok()
    }

    /// Auto-discover preferred sparse Linux image (`LINUX98.S98`), HDD (`DEEPER98.IMG`),
    /// and floppy image (`FD98.HDM`).
    pub fn find_boot_media(&mut self) -> (Option<DirEntry>, Option<DirEntry>, Option<DirEntry>) {
        let entries = self.list();
        let mut linux_s98: Option<DirEntry> = None;
        let mut hdd: Option<DirEntry> = None;
        let mut fdd: Option<DirEntry> = None;

        for e in entries {
            let is_floppy_size = e.size == 1_261_568 || e.size == 1_474_560 || e.size == 1_265_664 || e.size == 1_478_656;
            if e.name.eq_ignore_ascii_case("LINUX98.S98") {
                linux_s98 = Some(e);
            } else if e.name.ends_with(".S98") && linux_s98.is_none() {
                linux_s98 = Some(e);
            } else if e.name.eq_ignore_ascii_case("DEEPER98.IMG") {
                hdd = Some(e);
            } else if e.name.ends_with(".HDM") || e.name.ends_with(".FDI") || (e.name.ends_with(".IMG") && is_floppy_size) {
                if fdd.is_none() {
                    fdd = Some(e);
                }
            } else if (e.name.ends_with(".IMG") || e.name.ends_with(".HDI") || e.name.ends_with(".NHD")) && hdd.is_none() {
                hdd = Some(e);
            }
        }
        (linux_s98, hdd, fdd)
    }
}
