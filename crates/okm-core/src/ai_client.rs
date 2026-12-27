use crate::ai_providers::{
    AiProtocol, AiProviderConfig, PRESERVE_NAMES_FOREIGN_ONLY_RULE, PRESERVE_NAMES_PROMPT_RULE,
};
use crate::dpapi::redact_secret;
use crate::http_client::{send_http_request, HttpRequest};
use crate::CoreError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct BatchTranslateItem {
    pub index: usize,
    pub original: String,
    pub context: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviousContextLine {
    pub original: String,
    pub translated: String,
}

/// Returns `true` when the active provider/model or prompt preset is a dedicated,
/// prompt-sensitive translation model (such as SakuraLLM, GalTransl, Sugoi, HY-MT,
/// ALMA, NLLB, etc.) where injecting extra read-only previous context lines can
/// degrade or break output formatting.
pub fn should_skip_previous_context(provider: &AiProviderConfig, prompt_preset: &str) -> bool {
    if prompt_preset.trim().eq_ignore_ascii_case("sakura") {
        return true;
    }
    if provider
        .preset_id
        .as_deref()
        .is_some_and(|p| p.trim().eq_ignore_ascii_case("sakura"))
    {
        return true;
    }
    let model_low = provider.model.trim().to_ascii_lowercase();
    let name_low = provider.name.trim().to_ascii_lowercase();
    for field in [&model_low, &name_low] {
        if field.is_empty() {
            continue;
        }
        if field.contains("sakura")
            || field.contains("galtransl")
            || field.contains("sugoi")
            || field.contains("hy-mt")
            || field.contains("hunyuan-mt")
            || field.contains("towerinstruct")
            || field.contains("nllb")
            || field.contains("m2m100")
            || field.contains("madlad")
            || field.contains("opus-mt")
            || field == "alma"
            || field.starts_with("alma-")
            || field.starts_with("alma_")
            || field.contains("/alma-")
            || field.contains("/alma_")
        {
            return true;
        }
    }
    false
}

fn truncate_context_snippet(s: &str, max_chars: usize) -> String {
    let flat = s
        .replace('\r', " ")
        .replace('\n', " / ")
        .trim()
        .to_string();
    let mut chars = flat.chars();
    let prefix: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{prefix}…")
    } else {
        prefix
    }
}

#[derive(Debug, Clone, Default)]
pub struct BatchTranslateOutput {
    pub translations: HashMap<usize, String>,
    pub warnings: HashMap<usize, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderTestResult {
    pub ok: bool,
    pub latency_ms: u64,
    pub sample_output: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ParsedControlToken {
    /// Critical parameterized / structural / variable / plugin / printf control codes
    /// that must be preserved verbatim (or case-insensitively for standard 1-letter numeric RPG Maker codes).
    CriticalExact(String),
    /// Structural wrapper around translatable text, such as `\n<...>` or `\name[...]`.
    /// Stored as `(open_prefix, close_char)` e.g. `("\\n<", '>')` or `("\\name[", ']')`.
    CriticalWrapper(String, char),
    /// Non-fatal timing/pause/formatting codes (`\.`, `\|`, `\!`, `\^`, `\<`, `\>`, `\{`, `\}`, `\$`, `\g`, `\G`, `\n`, `\r`, `\\`, `\@`, `\%`).
    NonFatal(String),
}

fn contains_cjk_hanzi(s: &str) -> bool {
    s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

fn has_translatable_letters_or_cjk(s: &str) -> bool {
    s.chars().any(|c| {
        c.is_alphabetic()
            || matches!(
                c as u32,
                0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF
            )
    })
}

pub(crate) fn find_matching_bracket(chars: &[char], open_idx: usize) -> Option<usize> {
    let mut depth = 0usize;
    let max_idx = (open_idx + 192).min(chars.len());
    for (idx, &c) in chars.iter().enumerate().take(max_idx).skip(open_idx) {
        if c == '\n' || c == '\r' {
            return None;
        }
        if c == '[' {
            depth += 1;
        } else if c == ']' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(idx);
            }
        }
    }
    None
}

fn find_matching_angle(chars: &[char], open_idx: usize) -> Option<usize> {
    let mut depth = 0usize;
    let max_idx = (open_idx + 192).min(chars.len());
    for (idx, &c) in chars.iter().enumerate().take(max_idx).skip(open_idx) {
        if c == '\n' || c == '\r' {
            return None;
        }
        if c == '<' {
            depth += 1;
        } else if c == '>' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(idx);
            }
        }
    }
    None
}

fn is_ruby_cmd(cmd: &str) -> bool {
    cmd.eq_ignore_ascii_case("r")
        || cmd.eq_ignore_ascii_case("rb")
        || cmd.eq_ignore_ascii_case("ruby")
}

fn is_name_bracket_cmd(cmd: &str) -> bool {
    cmd.eq_ignore_ascii_case("name")
}

fn inner_has_plain_translatable_text(inner: &str) -> bool {
    let stripped = strip_control_tokens_keep_wrapper_text(inner, false);
    has_translatable_letters_or_cjk(&stripped)
}

fn is_valid_lowercase_n_bracket_inner(inner: &str) -> bool {
    let trimmed = inner.trim();
    if trimmed.is_empty() {
        return false;
    }
    // RPG Maker `\n[1]` uses numeric actor IDs or nested escapes like `\n[\V[1]]`;
    // avoid colliding with Ren'Py literal newline + variable interpolation like `Line1\n[mom]`.
    trimmed.chars().all(|c| c.is_ascii_digit()) || trimmed.starts_with('\\')
}

fn scan_backslash_cmd_end(chars: &[char], cmd_start: usize) -> usize {
    let first = chars[cmd_start];
    let allow_digits = first != 'n' && first != 'r';
    let mut end = cmd_start + 1;
    while end < chars.len()
        && (chars[end].is_ascii_alphabetic()
            || chars[end] == '_'
            || (allow_digits && chars[end].is_ascii_digit()))
    {
        end += 1;
    }
    end
}

pub(crate) fn is_non_renpy_control_bracket_inner(inner: &str) -> bool {
    if inner.is_empty()
        || inner.len() > 32
        || !inner.is_ascii()
        || inner.starts_with('[')
        || inner.starts_with('{')
        || !inner.chars().any(|c| c.is_ascii_alphabetic())
        || !inner.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '_' | '/' | '=' | '#' | '.' | '-' | ',' | ':' | '+' | ' ' | '!')
        })
    {
        return false;
    }
    let trimmed = inner.trim();
    if trimmed.is_empty() {
        return false;
    }
    // Multi-word UI labels like `[Press Enter]`, `[Key Item]`, `[Side Quest]` contain spaces
    // without `=`, unlike Tyrano tags (`[wait time=200]`, `[font size=24]`).
    if trimmed.contains(' ') {
        return trimmed.contains('=')
            && trimmed
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_lowercase() || *b == b'/');
    }
    // Single-token brackets: lowercase/`/`/`_` tags & vars (`[r]`, `[p]`, `[mom]`, `[player_name]`, `[/b]`)
    // or tokens containing code punctuation (`_`, `=`, `!`, `:`). Plain capitalized/uppercase UI labels
    // like `[Quest]`, `[Boss]`, `[Locked]`, `[NEW]`, `[Lv.1]` are translatable text outside Ren'Py.
    let first = trimmed.as_bytes()[0];
    first.is_ascii_lowercase()
        || first == b'/'
        || first == b'_'
        || trimmed.contains('_')
        || trimmed.contains('=')
        || trimmed.contains('!')
        || trimmed.contains(':')
}

pub(crate) fn is_control_brace_inner(inner: &str) -> bool {
    if inner.is_empty()
        || inner.len() > 32
        || !inner.is_ascii()
        || inner.starts_with('[')
        || inner.starts_with('{')
    {
        return false;
    }
    if inner.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    inner.chars().any(|c| c.is_ascii_alphabetic())
        && inner.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '_' | '/' | '=' | '#' | '.' | '-' | ',' | ':' | '+' | ' ')
        })
}

fn is_py_format_flag(c: char) -> bool {
    // Deliberately exclude ' ' (space flag) so English dialogue like "+10% score"
    // or "100% honest" is not misparsed as a printf specifier.
    matches!(c, '#' | '0' | '-' | '+')
}

fn is_py_format_conv(c: char) -> bool {
    matches!(
        c,
        'd' | 'i' | 'o' | 'u' | 'x' | 'X' | 'e' | 'E' | 'f' | 'F' | 'g' | 'G' | 'c' | 'r' | 's'
    )
}

fn match_py_format_spec_at(chars: &[char], i: usize) -> Option<(String, usize)> {
    if i >= chars.len() || chars[i] != '%' || i + 1 >= chars.len() || chars[i + 1] == '%' {
        return None;
    }
    // Named format specifier: %(name)[flags][width][.precision][length]type
    if chars[i + 1] == '(' {
        if let Some(rel_close) = chars[i + 2..].iter().position(|&c| c == ')') {
            let close_idx = i + 2 + rel_close;
            let key_slice = &chars[i + 2..close_idx];
            if !key_slice.is_empty() && !key_slice.iter().any(|c| *c == '\n' || *c == '\r') {
                let mut j = close_idx + 1;
                while j < chars.len() && is_py_format_flag(chars[j]) {
                    j += 1;
                }
                while j < chars.len() && chars[j].is_ascii_digit() {
                    j += 1;
                }
                if j < chars.len() && chars[j] == '.' {
                    j += 1;
                    while j < chars.len() && chars[j].is_ascii_digit() {
                        j += 1;
                    }
                }
                if j < chars.len() && matches!(chars[j], 'h' | 'l' | 'L') {
                    j += 1;
                }
                if j < chars.len() && is_py_format_conv(chars[j]) {
                    let tok: String = chars[i..=j].iter().collect();
                    return Some((tok, j + 1));
                }
            }
        }
        return None;
    }
    // Non-named format specifier: %[flags][width][.precision][length]type
    let prev_is_digit = i > 0 && chars[i - 1].is_ascii_digit();
    let mut j = i + 1;
    while j < chars.len() && is_py_format_flag(chars[j]) {
        j += 1;
    }
    while j < chars.len() && chars[j].is_ascii_digit() {
        j += 1;
    }
    if j < chars.len() && chars[j] == '.' {
        j += 1;
        while j < chars.len() && chars[j].is_ascii_digit() {
            j += 1;
        }
    }
    if j < chars.len() && matches!(chars[j], 'h' | 'l' | 'L') {
        j += 1;
    }
    if j < chars.len() && is_py_format_conv(chars[j]) {
        let next_is_alpha = j + 1 < chars.len() && chars[j + 1].is_ascii_alphabetic();
        if !prev_is_digit && !next_is_alpha {
            let tok: String = chars[i..=j].iter().collect();
            return Some((tok, j + 1));
        }
    }
    None
}

fn extract_python_format_specs(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut specs = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '%' && i + 1 < chars.len() {
            if chars[i + 1] == '%' {
                i += 2;
                continue;
            }
            if let Some((tok, next_i)) = match_py_format_spec_at(&chars, i) {
                specs.push(tok);
                i = next_i;
                continue;
            }
        }
        i += 1;
    }
    specs
}

fn parse_control_tokens_into(text: &str, out: &mut Vec<ParsedControlToken>, depth: usize) {
    if depth > 4 {
        return;
    }
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0usize;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            if next.is_ascii_alphabetic() {
                let end = scan_backslash_cmd_end(&chars, i + 1);
                let cmd: String = chars[i + 1..end].iter().collect();

                if end < chars.len() && chars[end] == '[' {
                    if let Some(close_idx) = find_matching_bracket(&chars, end) {
                        let inner: String = chars[end + 1..close_idx].iter().collect();
                        let allow_bracket = if cmd == "n" {
                            is_valid_lowercase_n_bracket_inner(&inner)
                        } else {
                            true
                        };
                        if allow_bracket {
                            let full: String = chars[i..=close_idx].iter().collect();
                            if is_ruby_cmd(&cmd) {
                                if inner.is_ascii() && !inner.is_empty() {
                                    out.push(ParsedControlToken::CriticalExact(full));
                                } else {
                                    parse_control_tokens_into(&inner, out, depth + 1);
                                }
                            } else if is_name_bracket_cmd(&cmd) {
                                if inner_has_plain_translatable_text(&inner) {
                                    out.push(ParsedControlToken::CriticalWrapper(
                                        format!("\\{cmd}["),
                                        ']',
                                    ));
                                    parse_control_tokens_into(&inner, out, depth + 1);
                                } else if !inner.trim().is_empty() {
                                    out.push(ParsedControlToken::CriticalExact(full));
                                }
                            } else if !inner.is_empty() {
                                out.push(ParsedControlToken::CriticalExact(full));
                            }
                            i = close_idx + 1;
                            continue;
                        }
                    }
                } else if cmd.len() <= 6 && end < chars.len() && chars[end] == '<' {
                    if let Some(close_idx) = find_matching_angle(&chars, end) {
                        let inner: String = chars[end + 1..close_idx].iter().collect();
                        let full: String = chars[i..=close_idx].iter().collect();
                        if inner_has_plain_translatable_text(&inner) {
                            out.push(ParsedControlToken::CriticalWrapper(
                                format!("\\{cmd}<"),
                                '>',
                            ));
                            parse_control_tokens_into(&inner, out, depth + 1);
                        } else if !inner.trim().is_empty() {
                            out.push(ParsedControlToken::CriticalExact(full));
                        }
                        i = close_idx + 1;
                        continue;
                    }
                }

                if matches!(next, 'n' | 'r' | 'G' | 'g') {
                    out.push(ParsedControlToken::NonFatal(format!("\\{next}")));
                    i += 2;
                    continue;
                }
            } else if matches!(next, '[' | ']') {
                i += 2;
                continue;
            } else if matches!(
                next,
                '\\' | '{' | '}' | '.' | '|' | '!' | '$' | '%' | '^' | '@' | '<' | '>'
            ) {
                out.push(ParsedControlToken::NonFatal(format!("\\{next}")));
                i += 2;
                continue;
            }
        } else if ch == '%' && i + 1 < chars.len() {
            let next = chars[i + 1];
            if next == '%' {
                i += 2;
                continue;
            }
            if let Some((tok, next_i)) = match_py_format_spec_at(&chars, i) {
                out.push(ParsedControlToken::CriticalExact(tok));
                i = next_i;
                continue;
            }
            if next.is_ascii_digit() {
                out.push(ParsedControlToken::CriticalExact(format!("%{next}")));
                i += 2;
                continue;
            }
        } else if i + 1 < chars.len()
            && ((ch == '[' && chars[i + 1] == '[') || (ch == '{' && chars[i + 1] == '{'))
        {
            i += 2;
            continue;
        } else if ch == '[' || ch == '{' {
            let close = if ch == '[' { ']' } else { '}' };
            if let Some(rel_close) = chars[i + 1..].iter().position(|&c| c == close) {
                if rel_close > 0 && rel_close <= 32 {
                    let inner: String = chars[i + 1..i + 1 + rel_close].iter().collect();
                    let is_ctrl = if ch == '[' {
                        is_non_renpy_control_bracket_inner(&inner)
                    } else {
                        is_control_brace_inner(&inner)
                    };
                    if is_ctrl {
                        out.push(ParsedControlToken::CriticalExact(format!(
                            "{ch}{inner}{close}"
                        )));
                        i += rel_close + 2;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
}

pub(crate) fn is_strippable_unbounded_bracket_var(inner: &str) -> bool {
    if inner.is_empty()
        || !inner.is_ascii()
        || inner.starts_with('[')
        || inner.starts_with('{')
        || !inner.chars().any(|c| c.is_ascii_alphabetic())
        || !inner.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '_' | '/' | '=' | '#' | '.' | '-' | ',' | ':' | '+' | ' ' | '!')
        })
    {
        return false;
    }
    let trimmed = inner.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.contains(' ') {
        return trimmed.contains('=')
            && trimmed
                .as_bytes()
                .first()
                .is_some_and(|b| b.is_ascii_lowercase() || *b == b'/');
    }
    let first = trimmed.as_bytes()[0];
    first.is_ascii_lowercase()
        || first == b'/'
        || first == b'_'
        || trimmed.contains('_')
        || trimmed.contains('=')
        || trimmed.contains('!')
        || trimmed.contains(':')
        || trimmed.contains('.')
}

pub(crate) fn is_strippable_unbounded_brace_tag(inner: &str) -> bool {
    if inner.is_empty()
        || !inner.is_ascii()
        || inner.starts_with('[')
        || inner.starts_with('{')
    {
        return false;
    }
    if inner.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    inner.chars().any(|c| c.is_ascii_alphabetic())
        && inner.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(c, '_' | '/' | '=' | '#' | '.' | '-' | ',' | ':' | '+' | ' ')
        })
}

pub(crate) fn find_matching_brace(chars: &[char], open_idx: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (idx, &ch) in chars.iter().enumerate().skip(open_idx) {
        if ch == '{' {
            depth += 1;
        } else if ch == '}' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(idx);
            }
        }
    }
    None
}

fn strip_control_tokens_keep_wrapper_text(text: &str, keep_wrapper_inner: bool) -> String {
    strip_control_tokens_keep_wrapper_text_for_mode(text, keep_wrapper_inner, false)
}

pub fn strip_control_tokens_keep_wrapper_text_for_mode(
    text: &str,
    keep_wrapper_inner: bool,
    is_renpy: bool,
) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            if next.is_ascii_alphabetic() {
                let end = scan_backslash_cmd_end(&chars, i + 1);
                let cmd: String = chars[i + 1..end].iter().collect();
                if end < chars.len() && chars[end] == '[' {
                    if let Some(close_idx) = find_matching_bracket(&chars, end) {
                        let inner: String = chars[end + 1..close_idx].iter().collect();
                        let allow_bracket = if cmd == "n" {
                            is_valid_lowercase_n_bracket_inner(&inner)
                        } else {
                            true
                        };
                        if allow_bracket {
                            if keep_wrapper_inner
                                && (is_name_bracket_cmd(&cmd)
                                    || (is_ruby_cmd(&cmd) && !inner.is_ascii()))
                            {
                                out.push(' ');
                                out.push_str(&strip_control_tokens_keep_wrapper_text_for_mode(
                                    &inner, true, is_renpy,
                                ));
                                out.push(' ');
                            }
                            i = close_idx + 1;
                            continue;
                        }
                    }
                } else if cmd.len() <= 6 && end < chars.len() && chars[end] == '<' {
                    if let Some(close_idx) = find_matching_angle(&chars, end) {
                        let inner: String = chars[end + 1..close_idx].iter().collect();
                        if keep_wrapper_inner && inner_has_plain_translatable_text(&inner) {
                            out.push(' ');
                            out.push_str(&strip_control_tokens_keep_wrapper_text_for_mode(
                                &inner, true, is_renpy,
                            ));
                            out.push(' ');
                        }
                        i = close_idx + 1;
                        continue;
                    }
                }
                if matches!(next, 'n' | 'r' | 'G' | 'g') {
                    out.push(' ');
                    i += 2;
                    continue;
                }
            } else if matches!(next, '[' | ']') {
                out.push(next);
                i += 2;
                continue;
            } else if matches!(
                next,
                '\\' | '{' | '}' | '.' | '|' | '!' | '$' | '%' | '^' | '@' | '<' | '>'
            ) {
                i += 2;
                continue;
            }
        } else if ch == '%' && i + 1 < chars.len() {
            let next = chars[i + 1];
            if next == '%' {
                out.push('%');
                i += 2;
                continue;
            }
            if let Some((_, next_i)) = match_py_format_spec_at(&chars, i) {
                out.push(' ');
                i = next_i;
                continue;
            }
            if next.is_ascii_digit() {
                out.push(' ');
                i += 2;
                continue;
            }
        } else if i + 1 < chars.len() && ((ch == '[' && chars[i + 1] == '[') || (ch == '{' && chars[i + 1] == '{')) {
            out.push(ch);
            i += 2;
            continue;
        } else if ch == '[' || ch == '{' {
            let close_idx_opt = if ch == '[' {
                find_matching_bracket(&chars, i)
            } else {
                find_matching_brace(&chars, i)
            };
            if let Some(close_idx) = close_idx_opt {
                let inner: String = chars[i + 1..close_idx].iter().collect();
                if !inner.is_empty() {
                    let is_ctrl = if is_renpy {
                        true
                    } else if ch == '[' {
                        is_non_renpy_control_bracket_inner(&inner)
                            || is_strippable_unbounded_bracket_var(&inner)
                    } else {
                        is_control_brace_inner(&inner) || is_strippable_unbounded_brace_tag(&inner)
                    };
                    if is_ctrl {
                        out.push(' ');
                        i = close_idx + 1;
                        continue;
                    }
                }
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

fn normalize_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Extracts game engine control tokens that should be preserved during translation.
pub fn extract_control_tokens(text: &str) -> Vec<String> {
    let mut parsed = Vec::new();
    parse_control_tokens_into(text, &mut parsed, 0);
    parsed
        .into_iter()
        .map(|tok| match tok {
            ParsedControlToken::CriticalExact(s) | ParsedControlToken::NonFatal(s) => s,
            ParsedControlToken::CriticalWrapper(prefix, close) => format!("{prefix}...{close}"),
        })
        .collect()
}

pub fn is_renpy_context(ctx: &str) -> bool {
    ctx.starts_with("renpy") || ctx.contains(".rpy")
}

#[derive(Default)]
struct RenpyMarkupInfo {
    brackets: Vec<String>,
    bracket_spans: Vec<(usize, String)>,
    tags: Vec<String>,
    tag_spans: Vec<(usize, String)>,
    unclosed_open_brackets: bool,
    unclosed_open_braces: bool,
    #[allow(dead_code)]
    stray_close_brackets: bool,
    stray_close_braces: usize,
    escaped_double_brackets: usize,
    escaped_double_braces: usize,
}

fn parse_renpy_markup(text: &str, skip_backslash_codes: bool) -> RenpyMarkupInfo {
    let chars: Vec<char> = text.chars().collect();
    let mut info = RenpyMarkupInfo::default();
    let mut i = 0usize;
    let mut br_depth = 0usize;
    let mut br_start = 0usize;
    let mut tg_depth = 0usize;
    let mut tg_start = 0usize;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            if skip_backslash_codes && matches!(next, '[' | ']' | '{' | '}' | '\\') {
                i += 2;
                continue;
            }
            if skip_backslash_codes && br_depth == 0 && tg_depth == 0 && next.is_ascii_alphabetic() {
                let end = scan_backslash_cmd_end(&chars, i + 1);
                if end < chars.len() && chars[end] == '[' {
                    if let Some(close_idx) = find_matching_bracket(&chars, end) {
                        let cmd: String = chars[i + 1..end].iter().collect();
                        let inner: String = chars[end + 1..close_idx].iter().collect();
                        if cmd != "n" || is_valid_lowercase_n_bracket_inner(&inner) {
                            i = close_idx + 1;
                            continue;
                        }
                    }
                } else if end - (i + 1) <= 6 && end < chars.len() && chars[end] == '<' {
                    if let Some(close_idx) = find_matching_angle(&chars, end) {
                        i = close_idx + 1;
                        continue;
                    }
                }
            }
        }
        if br_depth == 0 && tg_depth == 0 && i + 1 < chars.len() {
            if ch == '[' && chars[i + 1] == '[' {
                info.escaped_double_brackets += 1;
                i += 2;
                continue;
            }
            if ch == '{' && chars[i + 1] == '{' {
                info.escaped_double_braces += 1;
                i += 2;
                continue;
            }
        }
        if tg_depth == 0 {
            if ch == '[' {
                if br_depth == 0 {
                    br_start = i;
                }
                br_depth += 1;
                i += 1;
                continue;
            }
            if ch == ']' {
                if br_depth == 0 {
                    info.stray_close_brackets = true;
                } else {
                    br_depth -= 1;
                    if br_depth == 0 {
                        let tok: String = chars[br_start..=i].iter().collect();
                        info.bracket_spans.push((br_start, tok.clone()));
                        info.brackets.push(tok);
                    }
                }
                i += 1;
                continue;
            }
        }
        if br_depth == 0 {
            if ch == '{' {
                if tg_depth == 0 {
                    tg_start = i;
                }
                tg_depth += 1;
                i += 1;
                continue;
            }
            if ch == '}' {
                if tg_depth == 0 {
                    info.stray_close_braces += 1;
                } else {
                    tg_depth -= 1;
                    if tg_depth == 0 {
                        let tok: String = chars[tg_start..=i].iter().collect();
                        info.tag_spans.push((tg_start, tok.clone()));
                        info.tags.push(tok);
                    }
                }
                i += 1;
                continue;
            }
        }
        i += 1;
    }

    if br_depth > 0 {
        info.unclosed_open_brackets = true;
    }
    if tg_depth > 0 {
        info.unclosed_open_braces = true;
    }
    info
}

fn double_extra_unescaped_delims(
    text: &str,
    open_ch: char,
    extra: &[String],
    spans: &[(usize, String)],
) -> (String, bool) {
    let mut remaining: HashMap<&str, usize> = HashMap::new();
    for tok in extra {
        *remaining.entry(tok.as_str()).or_insert(0) += 1;
    }
    let mut insert_positions: Vec<usize> = Vec::new();
    for (char_idx, tok) in spans {
        if let Some(cnt) = remaining.get_mut(tok.as_str()) {
            if *cnt > 0 {
                *cnt -= 1;
                insert_positions.push(*char_idx);
            }
        }
    }
    if insert_positions.is_empty() {
        return (text.to_string(), false);
    }
    insert_positions.sort_unstable_by(|a, b| b.cmp(a));
    let mut chars: Vec<char> = text.chars().collect();
    for pos in insert_positions {
        if pos <= chars.len() {
            chars.insert(pos, open_ch);
        }
    }
    (chars.into_iter().collect(), true)
}

fn parse_tag_name(tok: &str) -> Option<(bool, String)> {
    let inner = tok.strip_prefix('{')?.strip_suffix('}')?.trim();
    if inner.is_empty() || inner.starts_with('#') {
        return None;
    }
    let (is_close, rest) = if let Some(after) = inner.strip_prefix('/') {
        (true, after.trim())
    } else {
        (false, inner)
    };
    let name = rest.split('=').next().unwrap_or("").trim();
    if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
        return None;
    }
    Some((is_close, name.to_ascii_lowercase()))
}

fn paired_tag_names(tags: &[String]) -> std::collections::HashSet<String> {
    let mut opens = std::collections::HashSet::new();
    let mut closes = std::collections::HashSet::new();
    let mut stack: Vec<String> = Vec::new();
    for tok in tags {
        if let Some((is_close, name)) = parse_tag_name(tok) {
            if is_close {
                closes.insert(name.clone());
                if stack.last().is_some_and(|top| top == &name) {
                    stack.pop();
                } else {
                    return std::collections::HashSet::new();
                }
            } else {
                opens.insert(name.clone());
                stack.push(name);
            }
        }
    }
    if !stack.is_empty() {
        return std::collections::HashSet::new();
    }
    opens.intersection(&closes).cloned().collect()
}

fn dedup_missing_and_extra(orig: &[String], trans: &[String]) -> (Vec<String>, Vec<String>) {
    let mut missing = Vec::new();
    for tok in orig {
        if !trans.contains(tok) && !missing.contains(tok) {
            missing.push(tok.clone());
        }
    }
    let mut extra = Vec::new();
    for tok in trans {
        if !orig.contains(tok) && !extra.contains(tok) {
            extra.push(tok.clone());
        }
    }
    (missing, extra)
}

fn multiset_missing_and_extra(
    expected: &[String],
    actual: &[String],
) -> (Vec<String>, Vec<String>) {
    let mut remaining: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for tok in actual {
        *remaining.entry(tok.as_str()).or_insert(0) += 1;
    }
    let mut missing = Vec::new();
    for tok in expected {
        if let Some(cnt) = remaining.get_mut(tok.as_str()) {
            if *cnt > 0 {
                *cnt -= 1;
                continue;
            }
        }
        missing.push(tok.clone());
    }

    let mut needed: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for tok in expected {
        *needed.entry(tok.as_str()).or_insert(0) += 1;
    }
    let mut extra = Vec::new();
    for tok in actual {
        if let Some(cnt) = needed.get_mut(tok.as_str()) {
            if *cnt > 0 {
                *cnt -= 1;
                continue;
            }
        }
        extra.push(tok.clone());
    }
    (missing, extra)
}

fn filter_renpy_brackets_for_mode(items: &[String], strict_no_extra: bool) -> Vec<String> {
    if strict_no_extra {
        items.to_vec()
    } else {
        items
            .iter()
            .filter(|b| {
                b.strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .is_some_and(is_non_renpy_control_bracket_inner)
            })
            .cloned()
            .collect()
    }
}

fn filter_renpy_tags_for_mode(items: &[String], strict_no_extra: bool) -> Vec<String> {
    if strict_no_extra {
        items.to_vec()
    } else {
        items
            .iter()
            .filter(|tg| {
                tg.strip_prefix('{')
                    .and_then(|s| s.strip_suffix('}'))
                    .is_some_and(is_control_brace_inner)
            })
            .cloned()
            .collect()
    }
}

fn check_paired_tag_nesting(o_tags: &[String], t_tags: &[String]) -> bool {
    let paired = paired_tag_names(o_tags);
    if paired.is_empty() {
        return true;
    }
    let mut stack: Vec<String> = Vec::new();
    for tok in t_tags {
        if let Some((is_close, name)) = parse_tag_name(tok) {
            if !paired.contains(&name) {
                continue;
            }
            if is_close {
                if stack.last().is_some_and(|top| top == &name) {
                    stack.pop();
                } else {
                    return false;
                }
            } else {
                stack.push(name);
            }
        }
    }
    stack.is_empty()
}

fn format_token_count_diffs(expected: &[String], actual: &[String]) -> Vec<String> {
    let mut exp_counts: HashMap<&str, usize> = HashMap::new();
    let mut act_counts: HashMap<&str, usize> = HashMap::new();
    let mut order: Vec<&str> = Vec::new();
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for tok in expected {
        *exp_counts.entry(tok.as_str()).or_insert(0) += 1;
        if seen.insert(tok.as_str()) {
            order.push(tok.as_str());
        }
    }
    for tok in actual {
        *act_counts.entry(tok.as_str()).or_insert(0) += 1;
        if seen.insert(tok.as_str()) {
            order.push(tok.as_str());
        }
    }
    let mut diffs = Vec::new();
    for tok in order {
        let e = exp_counts.get(tok).copied().unwrap_or(0);
        let a = act_counts.get(tok).copied().unwrap_or(0);
        if e != a {
            diffs.push(format!("{tok} 应为 {e} 个、实际 {a} 个"));
        }
    }
    diffs
}

