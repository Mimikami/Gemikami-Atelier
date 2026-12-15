use crate::translation::{
    collect_files_recursive, extract_js_string_literals, extract_quoted_attr,
    is_translatable_text, push_extracted,
};
use serde_json::Value;
use std::collections::HashSet;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use super::common::*;

fn extract_tyrano_tag_attrs(
    tag_inner: &str,
    fname: &str,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) {
    let trimmed = tag_inner.trim();
    let tag_name = trimmed
        .split(|c: char| c.is_whitespace() || c == ']')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some(txt) = extract_quoted_attr(trimmed, "text") {
        if !txt.trim_start().starts_with('&') && is_translatable_text(&txt) {
            let kind = if tag_name == "ptext" {
                "ptext"
            } else if tag_name == "button" {
                "button"
            } else {
                "glink"
            };
            push_extracted(out, seen, &txt, &format!("{fname} {kind}"));
        }
    }
    if tag_name == "chara_ptext" {
        if let Some(name) = extract_quoted_attr(trimmed, "name") {
            if !name.trim_start().starts_with('&') && is_translatable_text(&name) {
                push_extracted(out, seen, &name, &format!("{fname} speaker"));
            }
        }
    } else if tag_name == "chara_new" {
        if let Some(jname) = extract_quoted_attr(trimmed, "jname") {
            if is_translatable_text(&jname) {
                push_extracted(out, seen, &jname, &format!("{fname} chara"));
            }
        }
    } else if tag_name == "title" {
        if let Some(name) = extract_quoted_attr(trimmed, "name") {
            if is_translatable_text(&name) {
                push_extracted(out, seen, &name, &format!("{fname} title"));
            }
        }
    }
}

fn extract_tyrano_ks_str(
    raw: &str,
    fname: &str,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) {
    let mut in_iscript = false;
    let mut in_html = false;
    let mut in_block_comment = false;

    for line in raw.lines() {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if in_block_comment {
            if let Some(end) = t.find("*/") {
                in_block_comment = false;
                let rest = t[end + 2..].trim();
                if rest.is_empty() {
                    continue;
                }
            } else {
                continue;
            }
        }
        if t.starts_with("/*") {
            if !t.contains("*/") {
                in_block_comment = true;
            }
            continue;
        }
        let low = t.to_ascii_lowercase();
        if in_iscript {
            if low.starts_with("[endscript") || low.starts_with("@endscript") || low.contains("[endscript]") {
                in_iscript = false;
            }
            continue;
        }
        if in_html {
            if low.starts_with("[endhtml") || low.starts_with("@endhtml") || low.contains("[endhtml]") {
                in_html = false;
            }
            continue;
        }
        if low.starts_with("[iscript") || low.starts_with("@iscript") {
            if !low.contains("[endscript]") {
                in_iscript = true;
            }
            continue;
        }
        if low.starts_with("[html") || low.starts_with("@html") {
            if !low.contains("[endhtml]") {
                in_html = true;
            }
            continue;
        }
        if t.starts_with(';') || t.starts_with('*') {
            continue;
        }
        if let Some(after_hash) = t.strip_prefix('#') {
            let sp = after_hash.trim();
            if !sp.is_empty() && !sp.starts_with('&') && is_translatable_text(sp) {
                push_extracted(out, seen, sp, &format!("{fname} speaker"));
            }
            continue;
        }
        if t.starts_with('@') {
            extract_tyrano_tag_attrs(&t[1..], fname, out, seen);
            continue;
        }

        // Split line into inline `[tag ...]` blocks and plain dialogue text segments
        // so extracted segments match Tyrano runtime `tags.text` (`pm.val`) 1:1.
        // Quote-aware scanning avoids breaking on `]` inside attribute values like `x="&tf.arr[0]"`.
        let mut pos = 0usize;
        while pos < t.len() {
            if let Some(rel_lb) = t[pos..].find('[') {
                let seg = t[pos..pos + rel_lb].trim();
                if !seg.is_empty()
                    && !seg.starts_with('&')
                    && !is_tyrano_attr_leak(seg)
                    && is_translatable_text(seg)
                {
                    push_extracted(out, seen, seg, fname);
                }
                let tag_start = pos + rel_lb + 1;
                if let Some(rb) = find_tyrano_tag_end(t, tag_start) {
                    let inner = &t[tag_start..rb];
                    extract_tyrano_tag_attrs(inner, fname, out, seen);
                    pos = rb + 1;
                } else {
                    break;
                }
            } else {
                let seg = t[pos..].trim();
                if !seg.is_empty()
                    && !seg.starts_with('&')
                    && !is_tyrano_attr_leak(seg)
                    && is_translatable_text(seg)
                {
                    push_extracted(out, seen, seg, fname);
                }
                break;
            }
        }
    }
}

