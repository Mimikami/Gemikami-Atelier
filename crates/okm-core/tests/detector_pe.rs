use okm_core::detector::detect_game;
use okm_core::library::LibraryStore;
use okm_core::pe::inspect_pe;
use okm_protocol::{EngineId, LaunchMode, PackerKind, PeArch};
use std::fs;
use std::path::{Path, PathBuf};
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

fn build_synthetic_pe(is_64: bool, section_name: &str, is_dotnet: bool, trailer: &[u8]) -> Vec<u8> {
    let mut buf = vec![0u8; 0x300];
    buf[0..2].copy_from_slice(b"MZ");
    let pe_off: usize = 0x80;
    buf[0x3C..0x40].copy_from_slice(&(pe_off as u32).to_le_bytes());
    buf[pe_off..pe_off + 4].copy_from_slice(b"PE\0\0");

    let coff = pe_off + 4;
    let machine: u16 = if is_64 { 0x8664 } else { 0x014C };
    buf[coff..coff + 2].copy_from_slice(&machine.to_le_bytes());
    buf[coff + 2..coff + 4].copy_from_slice(&1u16.to_le_bytes()); // 1 section
    let opt_size: u16 = if is_64 { 240 } else { 224 };
    buf[coff + 16..coff + 18].copy_from_slice(&opt_size.to_le_bytes());

    let opt = coff + 20;
    let magic: u16 = if is_64 { 0x20B } else { 0x10B };
    buf[opt..opt + 2].copy_from_slice(&magic.to_le_bytes());
    if is_dotnet {
        let clr_rel = if is_64 { 112 + 14 * 8 } else { 96 + 14 * 8 };
        buf[opt + clr_rel..opt + clr_rel + 4].copy_from_slice(&0x2000u32.to_le_bytes());
        buf[opt + clr_rel + 4..opt + clr_rel + 8].copy_from_slice(&0x48u32.to_le_bytes());
    }

    let sec = opt + opt_size as usize;
    let name_bytes = section_name.as_bytes();
    let copy_len = name_bytes.len().min(8);
    buf[sec..sec + copy_len].copy_from_slice(&name_bytes[..copy_len]);
    buf.extend_from_slice(trailer);
    buf
}

#[test]
fn pe_parser_detects_arch_dotnet_and_packers() {
    let dir = TempDir::new("pe");
    let x86_exe = dir.path().join("x86.exe");
    fs::write(&x86_exe, build_synthetic_pe(false, ".text", false, &[])).unwrap();
    let info = inspect_pe(&x86_exe).unwrap();
    assert_eq!(info.arch, PeArch::X86);
    assert!(!info.is_dotnet);
    assert_eq!(info.packer, PackerKind::None);

    let x64_enigma = dir.path().join("enigma.exe");
    fs::write(
        &x64_enigma,
        build_synthetic_pe(true, ".enigma1", false, &[]),
    )
    .unwrap();
    let info2 = inspect_pe(&x64_enigma).unwrap();
    assert_eq!(info2.arch, PeArch::X64);
    assert_eq!(info2.packer, PackerKind::EnigmaVirtualBox);

    let dotnet_upx = dir.path().join("dotnet.exe");
    fs::write(&dotnet_upx, build_synthetic_pe(true, "UPX0", true, &[])).unwrap();
    let info3 = inspect_pe(&dotnet_upx).unwrap();
    assert!(info3.is_dotnet);
    assert_eq!(info3.packer, PackerKind::Upx);
}

