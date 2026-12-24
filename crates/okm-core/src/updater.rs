use crate::http_client::{download_http_to_file, send_http_request, HttpRequest};
use crate::pe::inspect_pe;
use crate::storage::default_data_dir;
use crate::unpacker::zip_fast::extract_zip_builtin;
use crate::CoreError;
use okm_protocol::PeArch;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use uuid::Uuid;

pub const GITHUB_REPO_OWNER: &str = "Mimikami";
pub const GITHUB_REPO_NAME: &str = "Gemikami-Atelier";
pub const GITHUB_RELEASES_URL: &str = "https://github.com/Mimikami/Gemikami-Atelier/releases";
pub const GITHUB_LATEST_API_URL: &str =
    "https://api.github.com/repos/Mimikami/Gemikami-Atelier/releases/latest";
pub const PROTECTED_USER_DIRS: &[&str] = &["data", "logs", "runtimes"];
pub const APP_EXE_NAME: &str = "gemikami-atelier.exe";
const MAX_UPDATE_ZIP_BYTES: u64 = 256 * 1024 * 1024; // 256 MiB

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettings {
    #[serde(default = "default_true")]
    pub auto_check_on_startup: bool,
    #[serde(default)]
    pub proxy_url: String,
    #[serde(default)]
    pub mirror_prefix: String,
    #[serde(default = "default_true")]
    pub allow_online_covers: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            auto_check_on_startup: true,
            proxy_url: String::new(),
            mirror_prefix: String::new(),
            allow_online_covers: true,
        }
    }
}

impl UpdateSettings {
    pub fn load_or_default(path: &Path) -> Result<Self, CoreError> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        let text = fs::read_to_string(path)?;
        if text.trim().is_empty() {
            return Ok(Self::default());
        }
        let mut s: Self = serde_json::from_str(&text)?;
        s.proxy_url = s.proxy_url.trim().to_string();
        s.mirror_prefix = s.mirror_prefix.trim().to_string();
        Ok(s)
    }

    pub fn save_atomic(&self, path: &Path) -> Result<(), CoreError> {
        let text = serde_json::to_string_pretty(self)?;
        crate::storage::write_bytes_atomic_replace(path, text.as_bytes())?;
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub has_update: bool,
    pub release_name: String,
    pub release_notes: String,
    pub published_at: String,
    pub html_url: String,
    pub asset_name: String,
    pub asset_size: u64,
    pub download_url: String,
    pub expected_sha256: Option<String>,
    pub can_auto_update: bool,
    pub auto_update_block_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProgressEvent {
    pub stage: String, // downloading | verifying | extracting | ready
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: u8,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StagedUpdateInfo {
    pub version: String,
    pub stage_dir: String,
    pub payload_dir: String,
    pub sha256: String,
    pub file_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LastUpdateError {
    pub timestamp: String,
    pub version: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateTaskState {
    pub update_id: String,
    pub version: String,
    pub stage: String,
    #[serde(default)]
    pub backup_dir: String,
    #[serde(default)]
    pub stage_dir: String,
    #[serde(default)]
    pub confirm_file: String,
    #[serde(default)]
    pub updated_at: String,
}

pub fn update_state_path_in(install_root: &Path) -> PathBuf {
    install_root.join("data").join("update_state.json")
}

enum UpdateStateLoad {
    Missing,
    Corrupt(String),
    Valid(UpdateTaskState),
}

fn load_update_state_in(install_root: &Path) -> UpdateStateLoad {
    let p = update_state_path_in(install_root);
    match fs::read_to_string(&p) {
        Ok(text) => {
            let trimmed = text.trim_start_matches('\u{feff}').trim();
            if trimmed.is_empty() {
                return UpdateStateLoad::Corrupt("update_state.json is empty".into());
            }
            match serde_json::from_str::<UpdateTaskState>(trimmed) {
                Ok(st) => UpdateStateLoad::Valid(st),
                Err(e) => {
                    UpdateStateLoad::Corrupt(format!("failed to parse update_state.json: {e}"))
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => UpdateStateLoad::Missing,
        Err(e) => UpdateStateLoad::Corrupt(format!("failed to read update_state.json: {e}")),
    }
}

fn read_update_state_in(install_root: &Path) -> Option<UpdateTaskState> {
    match load_update_state_in(install_root) {
        UpdateStateLoad::Valid(st) => Some(st),
        UpdateStateLoad::Missing | UpdateStateLoad::Corrupt(_) => None,
    }
}

fn versions_match(current: &str, target: &str) -> bool {
    let cur = current.trim();
    let tgt = target.trim();
    if cur.is_empty() || tgt.is_empty() {
        return false;
    }
    compare_versions(cur, tgt) == Ordering::Equal
}

fn write_update_state_in(install_root: &Path, state: &UpdateTaskState) -> Result<(), CoreError> {
    let p = update_state_path_in(install_root);
    let text = serde_json::to_string_pretty(state)?;
    crate::storage::write_bytes_atomic_replace(&p, text.as_bytes())?;
    Ok(())
}

fn now_rfc3339_utc_approx() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("{secs}")
}

fn norm_dir_key(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

fn remove_path_best_effort(path: &Path) {
    if !path.exists() {
        return;
    }
    if path.is_dir() {
        let _ = fs::remove_dir_all(path);
    } else {
        let _ = fs::remove_file(path);
    }
}

fn append_update_log_in(install_root: &Path, msg: &str) {
    let log_path = install_root.join("logs").join("okm-update.log");
    if let Some(parent) = log_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(mut f) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    {
        use std::io::Write;
        let _ = writeln!(f, "[{}] {}", now_rfc3339_utc_approx(), msg);
    }
}

/// Confirms startup of a newly updated version and removes only that confirmed update's
/// backup/staging artifacts. Strictly writes the confirmation signal atomically first,
/// then persists `update_state.json = "confirmed"` atomically, and only cleans up
/// error/backup/extracted artifacts after both writes succeed. If any step fails,
/// rollback backups and the `launching` state are preserved so confirmation can be retried.
pub fn try_confirm_update_startup(
    install_root: &Path,
    current_version: &str,
) -> Result<bool, CoreError> {
    let env_id = std::env::var("OKM_UPDATE_ID")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let env_confirm = std::env::var("OKM_UPDATE_CONFIRM_FILE")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let env_version = std::env::var("OKM_UPDATE_VERSION")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let st = match load_update_state_in(install_root) {
        UpdateStateLoad::Corrupt(reason) => {
            return Err(CoreError::InvalidConfig(format!(
                "update_state.json unreadable/corrupt: {reason}"
            )));
        }
        UpdateStateLoad::Missing => {
            if let (Some(id), Some(cf)) = (env_id.as_deref(), env_confirm.as_deref()) {
                let Some(ev) = env_version.as_deref() else {
                    return Err(CoreError::InvalidConfig(
                        "missing OKM_UPDATE_VERSION for fallback update confirmation without update_state.json".into(),
                    ));
                };
                if !versions_match(current_version, ev) {
                    return Err(CoreError::InvalidConfig(format!(
                        "fallback update target version mismatch: running={current_version}, expected={ev}"
                    )));
                }
                let cf_path = PathBuf::from(cf);
                if cf_path.is_dir() {
                    return Err(CoreError::Io(std::io::Error::new(
                        std::io::ErrorKind::AlreadyExists,
                        format!("confirm file path is a directory: {}", cf_path.display()),
                    )));
                }
                crate::storage::write_bytes_atomic_replace(&cf_path, id.as_bytes())?;
                return Ok(true);
            }
            if env_id.is_some() || env_confirm.is_some() || env_version.is_some() {
                return Err(CoreError::InvalidConfig(
                    "incomplete update confirmation environment without update_state.json".into(),
                ));
            }
            return Ok(false);
        }
        UpdateStateLoad::Valid(st) => {
            if matches!(
                st.stage.as_str(),
                "confirmed" | "rollback_complete" | "rollback_incomplete"
            ) {
                if let Some(id) = env_id.as_deref() {
                    if st.update_id != id {
                        return Err(CoreError::InvalidConfig(format!(
                            "update launch id mismatch: env={id}, state={} (stage={})",
                            st.update_id, st.stage
                        )));
                    }
                }
                return Ok(false);
            }

            if !matches!(st.stage.as_str(), "replaced" | "launching") {
                if env_id.is_some() || env_confirm.is_some() || env_version.is_some() {
                    return Err(CoreError::InvalidConfig(format!(
                        "update state stage '{}' is not confirmable",
                        st.stage
                    )));
                }
                return Ok(false);
            }

            if st.update_id.trim().is_empty() {
                return Err(CoreError::InvalidConfig(
                    "update_state.json missing update_id for pending update".into(),
                ));
            }
            // Strictly verify running version against recorded target version before/alongside OKM_UPDATE_ID.
            if !versions_match(current_version, &st.version) {
                return Err(CoreError::InvalidConfig(format!(
                    "update target version mismatch: running={current_version}, expected={}",
                    st.version
                )));
            }
            if let Some(ev) = env_version.as_deref() {
                if !versions_match(current_version, ev) || !versions_match(ev, &st.version) {
                    return Err(CoreError::InvalidConfig(format!(
                        "update env version mismatch: running={current_version}, env={ev}, state={}",
                        st.version
                    )));
                }
            }
            if let Some(id) = env_id.as_deref() {
                if st.update_id != id {
                    return Err(CoreError::InvalidConfig(format!(
                        "update launch id mismatch: env={id}, state={}",
                        st.update_id
                    )));
                }
            }
            st
        }
    };

    let confirm_target = env_confirm
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| {
            if st.confirm_file.trim().is_empty() {
                None
            } else {
                Some(st.confirm_file.as_str())
            }
        });

    let mut written_confirm_path: Option<PathBuf> = None;
    if let Some(cf) = confirm_target {
        let cf_path = PathBuf::from(cf);
        if cf_path.is_dir() {
            return Err(CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!("confirm file path is a directory: {}", cf_path.display()),
            )));
        }
        crate::storage::write_bytes_atomic_replace(&cf_path, st.update_id.as_bytes())?;
        written_confirm_path = Some(cf_path);
    }

    let mut next_state = st.clone();
    next_state.stage = "confirmed".to_string();
    next_state.updated_at = now_rfc3339_utc_approx();
    if let Err(e) = write_update_state_in(install_root, &next_state) {
        if let Some(ref cf_path) = written_confirm_path {
            let _ = fs::remove_file(cf_path);
        }
        return Err(e);
    }

    let _ = fs::remove_file(install_root.join("data").join("update_last_error.json"));
    if !st.backup_dir.trim().is_empty() {
        remove_path_best_effort(Path::new(&st.backup_dir));
    }
    if !st.stage_dir.trim().is_empty() {
        let extracted = Path::new(&st.stage_dir).join("extracted");
        remove_path_best_effort(&extracted);
    }
    Ok(true)
}

/// Confirms startup of a newly updated version and removes only that confirmed update's
/// backup/staging artifacts. Safe to call on every startup.
pub fn confirm_update_startup(install_root: &Path, current_version: &str) {
    if let Err(e) = try_confirm_update_startup(install_root, current_version) {
        append_update_log_in(
            install_root,
            &format!("Startup confirmation failed (backup preserved for retry): {e}"),
        );
    }
}

pub fn install_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn default_update_settings_path() -> PathBuf {
    default_data_dir().join("update_settings.json")
}

pub fn last_update_error_path() -> PathBuf {
    default_data_dir().join("update_last_error.json")
}

pub fn read_last_update_error() -> Option<LastUpdateError> {
    let p = last_update_error_path();
    let text = fs::read_to_string(&p).ok()?;
    let trimmed = text.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return None;
    }
    serde_json::from_str(trimmed).ok()
}

pub fn clear_last_update_error() {
    let _ = fs::remove_file(last_update_error_path());
}

pub fn cleanup_stale_update_artifacts(root: &Path) {
    let Some(st) = read_update_state_in(root) else {
        // Missing or unreadable update_state.json: preserve all update artifacts.
        return;
    };
    if st.stage != "confirmed" {
        return;
    }

    let mut confirmed_keys = std::collections::HashSet::new();
    for k in [&st.backup_dir, &st.stage_dir] {
        if !k.trim().is_empty() {
            confirmed_keys.insert(norm_dir_key(Path::new(k)));
        }
    }

    if !st.confirm_file.trim().is_empty() {
        let cf = Path::new(&st.confirm_file);
        if cf.is_file() {
            let _ = fs::remove_file(cf);
        }
    }

    if confirmed_keys.is_empty() {
        return;
    }

    let rd = match fs::read_dir(root) {
        Ok(r) => r,
        Err(_) => return,
    };
    for entry in rd.flatten() {
        let name = entry.file_name();
        let name_s = name.to_string_lossy();
        if !name_s.starts_with(".okm_update_stage_") && !name_s.starts_with(".okm_update_backup_") {
            continue;
        }
        let p = entry.path();
        let key = norm_dir_key(&p);
        if !confirmed_keys.contains(&key) {
            continue;
        }
        remove_path_best_effort(&p);
    }
}

pub fn probe_dir_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".okm_write_probe_{}", Uuid::new_v4().simple()));
    match fs::write(&probe, b"ok") {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

pub fn apply_mirror_prefix(mirror_prefix: &str, raw_url: &str) -> Result<String, CoreError> {
    let trimmed = mirror_prefix.trim();
    if trimmed.is_empty() {
        return Ok(raw_url.to_string());
    }
    if !trimmed.starts_with("http://") && !trimmed.starts_with("https://") {
        return Err(CoreError::InvalidConfig(
            "镜像加速前缀必须以 http:// 或 https:// 开头".into(),
        ));
    }
    if trimmed.contains("{url}") {
        Ok(trimmed.replace("{url}", raw_url))
    } else if trimmed.ends_with('/') {
        Ok(format!("{trimmed}{raw_url}"))
    } else {
        Ok(format!("{trimmed}/{raw_url}"))
    }
}

pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64, Option<String>)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        return None;
    }
    let without_build = trimmed
        .split_once('+')
        .map(|(head, _)| head)
        .unwrap_or(trimmed);
    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) => (c, Some(p.to_string()).filter(|s| !s.is_empty())),
        None => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch, pre))
}

