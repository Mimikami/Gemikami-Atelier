use crate::translation::{
    collect_files_recursive, extract_js_string_literals, extract_note_values, extract_quoted_attr,
    extract_rpy_quoted_strings, has_cjk_or_kana, is_safe_code_string, is_translatable_text,
    push_extracted, strip_tyrano_inline_tags,
};
use flate2::read::ZlibDecoder;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

const MAX_ENTRY_BYTES: usize = 16 * 1024 * 1024;
const MAX_TOTAL_ITEMS: usize = 25_000;

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn MultiByteToWideChar(
        code_page: u32,
        dw_flags: u32,
        lp_multi_byte_str: *const u8,
        cb_multi_byte: i32,
        lp_wide_char_str: *mut u16,
        cch_wide_char: i32,
    ) -> i32;
}

pub fn decode_bytes_smart(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if bytes.starts_with(&[0xFF, 0xFE]) && bytes.len() >= 2 {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) && bytes.len() >= 2 {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    let trimmed_bom = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Ok(s) = std::str::from_utf8(trimmed_bom) {
        return s.to_string();
    }
    #[cfg(windows)]
    {
        if let Ok(len) = i32::try_from(bytes.len()) {
            unsafe {
                let needed = MultiByteToWideChar(
                    932,
                    0,
                    bytes.as_ptr(),
                    len,
                    std::ptr::null_mut(),
                    0,
                );
                if needed > 0 {
                    let mut wide = vec![0u16; needed as usize];
                    let written = MultiByteToWideChar(
                        932,
                        0,
                        bytes.as_ptr(),
                        len,
                        wide.as_mut_ptr(),
                        needed,
                    );
                    if written > 0 {
                        return String::from_utf16_lossy(&wide[..written as usize]);
                    }
                }
            }
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

pub fn read_text_smart(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    Some(decode_bytes_smart(&bytes))
}

fn zlib_decompress(data: &[u8]) -> Option<Vec<u8>> {
    let mut dec = ZlibDecoder::new(data);
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match dec.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if out.len().saturating_add(n) > MAX_ENTRY_BYTES {
                    return None;
                }
                out.extend_from_slice(&buf[..n]);
            }
            Err(_) => return None,
        }
    }
    Some(out)
}

fn extract_ruby_code_literals(
    src: &str,
    ctx: &str,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) {
    for line in src.lines() {
        let t = line.trim_start();
        if t.starts_with('#') || out.len() >= MAX_TOTAL_ITEMS {
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0usize;
        while i < chars.len() {
            let q = chars[i];
            if q == '"' || q == '\'' {
                i += 1;
                let mut s = String::new();
                let mut closed = false;
                while i < chars.len() {
                    let c = chars[i];
                    if c == '\\' && i + 1 < chars.len() {
                        match chars[i + 1] {
                            'n' => s.push('\n'),
                            'r' => s.push('\r'),
                            't' => s.push('\t'),
                            other => s.push(other),
                        }
                        i += 2;
                        continue;
                    }
                    if c == q {
                        closed = true;
                        i += 1;
                        break;
                    }
                    s.push(c);
                    i += 1;
                }
                if closed && is_safe_code_string(&s) {
                    push_extracted(out, seen, &s, ctx);
                }
            } else {
                i += 1;
            }
        }
    }
}

// ---------- RGSS (XP / VX / VXAce): RGSSAD v1/v2/v3 + Ruby Marshal 4.8 ----------

fn read_le_u32(data: &[u8], pos: &mut usize) -> Option<u32> {
    let end = pos.checked_add(4)?;
    let slice = data.get(*pos..end)?;
    *pos = end;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn rgss_xor_bytes(buf: &mut [u8], key: &mut u32) {
    let mut i = 0usize;
    while i < buf.len() {
        let kbytes = key.to_le_bytes();
        for j in 0..4 {
            if i + j < buf.len() {
                buf[i + j] ^= kbytes[j];
            }
        }
        *key = key.wrapping_mul(7).wrapping_add(3);
        i += 4;
    }
}

fn read_rgssad_entries(archive_path: &Path) -> Vec<(String, Vec<u8>)> {
    let Ok(data) = fs::read(archive_path) else {
        return Vec::new();
    };
    if data.len() < 8 || &data[..7] != b"RGSSAD\0" {
        return Vec::new();
    }
    let version = data[7];
    let mut pos = 8usize;
    let mut out = Vec::new();

    if version == 1 || version == 2 {
        let mut key = 0xDEAD_CAFEu32;
        while pos + 4 <= data.len() {
            let raw_len = read_le_u32(&data, &mut pos).unwrap_or(0);
            let name_len = (raw_len ^ key) as usize;
            key = key.wrapping_mul(7).wrapping_add(3);
            if name_len == 0 || name_len > 1024 || pos + name_len + 4 > data.len() {
                break;
            }
            let mut name_bytes = data[pos..pos + name_len].to_vec();
            pos += name_len;
            for b in &mut name_bytes {
                *b ^= (key & 0xFF) as u8;
                key = key.wrapping_mul(7).wrapping_add(3);
            }
            let name = String::from_utf8_lossy(&name_bytes).replace('\\', "/");
            let raw_size = read_le_u32(&data, &mut pos).unwrap_or(0);
            let size = (raw_size ^ key) as usize;
            key = key.wrapping_mul(7).wrapping_add(3);
            if size > MAX_ENTRY_BYTES || pos.checked_add(size).is_none_or(|e| e > data.len()) {
                break;
            }
            let mut payload = data[pos..pos + size].to_vec();
            pos += size;
            let lower = name.to_ascii_lowercase();
            if lower.starts_with("data/")
                && (lower.ends_with(".rvdata2")
                    || lower.ends_with(".rvdata")
                    || lower.ends_with(".rxdata"))
            {
                let mut fkey = key;
                rgss_xor_bytes(&mut payload, &mut fkey);
                out.push((name, payload));
            }
        }
    } else if version == 3 {
        let Some(seed) = read_le_u32(&data, &mut pos) else {
            return out;
        };
        let key = seed.wrapping_mul(9).wrapping_add(3);
        let mut metas = Vec::new();
        while pos + 16 <= data.len() {
            let offset = read_le_u32(&data, &mut pos).unwrap() ^ key;
            if offset == 0 {
                break;
            }
            let size = read_le_u32(&data, &mut pos).unwrap() ^ key;
            let entry_key = read_le_u32(&data, &mut pos).unwrap() ^ key;
            let name_len = (read_le_u32(&data, &mut pos).unwrap() ^ key) as usize;
            if name_len == 0 || name_len > 1024 || pos + name_len > data.len() {
                break;
            }
            let mut name_bytes = data[pos..pos + name_len].to_vec();
            pos += name_len;
            let kbytes = key.to_le_bytes();
            for (idx, b) in name_bytes.iter_mut().enumerate() {
                *b ^= kbytes[idx % 4];
            }
            let name = String::from_utf8_lossy(&name_bytes).replace('\\', "/");
            metas.push((name, offset as usize, size as usize, entry_key));
        }
        for (name, offset, size, mut ekey) in metas {
            let lower = name.to_ascii_lowercase();
            if !(lower.starts_with("data/")
                && (lower.ends_with(".rvdata2")
                    || lower.ends_with(".rvdata")
                    || lower.ends_with(".rxdata")))
            {
                continue;
            }
            if size > MAX_ENTRY_BYTES || offset.checked_add(size).is_none_or(|e| e > data.len()) {
                continue;
            }
            let mut payload = data[offset..offset + size].to_vec();
            rgss_xor_bytes(&mut payload, &mut ekey);
            out.push((name, payload));
        }
    }
    out
}

struct MarshalParser<'a> {
    data: &'a [u8],
    pos: usize,
    symbols: Vec<String>,
    is_scripts: bool,
    ctx: &'a str,
}

impl<'a> MarshalParser<'a> {
    fn read_u8(&mut self) -> Option<u8> {
        let b = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    fn read_bytes(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(len)?;
        let s = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(s)
    }

    fn read_fixnum(&mut self) -> Option<i64> {
        let c = self.read_u8()? as i8;
        if c == 0 {
            return Some(0);
        }
        if c > 0 {
            if c >= 5 {
                return Some((c - 5) as i64);
            }
            let n = c as usize;
            let bytes = self.read_bytes(n)?;
            let mut v = 0i64;
            for (i, &b) in bytes.iter().enumerate() {
                v |= (b as i64) << (i * 8);
            }
            Some(v)
        } else {
            if c <= -5 {
                return Some((c + 5) as i64);
            }
            let n = (-c) as usize;
            let bytes = self.read_bytes(n)?;
            let mut v = -1i64;
            for (i, &b) in bytes.iter().enumerate() {
                v &= !(0xFFi64 << (i * 8));
                v |= (b as i64) << (i * 8);
            }
            Some(v)
        }
    }

    fn read_symbol_or_link(&mut self) -> Option<String> {
        let tag = self.read_u8()?;
        match tag {
            b':' => {
                let len = usize::try_from(self.read_fixnum()?).ok()?;
                let raw = self.read_bytes(len)?;
                let sym = String::from_utf8_lossy(raw).into_owned();
                self.symbols.push(sym.clone());
                Some(sym)
            }
            b';' => {
                let idx = usize::try_from(self.read_fixnum()?).ok()?;
                Some(self.symbols.get(idx).cloned().unwrap_or_default())
            }
            _ => None,
        }
    }

    fn walk(
        &mut self,
        depth: usize,
        out: &mut Vec<(String, String)>,
        seen: &mut HashSet<String>,
    ) -> Option<()> {
        if depth > 64 || out.len() >= MAX_TOTAL_ITEMS {
            return Some(());
        }
        let tag = self.read_u8()?;
        match tag {
            b'0' | b'T' | b'F' => {}
            b'i' => {
                self.read_fixnum()?;
            }
            b'@' => {
                self.read_fixnum()?;
            }
            b':' => {
                let len = usize::try_from(self.read_fixnum()?).ok()?;
                let raw = self.read_bytes(len)?;
                self.symbols.push(String::from_utf8_lossy(raw).into_owned());
            }
            b';' => {
                self.read_fixnum()?;
            }
            b'f' | b'c' | b'm' | b'M' => {
                let len = usize::try_from(self.read_fixnum()?).ok()?;
                self.read_bytes(len)?;
            }
            b'l' => {
                self.read_u8()?;
                let len = usize::try_from(self.read_fixnum()?).ok()?;
                self.read_bytes(len.saturating_mul(2))?;
            }
            b'"' => {
                let len = usize::try_from(self.read_fixnum()?).ok()?;
                let raw = self.read_bytes(len)?;
                if self.is_scripts {
                    if raw.len() > 2 && raw[0] == 0x78 {
                        if let Some(inflated) = zlib_decompress(raw) {
                            let code = decode_bytes_smart(&inflated);
                            extract_ruby_code_literals(&code, self.ctx, out, seen);
                        }
                    } else if raw.len() >= 4 {
                        let code = decode_bytes_smart(raw);
                        extract_ruby_code_literals(&code, self.ctx, out, seen);
                    }
                } else if !raw.is_empty() && raw.len() <= 8192 {
                    let s = decode_bytes_smart(raw);
                    if s.contains('<') && s.contains(':') && s.contains('>') {
                        extract_note_values(&s, self.ctx, out, seen);
                    } else if is_safe_code_string(&s) {
                        push_extracted(out, seen, &s, self.ctx);
                    }
                }
            }
            b'/' => {
                let len = usize::try_from(self.read_fixnum()?).ok()?;
                self.read_bytes(len)?;
                self.read_u8()?;
            }
            b'[' => {
                let len = usize::try_from(self.read_fixnum()?).ok()?;
                for _ in 0..len.min(200_000) {
                    self.walk(depth + 1, out, seen)?;
                }
            }
            b'{' | b'}' => {
                let len = usize::try_from(self.read_fixnum()?).ok()?;
                for _ in 0..len.min(200_000) {
                    self.walk(depth + 1, out, seen)?;
                    self.walk(depth + 1, out, seen)?;
                }
                if tag == b'}' {
                    self.walk(depth + 1, out, seen)?;
                }
            }
            b'I' => {
                self.walk(depth + 1, out, seen)?;
                let ivar_len = usize::try_from(self.read_fixnum()?).ok()?;
                for _ in 0..ivar_len.min(10_000) {
                    self.read_symbol_or_link()?;
                    self.walk(depth + 1, out, seen)?;
                }
            }
            b'o' => {
                self.read_symbol_or_link()?;
                let ivar_len = usize::try_from(self.read_fixnum()?).ok()?;
                for _ in 0..ivar_len.min(10_000) {
                    self.read_symbol_or_link()?;
                    self.walk(depth + 1, out, seen)?;
                }
            }
            b'S' => {
                self.read_symbol_or_link()?;
                let mem_len = usize::try_from(self.read_fixnum()?).ok()?;
                for _ in 0..mem_len.min(10_000) {
                    self.read_symbol_or_link()?;
                    self.walk(depth + 1, out, seen)?;
                }
            }
            b'u' | b'U' => {
                self.read_symbol_or_link()?;
                if tag == b'u' {
                    let len = usize::try_from(self.read_fixnum()?).ok()?;
                    self.read_bytes(len)?;
                } else {
                    self.walk(depth + 1, out, seen)?;
                }
            }
            b'C' | b'e' => {
                self.read_symbol_or_link()?;
                self.walk(depth + 1, out, seen)?;
            }
            _ => return None,
        }
        Some(())
    }
}

fn extract_ruby_marshal_strings(
    bytes: &[u8],
    ctx: &str,
    is_scripts: bool,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) {
    if bytes.len() < 3 || bytes[0] != 0x04 || bytes[1] != 0x08 {
        return;
    }
    let mut parser = MarshalParser {
        data: bytes,
        pos: 2,
        symbols: Vec::new(),
        is_scripts,
        ctx,
    };
    let _ = parser.walk(0, out, seen);
}

pub fn extract_rgss_static(game_dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    if let Ok(rd) = fs::read_dir(game_dir) {
        let mut archives: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|e| e.to_ascii_lowercase().starts_with("rgss"))
            })
            .collect();
        archives.sort();
        for arch in archives {
            for (name, bytes) in read_rgssad_entries(&arch) {
                let is_scripts = name.to_ascii_lowercase().contains("scripts.");
                extract_ruby_marshal_strings(&bytes, &name, is_scripts, &mut out, &mut seen);
            }
        }
    }

    let data_dir = game_dir.join("Data");
    if data_dir.is_dir() {
        let mut files = Vec::new();
        for ext in ["rvdata2", "rvdata", "rxdata"] {
            collect_files_recursive(&data_dir, ext, &mut files, None);
        }
        files.sort();
        for f in files {
            let fname = f
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Data")
                .to_string();
            if let Ok(bytes) = fs::read(&f) {
                let is_scripts = fname.to_ascii_lowercase().starts_with("scripts.");
                extract_ruby_marshal_strings(&bytes, &fname, is_scripts, &mut out, &mut seen);
            }
        }
    }

    out
}

