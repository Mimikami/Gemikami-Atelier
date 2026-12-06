use crate::CoreError;
use flate2::write::DeflateEncoder;
use flate2::Compression;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static LOG_WRITE_LOCK: Mutex<()> = Mutex::new(());

pub fn default_logs_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            return parent.join("logs");
        }
    }
    PathBuf::from("logs")
}

/// Returns (year, month, day, hour, min, sec, millis) in UTC+8 (or UTC if offset not needed).
/// Uses local-friendly UTC+8 only? Using UTC with explicit `Z` or local offset; UTC is standard and deterministic.
fn utc_date_time_parts(now: SystemTime) -> (i32, u32, u32, u32, u32, u32, u32) {
    let dur = now.duration_since(UNIX_EPOCH).unwrap_or_default();
    let total_secs = dur.as_secs();
    let millis = dur.subsec_millis();
    let days = (total_secs / 86_400) as i64;
    let rem = total_secs % 86_400;
    let hour = (rem / 3_600) as u32;
    let min = ((rem % 3_600) / 60) as u32;
    let sec = (rem % 60) as u32;

    // Howard Hinnant's civil_from_days algorithm (days since 1970-01-01)
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u32;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
    (year, m, d, hour, min, sec, millis)
}

pub fn current_log_file_path(logs_dir: &Path) -> PathBuf {
    let (y, m, d, _, _, _, _) = utc_date_time_parts(SystemTime::now());
    logs_dir.join(format!("okm-{y:04}{m:02}{d:02}.log"))
}

pub fn append_log_line(logs_dir: &Path, level: &str, source: &str, msg: &str) {
    let _guard = LOG_WRITE_LOCK.lock();
    if fs::create_dir_all(logs_dir).is_err() {
        return;
    }
    let path = current_log_file_path(logs_dir);
    let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) else {
        return;
    };
    let (y, m, d, hh, mm, ss, ms) = utc_date_time_parts(SystemTime::now());
    let clean_msg = msg.replace(['\r', '\n'], " ");
    let lvl = level.to_ascii_uppercase();
    let _ = writeln!(
        f,
        "[{y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}.{ms:03}Z] [{lvl}] [{source}] {clean_msg}"
    );
}

pub fn append_default_log(level: &str, source: &str, msg: &str) {
    let dir = default_logs_dir();
    append_log_line(&dir, level, source, msg);
}

pub fn prune_old_logs(logs_dir: &Path, keep_latest: usize) {
    let Ok(entries) = fs::read_dir(logs_dir) else {
        return;
    };
    let mut log_files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|n| n.starts_with("okm-") && n.ends_with(".log") && n.len() == 16)
        })
        .collect();
    if log_files.len() <= keep_latest {
        return;
    }
    log_files.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    for old in log_files.into_iter().skip(keep_latest) {
        let _ = fs::remove_file(old);
    }
}

pub fn init_app_log(app_version: &str) {
    let dir = default_logs_dir();
    let _ = fs::create_dir_all(&dir);
    prune_old_logs(&dir, 14);
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "unknown".to_string());
    append_log_line(
        &dir,
        "info",
        "startup",
        &format!(
            "Gemikami Atelier v{app_version} ({}/{}) started; exe={exe}; logs={}",
            std::env::consts::OS,
            std::env::consts::ARCH,
            dir.display()
        ),
    );
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn write_zip_bundle(out_path: &Path, entries: &[(String, Vec<u8>)]) -> Result<(), CoreError> {
    let mut out = Vec::new();
    let mut cd = Vec::new();

    for (name, data) in entries {
        let local_off = out.len() as u32;
        let crc = crc32_ieee(data);
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data)?;
        let comp = enc.finish()?;
        let nb = name.as_bytes();

        // Local file header
        out.extend_from_slice(&[0x50, 0x4B, 0x03, 0x04]);
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 filename flag
        out.extend_from_slice(&8u16.to_le_bytes()); // deflate
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(nb);
        out.extend_from_slice(&comp);

        // Central directory header
        cd.extend_from_slice(&[0x50, 0x4B, 0x01, 0x02]);
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&0x0800u16.to_le_bytes());
        cd.extend_from_slice(&8u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&crc.to_le_bytes());
        cd.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u32.to_le_bytes());
        cd.extend_from_slice(&local_off.to_le_bytes());
        cd.extend_from_slice(nb);
    }

    let cd_off = out.len() as u32;
    let cd_size = cd.len() as u32;
    out.extend_from_slice(&cd);

    // EOCD
    out.extend_from_slice(&[0x50, 0x4B, 0x05, 0x06]);
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());

    let mut f = File::create(out_path)?;
    f.write_all(&out)?;
    Ok(())
}

