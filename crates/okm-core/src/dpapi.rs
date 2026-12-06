use crate::CoreError;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;

const DPAPI_PREFIX: &str = "dpapi:";

/// Encrypts a sensitive string using Windows DPAPI (`CryptProtectData`).
/// Empty strings remain empty. Non-Windows targets fall back to plaintext.
pub fn protect_string(plain: &str) -> Result<String, CoreError> {
    if plain.is_empty() {
        return Ok(String::new());
    }
    #[cfg(windows)]
    {
        let cipher = win32_dpapi_protect(plain.as_bytes())?;
        Ok(format!("{DPAPI_PREFIX}{}", BASE64_STANDARD.encode(cipher)))
    }
    #[cfg(not(windows))]
    {
        Ok(plain.to_string())
    }
}

/// Decrypts a string produced by `protect_string`.
/// Strings without the `dpapi:` prefix are returned as-is for backwards/manual compatibility.
pub fn unprotect_string(stored: &str) -> Result<String, CoreError> {
    if stored.is_empty() {
        return Ok(String::new());
    }
    if let Some(b64) = stored.strip_prefix(DPAPI_PREFIX) {
        #[cfg(windows)]
        {
            let cipher = BASE64_STANDARD
                .decode(b64.trim())
                .map_err(|e| CoreError::InvalidConfig(format!("invalid dpapi base64: {e}")))?;
            let plain = win32_dpapi_unprotect(&cipher)?;
            return String::from_utf8(plain)
                .map_err(|e| CoreError::InvalidConfig(format!("invalid utf8 from dpapi: {e}")));
        }
        #[cfg(not(windows))]
        {
            let _ = b64;
            return Err(CoreError::InvalidConfig(
                "DPAPI-encrypted keys can only be decrypted on Windows".into(),
            ));
        }
    }
    Ok(stored.to_string())
}

/// Masks an API key for safe display in UI and logs.
pub fn mask_api_key(plain: &str) -> String {
    let trimmed = plain.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 8 {
        return "****".to_string();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}****{tail}")
}

/// Redacts occurrences of a secret from error or diagnostic text.
pub fn redact_secret(text: &str, secret: &str) -> String {
    if secret.is_empty() {
        return text.to_string();
    }
    text.replace(secret, "[REDACTED]")
}

#[cfg(windows)]
mod win_impl {
    use super::CoreError;
    use std::ffi::c_void;
    use std::ptr;

    #[repr(C)]
    struct CryptIntegerBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            p_data_in: *const CryptIntegerBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const CryptIntegerBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *mut c_void,
            dw_flags: u32,
            p_data_out: *mut CryptIntegerBlob,
        ) -> i32;

        fn CryptUnprotectData(
            p_data_in: *const CryptIntegerBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const CryptIntegerBlob,
            pv_reserved: *mut c_void,
            p_prompt_struct: *mut c_void,
            dw_flags: u32,
            p_data_out: *mut CryptIntegerBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(h_mem: *mut c_void) -> *mut c_void;
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    pub(super) fn win32_dpapi_protect(plain: &[u8]) -> Result<Vec<u8>, CoreError> {
        let mut input = CryptIntegerBlob {
            cb_data: plain.len() as u32,
            pb_data: plain.as_ptr() as *mut u8,
        };
        let mut output = CryptIntegerBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptProtectData(
                &mut input,
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(CoreError::Io(std::io::Error::last_os_error()));
        }
        let slice = unsafe { std::slice::from_raw_parts(output.pb_data, output.cb_data as usize) };
        let result = slice.to_vec();
        unsafe {
            LocalFree(output.pb_data as *mut c_void);
        }
        Ok(result)
    }

    pub(super) fn win32_dpapi_unprotect(cipher: &[u8]) -> Result<Vec<u8>, CoreError> {
        let mut input = CryptIntegerBlob {
            cb_data: cipher.len() as u32,
            pb_data: cipher.as_ptr() as *mut u8,
        };
        let mut output = CryptIntegerBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };
        let ok = unsafe {
            CryptUnprotectData(
                &mut input,
                ptr::null_mut(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        if ok == 0 {
            return Err(CoreError::Io(std::io::Error::last_os_error()));
        }
        let slice = unsafe { std::slice::from_raw_parts(output.pb_data, output.cb_data as usize) };
        let result = slice.to_vec();
        unsafe {
            LocalFree(output.pb_data as *mut c_void);
        }
        Ok(result)
    }
}

#[cfg(windows)]
use win_impl::{win32_dpapi_protect, win32_dpapi_unprotect};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_roundtrip_and_passthrough() {
        assert_eq!(protect_string("").unwrap(), "");
        assert_eq!(unprotect_string("").unwrap(), "");
        assert_eq!(unprotect_string("sk-plain-123").unwrap(), "sk-plain-123");

        let secret = "sk-test-secret-key-987654321";
        let protected = protect_string(secret).unwrap();
        #[cfg(windows)]
        assert!(protected.starts_with(DPAPI_PREFIX));
        let restored = unprotect_string(&protected).unwrap();
        assert_eq!(restored, secret);
    }

    #[test]
    fn mask_and_redact() {
        assert_eq!(mask_api_key(""), "");
        assert_eq!(mask_api_key("short"), "****");
        assert_eq!(mask_api_key("12345678"), "****");
        assert_eq!(mask_api_key("sk-abcdefgh1234"), "sk-a****1234");
        assert_eq!(
            redact_secret("failed with key sk-secret-xyz in header", "sk-secret-xyz"),
            "failed with key [REDACTED] in header"
        );
    }
}
