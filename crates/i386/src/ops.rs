//! Intel 80386 instruction decoder & executor (real mode + 32-bit prefixes & 0Fh extensions).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use crate::flags::*;
use crate::mmu::{self, CpuFault};
use crate::modrm::{
    decode_mem_ea, decode_mem_ea_fast, decode_modrm, decode_modrm_fast, decode_modrm_mem,
    read_rm16, read_rm32, read_rm8, write_rm16, write_rm32, write_rm8, RmLoc,
};
use crate::pm;
use crate::{
    Bus, Cpu, CS, DS, EAX, EBP, EBX, ECX, EDI, EDX, ES, ESI, ESP, FLAG_AF, FLAG_CF, FLAG_DF,
    FLAG_IF, FLAG_OF, FLAG_PF, FLAG_SF, FLAG_ZF, FS, GS, SS, VEC_BP, VEC_BR, VEC_DE, VEC_GP,
    VEC_NM, VEC_OF, VEC_UD,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum RepMode {
    None,
    RepZ,  // F3 (REP / REPE / REPZ)
    RepNZ, // F2 (REPNE / REPNZ)
}

#[inline(always)]
fn read_op_u(cpu: &mut Cpu, bus: &mut impl Bus, loc: RmLoc, op32: bool) -> u32 {
    if op32 {
        read_rm32(cpu, bus, loc)
    } else {
        read_rm16(cpu, bus, loc) as u32
    }
}

#[inline(always)]
fn write_op_u(cpu: &mut Cpu, bus: &mut impl Bus, loc: RmLoc, val: u32, op32: bool) {
    if op32 {
        write_rm32(cpu, bus, loc, val);
    } else {
        write_rm16(cpu, bus, loc, val as u16);
    }
}

#[inline(always)]
fn read_reg_u(cpu: &Cpu, idx: usize, op32: bool) -> u32 {
    if op32 {
        cpu.reg32(idx)
    } else {
        cpu.reg16(idx) as u32
    }
}

#[inline(always)]
fn write_reg_u(cpu: &mut Cpu, idx: usize, val: u32, op32: bool) {
    if op32 {
        cpu.set_reg32(idx, val);
    } else {
        cpu.set_reg16(idx, val as u16);
    }
}

#[inline(always)]
fn fetch_imm_u(cpu: &mut Cpu, bus: &mut impl Bus, op32: bool) -> u32 {
    if op32 {
        cpu.fetch_u32(bus)
    } else {
        cpu.fetch_u16(bus) as u32
    }
}

#[inline(always)]
fn fetch_moffs(cpu: &mut Cpu, bus: &mut impl Bus, addr32: bool) -> u32 {
    if addr32 {
        cpu.fetch_u32(bus)
    } else {
        cpu.fetch_u16(bus) as u32
    }
}

#[inline(always)]
fn push_op(cpu: &mut Cpu, bus: &mut impl Bus, val: u32, op32: bool) {
    if op32 {
        cpu.push32(bus, val);
    } else {
        cpu.push16(bus, val as u16);
    }
}

#[inline(always)]
fn pop_op(cpu: &mut Cpu, bus: &mut impl Bus, op32: bool) -> u32 {
    if op32 {
        cpu.pop32(bus)
    } else {
        cpu.pop16(bus) as u32
    }
}

#[inline(always)]
fn set_eip_rel(cpu: &mut Cpu, rel: i32, op32: bool) {
    let target = cpu.eip.wrapping_add(rel as u32);
    cpu.eip = if op32 || cpu.segs[CS].d_b { target } else { target & 0xFFFF };
}

#[inline(always)]
fn alu_op8(cpu: &mut Cpu, op: u8, a: u8, b: u8) -> (u8, bool) {
    match op & 7 {
        0 => (alu_add8(cpu, a, b), true),
        1 => {
            let r = a | b;
            alu_logic8(cpu, r);
            (r, true)
        }
        2 => (alu_adc8(cpu, a, b), true),
        3 => (alu_sbb8(cpu, a, b), true),
        4 => {
            let r = a & b;
            alu_logic8(cpu, r);
            (r, true)
        }
        5 => (alu_sub8(cpu, a, b), true),
        6 => {
            let r = a ^ b;
            alu_logic8(cpu, r);
            (r, true)
        }
        _ => {
            let _ = alu_sub8(cpu, a, b);
            (a, false)
        }
    }
}

#[inline(always)]
fn alu_op_u(cpu: &mut Cpu, op: u8, a: u32, b: u32, op32: bool) -> (u32, bool) {
    if op32 {
        match op & 7 {
            0 => (alu_add32(cpu, a, b), true),
            1 => {
                let r = a | b;
                alu_logic(cpu, r, 0x8000_0000);
                (r, true)
            }
            2 => (alu_adc32(cpu, a, b), true),
            3 => (alu_sbb32(cpu, a, b), true),
            4 => {
                let r = a & b;
                alu_logic(cpu, r, 0x8000_0000);
                (r, true)
            }
            5 => (alu_sub32(cpu, a, b), true),
            6 => {
                let r = a ^ b;
                alu_logic(cpu, r, 0x8000_0000);
                (r, true)
            }
            _ => {
                let _ = alu_sub32(cpu, a, b);
                (a, false)
            }
        }
    } else {
        let a16 = a as u16;
        let b16 = b as u16;
        match op & 7 {
            0 => (alu_add16(cpu, a16, b16) as u32, true),
            1 => {
                let r = a16 | b16;
                alu_logic(cpu, r as u32, 0x8000);
                (r as u32, true)
            }
            2 => (alu_adc16(cpu, a16, b16) as u32, true),
            3 => (alu_sbb16(cpu, a16, b16) as u32, true),
            4 => {
                let r = a16 & b16;
                alu_logic(cpu, r as u32, 0x8000);
                (r as u32, true)
            }
            5 => (alu_sub16(cpu, a16, b16) as u32, true),
            6 => {
                let r = a16 ^ b16;
                alu_logic(cpu, r as u32, 0x8000);
                (r as u32, true)
            }
            _ => {
                let _ = alu_sub16(cpu, a16, b16);
                (a16 as u32, false)
            }
        }
    }
}

#[inline(always)]
fn shift_op(cpu: &mut Cpu, op: u8, val: u32, count: u8, width: u32) -> u32 {
    match op & 7 {
        0 => rot_rol(cpu, val, count, width),
        1 => rot_ror(cpu, val, count, width),
        2 => rot_rcl(cpu, val, count, width),
        3 => rot_rcr(cpu, val, count, width),
        4 | 6 => shift_shl(cpu, val, count, width), // 6 is undocumented SAL alias
        5 => shift_shr(cpu, val, count, width),
        _ => shift_sar(cpu, val, count, width),
    }
}

#[inline(always)]
fn inc_idx(cpu: &mut Cpu, idx: usize, delta: i32, addr32: bool) {
    if addr32 {
        cpu.regs[idx] = cpu.regs[idx].wrapping_add(delta as u32);
    } else {
        let v = cpu.reg16(idx).wrapping_add(delta as u16);
        cpu.set_reg16(idx, v);
    }
}

#[inline(always)]
fn get_idx(cpu: &Cpu, idx: usize, addr32: bool) -> u32 {
    if addr32 { cpu.regs[idx] } else { cpu.reg16(idx) as u32 }
}

#[inline(always)]
fn step_counter(cpu: &mut Cpu, addr32: bool) -> bool {
    if addr32 {
        if cpu.regs[ECX] == 0 {
            return false;
        }
        cpu.regs[ECX] = cpu.regs[ECX].wrapping_sub(1);
        true
    } else {
        let cx = cpu.cx();
        if cx == 0 {
            return false;
        }
        cpu.set_cx(cx.wrapping_sub(1));
        true
    }
}

#[inline(always)]
fn check_counter_nonzero(cpu: &Cpu, addr32: bool) -> bool {
    get_idx(cpu, ECX, addr32) != 0
}

fn mul_unsigned(cpu: &mut Cpu, a: u32, b: u32, op32: bool) {
    if op32 {
        let prod = (a as u64) * (b as u64);
        let lo = prod as u32;
        let hi = (prod >> 32) as u32;
        cpu.set_eax(lo);
        cpu.set_edx(hi);
        let ov = hi != 0;
        cpu.set_flag(FLAG_CF, ov);
        cpu.set_flag(FLAG_OF, ov);
    } else {
        let prod = (a as u16 as u32) * (b as u16 as u32);
        let lo = prod as u16;
        let hi = (prod >> 16) as u16;
        cpu.set_ax(lo);
        cpu.set_dx(hi);
        let ov = hi != 0;
        cpu.set_flag(FLAG_CF, ov);
        cpu.set_flag(FLAG_OF, ov);
    }
}

fn imul_wide(cpu: &mut Cpu, a: u32, b: u32, op32: bool) {
    if op32 {
        let prod = (a as i32 as i64) * (b as i32 as i64);
        let lo = prod as u32;
        let hi = (prod >> 32) as u32;
        cpu.set_eax(lo);
        cpu.set_edx(hi);
        let ov = prod != (lo as i32 as i64);
        cpu.set_flag(FLAG_CF, ov);
        cpu.set_flag(FLAG_OF, ov);
    } else {
        let prod = (a as i16 as i32) * (b as i16 as i32);
        let lo = prod as u16;
        let hi = (prod >> 16) as u16;
        cpu.set_ax(lo);
        cpu.set_dx(hi);
        let ov = prod != (lo as i16 as i32);
        cpu.set_flag(FLAG_CF, ov);
        cpu.set_flag(FLAG_OF, ov);
    }
}

fn imul_trunc(cpu: &mut Cpu, a: u32, b: u32, op32: bool) -> u32 {
    if op32 {
        let prod = (a as i32 as i64) * (b as i32 as i64);
        let lo = prod as u32;
        let ov = prod != (lo as i32 as i64);
        cpu.set_flag(FLAG_CF, ov);
        cpu.set_flag(FLAG_OF, ov);
        lo
    } else {
        let prod = (a as i16 as i32) * (b as i16 as i32);
        let lo = prod as u16;
        let ov = prod != (lo as i16 as i32);
        cpu.set_flag(FLAG_CF, ov);
        cpu.set_flag(FLAG_OF, ov);
        lo as u32
    }
}

fn exec_bit_op(cpu: &mut Cpu, bus: &mut impl Bus, op: u8, loc: RmLoc, bit_index: i32, op32: bool, is_imm: bool) {
    let width = if op32 { 32 } else { 16 };
    match loc {
        RmLoc::Reg(r) => {
            let bit = (bit_index as u32) & (width - 1);
            let val = read_reg_u(cpu, r as usize, op32);
            let mask = 1u32 << bit;
            cpu.set_flag(FLAG_CF, (val & mask) != 0);
            let new_val = match op & 3 {
                0 => val,          // BT
                1 => val | mask,   // BTS
                2 => val & !mask,  // BTR
                _ => val ^ mask,   // BTC
            };
            if (op & 3) != 0 {
                write_reg_u(cpu, r as usize, new_val, op32);
            }
        }
        RmLoc::Mem { seg, offset } => {
            let (word_off, bit) = if is_imm {
                (offset, (bit_index as u32) & (width - 1))
            } else {
                // On 386+, register bit index for memory operand is signed.
                let byte_delta = bit_index.div_euclid(8);
                let bit_in_byte = bit_index.rem_euclid(8) as u32;
                (offset.wrapping_add(byte_delta as u32), bit_in_byte)
            };
            if is_imm {
                let val = read_op_u(cpu, bus, RmLoc::Mem { seg, offset: word_off }, op32);
                let mask = 1u32 << bit;
                cpu.set_flag(FLAG_CF, (val & mask) != 0);
                let new_val = match op & 3 {
                    0 => val,
                    1 => val | mask,
                    2 => val & !mask,
                    _ => val ^ mask,
                };
                if (op & 3) != 0 {
                    write_op_u(cpu, bus, RmLoc::Mem { seg, offset: word_off }, new_val, op32);
                }
            } else {
                let val = cpu.mem_read_u8(bus, seg, word_off);
                let mask = 1u8 << bit;
                cpu.set_flag(FLAG_CF, (val & mask) != 0);
                let new_val = match op & 3 {
                    0 => val,
                    1 => val | mask,
                    2 => val & !mask,
                    _ => val ^ mask,
                };
                if (op & 3) != 0 {
                    cpu.mem_write_u8(bus, seg, word_off, new_val);
                }
            }
        }
    }
}

#[cfg_attr(target_arch = "xtensa", link_section = ".data")]
static PREFIX_LUT: [u8; 256] = {
    let mut t = [0u8; 256];
    t[0x26] = 1;
    t[0x2E] = 1;
    t[0x36] = 1;
    t[0x3E] = 1;
    t[0x64] = 1;
    t[0x65] = 1;
    t[0x66] = 1;
    t[0x67] = 1;
    t[0xF0] = 1;
    t[0xF2] = 1;
    t[0xF3] = 1;
    t
};

#[cold]
#[inline(never)]
fn handle_pending_fault(cpu: &mut Cpu, bus: &mut impl Bus, start_eip: u32, start_esp: u32) {
    if let Some(fault) = cpu.take_fault() {
        #[cfg(feature = "profile")]
        if cpu.prof.enabled {
            cpu.prof.faults += 1;
        }
        cpu.eip = start_eip;
        cpu.regs[ESP] = start_esp;
        cpu.raise_fault(bus, fault, start_eip);
    }
}

#[inline(never)]
#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
pub fn exec_slice(cpu: &mut Cpu, bus: &mut impl Bus, slice_limit: u32) -> u32 {
    let mut slice_cycles: u32 = 0;
    while slice_cycles < slice_limit {
        if cpu.ctrl_word() != 0 {
            if cpu.halted {
                break;
            }
            let was_shadow = cpu.interrupt_shadow;
            cpu.interrupt_shadow = false;
            if cpu.irq_dirty && !was_shadow {
                cpu.irq_dirty = false;
                if cpu.flag(FLAG_IF) && bus.has_pending_irq() {
                    if let Some(vec) = bus.poll_irq() {
                        cpu.halted = false;
                        let ret = cpu.eip;
                        cpu.raise_exception(bus, vec, ret);
                        slice_cycles = slice_cycles.wrapping_add(16);
                        if bus.has_pending_irq() {
                            cpu.irq_dirty = true;
                        }
                        continue;
                    }
                }
            }
        }

        if cpu.segs[CS].d_b && cpu.ctrl_word() == 0 {
            slice_cycles = crate::fast::exec_fast32(cpu, slice_limit, slice_cycles);
            if slice_cycles >= slice_limit {
                break;
            }
        }

        let start_eip = cpu.eip;
        let start_esp = cpu.regs[ESP];
        let cyc: u32 = 'insn: {
            let mut seg_override: Option<usize> = None;
            let mut prefix_66 = false;
            let mut prefix_67 = false;
            let mut rep = RepMode::None;

            // Fast path: 90%+ of instructions have no prefix byte.
            let first = cpu.fetch_u8_inline(bus);
            let mut op = first;
            let mut got_op = true;
            if PREFIX_LUT[first as usize] != 0 {
                got_op = false;
                let mut b = first;
                for _ in 0..15 {
                    match b {
                        0x26 => seg_override = Some(ES),
                        0x2E => seg_override = Some(CS),
                        0x36 => seg_override = Some(SS),
                        0x3E => seg_override = Some(DS),
                        0x64 => seg_override = Some(FS),
                        0x65 => seg_override = Some(GS),
                        0x66 => prefix_66 = true,
                        0x67 => prefix_67 = true,
                        0xF0 => {} // LOCK (no-op on single-core emulator)
                        0xF2 => rep = RepMode::RepNZ,
                        0xF3 => rep = RepMode::RepZ,
                        _ => {
                            op = b;
                            got_op = true;
                            break;
                        }
                    }
                    b = cpu.fetch_u8_inline(bus);
                }
            }

            if !got_op {
                cpu.raise_exception(bus, VEC_UD, start_eip);
                break 'insn 12;
            }

    #[cfg(feature = "profile")]
    if cpu.prof.enabled {
        cpu.prof.insns += 1;
        cpu.prof.opcodes[op as usize] += 1;
    }

    let op32 = cpu.segs[CS].d_b ^ prefix_66;
    let addr32 = cpu.segs[CS].d_b ^ prefix_67;
    let src_seg = seg_override.unwrap_or(DS);

    match op {
        // ---- ALU 0x00..=0x3F ----
        0x00 | 0x08 | 0x10 | 0x18 | 0x20 | 0x28 | 0x30 | 0x38 => {
            let alu = op >> 3;
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let a = read_rm8(cpu, bus, m.loc);
            let b = cpu.reg8(m.reg);
            let (r, wb) = alu_op8(cpu, alu, a, b);
            if wb {
                write_rm8(cpu, bus, m.loc, r);
            }
            4
        }
        0x31 => {
            let modrm = cpu.fetch_u8_inline(bus);
            if modrm >= 0xC0 && op32 {
                let src = ((modrm >> 3) & 7) as usize;
                let dst = (modrm & 7) as usize;
                if src == dst {
                    cpu.regs[dst] = 0;
                    cpu.eflags = (cpu.eflags
                        & !(FLAG_CF | FLAG_PF | FLAG_AF | FLAG_ZF | FLAG_SF | FLAG_OF))
                        | FLAG_ZF
                        | FLAG_PF;
                } else {
                    let r = cpu.regs[dst] ^ cpu.regs[src];
                    cpu.regs[dst] = r;
                    alu_logic(cpu, r, 0x8000_0000);
                }
            } else {
                let m = if modrm >= 0xC0 {
                    crate::modrm::ModRm { reg: (modrm >> 3) & 7, loc: RmLoc::Reg(modrm & 7) }
                } else {
                    decode_modrm_mem(cpu, bus, modrm, addr32, seg_override)
                };
                let a = read_op_u(cpu, bus, m.loc, op32);
                let b = read_reg_u(cpu, m.reg as usize, op32);
                let (r, _) = alu_op_u(cpu, 6, a, b, op32);
                write_op_u(cpu, bus, m.loc, r, op32);
            }
            4
        }
        0x39 => {
            let modrm = cpu.fetch_u8_inline(bus);
            if modrm >= 0xC0 && op32 {
                let src = ((modrm >> 3) & 7) as usize;
                let dst = (modrm & 7) as usize;
                let _ = alu_sub32(cpu, cpu.regs[dst], cpu.regs[src]);
            } else {
                let m = if modrm >= 0xC0 {
                    crate::modrm::ModRm { reg: (modrm >> 3) & 7, loc: RmLoc::Reg(modrm & 7) }
                } else {
                    decode_modrm_mem(cpu, bus, modrm, addr32, seg_override)
                };
                let a = read_op_u(cpu, bus, m.loc, op32);
                let b = read_reg_u(cpu, m.reg as usize, op32);
                let _ = alu_op_u(cpu, 7, a, b, op32);
            }
            4
        }
        0x01 | 0x29 => {
            let alu = op >> 3;
            let modrm = cpu.fetch_u8_inline(bus);
            if modrm >= 0xC0 && op32 {
                let src = ((modrm >> 3) & 7) as usize;
                let dst = (modrm & 7) as usize;
                let a = cpu.regs[dst];
                let b = cpu.regs[src];
                cpu.regs[dst] = if op == 0x01 {
                    alu_add32(cpu, a, b)
                } else {
                    alu_sub32(cpu, a, b)
                };
            } else {
                let m = if modrm >= 0xC0 {
                    crate::modrm::ModRm { reg: (modrm >> 3) & 7, loc: RmLoc::Reg(modrm & 7) }
                } else {
                    decode_modrm_mem(cpu, bus, modrm, addr32, seg_override)
                };
                let a = read_op_u(cpu, bus, m.loc, op32);
                let b = read_reg_u(cpu, m.reg as usize, op32);
                let (r, wb) = alu_op_u(cpu, alu, a, b, op32);
                if wb {
                    write_op_u(cpu, bus, m.loc, r, op32);
                }
            }
            4
        }
        0x09 | 0x11 | 0x19 | 0x21 => {
            let alu = op >> 3;
            let m = decode_modrm_fast(cpu, bus, addr32, seg_override);
            let a = read_op_u(cpu, bus, m.loc, op32);
            let b = read_reg_u(cpu, m.reg as usize, op32);
            let (r, wb) = alu_op_u(cpu, alu, a, b, op32);
            if wb {
                write_op_u(cpu, bus, m.loc, r, op32);
            }
            4
        }
        0x02 | 0x0A | 0x12 | 0x1A | 0x22 | 0x2A | 0x32 | 0x3A => {
            let alu = op >> 3;
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let a = cpu.reg8(m.reg);
            let b = read_rm8(cpu, bus, m.loc);
            let (r, wb) = alu_op8(cpu, alu, a, b);
            if wb {
                cpu.set_reg8(m.reg, r);
            }
            4
        }
        0x03 | 0x2B => {
            let alu = op >> 3;
            let modrm = cpu.fetch_u8_inline(bus);
            if modrm >= 0xC0 && op32 {
                let dst = ((modrm >> 3) & 7) as usize;
                let src = (modrm & 7) as usize;
                let a = cpu.regs[dst];
                let b = cpu.regs[src];
                cpu.regs[dst] = if op == 0x03 {
                    alu_add32(cpu, a, b)
                } else {
                    alu_sub32(cpu, a, b)
                };
            } else {
                let m = if modrm >= 0xC0 {
                    crate::modrm::ModRm { reg: (modrm >> 3) & 7, loc: RmLoc::Reg(modrm & 7) }
                } else {
                    decode_modrm_mem(cpu, bus, modrm, addr32, seg_override)
                };
                let a = read_reg_u(cpu, m.reg as usize, op32);
                let b = read_op_u(cpu, bus, m.loc, op32);
                let (r, wb) = alu_op_u(cpu, alu, a, b, op32);
                if wb {
                    write_reg_u(cpu, m.reg as usize, r, op32);
                }
            }
            4
        }
        0x0B | 0x13 | 0x1B | 0x23 | 0x33 | 0x3B => {
            let alu = op >> 3;
            let m = decode_modrm_fast(cpu, bus, addr32, seg_override);
            let a = read_reg_u(cpu, m.reg as usize, op32);
            let b = read_op_u(cpu, bus, m.loc, op32);
            let (r, wb) = alu_op_u(cpu, alu, a, b, op32);
            if wb {
                write_reg_u(cpu, m.reg as usize, r, op32);
            }
            4
        }
        0x04 | 0x0C | 0x14 | 0x1C | 0x24 | 0x2C | 0x34 | 0x3C => {
            let alu = op >> 3;
            let imm = cpu.fetch_u8(bus);
            let (r, wb) = alu_op8(cpu, alu, cpu.al(), imm);
            if wb {
                cpu.set_al(r);
            }
            2
        }
        0x05 | 0x0D | 0x15 | 0x1D | 0x25 | 0x2D | 0x35 | 0x3D => {
            let alu = op >> 3;
            let imm = fetch_imm_u(cpu, bus, op32);
            let a = read_reg_u(cpu, EAX, op32);
            let (r, wb) = alu_op_u(cpu, alu, a, imm, op32);
            if wb {
                write_reg_u(cpu, EAX, r, op32);
            }
            2
        }

        // ---- PUSH / POP segment registers ----
        0x06 => { push_op(cpu, bus, cpu.segs[ES].selector as u32, op32); 2 }
        0x07 => {
            let v = pop_op(cpu, bus, op32) as u16;
            if !cpu.has_fault() {
                if let Err(f) = pm::load_seg(cpu, bus, ES, v) { cpu.record_fault(f); }
            }
            4
        }
        0x0E => { push_op(cpu, bus, cpu.segs[CS].selector as u32, op32); 2 }
        0x16 => { push_op(cpu, bus, cpu.segs[SS].selector as u32, op32); 2 }
        0x17 => {
            let v = pop_op(cpu, bus, op32) as u16;
            if !cpu.has_fault() {
                if let Err(f) = pm::load_seg(cpu, bus, SS, v) {
                    cpu.record_fault(f);
                } else {
                    cpu.interrupt_shadow = true;
                }
            }
            4
        }
        0x1E => { push_op(cpu, bus, cpu.segs[DS].selector as u32, op32); 2 }
        0x1F => {
            let v = pop_op(cpu, bus, op32) as u16;
            if !cpu.has_fault() {
                if let Err(f) = pm::load_seg(cpu, bus, DS, v) { cpu.record_fault(f); }
            }
            4
        }

        // ---- BCD adjustments ----
        0x27 => { bcd_daa(cpu); 4 }
        0x2F => { bcd_das(cpu); 4 }
        0x37 => { bcd_aaa(cpu); 4 }
        0x3F => { bcd_aas(cpu); 4 }

        // ---- 2-byte escape 0x0F ----
        0x0F => {
            let op2 = cpu.fetch_u8_inline(bus);
            #[cfg(feature = "profile")]
            if cpu.prof.enabled {
                cpu.prof.op0f[op2 as usize] += 1;
            }
            match op2 {
                0xB6 => {
                    let modrm = cpu.fetch_u8_inline(bus);
                    let dst = ((modrm >> 3) & 7) as usize;
                    if op32 {
                        let v = if modrm >= 0xC0 {
                            cpu.reg8(modrm & 7) as u32
                        } else {
                            let (seg, off) = decode_mem_ea_fast(cpu, bus, modrm, addr32, seg_override);
                            cpu.mem_read_u8(bus, seg, off) as u32
                        };
                        if !cpu.has_fault {
                            cpu.regs[dst] = v;
                        }
                    } else {
                        let m = if modrm >= 0xC0 {
                            crate::modrm::ModRm { reg: (modrm >> 3) & 7, loc: RmLoc::Reg(modrm & 7) }
                        } else {
                            decode_modrm_mem(cpu, bus, modrm, addr32, seg_override)
                        };
                        let v = read_rm8(cpu, bus, m.loc) as u32;
                        write_reg_u(cpu, dst, v, false);
                    }
                    3
                }
                0xB7 => {
                    let modrm = cpu.fetch_u8_inline(bus);
                    let dst = ((modrm >> 3) & 7) as usize;
                    if op32 {
                        let v = if modrm >= 0xC0 {
                            cpu.regs[(modrm & 7) as usize] & 0xFFFF
                        } else {
                            let (seg, off) = decode_mem_ea_fast(cpu, bus, modrm, addr32, seg_override);
                            cpu.mem_read_u16(bus, seg, off) as u32
                        };
                        if !cpu.has_fault {
                            cpu.regs[dst] = v;
                        }
                    } else {
                        let m = if modrm >= 0xC0 {
                            crate::modrm::ModRm { reg: (modrm >> 3) & 7, loc: RmLoc::Reg(modrm & 7) }
                        } else {
                            decode_modrm_mem(cpu, bus, modrm, addr32, seg_override)
                        };
                        let v = read_rm16(cpu, bus, m.loc) as u32;
                        write_reg_u(cpu, dst, v, false);
                    }
                    3
                }
                0xBE => {
                    let m = decode_modrm_fast(cpu, bus, addr32, seg_override);
                    let v = (read_rm8(cpu, bus, m.loc) as i8) as i32 as u32;
                    write_reg_u(cpu, m.reg as usize, v, op32);
                    3
                }
                0xBF => {
                    let modrm = cpu.fetch_u8_inline(bus);
                    let dst = ((modrm >> 3) & 7) as usize;
                    if op32 {
                        let v = if modrm >= 0xC0 {
                            (cpu.regs[(modrm & 7) as usize] as i16) as i32 as u32
                        } else {
                            let (seg, off) = decode_mem_ea_fast(cpu, bus, modrm, addr32, seg_override);
                            (cpu.mem_read_u16(bus, seg, off) as i16) as i32 as u32
                        };
                        if !cpu.has_fault {
                            cpu.regs[dst] = v;
                        }
                    } else {
                        let m = if modrm >= 0xC0 {
                            crate::modrm::ModRm { reg: (modrm >> 3) & 7, loc: RmLoc::Reg(modrm & 7) }
                        } else {
                            decode_modrm_mem(cpu, bus, modrm, addr32, seg_override)
                        };
                        let v = (read_rm16(cpu, bus, m.loc) as i16) as i32 as u32;
                        write_reg_u(cpu, dst, v, false);
                    }
                    3
                }
                0x84 => {
                    let rel = if op32 { cpu.fetch_u32(bus) as i32 } else { (cpu.fetch_u16(bus) as i16) as i32 };
                    if cpu.flag(FLAG_ZF) {
                        set_eip_rel(cpu, rel, op32);
                        7
                    } else {
                        3
                    }
                }
                0x85 => {
                    let rel = if op32 { cpu.fetch_u32(bus) as i32 } else { (cpu.fetch_u16(bus) as i16) as i32 };
                    if !cpu.flag(FLAG_ZF) {
                        set_eip_rel(cpu, rel, op32);
                        7
                    } else {
                        3
                    }
                }
                0xAF => {
                    let m = decode_modrm_fast(cpu, bus, addr32, seg_override);
                    let a = read_reg_u(cpu, m.reg as usize, op32);
                    let b = read_op_u(cpu, bus, m.loc, op32);
                    let r = imul_trunc(cpu, a, b, op32);
                    write_reg_u(cpu, m.reg as usize, r, op32);
                    12
                }
                _ => exec_0f(cpu, bus, op2, start_eip, op32, addr32, seg_override),
            }
        }

        // ---- INC / DEC r16/32 ----
        0x40..=0x47 => {
            let idx = (op & 7) as usize;
            if op32 {
                let r = alu_inc32(cpu, cpu.reg32(idx));
                cpu.set_reg32(idx, r);
            } else {
                let r = alu_inc16(cpu, cpu.reg16(idx));
                cpu.set_reg16(idx, r);
            }
            2
        }
        0x48..=0x4F => {
            let idx = (op & 7) as usize;
            if op32 {
                let r = alu_dec32(cpu, cpu.reg32(idx));
                cpu.set_reg32(idx, r);
            } else {
                let r = alu_dec16(cpu, cpu.reg16(idx));
                cpu.set_reg16(idx, r);
            }
            2
        }

        // ---- PUSH / POP r16/32 (on 286/386+, PUSH SP pushes ORIGINAL SP) ----
        0x50..=0x57 => {
            let idx = (op & 7) as usize;
            let val = read_reg_u(cpu, idx, op32);
            push_op(cpu, bus, val, op32);
            2
        }
        0x58..=0x5F => {
            let idx = (op & 7) as usize;
            let val = pop_op(cpu, bus, op32);
            write_reg_u(cpu, idx, val, op32);
            4
        }

        // ---- PUSHA / POPA ----
        0x60 => {
            let orig_sp = read_reg_u(cpu, ESP, op32);
            for r in 0..8 {
                let v = if r == ESP { orig_sp } else { read_reg_u(cpu, r, op32) };
                push_op(cpu, bus, v, op32);
            }
            16
        }
        0x61 => {
            let edi = pop_op(cpu, bus, op32);
            let esi = pop_op(cpu, bus, op32);
            let ebp = pop_op(cpu, bus, op32);
            let _ = pop_op(cpu, bus, op32); // Skip SP/ESP
            let ebx = pop_op(cpu, bus, op32);
            let edx = pop_op(cpu, bus, op32);
            let ecx = pop_op(cpu, bus, op32);
            let eax = pop_op(cpu, bus, op32);
            write_reg_u(cpu, EDI, edi, op32);
            write_reg_u(cpu, ESI, esi, op32);
            write_reg_u(cpu, EBP, ebp, op32);
            write_reg_u(cpu, EBX, ebx, op32);
            write_reg_u(cpu, EDX, edx, op32);
            write_reg_u(cpu, ECX, ecx, op32);
            write_reg_u(cpu, EAX, eax, op32);
            16
        }

        // ---- BOUND ----
        0x62 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            if let RmLoc::Mem { seg, offset } = m.loc {
                let out_of_bounds = if op32 {
                    let idx = cpu.reg32(m.reg as usize) as i32;
                    let lo = cpu.mem_read_u32(bus, seg, offset) as i32;
                    let hi = cpu.mem_read_u32(bus, seg, offset.wrapping_add(4)) as i32;
                    idx < lo || idx > hi
                } else {
                    let idx = cpu.reg16(m.reg as usize) as i16;
                    let lo = cpu.mem_read_u16(bus, seg, offset) as i16;
                    let hi = cpu.mem_read_u16(bus, seg, offset.wrapping_add(2)) as i16;
                    idx < lo || idx > hi
                };
                if out_of_bounds {
                    cpu.raise_exception(bus, VEC_BR, start_eip);
                }
                10
            } else {
                cpu.raise_exception(bus, VEC_UD, start_eip);
                12
            }
        }

        // ---- ARPL (63h) ----
        0x63 => {
            if !cpu.pm() {
                cpu.raise_exception(bus, VEC_UD, start_eip);
                break 'insn 12;
            }
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let mut dst = read_rm16(cpu, bus, m.loc);
            let src = cpu.reg16(m.reg as usize);
            if (dst & 3) < (src & 3) {
                cpu.set_flag(FLAG_ZF, true);
                dst = (dst & !3) | (src & 3);
                write_rm16(cpu, bus, m.loc, dst);
            } else {
                cpu.set_flag(FLAG_ZF, false);
            }
            6
        }

        // ---- PUSH imm16/32, PUSH imm8 ----
        0x68 => {
            let imm = fetch_imm_u(cpu, bus, op32);
            push_op(cpu, bus, imm, op32);
            2
        }
        0x6A => {
            let imm = (cpu.fetch_u8_inline(bus) as i8) as i32 as u32;
            push_op(cpu, bus, imm, op32);
            2
        }

        // ---- IMUL r, r/m, imm ----
        0x69 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let a = read_op_u(cpu, bus, m.loc, op32);
            let b = fetch_imm_u(cpu, bus, op32);
            let r = imul_trunc(cpu, a, b, op32);
            write_reg_u(cpu, m.reg as usize, r, op32);
            12
        }
        0x6B => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let a = read_op_u(cpu, bus, m.loc, op32);
            let b = (cpu.fetch_u8(bus) as i8) as i32 as u32;
            let r = imul_trunc(cpu, a, b, op32);
            write_reg_u(cpu, m.reg as usize, r, op32);
            12
        }

        // ---- INS / OUTS ----
        0x6C => {
            let now = cpu.cycles.wrapping_add(slice_cycles as u64);
            let c = exec_rep_ins(cpu, bus, rep, addr32, 1, now);
            cpu.irq_dirty = true;
            c
        }
        0x6D => {
            let now = cpu.cycles.wrapping_add(slice_cycles as u64);
            let c = exec_rep_ins(cpu, bus, rep, addr32, if op32 { 4 } else { 2 }, now);
            cpu.irq_dirty = true;
            c
        }
        0x6E => {
            let now = cpu.cycles.wrapping_add(slice_cycles as u64);
            let c = exec_rep_outs(cpu, bus, rep, addr32, 1, src_seg, now);
            cpu.irq_dirty = true;
            c
        }
        0x6F => {
            let now = cpu.cycles.wrapping_add(slice_cycles as u64);
            let c = exec_rep_outs(cpu, bus, rep, addr32, if op32 { 4 } else { 2 }, src_seg, now);
            cpu.irq_dirty = true;
            c
        }

        // ---- Jcc rel8 ----
        0x72 => {
            let rel = (cpu.fetch_u8_inline(bus) as i8) as i32;
            if (cpu.eflags & FLAG_CF) != 0 {
                set_eip_rel(cpu, rel, op32);
                7
            } else {
                3
            }
        }
        0x73 => {
            let rel = (cpu.fetch_u8_inline(bus) as i8) as i32;
            if (cpu.eflags & FLAG_CF) == 0 {
                set_eip_rel(cpu, rel, op32);
                7
            } else {
                3
            }
        }
        0x74 => {
            let rel = (cpu.fetch_u8_inline(bus) as i8) as i32;
            if (cpu.eflags & FLAG_ZF) != 0 {
                set_eip_rel(cpu, rel, op32);
                7
            } else {
                3
            }
        }
        0x75 => {
            let rel = (cpu.fetch_u8_inline(bus) as i8) as i32;
            if (cpu.eflags & FLAG_ZF) == 0 {
                set_eip_rel(cpu, rel, op32);
                7
            } else {
                3
            }
        }
        0x70..=0x7F => {
            let rel = (cpu.fetch_u8_inline(bus) as i8) as i32;
            if cpu.cond(op & 0x0F) {
                set_eip_rel(cpu, rel, op32);
                7
            } else {
                3
            }
        }

        // ---- Group 1: ALU r/m, imm ----
        0x80 | 0x82 => {
            let m = decode_modrm_fast(cpu, bus, addr32, seg_override);
            let imm = cpu.fetch_u8_inline(bus);
            let a = read_rm8(cpu, bus, m.loc);
            let (r, wb) = alu_op8(cpu, m.reg, a, imm);
            if wb {
                write_rm8(cpu, bus, m.loc, r);
            }
            4
        }
        0x81 => {
            let modrm = cpu.fetch_u8_inline(bus);
            if modrm >= 0xC0 && op32 {
                let imm = cpu.fetch_u32(bus);
                let alu = (modrm >> 3) & 7;
                let dst = (modrm & 7) as usize;
                let a = cpu.regs[dst];
                let (r, wb) = alu_op_u(cpu, alu, a, imm, true);
                if wb {
                    cpu.regs[dst] = r;
                }
            } else {
                let m = if modrm >= 0xC0 {
                    crate::modrm::ModRm { reg: (modrm >> 3) & 7, loc: RmLoc::Reg(modrm & 7) }
                } else {
                    decode_modrm_mem(cpu, bus, modrm, addr32, seg_override)
                };
                let imm = fetch_imm_u(cpu, bus, op32);
                let a = read_op_u(cpu, bus, m.loc, op32);
                let (r, wb) = alu_op_u(cpu, m.reg, a, imm, op32);
                if wb {
                    write_op_u(cpu, bus, m.loc, r, op32);
                }
            }
            4
        }
        0x83 => {
            let modrm = cpu.fetch_u8_inline(bus);
            if modrm >= 0xC0 && op32 {
                let imm = (cpu.fetch_u8_inline(bus) as i8) as i32 as u32;
                let alu = (modrm >> 3) & 7;
                let dst = (modrm & 7) as usize;
                let a = cpu.regs[dst];
                let (r, wb) = alu_op_u(cpu, alu, a, imm, true);
                if wb {
                    cpu.regs[dst] = r;
                }
            } else {
                let m = if modrm >= 0xC0 {
                    crate::modrm::ModRm { reg: (modrm >> 3) & 7, loc: RmLoc::Reg(modrm & 7) }
                } else {
                    decode_modrm_mem(cpu, bus, modrm, addr32, seg_override)
                };
                let imm = (cpu.fetch_u8_inline(bus) as i8) as i32 as u32;
                let a = read_op_u(cpu, bus, m.loc, op32);
                let (r, wb) = alu_op_u(cpu, m.reg, a, imm, op32);
                if wb {
                    write_op_u(cpu, bus, m.loc, r, op32);
                }
            }
            4
        }

        // ---- TEST r/m, r ----
        0x84 => {
            let m = decode_modrm_fast(cpu, bus, addr32, seg_override);
            let r = read_rm8(cpu, bus, m.loc) & cpu.reg8(m.reg);
            alu_logic8(cpu, r);
            4
        }
        0x85 => {
            let modrm = cpu.fetch_u8_inline(bus);
            if modrm >= 0xC0 && op32 {
                let dst = (modrm & 7) as usize;
                let src = ((modrm >> 3) & 7) as usize;
                let r = cpu.regs[dst] & cpu.regs[src];
                alu_logic(cpu, r, 0x8000_0000);
            } else {
                let m = if modrm >= 0xC0 {
                    crate::modrm::ModRm { reg: (modrm >> 3) & 7, loc: RmLoc::Reg(modrm & 7) }
                } else {
                    decode_modrm_mem(cpu, bus, modrm, addr32, seg_override)
                };
                let r = read_op_u(cpu, bus, m.loc, op32) & read_reg_u(cpu, m.reg as usize, op32);
                let sign = if op32 { 0x8000_0000 } else { 0x8000 };
                alu_logic(cpu, r, sign);
            }
            4
        }

        // ---- XCHG r/m, r ----
        0x86 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let a = read_rm8(cpu, bus, m.loc);
            let b = cpu.reg8(m.reg);
            write_rm8(cpu, bus, m.loc, b);
            cpu.set_reg8(m.reg, a);
            4
        }
        0x87 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let a = read_op_u(cpu, bus, m.loc, op32);
            let b = read_reg_u(cpu, m.reg as usize, op32);
            write_op_u(cpu, bus, m.loc, b, op32);
            write_reg_u(cpu, m.reg as usize, a, op32);
            4
        }

        // ---- MOV ----
        0x88 => {
            let m = decode_modrm_fast(cpu, bus, addr32, seg_override);
            let v = cpu.reg8(m.reg);
            write_rm8(cpu, bus, m.loc, v);
            3
        }
        0x89 => {
            let modrm = cpu.fetch_u8_inline(bus);
            if op32 {
                let src = ((modrm >> 3) & 7) as usize;
                if modrm >= 0xC0 {
                    let dst = (modrm & 7) as usize;
                    cpu.regs[dst] = cpu.regs[src];
                } else {
                    let (seg, off) = decode_mem_ea_fast(cpu, bus, modrm, addr32, seg_override);
                    cpu.mem_write_u32(bus, seg, off, cpu.regs[src]);
                }
            } else {
                let m = if modrm >= 0xC0 {
                    crate::modrm::ModRm { reg: (modrm >> 3) & 7, loc: RmLoc::Reg(modrm & 7) }
                } else {
                    decode_modrm_mem(cpu, bus, modrm, addr32, seg_override)
                };
                let v = read_reg_u(cpu, m.reg as usize, false);
                write_op_u(cpu, bus, m.loc, v, false);
            }
            3
        }
        0x8A => {
            let m = decode_modrm_fast(cpu, bus, addr32, seg_override);
            let v = read_rm8(cpu, bus, m.loc);
            cpu.set_reg8(m.reg, v);
            3
        }
        0x8B => {
            let modrm = cpu.fetch_u8_inline(bus);
            if op32 {
                let dst = ((modrm >> 3) & 7) as usize;
                if modrm >= 0xC0 {
                    let src = (modrm & 7) as usize;
                    cpu.regs[dst] = cpu.regs[src];
                } else {
                    let (seg, off) = decode_mem_ea_fast(cpu, bus, modrm, addr32, seg_override);
                    let v = cpu.mem_read_u32(bus, seg, off);
                    if !cpu.has_fault {
                        cpu.regs[dst] = v;
                    }
                }
            } else {
                let m = if modrm >= 0xC0 {
                    crate::modrm::ModRm { reg: (modrm >> 3) & 7, loc: RmLoc::Reg(modrm & 7) }
                } else {
                    decode_modrm_mem(cpu, bus, modrm, addr32, seg_override)
                };
                let v = read_op_u(cpu, bus, m.loc, false);
                write_reg_u(cpu, m.reg as usize, v, false);
            }
            3
        }
        0x8C => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            if m.reg >= 6 {
                cpu.raise_exception(bus, VEC_UD, start_eip);
                break 'insn 12;
            }
            let sel = cpu.segs[m.reg as usize].selector;
            match m.loc {
                RmLoc::Reg(r) => write_reg_u(cpu, r as usize, sel as u32, op32),
                RmLoc::Mem { .. } => write_rm16(cpu, bus, m.loc, sel),
            }
            3
        }
        0x8D => {
            // LEA
            let modrm = cpu.fetch_u8_inline(bus);
            if modrm < 0xC0 {
                let dst = ((modrm >> 3) & 7) as usize;
                if op32 {
                    let (_, offset) = decode_mem_ea_fast(cpu, bus, modrm, addr32, seg_override);
                    cpu.regs[dst] = offset;
                } else {
                    let (_, offset) = decode_mem_ea(cpu, bus, modrm, addr32, seg_override);
                    cpu.set_reg16(dst, offset as u16);
                }
                2
            } else {
                cpu.raise_exception(bus, VEC_UD, start_eip);
                12
            }
        }
        0x8E => {
            // MOV Sreg, r/m16
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            if m.reg >= 6 || m.reg as usize == CS {
                cpu.raise_exception(bus, VEC_UD, start_eip);
                break 'insn 12;
            }
            let val = read_rm16(cpu, bus, m.loc);
            if !cpu.has_fault() {
                if let Err(f) = pm::load_seg(cpu, bus, m.reg as usize, val) {
                    cpu.record_fault(f);
                } else if m.reg as usize == SS {
                    cpu.interrupt_shadow = true;
                }
            }
            4
        }
        0x8F => {
            // POP r/m (reg field 0): Intel 386 increments ESP *before* computing EA of [ESP+...].
            let modrm_peek = cpu.mem_read_u8(bus, CS, cpu.eip);
            if cpu.has_fault() {
                break 'insn 5;
            }
            if ((modrm_peek >> 3) & 7) != 0 {
                let _ = cpu.fetch_u8(bus);
                cpu.raise_exception(bus, VEC_UD, start_eip);
                break 'insn 12;
            }
            let val = pop_op(cpu, bus, op32);
            if cpu.has_fault() {
                break 'insn 5;
            }
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            if !cpu.has_fault() {
                write_op_u(cpu, bus, m.loc, val, op32);
            }
            5
        }

        // ---- NOP / XCHG EAX, r ----
        0x90 => 3,
        0x91..=0x97 => {
            let idx = (op & 7) as usize;
            let a = read_reg_u(cpu, EAX, op32);
            let b = read_reg_u(cpu, idx, op32);
            write_reg_u(cpu, EAX, b, op32);
            write_reg_u(cpu, idx, a, op32);
            3
        }

        // ---- CBW/CWDE, CWD/CDQ ----
        0x98 => {
            if op32 {
                cpu.set_eax((cpu.ax() as i16) as i32 as u32);
            } else {
                cpu.set_ax((cpu.al() as i8) as i16 as u16);
            }
            3
        }
        0x99 => {
            if op32 {
                cpu.set_edx(if (cpu.eax() & 0x8000_0000) != 0 { 0xFFFF_FFFF } else { 0 });
            } else {
                cpu.set_dx(if (cpu.ax() & 0x8000) != 0 { 0xFFFF } else { 0 });
            }
            2
        }

        // ---- CALL ptr16:16/32 ----
        0x9A => {
            let off = fetch_imm_u(cpu, bus, op32);
            let seg = cpu.fetch_u16(bus);
            if !cpu.has_fault() {
                if cpu.pm() {
                    if let Err(f) = pm::far_call_pm(cpu, bus, seg, off, op32) {
                        cpu.record_fault(f);
                    }
                } else {
                    let ret_cs = cpu.segs[CS].selector as u32;
                    let ret_ip = cpu.eip;
                    push_op(cpu, bus, ret_cs, op32);
                    push_op(cpu, bus, ret_ip, op32);
                    cpu.load_seg_real(CS, seg);
                    cpu.eip = if op32 || cpu.segs[CS].d_b { off } else { off & 0xFFFF };
                }
            }
            17
        }

        // ---- WAIT ----
        0x9B => {
            if (cpu.cr[0] & 0x0A) == 0x0A {
                cpu.raise_exception(bus, VEC_NM, start_eip);
                break 'insn 12;
            }
            2
        }

        // ---- PUSHF / POPF ----
        0x9C => {
            if op32 {
                cpu.push32(bus, cpu.eflags & 0x00FC_FFFF);
            } else {
                cpu.push16(bus, cpu.eflags as u16);
            }
            4
        }
        0x9D => {
            if op32 {
                let v = cpu.pop32(bus);
                cpu.set_eflags(v);
            } else {
                let v = cpu.pop16(bus);
                cpu.set_flags16(v);
            }
            cpu.irq_dirty = true;
            5
        }

        // ---- SAHF / LAHF ----
        0x9E => {
            let ah = cpu.ah() as u32;
            cpu.eflags = (cpu.eflags & !0xD5) | (ah & 0xD5) | 0x02;
            3
        }
        0x9F => {
            cpu.set_ah((cpu.eflags & 0xFF) as u8);
            2
        }

        // ---- MOV AL/AX/EAX, moffs ----
        0xA0 => {
            let off = fetch_moffs(cpu, bus, addr32);
            let v = cpu.mem_read_u8(bus, src_seg, off);
            cpu.set_al(v);
            4
        }
        0xA1 => {
            let off = fetch_moffs(cpu, bus, addr32);
            let v = if op32 {
                cpu.mem_read_u32(bus, src_seg, off)
            } else {
                cpu.mem_read_u16(bus, src_seg, off) as u32
            };
            write_reg_u(cpu, EAX, v, op32);
            4
        }
        0xA2 => {
            let off = fetch_moffs(cpu, bus, addr32);
            cpu.mem_write_u8(bus, src_seg, off, cpu.al());
            2
        }
        0xA3 => {
            let off = fetch_moffs(cpu, bus, addr32);
            if op32 {
                cpu.mem_write_u32(bus, src_seg, off, cpu.eax());
            } else {
                cpu.mem_write_u16(bus, src_seg, off, cpu.ax());
            }
            2
        }

        // ---- String ops (MOVS/CMPS/STOS/LODS/SCAS) ----
        0xA4 => exec_movs(cpu, bus, rep, addr32, src_seg, 1),
        0xA5 => exec_movs(cpu, bus, rep, addr32, src_seg, if op32 { 4 } else { 2 }),
        0xA6 => exec_cmps(cpu, bus, rep, addr32, src_seg, 1),
        0xA7 => exec_cmps(cpu, bus, rep, addr32, src_seg, if op32 { 4 } else { 2 }),
        0xA8 => {
            let r = cpu.al() & cpu.fetch_u8_inline(bus);
            alu_logic8(cpu, r);
            2
        }
        0xA9 => {
            let imm = fetch_imm_u(cpu, bus, op32);
            let r = read_reg_u(cpu, EAX, op32) & imm;
            let sign = if op32 { 0x8000_0000 } else { 0x8000 };
            alu_logic(cpu, r, sign);
            2
        }
        0xAA => exec_stos(cpu, bus, rep, addr32, 1),
        0xAB => exec_stos(cpu, bus, rep, addr32, if op32 { 4 } else { 2 }),
        0xAC => exec_lods(cpu, bus, rep, addr32, src_seg, 1),
        0xAD => exec_lods(cpu, bus, rep, addr32, src_seg, if op32 { 4 } else { 2 }),
        0xAE => exec_scas(cpu, bus, rep, addr32, 1),
        0xAF => exec_scas(cpu, bus, rep, addr32, if op32 { 4 } else { 2 }),

        // ---- MOV r8/r16/r32, imm ----
        0xB0..=0xB7 => {
            let imm = cpu.fetch_u8_inline(bus);
            cpu.set_reg8(op & 7, imm);
            2
        }
        0xB8..=0xBF => {
            let imm = fetch_imm_u(cpu, bus, op32);
            write_reg_u(cpu, (op & 7) as usize, imm, op32);
            2
        }

        // ---- Shifts Group 2 ----
        0xC0 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let imm = cpu.fetch_u8_inline(bus);
            let v = read_rm8(cpu, bus, m.loc) as u32;
            let r = shift_op(cpu, m.reg, v, imm, 8) as u8;
            write_rm8(cpu, bus, m.loc, r);
            4
        }
        0xC1 => {
            let modrm = cpu.fetch_u8_inline(bus);
            if modrm >= 0xC0 && op32 {
                let imm = cpu.fetch_u8_inline(bus);
                let dst = (modrm & 7) as usize;
                let v = cpu.regs[dst];
                cpu.regs[dst] = match (modrm >> 3) & 7 {
                    4 | 6 => shift32_shl(cpu, v, imm),
                    5 => shift32_shr(cpu, v, imm),
                    7 => shift32_sar(cpu, v, imm),
                    s => shift_op(cpu, s, v, imm, 32),
                };
            } else {
                let m = if modrm >= 0xC0 {
                    crate::modrm::ModRm { reg: (modrm >> 3) & 7, loc: RmLoc::Reg(modrm & 7) }
                } else {
                    decode_modrm_mem(cpu, bus, modrm, addr32, seg_override)
                };
                let imm = cpu.fetch_u8_inline(bus);
                let v = read_op_u(cpu, bus, m.loc, op32);
                let r = shift_op(cpu, m.reg, v, imm, if op32 { 32 } else { 16 });
                write_op_u(cpu, bus, m.loc, r, op32);
            }
            4
        }
        0xD0 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let v = read_rm8(cpu, bus, m.loc) as u32;
            let r = shift_op(cpu, m.reg, v, 1, 8) as u8;
            write_rm8(cpu, bus, m.loc, r);
            3
        }
        0xD1 => {
            let m = decode_modrm_fast(cpu, bus, addr32, seg_override);
            let v = read_op_u(cpu, bus, m.loc, op32);
            let r = shift_op(cpu, m.reg, v, 1, if op32 { 32 } else { 16 });
            write_op_u(cpu, bus, m.loc, r, op32);
            3
        }
        0xD2 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let count = cpu.reg8(1); // CL
            let v = read_rm8(cpu, bus, m.loc) as u32;
            let r = shift_op(cpu, m.reg, v, count, 8) as u8;
            write_rm8(cpu, bus, m.loc, r);
            4
        }
        0xD3 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let count = cpu.reg8(1); // CL
            let v = read_op_u(cpu, bus, m.loc, op32);
            let r = shift_op(cpu, m.reg, v, count, if op32 { 32 } else { 16 });
            write_op_u(cpu, bus, m.loc, r, op32);
            4
        }

        // ---- RET near ----
        0xC2 => {
            let imm = cpu.fetch_u16(bus);
            let ip = pop_op(cpu, bus, op32);
            if cpu.segs[SS].d_b {
                cpu.regs[ESP] = cpu.regs[ESP].wrapping_add(imm as u32);
            } else {
                let sp = cpu.sp().wrapping_add(imm);
                cpu.set_sp(sp);
            }
            cpu.eip = if op32 || cpu.segs[CS].d_b { ip } else { ip & 0xFFFF };
            10
        }
        0xC3 => {
            let ip = pop_op(cpu, bus, op32);
            cpu.eip = if op32 || cpu.segs[CS].d_b { ip } else { ip & 0xFFFF };
            10
        }

        // ---- LES / LDS ----
        0xC4 | 0xC5 => {
            let target_seg = if op == 0xC4 { ES } else { DS };
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            if let RmLoc::Mem { seg, offset } = m.loc {
                let off = if op32 {
                    cpu.mem_read_u32(bus, seg, offset)
                } else {
                    cpu.mem_read_u16(bus, seg, offset) as u32
                };
                let sel = cpu.mem_read_u16(bus, seg, offset.wrapping_add(if op32 { 4 } else { 2 }));
                if !cpu.has_fault() {
                    if let Err(f) = pm::load_seg(cpu, bus, target_seg, sel) {
                        cpu.record_fault(f);
                    } else {
                        write_reg_u(cpu, m.reg as usize, off, op32);
                    }
                }
                7
            } else {
                cpu.raise_exception(bus, VEC_UD, start_eip);
                12
            }
        }

        // ---- MOV r/m, imm ----
        0xC6 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let imm = cpu.fetch_u8_inline(bus);
            write_rm8(cpu, bus, m.loc, imm);
            3
        }
        0xC7 => {
            let m = decode_modrm_fast(cpu, bus, addr32, seg_override);
            let imm = fetch_imm_u(cpu, bus, op32);
            write_op_u(cpu, bus, m.loc, imm, op32);
            3
        }

        // ---- ENTER / LEAVE ----
        0xC8 => {
            let alloc = cpu.fetch_u16(bus) as u32;
            let level = (cpu.fetch_u8(bus) & 0x1F) as u32;
            let orig_bp = read_reg_u(cpu, EBP, op32);
            push_op(cpu, bus, orig_bp, op32);
            let frame_ptr = if cpu.segs[SS].d_b { cpu.regs[ESP] } else { cpu.sp() as u32 };
            if level > 0 {
                let mut bp = orig_bp;
                for _ in 1..level {
                    bp = bp.wrapping_sub(if op32 { 4 } else { 2 });
                    let v = if op32 {
                        cpu.mem_read_u32(bus, SS, bp)
                    } else {
                        cpu.mem_read_u16(bus, SS, bp & 0xFFFF) as u32
                    };
                    push_op(cpu, bus, v, op32);
                }
                push_op(cpu, bus, frame_ptr, op32);
            }
            if cpu.segs[SS].d_b {
                cpu.regs[EBP] = frame_ptr;
                cpu.regs[ESP] = cpu.regs[ESP].wrapping_sub(alloc);
            } else {
                cpu.set_bp(frame_ptr as u16);
                let sp = cpu.sp().wrapping_sub(alloc as u16);
                cpu.set_sp(sp);
            }
            10
        }
        0xC9 => {
            if cpu.segs[SS].d_b {
                cpu.regs[ESP] = cpu.regs[EBP];
            } else {
                let bp = cpu.bp();
                cpu.set_sp(bp);
            }
            let bp = pop_op(cpu, bus, op32);
            write_reg_u(cpu, EBP, bp, op32);
            4
        }

        // ---- RETF ----
        0xCA => {
            let imm = cpu.fetch_u16(bus);
            if !cpu.has_fault() {
                if cpu.pm() {
                    if let Err(f) = pm::retf_pm(cpu, bus, imm, op32) {
                        cpu.record_fault(f);
                    }
                } else {
                    let ip = pop_op(cpu, bus, op32);
                    let cs = pop_op(cpu, bus, op32) as u16;
                    if cpu.segs[SS].d_b {
                        cpu.regs[ESP] = cpu.regs[ESP].wrapping_add(imm as u32);
                    } else {
                        let sp = cpu.sp().wrapping_add(imm);
                        cpu.set_sp(sp);
                    }
                    cpu.load_seg_real(CS, cs);
                    cpu.eip = if op32 || cpu.segs[CS].d_b { ip } else { ip & 0xFFFF };
                }
            }
            15
        }
        0xCB => {
            if cpu.pm() {
                if let Err(f) = pm::retf_pm(cpu, bus, 0, op32) {
                    cpu.record_fault(f);
                }
            } else {
                let ip = pop_op(cpu, bus, op32);
                let cs = pop_op(cpu, bus, op32) as u16;
                cpu.load_seg_real(CS, cs);
                cpu.eip = if op32 || cpu.segs[CS].d_b { ip } else { ip & 0xFFFF };
            }
            15
        }

        // ---- INT3 / INT imm8 / INTO / IRET ----
        0xCC => {
            let ret = cpu.eip;
            if cpu.pm() {
                pm::raise_exception_pm(cpu, bus, VEC_BP, ret, None, true);
            } else {
                cpu.raise_exception(bus, VEC_BP, ret);
            }
            30
        }
        0xCD => {
            let vec = cpu.fetch_u8(bus);
            if !cpu.has_fault() {
                if bus.hle_int(cpu, vec) {
                    cpu.invalidate_fetch_cache();
                    cpu.irq_dirty = true;
                } else {
                    let ret = cpu.eip;
                    if cpu.pm() {
                        pm::raise_exception_pm(cpu, bus, vec, ret, None, true);
                    } else {
                        cpu.raise_exception(bus, vec, ret);
                    }
                }
            }
            30
        }
        0xCE => {
            if cpu.flag(FLAG_OF) {
                let ret = cpu.eip;
                if cpu.pm() {
                    pm::raise_exception_pm(cpu, bus, VEC_OF, ret, None, true);
                } else {
                    cpu.raise_exception(bus, VEC_OF, ret);
                }
                30
            } else {
                3
            }
        }
        0xCF => {
            if cpu.pm() {
                if let Err(f) = pm::iret_pm(cpu, bus, op32) {
                    cpu.record_fault(f);
                }
            } else if op32 {
                let ip = cpu.pop32(bus);
                let cs = cpu.pop32(bus) as u16;
                let flags = cpu.pop32(bus);
                cpu.load_seg_real(CS, cs);
                cpu.eip = ip;
                cpu.set_eflags(flags);
            } else {
                let ip = cpu.pop16(bus);
                let cs = cpu.pop16(bus);
                let flags = cpu.pop16(bus);
                cpu.load_seg_real(CS, cs);
                cpu.eip = ip as u32;
                cpu.set_flags16(flags);
            }
            cpu.irq_dirty = true;
            22
        }

        // ---- AAM / AAD / SALC / XLAT ----
        0xD4 => {
            let base = cpu.fetch_u8(bus);
            if !bcd_aam(cpu, base) {
                cpu.raise_exception(bus, VEC_DE, start_eip);
            }
            17
        }
        0xD5 => {
            let base = cpu.fetch_u8(bus);
            bcd_aad(cpu, base);
            19
        }
        0xD6 => {
            cpu.set_al(if cpu.flag(FLAG_CF) { 0xFF } else { 0x00 });
            2
        }
        0xD7 => {
            let base = if addr32 { cpu.ebx() } else { cpu.bx() as u32 };
            let off = base.wrapping_add(cpu.al() as u32);
            let off = if addr32 { off } else { off & 0xFFFF };
            let v = cpu.mem_read_u8(bus, src_seg, off);
            cpu.set_al(v);
            5
        }

        // ---- x87 FPU escape 0xD8..=0xDF ----
        0xD8..=0xDF => {
            // Raise #NM if CR0.EM (bit 2) or CR0.TS (bit 3) is set; otherwise consume ModR/M safely.
            if (cpu.cr[0] & 0x0C) != 0 {
                cpu.raise_exception(bus, VEC_NM, start_eip);
                break 'insn 12;
            }
            let _ = decode_modrm(cpu, bus, addr32, seg_override);
            4
        }

        // ---- LOOPNE / LOOPE / LOOP / JCXZ ----
        0xE0 => {
            let rel = (cpu.fetch_u8(bus) as i8) as i32;
            let nz = if addr32 {
                cpu.regs[ECX] = cpu.regs[ECX].wrapping_sub(1);
                cpu.regs[ECX] != 0
            } else {
                let cx = cpu.cx().wrapping_sub(1);
                cpu.set_cx(cx);
                cx != 0
            };
            if nz && !cpu.flag(FLAG_ZF) {
                set_eip_rel(cpu, rel, op32);
                11
            } else {
                5
            }
        }
        0xE1 => {
            let rel = (cpu.fetch_u8(bus) as i8) as i32;
            let nz = if addr32 {
                cpu.regs[ECX] = cpu.regs[ECX].wrapping_sub(1);
                cpu.regs[ECX] != 0
            } else {
                let cx = cpu.cx().wrapping_sub(1);
                cpu.set_cx(cx);
                cx != 0
            };
            if nz && cpu.flag(FLAG_ZF) {
                set_eip_rel(cpu, rel, op32);
                11
            } else {
                5
            }
        }
        0xE2 => {
            let rel = (cpu.fetch_u8(bus) as i8) as i32;
            let nz = if addr32 {
                cpu.regs[ECX] = cpu.regs[ECX].wrapping_sub(1);
                cpu.regs[ECX] != 0
            } else {
                let cx = cpu.cx().wrapping_sub(1);
                cpu.set_cx(cx);
                cx != 0
            };
            if nz {
                set_eip_rel(cpu, rel, op32);
                11
            } else {
                5
            }
        }
        0xE3 => {
            let rel = (cpu.fetch_u8(bus) as i8) as i32;
            if !check_counter_nonzero(cpu, addr32) {
                set_eip_rel(cpu, rel, op32);
                9
            } else {
                5
            }
        }

        // ---- IN / OUT ----
        0xE4 => {
            let port = cpu.fetch_u8(bus) as u16;
            bus.set_time(cpu.cycles.wrapping_add(slice_cycles as u64));
            let v = bus.io_read_u8(port);
            cpu.set_al(v);
            cpu.irq_dirty = true;
            12
        }
        0xE5 => {
            let port = cpu.fetch_u8(bus) as u16;
            bus.set_time(cpu.cycles.wrapping_add(slice_cycles as u64));
            if op32 {
                let v = bus.io_read_u32(port);
                cpu.set_eax(v);
            } else {
                let v = bus.io_read_u16(port);
                cpu.set_ax(v);
            }
            cpu.irq_dirty = true;
            12
        }
        0xE6 => {
            let port = cpu.fetch_u8(bus) as u16;
            bus.set_time(cpu.cycles.wrapping_add(slice_cycles as u64));
            bus.io_write_u8(port, cpu.al());
            cpu.invalidate_fetch_cache();
            cpu.sync_fast_ram(bus);
            cpu.irq_dirty = true;
            10
        }
        0xE7 => {
            let port = cpu.fetch_u8(bus) as u16;
            bus.set_time(cpu.cycles.wrapping_add(slice_cycles as u64));
            if op32 {
                bus.io_write_u32(port, cpu.eax());
            } else {
                bus.io_write_u16(port, cpu.ax());
            }
            cpu.invalidate_fetch_cache();
            cpu.sync_fast_ram(bus);
            cpu.irq_dirty = true;
            10
        }
        0xEC => {
            bus.set_time(cpu.cycles.wrapping_add(slice_cycles as u64));
            let v = bus.io_read_u8(cpu.dx());
            cpu.set_al(v);
            cpu.irq_dirty = true;
            12
        }
        0xED => {
            let port = cpu.dx();
            bus.set_time(cpu.cycles.wrapping_add(slice_cycles as u64));
            if op32 {
                let v = bus.io_read_u32(port);
                cpu.set_eax(v);
            } else {
                let v = bus.io_read_u16(port);
                cpu.set_ax(v);
            }
            cpu.irq_dirty = true;
            12
        }
        0xEE => {
            bus.set_time(cpu.cycles.wrapping_add(slice_cycles as u64));
            bus.io_write_u8(cpu.dx(), cpu.al());
            cpu.invalidate_fetch_cache();
            cpu.sync_fast_ram(bus);
            cpu.irq_dirty = true;
            10
        }
        0xEF => {
            let port = cpu.dx();
            bus.set_time(cpu.cycles.wrapping_add(slice_cycles as u64));
            if op32 {
                bus.io_write_u32(port, cpu.eax());
            } else {
                bus.io_write_u16(port, cpu.ax());
            }
            cpu.invalidate_fetch_cache();
            cpu.sync_fast_ram(bus);
            cpu.irq_dirty = true;
            10
        }

        // ---- CALL / JMP ----
        0xE8 => {
            let rel = if op32 { cpu.fetch_u32(bus) as i32 } else { (cpu.fetch_u16(bus) as i16) as i32 };
            let ret = cpu.eip;
            push_op(cpu, bus, ret, op32);
            set_eip_rel(cpu, rel, op32);
            7
        }
        0xE9 => {
            let rel = if op32 { cpu.fetch_u32(bus) as i32 } else { (cpu.fetch_u16(bus) as i16) as i32 };
            set_eip_rel(cpu, rel, op32);
            7
        }
        0xEA => {
            let off = fetch_imm_u(cpu, bus, op32);
            let seg = cpu.fetch_u16(bus);
            if !cpu.has_fault() {
                if cpu.pm() {
                    if let Err(f) = pm::far_jmp_pm(cpu, bus, seg, off, op32) {
                        cpu.record_fault(f);
                    }
                } else {
                    cpu.load_seg_real(CS, seg);
                    cpu.eip = if op32 || cpu.segs[CS].d_b { off } else { off & 0xFFFF };
                }
            }
            12
        }
        0xEB => {
            let rel = (cpu.fetch_u8_inline(bus) as i8) as i32;
            set_eip_rel(cpu, rel, op32);
            7
        }

        // ---- HLT / CMC / Flag instructions ----
        0xF4 => { cpu.halted = true; 5 }
        0xF5 => { let cf = cpu.flag(FLAG_CF); cpu.set_flag(FLAG_CF, !cf); 2 }
        0xF8 => { cpu.set_flag(FLAG_CF, false); 2 }
        0xF9 => { cpu.set_flag(FLAG_CF, true); 2 }
        0xFA => { cpu.set_flag(FLAG_IF, false); 3 }
        0xFB => {
            cpu.set_flag(FLAG_IF, true);
            cpu.interrupt_shadow = true;
            cpu.irq_dirty = true;
            3
        }
        0xFC => { cpu.set_flag(FLAG_DF, false); 2 }
        0xFD => { cpu.set_flag(FLAG_DF, true); 2 }

        // ---- Group 3: TEST/NOT/NEG/MUL/IMUL/DIV/IDIV ----
        0xF6 => exec_group3_8(cpu, bus, start_eip, addr32, seg_override),
        0xF7 => exec_group3_u(cpu, bus, start_eip, op32, addr32, seg_override),

        // ---- Group 4: INC/DEC r/m8 ----
        0xFE => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            match m.reg {
                0 => {
                    let old = read_rm8(cpu, bus, m.loc);
                    let v = alu_inc8(cpu, old);
                    write_rm8(cpu, bus, m.loc, v);
                    4
                }
                1 => {
                    let old = read_rm8(cpu, bus, m.loc);
                    let v = alu_dec8(cpu, old);
                    write_rm8(cpu, bus, m.loc, v);
                    4
                }
                _ => {
                    cpu.raise_exception(bus, VEC_UD, start_eip);
                    12
                }
            }
        }

        // ---- Group 5: INC/DEC/CALL/JMP/PUSH ----
        0xFF => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            match m.reg {
                0 => {
                    let v = read_op_u(cpu, bus, m.loc, op32);
                    let r = if op32 { alu_inc32(cpu, v) } else { alu_inc16(cpu, v as u16) as u32 };
                    write_op_u(cpu, bus, m.loc, r, op32);
                    4
                }
                1 => {
                    let v = read_op_u(cpu, bus, m.loc, op32);
                    let r = if op32 { alu_dec32(cpu, v) } else { alu_dec16(cpu, v as u16) as u32 };
                    write_op_u(cpu, bus, m.loc, r, op32);
                    4
                }
                2 => {
                    let target = read_op_u(cpu, bus, m.loc, op32);
                    let ret = cpu.eip;
                    push_op(cpu, bus, ret, op32);
                    cpu.eip = if op32 || cpu.segs[CS].d_b { target } else { target & 0xFFFF };
                    10
                }
                3 => {
                    if let RmLoc::Mem { seg, offset } = m.loc {
                        let off = if op32 {
                            cpu.mem_read_u32(bus, seg, offset)
                        } else {
                            cpu.mem_read_u16(bus, seg, offset) as u32
                        };
                        let sel = cpu.mem_read_u16(bus, seg, offset.wrapping_add(if op32 { 4 } else { 2 }));
                        if !cpu.has_fault() {
                            if cpu.pm() {
                                if let Err(f) = pm::far_call_pm(cpu, bus, sel, off, op32) {
                                    cpu.record_fault(f);
                                }
                            } else {
                                let ret_cs = cpu.segs[CS].selector as u32;
                                let ret_ip = cpu.eip;
                                push_op(cpu, bus, ret_cs, op32);
                                push_op(cpu, bus, ret_ip, op32);
                                cpu.load_seg_real(CS, sel);
                                cpu.eip = if op32 || cpu.segs[CS].d_b { off } else { off & 0xFFFF };
                            }
                        }
                        20
                    } else {
                        cpu.raise_exception(bus, VEC_UD, start_eip);
                        12
                    }
                }
                4 => {
                    let target = read_op_u(cpu, bus, m.loc, op32);
                    cpu.eip = if op32 || cpu.segs[CS].d_b { target } else { target & 0xFFFF };
                    10
                }
                5 => {
                    if let RmLoc::Mem { seg, offset } = m.loc {
                        let off = if op32 {
                            cpu.mem_read_u32(bus, seg, offset)
                        } else {
                            cpu.mem_read_u16(bus, seg, offset) as u32
                        };
                        let sel = cpu.mem_read_u16(bus, seg, offset.wrapping_add(if op32 { 4 } else { 2 }));
                        if !cpu.has_fault() {
                            if cpu.pm() {
                                if let Err(f) = pm::far_jmp_pm(cpu, bus, sel, off, op32) {
                                    cpu.record_fault(f);
                                }
                            } else {
                                cpu.load_seg_real(CS, sel);
                                cpu.eip = if op32 || cpu.segs[CS].d_b { off } else { off & 0xFFFF };
                            }
                        }
                        15
                    } else {
                        cpu.raise_exception(bus, VEC_UD, start_eip);
                        12
                    }
                }
                6 => {
                    let val = read_op_u(cpu, bus, m.loc, op32);
                    push_op(cpu, bus, val, op32);
                    4
                }
                _ => {
                    cpu.raise_exception(bus, VEC_UD, start_eip);
                    12
                }
            }
        }

        // ---- Undefined / reserved 1-byte opcodes ----
        _ => {
            cpu.raise_exception(bus, VEC_UD, start_eip);
            12
        }
    }
        };
        if cpu.has_fault {
            handle_pending_fault(cpu, bus, start_eip, start_esp);
        }
        slice_cycles = slice_cycles.wrapping_add(cyc);
    }
    slice_cycles
}

