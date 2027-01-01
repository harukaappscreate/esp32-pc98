//! Fast interpreter loop for the common case: 32-bit code, flat segments, operands in plain RAM.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Every handler either completes an instruction entirely or changes nothing and leaves the loop,
//! so `exec_slice` re-runs that instruction through the general path. Faults, memory-mapped I/O,
//! self-modifying code, prefixes other than `66h`, and rare opcodes therefore keep exactly one
//! implementation. Cycle counts are the same as in `ops.rs`.
//!
//! Three things make it cheap: instruction bytes are read through a host pointer that is bounds
//! checked once per instruction, IRQ/fault state is not re-tested (only the general path can change
//! it), and arithmetic flags are kept as three words and packed into EFLAGS only on exit.
//!
//! All of it is plain Rust: no inline assembly, no generated code.

use crate::flags::pack_parity;
use crate::{
    mmu, Cpu, CS, DS, EAX, ECX, EDI, EDX, ES, ESI, ESP, FLAG_AF, FLAG_CF, FLAG_DF, FLAG_OF, FLAG_PF, FLAG_SF, FLAG_ZF, SS,
};

/// Longest instruction handled here (`66`/opcode/ModRM/SIB/disp32/imm32) rounded up.
const MAX_INSN: u32 = 12;
const EXT_BASE: u32 = 0x10_0000;

#[inline(always)]
unsafe fn u8_at(p: *const u8) -> u32 {
    *p as u32
}
#[inline(always)]
unsafe fn s8_at(p: *const u8) -> u32 {
    *(p as *const i8) as i32 as u32
}

/// Little-endian load at any alignment.
#[inline(always)]
unsafe fn load32(p: *const u8) -> u32 {
    // As few loads as its alignment allows; the compiler would read four bytes.
    if p as usize & 1 == 0 {
        let h = p as *const u16;
        u16::from_le(*h) as u32 | (u16::from_le(*h.add(1)) as u32) << 16
    } else {
        *p as u32 | (u16::from_le(*(p.add(1) as *const u16)) as u32) << 8 | (*p.add(3) as u32) << 24
    }
}
#[inline(always)]
unsafe fn load16(p: *const u8) -> u32 {
    u16::from_le((p as *const u16).read_unaligned()) as u32
}
/// The same for guest data, which is nearly always aligned.
#[inline(always)]
unsafe fn data32(p: *const u8) -> u32 {
    if p as usize & 3 == 0 {
        u32::from_le(*(p as *const u32))
    } else {
        load32(p)
    }
}
#[inline(always)]
unsafe fn data16(p: *const u8) -> u32 {
    if p as usize & 1 == 0 {
        u16::from_le(*(p as *const u16)) as u32
    } else {
        load16(p)
    }
}
#[inline(always)]
unsafe fn store32(p: *mut u8, v: u32) {
    if p as usize & 3 == 0 {
        *(p as *mut u32) = v.to_le();
    } else if p as usize & 1 == 0 {
        let h = p as *mut u16;
        *h = (v as u16).to_le();
        *h.add(1) = ((v >> 16) as u16).to_le();
    } else {
        *p = v as u8;
        *(p.add(1) as *mut u16) = ((v >> 8) as u16).to_le();
        *p.add(3) = (v >> 24) as u8;
    }
}
#[inline(always)]
unsafe fn store16(p: *mut u8, v: u32) {
    if p as usize & 1 == 0 {
        *(p as *mut u16) = (v as u16).to_le();
    } else {
        (p as *mut u16).write_unaligned((v as u16).to_le());
    }
}
#[inline(always)]
fn low3(v: u32) -> u32 {
    v & 7
}
#[inline(always)]
fn mid3(v: u32) -> u32 {
    (v >> 3) & 7
}

impl Cpu {
    /// Host pointer for an `n`-byte guest read outside the inline extended-RAM window, or null.
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn fast_rptr(&mut self, lin: u32, n: u32) -> *const u8 {
        if self.paging_enabled() {
            if (lin & 0xFFF) > 0x1000 - n {
                return core::ptr::null();
            }
            return mmu::tlb_read_ptr(self, lin, self.is_user());
        }
        if lin < self.flat_conv_len.saturating_sub(n - 1) {
            return unsafe { self.flat_conv_ptr.add(lin as usize) };
        }
        // The general path reads the linear framebuffer directly for 32-bit accesses only.
        if n == 4 && lin.wrapping_sub(self.flat_lfb_base) < self.flat_lfb_len.saturating_sub(3) {
            return self.flat_lfb_delta.wrapping_add(lin as usize) as *const u8;
        }
        core::ptr::null()
    }

    /// Host pointer for an `n`-byte guest write outside the inline window, or null. Never returns
    /// a pointer into the page instructions are being fetched from.
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn fast_wptr(&mut self, lin: u32, n: u32) -> *mut u8 {
        if self.paging_enabled() {
            if (lin & 0xFFF) > 0x1000 - n {
                return core::ptr::null_mut();
            }
            let (hp, phys_page) = mmu::tlb_write_ptr(self, lin, self.is_user());
            return if phys_page == self.fetch_phys_page { core::ptr::null_mut() } else { hp };
        }
        if lin.wrapping_sub(self.fetch_phys_page.wrapping_sub(3)) < 4099 {
            return core::ptr::null_mut();
        }
        if lin < self.flat_conv_len.saturating_sub(n - 1) {
            return unsafe { self.flat_conv_ptr.add(lin as usize) };
        }
        if n >= 2 && lin.wrapping_sub(self.flat_lfb_base) < self.flat_lfb_len.saturating_sub(n - 1) {
            return self.flat_lfb_delta.wrapping_add(lin as usize) as *mut u8;
        }
        core::ptr::null_mut()
    }