#[test]
fn detector_identifies_phase1_and_multi_engines() {
    // 1. MV with conflict plugin + Enigma overlay -> recommends Proxy
    let mv_dir = TempDir::new("mv");
    fs::create_dir_all(mv_dir.path().join("www/js")).unwrap();
    fs::write(mv_dir.path().join("www/js/rpg_core.js"), "// mv").unwrap();
    fs::write(
        mv_dir.path().join("www/js/plugins.js"),
        "var $plugins = [{name:'mtool_translator',status:true}];",
    )
    .unwrap();
    let mv_exe = mv_dir.path().join("Game.exe");
    fs::write(
        &mv_exe,
        build_synthetic_pe(false, ".text", false, b"Enigma Virtual Box"),
    )
    .unwrap();
    let mv_rep = detect_game(&mv_exe).unwrap();
    assert_eq!(mv_rep.engine_id, EngineId::RmMvmz);
    assert_eq!(mv_rep.packer, PackerKind::EnigmaVirtualBox);
    assert_eq!(mv_rep.recommended_launch_mode, LaunchMode::Proxy);
    assert!(mv_rep
        .warnings
        .iter()
        .any(|w| w.code == "CONFLICT_TRANSLATION_PLUGIN"));

    // 2. MZ x64
    let mz_dir = TempDir::new("mz");
    fs::create_dir_all(mz_dir.path().join("js")).unwrap();
    fs::write(mz_dir.path().join("js/rmmz_core.js"), "// mz").unwrap();
    let mz_exe = mz_dir.path().join("Game.exe");
    fs::write(&mz_exe, build_synthetic_pe(true, ".text", false, &[])).unwrap();
    let mz_rep = detect_game(&mz_exe).unwrap();
    assert_eq!(mz_rep.engine_id, EngineId::RmMvmz);
    assert_eq!(mz_rep.arch, PeArch::X64);
    assert_eq!(mz_rep.recommended_launch_mode, LaunchMode::Oep);

    // 3. RGSS VXAce
    let rgss_dir = TempDir::new("rgss");
    fs::write(rgss_dir.path().join("Game.ini"), "[Game]\nLibrary=RGSS301.dll\n").unwrap();
    let rgss_exe = rgss_dir.path().join("Game.exe");
    fs::write(&rgss_exe, build_synthetic_pe(false, ".text", false, &[])).unwrap();
    let rgss_rep = detect_game(&rgss_exe).unwrap();
    assert_eq!(rgss_rep.engine_id, EngineId::RmRgss);

    // 4. WOLF RPG
    let wolf_dir = TempDir::new("wolf");
    fs::write(wolf_dir.path().join("Data.wolf"), b"wolf").unwrap();
    let wolf_exe = wolf_dir.path().join("GamePro.exe");
    fs::write(&wolf_exe, build_synthetic_pe(false, ".text", false, &[])).unwrap();
    let wolf_rep = detect_game(&wolf_exe).unwrap();
    assert_eq!(wolf_rep.engine_id, EngineId::WolfRpg);

    // 5. Unity IL2CPP & Godot & Ren'Py
    let unity_dir = TempDir::new("unity");
    fs::write(unity_dir.path().join("UnityPlayer.dll"), b"u").unwrap();
    fs::write(unity_dir.path().join("GameAssembly.dll"), b"a").unwrap();
    let unity_exe = unity_dir.path().join("MyUnity.exe");
    fs::write(&unity_exe, build_synthetic_pe(true, ".text", false, &[])).unwrap();
    assert_eq!(detect_game(&unity_exe).unwrap().engine_id, EngineId::Unity);

    let godot_dir = TempDir::new("godot");
    fs::write(godot_dir.path().join("game.pck"), b"GDPC\x02\x00\x00\x00").unwrap();
    let godot_exe = godot_dir.path().join("GodotGame.exe");
    fs::write(&godot_exe, build_synthetic_pe(true, ".text", false, &[])).unwrap();
    assert_eq!(detect_game(&godot_exe).unwrap().engine_id, EngineId::Godot);

    let renpy_dir = TempDir::new("renpy");
    fs::create_dir_all(renpy_dir.path().join("renpy")).unwrap();
    fs::create_dir_all(renpy_dir.path().join("lib/py3-windows-x86_64")).unwrap();
    let renpy_exe = renpy_dir.path().join("Story.exe");
    fs::write(&renpy_exe, build_synthetic_pe(true, ".text", false, &[])).unwrap();
    let renpy_rep = detect_game(&renpy_exe).unwrap();
    assert_eq!(renpy_rep.engine_id, EngineId::Renpy);
    assert_eq!(renpy_rep.engine_detail.as_deref(), Some("Ren'Py 8 (Python 3)"));

    // TyranoScript
    let tyrano_dir = TempDir::new("tyrano");
    fs::create_dir_all(tyrano_dir.path().join("tyrano")).unwrap();
    let tyrano_exe = tyrano_dir.path().join("Game.exe");
    fs::write(&tyrano_exe, build_synthetic_pe(true, ".text", false, &[])).unwrap();
    let tyrano_rep = detect_game(&tyrano_exe).unwrap();
    assert_eq!(tyrano_rep.engine_id, EngineId::TyranoWebshell);
    assert_eq!(tyrano_rep.engine_detail.as_deref(), Some("TyranoScript / TyranoBuilder"));

    // KiriKiri Z
    let krkr_dir = TempDir::new("krkrz");
    fs::write(krkr_dir.path().join("data.xp3"), b"XP3").unwrap();
    fs::create_dir_all(krkr_dir.path().join("plugin64")).unwrap();
    let krkr_exe = krkr_dir.path().join("krkrz.exe");
    fs::write(&krkr_exe, build_synthetic_pe(true, ".text", false, &[])).unwrap();
    let krkr_rep = detect_game(&krkr_exe).unwrap();
    assert_eq!(krkr_rep.engine_id, EngineId::Krkr);
    assert_eq!(krkr_rep.engine_detail.as_deref(), Some("KiriKiri Z"));

    // SRPG Studio
    let srpg_dir = TempDir::new("srpg");
    fs::write(srpg_dir.path().join("data.dts"), b"SRPG").unwrap();
    let srpg_exe = srpg_dir.path().join("game.exe");
    fs::write(&srpg_exe, build_synthetic_pe(false, ".text", false, &[])).unwrap();
    let srpg_rep = detect_game(&srpg_exe).unwrap();
    assert_eq!(srpg_rep.engine_id, EngineId::SrpgStudio);
    assert_eq!(srpg_rep.engine_detail.as_deref(), Some("SRPG Studio"));

    // 6. RGSS VXAce with Shift-JIS Game.ini + System/RGSS301.dll + Game.rgss3a
    let sjis_dir = TempDir::new("rgss_sjis");
    fs::create_dir_all(sjis_dir.path().join("System")).unwrap();
    fs::write(sjis_dir.path().join("System/RGSS301.dll"), b"MZ").unwrap();
    fs::write(sjis_dir.path().join("Game.rgss3a"), b"RGSSAD").unwrap();
    let mut ini_bytes = b"[Game]\r\nLibrary=System\\RGSS301.dll\r\nTitle=BLACK SOULS ".to_vec();
    ini_bytes.extend_from_slice(&[0x87, 0x55, b'\r', b'\n']);
    fs::write(sjis_dir.path().join("Game.ini"), ini_bytes).unwrap();
    let sjis_exe = sjis_dir.path().join("Game.exe");
    fs::write(&sjis_exe, build_synthetic_pe(false, ".text", false, &[])).unwrap();
    assert_eq!(detect_game(&sjis_exe).unwrap().engine_id, EngineId::RmRgss);

    // 7. LibraryStore upsert + save + reload
    let mut store = LibraryStore::default();
    let entry = store.upsert_from_detection(mz_rep);
    let lib_file = mz_dir.path().join("library.json");
    store.save_atomic(&lib_file).unwrap();
    let reloaded = LibraryStore::load_or_default(&lib_file).unwrap();
    assert_eq!(reloaded.games.len(), 1);
    assert_eq!(reloaded.games[0].id, entry.id);
}
