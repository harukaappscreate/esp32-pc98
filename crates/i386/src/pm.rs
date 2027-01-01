//! Intel 80386 protected-mode descriptors, segment loading, TSS stack switching,
//! far control transfers, and IDT exception/interrupt dispatch.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use crate::mmu::CpuFault;
use crate::{
    Bus, Cpu, SegReg, CS, FLAG_IF, FLAG_IOPL_MASK, FLAG_NT, FLAG_RF, FLAG_TF, FLAG_VM, FLAG_ZF, SS,
    VEC_DE, VEC_DF, VEC_GP, VEC_NP, VEC_PF, VEC_SS, VEC_TS,
};

#[derive(Debug, Clone, Copy)]
pub struct RawDesc {
    pub lo: u32,
    pub hi: u32,
    pub addr: u32,
}

impl RawDesc {
    #[inline(always)]
    pub fn access(&self) -> u8 {
        ((self.hi >> 8) & 0xFF) as u8
    }

    #[inline(always)]
    pub fn present(&self) -> bool {
        (self.hi & (1 << 15)) != 0
    }

    #[inline(always)]
    pub fn dpl(&self) -> u8 {
        ((self.hi >> 13) & 3) as u8
    }

    #[inline(always)]
    pub fn is_user_seg(&self) -> bool {
        (self.hi & (1 << 12)) != 0
    }

    #[inline(always)]
    pub fn seg_type(&self) -> u8 {
        ((self.hi >> 8) & 0x0F) as u8
    }

    #[inline(always)]
    pub fn is_code(&self) -> bool {
        self.is_user_seg() && (self.seg_type() & 0x08) != 0
    }

    #[inline(always)]
    pub fn is_conforming(&self) -> bool {
        self.is_code() && (self.seg_type() & 0x04) != 0
    }

    #[inline(always)]
    pub fn is_readable(&self) -> bool {
        !self.is_code() || (self.seg_type() & 0x02) != 0
    }

    #[inline(always)]
    pub fn is_writable(&self) -> bool {
        !self.is_code() && (self.seg_type() & 0x02) != 0
    }

    #[inline(always)]
    pub fn to_seg_reg(&self, selector: u16) -> SegReg {
        let base = (self.lo >> 16) | ((self.hi & 0xFF) << 16) | (self.hi & 0xFF00_0000);
        let raw_limit = (self.lo & 0xFFFF) | (self.hi & 0x000F_0000);
        let g = (self.hi & (1 << 23)) != 0;
        let d_b = (self.hi & (1 << 22)) != 0;
        let limit = if g { (raw_limit << 12) | 0xFFF } else { raw_limit };
        SegReg {
            selector,
            base,
            limit,
            access: self.access(),
            d_b,
            g,
        }
    }
}

fn read_linear_u32_sup(cpu: &mut Cpu, bus: &mut impl Bus, linear: u32) -> Result<u32, CpuFault> {
    let mut bytes = [0u8; 4];
    for i in 0..4u32 {
        let p = crate::mmu::translate(cpu, bus, linear.wrapping_add(i), false, false)?;
        bytes[i as usize] = bus.read_u8(p);
    }
    Ok(u32::from_le_bytes(bytes))
}

fn write_linear_u32_sup(cpu: &mut Cpu, bus: &mut impl Bus, linear: u32, val: u32) -> Result<(), CpuFault> {
    let bytes = val.to_le_bytes();
    let mut addrs = [0u32; 4];
    for i in 0..4u32 {
        addrs[i as usize] = crate::mmu::translate(cpu, bus, linear.wrapping_add(i), true, false)?;
    }
    for i in 0..4 {
        bus.write_u8(addrs[i], bytes[i]);
    }
    Ok(())
}

pub fn read_raw_descriptor(cpu: &mut Cpu, bus: &mut impl Bus, sel: u16) -> Result<RawDesc, CpuFault> {
    let ti = (sel & 4) != 0;
    let offset = (sel & 0xFFF8) as u32;
    let (base, limit) = if ti {
        (cpu.ldtr.base, cpu.ldtr.limit)
    } else {
        (cpu.gdtr.base, cpu.gdtr.limit as u32)
    };
    if offset.wrapping_add(7) > limit {
        return Err(CpuFault::new(VEC_GP, Some((sel & 0xFFFC) as u32)));
    }
    let addr = base.wrapping_add(offset);
    let lo = read_linear_u32_sup(cpu, bus, addr)?;
    let hi = read_linear_u32_sup(cpu, bus, addr.wrapping_add(4))?;
    Ok(RawDesc { lo, hi, addr })
}

