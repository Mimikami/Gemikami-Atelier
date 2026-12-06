use okm_injector::{
    attach_pid, inspect_proxy, launch_oep_suspended, list_running_processes, uninstall_proxy,
};
use okm_protocol::BootConfig;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn read_boot_file(path: &str) -> BootConfig {
    let raw = std::fs::read_to_string(path).unwrap_or_else(|e| {
        eprintln!("failed to read boot config {path}: {e}");
        std::process::exit(1);
    });
    serde_json::from_str(&raw).unwrap_or_else(|e| {
        eprintln!("invalid boot config JSON: {e}");
        std::process::exit(1);
    })
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let Some(cmd) = args.get(1).map(String::as_str) else {
        eprintln!("Usage: okm-injector <list-procs|oep|pid|proxy-inspect|proxy-uninstall> [args...]");
        std::process::exit(2);
    };

    match cmd {
        "list-procs" => match list_running_processes() {
            Ok(procs) => println!("{}", serde_json::to_string_pretty(&procs).unwrap()),
            Err(e) => {
                eprintln!("{e}");
                std::process::exit(1);
            }
        },
        "oep" => {
            if args.len() < 6 {
                eprintln!("Usage: okm-injector oep <exe_path> <work_dir> <boot_json_file> <hook_dll_or_NONE> [extra_args...]");
                std::process::exit(2);
            }
            let exe_path = Path::new(&args[2]);
            let work_dir = Path::new(&args[3]);
            let boot_cfg = read_boot_file(&args[4]);
            let hook_opt = if args[5] == "NONE" {
                None
            } else {
                Some(Path::new(&args[5]))
            };
            let extra_args: Vec<String> = args[6..].to_vec();

            match launch_oep_suspended(exe_path, work_dir, &extra_args, &boot_cfg, hook_opt) {
                Ok(launched) => {
                    println!("{{\"pid\":{}}}", launched.pid);
                    let _ = std::io::stdout().flush();
                    // Hold BootConfigMapping alive briefly so the injected DLL can read it
                    std::thread::sleep(Duration::from_millis(5000));
                }
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        "pid" => {
            if args.len() < 5 {
                eprintln!("Usage: okm-injector pid <pid> <boot_json_file> <hook_dll>");
                std::process::exit(2);
            }
            let pid: u32 = args[2].parse().unwrap_or_else(|_| {
                eprintln!("invalid pid: {}", args[2]);
                std::process::exit(2);
            });
            let boot_cfg = read_boot_file(&args[3]);
            let hook_dll = Path::new(&args[4]);

            match attach_pid(pid, &boot_cfg, hook_dll) {
                Ok(_mapping) => {
                    println!("{{\"pid\":{pid},\"attached\":true}}");
                    let _ = std::io::stdout().flush();
                    std::thread::sleep(Duration::from_millis(5000));
                }
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        "proxy-inspect" => {
            let dir = PathBuf::from(args.get(2).expect("missing game_dir"));
            match inspect_proxy(&dir) {
                Ok(st) => println!("{}", serde_json::to_string_pretty(&st).unwrap()),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        "proxy-uninstall" => {
            let dir = PathBuf::from(args.get(2).expect("missing game_dir"));
            match uninstall_proxy(&dir) {
                Ok(removed) => println!("{{\"removed\":{removed}}}"),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        other => {
            eprintln!("Unknown subcommand: {other}");
            std::process::exit(2);
        }
    }
}
