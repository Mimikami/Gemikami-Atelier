use crate::translation::{
    collect_files_recursive, is_safe_code_string, is_translatable_text, push_extracted,
};
use std::collections::HashSet;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use super::common::*;

fn strip_wolf_control_codes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    if chars.len() >= 2 && chars[0] == '@' && chars[1].is_ascii_digit() {
        let mut p = 1usize;
        while p < chars.len() && chars[p].is_ascii_digit() {
            p += 1;
        }
        if p < chars.len() && chars[p] == '\r' {
            p += 1;
        }
        if p < chars.len() && chars[p] == '\n' {
            i = p + 1;
        } else if p == chars.len() {
            return String::new();
        }
    }
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            if matches!(next, 'E' | 'N' | '@' | '<' | '>' | '-' | '+' | '!' | '.' | '^' | '\\' | 'n' | 'r')
                && !(next == 'r' && i + 2 < chars.len() && chars[i + 2] == '[')
            {
                i += 2;
                continue;
            }
            if next.is_ascii_alphabetic() {
                let mut tag_end = i + 2;
                while tag_end < chars.len() && chars[tag_end].is_ascii_alphabetic() {
                    tag_end += 1;
                }
                if tag_end < chars.len() && chars[tag_end] == '[' {
                    if let Some(rel_close) = chars[tag_end + 1..].iter().position(|&c| c == ']') {
                        let tag: String = chars[i + 1..tag_end].iter().collect();
                        let inner: String = chars[tag_end + 1..tag_end + 1 + rel_close].iter().collect();
                        if tag == "r" {
                            // \r[kanji,ruby] -> keep kanji
                            let base = inner.split(',').next().unwrap_or("");
                            out.push_str(base);
                        }
                        i = tag_end + 1 + rel_close + 1;
                        continue;
                    }
                }
            }
        } else if ch == '<' && i + 2 < chars.len() && chars[i + 2] == '>' && matches!(chars[i + 1], 'L' | 'R' | 'C') {
            i += 3;
            continue;
        }
        out.push(ch);
        i += 1;
    }
    out
}

