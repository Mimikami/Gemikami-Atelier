use crate::CoreError;
use okm_protocol::EngineId;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use super::filters::*;

pub(crate) fn push_extracted(
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
    raw: &str,
    ctx: &str,
) {
    if !is_translatable_text(raw) {
        return;
    }
    if seen.insert(raw.to_string()) {
        out.push((raw.to_string(), ctx.to_string()));
    }
}

pub(crate) fn collect_files_recursive(dir: &Path, ext: &str, out: &mut Vec<PathBuf>, skip_dir: Option<&str>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if let Some(skip) = skip_dir {
                if p.file_name().and_then(|s| s.to_str()) == Some(skip) {
                    continue;
                }
            }
            collect_files_recursive(&p, ext, out, skip_dir);
        } else if p.is_file()
            && p.extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        {
            out.push(p);
        }
    }
}

pub(crate) fn has_cjk_or_kana(s: &str) -> bool {
    s.chars().any(has_cjk_or_kana_char)
}

pub(super) fn is_comma_param_list(raw: &str) -> bool {
    let parts: Vec<&str> = raw.split(',').map(|p| p.trim()).collect();
    if parts.len() < 3 {
        return false;
    }
    let tech_count = parts
        .iter()
        .filter(|p| {
            !p.is_empty()
                && p.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'))
        })
        .count();
    tech_count >= 2
}

pub(crate) fn is_safe_code_string(raw: &str) -> bool {
    if !is_translatable_text(raw) || !has_cjk_or_kana(raw) {
        return false;
    }
    let t = raw.trim();
    if t.chars().count() > 2000 {
        return false;
    }
    if t.starts_with('<') && t.ends_with('>') {
        return false;
    }
    let lower = t.to_ascii_lowercase();
    for prefix in [
        "http://",
        "https://",
        "file://",
        "data:",
        "chrome-extension://",
        "@param",
        "@desc",
        "@text",
        "@default",
        "@type",
        "@command",
        "@arg",
        "@plugindesc",
        "@help",
        "error:",
        "warning:",
        "throw ",
        "new error",
    ] {
        if lower.starts_with(prefix) {
            return false;
        }
    }
    for ext in [
        ".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp", ".ogg", ".m4a", ".wav", ".mp3", ".mp4",
        ".webm", ".json", ".js", ".css", ".html", ".ttf", ".otf", ".woff", ".woff2", ".svg",
        ".rpgmvp", ".rpgmvo", ".ks", ".tjs", ".rpy", ".rpyc", ".rvdata2", ".rvdata", ".rxdata",
    ] {
        if lower.ends_with(ext) {
            return false;
        }
    }
    for tok in [
        "/*",
        "*/",
        "// ",
        "function(",
        "function (",
        "=>",
        "===",
        "!==",
        "==",
        "!=",
        "&&",
        "||",
        "console.",
        "return ",
        "module.exports",
        "object.defineproperty",
        "$game",
        "scenemanager",
        "datamanager",
        "audiomanager",
        "imagemanager",
        "configmanager",
        "storagemanager",
        "battlemanager",
        "textmanager.",
        "item.meta",
        "this._",
        "$(",
        ".attr(",
        ".css(",
        ".val(",
        "#{",
        "};",
        "});",
        "undefined",
    ] {
        if lower.contains(tok) {
            return false;
        }
    }
    if t.ends_with(';') && (t.contains('(') || t.contains('=')) {
        return false;
    }
    true
}

