//! ALU, shift/rotate, and BCD flag helpers for Intel 80386.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use crate::{Cpu, FLAG_AF, FLAG_CF, FLAG_OF, FLAG_PF, FLAG_SF, FLAG_ZF};

/// Combined SZP flag lookup table for low 8 bits (PF always valid; ZF/SF exact for 8-bit).
#[cfg_attr(target_arch = "xtensa", link_section = ".data")]
static SZP8_LUT: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut f = 0u8;
        if i == 0 {
            f |= FLAG_ZF as u8;
        }
        if (i & 0x80) != 0 {
            f |= FLAG_SF as u8;
        }
        if (i.count_ones() & 1) == 0 {
            f |= FLAG_PF as u8;
        }
        t[i] = f;
        i += 1;
    }
    t
};

const ARITH_MASK: u32 = FLAG_CF | FLAG_PF | FLAG_AF | FLAG_ZF | FLAG_SF | FLAG_OF;
const INCDEC_MASK: u32 = FLAG_PF | FLAG_AF | FLAG_ZF | FLAG_SF | FLAG_OF;
const SZP_MASK: u32 = FLAG_PF | FLAG_ZF | FLAG_SF;

/// `FLAG_PF` when the low byte of `res` has even parity, else 0.
#[inline(always)]
pub fn pack_parity(res: u32) -> u32 {
    (SZP8_LUT[(res & 0xFF) as usize] as u32) & FLAG_PF
}

#[inline(always)]
fn szp_bits(res: u32, sign_bit: u32) -> u32 {
    let mut f = (SZP8_LUT[(res & 0xFF) as usize] & (FLAG_PF as u8)) as u32;
    if res == 0 {
        f |= FLAG_ZF;
    }
    if (res & sign_bit) != 0 {
        f |= FLAG_SF;
    }
    f
}

#[inline(always)]
fn set_szp(cpu: &mut Cpu, res: u32, sign_bit: u32) {
    cpu.eflags = (cpu.eflags & !SZP_MASK) | szp_bits(res, sign_bit);
}

#[inline(always)]
pub fn alu_logic8(cpu: &mut Cpu, res: u8) {
    cpu.eflags = (cpu.eflags & !ARITH_MASK) | (SZP8_LUT[res as usize] as u32);
}

#[inline(always)]
pub fn alu_logic(cpu: &mut Cpu, res: u32, sign_bit: u32) {
    cpu.eflags = (cpu.eflags & !ARITH_MASK) | szp_bits(res, sign_bit);
}

#[inline(always)]
pub fn alu_add8(cpu: &mut Cpu, a: u8, b: u8) -> u8 {
    let r = (a as u16) + (b as u16);
    let res = r as u8;
    let cf = ((r >> 8) & 1) as u32;
    let af = ((a ^ b ^ res) & 0x10) as u32;
    let of = ((((a ^ res) & (b ^ res)) & 0x80) as u32) << 4;
    let f = (SZP8_LUT[res as usize] as u32) | cf | af | of;
    cpu.eflags = (cpu.eflags & !ARITH_MASK) | f;
    res
}

#[inline(always)]
pub fn alu_add16(cpu: &mut Cpu, a: u16, b: u16) -> u16 {
    let r = (a as u32) + (b as u32);
    let res = r as u16;
    let cf = (r >> 16) & 1;
    let af = ((a ^ b ^ res) & 0x10) as u32;
    let of = ((((a ^ res) & (b ^ res)) & 0x8000) as u32) >> 4;
    let sf = ((res as u32) >> 8) & FLAG_SF;
    let zf = if res == 0 { FLAG_ZF } else { 0 };
    let pf = (SZP8_LUT[(res & 0xFF) as usize] & (FLAG_PF as u8)) as u32;
    cpu.eflags = (cpu.eflags & !ARITH_MASK) | cf | pf | af | zf | sf | of;
    res
}

#[inline(always)]
pub fn alu_add32(cpu: &mut Cpu, a: u32, b: u32) -> u32 {
    let (res, carry) = a.overflowing_add(b);
    let cf = carry as u32;
    let af = (a ^ b ^ res) & FLAG_AF;
    let of = (((a ^ res) & (b ^ res)) >> 20) & FLAG_OF;
    let sf = (res >> 24) & FLAG_SF;
    let zf = if res == 0 { FLAG_ZF } else { 0 };
    let pf = (SZP8_LUT[(res & 0xFF) as usize] & (FLAG_PF as u8)) as u32;
    cpu.eflags = (cpu.eflags & !ARITH_MASK) | cf | pf | af | zf | sf | of;
    res
}

