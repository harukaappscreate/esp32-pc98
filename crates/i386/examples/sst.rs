//! SingleStepTests/80386 MOO v1 test runner (zero external dependencies).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.
//!
//! Usage:
//!   cargo run --release -p i386 --example sst -- <dir-or-file> [filter] [-v N]
//!
//! Supports `.MOO` and `.MOO.gz` files (`.gz` decompressed via `gzip -dc`).

use i386::{Bus, Cpu, CS, DS, EAX, EBP, EBX, ECX, EDI, EDX, ES, ESI, ESP, FS, GS, SS};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

const REG_COUNT: usize = 20;
const REG_NAMES: [&str; REG_COUNT] = [
    "cr0", "cr3", "eax", "ebx", "ecx", "edx", "esi", "edi", "ebp", "esp", "cs", "ds", "es", "fs",
    "gs", "ss", "eip", "eflags", "dr6", "dr7",
];

struct SparseBus {
    mem: BTreeMap<u32, u8>,
}

impl SparseBus {
    fn new() -> Self {
        Self { mem: BTreeMap::new() }
    }
}

impl Bus for SparseBus {
    fn read_u8(&mut self, addr: u32) -> u8 {
        self.mem.get(&addr).copied().unwrap_or(0)
    }
    fn write_u8(&mut self, addr: u32, val: u8) {
        self.mem.insert(addr, val);
    }
}

#[derive(Clone, Default)]
struct RegState {
    mask: u32,
    vals: [u32; REG_COUNT],
}

#[derive(Clone, Default)]
struct Snapshot {
    regs: RegState,
    ram: Vec<(u32, u8)>,
}

struct MooTest {
    idx: u32,
    name: String,
    init: Snapshot,
    fin: Snapshot,
    mask: Option<RegState>,
}

struct Rd<'a> {
    b: &'a [u8],
    p: usize,
}

impl<'a> Rd<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, p: 0 }
    }
    fn remaining(&self) -> usize {
        self.b.len().saturating_sub(self.p)
    }
    fn tag(&mut self) -> [u8; 4] {
        let t = [self.b[self.p], self.b[self.p + 1], self.b[self.p + 2], self.b[self.p + 3]];
        self.p += 4;
        t
    }
    fn u32(&mut self) -> u32 {
        let v = u32::from_le_bytes(self.b[self.p..self.p + 4].try_into().unwrap());
        self.p += 4;
        v
    }
    fn u8(&mut self) -> u8 {
        let v = self.b[self.p];
        self.p += 1;
        v
    }
    fn slice(&mut self, n: usize) -> &'a [u8] {
        let s = &self.b[self.p..self.p + n];
        self.p += n;
        s
    }
}

fn parse_rg32(data: &[u8]) -> RegState {
    let mut r = Rd::new(data);
    let mask = r.u32();
    let mut vals = [0u32; REG_COUNT];
    for bit in 0..REG_COUNT {
        if (mask & (1 << bit)) != 0 && r.remaining() >= 4 {
            vals[bit] = r.u32();
        }
    }
    RegState { mask, vals }
}

fn parse_ram(data: &[u8]) -> Vec<(u32, u8)> {
    let mut r = Rd::new(data);
    let count = r.u32() as usize;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        if r.remaining() < 5 {
            break;
        }
        let addr = r.u32();
        let val = r.u8();
        out.push((addr, val));
    }
    out
}

fn parse_snapshot(data: &[u8]) -> Snapshot {
    let mut r = Rd::new(data);
    let mut snap = Snapshot::default();
    while r.remaining() >= 8 {
        let tag = r.tag();
        let len = r.u32() as usize;
        if r.remaining() < len {
            break;
        }
        let payload = r.slice(len);
        match &tag {
            b"RG32" | b"REGS" => snap.regs = parse_rg32(payload),
            b"RAM " => snap.ram = parse_ram(payload),
            _ => {}
        }
    }
    snap
}