#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
fn exec_group3_8(cpu: &mut Cpu, bus: &mut impl Bus, start_eip: u32, addr32: bool, seg_override: Option<usize>) -> u32 {
    let m = decode_modrm(cpu, bus, addr32, seg_override);
    match m.reg {
        0 | 1 => {
            let imm = cpu.fetch_u8(bus);
            let r = read_rm8(cpu, bus, m.loc) & imm;
            alu_logic8(cpu, r);
            4
        }
        2 => {
            let v = !read_rm8(cpu, bus, m.loc);
            write_rm8(cpu, bus, m.loc, v);
            4
        }
        3 => {
            let old = read_rm8(cpu, bus, m.loc);
            let v = alu_neg8(cpu, old);
            write_rm8(cpu, bus, m.loc, v);
            4
        }
        4 => {
            let prod = (cpu.al() as u16) * (read_rm8(cpu, bus, m.loc) as u16);
            cpu.set_ax(prod);
            let ov = (prod >> 8) != 0;
            cpu.set_flag(FLAG_CF, ov);
            cpu.set_flag(FLAG_OF, ov);
            9
        }
        5 => {
            let prod = (cpu.al() as i8 as i16) * (read_rm8(cpu, bus, m.loc) as i8 as i16);
            cpu.set_ax(prod as u16);
            let ov = prod != ((prod as i8) as i16);
            cpu.set_flag(FLAG_CF, ov);
            cpu.set_flag(FLAG_OF, ov);
            9
        }
        6 => {
            let div = read_rm8(cpu, bus, m.loc) as u16;
            if div == 0 {
                cpu.raise_exception(bus, VEC_DE, start_eip);
                return 14;
            }
            let num = cpu.ax();
            let q = num / div;
            let r = num % div;
            if q > 0xFF {
                cpu.raise_exception(bus, VEC_DE, start_eip);
                return 14;
            }
            cpu.set_al(q as u8);
            cpu.set_ah(r as u8);
            14
        }
        _ => {
            let div = read_rm8(cpu, bus, m.loc) as i8 as i16;
            if div == 0 {
                cpu.raise_exception(bus, VEC_DE, start_eip);
                return 19;
            }
            let num = cpu.ax() as i16;
            if num == i16::MIN && div == -1 {
                cpu.raise_exception(bus, VEC_DE, start_eip);
                return 19;
            }
            let q = num / div;
            let r = num % div;
            if q < -128 || q > 127 {
                cpu.raise_exception(bus, VEC_DE, start_eip);
                return 19;
            }
            cpu.set_al(q as i8 as u8);
            cpu.set_ah(r as i8 as u8);
            19
        }
    }
}

