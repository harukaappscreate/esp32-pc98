//! The fast loop (`fast.rs`) must be indistinguishable from the general path.
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Random programs run twice, with the fast loop on and off, and every architectural result is
//! compared after each `run()`: registers, EIP, EFLAGS, cycles, CR2, segments, and all of RAM.

use i386::{Bus, Cpu, CS, DS, ES, ESP, FS, GS, SS};

const CONV: usize = 640 * 1024;
const EXT: usize = 1024 * 1024;
const LFB: usize = 64 * 1024;
const LFB_BASE: u32 = 0xF000_0000;

struct RamBus {
    conv: Vec<u32>,
    ext: Vec<u32>,
    lfb: Vec<u32>,
    shift: usize,
}

fn bytes_mut(v: &mut [u32]) -> &mut [u8] {
    unsafe { core::slice::from_raw_parts_mut(v.as_mut_ptr() as *mut u8, v.len() * 4) }
}

impl RamBus {
    fn new(shift: usize) -> Self {
        Self { conv: vec![0; CONV / 4 + 4], ext: vec![0; EXT / 4 + 4], lfb: vec![0; LFB / 4], shift }
    }
    fn at(&mut self, a: u32) -> Option<&mut u8> {
        let a = a as usize;
        let s = self.shift;
        if a < CONV {
            Some(&mut bytes_mut(&mut self.conv)[a + s])
        } else if (0x10_0000..0x10_0000 + EXT).contains(&a) {
            Some(&mut bytes_mut(&mut self.ext)[a - 0x10_0000 + s])
        } else if a >= LFB_BASE as usize && a - (LFB_BASE as usize) < LFB {
            Some(&mut bytes_mut(&mut self.lfb)[a - LFB_BASE as usize])
        } else {
            None
        }
    }
    fn put(&mut self, a: u32, b: &[u8]) {
        for (i, x) in b.iter().enumerate() {
            *self.at(a + i as u32).unwrap() = *x;
        }
    }
    fn put32(&mut self, a: u32, v: u32) {
        self.put(a, &v.to_le_bytes());
    }
}

impl Bus for RamBus {
    fn read_u8(&mut self, a: u32) -> u8 {
        self.at(a).map(|x| *x).unwrap_or(0xFF)
    }
    fn write_u8(&mut self, a: u32, v: u8) {
        if let Some(x) = self.at(a) {
            *x = v;
        }
    }
    fn fast_ram_ok(&self) -> bool {
        true
    }
    fn fast_ram(&self) -> (*mut u8, usize, *mut u8, usize) {
        unsafe {
            (
                (self.conv.as_ptr() as *mut u8).add(self.shift), CONV,
                (self.ext.as_ptr() as *mut u8).add(self.shift), EXT,
            )
        }
    }
    fn fast_lfb(&self) -> (u32, *mut u8, usize) {
        (LFB_BASE, self.lfb.as_ptr() as *mut u8, LFB)
    }
    fn has_pending_irq(&self) -> bool {
        false
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }
    fn below(&mut self, n: u32) -> u32 {
        self.next() % n
    }
    fn pick(&mut self, v: &[u8]) -> u8 {
        v[self.below(v.len() as u32) as usize]
    }
}

const CODE: u32 = 0x12_0000;
const CODE_LEN: u32 = 3 * 4096;
const DATA: u32 = 0x14_0000;
const HANDLER: u32 = 0x13_0000;

/// Append ModRM (+SIB+disp). `reg` selects the reg field; `None` = random.
fn modrm(r: &mut Rng, out: &mut Vec<u8>, reg: Option<u8>, force_reg: bool) {
    let g = reg.unwrap_or(r.below(8) as u8);
    let md = if force_reg || r.below(5) < 2 { 3 } else { r.below(3) as u8 };
    let rm = r.below(8) as u8;
    out.push(md << 6 | g << 3 | rm);
    if md == 3 {
        return;
    }
    let mut base = rm;
    if rm == 4 {
        let sib = if r.below(2) == 0 { 0x24 } else { r.next() as u8 };
        out.push(sib);
        base = sib & 7;
    }
    if md == 1 {
        out.push(r.next() as u8);
    } else if md == 2 {
        out.extend((r.below(0x800) as i32 - 0x400).to_le_bytes());
    } else if base == 5 {
        let a = match r.below(8) {
            0 => LFB_BASE + r.below(LFB as u32),
            1 => r.below(CONV as u32 + 8),
            2 => 0x10_0000 + EXT as u32 - 4 + r.below(8),
            3 => CODE + r.below(CODE_LEN),
            4 => r.next(),
            _ => DATA + r.below(0x8000),
        };
        out.extend(a.to_le_bytes());
    }
}

