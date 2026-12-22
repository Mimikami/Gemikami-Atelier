use crate::extractors::{extract_rgssad_title_image, extract_rpa_title_image};
use crate::http_client::{send_http_request, send_http_request_bytes, HttpRequest};
use crate::library::GameEntry;
use crate::storage::{default_data_dir, sanitize_game_id};
use crate::CoreError;
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use okm_protocol::EngineId;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const MAX_COVER_BYTES: usize = 12 * 1024 * 1024;
const MAX_PREVIEW_BYTES: usize = 4 * 1024 * 1024;
const MAX_ONLINE_CANDIDATES: usize = 8;
const COVER_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";

const KNOWN_COVER_EXTS: &[&str] = &["jpg", "png", "webp", "gif", "bmp", "ico"];

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverApplyResult {
    pub game_id: String,
    pub has_cover: bool,
    pub cover_source: Option<String>,
    pub data_url: Option<String>,
    pub official_title: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverCandidate {
    pub id: String,
    pub source: String,
    pub label: String,
    pub official_title: Option<String>,
    pub work_id: Option<String>,
    pub image_url: Option<String>,
    pub local_path: Option<String>,
    pub preview_data_url: Option<String>,
}

pub fn covers_dir() -> PathBuf {
    default_data_dir().join("covers")
}

pub fn detect_image_format(bytes: &[u8]) -> Option<(&'static str, &'static str)> {
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        return Some(("jpg", "image/jpeg"));
    }
    if bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
        return Some(("png", "image/png"));
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(("webp", "image/webp"));
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Some(("gif", "image/gif"));
    }
    if bytes.len() >= 2 && &bytes[..2] == b"BM" {
        return Some(("bmp", "image/bmp"));
    }
    if bytes.len() >= 6 && bytes[0] == 0 && bytes[1] == 0 && bytes[2] == 1 && bytes[3] == 0 {
        return Some(("ico", "image/x-icon"));
    }
    None
}

fn bytes_to_data_url(bytes: &[u8]) -> Option<String> {
    let (_, mime) = detect_image_format(bytes)?;
    Some(format!("data:{mime};base64,{}", BASE64.encode(bytes)))
}

