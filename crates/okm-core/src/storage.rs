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

fn create_unique_snapshot_dir(backups_game_dir: &Path, stamp: &str) -> Result<PathBuf, CoreError> {
    fs::create_dir_all(backups_game_dir)?;
    let base = backups_game_dir.join(stamp);
    match fs::create_dir(&base) {
        Ok(()) => return Ok(base),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e.into()),
    }
    for n in 1..=999u32 {
        let candidate = backups_game_dir.join(format!("{stamp}_{n:02}"));
        match fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
    }
    Err(CoreError::Io(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "could not allocate unique backup snapshot directory",
    )))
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
    let backups_game_dir = base_data_dir
        .join("backups")
        .join(sanitize_game_id(game_id));
    let dest_root = create_unique_snapshot_dir(&backups_game_dir, &stamp)?;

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

    if file_count == 0 {
        let _ = fs::remove_dir_all(&dest_root);
        return Ok(BackupReport {
            backup_dir: String::new(),
            file_count: 0,
            total_bytes: 0,
        });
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

pub fn backup_corrupted_file(path: &Path) -> Result<PathBuf, CoreError> {
    if !path.exists() {
        return Err(CoreError::InvalidConfig(format!(
            "corrupted file does not exist: {}",
            path.display()
        )));
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("config.json");
    let stamp = format_timestamp_compact();
    let base = parent.join(format!("{file_name}.corrupt.{stamp}.bak"));
    let target = if !base.exists() {
        base
    } else {
        let mut chosen = None;
        for n in 1..=999u32 {
            let candidate = parent.join(format!("{file_name}.corrupt.{stamp}_{n:02}.bak"));
            if !candidate.exists() {
                chosen = Some(candidate);
                break;
            }
        }
        chosen.ok_or_else(|| {
            CoreError::Io(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "could not allocate unique corrupted backup filename",
            ))
        })?
    };
    fs::rename(path, &target)?;
    Ok(target)
}

/// Atomically writes `bytes` to `path` via a unique same-directory temp file and
/// `MoveFileExW(MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)` on Windows without
/// ever deleting the existing destination file first.
pub fn write_bytes_atomic_replace(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("file");
    let tmp = parent.join(format!(
        ".{file_name}.{}.{}.tmp",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));

    let write_res = (|| -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut f, bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }

    let replace_res = {
        #[cfg(windows)]
        {
            replace_file_windows(&tmp, path)
        }
        #[cfg(not(windows))]
        {
            fs::rename(&tmp, path)
        }
    };
    if let Err(e) = replace_res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

#[cfg(windows)]
pub(crate) fn move_file_no_replace_windows(src: &Path, dst: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(lp_existing: *const u16, lp_new: *const u16, dw_flags: u32) -> i32;
    }
    let src_w: Vec<u16> = src.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let dst_w: Vec<u16> = dst.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let ok = unsafe { MoveFileExW(src_w.as_ptr(), dst_w.as_ptr(), 0) };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(windows)]
pub(crate) fn replace_file_windows(src: &Path, dst: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(lp_existing: *const u16, lp_new: *const u16, dw_flags: u32) -> i32;
    }
    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const ERROR_LOCK_VIOLATION: i32 = 33;
    let src_w: Vec<u16> = src.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let dst_w: Vec<u16> = dst.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut last_err = std::io::Error::last_os_error();
    for delay_ms in [0u64, 15, 45, 90] {
        if delay_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(delay_ms));
        }
        let ok = unsafe {
            MoveFileExW(
                src_w.as_ptr(),
                dst_w.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if ok != 0 {
            return Ok(());
        }
        last_err = std::io::Error::last_os_error();
        let retryable = last_err.kind() == std::io::ErrorKind::PermissionDenied
            || matches!(
                last_err.raw_os_error(),
                Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
            );
        if !retryable {
            break;
        }
    }
    Err(last_err)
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

    #[test]
    fn same_second_backups_produce_distinct_snapshots() {
        let dir = TempDir::new("storage_unique");
        let data_dir = dir.0.join("data");
        let game_dir = dir.0.join("game");
        fs::create_dir_all(game_dir.join("save")).unwrap();
        fs::write(game_dir.join("save/file1.rmmzsave"), b"FIRST").unwrap();

        let rep1 = backup_game_saves_in(&data_dir, "g1", &game_dir).unwrap();
        fs::write(game_dir.join("save/file1.rmmzsave"), b"SECOND").unwrap();
        let rep2 = backup_game_saves_in(&data_dir, "g1", &game_dir).unwrap();

        assert_ne!(rep1.backup_dir, rep2.backup_dir);
        assert_eq!(
            fs::read(Path::new(&rep1.backup_dir).join("save/file1.rmmzsave")).unwrap(),
            b"FIRST"
        );
        assert_eq!(
            fs::read(Path::new(&rep2.backup_dir).join("save/file1.rmmzsave")).unwrap(),
            b"SECOND"
        );
    }

    #[test]
    fn empty_game_dir_leaves_no_empty_backup_dir() {
        let dir = TempDir::new("storage_empty");
        let data_dir = dir.0.join("data");
        let game_dir = dir.0.join("game");
        fs::create_dir_all(&game_dir).unwrap();

        let rep = backup_game_saves_in(&data_dir, "g_empty", &game_dir).unwrap();
        assert_eq!(rep.file_count, 0);
        assert!(rep.backup_dir.is_empty());
        let backups_game_dir = data_dir.join("backups").join("g_empty");
        let remaining = fs::read_dir(&backups_game_dir)
            .map(|rd| rd.count())
            .unwrap_or(0);
        assert_eq!(remaining, 0);
    }

    #[test]
    fn backup_corrupted_file_preserves_bytes_and_avoids_overwrite() {
        let dir = TempDir::new("storage_corrupt");
        let cfg = dir.0.join("ai_providers.json");
        fs::write(&cfg, b"{broken-1").unwrap();
        let bak1 = backup_corrupted_file(&cfg).unwrap();
        assert!(!cfg.exists());
        assert_eq!(fs::read(&bak1).unwrap(), b"{broken-1");

        fs::write(&cfg, b"{broken-2").unwrap();
        let bak2 = backup_corrupted_file(&cfg).unwrap();
        assert_ne!(bak1, bak2);
        assert_eq!(fs::read(&bak1).unwrap(), b"{broken-1");
        assert_eq!(fs::read(&bak2).unwrap(), b"{broken-2");
    }

    #[cfg(windows)]
    #[test]
    fn write_bytes_atomic_replace_preserves_existing_file_on_failure() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = TempDir::new("storage_replace_lock");
        let target = dir.0.join("state.json");
        fs::write(&target, b"ORIGINAL_BYTES").unwrap();

        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&target)
            .unwrap();
        assert!(write_bytes_atomic_replace(&target, b"NEW_BYTES").is_err());
        drop(lock);

        assert_eq!(fs::read(&target).unwrap(), b"ORIGINAL_BYTES");
        let leftover_tmp: Vec<_> = fs::read_dir(&dir.0)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftover_tmp.is_empty(), "temp file leaked: {leftover_tmp:?}");

        write_bytes_atomic_replace(&target, b"NEW_BYTES").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"NEW_BYTES");
    }

    #[cfg(windows)]
    #[test]
    fn write_bytes_atomic_replace_retries_transient_sharing_violation() {
        use std::os::windows::fs::OpenOptionsExt;

        let dir = TempDir::new("storage_replace_retry");
        let target = dir.0.join("state.json");
        fs::write(&target, b"BEFORE").unwrap();

        let lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .open(&target)
            .unwrap();
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(25));
            drop(lock);
        });

        write_bytes_atomic_replace(&target, b"AFTER_RETRY").unwrap();
        releaser.join().unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"AFTER_RETRY");
    }
}
