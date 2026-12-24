use okm_protocol::EngineId;
use super::backflow::*;
use super::models::*;
use super::mvmz_extract::*;

pub fn is_single_junk_char(trimmed: &str) -> bool {
    if trimmed.chars().count() != 1 {
        return false;
    }
    let ch = trimmed.chars().next().unwrap();
    ch.is_ascii_punctuation()
        || ch.is_ascii_control()
        || matches!(
            ch,
            '\u{2000}'..='\u{206F}'
                | '\u{2500}'..='\u{25FF}'
                | '\u{3000}'..='\u{30FF}'
                | '\u{31F0}'..='\u{31FF}'
                | '\u{FF00}'..='\u{FF20}'
                | '\u{FF3B}'..='\u{FF40}'
                | '\u{FF5B}'..='\u{FF9F}'
        )
}

pub(super) fn has_any_letter_or_cjk(s: &str) -> bool {
    s.chars().any(|c| c.is_alphabetic() || has_cjk_or_kana_char(c))
}

#[inline]
pub(super) fn has_cjk_or_kana_char(c: char) -> bool {
    matches!(
        c as u32,
        0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
    )
}

fn is_pure_number_time_or_ratio(trimmed: &str) -> bool {
    // Pure digits, signed numbers, decimals, percentages (100%, -50, 3.14),
    // clock times (43:53:30, 00:00), or fractions (17/100, 0/60)
    if trimmed.is_empty() {
        return true;
    }
    let no_pct = trimmed.strip_suffix('%').unwrap_or(trimmed).trim();
    if no_pct.is_empty() {
        return true;
    }
    let has_digit = no_pct.chars().any(|c| c.is_ascii_digit());
    if !has_digit {
        return false;
    }
    no_pct.chars().all(|c| {
        c.is_ascii_digit()
            || matches!(c, '+' | '-' | '.' | ',' | ':' | '/' | ' ' | '\t')
    })
}

pub fn is_renpy_file_time_text(raw: &str) -> bool {
    if raw.contains("{#file_time}") {
        return true;
    }
    let chars: Vec<char> = raw.chars().collect();
    let mut no_tags = Vec::with_capacity(chars.len());
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '[' || c == '{' {
            let close = if c == '[' { ']' } else { '}' };
            if let Some(rel_end) = chars[i + 1..].iter().position(|&ch| ch == close) {
                i = i + 1 + rel_end + 1;
                continue;
            }
        }
        no_tags.push(c);
        i += 1;
    }

    let mut spec_count = 0usize;
    let mut has_non_d_spec = false;
    let mut rest = String::with_capacity(no_tags.len());
    let mut k = 0usize;
    while k < no_tags.len() {
        if no_tags[k] == '%' {
            let mut j = k + 1;
            if j < no_tags.len() && matches!(no_tags[j], '-' | '#' | '_' | '0' | '^') {
                j += 1;
            }
            if j < no_tags.len()
                && matches!(
                    no_tags[j],
                    'a' | 'A'
                        | 'b'
                        | 'B'
                        | 'c'
                        | 'd'
                        | 'H'
                        | 'I'
                        | 'j'
                        | 'm'
                        | 'M'
                        | 'p'
                        | 'S'
                        | 'w'
                        | 'W'
                        | 'x'
                        | 'X'
                        | 'y'
                        | 'Y'
                        | 'Z'
                )
            {
                spec_count += 1;
                if no_tags[j] != 'd' {
                    has_non_d_spec = true;
                }
                k = j + 1;
                continue;
            }
        }
        rest.push(no_tags[k]);
        k += 1;
    }

    (spec_count >= 2 || has_non_d_spec) && !has_any_letter_or_cjk(&rest)
}

fn strip_common_placeholders(s: &str) -> (String, bool) {
    let mut out = String::with_capacity(s.len());
    let mut had_placeholder = false;
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        // RPG Maker \X[arg] or \X (e.g. \pop[960,700], \C[25], \N[1], \V[10], \.)
        if c == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            if next.is_ascii_alphabetic() {
                had_placeholder = true;
                i += 2;
                while i < chars.len() && chars[i].is_ascii_alphanumeric() {
                    i += 1;
                }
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
            if matches!(next, '.' | '|' | '^' | '!' | '<' | '>' | '$' | '{' | '}' | '\\') {
                had_placeholder = true;
                i += 2;
                continue;
            }
        }
        // Ren'Py [var] or {tag}
        if c == '[' || c == '{' {
            let close = if c == '[' { ']' } else { '}' };
            if let Some(rel_end) = chars[i + 1..].iter().position(|&ch| ch == close) {
                had_placeholder = true;
                i = i + 1 + rel_end + 1;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    let trimmed = out.trim();
    // Tyrano inline variable expression like "&f.day" or "& f.name"
    if trimmed.starts_with('&')
        && !trimmed.contains(' ')
        && trimmed[1..].chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '[' | ']' | '\'' | '"'))
    {
        return (String::new(), true);
    }
    if trimmed.starts_with("& ") && trimmed[2..].chars().all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | ' ')) {
        return (String::new(), true);
    }
    (out, had_placeholder)
}

