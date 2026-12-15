use flate2::read::ZlibDecoder;
use std::fs;
use std::io::Read;
use std::path::Path;

pub(super) const MAX_ENTRY_BYTES: usize = 32 * 1024 * 1024;
pub(super) const MAX_TOTAL_ITEMS: usize = 80_000;

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn MultiByteToWideChar(
        code_page: u32,
        dw_flags: u32,
        lp_multi_byte_str: *const u8,
        cb_multi_byte: i32,
        lp_wide_char_str: *mut u16,
        cch_wide_char: i32,
    ) -> i32;
}

pub fn decode_bytes_smart(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return String::new();
    }
    if bytes.starts_with(&[0xFF, 0xFE]) && bytes.len() >= 2 {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    if bytes.starts_with(&[0xFE, 0xFF]) && bytes.len() >= 2 {
        let u16s: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|c| u16::from_be_bytes([c[0], c[1]]))
            .collect();
        return String::from_utf16_lossy(&u16s);
    }
    let trimmed_bom = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    if let Ok(s) = std::str::from_utf8(trimmed_bom) {
        return s.to_string();
    }
    #[cfg(windows)]
    {
        if let Ok(len) = i32::try_from(bytes.len()) {
            unsafe {
                let needed = MultiByteToWideChar(
                    932,
                    0,
                    bytes.as_ptr(),
                    len,
                    std::ptr::null_mut(),
                    0,
                );
                if needed > 0 {
                    let mut wide = vec![0u16; needed as usize];
                    let written = MultiByteToWideChar(
                        932,
                        0,
                        bytes.as_ptr(),
                        len,
                        wide.as_mut_ptr(),
                        needed,
                    );
                    if written > 0 {
                        return String::from_utf16_lossy(&wide[..written as usize]);
                    }
                }
            }
        }
    }
    String::from_utf8_lossy(bytes).into_owned()
}

pub fn read_text_smart(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    Some(decode_bytes_smart(&bytes))
}

pub(super) fn zlib_decompress(data: &[u8]) -> Option<Vec<u8>> {
    let mut dec = ZlibDecoder::new(data);
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match dec.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if out.len().saturating_add(n) > MAX_ENTRY_BYTES {
                    return None;
                }
                out.extend_from_slice(&buf[..n]);
            }
            Err(_) => return None,
        }
    }
    Some(out)
}

pub(super) fn read_le_u32(data: &[u8], pos: &mut usize) -> Option<u32> {
    let end = pos.checked_add(4)?;
    let slice = data.get(*pos..end)?;
    *pos = end;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

pub(super) fn read_le_u64(data: &[u8], pos: usize) -> Option<u64> {
    let slice = data.get(pos..pos + 8)?;
    Some(u64::from_le_bytes([
        slice[0], slice[1], slice[2], slice[3], slice[4], slice[5], slice[6], slice[7],
    ]))
}

pub(super) fn is_clean_text_str(s: &str) -> bool {
    let tr = s.trim();
    if tr.is_empty() {
        return false;
    }
    !tr.chars()
        .any(|c| (c.is_control() && c != '\n' && c != '\r' && c != '\t') || c == '\u{FFFD}')
}