#[inline(always)]
pub fn alu_adc8(cpu: &mut Cpu, a: u8, b: u8) -> u8 {
    let c = cpu.eflags & FLAG_CF;
    let r = (a as u16) + (b as u16) + (c as u16);
    let res = r as u8;
    let cf = ((r >> 8) & 1) as u32;
    let af = ((a ^ b ^ res) & 0x10) as u32;
    let of = ((((a ^ res) & (b ^ res)) & 0x80) as u32) << 4;
    let f = (SZP8_LUT[res as usize] as u32) | cf | af | of;
    cpu.eflags = (cpu.eflags & !ARITH_MASK) | f;
    res
}

#[inline(always)]
pub fn alu_adc16(cpu: &mut Cpu, a: u16, b: u16) -> u16 {
    let c = cpu.eflags & FLAG_CF;
    let r = (a as u32) + (b as u32) + c;
    let res = r as u16;
    let cf = (r >> 16) & 1;
    let af = ((a ^ b ^ res) & 0x10) as u32;
    let of = ((((a ^ res) & (b ^ res)) & 0x8000) as u32) >> 4;
    let sf = ((res as u32) >> 8) & FLAG_SF;
    let zf = if res == 0 { FLAG_ZF } else { 0 };
    let pf = (SZP8_LUT[(res & 0xFF) as usize] & (FLAG_PF as u8)) as u32;
    cpu.eflags = (cpu.eflags & !ARITH_MASK) | cf | pf | af | zf | sf | of;
    res
}

#[inline(always)]
pub fn alu_adc32(cpu: &mut Cpu, a: u32, b: u32) -> u32 {
    let c = cpu.eflags & FLAG_CF;
    let (s1, c1) = a.overflowing_add(b);
    let (res, c2) = s1.overflowing_add(c);
    let cf = (c1 | c2) as u32;
    let af = (a ^ b ^ res) & FLAG_AF;
    let of = (((a ^ res) & (b ^ res)) >> 20) & FLAG_OF;
    let sf = (res >> 24) & FLAG_SF;
    let zf = if res == 0 { FLAG_ZF } else { 0 };
    let pf = (SZP8_LUT[(res & 0xFF) as usize] & (FLAG_PF as u8)) as u32;
    cpu.eflags = (cpu.eflags & !ARITH_MASK) | cf | pf | af | zf | sf | of;
    res
}

#[inline(always)]
pub fn alu_sub8(cpu: &mut Cpu, a: u8, b: u8) -> u8 {
    let res = a.wrapping_sub(b);
    let cf = (a < b) as u32;
    let af = ((a ^ b ^ res) & 0x10) as u32;
    let of = ((((a ^ b) & (a ^ res)) & 0x80) as u32) << 4;
    let f = (SZP8_LUT[res as usize] as u32) | cf | af | of;
    cpu.eflags = (cpu.eflags & !ARITH_MASK) | f;
    res
}

#[inline(always)]
pub fn alu_sub16(cpu: &mut Cpu, a: u16, b: u16) -> u16 {
    let res = a.wrapping_sub(b);
    let cf = (a < b) as u32;
    let af = ((a ^ b ^ res) & 0x10) as u32;
    let of = ((((a ^ b) & (a ^ res)) & 0x8000) as u32) >> 4;
    let sf = ((res as u32) >> 8) & FLAG_SF;
    let zf = if res == 0 { FLAG_ZF } else { 0 };
    let pf = (SZP8_LUT[(res & 0xFF) as usize] & (FLAG_PF as u8)) as u32;
    cpu.eflags = (cpu.eflags & !ARITH_MASK) | cf | pf | af | zf | sf | of;
    res
}

