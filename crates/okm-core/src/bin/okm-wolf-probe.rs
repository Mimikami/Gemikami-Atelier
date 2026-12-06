use okm_core::wolf_signatures::probe_wolf_executable;
use std::env;
use std::fs;
use std::mem::size_of;
use std::path::PathBuf;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows_sys::Win32::System::Memory::{
    VirtualQueryEx, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_EXECUTE_READWRITE, PAGE_READWRITE,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_INFORMATION, PROCESS_VM_READ,
};

fn print_usage() {
    println!(
        "okm-wolf-probe - Clean-room WOLF RPG executable & live memory probe\n\n\
         USAGE:\n\
           okm-wolf-probe inspect <exe_path> [--signatures <dir>] [--json]\n\
           okm-wolf-probe scan-mem <pid> <value_i32> [--from <path>] [--out <path>] [--limit <n>]\n\
           okm-wolf-probe --help"
    );
}

fn default_signatures_dir() -> PathBuf {
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            let cand = dir.join("signatures").join("wolf");
            if cand.is_dir() {
                return cand;
            }
        }
    }
    let local = PathBuf::from("signatures").join("wolf");
    if local.is_dir() {
        return local;
    }
    PathBuf::from("../signatures/wolf")
}

fn run_inspect(args: &[String]) -> Result<(), String> {
    if args.is_empty() {
        return Err("missing <exe_path>".into());
    }
    let exe_path = PathBuf::from(&args[0]);
    let mut sig_dir = default_signatures_dir();
    let mut as_json = false;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--signatures" => {
                i += 1;
                let dir = args.get(i).ok_or("missing value for --signatures")?;
                sig_dir = PathBuf::from(dir);
            }
            "--json" => as_json = true,
            other => return Err(format!("unknown option: {other}")),
        }
        i += 1;
    }

    let report = probe_wolf_executable(&exe_path, &sig_dir).map_err(|e| e.to_string())?;
    if as_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
        );
    } else {
        println!("Executable : {}", report.exe_path);
        println!("SHA-256    : {}", report.sha256);
        println!("Arch       : {:?}", report.arch);
        println!("Timestamp  : {}", report.pe_timestamp_hex);
        println!("Packer     : {:?}", report.packer);
        println!(
            "Hints      : {}",
            if report.version_hints.is_empty() {
                "-".to_string()
            } else {
                report.version_hints.join(" | ")
            }
        );
        println!(
            "Matched    : {}",
            report.matched_signature.as_deref().unwrap_or("none")
        );
        for hit in &report.pattern_hits {
            let op = hit
                .resolved_operand
                .map(|v| format!("0x{v:X}"))
                .unwrap_or_else(|| "-".into());
            println!(
                "  - {} @ file+0x{:X} ({}, operand={})",
                hit.name, hit.file_offset, hit.kind, op
            );
        }
        if let Some(tmpl) = &report.suggested_template_json {
            println!("\nSuggested signature template:\n{tmpl}");
        }
    }
    Ok(())
}

fn parse_hex_addr(s: &str) -> Option<usize> {
    let trimmed = s.trim();
    let hex_str = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    usize::from_str_radix(hex_str, 16).ok()
}

