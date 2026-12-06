mod launcher;

use launcher::{
    attach_running_process, launch_game_entry, LaunchLogEntry, LaunchResult,
};
use okm_core::boot_config::BootConfigMapping;
use okm_core::detector::detect_game as core_detect_game;
use okm_core::glossary::{GlossaryPreview, GlossaryStore};
use okm_core::lan_webui::{LanWebUiServer, LanWebUiStatus};
use okm_core::library::{default_library_path, GameConfig, GameEntry, LibraryStore};
use okm_core::session::{
    run_ipc_selftest as core_run_ipc_selftest, SelftestReport, SessionEvent, SessionManager,
    SessionSummary,
};
use okm_core::ws_bridge::WsBridgeServer;
use okm_core::wolf_runtime::{
    default_wolf_runtimes_dir, import_wolf_runtime as core_import_wolf_runtime,
    known_official_wolf_versions, list_imported_wolf_runtimes,
    remove_wolf_runtime as core_remove_wolf_runtime, WolfRuntimeCatalogItem, WolfRuntimeManifest,
    WOLF_OFFICIAL_URL,
};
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
    sessions: Arc<SessionManager>,
    lan_server: AsyncMutex<Option<LanWebUiServer>>,
    ws_bridge: AsyncMutex<Option<WsBridgeServer>>,
    boot_mappings: Arc<Mutex<Vec<BootConfigMapping>>>,
    launch_logs: Arc<Mutex<Vec<LaunchLogEntry>>>,
}