// ---------- WOLF RPG Editor: Unpacked .dat / .mps length-prefixed string scan ----------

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
                if is_safe_code_string(&s) {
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
    if !data_dir.is_dir() {
        return out;
    }
    let mut files = Vec::new();
    collect_files_recursive(&data_dir, "dat", &mut files, None);
    collect_files_recursive(&data_dir, "mps", &mut files, None);
    files.sort();
    for f in files.into_iter().take(400) {
        if fs::metadata(&f).map(|m| m.len()).unwrap_or(0) > MAX_ENTRY_BYTES as u64 {
            continue;
        }
        let fname = f
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("wolf.dat")
            .to_string();
        if let Ok(bytes) = fs::read(&f) {
            scan_length_prefixed_strings(&bytes, &fname, &mut out, &mut seen);
        }
    }
    out
}

// ---------- Ren'Py: .rpy (multi-encoding) + .rpyc (RPC2/zlib pickle) + .rpa ----------

fn is_clean_text_str(s: &str) -> bool {
    let tr = s.trim();
    if tr.is_empty() {
        return false;
    }
    !tr.chars()
        .any(|c| (c.is_control() && c != '\n' && c != '\r' && c != '\t') || c == '\u{FFFD}')
}

fn extract_renpy_text_lines(
    raw: &str,
    fname: &str,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) {
    for line in raw.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if t.starts_with("define ") {
            if t.contains("Character(") && t.contains('"') {
                let strs = extract_rpy_quoted_strings(t);
                if let Some(first) = strs.first() {
                    if is_safe_code_string(first) {
                        push_extracted(out, seen, first, &format!("{fname} char"));
                    }
                }
            }
            continue;
        }
        if t.starts_with("image ")
            || t.starts_with("play ")
            || t.starts_with("stop ")
            || t.starts_with("scene ")
            || t.starts_with("show ")
            || t.starts_with("label ")
            || t.starts_with("jump ")
            || t.starts_with("call ")
        {
            continue;
        }
        if t.contains('"') {
            let strs = extract_rpy_quoted_strings(t);
            if t.ends_with(':') {
                if let Some(first) = strs.first() {
                    push_extracted(out, seen, first, &format!("{fname} menu"));
                }
            } else if t.contains("_(") || t.starts_with("text ") || t.starts_with("textbutton ") {
                for s in strs {
                    if is_safe_code_string(&s) {
                        push_extracted(out, seen, &s, &format!("{fname} ui"));
                    }
                }
            } else if let Some(last) = strs.last() {
                push_extracted(out, seen, last, fname);
            }
        }
    }
}

