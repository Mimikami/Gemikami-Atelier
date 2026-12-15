use crate::translation::{
    collect_files_recursive, extract_js_string_literals, extract_quoted_attr, has_cjk_or_kana,
    is_safe_code_string, is_translatable_text, push_extracted, strip_tyrano_inline_tags,
};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use super::common::*;

const XP3_MAGIC: &[u8; 11] = b"XP3\r\n \n\x1a\x8bg\x01";

fn extract_krkr_ks_str(
    raw: &str,
    fname: &str,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) {
    for line in raw.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with(';') || t.starts_with('*') {
            continue;
        }
        if t.starts_with('@') || t.starts_with('[') {
            if let Some(ch_txt) = extract_quoted_attr(t, "text") {
                if is_clean_text_str(&ch_txt) && is_safe_code_string(&ch_txt) {
                    push_extracted(out, seen, &ch_txt, fname);
                }
            }
            if let Some(jname) = extract_quoted_attr(t, "jname") {
                if is_clean_text_str(&jname) && is_safe_code_string(&jname) {
                    push_extracted(out, seen, &jname, fname);
                }
            }
        }
        if t.starts_with('@') || (t.starts_with('[') && t.ends_with(']')) {
            continue;
        }
        let plain_owned = strip_tyrano_inline_tags(t);
        let plain = plain_owned.trim();
        if !plain.is_empty()
            && is_clean_text_str(plain)
            && has_cjk_or_kana(plain)
            && is_translatable_text(plain)
        {
            push_extracted(out, seen, plain, fname);
        }
    }
}


fn find_xp3_magic_offset(path: &Path) -> Option<u64> {
    let mut f = File::open(path).ok()?;
    let mut head = [0u8; 11];
    if f.read_exact(&mut head).is_ok() && &head == XP3_MAGIC {
        return Some(0);
    }
    const MAX_SCAN: usize = 16 * 1024 * 1024;
    const CHUNK: usize = 64 * 1024;
    let mut scanned = 0usize;
    let mut carry: Vec<u8> = Vec::new();
    if f.seek(SeekFrom::Start(0)).is_err() {
        return None;
    }
    let mut buf = vec![0u8; CHUNK];
    while scanned < MAX_SCAN {
        let Ok(n) = f.read(&mut buf) else { break };
        if n == 0 {
            break;
        }
        let carry_len = carry.len();
        let mut window = carry;
        window.extend_from_slice(&buf[..n]);
        if let Some(pos) = window.windows(XP3_MAGIC.len()).position(|w| w == XP3_MAGIC) {
            let abs = (scanned as u64).saturating_sub(carry_len as u64) + pos as u64;
            return Some(abs);
        }
        scanned += n;
        let keep = XP3_MAGIC.len().saturating_sub(1).min(window.len());
        carry = window[window.len() - keep..].to_vec();
    }
    None
}

