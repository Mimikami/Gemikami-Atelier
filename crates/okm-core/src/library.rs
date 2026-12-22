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

fn default_true() -> bool {
    true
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
    #[serde(default = "default_true")]
    pub exe_exists: bool,
    #[serde(default)]
    pub cover_source: Option<String>,
    #[serde(default)]
    pub has_cover: bool,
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
        let exe_exists = Path::new(&report.exe_path).is_file();

        if let Some(existing) = self.games.iter_mut().find(|g| g.id == id) {
            existing.work_dir = report.work_dir;
            existing.detected_engine = report.engine_id;
            existing.is_64_bit = is_64_bit;
            existing.packer = report.packer;
            existing.engine_detail = report.engine_detail;
            existing.warnings = report.warnings;
            existing.exe_exists = exe_exists;
            existing.has_cover = crate::covers::find_cached_cover(&existing.id).is_some();
            if !existing.has_cover {
                existing.cover_source = None;
            }
            return existing.clone();
        }

        let has_cover = crate::covers::find_cached_cover(&id).is_some();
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
            exe_exists,
            cover_source: None,
            has_cover,
        };
        self.games.push(entry.clone());
        entry
    }

    pub fn refresh_exe_exists(&mut self) {
        for g in self.games.iter_mut() {
            g.exe_exists = Path::new(&g.exe_path).is_file();
        }
    }

    pub fn refresh_cover_status(&mut self) {
        for g in self.games.iter_mut() {
            let exists = crate::covers::find_cached_cover(&g.id).is_some();
            g.has_cover = exists;
            if !exists {
                g.cover_source = None;
            }
        }
    }

    pub fn set_cover_source(
        &mut self,
        id: &str,
        source: Option<String>,
        has_cover: bool,
    ) -> Result<GameEntry, CoreError> {
        let Some(entry) = self.games.iter_mut().find(|g| g.id == id) else {
            return Err(CoreError::InvalidConfig(format!("game not found: {id}")));
        };
        entry.cover_source = if has_cover { source } else { None };
        entry.has_cover = has_cover;
        Ok(entry.clone())
    }

    pub fn relocate_game(&mut self, id: &str, report: DetectionReport) -> Result<GameEntry, CoreError> {
        let new_norm = report.exe_path.replace('/', "\\").to_ascii_lowercase();
        if self
            .games
            .iter()
            .any(|g| g.id != id && g.exe_path.replace('/', "\\").to_ascii_lowercase() == new_norm)
        {
            return Err(CoreError::InvalidConfig(
                "所选游戏路径已在游戏库中存在".into(),
            ));
        }
        let Some(entry) = self.games.iter_mut().find(|g| g.id == id) else {
            return Err(CoreError::InvalidConfig(format!("game not found: {id}")));
        };
        let is_64_bit = report.arch == PeArch::X64 || report.arch == PeArch::Arm64;
        entry.exe_path = report.exe_path;
        entry.work_dir = report.work_dir;
        entry.detected_engine = report.engine_id;
        entry.is_64_bit = is_64_bit;
        entry.packer = report.packer;
        entry.engine_detail = report.engine_detail;
        entry.warnings = report.warnings;
        entry.exe_exists = Path::new(&entry.exe_path).is_file();
        Ok(entry.clone())
    }

    pub fn update_config(&mut self, id: &str, config: GameConfig) -> Result<GameEntry, CoreError> {
        let Some(entry) = self.games.iter_mut().find(|g| g.id == id) else {
            return Err(CoreError::InvalidConfig(format!("game not found: {id}")));
        };
        entry.config = config;
        Ok(entry.clone())
    }

    pub fn rename_game(&mut self, id: &str, new_title: &str) -> Result<GameEntry, CoreError> {
        let trimmed = new_title.trim();
        if trimmed.is_empty() {
            return Err(CoreError::InvalidConfig("game title cannot be empty".into()));
        }
        if trimmed.chars().count() > 200 {
            return Err(CoreError::InvalidConfig("game title too long (max 200 chars)".into()));
        }
        let Some(entry) = self.games.iter_mut().find(|g| g.id == id) else {
            return Err(CoreError::InvalidConfig(format!("game not found: {id}")));
        };
        entry.title = trimmed.to_string();
        Ok(entry.clone())
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.games.len();
        self.games.retain(|g| g.id != id);
        self.games.len() != before
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use okm_protocol::LaunchMode;

    fn sample_report(exe_path: &str, title: &str) -> DetectionReport {
        DetectionReport {
            exe_path: exe_path.to_string(),
            work_dir: "D:\\Games\\Test".to_string(),
            title_guess: title.to_string(),
            arch: PeArch::X64,
            is_dotnet: false,
            packer: PackerKind::None,
            engine_id: EngineId::RmMvmz,
            engine_detail: Some("RPG Maker MZ".to_string()),
            recommended_launch_mode: LaunchMode::Oep,
            warnings: Vec::new(),
        }
    }

    #[test]
    fn rename_game_trims_validates_and_persists_across_redetect() {
        let mut store = LibraryStore::default();
        let entry = store.upsert_from_detection(sample_report("D:\\Games\\Test\\Game.exe", "OldName"));

        let renamed = store.rename_game(&entry.id, "  新游戏名称  ").unwrap();
        assert_eq!(renamed.title, "新游戏名称");
        assert!(store.rename_game(&entry.id, "   ").is_err());
        assert!(store.rename_game("missing-id", "ABC").is_err());
        assert!(store.rename_game(&entry.id, &"a".repeat(201)).is_err());

        // Re-detecting same exe must preserve custom user title
        let updated = store.upsert_from_detection(sample_report("D:\\Games\\Test\\Game.exe", "FolderName"));
        assert_eq!(updated.title, "新游戏名称");
    }

    #[test]
    fn refresh_exe_exists_and_relocate_preserve_identity_and_block_duplicates() {
        let dir = std::env::temp_dir().join(format!("okm_lib_test_{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe_a = dir.join("GameA.exe");
        let exe_b = dir.join("GameB.exe");
        std::fs::write(&exe_a, b"mz").unwrap();
        std::fs::write(&exe_b, b"mz").unwrap();

        let mut store = LibraryStore::default();
        let a = store.upsert_from_detection(sample_report(exe_a.to_str().unwrap(), "GameA"));
        let b = store.upsert_from_detection(sample_report(exe_b.to_str().unwrap(), "GameB"));
        store.rename_game(&a.id, "自定义标题").unwrap();

        std::fs::remove_file(&exe_a).unwrap();
        store.refresh_exe_exists();
        assert!(!store.games.iter().find(|g| g.id == a.id).unwrap().exe_exists);
        assert!(store.games.iter().find(|g| g.id == b.id).unwrap().exe_exists);

        // Relocating onto GameB's path must fail.
        assert!(store
            .relocate_game(&a.id, sample_report(exe_b.to_str().unwrap(), "NewB"))
            .is_err());

        // Relocating onto a new existing file keeps id, custom title, and config.
        let exe_c = dir.join("GameC.exe");
        std::fs::write(&exe_c, b"mz").unwrap();
        let relocated = store
            .relocate_game(&a.id, sample_report(exe_c.to_str().unwrap(), "FolderC"))
            .unwrap();
        assert_eq!(relocated.id, a.id);
        assert_eq!(relocated.title, "自定义标题");
        assert_eq!(relocated.exe_path, exe_c.to_str().unwrap());
        assert!(relocated.exe_exists);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
