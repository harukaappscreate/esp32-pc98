//! Intel 80386 CPU core.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! `#![no_std]`, zero external dependencies, no heap allocation.
//! Supports real mode, 32-bit protected mode (GDT/LDT/IDT/TSS Ring 0-3),
//! 2-level paging with a fixed-size software TLB, and `66h`/`67h` prefixes.

#![no_std]

mod fast;
mod flags;
pub mod mmu;
mod modrm;
mod ops;
pub mod pm;

use mmu::{CpuFault, TlbEntry, TLB_SIZE};

// General-purpose register indices (Intel encoding order).
pub const EAX: usize = 0;
pub const ECX: usize = 1;
pub const EDX: usize = 2;
pub const EBX: usize = 3;
pub const ESP: usize = 4;
pub const EBP: usize = 5;
pub const ESI: usize = 6;
pub const EDI: usize = 7;

// Segment register indices (Intel encoding order).
pub const ES: usize = 0;
pub const CS: usize = 1;
pub const SS: usize = 2;
pub const DS: usize = 3;
pub const FS: usize = 4;
pub const GS: usize = 5;

// EFLAGS bit definitions.
pub const FLAG_CF: u32 = 1 << 0;
pub const FLAG_RESERVED_1: u32 = 1 << 1;
pub const FLAG_PF: u32 = 1 << 2;
pub const FLAG_AF: u32 = 1 << 4;
pub const FLAG_ZF: u32 = 1 << 6;
pub const FLAG_SF: u32 = 1 << 7;
pub const FLAG_TF: u32 = 1 << 8;
pub const FLAG_IF: u32 = 1 << 9;
pub const FLAG_DF: u32 = 1 << 10;
pub const FLAG_OF: u32 = 1 << 11;
pub const FLAG_IOPL_MASK: u32 = 3 << 12;
pub const FLAG_NT: u32 = 1 << 14;
pub const FLAG_RF: u32 = 1 << 16;
pub const FLAG_VM: u32 = 1 << 17;

/// Bits writable in EFLAGS on an Intel 80386 (excluding always-1 bit 1).
pub const EFLAGS_WRITABLE_MASK: u32 = FLAG_CF
    | FLAG_PF
    | FLAG_AF
    | FLAG_ZF
    | FLAG_SF
    | FLAG_TF
    | FLAG_IF
    | FLAG_DF
    | FLAG_OF
    | FLAG_IOPL_MASK
    | FLAG_NT
    | FLAG_RF
    | FLAG_VM;

/// Exception vectors.
pub const VEC_DE: u8 = 0;  // Divide error (fault)
pub const VEC_BP: u8 = 3;  // Breakpoint (trap)
pub const VEC_OF: u8 = 4;  // Overflow (trap)
pub const VEC_BR: u8 = 5;  // BOUND range exceeded (fault)
pub const VEC_UD: u8 = 6;  // Invalid opcode (fault)
pub const VEC_NM: u8 = 7;  // Device not available (fault)
pub const VEC_DF: u8 = 8;  // Double fault (abort)
pub const VEC_TS: u8 = 10; // Invalid TSS (fault)
pub const VEC_NP: u8 = 11; // Segment not present (fault)
pub const VEC_SS: u8 = 12; // Stack-segment fault (fault)
pub const VEC_GP: u8 = 13; // General protection fault (fault)
pub const VEC_PF: u8 = 14; // Page fault (fault)

/// Memory, I/O, interrupt, and timing interface between the CPU and machine.
pub trait Bus {
    fn read_u8(&mut self, addr: u32) -> u8;
    fn write_u8(&mut self, addr: u32, val: u8);

    #[inline(always)]
    fn read_u16(&mut self, addr: u32) -> u16 {
        let lo = self.read_u8(addr) as u16;
        let hi = self.read_u8(addr.wrapping_add(1)) as u16;
        lo | (hi << 8)
    }

    #[inline(always)]
    fn read_u32(&mut self, addr: u32) -> u32 {
        let lo = self.read_u16(addr) as u32;
        let hi = self.read_u16(addr.wrapping_add(2)) as u32;
        lo | (hi << 16)
    }

    #[inline(always)]
    fn write_u16(&mut self, addr: u32, val: u16) {
        self.write_u8(addr, val as u8);
        self.write_u8(addr.wrapping_add(1), (val >> 8) as u8);
    }

    #[inline(always)]
    fn write_u32(&mut self, addr: u32, val: u32) {
        self.write_u16(addr, val as u16);
        self.write_u16(addr.wrapping_add(2), (val >> 16) as u16);
    }

    #[inline(always)]
    fn io_read_u8(&mut self, _port: u16) -> u8 {
        0xFF
    }

    #[inline(always)]
    fn io_write_u8(&mut self, _port: u16, _val: u8) {}

    #[inline(always)]
    fn io_read_u16(&mut self, port: u16) -> u16 {
        let lo = self.io_read_u8(port) as u16;
        let hi = self.io_read_u8(port.wrapping_add(1)) as u16;
        lo | (hi << 8)
    }

    #[inline(always)]
    fn io_write_u16(&mut self, port: u16, val: u16) {
        self.io_write_u8(port, val as u8);
        self.io_write_u8(port.wrapping_add(1), (val >> 8) as u8);
    }

    #[inline(always)]
    fn io_read_u32(&mut self, port: u16) -> u32 {
        let lo = self.io_read_u16(port) as u32;
        let hi = self.io_read_u16(port.wrapping_add(2)) as u32;
        lo | (hi << 16)
    }

    #[inline(always)]
    fn io_write_u32(&mut self, port: u16, val: u32) {
        self.io_write_u16(port, val as u16);
        self.io_write_u16(port.wrapping_add(2), (val >> 16) as u16);
    }

    #[inline(always)]
    fn fast_ram_ok(&self) -> bool {
        false
    }

    #[inline(always)]
    fn fast_ram(&self) -> (*mut u8, usize, *mut u8, usize) {
        (core::ptr::null_mut(), 0, core::ptr::null_mut(), 0)
    }

    /// Optional direct linear framebuffer window `(phys_base, host_ptr, len)` for fast string ops.
    #[inline(always)]
    fn fast_lfb(&self) -> (u32, *mut u8, usize) {
        (0, core::ptr::null_mut(), 0)
    }

    #[inline(always)]
    fn has_pending_irq(&self) -> bool {
        true
    }

    #[inline(always)]
    fn poll_irq(&mut self) -> Option<u8> {
        None
    }

    #[inline(always)]
    fn hle_int(&mut self, _cpu: &mut Cpu, _vec: u8) -> bool {
        false
    }

    #[inline(always)]
    fn set_time(&mut self, _now: u64) {}

    #[inline(always)]
    fn deadline(&self) -> u64 {
        u64::MAX
    }
}

/// Segment register with its hidden descriptor cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SegReg {
    pub selector: u16,
    pub base: u32,
    pub limit: u32,
    pub access: u8,
    pub d_b: bool,
    pub g: bool,
}

impl SegReg {
    pub const fn real_default() -> Self {
        Self {
            selector: 0,
            base: 0,
            limit: 0xFFFF,
            access: 0x93,
            d_b: false,
            g: false,
        }
    }
}

/// Descriptor table register (`GDTR` / `IDTR`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DescTable {
    pub base: u32,
    pub limit: u16,
}

/// Optional zero-overhead-when-disabled CPU profiling counters (`--features profile`).
#[cfg(feature = "profile")]
#[derive(Debug, Clone)]
pub struct CpuProfile {
    pub enabled: bool,
    pub insns: u64,
    pub halted_cycles: u64,
    pub opcodes: [u64; 256],
    pub op0f: [u64; 256],
    pub tlb_hits: u64,
    pub tlb_misses: u64,
    pub faults: u64,
}

