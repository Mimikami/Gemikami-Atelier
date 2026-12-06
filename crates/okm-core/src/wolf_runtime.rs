use crate::pe::sha256_file;
use crate::CoreError;
use flate2::read::DeflateDecoder;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

pub const WOLF_OFFICIAL_URL: &str = "https://www.silversecond.com/WolfRPGEditor/";
pub const WOLF_DEFAULT_RUNTIME_VERSION: &str = "3.50";
pub const WOLF_OFFICIAL_350_ZIP_URL: &str =
    "https://silversecond.com/WolfRPGEditor/Data/WolfRPGEditor_3.738mini.zip";
pub const ISOLATED_SAVE_DIR_NAME: &str = "Save_Gemikami";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WolfRuntimeCatalogItem {
    pub version: &'static str,
    pub exe_name: &'static str,
    pub notes: &'static str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WolfRuntimeManifest {
    pub version: String,
    pub imported_at_unix: u64,
    pub exe_name: String,
    pub files: HashMap<String, String>, // relative filename -> sha256
}

pub fn known_official_wolf_versions() -> Vec<WolfRuntimeCatalogItem> {
    vec![
        WolfRuntimeCatalogItem { version: "2.24", exe_name: "Game.exe", notes: "WOLF RPG 2.2x legacy" },
        WolfRuntimeCatalogItem { version: "3.00", exe_name: "GamePro.exe", notes: "WOLF RPG 3.00" },
        WolfRuntimeCatalogItem { version: "3.132", exe_name: "GamePro.exe", notes: "WOLF RPG 3.132" },
        WolfRuntimeCatalogItem { version: "3.322", exe_name: "GamePro.exe", notes: "WOLF RPG 3.322" },
        WolfRuntimeCatalogItem { version: "3.50", exe_name: "GamePro.exe", notes: "WOLF RPG 3.50" },
        WolfRuntimeCatalogItem { version: "3.611", exe_name: "GamePro.exe", notes: "WOLF RPG 3.611" },
        WolfRuntimeCatalogItem { version: "3.695", exe_name: "GamePro.exe", notes: "WOLF RPG 3.695" },
    ]
}

pub fn default_wolf_runtimes_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            return parent.join("runtimes").join("wolf");
        }
    }
    PathBuf::from("runtimes").join("wolf")
}

pub fn find_installed_wolf_exe(base_dir: &Path, version: &str) -> Option<PathBuf> {
    let rt_dir = base_dir.join(version);
    ["GamePro.exe", "Game.exe"]
        .iter()
        .map(|name| rt_dir.join(name))
        .find(|p| p.is_file())
}

/// Ensures the official WOLF RPG runtime is present locally; downloads from SilverSecond on first use.
pub fn ensure_official_wolf_runtime(base_dir: &Path, version: &str) -> Result<PathBuf, CoreError> {
    if let Some(existing) = find_installed_wolf_exe(base_dir, version) {
        return Ok(existing);
    }

    fs::create_dir_all(base_dir)?;
    let tmp_zip = base_dir.join(format!("_download_{version}.zip"));
    let _ = fs::remove_file(&tmp_zip);

    let mut cmd = std::process::Command::new("curl.exe");
    cmd.args([
        "-fsSL",
        "--connect-timeout",
        "15",
        "--max-time",
        "180",
        "-o",
    ])
    .arg(&tmp_zip)
    .arg(WOLF_OFFICIAL_350_ZIP_URL);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }

    let output = cmd.output().map_err(|e| {
        let _ = fs::remove_file(&tmp_zip);
        CoreError::Io(std::io::Error::other(format!(
            "自动下载 WOLF 官方运行时失败，请检查网络连接后重试: {e}"
        )))
    })?;

    if !output.status.success() {
        let _ = fs::remove_file(&tmp_zip);
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(CoreError::Io(std::io::Error::other(format!(
            "自动下载 WOLF 官方运行时失败，请检查网络连接后重试 ({})",
            if stderr.is_empty() {
                output.status.to_string()
            } else {
                stderr
            }
        ))));
    }

    let res = import_wolf_runtime(base_dir, version, &tmp_zip);
    let _ = fs::remove_file(&tmp_zip);
    res?;

    find_installed_wolf_exe(base_dir, version).ok_or_else(|| {
        CoreError::InvalidConfig(format!(
            "downloaded WOLF runtime {version} does not contain Game.exe or GamePro.exe"
        ))
    })
}