fn parse_test(data: &[u8]) -> MooTest {
    let mut r = Rd::new(data);
    let idx = r.u32();
    let mut name = String::new();
    let mut init = Snapshot::default();
    let mut fin = Snapshot::default();
    let mut mask = None;

    while r.remaining() >= 8 {
        let tag = r.tag();
        let len = r.u32() as usize;
        if r.remaining() < len {
            break;
        }
        let payload = r.slice(len);
        match &tag {
            b"NAME" => {
                if payload.len() >= 4 {
                    let slen = u32::from_le_bytes(payload[0..4].try_into().unwrap()) as usize;
                    let end = (4 + slen).min(payload.len());
                    name = String::from_utf8_lossy(&payload[4..end]).into_owned();
                }
            }
            b"INIT" => init = parse_snapshot(payload),
            b"FINA" => fin = parse_snapshot(payload),
            b"RM32" => mask = Some(parse_rg32(payload)),
            _ => {}
        }
    }

    MooTest { idx, name, init, fin, mask }
}

fn read_moo_bytes(path: &Path) -> Result<Vec<u8>, String> {
    if path.extension().and_then(|s| s.to_str()) == Some("gz") {
        let out = Command::new("gzip")
            .args(["-dc"])
            .arg(path)
            .output()
            .map_err(|e| format!("failed to run gzip: {e}"))?;
        if !out.status.success() {
            return Err(format!("gzip -dc failed for {}", path.display()));
        }
        Ok(out.stdout)
    } else {
        std::fs::read(path).map_err(|e| format!("read error {}: {e}", path.display()))
    }
}

fn parse_moo(bytes: &[u8]) -> Result<Vec<MooTest>, String> {
    let mut r = Rd::new(bytes);
    if r.remaining() < 8 {
        return Err("file too short for MOO header".into());
    }
    let header_tag = r.tag();
    let header_len = r.u32() as usize;
    if &header_tag != b"MOO " || r.remaining() < header_len {
        return Err("invalid MOO header".into());
    }
    let mut hr = Rd::new(r.slice(header_len));
    let _major = hr.u8();
    let _minor = hr.u8();

    let mut tests = Vec::new();
    while r.remaining() >= 8 {
        let tag = r.tag();
        let len = r.u32() as usize;
        if r.remaining() < len {
            break;
        }
        let payload = r.slice(len);
        if &tag == b"TEST" {
            tests.push(parse_test(payload));
        }
    }
    Ok(tests)
}

fn load_cpu(cpu: &mut Cpu, regs: &RegState) {
    cpu.reset();
    for bit in 0..REG_COUNT {
        if (regs.mask & (1 << bit)) == 0 {
            continue;
        }
        let v = regs.vals[bit];
        match bit {
            0 => cpu.cr[0] = v,
            1 => cpu.cr[3] = v,
            2 => cpu.regs[EAX] = v,
            3 => cpu.regs[EBX] = v,
            4 => cpu.regs[ECX] = v,
            5 => cpu.regs[EDX] = v,
            6 => cpu.regs[ESI] = v,
            7 => cpu.regs[EDI] = v,
            8 => cpu.regs[EBP] = v,
            9 => cpu.regs[ESP] = v,
            10 => cpu.load_seg_real(CS, v as u16),
            11 => cpu.load_seg_real(DS, v as u16),
            12 => cpu.load_seg_real(ES, v as u16),
            13 => cpu.load_seg_real(FS, v as u16),
            14 => cpu.load_seg_real(GS, v as u16),
            15 => cpu.load_seg_real(SS, v as u16),
            16 => cpu.eip = v,
            17 => cpu.set_eflags(v),
            18 => cpu.dr[6] = v,
            19 => cpu.dr[7] = v,
            _ => {}
        }
    }
}

fn read_cpu_reg(cpu: &Cpu, bit: usize) -> u32 {
    match bit {
        0 => cpu.cr[0],
        1 => cpu.cr[3],
        2 => cpu.regs[EAX],
        3 => cpu.regs[EBX],
        4 => cpu.regs[ECX],
        5 => cpu.regs[EDX],
        6 => cpu.regs[ESI],
        7 => cpu.regs[EDI],
        8 => cpu.regs[EBP],
        9 => cpu.regs[ESP],
        10 => cpu.segs[CS].selector as u32,
        11 => cpu.segs[DS].selector as u32,
        12 => cpu.segs[ES].selector as u32,
        13 => cpu.segs[FS].selector as u32,
        14 => cpu.segs[GS].selector as u32,
        15 => cpu.segs[SS].selector as u32,
        16 => cpu.eip,
        17 => cpu.eflags,
        18 => cpu.dr[6],
        19 => cpu.dr[7],
        _ => 0,
    }
}