pub fn find_cached_cover(game_id: &str) -> Option<PathBuf> {
    let dir = covers_dir();
    let sid = sanitize_game_id(game_id);
    for ext in KNOWN_COVER_EXTS {
        let p = dir.join(format!("{sid}.{ext}"));
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

pub fn read_cached_cover_data_url(game_id: &str) -> Option<String> {
    let path = find_cached_cover(game_id)?;
    let bytes = fs::read(path).ok()?;
    if bytes.len() > MAX_COVER_BYTES {
        return None;
    }
    bytes_to_data_url(&bytes)
}

pub fn save_cover_bytes(game_id: &str, bytes: &[u8]) -> Result<String, CoreError> {
    if bytes.is_empty() {
        return Err(CoreError::InvalidConfig("封面图片数据为空".into()));
    }
    if bytes.len() > MAX_COVER_BYTES {
        return Err(CoreError::InvalidConfig("封面图片超过 12 MB 上限".into()));
    }
    let Some((ext, mime)) = detect_image_format(bytes) else {
        return Err(CoreError::InvalidConfig(
            "不支持的图片格式（仅支持 JPG/PNG/WebP/GIF/BMP/ICO）".into(),
        ));
    };

    let dir = covers_dir();
    fs::create_dir_all(&dir)?;
    let sid = sanitize_game_id(game_id);
    let target = dir.join(format!("{sid}.{ext}"));
    let tmp = dir.join(format!("{sid}.{ext}.tmp"));
    fs::write(&tmp, bytes)?;
    for old_ext in KNOWN_COVER_EXTS {
        let old_p = dir.join(format!("{sid}.{old_ext}"));
        if old_p != target && old_p.exists() {
            let _ = fs::remove_file(old_p);
        }
    }
    if target.exists() {
        let _ = fs::remove_file(&target);
    }
    fs::rename(&tmp, &target)?;
    Ok(format!("data:{mime};base64,{}", BASE64.encode(bytes)))
}

pub fn delete_cached_cover(game_id: &str) -> bool {
    let dir = covers_dir();
    let sid = sanitize_game_id(game_id);
    let mut removed = false;
    for ext in KNOWN_COVER_EXTS {
        let p = dir.join(format!("{sid}.{ext}"));
        if p.exists() && fs::remove_file(p).is_ok() {
            removed = true;
        }
    }
    removed
}

fn find_dlsite_workno_in_str(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i + 8 <= len {
        let b0 = bytes[i].to_ascii_uppercase();
        let b1 = bytes[i + 1].to_ascii_uppercase();
        let valid_prefix = (b0 == b'R' || b0 == b'V' || b0 == b'B') && b1 == b'J';
        if !valid_prefix {
            i += 1;
            continue;
        }
        if i > 0 && bytes[i - 1].is_ascii_alphanumeric() {
            i += 1;
            continue;
        }
        let mut j = i + 2;
        while j < len && bytes[j].is_ascii_digit() {
            j += 1;
        }
        let digits = j - (i + 2);
        let boundary_ok = j == len || !bytes[j].is_ascii_alphanumeric();
        if (6..=8).contains(&digits) && boundary_ok {
            let prefix = match b0 {
                b'V' => "VJ",
                b'B' => "BJ",
                _ => "RJ",
            };
            let num = std::str::from_utf8(&bytes[i + 2..j]).ok()?;
            return Some(format!("{prefix}{num}"));
        }
        i += 1;
    }
    None
}

pub fn extract_dlsite_workno(exe_path: &str, work_dir: &str, title: &str) -> Option<String> {
    for candidate in [title, exe_path, work_dir] {
        if let Some(id) = find_dlsite_workno_in_str(candidate) {
            return Some(id);
        }
    }
    let dir = Path::new(work_dir);
    if dir.is_dir() {
        if let Ok(rd) = fs::read_dir(dir) {
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name.starts_with("readme") && name.ends_with(".txt") {
                    let p = entry.path();
                    if let Ok(meta) = p.metadata() {
                        if meta.is_file() && meta.len() <= 64 * 1024 {
                            if let Ok(mut f) = File::open(&p) {
                                let mut buf = vec![0u8; (meta.len() as usize).min(8192)];
                                if let Ok(n) = f.read(&mut buf) {
                                    let text = String::from_utf8_lossy(&buf[..n]);
                                    if let Some(id) = find_dlsite_workno_in_str(&text) {
                                        return Some(id);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    None
}

pub fn extract_steam_appid(work_dir: &Path) -> Option<u32> {
    for dir in [Some(work_dir), work_dir.parent()] {
        let Some(d) = dir else { continue };
        let p = d.join("steam_appid.txt");
        if p.is_file() {
            if let Ok(raw) = fs::read_to_string(&p) {
                if let Ok(id) = raw.trim().parse::<u32>() {
                    if id > 0 {
                        return Some(id);
                    }
                }
            }
        }
    }
    None
}

fn strip_bracketed(s: &str, open: char, close: char) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0usize;
    for ch in s.chars() {
        if ch == open {
            depth += 1;
        } else if ch == close && depth > 0 {
            depth -= 1;
        } else if depth == 0 {
            out.push(ch);
        }
    }
    out
}

pub fn clean_title_for_search(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    for suffix in [".exe", ".EXE"] {
        if let Some(r) = s.strip_suffix(suffix) {
            s = r.to_string();
        }
    }
    s = strip_bracketed(&s, '[', ']');
    s = strip_bracketed(&s, '【', '】');
    s = strip_bracketed(&s, '(', ')');
    s = strip_bracketed(&s, '（', '）');

    // Remove DLsite IDs like Game-RJ01732771 or RJ01732771
    while let Some(id) = find_dlsite_workno_in_str(&s) {
        let low_s = s.to_ascii_lowercase();
        let low_id = id.to_ascii_lowercase();
        if let Some(pos) = low_s.find(&low_id) {
            let mut end = pos + low_id.len();
            let mut start = pos;
            if start > 0 && matches!(s.as_bytes()[start - 1], b'-' | b'_' | b' ') {
                start -= 1;
            }
            if end < s.len() && matches!(s.as_bytes()[end], b'-' | b'_' | b' ') {
                end += 1;
            }
            s.replace_range(start..end, " ");
        } else {
            break;
        }
    }

    // Strip trailing version / platform markers
    let tokens: Vec<&str> = s
        .split_whitespace()
        .filter(|tok| {
            let l = tok.to_ascii_lowercase();
            let is_ver = (l.starts_with("ver") || l.starts_with('v'))
                && tok.chars().any(|c| c.is_ascii_digit())
                && l.trim_start_matches("ver")
                    .trim_start_matches('v')
                    .trim_start_matches('.')
                    .chars()
                    .all(|c| c.is_ascii_digit() || c == '.');
            !is_ver && l != "pc" && l != "win" && l != "windows" && l != "game"
        })
        .collect();
    let mut joined = tokens.join(" ");
    for tail in ["-pc", "-win", "_pc", "_win", " - ", " _ "] {
        if let Some(pos) = joined.to_ascii_lowercase().rfind(tail) {
            if pos + tail.len() == joined.len() {
                joined.truncate(pos);
            }
        }
    }
    joined
        .replace('_', " ")
        .trim_matches(|c: char| c.is_whitespace() || c == '-' || c == '—' || c == '~' || c == '～')
        .to_string()
}

fn normalize_for_match(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3040..=0x30FF // Hiragana & Katakana
        | 0x4E00..=0x9FFF // CJK Unified Ideographs
        | 0x3400..=0x4DBF
    )
}

fn dice_bigrams(a: &str, b: &str) -> f32 {
    let ac: Vec<char> = a.chars().collect();
    let bc: Vec<char> = b.chars().collect();
    if ac.len() < 2 || bc.len() < 2 {
        return if a == b { 1.0 } else { 0.0 };
    }
    let set_a: HashSet<(char, char)> = ac.windows(2).map(|w| (w[0], w[1])).collect();
    let set_b: HashSet<(char, char)> = bc.windows(2).map(|w| (w[0], w[1])).collect();
    let inter = set_a.intersection(&set_b).count();
    (2.0 * inter as f32) / (set_a.len() + set_b.len()) as f32
}

pub fn is_high_confidence_title_match(query_clean: &str, candidate_title: &str) -> bool {
    let qn = normalize_for_match(query_clean);
    let cn = normalize_for_match(candidate_title);
    if qn.is_empty() || cn.is_empty() {
        return false;
    }
    let cjk_count = qn.chars().filter(|&c| is_cjk(c)).count();
    let min_ok = if cjk_count >= 2 {
        true
    } else {
        qn.chars().count() >= 4
    };
    if !min_ok {
        return false;
    }
    if qn == cn {
        return true;
    }
    if qn.contains(&cn) || cn.contains(&qn) {
        let short = qn.chars().count().min(cn.chars().count()) as f32;
        let long = qn.chars().count().max(cn.chars().count()) as f32;
        if short / long >= 0.55 {
            return true;
        }
    }
    dice_bigrams(&qn, &cn) >= 0.65
}

pub fn decrypt_rpgmvp(bytes: &[u8], encryption_key_hex: &str) -> Option<Vec<u8>> {
    if bytes.len() < 32 {
        return None;
    }
    // Check RPG Maker MV/MZ fake header magic: "RPGMV" (52 50 47 4D 56)
    if &bytes[..5] != b"RPGMV" {
        return None;
    }
    let key = hex::decode(encryption_key_hex.trim()).ok()?;
    if key.len() != 16 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() - 16);
    for i in 0..16 {
        out.push(bytes[16 + i] ^ key[i]);
    }
    out.extend_from_slice(&bytes[32..]);
    detect_image_format(&out)?;
    Some(out)
}

fn read_image_file_if_valid(path: &Path) -> Option<Vec<u8>> {
    let meta = path.metadata().ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_COVER_BYTES as u64 {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    detect_image_format(&bytes)?;
    Some(bytes)
}

fn find_folder_explicit_covers(work_dir: &Path) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(work_dir) else {
        return out;
    };
    let explicit_stems = ["cover", "folder", "poster", "banner", "thumb", "keyart", "title"];
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let ext = p
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if !matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "bmp") {
            continue;
        }
        let stem = p
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if explicit_stems.contains(&stem.as_str())
            || stem.starts_with("cover")
            || find_dlsite_workno_in_str(&stem).is_some()
        {
            let label = entry.file_name().to_string_lossy().to_string();
            out.push((label, p));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

fn read_mvmz_title_image(work_dir: &Path) -> Option<(String, Vec<u8>)> {
    for prefix in [work_dir.join("www"), work_dir.to_path_buf()] {
        let sys_path = prefix.join("data").join("System.json");
        let titles_dir = prefix.join("img").join("titles1");
        let mut title_name: Option<String> = None;
        let mut enc_key: Option<String> = None;

        if sys_path.is_file() {
            if let Ok(raw) = fs::read_to_string(&sys_path) {
                if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                    title_name = v
                        .get("title1Name")
                        .and_then(|x| x.as_str())
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty());
                    enc_key = v
                        .get("encryptionKey")
                        .and_then(|x| x.as_str())
                        .map(|s| s.trim().to_string())
                        .filter(|s| s.len() == 32);
                }
            }
        }

        if let Some(name) = title_name {
            for ext in ["png", "jpg", "jpeg", "webp"] {
                let p = titles_dir.join(format!("{name}.{ext}"));
                if let Some(bytes) = read_image_file_if_valid(&p) {
                    return Some((format!("{name}.{ext}"), bytes));
                }
            }
            if let Some(ref key) = enc_key {
                for ext in ["png_", "rpgmvp"] {
                    let p = titles_dir.join(format!("{name}.{ext}"));
                    if p.is_file() {
                        if let Ok(raw) = fs::read(&p) {
                            if raw.len() <= MAX_COVER_BYTES {
                                if let Some(dec) = decrypt_rpgmvp(&raw, key) {
                                    return Some((format!("{name}.{ext}"), dec));
                                }
                            }
                        }
                    }
                }
            }
        }

        if titles_dir.is_dir() {
            if let Ok(rd) = fs::read_dir(&titles_dir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if let Some(bytes) = read_image_file_if_valid(&p) {
                        let label = entry.file_name().to_string_lossy().to_string();
                        return Some((label, bytes));
                    }
                }
            }
        }
    }
    None
}

fn read_rgss_title_image(work_dir: &Path) -> Option<(String, Vec<u8>)> {
    for sub in ["Graphics/Titles1", "Graphics/Titles"] {
        let dir = work_dir.join(sub);
        if dir.is_dir() {
            if let Ok(rd) = fs::read_dir(&dir) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if let Some(bytes) = read_image_file_if_valid(&p) {
                        let label = entry.file_name().to_string_lossy().to_string();
                        return Some((label, bytes));
                    }
                }
            }
        }
    }
    for arch in ["Game.rgss3a", "Game.rgss2a", "Game.rgssad"] {
        let p = work_dir.join(arch);
        if p.is_file() {
            if let Some(hit) = extract_rgssad_title_image(&p) {
                return Some(hit);
            }
        }
    }
    None
}

fn read_renpy_title_image(work_dir: &Path) -> Option<(String, Vec<u8>)> {
    let game_dir = work_dir.join("game");
    if !game_dir.is_dir() {
        return None;
    }
    for rel in [
        "gui/main_menu.png",
        "gui/main_menu.jpg",
        "gui/main_menu.webp",
        "gui/overlay/main_menu.png",
        "gui/overlay/main_menu.jpg",
        "gui/game_menu.png",
    ] {
        let p = game_dir.join(rel);
        if let Some(bytes) = read_image_file_if_valid(&p) {
            return Some((rel.to_string(), bytes));
        }
    }
    let images_dir = game_dir.join("images");
    if images_dir.is_dir() {
        if let Ok(rd) = fs::read_dir(&images_dir) {
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name.contains("title") || name.contains("main_menu") {
                    if let Some(bytes) = read_image_file_if_valid(&entry.path()) {
                        return Some((format!("images/{name}"), bytes));
                    }
                }
            }
        }
    }
    if let Ok(rd) = fs::read_dir(&game_dir) {
        let mut rpas: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.eq_ignore_ascii_case("rpa"))
                    .unwrap_or(false)
            })
            .collect();
        rpas.sort();
        for rpa in rpas {
            if let Some(hit) = extract_rpa_title_image(&rpa) {
                return Some(hit);
            }
        }
    }
    None
}

