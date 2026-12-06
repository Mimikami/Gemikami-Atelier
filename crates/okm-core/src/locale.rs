use okm_protocol::{EngineId, LocaleMode};
use serde_json::Value;
use std::fs;
use std::path::Path;

/// Returns true if the string contains Japanese Hiragana or Katakana.
pub fn has_kana(s: &str) -> bool {
    s.chars().any(|c| {
        let u = c as u32;
        (0x3040..=0x309F).contains(&u) // Hiragana
            || (0x30A0..=0x30FF).contains(&u) // Katakana
            || (0xFF65..=0xFF9F).contains(&u) // Half-width Katakana
    })
}

/// Heuristic check for Shift-JIS (CP932) encoded Japanese kana byte sequences in raw bytes.
fn has_shift_jis_kana(bytes: &[u8]) -> bool {
    let mut i = 0;
    while i + 1 < bytes.len() {
        let b1 = bytes[i];
        let b2 = bytes[i + 1];
        // Hiragana in Shift-JIS: 0x82 0x9F..=0xF1
        if b1 == 0x82 && (0x9F..=0xF1).contains(&b2) {
            return true;
        }
        // Katakana in Shift-JIS: 0x83 0x40..=0x96
        if b1 == 0x83 && (0x40..=0x96).contains(&b2) {
            return true;
        }
        // NEC special characters in Shift-JIS (e.g., Ⅱ = 0x87 0x55)
        if b1 == 0x87 && (0x40..=0x9C).contains(&b2) {
            return true;
        }
        if (0x81..=0x9F).contains(&b1) || (0xE0..=0xFC).contains(&b1) {
            i += 2;
        } else {
            i += 1;
        }
    }
    false
}

/// Heuristic check for UTF-16LE encoded Japanese kana code units.
fn has_utf16le_kana(bytes: &[u8]) -> bool {
    let start = if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
        2
    } else {
        0
    };
    let mut i = start;
    while i + 1 < bytes.len() {
        let u = u16::from_le_bytes([bytes[i], bytes[i + 1]]) as u32;
        if (0x3040..=0x309F).contains(&u)
            || (0x30A0..=0x30FF).contains(&u)
            || (0xFF65..=0xFF9F).contains(&u)
        {
            return true;
        }
        i += 2;
    }
    false
}

fn bytes_have_jp_kana(bytes: &[u8]) -> bool {
    if let Ok(text) = std::str::from_utf8(bytes) {
        if has_kana(text) {
            return true;
        }
    }
    has_utf16le_kana(bytes) || has_shift_jis_kana(bytes)
}

/// Detects whether a game appears to be an original Japanese-locale game.
pub fn is_japanese_game(work_dir: &Path, title: &str, engine_id: EngineId) -> bool {
    if engine_id == EngineId::RmMvmz {
        for rel in ["www/data/System.json", "data/System.json"] {
            let p = work_dir.join(rel);
            if let Ok(raw) = fs::read_to_string(&p) {
                if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                    let loc = v.get("locale").and_then(|x| x.as_str()).unwrap_or("");
                    if loc.to_ascii_lowercase().starts_with("ja") {
                        return true;
                    }
                    let sys_title = v.get("gameTitle").and_then(|x| x.as_str()).unwrap_or("");
                    if has_kana(sys_title) {
                        return true;
                    }
                    if loc.to_ascii_lowercase().starts_with("zh")
                        || loc.to_ascii_lowercase().starts_with("en")
                    {
                        return false;
                    }
                }
            }
        }
    }

    if engine_id == EngineId::RmRgss {
        let ini_path = work_dir.join("Game.ini");
        if let Ok(bytes) = fs::read(&ini_path) {
            if bytes_have_jp_kana(&bytes) {
                return true;
            }
        }
    }

    if engine_id == EngineId::Krkr {
        for rel in [
            "Config.tjs",
            "data/Config.tjs",
            "data/startup.tjs",
            "data/system/Config.tjs",
        ] {
            if let Ok(bytes) = fs::read(work_dir.join(rel)) {
                if bytes_have_jp_kana(&bytes) {
                    return true;
                }
            }
        }
        if let Ok(entries) = fs::read_dir(work_dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.extension().and_then(|s| s.to_str()).map(|e| e.eq_ignore_ascii_case("cf")).unwrap_or(false) {
                    if let Ok(bytes) = fs::read(&p) {
                        if bytes_have_jp_kana(&bytes) {
                            return true;
                        }
                    }
                }
            }
        }
    }

    if engine_id == EngineId::SrpgStudio {
        if let Ok(bytes) = fs::read(work_dir.join("game.ini")) {
            if bytes_have_jp_kana(&bytes) {
                return true;
            }
        }
        for sub in ["Script", "Plugin"] {
            if let Ok(entries) = fs::read_dir(work_dir.join(sub)) {
                for entry in entries.flatten() {
                    if let Some(name) = entry.file_name().to_str() {
                        if has_kana(name) {
                            return true;
                        }
                    }
                }
            }
        }
    }

    if has_kana(title) {
        return true;
    }

    if let Some(dir_name) = work_dir.file_name().and_then(|s| s.to_str()) {
        if has_kana(dir_name) {
            return true;
        }
    }

    if let Ok(entries) = fs::read_dir(work_dir) {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str() {
                if has_kana(name) {
                    return true;
                }
            }
        }
    }

    false
}