#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
fn exec_group3_u(
    cpu: &mut Cpu,
    bus: &mut impl Bus,
    start_eip: u32,
    op32: bool,
    addr32: bool,
    seg_override: Option<usize>,
) -> u32 {
    let m = decode_modrm(cpu, bus, addr32, seg_override);
    match m.reg {
        0 | 1 => {
            let imm = fetch_imm_u(cpu, bus, op32);
            let r = read_op_u(cpu, bus, m.loc, op32) & imm;
            alu_logic(cpu, r, if op32 { 0x8000_0000 } else { 0x8000 });
            4
        }
        2 => {
            let v = !read_op_u(cpu, bus, m.loc, op32);
            write_op_u(cpu, bus, m.loc, v, op32);
            4
        }
        3 => {
            let v = read_op_u(cpu, bus, m.loc, op32);
            let r = if op32 { alu_neg32(cpu, v) } else { alu_neg16(cpu, v as u16) as u32 };
            write_op_u(cpu, bus, m.loc, r, op32);
            4
        }
        4 => {
            let a = read_reg_u(cpu, EAX, op32);
            let b = read_op_u(cpu, bus, m.loc, op32);
            mul_unsigned(cpu, a, b, op32);
            12
        }
        5 => {
            let a = read_reg_u(cpu, EAX, op32);
            let b = read_op_u(cpu, bus, m.loc, op32);
            imul_wide(cpu, a, b, op32);
            12
        }
        6 => {
            let div = read_op_u(cpu, bus, m.loc, op32);
            if div == 0 {
                cpu.raise_exception(bus, VEC_DE, start_eip);
                return 22;
            }
            if op32 {
                let num = ((cpu.edx() as u64) << 32) | (cpu.eax() as u64);
                let d = div as u64;
                let q = num / d;
                let r = num % d;
                if q > u32::MAX as u64 {
                    cpu.raise_exception(bus, VEC_DE, start_eip);
                    return 38;
                }
                cpu.set_eax(q as u32);
                cpu.set_edx(r as u32);
                38
            } else {
                let num = ((cpu.dx() as u32) << 16) | (cpu.ax() as u32);
                let q = num / div;
                let r = num % div;
                if q > u16::MAX as u32 {
                    cpu.raise_exception(bus, VEC_DE, start_eip);
                    return 22;
                }
                cpu.set_ax(q as u16);
                cpu.set_dx(r as u16);
                22
            }
        }
        _ => {
            let div_u = read_op_u(cpu, bus, m.loc, op32);
            if div_u == 0 {
                cpu.raise_exception(bus, VEC_DE, start_eip);
                return 25;
            }
            if op32 {
                let num = (((cpu.edx() as u64) << 32) | (cpu.eax() as u64)) as i64;
                let d = (div_u as i32) as i64;
                if num == i64::MIN && d == -1 {
                    cpu.raise_exception(bus, VEC_DE, start_eip);
                    return 43;
                }
                let q = num / d;
                let r = num % d;
                if q < i32::MIN as i64 || q > i32::MAX as i64 {
                    cpu.raise_exception(bus, VEC_DE, start_eip);
                    return 43;
                }
                cpu.set_eax(q as i32 as u32);
                cpu.set_edx(r as i32 as u32);
                43
            } else {
                let num = (((cpu.dx() as u32) << 16) | (cpu.ax() as u32)) as i32;
                let d = (div_u as u16 as i16) as i32;
                if num == i32::MIN && d == -1 {
                    cpu.raise_exception(bus, VEC_DE, start_eip);
                    return 25;
                }
                let q = num / d;
                let r = num % d;
                if q < i16::MIN as i32 || q > i16::MAX as i32 {
                    cpu.raise_exception(bus, VEC_DE, start_eip);
                    return 25;
                }
                cpu.set_ax(q as i16 as u16);
                cpu.set_dx(r as i16 as u16);
                25
            }
        }
    }
}

