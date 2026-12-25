use std::collections::{HashMap, HashSet};
use super::filters::*;
use super::models::*;

pub(super) fn has_cjk_hanzi(s: &str) -> bool {
    s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

fn find_matching_delim(chars: &[char], open_idx: usize, open: char, close: char) -> Option<usize> {
    let mut depth = 0usize;
    let max_idx = (open_idx + 192).min(chars.len());
    for (idx, &c) in chars.iter().enumerate().take(max_idx).skip(open_idx) {
        if c == '\n' || c == '\r' {
            return None;
        }
        if c == open {
            depth += 1;
        } else if c == close {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(idx);
            }
        }
    }
    None
}

fn strip_markup_for_backflow(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if (ch == '\\' || ch == '\u{001B}') && i + 1 < chars.len() {
            let next = chars[i + 1];
            if matches!(next, '.' | '^' | '|' | '!' | '<' | '>' | '{' | '}' | '$' | '@' | '\\') {
                i += 2;
                continue;
            }
            if next.is_ascii_alphabetic() {
                let allow_digits = next != 'n' && next != 'r';
                let mut end = i + 2;
                while end < chars.len()
                    && (chars[end].is_ascii_alphabetic()
                        || chars[end] == '_'
                        || (allow_digits && chars[end].is_ascii_digit()))
                {
                    end += 1;
                }
                if end < chars.len() && chars[end] == '[' {
                    if let Some(close_idx) = find_matching_delim(&chars, end, '[', ']') {
                        i = close_idx + 1;
                        continue;
                    }
                }
                if end - (i + 1) <= 6 && end < chars.len() && chars[end] == '<' {
                    if let Some(close_idx) = find_matching_delim(&chars, end, '<', '>') {
                        i = close_idx + 1;
                        continue;
                    }
                }
                if matches!(next, 'n' | 'r' | 'g' | 'G') {
                    i += 2;
                    continue;
                }
            }
        }
        if ch == '[' && i + 1 < chars.len() && chars[i + 1] == '[' {
            out.push_str("[[");
            i += 2;
            continue;
        }
        if ch == '{' {
            if i + 1 < chars.len() && chars[i + 1] == '{' {
                out.push_str("{{");
                i += 2;
                continue;
            }
            if let Some(rel) = chars[i + 1..].iter().position(|&c| c == '}') {
                i = i + 1 + rel + 1;
                continue;
            }
        }
        out.push(ch);
        i += 1;
    }
    out
}

fn split_interp_parts(s: &str) -> Option<Vec<String>> {
    let chars: Vec<char> = s.chars().collect();
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut i = 0usize;
    let mut found = false;
    while i < chars.len() {
        let ch = chars[i];
        if (ch == '\\' || ch == '\u{001B}') && i + 1 < chars.len() {
            let next = chars[i + 1];
            if ch == '\\' && matches!(next, '[' | ']' | '\\') {
                cur.push(ch);
                cur.push(next);
                i += 2;
                continue;
            }
            if next.is_ascii_alphabetic() {
                let allow_digits = next != 'n' && next != 'r';
                let mut end = i + 2;
                while end < chars.len()
                    && (chars[end].is_ascii_alphabetic()
                        || chars[end] == '_'
                        || (allow_digits && chars[end].is_ascii_digit()))
                {
                    end += 1;
                }
                if end < chars.len() && chars[end] == '[' {
                    if let Some(close_idx) = find_matching_delim(&chars, end, '[', ']') {
                        let cmd: String = chars[i + 1..end].iter().collect();
                        let low = cmd.to_ascii_lowercase();
                        if matches!(
                            low.as_str(),
                            "n" | "p" | "v" | "cself" | "csave" | "cdb" | "s" | "name"
                        ) {
                            found = true;
                            parts.push(cur);
                            cur = String::new();
                            i = close_idx + 1;
                            continue;
                        }
                    }
                } else if end - (i + 1) <= 6 && end < chars.len() && chars[end] == '<' {
                    if let Some(close_idx) = find_matching_delim(&chars, end, '<', '>') {
                        found = true;
                        parts.push(cur);
                        cur = String::new();
                        i = close_idx + 1;
                        continue;
                    }
                }
            }
        }
        if ch == '[' && i + 1 < chars.len() && chars[i + 1] == '[' {
            cur.push_str("[[");
            i += 2;
            continue;
        }
        if ch == '[' {
            if let Some(rel) = chars[i + 1..].iter().position(|&c| c == ']') {
                if rel > 0 {
                    found = true;
                    parts.push(cur);
                    cur = String::new();
                    i = i + 1 + rel + 1;
                    continue;
                }
            }
        }
        cur.push(ch);
        i += 1;
    }
    if !found {
        return None;
    }
    parts.push(cur);
    if parts.len() >= 2 {
        Some(parts)
    } else {
        None
    }
}

