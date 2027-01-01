//! ModR/M and SIB addressing mode decoder for Intel 80386 (16-bit & 32-bit).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use crate::{Bus, Cpu, DS, EBP, ESP, SS};

#[derive(Debug, Clone, Copy)]
pub enum RmLoc {
    Reg(u8),
    Mem { seg: usize, offset: u32 },
}

#[derive(Debug, Clone, Copy)]
pub struct ModRm {
    pub reg: u8,
    pub loc: RmLoc,
}

#[inline(always)]
pub fn decode_modrm_fast(
    cpu: &mut Cpu,
    bus: &mut impl Bus,
    addr32: bool,
    seg_override: Option<usize>,
) -> ModRm {
    let modrm = cpu.fetch_u8_inline(bus);
    if modrm >= 0xC0 {
        return ModRm { reg: (modrm >> 3) & 7, loc: RmLoc::Reg(modrm & 7) };
    }
    decode_modrm_mem(cpu, bus, modrm, addr32, seg_override)
}

#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
pub fn decode_modrm(
    cpu: &mut Cpu,
    bus: &mut impl Bus,
    addr32: bool,
    seg_override: Option<usize>,
) -> ModRm {
    let modrm = cpu.fetch_u8_inline(bus);
    if modrm >= 0xC0 {
        return ModRm { reg: (modrm >> 3) & 7, loc: RmLoc::Reg(modrm & 7) };
    }
    decode_modrm_mem(cpu, bus, modrm, addr32, seg_override)
}

#[inline(never)]
#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
pub fn decode_mem_ea_sib(
    cpu: &mut Cpu,
    bus: &mut impl Bus,
    modrm: u8,
    sib: u8,
    seg_override: Option<usize>,
) -> (usize, u32) {
    let m = (modrm >> 6) & 3;
    let scale = (sib >> 6) & 3;
    let index = ((sib >> 3) & 7) as usize;
    let base = (sib & 7) as usize;
    let mut default_seg = DS;

    let base_val = if base == EBP && m == 0 {
        cpu.fetch_u32(bus)
    } else {
        if base == ESP || base == EBP {
            default_seg = SS;
        }
        cpu.regs[base]
    };
    let index_val = if index == ESP {
        0
    } else {
        cpu.regs[index] << scale
    };
    let mut off = base_val.wrapping_add(index_val);
    match m {
        1 => off = off.wrapping_add(((cpu.fetch_u8_inline(bus) as i8) as i32) as u32),
        2 => off = off.wrapping_add(cpu.fetch_u32(bus)),
        _ => {}
    }
    (seg_override.unwrap_or(default_seg), off)
}

#[inline(never)]
#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
pub fn decode_mem_ea(
    cpu: &mut Cpu,
    bus: &mut impl Bus,
    modrm: u8,
    addr32: bool,
    seg_override: Option<usize>,
) -> (usize, u32) {
    let m = (modrm >> 6) & 3;
    let rm = modrm & 7;

    if addr32 {
        // Fast paths for the most common 32-bit addressing modes.
        if m == 1 && rm != 4 {
            let disp = ((cpu.fetch_u8_inline(bus) as i8) as i32) as u32;
            let default_seg = if rm == 5 { SS } else { DS };
            return (
                seg_override.unwrap_or(default_seg),
                cpu.regs[rm as usize].wrapping_add(disp),
            );
        }
        if m == 0 && rm != 4 && rm != 5 {
            return (seg_override.unwrap_or(DS), cpu.regs[rm as usize]);
        }
        if rm == 4 {
            let sib = cpu.fetch_u8_inline(bus);
            if sib == 0x24 {
                if m == 1 {
                    let disp = ((cpu.fetch_u8_inline(bus) as i8) as i32) as u32;
                    return (
                        seg_override.unwrap_or(SS),
                        cpu.regs[ESP].wrapping_add(disp),
                    );
                }
                if m == 0 {
                    return (seg_override.unwrap_or(SS), cpu.regs[ESP]);
                }
            }
            return decode_mem_ea_sib(cpu, bus, modrm, sib, seg_override);
        }

        // Remaining 32-bit modes: rm == 5 (disp32 / [ebp+disp32]) or m == 2 ([reg+disp32]).
        let mut default_seg = DS;
        let mut off = if rm == 5 && m == 0 {
            return (seg_override.unwrap_or(DS), cpu.fetch_u32(bus));
        } else if rm == 5 {
            default_seg = SS;
            cpu.regs[EBP]
        } else {
            cpu.regs[rm as usize]
        };
        if m == 2 {
            off = off.wrapping_add(cpu.fetch_u32(bus));
        }
        (seg_override.unwrap_or(default_seg), off)
    } else {
        // 16-bit effective address calculation.
        let mut default_seg = DS;
        let base_off: u16 = match (m, rm) {
            (0, 6) => cpu.fetch_u16(bus),
            (_, 0) => cpu.bx().wrapping_add(cpu.si()),
            (_, 1) => cpu.bx().wrapping_add(cpu.di()),
            (_, 2) => {
                default_seg = SS;
                cpu.bp().wrapping_add(cpu.si())
            }
            (_, 3) => {
                default_seg = SS;
                cpu.bp().wrapping_add(cpu.di())
            }
            (_, 4) => cpu.si(),
            (_, 5) => cpu.di(),
            (_, 6) => {
                default_seg = SS;
                cpu.bp()
            }
            (_, 7) => cpu.bx(),
            _ => unreachable!(),
        };
        let disp: i16 = match m {
            1 => (cpu.fetch_u8_inline(bus) as i8) as i16,
            2 => cpu.fetch_u16(bus) as i16,
            _ => 0,
        };
        let off = base_off.wrapping_add(disp as u16) as u32;
        (seg_override.unwrap_or(default_seg), off)
    }
}