#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
fn exec_0f(
    cpu: &mut Cpu,
    bus: &mut impl Bus,
    op2: u8,
    start_eip: u32,
    op32: bool,
    addr32: bool,
    seg_override: Option<usize>,
) -> u32 {
    match op2 {
        // ---- 0F 00: SLDT / STR / LLDT / LTR / VERR / VERW ----
        0x00 => {
            if !cpu.pm() {
                cpu.raise_exception(bus, VEC_UD, start_eip);
                return 12;
            }
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            match m.reg {
                0 => { write_rm16(cpu, bus, m.loc, cpu.ldtr.selector); 4 }
                1 => { write_rm16(cpu, bus, m.loc, cpu.tr.selector); 4 }
                2 => {
                    let sel = read_rm16(cpu, bus, m.loc);
                    if !cpu.has_fault() {
                        if let Err(f) = pm::load_ldtr(cpu, bus, sel) { cpu.record_fault(f); }
                    }
                    10
                }
                3 => {
                    let sel = read_rm16(cpu, bus, m.loc);
                    if !cpu.has_fault() {
                        if let Err(f) = pm::load_tr(cpu, bus, sel) { cpu.record_fault(f); }
                    }
                    10
                }
                4 => {
                    let sel = read_rm16(cpu, bus, m.loc);
                    if !cpu.has_fault() { pm::verr(cpu, bus, sel); }
                    6
                }
                5 => {
                    let sel = read_rm16(cpu, bus, m.loc);
                    if !cpu.has_fault() { pm::verw(cpu, bus, sel); }
                    6
                }
                _ => {
                    cpu.raise_exception(bus, VEC_UD, start_eip);
                    12
                }
            }
        }

        // ---- 0F 01: SGDT/SIDT/LGDT/LIDT/SMSW/LMSW/INVLPG ----
        0x01 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            match m.reg {
                0 => {
                    // SGDT
                    if let RmLoc::Mem { seg, offset } = m.loc {
                        cpu.mem_write_u16(bus, seg, offset, cpu.gdtr.limit);
                        let base = if op32 { cpu.gdtr.base } else { cpu.gdtr.base & 0x00FF_FFFF };
                        cpu.mem_write_u32(bus, seg, offset.wrapping_add(2), base);
                        9
                    } else {
                        cpu.raise_exception(bus, VEC_UD, start_eip);
                        12
                    }
                }
                1 => {
                    // SIDT
                    if let RmLoc::Mem { seg, offset } = m.loc {
                        cpu.mem_write_u16(bus, seg, offset, cpu.idtr.limit);
                        let base = if op32 { cpu.idtr.base } else { cpu.idtr.base & 0x00FF_FFFF };
                        cpu.mem_write_u32(bus, seg, offset.wrapping_add(2), base);
                        9
                    } else {
                        cpu.raise_exception(bus, VEC_UD, start_eip);
                        12
                    }
                }
                2 => {
                    // LGDT
                    if let RmLoc::Mem { seg, offset } = m.loc {
                        let limit = cpu.mem_read_u16(bus, seg, offset);
                        let raw_base = cpu.mem_read_u32(bus, seg, offset.wrapping_add(2));
                        cpu.gdtr.limit = limit;
                        cpu.gdtr.base = if op32 { raw_base } else { raw_base & 0x00FF_FFFF };
                        11
                    } else {
                        cpu.raise_exception(bus, VEC_UD, start_eip);
                        12
                    }
                }
                3 => {
                    // LIDT
                    if let RmLoc::Mem { seg, offset } = m.loc {
                        let limit = cpu.mem_read_u16(bus, seg, offset);
                        let raw_base = cpu.mem_read_u32(bus, seg, offset.wrapping_add(2));
                        cpu.idtr.limit = limit;
                        cpu.idtr.base = if op32 { raw_base } else { raw_base & 0x00FF_FFFF };
                        11
                    } else {
                        cpu.raise_exception(bus, VEC_UD, start_eip);
                        12
                    }
                }
                4 => {
                    // SMSW
                    let msw = cpu.cr[0] as u16;
                    write_rm16(cpu, bus, m.loc, msw);
                    4
                }
                6 => {
                    // LMSW (cannot clear PE bit 0)
                    let msw = read_rm16(cpu, bus, m.loc) as u32;
                    let pe = cpu.cr[0] & 1;
                    cpu.cr[0] = (cpu.cr[0] & 0xFFFF_FFF0) | ((msw & 0x000F) | pe);
                    10
                }
                7 => {
                    // INVLPG (486+)
                    if let RmLoc::Mem { seg, offset } = m.loc {
                        let lin = cpu.linear_addr(seg, offset);
                        cpu.invlpg(lin);
                    }
                    6
                }
                _ => {
                    cpu.raise_exception(bus, VEC_UD, start_eip);
                    12
                }
            }
        }

        // ---- 0F 02: LAR / 0F 03: LSL / 0F 06: CLTS ----
        0x02 => {
            if !cpu.pm() {
                cpu.raise_exception(bus, VEC_UD, start_eip);
                return 12;
            }
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let sel = read_rm16(cpu, bus, m.loc);
            if !cpu.has_fault() {
                if let Some(ar) = pm::lar(cpu, bus, sel) {
                    cpu.set_flag(FLAG_ZF, true);
                    write_reg_u(cpu, m.reg as usize, ar, op32);
                } else {
                    cpu.set_flag(FLAG_ZF, false);
                }
            }
            10
        }
        0x03 => {
            if !cpu.pm() {
                cpu.raise_exception(bus, VEC_UD, start_eip);
                return 12;
            }
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let sel = read_rm16(cpu, bus, m.loc);
            if !cpu.has_fault() {
                if let Some(lim) = pm::lsl(cpu, bus, sel) {
                    cpu.set_flag(FLAG_ZF, true);
                    write_reg_u(cpu, m.reg as usize, lim, op32);
                } else {
                    cpu.set_flag(FLAG_ZF, false);
                }
            }
            10
        }
        0x06 => {
            // CLTS (clear CR0.TS bit 3)
            if cpu.pm() && cpu.cpl != 0 {
                cpu.record_fault(CpuFault::new(VEC_GP, Some(0)));
            } else {
                cpu.cr[0] &= !0x08;
            }
            5
        }

        // ---- 0F 20..23: MOV CRn / DRn ----
        0x20 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            if let RmLoc::Reg(r) = m.loc {
                if (m.reg as usize) < 4 {
                    cpu.set_reg32(r as usize, cpu.cr[m.reg as usize]);
                    return 6;
                }
            }
            cpu.raise_exception(bus, VEC_UD, start_eip);
            12
        }
        0x21 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            if let RmLoc::Reg(r) = m.loc {
                cpu.set_reg32(r as usize, cpu.dr[m.reg as usize]);
                return 6;
            }
            cpu.raise_exception(bus, VEC_UD, start_eip);
            12
        }
        0x22 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            if let RmLoc::Reg(r) = m.loc {
                if cpu.pm() && cpu.cpl != 0 {
                    cpu.record_fault(CpuFault::new(VEC_GP, Some(0)));
                    return 12;
                }
                let cr_idx = m.reg as usize;
                if cr_idx < 4 {
                    cpu.cr[cr_idx] = cpu.reg32(r as usize);
                    if cr_idx == 0 || cr_idx == 3 {
                        cpu.tlb_flush();
                    }
                    return 10;
                }
            }
            cpu.raise_exception(bus, VEC_UD, start_eip);
            12
        }
        0x23 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            if let RmLoc::Reg(r) = m.loc {
                cpu.dr[m.reg as usize] = cpu.reg32(r as usize);
                return 10;
            }
            cpu.raise_exception(bus, VEC_UD, start_eip);
            12
        }

        // ---- 0F 80..8F: Jcc rel16/32 ----
        0x80..=0x8F => {
            let rel = if op32 { cpu.fetch_u32(bus) as i32 } else { (cpu.fetch_u16(bus) as i16) as i32 };
            if cpu.cond(op2 & 0x0F) {
                set_eip_rel(cpu, rel, op32);
                7
            } else {
                3
            }
        }

        // ---- 0F 90..9F: SETcc r/m8 ----
        0x90..=0x9F => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let v = if cpu.cond(op2 & 0x0F) { 1 } else { 0 };
            write_rm8(cpu, bus, m.loc, v);
            4
        }

        // ---- 0F A0/A1/A8/A9: PUSH/POP FS/GS ----
        0xA0 => { push_op(cpu, bus, cpu.segs[FS].selector as u32, op32); 2 }
        0xA1 => {
            let v = pop_op(cpu, bus, op32) as u16;
            if !cpu.has_fault() {
                if let Err(f) = pm::load_seg(cpu, bus, FS, v) { cpu.record_fault(f); }
            }
            4
        }
        0xA8 => { push_op(cpu, bus, cpu.segs[GS].selector as u32, op32); 2 }
        0xA9 => {
            let v = pop_op(cpu, bus, op32) as u16;
            if !cpu.has_fault() {
                if let Err(f) = pm::load_seg(cpu, bus, GS, v) { cpu.record_fault(f); }
            }
            4
        }

        // ---- 0F A3/AB/B3/BB: BT/BTS/BTR/BTC r/m, r ----
        0xA3 | 0xAB | 0xB3 | 0xBB => {
            let b_op = (op2 - 0xA3) >> 3;
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let bit_idx = if op32 {
                cpu.reg32(m.reg as usize) as i32
            } else {
                (cpu.reg16(m.reg as usize) as i16) as i32
            };
            exec_bit_op(cpu, bus, b_op, m.loc, bit_idx, op32, false);
            6
        }

        // ---- 0F BA: BT/BTS/BTR/BTC r/m, imm8 ----
        0xBA => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let imm = cpu.fetch_u8(bus);
            if m.reg < 4 {
                cpu.raise_exception(bus, VEC_UD, start_eip);
                return 12;
            }
            exec_bit_op(cpu, bus, m.reg - 4, m.loc, imm as i32, op32, true);
            6
        }

        // ---- 0F A4/A5/AC/AD: SHLD / SHRD ----
        0xA4 | 0xA5 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let count = if op2 == 0xA4 { cpu.fetch_u8(bus) } else { cpu.reg8(1) };
            let dst = read_op_u(cpu, bus, m.loc, op32);
            let src = read_reg_u(cpu, m.reg as usize, op32);
            let res = shift_shld(cpu, dst, src, count, if op32 { 32 } else { 16 });
            write_op_u(cpu, bus, m.loc, res, op32);
            5
        }
        0xAC | 0xAD => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let count = if op2 == 0xAC { cpu.fetch_u8(bus) } else { cpu.reg8(1) };
            let dst = read_op_u(cpu, bus, m.loc, op32);
            let src = read_reg_u(cpu, m.reg as usize, op32);
            let res = shift_shrd(cpu, dst, src, count, if op32 { 32 } else { 16 });
            write_op_u(cpu, bus, m.loc, res, op32);
            5
        }

        // ---- 0F AF: IMUL r, r/m ----
        0xAF => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let a = read_reg_u(cpu, m.reg as usize, op32);
            let b = read_op_u(cpu, bus, m.loc, op32);
            let r = imul_trunc(cpu, a, b, op32);
            write_reg_u(cpu, m.reg as usize, r, op32);
            12
        }

        // ---- 0F B0/B1: CMPXCHG (486+) ----
        0xB0 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let dst = read_rm8(cpu, bus, m.loc);
            let al = cpu.al();
            let _ = alu_sub8(cpu, al, dst);
            if !cpu.has_fault() {
                if al == dst {
                    let src = cpu.reg8(m.reg);
                    write_rm8(cpu, bus, m.loc, src);
                } else {
                    cpu.set_al(dst);
                }
            }
            6
        }
        0xB1 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let dst = read_op_u(cpu, bus, m.loc, op32);
            let acc = read_reg_u(cpu, EAX, op32);
            let _ = alu_op_u(cpu, 7, acc, dst, op32);
            if !cpu.has_fault() {
                if acc == dst {
                    let src = read_reg_u(cpu, m.reg as usize, op32);
                    write_op_u(cpu, bus, m.loc, src, op32);
                } else {
                    write_reg_u(cpu, EAX, dst, op32);
                }
            }
            6
        }

        // ---- 0F B2/B4/B5: LSS / LFS / LGS ----
        0xB2 | 0xB4 | 0xB5 => {
            let target_seg = match op2 {
                0xB2 => SS,
                0xB4 => FS,
                _ => GS,
            };
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            if let RmLoc::Mem { seg, offset } = m.loc {
                let off = if op32 {
                    cpu.mem_read_u32(bus, seg, offset)
                } else {
                    cpu.mem_read_u16(bus, seg, offset) as u32
                };
                let sel = cpu.mem_read_u16(bus, seg, offset.wrapping_add(if op32 { 4 } else { 2 }));
                if !cpu.has_fault() {
                    if let Err(f) = pm::load_seg(cpu, bus, target_seg, sel) {
                        cpu.record_fault(f);
                    } else {
                        write_reg_u(cpu, m.reg as usize, off, op32);
                        if target_seg == SS {
                            cpu.interrupt_shadow = true;
                        }
                    }
                }
                7
            } else {
                cpu.raise_exception(bus, VEC_UD, start_eip);
                12
            }
        }

        // ---- 0F B6/B7: MOVZX ----
        0xB6 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let v = read_rm8(cpu, bus, m.loc) as u32;
            write_reg_u(cpu, m.reg as usize, v, op32);
            3
        }
        0xB7 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let v = read_rm16(cpu, bus, m.loc) as u32;
            write_reg_u(cpu, m.reg as usize, v, op32);
            3
        }

        // ---- 0F BE/BF: MOVSX ----
        0xBE => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let v = (read_rm8(cpu, bus, m.loc) as i8) as i32 as u32;
            write_reg_u(cpu, m.reg as usize, v, op32);
            3
        }
        0xBF => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let v = (read_rm16(cpu, bus, m.loc) as i16) as i32 as u32;
            write_reg_u(cpu, m.reg as usize, v, op32);
            3
        }

        // ---- 0F BC/BD: BSF / BSR ----
        0xBC => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let v = read_op_u(cpu, bus, m.loc, op32);
            if v == 0 {
                cpu.set_flag(FLAG_ZF, true);
            } else {
                cpu.set_flag(FLAG_ZF, false);
                write_reg_u(cpu, m.reg as usize, v.trailing_zeros(), op32);
            }
            10
        }
        0xBD => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let v = read_op_u(cpu, bus, m.loc, op32);
            if v == 0 {
                cpu.set_flag(FLAG_ZF, true);
            } else {
                cpu.set_flag(FLAG_ZF, false);
                let msb = 31 - v.leading_zeros();
                write_reg_u(cpu, m.reg as usize, msb, op32);
            }
            10
        }

        // ---- 0F C0/C1: XADD (486+) ----
        0xC0 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let dst = read_rm8(cpu, bus, m.loc);
            let src = cpu.reg8(m.reg);
            let sum = alu_add8(cpu, dst, src);
            if !cpu.has_fault() {
                cpu.set_reg8(m.reg, dst);
                write_rm8(cpu, bus, m.loc, sum);
            }
            6
        }
        0xC1 => {
            let m = decode_modrm(cpu, bus, addr32, seg_override);
            let dst = read_op_u(cpu, bus, m.loc, op32);
            let src = read_reg_u(cpu, m.reg as usize, op32);
            let (sum, _) = alu_op_u(cpu, 0, dst, src, op32);
            if !cpu.has_fault() {
                write_reg_u(cpu, m.reg as usize, dst, op32);
                write_op_u(cpu, bus, m.loc, sum, op32);
            }
            6
        }

        // ---- 0F C8..CF: BSWAP r32 (486+) ----
        0xC8..=0xCF => {
            let r = (op2 & 7) as usize;
            let v = cpu.reg32(r).swap_bytes();
            cpu.set_reg32(r, v);
            2
        }

        _ => {
            cpu.raise_exception(bus, VEC_UD, start_eip);
            12
        }
    }
}

