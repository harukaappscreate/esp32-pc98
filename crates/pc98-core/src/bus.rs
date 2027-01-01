//! PC-9800 memory map and I/O bus (Step 3: Text + 16-color GVRAM + GRCG + KB + BEEP).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU32, Ordering};
use i386::{Bus, Cpu};

use crate::beep::BeepSynth;
use crate::bios::{handle_hle_trap, HLE_TRAP_VEC};
use crate::fdd::FddController;
use crate::font::FontRom;
use crate::gdc::TextGdc;
use crate::grcg::Grcg;
use crate::ide::IdeController;
use crate::keyboard::Keyboard;
use crate::opn::OpnSynth;
use crate::pegc::{Pegc, PEGC_LFB_BASE, PEGC_VRAM_SIZE};
use crate::pic::PicPair;
use crate::pit::Pit;

pub const DEFAULT_RAM_SIZE: usize = 640 * 1024;
/// Extended RAM mapped at `0x0010_0000..` for 5 MiB total (`640 KB` conv + `4.5 MB` ext).
pub const DEFAULT_EXT_RAM_5MB: usize = 4608 * 1024;
pub const EXT_RAM_BASE: usize = 0x10_0000;
pub const ROM_SIZE: usize = 64 * 1024;
/// 2 pages x 4 planes x 32 KB = 256 KB.
pub const GVRAM_PAGE_SIZE: usize = 4 * 0x8000;
pub const GVRAM_TOTAL_SIZE: usize = 2 * GVRAM_PAGE_SIZE;

/// Standard PC-9800 default 16-color analog palette (`[G, R, B]` 0..=15).
const DEFAULT_PALETTE_GRB: [[u8; 3]; 16] = [
    [0, 0, 0],     // 0: Black
    [0, 0, 10],    // 1: Dark Blue
    [0, 10, 0],    // 2: Dark Red
    [0, 10, 10],   // 3: Dark Magenta
    [10, 0, 0],    // 4: Dark Green
    [10, 0, 10],   // 5: Dark Cyan
    [10, 10, 0],   // 6: Dark Yellow
    [10, 10, 10],  // 7: Light Gray
    [5, 5, 5],     // 8: Dark Gray
    [0, 0, 15],    // 9: Blue
    [0, 15, 0],    // 10: Red
    [0, 15, 15],   // 11: Magenta
    [15, 0, 0],    // 12: Green
    [15, 0, 15],   // 13: Cyan
    [15, 15, 0],   // 14: Yellow
    [15, 15, 15],  // 15: White
];

#[inline(always)]
pub fn grb4_to_rgb565(g4: u8, r4: u8, b4: u8) -> u16 {
    let r5 = ((r4 & 0x0F) as u16 * 31 + 7) / 15;
    let g6 = ((g4 & 0x0F) as u16 * 63 + 7) / 15;
    let b5 = ((b4 & 0x0F) as u16 * 31 + 7) / 15;
    (r5 << 11) | (g6 << 5) | b5
}

/// Optional zero-overhead-when-disabled bus profiling counters (`--features profile`).
#[cfg(feature = "profile")]
#[derive(Debug, Clone, Default)]
pub struct BusProfile {
    pub enabled: bool,
    pub u8_r: u64,
    pub u8_w: u64,
    pub u16_r: u64,
    pub u16_w: u64,
    pub u32_r: u64,
    pub u32_w: u64,
    pub ext_ram: u64,
    pub conv_ram: u64,
    pub pegc_lfb: u64,
    pub tvram: u64,
    pub gvram: u64,
    pub rom: u64,
    pub other_mem: u64,
    pub io_r: u64,
    pub io_w: u64,
    pub poll_irq: u64,
    pub set_time: u64,
}

#[cfg(feature = "profile")]
impl BusProfile {
    pub fn reset(&mut self) {
        let en = self.enabled;
        *self = Self::default();
        self.enabled = en;
    }
}