fn read_asar_bg_title_image(asar_path: &Path) -> Option<(String, Vec<u8>)> {
    let mut f = File::open(asar_path).ok()?;
    let mut hdr = [0u8; 16];
    f.read_exact(&mut hdr).ok()?;
    let payload_size = u32::from_le_bytes(hdr[4..8].try_into().ok()?) as u64;
    let header_json_len = u32::from_le_bytes(hdr[12..16].try_into().ok()?) as usize;
    if header_json_len == 0 || header_json_len > 16 * 1024 * 1024 {
        return None;
    }
    let mut json_bytes = vec![0u8; header_json_len];
    f.read_exact(&mut json_bytes).ok()?;
    let root: Value = serde_json::from_slice(&json_bytes).ok()?;
    let data_base = 8u64 + payload_size;

    let mut cur = &root;
    for seg in ["files", "data", "files", "bgimage", "files"] {
        cur = cur.get(seg)?;
    }
    let obj = cur.as_object()?;
    let mut best: Option<(u8, String, u64, usize)> = None;
    for (name, meta) in obj {
        let low = name.to_ascii_lowercase();
        let is_img = low.ends_with(".png")
            || low.ends_with(".jpg")
            || low.ends_with(".jpeg")
            || low.ends_with(".webp");
        if !is_img {
            continue;
        }
        let sz = meta.get("size").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        if sz == 0 || sz > MAX_COVER_BYTES {
            continue;
        }
        let off = meta
            .get("offset")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<u64>().ok())?;
        let prio = if low.contains("title") { 0 } else { 1 };
        if best.as_ref().is_none_or(|b| prio < b.0) {
            best = Some((prio, name.clone(), off, sz));
        }
    }
    let (_, name, off, sz) = best?;
    f.seek(SeekFrom::Start(data_base.checked_add(off)?)).ok()?;
    let mut buf = vec![0u8; sz];
    f.read_exact(&mut buf).ok()?;
    detect_image_format(&buf)?;
    Some((name, buf))
}

