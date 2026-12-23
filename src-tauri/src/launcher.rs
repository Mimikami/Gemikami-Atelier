use okm_core::boot_config::BootConfigMapping;
use okm_core::cdp::{
    build_mvmz_injection_script, build_tyrano_injection_script, pick_free_port, wait_and_inject_cdp,
};
use okm_core::library::GameEntry;
use okm_core::session::{SessionManager, SessionMeta};
use okm_core::transport::{generate_auth_nonce, generate_pipe_name, NamedPipeServer};
use okm_core::ws_bridge::WsBridgeServer;
use okm_injector::{
    attach_pid, deploy_proxy, is_process_alive, launch_oep_suspended, list_running_processes,
    uninstall_proxy, wait_for_external_process,
};
use okm_protocol::{BootConfig, EngineId, LaunchMode, ProxyKind};
use serde::Serialize;
use serde_json::Value;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchLogEntry {
    pub timestamp_ms: u64,
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchResult {
    pub pid: Option<u32>,
    pub pipe_name: String,
    pub ws_url: String,
    pub cdp_port: Option<u16>,
    pub mode: LaunchMode,
    pub message: String,
}

pub struct AssetPaths {
    pub injector_x86: Option<PathBuf>,
    pub proxy_dll_x64: Option<PathBuf>,
    pub proxy_dll_x86: Option<PathBuf>,
    pub mvmz_hook_x64: Option<PathBuf>,
    pub mvmz_hook_x86: Option<PathBuf>,
    pub rgss_hook_x64: Option<PathBuf>,
    pub rgss_hook_x86: Option<PathBuf>,
    pub wolf_hook_x64: Option<PathBuf>,
    pub wolf_hook_x86: Option<PathBuf>,
    pub renpy_hook_x64: Option<PathBuf>,
    pub renpy_hook_x86: Option<PathBuf>,
    pub krkr_hook_x64: Option<PathBuf>,
    pub krkr_hook_x86: Option<PathBuf>,
    pub srpg_hook_x64: Option<PathBuf>,
    pub srpg_hook_x86: Option<PathBuf>,
    pub mvmz_agent_js: Option<PathBuf>,
    pub tyrano_agent_js: Option<PathBuf>,
    pub renpy_agent_py: Option<PathBuf>,
    pub krkr_agent_tjs: Option<PathBuf>,
    pub srpg_agent_js: Option<PathBuf>,
    pub wolf_signatures_dir: Option<PathBuf>,
}

fn find_first_existing(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|p| p.is_file()).cloned()
}

fn find_first_existing_dir(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|p| p.is_dir()).cloned()
}