fn collect_files(path: &Path, filter: Option<&str>, out: &mut Vec<PathBuf>) {
    if path.is_file() {
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if filter.map_or(true, |f| name.contains(f)) {
            out.push(path.to_path_buf());
        }
        return;
    }
    if let Ok(entries) = std::fs::read_dir(path) {
        let mut sorted: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        sorted.sort();
        for p in sorted {
            if p.is_dir() {
                collect_files(&p, filter, out);
            } else {
                let s = p.to_string_lossy();
                if s.ends_with(".MOO") || s.ends_with(".moo") || s.ends_with(".MOO.gz") || s.ends_with(".moo.gz") {
                    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                    if filter.map_or(true, |f| name.contains(f)) {
                        out.push(p);
                    }
                }
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("Usage: cargo run --release -p i386 --example sst -- <dir-or-file> [filter] [-v N]");
        std::process::exit(2);
    }

    let target = PathBuf::from(&args[0]);
    let mut filter: Option<&str> = None;
    let mut verbose_limit: usize = 5;
    let mut i = 1;
    while i < args.len() {
        if args[i] == "-v" && i + 1 < args.len() {
            verbose_limit = args[i + 1].parse().unwrap_or(5);
            i += 2;
        } else {
            filter = Some(args[i].as_str());
            i += 1;
        }
    }

    let mut files = Vec::new();
    collect_files(&target, filter, &mut files);
    if files.is_empty() {
        eprintln!("No MOO files found at {}", target.display());
        std::process::exit(1);
    }

    let mut total_tests = 0usize;
    let mut passed_tests = 0usize;
    let mut printed_failures = 0usize;

    for file in &files {
        let bytes = match read_moo_bytes(file) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("SKIP {}: {e}", file.display());
                continue;
            }
        };
        let tests = match parse_moo(&bytes) {
            Ok(t) => t,
            Err(e) => {
                eprintln!("SKIP {}: {e}", file.display());
                continue;
            }
        };

        let mut file_pass = 0usize;
        for t in &tests {
            total_tests += 1;
            let mut cpu = Cpu::new();
            load_cpu(&mut cpu, &t.init.regs);
            let mut bus = SparseBus::new();
            for &(addr, val) in &t.init.ram {
                bus.mem.insert(addr, val);
            }
            cpu.step(&mut bus);

            let mut ok = true;
            let mut diffs = Vec::new();

            for bit in 0..REG_COUNT {
                if (t.fin.regs.mask & (1 << bit)) == 0 {
                    continue;
                }
                let expected = t.fin.regs.vals[bit];
                let actual = read_cpu_reg(&cpu, bit);
                let cmp_mask = t
                    .mask
                    .as_ref()
                    .and_then(|m| if (m.mask & (1 << bit)) != 0 { Some(m.vals[bit]) } else { None })
                    .unwrap_or(u32::MAX);
                if (actual & cmp_mask) != (expected & cmp_mask) {
                    ok = false;
                    diffs.push(format!(
                        "{}: got {:08X} want {:08X} (mask {:08X})",
                        REG_NAMES[bit], actual, expected, cmp_mask
                    ));
                }
            }

            for &(addr, expected) in &t.fin.ram {
                let actual = bus.read_u8(addr);
                if actual != expected {
                    ok = false;
                    diffs.push(format!("mem[{addr:08X}]: got {actual:02X} want {expected:02X}"));
                }
            }

            if ok {
                passed_tests += 1;
                file_pass += 1;
            } else if printed_failures < verbose_limit {
                printed_failures += 1;
                println!(
                    "FAIL {} #{} '{}': {}",
                    file.file_name().unwrap_or_default().to_string_lossy(),
                    t.idx,
                    t.name,
                    diffs.join(", ")
                );
            }
        }
        println!(
            "{}: {file_pass}/{}",
            file.file_name().unwrap_or_default().to_string_lossy(),
            tests.len()
        );
    }

    println!("Total: {passed_tests}/{total_tests} passed");
    if passed_tests != total_tests {
        std::process::exit(1);
    }
}
