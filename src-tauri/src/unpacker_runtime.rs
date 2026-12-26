use crate::translation_runtime::ConfigCorruptionIssue;
use okm_core::unpacker::{
    aggregate_input_paths, analyze_file, default_unpack_history_path,
    default_unpack_passwords_path, default_unpack_resume_sessions_path,
    default_unpack_settings_path, extract_batch_readonly_with_sessions, resolve_engines,
    scan_games_in_dir, AnalysisReport, BatchExtractResult, DetectedGameCandidate, EngineInfo,
    ExtractRequest, PasswordImportReport, ResumeSessionStore, UnpackHistoryEntry,
    UnpackHistoryStore, UnpackPasswordEntry, UnpackPasswordStore, UnpackSettings,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

static TASK_COUNTER: AtomicU64 = AtomicU64::new(1);

fn next_task_id() -> String {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = TASK_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("unpack_{ts}_{seq}")
}

fn effective_auto_save_password(at_start: bool, at_end: bool) -> bool {
    at_start && at_end
}

fn build_history_entry_from_result(
    r: &okm_core::unpacker::SingleExtractResult,
    auto_save_password: bool,
) -> UnpackHistoryEntry {
    let used_pw = !r.password_used.is_empty();
    UnpackHistoryEntry {
        id: String::new(),
        timestamp: 0,
        file_name: r.file_name.clone(),
        src_path: r.src_path.clone(),
        output_dir: r.output_dir.clone(),
        ok: r.ok,
        layers: r.layers,
        files: r.files,
        blocked_entries: r.blocked_entries,
        elapsed_sec: r.elapsed_sec,
        password_used: if auto_save_password {
            r.password_used.clone()
        } else {
            String::new()
        },
        used_password: used_pw,
        message: r.message.clone(),
        engine_used: r.engine_used.clone(),
    }
}

fn merge_hit_into_current_store(
    store: &mut UnpackPasswordStore,
    password: &str,
    initial_passwords: &HashSet<String>,
    auto_save_new: bool,
) -> bool {
    if password.is_empty() {
        return false;
    }
    if store.entries.iter().any(|e| e.password == password) {
        return store.record_hit(password, false);
    }
    if initial_passwords.contains(password) {
        return false;
    }
    store.record_hit(password, auto_save_new)
}

pub struct UnpackerRuntime {
    passwords_path: PathBuf,
    settings_path: PathBuf,
    history_path: PathBuf,
    resume_sessions_path: PathBuf,
    passwords: Mutex<UnpackPasswordStore>,
    passwords_corruption: Mutex<Option<ConfigCorruptionIssue>>,
    settings: Mutex<UnpackSettings>,
    history: Mutex<UnpackHistoryStore>,
    resume_sessions: Mutex<ResumeSessionStore>,
    running: AtomicBool,
    cancel_flag: Arc<AtomicBool>,
    active_task_id: Mutex<Option<String>>,
}

impl UnpackerRuntime {
    pub fn new() -> Self {
        Self::new_with_all_paths(
            default_unpack_passwords_path(),
            default_unpack_settings_path(),
            default_unpack_history_path(),
            default_unpack_resume_sessions_path(),
        )
    }

    #[allow(dead_code)]
    pub fn new_with_paths(
        passwords_path: PathBuf,
        settings_path: PathBuf,
        history_path: PathBuf,
    ) -> Self {
        let resume_sessions_path = history_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("unpack_resume_sessions.json");
        Self::new_with_all_paths(
            passwords_path,
            settings_path,
            history_path,
            resume_sessions_path,
        )
    }

    pub fn new_with_all_paths(
        passwords_path: PathBuf,
        settings_path: PathBuf,
        history_path: PathBuf,
        resume_sessions_path: PathBuf,
    ) -> Self {
        let (passwords, passwords_corruption) =
            match UnpackPasswordStore::load_or_default(&passwords_path) {
                Ok(s) => (s, None),
                Err(e) => {
                    let err_str = e.to_string();
                    okm_core::logging::append_default_log(
                        "error",
                        "unpacker",
                        &format!("Failed to load {}: {err_str}", passwords_path.display()),
                    );
                    (
                        UnpackPasswordStore::default(),
                        Some(ConfigCorruptionIssue {
                            kind: "unpack-passwords".to_string(),
                            path: passwords_path.display().to_string(),
                            error: err_str,
                        }),
                    )
                }
            };
        let settings = UnpackSettings::load_or_default(&settings_path).unwrap_or_default();
        let history = UnpackHistoryStore::load_or_default(&history_path).unwrap_or_default();
        let resume_sessions =
            ResumeSessionStore::load_or_default(&resume_sessions_path).unwrap_or_default();

        Self {
            passwords_path,
            settings_path,
            history_path,
            resume_sessions_path,
            passwords: Mutex::new(passwords),
            passwords_corruption: Mutex::new(passwords_corruption),
            settings: Mutex::new(settings),
            history: Mutex::new(history),
            resume_sessions: Mutex::new(resume_sessions),
            running: AtomicBool::new(false),
            cancel_flag: Arc::new(AtomicBool::new(false)),
            active_task_id: Mutex::new(None),
        }
    }

    pub fn get_passwords_corruption(&self) -> Option<ConfigCorruptionIssue> {
        self.passwords_corruption.lock().ok().and_then(|g| g.clone())
    }

    fn ensure_passwords_writable(&self) -> Result<(), String> {
        if let Ok(g) = self.passwords_corruption.lock() {
            if let Some(ref issue) = *g {
                return Err(format!(
                    "解压密码字典已损坏，已阻止覆盖原文件（{}）。请先在顶部横幅中「重新读取」或「备份原件并重置」。",
                    issue.path
                ));
            }
        }
        Ok(())
    }

    pub fn reload_passwords_config(&self) -> Result<(), String> {
        match UnpackPasswordStore::load_or_default(&self.passwords_path) {
            Ok(store) => {
                if let Ok(mut g) = self.passwords.lock() {
                    *g = store;
                }
                if let Ok(mut cg) = self.passwords_corruption.lock() {
                    *cg = None;
                }
                Ok(())
            }
            Err(e) => {
                let err_str = e.to_string();
                if let Ok(mut cg) = self.passwords_corruption.lock() {
                    *cg = Some(ConfigCorruptionIssue {
                        kind: "unpack-passwords".to_string(),
                        path: self.passwords_path.display().to_string(),
                        error: err_str.clone(),
                    });
                }
                Err(err_str)
            }
        }
    }

    pub fn backup_and_reset_passwords_config(&self) -> Result<String, String> {
        let bak = if self.passwords_path.exists() {
            okm_core::storage::backup_corrupted_file(&self.passwords_path)
                .map_err(|e| e.to_string())?
                .display()
                .to_string()
        } else {
            String::new()
        };
        let fresh = UnpackPasswordStore::default();
        fresh
            .save_atomic(&self.passwords_path)
            .map_err(|e| e.to_string())?;
        if let Ok(mut g) = self.passwords.lock() {
            *g = fresh;
        }
        if let Ok(mut cg) = self.passwords_corruption.lock() {
            *cg = None;
        }
        Ok(bak)
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    pub fn get_settings(&self) -> Result<UnpackSettings, String> {
        self.settings
            .lock()
            .map(|g| g.clone())
            .map_err(|e| e.to_string())
    }

    pub fn save_settings(&self, mut next: UnpackSettings) -> Result<UnpackSettings, String> {
        next.max_depth = next.max_depth.clamp(1, 10);
        next.save_atomic(&self.settings_path)
            .map_err(|e| e.to_string())?;
        if let Ok(mut g) = self.settings.lock() {
            *g = next.clone();
        }
        Ok(next)
    }

    pub fn list_engines(&self) -> Result<Vec<EngineInfo>, String> {
        let s = self.get_settings()?;
        Ok(resolve_engines(&s))
    }

    pub fn analyze_paths(&self, paths: Vec<String>) -> Result<Vec<AnalysisReport>, String> {
        let s = self.get_settings()?;
        let engines = resolve_engines(&s);
        let input_paths: Vec<PathBuf> = paths.into_iter().map(PathBuf::from).collect();
        let (targets, _renamed) = aggregate_input_paths(&input_paths);
        let mut reports = Vec::with_capacity(targets.len());
        for p in targets {
            match analyze_file(&p, &s, &engines) {
                Ok(r) => reports.push(r),
                Err(e) => {
                    return Err(format!("分析 {} 失败：{e}", p.display()));
                }
            }
        }
        Ok(reports)
    }

    pub fn list_passwords(&self) -> Result<Vec<UnpackPasswordEntry>, String> {
        self.passwords
            .lock()
            .map(|g| g.sorted_entries())
            .map_err(|e| e.to_string())
    }

    pub fn upsert_password(
        &self,
        id: Option<String>,
        password: String,
        label: String,
        category: String,
        pinned: bool,
    ) -> Result<UnpackPasswordEntry, String> {
        self.ensure_passwords_writable()?;
        let mut g = self.passwords.lock().map_err(|e| e.to_string())?;
        let mut next = g.clone();
        let entry = next
            .upsert(id.as_deref(), &password, &label, &category, pinned)
            .map_err(|e| e.to_string())?;
        next.save_atomic(&self.passwords_path)
            .map_err(|e| e.to_string())?;
        *g = next;
        Ok(entry)
    }

    pub fn delete_password(&self, id: String) -> Result<bool, String> {
        self.ensure_passwords_writable()?;
        let mut g = self.passwords.lock().map_err(|e| e.to_string())?;
        let mut next = g.clone();
        let removed = next.remove(&id);
        if removed {
            next.save_atomic(&self.passwords_path)
                .map_err(|e| e.to_string())?;
            *g = next;
        }
        Ok(removed)
    }

    pub fn toggle_pin_password(&self, id: String) -> Result<Option<UnpackPasswordEntry>, String> {
        self.ensure_passwords_writable()?;
        let mut g = self.passwords.lock().map_err(|e| e.to_string())?;
        let mut next = g.clone();
        let updated = next.toggle_pin(&id);
        if updated.is_some() {
            next.save_atomic(&self.passwords_path)
                .map_err(|e| e.to_string())?;
            *g = next;
        }
        Ok(updated)
    }

    pub fn import_passwords_file(&self, file_path: String) -> Result<PasswordImportReport, String> {
        self.ensure_passwords_writable()?;
        let content = std::fs::read_to_string(&file_path)
            .map_err(|e| format!("读取字典文件失败：{e}"))?;
        let is_json = file_path.to_ascii_lowercase().ends_with(".json")
            || content.trim_start().starts_with('[');
        let mut g = self.passwords.lock().map_err(|e| e.to_string())?;
        let mut next = g.clone();
        let rep = next.import_text(&content, is_json).map_err(|e| e.to_string())?;
        next.save_atomic(&self.passwords_path)
            .map_err(|e| e.to_string())?;
        *g = next;
        Ok(rep)
    }

    pub fn export_passwords_file(&self, file_path: String, format: String) -> Result<(), String> {
        let content = {
            let g = self.passwords.lock().map_err(|e| e.to_string())?;
            if format.eq_ignore_ascii_case("txt") {
                g.export_txt()
            } else {
                g.export_json().map_err(|e| e.to_string())?
            }
        };
        std::fs::write(&file_path, content).map_err(|e| format!("导出字典失败：{e}"))?;
        Ok(())
    }

    pub fn list_history(&self) -> Result<Vec<UnpackHistoryEntry>, String> {
        self.history
            .lock()
            .map(|g| g.entries.clone())
            .map_err(|e| e.to_string())
    }

    pub fn clear_history(&self) -> Result<(), String> {
        let mut g = self.history.lock().map_err(|e| e.to_string())?;
        let mut next = g.clone();
        next.clear();
        next.save_atomic(&self.history_path)
            .map_err(|e| e.to_string())?;
        *g = next;
        Ok(())
    }

    pub fn cancel_current(&self) -> bool {
        if self.running.load(Ordering::Relaxed) {
            self.cancel_flag.store(true, Ordering::Relaxed);
            return true;
        }
        false
    }

    pub fn start_extract(
        self: &Arc<Self>,
        app: AppHandle,
        req: ExtractRequest,
    ) -> Result<String, String> {
        if req.paths.is_empty() {
            return Err("请先添加要解压的文件或目录".into());
        }
        if self
            .running
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("当前已有解压任务正在运行，请等待完成或先取消".into());
        }
        let task_id = next_task_id();
        self.cancel_flag.store(false, Ordering::SeqCst);
        if let Ok(mut g) = self.active_task_id.lock() {
            *g = Some(task_id.clone());
        }

        let runtime = Arc::clone(self);
        let cancel = Arc::clone(&self.cancel_flag);
        let tid = task_id.clone();

        std::thread::spawn(move || {
            let settings = runtime.get_settings().unwrap_or_default();
            let (ordered_passwords, initial_passwords): (Vec<String>, HashSet<String>) = runtime
                .passwords
                .lock()
                .map(|g| {
                    let ordered = g.ordered_passwords();
                    let initial = g.entries.iter().map(|e| e.password.clone()).collect();
                    (ordered, initial)
                })
                .unwrap_or_default();

            let mut resume_sessions = runtime
                .resume_sessions
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            let before_sessions = resume_sessions.clone();

            let app_prog = app.clone();
            let mut batch: BatchExtractResult = extract_batch_readonly_with_sessions(
                &req,
                &settings,
                &ordered_passwords,
                Some(&mut resume_sessions),
                &tid,
                &cancel,
                |evt| {
                    let _ = app_prog.emit("unpack:progress", &evt);
                },
            );

            if resume_sessions != before_sessions {
                if let Ok(mut sg) = runtime.resume_sessions.lock() {
                    *sg = resume_sessions.clone();
                }
                if let Err(e) = resume_sessions.save_atomic(&runtime.resume_sessions_path) {
                    let msg = format!("保存续解保护会话失败：{e}");
                    okm_core::logging::append_default_log("warn", "unpacker", &msg);
                    batch.warnings.push(msg);
                }
            }

            runtime.persist_batch_results(&mut batch, &initial_passwords, settings.auto_save_password);

            if let Ok(mut g) = runtime.active_task_id.lock() {
                *g = None;
            }
            runtime.running.store(false, Ordering::SeqCst);
            let _ = app.emit("unpack:finished", &batch);
        });

        Ok(task_id)
    }

    fn persist_batch_results(
        &self,
        batch: &mut BatchExtractResult,
        initial_passwords: &HashSet<String>,
        auto_save_at_start: bool,
    ) {
        let auto_save_at_end = self
            .get_settings()
            .map(|s| s.auto_save_password)
            .unwrap_or(auto_save_at_start);
        // Strict privacy: persist plaintext password to dictionary & history ONLY if
        // autoSavePassword remained enabled at both task start and task completion.
        let allow_save_plaintext = effective_auto_save_password(auto_save_at_start, auto_save_at_end);

        let mut hit_passwords: Vec<String> = Vec::new();
        for r in &batch.results {
            if !r.passwords_hit.is_empty() {
                hit_passwords.extend(r.passwords_hit.iter().cloned());
            } else if !r.password_used.is_empty() {
                hit_passwords.push(r.password_used.clone());
            }
        }
        if !hit_passwords.is_empty() {
            if self.ensure_passwords_writable().is_ok() {
                if let Ok(mut g) = self.passwords.lock() {
                    let mut next = g.clone();
                    let mut changed = false;
                    for pw in &hit_passwords {
                        if merge_hit_into_current_store(
                            &mut next,
                            pw,
                            initial_passwords,
                            allow_save_plaintext,
                        ) {
                            changed = true;
                        }
                    }
                    if changed {
                        match next.save_atomic(&self.passwords_path) {
                            Ok(()) => *g = next,
                            Err(e) => {
                                let msg = format!("保存命中密码到字典失败：{e}");
                                okm_core::logging::append_default_log("warn", "unpacker", &msg);
                                batch.warnings.push(msg);
                            }
                        }
                    }
                }
            } else {
                let msg = "密码字典文件已损坏，已跳过自动记录命中密码".to_string();
                okm_core::logging::append_default_log("warn", "unpacker", &msg);
                batch.warnings.push(msg);
            }
        }

        if let Ok(mut hg) = self.history.lock() {
            let mut next_hist = hg.clone();
            for r in &batch.results {
                next_hist.push(build_history_entry_from_result(r, allow_save_plaintext));
            }
            match next_hist.save_atomic(&self.history_path) {
                Ok(()) => *hg = next_hist,
                Err(e) => {
                    let msg = format!("保存解压历史失败：{e}");
                    okm_core::logging::append_default_log("warn", "unpacker", &msg);
                    batch.warnings.push(msg);
                }
            }
        }
    }

    pub fn scan_games(&self, dir_path: String) -> Vec<DetectedGameCandidate> {
        scan_games_in_dir(Path::new(&dir_path))
    }
}

#[cfg(windows)]
pub async fn pick_unpack_files_dialog() -> Result<Vec<String>, String> {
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
        let filter: Vec<u16> = "All Files (*.*)\0*.*\0Archives (*.zip;*.rar;*.7z;*.tar;*.gz;*.xz;*.zst;*.001)\0*.zip;*.rar;*.7z;*.tar;*.gz;*.xz;*.zst;*.001\0Media & Stego (*.mp4;*.mkv;*.jpg;*.png;*.gif;*.exe)\0*.mp4;*.mkv;*.jpg;*.png;*.gif;*.exe\0\0"
            .encode_utf16()
            .collect();
        let title: Vec<u16> = "选择要智能解压的文件（可多选）\0".encode_utf16().collect();
        let mut buf = vec![0u16; 65536];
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
            // OFN_EXPLORER | OFN_ALLOWMULTISELECT | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST
            flags: 0x0008_0000 | 0x0000_0200 | 0x0000_1000 | 0x0000_0800,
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
            return Ok(Vec::new());
        }
        // Parse either single ("dir\file\0\0") or multi ("dir\0f1\0f2\0\0")
        let mut parts: Vec<String> = Vec::new();
        let mut start = 0usize;
        while start < buf.len() {
            if buf[start] == 0 {
                break;
            }
            let rel = buf[start..].iter().position(|&c| c == 0).unwrap_or(buf.len() - start);
            parts.push(String::from_utf16_lossy(&buf[start..start + rel]));
            start += rel + 1;
        }
        if parts.is_empty() {
            return Ok(Vec::new());
        }
        if parts.len() == 1 {
            return Ok(parts);
        }
        let dir = PathBuf::from(&parts[0]);
        Ok(parts[1..]
            .iter()
            .map(|name| dir.join(name).to_string_lossy().into_owned())
            .collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(not(windows))]
pub async fn pick_unpack_files_dialog() -> Result<Vec<String>, String> {
    Ok(Vec::new())
}

#[cfg(windows)]
pub async fn pick_folder_dialog(title_text: String) -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(move || {
        use std::ffi::c_void;
        #[repr(C)]
        struct BrowseInfoW {
            hwnd_owner: *mut c_void,
            pidl_root: *mut c_void,
            psz_display_name: *mut u16,
            lpsz_title: *const u16,
            ul_flags: u32,
            lpfn: *mut c_void,
            l_param: isize,
            i_image: i32,
        }
        #[link(name = "ole32")]
        extern "system" {
            fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> i32;
            fn CoUninitialize();
            fn CoTaskMemFree(pv: *mut c_void);
        }
        #[link(name = "shell32")]
        extern "system" {
            fn SHBrowseForFolderW(lpbi: *mut BrowseInfoW) -> *mut c_void;
            fn SHGetPathFromIDListW(pidl: *const c_void, psz_path: *mut u16) -> i32;
        }
        // COINIT_APARTMENTTHREADED = 0x2
        let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), 0x2) };
        let title: Vec<u16> = format!("{title_text}\0").encode_utf16().collect();
        let mut display = vec![0u16; 260];
        let mut bi = BrowseInfoW {
            hwnd_owner: std::ptr::null_mut(),
            pidl_root: std::ptr::null_mut(),
            psz_display_name: display.as_mut_ptr(),
            lpsz_title: title.as_ptr(),
            // BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE
            ul_flags: 0x0001 | 0x0040,
            lpfn: std::ptr::null_mut(),
            l_param: 0,
            i_image: 0,
        };
        let pidl = unsafe { SHBrowseForFolderW(&mut bi) };
        let result = if !pidl.is_null() {
            let mut path_buf = vec![0u16; 4096];
            let ok = unsafe { SHGetPathFromIDListW(pidl, path_buf.as_mut_ptr()) };
            unsafe { CoTaskMemFree(pidl) };
            if ok != 0 {
                let end = path_buf.iter().position(|&c| c == 0).unwrap_or(path_buf.len());
                Some(String::from_utf16_lossy(&path_buf[..end]))
            } else {
                None
            }
        } else {
            None
        };
        if hr >= 0 {
            unsafe { CoUninitialize() };
        }
        Ok(result)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(not(windows))]
