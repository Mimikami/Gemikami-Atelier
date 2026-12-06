use crate::CoreError;
use okm_protocol::GlossaryDisplayMode;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlossaryPreviewRow {
    pub original: String,
    pub translated: String,
    pub formatted: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlossaryPreview {
    pub total_entries: usize,
    pub matched_entries: usize,
    pub rows: Vec<GlossaryPreviewRow>,
}

#[derive(Debug, Default, Clone)]
pub struct GlossaryStore {
    entries: HashMap<String, String>,
}

impl GlossaryStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_json_str(raw: &str) -> Result<Self, CoreError> {
        let val: Value = serde_json::from_str(raw)?;
        let Some(obj) = val.as_object() else {
            return Err(CoreError::InvalidConfig(
                "glossary JSON root must be an object".into(),
            ));
        };

        let mut entries = HashMap::new();
        for (k, v) in obj {
            if k.starts_with("MTool_Meta_DO_NOT_REMOVE") {
                continue;
            }
            if let Some(s) = v.as_str() {
                entries.insert(k.clone(), s.to_string());
            } else if let Some(nested) = v.as_object() {
                for (nk, nv) in nested {
                    if let Some(ns) = nv.as_str() {
                        entries.insert(nk.clone(), ns.to_string());
                    }
                }
            }
        }

        Ok(Self { entries })
    }

    pub fn load_file(path: &Path) -> Result<Self, CoreError> {
        let raw = std::fs::read_to_string(path)?;
        Self::from_json_str(&raw)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn into_map(self) -> HashMap<String, String> {
        self.entries
    }

    pub fn entries_map(&self) -> &HashMap<String, String> {
        &self.entries
    }

    pub fn translate(&self, original: &str) -> Option<&str> {
        self.entries.get(original).map(String::as_str)
    }

    pub fn format_label(&self, original: &str, mode: GlossaryDisplayMode) -> String {
        match (mode, self.translate(original)) {
            (GlossaryDisplayMode::Original, _) | (_, None) => original.to_string(),
            (GlossaryDisplayMode::Translated, Some(tr)) => tr.to_string(),
            (GlossaryDisplayMode::Bilingual, Some(tr)) => {
                if tr == original {
                    original.to_string()
                } else {
                    format!("{tr} / {original}")
                }
            }
        }
    }

    pub fn preview(
        &self,
        mode: GlossaryDisplayMode,
        query: &str,
        limit: usize,
    ) -> GlossaryPreview {
        let q = query.trim().to_ascii_lowercase();
        let mut matched: Vec<GlossaryPreviewRow> = self
            .entries
            .iter()
            .filter(|(k, v)| {
                if q.is_empty() {
                    return true;
                }
                k.to_ascii_lowercase().contains(&q) || v.to_ascii_lowercase().contains(&q)
            })
            .map(|(k, v)| GlossaryPreviewRow {
                original: k.clone(),
                translated: v.clone(),
                formatted: self.format_label(k, mode),
            })
            .collect();

        matched.sort_by(|a, b| a.original.cmp(&b.original));
        let matched_entries = matched.len();
        matched.truncate(limit);

        GlossaryPreview {
            total_entries: self.entries.len(),
            matched_entries,
            rows: matched,
        }
    }
}