#[cfg(feature = "profile")]
impl Default for CpuProfile {
    fn default() -> Self {
        Self {
            enabled: false,
            insns: 0,
            halted_cycles: 0,
            opcodes: [0; 256],
            op0f: [0; 256],
            tlb_hits: 0,
            tlb_misses: 0,
            faults: 0,
        }
    }
}

#[cfg(feature = "profile")]
impl CpuProfile {
    pub fn reset(&mut self) {
        self.insns = 0;
        self.halted_cycles = 0;
        self.opcodes = [0; 256];
        self.op0f = [0; 256];
        self.tlb_hits = 0;
        self.tlb_misses = 0;
        self.faults = 0;
    }
}

/// Intel 80386 CPU state (`#[repr(C)]` with hot fields packed near offset 0).
#[repr(C)]
#[derive(Debug, Clone)]
pub struct Cpu {
    pub regs: [u32; 8],        // offset 0..32
    pub eip: u32,              // offset 32
    pub eflags: u32,           // offset 36
    fetch_eip_min: u32,        // offset 40
    fetch_eip_len: u32,        // offset 44 (0 = invalid)
    fetch_host_ptr: *const u8, // offset 48
    fetch_phys_page: u32,      // offset 52
    pub halted: bool,          // offset 56 (ctrl_word byte 0)
    pub interrupt_shadow: bool,// offset 57 (ctrl_word byte 1)
    pub(crate) irq_dirty: bool,// offset 58 (ctrl_word byte 2)
    pub(crate) has_fault: bool,// offset 59 (ctrl_word byte 3)
    pub a20_mask: u32,         // offset 60
    pub cr: [u32; 4],
    pub cpl: u8,
    pub segs: [SegReg; 6],
    pub dr: [u32; 8],
    pub gdtr: DescTable,
    pub idtr: DescTable,
    pub ldtr: SegReg,
    pub tr: SegReg,
    pub cycles: u64,
    tlb_ram_base: usize,
    flat_ext_delta: usize,
    flat_ext_len: u32,
    flat_conv_ptr: *mut u8,
    flat_conv_len: u32,
    flat_lfb_delta: usize,
    flat_lfb_base: u32,
    flat_lfb_len: u32,
    pub tlb: [TlbEntry; TLB_SIZE],
    pending_fault: Option<CpuFault>,
    /// Set when exception delivery failed completely (triple fault): `(vector, eip, error_code)`.
    pub shutdown: Option<(u8, u32, u32)>,
    /// Force every instruction through the general path (for comparing the two).
    pub fast_off: bool,
    #[cfg(feature = "profile")]
    pub prof: CpuProfile,
}

impl Default for Cpu {
    fn default() -> Self {
        Self::new()
    }
}

impl Cpu {
    pub fn new() -> Self {
        let mut cpu = Self {
            regs: [0; 8],
            eip: 0,
            eflags: FLAG_RESERVED_1,
            fetch_eip_min: 0,
            fetch_eip_len: 0,
            fetch_host_ptr: core::ptr::null(),
            fetch_phys_page: 0xFFFF_FFFF,
            halted: false,
            interrupt_shadow: false,
            irq_dirty: false,
            has_fault: false,
            a20_mask: 0xFFFF_FFFF,
            cr: [0; 4],
            cpl: 0,
            segs: [SegReg::real_default(); 6],
            dr: [0; 8],
            gdtr: DescTable { base: 0, limit: 0xFFFF },
            idtr: DescTable { base: 0, limit: 0x03FF },
            ldtr: SegReg::real_default(),
            tr: SegReg::real_default(),
            cycles: 0,
            tlb_ram_base: 0,
            flat_ext_delta: 0,
            flat_ext_len: 0,
            flat_conv_ptr: core::ptr::null_mut(),
            flat_conv_len: 0,
            flat_lfb_delta: 0,
            flat_lfb_base: 0,
            flat_lfb_len: 0,
            tlb: [TlbEntry::default(); TLB_SIZE],
            pending_fault: None,
            shutdown: None,
            fast_off: false,
            #[cfg(feature = "profile")]
            prof: CpuProfile::default(),
        };
        cpu.reset();
        cpu
    }

    pub fn reset(&mut self) {
        self.regs = [0; 8];
        self.regs[EDX] = 0x0000_0308;
        self.segs = [SegReg::real_default(); 6];
        self.segs[CS] = SegReg {
            selector: 0xF000,
            base: 0xFFFF_0000,
            limit: 0xFFFF,
            access: 0x9B,
            d_b: false,
            g: false,
        };
        self.eip = 0x0000_FFF0;
        self.eflags = FLAG_RESERVED_1;
        self.cr = [0x0000_0010, 0, 0, 0];
        self.dr = [0, 0, 0, 0, 0, 0, 0xFFFF_0FF0, 0x0000_0400];
        self.gdtr = DescTable { base: 0, limit: 0xFFFF };
        self.idtr = DescTable { base: 0, limit: 0x03FF };
        self.ldtr = SegReg {
            selector: 0,
            base: 0,
            limit: 0xFFFF,
            access: 0x82,
            d_b: false,
            g: false,
        };
        self.tr = SegReg {
            selector: 0,
            base: 0,
            limit: 0xFFFF,
            access: 0x8B,
            d_b: false,
            g: false,
        };
        self.a20_mask = 0xFFFF_FFFF;
        self.cpl = 0;
        self.halted = false;
        self.interrupt_shadow = false;
        self.irq_dirty = false;
        self.has_fault = false;
        self.cycles = 0;
        self.tlb_flush();
        self.pending_fault = None;
        self.shutdown = None;
    }

    pub fn reset_real_mode(&mut self, cs: u16, ip: u16) {
        self.reset();
        self.regs[EDX] = 0;
        self.segs[CS].selector = cs;
        self.segs[CS].base = (cs as u32) << 4;
        self.eip = ip as u32;
        self.invalidate_fetch_cache();
    }

    /// True when protected mode is active (`CR0.PE == 1`) and not in V86 mode.
    #[inline(always)]
    pub fn pm(&self) -> bool {
        (self.cr[0] & 1) != 0 && !self.flag(FLAG_VM)
    }

    /// True when 2-level paging is enabled (`CR0.PG == 1` and `CR0.PE == 1`).
    #[inline(always)]
    pub fn paging_enabled(&self) -> bool {
        (self.cr[0] & 0x8000_0001) == 0x8000_0001
    }

    #[inline(always)]
    pub fn is_user(&self) -> bool {
        self.cpl == 3
    }

    #[inline(always)]
    pub(crate) fn ctrl_word(&self) -> u32 {
        const _: () = {
            assert!(core::mem::offset_of!(Cpu, halted) % 4 == 0);
            assert!(core::mem::offset_of!(Cpu, interrupt_shadow) == core::mem::offset_of!(Cpu, halted) + 1);
            assert!(core::mem::offset_of!(Cpu, irq_dirty) == core::mem::offset_of!(Cpu, halted) + 2);
            assert!(core::mem::offset_of!(Cpu, has_fault) == core::mem::offset_of!(Cpu, halted) + 3);
        };
        let base = (self as *const Cpu).cast::<u8>();
        // SAFETY: `#[repr(C)]` places the 4 contiguous bools at a 4-byte aligned offset inside `Cpu`.
        unsafe { base.add(core::mem::offset_of!(Cpu, halted)).cast::<u32>().read() }
    }

    #[inline(always)]
    pub(crate) fn has_fault(&self) -> bool {
        self.has_fault
    }

    #[inline(always)]
    pub(crate) fn take_fault(&mut self) -> Option<CpuFault> {
        self.has_fault = false;
        self.pending_fault.take()
    }

    #[inline(always)]
    pub fn invalidate_fetch_cache(&mut self) {
        self.fetch_eip_min = 0;
        self.fetch_eip_len = 0;
        self.fetch_phys_page = 0xFFFF_FFFF;
        self.fetch_host_ptr = core::ptr::null();
    }

    #[inline(always)]
    pub fn invlpg(&mut self, linear: u32) {
        mmu::invlpg(&mut self.tlb, linear);
        self.invalidate_fetch_cache();
    }

