use crate::detector::detect_game;
use crate::pe::sha256_file;
use crate::unpacker::carve::{
    apate_restore, carve_tail, detect_mkv_attachments, detect_xor_obfuscation, find_apate_payload,
    find_appended_payload, find_pe_overlay_payload, logical_end,
};
use crate::unpacker::detect::{
    analyze_file_with_allowed_volumes, sniff_container_head, AnalysisReport, PrepStep,
};
use crate::unpacker::dictionary::{
    ConflictPolicy, FolderNamingMode, UnpackPasswordStore, UnpackSettings,
};
use crate::unpacker::enc::decrypt_enc_file;
use crate::unpacker::engines::{
    build_extract_args, extract_mkv_attachments_via_engine, parse_7z_percent,
    probe_engine_password_parallel, resolve_engines, run_engine_process, EngineInfo, EngineKind,
    EngineProbeResult,
};
use crate::unpacker::volumes::{
    aggregate_input_paths, assemble_volumes_zero_copy, discover_volumes_in_set,
    parse_volume_name, probe_renamed_encrypted_volumes, volume_stem, VolumeFamily,
};
use crate::unpacker::zip_fast::{
    analyze_zip_duplicates, extract_zip_builtin_with_policy, is_unsafe_archive_path,
    probe_zip_password_parallel, ZipProbeResult, MAX_FILE_COUNT, MAX_TOTAL_BYTES,
};
use crate::CoreError;
use okm_protocol::{EngineId, PeArch};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use uuid::Uuid;

const RESUME_SESSION_TTL_SECS: u64 = 7 * 24 * 3600;
const MAX_RESUME_SESSIONS: usize = 512;

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumeSession {
    pub token: String,
    pub protected_paths: HashSet<String>,
    pub pending_paths: HashSet<String>,
    #[serde(default)]
    pub pending_raw_paths: HashMap<String, String>,
    pub output_dir_key: String,
    pub created_at_secs: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResumeSessionStore {
    #[serde(default)]
    pub sessions: Vec<ResumeSession>,
}

impl ResumeSessionStore {
    pub fn load_or_default(path: &Path) -> Result<Self, CoreError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let bytes = fs::read(path)?;
        if bytes.iter().all(|b| b.is_ascii_whitespace()) {
            return Ok(Self::default());
        }
        let mut store: Self = serde_json::from_slice(&bytes)?;
        store.prune(now_unix_secs());
        Ok(store)
    }

    pub fn save_atomic(&self, path: &Path) -> Result<(), CoreError> {
        let mut snapshot = self.clone();
        snapshot.prune(now_unix_secs());
        let bytes = serde_json::to_vec_pretty(&snapshot)?;
        crate::storage::write_bytes_atomic_replace(path, &bytes)?;
        Ok(())
    }

    pub fn prune(&mut self, now_secs: u64) {
        self.sessions.retain(|s| {
            !s.pending_paths.is_empty()
                && now_secs.saturating_sub(s.created_at_secs) <= RESUME_SESSION_TTL_SECS
        });
        if self.sessions.len() > MAX_RESUME_SESSIONS {
            self.sessions
                .sort_by_key(|s| std::cmp::Reverse(s.created_at_secs));
            self.sessions.truncate(MAX_RESUME_SESSIONS);
        }
    }

    pub fn register(
        &mut self,
        protected_paths: HashSet<String>,
        pending_paths: HashSet<String>,
        output_dir_key: String,
    ) -> String {
        self.register_with_raw_paths(protected_paths, pending_paths, HashMap::new(), output_dir_key)
    }

    pub fn register_with_raw_paths(
        &mut self,
        protected_paths: HashSet<String>,
        pending_paths: HashSet<String>,
        pending_raw_paths: HashMap<String, String>,
        output_dir_key: String,
    ) -> String {
        let now = now_unix_secs();
        self.prune(now);
        let token = Uuid::new_v4().to_string();
        self.sessions.push(ResumeSession {
            token: token.clone(),
            protected_paths,
            pending_paths,
            pending_raw_paths,
            output_dir_key,
            created_at_secs: now,
        });
        if self.sessions.len() > MAX_RESUME_SESSIONS {
            self.prune(now);
        }
        token
    }

    pub fn active_pending_paths_excluding(
        &self,
        exclude_keys: &HashSet<String>,
    ) -> HashSet<String> {
        let now = now_unix_secs();
        let mut active = HashSet::new();
        for s in &self.sessions {
            if now.saturating_sub(s.created_at_secs) > RESUME_SESSION_TTL_SECS {
                continue;
            }
            for pending_key in &s.pending_paths {
                if exclude_keys.contains(pending_key) {
                    continue;
                }
                let exists = s
                    .pending_raw_paths
                    .get(pending_key)
                    .map(|raw| Path::new(raw).exists())
                    .unwrap_or_else(|| Path::new(pending_key).exists());
                if exists {
                    active.insert(pending_key.clone());
                }
            }
        }
        active
    }

    pub fn resolve_protected(
        &self,
        token: Option<&str>,
        pending_key: &str,
        output_dir_key: &str,
    ) -> Option<(String, HashSet<String>)> {
        let now = now_unix_secs();
        if let Some(tok) = token.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(s) = self.sessions.iter().rev().find(|s| {
                s.token == tok && now.saturating_sub(s.created_at_secs) <= RESUME_SESSION_TTL_SECS
            }) {
                let mut protected = s.protected_paths.clone();
                for other_pending in &s.pending_paths {
                    if other_pending != pending_key {
                        protected.insert(other_pending.clone());
                    }
                }
                return Some((s.token.clone(), protected));
            }
        }
        self.sessions
            .iter()
            .rev()
            .filter(|s| {
                now.saturating_sub(s.created_at_secs) <= RESUME_SESSION_TTL_SECS
                    && s.output_dir_key == output_dir_key
                    && s.pending_paths.contains(pending_key)
            })
            .max_by_key(|s| s.created_at_secs)
            .map(|s| {
                let mut protected = s.protected_paths.clone();
                for other_pending in &s.pending_paths {
                    if other_pending != pending_key {
                        protected.insert(other_pending.clone());
                    }
                }
                (s.token.clone(), protected)
            })
    }

    pub fn mark_pending_completed(
        &mut self,
        token: Option<&str>,
        pending_key: &str,
        output_dir_key: &str,
    ) -> bool {
        let mut changed = false;
        let target_tok = token.map(str::trim).filter(|s| !s.is_empty());
        for s in &mut self.sessions {
            let matches_tok = target_tok.is_some_and(|t| s.token == t);
            let matches_fallback =
                target_tok.is_none() && s.output_dir_key == output_dir_key;
            if (matches_tok || matches_fallback) && s.pending_paths.remove(pending_key) {
                s.pending_raw_paths.remove(pending_key);
                changed = true;
            }
        }
        if changed {
            self.sessions.retain(|s| !s.pending_paths.is_empty());
        }
        changed
    }
}

static RESUME_SESSIONS: OnceLock<Mutex<ResumeSessionStore>> = OnceLock::new();

fn resume_registry() -> &'static Mutex<ResumeSessionStore> {
    RESUME_SESSIONS.get_or_init(|| Mutex::new(ResumeSessionStore::default()))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractRequest {
    pub paths: Vec<String>,
    #[serde(default)]
    pub out_root: Option<String>,
    #[serde(default)]
    pub subfolder: bool,
    #[serde(default)]
    pub manual_password: String,
    #[serde(default = "default_true")]
    pub recursive: bool,
    #[serde(default = "default_max_depth")]
    pub max_depth: usize,
    #[serde(default)]
    pub naming: FolderNamingMode,
    #[serde(default)]
    pub conflict: ConflictPolicy,
    #[serde(default)]
    pub allow_package_unpack: bool,
    #[serde(default)]
    pub reuse_exact_out_dir: bool,
    #[serde(default)]
    pub delete_source_on_success: bool,
    #[serde(default)]
    pub resume_token: Option<String>,
}

fn default_true() -> bool {
    true
}

