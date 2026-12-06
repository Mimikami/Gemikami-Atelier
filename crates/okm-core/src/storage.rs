use crate::CoreError;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupReport {
    pub backup_dir: String,
    pub file_count: usize,
    pub total_bytes: u64,
}

pub fn default_data_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            return parent.join("data");
        }
    }
    PathBuf::from("data")
}

pub fn sanitize_game_id(id: &str) -> String {
    let cleaned: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if cleaned.is_empty() {
        "default".to_string()
    } else {
        cleaned
    }
}

pub fn backups_dir_for_game(game_id: &str) -> PathBuf {
    default_data_dir()
        .join("backups")
        .join(sanitize_game_id(game_id))
}

pub fn lock_preset_path_for_game(game_id: &str) -> PathBuf {
    default_data_dir()
        .join("locks")
        .join(format!("{}.json", sanitize_game_id(game_id)))
}

fn format_timestamp_compact() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0) as i64;
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let hh = rem / 3600;
    let mm = (rem % 3600) / 60;
    let ss = rem % 60;

    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}{m:02}{d:02}_{hh:02}{mm:02}{ss:02}")
}

fn copy_dir_files(src: &Path, dst: &Path, count: &mut usize, bytes: &mut u64) -> Result<(), CoreError> {
    if !src.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_file() {
            let target = dst.join(entry.file_name());
            let sz = fs::copy(&p, &target)?;
            *count += 1;
            *bytes += sz;
        }
    }
    Ok(())
}

pub fn backup_game_saves_in(
    base_data_dir: &Path,
    game_id: &str,
    game_dir: &Path,
) -> Result<BackupReport, CoreError> {
    if !game_dir.is_dir() {
        return Err(CoreError::InvalidConfig(format!(
            "game directory does not exist: {}",
            game_dir.display()
        )));
    }
    let stamp = format_timestamp_compact();
    let dest_root = base_data_dir
        .join("backups")
        .join(sanitize_game_id(game_id))
        .join(&stamp);
    fs::create_dir_all(&dest_root)?;

    let mut file_count = 0usize;
    let mut total_bytes = 0u64;

    let mut seen_dirs = std::collections::HashSet::new();
    for sub in ["www/save", "save", "Save"] {
        let src_sub = game_dir.join(sub);
        if src_sub.is_dir() {
            if let Ok(canon) = fs::canonicalize(&src_sub) {
                if !seen_dirs.insert(canon) {
                    continue;
                }
            }
            copy_dir_files(&src_sub, &dest_root.join(sub), &mut file_count, &mut total_bytes)?;
        }
    }

    // RGSS root save files (Save01.rxdata / Save01.rvdata / Save01.rvdata2)
    if let Ok(entries) = fs::read_dir(game_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            if let Some(name) = p.file_name().and_then(|s| s.to_str()) {
                let low = name.to_ascii_lowercase();
                if low.ends_with(".rvdata2") || low.ends_with(".rvdata") || low.ends_with(".rxdata")
                {
                    let sz = fs::copy(&p, dest_root.join(name))?;
                    file_count += 1;
                    total_bytes += sz;
                }
            }
        }
    }

    Ok(BackupReport {
        backup_dir: dest_root.to_string_lossy().into_owned(),
        file_count,
        total_bytes,
    })
}

pub fn backup_game_saves(game_id: &str, game_dir: &Path) -> Result<BackupReport, CoreError> {
    backup_game_saves_in(&default_data_dir(), game_id, game_dir)
}

pub fn save_lock_preset_in(
    base_data_dir: &Path,
    game_id: &str,
    rules: &[Value],
) -> Result<PathBuf, CoreError> {
    let path = base_data_dir
        .join("locks")
        .join(format!("{}.json", sanitize_game_id(game_id)));
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(rules)?)?;
    fs::rename(&tmp, &path)?;
    Ok(path)
}

pub fn load_lock_preset_in(base_data_dir: &Path, game_id: &str) -> Result<Vec<Value>, CoreError> {
    let path = base_data_dir
        .join("locks")
        .join(format!("{}.json", sanitize_game_id(game_id)));
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(&path)?;
    Ok(serde_json::from_str(&raw)?)
}

pub fn save_lock_preset(game_id: &str, rules: &[Value]) -> Result<PathBuf, CoreError> {
    save_lock_preset_in(&default_data_dir(), game_id, rules)
}

pub fn load_lock_preset(game_id: &str) -> Result<Vec<Value>, CoreError> {
    load_lock_preset_in(&default_data_dir(), game_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use uuid::Uuid;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(prefix: &str) -> Self {
            let p = std::env::temp_dir().join(format!("okm_{prefix}_{}", Uuid::new_v4().simple()));
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn portable_backup_and_lock_preset_roundtrip() {
        let dir = TempDir::new("storage_rt");
        let data_dir = dir.0.join("data");
        let game_dir = dir.0.join("game");
        fs::create_dir_all(game_dir.join("save")).unwrap();
        fs::write(game_dir.join("save/file1.rmmzsave"), b"SAVE_DATA_1").unwrap();
        fs::write(game_dir.join("Save01.rvdata2"), b"RGSS_SAVE").unwrap();

        let report = backup_game_saves_in(&data_dir, "game123", &game_dir).unwrap();
        assert_eq!(report.file_count, 2);
        assert!(Path::new(&report.backup_dir).join("save/file1.rmmzsave").is_file());
        assert!(Path::new(&report.backup_dir).join("Save01.rvdata2").is_file());

        let rules = vec![json!({
            "id": "lock-var-7",
            "targetKind": "variable",
            "targetPath": { "id": 7 },
            "mode": "exact",
            "value": 999,
            "enabled": true
        })];
        save_lock_preset_in(&data_dir, "game123", &rules).unwrap();
        let loaded = load_lock_preset_in(&data_dir, "game123").unwrap();
        assert_eq!(loaded, rules);
    }
}
