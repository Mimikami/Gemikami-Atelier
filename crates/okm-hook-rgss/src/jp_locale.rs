use crate::rgss_api::patch_iat_in_module;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, LoadLibraryW};

const CP_ACP_VAL: u32 = 0;
const CP_OEMCP_VAL: u32 = 1;
const CP_THREAD_ACP_VAL: u32 = 3;
const CP_932: u32 = 932;
const LCID_JA_JP: u32 = 0x0411;

static EARLY_INSTALLED: AtomicBool = AtomicBool::new(false);
static MINHOOK_INSTALLED: AtomicBool = AtomicBool::new(false);

static mut MH_ORIG_MB_TO_WC: *const c_void = std::ptr::null();
static mut MH_ORIG_WC_TO_MB: *const c_void = std::ptr::null();
static mut MH_ORIG_CREATE_FONT_A: *const c_void = std::ptr::null();
static mut MH_ORIG_CREATE_WND_A: *const c_void = std::ptr::null();
static mut MH_ORIG_SET_WND_TEXT_A: *const c_void = std::ptr::null();
static mut IAT_ORIG_GET_PRIV_PROF_W: *const c_void = std::ptr::null();

thread_local! {
    static IN_JP_HOOK: Cell<bool> = const { Cell::new(false) };
}

