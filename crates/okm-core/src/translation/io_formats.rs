use crate::ai_client::check_control_token_mismatch;
use crate::CoreError;
use serde_json::{Map, Value};
use std::collections::HashMap;
use super::models::*;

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