#[repr(C)]
pub struct Pc98Bus {
    /// Extended RAM mapped starting at `0x0010_0000` (above 1 MB barrier).
    pub ext_ram: Vec<u8>,
    pub ram: Vec<u8>,
    deadline_cycle: u64,
    pub a20_enabled: bool,
    pub graphics_enabled: bool,
    pub gvram_dirty: bool,
    pub vsync_irq_armed: bool,
    pub analog_mode: bool,
    pub palette_index: u8,
    /// 8255 PPI Port C (bit 3 is active-low BEEP gate: 1 = OFF, 0 = ON).
    pub ppi_port_c: u8,
    pub pic: PicPair,
    pub pegc: Pegc,
    pub pit: Pit,
    pub gdc: TextGdc,
    pub grcg: Grcg,
    pub kb: Keyboard,
    pub beep: BeepSynth,
    pub opn: OpnSynth,
    pub fdd: FddController,
    pub ide: IdeController,
    pub font: FontRom,
    /// Heap-allocated (PSRAM on ESP32-S3): 2 pages x 4 planes (B, R, G, I) x 32 KB.
    pub gvram: Vec<u8>,
    pub rom: Vec<u8>,
    pub rtc_bcd: [u8; 6],
    pub bios_trace: Vec<(u8, u16)>,
    pub trace_io: bool,
    pub io_trace: Vec<(u16, bool)>,
    pub analog_palette: [[u8; 3]; 16],
    pub palette_rgb565: [u16; 16],
    pub display_page: usize,
    pub display_page_seq: AtomicU32,
    pub access_page: usize,
    pub frame_count: u32,
    /// Interleaved stereo 16-bit PCM samples produced by `Machine::run_frame`.
    pub audio_buf: Vec<i16>,
    pub tvram_char: [u8; 0x2000],
    pub tvram_attr: [u8; 0x2000],
    #[cfg(feature = "profile")]
    pub prof: BusProfile,
}

impl Pc98Bus {
    pub fn new(ram_size: usize, rom: Vec<u8>) -> Self {
        Self::new_with_ext_ram(ram_size, 0, rom)
    }

    pub fn new_with_ext_ram(ram_size: usize, ext_ram_size: usize, rom: Vec<u8>) -> Self {
        let ext_ram = vec![0u8; ext_ram_size];
        let ram = vec![0u8; ram_size];
        let gvram = vec![0u8; GVRAM_TOTAL_SIZE];
        let mut rom_buf = vec![0xFFu8; ROM_SIZE];
        let copy_len = rom.len().min(ROM_SIZE);
        rom_buf[..copy_len].copy_from_slice(&rom[..copy_len]);
        let mut palette_rgb565 = [0u16; 16];
        for (i, &[g, r, b]) in DEFAULT_PALETTE_GRB.iter().enumerate() {
            palette_rgb565[i] = grb4_to_rgb565(g, r, b);
        }
        Self {
            ram,
            ext_ram,
            tvram_char: [0u8; 0x2000],
            tvram_attr: [0u8; 0x2000],
            gvram,
            rom: rom_buf,
            pic: PicPair::new(),
            pit: Pit::new(),
            gdc: TextGdc::new(),
            grcg: Grcg::new(),
            kb: Keyboard::new(),
            beep: BeepSynth::new(),
            opn: OpnSynth::new(),
            fdd: FddController::new(),
            ide: IdeController::new(),
            pegc: Pegc::new(),
            font: FontRom::new(),
            // 2026-12-31 (Thu) 15:20:00 in PC-98 BCD format: year, mon<<4|dow, day, hour, min, sec
            rtc_bcd: [0x26, 0xC4, 0x31, 0x15, 0x20, 0x00],
            bios_trace: Vec::new(),
            trace_io: false,
            io_trace: Vec::new(),
            analog_palette: DEFAULT_PALETTE_GRB,
            palette_rgb565,
            palette_index: 0,
            analog_mode: false,
            graphics_enabled: true,
            gvram_dirty: false,
            display_page: 0,
            display_page_seq: AtomicU32::new(0),
            access_page: 0,
            ppi_port_c: 0x08, // Bit 3 high => BEEP muted at reset
            a20_enabled: true,
            frame_count: 0,
            vsync_irq_armed: false,
            audio_buf: Vec::new(),
            deadline_cycle: u64::MAX,
            #[cfg(feature = "profile")]
            prof: BusProfile::default(),
        }
    }

    pub fn set_frame_deadline(&mut self, deadline: u64) {
        self.deadline_cycle = deadline;
    }

    #[inline(always)]
    pub fn set_palette_channel(&mut self, idx: usize, channel: usize, val4: u8) {
        let i = idx & 0x0F;
        self.analog_palette[i][channel] = val4 & 0x0F;
        let [g, r, b] = self.analog_palette[i];
        self.palette_rgb565[i] = grb4_to_rgb565(g, r, b);
    }