impl AppState {
    pub fn new() -> Self {
        okm_core::logging::init_app_log(env!("CARGO_PKG_VERSION"));
        let library_path = default_library_path();
        let library = LibraryStore::load_or_default(&library_path).unwrap_or_default();
        Self {
            library_path,
            library: Mutex::new(library),
            sessions: Arc::new(SessionManager::new()),
            lan_server: AsyncMutex::new(None),
            ws_bridge: AsyncMutex::new(None),
            boot_mappings: Arc::new(Mutex::new(Vec::new())),
            launch_logs: Arc::new(Mutex::new(Vec::new())),
        }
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

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WolfRuntimeOverview {
    pub official_url: &'static str,
    pub catalog: Vec<WolfRuntimeCatalogItem>,
    pub imported: Vec<WolfRuntimeManifest>,
    pub runtimes_dir: String,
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
async fn run_ipc_selftest() -> Result<SelftestReport, String> {
    core_run_ipc_selftest().await.map_err(|e| e.to_string())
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
    if changed {
        let _ = guard.save_atomic(&state.library_path);
    }
    Ok(guard.games.clone())
}

#[tauri::command]
fn add_game_to_library(state: State<'_, AppState>, exe_path: String) -> Result<GameEntry, String> {
    let report = core_detect_game(Path::new(&exe_path)).map_err(|e| e.to_string())?;
    let mut guard = state.library.lock().map_err(|e| e.to_string())?;
    let entry = guard.upsert_from_detection(report);
    guard
        .save_atomic(&state.library_path)
        .map_err(|e| e.to_string())?;
    Ok(entry)
}

#[tauri::command]
fn update_game_config(
    state: State<'_, AppState>,
    game_id: String,
    config: GameConfig,
) -> Result<GameEntry, String> {
    let mut guard = state.library.lock().map_err(|e| e.to_string())?;
    let entry = guard
        .update_config(&game_id, config)
        .map_err(|e| e.to_string())?;
    guard
        .save_atomic(&state.library_path)
        .map_err(|e| e.to_string())?;
    Ok(entry)
}

#[tauri::command]
fn remove_game_from_library(state: State<'_, AppState>, game_id: String) -> Result<(), String> {
    let mut guard = state.library.lock().map_err(|e| e.to_string())?;
    guard.remove(&game_id);
    guard
        .save_atomic(&state.library_path)
        .map_err(|e| e.to_string())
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
fn preview_glossary_file(
    path: String,
    mode: GlossaryDisplayMode,
    query: String,
) -> Result<GlossaryPreview, String> {
    let store = GlossaryStore::load_file(Path::new(&path)).map_err(|e| e.to_string())?;
    Ok(store.preview(mode, &query, 200))
}

#[tauri::command]
fn preview_glossary_text(
    raw_json: String,
    mode: GlossaryDisplayMode,
    query: String,
) -> Result<GlossaryPreview, String> {
    let store = GlossaryStore::from_json_str(&raw_json).map_err(|e| e.to_string())?;
    Ok(store.preview(mode, &query, 200))
}

#[tauri::command]
async fn list_sessions(state: State<'_, AppState>) -> Result<Vec<SessionSummary>, String> {
    Ok(state.sessions.list_sessions().await)
}

#[tauri::command]
async fn disconnect_session(state: State<'_, AppState>, session_id: String) -> Result<bool, String> {
    Ok(state.sessions.disconnect_session(&session_id).await)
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
    let dist_dir = PathBuf::from("../frontend/dist");
    let srv = LanWebUiServer::start(
        Arc::clone(&state.sessions),
        dist_dir.exists().then_some(dist_dir),
        17890,
    )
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
fn list_wolf_runtimes() -> Result<WolfRuntimeOverview, String> {
    let base = default_wolf_runtimes_dir();
    let imported = list_imported_wolf_runtimes(&base).map_err(|e| e.to_string())?;
    Ok(WolfRuntimeOverview {
        official_url: WOLF_OFFICIAL_URL,
        catalog: known_official_wolf_versions(),
        imported,
        runtimes_dir: base.to_string_lossy().to_string(),
    })
}

#[tauri::command]
fn import_wolf_runtime(version: String, source_path: String) -> Result<WolfRuntimeManifest, String> {
    let base = default_wolf_runtimes_dir();
    core_import_wolf_runtime(&base, &version, Path::new(&source_path)).map_err(|e| e.to_string())
}

#[tauri::command]
fn remove_wolf_runtime(version: String) -> Result<bool, String> {
    let base = default_wolf_runtimes_dir();
    core_remove_wolf_runtime(&base, &version).map_err(|e| e.to_string())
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

#[tauri::command]
async fn launch_game(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    game_id: String,
) -> Result<LaunchResult, String> {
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

#[tauri::command]
async fn attach_process(
    state: State<'_, AppState>,
    pid: u32,
    engine_id: EngineId,
    cdp_port: Option<u16>,
) -> Result<LaunchResult, String> {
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

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(AppState::new())
        .setup(|app| {
            let app_handle = app.handle().clone();
            let mut rx = app.state::<AppState>().sessions.subscribe();
            tauri::async_runtime::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(SessionEvent::Ready { session_id, params }) => {
                            let _ = app_handle.emit(
                                "okm:session-event",
                                FrontendSessionEvent::Ready {
                                    session_id,
                                    game_title: params.game_title,
                                },
                            );
                        }
                        Ok(SessionEvent::Closed { session_id }) => {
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
            list_engines,
            run_ipc_selftest,
            detect_game,
            pick_game_exe,
            list_library,
            add_game_to_library,
            update_game_config,
            remove_game_from_library,
            list_processes,
            inspect_proxy_status,
            uninstall_game_proxy,
            preview_glossary_file,
            preview_glossary_text,
            list_sessions,
            disconnect_session,
            rpc_call,
            start_demo_session,
            start_lan_webui,
            stop_lan_webui,
            get_lan_webui_status,
            list_wolf_runtimes,
            import_wolf_runtime,
            remove_wolf_runtime,
            list_wolf_signatures,
            probe_wolf_exe,
            launch_game,
            attach_process,
            get_launch_logs,
            clear_launch_logs,
            append_frontend_log,
            get_logs_dir,
            open_logs_dir,
            export_debug_logs,
            backup_game_saves,
            open_game_backups_dir,
            save_lock_preset,
            load_lock_preset,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Gemikami Atelier Tauri application");
}
