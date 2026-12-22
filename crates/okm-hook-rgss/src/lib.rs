pub mod jp_locale;
pub mod rgss_api;
pub mod ruby_bridge;
pub mod scheduler;

use okm_hook_runtime::{read_boot_config, read_boot_config_retry, HookRuntime};
use okm_protocol::{capability, BootConfig, ERR_ENGINE_NOT_READY};
use rgss_api::{RgssEvalBinding, RgssVariant, RubyValue, RUBY_QNIL};
use scheduler::MainThreadQueue;
use serde_json::json;
use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::LibraryLoader::{DisableThreadLibraryCalls, GetModuleHandleW, LoadLibraryW};

static QUEUE: OnceLock<Arc<MainThreadQueue>> = OnceLock::new();
static BINDING: OnceLock<RgssEvalBinding> = OnceLock::new();
static RUBY_READY: AtomicBool = AtomicBool::new(false);
static IN_TICK: AtomicBool = AtomicBool::new(false);
static TICK_COUNTER: AtomicU32 = AtomicU32::new(0);
static PRE_READY_TICKS: AtomicU32 = AtomicU32::new(0);
static SELF_MODULE: AtomicUsize = AtomicUsize::new(0);
static MAIN_TID: AtomicU32 = AtomicU32::new(0);
static MAIN_HWND: AtomicUsize = AtomicUsize::new(0);
static PROTECTED_TITLE: OnceLock<std::sync::Mutex<Option<ProtectedTitle>>> = OnceLock::new();

#[derive(Clone)]
struct ProtectedTitle {
    orig: String,
    translated: String,
    translated_w: Vec<u16>,
}

static mut ORIG_PEEK_MSG_W: *const c_void = std::ptr::null();
static mut ORIG_PEEK_MSG_A: *const c_void = std::ptr::null();
static mut ORIG_SET_WND_TEXT_W: *const c_void = std::ptr::null();

extern "system" {
    fn CreateThread(
        sec: *const c_void,
        stack_size: usize,
        start: unsafe extern "system" fn(*mut c_void) -> u32,
        param: *mut c_void,
        flags: u32,
        tid: *mut u32,
    ) -> *mut c_void;
    fn CloseHandle(h: *mut c_void) -> i32;
    fn GetCurrentThreadId() -> u32;
    fn GetModuleFileNameW(hmod: *mut c_void, buf: *mut u16, size: u32) -> u32;
    fn GetShortPathNameW(long_path: *const u16, short_path: *mut u16, buf_len: u32) -> u32;
}

#[link(name = "user32")]
extern "system" {
    fn FindWindowW(class_name: *const u16, window_name: *const u16) -> *mut c_void;
    fn GetWindowThreadProcessId(hwnd: *mut c_void, process_id: *mut u32) -> u32;
    fn EnumWindows(lp_enum_func: unsafe extern "system" fn(*mut c_void, isize) -> i32, lparam: isize) -> i32;
    fn IsWindowVisible(hwnd: *mut c_void) -> i32;
    fn IsWindowUnicode(hwnd: *mut c_void) -> i32;
    fn SetWindowTextW(hwnd: *mut c_void, lp_string: *const u16) -> i32;
    fn GetWindowTextW(hwnd: *mut c_void, lp_string: *mut u16, max_count: i32) -> i32;
    fn GetClassNameW(hwnd: *mut c_void, lp_class_name: *mut u16, max_count: i32) -> i32;
    fn GetWindow(hwnd: *mut c_void, cmd: u32) -> *mut c_void;
    fn GetWindowLongW(hwnd: *mut c_void, index: i32) -> i32;
    fn DefWindowProcW(hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> isize;
}

extern "system" {
    fn GetCurrentProcessId() -> u32;
    fn GetLastError() -> u32;
}

const GW_OWNER: u32 = 4;
const GWL_STYLE: i32 = -16;
const WS_CAPTION: i32 = 0x00C0_0000;
const WM_SETTEXT: u32 = 0x000C;

struct EnumHwndCandidate {
    pid: u32,
    best_score: u8,
    best_hwnd: *mut c_void,
    best_class: String,
}

unsafe fn read_window_class(hwnd: *mut c_void) -> String {
    let mut buf = [0u16; 128];
    let n = GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if n > 0 && (n as usize) < buf.len() {
        String::from_utf16_lossy(&buf[..n as usize])
    } else {
        String::new()
    }
}

unsafe fn read_window_caption(hwnd: *mut c_void) -> String {
    let mut buf = [0u16; 512];
    let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if n > 0 && (n as usize) < buf.len() {
        String::from_utf16_lossy(&buf[..n as usize])
    } else {
        String::new()
    }
}

unsafe extern "system" fn enum_rgss_hwnd_cb(hwnd: *mut c_void, lparam: isize) -> i32 {
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, &mut pid);
    let state = &mut *(lparam as *mut EnumHwndCandidate);
    if pid != state.pid {
        return 1;
    }
    let visible = IsWindowVisible(hwnd) != 0;
    let cls = read_window_class(hwnd);
    let is_rgss_cls = cls == "RGSS Player";
    let unowned = GetWindow(hwnd, GW_OWNER).is_null();
    let has_caption = (GetWindowLongW(hwnd, GWL_STYLE) & WS_CAPTION) != 0;

    let score = if visible && is_rgss_cls {
        4
    } else if visible && unowned && has_caption {
        3
    } else if visible {
        2
    } else if is_rgss_cls {
        1
    } else {
        0
    };

    if score > state.best_score {
        state.best_score = score;
        state.best_hwnd = hwnd;
        state.best_class = cls;
    }
    if score == 4 {
        0
    } else {
        1
    }
}