    pub fn write_tvram_char_u16(&mut self, cell: usize, val: u16) {
        let off = (cell & 0x0FFF) * 2;
        self.tvram_char[off] = val as u8;
        self.tvram_char[off + 1] = (val >> 8) as u8;
    }

    pub fn read_tvram_char_u16(&self, cell: usize) -> u16 {
        let off = (cell & 0x0FFF) * 2;
        (self.tvram_char[off] as u16) | ((self.tvram_char[off + 1] as u16) << 8)
    }

    pub fn read_tvram_attr(&self, cell: usize) -> u8 {
        self.tvram_attr[(cell & 0x0FFF) * 2]
    }

    #[inline(always)]
    fn gvram_plane_offset(&self, a: usize) -> Option<(usize, usize)> {
        if (0xA8000..0xB0000).contains(&a) {
            Some((0, a - 0xA8000)) // B plane
        } else if (0xB0000..0xB8000).contains(&a) {
            Some((1, a - 0xB0000)) // R plane
        } else if (0xB8000..0xC0000).contains(&a) {
            Some((2, a - 0xB8000)) // G plane
        } else if self.analog_mode && (0xE0000..0xE8000).contains(&a) {
            Some((3, a - 0xE0000)) // I/E plane
        } else {
            None
        }
    }

    #[inline(always)]
    fn sync_ide_irq(&mut self) {
        if self.ide.irq_pending {
            self.pic.raise_irq(9);
        } else {
            self.pic.lower_irq(9);
        }
    }

    #[inline(always)]
    fn apply_a20(&self, addr: u32) -> usize {
        let masked = if self.a20_enabled { addr } else { addr & 0xFFEFFFFF };
        masked as usize
    }

    #[inline(always)]
    fn update_ppi_port_c(&mut self, val: u8) {
        self.ppi_port_c = val;
        // PC-98 BEEP gate is active-low on PPI Port C bit 3.
        self.beep.enabled = (val & 0x08) == 0;
    }

    #[cfg(feature = "profile")]
    #[inline(always)]
    fn record_mem(&mut self, addr: u32, width: u8, is_write: bool) {
        if !self.prof.enabled {
            return;
        }
        match (width, is_write) {
            (1, false) => self.prof.u8_r += 1,
            (1, true) => self.prof.u8_w += 1,
            (2, false) => self.prof.u16_r += 1,
            (2, true) => self.prof.u16_w += 1,
            (_, false) => self.prof.u32_r += 1,
            (_, true) => self.prof.u32_w += 1,
        }
        if addr >= 0xFFFF_0000 {
            self.prof.rom += 1;
            return;
        }
        if self.pegc.enabled && self.pegc.lfb_enabled && addr >= PEGC_LFB_BASE {
            let off = (addr - PEGC_LFB_BASE) as usize;
            if off < PEGC_VRAM_SIZE {
                self.prof.pegc_lfb += 1;
                return;
            }
        }
        let a = self.apply_a20(addr);
        if a >= EXT_RAM_BASE && (a - EXT_RAM_BASE) < self.ext_ram.len() {
            self.prof.ext_ram += 1;
        } else if a < self.ram.len() {
            self.prof.conv_ram += 1;
        } else if (0xA0000..0xA4000).contains(&a) {
            self.prof.tvram += 1;
        } else if self.pegc.enabled && (0xA8000..0xB8000).contains(&a) {
            self.prof.pegc_lfb += 1;
        } else if self.gvram_plane_offset(a).is_some() {
            self.prof.gvram += 1;
        } else if (0xF0000..0x100000).contains(&a) {
            self.prof.rom += 1;
        } else {
            self.prof.other_mem += 1;
        }
    }

    #[inline(always)]
    fn read_u8_raw(&mut self, addr: u32) -> u8 {
        if self.a20_enabled {
            if addr >= EXT_RAM_BASE as u32 {
                let off = (addr - EXT_RAM_BASE as u32) as usize;
                if off < self.ext_ram.len() {
                    return self.ext_ram[off];
                }
            } else if (addr as usize) < self.ram.len() {
                return self.ram[addr as usize];
            }
        }
        self.read_u8_slow(addr)
    }

