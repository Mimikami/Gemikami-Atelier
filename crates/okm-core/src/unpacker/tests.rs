use super::carve::{find_apate_payload, mp4_logical_end};
use super::crypto::{crc32_ieee, hmac_sha1, pbkdf2_hmac_sha1, WinZipAesCtr};
use super::detect::analyze_file;
use super::dictionary::{ConflictPolicy, FolderNamingMode, UnpackPasswordStore, UnpackSettings};
use super::enc::{
    encrypt_aescrypt_v2, encrypt_fernet, encrypt_openssl_salted_pbkdf2, encrypt_penc_v1,
};
use super::engines::resolve_engines;
use super::pipeline::{extract_universal, scan_games_in_dir, ExtractRequest};
use super::volumes::discover_volumes;
use super::zip_fast::{extract_zip_builtin, is_unsafe_archive_path, probe_zip_password_parallel, ZipProbeResult};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use uuid::Uuid;

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("okm_unpack_test_{tag}_{}", Uuid::new_v4().simple()));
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

/// Builds a minimal valid Store-mode ZIP archive with optional ZipCrypto or WinZip-AES256 encryption.
fn build_test_zip(entries: &[(&str, &[u8])], password: Option<&str>, use_aes256: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut cd = Vec::new();

    for &(name, data) in entries {
        let lhoff = out.len() as u32;
        let name_bytes = name.as_bytes();
        let crc = crc32_ieee(data);
        let flags: u16 = if password.is_some() { 0x0001 } else { 0x0000 } | 0x0800;
        let mut method: u16 = 0; // Store
        let mut extra = Vec::new();

        let comp_data = if let Some(pw) = password {
            if use_aes256 {
                method = 99;
                // WinZip AE-1 extra field (0x9901)
                extra.extend_from_slice(&0x9901u16.to_le_bytes());
                extra.extend_from_slice(&7u16.to_le_bytes());
                extra.extend_from_slice(&1u16.to_le_bytes()); // AE-1
                extra.extend_from_slice(b"AE");
                extra.push(3u8); // AES-256
                extra.extend_from_slice(&0u16.to_le_bytes()); // actual method Store

                let salt = [0x11u8; 16];
                let derived = pbkdf2_hmac_sha1(pw.as_bytes(), &salt, 1000, 2 * 32 + 2).unwrap();
                let enc_key = &derived[..32];
                let hmac_key = &derived[32..64];
                let verify = &derived[64..66];
                let mut ct = data.to_vec();
                let mut ctr = WinZipAesCtr::new(enc_key).unwrap();
                ctr.apply(&mut ct).unwrap();
                let mac = hmac_sha1(hmac_key, &ct).unwrap();

                let mut buf = Vec::new();
                buf.extend_from_slice(&salt);
                buf.extend_from_slice(verify);
                buf.extend_from_slice(&ct);
                buf.extend_from_slice(&mac[..10]);
                buf
            } else {
                // ZipCrypto encryption
                let mut k0 = 0x1234_5678u32;
                let mut k1 = 0x2345_6789u32;
                let mut k2 = 0x3456_7890u32;
                let update = |k0: &mut u32, k1: &mut u32, k2: &mut u32, c: u8| {
                    *k0 = super::crypto::CRC32_TABLE[((*k0 ^ c as u32) & 0xFF) as usize] ^ (*k0 >> 8);
                    *k1 = k1.wrapping_add(*k0 & 0xFF).wrapping_mul(134_775_813).wrapping_add(1);
                    *k2 = super::crypto::CRC32_TABLE[((*k2 ^ (*k1 >> 24)) & 0xFF) as usize] ^ (*k2 >> 8);
                };
                for &b in pw.as_bytes() {
                    update(&mut k0, &mut k1, &mut k2, b);
                }
                let mut enc = |plain: u8| -> u8 {
                    let temp = (k2 | 2) & 0xFFFF;
                    let key_byte = ((temp.wrapping_mul(temp ^ 1)) >> 8) as u8;
                    let c = plain ^ key_byte;
                    update(&mut k0, &mut k1, &mut k2, plain);
                    c
                };
                let mut buf = Vec::with_capacity(12 + data.len());
                for i in 0..11u8 {
                    buf.push(enc(i.wrapping_mul(17)));
                }
                buf.push(enc(((crc >> 24) & 0xFF) as u8));
                for &b in data {
                    buf.push(enc(b));
                }
                buf
            }
        } else {
            data.to_vec()
        };

        // Local header
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&flags.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // dos time
        out.extend_from_slice(&0u16.to_le_bytes()); // dos date
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(comp_data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&extra);
        out.extend_from_slice(&comp_data);

        // Central directory header
        cd.extend_from_slice(b"PK\x01\x02");
        cd.extend_from_slice(&20u16.to_le_bytes()); // ver made
        cd.extend_from_slice(&20u16.to_le_bytes()); // ver needed
        cd.extend_from_slice(&flags.to_le_bytes());
        cd.extend_from_slice(&method.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes());
        cd.extend_from_slice(&crc.to_le_bytes());
        cd.extend_from_slice(&(comp_data.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        cd.extend_from_slice(&(extra.len() as u16).to_le_bytes());
        cd.extend_from_slice(&0u16.to_le_bytes()); // comment len
        cd.extend_from_slice(&0u16.to_le_bytes()); // disk
        cd.extend_from_slice(&0u16.to_le_bytes()); // iattr
        cd.extend_from_slice(&0u32.to_le_bytes()); // eattr
        cd.extend_from_slice(&lhoff.to_le_bytes());
        cd.extend_from_slice(name_bytes);
        cd.extend_from_slice(&extra);
    }

    let cd_off = out.len() as u32;
    let cd_size = cd.len() as u32;
    out.extend_from_slice(&cd);
    out.extend_from_slice(b"PK\x05\x06");
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn default_req(path: &Path, out_root: Option<&Path>) -> ExtractRequest {
    ExtractRequest {
        paths: vec![path.to_string_lossy().into_owned()],
        out_root: out_root.map(|p| p.to_string_lossy().into_owned()),
        subfolder: false,
        manual_password: String::new(),
        recursive: true,
        max_depth: 5,
        naming: FolderNamingMode::Same,
        conflict: ConflictPolicy::Overwrite,
        allow_package_unpack: false,
        reuse_exact_out_dir: false,
        delete_source_on_success: false,
        resume_token: None,
    }
}

#[test]
fn zipcrypto_and_winzip_aes256_verify_and_extract() {
    let td = TempDir::new("zip_crypto");
    let cancel = AtomicBool::new(false);

    // 1) ZipCrypto
    let zc_path = td.path().join("zc.zip");
    let zc_bytes = build_test_zip(
        &[("hello.txt", b"hello world!"), ("sub/data.txt", b"secret 123456")],
        Some("baimi"),
        false,
    );
    fs::write(&zc_path, zc_bytes).unwrap();
    let dict = vec!["wrong1".into(), "wrong2".into(), "baimi".into()];
    match probe_zip_password_parallel(&zc_path, &dict, &cancel).unwrap() {
        ZipProbeResult::Matched(pw) => assert_eq!(pw, "baimi"),
        other => panic!("expected Matched(baimi), got {other:?}"),
    }
    let stage1 = td.path().join("out_zc");
    let rep1 = extract_zip_builtin(&zc_path, &stage1, "baimi", &cancel).unwrap();
    assert_eq!(rep1.files_extracted, 2);
    assert_eq!(fs::read_to_string(stage1.join("hello.txt")).unwrap(), "hello world!");

    // 2) WinZip AES-256
    let aes_path = td.path().join("aes.zip");
    let aes_bytes = build_test_zip(
        &[("aes.txt", b"AES-256 WinZip payload test data!")],
        Some("test123"),
        true,
    );
    fs::write(&aes_path, aes_bytes).unwrap();
    let dict2 = vec!["nope".into(), "test123".into()];
    match probe_zip_password_parallel(&aes_path, &dict2, &cancel).unwrap() {
        ZipProbeResult::Matched(pw) => assert_eq!(pw, "test123"),
        other => panic!("expected Matched(test123), got {other:?}"),
    }
    let stage2 = td.path().join("out_aes");
    let rep2 = extract_zip_builtin(&aes_path, &stage2, "test123", &cancel).unwrap();
    assert_eq!(rep2.files_extracted, 1);
    assert_eq!(
        fs::read_to_string(stage2.join("aes.txt")).unwrap(),
        "AES-256 WinZip payload test data!"
    );
}

#[test]
fn strict_zip_slip_blocking_prevents_escape() {
    let td = TempDir::new("zip_slip");
    let cancel = AtomicBool::new(false);
    let zip_path = td.path().join("slip.zip");
    let bytes = build_test_zip(
        &[
            ("../../evil_escape.txt", b"pwned"),
            ("safe.txt", b"ok"),
            ("C:/abs_evil.txt", b"abs"),
        ],
        None,
        false,
    );
    fs::write(&zip_path, bytes).unwrap();
    assert!(is_unsafe_archive_path("../../evil_escape.txt"));
    assert!(is_unsafe_archive_path("C:/abs_evil.txt"));

    let out_dir = td.path().join("target").join("nested");
    let req = default_req(&zip_path, Some(&out_dir));
    let settings = UnpackSettings::default();
    let engines = resolve_engines(&settings);
    let res = extract_universal(&zip_path, &req, &settings, &engines, &[], 1, 1, "t1", &cancel, |_| {});
    assert!(res.ok, "msg: {}", res.message);
    assert_eq!(res.blocked_entries, 2);
    assert!(out_dir.join("safe.txt").is_file());
    assert!(!out_dir.join("evil_escape.txt").exists());
    assert!(!td.path().join("evil_escape.txt").exists());
    assert!(!td.path().join("target").join("evil_escape.txt").exists());
}

#[test]
fn mp4_box_chain_ignores_fake_pk_in_mdat() {
    let td = TempDir::new("mp4_stego");
    let mut mp4 = Vec::new();
    // ftyp box (16 bytes)
    mp4.extend_from_slice(&16u32.to_be_bytes());
    mp4.extend_from_slice(b"ftypisom");
    mp4.extend_from_slice(&[0u8; 4]);
    // mdat box (24 bytes) containing FAKE PK\x03\x04 inside!
    mp4.extend_from_slice(&24u32.to_be_bytes());
    mp4.extend_from_slice(b"mdat");
    mp4.extend_from_slice(b"PK\x03\x04FAKE_INSIDE!");
    let shell_end = mp4.len() as u64;

    // Real appended zip
    let real_zip = build_test_zip(&[("real.txt", b"true payload")], None, false);
    mp4.extend_from_slice(&real_zip);

    let p = td.path().join("video.mp4");
    fs::write(&p, &mp4).unwrap();
    assert_eq!(mp4_logical_end(&p, mp4.len() as u64), shell_end);

    let settings = UnpackSettings::default();
    let engines = resolve_engines(&settings);
    let an = analyze_file(&p, &settings, &engines).unwrap();
    assert_eq!(an.kind, "mp4_stego");
    assert_eq!(an.payload_offset, shell_end);

    let out = td.path().join("out");
    let res = extract_universal(
        &p,
        &default_req(&p, Some(&out)),
        &settings,
        &engines,
        &[],
        1,
        1,
        "t",
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(res.ok, "{}", res.message);
    assert_eq!(res.layers, 2);
    assert_eq!(fs::read_to_string(out.join("real.txt")).unwrap(), "true payload");
}

#[test]
fn apate_and_xor_and_not_and_recursive_layers() {
    let td = TempDir::new("special_formats");
    let cancel = AtomicBool::new(false);
    let settings = UnpackSettings::default();
    let engines = resolve_engines(&settings);

    // 1) Apate
    let plain_zip = build_test_zip(&[("a.txt", b"apate ok")], None, false);
    let fake_hdr = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
    let mut apate = Vec::new();
    apate.extend_from_slice(fake_hdr);
    apate.extend_from_slice(&plain_zip[16..]);
    let mut rev = plain_zip[..16].to_vec();
    rev.reverse();
    apate.extend_from_slice(&rev);
    apate.extend_from_slice(&(16u32).to_le_bytes());
    apate.extend_from_slice(&(fake_hdr.len() as u32).to_le_bytes());
    let ap_path = td.path().join("mask.png");
    fs::write(&ap_path, &apate).unwrap();
    assert!(find_apate_payload(&ap_path).is_some());
    let out_ap = td.path().join("out_ap");
    let r_ap = extract_universal(&ap_path, &default_req(&ap_path, Some(&out_ap)), &settings, &engines, &[], 1, 1, "t", &cancel, |_| {});
    assert!(r_ap.ok, "{}", r_ap.message);
    assert_eq!(r_ap.layers, 2);
    assert_eq!(fs::read_to_string(out_ap.join("a.txt")).unwrap(), "apate ok");

    // 2) Single-byte XOR (0x5A) and bitwise NOT (0xFF)
    for (name, key) in [("xored.bin", 0x5Au8), ("inverted.bin", 0xFFu8)] {
        let p = td.path().join(name);
        let x: Vec<u8> = plain_zip.iter().map(|b| b ^ key).collect();
        fs::write(&p, x).unwrap();
        let out_x = td.path().join(format!("out_{name}"));
        let rx = extract_universal(&p, &default_req(&p, Some(&out_x)), &settings, &engines, &[], 1, 1, "t", &cancel, |_| {});
        assert!(rx.ok, "{name}: {}", rx.message);
        assert_eq!(rx.layers, 2);
        assert_eq!(fs::read_to_string(out_x.join("a.txt")).unwrap(), "apate ok");
    }

    // 3) 3-layer nested recursive ZIP
    let inner = build_test_zip(&[("deep.txt", b"3-layers")], None, false);
    let mid = build_test_zip(&[("inner.zip", &inner)], None, false);
    let outer = build_test_zip(&[("mid.zip", &mid)], None, false);
    let wrap_path = td.path().join("wrap.zip");
    fs::write(&wrap_path, outer).unwrap();
    let out_wrap = td.path().join("out_wrap");
    let rw = extract_universal(&wrap_path, &default_req(&wrap_path, Some(&out_wrap)), &settings, &engines, &[], 1, 1, "t", &cancel, |_| {});
    assert!(rw.ok, "{}", rw.message);
    assert_eq!(rw.layers, 3);
    assert_eq!(fs::read_to_string(out_wrap.join("deep.txt")).unwrap(), "3-layers");
    assert!(!out_wrap.join("inner.zip").exists());
    assert!(!out_wrap.join("mid.zip").exists());
}

#[test]
fn enc_containers_roundtrip_and_decrypt() {
    let td = TempDir::new("enc_all");
    let cancel = AtomicBool::new(false);
    let settings = UnpackSettings::default();
    let engines = resolve_engines(&settings);
    let zip_bytes = build_test_zip(&[("inside.txt", b"decrypted secret!")], None, false);
    let dict = vec!["wrong".to_string(), "pass42".to_string()];

    let cases: Vec<(&str, Vec<u8>)> = vec![
        ("a.penc", encrypt_penc_v1(&zip_bytes, "pass42", 1000).unwrap()),
        ("b.enc", encrypt_openssl_salted_pbkdf2(&zip_bytes, "pass42").unwrap()),
        ("c.aes", encrypt_aescrypt_v2(&zip_bytes, "pass42").unwrap()),
        ("d.fernet", encrypt_fernet(&zip_bytes, "pass42").unwrap()),
    ];

    for (name, blob) in cases {
        let p = td.path().join(name);
        fs::write(&p, blob).unwrap();
        let out = td.path().join(format!("out_{name}"));
        let r = extract_universal(&p, &default_req(&p, Some(&out)), &settings, &engines, &dict, 1, 1, "t", &cancel, |_| {});
        assert!(r.ok, "{name} failed: {}", r.message);
        assert_eq!(r.layers, 2, "{name}");
        assert_eq!(r.password_used, "pass42", "{name}");
        assert_eq!(fs::read_to_string(out.join("inside.txt")).unwrap(), "decrypted secret!");
    }
}

#[test]
fn split_volume_missing_and_package_whitelist_and_conflicts() {
    let td = TempDir::new("vols_pkg_conflict");
    let cancel = AtomicBool::new(false);
    let settings = UnpackSettings::default();
    let engines = resolve_engines(&settings);

    // 1) Missing volume diagnostic
    fs::write(td.path().join("demo.zip.001"), b"1111").unwrap();
    fs::write(td.path().join("demo.zip.003"), b"3333").unwrap();
    let vs = discover_volumes(&td.path().join("demo.zip.001")).unwrap();
    assert_eq!(vs.missing_indices, vec![2]);
    assert!(vs.missing_message.unwrap().contains("缺少第 2 分卷"));

    // 2) Old RAR missing head .rar
    fs::write(td.path().join("old.r00"), b"aaaa").unwrap();
    let vs2 = discover_volumes(&td.path().join("old.r00")).unwrap();
    assert!(vs2.missing_message.unwrap().contains("缺少首卷"));

    // 3) Package whitelist refuse + force allow
    let pkg_path = td.path().join("fake.apk");
    fs::write(&pkg_path, build_test_zip(&[("app.txt", b"apk")], None, false)).unwrap();
    let out_pkg = td.path().join("out_pkg");
    let r_refused = extract_universal(&pkg_path, &default_req(&pkg_path, Some(&out_pkg)), &settings, &engines, &[], 1, 1, "t", &cancel, |_| {});
    assert!(!r_refused.ok && r_refused.blocked_package);

    let mut req_force = default_req(&pkg_path, Some(&out_pkg));
    req_force.allow_package_unpack = true;
    let r_forced = extract_universal(&pkg_path, &req_force, &settings, &engines, &[], 1, 1, "t", &cancel, |_| {});
    assert!(r_forced.ok, "{}", r_forced.message);

    // 4) Conflict policies (skip / rename / overwrite)
    let src = td.path().join("cf.zip");
    fs::write(&src, build_test_zip(&[("note.txt", b"NEW")], None, false)).unwrap();
    let out_cf = td.path().join("out_cf");
    fs::create_dir_all(&out_cf).unwrap();
    fs::write(out_cf.join("note.txt"), b"OLD").unwrap();

    let mut req_skip = default_req(&src, Some(&out_cf));
    req_skip.conflict = ConflictPolicy::Skip;
    let r_skip = extract_universal(&src, &req_skip, &settings, &engines, &[], 1, 1, "t", &cancel, |_| {});
    assert!(r_skip.ok && r_skip.skipped_conflicts == 1);
    assert_eq!(fs::read_to_string(out_cf.join("note.txt")).unwrap(), "OLD");

    let mut req_ren = default_req(&src, Some(&out_cf));
    req_ren.conflict = ConflictPolicy::Rename;
    let r_ren = extract_universal(&src, &req_ren, &settings, &engines, &[], 1, 1, "t", &cancel, |_| {});
    assert!(r_ren.ok);
    assert_eq!(fs::read_to_string(out_cf.join("note_2.txt")).unwrap(), "NEW");

    let mut req_ow = default_req(&src, Some(&out_cf));
    req_ow.conflict = ConflictPolicy::Overwrite;
    let r_ow = extract_universal(&src, &req_ow, &settings, &engines, &[], 1, 1, "t", &cancel, |_| {});
    assert!(r_ow.ok);
    assert_eq!(fs::read_to_string(out_cf.join("note.txt")).unwrap(), "NEW");
}

#[test]
fn password_store_sorting_and_import_export() {
    let mut store = UnpackPasswordStore::default();
    store.upsert(None, "low", "", "", false).unwrap();
    store.upsert(None, "hot", "", "", false).unwrap();
    store.upsert(None, "pin", "", "", true).unwrap();
    store.record_hit("hot", false);
    store.record_hit("hot", false);
    assert_eq!(store.ordered_passwords(), vec!["pin", "hot", "low"]);

    let rep = store.import_text("# comment\nnew1\nhot\nnew2\r\n", false).unwrap();
    assert_eq!(rep.added, 2);
    assert_eq!(rep.skipped, 1);

    let json_text = store.export_json().unwrap();
    let mut store2 = UnpackPasswordStore::default();
    let rep2 = store2.import_text(&json_text, true).unwrap();
    assert_eq!(rep2.added, 5);
}

#[test]
fn game_scanner_empty_dir_safe() {
    let td = TempDir::new("scan_empty");
    assert!(scan_games_in_dir(td.path()).is_empty());
}

#[test]
fn cross_validate_auro_seed_samples_if_present() {
    let seed_dir = Path::new(r"D:\Code\Harness\auro-reverse\refimpl\seed");
    if !seed_dir.is_dir() || fs::File::open(seed_dir.join("plain.zip")).is_err() {
        return;
    }
    let td = TempDir::new("auro_seed");
    let cancel = AtomicBool::new(false);
    let settings = UnpackSettings::default();
    let engines = resolve_engines(&settings);
    let dict = vec!["baimi".into(), "yaohu".into(), "test123".into()];

    for (file, exp_layers, exp_pw) in [
        ("plain.zip", 1usize, ""),
        ("pw_dict.zip", 1, "baimi"),
        ("pw_aes.zip", 1, "test123"),
        ("wrap.zip", 3, ""),
        ("stego.mp4", 2, ""),
        ("stego.jpg", 2, ""),
        ("multi.zip.001", 2, ""),
        ("plain.tar", 1, ""),
        ("single.gz", 1, ""),
        ("single.zst", 1, ""),
    ] {
        let src = seed_dir.join(file);
        if !src.is_file() {
            continue;
        }
        let out = td.path().join(format!("out_{file}"));
        let r = extract_universal(&src, &default_req(&src, Some(&out)), &settings, &engines, &dict, 1, 1, "seed", &cancel, |_| {});
        assert!(r.ok, "seed {file} failed: {}", r.message);
        assert_eq!(r.layers, exp_layers, "seed {file} layers mismatch");
        if !exp_pw.is_empty() {
            assert_eq!(r.password_used, exp_pw, "seed {file} password mismatch");
        }
    }

    // pw_miss.zip must request password
    let miss = seed_dir.join("pw_miss.zip");
    if miss.is_file() {
        let out = td.path().join("out_miss");
        let r = extract_universal(&miss, &default_req(&miss, Some(&out)), &settings, &engines, &dict, 1, 1, "seed", &cancel, |_| {});
        assert!(!r.ok && r.needs_password, "pw_miss should need password, got: {:?}", r.message);
    }

    // fake.apk must be refused
    let apk = seed_dir.join("fake.apk");
    if apk.is_file() {
        let out = td.path().join("out_apk");
        let r = extract_universal(&apk, &default_req(&apk, Some(&out)), &settings, &engines, &dict, 1, 1, "seed", &cancel, |_| {});
        assert!(!r.ok && r.blocked_package);
    }

    // slip.zip must strictly block ../../evil_escape.txt
    let slip = seed_dir.join("slip.zip");
    if slip.is_file() {
        let out = td.path().join("out_slip").join("sub");
        let r = extract_universal(&slip, &default_req(&slip, Some(&out)), &settings, &engines, &dict, 1, 1, "seed", &cancel, |_| {});
        assert!(r.ok, "slip.zip failed: {}", r.message);
        assert!(r.blocked_entries >= 1, "slip.zip should block traversal entry");
        assert!(!out.join("evil_escape.txt").exists());
        assert!(!td.path().join("evil_escape.txt").exists());
        assert!(!td.path().join("out_slip").join("evil_escape.txt").exists());
    }
}

#[test]
fn mp4_stego_wrapping_encrypted_jpg_stego_full_penetration() {
    let td = TempDir::new("mp4_jpg_nested");
    let cancel = AtomicBool::new(false);
    let settings = UnpackSettings::default();
    let engines = resolve_engines(&settings);

    // Build inner encrypted JPG stego: fake minimal JPEG + EOI + encrypted ZIP ("yejiang")
    let inner_zip = build_test_zip(&[("final_game.txt", b"penetrated 4 layers!")], Some("yejiang"), false);
    let mut inner_jpg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
    inner_jpg.extend_from_slice(&[0u8; 14]);
    inner_jpg.extend_from_slice(&[0xFF, 0xD9]);
    inner_jpg.extend_from_slice(&inner_zip);

    // Wrap inner.jpg inside an unencrypted outer MP4 stego
    let outer_zip = build_test_zip(&[("inner.jpg", &inner_jpg)], None, false);
    let mut mp4 = Vec::new();
    mp4.extend_from_slice(&16u32.to_be_bytes());
    mp4.extend_from_slice(b"ftypisom");
    mp4.extend_from_slice(&[0u8; 4]);
    mp4.extend_from_slice(&outer_zip);

    let mp4_path = td.path().join("outer.mp4");
    fs::write(&mp4_path, &mp4).unwrap();

    // Case 1: dictionary hit penetrates all 4 layers in one shot and deletes inner.jpg
    let out1 = td.path().join("out_dict");
    let dict = vec!["other".to_string(), "yejiang".to_string()];
    let r1 = extract_universal(&mp4_path, &default_req(&mp4_path, Some(&out1)), &settings, &engines, &dict, 1, 1, "t1", &cancel, |_| {});
    assert!(r1.ok, "case1 failed: {}", r1.message);
    assert_eq!(r1.layers, 4);
    assert_eq!(r1.password_used, "yejiang");
    assert_eq!(fs::read_to_string(out1.join("final_game.txt")).unwrap(), "penetrated 4 layers!");
    assert!(!out1.join("inner.jpg").exists());

    // Case 2: pre-filled manual password skips unencrypted outer layer and unlocks inner layer
    let out2 = td.path().join("out_manual");
    let mut req2 = default_req(&mp4_path, Some(&out2));
    req2.manual_password = "yejiang".into();
    let r2 = extract_universal(&mp4_path, &req2, &settings, &engines, &[], 1, 1, "t2", &cancel, |_| {});
    assert!(r2.ok, "case2 failed: {}", r2.message);
    assert_eq!(r2.layers, 4);
    assert_eq!(r2.password_used, "yejiang");
    assert_eq!(fs::read_to_string(out2.join("final_game.txt")).unwrap(), "penetrated 4 layers!");
    assert!(!out2.join("inner.jpg").exists());

    // Case 3: dictionary miss pauses at inner.jpg, then in-place resume finishes inside same out_dir
    let out3 = td.path().join("out_pause");
    let r3 = extract_universal(&mp4_path, &default_req(&mp4_path, Some(&out3)), &settings, &engines, &[], 1, 1, "t3", &cancel, |_| {});
    assert!(!r3.ok && r3.needs_password && r3.inner_paused, "case3 should pause: {:?}", r3.message);
    assert_eq!(r3.layers, 2);
    assert_eq!(r3.pending_password_paths.len(), 1);
    assert!(out3.join("inner.jpg").is_file());

    let mut resume_req = default_req(Path::new(&r3.pending_password_paths[0]), Some(&out3));
    resume_req.manual_password = "yejiang".into();
    resume_req.reuse_exact_out_dir = true;
    resume_req.delete_source_on_success = true;
    let r3_done = extract_universal(
        Path::new(&r3.pending_password_paths[0]),
        &resume_req,
        &settings,
        &engines,
        &[],
        1,
        1,
        "t3r",
        &cancel,
        |_| {},
    );
    assert!(r3_done.ok, "resume failed: {}", r3_done.message);
    assert_eq!(r3_done.output_dir, out3.to_string_lossy());
    assert_eq!(fs::read_to_string(out3.join("final_game.txt")).unwrap(), "penetrated 4 layers!");
    assert!(!out3.join("inner.jpg").exists());
    assert!(!td.path().join("out_pause_2").exists());
}

#[test]
fn recursive_inner_png_stego_and_apate_and_xor() {
    let td = TempDir::new("inner_disguised");
    let cancel = AtomicBool::new(false);
    let settings = UnpackSettings::default();
    let engines = resolve_engines(&settings);

    // Inner PNG stego
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    png.extend_from_slice(&0u32.to_be_bytes());
    png.extend_from_slice(b"IEND");
    png.extend_from_slice(&[0xAE, 0x42, 0x60, 0x82]);
    png.extend_from_slice(&build_test_zip(&[("from_png.txt", b"png ok")], None, false));

    // Inner Apate
    let z_ap = build_test_zip(&[("from_apate.txt", b"apate ok")], None, false);
    let fake_hdr = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
    let mut ap = Vec::new();
    ap.extend_from_slice(fake_hdr);
    ap.extend_from_slice(&z_ap[16..]);
    let mut rev = z_ap[..16].to_vec();
    rev.reverse();
    ap.extend_from_slice(&rev);
    ap.extend_from_slice(&16u32.to_le_bytes());
    ap.extend_from_slice(&(fake_hdr.len() as u32).to_le_bytes());

    // Inner single-byte XOR (0x33)
    let z_xor = build_test_zip(&[("from_xor.txt", b"xor ok")], None, false);
    let xored: Vec<u8> = z_xor.iter().map(|b| b ^ 0x33).collect();

    let outer = build_test_zip(
        &[("a.png", &png), ("b.bin", &ap), ("c.dat", &xored)],
        None,
        false,
    );
    let outer_path = td.path().join("bundle.zip");
    fs::write(&outer_path, outer).unwrap();
    let out = td.path().join("out");
    let r = extract_universal(&outer_path, &default_req(&outer_path, Some(&out)), &settings, &engines, &[], 1, 1, "t", &cancel, |_| {});
    assert!(r.ok, "{}", r.message);
    assert_eq!(fs::read_to_string(out.join("from_png.txt")).unwrap(), "png ok");
    assert_eq!(fs::read_to_string(out.join("from_apate.txt")).unwrap(), "apate ok");
    assert_eq!(fs::read_to_string(out.join("from_xor.txt")).unwrap(), "xor ok");
    assert!(!out.join("a.png").exists());
    assert!(!out.join("b.bin").exists());
    assert!(!out.join("c.dat").exists());
}

#[test]
fn normal_game_images_and_exe_preserved_during_recursion() {
    let td = TempDir::new("preserve_assets");
    let cancel = AtomicBool::new(false);
    let settings = UnpackSettings::default();
    let engines = resolve_engines(&settings);

    // Normal JPEG ending cleanly with FF D9
    let normal_jpg = [0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x04, 0x11, 0x22, 0xFF, 0xD9];
    // Normal PNG ending cleanly with IEND
    let mut normal_png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    normal_png.extend_from_slice(&0u32.to_be_bytes());
    normal_png.extend_from_slice(b"IEND");
    normal_png.extend_from_slice(&[0xAE, 0x42, 0x60, 0x82]);
    // Minimal MZ header with appended zip disguised as Game.exe (must NOT be auto-unpacked)
    let mut game_exe = vec![0u8; 0x80];
    game_exe[0] = b'M';
    game_exe[1] = b'Z';
    game_exe.extend_from_slice(&build_test_zip(&[("fake.txt", b"no")], None, false));

    let outer = build_test_zip(
        &[
            ("img/normal.jpg", &normal_jpg),
            ("img/normal.png", &normal_png),
            ("www/js/rpg_core.js", b"// rpg maker"),
            ("Game.exe", &game_exe),
        ],
        None,
        false,
    );
    let outer_path = td.path().join("game.zip");
    fs::write(&outer_path, outer).unwrap();
    let out = td.path().join("out");
    let r = extract_universal(&outer_path, &default_req(&outer_path, Some(&out)), &settings, &engines, &[], 1, 1, "t", &cancel, |_| {});
    assert!(r.ok, "{}", r.message);
    assert_eq!(r.layers, 1);
    assert!(out.join("img/normal.jpg").is_file());
    assert!(out.join("img/normal.png").is_file());
    assert!(out.join("Game.exe").is_file());
    assert!(!out.join("fake.txt").exists());
}

#[test]
fn format_flag_distinguishes_rar4_and_rar5() {
    use super::engines::{build_extract_args, format_flag_for_kind, needs_forced_format, EngineInfo, EngineKind};

    assert_eq!(format_flag_for_kind("rar4"), "rar");
    assert_eq!(format_flag_for_kind("rar5"), "rar5");
    assert!(!needs_forced_format(Path::new("猫、兔子、狐狸的生活.rar"), "rar5"));
    assert!(needs_forced_format(Path::new("猫、兔子、狐狸的生活rrr"), "rar5"));

    let sz = EngineInfo {
        id: "7z".into(),
        name: "7-Zip".into(),
        kind: EngineKind::SevenZip,
        path: "7z.exe".into(),
        available: true,
        source: "system".into(),
        download_url: String::new(),
    };
    let args = build_extract_args(
        &sz,
        Path::new("猫、兔子、狐狸的生活rrr"),
        Path::new("out"),
        "pw",
        "rar5",
    );
    assert!(args.iter().any(|a| a == "-sccUTF-8"), "missing -sccUTF-8: {args:?}");
    assert!(args.iter().any(|a| a == "-trar5"), "missing -trar5: {args:?}");
}

#[test]
fn rar5_pw_check_and_compression_method_helpers() {
    use super::engines::{is_compressed_method, is_safe_7z_entry_filter, rar5_has_pw_check};

    assert!(rar5_has_pw_check("rar5", "v6:m3:32M AES:15:3"));
    assert!(rar5_has_pw_check("rar5", "v6:m0 AES:15:1"));
    assert!(!rar5_has_pw_check("rar5", "v6:m3:32M AES:15:2"));
    assert!(!rar5_has_pw_check("rar4", "AES:15:3"));

    assert!(is_compressed_method("LZMA2:24 7zAES:19"));
    assert!(is_compressed_method("v6:m3:32M AES:15:3"));
    assert!(!is_compressed_method(""));
    assert!(!is_compressed_method("Copy"));
    assert!(!is_compressed_method("Store"));
    assert!(!is_compressed_method("v6:m0 AES:15:3"));

    assert!(is_safe_7z_entry_filter("猫与兔子与狐狸的生活rrr"));
    assert!(!is_safe_7z_entry_filter("-bad"));
    assert!(!is_safe_7z_entry_filter("@list"));
    assert!(!is_safe_7z_entry_filter("a*b"));
    assert!(!is_safe_7z_entry_filter("a?b"));
}

#[test]
fn encrypted_7z_chinese_filename_and_large_prefix_probe() {
    use super::engines::{list_archive_7z, EngineKind};
    use std::process::Command;
    use std::time::Duration;

    let settings = UnpackSettings::default();
    let engines = resolve_engines(&settings);
    let sz = match engines.iter().find(|e| e.available && e.kind == EngineKind::SevenZip) {
        Some(e) => e,
        None => return,
    };

    let td = TempDir::new("enc_7z_cjk_large");
    let inner_name = "猫与兔子与狐狸的生活rrr";
    let payload_path = td.path().join(inner_name);
    let size = 9 * 1024 * 1024usize;
    let mut data = Vec::with_capacity(size);
    let mut x = 0x1234_5678_9ABC_DEF0u64;
    for _ in 0..size {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        data.push(x as u8);
    }
    fs::write(&payload_path, &data).unwrap();

    let real_7z = td.path().join("source.7z");
    let status = Command::new(&sz.path)
        .args([
            "a",
            "-t7z",
            "-mx=1",
            "-pTestPass123",
            "-mhe=off",
            "-sccUTF-8",
            "-y",
        ])
        .arg(&real_7z)
        .arg(&payload_path)
        .status()
        .expect("run 7z a");
    assert!(status.success(), "7z a failed");

    let spoofed = td.path().join("测试包rrr");
    fs::rename(&real_7z, &spoofed).unwrap();

    // UTF-8 filename listing must preserve CJK name exactly
    let items = list_archive_7z(sz, &spoofed, "", "7z", Duration::from_secs(10)).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].path, inner_name);
    assert!(items[0].encrypted);

    // Wrong dictionary password must report needs_password (no false positive / no dropped GBK stderr)
    let cancel = AtomicBool::new(false);
    let out_wrong = td.path().join("out_wrong");
    let wrong_dict = vec!["yejiang".to_string()];
    let r_wrong = extract_universal(
        &spoofed,
        &default_req(&spoofed, Some(&out_wrong)),
        &settings,
        &engines,
        &wrong_dict,
        1,
        1,
        "t_wrong",
        &cancel,
        |_| {},
    );
    assert!(
        !r_wrong.ok && r_wrong.needs_password,
        "expected needs_password=true, got ok={} needs_pw={} msg={}",
        r_wrong.ok,
        r_wrong.needs_password,
        r_wrong.message
    );

    // Correct password succeeds through the >8 MiB prefix-probe fast path
    let out_ok = td.path().join("out_ok");
    let mut req_ok = default_req(&spoofed, Some(&out_ok));
    req_ok.manual_password = "TestPass123".into();
    req_ok.recursive = false;
    let r_ok = extract_universal(
        &spoofed,
        &req_ok,
        &settings,
        &engines,
        &[],
        1,
        1,
        "t_ok",
        &cancel,
        |_| {},
    );
    assert!(r_ok.ok, "expected ok=true, got msg={}", r_ok.message);
    assert_eq!(r_ok.files, 1);
    let extracted_bytes = fs::read(out_ok.join(inner_name)).unwrap();
    assert_eq!(extracted_bytes.len(), data.len());
    assert_eq!(extracted_bytes, data);
}

fn audit_zip_engines() -> Vec<super::engines::EngineInfo> {
    resolve_engines(&UnpackSettings::default())
        .into_iter()
        .filter(|e| e.kind == super::engines::EngineKind::BuiltinZip)
        .collect()
}

#[test]
fn audit_resume_does_not_discard_skipped_content() {
    let td = TempDir::new("skip_on_resume");
    let dir = td.path();
    let src = dir.join("inner.zip");
    let archive = build_test_zip(&[("note.txt", b"NEW")], None, false);
    fs::write(&src, &archive).unwrap();
    fs::write(dir.join("note.txt"), b"OLD").unwrap();
    let mut req = default_req(&src, Some(dir));
    req.reuse_exact_out_dir = true;
    req.delete_source_on_success = true;
    req.conflict = ConflictPolicy::Skip;
    let res = extract_universal(
        &src,
        &req,
        &UnpackSettings::default(),
        &audit_zip_engines(),
        &[],
        1,
        1,
        "audit",
        &AtomicBool::new(false),
        |_| {},
    );
    assert_eq!(res.skipped_conflicts, 1, "{res:?}");
    assert_eq!(fs::read(dir.join("note.txt")).unwrap(), b"OLD");
    assert!(src.is_file(), "the skipped content was discarded: {res:?}");
    assert_eq!(fs::read(src).unwrap(), archive);
}

#[test]
fn resume_partial_skip_and_recursive_skip_preserve_archives_while_clean_deletes() {
    let td = TempDir::new("partial_skip");
    let dir = td.path();
    let partial_src = dir.join("partial.zip");
    let partial_zip = build_test_zip(&[("keep.txt", b"NEW"), ("fresh.txt", b"ADD")], None, false);
    fs::write(&partial_src, &partial_zip).unwrap();
    fs::write(dir.join("keep.txt"), b"OLD").unwrap();
    let mut req = default_req(&partial_src, Some(dir));
    req.reuse_exact_out_dir = true;
    req.delete_source_on_success = true;
    req.conflict = ConflictPolicy::Skip;
    let res = extract_universal(
        &partial_src,
        &req,
        &UnpackSettings::default(),
        &audit_zip_engines(),
        &[],
        1,
        1,
        "p_skip",
        &AtomicBool::new(false),
        |_| {},
    );
    assert_eq!(res.skipped_conflicts, 1);
    assert!(partial_src.is_file(), "partial skip must keep source archive");
    assert_eq!(fs::read(dir.join("fresh.txt")).unwrap(), b"ADD");

    // Clean resume without conflicts deletes source archive
    let clean_out = td.path().join("clean_out");
    fs::create_dir_all(&clean_out).unwrap();
    let clean_src = td.path().join("clean.zip");
    fs::write(&clean_src, build_test_zip(&[("ok.txt", b"OK")], None, false)).unwrap();
    let mut clean_req = default_req(&clean_src, Some(&clean_out));
    clean_req.reuse_exact_out_dir = true;
    clean_req.delete_source_on_success = true;
    clean_req.conflict = ConflictPolicy::Skip;
    let clean_res = extract_universal(
        &clean_src,
        &clean_req,
        &UnpackSettings::default(),
        &audit_zip_engines(),
        &[],
        1,
        1,
        "p_clean",
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(clean_res.ok);
    assert_eq!(clean_res.skipped_conflicts, 0);
    assert!(!clean_src.exists(), "clean resume should remove source archive");

    // Recursive inner archive with skipped conflict must be preserved
    let rec_out = td.path().join("rec_out");
    fs::create_dir_all(&rec_out).unwrap();
    fs::write(rec_out.join("conflict.txt"), b"OLD").unwrap();
    let inner_bytes = build_test_zip(&[("conflict.txt", b"INNER_NEW")], None, false);
    let outer_bytes = build_test_zip(&[("inner.zip", &inner_bytes)], None, false);
    let outer_src = td.path().join("outer.zip");
    fs::write(&outer_src, outer_bytes).unwrap();
    let mut rec_req = default_req(&outer_src, Some(&rec_out));
    rec_req.reuse_exact_out_dir = true;
    rec_req.recursive = true;
    rec_req.conflict = ConflictPolicy::Skip;
    let rec_res = extract_universal(
        &outer_src,
        &rec_req,
        &UnpackSettings::default(),
        &audit_zip_engines(),
        &[],
        1,
        1,
        "p_rec",
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(rec_res.ok);
    assert_eq!(rec_res.skipped_conflicts, 1);
    assert!(rec_out.join("inner.zip").is_file(), "inner archive with conflict must be preserved");
}

#[test]
fn audit_renamed_volumes_default_output_survives_assembled_drop() {
    use super::pipeline::resolve_renamed_group_output_dir;
    use super::volumes::{assemble_volumes_zero_copy, VolumeFamily, VolumeSet};

    let td = TempDir::new("renamed_vol_out");
    let part1 = td.path().join("opaque_a.bin");
    let part2 = td.path().join("opaque_b.bin");
    fs::write(&part1, b"part1").unwrap();
    fs::write(&part2, b"part2").unwrap();

    let vset = VolumeSet {
        family: VolumeFamily::NumericSplit,
        stem: "archive.7z".into(),
        first_index: 1,
        entries: vec![(1, part1.clone()), (2, part2.clone())],
        missing_indices: Vec::new(),
        missing_message: None,
        has_external_siblings: false,
    };
    let assembled = assemble_volumes_zero_copy(&vset).unwrap();
    let req = default_req(&part1, None);
    let persistent_out = resolve_renamed_group_output_dir(&part1, &req);
    assert!(
        !persistent_out.starts_with(&assembled.dir),
        "persistent output dir {:?} must not live inside temp staging dir {:?}",
        persistent_out,
        assembled.dir
    );
    fs::create_dir_all(&persistent_out).unwrap();
    let marker = persistent_out.join("extracted.txt");
    fs::write(&marker, b"persisted").unwrap();

    drop(assembled);
    assert!(marker.is_file(), "output must survive AssembledVolumes drop");
    assert_eq!(fs::read(&marker).unwrap(), b"persisted");
}

#[test]
fn audit_7z_listing_retains_all_three_entries() {
    use super::engines::{list_archive_7z, EngineKind};
    use std::{process::Command, time::Duration};
    let engines = resolve_engines(&UnpackSettings::default());
    let Some(engine) = engines
        .iter()
        .find(|e| e.available && e.kind == EngineKind::SevenZip)
    else {
        eprintln!("Skipping 7z listing fixture because 7z is unavailable");
        return;
    };
    let td = TempDir::new("listing");
    let names = ["first.txt", "second.txt", "third.txt"];
    for name in names {
        fs::write(td.path().join(name), name).unwrap();
    }
    let arc = td.path().join("sample.7z");
    let created = Command::new(&engine.path)
        .current_dir(td.path())
        .args(["a", "-t7z", "sample.7z"])
        .args(names)
        .output()
        .unwrap();
    assert!(created.status.success());
    let listing = list_archive_7z(engine, &arc, "", "7z", Duration::from_secs(5)).unwrap();
    let mut actual: Vec<_> = listing.iter().map(|it| it.path.as_str()).collect();
    actual.sort();
    assert_eq!(actual, names);
}

#[test]
fn seven_zip_tech_list_parser_handles_no_blank_lines_dirs_and_over_400_lines() {
    use super::engines::SevenZipTechListParser;

    let mut parser = SevenZipTechListParser::default();
    parser.push_line("Listing archive: sample.7z");
    parser.push_line("Volume Index = 0");
    parser.push_line("----------");
    // Mix directory + 60 files (>400 lines total) without blank lines between entries
    parser.push_line("Path = sub");
    parser.push_line("Folder = +");
    parser.push_line("Size = 0");
    for i in 0..60 {
        parser.push_line(&format!("Path = sub/file_{i:02}.txt"));
        parser.push_line("Folder = -");
        parser.push_line(&format!("Size = {}", i + 10));
        parser.push_line("Encrypted = +");
        parser.push_line("Method = LZMA2:12");
        parser.push_line("Attributes = A");
        parser.push_line("CRC = 12345678");
    }
    let items = parser.finish();
    assert_eq!(items.len(), 61);
    assert!(items[0].is_folder && items[0].path == "sub");
    assert_eq!(items[1].path, "sub/file_00.txt");
    assert_eq!(items[1].size, 10);
    assert!(items[1].encrypted);
    assert_eq!(items[1].volume_index, Some(0));
    assert_eq!(items[60].path, "sub/file_59.txt");
    assert_eq!(items[60].size, 69);
}

#[test]
fn audit_file_count_excludes_existing_files_in_shared_output() {
    let td = TempDir::new("shared_output");
    let src = td.path().join("notes.zip");
    let dir = td.path().join("out");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("existing.txt"), b"preexisting").unwrap();
    fs::write(&src, build_test_zip(&[("added.txt", b"new")], None, false)).unwrap();
    let req = default_req(&src, Some(&dir));
    let res = extract_universal(
        &src,
        &req,
        &UnpackSettings::default(),
        &audit_zip_engines(),
        &[],
        1,
        1,
        "audit",
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(res.ok && dir.join("added.txt").is_file(), "{res:?}");
    assert_eq!(res.files, 1, "included preexisting files in extraction count");
}

#[test]
fn shared_output_excludes_old_exe_and_consumed_inner_archive() {
    let td = TempDir::new("shared_exe_inner");
    let dir = td.path().join("out");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("old_game.exe"), b"MZold").unwrap();

    let inner = build_test_zip(&[("final.txt", b"payload")], None, false);
    let outer = build_test_zip(&[("inner.zip", &inner)], None, false);
    let src = td.path().join("outer.zip");
    fs::write(&src, outer).unwrap();

    let mut req = default_req(&src, Some(&dir));
    req.recursive = true;
    req.reuse_exact_out_dir = true;
    let res = extract_universal(
        &src,
        &req,
        &UnpackSettings::default(),
        &audit_zip_engines(),
        &[],
        1,
        1,
        "shared_inner",
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(res.ok);
    assert_eq!(res.files, 1, "consumed inner archive and preexisting files must be excluded");
    assert!(res.detected_games.is_empty(), "preexisting exe must not be attributed to this task");
    assert!(dir.join("final.txt").is_file());
    assert!(!dir.join("inner.zip").exists());
}

#[test]
fn recheck_same_name_nested_archive_preserves_payload() {
    let td = TempDir::new("same_name_inner");
    let leaf = build_test_zip(&[("done.txt", b"ok")], None, false);
    let middle = build_test_zip(&[("part.zip", leaf.as_slice())], None, false);
    let src = td.path().join("outer.zip");
    let dir = td.path().join("out");
    let outer = build_test_zip(&[("part.zip", middle.as_slice())], None, false);
    fs::write(&src, outer).unwrap();
    let req = default_req(&src, Some(&dir));
    let result = extract_universal(
        &src,
        &req,
        &UnpackSettings::default(),
        &audit_zip_engines(),
        &[],
        1,
        1,
        "recheck",
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(result.ok, "{result:?}");
    assert!(
        fs::read(dir.join("done.txt")).ok().as_deref() == Some(b"ok"),
        "inner remains={}, ok={}, layers={}, files={}",
        dir.join("part.zip").is_file(),
        result.ok,
        result.layers,
        result.files
    );
    assert_eq!(result.files, 1);
    assert_eq!(result.layers, 3);
    assert!(!dir.join("part.zip").exists());
    assert!(!dir.join("part_2.zip").exists());
}

#[test]
fn recheck_resume_cannot_delete_same_name_payload() {
    let td = TempDir::new("resume_same_name");
    let dir = td.path().join("out");
    let outer = td.path().join("outer.zip");
    let leaf = build_test_zip(&[("done.txt", b"ok")], None, false);
    let original = build_test_zip(&[("part.zip", leaf.as_slice())], Some("fixture"), false);
    let bytes = build_test_zip(&[("part.zip", original.as_slice())], None, false);
    fs::write(&outer, bytes).unwrap();
    let paused = extract_universal(
        &outer,
        &default_req(&outer, Some(&dir)),
        &UnpackSettings::default(),
        &audit_zip_engines(),
        &[],
        1,
        1,
        "recheck",
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(paused.inner_paused && paused.pending_password_paths.len() == 1);
    let src = Path::new(&paused.pending_password_paths[0]);
    let mut req = default_req(src, Some(&dir));
    req.manual_password = "fixture".to_string();
    req.reuse_exact_out_dir = true;
    req.delete_source_on_success = true;
    let result = extract_universal(
        src,
        &req,
        &UnpackSettings::default(),
        &audit_zip_engines(),
        &[],
        1,
        1,
        "recheck",
        &AtomicBool::new(false),
        |_| {},
    );
    let retained = fs::read(src).ok();
    let extracted = fs::read(dir.join("done.txt")).ok();
    assert!(outer.is_file());
    assert!(
        retained.as_ref() == Some(&original)
            || retained.as_ref() == Some(&leaf)
            || extracted.as_deref() == Some(b"ok"),
        "source exists={}, payload exists={}, ok={}, layers={}, files={}",
        src.exists(),
        extracted.is_some(),
        result.ok,
        result.layers,
        result.files
    );
    assert_eq!(extracted.as_deref(), Some(b"ok".as_slice()));
    assert_eq!(result.files, 1);
    assert!(!src.exists(), "consumed resume source should be deleted cleanly");
}

#[test]
fn same_name_case_insensitive_three_level_nested_and_resume_max_depth_1() {
    let td = TempDir::new("same_name_3lvl");
    let dir = td.path().join("out");
    let l3 = build_test_zip(&[("deep.txt", b"deep-ok")], None, false);
    let l2 = build_test_zip(&[("PART.ZIP", l3.as_slice())], None, false);
    let l1 = build_test_zip(&[("part.zip", l2.as_slice())], None, false);
    let outer_bytes = build_test_zip(&[("Part.Zip", l1.as_slice())], None, false);
    let outer = td.path().join("outer.zip");
    fs::write(&outer, outer_bytes).unwrap();

    let res = extract_universal(
        &outer,
        &default_req(&outer, Some(&dir)),
        &UnpackSettings::default(),
        &audit_zip_engines(),
        &[],
        1,
        1,
        "case_3lvl",
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(res.ok, "{res:?}");
    assert_eq!(fs::read(dir.join("deep.txt")).unwrap(), b"deep-ok");
    assert_eq!(res.files, 1);
    assert_eq!(res.layers, 4);

    // Non-recursive in-place resume with same-name payload keeps new payload and deletes old source
    let dir2 = td.path().join("out2");
    fs::create_dir_all(&dir2).unwrap();
    let payload_file = b"non-archive-same-name-content";
    let src2 = dir2.join("same.zip");
    fs::write(&src2, build_test_zip(&[("same.zip", payload_file)], None, false)).unwrap();
    let mut req2 = default_req(&src2, Some(&dir2));
    req2.recursive = false;
    req2.reuse_exact_out_dir = true;
    req2.delete_source_on_success = true;
    let res2 = extract_universal(
        &src2,
        &req2,
        &UnpackSettings::default(),
        &audit_zip_engines(),
        &[],
        1,
        1,
        "same_nonrec",
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(res2.ok, "{res2:?}");
    assert_eq!(res2.files, 1);
    assert!(!src2.exists(), "original source archive should be removed");
    assert_eq!(fs::read(dir2.join("same_2.zip")).unwrap(), payload_file);
}

#[test]
fn seven_zip_tech_list_parser_counts_over_50000_and_tracks_truncation_and_encryption() {
    use super::engines::{SevenZipTechListParser, MAX_TECH_LIST_ENTRIES};

    let mut parser = SevenZipTechListParser::default();
    parser.push_line("Listing archive: huge.7z");
    parser.push_line("----------");
    let total = MAX_TECH_LIST_ENTRIES + 5;
    for i in 0..total {
        let path = if i == MAX_TECH_LIST_ENTRIES + 3 {
            "../evil_escape.txt".to_string()
        } else {
            format!("dir/file_{i:06}.bin")
        };
        parser.push_line(&format!("Path = {path}"));
        parser.push_line("Folder = -");
        parser.push_line(&format!("Size = {}", if i == MAX_TECH_LIST_ENTRIES + 2 { 42 } else { 128 }));
        if i == MAX_TECH_LIST_ENTRIES + 2 {
            parser.push_line("Encrypted = +");
            parser.push_line("Method = LZMA2:12 7zAES");
        } else {
            parser.push_line("Encrypted = -");
        }
    }
    let summary = parser.finish_summary();
    assert_eq!(summary.entries.len(), MAX_TECH_LIST_ENTRIES);
    assert_eq!(summary.total_entries, total);
    assert!(summary.truncated);
    assert!(summary.any_encrypted);
    assert!(summary.has_unsafe_entries);
    let overflow_enc = summary
        .smallest_encrypted_overflow
        .expect("encrypted entry beyond 50k cap must still be captured for probing");
    assert_eq!(overflow_enc.size, 42);
    assert!(overflow_enc.path.ends_with(&format!("file_{:06}.bin", MAX_TECH_LIST_ENTRIES + 2)));
}

#[test]
fn volume_group_protected_relocation_preserves_rar_part_zip_old_and_numeric_split_sets() {
    use super::pipeline::{commit_staged_files, norm_file_key};
    use super::volumes::{discover_volumes, VolumeFamily};
    use std::collections::HashSet;

    let td = TempDir::new("vol_group_reloc");

    // 1) RarPart: part.part1.rar + part.part2.rar colliding with active inputs
    let out1 = td.path().join("out_rar");
    let stg1 = td.path().join("stg_rar");
    fs::create_dir_all(&out1).unwrap();
    fs::create_dir_all(&stg1).unwrap();
    fs::write(out1.join("part.part1.rar"), b"active1").unwrap();
    fs::write(out1.join("part.part2.rar"), b"active2").unwrap();
    fs::write(stg1.join("part.part1.rar"), b"inner1").unwrap();
    fs::write(stg1.join("part.part2.rar"), b"inner2").unwrap();
    let prot1 = HashSet::from([
        norm_file_key(&out1.join("part.part1.rar")),
        norm_file_key(&out1.join("part.part2.rar")),
    ]);
    let mut logs1 = Vec::new();
    let c1 = commit_staged_files(&stg1, &out1, ConflictPolicy::Overwrite, 1024, &prot1, &mut logs1).unwrap();
    assert_eq!(c1.files_committed, 2);
    assert_eq!(fs::read(out1.join("part.part1.rar")).unwrap(), b"active1");
    assert_eq!(fs::read(out1.join("part_2.part1.rar")).unwrap(), b"inner1");
    assert_eq!(fs::read(out1.join("part_2.part2.rar")).unwrap(), b"inner2");
    let vset1 = discover_volumes(&out1.join("part_2.part1.rar")).expect("relocated RarPart must stay discoverable");
    assert_eq!(vset1.family, VolumeFamily::RarPart);
    assert!(vset1.missing_indices.is_empty());
    assert_eq!(vset1.entries.len(), 2);

    // 2) ZipOld: ONLY part.zip is protected (e.g. outer single zip extracted a split zip+z01 with same stem)
    let out2 = td.path().join("out_zipold");
    let stg2 = td.path().join("stg_zipold");
    fs::create_dir_all(&out2).unwrap();
    fs::create_dir_all(&stg2).unwrap();
    fs::write(out2.join("part.zip"), b"active-single").unwrap();
    fs::write(stg2.join("part.zip"), b"inner-head").unwrap();
    fs::write(stg2.join("part.z01"), b"inner-vol1").unwrap();
    let prot2 = HashSet::from([norm_file_key(&out2.join("part.zip"))]);
    let mut logs2 = Vec::new();
    let c2 = commit_staged_files(&stg2, &out2, ConflictPolicy::Overwrite, 1024, &prot2, &mut logs2).unwrap();
    assert_eq!(c2.files_committed, 2);
    assert_eq!(fs::read(out2.join("part.zip")).unwrap(), b"active-single");
    assert!(!out2.join("part.z01").exists(), "sibling .z01 must relocate together with protected .zip");
    assert_eq!(fs::read(out2.join("part_2.zip")).unwrap(), b"inner-head");
    assert_eq!(fs::read(out2.join("part_2.z01")).unwrap(), b"inner-vol1");
    let vset2 = discover_volumes(&out2.join("part_2.zip")).expect("relocated ZipOld must stay discoverable");
    assert_eq!(vset2.family, VolumeFamily::ZipOld);
    assert!(vset2.missing_indices.is_empty());
    assert_eq!(vset2.entries.len(), 2);

    // 3) NumericSplit: part.zip.001 + .002 when part_2.zip.001 already exists -> both advance to _3 together
    let out3 = td.path().join("out_num");
    let stg3 = td.path().join("stg_num");
    fs::create_dir_all(&out3).unwrap();
    fs::create_dir_all(&stg3).unwrap();
    fs::write(out3.join("part.zip.001"), b"active-001").unwrap();
    fs::write(out3.join("part.zip.002"), b"active-002").unwrap();
    fs::write(out3.join("part_2.zip.001"), b"preexisting-2").unwrap();
    fs::write(stg3.join("part.zip.001"), b"inner-001").unwrap();
    fs::write(stg3.join("part.zip.002"), b"inner-002").unwrap();
    let prot3 = HashSet::from([
        norm_file_key(&out3.join("part.zip.001")),
        norm_file_key(&out3.join("part.zip.002")),
    ]);
    let mut logs3 = Vec::new();
    let c3 = commit_staged_files(&stg3, &out3, ConflictPolicy::Overwrite, 1024, &prot3, &mut logs3).unwrap();
    assert_eq!(c3.files_committed, 2);
    assert_eq!(fs::read(out3.join("part_2.zip.001")).unwrap(), b"preexisting-2");
    assert_eq!(fs::read(out3.join("part_3.zip.001")).unwrap(), b"inner-001");
    assert_eq!(fs::read(out3.join("part_3.zip.002")).unwrap(), b"inner-002");
    let vset3 = discover_volumes(&out3.join("part_3.zip.001")).expect("relocated NumericSplit must stay discoverable");
    assert_eq!(vset3.family, VolumeFamily::NumericSplit);
    assert!(vset3.missing_indices.is_empty());
    assert_eq!(vset3.entries.len(), 2);
}

#[test]
fn followup_batch_preserves_the_next_selected_archive() {
    let td = TempDir::new("batch_paths");
    let dir = td.path();
    let a = dir.join("a.zip");
    let b = dir.join("b.zip");
    let original_b = build_test_zip(&[("original.txt", b"original")], None, false);
    let inner_b = build_test_zip(&[("nested.txt", b"nested")], None, false);
    fs::write(&a, build_test_zip(&[("b.zip", &inner_b)], None, false)).unwrap();
    fs::write(&b, &original_b).unwrap();
    let mut req = default_req(&a, Some(dir));
    req.paths.push(b.display().to_string());
    assert!(!req.delete_source_on_success);
    let batch = super::pipeline::extract_batch_readonly(
        &req,
        &UnpackSettings::default(),
        &[],
        "batch-protect",
        &AtomicBool::new(false),
        |_| {},
    );
    let retained = fs::read(&b).ok().as_ref() == Some(&original_b);
    let nested = fs::read(dir.join("nested.txt")).ok().as_deref() == Some(b"nested");
    let original = fs::read(dir.join("original.txt")).ok().as_deref() == Some(b"original");
    assert!(
        retained && original && nested && batch.succeeded == 2,
        "batch ok={}, failed={}, original archive exists={}, original bytes intact={retained}, original output={original}, nested output={nested}",
        batch.succeeded,
        batch.failed,
        b.exists()
    );
}

#[test]
fn batch_preserves_selected_archive_reverse_order_delete_source_and_volumes() {
    // 1) Reverse order [b.zip, a.zip] with delete_source_on_success=false
    let td = TempDir::new("batch_paths_rev");
    let dir = td.path();
    let a = dir.join("a.zip");
    let b = dir.join("b.zip");
    let original_b = build_test_zip(&[("original.txt", b"original")], None, false);
    let inner_b = build_test_zip(&[("nested.txt", b"nested")], None, false);
    fs::write(&a, build_test_zip(&[("b.zip", &inner_b)], None, false)).unwrap();
    fs::write(&b, &original_b).unwrap();
    let mut req = default_req(&b, Some(dir));
    req.paths.push(a.display().to_string());
    let batch = super::pipeline::extract_batch_readonly(
        &req,
        &UnpackSettings::default(),
        &[],
        "batch-protect-rev",
        &AtomicBool::new(false),
        |_| {},
    );
    assert_eq!(batch.succeeded, 2, "{batch:?}");
    assert_eq!(batch.failed, 0);
    assert_eq!(fs::read(&b).unwrap(), original_b, "b.zip must remain byte-for-byte intact");
    assert_eq!(fs::read(dir.join("original.txt")).unwrap(), b"original");
    assert_eq!(fs::read(dir.join("nested.txt")).unwrap(), b"nested");
    assert!(!dir.join("b_2.zip").exists(), "relocated consumed inner b_2.zip should be cleaned up");

    // 2) [a.zip, b.zip] with delete_source_on_success=true: a.zip must not destroy b.zip before b.zip runs,
    //    and each item deletes only its own source after succeeding.
    let td2 = TempDir::new("batch_paths_del");
    let dir2 = td2.path();
    let a2 = dir2.join("a.zip");
    let b2 = dir2.join("b.zip");
    fs::write(&a2, build_test_zip(&[("b.zip", &inner_b)], None, false)).unwrap();
    fs::write(&b2, &original_b).unwrap();
    let mut req2 = default_req(&a2, Some(dir2));
    req2.paths.push(b2.display().to_string());
    req2.delete_source_on_success = true;
    let batch2 = super::pipeline::extract_batch_readonly(
        &req2,
        &UnpackSettings::default(),
        &[],
        "batch-protect-del",
        &AtomicBool::new(false),
        |_| {},
    );
    assert_eq!(batch2.succeeded, 2, "{batch2:?}");
    assert_eq!(batch2.failed, 0);
    assert_eq!(fs::read(dir2.join("original.txt")).unwrap(), b"original");
    assert_eq!(fs::read(dir2.join("nested.txt")).unwrap(), b"nested");
    assert!(!a2.exists(), "a.zip should be deleted after its own clean extraction");
    assert!(!b2.exists(), "b.zip should be deleted after its own clean extraction");

    // 3) Protection set includes sibling volumes and renamed_groups original files
    let td3 = TempDir::new("batch_prot_set");
    let d3 = td3.path();
    let v1 = d3.join("vol.part1.rar");
    let v2 = d3.join("vol.part2.rar");
    let ren1 = d3.join("obf_alpha.dat");
    let ren2 = d3.join("obf_beta.dat");
    fs::write(&v1, vec![0u8; 256]).unwrap();
    fs::write(&v2, vec![0u8; 256]).unwrap();
    fs::write(&ren1, vec![1u8; 256]).unwrap();
    fs::write(&ren2, vec![2u8; 256]).unwrap();
    let keys = super::pipeline::collect_batch_protected_keys(
        std::slice::from_ref(&v1),
        std::slice::from_ref(&v1),
        &[vec![ren1.clone(), ren2.clone()]],
    );
    assert!(keys.contains(&super::pipeline::norm_file_key(&v1)));
    assert!(keys.contains(&super::pipeline::norm_file_key(&v2)));
    assert!(keys.contains(&super::pipeline::norm_file_key(&ren1)));
    assert!(keys.contains(&super::pipeline::norm_file_key(&ren2)));
}

#[test]
fn batch_protects_directory_inputs_and_deduplicates_mixed_canonical_paths() {
    // 1) Directory input containing a.zip (with inner b.zip) and b.zip preserves b.zip byte-for-byte
    let td = TempDir::new("batch_dir_input");
    let dir = td.path();
    let a = dir.join("a.zip");
    let b = dir.join("b.zip");
    let original_b = build_test_zip(&[("original.txt", b"original")], None, false);
    let inner_b = build_test_zip(&[("nested.txt", b"nested")], None, false);
    fs::write(&a, build_test_zip(&[("b.zip", &inner_b)], None, false)).unwrap();
    fs::write(&b, &original_b).unwrap();

    let mut req = default_req(dir, Some(dir));
    req.paths = vec![dir.display().to_string()];
    let batch = super::pipeline::extract_batch_readonly(
        &req,
        &UnpackSettings::default(),
        &[],
        "batch-dir-protect",
        &AtomicBool::new(false),
        |_| {},
    );
    assert_eq!(batch.succeeded, 2, "{batch:?}");
    assert_eq!(batch.failed, 0);
    assert_eq!(fs::read(&b).unwrap(), original_b, "directory input b.zip must stay intact");
    assert_eq!(fs::read(dir.join("original.txt")).unwrap(), b"original");
    assert_eq!(fs::read(dir.join("nested.txt")).unwrap(), b"nested");

    // 2) Mixed slash / dot-segment duplicates deduplicate cleanly across targets, volumes, and renamed groups
    let td2 = TempDir::new("batch_canonical_dedup");
    let d2 = td2.path();
    let obf1 = d2.join("obf1.dat");
    let obf2 = d2.join("obf2.dat");
    let vol1 = d2.join("pack.part1.rar");
    let vol2 = d2.join("pack.part2.rar");
    fs::write(&obf1, vec![0xABu8; 256]).unwrap();
    fs::write(&obf2, vec![0xCDu8; 256]).unwrap();
    fs::write(&vol1, vec![0x11u8; 256]).unwrap();
    fs::write(&vol2, vec![0x22u8; 256]).unwrap();

    let obf1_slash = PathBuf::from(obf1.to_string_lossy().replace('\\', "/"));
    let obf1_dot = d2.join(".").join("obf1.dat");
    let vol1_slash = PathBuf::from(vol1.to_string_lossy().replace('\\', "/"));
    let vol2_dot = d2.join(".").join("pack.part2.rar");

    let (primary, renamed_groups) = super::volumes::aggregate_input_paths(&[
        obf1.clone(),
        obf1_slash,
        obf1_dot,
        obf2.clone(),
        vol1_slash,
        vol2_dot,
    ]);
    assert_eq!(primary.len(), 3, "expected 2 obf files + 1 deduplicated volume head: {primary:?}");
    assert_eq!(renamed_groups.len(), 1, "expected 1 renamed group: {renamed_groups:?}");
    assert_eq!(
        renamed_groups[0].len(),
        2,
        "mixed-slash/dot duplicates must not inflate renamed_groups: {:?}",
        renamed_groups[0]
    );
}

#[test]
fn followup_relocation_reserves_other_incoming_volume_names() {
    use super::pipeline::{commit_staged_files, norm_file_key};
    use std::collections::HashSet;
    let td = TempDir::new("reserved_sibling");
    let out = td.path().join("out");
    let stage = td.path().join("stage");
    fs::create_dir_all(&out).unwrap();
    fs::create_dir_all(&stage).unwrap();
    let active = out.join("part.part1.rar");
    fs::write(&active, b"active").unwrap();
    let protected = HashSet::from([norm_file_key(&active)]);
    for (name, data) in [
        ("part.part1.rar", "a1"),
        ("part.part2.rar", "a2"),
        ("part_2.part1.rar", "b1"),
        ("part_2.part2.rar", "b2"),
    ] {
        fs::write(stage.join(name), data).unwrap();
    }
    let stats = commit_staged_files(
        &stage,
        &out,
        ConflictPolicy::Overwrite,
        1024,
        &protected,
        &mut Vec::new(),
    )
    .unwrap();
    let mut values: Vec<_> = fs::read_dir(&out)
        .unwrap()
        .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
        .collect();
    values.sort();
    assert_eq!(
        values,
        ["a1", "a2", "active", "b1", "b2"],
        "reported {} writes",
        stats.files_committed
    );
    assert_eq!(stats.files_committed, 4);
    assert_eq!(fs::read_to_string(out.join("part_2.part1.rar")).unwrap(), "b1");
    assert_eq!(fs::read_to_string(out.join("part_2.part2.rar")).unwrap(), "b2");
    assert_eq!(fs::read_to_string(out.join("part_3.part1.rar")).unwrap(), "a1");
    assert_eq!(fs::read_to_string(out.join("part_3.part2.rar")).unwrap(), "a2");
}

#[test]
fn relocation_reserves_normal_files_zipold_and_errors_on_suffix_exhaustion() {
    use super::pipeline::{
        commit_staged_files, compute_volume_group_relocations_with_limit, norm_file_key,
        unique_file_path_not_in_with_limit,
    };
    use std::collections::HashSet;

    // 1) Normal files: protected foo.txt + incoming foo.txt and foo_2.txt -> both survive
    let td = TempDir::new("reserved_normal");
    let out = td.path().join("out");
    let stage = td.path().join("stage");
    fs::create_dir_all(&out).unwrap();
    fs::create_dir_all(&stage).unwrap();
    fs::write(out.join("foo.txt"), b"active").unwrap();
    fs::write(stage.join("foo.txt"), b"incoming-1").unwrap();
    fs::write(stage.join("foo_2.txt"), b"incoming-2").unwrap();
    let prot = HashSet::from([norm_file_key(&out.join("foo.txt"))]);
    let stats = commit_staged_files(
        &stage,
        &out,
        ConflictPolicy::Overwrite,
        1024,
        &prot,
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(stats.files_committed, 2);
    assert_eq!(fs::read(out.join("foo.txt")).unwrap(), b"active");
    assert_eq!(fs::read(out.join("foo_2.txt")).unwrap(), b"incoming-2");
    assert_eq!(fs::read(out.join("foo_3.txt")).unwrap(), b"incoming-1");

    // 2) Rename policy with preexisting unprotected file + incoming _2 sibling
    let out_r = td.path().join("out_rename");
    let stg_r = td.path().join("stg_rename");
    fs::create_dir_all(&out_r).unwrap();
    fs::create_dir_all(&stg_r).unwrap();
    fs::write(out_r.join("doc.txt"), b"existing").unwrap();
    fs::write(stg_r.join("doc.txt"), b"new-a").unwrap();
    fs::write(stg_r.join("doc_2.txt"), b"new-b").unwrap();
    let stats_r = commit_staged_files(
        &stg_r,
        &out_r,
        ConflictPolicy::Rename,
        1024,
        &HashSet::new(),
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(stats_r.files_committed, 2);
    assert_eq!(fs::read(out_r.join("doc.txt")).unwrap(), b"existing");
    assert_eq!(fs::read(out_r.join("doc_2.txt")).unwrap(), b"new-b");
    assert_eq!(fs::read(out_r.join("doc_3.txt")).unwrap(), b"new-a");

    // 3) ZipOld group colliding with an incoming normal file pack_2.zip
    let out_z = td.path().join("out_zipold_mix");
    let stg_z = td.path().join("stg_zipold_mix");
    fs::create_dir_all(&out_z).unwrap();
    fs::create_dir_all(&stg_z).unwrap();
    fs::write(out_z.join("pack.zip"), b"active-pack").unwrap();
    fs::write(stg_z.join("pack.zip"), b"vol-head").unwrap();
    fs::write(stg_z.join("pack.z01"), b"vol-1").unwrap();
    fs::write(stg_z.join("pack_2.zip"), b"other-zip").unwrap();
    let prot_z = HashSet::from([norm_file_key(&out_z.join("pack.zip"))]);
    let stats_z = commit_staged_files(
        &stg_z,
        &out_z,
        ConflictPolicy::Overwrite,
        1024,
        &prot_z,
        &mut Vec::new(),
    )
    .unwrap();
    assert_eq!(stats_z.files_committed, 3);
    assert_eq!(fs::read(out_z.join("pack.zip")).unwrap(), b"active-pack");
    assert_eq!(fs::read(out_z.join("pack_2.zip")).unwrap(), b"other-zip");
    assert_eq!(fs::read(out_z.join("pack_3.zip")).unwrap(), b"vol-head");
    assert_eq!(fs::read(out_z.join("pack_3.z01")).unwrap(), b"vol-1");

    // 4) Exhausting suffix candidates returns Err instead of silently falling back to colliding target
    let mut reserved_exhaust = HashSet::from([
        norm_file_key(&out.join("foo.txt")),
        norm_file_key(&out.join("foo_2.txt")),
    ]);
    let err_single = unique_file_path_not_in_with_limit(
        &out.join("foo.txt"),
        &prot,
        &mut reserved_exhaust,
        2,
    );
    assert!(err_single.is_err(), "exhausted single-file suffix must return Err");

    let dir_files = vec![
        (td.path().join("s1"), out.join("part.part1.rar")),
        (td.path().join("s2"), out.join("part.part2.rar")),
    ];
    let prot_vol = HashSet::from([norm_file_key(&out.join("part.part1.rar"))]);
    let mut reserved_vol = HashSet::from([
        norm_file_key(&out.join("part.part1.rar")),
        norm_file_key(&out.join("part.part2.rar")),
        norm_file_key(&out.join("part_2.part1.rar")),
    ]);
    let err_vol = compute_volume_group_relocations_with_limit(
        &dir_files,
        ConflictPolicy::Overwrite,
        &prot_vol,
        &mut reserved_vol,
        2,
    );
    assert!(err_vol.is_err(), "exhausted volume-group suffix must return Err");
}

#[test]
fn followup_inner_cancellation_is_not_successful_resume() {
    let td = TempDir::new("cancel_inner");
    let src = td.path().join("pending.zip");
    let leaf = build_test_zip(&[("done.txt", b"payload")], None, false);
    let outer = build_test_zip(&[("inner.zip", &leaf)], None, false);
    fs::write(&src, &outer).unwrap();
    let mut req = default_req(&src, Some(td.path()));
    req.reuse_exact_out_dir = true;
    req.delete_source_on_success = true;
    let cancelled = AtomicBool::new(false);
    let result = extract_universal(
        &src,
        &req,
        &UnpackSettings::default(),
        &audit_zip_engines(),
        &[],
        1,
        1,
        "cancel-inner",
        &cancelled,
        |progress| {
            if progress.depth == 2 && progress.stage == "extract" {
                cancelled.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        },
    );
    assert!(cancelled.load(std::sync::atomic::Ordering::Relaxed));
    let retained = fs::read(&src).ok().as_ref() == Some(&outer);
    assert!(
        result.cancelled && !result.ok && retained,
        "cancel requested: cancelled={}, ok={}, source intact={retained}, inner={}, extracted={}",
        result.cancelled,
        result.ok,
        td.path().join("inner.zip").is_file(),
        td.path().join("done.txt").is_file()
    );
    assert_eq!(result.layers, 1);
    assert_eq!(result.files, 1);
    assert!(td.path().join("inner.zip").is_file(), "depth-1 partial inner archive should remain");
    assert!(!td.path().join("done.txt").is_file(), "cancelled depth-2 must not commit");
}

#[test]
fn cancellation_depth1_multi_item_and_priority_over_inner_paused() {
    // 1) Depth-1 cancel preserves source and removes empty newly-created output dir
    let td1 = TempDir::new("cancel_d1");
    let src1 = td1.path().join("single.zip");
    let out1 = td1.path().join("out_new");
    let bytes1 = build_test_zip(&[("a.txt", b"hello")], None, false);
    fs::write(&src1, &bytes1).unwrap();
    let mut req1 = default_req(&src1, Some(&out1));
    req1.delete_source_on_success = true;
    let cancel1 = AtomicBool::new(false);
    let res1 = extract_universal(
        &src1,
        &req1,
        &UnpackSettings::default(),
        &audit_zip_engines(),
        &[],
        1,
        1,
        "cancel-d1",
        &cancel1,
        |p| {
            if p.depth == 1 && p.stage == "extract" {
                cancel1.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        },
    );
    assert!(res1.cancelled && !res1.ok);
    assert_eq!(res1.layers, 0);
    assert_eq!(fs::read(&src1).unwrap(), bytes1, "depth-1 cancel must keep source");
    assert!(!out1.exists(), "empty newly-created output dir should be cleaned up");

    // 2) Depth-2 has both an encrypted inner zip (would set inner_paused) and a second inner zip where cancel fires:
    //    cancelled MUST take precedence over inner_paused, and neither outer src nor inner zips are deleted.
    let td2 = TempDir::new("cancel_over_paused");
    let src2 = td2.path().join("outer.zip");
    let enc_inner = build_test_zip(&[("secret.txt", b"secret")], Some("right-pw"), false);
    let plain_inner = build_test_zip(&[("plain.txt", b"plain")], None, false);
    let outer2 = build_test_zip(
        &[("01_enc.zip", &enc_inner), ("02_plain.zip", &plain_inner)],
        None,
        false,
    );
    fs::write(&src2, &outer2).unwrap();
    let mut req2 = default_req(&src2, Some(td2.path()));
    req2.reuse_exact_out_dir = true;
    req2.delete_source_on_success = true;
    let cancel2 = AtomicBool::new(false);
    let res2 = extract_universal(
        &src2,
        &req2,
        &UnpackSettings::default(),
        &audit_zip_engines(),
        &[],
        1,
        1,
        "cancel-over-paused",
        &cancel2,
        |p| {
            if p.depth == 2 && p.file_name == "02_plain.zip" && p.stage == "extract" {
                cancel2.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        },
    );
    assert!(cancel2.load(std::sync::atomic::Ordering::Relaxed));
    assert!(res2.cancelled, "cancelled must be true: {res2:?}");
    assert!(!res2.ok);
    assert!(!res2.inner_paused, "cancelled must take precedence over inner_paused");
    assert!(!res2.needs_password, "cancelled must clear needs_password");
    assert!(res2.pending_password_paths.is_empty());
    assert_eq!(res2.layers, 1);
    assert_eq!(fs::read(&src2).unwrap(), outer2, "outer archive must remain intact");
    assert!(td2.path().join("01_enc.zip").is_file());
    assert!(td2.path().join("02_plain.zip").is_file());

    // 3) Depth-2 has two plain inner zips: first succeeds, second cancels -> first inner zip must NOT be deleted as consumed_inner
    let td3 = TempDir::new("cancel_mid_layer");
    let src3 = td3.path().join("outer_mid.zip");
    let first_inner = build_test_zip(&[("one.txt", b"one")], None, false);
    let second_inner = build_test_zip(&[("two.txt", b"two")], None, false);
    let outer3 = build_test_zip(
        &[("01_first.zip", &first_inner), ("02_second.zip", &second_inner)],
        None,
        false,
    );
    fs::write(&src3, &outer3).unwrap();
    let mut req3 = default_req(&src3, Some(td3.path()));
    req3.reuse_exact_out_dir = true;
    req3.delete_source_on_success = true;
    let cancel3 = AtomicBool::new(false);
    let res3 = extract_universal(
        &src3,
        &req3,
        &UnpackSettings::default(),
        &audit_zip_engines(),
        &[],
        1,
        1,
        "cancel-mid-layer",
        &cancel3,
        |p| {
            if p.depth == 2 && p.file_name == "02_second.zip" && p.stage == "extract" {
                cancel3.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        },
    );
    assert!(cancel3.load(std::sync::atomic::Ordering::Relaxed));
    assert!(res3.cancelled && !res3.ok);
    assert_eq!(fs::read(&src3).unwrap(), outer3, "outer archive must remain intact");
    assert!(
        td3.path().join("01_first.zip").is_file(),
        "mid-layer cancellation must skip consumed_inner deletion"
    );
    assert!(td3.path().join("one.txt").is_file());
    assert!(!td3.path().join("two.txt").is_file());
}

#[test]
fn audit24_resume_keeps_the_outer_input_in_shared_output() {
    let td = TempDir::new("resume_root");
    let dir = td.path();
    let root = dir.join("game.zip");
    let nested = build_test_zip(&[("done.txt", b"ok")], None, false);
    let pending = build_test_zip(&[("game.zip", &nested)], Some("fixture"), false);
    let outer = build_test_zip(&[("part.zip", &pending)], None, false);
    fs::write(&root, &outer).unwrap();
    let run = |req: &ExtractRequest| {
        super::pipeline::extract_batch_readonly(
            req, &UnpackSettings::default(), &[], "audit24", &AtomicBool::new(false), |_| {},
        )
    };
    let start = run(&default_req(&root, Some(dir)));
    let paused = &start.results[0];
    assert!(paused.inner_paused && paused.pending_password_paths.len() == 1);
    assert!(paused.resume_token.is_some());
    assert_eq!(fs::read(&root).unwrap(), outer);
    // Match resumeResultWithPassword with the existing output directory.
    let mut req = default_req(
        Path::new(&paused.pending_password_paths[0]), Some(Path::new(&paused.output_dir)),
    );
    req.manual_password = "fixture".into();
    req.reuse_exact_out_dir = true;
    req.delete_source_on_success = true;
    let resumed = run(&req);
    let done = fs::read(dir.join("done.txt")).ok();
    assert!(
        fs::read(&root).ok().as_ref() == Some(&outer),
        "original archive lost on resume: exists={}, succeeded={}, done={:?}",
        root.exists(), resumed.succeeded, done,
    );
    assert_eq!(done.as_deref(), Some(b"ok".as_slice()));
}

#[test]
fn audit24_resume_token_chains_multi_layer_and_orphaned_overwrite_preserves_existing() {
    use super::pipeline::{extract_batch_readonly_with_sessions, ResumeSessionStore};
    // 1) Explicit token chaining across 3 layers with persisted ResumeSessionStore
    let td = TempDir::new("resume_chain");
    let dir = td.path();
    let root = dir.join("game.zip");
    let layer4 = build_test_zip(&[("deep.txt", b"deep")], None, false);
    let layer3 = build_test_zip(&[("game.zip", &layer4)], Some("pw2"), false);
    let layer2 = build_test_zip(&[("layer3.zip", &layer3)], Some("pw1"), false);
    let outer = build_test_zip(&[("layer2.zip", &layer2)], None, false);
    fs::write(&root, &outer).unwrap();

    let sess_path = dir.join("sessions.json");
    let mut store = ResumeSessionStore::default();
    let s1 = extract_batch_readonly_with_sessions(
        &default_req(&root, Some(dir)),
        &UnpackSettings::default(),
        &[],
        Some(&mut store),
        "c1",
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(s1.results[0].inner_paused);
    let tok1 = s1.results[0].resume_token.clone().expect("tok1");
    store.save_atomic(&sess_path).unwrap();

    // Reload from disk to simulate app restart
    let mut store2 = ResumeSessionStore::load_or_default(&sess_path).unwrap();
    let mut req2 = default_req(
        Path::new(&s1.results[0].pending_password_paths[0]),
        Some(dir),
    );
    req2.manual_password = "pw1".into();
    req2.reuse_exact_out_dir = true;
    req2.delete_source_on_success = true;
    req2.resume_token = Some(tok1);
    let s2 = extract_batch_readonly_with_sessions(
        &req2,
        &UnpackSettings::default(),
        &[],
        Some(&mut store2),
        "c2",
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(s2.results[0].inner_paused, "expected second pause on layer3.zip");
    let tok2 = s2.results[0].resume_token.clone().expect("tok2");
    assert_eq!(fs::read(&root).unwrap(), outer);

    let mut req3 = default_req(
        Path::new(&s2.results[0].pending_password_paths[0]),
        Some(dir),
    );
    req3.manual_password = "pw2".into();
    req3.reuse_exact_out_dir = true;
    req3.delete_source_on_success = true;
    req3.resume_token = Some(tok2);
    let s3 = extract_batch_readonly_with_sessions(
        &req3,
        &UnpackSettings::default(),
        &[],
        Some(&mut store2),
        "c3",
        &AtomicBool::new(false),
        |_| {},
    );
    assert_eq!(s3.succeeded, 1);
    assert_eq!(fs::read(&root).unwrap(), outer, "outer game.zip must survive 3-layer chained resume");
    assert_eq!(fs::read(dir.join("deep.txt")).unwrap(), b"deep");

    // 2) Orphaned restart resume (empty session store) under Overwrite protects pre-existing extensionless file
    let td2 = TempDir::new("resume_orphan");
    let dir2 = td2.path();
    let existing = dir2.join("mystery_blob");
    let orig_bytes = b"pre-existing-disguised-archive-bytes";
    fs::write(&existing, orig_bytes).unwrap();
    let pending = dir2.join("pending.zip");
    let pending_bytes = build_test_zip(&[("mystery_blob", b"replacement")], None, false);
    fs::write(&pending, &pending_bytes).unwrap();

    let mut empty_store = ResumeSessionStore::default();
    let mut orphan_req = default_req(&pending, Some(dir2));
    orphan_req.conflict = ConflictPolicy::Overwrite;
    orphan_req.reuse_exact_out_dir = true;
    orphan_req.delete_source_on_success = true;
    let orphan_res = extract_batch_readonly_with_sessions(
        &orphan_req,
        &UnpackSettings::default(),
        &[],
        Some(&mut empty_store),
        "orphan",
        &AtomicBool::new(false),
        |_| {},
    );
    assert_eq!(orphan_res.succeeded, 1);
    assert_eq!(fs::read(&existing).unwrap(), orig_bytes, "orphaned resume must not overwrite existing file");
    assert_eq!(fs::read(dir2.join("mystery_blob_2")).unwrap(), b"replacement");
}

#[cfg(windows)]
#[test]
fn audit24_recursive_cleanup_never_consumes_an_unselected_volume_head() {
    use super::engines::EngineKind;
    let td = TempDir::new("old_head");
    let dir = td.path();
    let src = dir.join("bundle.zip");
    let out = dir.join("out");
    fs::create_dir_all(&out).unwrap();
    let head = out.join("chapter.zip");
    let original = build_test_zip(&[("old.txt", b"old content")], None, false);
    fs::write(&head, &original).unwrap();
    fs::write(&src, build_test_zip(&[("chapter.z01", b"new part")], None, false)).unwrap();
    let settings = UnpackSettings::default();
    let engines: Vec<_> = resolve_engines(&settings).into_iter()
        .filter(|e| matches!(e.kind, EngineKind::Bsdtar | EngineKind::BuiltinZip))
        .collect();
    assert!(engines.iter().any(|e| e.available && e.kind == EngineKind::Bsdtar),
            "requires Windows bsdtar");
    let mut req = default_req(&src, Some(&out));
    req.conflict = ConflictPolicy::Skip;
    let result = extract_universal(
        &src, &req, &settings, &engines, &[], 1, 1, "audit24", &AtomicBool::new(false), |_| {},
    );
    assert!(result.ok, "{}", result.message);
    assert!(
        fs::read(&head).ok().as_ref() == Some(&original) && !out.join("old.txt").exists(),
        "pre-existing archive joined recursion: exists={}, extracted={}, layers={}",
        head.exists(), out.join("old.txt").exists(), result.layers,
    );
}

#[test]
fn audit24_reverse_recursive_zip_ignores_preexisting_z01() {
    let td = TempDir::new("reverse_z01");
    let dir = td.path();
    let src = dir.join("bundle.zip");
    let out = dir.join("out");
    fs::create_dir_all(&out).unwrap();
    let old_part = out.join("chapter.z01");
    let old_bytes = b"pre-existing-split-part";
    fs::write(&old_part, old_bytes).unwrap();
    let inner_zip = build_test_zip(&[("fresh.txt", b"fresh payload")], None, false);
    fs::write(&src, build_test_zip(&[("chapter.zip", &inner_zip)], None, false)).unwrap();
    let mut req = default_req(&src, Some(&out));
    req.conflict = ConflictPolicy::Skip;
    let result = extract_universal(
        &src, &req, &UnpackSettings::default(), &audit_zip_engines(), &[],
        1, 1, "audit24_rev", &AtomicBool::new(false), |_| {},
    );
    assert!(result.ok, "{}", result.message);
    assert_eq!(fs::read(&old_part).unwrap(), old_bytes, "pre-existing .z01 must remain untouched");
    assert_eq!(fs::read(out.join("fresh.txt")).unwrap(), b"fresh payload");
}

#[cfg(windows)]
#[test]
fn audit24_failed_overwrite_keeps_the_existing_destination() {
    use std::os::windows::fs::OpenOptionsExt;
    let td = TempDir::new("locked_stage");
    let stage = td.path().join("stage");
    let out = td.path().join("out");
    fs::create_dir_all(&stage).unwrap();
    fs::create_dir_all(&out).unwrap();
    fs::write(stage.join("data.txt"), b"new").unwrap();
    fs::write(out.join("data.txt"), b"previous").unwrap();
    let _locked = fs::OpenOptions::new().read(true).share_mode(0)
        .open(stage.join("data.txt")).unwrap();
    let result = super::pipeline::commit_staged_files(
        &stage, &out, ConflictPolicy::Overwrite, 1024, &Default::default(), &mut Vec::new(),
    );
    let bytes = fs::read(out.join("data.txt")).ok();
    assert_eq!(bytes.as_deref(), Some(b"previous".as_slice()),
               "failed write lost previous file, error={:?}", result.err());
}

#[cfg(windows)]
#[test]
fn audit24_readonly_overwrite_and_temp_copy_cleanup() {
    use std::os::windows::fs::OpenOptionsExt;
    let td = TempDir::new("readonly_overwrite");
    let stage = td.path().join("stage");
    let out = td.path().join("out");
    fs::create_dir_all(&stage).unwrap();
    fs::create_dir_all(&out).unwrap();
    let dst = out.join("data.txt");
    let src = stage.join("data.txt");
    fs::write(&dst, b"previous-ro").unwrap();
    let mut perms = fs::metadata(&dst).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&dst, perms).unwrap();
    fs::write(&src, b"replacement").unwrap();

    // 1) Locked stage file: both content and readonly attribute must be preserved
    {
        let _locked = fs::OpenOptions::new().read(true).share_mode(0)
            .open(&src).unwrap();
        let res = super::pipeline::commit_staged_files(
            &stage, &out, ConflictPolicy::Overwrite, 1024, &Default::default(), &mut Vec::new(),
        );
        assert!(res.is_err());
        assert_eq!(fs::read(&dst).unwrap(), b"previous-ro");
        assert!(fs::metadata(&dst).unwrap().permissions().readonly(), "readonly attribute must be restored on failure");
    }

    // 2) Unlocked stage file: atomic replacement succeeds even over readonly destination
    let res = super::pipeline::commit_staged_files(
        &stage, &out, ConflictPolicy::Overwrite, 1024, &Default::default(), &mut Vec::new(),
    );
    assert!(res.is_ok(), "{:?}", res.err());
    assert_eq!(fs::read(&dst).unwrap(), b"replacement");

    // 3) Temp-copy failure cleans up temp file and preserves destination
    let missing_src = stage.join("missing.txt");
    let copy_err = super::pipeline::copy_file_to_temp_and_replace(&missing_src, &dst, true);
    assert!(copy_err.is_err());
    assert_eq!(fs::read(&dst).unwrap(), b"replacement");
    let leftover_temps: Vec<_> = fs::read_dir(&out).unwrap().flatten()
        .filter(|e| e.file_name().to_string_lossy().contains(".okm_replace_"))
        .collect();
    assert!(leftover_temps.is_empty(), "temp file leaked on copy failure: {leftover_temps:?}");
}

#[test]
fn audit24_rename_keeps_both_same_name_zip_members_or_preserves_source() {
    let td = TempDir::new("duplicate_entries");
    let dir = td.path();
    let src = dir.join("part.zip");
    let data = build_test_zip(&[("note.txt", b"first"), ("note.txt", b"second")], None, false);
    fs::write(&src, &data).unwrap();
    let mut req = default_req(&src, Some(dir));
    req.conflict = ConflictPolicy::Rename;
    req.reuse_exact_out_dir = true;
    req.delete_source_on_success = true;
    let r = extract_universal(
        &src, &req, &UnpackSettings::default(), &audit_zip_engines(), &[],
        1, 1, "audit24", &AtomicBool::new(false), |_| {},
    );
    let contents: Vec<_> = fs::read_dir(dir).unwrap().flatten()
        .filter_map(|p| fs::read(p.path()).ok()).collect();
    assert!(
        contents.contains(&data)
            || (contents.contains(&b"first".to_vec()) && contents.contains(&b"second".to_vec())),
        "duplicate lost: source={}, ok={}, files={}, skipped={}, contents={contents:?}",
        src.exists(), r.ok, r.files, r.skipped_conflicts,
    );
}

#[test]
fn audit24_duplicate_zip_members_rename_skip_and_overwrite_semantics() {
    // 1) Rename: note.txt + note.txt + note_2.txt keeps all 3 with exact bytes
    let td1 = TempDir::new("dup_rename_3");
    let src1 = td1.path().join("tri.zip");
    let out1 = td1.path().join("out");
    fs::write(
        &src1,
        build_test_zip(
            &[
                ("note.txt", b"first"),
                ("note.txt", b"second"),
                ("note_2.txt", b"explicit"),
            ],
            None,
            false,
        ),
    )
    .unwrap();
    let mut req1 = default_req(&src1, Some(&out1));
    req1.conflict = ConflictPolicy::Rename;
    let r1 = extract_universal(
        &src1, &req1, &UnpackSettings::default(), &audit_zip_engines(), &[],
        1, 1, "dup1", &AtomicBool::new(false), |_| {},
    );
    assert!(r1.ok, "{}", r1.message);
    assert_eq!(fs::read(out1.join("note.txt")).unwrap(), b"first");
    assert_eq!(fs::read(out1.join("note_2.txt")).unwrap(), b"explicit");
    assert_eq!(fs::read(out1.join("note_3.txt")).unwrap(), b"second");

    // 2) Skip: Note.txt + note.txt keeps first copy, increments skipped_conflicts, preserves source
    let td2 = TempDir::new("dup_skip_case");
    let src2 = td2.path().join("case.zip");
    let out2 = td2.path().join("out");
    let data2 = build_test_zip(&[("Note.txt", b"first"), ("note.txt", b"second")], None, false);
    fs::write(&src2, &data2).unwrap();
    let mut req2 = default_req(&src2, Some(&out2));
    req2.conflict = ConflictPolicy::Skip;
    req2.delete_source_on_success = true;
    let r2 = extract_universal(
        &src2, &req2, &UnpackSettings::default(), &audit_zip_engines(), &[],
        1, 1, "dup2", &AtomicBool::new(false), |_| {},
    );
    assert!(r2.ok, "{}", r2.message);
    assert_eq!(r2.skipped_conflicts, 1);
    assert_eq!(fs::read(out2.join("Note.txt")).unwrap(), b"first");
    assert_eq!(fs::read(&src2).unwrap(), data2, "source must be preserved on Skip duplicate");

    // 3) Overwrite: note.txt + note.txt keeps second copy, logs warning, preserves source
    let td3 = TempDir::new("dup_overwrite");
    let src3 = td3.path().join("ov.zip");
    let out3 = td3.path().join("out");
    let data3 = build_test_zip(&[("note.txt", b"first"), ("note.txt", b"second")], None, false);
    fs::write(&src3, &data3).unwrap();
    let mut req3 = default_req(&src3, Some(&out3));
    req3.conflict = ConflictPolicy::Overwrite;
    req3.delete_source_on_success = true;
    let r3 = extract_universal(
        &src3, &req3, &UnpackSettings::default(), &audit_zip_engines(), &[],
        1, 1, "dup3", &AtomicBool::new(false), |_| {},
    );
    assert!(r3.ok, "{}", r3.message);
    assert_eq!(fs::read(out3.join("note.txt")).unwrap(), b"second");
    assert_eq!(fs::read(&src3).unwrap(), data3, "source must be preserved on Overwrite duplicate");
    assert!(r3.logs.iter().any(|l| l.contains("重名")), "logs should warn about duplicate: {:?}", r3.logs);
    assert!(
        r3.message.contains("重名"),
        "result message should mention duplicate retention reason: {}",
        r3.message
    );
}

#[test]
fn audit24_resume_protects_pending_sibling_inner_archive() {
    use super::pipeline::{extract_batch_readonly_with_sessions, ResumeSessionStore};
    let td = TempDir::new("resume_sibling_pending");
    let dir = td.path();
    let root = dir.join("game.zip");
    let fake_p2 = build_test_zip(&[("bad.txt", b"bad")], None, false);
    let p1 = build_test_zip(&[("part2.zip", &fake_p2), ("p1.txt", b"ok1")], Some("pw1"), false);
    let p2 = build_test_zip(&[("p2.txt", b"ok2")], Some("pw2"), false);
    let outer = build_test_zip(&[("part1.zip", &p1), ("part2.zip", &p2)], None, false);
    fs::write(&root, &outer).unwrap();

    let mut store = ResumeSessionStore::default();
    let start = extract_batch_readonly_with_sessions(
        &default_req(&root, Some(dir)),
        &UnpackSettings::default(),
        &[],
        Some(&mut store),
        "sib0",
        &AtomicBool::new(false),
        |_| {},
    );
    let paused = &start.results[0];
    assert!(paused.inner_paused && paused.pending_password_paths.len() == 2);
    let tok = paused.resume_token.clone().expect("token");
    let p1_path = paused
        .pending_password_paths
        .iter()
        .find(|p| p.ends_with("part1.zip"))
        .cloned()
        .expect("part1 pending");
    let p2_path = paused
        .pending_password_paths
        .iter()
        .find(|p| p.ends_with("part2.zip"))
        .cloned()
        .expect("part2 pending");
    let orig_p2_bytes = fs::read(&p2_path).unwrap();

    // Resume ONLY part1.zip while part2.zip is still pending.
    let mut r1_req = default_req(Path::new(&p1_path), Some(dir));
    r1_req.manual_password = "pw1".into();
    r1_req.conflict = ConflictPolicy::Overwrite;
    r1_req.reuse_exact_out_dir = true;
    r1_req.delete_source_on_success = true;
    r1_req.resume_token = Some(tok.clone());
    let r1 = extract_batch_readonly_with_sessions(
        &r1_req,
        &UnpackSettings::default(),
        &[],
        Some(&mut store),
        "sib1",
        &AtomicBool::new(false),
        |_| {},
    );
    assert_eq!(r1.succeeded, 1);
    assert_eq!(fs::read(&p2_path).unwrap(), orig_p2_bytes, "still-pending sibling part2.zip must survive part1 resume");
    assert_eq!(fs::read(dir.join("p1.txt")).unwrap(), b"ok1");

    // Resume part2.zip afterwards with the same token; session should now complete cleanly.
    let mut r2_req = default_req(Path::new(&p2_path), Some(dir));
    r2_req.manual_password = "pw2".into();
    r2_req.conflict = ConflictPolicy::Overwrite;
    r2_req.reuse_exact_out_dir = true;
    r2_req.delete_source_on_success = true;
    r2_req.resume_token = Some(tok);
    let r2 = extract_batch_readonly_with_sessions(
        &r2_req,
        &UnpackSettings::default(),
        &[],
        Some(&mut store),
        "sib2",
        &AtomicBool::new(false),
        |_| {},
    );
    assert_eq!(r2.succeeded, 1);
    assert_eq!(fs::read(dir.join("p2.txt")).unwrap(), b"ok2");
    assert!(store.sessions.is_empty(), "session should be removed once all pending paths finish");
    assert_eq!(fs::read(&root).unwrap(), outer);
}

#[test]
fn review24_wrong_password_retry_retains_outer_archive() {
    use super::pipeline::{extract_batch_readonly_with_sessions, ResumeSessionStore};
    let temp = TempDir::new("retry_outer");
    let dir = temp.path();
    let root = dir.join("game.zip");
    let leaf = build_test_zip(&[("done.txt", b"ok")], None, false);
    let inner = build_test_zip(&[("game.zip", &leaf)], Some("fixture"), false);
    let original = build_test_zip(&[("part.zip", &inner)], None, false);
    fs::write(&root, &original).unwrap();
    let mut sessions = ResumeSessionStore::default();
    let mut run = |req: &ExtractRequest| {
        extract_batch_readonly_with_sessions(
            req, &UnpackSettings::default(), &[], Some(&mut sessions),
            "retry", &AtomicBool::new(false), |_| {},
        ).results.remove(0)
    };
    let first = run(&default_req(&root, Some(dir)));
    assert!(first.inner_paused && first.resume_token.is_some());

    // Mirror resumeResultWithPassword for a custom shared output, subfolder off.
    let retry = |r: &super::pipeline::SingleExtractResult, password: &str| {
        let mut req = default_req(Path::new(&r.src_path), Some(dir));
        req.manual_password = password.into();
        if r.inner_paused && !r.pending_password_paths.is_empty() {
            req.paths = r.pending_password_paths.clone();
            req.out_root = Some(r.output_dir.clone());
            req.reuse_exact_out_dir = true;
            req.delete_source_on_success = true;
            req.resume_token = r.resume_token.clone();
        }
        req
    };
    let rejected = run(&retry(&first, "wrong"));
    assert!(rejected.needs_password);
    assert_eq!(fs::read(&root).unwrap(), original);
    let last = run(&retry(&rejected, "fixture"));
    assert!(last.ok && fs::read(dir.join("done.txt")).unwrap() == b"ok");
    assert!(
        fs::read(&root).ok().as_ref() == Some(&original),
        "successful retry lost outer input: exists={}, inner_paused={}, token={:?}",
        root.exists(), rejected.inner_paused, rejected.resume_token,
    );
}

#[test]
fn review24_two_wrong_passwords_then_right_valid_and_orphaned_session() {
    use super::pipeline::{extract_batch_readonly_with_sessions, ResumeSessionStore};
    for clear_session in [false, true] {
        let temp = TempDir::new(if clear_session { "retry_orphan" } else { "retry_two_wrong" });
        let dir = temp.path();
        let root = dir.join("game.zip");
        let leaf = build_test_zip(&[("done.txt", b"ok")], None, false);
        let inner = build_test_zip(&[("game.zip", &leaf)], Some("fixture"), false);
        let original = build_test_zip(&[("part.zip", &inner)], None, false);
        fs::write(&root, &original).unwrap();
        let mut sessions = ResumeSessionStore::default();
        let run = |sessions: &mut ResumeSessionStore, req: &ExtractRequest| {
            extract_batch_readonly_with_sessions(
                req,
                &UnpackSettings::default(),
                &[],
                Some(sessions),
                "retry2",
                &AtomicBool::new(false),
                |_| {},
            )
            .results
            .remove(0)
        };
        let first = run(&mut sessions, &default_req(&root, Some(dir)));
        assert!(first.inner_paused && first.resume_token.is_some());
        if clear_session {
            sessions.sessions.clear();
        }
        let build_retry = |r: &super::pipeline::SingleExtractResult, password: &str| {
            let mut req = default_req(Path::new(&r.src_path), Some(dir));
            req.manual_password = password.into();
            assert!(r.inner_paused && !r.pending_password_paths.is_empty());
            req.paths = r.pending_password_paths.clone();
            req.out_root = Some(r.output_dir.clone());
            req.reuse_exact_out_dir = true;
            req.delete_source_on_success = true;
            req.resume_token = r.resume_token.clone();
            req
        };
        let bad1 = run(&mut sessions, &build_retry(&first, "bad1"));
        assert!(bad1.needs_password && bad1.inner_paused);
        assert_eq!(bad1.resume_token, first.resume_token);
        assert_eq!(fs::read(&root).unwrap(), original);

        let bad2 = run(&mut sessions, &build_retry(&bad1, "bad2"));
        assert!(bad2.needs_password && bad2.inner_paused);
        assert_eq!(bad2.resume_token, first.resume_token);
        assert_eq!(fs::read(&root).unwrap(), original);

        let good = run(&mut sessions, &build_retry(&bad2, "fixture"));
        assert!(good.ok, "clear_session={clear_session}: {}", good.message);
        assert_eq!(fs::read(dir.join("done.txt")).unwrap(), b"ok");
        assert_eq!(
            fs::read(&root).unwrap(),
            original,
            "outer archive lost with clear_session={clear_session}"
        );
    }
}

#[test]
fn review24_resume_preserves_pending_files_from_other_results_in_batch() {
    use super::pipeline::{extract_batch_readonly_with_sessions, ResumeSessionStore};
    let temp = TempDir::new("resume_cross_result");
    let dir = temp.path();
    let a = dir.join("a.zip");
    let b = dir.join("b.zip");
    let nested = build_test_zip(&[("from_a.txt", b"one")], None, false);
    let part_a = build_test_zip(&[("pending_b.zip", &nested)], Some("fixture"), false);
    let part_b = build_test_zip(&[("from_b.txt", b"two")], Some("other"), false);
    fs::write(&a, build_test_zip(&[("pending_a.zip", &part_a)], None, false)).unwrap();
    fs::write(&b, build_test_zip(&[("pending_b.zip", &part_b)], None, false)).unwrap();
    let mut sessions = ResumeSessionStore::default();
    let mut run = |req: &ExtractRequest| {
        extract_batch_readonly_with_sessions(
            req, &UnpackSettings::default(), &[], Some(&mut sessions),
            "cross-result", &AtomicBool::new(false), |_| {},
        )
    };
    let mut req = default_req(&a, Some(dir));
    req.paths.push(b.display().to_string());
    let first = run(&req);
    assert_eq!(first.results.len(), 2);
    assert!(first.results.iter().all(|r| r.inner_paused));
    let paused = first.results.iter().find(|r| r.src_path == a.display().to_string()).unwrap();
    let pending_b = dir.join("pending_b.zip");
    assert_eq!(fs::read(&pending_b).unwrap(), part_b);
    let mut resume = default_req(Path::new(&paused.pending_password_paths[0]), Some(dir));
    resume.manual_password = "fixture".into();
    resume.reuse_exact_out_dir = true;
    resume.delete_source_on_success = true;
    resume.resume_token = paused.resume_token.clone();
    let last = run(&resume);
    assert_eq!(last.succeeded, 1);
    assert!(
        fs::read(&pending_b).ok().as_ref() == Some(&part_b),
        "resuming a.zip lost pending_b.zip: exists={}, b.zip still present={}",
        pending_b.exists(), b.exists(),
    );
}

#[test]
fn review24_fresh_extract_protects_other_session_pending_and_repause_does_not_leak_it() {
    use super::pipeline::{extract_batch_readonly_with_sessions, norm_file_key, ResumeSessionStore};
    let temp = TempDir::new("cross_session_dynamic");
    let dir = temp.path();
    let b = dir.join("b.zip");
    let part_b = build_test_zip(&[("from_b.txt", b"two")], Some("pw_b"), false);
    fs::write(&b, build_test_zip(&[("pending_b.zip", &part_b)], None, false)).unwrap();

    let mut sessions = ResumeSessionStore::default();
    let run = |sessions: &mut ResumeSessionStore, req: &ExtractRequest| {
        extract_batch_readonly_with_sessions(
            req,
            &UnpackSettings::default(),
            &[],
            Some(sessions),
            "dyn",
            &AtomicBool::new(false),
            |_| {},
        )
    };
    let res_b = run(&mut sessions, &default_req(&b, Some(dir)));
    assert!(res_b.results[0].inner_paused);
    let pending_b = dir.join("pending_b.zip");
    let pending_b_key = norm_file_key(&pending_b);
    assert_eq!(fs::read(&pending_b).unwrap(), part_b);

    // 1) Fresh non-resume extraction containing a file named pending_b.zip must NOT clobber Session B's pending file.
    let c = dir.join("c.zip");
    let c_inner = build_test_zip(&[("from_c.txt", b"three")], None, false);
    fs::write(&c, build_test_zip(&[("pending_b.zip", &c_inner)], None, false)).unwrap();
    let mut c_req = default_req(&c, Some(dir));
    c_req.conflict = ConflictPolicy::Overwrite;
    c_req.reuse_exact_out_dir = false;
    let res_c = run(&mut sessions, &c_req);
    assert_eq!(res_c.succeeded, 1);
    assert_eq!(fs::read(&pending_b).unwrap(), part_b);

    // 2) Multi-layer re-pause of Session A must protect pending_b.zip dynamically,
    //    WITHOUT baking pending_b.zip into Session A's new child session's protected_paths.
    let a = dir.join("a.zip");
    let leaf_a = build_test_zip(&[("done_a.txt", b"ok_a")], Some("pw_a2"), false);
    let mid_a = build_test_zip(
        &[("pending_b.zip", &leaf_a)],
        Some("pw_a1"),
        false,
    );
    fs::write(&a, build_test_zip(&[("pending_a.zip", &mid_a)], None, false)).unwrap();
    let res_a1 = run(&mut sessions, &default_req(&a, Some(dir)));
    assert!(res_a1.results[0].inner_paused);
    let tok_a1 = res_a1.results[0].resume_token.clone().unwrap();

    let mut resume_a1 = default_req(Path::new(&res_a1.results[0].pending_password_paths[0]), Some(dir));
    resume_a1.manual_password = "pw_a1".into();
    resume_a1.conflict = ConflictPolicy::Overwrite;
    resume_a1.reuse_exact_out_dir = true;
    resume_a1.delete_source_on_success = true;
    resume_a1.resume_token = Some(tok_a1);
    let res_a2 = run(&mut sessions, &resume_a1);
    assert!(res_a2.results[0].inner_paused);
    let tok_a2 = res_a2.results[0].resume_token.clone().unwrap();
    assert_eq!(fs::read(&pending_b).unwrap(), part_b);

    let child_sess = sessions
        .sessions
        .iter()
        .find(|s| s.token == tok_a2)
        .expect("child session registered");
    assert!(
        !child_sess.protected_paths.contains(&pending_b_key),
        "transient cross-session pending_b.zip leaked into child session protected_paths"
    );
}

#[cfg(windows)]
#[test]
fn review24_rename_retains_unicode_case_variants_or_source() {
    let temp = TempDir::new("unicode_members");
    let dir = temp.path();
    let src = dir.join("part.zip");
    let data = build_test_zip(
        &[("École.txt", b"first"), ("école.txt", b"second")], None, false,
    );
    fs::write(&src, &data).unwrap();
    let mut req = default_req(&src, Some(dir));
    req.conflict = ConflictPolicy::Rename;
    req.reuse_exact_out_dir = true;
    req.delete_source_on_success = true;
    let r = extract_universal(
        &src, &req, &UnpackSettings::default(), &audit_zip_engines(), &[],
        1, 1, "unicode", &AtomicBool::new(false), |_| {},
    );
    let items: Vec<_> = fs::read_dir(dir).unwrap().flatten()
        .filter_map(|e| fs::read(e.path()).ok()).collect();
    assert!(
        items.contains(&data)
            || (items.contains(&b"first".to_vec()) && items.contains(&b"second".to_vec())),
        "lost a member: ok={}, source={}, files={}, skipped={}, first={}, second={}",
        r.ok, src.exists(), r.files, r.skipped_conflicts,
        items.contains(&b"first".to_vec()), items.contains(&b"second".to_vec()),
    );
}

#[cfg(windows)]
#[test]
fn review24_unicode_case_variants_skip_and_overwrite_policies() {
    let temp = TempDir::new("unicode_skip_overwrite");
    let data = build_test_zip(
        &[("École.txt", b"first"), ("école.txt", b"second")],
        None,
        false,
    );

    // Skip preserves first entry, counts skipped conflict, and keeps source archive.
    let skip_dir = temp.path().join("skip");
    fs::create_dir_all(&skip_dir).unwrap();
    let skip_src = skip_dir.join("part.zip");
    fs::write(&skip_src, &data).unwrap();
    let mut skip_req = default_req(&skip_src, Some(&skip_dir));
    skip_req.conflict = ConflictPolicy::Skip;
    skip_req.reuse_exact_out_dir = true;
    skip_req.delete_source_on_success = true;
    let r_skip = extract_universal(
        &skip_src,
        &skip_req,
        &UnpackSettings::default(),
        &audit_zip_engines(),
        &[],
        1,
        1,
        "unicode-skip",
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(r_skip.ok);
    assert_eq!(r_skip.skipped_conflicts, 1);
    assert!(skip_src.exists(), "Skip duplicate must retain source archive");
    assert_eq!(fs::read(skip_dir.join("École.txt")).unwrap(), b"first");

    // Overwrite keeps second entry and retains source archive.
    let ow_dir = temp.path().join("ow");
    fs::create_dir_all(&ow_dir).unwrap();
    let ow_src = ow_dir.join("part.zip");
    fs::write(&ow_src, &data).unwrap();
    let mut ow_req = default_req(&ow_src, Some(&ow_dir));
    ow_req.conflict = ConflictPolicy::Overwrite;
    ow_req.reuse_exact_out_dir = true;
    ow_req.delete_source_on_success = true;
    let r_ow = extract_universal(
        &ow_src,
        &ow_req,
        &UnpackSettings::default(),
        &audit_zip_engines(),
        &[],
        1,
        1,
        "unicode-ow",
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(r_ow.ok);
    assert!(ow_src.exists(), "Overwrite duplicate must retain source archive");
    let contents: Vec<_> = fs::read_dir(&ow_dir)
        .unwrap()
        .flatten()
        .filter_map(|e| fs::read(e.path()).ok())
        .collect();
    assert!(contents.contains(&b"second".to_vec()));
}

#[cfg(windows)]
#[test]
fn review24_trailing_dot_space_collision_under_rename() {
    let temp = TempDir::new("trailing_dot_rename");
    let dir = temp.path();
    let src = dir.join("dots.zip");
    let data = build_test_zip(
        &[("a.txt.", b"dot-first"), ("a.txt", b"plain-second")],
        None,
        false,
    );
    fs::write(&src, &data).unwrap();
    let mut req = default_req(&src, Some(dir));
    req.conflict = ConflictPolicy::Rename;
    req.reuse_exact_out_dir = true;
    req.delete_source_on_success = true;
    let r = extract_universal(
        &src,
        &req,
        &UnpackSettings::default(),
        &audit_zip_engines(),
        &[],
        1,
        1,
        "trailing-dot",
        &AtomicBool::new(false),
        |_| {},
    );
    assert!(r.ok);
    let contents: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .flatten()
        .filter_map(|e| fs::read(e.path()).ok())
        .collect();
    assert!(
        contents.contains(&b"dot-first".to_vec()) && contents.contains(&b"plain-second".to_vec()),
        "trailing dot collision lost data: files={}",
        r.files
    );
}

#[cfg(windows)]
#[test]
fn review24_move_file_preserving_destination_refuses_overwrite() {
    use super::pipeline::move_file_preserving_destination;
    let temp = TempDir::new("no_replace_move");
    let src = temp.path().join("src.txt");
    let dst = temp.path().join("dst.txt");
    fs::write(&src, b"NEW").unwrap();
    fs::write(&dst, b"EXISTING").unwrap();
    let err = move_file_preserving_destination(&src, &dst, false);
    assert!(err.is_err(), "move with overwrite_existing=false must refuse overwrite on Windows");
    assert_eq!(fs::read(&dst).unwrap(), b"EXISTING");
    assert_eq!(fs::read(&src).unwrap(), b"NEW");
}

#[test]
fn review24_seven_zip_tech_list_counts_regular_files_excluding_links() {
    use super::engines::SevenZipTechListParser;
    let mut parser = SevenZipTechListParser::default();
    let lines = [
        "----------",
        "Path = dir",
        "Folder = +",
        "",
        "Path = dir/file.txt",
        "Folder = -",
        "Size = 12",
        "",
        "Path = dir/sym.txt",
        "Folder = -",
        "Symbolic Link = file.txt",
        "",
        "Path = dir/hard.txt",
        "Folder = -",
        "Hard Link = dir/file.txt",
        "",
    ];
    for line in lines {
        parser.push_line(line);
    }
    let summary = parser.finish_summary();
    assert_eq!(summary.total_entries, 4);
    assert_eq!(summary.non_dir_non_link_entries, 1);
    assert!(summary.entries.iter().find(|e| e.path == "dir/sym.txt").unwrap().is_link);
    assert!(summary.entries.iter().find(|e| e.path == "dir/hard.txt").unwrap().is_link);
}

#[cfg(windows)]
#[test]
fn review24_zip_dir_vs_file_unicode_collision_rename_skip_overwrite() {
    use super::zip_fast::extract_zip_builtin_with_policy;
    let temp = TempDir::new("dir_file_unicode");
    let dir = temp.path();
    let src = dir.join("df.zip");
    let data = build_test_zip(&[("École/", b""), ("école", b"payload")], None, false);
    fs::write(&src, &data).unwrap();
    let cancel = AtomicBool::new(false);

    let stage_ren = dir.join("stage_ren");
    let rep_ren =
        extract_zip_builtin_with_policy(&src, &stage_ren, "", ConflictPolicy::Rename, &cancel)
            .expect("Rename should rename file colliding with existing Unicode dir");
    assert_eq!(rep_ren.files_extracted, 1);
    assert_eq!(rep_ren.internal_duplicate_names, 1);
    assert_eq!(fs::read(stage_ren.join("école_2")).unwrap(), b"payload");

    let stage_skip = dir.join("stage_skip");
    let rep_skip =
        extract_zip_builtin_with_policy(&src, &stage_skip, "", ConflictPolicy::Skip, &cancel)
            .expect("Skip should skip file colliding with existing Unicode dir");
    assert_eq!(rep_skip.files_extracted, 0);
    assert_eq!(rep_skip.skipped_conflicts, 1);
    assert_eq!(rep_skip.internal_duplicate_names, 1);

    let stage_ow = dir.join("stage_ow");
    let err_ow =
        extract_zip_builtin_with_policy(&src, &stage_ow, "", ConflictPolicy::Overwrite, &cancel);
    assert!(err_ow.is_err(), "Overwrite must refuse replacing a directory with a file");
}

#[test]
fn review24_zip_overwrite_exact_dup_logs_once() {
    use super::zip_fast::extract_zip_builtin_with_policy;
    let temp = TempDir::new("ow_log_once");
    let src = temp.path().join("dup.zip");
    let data = build_test_zip(&[("a.txt", b"first"), ("a.txt", b"second")], None, false);
    fs::write(&src, &data).unwrap();
    let stage = temp.path().join("stage");
    let rep = extract_zip_builtin_with_policy(
        &src,
        &stage,
        "",
        ConflictPolicy::Overwrite,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(rep.internal_duplicate_names, 1);
    assert_eq!(rep.duplicate_logs.len(), 1, "expected single overwrite warning, got {:?}", rep.duplicate_logs);
    assert_eq!(fs::read(stage.join("a.txt")).unwrap(), b"second");
}

#[test]
fn review24_norm_member_rel_key_matches_trailing_dot_space_and_unicode() {
    use super::zip_fast::norm_member_rel_key;
    assert_eq!(
        norm_member_rel_key("dir./École.txt. "),
        norm_member_rel_key("dir/école.txt")
    );
    assert_eq!(
        norm_member_rel_key("a\\b . \\c.txt."),
        norm_member_rel_key("a/b/c.txt")
    );
}

fn recheck24_run(
    sessions: &mut super::pipeline::ResumeSessionStore,
    req: &ExtractRequest,
) -> Vec<super::pipeline::SingleExtractResult> {
    super::pipeline::extract_batch_readonly_with_sessions(
        req, &UnpackSettings::default(), &[], Some(sessions),
        "recheck24", &AtomicBool::new(false), |_| {},
    ).results
}

fn recheck24_resume(
    paused: &super::pipeline::SingleExtractResult,
    password: &str,
) -> ExtractRequest {
    assert!(paused.inner_paused);
    let mut req = default_req(
        Path::new(&paused.pending_password_paths[0]), Some(Path::new(&paused.output_dir)),
    );
    req.paths = paused.pending_password_paths.clone();
    req.manual_password = password.into();
    req.reuse_exact_out_dir = true;
    req.delete_source_on_success = true;
    req.resume_token = paused.resume_token.clone();
    req
}

#[test]
fn recheck24_resuming_one_branch_completes_the_other_recursive_branch() {
    let temp = TempDir::new("resume_recursive_branch");
    let dir = temp.path();
    let root = dir.join("game.zip");
    let locked = build_test_zip(&[("locked.txt", b"one")], Some("fixture"), false);
    let leaf = build_test_zip(&[("leaf.txt", b"two")], None, false);
    let sibling = build_test_zip(&[("leaf.zip", &leaf)], None, false);
    fs::write(&root, build_test_zip(
        &[("locked.zip", &locked), ("sibling.zip", &sibling)], None, false,
    )).unwrap();
    let mut sessions = super::pipeline::ResumeSessionStore::default();
    let first = recheck24_run(&mut sessions, &default_req(&root, Some(dir))).remove(0);
    let req = recheck24_resume(&first, "fixture");
    let last = recheck24_run(&mut sessions, &req);
    assert!(last.iter().all(|r| r.ok));
    assert_eq!(fs::read(dir.join("locked.txt")).unwrap(), b"one");
    assert_eq!(
        fs::read(dir.join("leaf.txt")).ok().as_deref(), Some(b"two".as_slice()),
        "sibling branch stranded: leaf.zip exists={}, paths={:?}",
        dir.join("leaf.zip").exists(), req.paths,
    );
}

#[test]
fn recheck24_paused_branch_stays_protected_while_sibling_branch_recurses() {
    let temp = TempDir::new("paused_branch_protected");
    let dir = temp.path();
    let root = dir.join("game.zip");
    let locked = build_test_zip(&[("locked.txt", b"secret")], Some("fixture"), false);
    let decoy = build_test_zip(&[("decoy.txt", b"wrong")], None, false);
    let leaf = build_test_zip(&[("locked.zip", &decoy), ("leaf.txt", b"two")], None, false);
    let sibling = build_test_zip(&[("leaf.zip", &leaf)], None, false);
    fs::write(&root, build_test_zip(
        &[("locked.zip", &locked), ("sibling.zip", &sibling)], None, false,
    )).unwrap();
    let mut sessions = super::pipeline::ResumeSessionStore::default();
    let first = recheck24_run(&mut sessions, &default_req(&root, Some(dir))).remove(0);
    assert!(first.inner_paused);
    assert_eq!(fs::read(dir.join("locked.zip")).unwrap(), locked);
    assert_eq!(fs::read(dir.join("leaf.txt")).unwrap(), b"two");
    let resumed = recheck24_run(&mut sessions, &recheck24_resume(&first, "fixture")).remove(0);
    assert!(resumed.ok);
    assert_eq!(fs::read(dir.join("locked.txt")).unwrap(), b"secret");
}

#[test]
fn recheck24_success_after_deeper_pause_releases_old_session() {
    let temp = TempDir::new("resume_deeper_cleanup");
    let dir = temp.path();
    let root = dir.join("game.zip");
    let leaf = build_test_zip(&[("done.txt", b"done")], Some("second"), false);
    let middle = build_test_zip(&[("leaf.zip", &leaf)], Some("first"), false);
    fs::write(&root, build_test_zip(&[("middle.zip", &middle)], None, false)).unwrap();
    let mut sessions = super::pipeline::ResumeSessionStore::default();
    let first = recheck24_run(&mut sessions, &default_req(&root, Some(dir))).remove(0);
    let second = recheck24_run(&mut sessions, &recheck24_resume(&first, "first")).remove(0);
    let last = recheck24_run(&mut sessions, &recheck24_resume(&second, "second")).remove(0);
    assert!(last.ok);
    assert_eq!(fs::read(dir.join("done.txt")).unwrap(), b"done");
    let active = sessions.active_pending_paths_excluding(&std::collections::HashSet::new());
    assert!(active.is_empty(), "finished card still protects {active:?}");
}

#[test]
fn recheck24_deeper_pause_releases_parent_while_keeping_unfinished_sibling() {
    let temp = TempDir::new("resume_deeper_sibling");
    let dir = temp.path();
    let root = dir.join("game.zip");
    let leaf = build_test_zip(&[("done.txt", b"done")], Some("second"), false);
    let middle = build_test_zip(&[("leaf.zip", &leaf)], Some("first"), false);
    let sibling = build_test_zip(&[("sib.txt", b"sib")], Some("third"), false);
    fs::write(
        &root,
        build_test_zip(&[("middle.zip", &middle), ("sibling.zip", &sibling)], None, false),
    )
    .unwrap();
    let mut sessions = super::pipeline::ResumeSessionStore::default();
    let first = recheck24_run(&mut sessions, &default_req(&root, Some(dir))).remove(0);
    assert!(first.inner_paused);
    let middle_path = dir.join("middle.zip");
    let leaf_path = dir.join("leaf.zip");
    let sibling_path = dir.join("sibling.zip");

    let mut resume_middle = default_req(&middle_path, dir.into());
    resume_middle.manual_password = "first".into();
    resume_middle.reuse_exact_out_dir = true;
    resume_middle.delete_source_on_success = true;
    resume_middle.resume_token = first.resume_token.clone();
    let mid_res = recheck24_run(&mut sessions, &resume_middle).remove(0);
    assert!(mid_res.inner_paused && mid_res.resume_token != first.resume_token);

    let active_mid = sessions.active_pending_paths_excluding(&std::collections::HashSet::new());
    assert!(!active_mid.contains(&super::pipeline::norm_file_key(&middle_path)));
    assert!(active_mid.contains(&super::pipeline::norm_file_key(&leaf_path)));
    assert!(active_mid.contains(&super::pipeline::norm_file_key(&sibling_path)));

    let leaf_res = recheck24_run(&mut sessions, &recheck24_resume(&mid_res, "second")).remove(0);
    assert!(leaf_res.ok);
    let active_after_leaf =
        sessions.active_pending_paths_excluding(&std::collections::HashSet::new());
    assert!(!active_after_leaf.contains(&super::pipeline::norm_file_key(&leaf_path)));
    assert!(active_after_leaf.contains(&super::pipeline::norm_file_key(&sibling_path)));

    let mut resume_sibling = default_req(&sibling_path, dir.into());
    resume_sibling.manual_password = "third".into();
    resume_sibling.reuse_exact_out_dir = true;
    resume_sibling.delete_source_on_success = true;
    resume_sibling.resume_token = first.resume_token.clone();
    let sib_res = recheck24_run(&mut sessions, &resume_sibling).remove(0);
    assert!(sib_res.ok);
    assert_eq!(fs::read(dir.join("done.txt")).unwrap(), b"done");
    assert_eq!(fs::read(dir.join("sib.txt")).unwrap(), b"sib");
    let active_done = sessions.active_pending_paths_excluding(&std::collections::HashSet::new());
    assert!(active_done.is_empty(), "leftover active pending: {active_done:?}");
}

#[test]
fn explicit_allow_package_unpack_false_overrides_settings_true() {
    let td = TempDir::new("allow_pkg_override");
    let cancel = AtomicBool::new(false);
    let settings = UnpackSettings {
        allow_package_unpack: true,
        ..UnpackSettings::default()
    };
    let engines = resolve_engines(&settings);

    let pkg_path = td.path().join("sample.apk");
    fs::write(&pkg_path, build_test_zip(&[("app.txt", b"apk")], None, false)).unwrap();
    let out_dir = td.path().join("out");

    let mut req = default_req(&pkg_path, Some(&out_dir));
    req.allow_package_unpack = false;
    let res = extract_universal(&pkg_path, &req, &settings, &engines, &[], 1, 1, "t", &cancel, |_| {});
    assert!(!res.ok, "explicit req.allow_package_unpack=false must block package unpack");
    assert!(res.blocked_package, "expected blocked_package=true");
}

#[test]
fn source_paths_populates_single_and_split_volumes() {
    let td = TempDir::new("source_paths_single_split");
    let cancel = AtomicBool::new(false);
    let settings = UnpackSettings::default();
    let engines = resolve_engines(&settings);

    // 1) Single archive
    let single = td.path().join("one.zip");
    fs::write(&single, build_test_zip(&[("a.txt", b"hello")], None, false)).unwrap();
    let out1 = td.path().join("out1");
    let r1 = extract_universal(&single, &default_req(&single, Some(&out1)), &settings, &engines, &[], 1, 1, "t1", &cancel, |_| {});
    assert!(r1.ok, "{}", r1.message);
    assert_eq!(r1.source_paths.len(), 1);
    assert_eq!(
        super::pipeline::norm_file_key(Path::new(&r1.source_paths[0])),
        super::pipeline::norm_file_key(&single)
    );

    // 2) Multi-volume set (fake .zip.001 + .zip.002 — source_paths captures all discovered members)
    let v1 = td.path().join("vol.zip.001");
    let v2 = td.path().join("vol.zip.002");
    fs::write(&v1, b"part-one-data").unwrap();
    fs::write(&v2, b"part-two-data").unwrap();
    let out2 = td.path().join("out2");
    let r2 = extract_universal(&v1, &default_req(&v1, Some(&out2)), &settings, &engines, &[], 1, 1, "t2", &cancel, |_| {});
    let keys: std::collections::HashSet<String> = r2
        .source_paths
        .iter()
        .map(|p| super::pipeline::norm_file_key(Path::new(p)))
        .collect();
    assert_eq!(keys.len(), 2, "expected both volume members in source_paths: {:?}", r2.source_paths);
    assert!(keys.contains(&super::pipeline::norm_file_key(&v1)));
    assert!(keys.contains(&super::pipeline::norm_file_key(&v2)));
}

#[test]
#[cfg(windows)]
fn renamed_encrypted_volume_group_populates_source_paths_and_strips_temp_pending_paths() {
    use super::pipeline::extract_batch_readonly;

    let td = TempDir::new("renamed_vol_source_paths");
    // Deterministic mock 7z engine emitting RAR-style Volume Index metadata for renamed files
    // and failing with Wrong password on depth-1 extract when manual password is absent.
    let mock_7z = td.path().join("mock_7z.cmd");
    let script = r#"@echo off
setlocal enabledelayedexpansion
set "CMD=%~1"
set "ALL=%*"
if /i "%CMD%"=="l" (
  echo 7-Zip Mock
  echo --
  echo !ALL! | findstr /i "renamed_a.dat" >nul && (
    echo Type = Rar5
    echo Volume Index = 1
    echo ----------
    echo Path = secret.txt
    echo Size = 12
    echo Encrypted = +
    exit /b 0
  )
  echo !ALL! | findstr /i "renamed_b.dat" >nul && (
    echo Type = Rar5
    echo Volume Index = 0
    echo ----------
    echo Path = secret.txt
    echo Size = 12
    echo Encrypted = +
    exit /b 0
  )
  echo !ALL! | findstr /i "renamed_archive.7z.001" >nul && (
    echo Type = Rar5
    echo Volume Index = 0
    echo ----------
    echo Path = secret.txt
    echo Size = 12
    echo Encrypted = +
    exit /b 0
  )
  exit /b 2
)
if /i "%CMD%"=="x" (
  echo !ALL! | findstr /i /c:"-pSecretVolPw" >nul && (
    for %%A in (%*) do (
      set "ARG=%%~A"
      if /i "!ARG:~0,2!"=="-o" (
        set "ODIR=!ARG:~2!"
        if not exist "!ODIR!" mkdir "!ODIR!"
        echo unlocked>"!ODIR!\secret.txt"
      )
    )
    exit /b 0
  )
  echo ERROR: Wrong password : secret.txt
  exit /b 2
)
exit /b 0
"#;
    fs::write(&mock_7z, script.replace('\n', "\r\n")).unwrap();

    // Two renamed encrypted-header split files (>=128 bytes so looks_like_split_head_or_body matches).
    let mut part_b = vec![0x52u8, 0x61, 0x72, 0x21, 0x1A, 0x07, 0x01, 0x00];
    part_b.resize(256, 0x11);
    let mut part_a = vec![0x52u8, 0x61, 0x72, 0x21, 0x1A, 0x07, 0x01, 0x00];
    part_a.resize(256, 0x22);
    let f_b = td.path().join("renamed_b.dat");
    let f_a = td.path().join("renamed_a.dat");
    fs::write(&f_b, &part_b).unwrap();
    fs::write(&f_a, &part_a).unwrap();

    let settings = UnpackSettings {
        custom_7z_path: mock_7z.to_string_lossy().into_owned(),
        ..UnpackSettings::default()
    };
    let cancel = AtomicBool::new(false);
    let out_dir = td.path().join("out");
    let mut req = default_req(&f_b, Some(&out_dir));
    req.paths = vec![
        f_b.to_string_lossy().into_owned(),
        f_a.to_string_lossy().into_owned(),
    ];

    let batch = extract_batch_readonly(&req, &settings, &[], "t_ren_fail", &cancel, |_| {});
    assert_eq!(batch.results.len(), 1, "expected 1 merged renamed group result: {:?}", batch.results);
    let r = &batch.results[0];
    let src_keys: std::collections::HashSet<String> = r
        .source_paths
        .iter()
        .map(|p| super::pipeline::norm_file_key(Path::new(p)))
        .collect();
    let expected_keys: std::collections::HashSet<String> = [f_b.as_path(), f_a.as_path()]
        .into_iter()
        .map(super::pipeline::norm_file_key)
        .collect();
    assert_eq!(src_keys, expected_keys, "source_paths must contain all renamed volumes");
    assert!(r.needs_password, "expected depth-1 needs_password on encrypted split volume: {}", r.message);
    assert!(
        r.pending_password_paths
            .iter()
            .all(|p| Path::new(p).exists()),
        "temp paths inside assembled.dir must be stripped from pending_password_paths: {:?}",
        r.pending_password_paths
    );

    // Retry with correct password using source_paths succeeds
    req.paths = r.source_paths.clone();
    req.manual_password = "SecretVolPw".into();
    let batch_ok = extract_batch_readonly(&req, &settings, &[], "t_ren_ok", &cancel, |_| {});
    assert_eq!(batch_ok.results.len(), 1);
    assert!(batch_ok.results[0].ok, "{}", batch_ok.results[0].message);
}