impl AssetPaths {
    pub fn resolve() -> Self {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));

        Self {
            injector_x86: find_first_existing(&[
                exe_dir.join("okm-injector-x86.exe"),
                PathBuf::from("target/i686-pc-windows-msvc/release/okm-injector.exe"),
                PathBuf::from("../target/i686-pc-windows-msvc/release/okm-injector.exe"),
            ]),
            proxy_dll_x64: find_first_existing(&[
                exe_dir.join("hooks/okm_proxy_dll.dll"),
                PathBuf::from("target/release/okm_proxy_dll.dll"),
                PathBuf::from("target/debug/okm_proxy_dll.dll"),
                PathBuf::from("../target/release/okm_proxy_dll.dll"),
                PathBuf::from("../target/debug/okm_proxy_dll.dll"),
            ]),
            proxy_dll_x86: find_first_existing(&[
                exe_dir.join("hooks/okm_proxy_dll_x86.dll"),
                PathBuf::from("target/i686-pc-windows-msvc/release/okm_proxy_dll.dll"),
                PathBuf::from("../target/i686-pc-windows-msvc/release/okm_proxy_dll.dll"),
            ]),
            mvmz_hook_x64: find_first_existing(&[
                exe_dir.join("hooks/okm_mvmz_hook.dll"),
                PathBuf::from("native/build-x64/hook-mvmz/okm_mvmz_hook.dll"),
                PathBuf::from("native/build/hook-mvmz/okm_mvmz_hook.dll"),
                PathBuf::from("../native/build-x64/hook-mvmz/okm_mvmz_hook.dll"),
                PathBuf::from("../native/build/hook-mvmz/okm_mvmz_hook.dll"),
            ]),
            mvmz_hook_x86: find_first_existing(&[
                exe_dir.join("hooks/okm_mvmz_hook_x86.dll"),
                PathBuf::from("native/build-x86/hook-mvmz/okm_mvmz_hook.dll"),
                PathBuf::from("../native/build-x86/hook-mvmz/okm_mvmz_hook.dll"),
            ]),
            rgss_hook_x64: find_first_existing(&[
                exe_dir.join("hooks/okm_hook_rgss.dll"),
                PathBuf::from("target/release/okm_hook_rgss.dll"),
                PathBuf::from("target/debug/okm_hook_rgss.dll"),
                PathBuf::from("../target/release/okm_hook_rgss.dll"),
                PathBuf::from("../target/debug/okm_hook_rgss.dll"),
            ]),
            rgss_hook_x86: find_first_existing(&[
                exe_dir.join("hooks/okm_hook_rgss_x86.dll"),
                PathBuf::from("target/i686-pc-windows-msvc/release/okm_hook_rgss.dll"),
                PathBuf::from("../target/i686-pc-windows-msvc/release/okm_hook_rgss.dll"),
            ]),
            wolf_hook_x64: find_first_existing(&[
                exe_dir.join("hooks/okm_wolf_hook.dll"),
                PathBuf::from("native/build-x64/hook-wolf/okm_wolf_hook.dll"),
                PathBuf::from("native/build/hook-wolf/okm_wolf_hook.dll"),
                PathBuf::from("../native/build-x64/hook-wolf/okm_wolf_hook.dll"),
                PathBuf::from("../native/build/hook-wolf/okm_wolf_hook.dll"),
            ]),
            wolf_hook_x86: find_first_existing(&[
                exe_dir.join("hooks/okm_wolf_hook_x86.dll"),
                PathBuf::from("native/build-x86/hook-wolf/okm_wolf_hook.dll"),
                PathBuf::from("../native/build-x86/hook-wolf/okm_wolf_hook.dll"),
            ]),
            renpy_hook_x64: find_first_existing(&[
                exe_dir.join("hooks/okm_renpy_hook.dll"),
                PathBuf::from("native/build-x64/hook-renpy/okm_renpy_hook.dll"),
                PathBuf::from("../native/build-x64/hook-renpy/okm_renpy_hook.dll"),
            ]),
            renpy_hook_x86: find_first_existing(&[
                exe_dir.join("hooks/okm_renpy_hook_x86.dll"),
                PathBuf::from("native/build-x86/hook-renpy/okm_renpy_hook.dll"),
                PathBuf::from("../native/build-x86/hook-renpy/okm_renpy_hook.dll"),
            ]),
            krkr_hook_x64: find_first_existing(&[
                exe_dir.join("hooks/okm_krkr_hook.dll"),
                PathBuf::from("native/build-x64/hook-krkr/okm_krkr_hook.dll"),
                PathBuf::from("../native/build-x64/hook-krkr/okm_krkr_hook.dll"),
            ]),
            krkr_hook_x86: find_first_existing(&[
                exe_dir.join("hooks/okm_krkr_hook_x86.dll"),
                PathBuf::from("native/build-x86/hook-krkr/okm_krkr_hook.dll"),
                PathBuf::from("../native/build-x86/hook-krkr/okm_krkr_hook.dll"),
            ]),
            srpg_hook_x64: find_first_existing(&[
                exe_dir.join("hooks/okm_srpg_hook.dll"),
                PathBuf::from("native/build-x64/hook-srpg/okm_srpg_hook.dll"),
                PathBuf::from("../native/build-x64/hook-srpg/okm_srpg_hook.dll"),
            ]),
            srpg_hook_x86: find_first_existing(&[
                exe_dir.join("hooks/okm_srpg_hook_x86.dll"),
                PathBuf::from("native/build-x86/hook-srpg/okm_srpg_hook.dll"),
                PathBuf::from("../native/build-x86/hook-srpg/okm_srpg_hook.dll"),
            ]),
            mvmz_agent_js: find_first_existing(&[
                exe_dir.join("agents/mvmz/mvmz-agent.js"),
                PathBuf::from("agents/mvmz/mvmz-agent.js"),
                PathBuf::from("../agents/mvmz/mvmz-agent.js"),
            ]),
            tyrano_agent_js: find_first_existing(&[
                exe_dir.join("agents/tyrano/tyrano-agent.js"),
                PathBuf::from("agents/tyrano/tyrano-agent.js"),
                PathBuf::from("../agents/tyrano/tyrano-agent.js"),
            ]),
            renpy_agent_py: find_first_existing(&[
                exe_dir.join("agents/renpy/renpy_agent.py"),
                PathBuf::from("agents/renpy/renpy_agent.py"),
                PathBuf::from("../agents/renpy/renpy_agent.py"),
            ]),
            krkr_agent_tjs: find_first_existing(&[
                exe_dir.join("agents/krkr/krkr-agent.tjs"),
                PathBuf::from("agents/krkr/krkr-agent.tjs"),
                PathBuf::from("../agents/krkr/krkr-agent.tjs"),
            ]),
            srpg_agent_js: find_first_existing(&[
                exe_dir.join("agents/srpg/srpg-agent.js"),
                PathBuf::from("agents/srpg/srpg-agent.js"),
                PathBuf::from("../agents/srpg/srpg-agent.js"),
            ]),
            wolf_signatures_dir: find_first_existing_dir(&[
                exe_dir.join("signatures/wolf"),
                PathBuf::from("signatures/wolf"),
                PathBuf::from("../signatures/wolf"),
            ]),
        }
    }

    pub fn hook_for_engine(&self, engine: EngineId, is_64_bit: bool) -> Option<&PathBuf> {
        match (engine, is_64_bit) {
            (EngineId::RmMvmz | EngineId::TyranoWebshell, true) => self.mvmz_hook_x64.as_ref(),
            (EngineId::RmMvmz | EngineId::TyranoWebshell, false) => self.mvmz_hook_x86.as_ref(),
            (EngineId::RmRgss, true) => self.rgss_hook_x64.as_ref(),
            (EngineId::RmRgss, false) => self.rgss_hook_x86.as_ref(),
            (EngineId::WolfRpg, true) => self.wolf_hook_x64.as_ref(),
            (EngineId::WolfRpg, false) => self.wolf_hook_x86.as_ref(),
            (EngineId::Renpy, true) => self.renpy_hook_x64.as_ref(),
            (EngineId::Renpy, false) => self.renpy_hook_x86.as_ref(),
            (EngineId::Krkr, true) => self.krkr_hook_x64.as_ref(),
            (EngineId::Krkr, false) => self.krkr_hook_x86.as_ref(),
            (EngineId::SrpgStudio, true) => self.srpg_hook_x64.as_ref(),
            (EngineId::SrpgStudio, false) => self.srpg_hook_x86.as_ref(),
            _ => None,
        }
    }

    pub fn proxy_dll(&self, is_64_bit: bool) -> Option<&PathBuf> {
        if is_64_bit {
            self.proxy_dll_x64.as_ref()
        } else {
            self.proxy_dll_x86.as_ref()
        }
    }
}