// ---- String & I/O string helpers ----

#[inline(always)]
fn resolve_string_page(
    cpu: &mut Cpu,
    bus: &mut impl Bus,
    lin: u32,
    is_write: bool,
) -> Result<(u32, *mut u8), CpuFault> {
    if !cpu.paging_enabled() {
        let phys_page = lin & 0xFFFF_F000;
        let hp = Cpu::resolve_ram_page(bus, phys_page);
        if !hp.is_null() {
            return Ok((lin, hp));
        }
        let (lfb_base, lfb_ptr, lfb_len) = bus.fast_lfb();
        if !lfb_ptr.is_null() && phys_page >= lfb_base {
            let off = (phys_page - lfb_base) as usize;
            if off + 4096 <= lfb_len {
                return Ok((lin, unsafe { lfb_ptr.add(off) }));
            }
        }
        return Ok((lin, core::ptr::null_mut()));
    }
    mmu::translate_page_fast(cpu, bus, lin, is_write, cpu.is_user())
}

#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
fn exec_movs(cpu: &mut Cpu, bus: &mut impl Bus, rep: RepMode, addr32: bool, src_seg: usize, width: usize) -> u32 {
    let df = cpu.flag(FLAG_DF);
    let step = if df { -(width as i32) } else { width as i32 };
    let wshift: u32 = width.trailing_zeros();
    let mut cycles = 0u32;
    loop {
        if rep != RepMode::None && !check_counter_nonzero(cpu, addr32) {
            break;
        }
        if rep != RepMode::None
            && !df
            && bus.fast_ram_ok()
            && cpu.a20_mask == 0xFFFF_FFFF
            && !cpu.has_fault()
        {
            let count = get_idx(cpu, ECX, addr32) as usize;
            let s = get_idx(cpu, ESI, addr32);
            let d = get_idx(cpu, EDI, addr32);
            let s_lin = cpu.linear_addr_fast(src_seg, s);
            let d_lin = cpu.linear_addr_fast(ES, d);
            let s_off = (s_lin & 0xFFF) as usize;
            let d_off = (d_lin & 0xFFF) as usize;
            let s_page_n = (4096 - s_off) >> wshift;
            let d_page_n = (4096 - d_off) >> wshift;
            let wrap_n = if addr32 {
                let sw = if s > 0xFFFF_F000 { (0u32.wrapping_sub(s) >> wshift) as usize } else { 4096 };
                let dw = if d > 0xFFFF_F000 { (0u32.wrapping_sub(d) >> wshift) as usize } else { 4096 };
                sw.min(dw)
            } else {
                let sw = ((0x10000 - (s & 0xFFFF)) as usize) >> wshift;
                let dw = ((0x10000 - (d & 0xFFFF)) as usize) >> wshift;
                sw.min(dw)
            };
            let n = count.min(s_page_n).min(d_page_n).min(wrap_n);
            if n > 0 {
                let s_res = resolve_string_page(cpu, bus, s_lin, false);
                let (s_phys, s_hp) = match s_res {
                    Ok(v) => v,
                    Err(f) => {
                        cpu.record_fault(f);
                        break;
                    }
                };
                let d_res = resolve_string_page(cpu, bus, d_lin, true);
                let (d_phys, d_hp) = match d_res {
                    Ok(v) => v,
                    Err(f) => {
                        cpu.record_fault(f);
                        break;
                    }
                };
                let bytes = n * width;
                let s_page = s_phys & 0xFFFF_F000;
                let d_page = d_phys & 0xFFFF_F000;
                let fwd_overlap = s_page == d_page && d_off > s_off && d_off < s_off + bytes;
                if !s_hp.is_null() && !d_hp.is_null() && !fwd_overlap {
                    cpu.check_smc_page(d_page);
                    unsafe {
                        let sp = s_hp.add(s_off);
                        let dp = d_hp.add(d_off);
                        if s_page == d_page {
                            core::ptr::copy(sp, dp, bytes);
                        } else {
                            core::ptr::copy_nonoverlapping(sp, dp, bytes);
                        }
                    }
                    let delta = bytes as u32;
                    if addr32 {
                        cpu.regs[ECX] = cpu.regs[ECX].wrapping_sub(n as u32);
                        cpu.regs[ESI] = cpu.regs[ESI].wrapping_add(delta);
                        cpu.regs[EDI] = cpu.regs[EDI].wrapping_add(delta);
                    } else {
                        cpu.set_cx(cpu.cx().wrapping_sub(n as u16));
                        cpu.set_si(cpu.si().wrapping_add(delta as u16));
                        cpu.set_di(cpu.di().wrapping_add(delta as u16));
                    }
                    cycles = cycles.saturating_add((n as u32).saturating_mul(4));
                    continue;
                }
            }
        }
        let s = get_idx(cpu, ESI, addr32);
        let d = get_idx(cpu, EDI, addr32);
        match width {
            1 => {
                let v = cpu.mem_read_u8(bus, src_seg, s);
                cpu.mem_write_u8(bus, ES, d, v);
            }
            2 => {
                let v = cpu.mem_read_u16(bus, src_seg, s);
                cpu.mem_write_u16(bus, ES, d, v);
            }
            _ => {
                let v = cpu.mem_read_u32(bus, src_seg, s);
                cpu.mem_write_u32(bus, ES, d, v);
            }
        }
        if cpu.has_fault() {
            break;
        }
        if rep != RepMode::None {
            step_counter(cpu, addr32);
        }
        inc_idx(cpu, ESI, step, addr32);
        inc_idx(cpu, EDI, step, addr32);
        cycles = cycles.saturating_add(4);
        if rep == RepMode::None {
            break;
        }
    }
    cycles.max(2)
}

