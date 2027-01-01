//! Intel 80386 2-level paging unit with fixed-size software TLB (no heap allocation).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use crate::{Bus, Cpu, VEC_PF};

pub const TLB_SIZE: usize = 128;
pub const TLB_MASK: usize = TLB_SIZE - 1;

/// Single direct-mapped software TLB entry (16 bytes on 32-bit targets).
/// - `read_tag`: bits 31..12 = linear page; bit 0 = fast supervisor read;
///   bit 1 = fast user read; bits 2..6 = validity/permission metadata.
/// - `write_tag`: bits 31..12 = linear page; bit 0 = fast supervisor write;
///   bit 1 = fast user write (`0` when read-only, non-dirty, or non-RAM).
/// - `host_delta`: `(host_page_ptr as usize).wrapping_sub(page_base as usize)` when `TLB_FAST_RAM`
///   is set (`0` otherwise), enabling branchless `host_delta + linear` pointer calculation.
/// - `phys_page`: `phys & 0xFFFF_F000`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct TlbEntry {
    pub read_tag: u32,
    pub write_tag: u32,
    pub host_delta: usize,
    pub phys_page: u32,
}

impl Default for TlbEntry {
    #[inline(always)]
    fn default() -> Self {
        Self {
            read_tag: 0,
            write_tag: 0,
            host_delta: 0,
            phys_page: 0,
        }
    }
}

pub const TLB_FAST_SUP_R: u32 = 1 << 0;
pub const TLB_FAST_USR_R: u32 = 1 << 1;
pub const TLB_FAST_SUP_W: u32 = 1 << 0;
pub const TLB_FAST_USR_W: u32 = 1 << 1;
pub const TLB_VALID: u32 = 1 << 2;
pub const TLB_USER: u32 = 1 << 3;
pub const TLB_SUP_WRITE: u32 = 1 << 4;
pub const TLB_USR_WRITE: u32 = 1 << 5;
pub const TLB_FAST_RAM: u32 = 1 << 6;

/// Deferred CPU fault captured during instruction execution and delivered cleanly
/// after rolling back `EIP` (and `ESP` for stack operations).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuFault {
    pub vec: u8,
    pub error_code: Option<u32>,
    pub cr2: Option<u32>,
}

impl CpuFault {
    #[inline(always)]
    pub const fn new(vec: u8, error_code: Option<u32>) -> Self {
        Self { vec, error_code, cr2: None }
    }

    #[inline(always)]
    pub const fn page_fault(linear: u32, present: bool, is_write: bool, is_user: bool) -> Self {
        let err = (present as u32) | ((is_write as u32) << 1) | ((is_user as u32) << 2);
        Self {
            vec: VEC_PF,
            error_code: Some(err),
            cr2: Some(linear),
        }
    }
}

#[inline(always)]
pub fn flush_tlb(tlb: &mut [TlbEntry; TLB_SIZE]) {
    for e in tlb.iter_mut() {
        e.read_tag = 0;
        e.write_tag = 0;
        e.host_delta = 0;
    }
}

#[inline(always)]
pub fn invlpg(tlb: &mut [TlbEntry; TLB_SIZE], linear: u32) {
    let idx = ((linear >> 12) as usize) & TLB_MASK;
    let tag = (linear & 0xFFFF_F000) | TLB_VALID;
    if (tlb[idx].read_tag & (0xFFFF_F000 | TLB_VALID)) == tag {
        tlb[idx].read_tag = 0;
        tlb[idx].write_tag = 0;
        tlb[idx].host_delta = 0;
    }
}

/// Ultra-fast direct-mapped TLB read lookup returning a ready-to-deref host pointer on RAM hit.
#[inline(always)]
pub fn tlb_read_ptr(cpu: &mut Cpu, linear: u32, is_user: bool) -> *const u8 {
    let need = if is_user { TLB_FAST_USR_R } else { TLB_FAST_SUP_R };
    let mask = 0xFFFF_F000 | need;
    let want = (linear & 0xFFFF_F000) | need;
    let idx = ((linear >> 12) as usize) & TLB_MASK;
    let entry = unsafe { cpu.tlb.get_unchecked(idx) };
    if (entry.read_tag & mask) == want {
        #[cfg(feature = "profile")]
        if cpu.prof.enabled {
            cpu.prof.tlb_hits += 1;
        }
        return entry.host_delta.wrapping_add(linear as usize) as *const u8;
    }
    core::ptr::null()
}

/// Ultra-fast direct-mapped TLB write lookup returning `(host_ptr, phys_page)` on writable RAM hit.
#[inline(always)]
pub fn tlb_write_ptr(cpu: &mut Cpu, linear: u32, is_user: bool) -> (*mut u8, u32) {
    let need = if is_user { TLB_FAST_USR_W } else { TLB_FAST_SUP_W };
    let mask = 0xFFFF_F000 | need;
    let want = (linear & 0xFFFF_F000) | need;
    let idx = ((linear >> 12) as usize) & TLB_MASK;
    let entry = unsafe { cpu.tlb.get_unchecked(idx) };
    if (entry.write_tag & mask) == want {
        #[cfg(feature = "profile")]
        if cpu.prof.enabled {
            cpu.prof.tlb_hits += 1;
        }
        return (
            entry.host_delta.wrapping_add(linear as usize) as *mut u8,
            entry.phys_page,
        );
    }
    (core::ptr::null_mut(), 0)
}