pub fn push_log(logs: &Arc<Mutex<Vec<LaunchLogEntry>>>, level: &str, msg: impl Into<String>) {
    let msg_str = msg.into();
    okm_core::logging::append_default_log(level, "host", &msg_str);
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    if let Ok(mut guard) = logs.lock() {
        guard.push(LaunchLogEntry {
            timestamp_ms: ts,
            level: level.to_string(),
            message: msg_str,
        });
        if guard.len() > 400 {
            let drain = guard.len() - 400;
            guard.drain(..drain);
        }
    }
}

fn write_temp_boot_file(boot_cfg: &BootConfig) -> Result<PathBuf, String> {
    let path = std::env::temp_dir().join(format!(
        "okm_boot_{}_{}.json",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let bytes = serde_json::to_vec(boot_cfg).map_err(|e| e.to_string())?;
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    Ok(path)
}

fn spawn_x86_oep(
    injector_x86: &Path,
    exe_path: &Path,
    work_dir: &Path,
    boot_cfg: &BootConfig,
    hook_dll: Option<&Path>,
    extra_args: &[String],
) -> Result<u32, String> {
    let boot_file = write_temp_boot_file(boot_cfg)?;
    let hook_arg = hook_dll
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| "NONE".to_string());

    let mut cmd = Command::new(injector_x86);
    cmd.arg("oep")
        .arg(exe_path)
        .arg(work_dir)
        .arg(&boot_file)
        .arg(hook_arg)
        .args(extra_args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "missing x86 injector stdout".to_string())?;
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| e.to_string())?;

    if let Ok(val) = serde_json::from_str::<Value>(line.trim()) {
        if let Some(pid) = val.get("pid").and_then(|v| v.as_u64()) {
            std::thread::spawn(move || {
                let _ = child.wait();
                let _ = std::fs::remove_file(boot_file);
            });
            return Ok(pid as u32);
        }
    }

    let mut err_buf = String::new();
    let status = match child.try_wait() {
        Ok(Some(st)) => Some(st),
        _ => {
            let _ = child.kill();
            child.wait().ok()
        }
    };
    if let Some(mut stderr) = child.stderr.take() {
        let _ = std::io::Read::read_to_string(&mut stderr, &mut err_buf);
    }
    let _ = std::fs::remove_file(boot_file);
    let mut parts: Vec<String> = Vec::new();
    if !line.trim().is_empty() {
        parts.push(line.trim().to_string());
    }
    if !err_buf.trim().is_empty() {
        parts.push(err_buf.trim().to_string());
    }
    let detail = if parts.is_empty() {
        match status {
            Some(st) => format!("exit={st}"),
            None => "no output from injector".to_string(),
        }
    } else {
        parts.join(" | ")
    };
    Err(format!("x86 injector failed: {detail}"))
}

fn spawn_x86_pid(
    injector_x86: &Path,
    pid: u32,
    boot_cfg: &BootConfig,
    hook_dll: &Path,
) -> Result<(), String> {
    let boot_file = write_temp_boot_file(boot_cfg)?;
    let mut child = Command::new(injector_x86)
        .arg("pid")
        .arg(pid.to_string())
        .arg(&boot_file)
        .arg(hook_dll)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "missing x86 injector stdout".to_string())?;
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).map_err(|e| e.to_string())?;

    if line.contains("\"attached\":true") {
        std::thread::spawn(move || {
            let _ = child.wait();
            let _ = std::fs::remove_file(boot_file);
        });
        return Ok(());
    }

    let mut err_buf = String::new();
    let status = match child.try_wait() {
        Ok(Some(st)) => Some(st),
        _ => {
            let _ = child.kill();
            child.wait().ok()
        }
    };
    if let Some(mut stderr) = child.stderr.take() {
        let _ = std::io::Read::read_to_string(&mut stderr, &mut err_buf);
    }
    let _ = std::fs::remove_file(boot_file);
    let mut parts: Vec<String> = Vec::new();
    if !line.trim().is_empty() {
        parts.push(line.trim().to_string());
    }
    if !err_buf.trim().is_empty() {
        parts.push(err_buf.trim().to_string());
    }
    let detail = if parts.is_empty() {
        match status {
            Some(st) => format!("exit={st}"),
            None => "no output from injector".to_string(),
        }
    } else {
        parts.join(" | ")
    };
    Err(format!("x86 pid attach failed: {detail}"))
}