fn default_max_depth() -> usize {
    5
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnpackProgressEvent {
    pub task_id: String,
    pub item_index: usize,
    pub item_total: usize,
    pub file_name: String,
    pub depth: usize,
    pub stage: String,
    pub engine: String,
    pub percent: u8,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedGameCandidate {
    pub exe_path: String,
    pub title: String,
    pub engine_id: EngineId,
    pub engine_detail: Option<String>,
    pub arch: PeArch,
    pub is_64_bit: bool,
    pub recognized: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SingleExtractResult {
    pub src_path: String,
    #[serde(default)]
    pub source_paths: Vec<String>,
    pub file_name: String,
    pub output_dir: String,
    pub ok: bool,
    pub needs_password: bool,
    #[serde(default)]
    pub inner_paused: bool,
    #[serde(default)]
    pub pending_password_paths: Vec<String>,
    #[serde(default)]
    pub resume_token: Option<String>,
    pub blocked_package: bool,
    pub cancelled: bool,
    pub layers: usize,
    pub files: usize,
    pub skipped_conflicts: usize,
    pub blocked_entries: usize,
    pub elapsed_sec: f64,
    pub password_used: String,
    #[serde(default)]
    pub passwords_hit: Vec<String>,
    pub engine_used: String,
    pub message: String,
    pub logs: Vec<String>,
    pub detected_games: Vec<DetectedGameCandidate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchExtractResult {
    pub task_id: String,
    pub succeeded: usize,
    pub failed: usize,
    pub cancelled: bool,
    pub results: Vec<SingleExtractResult>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

struct ScopedTempDir(PathBuf);
impl ScopedTempDir {
    fn create_near(near_path: &Path, prefix: &str) -> Result<Self, CoreError> {
        let name = format!("{prefix}{}", Uuid::new_v4().simple());
        if let Some(parent) = near_path.parent() {
            let preferred = parent.join(&name);
            if fs::create_dir(&preferred).is_ok() {
                return Ok(Self(preferred));
            }
        }
        let fallback = std::env::temp_dir().join(&name);
        fs::create_dir_all(&fallback)?;
        Ok(Self(fallback))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for ScopedTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn stem_for_output(src: &Path) -> String {
    if let Some(vs) = volume_stem(src) {
        return vs;
    }
    let name = src
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("unpacked");
    let lower = name.to_ascii_lowercase();
    for compound in [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst"] {
        if lower.ends_with(compound) && name.len() > compound.len() {
            return name[..name.len() - compound.len()].to_string();
        }
    }
    src.file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("unpacked")
        .to_string()
}

pub fn resolve_output_dir(
    src: &Path,
    out_root: Option<&Path>,
    naming: FolderNamingMode,
    subfolder: bool,
) -> PathBuf {
    let stem = stem_for_output(src);
    if let Some(root) = out_root {
        if subfolder {
            return root.join(&stem);
        }
        return root.to_path_buf();
    }
    let parent = src.parent().unwrap_or_else(|| Path::new("."));
    let dir_name = match naming {
        FolderNamingMode::Same => stem,
        FolderNamingMode::Unpacked => format!("{stem}_unpacked"),
        FolderNamingMode::Zh => format!("{stem}_已解压"),
    };
    parent.join(dir_name)
}

pub fn unique_dir(base: PathBuf) -> PathBuf {
    if !base.exists() {
        return base;
    }
    let parent = base.parent().unwrap_or_else(|| Path::new("."));
    let name = base
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("unpacked");
    for n in 2..10_000u32 {
        let candidate = parent.join(format!("{name}_{n}"));
        if !candidate.exists() {
            return candidate;
        }
    }
    base
}

fn split_relocation_stem_and_suffix(name: &str) -> (String, String) {
    if let Some(parsed) = parse_volume_name(Path::new(name)) {
        if parsed.family == VolumeFamily::NumericSplit {
            let stem_lower = parsed.stem.to_ascii_lowercase();
            for suf in [".zip", ".7z", ".rar", ".tar"] {
                if stem_lower.ends_with(suf) && parsed.stem.len() > suf.len() {
                    let base_len = parsed.stem.len() - suf.len();
                    return (name[..base_len].to_string(), name[base_len..].to_string());
                }
            }
        }
        let base_len = parsed.stem.len();
        if base_len > 0 && base_len < name.len() {
            return (name[..base_len].to_string(), name[base_len..].to_string());
        }
    }
    let lower = name.to_ascii_lowercase();
    for compound in [".tar.gz", ".tar.bz2", ".tar.xz", ".tar.zst"] {
        if lower.ends_with(compound) && name.len() > compound.len() {
            let base_len = name.len() - compound.len();
            return (name[..base_len].to_string(), name[base_len..].to_string());
        }
    }
    let p = Path::new(name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    match p.extension().and_then(|s| s.to_str()) {
        Some(ext) if !ext.is_empty() => (stem.to_string(), format!(".{ext}")),
        _ => (stem.to_string(), String::new()),
    }
}

const MAX_RELOCATION_SUFFIX: u32 = 99_999;

pub(super) fn unique_file_path_not_in_with_limit(
    target: &Path,
    protected_paths: &HashSet<String>,
    reserved_keys: &mut HashSet<String>,
    max_n: u32,
) -> Result<PathBuf, CoreError> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let file_name = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let (base, suffix) = split_relocation_stem_and_suffix(file_name);
    for n in 2..=max_n {
        let candidate = parent.join(format!("{base}_{n}{suffix}"));
        let ck = norm_file_key(&candidate);
        if !candidate.exists() && !protected_paths.contains(&ck) && !reserved_keys.contains(&ck) {
            reserved_keys.insert(ck);
            return Ok(candidate);
        }
    }
    Err(CoreError::InvalidConfig(format!(
        "无法为冲突输出文件分配唯一目标文件名：{}",
        target.display()
    )))
}

fn unique_file_path_not_in(
    target: &Path,
    protected_paths: &HashSet<String>,
    reserved_keys: &mut HashSet<String>,
) -> Result<PathBuf, CoreError> {
    unique_file_path_not_in_with_limit(target, protected_paths, reserved_keys, MAX_RELOCATION_SUFFIX)
}

pub(super) fn compute_volume_group_relocations_with_limit(
    dir_files: &[(PathBuf, PathBuf)],
    policy: ConflictPolicy,
    protected_paths: &HashSet<String>,
    reserved_keys: &mut HashSet<String>,
    max_n: u32,
) -> Result<HashMap<usize, (PathBuf, bool)>, CoreError> {
    let mut groups: BTreeMap<(VolumeFamily, String), Vec<usize>> = BTreeMap::new();
    for (idx, (_, dst_path)) in dir_files.iter().enumerate() {
        if let Some(pv) = parse_volume_name(dst_path) {
            groups
                .entry((pv.family, pv.stem.to_lowercase()))
                .or_default()
                .push(idx);
        }
    }
    if groups.is_empty() {
        return Ok(HashMap::new());
    }
    // Attach `.rar` / `.zip` head volumes to matching RarOld / ZipOld sibling groups in the same directory.
    for (idx, (_, dst_path)) in dir_files.iter().enumerate() {
        if parse_volume_name(dst_path).is_some() {
            continue;
        }
        let Some(name) = dst_path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let lower = name.to_lowercase();
        if let Some(stem_lower) = lower.strip_suffix(".rar") {
            if let Some(members) = groups.get_mut(&(VolumeFamily::RarOld, stem_lower.to_string())) {
                members.push(idx);
            }
        } else if let Some(stem_lower) = lower.strip_suffix(".zip") {
            if let Some(members) = groups.get_mut(&(VolumeFamily::ZipOld, stem_lower.to_string())) {
                members.push(idx);
            }
        }
    }

    let mut overrides: HashMap<usize, (PathBuf, bool)> = HashMap::new();
    for ((_, stem_label), members) in groups {
        let any_protected = members
            .iter()
            .any(|&idx| protected_paths.contains(&norm_file_key(&dir_files[idx].1)));
        let any_rename_conflict = policy == ConflictPolicy::Rename
            && members.iter().any(|&idx| dir_files[idx].1.exists());
        if !any_protected && !any_rename_conflict {
            continue;
        }
        let mut chosen_candidates: Option<Vec<(usize, PathBuf, String)>> = None;
        for n in 2..=max_n {
            let mut all_free = true;
            let mut group_keys: HashSet<String> = HashSet::with_capacity(members.len());
            let mut candidates: Vec<(usize, PathBuf, String)> = Vec::with_capacity(members.len());
            for &idx in &members {
                let dst = &dir_files[idx].1;
                let parent = dst.parent().unwrap_or_else(|| Path::new("."));
                let fname = dst.file_name().and_then(|s| s.to_str()).unwrap_or("file");
                let (base, suffix) = split_relocation_stem_and_suffix(fname);
                let cand = parent.join(format!("{base}_{n}{suffix}"));
                let ck = norm_file_key(&cand);
                if cand.exists()
                    || protected_paths.contains(&ck)
                    || reserved_keys.contains(&ck)
                    || !group_keys.insert(ck.clone())
                {
                    all_free = false;
                    break;
                }
                candidates.push((idx, cand, ck));
            }
            if all_free {
                chosen_candidates = Some(candidates);
                break;
            }
        }
        let Some(candidates) = chosen_candidates else {
            return Err(CoreError::InvalidConfig(format!(
                "无法为冲突分卷组分配唯一目标文件名：{stem_label}"
            )));
        };
        for (idx, cand, ck) in candidates {
            reserved_keys.insert(ck);
            overrides.insert(idx, (cand, any_protected));
        }
    }
    Ok(overrides)
}

fn compute_volume_group_relocations(
    dir_files: &[(PathBuf, PathBuf)],
    policy: ConflictPolicy,
    protected_paths: &HashSet<String>,
    reserved_keys: &mut HashSet<String>,
) -> Result<HashMap<usize, (PathBuf, bool)>, CoreError> {
    compute_volume_group_relocations_with_limit(
        dir_files,
        policy,
        protected_paths,
        reserved_keys,
        MAX_RELOCATION_SUFFIX,
    )
}

fn set_readonly(path: &Path, readonly: bool) {
    if let Ok(meta) = fs::symlink_metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() != readonly {
            perms.set_readonly(readonly);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

fn is_cross_device_error(err: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        // ERROR_NOT_SAME_DEVICE = 17
        err.raw_os_error() == Some(17)
    }
    #[cfg(not(windows))]
    {
        // EXDEV = 18 on Linux/macOS
        err.raw_os_error() == Some(18)
            || err.kind() == std::io::ErrorKind::CrossesDevices
    }
}

pub(super) fn copy_file_to_temp_and_replace(
    src: &Path,
    dst: &Path,
    overwrite_existing: bool,
) -> std::io::Result<()> {
    let parent = dst.parent().unwrap_or_else(|| Path::new("."));
    let tmp = parent.join(format!(
        ".okm_replace_{}_{}.tmp",
        std::process::id(),
        Uuid::new_v4().simple()
    ));

    let copy_res = (|| -> std::io::Result<()> {
        let mut reader = fs::File::open(src)?;
        let expected_len = reader.metadata()?.len();
        let mut writer = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        let copied = std::io::copy(&mut reader, &mut writer)?;
        if copied != expected_len {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                format!("cross-volume copy size mismatch: expected {expected_len}, copied {copied}"),
            ));
        }
        writer.sync_all()?;
        Ok(())
    })();
    if let Err(e) = copy_res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }

    let replace_res = if overwrite_existing {
        #[cfg(windows)]
        {
            crate::storage::replace_file_windows(&tmp, dst)
        }
        #[cfg(not(windows))]
        {
            fs::rename(&tmp, dst)
        }
    } else {
        #[cfg(windows)]
        {
            crate::storage::move_file_no_replace_windows(&tmp, dst)
        }
        #[cfg(not(windows))]
        {
            fs::rename(&tmp, dst)
        }
    };
    if let Err(e) = replace_res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    let _ = fs::remove_file(src);
    Ok(())
}

pub(super) fn move_file_preserving_destination(
    src: &Path,
    dst: &Path,
    overwrite_existing: bool,
) -> std::io::Result<()> {
    let dst_exists = dst.exists();
    let was_readonly = if overwrite_existing && dst_exists {
        fs::symlink_metadata(dst)
            .map(|m| m.permissions().readonly())
            .unwrap_or(false)
    } else {
        false
    };

    if was_readonly {
        set_readonly(dst, false);
    }

    let move_res = if overwrite_existing {
        #[cfg(windows)]
        {
            crate::storage::replace_file_windows(src, dst)
        }
        #[cfg(not(windows))]
        {
            fs::rename(src, dst)
        }
    } else {
        #[cfg(windows)]
        {
            crate::storage::move_file_no_replace_windows(src, dst)
        }
        #[cfg(not(windows))]
        {
            fs::rename(src, dst)
        }
    };

    let final_res = match move_res {
        Ok(()) => Ok(()),
        Err(e) if is_cross_device_error(&e) => {
            copy_file_to_temp_and_replace(src, dst, overwrite_existing)
        }
        Err(e) => Err(e),
    };

    if final_res.is_err() && was_readonly {
        set_readonly(dst, true);
    }
    final_res
}

fn is_symlink_or_reparse(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_REPARSE_POINT = 0x400
        if (meta.file_attributes() & 0x0400) != 0 {
            return true;
        }
    }
    false
}

pub(super) struct CommitStats {
    pub(super) files_committed: usize,
    pub(super) skipped_conflicts: usize,
    pub(super) blocked_entries: usize,
    pub(super) committed_paths: Vec<PathBuf>,
}

/// Safely commits extracted files from `stage_dir` into `out_dir`:
/// - strictly blocks symlinks/reparse points and any path escaping `stage_dir` / `out_dir`
/// - applies conflict policy (`overwrite` / `skip` / `rename`)
/// - clears read-only attribute before overwriting
#[allow(dead_code)]
pub(super) fn commit_staged_files(
    stage_dir: &Path,
    out_dir: &Path,
    policy: ConflictPolicy,
    archive_size: u64,
    protected_paths: &HashSet<String>,
    logs: &mut Vec<String>,
) -> Result<CommitStats, CoreError> {
    commit_staged_files_with_options(
        stage_dir,
        out_dir,
        policy,
        archive_size,
        protected_paths,
        false,
        logs,
    )
}

pub(super) fn commit_staged_files_with_options(
    stage_dir: &Path,
    out_dir: &Path,
    policy: ConflictPolicy,
    archive_size: u64,
    protected_paths: &HashSet<String>,
    protect_existing_on_overwrite: bool,
    logs: &mut Vec<String>,
) -> Result<CommitStats, CoreError> {
    fs::create_dir_all(out_dir)?;
    let canon_stage = fs::canonicalize(stage_dir)?;
    let canon_out = fs::canonicalize(out_dir)?;

    let mut stack = vec![stage_dir.to_path_buf()];
    let mut stats = CommitStats {
        files_committed: 0,
        skipped_conflicts: 0,
        blocked_entries: 0,
        committed_paths: Vec::new(),
    };
    let mut total_bytes = 0u64;
    let safe_archive_size = archive_size.max(1);
    let mut committed_by_key: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut checked_parents: HashMap<PathBuf, bool> = HashMap::new();

    struct PlannedCommit {
        src_path: PathBuf,
        dst_path: PathBuf,
        overwrite_existing: bool,
        log: Option<String>,
    }

    while let Some(dir) = stack.pop() {
        let rd = match fs::read_dir(&dir) {
            Ok(r) => r,
            Err(_) => continue,
        };
        let mut keyed_files: Vec<(String, PathBuf, PathBuf)> = Vec::new();
        for entry in rd.flatten() {
            let src_path = entry.path();
            let meta = match fs::symlink_metadata(&src_path) {
                Ok(m) => m,
                Err(_) => continue,
            };
            if is_symlink_or_reparse(&meta) {
                stats.blocked_entries += 1;
                logs.push(format!("已拦截符号链接/重解析点条目：{}", src_path.display()));
                continue;
            }
            let rel = match src_path.strip_prefix(stage_dir) {
                Ok(r) => r,
                Err(_) => {
                    stats.blocked_entries += 1;
                    continue;
                }
            };
            let rel_str = rel.to_string_lossy();
            if is_unsafe_archive_path(&rel_str) {
                stats.blocked_entries += 1;
                logs.push(format!("已拦截越界路径条目：{rel_str}"));
                continue;
            }
            let canon_src = match fs::canonicalize(&src_path) {
                Ok(c) => c,
                Err(_) => continue,
            };
            if !canon_src.starts_with(&canon_stage) {
                stats.blocked_entries += 1;
                logs.push(format!("已拦截逃逸暂存区的条目：{rel_str}"));
                continue;
            }

            if meta.is_dir() {
                let dst_dir = out_dir.join(rel);
                fs::create_dir_all(&dst_dir)?;
                stack.push(src_path);
                continue;
            }

            total_bytes = total_bytes.saturating_add(meta.len());
            if stats.files_committed + committed_by_key.len() + keyed_files.len() >= MAX_FILE_COUNT
            {
                return Err(CoreError::InvalidConfig("解压文件数超过安全上限".into()));
            }
            if total_bytes > MAX_TOTAL_BYTES
                || (total_bytes > 256 * 1024 * 1024 && total_bytes / safe_archive_size > 200)
            {
                return Err(CoreError::InvalidConfig("检测到疑似压缩炸弹，已中止解压".into()));
            }

            let dst_path = out_dir.join(rel);
            if let Some(parent) = dst_path.parent() {
                let allowed = match checked_parents.get(parent) {
                    Some(&ok) => ok,
                    None => {
                        fs::create_dir_all(parent)?;
                        let ok = match fs::canonicalize(parent) {
                            Ok(canon_parent) => canon_parent.starts_with(&canon_out),
                            Err(_) => true,
                        };
                        checked_parents.insert(parent.to_path_buf(), ok);
                        ok
                    }
                };
                if !allowed {
                    stats.blocked_entries += 1;
                    logs.push(format!("已拦截逃逸输出目录的条目：{rel_str}"));
                    continue;
                }
            }
            let dst_key = norm_file_key(&dst_path);
            keyed_files.push((dst_key, src_path, dst_path));
        }

        // Precomputed sort key preserves exact (norm_key, dst_path, src_path) order.
        keyed_files.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.2.cmp(&b.2))
                .then_with(|| a.1.cmp(&b.1))
        });

        let mut reserved_keys: HashSet<String> =
            keyed_files.iter().map(|(k, _, _)| k.clone()).collect();
        let dir_files: Vec<(PathBuf, PathBuf)> = keyed_files
            .iter()
            .map(|(_, s, d)| (s.clone(), d.clone()))
            .collect();
        let effective_vol_policy =
            if protect_existing_on_overwrite && policy == ConflictPolicy::Overwrite {
                ConflictPolicy::Rename
            } else {
                policy
            };
        let vol_overrides = compute_volume_group_relocations(
            &dir_files,
            effective_vol_policy,
            protected_paths,
            &mut reserved_keys,
        )?;

        let mut plan: Vec<PlannedCommit> = Vec::with_capacity(keyed_files.len());
        for (idx, (dst_key, src_path, dst_path)) in keyed_files.into_iter().enumerate() {
            if let Some((relocated, was_protected)) = vol_overrides.get(&idx) {
                let log = if *was_protected {
                    Some(format!(
                        "检测到与活动输入归档同名的分卷输出，已成组独立落盘保护：{} -> {}",
                        dst_path.display(),
                        relocated.display()
                    ))
                } else {
                    None
                };
                plan.push(PlannedCommit {
                    src_path,
                    dst_path: relocated.clone(),
                    overwrite_existing: false,
                    log,
                });
            } else if protected_paths.contains(&dst_key) {
                let relocated =
                    unique_file_path_not_in(&dst_path, protected_paths, &mut reserved_keys)?;
                let log = Some(format!(
                    "检测到与活动输入归档同名的输出，已独立落盘保护：{} -> {}",
                    dst_path.display(),
                    relocated.display()
                ));
                plan.push(PlannedCommit {
                    src_path,
                    dst_path: relocated,
                    overwrite_existing: false,
                    log,
                });
            } else if dst_path.exists() {
                match policy {
                    ConflictPolicy::Skip => {
                        stats.skipped_conflicts += 1;
                        continue;
                    }
                    ConflictPolicy::Rename => {
                        let relocated = unique_file_path_not_in(
                            &dst_path,
                            protected_paths,
                            &mut reserved_keys,
                        )?;
                        plan.push(PlannedCommit {
                            src_path,
                            dst_path: relocated,
                            overwrite_existing: false,
                            log: None,
                        });
                    }
                    ConflictPolicy::Overwrite => {
                        if protect_existing_on_overwrite {
                            let relocated = unique_file_path_not_in(
                                &dst_path,
                                protected_paths,
                                &mut reserved_keys,
                            )?;
                            let log = Some(format!(
                                "未找到续解保护会话，已保留现有目标文件并将新文件独立落盘：{} -> {}",
                                dst_path.display(),
                                relocated.display()
                            ));
                            plan.push(PlannedCommit {
                                src_path,
                                dst_path: relocated,
                                overwrite_existing: false,
                                log,
                            });
                        } else {
                            plan.push(PlannedCommit {
                                src_path,
                                dst_path,
                                overwrite_existing: true,
                                log: None,
                            });
                        }
                    }
                }
            } else {
                plan.push(PlannedCommit {
                    src_path,
                    dst_path,
                    overwrite_existing: false,
                    log: None,
                });
            }
        }

        // Verify per-directory plan targets are pairwise unique and disjoint from protected_paths before any write.
        let mut planned_keys: HashSet<String> = HashSet::with_capacity(plan.len());
        for item in &plan {
            let key = norm_file_key(&item.dst_path);
            if protected_paths.contains(&key) {
                return Err(CoreError::InvalidConfig(format!(
                    "提交计划异常：目标路径命中受保护输入文件：{}",
                    item.dst_path.display()
                )));
            }
            if !planned_keys.insert(key) {
                return Err(CoreError::InvalidConfig(format!(
                    "提交计划异常：同目录存在重复目标路径：{}",
                    item.dst_path.display()
                )));
            }
        }

        for item in plan {
            if let Some(msg) = item.log {
                logs.push(msg);
            }
            move_file_preserving_destination(
                &item.src_path,
                &item.dst_path,
                item.overwrite_existing,
            )?;
            if item.dst_path.is_file() {
                committed_by_key.insert(norm_file_key(&item.dst_path), item.dst_path);
            }
        }
    }

    let surviving: Vec<PathBuf> = committed_by_key
        .into_values()
        .filter(|p| p.is_file())
        .collect();
    stats.files_committed = surviving.len();
    stats.committed_paths = surviving;
    Ok(stats)
}

fn count_files_recursive(root: &Path) -> usize {
    if !root.is_dir() {
        return 0;
    }
    let mut count = 0usize;
    let mut stack = vec![root.to_path_buf()];
    while let Some(d) = stack.pop() {
        if let Ok(rd) = fs::read_dir(&d) {
            for e in rd.flatten() {
                if let Ok(m) = fs::symlink_metadata(e.path()) {
                    if m.is_dir() && !is_symlink_or_reparse(&m) {
                        stack.push(e.path());
                    } else if m.is_file() {
                        count += 1;
                    }
                }
            }
        }
    }
    count
}

fn file_fingerprint(path: &Path) -> Option<(u64, String)> {
    let size = fs::metadata(path).ok()?.len();
    let hash = if size <= 8 * 1024 * 1024 {
        sha256_file(path).ok()?
    } else {
        let mut f = fs::File::open(path).ok()?;
        let mut buf = vec![0u8; 64 * 1024];
        use std::io::Read;
        let n = f.read(&mut buf).ok()?;
        crate::pe::sha256_str(&hex::encode(&buf[..n]))
    };
    Some((size, hash))
}

fn is_protected_game_exe(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(
        name.as_str(),
        "game.exe" | "gamepro.exe" | "setup.exe" | "uninstall.exe" | "unins000.exe"
    ) {
        return true;
    }
    if let Ok(report) = detect_game(path) {
        if report.engine_id != EngineId::Unknown {
            return true;
        }
    }
    false
}

/// Scans ONLY the files newly committed by the current layer for nested archives,
/// split volumes, ENC wrappers, stego media (JPG/PNG/GIF/WebP/MP4/MKV), Apate, XOR/NOT,
/// and (for small batches) PE SFX overlays / `#` deep stream payloads.
fn find_inner_archives_in_files(
    candidates: &[PathBuf],
    exclude: &Path,
    protected_keys: &HashSet<String>,
    seen: &HashSet<(u64, String)>,
    settings: &UnpackSettings,
) -> Vec<PathBuf> {
    let exclude_canon = fs::canonicalize(exclude).ok();
    let small_batch = candidates.len() <= 10;
    let allowed_volume_keys: HashSet<String> = candidates.iter().map(|p| norm_file_key(p)).collect();
    let mut found = Vec::new();
    let mut seen_vol_sets = HashSet::new();

    for p in candidates {
        if protected_keys.contains(&norm_file_key(p)) {
            continue;
        }
        let meta = match fs::symlink_metadata(p) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if !meta.is_file() || is_symlink_or_reparse(&meta) {
            continue;
        }
        let size = meta.len();
        if size == 0 {
            continue;
        }
        if let Some(ref exc) = exclude_canon {
            if let Ok(c) = fs::canonicalize(p) {
                if &c == exc {
                    continue;
                }
            }
        }
        if let Some(fp) = file_fingerprint(p) {
            if seen.contains(&fp) {
                continue;
            }
        }
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| format!(".{}", s.to_ascii_lowercase()))
            .unwrap_or_default();
        if !settings.allow_package_unpack
            && matches!(
                ext.as_str(),
                ".apk" | ".aab" | ".ipa" | ".apkm" | ".docx" | ".xlsx" | ".pptx" | ".odt"
                    | ".ods" | ".odp" | ".epub" | ".jar" | ".war" | ".xpi" | ".crx" | ".vsix"
                    | ".nupkg" | ".whl"
            )
        {
            continue;
        }
        // Protect game asset packs from accidental unpacking
        if matches!(
            ext.as_str(),
            ".rpa" | ".xp3" | ".wolf" | ".rgssad" | ".rgss2a" | ".rgss3a" | ".dts" | ".rts"
                | ".asar" | ".pak" | ".pck" | ".obb" | ".unity3d" | ".assets"
        ) {
            continue;
        }
        if let Some(vset) = discover_volumes_in_set(p, Some(&allowed_volume_keys)) {
            if vset
                .entries
                .iter()
                .any(|(_, vp)| protected_keys.contains(&norm_file_key(vp)))
            {
                continue;
            }
            let dir_key = p
                .parent()
                .map(|d| d.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let key = format!("{dir_key}|{:?}|{}", vset.family, vset.stem.to_lowercase());
            if vset.missing_indices.is_empty()
                && !vset.has_external_siblings
                && seen_vol_sets.insert(key)
            {
                if let Some((_, first)) = vset.entries.first() {
                    found.push(first.clone());
                }
            }
            continue;
        }
        if parse_volume_name(p).is_some() {
            continue;
        }

        let mut head = [0u8; 512];
        let n = match fs::File::open(p).and_then(|mut f| {
            use std::io::Read;
            f.read(&mut head)
        }) {
            Ok(n) => n,
            Err(_) => continue,
        };
        let sn = sniff_container_head(&head[..n]);
        if matches!(
            sn,
            "zip" | "rar4" | "rar5" | "7z" | "gzip" | "bzip2" | "xz" | "zstd" | "cab" | "tar"
                | "penc" | "openssl_enc" | "aescrypt" | "fernet_enc"
        ) {
            found.push(p.clone());
            continue;
        }
        if matches!(sn, "jpeg" | "png" | "gif" | "riff" | "mp4" | "mkv") {
            if sn == "mkv" && size >= 256 && !detect_mkv_attachments(p).is_empty() {
                found.push(p.clone());
                continue;
            }
            let end = logical_end(p, &head[..n], size, sn);
            if end.saturating_add(16) < size && find_appended_payload(p, end, false).is_some() {
                found.push(p.clone());
                continue;
            }
            if find_apate_payload(p).is_some() {
                found.push(p.clone());
            }
            continue;
        }
        if sn == "pe" {
            if find_apate_payload(p).is_some() {
                found.push(p.clone());
                continue;
            }
            if small_batch && !is_protected_game_exe(p) && find_pe_overlay_payload(p).is_some() {
                found.push(p.clone());
            }
            continue;
        }
        if find_apate_payload(p).is_some() || detect_xor_obfuscation(p).is_some() {
            found.push(p.clone());
            continue;
        }
        if small_batch && find_appended_payload(p, 1024, true).is_some() {
            found.push(p.clone());
        }
    }
    found
}

fn should_skip_game_exe(path: &Path) -> bool {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(
        name.as_str(),
        "unins000.exe"
            | "uninstall.exe"
            | "setup.exe"
            | "config.exe"
            | "notification_helper.exe"
            | "crashreportclient.exe"
            | "unitycrashhandler64.exe"
            | "unitycrashhandler32.exe"
            | "vc_redist.x64.exe"
            | "vc_redist.x86.exe"
            | "dxsetup.exe"
            | "chromedriver.exe"
            | "nacl64.exe"
            | "payload.exe"
    ) {
        return true;
    }
    let path_low = path.to_string_lossy().to_ascii_lowercase();
    path_low.contains("\\redist\\")
        || path_low.contains("\\_commonredist\\")
        || path_low.contains("\\__macosx\\")
        || path_low.contains("\\directx\\")
}

pub(super) fn norm_file_key(path: &Path) -> String {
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
    stripped.to_lowercase()
}

fn collect_input_paths_with_volumes(path: &Path) -> Vec<PathBuf> {
    collect_input_paths_with_allowed_volumes(path, None)
}

fn collect_input_paths_with_allowed_volumes(
    path: &Path,
    allowed_volume_keys: Option<&HashSet<String>>,
) -> Vec<PathBuf> {
    if let Some(vset) = discover_volumes_in_set(path, allowed_volume_keys) {
        let mut out: Vec<PathBuf> = vset.entries.into_iter().map(|(_, p)| p).collect();
        let key = norm_file_key(path);
        if !out.iter().any(|p| norm_file_key(p) == key) {
            out.push(path.to_path_buf());
        }
        out
    } else {
        vec![path.to_path_buf()]
    }
}

fn scan_games_in_paths(paths: &[PathBuf]) -> Vec<DetectedGameCandidate> {
    let mut results = Vec::new();
    let mut checked = 0usize;
    for p in paths {
        if checked > 200 {
            break;
        }
        let meta = match fs::symlink_metadata(p) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if is_symlink_or_reparse(&meta) || !meta.is_file() {
            continue;
        }
        let is_exe = p
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.eq_ignore_ascii_case("exe"))
            .unwrap_or(false);
        if !is_exe || should_skip_game_exe(p) {
            continue;
        }
        checked += 1;
        if let Ok(report) = detect_game(p) {
            let recognized = report.engine_id != EngineId::Unknown;
            results.push(DetectedGameCandidate {
                exe_path: report.exe_path,
                title: report.title_guess,
                engine_id: report.engine_id,
                engine_detail: report.engine_detail,
                is_64_bit: report.arch == PeArch::X64,
                arch: report.arch,
                recognized,
            });
        }
    }
    results.sort_by(|a, b| {
        (!a.recognized)
            .cmp(&(!b.recognized))
            .then_with(|| a.title.cmp(&b.title))
    });
    results.truncate(20);
    results
}

