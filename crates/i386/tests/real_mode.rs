//! Comprehensive Intel 80386 real-mode & 32-bit prefix tests.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

use i386::{
    Bus, Cpu, CS, DS, ES, FLAG_AF, FLAG_CF, FLAG_DF, FLAG_IF, FLAG_OF, FLAG_PF, FLAG_SF, FLAG_TF,
    FLAG_ZF, FS, GS, SS,
};
use std::collections::BTreeMap;

struct TestBus {
    mem: Vec<u8>,
    io: BTreeMap<u16, u8>,
    pending_irq: Option<u8>,
    hle_log: Vec<u8>,
}

impl TestBus {
    fn new(size: usize) -> Self {
        Self {
            mem: vec![0; size],
            io: BTreeMap::new(),
            pending_irq: None,
            hle_log: Vec::new(),
        }
    }

    fn load(&mut self, addr: u32, code: &[u8]) {
        let a = addr as usize;
        self.mem[a..a + code.len()].copy_from_slice(code);
    }

    fn set_ivt(&mut self, vec: u8, seg: u16, off: u16) {
        let a = (vec as u32) * 4;
        self.write_u16(a, off);
        self.write_u16(a + 2, seg);
    }
}

impl Bus for TestBus {
    fn read_u8(&mut self, addr: u32) -> u8 {
        self.mem.get(addr as usize).copied().unwrap_or(0xFF)
    }

    fn write_u8(&mut self, addr: u32, val: u8) {
        if let Some(slot) = self.mem.get_mut(addr as usize) {
            *slot = val;
        }
    }

    fn io_read_u8(&mut self, port: u16) -> u8 {
        self.io.get(&port).copied().unwrap_or(0xFF)
    }

    fn io_write_u8(&mut self, port: u16, val: u8) {
        self.io.insert(port, val);
    }

    fn poll_irq(&mut self) -> Option<u8> {
        self.pending_irq.take()
    }

    fn hle_int(&mut self, cpu: &mut Cpu, vec: u8) -> bool {
        if vec == 0x21 {
            self.hle_log.push(vec);
            cpu.set_al(0x42);
            return true;
        }
        false
    }
}

fn setup(code: &[u8]) -> (Cpu, TestBus) {
    let mut cpu = Cpu::new();
    cpu.reset_real_mode(0x0000, 0x0100);
    cpu.set_sp(0x8000);
    let mut bus = TestBus::new(0x10_0000);
    bus.load(0x0100, code);
    (cpu, bus)
}

#[test]
fn test_reset_state_and_a20_mask() {
    let mut cpu = Cpu::new();
    assert_eq!(cpu.segs[CS].selector, 0xF000);
    assert_eq!(cpu.segs[CS].base, 0xFFFF_0000);
    assert_eq!(cpu.eip, 0xFFF0);
    assert_eq!(cpu.linear_addr(CS, cpu.eip), 0xFFFF_FFF0);
    assert_eq!(cpu.idtr.base, 0);
    assert_eq!(cpu.idtr.limit, 0x03FF);
    assert_eq!(cpu.cr[0], 0x10);
    assert_eq!(cpu.edx(), 0x0308);
    assert!(cpu.a20_enabled());

    // Disabling A20 must clear ONLY bit 20 so reset vector at 0xFFFF_FFF0 stays intact.
    cpu.set_a20(false);
    assert!(!cpu.a20_enabled());
    assert_eq!(cpu.phys_addr(0x0010_0000), 0x0000_0000);
    assert_eq!(cpu.phys_addr(0x0010_1234), 0x0000_1234);
    assert_eq!(cpu.phys_addr(0xFFFF_FFF0), 0xFFEF_FFF0);
    assert_eq!(cpu.phys_addr(0xF000_0000), 0xF000_0000);

    // Enabling A20 restores bit 20.
    cpu.set_a20(true);
    assert_eq!(cpu.phys_addr(0x0010_1234), 0x0010_1234);
}

