//! Clean-room `#![no_std]` FAT16 root-directory reader for the `esp32-pc98` flash partition.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Supports both an MBR with a single FAT16 partition (types `0x01`, `0x04`, `0x06`, `0x0E`)
//! and a raw FAT16 BPB starting at offset 0. Files are resolved once into coalesced byte
//! extents so reading sectors or whole images needs no repeated FAT walks.

#![no_std]

extern crate alloc;

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

/// Byte-addressed read-only storage interface (flash partition or RAM image in tests).
pub trait Storage {
    fn read(&mut self, offset: u32, buf: &mut [u8]) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    Io,
    NoVolume,
    NotFat16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    /// Normalized uppercase 8.3 name (`"NAME.EXT"` or `"NAME"`).
    pub name: String,
    pub size: u32,
    pub first_cluster: u16,
}

/// Contiguous byte range inside the underlying storage partition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Extent {
    pub offset: u32,
    pub len: u32,
}

#[derive(Debug, Clone)]
pub struct Volume {
    fat_offset: u32,
    root_offset: u32,
    root_entries: u32,
    data_offset: u32,
    cluster_bytes: u32,
    clusters: u32,
}

#[inline]
fn le16(b: &[u8], off: usize) -> u32 {
    u16::from_le_bytes([b[off], b[off + 1]]) as u32
}

