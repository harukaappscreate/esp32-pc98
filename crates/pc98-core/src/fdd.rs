//! PC-9800 Floppy Disk image loader & CHS controller (`.hdm`/`.img` and `.fdi`).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use alloc::vec::Vec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FloppyGeometry {
    pub cylinders: u16,
    pub heads: u8,
    pub sectors_per_track: u8,
    pub sector_size: u16,
    pub n_code: u8,       // 0=128, 1=256, 2=512, 3=1024
    pub default_daua: u8, // 0x90 (2HD 1MB/1.25MB), 0x30 (1.44MB), 0x70 (2DD)
    pub is_2dd: bool,
    pub is_144: bool,
}

#[derive(Debug, Clone)]
pub struct FloppyDisk {
    pub geom: FloppyGeometry,
    data_offset: usize,
    pub raw: Vec<u8>,
}

fn le_u32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn sector_size_to_n(sec_size: u16) -> Option<u8> {
    match sec_size {
        128 => Some(0),
        256 => Some(1),
        512 => Some(2),
        1024 => Some(3),
        _ => None,
    }
}

impl FloppyDisk {
    /// Load a floppy image from raw bytes, auto-detecting `.fdi` header vs raw `.hdm`/`.img`.
    pub fn from_bytes(raw: Vec<u8>) -> Result<Self, &'static str> {
        // Check Anex86 `.fdi` header (4096 bytes) if size matches `header_size + data_size`.
        if raw.len() > 4096 {
            let hdr_size = le_u32(&raw, 0x08) as usize;
            let data_size = le_u32(&raw, 0x0C) as usize;
            let sec_size = le_u32(&raw, 0x10) as u16;
            let sectors = le_u32(&raw, 0x14) as u8;
            let heads = le_u32(&raw, 0x18) as u8;
            let cylinders = le_u32(&raw, 0x1C) as u16;
            if hdr_size >= 32
                && hdr_size <= 0x4000
                && data_size > 0
                && hdr_size.saturating_add(data_size) == raw.len()
                && heads > 0
                && heads <= 2
                && sectors > 0
                && cylinders > 0
            {
                if let Some(n_code) = sector_size_to_n(sec_size) {
                    let is_144 = data_size == 1_474_560 || sectors == 18;
                    let is_2dd = data_size <= 737_280;
                    let default_daua = if is_144 {
                        0x30
                    } else if is_2dd {
                        0x70
                    } else {
                        0x90
                    };
                    return Ok(Self {
                        geom: FloppyGeometry {
                            cylinders,
                            heads,
                            sectors_per_track: sectors,
                            sector_size: sec_size,
                            n_code,
                            default_daua,
                            is_2dd,
                            is_144,
                        },
                        data_offset: hdr_size,
                        raw,
                    });
                }
            }
        }

        // Standard raw PC-98 / IBM floppy sizes.
        let geom = match raw.len() {
            1_261_568 => FloppyGeometry {
                cylinders: 77,
                heads: 2,
                sectors_per_track: 8,
                sector_size: 1024,
                n_code: 3,
                default_daua: 0x90,
                is_2dd: false,
                is_144: false,
            },
            1_474_560 => FloppyGeometry {
                cylinders: 80,
                heads: 2,
                sectors_per_track: 18,
                sector_size: 512,
                n_code: 2,
                default_daua: 0x30,
                is_2dd: false,
                is_144: true,
            },
            1_228_800 => FloppyGeometry {
                cylinders: 80,
                heads: 2,
                sectors_per_track: 15,
                sector_size: 512,
                n_code: 2,
                default_daua: 0x90,
                is_2dd: false,
                is_144: false,
            },
            737_280 => FloppyGeometry {
                cylinders: 80,
                heads: 2,
                sectors_per_track: 9,
                sector_size: 512,
                n_code: 2,
                default_daua: 0x70,
                is_2dd: true,
                is_144: false,
            },
            655_360 => FloppyGeometry {
                cylinders: 80,
                heads: 2,
                sectors_per_track: 8,
                sector_size: 512,
                n_code: 2,
                default_daua: 0x70,
                is_2dd: true,
                is_144: false,
            },
            _ => return Err("unsupported floppy image size"),
        };

