use okm_core::detector::detect_game;
use okm_core::translation::{
    export_project_text, extract_static_game_text, load_or_create_project_in,
    merge_extracted_items, ExportFormat, TranslationStatus,
};
use okm_core::wolf_runtime::prepare_isolated_save_dir;
use okm_protocol::EngineId;
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

struct TempDir(PathBuf);
impl TempDir {
    fn new(prefix: &str) -> Self {
        let p = std::env::temp_dir().join(format!("okm_smoke_{prefix}_{}", Uuid::new_v4().simple()));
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

fn build_min_pe(is_64: bool) -> Vec<u8> {
    let mut buf = vec![0u8; 0x300];
    buf[0..2].copy_from_slice(b"MZ");
    let pe_off: usize = 0x80;
    buf[0x3C..0x40].copy_from_slice(&(pe_off as u32).to_le_bytes());
    buf[pe_off..pe_off + 4].copy_from_slice(b"PE\0\0");

    let coff = pe_off + 4;
    let machine: u16 = if is_64 { 0x8664 } else { 0x014C };
    buf[coff..coff + 2].copy_from_slice(&machine.to_le_bytes());
    buf[coff + 2..coff + 4].copy_from_slice(&1u16.to_le_bytes());
    let opt_size: u16 = if is_64 { 240 } else { 224 };
    buf[coff + 16..coff + 18].copy_from_slice(&opt_size.to_le_bytes());

    let opt = coff + 20;
    let magic: u16 = if is_64 { 0x20B } else { 0x10B };
    buf[opt..opt + 2].copy_from_slice(&magic.to_le_bytes());
    buf
}

fn verify_merge_and_export(
    proj_dir: &Path,
    game_id: &str,
    title: &str,
    _engine: EngineId,
    extracted: Vec<(String, String)>,
) {
    let mut proj = load_or_create_project_in(proj_dir, game_id, title).unwrap();
    let added = merge_extracted_items(&mut proj, &extracted);
    assert!(added > 0, "{title}: expected >0 merged entries");
    if let Some(first) = proj.entries.first_mut() {
        first.translated = "测试译文".to_string();
        first.status = TranslationStatus::Reviewed;
    }
    let exported = export_project_text(&proj, ExportFormat::ManualTransJson, true).unwrap();
    assert!(exported.contains("测试译文"), "{title}: exported JSON should contain translation");
}

#[test]
fn smoke_mvmz_detect_extract_merge_export() {
    let dir = TempDir::new("mvmz");
    fs::create_dir_all(dir.path().join("www/js")).unwrap();
    fs::create_dir_all(dir.path().join("www/data")).unwrap();
    let exe = dir.path().join("Game.exe");
    fs::write(&exe, build_min_pe(true)).unwrap();
    fs::write(dir.path().join("www/js/rpg_core.js"), "// mv core").unwrap();
    fs::write(
        dir.path().join("www/data/System.json"),
        r#"{"locale":"ja_JP","gameTitle":"テスト冒険記"}"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("www/data/Actors.json"),
        r#"[null,{"id":1,"name":"アレックス","nickname":"勇者","profile":"旅立ちの少年"}]"#,
    )
    .unwrap();
    fs::write(
        dir.path().join("www/data/Map001.json"),
        r#"{"events":[null,{"id":1,"pages":[{"list":[{"code":401,"parameters":["ようこそ、冒険の世界へ！"]}]}]}]}"#,
    )
    .unwrap();

    let det = detect_game(&exe).unwrap();
    assert_eq!(det.engine_id, EngineId::RmMvmz);

    let extracted = extract_static_game_text(dir.path(), det.engine_id).unwrap();
    assert!(extracted.iter().any(|(orig, _)| orig.contains("ようこそ、冒険の世界へ！")));
    assert!(extracted.iter().any(|(orig, _)| orig == "アレックス"));

    verify_merge_and_export(dir.path(), "smoke-mvmz", "テスト冒険記", det.engine_id, extracted);
}

#[test]
fn smoke_rgss_detect_extract_merge_export() {
    let dir = TempDir::new("rgss");
    fs::create_dir_all(dir.path().join("Data")).unwrap();
    let exe = dir.path().join("Game.exe");
    fs::write(&exe, build_min_pe(false)).unwrap();
    fs::write(
        dir.path().join("Game.ini"),
        "[Game]\r\nLibrary=System\\RGSS301.dll\r\nTitle=RGSSテスト\r\n",
    )
    .unwrap();

    // Minimal Ruby Marshal 4.8 array containing UTF-8 string "勇者アレックス"
    let s = "勇者アレックス".as_bytes();
    let mut marshal = vec![0x04, 0x08, b'[', 0x06, b'"', (s.len() as u8) + 5];
    marshal.extend_from_slice(s);
    fs::write(dir.path().join("Data/Actors.rvdata2"), &marshal).unwrap();

    let det = detect_game(&exe).unwrap();
    assert_eq!(det.engine_id, EngineId::RmRgss);

    let extracted = extract_static_game_text(dir.path(), det.engine_id).unwrap();
    assert!(
        extracted.iter().any(|(orig, _)| orig == "勇者アレックス"),
        "expected RGSS marshal string, got {:?}",
        extracted
    );

    verify_merge_and_export(dir.path(), "smoke-rgss", "RGSSテスト", det.engine_id, extracted);
}

#[test]
fn smoke_tyrano_detect_extract_merge_export() {
    let dir = TempDir::new("tyrano");
    fs::create_dir_all(dir.path().join("tyrano")).unwrap();
    fs::create_dir_all(dir.path().join("data/scenario")).unwrap();
    let exe = dir.path().join("Game.exe");
    fs::write(&exe, build_min_pe(true)).unwrap();
    fs::write(dir.path().join("tyrano/tyrano.js"), "// tyrano").unwrap();
    fs::write(
        dir.path().join("data/scenario/first.ks"),
        "; comment\n[glink text=\"はじめる\"]\n今日はいい天気ですね。[p]\n",
    )
    .unwrap();

    let det = detect_game(&exe).unwrap();
    assert_eq!(det.engine_id, EngineId::TyranoWebshell);

    let extracted = extract_static_game_text(dir.path(), det.engine_id).unwrap();
    assert!(extracted.iter().any(|(orig, _)| orig == "はじめる"));
    assert!(extracted.iter().any(|(orig, _)| orig.contains("今日はいい天気ですね")));

    verify_merge_and_export(dir.path(), "smoke-tyrano", "TyranoSmoke", det.engine_id, extracted);
}

#[test]
fn smoke_renpy_detect_extract_merge_export() {
    let dir = TempDir::new("renpy");
    fs::create_dir_all(dir.path().join("renpy")).unwrap();
    fs::create_dir_all(dir.path().join("game")).unwrap();
    let exe = dir.path().join("Game.exe");
    fs::write(&exe, build_min_pe(true)).unwrap();
    fs::write(dir.path().join("renpy/__init__.py"), "# renpy").unwrap();
    fs::write(
        dir.path().join("game/script.rpy"),
        "define e = Character(\"Eileen\")\nlabel start:\n    e \"Welcome to the atelier.\"\n    \"{#file_time}%A, %d %B %Y, %H:%M\"\n",
    )
    .unwrap();

    let det = detect_game(&exe).unwrap();
    assert_eq!(det.engine_id, EngineId::Renpy);

    let extracted = extract_static_game_text(dir.path(), det.engine_id).unwrap();
    assert!(extracted.iter().any(|(orig, _)| orig == "Welcome to the atelier."));

    verify_merge_and_export(dir.path(), "smoke-renpy", "RenpySmoke", det.engine_id, extracted);
}

#[test]
fn smoke_srpg_detect_extract_merge_export() {
    let dir = TempDir::new("srpg");
    fs::create_dir_all(dir.path().join("Script")).unwrap();
    fs::create_dir_all(dir.path().join("Plugin")).unwrap();
    let exe = dir.path().join("Game.exe");
    fs::write(&exe, build_min_pe(false)).unwrap();
    fs::write(dir.path().join("game.ini"), "[Config]\r\n").unwrap();

    // Unencrypted synthetic data.dts: [u32 LE byte_len][UTF-16LE chars][0x0000]
    let utf16: Vec<u16> = "出撃準備を開始します".encode_utf16().collect();
    let byte_len = ((utf16.len() + 1) * 2) as u32;
    let mut dts = b"SRPG".to_vec();
    dts.extend_from_slice(&byte_len.to_le_bytes());
    for ch in utf16 {
        dts.extend_from_slice(&ch.to_le_bytes());
    }
    dts.extend_from_slice(&0u16.to_le_bytes());
    fs::write(dir.path().join("data.dts"), &dts).unwrap();

    let det = detect_game(&exe).unwrap();
    assert_eq!(det.engine_id, EngineId::SrpgStudio);

    let extracted = extract_static_game_text(dir.path(), det.engine_id).unwrap();
    assert!(
        extracted.iter().any(|(orig, _)| orig.contains("出撃準備を開始します")),
        "expected SRPG string, got {:?}",
        extracted
    );

    verify_merge_and_export(dir.path(), "smoke-srpg", "SrpgSmoke", det.engine_id, extracted);
}

#[test]
fn smoke_wolf_detect_extract_and_save_isolation() {
    let dir = TempDir::new("wolf");
    fs::create_dir_all(dir.path().join("Data/BasicData")).unwrap();
    fs::create_dir_all(dir.path().join("Save")).unwrap();
    let exe = dir.path().join("GamePro.exe");
    fs::write(&exe, build_min_pe(false)).unwrap();
    fs::write(dir.path().join("GuruGuruSMF4.dll"), b"stub").unwrap();
    fs::write(dir.path().join("Save/SystemData.sav"), b"SAVE_V1").unwrap();

    // Synthetic length-prefixed UTF-8/ASCII-clean string inside Data/BasicData/Game.dat
    let txt = "回復ポーション".as_bytes();
    let mut dat = Vec::new();
    dat.extend_from_slice(&((txt.len() as u32) + 1).to_le_bytes());
    dat.extend_from_slice(txt);
    dat.push(0);
    fs::write(dir.path().join("Data/BasicData/Game.dat"), &dat).unwrap();

    let det = detect_game(&exe).unwrap();
    assert_eq!(det.engine_id, EngineId::WolfRpg);

    let extracted = extract_static_game_text(dir.path(), det.engine_id).unwrap();
    assert!(
        extracted.iter().any(|(orig, _)| orig.contains("回復ポーション")),
        "expected WOLF string, got {:?}",
        extracted
    );

    let iso = prepare_isolated_save_dir(dir.path()).unwrap();
    assert!(iso.join("SystemData.sav").is_file());
}

#[test]
fn smoke_krkr_detect_extract_merge_export() {
    let dir = TempDir::new("krkr");
    fs::create_dir_all(dir.path().join("data/scenario")).unwrap();
    let exe = dir.path().join("krkr.exe");
    fs::write(&exe, build_min_pe(false)).unwrap();
    fs::write(dir.path().join("data/startup.tjs"), "// startup").unwrap();
    fs::write(
        dir.path().join("data/scenario/first.ks"),
        "*start\n[link text=\"最初から始める\"]\nここは始まりの街です。[p]\n",
    )
    .unwrap();

    let det = detect_game(&exe).unwrap();
    assert_eq!(det.engine_id, EngineId::Krkr);

    let extracted = extract_static_game_text(dir.path(), det.engine_id).unwrap();
    assert!(extracted.iter().any(|(orig, _)| orig.contains("ここは始まりの街です")));

    verify_merge_and_export(dir.path(), "smoke-krkr", "KrkrSmoke", det.engine_id, extracted);
}