pub fn describe_renpy_markup_mismatch(
    original: &str,
    translated: &str,
    strict_no_extra: bool,
) -> Option<String> {
    let skip_bs = !strict_no_extra;
    let o = parse_renpy_markup(original, skip_bs);
    let t = parse_renpy_markup(translated, skip_bs);
    let mut reasons = Vec::new();

    let o_brackets = filter_renpy_brackets_for_mode(&o.brackets, strict_no_extra);
    let t_brackets = filter_renpy_brackets_for_mode(&t.brackets, strict_no_extra);
    if strict_no_extra || !o_brackets.is_empty() {
        if t.unclosed_open_brackets && !o.unclosed_open_brackets {
            reasons.push("方括号未闭合".to_string());
        } else if strict_no_extra {
            let diffs = format_token_count_diffs(&o_brackets, &t_brackets);
            if !diffs.is_empty() {
                reasons.push(format!("变量数量不匹配: {}", diffs.join("; ")));
            }
        } else {
            let (missing_br, extra_br) = dedup_missing_and_extra(&o_brackets, &t_brackets);
            if !extra_br.is_empty() {
                reasons.push(format!("非法变量插值: {}", extra_br.join(", ")));
            }
            if !missing_br.is_empty() {
                reasons.push(format!("缺少变量插值: {}", missing_br.join(", ")));
            }
        }
    }

    let o_tags = filter_renpy_tags_for_mode(&o.tags, strict_no_extra);
    let t_tags = filter_renpy_tags_for_mode(&t.tags, strict_no_extra);
    if strict_no_extra || !o_tags.is_empty() {
        if t.unclosed_open_braces && !o.unclosed_open_braces {
            reasons.push("花括号标签未闭合".to_string());
        } else {
            let mut tag_count_mismatch = false;
            if strict_no_extra {
                let diffs = format_token_count_diffs(&o_tags, &t_tags);
                if !diffs.is_empty() {
                    tag_count_mismatch = true;
                    reasons.push(format!("标签数量不匹配: {}", diffs.join("; ")));
                }
            } else {
                let (missing_tg, extra_tg) = dedup_missing_and_extra(&o_tags, &t_tags);
                if !extra_tg.is_empty() {
                    tag_count_mismatch = true;
                    reasons.push(format!("非法文本标签: {}", extra_tg.join(", ")));
                }
                if !missing_tg.is_empty() {
                    tag_count_mismatch = true;
                    reasons.push(format!("缺少文本标签: {}", missing_tg.join(", ")));
                }
            }
            if !tag_count_mismatch && !check_paired_tag_nesting(&o_tags, &t_tags) {
                reasons.push("文本标签嵌套或闭合顺序错误".to_string());
            }
        }
    }

    if strict_no_extra {
        if t.stray_close_braces > o.stray_close_braces {
            reasons.push("存在多余的右花括号 }".to_string());
        }
        let o_pct = extract_python_format_specs(original);
        let t_pct = extract_python_format_specs(translated);
        let pct_diffs = format_token_count_diffs(&o_pct, &t_pct);
        if !pct_diffs.is_empty() {
            reasons.push(format!("格式化占位符不匹配: {}", pct_diffs.join("; ")));
        }
    }

    if reasons.is_empty() {
        None
    } else {
        Some(reasons.join("；"))
    }
}

fn collect_repeated_paired_tag_hint(items: &[BatchTranslateItem]) -> Option<String> {
    let mut item_notes: Vec<String> = Vec::new();
    for item in items {
        let is_renpy = is_renpy_context(&item.context);
        let info = parse_renpy_markup(&item.original, !is_renpy);
        let tags = filter_renpy_tags_for_mode(&info.tags, is_renpy);
        let paired = paired_tag_names(&tags);
        if paired.is_empty() {
            continue;
        }
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for tok in &tags {
            if let Some((false, name)) = parse_tag_name(tok) {
                if paired.contains(&name) {
                    *counts.entry(name).or_insert(0) += 1;
                }
            }
        }
        let repeated: Vec<String> = counts
            .into_iter()
            .filter(|(_, cnt)| *cnt >= 2)
            .map(|(name, cnt)| format!("{{{name}}}...{{/{name}}}×{cnt}"))
            .collect();
        if !repeated.is_empty() {
            item_notes.push(format!("键 {} 含 {}", item.index, repeated.join("、")));
            if item_notes.len() >= 12 {
                break;
            }
        }
    }
    if item_notes.is_empty() {
        return None;
    }
    Some(format!(
        "\n\n重复成对格式标签精确计数提示：{}。本批包含重复出现的成对格式标签（如 {{i}}...{{/i}}、{{b}}...{{/b}}、{{u}}...{{/u}}、{{s}}...{{/s}} 等），译文必须严格按原文**精确对数**一对一保留并正确闭合，严禁合并成一对、增减次数、遗漏闭合标签或改写标签名；即使中文调整语序，也请把每对标签贴合对应强调词并保持总对数完全一致。",
        item_notes.join("；")
    ))
}

pub fn check_renpy_markup_safety(
    original: &str,
    translated: &str,
    strict_no_extra: bool,
) -> Option<String> {
    let skip_bs = !strict_no_extra;
    let o = parse_renpy_markup(original, skip_bs);
    let t = parse_renpy_markup(translated, skip_bs);

    let o_brackets = filter_renpy_brackets_for_mode(&o.brackets, strict_no_extra);
    let t_brackets = filter_renpy_brackets_for_mode(&t.brackets, strict_no_extra);

    if strict_no_extra || !o_brackets.is_empty() {
        if t.unclosed_open_brackets && !o.unclosed_open_brackets {
            return Some("方括号未闭合".into());
        }
        let (missing_br, extra_br) = if strict_no_extra {
            multiset_missing_and_extra(&o_brackets, &t_brackets)
        } else {
            dedup_missing_and_extra(&o_brackets, &t_brackets)
        };
        if !extra_br.is_empty() {
            return Some(format!("非法变量插值: {}", extra_br.join(", ")));
        }
        if !missing_br.is_empty() {
            return Some(format!("缺少变量插值: {}", missing_br.join(", ")));
        }
    }

    let o_tags = filter_renpy_tags_for_mode(&o.tags, strict_no_extra);
    let t_tags = filter_renpy_tags_for_mode(&t.tags, strict_no_extra);

    if strict_no_extra || !o_tags.is_empty() {
        if t.unclosed_open_braces && !o.unclosed_open_braces {
            return Some("花括号标签未闭合".into());
        }
        let (missing_tg, extra_tg) = if strict_no_extra {
            multiset_missing_and_extra(&o_tags, &t_tags)
        } else {
            dedup_missing_and_extra(&o_tags, &t_tags)
        };
        if !extra_tg.is_empty() {
            return Some(format!("非法文本标签: {}", extra_tg.join(", ")));
        }
        if !missing_tg.is_empty() {
            return Some(format!("缺少文本标签: {}", missing_tg.join(", ")));
        }
        if !check_paired_tag_nesting(&o_tags, &t_tags) {
            return Some("文本标签未正确闭合".into());
        }
    }

    if strict_no_extra {
        if t.stray_close_braces > o.stray_close_braces {
            return Some("存在多余的右花括号 }".into());
        }
        let o_pct = extract_python_format_specs(original);
        let t_pct = extract_python_format_specs(translated);
        let (missing_pct, extra_pct) = multiset_missing_and_extra(&o_pct, &t_pct);
        if !extra_pct.is_empty() {
            return Some(format!("非法格式化占位符: {}", extra_pct.join(", ")));
        }
        if !missing_pct.is_empty() {
            return Some(format!("缺少格式化占位符: {}", missing_pct.join(", ")));
        }
    }

    None
}

pub fn try_repair_renpy_markup(original: &str, translated: &str) -> Option<String> {
    try_repair_renpy_markup_for_mode(original, translated, true)
}

pub fn try_repair_renpy_markup_for_mode(
    original: &str,
    translated: &str,
    strict: bool,
) -> Option<String> {
    let skip_bs = !strict;
    let o = parse_renpy_markup(original, skip_bs);
    let mut t = parse_renpy_markup(translated, skip_bs);
    if (t.unclosed_open_brackets && !o.unclosed_open_brackets)
        || (t.unclosed_open_braces && !o.unclosed_open_braces)
        || (strict && t.stray_close_braces > o.stray_close_braces)
    {
        return None;
    }

    let mut repaired = translated.to_string();
    let mut changed = false;

    if strict {
        let br_deficit = o
            .escaped_double_brackets
            .saturating_sub(t.escaped_double_brackets);
        if br_deficit > 0 {
            let (_, extra_br) = multiset_missing_and_extra(&o.brackets, &t.brackets);
            if !extra_br.is_empty() && extra_br.len() <= br_deficit {
                let (next_repaired, did_double) =
                    double_extra_unescaped_delims(&repaired, '[', &extra_br, &t.bracket_spans);
                if did_double {
                    repaired = next_repaired;
                    changed = true;
                    t = parse_renpy_markup(&repaired, skip_bs);
                    if (t.unclosed_open_brackets && !o.unclosed_open_brackets)
                        || (t.unclosed_open_braces && !o.unclosed_open_braces)
                        || (strict && t.stray_close_braces > o.stray_close_braces)
                    {
                        return None;
                    }
                }
            }
        }

        let tg_deficit = o
            .escaped_double_braces
            .saturating_sub(t.escaped_double_braces);
        if tg_deficit > 0 {
            let (_, extra_tg) = multiset_missing_and_extra(&o.tags, &t.tags);
            if !extra_tg.is_empty() && extra_tg.len() <= tg_deficit {
                let (next_repaired, did_double) =
                    double_extra_unescaped_delims(&repaired, '{', &extra_tg, &t.tag_spans);
                if did_double {
                    repaired = next_repaired;
                    changed = true;
                    t = parse_renpy_markup(&repaired, skip_bs);
                    if (t.unclosed_open_brackets && !o.unclosed_open_brackets)
                        || (t.unclosed_open_braces && !o.unclosed_open_braces)
                        || (strict && t.stray_close_braces > o.stray_close_braces)
                    {
                        return None;
                    }
                }
            }
        }
    }

    let filter_brackets = |items: &[String]| -> Vec<String> {
        if strict {
            items.to_vec()
        } else {
            items
                .iter()
                .filter(|b| {
                    b.strip_prefix('[')
                        .and_then(|s| s.strip_suffix(']'))
                        .is_some_and(is_non_renpy_control_bracket_inner)
                })
                .cloned()
                .collect()
        }
    };
    let filter_tags = |items: &[String]| -> Vec<String> {
        if strict {
            items.to_vec()
        } else {
            items
                .iter()
                .filter(|tg| {
                    tg.strip_prefix('{')
                        .and_then(|s| s.strip_suffix('}'))
                        .is_some_and(is_control_brace_inner)
                })
                .cloned()
                .collect()
        }
    };
    let (missing_br, extra_br) = if strict {
        multiset_missing_and_extra(&filter_brackets(&o.brackets), &filter_brackets(&t.brackets))
    } else {
        dedup_missing_and_extra(&filter_brackets(&o.brackets), &filter_brackets(&t.brackets))
    };
    let (missing_tg, extra_tg) = if strict {
        multiset_missing_and_extra(&filter_tags(&o.tags), &filter_tags(&t.tags))
    } else {
        dedup_missing_and_extra(&filter_tags(&o.tags), &filter_tags(&t.tags))
    };

    if missing_br.len() == 1 && extra_br.len() == 1 {
        repaired = repaired.replace(&extra_br[0], &missing_br[0]);
        changed = true;
    }

    if missing_tg.len() == 1 && extra_tg.len() == 1 {
        repaired = repaired.replace(&extra_tg[0], &missing_tg[0]);
        changed = true;
    } else if missing_tg.len() == 2 && extra_tg.len() == 2 {
        let m_open = missing_tg.iter().find(|s| !s.starts_with("{/"));
        let m_close = missing_tg.iter().find(|s| s.starts_with("{/"));
        let e_open = extra_tg.iter().find(|s| !s.starts_with("{/"));
        let e_close = extra_tg.iter().find(|s| s.starts_with("{/"));
        if let (Some(mo), Some(mc), Some(eo), Some(ec)) = (m_open, m_close, e_open, e_close) {
            if let (Some((false, mo_n)), Some((true, mc_n)), Some((false, eo_n)), Some((true, ec_n))) = (
                parse_tag_name(mo),
                parse_tag_name(mc),
                parse_tag_name(eo),
                parse_tag_name(ec),
            ) {
                if mo_n == mc_n && eo_n == ec_n {
                    repaired = repaired.replace(eo, mo).replace(ec, mc);
                    changed = true;
                }
            }
        }
    }

    if changed && check_renpy_markup_safety(original, &repaired, strict).is_none() {
        Some(repaired)
    } else {
        None
    }
}

