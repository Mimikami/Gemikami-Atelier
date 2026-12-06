use crate::CoreError;
use okm_hook_runtime::boot_config_mapping_name;
use okm_protocol::{BootConfig, MAX_FRAME_SIZE};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, MapViewOfFile, UnmapViewOfFile, MEMORY_MAPPED_VIEW_ADDRESS,
    PAGE_READWRITE,
};

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub struct BootConfigMapping {
    handle: HANDLE,
    name: String,
}

unsafe impl Send for BootConfigMapping {}
unsafe impl Sync for BootConfigMapping {}

impl BootConfigMapping {
    pub fn create(pid: u32, config: &BootConfig) -> Result<Self, CoreError> {
        let json = serde_json::to_vec(config)?;
        if json.is_empty() || json.len() > MAX_FRAME_SIZE {
            return Err(CoreError::InvalidConfig(
                "boot config payload size out of bounds".into(),
            ));
        }

        let total_len = 4 + json.len();
        let name = boot_config_mapping_name(pid);
        let wide = to_wide_null(&name);

        unsafe {
            let handle = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                std::ptr::null(),
                PAGE_READWRITE,
                0,
                total_len as u32,
                wide.as_ptr(),
            );
            if handle.is_null() {
                return Err(CoreError::Io(std::io::Error::last_os_error()));
            }

            let view: MEMORY_MAPPED_VIEW_ADDRESS =
                MapViewOfFile(handle, 0x0002 /* FILE_MAP_WRITE */, 0, 0, total_len);
            if view.Value.is_null() {
                let err = std::io::Error::last_os_error();
                CloseHandle(handle);
                return Err(CoreError::Io(err));
            }

            let ptr = view.Value as *mut u8;
            let len_bytes = (json.len() as u32).to_le_bytes();
            std::ptr::copy_nonoverlapping(len_bytes.as_ptr(), ptr, 4);
            std::ptr::copy_nonoverlapping(json.as_ptr(), ptr.add(4), json.len());
            UnmapViewOfFile(view);

            Ok(Self { handle, name })
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }
}

impl Drop for BootConfigMapping {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }
}
