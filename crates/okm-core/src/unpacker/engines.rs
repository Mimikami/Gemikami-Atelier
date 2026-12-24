use crate::unpacker::carve::MkvAttachmentInfo;
use crate::unpacker::dictionary::UnpackSettings;
use crate::CoreError;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::Arc;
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
    pub is_link: bool,
    pub encrypted: bool,
    pub method: String,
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
        "rar4" => "rar",
        "rar5" => "rar5",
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
        "rar" | "rar5" => &[".rar"],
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

pub(crate) fn rar5_has_pw_check(kind: &str, method: &str) -> bool {
    if kind != "rar5" {
        return false;
    }
    for tok in method.split_whitespace() {
        if let Some(rest) = tok.strip_prefix("AES:") {
            let mut parts = rest.split(':');
            let _rounds = parts.next();
            if let Some(flags_s) = parts.next() {
                if let Ok(flags) = flags_s.parse::<u32>() {
                    if (flags & 1) != 0 {
                        return true;
                    }
                }
            }
        }
    }
    false
}

pub(crate) fn is_compressed_method(method: &str) -> bool {
    let trimmed = method.trim();
    if trimmed.is_empty() {
        return false;
    }
    for tok in trimmed.split_whitespace() {
        let low = tok.to_ascii_lowercase();
        if low == "copy" || low == "store" || low == "m0" || low.ends_with(":m0") || low.contains(":m0:") {
            return false;
        }
    }
    true
}

pub(crate) fn is_safe_7z_entry_filter(entry: &str) -> bool {
    !entry.is_empty()
        && !entry.starts_with('-')
        && !entry.starts_with('@')
        && !entry.contains('*')
        && !entry.contains('?')
}