unsafe fn find_rgss_main_hwnd() -> (*mut c_void, String) {
    let cur_pid = GetCurrentProcessId();
    let mut state = EnumHwndCandidate {
        pid: cur_pid,
        best_score: 0,
        best_hwnd: std::ptr::null_mut(),
        best_class: String::new(),
    };
    EnumWindows(enum_rgss_hwnd_cb, &mut state as *mut _ as isize);
    if !state.best_hwnd.is_null() {
        return (state.best_hwnd, state.best_class);
    }
    let cls = to_wide_null("RGSS Player");
    let hwnd = FindWindowW(cls.as_ptr(), std::ptr::null());
    if !hwnd.is_null() {
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == cur_pid {
            return (hwnd, "RGSS Player".to_string());
        }
    }
    (std::ptr::null_mut(), String::new())
}

fn resolve_protected_title_text(pt: &ProtectedTitle, incoming: &str) -> String {
    if !pt.orig.is_empty() && incoming.contains(&pt.orig) {
        incoming.replacen(&pt.orig, &pt.translated, 1)
    } else {
        pt.translated.clone()
    }
}

unsafe fn wide_ptr_to_string(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while *p.add(len) != 0 && len < 4096 {
        len += 1;
    }
    String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
}

unsafe fn call_orig_set_window_text_w(hwnd: *mut c_void, wide: *const u16) -> i32 {
    if !ORIG_SET_WND_TEXT_W.is_null() {
        let f: unsafe extern "system" fn(*mut c_void, *const u16) -> i32 =
            std::mem::transmute(ORIG_SET_WND_TEXT_W);
        return f(hwnd, wide);
    }
    SetWindowTextW(hwnd, wide)
}

unsafe fn write_window_caption(hwnd: *mut c_void, wide: &[u16]) -> bool {
    let is_uni = IsWindowUnicode(hwnd) != 0;
    let mut ok = if is_uni {
        call_orig_set_window_text_w(hwnd, wide.as_ptr()) != 0
    } else {
        DefWindowProcW(hwnd, WM_SETTEXT, 0, wide.as_ptr() as isize) != 0
    };
    if !ok && !is_uni {
        ok = call_orig_set_window_text_w(hwnd, wide.as_ptr()) != 0;
    }
    ok
}

pub(crate) unsafe fn apply_protected_title_for_hwnd(hwnd: *mut c_void, incoming: &str) -> Option<i32> {
    if hwnd.is_null() {
        return None;
    }
    let main = MAIN_HWND.load(Ordering::Acquire);
    if main == 0 || main != hwnd as usize {
        return None;
    }
    let pt = {
        let lock = PROTECTED_TITLE.get()?;
        let guard = lock.lock().ok()?;
        guard.clone()?
    };
    let final_str = resolve_protected_title_text(&pt, incoming);
    let current = read_window_caption(hwnd);
    if current == final_str {
        return Some(1);
    }
    let ok = if final_str == pt.translated {
        write_window_caption(hwnd, &pt.translated_w)
    } else {
        let w = to_wide_null(&final_str);
        write_window_caption(hwnd, &w)
    };
    Some(if ok { 1 } else { 0 })
}

