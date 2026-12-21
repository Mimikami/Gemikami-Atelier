use crate::unpacker::carve::MkvAttachmentInfo;
use crate::unpacker::dictionary::UnpackSettings;
use crate::CoreError;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::time::{Duration, Instant};

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const WRONG_PW_MARKERS: &[&str] = &[
    "wrong password",
    "incorrect password",
    "password is incorrect",
    "data error in encrypted",
    "checksum error",
    "crc failed",
    "can not open encrypted archive",
    "cannot open encrypted archive",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineKind {
    SevenZip,
    UnRar,
    WinRar,
    Bsdtar,
    MkvExtract,
    BuiltinZip,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineInfo {
    pub id: String,
    pub name: String,
    pub kind: EngineKind,
    pub path: String,
    pub available: bool,
    pub source: String, // custom | bundled | system | path | builtin | missing
    pub download_url: String,
}

#[derive(Debug, Clone, Default)]
pub struct TechnicalEntry {
    pub path: String,
    pub size: u64,
    pub is_folder: bool,
    pub encrypted: bool,
    pub volume_index: Option<u32>,
}

fn find_in_path(exe_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()))
}

fn push_first_existing(
    out: &mut Vec<EngineInfo>,
    id: &str,
    name: &str,
    kind: EngineKind,
    download_url: &str,
    custom: &str,
    candidates: Vec<(PathBuf, &str)>,
    path_bin: Option<&str>,
) {
    let custom_trimmed = custom.trim();
    if !custom_trimmed.is_empty() {
        let cp = PathBuf::from(custom_trimmed);
        if cp.is_file() {
            out.push(EngineInfo {
                id: id.into(),
                name: name.into(),
                kind,
                path: cp.to_string_lossy().into_owned(),
                available: true,
                source: "custom".into(),
                download_url: download_url.into(),
            });
            return;
        }
    }
    for (p, src) in candidates {
        if p.is_file() {
            out.push(EngineInfo {
                id: id.into(),
                name: name.into(),
                kind,
                path: p.to_string_lossy().into_owned(),
                available: true,
                source: src.into(),
                download_url: download_url.into(),
            });
            return;
        }
    }
    if let Some(bin) = path_bin {
        if let Some(p) = find_in_path(bin) {
            out.push(EngineInfo {
                id: id.into(),
                name: name.into(),
                kind,
                path: p.to_string_lossy().into_owned(),
                available: true,
                source: "path".into(),
                download_url: download_url.into(),
            });
            return;
        }
    }
    out.push(EngineInfo {
        id: id.into(),
        name: name.into(),
        kind,
        path: String::new(),
        available: false,
        source: "missing".into(),
        download_url: download_url.into(),
    });
}

