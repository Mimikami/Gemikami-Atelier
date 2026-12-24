mod launcher;
mod translation_runtime;
mod unpacker_runtime;
mod updater_runtime;
mod window_state;

use launcher::{
    attach_running_process, launch_game_entry, LaunchLogEntry, LaunchResult,
};
use okm_core::boot_config::BootConfigMapping;
use okm_core::detector::detect_game as core_detect_game;
use okm_core::glossary::{GlossaryPreview, GlossaryStore};
use okm_core::lan_webui::{LanWebUiServer, LanWebUiStatus};
use okm_core::library::{default_library_path, GameConfig, GameEntry, LibraryStore};
use okm_core::session::{SessionEvent, SessionManager, SessionMeta, SessionSummary};
use okm_core::ws_bridge::WsBridgeServer;
use okm_core::wolf_signatures::{load_wolf_signatures, WolfSignatureFile};
use okm_injector::{inspect_proxy, list_running_processes, uninstall_proxy};
use okm_protocol::{
    all_engines, DetectionReport, EngineId, EngineMetadata, GlossaryDisplayMode, ProcessInfo,
    ProxyStatus,
};
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{Emitter, Manager, State};
use tokio::sync::Mutex as AsyncMutex;

pub struct AppState {
    library_path: PathBuf,
    library: Mutex<LibraryStore>,
    library_corruption: Mutex<Option<translation_runtime::ConfigCorruptionIssue>>,
    sessions: Arc<SessionManager>,
    lan_server: AsyncMutex<Option<LanWebUiServer>>,
    ws_bridge: AsyncMutex<Option<WsBridgeServer>>,
    boot_mappings: Arc<Mutex<Vec<BootConfigMapping>>>,
    launch_logs: Arc<Mutex<Vec<LaunchLogEntry>>>,
    translation: Arc<translation_runtime::TranslationRuntime>,
    unpacker: Arc<unpacker_runtime::UnpackerRuntime>,
    updater: Arc<updater_runtime::UpdaterRuntime>,
}

impl AppState {
    pub fn new() -> Self {
        okm_core::logging::init_app_log(env!("CARGO_PKG_VERSION"));
        let library_path = default_library_path();
        let (library, library_corruption) = match LibraryStore::load_or_default(&library_path) {
            Ok(lib) => (lib, None),
            Err(e) => {
                let err_str = e.to_string();
                okm_core::logging::append_default_log(
                    "error",
                    "library",
                    &format!("Failed to load {}: {err_str}", library_path.display()),
                );
                (
                    LibraryStore::default(),
                    Some(translation_runtime::ConfigCorruptionIssue {
                        kind: "library".to_string(),
                        path: library_path.display().to_string(),
                        error: err_str,
                    }),
                )
            }
        };
        Self {
            library_path,
            library: Mutex::new(library),
            library_corruption: Mutex::new(library_corruption),
            sessions: Arc::new(SessionManager::new()),
            lan_server: AsyncMutex::new(None),
            ws_bridge: AsyncMutex::new(None),
            boot_mappings: Arc::new(Mutex::new(Vec::new())),
            launch_logs: Arc::new(Mutex::new(Vec::new())),
            translation: Arc::new(translation_runtime::TranslationRuntime::new()),
            unpacker: Arc::new(unpacker_runtime::UnpackerRuntime::new()),
            updater: Arc::new(updater_runtime::UpdaterRuntime::new()),
        }
    }
}

fn ensure_library_writable(state: &AppState) -> Result<(), String> {
    if let Ok(g) = state.library_corruption.lock() {
        if let Some(ref issue) = *g {
            return Err(format!(
                "游戏库配置文件 {} 读取或解析失败，已阻止覆盖保存；请先修复后「重新读取」或点击「备份原件并重置」。错误：{}",
                issue.path, issue.error
            ));
        }
    }
    Ok(())
}

#[tauri::command]
fn get_config_corruptions(
    state: State<'_, AppState>,
) -> Vec<translation_runtime::ConfigCorruptionIssue> {
    let mut out = Vec::new();
    if let Ok(g) = state.library_corruption.lock() {
        if let Some(ref issue) = *g {
            out.push(issue.clone());
        }
    }
    if let Some(issue) = state.translation.get_ai_corruption() {
        out.push(issue);
    }
    if let Some(issue) = state.unpacker.get_passwords_corruption() {
        out.push(issue);
    }
    out
}

#[tauri::command]
fn reload_corrupted_config(state: State<'_, AppState>, kind: String) -> Result<(), String> {
    match kind.as_str() {
        "library" => match LibraryStore::load_or_default(&state.library_path) {
            Ok(lib) => {
                if let Ok(mut g) = state.library.lock() {
                    *g = lib;
                }
                if let Ok(mut cg) = state.library_corruption.lock() {
                    *cg = None;
                }
                Ok(())
            }
            Err(e) => {
                let err_str = e.to_string();
                if let Ok(mut cg) = state.library_corruption.lock() {
                    *cg = Some(translation_runtime::ConfigCorruptionIssue {
                        kind: "library".to_string(),
                        path: state.library_path.display().to_string(),
                        error: err_str.clone(),
                    });
                }
                Err(err_str)
            }
        },
        "ai-providers" => {
            let _ = state.translation.reload_ai_config()?;
            Ok(())
        }
        "unpack-passwords" => state.unpacker.reload_passwords_config(),
        other => Err(format!("未知配置类型: {other}")),
    }
}