fn read_tyrano_title_image(work_dir: &Path) -> Option<(String, Vec<u8>)> {
    for rel in ["data/bgimage", "resources/app/data/bgimage"] {
        let dir = work_dir.join(rel);
        if dir.is_dir() {
            if let Ok(rd) = fs::read_dir(&dir) {
                let mut fallback: Option<(String, Vec<u8>)> = None;
                for entry in rd.flatten() {
                    let name = entry.file_name().to_string_lossy().to_string();
                    let low = name.to_ascii_lowercase();
                    if low.contains("title") {
                        if let Some(bytes) = read_image_file_if_valid(&entry.path()) {
                            return Some((name, bytes));
                        }
                    } else if fallback.is_none() {
                        if let Some(bytes) = read_image_file_if_valid(&entry.path()) {
                            fallback = Some((name, bytes));
                        }
                    }
                }
                if fallback.is_some() {
                    return fallback;
                }
            }
        }
    }
    let asar = work_dir.join("resources").join("app.asar");
    if asar.is_file() {
        return read_asar_bg_title_image(&asar);
    }
    None
}

fn read_generic_title_image(work_dir: &Path) -> Option<(String, Vec<u8>)> {
    for rel in [
        "Data/Picture",
        "Data/BasicData",
        "Graphics/title",
        "image",
        "bgimage",
    ] {
        let dir = work_dir.join(rel);
        if !dir.is_dir() {
            continue;
        }
        if let Ok(rd) = fs::read_dir(&dir) {
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                let low = name.to_ascii_lowercase();
                if low.contains("title") || low.contains("cover") || low.contains("logo") {
                    if let Some(bytes) = read_image_file_if_valid(&entry.path()) {
                        return Some((name, bytes));
                    }
                }
            }
        }
    }
    None
}

fn extract_local_engine_title_image(game: &GameEntry) -> Option<(String, Vec<u8>)> {
    let work_dir = Path::new(&game.work_dir);
    if !work_dir.is_dir() {
        return None;
    }
    let engine = game.config.engine_override.unwrap_or(game.detected_engine);
    match engine {
        EngineId::RmMvmz => read_mvmz_title_image(work_dir),
        EngineId::RmRgss => read_rgss_title_image(work_dir),
        EngineId::Renpy => read_renpy_title_image(work_dir),
        EngineId::TyranoWebshell => read_tyrano_title_image(work_dir),
        EngineId::WolfRpg | EngineId::SrpgStudio | EngineId::Krkr => {
            read_generic_title_image(work_dir)
        }
        _ => read_generic_title_image(work_dir),
    }
}

#[cfg(windows)]
fn extract_exe_icon_bytes(exe_path: &Path) -> Option<Vec<u8>> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    type HModule = *mut c_void;
    type HRsrc = *mut c_void;
    type HGlobal = *mut c_void;

    const LOAD_LIBRARY_AS_DATAFILE: u32 = 0x0000_0002;
    const LOAD_LIBRARY_AS_IMAGE_RESOURCE: u32 = 0x0000_0020;
    const RT_ICON: *const u16 = 3 as *const u16;
    const RT_GROUP_ICON: *const u16 = 14 as *const u16;

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(lp_file: *const u16, h_file: *mut c_void, dw_flags: u32) -> HModule;
        fn FreeLibrary(h_module: HModule) -> i32;
        fn EnumResourceNamesW(
            h_module: HModule,
            lp_type: *const u16,
            lp_enum_func: unsafe extern "system" fn(HModule, *const u16, *mut u16, isize) -> i32,
            l_param: isize,
        ) -> i32;
        fn FindResourceW(h_module: HModule, lp_name: *const u16, lp_type: *const u16) -> HRsrc;
        fn LoadResource(h_module: HModule, h_res: HRsrc) -> HGlobal;
        fn LockResource(h_res_data: HGlobal) -> *const u8;
        fn SizeofResource(h_module: HModule, h_res: HRsrc) -> u32;
    }

    struct LibGuard(HModule);
    impl Drop for LibGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    FreeLibrary(self.0);
                }
            }
        }
    }

    unsafe extern "system" fn first_res_cb(
        _h_mod: HModule,
        _lp_type: *const u16,
        lp_name: *mut u16,
        l_param: isize,
    ) -> i32 {
        let out = &mut *(l_param as *mut Option<usize>);
        let addr = lp_name as usize;
        if addr <= 0xFFFF {
            *out = Some(addr);
        }
        0
    }

    let wide: Vec<u16> = exe_path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let h_mod = unsafe {
        LoadLibraryExW(
            wide.as_ptr(),
            ptr::null_mut(),
            LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE,
        )
    };
    if h_mod.is_null() {
        return None;
    }
    let _guard = LibGuard(h_mod);

    let mut group_id: Option<usize> = None;
    unsafe {
        EnumResourceNamesW(
            h_mod,
            RT_GROUP_ICON,
            first_res_cb,
            &mut group_id as *mut Option<usize> as isize,
        );
    }
    let gid = group_id?;

    let grp_res = unsafe { FindResourceW(h_mod, gid as *const u16, RT_GROUP_ICON) };
    if grp_res.is_null() {
        return None;
    }
    let grp_size = unsafe { SizeofResource(h_mod, grp_res) } as usize;
    if grp_size < 6 {
        return None;
    }
    let grp_ptr = unsafe { LockResource(LoadResource(h_mod, grp_res)) };
    if grp_ptr.is_null() {
        return None;
    }
    let grp = unsafe { std::slice::from_raw_parts(grp_ptr, grp_size) };
    let count = u16::from_le_bytes([grp[4], grp[5]]) as usize;
    if grp.len() < 6 + count * 14 {
        return None;
    }

    // Pick largest resolution entry
    let mut best: Option<(u32, u8, u8, u8, u16, u16, u16)> = None;
    for i in 0..count {
        let base = 6 + i * 14;
        let w = grp[base];
        let h = grp[base + 1];
        let colors = grp[base + 2];
        let planes = u16::from_le_bytes([grp[base + 4], grp[base + 5]]);
        let bpp = u16::from_le_bytes([grp[base + 6], grp[base + 7]]);
        let icon_id = u16::from_le_bytes([grp[base + 12], grp[base + 13]]);
        let dim_w = if w == 0 { 256u32 } else { w as u32 };
        let dim_h = if h == 0 { 256u32 } else { h as u32 };
        let score = dim_w * dim_h * 32 + (bpp as u32);
        if best.as_ref().is_none_or(|b| score > b.0) {
            best = Some((score, w, h, colors, planes, bpp, icon_id));
        }
    }
    let (_, w, h, colors, planes, bpp, icon_id) = best?;

    let icon_res = unsafe { FindResourceW(h_mod, icon_id as usize as *const u16, RT_ICON) };
    if icon_res.is_null() {
        return None;
    }
    let icon_size = unsafe { SizeofResource(h_mod, icon_res) } as usize;
    if icon_size == 0 || icon_size > 2 * 1024 * 1024 {
        return None;
    }
    let icon_ptr = unsafe { LockResource(LoadResource(h_mod, icon_res)) };
    if icon_ptr.is_null() {
        return None;
    }
    let icon_bytes = unsafe { std::slice::from_raw_parts(icon_ptr, icon_size) };
    if icon_bytes.len() >= 8 && &icon_bytes[..8] == b"\x89PNG\r\n\x1a\n" {
        return Some(icon_bytes.to_vec());
    }

    // Wrap single DIB image in a valid 22-byte ICO container
    let mut ico = Vec::with_capacity(22 + icon_bytes.len());
    ico.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    ico.push(w);
    ico.push(h);
    ico.push(colors);
    ico.push(0);
    ico.extend_from_slice(&planes.to_le_bytes());
    ico.extend_from_slice(&bpp.to_le_bytes());
    ico.extend_from_slice(&(icon_bytes.len() as u32).to_le_bytes());
    ico.extend_from_slice(&22u32.to_le_bytes());
    ico.extend_from_slice(icon_bytes);
    Some(ico)
}