fn mark_accessed(cpu: &mut Cpu, bus: &mut impl Bus, desc: &RawDesc) -> Result<(), CpuFault> {
    if desc.is_user_seg() && (desc.seg_type() & 1) == 0 {
        let new_hi = desc.hi | (1 << 8);
        write_linear_u32_sup(cpu, bus, desc.addr.wrapping_add(4), new_hi)?;
    }
    Ok(())
}

/// Load a data or stack segment register in protected mode (or real mode if `!cpu.pm()`).
pub fn load_seg(cpu: &mut Cpu, bus: &mut impl Bus, seg: usize, sel: u16) -> Result<(), CpuFault> {
    if !cpu.pm() {
        cpu.load_seg_real(seg, sel);
        return Ok(());
    }
    let is_null = (sel & 0xFFFC) == 0;
    if is_null {
        if seg == CS || seg == SS {
            return Err(CpuFault::new(VEC_GP, Some(0)));
        }
        cpu.segs[seg] = SegReg {
            selector: sel & 3,
            base: 0,
            limit: 0,
            access: 0,
            d_b: false,
            g: false,
        };
        return Ok(());
    }

    let rpl = (sel & 3) as u8;
    let desc = read_raw_descriptor(cpu, bus, sel)?;
    if !desc.is_user_seg() {
        return Err(CpuFault::new(VEC_GP, Some((sel & 0xFFFC) as u32)));
    }

    if seg == SS {
        if desc.is_code() || !desc.is_writable() || desc.dpl() != cpu.cpl || rpl != cpu.cpl {
            return Err(CpuFault::new(VEC_GP, Some((sel & 0xFFFC) as u32)));
        }
        if !desc.present() {
            return Err(CpuFault::new(VEC_SS, Some((sel & 0xFFFC) as u32)));
        }
    } else if seg == CS {
        if !desc.is_code() {
            return Err(CpuFault::new(VEC_GP, Some((sel & 0xFFFC) as u32)));
        }
        if !desc.present() {
            return Err(CpuFault::new(VEC_NP, Some((sel & 0xFFFC) as u32)));
        }
        if desc.is_conforming() {
            if desc.dpl() > cpu.cpl {
                return Err(CpuFault::new(VEC_GP, Some((sel & 0xFFFC) as u32)));
            }
        } else if rpl > cpu.cpl || desc.dpl() != cpu.cpl {
            return Err(CpuFault::new(VEC_GP, Some((sel & 0xFFFC) as u32)));
        }
    } else {
        // DS, ES, FS, GS
        if !desc.is_readable() {
            return Err(CpuFault::new(VEC_GP, Some((sel & 0xFFFC) as u32)));
        }
        if (!desc.is_code() || !desc.is_conforming()) && (desc.dpl() < cpu.cpl || desc.dpl() < rpl) {
            return Err(CpuFault::new(VEC_GP, Some((sel & 0xFFFC) as u32)));
        }
        if !desc.present() {
            return Err(CpuFault::new(VEC_NP, Some((sel & 0xFFFC) as u32)));
        }
    }

    mark_accessed(cpu, bus, &desc)?;
    let mut sr = desc.to_seg_reg(sel);
    if seg == CS {
        sr.selector = (sel & 0xFFFC) | (cpu.cpl as u16);
        cpu.invalidate_fetch_cache();
    }
    cpu.segs[seg] = sr;
    Ok(())
}

pub fn load_ldtr(cpu: &mut Cpu, bus: &mut impl Bus, sel: u16) -> Result<(), CpuFault> {
    if (sel & 0xFFFC) == 0 {
        cpu.ldtr = SegReg { selector: 0, base: 0, limit: 0, access: 0, d_b: false, g: false };
        return Ok(());
    }
    if (sel & 4) != 0 {
        return Err(CpuFault::new(VEC_GP, Some((sel & 0xFFFC) as u32)));
    }
    let desc = read_raw_descriptor(cpu, bus, sel)?;
    if desc.is_user_seg() || desc.seg_type() != 0x02 {
        return Err(CpuFault::new(VEC_GP, Some((sel & 0xFFFC) as u32)));
    }
    if !desc.present() {
        return Err(CpuFault::new(VEC_NP, Some((sel & 0xFFFC) as u32)));
    }
    cpu.ldtr = desc.to_seg_reg(sel);
    Ok(())
}

