//! Intel 80386 Step 5 tests: Protected Mode, 2-level Paging, TSS Ring 3<->0, #PF/#GP, 486 ops.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use i386::{
    Bus, Cpu, CS, DS, EAX, EBP, EBX, ECX, EDI, EDX, ES, ESI, ESP, FLAG_CF, FLAG_IF, FLAG_OF,
    FLAG_SF, FLAG_ZF, FS, GS, SS,
};

struct FlatBus {
    mem: Vec<u8>,
}

impl FlatBus {
    fn new(size: usize) -> Self {
        Self { mem: vec![0u8; size] }
    }

    fn write_bytes(&mut self, addr: u32, bytes: &[u8]) {
        let a = addr as usize;
        self.mem[a..a + bytes.len()].copy_from_slice(bytes);
    }

    fn read_u32_raw(&self, addr: u32) -> u32 {
        let a = addr as usize;
        u32::from_le_bytes(self.mem[a..a + 4].try_into().unwrap())
    }

    fn write_u32_raw(&mut self, addr: u32, v: u32) {
        let a = addr as usize;
        self.mem[a..a + 4].copy_from_slice(&v.to_le_bytes());
    }

    fn write_desc(&mut self, table_base: u32, idx: u16, base: u32, limit_raw: u32, access: u8, flags: u8) {
        let lo = (limit_raw & 0xFFFF) | ((base & 0xFFFF) << 16);
        let hi = ((base >> 16) & 0xFF)
            | ((access as u32) << 8)
            | (limit_raw & 0x000F_0000)
            | (((flags as u32) & 0x0F) << 20)
            | (base & 0xFF00_0000);
        let addr = table_base + (idx as u32) * 8;
        self.write_u32_raw(addr, lo);
        self.write_u32_raw(addr + 4, hi);
    }

    fn write_gate32(&mut self, idt_base: u32, vec: u8, sel: u16, off: u32, access: u8) {
        let lo = (off & 0xFFFF) | ((sel as u32) << 16);
        let hi = (off & 0xFFFF_0000) | ((access as u32) << 8);
        let addr = idt_base + (vec as u32) * 8;
        self.write_u32_raw(addr, lo);
        self.write_u32_raw(addr + 4, hi);
    }
}

impl Bus for FlatBus {
    fn read_u8(&mut self, addr: u32) -> u8 {
        self.mem.get(addr as usize).copied().unwrap_or(0xFF)
    }

    fn write_u8(&mut self, addr: u32, val: u8) {
        if let Some(slot) = self.mem.get_mut(addr as usize) {
            *slot = val;
        }
    }
}

/// Set up standard flat 32-bit GDT at `0x1000`:
/// - 0x08: Ring 0 Code (4GB flat, D=1, G=1)
/// - 0x10: Ring 0 Data (4GB flat, B=1, G=1)
/// - 0x18: Ring 3 Code (4GB flat, DPL=3)
/// - 0x20: Ring 3 Data (4GB flat, DPL=3)
/// - 0x28: TSS32 at `0x3000` (limit `0x67`)
/// - 0x30: LDT at `0x3200` (limit `0x1F`)
fn setup_flat_gdt_and_enter_pm(cpu: &mut Cpu, bus: &mut FlatBus, start_eip: u32) {
    let gdt = 0x1000u32;
    bus.write_desc(gdt, 0, 0, 0, 0, 0);
    bus.write_desc(gdt, 1, 0, 0xF_FFFF, 0x9A, 0xC); // 0x08: R0 code
    bus.write_desc(gdt, 2, 0, 0xF_FFFF, 0x92, 0xC); // 0x10: R0 data
    bus.write_desc(gdt, 3, 0, 0xF_FFFF, 0xFA, 0xC); // 0x18: R3 code
    bus.write_desc(gdt, 4, 0, 0xF_FFFF, 0xF2, 0xC); // 0x20: R3 data
    bus.write_desc(gdt, 5, 0x3000, 0x67, 0x89, 0x0); // 0x28: TSS32 (available)
    bus.write_desc(gdt, 6, 0x3200, 0x1F, 0x82, 0x0); // 0x30: LDT

    cpu.reset();
    cpu.gdtr.base = gdt;
    cpu.gdtr.limit = 7 * 8 - 1;
    cpu.idtr.base = 0x2000;
    cpu.idtr.limit = 256 * 8 - 1;
    cpu.cr[0] |= 1; // PE = 1
    cpu.cpl = 0;

    i386::pm::load_seg(cpu, bus, CS, 0x08).unwrap();
    i386::pm::load_seg(cpu, bus, DS, 0x10).unwrap();
    i386::pm::load_seg(cpu, bus, ES, 0x10).unwrap();
    i386::pm::load_seg(cpu, bus, SS, 0x10).unwrap();
    i386::pm::load_seg(cpu, bus, FS, 0x10).unwrap();
    i386::pm::load_seg(cpu, bus, GS, 0x10).unwrap();
    cpu.eip = start_eip;
    cpu.regs[ESP] = 0x0000_F000;
}

fn run_until_halt(cpu: &mut Cpu, bus: &mut impl Bus, max_steps: usize) {
    for _ in 0..max_steps {
        if cpu.halted {
            break;
        }
        cpu.step(bus);
    }
}