#[cfg(not(windows))]
fn extract_exe_icon_bytes(_exe_path: &Path) -> Option<Vec<u8>> {
    None
}

fn url_encode_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() * 2);
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn normalize_protocol_relative_url(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("//") {
        format!("https:{trimmed}")
    } else {
        trimmed.to_string()
    }
}

fn web_headers(accept: &str) -> Vec<(String, String)> {
    vec![
        ("User-Agent".into(), COVER_USER_AGENT.into()),
        ("Accept".into(), accept.into()),
    ]
}

fn download_image_bytes(url: &str, proxy_url: Option<&str>, max_bytes: usize) -> Result<Vec<u8>, CoreError> {
    let resp = send_http_request_bytes(
        &HttpRequest {
            method: "GET".into(),
            url: url.to_string(),
            headers: web_headers("image/avif,image/webp,image/png,image/jpeg,*/*"),
            body: None,
            proxy_url: proxy_url.map(|s| s.to_string()),
            timeout_secs: 15,
        },
        max_bytes,
    )?;
    if resp.status != 200 {
        return Err(CoreError::InvalidConfig(format!(
            "下载封面失败（HTTP {}）",
            resp.status
        )));
    }
    detect_image_format(&resp.bytes).ok_or_else(|| {
        CoreError::InvalidConfig("返回的封面内容不是有效图片".into())
    })?;
    Ok(resp.bytes)
}

#[derive(Debug, Clone)]
struct OnlineMeta {
    source: &'static str,
    work_id: String,
    official_title: String,
    image_url: String,
}

fn fetch_dlsite_product(workno: &str, proxy_url: Option<&str>) -> Option<OnlineMeta> {
    let upper = workno.trim().to_ascii_uppercase();
    let sites: &[&str] = if upper.starts_with("VJ") {
        &["pro", "soft"]
    } else {
        &["maniax", "home"]
    };
    for site in sites {
        let url = format!("https://www.dlsite.com/{site}/api/=/product.json?workno={upper}");
        let Ok(resp) = send_http_request(&HttpRequest {
            method: "GET".into(),
            url,
            headers: web_headers("application/json"),
            body: None,
            proxy_url: proxy_url.map(|s| s.to_string()),
            timeout_secs: 12,
        }) else {
            continue;
        };
        if resp.status != 200 || resp.body.trim().is_empty() {
            continue;
        }
        let Ok(parsed) = serde_json::from_str::<Value>(&resp.body) else {
            continue;
        };
        let obj = if let Some(arr) = parsed.as_array() {
            arr.first()
        } else if parsed.is_object() {
            Some(&parsed)
        } else {
            None
        };
        let Some(w) = obj else { continue };
        let title = w
            .get("work_name")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let img_url = w
            .get("image_main")
            .and_then(|m| m.get("url"))
            .and_then(|v| v.as_str())
            .map(normalize_protocol_relative_url)
            .filter(|s| s.starts_with("http://") || s.starts_with("https://"));
        if let Some(image_url) = img_url {
            return Some(OnlineMeta {
                source: "dlsite",
                work_id: upper,
                official_title: title,
                image_url,
            });
        }
    }
    None
}

pub fn parse_dlsite_fsr_product_ids(html: &str, limit: usize) -> Vec<String> {
    const MARKER: &str = "product_id/";
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut rest = html;
    while let Some(pos) = rest.find(MARKER) {
        let after = &rest[pos + MARKER.len()..];
        rest = after;
        if after.len() < 13 {
            continue;
        }
        let Some(html_pos) = after.find(".html") else {
            continue;
        };
        let id = &after[..html_pos];
        if id.len() >= 8 && id.len() <= 10 {
            let up = id.to_ascii_uppercase();
            let valid_prefix = up.starts_with("RJ") || up.starts_with("VJ") || up.starts_with("BJ");
            let valid_digits = up[2..].bytes().all(|b| b.is_ascii_digit());
            if valid_prefix && valid_digits && seen.insert(up.clone()) {
                out.push(up);
                if out.len() >= limit {
                    break;
                }
            }
        }
    }
    out
}

