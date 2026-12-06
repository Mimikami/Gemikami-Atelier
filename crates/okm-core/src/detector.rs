use crate::pe::inspect_pe;
use crate::CoreError;
use okm_protocol::{
    DetectionReport, DetectionWarning, EngineId, LaunchMode, PackerKind, WarningSeverity,
};
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

pub fn detect_game(exe_path: &Path) -> Result<DetectionReport, CoreError> {
    if !exe_path.exists() {
        return Err(CoreError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("executable not found: {}", exe_path.display()),
        )));
    }

    let pe = inspect_pe(exe_path)?;
    let work_dir = exe_path
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| Path::new(".").to_path_buf());

    let exe_name = exe_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("Game.exe");
    let title_guess = work_dir
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| exe_name.trim_end_matches(".exe"))
        .to_string();

    let mut warnings = Vec::new();
    let (engine_id, engine_detail) = detect_engine(&work_dir, exe_path, exe_name, &mut warnings);

    if !exe_path.to_string_lossy().is_ascii() {
        warnings.push(DetectionWarning {
            code: "NON_ASCII_PATH".to_string(),
            severity: WarningSeverity::Info,
            message: "Game path contains non-ASCII characters; some legacy engines (e.g. RGSS/WOLF) may require compatibility mode.".to_string(),
        });
    }

    if pe.packer == PackerKind::EnigmaVirtualBox {
        warnings.push(DetectionWarning {
            code: "ENIGMA_PACKED".to_string(),
            severity: WarningSeverity::Warn,
            message: "Detected Enigma Virtual Box packer; passive Proxy DLL mode is recommended over OEP injection.".to_string(),
        });
    }

    if pe.is_dotnet {
        warnings.push(DetectionWarning {
            code: "DOTNET_EXECUTABLE".to_string(),
            severity: WarningSeverity::Info,
            message: "Executable contains .NET CLR metadata; OEP suspended injection may fail on managed launchers.".to_string(),
        });
    }

    let recommended_launch_mode =
        if pe.packer == PackerKind::EnigmaVirtualBox || pe.is_dotnet {
            LaunchMode::Proxy
        } else {
            LaunchMode::Oep
        };

    Ok(DetectionReport {
        exe_path: exe_path.to_string_lossy().to_string(),
        work_dir: work_dir.to_string_lossy().to_string(),
        title_guess,
        arch: pe.arch,
        is_dotnet: pe.is_dotnet,
        packer: pe.packer,
        engine_id,
        engine_detail,
        recommended_launch_mode,
        warnings,
    })
}