#[test]
fn test_real_to_32bit_protected_mode_transition() {
    let mut bus = FlatBus::new(256 * 1024);
    let gdt = 0x1000u32;
    bus.write_desc(gdt, 1, 0, 0xF_FFFF, 0x9A, 0xC);
    bus.write_desc(gdt, 2, 0, 0xF_FFFF, 0x92, 0xC);
    // GDTR pseudo-descriptor at 0x1020: limit=23, base=0x1000
    bus.write_u32_raw(0x1020, 23);
    bus.mem[0x1022..0x1026].copy_from_slice(&gdt.to_le_bytes());

    // Code at 0x4000 (real mode CS=0x0000, IP=0x4000)
    let code: &[u8] = &[
        0x0F, 0x01, 0x16, 0x20, 0x10,       // lgdt [0x1020]
        0x0F, 0x20, 0xC0,                   // mov eax, cr0
        0x0C, 0x01,                         // or al, 1
        0x0F, 0x22, 0xC0,                   // mov cr0, eax
        0x66, 0xEA, 0x20, 0x40, 0x00, 0x00, // jmp far 0x08:0x00004020
        0x08, 0x00,
    ];
    bus.write_bytes(0x4000, code);

    // 32-bit PM code at 0x4020
    let pm_code: &[u8] = &[
        0x66, 0xB8, 0x10, 0x00,             // mov ax, 0x10
        0x8E, 0xD8,                         // mov ds, ax
        0x8E, 0xD0,                         // mov ss, ax
        0xBC, 0x00, 0x80, 0x00, 0x00,       // mov esp, 0x8000
        0xB8, 0x78, 0x56, 0x34, 0x12,       // mov eax, 0x12345678
        0xA3, 0x00, 0x50, 0x00, 0x00,       // mov [0x5000], eax
        0xB9, 0x0A, 0x00, 0x00, 0x00,       // mov ecx, 10
        0x31, 0xDB,                         // xor ebx, ebx
        // loop at +30:
        0x01, 0xCB,                         // add ebx, ecx
        0xE2, 0xFC,                         // loop -4
        0xF4,                               // hlt
    ];
    bus.write_bytes(0x4020, pm_code);

    let mut cpu = Cpu::new();
    cpu.reset();
    cpu.load_seg_real(CS, 0x0000);
    cpu.load_seg_real(DS, 0x0000);
    cpu.load_seg_real(SS, 0x0000);
    cpu.eip = 0x4000;

    run_until_halt(&mut cpu, &mut bus, 100);
    assert!(cpu.halted);
    assert!(cpu.pm());
    assert!(cpu.segs[CS].d_b);
    assert_eq!(cpu.segs[CS].selector, 0x08);
    assert_eq!(bus.read_u32_raw(0x5000), 0x1234_5678);
    assert_eq!(cpu.regs[EBX], 55); // 10+9+...+1
}

#[test]
fn test_paging_2level_ad_bits_tlb_flush_and_invlpg() {
    let mut bus = FlatBus::new(512 * 1024);
    let mut cpu = Cpu::new();
    setup_flat_gdt_and_enter_pm(&mut cpu, &mut bus, 0x4000);

    // Page directory at 0x10000, identity PT at 0x11000 (0..4MB), high PT at 0x12000 (0xC000_0000..).
    let pd = 0x10000u32;
    let pt_low = 0x11000u32;
    let pt_high = 0x12000u32;
    bus.write_u32_raw(pd, pt_low | 0x07);               // PDE 0: 0x0000_0000..
    bus.write_u32_raw(pd + 0x300 * 4, pt_high | 0x07);  // PDE 768: 0xC000_0000..

    for i in 0..128u32 {
        bus.write_u32_raw(pt_low + i * 4, (i * 0x1000) | 0x07);
    }
    // Map 0xC000_0000 -> physical 0x0002_0000 (P=1, RW=1, US=1, A=0, D=0)
    bus.write_u32_raw(pt_high, 0x0002_0000 | 0x07);

    // Code at 0x4000: enable paging, write to 0xC000_0000, remap to 0x0002_1000,
    // verify stale TLB via INVLPG, read new backing page.
    let code: &[u8] = &[
        0xB8, 0x00, 0x00, 0x01, 0x00,       // mov eax, 0x10000
        0x0F, 0x22, 0xD8,                   // mov cr3, eax
        0x0F, 0x20, 0xC0,                   // mov eax, cr0
        0x0D, 0x00, 0x00, 0x00, 0x80,       // or eax, 0x80000000
        0x0F, 0x22, 0xC0,                   // mov cr0, eax
        0xC7, 0x05, 0x00, 0x00, 0x00, 0xC0, 0xEF, 0xBE, 0xAD, 0xDE, // mov dword [0xC0000000], 0xDEADBEEF
        // Remap PTE 0 of pt_high to 0x0002_1000
        0xC7, 0x05, 0x00, 0x20, 0x01, 0x00, 0x07, 0x10, 0x02, 0x00, // mov dword [0x12000], 0x21007
        // Flush via invlpg [0xC0000000]
        0x0F, 0x01, 0x3D, 0x00, 0x00, 0x00, 0xC0,
        // Read new physical page 0x21000 into EAX
        0xA1, 0x00, 0x00, 0x00, 0xC0,       // mov eax, [0xC0000000]
        0xF4,                               // hlt
    ];
    bus.write_u32_raw(0x21000, 0xCAFE_BABE);
    bus.write_bytes(0x4000, code);

    run_until_halt(&mut cpu, &mut bus, 100);
    assert!(cpu.halted);
    assert!(cpu.paging_enabled());
    assert_eq!(bus.read_u32_raw(0x20000), 0xDEAD_BEEF);
    assert_eq!(cpu.regs[EAX], 0xCAFE_BABE);

    // Check PDE/PTE Accessed & Dirty bits updated on the second read!
    let pde = bus.read_u32_raw(pd + 0x300 * 4);
    assert_ne!(pde & 0x20, 0, "PDE Accessed bit must be set");
    let pte = bus.read_u32_raw(pt_high);
    assert_ne!(pte & 0x20, 0, "PTE Accessed bit must be set");
}

#[test]
fn test_page_fault_demand_paging_and_retry() {
    let mut bus = FlatBus::new(512 * 1024);
    let mut cpu = Cpu::new();
    setup_flat_gdt_and_enter_pm(&mut cpu, &mut bus, 0x4000);

    let pd = 0x10000u32;
    let pt_low = 0x11000u32;
    let pt_high = 0x12000u32;
    bus.write_u32_raw(pd, pt_low | 0x07);
    bus.write_u32_raw(pd + 0x300 * 4, pt_high | 0x07);
    for i in 0..128u32 {
        bus.write_u32_raw(pt_low + i * 4, (i * 0x1000) | 0x07);
    }
    // Leave pt_high[0] NOT PRESENT (0) -> triggers #PF!
    bus.write_u32_raw(pt_high, 0);

    // Install #PF (vector 14) 32-bit interrupt gate -> 0x08:0x6000
    bus.write_gate32(0x2000, 14, 0x08, 0x6000, 0x8E);

    // Main code at 0x4000: enable paging, write 0x55AA1234 to unmapped 0xC000_0000, read back into EDX.
    let code: &[u8] = &[
        0xB8, 0x00, 0x00, 0x01, 0x00,       // mov eax, 0x10000
        0x0F, 0x22, 0xD8,                   // mov cr3, eax
        0x0F, 0x20, 0xC0,                   // mov eax, cr0
        0x0D, 0x00, 0x00, 0x00, 0x80,       // or eax, 0x80000000
        0x0F, 0x22, 0xC0,                   // mov cr0, eax
        0xC7, 0x05, 0x00, 0x00, 0x00, 0xC0, 0x34, 0x12, 0xAA, 0x55, // mov [0xC0000000], 0x55AA1234
        0x8B, 0x15, 0x00, 0x00, 0x00, 0xC0, // mov edx, [0xC0000000]
        0xF4,                               // hlt
    ];
    bus.write_bytes(0x4000, code);

    // #PF handler at 0x6000: save CR2 in EBX, pop error code in ECX, map 0xC000_0000 -> 0x25000, IRETD.
    let pf_handler: &[u8] = &[
        0x0F, 0x20, 0xD3,                   // mov ebx, cr2
        0x59,                               // pop ecx (error code)
        0xC7, 0x05, 0x00, 0x20, 0x01, 0x00, 0x07, 0x50, 0x02, 0x00, // mov [0x12000], 0x25007
        0x0F, 0x01, 0x3D, 0x00, 0x00, 0x00, 0xC0, // invlpg [0xC0000000]
        0xCF,                               // iretd
    ];
    bus.write_bytes(0x6000, pf_handler);

    run_until_halt(&mut cpu, &mut bus, 100);
    assert!(cpu.halted);
    assert_eq!(cpu.regs[EBX], 0xC000_0000, "CR2 must equal faulting address");
    assert_eq!(cpu.regs[ECX], 0x02, "#PF error code must be W=1, P=0, U=0");
    assert_eq!(bus.read_u32_raw(0x25000), 0x55AA_1234);
    assert_eq!(cpu.regs[EDX], 0x55AA_1234);
}