fn insn(r: &mut Rng, out: &mut Vec<u8>) {
    let k = r.below(100);
    let imm32 = |r: &mut Rng| -> [u8; 4] {
        match r.below(4) {
            0 => [0, 0, 0, 0x80],
            1 => (r.next() as i8 as i32).to_le_bytes(),
            _ => r.next().to_le_bytes(),
        }
    };
    match k {
        0..=24 => {
            out.push(r.pick(&[0x89, 0x8B, 0x88, 0x8A, 0x8D, 0x01, 0x09, 0x21, 0x29, 0x31, 0x39, 0x85, 0x84, 0x08, 0x38, 0x11, 0x19]));
            modrm(r, out, None, false);
        }
        25..=32 => {
            out.push(r.pick(&[0x03, 0x0B, 0x23, 0x2B, 0x33, 0x3B, 0x13, 0x1B, 0x87]));
            modrm(r, out, None, false);
        }
        33..=42 => {
            let op = r.pick(&[0x83, 0x83, 0x80, 0x81]);
            out.push(op);
            modrm(r, out, None, false);
            if op == 0x81 { out.extend(imm32(r)) } else { out.push(r.next() as u8) }
        }
        43..=50 => {
            let op = r.pick(&[0xC1, 0xD1, 0xD3, 0xC0]);
            out.push(op);
            let f = r.below(4) != 0;
            modrm(r, out, None, f);
            if op == 0xC1 || op == 0xC0 { out.push(r.pick(&[0, 1, 1, 2, 7, 16, 31, 32, 33, 0xFF])) }
        }
        51..=57 => {
            out.push(0x0F);
            out.push(r.pick(&[0xB6, 0xB7, 0xBE, 0xBF, 0xAF, 0xBC]));
            modrm(r, out, None, false);
        }
        58..=60 => {
            out.push(0x0F);
            out.push(0x90 | r.below(16) as u8);
            let f = r.below(4) != 0;
            modrm(r, out, Some(0), f);
        }
        61..=66 => {
            out.push(0x66);
            let op = r.pick(&[0x89, 0x8B, 0x39, 0x3B, 0x03, 0x85, 0x81, 0x83, 0x05, 0x01, 0xFF]);
            out.push(op);
            match op {
                0x05 => out.extend(&r.next().to_le_bytes()[..2]),
                0x81 => { modrm(r, out, None, false); out.extend(&r.next().to_le_bytes()[..2]) }
                0x83 => { modrm(r, out, None, false); out.push(r.next() as u8) }
                0xFF => modrm(r, out, Some(r.0 as u8 & 1), false),
                _ => modrm(r, out, None, false),
            }
        }
        67..=71 => out.push(0x40 | r.below(16) as u8),
        72..=76 => out.push(0x50 | r.below(16) as u8),
        77..=79 => { out.push(r.pick(&[0x05, 0x25, 0x2D, 0x3D, 0x0D, 0xA9, 0x68, 0xB8])); out.extend(imm32(r)) }
        80..=81 => { out.push(r.pick(&[0x3C, 0xA8, 0x6A, 0x04, 0xB1, 0xB6])); out.push(r.next() as u8) }
        82..=84 => {
            let op = r.pick(&[0xF6, 0xF7]);
            let g = r.pick(&[0, 0, 2, 3, 4, 5]);
            out.push(op);
            let f = r.below(3) != 0;
            modrm(r, out, Some(g), f);
            if g == 0 { if op == 0xF6 { out.push(r.next() as u8) } else { out.extend(imm32(r)) } }
        }
        85..=86 => { out.push(0xC7); modrm(r, out, Some(0), false); out.extend(imm32(r)) }
        87..=93 => { out.push(0x70 | r.below(16) as u8); out.push(r.below(40) as u8) }
        94..=95 => { out.push(0x0F); out.push(0x80 | r.below(16) as u8); out.extend((r.below(6000) as i32 - 3000).to_le_bytes()) }
        96 => { out.push(r.pick(&[0xE8, 0xE9])); out.extend((r.below(6000) as i32 - 3000).to_le_bytes()) }
        97 => { out.push(0xEB); out.push(r.below(30) as u8) }
        98 if r.below(3) == 0 => {
            // REP STOSD / MOVSD, mostly forward, over RAM, the framebuffer, code, and their ends.
            for reg in [0xB9u8, 0xBE, 0xBF] {
                let v = match (reg, r.below(8)) {
                    (0xB9, 0) => r.below(3000),
                    (0xB9, _) => r.below(40),
                    (_, 0) => LFB_BASE + r.below(LFB as u32),
                    (_, 1) => LFB_BASE + LFB as u32 - r.below(200),
                    (_, 2) => CODE + r.below(CODE_LEN),
                    (_, 3) => 0x10_0000 + EXT as u32 - r.below(200),
                    (_, 4) => r.below(CONV as u32),
                    _ => DATA + r.below(0x8000),
                };
                out.push(reg);
                out.extend(v.to_le_bytes());
            }
            if r.below(8) == 0 { out.push(0xFD) }
            out.extend([0xF3, r.pick(&[0xAB, 0xA5, 0xAA, 0xA4])]);
            out.push(0xFC);
        }
        98 => out.push(r.pick(&[0x90, 0x99, 0x98, 0xC3, 0x9C, 0x9E, 0xF5, 0xF9])),
        _ => { out.push(0xFF); modrm(r, out, Some(r.0 as u8 % 3 * 2 % 7), false) }
    }
}

