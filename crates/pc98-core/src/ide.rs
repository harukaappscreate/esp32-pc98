//! PC-9800/9821 IDE (ATA) HDD controller and disk image loader.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Supports raw `.img`, Anex86 `.hdi`, T98-Next `.nhd`, and lossless sparse `S98IMG01` images.
//! Ports: `0x640..=0x64E` (task file), `0x74C` (alt status / devctl),
//! `0x430`/`0x432` (PC-98 bank select), IRQ9 (Slave PIC IR1).

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::vec;
use alloc::vec::Vec;

const STS_BSY: u8 = 0x80;
const STS_DRDY: u8 = 0x40;
const STS_DSC: u8 = 0x10;
const STS_DRQ: u8 = 0x08;
const STS_ERR: u8 = 0x01;

const ERR_ABRT: u8 = 0x04;
const ERR_IDNF: u8 = 0x10;

const NHD_MAGIC: &[u8; 14] = b"T98HDDIMAGE.R0";
pub const S98_MAGIC: &[u8; 8] = b"S98IMG01";
pub const S98_HEADER_SIZE: usize = 32;
pub const S98_RUN_ENTRY_SIZE: usize = 12;

/// Contiguous run of non-zero 512-byte sectors inside an `S98IMG01` sparse image.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SparseRun {
    pub start_lba: u32,
    pub count: u32,
    pub payload_offset: u32,
}

/// Random-access read-only backing store for `S98IMG01` sparse HDD images.
/// On ESP32-S3, this streams directly from the internal Flash partition.
pub trait SparseReader {
    fn read_at(&self, offset: u32, out: &mut [u8]) -> Result<(), u8>;
}

struct VecReader(Vec<u8>);

impl SparseReader for VecReader {
    fn read_at(&self, offset: u32, out: &mut [u8]) -> Result<(), u8> {
        let start = offset as usize;
        let end = start.checked_add(out.len()).ok_or(0x60u8)?;
        if end > self.0.len() {
            return Err(0x60);
        }
        out.copy_from_slice(&self.0[start..end]);
        Ok(())
    }
}

/// Parse a 32-byte `S98IMG01` header.
/// Returns `(geometry, run_count, data_offset, stored_sectors)`.
pub fn parse_s98_header(hdr: &[u8]) -> Result<(HddGeometry, u32, u32, u32), &'static str> {
    if hdr.len() < S98_HEADER_SIZE || &hdr[..8] != S98_MAGIC {
        return Err("Invalid S98IMG01 magic");
    }
    let total_sectors = read_le_u32(hdr, 8);
    let cylinders = read_le_u16(hdr, 12);
    let heads = hdr[14];
    let spt = hdr[15];
    let sector_size = read_le_u16(hdr, 16);
    let run_count = read_le_u32(hdr, 20);
    let data_offset = read_le_u32(hdr, 24);
    let stored_sectors = read_le_u32(hdr, 28);
    if sector_size != 512 || heads == 0 || spt == 0 || total_sectors == 0 {
        return Err("Invalid S98IMG01 geometry");
    }
    let min_data_off = (S98_HEADER_SIZE as u64) + (run_count as u64) * (S98_RUN_ENTRY_SIZE as u64);
    if (data_offset as u64) < min_data_off {
        return Err("Invalid S98IMG01 data offset");
    }
    let cyls = if cylinders == 0 {
        (total_sectors / (heads as u32 * spt as u32)).max(1).min(65535) as u16
    } else {
        cylinders
    };
    Ok((
        HddGeometry {
            cylinders: cyls,
            heads,
            sectors_per_track: spt,
            sector_size,
            total_sectors,
        },
        run_count,
        data_offset,
        stored_sectors,
    ))
}

/// Parse a 12-byte `S98IMG01` run entry.
#[inline(always)]
pub fn parse_s98_run(entry: &[u8]) -> SparseRun {
    SparseRun {
        start_lba: read_le_u32(entry, 0),
        count: read_le_u32(entry, 4),
        payload_offset: read_le_u32(entry, 8),
    }
}

#[inline(always)]
fn read_le_u16(b: &[u8], off: usize) -> u16 {
    (b[off] as u16) | ((b[off + 1] as u16) << 8)
}

#[inline(always)]
fn read_le_u32(b: &[u8], off: usize) -> u32 {
    (b[off] as u32)
        | ((b[off + 1] as u32) << 8)
        | ((b[off + 2] as u32) << 16)
        | ((b[off + 3] as u32) << 24)
}