#[inline(always)]
pub fn alu_sub32(cpu: &mut Cpu, a: u32, b: u32) -> u32 {
    let res = a.wrapping_sub(b);
    let cf = (a < b) as u32;
    let af = (a ^ b ^ res) & FLAG_AF;
    let of = (((a ^ b) & (a ^ res)) >> 20) & FLAG_OF;
    let sf = (res >> 24) & FLAG_SF;
    let zf = if res == 0 { FLAG_ZF } else { 0 };
    let pf = (SZP8_LUT[(res & 0xFF) as usize] & (FLAG_PF as u8)) as u32;
    cpu.eflags = (cpu.eflags & !ARITH_MASK) | cf | pf | af | zf | sf | of;
    res
}

#[inline(always)]
pub fn alu_sbb8(cpu: &mut Cpu, a: u8, b: u8) -> u8 {
    let c = cpu.eflags & FLAG_CF;
    let r = (a as u16).wrapping_sub((b as u16) + (c as u16));
    let res = r as u8;
    let cf = ((a as u16) < (b as u16) + (c as u16)) as u32;
    let af = ((a ^ b ^ res) & 0x10) as u32;
    let of = ((((a ^ b) & (a ^ res)) & 0x80) as u32) << 4;
    let f = (SZP8_LUT[res as usize] as u32) | cf | af | of;
    cpu.eflags = (cpu.eflags & !ARITH_MASK) | f;
    res
}

#[inline(always)]
pub fn alu_sbb16(cpu: &mut Cpu, a: u16, b: u16) -> u16 {
    let c = cpu.eflags & FLAG_CF;
    let r = (a as u32).wrapping_sub((b as u32) + c);
    let res = r as u16;
    let cf = ((a as u32) < (b as u32) + c) as u32;
    let af = ((a ^ b ^ res) & 0x10) as u32;
    let of = ((((a ^ b) & (a ^ res)) & 0x8000) as u32) >> 4;
    let sf = ((res as u32) >> 8) & FLAG_SF;
    let zf = if res == 0 { FLAG_ZF } else { 0 };
    let pf = (SZP8_LUT[(res & 0xFF) as usize] & (FLAG_PF as u8)) as u32;
    cpu.eflags = (cpu.eflags & !ARITH_MASK) | cf | pf | af | zf | sf | of;
    res
}

#[inline(always)]
pub fn alu_sbb32(cpu: &mut Cpu, a: u32, b: u32) -> u32 {
    let c = cpu.eflags & FLAG_CF;
    let (s1, b1) = a.overflowing_sub(b);
    let (res, b2) = s1.overflowing_sub(c);
    let cf = (b1 | b2) as u32;
    let af = (a ^ b ^ res) & FLAG_AF;
    let of = (((a ^ b) & (a ^ res)) >> 20) & FLAG_OF;
    let sf = (res >> 24) & FLAG_SF;
    let zf = if res == 0 { FLAG_ZF } else { 0 };
    let pf = (SZP8_LUT[(res & 0xFF) as usize] & (FLAG_PF as u8)) as u32;
    cpu.eflags = (cpu.eflags & !ARITH_MASK) | cf | pf | af | zf | sf | of;
    res
}

/// INC preserves CF.
#[inline(always)]
pub fn alu_inc8(cpu: &mut Cpu, a: u8) -> u8 {
    let res = a.wrapping_add(1);
    let af = if (res & 0x0F) == 0 { FLAG_AF } else { 0 };
    let of = if a == 0x7F { FLAG_OF } else { 0 };
    let f = (SZP8_LUT[res as usize] as u32) | af | of;
    cpu.eflags = (cpu.eflags & !INCDEC_MASK) | f;
    res
}

#[inline(always)]
pub fn alu_inc16(cpu: &mut Cpu, a: u16) -> u16 {
    let res = a.wrapping_add(1);
    let af = if (res & 0x0F) == 0 { FLAG_AF } else { 0 };
    let of = if a == 0x7FFF { FLAG_OF } else { 0 };
    let sf = ((res as u32) >> 8) & FLAG_SF;
    let zf = if res == 0 { FLAG_ZF } else { 0 };
    let pf = (SZP8_LUT[(res & 0xFF) as usize] & (FLAG_PF as u8)) as u32;
    cpu.eflags = (cpu.eflags & !INCDEC_MASK) | pf | af | zf | sf | of;
    res
}