fn is_technical_json_key(key: &str) -> bool {
    let trimmed = key.trim();
    let low = trimmed.to_ascii_lowercase();
    if matches!(
        low.as_str(),
        "file"
            | "filename"
            | "image"
            | "img"
            | "picture"
            | "pic"
            | "icon"
            | "se"
            | "bgm"
            | "bgs"
            | "me"
            | "audio"
            | "sound"
            | "voice"
            | "font"
            | "color"
            | "rgba"
            | "script"
            | "eval"
            | "code"
            | "formula"
            | "regex"
            | "pattern"
            | "switch"
            | "variable"
            | "key"
            | "id"
            | "tag"
            | "path"
            | "url"
            | "dir"
            | "folder"
            | "plugin"
            | "command"
            | "symbol"
            | "align"
            | "blend"
            | "opacity"
            | "x"
            | "y"
            | "width"
            | "height"
            | "tone"
            | "shader"
            | "keycode"
            | "trigger"
            | "offset"
            | "coord"
            | "zoom"
            | "angle"
            | "speed"
            | "frame"
            | "duration"
            | "delay"
            | "layer"
            | "priority"
            | "zindex"
            | "bitmap"
            | "sprite"
            | "layout"
            | "css"
            | "fontsize"
            | "lineheight"
            | "margin"
            | "padding"
            | "indent"
            | "prefix"
            | "suffix"
            | "condition"
            | "cond"
            | "filter"
            | "hue"
            | "pitch"
            | "volume"
            | "pan"
            | "param"
    ) {
        return true;
    }
    for prefix in [
        "资源-", "图片-", "平移-", "是否", "角度-", "位置-", "偏移-", "字体-", "透明", "缩放",
        "ピクチャ", "座標", "スイッチ", "変数", "ファイル", "画像", "効果音",
    ] {
        if trimmed.starts_with(prefix) {
            return true;
        }
    }
    if has_cjk_or_kana(trimmed)
        && (trimmed.ends_with("キー")
            || trimmed.ends_with("番号")
            || trimmed.ends_with("座標")
            || trimmed.ends_with("サイズ")
            || trimmed.ends_with("透明度")
            || trimmed.ends_with('X')
            || trimmed.ends_with('Y'))
    {
        return true;
    }
    false
}