fn desc(bus: &mut RamBus, idx: u32, access: u8) {
    bus.put32(0x1000 + idx * 8, 0x0000_FFFF);
    bus.put32(0x1004 + idx * 8, 0x00CF_0000 | (access as u32) << 8);
}

fn setup(seed: u64, paging: bool, user: bool, shift: usize) -> (Cpu, RamBus) {
    let mut r = Rng(seed);
    let mut bus = RamBus::new(shift);
    for a in (DATA..DATA + 0x8000).step_by(4) {
        let v = r.next();
        bus.put32(a, v);
    }
    let mut code = Vec::new();
    while code.len() < CODE_LEN as usize {
        insn(&mut r, &mut code);
    }
    bus.put(CODE, &code[..CODE_LEN as usize]);
    for (i, a) in [0u8, 0x9A, 0x92, 0xFA, 0xF2].iter().enumerate() {
        desc(&mut bus, i as u32, *a);
    }
    // TSS32 at 0x3000 with SS0:ESP0.
    bus.put32(0x1028, 0x3000_0067);
    bus.put32(0x102C, 0x0000_8900);
    bus.put32(0x3004, 0x13_8000);
    bus.put32(0x3008, 0x10);
    // Every vector resumes at a random, seed-fixed code address with a fresh stack.
    let resume = CODE + r.below(CODE_LEN / 2);
    let mut h = vec![0xBC]; // mov esp, imm32
    h.extend((DATA + 0x4000).to_le_bytes());
    h.push(0xB9);
    h.extend((DATA + 0x1000).to_le_bytes());
    h.push(0xE9);
    h.extend(resume.wrapping_sub(HANDLER + h.len() as u32 + 4).to_le_bytes());
    bus.put(HANDLER, &h);
    for v in 0..256u32 {
        bus.put32(0x2000 + v * 8, 0x0008_0000 | (HANDLER & 0xFFFF));
        bus.put32(0x2004 + v * 8, (HANDLER & 0xFFFF_0000) | 0x8E00);
    }
    let mut cpu = Cpu::new();
    cpu.gdtr.base = 0x1000;
    cpu.gdtr.limit = 0x2F;
    cpu.idtr.base = 0x2000;
    cpu.idtr.limit = 0x7FF;
    cpu.cr[0] |= 1;
    i386::pm::load_seg(&mut cpu, &mut bus, CS, 0x08).unwrap();
    for s in [DS, ES, SS, FS, GS] {
        i386::pm::load_seg(&mut cpu, &mut bus, s, 0x10).unwrap();
    }
    i386::pm::load_tr(&mut cpu, &mut bus, 0x28).unwrap();
    if paging {
        // Identity map 4 MB at 0x60000; data pages get random permissions.
        bus.put32(0x5_0000, 0x6_0007);
        for i in 0..1024u32 {
            let mut f = 7;
            if (DATA >> 12..(DATA >> 12) + 8).contains(&i) {
                f = [7u32, 7, 7, 7, 5, 3, 0, 0x67][r.below(8) as usize];
            }
            bus.put32(0x6_0000 + i * 4, i << 12 | f);
        }
        cpu.cr[3] = 0x5_0000;
        cpu.cr[0] |= 0x8000_0000 | if r.below(2) == 0 { 0x1_0000 } else { 0 };
    }
    if user {
        cpu.segs[CS].selector = 0x1B;
        cpu.segs[SS].selector = 0x23;
        cpu.cpl = 3;
    }
    for i in 0..8 {
        cpu.regs[i] = match r.below(4) {
            0 => r.next(),
            1 => r.below(64),
            _ => DATA + r.below(0x8000),
        };
    }
    cpu.regs[ESP] = DATA + 0x4000 + r.below(16);
    cpu.set_eflags(r.next() & 0x8D5);
    cpu.eip = CODE + r.below(64);
    (cpu, bus)
}

