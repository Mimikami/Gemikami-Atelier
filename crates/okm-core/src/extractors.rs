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

const MAX_ENTRY_BYTES: usize = 32 * 1024 * 1024;
const MAX_TOTAL_ITEMS: usize = 80_000;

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

fn is_rgss_script_noise(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return true;
    }
    if (t.starts_with('/') && t.ends_with('/') && t.len() >= 3)
        || (t.starts_with('<') && t.ends_with('>') && t.contains('='))
        || t.starts_with(':')
    {
        return true;
    }
    for pat in [
        "導入されていません",
        "バージョンが一致しません",
        "既に不要なので",
        "削除してください",
        "設定項目",
        "の設定に誤り",
        "設定されていません",
        "範囲外の値が設定",
        "ACTOR_COMMAND_LIST",
        "テストコメント",
        "条件判定でエラー",
        "初期位置が設定されていません",
        "のみ設定が可能",
    ] {
        if t.contains(pat) {
            return true;
        }
    }
    false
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
        let t_low = t.to_ascii_lowercase();
        if t_low.starts_with("raise ")
            || t_low.starts_with("raise(")
            || t_low.starts_with("msgbox")
            || t_low.starts_with("p ")
            || t_low.starts_with("p(")
            || t_low.starts_with("puts ")
            || t_low.starts_with("print ")
            || t_low.starts_with("warn ")
            || t_low.starts_with("fail ")
            || t_low.contains("=~")
            || t_low.contains("regexp.new")
            || t_low.contains(" raise ")
            || t_low.contains("msgbox(")
        {
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let mut i = 0usize;
        while i < chars.len() {
            let q = chars[i];
            if q == '#' {
                break;
            }
            if q == '"' || q == '\'' {
                i += 1;
                let mut s = String::new();
                let mut closed = false;
                while i < chars.len() {
                    let c = chars[i];
                    if c == '\\' && i + 1 < chars.len() {
                        let next = chars[i + 1];
                        if q == '\'' {
                            if next == '\'' || next == '\\' {
                                s.push(next);
                            } else {
                                s.push('\\');
                                s.push(next);
                            }
                        } else {
                            match next {
                                'n' => s.push('\n'),
                                'r' => s.push('\r'),
                                't' => s.push('\t'),
                                '"' => s.push('"'),
                                '\\' => s.push('\\'),
                                other => {
                                    s.push('\\');
                                    s.push(other);
                                }
                            }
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
                if closed && !s.contains("#{") && !is_rgss_script_noise(&s) && is_safe_code_string(&s) {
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

    fn read_value_fixnum(&mut self) -> Option<i64> {
        let tag = self.read_u8()?;
        if tag == b'i' {
            self.read_fixnum()
        } else {
            None
        }
    }

    fn is_rgss_skipped_class(cls: &str) -> bool {
        matches!(
            cls,
            "RPG::AudioFile"
                | "RPG::BGM"
                | "RPG::BGS"
                | "RPG::ME"
                | "RPG::SE"
                | "RPG::MoveCommand"
                | "RPG::MoveRoute"
                | "RPG::Animation"
                | "RPG::Animation::Frame"
                | "RPG::Animation::Timing"
                | "RPG::Tileset"
                | "RPG::MapInfo"
        )
    }

    fn is_rgss_skipped_ivar(cls: &str, ivar: &str) -> bool {
        if matches!(
            ivar,
            "@character_name"
                | "@face_name"
                | "@battler_name"
                | "@parallax_name"
                | "@battleback1_name"
                | "@battleback2_name"
                | "@title1_name"
                | "@title2_name"
                | "@gameover_name"
                | "@windowskin_name"
                | "@font_name"
                | "@bgm"
                | "@bgs"
                | "@me"
                | "@se"
                | "@battle_bgm"
                | "@battle_end_me"
                | "@title_bgm"
                | "@gameover_me"
                | "@boat"
                | "@ship"
                | "@airship"
                | "@switches"
                | "@variables"
        ) {
            return true;
        }
        ivar == "@name"
            && matches!(
                cls,
                "RPG::CommonEvent" | "RPG::Event" | "RPG::Troop" | "RPG::MapInfo"
            )
    }

    fn is_rgss_display_string(s: &str) -> bool {
        let tr = s.trim();
        if !is_translatable_text(tr) {
            return false;
        }
        if (tr.starts_with('$') || tr.starts_with('!')) && !tr.contains(' ') {
            return false;
        }
        if tr.contains("#{")
            || tr.contains("==マップフォグ")
            || tr.contains("<色調 ")
            || tr.contains("<天候 ")
        {
            return false;
        }
        true
    }

    fn read_marshal_string_for_cmd(&mut self) -> Option<String> {
        let tag = self.read_u8()?;
        match tag {
            b'"' => {
                let len = usize::try_from(self.read_fixnum()?).ok()?;
                let raw = self.read_bytes(len)?;
                Some(decode_bytes_smart(raw))
            }
            b'I' => {
                let s = self.read_marshal_string_for_cmd();
                let ivar_len = usize::try_from(self.read_fixnum()?).ok()?;
                let mut dummy_out = Vec::new();
                let mut dummy_seen = HashSet::new();
                for _ in 0..ivar_len.min(10_000) {
                    self.read_symbol_or_link()?;
                    self.walk(60, false, None, &mut dummy_out, &mut dummy_seen)?;
                }
                s
            }
            _ => None,
        }
    }

    fn walk_event_command(
        &mut self,
        depth: usize,
        out: &mut Vec<(String, String)>,
        seen: &mut HashSet<String>,
    ) -> Option<()> {
        let ivar_len = usize::try_from(self.read_fixnum()?).ok()?;
        let mut cmd_code: Option<i64> = None;
        for _ in 0..ivar_len.min(10_000) {
            let ivar = self.read_symbol_or_link()?;
            if ivar == "@code" {
                let save = self.pos;
                if let Some(c) = self.read_value_fixnum() {
                    cmd_code = Some(c);
                } else {
                    self.pos = save;
                    self.walk(depth + 1, false, None, out, seen)?;
                }
            } else if ivar == "@parameters" {
                let code = cmd_code.unwrap_or(-1);
                let save = self.pos;
                if matches!(code, 401 | 405 | 102 | 320 | 324 | 325 | 355 | 655)
                    && self.read_u8() == Some(b'[')
                {
                    let arr_len = usize::try_from(self.read_fixnum()?).ok()?;
                    for idx in 0..arr_len.min(200_000) {
                        match code {
                            401 | 405 if idx == 0 => {
                                let p_save = self.pos;
                                if let Some(s) = self.read_marshal_string_for_cmd() {
                                    if Self::is_rgss_display_string(&s) {
                                        push_extracted(out, seen, &s, self.ctx);
                                    }
                                } else {
                                    self.pos = p_save;
                                    self.walk(depth + 1, false, None, out, seen)?;
                                }
                            }
                            102 if idx == 0 => {
                                let p_save = self.pos;
                                if self.read_u8() == Some(b'[') {
                                    let clen = usize::try_from(self.read_fixnum()?).ok()?;
                                    for _ in 0..clen.min(1_000) {
                                        let c_save = self.pos;
                                        if let Some(cs) = self.read_marshal_string_for_cmd() {
                                            if Self::is_rgss_display_string(&cs) {
                                                push_extracted(out, seen, &cs, self.ctx);
                                            }
                                        } else {
                                            self.pos = c_save;
                                            self.walk(depth + 1, false, None, out, seen)?;
                                        }
                                    }
                                } else {
                                    self.pos = p_save;
                                    self.walk(depth + 1, false, None, out, seen)?;
                                }
                            }
                            320 | 324 | 325 if idx == 1 => {
                                let p_save = self.pos;
                                if let Some(s) = self.read_marshal_string_for_cmd() {
                                    if Self::is_rgss_display_string(&s) {
                                        push_extracted(out, seen, &s, self.ctx);
                                    }
                                } else {
                                    self.pos = p_save;
                                    self.walk(depth + 1, false, None, out, seen)?;
                                }
                            }
                            355 | 655 if idx == 0 => {
                                let p_save = self.pos;
                                if let Some(s) = self.read_marshal_string_for_cmd() {
                                    extract_ruby_code_literals(&s, self.ctx, out, seen);
                                } else {
                                    self.pos = p_save;
                                    self.walk(depth + 1, false, None, out, seen)?;
                                }
                            }
                            _ => {
                                self.walk(depth + 1, false, None, out, seen)?;
                            }
                        }
                    }
                } else {
                    self.pos = save;
                    self.walk(depth + 1, false, None, out, seen)?;
                }
            } else {
                self.walk(depth + 1, false, None, out, seen)?;
            }
        }
        Some(())
    }

    fn walk(
        &mut self,
        depth: usize,
        collect: bool,
        ctx_hint: Option<&str>,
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
                if !collect {
                    return Some(());
                }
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
                    if ctx_hint == Some("note") {
                        if s.contains('<') && s.contains(':') && s.contains('>') {
                            extract_note_values(&s, self.ctx, out, seen);
                        }
                    } else if s.contains('<') && s.contains(':') && s.contains('>') {
                        extract_note_values(&s, self.ctx, out, seen);
                    } else if Self::is_rgss_display_string(&s) {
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
                    self.walk(depth + 1, collect, ctx_hint, out, seen)?;
                }
            }
            b'{' | b'}' => {
                let len = usize::try_from(self.read_fixnum()?).ok()?;
                for _ in 0..len.min(200_000) {
                    self.walk(depth + 1, collect, ctx_hint, out, seen)?;
                    self.walk(depth + 1, collect, ctx_hint, out, seen)?;
                }
                if tag == b'}' {
                    self.walk(depth + 1, collect, ctx_hint, out, seen)?;
                }
            }
            b'I' => {
                self.walk(depth + 1, collect, ctx_hint, out, seen)?;
                let ivar_len = usize::try_from(self.read_fixnum()?).ok()?;
                for _ in 0..ivar_len.min(10_000) {
                    self.read_symbol_or_link()?;
                    self.walk(depth + 1, false, None, out, seen)?;
                }
            }
            b'o' => {
                let cls = self.read_symbol_or_link()?;
                if cls == "RPG::EventCommand" {
                    self.walk_event_command(depth, out, seen)?;
                } else {
                    let cls_collect = collect && !Self::is_rgss_skipped_class(&cls);
                    let ivar_len = usize::try_from(self.read_fixnum()?).ok()?;
                    for _ in 0..ivar_len.min(10_000) {
                        let ivar = self.read_symbol_or_link()?;
                        let child_collect = cls_collect && !Self::is_rgss_skipped_ivar(&cls, &ivar);
                        let child_hint = if ivar == "@note" { Some("note") } else { None };
                        self.walk(depth + 1, child_collect, child_hint, out, seen)?;
                    }
                }
            }
            b'S' => {
                self.read_symbol_or_link()?;
                let mem_len = usize::try_from(self.read_fixnum()?).ok()?;
                for _ in 0..mem_len.min(10_000) {
                    self.read_symbol_or_link()?;
                    self.walk(depth + 1, collect, ctx_hint, out, seen)?;
                }
            }
            b'u' | b'U' => {
                self.read_symbol_or_link()?;
                if tag == b'u' {
                    let len = usize::try_from(self.read_fixnum()?).ok()?;
                    self.read_bytes(len)?;
                } else {
                    self.walk(depth + 1, collect, ctx_hint, out, seen)?;
                }
            }
            b'C' | b'e' => {
                self.read_symbol_or_link()?;
                self.walk(depth + 1, collect, ctx_hint, out, seen)?;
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
    let _ = parser.walk(0, true, None, out, seen);
}

fn is_rgss_ignored_data_file(name_or_path: &str) -> bool {
    let base = name_or_path
        .rsplit(&['/', '\\'][..])
        .next()
        .unwrap_or(name_or_path)
        .to_ascii_lowercase();
    base.starts_with("animations.") || base.starts_with("tilesets.") || base.starts_with("mapinfos.")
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
                if is_rgss_ignored_data_file(&name) {
                    continue;
                }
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
            if is_rgss_ignored_data_file(&fname) {
                continue;
            }
            if let Ok(bytes) = fs::read(&f) {
                let is_scripts = fname.to_ascii_lowercase().starts_with("scripts.");
                extract_ruby_marshal_strings(&bytes, &fname, is_scripts, &mut out, &mut seen);
            }
        }
    }

    out
}

// ---------- WOLF RPG Editor: Unpacked .dat/.mps + DXArchive (.wolf) + Control-Code Filter ----------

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
enum DxaError {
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

fn read_wolf_dxa_entries(archive_path: &Path) -> Result<Vec<(String, Vec<u8>)>, DxaError> {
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

fn wolf_decrypt_3pass(buf: &mut [u8], start_off: usize, seeds: [u8; 3]) {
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

fn scan_wolf_file_strings(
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
        if t.is_empty() || t.starts_with('#') || t.starts_with('$') {
            continue;
        }
        if t.starts_with("define ") {
            if t.contains("Character(") && (t.contains('"') || t.contains('\'')) {
                let strs = extract_rpy_quoted_strings(t);
                if let Some(first) = strs.first() {
                    if !is_renpy_non_text_token(first) && is_translatable_text(first) {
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
            || t.starts_with("if ")
            || t.starts_with("elif ")
            || t.starts_with("else:")
            || t.starts_with("python:")
            || t.starts_with("init ")
            || t.starts_with("style ")
            || t.starts_with("transform ")
            || t.starts_with("screen ")
            || t.starts_with("default ")
            || t.starts_with("return")
            || t.starts_with("import ")
            || t.starts_with("from ")
            || t.starts_with("for ")
            || t.starts_with("while ")
            || t.starts_with("try:")
            || t.starts_with("except")
            || t.starts_with("pass")
            || t.starts_with("window ")
            || t.starts_with("voice ")
            || t.starts_with("pause")
            || t.starts_with("with ")
            || t.starts_with("hide ")
            || t.starts_with("queue ")
            || t.starts_with("at ")
            || t.starts_with("align ")
            || t.starts_with("xpos ")
            || t.starts_with("ypos ")
            || t.starts_with("font ")
            || t.starts_with("color ")
            || t.starts_with("size ")
            || t.starts_with("action ")
            || t.starts_with("hovered ")
            || t.starts_with("unhovered ")
            || t.starts_with("keysym ")
        {
            continue;
        }
        if t.contains('"') || t.contains('\'') {
            let strs = extract_rpy_quoted_strings(t);
            if t.ends_with(':') && (t.starts_with('"') || t.starts_with('\'')) {
                if let Some(first) = strs.first() {
                    if !is_renpy_non_text_token(first) {
                        push_extracted(out, seen, first, &format!("{fname} menu"));
                    }
                }
            } else if t.contains("_(") || t.starts_with("text ") || t.starts_with("textbutton ") {
                for s in strs {
                    if !is_renpy_non_text_token(&s) && is_translatable_text(&s) {
                        push_extracted(out, seen, &s, &format!("{fname} ui"));
                    }
                }
            } else if let Some(last) = strs.last() {
                if !is_renpy_non_text_token(last) {
                    push_extracted(out, seen, last, fname);
                }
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
    if t.is_empty() || !is_clean_text_str(t) || !is_translatable_text(t) {
        return true;
    }
    if (t.contains("File \"") && (t.contains("Exception:") || t.contains("line ")))
        || t.contains("{a=edit:")
    {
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
    if !t.contains(' ') && !has_cjk_or_kana(t) && t.contains('_')
        && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return true;
    }
    false
}

fn is_renpy_ui_literal_noise(s: &str) -> bool {
    let t = s.trim();
    if is_renpy_non_text_token(t) {
        return true;
    }
    // Strip [interp], {tag}, and strftime specifiers like %Y %m %d %H %M %S %A %B
    let mut stripped = String::with_capacity(t.len());
    let chars: Vec<char> = t.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '[' {
            while i < chars.len() && chars[i] != ']' {
                i += 1;
            }
            if i < chars.len() {
                i += 1;
            }
            continue;
        }
        if c == '{' {
            while i < chars.len() && chars[i] != '}' {
                i += 1;
            }
            if i < chars.len() {
                i += 1;
            }
            continue;
        }
        if c == '%' && i + 1 < chars.len() && chars[i + 1].is_ascii_alphabetic() {
            i += 2;
            continue;
        }
        stripped.push(c);
        i += 1;
    }
    !stripped.chars().any(|c| c.is_alphabetic())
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
        let disp_name = find_field("displayable")
            .and_then(|v| match v {
                PVal::Global(g) => Some(g.as_str()),
                _ => v.as_str(),
            })
            .unwrap_or("");
        let short_disp = disp_name.rsplit('.').next().unwrap_or(disp_name).to_ascii_lowercase();
        let allow_positional = matches!(
            short_disp.as_str(),
            "text"
                | "textbutton"
                | "_textbutton"
                | "label"
                | "_label"
                | "sl2text"
                | "sl2textbutton"
                | "sl2label"
                | "tooltip"
        );
        let mut exprs: Vec<&str> = Vec::new();
        if allow_positional {
            if let Some(PVal::List(pos)) = find_field("positional") {
                for p in pos {
                    if let Some(s) = p.as_str() {
                        exprs.push(s);
                    }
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
            if expr.contains('"') || expr.contains('\'') {
                for lit in extract_rpy_quoted_strings(expr) {
                    if !is_renpy_ui_literal_noise(&lit) && is_translatable_text(&lit) {
                        push_extracted(out, seen, &lit, &format!("{fname} ui"));
                    }
                }
            }
        }
    } else if cls.ends_with(".PyCode") {
        if let Some(src) = find_field("source").and_then(|v| v.as_str()) {
            for line in src.lines() {
                if let Some(pos) = line.find("Character(") {
                    let after = &line[pos + "Character(".len()..];
                    let first_arg = after.split([',', ')']).next().unwrap_or("");
                    if first_arg.contains('"') || first_arg.contains('\'') {
                        let strs = extract_rpy_quoted_strings(first_arg);
                        if let Some(first) = strs.first() {
                            if !is_renpy_ui_literal_noise(first) && is_translatable_text(first) {
                                push_extracted(out, seen, first, &format!("{fname} char"));
                            }
                        }
                    }
                } else if line.contains("renpy.notify(") || line.contains("Notify(") {
                    for lit in extract_rpy_quoted_strings(line) {
                        if !is_renpy_ui_literal_noise(&lit) && is_translatable_text(&lit) {
                            push_extracted(out, seen, &lit, &format!("{fname} ui"));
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

fn unwrap_pickle_str_subclass(cls: &str, args: &PVal) -> Option<String> {
    if cls.ends_with(".PyExpr") || cls == "PyExpr" {
        match args {
            PVal::Tuple(items) | PVal::List(items) => {
                items.first().and_then(|v| v.as_str()).map(|s| s.to_string())
            }
            PVal::Str(s) => Some(s.clone()),
            _ => None,
        }
    } else {
        None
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
                let Some(args) = stack.pop() else { break };
                let Some(cls) = stack.pop() else { break };
                match cls {
                    PVal::Global(g) | PVal::ObjClass(g) => {
                        if let Some(s) = unwrap_pickle_str_subclass(&g, &args) {
                            stack.push(PVal::Str(s));
                        } else {
                            stack.push(PVal::ObjClass(g));
                        }
                    }
                    _ => stack.push(PVal::Other),
                }
            }
            0x92 => {
                // NEWOBJ_EX
                let Some(_kwargs) = stack.pop() else { break };
                let Some(args) = stack.pop() else { break };
                let Some(cls) = stack.pop() else { break };
                match cls {
                    PVal::Global(g) | PVal::ObjClass(g) => {
                        if let Some(s) = unwrap_pickle_str_subclass(&g, &args) {
                            stack.push(PVal::Str(s));
                        } else {
                            stack.push(PVal::ObjClass(g));
                        }
                    }
                    _ => stack.push(PVal::Other),
                }
            }
            0x52 => {
                // REDUCE
                let Some(args) = stack.pop() else { break };
                let Some(func) = stack.pop() else { break };
                match func {
                    PVal::Global(g) | PVal::ObjClass(g) => {
                        if let Some(s) = unwrap_pickle_str_subclass(&g, &args) {
                            stack.push(PVal::Str(s));
                        } else {
                            stack.push(PVal::ObjClass(g));
                        }
                    }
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

        // 1b. WOLF control-code & resource filter + DXA (.wolf) archive + encrypted Pro detection
        assert!(is_wolf_translatable_string("\\cself[0]の攻撃！\\r[漢字,かんじ]"));
        assert!(is_wolf_translatable_string("@12\nおはようございます"));
        assert!(!is_wolf_translatable_string("@12"));
        assert!(!is_wolf_translatable_string("CharaChip/hero.png"));
        assert!(!is_wolf_translatable_string("\\E\\."));

        // Synthetic unencrypted DXA v5 archive containing DataBase.dat
        let dxa_dir = dir.0.join("wolf_dxa");
        fs::create_dir_all(&dxa_dir).unwrap();
        let entry_name = b"DataBase.dat\0";
        let mut name_table = Vec::new();
        name_table.extend_from_slice(&4u16.to_le_bytes()); // 16 bytes uppercase padded
        name_table.extend_from_slice(&0u16.to_le_bytes());
        let mut up_buf = b"DATABASE.DAT\0".to_vec();
        up_buf.resize(16, 0);
        name_table.extend_from_slice(&up_buf);
        name_table.extend_from_slice(entry_name);

        let mut file_table = Vec::new();
        file_table.extend_from_slice(&0u32.to_le_bytes()); // name_off
        file_table.extend_from_slice(&0x20u32.to_le_bytes()); // FILE_ATTRIBUTE_ARCHIVE
        file_table.extend_from_slice(&[0u8; 24]); // timestamps
        file_table.extend_from_slice(&0u32.to_le_bytes()); // data_addr = 0
        file_table.extend_from_slice(&(wdat.len() as u32).to_le_bytes()); // data_size
        file_table.extend_from_slice(&u32::MAX.to_le_bytes()); // uncompressed

        let data_start = 0x18u32;
        let name_addr = data_start + wdat.len() as u32;
        let file_addr = name_addr + name_table.len() as u32;
        let dir_addr = file_addr + file_table.len() as u32;
        let head_size = (name_table.len() + file_table.len()) as u32;
        let mut dxa = Vec::new();
        dxa.extend_from_slice(b"DX");
        dxa.extend_from_slice(&5u16.to_le_bytes());
        dxa.extend_from_slice(&head_size.to_le_bytes());
        dxa.extend_from_slice(&data_start.to_le_bytes());
        dxa.extend_from_slice(&name_addr.to_le_bytes());
        dxa.extend_from_slice(&file_addr.to_le_bytes());
        dxa.extend_from_slice(&dir_addr.to_le_bytes());
        dxa.extend_from_slice(&wdat);
        dxa.extend_from_slice(&name_table);
        dxa.extend_from_slice(&file_table);
        fs::write(dxa_dir.join("Data.wolf"), &dxa).unwrap();
        let (ext_cnt, enc_cnt) = inspect_wolf_archives(&dxa_dir);
        assert_eq!((ext_cnt, enc_cnt), (1, 0));
        let dxa_items: HashSet<String> = extract_wolf_static(&dxa_dir).into_iter().map(|(o, _)| o).collect();
        assert!(dxa_items.contains("勇者の剣"));

        let pro_dir = dir.0.join("wolf_pro");
        fs::create_dir_all(&pro_dir).unwrap();
        fs::write(pro_dir.join("Data.wolf"), vec![0x77u8; 64]).unwrap();
        assert_eq!(inspect_wolf_archives(&pro_dir), (0, 1));

        // 1c. Real DXA relative file_addr/dir_addr + WOLF 3-pass encrypted .dat and .mps
        let rel_dir = dir.0.join("wolf_rel_enc");
        fs::create_dir_all(&rel_dir).unwrap();
        let mut enc_dat = vec![0x12, b'P', 0x00, 0x34, 0x00, b'T', b'U', b'K', 0x00, 0x56];
        let enc_msg = "魔法の杖で攻撃！\0".as_bytes();
        enc_dat.extend_from_slice(&(enc_msg.len() as u32).to_le_bytes());
        enc_dat.extend_from_slice(enc_msg);
        wolf_decrypt_3pass(&mut enc_dat, 0x0A, [0x12, 0x34, 0x56]); // XOR is self-inverse

        let rel_file_addr = name_table.len() as u32;
        let rel_dir_addr = (name_table.len() + file_table.len()) as u32;
        let mut rel_ft = file_table.clone();
        rel_ft[36..40].copy_from_slice(&(enc_dat.len() as u32).to_le_bytes());
        let rel_name_addr = data_start + enc_dat.len() as u32;
        let mut dxa_rel = Vec::new();
        dxa_rel.extend_from_slice(b"DX");
        dxa_rel.extend_from_slice(&5u16.to_le_bytes());
        dxa_rel.extend_from_slice(&head_size.to_le_bytes());
        dxa_rel.extend_from_slice(&data_start.to_le_bytes());
        dxa_rel.extend_from_slice(&rel_name_addr.to_le_bytes());
        dxa_rel.extend_from_slice(&rel_file_addr.to_le_bytes());
        dxa_rel.extend_from_slice(&rel_dir_addr.to_le_bytes());
        dxa_rel.extend_from_slice(&enc_dat);
        dxa_rel.extend_from_slice(&name_table);
        dxa_rel.extend_from_slice(&rel_ft);
        fs::write(rel_dir.join("BasicData.wolf"), &dxa_rel).unwrap();
        assert_eq!(inspect_wolf_archives(&rel_dir), (1, 0));
        let rel_items: HashSet<String> = extract_wolf_static(&rel_dir).into_iter().map(|(o, _)| o).collect();
        assert!(rel_items.contains("魔法の杖で攻撃！"));

        // Loose encrypted .mps (header 0x14 bytes)
        let mps_dir = dir.0.join("wolf_mps").join("Data").join("MapData");
        fs::create_dir_all(&mps_dir).unwrap();
        let mut enc_mps = vec![0u8; 0x14];
        enc_mps[0] = 0x21;
        enc_mps[3] = 0x43;
        enc_mps[6] = b'U';
        enc_mps[9] = 0x65;
        let mps_msg = "王都の広場へようこそ！\0".as_bytes();
        enc_mps.extend_from_slice(&(mps_msg.len() as u32).to_le_bytes());
        enc_mps.extend_from_slice(mps_msg);
        wolf_decrypt_3pass(&mut enc_mps, 0x14, [0x21, 0x43, 0x65]);
        fs::write(mps_dir.join("Map001.mps"), &enc_mps).unwrap();
        let mps_items: HashSet<String> = extract_wolf_static(&dir.0.join("wolf_mps")).into_iter().map(|(o, _)| o).collect();
        assert!(mps_items.contains("王都の広場へようこそ！"));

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
        assert!(tyset.contains("ASAR内シナリオ台詞"));
        assert!(!tyset.contains("ASAR内シナリオ台詞[p]"));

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

    #[test]
    fn tyrano_renpy_rgss_tightened_extraction() {
        let dir = TempDir::new("tight_ext");

        // 1. Tyrano: splits [p]/[r], skips [iscript]/[html], strips #speaker, rejects &expr
        let ty_scen = dir.0.join("tyrano").join("data").join("scenario");
        fs::create_dir_all(&ty_scen).unwrap();
        fs::write(
            ty_scen.join("s1.ks"),
            "#アリス\nこんにちは！[r]元気ですか？[p]\n[glink text=\"&f.day\"]\n[glink text=\"進む\"]\n[iscript]\nvar x = \"デバッグ\";\n[endscript]\n",
        )
        .unwrap();
        let ty_items: HashSet<String> = extract_tyrano_deep(&dir.0.join("tyrano"))
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        assert!(ty_items.contains("アリス"));
        assert!(ty_items.contains("こんにちは！"));
        assert!(ty_items.contains("元気ですか？"));
        assert!(ty_items.contains("進む"));
        assert!(!ty_items.contains("#アリス"));
        assert!(!ty_items.contains("&f.day"));
        assert!(!ty_items.contains("デバッグ"));

        // 2. Ren'Py: English Character / textbutton / single quotes, skips Python/if/traceback
        let rp_game = dir.0.join("renpy").join("game");
        fs::create_dir_all(&rp_game).unwrap();
        fs::write(
            rp_game.join("en.rpy"),
            "define a = Character(\"Alice\")\nscreen main_menu():\n    textbutton 'Start Game' action Start()\n    if flag == \"debug_flag\":\n        $ score = \"internal_var\"\n    \"Hello world!\"\n",
        )
        .unwrap();
        let rp_items: HashSet<String> = extract_renpy_deep(&dir.0.join("renpy"))
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        assert!(rp_items.contains("Alice"));
        assert!(rp_items.contains("Start Game"));
        assert!(rp_items.contains("Hello world!"));
        assert!(!rp_items.contains("debug_flag"));
        assert!(!rp_items.contains("internal_var"));

        // 3. RGSS: skips Animations.rvdata2 & Ruby interpolation #{...}
        let rg_data = dir.0.join("rgss").join("Data");
        fs::create_dir_all(&rg_data).unwrap();
        let mut anim = vec![0x04u8, 0x08, b'[', 0x06, b'"', 0x0b];
        anim.extend_from_slice("斬撃".as_bytes());
        fs::write(rg_data.join("Animations.rvdata2"), &anim).unwrap();
        let rg_items: HashSet<String> = extract_rgss_static(&dir.0.join("rgss"))
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        assert!(!rg_items.contains("斬撃"));
    }

    #[test]
    fn renpy_pyexpr_tyrano_quotes_and_rgss_ruby_literals() {
        // 1. Ren'Py .rpyc NEWOBJ(renpy.ast.PyExpr, ...) in SLDisplayable & PyCode Character(...)
        let mut pk = vec![0x80u8, 0x02];
        let push_str = |buf: &mut Vec<u8>, s: &str| {
            buf.push(0x8c);
            buf.push(s.len() as u8);
            buf.extend_from_slice(s.as_bytes());
        };
        let push_pyexpr = |buf: &mut Vec<u8>, s: &str| {
            buf.push(0x63);
            buf.extend_from_slice(b"renpy.ast\nPyExpr\n");
            push_str(buf, s);
            buf.push(0x85); // TUPLE1
            buf.push(0x81); // NEWOBJ
        };

        // SLDisplayable("textbutton", positional=[PyExpr("_(\"Start Game\")")], keyword=[("tooltip", PyExpr("'Begin adventure'"))])
        pk.push(0x63);
        pk.extend_from_slice(b"renpy.ast\nSLDisplayable\n");
        pk.push(0x4e);
        pk.push(0x85);
        pk.push(0x81);
        pk.push(0x28); // MARK for dict
        push_str(&mut pk, "displayable");
        pk.push(0x63);
        pk.extend_from_slice(b"renpy.sl2.sldisplayables\nsl2textbutton\n");
        push_str(&mut pk, "positional");
        pk.push(0x5d); // EMPTY_LIST
        push_pyexpr(&mut pk, "_(\"Start Game\")");
        pk.push(0x61); // APPEND
        push_str(&mut pk, "keyword");
        pk.push(0x5d);
        push_str(&mut pk, "tooltip");
        push_pyexpr(&mut pk, "'Begin adventure'");
        pk.push(0x86); // TUPLE2
        pk.push(0x61);
        pk.push(0x64); // DICT
        pk.push(0x62); // BUILD
        pk.push(0x30); // POP

        // SLDisplayable("add", positional=[PyExpr("\"images/bg.png\"")], keyword=[]) -> positional must be skipped
        pk.push(0x63);
        pk.extend_from_slice(b"renpy.ast\nSLDisplayable\n");
        pk.push(0x4e);
        pk.push(0x85);
        pk.push(0x81);
        pk.push(0x28);
        push_str(&mut pk, "displayable");
        pk.push(0x63);
        pk.extend_from_slice(b"renpy.sl2.sldisplayables\nsl2add\n");
        push_str(&mut pk, "positional");
        pk.push(0x5d);
        push_pyexpr(&mut pk, "\"images/bg.png\"");
        pk.push(0x61);
        pk.push(0x64);
        pk.push(0x62);
        pk.push(0x30);

        // PyCode(source="define m = Character('Marie', color=\"#fff\")")
        pk.push(0x63);
        pk.extend_from_slice(b"renpy.ast\nPyCode\n");
        pk.push(0x4e);
        pk.push(0x85);
        pk.push(0x81);
        pk.push(0x28);
        push_str(&mut pk, "source");
        push_str(&mut pk, "define m = Character('Marie', color=\"#fff\")\ndefine a = Character(\"[A]\", color=\"#000\")");
        pk.push(0x64);
        pk.push(0x62);
        pk.push(0x2e); // STOP

        let mut rp_out = Vec::new();
        let mut rp_seen = HashSet::new();
        parse_pickle_stream(&pk, true, "screens.rpyc", &mut rp_out, &mut rp_seen);
        let rp_texts: HashSet<String> = rp_out.into_iter().map(|(o, _)| o).collect();
        assert!(rp_texts.contains("Start Game"));
        assert!(rp_texts.contains("Begin adventure"));
        assert!(rp_texts.contains("Marie"));
        assert!(!rp_texts.contains("images/bg.png"));
        assert!(!rp_texts.contains("[A]"));

        // 2. Tyrano: quote-aware [tag] splitting + *.builder.js skip
        let dir = TempDir::new("ty_rgss_fix");
        let ty_scen = dir.0.join("ty").join("data").join("scenario");
        let ty_others = dir.0.join("ty").join("data").join("others");
        fs::create_dir_all(&ty_scen).unwrap();
        fs::create_dir_all(&ty_others).unwrap();
        fs::write(
            ty_scen.join("config.ks"),
            "[button x=\"&tf.config_x[0]\" y=\"&tf.config_y_bgm\" exp=\"tf.v=10\"]\nメニュー[p]\n",
        )
        .unwrap();
        fs::write(
            ty_others.join("tb_auto_save_load.builder.js"),
            "var label = \"オートセーブ\";\n",
        )
        .unwrap();
        let ty_texts: HashSet<String> = extract_tyrano_deep(&dir.0.join("ty"))
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        assert!(ty_texts.contains("メニュー"));
        assert!(!ty_texts.iter().any(|s| s.contains("tf.config_y_bgm")));
        assert!(!ty_texts.contains("オートセーブ"));

        // 3. RGSS Ruby literals: skip regex / raise / inline comment, preserve \G
        let mut rg_out = Vec::new();
        let mut rg_seen = HashSet::new();
        extract_ruby_code_literals(
            "msg = \"ソウルを %s\\\\G 手に入れた！\" # \"コメント内の文字\"\nre = \"/<フレーム速度=(\\d+)>/\"\nraise \"エラー：設定に誤り\"\n",
            "Data/Scripts.rvdata2",
            &mut rg_out,
            &mut rg_seen,
        );
        let rg_texts: HashSet<String> = rg_out.into_iter().map(|(o, _)| o).collect();
        assert!(rg_texts.contains("ソウルを %s\\G 手に入れた！"));
        assert!(!rg_texts.contains("コメント内の文字"));
        assert!(!rg_texts.iter().any(|s| s.contains("フレーム速度")));
        assert!(!rg_texts.iter().any(|s| s.contains("エラー")));
    }
}