        Ok(Self {
            geom,
            data_offset: 0,
            raw,
        })
    }

    pub fn lba_offset(&self, c: u16, h: u8, r: u8) -> Option<usize> {
        if c >= self.geom.cylinders
            || h >= self.geom.heads
            || r == 0
            || r > self.geom.sectors_per_track
        {
            return None;
        }
        let lba = ((c as usize) * (self.geom.heads as usize) + (h as usize))
            * (self.geom.sectors_per_track as usize)
            + ((r - 1) as usize);
        let off = self.data_offset + lba * (self.geom.sector_size as usize);
        if off + (self.geom.sector_size as usize) <= self.raw.len() {
            Some(off)
        } else {
            None
        }
    }

    pub fn read_chs(&self, mut c: u16, mut h: u8, mut r: u8, out: &mut [u8]) -> Result<(), u8> {
        let sec_size = self.geom.sector_size as usize;
        let mut pos = 0usize;
        while pos < out.len() {
            let off = self.lba_offset(c, h, r).ok_or(0x40u8)?;
            let take = (out.len() - pos).min(sec_size);
            out[pos..pos + take].copy_from_slice(&self.raw[off..off + take]);
            pos += take;
            // Advance CHS.
            r += 1;
            if r > self.geom.sectors_per_track {
                r = 1;
                h += 1;
                if h >= self.geom.heads {
                    h = 0;
                    c += 1;
                }
            }
        }
        Ok(())
    }

    pub fn write_chs(&mut self, mut c: u16, mut h: u8, mut r: u8, data: &[u8]) -> Result<(), u8> {
        let sec_size = self.geom.sector_size as usize;
        let mut pos = 0usize;
        while pos < data.len() {
            let off = self.lba_offset(c, h, r).ok_or(0x40u8)?;
            let take = (data.len() - pos).min(sec_size);
            self.raw[off..off + take].copy_from_slice(&data[pos..pos + take]);
            pos += take;
            r += 1;
            if r > self.geom.sectors_per_track {
                r = 1;
                h += 1;
                if h >= self.geom.heads {
                    h = 0;
                    c += 1;
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Default)]
pub struct FddController {
    pub drives: [Option<FloppyDisk>; 4],
}

impl FddController {
    pub fn new() -> Self {
        Self {
            drives: [None, None, None, None],
        }
    }

    pub fn insert(&mut self, unit: usize, disk: FloppyDisk) {
        if unit < 4 {
            self.drives[unit] = Some(disk);
        }
    }

    pub fn disk(&self, unit: usize) -> Option<&FloppyDisk> {
        self.drives.get(unit).and_then(|d| d.as_ref())
    }

    pub fn disk_mut(&mut self, unit: usize) -> Option<&mut FloppyDisk> {
        self.drives.get_mut(unit).and_then(|d| d.as_mut())
    }

    pub fn boot_daua(&self, unit: usize) -> Option<u8> {
        self.disk(unit).map(|d| d.geom.default_daua | (unit as u8))
    }

    /// PC-98 BDA `0000:055C` (`DISK_EQUIP`) bitmask.
    /// Bits 0..3 = 2HD/1MB/1.44MB FDDs, bits 4..7 = 2DD/640KB FDDs.
    pub fn disk_equip_mask(&self) -> u16 {
        let mut mask = 0u16;
        for (i, d) in self.drives.iter().enumerate() {
            if let Some(disk) = d {
                if disk.geom.is_2dd {
                    mask |= 1u16 << (4 + i);
                } else {
                    mask |= 1u16 << i;
                }
            }
        }
        mask
    }

    pub fn read_chs(&self, unit: usize, c: u16, h: u8, r: u8, out: &mut [u8]) -> Result<(), u8> {
        let disk = self.disk(unit).ok_or(0x60u8)?;
        disk.read_chs(c, h, r, out)
    }

    pub fn write_chs(&mut self, unit: usize, c: u16, h: u8, r: u8, data: &[u8]) -> Result<(), u8> {
        let disk = self.disk_mut(unit).ok_or(0x60u8)?;
        disk.write_chs(c, h, r, data)
    }
}