#[test]
fn test_ring3_tss_switch_and_int80_syscall() {
    let mut bus = FlatBus::new(256 * 1024);
    let mut cpu = Cpu::new();
    setup_flat_gdt_and_enter_pm(&mut cpu, &mut bus, 0x4000);

    // TSS at 0x3000: ESP0 = 0x9000, SS0 = 0x10
    bus.write_u32_raw(0x3004, 0x9000);
    bus.write_u32_raw(0x3008, 0x0010);

    // Install INT 0x80 trap gate (DPL=3 => 0xEE) -> 0x08:0x6000
    bus.write_gate32(0x2000, 0x80, 0x08, 0x6000, 0xEE);

    // Ring 0 entry at 0x4000: LTR 0x28, build iretd frame to Ring 3 (0x1B:0x5000, SS=0x23, ESP=0xB000).
    let r0_code: &[u8] = &[
        0x66, 0xB8, 0x28, 0x00,             // mov ax, 0x28
        0x0F, 0x00, 0xD8,                   // ltr ax
        0x6A, 0x23,                         // push 0x23 (R3 SS)
        0x68, 0x00, 0xB0, 0x00, 0x00,       // push 0xB000 (R3 ESP)
        0x68, 0x02, 0x32, 0x00, 0x00,       // push 0x3202 (IOPL=3, IF=1)
        0x6A, 0x1B,                         // push 0x1B (R3 CS)
        0x68, 0x00, 0x50, 0x00, 0x00,       // push 0x5000 (R3 EIP)
        0xCF,                               // iretd
    ];
    bus.write_bytes(0x4000, r0_code);

    // Ring 3 code at 0x5000: load R3 DS=0x23, invoke INT 0x80 with EAX=41, store result in [0x7000], halt via syscall 0.
    let r3_code: &[u8] = &[
        0x66, 0xB8, 0x23, 0x00,             // mov ax, 0x23
        0x8E, 0xD8,                         // mov ds, ax
        0xB8, 0x29, 0x00, 0x00, 0x00,       // mov eax, 41
        0xCD, 0x80,                         // int 0x80 -> returns EAX=42, ESI=CPL(0), EDI=ESP
        0xA3, 0x00, 0x70, 0x00, 0x00,       // mov [0x7000], eax
        0x31, 0xC0,                         // xor eax, eax (exit syscall)
        0xCD, 0x80,                         // int 0x80
    ];
    bus.write_bytes(0x5000, r3_code);

    // Ring 0 syscall handler at 0x6000
    let sys_code: &[u8] = &[
        0x89, 0xE7,                         // mov edi, esp (should be below 0x9000!)
        0x85, 0xC0,                         // test eax, eax
        0x74, 0x04,                         // jz .halt
        0x40,                               // inc eax (41 -> 42)
        0x0F, 0x00, 0xC8,                   // str ax? wait -> preserve eax, use ebx:
    ];
    // Write a super clean handler:
    let _ = sys_code;
    let sys_clean: &[u8] = &[
        0x89, 0xE7,                         // mov edi, esp
        0x85, 0xC0,                         // test eax, eax
        0x74, 0x02,                         // jz .halt
        0x40,                               // inc eax
        0xCF,                               // iretd
        // .halt:
        0xF4,                               // hlt
    ];
    bus.write_bytes(0x6000, sys_clean);

    run_until_halt(&mut cpu, &mut bus, 100);
    assert!(cpu.halted);
    // TSS busy bit (bit 1 of access byte 0x89 -> 0x8B) must be set.
    assert_eq!(bus.mem[0x1000 + 5 * 8 + 5], 0x8B);
    assert_eq!(bus.read_u32_raw(0x7000), 42);
    // Kernel stack switch happened: 5 dwords pushed onto ESP0 = 0x9000 -> 0x9000 - 20 = 0x8FEC.
    assert_eq!(cpu.regs[EDI], 0x9000 - 20);
    assert_eq!(cpu.cpl, 0);
}