/// Scans an extracted output directory for game executables (depth <= 4),
/// ranking recognized game engines first.
pub fn scan_games_in_dir(root: &Path) -> Vec<DetectedGameCandidate> {
    if !root.is_dir() {
        return Vec::new();
    }
    let mut results = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    let mut checked = 0usize;

    while let Some((dir, depth)) = stack.pop() {
        if depth > 4 || checked > 200 {
            continue;
        }
        let rd = match fs::read_dir(&dir) {
            Ok(r) => r,
            Err(_) => continue,
        };
        for entry in rd.flatten() {
            let p = entry.path();
            let meta = match fs::symlink_metadata(&p) {
                Ok(m) => m,
                Err(_) => continue,
            };
            if is_symlink_or_reparse(&meta) {
                continue;
            }
            if meta.is_dir() {
                if depth < 4 {
                    stack.push((p, depth + 1));
                }
                continue;
            }
            let is_exe = p
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.eq_ignore_ascii_case("exe"))
                .unwrap_or(false);
            if !is_exe || should_skip_game_exe(&p) {
                continue;
            }
            checked += 1;
            if let Ok(report) = detect_game(&p) {
                let recognized = report.engine_id != EngineId::Unknown;
                results.push(DetectedGameCandidate {
                    exe_path: report.exe_path,
                    title: report.title_guess,
                    engine_id: report.engine_id,
                    engine_detail: report.engine_detail,
                    is_64_bit: report.arch == PeArch::X64,
                    arch: report.arch,
                    recognized,
                });
            }
        }
    }

    results.sort_by(|a, b| {
        (!a.recognized)
            .cmp(&(!b.recognized))
            .then_with(|| a.title.cmp(&b.title))
    });
    results.truncate(20);
    results
}