extern "system" {
    fn MultiByteToWideChar(
        code_page: u32,
        flags: u32,
        mb: *const u8,
        cb_mb: i32,
        wc: *mut u16,
        cch_wc: i32,
    ) -> i32;
    fn WideCharToMultiByte(
        code_page: u32,
        flags: u32,
        wc: *const u16,
        cch_wc: i32,
        mb: *mut u8,
        cb_mb: i32,
        def_char: *const u8,
        used_def: *mut i32,
    ) -> i32;
    fn CreateWindowExW(
        ex_style: u32,
        class_name: *const u16,
        window_name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        parent: *mut c_void,
        menu: *mut c_void,
        instance: *mut c_void,
        param: *mut c_void,
    ) -> *mut c_void;
    fn SetWindowTextW(hwnd: *mut c_void, text: *const u16) -> i32;
    fn GetPrivateProfileStringW(
        app_name: *const u16,
        key_name: *const u16,
        default_val: *const u16,
        returned: *mut u16,
        size: u32,
        file_name: *const u16,
    ) -> u32;
    pub fn MH_Initialize() -> c_int;
    pub fn MH_CreateHookApi(
        module_name: *const u16,
        proc_name: *const c_char,
        detour: *const c_void,
        orig: *mut *const c_void,
    ) -> c_int;
    pub fn MH_EnableHook(target: *const c_void) -> c_int;
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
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

unsafe fn cp932_cstr_to_wide(p: *const u8) -> Vec<u16> {
    if p.is_null() {
        return Vec::new();
    }
    let len = CStr::from_ptr(p as *const c_char).to_bytes().len();
    if len == 0 {
        return vec![0];
    }
    let mb_fn: unsafe extern "system" fn(u32, u32, *const u8, i32, *mut u16, i32) -> i32 =
        if !MH_ORIG_MB_TO_WC.is_null() {
            std::mem::transmute(MH_ORIG_MB_TO_WC)
        } else {
            MultiByteToWideChar
        };
    let need = mb_fn(CP_932, 0, p, len as i32, std::ptr::null_mut(), 0);
    if need <= 0 {
        return vec![0];
    }
    let mut out = vec![0u16; need as usize + 1];
    mb_fn(CP_932, 0, p, len as i32, out.as_mut_ptr(), need);
    out[need as usize] = 0;
    out
}

unsafe fn cp932_bytes_to_string(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    let mb_fn: unsafe extern "system" fn(u32, u32, *const u8, i32, *mut u16, i32) -> i32 =
        if !MH_ORIG_MB_TO_WC.is_null() {
            std::mem::transmute(MH_ORIG_MB_TO_WC)
        } else {
            MultiByteToWideChar
        };
    let need = mb_fn(CP_932, 0, bytes.as_ptr(), bytes.len() as i32, std::ptr::null_mut(), 0);
    if need <= 0 {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let mut out = vec![0u16; need as usize];
    mb_fn(CP_932, 0, bytes.as_ptr(), bytes.len() as i32, out.as_mut_ptr(), need);
    String::from_utf16_lossy(&out)
}

unsafe extern "system" fn hook_get_acp() -> u32 {
    CP_932
}

unsafe extern "system" fn hook_get_oemcp() -> u32 {
    CP_932
}

unsafe extern "system" fn hook_get_lcid() -> u32 {
    LCID_JA_JP
}

unsafe extern "system" fn mh_hook_multi_byte_to_wide_char(
    cp: u32,
    flags: u32,
    mb: *const u8,
    cb_mb: i32,
    wc: *mut u16,
    cch_wc: i32,
) -> i32 {
    let eff = if cp == CP_ACP_VAL || cp == CP_OEMCP_VAL || cp == CP_THREAD_ACP_VAL {
        CP_932
    } else {
        cp
    };
    let f: unsafe extern "system" fn(u32, u32, *const u8, i32, *mut u16, i32) -> i32 =
        if !MH_ORIG_MB_TO_WC.is_null() {
            std::mem::transmute(MH_ORIG_MB_TO_WC)
        } else {
            MultiByteToWideChar
        };
    if IN_JP_HOOK.with(|c| c.get()) {
        return f(cp, flags, mb, cb_mb, wc, cch_wc);
    }
    IN_JP_HOOK.with(|c| c.set(true));
    let rc = f(eff, flags, mb, cb_mb, wc, cch_wc);
    IN_JP_HOOK.with(|c| c.set(false));
    rc
}

unsafe extern "system" fn mh_hook_wide_to_multi_byte(
    cp: u32,
    flags: u32,
    wc: *const u16,
    cch_wc: i32,
    mb: *mut u8,
    cb_mb: i32,
    def_char: *const u8,
    used_def: *mut i32,
) -> i32 {
    let eff = if cp == CP_ACP_VAL || cp == CP_OEMCP_VAL || cp == CP_THREAD_ACP_VAL {
        CP_932
    } else {
        cp
    };
    let f: unsafe extern "system" fn(
        u32,
        u32,
        *const u16,
        i32,
        *mut u8,
        i32,
        *const u8,
        *mut i32,
    ) -> i32 = if !MH_ORIG_WC_TO_MB.is_null() {
        std::mem::transmute(MH_ORIG_WC_TO_MB)
    } else {
        WideCharToMultiByte
    };
    if IN_JP_HOOK.with(|c| c.get()) {
        return f(cp, flags, wc, cch_wc, mb, cb_mb, def_char, used_def);
    }
    IN_JP_HOOK.with(|c| c.set(true));
    let rc = f(eff, flags, wc, cch_wc, mb, cb_mb, def_char, used_def);
    IN_JP_HOOK.with(|c| c.set(false));
    rc
}

#[repr(C)]
#[derive(Clone, Copy)]
struct LogFontA {
    lf_height: i32,
    lf_width: i32,
    lf_escapement: i32,
    lf_orientation: i32,
    lf_weight: i32,
    lf_italic: u8,
    lf_underline: u8,
    lf_strike_out: u8,
    lf_char_set: u8,
    lf_out_precision: u8,
    lf_clip_precision: u8,
    lf_quality: u8,
    lf_pitch_and_family: u8,
    lf_face_name: [u8; 32],
}

pub(crate) fn is_cjk_font_face(face_name: &[u8; 32]) -> bool {
    let end = face_name
        .iter()
        .position(|&b| b == 0)
        .unwrap_or(face_name.len());
    let raw = &face_name[..end];
    if raw.is_empty() {
        return false;
    }
    let lower: Vec<u8> = raw.iter().map(|b| b.to_ascii_lowercase()).collect();
    const ASCII_CJK: &[&[u8]] = &[
        b"microsoft yahei",
        b"yahei",
        b"simhei",
        b"simsun",
        b"nsimsun",
        b"dengxian",
        b"kaiti",
        b"fangsong",
        b"noto sans sc",
        b"source han sans",
    ];
    if ASCII_CJK
        .iter()
        .any(|pat| lower.windows(pat.len()).any(|w| w == *pat))
    {
        return true;
    }
    const RAW_CJK: &[&[u8]] = &[
        &[0xCE, 0xA2, 0xC8, 0xED, 0xD1, 0xC5, 0xBA, 0xDA],
        "微软雅黑".as_bytes(),
        &[0xBA, 0xDA, 0xCC, 0xE5],
        "黑体".as_bytes(),
        &[0xCB, 0xCE, 0xCC, 0xE5],
        "宋体".as_bytes(),
        &[0xB5, 0xC8, 0xCF, 0xDF],
        "等线".as_bytes(),
    ];
    RAW_CJK
        .iter()
        .any(|pat| raw.windows(pat.len()).any(|w| w == *pat))
}

unsafe extern "system" fn mh_hook_create_font_indirect_a(lplf: *const LogFontA) -> *mut c_void {
    if MH_ORIG_CREATE_FONT_A.is_null() {
        return std::ptr::null_mut();
    }
    let f: unsafe extern "system" fn(*const LogFontA) -> *mut c_void =
        std::mem::transmute(MH_ORIG_CREATE_FONT_A);
    if lplf.is_null() {
        return f(lplf);
    }
    let mut copy = *lplf;
    if is_cjk_font_face(&copy.lf_face_name) {
        if copy.lf_char_set == 128 || copy.lf_char_set == 0 {
            copy.lf_char_set = 134;
        }
    } else if copy.lf_char_set == 0 || copy.lf_char_set == 1 || copy.lf_char_set == 134 {
        copy.lf_char_set = 128;
    }
    f(&copy)
}

unsafe extern "system" fn mh_hook_create_window_ex_a(
    ex_style: u32,
    class_name: *const u8,
    window_name: *const u8,
    style: u32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    parent: *mut c_void,
    menu: *mut c_void,
    instance: *mut c_void,
    param: *mut c_void,
) -> *mut c_void {
    if !class_name.is_null() && !window_name.is_null() && (class_name as usize) > 0xFFFF {
        let cls_w = cp932_cstr_to_wide(class_name);
        let wnd_w = cp932_cstr_to_wide(window_name);
        return CreateWindowExW(
            ex_style,
            cls_w.as_ptr(),
            wnd_w.as_ptr(),
            style,
            x,
            y,
            w,
            h,
            parent,
            menu,
            instance,
            param,
        );
    }
    if !MH_ORIG_CREATE_WND_A.is_null() {
        let f: unsafe extern "system" fn(
            u32,
            *const u8,
            *const u8,
            u32,
            i32,
            i32,
            i32,
            i32,
            *mut c_void,
            *mut c_void,
            *mut c_void,
            *mut c_void,
        ) -> *mut c_void = std::mem::transmute(MH_ORIG_CREATE_WND_A);
        return f(ex_style, class_name, window_name, style, x, y, w, h, parent, menu, instance, param);
    }
    std::ptr::null_mut()
}

unsafe extern "system" fn mh_hook_set_window_text_a(hwnd: *mut c_void, text: *const u8) -> i32 {
    if !text.is_null() {
        let w = cp932_cstr_to_wide(text);
        let len = w.iter().position(|&c| c == 0).unwrap_or(w.len());
        let incoming = String::from_utf16_lossy(&w[..len]);
        if let Some(rc) = crate::apply_protected_title_for_hwnd(hwnd, &incoming) {
            return rc;
        }
        return SetWindowTextW(hwnd, w.as_ptr());
    }
    if let Some(rc) = crate::apply_protected_title_for_hwnd(hwnd, "") {
        return rc;
    }
    if !MH_ORIG_SET_WND_TEXT_A.is_null() {
        let f: unsafe extern "system" fn(*mut c_void, *const u8) -> i32 =
            std::mem::transmute(MH_ORIG_SET_WND_TEXT_A);
        return f(hwnd, text);
    }
    0
}

unsafe extern "system" fn iat_hook_get_private_profile_string_w(
    app_name: *const u16,
    key_name: *const u16,
    default_val: *const u16,
    returned: *mut u16,
    size: u32,
    file_name: *const u16,
) -> u32 {
    let orig_fn: unsafe extern "system" fn(
        *const u16,
        *const u16,
        *const u16,
        *mut u16,
        u32,
        *const u16,
    ) -> u32 = if !IAT_ORIG_GET_PRIV_PROF_W.is_null() {
        std::mem::transmute(IAT_ORIG_GET_PRIV_PROF_W)
    } else {
        GetPrivateProfileStringW
    };

    if IN_JP_HOOK.with(|c| c.get())
        || app_name.is_null()
        || key_name.is_null()
        || returned.is_null()
        || size == 0
        || file_name.is_null()
    {
        return orig_fn(app_name, key_name, default_val, returned, size, file_name);
    }

    IN_JP_HOOK.with(|c| c.set(true));
    let file_str = wide_ptr_to_string(file_name);
    let p = Path::new(&file_str);
    let mut found_val: Option<String> = None;
    if p.is_file() {
        if let Ok(meta) = fs::metadata(p) {
            if meta.len() > 0 && meta.len() <= 1024 * 1024 {
                if let Ok(bytes) = fs::read(p) {
                    // Skip UTF-16 BOM files (handled natively by GetPrivateProfileStringW)
                    let is_utf16 = bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]);
                    if !is_utf16 {
                        let text = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
                            String::from_utf8_lossy(&bytes[3..]).into_owned()
                        } else {
                            cp932_bytes_to_string(&bytes)
                        };
                        let target_sec = wide_ptr_to_string(app_name).trim().to_ascii_lowercase();
                        let target_key = wide_ptr_to_string(key_name).trim().to_ascii_lowercase();
                        let mut cur_sec = String::new();
                        for raw_line in text.lines() {
                            let line = raw_line.trim();
                            if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
                                continue;
                            }
                            if line.starts_with('[') && line.ends_with(']') {
                                cur_sec = line[1..line.len() - 1].trim().to_ascii_lowercase();
                                continue;
                            }
                            if cur_sec == target_sec {
                                if let Some((k, v)) = line.split_once('=') {
                                    if k.trim().to_ascii_lowercase() == target_key {
                                        let mut val = v.trim();
                                        if val.len() >= 2 && val.starts_with('"') && val.ends_with('"') {
                                            val = &val[1..val.len() - 1];
                                        }
                                        found_val = Some(val.to_string());
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    IN_JP_HOOK.with(|c| c.set(false));

    if let Some(val_str) = found_val {
        let utf16: Vec<u16> = val_str.encode_utf16().collect();
        let max_copy = (size as usize).saturating_sub(1);
        let n = utf16.len().min(max_copy);
        std::ptr::copy_nonoverlapping(utf16.as_ptr(), returned, n);
        *returned.add(n) = 0;
        return n as u32;
    }

    orig_fn(app_name, key_name, default_val, returned, size, file_name)
}

/// Synchronous, loader-lock-safe IAT patching on the main .exe BEFORE OEP resumes.
/// Only patches pure-constant locale getters and `GetPrivateProfileStringW` (not MinHooked later).
pub unsafe fn install_early_exe_iat_hooks() {
    if EARLY_INSTALLED.swap(true, Ordering::AcqRel) {
        return;
    }
    let exe_mod = GetModuleHandleW(std::ptr::null());
    if exe_mod.is_null() {
        return;
    }
    let mut dummy: *const c_void = std::ptr::null();
    patch_iat_in_module(exe_mod, "GetACP", hook_get_acp as *const c_void, &raw mut dummy);
    patch_iat_in_module(exe_mod, "GetOEMCP", hook_get_oemcp as *const c_void, &raw mut dummy);
    patch_iat_in_module(exe_mod, "GetUserDefaultLCID", hook_get_lcid as *const c_void, &raw mut dummy);
    patch_iat_in_module(exe_mod, "GetSystemDefaultLCID", hook_get_lcid as *const c_void, &raw mut dummy);
    patch_iat_in_module(exe_mod, "GetThreadLocale", hook_get_lcid as *const c_void, &raw mut dummy);
    patch_iat_in_module(
        exe_mod,
        "GetPrivateProfileStringW",
        iat_hook_get_private_profile_string_w as *const c_void,
        &raw mut IAT_ORIG_GET_PRIV_PROF_W,
    );
}

unsafe fn mh_hook_api(
    m1: &str,
    m2: Option<&str>,
    name: &[u8],
    detour: *const c_void,
    orig: *mut *const c_void,
) -> c_int {
    let w1 = to_wide_null(m1);
    let mut rc = MH_CreateHookApi(w1.as_ptr(), name.as_ptr() as *const c_char, detour, orig);
    if rc != 0 {
        if let Some(m2_name) = m2 {
            let w2 = to_wide_null(m2_name);
            rc = MH_CreateHookApi(w2.as_ptr(), name.as_ptr() as *const c_char, detour, orig);
        }
    }
    rc
}

/// Full MinHook JP locale hooks (safe to call from background worker thread).
/// Never walks packed `RGSS*.dll` IATs and never double-hooks `GetPrivateProfileStringW`.
pub unsafe fn install_minhook_jp_locale() -> String {
    if MINHOOK_INSTALLED.swap(true, Ordering::AcqRel) {
        return "already_installed".to_string();
    }
    let init = MH_Initialize();
    if init != 0 && init != 1 {
        return format!("MH_Initialize failed rc={init}");
    }
    let gdi = to_wide_null("gdi32.dll");
    if GetModuleHandleW(gdi.as_ptr()).is_null() {
        LoadLibraryW(gdi.as_ptr());
    }
    let user = to_wide_null("user32.dll");
    if GetModuleHandleW(user.as_ptr()).is_null() {
        LoadLibraryW(user.as_ptr());
    }

    let mut dummy: *const c_void = std::ptr::null();
    let r_acp = mh_hook_api("kernelbase", Some("kernel32"), b"GetACP\0", hook_get_acp as *const c_void, &raw mut dummy);
    let r_oem = mh_hook_api("kernelbase", Some("kernel32"), b"GetOEMCP\0", hook_get_oemcp as *const c_void, &raw mut dummy);
    let r_ulcid = mh_hook_api("kernelbase", Some("kernel32"), b"GetUserDefaultLCID\0", hook_get_lcid as *const c_void, &raw mut dummy);
    let r_slcid = mh_hook_api("kernelbase", Some("kernel32"), b"GetSystemDefaultLCID\0", hook_get_lcid as *const c_void, &raw mut dummy);
    let r_tloc = mh_hook_api("kernelbase", Some("kernel32"), b"GetThreadLocale\0", hook_get_lcid as *const c_void, &raw mut dummy);
    let r_mb = mh_hook_api("kernelbase", Some("kernel32"), b"MultiByteToWideChar\0", mh_hook_multi_byte_to_wide_char as *const c_void, &raw mut MH_ORIG_MB_TO_WC);
    let r_wc = mh_hook_api("kernelbase", Some("kernel32"), b"WideCharToMultiByte\0", mh_hook_wide_to_multi_byte as *const c_void, &raw mut MH_ORIG_WC_TO_MB);
    let r_font = mh_hook_api("gdi32", None, b"CreateFontIndirectA\0", mh_hook_create_font_indirect_a as *const c_void, &raw mut MH_ORIG_CREATE_FONT_A);
    let r_cwnd = mh_hook_api("user32", None, b"CreateWindowExA\0", mh_hook_create_window_ex_a as *const c_void, &raw mut MH_ORIG_CREATE_WND_A);
    let r_swnd = mh_hook_api("user32", None, b"SetWindowTextA\0", mh_hook_set_window_text_a as *const c_void, &raw mut MH_ORIG_SET_WND_TEXT_A);

    let r_en = MH_EnableHook(std::ptr::null());
    format!(
        "init={init} acp={r_acp} oem={r_oem} ulcid={r_ulcid} slcid={r_slcid} tloc={r_tloc} mb={r_mb} wc={r_wc} font={r_font} cwnd={r_cwnd} swnd={r_swnd} en={r_en}"
    )
}