#[test]
fn test_supervisor_protection_cr0_wp_and_ring3_gp() {
    let mut bus = FlatBus::new(256 * 1024);
    let mut cpu = Cpu::new();
    setup_flat_gdt_and_enter_pm(&mut cpu, &mut bus, 0x4000);

    // Install #PF (14) and #GP (13) handlers that record vec/err and halt.
    bus.write_gate32(0x2000, 13, 0x08, 0x6100, 0x8E);
    bus.write_gate32(0x2000, 14, 0x08, 0x6200, 0x8E);
    bus.write_bytes(0x6100, &[0x59, 0xB8, 0x0D, 0x00, 0x00, 0x00, 0xF4]); // pop ecx; mov eax, 13; hlt
    bus.write_bytes(0x6200, &[0x59, 0xB8, 0x0E, 0x00, 0x00, 0x00, 0xF4]); // pop ecx; mov eax, 14; hlt

    // Set up paging with a read-only page at 0xC000_0000 and CR0.WP = 1 (bit 16).
    let pd = 0x10000u32;
    let pt_low = 0x11000u32;
    let pt_high = 0x12000u32;
    bus.write_u32_raw(pd, pt_low | 0x07);
    bus.write_u32_raw(pd + 0x300 * 4, pt_high | 0x07);
    for i in 0..64u32 {
        bus.write_u32_raw(pt_low + i * 4, (i * 0x1000) | 0x07);
    }
    bus.write_u32_raw(pt_high, 0x0002_0000 | 0x01); // Present, Read-Only, Supervisor

    let code: &[u8] = &[
        0xB8, 0x00, 0x00, 0x01, 0x00,       // mov eax, 0x10000
        0x0F, 0x22, 0xD8,                   // mov cr3, eax
        0x0F, 0x20, 0xC0,                   // mov eax, cr0
        0x0D, 0x00, 0x00, 0x01, 0x80,       // or eax, 0x80010000 (PG | WP)
        0x0F, 0x22, 0xC0,                   // mov cr0, eax
        0xC7, 0x05, 0x00, 0x00, 0x00, 0xC0, 0x11, 0x22, 0x33, 0x44, // write RO page -> #PF!
    ];
    bus.write_bytes(0x4000, code);
    run_until_halt(&mut cpu, &mut bus, 50);
    assert_eq!(cpu.regs[EAX], 14);
    assert_eq!(cpu.regs[ECX], 0x03, "RO supervisor write must set P=1, W=1, U=0");

    // Verify Ring 3 attempting MOV CR0, EAX triggers #GP(0).
    let mut bus2 = FlatBus::new(256 * 1024);
    let mut cpu2 = Cpu::new();
    setup_flat_gdt_and_enter_pm(&mut cpu2, &mut bus2, 0x5000);
    bus2.write_u32_raw(0x3004, 0x9000);
    bus2.write_u32_raw(0x3008, 0x0010);
    bus2.write_gate32(0x2000, 13, 0x08, 0x6100, 0x8E);
    bus2.write_bytes(0x6100, &[0x59, 0xB8, 0x0D, 0x00, 0x00, 0x00, 0xF4]);
    i386::pm::load_tr(&mut cpu2, &mut bus2, 0x28).unwrap();
    cpu2.cpl = 3;
    i386::pm::load_seg(&mut cpu2, &mut bus2, CS, 0x1B).unwrap();
    i386::pm::load_seg(&mut cpu2, &mut bus2, SS, 0x23).unwrap();
    cpu2.regs[ESP] = 0xA000;
    cpu2.set_flag(FLAG_IF, false);
    bus2.write_bytes(0x5000, &[0x0F, 0x22, 0xC0]); // mov cr0, eax -> #GP(0)
    run_until_halt(&mut cpu2, &mut bus2, 10);
    assert_eq!(cpu2.regs[EAX], 13);
    assert_eq!(cpu2.regs[ECX], 0);
}

#[test]
fn test_descriptor_queries_and_486_instructions() {
    let mut bus = FlatBus::new(256 * 1024);
    let mut cpu = Cpu::new();
    setup_flat_gdt_and_enter_pm(&mut cpu, &mut bus, 0x4000);

    // Code:
    // - LAR eax, 0x10 (R0 data access byte shifted)
    // - LSL ebx, 0x28 (TSS limit = 0x67)
    // - VERR / VERW on 0x10 (writable data)
    // - BSWAP ecx on 0x12345678 -> 0x78563412
    // - XADD edx, esi (10, 25) -> edx=35, esi=10
    // - CMPXCHG [0x5000], ebp
    let code: &[u8] = &[
        0x0F, 0x02, 0x05, 0x00, 0x51, 0x00, 0x00, // lar eax, word [0x5100] (0x0010)
        0x0F, 0x03, 0x1D, 0x02, 0x51, 0x00, 0x00, // lsl ebx, word [0x5102] (0x0028)
        0x0F, 0x00, 0x25, 0x00, 0x51, 0x00, 0x00, // verr word [0x5100]
        0x0F, 0x00, 0x2D, 0x00, 0x51, 0x00, 0x00, // verw word [0x5100]
        0x0F, 0xC9,                               // bswap ecx
        0x0F, 0xC1, 0xF2,                         // xadd edx, esi
        0xB8, 0xAA, 0x00, 0x00, 0x00,             // mov eax, 0xAA
        0x0F, 0xB1, 0x2D, 0x00, 0x50, 0x00, 0x00, // cmpxchg [0x5000], ebp
        0xF4,                                     // hlt
    ];
    bus.write_u32_raw(0x5100, 0x0028_0010);
    bus.write_u32_raw(0x5000, 0xAA);
    bus.write_bytes(0x4000, code);
    cpu.regs[ECX] = 0x1234_5678;
    cpu.regs[EDX] = 10;
    cpu.regs[ESI] = 25;
    cpu.regs[EBP] = 0xBB;

    run_until_halt(&mut cpu, &mut bus, 50);
    assert!(cpu.halted);
    assert_eq!(cpu.regs[EBX], 0x67, "LSL on TSS descriptor must return 0x67");
    assert_eq!(cpu.regs[ECX], 0x7856_3412, "BSWAP must byte-reverse ECX");
    assert_eq!(cpu.regs[EDX], 35);
    assert_eq!(cpu.regs[ESI], 10);
    assert_eq!(bus.read_u32_raw(0x5000), 0xBB, "CMPXCHG match must store src");
}

#[test]
fn test_pop_mem_esp_post_increment_and_wait_nm() {
    // Regression test for Linux 7.2 spin_lock_irqsave:
    //   pushfd; pop dword ptr [esp]; cli; ...; bt dword ptr [esp], 9; jnc +1; sti; hlt
    let mut bus = FlatBus::new(256 * 1024);
    let mut cpu = Cpu::new();
    setup_flat_gdt_and_enter_pm(&mut cpu, &mut bus, 0x4000);
    cpu.set_flag(FLAG_IF, true);

    let code: &[u8] = &[
        0x68, 0xEF, 0xBE, 0xAD, 0xDE,       // push 0xDEADBEEF (sentinel slot)
        0x9C,                               // pushfd (IF=1 -> bit 9 set)
        0x8F, 0x04, 0x24,                   // pop dword ptr [esp] (must overwrite sentinel at post-pop ESP!)
        0xFA,                               // cli
        0x0F, 0xBA, 0x24, 0x24, 0x09,       // bt dword ptr [esp], 9
        0x73, 0x01,                         // jnc +1
        0xFB,                               // sti
        0x58,                               // pop eax (saved EFLAGS)
        0xF4,                               // hlt
    ];
    bus.write_bytes(0x4000, code);
    run_until_halt(&mut cpu, &mut bus, 40);
    assert!(cpu.halted);
    assert!(cpu.flag(FLAG_IF), "POP [ESP] must restore saved EFLAGS with IF=1");
    assert_ne!(cpu.regs[EAX] & FLAG_IF, 0);

    // WAIT (0x9B) with CR0.MP=1 (bit 1) and CR0.TS=1 (bit 3) must raise #NM (vector 7).
    let mut bus2 = FlatBus::new(256 * 1024);
    let mut cpu2 = Cpu::new();
    setup_flat_gdt_and_enter_pm(&mut cpu2, &mut bus2, 0x4000);
    bus2.write_gate32(0x2000, 7, 0x08, 0x6000, 0x8E);
    bus2.write_bytes(0x6000, &[0xB8, 0x07, 0x00, 0x00, 0x00, 0xF4]); // mov eax, 7; hlt
    cpu2.cr[0] |= 0x0A; // MP | TS
    bus2.write_bytes(0x4000, &[0x9B]); // wait
    run_until_halt(&mut cpu2, &mut bus2, 10);
    assert!(cpu2.halted);
    assert_eq!(cpu2.regs[EAX], 7);
}