    #[cold]
    #[inline(never)]
    fn read_u8_slow(&mut self, addr: u32) -> u8 {
        if addr >= 0xFFFF_0000 {
            return self.rom[(addr & 0xFFFF) as usize];
        }
        if self.pegc.enabled && self.pegc.lfb_enabled && addr >= PEGC_LFB_BASE {
            let off = (addr - PEGC_LFB_BASE) as usize;
            if off < PEGC_VRAM_SIZE {
                return self.pegc.read_lfb(off);
            }
        }
        let a = self.apply_a20(addr);
        if a < self.ram.len() {
            self.ram[a]
        } else if (0xA0000..0xA2000).contains(&a) {
            self.tvram_char[a - 0xA0000]
        } else if (0xA2000..0xA4000).contains(&a) {
            self.tvram_attr[a - 0xA2000]
        } else if self.pegc.enabled && (0xA8000..0xB0000).contains(&a) {
            self.pegc.read_bank(0, a - 0xA8000)
        } else if self.pegc.enabled && (0xB0000..0xB8000).contains(&a) {
            self.pegc.read_bank(1, a - 0xB0000)
        } else if self.pegc.enabled && (0xE0000..0xE0200).contains(&a) {
            self.pegc.read_mmio(a - 0xE0000)
        } else if let Some((plane, off)) = self.gvram_plane_offset(a) {
            let page_base = (self.access_page & 1) * GVRAM_PAGE_SIZE;
            if self.grcg.enabled() {
                self.grcg.read(&self.gvram, page_base, off)
            } else {
                self.gvram[page_base + plane * 0x8000 + off]
            }
        } else if (0xF0000..0x100000).contains(&a) {
            self.rom[a - 0xF0000]
        } else if a >= EXT_RAM_BASE && (a - EXT_RAM_BASE) < self.ext_ram.len() {
            self.ext_ram[a - EXT_RAM_BASE]
        } else {
            0xFF
        }
    }

    #[inline(always)]
    fn write_u8_raw(&mut self, addr: u32, val: u8) {
        if self.a20_enabled {
            if addr >= EXT_RAM_BASE as u32 {
                let off = (addr - EXT_RAM_BASE as u32) as usize;
                if off < self.ext_ram.len() {
                    self.ext_ram[off] = val;
                    return;
                }
            } else if (addr as usize) < self.ram.len() {
                self.ram[addr as usize] = val;
                return;
            }
        }
        self.write_u8_slow(addr, val);
    }

    #[cold]
    #[inline(never)]
    fn write_u8_slow(&mut self, addr: u32, val: u8) {
        if addr >= 0xFFFF_0000 {
            return;
        }
        if self.pegc.enabled && self.pegc.lfb_enabled && addr >= PEGC_LFB_BASE {
            let off = (addr - PEGC_LFB_BASE) as usize;
            if off < PEGC_VRAM_SIZE {
                self.pegc.write_lfb(off, val);
                return;
            }
        }
        let a = self.apply_a20(addr);
        if a < self.ram.len() {
            self.ram[a] = val;
        } else if (0xA0000..0xA2000).contains(&a) {
            self.tvram_char[a - 0xA0000] = val;
        } else if (0xA2000..0xA4000).contains(&a) {
            self.tvram_attr[a - 0xA2000] = val;
        } else if self.pegc.enabled && (0xA8000..0xB0000).contains(&a) {
            self.pegc.write_bank(0, a - 0xA8000, val);
        } else if self.pegc.enabled && (0xB0000..0xB8000).contains(&a) {
            self.pegc.write_bank(1, a - 0xB0000, val);
        } else if self.pegc.enabled && (0xE0000..0xE0200).contains(&a) {
            self.pegc.write_mmio(a - 0xE0000, val);
        } else if let Some((plane, off)) = self.gvram_plane_offset(a) {
            let page_base = (self.access_page & 1) * GVRAM_PAGE_SIZE;
            self.gvram_dirty = true;
            if self.grcg.enabled() {
                self.grcg.write(&mut self.gvram, page_base, off, val);
            } else {
                self.gvram[page_base + plane * 0x8000 + off] = val;
            }
        } else if a >= EXT_RAM_BASE && (a - EXT_RAM_BASE) < self.ext_ram.len() {
            self.ext_ram[a - EXT_RAM_BASE] = val;
        }
    }

    #[inline(always)]
    fn read_u16_raw(&mut self, addr: u32) -> u16 {
        if self.a20_enabled {
            let a = addr as usize;
            if a >= EXT_RAM_BASE {
                let off = a - EXT_RAM_BASE;
                if off + 2 <= self.ext_ram.len() {
                    return u16::from_le_bytes([self.ext_ram[off], self.ext_ram[off + 1]]);
                }
            } else if a + 2 <= self.ram.len() {
                return u16::from_le_bytes([self.ram[a], self.ram[a + 1]]);
            }
        }
        self.read_u16_slow(addr)
    }