#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
fn exec_stos(cpu: &mut Cpu, bus: &mut impl Bus, rep: RepMode, addr32: bool, width: usize) -> u32 {
    let df = cpu.flag(FLAG_DF);
    let step = if df { -(width as i32) } else { width as i32 };
    let wshift: u32 = width.trailing_zeros();
    let mut cycles = 0u32;
    loop {
        if rep != RepMode::None && !check_counter_nonzero(cpu, addr32) {
            break;
        }
        if rep != RepMode::None
            && !df
            && bus.fast_ram_ok()
            && cpu.a20_mask == 0xFFFF_FFFF
            && !cpu.has_fault()
        {
            let count = get_idx(cpu, ECX, addr32) as usize;
            let d = get_idx(cpu, EDI, addr32);
            let d_lin = cpu.linear_addr_fast(ES, d);
            let d_off = (d_lin & 0xFFF) as usize;
            let d_page_n = (4096 - d_off) >> wshift;
            let wrap_n = if addr32 {
                if d > 0xFFFF_F000 { (0u32.wrapping_sub(d) >> wshift) as usize } else { 4096 }
            } else {
                ((0x10000 - (d & 0xFFFF)) as usize) >> wshift
            };
            let n = count.min(d_page_n).min(wrap_n);
            if n > 0 {
                let (d_phys, d_hp) = match resolve_string_page(cpu, bus, d_lin, true) {
                    Ok(v) => v,
                    Err(f) => {
                        cpu.record_fault(f);
                        break;
                    }
                };
                if !d_hp.is_null() {
                    let bytes = n * width;
                    cpu.check_smc_page(d_phys & 0xFFFF_F000);
                    unsafe {
                        let dp = d_hp.add(d_off);
                        match width {
                            1 => core::ptr::write_bytes(dp, cpu.al(), n),
                            2 => {
                                let v = cpu.ax();
                                if v == 0 {
                                    core::ptr::write_bytes(dp, 0, bytes);
                                } else {
                                    for i in 0..n {
                                        Cpu::write_u16_le_ptr(dp.add(i * 2), v);
                                    }
                                }
                            }
                            _ => {
                                let v = cpu.eax();
                                let b0 = v as u8;
                                if v == (b0 as u32).wrapping_mul(0x0101_0101) {
                                    core::ptr::write_bytes(dp, b0, bytes);
                                } else {
                                    for i in 0..n {
                                        Cpu::write_u32_le_ptr(dp.add(i * 4), v);
                                    }
                                }
                            }
                        }
                    }
                    let delta = bytes as u32;
                    if addr32 {
                        cpu.regs[ECX] = cpu.regs[ECX].wrapping_sub(n as u32);
                        cpu.regs[EDI] = cpu.regs[EDI].wrapping_add(delta);
                    } else {
                        cpu.set_cx(cpu.cx().wrapping_sub(n as u16));
                        cpu.set_di(cpu.di().wrapping_add(delta as u16));
                    }
                    cycles = cycles.saturating_add((n as u32).saturating_mul(3));
                    continue;
                }
            }
        }
        let d = get_idx(cpu, EDI, addr32);
        match width {
            1 => cpu.mem_write_u8(bus, ES, d, cpu.al()),
            2 => cpu.mem_write_u16(bus, ES, d, cpu.ax()),
            _ => cpu.mem_write_u32(bus, ES, d, cpu.eax()),
        }
        if cpu.has_fault() {
            break;
        }
        if rep != RepMode::None {
            step_counter(cpu, addr32);
        }
        inc_idx(cpu, EDI, step, addr32);
        cycles = cycles.saturating_add(3);
        if rep == RepMode::None {
            break;
        }
    }
    cycles.max(2)
}

