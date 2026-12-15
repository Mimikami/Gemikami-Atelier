#![allow(non_snake_case)]

use serde::Deserialize;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::HMODULE;
use windows_sys::Win32::System::LibraryLoader::{
    DisableThreadLibraryCalls, GetModuleFileNameW, GetProcAddress, LoadLibraryW,
};
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProxyManifestLite {
    hook_dll_path: String,
}

struct SendModule(HMODULE);
unsafe impl Send for SendModule {}
unsafe impl Sync for SendModule {}

static REAL_VERSION: OnceLock<SendModule> = OnceLock::new();

#[no_mangle]
pub extern "C" fn okm_proxy_marker() -> u32 {
    0x4F4B_4D50 // "OKMP"
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn real_version_dll() -> HMODULE {
    REAL_VERSION
        .get_or_init(|| unsafe {
            let mut buf = [0u16; 260];
            let len = GetSystemDirectoryW(buf.as_mut_ptr(), buf.len() as u32) as usize;
            let sys_dir = if len > 0 && len < buf.len() {
                String::from_utf16_lossy(&buf[..len])
            } else {
                r"C:\Windows\System32".to_string()
            };
            let path = format!("{sys_dir}\\version.dll");
            let wide = to_wide_null(&path);
            SendModule(LoadLibraryW(wide.as_ptr()))
        })
        .0
}

unsafe fn resolve_proc(name: &[u8]) -> Option<*const c_void> {
    let module = real_version_dll();
    if module.is_null() {
        return None;
    }
    GetProcAddress(module, name.as_ptr()).map(|f| f as *const c_void)
}

fn current_exe_dir() -> Option<PathBuf> {
    unsafe {
        let mut buf = [0u16; 1024];
        let len = GetModuleFileNameW(std::ptr::null_mut(), buf.as_mut_ptr(), buf.len() as u32)
            as usize;
        if len == 0 || len >= buf.len() {
            return None;
        }
        let path = PathBuf::from(String::from_utf16_lossy(&buf[..len]));
        path.parent().map(|p| p.to_path_buf())
    }
}

fn load_configured_hook() {
    let Some(dir) = current_exe_dir() else {
        return;
    };
    let manifest_path = dir.join(".okm-proxy.json");
    let Ok(raw) = std::fs::read_to_string(manifest_path) else {
        return;
    };
    let Ok(manifest) = serde_json::from_str::<ProxyManifestLite>(&raw) else {
        return;
    };
    let wide = to_wide_null(&manifest.hook_dll_path);
    unsafe {
        let _ = LoadLibraryW(wide.as_ptr());
    }
}

#[no_mangle]
pub unsafe extern "system" fn DllMain(
    hinst: *mut c_void,
    reason: u32,
    _reserved: *mut c_void,
) -> i32 {
    if reason == 1 {
        DisableThreadLibraryCalls(hinst as HMODULE);
        std::thread::spawn(|| {
            load_configured_hook();
        });
    }
    1
}

// Forwarded version.dll exports
#[no_mangle]
pub unsafe extern "system" fn GetFileVersionInfoA(
    a: *const u8,
    b: u32,
    c: u32,
    d: *mut c_void,
) -> i32 {
    if let Some(p) = resolve_proc(b"GetFileVersionInfoA\0") {
        let f: unsafe extern "system" fn(*const u8, u32, u32, *mut c_void) -> i32 =
            std::mem::transmute(p);
        return f(a, b, c, d);
    }
    0
}

#[no_mangle]
pub unsafe extern "system" fn GetFileVersionInfoW(
    a: *const u16,
    b: u32,
    c: u32,
    d: *mut c_void,
) -> i32 {
    if let Some(p) = resolve_proc(b"GetFileVersionInfoW\0") {
        let f: unsafe extern "system" fn(*const u16, u32, u32, *mut c_void) -> i32 =
            std::mem::transmute(p);
        return f(a, b, c, d);
    }
    0
}

#[no_mangle]
pub unsafe extern "system" fn GetFileVersionInfoSizeA(a: *const u8, b: *mut u32) -> u32 {
    if let Some(p) = resolve_proc(b"GetFileVersionInfoSizeA\0") {
        let f: unsafe extern "system" fn(*const u8, *mut u32) -> u32 = std::mem::transmute(p);
        return f(a, b);
    }
    0
}

#[no_mangle]
pub unsafe extern "system" fn GetFileVersionInfoSizeW(a: *const u16, b: *mut u32) -> u32 {
    if let Some(p) = resolve_proc(b"GetFileVersionInfoSizeW\0") {
        let f: unsafe extern "system" fn(*const u16, *mut u32) -> u32 = std::mem::transmute(p);
        return f(a, b);
    }
    0
}

#[no_mangle]
pub unsafe extern "system" fn GetFileVersionInfoExA(
    a: u32,
    b: *const u8,
    c: u32,
    d: u32,
    e: *mut c_void,
) -> i32 {
    if let Some(p) = resolve_proc(b"GetFileVersionInfoExA\0") {
        let f: unsafe extern "system" fn(u32, *const u8, u32, u32, *mut c_void) -> i32 =
            std::mem::transmute(p);
        return f(a, b, c, d, e);
    }
    0
}

#[no_mangle]
pub unsafe extern "system" fn GetFileVersionInfoExW(
    a: u32,
    b: *const u16,
    c: u32,
    d: u32,
    e: *mut c_void,
) -> i32 {
    if let Some(p) = resolve_proc(b"GetFileVersionInfoExW\0") {
        let f: unsafe extern "system" fn(u32, *const u16, u32, u32, *mut c_void) -> i32 =
            std::mem::transmute(p);
        return f(a, b, c, d, e);
    }
    0
}

#[no_mangle]
pub unsafe extern "system" fn GetFileVersionInfoSizeExA(
    a: u32,
    b: *const u8,
    c: *mut u32,
) -> u32 {
    if let Some(p) = resolve_proc(b"GetFileVersionInfoSizeExA\0") {
        let f: unsafe extern "system" fn(u32, *const u8, *mut u32) -> u32 =
            std::mem::transmute(p);
        return f(a, b, c);
    }
    0
}

#[no_mangle]
pub unsafe extern "system" fn GetFileVersionInfoSizeExW(
    a: u32,
    b: *const u16,
    c: *mut u32,
) -> u32 {
    if let Some(p) = resolve_proc(b"GetFileVersionInfoSizeExW\0") {
        let f: unsafe extern "system" fn(u32, *const u16, *mut u32) -> u32 =
            std::mem::transmute(p);
        return f(a, b, c);
    }
    0
}

#[no_mangle]
pub unsafe extern "system" fn VerQueryValueA(
    a: *const c_void,
    b: *const u8,
    c: *mut *mut c_void,
    d: *mut u32,
) -> i32 {
    if let Some(p) = resolve_proc(b"VerQueryValueA\0") {
        let f: unsafe extern "system" fn(*const c_void, *const u8, *mut *mut c_void, *mut u32) -> i32 =
            std::mem::transmute(p);
        return f(a, b, c, d);
    }
    0
}

#[no_mangle]
pub unsafe extern "system" fn VerQueryValueW(
    a: *const c_void,
    b: *const u16,
    c: *mut *mut c_void,
    d: *mut u32,
) -> i32 {
    if let Some(p) = resolve_proc(b"VerQueryValueW\0") {
        let f: unsafe extern "system" fn(*const c_void, *const u16, *mut *mut c_void, *mut u32) -> i32 =
            std::mem::transmute(p);
        return f(a, b, c, d);
    }
    0
}

#[no_mangle]
pub unsafe extern "system" fn VerLanguageNameA(a: u32, b: *mut u8, c: u32) -> u32 {
    if let Some(p) = resolve_proc(b"VerLanguageNameA\0") {
        let f: unsafe extern "system" fn(u32, *mut u8, u32) -> u32 = std::mem::transmute(p);
        return f(a, b, c);
    }
    0
}

#[no_mangle]
pub unsafe extern "system" fn VerLanguageNameW(a: u32, b: *mut u16, c: u32) -> u32 {
    if let Some(p) = resolve_proc(b"VerLanguageNameW\0") {
        let f: unsafe extern "system" fn(u32, *mut u16, u32) -> u32 = std::mem::transmute(p);
        return f(a, b, c);
    }
    0
}

#[no_mangle]
pub unsafe extern "system" fn GetFileVersionInfoByHandle(
    a: u32,
    b: *mut c_void,
    c: *mut *mut c_void,
    d: *mut u32,
) -> i32 {
    if let Some(p) = resolve_proc(b"GetFileVersionInfoByHandle\0") {
        let f: unsafe extern "system" fn(u32, *mut c_void, *mut *mut c_void, *mut u32) -> i32 =
            std::mem::transmute(p);
        return f(a, b, c, d);
    }
    0
}

#[no_mangle]
pub unsafe extern "system" fn VerFindFileA(
    a: u32,
    b: *const u8,
    c: *const u8,
    d: *const u8,
    e: *mut u8,
    f: *mut u32,
    g: *mut u8,
    h: *mut u32,
) -> u32 {
    if let Some(p) = resolve_proc(b"VerFindFileA\0") {
        let func: unsafe extern "system" fn(
            u32,
            *const u8,
            *const u8,
            *const u8,
            *mut u8,
            *mut u32,
            *mut u8,
            *mut u32,
        ) -> u32 = std::mem::transmute(p);
        return func(a, b, c, d, e, f, g, h);
    }
    0
}

#[no_mangle]
pub unsafe extern "system" fn VerFindFileW(
    a: u32,
    b: *const u16,
    c: *const u16,
    d: *const u16,
    e: *mut u16,
    f: *mut u32,
    g: *mut u16,
    h: *mut u32,
) -> u32 {
    if let Some(p) = resolve_proc(b"VerFindFileW\0") {
        let func: unsafe extern "system" fn(
            u32,
            *const u16,
            *const u16,
            *const u16,
            *mut u16,
            *mut u32,
            *mut u16,
            *mut u32,
        ) -> u32 = std::mem::transmute(p);
        return func(a, b, c, d, e, f, g, h);
    }
    0
}

#[no_mangle]
pub unsafe extern "system" fn VerInstallFileA(
    a: u32,
    b: *const u8,
    c: *const u8,
    d: *const u8,
    e: *const u8,
    f: *const u8,
    g: *mut u8,
    h: *mut u32,
) -> u32 {
    if let Some(p) = resolve_proc(b"VerInstallFileA\0") {
        let func: unsafe extern "system" fn(
            u32,
            *const u8,
            *const u8,
            *const u8,
            *const u8,
            *const u8,
            *mut u8,
            *mut u32,
        ) -> u32 = std::mem::transmute(p);
        return func(a, b, c, d, e, f, g, h);
    }
    0
}

#[no_mangle]
pub unsafe extern "system" fn VerInstallFileW(
    a: u32,
    b: *const u16,
    c: *const u16,
    d: *const u16,
    e: *const u16,
    f: *const u16,
    g: *mut u16,
    h: *mut u32,
) -> u32 {
    if let Some(p) = resolve_proc(b"VerInstallFileW\0") {
        let func: unsafe extern "system" fn(
            u32,
            *const u16,
            *const u16,
            *const u16,
            *const u16,
            *const u16,
            *mut u16,
            *mut u32,
        ) -> u32 = std::mem::transmute(p);
        return func(a, b, c, d, e, f, g, h);
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_wide_null_encodes_utf16_with_nul() {
        let wide = to_wide_null("C:\\Games\\藍華\\version.dll");
        assert_eq!(wide.last().copied(), Some(0));
        let decoded = String::from_utf16_lossy(&wide[..wide.len() - 1]);
        assert_eq!(decoded, "C:\\Games\\藍華\\version.dll");
    }

    #[test]
    fn proxy_manifest_lite_parses_camel_case() {
        let parsed: ProxyManifestLite =
            serde_json::from_str(r#"{"hookDllPath":"C:\\hooks\\okm_mvmz_hook.dll"}"#).unwrap();
        assert_eq!(parsed.hook_dll_path, "C:\\hooks\\okm_mvmz_hook.dll");
        assert!(serde_json::from_str::<ProxyManifestLite>("{}").is_err());
    }

    #[test]
    fn okm_proxy_marker_returns_expected_magic() {
        assert_eq!(okm_proxy_marker(), 0x4F4B_4D50);
    }
}
