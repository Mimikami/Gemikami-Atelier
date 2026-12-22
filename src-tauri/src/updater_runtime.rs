use okm_core::updater::{
    check_latest_release, cleanup_stale_update_artifacts, clear_last_update_error,
    default_update_settings_path, download_and_stage_update, install_dir,
    prepare_and_spawn_updater, read_last_update_error, try_confirm_update_startup,
    LastUpdateError, StagedUpdateInfo, UpdateCheckResult, UpdateSettings, APP_EXE_NAME,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter};

pub struct UpdaterRuntime {
    settings_path: PathBuf,
    settings: Mutex<UpdateSettings>,
    cancel: Arc<AtomicBool>,
    downloading: Arc<AtomicBool>,
    applying: Arc<AtomicBool>,
    startup_confirmed: AtomicBool,
    staged: Mutex<Option<StagedUpdateInfo>>,
}

impl UpdaterRuntime {
    pub fn new() -> Self {
        let settings_path = default_update_settings_path();
        let settings = UpdateSettings::load_or_default(&settings_path).unwrap_or_default();
        Self {
            settings_path,
            settings: Mutex::new(settings),
            cancel: Arc::new(AtomicBool::new(false)),
            downloading: Arc::new(AtomicBool::new(false)),
            applying: Arc::new(AtomicBool::new(false)),
            startup_confirmed: AtomicBool::new(false),
            staged: Mutex::new(None),
        }
    }

    pub fn confirm_startup(&self) -> Result<bool, String> {
        if self.startup_confirmed.load(Ordering::Acquire) {
            return Ok(false);
        }
        let dir = install_dir();
        match try_confirm_update_startup(&dir, env!("CARGO_PKG_VERSION")) {
            Ok(confirmed) => {
                cleanup_stale_update_artifacts(&dir);
                self.startup_confirmed.store(true, Ordering::Release);
                Ok(confirmed)
            }
            Err(e) => {
                okm_core::logging::append_default_log(
                    "error",
                    "updater",
                    &format!("Startup update confirmation failed (backup preserved for retry): {e}"),
                );
                Err(e.to_string())
            }
        }
    }

    pub fn get_settings(&self) -> Result<UpdateSettings, String> {
        self.settings
            .lock()
            .map(|g| g.clone())
            .map_err(|e| e.to_string())
    }

    pub fn save_settings(&self, mut next: UpdateSettings) -> Result<UpdateSettings, String> {
        next.proxy_url = next.proxy_url.trim().to_string();
        next.mirror_prefix = next.mirror_prefix.trim().to_string();
        if !next.mirror_prefix.is_empty()
            && !next.mirror_prefix.starts_with("http://")
            && !next.mirror_prefix.starts_with("https://")
        {
            return Err("镜像加速前缀必须以 http:// 或 https:// 开头".into());
        }
        next.save_atomic(&self.settings_path)
            .map_err(|e| e.to_string())?;
        if let Ok(mut g) = self.settings.lock() {
            *g = next.clone();
        }
        Ok(next)
    }

    pub fn get_last_error(&self) -> Option<LastUpdateError> {
        read_last_update_error()
    }

    pub fn clear_last_error(&self) {
        clear_last_update_error();
    }

    pub fn check_updates(&self) -> Result<UpdateCheckResult, String> {
        let settings = self.get_settings()?;
        check_latest_release(env!("CARGO_PKG_VERSION"), &settings).map_err(|e| e.to_string())
    }

    pub fn download_and_stage(
        &self,
        app: AppHandle,
        check: UpdateCheckResult,
    ) -> Result<StagedUpdateInfo, String> {
        if self
            .downloading
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("已有更新包正在下载中，请稍候".into());
        }
        self.cancel.store(false, Ordering::SeqCst);

        let settings = match self.get_settings() {
            Ok(s) => s,
            Err(e) => {
                self.downloading.store(false, Ordering::SeqCst);
                return Err(e);
            }
        };
        let cancel = Arc::clone(&self.cancel);
        let target_dir = install_dir();
        let res = download_and_stage_update(&check, &settings, &target_dir, &cancel, |ev| {
            let _ = app.emit("okm:update-progress", &ev);
        });
        self.downloading.store(false, Ordering::SeqCst);

        let staged = res.map_err(|e| e.to_string())?;
        if let Ok(mut g) = self.staged.lock() {
            *g = Some(staged.clone());
        }
        Ok(staged)
    }

    pub fn cancel_download(&self) -> bool {
        if self.downloading.load(Ordering::Relaxed) {
            self.cancel.store(true, Ordering::SeqCst);
            true
        } else {
            false
        }
    }

    pub fn apply_staged(
        &self,
        app: AppHandle,
        has_active_sessions: bool,
        unpacker_running: bool,
    ) -> Result<(), String> {
        if has_active_sessions {
            return Err("当前仍有已挂载的游戏会话，请先关闭或断开游戏后再重启更新".into());
        }
        if unpacker_running {
            return Err("当前有解压任务正在运行，请等待解压完成后再更新".into());
        }
        if self
            .applying
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("正在重启并应用更新，请稍候...".into());
        }
        let staged = match self.staged.lock() {
            Ok(g) => match g.clone() {
                Some(s) => s,
                None => {
                    self.applying.store(false, Ordering::SeqCst);
                    return Err("尚未下载就绪的更新包，请先点击下载".to_string());
                }
            },
            Err(e) => {
                self.applying.store(false, Ordering::SeqCst);
                return Err(e.to_string());
            }
        };
        if !Path::new(&staged.payload_dir).join(APP_EXE_NAME).is_file() {
            self.applying.store(false, Ordering::SeqCst);
            return Err("暂存更新包已失效，请重新下载".into());
        }
        if let Err(e) = prepare_and_spawn_updater(&staged, &install_dir(), std::process::id()) {
            self.applying.store(false, Ordering::SeqCst);
            return Err(e.to_string());
        }
        okm_core::logging::append_default_log(
            "info",
            "updater",
            &format!("Spawning updater for v{} and exiting", staged.version),
        );
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            app.exit(0);
            std::thread::sleep(Duration::from_millis(3000));
            std::process::exit(0);
        });
        Ok(())
    }
}