#[inline(always)]
fn write_ata_string(words: &mut [u16; 256], start_word: usize, word_count: usize, s: &str) {
    let bytes = s.as_bytes();
    for i in 0..word_count {
        let hi = bytes.get(i * 2).copied().unwrap_or(b' ');
        let lo = bytes.get(i * 2 + 1).copied().unwrap_or(b' ');
        words[start_word + i] = ((hi as u16) << 8) | (lo as u16);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HddGeometry {
    pub cylinders: u16,
    pub heads: u8,
    pub sectors_per_track: u8,
    pub sector_size: u16,
    pub total_sectors: u32,
}

enum DiskBackend {
    Memory {
        data_offset: usize,
        data: Vec<u8>,
    },
    Sparse {
        reader: Box<dyn SparseReader>,
        runs: Vec<SparseRun>,
        overlay: BTreeMap<u32, Box<[u8; 512]>>,
    },
}

pub struct IdeDisk {
    pub geom: HddGeometry,
    backend: DiskBackend,
}

impl IdeDisk {
    /// Construct a sparse `S98IMG01` disk backed by an arbitrary random-access reader.
    pub fn from_sparse_reader(
        geom: HddGeometry,
        runs: Vec<SparseRun>,
        reader: Box<dyn SparseReader>,
    ) -> Result<Self, &'static str> {
        if geom.sector_size != 512 || geom.heads == 0 || geom.sectors_per_track == 0 || geom.total_sectors == 0 {
            return Err("Invalid sparse HDD geometry");
        }
        let mut prev_end = 0u32;
        for (i, r) in runs.iter().enumerate() {
            if r.count == 0 {
                return Err("Empty run in sparse HDD");
            }
            let end = r.start_lba.checked_add(r.count).ok_or("Run overflow in sparse HDD")?;
            if end > geom.total_sectors {
                return Err("Run past end of sparse HDD");
            }
            if i > 0 && r.start_lba < prev_end {
                return Err("Unsorted or overlapping runs in sparse HDD");
            }
            prev_end = end;
        }
        Ok(Self {
            geom,
            backend: DiskBackend::Sparse {
                reader,
                runs,
                overlay: BTreeMap::new(),
            },
        })
    }

    /// Parse a lossless sparse `S98IMG01`, raw `.img`, Anex86 `.hdi`, or T98-Next `.nhd` HDD image.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, &'static str> {
        if bytes.len() >= S98_HEADER_SIZE && &bytes[..8] == S98_MAGIC {
            let (geom, run_count, data_offset, stored_sectors) = parse_s98_header(&bytes)?;
            let table_end = S98_HEADER_SIZE + (run_count as usize) * S98_RUN_ENTRY_SIZE;
            if bytes.len() < table_end {
                return Err("Truncated S98IMG01 run table");
            }
            let expected_end = (data_offset as u64) + (stored_sectors as u64) * 512;
            if (bytes.len() as u64) < expected_end {
                return Err("Truncated S98IMG01 payload");
            }
            let mut runs = Vec::with_capacity(run_count as usize);
            for i in 0..run_count as usize {
                let off = S98_HEADER_SIZE + i * S98_RUN_ENTRY_SIZE;
                runs.push(parse_s98_run(&bytes[off..off + S98_RUN_ENTRY_SIZE]));
            }
            return Self::from_sparse_reader(geom, runs, Box::new(VecReader(bytes)));
        }

        if bytes.len() >= 512 && &bytes[..NHD_MAGIC.len()] == NHD_MAGIC {
            // T98-Next .nhd
            let hdr_size = read_le_u32(&bytes, 0x110) as usize;
            let cyls = read_le_u32(&bytes, 0x114) as u16;
            let heads = read_le_u16(&bytes, 0x118) as u8;
            let spt = read_le_u16(&bytes, 0x11A) as u8;
            let sec_size = read_le_u16(&bytes, 0x11C);
            if hdr_size > bytes.len() || sec_size != 512 || heads == 0 || spt == 0 {
                return Err("Invalid .nhd header");
            }
            let payload = bytes.len() - hdr_size;
            let total = (payload / sec_size as usize) as u32;
            let geom = HddGeometry {
                cylinders: if cyls == 0 {
                    (total / (heads as u32 * spt as u32)).max(1) as u16
                } else {
                    cyls
                },
                heads,
                sectors_per_track: spt,
                sector_size: sec_size,
                total_sectors: total,
            };
            return Ok(Self { geom, backend: DiskBackend::Memory { data_offset: hdr_size, data: bytes } });
        }

        if bytes.len() >= 4096 {
            // Heuristic check for Anex86 .hdi header (4096 bytes typically)
            let hdr_size = read_le_u32(&bytes, 0x08) as usize;
            let data_size = read_le_u32(&bytes, 0x0C) as usize;
            let sec_size = read_le_u32(&bytes, 0x10);
            let spt = read_le_u32(&bytes, 0x14);
            let heads = read_le_u32(&bytes, 0x18);
            let cyls = read_le_u32(&bytes, 0x1C);
            let looks_hdi = hdr_size >= 32
                && hdr_size <= 4096
                && sec_size == 512
                && (1..=63).contains(&spt)
                && (1..=255).contains(&heads)
                && cyls > 0
                && cyls <= 65535
                && hdr_size.checked_add(data_size) == Some(bytes.len());
            if looks_hdi {
                let total = (data_size / 512) as u32;
                let geom = HddGeometry {
                    cylinders: cyls as u16,
                    heads: heads as u8,
                    sectors_per_track: spt as u8,
                    sector_size: 512,
                    total_sectors: total,
                };
                return Ok(Self { geom, backend: DiskBackend::Memory { data_offset: hdr_size, data: bytes } });
            }
        }

        // Raw .img (must be non-empty multiple of 512 bytes)
        if bytes.is_empty() || (bytes.len() % 512) != 0 {
            return Err("Unsupported HDD image (expected .s98, .img, .hdi, or .nhd)");
        }
        let total = (bytes.len() / 512) as u32;
        let is_pc98_ipl = bytes.len() >= 512 && &bytes[4..8] == b"IPL1";
        let (heads, spt) = if is_pc98_ipl && total >= 8 * 17 && (total % (8 * 17)) == 0 {
            // Standard PC-98 SASI/IDE geometry (matches awemorris/linux-pc98 H=8/S=17)
            (8u8, 17u8)
        } else if total >= 16 * 63 {
            (16u8, 63u8)
        } else if total >= 4 * 17 {
            (4u8, 17u8)
        } else {
            (1u8, total.clamp(1, 63) as u8)
        };
        let cyls = (total / (heads as u32 * spt as u32)).max(1).min(65535) as u16;
        let geom = HddGeometry {
            cylinders: cyls,
            heads,
            sectors_per_track: spt,
            sector_size: 512,
            total_sectors: total,
        };
        Ok(Self { geom, backend: DiskBackend::Memory { data_offset: 0, data: bytes } })
    }

    /// Parse a raw 512-byte-sector HDD image with explicit `heads` and `sectors_per_track`.
    pub fn from_raw_chs(bytes: Vec<u8>, heads: u8, spt: u8) -> Result<Self, &'static str> {
        if bytes.is_empty() || (bytes.len() % 512) != 0 || heads == 0 || spt == 0 {
            return Err("Invalid raw HDD image or CHS geometry");
        }
        let total = (bytes.len() / 512) as u32;
        let cyls = (total / (heads as u32 * spt as u32)).max(1).min(65535) as u16;
        let geom = HddGeometry {
            cylinders: cyls,
            heads,
            sectors_per_track: spt,
            sector_size: 512,
            total_sectors: total,
        };
        Ok(Self { geom, backend: DiskBackend::Memory { data_offset: 0, data: bytes } })
    }

    /// Create a blank raw HDD image with the given geometry.
    pub fn new_blank(cylinders: u16, heads: u8, spt: u8) -> Self {
        let total = cylinders as u32 * heads as u32 * spt as u32;
        let geom = HddGeometry {
            cylinders,
            heads,
            sectors_per_track: spt,
            sector_size: 512,
            total_sectors: total,
        };
        Self {
            geom,
            backend: DiskBackend::Memory {
                data_offset: 0,
                data: vec![0u8; total as usize * 512],
            },
        }
    }

    #[inline(always)]
    pub fn chs_to_lba(&self, c: u16, h: u8, s: u8) -> Option<u32> {
        if s == 0 {
            return None;
        }
        let h_cnt = self.geom.heads as u32;
        let s_cnt = self.geom.sectors_per_track as u32;
        let lba = (c as u32 * h_cnt + h as u32) * s_cnt + (s as u32 - 1);
        if lba < self.geom.total_sectors { Some(lba) } else { None }
    }

    pub fn read_lba(&self, lba: u32, out: &mut [u8]) -> Result<(), u8> {
        let ss = self.geom.sector_size as usize;
        if out.len() % ss != 0 {
            return Err(0x20);
        }
        let count = out.len() / ss;
        let end_lba = lba.checked_add(count as u32).ok_or(0x60u8)?;
        if end_lba > self.geom.total_sectors {
            return Err(0x60);
        }
        match &self.backend {
            DiskBackend::Memory { data_offset, data } => {
                let start = *data_offset + (lba as usize) * ss;
                let end = start + out.len();
                out.copy_from_slice(&data[start..end]);
            }
            DiskBackend::Sparse { reader, runs, overlay } => {
                for i in 0..count {
                    let cur = lba + i as u32;
                    let dst = &mut out[i * 512..(i + 1) * 512];
                    if let Some(sec) = overlay.get(&cur) {
                        dst.copy_from_slice(&sec[..]);
                        continue;
                    }
                    let idx = runs.partition_point(|r| r.start_lba <= cur);
                    if idx > 0 {
                        let r = &runs[idx - 1];
                        if cur < r.start_lba + r.count {
                            let off = r
                                .payload_offset
                                .checked_add((cur - r.start_lba) * 512)
                                .ok_or(0x60u8)?;
                            reader.read_at(off, dst)?;
                            continue;
                        }
                    }
                    dst.fill(0);
                }
            }
        }
        Ok(())
    }

    pub fn write_lba(&mut self, lba: u32, src: &[u8]) -> Result<(), u8> {
        let ss = self.geom.sector_size as usize;
        if src.len() % ss != 0 {
            return Err(0x20);
        }
        let count = src.len() / ss;
        let end_lba = lba.checked_add(count as u32).ok_or(0x60u8)?;
        if end_lba > self.geom.total_sectors {
            return Err(0x60);
        }
        match &mut self.backend {
            DiskBackend::Memory { data_offset, data } => {
                let start = *data_offset + (lba as usize) * ss;
                let end = start + src.len();
                data[start..end].copy_from_slice(src);
            }
            DiskBackend::Sparse { overlay, .. } => {
                for i in 0..count {
                    let cur = lba + i as u32;
                    let mut sec = Box::new([0u8; 512]);
                    sec.copy_from_slice(&src[i * 512..(i + 1) * 512]);
                    overlay.insert(cur, sec);
                }
            }
        }
        Ok(())
    }

    pub fn read_chs(&self, c: u16, h: u8, s: u8, out: &mut [u8]) -> Result<(), u8> {
        let lba = self.chs_to_lba(c, h, s).ok_or(0x60u8)?;
        self.read_lba(lba, out)
    }

    pub fn write_chs(&mut self, c: u16, h: u8, s: u8, src: &[u8]) -> Result<(), u8> {
        let lba = self.chs_to_lba(c, h, s).ok_or(0x60u8)?;
        self.write_lba(lba, src)
    }

    /// Build a 256-word ATA `IDENTIFY DEVICE` response.
    fn identify_words(&self, buf: &mut [u8; 512]) {
        let mut w = [0u16; 256];
        w[0] = 0x0040; // Fixed disk
        w[1] = self.geom.cylinders;
        w[3] = self.geom.heads as u16;
        w[6] = self.geom.sectors_per_track as u16;
        write_ata_string(&mut w, 10, 10, "ESP32PC9800001");
        write_ata_string(&mut w, 23, 4, "0.5.0");
        write_ata_string(&mut w, 27, 20, "ESP32-PC98 VIRTUAL IDE");
        w[47] = 0x8001; // Max sectors per multiple = 1
        w[49] = 0x0200; // LBA supported
        w[53] = 0x0001; // Words 54-58 valid
        w[54] = self.geom.cylinders;
        w[55] = self.geom.heads as u16;
        w[56] = self.geom.sectors_per_track as u16;
        let cap = self.geom.total_sectors;
        w[57] = cap as u16;
        w[58] = (cap >> 16) as u16;
        w[60] = cap as u16;
        w[61] = (cap >> 16) as u16;
        for i in 0..256 {
            buf[i * 2] = w[i] as u8;
            buf[i * 2 + 1] = (w[i] >> 8) as u8;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PioDir {
    None,
    Read,
    Write,
}

pub struct IdeController {
    disks: [Option<IdeDisk>; 2],
    // Task file registers
    error: u8,
    features: u8,
    sector_count: u8,
    lba0: u8, // sector number
    lba1: u8, // cyl low
    lba2: u8, // cyl high
    dev_head: u8,
    status: u8,
    dev_ctrl: u8,
    // PC-98 IDE bank select (0x430 / 0x432)
    bank: u8,
    // PIO transfer state
    pio_dir: PioDir,
    pio_buf: [u8; 512],
    pio_pos: usize,
    cur_lba: u32,
    sectors_left: u32,
    multiple_sectors: u8,
    pub irq_pending: bool,
}

impl IdeController {
    pub fn new() -> Self {
        Self {
            disks: [None, None],
            error: 0,
            features: 0,
            sector_count: 1,
            lba0: 1,
            lba1: 0,
            lba2: 0,
            dev_head: 0xA0,
            status: STS_DRDY | STS_DSC,
            dev_ctrl: 0,
            bank: 0,
            pio_dir: PioDir::None,
            pio_buf: [0u8; 512],
            pio_pos: 0,
            cur_lba: 0,
            sectors_left: 0,
            multiple_sectors: 0,
            irq_pending: false,
        }
    }

    pub fn insert(&mut self, unit: usize, disk: IdeDisk) {
        if unit < 2 {
            self.disks[unit] = Some(disk);
        }
    }

    pub fn disk(&self, unit: usize) -> Option<&IdeDisk> {
        self.disks.get(unit).and_then(|d| d.as_ref())
    }

    pub fn disk_mut(&mut self, unit: usize) -> Option<&mut IdeDisk> {
        self.disks.get_mut(unit).and_then(|d| d.as_mut())
    }

    /// BDA `0000:055C` HDD equipment mask (bit 8 = HDD0, bit 9 = HDD1).
    pub fn disk_equip_mask(&self) -> u16 {
        let mut mask = 0u16;
        if self.disks[0].is_some() {
            mask |= 0x0100;
        }
        if self.disks[1].is_some() {
            mask |= 0x0200;
        }
        mask
    }

    #[inline(always)]
    fn selected_unit(&self) -> usize {
        ((self.dev_head >> 4) & 1) as usize
    }

    #[inline(always)]
    fn raise_irq(&mut self) {
        if (self.dev_ctrl & 0x02) == 0 {
            self.irq_pending = true;
        }
    }

    #[inline(always)]
    fn fail_cmd(&mut self, err: u8) {
        self.error = err;
        self.status = STS_DRDY | STS_DSC | STS_ERR;
        self.pio_dir = PioDir::None;
        self.pio_pos = 0;
        self.sectors_left = 0;
        self.raise_irq();
    }

    fn current_lba(&self, unit: usize) -> Option<u32> {
        let disk = self.disks[unit].as_ref()?;
        if (self.dev_head & 0x40) != 0 {
            let lba = (self.lba0 as u32)
                | ((self.lba1 as u32) << 8)
                | ((self.lba2 as u32) << 16)
                | (((self.dev_head & 0x0F) as u32) << 24);
            if lba < disk.geom.total_sectors { Some(lba) } else { None }
        } else {
            let c = (self.lba1 as u16) | ((self.lba2 as u16) << 8);
            let h = self.dev_head & 0x0F;
            let s = self.lba0;
            disk.chs_to_lba(c, h, s)
        }
    }

    fn write_lba_regs(&mut self, lba: u32) {
        let unit = self.selected_unit();
        if (self.dev_head & 0x40) != 0 {
            self.lba0 = lba as u8;
            self.lba1 = (lba >> 8) as u8;
            self.lba2 = (lba >> 16) as u8;
            self.dev_head = (self.dev_head & 0xF0) | (((lba >> 24) as u8) & 0x0F);
        } else if let Some(disk) = self.disks[unit].as_ref() {
            let spt = disk.geom.sectors_per_track as u32;
            let heads = disk.geom.heads as u32;
            let s = (lba % spt) + 1;
            let tmp = lba / spt;
            let h = tmp % heads;
            let c = tmp / heads;
            self.lba0 = s as u8;
            self.lba1 = c as u8;
            self.lba2 = (c >> 8) as u8;
            self.dev_head = (self.dev_head & 0xF0) | (h as u8 & 0x0F);
        }
    }

    pub fn read_port_u8(&mut self, port: u16) -> u8 {
        if self.bank != 0 && !matches!(port, 0x430 | 0x432) {
            return 0xFF;
        }
        match port {
            0x430 => {
                // Bit 6 signals IDE hardware presence when at least one disk is attached.
                let present = if self.disks[0].is_some() || self.disks[1].is_some() { 0x40 } else { 0x00 };
                present | (self.bank & 1)
            }
            0x432 => self.bank & 1,
            0x640 => {
                if self.pio_dir == PioDir::Read && self.pio_pos < 512 {
                    let b = self.pio_buf[self.pio_pos];
                    self.pio_pos += 1;
                    if self.pio_pos >= 512 {
                        self.finish_read_sector();
                    }
                    b
                } else {
                    0x00
                }
            }
            0x642 => self.error,
            0x644 => self.sector_count,
            0x646 => self.lba0,
            0x648 => self.lba1,
            0x64A => self.lba2,
            0x64C => self.dev_head,
            0x64E => {
                self.irq_pending = false;
                if self.disks[self.selected_unit()].is_none() {
                    0x00
                } else {
                    self.status
                }
            }
            0x74C => {
                if self.disks[self.selected_unit()].is_none() {
                    0x00
                } else {
                    self.status
                }
            }
            _ => 0xFF,
        }
    }

    pub fn read_data_u16(&mut self) -> u16 {
        if self.bank != 0 || self.pio_dir != PioDir::Read || self.pio_pos + 1 >= 512 {
            return 0x0000;
        }
        let lo = self.pio_buf[self.pio_pos] as u16;
        let hi = self.pio_buf[self.pio_pos + 1] as u16;
        self.pio_pos += 2;
        if self.pio_pos >= 512 {
            self.finish_read_sector();
        }
        lo | (hi << 8)
    }

    pub fn write_data_u16(&mut self, val: u16) {
        if self.bank != 0 || self.pio_dir != PioDir::Write || self.pio_pos + 1 >= 512 {
            return;
        }
        self.pio_buf[self.pio_pos] = val as u8;
        self.pio_buf[self.pio_pos + 1] = (val >> 8) as u8;
        self.pio_pos += 2;
        if self.pio_pos >= 512 {
            self.finish_write_sector();
        }
    }

    pub fn write_port_u8(&mut self, port: u16, val: u8) {
        match port {
            0x430 => {
                self.bank = val & 1;
                return;
            }
            0x432 => {
                self.bank = val & 1;
                return;
            }
            _ => {}
        }
        if self.bank != 0 {
            return;
        }
        match port {
            0x640 => {
                if self.pio_dir == PioDir::Write && self.pio_pos < 512 {
                    self.pio_buf[self.pio_pos] = val;
                    self.pio_pos += 1;
                    if self.pio_pos >= 512 {
                        self.finish_write_sector();
                    }
                }
            }
            0x642 => self.features = val,
            0x644 => self.sector_count = val,
            0x646 => self.lba0 = val,
            0x648 => self.lba1 = val,
            0x64A => self.lba2 = val,
            0x64C => self.dev_head = val,
            0x64E => self.exec_command(val),
            0x74C => {
                let was_reset = (self.dev_ctrl & 0x04) != 0;
                self.dev_ctrl = val;
                if (val & 0x04) != 0 {
                    // Assert software reset
                    self.status = STS_BSY;
                    self.pio_dir = PioDir::None;
                    self.irq_pending = false;
                } else if was_reset {
                    // Release software reset -> ATA signature
                    self.error = 0x01;
                    self.sector_count = 0x01;
                    self.lba0 = 0x01;
                    self.lba1 = 0x00;
                    self.lba2 = 0x00;
                    self.dev_head = 0xA0;
                    self.status = STS_DRDY | STS_DSC;
                    self.irq_pending = false;
                }
            }
            _ => {}
        }
    }

    fn finish_read_sector(&mut self) {
        self.pio_pos = 0;
        if self.sectors_left > 1 {
            self.sectors_left -= 1;
            self.cur_lba = self.cur_lba.wrapping_add(1);
            self.write_lba_regs(self.cur_lba);
            let unit = self.selected_unit();
            let mut sector = [0u8; 512];
            let res = self.disks[unit].as_ref().ok_or(0x60u8).and_then(|d| d.read_lba(self.cur_lba, &mut sector));
            match res {
                Ok(()) => {
                    self.pio_buf = sector;
                    self.status = STS_DRDY | STS_DSC | STS_DRQ;
                    self.raise_irq();
                }
                Err(_) => self.fail_cmd(ERR_IDNF),
            }
        } else {
            self.sectors_left = 0;
            self.pio_dir = PioDir::None;
            self.status = STS_DRDY | STS_DSC;
        }
    }

    fn finish_write_sector(&mut self) {
        self.pio_pos = 0;
        let unit = self.selected_unit();
        let sector = self.pio_buf;
        let res = self.disks[unit].as_mut().ok_or(0x60u8).and_then(|d| d.write_lba(self.cur_lba, &sector));
        if res.is_err() {
            self.fail_cmd(ERR_IDNF);
            return;
        }
        if self.sectors_left > 1 {
            self.sectors_left -= 1;
            self.cur_lba = self.cur_lba.wrapping_add(1);
            self.write_lba_regs(self.cur_lba);
            self.status = STS_DRDY | STS_DSC | STS_DRQ;
            self.raise_irq();
        } else {
            self.sectors_left = 0;
            self.pio_dir = PioDir::None;
            self.status = STS_DRDY | STS_DSC;
            self.raise_irq();
        }
    }

    fn exec_command(&mut self, cmd: u8) {
        let unit = self.selected_unit();
        self.irq_pending = false;
        self.error = 0;
        if self.disks[unit].is_none() {
            self.fail_cmd(ERR_ABRT);
            return;
        }
        let count = if self.sector_count == 0 { 256u32 } else { self.sector_count as u32 };
        match cmd {
            // RECALIBRATE
            0x10 => {
                self.lba0 = 1;
                self.lba1 = 0;
                self.lba2 = 0;
                self.status = STS_DRDY | STS_DSC;
                self.pio_dir = PioDir::None;
                self.raise_irq();
            }
            // READ SECTORS (with / without retry)
            0x20 | 0x21 => {
                let Some(lba) = self.current_lba(unit) else {
                    self.fail_cmd(ERR_IDNF);
                    return;
                };
                let mut sector = [0u8; 512];
                if self.disks[unit].as_ref().unwrap().read_lba(lba, &mut sector).is_err() {
                    self.fail_cmd(ERR_IDNF);
                    return;
                }
                self.pio_buf = sector;
                self.pio_pos = 0;
                self.pio_dir = PioDir::Read;
                self.cur_lba = lba;
                self.sectors_left = count;
                self.status = STS_DRDY | STS_DSC | STS_DRQ;
                self.raise_irq();
            }
            // WRITE SECTORS (with / without retry)
            0x30 | 0x31 => {
                let Some(lba) = self.current_lba(unit) else {
                    self.fail_cmd(ERR_IDNF);
                    return;
                };
                self.pio_pos = 0;
                self.pio_dir = PioDir::Write;
                self.cur_lba = lba;
                self.sectors_left = count;
                self.status = STS_DRDY | STS_DSC | STS_DRQ;
            }
            // INITIALIZE DEVICE PARAMETERS
            0x91 => {
                let _ = self.features;
                self.status = STS_DRDY | STS_DSC;
                self.pio_dir = PioDir::None;
                self.raise_irq();
            }
            // SET MULTIPLE MODE
            0xC6 => {
                self.multiple_sectors = self.sector_count;
                self.status = STS_DRDY | STS_DSC;
                self.pio_dir = PioDir::None;
                self.raise_irq();
            }
            // FLUSH CACHE
            0xE7 => {
                self.status = STS_DRDY | STS_DSC;
                self.pio_dir = PioDir::None;
                self.raise_irq();
            }
            // IDENTIFY DEVICE
            0xEC => {
                let mut buf = [0u8; 512];
                self.disks[unit].as_ref().unwrap().identify_words(&mut buf);
                self.pio_buf = buf;
                self.pio_pos = 0;
                self.pio_dir = PioDir::Read;
                self.sectors_left = 1;
                self.status = STS_DRDY | STS_DSC | STS_DRQ;
                self.raise_irq();
            }
            _ => {
                self.fail_cmd(ERR_ABRT);
            }
        }
    }
}

impl Default for IdeController {
    fn default() -> Self {
        Self::new()
    }
}