fn search_dlsite_by_title(query: &str, proxy_url: Option<&str>, limit: usize) -> Vec<OnlineMeta> {
    let encoded = url_encode_component(query);
    let mut ids = Vec::new();
    for site in ["maniax", "home"] {
        let url = format!("https://www.dlsite.com/{site}/fsr/=/language/jp/keyword/{encoded}/order/trend/");
        let Ok(resp) = send_http_request(&HttpRequest {
            method: "GET".into(),
            url,
            headers: web_headers("text/html,*/*"),
            body: None,
            proxy_url: proxy_url.map(|s| s.to_string()),
            timeout_secs: 12,
        }) else {
            continue;
        };
        if resp.status == 200 {
            for id in parse_dlsite_fsr_product_ids(&resp.body, limit) {
                if !ids.contains(&id) {
                    ids.push(id);
                }
                if ids.len() >= limit {
                    break;
                }
            }
        }
        if !ids.is_empty() {
            break;
        }
    }

    let mut out = Vec::new();
    for id in ids.into_iter().take(limit) {
        if let Some(meta) = fetch_dlsite_product(&id, proxy_url) {
            out.push(meta);
        }
    }
    out
}

fn search_vndb_by_title(query: &str, proxy_url: Option<&str>, limit: usize) -> Vec<OnlineMeta> {
    let body = json!({
        "filters": ["search", "=", query],
        "fields": "id,title,alttitle,image.url",
        "results": limit,
    })
    .to_string()
    .into_bytes();
    let Ok(resp) = send_http_request(&HttpRequest {
        method: "POST".into(),
        url: "https://api.vndb.org/kana/vn".into(),
        headers: web_headers("application/json"),
        body: Some(body),
        proxy_url: proxy_url.map(|s| s.to_string()),
        timeout_secs: 12,
    }) else {
        return Vec::new();
    };
    if resp.status != 200 {
        return Vec::new();
    }
    let Ok(v) = serde_json::from_str::<Value>(&resp.body) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(arr) = v.get("results").and_then(|x| x.as_array()) {
        for item in arr {
            let id = item
                .get("id")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let title = item
                .get("title")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let alt = item
                .get("alttitle")
                .and_then(|x| x.as_str())
                .unwrap_or("");
            let display_title = if !alt.is_empty() && query.chars().any(is_cjk) {
                alt.to_string()
            } else {
                title
            };
            let img_url = item
                .get("image")
                .and_then(|i| i.get("url"))
                .and_then(|x| x.as_str())
                .filter(|s| s.starts_with("http://") || s.starts_with("https://"))
                .map(|s| s.to_string());
            if let Some(image_url) = img_url {
                out.push(OnlineMeta {
                    source: "vndb",
                    work_id: id,
                    official_title: display_title,
                    image_url,
                });
            }
        }
    }
    out
}

fn search_steam_by_title(query: &str, proxy_url: Option<&str>, limit: usize) -> Vec<OnlineMeta> {
    let encoded = url_encode_component(query);
    let url = format!(
        "https://store.steampowered.com/api/storesearch/?term={encoded}&l=schinese&cc=CN"
    );
    let Ok(resp) = send_http_request(&HttpRequest {
        method: "GET".into(),
        url,
        headers: web_headers("application/json"),
        body: None,
        proxy_url: proxy_url.map(|s| s.to_string()),
        timeout_secs: 12,
    }) else {
        return Vec::new();
    };
    if resp.status != 200 {
        return Vec::new();
    }
    let Ok(v) = serde_json::from_str::<Value>(&resp.body) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(items) = v.get("items").and_then(|x| x.as_array()) {
        for item in items.iter().take(limit) {
            let Some(app_id) = item.get("id").and_then(|x| x.as_u64()) else {
                continue;
            };
            let name = item
                .get("name")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_string();
            let image_url = format!(
                "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{app_id}/header.jpg"
            );
            out.push(OnlineMeta {
                source: "steam",
                work_id: app_id.to_string(),
                official_title: name,
                image_url,
            });
        }
    }
    out
}