/// Discovers external engines in priority order: custom -> portable `tools/` -> system -> PATH,
/// plus the built-in pure-Rust ZIP fallback.
pub fn resolve_engines(settings: &UnpackSettings) -> Vec<EngineInfo> {
    let root = exe_dir();
    let mut out = Vec::new();

    // 7-Zip / 7-Zip-Zstandard
    let mut sz_candidates = Vec::new();
    if let Some(ref r) = root {
        sz_candidates.push((r.join("tools/7z-zstd/7z.exe"), "bundled"));
        sz_candidates.push((r.join("tools/7z/7z.exe"), "bundled"));
    }
    sz_candidates.push((PathBuf::from(r"C:\Program Files\7-Zip-Zstandard\7z.exe"), "system"));
    sz_candidates.push((PathBuf::from(r"C:\Program Files\7-Zip\7z.exe"), "system"));
    sz_candidates.push((PathBuf::from(r"C:\Program Files (x86)\7-Zip\7z.exe"), "system"));
    sz_candidates.push((PathBuf::from(r"C:\Program Files\7-Zip\7za.exe"), "system"));
    push_first_existing(
        &mut out,
        "7z",
        "7-Zip / 7-Zip ZSTD",
        EngineKind::SevenZip,
        "https://github.com/mcmilk/7-Zip-zstd/releases",
        &settings.custom_7z_path,
        sz_candidates,
        Some("7z.exe"),
    );

    // UnRAR
    let mut unrar_candidates = Vec::new();
    if let Some(ref r) = root {
        unrar_candidates.push((r.join("tools/UnRAR.exe"), "bundled"));
    }
    unrar_candidates.push((PathBuf::from(r"C:\Program Files\WinRAR\UnRAR.exe"), "system"));
    unrar_candidates.push((PathBuf::from(r"C:\Program Files (x86)\WinRAR\UnRAR.exe"), "system"));
    push_first_existing(
        &mut out,
        "unrar",
        "UnRAR",
        EngineKind::UnRar,
        "https://www.rarlab.com/rar_add.htm",
        &settings.custom_unrar_path,
        unrar_candidates,
        Some("UnRAR.exe"),
    );

    // WinRAR
    push_first_existing(
        &mut out,
        "winrar",
        "WinRAR",
        EngineKind::WinRar,
        "https://www.win-rar.com/download.html",
        &settings.custom_winrar_path,
        vec![
            (PathBuf::from(r"C:\Program Files\WinRAR\WinRAR.exe"), "system"),
            (PathBuf::from(r"C:\Program Files (x86)\WinRAR\WinRAR.exe"), "system"),
        ],
        Some("WinRAR.exe"),
    );

    // mkvextract
    let mut mkv_candidates = Vec::new();
    if let Some(ref r) = root {
        mkv_candidates.push((r.join("tools/mkvextract.exe"), "bundled"));
        mkv_candidates.push((r.join("tools/mkvtoolnix/mkvextract.exe"), "bundled"));
    }
    mkv_candidates.push((PathBuf::from(r"C:\Program Files\MKVToolNix\mkvextract.exe"), "system"));
    mkv_candidates.push((PathBuf::from(r"C:\Program Files (x86)\MKVToolNix\mkvextract.exe"), "system"));
    push_first_existing(
        &mut out,
        "mkvextract",
        "mkvextract (MKVToolNix)",
        EngineKind::MkvExtract,
        "https://mkvtoolnix.download/downloads.html",
        &settings.custom_mkvextract_path,
        mkv_candidates,
        Some("mkvextract.exe"),
    );

    // Windows bsdtar
    push_first_existing(
        &mut out,
        "bsdtar",
        "Windows bsdtar",
        EngineKind::Bsdtar,
        "",
        "",
        vec![(PathBuf::from(r"C:\Windows\System32\tar.exe"), "system")],
        Some("tar.exe"),
    );

    // Built-in pure-Rust ZIP engine (always available)
    out.push(EngineInfo {
        id: "builtin-zip".into(),
        name: "Built-in Rust ZIP (Store/Deflate/ZipCrypto/AES)".into(),
        kind: EngineKind::BuiltinZip,
        path: "(built-in)".into(),
        available: true,
        source: "builtin".into(),
        download_url: String::new(),
    });

    out
}

pub fn format_flag_for_kind(kind: &str) -> &'static str {
    match kind {
        "zip" | "zip_empty" | "zip_spanned" => "zip",
        "rar4" | "rar5" => "rar",
        "7z" => "7z",
        "gzip" => "gzip",
        "bzip2" => "bzip2",
        "xz" => "xz",
        "zstd" => "zstd",
        "cab" => "cab",
        "tar" => "tar",
        _ => "",
    }
}

/// Only force `-t<fmt>` when the file extension doesn't match the true format (carved/spoofed).
/// Never force `-t<fmt>` on split volumes (`.001`, `.part01.rar`, `.r00`, `.z01`) — causes 7z rc=2!
pub fn needs_forced_format(archive: &Path, kind: &str) -> bool {
    let fmt = format_flag_for_kind(kind);
    if fmt.is_empty() {
        return false;
    }
    if crate::unpacker::volumes::parse_volume_name(archive).is_some() {
        return false;
    }
    let ext = archive
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| format!(".{}", s.to_ascii_lowercase()))
        .unwrap_or_default();
    let allowed: &[&str] = match fmt {
        "zip" => &[".zip"],
        "rar" => &[".rar"],
        "7z" => &[".7z"],
        "gzip" => &[".gz", ".tgz"],
        "bzip2" => &[".bz2", ".tbz2"],
        "xz" => &[".xz", ".txz"],
        "zstd" => &[".zst", ".tzst"],
        "cab" => &[".cab"],
        "tar" => &[".tar"],
        _ => &[],
    };
    !allowed.contains(&ext.as_str())
}