pub async fn launch_game_entry(
    game: &GameEntry,
    sessions: Arc<SessionManager>,
    ws_bridge: &WsBridgeServer,
    boot_mappings: Arc<Mutex<Vec<BootConfigMapping>>>,
    logs: Arc<Mutex<Vec<LaunchLogEntry>>>,
    app_handle: Option<tauri::AppHandle>,
) -> Result<LaunchResult, String> {
    let engine_id = game.config.engine_override.unwrap_or(game.detected_engine);
    let mode = game.config.launch_mode;

    if mode == LaunchMode::Pid {
        return Err(
            "LaunchMode is set to 'pid'; start the game manually and use Attach in SessionView."
                .to_string(),
        );
    }

    if !Path::new(&game.exe_path).is_file() {
        return Err(format!(
            "游戏主程序不存在，可能已被移动或删除：{}",
            game.exe_path
        ));
    }

    let eff_trans_mode = if matches!(engine_id, EngineId::Krkr | EngineId::WolfRpg) {
        okm_protocol::TranslationLaunchMode::Original
    } else {
        game.config.translation_launch_mode
    };
    let session_meta = SessionMeta {
        game_id: Some(game.id.clone()),
        game_title: Some(game.title.clone()),
        game_dir: Some(game.work_dir.clone()),
        pid: None,
        glossary_path: game.config.glossary_path.clone(),
        translation_launch_mode: Some(eff_trans_mode),
        lookahead_preset_override: game.config.lookahead_preset_override,
        preload_scene_override: game.config.preload_scene_override,
    };

    let assets = AssetPaths::resolve();
    let nonce = generate_auth_nonce();
    ws_bridge
        .allow_token_with_meta(&nonce, session_meta.clone())
        .await;
    let ws_url = ws_bridge.ws_url();

    ensure_session_log_forwarder(&sessions, &logs);

    let pseudo_pid = std::process::id();
    let pipe_name = generate_pipe_name(pseudo_pid);
    let pipe_srv = NamedPipeServer::bind(&pipe_name).map_err(|e| e.to_string())?;
    spawn_pipe_accept_loop(
        pipe_srv,
        pipe_name.clone(),
        Arc::clone(&sessions),
        Arc::clone(&logs),
        Some(session_meta),
    );

    let cdp_port = if matches!(engine_id, EngineId::RmMvmz | EngineId::TyranoWebshell) {
        Some(pick_free_port().map_err(|e| e.to_string())?)
    } else {
        None
    };

    let work_dir = Path::new(&game.work_dir);
    let jp_locale = okm_core::locale::should_enable_jp_locale(
        game.config.locale_mode,
        work_dir,
        &game.title,
        engine_id,
    );

    let mut boot_cfg = BootConfig {
        pipe_name: pipe_name.clone(),
        ws_url: Some(ws_url.clone()),
        auth_nonce: nonce.clone(),
        engine_id,
        game_dir: Some(game.work_dir.clone()),
        runtime_dir: None,
        cdp_port,
        save_redirect_dir: None,
        jp_locale,
    };

    if jp_locale {
        push_log(
            &logs,
            "info",
            format!("JP Locale compatibility enabled for '{}' (mode={:?})", game.title, game.config.locale_mode),
        );
    }

    let mut mvmz_script: Option<String> = None;
    if cdp_port.is_some() {
        let is_tyrano = engine_id == EngineId::TyranoWebshell;
        let agent_opt = if is_tyrano {
            assets.tyrano_agent_js.as_ref()
        } else {
            assets.mvmz_agent_js.as_ref()
        };
        if let Some(agent_path) = agent_opt {
            let agent_js = std::fs::read_to_string(agent_path).map_err(|e| e.to_string())?;
            let script = if is_tyrano {
                build_tyrano_injection_script(&agent_js, &boot_cfg)
            } else {
                build_mvmz_injection_script(&agent_js, &boot_cfg)
            }
            .map_err(|e| e.to_string())?;
            let short_nonce = &nonce[..nonce.len().min(8)];
            let prefix = if is_tyrano { "okm_tyrano_agent" } else { "okm_mvmz_agent" };
            let prebaked_path = std::env::temp_dir().join(format!("{prefix}_{short_nonce}.js"));
            if std::fs::write(&prebaked_path, &script).is_ok() {
                boot_cfg.runtime_dir = Some(prebaked_path.to_string_lossy().into_owned());
                push_log(
                    &logs,
                    "info",
                    format!("Pre-baked web agent script at {}", prebaked_path.display()),
                );
            }
            mvmz_script = Some(script);
        } else {
            push_log(
                &logs,
                "warn",
                if is_tyrano { "tyrano-agent.js not found on disk." } else { "mvmz-agent.js not found on disk." },
            );
        }
    } else if engine_id == EngineId::Renpy {
        boot_cfg.runtime_dir = assets.renpy_agent_py.as_ref().map(|p| p.to_string_lossy().into_owned());
    } else if engine_id == EngineId::Krkr {
        boot_cfg.runtime_dir = assets.krkr_agent_tjs.as_ref().map(|p| p.to_string_lossy().into_owned());
    } else if engine_id == EngineId::SrpgStudio {
        boot_cfg.runtime_dir = assets.srpg_agent_js.as_ref().map(|p| p.to_string_lossy().into_owned());
    }

    let mut args = game.config.extra_args.clone();
    if let Some(port) = cdp_port {
        args.push(format!("--remote-debugging-port={port}"));
        args.push("--remote-allow-origins=*".to_string());
        if jp_locale {
            if !args.iter().any(|a| a.starts_with("--lang=")) {
                args.push("--lang=ja".to_string());
            }
            if !args.iter().any(|a| a.starts_with("--accept-lang=")) {
                args.push("--accept-lang=ja-JP,ja".to_string());
            }
        }
    }

    let launch_exe_path = PathBuf::from(&game.exe_path);
    let launch_is_64_bit = game.is_64_bit;

    if engine_id == EngineId::WolfRpg {
        let use_isolated_save =
            game.config.wolf_runtime_version.as_deref() == Some("isolated_save");
        if use_isolated_save {
            let save_dir = okm_core::wolf_runtime::prepare_isolated_save_dir(work_dir)
                .map_err(|e| e.to_string())?;
            boot_cfg.save_redirect_dir = Some(save_dir.to_string_lossy().into_owned());
            push_log(
                &logs,
                "info",
                format!(
                    "WOLF direct launch ({}); isolated saves at {}",
                    launch_exe_path.display(),
                    save_dir.display()
                ),
            );
        } else {
            push_log(
                &logs,
                "info",
                format!(
                    "WOLF direct launch ({}); using native game Save/ directory",
                    launch_exe_path.display()
                ),
            );
        }
        if let Some(ref sig_dir) = assets.wolf_signatures_dir {
            boot_cfg.runtime_dir = Some(sig_dir.to_string_lossy().into_owned());
            match okm_core::wolf_signatures::probe_wolf_executable(&launch_exe_path, sig_dir) {
                Ok(rep) => {
                    let sig_msg = rep
                        .matched_signature
                        .as_deref()
                        .unwrap_or("none (live memory scan mode available)");
                    let hints = if rep.version_hints.is_empty() {
                        "-".to_string()
                    } else {
                        rep.version_hints.join(", ")
                    };
                    push_log(
                        &logs,
                        "info",
                        format!(
                            "WOLF probe: PE={}, sig={}, hints=[{}]",
                            rep.pe_timestamp_hex, sig_msg, hints
                        ),
                    );
                }
                Err(e) => {
                    push_log(&logs, "warn", format!("WOLF probe skipped: {e}"));
                }
            }
        }
    }

    let exe_path = launch_exe_path.as_path();

    let launched_pid = match mode {
        LaunchMode::Oep => {
            let hook_opt = assets.hook_for_engine(engine_id, launch_is_64_bit);
            let leproc_path = game
                .config
                .locale_emulator_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
                .filter(|p| p.is_file());

            if jp_locale && leproc_path.is_some() {
                let leproc = leproc_path.unwrap();
                let target_exe_name = exe_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Game.exe")
                    .to_string();
                let mut cmd = Command::new(&leproc);
                cmd.current_dir(work_dir).arg("-run").arg(exe_path).args(&args);
                cmd.spawn().map_err(|e| e.to_string())?;
                push_log(
                    &logs,
                    "info",
                    format!("Launched '{}' via Locale Emulator ({})", game.title, leproc.display()),
                );
                let delay_logs = Arc::clone(&logs);
                let delay_mappings = Arc::clone(&boot_mappings);
                let delay_boot = boot_cfg.clone();
                let inj_x86_opt = assets.injector_x86.clone();
                let hook_cloned = hook_opt.cloned();
                tokio::spawn(async move {
                    let cancel = AtomicBool::new(false);
                    if let Ok(proc_info) = wait_for_external_process(
                        &target_exe_name,
                        Duration::from_secs(15),
                        &cancel,
                    ) {
                        if let Some(hook_dll) = hook_cloned {
                            tokio::time::sleep(Duration::from_millis(1200)).await;
                            let target_64 = proc_info.is_64_bit.unwrap_or(launch_is_64_bit);
                            if target_64 {
                                if let Ok(m) = attach_pid(proc_info.pid, &delay_boot, &hook_dll) {
                                    if let Ok(mut g) = delay_mappings.lock() {
                                        g.push(m);
                                    }
                                    push_log(&delay_logs, "info", format!("Attached x64 hook after LEProc (PID {})", proc_info.pid));
                                }
                            } else if let Some(inj_x86) = inj_x86_opt {
                                let _ = spawn_x86_pid(&inj_x86, proc_info.pid, &delay_boot, &hook_dll);
                                push_log(&delay_logs, "info", format!("Attached x86 hook after LEProc (PID {})", proc_info.pid));
                            }
                        }
                    } else {
                        push_log(&delay_logs, "warn", format!("Timed out waiting for LEProc target '{target_exe_name}'"));
                    }
                });
                None
            } else if engine_id == EngineId::WolfRpg {
                let mut child_cmd = Command::new(exe_path);
                child_cmd.current_dir(work_dir).args(&args);
                if jp_locale {
                    child_cmd.env("LANG", "ja_JP.UTF-8").env("LC_ALL", "ja_JP.UTF-8");
                }
                let mut child = child_cmd.spawn().map_err(|e| e.to_string())?;
                let pid = child.id();
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                let wait_ticks = 5;
                let wait_secs = "2.5s";
                push_log(
                    &logs,
                    "info",
                    format!("Launched '{}' (WOLF RPG, PID {pid}); waiting {wait_secs} for DxLib/system init before attaching hook...", game.title),
                );
                if let Some(hook_dll) = hook_opt.cloned() {
                    let delay_logs = Arc::clone(&logs);
                    let delay_mappings = Arc::clone(&boot_mappings);
                    let delay_boot = boot_cfg.clone();
                    let inj_x86_opt = assets.injector_x86.clone();
                    let delay_app = app_handle.clone();
                    tokio::spawn(async move {
                        use tauri::Emitter;
                        for _ in 0..wait_ticks {
                            tokio::time::sleep(Duration::from_millis(500)).await;
                            if !is_process_alive(pid) {
                                push_log(&delay_logs, "warn", format!("WOLF process PID {pid} exited before hook attach."));
                                if let Some(ref app) = delay_app {
                                    let _ = app.emit(
                                        "okm:session-event",
                                        crate::FrontendSessionEvent::ExitedEarly { pid },
                                    );
                                }
                                return;
                            }
                        }
                        if launch_is_64_bit {
                            match attach_pid(pid, &delay_boot, &hook_dll) {
                                Ok(mapping) => {
                                    if let Ok(mut g) = delay_mappings.lock() {
                                        g.push(mapping);
                                    }
                                    push_log(&delay_logs, "info", format!("Attached x64 WOLF hook to PID {pid}"));
                                }
                                Err(e) => {
                                    push_log(&delay_logs, "warn", format!("Failed to attach x64 WOLF hook to PID {pid}: {e}"));
                                }
                            }
                        } else if let Some(inj_x86) = inj_x86_opt {
                            match spawn_x86_pid(&inj_x86, pid, &delay_boot, &hook_dll) {
                                Ok(()) => {
                                    push_log(&delay_logs, "info", format!("Attached x86 WOLF hook to PID {pid}"));
                                }
                                Err(e) => {
                                    push_log(&delay_logs, "warn", format!("Failed to attach x86 WOLF hook to PID {pid}: {e}"));
                                }
                            }
                        } else {
                            push_log(&delay_logs, "warn", "okm-injector-x86.exe not found for delayed WOLF attach.");
                        }
                    });
                }
                Some(pid)
            } else if launch_is_64_bit {
                let launched = launch_oep_suspended(
                    exe_path,
                    work_dir,
                    &args,
                    &boot_cfg,
                    hook_opt.map(|p| p.as_path()),
                )
                .map_err(|e| e.to_string())?;
                let pid = launched.pid;
                if let Ok(mut guard) = boot_mappings.lock() {
                    guard.push(launched._boot_mapping);
                }
                push_log(
                    &logs,
                    "info",
                    format!("Launched '{}' (x64) via OEP (PID {pid})", game.title),
                );
                Some(pid)
            } else {
                let inj_x86 = assets
                    .injector_x86
                    .as_ref()
                    .ok_or_else(|| "okm-injector-x86.exe not found".to_string())?;
                let pid = spawn_x86_oep(
                    inj_x86,
                    exe_path,
                    work_dir,
                    &boot_cfg,
                    hook_opt.map(|p| p.as_path()),
                    &args,
                )?;
                push_log(
                    &logs,
                    "info",
                    format!("Launched '{}' (x86) via okm-injector-x86 OEP (PID {pid})", game.title),
                );
                Some(pid)
            }
        }
        LaunchMode::Proxy => {
            let proxy_src = assets
                .proxy_dll(launch_is_64_bit)
                .ok_or_else(|| "matching proxy DLL not found".to_string())?;
            let hook_dll = assets
                .hook_for_engine(engine_id, launch_is_64_bit)
                .ok_or_else(|| format!("No hook DLL for {engine_id:?}"))?;

            deploy_proxy(
                work_dir,
                ProxyKind::VersionDll,
                proxy_src,
                hook_dll,
                &pipe_name,
                engine_id,
            )
            .map_err(|e| e.to_string())?;

            let launched = match launch_oep_suspended(exe_path, work_dir, &args, &boot_cfg, None) {
                Ok(l) => l,
                Err(e) => {
                    let _ = uninstall_proxy(work_dir);
                    return Err(e.to_string());
                }
            };
            let pid = launched.pid;
            if let Ok(mut guard) = boot_mappings.lock() {
                guard.push(launched._boot_mapping);
            }
            spawn_proxy_cleanup_watcher(pid, work_dir.to_path_buf(), Arc::clone(&logs));
            push_log(
                &logs,
                "info",
                format!(
                    "Deployed {} version.dll proxy & launched '{}' (PID {pid})",
                    if game.is_64_bit { "x64" } else { "x86" },
                    game.title
                ),
            );
            Some(pid)
        }
        LaunchMode::WaitExternal => {
            let child = Command::new(exe_path)
                .current_dir(work_dir)
                .args(&args)
                .spawn()
                .map_err(|e| e.to_string())?;
            let initial_pid = child.id();
            let exe_name = exe_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Game.exe")
                .to_string();
            push_log(
                &logs,
                "info",
                format!("Launched '{}' (PID {initial_pid}); watching for '{exe_name}'...", game.title),
            );

            let is_64 = game.is_64_bit;
            let hook_opt = assets.hook_for_engine(engine_id, is_64).cloned();
            let inj_x86 = assets.injector_x86.clone();
            let boot_clone = boot_cfg.clone();
            let maps_clone = Arc::clone(&boot_mappings);
            let logs_clone = Arc::clone(&logs);
            tokio::task::spawn_blocking(move || {
                let cancel = AtomicBool::new(false);
                match wait_for_external_process(&exe_name, Duration::from_secs(45), &cancel) {
                    Ok(proc_info) => {
                        push_log(
                            &logs_clone,
                            "info",
                            format!("Detected external process {} (PID {})", proc_info.name, proc_info.pid),
                        );
                        if let Some(ref dll) = hook_opt {
                            if is_64 {
                                match attach_pid(proc_info.pid, &boot_clone, dll) {
                                    Ok(m) => {
                                        if let Ok(mut g) = maps_clone.lock() {
                                            g.push(m);
                                        }
                                        push_log(&logs_clone, "info", format!("Injected x64 hook into PID {}", proc_info.pid));
                                    }
                                    Err(e) => push_log(&logs_clone, "warn", format!("External attach failed: {e}")),
                                }
                            } else if let Some(ref inj) = inj_x86 {
                                match spawn_x86_pid(inj, proc_info.pid, &boot_clone, dll) {
                                    Ok(()) => push_log(&logs_clone, "info", format!("Injected x86 hook into PID {}", proc_info.pid)),
                                    Err(e) => push_log(&logs_clone, "warn", format!("External x86 attach failed: {e}")),
                                }
                            }
                        }
                    }
                    Err(e) => push_log(&logs_clone, "warn", format!("External wait ended: {e}")),
                }
            });
            Some(initial_pid)
        }
        LaunchMode::Pid => None,
    };

    if let Some(port) = cdp_port {
        if let Some(script) = mvmz_script {
            let cdp_logs = Arc::clone(&logs);
            let cdp_sessions = Arc::clone(&sessions);
            push_log(
                &cdp_logs,
                "info",
                format!("Waiting for CDP target on 127.0.0.1:{port}..."),
            );
            let agent_label = if engine_id == EngineId::TyranoWebshell {
                "tyrano-agent.js"
            } else {
                "mvmz-agent.js"
            };
            tokio::spawn(async move {
                match wait_and_inject_cdp(port, &script, Duration::from_secs(45)).await {
                    Ok(rep) => {
                        push_log(
                            &cdp_logs,
                            "info",
                            format!("CDP injected {agent_label} into '{}' ({})", rep.target_title, rep.target_url),
                        );
                    }
                    Err(e) => {
                        if cdp_sessions.list_sessions().await.is_empty() {
                            push_log(&cdp_logs, "warn", format!("CDP injection failed: {e}"));
                        } else {
                            push_log(
                                &cdp_logs,
                                "info",
                                format!("CDP target unavailable ({e}); hook/agent session already active."),
                            );
                        }
                    }
                }
            });
        }
    }

    Ok(LaunchResult {
        pid: launched_pid,
        pipe_name,
        ws_url,
        cdp_port,
        mode,
        message: "Launch sequence initiated".to_string(),
    })
}