fn compare(seed: u64, paging: bool, user: bool) -> u64 {
    let shift = if seed % 5 == 0 { 1 } else { 0 };
    let (mut a, mut ba) = setup(seed, paging, user, shift);
    let (mut b, mut bb) = setup(seed, paging, user, shift);
    b.fast_off = true;
    let mut r = Rng(seed ^ 0x9E37_79B9_7F4A_7C15);
    for step in 0..40 {
        let n = [1, 3, 17, 200, 3000][r.below(5) as usize] as u64;
        a.run(&mut ba, n);
        b.run(&mut bb, n);
        let ctx = format!("seed={seed} step={step} paging={paging} user={user}");
        assert_eq!(a.cycles, b.cycles, "{ctx} cycles");
        assert_eq!((a.eip, a.regs), (b.eip, b.regs), "{ctx}");
        assert_eq!(a.eflags, b.eflags, "{ctx} eflags");
        assert_eq!((a.segs, a.cr, a.cpl, a.halted, a.shutdown), (b.segs, b.cr, b.cpl, b.halted, b.shutdown), "{ctx}");
        assert!(ba.ext == bb.ext && ba.conv == bb.conv && ba.lfb == bb.lfb, "{ctx} memory");
        if a.halted {
            break;
        }
    }
    a.cycles
}

/// Re-run a failing seed one instruction at a time and name the first one that differs.
fn locate(seed: u64, paging: bool, user: bool) -> String {
    let shift = if seed % 5 == 0 { 1 } else { 0 };
    let (mut a, mut ba) = setup(seed, paging, user, shift);
    let (mut b, mut bb) = setup(seed, paging, user, shift);
    b.fast_off = true;
    for _ in 0..200_000 {
        let (eip, regs, fl) = (a.eip, a.regs, a.eflags);
        let code: Vec<u8> = (0..12).map(|i| ba.read_u8(eip.wrapping_add(i))).collect();
        a.run(&mut ba, 1);
        b.run(&mut bb, 1);
        if (a.cycles, a.eip, a.regs, a.eflags) != (b.cycles, b.eip, b.regs, b.eflags)
            || ba.ext != bb.ext || ba.conv != bb.conv || ba.lfb != bb.lfb
        {
            return format!(
                "seed={seed} {eip:08X}: {code:02X?} regs={regs:X?} fl={fl:X}\n fast: eip={:X} {:X?} fl={:X} cyc={}\n gen:  eip={:X} {:X?} fl={:X} cyc={}",
                a.eip, a.regs, a.eflags, a.cycles, b.eip, b.regs, b.eflags, b.cycles
            );
        }
    }
    format!("seed={seed}: only differs in longer runs")
}

fn sweep(first: u64, paging: bool, user: bool) {
    let env = |k: &str, d: u64| std::env::var(k).ok().and_then(|s| s.parse().ok()).unwrap_or(d);
    let (n, first) = (env("FAST_DIFF_N", 200), first + env("FAST_DIFF_FROM", 0));
    let total: u64 = (first..first + n)
        .map(|s| {
            let seed = s * 0x1_0001 + 7;
            std::panic::catch_unwind(|| compare(seed, paging, user))
                .unwrap_or_else(|_| panic!("{}", locate(seed, paging, user)))
        })
        .sum();
    assert!(total > n * 1000, "programs stopped too early: {total}");
}

#[test]
fn fast_matches_general_flat() {
    sweep(1, false, false);
}

#[test]
fn fast_matches_general_paging_supervisor() {
    sweep(100_000, true, false);
}

#[test]
fn fast_matches_general_paging_user() {
    sweep(200_000, true, true);
}