#[derive(Clone, Debug)]
enum PVal {
    Str(String),
    Int(i64),
    Global(String),
    ObjClass(String),
    List(Vec<PVal>),
    Tuple(Vec<PVal>),
    Dict(Vec<(PVal, PVal)>),
    Other,
}

impl PVal {
    fn memo_clone(&self) -> Self {
        match self {
            PVal::Str(s) => PVal::Str(s.clone()),
            PVal::Int(n) => PVal::Int(*n),
            PVal::Global(g) => PVal::Global(g.clone()),
            PVal::ObjClass(c) => PVal::ObjClass(c.clone()),
            PVal::Tuple(items) if items.len() <= 8 => {
                PVal::Tuple(items.iter().map(|v| v.memo_clone()).collect())
            }
            _ => PVal::Other,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            PVal::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

fn read_pickle_line<'a>(bytes: &'a [u8], i: &mut usize) -> Option<&'a [u8]> {
    let rest = bytes.get(*i..)?;
    let nl = rest.iter().position(|&b| b == b'\n')?;
    let line = &rest[..nl];
    *i += nl + 1;
    Some(line.strip_suffix(b"\r").unwrap_or(line))
}

fn decode_pickle_int_le(slice: &[u8]) -> i64 {
    if slice.is_empty() || slice.len() > 8 {
        return 0;
    }
    let mut v = 0i64;
    for (idx, &b) in slice.iter().enumerate() {
        v |= (b as i64) << (idx * 8);
    }
    let bits = slice.len() * 8;
    if bits < 64 && (slice[slice.len() - 1] & 0x80) != 0 {
        v |= !0i64 << bits;
    }
    v
}

fn is_renpy_non_text_token(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() || !is_clean_text_str(t) {
        return true;
    }
    let low = t.to_ascii_lowercase();
    for ext in [
        ".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp", ".ogg", ".m4a", ".wav", ".mp3", ".mp4",
        ".webm", ".rpy", ".rpyc", ".rpa", ".ttf", ".otf", ".woff", ".json", ".txt",
    ] {
        if low.ends_with(ext) {
            return true;
        }
    }
    if t.starts_with('#') && t.len() <= 9 && t[1..].chars().all(|c| c.is_ascii_hexdigit()) {
        return true;
    }
    if (t.contains('/') || t.contains('\\')) && !t.contains(' ') && !has_cjk_or_kana(t) {
        return true;
    }
    false
}

fn extract_renpy_ast_state(
    cls: &str,
    state: &PVal,
    fname: &str,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) {
    let dict_entries: Option<&[(PVal, PVal)]> = match state {
        PVal::Dict(entries) => Some(entries.as_slice()),
        PVal::Tuple(items) => items.iter().rev().find_map(|it| match it {
            PVal::Dict(entries) => Some(entries.as_slice()),
            _ => None,
        }),
        _ => None,
    };
    let Some(entries) = dict_entries else {
        return;
    };

    let find_field = |name: &str| -> Option<&PVal> {
        entries
            .iter()
            .find(|(k, _)| k.as_str() == Some(name))
            .map(|(_, v)| v)
    };

    if cls.ends_with(".Say") || cls.ends_with(".TranslateSay") {
        if let Some(what) = find_field("what").and_then(|v| v.as_str()) {
            if is_clean_text_str(what) && is_translatable_text(what) {
                push_extracted(out, seen, what, fname);
            }
        }
        if let Some(who) = find_field("who").and_then(|v| v.as_str()) {
            let trimmed = who.trim();
            let unquoted = if (trimmed.starts_with('"') && trimmed.ends_with('"') && trimmed.len() >= 2)
                || (trimmed.starts_with('\'') && trimmed.ends_with('\'') && trimmed.len() >= 2)
            {
                &trimmed[1..trimmed.len() - 1]
            } else {
                ""
            };
            if !unquoted.is_empty() && is_clean_text_str(unquoted) && is_translatable_text(unquoted) {
                push_extracted(out, seen, unquoted, &format!("{fname} speaker"));
            } else if has_cjk_or_kana(trimmed) && is_clean_text_str(trimmed) {
                push_extracted(out, seen, trimmed, &format!("{fname} speaker"));
            }
        }
    } else if cls.ends_with(".Menu") {
        if let Some(PVal::List(items)) = find_field("items") {
            for item in items {
                let first = match item {
                    PVal::Tuple(t) | PVal::List(t) => t.first().and_then(|v| v.as_str()),
                    _ => None,
                };
                if let Some(label) = first {
                    if is_clean_text_str(label) && is_translatable_text(label) {
                        push_extracted(out, seen, label, &format!("{fname} menu"));
                    }
                }
            }
        }
    } else if cls.ends_with(".TranslateString") {
        if let Some(old) = find_field("old").and_then(|v| v.as_str()) {
            if is_clean_text_str(old) && is_translatable_text(old) {
                push_extracted(out, seen, old, fname);
            }
        }
    } else if cls.ends_with(".SLDisplayable") {
        let mut exprs: Vec<&str> = Vec::new();
        if let Some(PVal::List(pos)) = find_field("positional") {
            for p in pos {
                if let Some(s) = p.as_str() {
                    exprs.push(s);
                }
            }
        }
        if let Some(PVal::List(kw)) = find_field("keyword") {
            for pair in kw {
                if let PVal::Tuple(t) | PVal::List(t) = pair {
                    if t.len() >= 2 {
                        if let (Some(k), Some(v)) = (t[0].as_str(), t[1].as_str()) {
                            if matches!(k, "text" | "caption" | "tooltip" | "alt") {
                                exprs.push(v);
                            }
                        }
                    }
                }
            }
        }
        for expr in exprs {
            if expr.contains('"') {
                for lit in extract_rpy_quoted_strings(expr) {
                    if !is_renpy_non_text_token(&lit) && is_translatable_text(&lit) {
                        push_extracted(out, seen, &lit, &format!("{fname} ui"));
                    }
                }
            }
        }
    } else if cls.ends_with(".PyCode") {
        if let Some(src) = find_field("source").and_then(|v| v.as_str()) {
            for line in src.lines() {
                if line.contains("Character(") && line.contains('"') {
                    let strs = extract_rpy_quoted_strings(line);
                    if let Some(first) = strs.first() {
                        if !is_renpy_non_text_token(first) && is_translatable_text(first) {
                            push_extracted(out, seen, first, &format!("{fname} char"));
                        }
                    }
                }
            }
        }
    }
}

fn collect_fallback_pickle_strings(
    val: &PVal,
    fname: &str,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) {
    if out.len() >= MAX_TOTAL_ITEMS {
        return;
    }
    match val {
        PVal::Str(s) => {
            if is_clean_text_str(s) && is_safe_code_string(s) {
                push_extracted(out, seen, s, fname);
            }
        }
        PVal::List(items) | PVal::Tuple(items) => {
            for it in items {
                collect_fallback_pickle_strings(it, fname, out, seen);
            }
        }
        PVal::Dict(pairs) => {
            for (k, v) in pairs {
                collect_fallback_pickle_strings(k, fname, out, seen);
                collect_fallback_pickle_strings(v, fname, out, seen);
            }
        }
        _ => {}
    }
}

fn parse_pickle_stream(
    bytes: &[u8],
    capture_renpy: bool,
    fname: &str,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) -> Option<PVal> {
    let mut stack: Vec<PVal> = Vec::new();
    let mut marks: Vec<usize> = Vec::new();
    let mut memo: HashMap<u32, PVal> = HashMap::new();
    let mut next_memo_id: u32 = 0;
    let mut saw_renpy_ast = false;
    let mut i = 0usize;

    while i < bytes.len() && out.len() < MAX_TOTAL_ITEMS {
        let op = bytes[i];
        i += 1;
        match op {
            0x80 => {
                // PROTO
                if i >= bytes.len() {
                    break;
                }
                i += 1;
            }
            0x95 => {
                // FRAME (8 bytes)
                if i + 8 > bytes.len() {
                    break;
                }
                i += 8;
            }
            0x28 => {
                // MARK
                marks.push(stack.len());
            }
            0x30 => {
                // POP
                stack.pop();
            }
            0x31 => {
                // POP_MARK
                if let Some(m) = marks.pop() {
                    stack.truncate(m);
                }
            }
            0x32 => {
                // DUP
                if let Some(top) = stack.last() {
                    stack.push(top.memo_clone());
                }
            }
            0x4e => stack.push(PVal::Other), // NONE
            0x88 => stack.push(PVal::Int(1)), // NEWTRUE
            0x89 => stack.push(PVal::Int(0)), // NEWFALSE
            0x4b => {
                // BININT1
                let Some(&b) = bytes.get(i) else { break };
                i += 1;
                stack.push(PVal::Int(b as i64));
            }
            0x4d => {
                // BININT2
                if i + 2 > bytes.len() {
                    break;
                }
                let v = u16::from_le_bytes([bytes[i], bytes[i + 1]]) as i64;
                i += 2;
                stack.push(PVal::Int(v));
            }
            0x4a => {
                // BININT
                if i + 4 > bytes.len() {
                    break;
                }
                let v = i32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]) as i64;
                i += 4;
                stack.push(PVal::Int(v));
            }
            0x8a => {
                // LONG1
                let Some(&n) = bytes.get(i) else { break };
                i += 1;
                let n = n as usize;
                if i + n > bytes.len() {
                    break;
                }
                let v = decode_pickle_int_le(&bytes[i..i + n]);
                i += n;
                stack.push(PVal::Int(v));
            }
            0x8b => {
                // LONG4
                if i + 4 > bytes.len() {
                    break;
                }
                let n = u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]) as usize;
                i += 4;
                if i + n > bytes.len() {
                    break;
                }
                let v = decode_pickle_int_le(&bytes[i..i + n]);
                i += n;
                stack.push(PVal::Int(v));
            }
            0x49 | 0x4c => {
                // INT / LONG (newline-terminated)
                let Some(line) = read_pickle_line(bytes, &mut i) else {
                    break;
                };
                let s = std::str::from_utf8(line).unwrap_or("0").trim();
                let s = s.strip_suffix('L').unwrap_or(s);
                let v = s.parse::<i64>().unwrap_or(0);
                stack.push(PVal::Int(v));
            }
            0x46 => {
                // FLOAT
                if read_pickle_line(bytes, &mut i).is_none() {
                    break;
                }
                stack.push(PVal::Other);
            }
            0x47 => {
                // BINFLOAT
                if i + 8 > bytes.len() {
                    break;
                }
                i += 8;
                stack.push(PVal::Other);
            }
            0x8c | 0x55 => {
                // SHORT_BINUNICODE / SHORT_BINSTRING (strict UTF-8 only)
                let Some(&len) = bytes.get(i) else { break };
                i += 1;
                let len = len as usize;
                if i + len > bytes.len() {
                    break;
                }
                let val = match std::str::from_utf8(&bytes[i..i + len]) {
                    Ok(s) => PVal::Str(s.to_string()),
                    Err(_) => PVal::Other,
                };
                i += len;
                stack.push(val);
            }
            0x58 | 0x54 => {
                // BINUNICODE / BINSTRING (strict UTF-8 only)
                if i + 4 > bytes.len() {
                    break;
                }
                let len = u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]) as usize;
                i += 4;
                if i + len > bytes.len() {
                    break;
                }
                let val = match std::str::from_utf8(&bytes[i..i + len]) {
                    Ok(s) => PVal::Str(s.to_string()),
                    Err(_) => PVal::Other,
                };
                i += len;
                stack.push(val);
            }
            0x8d => {
                // BINUNICODE8
                if i + 8 > bytes.len() {
                    break;
                }
                let len = read_le_u64(bytes, i).unwrap_or(0) as usize;
                i += 8;
                if i.checked_add(len).is_none_or(|e| e > bytes.len()) {
                    break;
                }
                let val = match std::str::from_utf8(&bytes[i..i + len]) {
                    Ok(s) => PVal::Str(s.to_string()),
                    Err(_) => PVal::Other,
                };
                i += len;
                stack.push(val);
            }
            0x56 | 0x53 => {
                // UNICODE / STRING (newline-terminated)
                let Some(line) = read_pickle_line(bytes, &mut i) else {
                    break;
                };
                let val = match std::str::from_utf8(line) {
                    Ok(s) => {
                        let st = if op == 0x53
                            && s.len() >= 2
                            && ((s.starts_with('\'') && s.ends_with('\''))
                                || (s.starts_with('"') && s.ends_with('"')))
                        {
                            &s[1..s.len() - 1]
                        } else {
                            s
                        };
                        PVal::Str(st.to_string())
                    }
                    Err(_) => PVal::Other,
                };
                stack.push(val);
            }
            0x43 => {
                // SHORT_BINBYTES
                let Some(&len) = bytes.get(i) else { break };
                i += 1;
                let len = len as usize;
                if i + len > bytes.len() {
                    break;
                }
                i += len;
                stack.push(PVal::Other);
            }
            0x42 => {
                // BINBYTES
                if i + 4 > bytes.len() {
                    break;
                }
                let len = u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]) as usize;
                i += 4;
                if i.checked_add(len).is_none_or(|e| e > bytes.len()) {
                    break;
                }
                i += len;
                stack.push(PVal::Other);
            }
            0x8e | 0x96 => {
                // BINBYTES8 / BYTEARRAY8
                if i + 8 > bytes.len() {
                    break;
                }
                let len = read_le_u64(bytes, i).unwrap_or(0) as usize;
                i += 8;
                if i.checked_add(len).is_none_or(|e| e > bytes.len()) {
                    break;
                }
                i += len;
                stack.push(PVal::Other);
            }
            0x97 | 0x98 => {
                // NEXT_BUFFER / READONLY_BUFFER
                stack.push(PVal::Other);
            }
            0x5d => stack.push(PVal::List(Vec::new())), // EMPTY_LIST
            0x6c => {
                // LIST
                let Some(m) = marks.pop() else { break };
                let items = stack.drain(m..).collect();
                stack.push(PVal::List(items));
            }
            0x61 => {
                // APPEND
                let Some(v) = stack.pop() else { break };
                if let Some(PVal::List(list)) = stack.last_mut() {
                    list.push(v);
                }
            }
            0x65 => {
                // APPENDS
                let Some(m) = marks.pop() else { break };
                let tail: Vec<PVal> = stack.drain(m..).collect();
                if let Some(PVal::List(list)) = stack.last_mut() {
                    list.extend(tail);
                }
            }
            0x29 => stack.push(PVal::Tuple(Vec::new())), // EMPTY_TUPLE
            0x74 => {
                // TUPLE
                let Some(m) = marks.pop() else { break };
                let items = stack.drain(m..).collect();
                stack.push(PVal::Tuple(items));
            }
            0x85 => {
                let Some(a) = stack.pop() else { break };
                stack.push(PVal::Tuple(vec![a]));
            }
            0x86 => {
                let Some(b) = stack.pop() else { break };
                let Some(a) = stack.pop() else { break };
                stack.push(PVal::Tuple(vec![a, b]));
            }
            0x87 => {
                let Some(c) = stack.pop() else { break };
                let Some(b) = stack.pop() else { break };
                let Some(a) = stack.pop() else { break };
                stack.push(PVal::Tuple(vec![a, b, c]));
            }
            0x7d => stack.push(PVal::Dict(Vec::new())), // EMPTY_DICT
            0x64 => {
                // DICT
                let Some(m) = marks.pop() else { break };
                let flat: Vec<PVal> = stack.drain(m..).collect();
                let mut pairs = Vec::with_capacity(flat.len() / 2);
                let mut it = flat.into_iter();
                while let (Some(k), Some(v)) = (it.next(), it.next()) {
                    pairs.push((k, v));
                }
                stack.push(PVal::Dict(pairs));
            }
            0x73 => {
                // SETITEM
                let Some(v) = stack.pop() else { break };
                let Some(k) = stack.pop() else { break };
                if let Some(PVal::Dict(d)) = stack.last_mut() {
                    d.push((k, v));
                }
            }
            0x75 => {
                // SETITEMS
                let Some(m) = marks.pop() else { break };
                let flat: Vec<PVal> = stack.drain(m..).collect();
                if let Some(PVal::Dict(d)) = stack.last_mut() {
                    let mut it = flat.into_iter();
                    while let (Some(k), Some(v)) = (it.next(), it.next()) {
                        d.push((k, v));
                    }
                }
            }
            0x8f => stack.push(PVal::List(Vec::new())), // EMPTY_SET
            0x90 => {
                // ADDITEMS
                let Some(m) = marks.pop() else { break };
                let tail: Vec<PVal> = stack.drain(m..).collect();
                if let Some(PVal::List(list)) = stack.last_mut() {
                    list.extend(tail);
                }
            }
            0x91 => {
                // FROZENSET
                let Some(m) = marks.pop() else { break };
                let items = stack.drain(m..).collect();
                stack.push(PVal::Tuple(items));
            }
            0x71 => {
                // BINPUT
                let Some(&id) = bytes.get(i) else { break };
                i += 1;
                if let Some(top) = stack.last() {
                    memo.insert(id as u32, top.memo_clone());
                }
            }
            0x72 => {
                // LONG_BINPUT
                if i + 4 > bytes.len() {
                    break;
                }
                let id = u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
                i += 4;
                if let Some(top) = stack.last() {
                    memo.insert(id, top.memo_clone());
                }
            }
            0x70 => {
                // PUT
                let Some(line) = read_pickle_line(bytes, &mut i) else {
                    break;
                };
                if let Ok(id) = std::str::from_utf8(line).unwrap_or("0").trim().parse::<u32>() {
                    if let Some(top) = stack.last() {
                        memo.insert(id, top.memo_clone());
                    }
                }
            }
            0x94 => {
                // MEMOIZE
                if let Some(top) = stack.last() {
                    memo.insert(next_memo_id, top.memo_clone());
                    next_memo_id = next_memo_id.saturating_add(1);
                }
            }
            0x68 => {
                // BINGET
                let Some(&id) = bytes.get(i) else { break };
                i += 1;
                stack.push(memo.get(&(id as u32)).cloned().unwrap_or(PVal::Other));
            }
            0x6a => {
                // LONG_BINGET
                if i + 4 > bytes.len() {
                    break;
                }
                let id = u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
                i += 4;
                stack.push(memo.get(&id).cloned().unwrap_or(PVal::Other));
            }
            0x67 => {
                // GET
                let Some(line) = read_pickle_line(bytes, &mut i) else {
                    break;
                };
                let id = std::str::from_utf8(line)
                    .unwrap_or("0")
                    .trim()
                    .parse::<u32>()
                    .unwrap_or(u32::MAX);
                stack.push(memo.get(&id).cloned().unwrap_or(PVal::Other));
            }
            0x63 => {
                // GLOBAL
                let Some(m_bytes) = read_pickle_line(bytes, &mut i) else {
                    break;
                };
                let Some(n_bytes) = read_pickle_line(bytes, &mut i) else {
                    break;
                };
                let m = std::str::from_utf8(m_bytes).unwrap_or("");
                let n = std::str::from_utf8(n_bytes).unwrap_or("");
                stack.push(PVal::Global(format!("{m}.{n}")));
            }
            0x93 => {
                // STACK_GLOBAL
                let Some(name) = stack.pop() else { break };
                let Some(module) = stack.pop() else { break };
                let m = module.as_str().unwrap_or("");
                let n = name.as_str().unwrap_or("");
                stack.push(PVal::Global(format!("{m}.{n}")));
            }
            0x69 => {
                // INST
                let Some(m_bytes) = read_pickle_line(bytes, &mut i) else {
                    break;
                };
                let Some(n_bytes) = read_pickle_line(bytes, &mut i) else {
                    break;
                };
                let Some(m) = marks.pop() else { break };
                stack.truncate(m);
                let mod_s = std::str::from_utf8(m_bytes).unwrap_or("");
                let name_s = std::str::from_utf8(n_bytes).unwrap_or("");
                stack.push(PVal::ObjClass(format!("{mod_s}.{name_s}")));
            }
            0x6f => {
                // OBJ
                let Some(m) = marks.pop() else { break };
                let cls_name = stack
                    .get(m)
                    .and_then(|v| match v {
                        PVal::Global(g) | PVal::ObjClass(g) => Some(g.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                stack.truncate(m);
                if cls_name.is_empty() {
                    stack.push(PVal::Other);
                } else {
                    stack.push(PVal::ObjClass(cls_name));
                }
            }
            0x81 => {
                // NEWOBJ
                let Some(_args) = stack.pop() else { break };
                let Some(cls) = stack.pop() else { break };
                match cls {
                    PVal::Global(g) | PVal::ObjClass(g) => stack.push(PVal::ObjClass(g)),
                    _ => stack.push(PVal::Other),
                }
            }
            0x92 => {
                // NEWOBJ_EX
                let Some(_kwargs) = stack.pop() else { break };
                let Some(_args) = stack.pop() else { break };
                let Some(cls) = stack.pop() else { break };
                match cls {
                    PVal::Global(g) | PVal::ObjClass(g) => stack.push(PVal::ObjClass(g)),
                    _ => stack.push(PVal::Other),
                }
            }
            0x52 => {
                // REDUCE
                let Some(_args) = stack.pop() else { break };
                let Some(func) = stack.pop() else { break };
                match func {
                    PVal::Global(g) | PVal::ObjClass(g) => stack.push(PVal::ObjClass(g)),
                    _ => stack.push(PVal::Other),
                }
            }
            0x62 => {
                // BUILD
                let Some(state) = stack.pop() else { break };
                if let Some(top) = stack.last_mut() {
                    if capture_renpy {
                        if let PVal::ObjClass(cls) = top {
                            if cls.starts_with("renpy.") {
                                saw_renpy_ast = true;
                            }
                            extract_renpy_ast_state(cls, &state, fname, out, seen);
                            *top = PVal::Other;
                        }
                    } else if matches!(top, PVal::ObjClass(_)) {
                        *top = PVal::Other;
                    }
                }
            }
            0x82 => {
                if i >= bytes.len() {
                    break;
                }
                i += 1;
                stack.push(PVal::Other);
            }
            0x83 => {
                if i + 2 > bytes.len() {
                    break;
                }
                i += 2;
                stack.push(PVal::Other);
            }
            0x84 => {
                if i + 4 > bytes.len() {
                    break;
                }
                i += 4;
                stack.push(PVal::Other);
            }
            0x50 => {
                if read_pickle_line(bytes, &mut i).is_none() {
                    break;
                }
                stack.push(PVal::Other);
            }
            0x51 => {
                let _ = stack.pop();
                stack.push(PVal::Other);
            }
            0x2e => {
                // STOP
                break;
            }
            _ => {
                // Unknown opcode: stop cleanly rather than scanning mid-payload bytes.
                break;
            }
        }
    }

    let root = stack.pop();
    if capture_renpy && !saw_renpy_ast {
        if let Some(ref val) = root {
            collect_fallback_pickle_strings(val, fname, out, seen);
        }
    }
    root
}

