use okm_protocol::EngineId;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use super::mvmz_extract::extract_json_value_recursive;
    use super::*;
    use uuid::Uuid;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(prefix: &str) -> Self {
            let p =
                std::env::temp_dir().join(format!("okm_{prefix}_{}", Uuid::new_v4().simple()));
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
    fn export_and_import_all_formats_and_merge_modes() {
        let mut proj = TranslationProject::new("g1", "Test Game");
        merge_extracted_items(
            &mut proj,
            &[
                ("ポーション".into(), "Items#1.name".into()),
                ("勇者\n冒険へ".into(), "Map001".into()),
                ("魔王, \"城\"".into(), "Map002".into()),
            ],
        );
        proj.entries[0].translated = "治疗药水".into();
        proj.entries[0].status = TranslationStatus::Reviewed;
        proj.entries[0].locked = true;
        proj.entries[1].translated = "勇者\n踏上冒险".into();
        proj.entries[1].status = TranslationStatus::Machine;

        // 1. ManualTransFile.json
        let mtool = export_project_text(&proj, ExportFormat::ManualTransJson, false).unwrap();
        assert_eq!(detect_import_format(&mtool), ImportFormat::ManualTransJson);

        // 2. CSV UTF-8 BOM
        let csv = export_project_text(&proj, ExportFormat::Csv, false).unwrap();
        assert!(csv.starts_with('\u{FEFF}'));
        assert_eq!(detect_import_format(&csv), ImportFormat::Csv);

        // 3. TxtBilingual
        let bi = export_project_text(&proj, ExportFormat::TxtBilingual, false).unwrap();
        assert_eq!(detect_import_format(&bi), ImportFormat::TxtBilingual);

        // 4. ProjectJson
        let pjson = export_project_text(&proj, ExportFormat::ProjectJson, false).unwrap();
        assert_eq!(detect_import_format(&pjson), ImportFormat::ProjectJson);

        // Test merge modes on a fresh project
        let mut target = TranslationProject::new("g2", "Target");
        merge_extracted_items(
            &mut target,
            &[
                ("ポーション".into(), "".into()),
                ("勇者\n冒険へ".into(), "".into()),
                ("魔王, \"城\"".into(), "".into()),
            ],
        );
        target.entries[0].translated = "旧药水".into();
        target.entries[0].locked = true;
        target.entries[1].translated = "旧冒险".into();

        // FillUntranslated only fills index 2
        let rep1 = import_project_text(
            &mut target,
            &csv,
            ImportFormat::Auto,
            ImportMergeMode::FillUntranslated,
            false,
        )
        .unwrap();
        assert_eq!(rep1.skipped_existing, 1);
        assert_eq!(rep1.skipped_locked, 1);
        assert_eq!(target.entries[0].translated, "旧药水");
        assert_eq!(target.entries[1].translated, "旧冒险");

        // OverwriteUnlocked updates index 1 from TxtBilingual, skips locked index 0
        let rep2 = import_project_text(
            &mut target,
            &bi,
            ImportFormat::Auto,
            ImportMergeMode::OverwriteUnlocked,
            false,
        )
        .unwrap();
        assert_eq!(rep2.updated, 1);
        assert_eq!(rep2.skipped_locked, 1);
        assert_eq!(target.entries[0].translated, "旧药水");
        assert_eq!(target.entries[1].translated, "勇者\n踏上冒险");

        // OverwriteAll updates even locked index 0
        let rep3 = import_project_text(
            &mut target,
            &mtool,
            ImportFormat::Auto,
            ImportMergeMode::OverwriteAll,
            false,
        )
        .unwrap();
        assert_eq!(rep3.updated, 2);
        assert_eq!(target.entries[0].translated, "治疗药水");

        // TxtLines 1:1 roundtrip
        let lines_only = export_project_text(&proj, ExportFormat::TxtLines, true).unwrap();
        let mut target_lines = TranslationProject::new("g3", "Lines");
        merge_extracted_items(
            &mut target_lines,
            &[("ポーション".into(), "".into()), ("勇者\n冒険へ".into(), "".into())],
        );
        let rep4 = import_project_text(
            &mut target_lines,
            &lines_only,
            ImportFormat::TxtLines,
            ImportMergeMode::FillUntranslated,
            false,
        )
        .unwrap();
        assert_eq!(rep4.updated, 2);
        assert_eq!(target_lines.entries[1].translated, "勇者\n踏上冒险");
    }

    #[test]
    fn static_extractors_mvmz_tyrano_renpy() {
        let dir = TempDir::new("static_ext");

        // MV/MZ fixture
        let mv_data = dir.0.join("mv").join("data");
        fs::create_dir_all(&mv_data).unwrap();
        fs::write(
            mv_data.join("System.json"),
            r#"{"gameTitle":"魔王討伐","currencyUnit":"G","elements":["","炎"]}"#,
        )
        .unwrap();
        fs::write(
            mv_data.join("Items.json"),
            r#"[null,{"id":1,"name":"薬草","description":"HP回復","note":"<tag>"}]"#,
        )
        .unwrap();
        fs::write(
            mv_data.join("Map001.json"),
            r#"{"displayName":"始まりの村","events":[null,{"pages":[{"list":[{"code":401,"parameters":["ようこそ！"]},{"code":401,"parameters":["旅人よ"]},{"code":102,"parameters":[["はい","いいえ"]]}]}]}]}"#,
        )
        .unwrap();
        let mv_items = extract_static_game_text(&dir.0.join("mv"), EngineId::RmMvmz).unwrap();
        let mv_set: HashSet<String> = mv_items.into_iter().map(|(o, _)| o).collect();
        assert!(mv_set.contains("魔王討伐"));
        assert!(mv_set.contains("薬草"));
        assert!(!mv_set.contains("<tag>"));
        assert!(mv_set.contains("ようこそ！\n旅人よ"));
        assert!(mv_set.contains("はい"));

        // Tyrano fixture
        let ty_scen = dir.0.join("tyrano").join("data").join("scenario");
        fs::create_dir_all(&ty_scen).unwrap();
        fs::write(
            ty_scen.join("first.ks"),
            "; comment\n*start\n[chara_ptext name=\"アリス\"]\nこんにちは！[r]\n[glink text=\"進む\"]\n",
        )
        .unwrap();
        let ty_items =
            extract_static_game_text(&dir.0.join("tyrano"), EngineId::TyranoWebshell).unwrap();
        let ty_set: HashSet<String> = ty_items.into_iter().map(|(o, _)| o).collect();
        assert!(ty_set.contains("アリス"));
        assert!(ty_set.contains("こんにちは！"));
        assert!(!ty_set.contains("こんにちは！[r]"));
        assert!(ty_set.contains("進む"));

        // Ren'Py fixture
        let rp_game = dir.0.join("renpy").join("game");
        fs::create_dir_all(&rp_game).unwrap();
        fs::write(
            rp_game.join("script.rpy"),
            "label start:\n    e \"おはよう！\"\n    menu:\n        \"出かける\":\n            pass\n",
        )
        .unwrap();
        let rp_items = extract_static_game_text(&dir.0.join("renpy"), EngineId::Renpy).unwrap();
        let rp_set: HashSet<String> = rp_items.into_iter().map(|(o, _)| o).collect();
        assert!(rp_set.contains("おはよう！"));
        assert!(rp_set.contains("出かける"));
    }

    #[test]
    fn static_extractors_deep_mvmz_and_krkr() {
        let dir = TempDir::new("deep_ext");
        let mv_root = dir.0.join("mv_deep");
        let mv_data = mv_root.join("data");
        let mv_plugins = mv_root.join("js").join("plugins");
        fs::create_dir_all(&mv_data).unwrap();
        fs::create_dir_all(&mv_plugins).unwrap();

        fs::write(
            mv_data.join("MapInfos.json"),
            r#"[null,{"id":1,"name":"王都広場"}]"#,
        )
        .unwrap();
        fs::write(
            mv_data.join("Quests.json"),
            r#"[{"title":"幻の薬草を探せ","image":"quest_bg.png"}]"#,
        )
        .unwrap();
        fs::write(
            mv_data.join("Map001.json"),
            r#"{"displayName":"街","note":"<Title:秘密の部屋>\n<Eval:if(a>1){}>","events":[null,{"pages":[{"list":[{"code":102,"parameters":[["\\N[39]en(s[37])","その他①","変更しない"]]},{"code":122,"parameters":[10,10,0,4,"\"変数スクリプト\""]},{"code":357,"parameters":["Plugin","Cmd","",{ "label":"クエスト開始", "picture":"btn.png" }]},{"code":355,"parameters":["showToast(\"セーブ完了\"); // コメント"]}]}]}]}"#,
        )
        .unwrap();
        fs::write(
            mv_root.join("js").join("plugins.js"),
            r#"var $plugins = [{"name":"CustomHUD","status":true,"parameters":{"menuName":"日程表","nested":"{\"subLabel\":\"体力ゲージ\"}"}}];"#,
        )
        .unwrap();
        fs::write(
            mv_plugins.join("CustomHUD.js"),
            "/* @help ヘルプコメント */\nfunction draw() {\n  const ok = \"スタミナ不足\";\n  const img = \"bg_hud.png\";\n}\n",
        )
        .unwrap();

        let mv_items = extract_static_game_text(&mv_root, EngineId::RmMvmz).unwrap();
        let mv_set: HashSet<String> = mv_items.into_iter().map(|(o, _)| o).collect();
        assert!(!mv_set.contains("王都広場")); // MapInfos.json editor tree skipped
        assert!(mv_set.contains("街")); // Map001.displayName kept
        assert!(mv_set.contains("幻の薬草を探せ"));
        assert!(mv_set.contains("秘密の部屋"));
        assert!(mv_set.contains("クエスト開始"));
        assert!(mv_set.contains("セーブ完了"));
        assert!(mv_set.contains("変数スクリプト"));
        assert!(mv_set.contains("その他①"));
        assert!(mv_set.contains("変更しない"));
        assert!(!mv_set.contains("\\N[39]en(s[37])"));
        assert!(mv_set.contains("日程表"));
        assert!(mv_set.contains("体力ゲージ"));
        assert!(mv_set.contains("スタミナ不足"));
        assert!(!mv_set.contains("quest_bg.png"));
        assert!(!mv_set.contains("bg_hud.png"));
        assert!(!mv_set.contains("ヘルプコメント"));

        let kr_dir = dir.0.join("krkr").join("scenario");
        fs::create_dir_all(&kr_dir).unwrap();
        fs::write(
            kr_dir.join("first.ks"),
            "; comment\n*start\nようこそ、吉里吉里の世界へ。[p]\n",
        )
        .unwrap();
        let kr_items = extract_static_game_text(&dir.0.join("krkr"), EngineId::Krkr).unwrap();
        let kr_set: HashSet<String> = kr_items.into_iter().map(|(o, _)| o).collect();
        assert!(kr_set.contains("ようこそ、吉里吉里の世界へ。"));
    }

    #[test]
    fn create_list_and_delete_project() {
        let dir = TempDir::new("del_proj");
        let mut proj = load_or_create_project_in(&dir.0, "custom-demo", "Demo").unwrap();
        merge_extracted_items(&mut proj, &[("テスト".into(), "ctx".into())]);
        save_project_atomic_in(&dir.0, &proj).unwrap();
        assert_eq!(list_projects_in(&dir.0).unwrap().len(), 1);
        assert!(delete_project_in(&dir.0, "custom-demo").unwrap());
        assert_eq!(list_projects_in(&dir.0).unwrap().len(), 0);
        assert!(!delete_project_in(&dir.0, "custom-demo").unwrap());
    }

    #[test]
    fn prune_garbled_untranslated_entries_preserves_translated_and_locked() {
        let dir = TempDir::new("prune_garbled");
        let mut proj = load_or_create_project_in(&dir.0, "p1", "Test").unwrap();
        let now = now_unix_secs();
        proj.entries.push(TranslationEntry {
            original: "bad\u{001b}control".into(),
            translated: String::new(),
            context: "a.rpyc".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "䑓協".into(),
            translated: String::new(),
            context: "SRPG.dts".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "locked_bad\u{0007}".into(),
            translated: String::new(),
            context: "SRPG.dts".into(),
            status: TranslationStatus::Untranslated,
            locked: true,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "鉄の剣".into(),
            translated: "铁剑".into(),
            context: "SRPG.dts".into(),
            status: TranslationStatus::Reviewed,
            locked: false,
            warning: None,
            updated_at: now,
        });
        let pruned = prune_garbled_untranslated_entries(&mut proj, Some(EngineId::SrpgStudio));
        assert_eq!(pruned, 2);
        assert_eq!(proj.entries.len(), 2);
        assert!(proj.entries.iter().any(|e| e.original == "locked_bad\u{0007}"));
        assert!(proj.entries.iter().any(|e| e.original == "鉄の剣"));

        proj.entries.push(TranslationEntry {
            original: "行行動動力力".into(),
            translated: String::new(),
            context: "wolf.draw.seq".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "勇者の剣".into(),
            translated: String::new(),
            context: "wolf.common".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: now,
        });
        let wpruned = prune_garbled_untranslated_entries(&mut proj, Some(EngineId::WolfRpg));
        assert_eq!(wpruned, 1);
        assert!(proj.entries.iter().any(|e| e.original == "勇者の剣"));
        assert!(!proj.entries.iter().any(|e| e.original == "行行動動力力"));

        // Machine-translated wolf.draw.seq and transient wolf.title are also pruned by
        // prune_polluted_single_char_entries while Reviewed/locked/real titles are preserved.
        proj.entries.push(TranslationEntry {
            original: "ここのの物物語語".into(),
            translated: "这里的故事".into(),
            context: "wolf.draw.seq".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "Starting up, initializing system ////".into(),
            translated: "正在启动".into(),
            context: "wolf.title".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "妹！せいかつ　～ファンタジー～".into(),
            translated: "妹！生活～幻想～".into(),
            context: "wolf.title".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "手動確認済み".into(),
            translated: "已人工校对".into(),
            context: "wolf.draw.seq".into(),
            status: TranslationStatus::Reviewed,
            locked: false,
            warning: None,
            updated_at: now,
        });
        let p2 = prune_polluted_single_char_entries(&mut proj);
        assert_eq!(p2, 2);
        assert!(!proj.entries.iter().any(|e| e.original == "ここのの物物語語"));
        assert!(!proj.entries.iter().any(|e| e.original.contains("Starting up")));
        assert!(proj.entries.iter().any(|e| e.original == "妹！せいかつ　～ファンタジー～"));
        assert!(proj.entries.iter().any(|e| e.original == "手動確認済み"));
    }

    #[test]
    fn single_kana_and_punct_rejected_and_pruned() {
        assert!(!is_translatable_text("の"));
        assert!(!is_translatable_text("ち"));
        assert!(!is_translatable_text("を"));
        assert!(!is_translatable_text("。"));
        assert!(!is_translatable_text("ァ"));
        assert!(!is_translatable_text("…"));
        assert!(is_translatable_text("炎"));
        assert!(is_translatable_text("薬草瓶"));
        assert!(is_translatable_text("HP"));

        let dir = TempDir::new("prune_single_char");
        let mut proj = load_or_create_project_in(&dir.0, "p_single", "Test").unwrap();
        let now = now_unix_secs();
        proj.entries.push(TranslationEntry {
            original: "の".into(),
            translated: "加".into(),
            context: "Window_Base.draw_text".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "鎧".into(),
            translated: "铠".into(),
            context: "Window_Base.draw_text".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "炎".into(),
            translated: "火".into(),
            context: "Elements".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        proj.entries.push(TranslationEntry {
            original: "の".into(),
            translated: "的".into(),
            context: "Window_Base.draw_text".into(),
            status: TranslationStatus::Reviewed,
            locked: true,
            warning: None,
            updated_at: now,
        });
        let pruned = prune_polluted_single_char_entries(&mut proj);
        assert_eq!(pruned, 2);
        assert_eq!(proj.entries.len(), 2);
        assert!(proj.entries.iter().any(|e| e.original == "炎" && e.context == "Elements"));
        assert!(proj.entries.iter().any(|e| e.original == "の" && e.locked));
    }

    #[test]
    fn tightened_filters_and_stale_junk_pruning() {
        assert!(!is_translatable_text("100%"));
        assert!(!is_translatable_text("43:53:30"));
        assert!(!is_translatable_text("17/100"));
        assert!(!is_translatable_text("-----"));
        assert!(!is_translatable_text("……？"));
        assert!(!is_translatable_text("「……」"));
        assert!(!is_translatable_text("\\pop[960,700]..."));
        assert!(!is_translatable_text("[config.version]"));
        assert!(!is_translatable_text("&f.day"));
        assert!(!is_translatable_text("H"));
        assert!(is_translatable_text("円"));
        assert!(is_translatable_text("はい"));
        assert!(is_translatable_text("ON"));
        assert!(is_translatable_text("HP"));

        assert!(!is_safe_code_string("$gameParty.members(); // パーティメンバー"));
        assert!(!is_safe_code_string("Error:(来自LiuYue)未知错误"));
        assert!(!is_safe_code_string("イベント高速化禁止 - DisableFastForward.js"));
        assert!(is_safe_code_string("秘密の部屋"));

        let mut proj = TranslationProject::new("p", "Test");
        let now = now_unix_secs();
        let mut push = |orig: &str, tr: &str, ctx: &str, locked: bool| {
            proj.entries.push(TranslationEntry {
                original: orig.into(),
                translated: tr.into(),
                context: ctx.into(),
                status: if tr.is_empty() {
                    TranslationStatus::Untranslated
                } else {
                    TranslationStatus::Machine
                },
                locked,
                warning: None,
                updated_at: now,
            });
        };
        push("43:53:30", "", "Window_Base.draw_text", false);
        push("王都広場", "", "MapInfo#1", false);
        push("$gameParty.members(); // メンバー", "", "PluginParam:SceneCustomMenu", false);
        push("日差し,-30,0.35,3.5,0.6", "", "Map001.note", false);
        push("こんにちは！", "", "Map001.E1", false);
        push("43:53:30", "已翻译保留", "Window_Base.draw_text", false);

        let pruned = prune_garbled_untranslated_entries(&mut proj, Some(EngineId::RmMvmz));
        assert_eq!(pruned, 4);
        assert_eq!(proj.entries.len(), 2);
        assert!(proj.entries.iter().any(|e| e.original == "こんにちは！"));
        assert!(proj.entries.iter().any(|e| e.translated == "已翻译保留"));
    }

    #[test]
    fn js_and_plugin_param_filtering() {
        let js = r#"
            const p = PluginManager.parameters('MOG_ActorHud');
            const x = Number(p['平移-整个固定框 X'] || 0);
            PluginManager.registerCommand(pluginName, '選択肢表示', args => {});
            const cfg = { '説明': 'desc', label: "本日の仕事" };
            if (mode === "選択肢追加") { throw new Error("条件エラー"); }
            const soldOut = "売切れ";
        "#;
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        extract_js_string_literals(js, "PluginJS:Test.js", &mut out, &mut seen);
        let texts: HashSet<String> = out.into_iter().map(|(o, _)| o).collect();
        assert!(texts.contains("本日の仕事"));
        assert!(texts.contains("売切れ"));
        assert!(!texts.contains("平移-整个固定框 X"));
        assert!(!texts.contains("選択肢表示"));
        assert!(!texts.contains("説明"));
        assert!(!texts.contains("選択肢追加"));
        assert!(!texts.contains("条件エラー"));

        let val: Value = serde_json::from_str(
            r#"{
                "平移-整个固定框 X": "10",
                "资源-怒气数值": "HUD_Rage",
                "key": "右クリック",
                "helpText": "アクターを選択してください。"
            }"#,
        )
        .unwrap();
        let mut p_out = Vec::new();
        let mut p_seen = HashSet::new();
        extract_json_value_recursive(&val, "", "PluginParam:Test", 0, &mut p_out, &mut p_seen);
        let p_texts: HashSet<String> = p_out.into_iter().map(|(o, _)| o).collect();
        assert!(p_texts.contains("アクターを選択してください。"));
        assert!(!p_texts.contains("右クリック"));
        assert!(!p_texts.contains("HUD_Rage"));
    }

    #[test]
    fn renpy_file_time_rejected_and_pruned() {
        assert!(!is_translatable_text("{#file_time}%A, %d %B %Y, %H:%M"));
        assert!(!is_translatable_text(
            "{#file_time}{#weekday}Sunday, 13 {#month}December 2026, 20:36"
        ));
        assert!(!is_translatable_text(
            "{#file_time}2026年12月13日 {#weekday}Sunday, 20:36"
        ));
        assert!(!is_translatable_text("%A, %d %B %Y, %H:%M"));
        assert!(!is_translatable_text("%Y-%m-%d %H:%M"));
        assert!(!is_translatable_text("%-d/%m/%Y"));

        assert!(is_translatable_text("Sunday, 13 December 2026, 20:36"));
        assert!(is_translatable_text("Day %d"));
        assert!(is_translatable_text("0日目    08:00"));
        assert!(is_translatable_text("Great! What do you think of Thursday?"));

        let mut proj = TranslationProject::new("p_ft", "Test");
        let now = now_unix_secs();
        let mut push = |orig: &str, tr: &str, ctx: &str, status: TranslationStatus, locked: bool| {
            proj.entries.push(TranslationEntry {
                original: orig.into(),
                translated: tr.into(),
                context: ctx.into(),
                status,
                locked,
                warning: None,
                updated_at: now,
            });
        };
        push(
            "{#file_time}%A, %d %B %Y, %H:%M",
            "{#file_time}%Y年%m月%d日 %A, %H:%M",
            "renpy.string",
            TranslationStatus::Machine,
            false,
        );
        push(
            "{#file_time}{#weekday}Sunday, 13 {#month}December 2026, 20:36",
            "{#file_time}{#weekday}2026年12月13日 星期日, 20:36",
            "renpy.text",
            TranslationStatus::Machine,
            false,
        );
        push(
            "%Y-%m-%d %H:%M",
            "",
            "renpy.string",
            TranslationStatus::Untranslated,
            false,
        );
        push(
            "{#file_time}%A, %d %B %Y, %H:%M",
            "锁定保留",
            "renpy.string",
            TranslationStatus::Machine,
            true,
        );
        push(
            "{#file_time}{#weekday}Sunday, 13 {#month}December 2026, 20:36",
            "人工校对保留",
            "renpy.text",
            TranslationStatus::Reviewed,
            false,
        );
        push(
            "Hello, world!",
            "你好，世界！",
            "renpy.say",
            TranslationStatus::Machine,
            false,
        );

        let pruned = prune_polluted_single_char_entries(&mut proj);
        assert_eq!(pruned, 3);
        assert_eq!(proj.entries.len(), 3);
        assert!(proj.entries.iter().any(|e| e.translated == "锁定保留"));
        assert!(proj.entries.iter().any(|e| e.translated == "人工校对保留"));
        assert!(proj.entries.iter().any(|e| e.original == "Hello, world!"));
    }

    #[test]
    fn heal_corrupted_renpy_markup_repairs_or_clears() {
        let mut proj = TranslationProject::new("p_heal", "Test");
        let now = now_unix_secs();
        let mut push = |orig: &str, tr: &str, ctx: &str, status: TranslationStatus, locked: bool, warn: Option<&str>| {
            proj.entries.push(TranslationEntry {
                original: orig.into(),
                translated: tr.into(),
                context: ctx.into(),
                status,
                locked,
                warning: warn.map(|s| s.into()),
                updated_at: now,
            });
        };
        push(
            "Why the hell do I keep staring at my [mom]'s breasts?",
            "我他妈为什么一直盯着我[妈]的胸看？",
            "renpy.text",
            TranslationStatus::Machine,
            false,
            Some("缺少控制符: [mom]"),
        );
        push(
            "{i}Hi{/i}",
            "{i}你好",
            "renpy.text",
            TranslationStatus::Machine,
            false,
            Some("缺少控制符: {/i}"),
        );
        push(
            "Staring at [mom]",
            "盯着[妈]",
            "renpy.text",
            TranslationStatus::Machine,
            true,
            Some("缺少控制符: [mom]"),
        );
        push(
            "Staring at [dad]",
            "盯着[爸]",
            "renpy.text",
            TranslationStatus::Reviewed,
            false,
            Some("缺少控制符: [dad]"),
        );

        let (repaired, cleared) = heal_corrupted_renpy_markup_entries(&mut proj);
        assert_eq!(repaired, 1);
        assert_eq!(cleared, 1);
        assert_eq!(proj.entries[0].translated, "我他妈为什么一直盯着我[mom]的胸看？");
        assert_eq!(proj.entries[0].warning, None);
        assert_eq!(proj.entries[1].translated, "");
        assert_eq!(proj.entries[1].status, TranslationStatus::Untranslated);
        assert_eq!(proj.entries[1].warning, None);
        assert_eq!(proj.entries[2].translated, "盯着[妈]");
        assert_eq!(proj.entries[3].translated, "盯着[爸]");
    }

    #[test]
    fn backflow_and_already_chinese_detection_and_pruning() {
        let mut proj = TranslationProject::new("p_bf", "Test");
        proj.target_lang = "zh-CN".into();
        let now = now_unix_secs();
        let mut push = |orig: &str, tr: &str, ctx: &str, status: TranslationStatus, locked: bool| {
            proj.entries.push(TranslationEntry {
                original: orig.into(),
                translated: tr.into(),
                context: ctx.into(),
                status,
                locked,
                warning: None,
                updated_at: now,
            });
        };

        // Authentic English entries
        push("If [jen] is in there, I'm dead.", "如果[jen]在里面，我就死定了。", "renpy.say", TranslationStatus::Machine, false);
        push("{size=+8}To the tough guy!{/size}", "{size=+8}敬硬汉！{/size}", "renpy.text", TranslationStatus::Machine, false);
        push("What is going on here?", "这里发生什么事了？", "renpy.say", TranslationStatus::Machine, false);
        // Backflow & player-typed Chinese entries in EN project
        push("如果Guinevere在里面，我就死定了。", "如果Guinevere在里面，我就死定了。", "renpy.say", TranslationStatus::Machine, false);
        push("敬硬汉！", "敬硬汉！", "renpy.text", TranslationStatus::Machine, false);
        push("耳神", "耳神", "renpy.string", TranslationStatus::Machine, false);
        push("Locked Chinese", "已锁定", "renpy.text", TranslationStatus::Machine, false);
        push("如果Locked在里面，我就死定了。", "", "renpy.say", TranslationStatus::Untranslated, true);

        let matcher = TranslationBackflowMatcher::from_project(&proj);
        assert!(matcher.matches("如果Guinevere在里面，我就死定了。"));
        assert!(matcher.matches("敬硬汉！"));
        assert!(!matcher.matches("What is going on here?"));

        let pruned = prune_chinese_backflow_entries(&mut proj);
        assert_eq!(pruned, 3);
        assert!(!proj.entries.iter().any(|e| e.original == "如果Guinevere在里面，我就死定了。"));
        assert!(!proj.entries.iter().any(|e| e.original == "敬硬汉！"));
        assert!(!proj.entries.iter().any(|e| e.original == "耳神"));
        assert!(proj.entries.iter().any(|e| e.original == "如果Locked在里面，我就死定了。" && e.locked));

        // Japanese project: preserve pure-Kanji Japanese words, catch Simplified Chinese sentences
        let mut jp_proj = TranslationProject::new("p_jp", "JP");
        jp_proj.target_lang = "zh-CN".into();
        for kana in ["こんにちは", "ありがとう", "さようなら"] {
            jp_proj.entries.push(TranslationEntry {
                original: kana.into(),
                translated: "你好".into(),
                context: "Window_Base.draw_text_ex".into(),
                status: TranslationStatus::Machine,
                locked: false,
                warning: None,
                updated_at: now,
            });
        }
        jp_proj.entries.push(TranslationEntry {
            original: "設定".into(),
            translated: "设置".into(),
            context: "Menu".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        jp_proj.entries.push(TranslationEntry {
            original: "冒険者".into(),
            translated: "冒险者".into(),
            context: "Menu".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        jp_proj.entries.push(TranslationEntry {
            original: "不幸".into(),
            translated: "不幸".into(),
            context: "wolf.db.user".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        jp_proj.entries.push(TranslationEntry {
            original: "Line A\nLine B".into(),
            translated: "第一行文本\n第二行文本".into(),
            context: "Window_Base.draw_text_ex".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        jp_proj.entries.push(TranslationEntry {
            original: "第一行文本\n第二行文本".into(),
            translated: "第一行文本\n第二行文本".into(),
            context: "Window_Base.draw_text_ex".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        jp_proj.entries.push(TranslationEntry {
            original: "闭嘴！赶紧把腿张开！".into(),
            translated: "闭嘴！赶紧把腿张开！".into(),
            context: "".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        jp_proj.entries.push(TranslationEntry {
            original: "誓約Lv0\r\n【会心率+5%/命中率+5%】".into(),
            translated: "".into(),
            context: "Skills.description".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: now,
        });
        jp_proj.entries.push(TranslationEntry {
            original: "__作戦会議".into(),
            translated: "".into(),
            context: "CommonEvents".into(),
            status: TranslationStatus::Untranslated,
            locked: false,
            warning: None,
            updated_at: now,
        });
        jp_proj.entries.push(TranslationEntry {
            original: "機械音声".into(),
            translated: "机械音".into(),
            context: "Actors".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        jp_proj.entries.push(TranslationEntry {
            original: "中央起点".into(),
            translated: "中央起点".into(),
            context: "wolf.db.user".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });

        let jp_pruned = prune_chinese_backflow_entries(&mut jp_proj);
        assert_eq!(jp_pruned, 2);
        assert!(jp_proj.entries.iter().any(|e| e.original == "設定"));
        assert!(jp_proj.entries.iter().any(|e| e.original == "冒険者"));
        assert!(jp_proj.entries.iter().any(|e| e.original == "不幸"));
        assert!(jp_proj.entries.iter().any(|e| e.original == "誓約Lv0\r\n【会心率+5%/命中率+5%】"));
        assert!(jp_proj.entries.iter().any(|e| e.original == "__作戦会議"));
        assert!(jp_proj.entries.iter().any(|e| e.original == "機械音声"));
        assert!(jp_proj.entries.iter().any(|e| e.original == "中央起点"));
        assert!(!jp_proj.entries.iter().any(|e| e.original == "第一行文本\n第二行文本"));
        assert!(!jp_proj.entries.iter().any(|e| e.original == "闭嘴！赶紧把腿张开！"));

        // \n<...> stripping, \n[1] interpolation matching, and short Simplified Chinese backflow ("支线 (4)", "一同冒险的幼女。\n")
        let mut mv_proj = TranslationProject::new("p_mv_bf", "MV");
        mv_proj.target_lang = "zh-CN".into();
        for kana in ["こんにちは", "ありがとう", "さようなら"] {
            mv_proj.entries.push(TranslationEntry {
                original: kana.into(),
                translated: "你好".into(),
                context: "drawTextEx".into(),
                status: TranslationStatus::Machine,
                locked: false,
                warning: None,
                updated_at: now,
            });
        }
        mv_proj.entries.push(TranslationEntry {
            original: "\\n<プラネッタ>こんにちは".into(),
            translated: "\\n<普拉涅塔>你好啊".into(),
            context: "message".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        mv_proj.entries.push(TranslationEntry {
            original: "共に冒険をしている少女。\n\\n[1]に絶大な信頼を置いている。".into(),
            translated: "一同冒险的少女。\n对\\n[1]抱有极大的信赖。".into(),
            context: "drawTextEx".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        let mv_matcher = TranslationBackflowMatcher::from_project(&mv_proj);
        assert!(mv_matcher.matches("你好啊"));
        assert!(mv_matcher.matches_for_project("一同冒险的少女。\n对ミミカミ抱有极大的信赖。", true));
        assert!(is_already_target_chinese("一同冒险的幼女。\n", true));
        assert!(is_already_target_chinese("支线 (4)", true));
        assert!(is_already_target_chinese("\\n<普拉涅塔>一同冒险的少女。", true));
        assert!(!is_already_target_chinese("少女", true));
        assert!(!is_already_target_chinese("幼女", true));
        assert!(!is_already_target_chinese("冒険者", true));
        // Genuine Japanese kanji words sharing CP932 codepoints must NOT be misclassified as Chinese backflow
        assert!(!is_already_target_chinese("紅裙", true));
        assert!(!is_already_target_chinese("軌迹", true));
        assert!(!is_already_target_chinese("黑騎士", true));
    }

    #[test]
    fn heal_corrupted_control_code_entries_clears_unlocked_machine_only() {
        let mut proj = TranslationProject::new("p_heal_cc", "Test");
        let now = now_unix_secs();
        let mut push = |orig: &str, tr: &str, status: TranslationStatus, locked: bool| {
            proj.entries.push(TranslationEntry {
                original: orig.into(),
                translated: tr.into(),
                context: "drawTextEx".into(),
                status,
                locked,
                warning: None,
                updated_at: now,
            });
        };
        // Corrupted critical \n[1] (unlocked Machine) -> MUST heal
        push(
            "共に冒険をしている少女。\n\\n[1]に絶大な信頼を置いている。",
            "一同冒险的少女。\n\\n对[1]抱有极大的信赖。",
            TranslationStatus::Machine,
            false,
        );
        // Existing English-name entry (Planetta) -> MUST NOT auto-clear
        push("プラネッタ", "Planetta", TranslationStatus::Machine, false);
        // Non-fatal timing/pause code missing -> MUST NOT auto-clear
        push("まだ\\.続く\\^", "还在继续", TranslationStatus::Machine, false);
        // Locked corrupted entry -> MUST NOT auto-clear
        push("\\n[1]の服", "\\n的[1]衣服", TranslationStatus::Machine, true);
        // Reviewed corrupted entry -> MUST NOT auto-clear
        push("\\P[1]の剣", "的剑", TranslationStatus::Reviewed, false);
        // Valid uppercase \N[1] for \n[1] -> MUST NOT auto-clear
        push("\\n[1]の盾", "\\N[1]的盾", TranslationStatus::Machine, false);
        // Plain English UI bracket label translated -> MUST NOT auto-clear
        push("[Quest] Defeat the slime", "[任务] 击败史莱姆", TranslationStatus::Machine, false);

        let healed = heal_corrupted_control_code_entries(&mut proj);
        assert_eq!(healed, 1);
        assert_eq!(proj.entries[0].translated, "");
        assert_eq!(proj.entries[0].status, TranslationStatus::Untranslated);
        assert_eq!(proj.entries[1].translated, "Planetta");
        assert_eq!(proj.entries[2].translated, "还在继续");
        assert_eq!(proj.entries[3].translated, "\\n的[1]衣服");
        assert_eq!(proj.entries[4].translated, "的剑");
        assert_eq!(proj.entries[5].translated, "\\N[1]的盾");
        assert_eq!(proj.entries[6].translated, "[任务] 击败史莱姆");
    }

    #[test]
    fn heal_corrupted_control_code_entries_clears_literal_newline_hallucinations() {
        let mut proj = TranslationProject::new("p_heal_lit_nl", "Test");
        let now = now_unix_secs();
        let mut push = |orig: &str, tr: &str, ctx: &str, status: TranslationStatus, locked: bool| {
            proj.entries.push(TranslationEntry {
                original: orig.into(),
                translated: tr.into(),
                context: ctx.into(),
                status,
                locked,
                warning: None,
                updated_at: now,
            });
        };
        // 0: Mode A (WaifuAcademy) unlocked Machine -> MUST heal
        push(
            "Thank you, [player_name]-kun! You don't know how much this means to me!",
            "谢谢你，\\n[player_name]君！你不知道这对我来说有多重要！",
            "renpy.say",
            TranslationStatus::Machine,
            false,
        );
        // 1: Mode B (Ren'Py double-escaped multiline) unlocked Machine -> MUST heal
        push(
            "That's pretty presumptuous of you\n(Though probably true...)",
            "你这话说得可真够自以为是\\n（不过大概是真的……）",
            "renpy.say",
            TranslationStatus::Machine,
            false,
        );
        // 2: Mode B (RGSS double-escaped multiline) unlocked Machine -> MUST heal
        push(
            "俺の名前はレオン\n職業は錬金術師\n",
            "我的名字是莱昂\\n职业是炼金师\\n",
            "Window_Base.escape",
            TranslationStatus::Machine,
            false,
        );
        // 3: Locked Mode A -> MUST NOT auto-clear
        push(
            "Thank you, [player_name]-kun!",
            "谢谢你，\\n[player_name]君！",
            "renpy.say",
            TranslationStatus::Machine,
            true,
        );
        // 4: Reviewed Mode B -> MUST NOT auto-clear
        push(
            "Line1\nLine2",
            "第一行\\n第二行",
            "renpy.say",
            TranslationStatus::Reviewed,
            false,
        );
        // 5: Legitimate WOLF RPG literal \n preserved -> MUST NOT auto-clear
        push(
            "一行目\\n二行目",
            "第一行\\n第二行",
            "wolf.common",
            TranslationStatus::Machine,
            false,
        );

        let healed = heal_corrupted_control_code_entries(&mut proj);
        assert_eq!(healed, 3);
        assert_eq!(proj.entries[0].translated, "");
        assert_eq!(proj.entries[0].status, TranslationStatus::Untranslated);
        assert_eq!(proj.entries[1].translated, "");
        assert_eq!(proj.entries[1].status, TranslationStatus::Untranslated);
        assert_eq!(proj.entries[2].translated, "");
        assert_eq!(proj.entries[2].status, TranslationStatus::Untranslated);
        assert_eq!(proj.entries[3].translated, "谢谢你，\\n[player_name]君！");
        assert_eq!(proj.entries[4].translated, "第一行\\n第二行");
        assert_eq!(proj.entries[5].translated, "第一行\\n第二行");
    }

    #[test]
    fn commit3_context_upgrade_roster_hard_preserve_and_self_heal() {
        use std::collections::HashSet;
        assert_eq!(HEAL_VALIDATOR_VERSION, 7);

        let mut proj = TranslationProject::new("commit3-test", "Commit3");
        proj.entries.push(TranslationEntry {
            original: "Camila".into(),
            translated: "卡米拉".into(),
            context: "renpy.text".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        // merge_extracted_items upgrades generic context -> speaker context
        let added = merge_extracted_items(&mut proj, &[("Camila".into(), "renpy.who".into())]);
        assert_eq!(added, 0);
        assert_eq!(proj.entries[0].context, "renpy.who");

        // Add various speakers, roles, and overrides
        proj.entries.push(TranslationEntry {
            original: "Cafeteria worker".into(),
            translated: "食堂员工".into(),
            context: "renpy.who".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "Professor Burke".into(),
            translated: "伯克教授".into(),
            context: "renpy.who".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "Random Thot".into(),
            translated: "路人辣妹".into(),
            context: "renpy.who".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "Daddy".into(),
            translated: "爸爸".into(),
            context: "renpy.who".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "ISABELLA / JILL".into(),
            translated: "伊莎贝拉 / 吉尔".into(),
            context: "renpy.who".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "{color=#c55ffc}Camila{/color} [rew_camila_unlocked_sum]".into(),
            translated: "{color=#c55ffc}卡米拉{/color} [rew_camila_unlocked_sum]".into(),
            context: "renpy.text".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "LockedName".into(),
            translated: "锁定名".into(),
            context: "renpy.who".into(),
            status: TranslationStatus::Machine,
            locked: true,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "ReviewedName".into(),
            translated: "审核名".into(),
            context: "renpy.who".into(),
            status: TranslationStatus::Reviewed,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "Overridden".into(),
            translated: "覆盖译名".into(),
            context: "renpy.who".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.term_glossary
            .insert("overridden".into(), "覆盖译名".into());
        proj.auto_character_names.push("Yui".into());
        let mut custom = HashSet::new();
        custom.insert("Mimikami".into());

        let roster = collect_project_character_roster(&proj, &custom);
        assert!(roster.iter().any(|n| n == "Camila"));
        assert!(roster.iter().any(|n| n == "ISABELLA"));
        assert!(roster.iter().any(|n| n == "JILL"));
        assert!(roster.iter().any(|n| n == "Yui"));
        assert!(roster.iter().any(|n| n == "Mimikami"));
        assert!(!roster.iter().any(|n| n == "Cafeteria worker"));
        assert!(!roster.iter().any(|n| n == "Professor Burke"));
        assert!(!roster.iter().any(|n| n == "Random Thot"));
        assert!(!roster.iter().any(|n| n == "Daddy"));
        assert!(!roster.iter().any(|n| n == "Overridden"));

        // Hard-preserve checks
        assert!(should_hard_preserve_standalone_name(
            "Mimikami",
            "renpy.text",
            &proj,
            &custom,
            true
        ));
        assert!(should_hard_preserve_standalone_name(
            "{color=#c55ffc}Camila{/color} [rew_camila_unlocked_sum]",
            "renpy.text",
            &proj,
            &custom,
            true
        ));
        assert!(!should_hard_preserve_standalone_name(
            "Overridden",
            "renpy.who",
            &proj,
            &custom,
            true
        ));
        assert!(!should_hard_preserve_standalone_name(
            "Daddy",
            "renpy.who",
            &proj,
            &custom,
            true
        ));

        // Self-heal resets Machine standalone/wrapped/paired confirmed names, preserves others
        let healed = heal_preserved_character_name_entries(&mut proj, &custom, true);
        assert_eq!(healed, 3);
        assert_eq!(proj.entries[0].translated, "Camila");
        assert_eq!(proj.entries[1].translated, "食堂员工");
        assert_eq!(proj.entries[2].translated, "伯克教授");
        assert_eq!(proj.entries[3].translated, "路人辣妹");
        assert_eq!(proj.entries[4].translated, "爸爸");
        assert_eq!(proj.entries[5].translated, "ISABELLA / JILL");
        assert_eq!(
            proj.entries[6].translated,
            "{color=#c55ffc}Camila{/color} [rew_camila_unlocked_sum]"
        );
        assert_eq!(proj.entries[7].translated, "锁定名");
        assert_eq!(proj.entries[8].translated, "审核名");
        assert_eq!(proj.entries[9].translated, "覆盖译名");
    }

    #[test]
    fn bracket_filters_file_time_escaped_dup_heal_and_backflow_post_sub() {
        // 1. Broad bracket-filter fix in is_translatable_text
        assert!(is_translatable_text("[[We want you! {b}Yay!{/b}]"));
        assert!(is_translatable_text("[Press Enter]"));
        assert!(is_translatable_text("[Key Item]"));
        assert!(is_translatable_text("[メインメニュー]"));
        assert!(is_translatable_text("[[beep]"));
        assert!(is_translatable_text("{{ok}"));
        assert!(is_translatable_text(r"\[CLICK!]"));
        assert!(!is_translatable_text("[player_name]"));
        assert!(!is_translatable_text("{player}"));
        assert!(!is_translatable_text("{0}"));

        // 2. is_renpy_file_time_text skips [[, {{, \[, \{
        assert!(!is_renpy_file_time_text("%H:%M [[something]"));
        assert!(!is_renpy_file_time_text("%H:%M {{note}"));
        assert!(!is_renpy_file_time_text(r"%H:%M \[note]"));
        assert!(!is_renpy_file_time_text(r"%H:%M \{note}"));
        assert!(is_renpy_file_time_text("%H:%M [note]"));
        assert!(is_renpy_file_time_text("{#file_time}%H:%M"));

        // 3. heal_escaped_bracket_duplicate_entries removes unlocked non-Reviewed single-[ dup only
        let mut proj = TranslationProject::new("esc-dup", "EscDup");
        let now = now_unix_secs();
        let mut push = |orig: &str, tr: &str, ctx: &str, status: TranslationStatus, locked: bool| {
            proj.entries.push(TranslationEntry {
                original: orig.into(),
                translated: tr.into(),
                context: ctx.into(),
                status,
                locked,
                warning: None,
                updated_at: now,
            });
        };
        push(
            "TV: [[HONEYBEE: Don't miss it!]",
            "电视：[[HONEYBEE：别错过！]",
            "renpy.string",
            TranslationStatus::Machine,
            false,
        );
        push(
            "TV: [HONEYBEE: Don't miss it!]",
            "电视：[HONEYBEE: Don't miss it!]",
            "renpy.say",
            TranslationStatus::Machine,
            false,
        );
        push(
            "[[Locked dup]",
            "[[锁定]",
            "renpy.string",
            TranslationStatus::Machine,
            false,
        );
        push(
            "[Locked dup]",
            "[锁定]",
            "renpy.say",
            TranslationStatus::Machine,
            true,
        );
        push(
            "[[Reviewed dup]",
            "[[已审核]",
            "renpy.string",
            TranslationStatus::Machine,
            false,
        );
        push(
            "[Reviewed dup]",
            "[已审核]",
            "renpy.say",
            TranslationStatus::Reviewed,
            false,
        );
        push(
            "[[Non-renpy dup]",
            "[[非RenPy]",
            "renpy.string",
            TranslationStatus::Machine,
            false,
        );
        push(
            "[Non-renpy dup]",
            "[非RenPy]",
            "drawText",
            TranslationStatus::Machine,
            false,
        );
        push(
            "[[We want you! {b}Yay!{/b}]",
            "[[我们要你！{b}耶！{/b}]",
            "renpy.say",
            TranslationStatus::Machine,
            false,
        );

        let removed = heal_escaped_bracket_duplicate_entries(&mut proj);
        assert_eq!(removed, 1);
        assert!(!proj
            .entries
            .iter()
            .any(|e| e.original == "TV: [HONEYBEE: Don't miss it!]"));
        assert!(proj
            .entries
            .iter()
            .any(|e| e.original == "TV: [[HONEYBEE: Don't miss it!]"));
        assert!(proj.entries.iter().any(|e| e.original == "[Locked dup]"));
        assert!(proj.entries.iter().any(|e| e.original == "[Reviewed dup]"));
        assert!(proj.entries.iter().any(|e| e.original == "[Non-renpy dup]"));

        // 4. TranslationBackflowMatcher recognizes unescaped [[ -> [ post-substitute outputs
        let mut bf_proj = TranslationProject::new("esc-bf", "EscBf");
        bf_proj.entries.push(TranslationEntry {
            original: "[[We want you! {b}Yay!{/b}]".into(),
            translated: "[[我们要你！{b}耶！{/b}]".into(),
            context: "renpy.say".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        bf_proj.entries.push(TranslationEntry {
            original: "[[Notice] Welcome to class [player]".into(),
            translated: "[[通知] 欢迎来到班级 [player]".into(),
            context: "renpy.say".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        bf_proj.entries.push(TranslationEntry {
            original: "Line 1\nSecond line [[ok]".into(),
            translated: "第一行\n第二行 [[好的]".into(),
            context: "renpy.say".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        bf_proj.entries.push(TranslationEntry {
            original: "TV: [[HONEYBEE: the home of the one-and-only secret sauce!]".into(),
            translated: "电视：[[HONEYBEE：独一无二的秘密酱料之家！]".into(),
            context: "renpy.string".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        bf_proj.entries.push(TranslationEntry {
            original: "[[[player_name]]".into(),
            translated: "[[[player_name]]_shown".into(),
            context: "renpy.say".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: now,
        });
        let matcher = TranslationBackflowMatcher::from_project(&bf_proj);
        assert!(matcher.matches("[[我们要你！{b}耶！{/b}]"));
        assert!(matcher.matches("[我们要你！{b}耶！{/b}]"));
        assert!(matcher.matches("[我们要你！耶！]"));
        assert!(matcher.matches("[通知] 欢迎来到班级 Alice"));
        // Literal [[...] must NOT turn into wildcard holes matching unrelated text
        assert!(!matcher.matches("[别的东西] 欢迎来到班级 Alice"));
        assert!(!matcher.matches("大家 欢迎来到班级 吧"));
        assert!(matcher.matches("电视：[HONEYBEE：独一无二的秘密酱料之家！]"));
        assert!(!matcher.matches("电视：今晚有暴雨。"));
        assert!(!matcher.matches("电视：[DIFFERENT UNTRANSLATED AD]"));
        assert!(!matcher.matches("[[Anything else]"));
        assert!(matcher.matches("第一行\n第二行 [好的]"));
    }

    #[test]
    fn heal_v7_clears_stray_brace_empty_tag_backslash_and_printf_errors() {
        assert_eq!(HEAL_VALIDATOR_VERSION, 7);
        let mut proj = TranslationProject::new("heal-v7", "HealV7");
        proj.entries.push(TranslationEntry {
            original: "Hello".into(),
            translated: "你好}".into(),
            context: "renpy.say".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "Hello".into(),
            translated: "你好 {}".into(),
            context: "renpy.say".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "Show %%s".into(),
            translated: "显示 %s".into(),
            context: "renpy.string".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "Score: +10% score and 100% honest".into(),
            translated: "分数：+10% 分数，100% 诚实".into(),
            context: "renpy.say".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: r"Menu \{foo\}".into(),
            translated: r"菜单 \{foo\}".into(),
            context: "Map001.json".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        proj.entries.push(TranslationEntry {
            original: "{{ok}".into(),
            translated: "{{好}}".into(),
            context: "renpy.say".into(),
            status: TranslationStatus::Machine,
            locked: false,
            warning: None,
            updated_at: 1,
        });
        let (repaired, cleared) = heal_corrupted_renpy_markup_entries(&mut proj);
        assert_eq!(repaired, 0);
        assert_eq!(cleared, 4);
        assert_eq!(proj.entries[0].translated, "");
        assert_eq!(proj.entries[1].translated, "");
        assert_eq!(proj.entries[2].translated, "");
        assert_eq!(proj.entries[3].translated, "分数：+10% 分数，100% 诚实");
        assert_eq!(proj.entries[4].translated, r"菜单 \{foo\}");
        assert_eq!(proj.entries[5].translated, "");
    }

    #[test]
    fn tag_stripped_url_and_anchor_placeholder_filtering() {
        assert!(!is_translatable_text("{a=[archive_url]}[archive_url]{/a}"));
        assert!(!is_translatable_text(
            "{a=https://example.com/path?a=1&b=2}https://example.com/path?a=1&b=2{/a}"
        ));
        assert!(!is_translatable_text("{a=http://example.com}http://example.com{/a}"));
        assert!(!is_translatable_text(
            "{color=#fff}{a=mailto:support@example.com}mailto:support@example.com{/a}{/color}"
        ));
        assert!(!is_translatable_text("{a=file:///tmp/test}file:///tmp/test{/a}"));
        assert!(is_translatable_text("{a=https://example.com}Visit our website{/a}"));
        assert!(is_translatable_text("{{ok}"));
    }