fn spawn_lossy_line_reader<R: Read + Send + 'static>(
    stream: R,
    tx: std::sync::mpsc::Sender<String>,
    preserve_empty_lines: bool,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stream);
        let mut buf = [0u8; 4096];
        let mut pending = Vec::new();
        let mut last_was_cr = false;
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    for &b in &buf[..n] {
                        if b == b'\n' {
                            if last_was_cr {
                                last_was_cr = false;
                                continue;
                            }
                            if !pending.is_empty() || preserve_empty_lines {
                                let s = String::from_utf8_lossy(&pending).into_owned();
                                pending.clear();
                                if tx.send(s).is_err() {
                                    return;
                                }
                            }
                        } else if b == b'\r' {
                            last_was_cr = true;
                            if !pending.is_empty() || preserve_empty_lines {
                                let s = String::from_utf8_lossy(&pending).into_owned();
                                pending.clear();
                                if tx.send(s).is_err() {
                                    return;
                                }
                            }
                        } else {
                            last_was_cr = false;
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
}

/// Runs an external engine process without console window, splitting output on BOTH `\r` and `\n`
/// so 7-Zip `-bsp1` progress updates stream smoothly. Supports abort on wrong password, cancel, and timeout.
pub fn run_engine_process<F>(
    exe: &str,
    args: &[String],
    cancel: &AtomicBool,
    timeout: Option<Duration>,
    abort_on_wrong_pw: bool,
    on_line: F,
) -> Result<ProcessRunResult, CoreError>
where
    F: FnMut(&str) -> bool,
{
    run_engine_process_opts(exe, args, cancel, timeout, abort_on_wrong_pw, false, on_line)
}

fn run_engine_process_opts<F>(
    exe: &str,
    args: &[String],
    cancel: &AtomicBool,
    timeout: Option<Duration>,
    abort_on_wrong_pw: bool,
    preserve_empty_lines: bool,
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

    let t_err = stderr.map(|err| spawn_lossy_line_reader(err, tx.clone(), preserve_empty_lines));
    let t_out = stdout.map(|out| spawn_lossy_line_reader(out, tx, preserve_empty_lines));

    let started = Instant::now();
    let mut output_lines = Vec::new();
    let mut aborted_wrong_pw = false;
    let mut cancelled = false;
    let mut timed_out = false;
    let mut exited_at: Option<Instant> = None;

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
                    if output_lines.len() < 400 {
                        output_lines.push(line);
                    }
                    let _ = child.kill();
                    break;
                }
                let keep_going = on_line(&line);
                if output_lines.len() < 400 {
                    output_lines.push(line);
                }
                if !keep_going {
                    if cancel.load(Ordering::Relaxed) {
                        cancelled = true;
                    }
                    let _ = child.kill();
                    break;
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                if let Some(t) = exited_at {
                    if t.elapsed() >= Duration::from_millis(500) {
                        break;
                    }
                } else if let Ok(Some(_)) = child.try_wait() {
                    exited_at = Some(Instant::now());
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
    while let Ok(line) = rx.try_recv() {
        if abort_on_wrong_pw && line_has_wrong_password(&line) {
            aborted_wrong_pw = true;
        }
        if !aborted_wrong_pw && !cancelled && !timed_out {
            let _ = on_line(&line);
        }
        if output_lines.len() < 400 {
            output_lines.push(line);
        }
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
                "-sccUTF-8".to_string(),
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
pub const MAX_TECH_LIST_ENTRIES: usize = 50_000;

/// Summary returned by `SevenZipTechListParser::finish_summary` / `list_archive_7z_summary`.
/// Caps retained entries in memory at `MAX_TECH_LIST_ENTRIES` while tracking true total count,
/// truncation status, encryption status, and unsafe paths across the entire listing stream.
#[derive(Debug, Clone, Default)]
pub struct SevenZipListing {
    pub entries: Vec<TechnicalEntry>,
    pub total_entries: usize,
    pub non_dir_non_link_entries: usize,
    pub truncated: bool,
    pub any_encrypted: bool,
    pub has_unsafe_entries: bool,
    pub smallest_encrypted_overflow: Option<TechnicalEntry>,
}

/// Streaming parser for `7z l -slt` technical listing output.
/// Splits records on `----------`, blank lines, and new `Path = ` headers so entries
/// are never dropped even if blank lines are stripped or output exceeds UI log limits.
#[derive(Default)]
pub struct SevenZipTechListParser {
    items: Vec<TechnicalEntry>,
    cur: Option<TechnicalEntry>,
    in_entries: bool,
    top_volume_index: Option<u32>,
    total_entries: usize,
    non_dir_non_link_entries: usize,
    truncated: bool,
    any_encrypted: bool,
    has_unsafe_entries: bool,
    smallest_encrypted_overflow: Option<TechnicalEntry>,
}

impl SevenZipTechListParser {
    fn commit_entry(&mut self, entry: TechnicalEntry) {
        if entry.path.is_empty() {
            return;
        }
        self.total_entries += 1;
        if !entry.is_folder && !entry.is_link {
            self.non_dir_non_link_entries += 1;
        }
        if entry.encrypted {
            self.any_encrypted = true;
        }
        if crate::unpacker::zip_fast::is_unsafe_archive_path(&entry.path) {
            self.has_unsafe_entries = true;
        }
        if self.items.len() < MAX_TECH_LIST_ENTRIES {
            self.items.push(entry);
        } else {
            self.truncated = true;
            if entry.encrypted && !entry.is_folder {
                let replace = match &self.smallest_encrypted_overflow {
                    None => true,
                    Some(cur) => {
                        (cur.size == 0 && entry.size > 0)
                            || (entry.size > 0 && entry.size < cur.size)
                    }
                };
                if replace {
                    self.smallest_encrypted_overflow = Some(entry);
                }
            }
        }
    }

    pub fn push_line(&mut self, line: &str) -> bool {
        if line.starts_with("----------") {
            self.in_entries = true;
            if let Some(prev) = self.cur.take() {
                self.commit_entry(prev);
            }
            self.cur = Some(TechnicalEntry::default());
            return true;
        }
        if let Some((k, v)) = line.split_once(" = ") {
            if !self.in_entries {
                if k == "Volume Index" {
                    self.top_volume_index = v.trim().parse::<u32>().ok();
                }
                return true;
            }
            if k == "Path" {
                if let Some(prev) = self.cur.as_ref() {
                    if !prev.path.is_empty() {
                        let finished = self.cur.take().unwrap();
                        self.commit_entry(finished);
                    }
                }
                let entry = self.cur.get_or_insert_with(TechnicalEntry::default);
                entry.path = v.to_string();
                return true;
            }
            if let Some(ref mut e) = self.cur {
                match k {
                    "Size" => e.size = v.trim().parse::<u64>().unwrap_or(0),
                    "Folder" => e.is_folder = v.trim() == "+",
                    "Symbolic Link" | "Hard Link" => {
                        if !v.trim().is_empty() {
                            e.is_link = true;
                        }
                    }
                    "Encrypted" => e.encrypted = v.trim() == "+",
                    "Method" => e.method = v.to_string(),
                    "Volume Index" => e.volume_index = v.trim().parse::<u32>().ok(),
                    _ => {}
                }
            } else if k == "Volume Index" {
                self.top_volume_index = v.trim().parse::<u32>().ok();
            }
        } else if line.trim().is_empty() && self.in_entries {
            if let Some(prev) = self.cur.take() {
                self.commit_entry(prev);
            }
        }
        true
    }

    pub fn finish_summary(mut self) -> SevenZipListing {
        if let Some(last) = self.cur.take() {
            self.commit_entry(last);
        }
        if self.items.is_empty() {
            if let Some(vidx) = self.top_volume_index {
                self.items.push(TechnicalEntry {
                    volume_index: Some(vidx),
                    ..Default::default()
                });
            }
        } else if let Some(vidx) = self.top_volume_index {
            for it in &mut self.items {
                if it.volume_index.is_none() {
                    it.volume_index = Some(vidx);
                }
            }
            if let Some(ref mut ov) = self.smallest_encrypted_overflow {
                if ov.volume_index.is_none() {
                    ov.volume_index = Some(vidx);
                }
            }
        }
        SevenZipListing {
            entries: self.items,
            total_entries: self.total_entries,
            non_dir_non_link_entries: self.non_dir_non_link_entries,
            truncated: self.truncated,
            any_encrypted: self.any_encrypted,
            has_unsafe_entries: self.has_unsafe_entries,
            smallest_encrypted_overflow: self.smallest_encrypted_overflow,
        }
    }

    pub fn finish(self) -> Vec<TechnicalEntry> {
        self.finish_summary().entries
    }
}

pub fn list_archive_7z_summary(
    engine: &EngineInfo,
    archive: &Path,
    password: &str,
    kind: &str,
    timeout: Duration,
) -> Result<SevenZipListing, CoreError> {
    if engine.kind != EngineKind::SevenZip || !engine.available {
        return Err(CoreError::InvalidConfig("7z engine not available".into()));
    }
    let mut args = vec![
        "l".to_string(),
        "-slt".to_string(),
        "-mmt=1".to_string(),
        "-sccUTF-8".to_string(),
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
    let mut parser = SevenZipTechListParser::default();
    let res = run_engine_process_opts(
        &engine.path,
        &args,
        &cancel,
        Some(timeout),
        true,
        true,
        |line| {
            let _ = parser.push_line(line);
            true
        },
    )?;
    if res.aborted_wrong_pw || res.timed_out || res.exit_code != 0 {
        return Err(CoreError::InvalidConfig(
            if res.aborted_wrong_pw {
                "wrong password".into()
            } else {
                res.output
            },
        ));
    }
    Ok(parser.finish_summary())
}

pub fn list_archive_7z(
    engine: &EngineInfo,
    archive: &Path,
    password: &str,
    kind: &str,
    timeout: Duration,
) -> Result<Vec<TechnicalEntry>, CoreError> {
    Ok(list_archive_7z_summary(engine, archive, password, kind, timeout)?.entries)
}

#[derive(Debug, Clone)]
pub enum EngineProbeResult {
    NotEncrypted,
    Matched(String),
    NotFound,
}

fn probe_7z_extract_prefix(
    exe: &str,
    args: &[String],
    min_stdout_bytes: u64,
    cancel: &AtomicBool,
    abort: &AtomicBool,
    timeout: Duration,
) -> bool {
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

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(_) => return false,
    };

    let err_detected = Arc::new(AtomicBool::new(false));
    let enough_bytes = Arc::new(AtomicBool::new(false));
    let done_flag = Arc::new(AtomicBool::new(false));
    let bytes_read = Arc::new(AtomicU64::new(0));

    let t_err = child.stderr.take().map(|err| {
        let err_flag = Arc::clone(&err_detected);
        std::thread::spawn(move || {
            let (tx, rx) = std::sync::mpsc::channel::<String>();
            let reader_handle = spawn_lossy_line_reader(err, tx, false);
            for line in rx {
                let low = line.to_ascii_lowercase();
                if line_has_wrong_password(&line)
                    || low.contains("no files to process")
                    || low.contains("error:")
                    || low.contains("can not open")
                    || low.contains("cannot open")
                {
                    err_flag.store(true, Ordering::Relaxed);
                }
            }
            let _ = reader_handle.join();
        })
    });

    let t_out = child.stdout.take().map(|mut out| {
        let counter = Arc::clone(&bytes_read);
        let enough = Arc::clone(&enough_bytes);
        let err_flag = Arc::clone(&err_detected);
        let done = Arc::clone(&done_flag);
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                if err_flag.load(Ordering::Relaxed) || done.load(Ordering::Relaxed) {
                    break;
                }
                match out.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        let total = counter.fetch_add(n as u64, Ordering::Relaxed) + n as u64;
                        if total >= min_stdout_bytes {
                            enough.store(true, Ordering::Relaxed);
                            // Keep stdout pipe open until the main thread kills the child,
                            // preventing a spurious broken-pipe error on stderr.
                            while !done.load(Ordering::Relaxed) {
                                std::thread::sleep(Duration::from_millis(5));
                            }
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        })
    });

    let started = Instant::now();
    let result = loop {
        if cancel.load(Ordering::Relaxed)
            || abort.load(Ordering::Relaxed)
            || err_detected.load(Ordering::Relaxed)
        {
            let _ = child.kill();
            break false;
        }
        if enough_bytes.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(20));
            let ok = !err_detected.load(Ordering::Relaxed);
            let _ = child.kill();
            break ok;
        }
        if let Ok(Some(status)) = child.try_wait() {
            let _ = child.wait();
            done_flag.store(true, Ordering::Relaxed);
            if let Some(h) = t_err {
                let _ = h.join();
            }
            if let Some(h) = t_out {
                let _ = h.join();
            }
            return status.code() == Some(0)
                && bytes_read.load(Ordering::Relaxed) > 0
                && !err_detected.load(Ordering::Relaxed);
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            break false;
        }
        std::thread::sleep(Duration::from_millis(20));
    };

    let _ = child.wait();
    done_flag.store(true, Ordering::Relaxed);
    if let Some(h) = t_err {
        let _ = h.join();
    }
    if let Some(h) = t_out {
        let _ = h.join();
    }
    result && !err_detected.load(Ordering::Relaxed)
}

/// Multi-core header/entry probing for RAR/7Z encrypted archives with early wrong-password abort
/// and fast prefix verification for large (>8 MiB) encrypted entries.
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
    let mut entry_filter: Option<String> = None;
    let mut entry_size: u64 = 0;
    let mut entry_method = String::new();

    if engine.kind == EngineKind::SevenZip {
        match list_archive_7z_summary(engine, archive, "", kind, Duration::from_secs(10)) {
            Ok(listing) => {
                let non_folder_count = listing.entries.iter().filter(|i| !i.is_folder).count();
                let chosen = listing
                    .entries
                    .iter()
                    .chain(listing.smallest_encrypted_overflow.iter())
                    .filter(|i| i.encrypted && !i.is_folder && i.size > 0)
                    .min_by_key(|i| i.size)
                    .or_else(|| {
                        listing
                            .entries
                            .iter()
                            .chain(listing.smallest_encrypted_overflow.iter())
                            .filter(|i| i.encrypted && !i.is_folder)
                            .min_by_key(|i| i.size)
                    });
                if let Some(enc) = chosen {
                    entry_size = enc.size;
                    entry_method = enc.method.clone();
                    if (non_folder_count > 1 || listing.truncated) && is_safe_7z_entry_filter(&enc.path) {
                        entry_filter = Some(enc.path.clone());
                    }
                } else if !listing.any_encrypted {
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
        if let Ok(res) = run_engine_process(&engine.path, &args, cancel, Some(Duration::from_secs(10)), true, |_| true) {
            if res.aborted_wrong_pw || res.exit_code != 0 {
                header_encrypted = true;
            } else if res.output.to_ascii_lowercase().contains("encrypted") {
                entry_filter = None; // test whole archive / headers
            } else {
                return EngineProbeResult::NotEncrypted;
            }
        }
    }

    if candidates.is_empty() {
        return EngineProbeResult::NotFound;
    }

    const PREFIX_PROBE_THRESHOLD: u64 = 8 * 1024 * 1024;
    let use_prefix_probe = engine.kind == EngineKind::SevenZip
        && !header_encrypted
        && entry_size > PREFIX_PROBE_THRESHOLD
        && (rar5_has_pw_check(kind, &entry_method) || is_compressed_method(&entry_method));
    let min_prefix_bytes = if rar5_has_pw_check(kind, &entry_method) {
        64 * 1024
    } else {
        256 * 1024
    };

    if engine.kind == EngineKind::SevenZip
        && !header_encrypted
        && entry_size > 64 * 1024 * 1024
        && !use_prefix_probe
        && candidates.len() == 1
    {
        return EngineProbeResult::Matched(candidates[0].clone());
    }

    let std_timeout = if engine.kind == EngineKind::SevenZip && !header_encrypted && entry_size > PREFIX_PROBE_THRESHOLD {
        Duration::from_secs(if entry_size <= 64 * 1024 * 1024 { 30 } else { 60 })
    } else if engine.kind == EngineKind::UnRar && !header_encrypted {
        Duration::from_secs(15)
    } else {
        Duration::from_secs(10)
    };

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
            let target_entry = entry_filter.as_deref();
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
                    if use_prefix_probe {
                        let mut a = vec![
                            "e".into(),
                            "-so".into(),
                            "-mmt=1".into(),
                            "-y".into(),
                            "-sccUTF-8".into(),
                            archive.to_string_lossy().into_owned(),
                            format!("-p{pw}"),
                        ];
                        let fmt = format_flag_for_kind(kind);
                        if !fmt.is_empty() && needs_forced_format(archive, kind) {
                            a.push(format!("-t{fmt}"));
                        }
                        if let Some(entry) = target_entry {
                            a.push(entry.to_string());
                        }
                        if probe_7z_extract_prefix(
                            &engine.path,
                            &a,
                            min_prefix_bytes,
                            cancel,
                            abort_ref,
                            Duration::from_secs(15),
                        ) {
                            if hit_ref
                                .compare_exchange(-1, i as isize, Ordering::SeqCst, Ordering::Relaxed)
                                .is_ok()
                            {
                                abort_ref.store(true, Ordering::Relaxed);
                            }
                            return;
                        }
                        i += workers;
                        continue;
                    }
                    let args = match engine.kind {
                        EngineKind::SevenZip => {
                            let mut a = if header_encrypted {
                                vec!["l".into(), "-slt".into(), "-mmt=1".into(), "-sccUTF-8".into()]
                            } else {
                                vec!["t".into(), "-mmt=1".into(), "-y".into(), "-sccUTF-8".into()]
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
                        Some(std_timeout),
                        true,
                        |_| !cancel.load(Ordering::Relaxed),
                    ) {
                        let out_low = res.output.to_ascii_lowercase();
                        let false_positive = out_low.contains("no files to process")
                            || out_low.contains("files: 0");
                        if !res.aborted_wrong_pw
                            && !res.timed_out
                            && !res.cancelled
                            && res.exit_code == 0
                            && !false_positive
                        {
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
        while !used_names.insert(safe_name.to_lowercase()) {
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