fn extract_rpyc_bytes(
    bytes: &[u8],
    fname: &str,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) {
    let compressed = if bytes.starts_with(b"RENPY RPC2") {
        // Header: 10 bytes magic, then repeated (slot: u32, start: u32, length: u32)
        let mut pos = 10usize;
        let mut slot1: Option<(usize, usize)> = None;
        while pos + 12 <= bytes.len() {
            let slot = u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]);
            let start =
                u32::from_le_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]])
                    as usize;
            let length = u32::from_le_bytes([
                bytes[pos + 8],
                bytes[pos + 9],
                bytes[pos + 10],
                bytes[pos + 11],
            ]) as usize;
            pos += 12;
            if slot == 0 {
                break;
            }
            if slot == 1 && start.checked_add(length).is_some_and(|e| e <= bytes.len()) {
                slot1 = Some((start, length));
                break;
            }
        }
        slot1.map(|(s, l)| &bytes[s..s + l])
    } else if bytes.len() > 2 && bytes[0] == 0x78 {
        Some(bytes)
    } else {
        None
    };

    if let Some(comp) = compressed {
        if let Some(pickle_bytes) = zlib_decompress(comp) {
            parse_pickle_stream(&pickle_bytes, true, fname, out, seen);
        }
    }
}

fn normalize_rpy_stem(path_or_rel: &str) -> String {
    let norm = path_or_rel.replace('\\', "/").to_ascii_lowercase();
    norm.strip_suffix(".rpyc")
        .or_else(|| norm.strip_suffix(".rpy"))
        .unwrap_or(&norm)
        .to_string()
}