fn detect_engine(
    dir: &Path,
    exe_path: &Path,
    exe_name: &str,
    warnings: &mut Vec<DetectionWarning>,
) -> (EngineId, Option<String>) {
    // 1. RPG Maker MV / MZ
    if dir.join("www/js/rpg_core.js").exists() {
        check_mvmz_plugins(&dir.join("www/js/plugins.js"), warnings);
        return (EngineId::RmMvmz, Some("RPG Maker MV".to_string()));
    }
    if dir.join("js/rmmz_core.js").exists() {
        check_mvmz_plugins(&dir.join("js/plugins.js"), warnings);
        return (EngineId::RmMvmz, Some("RPG Maker MZ".to_string()));
    }

    // 2. RPG Maker XP / VX / VXAce (RGSS)
    if let Some(detail) = detect_rgss(dir) {
        return (EngineId::RmRgss, Some(detail));
    }

    // 3. WOLF RPG Editor
    if dir.join("Data.wolf").exists()
        || (dir.join("Data/BasicData").exists() && dir.join("GuruGuruSMF4.dll").exists())
        || exe_name.eq_ignore_ascii_case("GamePro.exe")
    {
        let detail = if exe_name.eq_ignore_ascii_case("GamePro.exe") {
            "WOLF RPG 3.x (GamePro)".to_string()
        } else {
            "WOLF RPG 2.x/3.x".to_string()
        };
        return (EngineId::WolfRpg, Some(detail));
    }

    // 4. Ren'Py
    if dir.join("renpy").is_dir()
        || dir.join("lib").is_dir() && has_dir_matching(&dir.join("lib"), |n| n.starts_with("py3-windows-") || n.starts_with("py2-windows-") || n.starts_with("windows-"))
        || (has_file_matching(dir, |n| n.starts_with("python") && n.ends_with(".dll")) && dir.join("game").is_dir())
        || has_file_matching(dir, |n| n.starts_with("python") && n.ends_with(".dll"))
    {
        let lib_dir = dir.join("lib");
        let win64_dir = lib_dir.join("windows-x86_64");
        let win32_dir = lib_dir.join("windows-i686");
        let detail = if has_dir_matching(&lib_dir, |n| n.starts_with("py3-"))
            || lib_dir.join("python3").is_dir()
            || has_file_matching(dir, |n| n.starts_with("python3") && n.ends_with(".dll"))
            || has_file_matching(&win64_dir, |n| n.contains("python3") && n.ends_with(".dll"))
            || has_file_matching(&win32_dir, |n| n.contains("python3") && n.ends_with(".dll"))
        {
            "Ren'Py 8 (Python 3)".to_string()
        } else if has_dir_matching(&lib_dir, |n| n.starts_with("py2-"))
            || lib_dir.join("python2.7").is_dir()
            || has_file_matching(dir, |n| n.starts_with("python2") && n.ends_with(".dll"))
            || has_file_matching(&win64_dir, |n| n.contains("python2") && n.ends_with(".dll"))
            || has_file_matching(&win32_dir, |n| n.contains("python2") && n.ends_with(".dll"))
        {
            "Ren'Py 7 (Python 2)".to_string()
        } else {
            "Ren'Py".to_string()
        };
        return (EngineId::Renpy, Some(detail));
    }

    // 5. TyranoBuilder / VN Maker / WebShell
    if dir.join("tyrano").is_dir() {
        return (EngineId::TyranoWebshell, Some("TyranoScript / TyranoBuilder".to_string()));
    }
    if dir.join("js/vn").is_dir() || dir.join("data/RESOURCES.json").exists() {
        return (EngineId::TyranoWebshell, Some("Visual Novel Maker".to_string()));
    }
    if dir.join("resources/app.asar").exists() || dir.join("resources/app/tyrano").is_dir() {
        return (EngineId::TyranoWebshell, Some("Tyrano / Electron".to_string()));
    }
    if dir.join("nw.dll").exists() && dir.join("package.json").exists() {
        if let Ok(pkg) = fs::read_to_string(dir.join("package.json")) {
            if pkg.contains("www/index.html") || pkg.contains("rpg_") {
                return (EngineId::RmMvmz, Some("NW.js RPG Maker".to_string()));
            }
        }
        return (EngineId::TyranoWebshell, Some("NW.js WebShell".to_string()));
    }

    // 6. KiriKiri 2 / KiriKiri Z
    if has_file_matching(dir, |n| n.ends_with(".xp3") || n.starts_with("krkr") || n.starts_with("tvp"))
        || has_file_matching(&dir.join("plugin"), |n| n.ends_with(".tpm"))
        || dir.join("data/startup.tjs").exists()
    {
        let detail = if has_file_matching(dir, |n| n.contains("krkrz"))
            || dir.join("plugin64").is_dir()
            || exe_name.to_ascii_lowercase().contains("krkrz")
        {
            "KiriKiri Z".to_string()
        } else {
            "KiriKiri 2 / Z".to_string()
        };
        return (EngineId::Krkr, Some(detail));
    }

    // 7. SRPG Studio
    if dir.join("data.dts").exists()
        || dir.join("runtime.rts").exists()
        || (dir.join("game.ini").exists()
            && dir.join("Script").is_dir()
            && (dir.join("Material").is_dir() || dir.join("Plugin").is_dir()))
    {
        return (EngineId::SrpgStudio, Some("SRPG Studio".to_string()));
    }

    // 8. RPG Maker 2000 / 2003
    if dir.join("RPG_RT.ldb").exists() || dir.join("RPG_RT.lmt").exists() {
        return (EngineId::Rm2kEasyrpg, Some("RPG Maker 2000/2003".to_string()));
    }

    // 9. Pixel Game Maker MV (AGTK)
    if dir.join("data/project.json").exists() && has_file_matching(dir, |n| n.contains("cocos2d")) {
        return (EngineId::AgtkPgmmv, Some("Pixel Game Maker MV".to_string()));
    }

    // 10. RPG Developer Bakin
    if has_file_matching(dir, |n| n.ends_with(".rbr") || n.contains("bakin")) {
        return (EngineId::Bakin, Some("RPG Developer Bakin".to_string()));
    }

    // 11. Unity (Mono / IL2CPP)
    if dir.join("UnityPlayer.dll").exists() {
        let detail = if dir.join("GameAssembly.dll").exists() {
            "Unity IL2CPP".to_string()
        } else {
            "Unity Mono".to_string()
        };
        return (EngineId::Unity, Some(detail));
    }

    // 12. Unreal Engine 4 / 5
    if dir.join("Engine/Binaries").is_dir()
        || dir.join("Content/Paks").is_dir()
        || exe_name.ends_with("-Win64-Shipping.exe")
    {
        return (EngineId::Unreal, Some("Unreal Engine".to_string()));
    }

    // 13. Godot 3 / 4
    if has_godot_pck(dir, exe_path) {
        return (EngineId::Godot, Some("Godot Engine".to_string()));
    }

    // 14. WebView2 generic fallback
    if dir.join("WebView2Loader.dll").exists() {
        return (EngineId::TyranoWebshell, Some("WebView2 Shell".to_string()));
    }

    (EngineId::Unknown, None)
}

