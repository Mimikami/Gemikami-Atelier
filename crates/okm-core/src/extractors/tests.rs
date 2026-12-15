use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
    use super::*;
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;
    use uuid::Uuid;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(prefix: &str) -> Self {
            let p = std::env::temp_dir().join(format!("okm_ext_{prefix}_{}", Uuid::new_v4().simple()));
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn rgssad_v3_and_ruby_marshal_extracts_items_and_scripts() {
        let dir = TempDir::new("rgss");
        // Build Ruby Marshal 4.8 array: ["薬草", zlib("msg = \"魔法の剣\"")]
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(b"msg = \"\xE9\xAD\x94\xE6\xB3\x95\xE3\x81\xAE\xE5\x89\xA3\"")
            .unwrap();
        let z_script = enc.finish().unwrap();

        let mut marshal_items = vec![0x04u8, 0x08, b'[', 0x06, b'"', 0x0b];
        marshal_items.extend_from_slice("薬草".as_bytes()); // 6 bytes -> fixnum 6+5=11=0x0b

        let mut marshal_scripts = vec![0x04u8, 0x08, b'[', 0x06, b'"'];
        let zlen_fix = (z_script.len() + 5) as u8;
        marshal_scripts.push(zlen_fix);
        marshal_scripts.extend_from_slice(&z_script);

        // Encrypt into RGSSAD v3
        let seed = 0x1234_5678u32;
        let key = seed.wrapping_mul(9).wrapping_add(3);
        let mut archive = Vec::new();
        archive.extend_from_slice(b"RGSSAD\0\x03");
        archive.extend_from_slice(&seed.to_le_bytes());

        let name1 = b"Data/Items.rvdata2";
        let name2 = b"Data/Scripts.rvdata2";
        let header_size = (16 + name1.len()) + (16 + name2.len()) + 4;
        let off1 = (8 + 4 + header_size) as u32;
        let off2 = off1 + marshal_items.len() as u32;
        let k1 = 0x1111_2222u32;
        let k2 = 0x3333_4444u32;

        for (nm, off, sz, ek) in [
            (name1.as_slice(), off1, marshal_items.len() as u32, k1),
            (name2.as_slice(), off2, marshal_scripts.len() as u32, k2),
        ] {
            archive.extend_from_slice(&(off ^ key).to_le_bytes());
            archive.extend_from_slice(&(sz ^ key).to_le_bytes());
            archive.extend_from_slice(&(ek ^ key).to_le_bytes());
            archive.extend_from_slice(&((nm.len() as u32) ^ key).to_le_bytes());
            let kb = key.to_le_bytes();
            for (idx, &b) in nm.iter().enumerate() {
                archive.push(b ^ kb[idx % 4]);
            }
        }
        archive.extend_from_slice(&(0u32 ^ key).to_le_bytes());

        let mut p1 = marshal_items;
        let mut ek1 = k1;
        rgss_xor_bytes(&mut p1, &mut ek1);
        archive.extend_from_slice(&p1);

        let mut p2 = marshal_scripts;
        let mut ek2 = k2;
        rgss_xor_bytes(&mut p2, &mut ek2);
        archive.extend_from_slice(&p2);

        fs::write(dir.0.join("Game.rgss3a"), &archive).unwrap();

        let extracted = extract_rgss_static(&dir.0);
        let set: HashSet<String> = extracted.into_iter().map(|(o, _)| o).collect();
        assert!(set.contains("薬草"));
        assert!(set.contains("魔法の剣"));
    }

    #[test]
    fn wolf_krkr_tyrano_renpy_srpg_deep_extractors_work() {
        let dir = TempDir::new("all_engines");

        // 1. WOLF length-prefixed UTF-8/Shift-JIS .dat
        let wolf_dir = dir.0.join("wolf").join("Data").join("BasicData");
        fs::create_dir_all(&wolf_dir).unwrap();
        let wtext = b"\xE5\x8B\x87\xE8\x80\x85\xE3\x81\xAE\xE5\x89\xA3\0";
        let mut wdat = vec![0xAAu8, 0xBB];
        wdat.extend_from_slice(&(wtext.len() as u32).to_le_bytes());
        wdat.extend_from_slice(wtext);
        fs::write(wolf_dir.join("DataBase.dat"), &wdat).unwrap();
        let wset: HashSet<String> = extract_wolf_static(&dir.0.join("wolf"))
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        assert!(wset.contains("勇者の剣"));

        // 1b. WOLF control-code & resource filter + DXA (.wolf) archive + encrypted Pro detection
        assert!(is_wolf_translatable_string("\\cself[0]の攻撃！\\r[漢字,かんじ]"));
        assert!(is_wolf_translatable_string("@12\nおはようございます"));
        assert!(!is_wolf_translatable_string("@12"));
        assert!(!is_wolf_translatable_string("CharaChip/hero.png"));
        assert!(!is_wolf_translatable_string("\\E\\."));

        // Synthetic unencrypted DXA v5 archive containing DataBase.dat
        let dxa_dir = dir.0.join("wolf_dxa");
        fs::create_dir_all(&dxa_dir).unwrap();
        let entry_name = b"DataBase.dat\0";
        let mut name_table = Vec::new();
        name_table.extend_from_slice(&4u16.to_le_bytes()); // 16 bytes uppercase padded
        name_table.extend_from_slice(&0u16.to_le_bytes());
        let mut up_buf = b"DATABASE.DAT\0".to_vec();
        up_buf.resize(16, 0);
        name_table.extend_from_slice(&up_buf);
        name_table.extend_from_slice(entry_name);

        let mut file_table = Vec::new();
        file_table.extend_from_slice(&0u32.to_le_bytes()); // name_off
        file_table.extend_from_slice(&0x20u32.to_le_bytes()); // FILE_ATTRIBUTE_ARCHIVE
        file_table.extend_from_slice(&[0u8; 24]); // timestamps
        file_table.extend_from_slice(&0u32.to_le_bytes()); // data_addr = 0
        file_table.extend_from_slice(&(wdat.len() as u32).to_le_bytes()); // data_size
        file_table.extend_from_slice(&u32::MAX.to_le_bytes()); // uncompressed

        let data_start = 0x18u32;
        let name_addr = data_start + wdat.len() as u32;
        let file_addr = name_addr + name_table.len() as u32;
        let dir_addr = file_addr + file_table.len() as u32;
        let head_size = (name_table.len() + file_table.len()) as u32;
        let mut dxa = Vec::new();
        dxa.extend_from_slice(b"DX");
        dxa.extend_from_slice(&5u16.to_le_bytes());
        dxa.extend_from_slice(&head_size.to_le_bytes());
        dxa.extend_from_slice(&data_start.to_le_bytes());
        dxa.extend_from_slice(&name_addr.to_le_bytes());
        dxa.extend_from_slice(&file_addr.to_le_bytes());
        dxa.extend_from_slice(&dir_addr.to_le_bytes());
        dxa.extend_from_slice(&wdat);
        dxa.extend_from_slice(&name_table);
        dxa.extend_from_slice(&file_table);
        fs::write(dxa_dir.join("Data.wolf"), &dxa).unwrap();
        let (ext_cnt, enc_cnt) = inspect_wolf_archives(&dxa_dir);
        assert_eq!((ext_cnt, enc_cnt), (1, 0));
        let dxa_items: HashSet<String> = extract_wolf_static(&dxa_dir).into_iter().map(|(o, _)| o).collect();
        assert!(dxa_items.contains("勇者の剣"));

        let pro_dir = dir.0.join("wolf_pro");
        fs::create_dir_all(&pro_dir).unwrap();
        fs::write(pro_dir.join("Data.wolf"), vec![0x77u8; 64]).unwrap();
        assert_eq!(inspect_wolf_archives(&pro_dir), (0, 1));

        // 1c. Real DXA relative file_addr/dir_addr + WOLF 3-pass encrypted .dat and .mps
        let rel_dir = dir.0.join("wolf_rel_enc");
        fs::create_dir_all(&rel_dir).unwrap();
        let mut enc_dat = vec![0x12, b'P', 0x00, 0x34, 0x00, b'T', b'U', b'K', 0x00, 0x56];
        let enc_msg = "魔法の杖で攻撃！\0".as_bytes();
        enc_dat.extend_from_slice(&(enc_msg.len() as u32).to_le_bytes());
        enc_dat.extend_from_slice(enc_msg);
        wolf_decrypt_3pass(&mut enc_dat, 0x0A, [0x12, 0x34, 0x56]); // XOR is self-inverse

        let rel_file_addr = name_table.len() as u32;
        let rel_dir_addr = (name_table.len() + file_table.len()) as u32;
        let mut rel_ft = file_table.clone();
        rel_ft[36..40].copy_from_slice(&(enc_dat.len() as u32).to_le_bytes());
        let rel_name_addr = data_start + enc_dat.len() as u32;
        let mut dxa_rel = Vec::new();
        dxa_rel.extend_from_slice(b"DX");
        dxa_rel.extend_from_slice(&5u16.to_le_bytes());
        dxa_rel.extend_from_slice(&head_size.to_le_bytes());
        dxa_rel.extend_from_slice(&data_start.to_le_bytes());
        dxa_rel.extend_from_slice(&rel_name_addr.to_le_bytes());
        dxa_rel.extend_from_slice(&rel_file_addr.to_le_bytes());
        dxa_rel.extend_from_slice(&rel_dir_addr.to_le_bytes());
        dxa_rel.extend_from_slice(&enc_dat);
        dxa_rel.extend_from_slice(&name_table);
        dxa_rel.extend_from_slice(&rel_ft);
        fs::write(rel_dir.join("BasicData.wolf"), &dxa_rel).unwrap();
        assert_eq!(inspect_wolf_archives(&rel_dir), (1, 0));
        let rel_items: HashSet<String> = extract_wolf_static(&rel_dir).into_iter().map(|(o, _)| o).collect();
        assert!(rel_items.contains("魔法の杖で攻撃！"));

        // Loose encrypted .mps (header 0x14 bytes)
        let mps_dir = dir.0.join("wolf_mps").join("Data").join("MapData");
        fs::create_dir_all(&mps_dir).unwrap();
        let mut enc_mps = vec![0u8; 0x14];
        enc_mps[0] = 0x21;
        enc_mps[3] = 0x43;
        enc_mps[6] = b'U';
        enc_mps[9] = 0x65;
        let mps_msg = "王都の広場へようこそ！\0".as_bytes();
        enc_mps.extend_from_slice(&(mps_msg.len() as u32).to_le_bytes());
        enc_mps.extend_from_slice(mps_msg);
        wolf_decrypt_3pass(&mut enc_mps, 0x14, [0x21, 0x43, 0x65]);
        fs::write(mps_dir.join("Map001.mps"), &enc_mps).unwrap();
        let mps_items: HashSet<String> = extract_wolf_static(&dir.0.join("wolf_mps")).into_iter().map(|(o, _)| o).collect();
        assert!(mps_items.contains("王都の広場へようこそ！"));

        // 2. KiriKiri UTF-16LE BOM .ks + unencrypted .xp3
        let kr_dir = dir.0.join("krkr");
        fs::create_dir_all(&kr_dir).unwrap();
        let mut u16_ks = vec![0xFFu8, 0xFE];
        for ch in "吉里吉里UTF16の台詞\n".encode_utf16() {
            u16_ks.extend_from_slice(&ch.to_le_bytes());
        }
        fs::write(kr_dir.join("u16.ks"), &u16_ks).unwrap();
        // Build minimal unencrypted XP3
        let ks_body = "アーカイブ内台詞\n".as_bytes();
        let mut idx_chunk = Vec::new();
        let name_u16: Vec<u16> = "scenario/inner.ks".encode_utf16().collect();
        let mut info_sub = Vec::new();
        info_sub.extend_from_slice(&0u32.to_le_bytes());
        info_sub.extend_from_slice(&(ks_body.len() as u64).to_le_bytes());
        info_sub.extend_from_slice(&(ks_body.len() as u64).to_le_bytes());
        info_sub.extend_from_slice(&(name_u16.len() as u16).to_le_bytes());
        for u in name_u16 {
            info_sub.extend_from_slice(&u.to_le_bytes());
        }
        let mut segm_sub = Vec::new();
        segm_sub.extend_from_slice(&0u32.to_le_bytes());
        segm_sub.extend_from_slice(&(19u64).to_le_bytes());
        segm_sub.extend_from_slice(&(ks_body.len() as u64).to_le_bytes());
        segm_sub.extend_from_slice(&(ks_body.len() as u64).to_le_bytes());
        let mut file_body = Vec::new();
        file_body.extend_from_slice(b"info");
        file_body.extend_from_slice(&(info_sub.len() as u64).to_le_bytes());
        file_body.extend_from_slice(&info_sub);
        file_body.extend_from_slice(b"segm");
        file_body.extend_from_slice(&(segm_sub.len() as u64).to_le_bytes());
        file_body.extend_from_slice(&segm_sub);
        idx_chunk.extend_from_slice(b"File");
        idx_chunk.extend_from_slice(&(file_body.len() as u64).to_le_bytes());
        idx_chunk.extend_from_slice(&file_body);

        let mut xp3 = Vec::new();
        xp3.extend_from_slice(b"XP3\r\n \n\x1a\x8bg\x01");
        let idx_off = 19u64 + ks_body.len() as u64;
        xp3.extend_from_slice(&idx_off.to_le_bytes());
        xp3.extend_from_slice(ks_body);
        xp3.push(0); // uncompressed index
        xp3.extend_from_slice(&(idx_chunk.len() as u64).to_le_bytes());
        xp3.extend_from_slice(&idx_chunk);
        fs::write(kr_dir.join("data.xp3"), &xp3).unwrap();
        let krset: HashSet<String> = extract_krkr_deep(&kr_dir).into_iter().map(|(o, _)| o).collect();
        assert!(krset.contains("吉里吉里UTF16の台詞"));
        assert!(krset.contains("アーカイブ内台詞"));

        // 3. Tyrano app.asar
        let ty_res = dir.0.join("tyrano").join("resources");
        fs::create_dir_all(&ty_res).unwrap();
        let asar_ks = "ASAR内シナリオ台詞[p]\n".as_bytes();
        let asar_json = format!(
            r#"{{"files":{{"data":{{"files":{{"scenario":{{"files":{{"first.ks":{{"size":{},"offset":"0"}}}}}}}}}}}}}}"#,
            asar_ks.len()
        );
        let jbytes = asar_json.as_bytes();
        let mut asar = Vec::new();
        asar.extend_from_slice(&4u32.to_le_bytes());
        asar.extend_from_slice(&(jbytes.len() as u32 + 8).to_le_bytes());
        asar.extend_from_slice(&(jbytes.len() as u32 + 4).to_le_bytes());
        asar.extend_from_slice(&(jbytes.len() as u32).to_le_bytes());
        asar.extend_from_slice(jbytes);
        asar.extend_from_slice(asar_ks);
        fs::write(ty_res.join("app.asar"), &asar).unwrap();
        let tyset: HashSet<String> = extract_tyrano_deep(&dir.0.join("tyrano"))
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        assert!(tyset.contains("ASAR内シナリオ台詞"));
        assert!(!tyset.contains("ASAR内シナリオ台詞[p]"));

        // 4. Ren'Py .rpyc
        let rp_game = dir.0.join("renpy").join("game");
        fs::create_dir_all(&rp_game).unwrap();
        let rmsg = "コンパイル済み台詞".as_bytes();
        let mut pkl = vec![0x80, 0x04, 0x8c, rmsg.len() as u8];
        pkl.extend_from_slice(rmsg);
        pkl.push(b'.');
        let mut z_pkl = ZlibEncoder::new(Vec::new(), Compression::default());
        z_pkl.write_all(&pkl).unwrap();
        let z_bytes = z_pkl.finish().unwrap();
        let mut rpyc = Vec::new();
        rpyc.extend_from_slice(b"RENPY RPC2");
        rpyc.extend_from_slice(&1u32.to_le_bytes());
        rpyc.extend_from_slice(&(10u32 + 24).to_le_bytes());
        rpyc.extend_from_slice(&(z_bytes.len() as u32).to_le_bytes());
        rpyc.extend_from_slice(&0u32.to_le_bytes());
        rpyc.extend_from_slice(&0u32.to_le_bytes());
        rpyc.extend_from_slice(&0u32.to_le_bytes());
        rpyc.extend_from_slice(&z_bytes);
        fs::write(rp_game.join("script.rpyc"), &rpyc).unwrap();
        let rpset: HashSet<String> = extract_renpy_deep(&dir.0.join("renpy"))
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        assert!(rpset.contains("コンパイル済み台詞"));

        // 5. SRPG Studio data.dts length-prefixed UTF-16LE + Plugin/*.js (no binary mojibake)
        let srpg_dir = dir.0.join("srpg");
        let srpg_plug = srpg_dir.join("Plugin");
        fs::create_dir_all(&srpg_plug).unwrap();
        fs::write(srpg_plug.join("custom.js"), "var label = \"SRPGプラグイン\";\n").unwrap();
        let mut dts = Vec::new();
        dts.extend_from_slice(b"SDTS"); // binary magic ("䑓協" in naive UTF-16LE!)
        dts.extend_from_slice(&0u32.to_le_bytes()); // enc_flag = 0
        dts.extend_from_slice(&[0x37, 0x00, 0x97, 0x7b, 0x37, 0x00, 0x42, 0x57]); // noise bytes
        let sword_u16: Vec<u16> = "鉄の剣".encode_utf16().collect();
        let byte_len = ((sword_u16.len() + 1) * 2) as u32;
        dts.extend_from_slice(&byte_len.to_le_bytes());
        for ch in sword_u16 {
            dts.extend_from_slice(&ch.to_le_bytes());
        }
        dts.extend_from_slice(&[0, 0]);
        fs::write(srpg_dir.join("data.dts"), &dts).unwrap();
        let srset: HashSet<String> = extract_srpg_static(&srpg_dir)
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        assert!(srset.contains("SRPGプラグイン"));
        assert!(srset.contains("鉄の剣"));
        assert!(!srset.contains("䑓協"));
    }

    #[test]
    fn krkr_xp3_v2_continue_and_embedded_exe_extracts_cleanly() {
        let dir = TempDir::new("krkr_v2_exe");
        let pe_stub = vec![b'M', b'Z', 0x90, 0x00, 0x03, 0x00, 0x00, 0x00];
        let mut payload = Vec::new();
        payload.extend_from_slice(&pe_stub);
        payload.resize(512, 0u8); // XP3 starts at offset 512 inside Game.exe

        let ks_plain = "@glink text=\"選択する\"\n*label1\nこんにちは、世界。[p]\n".as_bytes();
        let enc_dummy = b"ENCRYPTED_GARBAGE_BYTES";

        // Build File chunks: 1 unencrypted .ks + 1 protected (0x8000_0000) .ks
        let mut idx_chunk = Vec::new();
        let make_file_chunk = |fname: &str, enc_flag: u32, rel_off: u64, sz: u64| -> Vec<u8> {
            let name_u16: Vec<u16> = fname.encode_utf16().collect();
            let mut info_sub = Vec::new();
            info_sub.extend_from_slice(&enc_flag.to_le_bytes());
            info_sub.extend_from_slice(&sz.to_le_bytes());
            info_sub.extend_from_slice(&sz.to_le_bytes());
            info_sub.extend_from_slice(&(name_u16.len() as u16).to_le_bytes());
            for u in name_u16 {
                info_sub.extend_from_slice(&u.to_le_bytes());
            }
            let mut segm_sub = Vec::new();
            segm_sub.extend_from_slice(&0u32.to_le_bytes());
            segm_sub.extend_from_slice(&rel_off.to_le_bytes());
            segm_sub.extend_from_slice(&sz.to_le_bytes());
            segm_sub.extend_from_slice(&sz.to_le_bytes());
            let mut file_body = Vec::new();
            file_body.extend_from_slice(b"info");
            file_body.extend_from_slice(&(info_sub.len() as u64).to_le_bytes());
            file_body.extend_from_slice(&info_sub);
            file_body.extend_from_slice(b"segm");
            file_body.extend_from_slice(&(segm_sub.len() as u64).to_le_bytes());
            file_body.extend_from_slice(&segm_sub);
            let mut out = Vec::new();
            out.extend_from_slice(b"File");
            out.extend_from_slice(&(file_body.len() as u64).to_le_bytes());
            out.extend_from_slice(&file_body);
            out
        };

        let file1_off = 19u64;
        let file2_off = file1_off + ks_plain.len() as u64;
        idx_chunk.extend_from_slice(&make_file_chunk("scenario/first.ks", 0, file1_off, ks_plain.len() as u64));
        idx_chunk.extend_from_slice(&make_file_chunk("scenario/secret.ks", 0x8000_0000, file2_off, enc_dummy.len() as u64));

        // TVP_XP3_INDEX_CONTINUE hop at end of data -> points to actual uncompressed index
        let cont_off = file2_off + enc_dummy.len() as u64;
        let real_idx_off = cont_off + 17u64; // 1 byte flag(0x80) + 16 bytes (u64 size + u64 next_off)

        payload.extend_from_slice(b"XP3\r\n \n\x1a\x8bg\x01");
        payload.extend_from_slice(&cont_off.to_le_bytes());
        payload.extend_from_slice(ks_plain);
        payload.extend_from_slice(enc_dummy);
        payload.push(0x80); // TVP_XP3_INDEX_CONTINUE
        payload.extend_from_slice(&0u64.to_le_bytes());
        payload.extend_from_slice(&real_idx_off.to_le_bytes());
        payload.push(0x00); // uncompressed index
        payload.extend_from_slice(&(idx_chunk.len() as u64).to_le_bytes());
        payload.extend_from_slice(&idx_chunk);

        fs::write(dir.0.join("Game.exe"), &payload).unwrap();

        let extracted: HashSet<String> = extract_krkr_deep(&dir.0)
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        assert!(extracted.contains("こんにちは、世界。"));
        assert!(extracted.contains("選択する"));
        assert!(!extracted.iter().any(|s| s.contains("ENCRYPTED")));

        let (names, enc_cnt) = inspect_krkr_xp3_scripts(&dir.0);
        assert_eq!(enc_cnt, 1);
        assert!(names.contains(&"scenario/first.ks".to_string()));
        assert!(names.contains(&"scenario/secret.ks".to_string()));
    }

    #[test]
    fn renpy_rpyc_pickle_ast_and_rpy_dedup_no_mojibake() {
        let dir = TempDir::new("renpy_ast");
        let game = dir.0.join("game");
        fs::create_dir_all(&game).unwrap();

        // Build pickle protocol 2: renpy.ast.Say with {"what": "The garden is being upgraded.", "who": "None"}
        // Include BININT with bytes 0x58 ('X'), 0x8c, 0x55 ('U') that naive scanner used to misdecode!
        let mut pkl = vec![0x80, 0x02];
        pkl.extend_from_slice(b"crenpy.ast\nSay\n");
        pkl.push(0x29); // EMPTY_TUPLE
        pkl.push(0x81); // NEWOBJ
        pkl.push(0x7d); // EMPTY_DICT
        // "linenumber": 0x8c585501 (BININT) -> bytes include 0x8c, 0x58, 0x55!
        pkl.push(0x8c);
        pkl.push(10);
        pkl.extend_from_slice(b"linenumber");
        pkl.push(0x4a); // BININT
        pkl.extend_from_slice(&0x0155_588ci32.to_le_bytes());
        pkl.push(0x73); // SETITEM
        // "what": "The garden is being upgraded."
        pkl.push(0x8c);
        pkl.push(4);
        pkl.extend_from_slice(b"what");
        let msg = b"The garden is being upgraded.";
        pkl.push(0x8c);
        pkl.push(msg.len() as u8);
        pkl.extend_from_slice(msg);
        pkl.push(0x73); // SETITEM
        pkl.push(0x62); // BUILD
        pkl.push(0x2e); // STOP

        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&pkl).unwrap();
        let z = enc.finish().unwrap();

        let make_rpyc = |zbytes: &[u8]| -> Vec<u8> {
            let mut r = Vec::new();
            r.extend_from_slice(b"RENPY RPC2");
            r.extend_from_slice(&1u32.to_le_bytes());
            r.extend_from_slice(&(10u32 + 24).to_le_bytes());
            r.extend_from_slice(&(zbytes.len() as u32).to_le_bytes());
            r.extend_from_slice(&0u32.to_le_bytes());
            r.extend_from_slice(&0u32.to_le_bytes());
            r.extend_from_slice(&0u32.to_le_bytes());
            r.extend_from_slice(zbytes);
            r
        };

        // 1. compiled_only.rpyc (no .rpy sibling) -> extracts clean Say.what, NO mojibake
        fs::write(game.join("compiled_only.rpyc"), make_rpyc(&z)).unwrap();

        // 2. both.rpy + both.rpyc -> both.rpyc must be skipped in favor of both.rpy!
        fs::write(game.join("both.rpy"), "e \"From RPY source\"\n").unwrap();
        fs::write(game.join("both.rpyc"), make_rpyc(&z)).unwrap();

        let items = extract_renpy_deep(&dir.0);
        let texts: HashSet<String> = items.iter().map(|(o, _)| o.clone()).collect();
        assert!(texts.contains("The garden is being upgraded."));
        assert!(texts.contains("From RPY source"));
        for (orig, _) in &items {
            assert!(is_clean_text_str(orig), "Unexpected garbled entry: {orig:?}");
            assert!(!orig.contains("renpy.ast"));
        }
    }

    #[test]
    fn tyrano_renpy_rgss_tightened_extraction() {
        let dir = TempDir::new("tight_ext");

        // 1. Tyrano: splits [p]/[r], skips [iscript]/[html], strips #speaker, rejects &expr
        let ty_scen = dir.0.join("tyrano").join("data").join("scenario");
        fs::create_dir_all(&ty_scen).unwrap();
        fs::write(
            ty_scen.join("s1.ks"),
            "#アリス\nこんにちは！[r]元気ですか？[p]\n[glink text=\"&f.day\"]\n[glink text=\"進む\"]\n[iscript]\nvar x = \"デバッグ\";\n[endscript]\n",
        )
        .unwrap();
        let ty_items: HashSet<String> = extract_tyrano_deep(&dir.0.join("tyrano"))
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        assert!(ty_items.contains("アリス"));
        assert!(ty_items.contains("こんにちは！"));
        assert!(ty_items.contains("元気ですか？"));
        assert!(ty_items.contains("進む"));
        assert!(!ty_items.contains("#アリス"));
        assert!(!ty_items.contains("&f.day"));
        assert!(!ty_items.contains("デバッグ"));

        // 2. Ren'Py: English Character / textbutton / single quotes, skips Python/if/traceback
        let rp_game = dir.0.join("renpy").join("game");
        fs::create_dir_all(&rp_game).unwrap();
        fs::write(
            rp_game.join("en.rpy"),
            "define a = Character(\"Alice\")\nscreen main_menu():\n    textbutton 'Start Game' action Start()\n    if flag == \"debug_flag\":\n        $ score = \"internal_var\"\n    \"Hello world!\"\n",
        )
        .unwrap();
        let rp_items: HashSet<String> = extract_renpy_deep(&dir.0.join("renpy"))
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        assert!(rp_items.contains("Alice"));
        assert!(rp_items.contains("Start Game"));
        assert!(rp_items.contains("Hello world!"));
        assert!(!rp_items.contains("debug_flag"));
        assert!(!rp_items.contains("internal_var"));

        // 3. RGSS: skips Animations.rvdata2 & Ruby interpolation #{...}
        let rg_data = dir.0.join("rgss").join("Data");
        fs::create_dir_all(&rg_data).unwrap();
        let mut anim = vec![0x04u8, 0x08, b'[', 0x06, b'"', 0x0b];
        anim.extend_from_slice("斬撃".as_bytes());
        fs::write(rg_data.join("Animations.rvdata2"), &anim).unwrap();
        let rg_items: HashSet<String> = extract_rgss_static(&dir.0.join("rgss"))
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        assert!(!rg_items.contains("斬撃"));
    }

    #[test]
    fn renpy_pyexpr_tyrano_quotes_and_rgss_ruby_literals() {
        // 1. Ren'Py .rpyc NEWOBJ(renpy.ast.PyExpr, ...) in SLDisplayable & PyCode Character(...)
        let mut pk = vec![0x80u8, 0x02];
        let push_str = |buf: &mut Vec<u8>, s: &str| {
            buf.push(0x8c);
            buf.push(s.len() as u8);
            buf.extend_from_slice(s.as_bytes());
        };
        let push_pyexpr = |buf: &mut Vec<u8>, s: &str| {
            buf.push(0x63);
            buf.extend_from_slice(b"renpy.ast\nPyExpr\n");
            push_str(buf, s);
            buf.push(0x85); // TUPLE1
            buf.push(0x81); // NEWOBJ
        };

        // SLDisplayable("textbutton", positional=[PyExpr("_(\"Start Game\")")], keyword=[("tooltip", PyExpr("'Begin adventure'"))])
        pk.push(0x63);
        pk.extend_from_slice(b"renpy.ast\nSLDisplayable\n");
        pk.push(0x4e);
        pk.push(0x85);
        pk.push(0x81);
        pk.push(0x28); // MARK for dict
        push_str(&mut pk, "displayable");
        pk.push(0x63);
        pk.extend_from_slice(b"renpy.sl2.sldisplayables\nsl2textbutton\n");
        push_str(&mut pk, "positional");
        pk.push(0x5d); // EMPTY_LIST
        push_pyexpr(&mut pk, "_(\"Start Game\")");
        pk.push(0x61); // APPEND
        push_str(&mut pk, "keyword");
        pk.push(0x5d);
        push_str(&mut pk, "tooltip");
        push_pyexpr(&mut pk, "'Begin adventure'");
        pk.push(0x86); // TUPLE2
        pk.push(0x61);
        pk.push(0x64); // DICT
        pk.push(0x62); // BUILD
        pk.push(0x30); // POP

        // SLDisplayable("add", positional=[PyExpr("\"images/bg.png\"")], keyword=[]) -> positional must be skipped
        pk.push(0x63);
        pk.extend_from_slice(b"renpy.ast\nSLDisplayable\n");
        pk.push(0x4e);
        pk.push(0x85);
        pk.push(0x81);
        pk.push(0x28);
        push_str(&mut pk, "displayable");
        pk.push(0x63);
        pk.extend_from_slice(b"renpy.sl2.sldisplayables\nsl2add\n");
        push_str(&mut pk, "positional");
        pk.push(0x5d);
        push_pyexpr(&mut pk, "\"images/bg.png\"");
        pk.push(0x61);
        pk.push(0x64);
        pk.push(0x62);
        pk.push(0x30);

        // PyCode(source="define m = Character('Marie', color=\"#fff\")")
        pk.push(0x63);
        pk.extend_from_slice(b"renpy.ast\nPyCode\n");
        pk.push(0x4e);
        pk.push(0x85);
        pk.push(0x81);
        pk.push(0x28);
        push_str(&mut pk, "source");
        push_str(&mut pk, "define m = Character('Marie', color=\"#fff\")\ndefine a = Character(\"[A]\", color=\"#000\")");
        pk.push(0x64);
        pk.push(0x62);
        pk.push(0x2e); // STOP

        let mut rp_out = Vec::new();
        let mut rp_seen = HashSet::new();
        parse_pickle_stream(&pk, true, "screens.rpyc", &mut rp_out, &mut rp_seen);
        let rp_texts: HashSet<String> = rp_out.into_iter().map(|(o, _)| o).collect();
        assert!(rp_texts.contains("Start Game"));
        assert!(rp_texts.contains("Begin adventure"));
        assert!(rp_texts.contains("Marie"));
        assert!(!rp_texts.contains("images/bg.png"));
        assert!(!rp_texts.contains("[A]"));

        // 2. Tyrano: quote-aware [tag] splitting + *.builder.js skip
        let dir = TempDir::new("ty_rgss_fix");
        let ty_scen = dir.0.join("ty").join("data").join("scenario");
        let ty_others = dir.0.join("ty").join("data").join("others");
        fs::create_dir_all(&ty_scen).unwrap();
        fs::create_dir_all(&ty_others).unwrap();
        fs::write(
            ty_scen.join("config.ks"),
            "[button x=\"&tf.config_x[0]\" y=\"&tf.config_y_bgm\" exp=\"tf.v=10\"]\nメニュー[p]\n",
        )
        .unwrap();
        fs::write(
            ty_others.join("tb_auto_save_load.builder.js"),
            "var label = \"オートセーブ\";\n",
        )
        .unwrap();
        let ty_texts: HashSet<String> = extract_tyrano_deep(&dir.0.join("ty"))
            .into_iter()
            .map(|(o, _)| o)
            .collect();
        assert!(ty_texts.contains("メニュー"));
        assert!(!ty_texts.iter().any(|s| s.contains("tf.config_y_bgm")));
        assert!(!ty_texts.contains("オートセーブ"));

        // 3. RGSS Ruby literals: skip regex / raise / inline comment, preserve \G
        let mut rg_out = Vec::new();
        let mut rg_seen = HashSet::new();
        extract_ruby_code_literals(
            "msg = \"ソウルを %s\\\\G 手に入れた！\" # \"コメント内の文字\"\nre = \"/<フレーム速度=(\\d+)>/\"\nraise \"エラー：設定に誤り\"\n",
            "Data/Scripts.rvdata2",
            &mut rg_out,
            &mut rg_seen,
        );
        let rg_texts: HashSet<String> = rg_out.into_iter().map(|(o, _)| o).collect();
        assert!(rg_texts.contains("ソウルを %s\\G 手に入れた！"));
        assert!(!rg_texts.contains("コメント内の文字"));
        assert!(!rg_texts.iter().any(|s| s.contains("フレーム速度")));
        assert!(!rg_texts.iter().any(|s| s.contains("エラー")));
    }