pub fn load_tr(cpu: &mut Cpu, bus: &mut impl Bus, sel: u16) -> Result<(), CpuFault> {
    if (sel & 0xFFFC) == 0 || (sel & 4) != 0 {
        return Err(CpuFault::new(VEC_GP, Some((sel & 0xFFFC) as u32)));
    }
    let desc = read_raw_descriptor(cpu, bus, sel)?;
    let ty = desc.seg_type();
    if desc.is_user_seg() || (ty != 0x01 && ty != 0x09) {
        return Err(CpuFault::new(VEC_GP, Some((sel & 0xFFFC) as u32)));
    }
    if !desc.present() {
        return Err(CpuFault::new(VEC_NP, Some((sel & 0xFFFC) as u32)));
    }
    // Set Busy bit (bit 1 of type field -> bit 9 of hi dword).
    write_linear_u32_sup(cpu, bus, desc.addr.wrapping_add(4), desc.hi | (1 << 9))?;
    let mut sr = desc.to_seg_reg(sel);
    sr.access |= 0x02;
    cpu.tr = sr;
    Ok(())
}

pub fn far_jmp_pm(cpu: &mut Cpu, bus: &mut impl Bus, sel: u16, off: u32, op32: bool) -> Result<(), CpuFault> {
    load_seg(cpu, bus, CS, sel)?;
    cpu.eip = if op32 || cpu.segs[CS].d_b { off } else { off & 0xFFFF };
    Ok(())
}

pub fn far_call_pm(cpu: &mut Cpu, bus: &mut impl Bus, sel: u16, off: u32, op32: bool) -> Result<(), CpuFault> {
    let old_cs = cpu.segs[CS].selector as u32;
    let old_eip = cpu.eip;
    load_seg(cpu, bus, CS, sel)?;
    if op32 {
        cpu.push32_checked(bus, old_cs)?;
        cpu.push32_checked(bus, old_eip)?;
    } else {
        cpu.push16_checked(bus, old_cs as u16)?;
        cpu.push16_checked(bus, old_eip as u16)?;
    }
    cpu.eip = if op32 || cpu.segs[CS].d_b { off } else { off & 0xFFFF };
    Ok(())
}

pub fn retf_pm(cpu: &mut Cpu, bus: &mut impl Bus, pop_bytes: u16, op32: bool) -> Result<(), CpuFault> {
    let (new_eip, new_cs) = if op32 {
        (cpu.pop32_checked(bus)?, cpu.pop32_checked(bus)? as u16)
    } else {
        (cpu.pop16_checked(bus)? as u32, cpu.pop16_checked(bus)?)
    };
    let rpl = (new_cs & 3) as u8;
    if rpl > cpu.cpl {
        // Outer-ring return: pop ESP, SS.
        if pop_bytes != 0 {
            add_esp(cpu, pop_bytes as u32);
        }
        let (new_esp, new_ss) = if op32 {
            (cpu.pop32_checked(bus)?, cpu.pop32_checked(bus)? as u16)
        } else {
            (cpu.pop16_checked(bus)? as u32, cpu.pop16_checked(bus)?)
        };
        cpu.cpl = rpl;
        cpu.invalidate_fetch_cache();
        load_seg(cpu, bus, SS, new_ss)?;
        load_seg(cpu, bus, CS, new_cs)?;
        if cpu.segs[SS].d_b {
            cpu.regs[crate::ESP] = new_esp;
        } else {
            cpu.set_sp(new_esp as u16);
        }
    } else {
        load_seg(cpu, bus, CS, new_cs)?;
        if pop_bytes != 0 {
            add_esp(cpu, pop_bytes as u32);
        }
    }
    cpu.eip = if op32 || cpu.segs[CS].d_b { new_eip } else { new_eip & 0xFFFF };
    Ok(())
}