#[inline(always)]
pub fn decode_mem_ea_fast(
    cpu: &mut Cpu,
    bus: &mut impl Bus,
    modrm: u8,
    addr32: bool,
    seg_override: Option<usize>,
) -> (usize, u32) {
    if addr32 && seg_override.is_none() {
        let m = modrm >> 6;
        let rm = (modrm & 7) as usize;
        if m == 1 {
            if rm != 4 {
                let disp = ((cpu.fetch_u8_inline(bus) as i8) as i32) as u32;
                let seg = if rm == 5 { SS } else { DS };
                return (seg, cpu.regs[rm].wrapping_add(disp));
            }
            let sib = cpu.fetch_u8_inline(bus);
            if sib == 0x24 {
                let disp = ((cpu.fetch_u8_inline(bus) as i8) as i32) as u32;
                return (SS, cpu.regs[ESP].wrapping_add(disp));
            }
            return decode_mem_ea_sib(cpu, bus, modrm, sib, None);
        }
        if m == 0 && rm != 4 && rm != 5 {
            return (DS, cpu.regs[rm]);
        }
    }
    decode_mem_ea(cpu, bus, modrm, addr32, seg_override)
}

#[inline(never)]
#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
pub fn decode_modrm_mem(
    cpu: &mut Cpu,
    bus: &mut impl Bus,
    modrm: u8,
    addr32: bool,
    seg_override: Option<usize>,
) -> ModRm {
    let (seg, offset) = decode_mem_ea(cpu, bus, modrm, addr32, seg_override);
    ModRm {
        reg: (modrm >> 3) & 7,
        loc: RmLoc::Mem { seg, offset },
    }
}

#[inline(always)]
pub fn read_rm8(cpu: &mut Cpu, bus: &mut impl Bus, loc: RmLoc) -> u8 {
    match loc {
        RmLoc::Reg(r) => cpu.reg8(r),
        RmLoc::Mem { seg, offset } => cpu.mem_read_u8(bus, seg, offset),
    }
}

#[inline(always)]
pub fn write_rm8(cpu: &mut Cpu, bus: &mut impl Bus, loc: RmLoc, val: u8) {
    match loc {
        RmLoc::Reg(r) => cpu.set_reg8(r, val),
        RmLoc::Mem { seg, offset } => cpu.mem_write_u8(bus, seg, offset, val),
    }
}

#[inline(always)]
pub fn read_rm16(cpu: &mut Cpu, bus: &mut impl Bus, loc: RmLoc) -> u16 {
    match loc {
        RmLoc::Reg(r) => cpu.reg16(r as usize),
        RmLoc::Mem { seg, offset } => cpu.mem_read_u16(bus, seg, offset),
    }
}

#[inline(always)]
pub fn write_rm16(cpu: &mut Cpu, bus: &mut impl Bus, loc: RmLoc, val: u16) {
    match loc {
        RmLoc::Reg(r) => cpu.set_reg16(r as usize, val),
        RmLoc::Mem { seg, offset } => cpu.mem_write_u16(bus, seg, offset, val),
    }
}

#[inline(always)]
pub fn read_rm32(cpu: &mut Cpu, bus: &mut impl Bus, loc: RmLoc) -> u32 {
    match loc {
        RmLoc::Reg(r) => cpu.reg32(r as usize),
        RmLoc::Mem { seg, offset } => cpu.mem_read_u32(bus, seg, offset),
    }
}

#[inline(always)]
pub fn write_rm32(cpu: &mut Cpu, bus: &mut impl Bus, loc: RmLoc, val: u32) {
    match loc {
        RmLoc::Reg(r) => cpu.set_reg32(r as usize, val),
        RmLoc::Mem { seg, offset } => cpu.mem_write_u32(bus, seg, offset, val),
    }
}