#[test]
fn test_alu_edge_values_8_16_32() {
    // 8-bit ADD: 0x7F + 1 = 0x80 (OF=1, SF=1, AF=1, CF=0, PF=0, ZF=0)
    let (mut cpu, mut bus) = setup(&[0x04, 0x01]);
    cpu.set_al(0x7F);
    cpu.step(&mut bus);
    assert_eq!(cpu.al(), 0x80);
    assert!(cpu.flag(FLAG_OF));
    assert!(cpu.flag(FLAG_SF));
    assert!(cpu.flag(FLAG_AF));
    assert!(!cpu.flag(FLAG_CF));
    assert!(!cpu.flag(FLAG_ZF));
    assert!(!cpu.flag(FLAG_PF));

    // 8-bit ADD: 0xFF + 1 = 0x00 (CF=1, ZF=1, AF=1, PF=1, OF=0, SF=0)
    let (mut cpu, mut bus) = setup(&[0x04, 0x01]);
    cpu.set_al(0xFF);
    cpu.step(&mut bus);
    assert_eq!(cpu.al(), 0x00);
    assert!(cpu.flag(FLAG_CF));
    assert!(cpu.flag(FLAG_ZF));
    assert!(cpu.flag(FLAG_AF));
    assert!(cpu.flag(FLAG_PF));
    assert!(!cpu.flag(FLAG_OF));
    assert!(!cpu.flag(FLAG_SF));

    // 16-bit SUB: 0x8000 - 1 = 0x7FFF (OF=1, CF=0, SF=0, AF=1)
    let (mut cpu, mut bus) = setup(&[0x2D, 0x01, 0x00]);
    cpu.set_ax(0x8000);
    cpu.step(&mut bus);
    assert_eq!(cpu.ax(), 0x7FFF);
    assert!(cpu.flag(FLAG_OF));
    assert!(!cpu.flag(FLAG_CF));
    assert!(!cpu.flag(FLAG_SF));
    assert!(cpu.flag(FLAG_AF));

    // 16-bit INC/DEC preserve CF.
    let (mut cpu, mut bus) = setup(&[0x40, 0x48]); // INC AX; DEC AX
    cpu.set_ax(0x7FFF);
    cpu.set_flag(FLAG_CF, true);
    cpu.step(&mut bus);
    assert_eq!(cpu.ax(), 0x8000);
    assert!(cpu.flag(FLAG_OF));
    assert!(cpu.flag(FLAG_CF));
    cpu.step(&mut bus);
    assert_eq!(cpu.ax(), 0x7FFF);
    assert!(cpu.flag(FLAG_OF));
    assert!(cpu.flag(FLAG_CF));

    // 32-bit ADD: 0x7FFF_FFFF + 1 = 0x8000_0000 (OF=1, SF=1, CF=0)
    // 32-bit ADC: 0xFFFF_FFFF + 0 + CF=1 = 0x0000_0000 (CF=1, ZF=1)
    let (mut cpu, mut bus) = setup(&[
        0x66, 0x05, 0x01, 0x00, 0x00, 0x00, // ADD EAX, 1
        0x66, 0x15, 0x00, 0x00, 0x00, 0x00, // ADC EAX, 0
    ]);
    cpu.set_eax(0x7FFF_FFFF);
    cpu.step(&mut bus);
    assert_eq!(cpu.eax(), 0x8000_0000);
    assert!(cpu.flag(FLAG_OF) && cpu.flag(FLAG_SF) && !cpu.flag(FLAG_CF));
    cpu.set_eax(0xFFFF_FFFF);
    cpu.set_flag(FLAG_CF, true);
    cpu.step(&mut bus);
    assert_eq!(cpu.eax(), 0);
    assert!(cpu.flag(FLAG_CF) && cpu.flag(FLAG_ZF));
}

#[test]
fn test_shifts_and_rotates_386_masking() {
    // SHL AX, 32 => count & 0x1F == 0 => no-op, flags unchanged!
    let (mut cpu, mut bus) = setup(&[0xC1, 0xE0, 32]);
    cpu.set_ax(0x1234);
    cpu.set_flag(FLAG_CF, true);
    cpu.set_flag(FLAG_OF, true);
    cpu.set_flag(FLAG_ZF, true);
    cpu.step(&mut bus);
    assert_eq!(cpu.ax(), 0x1234);
    assert!(cpu.flag(FLAG_CF) && cpu.flag(FLAG_OF) && cpu.flag(FLAG_ZF));

    // SHL AL, 1 on 0x40 => 0x80, CF=0, OF=1
    let (mut cpu, mut bus) = setup(&[0xD0, 0xE0]);
    cpu.set_al(0x40);
    cpu.step(&mut bus);
    assert_eq!(cpu.al(), 0x80);
    assert!(!cpu.flag(FLAG_CF));
    assert!(cpu.flag(FLAG_OF));

    // SAR AL, 10 on 0x80 => 0xFF, CF=1
    let (mut cpu, mut bus) = setup(&[0xC0, 0xF8, 10]);
    cpu.set_al(0x80);
    cpu.step(&mut bus);
    assert_eq!(cpu.al(), 0xFF);
    assert!(cpu.flag(FLAG_CF));

    // RCL AL, 9 => (9 % 9 == 0) => no-op
    let (mut cpu, mut bus) = setup(&[0xC0, 0xD0, 9]);
    cpu.set_al(0xA5);
    cpu.set_flag(FLAG_CF, true);
    cpu.step(&mut bus);
    assert_eq!(cpu.al(), 0xA5);
    assert!(cpu.flag(FLAG_CF));

    // RCL AX, 17 => (17 % 17 == 0) => no-op
    let (mut cpu, mut bus) = setup(&[0xC1, 0xD0, 17]);
    cpu.set_ax(0xBEEF);
    cpu.set_flag(FLAG_CF, true);
    cpu.step(&mut bus);
    assert_eq!(cpu.ax(), 0xBEEF);
    assert!(cpu.flag(FLAG_CF));

    // RCR AL, 1 on 0x01 with CF=1 => 0x80, CF=1, OF=1 (MSB(orig=0) ^ CF(1) = 1)
    let (mut cpu, mut bus) = setup(&[0xD0, 0xD8]);
    cpu.set_al(0x01);
    cpu.set_flag(FLAG_CF, true);
    cpu.step(&mut bus);
    assert_eq!(cpu.al(), 0x80);
    assert!(cpu.flag(FLAG_CF));
    assert!(cpu.flag(FLAG_OF));

    // SHLD EAX, EBX, 8 (66 0F A4 D8 08)
    let (mut cpu, mut bus) = setup(&[0x66, 0x0F, 0xA4, 0xD8, 0x08]);
    cpu.set_eax(0x1234_5678);
    cpu.set_ebx(0xABCD_EF01);
    cpu.step(&mut bus);
    assert_eq!(cpu.eax(), 0x3456_78AB);
    assert!(!cpu.flag(FLAG_CF)); // old bit 24 of 0x1234_5678 is bit 0 of 0x12 = 0

    // SHRD EAX, EBX, 8 (66 0F AC D8 08)
    let (mut cpu, mut bus) = setup(&[0x66, 0x0F, 0xAC, 0xD8, 0x08]);
    cpu.set_eax(0x1234_5678);
    cpu.set_ebx(0xABCD_EF01);
    cpu.step(&mut bus);
    assert_eq!(cpu.eax(), 0x0112_3456);
    assert!(!cpu.flag(FLAG_CF)); // old bit 7 of 0x78 (0111_1000) is 0
}

