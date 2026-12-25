use crate::translation::{
    collect_files_recursive, extract_note_values, is_safe_code_string, is_translatable_text,
    push_extracted,
};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use super::common::*;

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

pub(super) fn extract_ruby_code_literals(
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


pub(super) fn rgss_xor_bytes(buf: &mut [u8], key: &mut u32) {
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

pub(super) fn read_rgssad_entries(archive_path: &Path) -> Vec<(String, Vec<u8>)> {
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

pub(crate) fn extract_rgssad_title_image(archive_path: &Path) -> Option<(String, Vec<u8>)> {
    const MAX_IMG_BYTES: usize = 10 * 1024 * 1024;
    let data = fs::read(archive_path).ok()?;
    if data.len() < 8 || &data[..7] != b"RGSSAD\0" {
        return None;
    }
    let is_title_image = |name: &str| -> bool {
        let lower = name.to_ascii_lowercase();
        (lower.starts_with("graphics/titles1/") || lower.starts_with("graphics/titles/"))
            && (lower.ends_with(".png")
                || lower.ends_with(".jpg")
                || lower.ends_with(".jpeg")
                || lower.ends_with(".webp")
                || lower.ends_with(".bmp"))
    };
    let version = data[7];
    let mut pos = 8usize;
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
            if pos.checked_add(size).is_none_or(|e| e > data.len()) {
                break;
            }
            if is_title_image(&name) && size > 0 && size <= MAX_IMG_BYTES {
                let mut payload = data[pos..pos + size].to_vec();
                let mut fkey = key;
                rgss_xor_bytes(&mut payload, &mut fkey);
                return Some((name, payload));
            }
            pos += size;
        }
    } else if version == 3 {
        let seed = read_le_u32(&data, &mut pos)?;
        let key = seed.wrapping_mul(9).wrapping_add(3);
        while pos + 16 <= data.len() {
            let offset = read_le_u32(&data, &mut pos)? ^ key;
            if offset == 0 {
                break;
            }
            let size = (read_le_u32(&data, &mut pos)? ^ key) as usize;
            let mut entry_key = read_le_u32(&data, &mut pos)? ^ key;
            let name_len = (read_le_u32(&data, &mut pos)? ^ key) as usize;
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
            if is_title_image(&name)
                && size > 0
                && size <= MAX_IMG_BYTES
                && (offset as usize)
                    .checked_add(size)
                    .is_some_and(|e| e <= data.len())
            {
                let mut payload = data[offset as usize..offset as usize + size].to_vec();
                rgss_xor_bytes(&mut payload, &mut entry_key);
                return Some((name, payload));
            }
        }
    }
    None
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
                                        let out_ctx = if code == 320 {
                                            format!("{} change_actor_name", self.ctx)
                                        } else {
                                            self.ctx.to_string()
                                        };
                                        push_extracted(out, seen, &s, &out_ctx);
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

pub(super) fn extract_ruby_marshal_strings(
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