/// Fast TLB lookup returning `(physical_addr, host_page_ptr_or_null)`.
#[inline(always)]
pub fn translate_page_fast(
    cpu: &mut Cpu,
    bus: &mut impl Bus,
    linear: u32,
    is_write: bool,
    is_user: bool,
) -> Result<(u32, *mut u8), CpuFault> {
    let page_base = linear & 0xFFFF_F000;
    let tag = page_base | TLB_VALID;
    let idx = ((linear >> 12) as usize) & TLB_MASK;
    let entry = cpu.tlb[idx];

    if (entry.read_tag & (0xFFFF_F000 | TLB_VALID)) == tag {
        let ok = if !is_write {
            !is_user || (entry.read_tag & TLB_USER) != 0
        } else {
            let need = if is_user { TLB_USR_WRITE } else { TLB_SUP_WRITE };
            (entry.read_tag & need) != 0
        };
        if ok {
            #[cfg(feature = "profile")]
            if cpu.prof.enabled {
                cpu.prof.tlb_hits += 1;
            }
            let host_ptr = if (entry.read_tag & TLB_FAST_RAM) != 0 {
                entry.host_delta.wrapping_add(page_base as usize) as *mut u8
            } else {
                core::ptr::null_mut()
            };
            return Ok(((entry.phys_page | (linear & 0xFFF)) & cpu.a20_mask, host_ptr));
        }
    }

    let wp = (cpu.cr[0] & 0x0001_0000) != 0;
    let phys = translate_slow(cpu, bus, linear, page_base, idx, is_write, is_user, wp)?;
    let e = cpu.tlb[idx];
    let host_ptr = if (e.read_tag & TLB_FAST_RAM) != 0 {
        e.host_delta.wrapping_add(page_base as usize) as *mut u8
    } else {
        core::ptr::null_mut()
    };
    Ok((phys, host_ptr))
}

/// Translate a 32-bit linear address to a physical address via TLB / 2-level page tables.
#[inline]
#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
pub fn translate(
    cpu: &mut Cpu,
    bus: &mut impl Bus,
    linear: u32,
    is_write: bool,
    is_user: bool,
) -> Result<u32, CpuFault> {
    if !cpu.paging_enabled() {
        return Ok(linear & cpu.a20_mask);
    }
    translate_page_fast(cpu, bus, linear, is_write, is_user).map(|(p, _)| p)
}

#[cold]
#[inline(never)]
#[allow(clippy::too_many_arguments)]
fn translate_slow(
    cpu: &mut Cpu,
    bus: &mut impl Bus,
    linear: u32,
    page_base: u32,
    idx: usize,
    is_write: bool,
    is_user: bool,
    wp: bool,
) -> Result<u32, CpuFault> {
    #[cfg(feature = "profile")]
    if cpu.prof.enabled {
        cpu.prof.tlb_misses += 1;
    }
    let dir_idx = (linear >> 22) & 0x3FF;
    let tbl_idx = (linear >> 12) & 0x3FF;

    let pde_addr = (cpu.cr[3] & 0xFFFF_F000).wrapping_add(dir_idx * 4) & cpu.a20_mask;
    let pde = bus.read_u32(pde_addr);
    if (pde & 1) == 0 {
        return Err(CpuFault::page_fault(linear, false, is_write, is_user));
    }

    let pte_addr = (pde & 0xFFFF_F000).wrapping_add(tbl_idx * 4) & cpu.a20_mask;
    let pte = bus.read_u32(pte_addr);
    if (pte & 1) == 0 {
        return Err(CpuFault::page_fault(linear, false, is_write, is_user));
    }

    let eff = pde & pte;
    let user_ok = (eff & 4) != 0;
    let write_ok = (eff & 2) != 0;

    if is_user && !user_ok {
        return Err(CpuFault::page_fault(linear, true, is_write, true));
    }
    if is_write && !write_ok && (is_user || wp) {
        return Err(CpuFault::page_fault(linear, true, true, is_user));
    }

    // Update Accessed (bit 5) and Dirty (bit 6) flags.
    if (pde & 0x20) == 0 {
        bus.write_u32(pde_addr, pde | 0x20);
    }
    let mut new_pte = pte | 0x20;
    if is_write {
        new_pte |= 0x40;
    }
    if new_pte != pte {
        bus.write_u32(pte_addr, new_pte);
    }

    let dirty = (new_pte & 0x40) != 0;
    let mut read_tag = page_base | TLB_VALID;
    let mut write_tag = 0u32;
    if user_ok {
        read_tag |= TLB_USER;
    }
    let sup_w = dirty && (write_ok || !wp);
    let usr_w = dirty && user_ok && write_ok;
    if sup_w {
        read_tag |= TLB_SUP_WRITE;
    }
    if usr_w {
        read_tag |= TLB_USR_WRITE;
    }

    let phys_page = new_pte & 0xFFFF_F000;
    let host_ptr = if cpu.a20_mask == 0xFFFF_FFFF && bus.fast_ram_ok() {
        Cpu::resolve_ram_page(bus, phys_page)
    } else {
        core::ptr::null_mut()
    };
    let host_delta = if !host_ptr.is_null() {
        read_tag |= TLB_FAST_RAM | TLB_FAST_SUP_R;
        if user_ok {
            read_tag |= TLB_FAST_USR_R;
        }
        if sup_w {
            write_tag = page_base | TLB_FAST_SUP_W;
            if usr_w {
                write_tag |= TLB_FAST_USR_W;
            }
        }
        (host_ptr as usize).wrapping_sub(page_base as usize)
    } else {
        0
    };
    cpu.tlb[idx] = TlbEntry { read_tag, write_tag, host_delta, phys_page };

    Ok((phys_page | (linear & 0xFFF)) & cpu.a20_mask)
}