#[test]
fn test_mul_imul_div_idiv_and_de_fault() {
    // 16-bit MUL: 0x1000 * 0x0020 = 0x0002_0000 (DX=2, AX=0, CF=OF=1)
    let (mut cpu, mut bus) = setup(&[0xF7, 0xE3]); // MUL BX
    cpu.set_ax(0x1000);
    cpu.set_bx(0x0020);
    cpu.step(&mut bus);
    assert_eq!(cpu.dx(), 0x0002);
    assert_eq!(cpu.ax(), 0x0000);
    assert!(cpu.flag(FLAG_CF) && cpu.flag(FLAG_OF));

    // 32-bit IMUL EBX, ECX, -5 (66 6B D9 FB)
    let (mut cpu, mut bus) = setup(&[0x66, 0x6B, 0xD9, 0xFB]);
    cpu.set_ecx(7);
    cpu.step(&mut bus);
    assert_eq!(cpu.ebx() as i32, -35);
    assert!(!cpu.flag(FLAG_CF) && !cpu.flag(FLAG_OF));

    // 32-bit DIV by zero triggers #DE fault pushing start_eip (0x0100), NOT post-instruction EIP.
    let (mut cpu, mut bus) = setup(&[0x66, 0xF7, 0xF3]); // DIV EBX
    bus.set_ivt(0, 0x0000, 0x0500);
    cpu.set_eax(100);
    cpu.set_edx(0);
    cpu.set_ebx(0);
    cpu.step(&mut bus);
    assert_eq!(cpu.eip, 0x0500);
    assert_eq!(cpu.mem_read_u16(&mut bus, SS, cpu.sp() as u32), 0x0100);

    // 8-bit IDIV overflow: -128 / -1 = +128 (doesn't fit in i8) => #DE fault!
    let (mut cpu, mut bus) = setup(&[0xF6, 0xFB]); // IDIV BL
    bus.set_ivt(0, 0x0000, 0x0600);
    cpu.set_ax((-128i16) as u16);
    cpu.set_reg8(3, (-1i8) as u8); // BL
    cpu.step(&mut bus);
    assert_eq!(cpu.eip, 0x0600);
    assert_eq!(cpu.mem_read_u16(&mut bus, SS, cpu.sp() as u32), 0x0100);

    // 32-bit IDIV valid negative division: -100 / 7 = -14 rem -2
    let (mut cpu, mut bus) = setup(&[0x66, 0x99, 0x66, 0xF7, 0xFB]); // CDQ; IDIV EBX
    cpu.set_eax((-100i32) as u32);
    cpu.set_ebx(7);
    cpu.step(&mut bus);
    cpu.step(&mut bus);
    assert_eq!(cpu.eax() as i32, -14);
    assert_eq!(cpu.edx() as i32, -2);
}