fn normalize_std_single_letter_rpg_codes_in(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '\\' && i + 2 < chars.len() {
            let cmd = chars[i + 1];
            if matches!(cmd.to_ascii_lowercase(), 'n' | 'p' | 'v' | 'c' | 'i') && chars[i + 2] == '[' {
                if let Some(close_idx) = find_matching_bracket(&chars, i + 2) {
                    let inner: String = chars[i + 3..close_idx].iter().collect();
                    if !inner.is_empty()
                        && (inner.chars().all(|c| c.is_ascii_digit()) || inner.starts_with('\\'))
                    {
                        out.push('\\');
                        out.push(cmd.to_ascii_uppercase());
                        out.push('[');
                        out.push_str(&normalize_std_single_letter_rpg_codes_in(&inner));
                        out.push(']');
                        i = close_idx + 1;
                        continue;
                    }
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

fn normalize_critical_token_key(tok: &str) -> String {
    // Allow ASCII case-insensitive match for standard single-letter RPG Maker codes
    // (`\n[1]` <-> `\N[1]`, `\n[\V[1]]` <-> `\N[\v[1]]`, `\p[1]`, `\v[1]`, `\c[2]`, `\i[3]`)
    // and for structural namebox wrappers (`\n<\C[2]\n[1]>` <-> `\N<\c[2]\N[1]>`, `\name[\n[1]]` <-> `\NAME[\N[1]]`).
    let chars: Vec<char> = tok.chars().collect();
    if chars.len() >= 5 && chars[0] == '\\' && chars[1].is_ascii_alphabetic() {
        let end = scan_backslash_cmd_end(&chars, 1);
        let cmd: String = chars[1..end].iter().collect();
        if end < chars.len() && chars[end] == '[' && chars[chars.len() - 1] == ']' {
            let inner: String = chars[end + 1..chars.len() - 1].iter().collect();
            if cmd.len() == 1
                && matches!(cmd.as_bytes()[0].to_ascii_lowercase(), b'n' | b'p' | b'v' | b'c' | b'i')
                && !inner.is_empty()
                && (inner.chars().all(|c| c.is_ascii_digit()) || inner.starts_with('\\'))
            {
                return format!(
                    "\\{}[{}]",
                    cmd.to_ascii_uppercase(),
                    normalize_std_single_letter_rpg_codes_in(&inner)
                );
            }
            if is_name_bracket_cmd(&cmd) {
                return format!(
                    "\\{}[{}]",
                    cmd.to_ascii_lowercase(),
                    normalize_std_single_letter_rpg_codes_in(&inner)
                );
            }
        } else if cmd.len() <= 6
            && end < chars.len()
            && chars[end] == '<'
            && chars[chars.len() - 1] == '>'
        {
            let inner: String = chars[end + 1..chars.len() - 1].iter().collect();
            return format!(
                "\\{}<{}>",
                cmd.to_ascii_lowercase(),
                normalize_std_single_letter_rpg_codes_in(&inner)
            );
        }
    }
    tok.to_string()
}

fn normalize_wrapper_key(prefix: &str, close: char) -> (String, char) {
    (prefix.to_ascii_lowercase(), close)
}

fn has_name_tag_backslash(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 2 < bytes.len() {
            let next = bytes[i + 1];
            if matches!(next, b'n' | b'N') && matches!(bytes[i + 2], b'[' | b'<') {
                return true;
            }
            if next == b'n'
                && i + 5 < bytes.len()
                && bytes[i + 2].eq_ignore_ascii_case(&b'a')
                && bytes[i + 3].eq_ignore_ascii_case(&b'm')
                && bytes[i + 4].eq_ignore_ascii_case(&b'e')
                && bytes[i + 5] == b'['
            {
                return true;
            }
            if next == b'N'
                && i + 5 < bytes.len()
                && bytes[i + 2].eq_ignore_ascii_case(&b'a')
                && bytes[i + 3].eq_ignore_ascii_case(&b'm')
                && bytes[i + 4].eq_ignore_ascii_case(&b'e')
                && bytes[i + 5] == b'['
            {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Counts standalone literal `\n`, `\r`, `\t` two-character sequences that are not
/// escaped backslashes (`\\`), RPG Maker namebox/actor tags (`\n[digits/\...]`, `\n<...>`,
/// `\name[...]`), or ruby/tab bracket tags (`\r[...]`, `\rb[...]`, `\ruby[...]`, `\t[...]`).
fn count_standalone_literal_escapes(s: &str) -> (usize, usize, usize) {
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    let (mut lit_n, mut lit_r, mut lit_t) = (0usize, 0usize, 0usize);

    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            if next == '\\' {
                i += 2;
                continue;
            }
            if next == 'n' {
                if chars.get(i + 2) == Some(&'[') {
                    if let Some(close_idx) = find_matching_bracket(&chars, i + 2) {
                        let inner: String = chars[i + 3..close_idx].iter().collect();
                        if is_valid_lowercase_n_bracket_inner(&inner) {
                            i += 3;
                            continue;
                        }
                    }
                } else if chars.get(i + 2) == Some(&'<')
                    && find_matching_angle(&chars, i + 2).is_some()
                {
                    i += 3;
                    continue;
                } else if i + 6 < chars.len()
                    && chars[i + 2].eq_ignore_ascii_case(&'a')
                    && chars[i + 3].eq_ignore_ascii_case(&'m')
                    && chars[i + 4].eq_ignore_ascii_case(&'e')
                    && chars[i + 5] == '['
                    && find_matching_bracket(&chars, i + 5).is_some()
                {
                    i += 5;
                    continue;
                }
                lit_n += 1;
                i += 2;
                continue;
            }
            if next == 'r' {
                if chars.get(i + 2) == Some(&'[')
                    && find_matching_bracket(&chars, i + 2).is_some()
                {
                    i += 3;
                    continue;
                }
                if i + 4 < chars.len()
                    && chars[i + 2].eq_ignore_ascii_case(&'b')
                    && chars[i + 3] == '['
                    && find_matching_bracket(&chars, i + 3).is_some()
                {
                    i += 3;
                    continue;
                }
                if i + 6 < chars.len()
                    && chars[i + 2].eq_ignore_ascii_case(&'u')
                    && chars[i + 3].eq_ignore_ascii_case(&'b')
                    && chars[i + 4].eq_ignore_ascii_case(&'y')
                    && chars[i + 5] == '['
                    && find_matching_bracket(&chars, i + 5).is_some()
                {
                    i += 5;
                    continue;
                }
                lit_r += 1;
                i += 2;
                continue;
            }
            if next == 't' {
                if chars.get(i + 2) == Some(&'[')
                    && find_matching_bracket(&chars, i + 2).is_some()
                {
                    i += 3;
                    continue;
                }
                lit_t += 1;
                i += 2;
                continue;
            }
        }
        i += 1;
    }

    (lit_n, lit_r, lit_t)
}

/// Checks whether critical parameterized/structural control codes (e.g. `\N[n]`, `\n[n]`,
/// `\P[n]`, `\V[n]`, `\C[n]`, `\I[n]`, `\n<...>`, `\name[...]`, `\FF[...]`, `\cself[...]`,
/// `\cdb[...]`, `%1`, `%s`, `[tag]`, `{tag}`) were lost, split, or corrupted during translation.
/// Non-fatal timing/pause codes (`\.`, `\|`, `\!`, `\^`, `\<`, `\>`, `\g`, `\G`, standalone `\n`, etc.)
/// are intentionally NOT treated as fatal here (they remain warning-only in `check_control_token_mismatch`).
pub fn check_critical_control_code_corruption(original: &str, translated: &str) -> Option<String> {
    let mut orig_parsed = Vec::new();
    parse_control_tokens_into(original, &mut orig_parsed, 0);
    let mut trans_parsed = Vec::new();
    parse_control_tokens_into(translated, &mut trans_parsed, 0);

    let mut orig_exact_counts: HashMap<String, (usize, String)> = HashMap::new();
    let mut orig_wrapper_counts: HashMap<(String, char), usize> = HashMap::new();
    for tok in &orig_parsed {
        match tok {
            ParsedControlToken::CriticalExact(s) => {
                let key = normalize_critical_token_key(s);
                let entry = orig_exact_counts
                    .entry(key)
                    .or_insert_with(|| (0, s.clone()));
                entry.0 += 1;
            }
            ParsedControlToken::CriticalWrapper(prefix, close) => {
                *orig_wrapper_counts
                    .entry(normalize_wrapper_key(prefix, *close))
                    .or_insert(0) += 1;
            }
            ParsedControlToken::NonFatal(_) => {}
        }
    }

    let mut trans_exact_counts: HashMap<String, (usize, String)> = HashMap::new();
    let mut trans_wrapper_counts: HashMap<(String, char), usize> = HashMap::new();
    for tok in &trans_parsed {
        match tok {
            ParsedControlToken::CriticalExact(s) => {
                let key = normalize_critical_token_key(s);
                let entry = trans_exact_counts
                    .entry(key)
                    .or_insert_with(|| (0, s.clone()));
                entry.0 += 1;
            }
            ParsedControlToken::CriticalWrapper(prefix, close) => {
                *trans_wrapper_counts
                    .entry(normalize_wrapper_key(prefix, *close))
                    .or_insert(0) += 1;
            }
            ParsedControlToken::NonFatal(_) => {}
        }
    }

    let mut missing = Vec::new();
    for tok in &orig_parsed {
        match tok {
            ParsedControlToken::CriticalExact(s) => {
                let key = normalize_critical_token_key(s);
                let need = orig_exact_counts.get(&key).map(|v| v.0).unwrap_or(0);
                let have = trans_exact_counts.get(&key).map(|v| v.0).unwrap_or(0);
                if have < need && !missing.contains(s) {
                    missing.push(s.clone());
                }
            }
            ParsedControlToken::CriticalWrapper(prefix, close) => {
                let wkey = normalize_wrapper_key(prefix, *close);
                let need = orig_wrapper_counts.get(&wkey).copied().unwrap_or(0);
                let have = trans_wrapper_counts.get(&wkey).copied().unwrap_or(0);
                let label = format!("{prefix}...{close}");
                if have < need && !missing.contains(&label) {
                    missing.push(label);
                }
            }
            ParsedControlToken::NonFatal(_) => {}
        }
    }

    if !missing.is_empty() {
        return Some(format!("关键控制符丢失或损坏: {}", missing.join(", ")));
    }

    // Reject extra/hallucinated critical control codes and wrappers (bidirectional count check).
    let mut extra = Vec::new();
    for tok in &trans_parsed {
        match tok {
            ParsedControlToken::CriticalExact(s) => {
                let key = normalize_critical_token_key(s);
                let need = orig_exact_counts.get(&key).map(|v| v.0).unwrap_or(0);
                let have = trans_exact_counts.get(&key).map(|v| v.0).unwrap_or(0);
                let is_bs_or_pct = s.starts_with('\\') || s.starts_with('%');
                let too_many = if is_bs_or_pct {
                    have > need
                } else {
                    need > 0 && have > need
                };
                if too_many && !extra.contains(s) {
                    extra.push(s.clone());
                }
            }
            ParsedControlToken::CriticalWrapper(prefix, close) => {
                let wkey = normalize_wrapper_key(prefix, *close);
                let need = orig_wrapper_counts.get(&wkey).copied().unwrap_or(0);
                let have = trans_wrapper_counts.get(&wkey).copied().unwrap_or(0);
                if have > need {
                    let label = format!("{prefix}...{close}");
                    if !extra.contains(&label) {
                        extra.push(label);
                    }
                }
            }
            ParsedControlToken::NonFatal(_) => {}
        }
    }
    if !extra.is_empty() {
        return Some(format!("非法新增关键控制符: {}", extra.join(", ")));
    }

    let (o_n, o_r, o_t) = count_standalone_literal_escapes(original);
    let (t_n, t_r, t_t) = count_standalone_literal_escapes(translated);
    let mut extra_lit = Vec::new();
    if t_n > o_n {
        extra_lit.push("\\n");
    }
    if t_r > o_r {
        extra_lit.push("\\r");
    }
    if t_t > o_t {
        extra_lit.push("\\t");
    }
    if !extra_lit.is_empty() {
        return Some(format!("非法新增字面转义符: {}", extra_lit.join(", ")));
    }

    None
}

pub fn check_control_token_mismatch(original: &str, translated: &str) -> Option<String> {
    if let Some(crit) = check_critical_control_code_corruption(original, translated) {
        return Some(crit);
    }
    let mut orig_parsed = Vec::new();
    parse_control_tokens_into(original, &mut orig_parsed, 0);
    let mut missing = Vec::new();
    if !orig_parsed.is_empty() {
        let mut trans_parsed = Vec::new();
        parse_control_tokens_into(translated, &mut trans_parsed, 0);
        let trans_nonfatal: Vec<String> = trans_parsed
            .into_iter()
            .filter_map(|t| match t {
                ParsedControlToken::NonFatal(s) => Some(s),
                _ => None,
            })
            .collect();
        for tok in orig_parsed {
            if let ParsedControlToken::NonFatal(s) = tok {
                // Ignore literal newline `\n` when the model emits actual newline char
                if s == "\\n" && translated.contains('\n') {
                    continue;
                }
                if !trans_nonfatal.contains(&s) && !translated.contains(&s) && !missing.contains(&s)
                {
                    missing.push(s);
                }
            }
        }
    }
    if missing.is_empty() {
        check_renpy_markup_safety(original, translated, false)
    } else {
        Some(format!("缺少控制符: {}", missing.join(", ")))
    }
}

#[derive(Debug, Clone, Default)]
struct ProtectedTextPlan {
    sent_text: String,
    leading_prefix: String,
    trailing_suffix: String,
    normalized_lower_n_brackets: Vec<String>,
    normalized_lower_n_angle: bool,
}

fn is_opaque_strippable_plugin_cmd(cmd: &str) -> bool {
    if cmd.len() < 2 {
        return false;
    }
    // Never strip WOLF RPG value/variable codes or display-name/ruby commands from the sentence body
    // because they carry inline grammatical meaning (noun/value/speaker/ruby).
    let low = cmd.to_ascii_lowercase();
    !matches!(
        low.as_str(),
        "cself" | "csave" | "cdb" | "udb" | "sdb" | "sys" | "font" | "name" | "ruby" | "rb"
    )
}

fn match_leading_opaque_control_span(chars: &[char], start: usize) -> Option<usize> {
    if start + 1 >= chars.len() || chars[start] != '\\' {
        return None;
    }
    let next = chars[start + 1];
    if !next.is_ascii_alphabetic() {
        return None;
    }
    let end = scan_backslash_cmd_end(chars, start + 1);
    let cmd: String = chars[start + 1..end].iter().collect();
    if end < chars.len() && chars[end] == '[' {
        if let Some(close_idx) = find_matching_bracket(chars, end) {
            let inner: String = chars[end + 1..close_idx].iter().collect();
            if is_opaque_strippable_plugin_cmd(&cmd) && !inner.is_empty() {
                return Some(close_idx + 1);
            }
            if is_name_bracket_cmd(&cmd) && !inner.trim().is_empty() && !inner_has_plain_translatable_text(&inner) {
                return Some(close_idx + 1);
            }
        }
    } else if cmd.len() <= 6 && end < chars.len() && chars[end] == '<' {
        if let Some(close_idx) = find_matching_angle(chars, end) {
            let inner: String = chars[end + 1..close_idx].iter().collect();
            if !inner.trim().is_empty() && !inner_has_plain_translatable_text(&inner) {
                return Some(close_idx + 1);
            }
        }
    }
    None
}

/// Pre-send protection for tricky RPG Maker / plugin control codes:
/// 1. Strips leading/trailing pure opaque plugin/namebox tags (e.g. `\FFF[...]`, `\FF[...]`, `\FH[ON]`, `\AA[N]`, `\n<\n[1]>`)
///    and re-attaches them verbatim after translation.
/// 2. Temporarily normalizes lowercase `\n[digits]` / `\n[\V[1]]` -> `\N[...]` (and `\n<` -> `\N<`) when non-colliding
///    so LLMs do not confuse `\n` with a newline escape and split `\n` from `[1]` or `<...>`.
fn protect_control_codes_for_send(original: &str) -> ProtectedTextPlan {
    let chars: Vec<char> = original.chars().collect();
    let mut prefix_end = 0usize;
    while let Some(next_pos) = match_leading_opaque_control_span(&chars, prefix_end) {
        prefix_end = next_pos;
    }
    // Preserve any immediate newline separator after stripped leading opaque codes
    // so LLMs trimming leading newlines in JSON strings do not lose line breaks.
    if prefix_end > 0 {
        while prefix_end < chars.len() && (chars[prefix_end] == '\r' || chars[prefix_end] == '\n') {
            prefix_end += 1;
        }
    }

    // Also strip trailing pure opaque plugin codes (e.g. `\FF[close]\FH[OFF]`).
    let mut suffix_start = chars.len();
    loop {
        if suffix_start <= prefix_end {
            break;
        }
        // Scan backwards for a backslash starting an opaque span that ends exactly at `suffix_start`.
        let mut found_start = None;
        let search_floor = suffix_start.saturating_sub(196).max(prefix_end);
        for cand in (search_floor..suffix_start).rev() {
            if chars[cand] == '\\' {
                if let Some(span_end) = match_leading_opaque_control_span(&chars, cand) {
                    if span_end == suffix_start {
                        found_start = Some(cand);
                        break;
                    }
                }
            }
        }
        if let Some(st) = found_start {
            suffix_start = st;
        } else {
            break;
        }
    }
    if suffix_start < chars.len() {
        while suffix_start > prefix_end
            && (chars[suffix_start - 1] == '\r' || chars[suffix_start - 1] == '\n')
        {
            suffix_start -= 1;
        }
    }

    let (leading_prefix, core_slice, trailing_suffix) = if prefix_end < suffix_start {
        let core_candidate: String = chars[prefix_end..suffix_start].iter().collect();
        if !core_candidate.trim().is_empty() && has_translatable_letters_or_cjk(&core_candidate) {
            (
                chars[..prefix_end].iter().collect(),
                core_candidate,
                chars[suffix_start..].iter().collect(),
            )
        } else {
            (String::new(), original.to_string(), String::new())
        }
    } else {
        (String::new(), original.to_string(), String::new())
    };

    // Disambiguate lowercase `\n[digits]` / `\n[\V[1]]` -> `\N[...]` when the core doesn't already contain `\N[...]`.
    let core_chars: Vec<char> = core_slice.chars().collect();
    let mut sent = String::with_capacity(core_slice.len());
    let mut normalized_lower_n_brackets = Vec::new();
    let has_upper_n_angle = core_slice.contains("\\N<");
    let mut normalized_lower_n_angle = false;
    let mut i = 0usize;
    while i < core_chars.len() {
        if core_chars[i] == '\\' && i + 2 < core_chars.len() && core_chars[i + 1] == 'n' {
            if core_chars[i + 2] == '[' {
                if let Some(close_idx) = find_matching_bracket(&core_chars, i + 2) {
                    let inner: String = core_chars[i + 3..close_idx].iter().collect();
                    if is_valid_lowercase_n_bracket_inner(&inner) {
                        let upper = format!("\\N[{inner}]");
                        if !core_slice.contains(&upper) {
                            sent.push_str(&upper);
                            if !normalized_lower_n_brackets.contains(&inner) {
                                normalized_lower_n_brackets.push(inner);
                            }
                            i = close_idx + 1;
                            continue;
                        }
                    }
                }
            } else if core_chars[i + 2] == '<'
                && !has_upper_n_angle
                && find_matching_angle(&core_chars, i + 2).is_some()
            {
                sent.push_str("\\N<");
                normalized_lower_n_angle = true;
                i += 3;
                continue;
            }
        }
        sent.push(core_chars[i]);
        i += 1;
    }

    ProtectedTextPlan {
        sent_text: sent,
        leading_prefix,
        trailing_suffix,
        normalized_lower_n_brackets,
        normalized_lower_n_angle,
    }
}

fn restore_protected_control_codes(plan: &ProtectedTextPlan, translated: &str) -> String {
    if translated.trim().is_empty() {
        return String::new();
    }
    let mut restored = translated.to_string();
    for inner in &plan.normalized_lower_n_brackets {
        let upper = format!("\\N[{inner}]");
        let lower = format!("\\n[{inner}]");
        restored = restored.replace(&upper, &lower);
    }
    if plan.normalized_lower_n_angle {
        restored = restored.replace("\\N<", "\\n<");
    }
    if !plan.leading_prefix.is_empty() && !restored.starts_with(&plan.leading_prefix) {
        restored = format!("{}{restored}", plan.leading_prefix);
    }
    if !plan.trailing_suffix.is_empty() && !restored.ends_with(&plan.trailing_suffix) {
        restored.push_str(&plan.trailing_suffix);
    }
    restored
}

pub fn contains_kana(s: &str) -> bool {
    s.chars().any(|c| ('\u{3040}'..='\u{30FF}').contains(&c))
}

pub fn contains_cyrillic(s: &str) -> bool {
    s.chars().any(|c| ('\u{0400}'..='\u{04FF}').contains(&c))
}

pub fn contains_hangul(s: &str) -> bool {
    s.chars().any(|c| ('\u{AC00}'..='\u{D7AF}').contains(&c))
}

pub fn latin_word_count(s: &str) -> usize {
    let mut count = 0usize;
    let mut run = 0usize;
    for ch in s.chars() {
        if ch.is_ascii_alphabetic() {
            run += 1;
        } else {
            if run >= 2 {
                count += 1;
            }
            run = 0;
        }
    }
    if run >= 2 {
        count += 1;
    }
    count
}

pub fn is_standalone_speaker_context(ctx: &str) -> bool {
    let c = ctx.trim();
    if matches!(
        c,
        "speaker"
            | "renpy.who"
            | "tyrano.speaker"
            | "wolf.speaker"
            | "srpg.speaker"
            | "srpg.unit.name"
            | "srpg.npc.name"
            | "srpg.map.getenemylist"
            | "srpg.map.getallylist"
            | "srpg.restarea.getallylist"
            | "actor.name"
            | "change_actor_name"
            | "window.actorName"
            | "window.partyName"
            | "Window_Base.actor_name"
            | "Window_Base.party_member_name"
    ) || c.starts_with("Character:")
        || c.ends_with(" speaker")
        || c.ends_with(" char")
        || c.ends_with(" chara")
        || c.ends_with("actor.name")
        || c.contains("change_actor_name")
    {
        return true;
    }
    // Match Actors database name fields only (e.g. `Actors.json#1.name`, `Actors.1.name`, `Actors#1.name`, `Actors:1.name`),
    // never `.profile` / `.nickname` / `.description` / `.note`.
    (c.starts_with("Actors.") || c.starts_with("Actors#") || c.starts_with("Actors:"))
        && c.ends_with(".name")
}

pub fn is_common_english_ui_word(s: &str) -> bool {
    matches!(
        s.trim()
            .trim_end_matches(|c: char| matches!(c, '.' | '!' | '?' | ':'))
            .to_ascii_lowercase()
            .as_str(),
        "keyboard"
            | "mouse"
            | "gamepad"
            | "spacebar"
            | "calibration"
            | "settings"
            | "options"
            | "load"
            | "save"
            | "help"
            | "exit"
            | "back"
            | "return"
            | "history"
            | "skip"
            | "auto"
            | "preferences"
            | "continue"
            | "start"
            | "title"
            | "menu"
            | "download"
            | "confirm"
            | "cancel"
            | "delete"
            | "reset"
            | "default"
            | "volume"
            | "language"
            | "display"
            | "window"
            | "fullscreen"
            | "sound"
            | "music"
            | "voice"
            | "controls"
            | "credits"
            | "about"
            | "yes"
            | "no"
    )
}

fn normalize_role_token(word: &str) -> String {
    word.trim_matches(|c: char| {
        matches!(
            c,
            '.' | '!' | '?' | ':' | ',' | '#' | '-' | '(' | ')' | '"' | '\''
        )
    })
    .to_ascii_lowercase()
}

pub fn is_common_kinship_or_role_word(word: &str) -> bool {
    matches!(
        normalize_role_token(word).as_str(),
        "dad"
            | "daddy"
            | "papa"
            | "father"
            | "stepdad"
            | "stepfather"
            | "step-dad"
            | "step-father"
            | "mom"
            | "mommy"
            | "mum"
            | "mummy"
            | "mama"
            | "mother"
            | "stepmom"
            | "stepmother"
            | "step-mom"
            | "step-mother"
            | "uncle"
            | "aunt"
            | "auntie"
            | "aunty"
            | "brother"
            | "bro"
            | "stepbrother"
            | "step-brother"
            | "sister"
            | "sis"
            | "stepsister"
            | "step-sister"
            | "grandpa"
            | "granddad"
            | "grandfather"
            | "grandma"
            | "granny"
            | "grandmother"
            | "gramps"
            | "son"
            | "stepson"
            | "daughter"
            | "stepdaughter"
            | "cousin"
            | "nephew"
            | "niece"
            | "husband"
            | "wife"
            | "hubby"
            | "boyfriend"
            | "girlfriend"
            | "lover"
            | "partner"
            | "parent"
            | "parents"
            | "family"
            | "child"
            | "kid"
            | "kids"
            | "baby"
            | "twin"
            | "twins"
            | "sibling"
            | "siblings"
            | "mr"
            | "mrs"
            | "ms"
            | "miss"
            | "sir"
            | "madam"
            | "ma'am"
            | "master"
            | "mistress"
            | "lord"
            | "lady"
            | "king"
            | "queen"
            | "prince"
            | "princess"
            | "duke"
            | "duchess"
            | "baron"
            | "baroness"
            | "count"
            | "countess"
            | "emperor"
            | "empress"
            | "knight"
            | "paladin"
            | "hero"
            | "heroine"
            | "villain"
            | "demon"
            | "god"
            | "goddess"
            | "saint"
            | "witch"
            | "wizard"
            | "mage"
            | "priest"
            | "priestess"
            | "nun"
            | "monk"
            | "bishop"
            | "elder"
            | "chief"
            | "captain"
            | "commander"
            | "general"
            | "admiral"
            | "sergeant"
            | "lieutenant"
            | "colonel"
            | "officer"
            | "soldier"
            | "guard"
            | "guards"
            | "sentinel"
            | "warrior"
            | "assassin"
            | "thief"
            | "bandit"
            | "pirate"
            | "mercenary"
            | "adventurer"
            | "guildmaster"
            | "doctor"
            | "dr"
            | "nurse"
            | "therapist"
            | "counselor"
            | "professor"
            | "prof"
            | "teacher"
            | "sensei"
            | "tutor"
            | "principal"
            | "headmaster"
            | "headmistress"
            | "coach"
            | "instructor"
            | "mentor"
            | "student"
            | "classmate"
            | "roommate"
            | "schoolmate"
            | "senpai"
            | "kouhai"
            | "boss"
            | "manager"
            | "director"
            | "president"
            | "ceo"
            | "secretary"
            | "assistant"
            | "receptionist"
            | "clerk"
            | "cashier"
            | "waiter"
            | "waitress"
            | "bartender"
            | "barmaid"
            | "chef"
            | "cook"
            | "baker"
            | "shopkeeper"
            | "merchant"
            | "vendor"
            | "trader"
            | "innkeeper"
            | "landlord"
            | "landlady"
            | "butler"
            | "maid"
            | "servant"
            | "slave"
            | "driver"
            | "pilot"
            | "mechanic"
            | "engineer"
            | "scientist"
            | "researcher"
            | "detective"
            | "inspector"
            | "police"
            | "cop"
            | "sheriff"
            | "judge"
            | "lawyer"
            | "attorney"
            | "mayor"
            | "governor"
            | "minister"
            | "senator"
            | "reporter"
            | "journalist"
            | "photographer"
            | "actor"
            | "actress"
            | "singer"
            | "idol"
            | "dancer"
            | "artist"
            | "writer"
            | "bouncer"
            | "bodyguard"
            | "trainer"
            | "farmer"
            | "blacksmith"
            | "alchemist"
            | "healer"
            | "librarian"
            | "neighbor"
            | "neighbour"
            | "friend"
            | "stranger"
            | "guest"
            | "customer"
            | "client"
            | "patient"
            | "passenger"
            | "pedestrian"
            | "villager"
            | "townsperson"
            | "citizen"
            | "crowd"
            | "audience"
            | "everyone"
            | "everybody"
            | "nobody"
            | "someone"
            | "somebody"
            | "anyone"
            | "anybody"
            | "others"
            | "narrator"
            | "announcer"
            | "intercom"
            | "system"
            | "voice"
            | "voices"
            | "phone"
            | "radio"
            | "tv"
            | "host"
            | "hostess"
            | "man"
            | "woman"
            | "boy"
            | "girl"
            | "gentleman"
            | "person"
            | "people"
            | "men"
            | "women"
            | "boys"
            | "girls"
            | "worker"
            | "pledger"
            | "cafeteria"
            | "prep"
            | "random"
            | "hot"
            | "thot"
            | "gyaru"
            | "employee"
            | "staff"
            | "janitor"
            | "custodian"
            | "barista"
            | "intern"
            | "volunteer"
            | "bystander"
            | "onlooker"
            | "spectator"
            | "patron"
            | "shopper"
            | "caller"
            | "texter"
            | "sender"
            | "cheerleader"
            | "bully"
            | "punk"
            | "thug"
            | "gangster"
            | "biker"
            | "nerd"
            | "jock"
            | "goth"
            | "slut"
            | "whore"
            | "brat"
            | "pervert"
            | "creep"
            | "stripper"
            | "hooker"
            | "escort"
            | "paramedic"
            | "firefighter"
            | "dispatcher"
            | "operator"
            | "cameraman"
            | "commentator"
            | "freshman"
            | "sophomore"
            | "delinquent"
            | "delinquents"
            | "mob"
            | "couple"
            | "trio"
            | "pair"
            | "duo"
            | "chorus"
            | "unknown"
            | "mysterious"
            | "mystery"
            | "masked"
            | "hooded"
            | "figure"
            | "creature"
            | "monster"
            | "spirit"
            | "ghost"
            | "robot"
    )
}

pub fn has_translatable_kinship_or_role(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return false;
    }
    // Only include Japanese terms that contain kana or differ from Simplified Chinese.
    // Identical CJK words (e.g. 少女, 幼女, 少年, 王子, 巫女, 国王, 兵士, 市民, 青年, 老人, 父, 母, 兄, 弟, 妹)
    // are already valid Simplified Chinese and must NOT be rejected as untranslated_echo.
    const JA_TERMS: &[&str] = &[
        "お父さん",
        "お父様",
        "パパ",
        "お母さん",
        "お母様",
        "ママ",
        "おじさん",
        "おじさま",
        "おばさん",
        "おばさま",
        "お兄さん",
        "お兄ちゃん",
        "兄貴",
        "お姉さん",
        "お姉ちゃん",
        "おじいさん",
        "おじいちゃん",
        "おばあさん",
        "おばあちゃん",
        "医者",
        "看護師",
        "校長",
        "教頭",
        "先輩",
        "後輩",
        "クラスメイト",
        "同級生",
        "友達",
        "社長",
        "店長",
        "店員",
        "執事",
        "メイド",
        "女中",
        "王様",
        "騎士",
        "衛兵",
        "門番",
        "村人",
        "町人",
        "住民",
        "子供",
        "謎の声",
        "誰か",
        "みんな",
        "全員",
        "ナレーター",
        "語り手",
        "システム",
    ];
    const JA_EXACT_ONLY_TERMS: &[&str] = &["姉", "姫"];
    if JA_EXACT_ONLY_TERMS.contains(&t)
        || JA_TERMS.iter().any(|term| t == *term || t.ends_with(term))
    {
        return true;
    }

    let t_lower = t.to_lowercase();
    const RU_TERMS: &[&str] = &[
        "папа",
        "папочка",
        "отец",
        "мама",
        "мамочка",
        "мать",
        "дядя",
        "тётя",
        "тетя",
        "брат",
        "сестра",
        "дедушка",
        "бабушка",
        "доктор",
        "врач",
        "учитель",
        "страж",
        "охранник",
        "незнакомец",
        "голос",
        "мужчина",
        "женщина",
        "парень",
        "девушка",
        "мальчик",
        "девочка",
        "босс",
        "король",
        "королева",
        "принц",
        "принцесса",
        "рассказчик",
    ];
    if RU_TERMS.iter().any(|term| t_lower == *term || t_lower.ends_with(term)) {
        return true;
    }

    let words: Vec<&str> = t.split_whitespace().collect();
    if words.len() == 1 {
        return is_common_kinship_or_role_word(words[0]);
    }
    words.iter().enumerate().any(|(idx, w)| {
        let lw = normalize_role_token(w);
        if matches!(
            lw.as_str(),
            "king"
                | "prince"
                | "duke"
                | "baron"
                | "count"
                | "saint"
                | "bishop"
                | "chief"
                | "cook"
                | "baker"
        ) {
            idx == 0
        } else if lw == "son" {
            // Avoid matching East-Asian surname prefixes like "Son Goku" or middle/last names.
            false
        } else {
            is_common_kinship_or_role_word(w)
        }
    })
}

fn is_common_all_caps_ui_or_acronym(t: &str) -> bool {
    matches!(
        t.trim().to_ascii_uppercase().as_str(),
        "OK" | "HP"
            | "MP"
            | "SP"
            | "ATK"
            | "DEF"
            | "EXP"
            | "LV"
            | "MAX"
            | "MIN"
            | "NEW"
            | "OFF"
            | "ON"
            | "BGM"
            | "SFX"
            | "FPS"
            | "RPG"
            | "NPC"
            | "VIP"
            | "USB"
            | "PDF"
            | "URL"
            | "WWW"
            | "FAQ"
            | "CEO"
            | "FBI"
            | "CIA"
            | "START"
            | "CLOSE"
            | "PAUSE"
            | "RETRY"
            | "SCORE"
            | "LEVEL"
            | "STAGE"
            | "ITEMS"
            | "EQUIP"
            | "SKILL"
            | "MAGIC"
            | "GUARD"
            | "DEBUG"
            | "ERROR"
            | "CLICK"
            | "ENTER"
            | "SPACE"
            | "PRESS"
            | "AUDIO"
            | "VIDEO"
            | "MUSIC"
            | "SOUND"
            | "VOICE"
            | "SPEED"
            | "ABOUT"
            | "APPLY"
            | "CLEAR"
            | "RESET"
            | "SAVED"
            | "EMPTY"
            | "LOCKED"
            | "UNLOCK"
            | "LOAD"
            | "SAVE"
            | "HELP"
            | "EXIT"
            | "BACK"
            | "SKIP"
            | "AUTO"
            | "MENU"
            | "PLAY"
            | "STOP"
            | "NEXT"
            | "PREV"
            | "DONE"
            | "WAIT"
            | "INFO"
            | "NOTE"
            | "WARN"
            | "TRUE"
            | "FALSE"
            | "NULL"
            | "NONE"
            | "DEMO"
            | "BETA"
            | "ALPHA"
            | "TEST"
            | "HOME"
            | "SHOP"
            | "MAP"
            | "LOG"
            | "TIPS"
            | "HINT"
            | "GAME"
            | "OVER"
            | "TIME"
            | "DAY"
            | "NIGHT"
    )
}

fn is_single_proper_name_word(w: &str, allow_all_caps: bool) -> bool {
    let mut chars = w.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_alphabetic() || !first.is_uppercase() {
        return false;
    }
    let char_count = w.chars().count();
    if char_count < 2 {
        return false;
    }
    let is_valid_script_char = |c: char| {
        if c == '\'' || c == '-' || c == '’' {
            return true;
        }
        if !c.is_alphabetic() {
            return false;
        }
        // Restrict to Latin (including accented Latin) or Cyrillic scripts.
        let u = c as u32;
        c.is_ascii_alphabetic()
            || (0x00C0..=0x024F).contains(&u)
            || (0x0400..=0x04FF).contains(&u)
            || (0x1E00..=0x1EFF).contains(&u)
    };
    if !is_valid_script_char(first) || !chars.all(is_valid_script_char) {
        return false;
    }
    let all_upper = w.chars().filter(|c| c.is_alphabetic()).all(|c| c.is_uppercase());
    if all_upper {
        if !allow_all_caps {
            return false;
        }
        if is_common_all_caps_ui_or_acronym(w) {
            return false;
        }
        // Require >= 3 letters for ALL-CAPS words to avoid 2-letter acronyms like "UI"/"ID"/"OK".
        let alpha_count = w.chars().filter(|c| c.is_alphabetic()).count();
        if alpha_count < 3 {
            return false;
        }
        return true;
    }
    // Mixed-case or Title-case proper name: require no weird internal uppercase runs except after '-' or '\'' (e.g. McDonald / O'Brien / Jean-Luc).
    true
}

fn looks_like_single_person_name_part(s: &str, allow_short_all_caps_paired: bool) -> bool {
    let t = s.trim();
    if t.is_empty() || t.len() > 48 {
        return false;
    }
    if t.contains('.')
        || t.contains('!')
        || t.contains('?')
        || t.contains(',')
        || t.contains(':')
        || t.contains(';')
    {
        return false;
    }
    let words: Vec<&str> = t.split_whitespace().collect();
    if words.is_empty() || words.len() > 3 {
        return false;
    }
    if is_common_english_ui_word(t) || is_common_all_caps_ui_or_acronym(t) {
        return false;
    }
    if has_translatable_kinship_or_role(t) {
        return false;
    }
    if words.len() == 1 {
        let w = words[0];
        let all_upper = w.chars().filter(|c| c.is_alphabetic()).all(|c| c.is_uppercase());
        if all_upper {
            let alpha_count = w.chars().filter(|c| c.is_alphabetic()).count();
            let min_len = if allow_short_all_caps_paired { 3 } else { 4 };
            if alpha_count < min_len {
                return false;
            }
        }
        return is_single_proper_name_word(w, true);
    }
    // 2-3 word name: allow hyphenated/apostrophe/accented Latin or Cyrillic, and ALL-CAPS full names.
    let all_caps_name = words
        .iter()
        .all(|w| w.chars().filter(|c| c.is_alphabetic()).all(|c| c.is_uppercase()));
    if all_caps_name {
        let total_alpha: usize = words
            .iter()
            .flat_map(|w| w.chars())
            .filter(|c| c.is_alphabetic())
            .count();
        if total_alpha < 5 {
            return false;
        }
    }
    words.iter().all(|w| is_single_proper_name_word(w, all_caps_name))
}

pub fn looks_like_standalone_person_name_in_context(s: &str, ctx: &str) -> bool {
    let stripped = strip_control_tokens_keep_wrapper_text_for_mode(s, true, is_renpy_context(ctx));
    let t = normalize_ws(&stripped);
    if t.is_empty() || t.len() > 64 {
        return false;
    }
    if t.contains('/') {
        let parts: Vec<&str> = t.split('/').map(str::trim).collect();
        if parts.len() >= 2 && parts.len() <= 3 && parts.iter().all(|p| !p.is_empty()) {
            return parts
                .iter()
                .all(|p| looks_like_single_person_name_part(p, true));
        }
        return false;
    }
    looks_like_single_person_name_part(&t, false)
}

pub fn looks_like_standalone_person_name(s: &str) -> bool {
    looks_like_standalone_person_name_in_context(s, "")
}

pub fn is_ambiguous_common_english_name_word(word: &str) -> bool {
    matches!(
        normalize_role_token(word).as_str(),
        "grace"
            | "rich"
            | "may"
            | "rose"
            | "jade"
            | "lily"
            | "dean"
            | "cook"
            | "baker"
            | "guy"
            | "king"
            | "queen"
            | "prince"
            | "princess"
            | "duke"
            | "mark"
            | "bill"
            | "will"
            | "hope"
            | "faith"
            | "joy"
            | "april"
            | "june"
            | "july"
            | "march"
            | "august"
            | "summer"
            | "winter"
            | "autumn"
            | "spring"
            | "dawn"
            | "sky"
            | "star"
            | "angel"
            | "ruby"
            | "amber"
            | "pearl"
            | "ash"
            | "hunter"
            | "mason"
            | "taylor"
            | "parker"
            | "walker"
            | "clark"
            | "young"
            | "white"
            | "black"
            | "brown"
            | "green"
            | "gray"
            | "grey"
            | "prep"
            | "hero"
            | "eve"
            | "grant"
            | "chase"
            | "miles"
            | "clay"
            | "page"
            | "west"
            | "north"
            | "south"
            | "east"
            | "cross"
            | "long"
            | "short"
            | "little"
            | "wood"
            | "woods"
            | "hall"
            | "stone"
            | "hill"
            | "lane"
            | "bell"
            | "art"
            | "pat"
            | "ray"
            | "sue"
            | "bob"
            | "don"
            | "kit"
            | "cat"
            | "bear"
            | "wolf"
            | "fox"
            | "sun"
            | "moon"
            | "snow"
            | "rain"
            | "river"
            | "sage"
            | "honey"
            | "candy"
            | "cherry"
            | "sunny"
            | "misty"
            | "storm"
            | "melody"
            | "harmony"
            | "destiny"
            | "chance"
            | "noble"
            | "royal"
            | "earl"
            | "major"
            | "judge"
            | "butler"
            | "porter"
    )
}

pub fn resolve_effective_source_lang(
    declared_source_lang: &str,
    items: &[BatchTranslateItem],
) -> String {
    let decl = declared_source_lang.trim();
    let any_kana = items.iter().any(|it| contains_kana(&it.original));
    let any_latin = items.iter().any(|it| latin_word_count(&it.original) > 0);
    let any_cyrillic = items.iter().any(|it| contains_cyrillic(&it.original));
    let any_hangul = items.iter().any(|it| contains_hangul(&it.original));

    let auto_mode = decl.is_empty()
        || decl.eq_ignore_ascii_case("auto")
        || (decl.eq_ignore_ascii_case("ja") && !any_kana && (any_latin || any_cyrillic || any_hangul));

    if !auto_mode {
        return decl.to_string();
    }

    let mut langs: Vec<&str> = Vec::new();
    if any_latin {
        langs.push("英文");
    }
    if any_cyrillic {
        langs.push("俄文");
    }
    if any_kana {
        langs.push("日文");
    }
    if any_hangul {
        langs.push("韩文");
    }
    match langs.len() {
        0 => "自动识别".to_string(),
        1 => format!("自动识别（{}）", langs[0]),
        _ => format!("自动识别（含{}等多语种）", langs.join("、")),
    }
}

fn is_foreign_proper_name_script(s: &str) -> bool {
    !contains_kana(s)
        && !contains_hangul(s)
        && !contains_cjk_hanzi(s)
        && (latin_word_count(s) > 0 || contains_cyrillic(s))
}

fn extract_latin_words(s: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    for ch in s.chars() {
        if ch.is_ascii_alphabetic() {
            cur.push(ch);
        } else {
            if cur.len() >= 2 {
                words.push(std::mem::take(&mut cur));
            } else {
                cur.clear();
            }
        }
    }
    if cur.len() >= 2 {
        words.push(cur);
    }
    words
}

fn is_common_untranslated_brand_word(word: &str) -> bool {
    matches!(
        word,
        "Windows"
            | "Steam"
            | "YouTube"
            | "Twitter"
            | "Google"
            | "Discord"
            | "Android"
            | "Linux"
            | "Switch"
            | "Excel"
            | "Chrome"
            | "Safari"
            | "Firefox"
            | "GitHub"
            | "Pixiv"
            | "Patreon"
            | "Fanbox"
            | "PlayStation"
            | "Nintendo"
            | "Facebook"
            | "Instagram"
            | "Telegram"
            | "TikTok"
            | "Unity"
            | "Unreal"
            | "Photoshop"
            | "Minecraft"
            | "Twitch"
            | "Xbox"
            | "iPhone"
            | "iPad"
            | "MacBook"
            | "OpenAI"
            | "ChatGPT"
            | "DeepSeek"
            | "JavaScript"
            | "TypeScript"
    )
}

fn is_short_all_caps_acronym(word: &str) -> bool {
    word.len() <= 4 && word.chars().all(|c| c.is_ascii_uppercase())
}

fn is_romanized_latin_name_candidate(word: &str) -> bool {
    let Some(first) = word.chars().next() else {
        return false;
    };
    first.is_ascii_uppercase()
        && word.len() >= 3
        && !is_short_all_caps_acronym(word)
        && !is_common_untranslated_brand_word(word)
}

fn check_unprompted_romanized_japanese(
    original: &str,
    translated: &str,
    term_glossary: Option<&HashMap<String, String>>,
) -> Option<&'static str> {
    let orig_clean = strip_control_tokens_keep_wrapper_text(original, true);
    let has_kana = contains_kana(&orig_clean);
    let has_hanzi = contains_cjk_hanzi(&orig_clean);
    if !has_kana && !has_hanzi {
        return None;
    }
    let trans_clean = strip_control_tokens_keep_wrapper_text(translated, true);
    let trans_words = extract_latin_words(&trans_clean);
    if trans_words.is_empty() {
        return None;
    }
    let mut allowed_latin: std::collections::HashSet<String> = extract_latin_words(&orig_clean)
        .into_iter()
        .map(|w| w.to_ascii_lowercase())
        .collect();
    if let Some(glossary) = term_glossary {
        for (k, v) in glossary {
            let kt = k.trim();
            if !kt.is_empty() && original.contains(kt) {
                for w in extract_latin_words(v) {
                    allowed_latin.insert(w.to_ascii_lowercase());
                }
            }
        }
    }
    let unexpected: Vec<String> = trans_words
        .into_iter()
        .filter(|w| {
            !allowed_latin.contains(&w.to_ascii_lowercase()) && !is_short_all_caps_acronym(w)
        })
        .collect();
    if unexpected.is_empty() {
        return None;
    }
    if !contains_cjk_hanzi(&trans_clean) && (has_kana || allowed_latin.is_empty()) {
        return Some("japanese_romanized_name");
    }
    if has_kana && unexpected.iter().any(|w| is_romanized_latin_name_candidate(w)) {
        return Some("japanese_romanized_name_mixed");
    }
    None
}

pub fn check_translation_quality_issue(
    original: &str,
    translated: &str,
    target_lang: &str,
    context: &str,
    preserve_names: bool,
) -> Option<&'static str> {
    check_translation_quality_issue_with_glossary(
        original,
        translated,
        target_lang,
        context,
        preserve_names,
        None,
    )
}

pub fn eq_ignore_case_unicode(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() {
        return a.eq_ignore_ascii_case(b);
    }
    let mut ai = a.chars().flat_map(|c| c.to_lowercase());
    let mut bi = b.chars().flat_map(|c| c.to_lowercase());
    loop {
        match (ai.next(), bi.next()) {
            (Some(ac), Some(bc)) if ac == bc => continue,
            (None, None) => return true,
            _ => return false,
        }
    }
}

fn lookup_glossary_ci<'a>(
    term_glossary: Option<&'a HashMap<String, String>>,
    key: &str,
) -> Option<(&'a str, &'a str)> {
    let glossary = term_glossary?;
    let target = key.trim();
    if target.is_empty() {
        return None;
    }
    if let Some((k, v)) = glossary.get_key_value(target) {
        return Some((k.as_str(), v.as_str()));
    }
    glossary
        .iter()
        .find(|(k, _)| eq_ignore_case_unicode(k.trim(), target))
        .map(|(k, v)| (k.as_str(), v.as_str()))
}

fn contains_term_ci_boundary(haystack: &str, needle: &str) -> bool {
    let n_trim = needle.trim();
    if n_trim.is_empty() {
        return false;
    }
    let h_chars: Vec<char> = haystack.chars().flat_map(|c| c.to_lowercase()).collect();
    let n_chars: Vec<char> = n_trim.chars().flat_map(|c| c.to_lowercase()).collect();
    if n_chars.is_empty() || n_chars.len() > h_chars.len() {
        return false;
    }
    // Check Unicode word boundary on non-CJK alphabetic/numeric edges.
    // Note: in Rust, CJK Hanzi/Kana return `is_alphanumeric() == true`, so CJK neighbors
    // MUST be treated as valid word boundaries around Latin/Cyrillic names (e.g. "遇到了Camila。").
    let need_left_b = n_chars
        .first()
        .is_some_and(|c| c.is_alphanumeric() && !is_cjk_like(*c));
    let need_right_b = n_chars
        .last()
        .is_some_and(|c| c.is_alphanumeric() && !is_cjk_like(*c));
    h_chars.windows(n_chars.len()).enumerate().any(|(idx, win)| {
        if win != n_chars.as_slice() {
            return false;
        }
        let left_ok = !need_left_b
            || idx == 0
            || !h_chars[idx - 1].is_alphanumeric()
            || is_cjk_like(h_chars[idx - 1]);
        let end = idx + n_chars.len();
        let right_ok = !need_right_b
            || end == h_chars.len()
            || !h_chars[end].is_alphanumeric()
            || is_cjk_like(h_chars[end]);
        left_ok && right_ok
    })
}

fn is_cjk_like(c: char) -> bool {
    matches!(
        c as u32,
        0x3040..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF
    )
}

pub fn extract_title_name_tail(name: &str) -> Option<String> {
    let words: Vec<&str> = name.split_whitespace().collect();
    if words.len() < 2 {
        return None;
    }
    if !is_common_kinship_or_role_word(words[0]) {
        return None;
    }
    let mut start = 1usize;
    while start < words.len() && is_common_kinship_or_role_word(words[start]) {
        start += 1;
    }
    if start >= words.len() {
        return None;
    }
    let tail = &words[start..];
    if tail.len() > 3 {
        return None;
    }
    if tail
        .iter()
        .all(|w| is_single_proper_name_word(w, true) && !is_common_english_ui_word(w))
    {
        Some(tail.join(" "))
    } else {
        None
    }
}

pub fn check_preserved_name_violation(
    original: &str,
    translated: &str,
    target_lang: &str,
    context: &str,
    preserve_names: bool,
    roster: &[String],
    term_glossary: Option<&HashMap<String, String>>,
) -> Vec<String> {
    let mut violated = Vec::new();
    if !preserve_names || roster.is_empty() {
        return violated;
    }
    if !target_lang.trim().to_ascii_lowercase().starts_with("zh") {
        return violated;
    }
    let is_renpy = is_renpy_context(context);
    let orig_body = normalize_ws(&strip_control_tokens_keep_wrapper_text_for_mode(
        original, true, is_renpy,
    ));
    let trans_body = normalize_ws(&strip_control_tokens_keep_wrapper_text_for_mode(
        translated, true, is_renpy,
    ));
    if orig_body.is_empty() {
        return violated;
    }
    let mut seen_lower = std::collections::HashSet::new();
    for raw_name in roster {
        let name = raw_name.trim();
        if name.is_empty() || !is_foreign_proper_name_script(name) {
            continue;
        }
        let name_lower = name.to_lowercase();
        if !seen_lower.insert(name_lower.clone()) {
            continue;
        }
        // Check explicit term_glossary override for this name (case-insensitive)
        let glossary_entry = lookup_glossary_ci(term_glossary, name);
        let is_identity_locked = match glossary_entry {
            Some((_, tv)) => {
                let tvt = tv.trim();
                if tvt.is_empty() {
                    false
                } else if eq_ignore_case_unicode(tvt, name) {
                    true
                } else {
                    // Explicit translation override in term_glossary takes precedence
                    continue;
                }
            }
            None => false,
        };
        let words: Vec<&str> = name.split_whitespace().collect();
        // Standalone / wrapped exact match check (even if ambiguous word, when it's literally alone)
        let is_standalone_match = eq_ignore_case_unicode(&orig_body, name)
            || (orig_body.contains('/')
                && orig_body
                    .split('/')
                    .map(str::trim)
                    .any(|p| eq_ignore_case_unicode(p, name)));
        if is_standalone_match {
            if !has_translatable_kinship_or_role(name)
                && !contains_term_ci_boundary(&trans_body, name)
            {
                violated.push(name.to_string());
            }
            continue;
        }
        // Multi-word "Title + ProperName" (e.g. "Professor Burke" -> require "Burke")
        if let Some(tail) = extract_title_name_tail(name) {
            if !contains_term_ci_boundary(&orig_body, name) {
                continue;
            }
            if let Some((_, tv)) = lookup_glossary_ci(term_glossary, &tail) {
                if !eq_ignore_case_unicode(tv.trim(), &tail) {
                    continue;
                }
            }
            let tail_words: Vec<&str> = tail.split_whitespace().collect();
            let tail_identity_locked = lookup_glossary_ci(term_glossary, &tail)
                .is_some_and(|(_, tv)| eq_ignore_case_unicode(tv.trim(), &tail));
            if tail_words.len() == 1
                && is_ambiguous_common_english_name_word(tail_words[0])
                && !tail_identity_locked
                && !is_identity_locked
            {
                continue;
            }
            if !contains_term_ci_boundary(&trans_body, &tail)
                && !violated.iter().any(|v| eq_ignore_case_unicode(v, &tail))
            {
                violated.push(tail);
            }
            continue;
        }
        // Skip kinship/role/descriptive multi-word entries without a valid proper-name tail
        if has_translatable_kinship_or_role(name) {
            continue;
        }
        // Skip single ambiguous common English words in-sentence unless identity-locked in glossary
        if words.len() == 1
            && is_ambiguous_common_english_name_word(words[0])
            && !is_identity_locked
        {
            continue;
        }
        if contains_term_ci_boundary(&orig_body, name)
            && !contains_term_ci_boundary(&trans_body, name)
        {
            violated.push(name.to_string());
        }
    }
    violated
}

pub fn is_standalone_roster_match(
    original: &str,
    context: &str,
    roster: &[String],
) -> bool {
    is_standalone_roster_match_for_context(original, context, roster, None)
}

pub fn is_standalone_roster_match_for_context(
    original: &str,
    context: &str,
    roster: &[String],
    term_glossary: Option<&HashMap<String, String>>,
) -> bool {
    let is_renpy = is_renpy_context(context);
    let orig_body = normalize_ws(&strip_control_tokens_keep_wrapper_text_for_mode(
        original, true, is_renpy,
    ));
    if orig_body.is_empty() {
        return false;
    }
    let parts: Vec<&str> = if orig_body.contains('/') {
        orig_body.split('/').map(str::trim).collect()
    } else {
        vec![orig_body.as_str()]
    };
    if parts.is_empty()
        || !parts.iter().all(|part| {
            !part.is_empty() && roster.iter().any(|r| eq_ignore_case_unicode(r.trim(), part))
        })
    {
        return false;
    }
    if !is_standalone_speaker_context(context) {
        let all_ambiguous_unlocked = parts.iter().all(|part| {
            let pw: Vec<&str> = part.split_whitespace().collect();
            let is_identity_locked = lookup_glossary_ci(term_glossary, part)
                .is_some_and(|(_, tv)| eq_ignore_case_unicode(tv.trim(), part));
            pw.len() == 1 && is_ambiguous_common_english_name_word(pw[0]) && !is_identity_locked
        });
        if all_ambiguous_unlocked {
            return false;
        }
    }
    true
}

pub fn check_translation_quality_issue_with_glossary(
    original: &str,
    translated: &str,
    target_lang: &str,
    context: &str,
    preserve_names: bool,
    term_glossary: Option<&HashMap<String, String>>,
) -> Option<&'static str> {
    if translated.trim().is_empty() && !original.trim().is_empty() {
        return Some("empty_translated_body");
    }
    let is_renpy = is_renpy_context(context);
    if check_renpy_markup_safety(original, translated, is_renpy).is_some() {
        return Some("markup_corruption");
    }
    if check_critical_control_code_corruption(original, translated).is_some() {
        return Some("critical_control_code_corruption");
    }
    let orig_body_raw = strip_control_tokens_keep_wrapper_text_for_mode(original, true, is_renpy);
    let trans_body_raw = strip_control_tokens_keep_wrapper_text_for_mode(translated, true, is_renpy);
    if has_translatable_letters_or_cjk(&orig_body_raw)
        && !has_translatable_letters_or_cjk(&trans_body_raw)
    {
        return Some("empty_translated_body");
    }
    let o = original.trim();
    let t = translated.trim();
    let orig_body = normalize_ws(&orig_body_raw);
    let trans_body = normalize_ws(&trans_body_raw);

    // Glossary identity bypass FIRST (case-insensitive o & t match)
    if let Some((_, tv)) = lookup_glossary_ci(term_glossary, o) {
        if eq_ignore_case_unicode(tv.trim(), o) && eq_ignore_case_unicode(t, o) {
            return None;
        }
    }
    if !orig_body.is_empty() && orig_body != o {
        if let Some((_, tv)) = lookup_glossary_ci(term_glossary, &orig_body) {
            if eq_ignore_case_unicode(tv.trim(), &orig_body)
                && eq_ignore_case_unicode(&trans_body, &orig_body)
            {
                return None;
            }
        }
    }

    if !target_lang.trim().to_ascii_lowercase().starts_with("zh") {
        return None;
    }
    if !contains_kana(original) && contains_kana(translated) {
        return Some("japanese_kana_leak");
    }
    if let Some(rom_issue) = check_unprompted_romanized_japanese(original, translated, term_glossary)
    {
        return Some(rom_issue);
    }
    if !orig_body.is_empty() && eq_ignore_case_unicode(&trans_body, &orig_body) {
        if has_translatable_kinship_or_role(&orig_body) {
            return Some("untranslated_echo");
        }
        let foreign_name_script = is_foreign_proper_name_script(&orig_body);
        if preserve_names
            && foreign_name_script
            && is_standalone_speaker_context(context)
            && !is_common_english_ui_word(&orig_body)
        {
            return None;
        }
        let short_upper_token = orig_body.len() <= 8
            && orig_body.chars().all(|c| {
                c.is_ascii_uppercase()
                    || c.is_ascii_digit()
                    || matches!(c, '.' | '_' | '-' | '/' | '+')
            })
            && !looks_like_standalone_person_name_in_context(original, context);
        if short_upper_token {
            return None;
        }
        if preserve_names
            && foreign_name_script
            && looks_like_standalone_person_name_in_context(original, context)
        {
            return None;
        }
        if contains_kana(&orig_body)
            || contains_cyrillic(&orig_body)
            || contains_hangul(&orig_body)
            || latin_word_count(&orig_body) >= 2
            || is_common_english_ui_word(&orig_body)
        {
            return Some("untranslated_echo");
        }
    }
    None
}

