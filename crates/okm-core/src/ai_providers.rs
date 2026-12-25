use crate::dpapi::{mask_api_key, protect_string, unprotect_string};
use crate::storage::default_data_dir;
use crate::CoreError;
use okm_protocol::LookaheadPreset;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AiProtocol {
    #[serde(rename = "openai-compatible", alias = "open-ai-compatible")]
    OpenAiCompatible,
    GeminiNative,
    AnthropicNative,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderPreset {
    pub preset_id: &'static str,
    pub name: &'static str,
    pub protocol: AiProtocol,
    pub default_base_url: &'static str,
    pub default_model: &'static str,
    pub requires_api_key: bool,
    pub is_local: bool,
    pub doc_hint: &'static str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptPreset {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub system_prompt: &'static str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderConfig {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub preset_id: Option<String>,
    pub protocol: AiProtocol,
    pub base_url: String,
    #[serde(default)]
    pub api_key_enc: String,
    pub model: String,
    #[serde(default)]
    pub custom_headers: HashMap<String, String>,
    #[serde(default)]
    pub proxy_url: Option<String>,
    #[serde(default = "default_temperature")]
    pub temperature: f32,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u32,
    #[serde(default = "default_batch_size")]
    pub batch_size: usize,
    #[serde(default = "default_concurrency")]
    pub concurrency: usize,
    #[serde(default)]
    pub is_custom: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderPublic {
    pub id: String,
    pub name: String,
    pub preset_id: Option<String>,
    pub protocol: AiProtocol,
    pub base_url: String,
    pub has_api_key: bool,
    pub api_key_masked: String,
    pub model: String,
    pub custom_headers: HashMap<String, String>,
    pub proxy_url: Option<String>,
    pub temperature: f32,
    pub max_tokens: Option<u32>,
    pub timeout_secs: u32,
    pub batch_size: usize,
    pub concurrency: usize,
    pub is_custom: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveAiProviderInput {
    #[serde(default)]
    pub id: Option<String>,
    pub name: String,
    #[serde(default)]
    pub preset_id: Option<String>,
    pub protocol: AiProtocol,
    pub base_url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    pub model: String,
    #[serde(default)]
    pub custom_headers: HashMap<String, String>,
    #[serde(default)]
    pub proxy_url: Option<String>,
    #[serde(default = "default_temperature")]
    pub temperature: f32,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u32,
    #[serde(default = "default_batch_size")]
    pub batch_size: usize,
    #[serde(default = "default_concurrency")]
    pub concurrency: usize,
    #[serde(default)]
    pub is_custom: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderStore {
    #[serde(default)]
    pub active_provider_id: Option<String>,
    #[serde(default)]
    pub providers: Vec<AiProviderConfig>,
    #[serde(default = "default_source_lang")]
    pub default_source_lang: String,
    #[serde(default = "default_target_lang")]
    pub default_target_lang: String,
    #[serde(default = "default_prompt_preset")]
    pub prompt_preset: String,
    #[serde(default)]
    pub custom_system_prompt: String,
    #[serde(default = "default_true")]
    pub preserve_character_names: bool,
    #[serde(default = "default_lookahead_preset")]
    pub lookahead_preset: LookaheadPreset,
    #[serde(default)]
    pub preload_scene_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderSettingsPublic {
    pub active_provider_id: Option<String>,
    pub providers: Vec<AiProviderPublic>,
    pub default_source_lang: String,
    pub default_target_lang: String,
    pub prompt_preset: String,
    pub custom_system_prompt: String,
    pub preserve_character_names: bool,
    pub lookahead_preset: LookaheadPreset,
    pub preload_scene_enabled: bool,
}

fn default_temperature() -> f32 {
    0.2
}

fn default_timeout_secs() -> u32 {
    60
}

fn default_batch_size() -> usize {
    15
}

fn default_concurrency() -> usize {
    2
}

fn default_source_lang() -> String {
    "auto".to_string()
}

fn default_true() -> bool {
    true
}

pub const PRESERVE_NAMES_PROMPT_RULE: &str = "人名处理规则：仅对原文为拉丁字母或西里尔字母的外文人物专有姓名（如英文/俄文角色本名、姓氏或名字 Helen、Corvin、Alice、Иван 等）保留原文不音译；原文为日文假名或汉字的角色名（如 プラネッタ、サテラ、アリス、田中 等）必须自然音译或意译为目标语言，严禁改写为英文/罗马音名字（如 Planetta、Satella），也不要原样保留日文假名；所有亲属称谓、关系称呼、头衔、职业与通用身份词（如 Daddy→爸爸、Father→父亲、Mom/Mommy→妈妈、Uncle→叔叔、Aunt→阿姨、Brother/Bro→哥哥/弟弟、Sister/Sis→姐姐/妹妹、Grandpa→爷爷、Grandma→奶奶、Lord→大人、Lady→女士、Prince→王子、Doctor→医生、Teacher→老师、Guard→卫兵、Stranger→陌生人、Narrator→旁白、お父さん→爸爸、おじさん→大叔、先生→老师、村人→村民等）无论出现在人名框还是对话正文中都必须正常翻译为目标语言；遇到「称谓+外文人名」组合时翻译称谓并保留外文人名（如 Uncle Tom→Tom叔叔、Lady Helen→Helen女士、Dr. Smith→Smith医生）；若术语对照表中已明确指定某人名的译名，则以术语表为准。";

pub const PRESERVE_NAMES_FOREIGN_ONLY_RULE: &str = "人名处理规则：所有拉丁字母或西里尔字母的人物专有姓名、昵称、姓氏与名字（包括源自东亚/日文/中文/韩文的罗马音人名，如 Helen、Corvin、Alice、Mimikami、Yui、Aya、Shibuya、Camila、Isabella、Jill、Chloé Laurent、Иван 等）无论出现在人名框、菜单、界面还是对话正文中，都必须原样保留原文，严禁音译、意译或改写为中文汉字；所有亲属称谓、关系称呼、头衔、职业与通用身份词（如 Daddy→爸爸、Father→父亲、Mom/Mommy→妈妈、Uncle→叔叔、Aunt→阿姨、Brother/Bro→哥哥/弟弟、Sister/Sis→姐姐/妹妹、Grandpa→爷爷、Grandma→奶奶、Lord→大人、Lady→女士、Prince→王子、Doctor→医生、Teacher→老师、Guard→卫兵、Stranger→陌生人、Narrator→旁白 等）无论出现在人名框还是对话正文中都必须正常翻译为目标语言；遇到「称谓+外文人名」组合时翻译称谓并保留外文人名（如 Uncle Tom→Tom叔叔、Lady Helen→Helen女士、Dr. Smith→Smith医生、Professor Burke→Burke教授）；若术语对照表中已明确指定某人名的译名，则以术语表为准。";

fn default_target_lang() -> String {
    "zh-CN".to_string()
}

fn default_prompt_preset() -> String {
    "rpg".to_string()
}

fn default_lookahead_preset() -> LookaheadPreset {
    LookaheadPreset::Balanced
}

impl Default for AiProviderStore {
    fn default() -> Self {
        Self {
            active_provider_id: None,
            providers: Vec::new(),
            default_source_lang: default_source_lang(),
            default_target_lang: default_target_lang(),
            prompt_preset: default_prompt_preset(),
            custom_system_prompt: String::new(),
            preserve_character_names: true,
            lookahead_preset: default_lookahead_preset(),
            preload_scene_enabled: false,
        }
    }
}

pub fn default_ai_providers_path() -> PathBuf {
    default_data_dir().join("ai_providers.json")
}

pub fn builtin_provider_presets() -> Vec<AiProviderPreset> {
    vec![
        AiProviderPreset {
            preset_id: "openai",
            name: "OpenAI",
            protocol: AiProtocol::OpenAiCompatible,
            default_base_url: "https://api.openai.com/v1",
            default_model: "gpt-4o-mini",
            requires_api_key: true,
            is_local: false,
            doc_hint: "OpenAI 官方接口（也兼容大部分中转 API）",
        },
        AiProviderPreset {
            preset_id: "deepseek",
            name: "DeepSeek",
            protocol: AiProtocol::OpenAiCompatible,
            default_base_url: "https://api.deepseek.com/v1",
            default_model: "deepseek-chat",
            requires_api_key: true,
            is_local: false,
            doc_hint: "DeepSeek V3 / R1，日译中游戏性价比极高",
        },
        AiProviderPreset {
            preset_id: "gemini",
            name: "Google Gemini",
            protocol: AiProtocol::GeminiNative,
            default_base_url: "https://generativelanguage.googleapis.com",
            default_model: "gemini-2.5-flash",
            requires_api_key: true,
            is_local: false,
            doc_hint: "Google Gemini 原生协议（x-goog-api-key）",
        },
        AiProviderPreset {
            preset_id: "claude",
            name: "Anthropic Claude",
            protocol: AiProtocol::AnthropicNative,
            default_base_url: "https://api.anthropic.com",
            default_model: "claude-sonnet-4-20250514",
            requires_api_key: true,
            is_local: false,
            doc_hint: "Claude 原生 Messages API，长文本剧情润色出色",
        },
        AiProviderPreset {
            preset_id: "openrouter",
            name: "OpenRouter",
            protocol: AiProtocol::OpenAiCompatible,
            default_base_url: "https://openrouter.ai/api/v1",
            default_model: "deepseek/deepseek-chat-v3-0324",
            requires_api_key: true,
            is_local: false,
            doc_hint: "多模型聚合网关，支持 Claude/Gemini/DeepSeek 等",
        },
        AiProviderPreset {
            preset_id: "siliconflow",
            name: "硅基流动 (SiliconFlow)",
            protocol: AiProtocol::OpenAiCompatible,
            default_base_url: "https://api.siliconflow.cn/v1",
            default_model: "Qwen/Qwen2.5-72B-Instruct",
            requires_api_key: true,
            is_local: false,
            doc_hint: "国内直连开源模型托管平台",
        },
        AiProviderPreset {
            preset_id: "qwen",
            name: "通义千问 (DashScope)",
            protocol: AiProtocol::OpenAiCompatible,
            default_base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
            default_model: "qwen-plus",
            requires_api_key: true,
            is_local: false,
            doc_hint: "阿里云百炼 OpenAI 兼容端点",
        },
        AiProviderPreset {
            preset_id: "ollama",
            name: "Ollama (本地)",
            protocol: AiProtocol::OpenAiCompatible,
            default_base_url: "http://127.0.0.1:11434/v1",
            default_model: "qwen2.5:14b",
            requires_api_key: false,
            is_local: true,
            doc_hint: "本地运行开源模型，无需 API Key",
        },
        AiProviderPreset {
            preset_id: "sakura",
            name: "SakuraLLM (本地)",
            protocol: AiProtocol::OpenAiCompatible,
            default_base_url: "http://127.0.0.1:8080/v1",
            default_model: "sakura-14b-qwen2.5-v1.0",
            requires_api_key: false,
            is_local: true,
            doc_hint: "专为日文轻小说/Galgame/RPG 优化的本地模型",
        },
        AiProviderPreset {
            preset_id: "custom",
            name: "自定义 AI 提供商",
            protocol: AiProtocol::OpenAiCompatible,
            default_base_url: "https://",
            default_model: "",
            requires_api_key: true,
            is_local: false,
            doc_hint: "自定义 Base URL、协议、请求头与代理",
        },
    ]
}

pub fn builtin_prompt_presets() -> Vec<PromptPreset> {
    vec![
        PromptPreset {
            id: "general",
            name: "通用游戏翻译",
            description: "平衡忠实度与自然度，适合各类游戏菜单、道具和对话。",
            system_prompt: "你是一名资深游戏本地化译者。请将游戏原文准确、自然地翻译为目标语言，保留角色语气、标点习惯与全部控制符（如 \\N[1]、\\C[2]、\\n、[r]、%s 等），不要添加额外解释。",
        },
        PromptPreset {
            id: "rpg",
            name: "日系 RPG / 奇幻冒险",
            description: "针对道具、技能、魔物名、状态栏和 RPG 对话优化。",
            system_prompt: "你是一名精通日系 RPG 汉化的本地化专家。短词（道具、技能、武器、防具、地名）要求简洁有力且符合游戏界面长度；剧情台词要求符合角色身份与口吻。严格保留所有引擎控制符、颜色码与换行符。",
        },
        PromptPreset {
            id: "galgame",
            name: "Galgame / 视觉小说",
            description: "注重细腻情绪、口癖、敬称和第一人称代入感。",
            system_prompt: "你是一名视觉小说与 Galgame 专业译者。请细腻还原日语口语语气、人物性格、称呼习惯与心理描写，避免生硬直译。保留原文换行、变量标记与文本标签，不输出多余说明。",
        },
        PromptPreset {
            id: "sakura",
            name: "轻小说 / Sakura 风格",
            description: "简洁直译风提示词，适合配合 SakuraLLM 等专精日译中模型。",
            system_prompt: "将下面的日文文本翻译成自然流畅的简体中文，保留人名、专有名词一致性以及全部控制符与换行符。",
        },
        PromptPreset {
            id: "custom",
            name: "自定义提示词",
            description: "完全使用下方自定义系统提示词。",
            system_prompt: "",
        },
    ]
}

impl AiProviderStore {
    pub fn load_or_default(path: &Path) -> Result<Self, CoreError> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)?;
        Ok(serde_json::from_str(&raw)?)
    }

    pub fn save_atomic(&self, path: &Path) -> Result<(), CoreError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        let data = serde_json::to_vec_pretty(self)?;
        fs::write(&tmp, data)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn decrypt_api_key(provider: &AiProviderConfig) -> Result<String, CoreError> {
        unprotect_string(&provider.api_key_enc)
    }

    pub fn to_public(&self) -> AiProviderSettingsPublic {
        let providers = self
            .providers
            .iter()
            .map(|p| {
                let plain = Self::decrypt_api_key(p).unwrap_or_default();
                AiProviderPublic {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    preset_id: p.preset_id.clone(),
                    protocol: p.protocol,
                    base_url: p.base_url.clone(),
                    has_api_key: !plain.trim().is_empty(),
                    api_key_masked: mask_api_key(&plain),
                    model: p.model.clone(),
                    custom_headers: p.custom_headers.clone(),
                    proxy_url: p.proxy_url.clone(),
                    temperature: p.temperature,
                    max_tokens: p.max_tokens,
                    timeout_secs: p.timeout_secs,
                    batch_size: p.batch_size,
                    concurrency: p.concurrency,
                    is_custom: p.is_custom,
                }
            })
            .collect();

        AiProviderSettingsPublic {
            active_provider_id: self.active_provider_id.clone(),
            providers,
            default_source_lang: self.default_source_lang.clone(),
            default_target_lang: self.default_target_lang.clone(),
            prompt_preset: self.prompt_preset.clone(),
            custom_system_prompt: self.custom_system_prompt.clone(),
            preserve_character_names: self.preserve_character_names,
            lookahead_preset: self.lookahead_preset,
            preload_scene_enabled: self.preload_scene_enabled,
        }
    }

    pub fn upsert_provider(
        &mut self,
        input: SaveAiProviderInput,
    ) -> Result<AiProviderConfig, CoreError> {
        let base_url = input.base_url.trim().trim_end_matches('/').to_string();
        if !base_url.starts_with("http://") && !base_url.starts_with("https://") {
            return Err(CoreError::InvalidConfig(
                "Base URL must start with http:// or https://".into(),
            ));
        }
        let name = input.name.trim().to_string();
        if name.is_empty() {
            return Err(CoreError::InvalidConfig(
                "Provider name cannot be empty".into(),
            ));
        }

        let id = input
            .id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("ai_{}", &Uuid::new_v4().simple().to_string()[..12]));

        let existing_enc = self
            .providers
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.api_key_enc.clone())
            .unwrap_or_default();

        let api_key_enc = match input.api_key {
            None => existing_enc,
            Some(ref k) if k.trim().is_empty() => String::new(),
            Some(ref k) => protect_string(k.trim())?,
        };

        let cfg = AiProviderConfig {
            id: id.clone(),
            name,
            preset_id: input.preset_id,
            protocol: input.protocol,
            base_url,
            api_key_enc,
            model: input.model.trim().to_string(),
            custom_headers: input.custom_headers,
            proxy_url: input
                .proxy_url
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            temperature: input.temperature.clamp(0.0, 2.0),
            max_tokens: input.max_tokens.filter(|&v| v > 0),
            timeout_secs: input.timeout_secs.clamp(5, 300),
            batch_size: input.batch_size.clamp(1, 50),
            concurrency: input.concurrency.clamp(1, 8),
            is_custom: input.is_custom,
        };

        if let Some(slot) = self.providers.iter_mut().find(|p| p.id == id) {
            *slot = cfg.clone();
        } else {
            self.providers.push(cfg.clone());
        }

        if self.active_provider_id.is_none() {
            self.active_provider_id = Some(id);
        }

        Ok(cfg)
    }

    pub fn delete_provider(&mut self, id: &str) -> bool {
        let before = self.providers.len();
        self.providers.retain(|p| p.id != id);
        let removed = self.providers.len() != before;
        if removed && self.active_provider_id.as_deref() == Some(id) {
            self.active_provider_id = self.providers.first().map(|p| p.id.clone());
        }
        removed
    }

    pub fn resolve_provider(&self, provider_id: Option<&str>) -> Option<&AiProviderConfig> {
        if let Some(pid) = provider_id.map(str::trim).filter(|s| !s.is_empty()) {
            return self.providers.iter().find(|p| p.id == pid);
        }
        if let Some(active) = self.active_provider_id.as_deref() {
            if let Some(found) = self.providers.iter().find(|p| p.id == active) {
                return Some(found);
            }
        }
        self.providers.first()
    }

    pub fn resolved_system_prompt(&self) -> String {
        let mut base = if self.prompt_preset == "custom" {
            let trimmed = self.custom_system_prompt.trim();
            if !trimmed.is_empty() {
                trimmed.to_string()
            } else {
                builtin_prompt_presets()[0].system_prompt.to_string()
            }
        } else if let Some(preset) = builtin_prompt_presets()
            .into_iter()
            .find(|p| p.id == self.prompt_preset)
        {
            if !preset.system_prompt.is_empty() {
                preset.system_prompt.to_string()
            } else {
                builtin_prompt_presets()[0].system_prompt.to_string()
            }
        } else {
            builtin_prompt_presets()[0].system_prompt.to_string()
        };
        if self.preserve_character_names {
            base.push_str("\n\n");
            base.push_str(PRESERVE_NAMES_PROMPT_RULE);
        }
        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn presets_and_dpapi_store_roundtrip() {
        let presets = builtin_provider_presets();
        assert_eq!(presets.len(), 10);
        assert!(presets.iter().any(|p| p.preset_id == "deepseek"));
        assert!(presets.iter().any(|p| p.preset_id == "gemini"));
        assert!(presets.iter().any(|p| p.preset_id == "claude"));
        assert!(presets.iter().any(|p| p.preset_id == "sakura"));
        assert_eq!(
            serde_json::to_string(&AiProtocol::OpenAiCompatible).unwrap(),
            "\"openai-compatible\""
        );
        assert_eq!(
            serde_json::from_str::<AiProtocol>("\"open-ai-compatible\"").unwrap(),
            AiProtocol::OpenAiCompatible
        );

        let dir = TempDir::new("ai_store");
        let path = dir.0.join("ai_providers.json");

        let mut store = AiProviderStore::default();
        let saved = store
            .upsert_provider(SaveAiProviderInput {
                id: None,
                name: "My DeepSeek".into(),
                preset_id: Some("deepseek".into()),
                protocol: AiProtocol::OpenAiCompatible,
                base_url: "https://api.deepseek.com/v1/".into(),
                api_key: Some("sk-secret-value-123456".into()),
                model: "deepseek-chat".into(),
                custom_headers: HashMap::new(),
                proxy_url: None,
                temperature: 0.2,
                max_tokens: Some(4096),
                timeout_secs: 60,
                batch_size: 20,
                concurrency: 2,
                is_custom: false,
            })
            .unwrap();

        assert_eq!(store.active_provider_id.as_deref(), Some(saved.id.as_str()));
        store.save_atomic(&path).unwrap();

        let mut reloaded = AiProviderStore::load_or_default(&path).unwrap();
        let pub_view = reloaded.to_public();
        assert_eq!(pub_view.providers.len(), 1);
        assert!(pub_view.providers[0].has_api_key);
        assert_eq!(pub_view.providers[0].api_key_masked, "sk-s****3456");

        // None preserves key
        reloaded
            .upsert_provider(SaveAiProviderInput {
                id: Some(saved.id.clone()),
                name: "My DeepSeek Renamed".into(),
                preset_id: Some("deepseek".into()),
                protocol: AiProtocol::OpenAiCompatible,
                base_url: "https://api.deepseek.com/v1".into(),
                api_key: None,
                model: "deepseek-chat".into(),
                custom_headers: HashMap::new(),
                proxy_url: None,
                temperature: 0.3,
                max_tokens: None,
                timeout_secs: 60,
                batch_size: 15,
                concurrency: 2,
                is_custom: false,
            })
            .unwrap();
        let dec = AiProviderStore::decrypt_api_key(&reloaded.providers[0]).unwrap();
        assert_eq!(dec, "sk-secret-value-123456");

        // Some("") clears key
        reloaded
            .upsert_provider(SaveAiProviderInput {
                id: Some(saved.id.clone()),
                name: "My DeepSeek Renamed".into(),
                preset_id: Some("deepseek".into()),
                protocol: AiProtocol::OpenAiCompatible,
                base_url: "https://api.deepseek.com/v1".into(),
                api_key: Some(String::new()),
                model: "deepseek-chat".into(),
                custom_headers: HashMap::new(),
                proxy_url: None,
                temperature: 0.3,
                max_tokens: None,
                timeout_secs: 60,
                batch_size: 15,
                concurrency: 2,
                is_custom: false,
            })
            .unwrap();
        assert_eq!(
            AiProviderStore::decrypt_api_key(&reloaded.providers[0]).unwrap(),
            ""
        );

        assert!(reloaded.delete_provider(&saved.id));
        assert!(reloaded.active_provider_id.is_none());

        assert_eq!(reloaded.default_source_lang, "auto");
        assert!(reloaded.preserve_character_names);
        assert!(reloaded.resolved_system_prompt().contains(PRESERVE_NAMES_PROMPT_RULE));
        reloaded.preserve_character_names = false;
        assert!(!reloaded.resolved_system_prompt().contains(PRESERVE_NAMES_PROMPT_RULE));
    }

    #[test]
    fn resolve_provider_strict_when_explicit_id_deleted() {
        let mut store = AiProviderStore::default();
        let local = store
            .upsert_provider(SaveAiProviderInput {
                id: Some("local".into()),
                name: "Local Ollama".into(),
                preset_id: None,
                protocol: AiProtocol::OpenAiCompatible,
                base_url: "http://127.0.0.1:11434/v1".into(),
                api_key: None,
                model: "qwen".into(),
                custom_headers: HashMap::new(),
                proxy_url: None,
                temperature: 0.2,
                max_tokens: None,
                timeout_secs: 30,
                batch_size: 10,
                concurrency: 1,
                is_custom: true,
            })
            .unwrap();
        let cloud = store
            .upsert_provider(SaveAiProviderInput {
                id: Some("cloud".into()),
                name: "Cloud API".into(),
                preset_id: None,
                protocol: AiProtocol::OpenAiCompatible,
                base_url: "https://api.example.com/v1".into(),
                api_key: Some("sk-cloud".into()),
                model: "gpt".into(),
                custom_headers: HashMap::new(),
                proxy_url: None,
                temperature: 0.2,
                max_tokens: None,
                timeout_secs: 30,
                batch_size: 10,
                concurrency: 1,
                is_custom: true,
            })
            .unwrap();
        assert_eq!(
            store.resolve_provider(Some("local")).map(|p| p.id.as_str()),
            Some(local.id.as_str())
        );
        assert!(store.delete_provider("local"));
        assert!(store.resolve_provider(Some("local")).is_none());
        assert_eq!(
            store.resolve_provider(None).map(|p| p.id.as_str()),
            Some(cloud.id.as_str())
        );
    }

    #[test]
    fn lookahead_settings_default_and_backwards_compat() {
        let legacy_json = r#"{"defaultSourceLang":"ja","defaultTargetLang":"zh-CN","promptPreset":"rpg"}"#;
        let parsed: AiProviderStore = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(parsed.lookahead_preset, LookaheadPreset::Balanced);
        assert!(!parsed.preload_scene_enabled);
        let pub_view = parsed.to_public();
        assert_eq!(pub_view.lookahead_preset, LookaheadPreset::Balanced);
        assert!(!pub_view.preload_scene_enabled);

        let mut custom = parsed;
        custom.lookahead_preset = LookaheadPreset::Aggressive;
        custom.preload_scene_enabled = true;
        let serialized = serde_json::to_string(&custom).unwrap();
        let reloaded: AiProviderStore = serde_json::from_str(&serialized).unwrap();
        assert_eq!(reloaded.lookahead_preset, LookaheadPreset::Aggressive);
        assert!(reloaded.preload_scene_enabled);
    }
}