pub fn line_has_wrong_password(line: &str) -> bool {
    let low = line.to_ascii_lowercase();
    WRONG_PW_MARKERS.iter().any(|m| low.contains(m))
}

pub fn parse_7z_percent(line: &str) -> Option<u8> {
    let bytes = line.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'%' && i > 0 {
            let mut start = i;
            while start > 0 && bytes[start - 1].is_ascii_digit() {
                start -= 1;
            }
            if start < i && (i - start) <= 3 {
                if let Ok(s) = std::str::from_utf8(&bytes[start..i]) {
                    if let Ok(pct) = s.parse::<u8>() {
                        if pct <= 100 {
                            return Some(pct);
                        }
                    }
                }
            }
        }
    }
    None
}

pub struct ProcessRunResult {
    pub exit_code: i32,
    pub output: String,
    pub aborted_wrong_pw: bool,
    pub cancelled: bool,
    pub timed_out: bool,
}

/// Runs an external engine process without console window, splitting output on BOTH `\r` and `\n`
/// so 7-Zip `-bsp1` progress updates stream smoothly. Supports abort on wrong password, cancel, and timeout.
pub fn run_engine_process<F>(
    exe: &str,
    args: &[String],
    cancel: &AtomicBool,
    timeout: Option<Duration>,
    abort_on_wrong_pw: bool,
    mut on_line: F,
) -> Result<ProcessRunResult, CoreError>
where
    F: FnMut(&str) -> bool,
{
    let mut cmd = Command::new(exe);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().map_err(|e| {
        CoreError::InvalidConfig(format!("failed to start engine '{exe}': {e}"))
    })?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (tx, rx) = std::sync::mpsc::channel::<String>();

    let tx_err = tx.clone();
    let t_err = stderr.map(|err| {
        std::thread::spawn(move || {
            let reader = BufReader::new(err);
            for line in reader.lines().flatten() {
                let _ = tx_err.send(line);
            }
        })
    });

    let t_out = stdout.map(|out| {
        std::thread::spawn(move || {
            let mut reader = BufReader::new(out);
            let mut buf = [0u8; 4096];
            let mut pending = Vec::new();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        for &b in &buf[..n] {
                            if b == b'\n' || b == b'\r' {
                                if !pending.is_empty() {
                                    let s = String::from_utf8_lossy(&pending).into_owned();
                                    pending.clear();
                                    if tx.send(s).is_err() {
                                        return;
                                    }
                                }
                            } else {
                                pending.push(b);
                                if pending.len() >= 16_384 {
                                    let s = String::from_utf8_lossy(&pending).into_owned();
                                    pending.clear();
                                    if tx.send(s).is_err() {
                                        return;
                                    }
                                }
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
            if !pending.is_empty() {
                let s = String::from_utf8_lossy(&pending).into_owned();
                let _ = tx.send(s);
            }
        })
    });

    let started = Instant::now();
    let mut output_lines = Vec::new();
    let mut aborted_wrong_pw = false;
    let mut cancelled = false;
    let mut timed_out = false;

    loop {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            let _ = child.kill();
            break;
        }
        if let Some(lim) = timeout {
            if started.elapsed() >= lim {
                timed_out = true;
                let _ = child.kill();
                break;
            }
        }
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(line) => {
                if abort_on_wrong_pw && line_has_wrong_password(&line) {
                    aborted_wrong_pw = true;
                    output_lines.push(line);
                    let _ = child.kill();
                    break;
                }
                let keep_going = on_line(&line);
                if output_lines.len() < 400 {
                    output_lines.push(line);
                }
                if !keep_going {
                    let _ = child.kill();
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if let Ok(Some(_)) = child.try_wait() {
                    // Drain any buffered lines
                    while let Ok(line) = rx.try_recv() {
                        if abort_on_wrong_pw && line_has_wrong_password(&line) {
                            aborted_wrong_pw = true;
                        }
                        let _ = on_line(&line);
                        if output_lines.len() < 400 {
                            output_lines.push(line);
                        }
                    }
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    let status = child.wait().ok();
    let exit_code = status.and_then(|s| s.code()).unwrap_or(-1);
    if let Some(h) = t_out {
        let _ = h.join();
    }
    if let Some(h) = t_err {
        let _ = h.join();
    }
    Ok(ProcessRunResult {
        exit_code,
        output: output_lines.join("\n"),
        aborted_wrong_pw,
        cancelled,
        timed_out,
    })
}

pub fn build_extract_args(
    engine: &EngineInfo,
    archive: &Path,
    out_dir: &Path,
    password: &str,
    kind: &str,
) -> Vec<String> {
    let arc_s = archive.to_string_lossy().into_owned();
    let out_s = out_dir.to_string_lossy().into_owned();
    match engine.kind {
        EngineKind::SevenZip => {
            let mut args = vec![
                "x".to_string(),
                arc_s,
                format!("-o{out_s}"),
                "-y".to_string(),
                "-bsp1".to_string(),
                "-aoa".to_string(),
                "-snl-".to_string(), // Disable symlink extraction
                "-snh-".to_string(), // Disable hardlink extraction
                if password.is_empty() {
                    "-p-".to_string()
                } else {
                    format!("-p{password}")
                },
            ];
            let fmt = format_flag_for_kind(kind);
            if !fmt.is_empty() && needs_forced_format(archive, kind) {
                args.push(format!("-t{fmt}"));
            }
            args
        }
        EngineKind::UnRar => {
            let mut out_sep = out_s;
            if !out_sep.ends_with('\\') && !out_sep.ends_with('/') {
                out_sep.push('\\');
            }
            vec![
                "x".to_string(),
                "-y".to_string(),
                "-o+".to_string(),
                "-mt1".to_string(),
                "-ol-".to_string(), // Skip symlinks
                if password.is_empty() {
                    "-p-".to_string()
                } else {
                    format!("-p{password}")
                },
                arc_s,
                out_sep,
            ]
        }
        EngineKind::WinRar => {
            let mut out_sep = out_s;
            if !out_sep.ends_with('\\') && !out_sep.ends_with('/') {
                out_sep.push('\\');
            }
            vec![
                "x".to_string(),
                "-ibck".to_string(),
                "-inul".to_string(),
                "-o+".to_string(),
                "-y".to_string(),
                "-ol-".to_string(),
                if password.is_empty() {
                    "-p-".to_string()
                } else {
                    format!("-p{password}")
                },
                arc_s,
                out_sep,
            ]
        }
        EngineKind::Bsdtar => vec![
            "-x".to_string(),
            "-f".to_string(),
            arc_s,
            "-C".to_string(),
            out_s,
        ],
        EngineKind::MkvExtract | EngineKind::BuiltinZip => Vec::new(),
    }
}

/// Parses `7z l -slt` output into structured technical entries.
pub fn list_archive_7z(
    engine: &EngineInfo,
    archive: &Path,
    password: &str,
    kind: &str,
    timeout: Duration,
) -> Result<Vec<TechnicalEntry>, CoreError> {
    if engine.kind != EngineKind::SevenZip || !engine.available {
        return Err(CoreError::InvalidConfig("7z engine not available".into()));
    }
    let mut args = vec![
        "l".to_string(),
        "-slt".to_string(),
        "-mmt=1".to_string(),
        archive.to_string_lossy().into_owned(),
        if password.is_empty() {
            "-p-".to_string()
        } else {
            format!("-p{password}")
        },
    ];
    let fmt = format_flag_for_kind(kind);
    if !fmt.is_empty() && needs_forced_format(archive, kind) {
        args.push(format!("-t{fmt}"));
    }
    let cancel = AtomicBool::new(false);
    let res = run_engine_process(&engine.path, &args, &cancel, Some(timeout), true, |_| true)?;
    if res.aborted_wrong_pw || res.timed_out || res.exit_code != 0 {
        return Err(CoreError::InvalidConfig(
            if res.aborted_wrong_pw {
                "wrong password".into()
            } else {
                res.output
            },
        ));
    }
    let mut items = Vec::new();
    let mut cur: Option<TechnicalEntry> = None;
    let mut in_entries = false;
    let mut top_volume_index: Option<u32> = None;

    for line in res.output.lines() {
        if line.starts_with("----------") {
            in_entries = true;
            if let Some(prev) = cur.take() {
                if !prev.path.is_empty() {
                    items.push(prev);
                }
            }
            cur = Some(TechnicalEntry::default());
            continue;
        }
        if let Some((k, v)) = line.split_once(" = ") {
            if !in_entries {
                if k == "Volume Index" {
                    top_volume_index = v.trim().parse::<u32>().ok();
                }
                continue;
            }
            if let Some(ref mut e) = cur {
                match k {
                    "Path" => e.path = v.to_string(),
                    "Size" => e.size = v.trim().parse::<u64>().unwrap_or(0),
                    "Folder" => e.is_folder = v.trim() == "+",
                    "Encrypted" => e.encrypted = v.trim() == "+",
                    "Volume Index" => e.volume_index = v.trim().parse::<u32>().ok(),
                    _ => {}
                }
            } else if k == "Volume Index" {
                top_volume_index = v.trim().parse::<u32>().ok();
            }
        } else if line.trim().is_empty() && in_entries {
            if let Some(prev) = cur.take() {
                if !prev.path.is_empty() {
                    items.push(prev);
                }
            }
            cur = Some(TechnicalEntry::default());
        }
    }
    if let Some(last) = cur.take() {
        if !last.path.is_empty() {
            items.push(last);
        }
    }
    if items.is_empty() {
        if let Some(vidx) = top_volume_index {
            items.push(TechnicalEntry {
                volume_index: Some(vidx),
                ..Default::default()
            });
        }
    } else if let Some(vidx) = top_volume_index {
        for it in &mut items {
            if it.volume_index.is_none() {
                it.volume_index = Some(vidx);
            }
        }
    }
    Ok(items)
}

#[derive(Debug, Clone)]
pub enum EngineProbeResult {
    NotEncrypted,
    Matched(String),
    NotFound,
}

/// Multi-core header/entry probing for RAR/7Z encrypted archives with early wrong-password abort.
pub fn probe_engine_password_parallel(
    engines: &[EngineInfo],
    archive: &Path,
    kind: &str,
    candidates: &[String],
    cancel: &AtomicBool,
) -> EngineProbeResult {
    let is_rar = kind == "rar4" || kind == "rar5";
    let prober = if is_rar {
        engines
            .iter()
            .find(|e| e.available && e.kind == EngineKind::UnRar)
            .or_else(|| engines.iter().find(|e| e.available && e.kind == EngineKind::SevenZip))
    } else {
        engines.iter().find(|e| e.available && e.kind == EngineKind::SevenZip)
    };
    let engine = match prober {
        Some(e) => e,
        None => return EngineProbeResult::NotEncrypted,
    };

    // Determine whether header-encrypted or content-encrypted
    let mut header_encrypted = false;
    let mut smallest_encrypted_entry: Option<String> = None;

    if engine.kind == EngineKind::SevenZip {
        match list_archive_7z(engine, archive, "", kind, Duration::from_secs(5)) {
            Ok(items) => {
                if let Some(enc) = items
                    .iter()
                    .filter(|i| i.encrypted && !i.is_folder)
                    .min_by_key(|i| i.size)
                {
                    smallest_encrypted_entry = Some(enc.path.clone());
                } else {
                    return EngineProbeResult::NotEncrypted;
                }
            }
            Err(e) => {
                let msg = e.to_string().to_ascii_lowercase();
                if msg.contains("wrong password") || msg.contains("encrypted") || msg.contains("password") {
                    header_encrypted = true;
                } else {
                    return EngineProbeResult::NotEncrypted;
                }
            }
        }
    } else if engine.kind == EngineKind::UnRar {
        let args = vec![
            "lt".into(),
            "-p-".into(),
            "-mt1".into(),
            archive.to_string_lossy().into_owned(),
        ];
        if let Ok(res) = run_engine_process(&engine.path, &args, cancel, Some(Duration::from_secs(5)), true, |_| true) {
            if res.aborted_wrong_pw || res.exit_code != 0 {
                header_encrypted = true;
            } else if res.output.to_ascii_lowercase().contains("encrypted") {
                smallest_encrypted_entry = None; // test whole archive / headers
            } else {
                return EngineProbeResult::NotEncrypted;
            }
        }
    }

    if candidates.is_empty() {
        return EngineProbeResult::NotFound;
    }

    let hit = AtomicIsize::new(-1);
    let local_abort = AtomicBool::new(false);
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .min(8)
        .min(candidates.len());

    std::thread::scope(|s| {
        for t in 0..workers {
            let hit_ref = &hit;
            let abort_ref = &local_abort;
            let target_entry = smallest_encrypted_entry.as_deref();
            s.spawn(move || {
                let mut i = t;
                while i < candidates.len() {
                    if cancel.load(Ordering::Relaxed)
                        || abort_ref.load(Ordering::Relaxed)
                        || hit_ref.load(Ordering::Relaxed) >= 0
                    {
                        return;
                    }
                    let pw = &candidates[i];
                    let args = match engine.kind {
                        EngineKind::SevenZip => {
                            let mut a = if header_encrypted {
                                vec!["l".into(), "-slt".into(), "-mmt=1".into()]
                            } else {
                                vec!["t".into(), "-mmt=1".into(), "-y".into()]
                            };
                            a.push(archive.to_string_lossy().into_owned());
                            a.push(format!("-p{pw}"));
                            let fmt = format_flag_for_kind(kind);
                            if !fmt.is_empty() && needs_forced_format(archive, kind) {
                                a.push(format!("-t{fmt}"));
                            }
                            if let Some(entry) = target_entry {
                                if !header_encrypted {
                                    a.push(entry.to_string());
                                }
                            }
                            a
                        }
                        EngineKind::UnRar => {
                            let cmd = if header_encrypted { "lt" } else { "t" };
                            vec![
                                cmd.into(),
                                "-mt1".into(),
                                "-y".into(),
                                format!("-p{pw}"),
                                archive.to_string_lossy().into_owned(),
                            ]
                        }
                        _ => return,
                    };
                    if let Ok(res) = run_engine_process(
                        &engine.path,
                        &args,
                        abort_ref,
                        Some(Duration::from_secs(5)),
                        true,
                        |_| !cancel.load(Ordering::Relaxed),
                    ) {
                        if !res.aborted_wrong_pw && !res.timed_out && !res.cancelled && res.exit_code == 0 {
                            if hit_ref
                                .compare_exchange(-1, i as isize, Ordering::SeqCst, Ordering::Relaxed)
                                .is_ok()
                            {
                                abort_ref.store(true, Ordering::Relaxed);
                            }
                            return;
                        }
                    }
                    i += workers;
                }
            });
        }
    });

    let found = hit.load(Ordering::Relaxed);
    if found >= 0 {
        EngineProbeResult::Matched(candidates[found as usize].clone())
    } else {
        EngineProbeResult::NotFound
    }
}

/// Extracts MKV attachments using `mkvextract attachments`.
pub fn extract_mkv_attachments_via_engine(
    mkvextract: &EngineInfo,
    src: &Path,
    out_dir: &Path,
    attachments: &[MkvAttachmentInfo],
    cancel: &AtomicBool,
) -> Result<usize, CoreError> {
    if !mkvextract.available || mkvextract.kind != EngineKind::MkvExtract {
        return Err(CoreError::InvalidConfig("未找到 mkvextract，请先安装 MKVToolNix".into()));
    }
    if attachments.is_empty() {
        return Ok(0);
    }
    std::fs::create_dir_all(out_dir)?;
    let mut args = vec!["attachments".to_string(), src.to_string_lossy().into_owned()];
    let mut used_names = HashSet::new();
    for att in attachments {
        let base_name = Path::new(&att.file_name)
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("attachment.bin");
        let mut safe_name = base_name.to_string();
        let mut idx = 2usize;
        while !used_names.insert(safe_name.to_ascii_lowercase()) {
            safe_name = format!("{idx}_{base_name}");
            idx += 1;
        }
        let target = out_dir.join(safe_name);
        args.push(format!("{}:{}", att.index, target.to_string_lossy()));
    }
    let res = run_engine_process(&mkvextract.path, &args, cancel, Some(Duration::from_secs(120)), false, |_| true)?;
    if res.cancelled {
        return Err(CoreError::InvalidConfig("用户已取消任务".into()));
    }
    if res.exit_code != 0 {
        return Err(CoreError::InvalidConfig(format!("MKV 附件提取失败：{}", res.output)));
    }
    Ok(attachments.len())
}