pub(super) fn extract_xp3_at_offset(
    xp3_path: &Path,
    base_offset: u64,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
    script_names: &mut Vec<String>,
    encrypted_scripts: &mut usize,
) {
    let Ok(mut f) = File::open(xp3_path) else {
        return;
    };
    if f.seek(SeekFrom::Start(base_offset)).is_err() {
        return;
    }
    let mut hdr = [0u8; 19];
    if f.read_exact(&mut hdr).is_err() || &hdr[..11] != XP3_MAGIC {
        return;
    }
    let mut idx_off = read_le_u64(&hdr, 11).unwrap_or(0);
    let mut index_bytes: Option<Vec<u8>> = None;

    for _hop in 0..8 {
        let Some(seek_pos) = base_offset.checked_add(idx_off) else {
            return;
        };
        if f.seek(SeekFrom::Start(seek_pos)).is_err() {
            return;
        }
        let mut flag_buf = [0u8; 1];
        if f.read_exact(&mut flag_buf).is_err() {
            return;
        }
        let flag = flag_buf[0];
        if (flag & 0x80) != 0 {
            // TVP_XP3_INDEX_CONTINUE: u64 index_size + u64 next_index_offset
            let mut cont_buf = [0u8; 16];
            if f.read_exact(&mut cont_buf).is_err() {
                return;
            }
            let next_off = read_le_u64(&cont_buf, 8).unwrap_or(0);
            if next_off == 0 || next_off == idx_off {
                return;
            }
            idx_off = next_off;
            continue;
        }
        if (flag & 7) == 1 {
            let mut sz_buf = [0u8; 16];
            if f.read_exact(&mut sz_buf).is_err() {
                return;
            }
            let comp_sz = read_le_u64(&sz_buf, 0).unwrap_or(0) as usize;
            if comp_sz == 0 || comp_sz > MAX_ENTRY_BYTES {
                return;
            }
            let mut comp = vec![0u8; comp_sz];
            if f.read_exact(&mut comp).is_err() {
                return;
            }
            let Some(decomp) = zlib_decompress(&comp) else {
                return;
            };
            index_bytes = Some(decomp);
            break;
        } else if (flag & 7) == 0 {
            let mut sz_buf = [0u8; 8];
            if f.read_exact(&mut sz_buf).is_err() {
                return;
            }
            let raw_sz = read_le_u64(&sz_buf, 0).unwrap_or(0) as usize;
            if raw_sz == 0 || raw_sz > MAX_ENTRY_BYTES {
                return;
            }
            let mut raw = vec![0u8; raw_sz];
            if f.read_exact(&mut raw).is_err() {
                return;
            }
            index_bytes = Some(raw);
            break;
        } else {
            return;
        }
    }

    let Some(index_bytes) = index_bytes else {
        return;
    };

    let mut pos = 0usize;
    while pos + 12 <= index_bytes.len() && out.len() < MAX_TOTAL_ITEMS {
        let tag = &index_bytes[pos..pos + 4];
        let chunk_sz = read_le_u64(&index_bytes, pos + 4).unwrap_or(0) as usize;
        pos += 12;
        if pos.checked_add(chunk_sz).is_none_or(|e| e > index_bytes.len()) {
            break;
        }
        let chunk = &index_bytes[pos..pos + chunk_sz];
        pos += chunk_sz;
        if tag != b"File" {
            continue;
        }

        let mut cpos = 0usize;
        let mut file_name = String::new();
        let mut encrypted_flag = 0u32;
        let mut segs: Vec<(u32, u64, u64, u64)> = Vec::new();
        while cpos + 12 <= chunk.len() {
            let sub_tag = &chunk[cpos..cpos + 4];
            let sub_sz = read_le_u64(chunk, cpos + 4).unwrap_or(0) as usize;
            cpos += 12;
            if cpos.checked_add(sub_sz).is_none_or(|e| e > chunk.len()) {
                break;
            }
            let sub = &chunk[cpos..cpos + sub_sz];
            cpos += sub_sz;
            if sub_tag == b"info" && sub.len() >= 22 {
                encrypted_flag = u32::from_le_bytes([sub[0], sub[1], sub[2], sub[3]]);
                let name_chars = u16::from_le_bytes([sub[20], sub[21]]) as usize;
                if 22 + name_chars * 2 <= sub.len() {
                    let u16s: Vec<u16> = sub[22..22 + name_chars * 2]
                        .chunks_exact(2)
                        .map(|c| u16::from_le_bytes([c[0], c[1]]))
                        .collect();
                    file_name = String::from_utf16_lossy(&u16s);
                }
            } else if sub_tag == b"segm" {
                let mut sp = 0usize;
                while sp + 28 <= sub.len() {
                    let comp_flag =
                        u32::from_le_bytes([sub[sp], sub[sp + 1], sub[sp + 2], sub[sp + 3]]);
                    let off = read_le_u64(sub, sp + 4).unwrap_or(0);
                    let orig_sz = read_le_u64(sub, sp + 12).unwrap_or(0);
                    let stor_sz = read_le_u64(sub, sp + 20).unwrap_or(0);
                    segs.push((comp_flag, off, orig_sz, stor_sz));
                    sp += 28;
                }
            }
        }

        if file_name.is_empty() || segs.is_empty() {
            continue;
        }
        let low = file_name.replace('\\', "/").to_ascii_lowercase();
        let is_script = low.ends_with(".ks")
            || low.ends_with(".tjs")
            || low.ends_with(".scn")
            || ((low.contains("scenario/") || low.contains("data/")) && low.ends_with(".txt"));
        if !is_script {
            continue;
        }
        if (low.ends_with(".ks") || low.ends_with(".scn")) && script_names.len() < 2000 {
            script_names.push(file_name.replace('\\', "/"));
        }
        if (encrypted_flag & 0x8000_0000) != 0 {
            *encrypted_scripts += 1;
            continue;
        }

        let mut combined = Vec::new();
        let mut ok = true;
        for (comp_flag, off, _orig_sz, stor_sz) in segs {
            let Some(seg_seek) = base_offset.checked_add(off) else {
                ok = false;
                break;
            };
            if stor_sz as usize > MAX_ENTRY_BYTES || f.seek(SeekFrom::Start(seg_seek)).is_err() {
                ok = false;
                break;
            }
            let mut raw_seg = vec![0u8; stor_sz as usize];
            if f.read_exact(&mut raw_seg).is_err() {
                ok = false;
                break;
            }
            if (comp_flag & 7) != 0 {
                if let Some(dec) = zlib_decompress(&raw_seg) {
                    combined.extend_from_slice(&dec);
                } else {
                    ok = false;
                    break;
                }
            } else {
                combined.extend_from_slice(&raw_seg);
            }
            if combined.len() > MAX_ENTRY_BYTES {
                ok = false;
                break;
            }
        }
        if !ok {
            continue;
        }
        if low.ends_with(".scn")
            && (combined.starts_with(b"PSB\0") || combined.starts_with(b"mdf\0"))
        {
            continue;
        }
        let text = decode_bytes_smart(&combined);
        if low.ends_with(".tjs") {
            extract_js_string_literals(&text, &format!("KRKR:{file_name}"), out, seen);
        } else {
            extract_krkr_ks_str(&text, &file_name, out, seen);
        }
    }
}