unsafe extern "system" fn hooked_set_window_text_w(hwnd: *mut c_void, text: *const u16) -> i32 {
    let incoming = wide_ptr_to_string(text);
    if let Some(rc) = apply_protected_title_for_hwnd(hwnd, &incoming) {
        return rc;
    }
    call_orig_set_window_text_w(hwnd, text)
}

unsafe fn set_title_pair_impl(orig_opt: Option<&str>, desired: &str) -> i32 {
    let wide = to_wide_null(desired);
    let (hwnd, cls_name) = find_rgss_main_hwnd();
    if hwnd.is_null() {
        append_early_hook_log(&format!("set_title: no hwnd found for pid={}", GetCurrentProcessId()));
        return 0;
    }
    let prev = read_window_caption(hwnd);
    let orig = orig_opt.unwrap_or(prev.as_str());
    let is_restoring = orig == desired;

    if is_restoring {
        let lock = PROTECTED_TITLE.get_or_init(|| std::sync::Mutex::new(None));
        if let Ok(mut guard) = lock.lock() {
            *guard = None;
        }
    }

    if prev == desired {
        MAIN_HWND.store(hwnd as usize, Ordering::Release);
        if !is_restoring {
            let lock = PROTECTED_TITLE.get_or_init(|| std::sync::Mutex::new(None));
            if let Ok(mut guard) = lock.lock() {
                *guard = Some(ProtectedTitle {
                    orig: orig.to_string(),
                    translated: desired.to_string(),
                    translated_w: wide,
                });
            }
        }
        return 1;
    }

    let is_uni = IsWindowUnicode(hwnd) != 0;
    let ok = write_window_caption(hwnd, &wide);
    let err = if ok { 0 } else { GetLastError() };
    let actual = read_window_caption(hwnd);
    if ok {
        MAIN_HWND.store(hwnd as usize, Ordering::Release);
        let lock = PROTECTED_TITLE.get_or_init(|| std::sync::Mutex::new(None));
        if let Ok(mut guard) = lock.lock() {
            *guard = if is_restoring {
                None
            } else {
                Some(ProtectedTitle {
                    orig: orig.to_string(),
                    translated: desired.to_string(),
                    translated_w: wide,
                })
            };
        }
    }
    append_early_hook_log(&format!(
        "set_title hwnd=0x{:x} cls='{}' unicode={} ok={} err={} prev='{}' desired='{}' actual='{}'",
        hwnd as usize, cls_name, is_uni, ok, err, prev, desired, actual
    ));
    if ok { 1 } else { 0 }
}

/// Win32API-callable window title setter for RGSS1/2/3.
#[no_mangle]
pub unsafe extern "system" fn okm_rgss_set_title_win32(title_ptr: *const u8, title_len: u32) -> i32 {
    if title_ptr.is_null() || title_len == 0 || title_len > 4096 {
        return 0;
    }
    let slice = std::slice::from_raw_parts(title_ptr, title_len as usize);
    let title = String::from_utf8_lossy(slice);
    set_title_pair_impl(None, &title)
}

/// Win32API-callable paired window title setter (`orig` + `desired`) for RGSS1/2/3.
#[no_mangle]
pub unsafe extern "system" fn okm_rgss_set_title_pair_win32(
    orig_ptr: *const u8,
    orig_len: u32,
    title_ptr: *const u8,
    title_len: u32,
) -> i32 {
    if title_ptr.is_null() || title_len == 0 || title_len > 4096 {
        return 0;
    }
    let desired = String::from_utf8_lossy(std::slice::from_raw_parts(title_ptr, title_len as usize));
    let orig_opt = if !orig_ptr.is_null() && orig_len > 0 && orig_len <= 4096 {
        Some(String::from_utf8_lossy(std::slice::from_raw_parts(orig_ptr, orig_len as usize)))
    } else {
        None
    };
    set_title_pair_impl(orig_opt.as_deref(), &desired)
}

