use crate::storage::sanitize_game_id;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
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
    #[serde(default)]
    pub source_lang: String,
    #[serde(default)]
    pub target_lang: String,
    #[serde(default)]
    pub entries: Vec<TranslationEntry>,
    #[serde(default)]
    pub term_glossary: HashMap<String, String>,
    #[serde(default)]
    pub auto_character_names: Vec<String>,
    #[serde(default)]
    pub custom_character_names: Vec<String>,
    #[serde(default)]
    pub updated_at: u64,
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

impl TranslationProject {
    pub fn new(project_id: &str, title: &str) -> Self {
        Self {
            project_id: sanitize_game_id(project_id),
            title: if title.trim().is_empty() {
                project_id.to_string()
            } else {
                title.trim().to_string()
            },
            source_lang: String::new(),
            target_lang: String::new(),
            entries: Vec::new(),
            term_glossary: HashMap::new(),
            auto_character_names: Vec::new(),
            custom_character_names: Vec::new(),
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