fn matches_interp_parts(text: &str, anchor: &str, parts: &[String]) -> bool {
    if parts.len() < 2 || !text.contains(anchor) {
        return false;
    }
    if !text.starts_with(&parts[0]) {
        return false;
    }
    let mut pos = parts[0].len();
    for mid in &parts[1..parts.len() - 1] {
        if let Some(found) = text[pos..].find(mid.as_str()) {
            pos += found + mid.len();
        } else {
            return false;
        }
    }
    text[pos..].ends_with(&parts[parts.len() - 1])
}

pub struct TranslationBackflowMatcher {
    exact_outputs: HashSet<String>,
    line_outputs: HashSet<String>,
    interp_patterns: Vec<(String, Vec<String>)>,
}

impl TranslationBackflowMatcher {
    pub fn from_project(project: &TranslationProject) -> Self {
        let mut exact_outputs = HashSet::new();
        let mut line_outputs = HashSet::new();
        let mut interp_patterns = Vec::new();
        let mut seen_parts: HashSet<Vec<String>> = HashSet::new();

        let mut register_exact = |val: &str| {
            if val.is_empty() {
                return;
            }
            exact_outputs.insert(val.to_string());
            let stripped = strip_markup_for_backflow(val);
            let tr_s = stripped.trim();
            if !tr_s.is_empty() {
                exact_outputs.insert(tr_s.to_string());
            }
            if val.contains('\n') {
                for ln in val.lines() {
                    let lt = ln.trim();
                    if lt.chars().count() >= 3 {
                        line_outputs.insert(lt.to_string());
                    }
                    let ls_raw = strip_markup_for_backflow(lt);
                    let ls = ls_raw.trim();
                    if ls.chars().count() >= 3 {
                        line_outputs.insert(ls.to_string());
                    }
                }
            }
        };

        let mut register_interp_parts = |parts: Vec<String>| {
            let non_ws: usize = parts
                .iter()
                .map(|p| p.chars().filter(|c| !c.is_whitespace()).count())
                .sum();
            if non_ws < 3 {
                return;
            }
            let anchor = parts
                .iter()
                .max_by_key(|p| p.trim().chars().count())
                .map(|p| p.as_str())
                .unwrap_or("");
            let anchor_trim = anchor.trim();
            if anchor_trim.chars().count() < 2
                || !anchor_trim.chars().any(|c| c.is_alphanumeric())
            {
                return;
            }
            if interp_patterns.len() < 4000 && seen_parts.insert(parts.clone()) {
                interp_patterns.push((anchor.to_string(), parts));
            }
        };

        for e in &project.entries {
            let tr = e.translated.trim();
            if tr.is_empty() || tr == e.original.trim() {
                continue;
            }
            register_exact(tr);
            let has_esc_br = tr.contains("[[");
            if has_esc_br {
                let unesc = unescape_renpy_double_brackets(tr);
                if unesc != tr {
                    register_exact(unesc.trim());
                }
            }
            // Split real interpolations ONLY on the pre-unescape text so literal
            // [[...] spans never become wildcard interpolation holes.
            let stripped = strip_markup_for_backflow(tr);
            let tr_s = stripped.trim();
            for cand in [tr, tr_s] {
                if cand.is_empty() || (!cand.contains('[') && !cand.contains('<')) {
                    continue;
                }
                if let Some(parts) = split_interp_parts(cand) {
                    let parts_have_esc = parts.iter().any(|p| p.contains("[["));
                    register_interp_parts(parts.clone());
                    if parts_have_esc {
                        let unesc_parts: Vec<String> = parts
                            .into_iter()
                            .map(|p| unescape_renpy_double_brackets(&p))
                            .collect();
                        register_interp_parts(unesc_parts);
                    }
                }
            }
        }

        Self {
            exact_outputs,
            line_outputs,
            interp_patterns,
        }
    }

    fn matches_single(&self, text: &str, stripped: &str) -> bool {
        if self.exact_outputs.contains(text)
            || (!stripped.is_empty() && self.exact_outputs.contains(stripped))
        {
            return true;
        }
        for (anchor, parts) in &self.interp_patterns {
            if matches_interp_parts(text, anchor, parts)
                || (!stripped.is_empty() && matches_interp_parts(stripped, anchor, parts))
            {
                return true;
            }
        }
        false
    }