/// Win32API-callable window title reader for RGSS1/2/3.
#[no_mangle]
pub unsafe extern "system" fn okm_rgss_get_title_win32(buf_ptr: *mut u8, buf_cap: u32) -> i32 {
    if buf_ptr.is_null() || buf_cap == 0 {
        return 0;
    }
    let (hwnd, _) = find_rgss_main_hwnd();
    if hwnd.is_null() {
        return 0;
    }
    let cap = read_window_caption(hwnd);
    let bytes = cap.as_bytes();
    let n = bytes.len().min(buf_cap as usize);
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), buf_ptr, n);
    n as i32
}

fn shared_queue() -> &'static Arc<MainThreadQueue> {
    QUEUE.get_or_init(|| Arc::new(MainThreadQueue::new()))
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn get_self_dll_short_path() -> String {
    let hmod = SELF_MODULE.load(Ordering::Acquire) as *mut c_void;
    if hmod.is_null() {
        return String::new();
    }
    unsafe {
        let mut long_buf = vec![0u16; 1024];
        let n = GetModuleFileNameW(hmod, long_buf.as_mut_ptr(), long_buf.len() as u32);
        if n == 0 {
            return String::new();
        }
        let mut short_buf = vec![0u16; 1024];
        let sn = GetShortPathNameW(long_buf.as_ptr(), short_buf.as_mut_ptr(), short_buf.len() as u32);
        if sn > 0 && (sn as usize) < short_buf.len() {
            String::from_utf16_lossy(&short_buf[..sn as usize])
        } else {
            String::from_utf16_lossy(&long_buf[..n as usize])
        }
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0F) as usize] as char);
    }
    out
}

/// Win32API-callable reply callback for RGSS1/2/3 (`RGSSEval`-only DLLs).
#[no_mangle]
pub unsafe extern "system" fn okm_rgss_reply_win32(
    task_id: u32,
    ok_flag: u32,
    payload_ptr: *const u8,
    payload_len: u32,
) -> u32 {
    let payload = if !payload_ptr.is_null() && payload_len > 0 && payload_len <= 16 * 1024 * 1024 {
        let slice = std::slice::from_raw_parts(payload_ptr, payload_len as usize);
        String::from_utf8_lossy(slice).into_owned()
    } else {
        String::new()
    };

    if ok_flag != 0 {
        shared_queue().complete_task(task_id as u64, Ok(payload));
    } else {
        shared_queue().complete_task(task_id as u64, Err((ERR_ENGINE_NOT_READY, payload)));
    }
    1
}

/// Ruby global function `okm_poll_rpc()` -> returns `"task_id|method|params_json"` or `nil` (for mkxp-z).
unsafe extern "C" fn rb_okm_poll_rpc(_self: RubyValue) -> RubyValue {
    let Some(binding) = BINDING.get() else {
        return RUBY_QNIL;
    };
    let Some(task) = shared_queue().try_pop_task() else {
        return RUBY_QNIL;
    };
    let packed = format!("{}|{}|{}", task.task_id, task.method, task.params_json);
    binding.make_ruby_string(&packed)
}

/// Ruby global function `okm_reply_rpc(task_id, ok_flag, json_or_err)` (for mkxp-z).
unsafe extern "C" fn rb_okm_reply_rpc(
    _self: RubyValue,
    tid_val: RubyValue,
    ok_val: RubyValue,
    str_val: RubyValue,
) -> RubyValue {
    let Some(binding) = BINDING.get() else {
        return RUBY_QNIL;
    };
    let task_id = (tid_val >> 1) as u64;
    let is_ok = (ok_val >> 1) != 0;
    let payload = binding.read_ruby_string(str_val).unwrap_or_default();

    if is_ok {
        shared_queue().complete_task(task_id, Ok(payload));
    } else {
        shared_queue().complete_task(task_id, Err((ERR_ENGINE_NOT_READY, payload)));
    }
    RUBY_QNIL
}