#[test]
fn test_modrm_16_32_sib_and_seg_overrides() {
    // 32-bit SIB addressing: MOV EAX, [EBX + ECX*4 + 8] (67 66 8B 44 8B 08)
    let (mut cpu, mut bus) = setup(&[0x67, 0x66, 0x8B, 0x44, 0x8B, 0x08]);
    cpu.set_ebx(0x2000);
    cpu.set_ecx(3);
    bus.write_u32(0x2000 + 3 * 4 + 8, 0xDEAD_BEEF);
    cpu.step(&mut bus);
    assert_eq!(cpu.eax(), 0xDEAD_BEEF);

    // 16-bit [BP+SI] defaults to SS, overridden by FS: (64 8A 02 => MOV AL, FS:[BP+SI])
    let (mut cpu, mut bus) = setup(&[0x8A, 0x02, 0x64, 0x8A, 0x22]);
    cpu.load_seg_real(SS, 0x0200);
    cpu.load_seg_real(FS, 0x0300);
    cpu.set_bp(0x0010);
    cpu.set_si(0x0004);
    bus.write_u8(0x2014, 0x11);
    bus.write_u8(0x3014, 0x99);
    cpu.step(&mut bus);
    assert_eq!(cpu.al(), 0x11);
    cpu.step(&mut bus);
    assert_eq!(cpu.ah(), 0x99);

    // 32-bit [EBP+4] defaults to SS; [ESP+4] (SIB 24) defaults to SS.
    let (mut cpu, mut bus) = setup(&[
        0x67, 0x8A, 0x45, 0x04,       // MOV AL, [EBP+4]
        0x67, 0x8A, 0x64, 0x24, 0x04, // MOV AH, [ESP+4]
    ]);
    cpu.load_seg_real(SS, 0x0400);
    cpu.set_ebp(0x0020);
    cpu.set_esp(0x0030);
    bus.write_u8(0x4024, 0xAA);
    bus.write_u8(0x4034, 0xBB);
    cpu.step(&mut bus);
    cpu.step(&mut bus);
    assert_eq!(cpu.ax(), 0xBBAA);

    // Also confirm GS override works (65 8A 05 10 00 => MOV AL, GS:[0x0010]).
    let (mut cpu, mut bus) = setup(&[0x65, 0xA0, 0x10, 0x00]);
    cpu.load_seg_real(GS, 0x0500);
    bus.write_u8(0x5010, 0x77);
    cpu.step(&mut bus);
    assert_eq!(cpu.al(), 0x77);
}

#[test]
fn test_stack_push_sp_386_pusha_popa_enter_leave() {
    // On 286/386+, PUSH SP pushes the ORIGINAL SP before decrementing!
    let (mut cpu, mut bus) = setup(&[0x54, 0x58]); // PUSH SP; POP AX
    cpu.set_sp(0x8000);
    cpu.step(&mut bus);
    assert_eq!(cpu.sp(), 0x7FFE);
    cpu.step(&mut bus);
    assert_eq!(cpu.ax(), 0x8000);
    assert_eq!(cpu.sp(), 0x8000);

    // PUSHA / POPA roundtrip (SP is not overwritten by POPA).
    let (mut cpu, mut bus) = setup(&[0x60, 0xB8, 0x00, 0x00, 0x61]);
    cpu.set_ax(0x1111);
    cpu.set_cx(0x2222);
    cpu.set_dx(0x3333);
    cpu.set_bx(0x4444);
    cpu.set_sp(0x7000);
    cpu.set_bp(0x5555);
    cpu.set_si(0x6666);
    cpu.set_di(0x7777);
    cpu.step(&mut bus); // PUSHA
    assert_eq!(cpu.sp(), 0x6FF0);
    cpu.step(&mut bus); // MOV AX, 0
    cpu.step(&mut bus); // POPA
    assert_eq!(cpu.ax(), 0x1111);
    assert_eq!(cpu.cx(), 0x2222);
    assert_eq!(cpu.dx(), 0x3333);
    assert_eq!(cpu.bx(), 0x4444);
    assert_eq!(cpu.sp(), 0x7000);
    assert_eq!(cpu.bp(), 0x5555);
    assert_eq!(cpu.si(), 0x6666);
    assert_eq!(cpu.di(), 0x7777);

    // ENTER 16, 0 / LEAVE
    let (mut cpu, mut bus) = setup(&[0xC8, 0x10, 0x00, 0x00, 0xC9]);
    cpu.set_sp(0x8000);
    cpu.set_bp(0x1234);
    cpu.step(&mut bus);
    assert_eq!(cpu.bp(), 0x7FFE);
    assert_eq!(cpu.sp(), 0x7FEE);
    cpu.step(&mut bus);
    assert_eq!(cpu.bp(), 0x1234);
    assert_eq!(cpu.sp(), 0x8000);
}

#[test]
fn test_control_flow_and_loops() {
    // CALL near, RET, Jcc rel16 (0F 84), LOOP, JCXZ
    let (mut cpu, mut bus) = setup(&[
        0xE8, 0x04, 0x00,       // 0100: CALL 0107
        0xEB, 0x05,             // 0103: JMP 010A
        0x90, 0x90,             // 0105..0106: NOP NOP
        0xB8, 0x34, 0x12,       // 0107: MOV AX, 0x1234
        0xC3,                   // 010A: RET -> Wait, adjust offset!
    ]);
    // Fix layout cleanly:
    bus.load(0x0100, &[
        0xE8, 0x03, 0x00,       // 0100: CALL 0106
        0x90,                   // 0103: NOP (return target)
        0xEB, 0x04,             // 0104: JMP 010A
        0xB8, 0x34, 0x12,       // 0106: MOV AX, 0x1234
        0xC3,                   // 0109: RET
        0x3D, 0x34, 0x12,       // 010A: CMP AX, 0x1234
        0x0F, 0x84, 0x02, 0x00, // 010D: JE +2 -> 0113
        0xCC, 0xCC,             // 0111: skipped
        0xB9, 0x05, 0x00,       // 0113: MOV CX, 5
        0x43,                   // 0116: INC BX
        0xE2, 0xFD,             // 0117: LOOP 0116
        0xE3, 0x01,             // 0119: JCXZ 011C
        0xCC,                   // 011B: skipped
        0xF4,                   // 011C: HLT
    ]);
    cpu.set_bx(0);
    while !cpu.halted {
        cpu.step(&mut bus);
    }
    assert_eq!(cpu.ax(), 0x1234);
    assert_eq!(cpu.bx(), 5);
    assert_eq!(cpu.cx(), 0);
    assert_eq!(cpu.eip, 0x011D);
}