#[inline(always)]
pub fn alu_inc32(cpu: &mut Cpu, a: u32) -> u32 {
    let res = a.wrapping_add(1);
    let af = if (res & 0x0F) == 0 { FLAG_AF } else { 0 };
    let of = if a == 0x7FFF_FFFF { FLAG_OF } else { 0 };
    let sf = (res >> 24) & FLAG_SF;
    let zf = if res == 0 { FLAG_ZF } else { 0 };
    let pf = (SZP8_LUT[(res & 0xFF) as usize] & (FLAG_PF as u8)) as u32;
    cpu.eflags = (cpu.eflags & !INCDEC_MASK) | pf | af | zf | sf | of;
    res
}

/// DEC preserves CF.
#[inline(always)]
pub fn alu_dec8(cpu: &mut Cpu, a: u8) -> u8 {
    let res = a.wrapping_sub(1);
    let af = if (a & 0x0F) == 0 { FLAG_AF } else { 0 };
    let of = if a == 0x80 { FLAG_OF } else { 0 };
    let f = (SZP8_LUT[res as usize] as u32) | af | of;
    cpu.eflags = (cpu.eflags & !INCDEC_MASK) | f;
    res
}

#[inline(always)]
pub fn alu_dec16(cpu: &mut Cpu, a: u16) -> u16 {
    let res = a.wrapping_sub(1);
    let af = if (a & 0x0F) == 0 { FLAG_AF } else { 0 };
    let of = if a == 0x8000 { FLAG_OF } else { 0 };
    let sf = ((res as u32) >> 8) & FLAG_SF;
    let zf = if res == 0 { FLAG_ZF } else { 0 };
    let pf = (SZP8_LUT[(res & 0xFF) as usize] & (FLAG_PF as u8)) as u32;
    cpu.eflags = (cpu.eflags & !INCDEC_MASK) | pf | af | zf | sf | of;
    res
}

#[inline(always)]
pub fn alu_dec32(cpu: &mut Cpu, a: u32) -> u32 {
    let res = a.wrapping_sub(1);
    let af = if (a & 0x0F) == 0 { FLAG_AF } else { 0 };
    let of = if a == 0x8000_0000 { FLAG_OF } else { 0 };
    let sf = (res >> 24) & FLAG_SF;
    let zf = if res == 0 { FLAG_ZF } else { 0 };
    let pf = (SZP8_LUT[(res & 0xFF) as usize] & (FLAG_PF as u8)) as u32;
    cpu.eflags = (cpu.eflags & !INCDEC_MASK) | pf | af | zf | sf | of;
    res
}

#[inline(always)]
pub fn alu_neg8(cpu: &mut Cpu, a: u8) -> u8 {
    alu_sub8(cpu, 0, a)
}

#[inline(always)]
pub fn alu_neg16(cpu: &mut Cpu, a: u16) -> u16 {
    alu_sub16(cpu, 0, a)
}

#[inline(always)]
pub fn alu_neg32(cpu: &mut Cpu, a: u32) -> u32 {
    alu_sub32(cpu, 0, a)
}

// ---- Shifts & Rotates (Intel 80386 count masking: `& 0x1F`) ----

#[inline(always)]
pub fn shift32_shl(cpu: &mut Cpu, val: u32, raw_count: u8) -> u32 {
    let count = (raw_count & 0x1F) as u32;
    if count == 0 {
        return val;
    }
    let res = val << count;
    let cf = (val >> (32 - count)) & 1;
    let pf = (SZP8_LUT[(res & 0xFF) as usize] & (FLAG_PF as u8)) as u32;
    let zf = if res == 0 { FLAG_ZF } else { 0 };
    let sf = (res >> 24) & FLAG_SF;
    let mut clear = SZP_MASK | FLAG_CF;
    let mut set = pf | zf | sf | cf;
    if count == 1 {
        clear |= FLAG_OF;
        let msb = res >> 31;
        set |= (msb ^ cf) << 11;
    }
    cpu.eflags = (cpu.eflags & !clear) | set;
    res
}

#[inline(always)]
pub fn shift32_shr(cpu: &mut Cpu, val: u32, raw_count: u8) -> u32 {
    let count = (raw_count & 0x1F) as u32;
    if count == 0 {
        return val;
    }
    let res = val >> count;
    let cf = (val >> (count - 1)) & 1;
    let pf = (SZP8_LUT[(res & 0xFF) as usize] & (FLAG_PF as u8)) as u32;
    let zf = if res == 0 { FLAG_ZF } else { 0 };
    let sf = (res >> 24) & FLAG_SF;
    let mut clear = SZP_MASK | FLAG_CF;
    let mut set = pf | zf | sf | cf;
    if count == 1 {
        clear |= FLAG_OF;
        if (val & 0x8000_0000) != 0 {
            set |= FLAG_OF;
        }
    }
    cpu.eflags = (cpu.eflags & !clear) | set;
    res
}