    /// `rep stosd` / `rep movsd` when both ends are plain memory in one piece. Returns its cycles,
    /// or 0 after doing nothing. Same cycles as `exec_stos` / `exec_movs`.
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn fast_rep(&mut self, op: u32) -> u32 {
        let (n, si, di) = (self.regs[ECX], self.regs[ESI], self.regs[EDI]);
        if n == 0 || n > 0x8000 || (self.eflags & FLAG_DF) != 0 || self.paging_enabled() {
            return 0;
        }
        let bytes = n * 4;
        // Never into the page that instructions come from.
        let page = self.fetch_phys_page;
        if (di ^ page) >> 12 == 0 || page.wrapping_sub(di) < bytes {
            return 0;
        }
        let d = self.flat_range(di, bytes);
        if d.is_null() {
            return 0;
        }
        // SAFETY: `flat_range` covers `bytes` bytes at each pointer, and the ranges do not overlap.
        unsafe {
            if op == 0xAB {
                fill32(d, self.regs[EAX], n as usize);
                self.regs[EDI] = di.wrapping_add(bytes);
                self.regs[ECX] = 0;
                return n * 3;
            }
            let s = self.flat_range(si, bytes) as *const u8;
            if op != 0xA5 || s.is_null() || (d as usize).wrapping_sub(s as usize).wrapping_add(bytes as usize) < 2 * bytes as usize {
                return 0;
            }
            core::ptr::copy_nonoverlapping(s, d, bytes as usize);
        }
        self.regs[ESI] = si.wrapping_add(bytes);
        self.regs[EDI] = di.wrapping_add(bytes);
        self.regs[ECX] = 0;
        n * 4
    }

    /// Host pointer for `bytes` bytes of extended RAM or framebuffer at `lin`, or null.
    #[inline(always)]
    fn flat_range(&self, lin: u32, bytes: u32) -> *mut u8 {
        if lin.wrapping_sub(EXT_BASE) < self.flat_ext_len.saturating_sub(bytes) {
            self.flat_ext_delta.wrapping_add(lin as usize) as *mut u8
        } else if lin.wrapping_sub(self.flat_lfb_base) < self.flat_lfb_len.saturating_sub(bytes) {
            self.flat_lfb_delta.wrapping_add(lin as usize) as *mut u8
        } else {
            core::ptr::null_mut()
        }
    }

    /// Make the fetch window cover `eip`. False when only the general path can do it.
    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn fast_refill(&mut self) -> bool {
        let eip = self.eip;
        let off = eip.wrapping_sub(self.fetch_eip_min);
        if off < self.fetch_eip_len {
            return self.fetch_eip_len >= MAX_INSN && off <= self.fetch_eip_len - MAX_INSN;
        }
        let lin = self.segs[CS].base.wrapping_add(eip);
        let page_off = lin & 0xFFF;
        // Same window as `fetch_u8_miss`; leave the segment start / 4 GB wrap cases to it.
        if page_off > 0x1000 - MAX_INSN || eip < page_off || eip >= 0xFFFF_0000 {
            return false;
        }
        let (host, phys) = if self.paging_enabled() {
            let p = mmu::tlb_read_ptr(self, lin, self.is_user());
            let idx = ((lin >> 12) as usize) & mmu::TLB_MASK;
            (p, self.tlb[idx].phys_page)
        } else {
            let page = lin & 0xFFFF_F000;
            let o = page.wrapping_sub(EXT_BASE);
            if o < self.flat_ext_len && self.flat_ext_len - o >= 4096 {
                (self.flat_ext_delta.wrapping_add(lin as usize) as *const u8, page)
            } else if page < self.flat_conv_len && self.flat_conv_len - page >= 4096 {
                (unsafe { self.flat_conv_ptr.add(lin as usize) as *const u8 }, page)
            } else {
                (core::ptr::null(), 0)
            }
        };
        if host.is_null() {
            return false;
        }
        self.fetch_eip_min = eip - page_off;
        self.fetch_eip_len = 4096;
        self.fetch_phys_page = phys;
        self.fetch_host_ptr = host.wrapping_sub(page_off as usize);
        true
    }
}

/// `n` copies of `v`, little-endian, at any alignment; whole words where possible.
#[inline(always)]
unsafe fn fill32(d: *mut u8, v: u32, n: usize) {
    let v = v.to_le();
    let lead = (d as usize).wrapping_neg() & 3;
    let (mut w, mut left, mut pat) = (d as *mut u32, n, v);
    if lead != 0 {
        // First bytes up to a word boundary, then whole words of the turned pattern.
        for i in 0..lead {
            *d.add(i) = v.to_ne_bytes()[i];
        }
        w = d.add(lead) as *mut u32;
        pat = u32::from_ne_bytes(core::array::from_fn(|i| v.to_ne_bytes()[(i + lead) & 3]));
        left = n - 1;
    }
    while left >= 4 {
        *w = pat;
        *w.add(1) = pat;
        *w.add(2) = pat;
        *w.add(3) = pat;
        w = w.add(4);
        left -= 4;
    }
    while left > 0 {
        *w = pat;
        w = w.add(1);
        left -= 1;
    }
    if lead != 0 {
        for i in 0..4 - lead {
            *(w as *mut u8).add(i) = pat.to_ne_bytes()[i];
        }
    }
}

/// Decode a 32-bit memory operand: `(effective address, pointer after ModRM/SIB/displacement)`.
#[inline(never)]
#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
unsafe fn ea_slow(regs: *const u32, p: *const u8) -> (u32, *const u8) {
    let modrm = u8_at(p);
    let m = modrm >> 6;
    let rm = low3(modrm);
    let mut q = p.add(1);
    let mut ea;
    if rm == 4 {
        let sib = u8_at(q);
        q = q.add(1);
        let base = low3(sib);
        ea = if base == 5 && m == 0 {
            q = q.add(4);
            load32(q.sub(4))
        } else {
            *regs.add(base as usize)
        };
        let idx = mid3(sib);
        if idx != 4 {
            ea = ea.wrapping_add(*regs.add(idx as usize) << (sib >> 6));
        }
    } else if rm == 5 && m == 0 {
        return (load32(q), q.add(4));
    } else {
        ea = *regs.add(rm as usize);
    }
    if m == 1 {
        ea = ea.wrapping_add(s8_at(q));
        q = q.add(1);
    } else if m == 2 {
        ea = ea.wrapping_add(load32(q));
        q = q.add(4);
    }
    (ea, q)
}