fn strip_js_comments(src: &str) -> String {
    let mut out = String::with_capacity(src.len());
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                out.push('\\');
                let ch2 = src[i + 1..].chars().next().unwrap();
                out.push(ch2);
                i += 1 + ch2.len_utf8();
                continue;
            }
            let ch = src[i..].chars().next().unwrap();
            out.push(ch);
            if b == q {
                quote = None;
            }
            i += ch.len_utf8();
            continue;
        }
        if b == b'"' || b == b'\'' || b == b'`' {
            quote = Some(b);
            out.push(b as char);
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'/' {
                i += 2;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
                continue;
            }
            if bytes[i + 1] == b'*' {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
                out.push(' ');
                continue;
            }
        }
        // Safe to push UTF-8 char
        let ch = src[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn is_js_non_ui_literal_context(chars: &[char], lit_start: usize, lit_end: usize, s: &str) -> bool {
    let t = s.trim();
    if t.starts_with("!!!")
        || t.contains("プラグインは本体バージョン")
        || t.contains("パラメータで設定してください")
        || t.contains("適用対象タイプが存在していない")
    {
        return true;
    }

    let mut prev_idx = lit_start;
    while prev_idx > 0 && chars[prev_idx - 1].is_whitespace() {
        prev_idx -= 1;
    }
    let prev_ch = if prev_idx > 0 {
        Some(chars[prev_idx - 1])
    } else {
        None
    };

    let mut next_idx = lit_end;
    while next_idx < chars.len() && chars[next_idx].is_whitespace() {
        next_idx += 1;
    }
    let next_ch = chars.get(next_idx).copied();

    // 1. Bracket lookup: parameters['...'], args['...'], meta['...']
    if prev_ch == Some('[') && next_ch == Some(']') {
        return true;
    }
    // 2. Object literal property key: { 'key': val } or , 'key': val
    if next_ch == Some(':') && matches!(prev_ch, Some('{') | Some(',') | None) {
        return true;
    }

    // Inspect preceding statement snippet (back to ';', '{', '}', '\n', up to 160 chars)
    let mut stmt_start = prev_idx;
    let floor = prev_idx.saturating_sub(160);
    while stmt_start > floor {
        let ch = chars[stmt_start - 1];
        if ch == ';' || ch == '{' || ch == '}' || ch == '\n' {
            break;
        }
        stmt_start -= 1;
    }
    let before: String = chars[stmt_start..prev_idx].iter().collect();
    let before_trim = before.trim_end();
    let before_low = before_trim.to_ascii_lowercase();

    // 3. Equality / switch comparison
    if before_trim.ends_with("===")
        || before_trim.ends_with("!==")
        || before_trim.ends_with("==")
        || before_trim.ends_with("!=")
        || before_low == "case"
        || before_low.ends_with(" case")
    {
        return true;
    }

    // 4. Plugin command registration, param lookup, error/log/DOM APIs
    for pat in [
        "pluginmanager.registercommand(",
        "pluginmanager.parameters(",
        "getparam",
        "getarg",
        "getmeta",
        "parseparam",
        "console.",
        "throw ",
        "new error(",
        "error(",
        "alert(",
        "regexp(",
        "queryselector",
        "addeventlistener(",
        "createelement(",
        "getelementbyid(",
        "plugincommand",
    ] {
        if before_low.contains(pat) {
            return true;
        }
    }

    false
}

pub(crate) fn extract_js_string_literals(
    src: &str,
    ctx: &str,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) {
    let clean = strip_js_comments(src);
    let chars: Vec<char> = clean.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let q = chars[i];
        if q == '"' || q == '\'' || q == '`' {
            let lit_start = i;
            i += 1;
            let mut s = String::new();
            let mut has_tpl_expr = false;
            let mut closed = false;
            while i < chars.len() {
                let c = chars[i];
                if c == '\\' && i + 1 < chars.len() {
                    match chars[i + 1] {
                        'n' => s.push('\n'),
                        'r' => s.push('\r'),
                        't' => s.push('\t'),
                        '"' => s.push('"'),
                        '\'' => s.push('\''),
                        '`' => s.push('`'),
                        '\\' => s.push('\\'),
                        other => {
                            s.push('\\');
                            s.push(other);
                        }
                    }
                    i += 2;
                    continue;
                }
                if q == '`' && c == '$' && i + 1 < chars.len() && chars[i + 1] == '{' {
                    has_tpl_expr = true;
                }
                if c == q {
                    closed = true;
                    i += 1;
                    break;
                }
                if (q == '"' || q == '\'') && (c == '\n' || c == '\r') {
                    break;
                }
                s.push(c);
                i += 1;
            }
            let lit_end = i;
            if closed
                && !has_tpl_expr
                && !is_js_non_ui_literal_context(&chars, lit_start, lit_end, &s)
                && is_safe_code_string(&s)
            {
                push_extracted(out, seen, &s, ctx);
            }
        } else {
            i += 1;
        }
    }
}

pub(crate) fn extract_note_values(
    note: &str,
    ctx: &str,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) {
    let mut rest = note;
    while let Some(lt) = rest.find('<') {
        let after = &rest[lt + 1..];
        let Some(gt) = after.find('>') else {
            break;
        };
        let inside = &after[..gt];
        if let Some(colon) = inside.find(':') {
            let val = inside[colon + 1..].trim();
            if is_safe_code_string(val) && !is_comma_param_list(val) {
                push_extracted(out, seen, val, ctx);
            }
        }
        rest = &after[gt + 1..];
    }
}

pub(super) fn extract_json_value_recursive(
    val: &Value,
    key_hint: &str,
    ctx: &str,
    depth: usize,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) {
    if depth > 8 {
        return;
    }
    match val {
        Value::String(s) => {
            let t = s.trim();
            if (t.starts_with('{') && t.ends_with('}')) || (t.starts_with('[') && t.ends_with(']'))
            {
                if let Ok(nested) = serde_json::from_str::<Value>(t) {
                    extract_json_value_recursive(&nested, key_hint, ctx, depth + 1, out, seen);
                    return;
                }
            }
            if ctx.starts_with("PluginParam:")
                && (matches!(
                    t,
                    "右クリック"
                        | "左クリック"
                        | "中クリック"
                        | "シフト"
                        | "コントロール"
                        | "スペース"
                        | "エンター"
                        | "エスケープ"
                        | "タブ"
                ) || t.contains("メモ欄に<"))
            {
                return;
            }
            if !is_technical_json_key(key_hint) && is_safe_code_string(s) {
                push_extracted(out, seen, s, ctx);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                extract_json_value_recursive(item, key_hint, ctx, depth + 1, out, seen);
            }
        }
        Value::Object(map) => {
            for (k, v) in map {
                if is_technical_json_key(k) {
                    continue;
                }
                extract_json_value_recursive(v, k, ctx, depth + 1, out, seen);
            }
        }
        _ => {}
    }
}