struct LayerOutcome {
    ok: bool,
    needs_password: bool,
    blocked_package: bool,
    cancelled: bool,
    layers: usize,
    files_committed: usize,
    skipped_conflicts: usize,
    blocked_entries: usize,
    internal_duplicate_names: usize,
    password_used: String,
    engine_used: String,
    message: String,
    logs: Vec<String>,
    consumed_volumes: Vec<PathBuf>,
    committed_paths: Vec<PathBuf>,
}

fn mark_layer_cancelled(out: &mut LayerOutcome) {
    out.ok = false;
    out.needs_password = false;
    out.cancelled = true;
    out.message = "用户已取消任务".into();
}

fn extract_one_layer<F>(
    src: &Path,
    out_dir: &Path,
    settings: &UnpackSettings,
    engines: &[EngineInfo],
    dict_passwords: &[String],
    manual_pw: &str,
    conflict: ConflictPolicy,
    protected_paths: &HashSet<String>,
    protect_existing_on_overwrite: bool,
    allowed_volume_keys: Option<&HashSet<String>>,
    depth: usize,
    item_index: usize,
    item_total: usize,
    task_id: &str,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> LayerOutcome
where
    F: FnMut(UnpackProgressEvent),
{
    let file_name = src
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();
    let mut out = LayerOutcome {
        ok: false,
        needs_password: false,
        blocked_package: false,
        cancelled: false,
        layers: 0,
        files_committed: 0,
        skipped_conflicts: 0,
        blocked_entries: 0,
        internal_duplicate_names: 0,
        password_used: String::new(),
        engine_used: String::new(),
        message: String::new(),
        logs: Vec::new(),
        consumed_volumes: Vec::new(),
        committed_paths: Vec::new(),
    };

    if cancel.load(Ordering::Relaxed) {
        mark_layer_cancelled(&mut out);
        return out;
    }

    let analysis: AnalysisReport =
        match analyze_file_with_allowed_volumes(src, settings, engines, allowed_volume_keys) {
        Ok(a) => a,
        Err(e) => {
            if cancel.load(Ordering::Relaxed) {
                mark_layer_cancelled(&mut out);
            } else {
                out.message = format!("文件识别失败：{e}");
            }
            return out;
        }
    };

    if cancel.load(Ordering::Relaxed) {
        mark_layer_cancelled(&mut out);
        return out;
    }

    if analysis.package_blocked {
        out.blocked_package = true;
        out.message = analysis.detail;
        return out;
    }

    let mut working_path = src.to_path_buf();
    let mut current_kind = analysis.kind.clone();
    let mut prep_layers = 0usize;
    let _assembled_guard;
    let mut temp_prep_dir: Option<ScopedTempDir> = None;

    let mut effective_protected = protected_paths.clone();
    effective_protected.insert(norm_file_key(src));

    // ---- Stage 3: Preparation (split volumes / stego / SFX / Apate / MKV / ENC)
    if let Some(ref vinfo) = analysis.volume_info {
        if !vinfo.is_complete {
            out.message = vinfo
                .missing_message
                .clone()
                .unwrap_or_else(|| "分卷包不完整".into());
            return out;
        }
        on_progress(UnpackProgressEvent {
            task_id: task_id.into(),
            item_index,
            item_total,
            file_name: file_name.clone(),
            depth,
            stage: "prepare".into(),
            engine: "分卷重组".into(),
            percent: 5,
            message: format!("正在重组 {} 个分卷...", vinfo.found_count),
        });
        if cancel.load(Ordering::Relaxed) {
            mark_layer_cancelled(&mut out);
            return out;
        }
        if let Some(vset) = discover_volumes_in_set(src, allowed_volume_keys) {
            if !vset.missing_indices.is_empty() || vset.has_external_siblings {
                out.message = vset
                    .missing_message
                    .unwrap_or_else(|| "分卷包不完整或包含未选中的外部分卷".into());
                return out;
            }
            for (_, vp) in &vset.entries {
                effective_protected.insert(norm_file_key(vp));
                out.consumed_volumes.push(vp.clone());
            }
            match assemble_volumes_zero_copy(&vset) {
                Ok(assembled) => {
                    if cancel.load(Ordering::Relaxed) {
                        mark_layer_cancelled(&mut out);
                        return out;
                    }
                    out.logs.push(format!(
                        "已重组 {} 个分卷（{}）",
                        vinfo.found_count,
                        if assembled.zero_copy {
                            "零拷贝 NTFS 硬链接"
                        } else {
                            "临时拷贝"
                        }
                    ));
                    working_path = assembled.first_volume.clone();
                    prep_layers += 1;
                    _assembled_guard = Some(assembled);
                }
                Err(e) => {
                    if cancel.load(Ordering::Relaxed) {
                        mark_layer_cancelled(&mut out);
                    } else {
                        out.message = e.to_string();
                    }
                    return out;
                }
            }
        } else {
            _assembled_guard = None;
        }
    } else {
        _assembled_guard = None;
        if let Some(prep) = analysis.preps.first().copied() {
            match prep {
                PrepStep::MkvExtract => {
                    let mkv_eng = match engines
                        .iter()
                        .find(|e| e.available && e.kind == EngineKind::MkvExtract)
                    {
                        Some(e) => e,
                        None => {
                            out.message = "检测到 MKV 附件隐写，但未找到 mkvextract，请在「历史与引擎」中安装或配置 MKVToolNix".into();
                            return out;
                        }
                    };
                    let atts = detect_mkv_attachments(src);
                    let stage = match ScopedTempDir::create_near(out_dir, ".okm_stage_") {
                        Ok(s) => s,
                        Err(e) => {
                            out.message = e.to_string();
                            return out;
                        }
                    };
                    on_progress(UnpackProgressEvent {
                        task_id: task_id.into(),
                        item_index,
                        item_total,
                        file_name: file_name.clone(),
                        depth,
                        stage: "prepare".into(),
                        engine: mkv_eng.name.clone(),
                        percent: 25,
                        message: format!("正在提取 {} 个 MKV 附件...", atts.len()),
                    });
                    if cancel.load(Ordering::Relaxed) {
                        mark_layer_cancelled(&mut out);
                        return out;
                    }
                    match extract_mkv_attachments_via_engine(mkv_eng, src, stage.path(), &atts, cancel) {
                        Ok(cnt) => {
                            if cancel.load(Ordering::Relaxed) {
                                mark_layer_cancelled(&mut out);
                                return out;
                            }
                            let committed = match commit_staged_files_with_options(
                                stage.path(),
                                out_dir,
                                conflict,
                                analysis.size,
                                &effective_protected,
                                protect_existing_on_overwrite,
                                &mut out.logs,
                            ) {
                                Ok(c) => c,
                                Err(e) => {
                                    if cancel.load(Ordering::Relaxed) {
                                        mark_layer_cancelled(&mut out);
                                    } else {
                                        out.message = e.to_string();
                                    }
                                    return out;
                                }
                            };
                            out.ok = true;
                            out.cancelled = cancel.load(Ordering::Relaxed);
                            out.layers = 1;
                            out.files_committed = committed.files_committed;
                            out.skipped_conflicts = committed.skipped_conflicts;
                            out.blocked_entries = committed.blocked_entries;
                            out.engine_used = mkv_eng.name.clone();
                            out.committed_paths = committed.committed_paths;
                            out.logs.push(format!("已提取 {cnt} 个 MKV 附件"));
                            return out;
                        }
                        Err(e) => {
                            if cancel.load(Ordering::Relaxed) {
                                mark_layer_cancelled(&mut out);
                            } else {
                                out.message = e.to_string();
                            }
                            return out;
                        }
                    }
                }
                PrepStep::CarveTail | PrepStep::CarvePeOverlay | PrepStep::CarveStream => {
                    let td = match ScopedTempDir::create_near(out_dir, ".okm_tmp_") {
                        Ok(d) => d,
                        Err(e) => {
                            out.message = e.to_string();
                            return out;
                        }
                    };
                    let carved = td.path().join(format!("carved_{file_name}.bin"));
                    on_progress(UnpackProgressEvent {
                        task_id: task_id.into(),
                        item_index,
                        item_total,
                        file_name: file_name.clone(),
                        depth,
                        stage: "prepare".into(),
                        engine: "载荷剥离器".into(),
                        percent: 15,
                        message: analysis.detail.clone(),
                    });
                    if cancel.load(Ordering::Relaxed) {
                        mark_layer_cancelled(&mut out);
                        return out;
                    }
                    if let Err(e) = carve_tail(src, analysis.payload_offset, &carved, cancel) {
                        if cancel.load(Ordering::Relaxed) {
                            mark_layer_cancelled(&mut out);
                        } else {
                            out.message = e.to_string();
                        }
                        return out;
                    }
                    out.logs.push(analysis.detail.clone());
                    working_path = carved;
                    current_kind = if !analysis.real_archive_kind.is_empty() {
                        analysis.real_archive_kind.clone()
                    } else {
                        "unknown".into()
                    };
                    prep_layers += 1;
                    temp_prep_dir = Some(td);
                }
                PrepStep::ApateRestore => {
                    let ap = match find_apate_payload(src) {
                        Some(a) => a,
                        None => {
                            out.message = "Apate 伪装尾结构已损坏".into();
                            return out;
                        }
                    };
                    let td = match ScopedTempDir::create_near(out_dir, ".okm_tmp_") {
                        Ok(d) => d,
                        Err(e) => {
                            out.message = e.to_string();
                            return out;
                        }
                    };
                    let restored = td.path().join(format!("apate_{file_name}.bin"));
                    on_progress(UnpackProgressEvent {
                        task_id: task_id.into(),
                        item_index,
                        item_total,
                        file_name: file_name.clone(),
                        depth,
                        stage: "prepare".into(),
                        engine: "Apate 还原器".into(),
                        percent: 15,
                        message: analysis.detail.clone(),
                    });
                    if cancel.load(Ordering::Relaxed) {
                        mark_layer_cancelled(&mut out);
                        return out;
                    }
                    if let Err(e) = apate_restore(src, &ap, &restored, cancel) {
                        if cancel.load(Ordering::Relaxed) {
                            mark_layer_cancelled(&mut out);
                        } else {
                            out.message = e.to_string();
                        }
                        return out;
                    }
                    out.logs.push(analysis.detail.clone());
                    working_path = restored;
                    current_kind = ap.real_kind;
                    prep_layers += 1;
                    temp_prep_dir = Some(td);
                }
                PrepStep::DecryptPenc
                | PrepStep::DecryptOpenssl
                | PrepStep::DecryptAesCrypt
                | PrepStep::DecryptFernet
                | PrepStep::DecryptXor => {
                    let td = match ScopedTempDir::create_near(out_dir, ".okm_tmp_") {
                        Ok(d) => d,
                        Err(e) => {
                            out.message = e.to_string();
                            return out;
                        }
                    };
                    let dec_path = td.path().join(format!("{file_name}_decrypted.bin"));
                    on_progress(UnpackProgressEvent {
                        task_id: task_id.into(),
                        item_index,
                        item_total,
                        file_name: file_name.clone(),
                        depth,
                        stage: "decrypt".into(),
                        engine: analysis.label.clone(),
                        percent: 20,
                        message: format!("正在解密 {}...", analysis.label),
                    });
                    if cancel.load(Ordering::Relaxed) {
                        mark_layer_cancelled(&mut out);
                        return out;
                    }
                    match decrypt_enc_file(
                        src,
                        &analysis.kind,
                        &dec_path,
                        dict_passwords,
                        manual_pw,
                        cancel,
                    ) {
                        Ok(dec) => {
                            if cancel.load(Ordering::Relaxed) {
                                mark_layer_cancelled(&mut out);
                                return out;
                            }
                            out.logs.push(format!("已通过 {} 解密", dec.scheme));
                            out.password_used = dec.password_used;
                            // Inspect decrypted output: if it's an archive, continue extracting;
                            // otherwise commit the decrypted file directly.
                            let mut head = [0u8; 512];
                            let sn = fs::File::open(&dec_path)
                                .ok()
                                .and_then(|mut f| {
                                    use std::io::Read;
                                    f.read(&mut head).ok().map(|n| sniff_container_head(&head[..n]))
                                })
                                .unwrap_or("unknown");
                            if matches!(
                                sn,
                                "zip" | "rar4" | "rar5" | "7z" | "gzip" | "bzip2" | "xz" | "zstd"
                                    | "cab" | "tar"
                            ) {
                                working_path = dec_path;
                                current_kind = sn.into();
                                prep_layers += 1;
                                temp_prep_dir = Some(td);
                            } else {
                                if cancel.load(Ordering::Relaxed) {
                                    mark_layer_cancelled(&mut out);
                                    return out;
                                }
                                let target_name = file_name
                                    .strip_suffix(".enc")
                                    .or_else(|| file_name.strip_suffix(".aes"))
                                    .or_else(|| file_name.strip_suffix(".penc"))
                                    .map(|s| s.to_string())
                                    .unwrap_or_else(|| format!("{file_name}.decrypted"));
                                let final_name_path = td.path().join("single_out").join(target_name);
                                if let Some(p) = final_name_path.parent() {
                                    let _ = fs::create_dir_all(p);
                                }
                                let _ = fs::rename(&dec_path, &final_name_path);
                                let committed = match commit_staged_files_with_options(
                                    &td.path().join("single_out"),
                                    out_dir,
                                    conflict,
                                    analysis.size,
                                    &effective_protected,
                                    protect_existing_on_overwrite,
                                    &mut out.logs,
                                ) {
                                    Ok(c) => c,
                                    Err(e) => {
                                        if cancel.load(Ordering::Relaxed) {
                                            mark_layer_cancelled(&mut out);
                                        } else {
                                            out.message = e.to_string();
                                        }
                                        return out;
                                    }
                                };
                                out.ok = true;
                                out.cancelled = cancel.load(Ordering::Relaxed);
                                out.layers = 1;
                                out.files_committed = committed.files_committed;
                                out.skipped_conflicts = committed.skipped_conflicts;
                                out.blocked_entries = committed.blocked_entries;
                                out.engine_used = dec.scheme;
                                out.committed_paths = committed.committed_paths;
                                return out;
                            }
                        }
                        Err(e) => {
                            let msg = e.to_string();
                            if cancel.load(Ordering::Relaxed) {
                                out.cancelled = true;
                                out.message = "用户已取消任务".into();
                            } else if let Some(label) = msg.strip_prefix("NEED_PASSWORD:") {
                                out.needs_password = true;
                                out.message = format!("密码字典均未匹配此 {label}，请手动输入密码");
                            } else {
                                out.message = msg;
                            }
                            return out;
                        }
                    }
                }
                PrepStep::SplitAssemble => {}
            }
        }
    }

    if cancel.load(Ordering::Relaxed) {
        mark_layer_cancelled(&mut out);
        return out;
    }

    // ---- Stage 4: Password resolution (always probe encryption first so manual_pw is never forced onto unencrypted layers)
    let is_zip = matches!(current_kind.as_str(), "zip" | "zip_empty" | "zip_spanned");
    let mut effective_candidates: Vec<String> = Vec::new();
    if !manual_pw.is_empty() {
        effective_candidates.push(manual_pw.to_string());
    }
    if !out.password_used.is_empty() && !effective_candidates.iter().any(|c| c == &out.password_used) {
        effective_candidates.push(out.password_used.clone());
    }
    for pw in dict_passwords {
        if !effective_candidates.iter().any(|c| c == pw) {
            effective_candidates.push(pw.clone());
        }
    }

    let chosen_password = if is_zip && analysis.volume_info.is_none() {
        on_progress(UnpackProgressEvent {
            task_id: task_id.into(),
            item_index,
            item_total,
            file_name: file_name.clone(),
            depth,
            stage: "password".into(),
            engine: "ZIP 内存多核验密".into(),
            percent: 25,
            message: "正在内存并发核验 ZIP 密码字典...".into(),
        });
        if cancel.load(Ordering::Relaxed) {
            mark_layer_cancelled(&mut out);
            return out;
        }
        match probe_zip_password_parallel(&working_path, &effective_candidates, cancel) {
            Ok(ZipProbeResult::NotEncrypted) => {
                if cancel.load(Ordering::Relaxed) {
                    mark_layer_cancelled(&mut out);
                    return out;
                }
                String::new()
            }
            Ok(ZipProbeResult::Matched(pw)) => {
                if cancel.load(Ordering::Relaxed) {
                    mark_layer_cancelled(&mut out);
                    return out;
                }
                pw
            }
            Ok(ZipProbeResult::NotFound) => {
                if cancel.load(Ordering::Relaxed) {
                    mark_layer_cancelled(&mut out);
                } else {
                    out.needs_password = true;
                    out.message = if !manual_pw.is_empty() {
                        "密码错误，且密码字典均未匹配此加密 ZIP，请重新输入密码".into()
                    } else {
                        "密码字典均未匹配此加密 ZIP，请手动输入密码".into()
                    };
                }
                return out;
            }
            Err(_) => {
                if cancel.load(Ordering::Relaxed) {
                    mark_layer_cancelled(&mut out);
                    return out;
                }
                // Carved/spanned ZIP might not be readable by standalone parser; fall through to engine
                manual_pw.to_string()
            }
        }
    } else if matches!(
        current_kind.as_str(),
        "rar4" | "rar5" | "7z" | "split_volume"
    ) {
        on_progress(UnpackProgressEvent {
            task_id: task_id.into(),
            item_index,
            item_total,
            file_name: file_name.clone(),
            depth,
            stage: "password".into(),
            engine: "多核头部探测".into(),
            percent: 25,
            message: "正在并发探测压缩包密码...".into(),
        });
        if cancel.load(Ordering::Relaxed) {
            mark_layer_cancelled(&mut out);
            return out;
        }
        match probe_engine_password_parallel(
            engines,
            &working_path,
            &current_kind,
            &effective_candidates,
            cancel,
        ) {
            EngineProbeResult::NotEncrypted => {
                if cancel.load(Ordering::Relaxed) {
                    mark_layer_cancelled(&mut out);
                    return out;
                }
                String::new()
            }
            EngineProbeResult::Matched(pw) => {
                if cancel.load(Ordering::Relaxed) {
                    mark_layer_cancelled(&mut out);
                    return out;
                }
                pw
            }
            EngineProbeResult::NotFound => {
                if cancel.load(Ordering::Relaxed) {
                    mark_layer_cancelled(&mut out);
                } else {
                    let fmt_name = if current_kind == "rar4" || current_kind == "rar5" {
                        "RAR"
                    } else if current_kind == "7z" {
                        "7Z"
                    } else {
                        "压缩包"
                    };
                    out.needs_password = true;
                    out.message = if !manual_pw.is_empty() {
                        format!("密码错误，且密码字典均未匹配此加密 {fmt_name}，请重新输入密码")
                    } else {
                        format!("密码字典均未匹配此加密 {fmt_name}，请手动输入密码")
                    };
                }
                return out;
            }
        }
    } else {
        String::new()
    };

fn summarize_engine_error(output: &str) -> String {
    let mut last_non_empty = "";
    for raw in output.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        last_non_empty = line;
        let low = line.to_ascii_lowercase();
        if low.contains("open error:")
            || low.contains("error:")
            || low.contains("can not open")
            || low.contains("cannot open")
        {
            return line.to_string();
        }
    }
    if last_non_empty.is_empty() {
        output.trim().to_string()
    } else {
        last_non_empty.to_string()
    }
}

    if cancel.load(Ordering::Relaxed) {
        mark_layer_cancelled(&mut out);
        return out;
    }

    // ---- Stage 5: Extract into isolated staging directory
    let stage = match ScopedTempDir::create_near(out_dir, ".okm_stage_") {
        Ok(s) => s,
        Err(e) => {
            out.message = format!("创建暂存目录失败：{e}");
            return out;
        }
    };

    // Strict Zip-Slip safety: if a standalone ZIP (including carved/restored ZIPs) has any
    // unsafe entry (or symlink), force our clean-room Rust extractor which strictly blocks and reports them.
    let mut has_unsafe_zip_entries = analysis.has_unsafe_entries;
    if !has_unsafe_zip_entries && is_zip && analysis.volume_info.is_none() && prep_layers > 0 {
        has_unsafe_zip_entries = crate::unpacker::zip_fast::parse_zip_entries(&working_path)
            .map(|es| es.iter().any(|e| e.is_zip_slip || e.is_symlink))
            .unwrap_or(false);
    }
    let (zip_dup_count, zip_builtin_ok) = if is_zip && analysis.volume_info.is_none() {
        analyze_zip_duplicates(&working_path)
    } else {
        (0, false)
    };
    let mut expected_regular_files: Option<usize> = if is_zip && analysis.volume_info.is_none() {
        crate::unpacker::zip_fast::parse_zip_entries(&working_path)
            .ok()
            .map(|es| {
                es.iter()
                    .filter(|e| !e.is_dir && !e.is_symlink && !e.is_zip_slip)
                    .count()
            })
    } else {
        None
    };
    let mut non_zip_dup_count = 0usize;
    if !is_zip && analysis.volume_info.is_none() {
        if let Some(sz) = engines
            .iter()
            .find(|e| e.available && e.kind == EngineKind::SevenZip)
        {
            if let Ok(listing) = crate::unpacker::engines::list_archive_7z_summary(
                sz,
                &working_path,
                &chosen_password,
                &current_kind,
                Duration::from_secs(10),
            ) {
                if listing.truncated {
                    out.logs.push(format!(
                        "提示：归档条目超过 {} 项，重名成员预检仅扫描前 {} 项（总计 {} 项）",
                        crate::unpacker::engines::MAX_TECH_LIST_ENTRIES,
                        listing.entries.len(),
                        listing.total_entries
                    ));
                } else {
                    expected_regular_files = Some(listing.non_dir_non_link_entries);
                }
                let mut seen_paths = HashSet::new();
                for e in &listing.entries {
                    if e.is_folder || e.is_link {
                        continue;
                    }
                    let key = crate::unpacker::zip_fast::norm_member_rel_key(&e.path);
                    if !key.is_empty() && !seen_paths.insert(key) {
                        non_zip_dup_count += 1;
                    }
                }
            }
        }
    }
    let force_builtin_for_dups =
        zip_dup_count > 0 && conflict != ConflictPolicy::Overwrite && zip_builtin_ok;
    let force_builtin_zip = is_zip
        && analysis.volume_info.is_none()
        && (has_unsafe_zip_entries || force_builtin_for_dups);

    let mut extracted = false;
    let mut last_wrong_pw = false;
    let mut last_err = String::new();
    let archive_size = fs::metadata(&working_path).map(|m| m.len()).unwrap_or(1);

    if force_builtin_zip {
        on_progress(UnpackProgressEvent {
            task_id: task_id.into(),
            item_index,
            item_total,
            file_name: file_name.clone(),
            depth,
            stage: "extract".into(),
            engine: "Built-in Rust ZIP".into(),
            percent: 50,
            message: if has_unsafe_zip_entries {
                "检测到潜在路径穿越条目，已切换内置安全解压器严格拦截...".into()
            } else {
                "检测到归档内存在重名成员，已切换内置安全解压器按策略保留...".into()
            },
        });
        if cancel.load(Ordering::Relaxed) {
            mark_layer_cancelled(&mut out);
            return out;
        }
        match extract_zip_builtin_with_policy(
            &working_path,
            stage.path(),
            &chosen_password,
            conflict,
            cancel,
        ) {
            Ok(rep) => {
                if cancel.load(Ordering::Relaxed) {
                    mark_layer_cancelled(&mut out);
                    return out;
                }
                for name in rep.blocked_names {
                    out.logs.push(format!("已严格拦截越界/链接条目：{name}"));
                }
                out.logs.extend(rep.duplicate_logs);
                out.blocked_entries += rep.blocked_entries;
                out.skipped_conflicts += rep.skipped_conflicts;
                if conflict == ConflictPolicy::Overwrite {
                    out.internal_duplicate_names += rep.internal_duplicate_names;
                }
                out.engine_used = "Built-in Rust ZIP".into();
                extracted = true;
            }
            Err(e) => {
                if cancel.load(Ordering::Relaxed) {
                    mark_layer_cancelled(&mut out);
                    return out;
                }
                last_err = e.to_string();
                if last_err.to_ascii_lowercase().contains("wrong password") {
                    last_wrong_pw = true;
                }
            }
        }
    }

    if !extracted && !cancel.load(Ordering::Relaxed) {
        let is_rar = current_kind == "rar4" || current_kind == "rar5";
        let mut ordered_engines: Vec<&EngineInfo> = Vec::new();
        if is_rar {
            for kind in [EngineKind::UnRar, EngineKind::WinRar, EngineKind::SevenZip] {
                if let Some(e) = engines.iter().find(|e| e.available && e.kind == kind) {
                    ordered_engines.push(e);
                }
            }
        } else {
            for kind in [EngineKind::SevenZip, EngineKind::Bsdtar, EngineKind::BuiltinZip] {
                if let Some(e) = engines.iter().find(|e| e.available && e.kind == kind) {
                    ordered_engines.push(e);
                }
            }
        }

        for engine in ordered_engines {
            if cancel.load(Ordering::Relaxed) {
                mark_layer_cancelled(&mut out);
                return out;
            }
            if engine.kind == EngineKind::Bsdtar && !chosen_password.is_empty() {
                continue;
            }
            if engine.kind == EngineKind::BuiltinZip {
                if !is_zip || analysis.volume_info.is_some() {
                    continue;
                }
                on_progress(UnpackProgressEvent {
                    task_id: task_id.into(),
                    item_index,
                    item_total,
                    file_name: file_name.clone(),
                    depth,
                    stage: "extract".into(),
                    engine: "Built-in Rust ZIP".into(),
                    percent: 55,
                    message: "使用内置 Rust ZIP 兜底解压...".into(),
                });
                if cancel.load(Ordering::Relaxed) {
                    mark_layer_cancelled(&mut out);
                    return out;
                }
                match extract_zip_builtin_with_policy(
                    &working_path,
                    stage.path(),
                    &chosen_password,
                    conflict,
                    cancel,
                ) {
                    Ok(rep) => {
                        if cancel.load(Ordering::Relaxed) {
                            mark_layer_cancelled(&mut out);
                            return out;
                        }
                        for name in rep.blocked_names {
                            out.logs.push(format!("已严格拦截越界/链接条目：{name}"));
                        }
                        out.logs.extend(rep.duplicate_logs);
                        out.blocked_entries += rep.blocked_entries;
                        out.skipped_conflicts += rep.skipped_conflicts;
                        if conflict == ConflictPolicy::Overwrite {
                            out.internal_duplicate_names += rep.internal_duplicate_names;
                        }
                        out.engine_used = "Built-in Rust ZIP".into();
                        extracted = true;
                        break;
                    }
                    Err(e) => {
                        if cancel.load(Ordering::Relaxed) {
                            mark_layer_cancelled(&mut out);
                            return out;
                        }
                        last_err = e.to_string();
                        if last_err.to_ascii_lowercase().contains("wrong password") {
                            last_wrong_pw = true;
                            break;
                        }
                    }
                }
                continue;
            }

            let args = build_extract_args(
                engine,
                &working_path,
                stage.path(),
                &chosen_password,
                &current_kind,
            );
            let mut last_pct: i16 = -1;
            let res = run_engine_process(
                &engine.path,
                &args,
                cancel,
                Some(Duration::from_secs(3600)),
                true,
                |line| {
                    if let Some(pct) = parse_7z_percent(line) {
                        if (pct as i16 - last_pct).abs() >= 2 || pct == 100 {
                            last_pct = pct as i16;
                            on_progress(UnpackProgressEvent {
                                task_id: task_id.into(),
                                item_index,
                                item_total,
                                file_name: file_name.clone(),
                                depth,
                                stage: "extract".into(),
                                engine: engine.name.clone(),
                                percent: pct,
                                message: format!("正在释放文件 ({pct}%)..."),
                            });
                        }
                    }
                    !cancel.load(Ordering::Relaxed)
                },
            );
            match res {
                Ok(proc_res) => {
                    if proc_res.cancelled || cancel.load(Ordering::Relaxed) {
                        mark_layer_cancelled(&mut out);
                        return out;
                    }
                    if proc_res.aborted_wrong_pw {
                        last_wrong_pw = true;
                        last_err = "密码错误".into();
                        break;
                    }
                    if proc_res.exit_code == 0 {
                        out.engine_used = engine.name.clone();
                        extracted = true;
                        break;
                    }
                    last_err = proc_res.output;
                }
                Err(e) => {
                    if cancel.load(Ordering::Relaxed) {
                        mark_layer_cancelled(&mut out);
                        return out;
                    }
                    last_err = e.to_string();
                }
            }
        }
    }

    drop(temp_prep_dir);
    drop(_assembled_guard);

    if !extracted {
        if cancel.load(Ordering::Relaxed) {
            mark_layer_cancelled(&mut out);
            return out;
        }
        if last_wrong_pw || crate::unpacker::engines::line_has_wrong_password(&last_err) {
            out.needs_password = true;
            out.message = "密码错误，请重新输入密码".into();
        } else {
            out.message = if last_err.trim().is_empty() {
                "未找到可用的底层解压引擎或压缩包结构已损坏".into()
            } else {
                format!("解压失败：{}", summarize_engine_error(&last_err))
            };
        }
        return out;
    }

    if cancel.load(Ordering::Relaxed) {
        mark_layer_cancelled(&mut out);
        return out;
    }

    // Guard source deletion if an external engine extracted an archive with duplicate members.
    if out.engine_used != "Built-in Rust ZIP" && zip_dup_count > 0 {
        out.internal_duplicate_names += zip_dup_count;
        out.logs.push(format!(
            "警告：ZIP 归档内存在 {zip_dup_count} 个重名成员，无法保证外部引擎保留全部副本，已禁止自动删除源压缩包"
        ));
    }
    if non_zip_dup_count > 0 {
        out.internal_duplicate_names += non_zip_dup_count;
        out.logs.push(format!(
            "警告：归档内存在 {non_zip_dup_count} 个重名成员，已禁止自动删除源压缩包"
        ));
    }
    if out.engine_used != "Built-in Rust ZIP" {
        if let Some(expected) = expected_regular_files {
            let actual = count_files_recursive(stage.path());
            if actual < expected {
                let missing = expected - actual;
                out.internal_duplicate_names += missing;
                out.logs.push(format!(
                    "警告：外部引擎暂存文件数（{actual}）少于归档预期常规文件数（{expected}），可能存在文件系统重名覆盖或丢弃，已禁止自动删除源压缩包"
                ));
            }
        }
    }

    // Commit staged files into out_dir with strict Zip-Slip & symlink guard
    match commit_staged_files_with_options(
        stage.path(),
        out_dir,
        conflict,
        archive_size,
        &effective_protected,
        protect_existing_on_overwrite,
        &mut out.logs,
    ) {
        Ok(stats) => {
            out.ok = true;
            out.cancelled = cancel.load(Ordering::Relaxed);
            out.layers = prep_layers + 1;
            out.files_committed = stats.files_committed;
            out.skipped_conflicts += stats.skipped_conflicts;
            out.blocked_entries += stats.blocked_entries;
            out.committed_paths = stats.committed_paths;
            if !chosen_password.is_empty() {
                out.password_used = chosen_password;
            }
            if !out.engine_used.is_empty() {
                out.logs.push(format!("引擎：{}", out.engine_used));
            }
        }
        Err(e) => {
            if cancel.load(Ordering::Relaxed) {
                mark_layer_cancelled(&mut out);
            } else {
                out.message = e.to_string();
            }
        }
    }

    out
}