unsafe fn tick_main_thread() {
    let Some(binding) = BINDING.get() else {
        return;
    };

    let cur_tid = GetCurrentThreadId();
    let mut expected = MAIN_TID.load(Ordering::Acquire);
    if expected == 0 {
        let cls = to_wide_null("RGSS Player");
        let hwnd = FindWindowW(cls.as_ptr(), std::ptr::null());
        if !hwnd.is_null() {
            let mut wnd_pid: u32 = 0;
            let tid = GetWindowThreadProcessId(hwnd, &mut wnd_pid);
            if wnd_pid == std::process::id() && tid != 0 {
                let _ = MAIN_TID.compare_exchange(0, tid, Ordering::AcqRel, Ordering::Acquire);
                expected = MAIN_TID.load(Ordering::Acquire);
            }
        }
        if expected == 0 {
            let t = PRE_READY_TICKS.fetch_add(1, Ordering::Relaxed) + 1;
            if binding.variant == RgssVariant::MkxpZ || t >= 60 {
                let _ = MAIN_TID.compare_exchange(0, cur_tid, Ordering::AcqRel, Ordering::Acquire);
                expected = MAIN_TID.load(Ordering::Acquire);
            }
        }
    }
    if expected == 0 || expected != cur_tid {
        return;
    }

    if IN_TICK.swap(true, Ordering::AcqRel) {
        return;
    }

    if !RUBY_READY.load(Ordering::Acquire) {
        let t = PRE_READY_TICKS.fetch_add(1, Ordering::Relaxed) + 1;
        if t >= 15 && t % 15 == 0 {
            if t == 15 {
                append_early_hook_log(&format!("attempting OkmRgss Ruby bootstrap on main_tid={cur_tid}"));
            }
            match binding.eval_on_main_thread("raise unless defined?(Graphics)") {
                Ok(()) => {
                    binding.define_global_function("okm_poll_rpc", rb_okm_poll_rpc as *const c_void, 0);
                    binding.define_global_function("okm_reply_rpc", rb_okm_reply_rpc as *const c_void, 3);
                    let dll_path = get_self_dll_short_path();
                    let script = ruby_bridge::build_bootstrap_script(binding.variant, &dll_path);
                    match binding.eval_on_main_thread(&script) {
                        Ok(()) => {
                            RUBY_READY.store(true, Ordering::Release);
                            append_early_hook_log("OkmRgss Ruby module bootstrapped on main thread");
                        }
                        Err(e) => {
                            append_early_hook_log(&format!("OkmRgss bootstrap eval failed: {e}"));
                        }
                    }
                }
                Err(e) => {
                    if t == 15 || t % 90 == 0 {
                        append_early_hook_log(&format!("waiting for Graphics (tick={t}): {e}"));
                    }
                }
            }
        }
    }

    if RUBY_READY.load(Ordering::Acquire) {
        for _ in 0..4 {
            let Some(task) = shared_queue().try_pop_task() else {
                break;
            };
            let hex_p = hex_encode(task.params_json.as_bytes());
            let esc_m = task.method.replace('\'', "");
            let code = format!(
                "OkmRgss.dispatch_hex({}, '{}', '{}')",
                task.task_id, esc_m, hex_p
            );
            if let Err(e) = binding.eval_on_main_thread(&code) {
                append_early_hook_log(&format!("eval_on_main_thread failed for {}: {e}", task.method));
                shared_queue().complete_task(task.task_id, Err((ERR_ENGINE_NOT_READY, e)));
            }
        }
        let cnt = TICK_COUNTER.fetch_add(1, Ordering::Relaxed);
        if cnt % 4 == 0 {
            let _ = binding.eval_on_main_thread("OkmRgss.apply_locks");
        }
    }

    IN_TICK.store(false, Ordering::Release);
}

unsafe extern "system" fn hooked_peek_message_w(
    msg: *mut c_void,
    hwnd: *mut c_void,
    min: u32,
    max: u32,
    rem: u32,
) -> i32 {
    tick_main_thread();
    if !ORIG_PEEK_MSG_W.is_null() {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, u32, u32) -> i32 =
            std::mem::transmute(ORIG_PEEK_MSG_W);
        return f(msg, hwnd, min, max, rem);
    }
    0
}

unsafe extern "system" fn hooked_peek_message_a(
    msg: *mut c_void,
    hwnd: *mut c_void,
    min: u32,
    max: u32,
    rem: u32,
) -> i32 {
    tick_main_thread();
    if !ORIG_PEEK_MSG_A.is_null() {
        let f: unsafe extern "system" fn(*mut c_void, *mut c_void, u32, u32, u32) -> i32 =
            std::mem::transmute(ORIG_PEEK_MSG_A);
        return f(msg, hwnd, min, max, rem);
    }
    0
}

