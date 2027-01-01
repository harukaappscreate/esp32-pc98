//! Headless PC frontend for `esp32-pc98` (Step 4: FDD + HLE BIOS + FreeDOS(98) + WAV + PNG).
//!
//! Copyright (c) 2026 haruka_apps. MIT License.

mod png;
mod wav;

use pc98_core::beep::SAMPLE_RATE;
use pc98_core::bios::build_hle_bios_rom;
use pc98_core::bus::DEFAULT_RAM_SIZE;
use pc98_core::render::{
    render_line, render_line_half, scrape_text_lines, HALF_H, HALF_W, SCREEN_H, SCREEN_W,
};
use pc98_core::{FloppyDisk, IdeDisk, Machine};

#[inline(always)]
fn rgb565_to_rgb888(px: u16) -> [u8; 3] {
    let r5 = (px >> 11) & 0x1F;
    let g6 = (px >> 5) & 0x3F;
    let b5 = px & 0x1F;
    let r = (r5 << 3) | (r5 >> 2);
    let g = (g6 << 2) | (g6 >> 4);
    let b = (b5 << 3) | (b5 >> 2);
    [r as u8, g as u8, b as u8]
}

fn unescape_text(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut frames: u32 = 20;
    let mut demo = String::from("step3");
    let mut out_path = String::from("pc98_640x400.png");
    let mut out_320: Option<String> = None;
    let mut wav_path: Option<String> = None;
    let mut rom_path: Option<String> = None;
    let mut font_path: Option<String> = None;
    let mut fd_paths: [Option<String>; 2] = [None, None];
    let mut hdd_paths: [Option<String>; 2] = [None, None];
    let mut hdd_chs: Option<(u8, u8)> = None;
    let mut ext_mb: usize = 0;
    let mut keys: Vec<(u32, u8)> = Vec::new();
    let mut typed_schedule: Vec<(u32, char)> = Vec::new();
    let mut dump_text = false;
    let mut dump_regs = false;
    let mut trace_bios = false;
    let mut trace_io = false;
    let mut stop_on_halt = false;
    let mut progress_every: u32 = 0;
    let mut run_pipo = false;
    let mut do_profile = false;
    let mut profile_start: u32 = 0;
    let mut do_bench = false;
    let mut clock: u32 = 4; // ~2 MHz steps; 4 = the standard ~8 MHz

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--demo" if i + 1 < args.len() => {
                demo = args[i + 1].clone();
                i += 2;
            }
            "--frames" if i + 1 < args.len() => {
                frames = args[i + 1].parse().unwrap_or(20);
                i += 2;
            }
            "--out" if i + 1 < args.len() => {
                out_path = args[i + 1].clone();
                i += 2;
            }
            "--out-320" if i + 1 < args.len() => {
                out_320 = Some(args[i + 1].clone());
                i += 2;
            }
            "--wav" if i + 1 < args.len() => {
                wav_path = Some(args[i + 1].clone());
                i += 2;
            }
            "--fd0" if i + 1 < args.len() => {
                fd_paths[0] = Some(args[i + 1].clone());
                i += 2;
            }
            "--fd1" if i + 1 < args.len() => {
                fd_paths[1] = Some(args[i + 1].clone());
                i += 2;
            }
            "--hdd0" if i + 1 < args.len() => {
                hdd_paths[0] = Some(args[i + 1].clone());
                i += 2;
            }
            "--hdd1" if i + 1 < args.len() => {
                hdd_paths[1] = Some(args[i + 1].clone());
                i += 2;
            }
            "--hdd-chs" if i + 1 < args.len() => {
                if let Some((h_s, s_s)) = args[i + 1].split_once(':') {
                    if let (Ok(h), Ok(s)) = (h_s.parse::<u8>(), s_s.parse::<u8>()) {
                        hdd_chs = Some((h, s));
                    }
                }
                i += 2;
            }
            "--ext-mb" if i + 1 < args.len() => {
                ext_mb = args[i + 1].parse().unwrap_or(0);
                i += 2;
            }
            "--key" if i + 1 < args.len() => {
                if let Some((f_s, k_s)) = args[i + 1].split_once(':') {
                    if let (Ok(f), Ok(k)) = (f_s.parse::<u32>(), u8::from_str_radix(k_s, 16)) {
                        keys.push((f, k));
                    }
                }
                i += 2;
            }
            "--type" if i + 1 < args.len() => {
                if let Some((f_s, text_raw)) = args[i + 1].split_once(':') {
                    if let Ok(start_f) = f_s.parse::<u32>() {
                        let text = unescape_text(text_raw);
                        for (idx, ch) in text.chars().enumerate() {
                            typed_schedule.push((start_f + (idx as u32) * 10, ch));
                        }
                    }
                }
                i += 2;
            }
            "--dump-text" => {
                dump_text = true;
                i += 1;
            }
            "--dump-regs" => {
                dump_regs = true;
                i += 1;
            }
            "--trace-bios" => {
                trace_bios = true;
                i += 1;
            }
            "--trace-io" => {
                trace_io = true;
                i += 1;
            }
            "--stop-on-halt" => {
                stop_on_halt = true;
                i += 1;
            }
            "--progress" if i + 1 < args.len() => {
                progress_every = args[i + 1].parse().unwrap_or(0);
                i += 2;
            }
            "--pipo" => {
                run_pipo = true;
                i += 1;
            }
            "--profile" => {
                do_profile = true;
                i += 1;
            }
            "--profile-start" if i + 1 < args.len() => {
                profile_start = args[i + 1].parse().unwrap_or(0);
                do_profile = true;
                i += 2;
            }
            "--bench" => {
                do_bench = true;
                i += 1;
            }
            "--clock" if i + 1 < args.len() => {
                clock = args[i + 1].parse().unwrap_or(4);
                i += 2;
            }
            "--rom" if i + 1 < args.len() => {
                rom_path = Some(args[i + 1].clone());
                i += 2;
            }
            "--font" if i + 1 < args.len() => {
                font_path = Some(args[i + 1].clone());
                i += 2;
            }
            other => {
                eprintln!("Unknown argument: {other}");
                std::process::exit(2);
            }
        }
    }

    let ext_bytes = ext_mb * 1024 * 1024;
    let mut machine = if let Some(path) = rom_path {
        let rom = std::fs::read(&path).unwrap_or_else(|e| {
            eprintln!("Failed to read ROM {path}: {e}");
            std::process::exit(1);
        });
        Machine::new_with_ext_ram(DEFAULT_RAM_SIZE, ext_bytes, rom)
    } else if fd_paths[0].is_some() || hdd_paths[0].is_some() || demo == "hle" {
        if ext_bytes > 0 {
            Machine::new_with_ext_ram(DEFAULT_RAM_SIZE, ext_bytes, build_hle_bios_rom())
        } else if hdd_paths[0].is_some() {
            Machine::new_386_5mb(build_hle_bios_rom())
        } else {
            Machine::new_hle_bios()
        }
    } else if demo == "step2" {
        Machine::new_hello_demo()
    } else if demo == "pegc" {
        Machine::new_pegc_demo()
    } else {
        Machine::new_step3_demo()
    };

    machine.bus.trace_io = trace_io;

    for (unit, maybe_path) in hdd_paths.iter().enumerate() {
        if let Some(path) = maybe_path {
            let bytes = std::fs::read(path).unwrap_or_else(|e| {
                eprintln!("Failed to read HDD{unit} {path}: {e}");
                std::process::exit(1);
            });
            let disk = if let Some((h, s)) = hdd_chs {
                IdeDisk::from_raw_chs(bytes, h, s)
            } else {
                IdeDisk::from_bytes(bytes)
            }
            .unwrap_or_else(|e| {
                eprintln!("Unsupported HDD image {path}: {e}");
                std::process::exit(1);
            });
            println!(
                "HDD{unit}: {} ({}C/{}H/{}S, {} sectors)",
                path,
                disk.geom.cylinders,
                disk.geom.heads,
                disk.geom.sectors_per_track,
                disk.geom.total_sectors
            );
            machine.insert_hdd(unit, disk);
        }
    }

    for (unit, maybe_path) in fd_paths.iter().enumerate() {
        if let Some(path) = maybe_path {
            let bytes = std::fs::read(path).unwrap_or_else(|e| {
                eprintln!("Failed to read FD{unit} {path}: {e}");
                std::process::exit(1);
            });
            let disk = FloppyDisk::from_bytes(bytes).unwrap_or_else(|e| {
                eprintln!("Unsupported floppy image {path}: {e}");
                std::process::exit(1);
            });
            println!(
                "FD{unit}: {} ({}C/{}H/{}S/{}B, DA/UA={:02X})",
                path,
                disk.geom.cylinders,
                disk.geom.heads,
                disk.geom.sectors_per_track,
                disk.geom.sector_size,
                disk.geom.default_daua | unit as u8
            );
            machine.insert_floppy(unit, disk);
        }
    }

    if let Some(path) = font_path {
        let font = std::fs::read(&path).unwrap_or_else(|e| {
            eprintln!("Failed to read font {path}: {e}");
            std::process::exit(1);
        });
        machine.bus.font.load_external(font);
    }

    if run_pipo {
        machine.run_pipo_post(|_| {});
    }

    let mut prof_start_cycles = 0u64;
    let mut prof_start_wall: Option<std::time::Instant> = None;
    let mut prof_active = false;
    let mut prof_frames = 0u32;

    let bench_start = if do_bench {
        Some((std::time::Instant::now(), machine.cpu.cycles))
    } else {
        None
    };

    let mut ran_frames = 0u32;
    for f in 0..frames {
        if do_profile && f == profile_start {
            machine.cpu.prof.reset();
            machine.bus.prof.reset();
            machine.cpu.prof.enabled = true;
            machine.bus.prof.enabled = true;
            prof_start_cycles = machine.cpu.cycles;
            prof_start_wall = Some(std::time::Instant::now());
            prof_active = true;
        }
        for &(kf, code) in &keys {
            if kf == f {
                machine.key(code, true);
            }
        }
        for &(tf, ch) in &typed_schedule {
            if tf == f {
                machine.type_ascii(ch);
            }
        }
        machine.set_clock_steps(clock);
        machine.run_frame();
        if prof_active {
            prof_frames += 1;
        }
        ran_frames = f + 1;
        if progress_every > 0 && (ran_frames % progress_every == 0) {
            eprintln!(
                "[frame {ran_frames}] CS:EIP={:04X}:{:08X} CR0={:08X} CPL={} IF={} halted={} cycles={}",
                machine.cpu.segs[i386::CS].selector,
                machine.cpu.eip,
                machine.cpu.cr[0],
                machine.cpu.cpl,
                (machine.cpu.eflags >> 9) & 1,
                machine.cpu.halted,
                machine.cpu.cycles
            );
        }
        if stop_on_halt && machine.cpu.halted && !machine.cpu.flag(i386::FLAG_IF) {
            eprintln!("Stopped on CLI;HLT at frame {ran_frames}");
            break;
        }
    }

    if let Some((t0, c0)) = bench_start {
        let wall_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let cyc = machine.cpu.cycles.saturating_sub(c0);
        let eff_mhz = if wall_ms > 0.0 {
            (cyc as f64) / (wall_ms * 1000.0)
        } else {
            0.0
        };
        println!("--- BENCH ({ran_frames} frames) --- wall={wall_ms:.2} ms | cycles={cyc} ({eff_mhz:.2} MHz)");
    }

    if prof_active {
        let wall_ms = prof_start_wall
            .map(|t| t.elapsed().as_secs_f64() * 1000.0)
            .unwrap_or(0.0);
        let cyc = machine.cpu.cycles.saturating_sub(prof_start_cycles);
        let cp = &machine.cpu.prof;
        let bp = &machine.bus.prof;
        let active_cyc = cyc.saturating_sub(cp.halted_cycles);
        let eff_mhz = if wall_ms > 0.0 {
            (cyc as f64) / (wall_ms * 1000.0)
        } else {
            0.0
        };
        let cpi_all = if cp.insns > 0 { cyc as f64 / cp.insns as f64 } else { 0.0 };
        let cpi_act = if cp.insns > 0 { active_cyc as f64 / cp.insns as f64 } else { 0.0 };
        let halt_pct = if cyc > 0 { cp.halted_cycles as f64 * 100.0 / cyc as f64 } else { 0.0 };
        println!("--- PROFILE (frames {profile_start}..{}, {prof_frames} frames) ---", profile_start + prof_frames);
        println!(
            "  wall={wall_ms:.1} ms | cycles={cyc} ({eff_mhz:.2} MHz) | insns={} | cyc/insn={cpi_all:.2} (active {cpi_act:.2}) | halted={} ({halt_pct:.2}%) | faults={}",
            cp.insns, cp.halted_cycles, cp.faults
        );
        let tlb_tot = cp.tlb_hits + cp.tlb_misses;
        if tlb_tot > 0 {
            let hit_pct = cp.tlb_hits as f64 * 100.0 / tlb_tot as f64;
            println!(
                "  TLB: hits={} misses={} total={tlb_tot} (hit {hit_pct:.2}%)",
                cp.tlb_hits, cp.tlb_misses
            );
        } else {
            println!("  TLB: paging off (0 lookups)");
        }
        let mem_tot = bp.ext_ram + bp.conv_ram + bp.pegc_lfb + bp.tvram + bp.gvram + bp.rom + bp.other_mem;
        let pct = |n: u64, d: u64| if d > 0 { n as f64 * 100.0 / d as f64 } else { 0.0 };
        println!(
            "  MEM total={mem_tot}: ext_ram={} ({:.2}%) conv_ram={} ({:.2}%) pegc={} ({:.2}%) tvram={} ({:.2}%) gvram={} ({:.2}%) rom={} ({:.2}%) other={} ({:.2}%)",
            bp.ext_ram, pct(bp.ext_ram, mem_tot),
            bp.conv_ram, pct(bp.conv_ram, mem_tot),
            bp.pegc_lfb, pct(bp.pegc_lfb, mem_tot),
            bp.tvram, pct(bp.tvram, mem_tot),
            bp.gvram, pct(bp.gvram, mem_tot),
            bp.rom, pct(bp.rom, mem_tot),
            bp.other_mem, pct(bp.other_mem, mem_tot),
        );
        let w8 = bp.u8_r + bp.u8_w;
        let w16 = bp.u16_r + bp.u16_w;
        let w32 = bp.u32_r + bp.u32_w;
        println!(
            "  WIDTH: u8={w8} ({:.2}%, r={} w={}) | u16={w16} ({:.2}%, r={} w={}) | u32={w32} ({:.2}%, r={} w={})",
            pct(w8, mem_tot), bp.u8_r, bp.u8_w,
            pct(w16, mem_tot), bp.u16_r, bp.u16_w,
            pct(w32, mem_tot), bp.u32_r, bp.u32_w,
        );
        println!(
            "  BUS: io_r={} io_w={} poll_irq={} set_time={}",
            bp.io_r, bp.io_w, bp.poll_irq, bp.set_time
        );
        let mut ops: Vec<(usize, u64)> = cp.opcodes.iter().copied().enumerate().filter(|&(_, c)| c > 0).collect();
        ops.sort_by(|a, b| b.1.cmp(&a.1));
        print!("  TOP15 opcodes:");
        for (op, cnt) in ops.iter().take(15) {
            print!(" {:02X}:{}({:.1}%)", op, cnt, pct(*cnt, cp.insns));
        }
        println!();
        let mut ops0f: Vec<(usize, u64)> = cp.op0f.iter().copied().enumerate().filter(|&(_, c)| c > 0).collect();
        if !ops0f.is_empty() {
            ops0f.sort_by(|a, b| b.1.cmp(&a.1));
            print!("  TOP8 0F opcodes:");
            for (op, cnt) in ops0f.iter().take(8) {
                print!(" 0F{:02X}:{}({:.1}%)", op, cnt, pct(*cnt, cp.insns));
            }
            println!();
        }
    }

    if dump_regs {
        let c = &machine.cpu;
        let b = &machine.bus;
        println!(
            "--- REGS ({ran_frames} frames, cycles={}) ---",
            c.cycles
        );
        println!(
            "  CS:EIP={:04X}:{:08X} (base={:08X}, d={}) SS:ESP={:04X}:{:08X} DS={:04X} ES={:04X} CPL={}",
            c.segs[i386::CS].selector, c.eip, c.segs[i386::CS].base, c.segs[i386::CS].d_b as u8,
            c.segs[i386::SS].selector, c.esp(), c.segs[i386::DS].selector, c.segs[i386::ES].selector, c.cpl
        );
        println!(
            "  EAX={:08X} EBX={:08X} ECX={:08X} EDX={:08X} ESI={:08X} EDI={:08X} EBP={:08X}",
            c.eax(), c.ebx(), c.ecx(), c.edx(), c.esi(), c.edi(), c.ebp()
        );
        println!(
            "  EFLAGS={:08X} CR0={:08X} CR2={:08X} CR3={:08X} halted={} A20={}",
            c.eflags, c.cr[0], c.cr[2], c.cr[3], c.halted, b.a20_enabled
        );
        println!(
            "  PIC M(IMR={:02X} IRR={:02X} ISR={:02X} base={:02X}) S(IMR={:02X} IRR={:02X} ISR={:02X} base={:02X})",
            b.pic.master.imr, b.pic.master.irr, b.pic.master.isr, b.pic.master.vector_base,
            b.pic.slave.imr, b.pic.slave.irr, b.pic.slave.isr, b.pic.slave.vector_base
        );
    }

    if dump_text {
        println!("--- TVRAM ({ran_frames} frames, CS:EIP={:04X}:{:08X}, halted={}) ---",
            machine.cpu.segs[i386::CS].selector,
            machine.cpu.eip,
            machine.cpu.halted
        );
        for (r, line) in scrape_text_lines(&machine.bus).iter().enumerate() {
            let trimmed = line.trim_end();
            if !trimmed.is_empty() {
                println!("{r:02}: {trimmed}");
            }
        }
    }

    if trace_bios && !machine.bus.bios_trace.is_empty() {
        println!(
            "--- Unhandled BIOS calls (CS:EIP={:04X}:{:08X}) ---",
            machine.cpu.segs[i386::CS].selector,
            machine.cpu.eip
        );
        for &(vec, ax) in &machine.bus.bios_trace {
            println!("  INT {vec:02X}h AX={ax:04X}");
        }
    }

    if trace_io && !machine.bus.io_trace.is_empty() {
        println!("--- Unhandled I/O ports ---");
        for &(port, is_write) in &machine.bus.io_trace {
            println!("  {} port 0x{port:04X}", if is_write { "OUT" } else { "IN " });
        }
    }

    if let Some(path) = wav_path {
        let audio = machine.drain_audio();
        wav::write_stereo_wav(&path, SAMPLE_RATE, &audio).unwrap_or_else(|e| {
            eprintln!("Failed to write WAV {path}: {e}");
            std::process::exit(1);
        });
        println!("Wrote {path} ({} stereo samples @ {SAMPLE_RATE} Hz)", audio.len() / 2);
    }

    let mut rgb = vec![0u8; (SCREEN_W * SCREEN_H * 3) as usize];
    let mut line = [0u16; SCREEN_W as usize];
    for y in 0..SCREEN_H {
        render_line(&machine.bus, y, &mut line);
        let row_off = (y * SCREEN_W * 3) as usize;
        for x in 0..SCREEN_W as usize {
            let c = rgb565_to_rgb888(line[x]);
            rgb[row_off + x * 3] = c[0];
            rgb[row_off + x * 3 + 1] = c[1];
            rgb[row_off + x * 3 + 2] = c[2];
        }
    }
    png::write_rgb(&out_path, SCREEN_W, SCREEN_H, &rgb).unwrap_or_else(|e| {
        eprintln!("Failed to write {out_path}: {e}");
        std::process::exit(1);
    });
    println!("Wrote {out_path} ({SCREEN_W}x{SCREEN_H}) after {frames} frames");

    if let Some(path320) = out_320 {
        let mut rgb320 = vec![0u8; (HALF_W * HALF_H * 3) as usize];
        let mut line320 = [0u16; HALF_W as usize];
        for y in 0..HALF_H {
            render_line_half(&machine.bus, y, &mut line320);
            let row_off = (y * HALF_W * 3) as usize;
            for x in 0..HALF_W as usize {
                let c = rgb565_to_rgb888(line320[x]);
                rgb320[row_off + x * 3] = c[0];
                rgb320[row_off + x * 3 + 1] = c[1];
                rgb320[row_off + x * 3 + 2] = c[2];
            }
        }
        png::write_rgb(&path320, HALF_W, HALF_H, &rgb320).unwrap_or_else(|e| {
            eprintln!("Failed to write {path320}: {e}");
            std::process::exit(1);
        });
        println!("Wrote {path320} ({HALF_W}x{HALF_H})");
    }
}
