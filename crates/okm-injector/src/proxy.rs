use crate::error::InjectorError;
use okm_core::pe::sha256_file;
use okm_protocol::{EngineId, ProxyKind, ProxyManifest, ProxyStatus};
use std::fs;
use std::path::Path;

pub const PROXY_MANIFEST_FILE: &str = ".okm-proxy.json";
pub const OKM_PROXY_MARKER: &str = "OKM_PROXY_V1";

pub fn inspect_proxy(game_dir: &Path) -> Result<ProxyStatus, InjectorError> {
    let manifest_path = game_dir.join(PROXY_MANIFEST_FILE);
    let manifest: Option<ProxyManifest> = if manifest_path.exists() {
        let raw = fs::read_to_string(&manifest_path)?;
        serde_json::from_str(&raw).ok()
    } else {
        None
    };

    for kind in [ProxyKind::VersionDll, ProxyKind::WinmmDll] {
        let dll_path = game_dir.join(kind.filename());
        if dll_path.exists() {
            if let Some(ref m) = manifest {
                if m.proxy_kind == kind && m.marker == OKM_PROXY_MARKER {
                    let current_hash = sha256_file(&dll_path)?;
                    if current_hash == m.proxy_sha256 {
                        return Ok(ProxyStatus {
                            deployed: true,
                            proxy_kind: Some(kind),
                            foreign_conflict: None,
                            manifest: Some(m.clone()),
                        });
                    }
                }
            }
            return Ok(ProxyStatus {
                deployed: false,
                proxy_kind: Some(kind),
                foreign_conflict: Some(kind.filename().to_string()),
                manifest,
            });
        }
    }

    Ok(ProxyStatus {
        deployed: false,
        proxy_kind: None,
        foreign_conflict: None,
        manifest,
    })
}

pub fn deploy_proxy(
    game_dir: &Path,
    proxy_kind: ProxyKind,
    proxy_dll_src: &Path,
    hook_dll_path: &Path,
    pipe_name: &str,
    engine_id: EngineId,
) -> Result<ProxyManifest, InjectorError> {
    let status = inspect_proxy(game_dir)?;
    if let Some(conflict) = status.foreign_conflict {
        return Err(InjectorError::ForeignDllConflict {
            filename: conflict.clone(),
            path: game_dir.join(conflict).to_string_lossy().to_string(),
        });
    }

    let target_dll = game_dir.join(proxy_kind.filename());
    fs::copy(proxy_dll_src, &target_dll)?;
    let proxy_sha256 = sha256_file(&target_dll)?;

    let manifest = ProxyManifest {
        marker: OKM_PROXY_MARKER.to_string(),
        proxy_kind,
        proxy_sha256,
        hook_dll_path: hook_dll_path.to_string_lossy().to_string(),
        pipe_name: pipe_name.to_string(),
        engine_id,
    };

    let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
    fs::write(game_dir.join(PROXY_MANIFEST_FILE), manifest_bytes)?;
    Ok(manifest)
}

pub fn uninstall_proxy(game_dir: &Path) -> Result<bool, InjectorError> {
    let manifest_path = game_dir.join(PROXY_MANIFEST_FILE);
    if !manifest_path.exists() {
        return Ok(false);
    }
    let raw = fs::read_to_string(&manifest_path)?;
    let manifest: ProxyManifest = serde_json::from_str(&raw)?;
    if manifest.marker != OKM_PROXY_MARKER {
        return Ok(false);
    }

    let dll_path = game_dir.join(manifest.proxy_kind.filename());
    if dll_path.exists() {
        let current_hash = sha256_file(&dll_path)?;
        if current_hash != manifest.proxy_sha256 {
            return Err(InjectorError::ForeignDllConflict {
                filename: manifest.proxy_kind.filename().to_string(),
                path: dll_path.to_string_lossy().to_string(),
            });
        }
        fs::remove_file(&dll_path)?;
    }

    fs::remove_file(&manifest_path)?;
    Ok(true)
}
