use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EngineId {
    RmMvmz,
    RmRgss,
    WolfRpg,
    Renpy,
    TyranoWebshell,
    Krkr,
    SrpgStudio,
    Rm2kEasyrpg,
    AgtkPgmmv,
    Bakin,
    Unity,
    Unreal,
    Godot,
    Kmy,
    Unknown,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineMetadata {
    pub id: EngineId,
    pub display_name: &'static str,
    pub phase: u8,
    pub arch_notes: &'static str,
    pub hook_lang: &'static str,
}

pub fn all_engines() -> Vec<EngineMetadata> {
    vec![
        EngineMetadata {
            id: EngineId::RmMvmz,
            display_name: "RPG Maker MV / MZ",
            phase: 1,
            arch_notes: "x86 / x64",
            hook_lang: "C++20 + JS",
        },
        EngineMetadata {
            id: EngineId::RmRgss,
            display_name: "RPG Maker XP / VX / VXAce (RGSS)",
            phase: 1,
            arch_notes: "x86 (mkxp-z x64)",
            hook_lang: "Rust",
        },
        EngineMetadata {
            id: EngineId::WolfRpg,
            display_name: "WOLF RPG Editor (2.x / 3.x)",
            phase: 1,
            arch_notes: "x86",
            hook_lang: "C++20",
        },
        EngineMetadata {
            id: EngineId::Renpy,
            display_name: "Ren'Py",
            phase: 2,
            arch_notes: "x86 / x64",
            hook_lang: "C++20 + Python",
        },
        EngineMetadata {
            id: EngineId::TyranoWebshell,
            display_name: "TyranoBuilder / VN Maker / WebShell",
            phase: 2,
            arch_notes: "x86 / x64",
            hook_lang: "C++20 + JS",
        },
        EngineMetadata {
            id: EngineId::Krkr,
            display_name: "KiriKiri 2 / KiriKiri Z",
            phase: 2,
            arch_notes: "x86 / x64",
            hook_lang: "C++20",
        },
        EngineMetadata {
            id: EngineId::SrpgStudio,
            display_name: "SRPG Studio",
            phase: 2,
            arch_notes: "x86",
            hook_lang: "C++20",
        },
        EngineMetadata {
            id: EngineId::Rm2kEasyrpg,
            display_name: "RPG Maker 2000 / 2003",
            phase: 3,
            arch_notes: "x86",
            hook_lang: "C++20 / EasyRPG",
        },
        EngineMetadata {
            id: EngineId::AgtkPgmmv,
            display_name: "Pixel Game Maker MV (AGTK)",
            phase: 3,
            arch_notes: "x86 / x64",
            hook_lang: "C++20 + JS",
        },
        EngineMetadata {
            id: EngineId::Bakin,
            display_name: "RPG Developer Bakin",
            phase: 3,
            arch_notes: "x64",
            hook_lang: "C# / C++20",
        },
        EngineMetadata {
            id: EngineId::Unity,
            display_name: "Unity (Mono / IL2CPP)",
            phase: 3,
            arch_notes: "x86 / x64",
            hook_lang: "C++20 + C#",
        },
        EngineMetadata {
            id: EngineId::Unreal,
            display_name: "Unreal Engine 4 / 5",
            phase: 3,
            arch_notes: "x64",
            hook_lang: "C++20 (UE4SS)",
        },
        EngineMetadata {
            id: EngineId::Godot,
            display_name: "Godot 3 / 4",
            phase: 4,
            arch_notes: "x86 / x64",
            hook_lang: "C++20",
        },
        EngineMetadata {
            id: EngineId::Kmy,
            display_name: "KMY Series",
            phase: 4,
            arch_notes: "x86 / x64",
            hook_lang: "C++20 / C#",
        },
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocaleMode {
    #[default]
    Auto,
    ForceJa,
    Off,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TranslationLaunchMode {
    #[default]
    Original,
    Local,
    LocalPlusAi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LookaheadPreset {
    Off,
    Light,
    #[default]
    Balanced,
    Aggressive,
}

impl LookaheadPreset {
    pub const fn depth(self) -> usize {
        match self {
            Self::Off => 0,
            Self::Light => 5,
            Self::Balanced => 12,
            Self::Aggressive => 25,
        }
    }

    pub const fn branch_peek(self) -> usize {
        match self {
            Self::Off | Self::Light => 0,
            Self::Balanced => 2,
            Self::Aggressive => 3,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Light => "light",
            Self::Balanced => "balanced",
            Self::Aggressive => "aggressive",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchMode {
    Oep,
    Proxy,
    Pid,
    WaitExternal,
}

pub mod capability {
    // v1 Core Capabilities
    pub const CURRENCY: &str = "currency";
    pub const INVENTORY_ITEMS: &str = "inventory.items";
    pub const INVENTORY_WEAPONS: &str = "inventory.weapons";
    pub const INVENTORY_ARMORS: &str = "inventory.armors";
    pub const ACTORS_LIST: &str = "actors.list";
    pub const ACTORS_SKILLS: &str = "actors.skills";
    pub const ACTORS_STATES: &str = "actors.states";
    pub const ACTORS_EQUIP: &str = "actors.equip";
    pub const SWITCHES: &str = "switches";
    pub const VARIABLES: &str = "variables";
    pub const SELF_SWITCHES: &str = "selfSwitches";
    pub const WOLF_DB: &str = "wolfDb";
    pub const LOCKS: &str = "locks";
    pub const BATTLE_GOD_MODE: &str = "battle.godMode";
    pub const BATTLE_INSTANT_WIN: &str = "battle.instantWin";
    pub const BATTLE_NO_ENCOUNTER: &str = "battle.noEncounter";
    pub const BATTLE_ENEMIES: &str = "battle.enemies";

    // v2+ Reserved Capability Slots
    pub const WORLD_NOCLIP: &str = "world.noclip";
    pub const WORLD_SPEED: &str = "world.speed";
    pub const WORLD_MOVE_SPEED: &str = "world.moveSpeed";
    pub const WORLD_TELEPORT: &str = "world.teleport";
    pub const SCENE_CONTROL: &str = "scene.control";
    pub const SAVE_BACKUP: &str = "save.backup";
    pub const DEBUG_EVENTS: &str = "debug.events";
    pub const DEBUG_DEVTOOLS: &str = "debug.devtools";
    pub const DATA_INSPECTOR: &str = "data.inspector";
    pub const COMMON_EVENTS: &str = "commonEvents";
    pub const SCRIPTS_CUSTOM: &str = "scripts.custom";
    pub const MEMORY_SCAN: &str = "memory.scan";

    // Phase 2 Engine-Specific & ADV Capabilities
    pub const RENPY_PANEL: &str = "renpy.panel";
    pub const TYRANO_PANEL: &str = "tyrano.panel";
    pub const KRKR_PANEL: &str = "krkr.panel";
    pub const SRPG_PANEL: &str = "srpg.panel";
    pub const STORE_KV: &str = "store.kv";
    pub const ADV_CONTROL: &str = "adv.control";
    pub const TRANSLATION: &str = "translation.runtime";
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootConfig {
    pub pipe_name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ws_url: Option<String>,
    pub auth_nonce: String,
    pub engine_id: EngineId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub game_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cdp_port: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save_redirect_dir: Option<String>,
    #[serde(default)]
    pub jp_locale: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionReadyParams {
    pub engine_id: EngineId,
    pub engine_version: String,
    pub game_title: String,
    pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PingResult {
    pub uptime_ms: u64,
    pub in_battle: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OverviewState {
    pub currency: i64,
    pub map_name: String,
    pub in_battle: bool,
    pub active_lock_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InventoryKind {
    Item,
    Weapon,
    Armor,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InventoryEntry {
    pub id: u32,
    pub name: String,
    pub description: String,
    pub count: i32,
    pub icon_index: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActorSummary {
    pub id: u32,
    pub name: String,
    pub nickname: String,
    pub class_name: String,
    pub in_party: bool,
    pub level: i32,
    pub exp: i64,
    pub hp: i64,
    pub max_hp: i64,
    pub mp: i64,
    pub max_mp: i64,
    pub tp: i64,
    pub max_tp: i64,
    pub params: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnemyUnit {
    pub index: u32,
    pub enemy_id: u32,
    pub name: String,
    pub hp: i64,
    pub max_hp: i64,
    pub mp: i64,
    pub max_mp: i64,
    pub alive: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BattleAction {
    Win,
    Escape,
    Lose,
    RecoverParty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LockMode {
    Exact,
    Min,
    Max,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LockTargetKind {
    Currency,
    ActorStat,
    Variable,
    Switch,
    WolfCell,
    StoreKey,
    SrpgUnitStat,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LockRule {
    pub id: String,
    pub target_kind: LockTargetKind,
    pub target_path: HashMap<String, serde_json::Value>,
    pub mode: LockMode,
    pub value: serde_json::Value,
    pub enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GlossaryDisplayMode {
    Original,
    Translated,
    Bilingual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PeArch {
    X86,
    X64,
    Arm64,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum PackerKind {
    #[default]
    None,
    EnigmaVirtualBox,
    Upx,
    Aspack,
    VmProtect,
    Themida,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WarningSeverity {
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectionWarning {
    pub code: String,
    pub severity: WarningSeverity,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectionReport {
    pub exe_path: String,
    pub work_dir: String,
    pub title_guess: String,
    pub arch: PeArch,
    pub is_dotnet: bool,
    pub packer: PackerKind,
    pub engine_id: EngineId,
    pub engine_detail: Option<String>,
    pub recommended_launch_mode: LaunchMode,
    pub warnings: Vec<DetectionWarning>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    pub exe_path: Option<String>,
    pub is_64_bit: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProxyKind {
    VersionDll,
    WinmmDll,
}

impl ProxyKind {
    pub fn filename(self) -> &'static str {
        match self {
            Self::VersionDll => "version.dll",
            Self::WinmmDll => "winmm.dll",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyManifest {
    pub marker: String,
    pub proxy_kind: ProxyKind,
    pub proxy_sha256: String,
    pub hook_dll_path: String,
    pub pipe_name: String,
    pub engine_id: EngineId,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyStatus {
    pub deployed: bool,
    pub proxy_kind: Option<ProxyKind>,
    pub foreign_conflict: Option<String>,
    pub manifest: Option<ProxyManifest>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_id_kebab_case() {
        let json = serde_json::to_string(&EngineId::RmMvmz).unwrap();
        assert_eq!(json, "\"rm-mvmz\"");
        let parsed: EngineId = serde_json::from_str("\"wolf-rpg\"").unwrap();
        assert_eq!(parsed, EngineId::WolfRpg);
        assert!(all_engines().len() >= 14);
    }

    #[test]
    fn boot_config_roundtrip() {
        let cfg = BootConfig {
            pipe_name: r"\\.\pipe\OpenKamiMod.1234.abcd1234".to_string(),
            ws_url: None,
            auth_nonce: "deadbeef".to_string(),
            engine_id: EngineId::WolfRpg,
            game_dir: Some(r"C:\Games\Test".to_string()),
            runtime_dir: None,
            cdp_port: Some(9222),
            save_redirect_dir: None,
            jp_locale: false,
        };
        let s = serde_json::to_string(&cfg).unwrap();
        let back: BootConfig = serde_json::from_str(&s).unwrap();
        assert_eq!(back, cfg);
    }
}