fn describe_quality_retry_issue(
    original: &str,
    translated: &str,
    target_lang: &str,
    context: &str,
    preserve_names: bool,
    character_roster: &[String],
    term_glossary: Option<&HashMap<String, String>>,
) -> Option<String> {
    let mut parts = Vec::new();
    let is_renpy = is_renpy_context(context);
    if let Some(q_issue) = check_translation_quality_issue_with_glossary(
        original,
        translated,
        target_lang,
        context,
        preserve_names,
        term_glossary,
    ) {
        let detail = match q_issue {
            "markup_corruption" => describe_renpy_markup_mismatch(original, translated, is_renpy)
                .or_else(|| check_renpy_markup_safety(original, translated, is_renpy))
                .unwrap_or_else(|| "变量占位符或文本标签损坏".to_string()),
            "critical_control_code_corruption" => {
                check_critical_control_code_corruption(original, translated)
                    .unwrap_or_else(|| "关键控制符损坏".to_string())
            }
            "empty_translated_body" => "译文正文为空（仅剩标签或空白）".to_string(),
            "japanese_kana_leak" => "包含原文没有的日文假名".to_string(),
            "japanese_romanized_name" | "japanese_romanized_name_mixed" => {
                "将日文角色名改写为罗马音/英文".to_string()
            }
            "untranslated_echo" => "原文未翻译（原样照抄）".to_string(),
            other => other.to_string(),
        };
        parts.push(detail);
    }
    let name_viol = check_preserved_name_violation(
        original,
        translated,
        target_lang,
        context,
        preserve_names,
        character_roster,
        term_glossary,
    );
    if !name_viol.is_empty() {
        parts.push(format!("误译或遗漏应原样保留的角色专名: {}", name_viol.join("、")));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("；"))
    }
}

pub fn build_quality_retry_instruction(target_lang: &str) -> String {
    build_quality_retry_instruction_for_batch(target_lang, true, true, true, true, &[])
}

pub fn build_quality_retry_instruction_for_batch(
    target_lang: &str,
    preserve_names: bool,
    any_kana: bool,
    any_backslash: bool,
    any_name_tag_backslash: bool,
    violated_names: &[String],
) -> String {
    build_quality_retry_instruction_for_batch_with_diagnostics(
        target_lang,
        preserve_names,
        any_kana,
        any_backslash,
        any_name_tag_backslash,
        violated_names,
        &[],
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_quality_retry_instruction_for_batch_with_diagnostics(
    target_lang: &str,
    preserve_names: bool,
    any_kana: bool,
    any_backslash: bool,
    any_name_tag_backslash: bool,
    violated_names: &[String],
    item_diagnostics: &[(usize, String)],
) -> String {
    let base = if !any_backslash {
        "【质量纠错重试】上一轮输出存在变量占位符、文本标签或换行损坏（如丢失或破坏 %1/%s/[var]/{i}...{/i}、把 [mom] 译成 [妈]、擅自新增 []/{} 或反斜杠转义符、或把真实换行双转义为反斜杠加字母）或质量异常。请严格保留原文全部变量占位符、文本标签与原有换行位置一字不改，严禁翻译方括号/花括号内的变量名或标签名。"
    } else if any_name_tag_backslash {
        "【质量纠错重试】上一轮输出存在控制符/变量插值损坏（如把 \\n[1] 拆成 \\n 与 [1]、丢失 \\N[1]/\\P[1]/\\V[1]/\\n<...>/\\name[...]/\\FF[...]/%1/%s、把 [mom] 译成 [妈]、丢失或破坏 {i}...{/i}、或擅自新增 []/{}）或质量异常。请严格保留原文全部控制符、参数占位符与标签一字不改；特别注意 \\n[1] 是角色名占位符、\\n<...> 是人名框标签，绝不是换行符，严禁拆开或丢弃，严禁翻译方括号/花括号内的变量名或标签名。"
    } else {
        "【质量纠错重试】上一轮输出存在控制符/变量插值损坏（如丢失 \\V[1]/\\C[2]/\\FF[...]/%1/%s、把 [mom] 译成 [妈]、丢失或破坏 {i}...{/i}、或擅自新增 []/{} 或多余反斜杠转义符）或质量异常。请严格保留原文全部控制符、参数占位符、标签与原有换行位置一字不改，严禁翻译方括号/花括号内的变量名或标签名。"
    };
    let mut msg = if target_lang.trim().to_ascii_lowercase().starts_with("zh") {
        let mut s = String::from(base);
        if any_kana {
            s.push_str("同时请将全部条目完整翻译为自然流畅的简体中文：日文假名/汉字角色名（如 プラネッタ、サテラ 等）必须自然音译或意译为中文，严禁改写为英文/罗马音名字（如 Planetta、Satella），严禁输出任何日文假名（ぁ-ん、ァ-ヶ），严禁直接照抄英文或俄文句子、界面词或亲属/职业/身份称谓词（如 Daddy、Father、Uncle、Mom、Doctor、Guard 等必须翻译为中文）。");
        } else {
            s.push_str("同时请将全部条目完整翻译为自然流畅的简体中文，严禁输出任何日文假名（ぁ-ん、ァ-ヶ），严禁直接照抄英文或俄文句子、界面词或亲属/职业/身份称谓词（如 Daddy、Father、Uncle、Mom、Doctor、Guard 等必须翻译为中文）。");
            if preserve_names {
                s.push_str("对于外文（拉丁/西里尔字母）人物专有姓名（包括源自东亚/日文的罗马音人名，如 Mimikami、Yui、Aya、Camila 等），必须原样保留原文，严禁音译或意译为中文。");
            }
        }
        if !violated_names.is_empty() {
            let mut uniq: Vec<String> = Vec::new();
            for n in violated_names {
                let nt = n.trim();
                if !nt.is_empty() && !uniq.iter().any(|u| eq_ignore_case_unicode(u, nt)) {
                    uniq.push(nt.to_string());
                }
            }
            if !uniq.is_empty() {
                s.push_str(&format!(
                    "特别注意：上一轮误译或遗漏了以下必须原样保留的角色专名，本次必须逐字原样保留：{}。",
                    uniq.join("、")
                ));
            }
        }
        s
    } else {
        format!("{base}请将全部条目完整且忠实地翻译为目标语言（{target_lang}），严禁原样照抄未翻译语句。")
    };
    if !item_diagnostics.is_empty() {
        msg.push_str("\n上一轮逐条失败原因（请逐条修正，严格按原文精确数量保留每个标签与变量）：");
        for (idx, reason) in item_diagnostics.iter().take(20) {
            msg.push_str(&format!("\n- 键 {idx}：{reason}"));
        }
    }
    msg
}

pub fn build_batch_prompts(
    system_template: &str,
    source_lang: &str,
    target_lang: &str,
    items: &[BatchTranslateItem],
    term_glossary: &HashMap<String, String>,
) -> (String, String) {
    build_batch_prompts_with_context(
        system_template,
        source_lang,
        target_lang,
        items,
        term_glossary,
        &[],
    )
}

pub fn build_batch_prompts_with_context(
    system_template: &str,
    source_lang: &str,
    target_lang: &str,
    items: &[BatchTranslateItem],
    term_glossary: &HashMap<String, String>,
    previous_context: &[PreviousContextLine],
) -> (String, String) {
    build_batch_prompts_with_context_and_roster(
        system_template,
        source_lang,
        target_lang,
        items,
        term_glossary,
        previous_context,
        &[],
        true,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_batch_prompts_with_context_and_roster(
    system_template: &str,
    source_lang: &str,
    target_lang: &str,
    items: &[BatchTranslateItem],
    term_glossary: &HashMap<String, String>,
    previous_context: &[PreviousContextLine],
    character_roster: &[String],
    preserve_names: bool,
) -> (String, String) {
    let effective_src = resolve_effective_source_lang(source_lang, items);
    let any_kana = items.iter().any(|it| contains_kana(&it.original));
    let any_foreign = items.iter().any(|it| {
        latin_word_count(&it.original) > 0
            || contains_cyrillic(&it.original)
            || contains_hangul(&it.original)
    });
    let decl_ja = source_lang.trim().to_ascii_lowercase().starts_with("ja");
    let is_ja_source = any_kana || (decl_ja && !any_foreign);
    let is_zh_target = target_lang.trim().to_ascii_lowercase().starts_with("zh");

    // Sort keys deterministically before matching and capping at 50 terms (case-insensitive match).
    let mut sorted_glossary: Vec<(&str, &str)> = term_glossary
        .iter()
        .filter_map(|(k, v)| {
            let tk = k.trim();
            let tv = v.trim();
            if tk.is_empty() || tv.is_empty() {
                None
            } else {
                Some((tk, tv))
            }
        })
        .collect();
    sorted_glossary.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()).then_with(|| a.0.cmp(b.0)));

    let mut matched_terms: BTreeMap<&str, &str> = BTreeMap::new();
    for (tk, tv) in sorted_glossary {
        if items
            .iter()
            .any(|it| contains_term_ci_boundary(&it.original, tk))
        {
            matched_terms.insert(tk, tv);
            if matched_terms.len() >= 50 {
                break;
            }
        }
    }

    let mut sys = String::new();
    let mut base_prompt = system_template.trim().to_string();
    if !is_ja_source && base_prompt.contains(PRESERVE_NAMES_PROMPT_RULE) {
        base_prompt = base_prompt.replace(PRESERVE_NAMES_PROMPT_RULE, PRESERVE_NAMES_FOREIGN_ONLY_RULE);
    }
    if !base_prompt.is_empty() {
        sys.push_str(&base_prompt);
        sys.push_str("\n\n");
    }
    let zh_rule = if is_zh_target {
        if is_ja_source {
            "\n         4. 目标语言为中文：无论原文是英文、俄文、日文还是混合多语种，均须完整翻译为自然流畅的中文；日文假名/汉字角色名与专有名词必须自然音译或意译为中文，严禁改写为英文/罗马音名字（除非术语表明确指定）；严禁输出日文假名，严禁对普通句子或界面词原样照抄外文。"
        } else {
            "\n         4. 目标语言为中文：无论原文是英文、俄文还是其他外文，均须完整翻译为自然流畅的中文；严禁输出日文假名，严禁对普通句子或界面词原样照抄外文。"
        }
    } else {
        ""
    };
    let any_backslash = items.iter().any(|it| it.original.contains('\\'));
    let any_name_tag_backslash = items
        .iter()
        .any(|it| has_name_tag_backslash(&it.original));
    let any_real_newline = items.iter().any(|it| it.original.contains('\n'));
    let any_literal_escaped_nl = items
        .iter()
        .any(|it| count_standalone_literal_escapes(&it.original) != (0, 0, 0));
    let newline_note = if any_real_newline && !any_literal_escaped_nl {
        "；原文中的换行是 JSON 真实换行符，请保持为真实换行，切勿双转义为反斜杠加字母的字面序列"
    } else {
        ""
    };
    let rule3 = if !any_backslash {
        format!(
            "3. 严格保留全部变量占位符、文本标签与原有换行位置（如 [var]、[mom]、[r]、{{i}}...{{/i}}、{{var}}、%1、%s 等）；严禁翻译方括号 [] 或花括号 {{}} 内的变量名/标签名，也严禁自行添加原文没有的 []、{{}} 或反斜杠控制符{newline_note}。"
        )
    } else {
        let name_examples = if any_name_tag_backslash {
            "\\n[1]、\\n<角色名>、\\n<\\n[1]>、\\name[...]、"
        } else {
            ""
        };
        let nl_example = if any_literal_escaped_nl {
            "\\n、"
        } else {
            ""
        };
        let name_tag_clause = if any_name_tag_backslash {
            let name_tag_rule = if preserve_names && !is_ja_source {
                "对于 \\n<角色名>/\\name[角色名] 保留外层标签，标签内若为外文人物专名则原样保留，若为亲属称谓/头衔/职业则翻译"
            } else {
                "对于 \\n<角色名>/\\name[角色名] 仅翻译标签内需要翻译的文本并保留外层标签（外文专名按人名规则保留）"
            };
            format!(
                "；注意 \\n[数字] 是角色名占位符、\\n<...> 是人名框标签，均不是换行符，严禁将 \\n 与 [数字] 或 <...> 拆开；{name_tag_rule}"
            )
        } else {
            String::new()
        };
        format!(
            "3. 严格保留全部控制符、变量插值、插件指令与文本标签（如 \\N[1]、\\P[1]、\\V[1]、\\C[2]、\\I[1]、{name_examples}\\ruby[...]、\\r[汉字,注音]、\\<、\\>、\\g、\\G、\\FF[...]、\\FFF[...]、\\FH[...]、\\AA[...]、\\cself[0]、\\s[1]、\\v[2]、\\cdb[0:0:0]、\\f[1]、\\@、{nl_example}[mom]、[r]、%1、%s、{{var}}、{{i}}...{{/i}} 等）及原有换行位置{name_tag_clause}；严禁翻译方括号 [] 或花括号 {{}} 内的变量名/插件参数/标签名，也严禁自行添加原文没有的 [] 或 {{}}{newline_note}。"
        )
    };
    sys.push_str(&format!(
        "源语言: {effective_src}，目标语言: {target_lang}。\n\
         输出要求：\n\
         1. 仅返回合法的 JSON 对象，键名必须与输入 JSON 的数字字符串键名完全一致（例如 \"0\", \"1\"），值为对应译文字符串。\n\
         2. 不要输出 Markdown 代码块标记或任何解释。\n\
         {rule3}{zh_rule}"
    ));

    let speaker_indices: Vec<String> = items
        .iter()
        .filter(|it| is_standalone_speaker_context(&it.context))
        .map(|it| it.index.to_string())
        .collect();
    if !speaker_indices.is_empty() {
        sys.push_str(&format!(
            "\n\n说话人/角色名条目提示：键 {} 为独立说话人或角色名字段；若为外文人物专名请原样保留，若为亲属称谓、头衔、职业或描述性身份（如 Daddy、Uncle、Cafeteria worker、Random Thot、Professor Burke）请翻译称谓并保留其中的外文专名。",
            speaker_indices.join(", ")
        ));
    }

    if items
        .iter()
        .any(|it| it.original.contains("[[") || it.original.contains("{{"))
    {
        sys.push_str(
            "\n\n转义方括号/花括号提示：本批原文中的 `[[` 或 `{{` 是 Ren'Py 的字面量转义括号（游戏中显示为单个 `[` 或 `{`），不是变量或标签。请务必翻译其中的普通文本，同时保持开头为双写的 `[[` 或 `{{`（切勿折叠成单个 `[` 或 `{`），其中的 `{b}`/`{/b}` 等内嵌标签按原样保留。",
        );
    }

    if let Some(tag_hint) = collect_repeated_paired_tag_hint(items) {
        sys.push_str(&tag_hint);
    }

    if preserve_names && is_zh_target && !character_roster.is_empty() {
        let mut matched_roster: Vec<String> = Vec::new();
        let mut seen_r = std::collections::HashSet::new();
        let mut sorted_roster: Vec<&str> = character_roster
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty() && is_foreign_proper_name_script(s))
            .collect();
        sorted_roster.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
        for rname in sorted_roster {
            if !seen_r.insert(rname.to_lowercase()) {
                continue;
            }
            if let Some((_, tv)) = lookup_glossary_ci(Some(term_glossary), rname) {
                if !eq_ignore_case_unicode(tv.trim(), rname) {
                    continue;
                }
            }
            let r_words: Vec<&str> = rname.split_whitespace().collect();
            let hit_standalone = items.iter().any(|it| {
                let body = normalize_ws(&strip_control_tokens_keep_wrapper_text_for_mode(
                    &it.original,
                    true,
                    is_renpy_context(&it.context),
                ));
                eq_ignore_case_unicode(&body, rname)
            });
            let is_identity_locked = lookup_glossary_ci(Some(term_glossary), rname)
                .is_some_and(|(_, tv)| eq_ignore_case_unicode(tv.trim(), rname));
            if r_words.len() == 1
                && is_ambiguous_common_english_name_word(r_words[0])
                && !hit_standalone
                && !is_identity_locked
            {
                continue;
            }
            if items
                .iter()
                .any(|it| contains_term_ci_boundary(&it.original, rname))
            {
                matched_roster.push(rname.to_string());
                if matched_roster.len() >= 40 {
                    break;
                }
            }
        }
        if !matched_roster.is_empty() {
            sys.push_str(&format!(
                "\n\n本批命中的已知外文角色专名（请原样保留，勿音译或意译；若含称谓/头衔仅翻译称谓部分）：{}\n",
                matched_roster.join("、")
            ));
        }
    }

    if !matched_terms.is_empty() {
        sys.push_str("\n\n术语对照表（命中以下专有名词时必须严格采用指定译名）：\n");
        for (k, v) in matched_terms {
            sys.push_str(&format!("- {k} => {v}\n"));
        }
    }

    let valid_ctx: Vec<&PreviousContextLine> = previous_context
        .iter()
        .filter(|c| !c.original.trim().is_empty() && !c.translated.trim().is_empty())
        .rev()
        .take(3)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    if !valid_ctx.is_empty() {
        sys.push_str("\n\n前文参考（只读上下文，仅用于保持人称代词、称呼与语气连贯，切勿输出或重新翻译以下参考句）：\n");
        for line in valid_ctx {
            let orig_s = truncate_context_snippet(&line.original, 140);
            let tr_s = truncate_context_snippet(&line.translated, 140);
            sys.push_str(&format!("- {orig_s} => {tr_s}\n"));
        }
    }

    if !is_ja_source && preserve_names && is_zh_target {
        sys.push_str("\n\n重要提醒：本批为非日文文本，请务必原样保留所有拉丁/西里尔字母人物专有姓名（包括源自东亚/日文的罗马音人名，如 Mimikami、Yui、Aya 等），严禁将其音译或意译为中文汉字（除非上方术语表明确指定了译名）。");
    }

    let mut payload = Map::new();
    for item in items {
        payload.insert(item.index.to_string(), Value::String(item.original.clone()));
    }
    let user_msg = serde_json::to_string_pretty(&Value::Object(payload)).unwrap_or_else(|_| "{}".into());
    (sys, user_msg)
}

pub fn parse_batch_json_response(
    raw: &str,
    expected_indices: &[usize],
) -> Result<HashMap<usize, String>, CoreError> {
    let mut s = raw.trim();
    if let Some(after_fence) = s.strip_prefix("```json") {
        s = after_fence.trim();
    } else if let Some(after_fence) = s.strip_prefix("```") {
        s = after_fence.trim();
    }
    if let Some(before_end) = s.strip_suffix("```") {
        s = before_end.trim();
    }

    let json_slice = if let (Some(start), Some(end)) = (s.find('{'), s.rfind('}')) {
        if end >= start {
            &s[start..=end]
        } else {
            s
        }
    } else {
        s
    };

    let val: Value = serde_json::from_str(json_slice).map_err(|e| {
        CoreError::InvalidConfig(format!("AI 返回非合法 JSON: {e}"))
    })?;
    let Some(obj) = val.as_object() else {
        return Err(CoreError::InvalidConfig(
            "AI 返回 JSON 根节点不是对象".into(),
        ));
    };

    let mut out = HashMap::new();
    for &idx in expected_indices {
        let key = idx.to_string();
        if let Some(v) = obj.get(&key) {
            if let Some(text) = v.as_str() {
                out.insert(idx, text.to_string());
            } else if !v.is_null() {
                out.insert(idx, v.to_string());
            }
        }
    }

    if out.is_empty() && !expected_indices.is_empty() {
        return Err(CoreError::InvalidConfig(
            "AI 返回的 JSON 中未包含任何匹配的条目键".into(),
        ));
    }

    Ok(out)
}

/// Salvages complete `"<digits>": "<string>"` pairs from a truncated JSON response.
pub fn parse_partial_json_strings(
    raw: &str,
    expected_indices: &[usize],
) -> HashMap<usize, String> {
    let mut out = HashMap::new();
    let expected: std::collections::HashSet<usize> = expected_indices.iter().copied().collect();
    let bytes = raw.as_bytes();
    let mut i = 0usize;

    fn read_json_string(src: &str, start_quote: usize) -> Option<(String, usize)> {
        let b = src.as_bytes();
        if start_quote >= b.len() || b[start_quote] != b'"' {
            return None;
        }
        let mut j = start_quote + 1;
        let mut esc = false;
        while j < b.len() {
            let ch = b[j];
            if esc {
                esc = false;
                j += 1;
                continue;
            }
            if ch == b'\\' {
                esc = true;
                j += 1;
                continue;
            }
            if ch == b'"' {
                let slice = &src[start_quote..=j];
                if let Ok(parsed) = serde_json::from_str::<String>(slice) {
                    return Some((parsed, j + 1));
                }
                return None;
            }
            j += 1;
        }
        None
    }

    while i < bytes.len() {
        if bytes[i] == b'"' {
            if let Some((key_str, after_key)) = read_json_string(raw, i) {
                let mut k = after_key;
                while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                    k += 1;
                }
                if k < bytes.len() && bytes[k] == b':' {
                    k += 1;
                    while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                        k += 1;
                    }
                    if let Ok(idx) = key_str.parse::<usize>() {
                        if expected.contains(&idx) && k < bytes.len() && bytes[k] == b'"' {
                            if let Some((val_str, after_val)) = read_json_string(raw, k) {
                                out.insert(idx, val_str);
                                i = after_val;
                                continue;
                            }
                        }
                    }
                }
                i = after_key;
                continue;
            }
        }
        i += 1;
    }

    out
}

