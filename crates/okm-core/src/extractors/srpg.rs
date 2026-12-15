use crate::translation::{
    collect_files_recursive, extract_js_string_literals, is_safe_code_string, push_extracted,
};
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use super::common::*;

fn is_plausible_srpg_text(s: &str) -> bool {
    let tr = s.trim();
    if tr.is_empty() || !is_clean_text_str(tr) || !is_safe_code_string(tr) {
        return false;
    }
    for ch in tr.chars() {
        let cp = ch as u32;
        if (0x3400..=0x4DBF).contains(&cp)
            || (0xE000..=0xF8FF).contains(&cp)
            || (0xFFF0..=0xFFFF).contains(&cp)
        {
            return false;
        }
    }
    let has_kana_or_jp_punc = tr.chars().any(|c| {
        matches!(
            c as u32,
            0x3000..=0x30FF | 0xFF01..=0xFF5E | 0xFF61..=0xFF9F
        )
    });
    if !has_kana_or_jp_punc {
        let non_cjk_ascii = tr
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || c.is_ascii_punctuation())
            .count();
        let cjk_count = tr
            .chars()
            .filter(|c| (0x4E00..=0x9FFF).contains(&(*c as u32)))
            .count();
        if cjk_count > 0 && non_cjk_ascii > 0 && tr.chars().count() <= 4 {
            return false;
        }
    }
    true
}

pub(super) fn scan_srpg_dts_strings(
    bytes: &[u8],
    ctx: &str,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) {
    let mut i = 0usize;
    while i + 8 <= bytes.len() && out.len() < 20_000 {
        // Strict SRPG Studio string framing: [u32 LE byte_len][UTF-16LE chars][0x0000]
        if bytes[i + 2] == 0 && bytes[i + 3] == 0 {
            let byte_len =
                u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]) as usize;
            if (4..=8192).contains(&byte_len)
                && byte_len % 2 == 0
                && i + 4 + byte_len <= bytes.len()
                && bytes[i + 4 + byte_len - 2] == 0
                && bytes[i + 4 + byte_len - 1] == 0
            {
                let payload = &bytes[i + 4..i + 4 + byte_len - 2];
                let mut units = Vec::with_capacity(payload.len() / 2);
                let mut all_valid = true;
                for chunk in payload.chunks_exact(2) {
                    let u = u16::from_le_bytes([chunk[0], chunk[1]]);
                    let valid = (0x20..=0x7E).contains(&u)
                        || u == 0x0A
                        || u == 0x0D
                        || u == 0x09
                        || (0x00A0..=0x00FF).contains(&u)
                        || (0x2000..=0x26FF).contains(&u)
                        || (0x3000..=0x30FF).contains(&u)
                        || (0x4E00..=0x9FFF).contains(&u)
                        || (0xFF00..=0xFFEF).contains(&u);
                    if !valid {
                        all_valid = false;
                        break;
                    }
                    units.push(u);
                }
                if all_valid && !units.is_empty() {
                    if let Ok(s) = String::from_utf16(&units) {
                        if is_plausible_srpg_text(&s) {
                            push_extracted(out, seen, s.trim(), ctx);
                        }
                    }
                    i += 4 + byte_len;
                    continue;
                }
            }
        }
        i += 1;
    }
}

pub fn is_srpg_dts_encrypted(game_dir: &Path) -> bool {
    let dts = game_dir.join("data.dts");
    let Ok(mut f) = File::open(&dts) else {
        return false;
    };
    let mut header = [0u8; 8];
    if f.read_exact(&mut header).is_err() {
        return false;
    }
    &header[0..4] == b"SDTS" && u32::from_le_bytes([header[4], header[5], header[6], header[7]]) != 0
}

pub fn extract_srpg_static(game_dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for folder in ["Plugin", "Script"] {
        let dir = game_dir.join(folder);
        if dir.is_dir() {
            let mut js_files = Vec::new();
            collect_files_recursive(&dir, "js", &mut js_files, None);
            js_files.sort();
            for jf in js_files.into_iter().take(250) {
                let fname = jf
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("plugin.js")
                    .to_string();
                if let Some(src) = read_text_smart(&jf) {
                    extract_js_string_literals(
                        &src,
                        &format!("SRPG{folder}:{fname}"),
                        &mut out,
                        &mut seen,
                    );
                }
            }
        }
    }

    let dts = game_dir.join("data.dts");
    if dts.is_file() && !is_srpg_dts_encrypted(game_dir) {
        if let Ok(f) = File::open(&dts) {
            let mut buf = Vec::new();
            let _ = f.take(128 * 1024 * 1024).read_to_end(&mut buf);
            scan_srpg_dts_strings(&buf, "SRPG.dts", &mut out, &mut seen);
        }
    }

    out
}