pub fn should_enable_jp_locale(
    mode: LocaleMode,
    work_dir: &Path,
    title: &str,
    engine_id: EngineId,
) -> bool {
    match mode {
        LocaleMode::ForceJa => true,
        LocaleMode::Off => false,
        LocaleMode::Auto => is_japanese_game(work_dir, title, engine_id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    struct TempDir(std::path::PathBuf);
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
    fn detects_jp_mvmz_and_non_jp_games_under_auto() {
        let dir = TempDir::new("locale_auto");
        let jp_dir = dir.0.join("jp_game");
        fs::create_dir_all(jp_dir.join("data")).unwrap();
        fs::write(
            jp_dir.join("data/System.json"),
            r#"{"locale":"ja_JP","gameTitle":"お兄ちゃん農園"}"#,
        )
        .unwrap();

        assert!(should_enable_jp_locale(
            LocaleMode::Auto,
            &jp_dir,
            "Game",
            EngineId::RmMvmz
        ));

        let zh_dir = dir.0.join("zh_game");
        fs::create_dir_all(zh_dir.join("data")).unwrap();
        fs::write(
            zh_dir.join("data/System.json"),
            r#"{"locale":"zh_CN","gameTitle":"我的游戏"}"#,
        )
        .unwrap();

        assert!(!should_enable_jp_locale(
            LocaleMode::Auto,
            &zh_dir,
            "我的游戏",
            EngineId::RmMvmz
        ));
        assert!(should_enable_jp_locale(
            LocaleMode::ForceJa,
            &zh_dir,
            "我的游戏",
            EngineId::RmMvmz
        ));
        assert!(!should_enable_jp_locale(
            LocaleMode::Off,
            &jp_dir,
            "お兄ちゃん農園",
            EngineId::RmMvmz
        ));
    }

    #[test]
    fn detects_shift_jis_rgss_game_ini() {
        let dir = TempDir::new("locale_rgss");
        // Shift-JIS bytes for "あいう" (0x82 0xA0 0x82 0xA2 0x82 0xA4)
        let mut ini = b"[Game]\r\nTitle=".to_vec();
        ini.extend_from_slice(&[0x82, 0xA0, 0x82, 0xA2, 0x82, 0xA4]);
        ini.extend_from_slice(b"\r\n");
        fs::write(dir.0.join("Game.ini"), ini).unwrap();

        assert!(should_enable_jp_locale(
            LocaleMode::Auto,
            &dir.0,
            "Game",
            EngineId::RmRgss
        ));
    }

    #[test]
    fn detects_krkr_utf16le_and_srpg_shift_jis() {
        let krkr_dir = TempDir::new("locale_krkr");
        fs::create_dir_all(krkr_dir.0.join("data")).unwrap();
        let mut utf16 = vec![0xFFu8, 0xFEu8];
        for ch in ";title = \"あいうえお\";".encode_utf16() {
            utf16.extend_from_slice(&ch.to_le_bytes());
        }
        fs::write(krkr_dir.0.join("data/Config.tjs"), utf16).unwrap();
        assert!(should_enable_jp_locale(
            LocaleMode::Auto,
            &krkr_dir.0,
            "Game",
            EngineId::Krkr
        ));

        let srpg_dir = TempDir::new("locale_srpg");
        let mut ini = b"[Game]\r\nTitle=".to_vec();
        ini.extend_from_slice(&[0x82, 0xA0, 0x82, 0xA2]);
        fs::write(srpg_dir.0.join("game.ini"), ini).unwrap();
        assert!(should_enable_jp_locale(
            LocaleMode::Auto,
            &srpg_dir.0,
            "Game",
            EngineId::SrpgStudio
        ));
    }
}