fn extract_rpa_archive(
    rpa_path: &Path,
    rpy_stems: &mut HashSet<String>,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) {
    let Ok(mut f) = File::open(rpa_path) else {
        return;
    };
    let mut header_buf = [0u8; 64];
    let Ok(n) = f.read(&mut header_buf) else {
        return;
    };
    let header_line = String::from_utf8_lossy(&header_buf[..n]);
    let Some(first_line) = header_line.lines().next() else {
        return;
    };
    let parts: Vec<&str> = first_line.split_whitespace().collect();
    let (offset, key) = if parts.first() == Some(&"RPA-3.0") && parts.len() >= 3 {
        let Ok(off) = u64::from_str_radix(parts[1], 16) else {
            return;
        };
        let Ok(k) = u64::from_str_radix(parts[2], 16) else {
            return;
        };
        (off, k)
    } else if parts.first() == Some(&"RPA-2.0") && parts.len() >= 2 {
        let Ok(off) = u64::from_str_radix(parts[1], 16) else {
            return;
        };
        (off, 0u64)
    } else {
        return;
    };

    if f.seek(SeekFrom::Start(offset)).is_err() {
        return;
    }
    let mut compressed_idx = Vec::new();
    if (&mut f)
        .take(MAX_ENTRY_BYTES as u64)
        .read_to_end(&mut compressed_idx)
        .is_err()
    {
        return;
    }
    let Some(idx_pickle) = zlib_decompress(&compressed_idx) else {
        return;
    };

    let mut dummy_out = Vec::new();
    let mut dummy_seen = HashSet::new();
    let Some(PVal::Dict(pairs)) = parse_pickle_stream(&idx_pickle, false, "", &mut dummy_out, &mut dummy_seen)
    else {
        return;
    };

    let mut entries: Vec<(String, u64, u64)> = Vec::new();
    for (k, v) in pairs {
        let Some(name) = k.as_str() else {
            continue;
        };
        let PVal::List(segs) = v else {
            continue;
        };
        let Some(first) = segs.first() else {
            continue;
        };
        let (off, sz) = match first {
            PVal::Tuple(t) | PVal::List(t) if t.len() >= 2 => match (&t[0], &t[1]) {
                (PVal::Int(o), PVal::Int(s)) => ((*o as u64) ^ key, (*s as u64) ^ key),
                _ => continue,
            },
            _ => continue,
        };
        entries.push((name.to_string(), off, sz));
    }

    // Pass 1: .rpy sources first, recording stems to avoid redundant .rpyc parsing
    let mut rpyc_pending: Vec<(String, u64, u64)> = Vec::new();
    for (name, off, sz) in entries {
        if out.len() >= MAX_TOTAL_ITEMS {
            break;
        }
        let low = name.to_ascii_lowercase();
        if low.starts_with("tl/") || sz == 0 || sz as usize > MAX_ENTRY_BYTES {
            continue;
        }
        if low.ends_with(".rpy") {
            rpy_stems.insert(normalize_rpy_stem(&name));
            if f.seek(SeekFrom::Start(off)).is_err() {
                continue;
            }
            let mut buf = vec![0u8; sz as usize];
            if f.read_exact(&mut buf).is_err() {
                continue;
            }
            let txt = decode_bytes_smart(&buf);
            extract_renpy_text_lines(&txt, &name, out, seen);
        } else if low.ends_with(".rpyc") {
            rpyc_pending.push((name, off, sz));
        }
    }

    // Pass 2: .rpyc only when matching .rpy source does not exist
    for (name, off, sz) in rpyc_pending {
        if out.len() >= MAX_TOTAL_ITEMS {
            break;
        }
        if rpy_stems.contains(&normalize_rpy_stem(&name)) {
            continue;
        }
        if f.seek(SeekFrom::Start(off)).is_err() {
            continue;
        }
        let mut buf = vec![0u8; sz as usize];
        if f.read_exact(&mut buf).is_err() {
            continue;
        }
        extract_rpyc_bytes(&buf, &name, out, seen);
    }
}