#[inline(always)]
fn add_esp(cpu: &mut Cpu, delta: u32) {
    if cpu.segs[SS].d_b {
        cpu.regs[crate::ESP] = cpu.regs[crate::ESP].wrapping_add(delta);
    } else {
        let sp = cpu.sp().wrapping_add(delta as u16);
        cpu.set_sp(sp);
    }
}

/// Dispatch an exception, software interrupt, or hardware IRQ via the protected-mode IDT.
/// Exceptions that escalate to a double fault when raised while delivering one another.
fn is_contributory(vec: u8) -> bool {
    matches!(vec, VEC_DE | VEC_TS | VEC_NP | VEC_SS | VEC_GP)
}

/// Deliver an exception/interrupt through the IDT.
///
/// If delivery itself faults, escalate like a real 386 (original -> #DF -> shutdown) instead of
/// re-raising forever: with an IDT whose #NP gate is itself not present, unbounded re-raising
/// spins without ever advancing `cycles`, so the host hangs silently inside `run()`.
pub fn raise_exception_pm(
    cpu: &mut Cpu,
    bus: &mut impl Bus,
    vec: u8,
    ret_eip: u32,
    error_code: Option<u32>,
    is_sw_int: bool,
) {
    let mut cur = vec;
    let mut cur_err = error_code;
    let mut cur_sw = is_sw_int;
    // `INT n` / IRQ delivery is benign, so its first nested fault is delivered as itself.
    let mut benign = is_sw_int;
    for _ in 0..4 {
        let (next, next_err) = match deliver_pm(cpu, bus, cur, ret_eip, cur_err, cur_sw) {
            Ok(()) => return,
            Err(Some(f)) => f,
            Err(None) => break,
        };
        if cur == VEC_DF && !benign {
            break;
        }
        let double = !benign
            && ((is_contributory(cur) && is_contributory(next))
                || (cur == VEC_PF && (next == VEC_PF || is_contributory(next))));
        if double {
            cur = VEC_DF;
            cur_err = Some(0);
        } else {
            cur = next;
            cur_err = Some(next_err);
        }
        cur_sw = false;
        benign = false;
    }
    // Shutdown (triple fault): stop with interrupts off and keep the original cause for diagnosis.
    cpu.shutdown = Some((vec, ret_eip, error_code.unwrap_or(0)));
    cpu.set_flag(FLAG_IF, false);
    cpu.halted = true;
}