pub fn auto_fetch_cover_for_game(
    game: &GameEntry,
    allow_online: bool,
    proxy_url: Option<&str>,
) -> Result<CoverApplyResult, CoreError> {
    let work_dir = Path::new(&game.work_dir);
    let exe_path = Path::new(&game.exe_path);

    // Tier 1: Exact ID online (DLsite RJ/VJ/BJ, Steam appid)
    if allow_online {
        if let Some(workno) = extract_dlsite_workno(&game.exe_path, &game.work_dir, &game.title) {
            if let Some(meta) = fetch_dlsite_product(&workno, proxy_url) {
                if let Ok(bytes) = download_image_bytes(&meta.image_url, proxy_url, MAX_COVER_BYTES) {
                    let data_url = save_cover_bytes(&game.id, &bytes)?;
                    return Ok(CoverApplyResult {
                        game_id: game.id.clone(),
                        has_cover: true,
                        cover_source: Some("dlsite".into()),
                        data_url: Some(data_url),
                        official_title: Some(meta.official_title).filter(|s| !s.is_empty()),
                    });
                }
            }
        }
        if work_dir.is_dir() {
            if let Some(app_id) = extract_steam_appid(work_dir) {
                let url = format!(
                    "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{app_id}/header.jpg"
                );
                if let Ok(bytes) = download_image_bytes(&url, proxy_url, MAX_COVER_BYTES) {
                    let data_url = save_cover_bytes(&game.id, &bytes)?;
                    return Ok(CoverApplyResult {
                        game_id: game.id.clone(),
                        has_cover: true,
                        cover_source: Some("steam".into()),
                        data_url: Some(data_url),
                        official_title: None,
                    });
                }
            }
        }
    }

    // Tier 2: Local explicit cover or engine title screen
    if work_dir.is_dir() {
        for (_, p) in find_folder_explicit_covers(work_dir) {
            if let Some(bytes) = read_image_file_if_valid(&p) {
                let data_url = save_cover_bytes(&game.id, &bytes)?;
                return Ok(CoverApplyResult {
                    game_id: game.id.clone(),
                    has_cover: true,
                    cover_source: Some("local_title".into()),
                    data_url: Some(data_url),
                    official_title: None,
                });
            }
        }
        if let Some((_, bytes)) = extract_local_engine_title_image(game) {
            let data_url = save_cover_bytes(&game.id, &bytes)?;
            return Ok(CoverApplyResult {
                game_id: game.id.clone(),
                has_cover: true,
                cover_source: Some("local_title".into()),
                data_url: Some(data_url),
                official_title: None,
            });
        }
    }

    // Tier 3: High-confidence online title search
    if allow_online {
        let cleaned = clean_title_for_search(&game.title);
        if !cleaned.is_empty() {
            for meta in search_dlsite_by_title(&cleaned, proxy_url, 3)
                .into_iter()
                .chain(search_vndb_by_title(&cleaned, proxy_url, 3))
                .chain(search_steam_by_title(&cleaned, proxy_url, 3))
            {
                if is_high_confidence_title_match(&cleaned, &meta.official_title) {
                    if let Ok(bytes) =
                        download_image_bytes(&meta.image_url, proxy_url, MAX_COVER_BYTES)
                    {
                        let data_url = save_cover_bytes(&game.id, &bytes)?;
                        return Ok(CoverApplyResult {
                            game_id: game.id.clone(),
                            has_cover: true,
                            cover_source: Some(meta.source.to_string()),
                            data_url: Some(data_url),
                            official_title: Some(meta.official_title).filter(|s| !s.is_empty()),
                        });
                    }
                }
            }
        }
    }

    // Tier 4: Local EXE icon fallback
    if exe_path.is_file() {
        if let Some(icon_bytes) = extract_exe_icon_bytes(exe_path) {
            if let Ok(data_url) = save_cover_bytes(&game.id, &icon_bytes) {
                return Ok(CoverApplyResult {
                    game_id: game.id.clone(),
                    has_cover: true,
                    cover_source: Some("exe_icon".into()),
                    data_url: Some(data_url),
                    official_title: None,
                });
            }
        }
    }

    Ok(CoverApplyResult {
        game_id: game.id.clone(),
        has_cover: false,
        cover_source: None,
        data_url: None,
        official_title: None,
    })
}

pub fn search_cover_candidates(
    game: &GameEntry,
    query: &str,
    allow_online: bool,
    proxy_url: Option<&str>,
) -> Vec<CoverCandidate> {
    let mut out = Vec::new();
    let trimmed_query = query.trim();
    let effective_query = if trimmed_query.is_empty() {
        clean_title_for_search(&game.title)
    } else {
        clean_title_for_search(trimmed_query)
    };

    // 1. Online candidates (if allowed)
    if allow_online {
        let mut online_metas = Vec::new();
        let mut seen_urls = HashSet::new();

        if let Some(workno) = find_dlsite_workno_in_str(trimmed_query)
            .or_else(|| extract_dlsite_workno(&game.exe_path, &game.work_dir, &game.title))
        {
            if let Some(meta) = fetch_dlsite_product(&workno, proxy_url) {
                if seen_urls.insert(meta.image_url.clone()) {
                    online_metas.push(meta);
                }
            }
        }

        let work_dir = Path::new(&game.work_dir);
        if work_dir.is_dir() {
            if let Some(app_id) = extract_steam_appid(work_dir) {
                let image_url = format!(
                    "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/{app_id}/header.jpg"
                );
                if seen_urls.insert(image_url.clone()) {
                    online_metas.push(OnlineMeta {
                        source: "steam",
                        work_id: app_id.to_string(),
                        official_title: game.title.clone(),
                        image_url,
                    });
                }
            }
        }

        if !effective_query.is_empty() {
            for meta in search_dlsite_by_title(&effective_query, proxy_url, 4)
                .into_iter()
                .chain(search_vndb_by_title(&effective_query, proxy_url, 3))
                .chain(search_steam_by_title(&effective_query, proxy_url, 3))
            {
                if seen_urls.insert(meta.image_url.clone()) {
                    online_metas.push(meta);
                }
                if online_metas.len() >= MAX_ONLINE_CANDIDATES {
                    break;
                }
            }
        }

        for (idx, meta) in online_metas.into_iter().take(MAX_ONLINE_CANDIDATES).enumerate() {
            let preview_data_url = download_image_bytes(&meta.image_url, proxy_url, MAX_PREVIEW_BYTES)
                .ok()
                .and_then(|b| bytes_to_data_url(&b));
            out.push(CoverCandidate {
                id: format!("online-{}-{idx}", meta.source),
                source: meta.source.to_string(),
                label: if meta.official_title.is_empty() {
                    meta.work_id.clone()
                } else {
                    meta.official_title.clone()
                },
                official_title: Some(meta.official_title).filter(|s| !s.is_empty()),
                work_id: Some(meta.work_id).filter(|s| !s.is_empty()),
                image_url: Some(meta.image_url),
                local_path: None,
                preview_data_url,
            });
        }
    }

    // 2. Local candidates (explicit folder covers, engine title screen, exe icon)
    let work_dir = Path::new(&game.work_dir);
    if work_dir.is_dir() {
        for (idx, (label, p)) in find_folder_explicit_covers(work_dir)
            .into_iter()
            .take(3)
            .enumerate()
        {
            if let Some(bytes) = read_image_file_if_valid(&p) {
                out.push(CoverCandidate {
                    id: format!("local-file-{idx}"),
                    source: "local_title".into(),
                    label,
                    official_title: None,
                    work_id: None,
                    image_url: None,
                    local_path: Some(p.to_string_lossy().to_string()),
                    preview_data_url: bytes_to_data_url(&bytes),
                });
            }
        }
        if let Some((label, bytes)) = extract_local_engine_title_image(game) {
            out.push(CoverCandidate {
                id: "local-engine-title".into(),
                source: "local_title".into(),
                label,
                official_title: None,
                work_id: None,
                image_url: None,
                local_path: Some("__ENGINE_TITLE__".into()),
                preview_data_url: bytes_to_data_url(&bytes),
            });
        }
    }

    let exe_path = Path::new(&game.exe_path);
    if exe_path.is_file() {
        if let Some(icon_bytes) = extract_exe_icon_bytes(exe_path) {
            out.push(CoverCandidate {
                id: "local-exe-icon".into(),
                source: "exe_icon".into(),
                label: "EXE Icon".into(),
                official_title: None,
                work_id: None,
                image_url: None,
                local_path: Some("__EXE_ICON__".into()),
                preview_data_url: bytes_to_data_url(&icon_bytes),
            });
        }
    }

    out
}

