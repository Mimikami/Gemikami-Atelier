use okm_core::glossary::GlossaryStore;
use okm_core::session::run_ipc_selftest;
use okm_protocol::{EngineId, GlossaryDisplayMode};

#[tokio::test]
async fn named_pipe_and_boot_config_handshake() {
    let report = run_ipc_selftest().await.expect("selftest should succeed");
    assert!(report.ok);
    assert!(report.boot_config_verified);
    assert_eq!(report.engine_id, EngineId::RmMvmz);
    assert!(report.capabilities.contains(&"currency".to_string()));
    assert!(report.rtt_ms >= 0.0);
}

#[test]
fn glossary_parses_manual_trans_file_and_formats_labels() {
    let sample = r#"{
        "MTool_Meta_DO_NOT_REMOVE_1": "meta",
        "ポーション": "治疗药水",
        "金の剣": "黄金之剑"
    }"#;

    let store = GlossaryStore::from_json_str(sample).expect("parse glossary");
    assert_eq!(store.len(), 2);
    assert_eq!(
        store.format_label("ポーション", GlossaryDisplayMode::Original),
        "ポーション"
    );
    assert_eq!(
        store.format_label("ポーション", GlossaryDisplayMode::Translated),
        "治疗药水"
    );
    assert_eq!(
        store.format_label("ポーション", GlossaryDisplayMode::Bilingual),
        "治疗药水 / ポーション"
    );
    assert_eq!(
        store.format_label("未收录词条", GlossaryDisplayMode::Bilingual),
        "未收录词条"
    );
}