pub(super) fn is_pure_mvmz_choice_condition(raw: &str) -> bool {
    let mut s = raw.trim().to_string();
    for cond_fn in ["en(", "if(", "hide("] {
        if let Some(pos) = s.find(cond_fn) {
            if let Some(end) = s[pos..].find(')') {
                s.replace_range(pos..pos + end + 1, "");
            }
        }
    }
    let mut cleaned = String::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() && chars[i + 1].is_ascii_alphabetic() {
            i += 2;
            if i < chars.len() && chars[i] == '[' {
                while i < chars.len() && chars[i] != ']' {
                    i += 1;
                }
                if i < chars.len() {
                    i += 1;
                }
            }
            continue;
        }
        cleaned.push(chars[i]);
        i += 1;
    }
    cleaned.trim().is_empty()
}

fn extract_mvmz_event_commands(
    cmds: &[Value],
    ctx: &str,
    out: &mut Vec<(String, String)>,
    seen: &mut HashSet<String>,
) {
    let mut i = 0usize;
    while i < cmds.len() {
        let code = cmds[i]["code"].as_i64().unwrap_or(0);
        let params = cmds[i]["parameters"].as_array();
        match code {
            101 => {
                if let Some(p) = params {
                    if let Some(speaker) = p.get(4).and_then(|v| v.as_str()) {
                        push_extracted(out, seen, speaker, &format!("{ctx} speaker"));
                    }
                }
            }
            401 => {
                let mut lines = Vec::new();
                while i < cmds.len() && cmds[i]["code"].as_i64() == Some(401) {
                    if let Some(line) = cmds[i]["parameters"]
                        .as_array()
                        .and_then(|p| p.first())
                        .and_then(|v| v.as_str())
                    {
                        lines.push(line.to_string());
                    }
                    i += 1;
                }
                let joined = lines.join("\n");
                if is_translatable_text(&joined) {
                    push_extracted(out, seen, &joined, ctx);
                }
                continue;
            }
            102 => {
                if let Some(choices) = params.and_then(|p| p.first()).and_then(|v| v.as_array()) {
                    for c in choices {
                        if let Some(s) = c.as_str() {
                            if !is_pure_mvmz_choice_condition(s) {
                                push_extracted(out, seen, s, &format!("{ctx} choice"));
                            }
                        }
                    }
                }
            }
            122 => {
                if let Some(p) = params {
                    if p.get(3).and_then(|v| v.as_i64()) == Some(4) {
                        if let Some(s) = p.get(4).and_then(|v| v.as_str()) {
                            extract_js_string_literals(s, &format!("{ctx} varScript"), out, seen);
                        }
                    }
                }
            }
            405 | 320 | 324 | 325 => {
                let text_idx = if code == 405 { 0 } else { 1 };
                if let Some(s) = params
                    .and_then(|p| p.get(text_idx))
                    .and_then(|v| v.as_str())
                {
                    let out_ctx = if code == 320 {
                        format!("{ctx} change_actor_name")
                    } else {
                        ctx.to_string()
                    };
                    push_extracted(out, seen, s, &out_ctx);
                }
            }
            356 => {
                if let Some(s) = params.and_then(|p| p.first()).and_then(|v| v.as_str()) {
                    let trimmed = s.trim();
                    if let Some((_, rest)) = trimmed.split_once(char::is_whitespace) {
                        let rest = rest.trim();
                        if is_safe_code_string(rest) {
                            push_extracted(out, seen, rest, &format!("{ctx} pluginCmd"));
                        }
                    }
                    extract_js_string_literals(trimmed, &format!("{ctx} pluginCmd"), out, seen);
                }
            }
            357 => {
                if let Some(args) = params.and_then(|p| p.get(3)) {
                    extract_json_value_recursive(
                        args,
                        "",
                        &format!("{ctx} pluginCmdMZ"),
                        0,
                        out,
                        seen,
                    );
                }
            }
            355 | 655 => {
                if let Some(s) = params.and_then(|p| p.first()).and_then(|v| v.as_str()) {
                    extract_js_string_literals(s, &format!("{ctx} script"), out, seen);
                }
            }
            _ => {}
        }
        i += 1;
    }
}