pub fn is_wolf_translatable_string(s: &str) -> bool {
    let tr = s.trim();
    if tr.is_empty() || tr.chars().count() <= 1 {
        return false;
    }
    let lower = tr.to_ascii_lowercase();
    for ext in [
        ".png", ".jpg", ".jpeg", ".bmp", ".gif", ".webp", ".ogg", ".wav", ".mp3", ".mid", ".midi",
        ".ttf", ".otf", ".dat", ".mps", ".wolf", ".txt", ".ini", ".exe", ".dll", ".csv",
    ] {
        if lower.ends_with(ext) {
            return false;
        }
    }
    for prefix in [
        "charachip/", "mapchip/", "picture/", "bgm/", "se/", "basicdata/", "data/", "mapdata/",
        "systemfile/", "graphic/",
    ] {
        if lower.starts_with(prefix) || lower.contains(&format!("\\{prefix}")) {
            return false;
        }
    }
    let plain = strip_wolf_control_codes(tr);
    let plain_tr = plain.trim();
    if plain_tr.is_empty() || plain_tr.chars().count() <= 1 {
        return false;
    }
    is_translatable_text(plain_tr) && is_safe_code_string(plain_tr)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum DxaError {
    NotDxa,
    EncryptedPro,
    Io,
}

fn dxa_lzss_decode(src: &[u8]) -> Option<Vec<u8>> {
    if src.len() < 9 {
        return None;
    }
    let dest_size = u32::from_le_bytes([src[0], src[1], src[2], src[3]]) as usize;
    let src_size = u32::from_le_bytes([src[4], src[5], src[6], src[7]]) as usize;
    let key_code = src[8];
    if dest_size == 0 || dest_size > 64 * 1024 * 1024 || src_size > src.len() {
        return None;
    }
    let mut dst = Vec::with_capacity(dest_size);
    let mut si = 9usize;
    let limit = src_size.min(src.len());
    while si < limit && dst.len() < dest_size {
        let b = src[si];
        si += 1;
        if b != key_code {
            dst.push(b);
            continue;
        }
        if si >= limit {
            break;
        }
        let code = src[si];
        si += 1;
        if code == key_code {
            dst.push(key_code);
            continue;
        }
        let mut c = code;
        if c > key_code {
            c -= 1;
        }
        let mut index = (c >> 3) as usize;
        if (c & 0x04) != 0 {
            if si >= limit {
                break;
            }
            index |= (src[si] as usize) << 5;
            si += 1;
        }
        let len = (c & 0x03) as usize + 4;
        let offset = index + 1;
        if offset > dst.len() {
            return None;
        }
        for _ in 0..len {
            if dst.len() >= dest_size {
                break;
            }
            let pos = dst.len() - offset;
            let v = dst[pos];
            dst.push(v);
        }
    }
    if dst.len() == dest_size {
        Some(dst)
    } else {
        None
    }
}

fn xor_with_key(buf: &mut [u8], key: &[u8; 12], file_offset: u64) {
    for (i, b) in buf.iter_mut().enumerate() {
        *b ^= key[((file_offset + i as u64) % 12) as usize];
    }
}

fn read_dxa_name(name_table: &[u8], name_off: usize) -> String {
    if name_off + 4 > name_table.len() {
        return String::new();
    }
    let len_dwords = u16::from_le_bytes([name_table[name_off], name_table[name_off + 1]]) as usize;
    let str_start = name_off + 4;
    let upper_end = str_start + len_dwords * 4;
    if upper_end <= name_table.len() {
        let second_slice = &name_table[upper_end..];
        if let Some(nul) = second_slice.iter().position(|&b| b == 0) {
            if nul > 0 {
                return decode_bytes_smart(&second_slice[..nul]);
            }
        }
    }
    let first_slice = &name_table[str_start..];
    if let Some(nul) = first_slice.iter().position(|&b| b == 0) {
        return decode_bytes_smart(&first_slice[..nul]);
    }
    String::new()
}

pub(super) fn read_wolf_dxa_entries(archive_path: &Path) -> Result<Vec<(String, Vec<u8>)>, DxaError> {
    let mut f = fs::File::open(archive_path).map_err(|_| DxaError::Io)?;
    let file_len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if file_len < 32 {
        return Err(DxaError::NotDxa);
    }
    let mut raw_hdr = [0u8; 48];
    let to_read = (file_len as usize).min(raw_hdr.len());
    f.read_exact(&mut raw_hdr[..to_read]).map_err(|_| DxaError::Io)?;

    const KEYS: [[u8; 12]; 5] = [
        [0u8; 12],
        [0x38, 0x50, 0x45, 0x2a, 0x3b, 0x71, 0x55, 0x67, 0x4e, 0x75, 0x2b, 0x42],
        [0x0f, 0x53, 0xe1, 0x3e, 0x8e, 0x4b, 0x9b, 0x1c, 0x89, 0x2c, 0x9c, 0x5c],
        [0x2b, 0x74, 0x57, 0x3a, 0x9d, 0x8b, 0x62, 0x49, 0x8c, 0x35, 0x3c, 0x53],
        [0xa7, 0x33, 0x6d, 0x4f, 0x79, 0x73, 0x67, 0x52, 0x41, 0x62, 0x4e, 0x6b],
    ];

    let mut matched: Option<([u8; 12], u16, u32, u64, u64, usize, usize)> = None;
    for key in KEYS {
        let mut h = raw_hdr;
        xor_with_key(&mut h[..to_read], &key, 0);
        if &h[0..2] != b"DX" {
            continue;
        }
        let ver = u16::from_le_bytes([h[2], h[3]]);
        if !(3..=8).contains(&ver) {
            continue;
        }
        let head_size = u32::from_le_bytes([h[4], h[5], h[6], h[7]]);
        if head_size == 0 || head_size > 64 * 1024 * 1024 {
            continue;
        }
        let parsed = if ver >= 6 && to_read >= 40 {
            Some((
                u64::from_le_bytes(h[8..16].try_into().unwrap()),
                u64::from_le_bytes(h[16..24].try_into().unwrap()),
                u64::from_le_bytes(h[24..32].try_into().unwrap()),
                u64::from_le_bytes(h[32..40].try_into().unwrap()),
            ))
        } else if ver < 6 && to_read >= 24 {
            Some((
                u32::from_le_bytes(h[8..12].try_into().unwrap()) as u64,
                u32::from_le_bytes(h[12..16].try_into().unwrap()) as u64,
                u32::from_le_bytes(h[16..20].try_into().unwrap()) as u64,
                u32::from_le_bytes(h[20..24].try_into().unwrap()) as u64,
            ))
        } else {
            None
        };
        if let Some((data_start, name_addr, file_addr, dir_addr)) = parsed {
            if !(0x18..=0x40).contains(&data_start) || name_addr >= file_len {
                continue;
            }
            let hs = head_size as u64;
            // DXArchive spec stores file_addr/dir_addr relative to name_addr (0..head_size);
            // also accept absolute offsets (name_addr..name_addr+head_size) for compatibility.
            let rels = if file_addr > 0 && file_addr < hs && dir_addr >= file_addr && dir_addr <= hs
            {
                Some((file_addr as usize, dir_addr as usize))
            } else if file_addr > name_addr
                && file_addr <= name_addr.saturating_add(hs)
                && dir_addr >= file_addr
                && dir_addr <= name_addr.saturating_add(hs)
            {
                Some(((file_addr - name_addr) as usize, (dir_addr - name_addr) as usize))
            } else {
                None
            };
            if let Some((file_rel, dir_rel)) = rels {
                matched = Some((key, ver, head_size, data_start, name_addr, file_rel, dir_rel));
                break;
            }
        }
    }

    let Some((key, ver, head_size, data_start, name_addr, file_rel, dir_rel)) = matched else {
        return Err(DxaError::EncryptedPro);
    };

    // DXA v8 Pro archives Huffman-compress & encrypt the header table when (file_len - name_addr) < head_size
    if name_addr.saturating_add(head_size as u64) > file_len {
        return Err(DxaError::EncryptedPro);
    }
    let mut head_buf = vec![0u8; head_size as usize];
    f.seek(SeekFrom::Start(name_addr)).map_err(|_| DxaError::Io)?;
    f.read_exact(&mut head_buf).map_err(|_| DxaError::Io)?;
    xor_with_key(&mut head_buf, &key, name_addr);

    if file_rel > head_buf.len() || dir_rel > head_buf.len() || dir_rel < file_rel {
        return Err(DxaError::EncryptedPro);
    }
    let name_table = &head_buf[..file_rel];
    let file_table = &head_buf[file_rel..dir_rel];
    let entry_size = if ver >= 6 { 64usize } else { 44usize };

    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + entry_size <= file_table.len() && out.len() < 1200 {
        let ent = &file_table[pos..pos + entry_size];
        pos += entry_size;
        let (name_off, attrs, data_addr, data_size, press_size, is_compressed) = if ver >= 6 {
            let no = u64::from_le_bytes(ent[0..8].try_into().unwrap()) as usize;
            let at = u64::from_le_bytes(ent[8..16].try_into().unwrap());
            let da = u64::from_le_bytes(ent[40..48].try_into().unwrap());
            let ds = u64::from_le_bytes(ent[48..56].try_into().unwrap());
            let ps = u64::from_le_bytes(ent[56..64].try_into().unwrap());
            (no, at, da, ds, ps, ps != u64::MAX)
        } else {
            let no = u32::from_le_bytes(ent[0..4].try_into().unwrap()) as usize;
            let at = u32::from_le_bytes(ent[4..8].try_into().unwrap()) as u64;
            let da = u32::from_le_bytes(ent[32..36].try_into().unwrap()) as u64;
            let ds = u32::from_le_bytes(ent[36..40].try_into().unwrap()) as u64;
            let ps = u32::from_le_bytes(ent[40..44].try_into().unwrap()) as u64;
            (no, at, da, ds, ps, ps != u32::MAX as u64)
        };
        if (attrs & 0x10) != 0 {
            continue;
        }
        let name = read_dxa_name(name_table, name_off);
        let lower = name.to_ascii_lowercase();
        if !(lower.ends_with(".dat") || lower.ends_with(".mps")) {
            continue;
        }
        let read_size = if is_compressed { press_size } else { data_size };
        if read_size == 0 || read_size > MAX_ENTRY_BYTES as u64 {
            continue;
        }
        let abs_off = data_start.saturating_add(data_addr);
        if abs_off.saturating_add(read_size) > file_len {
            continue;
        }
        let mut payload = vec![0u8; read_size as usize];
        if f.seek(SeekFrom::Start(abs_off)).is_err() || f.read_exact(&mut payload).is_err() {
            continue;
        }
        xor_with_key(&mut payload, &key, abs_off);
        let decoded = if is_compressed {
            match dxa_lzss_decode(&payload) {
                Some(v) => v,
                None => continue,
            }
        } else {
            payload
        };
        out.push((name, decoded));
    }
    Ok(out)
}

pub fn inspect_wolf_archives(game_dir: &Path) -> (usize, usize) {
    let mut archives = Vec::new();
    collect_files_recursive(game_dir, "wolf", &mut archives, None);
    archives.sort();
    let mut extracted_files = 0usize;
    let mut encrypted_archives = 0usize;
    for arch in archives.into_iter().take(24) {
        match read_wolf_dxa_entries(&arch) {
            Ok(entries) => extracted_files += entries.len(),
            Err(DxaError::EncryptedPro) => encrypted_archives += 1,
            Err(_) => {}
        }
    }
    (extracted_files, encrypted_archives)
}

pub(super) fn wolf_decrypt_3pass(buf: &mut [u8], start_off: usize, seeds: [u8; 3]) {
    if start_off >= buf.len() || (seeds[0] | seeds[1] | seeds[2]) == 0 {
        return;
    }
    let steps = [1usize, 2, 5];
    for (pass, &seed) in seeds.iter().enumerate() {
        let mut state: u32 = seed as u32;
        let step = steps[pass];
        let mut i = start_off;
        while i < buf.len() {
            state = state.wrapping_mul(214013).wrapping_add(2531011);
            let r = ((state >> 16) & 0x7FFF) as i32;
            buf[i] ^= (r >> 12) as u8;
            i += step;
        }
    }
}

pub(super) fn scan_wolf_file_strings(
    bytes: &[u8],
    is_mps: bool,
    ctx: &str,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) {
    let min_hdr = if is_mps { 0x14 } else { 0x0A };
    let is_plain_wolf = bytes.len() > min_hdr
        && bytes[1] == b'W'
        && bytes[4] == b'O'
        && bytes[5] == b'L'
        && bytes[7] == b'F';
    let is_pro_wolf = bytes.len() > min_hdr
        && bytes[1] == b'P'
        && bytes[5] == b'T'
        && bytes[7] == b'K';
    let has_seeds = bytes.len() > min_hdr && (bytes[0] | bytes[3] | bytes[9]) != 0;

    if is_plain_wolf || !has_seeds {
        scan_length_prefixed_strings(bytes, ctx, out, seen);
        return;
    }
    if is_pro_wolf {
        let mut dec = bytes.to_vec();
        wolf_decrypt_3pass(&mut dec, min_hdr, [bytes[0], bytes[3], bytes[9]]);
        scan_length_prefixed_strings(&dec, ctx, out, seen);
        return;
    }

    // Ambiguous header (e.g., standard encrypted WOLF vs unencrypted headerless .dat):
    // try raw and decrypted, and keep whichever yields more valid translatable strings.
    let mut raw_out = Vec::new();
    let mut raw_seen = HashSet::new();
    scan_length_prefixed_strings(bytes, ctx, &mut raw_out, &mut raw_seen);

    let mut dec = bytes.to_vec();
    wolf_decrypt_3pass(&mut dec, min_hdr, [bytes[0], bytes[3], bytes[9]]);
    let mut dec_out = Vec::new();
    let mut dec_seen = HashSet::new();
    scan_length_prefixed_strings(&dec, ctx, &mut dec_out, &mut dec_seen);

    let chosen = if dec_out.len() > raw_out.len() {
        dec_out
    } else {
        raw_out
    };
    for (s, c) in chosen {
        if out.len() >= MAX_TOTAL_ITEMS {
            break;
        }
        push_extracted(out, seen, &s, &c);
    }
}

fn scan_length_prefixed_strings(
    bytes: &[u8],
    ctx: &str,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) {
    let mut i = 0usize;
    while i + 6 <= bytes.len() && out.len() < MAX_TOTAL_ITEMS {
        let len = u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]) as usize;
        if (2..=2000).contains(&len) && i + 4 + len <= bytes.len() && bytes[i + 4 + len - 1] == 0 {
            let payload = &bytes[i + 4..i + 4 + len - 1];
            let valid_chars = !payload.is_empty()
                && payload
                    .iter()
                    .all(|&b| b >= 0x20 || b == b'\n' || b == b'\r' || b == b'\t');
            if valid_chars {
                let s = decode_bytes_smart(payload);
                if is_wolf_translatable_string(&s) {
                    push_extracted(out, seen, &s, ctx);
                }
                i += 4 + len;
                continue;
            }
        }
        i += 1;
    }
}