fn detect_rgss(dir: &Path) -> Option<String> {
    if let Ok(bytes) = fs::read(dir.join("Game.ini")) {
        let ini = String::from_utf8_lossy(&bytes);
        let upper = ini.to_ascii_uppercase();
        if upper.contains("RGSS10") {
            return Some("RPG Maker XP (RGSS1)".to_string());
        }
        if upper.contains("RGSS20") {
            return Some("RPG Maker VX (RGSS2)".to_string());
        }
        if upper.contains("RGSS30") {
            return Some("RPG Maker VXAce (RGSS3)".to_string());
        }
    }
    let sys_dir = dir.join("System");
    if has_file_matching(dir, |n| n.starts_with("rgss10") && n.ends_with(".dll"))
        || has_file_matching(&sys_dir, |n| n.starts_with("rgss10") && n.ends_with(".dll"))
        || has_file_matching(dir, |n| n.ends_with(".rgssad"))
        || dir.join("Data/Scripts.rxdata").exists()
    {
        return Some("RPG Maker XP (RGSS1)".to_string());
    }
    if has_file_matching(dir, |n| n.starts_with("rgss20") && n.ends_with(".dll"))
        || has_file_matching(&sys_dir, |n| n.starts_with("rgss20") && n.ends_with(".dll"))
        || has_file_matching(dir, |n| n.ends_with(".rgss2a"))
        || dir.join("Data/Scripts.rvdata").exists()
    {
        return Some("RPG Maker VX (RGSS2)".to_string());
    }
    if has_file_matching(dir, |n| n.starts_with("rgss30") && n.ends_with(".dll"))
        || has_file_matching(&sys_dir, |n| n.starts_with("rgss30") && n.ends_with(".dll"))
        || has_file_matching(dir, |n| n.ends_with(".rgss3a"))
        || dir.join("Data/Scripts.rvdata2").exists()
    {
        return Some("RPG Maker VXAce (RGSS3)".to_string());
    }
    if has_file_matching(dir, |n| n.contains("mkxp")) {
        return Some("mkxp-z (RGSS)".to_string());
    }
    None
}

fn check_mvmz_plugins(plugins_js: &Path, warnings: &mut Vec<DetectionWarning>) {
    if let Ok(content) = fs::read_to_string(plugins_js) {
        for conflict in ["mtool_translator", "JtJsonTranslationManager"] {
            if content.contains(conflict) {
                warnings.push(DetectionWarning {
                    code: "CONFLICT_TRANSLATION_PLUGIN".to_string(),
                    severity: WarningSeverity::Warn,
                    message: format!(
                        "Detected third-party translation plugin '{conflict}' in plugins.js."
                    ),
                });
            }
        }
    }
}

fn has_file_matching(dir: &Path, pred: impl Fn(&str) -> bool) -> bool {
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    for entry in rd.flatten() {
        if let Some(name) = entry.file_name().to_str() {
            if pred(&name.to_ascii_lowercase()) {
                return true;
            }
        }
    }
    false
}

fn has_dir_matching(dir: &Path, pred: impl Fn(&str) -> bool) -> bool {
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    for entry in rd.flatten() {
        if entry.path().is_dir() {
            if let Some(name) = entry.file_name().to_str() {
                if pred(&name.to_ascii_lowercase()) {
                    return true;
                }
            }
        }
    }
    false
}

fn has_godot_pck(dir: &Path, exe_path: &Path) -> bool {
    if let Ok(rd) = fs::read_dir(dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension().and_then(|s| s.to_str()) == Some("pck") {
                if let Ok(mut f) = File::open(&p) {
                    let mut magic = [0u8; 4];
                    if f.read_exact(&mut magic).is_ok() && &magic == b"GDPC" {
                        return true;
                    }
                }
            }
        }
    }
    if let Ok(mut f) = File::open(exe_path) {
        if let Ok(meta) = f.metadata() {
            if meta.len() >= 4 {
                use std::io::{Seek, SeekFrom};
                if f.seek(SeekFrom::End(-4)).is_ok() {
                    let mut magic = [0u8; 4];
                    if f.read_exact(&mut magic).is_ok() && &magic == b"GDPC" {
                        return true;
                    }
                }
            }
        }
    }
    false
}