struct FastRamBus {
    mem: Vec<u8>,
}

impl FastRamBus {
    fn new(size: usize) -> Self {
        Self { mem: vec![0u8; size] }
    }

    fn write_bytes(&mut self, addr: u32, bytes: &[u8]) {
        let a = addr as usize;
        self.mem[a..a + bytes.len()].copy_from_slice(bytes);
    }

    fn read_u32_raw(&self, addr: u32) -> u32 {
        let a = addr as usize;
        u32::from_le_bytes(self.mem[a..a + 4].try_into().unwrap())
    }

    fn write_u32_raw(&mut self, addr: u32, v: u32) {
        let a = addr as usize;
        self.mem[a..a + 4].copy_from_slice(&v.to_le_bytes());
    }

    fn write_desc(&mut self, table_base: u32, idx: u16, base: u32, limit_raw: u32, access: u8, flags: u8) {
        let lo = (limit_raw & 0xFFFF) | ((base & 0xFFFF) << 16);
        let hi = ((base >> 16) & 0xFF)
            | ((access as u32) << 8)
            | (limit_raw & 0x000F_0000)
            | (((flags as u32) & 0x0F) << 20)
            | (base & 0xFF00_0000);
        let addr = table_base + (idx as u32) * 8;
        self.write_u32_raw(addr, lo);
        self.write_u32_raw(addr + 4, hi);
    }

    fn write_gate32(&mut self, idt_base: u32, vec: u8, sel: u16, off: u32, access: u8) {
        let lo = (off & 0xFFFF) | ((sel as u32) << 16);
        let hi = (off & 0xFFFF_0000) | ((access as u32) << 8);
        let addr = idt_base + (vec as u32) * 8;
        self.write_u32_raw(addr, lo);
        self.write_u32_raw(addr + 4, hi);
    }
}

impl Bus for FastRamBus {
    fn read_u8(&mut self, addr: u32) -> u8 {
        self.mem.get(addr as usize).copied().unwrap_or(0xFF)
    }

    fn write_u8(&mut self, addr: u32, val: u8) {
        if let Some(slot) = self.mem.get_mut(addr as usize) {
            *slot = val;
        }
    }

    fn fast_ram_ok(&self) -> bool {
        true
    }

    fn fast_ram(&self) -> (*mut u8, usize, *mut u8, usize) {
        (
            self.mem.as_ptr() as *mut u8,
            self.mem.len().min(0xA_0000),
            core::ptr::null_mut(),
            0,
        )
    }
}

#[test]
fn test_opcode_83_reg32_and_mem_disp_all_alu_ops() {
    let mut bus = FlatBus::new(256 * 1024);
    let mut cpu = Cpu::new();
    setup_flat_gdt_and_enter_pm(&mut cpu, &mut bus, 0x4000);

    // 32-bit reg-reg fast path (all 8 ALU ops) + mem+disp8/disp32 slow path + 16-bit reg/mem.
    let code: &[u8] = &[
        // 32-bit reg-reg fast path on EAX:
        0x83, 0xC0, 0x0A,                               // add eax, +10     -> 10
        0x83, 0xC8, 0x05,                               // or  eax, +5      -> 15
        0xF9,                                           // stc
        0x83, 0xD0, 0x01,                               // adc eax, +1      -> 17
        0xF9,                                           // stc
        0x83, 0xD8, 0x02,                               // sbb eax, +2      -> 14
        0x83, 0xE0, 0xFE,                               // and eax, -2      -> 14
        0x83, 0xE8, 0x04,                               // sub eax, +4      -> 10
        0x83, 0xF0, 0xFF,                               // xor eax, -1      -> !10 = 0xFFFFFFF5
        0x83, 0xF8, 0xF5,                               // cmp eax, -11     -> ZF=1, EAX unchanged
        0x75, 0x50,                                     // jne fail (skip HLT)
        // 32-bit mem+disp8 slow path: [ebx + 0x10] = [0x5010]
        0x83, 0x43, 0x10, 0x05,                         // add dword [ebx+0x10], +5
        0x83, 0x6B, 0x10, 0xFE,                         // sub dword [ebx+0x10], -2 (+2)
        // 32-bit mem+disp32 slow path: [ebx + 0x200] = [0x5200]
        0x83, 0x83, 0x00, 0x02, 0x00, 0x00, 0xF0,       // add dword [ebx+0x200], -16
        // 16-bit (0x66) reg and mem+disp8 paths:
        0x66, 0x83, 0xC1, 0xF6,                         // add cx, -10
        0x66, 0x83, 0x43, 0x20, 0x07,                   // add word [ebx+0x20], +7
        0xF4,                                           // hlt
    ];
    cpu.regs[EAX] = 0;
    cpu.regs[EBX] = 0x5000;
    cpu.regs[ECX] = 0x1234_0010;
    bus.write_u32_raw(0x5010, 100);
    bus.write_u32_raw(0x5200, 40);
    bus.write_u32_raw(0x5020, 0xBEEF_0005);
    bus.write_bytes(0x4000, code);

    run_until_halt(&mut cpu, &mut bus, 64);
    assert!(cpu.halted, "expected HLT after opcode 0x83 sequence");
    assert_eq!(cpu.regs[EAX], 0xFFFF_FFF5);
    assert_eq!(bus.read_u32_raw(0x5010), 107);
    assert_eq!(bus.read_u32_raw(0x5200), 24);
    assert_eq!(cpu.regs[ECX], 0x1234_0006, "16-bit op must preserve upper 16 bits");
    assert_eq!(bus.read_u32_raw(0x5020), 0xBEEF_000C);
}