#[test]
fn test_string_ops_df_and_seg_override() {
    // REP MOVSB with FS override (source from FS, dest always ES!)
    let (mut cpu, mut bus) = setup(&[0x64, 0xF3, 0xA4]);
    cpu.load_seg_real(FS, 0x0200);
    cpu.load_seg_real(ES, 0x0300);
    cpu.set_si(0x0000);
    cpu.set_di(0x0010);
    cpu.set_cx(4);
    bus.load(0x2000, b"PC98");
    cpu.step(&mut bus);
    assert_eq!(&bus.mem[0x3010..0x3014], b"PC98");
    assert_eq!(cpu.si(), 4);
    assert_eq!(cpu.di(), 0x14);
    assert_eq!(cpu.cx(), 0);

    // REP STOSW with DF=1
    let (mut cpu, mut bus) = setup(&[0xFD, 0xF3, 0xAB]);
    cpu.load_seg_real(ES, 0x0000);
    cpu.set_ax(0xCAFE);
    cpu.set_di(0x1004);
    cpu.set_cx(3);
    cpu.step(&mut bus);
    cpu.step(&mut bus);
    assert!(cpu.flag(FLAG_DF));
    assert_eq!(bus.read_u16(0x1000), 0xCAFE);
    assert_eq!(bus.read_u16(0x1002), 0xCAFE);
    assert_eq!(bus.read_u16(0x1004), 0xCAFE);

    // REPNE SCASB finds '!' at index 3.
    let (mut cpu, mut bus) = setup(&[0xF2, 0xAE]);
    bus.load(0x2000, b"Hi!!");
    cpu.load_seg_real(ES, 0x0200);
    cpu.set_di(0);
    cpu.set_al(b'!');
    cpu.set_cx(10);
    cpu.step(&mut bus);
    assert!(cpu.flag(FLAG_ZF));
    assert_eq!(cpu.di(), 3);
    assert_eq!(cpu.cx(), 7);

    // CX == 0 must be a complete no-op.
    let (mut cpu, mut bus) = setup(&[0xF3, 0xAA]); // REP STOSB
    cpu.set_cx(0);
    cpu.set_di(0x0500);
    bus.write_u8(0x0500, 0x55);
    cpu.step(&mut bus);
    assert_eq!(bus.read_u8(0x0500), 0x55);
    assert_eq!(cpu.di(), 0x0500);
}

#[test]
fn test_bit_ops_bsf_bsr_setcc_movsx_movzx() {
    // BTS mem, reg with NEGATIVE bit offset: offset=-2 => byte before DS:[0x1000], bit 6.
    let (mut cpu, mut bus) = setup(&[0x0F, 0xAB, 0x06, 0x00, 0x10]); // BTS [0x1000], AX
    cpu.set_ax((-2i16) as u16);
    bus.write_u8(0x0FFF, 0x00);
    cpu.step(&mut bus);
    assert!(!cpu.flag(FLAG_CF));
    assert_eq!(bus.read_u8(0x0FFF), 0x40); // bit 6

    // BTC AX, 3 (0F BA F8 03)
    let (mut cpu, mut bus) = setup(&[0x0F, 0xBA, 0xF8, 0x03]);
    cpu.set_ax(0x0008);
    cpu.step(&mut bus);
    assert!(cpu.flag(FLAG_CF));
    assert_eq!(cpu.ax(), 0x0000);

    // BSF / BSR
    let (mut cpu, mut bus) = setup(&[
        0x0F, 0xBC, 0xC3, // BSF AX, BX
        0x0F, 0xBD, 0xCB, // BSR CX, BX
    ]);
    cpu.set_bx(0x0140); // bits 6 and 8
    cpu.step(&mut bus);
    assert!(!cpu.flag(FLAG_ZF));
    assert_eq!(cpu.ax(), 6);
    cpu.step(&mut bus);
    assert!(!cpu.flag(FLAG_ZF));
    assert_eq!(cpu.cx(), 8);

    // SETZ AL (0F 94 C0), MOVSX EAX, BL (66 0F BE C3), MOVZX ECX, BX (66 0F B7 CB)
    let (mut cpu, mut bus) = setup(&[
        0x0F, 0x94, 0xC0,
        0x66, 0x0F, 0xBE, 0xC3,
        0x66, 0x0F, 0xB7, 0xCB,
    ]);
    cpu.set_flag(FLAG_ZF, true);
    cpu.set_bx(0xFF81);
    cpu.step(&mut bus);
    assert_eq!(cpu.al(), 1);
    cpu.step(&mut bus);
    assert_eq!(cpu.eax(), 0xFFFF_FF81);
    cpu.step(&mut bus);
    assert_eq!(cpu.ecx(), 0x0000_FF81);
}

