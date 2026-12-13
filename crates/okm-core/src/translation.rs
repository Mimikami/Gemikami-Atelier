use crate::ai_client::check_control_token_mismatch;
use crate::storage::{default_data_dir, sanitize_game_id};
use crate::CoreError;
use okm_protocol::EngineId;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TranslationStatus {
    #[default]
    Untranslated,
    Machine,
    Reviewed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationEntry {
    pub original: String,
    #[serde(default)]
    pub translated: String,
    #[serde(default)]
    pub context: String,
    #[serde(default)]
    pub status: TranslationStatus,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub warning: Option<String>,
    #[serde(default)]
    pub updated_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationProject {
    pub project_id: String,
    pub title: String,
    #[serde(default = "default_auto")]
    pub source_lang: String,
    #[serde(default = "default_zh")]
    pub target_lang: String,
    #[serde(default)]
    pub entries: Vec<TranslationEntry>,
    #[serde(default)]
    pub term_glossary: HashMap<String, String>,
    #[serde(default)]
    pub updated_at: u64,
}

fn default_auto() -> String {
    "auto".to_string()
}

fn default_zh() -> String {
    "zh-CN".to_string()
}

pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationProjectSummary {
    pub project_id: String,
    pub title: String,
    pub total: usize,
    pub translated: usize,
    pub untranslated: usize,
    pub reviewed: usize,
    pub warnings: usize,
    pub term_count: usize,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExportFormat {
    ManualTransJson,
    ProjectJson,
    Csv,
    TxtLines,
    TxtBilingual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ImportFormat {
    Auto,
    ManualTransJson,
    ProjectJson,
    Csv,
    TxtLines,
    TxtBilingual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ImportMergeMode {
    FillUntranslated,
    OverwriteUnlocked,
    OverwriteAll,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub detected_format: String,
    pub total_in_file: usize,
    pub updated: usize,
    pub added: usize,
    pub skipped_locked: usize,
    pub skipped_existing: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractReport {
    pub static_found: usize,
    pub runtime_found: usize,
    pub added: usize,
    pub total_entries: usize,
    pub note: Option<String>,
}

pub fn translations_dir() -> PathBuf {
    default_data_dir().join("translations")
}

pub fn project_path_in(base_dir: &Path, project_id: &str) -> PathBuf {
    base_dir
        .join("translations")
        .join(format!("{}.json", sanitize_game_id(project_id)))
}

pub fn project_path(project_id: &str) -> PathBuf {
    project_path_in(&default_data_dir(), project_id)
}

impl TranslationProject {
    pub fn new(project_id: &str, title: &str) -> Self {
        Self {
            project_id: sanitize_game_id(project_id),
            title: if title.trim().is_empty() {
                project_id.to_string()
            } else {
                title.trim().to_string()
            },
            source_lang: default_auto(),
            target_lang: default_zh(),
            entries: Vec::new(),
            term_glossary: HashMap::new(),
            updated_at: now_unix_secs(),
        }
    }

    pub fn summary(&self) -> TranslationProjectSummary {
        let mut translated = 0usize;
        let mut reviewed = 0usize;
        let mut warnings = 0usize;
        for e in &self.entries {
            if !e.translated.trim().is_empty() {
                translated += 1;
            }
            if e.status == TranslationStatus::Reviewed {
                reviewed += 1;
            }
            if e.warning.is_some() {
                warnings += 1;
            }
        }
        TranslationProjectSummary {
            project_id: self.project_id.clone(),
            title: self.title.clone(),
            total: self.entries.len(),
            translated,
            untranslated: self.entries.len().saturating_sub(translated),
            reviewed,
            warnings,
            term_count: self.term_glossary.len(),
            updated_at: self.updated_at,
        }
    }
}

pub fn load_or_create_project_in(
    base_dir: &Path,
    project_id: &str,
    title: &str,
) -> Result<TranslationProject, CoreError> {
    let path = project_path_in(base_dir, project_id);
    if path.is_file() {
        let raw = fs::read_to_string(&path)?;
        let mut proj: TranslationProject = serde_json::from_str(&raw)?;
        if !title.trim().is_empty() && proj.title.trim().is_empty() {
            proj.title = title.trim().to_string();
        }
        return Ok(proj);
    }
    Ok(TranslationProject::new(project_id, title))
}

pub fn load_or_create_project(
    project_id: &str,
    title: &str,
) -> Result<TranslationProject, CoreError> {
    load_or_create_project_in(&default_data_dir(), project_id, title)
}

pub fn save_project_atomic_in(
    base_dir: &Path,
    project: &TranslationProject,
) -> Result<PathBuf, CoreError> {
    let path = project_path_in(base_dir, &project.project_id);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(project)?;
    fs::write(&tmp, bytes)?;
    fs::rename(&tmp, &path)?;
    Ok(path)
}

pub fn save_project_atomic(project: &TranslationProject) -> Result<PathBuf, CoreError> {
    save_project_atomic_in(&default_data_dir(), project)
}

pub fn list_projects_in(base_dir: &Path) -> Result<Vec<TranslationProjectSummary>, CoreError> {
    let dir = base_dir.join("translations");
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("json") {
            if let Ok(raw) = fs::read_to_string(&p) {
                if let Ok(proj) = serde_json::from_str::<TranslationProject>(&raw) {
                    out.push(proj.summary());
                }
            }
        }
    }
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(out)
}

pub fn list_projects() -> Result<Vec<TranslationProjectSummary>, CoreError> {
    list_projects_in(&default_data_dir())
}

pub fn delete_project_in(base_dir: &Path, project_id: &str) -> Result<bool, CoreError> {
    let path = project_path_in(base_dir, project_id);
    if path.is_file() {
        fs::remove_file(&path)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

pub fn delete_project(project_id: &str) -> Result<bool, CoreError> {
    delete_project_in(&default_data_dir(), project_id)
}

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

fn has_any_letter_or_cjk(s: &str) -> bool {
    s.chars().any(|c| c.is_alphabetic() || has_cjk_or_kana_char(c))
}

#[inline]
fn has_cjk_or_kana_char(c: char) -> bool {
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
                crate::ai_client::try_repair_renpy_markup(&e.original, &e.translated)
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
    let backflow_pruned = prune_chinese_backflow_entries(project);
    pruned + repaired + cleared + backflow_pruned
}

fn has_cjk_hanzi(s: &str) -> bool {
    s.chars().any(|c| ('\u{4E00}'..='\u{9FFF}').contains(&c))
}

fn strip_markup_for_backflow(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            if matches!(next, '.' | '^' | '|' | '!' | '<' | '>' | '{' | '}' | '$') {
                i += 2;
                continue;
            }
            if next.is_ascii_alphabetic() {
                let mut end = i + 2;
                while end < chars.len() && chars[end].is_ascii_alphabetic() {
                    end += 1;
                }
                if end < chars.len() && chars[end] == '[' {
                    if let Some(rel) = chars[end + 1..].iter().position(|&c| c == ']') {
                        i = end + 1 + rel + 1;
                        continue;
                    }
                }
            }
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
        if ch == '\\' && i + 1 < chars.len() && matches!(chars[i + 1], '[' | ']' | '\\') {
            cur.push(ch);
            cur.push(chars[i + 1]);
            i += 2;
            continue;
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

        for e in &project.entries {
            let tr = e.translated.trim();
            if tr.is_empty() || tr == e.original.trim() {
                continue;
            }
            exact_outputs.insert(tr.to_string());
            let stripped = strip_markup_for_backflow(tr);
            let tr_s = stripped.trim();
            if !tr_s.is_empty() {
                exact_outputs.insert(tr_s.to_string());
            }
            if tr.contains('\n') {
                for ln in tr.lines() {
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
            for cand in [tr, tr_s] {
                if cand.is_empty() || !cand.contains('[') {
                    continue;
                }
                if let Some(parts) = split_interp_parts(cand) {
                    let non_ws: usize = parts
                        .iter()
                        .map(|p| p.chars().filter(|c| !c.is_whitespace()).count())
                        .sum();
                    if non_ws < 3 {
                        continue;
                    }
                    let anchor = parts
                        .iter()
                        .max_by_key(|p| p.trim().chars().count())
                        .map(|p| p.as_str())
                        .unwrap_or("");
                    if anchor.trim().chars().count() < 2 {
                        continue;
                    }
                    if interp_patterns.len() < 4000 && seen_parts.insert(parts.clone()) {
                        interp_patterns.push((anchor.to_string(), parts));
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

pub fn project_targets_chinese(project: &TranslationProject) -> bool {
    let tl = project.target_lang.trim().to_ascii_lowercase();
    if !tl.is_empty() {
        return tl.starts_with("zh");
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

pub fn is_already_target_chinese(raw: &str, project_is_japanese: bool) -> bool {
    let s = raw.trim();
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
    if hanzi_count < 4 {
        return false;
    }
    s.chars().any(|c| {
        matches!(
            c,
            '这' | '们' | '吗' | '呢' | '么' | '为' | '说' | '还' | '过' | '对'
                | '给' | '让' | '两' | '样' | '觉' | '欢' | '问' | '进' | '经' | '总'
                | '该' | '关' | '开' | '长' | '头' | '脸' | '话' | '请' | '谢' | '虽'
                | '吧' | '啊' | '嗯' | '咱' | '啥' | '闭' | '张' | '紧' | '态' | '邻'
                | '战' | '胜' | '终' | '渐' | '复' | '伟' | '边' | '现' | '时' | '间'
                | '东' | '门' | '见' | '书' | '亲' | '伤' | '优'
        )
    })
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
            if project.entries[idx].context.is_empty() && !ctx.is_empty() {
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

fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

fn parse_csv_rows(input: &str) -> Vec<Vec<String>> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut cell = String::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0usize;
    let mut in_quotes = false;

    while i < chars.len() {
        let c = chars[i];
        if in_quotes {
            if c == '"' {
                if i + 1 < chars.len() && chars[i + 1] == '"' {
                    cell.push('"');
                    i += 2;
                    continue;
                } else {
                    in_quotes = false;
                }
            } else {
                cell.push(c);
            }
        } else if c == '"' && cell.is_empty() {
            in_quotes = true;
        } else if c == ',' {
            row.push(std::mem::take(&mut cell));
        } else if c == '\r' {
            if i + 1 < chars.len() && chars[i + 1] == '\n' {
                i += 1;
            }
            row.push(std::mem::take(&mut cell));
            rows.push(std::mem::take(&mut row));
        } else if c == '\n' {
            row.push(std::mem::take(&mut cell));
            rows.push(std::mem::take(&mut row));
        } else {
            cell.push(c);
        }
        i += 1;
    }

    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

fn escape_single_line(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\r', "\\r")
        .replace('\n', "\\n")
}

fn unescape_single_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() {
            match chars[i + 1] {
                'n' => {
                    out.push('\n');
                    i += 2;
                    continue;
                }
                'r' => {
                    out.push('\r');
                    i += 2;
                    continue;
                }
                '\\' => {
                    out.push('\\');
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

pub fn export_project_text(
    project: &TranslationProject,
    format: ExportFormat,
    only_translated: bool,
) -> Result<String, CoreError> {
    let filtered: Vec<&TranslationEntry> = project
        .entries
        .iter()
        .filter(|e| !only_translated || !e.translated.trim().is_empty())
        .collect();

    match format {
        ExportFormat::ManualTransJson => {
            let mut map = Map::new();
            for e in filtered {
                map.insert(e.original.clone(), Value::String(e.translated.clone()));
            }
            Ok(serde_json::to_string_pretty(&Value::Object(map))?)
        }
        ExportFormat::ProjectJson => {
            if only_translated {
                let mut cloned = project.clone();
                cloned.entries.retain(|e| !e.translated.trim().is_empty());
                Ok(serde_json::to_string_pretty(&cloned)?)
            } else {
                Ok(serde_json::to_string_pretty(project)?)
            }
        }
        ExportFormat::Csv => {
            let mut out = String::from("\u{FEFF}original,translated,status,locked,context\r\n");
            for e in filtered {
                let status_str = match e.status {
                    TranslationStatus::Untranslated => "untranslated",
                    TranslationStatus::Machine => "machine",
                    TranslationStatus::Reviewed => "reviewed",
                };
                out.push_str(&format!(
                    "{},{},{},{},{}\r\n",
                    csv_escape(&e.original),
                    csv_escape(&e.translated),
                    status_str,
                    e.locked,
                    csv_escape(&e.context),
                ));
            }
            Ok(out)
        }
        ExportFormat::TxtLines => {
            let mut lines = Vec::with_capacity(filtered.len());
            for e in filtered {
                let val = if only_translated {
                    &e.translated
                } else {
                    &e.original
                };
                lines.push(escape_single_line(val));
            }
            Ok(lines.join("\n"))
        }
        ExportFormat::TxtBilingual => {
            let mut out = String::new();
            for e in filtered {
                out.push_str("===ORIG===\n");
                out.push_str(&e.original);
                out.push_str("\n===TRANS===\n");
                out.push_str(&e.translated);
                out.push_str("\n===END===\n\n");
            }
            Ok(out)
        }
    }
}

pub fn detect_import_format(raw: &str) -> ImportFormat {
    let clean = raw.trim_start_matches('\u{FEFF}').trim_start();
    if clean.contains("===ORIG===") && clean.contains("===TRANS===") {
        return ImportFormat::TxtBilingual;
    }
    if clean.starts_with('{') {
        if let Ok(val) = serde_json::from_str::<Value>(clean) {
            if val.get("entries").and_then(|v| v.as_array()).is_some() {
                return ImportFormat::ProjectJson;
            }
            if val.is_object() {
                return ImportFormat::ManualTransJson;
            }
        }
    }
    let first_line = clean.lines().next().unwrap_or("");
    if first_line.contains("original") && first_line.contains("translated") && first_line.contains(',') {
        return ImportFormat::Csv;
    }
    ImportFormat::TxtLines
}

struct ParsedImportItem {
    original: String,
    translated: String,
    context: Option<String>,
    status: Option<TranslationStatus>,
    locked: Option<bool>,
}

fn parse_txt_bilingual(clean: &str) -> Result<Vec<ParsedImportItem>, CoreError> {
    let mut out = Vec::new();
    let mut rest = clean;
    while let Some(orig_pos) = rest.find("===ORIG===") {
        let after_orig = &rest[orig_pos + "===ORIG===".len()..];
        let after_orig = after_orig.strip_prefix("\r\n").or_else(|| after_orig.strip_prefix('\n')).unwrap_or(after_orig);
        let Some(trans_pos) = after_orig.find("===TRANS===") else {
            break;
        };
        let orig = after_orig[..trans_pos]
            .trim_end_matches(&['\r', '\n'][..])
            .to_string();
        let after_trans = &after_orig[trans_pos + "===TRANS===".len()..];
        let after_trans = after_trans.strip_prefix("\r\n").or_else(|| after_trans.strip_prefix('\n')).unwrap_or(after_trans);
        let Some(end_pos) = after_trans.find("===END===") else {
            break;
        };
        let trans = after_trans[..end_pos]
            .trim_end_matches(&['\r', '\n'][..])
            .to_string();
        out.push(ParsedImportItem {
            original: orig,
            translated: trans,
            context: None,
            status: None,
            locked: None,
        });
        rest = &after_trans[end_pos + "===END===".len()..];
    }
    Ok(out)
}

pub fn import_project_text(
    project: &mut TranslationProject,
    raw: &str,
    requested_format: ImportFormat,
    merge_mode: ImportMergeMode,
    add_missing: bool,
) -> Result<ImportReport, CoreError> {
    let clean = raw.trim_start_matches('\u{FEFF}');
    let fmt = match requested_format {
        ImportFormat::Auto => detect_import_format(clean),
        other => other,
    };

    let format_name = match fmt {
        ImportFormat::ManualTransJson => "manual-trans-json",
        ImportFormat::ProjectJson => "project-json",
        ImportFormat::Csv => "csv",
        ImportFormat::TxtLines => "txt-lines",
        ImportFormat::TxtBilingual => "txt-bilingual",
        ImportFormat::Auto => "auto",
    }
    .to_string();

    let items: Vec<ParsedImportItem> = match fmt {
        ImportFormat::ManualTransJson => {
            let val: Value = serde_json::from_str(clean.trim())?;
            let Some(obj) = val.as_object() else {
                return Err(CoreError::InvalidConfig("JSON 根节点必须是对象".into()));
            };
            let mut list = Vec::new();
            for (k, v) in obj {
                if k.starts_with("MTool_Meta_DO_NOT_REMOVE") {
                    continue;
                }
                if let Some(s) = v.as_str() {
                    list.push(ParsedImportItem {
                        original: k.clone(),
                        translated: s.to_string(),
                        context: None,
                        status: None,
                        locked: None,
                    });
                }
            }
            list
        }
        ImportFormat::ProjectJson => {
            let imported: TranslationProject = serde_json::from_str(clean.trim())?;
            for (tk, tv) in imported.term_glossary {
                project.term_glossary.entry(tk).or_insert(tv);
            }
            imported
                .entries
                .into_iter()
                .map(|e| ParsedImportItem {
                    original: e.original,
                    translated: e.translated,
                    context: if e.context.is_empty() { None } else { Some(e.context) },
                    status: Some(e.status),
                    locked: Some(e.locked),
                })
                .collect()
        }
        ImportFormat::Csv => {
            let rows = parse_csv_rows(clean);
            if rows.is_empty() {
                Vec::new()
            } else {
                let header = &rows[0];
                let idx_orig = header.iter().position(|h| h.trim().eq_ignore_ascii_case("original")).unwrap_or(0);
                let idx_trans = header.iter().position(|h| h.trim().eq_ignore_ascii_case("translated")).unwrap_or(1);
                let idx_status = header.iter().position(|h| h.trim().eq_ignore_ascii_case("status"));
                let idx_locked = header.iter().position(|h| h.trim().eq_ignore_ascii_case("locked"));
                let idx_ctx = header.iter().position(|h| h.trim().eq_ignore_ascii_case("context"));
                let mut list = Vec::new();
                for r in rows.iter().skip(1) {
                    let Some(orig) = r.get(idx_orig) else { continue; };
                    if orig.is_empty() {
                        continue;
                    }
                    let trans = r.get(idx_trans).cloned().unwrap_or_default();
                    let status = idx_status.and_then(|i| r.get(i)).and_then(|s| match s.trim() {
                        "reviewed" => Some(TranslationStatus::Reviewed),
                        "machine" => Some(TranslationStatus::Machine),
                        "untranslated" => Some(TranslationStatus::Untranslated),
                        _ => None,
                    });
                    let locked = idx_locked
                        .and_then(|i| r.get(i))
                        .map(|s| s.trim().eq_ignore_ascii_case("true"));
                    let context = idx_ctx
                        .and_then(|i| r.get(i))
                        .filter(|s| !s.is_empty())
                        .cloned();
                    list.push(ParsedImportItem {
                        original: orig.clone(),
                        translated: trans,
                        context,
                        status,
                        locked,
                    });
                }
                list
            }
        }
        ImportFormat::TxtBilingual => parse_txt_bilingual(clean)?,
        ImportFormat::TxtLines => {
            let lines: Vec<&str> = clean.lines().collect();
            let has_tabs = lines.iter().any(|l| l.contains('\t'));
            if has_tabs {
                lines
                    .into_iter()
                    .filter_map(|l| {
                        let (o, t) = l.split_once('\t')?;
                        Some(ParsedImportItem {
                            original: unescape_single_line(o),
                            translated: unescape_single_line(t),
                            context: None,
                            status: None,
                            locked: None,
                        })
                    })
                    .collect()
            } else if lines.len() == project.entries.len() {
                lines
                    .into_iter()
                    .enumerate()
                    .map(|(idx, line)| ParsedImportItem {
                        original: project.entries[idx].original.clone(),
                        translated: unescape_single_line(line),
                        context: None,
                        status: None,
                        locked: None,
                    })
                    .collect()
            } else {
                // Treat each non-empty line as a new original entry to import
                lines
                    .into_iter()
                    .filter(|l| !l.trim().is_empty())
                    .map(|l| ParsedImportItem {
                        original: unescape_single_line(l),
                        translated: String::new(),
                        context: None,
                        status: None,
                        locked: None,
                    })
                    .collect()
            }
        }
        ImportFormat::Auto => unreachable!(),
    };

    let total_in_file = items.len();
    let mut index_by_orig: HashMap<String, usize> = project
        .entries
        .iter()
        .enumerate()
        .map(|(i, e)| (e.original.clone(), i))
        .collect();

    let now = now_unix_secs();
    let mut updated = 0usize;
    let mut added = 0usize;
    let mut skipped_locked = 0usize;
    let mut skipped_existing = 0usize;

    for item in items {
        if item.original.is_empty() {
            continue;
        }
        if let Some(&idx) = index_by_orig.get(&item.original) {
            let entry = &mut project.entries[idx];
            if item.translated.trim().is_empty() {
                continue;
            }
            if entry.locked && merge_mode != ImportMergeMode::OverwriteAll {
                skipped_locked += 1;
                continue;
            }
            if !entry.translated.trim().is_empty() && merge_mode == ImportMergeMode::FillUntranslated {
                skipped_existing += 1;
                continue;
            }
            entry.translated = item.translated;
            entry.status = item.status.unwrap_or(TranslationStatus::Reviewed);
            if let Some(lk) = item.locked {
                entry.locked = lk;
            }
            if let Some(ctx) = item.context {
                if entry.context.is_empty() {
                    entry.context = ctx;
                }
            }
            entry.warning = check_control_token_mismatch(&entry.original, &entry.translated);
            entry.updated_at = now;
            updated += 1;
        } else if add_missing {
            let idx = project.entries.len();
            index_by_orig.insert(item.original.clone(), idx);
            let status = if item.translated.trim().is_empty() {
                TranslationStatus::Untranslated
            } else {
                item.status.unwrap_or(TranslationStatus::Reviewed)
            };
            let warning = if item.translated.trim().is_empty() {
                None
            } else {
                check_control_token_mismatch(&item.original, &item.translated)
            };
            project.entries.push(TranslationEntry {
                original: item.original,
                translated: item.translated,
                context: item.context.unwrap_or_default(),
                status,
                locked: item.locked.unwrap_or(false),
                warning,
                updated_at: now,
            });
            added += 1;
        }
    }

    if updated > 0 || added > 0 {
        project.updated_at = now;
    }

    Ok(ImportReport {
        detected_format: format_name,
        total_in_file,
        updated,
        added,
        skipped_locked,
        skipped_existing,
    })
}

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

fn is_comma_param_list(raw: &str) -> bool {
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

fn extract_json_value_recursive(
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

fn is_pure_mvmz_choice_condition(raw: &str) -> bool {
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
                    push_extracted(out, seen, s, ctx);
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

fn extract_tyrano_static(game_dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    for cand in [
        game_dir.join("data").join("scenario"),
        game_dir.join("resources").join("app").join("data").join("scenario"),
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
        if let Ok(raw) = fs::read_to_string(&file) {
            for line in raw.lines() {
                let t = line.trim();
                if t.is_empty() || t.starts_with(';') || t.starts_with('*') {
                    continue;
                }
                if t.starts_with('@') || t.starts_with('[') {
                    if let Some(txt) = extract_quoted_attr(t, "text") {
                        push_extracted(&mut out, &mut seen, &txt, &format!("{fname} glink"));
                    }
                    if let Some(name) = extract_quoted_attr(t, "name") {
                        if t.contains("chara_ptext") {
                            push_extracted(&mut out, &mut seen, &name, &format!("{fname} speaker"));
                        }
                    }
                    if t.contains("chara_new") {
                        if let Some(jname) = extract_quoted_attr(t, "jname") {
                            push_extracted(&mut out, &mut seen, &jname, &format!("{fname} chara"));
                        }
                    }
                    if t.starts_with('@') {
                        continue;
                    }
                }
                let plain = strip_tyrano_inline_tags(t);
                if is_translatable_text(&plain) {
                    push_extracted(&mut out, &mut seen, t, &fname);
                }
            }
        }
    }
    let mut js_files = Vec::new();
    for cand in [
        game_dir.join("data").join("others"),
        game_dir.join("resources").join("app").join("data").join("others"),
    ] {
        if cand.is_dir() {
            collect_files_recursive(&cand, "js", &mut js_files, None);
        }
    }
    js_files.sort();
    for jf in js_files.into_iter().take(150) {
        let fname = jf.file_name().and_then(|s| s.to_str()).unwrap_or("other.js");
        if let Ok(src) = fs::read_to_string(&jf) {
            extract_js_string_literals(&src, &format!("TyranoJS:{fname}"), &mut out, &mut seen);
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

fn extract_renpy_static(game_dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    let game_sub = game_dir.join("game");
    if game_sub.is_dir() {
        collect_files_recursive(&game_sub, "rpy", &mut files, Some("tl"));
    }
    files.sort();
    for file in files {
        let fname = file
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("script.rpy")
            .to_string();
        if let Ok(raw) = fs::read_to_string(&file) {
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
                                push_extracted(&mut out, &mut seen, first, &format!("{fname} char"));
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
                            push_extracted(&mut out, &mut seen, first, &format!("{fname} menu"));
                        }
                    } else if t.contains("_(") || t.starts_with("text ") || t.starts_with("textbutton ") {
                        for s in strs {
                            if is_safe_code_string(&s) {
                                push_extracted(&mut out, &mut seen, &s, &format!("{fname} ui"));
                            }
                        }
                    } else if let Some(last) = strs.last() {
                        push_extracted(&mut out, &mut seen, last, &fname);
                    }
                }
            }
        }
    }
    out
}

fn extract_krkr_static(game_dir: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut ks_files = Vec::new();
    let mut tjs_files = Vec::new();
    for cand in [game_dir.to_path_buf(), game_dir.join("data"), game_dir.join("scenario")] {
        if cand.is_dir() {
            collect_files_recursive(&cand, "ks", &mut ks_files, None);
            collect_files_recursive(&cand, "tjs", &mut tjs_files, None);
        }
    }
    ks_files.sort();
    ks_files.dedup();
    tjs_files.sort();
    tjs_files.dedup();
    for kf in ks_files.into_iter().take(400) {
        let fname = kf.file_name().and_then(|s| s.to_str()).unwrap_or("scenario.ks");
        if let Ok(raw) = fs::read_to_string(&kf) {
            for line in raw.lines() {
                let t = line.trim();
                if t.is_empty() || t.starts_with(';') || t.starts_with('*') || t.starts_with('@') {
                    continue;
                }
                if let Some(ch_txt) = extract_quoted_attr(t, "text") {
                    if is_safe_code_string(&ch_txt) {
                        push_extracted(&mut out, &mut seen, &ch_txt, fname);
                    }
                }
                if t.starts_with('[') && t.ends_with(']') {
                    continue;
                }
                let plain = strip_tyrano_inline_tags(t);
                if has_cjk_or_kana(&plain) && is_translatable_text(&plain) {
                    push_extracted(&mut out, &mut seen, t, fname);
                }
            }
        }
    }
    for tf in tjs_files.into_iter().take(400) {
        let fname = tf.file_name().and_then(|s| s.to_str()).unwrap_or("script.tjs");
        if let Ok(src) = fs::read_to_string(&tf) {
            extract_js_string_literals(&src, &format!("KRKR:{fname}"), &mut out, &mut seen);
        }
    }
    out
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
    use super::*;
    use uuid::Uuid;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(prefix: &str) -> Self {
            let p =
                std::env::temp_dir().join(format!("okm_{prefix}_{}", Uuid::new_v4().simple()));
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
    fn export_and_import_all_formats_and_merge_modes() {
        let mut proj = TranslationProject::new("g1", "Test Game");
        merge_extracted_items(
            &mut proj,
            &[
                ("ポーション".into(), "Items#1.name".into()),
                ("勇者\n冒険へ".into(), "Map001".into()),
                ("魔王, \"城\"".into(), "Map002".into()),
            ],
        );
        proj.entries[0].translated = "治疗药水".into();
        proj.entries[0].status = TranslationStatus::Reviewed;
        proj.entries[0].locked = true;
        proj.entries[1].translated = "勇者\n踏上冒险".into();
        proj.entries[1].status = TranslationStatus::Machine;

        // 1. ManualTransFile.json
        let mtool = export_project_text(&proj, ExportFormat::ManualTransJson, false).unwrap();
        assert_eq!(detect_import_format(&mtool), ImportFormat::ManualTransJson);

        // 2. CSV UTF-8 BOM
        let csv = export_project_text(&proj, ExportFormat::Csv, false).unwrap();
        assert!(csv.starts_with('\u{FEFF}'));
        assert_eq!(detect_import_format(&csv), ImportFormat::Csv);

        // 3. TxtBilingual
        let bi = export_project_text(&proj, ExportFormat::TxtBilingual, false).unwrap();
        assert_eq!(detect_import_format(&bi), ImportFormat::TxtBilingual);

        // 4. ProjectJson
        let pjson = export_project_text(&proj, ExportFormat::ProjectJson, false).unwrap();
        assert_eq!(detect_import_format(&pjson), ImportFormat::ProjectJson);

        // Test merge modes on a fresh project
        let mut target = TranslationProject::new("g2", "Target");
        merge_extracted_items(
            &mut target,
            &[
                ("ポーション".into(), "".into()),
                ("勇者\n冒険へ".into(), "".into()),
                ("魔王, \"城\"".into(), "".into()),
            ],
        );
        target.entries[0].translated = "旧药水".into();
        target.entries[0].locked = true;
        target.entries[1].translated = "旧冒险".into();

        // FillUntranslated only fills index 2
        let rep1 = import_project_text(
            &mut target,
            &csv,
            ImportFormat::Auto,
            ImportMergeMode::FillUntranslated,
            false,
        )
        .unwrap();
        assert_eq!(rep1.skipped_existing, 1);
        assert_eq!(rep1.skipped_locked, 1);
        assert_eq!(target.entries[0].translated, "旧药水");
        assert_eq!(target.entries[1].translated, "旧冒险");

        // OverwriteUnlocked updates index 1 from TxtBilingual, skips locked index 0
        let rep2 = import_project_text(
            &mut target,
            &bi,
            ImportFormat::Auto,
            ImportMergeMode::OverwriteUnlocked,
            false,
        )
        .unwrap();
        assert_eq!(rep2.updated, 1);
        assert_eq!(rep2.skipped_locked, 1);
        assert_eq!(target.entries[0].translated, "旧药水");
        assert_eq!(target.entries[1].translated, "勇者\n踏上冒险");

        // OverwriteAll updates even locked index 0
        let rep3 = import_project_text(
            &mut target,
            &mtool,
            ImportFormat::Auto,
            ImportMergeMode::OverwriteAll,
            false,
        )
        .unwrap();
        assert_eq!(rep3.updated, 2);
        assert_eq!(target.entries[0].translated, "治疗药水");

        // TxtLines 1:1 roundtrip
        let lines_only = export_project_text(&proj, ExportFormat::TxtLines, true).unwrap();
        let mut target_lines = TranslationProject::new("g3", "Lines");
        merge_extracted_items(
            &mut target_lines,
            &[("ポーション".into(), "".into()), ("勇者\n冒険へ".into(), "".into())],
        );
        let rep4 = import_project_text(
            &mut target_lines,
            &lines_only,
            ImportFormat::TxtLines,
            ImportMergeMode::FillUntranslated,
            false,
        )
        .unwrap();
        assert_eq!(rep4.updated, 2);
        assert_eq!(target_lines.entries[1].translated, "勇者\n踏上冒险");
    }

    #[test]
    fn static_extractors_mvmz_tyrano_renpy() {
        let dir = TempDir::new("static_ext");

        // MV/MZ fixture
        let mv_data = dir.0.join("mv").join("data");
        fs::create_dir_all(&mv_data).unwrap();
        fs::write(
            mv_data.join("System.json"),
            r#"{"gameTitle":"魔王討伐","currencyUnit":"G","elements":["","炎"]}"#,
        )
        .unwrap();
        fs::write(
            mv_data.join("Items.json"),
            r#"[null,{"id":1,"name":"薬草","description":"HP回復","note":"<tag>"}]"#,
        )
        .unwrap();
        fs::write(
            mv_data.join("Map001.json"),
            r#"{"displayName":"始まりの村","events":[null,{"pages":[{"list":[{"code":401,"parameters":["ようこそ！"]},{"code":401,"parameters":["旅人よ"]},{"code":102,"parameters":[["はい","いいえ"]]}]}]}]}"#,
        )
        .unwrap();
        let mv_items = extract_static_game_text(&dir.0.join("mv"), EngineId::RmMvmz).unwrap();
        let mv_set: HashSet<String> = mv_items.into_iter().map(|(o, _)| o).collect();
        assert!(mv_set.contains("魔王討伐"));
        assert!(mv_set.contains("薬草"));
        assert!(!mv_set.contains("<tag>"));
        assert!(mv_set.contains("ようこそ！\n旅人よ"));
        assert!(mv_set.contains("はい"));

        // Tyrano fixture
        let ty_scen = dir.0.join("tyrano").join("data").join("scenario");
        fs::create_dir_all(&ty_scen).unwrap();
        fs::write(
            ty_scen.join("first.ks"),
            "; comment\n*start\n[chara_ptext name=\"アリス\"]\nこんにちは！[r]\n[glink text=\"進む\"]\n",
        )
        .unwrap();
        let ty_items =
            extract_static_game_text(&dir.0.join("tyrano"), EngineId::TyranoWebshell).unwrap();
        let ty_set: HashSet<String> = ty_items.into_iter().map(|(o, _)| o).collect();
        assert!(ty_set.contains("アリス"));
        assert!(ty_set.contains("こんにちは！"));
        assert!(!ty_set.contains("こんにちは！[r]"));
        assert!(ty_set.contains("進む"));

        // Ren'Py fixture
        let rp_game = dir.0.join("renpy").join("game");
        fs::create_dir_all(&rp_game).unwrap();
        fs::write(
            rp_game.join("script.rpy"),
            "label start:\n    e \"おはよう！\"\n    menu:\n        \"出かける\":\n            pass\n",
        )
        .unwrap();
        let rp_items = extract_static_game_text(&dir.0.join("renpy"), EngineId::Renpy).unwrap();
        let rp_set: HashSet<String> = rp_items.into_iter().map(|(o, _)| o).collect();
        assert!(rp_set.contains("おはよう！"));
        assert!(rp_set.contains("出かける"));
    }

    #[test]
    fn static_extractors_deep_mvmz_and_krkr() {
        let dir = TempDir::new("deep_ext");
        let mv_root = dir.0.join("mv_deep");
        let mv_data = mv_root.join("data");
        let mv_plugins = mv_root.join("js").join("plugins");
        fs::create_dir_all(&mv_data).unwrap();
        fs::create_dir_all(&mv_plugins).unwrap();

        fs::write(
            mv_data.join("MapInfos.json"),
            r#"[null,{"id":1,"name":"王都広場"}]"#,
        )
        .unwrap();
        fs::write(
            mv_data.join("Quests.json"),
            r#"[{"title":"幻の薬草を探せ","image":"quest_bg.png"}]"#,
        )
        .unwrap();
        fs::write(
            mv_data.join("Map001.json"),
            r#"{"displayName":"街","note":"<Title:秘密の部屋>\n<Eval:if(a>1){}>","events":[null,{"pages":[{"list":[{"code":102,"parameters":[["\\N[39]en(s[37])","その他①","変更しない"]]},{"code":122,"parameters":[10,10,0,4,"\"変数スクリプト\""]},{"code":357,"parameters":["Plugin","Cmd","",{ "label":"クエスト開始", "picture":"btn.png" }]},{"code":355,"parameters":["showToast(\"セーブ完了\"); // コメント"]}]}]}]}"#,
        )
        .unwrap();
        fs::write(
            mv_root.join("js").join("plugins.js"),
            r#"var $plugins = [{"name":"CustomHUD","status":true,"parameters":{"menuName":"日程表","nested":"{\"subLabel\":\"体力ゲージ\"}"}}];"#,
        )
        .unwrap();
        fs::write(
            mv_plugins.join("CustomHUD.js"),
            "/* @help ヘルプコメント */\nfunction draw() {\n  const ok = \"スタミナ不足\";\n  const img = \"bg_hud.png\";\n}\n",
        )
        .unwrap();

        let mv_items = extract_static_game_text(&mv_root, EngineId::RmMvmz).unwrap();
        let mv_set: HashSet<String> = mv_items.into_iter().map(|(o, _)| o).collect();
        assert!(!mv_set.contains("王都広場")); // MapInfos.json editor tree skipped
        assert!(mv_set.contains("街")); // Map001.displayName kept
        assert!(mv_set.contains("幻の薬草を探せ"));
        assert!(mv_set.contains("秘密の部屋"));
        assert!(mv_set.contains("クエスト開始"));
        assert!(mv_set.contains("セーブ完了"));
        assert!(mv_set.contains("変数スクリプト"));
        assert!(mv_set.contains("その他①"));
        assert!(mv_set.contains("変更しない"));
        assert!(!mv_set.contains("\\N[39]en(s[37])"));
        assert!(mv_set.contains("日程表"));
        assert!(mv_set.contains("体力ゲージ"));
        assert!(mv_set.contains("スタミナ不足"));
        assert!(!mv_set.contains("quest_bg.png"));
        assert!(!mv_set.contains("bg_hud.png"));
        assert!(!mv_set.contains("ヘルプコメント"));

        let kr_dir = dir.0.join("krkr").join("scenario");
        fs::create_dir_all(&kr_dir).unwrap();
        fs::write(
            kr_dir.join("first.ks"),
            "; comment\n*start\nようこそ、吉里吉里の世界へ。[p]\n",
        )
        .unwrap();
        let kr_items = extract_static_game_text(&dir.0.join("krkr"), EngineId::Krkr).unwrap();
        let kr_set: HashSet<String> = kr_items.into_iter().map(|(o, _)| o).collect();
        assert!(kr_set.contains("ようこそ、吉里吉里の世界へ。"));
    }

    #[test]
    fn create_list_and_delete_project() {
        let dir = TempDir::new("del_proj");
        let mut proj = load_or_create_project_in(&dir.0, "custom-demo", "Demo").unwrap();
        merge_extracted_items(&mut proj, &[("テスト".into(), "ctx".into())]);
        save_project_atomic_in(&dir.0, &proj).unwrap();
        assert_eq!(list_projects_in(&dir.0).unwrap().len(), 1);
        assert!(delete_project_in(&dir.0, "custom-demo").unwrap());
        assert_eq!(list_projects_in(&dir.0).unwrap().len(), 0);
        assert!(!delete_project_in(&dir.0, "custom-demo").unwrap());
    }

    #[test]
    fn prune_garbled_untranslated_entries_preserves_translated_and_locked() {
        let dir = TempDir::new("prune_garbled");
        let mut proj = load_or_create_project_in(&dir.0, "p1", "Test").unwrap();
        let now = now_unix_secs();
        proj.entries.push(TranslationEntry {
            original: "bad\u{001b}control".into(),
            translated: String::new(),
            context: "a.rpyc".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "䑓協".into(),
            translated: String::new(),
            context: "SRPG.dts".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "locked_bad\u{0007}".into(),
            translated: String::new(),
            context: "SRPG.dts".into(),
            status: TranslationStatus::Untranslated,
            locked: true,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "鉄の剣".into(),
            translated: "铁剑".into(),
            context: "SRPG.dts".into(),
            status: TranslationStatus::Reviewed,
            locked: false,
            warning: None,
            updated_at: now,
        });
        let pruned = prune_garbled_untranslated_entries(&mut proj, Some(EngineId::SrpgStudio));
        assert_eq!(pruned, 2);
        assert_eq!(proj.entries.len(), 2);
        assert!(proj.entries.iter().any(|e| e.original == "locked_bad\u{0007}"));
        assert!(proj.entries.iter().any(|e| e.original == "鉄の剣"));

        proj.entries.push(TranslationEntry {
            original: "行行動動力力".into(),
            translated: String::new(),
            context: "wolf.draw.seq".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "勇者の剣".into(),
            translated: String::new(),
            context: "wolf.common".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: now,
        });
        let wpruned = prune_garbled_untranslated_entries(&mut proj, Some(EngineId::WolfRpg));
        assert_eq!(wpruned, 1);
        assert!(proj.entries.iter().any(|e| e.original == "勇者の剣"));
        assert!(!proj.entries.iter().any(|e| e.original == "行行動動力力"));

        // Machine-translated wolf.draw.seq and transient wolf.title are also pruned by
        // prune_polluted_single_char_entries while Reviewed/locked/real titles are preserved.
        proj.entries.push(TranslationEntry {
            original: "ここのの物物語語".into(),
            translated: "这里的故事".into(),
            context: "wolf.draw.seq".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "Starting up, initializing system ////".into(),
            translated: "正在启动".into(),
            context: "wolf.title".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "妹！せいかつ　～ファンタジー～".into(),
            translated: "妹！生活～幻想～".into(),
            context: "wolf.title".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "手動確認済み".into(),
            translated: "已人工校对".into(),
            context: "wolf.draw.seq".into(),
            status: TranslationStatus::Reviewed,
            locked: false,
            warning: None,
            updated_at: now,
        });
        let p2 = prune_polluted_single_char_entries(&mut proj);
        assert_eq!(p2, 2);
        assert!(!proj.entries.iter().any(|e| e.original == "ここのの物物語語"));
        assert!(!proj.entries.iter().any(|e| e.original.contains("Starting up")));
        assert!(proj.entries.iter().any(|e| e.original == "妹！せいかつ　～ファンタジー～"));
        assert!(proj.entries.iter().any(|e| e.original == "手動確認済み"));
    }

    #[test]
    fn single_kana_and_punct_rejected_and_pruned() {
        assert!(!is_translatable_text("の"));
        assert!(!is_translatable_text("ち"));
        assert!(!is_translatable_text("を"));
        assert!(!is_translatable_text("。"));
        assert!(!is_translatable_text("ァ"));
        assert!(!is_translatable_text("…"));
        assert!(is_translatable_text("炎"));
        assert!(is_translatable_text("薬草瓶"));
        assert!(is_translatable_text("HP"));

        let dir = TempDir::new("prune_single_char");
        let mut proj = load_or_create_project_in(&dir.0, "p_single", "Test").unwrap();
        let now = now_unix_secs();
        proj.entries.push(TranslationEntry {
            original: "の".into(),
            translated: "加".into(),
            context: "Window_Base.draw_text".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "鎧".into(),
            translated: "铠".into(),
            context: "Window_Base.draw_text".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "炎".into(),
            translated: "火".into(),
            context: "Elements".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "の".into(),
            translated: "的".into(),
            context: "Window_Base.draw_text".into(),
            status: TranslationStatus::Reviewed,
            locked: true,
            warning: None,
            updated_at: now,
        });
        let pruned = prune_polluted_single_char_entries(&mut proj);
        assert_eq!(pruned, 2);
        assert_eq!(proj.entries.len(), 2);
        assert!(proj.entries.iter().any(|e| e.original == "炎" && e.context == "Elements"));
        assert!(proj.entries.iter().any(|e| e.original == "の" && e.locked));
    }

    #[test]
    fn tightened_filters_and_stale_junk_pruning() {
        assert!(!is_translatable_text("100%"));
        assert!(!is_translatable_text("43:53:30"));
        assert!(!is_translatable_text("17/100"));
        assert!(!is_translatable_text("-----"));
        assert!(!is_translatable_text("……？"));
        assert!(!is_translatable_text("「……」"));
        assert!(!is_translatable_text("\\pop[960,700]..."));
        assert!(!is_translatable_text("[config.version]"));
        assert!(!is_translatable_text("&f.day"));
        assert!(!is_translatable_text("H"));
        assert!(is_translatable_text("円"));
        assert!(is_translatable_text("はい"));
        assert!(is_translatable_text("ON"));
        assert!(is_translatable_text("HP"));

        assert!(!is_safe_code_string("$gameParty.members(); // パーティメンバー"));
        assert!(!is_safe_code_string("Error:(来自LiuYue)未知错误"));
        assert!(!is_safe_code_string("イベント高速化禁止 - DisableFastForward.js"));
        assert!(is_safe_code_string("秘密の部屋"));

        let mut proj = TranslationProject::new("p", "Test");
        let now = now_unix_secs();
        let mut push = |orig: &str, tr: &str, ctx: &str, locked: bool| {
            proj.entries.push(TranslationEntry {
                original: orig.into(),
                translated: tr.into(),
                context: ctx.into(),
                status: if tr.is_empty() {
                    TranslationStatus::Untranslated
                } else {
                    TranslationStatus::Machine
                },
                locked,
                warning: None,
                updated_at: now,
            });
        };
        push("43:53:30", "", "Window_Base.draw_text", false);
        push("王都広場", "", "MapInfo#1", false);
        push("$gameParty.members(); // メンバー", "", "PluginParam:SceneCustomMenu", false);
        push("日差し,-30,0.35,3.5,0.6", "", "Map001.note", false);
        push("こんにちは！", "", "Map001.E1", false);
        push("43:53:30", "已翻译保留", "Window_Base.draw_text", false);

        let pruned = prune_garbled_untranslated_entries(&mut proj, Some(EngineId::RmMvmz));
        assert_eq!(pruned, 4);
        assert_eq!(proj.entries.len(), 2);
        assert!(proj.entries.iter().any(|e| e.original == "こんにちは！"));
        assert!(proj.entries.iter().any(|e| e.translated == "已翻译保留"));
    }

    #[test]
    fn js_and_plugin_param_filtering() {
        let js = r#"
            const p = PluginManager.parameters('MOG_ActorHud');
            const x = Number(p['平移-整个固定框 X'] || 0);
            PluginManager.registerCommand(pluginName, '選択肢表示', args => {});
            const cfg = { '説明': 'desc', label: "本日の仕事" };
            if (mode === "選択肢追加") { throw new Error("条件エラー"); }
            const soldOut = "売切れ";
        "#;
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        extract_js_string_literals(js, "PluginJS:Test.js", &mut out, &mut seen);
        let texts: HashSet<String> = out.into_iter().map(|(o, _)| o).collect();
        assert!(texts.contains("本日の仕事"));
        assert!(texts.contains("売切れ"));
        assert!(!texts.contains("平移-整个固定框 X"));
        assert!(!texts.contains("選択肢表示"));
        assert!(!texts.contains("説明"));
        assert!(!texts.contains("選択肢追加"));
        assert!(!texts.contains("条件エラー"));

        let val: Value = serde_json::from_str(
            r#"{
                "平移-整个固定框 X": "10",
                "资源-怒气数值": "HUD_Rage",
                "key": "右クリック",
                "helpText": "アクターを選択してください。"
            }"#,
        )
        .unwrap();
        let mut p_out = Vec::new();
        let mut p_seen = HashSet::new();
        extract_json_value_recursive(&val, "", "PluginParam:Test", 0, &mut p_out, &mut p_seen);
        let p_texts: HashSet<String> = p_out.into_iter().map(|(o, _)| o).collect();
        assert!(p_texts.contains("アクターを選択してください。"));
        assert!(!p_texts.contains("右クリック"));
        assert!(!p_texts.contains("HUD_Rage"));
    }

    #[test]
    fn renpy_file_time_rejected_and_pruned() {
        assert!(!is_translatable_text("{#file_time}%A, %d %B %Y, %H:%M"));
        assert!(!is_translatable_text(
            "{#file_time}{#weekday}Sunday, 13 {#month}December 2026, 20:36"
        ));
        assert!(!is_translatable_text(
            "{#file_time}2026年12月13日 {#weekday}Sunday, 20:36"
        ));
        assert!(!is_translatable_text("%A, %d %B %Y, %H:%M"));
        assert!(!is_translatable_text("%Y-%m-%d %H:%M"));
        assert!(!is_translatable_text("%-d/%m/%Y"));

        assert!(is_translatable_text("Sunday, 13 December 2026, 20:36"));
        assert!(is_translatable_text("Day %d"));
        assert!(is_translatable_text("0日目    08:00"));
        assert!(is_translatable_text("Great! What do you think of Thursday?"));

        let mut proj = TranslationProject::new("p_ft", "Test");
        let now = now_unix_secs();
        let mut push = |orig: &str, tr: &str, ctx: &str, status: TranslationStatus, locked: bool| {
            proj.entries.push(TranslationEntry {
                original: orig.into(),
                translated: tr.into(),
                context: ctx.into(),
                status,
                locked,
                warning: None,
                updated_at: now,
            });
        };
        push(
            "{#file_time}%A, %d %B %Y, %H:%M",
            "{#file_time}%Y年%m月%d日 %A, %H:%M",
            "renpy.string",
            TranslationStatus::Machine,
            false,
        );
        push(
            "{#file_time}{#weekday}Sunday, 13 {#month}December 2026, 20:36",
            "{#file_time}{#weekday}2026年12月13日 星期日, 20:36",
            "renpy.text",
            TranslationStatus::Machine,
            false,
        );
        push(
            "%Y-%m-%d %H:%M",
            "",
            "renpy.string",
            TranslationStatus::Untranslated,
            false,
        );
        push(
            "{#file_time}%A, %d %B %Y, %H:%M",
            "锁定保留",
            "renpy.string",
            TranslationStatus::Machine,
            true,
        );
        push(
            "{#file_time}{#weekday}Sunday, 13 {#month}December 2026, 20:36",
            "人工校对保留",
            "renpy.text",
            TranslationStatus::Reviewed,
            false,
        );
        push(
            "Hello, world!",
            "你好，世界！",
            "renpy.say",
            TranslationStatus::Machine,
            false,
        );

        let pruned = prune_polluted_single_char_entries(&mut proj);
        assert_eq!(pruned, 3);
        assert_eq!(proj.entries.len(), 3);
        assert!(proj.entries.iter().any(|e| e.translated == "锁定保留"));
        assert!(proj.entries.iter().any(|e| e.translated == "人工校对保留"));
        assert!(proj.entries.iter().any(|e| e.original == "Hello, world!"));
    }

    #[test]
    fn heal_corrupted_renpy_markup_repairs_or_clears() {
        let mut proj = TranslationProject::new("p_heal", "Test");
        let now = now_unix_secs();
        let mut push = |orig: &str, tr: &str, ctx: &str, status: TranslationStatus, locked: bool, warn: Option<&str>| {
            proj.entries.push(TranslationEntry {
                original: orig.into(),
                translated: tr.into(),
                context: ctx.into(),
                status,
                locked,
                warning: warn.map(|s| s.into()),
                updated_at: now,
            });
        };
        push(
            "Why the hell do I keep staring at my [mom]'s breasts?",
            "我他妈为什么一直盯着我[妈]的胸看？",
            "renpy.text",
            TranslationStatus::Machine,
            false,
            Some("缺少控制符: [mom]"),
        );
        push(
            "{i}Hi{/i}",
            "{i}你好",
            "renpy.text",
            TranslationStatus::Machine,
            false,
            Some("缺少控制符: {/i}"),
        );
        push(
            "Staring at [mom]",
            "盯着[妈]",
            "renpy.text",
            TranslationStatus::Machine,
            true,
            Some("缺少控制符: [mom]"),
        );
        push(
            "Staring at [dad]",
            "盯着[爸]",
            "renpy.text",
            TranslationStatus::Reviewed,
            false,
            Some("缺少控制符: [dad]"),
        );

        let (repaired, cleared) = heal_corrupted_renpy_markup_entries(&mut proj);
        assert_eq!(repaired, 1);
        assert_eq!(cleared, 1);
        assert_eq!(proj.entries[0].translated, "我他妈为什么一直盯着我[mom]的胸看？");
        assert_eq!(proj.entries[0].warning, None);
        assert_eq!(proj.entries[1].translated, "");
        assert_eq!(proj.entries[1].status, TranslationStatus::Untranslated);
        assert_eq!(proj.entries[1].warning, None);
        assert_eq!(proj.entries[2].translated, "盯着[妈]");
        assert_eq!(proj.entries[3].translated, "盯着[爸]");
    }

    #[test]
    fn backflow_and_already_chinese_detection_and_pruning() {
        let mut proj = TranslationProject::new("p_bf", "Test");
        proj.target_lang = "zh-CN".into();
        let now = now_unix_secs();
        let mut push = |orig: &str, tr: &str, ctx: &str, status: TranslationStatus, locked: bool| {
            proj.entries.push(TranslationEntry {
                original: orig.into(),
                translated: tr.into(),
                context: ctx.into(),
                status,
                locked,
                warning: None,
                updated_at: now,
            });
        };

        // Authentic English entries
        push("If [jen] is in there, I'm dead.", "如果[jen]在里面，我就死定了。", "renpy.say", TranslationStatus::Machine, false);
        push("{size=+8}To the tough guy!{/size}", "{size=+8}敬硬汉！{/size}", "renpy.text", TranslationStatus::Machine, false);
        push("What is going on here?", "这里发生什么事了？", "renpy.say", TranslationStatus::Machine, false);
        // Backflow & player-typed Chinese entries in EN project
        push("如果Guinevere在里面，我就死定了。", "如果Guinevere在里面，我就死定了。", "renpy.say", TranslationStatus::Machine, false);
        push("敬硬汉！", "敬硬汉！", "renpy.text", TranslationStatus::Machine, false);
        push("耳神", "耳神", "renpy.string", TranslationStatus::Machine, false);
        push("Locked Chinese", "已锁定", "renpy.text", TranslationStatus::Machine, false);
        push("如果Locked在里面，我就死定了。", "", "renpy.say", TranslationStatus::Untranslated, true);

        let matcher = TranslationBackflowMatcher::from_project(&proj);
        assert!(matcher.matches("如果Guinevere在里面，我就死定了。"));
        assert!(matcher.matches("敬硬汉！"));
        assert!(!matcher.matches("What is going on here?"));

        let pruned = prune_chinese_backflow_entries(&mut proj);
        assert_eq!(pruned, 3);
        assert!(!proj.entries.iter().any(|e| e.original == "如果Guinevere在里面，我就死定了。"));
        assert!(!proj.entries.iter().any(|e| e.original == "敬硬汉！"));
        assert!(!proj.entries.iter().any(|e| e.original == "耳神"));
        assert!(proj.entries.iter().any(|e| e.original == "如果Locked在里面，我就死定了。" && e.locked));

        // Japanese project: preserve pure-Kanji Japanese words, catch Simplified Chinese sentences
        let mut jp_proj = TranslationProject::new("p_jp", "JP");
        jp_proj.target_lang = "zh-CN".into();
        for kana in ["こんにちは", "ありがとう", "さようなら"] {
            jp_proj.entries.push(TranslationEntry {
                original: kana.into(),
                translated: "你好".into(),
                context: "Window_Base.draw_text_ex".into(),
                status: TranslationStatus::Machine,
                locked: false,
                warning: None,
                updated_at: now,
            });
        }
        jp_proj.entries.push(TranslationEntry {
            original: "設定".into(),
            translated: "设置".into(),
            context: "Menu".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        jp_proj.entries.push(TranslationEntry {
            original: "冒険者".into(),
            translated: "冒险者".into(),
            context: "Menu".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        jp_proj.entries.push(TranslationEntry {
            original: "不幸".into(),
            translated: "不幸".into(),
            context: "wolf.db.user".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        jp_proj.entries.push(TranslationEntry {
            original: "Line A\nLine B".into(),
            translated: "第一行文本\n第二行文本".into(),
            context: "Window_Base.draw_text_ex".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        jp_proj.entries.push(TranslationEntry {
            original: "第一行文本\n第二行文本".into(),
            translated: "第一行文本\n第二行文本".into(),
            context: "Window_Base.draw_text_ex".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        jp_proj.entries.push(TranslationEntry {
            original: "闭嘴！赶紧把腿张开！".into(),
            translated: "闭嘴！赶紧把腿张开！".into(),
            context: "".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        jp_proj.entries.push(TranslationEntry {
            original: "誓約Lv0\r\n【会心率+5%/命中率+5%】".into(),
            translated: "".into(),
            context: "Skills.description".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: now,
        });
        jp_proj.entries.push(TranslationEntry {
            original: "__作戦会議".into(),
            translated: "".into(),
            context: "CommonEvents".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: now,
        });
        jp_proj.entries.push(TranslationEntry {
            original: "機械音声".into(),
            translated: "机械音".into(),
            context: "Actors".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        jp_proj.entries.push(TranslationEntry {
            original: "中央起点".into(),
            translated: "中央起点".into(),
            context: "wolf.db.user".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });

        let jp_pruned = prune_chinese_backflow_entries(&mut jp_proj);
        assert_eq!(jp_pruned, 2);
        assert!(jp_proj.entries.iter().any(|e| e.original == "設定"));
        assert!(jp_proj.entries.iter().any(|e| e.original == "冒険者"));
        assert!(jp_proj.entries.iter().any(|e| e.original == "不幸"));
        assert!(jp_proj.entries.iter().any(|e| e.original == "誓約Lv0\r\n【会心率+5%/命中率+5%】"));
        assert!(jp_proj.entries.iter().any(|e| e.original == "__作戦会議"));
        assert!(jp_proj.entries.iter().any(|e| e.original == "機械音声"));
        assert!(jp_proj.entries.iter().any(|e| e.original == "中央起点"));
        assert!(!jp_proj.entries.iter().any(|e| e.original == "第一行文本\n第二行文本"));
        assert!(!jp_proj.entries.iter().any(|e| e.original == "闭嘴！赶紧把腿张开！"));
    }
}