pub(super) fn collect_batch_protected_keys(
    input_paths: &[PathBuf],
    targets: &[PathBuf],
    renamed_groups: &[Vec<PathBuf>],
) -> HashSet<String> {
    let mut keys = HashSet::new();
    let mut insert_with_volumes = |path: &Path| {
        for p in collect_input_paths_with_volumes(path) {
            keys.insert(norm_file_key(&p));
        }
    };
    for p in input_paths {
        if !p.is_dir() {
            insert_with_volumes(p);
        }
    }
    for t in targets {
        insert_with_volumes(t);
    }
    for group in renamed_groups {
        for p in group {
            insert_with_volumes(p);
        }
    }
    keys
}

/// Full 6-stage recursive smart unpacker pipeline for a single input path (or split volume head).
pub fn extract_universal<F>(
    src: &Path,
    req: &ExtractRequest,
    settings: &UnpackSettings,
    engines: &[EngineInfo],
    dict_passwords: &[String],
    item_index: usize,
    item_total: usize,
    task_id: &str,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> SingleExtractResult
where
    F: FnMut(UnpackProgressEvent),
{
    extract_universal_with_protected(
        src,
        req,
        settings,
        engines,
        dict_passwords,
        &HashSet::new(),
        &HashSet::new(),
        false,
        None,
        item_index,
        item_total,
        task_id,
        cancel,
        &mut on_progress,
    )
}

#[allow(clippy::too_many_arguments)]
fn extract_universal_with_protected<F>(
    src: &Path,
    req: &ExtractRequest,
    settings: &UnpackSettings,
    engines: &[EngineInfo],
    dict_passwords: &[String],
    extra_protected_keys: &HashSet<String>,
    dynamic_protected_keys: &HashSet<String>,
    protect_existing_on_overwrite: bool,
    session_store: Option<&mut ResumeSessionStore>,
    item_index: usize,
    item_total: usize,
    task_id: &str,
    cancel: &AtomicBool,
    on_progress: &mut F,
) -> SingleExtractResult
where
    F: FnMut(UnpackProgressEvent),
{
    let t0 = Instant::now();
    let file_name = src
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string();

    let mut eff_settings = settings.clone();
    eff_settings.allow_package_unpack = req.allow_package_unpack;

    let out_root = req
        .out_root
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let mut out_dir = resolve_output_dir(src, out_root.as_deref(), req.naming, req.subfolder);
    if !req.reuse_exact_out_dir && (out_root.is_none() || req.subfolder) {
        out_dir = unique_dir(out_dir);
    }

    let mut result = SingleExtractResult {
        src_path: src.to_string_lossy().into_owned(),
        source_paths: Vec::new(),
        file_name: file_name.clone(),
        output_dir: out_dir.to_string_lossy().into_owned(),
        ok: false,
        needs_password: false,
        inner_paused: false,
        pending_password_paths: Vec::new(),
        resume_token: None,
        blocked_package: false,
        cancelled: false,
        layers: 0,
        files: 0,
        skipped_conflicts: 0,
        blocked_entries: 0,
        elapsed_sec: 0.0,
        password_used: String::new(),
        passwords_hit: Vec::new(),
        engine_used: String::new(),
        message: String::new(),
        logs: Vec::new(),
        detected_games: Vec::new(),
    };

    let created_out_dir = !out_dir.exists();
    let max_depth = req.max_depth.clamp(1, 10);
    let src_targets: Vec<(PathBuf, Option<(u64, String)>)> = collect_input_paths_with_volumes(src)
        .into_iter()
        .map(|p| {
            let fp = file_fingerprint(&p);
            (p, fp)
        })
        .collect();
    result.source_paths = src_targets
        .iter()
        .map(|(p, _)| p.to_string_lossy().into_owned())
        .collect();
    let mut root_protected_keys: HashSet<String> = extra_protected_keys.clone();
    for (p, _) in &src_targets {
        root_protected_keys.insert(norm_file_key(p));
    }
    let mut current = vec![src.to_path_buf()];
    let mut current_allowed_volumes: Option<HashSet<String>> = None;
    let mut layer_dict: Vec<String> = dict_passwords.to_vec();
    let mut seen_fingerprints: HashSet<(u64, String)> = HashSet::new();
    let mut committed_final: HashMap<String, PathBuf> = HashMap::new();
    let mut total_internal_duplicates = 0usize;
    let mut paused_pending_keys: HashSet<String> = HashSet::new();
    for (_, fp) in &src_targets {
        if let Some(fp) = fp {
            seen_fingerprints.insert(fp.clone());
        }
    }

    for depth in 1..=max_depth {
        if cancel.load(Ordering::Relaxed) {
            result.cancelled = true;
            result.message = "用户已取消任务".into();
            break;
        }
        let mut progressed = false;
        let mut consumed_inner: Vec<(PathBuf, Option<(u64, String)>)> = Vec::new();
        let mut layer_committed_files: Vec<PathBuf> = Vec::new();
        let mut layer_protected_keys: HashSet<String> = root_protected_keys.clone();
        layer_protected_keys.extend(dynamic_protected_keys.iter().cloned());
        layer_protected_keys.extend(paused_pending_keys.iter().cloned());
        let mut layer_input_fps: HashMap<String, (u64, String)> = HashMap::new();
        for item in &current {
            for p in collect_input_paths_with_allowed_volumes(
                item,
                current_allowed_volumes.as_ref(),
            ) {
                let k = norm_file_key(&p);
                layer_protected_keys.insert(k.clone());
                if let Some(fp) = file_fingerprint(&p) {
                    layer_input_fps.insert(k, fp);
                }
            }
        }

        for item in &current {
            if cancel.load(Ordering::Relaxed) {
                result.cancelled = true;
                result.message = "用户已取消任务".into();
                break;
            }
            let one = extract_one_layer(
                item,
                &out_dir,
                &eff_settings,
                engines,
                &layer_dict,
                req.manual_password.as_str(),
                req.conflict,
                &layer_protected_keys,
                protect_existing_on_overwrite,
                current_allowed_volumes.as_ref(),
                depth,
                item_index,
                item_total,
                task_id,
                cancel,
                on_progress,
            );
            result.logs.extend(one.logs);
            result.skipped_conflicts += one.skipped_conflicts;
            result.blocked_entries += one.blocked_entries;
            total_internal_duplicates += one.internal_duplicate_names;

            if !one.ok {
                if one.cancelled || cancel.load(Ordering::Relaxed) {
                    result.cancelled = true;
                    result.message = if one.message.is_empty() {
                        "用户已取消任务".into()
                    } else {
                        one.message
                    };
                    if depth == 1 {
                        result.elapsed_sec = (t0.elapsed().as_secs_f64() * 100.0).round() / 100.0;
                        if created_out_dir && count_files_recursive(&out_dir) == 0 {
                            let _ = fs::remove_dir_all(&out_dir);
                        }
                        return result;
                    }
                    break;
                }
                if depth == 1 {
                    result.needs_password = one.needs_password;
                    if one.needs_password {
                        result
                            .pending_password_paths
                            .push(src.to_string_lossy().into_owned());
                    }
                    result.blocked_package = one.blocked_package;
                    result.cancelled = false;
                    result.message = one.message;
                    result.elapsed_sec = (t0.elapsed().as_secs_f64() * 100.0).round() / 100.0;
                    if created_out_dir && count_files_recursive(&out_dir) == 0 {
                        let _ = fs::remove_dir_all(&out_dir);
                    }
                    return result;
                }
                if one.needs_password {
                    result.needs_password = true;
                    result.inner_paused = true;
                    result
                        .pending_password_paths
                        .push(item.to_string_lossy().into_owned());
                    for p in collect_input_paths_with_allowed_volumes(
                        item,
                        current_allowed_volumes.as_ref(),
                    ) {
                        paused_pending_keys.insert(norm_file_key(&p));
                    }
                    result
                        .logs
                        .push(format!("内层文件需要密码（等待续解）：{}", item.display()));
                } else {
                    result
                        .logs
                        .push(format!("内层归档跳过（{}）：{}", item.display(), one.message));
                }
                continue;
            }

            progressed = true;
            result.layers += one.layers;
            for cp in &one.committed_paths {
                committed_final.insert(norm_file_key(cp), cp.clone());
            }
            layer_committed_files.extend(one.committed_paths);
            if !one.password_used.is_empty() {
                if result.password_used.is_empty() {
                    result.password_used = one.password_used.clone();
                }
                if !result.passwords_hit.iter().any(|p| p == &one.password_used) {
                    result.passwords_hit.push(one.password_used.clone());
                }
                if !layer_dict.iter().any(|p| p == &one.password_used) {
                    layer_dict.insert(0, one.password_used);
                }
            }
            if result.engine_used.is_empty() && !one.engine_used.is_empty() {
                result.engine_used = one.engine_used;
            }

            if one.cancelled || cancel.load(Ordering::Relaxed) {
                result.cancelled = true;
                result.message = "用户已取消任务".into();
                break;
            }

            // Schedule ONLY cleanly extracted inner archives (no skipped conflicts or blocked entries)
            if depth > 1 {
                if one.ok
                    && !one.cancelled
                    && !cancel.load(Ordering::Relaxed)
                    && one.skipped_conflicts == 0
                    && one.blocked_entries == 0
                    && one.internal_duplicate_names == 0
                {
                    let targets = if !one.consumed_volumes.is_empty() {
                        one.consumed_volumes
                    } else {
                        vec![item.clone()]
                    };
                    for t in targets {
                        let k = norm_file_key(&t);
                        let fp = layer_input_fps.get(&k).cloned();
                        consumed_inner.push((t, fp));
                    }
                } else {
                    result.logs.push(format!(
                        "保留内层原包（{}）：跳过冲突 {} 项，拦截 {} 项，重名成员 {} 项",
                        item.display(),
                        one.skipped_conflicts,
                        one.blocked_entries,
                        one.internal_duplicate_names
                    ));
                }
            }
        }

        if cancel.load(Ordering::Relaxed) {
            result.cancelled = true;
            result.message = "用户已取消任务".into();
        }
        if result.cancelled || !progressed {
            break;
        }

        // Delete consumed inner archives AFTER the entire layer completes, verifying file identity
        let layer_committed_keys: HashSet<String> = layer_committed_files
            .iter()
            .map(|p| norm_file_key(p))
            .collect();
        for (inner, expected_fp) in consumed_inner {
            if cancel.load(Ordering::Relaxed) {
                result.cancelled = true;
                result.message = "用户已取消任务".into();
                break;
            }
            let inner_key = norm_file_key(&inner);
            if root_protected_keys.contains(&inner_key)
                || dynamic_protected_keys.contains(&inner_key)
                || paused_pending_keys.contains(&inner_key)
                || layer_committed_keys.contains(&inner_key)
            {
                continue;
            }
            let identity_matches = expected_fp
                .as_ref()
                .is_some_and(|exp| file_fingerprint(&inner).as_ref() == Some(exp));
            if !identity_matches {
                continue;
            }
            if fs::remove_file(&inner).is_ok() {
                committed_final.remove(&inner_key);
            }
        }

        if result.cancelled || cancel.load(Ordering::Relaxed) {
            result.cancelled = true;
            result.message = "用户已取消任务".into();
            break;
        }

        if !req.recursive || depth == max_depth {
            break;
        }

        let mut scan_protected_keys = root_protected_keys.clone();
        scan_protected_keys.extend(dynamic_protected_keys.iter().cloned());
        scan_protected_keys.extend(paused_pending_keys.iter().cloned());
        let next_round = find_inner_archives_in_files(
            &layer_committed_files,
            src,
            &scan_protected_keys,
            &seen_fingerprints,
            &eff_settings,
        );
        if cancel.load(Ordering::Relaxed) {
            result.cancelled = true;
            result.message = "用户已取消任务".into();
            break;
        }
        if next_round.is_empty() {
            break;
        }
        for p in &next_round {
            if let Some(fp) = file_fingerprint(p) {
                seen_fingerprints.insert(fp);
            }
        }
        current_allowed_volumes = Some(layer_committed_keys);
        current = next_round;
    }

    result.elapsed_sec = (t0.elapsed().as_secs_f64() * 100.0).round() / 100.0;
    if cancel.load(Ordering::Relaxed) {
        result.cancelled = true;
    }
    if result.cancelled {
        let final_paths: Vec<PathBuf> = committed_final
            .into_values()
            .filter(|p| p.is_file())
            .collect();
        result.ok = false;
        result.inner_paused = false;
        result.needs_password = false;
        result.pending_password_paths.clear();
        result.files = final_paths.len();
        result.message = if result.layers > 0 {
            format!(
                "任务已取消（已解出前 {} 层、{} 个文件，原压缩包已保留）",
                result.layers, result.files
            )
        } else {
            "用户已取消任务".into()
        };
        if created_out_dir && count_files_recursive(&out_dir) == 0 {
            let _ = fs::remove_dir_all(&out_dir);
        }
    } else if result.inner_paused {
        let final_paths: Vec<PathBuf> = committed_final
            .into_values()
            .filter(|p| p.is_file())
            .collect();
        result.ok = false;
        result.files = final_paths.len();
        let mut pending_keys: HashSet<String> = HashSet::new();
        let mut pending_raw_paths: HashMap<String, String> = HashMap::new();
        for p in &result.pending_password_paths {
            let pk = norm_file_key(Path::new(p));
            pending_keys.insert(pk.clone());
            pending_raw_paths.insert(pk, p.clone());
        }
        let mut session_protected = root_protected_keys.clone();
        for pk in &pending_keys {
            session_protected.remove(pk);
        }
        let out_dir_key = norm_file_key(&out_dir);
        let token = if let Some(store) = session_store {
            store.register_with_raw_paths(session_protected, pending_keys, pending_raw_paths, out_dir_key)
        } else if let Ok(mut reg) = resume_registry().lock() {
            reg.register_with_raw_paths(session_protected, pending_keys, pending_raw_paths, out_dir_key)
        } else {
            Uuid::new_v4().to_string()
        };
        result.resume_token = Some(token);
        let names: Vec<String> = result
            .pending_password_paths
            .iter()
            .filter_map(|p| Path::new(p).file_name().and_then(|s| s.to_str()).map(|s| s.to_string()))
            .collect();
        result.message = format!(
            "已解开前 {} 层，但内层文件（{}）已加密且未命中密码字典，请输入密码继续贯穿解压",
            result.layers,
            names.join("、")
        );
    } else if result.layers > 0 {
        let can_delete_source = result.skipped_conflicts == 0
            && result.blocked_entries == 0
            && total_internal_duplicates == 0;
        let mut aborted_by_cancel = false;
        let mut deleted_any_source = false;
        if req.delete_source_on_success {
            if can_delete_source {
                for (sp, expected_fp) in &src_targets {
                    if cancel.load(Ordering::Relaxed) {
                        aborted_by_cancel = true;
                        break;
                    }
                    let identity_matches = expected_fp
                        .as_ref()
                        .is_some_and(|exp| file_fingerprint(sp).as_ref() == Some(exp));
                    if !identity_matches {
                        continue;
                    }
                    let sp_key = norm_file_key(sp);
                    if fs::remove_file(sp).is_ok() {
                        deleted_any_source = true;
                        committed_final.remove(&sp_key);
                    }
                }
            } else {
                result.logs.push(format!(
                    "已保留原压缩包（{}）：跳过冲突 {} 项，拦截 {} 项，重名成员 {} 项",
                    src.display(),
                    result.skipped_conflicts,
                    result.blocked_entries,
                    total_internal_duplicates
                ));
            }
        }
        let final_paths: Vec<PathBuf> = committed_final
            .into_values()
            .filter(|p| p.is_file())
            .collect();
        result.files = final_paths.len();
        if aborted_by_cancel {
            result.cancelled = true;
            result.ok = false;
            result.message = if deleted_any_source {
                format!(
                    "任务已取消（已解出前 {} 层、{} 个文件，部分源分卷清理已中止）",
                    result.layers, result.files
                )
            } else {
                format!(
                    "任务已取消（已解出前 {} 层、{} 个文件，原压缩包已保留）",
                    result.layers, result.files
                )
            };
        } else {
            result.ok = true;
            result.message = format!(
                "共 {} 层，解出 {} 个文件，耗时 {:.2}s{}",
                result.layers,
                result.files,
                result.elapsed_sec,
                if req.delete_source_on_success && !can_delete_source {
                    "（存在跳过冲突、拦截项或重名成员，已保留原压缩包）"
                } else {
                    ""
                }
            );
            result.detected_games = scan_games_in_paths(&final_paths);
        }
    } else {
        let final_paths: Vec<PathBuf> = committed_final
            .into_values()
            .filter(|p| p.is_file())
            .collect();
        result.ok = false;
        result.files = final_paths.len();
        if created_out_dir && count_files_recursive(&out_dir) == 0 {
            let _ = fs::remove_dir_all(&out_dir);
        }
    }

    result
}

/// Resolves the persistent output directory for a renamed split-volume group from the
/// user's original first volume path (never from the temporary assembled staging dir).
pub fn resolve_renamed_group_output_dir(orig_first: &Path, req: &ExtractRequest) -> PathBuf {
    let out_root = req
        .out_root
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let mut out_dir = resolve_output_dir(orig_first, out_root.as_deref(), req.naming, req.subfolder);
    if !req.reuse_exact_out_dir && (out_root.is_none() || req.subfolder) {
        out_dir = unique_dir(out_dir);
    }
    out_dir
}

/// Runs a batch extraction without mutating a password store snapshot, so callers can
/// merge returned hits safely into the latest store state after concurrent edits.
pub fn extract_batch_readonly<F>(
    req: &ExtractRequest,
    settings: &UnpackSettings,
    ordered_passwords: &[String],
    task_id: &str,
    cancel: &AtomicBool,
    on_progress: F,
) -> BatchExtractResult
where
    F: FnMut(UnpackProgressEvent),
{
    extract_batch_readonly_with_sessions(
        req,
        settings,
        ordered_passwords,
        None,
        task_id,
        cancel,
        on_progress,
    )
}

pub fn extract_batch_readonly_with_sessions<F>(
    req: &ExtractRequest,
    settings: &UnpackSettings,
    ordered_passwords: &[String],
    mut external_sessions: Option<&mut ResumeSessionStore>,
    task_id: &str,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> BatchExtractResult
where
    F: FnMut(UnpackProgressEvent),
{
    let engines = resolve_engines(settings);
    let input_paths: Vec<PathBuf> = req.paths.iter().map(PathBuf::from).collect();
    let (mut targets, renamed_groups) = aggregate_input_paths(&input_paths);
    let batch_protected_keys =
        collect_batch_protected_keys(&input_paths, &targets, &renamed_groups);

    let mut results = Vec::new();
    let mut succeeded = 0usize;
    let mut failed = 0usize;

    let has_explicit_token = req
        .resume_token
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let is_resume_attempt = has_explicit_token || req.reuse_exact_out_dir;

    let mut handled_renamed: HashSet<String> = HashSet::new();
    for group in renamed_groups {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if let Some((assembled, matched_pw)) =
            probe_renamed_encrypted_volumes(&group, &engines, ordered_passwords, &req.manual_password, cancel)
        {
            for p in &group {
                handled_renamed.insert(norm_file_key(p));
            }
            let orig_first = &group[0];
            let persistent_out_dir = resolve_renamed_group_output_dir(orig_first, req);
            let safe_out_dir = if persistent_out_dir.starts_with(&assembled.dir) {
                let fallback_parent = orig_first
                    .parent()
                    .unwrap_or_else(|| Path::new("."));
                unique_dir(fallback_parent.join(format!("{}_unpacked", stem_for_output(orig_first))))
            } else {
                persistent_out_dir
            };
            let group_pending_key = norm_file_key(orig_first);
            let group_out_dir_key = norm_file_key(&safe_out_dir);
            let mut group_protected = batch_protected_keys.clone();
            let mut group_protect_existing_on_overwrite = false;
            let mut group_matched_token: Option<String> = None;
            let mut group_exclude_keys: HashSet<String> =
                group.iter().map(|p| norm_file_key(p)).collect();
            group_exclude_keys.insert(norm_file_key(&assembled.first_volume));
            if is_resume_attempt {
                let resolved = if let Some(store) = external_sessions.as_deref() {
                    store.resolve_protected(req.resume_token.as_deref(), &group_pending_key, &group_out_dir_key)
                } else {
                    resume_registry().lock().ok().and_then(|reg| {
                        reg.resolve_protected(req.resume_token.as_deref(), &group_pending_key, &group_out_dir_key)
                    })
                };
                if let Some((tok, inherited)) = resolved {
                    group_matched_token = Some(tok);
                    for k in inherited {
                        if !group_exclude_keys.contains(&k) {
                            group_protected.insert(k);
                        }
                    }
                } else if req.reuse_exact_out_dir
                    && req.delete_source_on_success
                    && req.conflict == ConflictPolicy::Overwrite
                {
                    group_protect_existing_on_overwrite = true;
                }
            }
            let group_dynamic_protected = if let Some(store) = external_sessions.as_deref() {
                store.active_pending_paths_excluding(&group_exclude_keys)
            } else {
                resume_registry()
                    .lock()
                    .ok()
                    .map(|reg| reg.active_pending_paths_excluding(&group_exclude_keys))
                    .unwrap_or_default()
            };
            let mut sub_req = req.clone();
            if sub_req.manual_password.is_empty() && !matched_pw.is_empty() {
                sub_req.manual_password = matched_pw;
            }
            sub_req.out_root = Some(safe_out_dir.to_string_lossy().into_owned());
            sub_req.subfolder = false;
            sub_req.reuse_exact_out_dir = true;
            sub_req.resume_token = if is_resume_attempt {
                group_matched_token.clone().or_else(|| req.resume_token.clone())
            } else {
                None
            };
            let mut r = extract_universal_with_protected(
                &assembled.first_volume,
                &sub_req,
                settings,
                &engines,
                ordered_passwords,
                &group_protected,
                &group_dynamic_protected,
                group_protect_existing_on_overwrite,
                external_sessions.as_deref_mut(),
                1,
                1,
                task_id,
                cancel,
                &mut on_progress,
            );
            r.src_path = orig_first.to_string_lossy().into_owned();
            r.source_paths = group
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            r.file_name = orig_first
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            if is_resume_attempt && !r.ok && r.needs_password && !r.inner_paused && !r.cancelled {
                r.inner_paused = true;
                r.resume_token = group_matched_token.clone().or_else(|| req.resume_token.clone());
                let src_str = orig_first.to_string_lossy().into_owned();
                if !r
                    .pending_password_paths
                    .iter()
                    .any(|p| norm_file_key(Path::new(p)) == group_pending_key)
                {
                    r.pending_password_paths.push(src_str);
                }
                r.output_dir = safe_out_dir.to_string_lossy().into_owned();
            }
            // Strip temporary staging paths inside assembled.dir before it is dropped on depth-1 failure.
            let temp_dir_prefix = norm_file_key(&assembled.dir);
            let temp_dir_with_sep = format!("{}\\", temp_dir_prefix.trim_end_matches('\\'));
            r.pending_password_paths.retain(|p| {
                let p_path = Path::new(p);
                if p_path.starts_with(&assembled.dir) {
                    return false;
                }
                let pk = norm_file_key(p_path);
                pk != temp_dir_prefix && !pk.starts_with(&temp_dir_with_sep)
            });
            if r.ok && !r.inner_paused && !r.cancelled && is_resume_attempt {
                if let Some(store) = external_sessions.as_deref_mut() {
                    store.mark_pending_completed(
                        group_matched_token.as_deref(),
                        &group_pending_key,
                        &group_out_dir_key,
                    );
                } else if let Ok(mut reg) = resume_registry().lock() {
                    reg.mark_pending_completed(
                        group_matched_token.as_deref(),
                        &group_pending_key,
                        &group_out_dir_key,
                    );
                }
            }
            let orig_list: Vec<String> = group.iter().map(|p| p.display().to_string()).collect();
            r.logs.push(format!("原始改名分卷列表：{}", orig_list.join(", ")));
            if r.ok {
                succeeded += 1;
            } else {
                failed += 1;
            }
            results.push(r);
            drop(assembled);
        }
    }

    let mut seen_target_keys: HashSet<String> = HashSet::new();
    targets.retain(|p| {
        let key = norm_file_key(p);
        !handled_renamed.contains(&key) && seen_target_keys.insert(key)
    });

    let total = targets.len();
    let out_root_path = req
        .out_root
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    for (idx, src) in targets.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let mut target_protected = batch_protected_keys.clone();
        let mut protect_existing_on_overwrite = false;
        let mut matched_token: Option<String> = None;
        let pending_key = norm_file_key(src);
        let resolved_out_dir = resolve_output_dir(
            src,
            out_root_path.as_deref(),
            req.naming,
            req.subfolder,
        );
        let out_dir_key = norm_file_key(&resolved_out_dir);
        let target_exclude_keys: HashSet<String> = collect_input_paths_with_volumes(src)
            .into_iter()
            .map(|p| norm_file_key(&p))
            .collect();
        if is_resume_attempt {
            let resolved = if let Some(store) = external_sessions.as_deref() {
                store.resolve_protected(req.resume_token.as_deref(), &pending_key, &out_dir_key)
            } else {
                resume_registry()
                    .lock()
                    .ok()
                    .and_then(|reg| {
                        reg.resolve_protected(
                            req.resume_token.as_deref(),
                            &pending_key,
                            &out_dir_key,
                        )
                    })
            };
            if let Some((tok, inherited)) = resolved {
                matched_token = Some(tok);
                for k in inherited {
                    if k != pending_key {
                        target_protected.insert(k);
                    }
                }
            } else if req.reuse_exact_out_dir
                && req.delete_source_on_success
                && req.conflict == ConflictPolicy::Overwrite
            {
                protect_existing_on_overwrite = true;
            }
        }
        let dynamic_protected = if let Some(store) = external_sessions.as_deref() {
            store.active_pending_paths_excluding(&target_exclude_keys)
        } else {
            resume_registry()
                .lock()
                .ok()
                .map(|reg| reg.active_pending_paths_excluding(&target_exclude_keys))
                .unwrap_or_default()
        };
        let mut r = extract_universal_with_protected(
            src,
            req,
            settings,
            &engines,
            ordered_passwords,
            &target_protected,
            &dynamic_protected,
            protect_existing_on_overwrite,
            external_sessions.as_deref_mut(),
            idx + 1,
            total,
            task_id,
            cancel,
            &mut on_progress,
        );
        if is_resume_attempt && !r.ok && r.needs_password && !r.inner_paused && !r.cancelled {
            r.inner_paused = true;
            r.resume_token = matched_token.clone().or_else(|| req.resume_token.clone());
            let src_str = src.to_string_lossy().into_owned();
            if !r
                .pending_password_paths
                .iter()
                .any(|p| norm_file_key(Path::new(p)) == pending_key)
            {
                r.pending_password_paths.push(src_str);
            }
            r.output_dir = resolved_out_dir.to_string_lossy().into_owned();
        }
        let transitioned_to_child_pause = r.inner_paused
            && !r.cancelled
            && r.layers > 0
            && r.resume_token.as_deref() != matched_token.as_deref()
            && !r
                .pending_password_paths
                .iter()
                .any(|p| norm_file_key(Path::new(p)) == pending_key);
        let release_parent_pending = is_resume_attempt
            && ((r.ok && !r.inner_paused && !r.cancelled) || transitioned_to_child_pause);
        if release_parent_pending {
            if let Some(store) = external_sessions.as_deref_mut() {
                store.mark_pending_completed(
                    matched_token.as_deref(),
                    &pending_key,
                    &out_dir_key,
                );
            } else if let Ok(mut reg) = resume_registry().lock() {
                reg.mark_pending_completed(
                    matched_token.as_deref(),
                    &pending_key,
                    &out_dir_key,
                );
            }
        }
        if r.ok {
            succeeded += 1;
        } else {
            failed += 1;
        }
        results.push(r);
    }

    BatchExtractResult {
        task_id: task_id.to_string(),
        succeeded,
        failed,
        cancelled: cancel.load(Ordering::Relaxed) || results.iter().any(|r| r.cancelled),
        results,
        warnings: Vec::new(),
    }
}

/// Runs a batch extraction across multiple files/directories, deduplicating split volumes
/// and probing renamed encrypted-header volume sets when detected.
pub fn extract_batch<F>(
    req: &ExtractRequest,
    settings: &UnpackSettings,
    store: &mut UnpackPasswordStore,
    task_id: &str,
    cancel: &AtomicBool,
    on_progress: F,
) -> BatchExtractResult
where
    F: FnMut(UnpackProgressEvent),
{
    let ordered_passwords = store.ordered_passwords();
    let batch = extract_batch_readonly(req, settings, &ordered_passwords, task_id, cancel, on_progress);
    for r in &batch.results {
        if !r.passwords_hit.is_empty() {
            for pw in &r.passwords_hit {
                store.record_hit(pw, settings.auto_save_password);
            }
        } else if !r.password_used.is_empty() {
            store.record_hit(&r.password_used, settings.auto_save_password);
        }
    }
    batch
}