fn ensure_session_log_forwarder(
    sessions: &Arc<SessionManager>,
    logs: &Arc<Mutex<Vec<LaunchLogEntry>>>,
) {
    static LOG_FORWARDER: std::sync::Once = std::sync::Once::new();
    LOG_FORWARDER.call_once(|| {
        let mut rx = sessions.subscribe();
        let logs = Arc::clone(logs);
        tokio::spawn(async move {
            while let Ok(ev) = rx.recv().await {
                match ev {
                    okm_core::session::SessionEvent::Ready { session_id, params } => {
                        push_log(
                            &logs,
                            "info",
                            format!("Session ready ({session_id}): engine={:?}", params.engine_id),
                        );
                    }
                    okm_core::session::SessionEvent::Notification {
                        session_id,
                        method,
                        params,
                    } => {
                        if method == "log" {
                            let level = params
                                .get("level")
                                .and_then(|v| v.as_str())
                                .unwrap_or("info");
                            let msg = params
                                .get("message")
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            if !msg.is_empty() {
                                push_log(&logs, level, format!("[{session_id}] {msg}"));
                            }
                        } else if method == "hook.ready" {
                            push_log(
                                &logs,
                                "info",
                                format!("Native hook ready ({session_id}): {params}"),
                            );
                        }
                    }
                    okm_core::session::SessionEvent::Closed { session_id, reason } => {
                        match reason {
                            Some(ref r)
                                if r.contains("exceeds max size") || r.contains("FrameTooLarge") =>
                            {
                                push_log(&logs, "warn", format!("Session closed ({session_id}): {r}"));
                            }
                            Some(r) => {
                                push_log(&logs, "info", format!("Session closed ({session_id}): {r}"));
                            }
                            None => {
                                push_log(&logs, "info", format!("Session closed ({session_id})"));
                            }
                        }
                    }
                }
            }
        });
    });
}

