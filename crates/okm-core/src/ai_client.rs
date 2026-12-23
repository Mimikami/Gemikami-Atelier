use crate::ai_providers::{AiProtocol, AiProviderConfig};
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

/// Extracts game engine control tokens that should be preserved during translation.
pub fn extract_control_tokens(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0usize;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            let followed_by_bracket = i + 2 < chars.len() && chars[i + 2] == '[';
            if next == 'n'
                || (next == 'r' && !followed_by_bracket)
                || next == '\\'
                || matches!(next, 'G' | '{' | '}' | '.' | '|' | '!' | '$' | '%' | '^' | '@')
            {
                tokens.push(format!("\\{next}"));
                i += 2;
                continue;
            }
            if next.is_ascii_alphabetic() {
                let mut end = i + 2;
                while end < chars.len() && chars[end].is_ascii_alphabetic() {
                    end += 1;
                }
                if end < chars.len() && chars[end] == '[' {
                    if let Some(rel_close) = chars[end + 1..].iter().position(|&c| c == ']') {
                        let inner: String = chars[end + 1..end + 1 + rel_close].iter().collect();
                        end = end + 1 + rel_close + 1;
                        if inner.is_ascii() {
                            let tok: String = chars[i..end].iter().collect();
                            tokens.push(tok);
                        }
                        i = end;
                        continue;
                    }
                }
            }
        } else if ch == '%' && i + 1 < chars.len() {
            let next = chars[i + 1];
            if next.is_ascii_digit() || matches!(next, 's' | 'd' | 'f') {
                tokens.push(format!("%{next}"));
                i += 2;
                continue;
            }
        } else if ch == '[' || ch == '{' {
            let close = if ch == '[' { ']' } else { '}' };
            if let Some(rel_close) = chars[i + 1..].iter().position(|&c| c == close) {
                if rel_close > 0 && rel_close <= 32 {
                    let inner: String = chars[i + 1..i + 1 + rel_close].iter().collect();
                    if inner.is_ascii()
                        && !inner.starts_with('[')
                        && !inner.starts_with('{')
                        && inner.chars().any(|c| c.is_ascii_alphabetic())
                        && inner.chars().all(|c| {
                            c.is_ascii_alphanumeric()
                                || matches!(c, '_' | '/' | '=' | '#' | '.' | '-' | ',' | ':' | '+' | ' ')
                        })
                    {
                        tokens.push(format!("{ch}{inner}{close}"));
                        i += rel_close + 2;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }

    tokens
}

pub fn is_renpy_context(ctx: &str) -> bool {
    ctx.starts_with("renpy") || ctx.contains(".rpy")
}

#[derive(Default)]
struct RenpyMarkupInfo {
    brackets: Vec<String>,
    tags: Vec<String>,
    unbalanced_brackets: bool,
    unbalanced_braces: bool,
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
            if matches!(next, '[' | ']' | '{' | '}' | '\\') {
                i += 2;
                continue;
            }
            if skip_backslash_codes && br_depth == 0 && tg_depth == 0 && next.is_ascii_alphabetic() {
                let mut end = i + 2;
                while end < chars.len() && chars[end].is_ascii_alphabetic() {
                    end += 1;
                }
                if end < chars.len() && chars[end] == '[' {
                    if let Some(rel_close) = chars[end + 1..].iter().position(|&c| c == ']') {
                        i = end + 1 + rel_close + 1;
                        continue;
                    }
                }
            }
        }
        if br_depth == 0 && tg_depth == 0 && i + 1 < chars.len() {
            if (ch == '[' && chars[i + 1] == '[') || (ch == '{' && chars[i + 1] == '{') {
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
                    info.unbalanced_brackets = true;
                } else {
                    br_depth -= 1;
                    if br_depth == 0 {
                        info.brackets.push(chars[br_start..=i].iter().collect());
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
                    info.unbalanced_braces = true;
                } else {
                    tg_depth -= 1;
                    if tg_depth == 0 {
                        info.tags.push(chars[tg_start..=i].iter().collect());
                    }
                }
                i += 1;
                continue;
            }
        }
        i += 1;
    }

    if br_depth > 0 {
        info.unbalanced_brackets = true;
    }
    if tg_depth > 0 {
        info.unbalanced_braces = true;
    }
    info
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

pub fn check_renpy_markup_safety(
    original: &str,
    translated: &str,
    strict_no_extra: bool,
) -> Option<String> {
    let skip_bs = !strict_no_extra;
    let o = parse_renpy_markup(original, skip_bs);
    let t = parse_renpy_markup(translated, skip_bs);

    if strict_no_extra || !o.brackets.is_empty() {
        if t.unbalanced_brackets && !o.unbalanced_brackets {
            return Some("方括号未闭合".into());
        }
        let (missing_br, extra_br) = dedup_missing_and_extra(&o.brackets, &t.brackets);
        if !extra_br.is_empty() {
            return Some(format!("非法变量插值: {}", extra_br.join(", ")));
        }
        if !missing_br.is_empty() {
            return Some(format!("缺少变量插值: {}", missing_br.join(", ")));
        }
    }

    if strict_no_extra || !o.tags.is_empty() {
        if t.unbalanced_braces && !o.unbalanced_braces {
            return Some("花括号标签未闭合".into());
        }
        let (missing_tg, extra_tg) = dedup_missing_and_extra(&o.tags, &t.tags);
        if !extra_tg.is_empty() {
            return Some(format!("非法文本标签: {}", extra_tg.join(", ")));
        }
        if !missing_tg.is_empty() {
            return Some(format!("缺少文本标签: {}", missing_tg.join(", ")));
        }
        let paired = paired_tag_names(&o.tags);
        if !paired.is_empty() {
            let mut stack: Vec<String> = Vec::new();
            for tok in &t.tags {
                if let Some((is_close, name)) = parse_tag_name(tok) {
                    if !paired.contains(&name) {
                        continue;
                    }
                    if is_close {
                        if stack.last().is_some_and(|top| top == &name) {
                            stack.pop();
                        } else {
                            return Some("文本标签未正确闭合".into());
                        }
                    } else {
                        stack.push(name);
                    }
                }
            }
            if !stack.is_empty() {
                return Some("文本标签未正确闭合".into());
            }
        }
    }

    None
}

pub fn try_repair_renpy_markup(original: &str, translated: &str) -> Option<String> {
    let o = parse_renpy_markup(original, false);
    let t = parse_renpy_markup(translated, false);
    if (t.unbalanced_brackets && !o.unbalanced_brackets) || (t.unbalanced_braces && !o.unbalanced_braces) {
        return None;
    }
    let (missing_br, extra_br) = dedup_missing_and_extra(&o.brackets, &t.brackets);
    let (missing_tg, extra_tg) = dedup_missing_and_extra(&o.tags, &t.tags);

    let mut repaired = translated.to_string();
    let mut changed = false;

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

    if changed && check_renpy_markup_safety(original, &repaired, true).is_none() {
        Some(repaired)
    } else {
        None
    }
}

pub fn check_control_token_mismatch(original: &str, translated: &str) -> Option<String> {
    let orig_tokens = extract_control_tokens(original);
    let mut missing = Vec::new();
    if !orig_tokens.is_empty() {
        let trans_tokens = extract_control_tokens(translated);
        for tok in orig_tokens {
            // Ignore literal newline `\n` when the model emits actual newline char
            if tok == "\\n" && translated.contains('\n') {
                continue;
            }
            if !trans_tokens.contains(&tok) && !translated.contains(&tok) {
                if !missing.contains(&tok) {
                    missing.push(tok);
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
    matches!(
        c,
        "speaker" | "renpy.who" | "tyrano.speaker" | "wolf.speaker" | "srpg.speaker"
    ) || c.starts_with("Character:")
        || c.starts_with("Actors.")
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
            | "pa"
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
            | "ma"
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
            | "nana"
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
            | "dean"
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
            | "model"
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
            | "all"
            | "both"
            | "nobody"
            | "someone"
            | "somebody"
            | "anyone"
            | "narrator"
            | "announcer"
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
            | "guy"
            | "gentleman"
            | "person"
            | "people"
            | "men"
            | "women"
            | "boys"
            | "girls"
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
    const JA_TERMS: &[&str] = &[
        "お父さん",
        "お父様",
        "父",
        "パパ",
        "お母さん",
        "お母様",
        "母",
        "ママ",
        "おじさん",
        "おじさま",
        "叔父",
        "伯父",
        "おばさん",
        "おばさま",
        "叔母",
        "伯母",
        "お兄さん",
        "お兄ちゃん",
        "兄",
        "兄貴",
        "お姉さん",
        "お姉ちゃん",
        "姉",
        "弟",
        "妹",
        "おじいさん",
        "おじいちゃん",
        "祖父",
        "おばあさん",
        "おばあちゃん",
        "祖母",
        "先生",
        "医者",
        "看護師",
        "校長",
        "教頭",
        "先輩",
        "後輩",
        "クラスメイト",
        "同級生",
        "友達",
        "友人",
        "上司",
        "部下",
        "社長",
        "店長",
        "店員",
        "店主",
        "執事",
        "メイド",
        "女中",
        "使用人",
        "王様",
        "国王",
        "王妃",
        "王子",
        "王女",
        "姫",
        "騎士",
        "兵士",
        "衛兵",
        "門番",
        "村人",
        "町人",
        "住民",
        "市民",
        "通行人",
        "客",
        "男",
        "女",
        "少年",
        "少女",
        "青年",
        "老人",
        "老婆",
        "子供",
        "謎の声",
        "声",
        "誰か",
        "みんな",
        "全員",
        "ナレーター",
        "語り手",
        "システム",
    ];
    if JA_TERMS.iter().any(|term| t == *term || t.ends_with(term)) {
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
        if lw == "king" {
            idx == 0
        } else {
            is_common_kinship_or_role_word(w)
        }
    })
}

pub fn looks_like_standalone_person_name(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() || t.len() > 40 {
        return false;
    }
    if t.contains('.') || t.contains('!') || t.contains('?') || t.contains(',') || t.contains(':') {
        return false;
    }
    let words: Vec<&str> = t.split_whitespace().collect();
    if words.is_empty() || words.len() > 2 {
        return false;
    }
    if is_common_english_ui_word(t) {
        return false;
    }
    if has_translatable_kinship_or_role(t) {
        return false;
    }
    let all_caps_short = t.len() <= 8
        && t.chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || matches!(c, '_' | '-'));
    if all_caps_short {
        return false;
    }
    words.iter().all(|w| {
        let mut chars = w.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        first.is_ascii_uppercase()
            && w.len() >= 2
            && chars.all(|c| c.is_ascii_alphabetic() || c == '\'' || c == '-')
    })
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

pub fn check_translation_quality_issue(
    original: &str,
    translated: &str,
    target_lang: &str,
    context: &str,
    preserve_names: bool,
) -> Option<&'static str> {
    if check_renpy_markup_safety(original, translated, is_renpy_context(context)).is_some() {
        return Some("markup_corruption");
    }
    if !target_lang.trim().to_ascii_lowercase().starts_with("zh") {
        return None;
    }
    if !contains_kana(original) && contains_kana(translated) {
        return Some("japanese_kana_leak");
    }
    let o = original.trim();
    let t = translated.trim();
    if !o.is_empty() && t.eq_ignore_ascii_case(o) {
        if has_translatable_kinship_or_role(o) {
            return Some("untranslated_echo");
        }
        if preserve_names && is_standalone_speaker_context(context) && !is_common_english_ui_word(o)
        {
            return None;
        }
        let short_upper_token = o.len() <= 8
            && o.chars().all(|c| {
                c.is_ascii_uppercase()
                    || c.is_ascii_digit()
                    || matches!(c, '.' | '_' | '-' | '/' | '+')
            });
        if short_upper_token {
            return None;
        }
        if preserve_names && looks_like_standalone_person_name(o) {
            return None;
        }
        if contains_kana(o)
            || contains_cyrillic(o)
            || contains_hangul(o)
            || latin_word_count(o) >= 2
            || is_common_english_ui_word(o)
        {
            return Some("untranslated_echo");
        }
    }
    None
}

pub fn build_quality_retry_instruction(target_lang: &str) -> String {
    let base = "【质量纠错重试】上一轮输出存在控制符/变量插值损坏（如把 [mom] 译成 [妈]、丢失或破坏 {i}...{/i}、或擅自新增 []/{}）或质量异常。请严格保留原文中的全部 [...] 变量名、{...} 标签与控制符一字不改，严禁翻译括号内名称或新增括号。";
    if target_lang.trim().to_ascii_lowercase().starts_with("zh") {
        format!("{base}同时请将全部条目完整翻译为自然流畅的简体中文，严禁输出任何日文假名（ぁ-ん、ァ-ヶ），严禁直接照抄英文或俄文句子、界面词或亲属/职业/身份称谓词（如 Daddy、Father、Uncle、Mom、Doctor、Guard 等必须翻译为中文）。")
    } else {
        format!("{base}请将全部条目完整且忠实地翻译为目标语言（{target_lang}），严禁原样照抄未翻译语句。")
    }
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
    let effective_src = resolve_effective_source_lang(source_lang, items);
    let mut matched_terms: BTreeMap<&str, &str> = BTreeMap::new();
    for (term, trans) in term_glossary {
        let tk = term.trim();
        let tv = trans.trim();
        if tk.is_empty() || tv.is_empty() {
            continue;
        }
        if items.iter().any(|it| it.original.contains(tk)) {
            matched_terms.insert(tk, tv);
            if matched_terms.len() >= 50 {
                break;
            }
        }
    }

    let mut sys = String::new();
    let base_prompt = system_template.trim();
    if !base_prompt.is_empty() {
        sys.push_str(base_prompt);
        sys.push_str("\n\n");
    }
    let zh_rule = if target_lang.trim().to_ascii_lowercase().starts_with("zh") {
        "\n         4. 目标语言为中文：无论原文是英文、俄文、日文还是混合多语种，均须完整翻译为自然流畅的中文；严禁输出日文假名，严禁对普通句子或界面词原样照抄外文。"
    } else {
        ""
    };
    sys.push_str(&format!(
        "源语言: {effective_src}，目标语言: {target_lang}。\n\
         输出要求：\n\
         1. 仅返回合法的 JSON 对象，键名必须与输入 JSON 的数字字符串键名完全一致（例如 \"0\", \"1\"），值为对应译文字符串。\n\
         2. 不要输出 Markdown 代码块标记或任何解释。\n\
         3. 严格保留全部控制符、变量插值与文本标签（如 \\N[1]、\\C[2]、\\cself[0]、\\s[1]、\\v[2]、\\cdb[0:0:0]、\\f[1]、\\r[汉字,注音]、\\@、\\n、[mom]、[r]、%1、{{var}}、{{i}}...{{/i}} 等）及原有换行位置；严禁翻译方括号 [] 或花括号 {{}} 内的变量名/标签名，也严禁自行添加原文没有的 [] 或 {{}}。{zh_rule}"
    ));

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

async fn translate_chunk_with_temp(
    provider: &AiProviderConfig,
    api_key: &str,
    system_template: &str,
    source_lang: &str,
    target_lang: &str,
    items: &[BatchTranslateItem],
    term_glossary: &HashMap<String, String>,
    previous_context: &[PreviousContextLine],
    temp_override: Option<f32>,
) -> (Result<HashMap<usize, String>, CoreError>, HashMap<usize, String>, bool) {
    let (res, partial, truncated) = translate_chunk_with_temp_and_backoffs(
        provider,
        api_key,
        system_template,
        source_lang,
        target_lang,
        items,
        term_glossary,
        previous_context,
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

async fn translate_chunk_with_temp_and_backoffs(
    provider: &AiProviderConfig,
    api_key: &str,
    system_template: &str,
    source_lang: &str,
    target_lang: &str,
    items: &[BatchTranslateItem],
    term_glossary: &HashMap<String, String>,
    previous_context: &[PreviousContextLine],
    temp_override: Option<f32>,
    backoffs_ms: &[u64],
) -> (Result<HashMap<usize, String>, ChunkError>, HashMap<usize, String>, bool) {
    let mut cfg = provider.clone();
    if let Some(t) = temp_override {
        cfg.temperature = t;
    }
    let (sys, user) = build_batch_prompts_with_context(
        system_template,
        source_lang,
        target_lang,
        items,
        term_glossary,
        previous_context,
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

#[cfg(test)]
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
    translate_batch_recursive_with_context_and_backoffs(
        provider,
        api_key,
        system_template,
        source_lang,
        target_lang,
        items,
        term_glossary,
        &[],
        backoffs_ms,
    )
}

fn translate_batch_recursive_with_context_and_backoffs<'a>(
    provider: &'a AiProviderConfig,
    api_key: &'a str,
    system_template: &'a str,
    source_lang: &'a str,
    target_lang: &'a str,
    items: &'a [BatchTranslateItem],
    term_glossary: &'a HashMap<String, String>,
    previous_context: &'a [PreviousContextLine],
    backoffs_ms: &'a [u64],
) -> std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<HashMap<usize, String>, CoreError>> + Send + 'a>,
> {
    Box::pin(async move {
        if items.is_empty() {
            return Ok(HashMap::new());
        }

        let mut acc: HashMap<usize, String> = HashMap::new();
        let (res1, partial1, _trunc1) = translate_chunk_with_temp_and_backoffs(
            provider,
            api_key,
            system_template,
            source_lang,
            target_lang,
            items,
            term_glossary,
            previous_context,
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

                // If chunk has > 1 item, split in half to isolate repetition/truncation
                if remaining.len() > 1 {
                    let mid = remaining.len() / 2;
                    let (left, right) = remaining.split_at(mid);
                    let mut last_split_err: Option<CoreError> = None;

                    match translate_batch_recursive_with_context_and_backoffs(
                        provider,
                        api_key,
                        system_template,
                        source_lang,
                        target_lang,
                        left,
                        term_glossary,
                        previous_context,
                        backoffs_ms,
                    )
                    .await
                    {
                        Ok(m) => acc.extend(m),
                        Err(e @ CoreError::AiFatal(_)) => return Err(e),
                        Err(e) => last_split_err = Some(e),
                    }
                    match translate_batch_recursive_with_context_and_backoffs(
                        provider,
                        api_key,
                        system_template,
                        source_lang,
                        target_lang,
                        right,
                        term_glossary,
                        previous_context,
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

                // Single item fallback: retry once with slightly higher temperature to break repetition
                let bumped = (provider.temperature + 0.35).clamp(0.45, 0.85);
                let (res2, partial2, _) = translate_chunk_with_temp_and_backoffs(
                    provider,
                    api_key,
                    system_template,
                    source_lang,
                    target_lang,
                    &remaining,
                    term_glossary,
                    previous_context,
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

fn translate_batch_recursive<'a>(
    provider: &'a AiProviderConfig,
    api_key: &'a str,
    system_template: &'a str,
    source_lang: &'a str,
    target_lang: &'a str,
    items: &'a [BatchTranslateItem],
    term_glossary: &'a HashMap<String, String>,
    previous_context: &'a [PreviousContextLine],
) -> std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<HashMap<usize, String>, CoreError>> + Send + 'a>,
> {
    translate_batch_recursive_with_context_and_backoffs(
        provider,
        api_key,
        system_template,
        source_lang,
        target_lang,
        items,
        term_glossary,
        previous_context,
        &[600, 1500],
    )
}

pub async fn translate_batch(
    provider: &AiProviderConfig,
    api_key: &str,
    system_template: &str,
    source_lang: &str,
    target_lang: &str,
    items: &[BatchTranslateItem],
    term_glossary: &HashMap<String, String>,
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
    )
    .await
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

    let mut translations = translate_batch_recursive(
        provider,
        api_key,
        system_template,
        source_lang,
        target_lang,
        items,
        term_glossary,
        effective_context,
    )
    .await?;

    let preserve_names = system_template.contains("一律保留原文不音译");
    let retry_items: Vec<BatchTranslateItem> = items
        .iter()
        .filter(|item| {
            translations.get(&item.index).is_some_and(|tr| {
                check_translation_quality_issue(
                    &item.original,
                    tr,
                    target_lang,
                    &item.context,
                    preserve_names,
                )
                .is_some()
            })
        })
        .cloned()
        .collect();

    if !retry_items.is_empty() {
        let retry_sys = format!(
            "{system_template}\n\n{}",
            build_quality_retry_instruction(target_lang)
        );
        let retry_temp = (provider.temperature + 0.15).clamp(0.25, 0.6);
        let (retry_res, retry_partial, _) = translate_chunk_with_temp(
            provider,
            api_key,
            &retry_sys,
            source_lang,
            target_lang,
            &retry_items,
            term_glossary,
            effective_context,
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
        for item in &retry_items {
            if let Some(new_tr) = recovered.get(&item.index) {
                if check_translation_quality_issue(
                    &item.original,
                    new_tr,
                    target_lang,
                    &item.context,
                    preserve_names,
                )
                .is_none()
                {
                    translations.insert(item.index, new_tr.clone());
                    continue;
                }
            }
            if let Some(existing_tr) = translations.get(&item.index).cloned() {
                if let Some(issue) = check_translation_quality_issue(
                    &item.original,
                    &existing_tr,
                    target_lang,
                    &item.context,
                    preserve_names,
                ) {
                    if issue == "markup_corruption" {
                        if let Some(repaired) = try_repair_renpy_markup(&item.original, &existing_tr) {
                            translations.insert(item.index, repaired);
                        } else {
                            translations.remove(&item.index);
                        }
                    } else {
                        let drop_echo = issue == "japanese_kana_leak"
                            || latin_word_count(&item.original) >= 2
                            || contains_cyrillic(&item.original)
                            || contains_kana(&item.original)
                            || is_common_english_ui_word(&item.original)
                            || has_translatable_kinship_or_role(&item.original);
                        if drop_echo {
                            translations.remove(&item.index);
                        }
                    }
                }
            }
        }
    }

    let mut warnings = HashMap::new();
    for item in items {
        if let Some(tr) = translations.get(&item.index) {
            if let Some(warn) = check_control_token_mismatch(&item.original, tr) {
                warnings.insert(item.index, warn);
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
        assert_eq!(
            check_translation_quality_issue("アリス", "アリス", "zh-CN", "speaker", true),
            None
        );
        assert_eq!(
            check_translation_quality_issue("Helen", "Helen", "zh-CN", "speaker", true),
            None
        );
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
        )
        .await
        .unwrap();

        let recorded = captured_sys.lock().unwrap();
        assert_eq!(recorded.len(), 2);
        assert!(recorded[0].contains("准备好了吗？"), "general LLM must receive previous context");
        assert!(!recorded[1].contains("准备好了吗？"), "SakuraLLM must skip previous context");
    }
}
