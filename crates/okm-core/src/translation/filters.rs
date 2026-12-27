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

pub(crate) fn unescape_renpy_double_brackets(s: &str) -> String {
    s.replace("[[", "[")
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
        if c == '\\' && i + 1 < chars.len() && matches!(chars[i + 1], '[' | '{' | '\\') {
            no_tags.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if i + 1 < chars.len()
            && ((c == '[' && chars[i + 1] == '[') || (c == '{' && chars[i + 1] == '{'))
        {
            no_tags.push(c);
            i += 2;
            continue;
        }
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
            if matches!(next, '[' | ']') {
                out.push(next);
                i += 2;
                continue;
            }
            if matches!(next, '.' | '|' | '^' | '!' | '<' | '>' | '$' | '{' | '}' | '\\') {
                had_placeholder = true;
                i += 2;
                continue;
            }
        }
        // Ren'Py literal escaped brackets/braces ([[, {{)
        if i + 1 < chars.len()
            && ((c == '[' && chars[i + 1] == '[') || (c == '{' && chars[i + 1] == '{'))
        {
            out.push(c);
            i += 2;
            continue;
        }
        // Single [var] or {tag}: strip only placeholder/control tokens, preserving UI labels
        if c == '[' || c == '{' {
            let close_idx_opt = if c == '[' {
                crate::ai_client::find_matching_bracket(&chars, i)
            } else {
                crate::ai_client::find_matching_brace(&chars, i)
            };
            if let Some(close_idx) = close_idx_opt {
                let inner: String = chars[i + 1..close_idx].iter().collect();
                let is_ctrl = if c == '[' {
                    crate::ai_client::is_non_renpy_control_bracket_inner(&inner)
                        || crate::ai_client::is_strippable_unbounded_bracket_var(&inner)
                } else {
                    crate::ai_client::is_control_brace_inner(&inner)
                        || crate::ai_client::is_strippable_unbounded_brace_tag(&inner)
                };
                if is_ctrl {
                    had_placeholder = true;
                    i = close_idx + 1;
                    continue;
                }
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

fn strip_renpy_tags_for_filter(s: &str) -> String {
    if !s.contains('{') {
        return s.to_string();
    }
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        if c == '\\' && i + 1 < chars.len() && matches!(chars[i + 1], '{' | '}' | '\\') {
            out.push(c);
            out.push(chars[i + 1]);
            i += 2;
            continue;
        }
        if c == '{' && i + 1 < chars.len() && chars[i + 1] == '{' {
            out.push('{');
            out.push('{');
            i += 2;
            continue;
        }
        if c == '{' {
            let mut depth = 1usize;
            let mut j = i + 1;
            while j < chars.len() && depth > 0 {
                if chars[j] == '{' {
                    depth += 1;
                } else if chars[j] == '}' {
                    depth -= 1;
                }
                j += 1;
            }
            if depth == 0 {
                i = j;
                continue;
            }
        }
        out.push(c);
        i += 1;
    }
    out
}

fn is_url_prefix(s: &str) -> bool {
    let low = s.trim().to_ascii_lowercase();
    low.starts_with("http://")
        || low.starts_with("https://")
        || low.starts_with("file://")
        || low.starts_with("mailto:")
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
    let tag_stripped = strip_renpy_tags_for_filter(trimmed);
    let tag_trimmed = tag_stripped.trim();
    if is_url_prefix(trimmed) || is_url_prefix(tag_trimmed) {
        return false;
    }
    if tag_trimmed.is_empty() || !has_any_letter_or_cjk(tag_trimmed) {
        return false;
    }
    let (stripped, had_ph) = strip_common_placeholders(tag_trimmed);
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

pub const HEAL_VALIDATOR_VERSION: u32 = 7;

fn is_foreign_name_only_script(s: &str) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return false;
    }
    !crate::ai_client::contains_kana(t)
        && !crate::ai_client::contains_hangul(t)
        && !t.chars().any(has_cjk_or_kana_char)
        && (crate::ai_client::latin_word_count(t) > 0 || crate::ai_client::contains_cyrillic(t))
}

pub fn is_eligible_auto_roster_name(name: &str) -> bool {
    let t = name.trim();
    if t.is_empty() || t.len() > 48 || t.contains('\n') || t.contains('\r') {
        return false;
    }
    if !is_foreign_name_only_script(t) {
        return false;
    }
    if crate::ai_client::is_common_english_ui_word(t)
        || crate::ai_client::has_translatable_kinship_or_role(t)
    {
        return false;
    }
    crate::ai_client::looks_like_standalone_person_name(t)
}

fn glossary_lookup_ci<'a>(
    glossary: &'a std::collections::HashMap<String, String>,
    key: &str,
) -> Option<&'a str> {
    let target = key.trim();
    if target.is_empty() {
        return None;
    }
    if let Some(v) = glossary.get(target) {
        let vt = v.trim();
        if !vt.is_empty() {
            return Some(vt);
        }
    }
    glossary
        .iter()
        .find(|(k, _)| crate::ai_client::eq_ignore_case_unicode(k.trim(), target))
        .map(|(_, v)| v.trim())
        .filter(|vt| !vt.is_empty())
}

