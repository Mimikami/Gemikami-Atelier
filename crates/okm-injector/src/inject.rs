use crate::error::InjectorError;
use crate::process::list_running_processes;
use okm_core::boot_config::BootConfigMapping;
use okm_protocol::{BootConfig, ProcessInfo};
use std::collections::HashSet;
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Memory::{
    VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE,
};
use windows_sys::Win32::System::Threading::{
    CreateProcessW, CreateRemoteThread, GetExitCodeThread, IsWow64Process, OpenProcess,
    ResumeThread, TerminateProcess, WaitForSingleObject, CREATE_SUSPENDED, PROCESS_CREATE_THREAD,
    PROCESS_INFORMATION, PROCESS_QUERY_INFORMATION, PROCESS_VM_OPERATION, PROCESS_VM_READ,
    PROCESS_VM_WRITE, STARTUPINFOW,
};

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub struct LaunchedProcess {
    pub pid: u32,
    pub _boot_mapping: BootConfigMapping,
}

/// Injects `dll_path` into an open process handle using VirtualAllocEx + LoadLibraryW.
///
/// # Safety
/// `process` must be a valid Windows process handle opened with `PROCESS_CREATE_THREAD`,
/// `PROCESS_VM_OPERATION`, and `PROCESS_VM_WRITE` permissions for a live target process
/// matching this injector's architecture.
pub unsafe fn inject_dll_into_handle(process: HANDLE, dll_path: &Path) -> Result<(), InjectorError> {
    let dll_str = dll_path.to_string_lossy();
    let wide = to_wide_null(&dll_str);
    let byte_len = wide.len() * 2;

    unsafe {
        let remote_mem = VirtualAllocEx(
            process,
            std::ptr::null(),
            byte_len,
            MEM_COMMIT | MEM_RESERVE,
            PAGE_READWRITE,
        );
        if remote_mem.is_null() {
            return Err(InjectorError::from_win32(GetLastError(), "VirtualAllocEx"));
        }

        let mut written: usize = 0;
        let ok = WriteProcessMemory(
            process,
            remote_mem,
            wide.as_ptr() as *const c_void,
            byte_len,
            &mut written,
        );
        if ok == 0 || written != byte_len {
            let err = GetLastError();
            VirtualFreeEx(process, remote_mem, 0, MEM_RELEASE);
            return Err(InjectorError::from_win32(err, "WriteProcessMemory"));
        }

        let k32_name = to_wide_null("kernel32.dll");
        let k32 = GetModuleHandleW(k32_name.as_ptr());
        let load_lib = GetProcAddress(k32, b"LoadLibraryW\0".as_ptr());
        let Some(load_lib_fn) = load_lib else {
            VirtualFreeEx(process, remote_mem, 0, MEM_RELEASE);
            return Err(InjectorError::Win32(127, "LoadLibraryW not found".into()));
        };

        let start_routine: unsafe extern "system" fn(*mut c_void) -> u32 =
            std::mem::transmute(load_lib_fn);

        let mut tid: u32 = 0;
        let thread = CreateRemoteThread(
            process,
            std::ptr::null(),
            0,
            Some(start_routine),
            remote_mem,
            0,
            &mut tid,
        );
        if thread.is_null() {
            let err = GetLastError();
            VirtualFreeEx(process, remote_mem, 0, MEM_RELEASE);
            return Err(InjectorError::from_win32(err, "CreateRemoteThread"));
        }

        let wait = WaitForSingleObject(thread, 10_000);
        let mut exit_code: u32 = 0;
        let got_code = GetExitCodeThread(thread, &mut exit_code) != 0;
        CloseHandle(thread);
        if wait == WAIT_OBJECT_0 {
            VirtualFreeEx(process, remote_mem, 0, MEM_RELEASE);
        }

        if wait != WAIT_OBJECT_0 || !got_code || exit_code == 0 {
            return Err(InjectorError::RemoteLoadFailed);
        }
        Ok(())
    }
}