fn exec_lods(cpu: &mut Cpu, bus: &mut impl Bus, rep: RepMode, addr32: bool, src_seg: usize, width: usize) -> u32 {
    let step = if cpu.flag(FLAG_DF) { -(width as i32) } else { width as i32 };
    let mut cycles = 0u32;
    loop {
        if rep != RepMode::None && !check_counter_nonzero(cpu, addr32) {
            break;
        }
        let s = get_idx(cpu, ESI, addr32);
        match width {
            1 => {
                let v = cpu.mem_read_u8(bus, src_seg, s);
                if cpu.has_fault() { break; }
                cpu.set_al(v);
            }
            2 => {
                let v = cpu.mem_read_u16(bus, src_seg, s);
                if cpu.has_fault() { break; }
                cpu.set_ax(v);
            }
            _ => {
                let v = cpu.mem_read_u32(bus, src_seg, s);
                if cpu.has_fault() { break; }
                cpu.set_eax(v);
            }
        }
        if rep != RepMode::None {
            step_counter(cpu, addr32);
        }
        inc_idx(cpu, ESI, step, addr32);
        cycles = cycles.saturating_add(3);
        if rep == RepMode::None {
            break;
        }
    }
    cycles.max(2)
}

fn exec_cmps(cpu: &mut Cpu, bus: &mut impl Bus, rep: RepMode, addr32: bool, src_seg: usize, width: usize) -> u32 {
    let step = if cpu.flag(FLAG_DF) { -(width as i32) } else { width as i32 };
    let mut cycles = 0u32;
    loop {
        if rep != RepMode::None && !check_counter_nonzero(cpu, addr32) {
            break;
        }
        let s = get_idx(cpu, ESI, addr32);
        let d = get_idx(cpu, EDI, addr32);
        match width {
            1 => {
                let a = cpu.mem_read_u8(bus, src_seg, s);
                let b = cpu.mem_read_u8(bus, ES, d);
                if cpu.has_fault() { break; }
                let _ = alu_sub8(cpu, a, b);
            }
            2 => {
                let a = cpu.mem_read_u16(bus, src_seg, s);
                let b = cpu.mem_read_u16(bus, ES, d);
                if cpu.has_fault() { break; }
                let _ = alu_sub16(cpu, a, b);
            }
            _ => {
                let a = cpu.mem_read_u32(bus, src_seg, s);
                let b = cpu.mem_read_u32(bus, ES, d);
                if cpu.has_fault() { break; }
                let _ = alu_sub32(cpu, a, b);
            }
        }
        if rep != RepMode::None {
            step_counter(cpu, addr32);
        }
        inc_idx(cpu, ESI, step, addr32);
        inc_idx(cpu, EDI, step, addr32);
        cycles = cycles.saturating_add(6);
        match rep {
            RepMode::None => break,
            RepMode::RepZ if !cpu.flag(FLAG_ZF) => break,
            RepMode::RepNZ if cpu.flag(FLAG_ZF) => break,
            _ => {}
        }
    }
    cycles.max(2)
}