#[test]
fn test_bcd_ops_and_aam_zero() {
    // DAA: 0x15 + 0x27 = 0x3C => 0x42
    let (mut cpu, mut bus) = setup(&[0x04, 0x27, 0x27]);
    cpu.set_al(0x15);
    cpu.step(&mut bus);
    cpu.step(&mut bus);
    assert_eq!(cpu.al(), 0x42);
    assert!(!cpu.flag(FLAG_CF));

    // DAS: 0x35 - 0x17 = 0x1E => 0x18
    let (mut cpu, mut bus) = setup(&[0x2C, 0x17, 0x2F]);
    cpu.set_al(0x35);
    cpu.step(&mut bus);
    cpu.step(&mut bus);
    assert_eq!(cpu.al(), 0x18);
    assert!(!cpu.flag(FLAG_CF));

    // AAM 10 on 53 => AH=5, AL=3; AAD 10 => AH=0, AL=53
    let (mut cpu, mut bus) = setup(&[0xD4, 10, 0xD5, 10]);
    cpu.set_al(53);
    cpu.step(&mut bus);
    assert_eq!(cpu.ah(), 5);
    assert_eq!(cpu.al(), 3);
    cpu.step(&mut bus);
    assert_eq!(cpu.ah(), 0);
    assert_eq!(cpu.al(), 53);

    // AAM 0 raises #DE fault pushing start_eip.
    let (mut cpu, mut bus) = setup(&[0xD4, 0]);
    bus.set_ivt(0, 0x0000, 0x0700);
    cpu.step(&mut bus);
    assert_eq!(cpu.eip, 0x0700);
    assert_eq!(cpu.mem_read_u16(&mut bus, SS, cpu.sp() as u32), 0x0100);
}

#[test]
fn test_interrupts_hle_ud_irq_shadow_and_hlt() {
    // HLE INT 21h hook
    let (mut cpu, mut bus) = setup(&[0xCD, 0x21]);
    cpu.step(&mut bus);
    assert_eq!(bus.hle_log, vec![0x21]);
    assert_eq!(cpu.al(), 0x42);

    // INT 10h via IVT + IRET
    let (mut cpu, mut bus) = setup(&[0xCD, 0x10, 0x90]);
    bus.set_ivt(0x10, 0x0000, 0x0400);
    bus.load(0x0400, &[0xB0, 0x5A, 0xCF]); // MOV AL, 0x5A; IRET
    cpu.step(&mut bus);
    assert_eq!(cpu.eip, 0x0400);
    cpu.step(&mut bus);
    cpu.step(&mut bus);
    assert_eq!(cpu.al(), 0x5A);
    assert_eq!(cpu.eip, 0x0102);

    // #UD (invalid opcode 0F FF) pushes start_eip.
    let (mut cpu, mut bus) = setup(&[0x0F, 0xFF]);
    bus.set_ivt(6, 0x0000, 0x0500);
    cpu.step(&mut bus);
    assert_eq!(cpu.eip, 0x0500);
    assert_eq!(cpu.mem_read_u16(&mut bus, SS, cpu.sp() as u32), 0x0100);

    // STI interrupt shadow delays pending IRQ by 1 instruction.
    let (mut cpu, mut bus) = setup(&[0xFB, 0x90, 0xF4]); // STI; NOP; HLT
    bus.set_ivt(0x08, 0x0000, 0x0600);
    bus.load(0x0600, &[0x43, 0xCF]); // INC BX; IRET
    bus.pending_irq = Some(0x08);
    cpu.step(&mut bus); // STI (sets shadow)
    assert!(cpu.flag(FLAG_IF));
    assert_eq!(cpu.eip, 0x0101);
    cpu.step(&mut bus); // NOP executes BEFORE IRQ fires!
    assert_eq!(cpu.eip, 0x0102);
    assert_eq!(cpu.bx(), 0);
    cpu.step(&mut bus); // Now IRQ fires!
    assert_eq!(cpu.eip, 0x0600);

    // HLT wakes on IRQ.
    let (mut cpu, mut bus) = setup(&[0xFB, 0xF4]); // STI; HLT
    bus.set_ivt(0x09, 0x0000, 0x0700);
    cpu.step(&mut bus); // STI
    cpu.step(&mut bus); // HLT
    assert!(cpu.halted);
    cpu.step(&mut bus); // still halted
    assert!(cpu.halted);
    bus.pending_irq = Some(0x09);
    cpu.step(&mut bus); // IRQ wakes CPU
    assert!(!cpu.halted);
    assert_eq!(cpu.eip, 0x0700);

    // TF & FLAG_IF sanity after INTO
    let (mut cpu, mut bus) = setup(&[0xCE]);
    bus.set_ivt(4, 0x0000, 0x0800);
    cpu.set_flag(FLAG_OF, true);
    cpu.set_flag(FLAG_TF, true);
    cpu.step(&mut bus);
    assert_eq!(cpu.eip, 0x0800);
    assert!(!cpu.flag(FLAG_TF));

    // MOV SS shadow delays IRQ by 1 instruction.
    let (mut cpu, mut bus) = setup(&[0x8E, 0xD0, 0x90, 0x90]); // MOV SS, AX; NOP; NOP
    bus.set_ivt(0x0A, 0x0000, 0x0900);
    cpu.set_flag(FLAG_IF, true);
    cpu.set_ax(0x0000);
    bus.pending_irq = Some(0x0A);
    // Clear shadow right before testing MOV SS alone (set pending after MOV SS)
    bus.pending_irq = None;
    cpu.step(&mut bus); // MOV SS, AX (sets interrupt_shadow)
    bus.pending_irq = Some(0x0A);
    cpu.step(&mut bus); // NOP executes before IRQ
    assert_eq!(cpu.eip, 0x0103);
    cpu.step(&mut bus); // Now IRQ fires
    assert_eq!(cpu.eip, 0x0900);

    // Confirm DS unused import check via load_seg_real.
    cpu.load_seg_real(DS, 0x0000);
    assert_eq!(cpu.segs[DS].selector, 0);
}

