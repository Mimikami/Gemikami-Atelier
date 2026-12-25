use crate::translation::{
    collect_files_recursive, extract_rpy_quoted_strings, has_cjk_or_kana, is_safe_code_string,
    is_translatable_text, push_extracted,
};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use super::common::*;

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
pub(super) enum PVal {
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
    let has_path_sep = t.contains('/')
        || t.replace(r"\[", "")
            .replace(r"\]", "")
            .replace(r"\{", "")
            .replace(r"\}", "")
            .contains('\\');
    if has_path_sep && !t.contains(' ') && !has_cjk_or_kana(t) {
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
    // while keeping escaped Ren'Py literal brackets/braces (\[, \{, [[, {{).
    let mut stripped = String::with_capacity(t.len());
    let chars: Vec<char> = t.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() && matches!(chars[i + 1], '[' | '{' | '\\') {
            stripped.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if i + 1 < chars.len()
            && ((c == '[' && chars[i + 1] == '[') || (c == '{' && chars[i + 1] == '{'))
        {
            stripped.push(c);
            i += 2;
            continue;
        }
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

pub(super) fn parse_pickle_stream(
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

pub(super) fn extract_rpyc_bytes(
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

pub(super) fn extract_rpa_archive(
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

pub(crate) fn extract_rpa_title_image(rpa_path: &Path) -> Option<(String, Vec<u8>)> {
    const MAX_IMG_BYTES: usize = 10 * 1024 * 1024;
    let mut f = File::open(rpa_path).ok()?;
    let mut header_buf = [0u8; 64];
    let n = f.read(&mut header_buf).ok()?;
    let header_line = String::from_utf8_lossy(&header_buf[..n]);
    let first_line = header_line.lines().next()?;
    let parts: Vec<&str> = first_line.split_whitespace().collect();
    let (offset, key) = if parts.first() == Some(&"RPA-3.0") && parts.len() >= 3 {
        (
            u64::from_str_radix(parts[1], 16).ok()?,
            u64::from_str_radix(parts[2], 16).ok()?,
        )
    } else if parts.first() == Some(&"RPA-2.0") && parts.len() >= 2 {
        (u64::from_str_radix(parts[1], 16).ok()?, 0u64)
    } else {
        return None;
    };

    f.seek(SeekFrom::Start(offset)).ok()?;
    let mut compressed_idx = Vec::new();
    (&mut f)
        .take(MAX_ENTRY_BYTES as u64)
        .read_to_end(&mut compressed_idx)
        .ok()?;
    let idx_pickle = zlib_decompress(&compressed_idx)?;

    let mut dummy_out = Vec::new();
    let mut dummy_seen = HashSet::new();
    let PVal::Dict(pairs) =
        parse_pickle_stream(&idx_pickle, false, "", &mut dummy_out, &mut dummy_seen)?
    else {
        return None;
    };

    let mut best: Option<(u8, String, u64, u64)> = None;
    for (k, v) in pairs {
        let Some(name) = k.as_str() else { continue };
        let low = name.replace('\\', "/").to_ascii_lowercase();
        let is_img = low.ends_with(".png")
            || low.ends_with(".jpg")
            || low.ends_with(".jpeg")
            || low.ends_with(".webp");
        if !is_img {
            continue;
        }
        let priority = if low.starts_with("gui/main_menu.") {
            0u8
        } else if low.starts_with("gui/overlay/main_menu.") {
            1
        } else if low.starts_with("images/") && low.contains("title") {
            2
        } else if low.starts_with("gui/game_menu.") {
            3
        } else if low.starts_with("gui/window_icon.") {
            4
        } else {
            continue;
        };
        let PVal::List(segs) = v else { continue };
        let Some(first) = segs.first() else { continue };
        let (off, sz) = match first {
            PVal::Tuple(t) | PVal::List(t) if t.len() >= 2 => match (&t[0], &t[1]) {
                (PVal::Int(o), PVal::Int(s)) => ((*o as u64) ^ key, (*s as u64) ^ key),
                _ => continue,
            },
            _ => continue,
        };
        if sz == 0 || sz as usize > MAX_IMG_BYTES {
            continue;
        }
        if best.as_ref().is_none_or(|b| priority < b.0) {
            best = Some((priority, name.to_string(), off, sz));
        }
    }

    let (_, name, off, sz) = best?;
    f.seek(SeekFrom::Start(off)).ok()?;
    let mut buf = vec![0u8; sz as usize];
    f.read_exact(&mut buf).ok()?;
    Some((name, buf))
}

#[cfg(test)]
mod tests {
    use super::is_renpy_ui_literal_noise;

    #[test]
    fn renpy_ui_literal_noise_preserves_escaped_brackets_and_skips_exprs() {
        assert!(!is_renpy_ui_literal_noise("[[We want you! {b}Yay!{/b}]"));
        assert!(!is_renpy_ui_literal_noise("[[beep]"));
        assert!(!is_renpy_ui_literal_noise("{{ok}"));
        assert!(!is_renpy_ui_literal_noise(r"\[CLICK!]"));
        assert!(!is_renpy_ui_literal_noise(r"\{bold}"));
        assert!(!is_renpy_ui_literal_noise("%H:%M [[something]"));
        assert!(is_renpy_ui_literal_noise("[a if b else c]"));
        assert!(is_renpy_ui_literal_noise("[player_name]"));
        assert!(is_renpy_ui_literal_noise("[[[player_name]]"));
        assert!(is_renpy_ui_literal_noise("%H:%M [note]"));
    }
}