    #[inline(always)]
    pub fn tlb_flush(&mut self) {
        mmu::flush_tlb(&mut self.tlb);
        self.invalidate_fetch_cache();
    }

    #[inline(always)]
    pub fn set_a20(&mut self, enabled: bool) {
        self.a20_mask = if enabled { 0xFFFF_FFFF } else { 0xFFEF_FFFF };
        self.tlb_flush();
    }

    #[inline(always)]
    pub fn a20_enabled(&self) -> bool {
        (self.a20_mask & (1 << 20)) != 0
    }

    #[inline(always)]
    pub fn load_seg_real(&mut self, seg: usize, val: u16) {
        self.segs[seg].selector = val;
        self.segs[seg].base = (val as u32) << 4;
        if seg == CS {
            self.segs[CS].d_b = false;
            self.invalidate_fetch_cache();
        }
    }

    // ---- Register accessors ----

    #[inline(always)]
    pub fn reg8(&self, idx: u8) -> u8 {
        let r = (idx & 3) as usize;
        if (idx & 4) == 0 {
            self.regs[r] as u8
        } else {
            (self.regs[r] >> 8) as u8
        }
    }

    #[inline(always)]
    pub fn set_reg8(&mut self, idx: u8, val: u8) {
        let r = (idx & 3) as usize;
        if (idx & 4) == 0 {
            self.regs[r] = (self.regs[r] & 0xFFFF_FF00) | (val as u32);
        } else {
            self.regs[r] = (self.regs[r] & 0xFFFF_00FF) | ((val as u32) << 8);
        }
    }

    #[inline(always)]
    pub fn reg16(&self, idx: usize) -> u16 {
        self.regs[idx & 7] as u16
    }

    #[inline(always)]
    pub fn set_reg16(&mut self, idx: usize, val: u16) {
        let r = idx & 7;
        self.regs[r] = (self.regs[r] & 0xFFFF_0000) | (val as u32);
    }

    #[inline(always)]
    pub fn reg32(&self, idx: usize) -> u32 {
        self.regs[idx & 7]
    }

    #[inline(always)]
    pub fn set_reg32(&mut self, idx: usize, val: u32) {
        self.regs[idx & 7] = val;
    }

    #[inline(always)] pub fn eax(&self) -> u32 { self.regs[EAX] }
    #[inline(always)] pub fn set_eax(&mut self, v: u32) { self.regs[EAX] = v; }
    #[inline(always)] pub fn ecx(&self) -> u32 { self.regs[ECX] }
    #[inline(always)] pub fn set_ecx(&mut self, v: u32) { self.regs[ECX] = v; }
    #[inline(always)] pub fn edx(&self) -> u32 { self.regs[EDX] }
    #[inline(always)] pub fn set_edx(&mut self, v: u32) { self.regs[EDX] = v; }
    #[inline(always)] pub fn ebx(&self) -> u32 { self.regs[EBX] }
    #[inline(always)] pub fn set_ebx(&mut self, v: u32) { self.regs[EBX] = v; }
    #[inline(always)] pub fn esp(&self) -> u32 { self.regs[ESP] }
    #[inline(always)] pub fn set_esp(&mut self, v: u32) { self.regs[ESP] = v; }
    #[inline(always)] pub fn ebp(&self) -> u32 { self.regs[EBP] }
    #[inline(always)] pub fn set_ebp(&mut self, v: u32) { self.regs[EBP] = v; }
    #[inline(always)] pub fn esi(&self) -> u32 { self.regs[ESI] }
    #[inline(always)] pub fn set_esi(&mut self, v: u32) { self.regs[ESI] = v; }
    #[inline(always)] pub fn edi(&self) -> u32 { self.regs[EDI] }
    #[inline(always)] pub fn set_edi(&mut self, v: u32) { self.regs[EDI] = v; }

    #[inline(always)] pub fn ax(&self) -> u16 { self.reg16(EAX) }
    #[inline(always)] pub fn set_ax(&mut self, v: u16) { self.set_reg16(EAX, v); }
    #[inline(always)] pub fn cx(&self) -> u16 { self.reg16(ECX) }
    #[inline(always)] pub fn set_cx(&mut self, v: u16) { self.set_reg16(ECX, v); }
    #[inline(always)] pub fn dx(&self) -> u16 { self.reg16(EDX) }
    #[inline(always)] pub fn set_dx(&mut self, v: u16) { self.set_reg16(EDX, v); }
    #[inline(always)] pub fn bx(&self) -> u16 { self.reg16(EBX) }
    #[inline(always)] pub fn set_bx(&mut self, v: u16) { self.set_reg16(EBX, v); }
    #[inline(always)] pub fn sp(&self) -> u16 { self.reg16(ESP) }
    #[inline(always)] pub fn set_sp(&mut self, v: u16) { self.set_reg16(ESP, v); }
    #[inline(always)] pub fn bp(&self) -> u16 { self.reg16(EBP) }
    #[inline(always)] pub fn set_bp(&mut self, v: u16) { self.set_reg16(EBP, v); }
    #[inline(always)] pub fn si(&self) -> u16 { self.reg16(ESI) }
    #[inline(always)] pub fn set_si(&mut self, v: u16) { self.set_reg16(ESI, v); }
    #[inline(always)] pub fn di(&self) -> u16 { self.reg16(EDI) }
    #[inline(always)] pub fn set_di(&mut self, v: u16) { self.set_reg16(EDI, v); }

    #[inline(always)] pub fn al(&self) -> u8 { self.reg8(0) }
    #[inline(always)] pub fn set_al(&mut self, v: u8) { self.set_reg8(0, v); }
    #[inline(always)] pub fn ah(&self) -> u8 { self.reg8(4) }
    #[inline(always)] pub fn set_ah(&mut self, v: u8) { self.set_reg8(4, v); }

    // ---- Flags ----

    #[inline(always)]
    pub fn flag(&self, bit: u32) -> bool {
        (self.eflags & bit) != 0
    }

    #[inline(always)]
    pub fn set_flag(&mut self, bit: u32, v: bool) {
        if v {
            self.eflags |= bit;
        } else {
            self.eflags &= !bit;
        }
    }

    #[inline(always)]
    pub fn set_eflags(&mut self, v: u32) {
        self.eflags = (v & EFLAGS_WRITABLE_MASK) | FLAG_RESERVED_1;
    }

    #[inline(always)]
    pub fn set_flags16(&mut self, v: u16) {
        self.eflags = (self.eflags & 0xFFFF_0000) | ((v as u32) & EFLAGS_WRITABLE_MASK) | FLAG_RESERVED_1;
    }

    #[inline(always)]
    pub fn cond(&self, cc: u8) -> bool {
        let f = self.eflags;
        match cc & 0x0F {
            0x0 => (f & FLAG_OF) != 0,
            0x1 => (f & FLAG_OF) == 0,
            0x2 => (f & FLAG_CF) != 0,
            0x3 => (f & FLAG_CF) == 0,
            0x4 => (f & FLAG_ZF) != 0,
            0x5 => (f & FLAG_ZF) == 0,
            0x6 => (f & (FLAG_CF | FLAG_ZF)) != 0,
            0x7 => (f & (FLAG_CF | FLAG_ZF)) == 0,
            0x8 => (f & FLAG_SF) != 0,
            0x9 => (f & FLAG_SF) == 0,
            0xA => (f & FLAG_PF) != 0,
            0xB => (f & FLAG_PF) == 0,
            0xC => ((f & FLAG_SF) != 0) != ((f & FLAG_OF) != 0),
            0xD => ((f & FLAG_SF) != 0) == ((f & FLAG_OF) != 0),
            0xE => (f & FLAG_ZF) != 0 || (((f & FLAG_SF) != 0) != ((f & FLAG_OF) != 0)),
            _ => (f & FLAG_ZF) == 0 && (((f & FLAG_SF) != 0) == ((f & FLAG_OF) != 0)),
        }
    }