#[no_mangle]
pub extern "C" fn okm_rgss_tick() {
    unsafe {
        tick_main_thread();
    }
}

fn append_early_hook_log(msg: &str) {
    use std::io::Write;
    let path = std::env::temp_dir().join(format!("okm_hook_{}.log", std::process::id()));
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "[rgss] {msg}");
    }
}

unsafe extern "system" fn bootstrap_worker_proc(_: *mut c_void) -> u32 {
    bootstrap_worker();
    0
}

fn bootstrap_worker() {
    let pid = std::process::id();
    append_early_hook_log("bootstrap_worker started");
    let Ok(cfg_json) = read_boot_config_retry(pid, 2000) else {
        append_early_hook_log("read_boot_config failed");
        return;
    };
    let Ok(cfg) = serde_json::from_str::<BootConfig>(&cfg_json) else {
        append_early_hook_log("BootConfig JSON parse failed");
        return;
    };

    // Wait up to 8s for RGSS*.dll to be loaded into the process
    let mut binding_opt = None;
    for _ in 0..80 {
        if let Some(b) = RgssEvalBinding::detect_loaded() {
            binding_opt = Some(b);
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let Some(binding) = binding_opt else {
        append_early_hook_log("RGSS*.dll not detected within timeout");
        return;
    };
    append_early_hook_log(&format!("detected RGSS variant={:?}", binding.variant));

    let variant = binding.variant;
    let _ = BINDING.set(binding);

    if cfg.jp_locale {
        let summary = unsafe { jp_locale::install_minhook_jp_locale() };
        append_early_hook_log(&format!("installed RGSS MinHook JP locale: {summary}"));
    }

    unsafe {
        // Install MinHook on user32!PeekMessageW and PeekMessageA (never walk packed RGSS301.dll IAT!)
        let init_rc = jp_locale::MH_Initialize();
        let u32_w = to_wide_null("user32.dll");
        if GetModuleHandleW(u32_w.as_ptr()).is_null() {
            LoadLibraryW(u32_w.as_ptr());
        }
        let u32_mod = to_wide_null("user32");
        let r_pw = jp_locale::MH_CreateHookApi(
            u32_mod.as_ptr(),
            b"PeekMessageW\0".as_ptr() as *const c_char,
            hooked_peek_message_w as *const c_void,
            &raw mut ORIG_PEEK_MSG_W,
        );
        let r_pa = jp_locale::MH_CreateHookApi(
            u32_mod.as_ptr(),
            b"PeekMessageA\0".as_ptr() as *const c_char,
            hooked_peek_message_a as *const c_void,
            &raw mut ORIG_PEEK_MSG_A,
        );
        let r_sw = jp_locale::MH_CreateHookApi(
            u32_mod.as_ptr(),
            b"SetWindowTextW\0".as_ptr() as *const c_char,
            hooked_set_window_text_w as *const c_void,
            &raw mut ORIG_SET_WND_TEXT_W,
        );
        let r_en = jp_locale::MH_EnableHook(std::ptr::null());
        append_early_hook_log(&format!(
            "installed PeekMessage/SetWindowTextW MinHook init={init_rc} w={r_pw} a={r_pa} sw_w={r_sw} en={r_en}"
        ));
    }

    let queue = Arc::clone(shared_queue());
    let rt_slot: Arc<std::sync::Mutex<Option<HookRuntime>>> =
        Arc::new(std::sync::Mutex::new(None));
    let rt_cb = Arc::clone(&rt_slot);

    let Ok(rt) = HookRuntime::connect(
        &cfg.pipe_name,
        Arc::new(move |req| {
            let params_str = serde_json::to_string(&req.params).unwrap_or_else(|_| "{}".into());
            let res = queue.dispatch_and_wait(req.method, params_str, Duration::from_secs(5));
            if let Ok(guard) = rt_cb.lock() {
                if let Some(ref runtime) = *guard {
                    match res {
                        Ok(json_str) => {
                            let val =
                                serde_json::from_str(&json_str).unwrap_or(json!({ "ok": true }));
                            let _ = runtime.reply_ok(req.id, val);
                        }
                        Err((code, msg)) => {
                            let _ = runtime.reply_err(req.id, code, msg, None);
                        }
                    }
                }
            }
        }),
    ) else {
        append_early_hook_log("HookRuntime::connect failed");
        return;
    };
    append_early_hook_log("HookRuntime::connect succeeded");

    let _ = rt.notify(
        "session.ready",
        json!({
            "engineId": "rm-rgss",
            "engineVersion": variant.label(),
            "gameTitle": "RPG Maker RGSS",
            "capabilities": [
                capability::CURRENCY,
                capability::INVENTORY_ITEMS,
                capability::INVENTORY_WEAPONS,
                capability::INVENTORY_ARMORS,
                capability::ACTORS_LIST,
                capability::ACTORS_SKILLS,
                capability::ACTORS_STATES,
                capability::ACTORS_EQUIP,
                capability::SWITCHES,
                capability::VARIABLES,
                capability::SELF_SWITCHES,
                capability::LOCKS,
                capability::BATTLE_GOD_MODE,
                capability::BATTLE_INSTANT_WIN,
                capability::BATTLE_NO_ENCOUNTER,
                capability::BATTLE_ENEMIES,
                capability::WORLD_NOCLIP,
                capability::WORLD_SPEED,
                capability::WORLD_MOVE_SPEED,
                capability::WORLD_TELEPORT,
                capability::SCENE_CONTROL,
                capability::SAVE_BACKUP,
                capability::DEBUG_EVENTS,
                capability::DATA_INSPECTOR,
                capability::COMMON_EVENTS,
                capability::TRANSLATION
            ]
        }),
    );

    *rt_slot.lock().unwrap() = Some(rt);
}

#[no_mangle]
pub unsafe extern "system" fn DllMain(
    hinst: *mut c_void,
    reason: u32,
    _reserved: *mut c_void,
) -> i32 {
    if reason == 1 {
        DisableThreadLibraryCalls(hinst as HMODULE);
        SELF_MODULE.store(hinst as usize, Ordering::Release);

        // Synchronous early IAT hook on Game.exe BEFORE ResumeThread so Game.ini title is decoded as CP932
        let pid = std::process::id();
        if let Ok(cfg_json) = read_boot_config(pid) {
            if let Ok(cfg) = serde_json::from_str::<BootConfig>(&cfg_json) {
                if cfg.jp_locale {
                    jp_locale::install_early_exe_iat_hooks();
                    append_early_hook_log("DllMain attach: early IAT installed");
                }
            }
        }

        let h = CreateThread(std::ptr::null(), 0, bootstrap_worker_proc, std::ptr::null_mut(), 0, std::ptr::null_mut());
        if !h.is_null() {
            CloseHandle(h);
        }
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;
    use rgss_api::RgssVariant;

    #[test]
    fn main_thread_queue_dispatches_and_cleans_up_timeouts() {
        let q = Arc::new(MainThreadQueue::new());

        let err = q
            .dispatch_and_wait("session.ping".into(), "{}".into(), Duration::from_millis(40))
            .unwrap_err();
        assert_eq!(err.0, -32005);
        assert!(q.try_pop_task().is_none());

        let q2 = Arc::clone(&q);
        let handle = std::thread::spawn(move || {
            q2.dispatch_and_wait("state.overview".into(), "{}".into(), Duration::from_secs(2))
        });
        std::thread::sleep(Duration::from_millis(30));
        let popped = q.try_pop_task().expect("task should be queued");
        assert_eq!(popped.method, "state.overview");
        assert!(q.complete_task(popped.task_id, Ok("{\"currency\":999}".to_string())));

        let out = handle.join().unwrap().unwrap();
        assert_eq!(out, "{\"currency\":999}");
    }

    #[test]
    fn ruby_bridge_handles_xp_vx_vxace_variants() {
        let xp = ruby_bridge::build_bootstrap_script(RgssVariant::Xp, "C:\\okm_hook_rgss.dll");
        assert!(xp.contains("$game_party.actors"));
        assert!(xp.contains("$scene.battle_end"));
        assert!(xp.contains("alias_method :okm_orig_update, :update"));
        assert!(xp.contains("okm_rgss_reply_win32"));

        let vxace = ruby_bridge::build_bootstrap_script(RgssVariant::VxAce, "C:\\okm_hook_rgss.dll");
        assert!(vxace.contains("$game_party.members"));
        assert!(vxace.contains("BattleManager.battle_end"));
        assert!(vxace.contains("parse_json"));
        assert!(vxace.contains("dispatch_hex"));
        assert!(vxace.contains("force_encoding('UTF-8')"));
        assert!(vxace.contains("rescue Exception => err"));
        assert!(vxace.contains("Window_Base"));
        assert!(vxace.contains("okm_orig_draw_text_ex"));
        assert!(vxace.contains("pack('U')"));
        assert!(vxace.contains("resolve_cjk_font"));
        assert!(vxace.contains("0x5FAE"));
        assert!(vxace.contains("ensure_bitmap_cjk_font"));
        assert!(vxace.contains("okm_orig_text_size"));
        assert!(vxace.contains("single_junk_char?"));
        assert!(vxace.contains("@in_draw_text_ex).to_i <= 0"));
        assert!(vxace.contains("okm_rgss_set_title_win32"));
        assert!(vxace.contains("okm_rgss_set_title_pair_win32"));
        assert!(vxace.contains("okm_rgss_get_title_win32"));
        assert!(vxace.contains("@title_sync_tick"));
        assert!(vxace.contains("sync_window_title"));
        assert!(vxace.contains("okm_orig_wait_for_one_character"));
        assert!(vxace.contains("okm_orig_msg_wait"));
        assert!(vxace.contains("okm_orig_input_pause"));
        assert!(vxace.contains("okm_orig_gm_clear"));
        assert!(vxace.contains("redraw_message_window"));
        assert!(vxace.contains("resolve_message_translation"));
        assert!(vxace.contains("@in_instant_redraw"));
        assert!(vxace.contains("draw_face"));
        assert!(vxace.contains("new_line_x"));
        assert!(vxace.contains("@choice_window"));
    }

    #[test]
    fn jp_locale_preserves_cjk_font_faces() {
        let to_face = |bytes: &[u8]| -> [u8; 32] {
            let mut arr = [0u8; 32];
            let n = bytes.len().min(31);
            arr[..n].copy_from_slice(&bytes[..n]);
            arr
        };
        assert!(jp_locale::is_cjk_font_face(&to_face(b"Microsoft YaHei")));
        assert!(jp_locale::is_cjk_font_face(&to_face(b"SimHei")));
        assert!(jp_locale::is_cjk_font_face(&to_face("微软雅黑".as_bytes())));
        assert!(jp_locale::is_cjk_font_face(&to_face(&[
            0xCE, 0xA2, 0xC8, 0xED, 0xD1, 0xC5, 0xBA, 0xDA
        ])));
        assert!(!jp_locale::is_cjk_font_face(&to_face(b"VL Gothic")));
        assert!(!jp_locale::is_cjk_font_face(&to_face(b"MS PGothic")));
    }

    #[test]
    fn protected_title_preserves_fps_suffix() {
        let pt = ProtectedTitle {
            orig: "国の為に王様".to_string(),
            translated: "为了国家而与国王".to_string(),
            translated_w: to_wide_null("为了国家而与国王"),
        };
        assert_eq!(
            resolve_protected_title_text(&pt, "国の為に王様 - 60 FPS"),
            "为了国家而与国王 - 60 FPS"
        );
        assert_eq!(
            resolve_protected_title_text(&pt, "国の為に王様"),
            "为了国家而与国王"
        );
    }

    #[test]
    fn ruby_bridge_renders_set_item_count_for_all_variants() {
        for variant in [
            RgssVariant::Xp,
            RgssVariant::Vx,
            RgssVariant::VxAce,
            RgssVariant::MkxpZ,
        ] {
            let script = ruby_bridge::build_bootstrap_script(variant, "C:\\okm_hook_rgss.dll");
            assert!(script.contains("def self.set_item_count"));
            assert!(script.contains("item_container"));
            assert!(script.contains("fallbackUsed"));
            assert!(script.contains("@trans_staged"));
            assert!(script.contains("staged transaction not initialized"));
            assert!(script.contains("staged txId mismatch"));
        }
    }
}