    #[cold]
    #[inline(never)]
    fn read_u16_slow(&mut self, addr: u32) -> u16 {
        if self.a20_enabled && self.pegc.enabled && self.pegc.lfb_enabled && addr >= PEGC_LFB_BASE {
            let off = (addr - PEGC_LFB_BASE) as usize;
            if off + 2 <= self.pegc.vram.len() {
                return u16::from_le_bytes([self.pegc.vram[off], self.pegc.vram[off + 1]]);
            }
        }
        let lo = self.read_u8_raw(addr) as u16;
        let hi = self.read_u8_raw(addr.wrapping_add(1)) as u16;
        lo | (hi << 8)
    }

    #[inline(always)]
    fn write_u16_raw(&mut self, addr: u32, val: u16) {
        if self.a20_enabled {
            let b = val.to_le_bytes();
            let a = addr as usize;
            if a >= EXT_RAM_BASE {
                let off = a - EXT_RAM_BASE;
                if off + 2 <= self.ext_ram.len() {
                    self.ext_ram[off..off + 2].copy_from_slice(&b);
                    return;
                }
            } else if a + 2 <= self.ram.len() {
                self.ram[a..a + 2].copy_from_slice(&b);
                return;
            }
        }
        self.write_u16_slow(addr, val);
    }

    #[cold]
    #[inline(never)]
    fn write_u16_slow(&mut self, addr: u32, val: u16) {
        if self.a20_enabled && self.pegc.enabled && self.pegc.lfb_enabled && addr >= PEGC_LFB_BASE {
            let off = (addr - PEGC_LFB_BASE) as usize;
            if off + 2 <= self.pegc.vram.len() {
                self.pegc.vram[off..off + 2].copy_from_slice(&val.to_le_bytes());
                return;
            }
        }
        self.write_u8_raw(addr, val as u8);
        self.write_u8_raw(addr.wrapping_add(1), (val >> 8) as u8);
    }

    #[cold]
    #[inline(never)]
    fn read_u32_slow(&mut self, addr: u32) -> u32 {
        if self.a20_enabled && self.pegc.enabled && self.pegc.lfb_enabled && addr >= PEGC_LFB_BASE {
            let off = (addr - PEGC_LFB_BASE) as usize;
            if off + 4 <= self.pegc.vram.len() {
                return u32::from_le_bytes([
                    self.pegc.vram[off],
                    self.pegc.vram[off + 1],
                    self.pegc.vram[off + 2],
                    self.pegc.vram[off + 3],
                ]);
            }
        }
        let lo = self.read_u16_raw(addr) as u32;
        let hi = self.read_u16_raw(addr.wrapping_add(2)) as u32;
        lo | (hi << 16)
    }

    #[cold]
    #[inline(never)]
    fn write_u32_slow(&mut self, addr: u32, val: u32) {
        if self.a20_enabled && self.pegc.enabled && self.pegc.lfb_enabled && addr >= PEGC_LFB_BASE {
            let off = (addr - PEGC_LFB_BASE) as usize;
            if off + 4 <= self.pegc.vram.len() {
                self.pegc.vram[off..off + 4].copy_from_slice(&val.to_le_bytes());
                return;
            }
        }
        self.write_u16_raw(addr, val as u16);
        self.write_u16_raw(addr.wrapping_add(2), (val >> 16) as u16);
    }
}