fn find_tyrano_tag_end(s: &str, start: usize) -> Option<usize> {
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    for (rel_idx, ch) in s[start..].char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if let Some(q) = in_quote {
            if ch == '\\' {
                escaped = true;
            } else if ch == q {
                in_quote = None;
            }
            continue;
        }
        if ch == '"' || ch == '\'' {
            in_quote = Some(ch);
        } else if ch == ']' {
            return Some(start + rel_idx);
        }
    }
    None
}

fn is_tyrano_attr_leak(seg: &str) -> bool {
    let t = seg.trim();
    t.contains("exp=\"")
        || t.contains("storage=\"")
        || t.contains("target=\"")
        || t.contains("folder=\"")
        || t.contains("preexp=\"")
        || t.contains("x=\"&")
        || t.contains("y=\"&")
        || t.contains("&tf.")
        || t.contains("&sf.")
        || t.contains("&mp.")
        || (t.starts_with('"') && t.contains("=\""))
}

fn walk_asar_node(
    node: &Value,
    prefix: &str,
    f: &mut File,
    data_start: u64,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) {
    if out.len() >= MAX_TOTAL_ITEMS {
        return;
    }
    if let Some(files) = node.get("files").and_then(|v| v.as_object()) {
        for (name, child) in files {
            let next_path = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            walk_asar_node(child, &next_path, f, data_start, out, seen);
        }
        return;
    }
    let Some(size) = node.get("size").and_then(|v| v.as_u64()) else {
        return;
    };
    let Some(offset_str) = node.get("offset").and_then(|v| v.as_str()) else {
        return;
    };
    let Ok(rel_off) = offset_str.parse::<u64>() else {
        return;
    };
    if size == 0 || size as usize > MAX_ENTRY_BYTES {
        return;
    }
    let low = prefix.to_ascii_lowercase();
    let is_ks = (low.contains("scenario/") || low.starts_with("data/")) && low.ends_with(".ks");
    let is_js = low.contains("data/others/")
        && low.ends_with(".js")
        && !low.ends_with(".builder.js")
        && !low.ends_with(".min.js");
    if !is_ks && !is_js {
        return;
    }
    if f.seek(SeekFrom::Start(data_start + rel_off)).is_err() {
        return;
    }
    let mut buf = vec![0u8; size as usize];
    if f.read_exact(&mut buf).is_err() {
        return;
    }
    let txt = decode_bytes_smart(&buf);
    if is_ks {
        extract_tyrano_ks_str(&txt, prefix, out, seen);
    } else {
        extract_js_string_literals(&txt, &format!("TyranoJS:{prefix}"), out, seen);
    }
}

pub(super) fn extract_asar_archive(
    asar_path: &Path,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) {
    let Ok(mut f) = File::open(asar_path) else {
        return;
    };
    let mut hdr = [0u8; 16];
    if f.read_exact(&mut hdr).is_err() {
        return;
    }
    // Electron ASAR pickle header: [4, header_size, header_size-4, str_len]
    let header_size = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]) as usize;
    let json_len = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]) as usize;
    if json_len == 0 || json_len > MAX_ENTRY_BYTES || header_size < json_len {
        return;
    }
    let mut json_buf = vec![0u8; json_len];
    if f.read_exact(&mut json_buf).is_err() {
        return;
    }
    let Ok(root_val) = serde_json::from_slice::<Value>(&json_buf) else {
        return;
    };
    let data_start = 8u64 + header_size as u64;
    walk_asar_node(&root_val, "", &mut f, data_start, out, seen);
}

pub fn extract_tyrano_deep(game_dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    for cand in [
        game_dir.join("data").join("scenario"),
        game_dir
            .join("resources")
            .join("app")
            .join("data")
            .join("scenario"),
    ] {
        if cand.is_dir() {
            collect_files_recursive(&cand, "ks", &mut files, None);
        }
    }
    files.sort();
    let unpacked_ks_count = files.len();
    for file in files {
        let fname = file
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("scenario.ks")
            .to_string();
        if let Some(raw) = read_text_smart(&file) {
            extract_tyrano_ks_str(&raw, &fname, &mut out, &mut seen);
        }
    }

    let mut js_files = Vec::new();
    for cand in [
        game_dir.join("data").join("others"),
        game_dir
            .join("resources")
            .join("app")
            .join("data")
            .join("others"),
    ] {
        if cand.is_dir() {
            collect_files_recursive(&cand, "js", &mut js_files, None);
        }
    }
    js_files.sort();
    for jf in js_files.into_iter().take(150) {
        let fname = jf.file_name().and_then(|s| s.to_str()).unwrap_or("other.js");
        let low = fname.to_ascii_lowercase();
        if low.ends_with(".builder.js") || low.ends_with(".min.js") {
            continue;
        }
        if let Some(src) = read_text_smart(&jf) {
            extract_js_string_literals(&src, &format!("TyranoJS:{fname}"), &mut out, &mut seen);
        }
    }

    if unpacked_ks_count == 0 {
        let asar = game_dir.join("resources").join("app.asar");
        if asar.is_file() {
            extract_asar_archive(&asar, &mut out, &mut seen);
        }
    }

    out
}