#[test]
fn test_system_regs_lgdt_sgdt_cr0_msw() {
    // 16-bit LGDT masks base to 24 bits; 32-bit LGDT (66h) preserves full 32-bit base.
    let (mut cpu, mut bus) = setup(&[
        0x0F, 0x01, 0x16, 0x00, 0x20,       // LGDT [0x2000] (16-bit)
        0x66, 0x0F, 0x01, 0x16, 0x00, 0x20, // o32 LGDT [0x2000]
        0x66, 0x0F, 0x01, 0x06, 0x10, 0x20, // o32 SGDT [0x2010]
        0x0F, 0x20, 0xC0,                   // MOV EAX, CR0
        0x0F, 0x01, 0xF0,                   // LMSW AX
        0x0F, 0x01, 0xE3,                   // SMSW BX
    ]);
    bus.write_u16(0x2000, 0x00FF);
    bus.write_u32(0x2002, 0xAB12_3456);
    cpu.step(&mut bus);
    assert_eq!(cpu.gdtr.limit, 0x00FF);
    assert_eq!(cpu.gdtr.base, 0x0012_3456);
    cpu.step(&mut bus);
    assert_eq!(cpu.gdtr.base, 0xAB12_3456);
    cpu.step(&mut bus);
    assert_eq!(bus.read_u16(0x2010), 0x00FF);
    assert_eq!(bus.read_u32(0x2012), 0xAB12_3456);
    cpu.step(&mut bus);
    assert_eq!(cpu.eax(), 0x10);
    cpu.set_ax(0x0012); // MP=1, ET=1
    cpu.step(&mut bus);
    assert_eq!(cpu.cr[0], 0x12);
    cpu.step(&mut bus);
    assert_eq!(cpu.bx(), 0x0012);
}

#[test]
fn test_e2e_fibonacci_16bit() {
    // Compute fib(10) = 55 in AX.
    let (mut cpu, mut bus) = setup(&[
        0xB8, 0x00, 0x00, // MOV AX, 0
        0xBB, 0x01, 0x00, // MOV BX, 1
        0xB9, 0x0A, 0x00, // MOV CX, 10
        0x89, 0xC2,       // loop: MOV DX, AX
        0x01, 0xD8,       //       ADD AX, BX
        0x89, 0xD3,       //       MOV BX, DX
        0xE2, 0xF8,       //       LOOP loop
        0xF4,             // HLT
    ]);
    while !cpu.halted {
        cpu.step(&mut bus);
    }
    assert_eq!(cpu.ax(), 55);
}

