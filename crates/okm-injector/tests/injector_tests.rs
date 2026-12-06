use okm_injector::{
    deploy_proxy, inspect_proxy, launch_oep_suspended, list_running_processes, uninstall_proxy,
    wait_for_external_process, InjectorError,
};
use okm_protocol::{BootConfig, EngineId, ProxyKind};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

struct TempDir(PathBuf);
impl TempDir {
    fn new(prefix: &str) -> Self {
        let p = std::env::temp_dir().join(format!("okm_{prefix}_{}", Uuid::new_v4().simple()));
        fs::create_dir_all(&p).unwrap();
        Self(p)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn process_list_contains_self_x64() {
    let procs = list_running_processes().expect("list_running_processes should succeed");
    let me = procs
        .iter()
        .find(|p| p.pid == std::process::id())
        .expect("current test process should be listed");
    assert_eq!(me.is_64_bit, Some(true));
}

#[test]
fn proxy_deploy_inspect_uninstall_and_foreign_conflict() {
    let dir = TempDir::new("proxy");
    let src_dll = dir.path().join("fake_okm_proxy.dll");
    fs::write(&src_dll, b"OKM_FAKE_PROXY_DLL_BYTES").unwrap();

    // Clean deploy -> inspect -> uninstall
    let manifest = deploy_proxy(
        dir.path(),
        ProxyKind::VersionDll,
        &src_dll,
        Path::new(r"C:\hooks\okm_hook.dll"),
        r"\\.\pipe\OpenKamiMod.1.abcd",
        EngineId::RmMvmz,
    )
    .expect("deploy_proxy should succeed");

    assert_eq!(manifest.proxy_kind, ProxyKind::VersionDll);
    let status = inspect_proxy(dir.path()).unwrap();
    assert!(status.deployed);
    assert!(status.foreign_conflict.is_none());

    assert!(uninstall_proxy(dir.path()).unwrap());
    assert!(!dir.path().join("version.dll").exists());

    // Foreign DLL conflict protection: never overwrite or delete!
    let foreign_dll = dir.path().join("version.dll");
    fs::write(&foreign_dll, b"FOREIGN_GAME_PLUGIN").unwrap();

    let err = deploy_proxy(
        dir.path(),
        ProxyKind::VersionDll,
        &src_dll,
        Path::new(r"C:\hooks\okm_hook.dll"),
        r"\\.\pipe\OpenKamiMod.2.abcd",
        EngineId::RmMvmz,
    )
    .unwrap_err();

    match err {
        InjectorError::ForeignDllConflict { filename, .. } => {
            assert_eq!(filename, "version.dll");
        }
        other => panic!("expected ForeignDllConflict, got {other:?}"),
    }
    assert_eq!(fs::read(&foreign_dll).unwrap(), b"FOREIGN_GAME_PLUGIN");
}

#[test]
fn launch_oep_suspended_dry_run_and_wait_cancel() {
    let cmd_exe = Path::new(r"C:\Windows\System32\cmd.exe");
    let boot = BootConfig {
        pipe_name: r"\\.\pipe\OpenKamiMod.test.1234".into(),
        ws_url: None,
        auth_nonce: "nonce".into(),
        engine_id: EngineId::RmMvmz,
        game_dir: None,
        runtime_dir: None,
        cdp_port: None,
        save_redirect_dir: None,
        jp_locale: false,
    };

    let launched = launch_oep_suspended(
        cmd_exe,
        Path::new(r"C:\Windows\System32"),
        &["/c".into(), "exit".into(), "0".into()],
        &boot,
        None,
    )
    .expect("launch_oep_suspended dry-run should succeed");

    let read_back = okm_hook_runtime::read_boot_config(launched.pid)
        .expect("BootConfigMapping should be readable for child PID");
    let parsed: BootConfig = serde_json::from_str(&read_back).unwrap();
    assert_eq!(parsed, boot);

    // Wait-for-external cancellation
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_clone = Arc::clone(&cancel);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(80));
        cancel_clone.store(true, Ordering::Release);
    });
    let wait_res = wait_for_external_process(
        "nonexistent_game_9999.exe",
        Duration::from_secs(5),
        &cancel,
    );
    assert!(matches!(wait_res, Err(InjectorError::Cancelled)));

    // Wait-for-external detecting a newly spawned child process
    let cancel2 = AtomicBool::new(false);
    let (pid_tx, pid_rx) = std::sync::mpsc::channel();
    let spawner = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(180));
        let mut child = Command::new(r"C:\Windows\System32\cmd.exe")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("spawn cmd");
        let _ = pid_tx.send(child.id());
        std::thread::sleep(Duration::from_millis(800));
        let _ = child.kill();
        let _ = child.wait();
    });
    let found = wait_for_external_process("cmd.exe", Duration::from_secs(5), &cancel2)
        .expect("should detect newly spawned cmd.exe");
    let spawned_pid = pid_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    assert_eq!(found.pid, spawned_pid);
    let _ = spawner.join();
}