fn compare_prerelease(a: &str, b: &str) -> Ordering {
    let mut ia = a.split('.');
    let mut ib = b.split('.');
    loop {
        match (ia.next(), ib.next()) {
            (Some(pa), Some(pb)) => {
                let a_num = !pa.is_empty() && pa.bytes().all(|c| c.is_ascii_digit());
                let b_num = !pb.is_empty() && pb.bytes().all(|c| c.is_ascii_digit());
                let ord = match (a_num, b_num) {
                    (true, true) => {
                        let na = pa.trim_start_matches('0');
                        let nb = pb.trim_start_matches('0');
                        let na = if na.is_empty() { "0" } else { na };
                        let nb = if nb.is_empty() { "0" } else { nb };
                        na.len().cmp(&nb.len()).then_with(|| na.cmp(nb))
                    }
                    (true, false) => Ordering::Less,
                    (false, true) => Ordering::Greater,
                    (false, false) => pa.cmp(pb),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
        }
    }
}

pub fn compare_versions(a: &str, b: &str) -> Ordering {
    match (parse_semver(a), parse_semver(b)) {
        (Some((am, an, ap, apre)), Some((bm, bn, bp, bpre))) => {
            (am, an, ap).cmp(&(bm, bn, bp)).then_with(|| match (apre, bpre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(pa), Some(pb)) => compare_prerelease(&pa, &pb),
            })
        }
        _ => a.trim().cmp(b.trim()),
    }
}

fn is_hex_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn normalize_sha256_token(tok: &str) -> Option<String> {
    let cleaned = tok.trim_matches(|c: char| !c.is_ascii_hexdigit());
    let cleaned = cleaned.strip_prefix("sha256:").unwrap_or(cleaned);
    if is_hex_sha256(cleaned) {
        Some(cleaned.to_ascii_lowercase())
    } else {
        None
    }
}

pub fn extract_expected_sha256(asset_digest: Option<&str>, release_body: &str) -> Option<String> {
    if let Some(d) = asset_digest {
        let trimmed = d.trim();
        let raw = trimmed
            .strip_prefix("sha256:")
            .or_else(|| trimmed.strip_prefix("SHA256:"))
            .unwrap_or(trimmed);
        if is_hex_sha256(raw) {
            return Some(raw.to_ascii_lowercase());
        }
    }
    for line in release_body.lines() {
        let low = line.to_ascii_lowercase();
        if !low.contains("sha-256") && !low.contains("sha256") {
            continue;
        }
        for tok in line.split(|c: char| c.is_whitespace() || c == '`' || c == ':' || c == '=' || c == '|' || c == ',' || c == ';') {
            if let Some(h) = normalize_sha256_token(tok) {
                return Some(h);
            }
        }
    }
    None
}

pub fn extract_sha256_from_text(text: &str, asset_name: &str) -> Option<String> {
    let asset_low = asset_name.to_ascii_lowercase();
    let mut fallback: Option<String> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let line_hash = trimmed
            .split(|c: char| c.is_whitespace() || c == ':' || c == '=')
            .find_map(normalize_sha256_token);
        if let Some(h) = line_hash {
            if !asset_low.is_empty() && trimmed.to_ascii_lowercase().contains(&asset_low) {
                return Some(h);
            }
            if fallback.is_none() {
                fallback = Some(h);
            }
        }
    }
    fallback
}

fn github_headers() -> Vec<(String, String)> {
    vec![
        ("Accept".into(), "application/vnd.github+json".into()),
        ("X-GitHub-Api-Version".into(), "2022-11-28".into()),
    ]
}

fn proxy_opt(settings: &UpdateSettings) -> Option<String> {
    let p = settings.proxy_url.trim();
    if p.is_empty() {
        None
    } else {
        Some(p.to_string())
    }
}

pub fn check_latest_release(
    current_version: &str,
    settings: &UpdateSettings,
) -> Result<UpdateCheckResult, CoreError> {
    let proxy = proxy_opt(settings);
    let direct_req = HttpRequest {
        method: "GET".into(),
        url: GITHUB_LATEST_API_URL.into(),
        headers: github_headers(),
        body: None,
        proxy_url: proxy.clone(),
        timeout_secs: 20,
    };

    let resp = match send_http_request(&direct_req) {
        Ok(r) if r.status == 200 => r,
        Ok(r) if !settings.mirror_prefix.trim().is_empty() => {
            let mirrored = apply_mirror_prefix(&settings.mirror_prefix, GITHUB_LATEST_API_URL)?;
            send_http_request(&HttpRequest {
                method: "GET".into(),
                url: mirrored,
                headers: github_headers(),
                body: None,
                proxy_url: proxy.clone(),
                timeout_secs: 20,
            })
            .unwrap_or(r)
        }
        Ok(r) => r,
        Err(e) => {
            if !settings.mirror_prefix.trim().is_empty() {
                let mirrored = apply_mirror_prefix(&settings.mirror_prefix, GITHUB_LATEST_API_URL)?;
                send_http_request(&HttpRequest {
                    method: "GET".into(),
                    url: mirrored,
                    headers: github_headers(),
                    body: None,
                    proxy_url: proxy.clone(),
                    timeout_secs: 20,
                })
                .map_err(|_| e)?
            } else {
                return Err(e);
            }
        }
    };

    if resp.status == 403 || resp.status == 429 {
        return Err(CoreError::InvalidConfig(
            "GitHub API 速率受限，请稍后重试或在更新设置中配置 HTTP 代理".into(),
        ));
    }
    if resp.status != 200 {
        return Err(CoreError::InvalidConfig(format!(
            "检查更新失败（HTTP {}）",
            resp.status
        )));
    }

    let json: Value = serde_json::from_str(&resp.body)?;
    let tag_name = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if tag_name.is_empty() {
        return Err(CoreError::InvalidConfig("GitHub Release 缺少 tag_name 字段".into()));
    }
    let latest_version = tag_name.trim_start_matches(['v', 'V']).to_string();
    let release_name = json
        .get("name")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(&tag_name)
        .to_string();
    let release_notes = json
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let published_at = json
        .get("published_at")
        .and_then(|v| v.as_str())
        .map(|s| s.chars().take(10).collect::<String>())
        .unwrap_or_default();
    let html_url = json
        .get("html_url")
        .and_then(|v| v.as_str())
        .unwrap_or(GITHUB_RELEASES_URL)
        .to_string();

    let assets = json
        .get("assets")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let chosen_asset = assets
        .iter()
        .find(|a| {
            a.get("name")
                .and_then(|v| v.as_str())
                .map(|n| n.to_ascii_lowercase().ends_with("windows-x64.zip"))
                .unwrap_or(false)
        })
        .or_else(|| {
            assets.iter().find(|a| {
                a.get("name")
                    .and_then(|v| v.as_str())
                    .map(|n| n.to_ascii_lowercase().ends_with(".zip"))
                    .unwrap_or(false)
            })
        });

    let (asset_name, asset_size, download_url, asset_digest) = if let Some(asset) = chosen_asset {
        (
            asset
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            asset.get("size").and_then(|v| v.as_u64()).unwrap_or(0),
            asset
                .get("browser_download_url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            asset.get("digest").and_then(|v| v.as_str()).map(|s| s.to_string()),
        )
    } else {
        (String::new(), 0, String::new(), None)
    };

    let mut expected_sha256 = extract_expected_sha256(asset_digest.as_deref(), &release_notes);
    if expected_sha256.is_none() && !asset_name.is_empty() {
        let sha_asset = assets.iter().find(|a| {
            a.get("name")
                .and_then(|v| v.as_str())
                .map(|n| {
                    let low = n.to_ascii_lowercase();
                    low.ends_with(".sha256") || low.contains("sha256sums")
                })
                .unwrap_or(false)
        });
        if let Some(sa) = sha_asset {
            if let Some(url) = sa.get("browser_download_url").and_then(|v| v.as_str()) {
                let target_url = apply_mirror_prefix(&settings.mirror_prefix, url)
                    .unwrap_or_else(|_| url.to_string());
                if let Ok(sr) = send_http_request(&HttpRequest {
                    method: "GET".into(),
                    url: target_url,
                    headers: Vec::new(),
                    body: None,
                    proxy_url: proxy,
                    timeout_secs: 15,
                }) {
                    if sr.status == 200 {
                        expected_sha256 = extract_sha256_from_text(&sr.body, &asset_name);
                    }
                }
            }
        }
    }

    let has_update = compare_versions(&latest_version, current_version) == Ordering::Greater;
    let (can_auto_update, auto_update_block_reason) = if download_url.is_empty() {
        (false, Some("该版本未附带 Windows 便携版 ZIP 资产，请前往 Releases 页面查看".into()))
    } else if expected_sha256.is_none() {
        (
            false,
            Some(
                "该版本未提供 SHA-256 校验值，出于安全策略已禁止应用内自动替换，请前往 GitHub Releases 手动核验下载"
                    .into(),
            ),
        )
    } else if !probe_dir_writable(&install_dir()) {
        (
            false,
            Some("当前程序目录无写入权限（可能位于系统受保护目录），请手动下载更新".into()),
        )
    } else {
        (true, None)
    };

    Ok(UpdateCheckResult {
        current_version: current_version.to_string(),
        latest_version,
        has_update,
        release_name,
        release_notes,
        published_at,
        html_url,
        asset_name,
        asset_size,
        download_url,
        expected_sha256,
        can_auto_update,
        auto_update_block_reason,
    })
}

fn sanitize_version_tag(ver: &str) -> String {
    let cleaned: String = ver
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-' || *c == '_')
        .collect();
    if cleaned.is_empty() {
        "latest".into()
    } else {
        cleaned
    }
}

fn count_files_recursive(dir: &Path) -> usize {
    let mut count = 0usize;
    let rd = match fs::read_dir(dir) {
        Ok(r) => r,
        Err(_) => return 0,
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            count += count_files_recursive(&p);
        } else if p.is_file() {
            count += 1;
        }
    }
    count
}

fn unwrap_payload_dir(extracted_dir: &Path) -> PathBuf {
    if extracted_dir.join(APP_EXE_NAME).is_file() {
        return extracted_dir.to_path_buf();
    }
    if let Ok(rd) = fs::read_dir(extracted_dir) {
        let entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        if entries.len() == 1 && entries[0].is_dir() && entries[0].join(APP_EXE_NAME).is_file() {
            return entries[0].clone();
        }
    }
    extracted_dir.to_path_buf()
}