#[test]
fn test_e2e_32bit_dot_product_real_mode() {
    // Dot product of 4 u32 pairs using 66h/67h prefixes in real mode:
    // A = [1, 2, 3, 4], B = [10, 20, 30, 40] => 10+40+90+160 = 300 in EBX.
    let (mut cpu, mut bus) = setup(&[
        0x66, 0x31, 0xDB,       // XOR EBX, EBX
        0x66, 0xB9, 4, 0, 0, 0, // MOV ECX, 4
        0x66, 0xBE, 0x00, 0x20, 0, 0, // MOV ESI, 0x2000
        0x66, 0xBF, 0x20, 0x20, 0, 0, // MOV EDI, 0x2020
        // loop (0x0115):
        0x67, 0x66, 0x8B, 0x06, // MOV EAX, [ESI]
        0x67, 0x66, 0x0F, 0xAF, 0x07, // IMUL EAX, [EDI]
        0x66, 0x01, 0xC3,       // ADD EBX, EAX
        0x66, 0x83, 0xC6, 0x04, // ADD ESI, 4
        0x66, 0x83, 0xC7, 0x04, // ADD EDI, 4
        0x67, 0xE2, 0xEA,       // LOOP (target 0x0115: from 0x012D, -24 = 0xE8 -> check exact!)
        0xF4,
    ]);
    // Recompute exact relative offset for 0x67 0xE2 rel8:
    // 0100: 66 31 DB (3)
    // 0103: 66 B9 04 00 00 00 (6)
    // 0109: 66 BE 00 20 00 00 (6)
    // 010F: 66 BF 20 20 00 00 (6)
    // 0115: 67 66 8B 06 (4)
    // 0119: 67 66 0F AF 07 (5)
    // 011E: 66 01 C3 (3)
    // 0121: 66 83 C6 04 (4)
    // 0125: 66 83 C7 04 (4)
    // 0129: 67 E2 rel8 (3) -> end = 0x012C, target = 0x0115 => rel = 0x0115 - 0x012C = -23 = 0xE9
    bus.write_u8(0x012B, 0xE9);

    for (i, v) in [1u32, 2, 3, 4].iter().enumerate() {
        bus.write_u32(0x2000 + (i as u32) * 4, *v);
    }
    for (i, v) in [10u32, 20, 30, 40].iter().enumerate() {
        bus.write_u32(0x2020 + (i as u32) * 4, *v);
    }
    while !cpu.halted {
        cpu.step(&mut bus);
    }
    assert_eq!(cpu.ebx(), 300);
}

#[test]
fn test_e2e_bubble_sort_16bit() {
    // Sort 5 u16 values at DS:[0x2000]: [42, 7, 19, 3, 25] -> [3, 7, 19, 25, 42]
    let (mut cpu, mut bus) = setup(&[
        0xB9, 0x04, 0x00,       // 0100: MOV CX, 4 (outer passes)
        // outer (0103):
        0x51,                   // 0103: PUSH CX
        0xBE, 0x00, 0x20,       // 0104: MOV SI, 0x2000
        // inner (0107):
        0x8B, 0x04,             // 0107: MOV AX, [SI]
        0x8B, 0x5C, 0x02,       // 0109: MOV BX, [SI+2]
        0x39, 0xD8,             // 010C: CMP AX, BX
        0x76, 0x05,             // 010E: JBE skip (0115)
        0x89, 0x1C,             // 0110: MOV [SI], BX
        0x89, 0x44, 0x02,       // 0112: MOV [SI+2], AX
        // skip (0115):
        0x83, 0xC6, 0x02,       // 0115: ADD SI, 2
        0xE2, 0xED,             // 0118: LOOP inner (0107 - 011A = -19 = 0xED)
        0x59,                   // 011A: POP CX
        0xE2, 0xE6,             // 011B: LOOP outer (0103 - 011D = -26 = 0xE6)
        0xF4,                   // 011D: HLT
    ]);
    for (i, v) in [42u16, 7, 19, 3, 25].iter().enumerate() {
        bus.write_u16(0x2000 + (i as u32) * 2, *v);
    }
    while !cpu.halted {
        cpu.step(&mut bus);
    }
    let sorted: Vec<u16> = (0..5).map(|i| bus.read_u16(0x2000 + i * 2)).collect();
    assert_eq!(sorted, vec![3, 7, 19, 25, 42]);
}

#[test]
fn test_e2e_irq_counter_loop() {
    // Enable interrupts, execute HLT in a loop waiting for 3 IRQs incrementing [0x2000].
    let (mut cpu, mut bus) = setup(&[
        0xFB,                   // 0100: STI
        0xC7, 0x06, 0x00, 0x20, 0x00, 0x00, // 0101: MOV word [0x2000], 0
        // wait (0107):
        0xF4,                   // 0107: HLT
        0x83, 0x3E, 0x00, 0x20, 0x03, // 0108: CMP word [0x2000], 3
        0x72, 0xF8,             // 010D: JB wait (0107 - 010F = -8 = 0xF8)
        0xFA,                   // 010F: CLI
        0xF4,                   // 0110: HLT
    ]);
    bus.set_ivt(0x08, 0x0000, 0x0500);
    bus.load(0x0500, &[
        0xFF, 0x06, 0x00, 0x20, // INC word [0x2000]
        0xCF,                   // IRET
    ]);
    for _ in 0..3 {
        // Step until HLT
        while !cpu.halted {
            cpu.step(&mut bus);
        }
        bus.pending_irq = Some(0x08);
        cpu.step(&mut bus); // wakes & enters ISR
        // Run ISR through IRET back into wait loop
        for _ in 0..10 {
            if cpu.halted {
                break;
            }
            cpu.step(&mut bus);
        }
    }
    assert_eq!(bus.read_u16(0x2000), 3);
    assert!(cpu.halted);
    assert!(!cpu.flag(FLAG_IF));
}