pub fn list_imported_wolf_runtimes(base_dir: &Path) -> Result<Vec<WolfRuntimeManifest>, CoreError> {
    if !base_dir.exists() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(base_dir)? {
        let entry = entry?;
        let p = entry.path().join("manifest.json");
        if p.is_file() {
            if let Ok(raw) = fs::read_to_string(&p) {
                if let Ok(m) = serde_json::from_str::<WolfRuntimeManifest>(&raw) {
                    out.push(m);
                }
            }
        }
    }
    out.sort_by(|a, b| a.version.cmp(&b.version));
    Ok(out)
}

pub fn remove_wolf_runtime(base_dir: &Path, version: &str) -> Result<bool, CoreError> {
    if version.contains("..") || version.contains('/') || version.contains('\\') {
        return Err(CoreError::InvalidConfig("invalid runtime version".into()));
    }
    let target = base_dir.join(version);
    if !target.exists() {
        return Ok(false);
    }
    fs::remove_dir_all(target)?;
    Ok(true)
}

pub fn prepare_isolated_save_dir(game_dir: &Path) -> Result<PathBuf, CoreError> {
    let save_dir = game_dir.join(ISOLATED_SAVE_DIR_NAME);
    fs::create_dir_all(&save_dir)?;

    let orig_save = game_dir.join("Save");
    if orig_save.is_dir() {
        for entry in fs::read_dir(&orig_save)? {
            let entry = entry?;
            let src_path = entry.path();
            if src_path.is_file() {
                let dst_path = save_dir.join(entry.file_name());
                if !dst_path.exists() {
                    fs::copy(&src_path, &dst_path)?;
                }
            }
        }
    }

    Ok(save_dir)
}

const RUNTIME_FILE_NAMES: &[&str] = &["Game.exe", "GamePro.exe", "Config.exe", "GuruGuruSMF4.dll"];

/// Imports an official WolfRPG runtime from either a local `.zip` archive or an extracted folder.
pub fn import_wolf_runtime(
    base_dir: &Path,
    version: &str,
    source_path: &Path,
) -> Result<WolfRuntimeManifest, CoreError> {
    if version.trim().is_empty() || version.contains("..") || version.contains('/') || version.contains('\\') {
        return Err(CoreError::InvalidConfig("invalid runtime version".into()));
    }
    if !source_path.exists() {
        return Err(CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("source not found: {}", source_path.display()),
        )));
    }

    let dest_dir = base_dir.join(version);
    fs::create_dir_all(&dest_dir)?;

    let mut files_map = HashMap::new();
    if source_path.is_file()
        && source_path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
    {
        extract_runtime_from_zip(source_path, &dest_dir, &mut files_map)?;
    } else if source_path.is_dir() {
        copy_runtime_from_dir(source_path, &dest_dir, &mut files_map)?;
    } else {
        return Err(CoreError::InvalidConfig(
            "source must be an extracted folder or a .zip archive".into(),
        ));
    }

    let exe_name = if files_map.contains_key("GamePro.exe") {
        "GamePro.exe".to_string()
    } else if files_map.contains_key("Game.exe") {
        "Game.exe".to_string()
    } else {
        let _ = fs::remove_dir_all(&dest_dir);
        return Err(CoreError::InvalidConfig(
            "no Game.exe or GamePro.exe found in official WolfRPG source".into(),
        ));
    };

    let unix = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let manifest = WolfRuntimeManifest {
        version: version.to_string(),
        imported_at_unix: unix,
        exe_name,
        files: files_map,
    };
    fs::write(
        dest_dir.join("manifest.json"),
        serde_json::to_vec_pretty(&manifest)?,
    )?;
    Ok(manifest)
}