pub fn extract_renpy_deep(game_dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut rpy_stems = HashSet::new();
    let game_sub = game_dir.join("game");
    if !game_sub.is_dir() {
        return out;
    }

    let mut rpy_files = Vec::new();
    collect_files_recursive(&game_sub, "rpy", &mut rpy_files, Some("tl"));
    rpy_files.sort();
    for file in rpy_files {
        let rel = file
            .strip_prefix(&game_sub)
            .ok()
            .and_then(|p| p.to_str())
            .unwrap_or("script.rpy")
            .to_string();
        rpy_stems.insert(normalize_rpy_stem(&rel));
        if let Some(raw) = read_text_smart(&file) {
            extract_renpy_text_lines(&raw, &rel, &mut out, &mut seen);
        }
    }

    let mut rpyc_files = Vec::new();
    collect_files_recursive(&game_sub, "rpyc", &mut rpyc_files, Some("tl"));
    rpyc_files.sort();
    for file in rpyc_files {
        let rel = file
            .strip_prefix(&game_sub)
            .ok()
            .and_then(|p| p.to_str())
            .unwrap_or("script.rpyc")
            .to_string();
        if rpy_stems.contains(&normalize_rpy_stem(&rel)) {
            continue;
        }
        if let Ok(bytes) = fs::read(&file) {
            extract_rpyc_bytes(&bytes, &rel, &mut out, &mut seen);
        }
    }

    let mut rpa_files = Vec::new();
    collect_files_recursive(&game_sub, "rpa", &mut rpa_files, None);
    rpa_files.sort();
    for rpa in rpa_files {
        extract_rpa_archive(&rpa, &mut rpy_stems, &mut out, &mut seen);
    }

    out
}

// ---------- Tyrano / WebShell: .ks + others/*.js + Electron app.asar ----------

fn extract_tyrano_ks_str(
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
            if let Some(txt) = extract_quoted_attr(t, "text") {
                push_extracted(out, seen, &txt, &format!("{fname} glink"));
            }
            if let Some(name) = extract_quoted_attr(t, "name") {
                if t.contains("chara_ptext") {
                    push_extracted(out, seen, &name, &format!("{fname} speaker"));
                }
            }
            if t.contains("chara_new") {
                if let Some(jname) = extract_quoted_attr(t, "jname") {
                    push_extracted(out, seen, &jname, &format!("{fname} chara"));
                }
            }
            if t.starts_with('@') {
                continue;
            }
        }
        let plain = strip_tyrano_inline_tags(t);
        if is_translatable_text(&plain) {
            push_extracted(out, seen, t, fname);
        }
    }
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
    let is_js = low.contains("data/others/") && low.ends_with(".js");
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

fn extract_asar_archive(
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
        if let Some(src) = read_text_smart(&jf) {
            extract_js_string_literals(&src, &format!("TyranoJS:{fname}"), &mut out, &mut seen);
        }
    }

    let asar = game_dir.join("resources").join("app.asar");
    if asar.is_file() {
        extract_asar_archive(&asar, &mut out, &mut seen);
    }

    out
}

// ---------- KiriKiri 2 / Z: Multi-encoding .ks/.tjs/.scn + XP3 (incl. CONTINUE & embedded EXE) ----------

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