    // ---- Memory & Stack helpers (paging-aware with fast real-mode bypass) ----

    #[inline(always)]
    pub fn linear_addr(&self, seg: usize, offset: u32) -> u32 {
        self.segs[seg].base.wrapping_add(offset)
    }

    #[inline(always)]
    pub(crate) fn linear_addr_fast(&self, seg: usize, offset: u32) -> u32 {
        debug_assert!(seg < 6);
        unsafe { self.segs.get_unchecked(seg).base.wrapping_add(offset) }
    }

    #[inline(always)]
    pub fn phys_addr(&self, linear: u32) -> u32 {
        linear & self.a20_mask
    }

    #[inline(always)]
    pub(crate) fn record_fault(&mut self, f: CpuFault) {
        if !self.has_fault {
            self.pending_fault = Some(f);
            self.has_fault = true;
        }
        self.invalidate_fetch_cache();
    }

    #[inline(always)]
    fn check_smc_page(&mut self, phys: u32) {
        if (phys & 0xFFFF_F000) == self.fetch_phys_page {
            self.invalidate_fetch_cache();
        }
    }

    #[inline(always)]
    fn check_smc_range(&mut self, phys: u32, size: u32) {
        let end_off = size - 1;
        if phys.wrapping_add(end_off).wrapping_sub(self.fetch_phys_page) < 4096 + end_off {
            self.invalidate_fetch_cache();
        }
    }

    #[inline(always)]
    pub(crate) fn read_u16_le_ptr(q: *const u8) -> u16 {
        #[cfg(target_endian = "little")]
        if ((q as usize) & 1) == 0 {
            return unsafe { *(q as *const u16) };
        }
        unsafe { u16::from_le_bytes([*q, *q.add(1)]) }
    }

    #[inline(always)]
    pub(crate) fn write_u16_le_ptr(q: *mut u8, val: u16) {
        #[cfg(target_endian = "little")]
        if ((q as usize) & 1) == 0 {
            unsafe { *(q as *mut u16) = val };
            return;
        }
        let b = val.to_le_bytes();
        unsafe { core::ptr::copy_nonoverlapping(b.as_ptr(), q, 2) };
    }

    #[inline(always)]
    pub(crate) fn read_u32_le_ptr(q: *const u8) -> u32 {
        #[cfg(target_endian = "little")]
        if ((q as usize) & 3) == 0 {
            return unsafe { *(q as *const u32) };
        }
        unsafe { u32::from_le_bytes([*q, *q.add(1), *q.add(2), *q.add(3)]) }
    }

    #[inline(always)]
    pub(crate) fn write_u32_le_ptr(q: *mut u8, val: u32) {
        #[cfg(target_endian = "little")]
        if ((q as usize) & 3) == 0 {
            unsafe { *(q as *mut u32) = val };
            return;
        }
        let b = val.to_le_bytes();
        unsafe { core::ptr::copy_nonoverlapping(b.as_ptr(), q, 4) };
    }

    #[inline(always)]
    pub(crate) fn resolve_ram_page(bus: &impl Bus, phys_page: u32) -> *mut u8 {
        let (conv_p, conv_len, ext_p, ext_len) = bus.fast_ram();
        if conv_p.is_null() {
            return core::ptr::null_mut();
        }
        if phys_page >= 0x10_0000 {
            let off = (phys_page - 0x10_0000) as usize;
            if off + 4096 <= ext_len {
                unsafe { ext_p.add(off) }
            } else {
                core::ptr::null_mut()
            }
        } else if (phys_page as usize) + 4096 <= conv_len {
            unsafe { conv_p.add(phys_page as usize) }
        } else {
            core::ptr::null_mut()
        }
    }

    #[inline(always)]
    pub(crate) fn sync_fast_ram(&mut self, bus: &impl Bus) {
        let (conv_p, conv_len, ext_p, ext_len) = bus.fast_ram();
        let base = conv_p as usize;
        if base != self.tlb_ram_base {
            self.tlb_flush();
            self.tlb_ram_base = base;
        }
        if !conv_p.is_null() {
            self.flat_conv_ptr = conv_p;
            self.flat_conv_len = conv_len as u32;
            if !ext_p.is_null() && ext_len > 0 {
                self.flat_ext_delta = (ext_p as usize).wrapping_sub(0x10_0000);
                self.flat_ext_len = ext_len as u32;
            } else {
                self.flat_ext_delta = 0;
                self.flat_ext_len = 0;
            }
            let (lfb_base, lfb_ptr, lfb_len) = bus.fast_lfb();
            if !lfb_ptr.is_null() && lfb_len > 0 {
                self.flat_lfb_base = lfb_base;
                self.flat_lfb_delta = (lfb_ptr as usize).wrapping_sub(lfb_base as usize);
                self.flat_lfb_len = lfb_len as u32;
            } else {
                self.flat_lfb_base = 0;
                self.flat_lfb_delta = 0;
                self.flat_lfb_len = 0;
            }
        } else {
            self.flat_conv_ptr = core::ptr::null_mut();
            self.flat_conv_len = 0;
            self.flat_ext_delta = 0;
            self.flat_ext_len = 0;
            self.flat_lfb_base = 0;
            self.flat_lfb_delta = 0;
            self.flat_lfb_len = 0;
        }
    }

    #[inline(always)]
    fn phys_read_u8(bus: &mut impl Bus, p: u32) -> u8 {
        let (conv_p, conv_len, ext_p, ext_len) = bus.fast_ram();
        if !conv_p.is_null() {
            if p >= 0x10_0000 {
                let off = (p - 0x10_0000) as usize;
                if off < ext_len {
                    return unsafe { *ext_p.add(off) };
                }
            } else if (p as usize) < conv_len {
                return unsafe { *conv_p.add(p as usize) };
            }
        }
        bus.read_u8(p)
    }

    #[inline(always)]
    fn phys_write_u8(bus: &mut impl Bus, p: u32, val: u8) {
        let (conv_p, conv_len, ext_p, ext_len) = bus.fast_ram();
        if !conv_p.is_null() {
            if p >= 0x10_0000 {
                let off = (p - 0x10_0000) as usize;
                if off < ext_len {
                    unsafe { *ext_p.add(off) = val };
                    return;
                }
            } else if (p as usize) < conv_len {
                unsafe { *conv_p.add(p as usize) = val };
                return;
            }
        }
        bus.write_u8(p, val);
    }

    #[inline(always)]
    fn phys_read_u16(bus: &mut impl Bus, p: u32) -> u16 {
        let (conv_p, conv_len, ext_p, ext_len) = bus.fast_ram();
        if !conv_p.is_null() {
            if p >= 0x10_0000 {
                let off = (p - 0x10_0000) as usize;
                if off + 2 <= ext_len {
                    return Self::read_u16_le_ptr(unsafe { ext_p.add(off) });
                }
            } else if (p as usize) + 2 <= conv_len {
                return Self::read_u16_le_ptr(unsafe { conv_p.add(p as usize) });
            }
        }
        bus.read_u16(p)
    }

    #[inline(always)]
    fn phys_write_u16(bus: &mut impl Bus, p: u32, val: u16) {
        let (conv_p, conv_len, ext_p, ext_len) = bus.fast_ram();
        if !conv_p.is_null() {
            if p >= 0x10_0000 {
                let off = (p - 0x10_0000) as usize;
                if off + 2 <= ext_len {
                    Self::write_u16_le_ptr(unsafe { ext_p.add(off) }, val);
                    return;
                }
                let (lfb_base, lfb_ptr, lfb_len) = bus.fast_lfb();
                if !lfb_ptr.is_null() && p >= lfb_base {
                    let loff = (p - lfb_base) as usize;
                    if loff + 2 <= lfb_len {
                        Self::write_u16_le_ptr(unsafe { lfb_ptr.add(loff) }, val);
                        return;
                    }
                }
            } else if (p as usize) + 2 <= conv_len {
                Self::write_u16_le_ptr(unsafe { conv_p.add(p as usize) }, val);
                return;
            }
        }
        bus.write_u16(p, val);
    }