fn run_scan_mem(args: &[String]) -> Result<(), String> {
    if args.len() < 2 {
        return Err("usage: scan-mem <pid> <value_i32> [--from <path>] [--out <path>] [--limit <n>]".into());
    }
    let pid: u32 = args[0].parse().map_err(|_| "invalid <pid>")?;
    let target_val: i32 = args[1].parse().map_err(|_| "invalid <value_i32>")?;
    let mut from_path: Option<PathBuf> = None;
    let mut out_path: Option<PathBuf> = None;
    let mut limit: usize = 50;

    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--from" => {
                i += 1;
                from_path = Some(PathBuf::from(args.get(i).ok_or("missing --from path")?));
            }
            "--out" => {
                i += 1;
                out_path = Some(PathBuf::from(args.get(i).ok_or("missing --out path")?));
            }
            "--limit" => {
                i += 1;
                limit = args
                    .get(i)
                    .ok_or("missing --limit value")?
                    .parse()
                    .map_err(|_| "invalid --limit")?;
            }
            other => return Err(format!("unknown option: {other}")),
        }
        i += 1;
    }

    let handle: HANDLE =
        unsafe { OpenProcess(PROCESS_VM_READ | PROCESS_QUERY_INFORMATION, 0, pid) };
    if handle.is_null() {
        return Err(format!(
            "OpenProcess({pid}) failed (err={})",
            std::io::Error::last_os_error()
        ));
    }

    let mut matches: Vec<usize> = Vec::new();

    if let Some(from_file) = from_path {
        let raw = fs::read_to_string(&from_file).map_err(|e| e.to_string())?;
        for line in raw.lines() {
            if let Some(addr) = parse_hex_addr(line) {
                let mut buf = [0u8; 4];
                let mut read = 0usize;
                let ok = unsafe {
                    ReadProcessMemory(
                        handle,
                        addr as *const _,
                        buf.as_mut_ptr() as *mut _,
                        4,
                        &mut read,
                    )
                };
                if ok != 0 && read == 4 && i32::from_le_bytes(buf) == target_val {
                    matches.push(addr);
                }
            }
        }
    } else {
        let mut addr: usize = 0;
        let mut mbi: MEMORY_BASIC_INFORMATION = unsafe { std::mem::zeroed() };
        while unsafe {
            VirtualQueryEx(
                handle,
                addr as *const _,
                &mut mbi,
                size_of::<MEMORY_BASIC_INFORMATION>(),
            )
        } != 0
        {
            let region_size = mbi.RegionSize;
            let writable = mbi.Protect == PAGE_READWRITE || mbi.Protect == PAGE_EXECUTE_READWRITE;
            if mbi.State == MEM_COMMIT && writable && region_size >= 4 && region_size <= 64 * 1024 * 1024 {
                let mut buf = vec![0u8; region_size];
                let mut read = 0usize;
                let ok = unsafe {
                    ReadProcessMemory(
                        handle,
                        mbi.BaseAddress,
                        buf.as_mut_ptr() as *mut _,
                        region_size,
                        &mut read,
                    )
                };
                if ok != 0 && read >= 4 {
                    let base = mbi.BaseAddress as usize;
                    let mut off = 0usize;
                    while off + 4 <= read {
                        let v = i32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]);
                        if v == target_val {
                            matches.push(base + off);
                        }
                        off += 4;
                    }
                }
            }
            let next = (mbi.BaseAddress as usize).saturating_add(region_size);
            if next <= addr {
                break;
            }
            addr = next;
        }
    }

    println!("Total matches for {target_val}: {}", matches.len());
    for &addr in matches.iter().take(limit) {
        let mut neighbors = [0u8; 16];
        let mut read = 0usize;
        let ok = unsafe {
            ReadProcessMemory(
                handle,
                addr as *const _,
                neighbors.as_mut_ptr() as *mut _,
                16,
                &mut read,
            )
        };
        if ok != 0 && read >= 16 {
            let n0 = i32::from_le_bytes([neighbors[0], neighbors[1], neighbors[2], neighbors[3]]);
            let n1 = i32::from_le_bytes([neighbors[4], neighbors[5], neighbors[6], neighbors[7]]);
            let n2 = i32::from_le_bytes([neighbors[8], neighbors[9], neighbors[10], neighbors[11]]);
            let n3 = i32::from_le_bytes([neighbors[12], neighbors[13], neighbors[14], neighbors[15]]);
            println!("  0x{addr:08X} : [{n0}, {n1}, {n2}, {n3}]");
        } else {
            println!("  0x{addr:08X}");
        }
    }

    unsafe {
        CloseHandle(handle);
    }

    if let Some(out_file) = out_path {
        let content: String = matches.iter().map(|a| format!("0x{a:08X}\n")).collect();
        fs::write(&out_file, content).map_err(|e| e.to_string())?;
        println!("Saved {} candidate addresses to {}", matches.len(), out_file.display());
    }

    Ok(())
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || args[0] == "--help" || args[0] == "-h" {
        print_usage();
        return;
    }

    let res = match args[0].as_str() {
        "inspect" => run_inspect(&args[1..]),
        "scan-mem" => run_scan_mem(&args[1..]),
        other => Err(format!("unknown subcommand: {other}")),
    };

    if let Err(err) = res {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}