fn read_le_u64(data: &[u8], pos: usize) -> Option<u64> {
    let slice = data.get(pos..pos + 8)?;
    Some(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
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

fn extract_xp3_at_offset(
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

fn extract_krkr_deep_with_meta(game_dir: &Path) -> (Vec<(String, String)>, Vec<String>, usize) {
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

// ---------- SRPG Studio: Plugin/*.js + data.dts length-prefixed UTF-16LE scan ----------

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

fn scan_srpg_dts_strings(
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

pub fn extract_srpg_static(game_dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    let plugin_dir = game_dir.join("Plugin");
    if plugin_dir.is_dir() {
        let mut js_files = Vec::new();
        collect_files_recursive(&plugin_dir, "js", &mut js_files, None);
        js_files.sort();
        for jf in js_files.into_iter().take(250) {
            let fname = jf
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("plugin.js")
                .to_string();
            if let Some(src) = read_text_smart(&jf) {
                extract_js_string_literals(&src, &format!("SRPGPlugin:{fname}"), &mut out, &mut seen);
            }
        }
    }

    let dts = game_dir.join("data.dts");
    if dts.is_file() {
        if let Ok(f) = File::open(&dts) {
            let mut buf = Vec::new();
            let _ = f.take(128 * 1024 * 1024).read_to_end(&mut buf);
            scan_srpg_dts_strings(&buf, "SRPG.dts", &mut out, &mut seen);
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;
    use uuid::Uuid;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(prefix: &str) -> Self {
            let p = std::env::temp_dir().join(format!("okm_ext_{prefix}_{}", Uuid::new_v4().simple()));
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
    fn rgssad_v3_and_ruby_marshal_extracts_items_and_scripts() {
        let dir = TempDir::new("rgss");
        // Build Ruby Marshal 4.8 array: ["薬草", zlib("msg = \"魔法の剣\"")]
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(b"msg = \"\xE9\xAD\x94\xE6\xB3\x95\xE3\x81\xAE\xE5\x89\xA3\"")
            .unwrap();
        let z_script = enc.finish().unwrap();

        let mut marshal_items = vec![0x04u8, 0x08, b'[', 0x06, b'"', 0x0b];
        marshal_items.extend_from_slice("薬草".as_bytes()); // 6 bytes -> fixnum 6+5=11=0x0b

        let mut marshal_scripts = vec![0x04u8, 0x08, b'[', 0x06, b'"'];
        let zlen_fix = (z_script.len() + 5) as u8;
        marshal_scripts.push(zlen_fix);
        marshal_scripts.extend_from_slice(&z_script);

        // Encrypt into RGSSAD v3
        let seed = 0x1234_5678u32;
        let key = seed.wrapping_mul(9).wrapping_add(3);
        let mut archive = Vec::new();
        archive.extend_from_slice(b"RGSSAD\0\x03");
        archive.extend_from_slice(&seed.to_le_bytes());

        let name1 = b"Data/Items.rvdata2";
        let name2 = b"Data/Scripts.rvdata2";
        let header_size = (16 + name1.len()) + (16 + name2.len()) + 4;
        let off1 = (8 + 4 + header_size) as u32;
        let off2 = off1 + marshal_items.len() as u32;
        let k1 = 0x1111_2222u32;
        let k2 = 0x3333_4444u32;

        for (nm, off, sz, ek) in [
            (name1.as_slice(), off1, marshal_items.len() as u32, k1),
            (name2.as_slice(), off2, marshal_scripts.len() as u32, k2),
        ] {
            archive.extend_from_slice(&(off ^ key).to_le_bytes());
            archive.extend_from_slice(&(sz ^ key).to_le_bytes());
            archive.extend_from_slice(&(ek ^ key).to_le_bytes());
            archive.extend_from_slice(&((nm.len() as u32) ^ key).to_le_bytes());
            let kb = key.to_le_bytes();
            for (idx, &b) in nm.iter().enumerate() {
                archive.push(b ^ kb[idx % 4]);
            }
        }
        archive.extend_from_slice(&(0u32 ^ key).to_le_bytes());

        let mut p1 = marshal_items;
        let mut ek1 = k1;
        rgss_xor_bytes(&mut p1, &mut ek1);
        archive.extend_from_slice(&p1);

        let mut p2 = marshal_scripts;
        let mut ek2 = k2;
        rgss_xor_bytes(&mut p2, &mut ek2);
        archive.extend_from_slice(&p2);

        fs::write(dir.0.join("Game.rgss3a"), &archive).unwrap();

        let extracted = extract_rgss_static(&dir.0);
        let set: HashSet<String> = extracted.into_iter().map(|(o, _)| o).collect();
        assert!(set.contains("薬草"));
        assert!(set.contains("魔法の剣"));
    }

    #[test]
    fn wolf_krkr_tyrano_renpy_srpg_deep_extractors_work() {
        let dir = TempDir::new("all_engines");

        // 1. WOLF length-prefixed UTF-8/Shift-JIS .dat
        let wolf_dir = dir.0.join("wolf").join("Data").join("BasicData");
        fs::create_dir_all(&wolf_dir).unwrap();
        let wtext = b"\xE5\x8B\x87\xE8\x80\x85\xE3\x81\xAE\xE5\x89\xA3\0";
        let mut wdat = vec![0xAAu8, 0xBB];
        wdat.extend_from_slice(&(wtext.len() as u32).to_le_bytes());
        wdat.extend_from_slice(wtext);
        fs::write(wolf_dir.join("DataBase.dat"), &wdat).unwrap();
        let wset: HashSet<String> = extract_wolf_static(&dir.0.join("wolf"))
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        assert!(wset.contains("勇者の剣"));

        // 2. KiriKiri UTF-16LE BOM .ks + unencrypted .xp3
        let kr_dir = dir.0.join("krkr");
        fs::create_dir_all(&kr_dir).unwrap();
        let mut u16_ks = vec![0xFFu8, 0xFE];
        for ch in "吉里吉里UTF16の台詞\n".encode_utf16() {
            u16_ks.extend_from_slice(&ch.to_le_bytes());
        }
        fs::write(kr_dir.join("u16.ks"), &u16_ks).unwrap();
        // Build minimal unencrypted XP3
        let ks_body = "アーカイブ内台詞\n".as_bytes();
        let mut idx_chunk = Vec::new();
        let name_u16: Vec<u16> = "scenario/inner.ks".encode_utf16().collect();
        let mut info_sub = Vec::new();
        info_sub.extend_from_slice(&0u32.to_le_bytes());
        info_sub.extend_from_slice(&(ks_body.len() as u64).to_le_bytes());
        info_sub.extend_from_slice(&(ks_body.len() as u64).to_le_bytes());
        info_sub.extend_from_slice(&(name_u16.len() as u16).to_le_bytes());
        for u in name_u16 {
            info_sub.extend_from_slice(&u.to_le_bytes());
        }
        let mut segm_sub = Vec::new();
        segm_sub.extend_from_slice(&0u32.to_le_bytes());
        segm_sub.extend_from_slice(&(19u64).to_le_bytes());
        segm_sub.extend_from_slice(&(ks_body.len() as u64).to_le_bytes());
        segm_sub.extend_from_slice(&(ks_body.len() as u64).to_le_bytes());
        let mut file_body = Vec::new();
        file_body.extend_from_slice(b"info");
        file_body.extend_from_slice(&(info_sub.len() as u64).to_le_bytes());
        file_body.extend_from_slice(&info_sub);
        file_body.extend_from_slice(b"segm");
        file_body.extend_from_slice(&(segm_sub.len() as u64).to_le_bytes());
        file_body.extend_from_slice(&segm_sub);
        idx_chunk.extend_from_slice(b"File");
        idx_chunk.extend_from_slice(&(file_body.len() as u64).to_le_bytes());
        idx_chunk.extend_from_slice(&file_body);

        let mut xp3 = Vec::new();
        xp3.extend_from_slice(b"XP3\r\n \n\x1a\x8bg\x01");
        let idx_off = 19u64 + ks_body.len() as u64;
        xp3.extend_from_slice(&idx_off.to_le_bytes());
        xp3.extend_from_slice(ks_body);
        xp3.push(0); // uncompressed index
        xp3.extend_from_slice(&(idx_chunk.len() as u64).to_le_bytes());
        xp3.extend_from_slice(&idx_chunk);
        fs::write(kr_dir.join("data.xp3"), &xp3).unwrap();
        let krset: HashSet<String> = extract_krkr_deep(&kr_dir).into_iter().map(|(o, _)| o).collect();
        assert!(krset.contains("吉里吉里UTF16の台詞"));
        assert!(krset.contains("アーカイブ内台詞"));

        // 3. Tyrano app.asar
        let ty_res = dir.0.join("tyrano").join("resources");
        fs::create_dir_all(&ty_res).unwrap();
        let asar_ks = "ASAR内シナリオ台詞[p]\n".as_bytes();
        let asar_json = format!(
            r#"{{"files":{{"data":{{"files":{{"scenario":{{"files":{{"first.ks":{{"size":{},"offset":"0"}}}}}}}}}}}}}}"#,
            asar_ks.len()
        );
        let jbytes = asar_json.as_bytes();
        let mut asar = Vec::new();
        asar.extend_from_slice(&4u32.to_le_bytes());
        asar.extend_from_slice(&(jbytes.len() as u32 + 8).to_le_bytes());
        asar.extend_from_slice(&(jbytes.len() as u32 + 4).to_le_bytes());
        asar.extend_from_slice(&(jbytes.len() as u32).to_le_bytes());
        asar.extend_from_slice(jbytes);
        asar.extend_from_slice(asar_ks);
        fs::write(ty_res.join("app.asar"), &asar).unwrap();
        let tyset: HashSet<String> = extract_tyrano_deep(&dir.0.join("tyrano"))
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        assert!(tyset.contains("ASAR内シナリオ台詞[p]"));

        // 4. Ren'Py .rpyc
        let rp_game = dir.0.join("renpy").join("game");
        fs::create_dir_all(&rp_game).unwrap();
        let rmsg = "コンパイル済み台詞".as_bytes();
        let mut pkl = vec![0x80, 0x04, 0x8c, rmsg.len() as u8];
        pkl.extend_from_slice(rmsg);
        pkl.push(b'.');
        let mut z_pkl = ZlibEncoder::new(Vec::new(), Compression::default());
        z_pkl.write_all(&pkl).unwrap();
        let z_bytes = z_pkl.finish().unwrap();
        let mut rpyc = Vec::new();
        rpyc.extend_from_slice(b"RENPY RPC2");
        rpyc.extend_from_slice(&1u32.to_le_bytes());
        rpyc.extend_from_slice(&(10u32 + 24).to_le_bytes());
        rpyc.extend_from_slice(&(z_bytes.len() as u32).to_le_bytes());
        rpyc.extend_from_slice(&0u32.to_le_bytes());
        rpyc.extend_from_slice(&0u32.to_le_bytes());
        rpyc.extend_from_slice(&0u32.to_le_bytes());
        rpyc.extend_from_slice(&z_bytes);
        fs::write(rp_game.join("script.rpyc"), &rpyc).unwrap();
        let rpset: HashSet<String> = extract_renpy_deep(&dir.0.join("renpy"))
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        assert!(rpset.contains("コンパイル済み台詞"));

        // 5. SRPG Studio data.dts length-prefixed UTF-16LE + Plugin/*.js (no binary mojibake)
        let srpg_dir = dir.0.join("srpg");
        let srpg_plug = srpg_dir.join("Plugin");
        fs::create_dir_all(&srpg_plug).unwrap();
        fs::write(srpg_plug.join("custom.js"), "var label = \"SRPGプラグイン\";\n").unwrap();
        let mut dts = Vec::new();
        dts.extend_from_slice(b"SDTS"); // binary magic ("䑓協" in naive UTF-16LE!)
        dts.extend_from_slice(&0u32.to_le_bytes()); // enc_flag = 0
        dts.extend_from_slice(&[0x37, 0x00, 0x97, 0x7b, 0x37, 0x00, 0x42, 0x57]); // noise bytes
        let sword_u16: Vec<u16> = "鉄の剣".encode_utf16().collect();
        let byte_len = ((sword_u16.len() + 1) * 2) as u32;
        dts.extend_from_slice(&byte_len.to_le_bytes());
        for ch in sword_u16 {
            dts.extend_from_slice(&ch.to_le_bytes());
        }
        dts.extend_from_slice(&[0, 0]);
        fs::write(srpg_dir.join("data.dts"), &dts).unwrap();
        let srset: HashSet<String> = extract_srpg_static(&srpg_dir)
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        assert!(srset.contains("SRPGプラグイン"));
        assert!(srset.contains("鉄の剣"));
        assert!(!srset.contains("䑓協"));
    }

    #[test]
    fn krkr_xp3_v2_continue_and_embedded_exe_extracts_cleanly() {
        let dir = TempDir::new("krkr_v2_exe");
        let pe_stub = vec![b'M', b'Z', 0x90, 0x00, 0x03, 0x00, 0x00, 0x00];
        let mut payload = Vec::new();
        payload.extend_from_slice(&pe_stub);
        payload.resize(512, 0u8); // XP3 starts at offset 512 inside Game.exe

        let ks_plain = "@glink text=\"選択する\"\n*label1\nこんにちは、世界。[p]\n".as_bytes();
        let enc_dummy = b"ENCRYPTED_GARBAGE_BYTES";

        // Build File chunks: 1 unencrypted .ks + 1 protected (0x8000_0000) .ks
        let mut idx_chunk = Vec::new();
        let make_file_chunk = |fname: &str, enc_flag: u32, rel_off: u64, sz: u64| -> Vec<u8> {
            let name_u16: Vec<u16> = fname.encode_utf16().collect();
            let mut info_sub = Vec::new();
            info_sub.extend_from_slice(&enc_flag.to_le_bytes());
            info_sub.extend_from_slice(&sz.to_le_bytes());
            info_sub.extend_from_slice(&sz.to_le_bytes());
            info_sub.extend_from_slice(&(name_u16.len() as u16).to_le_bytes());
            for u in name_u16 {
                info_sub.extend_from_slice(&u.to_le_bytes());
            }
            let mut segm_sub = Vec::new();
            segm_sub.extend_from_slice(&0u32.to_le_bytes());
            segm_sub.extend_from_slice(&rel_off.to_le_bytes());
            segm_sub.extend_from_slice(&sz.to_le_bytes());
            segm_sub.extend_from_slice(&sz.to_le_bytes());
            let mut file_body = Vec::new();
            file_body.extend_from_slice(b"info");
            file_body.extend_from_slice(&(info_sub.len() as u64).to_le_bytes());
            file_body.extend_from_slice(&info_sub);
            file_body.extend_from_slice(b"segm");
            file_body.extend_from_slice(&(segm_sub.len() as u64).to_le_bytes());
            file_body.extend_from_slice(&segm_sub);
            let mut out = Vec::new();
            out.extend_from_slice(b"File");
            out.extend_from_slice(&(file_body.len() as u64).to_le_bytes());
            out.extend_from_slice(&file_body);
            out
        };

        let file1_off = 19u64;
        let file2_off = file1_off + ks_plain.len() as u64;
        idx_chunk.extend_from_slice(&make_file_chunk("scenario/first.ks", 0, file1_off, ks_plain.len() as u64));
        idx_chunk.extend_from_slice(&make_file_chunk("scenario/secret.ks", 0x8000_0000, file2_off, enc_dummy.len() as u64));

        // TVP_XP3_INDEX_CONTINUE hop at end of data -> points to actual uncompressed index
        let cont_off = file2_off + enc_dummy.len() as u64;
        let real_idx_off = cont_off + 17u64; // 1 byte flag(0x80) + 16 bytes (u64 size + u64 next_off)

        payload.extend_from_slice(b"XP3\r\n \n\x1a\x8bg\x01");
        payload.extend_from_slice(&cont_off.to_le_bytes());
        payload.extend_from_slice(ks_plain);
        payload.extend_from_slice(enc_dummy);
        payload.push(0x80); // TVP_XP3_INDEX_CONTINUE
        payload.extend_from_slice(&0u64.to_le_bytes());
        payload.extend_from_slice(&real_idx_off.to_le_bytes());
        payload.push(0x00); // uncompressed index
        payload.extend_from_slice(&(idx_chunk.len() as u64).to_le_bytes());
        payload.extend_from_slice(&idx_chunk);

        fs::write(dir.0.join("Game.exe"), &payload).unwrap();

        let extracted: HashSet<String> = extract_krkr_deep(&dir.0)
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        assert!(extracted.contains("こんにちは、世界。"));
        assert!(extracted.contains("選択する"));
        assert!(!extracted.iter().any(|s| s.contains("ENCRYPTED")));

        let (names, enc_cnt) = inspect_krkr_xp3_scripts(&dir.0);
        assert_eq!(enc_cnt, 1);
        assert!(names.contains(&"scenario/first.ks".to_string()));
        assert!(names.contains(&"scenario/secret.ks".to_string()));
    }

    #[test]
    fn renpy_rpyc_pickle_ast_and_rpy_dedup_no_mojibake() {
        let dir = TempDir::new("renpy_ast");
        let game = dir.0.join("game");
        fs::create_dir_all(&game).unwrap();

        // Build pickle protocol 2: renpy.ast.Say with {"what": "The garden is being upgraded.", "who": "None"}
        // Include BININT with bytes 0x58 ('X'), 0x8c, 0x55 ('U') that naive scanner used to misdecode!
        let mut pkl = vec![0x80, 0x02];
        pkl.extend_from_slice(b"crenpy.ast\nSay\n");
        pkl.push(0x29); // EMPTY_TUPLE
        pkl.push(0x81); // NEWOBJ
        pkl.push(0x7d); // EMPTY_DICT
        // "linenumber": 0x8c585501 (BININT) -> bytes include 0x8c, 0x58, 0x55!
        pkl.push(0x8c);
        pkl.push(10);
        pkl.extend_from_slice(b"linenumber");
        pkl.push(0x4a); // BININT
        pkl.extend_from_slice(&0x0155_588ci32.to_le_bytes());
        pkl.push(0x73); // SETITEM
        // "what": "The garden is being upgraded."
        pkl.push(0x8c);
        pkl.push(4);
        pkl.extend_from_slice(b"what");
        let msg = b"The garden is being upgraded.";
        pkl.push(0x8c);
        pkl.push(msg.len() as u8);
        pkl.extend_from_slice(msg);
        pkl.push(0x73); // SETITEM
        pkl.push(0x62); // BUILD
        pkl.push(0x2e); // STOP

        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&pkl).unwrap();
        let z = enc.finish().unwrap();

        let make_rpyc = |zbytes: &[u8]| -> Vec<u8> {
            let mut r = Vec::new();
            r.extend_from_slice(b"RENPY RPC2");
            r.extend_from_slice(&1u32.to_le_bytes());
            r.extend_from_slice(&(10u32 + 24).to_le_bytes());
            r.extend_from_slice(&(zbytes.len() as u32).to_le_bytes());
            r.extend_from_slice(&0u32.to_le_bytes());
            r.extend_from_slice(&0u32.to_le_bytes());
            r.extend_from_slice(&0u32.to_le_bytes());
            r.extend_from_slice(zbytes);
            r
        };

        // 1. compiled_only.rpyc (no .rpy sibling) -> extracts clean Say.what, NO mojibake
        fs::write(game.join("compiled_only.rpyc"), make_rpyc(&z)).unwrap();

        // 2. both.rpy + both.rpyc -> both.rpyc must be skipped in favor of both.rpy!
        fs::write(game.join("both.rpy"), "e \"From RPY source\"\n").unwrap();
        fs::write(game.join("both.rpyc"), make_rpyc(&z)).unwrap();

        let items = extract_renpy_deep(&dir.0);
        let texts: HashSet<String> = items.iter().map(|(o, _)| o.clone()).collect();
        assert!(texts.contains("The garden is being upgraded."));
        assert!(texts.contains("From RPY source"));
        for (orig, _) in &items {
            assert!(is_clean_text_str(orig), "Unexpected garbled entry: {orig:?}");
            assert!(!orig.contains("renpy.ast"));
        }
    }
}