fn exec_scas(cpu: &mut Cpu, bus: &mut impl Bus, rep: RepMode, addr32: bool, width: usize) -> u32 {
    let step = if cpu.flag(FLAG_DF) { -(width as i32) } else { width as i32 };
    let mut cycles = 0u32;
    loop {
        if rep != RepMode::None && !check_counter_nonzero(cpu, addr32) {
            break;
        }
        let d = get_idx(cpu, EDI, addr32);
        match width {
            1 => {
                let b = cpu.mem_read_u8(bus, ES, d);
                if cpu.has_fault() { break; }
                let _ = alu_sub8(cpu, cpu.al(), b);
            }
            2 => {
                let b = cpu.mem_read_u16(bus, ES, d);
                if cpu.has_fault() { break; }
                let _ = alu_sub16(cpu, cpu.ax(), b);
            }
            _ => {
                let b = cpu.mem_read_u32(bus, ES, d);
                if cpu.has_fault() { break; }
                let _ = alu_sub32(cpu, cpu.eax(), b);
            }
        }
        if rep != RepMode::None {
            step_counter(cpu, addr32);
        }
        inc_idx(cpu, EDI, step, addr32);
        cycles = cycles.saturating_add(5);
        match rep {
            RepMode::None => break,
            RepMode::RepZ if !cpu.flag(FLAG_ZF) => break,
            RepMode::RepNZ if cpu.flag(FLAG_ZF) => break,
            _ => {}
        }
    }
    cycles.max(2)
}

fn exec_rep_ins(
    cpu: &mut Cpu,
    bus: &mut impl Bus,
    rep: RepMode,
    addr32: bool,
    width: usize,
    now_cycles: u64,
) -> u32 {
    let step = if cpu.flag(FLAG_DF) { -(width as i32) } else { width as i32 };
    let mut cycles = 0u32;
    loop {
        if rep != RepMode::None && !check_counter_nonzero(cpu, addr32) {
            break;
        }
        bus.set_time(now_cycles);
        let port = cpu.dx();
        let d = get_idx(cpu, EDI, addr32);
        match width {
            1 => {
                let v = bus.io_read_u8(port);
                cpu.mem_write_u8(bus, ES, d, v);
            }
            2 => {
                let v = bus.io_read_u16(port);
                cpu.mem_write_u16(bus, ES, d, v);
            }
            _ => {
                let v = bus.io_read_u32(port);
                cpu.mem_write_u32(bus, ES, d, v);
            }
        }
        if cpu.has_fault() {
            break;
        }
        if rep != RepMode::None {
            step_counter(cpu, addr32);
        }
        inc_idx(cpu, EDI, step, addr32);
        cycles = cycles.saturating_add(10);
        if rep == RepMode::None {
            break;
        }
    }
    cycles.max(2)
}

fn exec_rep_outs(
    cpu: &mut Cpu,
    bus: &mut impl Bus,
    rep: RepMode,
    addr32: bool,
    width: usize,
    src_seg: usize,
    now_cycles: u64,
) -> u32 {
    let step = if cpu.flag(FLAG_DF) { -(width as i32) } else { width as i32 };
    let mut cycles = 0u32;
    loop {
        if rep != RepMode::None && !check_counter_nonzero(cpu, addr32) {
            break;
        }
        bus.set_time(now_cycles);
        let port = cpu.dx();
        let s = get_idx(cpu, ESI, addr32);
        match width {
            1 => {
                let v = cpu.mem_read_u8(bus, src_seg, s);
                if cpu.has_fault() { break; }
                bus.io_write_u8(port, v);
            }
            2 => {
                let v = cpu.mem_read_u16(bus, src_seg, s);
                if cpu.has_fault() { break; }
                bus.io_write_u16(port, v);
            }
            _ => {
                let v = cpu.mem_read_u32(bus, src_seg, s);
                if cpu.has_fault() { break; }
                bus.io_write_u32(port, v);
            }
        }
        cpu.invalidate_fetch_cache();
        cpu.sync_fast_ram(bus);
        if rep != RepMode::None {
            step_counter(cpu, addr32);
        }
        inc_idx(cpu, ESI, step, addr32);
        cycles = cycles.saturating_add(10);
        if rep == RepMode::None {
            break;
        }
    }
    cycles.max(2)
}