fn copy_runtime_from_dir(
    src_dir: &Path,
    dest_dir: &Path,
    files_map: &mut HashMap<String, String>,
) -> Result<(), CoreError> {
    for &fname in RUNTIME_FILE_NAMES {
        let candidate = src_dir.join(fname);
        if candidate.is_file() {
            let target = dest_dir.join(fname);
            fs::copy(&candidate, &target)?;
            files_map.insert(fname.to_string(), sha256_file(&target)?);
        }
    }
    Ok(())
}

/// Pure-Rust ZIP reader supporting stored (0) and deflate (8) entries with zip-slip protection.
fn extract_runtime_from_zip(
    zip_path: &Path,
    dest_dir: &Path,
    files_map: &mut HashMap<String, String>,
) -> Result<(), CoreError> {
    let mut f = File::open(zip_path)?;
    let size = f.metadata()?.len();
    let tail_len = (size as usize).min(65536 + 22);
    f.seek(SeekFrom::End(-(tail_len as i64)))?;
    let mut tail = vec![0u8; tail_len];
    f.read_exact(&mut tail)?;

    let eocd = tail
        .windows(4)
        .rposition(|w| w == [0x50, 0x4B, 0x05, 0x06])
        .ok_or_else(|| CoreError::InvalidConfig("zip EOCD signature not found".into()))?;

    let count = u16::from_le_bytes([tail[eocd + 10], tail[eocd + 11]]) as usize;
    let cd_size = u32::from_le_bytes(tail[eocd + 12..eocd + 16].try_into().unwrap()) as usize;
    let cd_offset = u32::from_le_bytes(tail[eocd + 16..eocd + 20].try_into().unwrap()) as u64;

    f.seek(SeekFrom::Start(cd_offset))?;
    let mut cd = vec![0u8; cd_size];
    f.read_exact(&mut cd)?;

    let mut p = 0usize;
    for _ in 0..count {
        if p + 46 > cd.len() || &cd[p..p + 4] != [0x50, 0x4B, 0x01, 0x02] {
            break;
        }
        let method = u16::from_le_bytes([cd[p + 10], cd[p + 11]]);
        let comp_size = u32::from_le_bytes(cd[p + 20..p + 24].try_into().unwrap()) as usize;
        let name_len = u16::from_le_bytes([cd[p + 28], cd[p + 29]]) as usize;
        let extra_len = u16::from_le_bytes([cd[p + 30], cd[p + 31]]) as usize;
        let comment_len = u16::from_le_bytes([cd[p + 32], cd[p + 33]]) as usize;
        let local_off = u32::from_le_bytes(cd[p + 42..p + 46].try_into().unwrap()) as u64;

        let entry_name = String::from_utf8_lossy(&cd[p + 46..p + 46 + name_len]).to_string();
        p += 46 + name_len + extra_len + comment_len;

        if entry_name.contains("..") {
            return Err(CoreError::InvalidConfig(format!(
                "unsafe zip path rejected: {entry_name}"
            )));
        }

        let base_name = entry_name
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(&entry_name);
        if !RUNTIME_FILE_NAMES.iter().any(|&r| r.eq_ignore_ascii_case(base_name)) {
            continue;
        }

        f.seek(SeekFrom::Start(local_off))?;
        let mut lh = [0u8; 30];
        f.read_exact(&mut lh)?;
        if &lh[0..4] != [0x50, 0x4B, 0x03, 0x04] {
            continue;
        }
        let lh_name_len = u16::from_le_bytes([lh[26], lh[27]]) as u64;
        let lh_extra_len = u16::from_le_bytes([lh[28], lh[29]]) as u64;
        f.seek(SeekFrom::Start(local_off + 30 + lh_name_len + lh_extra_len))?;

        let mut comp_data = vec![0u8; comp_size];
        f.read_exact(&mut comp_data)?;

        let out_bytes = match method {
            0 => comp_data,
            8 => {
                let mut dec = DeflateDecoder::new(&comp_data[..]);
                let mut decompressed = Vec::new();
                dec.read_to_end(&mut decompressed)?;
                decompressed
            }
            _ => continue,
        };

        let target = dest_dir.join(base_name);
        fs::write(&target, &out_bytes)?;
        files_map.insert(base_name.to_string(), sha256_file(&target)?);
    }

    Ok(())
}