fn is_response_truncated(protocol: AiProtocol, response_body: &str) -> bool {
    let Ok(val) = serde_json::from_str::<Value>(response_body) else {
        return false;
    };
    match protocol {
        AiProtocol::OpenAiCompatible => val["choices"][0]["finish_reason"]
            .as_str()
            .is_some_and(|r| r.eq_ignore_ascii_case("length")),
        AiProtocol::GeminiNative => val["candidates"][0]["finishReason"]
            .as_str()
            .is_some_and(|r| r.eq_ignore_ascii_case("MAX_TOKENS")),
        AiProtocol::AnthropicNative => val["stop_reason"]
            .as_str()
            .is_some_and(|r| r.eq_ignore_ascii_case("max_tokens")),
    }
}

fn strip_err_prefix(err: &CoreError) -> String {
    let mut msg = err.to_string();
    while let Some(rest) = msg.strip_prefix("invalid config: ") {
        msg = rest.to_string();
    }
    msg
}

fn trim_base(url: &str) -> &str {
    url.trim().trim_end_matches('/')
}

pub fn build_chat_request(
    provider: &AiProviderConfig,
    api_key: &str,
    system_prompt: &str,
    user_prompt: &str,
    force_json_mode: bool,
) -> Result<HttpRequest, CoreError> {
    let base = trim_base(&provider.base_url);
    let mut headers: Vec<(String, String)> = provider
        .custom_headers
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();

    let (url, body_val) = match provider.protocol {
        AiProtocol::OpenAiCompatible => {
            if !api_key.trim().is_empty() {
                headers.push(("Authorization".into(), format!("Bearer {}", api_key.trim())));
            }
            let endpoint = if base.ends_with("/chat/completions") {
                base.to_string()
            } else {
                format!("{base}/chat/completions")
            };
            let mut body = json!({
                "model": provider.model,
                "temperature": provider.temperature,
                "messages": [
                    { "role": "system", "content": system_prompt },
                    { "role": "user", "content": user_prompt }
                ]
            });
            if let Some(max_t) = provider.max_tokens {
                body["max_tokens"] = json!(max_t);
            }
            if force_json_mode
                && matches!(
                    provider.preset_id.as_deref(),
                    Some("openai") | Some("deepseek") | Some("openrouter") | Some("qwen") | Some("siliconflow")
                )
            {
                body["response_format"] = json!({ "type": "json_object" });
            }
            (endpoint, body)
        }
        AiProtocol::GeminiNative => {
            if !api_key.trim().is_empty() {
                headers.push(("x-goog-api-key".into(), api_key.trim().to_string()));
            }
            let prefix = if base.ends_with("/v1beta") || base.ends_with("/v1") {
                base.to_string()
            } else {
                format!("{base}/v1beta")
            };
            let model_clean = provider.model.trim().trim_start_matches("models/");
            let endpoint = format!("{prefix}/models/{model_clean}:generateContent");
            let mut gen_cfg = json!({
                "temperature": provider.temperature,
            });
            if let Some(max_t) = provider.max_tokens {
                gen_cfg["maxOutputTokens"] = json!(max_t);
            }
            if force_json_mode {
                gen_cfg["responseMimeType"] = json!("application/json");
            }
            let body = json!({
                "systemInstruction": {
                    "parts": [{ "text": system_prompt }]
                },
                "contents": [
                    {
                        "role": "user",
                        "parts": [{ "text": user_prompt }]
                    }
                ],
                "generationConfig": gen_cfg
            });
            (endpoint, body)
        }
        AiProtocol::AnthropicNative => {
            if !api_key.trim().is_empty() {
                headers.push(("x-api-key".into(), api_key.trim().to_string()));
            }
            headers.push(("anthropic-version".into(), "2023-06-01".into()));
            let endpoint = if base.ends_with("/v1/messages") {
                base.to_string()
            } else if base.ends_with("/v1") {
                format!("{base}/messages")
            } else {
                format!("{base}/v1/messages")
            };
            let body = json!({
                "model": provider.model,
                "max_tokens": provider.max_tokens.unwrap_or(4096),
                "temperature": provider.temperature,
                "system": system_prompt,
                "messages": [
                    { "role": "user", "content": user_prompt }
                ]
            });
            (endpoint, body)
        }
    };

    let bytes = serde_json::to_vec(&body_val)?;
    Ok(HttpRequest {
        method: "POST".into(),
        url,
        headers,
        body: Some(bytes),
        proxy_url: provider.proxy_url.clone(),
        timeout_secs: provider.timeout_secs,
    })
}

pub fn extract_chat_text(protocol: AiProtocol, response_body: &str) -> Result<String, CoreError> {
    let val: Value = serde_json::from_str(response_body).map_err(|e| {
        CoreError::InvalidConfig(format!("解析 AI 响应 JSON 失败: {e}"))
    })?;
    match protocol {
        AiProtocol::OpenAiCompatible => {
            let content = &val["choices"][0]["message"]["content"];
            if let Some(s) = content.as_str() {
                return Ok(s.to_string());
            }
            if let Some(arr) = content.as_array() {
                let mut joined = String::new();
                for part in arr {
                    if let Some(t) = part["text"].as_str() {
                        joined.push_str(t);
                    }
                }
                if !joined.is_empty() {
                    return Ok(joined);
                }
            }
            Err(CoreError::InvalidConfig(
                "OpenAI 响应中缺少 choices[0].message.content".into(),
            ))
        }
        AiProtocol::GeminiNative => {
            if let Some(parts) = val["candidates"][0]["content"]["parts"].as_array() {
                let mut joined = String::new();
                for p in parts {
                    if let Some(t) = p["text"].as_str() {
                        joined.push_str(t);
                    }
                }
                if !joined.is_empty() {
                    return Ok(joined);
                }
            }
            Err(CoreError::InvalidConfig(
                "Gemini 响应中缺少 candidates[0].content.parts[].text".into(),
            ))
        }
        AiProtocol::AnthropicNative => {
            if let Some(blocks) = val["content"].as_array() {
                let mut joined = String::new();
                for blk in blocks {
                    if blk["type"].as_str() == Some("text") {
                        if let Some(t) = blk["text"].as_str() {
                            joined.push_str(t);
                        }
                    }
                }
                if !joined.is_empty() {
                    return Ok(joined);
                }
            }
            Err(CoreError::InvalidConfig(
                "Claude 响应中缺少 content[].text".into(),
            ))
        }
    }
}

pub fn build_models_request(provider: &AiProviderConfig, api_key: &str) -> HttpRequest {
    let base = trim_base(&provider.base_url);
    let mut headers: Vec<(String, String)> = provider
        .custom_headers
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();

    let url = match provider.protocol {
        AiProtocol::OpenAiCompatible => {
            if !api_key.trim().is_empty() {
                headers.push(("Authorization".into(), format!("Bearer {}", api_key.trim())));
            }
            if base.ends_with("/models") {
                base.to_string()
            } else {
                format!("{base}/models")
            }
        }
        AiProtocol::GeminiNative => {
            if !api_key.trim().is_empty() {
                headers.push(("x-goog-api-key".into(), api_key.trim().to_string()));
            }
            let prefix = if base.ends_with("/v1beta") || base.ends_with("/v1") {
                base.to_string()
            } else {
                format!("{base}/v1beta")
            };
            format!("{prefix}/models")
        }
        AiProtocol::AnthropicNative => {
            if !api_key.trim().is_empty() {
                headers.push(("x-api-key".into(), api_key.trim().to_string()));
            }
            headers.push(("anthropic-version".into(), "2023-06-01".into()));
            if base.ends_with("/v1") {
                format!("{base}/models")
            } else {
                format!("{base}/v1/models")
            }
        }
    };

    HttpRequest {
        method: "GET".into(),
        url,
        headers,
        body: None,
        proxy_url: provider.proxy_url.clone(),
        timeout_secs: provider.timeout_secs.min(30),
    }
}

pub fn parse_models_response(protocol: AiProtocol, body: &str) -> Result<Vec<String>, CoreError> {
    let val: Value = serde_json::from_str(body)?;
    let mut models = Vec::new();
    match protocol {
        AiProtocol::OpenAiCompatible | AiProtocol::AnthropicNative => {
            if let Some(arr) = val["data"].as_array() {
                for item in arr {
                    if let Some(id) = item["id"].as_str() {
                        models.push(id.to_string());
                    }
                }
            }
        }
        AiProtocol::GeminiNative => {
            if let Some(arr) = val["models"].as_array() {
                for item in arr {
                    if let Some(name) = item["name"].as_str() {
                        models.push(name.trim_start_matches("models/").to_string());
                    }
                }
            }
        }
    }
    models.sort();
    models.dedup();
    Ok(models)
}

fn summarize_http_error(status: u16, body: &str, api_key: &str) -> String {
    let snippet: String = body.chars().take(280).collect();
    let msg = format!("HTTP {status}: {snippet}");
    redact_secret(&msg, api_key)
}

enum ChunkError {
    Fatal(CoreError),
    Transient(CoreError),
    Splittable(CoreError),
}

fn is_context_too_large_error(status: u16, body: &str) -> bool {
    if status == 413 {
        return true;
    }
    if status != 400 {
        return false;
    }
    let low = body.to_ascii_lowercase();
    low.contains("context_length")
        || low.contains("maximum context")
        || low.contains("token limit")
        || low.contains("too many tokens")
        || low.contains("too long")
        || low.contains("payload too large")
}

async fn execute_http_async(
    req: HttpRequest,
    api_key: &str,
) -> Result<(u16, String, Option<u64>), CoreError> {
    let key_copy = api_key.to_string();
    let res = tokio::task::spawn_blocking(move || send_http_request(&req))
        .await
        .map_err(|e| CoreError::InvalidConfig(format!("HTTP task join error: {e}")))?;
    match res {
        Ok(r) => Ok((r.status, r.body, r.retry_after_secs)),
        Err(e) => Err(CoreError::InvalidConfig(redact_secret(
            &e.to_string(),
            &key_copy,
        ))),
    }
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn translate_batch_recursive_with_backoffs<'a>(
    provider: &'a AiProviderConfig,
    api_key: &'a str,
    system_template: &'a str,
    source_lang: &'a str,
    target_lang: &'a str,
    items: &'a [BatchTranslateItem],
    term_glossary: &'a HashMap<String, String>,
    backoffs_ms: &'a [u64],
) -> std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<HashMap<usize, String>, CoreError>> + Send + 'a>,
> {
    translate_batch_recursive_with_roster(
        provider,
        api_key,
        system_template,
        source_lang,
        target_lang,
        items,
        term_glossary,
        &[],
        &[],
        true,
        backoffs_ms,
    )
}

#[allow(clippy::too_many_arguments)]
pub async fn translate_batch(
    provider: &AiProviderConfig,
    api_key: &str,
    system_template: &str,
    source_lang: &str,
    target_lang: &str,
    items: &[BatchTranslateItem],
    term_glossary: &HashMap<String, String>,
    preserve_character_names: bool,
) -> Result<BatchTranslateOutput, CoreError> {
    translate_batch_with_context(
        provider,
        api_key,
        system_template,
        source_lang,
        target_lang,
        items,
        term_glossary,
        &[],
        "",
        preserve_character_names,
    )
    .await
}

async fn translate_chunk_with_temp_roster(
    provider: &AiProviderConfig,
    api_key: &str,
    system_template: &str,
    source_lang: &str,
    target_lang: &str,
    items: &[BatchTranslateItem],
    term_glossary: &HashMap<String, String>,
    previous_context: &[PreviousContextLine],
    character_roster: &[String],
    preserve_character_names: bool,
    temp_override: Option<f32>,
) -> (Result<HashMap<usize, String>, CoreError>, HashMap<usize, String>, bool) {
    let (res, partial, truncated) = translate_chunk_with_temp_and_backoffs_roster(
        provider,
        api_key,
        system_template,
        source_lang,
        target_lang,
        items,
        term_glossary,
        previous_context,
        character_roster,
        preserve_character_names,
        temp_override,
        &[600, 1500],
    )
    .await;
    let mapped = res.map_err(|e| match e {
        ChunkError::Fatal(inner) | ChunkError::Transient(inner) | ChunkError::Splittable(inner) => {
            inner
        }
    });
    (mapped, partial, truncated)
}

#[allow(clippy::too_many_arguments)]
async fn translate_chunk_with_temp_and_backoffs_roster(
    provider: &AiProviderConfig,
    api_key: &str,
    system_template: &str,
    source_lang: &str,
    target_lang: &str,
    items: &[BatchTranslateItem],
    term_glossary: &HashMap<String, String>,
    previous_context: &[PreviousContextLine],
    character_roster: &[String],
    preserve_character_names: bool,
    temp_override: Option<f32>,
    backoffs_ms: &[u64],
) -> (Result<HashMap<usize, String>, ChunkError>, HashMap<usize, String>, bool) {
    let mut cfg = provider.clone();
    if let Some(t) = temp_override {
        cfg.temperature = t;
    }
    let (sys, user) = build_batch_prompts_with_context_and_roster(
        system_template,
        source_lang,
        target_lang,
        items,
        term_glossary,
        previous_context,
        character_roster,
        preserve_character_names,
    );
    let expected_indices: Vec<usize> = items.iter().map(|it| it.index).collect();
    let mut last_err: Option<ChunkError> = None;
    let mut best_partial = HashMap::new();
    let mut saw_truncated = false;

    for attempt in 0..=backoffs_ms.len() {
        let req = match build_chat_request(&cfg, api_key, &sys, &user, true) {
            Ok(r) => r,
            Err(e) => return (Err(ChunkError::Fatal(e)), best_partial, saw_truncated),
        };
        let mut retry_delay_ms = backoffs_ms.get(attempt).copied();
        match execute_http_async(req, api_key).await {
            Ok((status, body, _ra)) if (200..300).contains(&status) => {
                let truncated = is_response_truncated(cfg.protocol, &body);
                if truncated {
                    saw_truncated = true;
                }
                match extract_chat_text(cfg.protocol, &body) {
                    Ok(txt) => match parse_batch_json_response(&txt, &expected_indices) {
                        Ok(parsed) => {
                            if !truncated && parsed.len() >= expected_indices.len() {
                                return (Ok(parsed), HashMap::new(), false);
                            }
                            for (k, v) in parsed {
                                best_partial.insert(k, v);
                            }
                            last_err = Some(ChunkError::Splittable(CoreError::InvalidConfig(
                                "AI 输出不完整或被截断，正在尝试拆批补全".into(),
                            )));
                            break;
                        }
                        Err(e) => {
                            let salvaged = parse_partial_json_strings(&txt, &expected_indices);
                            for (k, v) in salvaged {
                                best_partial.insert(k, v);
                            }
                            last_err = Some(ChunkError::Splittable(CoreError::InvalidConfig(
                                redact_secret(&strip_err_prefix(&e), api_key),
                            )));
                            break;
                        }
                    },
                    Err(e) => {
                        last_err = Some(ChunkError::Splittable(CoreError::InvalidConfig(
                            redact_secret(&strip_err_prefix(&e), api_key),
                        )));
                        break;
                    }
                }
            }
            Ok((status, body, retry_after_secs)) => {
                let err_msg = summarize_http_error(status, &body, api_key);
                if matches!(status, 401 | 402 | 403 | 404) {
                    return (
                        Err(ChunkError::Fatal(CoreError::AiFatal(err_msg))),
                        best_partial,
                        false,
                    );
                }
                if status == 429 || status >= 500 {
                    if let (Some(secs), Some(base_ms)) = (retry_after_secs, retry_delay_ms) {
                        if base_ms >= 100 {
                            retry_delay_ms = Some((secs.clamp(1, 15) * 1000).min(15_000));
                        }
                    }
                    last_err = Some(ChunkError::Transient(CoreError::InvalidConfig(err_msg)));
                } else if is_context_too_large_error(status, &body) {
                    last_err = Some(ChunkError::Splittable(CoreError::InvalidConfig(err_msg)));
                    break;
                } else {
                    return (
                        Err(ChunkError::Fatal(CoreError::AiFatal(err_msg))),
                        best_partial,
                        false,
                    );
                }
            }
            Err(e) => {
                last_err = Some(ChunkError::Transient(CoreError::InvalidConfig(
                    redact_secret(&strip_err_prefix(&e), api_key),
                )));
            }
        }
        if attempt < backoffs_ms.len() {
            if let Some(delay) = retry_delay_ms {
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
        }
    }

    (
        Err(last_err.unwrap_or_else(|| {
            ChunkError::Transient(CoreError::InvalidConfig("AI 翻译请求失败".into()))
        })),
        best_partial,
        saw_truncated,
    )
}

#[allow(clippy::too_many_arguments)]
fn translate_batch_recursive_with_roster<'a>(
    provider: &'a AiProviderConfig,
    api_key: &'a str,
    system_template: &'a str,
    source_lang: &'a str,
    target_lang: &'a str,
    items: &'a [BatchTranslateItem],
    term_glossary: &'a HashMap<String, String>,
    previous_context: &'a [PreviousContextLine],
    character_roster: &'a [String],
    preserve_character_names: bool,
    backoffs_ms: &'a [u64],
) -> std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<HashMap<usize, String>, CoreError>> + Send + 'a>,
> {
    Box::pin(async move {
        if items.is_empty() {
            return Ok(HashMap::new());
        }

        let mut acc: HashMap<usize, String> = HashMap::new();
        let (res1, partial1, _trunc1) = translate_chunk_with_temp_and_backoffs_roster(
            provider,
            api_key,
            system_template,
            source_lang,
            target_lang,
            items,
            term_glossary,
            previous_context,
            character_roster,
            preserve_character_names,
            None,
            backoffs_ms,
        )
        .await;

        match res1 {
            Ok(full) => Ok(full),
            Err(ChunkError::Fatal(e)) => Err(e),
            Err(ChunkError::Transient(e)) => {
                for (k, v) in partial1 {
                    acc.insert(k, v);
                }
                if !acc.is_empty() {
                    Ok(acc)
                } else {
                    Err(e)
                }
            }
            Err(ChunkError::Splittable(e1)) => {
                for (k, v) in partial1 {
                    acc.insert(k, v);
                }
                let remaining: Vec<BatchTranslateItem> = items
                    .iter()
                    .filter(|it| !acc.contains_key(&it.index))
                    .cloned()
                    .collect();

                if remaining.is_empty() {
                    return Ok(acc);
                }

                if remaining.len() > 1 {
                    let mid = remaining.len() / 2;
                    let (left, right) = remaining.split_at(mid);
                    let mut last_split_err: Option<CoreError> = None;

                    match translate_batch_recursive_with_roster(
                        provider,
                        api_key,
                        system_template,
                        source_lang,
                        target_lang,
                        left,
                        term_glossary,
                        previous_context,
                        character_roster,
                        preserve_character_names,
                        backoffs_ms,
                    )
                    .await
                    {
                        Ok(m) => acc.extend(m),
                        Err(e @ CoreError::AiFatal(_)) => return Err(e),
                        Err(e) => last_split_err = Some(e),
                    }
                    match translate_batch_recursive_with_roster(
                        provider,
                        api_key,
                        system_template,
                        source_lang,
                        target_lang,
                        right,
                        term_glossary,
                        previous_context,
                        character_roster,
                        preserve_character_names,
                        backoffs_ms,
                    )
                    .await
                    {
                        Ok(m) => acc.extend(m),
                        Err(e @ CoreError::AiFatal(_)) => return Err(e),
                        Err(e) => last_split_err = Some(e),
                    }

                    if !acc.is_empty() {
                        return Ok(acc);
                    }
                    return Err(last_split_err.unwrap_or(e1));
                }

                let bumped = (provider.temperature + 0.35).clamp(0.45, 0.85);
                let (res2, partial2, _) = translate_chunk_with_temp_and_backoffs_roster(
                    provider,
                    api_key,
                    system_template,
                    source_lang,
                    target_lang,
                    &remaining,
                    term_glossary,
                    previous_context,
                    character_roster,
                    preserve_character_names,
                    Some(bumped),
                    backoffs_ms,
                )
                .await;
                match res2 {
                    Ok(m) => {
                        acc.extend(m);
                        Ok(acc)
                    }
                    Err(ChunkError::Fatal(e2)) => Err(e2),
                    Err(ChunkError::Transient(e2)) | Err(ChunkError::Splittable(e2)) => {
                        acc.extend(partial2);
                        if !acc.is_empty() {
                            Ok(acc)
                        } else {
                            Err(e2)
                        }
                    }
                }
            }
        }
    })
}

#[allow(clippy::too_many_arguments)]
pub async fn translate_batch_with_context(
    provider: &AiProviderConfig,
    api_key: &str,
    system_template: &str,
    source_lang: &str,
    target_lang: &str,
    items: &[BatchTranslateItem],
    term_glossary: &HashMap<String, String>,
    previous_context: &[PreviousContextLine],
    prompt_preset: &str,
    preserve_character_names: bool,
) -> Result<BatchTranslateOutput, CoreError> {
    translate_batch_with_roster(
        provider,
        api_key,
        system_template,
        source_lang,
        target_lang,
        items,
        term_glossary,
        previous_context,
        prompt_preset,
        preserve_character_names,
        &[],
    )
    .await
}

#[allow(clippy::too_many_arguments)]
pub async fn translate_batch_with_roster(
    provider: &AiProviderConfig,
    api_key: &str,
    system_template: &str,
    source_lang: &str,
    target_lang: &str,
    items: &[BatchTranslateItem],
    term_glossary: &HashMap<String, String>,
    previous_context: &[PreviousContextLine],
    prompt_preset: &str,
    preserve_character_names: bool,
    character_roster: &[String],
) -> Result<BatchTranslateOutput, CoreError> {
    if items.is_empty() {
        return Ok(BatchTranslateOutput::default());
    }
    if provider.model.trim().is_empty() {
        return Err(CoreError::InvalidConfig(
            "请先为当前 AI 提供商填写模型名称".into(),
        ));
    }

    let effective_context: &[PreviousContextLine] =
        if should_skip_previous_context(provider, prompt_preset) {
            &[]
        } else {
            previous_context
        };

    let mut protection_plans: HashMap<usize, ProtectedTextPlan> = HashMap::with_capacity(items.len());
    let protected_items: Vec<BatchTranslateItem> = items
        .iter()
        .map(|item| {
            let plan = protect_control_codes_for_send(&item.original);
            let sent = plan.sent_text.clone();
            protection_plans.insert(item.index, plan);
            BatchTranslateItem {
                index: item.index,
                original: sent,
                context: item.context.clone(),
            }
        })
        .collect();

    let raw_translations = translate_batch_recursive_with_roster(
        provider,
        api_key,
        system_template,
        source_lang,
        target_lang,
        &protected_items,
        term_glossary,
        effective_context,
        character_roster,
        preserve_character_names,
        &[600, 1500],
    )
    .await?;

    let mut translations: HashMap<usize, String> = raw_translations
        .into_iter()
        .map(|(idx, tr)| {
            let restored = protection_plans
                .get(&idx)
                .map(|plan| restore_protected_control_codes(plan, &tr))
                .unwrap_or(tr);
            (idx, restored)
        })
        .collect();

    let mut all_violated_names: Vec<String> = Vec::new();
    let mut retry_diagnostics: Vec<(usize, String)> = Vec::new();
    let retry_items: Vec<BatchTranslateItem> = items
        .iter()
        .filter(|item| {
            translations.get(&item.index).is_some_and(|tr| {
                let q_issue = check_translation_quality_issue_with_glossary(
                    &item.original,
                    tr,
                    target_lang,
                    &item.context,
                    preserve_character_names,
                    Some(term_glossary),
                );
                let name_viol = check_preserved_name_violation(
                    &item.original,
                    tr,
                    target_lang,
                    &item.context,
                    preserve_character_names,
                    character_roster,
                    Some(term_glossary),
                );
                if q_issue.is_some() || !name_viol.is_empty() {
                    if !name_viol.is_empty() {
                        all_violated_names.extend(name_viol);
                    }
                    if let Some(diag) = describe_quality_retry_issue(
                        &item.original,
                        tr,
                        target_lang,
                        &item.context,
                        preserve_character_names,
                        character_roster,
                        Some(term_glossary),
                    ) {
                        retry_diagnostics.push((item.index, diag));
                    }
                    return true;
                }
                false
            })
        })
        .cloned()
        .collect();

    let mut warnings = HashMap::new();
    if !retry_items.is_empty() {
        let protected_retry_items: Vec<BatchTranslateItem> = retry_items
            .iter()
            .map(|item| BatchTranslateItem {
                index: item.index,
                original: protection_plans
                    .get(&item.index)
                    .map(|p| p.sent_text.clone())
                    .unwrap_or_else(|| item.original.clone()),
                context: item.context.clone(),
            })
            .collect();
        let any_kana_retry = retry_items.iter().any(|it| contains_kana(&it.original));
        let any_backslash_retry = retry_items.iter().any(|it| it.original.contains('\\'));
        let any_name_tag_backslash_retry = retry_items
            .iter()
            .any(|it| has_name_tag_backslash(&it.original));
        let retry_sys = format!(
            "{system_template}\n\n{}",
            build_quality_retry_instruction_for_batch_with_diagnostics(
                target_lang,
                preserve_character_names,
                any_kana_retry,
                any_backslash_retry,
                any_name_tag_backslash_retry,
                &all_violated_names,
                &retry_diagnostics,
            )
        );
        let retry_temp = (provider.temperature + 0.15).clamp(0.25, 0.6);
        let (retry_res, retry_partial, _) = translate_chunk_with_temp_roster(
            provider,
            api_key,
            &retry_sys,
            source_lang,
            target_lang,
            &protected_retry_items,
            term_glossary,
            effective_context,
            character_roster,
            preserve_character_names,
            Some(retry_temp),
        )
        .await;
        let mut recovered = match retry_res {
            Ok(m) => m,
            Err(_) => HashMap::new(),
        };
        for (k, v) in retry_partial {
            recovered.entry(k).or_insert(v);
        }
        let try_repair_and_validate_markup =
            |item: &BatchTranslateItem, candidate: &str, issue: &str| -> Option<String> {
                if issue != "markup_corruption" {
                    return None;
                }
                let repaired = try_repair_renpy_markup_for_mode(
                    &item.original,
                    candidate,
                    is_renpy_context(&item.context),
                )?;
                if check_translation_quality_issue_with_glossary(
                    &item.original,
                    &repaired,
                    target_lang,
                    &item.context,
                    preserve_character_names,
                    Some(term_glossary),
                )
                .is_none()
                {
                    Some(repaired)
                } else {
                    None
                }
            };
        #[cfg(not(test))]
        let log_quality_drop = |item: &BatchTranslateItem, issue: &str, dropped_tr: &str, round2_tr: Option<&str>| {
            let reason = describe_quality_retry_issue(
                &item.original,
                dropped_tr,
                target_lang,
                &item.context,
                preserve_character_names,
                character_roster,
                Some(term_glossary),
            )
            .unwrap_or_else(|| issue.to_string());
            let orig_s = truncate_context_snippet(&item.original, 100);
            let tr_s = truncate_context_snippet(dropped_tr, 100);
            let round2_note = round2_tr
                .map(|r2| {
                    let r2_reason = describe_quality_retry_issue(
                        &item.original,
                        r2,
                        target_lang,
                        &item.context,
                        preserve_character_names,
                        character_roster,
                        Some(term_glossary),
                    )
                    .unwrap_or_else(|| "rejected".to_string());
                    format!(" round2_reason={r2_reason}")
                })
                .unwrap_or_default();
            crate::logging::append_default_log(
                "warn",
                "ai-trans",
                &format!(
                    "Quality drop idx={} ctx={} issue={} reason={}{} orig=\"{}\" dropped=\"{}\"",
                    item.index, item.context, issue, reason, round2_note, orig_s, tr_s
                ),
            );
        };
        for item in &retry_items {
            let mut repaired_new_fallback: Option<(String, Vec<String>)> = None;
            let mut round2_tr_for_log: Option<String> = None;
            if let Some(new_tr_raw) = recovered.get(&item.index) {
                let new_tr = protection_plans
                    .get(&item.index)
                    .map(|plan| restore_protected_control_codes(plan, new_tr_raw))
                    .unwrap_or_else(|| new_tr_raw.clone());
                let new_q_issue = check_translation_quality_issue_with_glossary(
                    &item.original,
                    &new_tr,
                    target_lang,
                    &item.context,
                    preserve_character_names,
                    Some(term_glossary),
                );
                let new_name_viol = check_preserved_name_violation(
                    &item.original,
                    &new_tr,
                    target_lang,
                    &item.context,
                    preserve_character_names,
                    character_roster,
                    Some(term_glossary),
                );
                if new_q_issue.is_none() && new_name_viol.is_empty() {
                    translations.insert(item.index, new_tr);
                    continue;
                }
                if let Some(issue) = new_q_issue {
                    if let Some(repaired) = try_repair_and_validate_markup(item, &new_tr, issue) {
                        let rep_viol = check_preserved_name_violation(
                            &item.original,
                            &repaired,
                            target_lang,
                            &item.context,
                            preserve_character_names,
                            character_roster,
                            Some(term_glossary),
                        );
                        if rep_viol.is_empty() {
                            translations.insert(item.index, repaired);
                            continue;
                        }
                        repaired_new_fallback = Some((repaired, rep_viol));
                    } else {
                        round2_tr_for_log = Some(new_tr);
                    }
                } else {
                    repaired_new_fallback = Some((new_tr, new_name_viol));
                }
            }
            if let Some(existing_tr) = translations.get(&item.index).cloned() {
                if let Some(issue) = check_translation_quality_issue_with_glossary(
                    &item.original,
                    &existing_tr,
                    target_lang,
                    &item.context,
                    preserve_character_names,
                    Some(term_glossary),
                ) {
                    if let Some(repaired) =
                        try_repair_and_validate_markup(item, &existing_tr, issue)
                    {
                        let rep_viol = check_preserved_name_violation(
                            &item.original,
                            &repaired,
                            target_lang,
                            &item.context,
                            preserve_character_names,
                            character_roster,
                            Some(term_glossary),
                        );
                        if !rep_viol.is_empty() {
                            warnings.insert(
                                item.index,
                                format!("character_name_translated: {}", rep_viol.join(", ")),
                            );
                        }
                        translations.insert(item.index, repaired);
                    } else if let Some((repaired_new, rep_viol)) = repaired_new_fallback {
                        warnings.insert(
                            item.index,
                            format!("character_name_translated: {}", rep_viol.join(", ")),
                        );
                        translations.insert(item.index, repaired_new);
                    } else if issue == "markup_corruption"
                        || issue == "critical_control_code_corruption"
                        || issue == "empty_translated_body"
                        || issue == "japanese_romanized_name"
                        || issue == "japanese_romanized_name_mixed"
                    {
                        #[cfg(not(test))]
                        log_quality_drop(item, issue, &existing_tr, round2_tr_for_log.as_deref());
                        let _ = &round2_tr_for_log;
                        translations.remove(&item.index);
                    } else {
                        let drop_echo = issue == "japanese_kana_leak"
                            || latin_word_count(&item.original) >= 2
                            || contains_cyrillic(&item.original)
                            || contains_kana(&item.original)
                            || is_common_english_ui_word(&item.original)
                            || has_translatable_kinship_or_role(&item.original);
                        if drop_echo {
                            #[cfg(not(test))]
                            log_quality_drop(item, issue, &existing_tr, round2_tr_for_log.as_deref());
                            let _ = &round2_tr_for_log;
                            translations.remove(&item.index);
                        }
                    }
                } else {
                    let final_viol = check_preserved_name_violation(
                        &item.original,
                        &existing_tr,
                        target_lang,
                        &item.context,
                        preserve_character_names,
                        character_roster,
                        Some(term_glossary),
                    );
                    if !final_viol.is_empty() {
                        if preserve_character_names
                            && (is_standalone_roster_match_for_context(
                                &item.original,
                                &item.context,
                                character_roster,
                                Some(term_glossary),
                            ) || (is_standalone_speaker_context(&item.context)
                                && looks_like_standalone_person_name_in_context(
                                    &item.original,
                                    &item.context,
                                )))
                        {
                            // Guarantee standalone/wrapped roster names stay verbatim on final attempt
                            translations.insert(item.index, item.original.clone());
                        } else {
                            warnings.insert(
                                item.index,
                                format!("character_name_translated: {}", final_viol.join(", ")),
                            );
                        }
                    }
                }
            }
        }
    }

    for item in items {
        if let Some(tr) = translations.get(&item.index) {
            if let Some(warn) = check_control_token_mismatch(&item.original, tr) {
                warnings.entry(item.index).or_insert(warn);
            }
        }
    }
    Ok(BatchTranslateOutput {
        translations,
        warnings,
    })
}

