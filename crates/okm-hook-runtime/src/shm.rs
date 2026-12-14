use crate::RuntimeError;
use okm_protocol::MAX_FRAME_SIZE;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Memory::{
    MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, FILE_MAP_READ, MEMORY_MAPPED_VIEW_ADDRESS,
};

pub fn boot_config_mapping_name(pid: u32) -> String {
    format!("Local\\OKM_Boot_{pid}")
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Reads the length-prefixed UTF-8 BootConfig JSON from `Local\OKM_Boot_<pid>`.
pub fn read_boot_config(pid: u32) -> Result<String, RuntimeError> {
    let name = boot_config_mapping_name(pid);
    let wide = to_wide_null(&name);

    unsafe {
        let mapping: HANDLE = OpenFileMappingW(FILE_MAP_READ, 0, wide.as_ptr());
        if mapping.is_null() {
            return Err(RuntimeError::Win32(std::io::Error::last_os_error()));
        }

        let view: MEMORY_MAPPED_VIEW_ADDRESS = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
        if view.Value.is_null() {
            let err = std::io::Error::last_os_error();
            CloseHandle(mapping);
            return Err(RuntimeError::Win32(err));
        }

        let result = (|| -> Result<String, RuntimeError> {
            let ptr = view.Value as *const u8;
            let len_bytes = std::slice::from_raw_parts(ptr, 4);
            let len = u32::from_le_bytes(len_bytes.try_into().unwrap()) as usize;
            if len == 0 || len > MAX_FRAME_SIZE {
                return Err(RuntimeError::InvalidBootConfig(format!(
                    "invalid boot config payload length: {len}"
                )));
            }
            let data = std::slice::from_raw_parts(ptr.add(4), len);
            String::from_utf8(data.to_vec())
                .map_err(|e| RuntimeError::InvalidBootConfig(e.to_string()))
        })();

        UnmapViewOfFile(view);
        CloseHandle(mapping);
        result
    }
}

/// Retries `read_boot_config` briefly for worker threads (never call from `DllMain`).
pub fn read_boot_config_retry(pid: u32, max_wait_ms: u64) -> Result<String, RuntimeError> {
    let start = std::time::Instant::now();
    loop {
        match read_boot_config(pid) {
            Ok(json) => return Ok(json),
            Err(e) => {
                if start.elapsed().as_millis() as u64 >= max_wait_ms {
                    return Err(e);
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        }
    }
}