#[inline(always)]
pub fn shift32_sar(cpu: &mut Cpu, val: u32, raw_count: u8) -> u32 {
    let count = (raw_count & 0x1F) as u32;
    if count == 0 {
        return val;
    }
    let signed = val as i32;
    let cf = ((signed >> (count - 1)) & 1) as u32;
    let res = (signed >> count) as u32;
    let pf = (SZP8_LUT[(res & 0xFF) as usize] & (FLAG_PF as u8)) as u32;
    let zf = if res == 0 { FLAG_ZF } else { 0 };
    let sf = (res >> 24) & FLAG_SF;
    let mut clear = SZP_MASK | FLAG_CF;
    if count == 1 {
        clear |= FLAG_OF;
    }
    cpu.eflags = (cpu.eflags & !clear) | pf | zf | sf | cf;
    res
}

#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
pub fn shift_shl(cpu: &mut Cpu, val: u32, raw_count: u8, width: u32) -> u32 {
    let count = (raw_count & 0x1F) as u32;
    if count == 0 {
        return val;
    }
    let mask = if width == 32 { u32::MAX } else { (1u32 << width) - 1 };
    let sign = 1u32 << (width - 1);
    let v = val & mask;
    let res = if count < width { (v << count) & mask } else { 0 };
    let cf = if count <= width {
        (v >> (width - count)) & 1
    } else {
        0
    };
    let mut clear = SZP_MASK | FLAG_CF;
    let mut set = szp_bits(res, sign) | cf;
    if count == 1 {
        clear |= FLAG_OF;
        let msb = ((res & sign) != 0) as u32;
        set |= (msb ^ cf) << 11;
    }
    cpu.eflags = (cpu.eflags & !clear) | set;
    res
}

#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
pub fn shift_shr(cpu: &mut Cpu, val: u32, raw_count: u8, width: u32) -> u32 {
    let count = (raw_count & 0x1F) as u32;
    if count == 0 {
        return val;
    }
    let mask = if width == 32 { u32::MAX } else { (1u32 << width) - 1 };
    let sign = 1u32 << (width - 1);
    let v = val & mask;
    let res = if count < width { v >> count } else { 0 };
    let cf = if count <= width {
        (v >> (count - 1)) & 1
    } else {
        0
    };
    let mut clear = SZP_MASK | FLAG_CF;
    let mut set = szp_bits(res, sign) | cf;
    if count == 1 {
        clear |= FLAG_OF;
        if (v & sign) != 0 {
            set |= FLAG_OF;
        }
    }
    cpu.eflags = (cpu.eflags & !clear) | set;
    res
}

#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
pub fn shift_sar(cpu: &mut Cpu, val: u32, raw_count: u8, width: u32) -> u32 {
    let count = (raw_count & 0x1F) as u32;
    if count == 0 {
        return val;
    }
    let mask = if width == 32 { u32::MAX } else { (1u32 << width) - 1 };
    let sign = 1u32 << (width - 1);
    let signed = match width {
        8 => (val as i8) as i32,
        16 => (val as i16) as i32,
        _ => val as i32,
    };
    let (res, cf) = if count < width {
        let cf = ((signed >> (count - 1)) & 1) as u32;
        let r = ((signed >> count) as u32) & mask;
        (r, cf)
    } else if signed < 0 {
        (mask, 1)
    } else {
        (0, 0)
    };
    let mut clear = SZP_MASK | FLAG_CF;
    let set = szp_bits(res, sign) | cf;
    if count == 1 {
        clear |= FLAG_OF;
    }
    cpu.eflags = (cpu.eflags & !clear) | set;
    res
}

pub fn rot_rol(cpu: &mut Cpu, val: u32, raw_count: u8, width: u32) -> u32 {
    let count = (raw_count & 0x1F) as u32;
    if count == 0 {
        return val;
    }
    let mask = if width == 32 { u32::MAX } else { (1u32 << width) - 1 };
    let sign = 1u32 << (width - 1);
    let v = val & mask;
    let c = count % width;
    let res = if c == 0 {
        v
    } else {
        ((v << c) | (v >> (width - c))) & mask
    };
    let cf = (res & 1) != 0;
    cpu.set_flag(FLAG_CF, cf);
    if count == 1 {
        cpu.set_flag(FLAG_OF, ((res & sign) != 0) ^ cf);
    }
    res
}