pub async fn pick_folder_dialog(_title_text: String) -> Result<Option<String>, String> {
    Ok(None)
}

#[cfg(windows)]
pub async fn pick_single_file_dialog(
    save: bool,
    title_str: String,
    filter_str: String,
    default_name: String,
    default_ext: String,
) -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(move || {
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
        let filter: Vec<u16> = filter_str.encode_utf16().collect();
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
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(not(windows))]
pub async fn pick_single_file_dialog(
    _save: bool,
    _title_str: String,
    _filter_str: String,
    _default_name: String,
    _default_ext: String,
) -> Result<Option<String>, String> {
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_entry_respects_auto_save_password_flag() {
        let dir = std::env::temp_dir().join(format!(
            "okm_test_hist_pw_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let hist_path = dir.join("unpack_history.json");
        let dummy_pw = "FAKE_TEST_SECRET_123";
        let res = okm_core::unpacker::SingleExtractResult {
            src_path: "a.zip".into(),
            source_paths: Vec::new(),
            file_name: "a.zip".into(),
            output_dir: "out".into(),
            ok: true,
            needs_password: false,
            inner_paused: false,
            pending_password_paths: Vec::new(),
            resume_token: None,
            blocked_package: false,
            cancelled: false,
            layers: 1,
            files: 1,
            skipped_conflicts: 0,
            blocked_entries: 0,
            elapsed_sec: 0.1,
            password_used: dummy_pw.into(),
            passwords_hit: vec![dummy_pw.into()],
            engine_used: "builtin".into(),
            message: "ok".into(),
            logs: Vec::new(),
            detected_games: Vec::new(),
        };

        let mut store = UnpackHistoryStore::default();
        store.push(build_history_entry_from_result(&res, false));
        store.save_atomic(&hist_path).unwrap();
        let raw_off = std::fs::read_to_string(&hist_path).unwrap();
        assert!(!raw_off.contains(dummy_pw), "plaintext leaked when auto_save=false");
        assert!(store.entries[0].used_password);
        assert!(store.entries[0].password_used.is_empty());

        store.clear();
        store.push(build_history_entry_from_result(&res, true));
        store.save_atomic(&hist_path).unwrap();
        let raw_on = std::fs::read_to_string(&hist_path).unwrap();
        assert!(raw_on.contains(dummy_pw));
        assert!(store.entries[0].used_password);

        store.clear();
        store.save_atomic(&hist_path).unwrap();
        let raw_cleared = std::fs::read_to_string(&hist_path).unwrap();
        assert!(!raw_cleared.contains(dummy_pw));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn password_hit_merge_preserves_concurrent_add_pin_and_delete() {
        let mut initial = UnpackPasswordStore::default();
        let e_keep = initial.upsert(None, "keep_pw", "Keep", "", false).unwrap();
        let e_del = initial.upsert(None, "del_pw", "Del", "", false).unwrap();
        let initial_set: HashSet<String> =
            initial.entries.iter().map(|e| e.password.clone()).collect();

        let mut current = initial.clone();
        assert!(current.remove(&e_del.id));
        assert!(current.toggle_pin(&e_keep.id).is_some());
        current.upsert(None, "user_added", "New", "", true).unwrap();

        assert!(merge_hit_into_current_store(&mut current, "keep_pw", &initial_set, true));
        assert!(!merge_hit_into_current_store(&mut current, "del_pw", &initial_set, true));
        assert!(merge_hit_into_current_store(&mut current, "fresh_pw", &initial_set, true));

        assert!(current.entries.iter().find(|e| e.password == "keep_pw").is_some_and(|e| e.pinned && e.hit_count == 1));
        assert!(!current.entries.iter().any(|e| e.password == "del_pw"));
        assert!(current.entries.iter().any(|e| e.password == "user_added"));
        assert!(current.entries.iter().any(|e| e.password == "fresh_pw"));
    }

    #[test]
    fn corrupted_password_store_blocks_overwrite_until_reloaded_or_backed_up() {
        let dir = std::env::temp_dir().join(format!(
            "okm_test_pw_corrupt_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let pw_path = dir.join("unpack_passwords.json");
        let bad = br#"[ { "password": "#;
        std::fs::write(&pw_path, bad).unwrap();

        let rt = UnpackerRuntime::new_with_paths(
            pw_path.clone(),
            dir.join("unpack_settings.json"),
            dir.join("unpack_history.json"),
        );
        assert!(rt.get_passwords_corruption().is_some());
        assert!(rt
            .upsert_password(None, "abc".into(), String::new(), String::new(), false)
            .is_err());
        assert_eq!(std::fs::read(&pw_path).unwrap(), bad);

        let bak = rt.backup_and_reset_passwords_config().unwrap();
        assert_eq!(std::fs::read(&bak).unwrap(), bad);
        assert!(rt.get_passwords_corruption().is_none());
        assert!(rt
            .upsert_password(None, "abc".into(), String::new(), String::new(), false)
            .is_ok());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn auto_save_password_mid_task_toggle_enforces_strict_start_and_end_privacy() {
        let dir = std::env::temp_dir().join(format!(
            "okm_test_mid_toggle_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let make_batch = |pw: &str| BatchExtractResult {
            task_id: "t1".into(),
            succeeded: 1,
            failed: 0,
            cancelled: false,
            warnings: Vec::new(),
            results: vec![okm_core::unpacker::SingleExtractResult {
                src_path: "a.zip".into(),
                source_paths: Vec::new(),
                file_name: "a.zip".into(),
                output_dir: "out".into(),
                ok: true,
                needs_password: false,
                inner_paused: false,
                pending_password_paths: Vec::new(),
                resume_token: None,
                blocked_package: false,
                cancelled: false,
                layers: 1,
                files: 1,
                skipped_conflicts: 0,
                blocked_entries: 0,
                elapsed_sec: 0.1,
                password_used: pw.into(),
                passwords_hit: vec![pw.into()],
                engine_used: "builtin".into(),
                message: "ok".into(),
                logs: Vec::new(),
                detected_games: Vec::new(),
            }],
        };

        // Case 1: started with auto_save=true, toggled OFF mid-task -> neither dictionary nor history gets plaintext
        let rt1 = UnpackerRuntime::new_with_paths(
            dir.join("pw1.json"),
            dir.join("set1.json"),
            dir.join("hist1.json"),
        );
        let s_off = UnpackSettings {
            auto_save_password: false,
            ..Default::default()
        };
        rt1.save_settings(s_off).unwrap();
        let mut b1 = make_batch("MID_TOGGLE_OFF_SECRET");
        rt1.persist_batch_results(&mut b1, &HashSet::new(), true);
        assert!(rt1.list_passwords().unwrap().is_empty());
        let h1 = rt1.list_history().unwrap();
        assert_eq!(h1.len(), 1);
        assert!(h1[0].used_password);
        assert!(h1[0].password_used.is_empty());
        assert!(!std::fs::read_to_string(dir.join("hist1.json")).unwrap().contains("MID_TOGGLE_OFF_SECRET"));

        // Case 2: started with auto_save=false, toggled ON mid-task -> still omits plaintext
        let rt2 = UnpackerRuntime::new_with_paths(
            dir.join("pw2.json"),
            dir.join("set2.json"),
            dir.join("hist2.json"),
        );
        let s_on = UnpackSettings {
            auto_save_password: true,
            ..Default::default()
        };
        rt2.save_settings(s_on.clone()).unwrap();
        let mut b2 = make_batch("MID_TOGGLE_ON_SECRET");
        rt2.persist_batch_results(&mut b2, &HashSet::new(), false);
        assert!(rt2.list_passwords().unwrap().is_empty());
        let h2 = rt2.list_history().unwrap();
        assert!(h2[0].used_password && h2[0].password_used.is_empty());

        // Case 3: both start and end true -> plaintext saved consistently in both dictionary and history
        let rt3 = UnpackerRuntime::new_with_paths(
            dir.join("pw3.json"),
            dir.join("set3.json"),
            dir.join("hist3.json"),
        );
        rt3.save_settings(s_on).unwrap();
        let mut b3 = make_batch("BOTH_ON_SECRET");
        rt3.persist_batch_results(&mut b3, &HashSet::new(), true);
        assert_eq!(rt3.list_passwords().unwrap().len(), 1);
        assert_eq!(rt3.list_history().unwrap()[0].password_used, "BOTH_ON_SECRET");

        // Case 4: history save failure preserves in-memory history and surfaces visible warning
        let bad_hist_dir = dir.join("hist_is_dir");
        std::fs::create_dir_all(&bad_hist_dir).unwrap();
        let rt4 = UnpackerRuntime::new_with_paths(
            dir.join("pw4.json"),
            dir.join("set4.json"),
            bad_hist_dir,
        );
        let mut b4 = make_batch("");
        rt4.persist_batch_results(&mut b4, &HashSet::new(), false);
        assert!(rt4.list_history().unwrap().is_empty(), "failed history save must not mutate memory");
        assert!(!b4.warnings.is_empty(), "failed history save must emit visible warning");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