fn push_roster_tail_if_eligible(
    raw: &str,
    term_glossary: &std::collections::HashMap<String, String>,
    push_name: &mut impl FnMut(&str, bool),
) {
    let t = raw.trim();
    if t.is_empty() || !is_foreign_name_only_script(t) {
        return;
    }
    if !crate::ai_client::has_translatable_kinship_or_role(t) {
        push_name(t, false);
        return;
    }
    // Do NOT hard-preserve "Professor Burke" itself (title must translate),
    // but DO seed the unambiguous proper-name tail "Burke" into the roster
    // unless the full phrase has an explicit translation override in glossary.
    if let Some(tv) = glossary_lookup_ci(term_glossary, t) {
        if !crate::ai_client::eq_ignore_case_unicode(tv, t) {
            return;
        }
    }
    if let Some(tail) = crate::ai_client::extract_title_name_tail(t) {
        let tw: Vec<&str> = tail.split_whitespace().collect();
        let tail_identity_locked = glossary_lookup_ci(term_glossary, &tail)
            .is_some_and(|tv| crate::ai_client::eq_ignore_case_unicode(tv, &tail));
        if tw.len() == 1
            && crate::ai_client::is_ambiguous_common_english_name_word(tw[0])
            && !tail_identity_locked
        {
            return;
        }
        push_name(&tail, false);
    }
}

pub fn collect_project_character_roster(
    project: &TranslationProject,
    custom_names: &std::collections::HashSet<String>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen_lower = std::collections::HashSet::new();

    let mut push_name = |raw: &str, force_custom: bool| {
        let t = raw.trim();
        if t.is_empty() || t.len() > 48 || t.contains('\n') || t.contains('\r') {
            return;
        }
        let low = t.to_lowercase();
        if seen_lower.contains(&low) {
            return;
        }
        // Explicit translation override in term_glossary excludes from auto-preservation roster.
        if let Some(tv) = glossary_lookup_ci(&project.term_glossary, t) {
            if !crate::ai_client::eq_ignore_case_unicode(tv, t) {
                return;
            }
        }
        if !force_custom && !is_eligible_auto_roster_name(t) {
            return;
        }
        seen_lower.insert(low);
        out.push(t.to_string());
    };

    // Always include explicit player-entered custom names (persisted + current session).
    let mut sorted_custom: Vec<&str> = project
        .custom_character_names
        .iter()
        .chain(custom_names.iter())
        .map(String::as_str)
        .collect();
    sorted_custom.sort();
    for cn in sorted_custom {
        push_name(cn, true);
    }

    // Include identity-locked foreign proper names from term_glossary.
    let mut sorted_gloss: Vec<(&String, &String)> = project.term_glossary.iter().collect();
    sorted_gloss.sort_by_key(|a| a.0.to_lowercase());
    for (k, v) in sorted_gloss {
        let kt = k.trim();
        let vt = v.trim();
        if !kt.is_empty()
            && crate::ai_client::eq_ignore_case_unicode(kt, vt)
            && is_foreign_name_only_script(kt)
            && !crate::ai_client::is_common_english_ui_word(kt)
        {
            push_name(kt, true);
        }
    }

    // Include persisted auto-discovered character names (extracting proper-name tail from Title + Name).
    for an in &project.auto_character_names {
        push_roster_tail_if_eligible(an, &project.term_glossary, &mut push_name);
    }

    // Include speaker-context entries from the project itself.
    for e in &project.entries {
        if !crate::ai_client::is_standalone_speaker_context(&e.context) {
            continue;
        }
        let body = crate::ai_client::strip_control_tokens_keep_wrapper_text_for_mode(
            &e.original,
            true,
            crate::ai_client::is_renpy_context(&e.context),
        );
        let norm = body.split_whitespace().collect::<Vec<_>>().join(" ");
        if norm.contains('/') {
            for part in norm.split('/').map(str::trim) {
                push_roster_tail_if_eligible(part, &project.term_glossary, &mut push_name);
            }
        } else {
            push_roster_tail_if_eligible(&norm, &project.term_glossary, &mut push_name);
        }
    }

    out.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b)));
    out
}

pub fn should_hard_preserve_standalone_name(
    original: &str,
    context: &str,
    project: &TranslationProject,
    custom_names: &std::collections::HashSet<String>,
    preserve_names: bool,
) -> bool {
    if !preserve_names {
        return false;
    }
    let mut all_custom = custom_names.clone();
    for cn in &project.custom_character_names {
        all_custom.insert(cn.clone());
    }
    let roster = collect_project_character_roster(project, &all_custom);
    should_hard_preserve_standalone_name_with_roster(
        original,
        context,
        &project.term_glossary,
        &all_custom,
        &roster,
        preserve_names,
    )
}