/// Run instructions until `used >= limit` or one needs the general path. Returns cycles used.
#[inline(never)]
#[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
pub(crate) fn exec_fast32(cpu: &mut Cpu, limit: u32, used: u32) -> u32 {
    #[cfg(feature = "profile")]
    if cpu.prof.enabled {
        return used;
    }
    let fl = cpu.eflags;
    if cpu.fast_off
        || cpu.a20_mask != 0xFFFF_FFFF
        || (cpu.segs[DS].base | cpu.segs[SS].base | cpu.segs[ES].base) != 0
        || !cpu.segs[SS].d_b
        // ZF set without the PF/SF of a zero result (e.g. after BSF or POPF) has no packed form.
        || ((fl & FLAG_ZF) != 0 && (fl & (FLAG_PF | FLAG_SF)) != FLAG_PF)
    {
        return used;
    }
    let mut left = limit.wrapping_sub(used) as i32;

    // Lazy flags: ZF/SF/PF come from `res`, CF is `cf`, AF is bit 4 of `cy`, and OF is
    // bit 31 of `cy` XOR `cf` (`cy` is the carry-into-each-bit word `a ^ b ^ result`).
    let mut cf = fl & FLAG_CF;
    let mut res = if (fl & FLAG_ZF) != 0 {
        0
    } else {
        ((fl & FLAG_SF) << 24) | if (fl & FLAG_PF) != 0 { 3 } else { 1 }
    };
    let mut cy = (fl & FLAG_AF) | ((((fl >> 11) & 1) ^ cf) << 31);

    let c: *mut Cpu = cpu;
    let regs = unsafe { core::ptr::addr_of_mut!((*c).regs) as *mut u32 };
    // Extended RAM and the linear framebuffer, looked up without a call. Empty while paging is on.
    let (ext, ext_lim, lfb_lim) = unsafe {
        if (*c).paging_enabled() {
            (core::ptr::null_mut(), 0, 0)
        } else {
            (
                (*c).flat_ext_delta.wrapping_add(EXT_BASE as usize) as *mut u8,
                (*c).flat_ext_len.saturating_sub(3),
                (*c).flat_lfb_len.saturating_sub(3),
            )
        }
    };

    macro_rules! r { ($i:expr) => { *regs.add(($i) as usize) } }

    // SAFETY: `regs` indexes are masked to 0..8. Code bytes are read only within the validated
    // fetch window (`pc <= pc_max` leaves MAX_INSN bytes). Data pointers come from the RAM windows
    // that `sync_fast_ram` published for this `run()` or from a TLB hit, exactly as in `mem_*`.
    unsafe {
        'page: while left > 0 && (*c).fast_refill() {
            let base = (*c).fetch_host_ptr;
            let safe = (*c).fetch_eip_len - MAX_INSN;
            let pc_max = base.add(safe as usize);
            let smc_lo = (*c).fetch_phys_page.wrapping_sub(3);
            let mut pc = base.add((*c).eip.wrapping_sub((*c).fetch_eip_min) as usize);

            'run: loop {
                if pc > pc_max {
                    break 'run;
                }

                macro_rules! done { ($len:expr, $cyc:expr) => {{
                    pc = pc.add($len);
                    left -= $cyc;
                    if left > 0 { continue 'run } else { break 'run }
                }} }
                macro_rules! done_at { ($p:expr, $cyc:expr) => {{
                    pc = $p;
                    left -= $cyc;
                    if left > 0 { continue 'run } else { break 'run }
                }} }
                // Branch to a host-side target; leaves the window through a refill.
                macro_rules! jump { ($p:expr, $cyc:expr) => {{
                    let np: *const u8 = $p;
                    let o = (np as usize).wrapping_sub(base as usize) as u32;
                    left -= $cyc;
                    if o <= safe {
                        pc = np;
                        if left > 0 { continue 'run } else { break 'run }
                    }
                    (*c).eip = (*c).fetch_eip_min.wrapping_add(o);
                    continue 'page;
                }} }
                macro_rules! jump_eip { ($eip:expr, $cyc:expr) => {{
                    let o = ($eip).wrapping_sub((*c).fetch_eip_min);
                    left -= $cyc;
                    if o <= safe {
                        pc = base.add(o as usize);
                        if left > 0 { continue 'run } else { break 'run }
                    }
                    (*c).eip = (*c).fetch_eip_min.wrapping_add(o);
                    continue 'page;
                }} }
                macro_rules! eip_of { ($p:expr) => {
                    (*c).fetch_eip_min.wrapping_add(($p as usize).wrapping_sub(base as usize) as u32)
                } }

                // Effective address of the memory operand whose ModRM byte is at `$p`.
                macro_rules! ea { ($p:expr, $modrm:expr) => {{
                    let (p, modrm) = ($p, $modrm);
                    if modrm & 0xC0 == 0x40 {
                        if modrm & 7 != 4 {
                            (r!(low3(modrm)).wrapping_add(s8_at(p.add(1))), p.add(2))
                        } else if u8_at(p.add(1)) == 0x24 {
                            (r!(ESP).wrapping_add(s8_at(p.add(2))), p.add(3))
                        } else {
                            ea_slow(regs, p)
                        }
                    } else if modrm < 0x40 && modrm & 7 != 4 {
                        if modrm & 7 == 5 {
                            (load32(p.add(1)), p.add(5))
                        } else {
                            (r!(low3(modrm)), p.add(1))
                        }
                    } else {
                        ea_slow(regs, p)
                    }
                }} }
                macro_rules! rptr { ($ea:expr, $n:expr) => {{
                    let ea = $ea;
                    let o = ea.wrapping_sub(EXT_BASE);
                    if o < ext_lim {
                        ext.add(o as usize) as *const u8
                    } else if $n == 4 && ea.wrapping_sub((*c).flat_lfb_base) < lfb_lim {
                        (*c).flat_lfb_delta.wrapping_add(ea as usize) as *const u8
                    } else {
                        let p = (*c).fast_rptr(ea, $n);
                        if p.is_null() { break 'run }
                        p
                    }
                }} }
                macro_rules! wptr { ($ea:expr, $n:expr) => {{
                    let ea = $ea;
                    let o = ea.wrapping_sub(EXT_BASE);
                    if o < ext_lim && ea.wrapping_sub(smc_lo) >= 4099 {
                        ext.add(o as usize)
                    } else if $n >= 2 && ea.wrapping_sub((*c).flat_lfb_base) < lfb_lim {
                        (*c).flat_lfb_delta.wrapping_add(ea as usize) as *mut u8
                    } else {
                        let p = (*c).fast_wptr(ea, $n);
                        if p.is_null() { break 'run }
                        p
                    }
                }} }

                macro_rules! f_logic { ($r:expr) => {{ res = $r; cf = 0; cy = 0; }} }
                macro_rules! f_sub { ($a:expr, $b:expr) => {{
                    let (a, b): (u32, u32) = ($a, $b);
                    let v = a.wrapping_sub(b);
                    cf = (a < b) as u32;
                    cy = a ^ b ^ v;
                    res = v;
                    v
                }} }
                macro_rules! f_add { ($a:expr, $b:expr) => {{
                    let (a, b): (u32, u32) = ($a, $b);
                    let v = a.wrapping_add(b);
                    cf = (v < a) as u32;
                    cy = a ^ b ^ v;
                    res = v;
                    v
                }} }
                // 16-bit forms take zero-extended operands and return a zero-extended result.
                macro_rules! f_sub16 { ($a:expr, $b:expr) => {{
                    let (a, b): (u32, u32) = ($a, $b);
                    let v = a.wrapping_sub(b);
                    let x = a ^ b ^ v;
                    cf = (a < b) as u32;
                    cy = (x << 16) | (x & 0x10);
                    res = v as i16 as i32 as u32;
                    v & 0xFFFF
                }} }
                macro_rules! f_add16 { ($a:expr, $b:expr) => {{
                    let (a, b): (u32, u32) = ($a, $b);
                    let v = a + b;
                    let x = a ^ b ^ v;
                    cf = v >> 16;
                    cy = (x << 16) | (x & 0x10);
                    res = v as i16 as i32 as u32;
                    v & 0xFFFF
                }} }
                macro_rules! f_sub8 { ($a:expr, $b:expr) => {{
                    let (a, b): (u32, u32) = ($a, $b);
                    let v = a.wrapping_sub(b);
                    let x = a ^ b ^ v;
                    cf = (a < b) as u32;
                    cy = (x << 24) | (x & 0x10);
                    res = v as i8 as i32 as u32;
                    v & 0xFF
                }} }
                macro_rules! f_add8 { ($a:expr, $b:expr) => {{
                    let (a, b): (u32, u32) = ($a, $b);
                    let v = a + b;
                    let x = a ^ b ^ v;
                    cf = v >> 8;
                    cy = (x << 24) | (x & 0x10);
                    res = v as i8 as i32 as u32;
                    v & 0xFF
                }} }
                // INC/DEC keep CF, so the overflow bit is stored relative to the current `cf`.
                macro_rules! f_inc { ($a:expr) => {{
                    let a: u32 = $a;
                    let v = a.wrapping_add(1);
                    cy = ((a ^ 1 ^ v) & 0x10) | ((((v == 0x8000_0000) as u32) ^ cf) << 31);
                    res = v;
                    v
                }} }
                macro_rules! f_dec { ($a:expr) => {{
                    let a: u32 = $a;
                    let v = a.wrapping_sub(1);
                    cy = ((a ^ 1 ^ v) & 0x10) | ((((v == 0x7FFF_FFFF) as u32) ^ cf) << 31);
                    res = v;
                    v
                }} }
                // Shifts keep AF, and keep OF unless the count is 1.
                macro_rules! f_shift { ($v:expr, $n:expr, $ncf:expr, $of1:expr) => {{
                    let ncf: u32 = $ncf;
                    let of = if $n == 1 { $of1 } else { (cy >> 31) ^ cf };
                    cy = (cy & 0x10) | ((of ^ ncf) << 31);
                    cf = ncf;
                    res = $v;
                }} }
                macro_rules! shift32 { ($kind:expr, $a:expr, $n:expr) => {{
                    let (a, n): (u32, u32) = ($a, $n);
                    match $kind {
                        4 | 6 => {
                            let v = a << n;
                            let ncf = (a >> (32 - n)) & 1;
                            f_shift!(v, n, ncf, (v >> 31) ^ ncf);
                            v
                        }
                        5 => {
                            let v = a >> n;
                            f_shift!(v, n, (a >> (n - 1)) & 1, a >> 31);
                            v
                        }
                        _ => {
                            let v = ((a as i32) >> n) as u32;
                            f_shift!(v, n, (((a as i32) >> (n - 1)) & 1) as u32, 0);
                            v
                        }
                    }
                }} }

                macro_rules! lt { () => { ((((res ^ cy) >> 31) ^ cf) != 0) } }
                macro_rules! cond { ($cc:expr) => {
                    match $cc {
                        0x0 => ((cy >> 31) ^ cf) != 0,
                        0x1 => ((cy >> 31) ^ cf) == 0,
                        0x2 => cf != 0,
                        0x3 => cf == 0,
                        0x4 => res == 0,
                        0x5 => res != 0,
                        0x6 => cf != 0 || res == 0,
                        0x7 => cf == 0 && res != 0,
                        0x8 => (res as i32) < 0,
                        0x9 => (res as i32) >= 0,
                        0xA => pack_parity(res) != 0,
                        0xB => pack_parity(res) == 0,
                        0xC => lt!(),
                        0xD => !lt!(),
                        0xE => res == 0 || lt!(),
                        _ => res != 0 && !lt!(),
                    }
                } }
                macro_rules! jcc8 { ($cc:expr) => {{
                    if cond!($cc) {
                        jump!(pc.wrapping_add(2).wrapping_offset(s8_at(pc.add(1)) as i32 as isize), 7)
                    }
                    done!(2, 3)
                }} }
                macro_rules! reg8 { ($i:expr) => {{
                    let i: u32 = $i;
                    (r!(i & 3) >> ((i & 4) << 1)) & 0xFF
                }} }
                macro_rules! set_reg8 { ($i:expr, $v:expr) => {{
                    let i: u32 = $i;
                    let p = (regs as *mut u8).add(((i & 3) << 2 | (i >> 2)) as usize);
                    *p = ($v) as u8;
                }} }
                macro_rules! set_reg16 { ($i:expr, $v:expr) => {
                    *(regs.add(($i) as usize) as *mut u16) = ($v) as u16
                } }

                // `op r/m32, r32` and `op r32, r/m32` for plain ALU operations.
                macro_rules! alu_rm_r { ($a:ident, $b:ident, $e:expr) => {{
                    let m = u8_at(pc.add(1));
                    if m < 0xC0 { break 'run }
                    let $a = r!(low3(m));
                    let $b = r!(mid3(m));
                    let v: u32 = $e;
                    r!(low3(m)) = v;
                    done!(2, 4)
                }} }
                macro_rules! alu_r_rm { ($a:ident, $b:ident, $e:expr) => {{
                    let m = u8_at(pc.add(1));
                    let ($b, np) = if m >= 0xC0 {
                        (r!(low3(m)), pc.add(2))
                    } else {
                        let (ea, np) = ea!(pc.add(1), m);
                        (data32(rptr!(ea, 4)), np)
                    };
                    let $a = r!(mid3(m));
                    let v: u32 = $e;
                    r!(mid3(m)) = v;
                    done_at!(np, 4)
                }} }
                macro_rules! alu_eax_imm { ($a:ident, $b:ident, $e:expr) => {{
                    let $a = r!(EAX);
                    let $b = load32(pc.add(1));
                    r!(EAX) = $e;
                    done!(5, 2)
                }} }
                // Group 1 on a 32-bit register; ADC/SBB go to the general path.
                macro_rules! grp1 { ($m:expr, $b:expr, $len:expr) => {{
                    let (m, b): (u32, u32) = ($m, $b);
                    let a = r!(low3(m));
                    let v = match mid3(m) {
                        0 => f_add!(a, b),
                        1 => { let v = a | b; f_logic!(v); v }
                        4 => { let v = a & b; f_logic!(v); v }
                        5 => f_sub!(a, b),
                        6 => { let v = a ^ b; f_logic!(v); v }
                        7 => { let _ = f_sub!(a, b); done!($len, 4) }
                        _ => break 'run,
                    };
                    r!(low3(m)) = v;
                    done!($len, 4)
                }} }
                macro_rules! grp1_mem { ($m:expr, $imm:expr, $ilen:expr) => {{
                    let m: u32 = $m;
                    let (ea, np) = ea!(pc.add(1), m);
                    let b: u32 = $imm(np);
                    if mid3(m) == 7 {
                        let a = data32(rptr!(ea, 4));
                        let _ = f_sub!(a, b);
                        done_at!(np.add($ilen), 4)
                    }
                    if matches!(mid3(m), 2 | 3) { break 'run }
                    let p = wptr!(ea, 4);
                    let a = data32(p);
                    let v = match mid3(m) {
                        0 => f_add!(a, b),
                        1 => { let v = a | b; f_logic!(v); v }
                        4 => { let v = a & b; f_logic!(v); v }
                        5 => f_sub!(a, b),
                        _ => { let v = a ^ b; f_logic!(v); v }
                    };
                    store32(p, v);
                    done_at!(np.add($ilen), 4)
                }} }
                macro_rules! push { ($v:expr) => {{
                    let sp = r!(ESP).wrapping_sub(4);
                    store32(wptr!(sp, 4), $v);
                    r!(ESP) = sp;
                }} }

                let op = u8_at(pc);
                match op {
                    // ---- MOV ----
                    0x89 => {
                        let m = u8_at(pc.add(1));
                        let v = r!(mid3(m));
                        if m >= 0xC0 {
                            r!(low3(m)) = v;
                            done!(2, 3)
                        }
                        let (ea, np) = ea!(pc.add(1), m);
                        store32(wptr!(ea, 4), v);
                        done_at!(np, 3)
                    }
                    0x8B => {
                        let m = u8_at(pc.add(1));
                        if m >= 0xC0 {
                            r!(mid3(m)) = r!(low3(m));
                            done!(2, 3)
                        }
                        let (ea, np) = ea!(pc.add(1), m);
                        r!(mid3(m)) = data32(rptr!(ea, 4));
                        done_at!(np, 3)
                    }
                    0x88 => {
                        let m = u8_at(pc.add(1));
                        let v = reg8!(mid3(m));
                        if m >= 0xC0 {
                            set_reg8!(low3(m), v);
                            done!(2, 3)
                        }
                        let (ea, np) = ea_slow(regs, pc.add(1));
                        *wptr!(ea, 1) = v as u8;
                        done_at!(np, 3)
                    }
                    0x8A => {
                        let m = u8_at(pc.add(1));
                        let (v, np) = if m >= 0xC0 {
                            (reg8!(low3(m)), pc.add(2))
                        } else {
                            let (ea, np) = ea_slow(regs, pc.add(1));
                            (u8_at(rptr!(ea, 1)), np)
                        };
                        set_reg8!(mid3(m), v);
                        done_at!(np, 3)
                    }
                    0x8D => {
                        let m = u8_at(pc.add(1));
                        if m >= 0xC0 { break 'run }
                        let (ea, np) = ea!(pc.add(1), m);
                        r!(mid3(m)) = ea;
                        done_at!(np, 2)
                    }
                    0xB0..=0xB7 => {
                        set_reg8!(low3(op), u8_at(pc.add(1)));
                        done!(2, 2)
                    }
                    0xB8..=0xBF => {
                        r!(low3(op)) = load32(pc.add(1));
                        done!(5, 2)
                    }
                    0xC7 => {
                        let m = u8_at(pc.add(1));
                        if m >= 0xC0 { break 'run }
                        let (ea, np) = ea_slow(regs, pc.add(1));
                        store32(wptr!(ea, 4), load32(np));
                        done_at!(np.add(4), 3)
                    }

                    // ---- ALU ----
                    0x01 => alu_rm_r!(a, b, f_add!(a, b)),
                    0x09 => alu_rm_r!(a, b, { let v = a | b; f_logic!(v); v }),
                    0x21 => alu_rm_r!(a, b, { let v = a & b; f_logic!(v); v }),
                    0x29 => alu_rm_r!(a, b, f_sub!(a, b)),
                    0x31 => alu_rm_r!(a, b, { let v = a ^ b; f_logic!(v); v }),
                    0x03 => alu_r_rm!(a, b, f_add!(a, b)),
                    0x0B => alu_r_rm!(a, b, { let v = a | b; f_logic!(v); v }),
                    0x23 => alu_r_rm!(a, b, { let v = a & b; f_logic!(v); v }),
                    0x2B => alu_r_rm!(a, b, f_sub!(a, b)),
                    0x33 => alu_r_rm!(a, b, { let v = a ^ b; f_logic!(v); v }),
                    0x39 | 0x3B => {
                        let m = u8_at(pc.add(1));
                        let g = r!(mid3(m));
                        let (e, np) = if m >= 0xC0 {
                            (r!(low3(m)), pc.add(2))
                        } else {
                            let (ea, np) = ea!(pc.add(1), m);
                            (data32(rptr!(ea, 4)), np)
                        };
                        let (a, b) = if op == 0x39 { (e, g) } else { (g, e) };
                        let _ = f_sub!(a, b);
                        done_at!(np, 4)
                    }
                    0x85 => {
                        let m = u8_at(pc.add(1));
                        if m < 0xC0 { break 'run }
                        f_logic!(r!(low3(m)) & r!(mid3(m)));
                        done!(2, 4)
                    }
                    0x00 => {
                        let m = u8_at(pc.add(1));
                        if m < 0xC0 { break 'run }
                        let v = f_add8!(reg8!(low3(m)), reg8!(mid3(m)));
                        set_reg8!(low3(m), v);
                        done!(2, 4)
                    }
                    0x08 | 0x84 => {
                        let m = u8_at(pc.add(1));
                        if m < 0xC0 { break 'run }
                        let (a, b) = (reg8!(low3(m)), reg8!(mid3(m)));
                        let v = if op == 0x08 { a | b } else { a & b };
                        f_logic!(v as i8 as i32 as u32);
                        if op == 0x08 { set_reg8!(low3(m), v); }
                        done!(2, 4)
                    }
                    0x05 => alu_eax_imm!(a, b, f_add!(a, b)),
                    0x25 => alu_eax_imm!(a, b, { let v = a & b; f_logic!(v); v }),
                    0x2D => alu_eax_imm!(a, b, f_sub!(a, b)),
                    0x3D => {
                        let _ = f_sub!(r!(EAX), load32(pc.add(1)));
                        done!(5, 2)
                    }
                    0x3C => {
                        let _ = f_sub8!(r!(EAX) & 0xFF, u8_at(pc.add(1)));
                        done!(2, 2)
                    }
                    0xA8 => {
                        f_logic!((r!(EAX) & u8_at(pc.add(1))) as i8 as i32 as u32);
                        done!(2, 2)
                    }
                    0x83 => {
                        let m = u8_at(pc.add(1));
                        if m >= 0xC0 {
                            grp1!(m, s8_at(pc.add(2)), 3)
                        }
                        grp1_mem!(m, |p| s8_at(p), 1)
                    }
                    0x81 => {
                        let m = u8_at(pc.add(1));
                        if m < 0xC0 { grp1_mem!(m, |p| load32(p), 4) }
                        grp1!(m, load32(pc.add(2)), 6)
                    }
                    0x80 => {
                        let m = u8_at(pc.add(1));
                        if m >= 0xC0 {
                            let (a, b) = (reg8!(low3(m)), u8_at(pc.add(2)));
                            let v = match mid3(m) {
                                0 => f_add8!(a, b),
                                1 => { let v = a | b; f_logic!(v as i8 as i32 as u32); v }
                                4 => { let v = a & b; f_logic!(v as i8 as i32 as u32); v }
                                5 => f_sub8!(a, b),
                                6 => { let v = a ^ b; f_logic!(v as i8 as i32 as u32); v }
                                7 => { let _ = f_sub8!(a, b); done!(3, 4) }
                                _ => break 'run,
                            };
                            set_reg8!(low3(m), v);
                            done!(3, 4)
                        }
                        if mid3(m) != 7 { break 'run }
                        let (ea, np) = ea_slow(regs, pc.add(1));
                        let a = u8_at(rptr!(ea, 1));
                        let _ = f_sub8!(a, u8_at(np));
                        done_at!(np.add(1), 4)
                    }
                    0x40..=0x47 => {
                        r!(low3(op)) = f_inc!(r!(low3(op)));
                        done!(1, 2)
                    }
                    0x48..=0x4F => {
                        r!(low3(op)) = f_dec!(r!(low3(op)));
                        done!(1, 2)
                    }
                    0xF6 => {
                        let m = u8_at(pc.add(1));
                        if mid3(m) != 0 { break 'run }
                        let (a, np) = if m >= 0xC0 {
                            (reg8!(low3(m)), pc.add(2))
                        } else {
                            let (ea, np) = ea_slow(regs, pc.add(1));
                            (u8_at(rptr!(ea, 1)), np)
                        };
                        f_logic!((a & u8_at(np)) as i8 as i32 as u32);
                        done_at!(np.add(1), 4)
                    }
                    0xF7 => {
                        let m = u8_at(pc.add(1));
                        if m < 0xC0 { break 'run }
                        match mid3(m) {
                            0 => {
                                f_logic!(r!(low3(m)) & load32(pc.add(2)));
                                done!(6, 4)
                            }
                            2 => {
                                r!(low3(m)) = !r!(low3(m));
                                done!(2, 4)
                            }
                            3 => {
                                r!(low3(m)) = f_sub!(0, r!(low3(m)));
                                done!(2, 4)
                            }
                            _ => break 'run,
                        }
                    }
                    0xC1 => {
                        let m = u8_at(pc.add(1));
                        if m < 0xE0 { break 'run }
                        let n = u8_at(pc.add(2)) & 0x1F;
                        if n != 0 {
                            r!(low3(m)) = shift32!(mid3(m), r!(low3(m)), n);
                        }
                        done!(3, 4)
                    }
                    0xC0 => {
                        let m = u8_at(pc.add(1));
                        let n = u8_at(pc.add(2));
                        if m < 0xE0 || mid3(m) == 7 || n == 0 || n > 7 { break 'run }
                        let a = reg8!(low3(m));
                        let v = if mid3(m) == 5 {
                            let v = a >> n;
                            f_shift!(v, n, (a >> (n - 1)) & 1, a >> 7);
                            v
                        } else {
                            let v = (a << n) & 0xFF;
                            let ncf = (a >> (8 - n)) & 1;
                            f_shift!(v as i8 as i32 as u32, n, ncf, (v >> 7) ^ ncf);
                            v
                        };
                        set_reg8!(low3(m), v);
                        done!(3, 4)
                    }
                    0xF3 => {
                        let cyc = (*c).fast_rep(u8_at(pc.add(1)));
                        if cyc == 0 { break 'run }
                        done!(2, cyc as i32)
                    }
                    0xD1 | 0xD3 => {
                        let m = u8_at(pc.add(1));
                        if m < 0xE0 { break 'run }
                        let n = if op == 0xD1 { 1 } else { r!(1) & 0x1F };
                        if n != 0 {
                            r!(low3(m)) = shift32!(mid3(m), r!(low3(m)), n);
                        }
                        done!(2, if op == 0xD1 { 3 } else { 4 })
                    }
                    0x99 => {
                        r!(EDX) = ((r!(EAX) as i32) >> 31) as u32;
                        done!(1, 2)
                    }

                    // ---- Stack ----
                    0x50..=0x57 => {
                        let v = r!(low3(op));
                        push!(v);
                        done!(1, 2)
                    }
                    0x58..=0x5F => {
                        let sp = r!(ESP);
                        let v = data32(rptr!(sp, 4));
                        r!(ESP) = sp.wrapping_add(4);
                        r!(low3(op)) = v;
                        done!(1, 4)
                    }
                    0x68 => {
                        push!(load32(pc.add(1)));
                        done!(5, 2)
                    }
                    0x6A => {
                        push!(s8_at(pc.add(1)));
                        done!(2, 2)
                    }

                    // ---- Control flow ----
                    0x72 => jcc8!(2),
                    0x73 => jcc8!(3),
                    0x74 => jcc8!(4),
                    0x75 => jcc8!(5),
                    0x7C => jcc8!(0xC),
                    0x7D => jcc8!(0xD),
                    0x7E => jcc8!(0xE),
                    0x7F => jcc8!(0xF),
                    0x70 | 0x71 | 0x76..=0x7B => jcc8!(op & 0xF),
                    0xEB => jump!(pc.wrapping_add(2).wrapping_offset(s8_at(pc.add(1)) as i32 as isize), 7),
                    0xE9 => jump!(pc.wrapping_add(5).wrapping_offset(load32(pc.add(1)) as i32 as isize), 7),
                    0xE8 => {
                        let np = pc.add(5);
                        let ret = eip_of!(np);
                        let rel = load32(pc.add(1));
                        push!(ret);
                        jump_eip!(ret.wrapping_add(rel), 7)
                    }
                    0xC3 => {
                        let sp = r!(ESP);
                        let t = data32(rptr!(sp, 4));
                        r!(ESP) = sp.wrapping_add(4);
                        jump_eip!(t, 10)
                    }
                    0xFF => {
                        let m = u8_at(pc.add(1));
                        let kind = mid3(m);
                        if !matches!(kind, 2 | 4 | 6) { break 'run }
                        let (v, np) = if m >= 0xC0 {
                            (r!(low3(m)), pc.add(2))
                        } else {
                            let (ea, np) = ea_slow(regs, pc.add(1));
                            (data32(rptr!(ea, 4)), np)
                        };
                        if kind == 4 {
                            jump_eip!(v, 10)
                        }
                        if kind == 2 {
                            let ret = eip_of!(np);
                            push!(ret);
                            jump_eip!(v, 10)
                        }
                        push!(v);
                        done_at!(np, 4)
                    }

                    // ---- 0F xx ----
                    0x0F => {
                        let op2 = u8_at(pc.add(1));
                        let m = u8_at(pc.add(2));
                        match op2 {
                            0xB7 | 0xBF => {
                                let (v, np) = if m >= 0xC0 {
                                    (r!(low3(m)) & 0xFFFF, pc.add(3))
                                } else {
                                    let (ea, np) = ea!(pc.add(2), m);
                                    (data16(rptr!(ea, 2)), np)
                                };
                                r!(mid3(m)) = if op2 == 0xB7 { v } else { v as i16 as i32 as u32 };
                                done_at!(np, 3)
                            }
                            0xB6 | 0xBE => {
                                let (v, np) = if m >= 0xC0 {
                                    (reg8!(low3(m)), pc.add(3))
                                } else {
                                    let (ea, np) = ea!(pc.add(2), m);
                                    (u8_at(rptr!(ea, 1)), np)
                                };
                                r!(mid3(m)) = if op2 == 0xB6 { v } else { v as i8 as i32 as u32 };
                                done_at!(np, 3)
                            }
                            0x80..=0x8F => {
                                let taken = match op2 {
                                    0x84 => res == 0,
                                    0x85 => res != 0,
                                    _ => cond!(op2 & 0xF),
                                };
                                if taken {
                                    jump!(pc.wrapping_add(6).wrapping_offset(load32(pc.add(2)) as i32 as isize), 7)
                                }
                                done!(6, 3)
                            }
                            0xAF => {
                                let (b, np) = if m >= 0xC0 {
                                    (r!(low3(m)), pc.add(3))
                                } else {
                                    let (ea, np) = ea!(pc.add(2), m);
                                    (data32(rptr!(ea, 4)), np)
                                };
                                let prod = (r!(mid3(m)) as i32 as i64) * (b as i32 as i64);
                                let v = prod as i32;
                                cf = ((prod >> 32) as i32 != (v >> 31)) as u32;
                                cy &= 0x10; // OF == CF
                                r!(mid3(m)) = v as u32;
                                done_at!(np, 12)
                            }
                            0x90..=0x9F => {
                                if m < 0xC0 { break 'run }
                                let v = cond!(op2 & 0xF) as u32;
                                set_reg8!(low3(m), v);
                                done!(3, 4)
                            }
                            _ => break 'run,
                        }
                    }

                    // ---- 66h: 16-bit forms used by compiled code ----
                    0x66 => {
                        let m = u8_at(pc.add(2));
                        match u8_at(pc.add(1)) {
                            0x89 => {
                                let v = r!(mid3(m));
                                if m >= 0xC0 {
                                    set_reg16!(low3(m), v);
                                    done!(3, 3)
                                }
                                let (ea, np) = ea!(pc.add(2), m);
                                store16(wptr!(ea, 2), v);
                                done_at!(np, 3)
                            }
                            0x8B => {
                                let (v, np) = if m >= 0xC0 {
                                    (r!(low3(m)), pc.add(3))
                                } else {
                                    let (ea, np) = ea_slow(regs, pc.add(2));
                                    (data16(rptr!(ea, 2)), np)
                                };
                                set_reg16!(mid3(m), v);
                                done_at!(np, 3)
                            }
                            o @ (0x39 | 0x3B | 0x03 | 0x85) => {
                                let g = r!(mid3(m)) & 0xFFFF;
                                let (e, np) = if m >= 0xC0 {
                                    (r!(low3(m)) & 0xFFFF, pc.add(3))
                                } else {
                                    let (ea, np) = ea_slow(regs, pc.add(2));
                                    (data16(rptr!(ea, 2)), np)
                                };
                                match o {
                                    0x39 => { let _ = f_sub16!(e, g); }
                                    0x3B => { let _ = f_sub16!(g, e); }
                                    0x03 => {
                                        let v = f_add16!(g, e);
                                        set_reg16!(mid3(m), v);
                                    }
                                    _ => f_logic!((e & g) as i16 as i32 as u32),
                                }
                                done_at!(np, 4)
                            }
                            0x83 if m >= 0xF8 => {
                                let _ = f_sub16!(r!(low3(m)) & 0xFFFF, s8_at(pc.add(3)) & 0xFFFF);
                                done!(4, 4)
                            }
                            0x05 => {
                                let v = f_add16!(r!(EAX) & 0xFFFF, load16(pc.add(2)));
                                set_reg16!(EAX, v);
                                done!(4, 2)
                            }
                            0x81 if m >= 0xF8 || (m & 0xF8) == 0xC0 => {
                                let (a, b) = (r!(low3(m)) & 0xFFFF, load16(pc.add(3)));
                                if m >= 0xF8 {
                                    let _ = f_sub16!(a, b);
                                } else {
                                    let v = f_add16!(a, b);
                                    set_reg16!(low3(m), v);
                                }
                                done!(5, 4)
                            }
                            _ => break 'run,
                        }
                    }
                    0x90 => done!(1, 3),
                    _ => break 'run,
                }
            }
            // Left the loop with `pc` at the next instruction to execute.
            (*c).eip = (*c).fetch_eip_min.wrapping_add((pc as usize).wrapping_sub(base as usize) as u32);
            break 'page;
        }
    }

    let mut f = cpu.eflags & !(FLAG_CF | FLAG_PF | FLAG_AF | FLAG_ZF | FLAG_SF | FLAG_OF);
    f |= cf | (cy & FLAG_AF) | ((res >> 24) & FLAG_SF) | (((cy >> 31) ^ cf) << 11) | pack_parity(res);
    if res == 0 {
        f |= FLAG_ZF;
    }
    cpu.eflags = f;
    limit.wrapping_sub(left as u32)
}