pub fn rot_ror(cpu: &mut Cpu, val: u32, raw_count: u8, width: u32) -> u32 {
    let count = (raw_count & 0x1F) as u32;
    if count == 0 {
        return val;
    }
    let mask = if width == 32 { u32::MAX } else { (1u32 << width) - 1 };
    let sign = 1u32 << (width - 1);
    let v = val & mask;
    let c = count % width;
    let res = if c == 0 {
        v
    } else {
        ((v >> c) | (v << (width - c))) & mask
    };
    let cf = (res & sign) != 0;
    cpu.set_flag(FLAG_CF, cf);
    if count == 1 {
        let next_msb = (res & (sign >> 1)) != 0;
        cpu.set_flag(FLAG_OF, cf ^ next_msb);
    }
    res
}

pub fn rot_rcl(cpu: &mut Cpu, val: u32, raw_count: u8, width: u32) -> u32 {
    let masked = (raw_count & 0x1F) as u32;
    let c = match width {
        8 => masked % 9,
        16 => masked % 17,
        _ => masked,
    };
    if c == 0 {
        return val;
    }
    let mask = if width == 32 { u32::MAX } else { (1u32 << width) - 1 };
    let sign = 1u32 << (width - 1);
    let mut v = val & mask;
    let mut cf = cpu.flag(FLAG_CF);
    for _ in 0..c {
        let new_cf = (v & sign) != 0;
        v = ((v << 1) | (cf as u32)) & mask;
        cf = new_cf;
    }
    cpu.set_flag(FLAG_CF, cf);
    if masked == 1 {
        cpu.set_flag(FLAG_OF, ((v & sign) != 0) ^ cf);
    }
    v
}

pub fn rot_rcr(cpu: &mut Cpu, val: u32, raw_count: u8, width: u32) -> u32 {
    let masked = (raw_count & 0x1F) as u32;
    let c = match width {
        8 => masked % 9,
        16 => masked % 17,
        _ => masked,
    };
    if c == 0 {
        return val;
    }
    let mask = if width == 32 { u32::MAX } else { (1u32 << width) - 1 };
    let sign = 1u32 << (width - 1);
    let mut v = val & mask;
    let mut cf = cpu.flag(FLAG_CF);
    if masked == 1 {
        cpu.set_flag(FLAG_OF, ((v & sign) != 0) ^ cf);
    }
    for _ in 0..c {
        let new_cf = (v & 1) != 0;
        v = (v >> 1) | (if cf { sign } else { 0 });
        cf = new_cf;
    }
    cpu.set_flag(FLAG_CF, cf);
    v
}

pub fn shift_shld(cpu: &mut Cpu, dst: u32, src: u32, raw_count: u8, width: u32) -> u32 {
    let count = (raw_count & 0x1F) as u32;
    if count == 0 {
        return dst;
    }
    let mask = if width == 32 { u32::MAX } else { (1u32 << width) - 1 };
    let sign = 1u32 << (width - 1);
    let d = dst & mask;
    let s = src & mask;
    // On 386, if count > width (only possible for width=16 with count=17..31),
    // result is undefined per Intel manual; shift cleanly using 64-bit math.
    let cf = if count <= width {
        ((d >> (width - count)) & 1) != 0
    } else {
        ((s >> (width * 2 - count)) & 1) != 0
    };
    let res = if count < width {
        ((d << count) | (s >> (width - count))) & mask
    } else if count == width {
        s
    } else {
        (s << (count - width)) & mask
    };
    cpu.set_flag(FLAG_CF, cf);
    if count == 1 {
        cpu.set_flag(FLAG_OF, ((res ^ d) & sign) != 0);
    }
    set_szp(cpu, res, sign);
    res
}