/// Mode 1: Active OEP suspended launch + shared-memory BootConfig + optional DLL injection.
pub fn launch_oep_suspended(
    exe_path: &Path,
    work_dir: &Path,
    extra_args: &[String],
    boot_config: &BootConfig,
    hook_dll: Option<&Path>,
) -> Result<LaunchedProcess, InjectorError> {
    let mut cmd_line = format!("\"{}\"", exe_path.display());
    for arg in extra_args {
        cmd_line.push(' ');
        cmd_line.push_str(arg);
    }

    let mut cmd_wide = to_wide_null(&cmd_line);
    let dir_wide = to_wide_null(&work_dir.to_string_lossy());

    unsafe {
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();

        let ok = CreateProcessW(
            std::ptr::null(),
            cmd_wide.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            CREATE_SUSPENDED,
            std::ptr::null(),
            dir_wide.as_ptr(),
            &si,
            &mut pi,
        );
        if ok == 0 {
            let err = GetLastError();
            return Err(InjectorError::from_win32(
                err,
                exe_path.to_string_lossy().to_string(),
            ));
        }

        let pid = pi.dwProcessId;
        let mapping = match BootConfigMapping::create(pid, boot_config) {
            Ok(m) => m,
            Err(e) => {
                TerminateProcess(pi.hProcess, 1);
                CloseHandle(pi.hThread);
                CloseHandle(pi.hProcess);
                return Err(e.into());
            }
        };

        if let Some(dll) = hook_dll {
            if let Err(e) = inject_dll_into_handle(pi.hProcess, dll) {
                TerminateProcess(pi.hProcess, 1);
                CloseHandle(pi.hThread);
                CloseHandle(pi.hProcess);
                return Err(e);
            }
        }

        ResumeThread(pi.hThread);
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);

        Ok(LaunchedProcess {
            pid,
            _boot_mapping: mapping,
        })
    }
}

/// Mode 2: Attach to an already-running process by PID.
pub fn attach_pid(
    pid: u32,
    boot_config: &BootConfig,
    hook_dll: &Path,
) -> Result<BootConfigMapping, InjectorError> {
    unsafe {
        let h = OpenProcess(
            PROCESS_CREATE_THREAD
                | PROCESS_QUERY_INFORMATION
                | PROCESS_VM_OPERATION
                | PROCESS_VM_WRITE
                | PROCESS_VM_READ,
            0,
            pid,
        );
        if h.is_null() {
            return Err(InjectorError::from_win32(
                GetLastError(),
                format!("OpenProcess({pid})"),
            ));
        }

        let mut wow64: i32 = 0;
        if IsWow64Process(h, &mut wow64) != 0 {
            let target_is_64 = wow64 == 0;
            let self_is_64 = cfg!(target_pointer_width = "64");
            if target_is_64 != self_is_64 {
                CloseHandle(h);
                return Err(InjectorError::ArchMismatch(format!(
                    "injector is {}-bit but target PID {pid} is {}-bit",
                    if self_is_64 { 64 } else { 32 },
                    if target_is_64 { 64 } else { 32 }
                )));
            }
        }

        let mapping = BootConfigMapping::create(pid, boot_config)?;
        let res = inject_dll_into_handle(h, hook_dll);
        CloseHandle(h);
        res?;
        Ok(mapping)
    }
}

/// Mode 4: Wait for a newly spawned external process matching `target_exe_name` (case-insensitive).
pub fn wait_for_external_process(
    target_exe_name: &str,
    timeout: Duration,
    cancel: &AtomicBool,
) -> Result<ProcessInfo, InjectorError> {
    let target_lower = target_exe_name.to_ascii_lowercase();
    let baseline: HashSet<u32> = list_running_processes()?
        .into_iter()
        .filter(|p| p.name.to_ascii_lowercase() == target_lower)
        .map(|p| p.pid)
        .collect();

    let start = Instant::now();
    while start.elapsed() < timeout {
        if cancel.load(Ordering::Acquire) {
            return Err(InjectorError::Cancelled);
        }
        let procs = list_running_processes()?;
        if let Some(found) = procs
            .into_iter()
            .find(|p| p.name.to_ascii_lowercase() == target_lower && !baseline.contains(&p.pid))
        {
            return Ok(found);
        }
        std::thread::sleep(Duration::from_millis(120));
    }

    Err(InjectorError::WaitTimeout)
}