pub fn stage_update_from_zip<F>(
    zip_path: &Path,
    version: &str,
    expected_sha256: &str,
    stage_dir: &Path,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<StagedUpdateInfo, CoreError>
where
    F: FnMut(UpdateProgressEvent),
{
    let expected = expected_sha256
        .trim()
        .strip_prefix("sha256:")
        .or_else(|| expected_sha256.trim().strip_prefix("SHA256:"))
        .unwrap_or(expected_sha256.trim())
        .to_ascii_lowercase();
    if !is_hex_sha256(&expected) {
        return Err(CoreError::InvalidConfig(
            "缺少有效的 SHA-256 校验值，已拒绝应用内更新".into(),
        ));
    }

    on_progress(UpdateProgressEvent {
        stage: "verifying".into(),
        downloaded_bytes: 0,
        total_bytes: None,
        percent: 90,
        message: "正在校验安装包 SHA-256 完整性...".into(),
    });
    let actual = crate::pe::sha256_file(zip_path)?.to_ascii_lowercase();
    if actual != expected {
        let _ = fs::remove_dir_all(stage_dir);
        return Err(CoreError::InvalidConfig(format!(
            "SHA-256 校验失败，已自动删除安装包（预期 {expected}，实际 {actual}）"
        )));
    }

    on_progress(UpdateProgressEvent {
        stage: "extracting".into(),
        downloaded_bytes: 0,
        total_bytes: None,
        percent: 94,
        message: "校验通过，正在解压更新包...".into(),
    });
    let extracted_dir = stage_dir.join("extracted");
    fs::create_dir_all(&extracted_dir)?;
    let extract_res = extract_zip_builtin(zip_path, &extracted_dir, "", cancel);
    if let Err(e) = extract_res {
        let _ = fs::remove_dir_all(stage_dir);
        return Err(e);
    }

    let payload_dir = unwrap_payload_dir(&extracted_dir);
    for protected in PROTECTED_USER_DIRS {
        let pd = payload_dir.join(protected);
        if pd.exists() {
            let _ = fs::remove_dir_all(&pd);
        }
    }

    let exe_path = payload_dir.join(APP_EXE_NAME);
    if !exe_path.is_file() {
        let _ = fs::remove_dir_all(stage_dir);
        return Err(CoreError::InvalidConfig(format!(
            "更新包结构无效：未找到 {APP_EXE_NAME}"
        )));
    }
    let pe_info = inspect_pe(&exe_path).map_err(|e| {
        let _ = fs::remove_dir_all(stage_dir);
        CoreError::InvalidConfig(format!("更新包主程序校验失败：{e}"))
    })?;
    if pe_info.arch != PeArch::X64 {
        let _ = fs::remove_dir_all(stage_dir);
        return Err(CoreError::InvalidConfig(
            "更新包主程序架构不是 x64，已中止更新".into(),
        ));
    }

    let file_count = count_files_recursive(&payload_dir);
    let _ = fs::remove_file(zip_path);

    on_progress(UpdateProgressEvent {
        stage: "ready".into(),
        downloaded_bytes: 0,
        total_bytes: None,
        percent: 100,
        message: "更新包已就绪，点击「重启并应用更新」完成替换".into(),
    });

    Ok(StagedUpdateInfo {
        version: version.to_string(),
        stage_dir: stage_dir.to_string_lossy().into_owned(),
        payload_dir: payload_dir.to_string_lossy().into_owned(),
        sha256: actual,
        file_count,
    })
}

pub fn download_and_stage_update<F>(
    check: &UpdateCheckResult,
    settings: &UpdateSettings,
    target_install_dir: &Path,
    cancel: &AtomicBool,
    mut on_progress: F,
) -> Result<StagedUpdateInfo, CoreError>
where
    F: FnMut(UpdateProgressEvent),
{
    let expected = check.expected_sha256.as_deref().ok_or_else(|| {
        CoreError::InvalidConfig("该版本缺少 SHA-256 校验值，已禁止应用内自动更新".into())
    })?;
    if check.download_url.trim().is_empty() {
        return Err(CoreError::InvalidConfig("缺少更新包下载地址".into()));
    }
    let dl_url = apply_mirror_prefix(&settings.mirror_prefix, &check.download_url)?;

    let short_id = &Uuid::new_v4().simple().to_string()[..8];
    let stage_dir = target_install_dir.join(format!(
        ".okm_update_stage_{}_{short_id}",
        sanitize_version_tag(&check.latest_version)
    ));
    fs::create_dir_all(&stage_dir)?;
    let zip_path = stage_dir.join("package.zip");

    let dl_res = download_http_to_file(
        &HttpRequest {
            method: "GET".into(),
            url: dl_url,
            headers: Vec::new(),
            body: None,
            proxy_url: proxy_opt(settings),
            timeout_secs: 120,
        },
        &zip_path,
        cancel,
        MAX_UPDATE_ZIP_BYTES,
        |got, total| {
            let pct = match total {
                Some(t) if t > 0 => ((got as f64 / t as f64) * 88.0).round().clamp(0.0, 88.0) as u8,
                _ => 10,
            };
            on_progress(UpdateProgressEvent {
                stage: "downloading".into(),
                downloaded_bytes: got,
                total_bytes: total,
                percent: pct,
                message: match total {
                    Some(t) if t > 0 => format!(
                        "正在下载更新包 ({:.1} / {:.1} MB)...",
                        got as f64 / (1024.0 * 1024.0),
                        t as f64 / (1024.0 * 1024.0)
                    ),
                    _ => format!("正在下载更新包 ({:.1} MB)...", got as f64 / (1024.0 * 1024.0)),
                },
            });
        },
    );

    let dl = match dl_res {
        Ok(d) => d,
        Err(e) => {
            let _ = fs::remove_dir_all(&stage_dir);
            return Err(e);
        }
    };
    if dl.status != 200 {
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(CoreError::InvalidConfig(format!(
            "下载更新包失败（HTTP {}）",
            dl.status
        )));
    }
    if dl.sha256.to_ascii_lowercase() != expected.trim().to_ascii_lowercase() {
        let _ = fs::remove_dir_all(&stage_dir);
        return Err(CoreError::InvalidConfig(format!(
            "SHA-256 校验失败，已自动删除安装包（预期 {}，实际 {}）",
            expected.trim().to_ascii_lowercase(),
            dl.sha256
        )));
    }

    stage_update_from_zip(
        &zip_path,
        &check.latest_version,
        expected,
        &stage_dir,
        cancel,
        on_progress,
    )
}

const APPLY_UPDATE_PS1: &str = r#"$ErrorActionPreference = 'Stop'
$logFile = Join-Path $PSScriptRoot 'updater-bootstrap.log'
$m = $null
$backedUp = New-Object 'System.Collections.Generic.List[string]'
$createdNew = New-Object 'System.Collections.Generic.List[string]'
$exePath = $null

function Write-UpdateLog([string]$msg) {
  try {
    $dir = [System.IO.Path]::GetDirectoryName($logFile)
    if ($dir -and -not [System.IO.Directory]::Exists($dir)) {
      [System.IO.Directory]::CreateDirectory($dir) | Out-Null
    }
    $ts = (Get-Date).ToUniversalTime().ToString('yyyy-MM-dd HH:mm:ss.fffZ')
    [System.IO.File]::AppendAllText(
      $logFile,
      "[$ts] $msg`r`n",
      (New-Object System.Text.UTF8Encoding($false))
    )
  } catch {}
}

function Clear-ReadOnly([string]$path) {
  try {
    if ([System.IO.File]::Exists($path)) {
      $attrs = [System.IO.File]::GetAttributes($path)
      if ($attrs -band [System.IO.FileAttributes]::ReadOnly) {
        [System.IO.File]::SetAttributes($path, ($attrs -band (-bnot [System.IO.FileAttributes]::ReadOnly)))
      }
    }
  } catch {}
}

function Copy-FileForce([string]$src, [string]$dst) {
  $parent = [System.IO.Path]::GetDirectoryName($dst)
  if ($parent -and -not [System.IO.Directory]::Exists($parent)) {
    [System.IO.Directory]::CreateDirectory($parent) | Out-Null
  }
  Clear-ReadOnly $dst
  [System.IO.File]::Copy($src, $dst, $true)
}

function Delete-FileForce([string]$path) {
  if ([System.IO.File]::Exists($path)) {
    Clear-ReadOnly $path
    [System.IO.File]::Delete($path)
  }
}

function Remove-DirForce([string]$dir) {
  if (-not $dir -or -not [System.IO.Directory]::Exists($dir)) { return }
  try {
    foreach ($f in [System.IO.Directory]::GetFiles($dir, '*', [System.IO.SearchOption]::AllDirectories)) {
      Clear-ReadOnly $f
    }
    [System.IO.Directory]::Delete($dir, $true)
  } catch {}
}

function Write-TextAtomic([string]$targetPath, [string]$content) {
  $dir = [System.IO.Path]::GetDirectoryName($targetPath)
  if ($dir -and -not [System.IO.Directory]::Exists($dir)) {
    [System.IO.Directory]::CreateDirectory($dir) | Out-Null
  }
  $tmp = "$targetPath.$([System.Guid]::NewGuid().ToString('N')).tmp"
  try {
    [System.IO.File]::WriteAllText($tmp, $content, (New-Object System.Text.UTF8Encoding($false)))
    Clear-ReadOnly $targetPath
    $moved = $false
    for ($attempt = 1; $attempt -le 4; $attempt++) {
      try {
        if ([System.IO.File]::Exists($targetPath)) {
          [System.IO.File]::Replace($tmp, $targetPath, [NullString]::Value, $true)
        } else {
          [System.IO.File]::Move($tmp, $targetPath)
        }
        $moved = $true
        break
      } catch {
        if ($attempt -eq 4) { throw }
        Start-Sleep -Milliseconds 50
      }
    }
    if (-not $moved) {
      throw "Atomic replace failed for $targetPath"
    }
  } finally {
    try {
      if ([System.IO.File]::Exists($tmp)) {
        [System.IO.File]::Delete($tmp)
      }
    } catch {}
  }
}

function Write-UpdateState([string]$stage) {
  if ($null -eq $m -or -not $m.stateFile) { return }
  try {
    $sf = [string]$m.stateFile
    $stateObj = @{
      updateId    = [string]$m.updateId
      version     = [string]$m.version
      stage       = [string]$stage
      backupDir   = [string]$m.backupDir
      stageDir    = [string]$m.stageDir
      confirmFile = [string]$m.confirmFile
      updatedAt   = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
    } | ConvertTo-Json
    Write-TextAtomic $sf $stateObj
  } catch {
    Write-UpdateLog "Warning: failed to persist update state '$stage': $($_.Exception.Message)"
  }
}

function Test-UpdateConfirmed([string]$confirmFile, [string]$expectedId, [string]$stateFile) {
  if (-not $expectedId) { return $false }
  if ($confirmFile -and [System.IO.File]::Exists($confirmFile)) {
    try {
      $txt = [System.IO.File]::ReadAllText($confirmFile, (New-Object System.Text.UTF8Encoding($false)))
      $val = $txt.TrimStart([char]0xFEFF).Trim()
      if ($val -eq $expectedId) { return $true }
    } catch {}
  }
  if ($stateFile -and [System.IO.File]::Exists($stateFile)) {
    try {
      $raw = [System.IO.File]::ReadAllText($stateFile, (New-Object System.Text.UTF8Encoding($false)))
      $st = $raw.TrimStart([char]0xFEFF) | ConvertFrom-Json
      if ([string]$st.updateId -eq $expectedId -and [string]$st.stage -eq 'confirmed') {
        return $true
      }
    } catch {}
  }
  return $false
}

try {
  Write-UpdateLog "Updater script started (PID=$PID, scriptRoot=$PSScriptRoot)"
  $manifestPath = Join-Path $PSScriptRoot 'update_manifest.json'
  if (-not [System.IO.File]::Exists($manifestPath)) {
    throw "Manifest file not found: $manifestPath"
  }
  $rawManifest = [System.IO.File]::ReadAllText($manifestPath, (New-Object System.Text.UTF8Encoding($false)))
  $m = $rawManifest.TrimStart([char]0xFEFF) | ConvertFrom-Json
  if ($m.logFile) {
    $logFile = [string]$m.logFile
  }

  $parentPid = [int]$m.parentPid
  $exePath = Join-Path ([string]$m.installDir) ([string]$m.exeName)
  $copyRetries = 15
  if ($null -ne $m.PSObject.Properties['copyRetries'] -and [int]$m.copyRetries -gt 0) {
    $copyRetries = [int]$m.copyRetries
  }
  $copyRetryDelayMs = 400
  if ($null -ne $m.PSObject.Properties['copyRetryDelayMs'] -and [int]$m.copyRetryDelayMs -ge 0) {
    $copyRetryDelayMs = [int]$m.copyRetryDelayMs
  }

  Write-UpdateLog "Waiting for parent PID=$parentPid to exit..."
  $deadline = (Get-Date).AddSeconds(30)
  $parentExited = $false
  while ((Get-Date) -lt $deadline) {
    $proc = $null
    try {
      $proc = [System.Diagnostics.Process]::GetProcessById($parentPid)
      if ($proc.HasExited) {
        $parentExited = $true
        break
      }
    } catch {
      $parentExited = $true
      break
    } finally {
      if ($null -ne $proc) { $proc.Dispose() }
    }
    Start-Sleep -Milliseconds 250
  }
  if ($parentExited) {
    Write-UpdateLog "Parent PID=$parentPid exited; waiting 300ms for file handles to release."
    Start-Sleep -Milliseconds 300
  } else {
    Write-UpdateLog "Timed out waiting for parent PID=$parentPid; proceeding with retry loop."
  }

  $protected = New-Object 'System.Collections.Generic.HashSet[string]' ([System.StringComparer]::OrdinalIgnoreCase)
  foreach ($d in $m.protectedDirs) { [void]$protected.Add([string]$d) }

  Write-UpdateLog "Applying update v$($m.version) from $($m.payloadDir) to $($m.installDir)"
  Write-UpdateState 'replacing'
  if (-not [System.IO.Directory]::Exists([string]$m.backupDir)) {
    [System.IO.Directory]::CreateDirectory([string]$m.backupDir) | Out-Null
  }

  $payloadRoot = [System.IO.Path]::GetFullPath([string]$m.payloadDir).TrimEnd('\', '/')
  if (-not [System.IO.Directory]::Exists($payloadRoot)) {
    throw "Payload directory not found: $payloadRoot"
  }
  $files = [System.IO.Directory]::GetFiles($payloadRoot, '*', [System.IO.SearchOption]::AllDirectories)
  [Array]::Sort($files, [System.StringComparer]::OrdinalIgnoreCase)

  foreach ($srcFile in $files) {
    $rel = $srcFile.Substring($payloadRoot.Length).TrimStart('\', '/')
    $top = ($rel -split '[\\/]', 2)[0]
    if ($protected.Contains($top)) { continue }

    $dst = Join-Path ([string]$m.installDir) $rel
    if ([System.IO.File]::Exists($dst)) {
      $bak = Join-Path ([string]$m.backupDir) $rel
      Copy-FileForce $dst $bak
      $backedUp.Add($rel)
    } else {
      $createdNew.Add($rel)
    }

    $copied = $false
    $lastErr = $null
    for ($try = 1; $try -le $copyRetries; $try++) {
      try {
        Copy-FileForce $srcFile $dst
        $copied = $true
        break
      } catch {
        $lastErr = $_
        if ($try -lt $copyRetries -and $copyRetryDelayMs -gt 0) {
          Start-Sleep -Milliseconds $copyRetryDelayMs
        }
      }
    }
    if (-not $copied) {
      throw "Failed to replace $rel : $($lastErr.Exception.Message)"
    }
  }

  Write-UpdateState 'replaced'
  Write-UpdateLog "Files replaced for v$($m.version); launching new version and awaiting confirmation..."

  $updateId = [string]$m.updateId
  $confirmFile = [string]$m.confirmFile
  $targetVersion = [string]$m.version
  $confirmTimeoutMs = 15000
  if ($null -ne $m.PSObject.Properties['confirmTimeoutMs'] -and [int]$m.confirmTimeoutMs -ge 0) {
    $confirmTimeoutMs = [int]$m.confirmTimeoutMs
  }
  $requireConfirm = $true
  if ($null -ne $m.PSObject.Properties['requireConfirm']) {
    $requireConfirm = [bool]$m.requireConfirm
  }

  $psi = New-Object System.Diagnostics.ProcessStartInfo
  $psi.FileName = $exePath
  $psi.WorkingDirectory = [string]$m.installDir
  $psi.UseShellExecute = $false
  if ($null -ne $m.PSObject.Properties['launchArgs'] -and $m.launchArgs) {
    $psi.Arguments = [string]$m.launchArgs
  }
  if ($updateId) {
    $psi.EnvironmentVariables['OKM_UPDATE_ID'] = $updateId
  }
  if ($confirmFile) {
    $psi.EnvironmentVariables['OKM_UPDATE_CONFIRM_FILE'] = $confirmFile
  }
  if ($targetVersion) {
    $psi.EnvironmentVariables['OKM_UPDATE_VERSION'] = $targetVersion
  }

  Write-UpdateState 'launching'
  $newProc = [System.Diagnostics.Process]::Start($psi)
  if ($null -eq $newProc) {
    throw "Failed to start new version process: Process.Start returned null"
  }

  $stateFile = [string]$m.stateFile
  $confirmed = $false
  $confirmDeadline = (Get-Date).AddMilliseconds($confirmTimeoutMs)
  while ($true) {
    if (Test-UpdateConfirmed $confirmFile $updateId $stateFile) {
      $confirmed = $true
      break
    }
    if ($newProc.HasExited) {
      if (Test-UpdateConfirmed $confirmFile $updateId $stateFile) {
        $confirmed = $true
        break
      }
      if ($newProc.ExitCode -ne 0) {
        throw "New version exited immediately with code $($newProc.ExitCode)"
      }
      if ($requireConfirm) {
        throw "New version exited before confirming startup"
      }
      $confirmed = $true
      break
    }
    if ((Get-Date) -ge $confirmDeadline) {
      break
    }
    Start-Sleep -Milliseconds 100
  }
  $newProcPid = $newProc.Id
  $newProc.Dispose()

  if ($confirmed) {
    if ($confirmFile) {
      try { Delete-FileForce $confirmFile } catch {}
    }
    Write-UpdateLog "Update v$($m.version) confirmed and applied successfully."
  } else {
    Write-UpdateLog "New version still starting (PID=$newProcPid); keeping backup until app confirms startup."
  }
  exit 0
} catch {
  $errMsg = $_.Exception.Message
  Write-UpdateLog "Update FAILED: $errMsg; rolling back..."
  $restoreFailures = New-Object 'System.Collections.Generic.List[string]'
  if ($null -ne $m) {
    foreach ($rel in $backedUp) {
      try {
        $bak = Join-Path ([string]$m.backupDir) $rel
        $dst = Join-Path ([string]$m.installDir) $rel
        if (-not [System.IO.File]::Exists($bak)) {
          $restoreFailures.Add("missing backup for $rel")
          continue
        }
        Copy-FileForce $bak $dst
      } catch {
        $restoreFailures.Add("restore failed for ${rel}: $($_.Exception.Message)")
      }
    }
    foreach ($rel in $createdNew) {
      try {
        $dst = Join-Path ([string]$m.installDir) $rel
        Delete-FileForce $dst
      } catch {
        $restoreFailures.Add("delete new failed for ${rel}: $($_.Exception.Message)")
      }
    }
    if ($restoreFailures.Count -eq 0) {
      Write-UpdateState 'rollback_complete'
      Write-UpdateLog "Rollback completed cleanly."
    } else {
      Write-UpdateState 'rollback_incomplete'
      Write-UpdateLog "Rollback INCOMPLETE ($($restoreFailures -join '; ')); backup preserved at $($m.backupDir)"
    }
    try {
      $errFile = [string]$m.errorFile
      $obj = @{
        timestamp = (Get-Date).ToUniversalTime().ToString('yyyy-MM-ddTHH:mm:ssZ')
        version   = [string]$m.version
        error     = [string]$errMsg
        rollbackIncomplete = ($restoreFailures.Count -gt 0)
      } | ConvertTo-Json
      Write-TextAtomic $errFile $obj
    } catch {}
    if ($restoreFailures.Count -eq 0 -and $exePath -and [System.IO.File]::Exists($exePath)) {
      try {
        Start-Process -FilePath $exePath -WorkingDirectory ([string]$m.installDir) -WindowStyle Normal
      } catch {}
    }
  }
  exit 1
}
"#;

#[cfg(windows)]
fn resolve_windows_powershell() -> PathBuf {
    if let Some(root) = std::env::var_os("SystemRoot") {
        let candidate = PathBuf::from(root)
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        if candidate.is_file() {
            return candidate;
        }
    }
    PathBuf::from("powershell.exe")
}

fn prepare_and_spawn_updater_with_options(
    staged: &StagedUpdateInfo,
    target_install_dir: &Path,
    current_pid: u32,
    copy_retries: u32,
    copy_retry_delay_ms: u64,
    confirm_timeout_ms: u64,
    require_confirm: bool,
    launch_args: Option<&str>,
) -> Result<(), CoreError> {
    let stage_dir = PathBuf::from(&staged.stage_dir);
    let payload_dir = PathBuf::from(&staged.payload_dir);
    if !payload_dir.join(APP_EXE_NAME).is_file() {
        return Err(CoreError::InvalidConfig("暂存更新包已失效，请重新下载".into()));
    }

    let update_id = Uuid::new_v4().simple().to_string()[..12].to_string();
    let short_id = &update_id[..8];
    let backup_dir = target_install_dir.join(format!(".okm_update_backup_{short_id}"));
    let state_file = update_state_path_in(target_install_dir);
    let confirm_file = target_install_dir
        .join("data")
        .join(format!("update_confirmed_{update_id}.txt"));
    let manifest_path = stage_dir.join("update_manifest.json");
    let script_path = stage_dir.join("apply_update.ps1");

    let initial_state = UpdateTaskState {
        update_id: update_id.clone(),
        version: staged.version.clone(),
        stage: "preparing".to_string(),
        backup_dir: backup_dir.to_string_lossy().into_owned(),
        stage_dir: stage_dir.to_string_lossy().into_owned(),
        confirm_file: confirm_file.to_string_lossy().into_owned(),
        updated_at: now_rfc3339_utc_approx(),
    };
    write_update_state_in(target_install_dir, &initial_state)?;

    let mut manifest = serde_json::json!({
        "updateId": update_id,
        "parentPid": current_pid,
        "version": staged.version,
        "installDir": target_install_dir.to_string_lossy(),
        "payloadDir": payload_dir.to_string_lossy(),
        "backupDir": backup_dir.to_string_lossy(),
        "stageDir": stage_dir.to_string_lossy(),
        "stateFile": state_file.to_string_lossy(),
        "confirmFile": confirm_file.to_string_lossy(),
        "confirmTimeoutMs": confirm_timeout_ms,
        "requireConfirm": require_confirm,
        "exeName": APP_EXE_NAME,
        "logFile": target_install_dir.join("logs").join("okm-update.log").to_string_lossy(),
        "errorFile": target_install_dir.join("data").join("update_last_error.json").to_string_lossy(),
        "protectedDirs": PROTECTED_USER_DIRS,
        "copyRetries": copy_retries,
        "copyRetryDelayMs": copy_retry_delay_ms,
    });
    if let Some(args) = launch_args {
        manifest["launchArgs"] = Value::String(args.to_string());
    }
    fs::write(&manifest_path, serde_json::to_string_pretty(&manifest)?)?;

    // UTF-8 BOM ensures Windows PowerShell 5.1 parses the script safely on any system locale
    let mut script_bytes = Vec::with_capacity(3 + APPLY_UPDATE_PS1.len());
    script_bytes.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    script_bytes.extend_from_slice(APPLY_UPDATE_PS1.as_bytes());
    fs::write(&script_path, script_bytes)?;

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // NOTE: Do NOT combine DETACHED_PROCESS with CREATE_NO_WINDOW; DETACHED_PROCESS
        // overrides CREATE_NO_WINDOW and causes Windows PowerShell 5.1 to exit silently
        // without running the script when no console is attached.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        Command::new(resolve_windows_powershell())
            .args([
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&script_path)
            .env_remove("OKM_UPDATE_ID")
            .env_remove("OKM_UPDATE_CONFIRM_FILE")
            .env_remove("OKM_UPDATE_VERSION")
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
            .spawn()?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (manifest_path, script_path, copy_retries, copy_retry_delay_ms);
        Err(CoreError::InvalidConfig(
            "self-updater is only supported on Windows".into(),
        ))
    }
}

pub fn prepare_and_spawn_updater(
    staged: &StagedUpdateInfo,
    target_install_dir: &Path,
    current_pid: u32,
) -> Result<(), CoreError> {
    prepare_and_spawn_updater_with_options(
        staged,
        target_install_dir,
        current_pid,
        15,
        400,
        15_000,
        true,
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unpacker::crypto::crc32_ieee;
    use std::io::Write;

    fn build_minimal_x64_pe() -> Vec<u8> {
        let mut pe = vec![0u8; 0x200];
        pe[0] = b'M';
        pe[1] = b'Z';
        pe[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        pe[0x80..0x84].copy_from_slice(b"PE\0\0");
        pe[0x84..0x86].copy_from_slice(&0x8664u16.to_le_bytes()); // IMAGE_FILE_MACHINE_AMD64
        pe[0x86..0x88].copy_from_slice(&1u16.to_le_bytes()); // NumberOfSections
        pe[0x94..0x96].copy_from_slice(&0xF0u16.to_le_bytes()); // SizeOfOptionalHeader
        pe[0x98..0x9A].copy_from_slice(&0x020Bu16.to_le_bytes()); // PE32+ magic
        pe
    }

    fn build_store_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();
        for &(name, data) in entries {
            let off = out.len() as u32;
            let nb = name.as_bytes();
            let crc = crc32_ieee(data);
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20u16.to_le_bytes());
            out.extend_from_slice(&0x0800u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(nb);
            out.extend_from_slice(data);

            cd.extend_from_slice(b"PK\x01\x02");
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0x0800u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&off.to_le_bytes());
            cd.extend_from_slice(nb);
        }
        let cd_off = out.len() as u32;
        out.extend_from_slice(&cd);
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(cd.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn semver_comparison_handles_v_prefix_and_prerelease() {
        assert_eq!(compare_versions("v0.3.1", "0.3.0"), Ordering::Greater);
        assert_eq!(compare_versions("0.3.0", "v0.3.0"), Ordering::Equal);
        assert_eq!(compare_versions("0.3.0", "0.3.0-beta.1"), Ordering::Greater);
        assert_eq!(compare_versions("0.2.7", "0.3.0"), Ordering::Less);
        assert_eq!(compare_versions("1.0.0", "0.99.99"), Ordering::Greater);
    }

    #[test]
    fn extract_sha256_from_digest_and_release_notes() {
        let h = "afd7aa85ebe54c9df9c093cf65c8411031b53c93c9d98695f5c4217adcd0b8d9";
        assert_eq!(
            extract_expected_sha256(Some(&format!("sha256:{}", h.to_uppercase())), ""),
            Some(h.to_string())
        );
        let body = format!("## 下载与校验\n- **SHA-256**：`{h}`\n");
        assert_eq!(extract_expected_sha256(None, &body), Some(h.to_string()));
        assert_eq!(extract_expected_sha256(None, "no checksum here"), None);

        let sums = format!("0000000000000000000000000000000000000000000000000000000000000000  other.zip\n{h} *Gemikami-Atelier-v0.3.0-windows-x64.zip\n");
        assert_eq!(
            extract_sha256_from_text(&sums, "Gemikami-Atelier-v0.3.0-windows-x64.zip"),
            Some(h.to_string())
        );
    }

    #[test]
    fn mirror_prefix_normalizes_and_validates_scheme() {
        assert_eq!(
            apply_mirror_prefix("", "https://github.com/a/b.zip").unwrap(),
            "https://github.com/a/b.zip"
        );
        assert_eq!(
            apply_mirror_prefix("https://gh-proxy.com", "https://github.com/a/b.zip").unwrap(),
            "https://gh-proxy.com/https://github.com/a/b.zip"
        );
        assert_eq!(
            apply_mirror_prefix("https://mirror.example/get?u={url}", "https://github.com/a/b.zip")
                .unwrap(),
            "https://mirror.example/get?u=https://github.com/a/b.zip"
        );
        assert!(apply_mirror_prefix("ftp://bad.example", "https://github.com/a/b.zip").is_err());
    }

    #[test]
    fn stage_update_zip_validates_sha256_pe_and_strips_user_dirs() {
        let base = std::env::temp_dir().join(format!("okm_upd_test_{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&base).unwrap();
        let pe = build_minimal_x64_pe();
        let zip_bytes = build_store_zip(&[
            ("Gemikami-Atelier/gemikami-atelier.exe", &pe),
            ("Gemikami-Atelier/data/library.json", b"{}"),
            ("Gemikami-Atelier/README.md", b"# Test"),
        ]);
        let zip_path = base.join("pkg.zip");
        let mut f = fs::File::create(&zip_path).unwrap();
        f.write_all(&zip_bytes).unwrap();
        drop(f);
        let good_sha = crate::pe::sha256_file(&zip_path).unwrap();
        let cancel = AtomicBool::new(false);

        // Bad SHA-256 must fail and remove stage directory
        let bad_stage = base.join("stage_bad");
        fs::create_dir_all(&bad_stage).unwrap();
        let err = stage_update_from_zip(
            &zip_path,
            "0.3.1",
            "0000000000000000000000000000000000000000000000000000000000000000",
            &bad_stage,
            &cancel,
            |_| {},
        );
        assert!(err.is_err());
        assert!(!bad_stage.exists());

        // Valid SHA-256 unwraps top folder, validates x64 PE, and strips data/
        let ok_stage = base.join("stage_ok");
        fs::create_dir_all(&ok_stage).unwrap();
        let staged = stage_update_from_zip(
            &zip_path,
            "0.3.1",
            &good_sha,
            &ok_stage,
            &cancel,
            |_| {},
        )
        .unwrap();
        let payload = PathBuf::from(&staged.payload_dir);
        assert!(payload.join(APP_EXE_NAME).is_file());
        assert!(payload.join("README.md").is_file());
        assert!(!payload.join("data").exists());
        assert!(!zip_path.exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn update_settings_roundtrip() {
        let base = std::env::temp_dir().join(format!("okm_upd_set_{}", Uuid::new_v4().simple()));
        let path = base.join("update_settings.json");
        let s = UpdateSettings {
            auto_check_on_startup: false,
            proxy_url: " http://127.0.0.1:7890 ".into(),
            mirror_prefix: " https://gh-proxy.com/ ".into(),
            allow_online_covers: false,
        };
        s.save_atomic(&path).unwrap();
        let loaded = UpdateSettings::load_or_default(&path).unwrap();
        assert!(!loaded.auto_check_on_startup);
        assert_eq!(loaded.proxy_url, "http://127.0.0.1:7890");
        assert_eq!(loaded.mirror_prefix, "https://gh-proxy.com/");
        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(windows)]
    #[test]
    fn apply_updater_replaces_files_preserves_data_and_relaunches() {
        use std::os::windows::process::CommandExt;
        use std::time::{Duration, Instant};

        let sys_root = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()));
        let whoami = sys_root.join("System32").join("whoami.exe");
        let ps_exe = resolve_windows_powershell();
        assert!(whoami.is_file() && ps_exe.is_file());
        let expected_exe_bytes = fs::read(&ps_exe).unwrap();

        let install_dir = std::env::temp_dir().join(format!("okm_upd_e2e_ok_{}", Uuid::new_v4().simple()));
        let stage_dir = install_dir.join(".okm_update_stage_0.3.2_test");
        let extracted_dir = stage_dir.join("extracted");
        let payload_dir = extracted_dir.join("Gemikami-Atelier-v0.3.2-windows-x64");
        fs::create_dir_all(install_dir.join("data")).unwrap();
        fs::create_dir_all(payload_dir.join("sub")).unwrap();

        fs::copy(&whoami, install_dir.join(APP_EXE_NAME)).unwrap();
        fs::write(install_dir.join("README.md"), b"old-v1").unwrap();
        fs::write(install_dir.join("data").join("library.json"), b"keep-user-data").unwrap();

        fs::copy(&ps_exe, payload_dir.join(APP_EXE_NAME)).unwrap();
        fs::write(payload_dir.join("README.md"), b"new-v2").unwrap();
        fs::write(payload_dir.join("sub").join("added.txt"), b"extra").unwrap();

        let staged = StagedUpdateInfo {
            version: "0.3.2".into(),
            stage_dir: stage_dir.to_string_lossy().into_owned(),
            payload_dir: payload_dir.to_string_lossy().into_owned(),
            sha256: "0".repeat(64),
            file_count: 3,
        };

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut dummy_parent = Command::new(&ps_exe)
            .args(["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", "Start-Sleep -Milliseconds 300"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let parent_pid = dummy_parent.id();

        prepare_and_spawn_updater_with_options(
            &staged,
            &install_dir,
            parent_pid,
            15,
            200,
            6000,
            true,
            Some("-NoLogo -NoProfile -NonInteractive -Command \"Start-Sleep -Milliseconds 1800\""),
        )
        .unwrap();

        let log_path = install_dir.join("logs").join("okm-update.log");
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut saw_launching_with_backup = false;
        while Instant::now() < deadline {
            if let Some(st) = read_update_state_in(&install_dir) {
                if st.stage == "launching" {
                    assert!(
                        Path::new(&st.backup_dir).is_dir(),
                        "backup dir must remain intact while awaiting startup confirmation"
                    );
                    saw_launching_with_backup = true;
                    confirm_update_startup(&install_dir, "0.3.2");
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(saw_launching_with_backup, "updater never entered launching state with backup intact");

        let mut succeeded = false;
        while Instant::now() < deadline {
            if let Ok(text) = fs::read_to_string(&log_path) {
                if text.contains("confirmed and applied successfully") {
                    succeeded = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let _ = dummy_parent.wait();

        let log_contents = fs::read_to_string(&log_path).unwrap_or_default();
        assert!(succeeded, "updater log did not report confirmed success:\n{log_contents}");
        assert_eq!(fs::read_to_string(install_dir.join("README.md")).unwrap(), "new-v2");
        assert_eq!(fs::read_to_string(install_dir.join("sub").join("added.txt")).unwrap(), "extra");
        assert_eq!(fs::read(install_dir.join(APP_EXE_NAME)).unwrap(), expected_exe_bytes);
        assert_eq!(
            fs::read_to_string(install_dir.join("data").join("library.json")).unwrap(),
            "keep-user-data"
        );
        assert!(!install_dir.join("data").join("update_last_error.json").exists());
        assert!(!extracted_dir.exists());
        let leftovers: Vec<_> = fs::read_dir(&install_dir)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(".okm_update_backup_"))
            .collect();
        assert!(leftovers.is_empty(), "backup dir should be cleaned up after confirm: {leftovers:?}");
        assert_eq!(read_update_state_in(&install_dir).unwrap().stage, "confirmed");

        let _ = fs::remove_dir_all(&install_dir);
    }

    #[cfg(windows)]
    #[test]
    fn apply_updater_rolls_back_when_relaunch_fails() {
        use std::time::{Duration, Instant};

        let sys_root = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()));
        let whoami = sys_root.join("System32").join("whoami.exe");
        assert!(whoami.is_file());
        let orig_exe = fs::read(&whoami).unwrap();

        let install_dir = std::env::temp_dir().join(format!("okm_upd_e2e_badexe_{}", Uuid::new_v4().simple()));
        let stage_dir = install_dir.join(".okm_update_stage_0.3.2_badexe");
        let payload_dir = stage_dir.join("extracted").join("pkg");
        fs::create_dir_all(install_dir.join("data")).unwrap();
        fs::create_dir_all(&payload_dir).unwrap();

        fs::copy(&whoami, install_dir.join(APP_EXE_NAME)).unwrap();
        fs::write(install_dir.join("README.md"), b"prev").unwrap();
        fs::write(install_dir.join("data").join("library.json"), b"keep").unwrap();

        fs::write(payload_dir.join(APP_EXE_NAME), b"not-a-valid-pe").unwrap();
        fs::write(payload_dir.join("README.md"), b"next").unwrap();
        fs::write(payload_dir.join("added.txt"), b"remove-me").unwrap();

        let staged = StagedUpdateInfo {
            version: "0.3.2".into(),
            stage_dir: stage_dir.to_string_lossy().into_owned(),
            payload_dir: payload_dir.to_string_lossy().into_owned(),
            sha256: "0".repeat(64),
            file_count: 3,
        };

        prepare_and_spawn_updater_with_options(
            &staged,
            &install_dir,
            999_999_999,
            2,
            50,
            2000,
            true,
            None,
        )
        .unwrap();

        let log_path = install_dir.join("logs").join("okm-update.log");
        let err_path = install_dir.join("data").join("update_last_error.json");
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut rolled_back = false;
        while Instant::now() < deadline {
            if err_path.is_file() {
                if let Ok(text) = fs::read_to_string(&log_path) {
                    if text.contains("Rollback completed cleanly") {
                        rolled_back = true;
                        break;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        let log_contents = fs::read_to_string(&log_path).unwrap_or_default();
        assert!(rolled_back, "expected clean rollback on relaunch failure:\n{log_contents}");
        assert!(!log_contents.contains("applied successfully"));
        assert_eq!(fs::read_to_string(install_dir.join("README.md")).unwrap(), "prev");
        assert_eq!(fs::read(install_dir.join(APP_EXE_NAME)).unwrap(), orig_exe);
        assert!(!install_dir.join("added.txt").exists());
        assert_eq!(fs::read_to_string(install_dir.join("data").join("library.json")).unwrap(), "keep");
        assert_eq!(read_update_state_in(&install_dir).unwrap().stage, "rollback_complete");

        let _ = fs::remove_dir_all(&install_dir);
    }

    #[cfg(windows)]
    #[test]
    fn apply_updater_rolls_back_when_new_version_exits_before_confirm() {
        use std::time::{Duration, Instant};

        let sys_root = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()));
        let whoami = sys_root.join("System32").join("whoami.exe");
        let hostname = sys_root.join("System32").join("hostname.exe");
        assert!(whoami.is_file() && hostname.is_file());
        let orig_exe = fs::read(&whoami).unwrap();

        let install_dir = std::env::temp_dir().join(format!("okm_upd_e2e_noconfirm_{}", Uuid::new_v4().simple()));
        let stage_dir = install_dir.join(".okm_update_stage_0.3.2_nc");
        let payload_dir = stage_dir.join("extracted").join("pkg");
        fs::create_dir_all(install_dir.join("data")).unwrap();
        fs::create_dir_all(&payload_dir).unwrap();

        fs::copy(&whoami, install_dir.join(APP_EXE_NAME)).unwrap();
        fs::write(install_dir.join("README.md"), b"prev").unwrap();

        fs::copy(&hostname, payload_dir.join(APP_EXE_NAME)).unwrap();
        fs::write(payload_dir.join("README.md"), b"next").unwrap();
        fs::write(payload_dir.join("new.txt"), b"should-rollback").unwrap();

        let staged = StagedUpdateInfo {
            version: "0.3.2".into(),
            stage_dir: stage_dir.to_string_lossy().into_owned(),
            payload_dir: payload_dir.to_string_lossy().into_owned(),
            sha256: "0".repeat(64),
            file_count: 3,
        };

        prepare_and_spawn_updater_with_options(
            &staged,
            &install_dir,
            999_999_999,
            2,
            50,
            4000,
            true,
            None,
        )
        .unwrap();

        let log_path = install_dir.join("logs").join("okm-update.log");
        let err_path = install_dir.join("data").join("update_last_error.json");
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut rolled_back = false;
        while Instant::now() < deadline {
            if err_path.is_file() {
                if let Ok(text) = fs::read_to_string(&log_path) {
                    if text.contains("Rollback completed cleanly") {
                        rolled_back = true;
                        break;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        let log_contents = fs::read_to_string(&log_path).unwrap_or_default();
        assert!(rolled_back, "expected rollback when new version exited unconfirmed:\n{log_contents}");
        assert!(!log_contents.contains("applied successfully"));
        assert_eq!(fs::read_to_string(install_dir.join("README.md")).unwrap(), "prev");
        assert_eq!(fs::read(install_dir.join(APP_EXE_NAME)).unwrap(), orig_exe);
        assert!(!install_dir.join("new.txt").exists());

        let _ = fs::remove_dir_all(&install_dir);
    }

    #[test]
    fn cleanup_stale_update_artifacts_preserves_unconfirmed_and_rollback_backups() {
        let root = std::env::temp_dir().join(format!("okm_upd_clean_{}", Uuid::new_v4().simple()));
        let backup = root.join(".okm_update_backup_11112222");
        let stage = root.join(".okm_update_stage_0.3.2_abcd");
        fs::create_dir_all(&backup).unwrap();
        fs::create_dir_all(&stage).unwrap();
        fs::write(backup.join("keep.txt"), b"prev").unwrap();

        write_update_state_in(
            &root,
            &UpdateTaskState {
                update_id: "id1".into(),
                version: "0.3.2".into(),
                stage: "launching".into(),
                backup_dir: backup.to_string_lossy().into_owned(),
                stage_dir: stage.to_string_lossy().into_owned(),
                confirm_file: String::new(),
                updated_at: "1".into(),
            },
        )
        .unwrap();
        cleanup_stale_update_artifacts(&root);
        assert!(backup.is_dir());
        assert!(stage.is_dir());

        write_update_state_in(
            &root,
            &UpdateTaskState {
                update_id: "id1".into(),
                version: "0.3.2".into(),
                stage: "rollback_incomplete".into(),
                backup_dir: backup.to_string_lossy().into_owned(),
                stage_dir: stage.to_string_lossy().into_owned(),
                confirm_file: String::new(),
                updated_at: "2".into(),
            },
        )
        .unwrap();
        cleanup_stale_update_artifacts(&root);
        assert!(backup.is_dir());

        write_update_state_in(
            &root,
            &UpdateTaskState {
                update_id: "id1".into(),
                version: "0.3.2".into(),
                stage: "confirmed".into(),
                backup_dir: backup.to_string_lossy().into_owned(),
                stage_dir: stage.to_string_lossy().into_owned(),
                confirm_file: String::new(),
                updated_at: "3".into(),
            },
        )
        .unwrap();
        cleanup_stale_update_artifacts(&root);
        assert!(!backup.exists());
        assert!(!stage.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn apply_updater_rolls_back_and_records_error_when_locked() {
        use std::os::windows::fs::OpenOptionsExt;
        use std::time::{Duration, Instant};

        let sys_root = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()));
        let whoami = sys_root.join("System32").join("whoami.exe");
        assert!(whoami.is_file());

        let install_dir = std::env::temp_dir().join(format!("okm_upd_e2e_rb_{}", Uuid::new_v4().simple()));
        let stage_dir = install_dir.join(".okm_update_stage_0.3.2_rb");
        let payload_dir = stage_dir.join("extracted").join("pkg");
        fs::create_dir_all(&install_dir).unwrap();
        fs::create_dir_all(&payload_dir).unwrap();

        fs::copy(&whoami, install_dir.join(APP_EXE_NAME)).unwrap();
        fs::write(install_dir.join("a_first.txt"), b"orig-a").unwrap();
        fs::write(install_dir.join("z_locked.txt"), b"orig-locked").unwrap();

        fs::copy(&whoami, payload_dir.join(APP_EXE_NAME)).unwrap();
        fs::write(payload_dir.join("a_first.txt"), b"new-a").unwrap();
        fs::write(payload_dir.join("new_only.txt"), b"should-be-removed").unwrap();
        fs::write(payload_dir.join("z_locked.txt"), b"new-locked").unwrap();

        let lock_handle = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(install_dir.join("z_locked.txt"))
            .unwrap();

        let staged = StagedUpdateInfo {
            version: "0.3.2".into(),
            stage_dir: stage_dir.to_string_lossy().into_owned(),
            payload_dir: payload_dir.to_string_lossy().into_owned(),
            sha256: "0".repeat(64),
            file_count: 4,
        };

        prepare_and_spawn_updater_with_options(
            &staged,
            &install_dir,
            999_999_999,
            2,
            100,
            2000,
            true,
            None,
        )
        .unwrap();

        let log_path = install_dir.join("logs").join("okm-update.log");
        let err_path = install_dir.join("data").join("update_last_error.json");
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut failed_logged = false;
        while Instant::now() < deadline {
            if err_path.is_file() {
                if let Ok(text) = fs::read_to_string(&log_path) {
                    if text.contains("Update FAILED") {
                        failed_logged = true;
                        break;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        drop(lock_handle);

        let log_contents = fs::read_to_string(&log_path).unwrap_or_default();
        assert!(failed_logged, "expected rollback failure log:\n{log_contents}");
        assert_eq!(fs::read_to_string(install_dir.join("a_first.txt")).unwrap(), "orig-a");
        assert!(!install_dir.join("new_only.txt").exists());
        let err_text = fs::read_to_string(&err_path).unwrap();
        let parsed: LastUpdateError = serde_json::from_str(err_text.trim_start_matches('\u{feff}')).unwrap();
        assert_eq!(parsed.version, "0.3.2");
        assert!(!parsed.error.trim().is_empty());

        let _ = fs::remove_dir_all(&install_dir);
    }

    #[test]
    fn recheck_failed_ack_keeps_rollback_files() {
        assert!(std::env::var_os("OKM_UPDATE_CONFIRM_FILE").is_none());
        let root = std::env::temp_dir().join(format!("okm_recheck_{}", Uuid::new_v4().simple()));
        let backup = root.join(".okm_update_backup_12345678");
        fs::create_dir_all(&backup).unwrap();
        fs::write(backup.join("prev.txt"), b"old").unwrap();
        let ack = root.join("data/ack.txt");
        // A directory at the requested file path forces a portable write failure.
        fs::create_dir_all(&ack).unwrap();
        write_update_state_in(
            &root,
            &UpdateTaskState {
                update_id: "fresh".into(),
                version: "0.4.0".into(),
                stage: "launching".into(),
                backup_dir: backup.display().to_string(),
                stage_dir: String::new(),
                confirm_file: ack.display().to_string(),
                updated_at: "1".into(),
            },
        )
        .unwrap();
        confirm_update_startup(&root, "0.4.0");
        let state = read_update_state_in(&root).unwrap();
        let observed = (ack.is_file(), backup.join("prev.txt").is_file(), state.stage);
        let _ = fs::remove_dir_all(&root);
        assert_eq!(observed, (false, true, "launching".to_string()));
    }

    #[test]
    fn recheck_unreadable_state_preserves_unknown_backup() {
        let root = std::env::temp_dir().join(format!("okm_recheck_{}", Uuid::new_v4().simple()));
        let backup = root.join(".okm_update_backup_12345678");
        fs::create_dir_all(&backup).unwrap();
        fs::write(backup.join("prev.txt"), b"old").unwrap();
        fs::create_dir_all(root.join("data")).unwrap();
        fs::write(update_state_path_in(&root), b"{").unwrap();
        cleanup_stale_update_artifacts(&root);
        let retained = backup.join("prev.txt").is_file();
        let _ = fs::remove_dir_all(&root);
        assert!(retained, "deleted a backup without a readable update record");
    }

    #[test]
    fn cleanup_stale_update_artifacts_strict_whitelist_preserves_missing_and_unlisted() {
        let root = std::env::temp_dir().join(format!("okm_upd_wl_{}", Uuid::new_v4().simple()));
        let known_backup = root.join(".okm_update_backup_aaaaaaaa");
        let unknown_backup = root.join(".okm_update_backup_bbbbbbbb");
        let known_stage = root.join(".okm_update_stage_0.4.0_aaaa");
        let unknown_stage = root.join(".okm_update_stage_0.4.0_bbbb");
        let confirm_file = root.join("data").join("update_confirmed_id1.txt");
        fs::create_dir_all(&known_backup).unwrap();
        fs::create_dir_all(&unknown_backup).unwrap();
        fs::create_dir_all(&known_stage).unwrap();
        fs::create_dir_all(&unknown_stage).unwrap();
        fs::create_dir_all(root.join("data")).unwrap();
        fs::write(known_backup.join("old.txt"), b"old").unwrap();
        fs::write(unknown_backup.join("keep.txt"), b"keep").unwrap();
        fs::write(&confirm_file, b"id1").unwrap();

        // Missing update_state.json must preserve everything.
        cleanup_stale_update_artifacts(&root);
        assert!(known_backup.join("old.txt").is_file());
        assert!(unknown_backup.join("keep.txt").is_file());
        assert!(known_stage.is_dir());
        assert!(unknown_stage.is_dir());

        // Confirmed state must only delete whitelisted backup/stage and confirm_file.
        write_update_state_in(
            &root,
            &UpdateTaskState {
                update_id: "id1".into(),
                version: "0.4.0".into(),
                stage: "confirmed".into(),
                backup_dir: known_backup.display().to_string(),
                stage_dir: known_stage.display().to_string(),
                confirm_file: confirm_file.display().to_string(),
                updated_at: "1".into(),
            },
        )
        .unwrap();
        cleanup_stale_update_artifacts(&root);
        assert!(!known_backup.exists());
        assert!(!known_stage.exists());
        assert!(!confirm_file.exists());
        assert!(unknown_backup.join("keep.txt").is_file());
        assert!(unknown_stage.is_dir());

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn apply_updater_preserves_backup_on_confirm_timeout_and_allows_late_confirm() {
        use std::time::{Duration, Instant};

        let sys_root = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()));
        let whoami = sys_root.join("System32").join("whoami.exe");
        let ps_exe = resolve_windows_powershell();
        assert!(whoami.is_file() && ps_exe.is_file());

        let install_dir = std::env::temp_dir().join(format!("okm_upd_e2e_timeout_{}", Uuid::new_v4().simple()));
        let stage_dir = install_dir.join(".okm_update_stage_0.4.0_to");
        let extracted_dir = stage_dir.join("extracted");
        let payload_dir = extracted_dir.join("pkg");
        fs::create_dir_all(install_dir.join("data")).unwrap();
        fs::create_dir_all(&payload_dir).unwrap();

        fs::copy(&whoami, install_dir.join(APP_EXE_NAME)).unwrap();
        fs::write(install_dir.join("README.md"), b"old").unwrap();

        fs::copy(&ps_exe, payload_dir.join(APP_EXE_NAME)).unwrap();
        fs::write(payload_dir.join("README.md"), b"new").unwrap();

        let staged = StagedUpdateInfo {
            version: "0.4.0".into(),
            stage_dir: stage_dir.to_string_lossy().into_owned(),
            payload_dir: payload_dir.to_string_lossy().into_owned(),
            sha256: "0".repeat(64),
            file_count: 2,
        };

        // New process stays alive for 2500ms while confirmTimeoutMs is only 600ms.
        prepare_and_spawn_updater_with_options(
            &staged,
            &install_dir,
            999_999_999,
            2,
            50,
            600,
            true,
            Some("-NoLogo -NoProfile -NonInteractive -Command \"Start-Sleep -Milliseconds 2500\""),
        )
        .unwrap();

        let log_path = install_dir.join("logs").join("okm-update.log");
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut timed_out_cleanly = false;
        while Instant::now() < deadline {
            if let Ok(text) = fs::read_to_string(&log_path) {
                if text.contains("keeping backup until app confirms startup") {
                    timed_out_cleanly = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(100));
        }

        let log_contents = fs::read_to_string(&log_path).unwrap_or_default();
        assert!(timed_out_cleanly, "expected clean timeout keeping backup:\n{log_contents}");
        let state = read_update_state_in(&install_dir).unwrap();
        assert_eq!(state.stage, "launching");
        assert!(Path::new(&state.backup_dir).is_dir(), "backup must stay intact on timeout");
        assert_eq!(fs::read_to_string(install_dir.join("README.md")).unwrap(), "new");
        assert!(!install_dir.join("data").join("update_last_error.json").exists());

        // Late confirmation from app after bootstrap succeeds and cleans up backup.
        assert!(try_confirm_update_startup(&install_dir, "0.4.0").unwrap());
        assert_eq!(read_update_state_in(&install_dir).unwrap().stage, "confirmed");
        assert!(!Path::new(&state.backup_dir).exists());
        assert!(!extracted_dir.exists());

        cleanup_stale_update_artifacts(&install_dir);
        assert!(!stage_dir.exists());
        let _ = fs::remove_dir_all(&install_dir);
    }

    #[cfg(windows)]
    #[test]
    fn confirm_update_startup_state_write_failure_rolls_back_ack_and_keeps_backup() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x1;

        let root = std::env::temp_dir().join(format!("okm_upd_stfail_{}", Uuid::new_v4().simple()));
        let backup = root.join(".okm_update_backup_99998888");
        fs::create_dir_all(&backup).unwrap();
        fs::write(backup.join("prev.txt"), b"old").unwrap();
        let ack = root.join("data").join("ack.txt");
        write_update_state_in(
            &root,
            &UpdateTaskState {
                update_id: "stfail".into(),
                version: "0.4.0".into(),
                stage: "launching".into(),
                backup_dir: backup.display().to_string(),
                stage_dir: String::new(),
                confirm_file: ack.display().to_string(),
                updated_at: "1".into(),
            },
        )
        .unwrap();

        // Hold a read-only handle without DELETE/WRITE share so reading succeeds but atomic replace fails.
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(update_state_path_in(&root))
            .unwrap();

        let res = try_confirm_update_startup(&root, "0.4.0");
        drop(lock);

        assert!(res.is_err(), "expected state write failure when update_state.json is locked");
        assert!(!ack.exists(), "ack file must be removed if persisting confirmed state fails");
        assert!(backup.join("prev.txt").is_file(), "backup must be preserved on state write failure");
        assert_eq!(read_update_state_in(&root).unwrap().stage, "launching");

        // Retry after lock releases must succeed cleanly.
        assert!(try_confirm_update_startup(&root, "0.4.0").unwrap());
        assert_eq!(read_update_state_in(&root).unwrap().stage, "confirmed");
        assert!(!backup.exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(windows)]
    #[test]
    fn apply_updater_confirm_followed_by_quick_exit_does_not_rollback() {
        use std::time::{Duration, Instant};

        let sys_root = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()));
        let whoami = sys_root.join("System32").join("whoami.exe");
        let ps_exe = resolve_windows_powershell();
        assert!(whoami.is_file() && ps_exe.is_file());

        let install_dir = std::env::temp_dir().join(format!("okm_upd_e2e_quickexit_{}", Uuid::new_v4().simple()));
        let stage_dir = install_dir.join(".okm_update_stage_0.4.0_qe");
        let extracted_dir = stage_dir.join("extracted");
        let payload_dir = extracted_dir.join("pkg");
        fs::create_dir_all(install_dir.join("data")).unwrap();
        fs::create_dir_all(&payload_dir).unwrap();

        fs::copy(&whoami, install_dir.join(APP_EXE_NAME)).unwrap();
        fs::write(install_dir.join("README.md"), b"old").unwrap();

        fs::copy(&ps_exe, payload_dir.join(APP_EXE_NAME)).unwrap();
        fs::write(payload_dir.join("README.md"), b"new-quick").unwrap();
        fs::write(payload_dir.join("added_new.txt"), b"keep-me").unwrap();

        let staged = StagedUpdateInfo {
            version: "0.4.0".into(),
            stage_dir: stage_dir.to_string_lossy().into_owned(),
            payload_dir: payload_dir.to_string_lossy().into_owned(),
            sha256: "0".repeat(64),
            file_count: 3,
        };

        // New process exits quickly (~400ms) right after startup confirmation is persisted.
        prepare_and_spawn_updater_with_options(
            &staged,
            &install_dir,
            999_999_999,
            2,
            50,
            6000,
            true,
            Some("-NoLogo -NoProfile -NonInteractive -Command \"Start-Sleep -Milliseconds 400\""),
        )
        .unwrap();

        let log_path = install_dir.join("logs").join("okm-update.log");
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut confirmed_once = false;
        while Instant::now() < deadline {
            if let Some(st) = read_update_state_in(&install_dir) {
                if st.stage == "launching" {
                    assert!(try_confirm_update_startup(&install_dir, "0.4.0").unwrap());
                    confirmed_once = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(confirmed_once, "updater never reached launching state");

        let mut succeeded = false;
        while Instant::now() < deadline {
            if let Ok(text) = fs::read_to_string(&log_path) {
                if text.contains("confirmed and applied successfully") {
                    succeeded = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        let log_contents = fs::read_to_string(&log_path).unwrap_or_default();
        assert!(succeeded, "expected clean confirmation despite quick exit:\n{log_contents}");
        assert!(!log_contents.contains("Update FAILED"), "must not roll back after confirm:\n{log_contents}");
        assert_eq!(fs::read_to_string(install_dir.join("README.md")).unwrap(), "new-quick");
        assert_eq!(fs::read_to_string(install_dir.join("added_new.txt")).unwrap(), "keep-me");
        assert!(!install_dir.join("data").join("update_last_error.json").exists());
        assert_eq!(read_update_state_in(&install_dir).unwrap().stage, "confirmed");

        // Next app launch cleans up remaining stage_dir cleanly.
        cleanup_stale_update_artifacts(&install_dir);
        assert!(!stage_dir.exists());

        let _ = fs::remove_dir_all(&install_dir);
    }

    #[test]
    fn followup_launch_id_alone_does_not_confirm_the_wrong_version() {
        // Isolate OKM_UPDATE_* from parallel tests.
        if let Some(child_id) = std::env::var_os("OKM_TEST_VERSION_CHILD") {
            let id = Uuid::parse_str(&child_id.to_string_lossy()).unwrap();
            let root = std::env::temp_dir().join(format!("okm_version_{}", id.simple()));
            let ack = root.join("data/update_confirmed_fixture-id.txt");
            assert_eq!(std::env::var_os("OKM_UPDATE_CONFIRM_FILE").unwrap(), ack.as_os_str());
            assert_eq!(std::env::var("OKM_UPDATE_ID").unwrap(), "fixture-id");
            let res = try_confirm_update_startup(&root, "0.3.2");
            assert!(res.is_err(), "wrong version must return Err, got {res:?}");
            fs::write(root.join("fixture-complete"), b"done").unwrap();
            return;
        }
        let id = Uuid::new_v4();
        let root = std::env::temp_dir().join(format!("okm_version_{}", id.simple()));
        let backup = root.join(".okm_update_backup_12345678");
        let ack = root.join("data/update_confirmed_fixture-id.txt");
        fs::create_dir_all(&backup).unwrap();
        fs::write(backup.join("prev.txt"), b"old").unwrap();
        write_update_state_in(
            &root,
            &UpdateTaskState {
                update_id: "fixture-id".into(),
                version: "0.4.0".into(),
                stage: "launching".into(),
                backup_dir: backup.display().to_string(),
                stage_dir: String::new(),
                confirm_file: ack.display().to_string(),
                updated_at: "1".into(),
            },
        )
        .unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "updater::tests::followup_launch_id_alone_does_not_confirm_the_wrong_version",
            ])
            .env("OKM_TEST_VERSION_CHILD", id.to_string())
            .env("OKM_UPDATE_ID", "fixture-id")
            .env("OKM_UPDATE_CONFIRM_FILE", &ack)
            .output()
            .unwrap();
        let stage = read_update_state_in(&root).unwrap().stage;
        let retained = backup.join("prev.txt").is_file();
        let acked = ack.is_file();
        let completed = root.join("fixture-complete").is_file();
        let _ = fs::remove_dir_all(&root);
        assert!(child.status.success() && completed, "{child:?}");
        assert!(
            retained && !acked && stage != "confirmed",
            "wrong version: stage={stage}, backup={retained}, ack={acked}"
        );
    }

    #[test]
    fn confirm_startup_strictly_guards_corrupt_stage_stale_id_and_fallback_version() {
        assert!(
            APPLY_UPDATE_PS1.contains("OKM_UPDATE_VERSION"),
            "apply_update.ps1 must inject OKM_UPDATE_VERSION"
        );

        // Child dispatcher for env-isolated verification of every confirmation branch.
        if let Some(case) = std::env::var_os("OKM_TEST_STRICT_CONFIRM_CASE") {
            let case = case.to_string_lossy().to_string();
            let root = PathBuf::from(std::env::var_os("OKM_TEST_STRICT_CONFIRM_ROOT").unwrap());
            let running_ver = std::env::var("OKM_TEST_STRICT_CONFIRM_RUNNING_VER").unwrap();
            let res = try_confirm_update_startup(&root, &running_ver);
            match case.as_str() {
                "corrupt" | "replacing" | "stale_id" | "fallback_missing_ver"
                | "fallback_wrong_ver" => {
                    assert!(res.is_err(), "case={case} must reject with Err, got {res:?}");
                }
                "fallback_match_ver" | "valid_match_all" => {
                    assert!(res.unwrap(), "case={case} must confirm");
                }
                other => panic!("unexpected case: {other}"),
            }
            fs::write(root.join("child-ok"), b"1").unwrap();
            return;
        }

        let run_child = |case: &str,
                         root: &Path,
                         running_ver: &str,
                         env_id: Option<&str>,
                         env_confirm: Option<&Path>,
                         env_ver: Option<&str>| {
            let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
            cmd.args([
                "--exact",
                "updater::tests::confirm_startup_strictly_guards_corrupt_stage_stale_id_and_fallback_version",
            ])
            .env("OKM_TEST_STRICT_CONFIRM_CASE", case)
            .env("OKM_TEST_STRICT_CONFIRM_ROOT", root)
            .env("OKM_TEST_STRICT_CONFIRM_RUNNING_VER", running_ver)
            .env_remove("OKM_UPDATE_ID")
            .env_remove("OKM_UPDATE_CONFIRM_FILE")
            .env_remove("OKM_UPDATE_VERSION");
            if let Some(v) = env_id {
                cmd.env("OKM_UPDATE_ID", v);
            }
            if let Some(p) = env_confirm {
                cmd.env("OKM_UPDATE_CONFIRM_FILE", p);
            }
            if let Some(v) = env_ver {
                cmd.env("OKM_UPDATE_VERSION", v);
            }
            let out = cmd.output().unwrap();
            assert!(
                out.status.success() && root.join("child-ok").is_file(),
                "case={case} failed: stdout={}, stderr={}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        };

        // 1) Corrupt update_state.json must be rejected even with matching env vars
        {
            let root = std::env::temp_dir().join(format!("okm_strict_corrupt_{}", Uuid::new_v4().simple()));
            let backup = root.join(".okm_update_backup_11111111");
            let ack = root.join("data/ack.txt");
            fs::create_dir_all(&backup).unwrap();
            fs::create_dir_all(root.join("data")).unwrap();
            fs::write(backup.join("old.txt"), b"old").unwrap();
            fs::write(update_state_path_in(&root), b"{corrupt").unwrap();
            run_child("corrupt", &root, "0.4.0", Some("id1"), Some(&ack), Some("0.4.0"));
            assert!(!ack.exists());
            assert!(backup.join("old.txt").is_file());
            let _ = fs::remove_dir_all(&root);
        }

        // 2) `replacing` stage must not fall through to fallback confirmation
        {
            let root = std::env::temp_dir().join(format!("okm_strict_rep_{}", Uuid::new_v4().simple()));
            let backup = root.join(".okm_update_backup_22222222");
            let ack = root.join("data/ack.txt");
            fs::create_dir_all(&backup).unwrap();
            fs::write(backup.join("old.txt"), b"old").unwrap();
            write_update_state_in(
                &root,
                &UpdateTaskState {
                    update_id: "id1".into(),
                    version: "0.4.0".into(),
                    stage: "replacing".into(),
                    backup_dir: backup.display().to_string(),
                    stage_dir: String::new(),
                    confirm_file: ack.display().to_string(),
                    updated_at: "1".into(),
                },
            )
            .unwrap();
            run_child("replacing", &root, "0.4.0", Some("id1"), Some(&ack), Some("0.4.0"));
            assert!(!ack.exists());
            assert!(backup.join("old.txt").is_file());
            assert_eq!(read_update_state_in(&root).unwrap().stage, "replacing");
            let _ = fs::remove_dir_all(&root);
        }

        // 3) Stale OKM_UPDATE_ID must not fall through to fallback confirmation
        {
            let root = std::env::temp_dir().join(format!("okm_strict_stale_{}", Uuid::new_v4().simple()));
            let backup = root.join(".okm_update_backup_33333333");
            let ack = root.join("data/ack.txt");
            fs::create_dir_all(&backup).unwrap();
            fs::write(backup.join("old.txt"), b"old").unwrap();
            write_update_state_in(
                &root,
                &UpdateTaskState {
                    update_id: "current-id".into(),
                    version: "0.4.0".into(),
                    stage: "launching".into(),
                    backup_dir: backup.display().to_string(),
                    stage_dir: String::new(),
                    confirm_file: ack.display().to_string(),
                    updated_at: "1".into(),
                },
            )
            .unwrap();
            run_child("stale_id", &root, "0.4.0", Some("stale-id"), Some(&ack), Some("0.4.0"));
            assert!(!ack.exists());
            assert!(backup.join("old.txt").is_file());
            assert_eq!(read_update_state_in(&root).unwrap().stage, "launching");
            let _ = fs::remove_dir_all(&root);
        }

        // 4) Fallback without update_state.json: rejects missing/wrong OKM_UPDATE_VERSION, confirms exact match
        {
            let root = std::env::temp_dir().join(format!("okm_strict_fb_{}", Uuid::new_v4().simple()));
            let ack = root.join("data/ack.txt");
            fs::create_dir_all(root.join("data")).unwrap();
            run_child("fallback_missing_ver", &root, "0.4.0", Some("id-fb"), Some(&ack), None);
            assert!(!ack.exists());
            let _ = fs::remove_file(root.join("child-ok"));

            run_child("fallback_wrong_ver", &root, "0.3.2", Some("id-fb"), Some(&ack), Some("0.4.0"));
            assert!(!ack.exists());
            let _ = fs::remove_file(root.join("child-ok"));

            run_child("fallback_match_ver", &root, "0.4.0", Some("id-fb"), Some(&ack), Some("0.4.0"));
            assert_eq!(fs::read_to_string(&ack).unwrap(), "id-fb");
            let _ = fs::remove_dir_all(&root);
        }

        // 5) Valid launching state + matching version + matching env ID confirms cleanly and removes backup
        {
            let root = std::env::temp_dir().join(format!("okm_strict_ok_{}", Uuid::new_v4().simple()));
            let backup = root.join(".okm_update_backup_44444444");
            let ack = root.join("data/ack.txt");
            fs::create_dir_all(&backup).unwrap();
            fs::write(backup.join("old.txt"), b"old").unwrap();
            write_update_state_in(
                &root,
                &UpdateTaskState {
                    update_id: "id-ok".into(),
                    version: "0.4.0".into(),
                    stage: "launching".into(),
                    backup_dir: backup.display().to_string(),
                    stage_dir: String::new(),
                    confirm_file: ack.display().to_string(),
                    updated_at: "1".into(),
                },
            )
            .unwrap();
            run_child("valid_match_all", &root, "0.4.0", Some("id-ok"), Some(&ack), Some("0.4.0"));
            assert_eq!(fs::read_to_string(&ack).unwrap(), "id-ok");
            assert!(!backup.exists());
            assert_eq!(read_update_state_in(&root).unwrap().stage, "confirmed");
            let _ = fs::remove_dir_all(&root);
        }

        // 6) Blank update_id in launching state must be rejected with Err and keep backup intact
        {
            let root = std::env::temp_dir().join(format!("okm_strict_empty_id_{}", Uuid::new_v4().simple()));
            let backup = root.join(".okm_update_backup_55555555");
            let ack = root.join("data/ack.txt");
            fs::create_dir_all(&backup).unwrap();
            fs::write(backup.join("old.txt"), b"old").unwrap();
            write_update_state_in(
                &root,
                &UpdateTaskState {
                    update_id: "   ".into(),
                    version: "0.4.0".into(),
                    stage: "launching".into(),
                    backup_dir: backup.display().to_string(),
                    stage_dir: String::new(),
                    confirm_file: ack.display().to_string(),
                    updated_at: "1".into(),
                },
            )
            .unwrap();
            run_child("corrupt", &root, "0.4.0", None, None, None);
            assert!(!ack.exists());
            assert!(backup.join("old.txt").is_file());
            assert_eq!(read_update_state_in(&root).unwrap().stage, "launching");
            let _ = fs::remove_dir_all(&root);
        }
    }

    #[cfg(windows)]
    #[test]
    fn apply_updater_rolls_back_when_new_binary_reports_wrong_version() {
        use std::time::{Duration, Instant};

        // Child path: invoked by apply_update.ps1 as `install_dir/gemikami-atelier.exe`
        let exe_path = std::env::current_exe().unwrap();
        let is_spawned_child = exe_path
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case(APP_EXE_NAME))
            && std::env::var_os("OKM_UPDATE_VERSION").is_some();
        if is_spawned_child {
            let root = exe_path.parent().unwrap();
            let env_ver = std::env::var("OKM_UPDATE_VERSION").unwrap_or_default();
            let env_id = std::env::var("OKM_UPDATE_ID").unwrap_or_default();
            let env_cf = std::env::var("OKM_UPDATE_CONFIRM_FILE").unwrap_or_default();
            let res = try_confirm_update_startup(root, "0.3.2");
            let marker = format!(
                "ver={env_ver};id_nonempty={};cf_nonempty={};rejected={}",
                !env_id.is_empty(),
                !env_cf.is_empty(),
                res.is_err()
            );
            let _ = fs::create_dir_all(root.join("data"));
            let _ = fs::write(root.join("data").join("wrong_ver_checked.txt"), marker);
            assert_eq!(env_ver, "0.4.0");
            assert!(!env_id.is_empty());
            assert!(!env_cf.is_empty());
            assert!(res.is_err(), "wrong version must not confirm: {res:?}");
            return;
        }

        let sys_root =
            PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()));
        let whoami = sys_root.join("System32").join("whoami.exe");
        assert!(whoami.is_file());

        let install_dir = std::env::temp_dir().join(format!(
            "okm_upd_e2e_wrongver_{}",
            Uuid::new_v4().simple()
        ));
        let stage_dir = install_dir.join(".okm_update_stage_0.4.0_wv");
        let extracted_dir = stage_dir.join("extracted");
        let payload_dir = extracted_dir.join("pkg");
        fs::create_dir_all(install_dir.join("data")).unwrap();
        fs::create_dir_all(&payload_dir).unwrap();

        fs::copy(&whoami, install_dir.join(APP_EXE_NAME)).unwrap();
        fs::write(install_dir.join("README.md"), b"old-v032").unwrap();

        fs::copy(&exe_path, payload_dir.join(APP_EXE_NAME)).unwrap();
        fs::write(payload_dir.join("README.md"), b"new-v040").unwrap();
        fs::write(payload_dir.join("added_new.txt"), b"should-rollback").unwrap();

        let staged = StagedUpdateInfo {
            version: "0.4.0".into(),
            stage_dir: stage_dir.to_string_lossy().into_owned(),
            payload_dir: payload_dir.to_string_lossy().into_owned(),
            sha256: "0".repeat(64),
            file_count: 3,
        };

        prepare_and_spawn_updater_with_options(
            &staged,
            &install_dir,
            999_999_999,
            2,
            50,
            8000,
            true,
            Some("--exact updater::tests::apply_updater_rolls_back_when_new_binary_reports_wrong_version"),
        )
        .unwrap();

        let err_file = install_dir.join("data").join("update_last_error.json");
        let marker_file = install_dir.join("data").join("wrong_ver_checked.txt");
        let log_path = install_dir.join("logs").join("okm-update.log");
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut rolled_back = false;
        while Instant::now() < deadline {
            if let Some(st) = read_update_state_in(&install_dir) {
                if st.stage == "rollback_complete" && err_file.is_file() {
                    rolled_back = true;
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        let log_contents = fs::read_to_string(&log_path).unwrap_or_default();
        let marker_contents = fs::read_to_string(&marker_file).unwrap_or_default();
        assert!(
            rolled_back,
            "expected rollback_complete when child rejects wrong version.\nmarker={marker_contents}\nlog:\n{log_contents}"
        );
        assert_eq!(
            marker_contents,
            "ver=0.4.0;id_nonempty=true;cf_nonempty=true;rejected=true",
            "child must observe OKM_UPDATE_VERSION=0.4.0 from apply_update.ps1 and reject confirmation"
        );
        assert_eq!(
            fs::read_to_string(install_dir.join("README.md")).unwrap(),
            "old-v032",
            "rollback must restore old README.md"
        );
        assert!(
            !install_dir.join("added_new.txt").exists(),
            "rollback must remove newly added files"
        );

        let _ = fs::remove_dir_all(&install_dir);
    }

    #[test]
    fn audit24_numeric_prerelease_components_are_not_lexicographic() {
        assert_eq!(
            compare_versions("v0.3.5-rc.10", "0.3.5-rc.2"),
            Ordering::Greater,
        );
        assert_eq!(
            compare_versions("0.3.5-rc.02", "0.3.5-rc.2"),
            Ordering::Equal,
        );
        assert_eq!(
            compare_versions("1.0.0-alpha.1", "1.0.0-alpha.beta"),
            Ordering::Less,
        );
        assert_eq!(
            compare_versions("1.0.0-alpha", "1.0.0-alpha.1"),
            Ordering::Less,
        );
        assert_eq!(compare_versions("1.0.0-beta", "1.0.0"), Ordering::Less);
        assert_eq!(
            compare_versions("1.0.0+build.1", "1.0.0+build.2"),
            Ordering::Equal,
        );
        assert_eq!(
            compare_versions("1.0.0-rc.1+sha.aaa", "1.0.0-rc.1+sha.bbb"),
            Ordering::Equal,
        );
        assert_eq!(
            compare_versions(
                "1.0.0-rc.99999999999999999999999999",
                "1.0.0-rc.100000000000000000000000000"
            ),
            Ordering::Less,
        );
        assert!(versions_match("1.0.0+meta1", "v1.0.0+meta2"));
    }
}