#[test]
fn test_tlb_read_write_tag_dirty_and_wp_transitions() {
    use i386::mmu::{TLB_FAST_RAM, TLB_FAST_SUP_R, TLB_FAST_SUP_W, TLB_SUP_WRITE, TLB_VALID};

    let mut bus = FastRamBus::new(256 * 1024);
    let mut cpu = Cpu::new();
    let gdt = 0x1000u32;
    bus.write_desc(gdt, 0, 0, 0, 0, 0);
    bus.write_desc(gdt, 1, 0, 0xF_FFFF, 0x9A, 0xC);
    bus.write_desc(gdt, 2, 0, 0xF_FFFF, 0x92, 0xC);
    cpu.reset();
    cpu.gdtr.base = gdt;
    cpu.gdtr.limit = 3 * 8 - 1;
    cpu.idtr.base = 0x2000;
    cpu.idtr.limit = 256 * 8 - 1;
    cpu.cr[0] |= 1;
    cpu.cpl = 0;
    i386::pm::load_seg(&mut cpu, &mut bus, CS, 0x08).unwrap();
    i386::pm::load_seg(&mut cpu, &mut bus, DS, 0x10).unwrap();
    i386::pm::load_seg(&mut cpu, &mut bus, ES, 0x10).unwrap();
    i386::pm::load_seg(&mut cpu, &mut bus, SS, 0x10).unwrap();
    cpu.regs[ESP] = 0x0000_F000;
    cpu.eip = 0x4000;

    let pd = 0x10000u32;
    let pt_low = 0x11000u32;
    let pt_high = 0x12000u32;
    bus.write_u32_raw(pd, pt_low | 0x07);
    bus.write_u32_raw(pd + 0x300 * 4, pt_high | 0x07);
    for i in 0..64u32 {
        bus.write_u32_raw(pt_low + i * 4, (i * 0x1000) | 0x07);
    }
    // Writable supervisor page at 0xC000_0000 -> 0x20000 (clean: D=0, A=0)
    bus.write_u32_raw(pt_high, 0x0002_0000 | 0x03);
    // Read-only supervisor page at 0xC000_1000 -> 0x21000 (P=1, RW=0, D=0)
    bus.write_u32_raw(pt_high + 4, 0x0002_1000 | 0x01);
    bus.write_u32_raw(0x20000, 0x1122_3344);
    bus.write_u32_raw(0x21000, 0xAABB_CCDD);

    // #PF handler records CR2 in EBX, error code in ECX, and halts.
    bus.write_gate32(0x2000, 14, 0x08, 0x6000, 0x8E);
    bus.write_bytes(0x6000, &[0x0F, 0x20, 0xD3, 0x59, 0xF4]); // mov ebx, cr2; pop ecx; hlt

    // Enable paging + WP=1
    let init: &[u8] = &[
        0xB8, 0x00, 0x00, 0x01, 0x00,       // mov eax, 0x10000
        0x0F, 0x22, 0xD8,                   // mov cr3, eax
        0x0F, 0x20, 0xC0,                   // mov eax, cr0
        0x0D, 0x00, 0x00, 0x01, 0x80,       // or eax, 0x80010000 (PG | WP)
        0x0F, 0x22, 0xC0,                   // mov cr0, eax
        // 1) Read clean writable page 0xC000_0000 -> read_tag populated, write_tag must be 0
        0xA1, 0x00, 0x00, 0x00, 0xC0,       // mov eax, [0xC0000000]
        0xF4,                               // hlt
    ];
    bus.write_bytes(0x4000, init);
    run_until_halt(&mut cpu, &mut bus, 30);
    assert!(cpu.halted);
    assert_eq!(cpu.regs[EAX], 0x1122_3344);
    let e0 = cpu.tlb[0];
    assert_eq!(e0.read_tag & (0xFFFF_F000 | TLB_VALID | TLB_FAST_RAM | TLB_FAST_SUP_R), 0xC000_0000 | TLB_VALID | TLB_FAST_RAM | TLB_FAST_SUP_R);
    assert_eq!(e0.read_tag & TLB_SUP_WRITE, 0, "clean page must not allow fast write hit");
    assert_eq!(e0.write_tag, 0, "clean page must keep write_tag = 0");

    // 2) Write to 0xC000_0000 -> promotes dirty bit and populates write_tag, then write again via TLB hit
    cpu.halted = false;
    bus.write_bytes(cpu.eip, &[
        0xC7, 0x05, 0x00, 0x00, 0x00, 0xC0, 0x55, 0x66, 0x77, 0x88,
        0xC7, 0x05, 0x04, 0x00, 0x00, 0xC0, 0x99, 0xAA, 0xBB, 0xCC,
        0xF4,
    ]);
    run_until_halt(&mut cpu, &mut bus, 20);
    assert!(cpu.halted);
    assert_eq!(bus.read_u32_raw(0x20000), 0x8877_6655);
    assert_eq!(bus.read_u32_raw(0x20004), 0xCCBB_AA99);
    assert_ne!(bus.read_u32_raw(pt_high) & 0x40, 0, "PTE dirty bit must be set");
    let e0_dirty = cpu.tlb[0];
    assert_ne!(e0_dirty.read_tag & TLB_SUP_WRITE, 0);
    assert_eq!(e0_dirty.write_tag & (0xFFFF_F000 | TLB_FAST_SUP_W), 0xC000_0000 | TLB_FAST_SUP_W);

    // 3) Read-only page with WP=1: read succeeds with write_tag=0, then write faults #PF
    cpu.halted = false;
    bus.write_bytes(cpu.eip, &[
        0x8B, 0x15, 0x00, 0x10, 0x00, 0xC0,                         // mov edx, [0xC0001000]
        0xC7, 0x05, 0x00, 0x10, 0x00, 0xC0, 0x01, 0x00, 0x00, 0x00, // mov [0xC0001000], 1 -> #PF
    ]);
    run_until_halt(&mut cpu, &mut bus, 20);
    assert!(cpu.halted);
    assert_eq!(cpu.regs[EDX], 0xAABB_CCDD);
    assert_eq!(cpu.tlb[1].write_tag, 0);
    assert_eq!(cpu.regs[EBX], 0xC000_1000);
    assert_eq!(cpu.regs[ECX], 0x03);
    assert_eq!(bus.read_u32_raw(0x21000), 0xAABB_CCDD);

    // 4) INVLPG clears both read_tag and write_tag for slot 0 only
    cpu.invlpg(0xC000_0000);
    assert_eq!(cpu.tlb[0].read_tag, 0);
    assert_eq!(cpu.tlb[0].write_tag, 0);
    assert_ne!(cpu.tlb[1].read_tag, 0);
}