pub fn extract_wolf_static(game_dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    let data_dir = game_dir.join("Data");
    if data_dir.is_dir() {
        let mut files = Vec::new();
        collect_files_recursive(&data_dir, "dat", &mut files, None);
        collect_files_recursive(&data_dir, "mps", &mut files, None);
        files.sort();
        for f in files.into_iter().take(600) {
            if fs::metadata(&f).map(|m| m.len()).unwrap_or(0) > MAX_ENTRY_BYTES as u64 {
                continue;
            }
            let fname = f
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("wolf.dat")
                .to_string();
            let is_mps = fname.to_ascii_lowercase().ends_with(".mps");
            if let Ok(bytes) = fs::read(&f) {
                scan_wolf_file_strings(&bytes, is_mps, &fname, &mut out, &mut seen);
            }
        }
    }

    let mut archives = Vec::new();
    collect_files_recursive(game_dir, "wolf", &mut archives, None);
    archives.sort();
    for arch in archives.into_iter().take(32) {
        if let Ok(entries) = read_wolf_dxa_entries(&arch) {
            for (ename, bytes) in entries {
                if out.len() >= MAX_TOTAL_ITEMS {
                    break;
                }
                let fname = Path::new(&ename)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("wolf.dat")
                    .to_string();
                let is_mps = fname.to_ascii_lowercase().ends_with(".mps");
                scan_wolf_file_strings(&bytes, is_mps, &fname, &mut out, &mut seen);
            }
        }
    }

    out
}