    pub fn matches(&self, candidate: &str) -> bool {
        let c = candidate.trim();
        if c.is_empty() {
            return false;
        }
        let c_s_raw = strip_markup_for_backflow(c);
        let c_s = c_s_raw.trim();
        if self.matches_single(c, c_s) {
            return true;
        }
        if c.contains('\n') {
            let lines: Vec<&str> = c
                .lines()
                .map(|l| l.trim())
                .filter(|l| !l.is_empty())
                .collect();
            if lines.len() >= 2 {
                let all_hit = lines.iter().all(|ln| {
                    let ls_raw = strip_markup_for_backflow(ln);
                    let ls = ls_raw.trim();
                    self.exact_outputs.contains(*ln)
                        || self.line_outputs.contains(*ln)
                        || (!ls.is_empty()
                            && (self.exact_outputs.contains(ls) || self.line_outputs.contains(ls)))
                        || self
                            .interp_patterns
                            .iter()
                            .any(|(a, p)| matches_interp_parts(ln, a, p) || (!ls.is_empty() && matches_interp_parts(ls, a, p)))
                });
                if all_hit {
                    return true;
                }
            }
        }
        false
    }

    pub fn matches_for_project(&self, candidate: &str, project_is_japanese: bool) -> bool {
        if !project_is_japanese {
            return self.matches(candidate);
        }
        let c = candidate.trim();
        if c.is_empty() {
            return false;
        }
        let c_s_raw = strip_markup_for_backflow(c);
        let c_s = c_s_raw.trim();
        if self.interp_patterns.iter().any(|(anchor, parts)| {
            matches_interp_parts(c, anchor, parts)
                || (!c_s.is_empty() && matches_interp_parts(c_s, anchor, parts))
        }) {
            return true;
        }
        if c.contains('\n') && self.matches(c) {
            return true;
        }
        is_already_target_chinese(c, true) && self.matches(c)
    }
}

pub fn project_has_japanese_source(project: &TranslationProject) -> bool {
    let kana_count = project
        .entries
        .iter()
        .filter(|e| crate::ai_client::contains_kana(&e.original))
        .count();
    kana_count >= 3 || (project.entries.len() < 20 && kana_count >= 1)
}

pub fn project_targets_chinese_with_default(
    project: &TranslationProject,
    default_target_lang: &str,
) -> bool {
    let tl = project.target_lang.trim().to_ascii_lowercase();
    if !tl.is_empty() {
        return tl.starts_with("zh");
    }
    let def_tl = default_target_lang.trim().to_ascii_lowercase();
    if !def_tl.is_empty() {
        return def_tl.starts_with("zh");
    }
    let zh_tr_count = project
        .entries
        .iter()
        .filter(|e| {
            let tr = e.translated.trim();
            !tr.is_empty()
                && tr != e.original.trim()
                && has_cjk_hanzi(tr)
                && !crate::ai_client::contains_kana(tr)
        })
        .count();
    zh_tr_count >= 3
}

pub fn project_targets_chinese(project: &TranslationProject) -> bool {
    project_targets_chinese_with_default(project, "")
}

fn is_strictly_simplified_chinese_char(c: char) -> bool {
    // Strictly Simplified Chinese characters that do NOT exist in Japanese Joyo/Shinjitai kanji.
    matches!(
        c,
        '这' | '们' | '吗' | '呢' | '么' | '为' | '说' | '还' | '过' | '对'
            | '给' | '让' | '两' | '样' | '觉' | '欢' | '问' | '进' | '经' | '总'
            | '该' | '关' | '开' | '长' | '头' | '脸' | '话' | '请' | '谢' | '虽'
            | '吧' | '啊' | '嗯' | '咱' | '啥' | '闭' | '张' | '紧' | '态' | '邻'
            | '战' | '胜' | '终' | '渐' | '复' | '伟' | '边' | '现' | '时' | '间'
            | '东' | '门' | '见' | '书' | '亲' | '伤' | '优' | '险' | '线' | '剑'
            | '药' | '币' | '钱' | '买' | '卖' | '护' | '击' | '败' | '队' | '员'
            | '选' | '项' | '设' | '确' | '认' | '删' | '档' | '读' | '继' | '续'
            | '结' | '离' | '语' | '简' | '术' | '灵' | '兽' | '龙' | '骑' | '卫'
            | '师' | '职' | '业' | '验' | '补' | '饰' | '链' | '图' | '鉴' | '务'
            | '奖' | '评' | '价' | '阶' | '层' | '镇' | '馆' | '厅' | '处' | '标'
            | '记' | '录' | '页' | '种' | '类' | '级' | '满' | '损' | '坏' | '轻'
            | '远' | '获' | '赠' | '换' | '购' | '费' | '储' | '隐' | '锁' | '发'
            | '动' | '启' | '响' | '质' | '频' | '视' | '键' | '盘' | '帮' | '错'
            | '误' | '爱' | '乐' | '惊' | '绝' | '赖' | '愿' | '梦' | '忆' | '遗'
            | '谜' | '谁' | '哪' | '怎' | '从' | '别' | '强' | '实' | '历'
            | '铁' | '银' | '铜' | '钢' | '铠' | '裤' | '袜' | '环' | '坠'
            | '蓝' | '红' | '绿'
    )
}