#[test]
fn test_modrm_fast_ea_and_movzx_movsx_lea() {
    let mut bus = FlatBus::new(256 * 1024);
    let mut cpu = Cpu::new();
    setup_flat_gdt_and_enter_pm(&mut cpu, &mut bus, 0x4000);

    // Seed memory values at known addresses.
    bus.write_u32_raw(0x10000, 0x1122_3344);
    bus.write_u32_raw(0x10004, 0x8002_FF81); // u16=0xFF81 (-127), u8=0x81
    bus.write_u32_raw(0x1000C, 0x5566_7788);
    bus.write_u32_raw(0x10100, 0xDEAD_BEEF);
    bus.write_u32_raw(0x20004, 0xCAFE_BABE); // for [ebp+4] and [esp+4]

    let code: &[u8] = &[
        0xBB, 0x00, 0x00, 0x01, 0x00,             // mov ebx, 0x10000
        0x8B, 0x03,                               // mov eax, [ebx]            (m=0, rm=3)
        0x89, 0x43, 0x08,                         // mov [ebx+8], eax          (m=1, rm=3)
        0x0F, 0xB7, 0x4B, 0x04,                   // movzx ecx, word [ebx+4]   -> 0x0000FF81
        0x0F, 0xBF, 0x53, 0x04,                   // movsx edx, word [ebx+4]   -> 0xFFFFFF81
        0x0F, 0xB6, 0x73, 0x04,                   // movzx esi, byte [ebx+4]   -> 0x00000081
        0x8D, 0x7B, 0x0C,                         // lea edi, [ebx+12]         -> 0x1000C
        // [ebp+4] and [esp+4] (sib=0x24)
        0xBD, 0x00, 0x00, 0x02, 0x00,             // mov ebp, 0x20000
        0x8B, 0x45, 0x04,                         // mov eax, [ebp+4]          -> 0xCAFEBABE
        0x89, 0x45, 0x08,                         // mov [ebp+8], eax
        0xBC, 0x00, 0x00, 0x02, 0x00,             // mov esp, 0x20000
        0x89, 0x4C, 0x24, 0x0C,                   // mov [esp+12], ecx         (sib=0x24, disp8=12)
        // [esp+eax*4+disp8] (sib != 0x24) -> set eax=2, esp=0x20000, disp8=8 -> 0x20010
        0xB8, 0x02, 0x00, 0x00, 0x00,             // mov eax, 2
        0x89, 0x54, 0x84, 0x08,                   // mov [esp+eax*4+8], edx    -> 0x20010
        // disp32 (m=0, rm=5)
        0x8B, 0x05, 0x00, 0x01, 0x01, 0x00,       // mov eax, [0x10100]        -> 0xDEADBEEF
        // Segment override (fs:0x10000 -> keep fs base=0 so read 0x10000)
        0x64, 0x8B, 0x1B,                         // mov ebx, fs:[ebx]         -> 0x11223344
        0xF4,                                     // hlt
    ];
    bus.write_bytes(0x4000, code);
    run_until_halt(&mut cpu, &mut bus, 60);
    assert!(cpu.halted);
    assert_eq!(bus.read_u32_raw(0x10008), 0x1122_3344);
    assert_eq!(cpu.regs[ECX], 0x0000_FF81);
    assert_eq!(cpu.regs[EDX], 0xFFFF_FF81);
    assert_eq!(cpu.regs[ESI], 0x0000_0081);
    assert_eq!(cpu.regs[EDI], 0x0001_000C);
    assert_eq!(bus.read_u32_raw(0x20008), 0xCAFE_BABE);
    assert_eq!(bus.read_u32_raw(0x2000C), 0x0000_FF81);
    assert_eq!(bus.read_u32_raw(0x20010), 0xFFFF_FF81);
    assert_eq!(cpu.regs[EAX], 0xDEAD_BEEF);
    assert_eq!(cpu.regs[EBX], 0x1122_3344);
}

#[test]
fn test_c1_shift32_and_alu_reg_fast_paths() {
    let mut bus = FlatBus::new(256 * 1024);
    let mut cpu = Cpu::new();
    setup_flat_gdt_and_enter_pm(&mut cpu, &mut bus, 0x4000);

    // Check SHL count=0 preserves flags, count=1 sets CF/OF properly, SHR/SAR count=1 & count=31.
    let code: &[u8] = &[
        0xB8, 0x00, 0x00, 0x00, 0x40,             // mov eax, 0x40000000
        0xC1, 0xE0, 0x01,                         // shl eax, 1 -> 0x80000000, CF=0, OF=1, SF=1, ZF=0
        0xF4,                                     // hlt
    ];
    bus.write_bytes(0x4000, code);
    run_until_halt(&mut cpu, &mut bus, 10);
    assert_eq!(cpu.regs[EAX], 0x8000_0000);
    assert!(!cpu.flag(FLAG_CF));
    assert!(cpu.flag(FLAG_OF));
    assert!(cpu.flag(FLAG_SF));
    assert!(!cpu.flag(FLAG_ZF));

    // count=32 masks to 0 -> leaves EAX and flags unchanged
    cpu.halted = false;
    bus.write_bytes(cpu.eip, &[0xC1, 0xE0, 0x20, 0xF4]); // shl eax, 32
    run_until_halt(&mut cpu, &mut bus, 10);
    assert_eq!(cpu.regs[EAX], 0x8000_0000);
    assert!(cpu.flag(FLAG_OF));

    // SHR by 1 -> 0x40000000, CF=0, OF=1 (old MSB=1), SF=0
    cpu.halted = false;
    bus.write_bytes(cpu.eip, &[0xC1, 0xE8, 0x01, 0xF4]); // shr eax, 1
    run_until_halt(&mut cpu, &mut bus, 10);
    assert_eq!(cpu.regs[EAX], 0x4000_0000);
    assert!(!cpu.flag(FLAG_CF));
    assert!(cpu.flag(FLAG_OF));
    assert!(!cpu.flag(FLAG_SF));

    // SAR 0x80000001 by 1 -> 0xC0000000, CF=1, OF=0, SF=1
    cpu.halted = false;
    bus.write_bytes(cpu.eip, &[
        0xB8, 0x01, 0x00, 0x00, 0x80,             // mov eax, 0x80000001
        0xC1, 0xF8, 0x01,                         // sar eax, 1
        0xF4,
    ]);
    run_until_halt(&mut cpu, &mut bus, 10);
    assert_eq!(cpu.regs[EAX], 0xC000_0000);
    assert!(cpu.flag(FLAG_CF));
    assert!(!cpu.flag(FLAG_OF));
    assert!(cpu.flag(FLAG_SF));

    // Fast ALU reg-reg paths: 0x81, 0x85, 0x01, 0x03, 0x29, 0x2B
    cpu.halted = false;
    bus.write_bytes(cpu.eip, &[
        0xB8, 0x00, 0x01, 0x00, 0x00,             // mov eax, 0x100
        0x81, 0xC0, 0x00, 0x02, 0x00, 0x00,       // add eax, 0x200 -> 0x300
        0xBB, 0x20, 0x00, 0x00, 0x00,             // mov ebx, 0x20
        0x01, 0xD8,                               // add eax, ebx -> 0x320
        0x03, 0xC3,                               // add eax, ebx -> 0x340
        0x29, 0xD8,                               // sub eax, ebx -> 0x320
        0x2B, 0xC3,                               // sub eax, ebx -> 0x300
        0x85, 0xC3,                               // test ebx, eax -> ZF=1
        0xF4,
    ]);
    run_until_halt(&mut cpu, &mut bus, 20);
    assert_eq!(cpu.regs[EAX], 0x300);
    assert!(cpu.flag(FLAG_ZF));
    assert!(!cpu.flag(FLAG_CF));
    assert!(!cpu.flag(FLAG_OF));
}

