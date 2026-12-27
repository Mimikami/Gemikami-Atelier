use okm_core::ai_client::{
    check_control_token_mismatch, check_critical_control_code_corruption,
    check_preserved_name_violation, check_renpy_markup_safety, eq_ignore_case_unicode,
    extract_title_name_tail, fetch_provider_models, is_ambiguous_common_english_name_word,
    is_renpy_context, test_provider_connection, translate_batch_with_roster, BatchTranslateItem,
    BatchTranslateOutput, PreviousContextLine, ProviderTestResult,
};
use okm_core::ai_providers::{
    default_ai_providers_path, AiProviderConfig, AiProviderSettingsPublic, AiProviderStore,
    SaveAiProviderInput,
};
use okm_core::glossary::GlossaryStore;
use okm_core::session::SessionManager;
use okm_core::translation::{
    collect_project_character_roster, heal_corrupted_control_code_entries,
    heal_escaped_bracket_duplicate_entries, heal_preserved_character_name_entries, is_already_target_chinese,
    is_eligible_auto_roster_name, is_translatable_text, load_or_create_project,
    load_or_create_project_in, merge_extracted_items, now_unix_secs, project_has_japanese_source,
    project_path_in, project_targets_chinese_with_default, prune_polluted_single_char_entries,
    save_project_atomic, save_project_atomic_in, should_hard_preserve_standalone_name,
    should_hard_preserve_standalone_name_with_roster, to_dictionary_map,
    TranslationBackflowMatcher, TranslationEntry, TranslationProject, TranslationStatus,
    HEAL_VALIDATOR_VERSION,
};
use okm_protocol::LookaheadPreset;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use tokio::sync::Mutex as AsyncMutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BatchScope {
    UntranslatedOnly,
    AllUnlocked,
    Selected,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchJobStatus {
    pub project_id: String,
    pub running: bool,
    pub total: usize,
    pub completed: usize,
    pub failed: usize,
    #[serde(default)]
    pub skipped: usize,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RealtimeMode {
    Off,
    LocalOnly,
    LocalPlusAi,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RealtimeTranslationStatus {
    pub session_id: String,
    pub project_id: String,
    pub mode: RealtimeMode,
    pub provider_id: Option<String>,
    #[serde(default)]
    pub provider_name: Option<String>,
    #[serde(default)]
    pub ai_paused: bool,
    #[serde(default)]
    pub needs_resync: bool,
    pub dict_size: usize,
    pub hit_count: u64,
    pub miss_count: u64,
    pub captured_count: usize,
    pub ai_translated_count: usize,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigCorruptionIssue {
    pub kind: String,
    pub path: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationProjectUpdatedPayload {
    pub project_id: String,
    pub added: usize,
    pub updated: usize,
    pub total_entries: usize,
}

struct BatchJobHandle {
    job_id: u64,
    cancel: Arc<AtomicBool>,
    status: BatchJobStatus,
}

struct RealtimeSessionHandle {
    run_id: u64,
    cancel: Arc<AtomicBool>,
    clear_lookahead: Arc<AtomicBool>,
    clear_preload: Arc<AtomicBool>,
    title: String,
    extra_glossary_path: Option<String>,
    status: RealtimeTranslationStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LookaheadRuntimeConfig {
    pub preset: LookaheadPreset,
    pub preload_scene: bool,
}

impl Default for LookaheadRuntimeConfig {
    fn default() -> Self {
        Self {
            preset: LookaheadPreset::Balanced,
            preload_scene: false,
        }
    }
}

impl LookaheadRuntimeConfig {
    pub const fn off() -> Self {
        Self {
            preset: LookaheadPreset::Off,
            preload_scene: false,
        }
    }

    pub const fn effective_for_mode(self, mode: RealtimeMode) -> Self {
        match mode {
            RealtimeMode::LocalPlusAi => self,
            RealtimeMode::Off | RealtimeMode::LocalOnly => Self::off(),
        }
    }

    pub fn configure_payload(
        self,
        enabled: bool,
        capture_untranslated: bool,
        max_captured: usize,
    ) -> Value {
        json!({
            "enabled": enabled,
            "captureUntranslated": capture_untranslated,
            "maxCaptured": max_captured,
            "lookaheadPreset": self.preset.as_str(),
            "lookaheadDepth": self.preset.depth(),
            "lookaheadBranchPeek": self.preset.branch_peek(),
            "preloadScene": self.preload_scene,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HealedFingerprint {
    pub file_mtime_nanos: u128,
    pub file_len: u64,
    pub updated_at: u64,
    pub project_gen: u64,
    pub validator_version: u32,
    pub preserve_character_names: bool,
}

fn file_mtime_and_len(path: &std::path::Path) -> (u128, u64) {
    let Ok(meta) = std::fs::metadata(path) else {
        return (0, 0);
    };
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    (mtime_nanos, meta.len())
}

pub struct TranslationRuntime {
    ai_path: PathBuf,
    ai_store: Arc<Mutex<AiProviderStore>>,
    ai_corruption: Mutex<Option<ConfigCorruptionIssue>>,
    pub project_io_lock: Arc<AsyncMutex<()>>,
    next_batch_job_id: AtomicU64,
    next_realtime_run_id: AtomicU64,
    next_entry_revision: AtomicU64,
    batch_jobs: Arc<AsyncMutex<HashMap<String, BatchJobHandle>>>,
    realtime_sessions: Arc<AsyncMutex<HashMap<String, RealtimeSessionHandle>>>,
    session_lookahead_overrides: Arc<AsyncMutex<HashMap<String, (Option<LookaheadPreset>, Option<bool>)>>>,
    session_locks: Arc<AsyncMutex<HashMap<String, Arc<AsyncMutex<()>>>>>,
    external_glossary: Arc<Mutex<HashMap<String, String>>>,
    project_generations: Arc<Mutex<HashMap<String, u64>>>,
    entry_revisions: Arc<Mutex<HashMap<(String, String), u64>>>,
    deleted_originals: Arc<Mutex<HashMap<String, HashSet<String>>>>,
    session_custom_names: Arc<Mutex<HashMap<String, HashSet<String>>>>,
    healed_cache: Arc<Mutex<HashMap<String, HealedFingerprint>>>,
}

impl TranslationRuntime {
    pub fn new() -> Self {
        Self::new_with_path(default_ai_providers_path())
    }

    pub fn new_with_path(ai_path: PathBuf) -> Self {
        let (ai_store, ai_corruption) = match AiProviderStore::load_or_default(&ai_path) {
            Ok(store) => (store, None),
            Err(e) => {
                let err_str = e.to_string();
                okm_core::logging::append_default_log(
                    "error",
                    "ai-config",
                    &format!("Failed to load {}: {err_str}", ai_path.display()),
                );
                (
                    AiProviderStore::default(),
                    Some(ConfigCorruptionIssue {
                        kind: "ai-providers".to_string(),
                        path: ai_path.display().to_string(),
                        error: err_str,
                    }),
                )
            }
        };
        Self {
            ai_path,
            ai_store: Arc::new(Mutex::new(ai_store)),
            ai_corruption: Mutex::new(ai_corruption),
            project_io_lock: Arc::new(AsyncMutex::new(())),
            next_batch_job_id: AtomicU64::new(1),
            next_realtime_run_id: AtomicU64::new(1),
            next_entry_revision: AtomicU64::new(1),
            batch_jobs: Arc::new(AsyncMutex::new(HashMap::new())),
            realtime_sessions: Arc::new(AsyncMutex::new(HashMap::new())),
            session_lookahead_overrides: Arc::new(AsyncMutex::new(HashMap::new())),
            session_locks: Arc::new(AsyncMutex::new(HashMap::new())),
            external_glossary: Arc::new(Mutex::new(HashMap::new())),
            project_generations: Arc::new(Mutex::new(HashMap::new())),
            entry_revisions: Arc::new(Mutex::new(HashMap::new())),
            deleted_originals: Arc::new(Mutex::new(HashMap::new())),
            session_custom_names: Arc::new(Mutex::new(HashMap::new())),
            healed_cache: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn get_preserve_character_names(&self) -> bool {
        self.ai_store
            .lock()
            .ok()
            .map(|s| s.preserve_character_names)
            .unwrap_or(true)
    }

    pub fn snapshot_custom_names(&self, project_id: &str) -> HashSet<String> {
        self.session_custom_names
            .lock()
            .ok()
            .and_then(|g| g.get(project_id).cloned())
            .unwrap_or_default()
    }

    fn effective_custom_names(&self, project_id: &str, proj: &TranslationProject) -> HashSet<String> {
        let mut set = self.snapshot_custom_names(project_id);
        for cn in &proj.custom_character_names {
            let t = cn.trim();
            if !t.is_empty() && !t.contains('\n') && !t.contains('\r') {
                set.insert(t.to_string());
            }
        }
        set
    }

    pub fn record_custom_names(
        &self,
        project_id: &str,
        names: impl IntoIterator<Item = String>,
    ) -> usize {
        let Ok(mut guard) = self.session_custom_names.lock() else {
            return 0;
        };
        let set = guard.entry(project_id.to_string()).or_default();
        let mut added = 0usize;
        for raw in names {
            let t = raw.trim();
            if t.len() >= 2
                && t.len() <= 40
                && !t.contains('\n')
                && !t.contains('\r')
                && set.insert(t.to_string())
            {
                added += 1;
            }
        }
        added
    }

    pub fn get_ai_corruption(&self) -> Option<ConfigCorruptionIssue> {
        self.ai_corruption.lock().ok().and_then(|g| g.clone())
    }

    fn ensure_ai_config_writable(&self) -> Result<(), String> {
        if let Some(issue) = self.get_ai_corruption() {
            return Err(format!(
                "AI 配置文件 {} 读取或解析失败，已阻止覆盖保存；请先修复后「重新读取」或点击「备份原件并重置」。错误：{}",
                issue.path, issue.error
            ));
        }
        Ok(())
    }

    pub fn reload_ai_config(&self) -> Result<AiProviderSettingsPublic, String> {
        match AiProviderStore::load_or_default(&self.ai_path) {
            Ok(store) => {
                let pub_cfg = store.to_public();
                if let Ok(mut guard) = self.ai_store.lock() {
                    *guard = store;
                }
                if let Ok(mut cg) = self.ai_corruption.lock() {
                    *cg = None;
                }
                Ok(pub_cfg)
            }
            Err(e) => {
                let err_str = e.to_string();
                if let Ok(mut cg) = self.ai_corruption.lock() {
                    *cg = Some(ConfigCorruptionIssue {
                        kind: "ai-providers".to_string(),
                        path: self.ai_path.display().to_string(),
                        error: err_str.clone(),
                    });
                }
                Err(err_str)
            }
        }
    }

    pub fn backup_and_reset_ai_config(&self) -> Result<String, String> {
        let backup_path = if self.ai_path.exists() {
            okm_core::storage::backup_corrupted_file(&self.ai_path)
                .map_err(|e| e.to_string())?
                .display()
                .to_string()
        } else {
            String::new()
        };
        let fresh = AiProviderStore::default();
        fresh.save_atomic(&self.ai_path).map_err(|e| e.to_string())?;
        if let Ok(mut guard) = self.ai_store.lock() {
            *guard = fresh;
        }
        if let Ok(mut cg) = self.ai_corruption.lock() {
            *cg = None;
        }
        Ok(backup_path)
    }

    pub fn current_project_generation(&self, project_id: &str) -> u64 {
        self.project_generations
            .lock()
            .ok()
            .and_then(|g| g.get(project_id).copied())
            .unwrap_or(0)
    }

    pub fn bump_project_generation(&self, project_id: &str) -> u64 {
        if let Ok(mut g) = self.project_generations.lock() {
            let next = g.get(project_id).copied().unwrap_or(0).wrapping_add(1);
            g.insert(project_id.to_string(), next);
            // Safe to reclaim per-project entry revisions here because every in-flight
            // single/batch/realtime writer captures (start_gen, expected_rev) atomically
            // under `project_io_lock` and rejects writeback/dequeue when generation changes.
            if let Ok(mut revs) = self.entry_revisions.lock() {
                revs.retain(|(pid, _), _| pid != project_id);
            }
            if let Ok(mut hc) = self.healed_cache.lock() {
                hc.remove(project_id);
            }
            next
        } else {
            0
        }
    }

    pub fn invalidate_healed_cache(&self, project_id: &str) {
        if let Ok(mut hc) = self.healed_cache.lock() {
            hc.remove(project_id);
        }
    }

    pub fn heal_project_if_needed(
        &self,
        project_id: &str,
        proj: &mut TranslationProject,
        log_tag: &str,
        context_label: &str,
    ) -> Result<usize, String> {
        self.heal_project_if_needed_in(
            &okm_core::storage::default_data_dir(),
            project_id,
            proj,
            log_tag,
            context_label,
        )
    }

    pub fn heal_project_if_needed_in(
        &self,
        base_dir: &std::path::Path,
        project_id: &str,
        proj: &mut TranslationProject,
        log_tag: &str,
        context_label: &str,
    ) -> Result<usize, String> {
        let proj_path = project_path_in(base_dir, project_id);
        let project_gen = self.current_project_generation(project_id);
        let preserve_names = self.get_preserve_character_names();
        let custom_names = self.snapshot_custom_names(project_id);
        let (file_mtime_nanos, file_len) = file_mtime_and_len(&proj_path);
        let fp = HealedFingerprint {
            file_mtime_nanos,
            file_len,
            updated_at: proj.updated_at,
            project_gen,
            validator_version: HEAL_VALIDATOR_VERSION,
            preserve_character_names: preserve_names,
        };
        if self
            .healed_cache
            .lock()
            .ok()
            .and_then(|g| g.get(project_id).copied())
            == Some(fp)
        {
            return Ok(0);
        }

        let mut healed = heal_escaped_bracket_duplicate_entries(proj);
        healed += heal_corrupted_control_code_entries(proj);
        if preserve_names {
            healed += heal_preserved_character_name_entries(proj, &custom_names, true);
        }
        if healed == 0 {
            if let Ok(mut hc) = self.healed_cache.lock() {
                hc.insert(project_id.to_string(), fp);
            }
            return Ok(0);
        }

        match save_project_atomic_in(base_dir, proj) {
            Ok(_) => {
                let (new_mtime, new_len) = file_mtime_and_len(&proj_path);
                let saved_fp = HealedFingerprint {
                    file_mtime_nanos: new_mtime,
                    file_len: new_len,
                    updated_at: proj.updated_at,
                    project_gen,
                    validator_version: HEAL_VALIDATOR_VERSION,
                    preserve_character_names: preserve_names,
                };
                if let Ok(mut hc) = self.healed_cache.lock() {
                    hc.insert(project_id.to_string(), saved_fp);
                }
                okm_core::logging::append_default_log(
                    "info",
                    log_tag,
                    &format!(
                        "Self-healed {healed} corrupted/name entries {context_label} for project={project_id}"
                    ),
                );
                Ok(healed)
            }
            Err(e) => {
                okm_core::logging::append_default_log(
                    "error",
                    log_tag,
                    &format!(
                        "Failed to persist {healed} self-healed entries {context_label} for project={project_id}: {e}"
                    ),
                );
                Err(format!("保存自愈结果失败: {e}"))
            }
        }
    }

    pub fn current_entry_revision(&self, project_id: &str, original: &str) -> u64 {
        self.entry_revisions
            .lock()
            .ok()
            .and_then(|g| g.get(&(project_id.to_string(), original.to_string())).copied())
            .unwrap_or(0)
    }

    pub fn bump_entry_revisions<'a>(
        &self,
        project_id: &str,
        originals: impl IntoIterator<Item = &'a str>,
    ) {
        if let Ok(mut g) = self.entry_revisions.lock() {
            for orig in originals {
                let next = self.next_entry_revision.fetch_add(1, Ordering::Relaxed);
                g.insert((project_id.to_string(), orig.to_string()), next);
            }
        }
    }

    pub fn mark_deleted_originals<'a>(
        &self,
        project_id: &str,
        originals: impl IntoIterator<Item = &'a str>,
    ) {
        if let Ok(mut g) = self.deleted_originals.lock() {
            let set = g.entry(project_id.to_string()).or_default();
            for orig in originals {
                set.insert(orig.to_string());
            }
        }
    }

    pub fn unmark_deleted_originals<'a>(
        &self,
        project_id: &str,
        originals: impl IntoIterator<Item = &'a str>,
    ) {
        if let Ok(mut g) = self.deleted_originals.lock() {
            if let Some(set) = g.get_mut(project_id) {
                for orig in originals {
                    set.remove(orig);
                }
                if set.is_empty() {
                    g.remove(project_id);
                }
            }
        }
    }

    pub fn clear_deleted_originals(&self, project_id: &str) {
        if let Ok(mut g) = self.deleted_originals.lock() {
            g.remove(project_id);
        }
    }

    fn snapshot_deleted_originals(&self, project_id: &str) -> HashSet<String> {
        self.deleted_originals
            .lock()
            .ok()
            .and_then(|g| g.get(project_id).cloned())
            .unwrap_or_default()
    }

    pub fn set_external_glossary(&self, map: HashMap<String, String>) {
        if let Ok(mut guard) = self.external_glossary.lock() {
            *guard = map;
        }
    }

    pub fn get_external_glossary(&self) -> HashMap<String, String> {
        self.external_glossary
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn emit_project_updated(
        &self,
        app_handle: &AppHandle,
        project_id: &str,
        added: usize,
        updated: usize,
        total_entries: usize,
    ) {
        let _ = app_handle.emit(
            "okm:translation-project-updated",
            TranslationProjectUpdatedPayload {
                project_id: project_id.to_string(),
                added,
                updated,
                total_entries,
            },
        );
    }

    pub async fn rename_existing_project_title(
        &self,
        project_id: &str,
        new_title: &str,
    ) -> Result<bool, String> {
        let trimmed = new_title.trim();
        if trimmed.is_empty() {
            return Ok(false);
        }
        let _io = self.project_io_lock.lock().await;
        if !okm_core::translation::project_path(project_id).is_file() {
            return Ok(false);
        }
        let mut proj = load_or_create_project(project_id, trimmed).map_err(|e| e.to_string())?;
        if proj.title == trimmed {
            return Ok(false);
        }
        proj.title = trimmed.to_string();
        proj.updated_at = now_unix_secs();
        save_project_atomic(&proj).map_err(|e| e.to_string())?;
        Ok(true)
    }

    pub async fn build_merged_dictionary(
        &self,
        project_id: &str,
        title: &str,
        extra_glossary_path: Option<&str>,
    ) -> Result<HashMap<String, String>, String> {
        let mut merged = HashMap::new();
        if let Some(p) = extra_glossary_path.filter(|s| !s.trim().is_empty()) {
            let path = std::path::Path::new(p.trim());
            if path.is_file() {
                if let Ok(gs) = GlossaryStore::load_file(path) {
                    merged.extend(gs.into_map());
                }
            }
        }
        merged.extend(self.get_external_glossary());
        {
            let _io = self.project_io_lock.lock().await;
            let mut proj = load_or_create_project(project_id, title).map_err(|e| e.to_string())?;
            let pruned = prune_polluted_single_char_entries(&mut proj);
            let preserve_names = self.get_preserve_character_names();
            let custom_names = self.snapshot_custom_names(project_id);
            let healed_names = if preserve_names {
                heal_preserved_character_name_entries(&mut proj, &custom_names, true)
            } else {
                0
            };
            if pruned > 0 || healed_names > 0 {
                if let Err(e) = save_project_atomic(&proj) {
                    okm_core::logging::append_default_log(
                        "error",
                        "ai-trans",
                        &format!(
                            "Failed to save {pruned} pruned / {healed_names} healed entries for project={project_id}: {e}"
                        ),
                    );
                    return Err(format!("保存词典清理结果失败: {e}"));
                }
                self.invalidate_healed_cache(project_id);
                okm_core::logging::append_default_log(
                    "info",
                    "ai-trans",
                    &format!(
                        "Pruned {pruned} polluted single-char and healed {healed_names} preserved-name entries from project={project_id}"
                    ),
                );
            }
            merged.extend(to_dictionary_map(&proj));
        }
        Ok(merged)
    }

    pub async fn push_external_glossary_to_active_sessions(
        self: &Arc<Self>,
        app_handle: &AppHandle,
        sessions: &Arc<SessionManager>,
    ) -> Result<usize, String> {
        let ext = self.get_external_glossary();
        let list = sessions.list_sessions().await;
        let mut pushed = 0usize;
        for s in list {
            let Some(ref ready) = s.ready else { continue };
            if !ready.capabilities.iter().any(|c| c == okm_protocol::capability::TRANSLATION) {
                continue;
            }
            let existing = self.get_realtime_status(&s.session_id).await;
            if let Some(st) = existing.filter(|x| x.mode != RealtimeMode::Off) {
                let n = self
                    .sync_session_dict_with_app(
                        Some(app_handle),
                        sessions,
                        &s.session_id,
                        &st.project_id,
                        &ready.game_title,
                        None,
                    )
                    .await?;
                pushed = pushed.max(n);
            } else if !ext.is_empty() {
                let st = self
                    .set_session_translation(
                        app_handle.clone(),
                        Arc::clone(sessions),
                        s.session_id.clone(),
                        ready.game_title.clone(),
                        ready.game_title.clone(),
                        RealtimeMode::LocalOnly,
                        None,
                        None,
                    )
                    .await?;
                pushed = pushed.max(st.dict_size);
            }
        }
        Ok(pushed)
    }

    pub fn get_ai_settings_public(&self) -> Result<AiProviderSettingsPublic, String> {
        let guard = self.ai_store.lock().map_err(|e| e.to_string())?;
        Ok(guard.to_public())
    }

    pub fn save_ai_provider(
        &self,
        input: SaveAiProviderInput,
    ) -> Result<AiProviderSettingsPublic, String> {
        self.ensure_ai_config_writable()?;
        let mut guard = self.ai_store.lock().map_err(|e| e.to_string())?;
        let mut next = guard.clone();
        next.upsert_provider(input).map_err(|e| e.to_string())?;
        next.save_atomic(&self.ai_path).map_err(|e| e.to_string())?;
        *guard = next;
        Ok(guard.to_public())
    }

    pub fn delete_ai_provider(&self, id: &str) -> Result<AiProviderSettingsPublic, String> {
        self.ensure_ai_config_writable()?;
        let mut guard = self.ai_store.lock().map_err(|e| e.to_string())?;
        let mut next = guard.clone();
        next.delete_provider(id);
        next.save_atomic(&self.ai_path).map_err(|e| e.to_string())?;
        *guard = next;
        Ok(guard.to_public())
    }

    pub fn set_active_ai_provider(
        &self,
        id: Option<String>,
    ) -> Result<AiProviderSettingsPublic, String> {
        self.ensure_ai_config_writable()?;
        let mut guard = self.ai_store.lock().map_err(|e| e.to_string())?;
        let mut next = guard.clone();
        next.active_provider_id = id.filter(|s| !s.trim().is_empty());
        next.save_atomic(&self.ai_path).map_err(|e| e.to_string())?;
        *guard = next;
        Ok(guard.to_public())
    }

    #[cfg(test)]
    pub fn save_ai_global_prefs(
        &self,
        default_source_lang: String,
        default_target_lang: String,
        prompt_preset: String,
        custom_system_prompt: String,
        preserve_character_names: Option<bool>,
    ) -> Result<AiProviderSettingsPublic, String> {
        self.save_ai_global_prefs_with_lookahead(
            default_source_lang,
            default_target_lang,
            prompt_preset,
            custom_system_prompt,
            preserve_character_names,
            None,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn save_ai_global_prefs_with_lookahead(
        &self,
        default_source_lang: String,
        default_target_lang: String,
        prompt_preset: String,
        custom_system_prompt: String,
        preserve_character_names: Option<bool>,
        lookahead_preset: Option<LookaheadPreset>,
        preload_scene_enabled: Option<bool>,
    ) -> Result<AiProviderSettingsPublic, String> {
        self.ensure_ai_config_writable()?;
        let mut guard = self.ai_store.lock().map_err(|e| e.to_string())?;
        let mut next = guard.clone();
        if !default_source_lang.trim().is_empty() {
            next.default_source_lang = default_source_lang.trim().to_string();
        }
        if !default_target_lang.trim().is_empty() {
            next.default_target_lang = default_target_lang.trim().to_string();
        }
        if !prompt_preset.trim().is_empty() {
            next.prompt_preset = prompt_preset.trim().to_string();
        }
        next.custom_system_prompt = custom_system_prompt;
        if let Some(preserve) = preserve_character_names {
            next.preserve_character_names = preserve;
        }
        if let Some(preset) = lookahead_preset {
            next.lookahead_preset = preset;
        }
        if let Some(preload) = preload_scene_enabled {
            next.preload_scene_enabled = preload;
        }
        next.save_atomic(&self.ai_path).map_err(|e| e.to_string())?;
        *guard = next;
        Ok(guard.to_public())
    }

    pub fn get_default_langs(&self) -> (String, String) {
        self.ai_store
            .lock()
            .map(|g| (g.default_source_lang.clone(), g.default_target_lang.clone()))
            .unwrap_or_else(|_| ("auto".to_string(), "zh-CN".to_string()))
    }

    pub fn get_lookahead_defaults(&self) -> LookaheadRuntimeConfig {
        self.ai_store
            .lock()
            .map(|g| LookaheadRuntimeConfig {
                preset: g.lookahead_preset,
                preload_scene: g.preload_scene_enabled,
            })
            .unwrap_or_default()
    }

    pub fn resolve_effective_lookahead(
        &self,
        preset_override: Option<LookaheadPreset>,
        preload_override: Option<bool>,
    ) -> LookaheadRuntimeConfig {
        let defaults = self.get_lookahead_defaults();
        LookaheadRuntimeConfig {
            preset: preset_override.unwrap_or(defaults.preset),
            preload_scene: preload_override.unwrap_or(defaults.preload_scene),
        }
    }

    pub async fn sync_lookahead_to_active_sessions(
        &self,
        sessions: &SessionManager,
        target_project_id: Option<&str>,
        updated_override: Option<(Option<LookaheadPreset>, Option<bool>)>,
    ) {
        let target_sids: Vec<String> = {
            let guard = self.realtime_sessions.lock().await;
            let mut ov_guard = self.session_lookahead_overrides.lock().await;
            let mut out = Vec::new();
            for (sid, handle) in guard.iter() {
                if handle.status.mode == RealtimeMode::Off {
                    continue;
                }
                if let Some(pid) = target_project_id {
                    if handle.status.project_id != pid {
                        continue;
                    }
                    if let Some(ov) = updated_override {
                        ov_guard.insert(sid.clone(), ov);
                    }
                }
                out.push(sid.clone());
            }
            out
        };

        for sid in target_sids {
            let sess_lock = self.session_lock(&sid).await;
            let _sess_guard = sess_lock.lock().await;
            let target_state = {
                let guard = self.realtime_sessions.lock().await;
                let ov_guard = self.session_lookahead_overrides.lock().await;
                guard.get(&sid).and_then(|handle| {
                    if handle.status.mode == RealtimeMode::Off || handle.status.needs_resync {
                        return None;
                    }
                    let (p_ov, s_ov) = ov_guard.get(&sid).copied().unwrap_or((None, None));
                    Some((
                        handle.status.mode,
                        handle.status.ai_paused,
                        p_ov,
                        s_ov,
                        Arc::clone(&handle.clear_lookahead),
                        Arc::clone(&handle.clear_preload),
                    ))
                })
            };
            let Some((mode, ai_paused, p_ov, s_ov, clear_la, clear_pre)) = target_state else {
                drop(_sess_guard);
                self.prune_session_lock_if_idle(&sid, Some(&sess_lock))
                    .await;
                continue;
            };
            let eff = if ai_paused {
                LookaheadRuntimeConfig::off()
            } else {
                self.resolve_effective_lookahead(p_ov, s_ov)
                    .effective_for_mode(mode)
            };
            if eff.preset == LookaheadPreset::Off {
                clear_la.store(true, Ordering::Relaxed);
            }
            if !eff.preload_scene {
                clear_pre.store(true, Ordering::Relaxed);
            }
            let _ = sessions
                .call(
                    &sid,
                    "translation.configure",
                    eff.configure_payload(true, true, 2000),
                    Duration::from_secs(5),
                )
                .await;
            drop(_sess_guard);
            self.prune_session_lock_if_idle(&sid, Some(&sess_lock))
                .await;
        }
    }

    async fn pause_agent_lookahead_for_run(
        &self,
        sessions: &SessionManager,
        session_id: &str,
        run_id: u64,
    ) -> bool {
        let sess_lock = self.session_lock(session_id).await;
        let _sess_guard = sess_lock.lock().await;
        let should_send = {
            let guard = self.realtime_sessions.lock().await;
            guard.get(session_id).is_some_and(|h| {
                h.run_id == run_id
                    && h.status.mode != RealtimeMode::Off
                    && h.status.ai_paused
                    && !h.status.needs_resync
            })
        };
        if !should_send {
            drop(_sess_guard);
            self.prune_session_lock_if_idle(session_id, Some(&sess_lock))
                .await;
            return false;
        }
        let sent = match sessions
            .call(
                session_id,
                "translation.configure",
                LookaheadRuntimeConfig::off().configure_payload(true, true, 2000),
                Duration::from_secs(5),
            )
            .await
        {
            Ok(_) => true,
            Err(e) => {
                okm_core::logging::append_default_log(
                    "warn",
                    "ai-trans",
                    &format!(
                        "Failed to disable agent lookahead on ai_paused for {session_id}: {e}"
                    ),
                );
                false
            }
        };
        drop(_sess_guard);
        self.prune_session_lock_if_idle(session_id, Some(&sess_lock))
            .await;
        sent
    }

    fn resolve_provider_runtime_config(
        &self,
        provider_id: Option<&str>,
    ) -> Result<ResolvedAiRuntimeConfig, String> {
        let guard = self.ai_store.lock().map_err(|e| e.to_string())?;
        let explicit_id = provider_id.map(str::trim).filter(|s| !s.is_empty());
        let provider = guard.resolve_provider(explicit_id).cloned().ok_or_else(|| {
            if let Some(pid) = explicit_id {
                format!(
                    "指定的 AI 提供商（{pid}）已失效或被删除，已暂停翻译；请重新选择提供商或切换为「跟随默认」"
                )
            } else {
                "请先在「AI 提供商」页面添加并启用至少一个 AI 提供商".to_string()
            }
        })?;
        let api_key = AiProviderStore::decrypt_api_key(&provider).map_err(|e| e.to_string())?;
        Ok(ResolvedAiRuntimeConfig {
            provider,
            api_key,
            system_prompt: guard.resolved_system_prompt(),
            source_lang: guard.default_source_lang.clone(),
            target_lang: guard.default_target_lang.clone(),
            preserve_character_names: guard.preserve_character_names,
            prompt_preset: guard.prompt_preset.clone(),
        })
    }

    pub fn resolve_provider_and_key(
        &self,
        provider_id: Option<&str>,
    ) -> Result<(AiProviderConfig, String, String, String, String), String> {
        let cfg = self.resolve_provider_runtime_config(provider_id)?;
        Ok((
            cfg.provider,
            cfg.api_key,
            cfg.system_prompt,
            cfg.source_lang,
            cfg.target_lang,
        ))
    }

    pub async fn test_provider(&self, provider_id: &str) -> Result<ProviderTestResult, String> {
        let (provider, key, _sys, src_lang, tgt_lang) =
            self.resolve_provider_and_key(Some(provider_id))?;
        Ok(test_provider_connection(&provider, &key, &src_lang, &tgt_lang).await)
    }

    pub async fn fetch_models(&self, provider_id: &str) -> Result<Vec<String>, String> {
        let (provider, key, _sys, _src, _tgt) =
            self.resolve_provider_and_key(Some(provider_id))?;
        fetch_provider_models(&provider, &key)
            .await
            .map_err(|e| e.to_string())
    }

    pub async fn translate_single_entry(
        &self,
        app_handle: &AppHandle,
        project_id: &str,
        title: &str,
        original: &str,
        provider_id: Option<&str>,
    ) -> Result<TranslationEntry, String> {
        let ai_cfg = self.resolve_provider_runtime_config(provider_id)?;
        let (provider, key, sys_prompt, src_lang, tgt_lang, preserve_names) = (
            ai_cfg.provider,
            ai_cfg.api_key,
            ai_cfg.system_prompt,
            ai_cfg.source_lang,
            ai_cfg.target_lang,
            ai_cfg.preserve_character_names,
        );

        let (
            start_gen,
            ctx,
            terms,
            roster,
            custom_names,
            proj_src,
            proj_tgt,
            existed_before,
            expected_rev,
            entry_guard,
            short_circuit_tr,
        ) = {
            let _io = self.project_io_lock.lock().await;
            let start_gen = self.current_project_generation(project_id);
            let proj = load_or_create_project(project_id, title).map_err(|e| e.to_string())?;
            let existing = proj.entries.iter().find(|e| e.original == original);
            if existing.is_some_and(|e| e.locked) {
                return Err("该条目已锁定，请先解锁后再使用 AI 翻译".to_string());
            }
            let expected_rev = self.current_entry_revision(project_id, original);
            let (existed_before, entry_guard, ctx) = if let Some(e) = existing {
                (
                    true,
                    Some(EntryWriteGuard {
                        expected_translated: e.translated.clone(),
                        expected_status: e.status,
                        expected_context: e.context.clone(),
                        expected_revision: expected_rev,
                        require_empty: false,
                    }),
                    e.context.clone(),
                )
            } else {
                (false, None, String::new())
            };
            let (eff_src, eff_tgt) = resolve_project_langs(&proj, &src_lang, &tgt_lang);
            let custom_names = self.effective_custom_names(project_id, &proj);
            let roster = collect_project_character_roster(&proj, &custom_names);
            let gloss_hit = proj
                .term_glossary
                .iter()
                .find(|(k, v)| eq_ignore_case_unicode(k.trim(), original.trim()) && !v.trim().is_empty())
                .map(|(_, v)| v.trim().to_string());
            let short_circuit_tr = if let Some(gt) = gloss_hit {
                Some(gt)
            } else if should_hard_preserve_standalone_name_with_roster(
                original,
                &ctx,
                &proj.term_glossary,
                &custom_names,
                &roster,
                preserve_names,
            ) {
                Some(original.to_string())
            } else {
                None
            };
            (
                start_gen,
                ctx,
                proj.term_glossary.clone(),
                roster,
                custom_names,
                eff_src,
                eff_tgt,
                existed_before,
                expected_rev,
                entry_guard,
                short_circuit_tr,
            )
        };
        let _ = custom_names;

        let translated = if let Some(direct) = short_circuit_tr {
            direct
        } else {
            let items = vec![BatchTranslateItem {
                index: 0,
                original: original.to_string(),
                context: ctx,
            }];
            let res = translate_batch_with_roster(
                &provider,
                &key,
                &sys_prompt,
                &proj_src,
                &proj_tgt,
                &items,
                &terms,
                &[],
                "",
                preserve_names,
                &roster,
            )
            .await
            .map_err(|e| e.to_string())?;

            res.translations
                .get(&0)
                .cloned()
                .ok_or_else(|| {
                    "AI 未返回合格译文（可能损坏了关键控制符或未通过质量校验）".to_string()
                })?
        };
        let warning = check_control_token_mismatch(original, &translated);
        let now = now_unix_secs();

        let _io = self.project_io_lock.lock().await;
        if self.current_project_generation(project_id) != start_gen {
            return Err("翻译项目已被清空或删除，本次翻译已取消".to_string());
        }
        if self.current_entry_revision(project_id, original) != expected_rev {
            return Err("该条目在翻译期间已被删除或修改，已保留最新状态".to_string());
        }
        let mut proj = load_or_create_project(project_id, title).map_err(|e| e.to_string())?;
        let (cur_def_src, cur_def_tgt) = self.get_default_langs();
        let (_, cur_tgt) = resolve_project_langs(&proj, &cur_def_src, &cur_def_tgt);
        let updated_entry = apply_single_entry_guarded(
            &mut proj,
            original,
            translated,
            warning,
            now,
            existed_before,
            entry_guard.as_ref(),
            &proj_tgt,
            &cur_tgt,
        )?;
        proj.updated_at = now;
        save_project_atomic(&proj).map_err(|e| e.to_string())?;
        self.bump_entry_revisions(project_id, [original]);
        self.emit_project_updated(app_handle, &proj.project_id, 0, 1, proj.entries.len());
        Ok(updated_entry)
    }

    pub async fn get_batch_status(&self, project_id: &str) -> Option<BatchJobStatus> {
        let guard = self.batch_jobs.lock().await;
        guard.get(project_id).map(|h| h.status.clone())
    }

    pub async fn cancel_batch(&self, project_id: &str) -> bool {
        let guard = self.batch_jobs.lock().await;
        if let Some(h) = guard.get(project_id) {
            h.cancel.store(true, Ordering::Relaxed);
            true
        } else {
            false
        }
    }

    async fn try_reserve_batch_job(
        &self,
        project_id: &str,
    ) -> Result<(u64, Arc<AtomicBool>), String> {
        let mut guard = self.batch_jobs.lock().await;
        if let Some(existing) = guard.get(project_id) {
            if existing.status.running {
                return Err("该项目已有批量翻译任务正在运行中".into());
            }
        }
        let job_id = self.next_batch_job_id.fetch_add(1, Ordering::Relaxed);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        guard.insert(
            project_id.to_string(),
            BatchJobHandle {
                job_id,
                cancel: Arc::clone(&cancel_flag),
                status: BatchJobStatus {
                    project_id: project_id.to_string(),
                    running: true,
                    total: 0,
                    completed: 0,
                    failed: 0,
                    skipped: 0,
                    last_error: None,
                },
            },
        );
        Ok((job_id, cancel_flag))
    }

    async fn release_batch_job_if_matches(&self, project_id: &str, job_id: u64) {
        let mut guard = self.batch_jobs.lock().await;
        if guard.get(project_id).is_some_and(|h| h.job_id == job_id) {
            guard.remove(project_id);
        }
    }

    pub async fn start_batch_translation(
        self: &Arc<Self>,
        app_handle: AppHandle,
        sessions: Arc<SessionManager>,
        project_id: String,
        title: String,
        provider_id: Option<String>,
        scope: BatchScope,
        selected_originals: Vec<String>,
    ) -> Result<BatchJobStatus, String> {
        let (job_id, cancel_flag) = self.try_reserve_batch_job(&project_id).await?;

        let ai_cfg = match self.resolve_provider_runtime_config(provider_id.as_deref()) {
            Ok(v) => v,
            Err(e) => {
                self.release_batch_job_if_matches(&project_id, job_id).await;
                return Err(e);
            }
        };
        let (provider, key, sys_prompt, default_src, default_tgt, preserve_names) = (
            ai_cfg.provider,
            ai_cfg.api_key,
            ai_cfg.system_prompt,
            ai_cfg.source_lang,
            ai_cfg.target_lang,
            ai_cfg.preserve_character_names,
        );

        let (
            start_gen,
            items_to_translate,
            entry_guards,
            terms,
            roster,
            src_lang,
            tgt_lang,
            short_circuited_delta,
            short_circuited_count,
        ) = {
            let _io = self.project_io_lock.lock().await;
            let start_gen = self.current_project_generation(&project_id);
            let mut proj = match load_or_create_project(&project_id, &title) {
                Ok(p) => p,
                Err(e) => {
                    self.release_batch_job_if_matches(&project_id, job_id).await;
                    return Err(e.to_string());
                }
            };
            if let Err(e) =
                self.heal_project_if_needed(&project_id, &mut proj, "ai-batch", "before batch")
            {
                self.release_batch_job_if_matches(&project_id, job_id).await;
                return Err(e);
            }
            let custom_names = self.effective_custom_names(&project_id, &proj);
            let roster = collect_project_character_roster(&proj, &custom_names);
            let glossary_snapshot = proj.term_glossary.clone();
            let now = now_unix_secs();
            let selected_set: HashSet<String> = selected_originals.into_iter().collect();
            let mut items = Vec::new();
            let mut guards: HashMap<usize, EntryWriteGuard> = HashMap::new();
            let mut direct_delta = Map::new();
            let mut direct_count = 0usize;
            for (idx, entry) in proj.entries.iter_mut().enumerate() {
                let take = match scope {
                    BatchScope::UntranslatedOnly => {
                        !entry.locked && entry.translated.trim().is_empty()
                    }
                    BatchScope::AllUnlocked => !entry.locked,
                    BatchScope::Selected => !entry.locked && selected_set.contains(&entry.original),
                };
                if !take {
                    continue;
                }
                let gloss_hit = glossary_snapshot
                    .iter()
                    .find(|(k, v)| {
                        eq_ignore_case_unicode(k.trim(), entry.original.trim()) && !v.trim().is_empty()
                    })
                    .map(|(_, v)| v.trim().to_string());
                let direct_tr = if let Some(gt) = gloss_hit {
                    Some(gt)
                } else if should_hard_preserve_standalone_name_with_roster(
                    &entry.original,
                    &entry.context,
                    &glossary_snapshot,
                    &custom_names,
                    &roster,
                    preserve_names,
                ) {
                    Some(entry.original.clone())
                } else {
                    None
                };
                if let Some(tr) = direct_tr {
                    entry.translated = tr.clone();
                    entry.status = TranslationStatus::Machine;
                    entry.warning = None;
                    entry.updated_at = now;
                    direct_delta.insert(entry.original.clone(), Value::String(tr));
                    direct_count += 1;
                    continue;
                }
                items.push(BatchTranslateItem {
                    index: idx,
                    original: entry.original.clone(),
                    context: entry.context.clone(),
                });
                guards.insert(
                    idx,
                    EntryWriteGuard {
                        expected_translated: entry.translated.clone(),
                        expected_status: entry.status,
                        expected_context: entry.context.clone(),
                        expected_revision: self.current_entry_revision(&project_id, &entry.original),
                        require_empty: scope == BatchScope::UntranslatedOnly,
                    },
                );
            }
            if direct_count > 0 {
                proj.updated_at = now;
                if let Err(e) = save_project_atomic(&proj) {
                    self.release_batch_job_if_matches(&project_id, job_id).await;
                    return Err(format!("保存直通词条失败: {e}"));
                }
                self.bump_entry_revisions(&project_id, direct_delta.keys().map(String::as_str));
                self.emit_project_updated(
                    &app_handle,
                    &project_id,
                    0,
                    direct_count,
                    proj.entries.len(),
                );
            }
            let (eff_src, eff_tgt) = resolve_project_langs(&proj, &default_src, &default_tgt);
            (
                start_gen,
                items,
                guards,
                glossary_snapshot,
                roster,
                eff_src,
                eff_tgt,
                direct_delta,
                direct_count,
            )
        };

        if !short_circuited_delta.is_empty() {
            let bound_sids: Vec<String> = {
                let rs = self.realtime_sessions.lock().await;
                rs.iter()
                    .filter(|(_, h)| {
                        h.status.project_id == project_id
                            && h.status.mode != RealtimeMode::Off
                            && !h.status.needs_resync
                    })
                    .map(|(sid, _)| sid.clone())
                    .collect()
            };
            for sid in bound_sids {
                let _ = sessions
                    .call(
                        &sid,
                        "translation.setEntries",
                        json!({ "entries": Value::Object(short_circuited_delta.clone()), "replace": false }),
                        Duration::from_secs(5),
                    )
                    .await;
            }
        }

        let total = items_to_translate.len() + short_circuited_count;
        let initial_status = BatchJobStatus {
            project_id: project_id.clone(),
            running: !items_to_translate.is_empty(),
            total,
            completed: short_circuited_count,
            failed: 0,
            skipped: 0,
            last_error: None,
        };

        if items_to_translate.is_empty() {
            self.release_batch_job_if_matches(&project_id, job_id).await;
            let _ = app_handle.emit("okm:translation-progress", initial_status.clone());
            return Ok(initial_status);
        }

        {
            let mut guard = self.batch_jobs.lock().await;
            if let Some(h) = guard.get_mut(&project_id).filter(|h| h.job_id == job_id) {
                h.status = initial_status.clone();
            }
        }
        let _ = app_handle.emit("okm:translation-progress", initial_status.clone());

        let runtime = Arc::clone(self);
        tokio::spawn(async move {
            let batch_size = provider.batch_size.clamp(1, 50);
            let concurrency = provider.concurrency.clamp(1, 8);
            okm_core::logging::append_default_log(
                "info",
                "ai-batch",
                &format!(
                    "Started batch translation for project={} total={} batch_size={} concurrency={} model={}",
                    project_id, total, batch_size, concurrency, provider.model
                ),
            );

            let chunks: Vec<Vec<BatchTranslateItem>> = items_to_translate
                .chunks(batch_size)
                .map(|c| c.to_vec())
                .collect();
            let mut chunk_iter = chunks.into_iter();
            let mut join_set = tokio::task::JoinSet::new();

            loop {
                while !cancel_flag.load(Ordering::Relaxed) && join_set.len() < concurrency {
                    let Some(chunk_vec) = chunk_iter.next() else {
                        break;
                    };
                    let p_cfg = provider.clone();
                    let p_key = key.clone();
                    let s_prompt = sys_prompt.clone();
                    let s_lang = src_lang.clone();
                    let t_lang = tgt_lang.clone();
                    let terms_cl = terms.clone();
                    let roster_cl = roster.clone();

                    join_set.spawn(async move {
                        let chunk_len = chunk_vec.len();
                        let res = translate_batch_with_roster(
                            &p_cfg,
                            &p_key,
                            &s_prompt,
                            &s_lang,
                            &t_lang,
                            &chunk_vec,
                            &terms_cl,
                            &[],
                            "",
                            preserve_names,
                            &roster_cl,
                        )
                        .await;
                        (chunk_vec, chunk_len, res)
                    });
                }

                if join_set.is_empty() {
                    break;
                }

                let joined = tokio::select! {
                    res = join_set.join_next() => res,
                    _ = async {
                        while !cancel_flag.load(Ordering::Relaxed) {
                            tokio::time::sleep(Duration::from_millis(250)).await;
                        }
                    } => {
                        join_set.abort_all();
                        while join_set.join_next().await.is_some() {}
                        break;
                    }
                };

                let Some(Ok((chunk_vec, chunk_len, res))) = joined else {
                    continue;
                };
                let mut delta_entries = Map::new();
                let mut err_msg: Option<String> = None;
                let mut ok_count = 0usize;
                let fail_count: usize;
                let mut skipped_count = 0usize;
                let mut fatal_abort = false;

                match res {
                    Ok(out) => {
                        let _io = runtime.project_io_lock.lock().await;
                        if cancel_flag.load(Ordering::Relaxed)
                            || runtime.current_project_generation(&project_id) != start_gen
                        {
                            join_set.abort_all();
                            while join_set.join_next().await.is_some() {}
                            break;
                        }
                        let (cur_def_src, cur_def_tgt) = runtime.get_default_langs();
                        let cur_revs: HashMap<String, u64> = chunk_vec
                            .iter()
                            .map(|it| {
                                (
                                    it.original.clone(),
                                    runtime.current_entry_revision(&project_id, &it.original),
                                )
                            })
                            .collect();
                        match apply_batch_chunk_guarded_with_revs_in(
                            &okm_core::storage::default_data_dir(),
                            &project_id,
                            &title,
                            &chunk_vec,
                            &out,
                            Some(&entry_guards),
                            Some((&tgt_lang, &cur_def_src, &cur_def_tgt)),
                            Some(&cur_revs),
                        ) {
                            Ok((saved_ok, saved_fail, saved_skipped, saved_delta, total_entries)) => {
                                ok_count = saved_ok;
                                fail_count = saved_fail;
                                skipped_count = saved_skipped;
                                delta_entries = saved_delta;
                                if ok_count > 0 {
                                    runtime.bump_entry_revisions(
                                        &project_id,
                                        delta_entries.keys().map(String::as_str),
                                    );
                                    runtime.emit_project_updated(
                                        &app_handle,
                                        &project_id,
                                        0,
                                        ok_count,
                                        total_entries,
                                    );
                                }
                            }
                            Err(msg) => {
                                ok_count = 0;
                                fail_count = chunk_len;
                                delta_entries.clear();
                                okm_core::logging::append_default_log(
                                    "warn",
                                    "ai-batch",
                                    &format!("Batch writeback failed for project={project_id}: {msg}"),
                                );
                                err_msg = Some(msg);
                            }
                        }
                    }
                    Err(e) => {
                        fail_count = chunk_len;
                        fatal_abort = matches!(e, okm_core::CoreError::AiFatal(_));
                        let msg = e.to_string();
                        okm_core::logging::append_default_log(
                            "warn",
                            "ai-batch",
                            &format!("Batch chunk failed for project={project_id}: {msg}"),
                        );
                        err_msg = Some(msg);
                    }
                }

                // Push delta to any active realtime session bound to this project
                if !delta_entries.is_empty() {
                    let bound_sids: Vec<String> = {
                        let rs = runtime.realtime_sessions.lock().await;
                        rs.iter()
                            .filter(|(_, h)| {
                                h.status.project_id == project_id
                                    && h.status.mode != RealtimeMode::Off
                                    && !h.status.needs_resync
                            })
                            .map(|(sid, _)| sid.clone())
                            .collect()
                    };
                    for sid in bound_sids {
                        let sess_lock = runtime.session_lock(&sid).await;
                        let _sess_guard = sess_lock.lock().await;
                        let still_bound = {
                            let rs = runtime.realtime_sessions.lock().await;
                            rs.get(&sid).is_some_and(|h| {
                                h.status.project_id == project_id
                                    && h.status.mode != RealtimeMode::Off
                                    && !h.status.needs_resync
                            })
                        };
                        if still_bound {
                            let _ = sessions
                                .call(
                                    &sid,
                                    "translation.setEntries",
                                    json!({ "entries": Value::Object(delta_entries.clone()), "replace": false }),
                                    Duration::from_secs(5),
                                )
                                .await;
                        }
                        runtime
                            .prune_session_lock_if_idle(&sid, Some(&sess_lock))
                            .await;
                    }
                }

                let updated_status = {
                    let mut guard = runtime.batch_jobs.lock().await;
                    if let Some(h) = guard.get_mut(&project_id).filter(|h| h.job_id == job_id) {
                        h.status.completed += ok_count;
                        h.status.failed += fail_count;
                        h.status.skipped += skipped_count;
                        if err_msg.is_some() {
                            h.status.last_error = err_msg;
                        }
                        Some(h.status.clone())
                    } else {
                        None
                    }
                };
                if let Some(st) = updated_status {
                    let _ = app_handle.emit("okm:translation-progress", st);
                }
                if fatal_abort {
                    join_set.abort_all();
                    while join_set.join_next().await.is_some() {}
                    break;
                }
            }

            let final_status = {
                let mut guard = runtime.batch_jobs.lock().await;
                if let Some(h) = guard.get_mut(&project_id).filter(|h| h.job_id == job_id) {
                    h.status.running = false;
                    Some(h.status.clone())
                } else {
                    None
                }
            };
            if let Some(st) = final_status {
                okm_core::logging::append_default_log(
                    "info",
                    "ai-batch",
                    &format!(
                        "Finished batch translation for project={} completed={} failed={}",
                        project_id, st.completed, st.failed
                    ),
                );
                let _ = app_handle.emit("okm:translation-progress", st);
            }
        });

        Ok(initial_status)
    }

    async fn session_lock(&self, session_id: &str) -> Arc<AsyncMutex<()>> {
        let mut guard = self.session_locks.lock().await;
        Arc::clone(
            guard
                .entry(session_id.to_string())
                .or_insert_with(|| Arc::new(AsyncMutex::new(()))),
        )
    }

    async fn is_realtime_run_active(&self, session_id: &str, run_id: u64) -> bool {
        let guard = self.realtime_sessions.lock().await;
        guard.get(session_id).is_some_and(|h| h.run_id == run_id)
    }

    async fn is_realtime_run_resync_paused(&self, session_id: &str, run_id: u64) -> bool {
        let guard = self.realtime_sessions.lock().await;
        guard
            .get(session_id)
            .is_some_and(|h| h.run_id == run_id && h.status.needs_resync)
    }

    fn is_pre_swap_staged_rejection(err: &okm_core::CoreError) -> bool {
        match err {
            okm_core::CoreError::SessionNotFound(_) => true,
            okm_core::CoreError::Rpc { message, .. } => {
                message.contains("staged transaction not initialized")
                    || message.contains("staged txId mismatch")
            }
            _ => false,
        }
    }

    async fn push_dictionary_to_session_detailed(
        sessions: &SessionManager,
        session_id: &str,
        dict: &HashMap<String, String>,
    ) -> Result<usize, PushDictionaryError> {
        static NEXT_DICT_TX_ID: AtomicU64 = AtomicU64::new(1);

        let total = dict.len();
        if total == 0 {
            sessions
                .call(
                    session_id,
                    "translation.setEntries",
                    json!({ "entries": {}, "replace": true }),
                    Duration::from_secs(8),
                )
                .await
                .map_err(|e| PushDictionaryError {
                    active_may_have_changed: !matches!(e, okm_core::CoreError::SessionNotFound(_)),
                    message: e.to_string(),
                })?;
            return Ok(0);
        }

        let pairs: Vec<(&String, &String)> = dict.iter().collect();
        let chunks: Vec<&[(&String, &String)]> = pairs.chunks(500).collect();
        if chunks.len() == 1 {
            let mut map = Map::new();
            for (k, v) in chunks[0] {
                map.insert((*k).clone(), Value::String((*v).clone()));
            }
            sessions
                .call(
                    session_id,
                    "translation.setEntries",
                    json!({
                        "entries": Value::Object(map),
                        "replace": true
                    }),
                    Duration::from_secs(10),
                )
                .await
                .map_err(|e| PushDictionaryError {
                    active_may_have_changed: !matches!(e, okm_core::CoreError::SessionNotFound(_)),
                    message: e.to_string(),
                })?;
            return Ok(total);
        }

        let tx_id = format!(
            "dict-tx-{}",
            NEXT_DICT_TX_ID.fetch_add(1, Ordering::Relaxed)
        );
        let last_idx = chunks.len() - 1;
        for (chunk_idx, chunk) in chunks.into_iter().enumerate() {
            let mut map = Map::new();
            for (k, v) in chunk {
                map.insert((*k).clone(), Value::String((*v).clone()));
            }
            let is_commit = chunk_idx == last_idx;
            if let Err(e) = sessions
                .call(
                    session_id,
                    "translation.setEntries",
                    json!({
                        "entries": Value::Object(map),
                        "replace": chunk_idx == 0,
                        "staged": true,
                        "commit": is_commit,
                        "txId": tx_id,
                    }),
                    Duration::from_secs(10),
                )
                .await
            {
                let active_may_have_changed = is_commit && !Self::is_pre_swap_staged_rejection(&e);
                let _ = sessions
                    .call(
                        session_id,
                        "translation.setEntries",
                        json!({
                            "entries": {},
                            "abort": true,
                            "txId": tx_id,
                        }),
                        Duration::from_secs(2),
                    )
                    .await;
                return Err(PushDictionaryError {
                    message: e.to_string(),
                    active_may_have_changed,
                });
            }
        }
        Ok(total)
    }

    #[cfg(test)]
    async fn push_dictionary_to_session(
        sessions: &SessionManager,
        session_id: &str,
        dict: &HashMap<String, String>,
    ) -> Result<usize, String> {
        Self::push_dictionary_to_session_detailed(sessions, session_id, dict)
            .await
            .map_err(|e| e.message)
    }

    async fn record_needs_resync_unlocked(
        &self,
        app_handle: Option<&AppHandle>,
        session_id: &str,
        fallback: ResyncFallbackMeta<'_>,
        err_msg: &str,
    ) -> RealtimeTranslationStatus {
        let st = {
            let mut guard = self.realtime_sessions.lock().await;
            if let Some(h) = guard.get_mut(session_id) {
                h.status.needs_resync = true;
                h.status.last_error = Some(err_msg.to_string());
                h.status.clone()
            } else {
                let st = RealtimeTranslationStatus {
                    session_id: session_id.to_string(),
                    project_id: fallback.project_id.to_string(),
                    mode: RealtimeMode::Off,
                    provider_id: fallback.provider_id.map(str::to_string),
                    provider_name: fallback.provider_name.map(str::to_string),
                    ai_paused: false,
                    needs_resync: true,
                    dict_size: 0,
                    hit_count: 0,
                    miss_count: 0,
                    captured_count: 0,
                    ai_translated_count: 0,
                    last_error: Some(err_msg.to_string()),
                };
                guard.insert(
                    session_id.to_string(),
                    RealtimeSessionHandle {
                        run_id: 0,
                        cancel: Arc::new(AtomicBool::new(true)),
                        clear_lookahead: Arc::new(AtomicBool::new(false)),
                        clear_preload: Arc::new(AtomicBool::new(false)),
                        title: fallback.title.to_string(),
                        extra_glossary_path: fallback.extra_glossary_path.map(str::to_string),
                        status: st.clone(),
                    },
                );
                st
            }
        };
        if let Some(app) = app_handle {
            let _ = app.emit("okm:realtime-translation", st.clone());
        }
        st
    }

    async fn update_poller_join_status(
        &self,
        session_id: &str,
        run_id: u64,
        ai_done_now: usize,
        ai_paused: bool,
        ai_err_now: Option<String>,
    ) -> Option<RealtimeTranslationStatus> {
        let mut guard = self.realtime_sessions.lock().await;
        let handle = guard.get_mut(session_id).filter(|h| h.run_id == run_id)?;
        handle.status.ai_translated_count += ai_done_now;
        if ai_paused {
            handle.status.ai_paused = true;
        }
        if !handle.status.needs_resync {
            if ai_err_now.is_some() {
                handle.status.last_error = ai_err_now;
            } else if ai_done_now > 0 {
                handle.status.last_error = None;
            }
        }
        Some(handle.status.clone())
    }

    async fn update_poller_poll_status(
        &self,
        session_id: &str,
        run_id: u64,
        metrics: PollMetricsUpdate,
        capture_save_err: Option<String>,
    ) -> Result<Option<RealtimeTranslationStatus>, ()> {
        let mut guard = self.realtime_sessions.lock().await;
        let Some(handle) = guard.get_mut(session_id).filter(|h| h.run_id == run_id) else {
            return Err(());
        };
        if handle.status.needs_resync {
            return Ok(None);
        }
        handle.status.dict_size = metrics.dict_size;
        handle.status.hit_count = metrics.hit_count;
        handle.status.miss_count = metrics.miss_count;
        handle.status.captured_count += metrics.captured_added;
        if capture_save_err.is_some() {
            handle.status.last_error = capture_save_err;
        }
        Ok(Some(handle.status.clone()))
    }

    async fn apply_sync_session_dict_unlocked(
        &self,
        app_handle: Option<&AppHandle>,
        sessions: &SessionManager,
        session_id: &str,
        project_id: &str,
        dict: &HashMap<String, String>,
    ) -> Result<usize, String> {
        match Self::push_dictionary_to_session_detailed(sessions, session_id, dict).await {
            Ok(dict_size) => {
                let (updated, resync_reconcile) = {
                    let mut guard = self.realtime_sessions.lock().await;
                    let ov_guard = self.session_lookahead_overrides.lock().await;
                    let is_matching_off_placeholder = guard.get(session_id).is_some_and(|h| {
                        h.status.mode == RealtimeMode::Off
                            && h.status.needs_resync
                            && h.status.project_id == project_id
                    });
                    if is_matching_off_placeholder {
                        let st = guard.remove(session_id).map(|mut h| {
                            h.status.dict_size = dict_size;
                            h.status.needs_resync = false;
                            h.status.last_error = None;
                            h.status
                        });
                        (st, None)
                    } else {
                        let mut reconcile = None;
                        let st = guard
                            .get_mut(session_id)
                            .filter(|h| {
                                h.status.mode != RealtimeMode::Off
                                    && h.status.project_id == project_id
                            })
                            .map(|h| {
                                let was_needs_resync = h.status.needs_resync;
                                h.status.dict_size = dict_size;
                                h.status.needs_resync = false;
                                if was_needs_resync || !h.status.ai_paused {
                                    h.status.last_error = None;
                                }
                                if was_needs_resync {
                                    let (p_ov, s_ov) =
                                        ov_guard.get(session_id).copied().unwrap_or((None, None));
                                    reconcile = Some((
                                        h.status.mode,
                                        h.status.ai_paused,
                                        p_ov,
                                        s_ov,
                                        Arc::clone(&h.clear_lookahead),
                                        Arc::clone(&h.clear_preload),
                                    ));
                                }
                                h.status.clone()
                            });
                        (st, reconcile)
                    }
                };
                if let Some((mode, ai_paused, p_ov, s_ov, clear_la, clear_pre)) = resync_reconcile {
                    let eff = if ai_paused {
                        LookaheadRuntimeConfig::off()
                    } else {
                        self.resolve_effective_lookahead(p_ov, s_ov)
                            .effective_for_mode(mode)
                    };
                    if eff.preset == LookaheadPreset::Off {
                        clear_la.store(true, Ordering::Relaxed);
                    }
                    if !eff.preload_scene {
                        clear_pre.store(true, Ordering::Relaxed);
                    }
                    if let Err(e) = sessions
                        .call(
                            session_id,
                            "translation.configure",
                            eff.configure_payload(true, true, 2000),
                            Duration::from_secs(5),
                        )
                        .await
                    {
                        okm_core::logging::append_default_log(
                            "warn",
                            "ai-trans",
                            &format!(
                                "Failed to reconcile translation.configure after resync for {session_id}: {e}"
                            ),
                        );
                    }
                }
                if let (Some(app), Some(st)) = (app_handle, updated) {
                    let _ = app.emit("okm:realtime-translation", st);
                }
                Ok(dict_size)
            }
            Err(push_err) => {
                let err_msg = if push_err.active_may_have_changed {
                    let msg = format!(
                        "同步词典结果不确定 ({})，请重新同步词典",
                        push_err.message
                    );
                    let _ = self
                        .record_needs_resync_unlocked(
                            app_handle,
                            session_id,
                            ResyncFallbackMeta {
                                project_id,
                                title: project_id,
                                provider_id: None,
                                provider_name: None,
                                extra_glossary_path: None,
                            },
                            &msg,
                        )
                        .await;
                    msg
                } else {
                    push_err.message
                };
                Err(err_msg)
            }
        }
    }

    pub async fn sync_session_dict_with_app(
        &self,
        app_handle: Option<&AppHandle>,
        sessions: &SessionManager,
        session_id: &str,
        project_id: &str,
        title: &str,
        extra_glossary_path: Option<&str>,
    ) -> Result<usize, String> {
        let sess_lock = self.session_lock(session_id).await;
        let _sess_guard = sess_lock.lock().await;
        let res = match self
            .build_merged_dictionary(project_id, title, extra_glossary_path)
            .await
        {
            Ok(dict) => {
                self.apply_sync_session_dict_unlocked(
                    app_handle,
                    sessions,
                    session_id,
                    project_id,
                    &dict,
                )
                .await
            }
            Err(e) => Err(e),
        };
        self.prune_session_lock_if_idle(session_id, Some(&sess_lock))
            .await;
        res
    }

    #[allow(dead_code)]
    pub async fn sync_session_dict(
        &self,
        sessions: &SessionManager,
        session_id: &str,
        project_id: &str,
        title: &str,
        extra_glossary_path: Option<&str>,
    ) -> Result<usize, String> {
        self.sync_session_dict_with_app(
            None,
            sessions,
            session_id,
            project_id,
            title,
            extra_glossary_path,
        )
        .await
    }

    pub async fn get_realtime_status(&self, session_id: &str) -> Option<RealtimeTranslationStatus> {
        let guard = self.realtime_sessions.lock().await;
        guard.get(session_id).map(|h| h.status.clone())
    }

    async fn prune_session_lock_if_idle(
        &self,
        session_id: &str,
        held_lock: Option<&Arc<AsyncMutex<()>>>,
    ) {
        let mut locks = self.session_locks.lock().await;
        if self.realtime_sessions.lock().await.contains_key(session_id) {
            return;
        }
        let expected_count = if held_lock.is_some() { 2 } else { 1 };
        if let Some(entry) = locks.get(session_id) {
            let ptr_ok = held_lock.is_none_or(|h| Arc::ptr_eq(entry, h));
            if ptr_ok && Arc::strong_count(entry) == expected_count {
                locks.remove(session_id);
            }
        }
    }

    pub async fn stop_session(&self, session_id: &str) {
        let sess_lock = self.session_lock(session_id).await;
        let _sess_guard = sess_lock.lock().await;
        let removed = self.realtime_sessions.lock().await.remove(session_id);
        self.session_lookahead_overrides
            .lock()
            .await
            .remove(session_id);
        if let Some(h) = removed {
            h.cancel.store(true, Ordering::Relaxed);
        }
        self.prune_session_lock_if_idle(session_id, Some(&sess_lock))
            .await;
    }

    async fn push_and_configure_with_rollback_inner(
        sessions: &SessionManager,
        session_id: &str,
        next_dict: &HashMap<String, String>,
        prev_rollback: PrevDictRollback<'_>,
    ) -> Result<usize, (String, bool)> {
        Self::push_and_configure_with_options(
            sessions,
            session_id,
            next_dict,
            prev_rollback,
            LookaheadRuntimeConfig::off(),
        )
        .await
    }

    async fn push_and_configure_with_options(
        sessions: &SessionManager,
        session_id: &str,
        next_dict: &HashMap<String, String>,
        prev_rollback: PrevDictRollback<'_>,
        lookahead_cfg: LookaheadRuntimeConfig,
    ) -> Result<usize, (String, bool)> {
        let dict_size = match Self::push_dictionary_to_session_detailed(sessions, session_id, next_dict).await {
            Ok(n) => n,
            Err(push_err) => {
                if !push_err.active_may_have_changed {
                    return Err((push_err.message, false));
                }
                match prev_rollback {
                    PrevDictRollback::Loaded(old_dict) => {
                        if let Err(rb_err) =
                            Self::push_dictionary_to_session_detailed(sessions, session_id, old_dict)
                                .await
                        {
                            return Err((
                                format!(
                                    "推送词典结果不确定 ({})，且回滚旧词典失败 ({})，请重新同步词典",
                                    push_err.message, rb_err.message
                                ),
                                true,
                            ));
                        }
                        return Err((
                            format!("推送词典失败（已自动恢复旧词典）：{}", push_err.message),
                            false,
                        ));
                    }
                    PrevDictRollback::LoadFailed(load_err) => {
                        return Err((
                            format!(
                                "推送词典结果不确定 ({})，且无法读取旧项目词典以回滚 ({load_err})，请重新同步词典",
                                push_err.message
                            ),
                            true,
                        ));
                    }
                    PrevDictRollback::NotNeeded | PrevDictRollback::FromOff => {
                        return Err((
                            format!("推送词典结果不确定 ({})，请重新同步词典", push_err.message),
                            true,
                        ));
                    }
                }
            }
        };

        if let Err(conf_err) = sessions
            .call(
                session_id,
                "translation.configure",
                lookahead_cfg.configure_payload(true, true, 2000),
                Duration::from_secs(5),
            )
            .await
        {
            match prev_rollback {
                PrevDictRollback::Loaded(old_dict) => {
                    if let Err(rb_err) =
                        Self::push_dictionary_to_session_detailed(sessions, session_id, old_dict)
                            .await
                    {
                        return Err((
                            format!(
                                "切换实时翻译配置失败 ({conf_err})，且回滚旧词典失败 ({})，请重新同步词典",
                                rb_err.message
                            ),
                            true,
                        ));
                    }
                    return Err((conf_err.to_string(), false));
                }
                PrevDictRollback::LoadFailed(load_err) => {
                    return Err((
                        format!(
                            "切换实时翻译配置失败 ({conf_err})，且无法读取旧项目词典以回滚 ({load_err})，请重新同步词典"
                        ),
                        true,
                    ));
                }
                PrevDictRollback::FromOff => {
                    if matches!(conf_err, okm_core::CoreError::SessionNotFound(_)) {
                        return Err((conf_err.to_string(), false));
                    }
                    let off_res = sessions
                        .call(
                            session_id,
                            "translation.configure",
                            LookaheadRuntimeConfig::off().configure_payload(false, false, 2000),
                            Duration::from_secs(5),
                        )
                        .await;
                    let clear_res = if off_res.is_ok() {
                        let empty = HashMap::new();
                        Self::push_dictionary_to_session_detailed(sessions, session_id, &empty)
                            .await
                            .map(|_| ())
                            .map_err(|e| e.message)
                    } else {
                        Ok(())
                    };
                    match (off_res, clear_res) {
                        (Ok(_), Ok(())) => return Err((conf_err.to_string(), false)),
                        (Err(off_err), _) => {
                            return Err((
                                format!(
                                    "启用实时翻译配置失败 ({conf_err})，且回滚关闭失败 ({off_err})，请重新同步词典"
                                ),
                                true,
                            ));
                        }
                        (Ok(_), Err(clear_err)) => {
                            return Err((
                                format!(
                                    "启用实时翻译配置失败 ({conf_err})，且清空词典回滚失败 ({clear_err})，请重新同步词典"
                                ),
                                true,
                            ));
                        }
                    }
                }
                PrevDictRollback::NotNeeded => {
                    return Err((conf_err.to_string(), false));
                }
            }
        }

        Ok(dict_size)
    }

    #[cfg_attr(not(test), allow(dead_code))]
    async fn push_and_configure_with_rollback(
        sessions: &SessionManager,
        session_id: &str,
        next_dict: &HashMap<String, String>,
        prev_dict: Option<&HashMap<String, String>>,
    ) -> Result<usize, (String, bool)> {
        let prev_rollback = match prev_dict {
            Some(old) => PrevDictRollback::Loaded(old),
            None => PrevDictRollback::NotNeeded,
        };
        Self::push_and_configure_with_rollback_inner(sessions, session_id, next_dict, prev_rollback)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn set_session_translation(
        self: &Arc<Self>,
        app_handle: AppHandle,
        sessions: Arc<SessionManager>,
        session_id: String,
        project_id: String,
        title: String,
        mode: RealtimeMode,
        provider_id: Option<String>,
        extra_glossary_path: Option<String>,
    ) -> Result<RealtimeTranslationStatus, String> {
        self.set_session_translation_with_lookahead(
            app_handle,
            sessions,
            session_id,
            project_id,
            title,
            mode,
            provider_id,
            extra_glossary_path,
            None,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn set_session_translation_with_lookahead(
        self: &Arc<Self>,
        app_handle: AppHandle,
        sessions: Arc<SessionManager>,
        session_id: String,
        project_id: String,
        title: String,
        mode: RealtimeMode,
        provider_id: Option<String>,
        extra_glossary_path: Option<String>,
        lookahead_preset_override: Option<LookaheadPreset>,
        preload_scene_override: Option<bool>,
    ) -> Result<RealtimeTranslationStatus, String> {
        let provider_id = provider_id
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let bound_provider_name: Option<String> = if mode == RealtimeMode::LocalPlusAi {
            let (resolved_cfg, _, _, _, _) =
                self.resolve_provider_and_key(provider_id.as_deref())?;
            if provider_id.is_some() {
                Some(resolved_cfg.name)
            } else {
                None
            }
        } else {
            None
        };

        let sess_lock = self.session_lock(&session_id).await;
        let _sess_guard = sess_lock.lock().await;

        if mode == RealtimeMode::Off {
            let off_res = sessions
                .call(
                    &session_id,
                    "translation.configure",
                    LookaheadRuntimeConfig::off().configure_payload(false, false, 2000),
                    Duration::from_secs(5),
                )
                .await;
            if let Err(e) = off_res {
                let still_alive = sessions
                    .list_sessions()
                    .await
                    .iter()
                    .any(|s| s.session_id == session_id);
                if still_alive {
                    self.prune_session_lock_if_idle(&session_id, Some(&sess_lock))
                        .await;
                    return Err(format!("关闭游戏内实时翻译失败: {e}"));
                }
            }
            if let Some(prev) = self.realtime_sessions.lock().await.remove(&session_id) {
                prev.cancel.store(true, Ordering::Relaxed);
            }
            self.session_lookahead_overrides
                .lock()
                .await
                .remove(&session_id);
            self.prune_session_lock_if_idle(&session_id, Some(&sess_lock))
                .await;
            let st = RealtimeTranslationStatus {
                session_id: session_id.clone(),
                project_id,
                mode: RealtimeMode::Off,
                provider_id,
                provider_name: None,
                ai_paused: false,
                needs_resync: false,
                dict_size: 0,
                hit_count: 0,
                miss_count: 0,
                captured_count: 0,
                ai_translated_count: 0,
                last_error: None,
            };
            let _ = app_handle.emit("okm:realtime-translation", st.clone());
            return Ok(st);
        }

        let prev_active = {
            let guard = self.realtime_sessions.lock().await;
            guard
                .get(&session_id)
                .filter(|h| h.status.mode != RealtimeMode::Off)
                .map(|h| {
                    (
                        h.status.project_id.clone(),
                        h.title.clone(),
                        h.extra_glossary_path.clone(),
                    )
                })
        };

        let next_dict = match self
            .build_merged_dictionary(&project_id, &title, extra_glossary_path.as_deref())
            .await
        {
            Ok(d) => d,
            Err(e) => {
                self.prune_session_lock_if_idle(&session_id, Some(&sess_lock))
                    .await;
                return Err(e);
            }
        };
        let prev_rollback_owned: Option<Result<HashMap<String, String>, String>> =
            if let Some((ref prev_pid, ref prev_title, ref prev_glossary)) = prev_active {
                if prev_pid != &project_id || prev_glossary != &extra_glossary_path {
                    Some(
                        self.build_merged_dictionary(prev_pid, prev_title, prev_glossary.as_deref())
                            .await,
                    )
                } else {
                    None
                }
            } else {
                None
            };
        let prev_rollback = match prev_rollback_owned.as_ref() {
            Some(Ok(d)) => PrevDictRollback::Loaded(d),
            Some(Err(e)) => PrevDictRollback::LoadFailed(e.clone()),
            None if prev_active.is_none() => PrevDictRollback::FromOff,
            None => PrevDictRollback::NotNeeded,
        };

        let effective_lookahead = self
            .resolve_effective_lookahead(lookahead_preset_override, preload_scene_override)
            .effective_for_mode(mode);

        let dict_size = match Self::push_and_configure_with_options(
            &sessions,
            &session_id,
            &next_dict,
            prev_rollback,
            effective_lookahead,
        )
        .await
        {
            Ok(n) => n,
            Err((err_msg, needs_resync)) => {
                if needs_resync {
                    let _ = self
                        .record_needs_resync_unlocked(
                            Some(&app_handle),
                            &session_id,
                            ResyncFallbackMeta {
                                project_id: &project_id,
                                title: &title,
                                provider_id: provider_id.as_deref(),
                                provider_name: bound_provider_name.as_deref(),
                                extra_glossary_path: extra_glossary_path.as_deref(),
                            },
                            &err_msg,
                        )
                        .await;
                } else {
                    self.prune_session_lock_if_idle(&session_id, Some(&sess_lock))
                        .await;
                }
                return Err(err_msg);
            }
        };

        let run_id = self.next_realtime_run_id.fetch_add(1, Ordering::Relaxed);
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let clear_lookahead_flag = Arc::new(AtomicBool::new(false));
        let clear_preload_flag = Arc::new(AtomicBool::new(false));
        let initial_status = RealtimeTranslationStatus {
            session_id: session_id.clone(),
            project_id: project_id.clone(),
            mode,
            provider_id: provider_id.clone(),
            provider_name: bound_provider_name.clone(),
            ai_paused: false,
            needs_resync: false,
            dict_size,
            hit_count: 0,
            miss_count: 0,
            captured_count: 0,
            ai_translated_count: 0,
            last_error: None,
        };
        {
            let mut guard = self.realtime_sessions.lock().await;
            if let Some(prev) = guard.insert(
                session_id.clone(),
                RealtimeSessionHandle {
                    run_id,
                    cancel: Arc::clone(&cancel_flag),
                    clear_lookahead: Arc::clone(&clear_lookahead_flag),
                    clear_preload: Arc::clone(&clear_preload_flag),
                    title: title.clone(),
                    extra_glossary_path: extra_glossary_path.clone(),
                    status: initial_status.clone(),
                },
            ) {
                prev.cancel.store(true, Ordering::Relaxed);
            }
        }
        self.session_lookahead_overrides.lock().await.insert(
            session_id.clone(),
            (lookahead_preset_override, preload_scene_override),
        );
        drop(_sess_guard);
        let _ = app_handle.emit("okm:realtime-translation", initial_status.clone());

        let runtime = Arc::clone(self);
        tokio::spawn(async move {
            let mut queues = RealtimeTranslationQueues::default();
            let mut recent_dialogue_ctx: VecDeque<PreviousContextLine> = VecDeque::with_capacity(3);
            let mut last_agent_recent: Vec<(String, String, String)> = Vec::new();
            let mut active_bg_batches = 0usize;
            let mut join_set: tokio::task::JoinSet<(
                RealtimeBatchKind,
                Vec<QueuedRealtimeItem>,
                u64,
                String,
                HashMap<String, u64>,
                std::time::Instant,
                Result<okm_core::ai_client::BatchTranslateOutput, okm_core::CoreError>,
                HashMap<String, String>,
                Vec<String>,
                bool,
            )> = tokio::task::JoinSet::new();
            let mut last_flush = tokio::time::Instant::now();
            let mut last_poll = tokio::time::Instant::now()
                .checked_sub(Duration::from_millis(150))
                .unwrap_or_else(tokio::time::Instant::now);
            let mut max_concurrent: usize = 2;
            let mut consecutive_poll_errors = 0u32;
            let mut ai_paused = false;
            let mut delayed_retry_load_backoff = DelayedRetryLoadBackoff::default();
            let mut agent_lookahead_pause_pending = false;
            let mut last_pause_retry = tokio::time::Instant::now();
            let mut set_entries_batches = 0u32;
            let mut exit_reason: Option<String> = None;

            while !cancel_flag.load(Ordering::Relaxed) {
                if clear_lookahead_flag.swap(false, Ordering::Relaxed) {
                    queues.clear_unsent_lookahead();
                }
                if clear_preload_flag.swap(false, Ordering::Relaxed) {
                    queues.clear_unsent_preload();
                }
                let resync_paused = runtime
                    .is_realtime_run_resync_paused(&session_id, run_id)
                    .await;
                if ai_paused
                    && agent_lookahead_pause_pending
                    && !resync_paused
                    && last_pause_retry.elapsed() >= Duration::from_secs(2)
                {
                    if runtime
                        .pause_agent_lookahead_for_run(&sessions, &session_id, run_id)
                        .await
                    {
                        agent_lookahead_pause_pending = false;
                    }
                    last_pause_retry = tokio::time::Instant::now();
                }
                if ai_paused || mode != RealtimeMode::LocalPlusAi {
                    queues.clear_delayed_live_retries();
                    delayed_retry_load_backoff.reset();
                }
                if mode == RealtimeMode::LocalPlusAi && !ai_paused && !resync_paused {
                    let retry_now = std::time::Instant::now();
                    if !queues.has_due_delayed_live_retry(retry_now) {
                        delayed_retry_load_backoff.reset();
                    } else if delayed_retry_load_backoff.allows(retry_now) {
                        let _io = runtime.project_io_lock.lock().await;
                        match load_or_create_project(&project_id, &title) {
                            Ok(proj) => {
                                delayed_retry_load_backoff.reset();
                                let cur_gen = runtime.current_project_generation(&project_id);
                                let deleted_set = runtime.snapshot_deleted_originals(&project_id);
                                let promoted = queues.promote_due_retries(
                                    &proj,
                                    mode,
                                    ai_paused,
                                    cur_gen,
                                    &deleted_set,
                                    |orig| runtime.current_entry_revision(&project_id, orig),
                                    retry_now,
                                );
                                if !promoted.is_empty() {
                                    okm_core::logging::append_default_log(
                                        "info",
                                        "ai-trans",
                                        &format!(
                                            "Realtime delayed auto-rescue promoted {} item(s) for project={project_id}",
                                            promoted.len()
                                        ),
                                    );
                                }
                            }
                            Err(e) => {
                                let err_count = delayed_retry_load_backoff.record_error(retry_now);
                                if err_count == 1 || err_count % 15 == 0 {
                                    okm_core::logging::append_default_log(
                                        "warn",
                                        "ai-trans",
                                        &format!(
                                            "Realtime delayed auto-rescue failed to load project={project_id} (attempt #{err_count}, backing off {}s): {e}",
                                            DELAYED_RETRY_LOAD_BACKOFF.as_secs()
                                        ),
                                    );
                                }
                            }
                        }
                    }
                    while join_set.len() < max_concurrent {
                        let bg_limit = max_concurrent.saturating_sub(1).max(1);
                        let ui_ready = !queues.pending_ui.is_empty()
                            && (queues.pending_ui.len() >= REALTIME_MAX_UI_ITEMS
                                || last_flush.elapsed() >= Duration::from_millis(150));
                        let bg_slot_available = active_bg_batches < bg_limit;
                        let should_dispatch = !queues.pending_dialogue.is_empty()
                            || ui_ready
                            || (bg_slot_available
                                && (!queues.pending_lookahead_near.is_empty()
                                    || !queues.pending_lookahead_far.is_empty()
                                    || !queues.pending_preload.is_empty()));
                        if !should_dispatch {
                            break;
                        }
                        let ai_cfg =
                            match runtime.resolve_provider_runtime_config(provider_id.as_deref()) {
                                Ok(cfg) => cfg,
                                Err(err_str) => {
                                    ai_paused = true;
                                    join_set.abort_all();
                                    active_bg_batches = 0;
                                    queues.clear_all();
                                    let display_err = if let Some(ref pname) = bound_provider_name {
                                        format!(
                                            "指定的 AI 提供商「{pname}」已失效或被删除，已暂停 AI 补翻（本地译文继续生效），请重新选择提供商"
                                        )
                                    } else {
                                        err_str
                                    };
                                    let updated = {
                                        let mut guard = runtime.realtime_sessions.lock().await;
                                        let Some(handle) = guard.get_mut(&session_id).filter(|h| h.run_id == run_id) else {
                                            break;
                                        };
                                        handle.status.ai_paused = true;
                                        handle.status.last_error = Some(display_err);
                                        handle.status.clone()
                                    };
                                    let _ = app_handle.emit("okm:realtime-translation", updated);
                                    agent_lookahead_pause_pending = true;
                                    if runtime
                                        .pause_agent_lookahead_for_run(&sessions, &session_id, run_id)
                                        .await
                                    {
                                        agent_lookahead_pause_pending = false;
                                    }
                                    last_pause_retry = tokio::time::Instant::now();
                                    break;
                                }
                            };
                        let (p_cfg, p_key, sys_prompt, def_src, def_tgt, preserve_names, prompt_preset) = (
                            ai_cfg.provider,
                            ai_cfg.api_key,
                            ai_cfg.system_prompt,
                            ai_cfg.source_lang,
                            ai_cfg.target_lang,
                            ai_cfg.preserve_character_names,
                            ai_cfg.prompt_preset,
                        );
                        max_concurrent = p_cfg.concurrency.clamp(1, 3);
                        if join_set.len() >= max_concurrent {
                            break;
                        }
                        let bg_limit_now = max_concurrent.saturating_sub(1).max(1);
                        let (far_max_items, preload_max_items) =
                            realtime_bg_batch_limits(max_concurrent, p_cfg.batch_size);
                        let Some((batch_kind, raw_batch_items)) = queues.pop_next_batch(
                            ui_ready,
                            active_bg_batches < bg_limit_now,
                            far_max_items,
                            preload_max_items,
                        ) else {
                            break;
                        };
                        let (batch_items_queued, batch_expected_revs, rt_gen, terms, roster, src_l, tgt_l) = {
                            let _io = runtime.project_io_lock.lock().await;
                            let cur_gen = runtime.current_project_generation(&project_id);
                            let deleted_set = runtime.snapshot_deleted_originals(&project_id);
                            let (valid_items, expected_revs) = queues.validate_for_dispatch(
                                raw_batch_items,
                                cur_gen,
                                &deleted_set,
                                |orig| runtime.current_entry_revision(&project_id, orig),
                            );
                            if valid_items.is_empty() {
                                (
                                    valid_items,
                                    expected_revs,
                                    cur_gen,
                                    HashMap::new(),
                                    Vec::new(),
                                    def_src.clone(),
                                    def_tgt.clone(),
                                )
                            } else if let Ok(proj) = load_or_create_project(&project_id, &title) {
                                let (eff_src, eff_tgt) =
                                    resolve_project_langs(&proj, &def_src, &def_tgt);
                                let custom_names = runtime.snapshot_custom_names(&project_id);
                                let roster = collect_project_character_roster(&proj, &custom_names);
                                (
                                    valid_items,
                                    expected_revs,
                                    cur_gen,
                                    proj.term_glossary,
                                    roster,
                                    eff_src,
                                    eff_tgt,
                                )
                            } else {
                                (
                                    valid_items,
                                    expected_revs,
                                    cur_gen,
                                    HashMap::new(),
                                    Vec::new(),
                                    def_src.clone(),
                                    def_tgt.clone(),
                                )
                            }
                        };
                        if batch_items_queued.is_empty() {
                            continue;
                        }
                        last_flush = tokio::time::Instant::now();
                        if batch_kind.is_background() {
                            active_bg_batches += 1;
                        }

                        let batch_items: Vec<BatchTranslateItem> = batch_items_queued
                            .iter()
                            .enumerate()
                            .map(|(i, item)| BatchTranslateItem {
                                index: i,
                                original: item.original.clone(),
                                context: item.context.clone(),
                            })
                            .collect();
                        let prev_ctx: Vec<PreviousContextLine> = if batch_kind.uses_previous_context() {
                            recent_dialogue_ctx.iter().cloned().collect()
                        } else {
                            Vec::new()
                        };

                        join_set.spawn(async move {
                            let started = std::time::Instant::now();
                            let expected_tgt = tgt_l.clone();
                            let res = translate_batch_with_roster(
                                &p_cfg,
                                &p_key,
                                &sys_prompt,
                                &src_l,
                                &tgt_l,
                                &batch_items,
                                &terms,
                                &prev_ctx,
                                &prompt_preset,
                                preserve_names,
                                &roster,
                            )
                            .await;
                            (
                                batch_kind,
                                batch_items_queued,
                                rt_gen,
                                expected_tgt,
                                batch_expected_revs,
                                started,
                                res,
                                terms,
                                roster,
                                preserve_names,
                            )
                        });
                    }
                }

                let poll_wait = Duration::from_millis(150).saturating_sub(last_poll.elapsed());
                tokio::select! {
                    Some(joined) = join_set.join_next(), if !join_set.is_empty() => {
                        let mut ai_done_now = 0usize;
                        let mut ai_err_now: Option<String> = None;
                        let mut newly_ai_paused = false;
                        if let Ok((batch_kind, batch_items_queued, rt_gen, expected_tgt, batch_expected_revs, started, res, batch_terms, batch_roster, batch_preserve_names)) = joined {
                            if batch_kind.is_background() {
                                active_bg_batches = active_bg_batches.saturating_sub(1);
                            }
                            let elapsed = started.elapsed();
                            if elapsed >= Duration::from_secs(10) {
                                okm_core::logging::append_default_log(
                                    "warn",
                                    "ai-trans",
                                    &format!(
                                        "Realtime {:?} batch ({} items) took {:.1}s for {session_id}",
                                        batch_kind,
                                        batch_items_queued.len(),
                                        elapsed.as_secs_f32()
                                    ),
                                );
                            }
                            match res {
                                Ok(out) => {
                                    let sess_lock = runtime.session_lock(&session_id).await;
                                    let _sess_guard = sess_lock.lock().await;
                                    if cancel_flag.load(Ordering::Relaxed)
                                        || !runtime.is_realtime_run_active(&session_id, run_id).await
                                    {
                                        queues.finish_dispatched(&batch_items_queued);
                                        break;
                                    }
                                    let mut delta = Map::new();
                                    let caught_up_live;
                                    {
                                        let _io = runtime.project_io_lock.lock().await;
                                        caught_up_live = queues.finish_dispatched(&batch_items_queued);
                                        let cur_gen = runtime.current_project_generation(&project_id);
                                        if cur_gen != rt_gen {
                                            continue;
                                        }
                                        let (cur_def_src, cur_def_tgt) = runtime.get_default_langs();
                                        let deleted_set = runtime.snapshot_deleted_originals(&project_id);
                                        let cur_revs: HashMap<String, u64> = batch_items_queued
                                            .iter()
                                            .map(|it| {
                                                (
                                                    it.original.clone(),
                                                    runtime.current_entry_revision(&project_id, &it.original),
                                                )
                                            })
                                            .collect();
                                        match apply_realtime_batch_and_bump_revisions_with_report_in(
                                            &runtime,
                                            &okm_core::storage::default_data_dir(),
                                            &project_id,
                                            &title,
                                            &batch_items_queued,
                                            &out,
                                            Some((&expected_tgt, &cur_def_src, &cur_def_tgt)),
                                            Some((&batch_expected_revs, &cur_revs)),
                                            Some(&deleted_set),
                                        ) {
                                            Ok(report) => {
                                                let saved_added = report.added;
                                                let saved_updated = report.updated;
                                                let saved_delta = report.delta;
                                                let total_entries = report.total_entries;
                                                let saved_done = saved_added + saved_updated;
                                                if saved_done > 0 {
                                                    if matches!(
                                                        batch_kind,
                                                        RealtimeBatchKind::LiveDialogue
                                                            | RealtimeBatchKind::LookaheadNear
                                                    ) {
                                                        for item in &batch_items_queued {
                                                            if let Some(tr) = saved_delta
                                                                .get(&item.original)
                                                                .and_then(|v| v.as_str())
                                                            {
                                                                if is_realtime_recent_context_eligible(
                                                                    &item.original,
                                                                    &item.context,
                                                                ) && check_preserved_name_violation(
                                                                    &item.original,
                                                                    tr,
                                                                    &expected_tgt,
                                                                    &item.context,
                                                                    batch_preserve_names,
                                                                    &batch_roster,
                                                                    Some(&batch_terms),
                                                                )
                                                                .is_empty()
                                                                {
                                                                    push_recent_dialogue_context(
                                                                        &mut recent_dialogue_ctx,
                                                                        &item.original,
                                                                        tr,
                                                                    );
                                                                }
                                                            }
                                                        }
                                                    }
                                                    delta = saved_delta;
                                                    ai_done_now = saved_done;
                                                    runtime.emit_project_updated(
                                                        &app_handle,
                                                        &project_id,
                                                        saved_added,
                                                        saved_updated,
                                                        total_entries,
                                                    );
                                                }
                                                let outcome_events = queues.record_batch_outcome(
                                                    batch_kind,
                                                    &batch_items_queued,
                                                    &batch_expected_revs,
                                                    rt_gen,
                                                    cur_gen,
                                                    &delta,
                                                    &report.quality_dropped,
                                                    &caught_up_live,
                                                    mode,
                                                    ai_paused,
                                                    |orig| cur_revs.get(orig).copied().unwrap_or(0),
                                                    std::time::Instant::now(),
                                                );
                                                #[cfg(not(test))]
                                                for ev in outcome_events {
                                                    match ev {
                                                        QualityRetryEvent::BgDroppedNoLiveRetry { orig } => {
                                                            okm_core::logging::append_default_log(
                                                                "warn",
                                                                "ai-trans",
                                                                &format!(
                                                                    "Realtime {:?} quality drop suppressed for background retries (live budget untouched) project={project_id} orig={:?}",
                                                                    batch_kind, orig
                                                                ),
                                                            );
                                                        }
                                                        QualityRetryEvent::LiveCatchupRequeued { orig } => {
                                                            okm_core::logging::append_default_log(
                                                                "warn",
                                                                "ai-trans",
                                                                &format!(
                                                                    "Realtime {:?} quality drop caught up by live gameplay; requeued for live attempt (budget untouched) project={project_id} orig={:?}",
                                                                    batch_kind, orig
                                                                ),
                                                            );
                                                        }
                                                        QualityRetryEvent::LiveCooldown { orig, failures, cooldown } => {
                                                            okm_core::logging::append_default_log(
                                                                "warn",
                                                                "ai-trans",
                                                                &format!(
                                                                    "Realtime live quality drop #{failures} for project={project_id}; cooling down {}s before auto-rescue orig={:?}",
                                                                    cooldown.as_secs(),
                                                                    orig
                                                                ),
                                                            );
                                                        }
                                                        QualityRetryEvent::LivePaused { orig, failures } => {
                                                            okm_core::logging::append_default_log(
                                                                "warn",
                                                                "ai-trans",
                                                                &format!(
                                                                    "Realtime live quality drop #{failures} for project={project_id}; auto-retry paused until manual edit/re-translate or revision change orig={:?}",
                                                                    orig
                                                                ),
                                                            );
                                                        }
                                                    }
                                                }
                                                #[cfg(test)]
                                                let _ = outcome_events;
                                            }
                                            Err(msg) => {
                                                okm_core::logging::append_default_log(
                                                    "warn",
                                                    "ai-trans",
                                                    &format!("Realtime writeback failed for {project_id}: {msg}"),
                                                );
                                                ai_err_now = Some(msg);
                                            }
                                        }
                                    }
                                    let resync_paused_now = runtime
                                        .is_realtime_run_resync_paused(&session_id, run_id)
                                        .await;
                                    if !delta.is_empty() && !resync_paused_now {
                                        let silent_push = should_push_realtime_set_entries_silently(
                                            batch_kind,
                                            &caught_up_live,
                                            &delta,
                                        );
                                        match sessions
                                            .call(
                                                &session_id,
                                                "translation.setEntries",
                                                json!({
                                                    "entries": Value::Object(delta),
                                                    "replace": false,
                                                    "silent": silent_push
                                                }),
                                                Duration::from_secs(5),
                                            )
                                            .await
                                        {
                                            Ok(resp) => {
                                                set_entries_batches += 1;
                                                if let Some(dbg) = resp.get("debug") {
                                                    let has_err = dbg
                                                        .get("lastErr")
                                                        .and_then(|v| v.as_str())
                                                        .is_some_and(|s| !s.is_empty());
                                                    if has_err
                                                        || set_entries_batches <= 5
                                                        || set_entries_batches % 10 == 0
                                                    {
                                                        okm_core::logging::append_default_log(
                                                            if has_err { "warn" } else { "info" },
                                                            "ai-trans",
                                                            &format!(
                                                                "Realtime setEntries applied ({ai_done_now} entries, silent={silent_push}, batch #{set_entries_batches}) for {session_id}: {dbg}"
                                                            ),
                                                        );
                                                    }
                                                }
                                            }
                                            Err(e) => {
                                                okm_core::logging::append_default_log(
                                                    "warn",
                                                    "ai-trans",
                                                    &format!(
                                                        "Realtime setEntries failed for {session_id}: {e}"
                                                    ),
                                                );
                                            }
                                        }
                                    }
                                }
                                Err(e) => {
                                    let caught_up_live = queues.finish_dispatched(&batch_items_queued);
                                    if matches!(e, okm_core::CoreError::AiFatal(_)) {
                                        if !ai_paused {
                                            newly_ai_paused = true;
                                        }
                                        ai_paused = true;
                                        join_set.abort_all();
                                        active_bg_batches = 0;
                                        queues.clear_all();
                                    } else if !caught_up_live.is_empty() {
                                        let cur_gen = runtime.current_project_generation(&project_id);
                                        queues.requeue_caught_up_on_error(
                                            &batch_items_queued,
                                            &batch_expected_revs,
                                            rt_gen,
                                            cur_gen,
                                            &caught_up_live,
                                            mode,
                                            ai_paused,
                                            |orig| runtime.current_entry_revision(&project_id, orig),
                                            std::time::Instant::now(),
                                        );
                                    }
                                    let err_str = e.to_string();
                                    okm_core::logging::append_default_log(
                                        "warn",
                                        "ai-trans",
                                        &format!(
                                            "Realtime {:?} AI batch failed ({} items) for {session_id}: {err_str}",
                                            batch_kind,
                                            batch_items_queued.len()
                                        ),
                                    );
                                    ai_err_now = Some(err_str);
                                }
                            }
                        }
                        let Some(updated) = runtime
                            .update_poller_join_status(
                                &session_id,
                                run_id,
                                ai_done_now,
                                ai_paused,
                                ai_err_now,
                            )
                            .await
                        else {
                            break;
                        };
                        let _ = app_handle.emit("okm:realtime-translation", updated);
                        if newly_ai_paused {
                            agent_lookahead_pause_pending = true;
                            if runtime
                                .pause_agent_lookahead_for_run(&sessions, &session_id, run_id)
                                .await
                            {
                                agent_lookahead_pause_pending = false;
                            }
                            last_pause_retry = tokio::time::Instant::now();
                        }
                        continue;
                    }
                    _ = tokio::time::sleep(poll_wait) => {
                        last_poll = tokio::time::Instant::now();
                        if cancel_flag.load(Ordering::Relaxed) {
                            break;
                        }
                        if runtime
                            .is_realtime_run_resync_paused(&session_id, run_id)
                            .await
                        {
                            continue;
                        }

                        let poll_res = sessions
                            .call(
                                &session_id,
                                "translation.pollCaptured",
                                json!({ "limit": 100 }),
                                Duration::from_secs(6),
                            )
                            .await;

                        let val = match poll_res {
                            Ok(v) => {
                                consecutive_poll_errors = 0;
                                v
                            }
                            Err(e) => {
                                let still_alive = sessions
                                    .list_sessions()
                                    .await
                                    .iter()
                                    .any(|s| s.session_id == session_id);
                                if !still_alive {
                                    okm_core::logging::append_default_log(
                                        "info",
                                        "ai-trans",
                                        &format!("Realtime poller stopped: session {session_id} disconnected"),
                                    );
                                    exit_reason = Some("游戏会话已断开".to_string());
                                    break;
                                }
                                if runtime
                                    .is_realtime_run_resync_paused(&session_id, run_id)
                                    .await
                                {
                                    continue;
                                }
                                consecutive_poll_errors += 1;
                                if consecutive_poll_errors == 1 || consecutive_poll_errors % 5 == 0 {
                                    okm_core::logging::append_default_log(
                                        "warn",
                                        "ai-trans",
                                        &format!(
                                            "Realtime pollCaptured transient error #{consecutive_poll_errors} for {session_id}: {e}"
                                        ),
                                    );
                                }
                                if consecutive_poll_errors >= 20 {
                                    okm_core::logging::append_default_log(
                                        "warn",
                                        "ai-trans",
                                        &format!("Realtime poller aborted after 20 consecutive errors for {session_id}"),
                                    );
                                    exit_reason = Some("实时轮询连续失败 20 次已自动停止".to_string());
                                    break;
                                }
                                tokio::time::sleep(Duration::from_millis(350)).await;
                                continue;
                            }
                        };

                        let latest_hit_count = val["hitCount"].as_u64().unwrap_or(0);
                        let latest_miss_count = val["missCount"].as_u64().unwrap_or(0);
                        let latest_dict_size =
                            val["dictSize"].as_u64().unwrap_or(dict_size as u64) as usize;

                        let mut newly_captured = Vec::new();
                        if let Some(arr) = val["items"].as_array() {
                            for it in arr {
                                if let Some(orig) = it["original"].as_str() {
                                    let ctx = it["context"].as_str().unwrap_or("runtime").to_string();
                                    newly_captured.push((orig.to_string(), ctx));
                                }
                            }
                        }

                        let lookahead_replace = val["lookaheadReplace"].as_bool().unwrap_or(false);
                        let mut lookahead_items: Vec<(String, String, usize)> = Vec::new();
                        if let Some(arr) = val["lookaheadItems"].as_array() {
                            for it in arr {
                                if let Some(orig) = it["original"].as_str() {
                                    let ctx = it["context"].as_str().unwrap_or("lookahead").to_string();
                                    let dist = it["distance"].as_u64().unwrap_or(1).max(1) as usize;
                                    lookahead_items.push((orig.to_string(), ctx, dist));
                                }
                            }
                        }

                        let preload_reset = val["preloadReset"].as_bool().unwrap_or(false);
                        let mut preload_items: Vec<(String, String)> = Vec::new();
                        if let Some(arr) = val["preloadItems"].as_array() {
                            for it in arr {
                                if let Some(orig) = it["original"].as_str() {
                                    let ctx = it["context"].as_str().unwrap_or("preload").to_string();
                                    preload_items.push((orig.to_string(), ctx));
                                }
                            }
                        }

                        let incoming_custom_names: Vec<String> = val["customNames"]
                            .as_array()
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                                    .filter(|s| !s.is_empty())
                                    .collect()
                            })
                            .unwrap_or_default();
                        let incoming_cast_names: Vec<String> = val["castNames"]
                            .as_array()
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
                                    .filter(|s| !s.is_empty())
                                    .collect()
                            })
                            .unwrap_or_default();
                        if !incoming_custom_names.is_empty() {
                            runtime.record_custom_names(&project_id, incoming_custom_names.clone());
                        }

                        let agent_recent: Vec<(String, String, String)> = val["recentContext"]
                            .as_array()
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|it| {
                                        Some((
                                            it["original"].as_str()?.to_string(),
                                            it["translated"].as_str()?.to_string(),
                                            it["context"].as_str().unwrap_or("renpy.say").to_string(),
                                        ))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        if preload_reset && agent_recent.is_empty() {
                            recent_dialogue_ctx.clear();
                            last_agent_recent.clear();
                        }
                        if agent_recent != last_agent_recent {
                            let preserve_now = runtime.get_preserve_character_names();
                            let custom_now = runtime.snapshot_custom_names(&project_id);
                            let (recent_tgt, recent_roster, recent_terms) = {
                                let _io = runtime.project_io_lock.lock().await;
                                if let Ok(proj) = load_or_create_project(&project_id, &title) {
                                    let (def_src, def_tgt) = runtime.get_default_langs();
                                    let (_, eff_tgt) = resolve_project_langs(&proj, &def_src, &def_tgt);
                                    let r = collect_project_character_roster(&proj, &custom_now);
                                    (eff_tgt, r, proj.term_glossary)
                                } else {
                                    ("zh-CN".to_string(), Vec::new(), HashMap::new())
                                }
                            };
                            for (orig, tr, ctx) in &agent_recent {
                                if is_realtime_recent_context_eligible(orig, ctx)
                                    && check_preserved_name_violation(
                                        orig,
                                        tr,
                                        &recent_tgt,
                                        ctx,
                                        preserve_now,
                                        &recent_roster,
                                        Some(&recent_terms),
                                    )
                                    .is_empty()
                                {
                                    push_recent_dialogue_context(&mut recent_dialogue_ctx, orig, tr);
                                }
                            }
                            last_agent_recent = agent_recent;
                        }

                        let has_work = !newly_captured.is_empty()
                            || lookahead_replace
                            || !lookahead_items.is_empty()
                            || preload_reset
                            || !preload_items.is_empty()
                            || !incoming_custom_names.is_empty()
                            || !incoming_cast_names.is_empty();

                        let mut capture_save_err: Option<String> = None;
                        if has_work {
                            let sess_lock = runtime.session_lock(&session_id).await;
                            let _sess_guard = sess_lock.lock().await;
                            if cancel_flag.load(Ordering::Relaxed)
                                || !runtime.is_realtime_run_active(&session_id, run_id).await
                            {
                                break;
                            }
                            if runtime
                                .is_realtime_run_resync_paused(&session_id, run_id)
                                .await
                            {
                                continue;
                            }
                            let mut instant_hits = Map::new();
                            let mut has_live_instant_hit = false;
                            {
                                let _io = runtime.project_io_lock.lock().await;
                                match load_or_create_project(&project_id, &title) {
                                    Ok(mut proj) => {
                                        let (_, default_tgt_lang) = runtime.get_default_langs();
                                        let matcher = TranslationBackflowMatcher::from_project(&proj);
                                        let proj_is_jp = project_has_japanese_source(&proj);
                                        let target_is_zh = project_targets_chinese_with_default(
                                            &proj,
                                            &default_tgt_lang,
                                        );
                                        let mut roster_changed = false;
                                        for cn in &incoming_custom_names {
                                            if !proj
                                                .custom_character_names
                                                .iter()
                                                .any(|x| eq_ignore_case_unicode(x, cn))
                                            {
                                                proj.custom_character_names.push(cn.clone());
                                                roster_changed = true;
                                            }
                                        }
                                        for cn in &incoming_cast_names {
                                            let cand = if is_eligible_auto_roster_name(cn) {
                                                Some(cn.clone())
                                            } else if let Some(tail) = extract_title_name_tail(cn) {
                                                let tw: Vec<&str> = tail.split_whitespace().collect();
                                                if (tw.len() > 1
                                                    || !is_ambiguous_common_english_name_word(tw[0]))
                                                    && is_eligible_auto_roster_name(&tail)
                                                {
                                                    Some(tail)
                                                } else {
                                                    None
                                                }
                                            } else {
                                                None
                                            };
                                            if let Some(name) = cand {
                                                if !proj
                                                    .auto_character_names
                                                    .iter()
                                                    .any(|x| eq_ignore_case_unicode(x, &name))
                                                {
                                                    proj.auto_character_names.push(name);
                                                    roster_changed = true;
                                                }
                                            }
                                        }
                                        let capture_preserve_names = runtime.get_preserve_character_names();
                                        let capture_custom_names = runtime.effective_custom_names(&project_id, &proj);
                                        let capture_roster =
                                            collect_project_character_roster(&proj, &capture_custom_names);
                                        queues.preserve_names = capture_preserve_names;
                                        queues.custom_names = capture_custom_names;
                                        queues.roster = capture_roster;
                                        queues.pending_hard_preserve_writes.clear();
                                        if roster_changed {
                                            proj.updated_at = now_unix_secs();
                                            let _ = save_project_atomic(&proj);
                                            runtime.invalidate_healed_cache(&project_id);
                                        }
                                        let mut capture_saved = true;
                                        if !newly_captured.is_empty() {
                                            newly_captured.retain(|(orig, _ctx)| {
                                                !matcher.matches_for_project(orig, proj_is_jp)
                                                    && !(target_is_zh
                                                        && is_already_target_chinese(orig, proj_is_jp))
                                            });
                                            let added = merge_extracted_items(&mut proj, &newly_captured);
                                            if added > 0 {
                                                match save_project_atomic(&proj) {
                                                    Ok(_) => {
                                                        runtime.emit_project_updated(
                                                            &app_handle,
                                                            &proj.project_id,
                                                            added,
                                                            0,
                                                            proj.entries.len(),
                                                        );
                                                    }
                                                    Err(e) => {
                                                        capture_saved = false;
                                                        let msg = format!("保存新捕获原文失败: {e}");
                                                        okm_core::logging::append_default_log(
                                                            "warn",
                                                            "ai-trans",
                                                            &format!("Realtime capture save failed for {project_id}: {msg}"),
                                                        );
                                                        capture_save_err = Some(msg);
                                                    }
                                                }
                                            }
                                            // If live gameplay actively encounters a previously deleted line
                                            // and re-captures it into the project, lift its lookahead tombstone
                                            // so live AI translation is not silently discarded on writeback.
                                            if capture_saved && !newly_captured.is_empty() {
                                                runtime.unmark_deleted_originals(
                                                    &project_id,
                                                    newly_captured.iter().map(|(o, _)| o.as_str()),
                                                );
                                            }
                                        }

                                        let capture_gen =
                                            runtime.current_project_generation(&project_id);
                                        let deleted_set =
                                            runtime.snapshot_deleted_originals(&project_id);
                                        if !newly_captured.is_empty() {
                                            let live_hits = queues.enqueue_live_captured(
                                                &proj,
                                                &newly_captured,
                                                mode,
                                                ai_paused || !capture_saved,
                                                capture_gen,
                                                |orig| runtime.current_entry_revision(&project_id, orig),
                                            );
                                            if !live_hits.is_empty() {
                                                has_live_instant_hit = true;
                                            }
                                            for (k, v) in live_hits {
                                                instant_hits.insert(k, v);
                                            }
                                        }

                                        if lookahead_replace || !lookahead_items.is_empty() {
                                            lookahead_items.retain(|(orig, _ctx, _d)| {
                                                !matcher.matches_for_project(orig, proj_is_jp)
                                                    && !(target_is_zh
                                                        && is_already_target_chinese(orig, proj_is_jp))
                                            });
                                            let la_hits = queues.enqueue_lookahead_items(
                                                &proj,
                                                &lookahead_items,
                                                lookahead_replace,
                                                mode,
                                                ai_paused,
                                                capture_gen,
                                                &deleted_set,
                                                |orig| runtime.current_entry_revision(&project_id, orig),
                                            );
                                            for (k, v) in la_hits {
                                                instant_hits.entry(k).or_insert(v);
                                            }
                                        }

                                        if preload_reset || !preload_items.is_empty() {
                                            preload_items.retain(|(orig, _ctx)| {
                                                !matcher.matches_for_project(orig, proj_is_jp)
                                                    && !(target_is_zh
                                                        && is_already_target_chinese(orig, proj_is_jp))
                                            });
                                            let pre_hits = queues.enqueue_preload_items(
                                                &proj,
                                                &preload_items,
                                                preload_reset,
                                                mode,
                                                ai_paused,
                                                capture_gen,
                                                &deleted_set,
                                                |orig| runtime.current_entry_revision(&project_id, orig),
                                            );
                                            for (k, v) in pre_hits {
                                                instant_hits.entry(k).or_insert(v);
                                            }
                                        }
                                        if !queues.pending_hard_preserve_writes.is_empty() {
                                            let writes = std::mem::take(
                                                &mut queues.pending_hard_preserve_writes,
                                            );
                                            let now_hp = now_unix_secs();
                                            let mut hp_added = 0usize;
                                            let mut hp_updated = 0usize;
                                            let mut hp_keys: Vec<String> = Vec::new();
                                            for (hp_orig, hp_ctx) in writes {
                                                if let Some(entry) = proj
                                                    .entries
                                                    .iter_mut()
                                                    .find(|e| e.original == hp_orig)
                                                {
                                                    if !entry.locked
                                                        && entry.translated.trim().is_empty()
                                                    {
                                                        entry.translated = hp_orig.clone();
                                                        entry.status = TranslationStatus::Machine;
                                                        entry.warning = None;
                                                        entry.updated_at = now_hp;
                                                        hp_updated += 1;
                                                        hp_keys.push(hp_orig);
                                                    }
                                                } else {
                                                    proj.entries.push(TranslationEntry {
                                                        original: hp_orig.clone(),
                                                        translated: hp_orig.clone(),
                                                        context: hp_ctx,
                                                        status: TranslationStatus::Machine,
                                                        locked: false,
                                                        warning: None,
                                                        updated_at: now_hp,
                                                    });
                                                    hp_added += 1;
                                                    hp_keys.push(hp_orig);
                                                }
                                            }
                                            if hp_added + hp_updated > 0 {
                                                proj.updated_at = now_hp;
                                                if save_project_atomic(&proj).is_ok() {
                                                    runtime.bump_entry_revisions(
                                                        &project_id,
                                                        hp_keys.iter().map(String::as_str),
                                                    );
                                                    runtime.emit_project_updated(
                                                        &app_handle,
                                                        &proj.project_id,
                                                        hp_added,
                                                        hp_updated,
                                                        proj.entries.len(),
                                                    );
                                                }
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        let msg = format!("读取翻译项目失败: {e}");
                                        okm_core::logging::append_default_log(
                                            "warn",
                                            "ai-trans",
                                            &format!("Realtime capture load failed for {project_id}: {msg}"),
                                        );
                                        capture_save_err = Some(msg);
                                    }
                                }
                            }
                            if !instant_hits.is_empty() {
                                if let Err(e) = sessions
                                    .call(
                                        &session_id,
                                        "translation.setEntries",
                                        json!({
                                            "entries": Value::Object(instant_hits),
                                            "replace": false,
                                            "silent": !has_live_instant_hit
                                        }),
                                        Duration::from_secs(5),
                                    )
                                    .await
                                {
                                    okm_core::logging::append_default_log(
                                        "warn",
                                        "ai-trans",
                                        &format!(
                                            "Realtime setEntries failed for {session_id}: {e}"
                                        ),
                                    );
                                }
                            }
                        }

                        match runtime
                            .update_poller_poll_status(
                                &session_id,
                                run_id,
                                PollMetricsUpdate {
                                    dict_size: latest_dict_size,
                                    hit_count: latest_hit_count,
                                    miss_count: latest_miss_count,
                                    captured_added: newly_captured.len(),
                                },
                                capture_save_err,
                            )
                            .await
                        {
                            Ok(Some(updated)) => {
                                let _ = app_handle.emit("okm:realtime-translation", updated);
                            }
                            Ok(None) => {}
                            Err(()) => break,
                        }
                    }
                }
            }

            join_set.abort_all();
            while join_set.join_next().await.is_some() {}
            if let Some(reason) = exit_reason {
                if !cancel_flag.load(Ordering::Relaxed) {
                    let stopped = {
                        let mut guard = runtime.realtime_sessions.lock().await;
                        if guard.get(&session_id).is_some_and(|h| h.run_id == run_id) {
                            let mut st = guard.remove(&session_id).unwrap().status;
                            st.mode = RealtimeMode::Off;
                            st.last_error = Some(reason);
                            Some(st)
                        } else {
                            None
                        }
                    };
                    if let Some(st) = stopped {
                        let _ = app_handle.emit("okm:realtime-translation", st);
                    }
                }
            }
            runtime.prune_session_lock_if_idle(&session_id, None).await;
        });

        Ok(initial_status)
    }
}

struct PushDictionaryError {
    message: String,
    active_may_have_changed: bool,
}

enum PrevDictRollback<'a> {
    NotNeeded,
    FromOff,
    Loaded(&'a HashMap<String, String>),
    LoadFailed(String),
}

struct ResyncFallbackMeta<'a> {
    project_id: &'a str,
    title: &'a str,
    provider_id: Option<&'a str>,
    provider_name: Option<&'a str>,
    extra_glossary_path: Option<&'a str>,
}

struct PollMetricsUpdate {
    dict_size: usize,
    hit_count: u64,
    miss_count: u64,
    captured_added: usize,
}

const REALTIME_MAX_DIALOGUE_ITEMS: usize = 4;
const REALTIME_MAX_UI_ITEMS: usize = 10;
const REALTIME_MAX_BATCH_CHARS: usize = 600;
const LOOKAHEAD_NEAR_DISTANCE: usize = 3;
const LOOKAHEAD_NEAR_MAX_ITEMS: usize = 3;
const LOOKAHEAD_FAR_MAX_BATCH_CHARS: usize = 1800;
const PRELOAD_MAX_BATCH_CHARS: usize = 2200;
const MAX_RECENT_DIALOGUE_CONTEXT: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RealtimeBatchKind {
    LiveDialogue,
    LiveUi,
    LookaheadNear,
    LookaheadFar,
    Preload,
}

impl RealtimeBatchKind {
    fn uses_previous_context(self) -> bool {
        !matches!(self, Self::LiveUi)
    }

    fn is_background(self) -> bool {
        matches!(self, Self::LookaheadNear | Self::LookaheadFar | Self::Preload)
    }
}

fn realtime_bg_batch_limits(max_concurrent: usize, provider_batch_size: usize) -> (usize, usize) {
    if max_concurrent <= 1 {
        (
            provider_batch_size.clamp(3, 5),
            provider_batch_size.clamp(3, 6),
        )
    } else {
        (
            provider_batch_size.clamp(6, 12),
            provider_batch_size.clamp(8, 15),
        )
    }
}

fn should_push_realtime_set_entries_silently(
    batch_kind: RealtimeBatchKind,
    caught_up_live: &HashSet<String>,
    delta: &Map<String, Value>,
) -> bool {
    batch_kind.is_background() && !caught_up_live.iter().any(|orig| delta.contains_key(orig))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct QueuedRealtimeItem {
    original: String,
    context: String,
    allow_insert_on_save: bool,
}

fn push_recent_dialogue_context(
    ring: &mut VecDeque<PreviousContextLine>,
    original: &str,
    translated: &str,
) {
    let orig_t = original.trim();
    let tr_t = translated.trim();
    if orig_t.is_empty() || tr_t.is_empty() {
        return;
    }
    if let Some(existing) = ring.iter_mut().find(|line| line.original == original) {
        existing.translated = translated.to_string();
        return;
    }
    if ring.len() >= MAX_RECENT_DIALOGUE_CONTEXT {
        ring.pop_front();
    }
    ring.push_back(PreviousContextLine {
        original: original.to_string(),
        translated: translated.to_string(),
    });
}

const LIVE_QUALITY_RETRY_COOLDOWNS: [Duration; 2] = [
    Duration::from_secs(3),
    Duration::from_secs(8),
];
const MAX_QUALITY_FAILURE_ENTRIES: usize = 2048;
const MAX_DELAYED_LIVE_RETRIES: usize = 2048;
const DELAYED_RETRY_LOAD_BACKOFF: Duration = Duration::from_secs(2);

#[derive(Debug, Default)]
struct DelayedRetryLoadBackoff {
    next_attempt_at: Option<std::time::Instant>,
    consecutive_errors: u32,
}

impl DelayedRetryLoadBackoff {
    fn allows(&self, now: std::time::Instant) -> bool {
        self.next_attempt_at.is_none_or(|until| now >= until)
    }

    fn record_error(&mut self, now: std::time::Instant) -> u32 {
        self.consecutive_errors = self.consecutive_errors.saturating_add(1);
        self.next_attempt_at = Some(now + DELAYED_RETRY_LOAD_BACKOFF);
        self.consecutive_errors
    }

    fn reset(&mut self) {
        self.next_attempt_at = None;
        self.consecutive_errors = 0;
    }
}

#[derive(Debug, Clone, Copy)]
struct QualityFailureState {
    rev_key: (u64, u64),
    bg_failed: bool,
    live_failures: u8,
    next_live_retry_at: Option<std::time::Instant>,
    live_paused: bool,
    last_updated_seq: u64,
}

#[derive(Debug, Clone)]
struct DelayedLiveRetry {
    item: QueuedRealtimeItem,
    rev_key: (u64, u64),
    ready_at: std::time::Instant,
    queued_seq: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum QualityRetryEvent {
    BgDroppedNoLiveRetry {
        orig: String,
    },
    LiveCatchupRequeued {
        orig: String,
    },
    LiveCooldown {
        orig: String,
        failures: u8,
        cooldown: Duration,
    },
    LivePaused {
        orig: String,
        failures: u8,
    },
}

#[derive(Debug, Default)]
struct RealtimeTranslationQueues {
    dispatched_in_flight: HashSet<String>,
    inflight_revs: HashMap<String, (u64, u64)>,
    live_waiting_inflight: HashSet<String>,
    pending_requeue_after_inflight: HashMap<String, (String, u64, u64)>,
    queued_revs: HashMap<String, (u64, u64)>,
    quality_failures: HashMap<String, QualityFailureState>,
    quality_failure_seq: u64,
    delayed_live_retries: HashMap<String, DelayedLiveRetry>,
    delayed_retry_seq: u64,
    pending_dialogue: Vec<QueuedRealtimeItem>,
    pending_ui: Vec<QueuedRealtimeItem>,
    pending_lookahead_near: Vec<QueuedRealtimeItem>,
    pending_lookahead_far: Vec<QueuedRealtimeItem>,
    pending_preload: Vec<QueuedRealtimeItem>,
    preserve_names: bool,
    custom_names: HashSet<String>,
    roster: Vec<String>,
    pending_hard_preserve_writes: Vec<(String, String)>,
}

impl RealtimeTranslationQueues {
    fn clear_all(&mut self) {
        self.dispatched_in_flight.clear();
        self.inflight_revs.clear();
        self.live_waiting_inflight.clear();
        self.pending_requeue_after_inflight.clear();
        self.queued_revs.clear();
        self.quality_failures.clear();
        self.delayed_live_retries.clear();
        self.pending_dialogue.clear();
        self.pending_ui.clear();
        self.pending_lookahead_near.clear();
        self.pending_lookahead_far.clear();
        self.pending_preload.clear();
    }

    fn clear_delayed_live_retries(&mut self) {
        self.delayed_live_retries.clear();
    }

    fn clear_quality_failure(&mut self, original: &str) {
        self.quality_failures.remove(original);
        self.delayed_live_retries.remove(original);
    }

    fn next_quality_failure_seq(&mut self) -> u64 {
        self.quality_failure_seq = self.quality_failure_seq.wrapping_add(1);
        self.quality_failure_seq
    }

    fn next_delayed_retry_seq(&mut self) -> u64 {
        self.delayed_retry_seq = self.delayed_retry_seq.wrapping_add(1);
        self.delayed_retry_seq
    }

    fn quality_failure_eviction_tier(&self, key: &str, state: &QualityFailureState) -> u8 {
        if self.delayed_live_retries.contains_key(key) {
            3
        } else if state.live_paused {
            2
        } else if state.live_failures > 0 {
            1
        } else {
            0
        }
    }

    fn evict_quality_failures_if_over_cap(&mut self, protected_key: Option<&str>) {
        while self.quality_failures.len() > MAX_QUALITY_FAILURE_ENTRIES {
            let Some(oldest_key) = self
                .quality_failures
                .iter()
                .filter(|(k, _)| protected_key != Some(k.as_str()))
                .min_by_key(|(k, state)| {
                    (
                        self.quality_failure_eviction_tier(k, state),
                        state.last_updated_seq,
                    )
                })
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.quality_failures.remove(&oldest_key);
            self.delayed_live_retries.remove(&oldest_key);
        }
    }

    fn evict_delayed_retries_if_over_cap(&mut self) {
        while self.delayed_live_retries.len() > MAX_DELAYED_LIVE_RETRIES {
            let Some(oldest_key) = self
                .delayed_live_retries
                .iter()
                .min_by_key(|(_, retry)| retry.queued_seq)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.delayed_live_retries.remove(&oldest_key);
        }
    }

    fn schedule_delayed_live_retry(
        &mut self,
        item: QueuedRealtimeItem,
        rev_key: (u64, u64),
        ready_at: std::time::Instant,
    ) {
        let queued_seq = self.next_delayed_retry_seq();
        self.delayed_live_retries.insert(
            item.original.clone(),
            DelayedLiveRetry {
                item,
                rev_key,
                ready_at,
                queued_seq,
            },
        );
        self.evict_delayed_retries_if_over_cap();
    }

    fn has_due_delayed_live_retry(&self, now: std::time::Instant) -> bool {
        self.delayed_live_retries
            .values()
            .any(|retry| retry.ready_at <= now)
    }

    #[allow(clippy::too_many_arguments)]
    fn promote_due_retries(
        &mut self,
        proj: &TranslationProject,
        mode: RealtimeMode,
        ai_paused: bool,
        current_gen: u64,
        deleted_originals: &HashSet<String>,
        mut get_current_rev: impl FnMut(&str) -> u64,
        now: std::time::Instant,
    ) -> Vec<String> {
        if mode != RealtimeMode::LocalPlusAi || ai_paused {
            self.delayed_live_retries.clear();
            return Vec::new();
        }
        let mut due_keys: Vec<(std::time::Instant, u64, String)> = self
            .delayed_live_retries
            .iter()
            .filter(|(_, retry)| retry.ready_at <= now)
            .map(|(orig, retry)| (retry.ready_at, retry.queued_seq, orig.clone()))
            .collect();
        if due_keys.is_empty() {
            return Vec::new();
        }
        due_keys.sort_by_key(|(ready_at, seq, _)| (*ready_at, *seq));

        let locked_set: HashSet<&str> = proj
            .entries
            .iter()
            .filter(|e| e.locked)
            .map(|e| e.original.as_str())
            .collect();
        let translated_set: HashSet<&str> = proj
            .entries
            .iter()
            .filter(|e| !e.translated.trim().is_empty())
            .map(|e| e.original.as_str())
            .collect();

        let mut promoted = Vec::new();
        for (_, _, orig) in due_keys {
            let Some(retry) = self.delayed_live_retries.remove(&orig) else {
                continue;
            };
            let cur_key = (current_gen, get_current_rev(&orig));
            if retry.rev_key != cur_key {
                if self
                    .quality_failures
                    .get(&orig)
                    .is_some_and(|state| state.rev_key == retry.rev_key)
                {
                    self.quality_failures.remove(&orig);
                }
                continue;
            }
            if deleted_originals.contains(&orig)
                || locked_set.contains(orig.as_str())
                || translated_set.contains(orig.as_str())
            {
                self.clear_quality_failure(&orig);
                continue;
            }
            if self.dispatched_in_flight.contains(&orig) {
                continue;
            }
            if let Some(state) = self.quality_failures.get(&orig).copied() {
                if state.rev_key == retry.rev_key {
                    if state.live_paused {
                        continue;
                    }
                    if let Some(until) = state.next_live_retry_at {
                        if now < until {
                            let mut rescheduled = retry;
                            rescheduled.ready_at = until;
                            self.delayed_live_retries.insert(orig, rescheduled);
                            continue;
                        }
                    }
                } else {
                    self.quality_failures.remove(&orig);
                }
            }
            if self.has_in_live(&orig) {
                if self.queued_revs.get(&orig).copied() == Some(retry.rev_key) {
                    continue;
                }
                Self::remove_from_vec(&mut self.pending_dialogue, &orig);
                Self::remove_from_vec(&mut self.pending_ui, &orig);
            }
            Self::remove_from_vec(&mut self.pending_lookahead_near, &orig);
            Self::remove_from_vec(&mut self.pending_lookahead_far, &orig);
            Self::remove_from_vec(&mut self.pending_preload, &orig);
            let want_dialogue = is_realtime_dialogue_priority(&orig, &retry.item.context);
            self.queued_revs.insert(orig.clone(), retry.rev_key);
            if want_dialogue {
                self.pending_dialogue.push(retry.item);
            } else {
                self.pending_ui.push(retry.item);
            }
            promoted.push(orig);
        }
        promoted
    }

    fn is_live_retry_suppressed(
        &mut self,
        original: &str,
        rev_key: (u64, u64),
        now: std::time::Instant,
    ) -> bool {
        let Some(state) = self.quality_failures.get(original).copied() else {
            return false;
        };
        if state.rev_key != rev_key {
            self.quality_failures.remove(original);
            self.delayed_live_retries.remove(original);
            return false;
        }
        state.live_paused || state.next_live_retry_at.is_some_and(|until| now < until)
    }

    fn is_bg_retry_suppressed(&mut self, original: &str, rev_key: (u64, u64)) -> bool {
        let Some(state) = self.quality_failures.get(original).copied() else {
            return false;
        };
        if state.rev_key != rev_key {
            self.quality_failures.remove(original);
            self.delayed_live_retries.remove(original);
            return false;
        }
        state.bg_failed || state.live_paused || state.live_failures > 0
    }

    fn record_bg_quality_failure(&mut self, original: &str, rev_key: (u64, u64)) {
        let seq = self.next_quality_failure_seq();
        let entry = self
            .quality_failures
            .entry(original.to_string())
            .or_insert(QualityFailureState {
                rev_key,
                bg_failed: false,
                live_failures: 0,
                next_live_retry_at: None,
                live_paused: false,
                last_updated_seq: seq,
            });
        if entry.rev_key != rev_key {
            *entry = QualityFailureState {
                rev_key,
                bg_failed: true,
                live_failures: 0,
                next_live_retry_at: None,
                live_paused: false,
                last_updated_seq: seq,
            };
            self.delayed_live_retries.remove(original);
        } else {
            entry.bg_failed = true;
            entry.last_updated_seq = seq;
        }
        self.evict_quality_failures_if_over_cap(None);
    }

    fn record_live_quality_failure(
        &mut self,
        original: &str,
        rev_key: (u64, u64),
        now: std::time::Instant,
    ) -> (u8, Option<Duration>, bool) {
        let seq = self.next_quality_failure_seq();
        let entry = self
            .quality_failures
            .entry(original.to_string())
            .or_insert(QualityFailureState {
                rev_key,
                bg_failed: false,
                live_failures: 0,
                next_live_retry_at: None,
                live_paused: false,
                last_updated_seq: seq,
            });
        if entry.rev_key != rev_key {
            *entry = QualityFailureState {
                rev_key,
                bg_failed: false,
                live_failures: 0,
                next_live_retry_at: None,
                live_paused: false,
                last_updated_seq: seq,
            };
            self.delayed_live_retries.remove(original);
        }
        entry.last_updated_seq = seq;
        entry.live_failures = entry.live_failures.saturating_add(1);
        let idx = entry.live_failures.saturating_sub(1) as usize;
        let result = if let Some(&cooldown) = LIVE_QUALITY_RETRY_COOLDOWNS.get(idx) {
            entry.next_live_retry_at = Some(now + cooldown);
            entry.live_paused = false;
            (entry.live_failures, Some(cooldown), false)
        } else {
            entry.next_live_retry_at = None;
            entry.live_paused = true;
            self.delayed_live_retries.remove(original);
            (entry.live_failures, None, true)
        };
        self.evict_quality_failures_if_over_cap(Some(original));
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn record_batch_outcome(
        &mut self,
        batch_kind: RealtimeBatchKind,
        batch: &[QueuedRealtimeItem],
        expected_revs: &HashMap<String, u64>,
        batch_gen: u64,
        current_gen: u64,
        saved_delta: &Map<String, Value>,
        quality_dropped: &HashSet<String>,
        caught_up_live: &HashSet<String>,
        mode: RealtimeMode,
        ai_paused: bool,
        mut get_current_rev: impl FnMut(&str) -> u64,
        now: std::time::Instant,
    ) -> Vec<QualityRetryEvent> {
        let mut events = Vec::new();
        for item in batch {
            let orig = &item.original;
            if saved_delta.contains_key(orig) {
                self.clear_quality_failure(orig);
                continue;
            }
            if !quality_dropped.contains(orig) {
                continue;
            }
            let exp_rev = expected_revs.get(orig).copied().unwrap_or(0);
            if current_gen != batch_gen || get_current_rev(orig) != exp_rev {
                continue;
            }
            let rev_key = (batch_gen, exp_rev);
            if batch_kind.is_background() {
                self.record_bg_quality_failure(orig, rev_key);
                Self::remove_from_vec(&mut self.pending_lookahead_near, orig);
                Self::remove_from_vec(&mut self.pending_lookahead_far, orig);
                Self::remove_from_vec(&mut self.pending_preload, orig);
                if self.queued_revs.get(orig).copied() == Some(rev_key)
                    && !self.has_in_live(orig)
                {
                    self.queued_revs.remove(orig);
                }
                if caught_up_live.contains(orig)
                    && mode == RealtimeMode::LocalPlusAi
                    && !ai_paused
                    && !self.dispatched_in_flight.contains(orig)
                    && !self.has_in_live(orig)
                    && !self.is_live_retry_suppressed(orig, rev_key, now)
                {
                    self.delayed_live_retries.remove(orig);
                    let requeued = QueuedRealtimeItem {
                        original: orig.clone(),
                        context: item.context.clone(),
                        allow_insert_on_save: false,
                    };
                    self.queued_revs.insert(orig.clone(), rev_key);
                    if is_realtime_dialogue_priority(orig, &item.context) {
                        self.pending_dialogue.push(requeued);
                    } else {
                        self.pending_ui.push(requeued);
                    }
                    events.push(QualityRetryEvent::LiveCatchupRequeued { orig: orig.clone() });
                } else {
                    events.push(QualityRetryEvent::BgDroppedNoLiveRetry { orig: orig.clone() });
                }
            } else {
                let (failures, cooldown, paused) =
                    self.record_live_quality_failure(orig, rev_key, now);
                if self.queued_revs.get(orig).copied() == Some(rev_key) {
                    Self::remove_from_vec(&mut self.pending_dialogue, orig);
                    Self::remove_from_vec(&mut self.pending_ui, orig);
                    Self::remove_from_vec(&mut self.pending_lookahead_near, orig);
                    Self::remove_from_vec(&mut self.pending_lookahead_far, orig);
                    Self::remove_from_vec(&mut self.pending_preload, orig);
                    self.queued_revs.remove(orig);
                }
                if paused {
                    self.delayed_live_retries.remove(orig);
                    events.push(QualityRetryEvent::LivePaused {
                        orig: orig.clone(),
                        failures,
                    });
                } else if let Some(cd) = cooldown {
                    if mode == RealtimeMode::LocalPlusAi && !ai_paused {
                        self.schedule_delayed_live_retry(
                            QueuedRealtimeItem {
                                original: orig.clone(),
                                context: item.context.clone(),
                                allow_insert_on_save: false,
                            },
                            rev_key,
                            now + cd,
                        );
                    } else {
                        self.delayed_live_retries.remove(orig);
                    }
                    events.push(QualityRetryEvent::LiveCooldown {
                        orig: orig.clone(),
                        failures,
                        cooldown: cd,
                    });
                }
            }
        }
        events
    }

    #[allow(clippy::too_many_arguments)]
    fn requeue_caught_up_on_error(
        &mut self,
        batch: &[QueuedRealtimeItem],
        expected_revs: &HashMap<String, u64>,
        batch_gen: u64,
        current_gen: u64,
        caught_up_live: &HashSet<String>,
        mode: RealtimeMode,
        ai_paused: bool,
        mut get_current_rev: impl FnMut(&str) -> u64,
        now: std::time::Instant,
    ) {
        if mode != RealtimeMode::LocalPlusAi || ai_paused || current_gen != batch_gen {
            return;
        }
        for item in batch {
            let orig = &item.original;
            if !caught_up_live.contains(orig) {
                continue;
            }
            let exp_rev = expected_revs.get(orig).copied().unwrap_or(0);
            if get_current_rev(orig) != exp_rev {
                continue;
            }
            let rev_key = (batch_gen, exp_rev);
            if self.dispatched_in_flight.contains(orig)
                || self.has_in_live(orig)
                || self.is_live_retry_suppressed(orig, rev_key, now)
            {
                continue;
            }
            Self::remove_from_vec(&mut self.pending_lookahead_near, orig);
            Self::remove_from_vec(&mut self.pending_lookahead_far, orig);
            Self::remove_from_vec(&mut self.pending_preload, orig);
            self.delayed_live_retries.remove(orig);
            let requeued = QueuedRealtimeItem {
                original: orig.clone(),
                context: item.context.clone(),
                allow_insert_on_save: false,
            };
            self.queued_revs.insert(orig.clone(), rev_key);
            if is_realtime_dialogue_priority(orig, &item.context) {
                self.pending_dialogue.push(requeued);
            } else {
                self.pending_ui.push(requeued);
            }
        }
    }

    fn clear_unsent_lookahead(&mut self) {
        for item in self.pending_lookahead_near.drain(..) {
            self.queued_revs.remove(&item.original);
        }
        for item in self.pending_lookahead_far.drain(..) {
            self.queued_revs.remove(&item.original);
        }
    }

    fn clear_unsent_preload(&mut self) {
        for item in self.pending_preload.drain(..) {
            self.queued_revs.remove(&item.original);
        }
    }

    fn finish_dispatched(&mut self, batch: &[QueuedRealtimeItem]) -> HashSet<String> {
        let mut caught_up_live = HashSet::new();
        for item in batch {
            self.dispatched_in_flight.remove(&item.original);
            self.inflight_revs.remove(&item.original);
            if self.live_waiting_inflight.remove(&item.original) {
                caught_up_live.insert(item.original.clone());
            }
            if item.original.contains('\n') {
                for ln in item.original.lines() {
                    if self.live_waiting_inflight.remove(ln) {
                        caught_up_live.insert(ln.to_string());
                    }
                }
            }
            if let Some((ctx, cap_gen, rev)) =
                self.pending_requeue_after_inflight.remove(&item.original)
            {
                if !self.dispatched_in_flight.contains(&item.original)
                    && !self.has_in_live(&item.original)
                {
                    Self::remove_from_vec(&mut self.pending_lookahead_near, &item.original);
                    Self::remove_from_vec(&mut self.pending_lookahead_far, &item.original);
                    Self::remove_from_vec(&mut self.pending_preload, &item.original);
                    let requeued = QueuedRealtimeItem {
                        original: item.original.clone(),
                        context: ctx.clone(),
                        allow_insert_on_save: false,
                    };
                    self.queued_revs
                        .insert(item.original.clone(), (cap_gen, rev));
                    if is_realtime_dialogue_priority(&item.original, &ctx) {
                        self.pending_dialogue.push(requeued);
                    } else {
                        self.pending_ui.push(requeued);
                    }
                }
            }
        }
        caught_up_live
    }

    fn remove_from_vec(vec: &mut Vec<QueuedRealtimeItem>, original: &str) -> bool {
        if let Some(pos) = vec.iter().position(|it| it.original == original) {
            vec.remove(pos);
            true
        } else {
            false
        }
    }

    fn purge_unsent(&mut self, original: &str) {
        Self::remove_from_vec(&mut self.pending_dialogue, original);
        Self::remove_from_vec(&mut self.pending_ui, original);
        Self::remove_from_vec(&mut self.pending_lookahead_near, original);
        Self::remove_from_vec(&mut self.pending_lookahead_far, original);
        Self::remove_from_vec(&mut self.pending_preload, original);
        self.queued_revs.remove(original);
        self.pending_requeue_after_inflight.remove(original);
        self.delayed_live_retries.remove(original);
    }

    fn has_in_live(&self, original: &str) -> bool {
        self.pending_dialogue.iter().any(|it| it.original == original)
            || self.pending_ui.iter().any(|it| it.original == original)
    }

    #[cfg(test)]
    fn has_in_any_pending(&self, original: &str) -> bool {
        self.has_in_live(original)
            || self.pending_lookahead_near.iter().any(|it| it.original == original)
            || self.pending_lookahead_far.iter().any(|it| it.original == original)
            || self.pending_preload.iter().any(|it| it.original == original)
    }

    #[allow(clippy::too_many_arguments)]
    fn enqueue_live_captured(
        &mut self,
        proj: &TranslationProject,
        newly_captured: &[(String, String)],
        mode: RealtimeMode,
        ai_paused: bool,
        capture_gen: u64,
        get_current_rev: impl FnMut(&str) -> u64,
    ) -> Map<String, Value> {
        self.enqueue_live_captured_at(
            proj,
            newly_captured,
            mode,
            ai_paused,
            capture_gen,
            get_current_rev,
            std::time::Instant::now(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn enqueue_live_captured_at(
        &mut self,
        proj: &TranslationProject,
        newly_captured: &[(String, String)],
        mode: RealtimeMode,
        ai_paused: bool,
        capture_gen: u64,
        mut get_current_rev: impl FnMut(&str) -> u64,
        now: std::time::Instant,
    ) -> Map<String, Value> {
        let mut instant_hits = Map::new();
        let locked_set: HashSet<&str> = proj
            .entries
            .iter()
            .filter(|e| e.locked)
            .map(|e| e.original.as_str())
            .collect();
        let translated_map: HashMap<&str, &str> = proj
            .entries
            .iter()
            .filter(|e| !e.translated.trim().is_empty())
            .map(|e| (e.original.as_str(), e.translated.as_str()))
            .collect();
        let multiline_sublines: HashSet<&str> = newly_captured
            .iter()
            .filter(|(orig, _)| orig.contains('\n'))
            .flat_map(|(orig, _)| orig.lines())
            .collect();

        for (orig, ctx) in newly_captured {
            if !is_translatable_text(orig) {
                continue;
            }
            if let Some(&existing_tr) = translated_map.get(orig.as_str()) {
                self.purge_unsent(orig);
                self.clear_quality_failure(orig);
                instant_hits.insert(orig.clone(), Value::String(existing_tr.to_string()));
            } else if locked_set.contains(orig.as_str()) {
                self.purge_unsent(orig);
                self.clear_quality_failure(orig);
                continue;
            } else if okm_core::ai_client::is_standalone_speaker_context(ctx)
                && proj
                    .term_glossary
                    .get(orig)
                    .is_some_and(|g| !g.trim().is_empty())
            {
                self.purge_unsent(orig);
                self.clear_quality_failure(orig);
                if let Some(gloss_tr) = proj.term_glossary.get(orig) {
                    instant_hits.insert(orig.clone(), Value::String(gloss_tr.clone()));
                }
            } else if should_hard_preserve_standalone_name_with_roster(
                orig,
                ctx,
                &proj.term_glossary,
                &self.custom_names,
                &self.roster,
                self.preserve_names,
            ) {
                self.purge_unsent(orig);
                self.clear_quality_failure(orig);
                instant_hits.insert(orig.clone(), Value::String(orig.clone()));
                self.pending_hard_preserve_writes
                    .push((orig.clone(), ctx.clone()));
                continue;
            } else if self.dispatched_in_flight.contains(orig) {
                self.delayed_live_retries.remove(orig);
                let cur_key = (capture_gen, get_current_rev(orig));
                if self.inflight_revs.get(orig).copied() != Some(cur_key) {
                    // The in-flight request belongs to an older generation/revision whose result
                    // will be rejected; remember the fresh capture so it re-queues once it ends.
                    if mode == RealtimeMode::LocalPlusAi && !ai_paused {
                        self.pending_requeue_after_inflight
                            .insert(orig.clone(), (ctx.clone(), cur_key.0, cur_key.1));
                    } else {
                        self.pending_requeue_after_inflight.remove(orig);
                    }
                } else {
                    // Live gameplay caught up to the same revision currently in-flight.
                    // Record it so that when the batch returns, setEntries refreshes live UI.
                    self.pending_requeue_after_inflight.remove(orig);
                    self.live_waiting_inflight.insert(orig.clone());
                }
                continue;
            } else {
                if !orig.contains('\n')
                    && self
                        .dispatched_in_flight
                        .iter()
                        .any(|inf| inf.contains('\n') && inf.lines().any(|ln| ln == orig))
                {
                    // Live gameplay captured a subline of an in-flight multiline lookahead/preload block
                    // (e.g. MV/MZ or RGSS Game_Message#add). Wake that batch's setEntries (silent=false)
                    // if its split delta produces this subline, while still allowing fallback queueing
                    // below in case the multiline AI output has a mismatched line count.
                    self.live_waiting_inflight.insert(orig.clone());
                }
                if mode == RealtimeMode::LocalPlusAi && !ai_paused {
                    if !orig.contains('\n') && multiline_sublines.contains(orig.as_str()) {
                        continue;
                    }
                    let cur_key = (capture_gen, get_current_rev(orig));
                    if self.is_live_retry_suppressed(orig, cur_key, now) {
                        continue;
                    }
                    self.delayed_live_retries.remove(orig);
                    // Promote out of any lower-priority lookahead/preload queue immediately.
                    Self::remove_from_vec(&mut self.pending_lookahead_near, orig);
                    Self::remove_from_vec(&mut self.pending_lookahead_far, orig);
                    Self::remove_from_vec(&mut self.pending_preload, orig);
                    let want_dialogue = is_realtime_dialogue_priority(orig, ctx);
                    if self.has_in_live(orig) {
                        let in_dialogue =
                            self.pending_dialogue.iter().any(|it| it.original == *orig);
                        let stale_rev = self.queued_revs.get(orig).copied() != Some(cur_key);
                        let tier_upgrade = want_dialogue && !in_dialogue;
                        if !stale_rev && !tier_upgrade {
                            continue;
                        }
                        Self::remove_from_vec(&mut self.pending_dialogue, orig);
                        Self::remove_from_vec(&mut self.pending_ui, orig);
                    }
                    let item = QueuedRealtimeItem {
                        original: orig.clone(),
                        context: ctx.clone(),
                        allow_insert_on_save: false,
                    };
                    self.queued_revs.insert(orig.clone(), cur_key);
                    if want_dialogue {
                        self.pending_dialogue.push(item);
                    } else {
                        self.pending_ui.push(item);
                    }
                }
            }
        }
        instant_hits
    }

    #[allow(clippy::too_many_arguments)]
    fn enqueue_lookahead_items(
        &mut self,
        proj: &TranslationProject,
        items: &[(String, String, usize)],
        replace_unsent: bool,
        mode: RealtimeMode,
        ai_paused: bool,
        capture_gen: u64,
        deleted_originals: &HashSet<String>,
        mut get_current_rev: impl FnMut(&str) -> u64,
    ) -> Map<String, Value> {
        if replace_unsent {
            self.clear_unsent_lookahead();
        }
        let mut instant_hits = Map::new();
        let existing_set: HashSet<&str> = proj.entries.iter().map(|e| e.original.as_str()).collect();
        let locked_set: HashSet<&str> = proj
            .entries
            .iter()
            .filter(|e| e.locked)
            .map(|e| e.original.as_str())
            .collect();
        let translated_map: HashMap<&str, &str> = proj
            .entries
            .iter()
            .filter(|e| !e.translated.trim().is_empty())
            .map(|e| (e.original.as_str(), e.translated.as_str()))
            .collect();

        for (orig, ctx, distance) in items {
            if !is_translatable_text(orig) {
                continue;
            }
            if let Some(&existing_tr) = translated_map.get(orig.as_str()) {
                self.purge_unsent(orig);
                self.clear_quality_failure(orig);
                instant_hits.insert(orig.clone(), Value::String(existing_tr.to_string()));
                continue;
            }
            if locked_set.contains(orig.as_str()) || deleted_originals.contains(orig) {
                self.purge_unsent(orig);
                self.clear_quality_failure(orig);
                continue;
            }
            if okm_core::ai_client::is_standalone_speaker_context(ctx)
                && proj
                    .term_glossary
                    .get(orig)
                    .is_some_and(|g| !g.trim().is_empty())
            {
                self.purge_unsent(orig);
                self.clear_quality_failure(orig);
                if let Some(gloss_tr) = proj.term_glossary.get(orig) {
                    instant_hits.insert(orig.clone(), Value::String(gloss_tr.clone()));
                }
                continue;
            }
            if should_hard_preserve_standalone_name_with_roster(
                orig,
                ctx,
                &proj.term_glossary,
                &self.custom_names,
                &self.roster,
                self.preserve_names,
            ) {
                self.purge_unsent(orig);
                self.clear_quality_failure(orig);
                instant_hits.insert(orig.clone(), Value::String(orig.clone()));
                self.pending_hard_preserve_writes
                    .push((orig.clone(), ctx.clone()));
                continue;
            }
            if mode != RealtimeMode::LocalPlusAi || ai_paused {
                continue;
            }
            if self.dispatched_in_flight.contains(orig) {
                continue;
            }
            let cur_key = (capture_gen, get_current_rev(orig));
            if self.is_bg_retry_suppressed(orig, cur_key) {
                continue;
            }
            if self.has_in_live(orig) {
                if self.queued_revs.get(orig).copied() == Some(cur_key) {
                    continue;
                }
                // Stale live item must not block a fresh lookahead entry.
                Self::remove_from_vec(&mut self.pending_dialogue, orig);
                Self::remove_from_vec(&mut self.pending_ui, orig);
                self.queued_revs.remove(orig);
            }
            let is_near = *distance <= LOOKAHEAD_NEAR_DISTANCE;
            let allow_insert = !existing_set.contains(orig.as_str());
            let existing_opt = if is_near {
                self.pending_lookahead_near
                    .iter_mut()
                    .find(|it| it.original == *orig)
            } else {
                self.pending_lookahead_near
                    .iter_mut()
                    .find(|it| it.original == *orig)
                    .or_else(|| {
                        self.pending_lookahead_far
                            .iter_mut()
                            .find(|it| it.original == *orig)
                    })
            };
            if let Some(existing) = existing_opt {
                if self.queued_revs.get(orig).copied() != Some(cur_key)
                    || existing.allow_insert_on_save != allow_insert
                    || existing.context != *ctx
                {
                    existing.context = ctx.clone();
                    existing.allow_insert_on_save = allow_insert;
                    self.queued_revs.insert(orig.clone(), cur_key);
                }
                continue;
            }
            if is_near {
                Self::remove_from_vec(&mut self.pending_lookahead_far, orig);
                Self::remove_from_vec(&mut self.pending_preload, orig);
            } else {
                Self::remove_from_vec(&mut self.pending_preload, orig);
            }
            let item = QueuedRealtimeItem {
                original: orig.clone(),
                context: ctx.clone(),
                allow_insert_on_save: allow_insert,
            };
            self.queued_revs.insert(orig.clone(), cur_key);
            if is_near {
                self.pending_lookahead_near.push(item);
            } else {
                self.pending_lookahead_far.push(item);
            }
        }
        instant_hits
    }

    #[allow(clippy::too_many_arguments)]
    fn enqueue_preload_items(
        &mut self,
        proj: &TranslationProject,
        items: &[(String, String)],
        reset_unsent: bool,
        mode: RealtimeMode,
        ai_paused: bool,
        capture_gen: u64,
        deleted_originals: &HashSet<String>,
        mut get_current_rev: impl FnMut(&str) -> u64,
    ) -> Map<String, Value> {
        if reset_unsent {
            self.clear_unsent_preload();
        }
        let mut instant_hits = Map::new();
        let existing_set: HashSet<&str> = proj.entries.iter().map(|e| e.original.as_str()).collect();
        let locked_set: HashSet<&str> = proj
            .entries
            .iter()
            .filter(|e| e.locked)
            .map(|e| e.original.as_str())
            .collect();
        let translated_map: HashMap<&str, &str> = proj
            .entries
            .iter()
            .filter(|e| !e.translated.trim().is_empty())
            .map(|e| (e.original.as_str(), e.translated.as_str()))
            .collect();

        for (orig, ctx) in items {
            if !is_translatable_text(orig) {
                continue;
            }
            if let Some(&existing_tr) = translated_map.get(orig.as_str()) {
                self.purge_unsent(orig);
                self.clear_quality_failure(orig);
                instant_hits.insert(orig.clone(), Value::String(existing_tr.to_string()));
                continue;
            }
            if locked_set.contains(orig.as_str()) || deleted_originals.contains(orig) {
                self.purge_unsent(orig);
                self.clear_quality_failure(orig);
                continue;
            }
            if okm_core::ai_client::is_standalone_speaker_context(ctx)
                && proj
                    .term_glossary
                    .get(orig)
                    .is_some_and(|g| !g.trim().is_empty())
            {
                self.purge_unsent(orig);
                self.clear_quality_failure(orig);
                if let Some(gloss_tr) = proj.term_glossary.get(orig) {
                    instant_hits.insert(orig.clone(), Value::String(gloss_tr.clone()));
                }
                continue;
            }
            if should_hard_preserve_standalone_name_with_roster(
                orig,
                ctx,
                &proj.term_glossary,
                &self.custom_names,
                &self.roster,
                self.preserve_names,
            ) {
                self.purge_unsent(orig);
                self.clear_quality_failure(orig);
                instant_hits.insert(orig.clone(), Value::String(orig.clone()));
                self.pending_hard_preserve_writes
                    .push((orig.clone(), ctx.clone()));
                continue;
            }
            if mode != RealtimeMode::LocalPlusAi || ai_paused {
                continue;
            }
            if self.dispatched_in_flight.contains(orig) {
                continue;
            }
            let cur_key = (capture_gen, get_current_rev(orig));
            if self.is_bg_retry_suppressed(orig, cur_key) {
                continue;
            }
            if self.has_in_live(orig) {
                if self.queued_revs.get(orig).copied() == Some(cur_key) {
                    continue;
                }
                Self::remove_from_vec(&mut self.pending_dialogue, orig);
                Self::remove_from_vec(&mut self.pending_ui, orig);
                self.queued_revs.remove(orig);
            }
            let allow_insert = !existing_set.contains(orig.as_str());
            if let Some(existing) = self
                .pending_lookahead_near
                .iter_mut()
                .find(|it| it.original == *orig)
                .or_else(|| {
                    self.pending_lookahead_far
                        .iter_mut()
                        .find(|it| it.original == *orig)
                })
                .or_else(|| self.pending_preload.iter_mut().find(|it| it.original == *orig))
            {
                if self.queued_revs.get(orig).copied() != Some(cur_key)
                    || existing.allow_insert_on_save != allow_insert
                    || existing.context != *ctx
                {
                    existing.context = ctx.clone();
                    existing.allow_insert_on_save = allow_insert;
                    self.queued_revs.insert(orig.clone(), cur_key);
                }
                continue;
            }
            let item = QueuedRealtimeItem {
                original: orig.clone(),
                context: ctx.clone(),
                allow_insert_on_save: allow_insert,
            };
            self.queued_revs.insert(orig.clone(), cur_key);
            self.pending_preload.push(item);
        }
        instant_hits
    }

    fn drain_fifo(
        queue: &mut Vec<QueuedRealtimeItem>,
        max_items: usize,
        max_chars: usize,
    ) -> Vec<QueuedRealtimeItem> {
        let mut count = 0usize;
        let mut chars = 0usize;
        for item in queue.iter() {
            let len = item.original.chars().count();
            if count > 0 && (count >= max_items || chars + len > max_chars) {
                break;
            }
            count += 1;
            chars += len;
        }
        queue.drain(..count).collect()
    }

    fn pop_next_batch(
        &mut self,
        ui_ready: bool,
        bg_slot_available: bool,
        far_max_items: usize,
        preload_max_items: usize,
    ) -> Option<(RealtimeBatchKind, Vec<QueuedRealtimeItem>)> {
        if !self.pending_dialogue.is_empty() {
            let mut count = 0usize;
            let mut chars = 0usize;
            for item in self.pending_dialogue.iter().rev() {
                let len = item.original.chars().count();
                if count > 0
                    && (count >= REALTIME_MAX_DIALOGUE_ITEMS || chars + len > REALTIME_MAX_BATCH_CHARS)
                {
                    break;
                }
                count += 1;
                chars += len;
            }
            let start = self.pending_dialogue.len() - count;
            return Some((
                RealtimeBatchKind::LiveDialogue,
                self.pending_dialogue.drain(start..).collect(),
            ));
        }
        if ui_ready && !self.pending_ui.is_empty() {
            return Some((
                RealtimeBatchKind::LiveUi,
                Self::drain_fifo(
                    &mut self.pending_ui,
                    REALTIME_MAX_UI_ITEMS,
                    REALTIME_MAX_BATCH_CHARS,
                ),
            ));
        }
        if bg_slot_available && !self.pending_lookahead_near.is_empty() {
            return Some((
                RealtimeBatchKind::LookaheadNear,
                Self::drain_fifo(
                    &mut self.pending_lookahead_near,
                    LOOKAHEAD_NEAR_MAX_ITEMS,
                    REALTIME_MAX_BATCH_CHARS,
                ),
            ));
        }
        if bg_slot_available && !self.pending_lookahead_far.is_empty() {
            return Some((
                RealtimeBatchKind::LookaheadFar,
                Self::drain_fifo(
                    &mut self.pending_lookahead_far,
                    far_max_items.max(1),
                    LOOKAHEAD_FAR_MAX_BATCH_CHARS,
                ),
            ));
        }
        if bg_slot_available && !self.pending_preload.is_empty() {
            return Some((
                RealtimeBatchKind::Preload,
                Self::drain_fifo(
                    &mut self.pending_preload,
                    preload_max_items.max(1),
                    PRELOAD_MAX_BATCH_CHARS,
                ),
            ));
        }
        None
    }

    fn validate_for_dispatch(
        &mut self,
        raw_items: Vec<QueuedRealtimeItem>,
        current_gen: u64,
        deleted_originals: &HashSet<String>,
        mut get_current_rev: impl FnMut(&str) -> u64,
    ) -> (Vec<QueuedRealtimeItem>, HashMap<String, u64>) {
        let mut valid = Vec::with_capacity(raw_items.len());
        let mut expected_revs = HashMap::with_capacity(raw_items.len());
        for item in raw_items {
            let cur_rev = get_current_rev(&item.original);
            let Some((expected_gen, expected_rev)) = self.queued_revs.remove(&item.original) else {
                continue;
            };
            if current_gen != expected_gen || cur_rev != expected_rev {
                continue;
            }
            if item.allow_insert_on_save && deleted_originals.contains(&item.original) {
                continue;
            }
            if !self.dispatched_in_flight.insert(item.original.clone()) {
                continue;
            }
            self.inflight_revs
                .insert(item.original.clone(), (expected_gen, expected_rev));
            expected_revs.insert(item.original.clone(), expected_rev);
            valid.push(item);
        }
        (valid, expected_revs)
    }
}

pub fn resolve_project_langs(
    proj: &TranslationProject,
    default_src: &str,
    default_tgt: &str,
) -> (String, String) {
    let src = if !proj.source_lang.trim().is_empty() {
        proj.source_lang.trim().to_string()
    } else if !default_src.trim().is_empty() {
        default_src.trim().to_string()
    } else {
        "auto".to_string()
    };
    let tgt = if !proj.target_lang.trim().is_empty() {
        proj.target_lang.trim().to_string()
    } else if !default_tgt.trim().is_empty() {
        default_tgt.trim().to_string()
    } else {
        "zh-CN".to_string()
    };
    (src, tgt)
}

struct ResolvedAiRuntimeConfig {
    provider: AiProviderConfig,
    api_key: String,
    system_prompt: String,
    source_lang: String,
    target_lang: String,
    preserve_character_names: bool,
    prompt_preset: String,
}

#[derive(Debug, Clone)]
struct EntryWriteGuard {
    expected_translated: String,
    expected_status: TranslationStatus,
    expected_context: String,
    expected_revision: u64,
    require_empty: bool,
}

#[allow(clippy::too_many_arguments)]
fn apply_single_entry_guarded(
    proj: &mut TranslationProject,
    original: &str,
    translated: String,
    warning: Option<String>,
    now: u64,
    existed_before: bool,
    guard: Option<&EntryWriteGuard>,
    expected_target_lang: &str,
    current_target_lang: &str,
) -> Result<TranslationEntry, String> {
    if !expected_target_lang.is_empty() && expected_target_lang != current_target_lang {
        return Err("目标语言已变更，本次 AI 翻译结果已放弃".to_string());
    }
    if let Some(reason) = check_critical_control_code_corruption(original, &translated) {
        return Err(format!("AI 译文损坏了关键控制符，已拒绝写回（{reason}）"));
    }
    let ctx_for_check = guard
        .map(|g| g.expected_context.as_str())
        .or_else(|| {
            proj.entries
                .iter()
                .find(|e| e.original == original)
                .map(|e| e.context.as_str())
        })
        .unwrap_or("");
    if let Some(reason) =
        check_renpy_markup_safety(original, &translated, is_renpy_context(ctx_for_check))
    {
        return Err(format!("AI 译文损坏了变量或文本标签，已拒绝写回（{reason}）"));
    }
    if let Some(entry) = proj.entries.iter_mut().find(|e| e.original == original) {
        if entry.locked {
            return Err("该条目已锁定，请先解锁后再使用 AI 翻译".to_string());
        }
        if let Some(g) = guard {
            let matches = entry.translated == g.expected_translated
                && entry.status == g.expected_status
                && entry.context == g.expected_context;
            if !matches {
                return Err("该条目在翻译期间已被修改或导入，已保留最新译文".to_string());
            }
        } else if !entry.translated.trim().is_empty()
            || entry.status != TranslationStatus::Untranslated
        {
            return Err("该条目在翻译期间已被修改或导入，已保留最新译文".to_string());
        }
        entry.translated = translated;
        entry.status = TranslationStatus::Machine;
        entry.warning = warning;
        entry.updated_at = now;
        Ok(entry.clone())
    } else if existed_before {
        Err("该条目在翻译期间已被删除，本次结果已跳过".to_string())
    } else {
        let entry = TranslationEntry {
            original: original.to_string(),
            translated,
            context: String::new(),
            status: TranslationStatus::Machine,
            locked: false,
            warning,
            updated_at: now,
        };
        proj.entries.push(entry.clone());
        Ok(entry)
    }
}

#[cfg(test)]
fn apply_batch_chunk_and_save_in(
    base_dir: &std::path::Path,
    project_id: &str,
    title: &str,
    chunk_vec: &[BatchTranslateItem],
    out: &BatchTranslateOutput,
) -> Result<(usize, usize, usize, Map<String, Value>, usize), String> {
    apply_batch_chunk_guarded_in(base_dir, project_id, title, chunk_vec, out, None, None)
}

#[cfg(test)]
fn apply_batch_chunk_guarded_in(
    base_dir: &std::path::Path,
    project_id: &str,
    title: &str,
    chunk_vec: &[BatchTranslateItem],
    out: &BatchTranslateOutput,
    guards: Option<&HashMap<usize, EntryWriteGuard>>,
    expected_target_lang: Option<(&str, &str, &str)>,
) -> Result<(usize, usize, usize, Map<String, Value>, usize), String> {
    apply_batch_chunk_guarded_with_revs_in(
        base_dir,
        project_id,
        title,
        chunk_vec,
        out,
        guards,
        expected_target_lang,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn apply_batch_chunk_guarded_with_revs_in(
    base_dir: &std::path::Path,
    project_id: &str,
    title: &str,
    chunk_vec: &[BatchTranslateItem],
    out: &BatchTranslateOutput,
    guards: Option<&HashMap<usize, EntryWriteGuard>>,
    expected_target_lang: Option<(&str, &str, &str)>,
    current_revs: Option<&HashMap<String, u64>>,
) -> Result<(usize, usize, usize, Map<String, Value>, usize), String> {
    let mut proj =
        load_or_create_project_in(base_dir, project_id, title).map_err(|e| format!("读取翻译项目失败: {e}"))?;
    if let Some((exp_tgt, def_src, def_tgt)) = expected_target_lang {
        let (_, cur_tgt) = resolve_project_langs(&proj, def_src, def_tgt);
        if cur_tgt != exp_tgt {
            let skipped_all = chunk_vec
                .iter()
                .filter(|item| out.translations.contains_key(&item.index))
                .count();
            let fail_all = chunk_vec.len().saturating_sub(skipped_all);
            return Ok((0, fail_all, skipped_all, Map::new(), proj.entries.len()));
        }
    }
    let now = now_unix_secs();
    let index_map: HashMap<String, usize> = proj
        .entries
        .iter()
        .enumerate()
        .map(|(i, e)| (e.original.clone(), i))
        .collect();
    let mut staged_delta = Map::new();
    let mut staged_ok = 0usize;
    let mut fail_count = 0usize;
    let mut skipped_count = 0usize;
    for item in chunk_vec {
        if let Some(tr) = out.translations.get(&item.index) {
            if check_critical_control_code_corruption(&item.original, tr).is_some()
                || check_renpy_markup_safety(
                    &item.original,
                    tr,
                    is_renpy_context(&item.context),
                )
                .is_some()
            {
                fail_count += 1;
                continue;
            }
            match index_map.get(&item.original) {
                Some(&ei) if !proj.entries[ei].locked => {
                    let entry = &mut proj.entries[ei];
                    let rev_ok = match (guards.and_then(|gs| gs.get(&item.index)), current_revs) {
                        (Some(g), Some(revs)) => {
                            revs.get(&item.original).copied().unwrap_or(0) == g.expected_revision
                        }
                        _ => true,
                    };
                    let allowed = rev_ok
                        && match guards.and_then(|gs| gs.get(&item.index)) {
                            Some(g) if g.require_empty => {
                                entry.translated.trim().is_empty()
                                    && entry.status == TranslationStatus::Untranslated
                            }
                            Some(g) => {
                                entry.translated == g.expected_translated
                                    && entry.status == g.expected_status
                                    && entry.context == g.expected_context
                            }
                            None => {
                                entry.translated.trim().is_empty()
                                    && entry.status == TranslationStatus::Untranslated
                            }
                        };
                    if !allowed {
                        // Entry was edited, imported, or changed state while the batch request was in flight.
                        skipped_count += 1;
                        continue;
                    }
                    entry.translated = tr.clone();
                    entry.status = TranslationStatus::Machine;
                    entry.warning = out.warnings.get(&item.index).cloned();
                    entry.updated_at = now;
                    staged_delta.insert(entry.original.clone(), Value::String(tr.clone()));
                    staged_ok += 1;
                }
                _ => {
                    // Entry was locked or deleted while the batch request was in flight.
                    skipped_count += 1;
                }
            }
        } else {
            fail_count += 1;
        }
    }
    if staged_ok > 0 {
        proj.updated_at = now;
        save_project_atomic_in(base_dir, &proj)
            .map_err(|e| format!("保存翻译项目失败: {e}"))?;
    }
    Ok((staged_ok, fail_count, skipped_count, staged_delta, proj.entries.len()))
}

#[cfg(test)]
fn classify_realtime_captured(
    proj: &TranslationProject,
    newly_captured: &[(String, String)],
    mode: RealtimeMode,
    ai_paused: bool,
    in_flight: &mut HashSet<String>,
    pending_dialogue: &mut Vec<(String, String)>,
    pending_ui: &mut Vec<(String, String)>,
) -> Map<String, Value> {
    let mut instant_hits = Map::new();
    let locked_set: HashSet<String> = proj
        .entries
        .iter()
        .filter(|e| e.locked)
        .map(|e| e.original.clone())
        .collect();
    let translated_map: HashMap<String, String> = proj
        .entries
        .iter()
        .filter(|e| !e.translated.trim().is_empty())
        .map(|e| (e.original.clone(), e.translated.clone()))
        .collect();
    let multiline_sublines: HashSet<String> = newly_captured
        .iter()
        .filter(|(orig, _)| orig.contains('\n'))
        .flat_map(|(orig, _)| orig.lines().map(|l| l.to_string()))
        .collect();

    for (orig, ctx) in newly_captured {
        if !is_translatable_text(orig) {
            continue;
        }
        if let Some(existing_tr) = translated_map.get(orig) {
            instant_hits.insert(orig.clone(), Value::String(existing_tr.clone()));
        } else if locked_set.contains(orig) {
            // Locked empty entries must never be queued for AI translation or overwritten.
            continue;
        } else if okm_core::ai_client::is_standalone_speaker_context(ctx)
            && proj
                .term_glossary
                .get(orig)
                .is_some_and(|g| !g.trim().is_empty())
        {
            if let Some(gloss_tr) = proj.term_glossary.get(orig) {
                instant_hits.insert(orig.clone(), Value::String(gloss_tr.clone()));
            }
        } else if mode == RealtimeMode::LocalPlusAi && !ai_paused {
            if !orig.contains('\n') && multiline_sublines.contains(orig) {
                continue;
            }
            if in_flight.insert(orig.clone()) {
                if is_realtime_dialogue_priority(orig, ctx) {
                    pending_dialogue.push((orig.clone(), ctx.clone()));
                } else {
                    pending_ui.push((orig.clone(), ctx.clone()));
                }
            }
        }
    }
    instant_hits
}

#[cfg(test)]
fn apply_realtime_batch_and_save_in(
    base_dir: &std::path::Path,
    project_id: &str,
    title: &str,
    batch_pairs: &[(String, String)],
    out: &BatchTranslateOutput,
) -> Result<(usize, Map<String, Value>, usize), String> {
    apply_realtime_batch_guarded_in(base_dir, project_id, title, batch_pairs, out, None)
}

#[cfg(test)]
fn apply_realtime_batch_guarded_in(
    base_dir: &std::path::Path,
    project_id: &str,
    title: &str,
    batch_pairs: &[(String, String)],
    out: &BatchTranslateOutput,
    expected_target_lang: Option<(&str, &str, &str)>,
) -> Result<(usize, Map<String, Value>, usize), String> {
    apply_realtime_batch_guarded_with_revs_in(
        base_dir,
        project_id,
        title,
        batch_pairs,
        out,
        expected_target_lang,
        None,
    )
}

#[cfg(test)]
fn apply_realtime_batch_guarded_with_revs_in(
    base_dir: &std::path::Path,
    project_id: &str,
    title: &str,
    batch_pairs: &[(String, String)],
    out: &BatchTranslateOutput,
    expected_target_lang: Option<(&str, &str, &str)>,
    entry_revs: Option<(&HashMap<String, u64>, &HashMap<String, u64>)>,
) -> Result<(usize, Map<String, Value>, usize), String> {
    let items: Vec<QueuedRealtimeItem> = batch_pairs
        .iter()
        .map(|(o, c)| QueuedRealtimeItem {
            original: o.clone(),
            context: c.clone(),
            allow_insert_on_save: false,
        })
        .collect();
    let (added, updated, delta, total) = apply_realtime_batch_items_guarded_in(
        base_dir,
        project_id,
        title,
        &items,
        out,
        expected_target_lang,
        entry_revs,
        None,
    )?;
    Ok((added + updated, delta, total))
}

#[derive(Debug, Default)]
struct RealtimeWritebackReport {
    added: usize,
    updated: usize,
    delta: Map<String, Value>,
    persisted_keys: HashSet<String>,
    quality_dropped: HashSet<String>,
    total_entries: usize,
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn apply_realtime_batch_and_bump_revisions_with_report_in(
    runtime: &TranslationRuntime,
    base_dir: &std::path::Path,
    project_id: &str,
    title: &str,
    batch_items: &[QueuedRealtimeItem],
    out: &BatchTranslateOutput,
    expected_target_lang: Option<(&str, &str, &str)>,
    entry_revs: Option<(&HashMap<String, u64>, &HashMap<String, u64>)>,
    deleted_originals: Option<&HashSet<String>>,
) -> Result<RealtimeWritebackReport, String> {
    let custom_names = runtime.snapshot_custom_names(project_id);
    let preserve_names = runtime.get_preserve_character_names();
    let report = apply_realtime_batch_items_guarded_with_report_in(
        base_dir,
        project_id,
        title,
        batch_items,
        out,
        expected_target_lang,
        entry_revs,
        deleted_originals,
        Some((&custom_names, preserve_names)),
    )?;
    if report.added + report.updated > 0 {
        runtime.bump_entry_revisions(
            project_id,
            report.persisted_keys.iter().map(String::as_str),
        );
    }
    Ok(report)
}

#[cfg(test)]
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn apply_realtime_batch_and_bump_revisions_in(
    runtime: &TranslationRuntime,
    base_dir: &std::path::Path,
    project_id: &str,
    title: &str,
    batch_items: &[QueuedRealtimeItem],
    out: &BatchTranslateOutput,
    expected_target_lang: Option<(&str, &str, &str)>,
    entry_revs: Option<(&HashMap<String, u64>, &HashMap<String, u64>)>,
    deleted_originals: Option<&HashSet<String>>,
) -> Result<(usize, usize, Map<String, Value>, usize), String> {
    let report = apply_realtime_batch_and_bump_revisions_with_report_in(
        runtime,
        base_dir,
        project_id,
        title,
        batch_items,
        out,
        expected_target_lang,
        entry_revs,
        deleted_originals,
    )?;
    Ok((report.added, report.updated, report.delta, report.total_entries))
}

#[cfg(test)]
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn apply_realtime_batch_items_guarded_in(
    base_dir: &std::path::Path,
    project_id: &str,
    title: &str,
    batch_items: &[QueuedRealtimeItem],
    out: &BatchTranslateOutput,
    expected_target_lang: Option<(&str, &str, &str)>,
    entry_revs: Option<(&HashMap<String, u64>, &HashMap<String, u64>)>,
    deleted_originals: Option<&HashSet<String>>,
) -> Result<(usize, usize, Map<String, Value>, usize), String> {
    let report = apply_realtime_batch_items_guarded_with_report_in(
        base_dir,
        project_id,
        title,
        batch_items,
        out,
        expected_target_lang,
        entry_revs,
        deleted_originals,
        None,
    )?;
    Ok((report.added, report.updated, report.delta, report.total_entries))
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn apply_realtime_batch_items_guarded_with_report_in(
    base_dir: &std::path::Path,
    project_id: &str,
    title: &str,
    batch_items: &[QueuedRealtimeItem],
    out: &BatchTranslateOutput,
    expected_target_lang: Option<(&str, &str, &str)>,
    entry_revs: Option<(&HashMap<String, u64>, &HashMap<String, u64>)>,
    deleted_originals: Option<&HashSet<String>>,
    name_guard: Option<(&HashSet<String>, bool)>,
) -> Result<RealtimeWritebackReport, String> {
    let mut proj = load_or_create_project_in(base_dir, project_id, title)
        .map_err(|e| format!("读取翻译项目失败: {e}"))?;
    if let Some((exp_tgt, def_src, def_tgt)) = expected_target_lang {
        let (_, cur_tgt) = resolve_project_langs(&proj, def_src, def_tgt);
        if cur_tgt != exp_tgt {
            #[cfg(not(test))]
            okm_core::logging::append_default_log(
                "warn",
                "ai-trans",
                &format!(
                    "Realtime writeback skipped: target_lang changed expected={exp_tgt} actual={cur_tgt} project={project_id} items={}",
                    batch_items.len()
                ),
            );
            return Ok(RealtimeWritebackReport {
                total_entries: proj.entries.len(),
                ..RealtimeWritebackReport::default()
            });
        }
    }
    let now = now_unix_secs();
    let mut index_map: HashMap<String, usize> = proj
        .entries
        .iter()
        .enumerate()
        .map(|(i, e)| (e.original.clone(), i))
        .collect();
    let locked_set: HashSet<String> = proj
        .entries
        .iter()
        .filter(|e| e.locked)
        .map(|e| e.original.clone())
        .collect();
    let protected_nonempty_set: HashSet<String> = proj
        .entries
        .iter()
        .filter(|e| !e.translated.trim().is_empty() || e.status != TranslationStatus::Untranslated)
        .map(|e| e.original.clone())
        .collect();

    let mut staged_delta = Map::new();
    let mut explicit_delta_keys: HashSet<String> = HashSet::new();
    let mut quality_dropped: HashSet<String> = HashSet::new();
    let mut accepted_multiline: Vec<(&str, &str, &str)> = Vec::new();
    let mut staged_added = 0usize;
    let mut staged_updated = 0usize;
    #[cfg(not(test))]
    let log_reject = |idx: usize, ctx: &str, reason: &str, orig: &str, tr: Option<&str>| {
        let orig_s: String = orig.chars().take(100).collect();
        let tr_s: String = tr.unwrap_or("").chars().take(100).collect();
        okm_core::logging::append_default_log(
            "warn",
            "ai-trans",
            &format!(
                "Realtime writeback rejected project={project_id} idx={idx} ctx={ctx} reason={reason} orig={orig_s:?} tr={tr_s:?}"
            ),
        );
    };
    // Pass 1: apply all accepted explicit batch items before deriving multiline sublines.
    for (idx, item) in batch_items.iter().enumerate() {
        let orig = &item.original;
        if deleted_originals.is_some_and(|ds| ds.contains(orig)) {
            #[cfg(not(test))]
            log_reject(idx, &item.context, "deleted", orig, out.translations.get(&idx).map(String::as_str));
            continue;
        }
        let rev_ok = match entry_revs {
            Some((expected, current)) => {
                expected.get(orig).copied().unwrap_or(0)
                    == current.get(orig).copied().unwrap_or(0)
            }
            None => true,
        };
        if !rev_ok {
            #[cfg(not(test))]
            log_reject(idx, &item.context, "stale_revision", orig, out.translations.get(&idx).map(String::as_str));
            continue;
        }
        if let Some(&ei) = index_map.get(orig) {
            if proj.entries[ei].locked
                || !proj.entries[ei].translated.trim().is_empty()
                || proj.entries[ei].status != TranslationStatus::Untranslated
            {
                #[cfg(not(test))]
                log_reject(
                    idx,
                    &item.context,
                    if proj.entries[ei].locked { "locked" } else { "already_translated" },
                    orig,
                    out.translations.get(&idx).map(String::as_str),
                );
                continue;
            }
        } else if !item.allow_insert_on_save {
            #[cfg(not(test))]
            log_reject(idx, &item.context, "missing_entry_no_insert", orig, out.translations.get(&idx).map(String::as_str));
            continue;
        }
        let Some(tr) = out.translations.get(&idx) else {
            quality_dropped.insert(orig.clone());
            #[cfg(not(test))]
            log_reject(idx, &item.context, "missing_or_quality_dropped", orig, None);
            continue;
        };
        if tr.trim().is_empty() {
            quality_dropped.insert(orig.clone());
            #[cfg(not(test))]
            log_reject(idx, &item.context, "empty_translation", orig, Some(tr.as_str()));
            continue;
        }
        if let Some(reason) = check_critical_control_code_corruption(orig, tr) {
            quality_dropped.insert(orig.clone());
            #[cfg(not(test))]
            log_reject(
                idx,
                &item.context,
                &format!("critical_control_code_corruption: {reason}"),
                orig,
                Some(tr.as_str()),
            );
            #[cfg(test)]
            let _ = reason;
            continue;
        }
        if let Some(reason) = check_renpy_markup_safety(orig, tr, is_renpy_context(&item.context)) {
            quality_dropped.insert(orig.clone());
            #[cfg(not(test))]
            log_reject(
                idx,
                &item.context,
                &format!("renpy_markup_safety: {reason}"),
                orig,
                Some(tr.as_str()),
            );
            #[cfg(test)]
            let _ = reason;
            continue;
        }
        if let Some(&ei) = index_map.get(orig) {
            proj.entries[ei].translated = tr.clone();
            proj.entries[ei].status = TranslationStatus::Machine;
            proj.entries[ei].warning = out.warnings.get(&idx).cloned();
            proj.entries[ei].updated_at = now;
            staged_updated += 1;
        } else {
            // Successfully translated lookahead/preload entry that did not exist in the project
            // at queue time: persist directly as Machine without ever writing Untranslated noise.
            let new_idx = proj.entries.len();
            proj.entries.push(TranslationEntry {
                original: orig.clone(),
                translated: tr.clone(),
                context: item.context.clone(),
                status: TranslationStatus::Machine,
                locked: false,
                warning: out.warnings.get(&idx).cloned(),
                updated_at: now,
            });
            index_map.insert(orig.clone(), new_idx);
            staged_added += 1;
        }
        explicit_delta_keys.insert(orig.clone());
        staged_delta.insert(orig.clone(), Value::String(tr.clone()));
        if orig.contains('\n') {
            accepted_multiline.push((orig.as_str(), tr.as_str(), item.context.as_str()));
        }
    }

    // Pass 2: derive multiline subline splits only for keys without explicit or protected entries.
    for (orig, tr, ctx) in accepted_multiline {
        let o_lines: Vec<&str> = orig.lines().collect();
        let t_lines: Vec<&str> = tr.lines().collect();
        if o_lines.len() == t_lines.len() {
            for (ol, tl) in o_lines.into_iter().zip(t_lines.into_iter()) {
                let blocked_roster_name = name_guard.is_some_and(|(custom_names, preserve_names)| {
                    preserve_names
                        && should_hard_preserve_standalone_name(
                            ol,
                            ctx,
                            &proj,
                            custom_names,
                            preserve_names,
                        )
                        && !eq_ignore_case_unicode(tl.trim(), ol.trim())
                });
                if !ol.trim().is_empty()
                    && !tl.trim().is_empty()
                    && !blocked_roster_name
                    && !locked_set.contains(ol)
                    && !protected_nonempty_set.contains(ol)
                    && !explicit_delta_keys.contains(ol)
                    && !deleted_originals.is_some_and(|ds| ds.contains(ol))
                    && check_critical_control_code_corruption(ol, tl).is_none()
                    && check_renpy_markup_safety(ol, tl, is_renpy_context(ctx)).is_none()
                {
                    staged_delta
                        .entry(ol.to_string())
                        .or_insert_with(|| Value::String(tl.to_string()));
                }
            }
        }
    }

    if staged_added + staged_updated > 0 {
        proj.updated_at = now;
        save_project_atomic_in(base_dir, &proj)
            .map_err(|e| format!("保存实时翻译失败: {e}"))?;
    }
    Ok(RealtimeWritebackReport {
        added: staged_added,
        updated: staged_updated,
        delta: staged_delta,
        persisted_keys: explicit_delta_keys,
        quality_dropped,
        total_entries: proj.entries.len(),
    })
}

fn is_realtime_dialogue_priority(orig: &str, ctx: &str) -> bool {
    let c = ctx.trim();
    if okm_core::ai_client::is_standalone_speaker_context(c) {
        return true;
    }
    if c.starts_with("Window_Message.") || c.starts_with("Game_Message.") {
        return true;
    }
    match c {
        "message"
        | "choice"
        | "speaker"
        | "window"
        | "window.expanded"
        | "window.actorName"
        | "window.partyName"
        | "Window_Base.escape"
        | "Window_Base.escape_expanded"
        | "Window_Message"
        | "Game_Message"
        | "tyrano.text"
        | "tyrano.glink"
        | "tyrano.link"
        | "tyrano.button"
        | "tyrano.speaker"
        | "renpy.say"
        | "renpy.who"
        | "renpy.menu"
        | "kag.ch"
        | "srpg.message"
        | "srpg.choice"
        | "srpg.speaker"
        | "wolf.message"
        | "wolf.choice"
        | "wolf.speaker" => true,
        "renpy.text"
        | "renpy.string"
        | "renpy.screen"
        | "drawText"
        | "drawTextEx"
        | "pixi.text"
        | "Window_Base.draw_text"
        | "Window_Base.draw_text_ex"
        | "Bitmap.draw_text"
        | "tyrano.ptext"
        | "srpg.drawText"
        | "srpg.rangeText"
        | "srpg.keyword"
        | "srpg.title"
        | "srpg.sign"
        | "srpg.screenTop"
        | "srpg.screenBottom"
        | "wolf.draw"
        | "wolf.parse" => {
            orig.chars().count() >= 24
                || orig.contains(['.', '!', '?', '。', '！', '？', '…', '\n', '「', '」', '『', '』'])
        }
        _ => false,
    }
}

fn is_realtime_recent_context_eligible(orig: &str, ctx: &str) -> bool {
    let c = ctx.trim();
    if okm_core::ai_client::is_standalone_speaker_context(c)
        || matches!(c, "window.actorName" | "window.partyName" | "tyrano.button")
    {
        return false;
    }
    is_realtime_dialogue_priority(orig, c)
}

#[cfg(test)]
fn filter_queued_realtime_batch(
    raw_batch_pairs: Vec<(String, String)>,
    current_gen: u64,
    queued_revs: &mut HashMap<String, (u64, u64)>,
    in_flight: &mut HashSet<String>,
    mut get_current_rev: impl FnMut(&str) -> u64,
) -> (Vec<(String, String)>, HashMap<String, u64>) {
    let mut batch_pairs = Vec::with_capacity(raw_batch_pairs.len());
    let mut batch_expected_revs = HashMap::with_capacity(raw_batch_pairs.len());
    for (orig, ctx) in raw_batch_pairs {
        let cur_rev = get_current_rev(&orig);
        let Some((expected_gen, expected_rev)) = queued_revs.remove(&orig) else {
            in_flight.remove(&orig);
            continue;
        };
        if current_gen != expected_gen || cur_rev != expected_rev {
            in_flight.remove(&orig);
            continue;
        }
        batch_expected_revs.insert(orig.clone(), expected_rev);
        batch_pairs.push((orig, ctx));
    }
    (batch_pairs, batch_expected_revs)
}

#[cfg(test)]
fn pop_next_realtime_batch(
    dialogue_q: &mut Vec<(String, String)>,
    ui_q: &mut Vec<(String, String)>,
    max_dialogue_items: usize,
    max_ui_items: usize,
    max_chars: usize,
) -> Vec<(String, String)> {
    if !dialogue_q.is_empty() {
        let mut count = 0usize;
        let mut chars = 0usize;
        for (orig, _) in dialogue_q.iter().rev() {
            let len = orig.chars().count();
            if count > 0 && (count >= max_dialogue_items || chars + len > max_chars) {
                break;
            }
            count += 1;
            chars += len;
        }
        let start = dialogue_q.len() - count;
        return dialogue_q.drain(start..).collect();
    }
    if !ui_q.is_empty() {
        let mut count = 0usize;
        let mut chars = 0usize;
        for (orig, _) in ui_q.iter() {
            let len = orig.chars().count();
            if count > 0 && (count >= max_ui_items || chars + len > max_chars) {
                break;
            }
            count += 1;
            chars += len;
        }
        return ui_q.drain(..count).collect();
    }
    Vec::new()
}

#[cfg(windows)]
pub async fn pick_open_translation_file_dialog() -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(|| win_file_dialog(false, "选择要导入的翻译文本文件", "", ""))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(windows)]
pub async fn pick_save_translation_file_dialog(
    default_name: String,
    default_ext: String,
) -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(move || {
        win_file_dialog(true, "导出翻译文本文件", &default_name, &default_ext)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(not(windows))]
pub async fn pick_open_translation_file_dialog() -> Result<Option<String>, String> {
    Ok(None)
}

#[cfg(not(windows))]
pub async fn pick_save_translation_file_dialog(
    _default_name: String,
    _default_ext: String,
) -> Result<Option<String>, String> {
    Ok(None)
}

#[cfg(windows)]
fn win_file_dialog(
    save: bool,
    title_str: &str,
    default_name: &str,
    default_ext: &str,
) -> Result<Option<String>, String> {
    use std::ffi::c_void;
    #[repr(C)]
    struct OpenFileNameW {
        l_struct_size: u32,
        hwnd_owner: *mut c_void,
        h_instance: *mut c_void,
        lpstr_filter: *const u16,
        lpstr_custom_filter: *mut u16,
        n_max_cust_filter: u32,
        n_filter_index: u32,
        lpstr_file: *mut u16,
        n_max_file: u32,
        lpstr_file_title: *mut u16,
        n_max_file_title: u32,
        lpstr_initial_dir: *const u16,
        lpstr_title: *const u16,
        flags: u32,
        n_file_offset: u16,
        n_file_extension: u16,
        lpstr_def_ext: *const u16,
        l_cust_data: usize,
        lpfn_hook: *mut c_void,
        lp_template_name: *const u16,
        pv_reserved: *mut c_void,
        dw_reserved: u32,
        flags_ex: u32,
    }
    #[link(name = "comdlg32")]
    extern "system" {
        fn GetOpenFileNameW(lpofn: *mut OpenFileNameW) -> i32;
        fn GetSaveFileNameW(lpofn: *mut OpenFileNameW) -> i32;
    }
    let filter: Vec<u16> = "Translation Files (*.json;*.csv;*.txt)\0*.json;*.csv;*.txt\0JSON (*.json)\0*.json\0CSV (*.csv)\0*.csv\0Text (*.txt)\0*.txt\0All Files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title: Vec<u16> = format!("{title_str}\0").encode_utf16().collect();
    let def_ext: Vec<u16> = format!("{default_ext}\0").encode_utf16().collect();
    let mut buf = vec![0u16; 4096];
    if !default_name.is_empty() {
        let name_u16: Vec<u16> = default_name.encode_utf16().collect();
        let copy_len = name_u16.len().min(buf.len() - 1);
        buf[..copy_len].copy_from_slice(&name_u16[..copy_len]);
    }
    let mut ofn = OpenFileNameW {
        l_struct_size: std::mem::size_of::<OpenFileNameW>() as u32,
        hwnd_owner: std::ptr::null_mut(),
        h_instance: std::ptr::null_mut(),
        lpstr_filter: filter.as_ptr(),
        lpstr_custom_filter: std::ptr::null_mut(),
        n_max_cust_filter: 0,
        n_filter_index: 1,
        lpstr_file: buf.as_mut_ptr(),
        n_max_file: buf.len() as u32,
        lpstr_file_title: std::ptr::null_mut(),
        n_max_file_title: 0,
        lpstr_initial_dir: std::ptr::null(),
        lpstr_title: title.as_ptr(),
        flags: if save { 0x0000_0002 | 0x0000_0800 } else { 0x0000_1808 },
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: if default_ext.is_empty() {
            std::ptr::null()
        } else {
            def_ext.as_ptr()
        },
        l_cust_data: 0,
        lpfn_hook: std::ptr::null_mut(),
        lp_template_name: std::ptr::null(),
        pv_reserved: std::ptr::null_mut(),
        dw_reserved: 0,
        flags_ex: 0,
    };
    let ok = unsafe {
        if save {
            GetSaveFileNameW(&mut ofn)
        } else {
            GetOpenFileNameW(&mut ofn)
        }
    };
    if ok == 0 {
        return Ok(None);
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Ok(Some(String::from_utf16_lossy(&buf[..end])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_generation_increments_independently() {
        let rt = TranslationRuntime::new();
        assert_eq!(rt.current_project_generation("proj_a"), 0);
        assert_eq!(rt.bump_project_generation("proj_a"), 1);
        assert_eq!(rt.bump_project_generation("proj_a"), 2);
        assert_eq!(rt.current_project_generation("proj_b"), 0);
        assert_eq!(rt.bump_project_generation("proj_b"), 1);
        assert_eq!(rt.current_project_generation("proj_a"), 2);
    }

    #[tokio::test]
    async fn build_merged_dictionary_combines_extra_file_and_runtime_glossary() {
        let rt = TranslationRuntime::new();
        let mut global_map = HashMap::new();
        global_map.insert("HP".to_string(), "生命值".to_string());
        global_map.insert("Gold".to_string(), "金币(全局)".to_string());
        rt.set_external_glossary(global_map);

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let glossary_path = std::env::temp_dir().join(format!(
            "okm_test_glossary_{}_{}.json",
            std::process::id(),
            nanos
        ));
        std::fs::write(&glossary_path, r#"{"Gold":"金币(游戏)","Potion":"药水"}"#).unwrap();

        let merged = rt
            .build_merged_dictionary(
                "__nonexistent_unit_test_proj__",
                "UnitTest",
                glossary_path.to_str(),
            )
            .await
            .unwrap();
        let _ = std::fs::remove_file(&glossary_path);

        assert_eq!(merged.get("HP").map(String::as_str), Some("生命值"));
        assert_eq!(merged.get("Potion").map(String::as_str), Some("药水"));
        // Runtime external_glossary overrides extra_glossary_path on key collision
        assert_eq!(merged.get("Gold").map(String::as_str), Some("金币(全局)"));
    }

    #[test]
    fn realtime_priority_classifies_dialogue_vs_ui() {
        assert!(is_realtime_dialogue_priority("Daddy", "renpy.who"));
        assert!(is_realtime_dialogue_priority("Hello", "renpy.say"));
        assert!(is_realtime_dialogue_priority("Guard", "speaker"));
        assert!(is_realtime_dialogue_priority("Hi", "message"));
        assert!(is_realtime_dialogue_priority(
            "Now, Daddy.",
            "renpy.text"
        ));
        assert!(is_realtime_dialogue_priority(
            "This is a longer dialogue line without punctuation",
            "renpy.text"
        ));

        assert!(!is_realtime_dialogue_priority("Start", "renpy.text"));
        assert!(!is_realtime_dialogue_priority("Load", "renpy.text"));
        assert!(!is_realtime_dialogue_priority("Calibrate", "renpy.text"));
        assert!(!is_realtime_dialogue_priority("Options", "renpy.screen"));
    }

    #[test]
    fn realtime_batch_pop_preempts_ui_and_prioritizes_latest_dialogue() {
        let mut dialogue = (1..=6)
            .map(|i| (format!("Line {i}."), "renpy.text".to_string()))
            .collect::<Vec<_>>();
        let mut ui = vec![
            ("Start".to_string(), "renpy.text".to_string()),
            ("Load".to_string(), "renpy.text".to_string()),
            ("Quit".to_string(), "renpy.text".to_string()),
        ];

        // Takes newest 4 dialogue lines in chronological order, preempting UI
        let b1 = pop_next_realtime_batch(&mut dialogue, &mut ui, 4, 10, 600);
        assert_eq!(
            b1.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>(),
            vec!["Line 3.", "Line 4.", "Line 5.", "Line 6."]
        );
        assert_eq!(ui.len(), 3);

        // Next batch drains remaining dialogue lines
        let b2 = pop_next_realtime_batch(&mut dialogue, &mut ui, 4, 10, 600);
        assert_eq!(
            b2.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>(),
            vec!["Line 1.", "Line 2."]
        );

        // Once dialogue is empty, UI drains FIFO
        let b3 = pop_next_realtime_batch(&mut dialogue, &mut ui, 4, 2, 600);
        assert_eq!(
            b3.iter().map(|(s, _)| s.as_str()).collect::<Vec<_>>(),
            vec!["Start", "Load"]
        );

        // Single oversized line still gets popped instead of stalling forever
        dialogue.push(("A".repeat(800), "renpy.text".to_string()));
        dialogue.push(("B".repeat(20), "renpy.text".to_string()));
        let b4 = pop_next_realtime_batch(&mut dialogue, &mut ui, 4, 10, 600);
        assert_eq!(b4.len(), 1);
        assert_eq!(b4[0].0.len(), 20);
        let b5 = pop_next_realtime_batch(&mut dialogue, &mut ui, 4, 10, 600);
        assert_eq!(b5.len(), 1);
        assert_eq!(b5[0].0.len(), 800);
    }

    #[test]
    fn resolve_provider_and_key_rejects_deleted_explicit_id() {
        let mut store = AiProviderStore::default();
        store
            .upsert_provider(SaveAiProviderInput {
                id: Some("other".into()),
                name: "Other Cloud".into(),
                preset_id: None,
                protocol: okm_core::ai_providers::AiProtocol::OpenAiCompatible,
                base_url: "https://api.example.com/v1".into(),
                api_key: Some("sk-other".into()),
                model: "gpt".into(),
                custom_headers: HashMap::new(),
                proxy_url: None,
                temperature: 0.2,
                max_tokens: None,
                timeout_secs: 30,
                batch_size: 10,
                concurrency: 1,
                is_custom: true,
            })
            .unwrap();
        let rt = TranslationRuntime {
            ai_path: PathBuf::from("nonexistent_test_ai_providers.json"),
            ai_store: Arc::new(Mutex::new(store)),
            ai_corruption: Mutex::new(None),
            project_io_lock: Arc::new(AsyncMutex::new(())),
            next_batch_job_id: AtomicU64::new(1),
            next_realtime_run_id: AtomicU64::new(1),
            next_entry_revision: AtomicU64::new(1),
            batch_jobs: Arc::new(AsyncMutex::new(HashMap::new())),
            realtime_sessions: Arc::new(AsyncMutex::new(HashMap::new())),
            session_lookahead_overrides: Arc::new(AsyncMutex::new(HashMap::new())),
            session_locks: Arc::new(AsyncMutex::new(HashMap::new())),
            external_glossary: Arc::new(Mutex::new(HashMap::new())),
            project_generations: Arc::new(Mutex::new(HashMap::new())),
            entry_revisions: Arc::new(Mutex::new(HashMap::new())),
            deleted_originals: Arc::new(Mutex::new(HashMap::new())),
            session_custom_names: Arc::new(Mutex::new(HashMap::new())),
            healed_cache: Arc::new(Mutex::new(HashMap::new())),
        };
        let err = rt.resolve_provider_and_key(Some("deleted_local")).unwrap_err();
        assert!(err.contains("deleted_local"));
        assert!(rt.resolve_provider_and_key(None).is_ok());
    }

    #[test]
    fn batch_writeback_reports_error_when_atomic_save_fails() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let base_dir = std::env::temp_dir().join(format!(
            "okm_test_save_fail_{}_{}",
            std::process::id(),
            nanos
        ));
        let proj_id = "save_fail_proj";
        let mut proj = load_or_create_project_in(&base_dir, proj_id, "Save Fail Test").unwrap();
        proj.entries.push(TranslationEntry {
            original: "Hello".into(),
            translated: String::new(),
            context: "dialogue".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: 0,
        });
        save_project_atomic_in(&base_dir, &proj).unwrap();

        // Block the .json.tmp path with a directory so save_project_atomic_in fails for real.
        let tmp_blocker = okm_core::translation::project_path_in(&base_dir, proj_id)
            .with_extension("json.tmp");
        std::fs::create_dir_all(&tmp_blocker).unwrap();

        let chunk = vec![BatchTranslateItem {
            index: 0,
            original: "Hello".into(),
            context: "dialogue".into(),
        }];
        let mut translations = HashMap::new();
        translations.insert(0, "你好".into());
        let out = BatchTranslateOutput {
            translations,
            warnings: HashMap::new(),
        };

        let res = apply_batch_chunk_and_save_in(&base_dir, proj_id, "Save Fail Test", &chunk, &out);
        assert!(res.is_err());

        let reloaded = load_or_create_project_in(&base_dir, proj_id, "Save Fail Test").unwrap();
        assert_eq!(reloaded.entries[0].translated, "");

        let _ = std::fs::remove_dir_all(&base_dir);
    }

    #[tokio::test]
    async fn batch_job_reservation_blocks_concurrent_start_and_protects_new_job_id() {
        let rt = TranslationRuntime::new();
        let (job1, _cancel1) = rt.try_reserve_batch_job("proj1").await.unwrap();
        // Second concurrent reservation must fail
        assert!(rt.try_reserve_batch_job("proj1").await.is_err());

        // Release job1 and start job2
        rt.release_batch_job_if_matches("proj1", job1).await;
        let (job2, _cancel2) = rt.try_reserve_batch_job("proj1").await.unwrap();
        assert_ne!(job1, job2);

        // Stale release with job1 must NOT remove job2
        rt.release_batch_job_if_matches("proj1", job1).await;
        assert!(rt.get_batch_status("proj1").await.is_some_and(|s| s.running));
    }

    #[test]
    fn batch_writeback_survives_earlier_entry_deletion() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let base_dir = std::env::temp_dir().join(format!(
            "okm_test_b2_shift_{}_{}",
            std::process::id(),
            nanos
        ));
        let proj_id = "shift_proj";
        let mut proj = load_or_create_project_in(&base_dir, proj_id, "Shift Test").unwrap();
        for orig in ["A", "B", "C", "D"] {
            proj.entries.push(TranslationEntry {
                original: orig.into(),
                translated: String::new(),
                context: "dialogue".into(),
                status: TranslationStatus::Untranslated,
                locked: false,
                warning: None,
                updated_at: 0,
            });
        }
        let chunk: Vec<BatchTranslateItem> = ["A", "B", "C", "D"]
            .iter()
            .enumerate()
            .map(|(i, s)| BatchTranslateItem {
                index: i,
                original: (*s).into(),
                context: "dialogue".into(),
            })
            .collect();
        // Delete the first entry while batch is in flight, shifting B/C/D indices down by 1.
        proj.entries.remove(0);
        save_project_atomic_in(&base_dir, &proj).unwrap();

        let mut translations = HashMap::new();
        translations.insert(0, "甲".into());
        translations.insert(1, "乙".into());
        translations.insert(2, "丙".into());
        translations.insert(3, "丁".into());
        let out = BatchTranslateOutput {
            translations,
            warnings: HashMap::new(),
        };

        let (ok, fail, skipped, delta, total) =
            apply_batch_chunk_and_save_in(&base_dir, proj_id, "Shift Test", &chunk, &out).unwrap();
        assert_eq!((ok, fail, skipped, total), (3, 0, 1, 3));
        assert!(!delta.contains_key("A"));
        assert_eq!(delta.get("B").and_then(Value::as_str), Some("乙"));
        assert_eq!(delta.get("C").and_then(Value::as_str), Some("丙"));
        assert_eq!(delta.get("D").and_then(Value::as_str), Some("丁"));

        let reloaded = load_or_create_project_in(&base_dir, proj_id, "Shift Test").unwrap();
        assert_eq!(reloaded.entries[0].translated, "乙");
        assert_eq!(reloaded.entries[1].translated, "丙");
        assert_eq!(reloaded.entries[2].translated, "丁");

        let _ = std::fs::remove_dir_all(&base_dir);
    }

    #[test]
    fn realtime_capture_skips_locked_empty_entry() {
        let mut proj = TranslationProject::new("rt_lock", "RT Lock");
        proj.entries.push(TranslationEntry {
            original: "Locked Line".into(),
            translated: String::new(),
            context: "dialogue".into(),
            status: TranslationStatus::Untranslated,
            locked: true,
            warning: None,
            updated_at: 0,
        });
        proj.entries.push(TranslationEntry {
            original: "Unlocked Line".into(),
            translated: String::new(),
            context: "dialogue".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: 0,
        });
        let captured = vec![
            ("Locked Line".into(), "renpy.say".into()),
            ("Unlocked Line".into(), "renpy.say".into()),
        ];
        let mut in_flight = HashSet::new();
        let mut pending_dialogue = Vec::new();
        let mut pending_ui = Vec::new();
        let hits = classify_realtime_captured(
            &proj,
            &captured,
            RealtimeMode::LocalPlusAi,
            false,
            &mut in_flight,
            &mut pending_dialogue,
            &mut pending_ui,
        );
        assert!(hits.is_empty());
        assert!(!in_flight.contains("Locked Line"));
        assert!(in_flight.contains("Unlocked Line"));
        assert_eq!(pending_dialogue.len(), 1);
        assert_eq!(pending_dialogue[0].0, "Unlocked Line");
    }

    #[test]
    fn realtime_writeback_skips_locked_entry_and_locked_sublines() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let base_dir = std::env::temp_dir().join(format!(
            "okm_test_rt_lock_{}_{}",
            std::process::id(),
            nanos
        ));
        let proj_id = "rt_lock_wb";
        let mut proj = load_or_create_project_in(&base_dir, proj_id, "RT Lock WB").unwrap();
        proj.entries.push(TranslationEntry {
            original: "Secret".into(),
            translated: String::new(),
            context: "dialogue".into(),
            status: TranslationStatus::Untranslated,
            locked: true,
            warning: None,
            updated_at: 0,
        });
        proj.entries.push(TranslationEntry {
            original: "KeepLocked".into(),
            translated: String::new(),
            context: "dialogue".into(),
            status: TranslationStatus::Untranslated,
            locked: true,
            warning: None,
            updated_at: 0,
        });
        proj.entries.push(TranslationEntry {
            original: "KeepLocked\nAllowSub".into(),
            translated: String::new(),
            context: "dialogue".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: 0,
        });
        save_project_atomic_in(&base_dir, &proj).unwrap();

        let batch = vec![
            ("Secret".into(), "dialogue".into()),
            ("KeepLocked\nAllowSub".into(), "dialogue".into()),
        ];
        let mut translations = HashMap::new();
        translations.insert(0, "秘密".into());
        translations.insert(1, "锁定译\n允许译".into());
        let out = BatchTranslateOutput {
            translations,
            warnings: HashMap::new(),
        };

        let (done, delta, _total) =
            apply_realtime_batch_and_save_in(&base_dir, proj_id, "RT Lock WB", &batch, &out)
                .unwrap();
        assert_eq!(done, 1);
        assert!(!delta.contains_key("Secret"));
        assert!(delta.contains_key("KeepLocked\nAllowSub"));
        assert!(!delta.contains_key("KeepLocked"));
        assert_eq!(delta.get("AllowSub").and_then(Value::as_str), Some("允许译"));

        let reloaded = load_or_create_project_in(&base_dir, proj_id, "RT Lock WB").unwrap();
        let secret = reloaded.entries.iter().find(|e| e.original == "Secret").unwrap();
        assert_eq!(secret.translated, "");

        let _ = std::fs::remove_dir_all(&base_dir);
    }

    #[test]
    fn resolve_project_langs_inherits_global_and_preserves_explicit() {
        let mut new_proj = TranslationProject::new("new_p", "New");
        assert_eq!(new_proj.source_lang, "");
        assert_eq!(new_proj.target_lang, "");
        assert_eq!(
            resolve_project_langs(&new_proj, "ja", "en"),
            ("ja".to_string(), "en".to_string())
        );
        assert!(!project_targets_chinese_with_default(&new_proj, "en"));

        // Explicit legacy project value stays intact even when global changes.
        new_proj.source_lang = "ru".into();
        new_proj.target_lang = "zh-CN".into();
        assert_eq!(
            resolve_project_langs(&new_proj, "ja", "en"),
            ("ru".to_string(), "zh-CN".to_string())
        );
        assert!(project_targets_chinese_with_default(&new_proj, "en"));

        // Clearing back to empty inherits global default again.
        new_proj.source_lang.clear();
        new_proj.target_lang.clear();
        assert_eq!(
            resolve_project_langs(&new_proj, "auto", "en"),
            ("auto".to_string(), "en".to_string())
        );
    }

    #[test]
    fn corrupted_ai_config_blocks_overwrite_until_reloaded_or_backed_up() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "okm_test_ai_corrupt_{}_{}",
            std::process::id(),
            nanos
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg_path = dir.join("ai_providers.json");
        let raw_bad = br#"{ "providers": ["#;
        std::fs::write(&cfg_path, raw_bad).unwrap();

        let rt = TranslationRuntime::new_with_path(cfg_path.clone());
        assert!(rt.get_ai_corruption().is_some());

        // Saving while corrupted must fail and leave original bytes intact.
        let save_err = rt.save_ai_global_prefs(
            "en".into(),
            "zh-CN".into(),
            "galgame".into(),
            String::new(),
            Some(true),
        );
        assert!(save_err.is_err());
        assert_eq!(std::fs::read(&cfg_path).unwrap(), raw_bad);

        // Backup & reset preserves original bytes in .bak, clears issue, and allows saving.
        let bak_path = rt.backup_and_reset_ai_config().unwrap();
        assert!(!bak_path.is_empty());
        assert_eq!(std::fs::read(&bak_path).unwrap(), raw_bad);
        assert!(rt.get_ai_corruption().is_none());
        assert!(rt
            .save_ai_global_prefs(
                "en".into(),
                "zh-CN".into(),
                "galgame".into(),
                String::new(),
                Some(true),
            )
            .is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn realtime_switch_validation_failure_preserves_existing_handle() {
        let rt = Arc::new(TranslationRuntime::new());
        let cancel_old = Arc::new(AtomicBool::new(false));
        let run1 = rt.next_realtime_run_id.fetch_add(1, Ordering::Relaxed);
        rt.realtime_sessions.lock().await.insert(
            "s1".into(),
            RealtimeSessionHandle {
                run_id: run1,
                cancel: Arc::clone(&cancel_old),
                clear_lookahead: Arc::new(AtomicBool::new(false)),
                clear_preload: Arc::new(AtomicBool::new(false)),
                title: "P1".into(),
                extra_glossary_path: None,
                status: RealtimeTranslationStatus {
                    session_id: "s1".into(),
                    project_id: "p1".into(),
                    mode: RealtimeMode::LocalOnly,
                    provider_id: None,
                    provider_name: None,
                    ai_paused: false,
                    needs_resync: false,
                    dict_size: 10,
                    hit_count: 1,
                    miss_count: 0,
                    captured_count: 0,
                    ai_translated_count: 0,
                    last_error: None,
                },
            },
        );
        assert!(rt.resolve_provider_and_key(Some("deleted-provider-id")).is_err());
        assert!(!cancel_old.load(Ordering::Relaxed));
        let guard = rt.realtime_sessions.lock().await;
        assert!(guard.get("s1").is_some_and(|h| h.run_id == run1 && h.status.mode == RealtimeMode::LocalOnly));
    }

    #[tokio::test]
    async fn realtime_run_id_guard_prevents_stale_status_update() {
        let rt = TranslationRuntime::new();
        let run1 = rt.next_realtime_run_id.fetch_add(1, Ordering::Relaxed);
        let run2 = rt.next_realtime_run_id.fetch_add(1, Ordering::Relaxed);
        rt.realtime_sessions.lock().await.insert(
            "s1".into(),
            RealtimeSessionHandle {
                run_id: run2,
                cancel: Arc::new(AtomicBool::new(false)),
                clear_lookahead: Arc::new(AtomicBool::new(false)),
                clear_preload: Arc::new(AtomicBool::new(false)),
                title: "P2".into(),
                extra_glossary_path: None,
                status: RealtimeTranslationStatus {
                    session_id: "s1".into(),
                    project_id: "p2".into(),
                    mode: RealtimeMode::LocalOnly,
                    provider_id: None,
                    provider_name: None,
                    ai_paused: false,
                    needs_resync: false,
                    dict_size: 42,
                    hit_count: 0,
                    miss_count: 0,
                    captured_count: 0,
                    ai_translated_count: 0,
                    last_error: None,
                },
            },
        );
        {
            let mut guard = rt.realtime_sessions.lock().await;
            assert!(guard.get_mut("s1").filter(|h| h.run_id == run1).is_none());
            assert!(guard.get("s1").is_some_and(|h| h.run_id == run2 && h.status.dict_size == 42));
        }
    }

    #[test]
    fn audit_newly_imported_translation_survives_pending_ai_result() {
        use okm_core::translation::{import_project_text, ImportFormat, ImportMergeMode};
        let base = std::env::temp_dir().join(format!(
            "okm_audit_import_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let pid = "audit_translation";
        let mut proj = TranslationProject::new(pid, "Audit");
        let original = "こんにちは";
        proj.entries.push(TranslationEntry {
            original: original.into(),
            translated: String::new(),
            context: "dialogue".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: 0,
        });
        save_project_atomic_in(&base, &proj).unwrap();
        let chunk = [BatchTranslateItem {
            index: 0,
            original: original.into(),
            context: "dialogue".into(),
        }];
        let raw = serde_json::json!({ "こんにちは": "人工校对" }).to_string();
        let rep = import_project_text(
            &mut proj,
            &raw,
            ImportFormat::ManualTransJson,
            ImportMergeMode::FillUntranslated,
            false,
        )
        .unwrap();
        assert_eq!(rep.updated, 1);
        assert!(!proj.entries[0].locked);
        save_project_atomic_in(&base, &proj).unwrap();
        let out = BatchTranslateOutput {
            translations: HashMap::from([(0, "过期机器译文".into())]),
            warnings: HashMap::new(),
        };
        let result = apply_batch_chunk_and_save_in(&base, pid, "Audit", &chunk, &out).unwrap();
        let reloaded = load_or_create_project_in(&base, pid, "Audit").unwrap();
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(reloaded.entries[0].translated, "人工校对");
        assert_eq!(reloaded.entries[0].status, TranslationStatus::Reviewed);
        assert_eq!((result.0, result.2), (0, 1));
        assert!(result.3.is_empty());
    }

    #[test]
    fn batch_all_unlocked_skips_entry_modified_while_in_flight() {
        let base = std::env::temp_dir().join(format!(
            "okm_test_guard_all_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let pid = "guard_all";
        let mut proj = TranslationProject::new(pid, "Guard All");
        proj.entries.push(TranslationEntry {
            original: "Hi".into(),
            translated: "旧译".into(),
            context: "dialogue".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        let chunk = [BatchTranslateItem {
            index: 0,
            original: "Hi".into(),
            context: "dialogue".into(),
        }];
        let guards = HashMap::from([(
            0usize,
            EntryWriteGuard {
                expected_translated: "旧译".into(),
                expected_status: TranslationStatus::Machine,
                expected_context: "dialogue".into(),
                expected_revision: 0,
                require_empty: false,
            },
        )]);
        // Simulate concurrent update before AI response returns
        proj.entries[0].translated = "新校对".into();
        proj.entries[0].status = TranslationStatus::Reviewed;
        save_project_atomic_in(&base, &proj).unwrap();

        let out = BatchTranslateOutput {
            translations: HashMap::from([(0, "过期机翻".into())]),
            warnings: HashMap::new(),
        };
        let (ok, fail, skipped, delta, _) =
            apply_batch_chunk_guarded_in(&base, pid, "Guard All", &chunk, &out, Some(&guards), None)
                .unwrap();
        assert_eq!((ok, fail, skipped), (0, 0, 1));
        assert!(delta.is_empty());
        let reloaded = load_or_create_project_in(&base, pid, "Guard All").unwrap();
        assert_eq!(reloaded.entries[0].translated, "新校对");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn batch_writeback_skips_when_target_lang_changed() {
        let base = std::env::temp_dir().join(format!(
            "okm_test_guard_lang_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let pid = "guard_lang";
        let mut proj = TranslationProject::new(pid, "Guard Lang");
        proj.target_lang = "en".into();
        proj.entries.push(TranslationEntry {
            original: "おはよう".into(),
            translated: String::new(),
            context: "dialogue".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: 0,
        });
        save_project_atomic_in(&base, &proj).unwrap();
        let chunk = [BatchTranslateItem {
            index: 0,
            original: "おはよう".into(),
            context: "dialogue".into(),
        }];
        let out = BatchTranslateOutput {
            translations: HashMap::from([(0, "早上好".into())]),
            warnings: HashMap::new(),
        };
        let (ok, fail, skipped, delta, _) = apply_batch_chunk_guarded_in(
            &base,
            pid,
            "Guard Lang",
            &chunk,
            &out,
            None,
            Some(("zh-CN", "ja", "zh-CN")),
        )
        .unwrap();
        assert_eq!((ok, fail, skipped), (0, 0, 1));
        assert!(delta.is_empty());
        let reloaded = load_or_create_project_in(&base, pid, "Guard Lang").unwrap();
        assert_eq!(reloaded.entries[0].translated, "");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn single_entry_writeback_does_not_recreate_deleted_entry_or_overwrite_import() {
        let mut proj = TranslationProject::new("single_guard", "Single");
        // Deleted while in flight -> must NOT recreate
        let guard = EntryWriteGuard {
            expected_translated: String::new(),
            expected_status: TranslationStatus::Untranslated,
            expected_context: "dialogue".into(),
            expected_revision: 0,
            require_empty: false,
        };
        let del_res = apply_single_entry_guarded(
            &mut proj,
            "Gone",
            "已删".into(),
            None,
            10,
            true,
            Some(&guard),
            "zh-CN",
            "zh-CN",
        );
        assert!(del_res.is_err());
        assert!(proj.entries.is_empty());

        // Imported while in flight -> must NOT overwrite
        proj.entries.push(TranslationEntry {
            original: "Line".into(),
            translated: "人工校对".into(),
            context: "dialogue".into(),
            status: TranslationStatus::Reviewed,
            locked: false,
            warning: None,
            updated_at: 2,
        });
        let imp_res = apply_single_entry_guarded(
            &mut proj,
            "Line",
            "过期机翻".into(),
            None,
            10,
            true,
            Some(&guard),
            "zh-CN",
            "zh-CN",
        );
        assert!(imp_res.is_err());
        assert_eq!(proj.entries[0].translated, "人工校对");

        // Target language changed -> must reject
        let lang_res = apply_single_entry_guarded(
            &mut proj,
            "Line",
            "Stale".into(),
            None,
            10,
            true,
            Some(&guard),
            "zh-CN",
            "en",
        );
        assert!(lang_res.is_err());
    }

    #[test]
    fn realtime_writeback_skips_entry_imported_while_in_flight() {
        let base = std::env::temp_dir().join(format!(
            "okm_test_rt_imp_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let pid = "rt_imp";
        let mut proj = TranslationProject::new(pid, "RT Imp");
        proj.entries.push(TranslationEntry {
            original: "Hello".into(),
            translated: "人工译文".into(),
            context: "renpy.say".into(),
            status: TranslationStatus::Reviewed,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        save_project_atomic_in(&base, &proj).unwrap();

        let batch = vec![("Hello".into(), "renpy.say".into())];
        let out = BatchTranslateOutput {
            translations: HashMap::from([(0, "过期机翻".into())]),
            warnings: HashMap::new(),
        };
        let (done, delta, _) =
            apply_realtime_batch_and_save_in(&base, pid, "RT Imp", &batch, &out).unwrap();
        assert_eq!(done, 0);
        assert!(delta.is_empty());
        let reloaded = load_or_create_project_in(&base, pid, "RT Imp").unwrap();
        assert_eq!(reloaded.entries[0].translated, "人工译文");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn recheck_realtime_does_not_resurrect_deleted_entry() {
        let base = std::env::temp_dir().join(format!(
            "okm_recheck_deleted_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let pid = "fixture";
        let mut proj = TranslationProject::new(pid, "Fixture");
        let pairs = vec![("こんにちは世界".to_string(), "dialogue".to_string())];
        assert_eq!(merge_extracted_items(&mut proj, &pairs), 1);
        save_project_atomic_in(&base, &proj).unwrap();
        // Mirror an individual row deletion while the provider is working.
        proj.entries.retain(|e| e.original != pairs[0].0);
        save_project_atomic_in(&base, &proj).unwrap();
        let out = BatchTranslateOutput {
            translations: HashMap::from([(0, "迟到的译文".into())]),
            warnings: HashMap::new(),
        };
        let (done, delta, _) = apply_realtime_batch_guarded_in(
            &base,
            pid,
            "Fixture",
            &pairs,
            &out,
            Some(("zh-CN", "ja", "zh-CN")),
        )
        .unwrap();
        let after = load_or_create_project_in(&base, pid, "Fixture").unwrap();
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!((done, delta.len(), after.entries.len()), (0, 0, 0));
    }

    #[test]
    fn realtime_writeback_rejects_deleted_and_recreated_entry_via_revision() {
        let base = std::env::temp_dir().join(format!(
            "okm_test_rt_rev_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let pid = "rt_rev";
        let rt = TranslationRuntime::new_with_path(base.join("ai.json"));
        let mut proj = TranslationProject::new(pid, "RT Rev");
        let pairs = vec![("おはよう".to_string(), "dialogue".to_string())];
        assert_eq!(merge_extracted_items(&mut proj, &pairs), 1);
        save_project_atomic_in(&base, &proj).unwrap();

        let expected_rev = rt.current_entry_revision(pid, "おはよう");
        // Simulate delete + recreate of same original while AI is in flight.
        rt.bump_entry_revisions(pid, ["おはよう"]);
        let cur_rev = rt.current_entry_revision(pid, "おはよう");
        assert_ne!(expected_rev, cur_rev);

        let out = BatchTranslateOutput {
            translations: HashMap::from([(0, "旧请求译文".into())]),
            warnings: HashMap::new(),
        };
        let exp_map = HashMap::from([("おはよう".to_string(), expected_rev)]);
        let cur_map = HashMap::from([("おはよう".to_string(), cur_rev)]);
        let (done, delta, _) = apply_realtime_batch_guarded_with_revs_in(
            &base,
            pid,
            "RT Rev",
            &pairs,
            &out,
            Some(("zh-CN", "ja", "zh-CN")),
            Some((&exp_map, &cur_map)),
        )
        .unwrap();
        let after = load_or_create_project_in(&base, pid, "RT Rev").unwrap();
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!((done, delta.len()), (0, 0));
        assert_eq!(after.entries[0].translated, "");
    }

    #[test]
    fn inherited_global_default_lang_change_rejects_stale_single_batch_and_realtime() {
        let base = std::env::temp_dir().join(format!(
            "okm_test_global_lang_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).unwrap();
        let rt = TranslationRuntime::new_with_path(base.join("ai_providers.json"));
        // Start with global default target = zh-CN.
        rt.save_ai_global_prefs("ja".into(), "zh-CN".into(), "galgame".into(), String::new(), None)
            .unwrap();
        let (start_src, start_tgt) = rt.get_default_langs();
        let pid = "inherit_lang";
        let mut proj = TranslationProject::new(pid, "Inherit");
        // Inherit mode: empty project source_lang / target_lang.
        assert!(proj.target_lang.is_empty());
        let pairs = vec![("こんにちは".to_string(), "dialogue".to_string())];
        assert_eq!(merge_extracted_items(&mut proj, &pairs), 1);
        save_project_atomic_in(&base, &proj).unwrap();
        let (_, expected_tgt) = resolve_project_langs(&proj, &start_src, &start_tgt);
        assert_eq!(expected_tgt, "zh-CN");

        // Switch global default target language to English while AI requests are in flight.
        rt.save_ai_global_prefs("ja".into(), "en".into(), "galgame".into(), String::new(), None)
            .unwrap();
        let (cur_def_src, cur_def_tgt) = rt.get_default_langs();
        let (_, cur_tgt) = resolve_project_langs(&proj, &cur_def_src, &cur_def_tgt);
        assert_eq!(cur_tgt, "en");

        // 1. Single entry writeback must reject stale zh-CN result.
        let single_res = apply_single_entry_guarded(
            &mut proj,
            "こんにちは",
            "你好".into(),
            None,
            10,
            true,
            None,
            &expected_tgt,
            &cur_tgt,
        );
        assert!(single_res.is_err());

        // 2. Batch writeback using re-read global default must skip stale zh-CN result.
        let chunk = [BatchTranslateItem {
            index: 0,
            original: "こんにちは".into(),
            context: "dialogue".into(),
        }];
        let out = BatchTranslateOutput {
            translations: HashMap::from([(0, "你好".into())]),
            warnings: HashMap::new(),
        };
        let (b_ok, b_fail, b_skip, b_delta, _) = apply_batch_chunk_guarded_in(
            &base,
            pid,
            "Inherit",
            &chunk,
            &out,
            None,
            Some((&expected_tgt, &cur_def_src, &cur_def_tgt)),
        )
        .unwrap();
        assert_eq!((b_ok, b_fail, b_skip, b_delta.len()), (0, 0, 1, 0));

        // 3. Realtime writeback using re-read global default must skip stale zh-CN result.
        let (r_done, r_delta, _) = apply_realtime_batch_guarded_in(
            &base,
            pid,
            "Inherit",
            &pairs,
            &out,
            Some((&expected_tgt, &cur_def_src, &cur_def_tgt)),
        )
        .unwrap();
        assert_eq!((r_done, r_delta.len()), (0, 0));

        let after = load_or_create_project_in(&base, pid, "Inherit").unwrap();
        assert_eq!(after.entries[0].translated, "");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn recheck_dictionary_failure_preserves_previous_entries() {
        let sessions = SessionManager::new();
        let (send, mut recv) = tokio::sync::mpsc::channel::<Vec<u8>>(4);
        let (reply, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(4);
        let sid = sessions.register_channels("fixture", send, rx).await;
        let target: HashMap<String, String> = (0..501)
            .map(|i| (format!("key{i}"), format!("text{i}")))
            .collect();
        let mut active = Map::from_iter([("old".to_string(), json!("previous"))]);
        let mut staged: Option<(String, Map<String, Value>)> = None;
        let sync = TranslationRuntime::push_dictionary_to_session(&sessions, &sid, &target);
        tokio::pin!(sync);
        let mut chunks = 0;
        let mut saw_abort = false;
        let result = loop {
            tokio::select! {
                result = &mut sync => break result,
                Some(raw) = recv.recv() => {
                    let req: Value = serde_json::from_slice(&raw).unwrap();
                    assert_eq!(req["method"], "translation.setEntries");
                    let params = &req["params"];
                    let resp = if params["abort"] == true {
                        saw_abort = true;
                        staged = None;
                        json!({"jsonrpc":"2.0","id":req["id"],"result":{"ok":true,"aborted":true,"dictSize":active.len()}})
                    } else {
                        chunks += 1;
                        if chunks == 2 {
                            json!({"jsonrpc":"2.0","id":req["id"],
                                "error":{"code":-32603,"message":"fixture: second chunk failed"}})
                        } else if params["staged"] == true || params["commit"] == true {
                            let tx_id = params["txId"].as_str().unwrap_or("").to_string();
                            let stage_err = if params["replace"] == true {
                                staged = Some((tx_id, Map::new()));
                                None
                            } else if let Some((ref cur_tx, _)) = staged {
                                if cur_tx != &tx_id {
                                    Some("translation.setEntries staged txId mismatch")
                                } else {
                                    None
                                }
                            } else {
                                Some("translation.setEntries staged transaction not initialized")
                            };
                            if let Some(msg) = stage_err {
                                json!({"jsonrpc":"2.0","id":req["id"],"error":{"code":-32602,"message":msg}})
                            } else {
                                if let Some((_, ref mut buf)) = staged {
                                    buf.extend(params["entries"].as_object().unwrap().clone());
                                }
                                if params["commit"] == true {
                                    active = staged.take().unwrap().1;
                                }
                                json!({"jsonrpc":"2.0","id":req["id"],"result":{"ok":true,"dictSize":active.len()}})
                            }
                        } else {
                            if params["replace"] == true {
                                active.clear();
                            }
                            active.extend(params["entries"].as_object().unwrap().clone());
                            json!({"jsonrpc":"2.0","id":req["id"],"result":{"ok":true,"dictSize":active.len()}})
                        }
                    };
                    reply.send(serde_json::to_vec(&resp).unwrap()).await.unwrap();
                }
            }
        };
        assert!(result.unwrap_err().contains("second chunk failed"));
        assert!(saw_abort, "expected best-effort abort after chunk failure");
        assert!(staged.is_none());
        assert_eq!((active.contains_key("old"), active.len()), (true, 1));
    }

    #[tokio::test]
    async fn push_dictionary_multi_batch_commits_atomically_on_final_chunk() {
        let sessions = SessionManager::new();
        let (send, mut recv) = tokio::sync::mpsc::channel::<Vec<u8>>(4);
        let (reply, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(4);
        let sid = sessions.register_channels("fixture", send, rx).await;
        let target: HashMap<String, String> = (0..501)
            .map(|i| (format!("key{i}"), format!("text{i}")))
            .collect();
        let mut active = Map::from_iter([("old".to_string(), json!("previous"))]);
        let mut staged: Option<(String, Map<String, Value>)> = None;
        let sync = TranslationRuntime::push_dictionary_to_session(&sessions, &sid, &target);
        tokio::pin!(sync);
        let mut saw_mid_active_preserved = false;
        let result = loop {
            tokio::select! {
                result = &mut sync => break result,
                Some(raw) = recv.recv() => {
                    let req: Value = serde_json::from_slice(&raw).unwrap();
                    assert_eq!(req["method"], "translation.setEntries");
                    let params = &req["params"];
                    let tx_id = params["txId"].as_str().unwrap_or("").to_string();
                    assert!(!tx_id.is_empty());
                    if params["replace"] == true {
                        staged = Some((tx_id.clone(), Map::new()));
                    } else if let Some((ref cur_tx, _)) = staged {
                        assert_eq!(cur_tx, &tx_id);
                    } else {
                        panic!("staged continuation arrived without replace:true init");
                    }
                    staged.as_mut().unwrap().1.extend(params["entries"].as_object().unwrap().clone());
                    if params["commit"] == true {
                        active = staged.take().unwrap().1;
                    } else {
                        assert_eq!((active.contains_key("old"), active.len()), (true, 1));
                        saw_mid_active_preserved = true;
                    }
                    let resp = json!({"jsonrpc":"2.0","id":req["id"],"result":{"ok":true,"dictSize":active.len()}});
                    reply.send(serde_json::to_vec(&resp).unwrap()).await.unwrap();
                }
            }
        };
        assert_eq!(result.unwrap(), 501);
        assert!(saw_mid_active_preserved);
        assert!(!active.contains_key("old"));
        assert_eq!(active.len(), 501);
    }

    #[tokio::test]
    async fn session_locks_serialize_same_session_without_blocking_other_sessions() {
        let rt = TranslationRuntime::new();
        let lock_a1 = rt.session_lock("sess-a").await;
        let lock_a2 = rt.session_lock("sess-a").await;
        let lock_b = rt.session_lock("sess-b").await;
        assert!(Arc::ptr_eq(&lock_a1, &lock_a2));
        assert!(!Arc::ptr_eq(&lock_a1, &lock_b));
        let _guard_a = lock_a1.lock().await;
        assert!(lock_a2.try_lock().is_err(), "same session must serialize");
        assert!(lock_b.try_lock().is_ok(), "different session must not block");
    }

    #[test]
    fn ai_config_mutations_do_not_mutate_memory_when_save_fails() {
        let base = std::env::temp_dir().join(format!(
            "okm_test_ai_swap_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).unwrap();
        let cfg_path = base.join("ai_providers.json");
        let rt = TranslationRuntime::new_with_path(cfg_path.clone());
        rt.save_ai_global_prefs("ja".into(), "zh-CN".into(), "galgame".into(), String::new(), None)
            .unwrap();
        // Replace target file with a directory to force save_atomic failure.
        std::fs::remove_file(&cfg_path).unwrap();
        std::fs::create_dir_all(&cfg_path).unwrap();

        assert!(rt
            .save_ai_global_prefs("en".into(), "en".into(), "general".into(), "x".into(), Some(false))
            .is_err());
        assert_eq!(rt.get_default_langs(), ("ja".to_string(), "zh-CN".to_string()));
        assert!(rt.set_active_ai_provider(Some("nonexistent".into())).is_err());
        assert!(rt.get_ai_settings_public().unwrap().active_provider_id.is_none());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[tokio::test]
    async fn configure_failure_after_dict_switch_restores_previous_dict_and_reports_resync_if_rollback_fails() {
        // Case 1: translation.configure fails -> best-effort rollback restores previous project's dictionary.
        let sessions = SessionManager::new();
        let (send, mut recv) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
        let (reply, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
        let sid = sessions.register_channels("fixture-rb", send, rx).await;

        let prev_dict = HashMap::from([("old_a".to_string(), "旧A".to_string())]);
        let next_dict = HashMap::from([
            ("new_1".to_string(), "新1".to_string()),
            ("new_2".to_string(), "新2".to_string()),
        ]);
        let mut active = Map::from_iter([("old_a".to_string(), json!("旧A"))]);

        let fut = TranslationRuntime::push_and_configure_with_rollback(
            &sessions,
            &sid,
            &next_dict,
            Some(&prev_dict),
        );
        tokio::pin!(fut);
        let res = loop {
            tokio::select! {
                r = &mut fut => break r,
                Some(raw) = recv.recv() => {
                    let req: Value = serde_json::from_slice(&raw).unwrap();
                    let resp = match req["method"].as_str().unwrap_or("") {
                        "translation.setEntries" => {
                            let params = &req["params"];
                            if params["replace"] == true {
                                active.clear();
                            }
                            active.extend(params["entries"].as_object().unwrap().clone());
                            json!({"jsonrpc":"2.0","id":req["id"],"result":{"ok":true,"dictSize":active.len()}})
                        }
                        "translation.configure" => {
                            json!({"jsonrpc":"2.0","id":req["id"],"error":{"code":-32000,"message":"configure failed"}})
                        }
                        other => panic!("unexpected rpc {other}"),
                    };
                    reply.send(serde_json::to_vec(&resp).unwrap()).await.unwrap();
                }
            }
        };
        let (err_msg, needs_resync) = res.unwrap_err();
        assert!(err_msg.contains("configure failed"));
        assert!(!needs_resync, "clean rollback should not flag resync-needed");
        assert_eq!(active.len(), 1);
        assert_eq!(active.get("old_a"), Some(&json!("旧A")));

        // Case 2: translation.configure fails AND rollback setEntries fails -> flags needs_resync=true.
        let sessions2 = SessionManager::new();
        let (send2, mut recv2) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
        let (reply2, rx2) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
        let sid2 = sessions2.register_channels("fixture-rb-fail", send2, rx2).await;

        let mut set_calls = 0usize;
        let fut2 = TranslationRuntime::push_and_configure_with_rollback(
            &sessions2,
            &sid2,
            &next_dict,
            Some(&prev_dict),
        );
        tokio::pin!(fut2);
        let res2 = loop {
            tokio::select! {
                r = &mut fut2 => break r,
                Some(raw) = recv2.recv() => {
                    let req: Value = serde_json::from_slice(&raw).unwrap();
                    let resp = match req["method"].as_str().unwrap_or("") {
                        "translation.setEntries" => {
                            set_calls += 1;
                            if set_calls == 1 {
                                json!({"jsonrpc":"2.0","id":req["id"],"result":{"ok":true,"dictSize":2}})
                            } else {
                                json!({"jsonrpc":"2.0","id":req["id"],"error":{"code":-32000,"message":"rollback broken"}})
                            }
                        }
                        "translation.configure" => {
                            json!({"jsonrpc":"2.0","id":req["id"],"error":{"code":-32000,"message":"configure failed"}})
                        }
                        other => panic!("unexpected rpc {other}"),
                    };
                    reply2.send(serde_json::to_vec(&resp).unwrap()).await.unwrap();
                }
            }
        };
        let (err_msg2, needs_resync2) = res2.unwrap_err();
        assert!(needs_resync2, "failed rollback must flag resync-needed");
        assert!(err_msg2.contains("请重新同步词典"), "{err_msg2}");
    }

    #[tokio::test]
    async fn followup_lost_commit_ack_restores_dictionary_or_flags_resync() {
        let sessions = SessionManager::new();
        let (send, mut recv) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
        let (reply, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
        let sid = sessions.register_channels("lost-ack", send, rx).await;
        let old = HashMap::from([("old".to_string(), "previous".to_string())]);
        let next: HashMap<String, String> = (0..501)
            .map(|i| (format!("key{i}"), format!("text{i}")))
            .collect();
        let mut active = Map::from_iter([("old".to_string(), json!("previous"))]);
        let mut staged = Map::new();
        let mut dropped = false;
        let fut = TranslationRuntime::push_and_configure_with_rollback(&sessions, &sid, &next, Some(&old));
        tokio::pin!(fut);
        let result = loop {
            tokio::select! {
                result = &mut fut => break result,
                Some(raw) = recv.recv() => {
                    let req: Value = serde_json::from_slice(&raw).unwrap();
                    let p = &req["params"];
                    if req["method"] == "translation.setEntries" {
                        if p["abort"] == true {
                            staged.clear();
                        } else if p["staged"] == true {
                            if p["replace"] == true { staged.clear(); }
                            staged.extend(p["entries"].as_object().unwrap().clone());
                            if p["commit"] == true {
                                active = std::mem::take(&mut staged);
                                if !dropped {
                                    dropped = true;
                                    continue; // Published, but the reply never reaches the caller.
                                }
                            }
                        } else {
                            if p["replace"] == true { active.clear(); }
                            active.extend(p["entries"].as_object().unwrap().clone());
                        }
                    }
                    let resp = json!({"jsonrpc":"2.0","id":req["id"],"result":{
                        "ok":true,"dictSize":active.len(),"committed":p["commit"]==true
                    }});
                    reply.send(serde_json::to_vec(&resp).unwrap()).await.unwrap();
                }
            }
        };
        assert!(dropped);
        if let Err((message, needs_resync)) = result {
            let restored = active.len() == 1 && active.get("old") == Some(&json!("previous"));
            assert!(
                restored || needs_resync,
                "lost commit ack: {message}, active={}, restored={restored}, resync={needs_resync}",
                active.len()
            );
        } else {
            assert_eq!(active.len(), next.len());
        }
    }

    #[tokio::test]
    async fn post_swap_errors_and_prev_load_failure_rollback_or_flag_resync() {
        let old = HashMap::from([("old".to_string(), "旧".to_string())]);
        let single_next = HashMap::from([("new".to_string(), "新".to_string())]);
        let multi_next: HashMap<String, String> = (0..501)
            .map(|i| (format!("k{i}"), format!("v{i}")))
            .collect();

        // 1) Single-batch replace gets post-swap Rpc error (e.g. refresh hook threw after swap):
        //    attempts rollback; when rollback succeeds, restores old dict cleanly.
        {
            let sessions = SessionManager::new();
            let (send, mut recv) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
            let (reply, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
            let sid = sessions.register_channels("single-post-swap", send, rx).await;
            let mut active = Map::from_iter([("old".to_string(), json!("旧"))]);
            let mut calls = 0usize;
            let fut = TranslationRuntime::push_and_configure_with_rollback(
                &sessions,
                &sid,
                &single_next,
                Some(&old),
            );
            tokio::pin!(fut);
            let res = loop {
                tokio::select! {
                    r = &mut fut => break r,
                    Some(raw) = recv.recv() => {
                        let req: Value = serde_json::from_slice(&raw).unwrap();
                        let p = &req["params"];
                        calls += 1;
                        if p["replace"] == true { active.clear(); }
                        active.extend(p["entries"].as_object().unwrap().clone());
                        let resp = if calls == 1 {
                            json!({"jsonrpc":"2.0","id":req["id"],"error":{"code":-32000,"message":"refresh hook failed after swap"}})
                        } else {
                            json!({"jsonrpc":"2.0","id":req["id"],"result":{"ok":true,"dictSize":active.len()}})
                        };
                        reply.send(serde_json::to_vec(&resp).unwrap()).await.unwrap();
                    }
                }
            };
            let (_msg, needs_resync) = res.unwrap_err();
            assert!(!needs_resync, "successful rollback after single-batch post-swap error should not flag resync");
            assert_eq!(active.len(), 1);
            assert_eq!(active.get("old"), Some(&json!("旧")));
        }

        // 2) Multi-batch explicit pre-swap staged rejection on commit chunk does NOT trigger rollback or needs_resync.
        {
            let sessions = SessionManager::new();
            let (send, mut recv) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
            let (reply, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
            let sid = sessions.register_channels("pre-swap-reject", send, rx).await;
            let mut set_calls = 0usize;
            let fut = TranslationRuntime::push_and_configure_with_rollback(
                &sessions,
                &sid,
                &multi_next,
                Some(&old),
            );
            tokio::pin!(fut);
            let res = loop {
                tokio::select! {
                    r = &mut fut => break r,
                    Some(raw) = recv.recv() => {
                        let req: Value = serde_json::from_slice(&raw).unwrap();
                        let p = &req["params"];
                        let resp = if p["abort"] == true {
                            json!({"jsonrpc":"2.0","id":req["id"],"result":{"ok":true,"aborted":true}})
                        } else {
                            set_calls += 1;
                            if p["commit"] == true {
                                json!({"jsonrpc":"2.0","id":req["id"],"error":{"code":-32602,"message":"translation.setEntries staged txId mismatch"}})
                            } else {
                                json!({"jsonrpc":"2.0","id":req["id"],"result":{"ok":true,"staged":true}})
                            }
                        };
                        reply.send(serde_json::to_vec(&resp).unwrap()).await.unwrap();
                    }
                }
            };
            let (msg, needs_resync) = res.unwrap_err();
            assert!(msg.contains("staged txId mismatch"));
            assert!(!needs_resync, "pre-swap staged rejection must not flag resync");
            assert_eq!(set_calls, 2, "must not push rollback after explicit pre-swap staged rejection");
        }

        // 3) PrevDictRollback::LoadFailed flags needs_resync on BOTH post-swap push error AND configure failure.
        {
            let sessions = SessionManager::new();
            let (send, mut recv) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
            let (reply, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
            let sid = sessions.register_channels("prev-load-fail", send, rx).await;
            let fut = TranslationRuntime::push_and_configure_with_rollback_inner(
                &sessions,
                &sid,
                &single_next,
                PrevDictRollback::LoadFailed("disk corrupt".into()),
            );
            tokio::pin!(fut);
            let res = loop {
                tokio::select! {
                    r = &mut fut => break r,
                    Some(raw) = recv.recv() => {
                        let req: Value = serde_json::from_slice(&raw).unwrap();
                        let resp = if req["method"] == "translation.setEntries" {
                            json!({"jsonrpc":"2.0","id":req["id"],"result":{"ok":true,"dictSize":1}})
                        } else {
                            json!({"jsonrpc":"2.0","id":req["id"],"error":{"code":-32000,"message":"configure failed"}})
                        };
                        reply.send(serde_json::to_vec(&resp).unwrap()).await.unwrap();
                    }
                }
            };
            let (msg, needs_resync) = res.unwrap_err();
            assert!(needs_resync, "prev_dict load failure must flag needs_resync");
            assert!(msg.contains("disk corrupt") && msg.contains("请重新同步词典"), "{msg}");
        }

        // 4) Single-batch replace fails AND rollback also fails -> flags needs_resync=true.
        {
            let sessions = SessionManager::new();
            let (send, mut recv) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
            let (reply, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
            let sid = sessions.register_channels("rb-fail-both", send, rx).await;
            let fut = TranslationRuntime::push_and_configure_with_rollback(
                &sessions,
                &sid,
                &single_next,
                Some(&old),
            );
            tokio::pin!(fut);
            let res = loop {
                tokio::select! {
                    r = &mut fut => break r,
                    Some(raw) = recv.recv() => {
                        let req: Value = serde_json::from_slice(&raw).unwrap();
                        let resp = json!({"jsonrpc":"2.0","id":req["id"],"error":{"code":-32000,"message":"rpc boom"}});
                        reply.send(serde_json::to_vec(&resp).unwrap()).await.unwrap();
                    }
                }
            };
            let (msg, needs_resync) = res.unwrap_err();
            assert!(needs_resync, "failed rollback after post-swap push error must flag needs_resync");
            assert!(msg.contains("请重新同步词典"), "{msg}");
        }
    }

    #[tokio::test]
    async fn sync_session_dict_resync_flag_tracks_project_binding_and_retry_failures() {
        let rt = TranslationRuntime::new();
        let sessions = SessionManager::new();
        let (send, mut recv) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
        let (reply, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
        let sid = sessions.register_channels("resync-sm", send, rx).await;

        let run_id = rt.next_realtime_run_id.fetch_add(1, Ordering::Relaxed);
        rt.realtime_sessions.lock().await.insert(
            sid.clone(),
            RealtimeSessionHandle {
                run_id,
                cancel: Arc::new(AtomicBool::new(false)),
                clear_lookahead: Arc::new(AtomicBool::new(false)),
                clear_preload: Arc::new(AtomicBool::new(false)),
                title: "Proj A".into(),
                extra_glossary_path: None,
                status: RealtimeTranslationStatus {
                    session_id: sid.clone(),
                    project_id: "proj-a".into(),
                    mode: RealtimeMode::LocalPlusAi,
                    provider_id: None,
                    provider_name: None,
                    ai_paused: false,
                    needs_resync: true,
                    dict_size: 1,
                    hit_count: 0,
                    miss_count: 0,
                    captured_count: 0,
                    ai_translated_count: 0,
                    last_error: Some("上次词典切换结果不确定，请重新同步词典".into()),
                },
            },
        );

        assert!(rt.is_realtime_run_resync_paused(&sid, run_id).await);

        let dict_small = HashMap::from([("a".to_string(), "甲".to_string())]);
        let dict_multi: HashMap<String, String> = (0..501)
            .map(|i| (format!("k{i}"), format!("v{i}")))
            .collect();

        // 1) Cross-project manual sync (proj-b) succeeds, MUST NOT clear proj-a's needs_resync or last_error!
        {
            let fut = rt.apply_sync_session_dict_unlocked(None, &sessions, &sid, "proj-b", &dict_small);
            tokio::pin!(fut);
            let res = loop {
                tokio::select! {
                    r = &mut fut => break r,
                    Some(raw) = recv.recv() => {
                        let req: Value = serde_json::from_slice(&raw).unwrap();
                        let resp = json!({"jsonrpc":"2.0","id":req["id"],"result":{"ok":true,"dictSize":1}});
                        reply.send(serde_json::to_vec(&resp).unwrap()).await.unwrap();
                    }
                }
            };
            assert_eq!(res.unwrap(), 1);
            let st = rt.get_realtime_status(&sid).await.unwrap();
            assert!(st.needs_resync, "cross-project sync must NOT clear needs_resync");
            assert!(st.last_error.is_some());
        }

        // 2) Same-project retry failure on pre-swap chunk 0 MUST preserve needs_resync = true!
        {
            let fut = rt.apply_sync_session_dict_unlocked(None, &sessions, &sid, "proj-a", &dict_multi);
            tokio::pin!(fut);
            let res = loop {
                tokio::select! {
                    r = &mut fut => break r,
                    Some(raw) = recv.recv() => {
                        let req: Value = serde_json::from_slice(&raw).unwrap();
                        let resp = if req["params"]["abort"] == true {
                            json!({"jsonrpc":"2.0","id":req["id"],"result":{"ok":true,"aborted":true}})
                        } else {
                            json!({"jsonrpc":"2.0","id":req["id"],"error":{"code":-32000,"message":"chunk 0 error"}})
                        };
                        reply.send(serde_json::to_vec(&resp).unwrap()).await.unwrap();
                    }
                }
            };
            assert!(res.is_err());
            let st = rt.get_realtime_status(&sid).await.unwrap();
            assert!(st.needs_resync, "same-project retry failure must preserve needs_resync=true");
        }

        // 3) Matching-project sync (proj-a) succeeds -> clears needs_resync & last_error and unpauses!
        {
            let fut = rt.apply_sync_session_dict_unlocked(None, &sessions, &sid, "proj-a", &dict_small);
            tokio::pin!(fut);
            let res = loop {
                tokio::select! {
                    r = &mut fut => break r,
                    Some(raw) = recv.recv() => {
                        let req: Value = serde_json::from_slice(&raw).unwrap();
                        let resp = json!({"jsonrpc":"2.0","id":req["id"],"result":{"ok":true,"dictSize":1}});
                        reply.send(serde_json::to_vec(&resp).unwrap()).await.unwrap();
                    }
                }
            };
            assert_eq!(res.unwrap(), 1);
            let st = rt.get_realtime_status(&sid).await.unwrap();
            assert!(!st.needs_resync, "matching-project sync success must clear needs_resync");
            assert!(st.last_error.is_none());
            assert!(!rt.is_realtime_run_resync_paused(&sid, run_id).await);
        }

        // 4) Subsequent sync failure with active_may_have_changed=true sets needs_resync=true again!
        {
            let fut = rt.apply_sync_session_dict_unlocked(None, &sessions, &sid, "proj-a", &dict_small);
            tokio::pin!(fut);
            let res = loop {
                tokio::select! {
                    r = &mut fut => break r,
                    Some(raw) = recv.recv() => {
                        let req: Value = serde_json::from_slice(&raw).unwrap();
                        let resp = json!({"jsonrpc":"2.0","id":req["id"],"error":{"code":-32000,"message":"refresh threw"}});
                        reply.send(serde_json::to_vec(&resp).unwrap()).await.unwrap();
                    }
                }
            };
            assert!(res.unwrap_err().contains("请重新同步词典"));
            let st = rt.get_realtime_status(&sid).await.unwrap();
            assert!(st.needs_resync, "uncertain sync failure must set needs_resync=true");
            assert!(st.last_error.as_deref().unwrap_or("").contains("请重新同步词典"));
        }
    }

    #[tokio::test]
    async fn memory_reclamation_prunes_project_entry_revisions_and_idle_session_locks_safely() {
        let rt = TranslationRuntime::new();

        // 1) bump_project_generation reclaims only target project's entry_revisions, preserving others.
        rt.bump_entry_revisions("proj-a", ["orig1", "orig2"]);
        rt.bump_entry_revisions("proj-b", ["other1"]);
        assert!(rt.current_entry_revision("proj-a", "orig1") > 0);
        assert!(rt.current_entry_revision("proj-b", "other1") > 0);
        assert_eq!(rt.entry_revisions.lock().unwrap().len(), 3);

        let gen_a = rt.bump_project_generation("proj-a");
        assert_eq!(gen_a, 1);
        assert_eq!(rt.current_entry_revision("proj-a", "orig1"), 0);
        assert_eq!(rt.current_entry_revision("proj-a", "orig2"), 0);
        assert!(
            rt.current_entry_revision("proj-b", "other1") > 0,
            "bumping proj-a must not clear proj-b revisions"
        );
        assert_eq!(rt.entry_revisions.lock().unwrap().len(), 1);

        // 2) Realtime dequeue rejects stale queued item across generation bump even when rev resets to 0 (ABA).
        let mut queued_revs: HashMap<String, (u64, u64)> = HashMap::new();
        let mut in_flight: HashSet<String> = HashSet::new();
        let old_gen = 0;
        queued_revs.insert("orig1".into(), (old_gen, 0));
        queued_revs.insert("fresh".into(), (gen_a, 0));
        in_flight.insert("orig1".into());
        in_flight.insert("fresh".into());

        let (valid_pairs, expected_revs) = filter_queued_realtime_batch(
            vec![
                ("orig1".into(), "message".into()),
                ("fresh".into(), "message".into()),
            ],
            rt.current_project_generation("proj-a"),
            &mut queued_revs,
            &mut in_flight,
            |orig| rt.current_entry_revision("proj-a", orig),
        );
        assert_eq!(valid_pairs, vec![("fresh".to_string(), "message".to_string())]);
        assert_eq!(expected_revs.get("fresh"), Some(&0));
        assert!(!expected_revs.contains_key("orig1"));
        assert!(
            !in_flight.contains("orig1"),
            "rejected stale queued item must be removed from in_flight"
        );
        assert!(in_flight.contains("fresh"));

        // 3) stop_session prunes session_locks when no other holder exists, and preserves lock while held.
        let lock_idle = rt.session_lock("sess-idle").await;
        drop(lock_idle);
        assert!(rt.session_locks.lock().await.contains_key("sess-idle"));
        rt.stop_session("sess-idle").await;
        assert!(
            !rt.session_locks.lock().await.contains_key("sess-idle"),
            "idle session lock must be reclaimed on stop_session"
        );

        let external_holder = rt.session_lock("sess-busy").await;
        rt.stop_session("sess-busy").await;
        assert!(
            rt.session_locks.lock().await.contains_key("sess-busy"),
            "session lock with active external Arc holder must not be pruned prematurely"
        );
        drop(external_holder);
        rt.prune_session_lock_if_idle("sess-busy", None).await;
        assert!(
            !rt.session_locks.lock().await.contains_key("sess-busy"),
            "session lock must be reclaimed once last external holder drops"
        );
    }

    #[tokio::test]
    async fn off_to_active_resync_tracking_poller_guard_and_session_lock_reclamation() {
        let rt = TranslationRuntime::new();
        let sessions = SessionManager::new();
        let (send, mut recv) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
        let (reply, rx) = tokio::sync::mpsc::channel::<Vec<u8>>(8);
        let sid = sessions.register_channels("off-resync", send, rx).await;

        let next_dict = HashMap::from([("k1".to_string(), "v1".to_string())]);

        // 1) Off -> Active configure failure attempts rollback (configure off + clear dict);
        //    when rollback succeeds, game is clean and needs_resync=false.
        {
            let mut active = Map::new();
            let mut enabled = false;
            let fut = TranslationRuntime::push_and_configure_with_rollback_inner(
                &sessions,
                &sid,
                &next_dict,
                PrevDictRollback::FromOff,
            );
            tokio::pin!(fut);
            let res = loop {
                tokio::select! {
                    r = &mut fut => break r,
                    Some(raw) = recv.recv() => {
                        let req: Value = serde_json::from_slice(&raw).unwrap();
                        let resp = match req["method"].as_str().unwrap_or("") {
                            "translation.setEntries" => {
                                if req["params"]["replace"] == true {
                                    active.clear();
                                }
                                active.extend(req["params"]["entries"].as_object().unwrap().clone());
                                json!({"jsonrpc":"2.0","id":req["id"],"result":{"ok":true,"dictSize":active.len()}})
                            }
                            "translation.configure" => {
                                if req["params"]["enabled"] == true {
                                    json!({"jsonrpc":"2.0","id":req["id"],"error":{"code":-32000,"message":"enable failed"}})
                                } else {
                                    enabled = false;
                                    json!({"jsonrpc":"2.0","id":req["id"],"result":{"ok":true}})
                                }
                            }
                            other => panic!("unexpected rpc {other}"),
                        };
                        reply.send(serde_json::to_vec(&resp).unwrap()).await.unwrap();
                    }
                }
            };
            let (msg, needs_resync) = res.unwrap_err();
            assert!(msg.contains("enable failed"));
            assert!(!needs_resync, "clean Off->Active rollback must not flag needs_resync");
            assert!(!enabled && active.is_empty(), "Off->Active rollback must clear active dict");
        }

        // 2) Off -> Active post-swap push failure returns needs_resync=true; recording it inserts
        //    a mode=Off placeholder with needs_resync=true so UI & get_realtime_status surface it.
        {
            let fut = TranslationRuntime::push_and_configure_with_rollback_inner(
                &sessions,
                &sid,
                &next_dict,
                PrevDictRollback::FromOff,
            );
            tokio::pin!(fut);
            let res = loop {
                tokio::select! {
                    r = &mut fut => break r,
                    Some(raw) = recv.recv() => {
                        let req: Value = serde_json::from_slice(&raw).unwrap();
                        let resp = json!({"jsonrpc":"2.0","id":req["id"],"error":{"code":-32000,"message":"post-swap boom"}});
                        reply.send(serde_json::to_vec(&resp).unwrap()).await.unwrap();
                    }
                }
            };
            let (err_msg, needs_resync) = res.unwrap_err();
            assert!(needs_resync);
            rt.record_needs_resync_unlocked(
                None,
                &sid,
                ResyncFallbackMeta {
                    project_id: "proj-off",
                    title: "Proj Off",
                    provider_id: None,
                    provider_name: None,
                    extra_glossary_path: None,
                },
                &err_msg,
            )
            .await;

            let st = rt.get_realtime_status(&sid).await.expect("placeholder status must exist");
            assert_eq!(st.mode, RealtimeMode::Off);
            assert_eq!(st.project_id, "proj-off");
            assert!(st.needs_resync);
            assert!(st.last_error.as_deref().unwrap_or("").contains("请重新同步词典"));

            // Cross-project sync must NOT clear the Off placeholder's needs_resync
            let fut_other =
                rt.apply_sync_session_dict_unlocked(None, &sessions, &sid, "proj-other", &next_dict);
            tokio::pin!(fut_other);
            let res_other = loop {
                tokio::select! {
                    r = &mut fut_other => break r,
                    Some(raw) = recv.recv() => {
                        let req: Value = serde_json::from_slice(&raw).unwrap();
                        let resp = json!({"jsonrpc":"2.0","id":req["id"],"result":{"ok":true,"dictSize":1}});
                        reply.send(serde_json::to_vec(&resp).unwrap()).await.unwrap();
                    }
                }
            };
            assert_eq!(res_other.unwrap(), 1);
            assert!(rt.get_realtime_status(&sid).await.unwrap().needs_resync);

            // Matching-project sync clears and removes the Off placeholder handle cleanly
            let fut_match =
                rt.apply_sync_session_dict_unlocked(None, &sessions, &sid, "proj-off", &next_dict);
            tokio::pin!(fut_match);
            let res_match = loop {
                tokio::select! {
                    r = &mut fut_match => break r,
                    Some(raw) = recv.recv() => {
                        let req: Value = serde_json::from_slice(&raw).unwrap();
                        let resp = json!({"jsonrpc":"2.0","id":req["id"],"result":{"ok":true,"dictSize":1}});
                        reply.send(serde_json::to_vec(&resp).unwrap()).await.unwrap();
                    }
                }
            };
            assert_eq!(res_match.unwrap(), 1);
            assert!(
                rt.get_realtime_status(&sid).await.is_none(),
                "matching sync on mode=Off resync placeholder should remove placeholder cleanly"
            );
        }

        // 3) Poller status updates: join_set must not clobber fresh dict_size from sync_session_dict,
        //    and in-flight pollCaptured must not overwrite dict_size/emit once needs_resync=true.
        {
            let run_id = rt.next_realtime_run_id.fetch_add(1, Ordering::Relaxed);
            rt.realtime_sessions.lock().await.insert(
                sid.clone(),
                RealtimeSessionHandle {
                    run_id,
                    cancel: Arc::new(AtomicBool::new(false)),
                    clear_lookahead: Arc::new(AtomicBool::new(false)),
                    clear_preload: Arc::new(AtomicBool::new(false)),
                    title: "Proj A".into(),
                    extra_glossary_path: None,
                    status: RealtimeTranslationStatus {
                        session_id: sid.clone(),
                        project_id: "proj-a".into(),
                        mode: RealtimeMode::LocalPlusAi,
                        provider_id: None,
                        provider_name: None,
                        ai_paused: false,
                        needs_resync: false,
                        dict_size: 420,
                        hit_count: 5,
                        miss_count: 1,
                        captured_count: 2,
                        ai_translated_count: 0,
                        last_error: None,
                    },
                },
            );

            // join_set completion preserves dict_size=420 updated by sync_session_dict
            let after_join = rt
                .update_poller_join_status(&sid, run_id, 3, false, None)
                .await
                .unwrap();
            assert_eq!(after_join.dict_size, 420);
            assert_eq!(after_join.ai_translated_count, 3);

            // Flip needs_resync=true; an in-flight pollCaptured returning dict_size=501 must be ignored
            rt.record_needs_resync_unlocked(
                None,
                &sid,
                ResyncFallbackMeta {
                    project_id: "proj-a",
                    title: "Proj A",
                    provider_id: None,
                    provider_name: None,
                    extra_glossary_path: None,
                },
                "推送词典结果不确定，请重新同步词典",
            )
            .await;

            let suppressed = rt
                .update_poller_poll_status(
                    &sid,
                    run_id,
                    PollMetricsUpdate {
                        dict_size: 501,
                        hit_count: 99,
                        miss_count: 88,
                        captured_added: 4,
                    },
                    Some("transient capture error".into()),
                )
                .await
                .unwrap();
            assert!(suppressed.is_none(), "poll status update must be suppressed while needs_resync=true");
            let st_paused = rt.get_realtime_status(&sid).await.unwrap();
            assert_eq!(st_paused.dict_size, 420, "dict_size must not be clobbered by in-flight poll");
            assert!(st_paused.needs_resync);
            assert!(st_paused.last_error.as_deref().unwrap_or("").contains("请重新同步词典"));

            // join_set completing while needs_resync=true must NOT clear last_error
            let after_join_paused = rt
                .update_poller_join_status(&sid, run_id, 1, false, None)
                .await
                .unwrap();
            assert!(after_join_paused.needs_resync);
            assert!(after_join_paused.last_error.as_deref().unwrap_or("").contains("请重新同步词典"));

            rt.stop_session(&sid).await;
        }

        // 4) sync_session_dict_with_app on an inactive session must not leak session_locks
        {
            let res = rt
                .sync_session_dict_with_app(
                    None,
                    &sessions,
                    "sess-inactive-sync",
                    "__nonexistent_unit_test_proj__",
                    "UnitTest",
                    None,
                )
                .await;
            assert!(res.is_err()); // session not registered -> SessionNotFound (pre-swap, no placeholder)
            assert!(
                !rt.session_locks.lock().await.contains_key("sess-inactive-sync"),
                "inactive sync_session_dict_with_app must prune idle session_lock"
            );
        }
    }

    #[test]
    fn lookahead_persistence_respects_locked_deleted_and_never_writes_untranslated() {
        let base = std::env::temp_dir().join(format!(
            "okm_rt_la_persist_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let pid = "proj-la-persist";
        let mut proj = load_or_create_project_in(&base, pid, "Lookahead Persist").unwrap();
        proj.entries.push(TranslationEntry {
            original: "LockedLine".into(),
            translated: String::new(),
            context: "message".into(),
            status: TranslationStatus::Untranslated,
            locked: true,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "ExistingUntranslated".into(),
            translated: String::new(),
            context: "message".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        save_project_atomic_in(&base, &proj).unwrap();

        let mut queues = RealtimeTranslationQueues::default();
        let mut deleted = HashSet::new();
        deleted.insert("ManuallyDeletedLine".to_string());

        // Enqueue lookahead items (must NOT touch project JSON!)
        let _hits = queues.enqueue_lookahead_items(
            &proj,
            &[
                ("LockedLine".into(), "message".into(), 1),
                ("ManuallyDeletedLine".into(), "message".into(), 1),
                ("BrandNewLookahead".into(), "message".into(), 1),
                ("CancelledLookahead".into(), "message".into(), 2),
                ("ExistingUntranslated".into(), "message".into(), 2),
            ],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &deleted,
            |_| 0,
        );
        // Locked & manually deleted must never even be queued
        assert_eq!(queues.pending_lookahead_near.len(), 3);
        let on_disk_before = load_or_create_project_in(&base, pid, "Lookahead Persist").unwrap();
        assert_eq!(
            on_disk_before.entries.len(),
            2,
            "queued lookahead items must NOT be written into project JSON"
        );

        // Simulate user deleting ExistingUntranslated BEFORE AI returns
        let mut proj_after_del = load_or_create_project_in(&base, pid, "Lookahead Persist").unwrap();
        proj_after_del
            .entries
            .retain(|e| e.original != "ExistingUntranslated");
        save_project_atomic_in(&base, &proj_after_del).unwrap();

        let (kind, raw_batch) = queues.pop_next_batch(false, true, 10, 12).unwrap();
        assert_eq!(kind, RealtimeBatchKind::LookaheadNear);
        let (valid, expected_revs) = queues.validate_for_dispatch(raw_batch, 0, &deleted, |_| 0);
        assert_eq!(valid.len(), 3);

        // Only BrandNewLookahead gets a translation; CancelledLookahead is omitted from AI output;
        // ExistingUntranslated existed at queue time (allow_insert_on_save=false) and was deleted.
        let mut out = BatchTranslateOutput::default();
        out.translations.insert(0, "全新预翻译译文".into());
        out.translations.insert(2, "不应复活的译文".into());

        let cur_revs: HashMap<String, u64> = valid
            .iter()
            .map(|it| (it.original.clone(), 0))
            .collect();
        let (added, updated, delta, total) = apply_realtime_batch_items_guarded_in(
            &base,
            pid,
            "Lookahead Persist",
            &valid,
            &out,
            None,
            Some((&expected_revs, &cur_revs)),
            Some(&deleted),
        )
        .unwrap();
        assert_eq!(added, 1);
        assert_eq!(updated, 0);
        assert_eq!(total, 2); // LockedLine + BrandNewLookahead
        assert_eq!(
            delta.get("BrandNewLookahead").and_then(|v| v.as_str()),
            Some("全新预翻译译文")
        );
        assert!(!delta.contains_key("CancelledLookahead"));
        assert!(!delta.contains_key("ExistingUntranslated"));

        let reloaded = load_or_create_project_in(&base, pid, "Lookahead Persist").unwrap();
        assert!(reloaded.entries.iter().any(|e| {
            e.original == "BrandNewLookahead"
                && e.translated == "全新预翻译译文"
                && e.status == TranslationStatus::Machine
        }));
        assert!(!reloaded
            .entries
            .iter()
            .any(|e| e.original == "CancelledLookahead" || e.original == "ExistingUntranslated"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn deleted_entry_stays_suppressed_for_lookahead_but_translates_when_recaptured_live() {
        let base = std::env::temp_dir().join(format!(
            "okm_rt_del_live_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let pid = "proj-del-live";
        let rt = TranslationRuntime::new_with_path(base.join("ai.json"));
        let mut proj = load_or_create_project_in(&base, pid, "DelLive").unwrap();
        save_project_atomic_in(&base, &proj).unwrap();

        // User deletes "RetryLine" in workbench -> tombstone + revision bump
        rt.mark_deleted_originals(pid, ["RetryLine"]);
        rt.bump_entry_revisions(pid, ["RetryLine"]);
        let stale_rev_before_del = 0u64;
        let rev_after_del = rt.current_entry_revision(pid, "RetryLine");
        assert_ne!(stale_rev_before_del, rev_after_del);

        // Lookahead sees "RetryLine" -> must remain skipped
        let mut queues = RealtimeTranslationQueues::default();
        let del_snap = rt.snapshot_deleted_originals(pid);
        queues.enqueue_lookahead_items(
            &proj,
            &[("RetryLine".into(), "message".into(), 1)],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &del_snap,
            |o| rt.current_entry_revision(pid, o),
        );
        assert!(queues.pending_lookahead_near.is_empty());

        // Later, player encounters "RetryLine" LIVE -> merge_extracted_items adds it and unmarks tombstone
        let live_cap = vec![("RetryLine".to_string(), "message".to_string())];
        let added = merge_extracted_items(&mut proj, &live_cap);
        assert_eq!(added, 1);
        save_project_atomic_in(&base, &proj).unwrap();
        rt.unmark_deleted_originals(pid, live_cap.iter().map(|(o, _)| o.as_str()));

        // A stale pre-delete in-flight lookahead batch (expected_rev = 0) must STILL be rejected by rev_ok!
        let stale_item = vec![QueuedRealtimeItem {
            original: "RetryLine".into(),
            context: "message".into(),
            allow_insert_on_save: true,
        }];
        let mut stale_out = BatchTranslateOutput::default();
        stale_out.translations.insert(0, "过期预翻译".into());
        let stale_exp = HashMap::from([("RetryLine".to_string(), stale_rev_before_del)]);
        let cur_revs = HashMap::from([("RetryLine".to_string(), rev_after_del)]);
        let del_after_live = rt.snapshot_deleted_originals(pid);
        let (sa, su, _, _) = apply_realtime_batch_items_guarded_in(
            &base,
            pid,
            "DelLive",
            &stale_item,
            &stale_out,
            None,
            Some((&stale_exp, &cur_revs)),
            Some(&del_after_live),
        )
        .unwrap();
        assert_eq!(sa + su, 0, "stale pre-delete lookahead batch must still be rejected by revision check");

        // Fresh live batch (expected_rev = rev_after_del) succeeds and persists cleanly!
        queues.enqueue_live_captured(
            &proj,
            &live_cap,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |o| rt.current_entry_revision(pid, o),
        );
        let (kind, raw) = queues.pop_next_batch(false, true, 10, 12).unwrap();
        assert_eq!(kind, RealtimeBatchKind::LiveDialogue);
        let (valid, exp_revs) = queues.validate_for_dispatch(raw, 0, &del_after_live, |o| {
            rt.current_entry_revision(pid, o)
        });
        assert_eq!(valid.len(), 1);
        let mut live_out = BatchTranslateOutput::default();
        live_out.translations.insert(0, "重新实时翻译".into());
        let (la, lu, delta, _) = apply_realtime_batch_items_guarded_in(
            &base,
            pid,
            "DelLive",
            &valid,
            &live_out,
            None,
            Some((&exp_revs, &cur_revs)),
            Some(&del_after_live),
        )
        .unwrap();
        assert_eq!(la, 0);
        assert_eq!(lu, 1);
        assert_eq!(delta.get("RetryLine").and_then(|v| v.as_str()), Some("重新实时翻译"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn tiered_lookahead_queues_prioritize_live_promote_and_cancel_stale_branches() {
        let proj = TranslationProject::new("proj-tiers", "Tiers");
        let deleted = HashSet::new();
        let mut queues = RealtimeTranslationQueues::default();

        queues.enqueue_preload_items(
            &proj,
            &[
                ("MapLine1".into(), "message".into()),
                ("MapLine2".into(), "message".into()),
                ("PromotedToLive".into(), "message".into()),
            ],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &deleted,
            |_| 0,
        );
        queues.enqueue_lookahead_items(
            &proj,
            &[
                ("Near1".into(), "message".into(), 1),
                ("Near2".into(), "message".into(), 2),
                ("Near3".into(), "message".into(), 3),
                ("Near4".into(), "message".into(), 3),
                ("Far1".into(), "message".into(), 4),
                ("Far2".into(), "message".into(), 8),
                ("MapLine1".into(), "message".into(), 2), // promoted from preload -> near
            ],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &deleted,
            |_| 0,
        );
        assert_eq!(queues.pending_preload.len(), 2); // MapLine1 promoted out

        // Live dialogue capture promotes PromotedToLive out of preload and beats everything
        queues.enqueue_live_captured(
            &proj,
            &[("PromotedToLive".into(), "message".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
        );
        assert_eq!(queues.pending_preload.len(), 1);

        let (k1, b1) = queues.pop_next_batch(false, true, 10, 12).unwrap();
        assert_eq!(k1, RealtimeBatchKind::LiveDialogue);
        assert_eq!(b1[0].original, "PromotedToLive");
        assert!(!b1[0].allow_insert_on_save);

        // Next must be LookaheadNear capped at 3 items FIFO
        let (k2, b2) = queues.pop_next_batch(false, true, 10, 12).unwrap();
        assert_eq!(k2, RealtimeBatchKind::LookaheadNear);
        assert_eq!(b2.len(), 3);
        assert_eq!(b2[0].original, "Near1");
        assert_eq!(b2[1].original, "Near2");
        assert_eq!(b2[2].original, "Near3");

        // Replacing lookahead window drops unsent Near4, MapLine1, Far1, Far2 cleanly
        queues.enqueue_lookahead_items(
            &proj,
            &[("BranchBLine1".into(), "message".into(), 1)],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &deleted,
            |_| 0,
        );
        assert_eq!(queues.pending_lookahead_near.len(), 1);
        assert_eq!(queues.pending_lookahead_far.len(), 0);
        assert_eq!(queues.pending_lookahead_near[0].original, "BranchBLine1");

        // When bg_slot_available=false, ALL background queues (LookaheadNear, LookaheadFar, Preload)
        // are held back to preserve the live slot, while LiveDialogue still pops immediately.
        assert!(queues.pop_next_batch(false, false, 10, 12).is_none());
        let (k3, b3) = queues.pop_next_batch(false, true, 10, 12).unwrap();
        assert_eq!(k3, RealtimeBatchKind::LookaheadNear);
        assert_eq!(b3[0].original, "BranchBLine1");
        let (k4, b4) = queues.pop_next_batch(false, true, 10, 12).unwrap();
        assert_eq!(k4, RealtimeBatchKind::Preload);
        assert_eq!(b4[0].original, "MapLine2");
    }

    #[test]
    fn live_waiting_inflight_catchup_flips_silent_push_to_false() {
        let proj = TranslationProject::new("proj-catchup", "CatchUp");
        let deleted = HashSet::new();
        let mut queues = RealtimeTranslationQueues::default();

        // Dispatch a LookaheadNear batch containing two lines
        queues.enqueue_lookahead_items(
            &proj,
            &[
                ("FutureLine1".into(), "message".into(), 1),
                ("FutureLine2".into(), "message".into(), 2),
            ],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &deleted,
            |_| 0,
        );
        let (kind, raw_batch) = queues.pop_next_batch(false, true, 10, 12).unwrap();
        assert_eq!(kind, RealtimeBatchKind::LookaheadNear);
        assert!(kind.is_background());
        let (valid_batch, _) = queues.validate_for_dispatch(raw_batch, 0, &deleted, |_| 0);
        assert_eq!(valid_batch.len(), 2);

        // Before live catches up, completing a pure background batch pushes silently
        let mut pure_delta = Map::new();
        pure_delta.insert("FutureLine1".into(), Value::String("未来台词1".into()));
        assert!(should_push_realtime_set_entries_silently(
            kind,
            &HashSet::new(),
            &pure_delta
        ));

        // Player clicks ahead and displays FutureLine1 while the LookaheadNear batch is still in-flight!
        let _hits = queues.enqueue_live_captured(
            &proj,
            &[("FutureLine1".into(), "message".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
        );
        assert!(
            queues.pending_dialogue.is_empty(),
            "in-flight item must not be double-queued"
        );
        assert!(
            queues.live_waiting_inflight.contains("FutureLine1"),
            "caught-up in-flight line must be recorded in live_waiting_inflight"
        );

        // Batch returns -> finish_dispatched clears both sets and reports FutureLine1
        let caught_up = queues.finish_dispatched(&valid_batch);
        assert!(caught_up.contains("FutureLine1"));
        assert!(queues.live_waiting_inflight.is_empty());
        assert!(queues.dispatched_in_flight.is_empty());

        // Because FutureLine1 is in delta, silent push MUST flip to false for immediate screen redraw!
        assert!(!should_push_realtime_set_entries_silently(
            kind,
            &caught_up,
            &pure_delta
        ));

        // If FutureLine1 was NOT in delta (only unrelated background line returned), stay silent!
        let mut other_delta = Map::new();
        other_delta.insert("FutureLine2".into(), Value::String("未来台词2".into()));
        assert!(should_push_realtime_set_entries_silently(
            kind,
            &caught_up,
            &other_delta
        ));

        // LiveDialogue / LiveUi are NEVER silent even with empty caught_up set
        assert!(!should_push_realtime_set_entries_silently(
            RealtimeBatchKind::LiveDialogue,
            &HashSet::new(),
            &pure_delta
        ));
        assert!(!should_push_realtime_set_entries_silently(
            RealtimeBatchKind::LiveUi,
            &HashSet::new(),
            &pure_delta
        ));

        // Multiline-to-subline catch-up (e.g. MV/MZ or RGSS Game_Message#add capturing "Multi1"
        // while joined "Multi1\nMulti2" is in-flight in a LookaheadNear batch):
        queues.enqueue_lookahead_items(
            &proj,
            &[("Multi1\nMulti2".into(), "Game_Message".into(), 1)],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &deleted,
            |_| 0,
        );
        let (mkind, mraw) = queues.pop_next_batch(false, true, 10, 12).unwrap();
        assert_eq!(mkind, RealtimeBatchKind::LookaheadNear);
        let (mvalid, _) = queues.validate_for_dispatch(mraw, 0, &deleted, |_| 0);
        let _ = queues.enqueue_live_captured(
            &proj,
            &[("Multi1".into(), "Game_Message".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
        );
        assert!(
            queues.live_waiting_inflight.contains("Multi1"),
            "subline of in-flight multiline lookahead block must be recorded in live_waiting_inflight"
        );
        let m_caught = queues.finish_dispatched(&mvalid);
        assert!(m_caught.contains("Multi1"));
        assert!(queues.live_waiting_inflight.is_empty());
        let mut split_delta = Map::new();
        split_delta.insert("Multi1\nMulti2".into(), Value::String("译1\n译2".into()));
        split_delta.insert("Multi1".into(), Value::String("译1".into()));
        split_delta.insert("Multi2".into(), Value::String("译2".into()));
        assert!(
            !should_push_realtime_set_entries_silently(mkind, &m_caught, &split_delta),
            "multiline lookahead batch yielding caught-up subline in delta must flip silent to false"
        );
        let mut unsplit_delta = Map::new();
        unsplit_delta.insert("Multi1\nMulti2".into(), Value::String("合并译文".into()));
        assert!(
            should_push_realtime_set_entries_silently(mkind, &m_caught, &unsplit_delta),
            "if multiline output could not split into the caught-up subline, keep background silent"
        );
    }

    #[test]
    fn single_concurrency_caps_bg_batches_and_dialogue_priority_covers_all_engines() {
        // Single-concurrency (Ollama / SakuraLLM local GPU) caps background batches tightly
        assert_eq!(realtime_bg_batch_limits(1, 1), (3, 3));
        assert_eq!(realtime_bg_batch_limits(1, 4), (4, 4));
        assert_eq!(realtime_bg_batch_limits(1, 12), (5, 6));
        assert_eq!(realtime_bg_batch_limits(1, 30), (5, 6));

        // Multi-concurrency allows larger background throughput
        assert_eq!(realtime_bg_batch_limits(2, 2), (6, 8));
        assert_eq!(realtime_bg_batch_limits(2, 10), (10, 10));
        assert_eq!(realtime_bg_batch_limits(3, 25), (12, 15));

        // LookaheadNear is classified as background so max_concurrent >= 2 always reserves 1 live slot
        assert!(RealtimeBatchKind::LookaheadNear.is_background());
        assert!(RealtimeBatchKind::LookaheadFar.is_background());
        assert!(RealtimeBatchKind::Preload.is_background());
        assert!(!RealtimeBatchKind::LiveDialogue.is_background());
        assert!(!RealtimeBatchKind::LiveUi.is_background());

        // Short unpunctuated dialogue across all 5 engines must route to pending_dialogue
        for (line, ctx) in [
            ("はい", "Window_Base.escape"),
            ("了解", "Window_Base.escape_expanded"),
            ("わかった", "Window_Message.refresh"),
            ("うん", "Game_Message.add"),
            ("そうか", "Game_Message"),
            ("次へ", "tyrano.button"),
            ("行く", "tyrano.link"),
            ("うん", "window"),
            ("主人公", "window.expanded"),
            ("ハロルド", "window.actorName"),
            ("テレーゼ", "window.partyName"),
            ("了解", "srpg.message"),
            ("戦う", "srpg.choice"),
            ("勇者", "srpg.speaker"),
            ("帝国軍が国境を越えた！", "srpg.screenTop"),
            ("仲間が駆けつけた。", "srpg.screenBottom"),
        ] {
            assert!(
                is_realtime_dialogue_priority(line, ctx),
                "expected dialogue priority for ({line:?}, {ctx:?})"
            );
        }

        // Short UI labels on generic draw/screen hooks must stay in pending_ui
        for (label, ctx) in [
            ("Start", "renpy.text"),
            ("Options", "renpy.screen"),
            ("HP", "drawText"),
            ("Attack", "Window_Base.draw_text"),
            ("Save", "tyrano.ptext"),
            ("LV", "srpg.drawText"),
            ("Turn 1", "srpg.screenTop"),
        ] {
            assert!(
                !is_realtime_dialogue_priority(label, ctx),
                "expected UI priority for ({label:?}, {ctx:?})"
            );
        }

        // Standalone names/speakers & UI buttons must not pollute the 3-line recent dialogue prompt context
        assert!(is_realtime_recent_context_eligible("わかった", "message"));
        assert!(!is_realtime_recent_context_eligible("勇者", "speaker"));
        assert!(!is_realtime_recent_context_eligible("ハロルド", "window.actorName"));
        assert!(!is_realtime_recent_context_eligible("テレーゼ", "window.partyName"));
        assert!(!is_realtime_recent_context_eligible("次へ", "tyrano.button"));
    }

    #[tokio::test]
    async fn ai_paused_disables_agent_lookahead_and_sync_respects_paused_or_local_only() {
        let dir = std::env::temp_dir().join(format!(
            "okm_rt_ai_paused_la_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let rt = TranslationRuntime::new_with_path(dir.join("ai_providers.json"));
        rt.save_ai_global_prefs_with_lookahead(
            "ja".into(),
            "zh-CN".into(),
            "rpg".into(),
            String::new(),
            Some(true),
            Some(LookaheadPreset::Aggressive),
            Some(true),
        )
        .unwrap();

        let sessions = SessionManager::new();
        let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(16);
        let (in_tx, in_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(16);
        let sid = sessions.register_channels("test", out_tx, in_rx).await;

        let captured = Arc::new(Mutex::new(Vec::<Value>::new()));
        let fail_next_configure = Arc::new(AtomicBool::new(false));
        let cap_cl = Arc::clone(&captured);
        let fail_cl = Arc::clone(&fail_next_configure);
        let responder = tokio::spawn(async move {
            while let Some(raw) = out_rx.recv().await {
                if let Ok(req) = serde_json::from_slice::<okm_protocol::JsonRpcRequest>(&raw) {
                    if req.method == "translation.configure"
                        && fail_cl.swap(false, Ordering::Relaxed)
                    {
                        let err = okm_protocol::JsonRpcResponse::err(
                            req.id,
                            -32000,
                            "transient scene load timeout",
                            None,
                        );
                        let _ = in_tx.send(serde_json::to_vec(&err).unwrap()).await;
                        continue;
                    }
                    if req.method == "translation.configure" {
                        cap_cl.lock().unwrap().push(req.params);
                    }
                    let resp = okm_protocol::JsonRpcResponse::ok(req.id, json!({ "ok": true }));
                    let _ = in_tx.send(serde_json::to_vec(&resp).unwrap()).await;
                }
            }
        });

        let clear_la = Arc::new(AtomicBool::new(false));
        let clear_pre = Arc::new(AtomicBool::new(false));
        rt.realtime_sessions.lock().await.insert(
            sid.clone(),
            RealtimeSessionHandle {
                run_id: 7,
                cancel: Arc::new(AtomicBool::new(false)),
                clear_lookahead: Arc::clone(&clear_la),
                clear_preload: Arc::clone(&clear_pre),
                title: "PausedTest".into(),
                extra_glossary_path: None,
                status: RealtimeTranslationStatus {
                    session_id: sid.clone(),
                    project_id: "p-pause".into(),
                    mode: RealtimeMode::LocalPlusAi,
                    provider_id: None,
                    provider_name: None,
                    ai_paused: true,
                    needs_resync: false,
                    dict_size: 10,
                    hit_count: 0,
                    miss_count: 0,
                    captured_count: 0,
                    ai_translated_count: 0,
                    last_error: Some("fatal".into()),
                },
            },
        );

        // Stale run_id must NOT send translation.configure
        assert!(!rt.pause_agent_lookahead_for_run(&sessions, &sid, 6).await);
        // Active paused run_id MUST send lookahead=off, depth=0, preloadScene=false while keeping local translation enabled
        assert!(rt.pause_agent_lookahead_for_run(&sessions, &sid, 7).await);
        // Subsequent sync_lookahead_to_active_sessions while ai_paused=true must keep lookahead disabled
        rt.sync_lookahead_to_active_sessions(
            &sessions,
            Some("p-pause"),
            Some((Some(LookaheadPreset::Aggressive), Some(true))),
        )
        .await;
        assert!(clear_la.swap(false, Ordering::Relaxed));
        assert!(clear_pre.swap(false, Ordering::Relaxed));

        // LocalOnly mode with ai_paused=false must also keep lookahead & preload disabled on sync
        {
            let mut guard = rt.realtime_sessions.lock().await;
            let h = guard.get_mut(&sid).unwrap();
            h.status.ai_paused = false;
            h.status.mode = RealtimeMode::LocalOnly;
        }
        rt.sync_lookahead_to_active_sessions(
            &sessions,
            Some("p-pause"),
            Some((Some(LookaheadPreset::Aggressive), Some(true))),
        )
        .await;

        // If ai_paused triggers while needs_resync=true, pause_agent_lookahead_for_run defers,
        // and apply_sync_session_dict_unlocked MUST reconcile translation.configure with lookahead OFF
        // immediately once needs_resync clears!
        {
            let mut guard = rt.realtime_sessions.lock().await;
            let h = guard.get_mut(&sid).unwrap();
            h.status.mode = RealtimeMode::LocalPlusAi;
            h.status.ai_paused = true;
            h.status.needs_resync = true;
        }
        assert!(
            !rt.pause_agent_lookahead_for_run(&sessions, &sid, 7).await,
            "must skip configure while needs_resync=true"
        );
        let resync_dict = HashMap::from([("Hello".to_string(), "你好".to_string())]);
        let synced = rt
            .apply_sync_session_dict_unlocked(None, &sessions, &sid, "p-pause", &resync_dict)
            .await
            .unwrap();
        assert_eq!(synced, 1);
        assert!(clear_la.swap(false, Ordering::Relaxed));
        assert!(clear_pre.swap(false, Ordering::Relaxed));

        // Transient IPC failure on pause_agent_lookahead_for_run returns false so poller keeps retry pending,
        // and succeeds cleanly on the subsequent retry!
        fail_next_configure.store(true, Ordering::Relaxed);
        assert!(
            !rt.pause_agent_lookahead_for_run(&sessions, &sid, 7).await,
            "transient IPC error must return false so poller retains retry state"
        );
        assert!(
            rt.pause_agent_lookahead_for_run(&sessions, &sid, 7).await,
            "subsequent retry must succeed and disable agent lookahead"
        );

        sessions.disconnect_session(&sid).await;
        responder.abort();
        let _ = responder.await;

        let calls = captured.lock().unwrap();
        assert_eq!(calls.len(), 5);
        for (idx, call) in calls.iter().enumerate() {
            assert_eq!(call["enabled"], true, "call #{idx} must keep local translation enabled");
            assert_eq!(call["captureUntranslated"], true, "call #{idx} must keep live capture enabled");
            assert_eq!(call["lookaheadPreset"], "off", "call #{idx} must disable lookahead");
            assert_eq!(call["lookaheadDepth"], 0, "call #{idx} must set depth=0");
            assert_eq!(call["lookaheadBranchPeek"], 0, "call #{idx} must set branchPeek=0");
            assert_eq!(call["preloadScene"], false, "call #{idx} must disable preloadScene");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn lookahead_live_config_sync_and_deleted_tombstone_lifecycle() {
        let dir = std::env::temp_dir().join(format!(
            "okm_rt_la_sync_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let rt = TranslationRuntime::new_with_path(dir.join("ai_providers.json"));

        // Deleted originals tombstone lifecycle
        rt.mark_deleted_originals("p1", ["DelA", "DelB"]);
        assert!(rt.snapshot_deleted_originals("p1").contains("DelA"));
        rt.unmark_deleted_originals("p1", ["DelA"]);
        assert!(!rt.snapshot_deleted_originals("p1").contains("DelA"));
        assert!(rt.snapshot_deleted_originals("p1").contains("DelB"));
        rt.clear_deleted_originals("p1");
        assert!(rt.snapshot_deleted_originals("p1").is_empty());

        // Global defaults vs per-game override + LocalOnly forces lookahead off
        assert_eq!(
            rt.resolve_effective_lookahead(None, None),
            LookaheadRuntimeConfig {
                preset: LookaheadPreset::Balanced,
                preload_scene: false,
            }
        );
        rt.save_ai_global_prefs_with_lookahead(
            "ja".into(),
            "zh-CN".into(),
            "rpg".into(),
            String::new(),
            Some(true),
            Some(LookaheadPreset::Aggressive),
            Some(true),
        )
        .unwrap();
        assert_eq!(
            rt.resolve_effective_lookahead(None, None),
            LookaheadRuntimeConfig {
                preset: LookaheadPreset::Aggressive,
                preload_scene: true,
            }
        );
        assert_eq!(
            rt.resolve_effective_lookahead(Some(LookaheadPreset::Light), Some(false)),
            LookaheadRuntimeConfig {
                preset: LookaheadPreset::Light,
                preload_scene: false,
            }
        );
        assert_eq!(
            rt.resolve_effective_lookahead(Some(LookaheadPreset::Aggressive), Some(true))
                .effective_for_mode(RealtimeMode::LocalOnly),
            LookaheadRuntimeConfig::off()
        );

        // Live sync pushes translation.configure with resolved effective settings
        let sessions = SessionManager::new();
        let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(16);
        let (in_tx, in_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(16);
        let sid = sessions.register_channels("test", out_tx, in_rx).await;

        let clear_la_flag = Arc::new(AtomicBool::new(false));
        let clear_pre_flag = Arc::new(AtomicBool::new(false));
        rt.realtime_sessions.lock().await.insert(
            sid.clone(),
            RealtimeSessionHandle {
                run_id: 1,
                cancel: Arc::new(AtomicBool::new(false)),
                clear_lookahead: Arc::clone(&clear_la_flag),
                clear_preload: Arc::clone(&clear_pre_flag),
                title: "P1".into(),
                extra_glossary_path: None,
                status: RealtimeTranslationStatus {
                    session_id: sid.clone(),
                    project_id: "p1".into(),
                    mode: RealtimeMode::LocalPlusAi,
                    provider_id: None,
                    provider_name: None,
                    ai_paused: false,
                    needs_resync: false,
                    dict_size: 0,
                    hit_count: 0,
                    miss_count: 0,
                    captured_count: 0,
                    ai_translated_count: 0,
                    last_error: None,
                },
            },
        );

        let captured_params = Arc::new(Mutex::new(Vec::<Value>::new()));
        let cap_cl = Arc::clone(&captured_params);
        let responder = tokio::spawn(async move {
            while let Some(raw) = out_rx.recv().await {
                if let Ok(req) = serde_json::from_slice::<okm_protocol::JsonRpcRequest>(&raw) {
                    if req.method == "translation.configure" {
                        cap_cl.lock().unwrap().push(req.params);
                    }
                    let resp = okm_protocol::JsonRpcResponse::ok(req.id, json!({ "ok": true }));
                    let _ = in_tx.send(serde_json::to_vec(&resp).unwrap()).await;
                }
            }
        });

        rt.sync_lookahead_to_active_sessions(
            &sessions,
            Some("p1"),
            Some((Some(LookaheadPreset::Light), Some(false))),
        )
        .await;
        assert!(!clear_la_flag.load(Ordering::Relaxed));
        assert!(
            clear_pre_flag.swap(false, Ordering::Relaxed),
            "disabling preload live must trip backend clear_preload flag"
        );
        rt.sync_lookahead_to_active_sessions(
            &sessions,
            Some("p1"),
            Some((Some(LookaheadPreset::Off), Some(false))),
        )
        .await;
        assert!(
            clear_la_flag.swap(false, Ordering::Relaxed),
            "setting lookahead preset to Off live must trip backend clear_lookahead flag"
        );
        sessions.disconnect_session(&sid).await;
        responder.abort();
        let _ = responder.await;

        let calls = captured_params.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0]["lookaheadPreset"], "light");
        assert_eq!(calls[0]["lookaheadDepth"], 5);
        assert_eq!(calls[0]["lookaheadBranchPeek"], 0);
        assert_eq!(calls[0]["preloadScene"], false);
        assert_eq!(calls[1]["lookaheadPreset"], "off");
        assert_eq!(calls[1]["lookaheadDepth"], 0);

        // Recent dialogue context ring must never duplicate or scramble when re-receiving 2-line snapshot
        let mut ring: VecDeque<PreviousContextLine> = VecDeque::with_capacity(3);
        push_recent_dialogue_context(&mut ring, "LineA", "台词A");
        push_recent_dialogue_context(&mut ring, "LineB", "台词B");
        push_recent_dialogue_context(&mut ring, "LineA", "台词A");
        push_recent_dialogue_context(&mut ring, "LineB", "台词B_updated");
        assert_eq!(ring.len(), 2);
        assert_eq!(ring[0].original, "LineA");
        assert_eq!(ring[1].original, "LineB");
        assert_eq!(ring[1].translated, "台词B_updated");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn all_writeback_paths_enforce_tiered_control_code_rejection() {
        let base = std::env::temp_dir().join(format!(
            "okm_tiered_wb_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).unwrap();
        let pid = "proj_tiered";
        let orig_crit = "共に冒険をしている少女。\n\\n[1]に絶大な信頼を置いている。";
        let bad_crit = "一同冒险的少女。\n\\n对[1]抱有极大的信赖。";
        let orig_warn = "まだ\\.続く\\^";
        let warn_tr = "还在继续";

        let mut proj = TranslationProject::new(pid, "Tiered");
        proj.entries.push(TranslationEntry {
            original: orig_crit.into(),
            translated: String::new(),
            context: "drawTextEx".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: orig_warn.into(),
            translated: String::new(),
            context: "message".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        save_project_atomic_in(&base, &proj).unwrap();

        // 1. Single-entry writeback rejects critical control-code corruption, accepts non-fatal timing warning
        let single_err = apply_single_entry_guarded(
            &mut proj,
            orig_crit,
            bad_crit.into(),
            Some("关键控制符丢失或损坏: \\n[1]".into()),
            2,
            true,
            None,
            "zh-CN",
            "zh-CN",
        );
        assert!(single_err.is_err(), "single-entry must reject corrupted \\n[1]");

        let single_warn_ok = apply_single_entry_guarded(
            &mut proj,
            orig_warn,
            warn_tr.into(),
            check_control_token_mismatch(orig_warn, warn_tr),
            2,
            true,
            None,
            "zh-CN",
            "zh-CN",
        )
        .unwrap();
        assert_eq!(single_warn_ok.translated, warn_tr);
        assert!(single_warn_ok.warning.is_some());

        // 2. Batch writeback rejects critical corruption (fail=1, ok=1) while keeping non-fatal warning entry
        let chunk = vec![
            BatchTranslateItem {
                index: 0,
                original: orig_crit.into(),
                context: "drawTextEx".into(),
            },
            BatchTranslateItem {
                index: 1,
                original: orig_warn.into(),
                context: "message".into(),
            },
        ];
        let mut out = BatchTranslateOutput::default();
        out.translations.insert(0, bad_crit.into());
        out.translations.insert(1, warn_tr.into());
        out.warnings
            .insert(1, check_control_token_mismatch(orig_warn, warn_tr).unwrap());

        let (b_ok, b_fail, b_skip, b_delta, _) =
            apply_batch_chunk_and_save_in(&base, pid, "Tiered", &chunk, &out).unwrap();
        assert_eq!((b_ok, b_fail, b_skip), (1, 1, 0));
        assert!(!b_delta.contains_key(orig_crit));
        assert_eq!(b_delta.get(orig_warn).and_then(|v| v.as_str()), Some(warn_tr));

        // 3. Realtime writeback rejects critical corruption while keeping non-fatal warning entry
        let rt_items = vec![
            QueuedRealtimeItem {
                original: orig_crit.into(),
                context: "drawTextEx".into(),
                allow_insert_on_save: true,
            },
            QueuedRealtimeItem {
                original: "待って\\|！".into(),
                context: "message".into(),
                allow_insert_on_save: true,
            },
        ];
        let mut rt_out = BatchTranslateOutput::default();
        rt_out.translations.insert(0, bad_crit.into());
        rt_out.translations.insert(1, "等等！".into());
        rt_out
            .warnings
            .insert(1, check_control_token_mismatch("待って\\|！", "等等！").unwrap());

        let (r_added, r_updated, r_delta, _) = apply_realtime_batch_items_guarded_in(
            &base,
            pid,
            "Tiered",
            &rt_items,
            &rt_out,
            None,
            None,
            None,
        )
        .unwrap();
        assert_eq!((r_added, r_updated), (1, 0));
        assert!(!r_delta.contains_key(orig_crit));
        assert_eq!(r_delta.get("待って\\|！").and_then(|v| v.as_str()), Some("等等！"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn audit24_realtime_delta_keeps_the_explicit_translation_for_a_subline() {
        let base = std::env::temp_dir().join(format!(
            "okm_audit24_delta_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let pid = "audit24";
        let proj = TranslationProject::new(pid, "Delta");
        let single = "Good morning";
        let block = "Good morning\nSee you";
        let mut q = RealtimeTranslationQueues::default();
        q.enqueue_lookahead_items(
            &proj,
            &[(single.into(), "message".into(), 1), (block.into(), "message".into(), 2)],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &HashSet::new(),
            |_| 0,
        );
        let (_, raw) = q.pop_next_batch(true, true, 4, 4).unwrap();
        let (batch, revs) = q.validate_for_dispatch(raw, 0, &HashSet::new(), |_| 0);
        let mut output = BatchTranslateOutput::default();
        for (i, item) in batch.iter().enumerate() {
            let tr = if item.original == single { "早上好" } else { "早安\n回头见" };
            output.translations.insert(i, tr.into());
        }
        let (_, _, delta, _) = apply_realtime_batch_items_guarded_in(
            &base, pid, "Delta", &batch, &output, None, Some((&revs, &revs)), None,
        )
        .unwrap();
        let saved = load_or_create_project_in(&base, pid, "Delta").unwrap();
        let dictionary = to_dictionary_map(&saved);
        assert_eq!(
            delta.get(single).and_then(Value::as_str),
            dictionary.get(single).map(String::as_str),
            "live setEntries disagrees with saved explicit entry",
        );

        // Reverse order (multiline before single line) + locked subline
        let mut proj2 = TranslationProject::new("audit24_rev", "DeltaRev");
        let locked_line = "Locked subline";
        proj2.entries.push(TranslationEntry {
            original: locked_line.into(),
            translated: String::new(),
            context: "message".into(),
            status: TranslationStatus::Untranslated,
            locked: true,
            warning: None,
            updated_at: 1,
        });
        save_project_atomic_in(&base, &proj2).unwrap();
        let rev_batch = vec![
            QueuedRealtimeItem {
                original: "Good morning\nLocked subline".into(),
                context: "message".into(),
                allow_insert_on_save: true,
            },
            QueuedRealtimeItem {
                original: single.into(),
                context: "message".into(),
                allow_insert_on_save: true,
            },
        ];
        let mut rev_out = BatchTranslateOutput::default();
        rev_out.translations.insert(0, "早安\n不应该写入".into());
        rev_out.translations.insert(1, "早上好".into());
        let (_, _, rev_delta, _) = apply_realtime_batch_items_guarded_in(
            &base, "audit24_rev", "DeltaRev", &rev_batch, &rev_out, None, None, None,
        )
        .unwrap();
        assert_eq!(rev_delta.get(single).and_then(Value::as_str), Some("早上好"));
        assert!(!rev_delta.contains_key(locked_line));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn audit24_live_recapture_is_not_lost_while_a_stale_request_is_in_flight() {
        let mut proj = TranslationProject::new("audit24", "Recapture");
        let key = "RetryLine";
        let live = vec![(key.to_string(), "message".to_string())];
        let mut q = RealtimeTranslationQueues::default();
        merge_extracted_items(&mut proj, &live);
        q.enqueue_lookahead_items(
            &proj,
            &[(key.into(), "message".into(), 1)],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &HashSet::new(),
            |_| 0,
        );
        let (_, raw) = q.pop_next_batch(false, true, 5, 5).unwrap();
        let (old, old_revs) = q.validate_for_dispatch(raw, 0, &HashSet::new(), |_| 0);
        assert_eq!(old_revs[key], 0);
        // A workbench deletion increments the revision. Live capture restores the entry
        // and clears the deletion marker before the earlier request returns.
        proj.entries.clear();
        assert_eq!(merge_extracted_items(&mut proj, &live), 1);
        q.enqueue_live_captured(&proj, &live, RealtimeMode::LocalPlusAi, false, 0, |_| 1);
        let caught = q.finish_dispatched(&old);
        // The old response cannot be persisted because its expected revision is 0.
        let fresh = q.pop_next_batch(true, true, 5, 5).map(|(_, raw)| {
            q.validate_for_dispatch(raw, 0, &HashSet::new(), |_| 1).1
        });
        assert_eq!(
            fresh.as_ref().and_then(|revs| revs.get(key)).copied(),
            Some(1),
            "stale response cannot be used; live capture has no replacement: {caught:?}",
        );

        // Post-requeue deletion (rev=2), session clear, and locked entry suppression
        q.clear_all();
        merge_extracted_items(&mut proj, &live);
        q.enqueue_lookahead_items(
            &proj, &[(key.into(), "message".into(), 1)], true, RealtimeMode::LocalPlusAi, false, 0, &HashSet::new(), |_| 0,
        );
        let (_, raw2) = q.pop_next_batch(false, true, 5, 5).unwrap();
        let (old2, _) = q.validate_for_dispatch(raw2, 0, &HashSet::new(), |_| 0);
        q.enqueue_live_captured(&proj, &live, RealtimeMode::LocalPlusAi, false, 0, |_| 1);
        q.finish_dispatched(&old2);
        // Simulate deletion bumping rev to 2 before requeued rev 1 dispatches
        let rejected = q.pop_next_batch(true, true, 5, 5).map(|(_, r)| {
            q.validate_for_dispatch(r, 0, &HashSet::new(), |_| 2).0
        });
        assert!(rejected.unwrap_or_default().is_empty(), "post-requeue stale rev must be rejected");
        // Session clear discards pending requeues
        q.clear_all();
        assert!(q.pop_next_batch(true, true, 5, 5).is_none());

        // Locking, translating, or pausing AI before stale inflight finishes suppresses pending requeue
        for suppress_kind in ["locked", "translated", "ai_paused"] {
            let mut p_sup = TranslationProject::new("audit24_sup", "Suppress");
            merge_extracted_items(&mut p_sup, &live);
            q.enqueue_lookahead_items(
                &p_sup,
                &[(key.into(), "message".into(), 1)],
                true,
                RealtimeMode::LocalPlusAi,
                false,
                0,
                &HashSet::new(),
                |_| 0,
            );
            let (_, r_sup) = q.pop_next_batch(false, true, 5, 5).unwrap();
            let (old_sup, _) = q.validate_for_dispatch(r_sup, 0, &HashSet::new(), |_| 0);
            // Recapture at rev=1 schedules a pending requeue
            q.enqueue_live_captured(&p_sup, &live, RealtimeMode::LocalPlusAi, false, 0, |_| 1);
            // Before stale inflight returns, entry becomes locked / translated / AI paused
            let paused = suppress_kind == "ai_paused";
            if suppress_kind == "locked" {
                p_sup.entries[0].locked = true;
            } else if suppress_kind == "translated" {
                p_sup.entries[0].translated = "已有译文".into();
                p_sup.entries[0].status = TranslationStatus::Reviewed;
            }
            q.enqueue_live_captured(&p_sup, &live, RealtimeMode::LocalPlusAi, paused, 0, |_| 1);
            q.finish_dispatched(&old_sup);
            assert!(
                q.pop_next_batch(true, true, 5, 5).is_none(),
                "pending requeue must be suppressed when {suppress_kind}"
            );
            q.clear_all();
        }
    }

    #[test]
    fn audit24_healed_cache_hit_invalidation_and_save_failure() {
        let base = std::env::temp_dir().join(format!(
            "okm_audit24_heal_cache_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let pid = "heal_cache_proj";
        let rt = TranslationRuntime::new_with_path(base.join("ai.json"));
        let mut proj = TranslationProject::new(pid, "HealCache");
        proj.entries.push(TranslationEntry {
            original: r"\N[1] hello".into(),
            translated: r"\N[1] 你好".into(),
            context: "message".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 10,
        });
        let path = save_project_atomic_in(&base, &proj).unwrap();

        // 1) First pass scans & caches fingerprint (0 healed)
        assert_eq!(
            rt.heal_project_if_needed_in(&base, pid, &mut proj, "test", "load")
                .unwrap(),
            0
        );
        assert!(rt.healed_cache.lock().unwrap().contains_key(pid));

        // 2) Mutate entry in-memory without changing disk/gen/updated_at -> cache hit skips scan
        proj.entries[0].translated = "坏掉了".into();
        assert_eq!(
            rt.heal_project_if_needed_in(&base, pid, &mut proj, "test", "load")
                .unwrap(),
            0
        );
        assert_eq!(proj.entries[0].translated, "坏掉了");

        // 3) Bump project generation -> invalidates cache and heals entry
        rt.bump_project_generation(pid);
        assert_eq!(
            rt.heal_project_if_needed_in(&base, pid, &mut proj, "test", "load")
                .unwrap(),
            1
        );
        assert!(proj.entries[0].translated.is_empty());

        // 4) Save failure must NOT cache fingerprint or claim success
        let pid_fail = "heal_fail_proj";
        let mut bad_proj = TranslationProject::new(pid_fail, "HealFail");
        bad_proj.entries.push(TranslationEntry {
            original: r"\V[1] gold".into(),
            translated: "金币".into(),
            context: "message".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        let fail_path = project_path_in(&base, pid_fail);
        std::fs::create_dir_all(&fail_path).unwrap();
        let err = rt.heal_project_if_needed_in(&base, pid_fail, &mut bad_proj, "test", "load");
        assert!(err.is_err(), "save failure must return Err");
        assert!(
            !rt.healed_cache.lock().unwrap().contains_key(pid_fail),
            "save failure must not populate healed_cache"
        );

        let _ = path;
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn review24_recapture_refreshes_a_queued_but_unsent_live_revision() {
        let mut proj = TranslationProject::new("pending-live", "Pending");
        let mut q = RealtimeTranslationQueues::default();
        let key = "RetryLine";
        let live = vec![(key.to_string(), "message".to_string())];
        assert_eq!(merge_extracted_items(&mut proj, &live), 1);
        q.enqueue_live_captured(&proj, &live, RealtimeMode::LocalPlusAi, false, 0, |_| 0);
        // All worker slots are busy. Delete and recapture before initial dispatch.
        proj.entries.clear();
        assert_eq!(merge_extracted_items(&mut proj, &live), 1);
        q.enqueue_live_captured(&proj, &live, RealtimeMode::LocalPlusAi, false, 0, |_| 1);
        let mut dispatched = Vec::new();
        while let Some((_, raw)) = q.pop_next_batch(true, true, 4, 4) {
            let (valid, revs) = q.validate_for_dispatch(raw, 0, &HashSet::new(), |_| 1);
            if !valid.is_empty() {
                dispatched.push(revs[key]);
                q.finish_dispatched(&valid);
            }
        }
        assert_eq!(dispatched, vec![1], "live recapture was dropped before dispatch");
    }

    #[test]
    fn review24_lookahead_and_preload_refresh_stale_rev_and_allow_insert() {
        let mut proj = TranslationProject::new("la-refresh", "LARefresh");
        let mut q = RealtimeTranslationQueues::default();
        let key = "FutureLine";
        // Seed as existing (allow_insert=false) in live queue at stale rev=0.
        proj.entries.push(TranslationEntry {
            original: key.into(),
            translated: String::new(),
            context: "ui".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        q.enqueue_live_captured(&proj, &[(key.into(), "ui".into())], RealtimeMode::LocalPlusAi, false, 0, |_| 0);
        // Delete from project; fresh lookahead at rev=1 must evict stale live entry and set allow_insert_on_save=true.
        proj.entries.clear();
        q.enqueue_lookahead_items(
            &proj,
            &[(key.into(), "message".into(), 1)],
            false,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &HashSet::new(),
            |_| 1,
        );
        let (_, batch) = q.pop_next_batch(true, true, 4, 4).expect("lookahead batch");
        assert_eq!(batch.len(), 1);
        assert_eq!(batch[0].context, "message");
        assert!(batch[0].allow_insert_on_save);
        assert_eq!(q.queued_revs.get(key).copied(), Some((0, 1)));
        q.finish_dispatched(&batch);

        // Preload refresh on stale queued preload item.
        q.enqueue_preload_items(
            &proj,
            &[(key.into(), "ui".into())],
            false,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &HashSet::new(),
            |_| 2,
        );
        q.enqueue_preload_items(
            &proj,
            &[(key.into(), "message".into())],
            false,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &HashSet::new(),
            |_| 3,
        );
        let (_, pbatch) = q.pop_next_batch(true, true, 4, 4).expect("preload batch");
        assert_eq!(pbatch.len(), 1);
        assert_eq!(pbatch[0].context, "message");
        assert!(pbatch[0].allow_insert_on_save);
        assert_eq!(q.queued_revs.get(key).copied(), Some((0, 3)));
    }

    #[test]
    fn review24_glossary_and_locked_hits_purge_unsent_and_ui_upgrades_to_dialogue() {
        let mut proj = TranslationProject::new("purge-upgrade", "PurgeUpgrade");
        let mut q = RealtimeTranslationQueues::default();

        // 1) Locked hit purges previously queued unsent item.
        let locked_key = "LockedLine";
        q.enqueue_live_captured(
            &proj,
            &[(locked_key.into(), "message".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
        );
        assert!(q.has_in_live(locked_key));
        proj.entries.push(TranslationEntry {
            original: locked_key.into(),
            translated: String::new(),
            context: "message".into(),
            status: TranslationStatus::Untranslated,
            locked: true,
            warning: None,
            updated_at: 1,
        });
        q.enqueue_live_captured(
            &proj,
            &[(locked_key.into(), "message".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 1,
        );
        assert!(!q.has_in_any_pending(locked_key));
        assert!(!q.queued_revs.contains_key(locked_key));

        // 2) Glossary speaker hit purges previously queued unsent item.
        let spk = "Alice";
        q.enqueue_live_captured(
            &proj,
            &[(spk.into(), "ui".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
        );
        assert!(q.has_in_live(spk));
        proj.term_glossary.insert(spk.into(), "爱丽丝".into());
        let hits = q.enqueue_live_captured(
            &proj,
            &[(spk.into(), "speaker".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
        );
        assert_eq!(hits.get(spk).and_then(|v| v.as_str()), Some("爱丽丝"));
        assert!(!q.has_in_any_pending(spk));

        // 3) Same revision promoted from ui -> dialogue upgrades queue tier and context.
        let line = "PromoteMe";
        q.enqueue_live_captured(
            &proj,
            &[(line.into(), "ui".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
        );
        assert_eq!(q.pending_ui.len(), 1);
        assert!(q.pending_dialogue.is_empty());
        q.enqueue_live_captured(
            &proj,
            &[(line.into(), "message".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
        );
        assert!(q.pending_ui.is_empty());
        assert_eq!(q.pending_dialogue.len(), 1);
        assert_eq!(q.pending_dialogue[0].context, "message");
    }

    #[test]
    fn review24_multiline_delta_must_not_invalidate_an_inflight_explicit_line() {
        let base = std::env::temp_dir().join(format!(
            "okm_cross_batch_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let pid = "cross-batch";
        let rt = TranslationRuntime::new_with_path(base.join("ai.json"));
        let mut p = TranslationProject::new(pid, "CrossBatch");
        let mut q = RealtimeTranslationQueues::default();
        let key = "Good morning";
        let block = "Good morning\nSee you";
        let live = vec![(key.to_string(), "message".to_string())];
        q.enqueue_lookahead_items(
            &p,
            &[(block.into(), "message".into(), 1)],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &HashSet::new(),
            |_| 0,
        );
        let (_, raw) = q.pop_next_batch(true, true, 4, 4).unwrap();
        let (bg, bg_revs) = q.validate_for_dispatch(raw, 0, &HashSet::new(), |_| 0);
        // While background translation is running, an independent live request starts.
        assert_eq!(merge_extracted_items(&mut p, &live), 1);
        save_project_atomic_in(&base, &p).unwrap();
        q.enqueue_live_captured(&p, &live, RealtimeMode::LocalPlusAi, false, 0, |_| 0);
        let (_, raw) = q.pop_next_batch(true, true, 4, 4).unwrap();
        let (fg, fg_revs) = q.validate_for_dispatch(raw, 0, &HashSet::new(), |_| 0);
        assert_eq!(fg_revs[key], 0);

        let mut output = BatchTranslateOutput::default();
        output.translations.insert(0, "早安\n回头见".into());
        q.finish_dispatched(&bg);
        let (_, _, delta, _) = apply_realtime_batch_and_bump_revisions_in(
            &rt,
            &base,
            pid,
            "CrossBatch",
            &bg,
            &output,
            None,
            Some((&bg_revs, &bg_revs)),
            None,
        )
        .unwrap();
        assert_eq!(rt.current_entry_revision(pid, key), 0, "derived subline must not bump revision");
        assert_eq!(rt.current_entry_revision(pid, block), 1, "persisted multiline block must bump revision");
        let current = HashMap::from([(key.to_string(), rt.current_entry_revision(pid, key))]);
        output.translations.insert(0, "早上好".into());
        q.finish_dispatched(&fg);
        let (_, updated, _, _) = apply_realtime_batch_and_bump_revisions_in(
            &rt,
            &base,
            pid,
            "CrossBatch",
            &fg,
            &output,
            None,
            Some((&fg_revs, &current)),
            None,
        )
        .unwrap();
        let loaded = load_or_create_project_in(&base, pid, "CrossBatch").unwrap();
        let saved = to_dictionary_map(&loaded);
        let _ = std::fs::remove_dir_all(&base);
        assert_eq!(
            saved.get(key).map(String::as_str),
            Some("早上好"),
            "temporary split={:?}, saved explicit updates={updated}, rev={current:?}",
            delta.get(key)
        );
    }

    #[test]
    fn review24_multiline_both_orders_and_queued_unsent_fg_survives_bg() {
        let base = std::env::temp_dir().join(format!(
            "okm_cross_order_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let pid_fg_first = "fg-first";
        let pid_queued = "queued-survives";
        let rt = TranslationRuntime::new_with_path(base.join("ai.json"));
        let key = "Good morning";
        let block = "Good morning\nSee you";
        let live = vec![(key.to_string(), "message".to_string())];

        // Order: fg -> bg
        let mut p1 = TranslationProject::new(pid_fg_first, "FgFirst");
        assert_eq!(merge_extracted_items(&mut p1, &live), 1);
        save_project_atomic_in(&base, &p1).unwrap();
        let fg_items = vec![QueuedRealtimeItem {
            original: key.into(),
            context: "message".into(),
            allow_insert_on_save: false,
        }];
        let bg_items = vec![QueuedRealtimeItem {
            original: block.into(),
            context: "message".into(),
            allow_insert_on_save: true,
        }];
        let mut fg_out = BatchTranslateOutput::default();
        fg_out.translations.insert(0, "早上好".into());
        let revs0 = HashMap::from([(key.into(), 0), (block.into(), 0)]);
        apply_realtime_batch_and_bump_revisions_in(
            &rt, &base, pid_fg_first, "FgFirst", &fg_items, &fg_out, None, Some((&revs0, &revs0)), None,
        )
        .unwrap();
        let mut bg_out = BatchTranslateOutput::default();
        bg_out.translations.insert(0, "早安\n回头见".into());
        let cur_revs = HashMap::from([
            (key.into(), rt.current_entry_revision(pid_fg_first, key)),
            (block.into(), rt.current_entry_revision(pid_fg_first, block)),
        ]);
        let (_, _, bg_delta, _) = apply_realtime_batch_and_bump_revisions_in(
            &rt, &base, pid_fg_first, "FgFirst", &bg_items, &bg_out, None, Some((&revs0, &cur_revs)), None,
        )
        .unwrap();
        assert!(!bg_delta.contains_key(key), "derived subline must not override explicit fg");
        let loaded1 = load_or_create_project_in(&base, pid_fg_first, "FgFirst").unwrap();
        assert_eq!(to_dictionary_map(&loaded1).get(key).map(String::as_str), Some("早上好"));

        // Queued-unsent fg survives bg completing first (rev stays 0).
        let mut p2 = TranslationProject::new(pid_queued, "QueuedSurvives");
        let mut q2 = RealtimeTranslationQueues::default();
        assert_eq!(merge_extracted_items(&mut p2, &live), 1);
        save_project_atomic_in(&base, &p2).unwrap();
        q2.enqueue_live_captured(&p2, &live, RealtimeMode::LocalPlusAi, false, 0, |k| {
            rt.current_entry_revision(pid_queued, k)
        });
        apply_realtime_batch_and_bump_revisions_in(
            &rt, &base, pid_queued, "QueuedSurvives", &bg_items, &bg_out, None, Some((&revs0, &revs0)), None,
        )
        .unwrap();
        let (_, raw_fg) = q2.pop_next_batch(true, true, 4, 4).expect("queued fg still present");
        let (valid_fg, fg_revs2) = q2.validate_for_dispatch(raw_fg, 0, &HashSet::new(), |k| {
            rt.current_entry_revision(pid_queued, k)
        });
        assert_eq!(valid_fg.len(), 1);
        assert_eq!(fg_revs2[key], 0);
        let cur2 = HashMap::from([(key.into(), rt.current_entry_revision(pid_queued, key))]);
        apply_realtime_batch_and_bump_revisions_in(
            &rt, &base, pid_queued, "QueuedSurvives", &valid_fg, &fg_out, None, Some((&fg_revs2, &cur2)), None,
        )
        .unwrap();
        let loaded2 = load_or_create_project_in(&base, pid_queued, "QueuedSurvives").unwrap();
        assert_eq!(to_dictionary_map(&loaded2).get(key).map(String::as_str), Some("早上好"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn commit3_split_guard_and_hard_preserve_queues_and_heal_fingerprint() {
        let base = std::env::temp_dir().join(format!(
            "okm_commit3_rt_{}_{}",
            std::process::id(),
            now_unix_secs()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let pid = "commit3-rt";
        let ai_path = base.join("ai.json");
        let rt = TranslationRuntime::new_with_path(ai_path);
        let mut proj = TranslationProject::new(pid, "Commit3RT");
        proj.auto_character_names.push("Jill".into());
        proj.entries.push(TranslationEntry {
            original: "Jill".into(),
            translated: String::new(),
            context: "renpy.who".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        save_project_atomic_in(&base, &proj).unwrap();

        // 1. Pass-2 multiline split MUST NOT emit `Jill => 吉尔` into staged_delta
        let block = "Jill\nOnline";
        let items = vec![QueuedRealtimeItem {
            original: block.into(),
            context: "renpy.text".into(),
            allow_insert_on_save: true,
        }];
        let mut trs = HashMap::new();
        trs.insert(0usize, "吉尔\n在线".to_string());
        let out = BatchTranslateOutput {
            translations: trs,
            warnings: HashMap::new(),
        };
        let (_, _, delta, _) = apply_realtime_batch_and_bump_revisions_in(
            &rt,
            &base,
            pid,
            "Commit3RT",
            &items,
            &out,
            None,
            None,
            None,
        )
        .unwrap();
        assert!(!delta.contains_key("Jill"), "Pass-2 split must block Jill => 吉尔");
        assert_eq!(delta.get("Online").and_then(|v| v.as_str()), Some("在线"));

        // 2. enqueue_live_captured / lookahead / preload hard-preserve custom & roster names
        let custom_names = HashSet::from(["Mimikami".into()]);
        let roster = collect_project_character_roster(&proj, &custom_names);
        let mut q = RealtimeTranslationQueues {
            preserve_names: true,
            custom_names,
            roster,
            ..Default::default()
        };
        let live_hits = q.enqueue_live_captured(
            &proj,
            &[("Mimikami".into(), "renpy.text".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
        );
        assert_eq!(
            live_hits.get("Mimikami").and_then(|v| v.as_str()),
            Some("Mimikami")
        );
        assert!(q.pending_dialogue.is_empty() && q.pending_ui.is_empty());
        assert_eq!(q.pending_hard_preserve_writes.len(), 1);

        let la_hits = q.enqueue_lookahead_items(
            &proj,
            &[("Jill".into(), "renpy.who".into(), 1)],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &HashSet::new(),
            |_| 0,
        );
        assert_eq!(la_hits.get("Jill").and_then(|v| v.as_str()), Some("Jill"));
        assert!(q.pending_lookahead_near.is_empty());

        let pre_hits = q.enqueue_preload_items(
            &proj,
            &[("Jill".into(), "renpy.text".into())],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &HashSet::new(),
            |_| 0,
        );
        assert_eq!(pre_hits.get("Jill").and_then(|v| v.as_str()), Some("Jill"));
        assert!(q.pending_preload.is_empty());

        // 3. HealedFingerprint invalidates on preserve_character_names toggle
        // and load-time self-heal cleans single-[ post-sub Ren'Py duplicates.
        let mut polluted = TranslationProject::new("commit3-heal", "Heal");
        polluted.entries.push(TranslationEntry {
            original: "Camila".into(),
            translated: "卡米拉".into(),
            context: "renpy.who".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        polluted.entries.push(TranslationEntry {
            original: "TV: [[HONEYBEE: secret sauce!]".into(),
            translated: "电视：[[HONEYBEE：秘密酱料！]".into(),
            context: "renpy.string".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        polluted.entries.push(TranslationEntry {
            original: "TV: [HONEYBEE: secret sauce!]".into(),
            translated: "电视：[HONEYBEE: secret sauce!]".into(),
            context: "renpy.say".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        save_project_atomic_in(&base, &polluted).unwrap();
        let h1 = rt
            .heal_project_if_needed_in(&base, "commit3-heal", &mut polluted, "test", "t1")
            .unwrap();
        assert_eq!(h1, 2);
        assert_eq!(polluted.entries[0].translated, "Camila");
        assert!(!polluted
            .entries
            .iter()
            .any(|e| e.original == "TV: [HONEYBEE: secret sauce!]"));
        assert!(polluted
            .entries
            .iter()
            .any(|e| e.original == "TV: [[HONEYBEE: secret sauce!]"));
        // Verify fingerprint field changes with preserve_character_names
        let fp_true = HealedFingerprint {
            file_mtime_nanos: 1,
            file_len: 10,
            updated_at: 1,
            project_gen: 0,
            validator_version: HEAL_VALIDATOR_VERSION,
            preserve_character_names: true,
        };
        let fp_false = HealedFingerprint {
            preserve_character_names: false,
            ..fp_true
        };
        assert_ne!(fp_true, fp_false);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn review_fixes_title_tail_roster_ambiguity_custom_persist_and_renpy_split() {
        let base = std::env::temp_dir().join(format!(
            "okm_review_fixes_{}_{}",
            std::process::id(),
            now_unix_secs()
        ));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let pid = "review-fixes";
        let ai_path = base.join("ai.json");
        let rt = TranslationRuntime::new_with_path(ai_path);

        let mut proj = TranslationProject::new(pid, "ReviewFixes");
        // Seed speaker "Professor Burke" + ambiguous character "Summer" + non-Title-case custom names
        proj.entries.push(TranslationEntry {
            original: "Professor Burke".into(),
            translated: String::new(),
            context: "renpy.who".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "Summer".into(),
            translated: "夏天".into(),
            context: "renpy.menu".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "Summer".into(),
            translated: "萨默".into(),
            context: "renpy.who".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.auto_character_names.push("Summer".into());
        proj.auto_character_names.push("Camila".into());
        // Persisted custom names that would FAIL is_eligible_auto_roster_name after restart
        proj.custom_character_names.push("mimikami".into());
        proj.custom_character_names.push("JOE".into());
        proj.custom_character_names.push("Kira99".into());
        proj.entries.push(TranslationEntry {
            original: "JOE".into(),
            translated: "乔".into(),
            context: "renpy.text".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "mimikami".into(),
            translated: "耳神".into(),
            context: "renpy.who".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        save_project_atomic_in(&base, &proj).unwrap();

        // 1. Title + Name: "Professor Burke" MUST NOT be hard-preserved standalone,
        //    but its tail "Burke" MUST enter the roster and catch "伯克教授"!
        let empty_session_custom = HashSet::new();
        let roster = collect_project_character_roster(&proj, &empty_session_custom);
        assert!(
            roster.iter().any(|r| r == "Burke"),
            "Expected Burke extracted from Professor Burke, got {roster:?}"
        );
        assert!(!roster.iter().any(|r| r == "Professor Burke"));
        assert!(!should_hard_preserve_standalone_name(
            "Professor Burke",
            "renpy.who",
            &proj,
            &empty_session_custom,
            true,
        ));
        assert_eq!(
            check_preserved_name_violation(
                "I asked Professor Burke.",
                "我问了伯克教授。",
                "zh-CN",
                "renpy.say",
                true,
                &roster,
                Some(&proj.term_glossary),
            ),
            vec!["Burke".to_string()]
        );

        // 2. Ambiguous roster word "Summer": NOT hard-preserved or healed in renpy.menu,
        //    while healed in renpy.who; persisted custom names (JOE, mimikami, Kira99) survive empty session!
        let healed = heal_preserved_character_name_entries(&mut proj, &empty_session_custom, true);
        assert_eq!(healed, 3, "Expected Summer(who), JOE, mimikami healed; Summer(menu) untouched");
        assert_eq!(proj.entries[1].translated, "夏天");
        assert_eq!(proj.entries[2].translated, "Summer");
        assert_eq!(proj.entries[3].translated, "JOE");
        assert_eq!(proj.entries[4].translated, "mimikami");
        assert!(should_hard_preserve_standalone_name(
            "Kira99",
            "renpy.text",
            &proj,
            &empty_session_custom,
            true,
        ));

        // 3. Pass-2 multiline split guard passes ctx so Ren'Py markup tags/vars are stripped properly
        let block = "{color=#c55ffc}Camila{/color} [MC]\nOnline";
        let items = vec![QueuedRealtimeItem {
            original: block.into(),
            context: "renpy.text".into(),
            allow_insert_on_save: true,
        }];
        let mut trs = HashMap::new();
        trs.insert(0usize, "{color=#c55ffc}卡米拉{/color} [MC]\n在线".to_string());
        let out = BatchTranslateOutput {
            translations: trs,
            warnings: HashMap::new(),
        };
        let (_, _, delta, _) = apply_realtime_batch_and_bump_revisions_in(
            &rt,
            &base,
            pid,
            "ReviewFixes",
            &items,
            &out,
            None,
            None,
            None,
        )
        .unwrap();
        assert!(
            !delta.contains_key("{color=#c55ffc}Camila{/color} [MC]"),
            "Ren'Py markup-wrapped roster line must be blocked in Pass-2 split"
        );
        assert_eq!(delta.get("Online").and_then(|v| v.as_str()), Some("在线"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn heal_project_if_needed_clears_literal_newline_hallucinations_on_v6() {
        assert_eq!(HEAL_VALIDATOR_VERSION, 7);
        let base = std::env::temp_dir().join(format!(
            "okm_heal_lit_nl_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::create_dir_all(&base);
        let rt = TranslationRuntime::new_with_path(base.join("ai_providers.json"));
        let pid = "lit-nl-heal";
        let mut proj = TranslationProject::new(pid, "LitNlHeal");
        proj.entries.push(TranslationEntry {
            original: "Thank you, [player_name]-kun! You don't know how much this means to me!".into(),
            translated: "谢谢你，\\n[player_name]君！你不知道这对我来说有多重要！".into(),
            context: "renpy.say".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "That's pretty presumptuous of you\n(Though probably true...)".into(),
            translated: "你这话说得可真够自以为是\\n（不过大概是真的……）".into(),
            context: "renpy.say".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "俺の名前はレオン\n職業は錬金術師\n".into(),
            translated: "我的名字是莱昂\\n职业是炼金师\\n".into(),
            context: "Window_Base.escape".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "一行目\\n二行目".into(),
            translated: "第一行\\n第二行".into(),
            context: "wolf.common".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "Locked [player_name]".into(),
            translated: "锁定\\n[player_name]".into(),
            context: "renpy.say".into(),
            status: TranslationStatus::Machine,
            locked: true,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "Reviewed\nline".into(),
            translated: "审校\\n行".into(),
            context: "renpy.say".into(),
            status: TranslationStatus::Reviewed,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        save_project_atomic_in(&base, &proj).unwrap();

        // Simulate a stale v5 cached fingerprint so the v6 bump forces a re-scan.
        let (file_mtime_nanos, file_len) = file_mtime_and_len(&project_path_in(&base, pid));
        rt.healed_cache.lock().unwrap().insert(
            pid.to_string(),
            HealedFingerprint {
                file_mtime_nanos,
                file_len,
                updated_at: proj.updated_at,
                project_gen: rt.current_project_generation(pid),
                validator_version: 5,
                preserve_character_names: rt.get_preserve_character_names(),
            },
        );

        let healed = rt
            .heal_project_if_needed_in(&base, pid, &mut proj, "test", "load")
            .unwrap();
        assert_eq!(healed, 3);
        assert_eq!(proj.entries[0].translated, "");
        assert_eq!(proj.entries[0].status, TranslationStatus::Untranslated);
        assert_eq!(proj.entries[1].translated, "");
        assert_eq!(proj.entries[1].status, TranslationStatus::Untranslated);
        assert_eq!(proj.entries[2].translated, "");
        assert_eq!(proj.entries[2].status, TranslationStatus::Untranslated);
        assert_eq!(proj.entries[3].translated, "第一行\\n第二行");
        assert_eq!(proj.entries[4].translated, "锁定\\n[player_name]");
        assert_eq!(proj.entries[5].translated, "审校\\n行");
        assert_eq!(
            rt.healed_cache
                .lock()
                .unwrap()
                .get(pid)
                .map(|fp| fp.validator_version),
            Some(7)
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn live_catchup_after_background_quality_drop_requeues_without_burning_live_budget() {
        let proj = TranslationProject::new("proj-bg-drop", "BgDrop");
        let deleted = HashSet::new();
        let mut queues = RealtimeTranslationQueues::default();
        let t0 = std::time::Instant::now();

        queues.enqueue_lookahead_items(
            &proj,
            &[
                ("LineA".into(), "renpy.say".into(), 1),
                ("LineB".into(), "renpy.say".into(), 2),
            ],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &deleted,
            |_| 0,
        );
        let (kind, raw_batch) = queues.pop_next_batch(false, true, 10, 12).unwrap();
        assert_eq!(kind, RealtimeBatchKind::LookaheadNear);
        let (valid_batch, expected_revs) = queues.validate_for_dispatch(raw_batch, 0, &deleted, |_| 0);

        // Player catches up to LineA while background batch is in-flight
        let _ = queues.enqueue_live_captured_at(
            &proj,
            &[("LineA".into(), "renpy.say".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
            t0,
        );
        assert!(queues.live_waiting_inflight.contains("LineA"));

        // Background batch returns with both items dropped by quality checks
        let caught_up = queues.finish_dispatched(&valid_batch);
        let mut dropped = HashSet::new();
        dropped.insert("LineA".to_string());
        dropped.insert("LineB".to_string());
        let events = queues.record_batch_outcome(
            kind,
            &valid_batch,
            &expected_revs,
            0,
            0,
            &Map::new(),
            &dropped,
            &caught_up,
            RealtimeMode::LocalPlusAi,
            false,
            |_| 0,
            t0,
        );
        assert!(events.contains(&QualityRetryEvent::LiveCatchupRequeued {
            orig: "LineA".to_string(),
        }));
        assert!(events.contains(&QualityRetryEvent::BgDroppedNoLiveRetry {
            orig: "LineB".to_string(),
        }));

        // LineA MUST be immediately re-queued into pending_dialogue without allow_insert_on_save
        assert_eq!(queues.pending_dialogue.len(), 1);
        assert_eq!(queues.pending_dialogue[0].original, "LineA");
        assert!(!queues.pending_dialogue[0].allow_insert_on_save);
        assert!(queues.quality_failures.get("LineA").unwrap().live_failures == 0);
        assert!(queues.quality_failures.get("LineB").unwrap().live_failures == 0);

        // Neither LineA nor LineB may be retried by lookahead or preload
        queues.enqueue_lookahead_items(
            &proj,
            &[
                ("LineA".into(), "renpy.say".into(), 1),
                ("LineB".into(), "renpy.say".into(), 2),
            ],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &deleted,
            |_| 0,
        );
        queues.enqueue_preload_items(
            &proj,
            &[("LineB".into(), "renpy.say".into())],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &deleted,
            |_| 0,
        );
        assert!(queues.pending_lookahead_near.is_empty());
        assert!(queues.pending_preload.is_empty());

        // Later live capture of LineB still gets its full live attempt (bg drop didn't burn budget)
        let _ = queues.enqueue_live_captured_at(
            &proj,
            &[("LineB".into(), "renpy.say".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
            t0,
        );
        assert!(queues.pending_dialogue.iter().any(|it| it.original == "LineB"));

        // Transient error on in-flight background batch also requeues caught-up live item
        let mut q2 = RealtimeTranslationQueues::default();
        q2.enqueue_lookahead_items(
            &proj,
            &[("LineErr".into(), "renpy.say".into(), 1)],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &deleted,
            |_| 0,
        );
        let (_, r2) = q2.pop_next_batch(false, true, 10, 12).unwrap();
        let (v2, revs2) = q2.validate_for_dispatch(r2, 0, &deleted, |_| 0);
        let _ = q2.enqueue_live_captured_at(
            &proj,
            &[("LineErr".into(), "renpy.say".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
            t0,
        );
        let cu2 = q2.finish_dispatched(&v2);
        q2.requeue_caught_up_on_error(
            &v2,
            &revs2,
            0,
            0,
            &cu2,
            RealtimeMode::LocalPlusAi,
            false,
            |_| 0,
            t0,
        );
        assert_eq!(q2.pending_dialogue.len(), 1);
        assert_eq!(q2.pending_dialogue[0].original, "LineErr");
        assert!(q2.quality_failures.is_empty());
    }

    #[test]
    fn live_quality_retry_cap_escalates_cooldowns_then_pauses_until_rev_or_gen_change() {
        let proj = TranslationProject::new("proj-retry-cap", "RetryCap");
        let mut queues = RealtimeTranslationQueues::default();
        let t0 = std::time::Instant::now();
        let orig = "Stubborn {i}one{/i} {i}two{/i} {i}three{/i}";
        let dropped: HashSet<String> = [orig.to_string()].into_iter().collect();

        // Initial live attempt
        let _ = queues.enqueue_live_captured_at(
            &proj,
            &[(orig.into(), "renpy.say".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
            t0,
        );
        let (k1, r1) = queues.pop_next_batch(false, true, 10, 12).unwrap();
        assert_eq!(k1, RealtimeBatchKind::LiveDialogue);
        let (b1, revs1) = queues.validate_for_dispatch(r1, 0, &HashSet::new(), |_| 0);
        let cu1 = queues.finish_dispatched(&b1);
        let ev1 = queues.record_batch_outcome(
            k1,
            &b1,
            &revs1,
            0,
            0,
            &Map::new(),
            &dropped,
            &cu1,
            RealtimeMode::LocalPlusAi,
            false,
            |_| 0,
            t0,
        );
        assert_eq!(
            ev1,
            vec![QualityRetryEvent::LiveCooldown {
                orig: orig.to_string(),
                failures: 1,
                cooldown: Duration::from_secs(3),
            }]
        );

        // Suppressed during 3s cooldown (including background lookahead/preload bypasses)
        let _ = queues.enqueue_live_captured_at(
            &proj,
            &[(orig.into(), "renpy.say".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
            t0 + Duration::from_secs(2),
        );
        queues.enqueue_lookahead_items(
            &proj,
            &[(orig.into(), "renpy.say".into(), 1)],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &HashSet::new(),
            |_| 0,
        );
        queues.enqueue_preload_items(
            &proj,
            &[(orig.into(), "renpy.say".into())],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &HashSet::new(),
            |_| 0,
        );
        assert!(queues.pending_dialogue.is_empty());
        assert!(queues.pending_lookahead_near.is_empty());
        assert!(queues.pending_preload.is_empty());

        // Allowed at +3s (rescue #1)
        let t1 = t0 + Duration::from_secs(3);
        let _ = queues.enqueue_live_captured_at(
            &proj,
            &[(orig.into(), "renpy.say".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
            t1,
        );
        assert_eq!(queues.pending_dialogue.len(), 1);
        let (k2, r2) = queues.pop_next_batch(false, true, 10, 12).unwrap();
        let (b2, revs2) = queues.validate_for_dispatch(r2, 0, &HashSet::new(), |_| 0);
        let cu2 = queues.finish_dispatched(&b2);
        let ev2 = queues.record_batch_outcome(
            k2,
            &b2,
            &revs2,
            0,
            0,
            &Map::new(),
            &dropped,
            &cu2,
            RealtimeMode::LocalPlusAi,
            false,
            |_| 0,
            t1,
        );
        assert_eq!(
            ev2,
            vec![QualityRetryEvent::LiveCooldown {
                orig: orig.to_string(),
                failures: 2,
                cooldown: Duration::from_secs(8),
            }]
        );

        // Suppressed during 8s cooldown
        let _ = queues.enqueue_live_captured_at(
            &proj,
            &[(orig.into(), "renpy.say".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
            t1 + Duration::from_secs(7),
        );
        assert!(queues.pending_dialogue.is_empty());

        // Allowed at +8s (rescue #2)
        let t2 = t1 + Duration::from_secs(8);
        let _ = queues.enqueue_live_captured_at(
            &proj,
            &[(orig.into(), "renpy.say".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
            t2,
        );
        assert_eq!(queues.pending_dialogue.len(), 1);
        let (k3, r3) = queues.pop_next_batch(false, true, 10, 12).unwrap();
        let (b3, revs3) = queues.validate_for_dispatch(r3, 0, &HashSet::new(), |_| 0);
        let cu3 = queues.finish_dispatched(&b3);
        let ev3 = queues.record_batch_outcome(
            k3,
            &b3,
            &revs3,
            0,
            0,
            &Map::new(),
            &dropped,
            &cu3,
            RealtimeMode::LocalPlusAi,
            false,
            |_| 0,
            t2,
        );
        assert_eq!(
            ev3,
            vec![QualityRetryEvent::LivePaused {
                orig: orig.to_string(),
                failures: 3,
            }]
        );

        // Still paused long after cooldown (lookahead/preload must not bypass live pause)
        let _ = queues.enqueue_live_captured_at(
            &proj,
            &[(orig.into(), "renpy.say".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
            t2 + Duration::from_secs(120),
        );
        queues.enqueue_lookahead_items(
            &proj,
            &[(orig.into(), "renpy.say".into(), 1)],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &HashSet::new(),
            |_| 0,
        );
        queues.enqueue_preload_items(
            &proj,
            &[(orig.into(), "renpy.say".into())],
            true,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &HashSet::new(),
            |_| 0,
        );
        assert!(queues.pending_dialogue.is_empty());
        assert!(queues.pending_lookahead_near.is_empty());
        assert!(queues.pending_preload.is_empty());

        // Manual edit / re-translate bumps entry revision -> retry unlocks immediately
        let _ = queues.enqueue_live_captured_at(
            &proj,
            &[(orig.into(), "renpy.say".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 1,
            t2 + Duration::from_secs(120),
        );
        assert_eq!(queues.pending_dialogue.len(), 1);

        // Re-pause at (gen=0, rev=1), then verify project generation change also resets it
        let (k4, r4) = queues.pop_next_batch(false, true, 10, 12).unwrap();
        let (b4, revs4) = queues.validate_for_dispatch(r4, 0, &HashSet::new(), |_| 1);
        let _ = queues.finish_dispatched(&b4);
        let _ = queues.record_batch_outcome(k4, &b4, &revs4, 0, 0, &Map::new(), &dropped, &HashSet::new(), RealtimeMode::LocalPlusAi, false, |_| 1, t2);
        let _ = queues.record_live_quality_failure(orig, (0, 1), t2);
        let _ = queues.record_live_quality_failure(orig, (0, 1), t2);
        assert!(queues.is_live_retry_suppressed(orig, (0, 1), t2 + Duration::from_secs(300)));
        assert!(queues.is_bg_retry_suppressed(orig, (0, 1)));
        assert!(!queues.is_live_retry_suppressed(orig, (1, 1), t2));
        assert!(!queues.is_bg_retry_suppressed(orig, (1, 1)));

        // Successful save clears failure state
        let mut saved = Map::new();
        saved.insert(orig.to_string(), Value::String("{i}一{/i} {i}二{/i} {i}三{/i}".into()));
        let _ = queues.record_batch_outcome(
            RealtimeBatchKind::LiveDialogue,
            &b4,
            &revs4,
            1,
            1,
            &saved,
            &HashSet::new(),
            &HashSet::new(),
            RealtimeMode::LocalPlusAi,
            false,
            |_| 1,
            t2,
        );
        assert!(!queues.quality_failures.contains_key(orig));
    }

    #[test]
    fn apply_realtime_writeback_distinguishes_quality_drops_from_guard_rejections() {
        let base = std::env::temp_dir().join(format!(
            "okm_wb_report_distinguish_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::create_dir_all(&base);
        let pid = "proj-wb-report";
        let mut proj = TranslationProject::new(pid, "WbReport");
        proj.entries = vec![
            TranslationEntry {
                original: "LockedLine".into(),
                translated: String::new(),
                context: "renpy.say".into(),
                status: TranslationStatus::Untranslated,
                locked: true,
                warning: None,
                updated_at: 0,
            },
            TranslationEntry {
                original: "DeletedLine".into(),
                translated: String::new(),
                context: "renpy.say".into(),
                status: TranslationStatus::Untranslated,
                locked: false,
                warning: None,
                updated_at: 0,
            },
            TranslationEntry {
                original: "StaleLine".into(),
                translated: String::new(),
                context: "renpy.say".into(),
                status: TranslationStatus::Untranslated,
                locked: false,
                warning: None,
                updated_at: 0,
            },
            TranslationEntry {
                original: "BadMarkup {i}a{/i}".into(),
                translated: String::new(),
                context: "renpy.say".into(),
                status: TranslationStatus::Untranslated,
                locked: false,
                warning: None,
                updated_at: 0,
            },
            TranslationEntry {
                original: "MissingKey".into(),
                translated: String::new(),
                context: "renpy.say".into(),
                status: TranslationStatus::Untranslated,
                locked: false,
                warning: None,
                updated_at: 0,
            },
        ];
        save_project_atomic_in(&base, &proj).unwrap();

        let batch = vec![
            QueuedRealtimeItem {
                original: "LockedLine".into(),
                context: "renpy.say".into(),
                allow_insert_on_save: false,
            },
            QueuedRealtimeItem {
                original: "DeletedLine".into(),
                context: "renpy.say".into(),
                allow_insert_on_save: false,
            },
            QueuedRealtimeItem {
                original: "StaleLine".into(),
                context: "renpy.say".into(),
                allow_insert_on_save: false,
            },
            QueuedRealtimeItem {
                original: "BadMarkup {i}a{/i}".into(),
                context: "renpy.say".into(),
                allow_insert_on_save: false,
            },
            QueuedRealtimeItem {
                original: "MissingKey".into(),
                context: "renpy.say".into(),
                allow_insert_on_save: false,
            },
        ];
        let mut translations = HashMap::new();
        translations.insert(0, "锁定译文".to_string());
        translations.insert(1, "已删译文".to_string());
        translations.insert(2, "过期译文".to_string());
        translations.insert(3, "坏标签".to_string()); // missing {i}...{/i}
        // index 4 omitted
        let out = BatchTranslateOutput {
            translations,
            warnings: HashMap::new(),
        };
        let exp_revs: HashMap<String, u64> = [("StaleLine".into(), 0)].into_iter().collect();
        let cur_revs: HashMap<String, u64> = [("StaleLine".into(), 1)].into_iter().collect();
        let deleted: HashSet<String> = ["DeletedLine".into()].into_iter().collect();

        let report = apply_realtime_batch_items_guarded_with_report_in(
            &base,
            pid,
            "WbReport",
            &batch,
            &out,
            None,
            Some((&exp_revs, &cur_revs)),
            Some(&deleted),
            None,
        )
        .unwrap();

        assert_eq!(report.added + report.updated, 0);
        assert!(report.quality_dropped.contains("BadMarkup {i}a{/i}"));
        assert!(report.quality_dropped.contains("MissingKey"));
        assert!(!report.quality_dropped.contains("LockedLine"));
        assert!(!report.quality_dropped.contains("DeletedLine"));
        assert!(!report.quality_dropped.contains("StaleLine"));
        assert_eq!(report.quality_dropped.len(), 2);

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn delayed_live_rescue_fires_automatically_at_3s_then_8s_then_pauses_without_recapture() {
        let proj = TranslationProject::new("proj-delayed-rescue", "DelayedRescue");
        let deleted = HashSet::new();
        let mut queues = RealtimeTranslationQueues::default();
        let t0 = std::time::Instant::now();
        let dlg_orig = "MV line {c[1]}one{/c}";
        let ui_orig = "Menu {b}Save{/b}";
        let dropped_dlg: HashSet<String> = [dlg_orig.to_string()].into_iter().collect();
        let dropped_ui: HashSet<String> = [ui_orig.to_string()].into_iter().collect();

        // Capture once (MV/MZ dialogue + Ren'Py non-say UI); no subsequent re-captures will occur.
        let _ = queues.enqueue_live_captured_at(
            &proj,
            &[
                (dlg_orig.into(), "Window_Message.text".into()),
                (ui_orig.into(), "renpy.text".into()),
            ],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
            t0,
        );

        // Attempt #1 dialogue
        let (k1d, r1d) = queues.pop_next_batch(true, true, 10, 12).unwrap();
        assert_eq!(k1d, RealtimeBatchKind::LiveDialogue);
        let (b1d, revs1d) = queues.validate_for_dispatch(r1d, 0, &deleted, |_| 0);
        let cu1d = queues.finish_dispatched(&b1d);
        let ev1d = queues.record_batch_outcome(
            k1d,
            &b1d,
            &revs1d,
            0,
            0,
            &Map::new(),
            &dropped_dlg,
            &cu1d,
            RealtimeMode::LocalPlusAi,
            false,
            |_| 0,
            t0,
        );
        assert_eq!(
            ev1d,
            vec![QualityRetryEvent::LiveCooldown {
                orig: dlg_orig.to_string(),
                failures: 1,
                cooldown: Duration::from_secs(3),
            }]
        );

        // Attempt #1 UI
        let (k1u, r1u) = queues.pop_next_batch(true, true, 10, 12).unwrap();
        assert_eq!(k1u, RealtimeBatchKind::LiveUi);
        let (b1u, revs1u) = queues.validate_for_dispatch(r1u, 0, &deleted, |_| 0);
        let cu1u = queues.finish_dispatched(&b1u);
        let ev1u = queues.record_batch_outcome(
            k1u,
            &b1u,
            &revs1u,
            0,
            0,
            &Map::new(),
            &dropped_ui,
            &cu1u,
            RealtimeMode::LocalPlusAi,
            false,
            |_| 0,
            t0,
        );
        assert_eq!(
            ev1u,
            vec![QualityRetryEvent::LiveCooldown {
                orig: ui_orig.to_string(),
                failures: 1,
                cooldown: Duration::from_secs(3),
            }]
        );

        assert_eq!(queues.delayed_live_retries.len(), 2);
        assert!(queues.pending_dialogue.is_empty());
        assert!(queues.pending_ui.is_empty());

        // Re-capture during cooldown must NOT cancel pending delayed rescue.
        let _ = queues.enqueue_live_captured_at(
            &proj,
            &[(dlg_orig.into(), "Window_Message.text".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
            t0 + Duration::from_secs(1),
        );
        assert_eq!(queues.delayed_live_retries.len(), 2);

        // Before 3s: nothing promoted
        assert!(!queues.has_due_delayed_live_retry(t0 + Duration::from_secs(2)));
        let early = queues.promote_due_retries(
            &proj,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &deleted,
            |_| 0,
            t0 + Duration::from_secs(2),
        );
        assert!(early.is_empty());
        assert_eq!(queues.delayed_live_retries.len(), 2);

        // At 3s: both promoted automatically without re-capture
        let t1 = t0 + Duration::from_secs(3);
        assert!(queues.has_due_delayed_live_retry(t1));
        let promoted1 = queues.promote_due_retries(
            &proj,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &deleted,
            |_| 0,
            t1,
        );
        assert_eq!(promoted1.len(), 2);
        assert!(queues.delayed_live_retries.is_empty());
        assert_eq!(queues.pending_dialogue.len(), 1);
        assert_eq!(queues.pending_dialogue[0].original, dlg_orig);
        assert!(!queues.pending_dialogue[0].allow_insert_on_save);
        assert_eq!(queues.pending_ui.len(), 1);
        assert_eq!(queues.pending_ui[0].original, ui_orig);
        assert!(!queues.pending_ui[0].allow_insert_on_save);

        // UI rescue #1 succeeds -> cleared cleanly
        let (k2d, r2d) = queues.pop_next_batch(true, true, 10, 12).unwrap();
        let (b2d, revs2d) = queues.validate_for_dispatch(r2d, 0, &deleted, |_| 0);
        let cu2d = queues.finish_dispatched(&b2d);
        let ev2d = queues.record_batch_outcome(
            k2d,
            &b2d,
            &revs2d,
            0,
            0,
            &Map::new(),
            &dropped_dlg,
            &cu2d,
            RealtimeMode::LocalPlusAi,
            false,
            |_| 0,
            t1,
        );
        assert_eq!(
            ev2d,
            vec![QualityRetryEvent::LiveCooldown {
                orig: dlg_orig.to_string(),
                failures: 2,
                cooldown: Duration::from_secs(8),
            }]
        );
        let (k2u, r2u) = queues.pop_next_batch(true, true, 10, 12).unwrap();
        let (b2u, revs2u) = queues.validate_for_dispatch(r2u, 0, &deleted, |_| 0);
        let cu2u = queues.finish_dispatched(&b2u);
        let mut ui_saved = Map::new();
        ui_saved.insert(ui_orig.to_string(), Value::String("界面{b}标签{/b}".into()));
        let _ = queues.record_batch_outcome(
            k2u,
            &b2u,
            &revs2u,
            0,
            0,
            &ui_saved,
            &HashSet::new(),
            &cu2u,
            RealtimeMode::LocalPlusAi,
            false,
            |_| 0,
            t1,
        );
        assert!(!queues.quality_failures.contains_key(ui_orig));
        assert!(!queues.delayed_live_retries.contains_key(ui_orig));

        // Before +8s: dialogue not promoted
        let before_t2 = t1 + Duration::from_secs(7);
        assert!(queues
            .promote_due_retries(
                &proj,
                RealtimeMode::LocalPlusAi,
                false,
                0,
                &deleted,
                |_| 0,
                before_t2,
            )
            .is_empty());

        // At +8s: dialogue promoted automatically for rescue #2
        let t2 = t1 + Duration::from_secs(8);
        let promoted2 = queues.promote_due_retries(
            &proj,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &deleted,
            |_| 0,
            t2,
        );
        assert_eq!(promoted2, vec![dlg_orig.to_string()]);
        assert_eq!(queues.pending_dialogue.len(), 1);

        // Failure #3 pauses and clears delayed rescue permanently for this rev_key
        let (k3, r3) = queues.pop_next_batch(true, true, 10, 12).unwrap();
        let (b3, revs3) = queues.validate_for_dispatch(r3, 0, &deleted, |_| 0);
        let cu3 = queues.finish_dispatched(&b3);
        let ev3 = queues.record_batch_outcome(
            k3,
            &b3,
            &revs3,
            0,
            0,
            &Map::new(),
            &dropped_dlg,
            &cu3,
            RealtimeMode::LocalPlusAi,
            false,
            |_| 0,
            t2,
        );
        assert_eq!(
            ev3,
            vec![QualityRetryEvent::LivePaused {
                orig: dlg_orig.to_string(),
                failures: 3,
            }]
        );
        assert!(queues.delayed_live_retries.is_empty());
        assert!(queues
            .promote_due_retries(
                &proj,
                RealtimeMode::LocalPlusAi,
                false,
                0,
                &deleted,
                |_| 0,
                t2 + Duration::from_secs(120),
            )
            .is_empty());
        assert!(queues.pending_dialogue.is_empty());

        // Dedupe: if enqueue_live_captured_at re-enqueues after cooldown expires, promote_due_retries is a no-op
        let orig_dedupe = "Dedupe line {i}x{/i}";
        let dropped_dedupe: HashSet<String> = [orig_dedupe.to_string()].into_iter().collect();
        let _ = queues.enqueue_live_captured_at(
            &proj,
            &[(orig_dedupe.into(), "tyrano.text".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
            t2,
        );
        let (kd, rd) = queues.pop_next_batch(true, true, 10, 12).unwrap();
        let (bd, revsd) = queues.validate_for_dispatch(rd, 0, &deleted, |_| 0);
        let cud = queues.finish_dispatched(&bd);
        let _ = queues.record_batch_outcome(
            kd,
            &bd,
            &revsd,
            0,
            0,
            &Map::new(),
            &dropped_dedupe,
            &cud,
            RealtimeMode::LocalPlusAi,
            false,
            |_| 0,
            t2,
        );
        assert!(queues.delayed_live_retries.contains_key(orig_dedupe));
        let _ = queues.enqueue_live_captured_at(
            &proj,
            &[(orig_dedupe.into(), "tyrano.text".into())],
            RealtimeMode::LocalPlusAi,
            false,
            0,
            |_| 0,
            t2 + Duration::from_secs(3),
        );
        assert!(!queues.delayed_live_retries.contains_key(orig_dedupe));
        assert_eq!(queues.pending_dialogue.len(), 1);
        let deduped = queues.promote_due_retries(
            &proj,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &deleted,
            |_| 0,
            t2 + Duration::from_secs(3),
        );
        assert!(deduped.is_empty());
        assert_eq!(queues.pending_dialogue.len(), 1);
    }

    #[test]
    fn delayed_live_rescue_guards_pause_clear_and_item_state() {
        let t0 = std::time::Instant::now();
        let ready = t0 + Duration::from_secs(3);
        let make_retry = |queues: &mut RealtimeTranslationQueues, orig: &str, rev_key: (u64, u64)| {
            let _ = queues.record_live_quality_failure(orig, rev_key, t0);
            queues.schedule_delayed_live_retry(
                QueuedRealtimeItem {
                    original: orig.to_string(),
                    context: "srpg.message".to_string(),
                    allow_insert_on_save: false,
                },
                rev_key,
                ready,
            );
        };

        // ai_paused and non-LocalPlusAi modes clear delayed retries and promote nothing
        let proj_empty = TranslationProject::new("proj-guards", "Guards");
        let mut q = RealtimeTranslationQueues::default();
        make_retry(&mut q, "PausedItem", (0, 0));
        assert!(q
            .promote_due_retries(
                &proj_empty,
                RealtimeMode::LocalPlusAi,
                true,
                0,
                &HashSet::new(),
                |_| 0,
                ready,
            )
            .is_empty());
        assert!(q.delayed_live_retries.is_empty());
        assert!(q.pending_dialogue.is_empty());

        make_retry(&mut q, "LocalOnlyItem", (0, 0));
        assert!(q
            .promote_due_retries(
                &proj_empty,
                RealtimeMode::LocalOnly,
                false,
                0,
                &HashSet::new(),
                |_| 0,
                ready,
            )
            .is_empty());
        assert!(q.delayed_live_retries.is_empty());

        // clear_all clears delayed retries
        make_retry(&mut q, "ClearedItem", (0, 0));
        q.clear_all();
        assert!(q.delayed_live_retries.is_empty());
        assert!(q.quality_failures.is_empty());

        // Individual guards: stale rev, stale gen, deleted, locked, translated, in-flight, already queued, bg dedupe, eligible
        let mut proj = TranslationProject::new("proj-guards", "Guards");
        proj.entries = vec![
            TranslationEntry {
                original: "LockedItem".into(),
                translated: String::new(),
                context: "srpg.message".into(),
                status: TranslationStatus::Untranslated,
                locked: true,
                warning: None,
                updated_at: 0,
            },
            TranslationEntry {
                original: "TranslatedItem".into(),
                translated: "已有译文".into(),
                context: "srpg.message".into(),
                status: TranslationStatus::Reviewed,
                locked: false,
                warning: None,
                updated_at: 0,
            },
        ];
        for orig in [
            "StaleRev",
            "DeletedItem",
            "LockedItem",
            "TranslatedItem",
            "InFlightItem",
            "QueuedLiveItem",
            "BgDupItem",
            "EligibleItem",
        ] {
            make_retry(&mut q, orig, (1, 0));
        }
        q.dispatched_in_flight.insert("InFlightItem".into());
        q.pending_dialogue.push(QueuedRealtimeItem {
            original: "QueuedLiveItem".into(),
            context: "srpg.message".into(),
            allow_insert_on_save: false,
        });
        q.queued_revs.insert("QueuedLiveItem".into(), (1, 0));
        q.pending_lookahead_near.push(QueuedRealtimeItem {
            original: "BgDupItem".into(),
            context: "srpg.message".into(),
            allow_insert_on_save: true,
        });
        let deleted: HashSet<String> = ["DeletedItem".into()].into_iter().collect();

        let promoted = q.promote_due_retries(
            &proj,
            RealtimeMode::LocalPlusAi,
            false,
            1,
            &deleted,
            |orig| if orig == "StaleRev" { 1 } else { 0 },
            ready,
        );
        assert_eq!(promoted, vec!["BgDupItem".to_string(), "EligibleItem".to_string()]);
        assert!(q.delayed_live_retries.is_empty());
        assert!(q.pending_lookahead_near.is_empty());
        assert!(!q.quality_failures.contains_key("StaleRev"));
        assert!(!q.quality_failures.contains_key("DeletedItem"));
        assert!(!q.quality_failures.contains_key("LockedItem"));
        assert!(!q.quality_failures.contains_key("TranslatedItem"));
        assert_eq!(
            q.pending_dialogue
                .iter()
                .map(|it| it.original.as_str())
                .collect::<Vec<_>>(),
            vec!["QueuedLiveItem", "BgDupItem", "EligibleItem"]
        );

        // Generation mismatch also drops delayed retry
        make_retry(&mut q, "StaleGen", (1, 0));
        assert!(q
            .promote_due_retries(
                &proj,
                RealtimeMode::LocalPlusAi,
                false,
                2,
                &HashSet::new(),
                |_| 0,
                ready,
            )
            .is_empty());
        assert!(q.delayed_live_retries.is_empty());
        assert!(!q.quality_failures.contains_key("StaleGen"));

        // Live failure recorded under ai_paused=true does NOT schedule delayed rescue
        let orig_paused = "DropWhilePaused";
        let _ = q.enqueue_live_captured_at(
            &proj,
            &[(orig_paused.into(), "renpy.say".into())],
            RealtimeMode::LocalPlusAi,
            false,
            2,
            |_| 0,
            t0,
        );
        let (kp, rp) = q.pop_next_batch(true, true, 10, 12).unwrap();
        let (bp, revsp) = q.validate_for_dispatch(rp, 2, &HashSet::new(), |_| 0);
        let cup = q.finish_dispatched(&bp);
        let _ = q.record_batch_outcome(
            kp,
            &bp,
            &revsp,
            2,
            2,
            &Map::new(),
            &[orig_paused.to_string()].into_iter().collect(),
            &cup,
            RealtimeMode::LocalPlusAi,
            true,
            |_| 0,
            t0,
        );
        assert!(!q.delayed_live_retries.contains_key(orig_paused));
    }

    #[test]
    fn quality_failures_and_delayed_retries_are_capped_with_oldest_eviction() {
        let mut queues = RealtimeTranslationQueues::default();
        let t0 = std::time::Instant::now();

        // Insert MAX_QUALITY_FAILURE_ENTRIES entries via record_live_quality_failure + delayed retry
        for i in 0..MAX_QUALITY_FAILURE_ENTRIES {
            let key = format!("line-{i}");
            let _ = queues.record_live_quality_failure(&key, (0, 0), t0);
            queues.schedule_delayed_live_retry(
                QueuedRealtimeItem {
                    original: key,
                    context: "renpy.say".into(),
                    allow_insert_on_save: false,
                },
                (0, 0),
                t0 + Duration::from_secs(3),
            );
        }
        assert_eq!(queues.quality_failures.len(), MAX_QUALITY_FAILURE_ENTRIES);
        assert_eq!(queues.delayed_live_retries.len(), MAX_DELAYED_LIVE_RETRIES);

        // Refresh line-0 so line-1 becomes oldest-updated
        let _ = queues.record_live_quality_failure("line-0", (0, 0), t0);

        // Adding 50 more live entries must stay within cap and evict oldest (starting at line-1)
        for i in MAX_QUALITY_FAILURE_ENTRIES..(MAX_QUALITY_FAILURE_ENTRIES + 50) {
            let key = format!("line-{i}");
            let _ = queues.record_live_quality_failure(&key, (0, 0), t0);
            queues.schedule_delayed_live_retry(
                QueuedRealtimeItem {
                    original: key,
                    context: "renpy.say".into(),
                    allow_insert_on_save: false,
                },
                (0, 0),
                t0 + Duration::from_secs(3),
            );
        }
        assert_eq!(queues.quality_failures.len(), MAX_QUALITY_FAILURE_ENTRIES);
        assert_eq!(queues.delayed_live_retries.len(), MAX_DELAYED_LIVE_RETRIES);
        assert!(queues.quality_failures.contains_key("line-0"));
        for i in 1..=50 {
            let evicted = format!("line-{i}");
            assert!(
                !queues.quality_failures.contains_key(&evicted),
                "expected {evicted} to be evicted from quality_failures"
            );
            assert!(
                !queues.delayed_live_retries.contains_key(&evicted),
                "expected {evicted} to be evicted from delayed_live_retries"
            );
        }
        assert!(queues.quality_failures.contains_key("line-51"));
        assert!(queues.delayed_live_retries.contains_key("line-51"));

        // Background-only overflow also stays capped and evicts oldest bg entry
        let mut q_bg = RealtimeTranslationQueues::default();
        for i in 0..MAX_QUALITY_FAILURE_ENTRIES {
            q_bg.record_bg_quality_failure(&format!("bg-{i}"), (0, 0));
        }
        q_bg.record_bg_quality_failure("bg-0", (0, 0));
        for i in MAX_QUALITY_FAILURE_ENTRIES..(MAX_QUALITY_FAILURE_ENTRIES + 25) {
            q_bg.record_bg_quality_failure(&format!("bg-{i}"), (0, 0));
        }
        assert_eq!(q_bg.quality_failures.len(), MAX_QUALITY_FAILURE_ENTRIES);
        assert!(q_bg.quality_failures.contains_key("bg-0"));
        assert!(!q_bg.quality_failures.contains_key("bg-1"));
        assert!(!q_bg.quality_failures.contains_key("bg-25"));
        assert!(q_bg.quality_failures.contains_key("bg-26"));

        // Direct delayed_live_retries overflow also stays capped and evicts oldest queued_seq
        let mut q2 = RealtimeTranslationQueues::default();
        for i in 0..(MAX_DELAYED_LIVE_RETRIES + 25) {
            let key = format!("retry-{i}");
            q2.schedule_delayed_live_retry(
                QueuedRealtimeItem {
                    original: key,
                    context: "renpy.say".into(),
                    allow_insert_on_save: false,
                },
                (0, 0),
                t0 + Duration::from_secs(3),
            );
        }
        assert_eq!(q2.delayed_live_retries.len(), MAX_DELAYED_LIVE_RETRIES);
        assert!(!q2.delayed_live_retries.contains_key("retry-0"));
        assert!(!q2.delayed_live_retries.contains_key("retry-24"));
        assert!(q2.delayed_live_retries.contains_key("retry-25"));
    }

    #[test]
    fn bg_quality_burst_does_not_evict_live_paused_or_delayed_rescues() {
        let mut q = RealtimeTranslationQueues::default();
        let t0 = std::time::Instant::now();

        // Live line paused after 3 failures + active live line waiting for 3s delayed rescue
        for _ in 0..3 {
            let _ = q.record_live_quality_failure("PausedHero", (0, 0), t0);
        }
        let _ = q.record_live_quality_failure("PendingRescue", (0, 0), t0);
        q.schedule_delayed_live_retry(
            QueuedRealtimeItem {
                original: "PendingRescue".into(),
                context: "Window_Message.text".into(),
                allow_insert_on_save: false,
            },
            (0, 0),
            t0 + Duration::from_secs(3),
        );

        // Background burst exceeding cap must evict bg-only entries, never live_paused or delayed rescues
        for i in 0..(MAX_QUALITY_FAILURE_ENTRIES + 100) {
            q.record_bg_quality_failure(&format!("bg-{i}"), (0, 0));
        }
        assert_eq!(q.quality_failures.len(), MAX_QUALITY_FAILURE_ENTRIES);
        assert!(q.quality_failures.get("PausedHero").is_some_and(|s| s.live_paused));
        assert!(q.quality_failures.contains_key("PendingRescue"));
        assert!(q.delayed_live_retries.contains_key("PendingRescue"));

        // Filling all 2048 slots with live_paused: a bg drop must evict itself, while a live drop stays protected
        let mut q_paused = RealtimeTranslationQueues::default();
        for i in 0..MAX_QUALITY_FAILURE_ENTRIES {
            let k = format!("paused-{i}");
            for _ in 0..3 {
                let _ = q_paused.record_live_quality_failure(&k, (0, 0), t0);
            }
        }
        q_paused.record_bg_quality_failure("bg-overflow", (0, 0));
        assert_eq!(q_paused.quality_failures.len(), MAX_QUALITY_FAILURE_ENTRIES);
        assert!(!q_paused.quality_failures.contains_key("bg-overflow"));
        assert!(q_paused.quality_failures.contains_key("paused-0"));

        let _ = q_paused.record_live_quality_failure("live-new-cooldown", (0, 0), t0);
        assert_eq!(q_paused.quality_failures.len(), MAX_QUALITY_FAILURE_ENTRIES);
        assert!(q_paused.quality_failures.contains_key("live-new-cooldown"));
        assert!(!q_paused.quality_failures.contains_key("paused-0"));
    }

    #[test]
    fn promote_due_retries_reschedules_extended_cooldown_replaces_stale_live_and_backoff_works() {
        let proj = TranslationProject::new("proj-resched", "Resched");
        let mut q = RealtimeTranslationQueues::default();
        let t0 = std::time::Instant::now();

        // Extended cooldown: delayed retry ready_at is t0+3s, but quality_failures requires t0+8s
        let _ = q.record_live_quality_failure("ExtendedLine", (0, 0), t0);
        q.schedule_delayed_live_retry(
            QueuedRealtimeItem {
                original: "ExtendedLine".into(),
                context: "Window_Message.text".into(),
                allow_insert_on_save: false,
            },
            (0, 0),
            t0 + Duration::from_secs(3),
        );
        // Second failure bumps next_live_retry_at to t0+3s+8s = t0+11s while leaving ready_at stale at t0+3s
        let _ = q.record_live_quality_failure("ExtendedLine", (0, 0), t0 + Duration::from_secs(3));
        let early = q.promote_due_retries(
            &proj,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &HashSet::new(),
            |_| 0,
            t0 + Duration::from_secs(3),
        );
        assert!(early.is_empty());
        assert_eq!(
            q.delayed_live_retries
                .get("ExtendedLine")
                .map(|r| r.ready_at),
            Some(t0 + Duration::from_secs(11))
        );
        let on_time = q.promote_due_retries(
            &proj,
            RealtimeMode::LocalPlusAi,
            false,
            0,
            &HashSet::new(),
            |_| 0,
            t0 + Duration::from_secs(11),
        );
        assert_eq!(on_time, vec!["ExtendedLine".to_string()]);

        // Stale-rev item already sitting in pending_dialogue must be replaced by fresh delayed retry
        let _ = q.record_live_quality_failure("StaleQueued", (1, 2), t0);
        q.schedule_delayed_live_retry(
            QueuedRealtimeItem {
                original: "StaleQueued".into(),
                context: "Window_Message.text".into(),
                allow_insert_on_save: false,
            },
            (1, 2),
            t0 + Duration::from_secs(3),
        );
        q.pending_dialogue.push(QueuedRealtimeItem {
            original: "StaleQueued".into(),
            context: "Window_Message.text".into(),
            allow_insert_on_save: false,
        });
        q.queued_revs.insert("StaleQueued".into(), (1, 1));
        let replaced = q.promote_due_retries(
            &proj,
            RealtimeMode::LocalPlusAi,
            false,
            1,
            &HashSet::new(),
            |orig| if orig == "StaleQueued" { 2 } else { 0 },
            t0 + Duration::from_secs(3),
        );
        assert_eq!(replaced, vec!["StaleQueued".to_string()]);
        assert_eq!(q.queued_revs.get("StaleQueued").copied(), Some((1, 2)));
        assert_eq!(
            q.pending_dialogue
                .iter()
                .filter(|it| it.original == "StaleQueued")
                .count(),
            1
        );

        // Load backoff prevents 150ms disk hammering on load error and resets cleanly
        let mut backoff = DelayedRetryLoadBackoff::default();
        assert!(backoff.allows(t0));
        assert_eq!(backoff.record_error(t0), 1);
        assert!(!backoff.allows(t0 + Duration::from_millis(150)));
        assert!(!backoff.allows(t0 + Duration::from_millis(1999)));
        assert!(backoff.allows(t0 + DELAYED_RETRY_LOAD_BACKOFF));
        assert_eq!(backoff.record_error(t0 + DELAYED_RETRY_LOAD_BACKOFF), 2);
        backoff.reset();
        assert_eq!(backoff.consecutive_errors, 0);
        assert!(backoff.allows(t0 + DELAYED_RETRY_LOAD_BACKOFF));
    }
}