pub fn shift_shrd(cpu: &mut Cpu, dst: u32, src: u32, raw_count: u8, width: u32) -> u32 {
    let count = (raw_count & 0x1F) as u32;
    if count == 0 {
        return dst;
    }
    let mask = if width == 32 { u32::MAX } else { (1u32 << width) - 1 };
    let sign = 1u32 << (width - 1);
    let d = dst & mask;
    let s = src & mask;
    let cf = if count <= width {
        ((d >> (count - 1)) & 1) != 0
    } else {
        ((s >> (count - width - 1)) & 1) != 0
    };
    let res = if count < width {
        ((d >> count) | (s << (width - count))) & mask
    } else if count == width {
        s
    } else {
        (s >> (count - width)) & mask
    };
    cpu.set_flag(FLAG_CF, cf);
    if count == 1 {
        cpu.set_flag(FLAG_OF, ((res ^ d) & sign) != 0);
    }
    set_szp(cpu, res, sign);
    res
}

// ---- BCD Adjustments ----

pub fn bcd_daa(cpu: &mut Cpu) {
    let old_al = cpu.al();
    let old_cf = cpu.flag(FLAG_CF);
    let old_af = cpu.flag(FLAG_AF);
    let mut al = old_al;
    let mut cf = false;

    if (old_al & 0x0F) > 9 || old_af {
        let sum = (al as u16) + 6;
        al = sum as u8;
        cf = old_cf || sum > 0xFF;
        cpu.set_flag(FLAG_AF, true);
    } else {
        cpu.set_flag(FLAG_AF, false);
    }

    if old_al > 0x99 || old_cf {
        al = al.wrapping_add(0x60);
        cf = true;
    }

    cpu.set_al(al);
    cpu.set_flag(FLAG_CF, cf);
    set_szp(cpu, al as u32, 0x80);
}

pub fn bcd_das(cpu: &mut Cpu) {
    let old_al = cpu.al();
    let old_cf = cpu.flag(FLAG_CF);
    let old_af = cpu.flag(FLAG_AF);
    let mut al = old_al;
    let mut cf = false;

    if (old_al & 0x0F) > 9 || old_af {
        let borrow = al < 6;
        al = al.wrapping_sub(6);
        cf = old_cf || borrow;
        cpu.set_flag(FLAG_AF, true);
    } else {
        cpu.set_flag(FLAG_AF, false);
    }

    if old_al > 0x99 || old_cf {
        al = al.wrapping_sub(0x60);
        cf = true;
    }

    cpu.set_al(al);
    cpu.set_flag(FLAG_CF, cf);
    set_szp(cpu, al as u32, 0x80);
}

pub fn bcd_aaa(cpu: &mut Cpu) {
    let mut al = cpu.al();
    let mut ah = cpu.ah();
    if (al & 0x0F) > 9 || cpu.flag(FLAG_AF) {
        al = al.wrapping_add(6);
        ah = ah.wrapping_add(1);
        cpu.set_flag(FLAG_AF, true);
        cpu.set_flag(FLAG_CF, true);
    } else {
        cpu.set_flag(FLAG_AF, false);
        cpu.set_flag(FLAG_CF, false);
    }
    cpu.set_al(al & 0x0F);
    cpu.set_ah(ah);
}

pub fn bcd_aas(cpu: &mut Cpu) {
    let mut al = cpu.al();
    let mut ah = cpu.ah();
    if (al & 0x0F) > 9 || cpu.flag(FLAG_AF) {
        al = al.wrapping_sub(6);
        ah = ah.wrapping_sub(1);
        cpu.set_flag(FLAG_AF, true);
        cpu.set_flag(FLAG_CF, true);
    } else {
        cpu.set_flag(FLAG_AF, false);
        cpu.set_flag(FLAG_CF, false);
    }
    cpu.set_al(al & 0x0F);
    cpu.set_ah(ah);
}

pub fn bcd_aam(cpu: &mut Cpu, base: u8) -> bool {
    if base == 0 {
        return false; // Caller raises #DE
    }
    let al = cpu.al();
    let ah = al / base;
    let rem = al % base;
    cpu.set_ah(ah);
    cpu.set_al(rem);
    set_szp(cpu, rem as u32, 0x80);
    true
}

pub fn bcd_aad(cpu: &mut Cpu, base: u8) {
    let al = cpu.al();
    let ah = cpu.ah();
    let res = al.wrapping_add(ah.wrapping_mul(base));
    cpu.set_al(res);
    cpu.set_ah(0);
    set_szp(cpu, res as u32, 0x80);
}