fn spawn_proxy_cleanup_watcher(pid: u32, game_dir: PathBuf, logs: Arc<Mutex<Vec<LaunchLogEntry>>>) {
    tokio::spawn(async move {
        while is_process_alive(pid) {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        for _ in 0..10 {
            match uninstall_proxy(&game_dir) {
                Ok(true) => {
                    push_log(&logs, "info", format!("Cleaned up proxy DLL after PID {pid} exited"));
                    return;
                }
                Ok(false) => return,
                Err(okm_injector::InjectorError::ForeignDllConflict { .. }) => return,
                Err(_) => {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                }
            }
        }
        push_log(&logs, "warn", format!("Failed to clean up proxy DLL in {}", game_dir.display()));
    });
}

fn spawn_pipe_accept_loop(
    mut pipe_srv: NamedPipeServer,
    pipe_name: String,
    sessions: Arc<SessionManager>,
    logs: Arc<Mutex<Vec<LaunchLogEntry>>>,
    meta: Option<SessionMeta>,
) {
    tokio::spawn(async move {
        for idx in 0..16 {
            match pipe_srv.accept().await {
                Ok(stream) => {
                    let next = if idx + 1 < 16 {
                        NamedPipeServer::bind_next(&pipe_name).ok()
                    } else {
                        None
                    };
                    let sid = sessions.register_stream_with_meta(stream, meta.clone()).await;
                    push_log(&logs, "info", format!("Named Pipe connected (session {sid})"));
                    match next {
                        Some(srv) => pipe_srv = srv,
                        None => break,
                    }
                }
                Err(e) => {
                    push_log(&logs, "warn", format!("Named Pipe accept ended: {e}"));
                    break;
                }
            }
        }
    });
}

pub async fn attach_running_process(
    pid: u32,
    engine_id: EngineId,
    cdp_port: Option<u16>,
    sessions: Arc<SessionManager>,
    ws_bridge: &WsBridgeServer,
    boot_mappings: Arc<Mutex<Vec<BootConfigMapping>>>,
    logs: Arc<Mutex<Vec<LaunchLogEntry>>>,
    meta: SessionMeta,
) -> Result<LaunchResult, String> {
    let assets = AssetPaths::resolve();
    let nonce = generate_auth_nonce();
    ws_bridge.allow_token_with_meta(&nonce, meta.clone()).await;
    let ws_url = ws_bridge.ws_url();

    ensure_session_log_forwarder(&sessions, &logs);

    let pipe_name = generate_pipe_name(pid);
    let pipe_srv = NamedPipeServer::bind(&pipe_name).map_err(|e| e.to_string())?;
    spawn_pipe_accept_loop(
        pipe_srv,
        pipe_name.clone(),
        Arc::clone(&sessions),
        Arc::clone(&logs),
        Some(meta),
    );

    let engine_runtime_dir = match engine_id {
        EngineId::WolfRpg => assets.wolf_signatures_dir.as_ref().map(|p| p.to_string_lossy().into_owned()),
        EngineId::Renpy => assets.renpy_agent_py.as_ref().map(|p| p.to_string_lossy().into_owned()),
        EngineId::Krkr => assets.krkr_agent_tjs.as_ref().map(|p| p.to_string_lossy().into_owned()),
        EngineId::SrpgStudio => assets.srpg_agent_js.as_ref().map(|p| p.to_string_lossy().into_owned()),
        _ => None,
    };

    let boot_cfg = BootConfig {
        pipe_name: pipe_name.clone(),
        ws_url: Some(ws_url.clone()),
        auth_nonce: nonce,
        engine_id,
        game_dir: None,
        runtime_dir: engine_runtime_dir,
        cdp_port,
        save_redirect_dir: None,
        jp_locale: false,
    };

    if let Some(port) = cdp_port {
        let is_tyrano = engine_id == EngineId::TyranoWebshell;
        let agent_opt = if is_tyrano { assets.tyrano_agent_js } else { assets.mvmz_agent_js };
        if let Some(agent_path) = agent_opt {
            let agent_js = std::fs::read_to_string(&agent_path).map_err(|e| e.to_string())?;
            let script = if is_tyrano {
                build_tyrano_injection_script(&agent_js, &boot_cfg)
            } else {
                build_mvmz_injection_script(&agent_js, &boot_cfg)
            }
            .map_err(|e| e.to_string())?;
            wait_and_inject_cdp(port, &script, Duration::from_secs(10))
                .await
                .map_err(|e| e.to_string())?;
            push_log(&logs, "info", format!("Attached via CDP port {port} (PID {pid})"));
        }
    } else {
        let target_is_64 = list_running_processes()
            .ok()
            .and_then(|list| list.into_iter().find(|p| p.pid == pid))
            .and_then(|p| p.is_64_bit)
            .unwrap_or(true);

        let hook_dll = assets
            .hook_for_engine(engine_id, target_is_64)
            .ok_or_else(|| format!("No hook DLL for {engine_id:?} (64-bit: {target_is_64})"))?;

        if target_is_64 {
            let mapping = attach_pid(pid, &boot_cfg, hook_dll).map_err(|e| e.to_string())?;
            if let Ok(mut g) = boot_mappings.lock() {
                g.push(mapping);
            }
            push_log(&logs, "info", format!("Attached x64 native DLL to PID {pid}"));
        } else {
            let inj_x86 = assets
                .injector_x86
                .as_ref()
                .ok_or_else(|| "okm-injector-x86.exe not found".to_string())?;
            spawn_x86_pid(inj_x86, pid, &boot_cfg, hook_dll)?;
            push_log(&logs, "info", format!("Attached x86 native DLL to PID {pid}"));
        }
    }

    Ok(LaunchResult {
        pid: Some(pid),
        pipe_name,
        ws_url,
        cdp_port,
        mode: LaunchMode::Pid,
        message: format!("Attached to PID {pid}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_assets() -> AssetPaths {
        AssetPaths {
            injector_x86: Some(PathBuf::from("okm-injector-x86.exe")),
            proxy_dll_x64: Some(PathBuf::from("okm_proxy_dll.dll")),
            proxy_dll_x86: Some(PathBuf::from("okm_proxy_dll_x86.dll")),
            mvmz_hook_x64: Some(PathBuf::from("okm_mvmz_hook.dll")),
            mvmz_hook_x86: Some(PathBuf::from("okm_mvmz_hook_x86.dll")),
            rgss_hook_x64: Some(PathBuf::from("okm_hook_rgss.dll")),
            rgss_hook_x86: Some(PathBuf::from("okm_hook_rgss_x86.dll")),
            wolf_hook_x64: Some(PathBuf::from("okm_wolf_hook.dll")),
            wolf_hook_x86: Some(PathBuf::from("okm_wolf_hook_x86.dll")),
            renpy_hook_x64: Some(PathBuf::from("okm_renpy_hook.dll")),
            renpy_hook_x86: Some(PathBuf::from("okm_renpy_hook_x86.dll")),
            krkr_hook_x64: Some(PathBuf::from("okm_krkr_hook.dll")),
            krkr_hook_x86: Some(PathBuf::from("okm_krkr_hook_x86.dll")),
            srpg_hook_x64: Some(PathBuf::from("okm_srpg_hook.dll")),
            srpg_hook_x86: Some(PathBuf::from("okm_srpg_hook_x86.dll")),
            mvmz_agent_js: None,
            tyrano_agent_js: None,
            renpy_agent_py: None,
            krkr_agent_tjs: None,
            srpg_agent_js: None,
            wolf_signatures_dir: None,
        }
    }

    #[test]
    fn asset_paths_select_correct_arch_hooks_and_proxy() {
        let a = sample_assets();
        assert_eq!(a.hook_for_engine(EngineId::RmMvmz, true), Some(&PathBuf::from("okm_mvmz_hook.dll")));
        assert_eq!(a.hook_for_engine(EngineId::TyranoWebshell, false), Some(&PathBuf::from("okm_mvmz_hook_x86.dll")));
        assert_eq!(a.hook_for_engine(EngineId::RmRgss, true), Some(&PathBuf::from("okm_hook_rgss.dll")));
        assert_eq!(a.hook_for_engine(EngineId::WolfRpg, false), Some(&PathBuf::from("okm_wolf_hook_x86.dll")));
        assert_eq!(a.hook_for_engine(EngineId::Renpy, true), Some(&PathBuf::from("okm_renpy_hook.dll")));
        assert_eq!(a.hook_for_engine(EngineId::Krkr, false), Some(&PathBuf::from("okm_krkr_hook_x86.dll")));
        assert_eq!(a.hook_for_engine(EngineId::SrpgStudio, true), Some(&PathBuf::from("okm_srpg_hook.dll")));
        assert_eq!(a.hook_for_engine(EngineId::Unity, true), None);

        assert_eq!(a.proxy_dll(true), Some(&PathBuf::from("okm_proxy_dll.dll")));
        assert_eq!(a.proxy_dll(false), Some(&PathBuf::from("okm_proxy_dll_x86.dll")));
    }

    #[test]
    fn write_temp_boot_file_roundtrips_boot_config() {
        let cfg = BootConfig {
            pipe_name: r"\\.\pipe\okm.test.123".to_string(),
            ws_url: Some("ws://127.0.0.1:9000?token=abc".to_string()),
            auth_nonce: "nonce123".to_string(),
            engine_id: EngineId::WolfRpg,
            game_dir: Some(r"D:\Games\Test".to_string()),
            runtime_dir: None,
            cdp_port: Some(9222),
            save_redirect_dir: Some(r"D:\Games\Test\Save_Gemikami".to_string()),
            jp_locale: true,
        };
        let path = write_temp_boot_file(&cfg).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let decoded: BootConfig = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(decoded.pipe_name, cfg.pipe_name);
        assert_eq!(decoded.save_redirect_dir, cfg.save_redirect_dir);
        assert!(decoded.jp_locale);
    }
}