pub fn export_diagnostic_bundle(logs_dir: &Path, extra_summary: &str) -> Result<PathBuf, CoreError> {
    fs::create_dir_all(logs_dir)?;
    let now = SystemTime::now();
    let (y, m, d, hh, mm, ss, _) = utc_date_time_parts(now);

    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    let sys_txt = format!(
        "Gemikami Atelier Diagnostic Bundle\nGenerated (UTC): {y:04}-{m:02}-{d:02} {hh:02}:{mm:02}:{ss:02}Z\nOS/Arch: {}/{}\nLogs Dir: {}\n\n{}\n",
        std::env::consts::OS,
        std::env::consts::ARCH,
        logs_dir.display(),
        extra_summary
    );
    entries.push(("system_info.txt".to_string(), sys_txt.into_bytes()));

    // Up to 5 newest main logs
    if let Ok(rd) = fs::read_dir(logs_dir) {
        let mut main_logs: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.file_name()
                        .and_then(|s| s.to_str())
                        .is_some_and(|n| n.starts_with("okm-") && n.ends_with(".log"))
            })
            .collect();
        main_logs.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
        for p in main_logs.into_iter().take(5) {
            if let Ok(bytes) = fs::read(&p) {
                let name = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("okm.log")
                    .to_string();
                entries.push((format!("logs/{name}"), bytes));
            }
        }
    }

    // Up to 10 recent early hook logs from %TEMP% (last 48h, capped at 512 KB each)
    let temp_dir = std::env::temp_dir();
    if let Ok(rd) = fs::read_dir(&temp_dir) {
        let cutoff = now
            .checked_sub(Duration::from_secs(48 * 3600))
            .unwrap_or(UNIX_EPOCH);
        let mut hook_logs: Vec<(SystemTime, PathBuf)> = rd
            .flatten()
            .filter_map(|e| {
                let p = e.path();
                let name = p.file_name()?.to_str()?;
                if !p.is_file() || !name.starts_with("okm_hook_") || !name.ends_with(".log") {
                    return None;
                }
                let mtime = e.metadata().ok()?.modified().ok()?;
                if mtime < cutoff {
                    return None;
                }
                Some((mtime, p))
            })
            .collect();
        hook_logs.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, p) in hook_logs.into_iter().take(10) {
            if let Ok(mut bytes) = fs::read(&p) {
                const CAP: usize = 512 * 1024;
                if bytes.len() > CAP {
                    bytes.truncate(CAP);
                }
                let name = p
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("hook.log")
                    .to_string();
                entries.push((format!("hook_logs/{name}"), bytes));
            }
        }
    }

    let zip_path = logs_dir.join(format!("okm-debug-{y:04}{m:02}{d:02}-{hh:02}{mm:02}{ss:02}.zip"));
    write_zip_bundle(&zip_path, &entries)?;
    Ok(zip_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn append_and_prune_logs_work() {
        let dir = std::env::temp_dir().join(format!("okm_log_test_{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();

        append_log_line(&dir, "info", "test", "hello\nworld");
        let cur = current_log_file_path(&dir);
        let content = fs::read_to_string(&cur).unwrap();
        assert!(content.contains("[INFO] [test] hello world"));

        for d in 10..20 {
            fs::write(dir.join(format!("okm-202601{d:02}.log")), b"x").unwrap();
        }
        prune_old_logs(&dir, 5);
        let remaining: Vec<_> = fs::read_dir(&dir).unwrap().flatten().collect();
        assert_eq!(remaining.len(), 5);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_diagnostic_bundle_creates_valid_zip() {
        let dir = std::env::temp_dir().join(format!("okm_zip_test_{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        append_log_line(&dir, "warn", "rpc", "sample warning");

        let zip_path = export_diagnostic_bundle(&dir, "Games: 1").unwrap();
        assert!(zip_path.is_file());
        let bytes = fs::read(&zip_path).unwrap();
        assert_eq!(&bytes[0..4], &[0x50, 0x4B, 0x03, 0x04]);
        assert!(bytes.windows(4).any(|w| w == [0x50, 0x4B, 0x05, 0x06]));

        let _ = fs::remove_dir_all(&dir);
    }
}
