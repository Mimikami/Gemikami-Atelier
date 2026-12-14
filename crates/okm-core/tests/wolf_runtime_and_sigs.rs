use okm_core::wolf_runtime::{prepare_isolated_save_dir, ISOLATED_SAVE_DIR_NAME};
use okm_core::wolf_signatures::{load_wolf_signatures, parse_aob, probe_wolf_executable, scan_aob};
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

#[test]
fn wolf_signatures_load_and_scan_aob() {
    let sig_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../signatures/wolf");
    let sigs = load_wolf_signatures(&sig_dir).expect("signatures should parse cleanly");
    assert!(sigs.len() >= 2);

    let pat = parse_aob("A1 ?? ?? ?? ?? 8B 04 B0 C3").unwrap();
    let hay = [0x90, 0x90, 0xA1, 0x12, 0x34, 0x56, 0x78, 0x8B, 0x04, 0xB0, 0xC3, 0x00];
    assert_eq!(scan_aob(&hay, &pat), Some(2));
}

#[test]
fn wolf_isolated_save_dir_creates_clean_dir_when_no_save_present() {
    let dir = TempDir::new("wolf_rt");
    let game_dir = dir.path().join("MyWolfGame");
    fs::create_dir_all(&game_dir).unwrap();
    let save_dir = prepare_isolated_save_dir(&game_dir).unwrap();
    assert!(save_dir.ends_with(ISOLATED_SAVE_DIR_NAME));
    assert!(save_dir.is_dir());
}

#[test]
fn wolf_isolated_save_dir_seeds_from_native_save_without_overwriting() {
    let dir = TempDir::new("wolf_seed");
    let game_dir = dir.path().join("WolfSeedGame");
    let orig_save = game_dir.join("Save");
    fs::create_dir_all(&orig_save).unwrap();
    fs::write(orig_save.join("system.sav"), b"ORIG_SYS_V1").unwrap();
    fs::write(orig_save.join("SaveData"), b"ORIG_SAVE_V1").unwrap();

    // First call seeds missing files from Save/
    let isolated = prepare_isolated_save_dir(&game_dir).unwrap();
    assert_eq!(fs::read(isolated.join("system.sav")).unwrap(), b"ORIG_SYS_V1");
    assert_eq!(fs::read(isolated.join("SaveData")).unwrap(), b"ORIG_SAVE_V1");

    // Modify isolated SaveData and remove system.sav to verify selective seeding & no overwrite
    fs::write(isolated.join("SaveData"), b"MODIFIED_SAVE").unwrap();
    fs::remove_file(isolated.join("system.sav")).unwrap();

    let isolated2 = prepare_isolated_save_dir(&game_dir).unwrap();
    assert_eq!(isolated2, isolated);
    assert_eq!(fs::read(isolated.join("SaveData")).unwrap(), b"MODIFIED_SAVE");
    assert_eq!(fs::read(isolated.join("system.sav")).unwrap(), b"ORIG_SYS_V1");

    // Original Save/ remains completely untouched
    assert_eq!(fs::read(orig_save.join("system.sav")).unwrap(), b"ORIG_SYS_V1");
    assert_eq!(fs::read(orig_save.join("SaveData")).unwrap(), b"ORIG_SAVE_V1");
}

fn build_synthetic_pe32(timestamp: u32, payload: &[u8]) -> Vec<u8> {
    let mut buf = vec![0u8; 0x200];
    buf[0] = b'M';
    buf[1] = b'Z';
    let pe_off: usize = 0x80;
    buf[0x3C..0x40].copy_from_slice(&(pe_off as u32).to_le_bytes());
    buf[pe_off..pe_off + 4].copy_from_slice(b"PE\0\0");
    let coff = pe_off + 4;
    buf[coff..coff + 2].copy_from_slice(&0x014Cu16.to_le_bytes());
    buf[coff + 2..coff + 4].copy_from_slice(&1u16.to_le_bytes());
    buf[coff + 4..coff + 8].copy_from_slice(&timestamp.to_le_bytes());
    buf[coff + 16..coff + 18].copy_from_slice(&224u16.to_le_bytes());
    let opt = coff + 20;
    buf[opt..opt + 2].copy_from_slice(&0x10Bu16.to_le_bytes());
    let sec = opt + 224;
    buf[sec..sec + 5].copy_from_slice(b".text");
    buf.extend_from_slice(payload);
    buf
}

#[test]
fn wolf_probe_matches_signature_and_generates_fallback_template() {
    let dir = TempDir::new("wolf_probe");
    let sig_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../signatures/wolf");

    let mut payload = Vec::new();
    // varMgrPtr pattern: 68 40 54 89 00 B9 <0x01528530> E8
    payload.extend_from_slice(&[0x68, 0x40, 0x54, 0x89, 0x00, 0xB9, 0x30, 0x85, 0x52, 0x01, 0xE8]);
    // sysDbPtr pattern for 3.50: C7 45 FC 02 00 00 00 8D 45 D4 83 7D E8 0F B9 <0x01524238> 57 0F 47 45 D4 50 E8 00 00 00 00
    payload.extend_from_slice(&[
        0xC7, 0x45, 0xFC, 0x02, 0x00, 0x00, 0x00, 0x8D, 0x45, 0xD4, 0x83, 0x7D, 0xE8, 0x0F, 0xB9,
        0x38, 0x42, 0x52, 0x01, 0x57, 0x0F, 0x47, 0x45, 0xD4, 0x50, 0xE8, 0x00, 0x00, 0x00, 0x00,
    ]);
    let exe_match = dir.path().join("GamePro_match.exe");
    fs::write(&exe_match, build_synthetic_pe32(0x6B07C358, &payload)).unwrap();

    let report = probe_wolf_executable(&exe_match, &sig_dir).unwrap();
    assert_eq!(report.matched_signature.as_deref(), Some("3.50"));
    assert!(report.pattern_hits.len() >= 2);
    let hit = report
        .pattern_hits
        .iter()
        .find(|h| h.name == "varMgrPtr")
        .expect("varMgrPtr hit expected");
    assert_eq!(hit.resolved_operand, Some(0x01528530));
    assert!(report.suggested_template_json.is_none());

    let exe_unknown = dir.path().join("GamePro_unknown.exe");
    fs::write(&exe_unknown, build_synthetic_pe32(0x11223344, b"WOLF RPG Ver 3.99")).unwrap();

    let report2 = probe_wolf_executable(&exe_unknown, &sig_dir).unwrap();
    assert_eq!(report2.matched_signature, None);
    assert!(report2.suggested_template_json.is_some());
    assert!(report2.version_hints.iter().any(|h| h.contains("WOLF RPG")));
}