fn extract_mvmz_static(game_dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let data_dir = [game_dir.join("data"), game_dir.join("www").join("data")]
        .into_iter()
        .find(|p| p.is_dir());
    let Some(data_dir) = data_dir else {
        return out;
    };

    if let Ok(raw) = fs::read_to_string(data_dir.join("System.json")) {
        if let Ok(val) = serde_json::from_str::<Value>(&raw) {
            for key in ["gameTitle", "currencyUnit"] {
                if let Some(s) = val[key].as_str() {
                    push_extracted(&mut out, &mut seen, s, &format!("System.{key}"));
                }
            }
            for arr_key in [
                "elements",
                "skillTypes",
                "weaponTypes",
                "armorTypes",
                "equipTypes",
            ] {
                if let Some(arr) = val[arr_key].as_array() {
                    for item in arr {
                        if let Some(s) = item.as_str() {
                            push_extracted(&mut out, &mut seen, s, &format!("System.{arr_key}"));
                        }
                    }
                }
            }
            for sub in ["basic", "commands", "params"] {
                if let Some(arr) = val["terms"][sub].as_array() {
                    for item in arr {
                        if let Some(s) = item.as_str() {
                            push_extracted(&mut out, &mut seen, s, &format!("System.terms.{sub}"));
                        }
                    }
                }
            }
            if let Some(msgs) = val["terms"]["messages"].as_object() {
                for (mk, mv) in msgs {
                    if let Some(s) = mv.as_str() {
                        push_extracted(&mut out, &mut seen, s, &format!("System.messages.{mk}"));
                    }
                }
            }
        }
    }

    for db_name in [
        "Actors.json",
        "Classes.json",
        "Skills.json",
        "Items.json",
        "Weapons.json",
        "Armors.json",
        "Enemies.json",
        "States.json",
    ] {
        let p = data_dir.join(db_name);
        if let Ok(raw) = fs::read_to_string(&p) {
            if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&raw) {
                for (idx, item) in arr.iter().enumerate() {
                    if item.is_null() {
                        continue;
                    }
                    for field in [
                        "name",
                        "description",
                        "nickname",
                        "profile",
                        "message1",
                        "message2",
                        "message3",
                        "message4",
                    ] {
                        if let Some(s) = item[field].as_str() {
                            push_extracted(
                                &mut out,
                                &mut seen,
                                s,
                                &format!("{db_name}#{idx}.{field}"),
                            );
                        }
                    }
                    if let Some(note) = item["note"].as_str() {
                        extract_note_values(
                            note,
                            &format!("{db_name}#{idx}.note"),
                            &mut out,
                            &mut seen,
                        );
                    }
                }
            }
        }
    }

    if let Ok(raw) = fs::read_to_string(data_dir.join("CommonEvents.json")) {
        if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&raw) {
            for (idx, item) in arr.iter().enumerate() {
                if let Some(cmds) = item["list"].as_array() {
                    extract_mvmz_event_commands(
                        cmds,
                        &format!("CommonEvent#{idx}"),
                        &mut out,
                        &mut seen,
                    );
                }
            }
        }
    }

    if let Ok(raw) = fs::read_to_string(data_dir.join("Troops.json")) {
        if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&raw) {
            for (idx, troop) in arr.iter().enumerate() {
                if let Some(pages) = troop["pages"].as_array() {
                    for page in pages {
                        if let Some(cmds) = page["list"].as_array() {
                            extract_mvmz_event_commands(
                                cmds,
                                &format!("Troop#{idx}"),
                                &mut out,
                                &mut seen,
                            );
                        }
                    }
                }
            }
        }
    }

    if let Ok(rd) = fs::read_dir(&data_dir) {
        let mut map_files: Vec<PathBuf> = Vec::new();
        let mut extra_json_files: Vec<PathBuf> = Vec::new();
        for entry in rd.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if !name.to_ascii_lowercase().ends_with(".json") {
                continue;
            }
            if name.starts_with("Map") && name != "MapInfos.json" {
                map_files.push(p);
            } else if !matches!(
                name,
                "System.json"
                    | "Actors.json"
                    | "Classes.json"
                    | "Skills.json"
                    | "Items.json"
                    | "Weapons.json"
                    | "Armors.json"
                    | "Enemies.json"
                    | "States.json"
                    | "CommonEvents.json"
                    | "Troops.json"
                    | "MapInfos.json"
                    | "Animations.json"
                    | "Tilesets.json"
            ) {
                extra_json_files.push(p);
            }
        }
        map_files.sort();
        for mp in map_files {
            let fname = mp
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Map")
                .to_string();
            if let Ok(raw) = fs::read_to_string(&mp) {
                if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                    if let Some(dn) = val["displayName"].as_str() {
                        push_extracted(&mut out, &mut seen, dn, &format!("{fname}.displayName"));
                    }
                    if let Some(note) = val["note"].as_str() {
                        extract_note_values(note, &format!("{fname}.note"), &mut out, &mut seen);
                    }
                    if let Some(events) = val["events"].as_array() {
                        for (eidx, ev) in events.iter().enumerate() {
                            if ev.is_null() {
                                continue;
                            }
                            if let Some(pages) = ev["pages"].as_array() {
                                for page in pages {
                                    if let Some(cmds) = page["list"].as_array() {
                                        extract_mvmz_event_commands(
                                            cmds,
                                            &format!("{fname}.E{eidx}"),
                                            &mut out,
                                            &mut seen,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        extra_json_files.sort();
        for ep in extra_json_files {
            let fname = ep
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Extra.json")
                .to_string();
            if let Ok(raw) = fs::read_to_string(&ep) {
                if let Ok(val) = serde_json::from_str::<Value>(&raw) {
                    extract_json_value_recursive(&val, "", &fname, 0, &mut out, &mut seen);
                }
            }
        }
    }

    if let Some(js_dir) = [game_dir.join("js"), game_dir.join("www").join("js")]
        .into_iter()
        .find(|p| p.is_dir())
    {
        let mut enabled_plugins: Option<HashSet<String>> = None;
        if let Ok(raw) = fs::read_to_string(js_dir.join("plugins.js")) {
            if let (Some(lb), Some(rb)) = (raw.find('['), raw.rfind(']')) {
                if rb > lb {
                    if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&raw[lb..=rb]) {
                        let mut enabled = HashSet::new();
                        for p in arr {
                            if p["status"].as_bool() == Some(false) {
                                continue;
                            }
                            let pname = p["name"].as_str().unwrap_or("plugin").to_string();
                            enabled.insert(format!("{pname}.js"));
                            extract_json_value_recursive(
                                &p["parameters"],
                                "",
                                &format!("PluginParam:{pname}"),
                                0,
                                &mut out,
                                &mut seen,
                            );
                        }
                        enabled_plugins = Some(enabled);
                    }
                }
            }
        }

        let plugins_dir = js_dir.join("plugins");
        if plugins_dir.is_dir() {
            let mut plugin_files = Vec::new();
            collect_files_recursive(&plugins_dir, "js", &mut plugin_files, None);
            plugin_files.sort();
            for pp in plugin_files.into_iter().take(250) {
                let fname = pp
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("plugin.js");
                let fname_low = fname.to_ascii_lowercase();
                if fname_low == "graphicaldesignmode.js"
                    || fname_low == "devtoolsmanage.js"
                    || fname_low.ends_with(".min.js")
                {
                    continue;
                }
                if let Some(ref allow) = enabled_plugins {
                    if !allow.contains(fname) {
                        continue;
                    }
                }
                if fs::metadata(&pp).map(|m| m.len()).unwrap_or(0) > 2 * 1024 * 1024 {
                    continue;
                }
                if let Ok(src) = fs::read_to_string(&pp) {
                    extract_js_string_literals(&src, &format!("PluginJS:{fname}"), &mut out, &mut seen);
                }
            }
        }
    }

    out
}

pub(crate) fn extract_quoted_attr(line: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=\"");
    let start = line.find(&needle)? + needle.len();
    let rest = &line[start..];
    let end = rest.find('"')?;
    Some(rest[..end].to_string())
}

pub(crate) fn strip_tyrano_inline_tags(line: &str) -> String {
    let mut out = String::new();
    let mut in_bracket = false;
    let mut in_quote: Option<char> = None;
    let mut escaped = false;
    for ch in line.chars() {
        if !in_bracket {
            if ch == '[' {
                in_bracket = true;
            } else {
                out.push(ch);
            }
            continue;
        }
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
            in_bracket = false;
        }
    }
    out
}

pub(crate) fn extract_rpy_quoted_strings(line: &str) -> Vec<String> {
    let mut res = Vec::new();
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let q = chars[i];
        if q == '"' || q == '\'' {
            let mut s = String::new();
            i += 1;
            let mut closed = false;
            while i < chars.len() {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    match chars[i + 1] {
                        'n' => s.push('\n'),
                        't' => s.push('\t'),
                        '"' => s.push('"'),
                        '\'' => s.push('\''),
                        '\\' => s.push('\\'),
                        '[' => s.push_str("[["),
                        '{' => s.push_str("{{"),
                        '%' => s.push_str("%%"),
                        other => {
                            s.push('\\');
                            s.push(other);
                        }
                    }
                    i += 2;
                    continue;
                }
                if chars[i] == q {
                    closed = true;
                    i += 1;
                    break;
                }
                s.push(chars[i]);
                i += 1;
            }
            if closed {
                res.push(s);
            }
        } else {
            i += 1;
        }
    }
    res
}

pub fn extract_static_game_text(
    game_dir: &Path,
    engine_id: EngineId,
) -> Result<Vec<(String, String)>, CoreError> {
    if !game_dir.is_dir() {
        return Err(CoreError::InvalidConfig(format!(
            "游戏目录不存在: {}",
            game_dir.display()
        )));
    }
    let items = match engine_id {
        EngineId::RmMvmz => extract_mvmz_static(game_dir),
        EngineId::RmRgss => crate::extractors::extract_rgss_static(game_dir),
        EngineId::WolfRpg => crate::extractors::extract_wolf_static(game_dir),
        EngineId::TyranoWebshell => crate::extractors::extract_tyrano_deep(game_dir),
        EngineId::Renpy => crate::extractors::extract_renpy_deep(game_dir),
        EngineId::Krkr => crate::extractors::extract_krkr_deep(game_dir),
        EngineId::SrpgStudio => crate::extractors::extract_srpg_static(game_dir),
        _ => Vec::new(),
    };
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::extract_rpy_quoted_strings;

    #[test]
    fn extract_rpy_quoted_strings_normalizes_renpy_escapes() {
        assert_eq!(
            extract_rpy_quoted_strings(r#"e "Literal \[bracket\] and \{brace\} and 100\%""#),
            vec![r"Literal [[bracket\] and {{brace\} and 100%%".to_string()]
        );
        // Double backslash before [ stays literal backslash + [
        assert_eq!(
            extract_rpy_quoted_strings(r#"e "Path \\[name]""#),
            vec![r"Path \[name]".to_string()]
        );
        // Standard escapes remain preserved
        assert_eq!(
            extract_rpy_quoted_strings(r#"e "Line1\nLine2\t\"Q\"""#),
            vec!["Line1\nLine2\t\"Q\"".to_string()]
        );
    }
}