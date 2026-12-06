pub mod error;
pub mod inject;
pub mod process;
pub mod proxy;

pub use error::InjectorError;
pub use inject::{attach_pid, launch_oep_suspended, wait_for_external_process, LaunchedProcess};
pub use process::{is_process_alive, list_running_processes};
pub use proxy::{deploy_proxy, inspect_proxy, uninstall_proxy, OKM_PROXY_MARKER, PROXY_MANIFEST_FILE};

use okm_protocol::{BootConfig, ProcessInfo};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// Cross-platform launcher abstraction (Windows Win32 now; Linux Wine/Proton & Android Winlator later).
pub trait PlatformLauncher {
    fn list_processes(&self) -> Result<Vec<ProcessInfo>, InjectorError>;
    fn launch_oep(
        &self,
        exe_path: &Path,
        work_dir: &Path,
        extra_args: &[String],
        boot_config: &BootConfig,
        hook_dll: Option<&Path>,
    ) -> Result<LaunchedProcess, InjectorError>;
    fn attach(
        &self,
        pid: u32,
        boot_config: &BootConfig,
        hook_dll: &Path,
    ) -> Result<okm_core::boot_config::BootConfigMapping, InjectorError>;
    fn wait_external(
        &self,
        target_exe_name: &str,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<ProcessInfo, InjectorError>;
}

pub struct WindowsLauncher;

impl PlatformLauncher for WindowsLauncher {
    fn list_processes(&self) -> Result<Vec<ProcessInfo>, InjectorError> {
        list_running_processes()
    }

    fn launch_oep(
        &self,
        exe_path: &Path,
        work_dir: &Path,
        extra_args: &[String],
        boot_config: &BootConfig,
        hook_dll: Option<&Path>,
    ) -> Result<LaunchedProcess, InjectorError> {
        launch_oep_suspended(exe_path, work_dir, extra_args, boot_config, hook_dll)
    }

    fn attach(
        &self,
        pid: u32,
        boot_config: &BootConfig,
        hook_dll: &Path,
    ) -> Result<okm_core::boot_config::BootConfigMapping, InjectorError> {
        attach_pid(pid, boot_config, hook_dll)
    }

    fn wait_external(
        &self,
        target_exe_name: &str,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<ProcessInfo, InjectorError> {
        wait_for_external_process(target_exe_name, timeout, cancel)
    }
}
