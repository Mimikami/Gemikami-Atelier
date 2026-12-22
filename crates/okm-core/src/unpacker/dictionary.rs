use crate::storage::default_data_dir;
use crate::CoreError;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

pub const MAX_HISTORY_ENTRIES: usize = 100;

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn atomic_write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), CoreError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension(format!("tmp.{}", Uuid::new_v4().simple()));
    let bytes = serde_json::to_vec_pretty(value)?;
    fs::write(&tmp, bytes)?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(path);
        if let Err(_e2) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
    }
    Ok(())
}

pub fn default_unpack_passwords_path() -> PathBuf {
    default_data_dir().join("unpack_passwords.json")
}

pub fn default_unpack_settings_path() -> PathBuf {
    default_data_dir().join("unpack_settings.json")
}

pub fn default_unpack_history_path() -> PathBuf {
    default_data_dir().join("unpack_history.json")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConflictPolicy {
    Overwrite,
    Skip,
    Rename,
}

impl Default for ConflictPolicy {
    fn default() -> Self {
        Self::Overwrite
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FolderNamingMode {
    Same,
    Unpacked,
    Zh,
}

impl Default for FolderNamingMode {
    fn default() -> Self {
        Self::Same
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnpackSettings {
    #[serde(default = "default_true")]
    pub auto_save_password: bool,
    #[serde(default = "default_true")]
    pub auto_subfolder: bool,
    #[serde(default)]
    pub folder_naming_mode: FolderNamingMode,
    #[serde(default)]
    pub conflict_policy: ConflictPolicy,
    #[serde(default = "default_true")]
    pub recursive_extract: bool,
    #[serde(default = "default_max_depth")]
    pub max_depth: usize,
    #[serde(default)]
    pub use_custom_output_dir: bool,
    #[serde(default)]
    pub custom_output_dir: String,
    #[serde(default)]
    pub allow_package_unpack: bool,
    #[serde(default)]
    pub custom_7z_path: String,
    #[serde(default)]
    pub custom_unrar_path: String,
    #[serde(default)]
    pub custom_winrar_path: String,
    #[serde(default)]
    pub custom_mkvextract_path: String,
}

fn default_true() -> bool {
    true
}

fn default_max_depth() -> usize {
    5
}

impl Default for UnpackSettings {
    fn default() -> Self {
        Self {
            auto_save_password: true,
            auto_subfolder: true,
            folder_naming_mode: FolderNamingMode::Same,
            conflict_policy: ConflictPolicy::Overwrite,
            recursive_extract: true,
            max_depth: 5,
            use_custom_output_dir: false,
            custom_output_dir: String::new(),
            allow_package_unpack: false,
            custom_7z_path: String::new(),
            custom_unrar_path: String::new(),
            custom_winrar_path: String::new(),
            custom_mkvextract_path: String::new(),
        }
    }
}

impl UnpackSettings {
    pub fn load_or_default(path: &Path) -> Result<Self, CoreError> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)?;
        let mut s: Self = serde_json::from_str(&raw)?;
        s.max_depth = s.max_depth.clamp(1, 10);
        Ok(s)
    }

    pub fn save_atomic(&self, path: &Path) -> Result<(), CoreError> {
        atomic_write_json(path, self)
    }
}

/// Password entry compatible with Auro `passwords.json` schema.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnpackPasswordEntry {
    pub id: String,
    pub password: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub order: u32,
    #[serde(default)]
    pub hit_count: u64,
    #[serde(default)]
    pub last_used_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordImportReport {
    pub added: usize,
    pub skipped: usize,
    pub total: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UnpackPasswordStore {
    pub entries: Vec<UnpackPasswordEntry>,
}

impl UnpackPasswordStore {
    pub fn load_or_default(path: &Path) -> Result<Self, CoreError> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)?;
        let entries: Vec<UnpackPasswordEntry> = serde_json::from_str(&raw)?;
        Ok(Self { entries })
    }

    pub fn save_atomic(&self, path: &Path) -> Result<(), CoreError> {
        atomic_write_json(path, &self.entries)
    }

    /// Ordered probe list: pinned first, then hit_count DESC, then order ASC, deduplicated.
    pub fn ordered_passwords(&self) -> Vec<String> {
        let mut refs: Vec<&UnpackPasswordEntry> = self.entries.iter().collect();
        refs.sort_by(|a, b| {
            (!a.pinned)
                .cmp(&(!b.pinned))
                .then_with(|| b.hit_count.cmp(&a.hit_count))
                .then_with(|| a.order.cmp(&b.order))
        });
        let mut seen = HashSet::new();
        let mut out = Vec::with_capacity(refs.len());
        for e in refs {
            if !e.password.is_empty() && seen.insert(e.password.as_str()) {
                out.push(e.password.clone());
            }
        }
        out
    }

    /// Sorted entries for UI display.
    pub fn sorted_entries(&self) -> Vec<UnpackPasswordEntry> {
        let mut out = self.entries.clone();
        out.sort_by(|a, b| {
            (!a.pinned)
                .cmp(&(!b.pinned))
                .then_with(|| b.hit_count.cmp(&a.hit_count))
                .then_with(|| a.order.cmp(&b.order))
        });
        out
    }

    fn next_id(&self) -> String {
        let existing: HashSet<&str> = self.entries.iter().map(|e| e.id.as_str()).collect();
        let mut n = 1usize;
        loop {
            let id = format!("pw_{n:06x}");
            if !existing.contains(id.as_str()) {
                return id;
            }
            n += 1;
        }
    }

    pub fn upsert(
        &mut self,
        id: Option<&str>,
        password: &str,
        label: &str,
        category: &str,
        pinned: bool,
    ) -> Result<UnpackPasswordEntry, CoreError> {
        let pw = password;
        if pw.is_empty() {
            return Err(CoreError::InvalidConfig("password cannot be empty".into()));
        }
        if let Some(target_id) = id.filter(|s| !s.is_empty()) {
            if let Some(existing) = self.entries.iter_mut().find(|e| e.id == target_id) {
                existing.password = pw.to_string();
                existing.label = label.to_string();
                existing.category = category.to_string();
                existing.pinned = pinned;
                return Ok(existing.clone());
            }
        }
        if let Some(existing) = self.entries.iter_mut().find(|e| e.password == pw) {
            if !label.is_empty() {
                existing.label = label.to_string();
            }
            if !category.is_empty() {
                existing.category = category.to_string();
            }
            existing.pinned = pinned;
            return Ok(existing.clone());
        }
        let next_order = self
            .entries
            .iter()
            .map(|e| e.order)
            .max()
            .map(|m| m + 1)
            .unwrap_or(0);
        let entry = UnpackPasswordEntry {
            id: self.next_id(),
            password: pw.to_string(),
            label: label.to_string(),
            category: category.to_string(),
            pinned,
            order: next_order,
            hit_count: 0,
            last_used_at: 0,
        };
        self.entries.push(entry.clone());
        Ok(entry)
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        self.entries.len() != before
    }

    pub fn toggle_pin(&mut self, id: &str) -> Option<UnpackPasswordEntry> {
        let e = self.entries.iter_mut().find(|e| e.id == id)?;
        e.pinned = !e.pinned;
        Some(e.clone())
    }

    /// Bumps hit_count and last_used_at for an existing password, or optionally inserts it.
    pub fn record_hit(&mut self, password: &str, auto_save_new: bool) -> bool {
        if password.is_empty() {
            return false;
        }
        let now = now_unix_secs();
        if let Some(existing) = self.entries.iter_mut().find(|e| e.password == password) {
            existing.hit_count = existing.hit_count.saturating_add(1);
            existing.last_used_at = now;
            return true;
        }
        if auto_save_new {
            let next_order = self
                .entries
                .iter()
                .map(|e| e.order)
                .max()
                .map(|m| m + 1)
                .unwrap_or(0);
            let id = self.next_id();
            self.entries.push(UnpackPasswordEntry {
                id,
                password: password.to_string(),
                label: String::new(),
                category: String::new(),
                pinned: false,
                order: next_order,
                hit_count: 1,
                last_used_at: now,
            });
            return true;
        }
        false
    }

    /// Imports passwords from JSON array (Auro schema) or line-by-line TXT.
    pub fn import_text(&mut self, content: &str, is_json: bool) -> Result<PasswordImportReport, CoreError> {
        let mut seen: HashSet<String> = self.entries.iter().map(|e| e.password.clone()).collect();
        let mut added = 0usize;
        let mut skipped = 0usize;

        if is_json {
            let trimmed = content.trim();
            if trimmed.starts_with('[') {
                let parsed: Vec<serde_json::Value> = serde_json::from_str(trimmed)?;
                for item in parsed {
                    let (pw, label, category, pinned, hit_count, last_used_at) = match item {
                        serde_json::Value::String(s) => (s, String::new(), String::new(), false, 0, 0),
                        serde_json::Value::Object(map) => {
                            let pw = map
                                .get("password")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            let label = map
                                .get("label")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            let category = map
                                .get("category")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            let pinned = map.get("pinned").and_then(|v| v.as_bool()).unwrap_or(false);
                            let hit_count = map.get("hit_count").and_then(|v| v.as_u64()).unwrap_or(0);
                            let last_used_at =
                                map.get("last_used_at").and_then(|v| v.as_u64()).unwrap_or(0);
                            (pw, label, category, pinned, hit_count, last_used_at)
                        }
                        _ => continue,
                    };
                    if pw.is_empty() || !seen.insert(pw.clone()) {
                        skipped += 1;
                        continue;
                    }
                    let next_order = self
                        .entries
                        .iter()
                        .map(|e| e.order)
                        .max()
                        .map(|m| m + 1)
                        .unwrap_or(0);
                    let id = self.next_id();
                    self.entries.push(UnpackPasswordEntry {
                        id,
                        password: pw,
                        label,
                        category,
                        pinned,
                        order: next_order,
                        hit_count,
                        last_used_at,
                    });
                    added += 1;
                }
            } else {
                return Err(CoreError::InvalidConfig("JSON password dictionary must be an array".into()));
            }
        } else {
            for raw_line in content.lines() {
                let pw = raw_line.trim_end_matches('\r');
                if pw.is_empty() || pw.starts_with('#') {
                    continue;
                }
                if !seen.insert(pw.to_string()) {
                    skipped += 1;
                    continue;
                }
                let next_order = self
                    .entries
                    .iter()
                    .map(|e| e.order)
                    .max()
                    .map(|m| m + 1)
                    .unwrap_or(0);
                let id = self.next_id();
                self.entries.push(UnpackPasswordEntry {
                    id,
                    password: pw.to_string(),
                    label: String::new(),
                    category: String::new(),
                    pinned: false,
                    order: next_order,
                    hit_count: 0,
                    last_used_at: 0,
                });
                added += 1;
            }
        }

        Ok(PasswordImportReport {
            added,
            skipped,
            total: self.entries.len(),
        })
    }

    pub fn export_json(&self) -> Result<String, CoreError> {
        Ok(serde_json::to_string_pretty(&self.sorted_entries())?)
    }

    pub fn export_txt(&self) -> String {
        self.ordered_passwords().join("\n")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnpackHistoryEntry {
    pub id: String,
    pub timestamp: u64,
    pub file_name: String,
    pub src_path: String,
    pub output_dir: String,
    pub ok: bool,
    pub layers: usize,
    pub files: usize,
    pub blocked_entries: usize,
    pub elapsed_sec: f64,
    pub password_used: String,
    #[serde(default)]
    pub used_password: bool,
    pub message: String,
    #[serde(default)]
    pub engine_used: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UnpackHistoryStore {
    pub entries: Vec<UnpackHistoryEntry>,
}

impl UnpackHistoryStore {
    pub fn load_or_default(path: &Path) -> Result<Self, CoreError> {
        if !path.is_file() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)?;
        let mut entries: Vec<UnpackHistoryEntry> = serde_json::from_str(&raw)?;
        for e in &mut entries {
            if !e.password_used.is_empty() {
                e.used_password = true;
            }
        }
        Ok(Self { entries })
    }

    pub fn save_atomic(&self, path: &Path) -> Result<(), CoreError> {
        atomic_write_json(path, &self.entries)
    }

    pub fn push(&mut self, mut entry: UnpackHistoryEntry) {
        if entry.id.is_empty() {
            entry.id = Uuid::new_v4().simple().to_string();
        }
        if entry.timestamp == 0 {
            entry.timestamp = now_unix_secs();
        }
        if !entry.password_used.is_empty() {
            entry.used_password = true;
        }
        self.entries.insert(0, entry);
        if self.entries.len() > MAX_HISTORY_ENTRIES {
            self.entries.truncate(MAX_HISTORY_ENTRIES);
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}
