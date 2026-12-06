use crate::pe::sha256_str;
use crate::CoreError;
use okm_protocol::{
    DetectionReport, DetectionWarning, EngineId, GlossaryDisplayMode, LaunchMode, LocaleMode,
    PackerKind, PeArch, TranslationLaunchMode,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameConfig {
    pub launch_mode: LaunchMode,
    pub engine_override: Option<EngineId>,
    pub glossary_path: Option<String>,
    pub glossary_mode: GlossaryDisplayMode,
    pub extra_args: Vec<String>,
    pub wolf_runtime_version: Option<String>,
    #[serde(default)]
    pub locale_mode: LocaleMode,
    #[serde(default)]
    pub locale_emulator_path: Option<String>,
    #[serde(default)]
    pub translation_launch_mode: TranslationLaunchMode,
}

impl Default for GameConfig {
    fn default() -> Self {
        Self {
            launch_mode: LaunchMode::Oep,
            engine_override: None,
            glossary_path: None,
            glossary_mode: GlossaryDisplayMode::Bilingual,
            extra_args: Vec::new(),
            wolf_runtime_version: None,
            locale_mode: LocaleMode::Auto,
            locale_emulator_path: None,
            translation_launch_mode: TranslationLaunchMode::Original,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameEntry {
    pub id: String,
    pub title: String,
    pub exe_path: String,
    pub work_dir: String,
    pub detected_engine: EngineId,
    pub is_64_bit: bool,
    #[serde(default)]
    pub packer: PackerKind,
    #[serde(default)]
    pub engine_detail: Option<String>,
    #[serde(default)]
    pub warnings: Vec<DetectionWarning>,
    pub config: GameConfig,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryStore {
    pub games: Vec<GameEntry>,
}

pub fn default_library_path() -> PathBuf {
    if let Some(cfg) = dirs::config_dir() {
        let new_path = cfg.join("GemikamiAtelier").join("library.json");
        if !new_path.exists() {
            let legacy = cfg.join("OpenKamiMod").join("library.json");
            if legacy.is_file() {
                if let Some(parent) = new_path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::copy(&legacy, &new_path);
            }
        }
        return new_path;
    }
    PathBuf::from("data").join("library.json")
}

impl LibraryStore {
    pub fn load_or_default(path: &Path) -> Result<Self, CoreError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = std::fs::read_to_string(path)?;
        Ok(serde_json::from_str(&raw)?)
    }

    pub fn save_atomic(&self, path: &Path) -> Result<(), CoreError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let data = serde_json::to_vec_pretty(self)?;
        std::fs::write(&tmp, data)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn upsert_from_detection(&mut self, report: DetectionReport) -> GameEntry {
        let norm = report.exe_path.to_ascii_lowercase();
        let id = sha256_str(&norm)[..16].to_string();
        let is_64_bit = report.arch == PeArch::X64 || report.arch == PeArch::Arm64;

        if let Some(existing) = self.games.iter_mut().find(|g| g.id == id) {
            existing.work_dir = report.work_dir;
            existing.detected_engine = report.engine_id;
            existing.is_64_bit = is_64_bit;
            existing.packer = report.packer;
            existing.engine_detail = report.engine_detail;
            existing.warnings = report.warnings;
            return existing.clone();
        }

        let entry = GameEntry {
            id,
            title: report.title_guess,
            exe_path: report.exe_path,
            work_dir: report.work_dir,
            detected_engine: report.engine_id,
            is_64_bit,
            packer: report.packer,
            engine_detail: report.engine_detail,
            warnings: report.warnings,
            config: GameConfig {
                launch_mode: report.recommended_launch_mode,
                ..GameConfig::default()
            },
        };
        self.games.push(entry.clone());
        entry
    }

    pub fn update_config(&mut self, id: &str, config: GameConfig) -> Result<GameEntry, CoreError> {
        let Some(entry) = self.games.iter_mut().find(|g| g.id == id) else {
            return Err(CoreError::InvalidConfig(format!("game not found: {id}")));
        };
        entry.config = config;
        Ok(entry.clone())
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.games.len();
        self.games.retain(|g| g.id != id);
        self.games.len() != before
    }
}