    #[inline(always)]
    fn phys_read_u32(bus: &mut impl Bus, p: u32) -> u32 {
        let (conv_p, conv_len, ext_p, ext_len) = bus.fast_ram();
        if !conv_p.is_null() {
            if p >= 0x10_0000 {
                let off = (p - 0x10_0000) as usize;
                if off + 4 <= ext_len {
                    return Self::read_u32_le_ptr(unsafe { ext_p.add(off) });
                }
                let (lfb_base, lfb_ptr, lfb_len) = bus.fast_lfb();
                if !lfb_ptr.is_null() && p >= lfb_base {
                    let loff = (p - lfb_base) as usize;
                    if loff + 4 <= lfb_len {
                        return Self::read_u32_le_ptr(unsafe { lfb_ptr.add(loff) });
                    }
                }
            } else if (p as usize) + 4 <= conv_len {
                return Self::read_u32_le_ptr(unsafe { conv_p.add(p as usize) });
            }
        }
        bus.read_u32(p)
    }

    #[inline(always)]
    fn phys_write_u32(bus: &mut impl Bus, p: u32, val: u32) {
        let (conv_p, conv_len, ext_p, ext_len) = bus.fast_ram();
        if !conv_p.is_null() {
            if p >= 0x10_0000 {
                let off = (p - 0x10_0000) as usize;
                if off + 4 <= ext_len {
                    Self::write_u32_le_ptr(unsafe { ext_p.add(off) }, val);
                    return;
                }
                let (lfb_base, lfb_ptr, lfb_len) = bus.fast_lfb();
                if !lfb_ptr.is_null() && p >= lfb_base {
                    let loff = (p - lfb_base) as usize;
                    if loff + 4 <= lfb_len {
                        Self::write_u32_le_ptr(unsafe { lfb_ptr.add(loff) }, val);
                        return;
                    }
                }
            } else if (p as usize) + 4 <= conv_len {
                Self::write_u32_le_ptr(unsafe { conv_p.add(p as usize) }, val);
                return;
            }
        }
        bus.write_u32(p, val);
    }