#[test]
fn test_flat_rep_movs_stos_multipage_and_overlap() {
    let mut bus = FlatBus::new(256 * 1024);
    let mut cpu = Cpu::new();
    setup_flat_gdt_and_enter_pm(&mut cpu, &mut bus, 0x4000);

    // 1) Multi-page (12 KB = 3072 dwords) rep stosd + rep movsd with exact cycles (3*n / 4*n).
    let n_dw: u32 = 3072; // 12 KB spanning 3+ 4 KB pages
    cpu.regs[EDI] = 0x10000;
    cpu.regs[ECX] = n_dw;
    cpu.regs[EAX] = 0x1234_5678;
    let c0 = cpu.cycles;
    bus.write_bytes(0x4000, &[0xFC, 0xF3, 0xAB, 0xF4]); // cld; rep stosd; hlt
    run_until_halt(&mut cpu, &mut bus, 10);
    assert_eq!(cpu.regs[ECX], 0);
    assert_eq!(cpu.regs[EDI], 0x10000 + n_dw * 4);
    // Exact cycle check: cld(2) + rep stosd(3*n) + hlt(5)
    assert_eq!(cpu.cycles - c0, 2 + (n_dw as u64) * 3 + 5);
    assert_eq!(bus.read_u32_raw(0x10000), 0x1234_5678);
    assert_eq!(bus.read_u32_raw(0x11FFC), 0x1234_5678);
    assert_eq!(bus.read_u32_raw(0x12FFC), 0x1234_5678);

    // Copy 12 KB from 0x10000 -> 0x20000
    cpu.halted = false;
    cpu.regs[ESI] = 0x10000;
    cpu.regs[EDI] = 0x20000;
    cpu.regs[ECX] = n_dw;
    let c1 = cpu.cycles;
    bus.write_bytes(cpu.eip, &[0xF3, 0xA5, 0xF4]); // rep movsd; hlt
    run_until_halt(&mut cpu, &mut bus, 10);
    assert_eq!(cpu.regs[ECX], 0);
    assert_eq!(cpu.regs[ESI], 0x10000 + n_dw * 4);
    assert_eq!(cpu.regs[EDI], 0x20000 + n_dw * 4);
    assert_eq!(cpu.cycles - c1, (n_dw as u64) * 4 + 5);
    assert_eq!(bus.read_u32_raw(0x20000), 0x1234_5678);
    assert_eq!(bus.read_u32_raw(0x22FFC), 0x1234_5678);

    // 2) Forward overlap (EDI = ESI + 4): must repeat first dword across all slots.
    cpu.halted = false;
    bus.write_u32_raw(0x30000, 0xAABB_CCDD);
    bus.write_u32_raw(0x30004, 0x1111_1111);
    bus.write_u32_raw(0x30008, 0x2222_2222);
    cpu.regs[ESI] = 0x30000;
    cpu.regs[EDI] = 0x30004;
    cpu.regs[ECX] = 4;
    bus.write_bytes(cpu.eip, &[0xF3, 0xA5, 0xF4]); // rep movsd; hlt
    run_until_halt(&mut cpu, &mut bus, 20);
    assert_eq!(bus.read_u32_raw(0x30000), 0xAABB_CCDD);
    assert_eq!(bus.read_u32_raw(0x30004), 0xAABB_CCDD);
    assert_eq!(bus.read_u32_raw(0x30008), 0xAABB_CCDD);
    assert_eq!(bus.read_u32_raw(0x3000C), 0xAABB_CCDD);
    assert_eq!(bus.read_u32_raw(0x30010), 0xAABB_CCDD);
}

/// Regression: a fault in protected mode while IDTR still points at the real-mode IVT (every
/// "gate" not present, including #NP) must shut the CPU down, not spin forever in delivery.
#[test]
fn test_fault_with_no_present_gates_shuts_down_instead_of_hanging() {
    for op in [&[0x0Fu8, 0xFF][..], &[0xCD, 0x21][..], &[0xF7, 0xF1][..]] {
        let mut bus = FlatBus::new(512 * 1024);
        let mut cpu = Cpu::new();
        setup_flat_gdt_and_enter_pm(&mut cpu, &mut bus, 0x4000);
        cpu.idtr.base = 0x5_0000;
        cpu.idtr.limit = 0x03FF;
        for v in 0..256u32 {
            // Same shape as an IVT entry pair: F000:01xx -> present bit clear.
            bus.write_u32_raw(0x5_0000 + v * 8, 0xF000_0130);
            bus.write_u32_raw(0x5_0004 + v * 8, 0xF000_0134);
        }
        cpu.regs[ECX] = 0; // DIV ECX -> #DE
        let at = cpu.eip;
        bus.write_bytes(at, op);
        let ran = cpu.run(&mut bus, 1000);
        assert_eq!(ran, 1000);
        assert!(cpu.halted);
        assert!(!cpu.flag(FLAG_IF));
        assert!(cpu.shutdown.is_some());
    }
}
