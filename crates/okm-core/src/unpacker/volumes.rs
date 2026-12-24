use crate::unpacker::engines::{list_archive_7z, EngineInfo, EngineKind};
use crate::CoreError;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VolumeFamily {
    RarPart,
    RarOld,
    ZipOld,
    NumericSplit,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VolumeInfo {
    pub family: VolumeFamily,
    pub stem: String,
    pub found_count: usize,
    pub indices: Vec<u32>,
    pub missing_indices: Vec<u32>,
    pub missing_message: Option<String>,
    pub volume_paths: Vec<String>,
    pub is_complete: bool,
}

#[derive(Debug, Clone)]
pub struct VolumeSet {
    pub family: VolumeFamily,
    pub stem: String,
    pub first_index: u32,
    pub entries: Vec<(u32, PathBuf)>,
    pub missing_indices: Vec<u32>,
    pub missing_message: Option<String>,
    pub has_external_siblings: bool,
}

/// RAII wrapper keeping zero-copy hard-linked canonical volumes alive until extraction finishes.
pub struct AssembledVolumes {
    pub dir: PathBuf,
    pub first_volume: PathBuf,
    pub zero_copy: bool,
}

impl Drop for AssembledVolumes {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[derive(Debug, Clone)]
pub struct ParsedVolumeName {
    pub family: VolumeFamily,
    pub stem: String,
    pub index: u32,
    pub first_index: u32,
    pub width: usize,
}

/// Parses known split volume naming patterns without adding a regex crate dependency.
pub fn parse_volume_name(path: &Path) -> Option<ParsedVolumeName> {
    let name = path.file_name()?.to_str()?;
    let lower = name.to_ascii_lowercase();

    // Pattern 1: <stem>.part<N>.rar or <stem>.part<N>.exe (1-based)
    if let Some(stem_and_part) = lower
        .strip_suffix(".rar")
        .or_else(|| lower.strip_suffix(".exe"))
    {
        if let Some(pos) = stem_and_part.rfind(".part") {
            let digits = &stem_and_part[pos + 5..];
            if !digits.is_empty() && digits.len() <= 4 && digits.bytes().all(|b| b.is_ascii_digit()) {
                let idx = digits.parse::<u32>().ok()?;
                let orig_stem = &name[..pos];
                if !orig_stem.is_empty() {
                    return Some(ParsedVolumeName {
                        family: VolumeFamily::RarPart,
                        stem: orig_stem.to_string(),
                        index: idx,
                        first_index: 1,
                        width: digits.len().max(2),
                    });
                }
            }
        }
    }

    // Pattern 2: <stem>.r00, .r01... (index 1+) paired with <stem>.rar (index 0)
    if let Some(dot) = lower.rfind('.') {
        let ext = &lower[dot + 1..];
        let orig_stem = &name[..dot];
        if !orig_stem.is_empty() {
            if ext.len() == 3 && ext.starts_with('r') && ext[1..].bytes().all(|b| b.is_ascii_digit()) {
                let num = ext[1..].parse::<u32>().ok()?;
                return Some(ParsedVolumeName {
                    family: VolumeFamily::RarOld,
                    stem: orig_stem.to_string(),
                    index: num + 1,
                    first_index: 0,
                    width: 2,
                });
            }
            if ext.len() == 3 && ext.starts_with('z') && ext[1..].bytes().all(|b| b.is_ascii_digit()) {
                let num = ext[1..].parse::<u32>().ok()?;
                return Some(ParsedVolumeName {
                    family: VolumeFamily::ZipOld,
                    stem: orig_stem.to_string(),
                    index: num,
                    first_index: 0,
                    width: 2,
                });
            }
            if ext.len() == 3 && ext.bytes().all(|b| b.is_ascii_digit()) {
                let num = ext.parse::<u32>().ok()?;
                return Some(ParsedVolumeName {
                    family: VolumeFamily::NumericSplit,
                    stem: orig_stem.to_string(),
                    index: num,
                    first_index: 1,
                    width: 3,
                });
            }
        }
    }
    None
}

/// Checks if a `.rar` or `.zip` file is actually the head volume of an old-style `.r00`/`.z01` set.
fn detect_old_head_family(path: &Path, allowed_keys: Option<&HashSet<String>>) -> Option<(VolumeFamily, String)> {
    let name = path.file_name()?.to_str()?;
    let lower = name.to_ascii_lowercase();
    let dir = path.parent()?;
    let sibling_allowed = |cand: &Path| -> bool {
        cand.is_file() && allowed_keys.is_none_or(|allowed| allowed.contains(&norm_path_key(cand)))
    };
    if let Some(stem_lower) = lower.strip_suffix(".rar") {
        let stem = &name[..stem_lower.len()];
        if sibling_allowed(&dir.join(format!("{stem}.r00")))
            || sibling_allowed(&dir.join(format!("{stem}.R00")))
        {
            return Some((VolumeFamily::RarOld, stem.to_string()));
        }
    }
    if let Some(stem_lower) = lower.strip_suffix(".zip") {
        let stem = &name[..stem_lower.len()];
        if sibling_allowed(&dir.join(format!("{stem}.z01")))
            || sibling_allowed(&dir.join(format!("{stem}.Z01")))
        {
            return Some((VolumeFamily::ZipOld, stem.to_string()));
        }
    }
    None
}

pub fn volume_stem(path: &Path) -> Option<String> {
    if let Some(parsed) = parse_volume_name(path) {
        let s = parsed.stem;
        for suf in [".zip", ".7z", ".rar", ".tar"] {
            if s.to_ascii_lowercase().ends_with(suf) && s.len() > suf.len() {
                return Some(s[..s.len() - suf.len()].to_string());
            }
        }
        return Some(s);
    }
    None
}

pub fn discover_volumes(path: &Path) -> Option<VolumeSet> {
    discover_volumes_in_set(path, None)
}

pub fn discover_volumes_in_set(
    path: &Path,
    allowed_keys: Option<&HashSet<String>>,
) -> Option<VolumeSet> {
    let (family, stem, first_index) = if let Some(p) = parse_volume_name(path) {
        (p.family, p.stem, p.first_index)
    } else if let Some((fam, st)) = detect_old_head_family(path, allowed_keys) {
        (fam, st, 0)
    } else {
        return None;
    };
    let dir = path.parent()?;
    let stem_lower = stem.to_lowercase();
    let mut found: BTreeMap<u32, PathBuf> = BTreeMap::new();
    let mut has_external_siblings = false;

    for entry in fs::read_dir(dir).ok()?.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let matched_idx = if let Some(info) = parse_volume_name(&p) {
            if info.family == family && info.stem.to_lowercase() == stem_lower {
                Some(info.index)
            } else {
                None
            }
        } else if family == VolumeFamily::RarOld {
            let expected_head = format!("{stem_lower}.rar");
            p.file_name()
                .and_then(|s| s.to_str())
                .filter(|n| n.to_lowercase() == expected_head)
                .map(|_| 0)
        } else if family == VolumeFamily::ZipOld {
            let expected_head = format!("{stem_lower}.zip");
            p.file_name()
                .and_then(|s| s.to_str())
                .filter(|n| n.to_lowercase() == expected_head)
                .map(|_| 0)
        } else {
            None
        };
        let Some(idx) = matched_idx else {
            continue;
        };
        if let Some(allowed) = allowed_keys {
            if !allowed.contains(&norm_path_key(&p)) {
                has_external_siblings = true;
                continue;
            }
        }
        found.insert(idx, p);
    }

    if found.is_empty() {
        return None;
    }

    let entries: Vec<(u32, PathBuf)> = found.into_iter().collect();
    let indices: Vec<u32> = entries.iter().map(|(i, _)| *i).collect();
    let mut missing = Vec::new();
    let max_idx = *indices.last().unwrap_or(&first_index);
    let idx_set: HashSet<u32> = indices.iter().copied().collect();
    for i in first_index..=max_idx {
        if !idx_set.contains(&i) {
            missing.push(i);
        }
    }

    let missing_message = if !missing.is_empty() {
        if family == VolumeFamily::RarOld && !idx_set.contains(&0) {
            Some("分卷包不完整：缺少首卷 (.rar/.exe)".to_string())
        } else if family == VolumeFamily::ZipOld && !idx_set.contains(&0) {
            Some("分卷包不完整：缺少主卷 (.zip)".to_string())
        } else {
            let nums: Vec<String> = missing.iter().map(|n| n.to_string()).collect();
            Some(format!(
                "分卷包不完整：缺少第 {} 分卷，请确认全部网盘分卷已下载",
                nums.join("、")
            ))
        }
    } else if has_external_siblings {
        Some("检测到目录中存在未由当前层产出的同名分卷，已跳过自动组卷".to_string())
    } else {
        None
    };

    Some(VolumeSet {
        family,
        stem,
        first_index,
        entries,
        missing_indices: missing,
        missing_message,
        has_external_siblings,
    })
}

impl VolumeSet {
    pub fn to_info(&self) -> VolumeInfo {
        VolumeInfo {
            family: self.family,
            stem: self.stem.clone(),
            found_count: self.entries.len(),
            indices: self.entries.iter().map(|(i, _)| *i).collect(),
            missing_indices: self.missing_indices.clone(),
            missing_message: self.missing_message.clone(),
            volume_paths: self
                .entries
                .iter()
                .map(|(_, p)| p.to_string_lossy().into_owned())
                .collect(),
            is_complete: self.missing_indices.is_empty() && !self.has_external_siblings,
        }
    }
}

fn canonical_volume_name(family: VolumeFamily, stem: &str, idx: u32, total: usize) -> String {
    match family {
        VolumeFamily::RarPart => {
            let width = if total >= 100 { 3 } else { 2 };
            format!("{stem}.part{idx:0width$}.rar")
        }
        VolumeFamily::RarOld => {
            if idx == 0 {
                format!("{stem}.rar")
            } else {
                format!("{stem}.r{:02}", idx - 1)
            }
        }
        VolumeFamily::ZipOld => {
            if idx == 0 {
                format!("{stem}.zip")
            } else {
                format!("{stem}.z{idx:02}")
            }
        }
        VolumeFamily::NumericSplit => format!("{stem}.{idx:03}"),
    }
}

/// Hard-links volumes into a canonical staging directory on the same NTFS volume when possible
/// (instant zero-copy). Falls back to `%TEMP%` + byte copy if same-volume staging isn't writable.
pub fn assemble_volumes_zero_copy(set: &VolumeSet) -> Result<AssembledVolumes, CoreError> {
    if !set.missing_indices.is_empty() {
        return Err(CoreError::InvalidConfig(
            set.missing_message
                .clone()
                .unwrap_or_else(|| "分卷包不完整".into()),
        ));
    }
    let first_src = set
        .entries
        .first()
        .map(|(_, p)| p.as_path())
        .ok_or_else(|| CoreError::InvalidConfig("no volumes to assemble".into()))?;

    let dir_name = format!(".okm_vols_{}", Uuid::new_v4().simple());
    let preferred_dir = first_src
        .parent()
        .map(|p| p.join(&dir_name))
        .unwrap_or_else(|| std::env::temp_dir().join(&dir_name));

    let (stage_dir, mut zero_copy) = if fs::create_dir(&preferred_dir).is_ok() {
        (preferred_dir, true)
    } else {
        let fallback = std::env::temp_dir().join(&dir_name);
        fs::create_dir_all(&fallback)?;
        (fallback, false)
    };

    let mut first_out = None;
    let total = set.entries.len();
    for &(idx, ref src) in &set.entries {
        let name = canonical_volume_name(set.family, &set.stem, idx, total);
        let dst = stage_dir.join(name);
        if zero_copy {
            if fs::hard_link(src, &dst).is_err() {
                zero_copy = false;
                if let Err(e) = fs::copy(src, &dst) {
                    let _ = fs::remove_dir_all(&stage_dir);
                    return Err(e.into());
                }
            }
        } else if let Err(e) = fs::copy(src, &dst) {
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(e.into());
        }
        if first_out.is_none() {
            first_out = Some(dst);
        }
    }

    Ok(AssembledVolumes {
        dir: stage_dir,
        first_volume: first_out.unwrap(),
        zero_copy,
    })
}

/// Checks if a file's magic matches a split archive candidate for renamed encrypted-header probing.
fn looks_like_split_head_or_body(path: &Path) -> bool {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(
        ext.as_str(),
        "txt" | "md" | "json" | "ini" | "log" | "jpg" | "jpeg" | "png" | "gif" | "mp4" | "mkv" | "exe" | "dll"
    ) {
        return false;
    }
    fs::metadata(path).map(|m| m.is_file() && m.len() >= 128).unwrap_or(false)
}

fn norm_path_key(path: &Path) -> String {
    let resolved = fs::canonicalize(path).unwrap_or_else(|_| {
        if let (Some(parent), Some(name)) = (path.parent(), path.file_name()) {
            if let Ok(cp) = fs::canonicalize(parent) {
                return cp.join(name);
            }
        }
        path.to_path_buf()
    });
    let s = resolved.to_string_lossy().replace('/', "\\");
    let stripped = s.strip_prefix("\\\\?\\").unwrap_or(&s);
    stripped.trim_end_matches('\\').to_lowercase()
}

/// Expands directories, deduplicates sibling volumes into a single representative path,
/// and returns potential renamed-volume batches separately.
pub fn aggregate_input_paths(inputs: &[PathBuf]) -> (Vec<PathBuf>, Vec<Vec<PathBuf>>) {
    let mut raw_files = Vec::new();
    let mut seen_files = HashSet::new();

    for input in inputs {
        if input.is_dir() {
            if let Ok(rd) = fs::read_dir(input) {
                let mut dir_entries: Vec<PathBuf> = rd
                    .flatten()
                    .map(|entry| entry.path())
                    .filter(|p| p.is_file())
                    .collect();
                dir_entries.sort_by_cached_key(|a| norm_path_key(a));
                for p in dir_entries {
                    let key = norm_path_key(&p);
                    if seen_files.insert(key) {
                        raw_files.push(p);
                    }
                }
            }
        } else if input.is_file() {
            let key = norm_path_key(input);
            if seen_files.insert(key) {
                raw_files.push(input.clone());
            }
        }
    }

    let mut primary_paths = Vec::new();
    let mut seen_sets: HashSet<String> = HashSet::new();
    let mut unpatterned_by_dir: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();

    for file in raw_files {
        let dir_key = file
            .parent()
            .map(norm_path_key)
            .unwrap_or_default();
        if let Some(vset) = discover_volumes(&file) {
            let set_key = format!("{dir_key}|{:?}|{}", vset.family, vset.stem.to_lowercase());
            if seen_sets.insert(set_key) {
                if let Some((_, first)) = vset.entries.first() {
                    primary_paths.push(first.clone());
                } else {
                    primary_paths.push(file);
                }
            }
        } else {
            primary_paths.push(file.clone());
            if looks_like_split_head_or_body(&file) {
                unpatterned_by_dir.entry(dir_key).or_default().push(file);
            }
        }
    }

    let renamed_groups: Vec<Vec<PathBuf>> = unpatterned_by_dir
        .into_values()
        .filter(|g| g.len() >= 2 && g.len() <= 64)
        .collect();

    (primary_paths, renamed_groups)
}

/// Probes renamed encrypted-header multi-part volumes in parallel by reading `Volume Index`
/// via `7z l -slt -p<pw>` or `UnRAR lt -p<pw>`.
pub fn probe_renamed_encrypted_volumes(
    files: &[PathBuf],
    engines: &[EngineInfo],
    passwords: &[String],
    manual_pw: &str,
    cancel: &AtomicBool,
) -> Option<(AssembledVolumes, String)> {
    if files.len() < 2 {
        return None;
    }
    let engine = engines
        .iter()
        .find(|e| e.available && e.kind == EngineKind::SevenZip)?;

    let mut candidates = Vec::new();
    if !manual_pw.is_empty() {
        candidates.push(manual_pw.to_string());
    }
    candidates.push(String::new());
    for pw in passwords.iter().take(64) {
        if !candidates.iter().any(|c| c == pw) {
            candidates.push(pw.clone());
        }
    }

    // Try finding a password that gives a valid Volume Index on at least one file
    let first_probe = files.first()?;
    let mut matched_pw: Option<String> = None;
    for pw in &candidates {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        if let Ok(items) = list_archive_7z(engine, first_probe, pw, "", Duration::from_secs(4)) {
            if items.iter().any(|it| it.volume_index.is_some()) {
                matched_pw = Some(pw.clone());
                break;
            }
        }
    }
    let pw = matched_pw?;

    // Concurrently read Volume Index for every candidate file
    let indices: Arc<Mutex<BTreeMap<u32, PathBuf>>> = Arc::new(Mutex::new(BTreeMap::new()));
    let workers = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(2)
        .min(8)
        .min(files.len());
    let chunk_size = (files.len() + workers - 1) / workers;
    std::thread::scope(|s| {
        for chunk in files.chunks(chunk_size) {
            let map = Arc::clone(&indices);
            let pw_ref = pw.as_str();
            s.spawn(move || {
                for f in chunk {
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    if let Ok(items) = list_archive_7z(engine, f, pw_ref, "", Duration::from_secs(4)) {
                        if let Some(vidx) = items.iter().find_map(|it| it.volume_index) {
                            if let Ok(mut g) = map.lock() {
                                g.insert(vidx, f.clone());
                            }
                        }
                    }
                }
            });
        }
    });

    let guard = indices.lock().ok()?;
    if guard.len() != files.len() {
        return None;
    }
    // Check consecutive 0..files.len()
    for i in 0..files.len() as u32 {
        if !guard.contains_key(&i) {
            return None;
        }
    }
    let entries: Vec<(u32, PathBuf)> = guard.iter().map(|(&k, v)| (k + 1, v.clone())).collect();
    let vset = VolumeSet {
        family: VolumeFamily::NumericSplit,
        stem: "renamed_archive.7z".to_string(),
        first_index: 1,
        entries,
        missing_indices: Vec::new(),
        missing_message: None,
        has_external_siblings: false,
    };
    let assembled = assemble_volumes_zero_copy(&vset).ok()?;
    Some((assembled, pw))
}