    #[cold]
    #[inline(never)]
    fn mem_read_u8_tlb_miss(&mut self, bus: &mut impl Bus, lin: u32) -> u8 {
        match mmu::translate_page_fast(self, bus, lin, false, self.is_user()) {
            Ok((p, hp)) => {
                if !hp.is_null() && bus.fast_ram_ok() {
                    unsafe { *hp.add((lin & 0xFFF) as usize) }
                } else {
                    Self::phys_read_u8(bus, p)
                }
            }
            Err(f) => {
                self.record_fault(f);
                0
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn mem_write_u8_tlb_miss(&mut self, bus: &mut impl Bus, lin: u32, val: u8) {
        match mmu::translate_page_fast(self, bus, lin, true, self.is_user()) {
            Ok((p, hp)) => {
                self.check_smc_page(p);
                if !hp.is_null() && bus.fast_ram_ok() {
                    unsafe { *hp.add((lin & 0xFFF) as usize) = val };
                } else {
                    Self::phys_write_u8(bus, p, val);
                }
            }
            Err(f) => self.record_fault(f),
        }
    }

    #[cold]
    #[inline(never)]
    fn mem_read_u16_tlb_miss(&mut self, bus: &mut impl Bus, lin: u32) -> u16 {
        match mmu::translate_page_fast(self, bus, lin, false, self.is_user()) {
            Ok((p, hp)) => {
                if !hp.is_null() && bus.fast_ram_ok() {
                    Self::read_u16_le_ptr(unsafe { hp.add((lin & 0xFFF) as usize) })
                } else {
                    Self::phys_read_u16(bus, p)
                }
            }
            Err(f) => {
                self.record_fault(f);
                0
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn mem_write_u16_tlb_miss(&mut self, bus: &mut impl Bus, lin: u32, val: u16) {
        match mmu::translate_page_fast(self, bus, lin, true, self.is_user()) {
            Ok((p, hp)) => {
                self.check_smc_page(p);
                if !hp.is_null() && bus.fast_ram_ok() {
                    Self::write_u16_le_ptr(unsafe { hp.add((lin & 0xFFF) as usize) }, val);
                } else {
                    Self::phys_write_u16(bus, p, val);
                }
            }
            Err(f) => self.record_fault(f),
        }
    }

    #[cold]
    #[inline(never)]
    fn mem_read_u32_tlb_miss(&mut self, bus: &mut impl Bus, lin: u32) -> u32 {
        match mmu::translate_page_fast(self, bus, lin, false, self.is_user()) {
            Ok((p, hp)) => {
                if !hp.is_null() && bus.fast_ram_ok() {
                    Self::read_u32_le_ptr(unsafe { hp.add((lin & 0xFFF) as usize) })
                } else {
                    Self::phys_read_u32(bus, p)
                }
            }
            Err(f) => {
                self.record_fault(f);
                0
            }
        }
    }

    #[cold]
    #[inline(never)]
    fn mem_write_u32_tlb_miss(&mut self, bus: &mut impl Bus, lin: u32, val: u32) {
        match mmu::translate_page_fast(self, bus, lin, true, self.is_user()) {
            Ok((p, hp)) => {
                self.check_smc_page(p);
                if !hp.is_null() && bus.fast_ram_ok() {
                    Self::write_u32_le_ptr(unsafe { hp.add((lin & 0xFFF) as usize) }, val);
                } else {
                    Self::phys_write_u32(bus, p, val);
                }
            }
            Err(f) => self.record_fault(f),
        }
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn mem_read_u8(&mut self, bus: &mut impl Bus, seg: usize, offset: u32) -> u8 {
        if self.has_fault {
            return 0;
        }
        let lin = self.linear_addr_fast(seg, offset);
        if !self.paging_enabled() {
            let p = lin & self.a20_mask;
            let off = p.wrapping_sub(0x10_0000);
            if off < self.flat_ext_len {
                return unsafe { *(self.flat_ext_delta.wrapping_add(p as usize) as *const u8) };
            }
            if p < self.flat_conv_len {
                return unsafe { *self.flat_conv_ptr.add(p as usize) };
            }
            return bus.read_u8(p);
        }
        let hp = mmu::tlb_read_ptr(self, lin, self.is_user());
        if !hp.is_null() {
            return unsafe { *hp };
        }
        self.mem_read_u8_tlb_miss(bus, lin)
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn mem_write_u8(&mut self, bus: &mut impl Bus, seg: usize, offset: u32, val: u8) {
        if self.has_fault {
            return;
        }
        let lin = self.linear_addr_fast(seg, offset);
        if !self.paging_enabled() {
            let p = lin & self.a20_mask;
            self.check_smc_page(p);
            let off = p.wrapping_sub(0x10_0000);
            if off < self.flat_ext_len {
                unsafe { *(self.flat_ext_delta.wrapping_add(p as usize) as *mut u8) = val };
                return;
            }
            if p < self.flat_conv_len {
                unsafe { *self.flat_conv_ptr.add(p as usize) = val };
                return;
            }
            bus.write_u8(p, val);
            return;
        }
        let (hp, phys_page) = mmu::tlb_write_ptr(self, lin, self.is_user());
        if !hp.is_null() {
            if phys_page == self.fetch_phys_page {
                self.invalidate_fetch_cache();
            }
            unsafe { *hp = val };
            return;
        }
        self.mem_write_u8_tlb_miss(bus, lin, val);
    }

    #[cold]
    #[inline(never)]
    fn mem_read_u16_slow(&mut self, bus: &mut impl Bus, seg: usize, offset: u32, lin: u32) -> u16 {
        if !self.paging_enabled() {
            let lo = Self::phys_read_u8(bus, lin & self.a20_mask) as u16;
            let hi = Self::phys_read_u8(bus, lin.wrapping_add(1) & self.a20_mask) as u16;
            return lo | (hi << 8);
        }
        let lo = self.mem_read_u8(bus, seg, offset) as u16;
        let hi = self.mem_read_u8(bus, seg, offset.wrapping_add(1)) as u16;
        lo | (hi << 8)
    }

    #[cold]
    #[inline(never)]
    fn mem_write_u16_slow(&mut self, bus: &mut impl Bus, lin: u32, val: u16) {
        if !self.paging_enabled() {
            let p0 = lin & self.a20_mask;
            let p1 = lin.wrapping_add(1) & self.a20_mask;
            self.check_smc_page(p0);
            self.check_smc_page(p1);
            Self::phys_write_u8(bus, p0, val as u8);
            Self::phys_write_u8(bus, p1, (val >> 8) as u8);
            return;
        }
        let is_user = self.is_user();
        let p0 = match mmu::translate(self, bus, lin, true, is_user) {
            Ok(p) => p,
            Err(f) => { self.record_fault(f); return; }
        };
        let p1 = match mmu::translate(self, bus, lin.wrapping_add(1), true, is_user) {
            Ok(p) => p,
            Err(f) => { self.record_fault(f); return; }
        };
        self.check_smc_page(p0);
        self.check_smc_page(p1);
        Self::phys_write_u8(bus, p0, val as u8);
        Self::phys_write_u8(bus, p1, (val >> 8) as u8);
    }

    #[cold]
    #[inline(never)]
    fn mem_read_u32_slow(&mut self, bus: &mut impl Bus, seg: usize, offset: u32, lin: u32) -> u32 {
        if !self.paging_enabled() {
            let b0 = Self::phys_read_u8(bus, lin & self.a20_mask);
            let b1 = Self::phys_read_u8(bus, lin.wrapping_add(1) & self.a20_mask);
            let b2 = Self::phys_read_u8(bus, lin.wrapping_add(2) & self.a20_mask);
            let b3 = Self::phys_read_u8(bus, lin.wrapping_add(3) & self.a20_mask);
            return u32::from_le_bytes([b0, b1, b2, b3]);
        }
        let lo = self.mem_read_u16(bus, seg, offset) as u32;
        let hi = self.mem_read_u16(bus, seg, offset.wrapping_add(2)) as u32;
        lo | (hi << 16)
    }

    #[cold]
    #[inline(never)]
    fn mem_write_u32_slow(&mut self, bus: &mut impl Bus, lin: u32, val: u32) {
        let bytes = val.to_le_bytes();
        if !self.paging_enabled() {
            for i in 0..4u32 {
                let p = lin.wrapping_add(i) & self.a20_mask;
                self.check_smc_page(p);
                Self::phys_write_u8(bus, p, bytes[i as usize]);
            }
            return;
        }
        let is_user = self.is_user();
        let mut phys = [0u32; 4];
        for i in 0..4u32 {
            match mmu::translate(self, bus, lin.wrapping_add(i), true, is_user) {
                Ok(p) => phys[i as usize] = p,
                Err(f) => { self.record_fault(f); return; }
            }
        }
        for i in 0..4 {
            self.check_smc_page(phys[i]);
            Self::phys_write_u8(bus, phys[i], bytes[i]);
        }
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn mem_read_u16(&mut self, bus: &mut impl Bus, seg: usize, offset: u32) -> u16 {
        let lin = self.linear_addr_fast(seg, offset);
        if !self.paging_enabled() {
            if self.a20_mask == 0xFFFF_FFFF {
                let off = lin.wrapping_sub(0x10_0000);
                if off < self.flat_ext_len.saturating_sub(1) {
                    return Self::read_u16_le_ptr(self.flat_ext_delta.wrapping_add(lin as usize) as *const u8);
                }
                if lin < self.flat_conv_len.saturating_sub(1) {
                    return Self::read_u16_le_ptr(unsafe { self.flat_conv_ptr.add(lin as usize) });
                }
                return bus.read_u16(lin);
            }
            return self.mem_read_u16_slow(bus, seg, offset, lin);
        }
        if (lin & 0xFFF) <= 0xFFE {
            let hp = mmu::tlb_read_ptr(self, lin, self.is_user());
            if !hp.is_null() {
                return Self::read_u16_le_ptr(hp);
            }
            return self.mem_read_u16_tlb_miss(bus, lin);
        }
        self.mem_read_u16_slow(bus, seg, offset, lin)
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn mem_write_u16(&mut self, bus: &mut impl Bus, seg: usize, offset: u32, val: u16) {
        if self.has_fault {
            return;
        }
        let lin = self.linear_addr_fast(seg, offset);
        if !self.paging_enabled() {
            if self.a20_mask == 0xFFFF_FFFF {
                self.check_smc_range(lin, 2);
                let off = lin.wrapping_sub(0x10_0000);
                if off < self.flat_ext_len.saturating_sub(1) {
                    Self::write_u16_le_ptr(self.flat_ext_delta.wrapping_add(lin as usize) as *mut u8, val);
                    return;
                }
                if lin < self.flat_conv_len.saturating_sub(1) {
                    Self::write_u16_le_ptr(unsafe { self.flat_conv_ptr.add(lin as usize) }, val);
                    return;
                }
                let loff = lin.wrapping_sub(self.flat_lfb_base);
                if loff < self.flat_lfb_len.saturating_sub(1) {
                    Self::write_u16_le_ptr(self.flat_lfb_delta.wrapping_add(lin as usize) as *mut u8, val);
                    return;
                }
                bus.write_u16(lin, val);
                return;
            }
            self.mem_write_u16_slow(bus, lin, val);
            return;
        }
        if (lin & 0xFFF) <= 0xFFE {
            let (hp, phys_page) = mmu::tlb_write_ptr(self, lin, self.is_user());
            if !hp.is_null() {
                if phys_page == self.fetch_phys_page {
                    self.invalidate_fetch_cache();
                }
                Self::write_u16_le_ptr(hp, val);
                return;
            }
            self.mem_write_u16_tlb_miss(bus, lin, val);
            return;
        }
        self.mem_write_u16_slow(bus, lin, val);
    }

    #[inline(always)]
    fn mem_read_u32_inner(&mut self, bus: &mut impl Bus, seg: usize, offset: u32) -> u32 {
        let lin = self.linear_addr_fast(seg, offset);
        if !self.paging_enabled() {
            if self.a20_mask == 0xFFFF_FFFF {
                let off = lin.wrapping_sub(0x10_0000);
                if off < self.flat_ext_len.saturating_sub(3) {
                    return Self::read_u32_le_ptr(self.flat_ext_delta.wrapping_add(lin as usize) as *const u8);
                }
                if lin < self.flat_conv_len.saturating_sub(3) {
                    return Self::read_u32_le_ptr(unsafe { self.flat_conv_ptr.add(lin as usize) });
                }
                let loff = lin.wrapping_sub(self.flat_lfb_base);
                if loff < self.flat_lfb_len.saturating_sub(3) {
                    return Self::read_u32_le_ptr(self.flat_lfb_delta.wrapping_add(lin as usize) as *const u8);
                }
                return bus.read_u32(lin);
            }
            return self.mem_read_u32_slow(bus, seg, offset, lin);
        }
        if (lin & 0xFFF) <= 0xFFC {
            let hp = mmu::tlb_read_ptr(self, lin, self.is_user());
            if !hp.is_null() {
                return Self::read_u32_le_ptr(hp);
            }
            return self.mem_read_u32_tlb_miss(bus, lin);
        }
        self.mem_read_u32_slow(bus, seg, offset, lin)
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn mem_read_u32(&mut self, bus: &mut impl Bus, seg: usize, offset: u32) -> u32 {
        self.mem_read_u32_inner(bus, seg, offset)
    }

    #[inline(always)]
    fn mem_write_u32_inner(&mut self, bus: &mut impl Bus, seg: usize, offset: u32, val: u32) {
        if self.has_fault {
            return;
        }
        let lin = self.linear_addr_fast(seg, offset);
        if !self.paging_enabled() {
            if self.a20_mask == 0xFFFF_FFFF {
                self.check_smc_range(lin, 4);
                let off = lin.wrapping_sub(0x10_0000);
                if off < self.flat_ext_len.saturating_sub(3) {
                    Self::write_u32_le_ptr(self.flat_ext_delta.wrapping_add(lin as usize) as *mut u8, val);
                    return;
                }
                if lin < self.flat_conv_len.saturating_sub(3) {
                    Self::write_u32_le_ptr(unsafe { self.flat_conv_ptr.add(lin as usize) }, val);
                    return;
                }
                let loff = lin.wrapping_sub(self.flat_lfb_base);
                if loff < self.flat_lfb_len.saturating_sub(3) {
                    Self::write_u32_le_ptr(self.flat_lfb_delta.wrapping_add(lin as usize) as *mut u8, val);
                    return;
                }
                bus.write_u32(lin, val);
                return;
            }
            self.mem_write_u32_slow(bus, lin, val);
            return;
        }
        if (lin & 0xFFF) <= 0xFFC {
            let (hp, phys_page) = mmu::tlb_write_ptr(self, lin, self.is_user());
            if !hp.is_null() {
                if phys_page == self.fetch_phys_page {
                    self.invalidate_fetch_cache();
                }
                Self::write_u32_le_ptr(hp, val);
                return;
            }
            self.mem_write_u32_tlb_miss(bus, lin, val);
            return;
        }
        self.mem_write_u32_slow(bus, lin, val);
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn mem_write_u32(&mut self, bus: &mut impl Bus, seg: usize, offset: u32, val: u32) {
        self.mem_write_u32_inner(bus, seg, offset, val);
    }

    #[inline(always)]
    pub fn linear_read_u8(&mut self, bus: &mut impl Bus, linear: u32) -> u8 {
        if !self.paging_enabled() {
            return Self::phys_read_u8(bus, self.phys_addr(linear));
        }
        match mmu::translate(self, bus, linear, false, false) {
            Ok(p) => Self::phys_read_u8(bus, p),
            Err(f) => { self.record_fault(f); 0 }
        }
    }

    #[inline(always)]
    pub fn linear_write_u8(&mut self, bus: &mut impl Bus, linear: u32, val: u8) {
        if !self.paging_enabled() {
            let p = self.phys_addr(linear);
            self.check_smc_page(p);
            Self::phys_write_u8(bus, p, val);
            return;
        }
        match mmu::translate(self, bus, linear, true, false) {
            Ok(p) => {
                self.check_smc_page(p);
                Self::phys_write_u8(bus, p, val);
            }
            Err(f) => self.record_fault(f),
        }
    }

    #[inline(always)]
    pub fn linear_read_u16(&mut self, bus: &mut impl Bus, linear: u32) -> u16 {
        let lo = self.linear_read_u8(bus, linear) as u16;
        let hi = self.linear_read_u8(bus, linear.wrapping_add(1)) as u16;
        lo | (hi << 8)
    }

    #[inline(always)]
    pub fn linear_write_u16(&mut self, bus: &mut impl Bus, linear: u32, val: u16) {
        self.linear_write_u8(bus, linear, val as u8);
        self.linear_write_u8(bus, linear.wrapping_add(1), (val >> 8) as u8);
    }

    #[inline(always)]
    pub fn linear_read_u32(&mut self, bus: &mut impl Bus, linear: u32) -> u32 {
        let lo = self.linear_read_u16(bus, linear) as u32;
        let hi = self.linear_read_u16(bus, linear.wrapping_add(2)) as u32;
        lo | (hi << 16)
    }

    #[inline(always)]
    pub fn linear_write_u32(&mut self, bus: &mut impl Bus, linear: u32, val: u32) {
        self.linear_write_u16(bus, linear, val as u16);
        self.linear_write_u16(bus, linear.wrapping_add(2), (val >> 16) as u16);
    }

    #[inline(always)]
    pub fn fetch_u8_inline(&mut self, bus: &mut impl Bus) -> u8 {
        let off = self.eip.wrapping_sub(self.fetch_eip_min);
        if off < self.fetch_eip_len {
            let val = unsafe { *self.fetch_host_ptr.add(off as usize) };
            self.eip = self.eip.wrapping_add(1);
            return val;
        }
        self.fetch_u8_miss(bus)
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    fn fetch_u8_miss(&mut self, bus: &mut impl Bus) -> u8 {
        if self.has_fault {
            return 0;
        }
        let lin = self.segs[CS].base.wrapping_add(self.eip);
        let is_user = self.is_user();
        let p = if !self.paging_enabled() {
            lin & self.a20_mask
        } else {
            match mmu::translate(self, bus, lin, false, is_user) {
                Ok(phys) => phys,
                Err(f) => {
                    self.record_fault(f);
                    return 0;
                }
            }
        };
        if self.a20_mask == 0xFFFF_FFFF {
            let phys_page = p & 0xFFFF_F000;
            let page_ptr = Self::resolve_ram_page(bus, phys_page);
            if !page_ptr.is_null() {
                let page_off = lin & 0xFFF;
                let back = page_off.min(self.eip);
                let eip_min = self.eip - back;
                let page_start_off = (page_off - back) as usize;
                let max_in_page = 4096u32 - (page_start_off as u32);
                let max_no_wrap = if self.segs[CS].d_b {
                    u32::MAX - eip_min
                } else {
                    0xFFFFu32.saturating_sub(eip_min)
                };
                let eip_len = max_in_page.min(max_no_wrap);
                if eip_len > 0 && self.eip.wrapping_sub(eip_min) < eip_len {
                    self.fetch_eip_min = eip_min;
                    self.fetch_eip_len = eip_len;
                    self.fetch_phys_page = phys_page;
                    self.fetch_host_ptr = unsafe { page_ptr.add(page_start_off) as *const u8 };
                    let val = unsafe { *page_ptr.add(page_off as usize) };
                    self.eip = self.eip.wrapping_add(1);
                    return val;
                }
                let val = unsafe { *page_ptr.add(page_off as usize) };
                self.eip = self.advance_ip(self.eip, 1);
                return val;
            }
        }
        let val = Self::phys_read_u8(bus, p);
        self.eip = self.advance_ip(self.eip, 1);
        val
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn fetch_u8(&mut self, bus: &mut impl Bus) -> u8 {
        self.fetch_u8_inline(bus)
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn fetch_u16(&mut self, bus: &mut impl Bus) -> u16 {
        let off = self.eip.wrapping_sub(self.fetch_eip_min);
        if off < self.fetch_eip_len && self.fetch_eip_len - off >= 2 {
            let q = unsafe { self.fetch_host_ptr.add(off as usize) };
            let val = Self::read_u16_le_ptr(q);
            self.eip = self.eip.wrapping_add(2);
            return val;
        }
        let lo = self.fetch_u8_inline(bus) as u16;
        let hi = self.fetch_u8_inline(bus) as u16;
        lo | (hi << 8)
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn fetch_u32(&mut self, bus: &mut impl Bus) -> u32 {
        let off = self.eip.wrapping_sub(self.fetch_eip_min);
        if off < self.fetch_eip_len && self.fetch_eip_len - off >= 4 {
            let q = unsafe { self.fetch_host_ptr.add(off as usize) };
            let val = Self::read_u32_le_ptr(q);
            self.eip = self.eip.wrapping_add(4);
            return val;
        }
        let lo = self.fetch_u16(bus) as u32;
        let hi = self.fetch_u16(bus) as u32;
        lo | (hi << 16)
    }

    #[inline(always)]
    pub fn advance_ip(&self, ip: u32, delta: u32) -> u32 {
        let next = ip.wrapping_add(delta);
        if self.segs[CS].d_b { next } else { next & 0xFFFF }
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn push16(&mut self, bus: &mut impl Bus, val: u16) {
        let sp = if self.segs[SS].d_b {
            let next = self.regs[ESP].wrapping_sub(2);
            self.regs[ESP] = next;
            next
        } else {
            let next = self.sp().wrapping_sub(2);
            self.set_sp(next);
            next as u32
        };
        self.mem_write_u16(bus, SS, sp, val);
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn pop16(&mut self, bus: &mut impl Bus) -> u16 {
        let sp = if self.segs[SS].d_b {
            let cur = self.regs[ESP];
            self.regs[ESP] = cur.wrapping_add(2);
            cur
        } else {
            let cur = self.sp();
            self.set_sp(cur.wrapping_add(2));
            cur as u32
        };
        self.mem_read_u16(bus, SS, sp)
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn push32(&mut self, bus: &mut impl Bus, val: u32) {
        let sp = if self.segs[SS].d_b {
            let next = self.regs[ESP].wrapping_sub(4);
            self.regs[ESP] = next;
            next
        } else {
            let next = self.sp().wrapping_sub(4);
            self.set_sp(next);
            next as u32
        };
        self.mem_write_u32_inner(bus, SS, sp, val);
    }

    #[inline(never)]
    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn pop32(&mut self, bus: &mut impl Bus) -> u32 {
        let sp = if self.segs[SS].d_b {
            let cur = self.regs[ESP];
            self.regs[ESP] = cur.wrapping_add(4);
            cur
        } else {
            let cur = self.sp();
            self.set_sp(cur.wrapping_add(4));
            cur as u32
        };
        self.mem_read_u32_inner(bus, SS, sp)
    }

    pub fn push16_checked(&mut self, bus: &mut impl Bus, val: u16) -> Result<(), CpuFault> {
        let sp = if self.segs[SS].d_b {
            self.regs[ESP].wrapping_sub(2)
        } else {
            self.sp().wrapping_sub(2) as u32
        };
        self.mem_write_u16(bus, SS, sp, val);
        if let Some(f) = self.take_fault() {
            return Err(f);
        }
        if self.segs[SS].d_b {
            self.regs[ESP] = sp;
        } else {
            self.set_sp(sp as u16);
        }
        Ok(())
    }

    pub fn pop16_checked(&mut self, bus: &mut impl Bus) -> Result<u16, CpuFault> {
        let sp = if self.segs[SS].d_b { self.regs[ESP] } else { self.sp() as u32 };
        let v = self.mem_read_u16(bus, SS, sp);
        if let Some(f) = self.take_fault() {
            return Err(f);
        }
        if self.segs[SS].d_b {
            self.regs[ESP] = sp.wrapping_add(2);
        } else {
            self.set_sp((sp as u16).wrapping_add(2));
        }
        Ok(v)
    }

    pub fn push32_checked(&mut self, bus: &mut impl Bus, val: u32) -> Result<(), CpuFault> {
        let sp = if self.segs[SS].d_b {
            self.regs[ESP].wrapping_sub(4)
        } else {
            self.sp().wrapping_sub(4) as u32
        };
        self.mem_write_u32(bus, SS, sp, val);
        if let Some(f) = self.take_fault() {
            return Err(f);
        }
        if self.segs[SS].d_b {
            self.regs[ESP] = sp;
        } else {
            self.set_sp(sp as u16);
        }
        Ok(())
    }

    pub fn pop32_checked(&mut self, bus: &mut impl Bus) -> Result<u32, CpuFault> {
        let sp = if self.segs[SS].d_b { self.regs[ESP] } else { self.sp() as u32 };
        let v = self.mem_read_u32(bus, SS, sp);
        if let Some(f) = self.take_fault() {
            return Err(f);
        }
        if self.segs[SS].d_b {
            self.regs[ESP] = sp.wrapping_add(4);
        } else {
            self.set_sp((sp as u16).wrapping_add(4));
        }
        Ok(v)
    }

    /// Dispatch a real-mode or protected-mode interrupt/exception.
    pub fn raise_exception(&mut self, bus: &mut impl Bus, vec: u8, ret_eip: u32) {
        if self.pm() {
            pm::raise_exception_pm(self, bus, vec, ret_eip, None, false);
            return;
        }
        let flags = (self.eflags & 0xFFFF) as u16;
        let cs = self.segs[CS].selector;
        let ip = (ret_eip & 0xFFFF) as u16;
        self.push16(bus, flags);
        self.push16(bus, cs);
        self.push16(bus, ip);
        self.set_flag(FLAG_IF, false);
        self.set_flag(FLAG_TF, false);
        let ivt_addr = self.idtr.base.wrapping_add((vec as u32) * 4);
        let new_ip = self.linear_read_u16(bus, ivt_addr);
        let new_cs = self.linear_read_u16(bus, ivt_addr.wrapping_add(2));
        self.load_seg_real(CS, new_cs);
        self.eip = new_ip as u32;
        self.halted = false;
    }

    pub fn raise_fault(&mut self, bus: &mut impl Bus, fault: CpuFault, start_eip: u32) {
        if let Some(cr2) = fault.cr2 {
            self.cr[2] = cr2;
        }
        if self.pm() {
            pm::raise_exception_pm(self, bus, fault.vec, start_eip, fault.error_code, false);
        } else {
            self.raise_exception(bus, fault.vec, start_eip);
        }
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn step(&mut self, bus: &mut impl Bus) -> u32 {
        self.sync_fast_ram(bus);
        let was_shadow = self.interrupt_shadow;
        self.interrupt_shadow = false;
        self.irq_dirty = false;

        if self.flag(FLAG_IF) && !was_shadow && bus.has_pending_irq() {
            if let Some(vec) = bus.poll_irq() {
                self.halted = false;
                let ret = self.eip;
                self.raise_exception(bus, vec, ret);
                self.cycles = self.cycles.wrapping_add(16);
                self.invalidate_fetch_cache();
                return 16;
            }
        }

        if self.halted {
            self.cycles = self.cycles.wrapping_add(1);
            return 1;
        }

        let cyc = ops::exec_slice(self, bus, 1);
        self.cycles = self.cycles.wrapping_add(cyc as u64);
        self.invalidate_fetch_cache();
        cyc
    }

    #[cfg_attr(target_arch = "xtensa", link_section = ".rwtext")]
    pub fn run(&mut self, bus: &mut impl Bus, max_cycles: u64) -> u64 {
        const SLICE_CYCLES: u64 = 2048;
        let start = self.cycles;
        let end = start.saturating_add(max_cycles);
        self.sync_fast_ram(bus);
        self.invalidate_fetch_cache();
        while self.cycles < end {
            bus.set_time(self.cycles);
            let dl = bus.deadline();
            if self.cycles >= dl {
                break;
            }
            if self.halted && (!self.flag(FLAG_IF) || self.interrupt_shadow) {
                let next = end.min(dl);
                #[cfg(feature = "profile")]
                if self.prof.enabled {
                    self.prof.halted_cycles += next.saturating_sub(self.cycles);
                }
                self.cycles = next;
                break;
            }
            if self.halted {
                if bus.has_pending_irq() {
                    if let Some(vec) = bus.poll_irq() {
                        self.halted = false;
                        let ret = self.eip;
                        self.raise_exception(bus, vec, ret);
                        self.cycles = self.cycles.wrapping_add(16);
                        continue;
                    }
                }
                let next = end.min(dl);
                #[cfg(feature = "profile")]
                if self.prof.enabled {
                    self.prof.halted_cycles += next.saturating_sub(self.cycles);
                }
                self.cycles = next;
                break;
            } else {
                let limit = end.min(dl).saturating_sub(self.cycles).min(SLICE_CYCLES) as u32;
                self.irq_dirty = bus.has_pending_irq();
                let done = ops::exec_slice(self, bus, limit);
                self.cycles = self.cycles.wrapping_add(done as u64);
            }
        }
        self.invalidate_fetch_cache();
        self.cycles.wrapping_sub(start)
    }
}