pub(super) fn extract_krkr_deep_with_meta(game_dir: &Path) -> (Vec<(String, String)>, Vec<String>, usize) {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut script_names = Vec::new();
    let mut encrypted_scripts = 0usize;

    let mut ks_files = Vec::new();
    let mut tjs_files = Vec::new();
    let mut scn_files = Vec::new();
    for cand in [
        game_dir.to_path_buf(),
        game_dir.join("data"),
        game_dir.join("scenario"),
    ] {
        if cand.is_dir() {
            collect_files_recursive(&cand, "ks", &mut ks_files, None);
            collect_files_recursive(&cand, "tjs", &mut tjs_files, None);
            collect_files_recursive(&cand, "scn", &mut scn_files, None);
        }
    }
    ks_files.sort();
    ks_files.dedup();
    tjs_files.sort();
    tjs_files.dedup();
    scn_files.sort();
    scn_files.dedup();

    for kf in ks_files.into_iter().take(400) {
        let fname = kf
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("scenario.ks")
            .to_string();
        script_names.push(fname.clone());
        if let Some(raw) = read_text_smart(&kf) {
            extract_krkr_ks_str(&raw, &fname, &mut out, &mut seen);
        }
    }
    for sf in scn_files.into_iter().take(200) {
        let fname = sf
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("scenario.scn")
            .to_string();
        if let Ok(bytes) = fs::read(&sf) {
            if !bytes.starts_with(b"PSB\0") && !bytes.starts_with(b"mdf\0") {
                let raw = decode_bytes_smart(&bytes);
                extract_krkr_ks_str(&raw, &fname, &mut out, &mut seen);
            }
        }
    }
    for tf in tjs_files.into_iter().take(400) {
        let fname = tf
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("script.tjs")
            .to_string();
        if let Some(src) = read_text_smart(&tf) {
            extract_js_string_literals(&src, &format!("KRKR:{fname}"), &mut out, &mut seen);
        }
    }

    let mut xp3_files = Vec::new();
    collect_files_recursive(game_dir, "xp3", &mut xp3_files, None);
    xp3_files.sort();
    for xp3 in xp3_files.into_iter().take(32) {
        extract_xp3_at_offset(
            &xp3,
            0,
            &mut out,
            &mut seen,
            &mut script_names,
            &mut encrypted_scripts,
        );
    }

    // Check self-extracting *.exe for embedded XP3 archives
    if let Ok(entries) = fs::read_dir(game_dir) {
        let mut exes: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
            })
            .collect();
        exes.sort();
        for exe in exes.into_iter().take(6) {
            if let Some(off) = find_xp3_magic_offset(&exe) {
                extract_xp3_at_offset(
                    &exe,
                    off,
                    &mut out,
                    &mut seen,
                    &mut script_names,
                    &mut encrypted_scripts,
                );
            }
        }
    }

    script_names.sort();
    script_names.dedup();
    (out, script_names, encrypted_scripts)
}

pub fn inspect_krkr_xp3_scripts(game_dir: &Path) -> (Vec<String>, usize) {
    let (_items, script_names, encrypted_scripts) = extract_krkr_deep_with_meta(game_dir);
    (script_names, encrypted_scripts)
}

pub fn extract_krkr_deep(game_dir: &Path) -> Vec<(String, String)> {
    let (items, script_names, encrypted_scripts) = extract_krkr_deep_with_meta(game_dir);
    if encrypted_scripts > 0 || !script_names.is_empty() {
        crate::logging::append_default_log(
            "info",
            "krkr-extract",
            &format!(
                "Extracted {} entries from {} (scripts={}, encrypted_scripts={})",
                items.len(),
                game_dir.display(),
                script_names.len(),
                encrypted_scripts
            ),
        );
    }
    items
}