#[tauri::command]
fn backup_and_reset_corrupted_config(
    state: State<'_, AppState>,
    kind: String,
) -> Result<String, String> {
    match kind.as_str() {
        "library" => {
            let bak = if state.library_path.exists() {
                okm_core::storage::backup_corrupted_file(&state.library_path)
                    .map_err(|e| e.to_string())?
                    .display()
                    .to_string()
            } else {
                String::new()
            };
            let fresh = LibraryStore::default();
            fresh
                .save_atomic(&state.library_path)
                .map_err(|e| e.to_string())?;
            if let Ok(mut g) = state.library.lock() {
                *g = fresh;
            }
            if let Ok(mut cg) = state.library_corruption.lock() {
                *cg = None;
            }
            Ok(bak)
        }
        "ai-providers" => state.translation.backup_and_reset_ai_config(),
        "unpack-passwords" => state.unpacker.backup_and_reset_passwords_config(),
        other => Err(format!("未知配置类型: {other}")),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FrontendSessionEvent {
    Ready {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(rename = "gameTitle")]
        game_title: String,
    },
    Closed {
        #[serde(rename = "sessionId")]
        session_id: String,
    },
    ExitedEarly {
        pid: u32,
    },
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: &'static str,
    pub version: &'static str,
    pub license: &'static str,
    pub arch: &'static str,
}

#[tauri::command]
fn get_app_info() -> AppInfo {
    AppInfo {
        name: "Gemikami Atelier",
        version: env!("CARGO_PKG_VERSION"),
        license: "GPL-3.0-only",
        arch: std::env::consts::ARCH,
    }
}

#[tauri::command]
fn list_engines() -> Vec<EngineMetadata> {
    all_engines()
}

#[tauri::command]
fn detect_game(exe_path: String) -> Result<DetectionReport, String> {
    core_detect_game(Path::new(&exe_path)).map_err(|e| e.to_string())
}

#[tauri::command]
fn list_library(state: State<'_, AppState>) -> Result<Vec<GameEntry>, String> {
    let mut guard = state.library.lock().map_err(|e| e.to_string())?;
    let mut changed = false;
    for entry in guard.games.iter_mut() {
        if entry.detected_engine == EngineId::Unknown && Path::new(&entry.exe_path).is_file() {
            if let Ok(rep) = core_detect_game(Path::new(&entry.exe_path)) {
                if rep.engine_id != EngineId::Unknown {
                    entry.detected_engine = rep.engine_id;
                    entry.engine_detail = rep.engine_detail;
                    entry.warnings = rep.warnings;
                    changed = true;
                }
            }
        }
    }
    if changed && ensure_library_writable(&state).is_ok() {
        let _ = guard.save_atomic(&state.library_path);
    }
    guard.refresh_exe_exists();
    guard.refresh_cover_status();
    Ok(guard.games.clone())
}

fn upsert_and_save_library(
    store: &mut LibraryStore,
    path: &Path,
    report: DetectionReport,
) -> Result<GameEntry, String> {
    let mut next = store.clone();
    let entry = next.upsert_from_detection(report);
    next.save_atomic(path).map_err(|e| e.to_string())?;
    *store = next;
    Ok(entry)
}

#[tauri::command]
fn add_game_to_library(state: State<'_, AppState>, exe_path: String) -> Result<GameEntry, String> {
    ensure_library_writable(&state)?;
    let report = core_detect_game(Path::new(&exe_path)).map_err(|e| e.to_string())?;
    let mut guard = state.library.lock().map_err(|e| e.to_string())?;
    upsert_and_save_library(&mut guard, &state.library_path, report)
}

#[tauri::command]
async fn update_game_config(
    state: State<'_, AppState>,
    game_id: String,
    config: GameConfig,
) -> Result<GameEntry, String> {
    ensure_library_writable(&state)?;
    let mut entry = {
        let mut guard = state.library.lock().map_err(|e| e.to_string())?;
        let mut next = guard.clone();
        let updated = next
            .update_config(&game_id, config)
            .map_err(|e| e.to_string())?;
        next.save_atomic(&state.library_path)
            .map_err(|e| e.to_string())?;
        *guard = next;
        updated
    };
    entry.exe_exists = Path::new(&entry.exe_path).is_file();
    state
        .translation
        .sync_lookahead_to_active_sessions(
            &state.sessions,
            Some(&game_id),
            Some((
                entry.config.lookahead_preset_override,
                entry.config.preload_scene_override,
            )),
        )
        .await;
    Ok(entry)
}

#[tauri::command]
async fn rename_game_in_library(
    state: State<'_, AppState>,
    game_id: String,
    title: String,
) -> Result<GameEntry, String> {
    ensure_library_writable(&state)?;
    let mut entry = {
        let mut guard = state.library.lock().map_err(|e| e.to_string())?;
        let mut next = guard.clone();
        let updated = next
            .rename_game(&game_id, &title)
            .map_err(|e| e.to_string())?;
        next.save_atomic(&state.library_path)
            .map_err(|e| e.to_string())?;
        *guard = next;
        updated
    };
    entry.exe_exists = Path::new(&entry.exe_path).is_file();
    if let Err(err) = state
        .translation
        .rename_existing_project_title(&game_id, &entry.title)
        .await
    {
        okm_core::logging::append_default_log(
            "warn",
            "library",
            &format!("Failed to sync translation project title for {game_id}: {err}"),
        );
    }
    Ok(entry)
}

#[tauri::command]
fn relocate_game_in_library(
    state: State<'_, AppState>,
    game_id: String,
    exe_path: String,
) -> Result<GameEntry, String> {
    ensure_library_writable(&state)?;
    let target = Path::new(&exe_path);
    if !target.is_file() {
        return Err(format!("所选文件不存在：{exe_path}"));
    }
    let report = core_detect_game(target).map_err(|e| e.to_string())?;
    let mut guard = state.library.lock().map_err(|e| e.to_string())?;
    let mut next = guard.clone();
    let entry = next
        .relocate_game(&game_id, report)
        .map_err(|e| e.to_string())?;
    next.save_atomic(&state.library_path)
        .map_err(|e| e.to_string())?;
    *guard = next;
    Ok(entry)
}

#[tauri::command]
fn remove_game_from_library(state: State<'_, AppState>, game_id: String) -> Result<(), String> {
    ensure_library_writable(&state)?;
    let mut guard = state.library.lock().map_err(|e| e.to_string())?;
    let mut next = guard.clone();
    next.remove(&game_id);
    next.save_atomic(&state.library_path)
        .map_err(|e| e.to_string())?;
    *guard = next;
    let _ = okm_core::covers::delete_cached_cover(&game_id);
    Ok(())
}

fn cover_network_opts(state: &AppState) -> (bool, Option<String>) {
    match state.updater.get_settings() {
        Ok(s) => {
            let proxy = {
                let p = s.proxy_url.trim();
                if p.is_empty() {
                    None
                } else {
                    Some(p.to_string())
                }
            };
            (s.allow_online_covers, proxy)
        }
        Err(_) => (true, None),
    }
}

#[tauri::command]
fn get_game_cover_data_url(game_id: String) -> Result<Option<String>, String> {
    Ok(okm_core::covers::read_cached_cover_data_url(&game_id))
}

#[tauri::command]
async fn auto_fetch_game_cover(
    state: State<'_, AppState>,
    game_id: String,
    force: bool,
) -> Result<okm_core::covers::CoverApplyResult, String> {
    let game = {
        let guard = state.library.lock().map_err(|e| e.to_string())?;
        guard
            .games
            .iter()
            .find(|g| g.id == game_id)
            .cloned()
            .ok_or_else(|| format!("game not found: {game_id}"))?
    };

    if !force {
        if let Some(data_url) = okm_core::covers::read_cached_cover_data_url(&game_id) {
            return Ok(okm_core::covers::CoverApplyResult {
                game_id,
                has_cover: true,
                cover_source: game.cover_source.clone(),
                data_url: Some(data_url),
                official_title: None,
            });
        }
    }

    let (allow_online, proxy_url) = cover_network_opts(&state);
    let result = tokio::task::spawn_blocking(move || {
        okm_core::covers::auto_fetch_cover_for_game(&game, allow_online, proxy_url.as_deref())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;

    if result.has_cover && ensure_library_writable(&state).is_ok() {
        if let Ok(mut guard) = state.library.lock() {
            if guard
                .set_cover_source(&game_id, result.cover_source.clone(), true)
                .is_ok()
            {
                let _ = guard.save_atomic(&state.library_path);
            }
        }
    }
    Ok(result)
}

#[tauri::command]
async fn search_game_cover_candidates(
    state: State<'_, AppState>,
    game_id: String,
    query: String,
) -> Result<Vec<okm_core::covers::CoverCandidate>, String> {
    let game = {
        let guard = state.library.lock().map_err(|e| e.to_string())?;
        guard
            .games
            .iter()
            .find(|g| g.id == game_id)
            .cloned()
            .ok_or_else(|| format!("game not found: {game_id}"))?
    };
    let (allow_online, proxy_url) = cover_network_opts(&state);
    tokio::task::spawn_blocking(move || {
        okm_core::covers::search_cover_candidates(&game, &query, allow_online, proxy_url.as_deref())
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
async fn apply_game_cover_candidate(
    state: State<'_, AppState>,
    game_id: String,
    source: String,
    image_url: Option<String>,
    local_path: Option<String>,
    official_title: Option<String>,
    apply_title: bool,
) -> Result<okm_core::covers::CoverApplyResult, String> {
    ensure_library_writable(&state)?;
    let game = {
        let guard = state.library.lock().map_err(|e| e.to_string())?;
        guard
            .games
            .iter()
            .find(|g| g.id == game_id)
            .cloned()
            .ok_or_else(|| format!("game not found: {game_id}"))?
    };
    let (_, proxy_url) = cover_network_opts(&state);
    let result = tokio::task::spawn_blocking(move || {
        okm_core::covers::apply_cover_from_candidate(
            &game,
            &source,
            image_url.as_deref(),
            local_path.as_deref(),
            proxy_url.as_deref(),
            official_title,
        )
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| e.to_string())?;

    let renamed_title = {
        let mut guard = state.library.lock().map_err(|e| e.to_string())?;
        let _ = guard.set_cover_source(&game_id, result.cover_source.clone(), result.has_cover);
        let applied_title = if apply_title {
            if let Some(ref ot) = result.official_title {
                let t = ot.trim();
                if !t.is_empty() && guard.rename_game(&game_id, t).is_ok() {
                    Some(t.to_string())
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        guard
            .save_atomic(&state.library_path)
            .map_err(|e| e.to_string())?;
        applied_title
    };

    if let Some(ref new_title) = renamed_title {
        let _ = state
            .translation
            .rename_existing_project_title(&game_id, new_title)
            .await;
    }

    Ok(okm_core::covers::CoverApplyResult {
        official_title: renamed_title.or(result.official_title),
        ..result
    })
}

#[tauri::command]
fn upload_game_cover_file(
    state: State<'_, AppState>,
    game_id: String,
    file_path: String,
) -> Result<okm_core::covers::CoverApplyResult, String> {
    ensure_library_writable(&state)?;
    let result = okm_core::covers::apply_cover_from_file(&game_id, Path::new(&file_path))
        .map_err(|e| e.to_string())?;
    let mut guard = state.library.lock().map_err(|e| e.to_string())?;
    let _ = guard.set_cover_source(&game_id, result.cover_source.clone(), true);
    guard
        .save_atomic(&state.library_path)
        .map_err(|e| e.to_string())?;
    Ok(result)
}

#[tauri::command]
fn clear_game_cover(state: State<'_, AppState>, game_id: String) -> Result<(), String> {
    ensure_library_writable(&state)?;
    let _ = okm_core::covers::delete_cached_cover(&game_id);
    let mut guard = state.library.lock().map_err(|e| e.to_string())?;
    let _ = guard.set_cover_source(&game_id, None, false);
    guard
        .save_atomic(&state.library_path)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn pick_cover_image_file() -> Result<Option<String>, String> {
    unpacker_runtime::pick_single_file_dialog(
        false,
        "选择游戏封面图片".into(),
        "Image Files (*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif)\0*.png;*.jpg;*.jpeg;*.webp;*.bmp;*.gif\0All Files (*.*)\0*.*\0\0".into(),
        String::new(),
        String::new(),
    )
    .await
}

#[tauri::command]
fn list_processes() -> Result<Vec<ProcessInfo>, String> {
    list_running_processes().map_err(|e| e.to_string())
}

#[tauri::command]
fn inspect_proxy_status(game_dir: String) -> Result<ProxyStatus, String> {
    inspect_proxy(Path::new(&game_dir)).map_err(|e| e.to_string())
}

#[tauri::command]
fn uninstall_game_proxy(game_dir: String) -> Result<bool, String> {
    uninstall_proxy(Path::new(&game_dir)).map_err(|e| e.to_string())
}

#[tauri::command]
async fn preview_glossary_file(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    path: String,
    mode: GlossaryDisplayMode,
    query: String,
) -> Result<GlossaryPreview, String> {
    let store = GlossaryStore::load_file(Path::new(&path)).map_err(|e| e.to_string())?;
    let preview = store.preview(mode, &query, 200);
    state.translation.set_external_glossary(store.into_map());
    let _ = state
        .translation
        .push_external_glossary_to_active_sessions(&app, &state.sessions)
        .await;
    Ok(preview)
}

#[tauri::command]
async fn preview_glossary_text(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    raw_json: String,
    mode: GlossaryDisplayMode,
    query: String,
) -> Result<GlossaryPreview, String> {
    let store = GlossaryStore::from_json_str(&raw_json).map_err(|e| e.to_string())?;
    let preview = store.preview(mode, &query, 200);
    state.translation.set_external_glossary(store.into_map());
    let _ = state
        .translation
        .push_external_glossary_to_active_sessions(&app, &state.sessions)
        .await;
    Ok(preview)
}

#[tauri::command]
fn get_full_external_glossary(
    state: State<'_, AppState>,
) -> std::collections::HashMap<String, String> {
    state.translation.get_external_glossary()
}

#[tauri::command]
async fn apply_glossary_to_running_games(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    state
        .translation
        .push_external_glossary_to_active_sessions(&app, &state.sessions)
        .await
}

#[tauri::command]
async fn list_sessions(state: State<'_, AppState>) -> Result<Vec<SessionSummary>, String> {
    Ok(state.sessions.list_sessions().await)
}

#[tauri::command]
async fn disconnect_session(state: State<'_, AppState>, session_id: String) -> Result<bool, String> {
    state.translation.stop_session(&session_id).await;
    let _ = state
        .sessions
        .call(
            &session_id,
            "translation.configure",
            serde_json::json!({ "enabled": false, "captureUntranslated": false }),
            Duration::from_millis(400),
        )
        .await;
    let ok = state.sessions.disconnect_session(&session_id).await;
    let remaining = state.sessions.list_sessions().await;
    if !remaining.iter().any(|s| s.ready.is_some()) {
        state.sessions.disconnect_unready_sessions().await;
    }
    launcher::push_log(
        &state.launch_logs,
        "info",
        format!("Disconnected session {session_id}"),
    );
    Ok(ok)
}

#[tauri::command]
async fn disconnect_all_sessions(state: State<'_, AppState>) -> Result<usize, String> {
    let list = state.sessions.list_sessions().await;
    for s in &list {
        state.translation.stop_session(&s.session_id).await;
        if s.ready.is_some() {
            let _ = state
                .sessions
                .call(
                    &s.session_id,
                    "translation.configure",
                    serde_json::json!({ "enabled": false, "captureUntranslated": false }),
                    Duration::from_millis(300),
                )
                .await;
        }
    }
    let count = state.sessions.disconnect_all_sessions().await;
    launcher::push_log(
        &state.launch_logs,
        "info",
        format!("Disconnected all sessions ({count})"),
    );
    Ok(count)
}

#[tauri::command]
async fn rpc_call(
    state: State<'_, AppState>,
    session_id: String,
    method: String,
    params: Value,
) -> Result<Value, String> {
    let res = state
        .sessions
        .call(&session_id, &method, params, Duration::from_secs(15))
        .await;
    if let Err(ref e) = res {
        launcher::push_log(
            &state.launch_logs,
            "warn",
            format!("RPC {method} ({session_id}) failed: {e}"),
        );
    }
    res.map_err(|e| e.to_string())
}

#[tauri::command]
async fn start_demo_session(
    state: State<'_, AppState>,
    engine_id: EngineId,
) -> Result<String, String> {
    Ok(state.sessions.start_demo_session(engine_id).await)
}

#[tauri::command]
async fn start_lan_webui(state: State<'_, AppState>) -> Result<LanWebUiStatus, String> {
    let mut guard = state.lan_server.lock().await;
    if let Some(ref srv) = *guard {
        return Ok(srv.status());
    }
    let srv = LanWebUiServer::start(Arc::clone(&state.sessions), None, 17890)
        .await
        .map_err(|e| e.to_string())?;
    let st = srv.status();
    *guard = Some(srv);
    Ok(st)
}

#[tauri::command]
async fn stop_lan_webui(state: State<'_, AppState>) -> Result<LanWebUiStatus, String> {
    let mut guard = state.lan_server.lock().await;
    if let Some(srv) = guard.take() {
        srv.shutdown().await;
    }
    Ok(LanWebUiStatus {
        running: false,
        url: None,
        pin: None,
        port: None,
    })
}

#[tauri::command]
async fn get_lan_webui_status(state: State<'_, AppState>) -> Result<LanWebUiStatus, String> {
    let guard = state.lan_server.lock().await;
    if let Some(ref srv) = *guard {
        return Ok(srv.status());
    }
    Ok(LanWebUiStatus {
        running: false,
        url: None,
        pin: None,
        port: None,
    })
}

#[tauri::command]
fn list_wolf_signatures() -> Result<Vec<WolfSignatureFile>, String> {
    let candidates = [PathBuf::from("signatures/wolf"), PathBuf::from("../signatures/wolf")];
    for p in candidates {
        if p.exists() {
            return load_wolf_signatures(&p).map_err(|e| e.to_string());
        }
    }
    Ok(Vec::new())
}

fn validate_single_active_session(active_count: usize) -> Result<(), String> {
    if active_count > 0 {
        return Err("已有游戏正在连接中，请先断开当前游戏后再启动或附着新游戏".to_string());
    }
    Ok(())
}

async fn ensure_no_active_session(sessions: &SessionManager) -> Result<(), String> {
    validate_single_active_session(sessions.list_sessions().await.len())
}

#[tauri::command]
async fn launch_game(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    game_id: String,
) -> Result<LaunchResult, String> {
    ensure_no_active_session(&state.sessions).await?;
    let game = {
        let mut guard = state.library.lock().map_err(|e| e.to_string())?;
        let idx = guard
            .games
            .iter()
            .position(|g| g.id == game_id)
            .ok_or_else(|| format!("game not found: {game_id}"))?;
        if guard.games[idx].detected_engine == EngineId::Unknown
            && Path::new(&guard.games[idx].exe_path).is_file()
        {
            if let Ok(rep) = core_detect_game(Path::new(&guard.games[idx].exe_path)) {
                if rep.engine_id != EngineId::Unknown {
                    guard.games[idx].detected_engine = rep.engine_id;
                    guard.games[idx].engine_detail = rep.engine_detail;
                    guard.games[idx].warnings = rep.warnings;
                    let _ = guard.save_atomic(&state.library_path);
                }
            }
        }
        guard.games[idx].clone()
    };

    if !Path::new(&game.exe_path).is_file() {
        let msg = format!(
            "游戏主程序不存在，可能已被移动或删除：{}",
            game.exe_path
        );
        launcher::push_log(
            &state.launch_logs,
            "error",
            format!("Launch '{}' failed: {msg}", game.title),
        );
        return Err(msg);
    }

    let mut ws_guard = state.ws_bridge.lock().await;
    if ws_guard.is_none() {
        let srv = WsBridgeServer::start(Arc::clone(&state.sessions))
            .await
            .map_err(|e| e.to_string())?;
        *ws_guard = Some(srv);
    }
    let ws_ref = ws_guard.as_ref().unwrap();

    let res = launch_game_entry(
        &game,
        Arc::clone(&state.sessions),
        ws_ref,
        Arc::clone(&state.boot_mappings),
        Arc::clone(&state.launch_logs),
        Some(app),
    )
    .await;
    if let Err(ref e) = res {
        launcher::push_log(
            &state.launch_logs,
            "error",
            format!("Launch '{}' failed: {e}", game.title),
        );
    }
    res
}

fn normalize_win_path_for_match(path: &str) -> String {
    let mut s = path.replace('/', "\\");
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s.to_ascii_lowercase()
}

fn match_library_game_for_process<'a>(
    games: &'a [GameEntry],
    proc_exe: &str,
) -> Option<&'a GameEntry> {
    let exe_norm = normalize_win_path_for_match(proc_exe);
    if exe_norm.is_empty() {
        return None;
    }
    // Pass 1: exact executable path match across the entire library
    if let Some(exact) = games
        .iter()
        .find(|g| normalize_win_path_for_match(&g.exe_path) == exe_norm)
    {
        return Some(exact);
    }
    // Pass 2: boundary-safe longest work_dir prefix; refuse ambiguous ties
    let mut best_len = 0usize;
    let mut best_match: Option<&GameEntry> = None;
    let mut tied = false;
    for g in games {
        let dir_norm = normalize_win_path_for_match(&g.work_dir);
        if dir_norm.is_empty() {
            continue;
        }
        let prefix = if dir_norm.ends_with('\\') {
            dir_norm.clone()
        } else {
            format!("{dir_norm}\\")
        };
        if exe_norm.starts_with(&prefix) {
            let dlen = dir_norm.len();
            if dlen > best_len {
                best_len = dlen;
                best_match = Some(g);
                tied = false;
            } else if dlen == best_len {
                tied = true;
            }
        }
    }
    if tied {
        None
    } else {
        best_match
    }
}

#[tauri::command]
async fn attach_process(
    state: State<'_, AppState>,
    pid: u32,
    engine_id: EngineId,
    cdp_port: Option<u16>,
) -> Result<LaunchResult, String> {
    ensure_no_active_session(&state.sessions).await?;
    let proc_info = list_running_processes()
        .ok()
        .and_then(|list| list.into_iter().find(|p| p.pid == pid));
    let proc_exe_lower = proc_info
        .as_ref()
        .and_then(|p| p.exe_path.as_deref())
        .map(|s| s.replace('/', "\\").to_ascii_lowercase());
    let proc_parent_dir = proc_info
        .as_ref()
        .and_then(|p| p.exe_path.as_deref())
        .and_then(|s| Path::new(s).parent())
        .map(|p| p.to_string_lossy().into_owned());

    let session_meta = {
        let guard = state.library.lock().map_err(|e| e.to_string())?;
        let matched = proc_exe_lower
            .as_deref()
            .and_then(|exe_l| match_library_game_for_process(&guard.games, exe_l));
        if let Some(g) = matched {
            let eff_engine = g.config.engine_override.unwrap_or(g.detected_engine);
            let eff_trans_mode = if matches!(eff_engine, EngineId::Krkr | EngineId::WolfRpg) {
                okm_protocol::TranslationLaunchMode::Original
            } else {
                g.config.translation_launch_mode
            };
            SessionMeta {
                game_id: Some(g.id.clone()),
                game_title: Some(g.title.clone()),
                game_dir: Some(g.work_dir.clone()),
                pid: Some(pid),
                glossary_path: g.config.glossary_path.clone(),
                translation_launch_mode: Some(eff_trans_mode),
                lookahead_preset_override: g.config.lookahead_preset_override,
                preload_scene_override: g.config.preload_scene_override,
            }
        } else {
            SessionMeta {
                game_id: Some(format!("pid-{pid}")),
                game_title: proc_info.map(|p| p.name),
                game_dir: proc_parent_dir,
                pid: Some(pid),
                glossary_path: None,
                translation_launch_mode: Some(okm_protocol::TranslationLaunchMode::Original),
                lookahead_preset_override: None,
                preload_scene_override: None,
            }
        }
    };

    let mut ws_guard = state.ws_bridge.lock().await;
    if ws_guard.is_none() {
        let srv = WsBridgeServer::start(Arc::clone(&state.sessions))
            .await
            .map_err(|e| e.to_string())?;
        *ws_guard = Some(srv);
    }
    let ws_ref = ws_guard.as_ref().unwrap();

    let res = attach_running_process(
        pid,
        engine_id,
        cdp_port,
        Arc::clone(&state.sessions),
        ws_ref,
        Arc::clone(&state.boot_mappings),
        Arc::clone(&state.launch_logs),
        session_meta,
    )
    .await;
    if let Err(ref e) = res {
        launcher::push_log(
            &state.launch_logs,
            "error",
            format!("Attach PID {pid} failed: {e}"),
        );
    }
    res
}

#[tauri::command]
fn get_launch_logs(state: State<'_, AppState>) -> Result<Vec<LaunchLogEntry>, String> {
    let guard = state.launch_logs.lock().map_err(|e| e.to_string())?;
    Ok(guard.clone())
}

#[tauri::command]
fn clear_launch_logs(state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = state.launch_logs.lock().map_err(|e| e.to_string())?;
    guard.clear();
    Ok(())
}

#[tauri::command]
fn append_frontend_log(
    state: State<'_, AppState>,
    level: String,
    source: String,
    message: String,
) -> Result<(), String> {
    okm_core::logging::append_default_log(&level, &source, &message);
    if level.eq_ignore_ascii_case("warn") || level.eq_ignore_ascii_case("error") {
        launcher::push_log(&state.launch_logs, &level, format!("[{source}] {message}"));
    }
    Ok(())
}

#[tauri::command]
fn get_logs_dir() -> String {
    okm_core::logging::default_logs_dir()
        .to_string_lossy()
        .into_owned()
}

#[tauri::command]
fn open_logs_dir() -> Result<(), String> {
    let dir = okm_core::logging::default_logs_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe")
            .arg(&dir)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err("Only http:// or https:// URLs are allowed".into());
    }
    if trimmed
        .chars()
        .any(|c| matches!(c, '\r' | '\n' | '\0' | '"' | '`' | '|' | '&' | ';'))
    {
        return Err("Invalid characters in URL".into());
    }
    #[cfg(windows)]
    {
        std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", trimmed])
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn export_debug_logs(state: State<'_, AppState>) -> Result<String, String> {
    let dir = okm_core::logging::default_logs_dir();
    let summary = {
        let guard = state.library.lock().map_err(|e| e.to_string())?;
        let mut s = format!("Library Games ({}):\n", guard.games.len());
        for g in &guard.games {
            s.push_str(&format!(
                "- {} | engine={:?} | arch={} | mode={:?} | wolfRt={:?} | exe={}\n",
                g.title,
                g.detected_engine,
                if g.is_64_bit { "x64" } else { "x86" },
                g.config.launch_mode,
                g.config.wolf_runtime_version,
                g.exe_path
            ));
        }
        s
    };
    let zip_path = okm_core::logging::export_diagnostic_bundle(&dir, &summary)
        .map_err(|e| e.to_string())?;
    let zip_str = zip_path.to_string_lossy().into_owned();
    launcher::push_log(
        &state.launch_logs,
        "info",
        format!("Exported diagnostic bundle: {zip_str}"),
    );
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer.exe")
            .arg(format!("/select,{zip_str}"))
            .spawn();
    }
    Ok(zip_str)
}

#[tauri::command]
fn probe_wolf_exe(exe_path: String) -> Result<okm_core::wolf_signatures::WolfProbeReport, String> {
    let assets = launcher::AssetPaths::resolve();
    let sig_dir = assets
        .wolf_signatures_dir
        .unwrap_or_else(|| std::path::PathBuf::from("signatures/wolf"));
    okm_core::wolf_signatures::probe_wolf_executable(std::path::Path::new(&exe_path), &sig_dir)
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn backup_game_saves(
    game_id: String,
    game_dir: String,
) -> Result<okm_core::storage::BackupReport, String> {
    okm_core::storage::backup_game_saves(&game_id, Path::new(&game_dir)).map_err(|e| e.to_string())
}

#[tauri::command]
fn open_game_backups_dir(game_id: String) -> Result<(), String> {
    let dir = okm_core::storage::backups_dir_for_game(&game_id);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe")
            .arg(&dir)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
fn save_lock_preset(game_id: String, rules: Vec<Value>) -> Result<String, String> {
    let path = okm_core::storage::save_lock_preset(&game_id, &rules).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

#[tauri::command]
fn load_lock_preset(game_id: String) -> Result<Vec<Value>, String> {
    okm_core::storage::load_lock_preset(&game_id).map_err(|e| e.to_string())
}

#[cfg(windows)]
#[tauri::command]
async fn pick_game_exe() -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(|| {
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
        }
        let filter: Vec<u16> = "Game Executables (*.exe)\0*.exe\0All Files (*.*)\0*.*\0\0"
            .encode_utf16()
            .collect();
        let title: Vec<u16> = "选择游戏主程序 (.exe)\0".encode_utf16().collect();
        let mut buf = vec![0u16; 4096];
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
            flags: 0x0000_1808,
            n_file_offset: 0,
            n_file_extension: 0,
            lpstr_def_ext: std::ptr::null(),
            l_cust_data: 0,
            lpfn_hook: std::ptr::null_mut(),
            lp_template_name: std::ptr::null(),
            pv_reserved: std::ptr::null_mut(),
            dw_reserved: 0,
            flags_ex: 0,
        };
        let ok = unsafe { GetOpenFileNameW(&mut ofn) };
        if ok == 0 {
            return Ok(None);
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Ok(Some(String::from_utf16_lossy(&buf[..end])))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(not(windows))]
#[tauri::command]
async fn pick_game_exe() -> Result<Option<String>, String> {
    Ok(None)
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct TranslationEntriesPage {
    summary: okm_core::translation::TranslationProjectSummary,
    source_lang: String,
    target_lang: String,
    effective_source_lang: String,
    effective_target_lang: String,
    term_glossary: std::collections::HashMap<String, String>,
    total_matched: usize,
    entries: Vec<okm_core::translation::TranslationEntry>,
}

#[tauri::command]
fn list_ai_provider_presets() -> Vec<okm_core::ai_providers::AiProviderPreset> {
    okm_core::ai_providers::builtin_provider_presets()
}

#[tauri::command]
fn list_prompt_presets() -> Vec<okm_core::ai_providers::PromptPreset> {
    okm_core::ai_providers::builtin_prompt_presets()
}

#[tauri::command]
fn get_ai_provider_settings(
    state: State<'_, AppState>,
) -> Result<okm_core::ai_providers::AiProviderSettingsPublic, String> {
    state.translation.get_ai_settings_public()
}

#[tauri::command]
fn save_ai_provider(
    state: State<'_, AppState>,
    input: okm_core::ai_providers::SaveAiProviderInput,
) -> Result<okm_core::ai_providers::AiProviderSettingsPublic, String> {
    state.translation.save_ai_provider(input)
}

#[tauri::command]
fn delete_ai_provider(
    state: State<'_, AppState>,
    id: String,
) -> Result<okm_core::ai_providers::AiProviderSettingsPublic, String> {
    state.translation.delete_ai_provider(&id)
}

#[tauri::command]
fn set_active_ai_provider(
    state: State<'_, AppState>,
    id: Option<String>,
) -> Result<okm_core::ai_providers::AiProviderSettingsPublic, String> {
    state.translation.set_active_ai_provider(id)
}

#[tauri::command]
async fn save_ai_global_prefs(
    state: State<'_, AppState>,
    default_source_lang: String,
    default_target_lang: String,
    prompt_preset: String,
    custom_system_prompt: String,
    preserve_character_names: Option<bool>,
    lookahead_preset: Option<okm_protocol::LookaheadPreset>,
    preload_scene_enabled: Option<bool>,
) -> Result<okm_core::ai_providers::AiProviderSettingsPublic, String> {
    let saved = state.translation.save_ai_global_prefs_with_lookahead(
        default_source_lang,
        default_target_lang,
        prompt_preset,
        custom_system_prompt,
        preserve_character_names,
        lookahead_preset,
        preload_scene_enabled,
    )?;
    state
        .translation
        .sync_lookahead_to_active_sessions(&state.sessions, None, None)
        .await;
    Ok(saved)
}

#[tauri::command]
async fn test_ai_provider(
    state: State<'_, AppState>,
    provider_id: String,
) -> Result<okm_core::ai_client::ProviderTestResult, String> {
    state.translation.test_provider(&provider_id).await
}

#[tauri::command]
async fn fetch_ai_provider_models(
    state: State<'_, AppState>,
    provider_id: String,
) -> Result<Vec<String>, String> {
    state.translation.fetch_models(&provider_id).await
}

fn is_translation_disabled_engine(engine: EngineId) -> bool {
    matches!(engine, EngineId::WolfRpg | EngineId::Krkr)
}

fn resolve_project_engine(state: &AppState, project_id: &str) -> Option<EngineId> {
    state.library.lock().ok().and_then(|lib| {
        lib.games
            .iter()
            .find(|g| g.id == project_id)
            .map(|g| g.config.engine_override.unwrap_or(g.detected_engine))
    })
}

async fn resolve_session_engine(state: &AppState, session_id: &str) -> Option<EngineId> {
    state
        .sessions
        .list_sessions()
        .await
        .into_iter()
        .find(|s| s.session_id == session_id)
        .and_then(|s| s.ready.map(|r| r.engine_id))
}

#[tauri::command]
async fn list_translation_projects(
    state: State<'_, AppState>,
) -> Result<Vec<okm_core::translation::TranslationProjectSummary>, String> {
    let _io = state.translation.project_io_lock.lock().await;
    okm_core::translation::list_projects().map_err(|e| e.to_string())
}

#[tauri::command]
async fn delete_translation_project(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<bool, String> {
    state.translation.cancel_batch(&project_id).await;
    let _io = state.translation.project_io_lock.lock().await;
    state.translation.bump_project_generation(&project_id);
    state.translation.clear_deleted_originals(&project_id);
    okm_core::translation::delete_project(&project_id).map_err(|e| e.to_string())
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ClearProjectEntriesReport {
    cleared: usize,
    kept_locked: usize,
    total_entries: usize,
}

#[tauri::command]
async fn clear_translation_project_entries(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    title: String,
) -> Result<ClearProjectEntriesReport, String> {
    state.translation.cancel_batch(&project_id).await;
    let _io = state.translation.project_io_lock.lock().await;
    state.translation.bump_project_generation(&project_id);
    state.translation.clear_deleted_originals(&project_id);
    let mut proj = okm_core::translation::load_or_create_project(&project_id, &title)
        .map_err(|e| e.to_string())?;
    let before = proj.entries.len();
    proj.entries.retain(|e| e.locked);
    let kept_locked = proj.entries.len();
    let cleared = before.saturating_sub(kept_locked);
    if cleared > 0 {
        proj.updated_at = okm_core::translation::now_unix_secs();
        okm_core::translation::save_project_atomic(&proj).map_err(|e| e.to_string())?;
        state.translation.emit_project_updated(
            &app,
            &proj.project_id,
            0,
            0,
            kept_locked,
        );
    }
    Ok(ClearProjectEntriesReport {
        cleared,
        kept_locked,
        total_entries: kept_locked,
    })
}

fn contains_ascii_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    if h.len() < n.len() {
        return false;
    }
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

fn entry_matches_query(
    entry: &okm_core::translation::TranslationEntry,
    status_filter: &str,
    needle_lower: &str,
) -> bool {
    let status_ok = match status_filter {
        "untranslated" => entry.translated.trim().is_empty(),
        "machine" => {
            entry.status == okm_core::translation::TranslationStatus::Machine
                && !entry.translated.trim().is_empty()
        }
        "reviewed" => entry.status == okm_core::translation::TranslationStatus::Reviewed,
        "warning" => entry.warning.is_some(),
        _ => true,
    };
    if !status_ok {
        return false;
    }
    if needle_lower.is_empty() {
        return true;
    }
    contains_ascii_ignore_case(&entry.original, needle_lower)
        || contains_ascii_ignore_case(&entry.translated, needle_lower)
        || contains_ascii_ignore_case(&entry.context, needle_lower)
}

fn paginate_project_entries(
    entries: &[okm_core::translation::TranslationEntry],
    query: &str,
    status_filter: &str,
    offset: usize,
    limit: usize,
    sort_by: Option<&str>,
) -> (usize, Vec<okm_core::translation::TranslationEntry>) {
    let needle_lower = query.trim().to_ascii_lowercase();
    let lim = limit.clamp(1, 500);

    if sort_by == Some("recent") {
        let mut matched_indices: Vec<(usize, u64)> = entries
            .iter()
            .enumerate()
            .filter_map(|(idx, entry)| {
                entry_matches_query(entry, status_filter, &needle_lower)
                    .then_some((idx, entry.updated_at))
            })
            .collect();
        let total_matched = matched_indices.len();
        matched_indices.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let page = matched_indices
            .into_iter()
            .skip(offset)
            .take(lim)
            .map(|(idx, _)| entries[idx].clone())
            .collect();
        return (total_matched, page);
    }

    // Default order: single-pass count + clone only the requested page slice.
    let mut total_matched = 0usize;
    let mut page = Vec::with_capacity(lim);
    for entry in entries {
        if !entry_matches_query(entry, status_filter, &needle_lower) {
            continue;
        }
        if total_matched >= offset && page.len() < lim {
            page.push(entry.clone());
        }
        total_matched += 1;
    }
    (total_matched, page)
}

#[tauri::command]
async fn query_translation_entries(
    state: State<'_, AppState>,
    project_id: String,
    title: String,
    query: String,
    status_filter: String,
    offset: usize,
    limit: usize,
    sort_by: Option<String>,
) -> Result<TranslationEntriesPage, String> {
    let _io = state.translation.project_io_lock.lock().await;
    let mut proj = okm_core::translation::load_or_create_project(&project_id, &title)
        .map_err(|e| e.to_string())?;
    state.translation.heal_project_if_needed(
        &project_id,
        &mut proj,
        "ai-trans",
        "on load",
    )?;
    let (total_matched, page) = paginate_project_entries(
        &proj.entries,
        &query,
        status_filter.as_str(),
        offset,
        limit,
        sort_by.as_deref(),
    );
    let (default_src, default_tgt) = state.translation.get_default_langs();
    let (effective_source_lang, effective_target_lang) =
        translation_runtime::resolve_project_langs(&proj, &default_src, &default_tgt);
    Ok(TranslationEntriesPage {
        summary: proj.summary(),
        source_lang: proj.source_lang,
        target_lang: proj.target_lang,
        effective_source_lang,
        effective_target_lang,
        term_glossary: proj.term_glossary,
        total_matched,
        entries: page,
    })
}

#[tauri::command]
async fn set_translation_project_langs(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    title: String,
    source_lang: String,
    target_lang: String,
) -> Result<(String, String), String> {
    let _io = state.translation.project_io_lock.lock().await;
    let mut proj = okm_core::translation::load_or_create_project(&project_id, &title)
        .map_err(|e| e.to_string())?;
    proj.source_lang = source_lang.trim().to_string();
    proj.target_lang = target_lang.trim().to_string();
    proj.updated_at = okm_core::translation::now_unix_secs();
    okm_core::translation::save_project_atomic(&proj).map_err(|e| e.to_string())?;
    let (default_src, default_tgt) = state.translation.get_default_langs();
    let effective =
        translation_runtime::resolve_project_langs(&proj, &default_src, &default_tgt);
    state.translation.emit_project_updated(
        &app,
        &proj.project_id,
        0,
        0,
        proj.entries.len(),
    );
    Ok(effective)
}

fn validate_extract_session_binding(
    project_id: &str,
    is_library_project: bool,
    has_game_dir: bool,
    session_game_id: Option<&str>,
) -> Result<(), String> {
    if let Some(sess_gid) = session_game_id.map(str::trim).filter(|s| !s.is_empty()) {
        if (is_library_project || has_game_dir) && sess_gid != project_id {
            return Err(format!(
                "所选运行会话属于游戏 {sess_gid}，不能提取到不匹配的项目 {project_id}"
            ));
        }
    }
    Ok(())
}

type EntryStateSnapshot = std::collections::HashMap<
    String,
    (String, okm_core::translation::TranslationStatus, String, bool),
>;

fn collect_mutated_entry_originals(
    before: &EntryStateSnapshot,
    after: &[okm_core::translation::TranslationEntry],
) -> Vec<String> {
    let mut changed = Vec::new();
    let mut after_keys = std::collections::HashSet::with_capacity(after.len());
    for e in after {
        after_keys.insert(e.original.as_str());
        match before.get(&e.original) {
            None => changed.push(e.original.clone()),
            Some((tr, st, ctx, lk))
                if tr != &e.translated || *st != e.status || ctx != &e.context || *lk != e.locked =>
            {
                changed.push(e.original.clone());
            }
            _ => {}
        }
    }
    for orig in before.keys() {
        if !after_keys.contains(orig.as_str()) {
            changed.push(orig.clone());
        }
    }
    changed
}

fn snapshot_entry_states(
    entries: &[okm_core::translation::TranslationEntry],
) -> EntryStateSnapshot {
    entries
        .iter()
        .map(|e| {
            (
                e.original.clone(),
                (e.translated.clone(), e.status, e.context.clone(), e.locked),
            )
        })
        .collect()
}

#[tauri::command]
async fn extract_game_text(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    title: String,
    game_dir: Option<String>,
    engine_id: Option<EngineId>,
    session_id: Option<String>,
) -> Result<okm_core::translation::ExtractReport, String> {
    let effective_engine = engine_id.or_else(|| resolve_project_engine(&state, &project_id));
    if effective_engine.is_some_and(is_translation_disabled_engine) {
        return Err("WOLF RPG / KiriKiri 引擎的文本提取与翻译功能当前已屏蔽".into());
    }
    let has_game_dir = game_dir.as_deref().is_some_and(|d| !d.trim().is_empty());
    if let Some(sid) = session_id.as_deref().filter(|s| !s.trim().is_empty()) {
        let is_library_project = state
            .library
            .lock()
            .ok()
            .is_some_and(|lib| lib.games.iter().any(|g| g.id == project_id));
        let sess_meta = state.sessions.get_session_meta(sid).await;
        validate_extract_session_binding(
            &project_id,
            is_library_project,
            has_game_dir,
            sess_meta.as_ref().and_then(|m| m.game_id.as_deref()),
        )?;
        if resolve_session_engine(&state, sid)
            .await
            .is_some_and(is_translation_disabled_engine)
        {
            return Err("WOLF RPG / KiriKiri 引擎的文本提取与翻译功能当前已屏蔽".into());
        }
    }
    let mut all_items: Vec<(String, String)> = Vec::new();
    let mut static_found = 0usize;
    let mut runtime_found = 0usize;
    let mut notes = Vec::new();

    let mut krkr_known_storages: Vec<String> = Vec::new();
    let mut krkr_encrypted_count = 0usize;
    let mut wolf_encrypted_archives = 0usize;

    if let (Some(dir), Some(eng)) = (game_dir.as_deref(), engine_id) {
        if !dir.trim().is_empty() {
            match okm_core::translation::extract_static_game_text(Path::new(dir), eng) {
                Ok(items) => {
                    static_found = items.len();
                    all_items.extend(items);
                }
                Err(e) => notes.push(format!("静态提取提示: {e}")),
            }
            if eng == EngineId::Krkr {
                let (known, enc_cnt) = okm_core::extractors::inspect_krkr_xp3_scripts(Path::new(dir));
                krkr_known_storages = known;
                krkr_encrypted_count = enc_cnt;
            } else if eng == EngineId::WolfRpg {
                let (_ext_cnt, enc_cnt) = okm_core::extractors::inspect_wolf_archives(Path::new(dir));
                wolf_encrypted_archives = enc_cnt;
            }
        }
    }

    if let Some(sid) = session_id.as_deref().filter(|s| !s.trim().is_empty()) {
        let rt_params = if engine_id == Some(EngineId::Krkr) {
            serde_json::json!({ "knownStorages": krkr_known_storages })
        } else {
            serde_json::json!({})
        };
        let rt_timeout = if engine_id == Some(EngineId::WolfRpg) {
            Duration::from_secs(60)
        } else {
            Duration::from_secs(30)
        };
        match state
            .sessions
            .call(
                sid,
                "translation.extractRuntime",
                rt_params,
                rt_timeout,
            )
            .await
        {
            Ok(val) => {
                if let Some(arr) = val["items"].as_array() {
                    for it in arr {
                        if let Some(orig) = it["original"].as_str() {
                            let ctx = it["context"].as_str().unwrap_or("runtime").to_string();
                            all_items.push((orig.to_string(), ctx));
                            runtime_found += 1;
                        }
                    }
                }
            }
            Err(e) => {
                let msg = format!("运行时提取失败: {e}");
                okm_core::logging::append_default_log("warn", "ai-extract", &msg);
                notes.push(msg);
            }
        }
    } else if engine_id == Some(EngineId::SrpgStudio)
        && game_dir
            .as_deref()
            .is_some_and(|d| okm_core::extractors::is_srpg_dts_encrypted(Path::new(d)))
    {
        notes.push("检测到加密 SRPG Studio data.dts，请先启动游戏后再点击「提取游戏文本」，将自动通过引擎运行时提取完整数据库与词表。".into());
    } else if static_found == 0 {
        if engine_id == Some(EngineId::Krkr) && krkr_encrypted_count > 0 {
            notes.push(format!(
                "检测到加密 XP3 封包（共 {krkr_encrypted_count} 个加密脚本），请先启动游戏后再点击「提取游戏文本」，将自动通过 KiriKiri 引擎解密提取。"
            ));
        } else if engine_id == Some(EngineId::WolfRpg) && wolf_encrypted_archives > 0 {
            notes.push(format!(
                "检测到加密 WOLF Pro 封包（共 {wolf_encrypted_archives} 个加密 .wolf），请先启动游戏后再点击「提取游戏文本」，将自动从运行内存提取全库文本并支持游玩时即时捕捉补翻。"
            ));
        } else {
            notes.push("未在目录中找到明文脚本（游戏可能已封包/加密），请先启动游戏后再点击提取以执行运行时提取。".into());
        }
    }

    let _io = state.translation.project_io_lock.lock().await;
    let mut proj = okm_core::translation::load_or_create_project(&project_id, &title)
        .map_err(|e| e.to_string())?;
    let before_entries = snapshot_entry_states(&proj.entries);
    let mut pruned = okm_core::translation::prune_polluted_single_char_entries(&mut proj);
    pruned += okm_core::translation::prune_garbled_untranslated_entries(&mut proj, effective_engine);
    if pruned > 0 {
        notes.push(format!("已自动清理 {pruned} 条无效未译条目"));
    }
    let added = okm_core::translation::merge_extracted_items(&mut proj, &all_items);
    okm_core::translation::save_project_atomic(&proj).map_err(|e| e.to_string())?;
    state.translation.invalidate_healed_cache(&project_id);
    let mutated = collect_mutated_entry_originals(&before_entries, &proj.entries);
    if !mutated.is_empty() {
        state
            .translation
            .unmark_deleted_originals(&project_id, mutated.iter().map(String::as_str));
        state
            .translation
            .bump_entry_revisions(&project_id, mutated.iter().map(String::as_str));
    }
    if added > 0 || pruned > 0 {
        state.translation.emit_project_updated(
            &app,
            &proj.project_id,
            added,
            0,
            proj.entries.len(),
        );
    }

    Ok(okm_core::translation::ExtractReport {
        static_found,
        runtime_found,
        added,
        total_entries: proj.entries.len(),
        note: if notes.is_empty() {
            None
        } else {
            Some(notes.join("; "))
        },
    })
}

#[tauri::command]
async fn upsert_translation_entry(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    title: String,
    original: String,
    translated: String,
    context: Option<String>,
    locked: Option<bool>,
    status: Option<okm_core::translation::TranslationStatus>,
) -> Result<okm_core::translation::TranslationEntry, String> {
    let _io = state.translation.project_io_lock.lock().await;
    let mut proj = okm_core::translation::load_or_create_project(&project_id, &title)
        .map_err(|e| e.to_string())?;
    let now = okm_core::translation::now_unix_secs();
    let warning = if translated.trim().is_empty() {
        None
    } else {
        okm_core::ai_client::check_control_token_mismatch(&original, &translated)
    };
    let next_status = status.unwrap_or_else(|| {
        if translated.trim().is_empty() {
            okm_core::translation::TranslationStatus::Untranslated
        } else {
            okm_core::translation::TranslationStatus::Reviewed
        }
    });

    let updated = if let Some(entry) = proj.entries.iter_mut().find(|e| e.original == original) {
        entry.translated = translated;
        if let Some(c) = context {
            entry.context = c;
        }
        if let Some(lk) = locked {
            entry.locked = lk;
        }
        entry.status = next_status;
        entry.warning = warning;
        entry.updated_at = now;
        entry.clone()
    } else {
        let entry = okm_core::translation::TranslationEntry {
            original,
            translated,
            context: context.unwrap_or_default(),
            status: next_status,
            locked: locked.unwrap_or(false),
            warning,
            updated_at: now,
        };
        proj.entries.push(entry.clone());
        entry
    };
    proj.updated_at = now;
    okm_core::translation::save_project_atomic(&proj).map_err(|e| e.to_string())?;
    state.translation.invalidate_healed_cache(&project_id);
    state
        .translation
        .unmark_deleted_originals(&project_id, [updated.original.as_str()]);
    state
        .translation
        .bump_entry_revisions(&project_id, [updated.original.as_str()]);
    state
        .translation
        .emit_project_updated(&app, &proj.project_id, 0, 1, proj.entries.len());
    Ok(updated)
}

#[tauri::command]
async fn delete_translation_entries(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    title: String,
    originals: Vec<String>,
) -> Result<usize, String> {
    let del_set: std::collections::HashSet<String> = originals.into_iter().collect();
    let _io = state.translation.project_io_lock.lock().await;
    let mut proj = okm_core::translation::load_or_create_project(&project_id, &title)
        .map_err(|e| e.to_string())?;
    let before = proj.entries.len();
    proj.entries.retain(|e| !del_set.contains(&e.original));
    let removed = before - proj.entries.len();
    if removed > 0 {
        proj.updated_at = okm_core::translation::now_unix_secs();
        okm_core::translation::save_project_atomic(&proj).map_err(|e| e.to_string())?;
        state.translation.invalidate_healed_cache(&project_id);
        state
            .translation
            .mark_deleted_originals(&project_id, del_set.iter().map(String::as_str));
        state
            .translation
            .bump_entry_revisions(&project_id, del_set.iter().map(String::as_str));
        state
            .translation
            .emit_project_updated(&app, &proj.project_id, 0, removed, proj.entries.len());
    }
    Ok(removed)
}

#[tauri::command]
async fn save_term_glossary(
    state: State<'_, AppState>,
    project_id: String,
    title: String,
    term_glossary: std::collections::HashMap<String, String>,
) -> Result<okm_core::translation::TranslationProjectSummary, String> {
    let _io = state.translation.project_io_lock.lock().await;
    let mut proj = okm_core::translation::load_or_create_project(&project_id, &title)
        .map_err(|e| e.to_string())?;
    proj.term_glossary = term_glossary
        .into_iter()
        .filter(|(k, v)| !k.trim().is_empty() && !v.trim().is_empty())
        .collect();
    proj.updated_at = okm_core::translation::now_unix_secs();
    okm_core::translation::save_project_atomic(&proj).map_err(|e| e.to_string())?;
    Ok(proj.summary())
}

#[tauri::command]
async fn translate_single_entry(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    title: String,
    original: String,
    provider_id: Option<String>,
) -> Result<okm_core::translation::TranslationEntry, String> {
    state
        .translation
        .translate_single_entry(&app, &project_id, &title, &original, provider_id.as_deref())
        .await
}

#[tauri::command]
async fn get_project_dictionary(
    state: State<'_, AppState>,
    project_id: String,
    title: String,
) -> Result<std::collections::HashMap<String, String>, String> {
    let _io = state.translation.project_io_lock.lock().await;
    let proj = okm_core::translation::load_or_create_project(&project_id, &title)
        .map_err(|e| e.to_string())?;
    Ok(okm_core::translation::to_dictionary_map(&proj))
}

#[tauri::command]
async fn export_translation_file(
    state: State<'_, AppState>,
    project_id: String,
    title: String,
    file_path: String,
    format: okm_core::translation::ExportFormat,
    only_translated: bool,
) -> Result<String, String> {
    let _io = state.translation.project_io_lock.lock().await;
    let proj = okm_core::translation::load_or_create_project(&project_id, &title)
        .map_err(|e| e.to_string())?;
    let content = okm_core::translation::export_project_text(&proj, format, only_translated)
        .map_err(|e| e.to_string())?;
    std::fs::write(&file_path, content.as_bytes()).map_err(|e| e.to_string())?;
    Ok(file_path)
}

#[tauri::command]
async fn export_translation_raw(
    state: State<'_, AppState>,
    project_id: String,
    title: String,
    format: okm_core::translation::ExportFormat,
    only_translated: bool,
) -> Result<String, String> {
    let _io = state.translation.project_io_lock.lock().await;
    let proj = okm_core::translation::load_or_create_project(&project_id, &title)
        .map_err(|e| e.to_string())?;
    okm_core::translation::export_project_text(&proj, format, only_translated)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn import_translation_file(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    title: String,
    file_path: String,
    format: okm_core::translation::ImportFormat,
    merge_mode: okm_core::translation::ImportMergeMode,
    add_missing: bool,
) -> Result<okm_core::translation::ImportReport, String> {
    let raw = std::fs::read_to_string(&file_path).map_err(|e| e.to_string())?;
    let _io = state.translation.project_io_lock.lock().await;
    let mut proj = okm_core::translation::load_or_create_project(&project_id, &title)
        .map_err(|e| e.to_string())?;
    let before_entries = snapshot_entry_states(&proj.entries);
    let rep = okm_core::translation::import_project_text(
        &mut proj,
        &raw,
        format,
        merge_mode,
        add_missing,
    )
    .map_err(|e| e.to_string())?;
    let pruned = okm_core::translation::prune_polluted_single_char_entries(&mut proj);
    okm_core::translation::save_project_atomic(&proj).map_err(|e| e.to_string())?;
    state.translation.invalidate_healed_cache(&project_id);
    let mutated = collect_mutated_entry_originals(&before_entries, &proj.entries);
    if !mutated.is_empty() {
        state
            .translation
            .unmark_deleted_originals(&project_id, mutated.iter().map(String::as_str));
        state
            .translation
            .bump_entry_revisions(&project_id, mutated.iter().map(String::as_str));
    }
    if rep.added > 0 || rep.updated > 0 || pruned > 0 {
        state.translation.emit_project_updated(
            &app,
            &proj.project_id,
            rep.added,
            rep.updated,
            proj.entries.len(),
        );
    }
    Ok(rep)
}

#[tauri::command]
async fn import_translation_raw(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    title: String,
    raw_text: String,
    format: okm_core::translation::ImportFormat,
    merge_mode: okm_core::translation::ImportMergeMode,
    add_missing: bool,
) -> Result<okm_core::translation::ImportReport, String> {
    let _io = state.translation.project_io_lock.lock().await;
    let mut proj = okm_core::translation::load_or_create_project(&project_id, &title)
        .map_err(|e| e.to_string())?;
    let before_entries = snapshot_entry_states(&proj.entries);
    let rep = okm_core::translation::import_project_text(
        &mut proj,
        &raw_text,
        format,
        merge_mode,
        add_missing,
    )
    .map_err(|e| e.to_string())?;
    let pruned = okm_core::translation::prune_polluted_single_char_entries(&mut proj);
    okm_core::translation::save_project_atomic(&proj).map_err(|e| e.to_string())?;
    state.translation.invalidate_healed_cache(&project_id);
    let mutated = collect_mutated_entry_originals(&before_entries, &proj.entries);
    if !mutated.is_empty() {
        state
            .translation
            .unmark_deleted_originals(&project_id, mutated.iter().map(String::as_str));
        state
            .translation
            .bump_entry_revisions(&project_id, mutated.iter().map(String::as_str));
    }
    if rep.added > 0 || rep.updated > 0 || pruned > 0 {
        state.translation.emit_project_updated(
            &app,
            &proj.project_id,
            rep.added,
            rep.updated,
            proj.entries.len(),
        );
    }
    Ok(rep)
}

#[tauri::command]
async fn pick_open_translation_file() -> Result<Option<String>, String> {
    translation_runtime::pick_open_translation_file_dialog().await
}

#[tauri::command]
async fn pick_save_translation_file(
    default_name: String,
    default_ext: String,
) -> Result<Option<String>, String> {
    translation_runtime::pick_save_translation_file_dialog(default_name, default_ext).await
}

#[tauri::command]
async fn start_batch_translation(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    project_id: String,
    title: String,
    provider_id: Option<String>,
    scope: translation_runtime::BatchScope,
    selected_originals: Vec<String>,
) -> Result<translation_runtime::BatchJobStatus, String> {
    if resolve_project_engine(&state, &project_id).is_some_and(is_translation_disabled_engine) {
        return Err("WOLF RPG / KiriKiri 引擎的批量翻译功能当前已屏蔽".into());
    }
    state
        .translation
        .start_batch_translation(
            app,
            Arc::clone(&state.sessions),
            project_id,
            title,
            provider_id,
            scope,
            selected_originals,
        )
        .await
}

#[tauri::command]
async fn cancel_batch_translation(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<bool, String> {
    Ok(state.translation.cancel_batch(&project_id).await)
}

#[tauri::command]
async fn get_batch_translation_status(
    state: State<'_, AppState>,
    project_id: String,
) -> Result<Option<translation_runtime::BatchJobStatus>, String> {
    Ok(state.translation.get_batch_status(&project_id).await)
}

#[tauri::command]
async fn set_session_translation(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    project_id: String,
    title: String,
    mode: translation_runtime::RealtimeMode,
    provider_id: Option<String>,
) -> Result<translation_runtime::RealtimeTranslationStatus, String> {
    if resolve_project_engine(&state, &project_id).is_some_and(is_translation_disabled_engine)
        || resolve_session_engine(&state, &session_id)
            .await
            .is_some_and(is_translation_disabled_engine)
    {
        return Err("WOLF RPG / KiriKiri 引擎的实时翻译功能当前已屏蔽".into());
    }
    let (extra_glossary_path, lookahead_override, preload_override) = state
        .library
        .lock()
        .ok()
        .and_then(|lib| {
            lib.games.iter().find(|g| g.id == project_id).map(|g| {
                (
                    g.config.glossary_path.clone(),
                    g.config.lookahead_preset_override,
                    g.config.preload_scene_override,
                )
            })
        })
        .unwrap_or((None, None, None));
    state
        .translation
        .set_session_translation_with_lookahead(
            app,
            Arc::clone(&state.sessions),
            session_id,
            project_id,
            title,
            mode,
            provider_id,
            extra_glossary_path,
            lookahead_override,
            preload_override,
        )
        .await
}

#[tauri::command]
async fn get_session_translation_status(
    state: State<'_, AppState>,
    session_id: String,
) -> Result<Option<translation_runtime::RealtimeTranslationStatus>, String> {
    Ok(state.translation.get_realtime_status(&session_id).await)
}

#[tauri::command]
async fn sync_session_translation_dict(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    project_id: String,
    title: String,
) -> Result<usize, String> {
    if resolve_project_engine(&state, &project_id).is_some_and(is_translation_disabled_engine)
        || resolve_session_engine(&state, &session_id)
            .await
            .is_some_and(is_translation_disabled_engine)
    {
        return Err("WOLF RPG / KiriKiri 引擎的实时翻译功能当前已屏蔽".into());
    }
    let extra_glossary_path = state
        .library
        .lock()
        .ok()
        .and_then(|lib| {
            lib.games
                .iter()
                .find(|g| g.id == project_id)
                .and_then(|g| g.config.glossary_path.clone())
        });
    state
        .translation
        .sync_session_dict_with_app(
            Some(&app),
            &state.sessions,
            &session_id,
            &project_id,
            &title,
            extra_glossary_path.as_deref(),
        )
        .await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppState::new())
        .setup(|app| {
            if let Some(main_window) = app.get_webview_window("main") {
                window_state::restore_and_track_main_window(&main_window);
            }
            let app_handle = app.handle().clone();
            let mut rx = app.state::<AppState>().sessions.subscribe();
            let translation_rt = Arc::clone(&app.state::<AppState>().translation);
            let sessions_arc = Arc::clone(&app.state::<AppState>().sessions);
            tauri::async_runtime::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(SessionEvent::Ready { session_id, params }) => {
                            let supports_trans = !is_translation_disabled_engine(params.engine_id)
                                && params
                                    .capabilities
                                    .iter()
                                    .any(|c| c == okm_protocol::capability::TRANSLATION);
                            let sid_clone = session_id.clone();
                            let title_clone = params.game_title.clone();
                            let _ = app_handle.emit(
                                "okm:session-event",
                                FrontendSessionEvent::Ready {
                                    session_id,
                                    game_title: params.game_title,
                                },
                            );
                            if supports_trans {
                                let app_c = app_handle.clone();
                                let rt_c = Arc::clone(&translation_rt);
                                let sess_c = Arc::clone(&sessions_arc);
                                tauri::async_runtime::spawn(async move {
                                    let meta = sess_c.get_session_meta(&sid_clone).await;
                                    let (
                                        proj_id,
                                        proj_title,
                                        gloss_path,
                                        launch_mode,
                                        lookahead_ov,
                                        preload_ov,
                                    ) = match meta {
                                        Some(m) => (
                                            m.game_id.unwrap_or_else(|| title_clone.clone()),
                                            m.game_title.unwrap_or_else(|| title_clone.clone()),
                                            m.glossary_path,
                                            m.translation_launch_mode
                                                .unwrap_or(okm_protocol::TranslationLaunchMode::Original),
                                            m.lookahead_preset_override,
                                            m.preload_scene_override,
                                        ),
                                        None => (
                                            title_clone.clone(),
                                            title_clone,
                                            None,
                                            okm_protocol::TranslationLaunchMode::Original,
                                            None,
                                            None,
                                        ),
                                    };
                                    match launch_mode {
                                        okm_protocol::TranslationLaunchMode::Original => {
                                            okm_core::logging::append_default_log(
                                                "info",
                                                "ai-trans",
                                                &format!(
                                                    "Launch translation mode=Original; skipping auto-translation for session {sid_clone}"
                                                ),
                                            );
                                        }
                                        okm_protocol::TranslationLaunchMode::Local => {
                                            if let Ok(st) = rt_c
                                                .set_session_translation_with_lookahead(
                                                    app_c,
                                                    sess_c,
                                                    sid_clone.clone(),
                                                    proj_id,
                                                    proj_title,
                                                    translation_runtime::RealtimeMode::LocalOnly,
                                                    None,
                                                    gloss_path,
                                                    lookahead_ov,
                                                    preload_ov,
                                                )
                                                .await
                                            {
                                                okm_core::logging::append_default_log(
                                                    "info",
                                                    "ai-trans",
                                                    &format!(
                                                        "Auto-applied {} translation entries (Local) to session {sid_clone}",
                                                        st.dict_size
                                                    ),
                                                );
                                            }
                                        }
                                        okm_protocol::TranslationLaunchMode::LocalPlusAi => {
                                            match rt_c
                                                .set_session_translation_with_lookahead(
                                                    app_c.clone(),
                                                    Arc::clone(&sess_c),
                                                    sid_clone.clone(),
                                                    proj_id.clone(),
                                                    proj_title.clone(),
                                                    translation_runtime::RealtimeMode::LocalPlusAi,
                                                    None,
                                                    gloss_path.clone(),
                                                    lookahead_ov,
                                                    preload_ov,
                                                )
                                                .await
                                            {
                                                Ok(st) => {
                                                    okm_core::logging::append_default_log(
                                                        "info",
                                                        "ai-trans",
                                                        &format!(
                                                            "Auto-started LocalPlusAi (dict={}) on session {sid_clone}",
                                                            st.dict_size
                                                        ),
                                                    );
                                                }
                                                Err(e) => {
                                                    okm_core::logging::append_default_log(
                                                        "warn",
                                                        "ai-trans",
                                                        &format!(
                                                            "LocalPlusAi init failed ({e}); falling back to LocalOnly on session {sid_clone}"
                                                        ),
                                                    );
                                                    let _ = rt_c
                                                        .set_session_translation_with_lookahead(
                                                            app_c,
                                                            sess_c,
                                                            sid_clone,
                                                            proj_id,
                                                            proj_title,
                                                            translation_runtime::RealtimeMode::LocalOnly,
                                                            None,
                                                            gloss_path,
                                                            lookahead_ov,
                                                            preload_ov,
                                                        )
                                                        .await;
                                                }
                                            }
                                        }
                                    }
                                });
                            }
                        }
                        Ok(SessionEvent::Closed { session_id, .. }) => {
                            translation_rt.stop_session(&session_id).await;
                            let _ = app_handle.emit(
                                "okm:session-event",
                                FrontendSessionEvent::Closed { session_id },
                            );
                        }
                        Ok(SessionEvent::Notification { .. }) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_app_info,
            get_config_corruptions,
            reload_corrupted_config,
            backup_and_reset_corrupted_config,
            list_engines,
            detect_game,
            pick_game_exe,
            list_library,
            add_game_to_library,
            update_game_config,
            rename_game_in_library,
            relocate_game_in_library,
            remove_game_from_library,
            get_game_cover_data_url,
            auto_fetch_game_cover,
            search_game_cover_candidates,
            apply_game_cover_candidate,
            upload_game_cover_file,
            clear_game_cover,
            pick_cover_image_file,
            list_processes,
            inspect_proxy_status,
            uninstall_game_proxy,
            preview_glossary_file,
            preview_glossary_text,
            get_full_external_glossary,
            apply_glossary_to_running_games,
            list_sessions,
            disconnect_session,
            disconnect_all_sessions,
            rpc_call,
            start_demo_session,
            start_lan_webui,
            stop_lan_webui,
            get_lan_webui_status,
            list_wolf_signatures,
            probe_wolf_exe,
            launch_game,
            attach_process,
            get_launch_logs,
            clear_launch_logs,
            append_frontend_log,
            get_logs_dir,
            open_logs_dir,
            open_external_url,
            export_debug_logs,
            backup_game_saves,
            open_game_backups_dir,
            save_lock_preset,
            load_lock_preset,
            list_ai_provider_presets,
            list_prompt_presets,
            get_ai_provider_settings,
            save_ai_provider,
            delete_ai_provider,
            set_active_ai_provider,
            save_ai_global_prefs,
            test_ai_provider,
            fetch_ai_provider_models,
            list_translation_projects,
            delete_translation_project,
            query_translation_entries,
            set_translation_project_langs,
            extract_game_text,
            clear_translation_project_entries,
            upsert_translation_entry,
            delete_translation_entries,
            save_term_glossary,
            translate_single_entry,
            get_project_dictionary,
            export_translation_file,
            export_translation_raw,
            import_translation_file,
            import_translation_raw,
            pick_open_translation_file,
            pick_save_translation_file,
            start_batch_translation,
            cancel_batch_translation,
            get_batch_translation_status,
            set_session_translation,
            get_session_translation_status,
            sync_session_translation_dict,
            unpack_get_settings,
            unpack_save_settings,
            unpack_list_engines,
            unpack_analyze_paths,
            unpack_list_passwords,
            unpack_upsert_password,
            unpack_delete_password,
            unpack_toggle_pin_password,
            unpack_import_passwords_file,
            unpack_export_passwords_file,
            unpack_list_history,
            unpack_clear_history,
            unpack_start,
            unpack_cancel,
            unpack_is_running,
            unpack_scan_games,
            unpack_open_dir,
            pick_unpack_files,
            pick_unpack_folder,
            pick_tool_exe,
            pick_open_password_dict,
            pick_save_password_dict,
            get_update_settings,
            save_update_settings,
            get_last_update_error,
            clear_last_update_error,
            confirm_update_startup,
            check_for_updates,
            download_and_stage_update,
            cancel_update_download,
            apply_staged_update_and_restart,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Gemikami Atelier Tauri application");
}

#[tauri::command]
fn unpack_get_settings(
    state: State<'_, AppState>,
) -> Result<okm_core::unpacker::UnpackSettings, String> {
    state.unpacker.get_settings()
}

#[tauri::command]
fn unpack_save_settings(
    state: State<'_, AppState>,
    settings: okm_core::unpacker::UnpackSettings,
) -> Result<okm_core::unpacker::UnpackSettings, String> {
    state.unpacker.save_settings(settings)
}

#[tauri::command]
fn unpack_list_engines(
    state: State<'_, AppState>,
) -> Result<Vec<okm_core::unpacker::EngineInfo>, String> {
    state.unpacker.list_engines()
}

#[tauri::command]
async fn unpack_analyze_paths(
    state: State<'_, AppState>,
    paths: Vec<String>,
) -> Result<Vec<okm_core::unpacker::AnalysisReport>, String> {
    let runtime = Arc::clone(&state.unpacker);
    tokio::task::spawn_blocking(move || runtime.analyze_paths(paths))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn unpack_list_passwords(
    state: State<'_, AppState>,
) -> Result<Vec<okm_core::unpacker::UnpackPasswordEntry>, String> {
    state.unpacker.list_passwords()
}

#[tauri::command]
fn unpack_upsert_password(
    state: State<'_, AppState>,
    id: Option<String>,
    password: String,
    label: String,
    category: String,
    pinned: bool,
) -> Result<okm_core::unpacker::UnpackPasswordEntry, String> {
    state
        .unpacker
        .upsert_password(id, password, label, category, pinned)
}

#[tauri::command]
fn unpack_delete_password(state: State<'_, AppState>, id: String) -> Result<bool, String> {
    state.unpacker.delete_password(id)
}

#[tauri::command]
fn unpack_toggle_pin_password(
    state: State<'_, AppState>,
    id: String,
) -> Result<Option<okm_core::unpacker::UnpackPasswordEntry>, String> {
    state.unpacker.toggle_pin_password(id)
}

#[tauri::command]
fn unpack_import_passwords_file(
    state: State<'_, AppState>,
    file_path: String,
) -> Result<okm_core::unpacker::PasswordImportReport, String> {
    state.unpacker.import_passwords_file(file_path)
}

#[tauri::command]
fn unpack_export_passwords_file(
    state: State<'_, AppState>,
    file_path: String,
    format: String,
) -> Result<(), String> {
    state.unpacker.export_passwords_file(file_path, format)
}

#[tauri::command]
fn unpack_list_history(
    state: State<'_, AppState>,
) -> Result<Vec<okm_core::unpacker::UnpackHistoryEntry>, String> {
    state.unpacker.list_history()
}

#[tauri::command]
fn unpack_clear_history(state: State<'_, AppState>) -> Result<(), String> {
    state.unpacker.clear_history()
}

#[tauri::command]
fn unpack_start(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    request: okm_core::unpacker::ExtractRequest,
) -> Result<String, String> {
    state.unpacker.start_extract(app, request)
}

#[tauri::command]
fn unpack_cancel(state: State<'_, AppState>) -> bool {
    state.unpacker.cancel_current()
}

#[tauri::command]
fn unpack_is_running(state: State<'_, AppState>) -> bool {
    state.unpacker.is_running()
}

#[tauri::command]
async fn unpack_scan_games(
    state: State<'_, AppState>,
    dir_path: String,
) -> Result<Vec<okm_core::unpacker::DetectedGameCandidate>, String> {
    let runtime = Arc::clone(&state.unpacker);
    tokio::task::spawn_blocking(move || runtime.scan_games(dir_path))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
fn unpack_open_dir(path: String) -> Result<(), String> {
    let p = Path::new(&path);
    if !p.is_dir() {
        return Err(format!("输出目录不存在：{}", p.display()));
    }
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe")
            .arg(p)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
async fn pick_unpack_files() -> Result<Vec<String>, String> {
    unpacker_runtime::pick_unpack_files_dialog().await
}

#[tauri::command]
async fn pick_unpack_folder(title: Option<String>) -> Result<Option<String>, String> {
    unpacker_runtime::pick_folder_dialog(title.unwrap_or_else(|| "选择文件夹".into())).await
}

#[tauri::command]
async fn pick_tool_exe(title: Option<String>) -> Result<Option<String>, String> {
    unpacker_runtime::pick_single_file_dialog(
        false,
        title.unwrap_or_else(|| "选择引擎可执行文件 (.exe)".into()),
        "Executables (*.exe)\0*.exe\0All Files (*.*)\0*.*\0\0".into(),
        String::new(),
        "exe".into(),
    )
    .await
}

#[tauri::command]
async fn pick_open_password_dict() -> Result<Option<String>, String> {
    unpacker_runtime::pick_single_file_dialog(
        false,
        "导入密码字典 (JSON / TXT)".into(),
        "Dictionary (*.json;*.txt)\0*.json;*.txt\0JSON (*.json)\0*.json\0Text (*.txt)\0*.txt\0All Files (*.*)\0*.*\0\0".into(),
        String::new(),
        String::new(),
    )
    .await
}

#[tauri::command]
async fn pick_save_password_dict(default_name: String, default_ext: String) -> Result<Option<String>, String> {
    unpacker_runtime::pick_single_file_dialog(
        true,
        "导出密码字典".into(),
        "JSON (*.json)\0*.json\0Text (*.txt)\0*.txt\0All Files (*.*)\0*.*\0\0".into(),
        default_name,
        default_ext,
    )
    .await
}

#[tauri::command]
fn get_update_settings(
    state: State<'_, AppState>,
) -> Result<okm_core::updater::UpdateSettings, String> {
    state.updater.get_settings()
}

#[tauri::command]
fn save_update_settings(
    state: State<'_, AppState>,
    settings: okm_core::updater::UpdateSettings,
) -> Result<okm_core::updater::UpdateSettings, String> {
    state.updater.save_settings(settings)
}

#[tauri::command]
fn get_last_update_error(
    state: State<'_, AppState>,
) -> Option<okm_core::updater::LastUpdateError> {
    state.updater.get_last_error()
}

#[tauri::command]
fn clear_last_update_error(state: State<'_, AppState>) {
    state.updater.clear_last_error();
}

#[tauri::command]
async fn confirm_update_startup(state: State<'_, AppState>) -> Result<bool, String> {
    let updater = Arc::clone(&state.updater);
    tokio::task::spawn_blocking(move || updater.confirm_startup())
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn check_for_updates(
    state: State<'_, AppState>,
) -> Result<okm_core::updater::UpdateCheckResult, String> {
    let updater = Arc::clone(&state.updater);
    tokio::task::spawn_blocking(move || updater.check_updates())
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn download_and_stage_update(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    check: okm_core::updater::UpdateCheckResult,
) -> Result<okm_core::updater::StagedUpdateInfo, String> {
    let updater = Arc::clone(&state.updater);
    tokio::task::spawn_blocking(move || updater.download_and_stage(app, check))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
fn cancel_update_download(state: State<'_, AppState>) -> bool {
    state.updater.cancel_download()
}

#[tauri::command]
async fn apply_staged_update_and_restart(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let has_active_sessions = !state.sessions.list_sessions().await.is_empty();
    let unpacker_running = state.unpacker.is_running();
    state
        .updater
        .apply_staged(app, has_active_sessions, unpacker_running)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_extract_session_binding_prevents_cross_project_mixing() {
        // Library project C cannot pull runtime text from game B's session.
        assert!(validate_extract_session_binding("proj_c", true, true, Some("game_b")).is_err());
        assert!(validate_extract_session_binding("proj_c", true, false, Some("game_b")).is_err());
        // Project with explicit static game_dir cannot mix with another game's session.
        assert!(validate_extract_session_binding("custom_1", false, true, Some("game_b")).is_err());
        // Matching library project & session is allowed.
        assert!(validate_extract_session_binding("game_b", true, true, Some("game_b")).is_ok());
        // Custom project with no static game_dir may explicitly pull from a chosen session.
        assert!(validate_extract_session_binding("custom_1", false, false, Some("game_b")).is_ok());
        // Missing session game_id (e.g. demo/unmapped attach) is allowed.
        assert!(validate_extract_session_binding("proj_c", true, true, None).is_ok());
    }

    #[test]
    fn validate_single_active_session_blocks_concurrent_games() {
        assert!(validate_single_active_session(0).is_ok());
        assert!(validate_single_active_session(1).is_err());
        assert!(validate_single_active_session(2).is_err());
    }

    #[test]
    fn library_upsert_rolls_back_in_memory_when_save_fails() {
        let dir = std::env::temp_dir().join(format!(
            "okm_test_lib_rb_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let lib_path = dir.join("library.json");
        // Block atomic temp file creation by making library.json.tmp a directory
        std::fs::create_dir_all(lib_path.with_extension("json.tmp")).unwrap();

        let mut store = LibraryStore::default();
        let report = DetectionReport {
            exe_path: r"D:\Games\Rollback\Game.exe".into(),
            work_dir: r"D:\Games\Rollback".into(),
            title_guess: "Rollback".into(),
            engine_id: EngineId::Unknown,
            engine_detail: None,
            arch: okm_protocol::PeArch::X64,
            is_dotnet: false,
            packer: okm_protocol::PackerKind::None,
            recommended_launch_mode: okm_protocol::LaunchMode::Oep,
            warnings: Vec::new(),
        };
        assert!(upsert_and_save_library(&mut store, &lib_path, report).is_err());
        assert!(store.games.is_empty(), "failed save must not mutate in-memory library");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn attach_process_matching_respects_exact_path_boundary_and_longest_prefix() {
        let mk = |id: &str, exe: &str, dir: &str| GameEntry {
            id: id.into(),
            title: id.into(),
            exe_path: exe.into(),
            work_dir: dir.into(),
            detected_engine: EngineId::Unknown,
            is_64_bit: true,
            packer: okm_protocol::PackerKind::None,
            engine_detail: None,
            warnings: Vec::new(),
            config: GameConfig::default(),
            exe_exists: true,
            cover_source: None,
            has_cover: false,
        };
        let g1 = mk("g1", r"D:\Games\Game\Game.exe", r"D:\Games\Game");
        let g2 = mk("g2", r"D:\Games\Game2\Game.exe", r"D:\Games\Game2");

        // Order-independent exact match and boundary-safe child process match
        for order in [[g1.clone(), g2.clone()], [g2.clone(), g1.clone()]] {
            assert_eq!(
                match_library_game_for_process(&order, r"D:\Games\Game2\Game.exe").map(|g| g.id.as_str()),
                Some("g2")
            );
            assert_eq!(
                match_library_game_for_process(&order, r"d:/games/game2/bin/helper.exe").map(|g| g.id.as_str()),
                Some("g2")
            );
            assert!(
                match_library_game_for_process(&order, r"D:\Games\Game20\other.exe").is_none()
            );
        }

        // Longest nested work_dir wins
        let ga = mk("a", r"D:\Games\A\A.exe", r"D:\Games\A");
        let gsub = mk("sub", r"D:\Games\A\Sub\Sub.exe", r"D:\Games\A\Sub");
        assert_eq!(
            match_library_game_for_process(&[ga.clone(), gsub.clone()], r"D:\Games\A\Sub\child.exe").map(|g| g.id.as_str()),
            Some("sub")
        );

        // Ambiguous tie on identical work_dir returns None for unknown child process
        let t1 = mk("t1", r"D:\Games\Shared\One.exe", r"D:\Games\Shared");
        let t2 = mk("t2", r"D:\Games\Shared\Two.exe", r"D:\Games\Shared");
        assert!(
            match_library_game_for_process(&[t1, t2], r"D:\Games\Shared\helper.exe").is_none()
        );
    }

    #[test]
    fn paginate_project_entries_handles_default_recent_filters_and_case_insensitive_search() {
        use okm_core::translation::{TranslationEntry, TranslationStatus};
        let mk = |orig: &str, tr: &str, ctx: &str, st: TranslationStatus, warn: Option<&str>, ts: u64| {
            TranslationEntry {
                original: orig.into(),
                translated: tr.into(),
                context: ctx.into(),
                status: st,
                locked: false,
                warning: warn.map(str::to_string),
                updated_at: ts,
            }
        };
        let entries = vec![
            mk("Alpha Sword", "阿尔法之剑", "item", TranslationStatus::Reviewed, None, 10),
            mk("Beta Potion", "", "item", TranslationStatus::Untranslated, None, 30),
            mk("Gamma Shield", "伽马盾", "equip", TranslationStatus::Machine, Some("tag"), 20),
            mk("ALPHA Bow", "阿尔法弓", "weapon", TranslationStatus::Machine, None, 20),
            mk("こんにちは世界", "你好世界", "dialogue", TranslationStatus::Reviewed, None, 5),
        ];

        // Default order single-pass pagination
        let (tot, p1) = paginate_project_entries(&entries, "", "all", 1, 2, None);
        assert_eq!(tot, 5);
        assert_eq!(p1.len(), 2);
        assert_eq!(p1[0].original, "Beta Potion");
        assert_eq!(p1[1].original, "Gamma Shield");

        // Offset past end returns empty slice with exact total count
        let (tot_oob, p_oob) = paginate_project_entries(&entries, "", "all", 99, 10, None);
        assert_eq!((tot_oob, p_oob.len()), (5, 0));

        // Case-insensitive ASCII + CJK search
        let (tot_a, p_a) = paginate_project_entries(&entries, "  alpha ", "all", 0, 10, None);
        assert_eq!(tot_a, 2);
        assert_eq!(p_a[0].original, "Alpha Sword");
        assert_eq!(p_a[1].original, "ALPHA Bow");

        let (tot_jp, p_jp) = paginate_project_entries(&entries, "こんにちは", "all", 0, 10, None);
        assert_eq!(tot_jp, 1);
        assert_eq!(p_jp[0].translated, "你好世界");

        // Status filters
        let (tot_m, p_m) = paginate_project_entries(&entries, "", "machine", 0, 10, None);
        assert_eq!(tot_m, 2);
        assert_eq!(p_m[0].original, "Gamma Shield");
        assert_eq!(p_m[1].original, "ALPHA Bow");
        let (tot_w, p_w) = paginate_project_entries(&entries, "", "warning", 0, 10, None);
        assert_eq!((tot_w, p_w[0].original.as_str()), (1, "Gamma Shield"));

        // Recent sort order: descending updated_at with stable original order on ties
        let (tot_r, p_r) = paginate_project_entries(&entries, "", "all", 0, 3, Some("recent"));
        assert_eq!(tot_r, 5);
        assert_eq!(
            p_r.iter().map(|e| e.original.as_str()).collect::<Vec<_>>(),
            vec!["Beta Potion", "Gamma Shield", "ALPHA Bow"]
        );
    }
}