pub fn should_hard_preserve_standalone_name_with_roster(
    original: &str,
    context: &str,
    term_glossary: &std::collections::HashMap<String, String>,
    custom_names: &std::collections::HashSet<String>,
    roster: &[String],
    preserve_names: bool,
) -> bool {
    if !preserve_names {
        return false;
    }
    let orig_trim = original.trim();
    if orig_trim.is_empty() || orig_trim.contains('\n') || orig_trim.contains('\r') {
        return false;
    }
    let is_renpy = crate::ai_client::is_renpy_context(context);
    let body_raw = crate::ai_client::strip_control_tokens_keep_wrapper_text_for_mode(
        original, true, is_renpy,
    );
    let body = body_raw.split_whitespace().collect::<Vec<_>>().join(" ");

    // Explicit term_glossary override always takes precedence.
    if let Some(tv) = glossary_lookup_ci(term_glossary, orig_trim) {
        return crate::ai_client::eq_ignore_case_unicode(tv, orig_trim);
    }
    if !body.is_empty() && body != orig_trim {
        if let Some(tv) = glossary_lookup_ci(term_glossary, &body) {
            return crate::ai_client::eq_ignore_case_unicode(tv, &body);
        }
    }

    // Player-entered custom names are unconditionally hard-preserved.
    let orig_low = orig_trim.to_lowercase();
    let body_low = body.to_lowercase();
    if custom_names.iter().any(|c| {
        let cl = c.trim().to_lowercase();
        !cl.is_empty() && (cl == orig_low || (!body_low.is_empty() && cl == body_low))
    }) {
        return true;
    }

    if body.is_empty() || !is_foreign_name_only_script(&body) {
        return false;
    }
    if crate::ai_client::is_common_english_ui_word(&body)
        || crate::ai_client::has_translatable_kinship_or_role(&body)
    {
        return false;
    }
    // Check paired or standalone match against auto-discovered project roster
    // (skipping ambiguous common English words in non-speaker contexts unless identity-locked).
    if crate::ai_client::is_standalone_roster_match_for_context(
        original,
        context,
        roster,
        Some(term_glossary),
    ) {
        return true;
    }
    // Speaker-context confirmed proper-name speakers (e.g. single/two/three-word or paired foreign names).
    if crate::ai_client::is_standalone_speaker_context(context)
        && crate::ai_client::looks_like_standalone_person_name_in_context(original, context)
    {
        return true;
    }
    false
}

pub fn heal_preserved_character_name_entries(
    project: &mut TranslationProject,
    custom_names: &std::collections::HashSet<String>,
    preserve_names: bool,
) -> usize {
    if !preserve_names {
        return 0;
    }
    let mut all_custom = custom_names.clone();
    for cn in &project.custom_character_names {
        all_custom.insert(cn.clone());
    }
    let roster = collect_project_character_roster(project, &all_custom);
    let glossary = project.term_glossary.clone();
    let mut healed = 0usize;
    let now = now_unix_secs();

    for e in &mut project.entries {
        if e.locked
            || e.status != TranslationStatus::Machine
            || e.translated.trim().is_empty()
            || e.translated.trim() == e.original.trim()
            || e.original.contains('\n')
        {
            continue;
        }
        if should_hard_preserve_standalone_name_with_roster(
            &e.original,
            &e.context,
            &glossary,
            &all_custom,
            &roster,
            true,
        ) {
            e.translated = e.original.clone();
            e.warning = None;
            e.updated_at = now;
            healed += 1;
        }
    }

    if healed > 0 {
        project.updated_at = now;
    }
    healed
}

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

/// Removes unlocked non-Reviewed Ren'Py entries whose single-`[` original is the
/// post-substitute duplicate of a matching `[[` Ren'Py entry in the same project.
pub fn heal_escaped_bracket_duplicate_entries(project: &mut TranslationProject) -> usize {
    let mut escaped_unescaped: std::collections::HashSet<String> = std::collections::HashSet::new();
    for e in &project.entries {
        if crate::ai_client::is_renpy_context(&e.context) && e.original.contains("[[") {
            escaped_unescaped.insert(unescape_renpy_double_brackets(e.original.trim()));
        }
    }
    if escaped_unescaped.is_empty() {
        return 0;
    }
    let before = project.entries.len();
    project.entries.retain(|e| {
        if e.locked || e.status == TranslationStatus::Reviewed {
            return true;
        }
        if !crate::ai_client::is_renpy_context(&e.context) {
            return true;
        }
        if e.original.contains("[[") || !e.original.contains('[') {
            return true;
        }
        !escaped_unescaped.contains(e.original.trim())
    });
    let pruned = before.saturating_sub(project.entries.len());
    if pruned > 0 {
        project.updated_at = now_unix_secs();
    }
    pruned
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
    let esc_dups = heal_escaped_bracket_duplicate_entries(project);
    let (repaired, cleared) = heal_corrupted_renpy_markup_entries(project);
    let healed_codes = heal_corrupted_control_code_entries(project);
    let backflow_pruned = prune_chinese_backflow_entries(project);
    pruned + esc_dups + repaired + cleared + healed_codes + backflow_pruned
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