pub fn is_translatable_text(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed
        .chars()
        .any(|c| (c.is_control() && c != '\n' && c != '\r' && c != '\t') || c == '\u{FFFD}')
    {
        return false;
    }
    if trimmed.chars().count() == 1 {
        let ch = trimmed.chars().next().unwrap();
        if ch.is_ascii() || is_single_junk_char(trimmed) {
            return false;
        }
    }
    if is_pure_number_time_or_ratio(trimmed)
        || is_renpy_file_time_text(trimmed)
        || !has_any_letter_or_cjk(trimmed)
    {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    if low.starts_with("http://")
        || low.starts_with("https://")
        || low.starts_with("file://")
        || low.starts_with("mailto:")
    {
        return false;
    }
    let (stripped, had_ph) = strip_common_placeholders(trimmed);
    if had_ph && !has_any_letter_or_cjk(&stripped) {
        return false;
    }
    true
}

pub fn is_transient_wolf_title(raw: &str) -> bool {
    raw.contains("Starting up, initializing")
        || raw.contains("Taking Screenshot")
        || raw.contains("起動中です、初期化処理を行って")
}

pub fn heal_corrupted_renpy_markup_entries(project: &mut TranslationProject) -> (usize, usize) {
    let mut repaired_count = 0usize;
    let mut cleared_count = 0usize;
    let now = now_unix_secs();

    for e in &mut project.entries {
        if e.locked || e.status == TranslationStatus::Reviewed || e.translated.trim().is_empty() {
            continue;
        }
        let strict = crate::ai_client::is_renpy_context(&e.context);
        if crate::ai_client::check_renpy_markup_safety(&e.original, &e.translated, strict).is_some()
        {
            if let Some(repaired) =
                crate::ai_client::try_repair_renpy_markup_for_mode(&e.original, &e.translated, strict)
            {
                e.translated = repaired;
                e.warning = crate::ai_client::check_control_token_mismatch(
                    &e.original,
                    &e.translated,
                );
                e.updated_at = now;
                repaired_count += 1;
            } else {
                e.translated.clear();
                e.status = TranslationStatus::Untranslated;
                e.warning = None;
                e.updated_at = now;
                cleared_count += 1;
            }
        }
    }

    if repaired_count + cleared_count > 0 {
        project.updated_at = now;
    }
    (repaired_count, cleared_count)
}

pub const HEAL_VALIDATOR_VERSION: u32 = 3;

/// Self-heals existing unlocked machine-translated entries whose critical parameterized
/// control codes (e.g. `\n[1]`, `\N[1]`, `\P[1]`, `\V[1]`, `\n<...>`, `\FF[...]`, `%1`, `%s`)
/// or strict Ren'Py markup counts were corrupted so they cleanly repair or re-translate
/// on the next batch/realtime pass.
/// Intentionally does NOT touch locked/reviewed entries, warning-only pause-code entries,
/// or existing English-name translations like `Planetta`.
pub fn heal_corrupted_control_code_entries(project: &mut TranslationProject) -> usize {
    let mut cleared_count = 0usize;
    let now = now_unix_secs();

    for e in &mut project.entries {
        if e.locked
            || e.status != TranslationStatus::Machine
            || e.translated.trim().is_empty()
        {
            continue;
        }
        if crate::ai_client::check_critical_control_code_corruption(&e.original, &e.translated)
            .is_some()
        {
            e.translated.clear();
            e.status = TranslationStatus::Untranslated;
            e.warning = None;
            e.updated_at = now;
            cleared_count += 1;
        } else if crate::ai_client::is_renpy_context(&e.context)
            && crate::ai_client::check_renpy_markup_safety(&e.original, &e.translated, true)
                .is_some()
        {
            if let Some(repaired) = crate::ai_client::try_repair_renpy_markup_for_mode(
                &e.original,
                &e.translated,
                true,
            ) {
                e.translated = repaired;
                e.warning = None;
                e.updated_at = now;
                cleared_count += 1;
            } else {
                e.translated.clear();
                e.status = TranslationStatus::Untranslated;
                e.warning = None;
                e.updated_at = now;
                cleared_count += 1;
            }
        }
    }

    if cleared_count > 0 {
        project.updated_at = now;
    }
    cleared_count
}

pub fn prune_polluted_single_char_entries(project: &mut TranslationProject) -> usize {
    let before = project.entries.len();
    project.entries.retain(|e| {
        if e.locked || e.status == TranslationStatus::Reviewed {
            return true;
        }
        if is_renpy_file_time_text(&e.original) {
            return false;
        }
        if e.context == "wolf.draw.seq" {
            return false;
        }
        if e.context == "wolf.title" && is_transient_wolf_title(&e.original) {
            return false;
        }
        let trimmed = e.original.trim();
        if is_single_junk_char(trimmed) {
            return false;
        }
        if trimmed.chars().count() == 1
            && matches!(
                e.context.as_str(),
                "Window_Base.draw_text" | "Bitmap.draw_text" | "realtime"
            )
        {
            return false;
        }
        true
    });
    let pruned = before.saturating_sub(project.entries.len());
    if pruned > 0 {
        project.updated_at = now_unix_secs();
    }
    let (repaired, cleared) = heal_corrupted_renpy_markup_entries(project);
    let healed_codes = heal_corrupted_control_code_entries(project);
    let backflow_pruned = prune_chinese_backflow_entries(project);
    pruned + repaired + cleared + healed_codes + backflow_pruned
}

pub fn prune_garbled_untranslated_entries(
    project: &mut TranslationProject,
    engine_id: Option<EngineId>,
) -> usize {
    let before = project.entries.len();
    project.entries.retain(|e| {
        if !e.translated.trim().is_empty() || e.locked {
            return true;
        }
        if !is_translatable_text(&e.original) {
            return false;
        }
        let orig = &e.original;
        if (orig.contains("File \"") && (orig.contains("Exception:") || orig.contains("line ")))
            || orig.contains("{a=edit:")
        {
            return false;
        }
        match engine_id {
            Some(EngineId::RmMvmz) => {
                if e.context.starts_with("MapInfo#")
                    || e.context.eq_ignore_ascii_case("PluginJS:GraphicalDesignMode.js")
                    || e.context.eq_ignore_ascii_case("PluginJS:DevToolsManage.js")
                {
                    return false;
                }
                if e.context.ends_with(" choice") && is_pure_mvmz_choice_condition(orig) {
                    return false;
                }
                if (e.context.starts_with("Plugin") || e.context.ends_with(".note"))
                    && !is_safe_code_string(orig)
                {
                    return false;
                }
                if e.context.ends_with(".note") && is_comma_param_list(orig) {
                    return false;
                }
            }
            Some(EngineId::RmRgss) => {
                if e.context.contains("Animations.")
                    || e.context.contains("Tilesets.")
                    || e.context.contains("MapInfos.")
                {
                    return false;
                }
                let tr = orig.trim();
                if tr.contains("#{")
                    || tr.contains("==マップフォグ")
                    || tr.contains("<色調 ")
                    || tr.contains("<天候 ")
                    || ((tr.starts_with('$') || tr.starts_with('!')) && !tr.contains(' '))
                    || (e.context.contains("Scripts.")
                        && ((tr.starts_with('/') && tr.ends_with('/') && tr.len() >= 3)
                            || tr.contains("導入されていません")
                            || tr.contains("バージョンが一致しません")
                            || tr.contains("既に不要なので")))
                {
                    return false;
                }
            }
            Some(EngineId::TyranoWebshell) => {
                let tr = orig.trim();
                if e.context.to_ascii_lowercase().ends_with(".builder.js")
                    || tr.starts_with('#')
                    || tr.starts_with('&')
                    || tr.contains("[p]")
                    || tr.contains("[r]")
                    || tr.contains("[l]")
                    || tr.contains("[lr]")
                    || tr.contains("[cm]")
                    || tr.contains("[er]")
                    || tr.contains("$(")
                    || tr.contains("tf.")
                    || tr.contains("sf.")
                    || tr.contains("TG.")
                    || tr.contains("if(")
                    || tr.contains(".attr(")
                    || tr.contains(".css(")
                    || tr.contains("exp=\"")
                    || tr.contains("storage=\"")
                    || tr.contains("target=\"")
                    || tr.contains("&mp.")
                    || tr.contains("&tf.")
                    || tr.contains("&sf.")
                {
                    return false;
                }
            }
            Some(EngineId::Renpy) => {
                if e.context == "renpy.text" && orig.trim().chars().count() == 1 {
                    return false;
                }
            }
            Some(EngineId::SrpgStudio) => {
                if e.context == "SRPG.dts" {
                    return false;
                }
            }
            Some(EngineId::WolfRpg) => {
                if e.context == "wolf.draw.seq" {
                    return false;
                }
            }
            _ => {}
        }
        true
    });
    let pruned = before.saturating_sub(project.entries.len());
    if pruned > 0 {
        project.updated_at = now_unix_secs();
    }
    pruned
}