#[inline]
fn le32(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

fn format_short_name(raw: &[u8]) -> String {
    let name = trim_ascii_spaces(&raw[0..8]);
    let ext = trim_ascii_spaces(&raw[8..11]);
    let mut s = String::with_capacity(name.len() + if ext.is_empty() { 0 } else { 1 + ext.len() });
    for &b in name {
        s.push((b as char).to_ascii_uppercase());
    }
    if !ext.is_empty() {
        s.push('.');
        for &b in ext {
            s.push((b as char).to_ascii_uppercase());
        }
    }
    s
}

fn trim_ascii_spaces(mut b: &[u8]) -> &[u8] {
    while let Some(&last) = b.last() {
        if last == b' ' {
            b = &b[..b.len() - 1];
        } else {
            break;
        }
    }
    b
}

impl Volume {
    /// Mount a FAT16 volume from either an MBR partition table or a raw BPB at offset 0.
    pub fn mount(s: &mut dyn Storage) -> Result<Self, Error> {
        let mut sec = [0u8; 512];
        if !s.read(0, &mut sec) {
            return Err(Error::Io);
        }
        if sec[510] != 0x55 || sec[511] != 0xAA {
            return Err(Error::NoVolume);
        }

        let is_bpb = |b: &[u8]| (b[0] == 0xEB || b[0] == 0xE9) && le16(b, 11) == 512 && b[13] != 0 && b[16] != 0;
        let base = if is_bpb(&sec) {
            0u32
        } else {
            // Inspect up to 4 MBR partition entries for a FAT16/FAT12 partition.
            let mut found = None;
            for i in 0..4 {
                let p = &sec[446 + i * 16..462 + i * 16];
                if matches!(p[4], 0x01 | 0x04 | 0x06 | 0x0E) {
                    let lba = le32(p, 8);
                    if lba > 0 {
                        found = Some(lba.saturating_mul(512));
                        break;
                    }
                }
            }
            let part_base = found.ok_or(Error::NoVolume)?;
            if !s.read(part_base, &mut sec) {
                return Err(Error::Io);
            }
            if sec[510] != 0x55 || sec[511] != 0xAA {
                return Err(Error::NoVolume);
            }
            part_base
        };

        let bps = le16(&sec, 11);
        let spc = sec[13] as u32;
        let rsv = le16(&sec, 14);
        let nfats = sec[16] as u32;
        let root_entries = le16(&sec, 17);
        let total = match le16(&sec, 19) {
            0 => le32(&sec, 32),
            n => n,
        };
        let fat_sectors = le16(&sec, 22);
        if bps != 512 || spc == 0 || nfats == 0 || fat_sectors == 0 || root_entries == 0 {
            return Err(Error::NotFat16);
        }
        let root_sectors = (root_entries * 32).div_ceil(512);
        let data_sector = rsv + nfats * fat_sectors + root_sectors;
        if total <= data_sector {
            return Err(Error::NotFat16);
        }
        let clusters = (total - data_sector) / spc;
        if !(4085..65525).contains(&clusters) {
            return Err(Error::NotFat16);
        }

        Ok(Self {
            fat_offset: base + rsv * 512,
            root_offset: base + (rsv + nfats * fat_sectors) * 512,
            root_entries,
            data_offset: base + data_sector * 512,
            cluster_bytes: spc * 512,
            clusters,
        })
    }

    pub fn cluster_bytes(&self) -> u32 {
        self.cluster_bytes
    }

    pub fn clusters(&self) -> u32 {
        self.clusters
    }

    /// List all regular files in the root directory.
    pub fn list(&self, s: &mut dyn Storage) -> Result<Vec<DirEntry>, Error> {
        let mut out = Vec::new();
        let mut sec = [0u8; 512];
        let root_sectors = (self.root_entries * 32).div_ceil(512);

        for si in 0..root_sectors {
            if !s.read(self.root_offset + si * 512, &mut sec) {
                return Err(Error::Io);
            }
            for e in sec.chunks_exact(32) {
                if e[0] == 0x00 {
                    return Ok(out);
                }
                if e[0] == 0xE5 {
                    continue;
                }
                let attr = e[11];
                // Skip LFN entries (0x0F), volume labels (0x08), and subdirectories (0x10).
                if attr == 0x0F || (attr & 0x18) != 0 {
                    continue;
                }
                let name = format_short_name(&e[0..11]);
                if name.is_empty() {
                    continue;
                }
                let first_cluster = le16(e, 26) as u16;
                let size = le32(e, 28);
                out.push(DirEntry { name, size, first_cluster });
            }
        }
        Ok(out)
    }

    /// Find a file in the root directory by case-insensitive 8.3 name.
    pub fn find(&self, s: &mut dyn Storage, name: &str) -> Result<Option<DirEntry>, Error> {
        let entries = self.list(s)?;
        Ok(entries.into_iter().find(|e| e.name.eq_ignore_ascii_case(name)))
    }

    fn next_cluster(&self, s: &mut dyn Storage, cluster: u16) -> Result<u16, Error> {
        let off = self.fat_offset + (cluster as u32) * 2;
        let mut b = [0u8; 2];
        if !s.read(off, &mut b) {
            return Err(Error::Io);
        }
        Ok(u16::from_le_bytes(b))
    }

    #[inline]
    fn cluster_offset(&self, cluster: u16) -> u32 {
        self.data_offset + (cluster as u32 - 2) * self.cluster_bytes
    }
}

#[derive(Debug, Clone)]
pub struct File {
    pub size: u32,
    pub extents: Vec<Extent>,
}

impl File {
    /// Open a file by walking its FAT16 cluster chain once and coalescing contiguous extents.
    pub fn open(vol: &Volume, s: &mut dyn Storage, entry: &DirEntry) -> Result<Self, Error> {
        let mut extents: Vec<Extent> = Vec::new();
        if entry.size == 0 || entry.first_cluster < 2 {
            return Ok(Self { size: entry.size, extents });
        }

        let max_clusters = entry.size.div_ceil(vol.cluster_bytes).max(1);
        let mut cur = entry.first_cluster;
        let mut seen = 0u32;

        while seen < max_clusters {
            if (cur as u32) < 2 || (cur as u32) >= vol.clusters + 2 {
                return Err(Error::NotFat16);
            }
            let off = vol.cluster_offset(cur);
            if let Some(last) = extents.last_mut() {
                if last.offset + last.len == off {
                    last.len += vol.cluster_bytes;
                } else {
                    extents.push(Extent { offset: off, len: vol.cluster_bytes });
                }
            } else {
                extents.push(Extent { offset: off, len: vol.cluster_bytes });
            }
            seen += 1;
            let next = vol.next_cluster(s, cur)?;
            if next >= 0xFFF8 {
                break;
            }
            cur = next;
        }

        Ok(Self { size: entry.size, extents })
    }

    /// Read `dst.len()` bytes starting at file byte offset `offset`.
    pub fn read_at(&self, s: &mut dyn Storage, offset: u32, dst: &mut [u8]) -> bool {
        if dst.is_empty() {
            return true;
        }
        if (offset as u64) + (dst.len() as u64) > (self.size as u64) {
            return false;
        }

        let mut remaining = dst;
        let mut file_pos = 0u32;
        let mut want = offset;

        for ext in &self.extents {
            if remaining.is_empty() {
                break;
            }
            let ext_end = file_pos + ext.len;
            if want < ext_end {
                let in_ext = want - file_pos;
                let take = ((ext.len - in_ext) as usize).min(remaining.len());
                if !s.read(ext.offset + in_ext, &mut remaining[..take]) {
                    return false;
                }
                want += take as u32;
                remaining = &mut remaining[take..];
            }
            file_pos = ext_end;
        }
        remaining.is_empty()
    }

    /// Read the entire file into a freshly allocated `Vec<u8>`.
    pub fn read_all(&self, s: &mut dyn Storage) -> Option<Vec<u8>> {
        let mut out = vec![0u8; self.size as usize];
        if self.read_at(s, 0, &mut out) {
            Some(out)
        } else {
            None
        }
    }
}