pub fn is_already_target_chinese(raw: &str, project_is_japanese: bool) -> bool {
    let stripped = strip_markup_for_backflow(raw);
    let s = stripped.trim();
    if s.is_empty() || !has_cjk_hanzi(s) {
        return false;
    }
    if crate::ai_client::contains_kana(s)
        || crate::ai_client::contains_cyrillic(s)
        || crate::ai_client::contains_hangul(s)
    {
        return false;
    }
    if crate::ai_client::latin_word_count(s) > 1 {
        return false;
    }
    if !project_is_japanese {
        return true;
    }
    let hanzi_count = s
        .chars()
        .filter(|c| ('\u{4E00}'..='\u{9FFF}').contains(c))
        .count();
    if hanzi_count < 2 {
        return false;
    }
    s.chars().any(is_strictly_simplified_chinese_char)
}

pub fn prune_chinese_backflow_entries(project: &mut TranslationProject) -> usize {
    let matcher = TranslationBackflowMatcher::from_project(project);
    let is_jp = project_has_japanese_source(project);
    let targets_zh = project_targets_chinese(project);
    let before = project.entries.len();

    project.entries.retain(|e| {
        if e.locked || e.status == TranslationStatus::Reviewed {
            return true;
        }
        let no_foreign_src = !crate::ai_client::contains_kana(&e.original)
            && !crate::ai_client::contains_cyrillic(&e.original)
            && crate::ai_client::latin_word_count(&e.original) <= 1;
        if no_foreign_src && matcher.matches_for_project(&e.original, is_jp) {
            return false;
        }
        if targets_zh && is_already_target_chinese(&e.original, is_jp) {
            return false;
        }
        true
    });

    let pruned = before.saturating_sub(project.entries.len());
    if pruned > 0 {
        project.updated_at = now_unix_secs();
    }
    pruned
}

pub fn merge_extracted_items(
    project: &mut TranslationProject,
    items: &[(String, String)],
) -> usize {
    let mut index_by_orig: HashMap<String, usize> = project
        .entries
        .iter()
        .enumerate()
        .map(|(i, e)| (e.original.clone(), i))
        .collect();

    let now = now_unix_secs();
    let mut added = 0usize;
    for (orig, ctx) in items {
        if !is_translatable_text(orig) {
            continue;
        }
        if let Some(&idx) = index_by_orig.get(orig) {
            let cur_ctx = project.entries[idx].context.trim();
            let upgrade_to_speaker = !ctx.is_empty()
                && crate::ai_client::is_standalone_speaker_context(ctx)
                && matches!(
                    cur_ctx,
                    "" | "renpy.text" | "renpy.string" | "renpy.screen" | "realtime"
                );
            if (cur_ctx.is_empty() && !ctx.is_empty()) || upgrade_to_speaker {
                project.entries[idx].context = ctx.clone();
            }
        } else {
            let idx = project.entries.len();
            index_by_orig.insert(orig.clone(), idx);
            project.entries.push(TranslationEntry {
                original: orig.clone(),
                translated: String::new(),
                context: ctx.clone(),
                status: TranslationStatus::Untranslated,
                locked: false,
                warning: None,
                updated_at: now,
            });
            added += 1;
        }
    }
    if added > 0 {
        project.updated_at = now;
    }
    added
}

pub fn to_dictionary_map(project: &TranslationProject) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for e in &project.entries {
        if !e.translated.trim().is_empty()
            && (e.locked || !is_single_junk_char(e.original.trim()))
        {
            map.insert(e.original.clone(), e.translated.clone());
        }
    }
    map
}