impl Bus for Pc98Bus {
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn read_u8(&mut self, addr: u32) -> u8 {
        #[cfg(feature = "profile")]
        self.record_mem(addr, 1, false);
        self.read_u8_raw(addr)
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn write_u8(&mut self, addr: u32, val: u8) {
        #[cfg(feature = "profile")]
        self.record_mem(addr, 1, true);
        self.write_u8_raw(addr, val);
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn read_u16(&mut self, addr: u32) -> u16 {
        #[cfg(feature = "profile")]
        self.record_mem(addr, 2, false);
        self.read_u16_raw(addr)
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn write_u16(&mut self, addr: u32, val: u16) {
        #[cfg(feature = "profile")]
        self.record_mem(addr, 2, true);
        self.write_u16_raw(addr, val);
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn read_u32(&mut self, addr: u32) -> u32 {
        #[cfg(feature = "profile")]
        self.record_mem(addr, 4, false);
        if self.a20_enabled {
            let a = addr as usize;
            if a >= EXT_RAM_BASE {
                let off = a - EXT_RAM_BASE;
                if off + 4 <= self.ext_ram.len() {
                    let p = unsafe { self.ext_ram.as_ptr().add(off) };
                    #[cfg(target_endian = "little")]
                    if ((p as usize) & 3) == 0 {
                        return unsafe { *(p as *const u32) };
                    }
                    return u32::from_le_bytes([
                        self.ext_ram[off],
                        self.ext_ram[off + 1],
                        self.ext_ram[off + 2],
                        self.ext_ram[off + 3],
                    ]);
                } else if self.pegc.enabled && self.pegc.lfb_enabled && addr >= PEGC_LFB_BASE {
                    let loff = (addr - PEGC_LFB_BASE) as usize;
                    if loff + 4 <= self.pegc.vram.len() {
                        let p = unsafe { self.pegc.vram.as_ptr().add(loff) };
                        #[cfg(target_endian = "little")]
                        if ((p as usize) & 3) == 0 {
                            return unsafe { *(p as *const u32) };
                        }
                        return u32::from_le_bytes([
                            self.pegc.vram[loff],
                            self.pegc.vram[loff + 1],
                            self.pegc.vram[loff + 2],
                            self.pegc.vram[loff + 3],
                        ]);
                    }
                }
            } else if a + 4 <= self.ram.len() {
                let p = unsafe { self.ram.as_ptr().add(a) };
                #[cfg(target_endian = "little")]
                if ((p as usize) & 3) == 0 {
                    return unsafe { *(p as *const u32) };
                }
                return u32::from_le_bytes([
                    self.ram[a],
                    self.ram[a + 1],
                    self.ram[a + 2],
                    self.ram[a + 3],
                ]);
            }
        }
        self.read_u32_slow(addr)
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn write_u32(&mut self, addr: u32, val: u32) {
        #[cfg(feature = "profile")]
        self.record_mem(addr, 4, true);
        if self.a20_enabled {
            let a = addr as usize;
            if a >= EXT_RAM_BASE {
                let off = a - EXT_RAM_BASE;
                if off + 4 <= self.ext_ram.len() {
                    let p = unsafe { self.ext_ram.as_mut_ptr().add(off) };
                    #[cfg(target_endian = "little")]
                    if ((p as usize) & 3) == 0 {
                        unsafe { *(p as *mut u32) = val };
                        return;
                    }
                    self.ext_ram[off..off + 4].copy_from_slice(&val.to_le_bytes());
                    return;
                } else if self.pegc.enabled && self.pegc.lfb_enabled && addr >= PEGC_LFB_BASE {
                    let loff = (addr - PEGC_LFB_BASE) as usize;
                    if loff + 4 <= self.pegc.vram.len() {
                        let p = unsafe { self.pegc.vram.as_mut_ptr().add(loff) };
                        #[cfg(target_endian = "little")]
                        if ((p as usize) & 3) == 0 {
                            unsafe { *(p as *mut u32) = val };
                            return;
                        }
                        self.pegc.vram[loff..loff + 4].copy_from_slice(&val.to_le_bytes());
                        return;
                    }
                }
            } else if a + 4 <= self.ram.len() {
                let p = unsafe { self.ram.as_mut_ptr().add(a) };
                #[cfg(target_endian = "little")]
                if ((p as usize) & 3) == 0 {
                    unsafe { *(p as *mut u32) = val };
                    return;
                }
                self.ram[a..a + 4].copy_from_slice(&val.to_le_bytes());
                return;
            }
        }
        self.write_u32_slow(addr, val);
    }

    fn io_read_u16(&mut self, port: u16) -> u16 {
        if port == 0x640 {
            #[cfg(feature = "profile")]
            if self.prof.enabled {
                self.prof.io_r += 1;
            }
            let v = self.ide.read_data_u16();
            self.sync_ide_irq();
            return v;
        }
        let lo = self.io_read_u8(port) as u16;
        let hi = self.io_read_u8(port.wrapping_add(1)) as u16;
        lo | (hi << 8)
    }

    fn io_write_u16(&mut self, port: u16, val: u16) {
        if port == 0x640 {
            #[cfg(feature = "profile")]
            if self.prof.enabled {
                self.prof.io_w += 1;
            }
            self.ide.write_data_u16(val);
            self.sync_ide_irq();
            return;
        }
        self.io_write_u8(port, val as u8);
        self.io_write_u8(port.wrapping_add(1), (val >> 8) as u8);
    }

    fn io_read_u8(&mut self, port: u16) -> u8 {
        #[cfg(feature = "profile")]
        if self.prof.enabled {
            self.prof.io_r += 1;
        }
        match port {
            0x00 | 0x02 | 0x08 | 0x0A => self.pic.read_port(port),
            0x31 => 0x6F, // PC-98 DIP switch 2 (640KB, 25 lines, color CRT)
            0x33 => 0x9C, // PC-98 DIP switch 3 (standard defaults)
            0x35 => self.ppi_port_c,
            0x41 => {
                let (b, has_more) = self.kb.read_data();
                if has_more {
                    self.pic.raise_irq(1);
                } else {
                    self.pic.lower_irq(1);
                }
                b
            }
            0x42 => 0x00, // System status port
            0x43 => self.kb.read_status(),
            0x5F => 0x00, // 0.6 us wait port
            0x60 => self.gdc.read_status(),
            0x62 => self.gdc.read_data(),
            0x71 | 0x73 | 0x75 | 0x77 | 0x3FD9 | 0x3FDB | 0x3FDD | 0x3FDF => self.pit.read_port(port),
            0x90 | 0x92 | 0x94 => 0x00, // FDC status stubs
            0xA0 => {
                let mut s = 0x04u8;
                if self.gdc.vsync_active {
                    s |= 0x20;
                }
                s
            }
            0xA8 => {
                if self.pegc.enabled { self.pegc.palette_index } else { self.palette_index }
            }
            0xAA => {
                if self.pegc.enabled {
                    self.pegc.get_palette_channel(0)
                } else {
                    self.analog_palette[self.palette_index as usize][0]
                }
            }
            0xAC => {
                if self.pegc.enabled {
                    self.pegc.get_palette_channel(1)
                } else {
                    self.analog_palette[self.palette_index as usize][1]
                }
            }
            0xAE => {
                if self.pegc.enabled {
                    self.pegc.get_palette_channel(2)
                } else {
                    self.analog_palette[self.palette_index as usize][2]
                }
            }
            0x188 => self.opn.read_status(),
            0x18A => self.opn.read_data(),
            0x430 | 0x432 | 0x640 | 0x642 | 0x644 | 0x646 | 0x648 | 0x64A | 0x64C | 0x64E
            | 0x74C => {
                let v = self.ide.read_port_u8(port);
                self.sync_ide_irq();
                v
            }
            0xF2 => if self.a20_enabled { 0x00 } else { 0x01 },
            other => {
                if self.trace_io && self.io_trace.len() < 128 && !self.io_trace.contains(&(other, false)) {
                    self.io_trace.push((other, false));
                }
                0xFF
            }
        }
    }

    fn io_write_u8(&mut self, port: u16, val: u8) {
        #[cfg(feature = "profile")]
        if self.prof.enabled {
            self.prof.io_w += 1;
        }
        match port {
            0x00 | 0x02 | 0x08 | 0x0A => self.pic.write_port(port, val),
            0x35 => self.update_ppi_port_c(val),
            0x37 => {
                // 8255 PPI Port C bit set/reset mode when bit 7 == 0.
                if (val & 0x80) == 0 {
                    let bit = (val >> 1) & 7;
                    let next = if (val & 1) != 0 {
                        self.ppi_port_c | (1u8 << bit)
                    } else {
                        self.ppi_port_c & !(1u8 << bit)
                    };
                    self.update_ppi_port_c(next);
                }
            }
            0x41 => self.kb.write_data(val),
            0x43 => self.kb.write_cmd(val),
            0x60 => self.gdc.write_param(val),
            0x62 => self.gdc.write_cmd(val),
            0x64 => {
                self.vsync_irq_armed = true;
                self.pic.lower_irq(2);
            }
            0x68 => self.gdc.write_mode_ff1(val),
            0x6A => {
                // PEGC Mode FF2 commands (0x06/0x07/0x20/0x21/0x68/0x69) take priority.
                if !self.pegc.write_mode_ff2(val) && (val >> 1) == 0 {
                    // Mode FF2: cmd 0x00/0x01 toggles analog 16-color mode.
                    self.analog_mode = (val & 1) != 0;
                }
            }
            0x6C => {}
            0x71 | 0x73 | 0x75 | 0x77 | 0x3FD9 | 0x3FDB | 0x3FDD | 0x3FDF => {
                self.pit.write_port(port, val);
                if matches!(port, 0x73 | 0x3FDB) {
                    self.beep.reload = self.pit.ch1_reload();
                }
            }
            0x7C => self.grcg.write_mode(val),
            0x7E => self.grcg.write_tile(val),
            0xA2 => match val {
                0x0C => self.graphics_enabled = false,
                0x0D | 0x6B => self.graphics_enabled = true,
                _ => {}
            },
            0xA4 => {
                let next = (val & 1) as usize;
                if next != self.display_page {
                    self.display_page = next;
                    self.display_page_seq.fetch_add(1, Ordering::Release);
                }
            }
            0xA6 => self.access_page = (val & 1) as usize,
            0xA8 => {
                if self.pegc.enabled {
                    self.pegc.palette_index = val;
                } else {
                    self.palette_index = val & 0x0F;
                }
            }
            0xAA => {
                if self.pegc.enabled {
                    self.pegc.set_palette_channel(0, val);
                } else {
                    self.set_palette_channel(self.palette_index as usize, 0, val);
                }
            }
            0xAC => {
                if self.pegc.enabled {
                    self.pegc.set_palette_channel(1, val);
                } else {
                    self.set_palette_channel(self.palette_index as usize, 1, val);
                }
            }
            0xAE => {
                if self.pegc.enabled {
                    self.pegc.set_palette_channel(2, val);
                } else {
                    self.set_palette_channel(self.palette_index as usize, 2, val);
                }
            }
            0x188 => self.opn.write_addr(val),
            0x18A => self.opn.write_data(val),
            0x430 | 0x432 | 0x640 | 0x642 | 0x644 | 0x646 | 0x648 | 0x64A | 0x64C | 0x64E
            | 0x74C => {
                self.ide.write_port_u8(port, val);
                self.sync_ide_irq();
            }
            0xF2 => self.a20_enabled = true,
            0xF6 => {
                if (val & 0x02) != 0 {
                    self.a20_enabled = (val & 0x01) == 0;
                }
            }
            other => {
                if self.trace_io && self.io_trace.len() < 128 && !self.io_trace.contains(&(other, true)) {
                    self.io_trace.push((other, true));
                }
            }
        }
    }

    #[inline(always)]
    fn fast_ram_ok(&self) -> bool {
        #[cfg(feature = "profile")]
        if self.prof.enabled {
            return false;
        }
        self.a20_enabled
    }

    #[inline(always)]
    fn fast_ram(&self) -> (*mut u8, usize, *mut u8, usize) {
        #[cfg(feature = "profile")]
        if self.prof.enabled {
            return (core::ptr::null_mut(), 0, core::ptr::null_mut(), 0);
        }
        if self.a20_enabled {
            (
                self.ram.as_ptr() as *mut u8,
                self.ram.len(),
                self.ext_ram.as_ptr() as *mut u8,
                self.ext_ram.len(),
            )
        } else {
            (core::ptr::null_mut(), 0, core::ptr::null_mut(), 0)
        }
    }

    #[inline(always)]
    fn fast_lfb(&self) -> (u32, *mut u8, usize) {
        #[cfg(feature = "profile")]
        if self.prof.enabled {
            return (0, core::ptr::null_mut(), 0);
        }
        if self.a20_enabled
            && self.pegc.enabled
            && self.pegc.lfb_enabled
            && !self.pegc.vram.is_empty()
        {
            (
                PEGC_LFB_BASE,
                self.pegc.vram.as_ptr() as *mut u8,
                self.pegc.vram.len(),
            )
        } else {
            (0, core::ptr::null_mut(), 0)
        }
    }

    #[inline(always)]
    fn has_pending_irq(&self) -> bool {
        (self.pic.master.irr & !self.pic.master.imr) != 0
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn poll_irq(&mut self) -> Option<u8> {
        #[cfg(feature = "profile")]
        if self.prof.enabled {
            self.prof.poll_irq += 1;
        }
        self.pic.poll_irq()
    }

    fn hle_int(&mut self, cpu: &mut Cpu, vec: u8) -> bool {
        if vec == HLE_TRAP_VEC {
            return handle_hle_trap(self, cpu);
        }
        false
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn set_time(&mut self, now: u64) {
        #[cfg(feature = "profile")]
        if self.prof.enabled {
            self.prof.set_time += 1;
        }
        if self.pit.advance_to(now) {
            self.pic.raise_irq(0);
        }
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn deadline(&self) -> u64 {
        self.deadline_cycle.min(self.pit.next_deadline())
    }
}