/// One delivery attempt. `Err(Some((vec, err)))` = nested fault, `Err(None)` = cannot continue.
fn deliver_pm(
    cpu: &mut Cpu,
    bus: &mut impl Bus,
    vec: u8,
    ret_eip: u32,
    error_code: Option<u32>,
    is_sw_int: bool,
) -> Result<(), Option<(u8, u32)>> {
    let offset = (vec as u32) * 8;
    let gate_err = ((vec as u32) << 3) | 2;
    if offset.wrapping_add(7) > cpu.idtr.limit as u32 {
        return Err(None);
    }
    let gate_addr = cpu.idtr.base.wrapping_add(offset);
    let lo = read_linear_u32_sup(cpu, bus, gate_addr).map_err(|_| None)?;
    let hi = read_linear_u32_sup(cpu, bus, gate_addr.wrapping_add(4)).map_err(|_| None)?;
    let gate = RawDesc { lo, hi, addr: gate_addr };
    let gate_type = gate.seg_type();
    let gate_dpl = gate.dpl();

    if is_sw_int && gate_dpl < cpu.cpl {
        return Err(Some((VEC_GP, gate_err)));
    }
    if !gate.present() {
        return Err(Some((VEC_NP, gate_err)));
    }

    let is_32 = matches!(gate_type, 0x0E | 0x0F);
    let clear_if = matches!(gate_type, 0x06 | 0x0E);
    let target_sel = (lo >> 16) as u16;
    let target_off = if is_32 {
        (lo & 0xFFFF) | (hi & 0xFFFF_0000)
    } else {
        lo & 0xFFFF
    };

    let code_desc = read_raw_descriptor(cpu, bus, target_sel).map_err(|_| None)?;

    let old_cpl = cpu.cpl;
    let old_ss = cpu.segs[SS].selector as u32;
    let old_esp = cpu.regs[crate::ESP];
    let old_cs = cpu.segs[CS].selector as u32;
    let old_eflags = cpu.eflags;

    let new_cpl = if code_desc.is_conforming() {
        old_cpl
    } else {
        code_desc.dpl().min(old_cpl)
    };

    if new_cpl < old_cpl {
        // Privilege transition (e.g., Ring 3 -> Ring 0): load SS0:ESP0 from TSS.
        let tss_is_32 = (cpu.tr.access & 0x08) != 0;
        let (esp0, ss0) = if tss_is_32 {
            let esp_addr = cpu.tr.base.wrapping_add(4 + (new_cpl as u32) * 8);
            let ss_addr = esp_addr.wrapping_add(4);
            let e = read_linear_u32_sup(cpu, bus, esp_addr).unwrap_or(0);
            let s = (read_linear_u32_sup(cpu, bus, ss_addr).unwrap_or(0) & 0xFFFF) as u16;
            (e, s)
        } else {
            let esp_addr = cpu.tr.base.wrapping_add(2 + (new_cpl as u32) * 4);
            let ss_addr = esp_addr.wrapping_add(2);
            let e = read_linear_u32_sup(cpu, bus, esp_addr).unwrap_or(0) & 0xFFFF;
            let s = (read_linear_u32_sup(cpu, bus, ss_addr).unwrap_or(0) & 0xFFFF) as u16;
            (e, s)
        };
        cpu.cpl = new_cpl;
        if let Ok(ss_desc) = read_raw_descriptor(cpu, bus, ss0) {
            cpu.segs[SS] = ss_desc.to_seg_reg((ss0 & 0xFFFC) | new_cpl as u16);
        }
        cpu.regs[crate::ESP] = esp0;

        if is_32 {
            let _ = cpu.push32_checked(bus, old_ss);
            let _ = cpu.push32_checked(bus, old_esp);
        } else {
            let _ = cpu.push16_checked(bus, old_ss as u16);
            let _ = cpu.push16_checked(bus, old_esp as u16);
        }
    }

    if is_32 {
        let _ = cpu.push32_checked(bus, old_eflags);
        let _ = cpu.push32_checked(bus, old_cs);
        let _ = cpu.push32_checked(bus, ret_eip);
        if let Some(ec) = error_code {
            let _ = cpu.push32_checked(bus, ec);
        }
    } else {
        let _ = cpu.push16_checked(bus, old_eflags as u16);
        let _ = cpu.push16_checked(bus, old_cs as u16);
        let _ = cpu.push16_checked(bus, ret_eip as u16);
        if let Some(ec) = error_code {
            let _ = cpu.push16_checked(bus, ec as u16);
        }
    }

    let mut new_cs_reg = code_desc.to_seg_reg((target_sel & 0xFFFC) | (new_cpl as u16));
    new_cs_reg.access |= 1;
    cpu.segs[CS] = new_cs_reg;
    cpu.eip = target_off;
    cpu.invalidate_fetch_cache();
    if clear_if {
        cpu.set_flag(FLAG_IF, false);
    }
    cpu.set_flag(FLAG_TF, false);
    cpu.set_flag(FLAG_NT, false);
    cpu.set_flag(FLAG_RF, false);
    cpu.halted = false;
    Ok(())
}