pub fn apply_cover_from_candidate(
    game: &GameEntry,
    source: &str,
    image_url: Option<&str>,
    local_path: Option<&str>,
    proxy_url: Option<&str>,
    official_title: Option<String>,
) -> Result<CoverApplyResult, CoreError> {
    let bytes = if let Some(lp) = local_path.filter(|s| !s.trim().is_empty()) {
        if lp == "__ENGINE_TITLE__" {
            extract_local_engine_title_image(game)
                .map(|(_, b)| b)
                .ok_or_else(|| CoreError::InvalidConfig("未能提取本地标题画面".into()))?
        } else if lp == "__EXE_ICON__" {
            extract_exe_icon_bytes(Path::new(&game.exe_path))
                .ok_or_else(|| CoreError::InvalidConfig("未能提取游戏主程序图标".into()))?
        } else {
            read_image_file_if_valid(Path::new(lp))
                .ok_or_else(|| CoreError::InvalidConfig(format!("无法读取图片文件：{lp}")))?
        }
    } else if let Some(url) = image_url.filter(|s| !s.trim().is_empty()) {
        download_image_bytes(url, proxy_url, MAX_COVER_BYTES)?
    } else {
        return Err(CoreError::InvalidConfig("缺少封面图片来源".into()));
    };

    let data_url = save_cover_bytes(&game.id, &bytes)?;
    Ok(CoverApplyResult {
        game_id: game.id.clone(),
        has_cover: true,
        cover_source: Some(source.to_string()),
        data_url: Some(data_url),
        official_title: official_title.filter(|s| !s.trim().is_empty()),
    })
}

pub fn apply_cover_from_file(game_id: &str, file_path: &Path) -> Result<CoverApplyResult, CoreError> {
    let bytes = read_image_file_if_valid(file_path)
        .ok_or_else(|| CoreError::InvalidConfig("所选图片无效、为空或超过 12 MB".into()))?;
    let data_url = save_cover_bytes(game_id, &bytes)?;
    Ok(CoverApplyResult {
        game_id: game_id.to_string(),
        has_cover: true,
        cover_source: Some("manual".into()),
        data_url: Some(data_url),
        official_title: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_dlsite_workno_and_steam_appid() {
        assert_eq!(
            extract_dlsite_workno(
                "D:\\Games\\Game-RJ01732771\\Game.exe",
                "D:\\Games\\Game-RJ01732771",
                "Demo"
            ),
            Some("RJ01732771".into())
        );
        assert_eq!(
            find_dlsite_workno_in_str("pack_vj123456_ver1"),
            Some("VJ123456".into())
        );
        assert_eq!(find_dlsite_workno_in_str("ABCRJ12345678"), None);

        let dir = std::env::temp_dir().join(format!("okm_steam_{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("steam_appid.txt"), "413150\n").unwrap();
        assert_eq!(extract_steam_appid(&dir), Some(413150));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clean_title_and_high_confidence_matching() {
        assert_eq!(clean_title_for_search("藍華絢濫(Ver1.00)"), "藍華絢濫");
        assert_eq!(
            clean_title_for_search("[汉化] Game-RJ01732771 こ、こんにちは v1.2 -pc"),
            "こ、こんにちは"
        );
        assert!(is_high_confidence_title_match("藍華絢濫", "藍華絢濫"));
        assert!(is_high_confidence_title_match(
            "Imperial Chronicles",
            "Imperial Chronicles: Old Road"
        ));
        assert!(!is_high_confidence_title_match("ab", "ab"));
        assert!(!is_high_confidence_title_match("藍華絢濫", "まったく別の作品"));
    }

    #[test]
    fn detect_image_format_and_rpgmvp_decryption() {
        let key_hex = "00112233445566778899aabbccddeeff";
        let key = hex::decode(key_hex).unwrap();
        let plain_png = [
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R', 0xAA, 0xBB, 0xCC,
        ];
        let mut enc = b"RPGMV\0\0\0\0\x03\x01\0\0\0\0\0".to_vec();
        for i in 0..16 {
            enc.push(plain_png[i] ^ key[i]);
        }
        enc.extend_from_slice(&plain_png[16..]);
        let dec = decrypt_rpgmvp(&enc, key_hex).unwrap();
        assert_eq!(dec, plain_png);
        assert_eq!(detect_image_format(&dec), Some(("png", "image/png")));
    }

    #[test]
    fn dlsite_fsr_html_extracts_only_product_ids_not_bucket_dirs() {
        let html = r#"
            <img src="//img.dlsite.jp/modpub/images2/work/doujin/RJ01646000/RJ01645156_img_main.jpg">
            <a href="https://www.dlsite.com/maniax/work/=/product_id/RJ01645156.html">藍華絢濫</a>
            <a href="https://www.dlsite.com/maniax/work/=/product_id/RJ01645156.html">Duplicate</a>
            <a href="https://www.dlsite.com/pro/work/=/product_id/VJ00123456.html">Other</a>
        "#;
        let ids = parse_dlsite_fsr_product_ids(html, 5);
        assert_eq!(ids, vec!["RJ01645156", "VJ00123456"]);
    }

    #[test]
    fn save_read_and_delete_cached_cover_roundtrip() {
        let gid = format!("test_cover_{}", uuid::Uuid::new_v4().simple());
        let png = [
            0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R',
        ];
        let url = save_cover_bytes(&gid, &png).unwrap();
        assert!(url.starts_with("data:image/png;base64,"));
        assert!(find_cached_cover(&gid).is_some());
        assert_eq!(read_cached_cover_data_url(&gid), Some(url));
        assert!(delete_cached_cover(&gid));
        assert!(find_cached_cover(&gid).is_none());
    }
}