pub async fn test_provider_connection(
    provider: &AiProviderConfig,
    api_key: &str,
    source_lang: &str,
    target_lang: &str,
) -> ProviderTestResult {
    let started = Instant::now();
    let sample_items = vec![BatchTranslateItem {
        index: 0,
        original: "ポーション".into(),
        context: "test".into(),
    }];
    let empty_terms = HashMap::new();
    match translate_batch(
        provider,
        api_key,
        "你是游戏本地化助手。",
        source_lang,
        target_lang,
        &sample_items,
        &empty_terms,
        false,
    )
    .await
    {
        Ok(out) => ProviderTestResult {
            ok: true,
            latency_ms: started.elapsed().as_millis() as u64,
            sample_output: out.translations.get(&0).cloned(),
            error: None,
        },
        Err(e) => ProviderTestResult {
            ok: false,
            latency_ms: started.elapsed().as_millis() as u64,
            sample_output: None,
            error: Some(redact_secret(&e.to_string(), api_key)),
        },
    }
}

pub async fn fetch_provider_models(
    provider: &AiProviderConfig,
    api_key: &str,
) -> Result<Vec<String>, CoreError> {
    let req = build_models_request(provider, api_key);
    let (status, body, _retry_after) = execute_http_async(req, api_key).await?;
    if !(200..300).contains(&status) {
        return Err(CoreError::InvalidConfig(summarize_http_error(
            status, &body, api_key,
        )));
    }
    parse_models_response(provider.protocol, &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_provider(protocol: AiProtocol, base_url: &str, model: &str) -> AiProviderConfig {
        AiProviderConfig {
            id: "p1".into(),
            name: "Test".into(),
            preset_id: Some("openai".into()),
            protocol,
            base_url: base_url.into(),
            api_key_enc: String::new(),
            model: model.into(),
            custom_headers: HashMap::new(),
            proxy_url: None,
            temperature: 0.2,
            max_tokens: Some(1024),
            timeout_secs: 30,
            batch_size: 10,
            concurrency: 2,
            is_custom: false,
        }
    }

    #[test]
    fn control_tokens_and_mismatch_check() {
        let tokens = extract_control_tokens("\\C[2]\\N[1]\\nHPが%1回復した[r]!");
        assert_eq!(tokens, vec!["\\C[2]", "\\N[1]", "\\n", "%1", "[r]"]);
        assert!(check_control_token_mismatch(
            "\\C[2]\\N[1]の攻撃！",
            "\\C[2]\\N[1]的攻击！"
        )
        .is_none());
        let warn = check_control_token_mismatch("\\N[1]のHPが%1回復", "HP恢复了%1").unwrap();
        assert!(warn.contains("\\N[1]"));

        // CJK double-bracket dialogue must NOT be flagged as control token
        let cjk_tokens = extract_control_tokens("[[...まだ...だ...\\.こ、こんなで...]]\\.\\.\\.\\^");
        assert!(!cjk_tokens.iter().any(|t| t.contains("まだ")));
        assert!(check_control_token_mismatch(
            "[[...まだ...だ...\\.こ、こんなで...]]\\.\\.\\.\\^",
            "[[...还没...\\.这、这样...]]\\.\\.\\.\\^"
        )
        .is_none());

        // WOLF RPG multi-letter control tokens & non-ASCII ruby
        let wolf_tokens = extract_control_tokens("\\cself[0]のHPが\\cdb[0:1:2]回復\\@\\r[漢字,かんじ]");
        assert_eq!(wolf_tokens, vec!["\\cself[0]", "\\cdb[0:1:2]", "\\@"]);
        assert!(check_control_token_mismatch(
            "\\cself[0]のHPが\\cdb[0:1:2]回復\\@\\r[漢字,かんじ]",
            "\\cself[0]的HP恢复了\\cdb[0:1:2]\\@\\r[汉字,汉字]"
        )
        .is_none());
        let wolf_warn = check_control_token_mismatch(
            "\\cself[0]が攻撃",
            "发动了攻击"
        ).unwrap();
        assert!(wolf_warn.contains("\\cself[0]"));
    }

    #[test]
    fn partial_json_salvages_completed_entries_before_truncation() {
        let truncated = "{\n  \"0\": \"治疗药水\",\n  \"1\": \"黄金之\\\"剑\\\"\",\n  \"2\": \"未闭合的截断字符串";
        let salvaged = parse_partial_json_strings(truncated, &[0, 1, 2]);
        assert_eq!(salvaged.get(&0).map(String::as_str), Some("治疗药水"));
        assert_eq!(salvaged.get(&1).map(String::as_str), Some("黄金之\"剑\""));
        assert!(!salvaged.contains_key(&2));
    }

    #[test]
    fn prompt_builder_filters_terms_and_parses_fenced_json() {
        let mut terms = HashMap::new();
        terms.insert("エリクサー".into(), "万能药".into());
        terms.insert("未使用の用語".into(), "不会出现".into());
        let items = vec![BatchTranslateItem {
            index: 0,
            original: "エリクサーを手に入れた！".into(),
            context: "item".into(),
        }];
        let (sys, user) = build_batch_prompts("翻译RPG", "ja", "zh-CN", &items, &terms);
        assert!(sys.contains("エリクサー => 万能药"));
        assert!(!sys.contains("未使用の用語"));
        assert!(user.contains("\"0\""));

        let parsed = parse_batch_json_response(
            "```json\n{\"0\": \"获得了万能药！\"}\n```",
            &[0],
        )
        .unwrap();
        assert_eq!(parsed.get(&0).map(String::as_str), Some("获得了万能药！"));
    }

    #[test]
    fn quality_retry_instruction_respects_target_language() {
        let zh = build_quality_retry_instruction("zh-CN");
        assert!(zh.contains("简体中文"));
        assert!(zh.contains("严禁输出任何日文假名"));

        let en = build_quality_retry_instruction("en");
        assert!(!en.contains("简体中文"));
        assert!(!en.contains("严禁输出任何日文假名"));
        assert!(en.contains("en"));

        let ja = build_quality_retry_instruction("ja");
        assert!(!ja.contains("简体中文"));
        assert!(!ja.contains("严禁输出任何日文假名"));
        assert!(ja.contains("ja"));
    }

    #[test]
    fn protocol_builders_and_extractors() {
        // OpenAI
        let oa = sample_provider(
            AiProtocol::OpenAiCompatible,
            "https://api.deepseek.com/v1",
            "deepseek-chat",
        );
        let oa_req = build_chat_request(&oa, "sk-oa", "sys", "usr", true).unwrap();
        assert_eq!(oa_req.url, "https://api.deepseek.com/v1/chat/completions");
        assert!(oa_req
            .headers
            .iter()
            .any(|(k, v)| k == "Authorization" && v == "Bearer sk-oa"));
        let oa_text = extract_chat_text(
            AiProtocol::OpenAiCompatible,
            r#"{"choices":[{"message":{"content":"{\"0\":\"治疗药水\"}"}}]}"#,
        )
        .unwrap();
        assert!(oa_text.contains("治疗药水"));

        // Gemini (API key MUST be in header, never query string)
        let gm = sample_provider(
            AiProtocol::GeminiNative,
            "https://generativelanguage.googleapis.com",
            "gemini-2.5-flash",
        );
        let gm_req = build_chat_request(&gm, "gem-key", "sys", "usr", true).unwrap();
        assert_eq!(
            gm_req.url,
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent"
        );
        assert!(!gm_req.url.contains("gem-key"));
        assert!(gm_req
            .headers
            .iter()
            .any(|(k, v)| k == "x-goog-api-key" && v == "gem-key"));
        let gm_text = extract_chat_text(
            AiProtocol::GeminiNative,
            r#"{"candidates":[{"content":{"parts":[{"text":"{\"0\":\"药水\"}"}]}}]}"#,
        )
        .unwrap();
        assert!(gm_text.contains("药水"));

        // Anthropic
        let cl = sample_provider(
            AiProtocol::AnthropicNative,
            "https://api.anthropic.com",
            "claude-sonnet-4-20250514",
        );
        let cl_req = build_chat_request(&cl, "ant-key", "sys", "usr", false).unwrap();
        assert_eq!(cl_req.url, "https://api.anthropic.com/v1/messages");
        assert!(cl_req
            .headers
            .iter()
            .any(|(k, v)| k == "x-api-key" && v == "ant-key"));
        let cl_text = extract_chat_text(
            AiProtocol::AnthropicNative,
            r#"{"content":[{"type":"text","text":"{\"0\":\"回复药\"}"}]}"#,
        )
        .unwrap();
        assert!(cl_text.contains("回复药"));
    }

    #[test]
    fn smart_source_lang_and_quality_guard() {
        let en_items = vec![BatchTranslateItem {
            index: 0,
            original: "Passing dialogs, activating the interface.".into(),
            context: "renpy.string".into(),
        }];
        let eff_en = resolve_effective_source_lang("ja", &en_items);
        assert!(eff_en.contains("英文"));

        let (sys, _) = build_batch_prompts("prompt", "ja", "zh-CN", &en_items, &HashMap::new());
        assert!(sys.contains("英文"));
        assert!(sys.contains("严禁输出日文假名"));

        assert_eq!(
            check_translation_quality_issue("Is he a...?", "彼は…？", "zh-CN", "renpy.string", true),
            Some("japanese_kana_leak")
        );
        assert_eq!(
            check_translation_quality_issue("Keyboard", "Keyboard", "zh-CN", "renpy.string", true),
            Some("untranslated_echo")
        );
        assert_eq!(
            check_translation_quality_issue(
                "Passing dialogs, activating the interface.",
                "Passing dialogs, activating the interface.",
                "zh-CN",
                "renpy.string",
                true
            ),
            Some("untranslated_echo")
        );
        assert_eq!(
            check_translation_quality_issue("Corwin", "Corwin", "zh-CN", "renpy.who", true),
            None
        );
        assert_eq!(
            check_translation_quality_issue(
                "Helen Ukradskaya",
                "Helen Ukradskaya",
                "zh-CN",
                "renpy.string",
                true
            ),
            None
        );

        // Kinship / title / role terms must be translated even in speaker contexts
        for term in [
            "Daddy",
            "Father",
            "Uncle",
            "Uncle Tom",
            "Dr. Smith",
            "お父さん",
            "村人",
            "Дядя",
        ] {
            assert!(
                !looks_like_standalone_person_name(term),
                "{term} should not be treated as a standalone proper name"
            );
            assert_eq!(
                check_translation_quality_issue(term, term, "zh-CN", "renpy.who", true),
                Some("untranslated_echo"),
                "{term} in speaker context should trigger echo retry"
            );
            assert_eq!(
                check_translation_quality_issue(term, term, "zh-CN", "renpy.string", true),
                Some("untranslated_echo"),
                "{term} in string context should trigger echo retry"
            );
        }
        assert_eq!(
            check_translation_quality_issue("Uncle Tom", "Tom叔叔", "zh-CN", "renpy.who", true),
            None
        );
        assert_eq!(
            check_translation_quality_issue("Stephen King", "Stephen King", "zh-CN", "speaker", true),
            None
        );
        // Japanese character names MUST be translated (never preserved as raw kana or romanized to English),
        // while foreign Latin/Cyrillic proper names remain preserved when preserve_names=true.
        assert_eq!(
            check_translation_quality_issue("アリス", "アリス", "zh-CN", "speaker", true),
            Some("untranslated_echo")
        );
        assert_eq!(
            check_translation_quality_issue("プラネッタ", "Planetta", "zh-CN", "drawText", true),
            Some("japanese_romanized_name")
        );
        assert_eq!(
            check_translation_quality_issue("プラネッタの服", "Planetta的衣服", "zh-CN", "drawText", true),
            Some("japanese_romanized_name_mixed")
        );
        assert_eq!(
            check_translation_quality_issue("プラネッタ", "普拉涅塔", "zh-CN", "drawText", true),
            None
        );
        assert_eq!(
            check_translation_quality_issue("Helen", "Helen", "zh-CN", "speaker", true),
            None
        );
        assert_eq!(
            check_translation_quality_issue("Иван", "Иван", "zh-CN", "window.actorName", true),
            None
        );
        assert_eq!(
            check_translation_quality_issue("Helen", "Helen", "zh-CN", "Map001.json.E1 speaker", true),
            None
        );
        assert_eq!(
            check_translation_quality_issue("Helen", "Helen", "zh-CN", "Actors.json#1.name", true),
            None
        );
        // Actors.profile / nickname / note must NOT be treated as standalone speaker contexts
        assert!(is_standalone_speaker_context("Actors.json#1.name"));
        assert!(is_standalone_speaker_context("Actors.1.name"));
        assert!(is_standalone_speaker_context("Map001.E1 speaker"));
        assert!(is_standalone_speaker_context("window.actorName"));
        assert!(is_standalone_speaker_context("window.partyName"));
        assert!(!is_standalone_speaker_context("Actors.json#1.profile"));
        assert!(!is_standalone_speaker_context("Actors.json#1.nickname"));
        assert!(!is_standalone_speaker_context("Actors.json#1.note"));
        assert!(!is_standalone_speaker_context("Actors.1.description"));

        // Identical Simplified Chinese kanji kinship/role words must NOT be rejected as untranslated_echo
        for identical_cjk in ["少女", "幼女", "少年", "王子", "巫女", "国王", "兵士"] {
            assert!(
                !has_translatable_kinship_or_role(identical_cjk),
                "{identical_cjk} is valid Simplified Chinese and must not trigger kinship echo"
            );
            assert_eq!(
                check_translation_quality_issue(identical_cjk, identical_cjk, "zh-CN", "drawText", true),
                None
            );
        }
    }

    #[test]
    fn renpy_markup_guard_and_repair() {
        // [mom] -> [妈] detected and repaired 1-to-1
        let orig = "Why the hell do I keep staring at my [mom]'s breasts, whats wrong with me?";
        let bad = "我他妈为什么一直盯着我[妈]的胸看，我这是怎么了？";
        assert_eq!(
            check_translation_quality_issue(orig, bad, "zh-CN", "renpy.text", true),
            Some("markup_corruption")
        );
        let repaired = try_repair_renpy_markup(orig, bad).expect("1-to-1 variable repair");
        assert_eq!(repaired, "我他妈为什么一直盯着我[mom]的胸看，我这是怎么了？");
        assert_eq!(check_renpy_markup_safety(orig, &repaired, true), None);

        // Stray hallucinated [注释] in renpy.text when original has no brackets -> unrepairable
        assert_eq!(
            check_translation_quality_issue("Hello!", "你好[注释]！", "zh-CN", "renpy.text", true),
            Some("markup_corruption")
        );
        assert_eq!(try_repair_renpy_markup("Hello!", "你好[注释]！"), None);

        // Paired tag {i}hello{/i} -> {斜体}你好{/斜体} repaired 1-to-1; unclosed {i}你好 unrepairable
        let tag_repaired = try_repair_renpy_markup("{i}hello{/i}", "{斜体}你好{/斜体}").unwrap();
        assert_eq!(tag_repaired, "{i}你好{/i}");
        assert_eq!(
            check_translation_quality_issue("{i}hello{/i}", "{i}你好", "zh-CN", "renpy.text", true),
            Some("markup_corruption")
        );
        assert_eq!(try_repair_renpy_markup("{i}hello{/i}", "{i}你好"), None);

        // Escaped [[literal]] and {{literal}} are safe
        assert_eq!(
            check_renpy_markup_safety("Press [[Enter]] or {{ok}}", "按 [[Enter]] 或 {{ok}}", true),
            None
        );

        // RPG Maker \N[1] unaffected
        assert_eq!(
            check_translation_quality_issue("\\N[1]のHP", "\\N[1]的HP", "zh-CN", "Map001.E1", false),
            None
        );
    }

    async fn spawn_mock_ai_server<F>(handler: F) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>)
    where
        F: Fn(usize, &str) -> (u16, String) + Send + Sync + 'static,
    {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_cl = Arc::clone(&hits);
        let handler = Arc::new(handler);

        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let hits_req = Arc::clone(&hits_cl);
                let handler_req = Arc::clone(&handler);
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    let mut tmp = [0u8; 4096];
                    let mut expected_total = None;
                    loop {
                        let Ok(n) = sock.read(&mut tmp).await else {
                            return;
                        };
                        if n == 0 {
                            break;
                        }
                        buf.extend_from_slice(&tmp[..n]);
                        if expected_total.is_none() {
                            if let Some(hdr_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                let hdr_str = String::from_utf8_lossy(&buf[..hdr_end]);
                                let content_len = hdr_str
                                    .lines()
                                    .find_map(|line| {
                                        let (k, v) = line.split_once(':')?;
                                        if k.trim().eq_ignore_ascii_case("content-length") {
                                            v.trim().parse::<usize>().ok()
                                        } else {
                                            None
                                        }
                                    })
                                    .unwrap_or(0);
                                expected_total = Some(hdr_end + 4 + content_len);
                            }
                        }
                        if let Some(total) = expected_total {
                            if buf.len() >= total {
                                break;
                            }
                        }
                    }
                    let req_text = String::from_utf8_lossy(&buf).into_owned();
                    let req_idx = hits_req.fetch_add(1, Ordering::SeqCst);
                    let (status, resp_body) = handler_req(req_idx, &req_text);
                    let resp = format!(
                        "HTTP/1.1 {status} Mock\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        resp_body.len(),
                        resp_body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    let _ = sock.shutdown().await;
                });
            }
        });

        (format!("http://127.0.0.1:{}", addr.port()), hits)
    }

    #[tokio::test]
    async fn batch_401_does_not_split_or_retry() {
        use std::sync::atomic::Ordering;
        let (base_url, hits) = spawn_mock_ai_server(|_, _| {
            (401, r#"{"error":{"message":"invalid api key"}}"#.to_string())
        })
        .await;
        let provider = sample_provider(AiProtocol::OpenAiCompatible, &base_url, "mock-model");
        let items: Vec<BatchTranslateItem> = (0..15)
            .map(|i| BatchTranslateItem {
                index: i,
                original: format!("Line {i}"),
                context: "test".into(),
            })
            .collect();
        let res = translate_batch_recursive_with_backoffs(
            &provider,
            "sk-bad",
            "sys",
            "en",
            "zh-CN",
            &items,
            &HashMap::new(),
            &[5, 10],
        )
        .await;
        assert!(matches!(res, Err(CoreError::AiFatal(_))));
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn batch_429_retries_bounded_without_splitting() {
        use std::sync::atomic::Ordering;
        let (base_url, hits) = spawn_mock_ai_server(|_, _| {
            (429, r#"{"error":{"message":"rate limit"}}"#.to_string())
        })
        .await;
        let provider = sample_provider(AiProtocol::OpenAiCompatible, &base_url, "mock-model");
        let items: Vec<BatchTranslateItem> = (0..15)
            .map(|i| BatchTranslateItem {
                index: i,
                original: format!("Line {i}"),
                context: "test".into(),
            })
            .collect();
        let res = translate_batch_recursive_with_backoffs(
            &provider,
            "sk-test",
            "sys",
            "en",
            "zh-CN",
            &items,
            &HashMap::new(),
            &[5, 10],
        )
        .await;
        assert!(res.is_err());
        assert_eq!(hits.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn batch_truncated_still_splits_and_recovers() {
        use std::sync::atomic::Ordering;
        let (base_url, hits) = spawn_mock_ai_server(|_, req_text| {
            let body_part = req_text.split("\r\n\r\n").nth(1).unwrap_or("");
            let body_json: Value = serde_json::from_str(body_part).unwrap_or(Value::Null);
            let user_msg = body_json["messages"][1]["content"].as_str().unwrap_or("{}");
            let user_obj: Value = serde_json::from_str(user_msg).unwrap_or(Value::Null);
            let mut indices: Vec<usize> = user_obj
                .as_object()
                .map(|m| {
                    m.keys()
                        .filter_map(|k| k.parse::<usize>().ok())
                        .collect()
                })
                .unwrap_or_default();
            indices.sort_unstable();
            if indices.len() > 2 {
                let truncated = json!({
                    "choices": [{
                        "finish_reason": "length",
                        "message": { "content": "{\"0\":\"行0\",\"1\":\"截" }
                    }]
                });
                (200, truncated.to_string())
            } else {
                let mut map = Map::new();
                for i in &indices {
                    map.insert(i.to_string(), Value::String(format!("译文{i}")));
                }
                let full = json!({
                    "choices": [{
                        "finish_reason": "stop",
                        "message": { "content": Value::Object(map).to_string() }
                    }]
                });
                (200, full.to_string())
            }
        })
        .await;
        let provider = sample_provider(AiProtocol::OpenAiCompatible, &base_url, "mock-model");
        let items: Vec<BatchTranslateItem> = (0..4)
            .map(|i| BatchTranslateItem {
                index: i,
                original: format!("Line {i}"),
                context: "test".into(),
            })
            .collect();
        let res = translate_batch_recursive_with_backoffs(
            &provider,
            "sk-test",
            "sys",
            "en",
            "zh-CN",
            &items,
            &HashMap::new(),
            &[5, 10],
        )
        .await
        .unwrap();
        assert_eq!(res.len(), 4);
        assert_eq!(res.get(&0).map(String::as_str), Some("行0"));
        assert_eq!(res.get(&1).map(String::as_str), Some("译文1"));
        assert_eq!(res.get(&2).map(String::as_str), Some("译文2"));
        assert_eq!(res.get(&3).map(String::as_str), Some("译文3"));
        assert!(hits.load(Ordering::SeqCst) >= 3);
    }

    #[test]
    fn previous_context_prompt_and_sakura_skip_rules() {
        let mut sakura_preset = sample_provider(AiProtocol::OpenAiCompatible, "http://127.0.0.1:8080/v1", "local-model");
        sakura_preset.preset_id = Some("sakura".into());
        assert!(should_skip_previous_context(&sakura_preset, "rpg"));

        let sakura_model = sample_provider(AiProtocol::OpenAiCompatible, "http://127.0.0.1:8080/v1", "sakura-14b-qwen2.5-v1.0");
        assert!(should_skip_previous_context(&sakura_model, "rpg"));

        let hymt_model = sample_provider(AiProtocol::OpenAiCompatible, "http://127.0.0.1:8080/v1", "HY-MT1.5-7B");
        assert!(should_skip_previous_context(&hymt_model, "rpg"));

        let general_llm = sample_provider(AiProtocol::OpenAiCompatible, "https://api.deepseek.com/v1", "deepseek-chat");
        assert!(!should_skip_previous_context(&general_llm, "rpg"));
        assert!(should_skip_previous_context(&general_llm, "sakura"));

        let items = vec![BatchTranslateItem {
            index: 0,
            original: "行こうか。".into(),
            context: "message".into(),
        }];
        let prev = vec![
            PreviousContextLine { original: "line1".into(), translated: "第一句".into() },
            PreviousContextLine { original: "line2".into(), translated: "第二句".into() },
            PreviousContextLine { original: "line3".into(), translated: "第三句".into() },
            PreviousContextLine { original: "line4".into(), translated: "第四句".into() },
        ];
        let (sys, user) = build_batch_prompts_with_context(
            "翻译RPG",
            "ja",
            "zh-CN",
            &items,
            &HashMap::new(),
            &prev,
        );
        assert!(sys.contains("前文参考"));
        assert!(!sys.contains("第一句"), "must cap previous context to last 3 lines");
        assert!(sys.contains("第二句"));
        assert!(sys.contains("第三句"));
        assert!(sys.contains("第四句"));
        let parsed_user: Value = serde_json::from_str(&user).unwrap();
        assert_eq!(parsed_user.as_object().unwrap().len(), 1);
        assert_eq!(parsed_user["0"], "行こうか。");
    }

    #[tokio::test]
    async fn translate_batch_with_context_omits_context_for_sakura_and_includes_for_general_llm() {
        let captured_sys = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let captured_clone = std::sync::Arc::clone(&captured_sys);
        let (base_url, _hits) = spawn_mock_ai_server(move |_attempt, raw_req| {
            let body = raw_req
                .split_once("\r\n\r\n")
                .map(|(_, b)| b)
                .unwrap_or(raw_req);
            if let Ok(v) = serde_json::from_str::<Value>(body) {
                if let Some(s) = v["messages"][0]["content"].as_str() {
                    captured_clone.lock().unwrap().push(s.to_string());
                }
            }
            (
                200,
                json!({
                    "choices": [{
                        "finish_reason": "stop",
                        "message": { "content": "{\"0\":\"走吧。\"}" }
                    }]
                })
                .to_string(),
            )
        })
        .await;

        let items = vec![BatchTranslateItem {
            index: 0,
            original: "行こうか。".into(),
            context: "message".into(),
        }];
        let prev = vec![PreviousContextLine {
            original: "準備はいい？".into(),
            translated: "准备好了吗？".into(),
        }];

        let general = sample_provider(AiProtocol::OpenAiCompatible, &base_url, "deepseek-chat");
        let _ = translate_batch_with_context(
            &general,
            "sk-test",
            "sys",
            "ja",
            "zh-CN",
            &items,
            &HashMap::new(),
            &prev,
            "rpg",
            true,
        )
        .await
        .unwrap();

        let mut sakura = sample_provider(AiProtocol::OpenAiCompatible, &base_url, "sakura-14b-qwen2.5-v1.0");
        sakura.preset_id = Some("sakura".into());
        let _ = translate_batch_with_context(
            &sakura,
            "",
            "sys",
            "ja",
            "zh-CN",
            &items,
            &HashMap::new(),
            &prev,
            "rpg",
            true,
        )
        .await
        .unwrap();

        let recorded = captured_sys.lock().unwrap();
        assert_eq!(recorded.len(), 2);
        assert!(recorded[0].contains("准备好了吗？"), "general LLM must receive previous context");
        assert!(!recorded[1].contains("准备好了吗？"), "SakuraLLM must skip previous context");
    }

    #[test]
    fn extended_control_codes_protection_and_tiered_check() {
        // Lowercase \n[1], \n<...>, nested \n<\n[1]>, \name[...], \ruby[...], \<, \>, \g, multi-letter plugin codes
        let tokens = extract_control_tokens(
            "\\FFF[stand_01]\\FH[ON]\\AA[N]\\n<\\n[1]>\\n[1]と\\name[プラネッタ]\\ruby[魔術,まじゅつ]\\<\\>\\g",
        );
        assert!(tokens.contains(&"\\FFF[stand_01]".to_string()));
        assert!(tokens.contains(&"\\FH[ON]".to_string()));
        assert!(tokens.contains(&"\\AA[N]".to_string()));
        assert!(tokens.contains(&"\\n<\\n[1]>".to_string()));
        assert!(tokens.contains(&"\\n[1]".to_string()));
        assert!(tokens.contains(&"\\name[...]".to_string()));
        assert!(tokens.contains(&"\\<".to_string()));
        assert!(tokens.contains(&"\\>".to_string()));
        assert!(tokens.contains(&"\\g".to_string()));
        assert!(!tokens.contains(&"\\n".to_string()), "must not misparse \\n[1] or \\n<...> as \\n");

        // Standalone \n in WOLF RPG / literal newline preserved without collision with Ren'Py \n[mom]
        assert_eq!(extract_control_tokens("Hello\\nWorld"), vec!["\\n"]);
        assert_eq!(extract_control_tokens("Line1\\n[mom]"), vec!["\\n", "[mom]"]);

        // Split \n[1] -> \n对[1] MUST be caught as critical corruption
        assert!(check_critical_control_code_corruption(
            "共に冒険をしている少女。\n\\n[1]に絶大な信頼を置いている。",
            "一同冒险的少女。\n\\n对[1]抱有极大的信赖。"
        )
        .is_some());
        assert!(check_critical_control_code_corruption(
            "共に冒険をしている少女。\n\\n[1]に絶大な信頼を置いている。",
            "一同冒险的少女。\n对\\n[1]抱有极大的信赖。"
        )
        .is_none());

        // Translatable \n<プラネッタ> -> \n<普拉涅塔> passes, dropping wrapper fails
        assert!(check_critical_control_code_corruption(
            "\\n<プラネッタ>こんにちは",
            "\\n<普拉涅塔>你好"
        )
        .is_none());
        assert!(check_critical_control_code_corruption(
            "\\n<プラネッタ>こんにちは",
            "普拉涅塔：你好"
        )
        .is_some());

        // Non-fatal timing/pause codes remain warning-only (NOT critical corruption)
        assert!(check_critical_control_code_corruption("まだ...\\.だ...\\^", "还没...呢...").is_none());
        assert!(check_control_token_mismatch("まだ...\\.だ...\\^", "还没...呢...").is_some());

        // Pre-send protection strips leading opaque plugin/namebox tags and normalizes \n[1] -> \N[1], then restores
        let plan1 = protect_control_codes_for_send("共に冒険をしている少女。\n\\n[1]に絶大な信頼を置いている。");
        assert!(plan1.sent_text.contains("\\N[1]"));
        assert!(!plan1.sent_text.contains("\\n[1]"));
        let restored1 = restore_protected_control_codes(&plan1, "一同冒险的少女。\n对\\N[1]抱有极大的信赖。");
        assert_eq!(restored1, "一同冒险的少女。\n对\\n[1]抱有极大的信赖。");

        let plan2 = protect_control_codes_for_send("\\FFF[stand_01]\\FH[ON]\\AA[N]\\n<\\n[1]>おはよう！");
        assert_eq!(plan2.sent_text, "おはよう！");
        let restored2 = restore_protected_control_codes(&plan2, "早安！");
        assert_eq!(restored2, "\\FFF[stand_01]\\FH[ON]\\AA[N]\\n<\\n[1]>早安！");

        let plan3 = protect_control_codes_for_send("\\n<プラネッタ>おはよう！");
        assert_eq!(plan3.sent_text, "\\N<プラネッタ>おはよう！");
        let restored3 = restore_protected_control_codes(&plan3, "\\N<普拉涅塔>早安！");
        assert_eq!(restored3, "\\n<普拉涅塔>早安！");
    }

    #[tokio::test]
    async fn tiered_control_code_enforcement_retries_and_drops_critical_but_warns_nonfatal() {
        let captured_reqs = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let captured_cl = std::sync::Arc::clone(&captured_reqs);
        let (base_url, hits) = spawn_mock_ai_server(move |attempt, raw_req| {
            captured_cl.lock().unwrap().push(raw_req.to_string());
            let content = if attempt == 0 {
                json!({
                    "0": "一同冒险的少女。\n\\n对[1]抱有极大的信赖。",
                    "1": "没有代码了",
                    "2": "还在继续呢",
                    "3": "Planetta",
                    "4": "Satella",
                    "5": "   ",
                })
                .to_string()
            } else {
                // Retry fixes item 0 & 3, still breaks item 1 & 5; item 4 was allowed by glossary
                json!({
                    "0": "一同冒险的少女。\n对\\N[1]抱有极大的信赖。",
                    "1": "依然丢失代码",
                    "3": "普拉涅塔",
                    "5": "",
                })
                .to_string()
            };
            (
                200,
                json!({
                    "choices": [{
                        "finish_reason": "stop",
                        "message": { "content": content }
                    }]
                })
                .to_string(),
            )
        })
        .await;

        let provider = sample_provider(AiProtocol::OpenAiCompatible, &base_url, "deepseek-chat");
        let items = vec![
            BatchTranslateItem {
                index: 0,
                original: "共に冒険をしている少女。\n\\n[1]に絶大な信頼を置いている。".into(),
                context: "drawTextEx".into(),
            },
            BatchTranslateItem {
                index: 1,
                original: "HPが%1回復した".into(),
                context: "message".into(),
            },
            BatchTranslateItem {
                index: 2,
                original: "まだ\\.続く\\^".into(),
                context: "message".into(),
            },
            BatchTranslateItem {
                index: 3,
                original: "プラネッタ".into(),
                context: "drawText".into(),
            },
            BatchTranslateItem {
                index: 4,
                original: "サテラ".into(),
                context: "drawText".into(),
            },
            BatchTranslateItem {
                index: 5,
                original: "\\FFF[stand_01]おはよう！".into(),
                context: "message".into(),
            },
        ];
        let mut glossary = HashMap::new();
        glossary.insert("サテラ".to_string(), "Satella".to_string());

        let out = translate_batch_with_context(
            &provider,
            "sk-test",
            "sys",
            "ja",
            "zh-CN",
            &items,
            &glossary,
            &[],
            "rpg",
            true,
        )
        .await
        .unwrap();

        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 2);
        let reqs = captured_reqs.lock().unwrap();
        assert!(
            reqs[0].contains("\\\\N[1]"),
            "pre-send protection must disambiguate lowercase \\n[1] to \\N[1] before sending"
        );
        assert_eq!(
            out.translations.get(&0).map(String::as_str),
            Some("一同冒险的少女。\n对\\n[1]抱有极大的信赖。")
        );
        assert!(
            !out.translations.contains_key(&1),
            "corrupted critical placeholder %1 must be rejected/dropped after retry"
        );
        assert_eq!(
            out.translations.get(&2).map(String::as_str),
            Some("还在继续呢"),
            "non-fatal timing/pause codes must stay accepted"
        );
        assert!(
            out.warnings.contains_key(&2),
            "missing non-fatal timing/pause codes must remain warning-only"
        );
        assert_eq!(
            out.translations.get(&3).map(String::as_str),
            Some("普拉涅塔"),
            "romanized Japanese name Planetta must be retried into Chinese"
        );
        assert_eq!(
            out.translations.get(&4).map(String::as_str),
            Some("Satella"),
            "explicit term_glossary entry must override anti-romanization guard"
        );
        assert!(
            !out.translations.contains_key(&5),
            "empty LLM body with stripped opaque prefix must be rejected instead of writing bare prefix"
        );
    }

    #[test]
    fn adversarial_control_codes_romanization_and_ui_brackets_regressions() {
        // 1) Mixed JP + Latin acronym must NOT bypass anti-romanization guard
        assert_eq!(
            check_translation_quality_issue(
                "プラネッタのHPが50回復した！",
                "Planetta的HP恢复了50！",
                "zh-CN",
                "message",
                true
            ),
            Some("japanese_romanized_name_mixed")
        );
        assert_eq!(
            check_translation_quality_issue(
                "プラネッタのHPが50回復した！",
                "普拉涅塔的HP恢复了50！",
                "zh-CN",
                "message",
                true
            ),
            None
        );
        // Pure kanji Japanese name romanized to Latin must be caught
        assert_eq!(
            check_translation_quality_issue("田中太郎", "Tanaka Taro", "zh-CN", "speaker", true),
            Some("japanese_romanized_name")
        );
        // All-caps >4 or CamelCase romanized name mixed with Chinese must be caught
        assert_eq!(
            check_translation_quality_issue("プラネッタの服", "PLANETTA的衣服", "zh-CN", "drawText", true),
            Some("japanese_romanized_name_mixed")
        );
        assert_eq!(
            check_translation_quality_issue("マクラウドの服", "McLeod的衣服", "zh-CN", "drawText", true),
            Some("japanese_romanized_name_mixed")
        );
        // Existing Latin word in source stays allowed
        assert_eq!(
            check_translation_quality_issue("サテラ(Satella)の服", "Satella的衣服", "zh-CN", "drawText", true),
            None
        );

        // 2) RGSS Actors:1.name context recognized; .description/.note excluded
        assert!(is_standalone_speaker_context("Actors:1.name"));
        assert!(!is_standalone_speaker_context("Actors:1.description"));
        assert!(!is_standalone_speaker_context("Actors:1.note"));

        // 3) Case-insensitive wrappers & nested standard RPG Maker codes
        assert!(check_critical_control_code_corruption(
            "\\N<プラネッタ>こんにちは",
            "\\n<普拉涅塔>你好"
        )
        .is_none());
        assert!(check_critical_control_code_corruption(
            "\\n<\\C[2]\\n[1]>おはよう",
            "\\N<\\c[2]\\N[1]>早安"
        )
        .is_none());
        assert!(check_critical_control_code_corruption(
            "\\n[\\V[1]]の剣",
            "\\N[\\v[1]]之剑"
        )
        .is_none());
        // Duplicate critical token count mismatch MUST be rejected
        assert!(check_critical_control_code_corruption(
            "\\n[1]と\\n[1]の約束",
            "\\n[1]的约定"
        )
        .is_some());
        // Plugin command with digit in command name (\F1[smile])
        assert_eq!(
            extract_control_tokens("\\F1[smile]おはよう"),
            vec!["\\F1[smile]"]
        );
        let plan_f1 = protect_control_codes_for_send("\\F1[smile]\\FH[ON]\nおはよう");
        assert_eq!(plan_f1.leading_prefix, "\\F1[smile]\\FH[ON]\n");
        assert_eq!(plan_f1.sent_text, "おはよう");
        assert_eq!(
            restore_protected_control_codes(&plan_f1, "早安"),
            "\\F1[smile]\\FH[ON]\n早安"
        );
        // Nested \n[\V[1]] pre-send normalization & restore
        let plan_nested = protect_control_codes_for_send("\\n[\\V[1]]の剣");
        assert_eq!(plan_nested.sent_text, "\\N[\\V[1]]の剣");
        assert_eq!(
            restore_protected_control_codes(&plan_nested, "\\N[\\V[1]]的剑"),
            "\\n[\\V[1]]的剑"
        );
        // Empty LLM response with stripped prefix must NOT turn into bare prefix-only translation
        let plan_empty = protect_control_codes_for_send("\\FFF[stand_01]こんにちは");
        assert_eq!(restore_protected_control_codes(&plan_empty, "   "), "");
        assert_eq!(
            check_translation_quality_issue(
                "\\FFF[stand_01]こんにちは",
                "\\FFF[stand_01]",
                "zh-CN",
                "message",
                true
            ),
            Some("empty_translated_body")
        );

        // 4) Non-Ren'Py plain UI brackets like [Quest], [Boss], [Press Enter] must NOT be rejected;
        //    Ren'Py contexts must still enforce [Name] strictly.
        assert_eq!(
            check_translation_quality_issue(
                "[Quest] Defeat the slime",
                "[任务] 击败史莱姆",
                "zh-CN",
                "drawText",
                false
            ),
            None
        );
        assert_eq!(
            check_translation_quality_issue(
                "[Press Enter] to continue",
                "【按回车】继续",
                "zh-CN",
                "drawText",
                false
            ),
            None
        );
        assert_eq!(
            check_translation_quality_issue(
                "Hello [Name]",
                "你好 [名字]",
                "zh-CN",
                "renpy.text",
                false
            ),
            Some("markup_corruption")
        );
        // Non-zh target languages still enforce critical control-code corruption
        assert_eq!(
            check_translation_quality_issue(
                "\\n[1]の剣",
                "\\n sword [1]",
                "en",
                "message",
                false
            ),
            Some("critical_control_code_corruption")
        );
        assert_eq!(
            check_translation_quality_issue(
                "HP recovered by %s",
                "HPが回復した",
                "ja",
                "message",
                false
            ),
            Some("critical_control_code_corruption")
        );
    }

    #[test]
    fn audit24_extra_occurrence_of_an_existing_placeholder_is_corruption() {
        let original = r"%s found \V[1] items";
        let duplicate = r"%s 找到了 %s 个物品，数量为 \V[1]";
        assert!(check_critical_control_code_corruption(original, r"%s 找到了 \V[1] 个物品").is_none());
        assert!(
            check_critical_control_code_corruption(original, duplicate).is_some(),
            "extra placeholder accepted, quality={:?}, warning={:?}",
            check_translation_quality_issue(original, duplicate, "zh-CN", "message", false),
            check_control_token_mismatch(original, duplicate),
        );
    }

    #[test]
    fn audit24_bidirectional_control_code_counts_and_nested_codes() {
        // Valid reordering passes
        assert!(check_critical_control_code_corruption(
            r"%s has \V[1] and \N[\V[2]]",
            r"\N[\V[2]] 拥有 \V[1] 个 %s"
        )
        .is_none());
        // Case-insensitive match on standard codes passes
        assert!(check_critical_control_code_corruption(r"\n[1]!", r"\N[1]！").is_none());
        // Extra \V[1] rejected
        assert!(check_critical_control_code_corruption(
            r"\V[1] items",
            r"\V[1] and \v[1] items"
        )
        .is_some());
        // Extra nested \V[1] rejected
        assert!(check_critical_control_code_corruption(
            r"\N[\V[1]]",
            r"\N[\V[1]] \V[1]"
        )
        .is_some());
        // Extra \name[...] wrapper rejected
        assert!(check_critical_control_code_corruption(
            r"\name[Alice] hi",
            r"\name[Alice] \name[Bob] 你好"
        )
        .is_some());
        // Extra {0} and [player] rejected when present in original
        assert!(check_critical_control_code_corruption(
            "Hello {0}",
            "{0} 你好 {0}"
        )
        .is_some());
        assert!(check_critical_control_code_corruption(
            "Hello [player]",
            "[player] 你好 [player]"
        )
        .is_some());
    }

    #[test]
    fn audit24_non_renpy_ui_label_next_to_variable_survives_dictionary_cleanup() {
        use crate::translation::{
            prune_polluted_single_char_entries, TranslationEntry, TranslationProject,
            TranslationStatus,
        };
        let original = "[Quest] Welcome, [player]";
        let translated = "[任务] 欢迎，[player]";
        let mut proj = TranslationProject::new("audit24", "Mixed");
        proj.entries.push(TranslationEntry {
            original: original.into(),
            translated: translated.into(),
            context: "drawText".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        let changes = prune_polluted_single_char_entries(&mut proj);
        let current = proj.entries.first().map(|e| e.translated.as_str());
        assert_eq!(
            current,
            Some(translated),
            "cleanup changed {changes} entries, markup check={:?}",
            check_renpy_markup_safety(original, translated, false),
        );
        assert!(check_renpy_markup_safety(original, translated, true).is_some());

        // Non-Ren'Py `{任务} {0}` survives cleanup symmetrically
        let brace_orig = "Notice {0}";
        let brace_tr = "{任务} {0} 通知";
        assert!(check_renpy_markup_safety(brace_orig, brace_tr, false).is_none());
        assert!(check_renpy_markup_safety(brace_orig, brace_tr, true).is_some());
        assert!(try_repair_renpy_markup_for_mode(original, translated, false).is_none());
    }

    #[test]
    fn review24_strict_renpy_interpolations_preserve_counts_even_for_uppercase_names() {
        let original = "Hello [Name]";
        let translated = "你好 [Name] [Name]";
        assert!(check_renpy_markup_safety(original, "你好 [Name]", true).is_none());
        let quality = check_translation_quality_issue(
            original, translated, "zh-CN", "renpy.say", false,
        );
        assert!(
            quality.is_some(),
            "duplicated Ren'Py interpolation accepted, strict={:?}, critical={:?}",
            check_renpy_markup_safety(original, translated, true),
            check_critical_control_code_corruption(original, translated),
        );
    }

    #[test]
    fn review24_strict_renpy_counts_reorder_nested_tags_repair_and_heal() {
        // Dropped duplicate
        assert!(check_renpy_markup_safety("[Name] met [Name]", "[Name] 见到了", true).is_some());
        // Valid reorder
        assert!(check_renpy_markup_safety("[First] met [Second]", "[Second] 见到了 [First]", true).is_none());
        // Nested bracket and >32-char bracket mismatch
        assert!(check_renpy_markup_safety("Got [items[0]]", "获得了 [items[0]] [items[0]]", true).is_some());
        let long_orig = "Value [very_long_variable_name_exceeding_32_chars]";
        let long_dup = "值 [very_long_variable_name_exceeding_32_chars] [very_long_variable_name_exceeding_32_chars]";
        assert!(check_renpy_markup_safety(long_orig, long_dup, true).is_some());
        // Tag count mismatch
        assert!(
            check_renpy_markup_safety("{color=#f00}Hi{/color}", "{color=#f00}{color=#f00}嗨{/color}", true)
                .is_some()
        );
        // Count-aware repair
        assert_eq!(
            try_repair_renpy_markup_for_mode("[Name] and [Name]", "[Name] 和 [名字]", true).as_deref(),
            Some("[Name] 和 [Name]")
        );
        // Self-heal checks unlocked Machine Ren'Py entries while preserving locked & non-Ren'Py `[任务] [player]`.
        use crate::translation::{
            heal_corrupted_control_code_entries, TranslationEntry, TranslationProject,
            TranslationStatus,
        };
        let mut proj = TranslationProject::new("heal-r6", "HealR6");
        proj.entries.push(TranslationEntry {
            original: "Hello [Name]".into(),
            translated: "你好 [Name] [Name]".into(),
            context: "renpy.say".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "[Name] and [Name]".into(),
            translated: "[Name] 和 [名字]".into(),
            context: "renpy.say".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "Locked [Name]".into(),
            translated: "锁定 [Name] [Name]".into(),
            context: "renpy.say".into(),
            status: TranslationStatus::Machine,
            locked: true,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "[Quest] Welcome, [player]".into(),
            translated: "[任务] 欢迎，[player]".into(),
            context: "drawText".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        let healed = heal_corrupted_control_code_entries(&mut proj);
        assert_eq!(healed, 2);
        assert_eq!(proj.entries[0].translated, "");
        assert_eq!(proj.entries[0].status, TranslationStatus::Untranslated);
        assert_eq!(proj.entries[1].translated, "[Name] 和 [Name]");
        assert_eq!(proj.entries[1].status, TranslationStatus::Machine);
        assert_eq!(proj.entries[2].translated, "锁定 [Name] [Name]");
        assert_eq!(proj.entries[3].translated, "[任务] 欢迎，[player]");
    }

    #[test]
    fn commit1_prompt_gating_glossary_bypass_names_and_roster_checks() {
        // 1. Pure-EN prompt gates anti-romaji lecture & swaps PRESERVE_NAMES_PROMPT_RULE
        let en_items = vec![
            BatchTranslateItem {
                index: 0,
                original: "Mimikami".into(),
                context: "renpy.who".into(),
            },
            BatchTranslateItem {
                index: 1,
                original: "I met Camila and Professor Burke at Shibuya.".into(),
                context: "renpy.say".into(),
            },
        ];
        let mut glossary = HashMap::new();
        glossary.insert("dean".into(), "dean".into());
        glossary.insert("shibuya".into(), "Shibuya".into());
        let roster = vec![
            "Camila".to_string(),
            "Professor Burke".to_string(),
            "Dean".to_string(),
            "Grace".to_string(),
        ];
        let (sys_en, _) = build_batch_prompts_with_context_and_roster(
            PRESERVE_NAMES_PROMPT_RULE,
            "auto",
            "zh-CN",
            &en_items,
            &glossary,
            &[],
            &roster,
            true,
        );
        assert!(sys_en.contains(PRESERVE_NAMES_FOREIGN_ONLY_RULE));
        assert!(!sys_en.contains(PRESERVE_NAMES_PROMPT_RULE));
        assert!(!sys_en.contains("严禁改写为英文/罗马音名字"));
        assert!(sys_en.contains("本批为非日文文本"));
        assert!(sys_en.contains("说话人/角色名条目提示：键 0"));
        assert!(sys_en.contains("Camila"));
        assert!(sys_en.contains("Professor Burke"));
        // Case-insensitive glossary match
        assert!(sys_en.contains("shibuya => Shibuya"));
        // Rule 3 no longer assumes 日文名 on non-JA batch
        assert!(!sys_en.contains("\\n<日文名>"));

        // JA batch keeps anti-romaji rule
        let ja_items = vec![BatchTranslateItem {
            index: 0,
            original: "プラネッタが来た。".into(),
            context: "drawText".into(),
        }];
        let (sys_ja, _) = build_batch_prompts_with_context_and_roster(
            PRESERVE_NAMES_PROMPT_RULE,
            "auto",
            "zh-CN",
            &ja_items,
            &HashMap::new(),
            &[],
            &[],
            true,
        );
        assert!(sys_ja.contains(PRESERVE_NAMES_PROMPT_RULE));
        assert!(sys_ja.contains("严禁改写为英文/罗马音名字"));

        // 2. Deterministic sorted 50-term cap
        let mut big_glossary = HashMap::new();
        let mut big_text = String::new();
        for i in 0..60 {
            let k = format!("term_{i:02}");
            big_glossary.insert(k.clone(), format!("术语{i:02}"));
            big_text.push_str(&format!("{k} "));
        }
        let big_items = vec![BatchTranslateItem {
            index: 0,
            original: big_text,
            context: "renpy.say".into(),
        }];
        let (sys_cap, _) = build_batch_prompts("p", "en", "zh-CN", &big_items, &big_glossary);
        assert!(sys_cap.contains("term_00 => 术语00"));
        assert!(sys_cap.contains("term_49 => 术语49"));
        assert!(!sys_cap.contains("term_50 => 术语50"));

        // 3. Glossary identity bypass FIRST (case-insensitive)
        let mut id_gloss = HashMap::new();
        id_gloss.insert("dean".into(), "Dean".into());
        id_gloss.insert("daddy".into(), "daddy".into());
        assert_eq!(
            check_translation_quality_issue_with_glossary(
                "Dean",
                "Dean",
                "zh-CN",
                "renpy.who",
                true,
                Some(&id_gloss)
            ),
            None
        );
        assert_eq!(
            check_translation_quality_issue_with_glossary(
                "Daddy",
                "Daddy",
                "zh-CN",
                "renpy.who",
                true,
                Some(&id_gloss)
            ),
            None
        );

        // 4. Stripped-body echo & Ren'Py >32-char / capitalized interpolations
        assert_eq!(
            check_translation_quality_issue_with_glossary(
                "{color=#c55ffc}Camila{/color} [persistent.NameLucy!c] [rew_camila_unlocked_sum] [MC]",
                "{color=#c55ffc}Camila{/color} [persistent.NameLucy!c] [rew_camila_unlocked_sum] [MC]",
                "zh-CN",
                "renpy.text",
                true,
                None
            ),
            None
        );
        let long_interp = "[very_long_persistent_character_variable_name_over_32_chars]";
        assert_eq!(
            check_translation_quality_issue_with_glossary(
                &format!("Hello world {long_interp}"),
                &format!("Hello world {long_interp}"),
                "zh-CN",
                "renpy.say",
                true,
                None
            ),
            Some("untranslated_echo")
        );
        assert!(looks_like_standalone_person_name_in_context(
            "{color=#c55ffc}Camila{/color} [Name]",
            "renpy.text"
        ));

        // 5. Proper names: Cyrillic, accented Latin, 1-3 word, paired, ALL-CAPS
        for name in [
            "Иван",
            "Анна Петрова",
            "Chloé Laurent",
            "Mary Jane Watson",
            "ISABELLA / JILL",
            "ISABELLA",
            "ALEXANDER",
            "Nana Takahashi",
            "Emily Baker",
            "Tim Cook",
            "Son Goku",
            "Dean Winchester",
            "Guy Pearce",
            "Mimikami",
        ] {
            assert!(
                looks_like_standalone_person_name(name),
                "expected proper name: {name}"
            );
        }
        // Kinship / title / descriptive speakers MUST still translate
        for role in [
            "Daddy",
            "Father",
            "Uncle",
            "King Arthur",
            "Prince Charming",
            "Professor Burke",
            "Cafeteria worker",
            "Prep pledger",
            "Random Thot",
            "Hot Gyaru",
            "START",
            "PAUSE",
            "LOCKED",
        ] {
            assert!(
                !looks_like_standalone_person_name(role),
                "expected non-proper-name: {role}"
            );
        }

        // 6. Missing speaker contexts
        for ctx in [
            "Map001.E1 char",
            "event chara",
            "srpg.unit.name",
            "srpg.npc.name",
            "srpg.map.getenemylist",
            "srpg.map.getallylist",
            "srpg.restarea.getallylist",
            "actor.name",
            "Map001.E2 change_actor_name",
        ] {
            assert!(
                is_standalone_speaker_context(ctx),
                "expected speaker ctx: {ctx}"
            );
        }

        // 7. In-sentence roster, Title+Name tail, and ambiguous-word checks
        assert_eq!(
            check_preserved_name_violation(
                "I met Camila yesterday.",
                "我昨天遇到了卡米拉。",
                "zh-CN",
                "renpy.say",
                true,
                &roster,
                None,
            ),
            vec!["Camila".to_string()]
        );
        assert!(check_preserved_name_violation(
            "I met Camila yesterday.",
            "我昨天遇到了Camila。",
            "zh-CN",
            "renpy.say",
            true,
            &roster,
            None,
        )
        .is_empty());
        // Title + Name tail ("Professor Burke" -> "Burke")
        assert_eq!(
            check_preserved_name_violation(
                "Talk to Professor Burke.",
                "去找伯克教授吧。",
                "zh-CN",
                "renpy.say",
                true,
                &roster,
                None,
            ),
            vec!["Burke".to_string()]
        );
        assert!(check_preserved_name_violation(
            "Talk to Professor Burke.",
            "去找Burke教授吧。",
            "zh-CN",
            "renpy.say",
            true,
            &roster,
            None,
        )
        .is_empty());
        // Ambiguous single word skipped in-sentence unless identity-locked in glossary
        assert!(check_preserved_name_violation(
            "Show some grace to the dean.",
            "对院长宽容一点。",
            "zh-CN",
            "renpy.say",
            true,
            &roster,
            None,
        )
        .is_empty());
        assert_eq!(
            check_preserved_name_violation(
                "Ask Dean now.",
                "现在去问院长。",
                "zh-CN",
                "renpy.say",
                true,
                &roster,
                Some(&id_gloss),
            ),
            vec!["Dean".to_string()]
        );
        // Explicit translation override in term_glossary skips preservation check
        let mut override_gloss = HashMap::new();
        override_gloss.insert("Camila".into(), "卡米拉".into());
        assert!(check_preserved_name_violation(
            "I met Camila yesterday.",
            "我昨天遇到了卡米拉。",
            "zh-CN",
            "renpy.say",
            true,
            &roster,
            Some(&override_gloss),
        )
        .is_empty());
        // Wrapped standalone roster match
        assert_eq!(
            check_preserved_name_violation(
                "{color=#c55ffc}Camila{/color} [rew_camila_unlocked_sum]",
                "{color=#c55ffc}卡米拉{/color} [rew_camila_unlocked_sum]",
                "zh-CN",
                "renpy.text",
                true,
                &roster,
                None,
            ),
            vec!["Camila".to_string()]
        );
        assert!(is_standalone_roster_match(
            "{color=#c55ffc}Camila{/color} [rew_camila_unlocked_sum]",
            "renpy.text",
            &roster
        ));
    }

    #[tokio::test]
    async fn translate_batch_with_roster_retries_and_preserves_standalone_verbatim() {
        let (base_url, calls) = spawn_mock_ai_server(move |idx, _body| {
            if idx == 0 {
                (
                    200,
                    r#"{"choices":[{"message":{"content":"{\"0\":\"卡米拉\",\"1\":\"我见到了卡米拉。\"}"}}]}"#.to_string(),
                )
            } else {
                // Simulate LLM fixing in-sentence name while stubbornly translating standalone Camila
                (
                    200,
                    r#"{"choices":[{"message":{"content":"{\"0\":\"卡米拉\",\"1\":\"我见到了Camila。\"}"}}]}"#.to_string(),
                )
            }
        })
        .await;
        let provider = sample_provider(AiProtocol::OpenAiCompatible, &base_url, "mock-model");
        let items = vec![
            BatchTranslateItem {
                index: 0,
                original: "Camila".into(),
                context: "renpy.text".into(),
            },
            BatchTranslateItem {
                index: 1,
                original: "I saw Camila.".into(),
                context: "renpy.say".into(),
            },
        ];
        let roster = vec!["Camila".to_string()];
        let out = translate_batch_with_roster(
            &provider,
            "sk-test",
            PRESERVE_NAMES_PROMPT_RULE,
            "auto",
            "zh-CN",
            &items,
            &HashMap::new(),
            &[],
            "rpg",
            true,
            &roster,
        )
        .await
        .unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert_eq!(out.translations.get(&0).map(String::as_str), Some("Camila"));
        assert_eq!(
            out.translations.get(&1).map(String::as_str),
            Some("我见到了Camila。")
        );
    }

    #[test]
    fn review_fixes_unicode_case_ambiguity_and_title_tail() {
        // 1. Unicode case-folding for Cyrillic and accented Latin names
        assert!(eq_ignore_case_unicode("Иван", "иван"));
        assert!(eq_ignore_case_unicode("Chloé Laurent", "CHLOÉ LAURENT"));
        let mut gloss = HashMap::new();
        gloss.insert("иван".to_string(), "Иван".to_string());
        gloss.insert("chloé laurent".to_string(), "Chloé Laurent".to_string());
        assert_eq!(
            check_translation_quality_issue_with_glossary(
                "Иван",
                "Иван",
                "zh-CN",
                "renpy.text",
                true,
                Some(&gloss),
            ),
            None
        );
        assert_eq!(
            check_translation_quality_issue_with_glossary(
                "Chloé Laurent",
                "CHLOÉ LAURENT",
                "zh-CN",
                "renpy.text",
                true,
                Some(&gloss),
            ),
            None
        );
        let roster = vec![
            "Иван".to_string(),
            "Chloé Laurent".to_string(),
            "Summer".to_string(),
            "Hope".to_string(),
            "Grace".to_string(),
            "Camila".to_string(),
        ];
        assert!(is_standalone_roster_match_for_context(
            "иван",
            "renpy.text",
            &roster,
            Some(&gloss),
        ));
        assert!(is_standalone_roster_match_for_context(
            "CHLOÉ LAURENT",
            "renpy.menu",
            &roster,
            Some(&gloss),
        ));

        // 2. Ambiguous common English words in roster are NOT hard-matched in non-speaker contexts
        //    unless explicitly identity-locked in term_glossary.
        assert!(!is_standalone_roster_match_for_context(
            "Summer",
            "renpy.menu",
            &roster,
            None,
        ));
        assert!(!is_standalone_roster_match_for_context(
            "Hope",
            "renpy.text",
            &roster,
            None,
        ));
        assert!(is_standalone_roster_match_for_context(
            "Grace",
            "renpy.who",
            &roster,
            None,
        ));
        let mut grace_gloss = HashMap::new();
        grace_gloss.insert("Grace".to_string(), "Grace".to_string());
        assert!(is_standalone_roster_match_for_context(
            "Grace",
            "renpy.menu",
            &roster,
            Some(&grace_gloss),
        ));
        assert!(!is_standalone_roster_match_for_context(
            "Summer / Hope",
            "renpy.menu",
            &roster,
            None,
        ));
        assert!(is_standalone_roster_match_for_context(
            "Hope / Camila",
            "renpy.menu",
            &roster,
            None,
        ));

        // 3. Title + Name tail extraction (including Dr. with trailing dot)
        assert_eq!(
            extract_title_name_tail("Professor Burke").as_deref(),
            Some("Burke")
        );
        assert_eq!(extract_title_name_tail("Dr. Smith").as_deref(), Some("Smith"));
    }

    #[test]
    fn renpy_escaped_double_brackets_and_braces_control_tokens_markup_prompt_and_repair() {
        // 1. parse_control_tokens_into / check_critical_control_code_corruption skip [[, {{, \[
        for orig in [
            "[[CLICK!]",
            "[[Yay!]",
            "[[beep]",
            "{{ok}",
            r"\[CLICK!]",
            "[[We want you! {b}Yay!{/b}]",
        ] {
            let toks = extract_control_tokens(orig);
            assert!(
                !toks.iter().any(|t| t.starts_with('[') || t == "{{ok}"),
                "unexpected control token for {orig:?}: {toks:?}"
            );
        }
        assert_eq!(
            check_critical_control_code_corruption("[[CLICK!]", "[[点击！]"),
            None
        );
        assert_eq!(
            check_critical_control_code_corruption("[[beep]", "[[哔！]"),
            None
        );
        assert_eq!(
            check_critical_control_code_corruption("{{ok}", "{{好的}"),
            None
        );
        assert_eq!(
            check_critical_control_code_corruption(r"\[CLICK!]", r"\[点击！]"),
            None
        );
        // [[[player_name]] still extracts [player_name] as critical
        assert!(
            check_critical_control_code_corruption("[[[player_name]]", "[[名字]").is_some()
        );
        assert_eq!(
            check_critical_control_code_corruption("[[[player_name]]", "[[[player_name]]"),
            None
        );
        // [[We want you! {b}Yay!{/b}] still requires {b} and {/b}
        assert_eq!(
            check_critical_control_code_corruption(
                "[[We want you! {b}Yay!{/b}]",
                "[[我们要你！{b}耶！{/b}]"
            ),
            None
        );
        assert!(check_critical_control_code_corruption(
            "[[We want you! {b}Yay!{/b}]",
            "[[我们要你！耶！]"
        )
        .is_some());

        // 2. strip_control_tokens_keep_wrapper_text_for_mode preserves [[, {{, \[ regardless of is_renpy
        for is_renpy in [false, true] {
            let s1 = strip_control_tokens_keep_wrapper_text_for_mode(
                "[[We want you! Yay!]",
                true,
                is_renpy,
            );
            assert!(s1.contains("We want you! Yay!"), "is_renpy={is_renpy}: {s1:?}");
            let s2 = strip_control_tokens_keep_wrapper_text_for_mode("{{ok}", true, is_renpy);
            assert!(s2.contains("ok"), "is_renpy={is_renpy}: {s2:?}");
            let s3 = strip_control_tokens_keep_wrapper_text_for_mode(r"\[CLICK!]", true, is_renpy);
            assert!(s3.contains("[CLICK!]"), "is_renpy={is_renpy}: {s3:?}");
            let s4 = strip_control_tokens_keep_wrapper_text_for_mode(
                "[[We want you!]]",
                true,
                is_renpy,
            );
            assert!(s4.contains("We want you!"), "is_renpy={is_renpy}: {s4:?}");
        }

        // 3. parse_renpy_markup separates unclosed open vs stray close and counts escaped doubles
        let info_br = parse_renpy_markup("[[We want you! {b}Yay!{/b}]", false);
        assert_eq!(info_br.escaped_double_brackets, 1);
        assert_eq!(info_br.escaped_double_braces, 0);
        assert!(!info_br.unclosed_open_brackets);
        assert!(info_br.stray_close_brackets);
        assert!(!info_br.unclosed_open_braces);
        assert_eq!(info_br.tags, vec!["{b}", "{/b}"]);
        assert!(info_br.brackets.is_empty());

        let info_unclosed = parse_renpy_markup("[[Hello] [unclosed", false);
        assert!(info_unclosed.unclosed_open_brackets);
        assert!(check_renpy_markup_safety("[[Hello]", "[[你好] [未闭合", true).is_some());
        assert_eq!(
            try_repair_renpy_markup_for_mode("[[Hello]", "[[你好] [未闭合", true),
            None
        );

        let info_brace = parse_renpy_markup("{{ok}", false);
        assert_eq!(info_brace.escaped_double_braces, 1);
        assert_eq!(info_brace.stray_close_braces, 1);
        assert!(!info_brace.unclosed_open_braces);
        assert!(check_renpy_markup_safety("{{ok}", "{{好} {未闭合", true).is_some());

        // 4. try_repair_renpy_markup_for_mode auto-doubles collapsed [[ / {{ and re-exposes inner tags
        assert_eq!(
            try_repair_renpy_markup_for_mode(
                "[[We want you! {b}Yay!{/b}]",
                "[我们要你！{b}耶！{/b}]",
                true
            )
            .as_deref(),
            Some("[[我们要你！{b}耶！{/b}]")
        );
        // Collapsed [[ AND swapped inner tag {i}->{b}
        assert_eq!(
            try_repair_renpy_markup_for_mode(
                "[[We want you! {b}Yay!{/b}]",
                "[我们要你！{i}耶！{/i}]",
                true
            )
            .as_deref(),
            Some("[[我们要你！{b}耶！{/b}]")
        );
        // Collapsed {{ -> {
        assert_eq!(
            try_repair_renpy_markup_for_mode("{{ok}", "{好}", true).as_deref(),
            Some("{{好}")
        );
        // Multiple collapsed [[ with matching deficit
        assert_eq!(
            try_repair_renpy_markup_for_mode("[[A] [[B]", "[甲] [乙]", true).as_deref(),
            Some("[[甲] [[乙]")
        );
        // Nested [[{{foo}] collapsed on both delimiters
        assert_eq!(
            try_repair_renpy_markup_for_mode("[[{{foo}]", "[{甲}]", true).as_deref(),
            Some("[[{{甲}]")
        );
        // Existing [[ preserved while another duplicate [a] is collapsed
        assert_eq!(
            try_repair_renpy_markup_for_mode("[[a] [[b]", "[[a] [b]", true).as_deref(),
            Some("[[a] [[b]")
        );
        assert_eq!(
            try_repair_renpy_markup_for_mode("[[a] [[a]", "[[a] [a]", true).as_deref(),
            Some("[[a] [[a]")
        );
        // Never absorb hallucinated extra variables when extra_br.len() > deficit
        assert_eq!(
            try_repair_renpy_markup_for_mode("[[Hello]", "[你好] [player]", true),
            None
        );
        // Never auto-double when there is no [[ deficit
        assert_eq!(
            try_repair_renpy_markup_for_mode("[[Hello]", "[[你好] [player]", true),
            None
        );
        assert_eq!(
            try_repair_renpy_markup_for_mode("Hello", "[player]", true),
            None
        );
        // Never auto-double in non-strict mode
        assert_eq!(
            try_repair_renpy_markup_for_mode("[[We want you!]", "[我们要你！]", false),
            None
        );
        // Collapsed [[ with missing real [player] fails re-verify
        assert_eq!(
            try_repair_renpy_markup_for_mode("[[A] [player]", "[甲]", true),
            None
        );
        // Collapsed {{ with hallucinated extra tag fails deficit check
        assert_eq!(
            try_repair_renpy_markup_for_mode("{{ok}", "{好} {b}", true),
            None
        );
        // Missing {b} inside collapsed [[ fails re-verify
        assert_eq!(
            try_repair_renpy_markup_for_mode(
                "[[We want you! {b}Yay!{/b}]",
                "[我们要你！耶！]",
                true
            ),
            None
        );

        // 5. Conditional prompt injection when batch contains [[ or {{
        let plain_items = vec![BatchTranslateItem {
            index: 0,
            original: "Hello [player]".into(),
            context: "renpy.say".into(),
        }];
        let (sys_plain, _) = build_batch_prompts("p", "en", "zh-CN", &plain_items, &HashMap::new());
        assert!(!sys_plain.contains("转义方括号/花括号提示"));

        let esc_br_items = vec![BatchTranslateItem {
            index: 0,
            original: "[[We want you! {b}Yay!{/b}]".into(),
            context: "renpy.say".into(),
        }];
        let (sys_br, _) = build_batch_prompts("p", "en", "zh-CN", &esc_br_items, &HashMap::new());
        assert!(sys_br.contains("转义方括号/花括号提示"));
        assert!(sys_br.contains("[["));

        let esc_brace_items = vec![BatchTranslateItem {
            index: 0,
            original: "{{ok}".into(),
            context: "renpy.say".into(),
        }];
        let (sys_brace, _) =
            build_batch_prompts("p", "en", "zh-CN", &esc_brace_items, &HashMap::new());
        assert!(sys_brace.contains("转义方括号/花括号提示"));
        assert!(sys_brace.contains("{{"));
    }

    #[test]
    fn prompt_gating_and_standalone_literal_escape_validation() {
        // 1. general preset no longer primes \N[1] / \n
        let presets = crate::ai_providers::builtin_prompt_presets();
        let general = presets.iter().find(|p| p.id == "general").unwrap();
        assert!(!general.system_prompt.contains("\\N[1]"));
        assert!(!general.system_prompt.contains("\\n"));
        assert!(general
            .system_prompt
            .contains("全部控制符、变量占位符、文本标签与原有换行"));

        // 2. Prompt gating: no backslash -> zero RPG Maker / \n priming
        let no_bs_items = vec![BatchTranslateItem {
            index: 0,
            original: "Thank you, [player_name]-kun!".into(),
            context: "renpy.say".into(),
        }];
        let (sys_no_bs, _) =
            build_batch_prompts("p", "en", "zh-CN", &no_bs_items, &HashMap::new());
        assert!(!sys_no_bs.contains("\\N[1]"));
        assert!(!sys_no_bs.contains("\\n[1]"));
        assert!(!sys_no_bs.contains("\\n<"));
        assert!(!sys_no_bs.contains("\\name["));
        assert!(!sys_no_bs.contains("\\n"));
        assert!(sys_no_bs.contains("[var]"));
        assert!(sys_no_bs.contains("反斜杠控制符"));

        // 3. Prompt gating: real LF without literal \n -> appends double-escape warning without literal \n token
        let real_lf_items = vec![BatchTranslateItem {
            index: 0,
            original: "Line1\nLine2".into(),
            context: "renpy.say".into(),
        }];
        let (sys_lf, _) =
            build_batch_prompts("p", "en", "zh-CN", &real_lf_items, &HashMap::new());
        assert!(sys_lf.contains("JSON 真实换行符"));
        assert!(!sys_lf.contains("\\n"));
        assert!(!sys_lf.contains("\\N[1]"));

        // 4. Prompt gating: backslash without name tag -> RPG Maker examples present, no namebox lecture or \n priming
        let bs_no_name_items = vec![BatchTranslateItem {
            index: 0,
            original: "\\V[1] 個入手した".into(),
            context: "drawText".into(),
        }];
        let (sys_bs_no_name, _) =
            build_batch_prompts("p", "ja", "zh-CN", &bs_no_name_items, &HashMap::new());
        assert!(sys_bs_no_name.contains("\\V[1]"));
        assert!(!sys_bs_no_name.contains("\\n[数字]"));
        assert!(!sys_bs_no_name.contains("\\n<"));
        assert!(!sys_bs_no_name.contains("\\name["));
        assert!(!sys_bs_no_name.contains("\\n、"));

        // 5. Prompt gating: backslash with name tag -> includes namebox lecture
        // Also verifies that \n[1] + real LF does NOT falsely trigger standalone \n priming
        // or suppress the JSON real-newline anti-double-escape note.
        let bs_name_items = vec![BatchTranslateItem {
            index: 0,
            original: "\\n<Alice>\n\\n[1]こんにちは".into(),
            context: "drawText".into(),
        }];
        let (sys_bs_name, _) =
            build_batch_prompts("p", "ja", "zh-CN", &bs_name_items, &HashMap::new());
        assert!(sys_bs_name.contains("\\n[数字]"));
        assert!(sys_bs_name.contains("\\n<角色名>"));
        assert!(sys_bs_name.contains("\\name[...]"));
        assert!(!sys_bs_name.contains("\\n、"));
        assert!(sys_bs_name.contains("JSON 真实换行符"));

        // 5b. Mixed-case \nAmE[...] and ruby \r[...] + real LF
        assert!(has_name_tag_backslash("\\nAmE[Alice]"));
        let bs_ruby_lf_items = vec![BatchTranslateItem {
            index: 0,
            original: "\\r[漢,かん]\n二行目".into(),
            context: "drawText".into(),
        }];
        let (sys_bs_ruby_lf, _) =
            build_batch_prompts("p", "ja", "zh-CN", &bs_ruby_lf_items, &HashMap::new());
        assert!(!sys_bs_ruby_lf.contains("\\n、"));
        assert!(sys_bs_ruby_lf.contains("JSON 真实换行符"));

        // 5c. Genuine standalone literal \n (WOLF RPG) keeps \n、 example and skips LF note
        let wolf_lit_nl_items = vec![BatchTranslateItem {
            index: 0,
            original: "外すことができない装備があるため、\\nこの装備を付けることができませんでした。".into(),
            context: "wolf.common".into(),
        }];
        let (sys_wolf_nl, _) =
            build_batch_prompts("p", "ja", "zh-CN", &wolf_lit_nl_items, &HashMap::new());
        assert!(sys_wolf_nl.contains("\\n、"));
        assert!(!sys_wolf_nl.contains("JSON 真实换行符"));

        // 6. Retry instruction gating
        let retry_no_bs = build_quality_retry_instruction_for_batch("zh-CN", true, false, false, false, &[]);
        assert!(!retry_no_bs.contains("\\n[1]"));
        assert!(!retry_no_bs.contains("\\N[1]"));
        assert!(!retry_no_bs.contains("\\n<"));
        assert!(!retry_no_bs.contains("\\name["));
        assert!(!retry_no_bs.contains("\\n"));

        let retry_bs_no_name = build_quality_retry_instruction_for_batch("zh-CN", true, true, true, false, &[]);
        assert!(retry_bs_no_name.contains("\\V[1]"));
        assert!(!retry_bs_no_name.contains("\\n[1]"));
        assert!(!retry_bs_no_name.contains("\\n<"));

        let retry_bs_name = build_quality_retry_instruction_for_batch("zh-CN", true, true, true, true, &[]);
        assert!(retry_bs_name.contains("\\n[1]"));
        assert!(retry_bs_name.contains("\\n<...>"));

        // 7. count_standalone_literal_escapes edge cases
        assert_eq!(count_standalone_literal_escapes("hello"), (0, 0, 0));
        assert_eq!(count_standalone_literal_escapes("a\\nb"), (1, 0, 0));
        assert_eq!(count_standalone_literal_escapes("a\\\\nb"), (0, 0, 0));
        assert_eq!(count_standalone_literal_escapes("a\\\\\\nb"), (1, 0, 0));
        assert_eq!(count_standalone_literal_escapes("\\n[1]\\n<Alice>\\n<\\n[1]>\\name[Bob]"), (0, 0, 0));
        assert_eq!(count_standalone_literal_escapes("\\n[player_name]"), (1, 0, 0));
        assert_eq!(count_standalone_literal_escapes("\\n<Alice\\nBob>"), (1, 0, 0));
        assert_eq!(count_standalone_literal_escapes("\\n\\r\\t"), (1, 1, 1));
        assert_eq!(count_standalone_literal_escapes("\\r[漢,かん]\\rb[漢字,かんじ]\\rB[字,じ]\\ruby[魔術,まじゅつ]\\t[tab]"), (0, 0, 0));
        assert_eq!(count_standalone_literal_escapes("trailing\\n"), (1, 0, 0));
        assert_eq!(count_standalone_literal_escapes("\\nname"), (1, 0, 0));
        assert_eq!(count_standalone_literal_escapes("\\name[unclosed"), (1, 0, 0));
        assert_eq!(count_standalone_literal_escapes("\\r[unclosed"), (0, 1, 0));
        assert_eq!(count_standalone_literal_escapes("\\rb[unclosed"), (0, 1, 0));
        assert_eq!(count_standalone_literal_escapes("\\rbold"), (0, 1, 0));
        assert_eq!(count_standalone_literal_escapes("\\t[unclosed"), (0, 0, 1));
        assert_eq!(count_standalone_literal_escapes("\\n[\\V[1]]"), (0, 0, 0));
        assert_eq!(count_standalone_literal_escapes("\\n[\\n]"), (1, 0, 0));
        assert_eq!(count_standalone_literal_escapes("\\n[1]"), (0, 0, 0));

        // 8. check_critical_control_code_corruption rejects Mode A, Mode B, extra \r / \t
        let err_a = check_critical_control_code_corruption(
            "Thank you, [player_name]-kun! You don't know how much this means to me!",
            "谢谢你，\\n[player_name]君！你不知道这对我来说有多重要！",
        )
        .unwrap();
        assert!(err_a.contains("\\n"), "got: {err_a}");
        assert!(check_critical_control_code_corruption("Hey Asuka!", "嘿，\\nAsuka！").is_some());
        assert!(check_critical_control_code_corruption(
            "Line1\nLine2",
            "第一行\\n第二行"
        )
        .is_some());
        assert!(check_critical_control_code_corruption(
            "俺の名前はレオン\n職業は錬金術師\n",
            "我的名字是莱昂\\n职业是炼金师\\n"
        )
        .is_some());
        let err_r = check_critical_control_code_corruption("Hello", "你好\\r").unwrap();
        assert!(err_r.contains("\\r"), "got: {err_r}");
        let err_rb_drop_r = check_critical_control_code_corruption("\\rb[漢字,かんじ]の魔法", "魔法\\r").unwrap();
        assert!(err_rb_drop_r.contains("\\r"), "got: {err_rb_drop_r}");
        let err_t = check_critical_control_code_corruption("Hello", "你好\\t").unwrap();
        assert!(err_t.contains("\\t"), "got: {err_t}");

        // Valid cases preserved
        assert!(check_critical_control_code_corruption("a\\nb", "甲\\n乙").is_none());
        assert!(check_critical_control_code_corruption("a\\nb", "甲\n乙").is_none());
        assert!(check_critical_control_code_corruption("a\\n", "甲\\n\\n").is_some());
        assert!(check_critical_control_code_corruption(
            "\\n[1]と\\n<Alice>と\\n<\\n[1]>と\\name[Bob]\\r[漢,かん]",
            "\\n[1]和\\n<Alice>和\\n<\\n[1]>和\\name[Bob]\\r[漢,かん]"
        )
        .is_none());
        assert!(check_critical_control_code_corruption("a", "甲\\\\n").is_none());
        assert!(check_critical_control_code_corruption("まだ...\\.だ...\\^", "还没...呢...").is_none());
    }

    #[test]
    fn repeated_paired_tag_prompt_hint_is_content_gated() {
        let waifu_line = "(How the hell am I going to do this? I could give him a boob job, blow job, {i}and{/i} hand job at the {i}same time{/i} and he would {i}still{/i} have room to spare…)";
        let repeated_items = vec![BatchTranslateItem {
            index: 0,
            original: waifu_line.into(),
            context: "renpy.say".into(),
        }];
        let (sys_rep, _) =
            build_batch_prompts("p", "en", "zh-CN", &repeated_items, &HashMap::new());
        assert!(sys_rep.contains("重复成对格式标签精确计数提示"));
        assert!(sys_rep.contains("键 0 含 {i}...{/i}×3"));

        // Strict validation MUST still reject missing {i}...{/i} pair
        assert!(check_renpy_markup_safety(
            waifu_line,
            "（我到底该怎么办？我可以{i}同时{/i}用胸、嘴和手，他{i}还是{/i}游刃有余…）",
            true
        )
        .is_some());

        // Single paired tag or plain text must NOT emit the repeated-tag hint
        let single_items = vec![BatchTranslateItem {
            index: 0,
            original: "That was {i}really{/i} close.".into(),
            context: "renpy.say".into(),
        }];
        let (sys_single, _) =
            build_batch_prompts("p", "en", "zh-CN", &single_items, &HashMap::new());
        assert!(!sys_single.contains("重复成对格式标签精确计数提示"));

        let multi_items = vec![BatchTranslateItem {
            index: 2,
            original: "{b}One{/b} {u}two{/u} {b}three{/b} {u}four{/u}".into(),
            context: "renpy.say".into(),
        }];
        let (sys_multi, _) =
            build_batch_prompts("p", "en", "zh-CN", &multi_items, &HashMap::new());
        assert!(sys_multi.contains("键 2 含 {b}...{/b}×2、{u}...{/u}×2"));

        // Non-Ren'Py non-control braces must NOT trigger the repeated-tag hint
        let non_renpy_literal = vec![BatchTranslateItem {
            index: 0,
            original: "{备注}甲{/备注} 和 {备注}乙{/备注}".into(),
            context: "mvmz.dialogue".into(),
        }];
        let (sys_non_renpy_lit, _) =
            build_batch_prompts("p", "en", "zh-CN", &non_renpy_literal, &HashMap::new());
        assert!(!sys_non_renpy_lit.contains("重复成对格式标签精确计数提示"));

        // Non-Ren'Py real control formatting tags still trigger the hint
        let non_renpy_ctrl = vec![BatchTranslateItem {
            index: 0,
            original: "{i}one{/i} and {i}two{/i}".into(),
            context: "mvmz.dialogue".into(),
        }];
        let (sys_non_renpy_ctrl, _) =
            build_batch_prompts("p", "en", "zh-CN", &non_renpy_ctrl, &HashMap::new());
        assert!(sys_non_renpy_ctrl.contains("键 0 含 {i}...{/i}×2"));
    }

    #[test]
    fn describe_renpy_markup_mismatch_and_retry_diagnostics_report_exact_counts() {
        let waifu_line = "(How the hell am I going to do this? I could give him a boob job, blow job, {i}and{/i} hand job at the {i}same time{/i} and he would {i}still{/i} have room to spare…)";
        let two_pairs = "（我到底该怎么办？我可以{i}同时{/i}做，但他{i}还是{/i}有余地…）";
        let diff = describe_renpy_markup_mismatch(waifu_line, two_pairs, true).unwrap();
        assert!(diff.contains("{i} 应为 3 个、实际 2 个"), "got: {diff}");
        assert!(diff.contains("{/i} 应为 3 个、实际 2 个"), "got: {diff}");

        let br_diff = describe_renpy_markup_mismatch("Hi [mom]!", "嗨，[妈]！", true).unwrap();
        assert!(br_diff.contains("[mom] 应为 1 个、实际 0 个"), "got: {br_diff}");
        assert!(br_diff.contains("[妈] 应为 0 个、实际 1 个"), "got: {br_diff}");

        let nest_diff =
            describe_renpy_markup_mismatch("{i}{b}hi{/b}{/i}", "{i}{b}嗨{/i}{/b}", true).unwrap();
        assert!(nest_diff.contains("嵌套"), "got: {nest_diff}");

        let retry_msg = build_quality_retry_instruction_for_batch_with_diagnostics(
            "zh-CN",
            true,
            false,
            false,
            false,
            &[],
            &[(0, diff.clone())],
        );
        assert!(retry_msg.contains("键 0："));
        assert!(retry_msg.contains("{i} 应为 3 个、实际 2 个"));

        let legacy_msg = build_quality_retry_instruction_for_batch(
            "zh-CN",
            true,
            false,
            false,
            false,
            &[],
        );
        assert!(!legacy_msg.contains("上一轮逐条失败原因"));
    }

    #[tokio::test]
    async fn translate_batch_with_roster_sends_per_item_retry_diagnostics_and_repairs_round2_markup() {
        let saw_diag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let saw_diag_srv = std::sync::Arc::clone(&saw_diag);
        let (base_url, calls) = spawn_mock_ai_server(move |idx, body| {
            if idx == 0 {
                // Round 1: missing 1 {i}...{/i} pair (unrepairable)
                (
                    200,
                    r#"{"choices":[{"message":{"content":"{\"0\":\"（我{i}同时{/i}做，但他{i}还是{/i}有空余…）\"}"}}]}"#.to_string(),
                )
            } else {
                if body.contains("键 0") && body.contains("应为 3 个、实际 2 个") {
                    saw_diag_srv.store(true, std::sync::atomic::Ordering::SeqCst);
                }
                // Round 2: 2x {i}...{/i} + 1x {b}...{/b} typo (repairable to 3x {i}...{/i})
                (
                    200,
                    r#"{"choices":[{"message":{"content":"{\"0\":\"（{b}而且{/b}我可以{i}同时{/i}做，但他{i}还是{/i}有空余…）\"}"}}]}"#.to_string(),
                )
            }
        })
        .await;
        let provider = sample_provider(AiProtocol::OpenAiCompatible, &base_url, "mock-model");
        let waifu_line = "(How the hell am I going to do this? I could give him a boob job, blow job, {i}and{/i} hand job at the {i}same time{/i} and he would {i}still{/i} have room to spare…)";
        let items = vec![BatchTranslateItem {
            index: 0,
            original: waifu_line.into(),
            context: "renpy.say".into(),
        }];
        let out = translate_batch_with_roster(
            &provider,
            "sk-test",
            "sys",
            "en",
            "zh-CN",
            &items,
            &HashMap::new(),
            &[],
            "rpg",
            true,
            &[],
        )
        .await
        .unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert!(
            saw_diag.load(std::sync::atomic::Ordering::SeqCst),
            "retry request must carry per-item exact tag count diagnostic"
        );
        let tr = out.translations.get(&0).expect("round-2 repair should rescue item");
        assert_eq!(tr, "（{i}而且{/i}我可以{i}同时{/i}做，但他{i}还是{/i}有空余…）");
        assert!(check_renpy_markup_safety(waifu_line, tr, true).is_none());
    }

    #[tokio::test]
    async fn translate_batch_with_roster_rejects_repaired_markup_failing_full_quality_check() {
        let (base_url, calls) = spawn_mock_ai_server(move |_idx, _body| {
            // Repairable {b}...{/b} -> {i}...{/i}, BUT contains leaked Japanese kana `テスト`
            (
                200,
                r#"{"choices":[{"message":{"content":"{\"0\":\"{b}测试テスト{/b}\"}"}}]}"#.to_string(),
            )
        })
        .await;
        let provider = sample_provider(AiProtocol::OpenAiCompatible, &base_url, "mock-model");
        let items = vec![BatchTranslateItem {
            index: 0,
            original: "{i}Test line{/i}".into(),
            context: "renpy.say".into(),
        }];
        let out = translate_batch_with_roster(
            &provider,
            "sk-test",
            "sys",
            "en",
            "zh-CN",
            &items,
            &HashMap::new(),
            &[],
            "rpg",
            true,
            &[],
        )
        .await
        .unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        assert!(
            !out.translations.contains_key(&0),
            "repaired markup that still leaks kana must be dropped by full quality check"
        );
    }

    #[tokio::test]
    async fn translate_batch_with_roster_falls_back_to_clean_round2_with_name_violation_when_round1_corrupt() {
        let (base_url, calls) = spawn_mock_ai_server(move |idx, _body| {
            if idx == 0 {
                // Round 1: unrepairable missing {i}...{/i} pair
                (
                    200,
                    r#"{"choices":[{"message":{"content":"{\"0\":\"{i}Alice{/i}回家{i}哭{/i}了。\"}"}}]}"#.to_string(),
                )
            } else {
                // Round 2: all 3 {i}...{/i} pairs valid, only translates roster name Alice -> 爱丽丝
                (
                    200,
                    r#"{"choices":[{"message":{"content":"{\"0\":\"{i}爱丽丝{/i}回家{i}哭{/i}得{i}很伤心{/i}。\"}"}}]}"#.to_string(),
                )
            }
        })
        .await;
        let provider = sample_provider(AiProtocol::OpenAiCompatible, &base_url, "mock-model");
        let items = vec![BatchTranslateItem {
            index: 0,
            original: "{i}Alice{/i} went home and {i}cried{/i} {i}hard{/i}.".into(),
            context: "renpy.say".into(),
        }];
        let out = translate_batch_with_roster(
            &provider,
            "sk-test",
            "sys",
            "en",
            "zh-CN",
            &items,
            &HashMap::new(),
            &[],
            "rpg",
            true,
            &["Alice".to_string()],
        )
        .await
        .unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        let tr = out
            .translations
            .get(&0)
            .expect("clean round-2 markup with name warning must beat dropping unrepairable round-1");
        assert_eq!(tr, "{i}爱丽丝{/i}回家{i}哭{/i}得{i}很伤心{/i}。");
        let warn = out
            .warnings
            .get(&0)
            .expect("expected character_name_translated warning");
        assert!(warn.contains("character_name_translated"), "got: {warn}");
        assert!(warn.contains("Alice"), "got: {warn}");
    }

    #[test]
    fn renpy_backslash_stray_brace_empty_tag_and_printf_safety() {
        // 1. Ren'Py mode (skip_backslash_codes=false) does NOT skip \[ or \{
        let rp = parse_renpy_markup(r"\[player] \{b}hi\{/b}", false);
        assert_eq!(rp.brackets, vec!["[player]"]);
        assert_eq!(rp.tags, vec!["{b}", "{/b}"]);
        assert!(check_renpy_markup_safety(r"\[player]", "玩家", true).is_some());
        assert!(check_renpy_markup_safety(r"\{b}hi\{/b}", "嗨", true).is_some());

        // Non-Ren'Py RPG Maker mode (skip_backslash_codes=true) STILL skips \{ and \}
        let rpg = parse_renpy_markup(r"Menu \{foo\}", true);
        assert!(rpg.tags.is_empty());
        assert_eq!(rpg.stray_close_braces, 0);
        assert_eq!(
            check_renpy_markup_safety(r"Menu \{foo\}", r"菜单 \{foo\}", false),
            None
        );

        // 2. stray_close_braces rejected in strict mode (unless original also has it)
        assert!(check_renpy_markup_safety("Hello", "你好}", true).is_some());
        assert!(describe_renpy_markup_mismatch("Hello", "你好}", true)
            .unwrap_or_default()
            .contains("多余的右花括号"));
        assert_eq!(try_repair_renpy_markup_for_mode("Hello", "你好}", true), None);
        assert_eq!(check_renpy_markup_safety("{{ok}", "{{好}", true), None);
        assert!(check_renpy_markup_safety("{{ok}", "{{好}}", true).is_some());
        assert_eq!(try_repair_renpy_markup_for_mode("{{ok}", "{好}}", true), None);

        // 3. Empty {} rejected in strict mode
        assert!(check_renpy_markup_safety("Hello", "你好 {}", true).is_some());

        // 4. Python % placeholders: %% consumed first, extended specs detected, English prose allowed
        assert_eq!(extract_python_format_specs("%%s %%d %%(name)s"), Vec::<String>::new());
        assert_eq!(
            extract_python_format_specs("%(name)s %.2f %02d %i %u %x %X %r %s"),
            vec!["%(name)s", "%.2f", "%02d", "%i", "%u", "%x", "%X", "%r", "%s"]
        );
        assert_eq!(extract_python_format_specs("+10% score"), Vec::<String>::new());
        assert_eq!(extract_python_format_specs("100% honest"), Vec::<String>::new());
        assert_eq!(extract_python_format_specs("50%s"), Vec::<String>::new());
        assert_eq!(extract_python_format_specs("%score"), Vec::<String>::new());

        assert!(check_renpy_markup_safety("Show %%s", "显示 %s", true).is_some());
        assert_eq!(check_renpy_markup_safety("Show %%s", "显示 %%s", true), None);
        assert!(check_renpy_markup_safety("Score: %s", "分数：", true).is_some());
        assert!(check_renpy_markup_safety("Score: %(name)s", "分数：%(姓名)s", true).is_some());
        assert_eq!(
            check_renpy_markup_safety("HP: %02d / %.2f", "HP：%02d / %.2f", true),
            None
        );
        assert_eq!(check_renpy_markup_safety("+10% score", "+10% 分数", true), None);
        assert_eq!(check_renpy_markup_safety("100% honest", "100% 诚实", true), None);
        // parse_control_tokens_into also consumes %% first and handles extended specs
        assert!(extract_control_tokens("%%s").is_empty());
        assert!(extract_control_tokens("+10% score").is_empty());
        assert!(extract_control_tokens("100% honest").is_empty());
        assert_eq!(extract_control_tokens("%(name)s %.2f %02d"), vec!["%(name)s", "%.2f", "%02d"]);
    }
}