pub fn iret_pm(cpu: &mut Cpu, bus: &mut impl Bus, op32: bool) -> Result<(), CpuFault> {
    let (new_eip, new_cs, new_eflags) = if op32 {
        (
            cpu.pop32_checked(bus)?,
            cpu.pop32_checked(bus)? as u16,
            cpu.pop32_checked(bus)?,
        )
    } else {
        (
            cpu.pop16_checked(bus)? as u32,
            cpu.pop16_checked(bus)?,
            (cpu.eflags & 0xFFFF_0000) | (cpu.pop16_checked(bus)? as u32),
        )
    };

    let old_cpl = cpu.cpl;
    let iopl = ((cpu.eflags & FLAG_IOPL_MASK) >> 12) as u8;
    let new_rpl = (new_cs & 3) as u8;

    if (new_eflags & FLAG_VM) != 0 && old_cpl == 0 {
        let new_esp = cpu.pop32_checked(bus)?;
        let new_ss = cpu.pop32_checked(bus)? as u16;
        let new_es = cpu.pop32_checked(bus)? as u16;
        let new_ds = cpu.pop32_checked(bus)? as u16;
        let new_fs = cpu.pop32_checked(bus)? as u16;
        let new_gs = cpu.pop32_checked(bus)? as u16;
        cpu.set_eflags(new_eflags);
        cpu.cpl = 3;
        cpu.load_seg_real(CS, new_cs);
        cpu.load_seg_real(SS, new_ss);
        cpu.load_seg_real(ES, new_es);
        cpu.load_seg_real(crate::DS, new_ds);
        cpu.load_seg_real(crate::FS, new_fs);
        cpu.load_seg_real(crate::GS, new_gs);
        cpu.regs[crate::ESP] = new_esp;
        cpu.eip = new_eip & 0xFFFF;
        return Ok(());
    }

    if new_rpl > old_cpl {
        // Outer-ring return (e.g., Ring 0 -> Ring 3).
        let (new_esp, new_ss) = if op32 {
            (cpu.pop32_checked(bus)?, cpu.pop32_checked(bus)? as u16)
        } else {
            (cpu.pop16_checked(bus)? as u32, cpu.pop16_checked(bus)?)
        };
        cpu.cpl = new_rpl;
        load_seg(cpu, bus, CS, new_cs)?;
        load_seg(cpu, bus, SS, new_ss)?;
        if cpu.segs[SS].d_b {
            cpu.regs[crate::ESP] = new_esp;
        } else {
            cpu.set_sp(new_esp as u16);
        }
    } else {
        load_seg(cpu, bus, CS, new_cs)?;
    }

    // Apply EFLAGS privilege rules (IOPL writable only at CPL==0; IF writable only at CPL<=IOPL).
    let mut mask = crate::EFLAGS_WRITABLE_MASK;
    if old_cpl != 0 {
        mask &= !(FLAG_IOPL_MASK | FLAG_VM);
    }
    if old_cpl > iopl {
        mask &= !FLAG_IF;
    }
    cpu.eflags = (cpu.eflags & !mask) | (new_eflags & mask) | crate::FLAG_RESERVED_1;
    cpu.eip = if op32 || cpu.segs[CS].d_b { new_eip } else { new_eip & 0xFFFF };
    cpu.invalidate_fetch_cache();
    Ok(())
}

pub fn lar(cpu: &mut Cpu, bus: &mut impl Bus, sel: u16) -> Option<u32> {
    if (sel & 0xFFFC) == 0 {
        return None;
    }
    let desc = read_raw_descriptor(cpu, bus, sel).ok()?;
    let rpl = (sel & 3) as u8;
    if desc.is_user_seg() && !desc.is_conforming() && (desc.dpl() < cpu.cpl || desc.dpl() < rpl) {
        return None;
    }
    Some(desc.hi & 0x00FF_FF00)
}

pub fn lsl(cpu: &mut Cpu, bus: &mut impl Bus, sel: u16) -> Option<u32> {
    if (sel & 0xFFFC) == 0 {
        return None;
    }
    let desc = read_raw_descriptor(cpu, bus, sel).ok()?;
    let rpl = (sel & 3) as u8;
    if desc.is_user_seg() && !desc.is_conforming() && (desc.dpl() < cpu.cpl || desc.dpl() < rpl) {
        return None;
    }
    Some(desc.to_seg_reg(sel).limit)
}

pub fn verr(cpu: &mut Cpu, bus: &mut impl Bus, sel: u16) {
    let ok = if (sel & 0xFFFC) == 0 {
        false
    } else if let Ok(d) = read_raw_descriptor(cpu, bus, sel) {
        let rpl = (sel & 3) as u8;
        d.is_user_seg()
            && d.is_readable()
            && (d.is_conforming() || (d.dpl() >= cpu.cpl && d.dpl() >= rpl))
    } else {
        false
    };
    cpu.set_flag(FLAG_ZF, ok);
}

pub fn verw(cpu: &mut Cpu, bus: &mut impl Bus, sel: u16) {
    let ok = if (sel & 0xFFFC) == 0 {
        false
    } else if let Ok(d) = read_raw_descriptor(cpu, bus, sel) {
        let rpl = (sel & 3) as u8;
        d.is_user_seg() && !d.is_code() && d.is_writable() && d.dpl() >= cpu.cpl && d.dpl() >= rpl
    } else {
        false
    };
    cpu.set_flag(FLAG_ZF, ok);
}

use crate::ES;
