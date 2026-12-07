use crate::ai_providers::{AiProtocol, AiProviderConfig};
use crate::dpapi::redact_secret;
use crate::http_client::{send_http_request, HttpRequest};
use crate::CoreError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct BatchTranslateItem {
    pub index: usize,
    pub original: String,
    pub context: String,
}

#[derive(Debug, Clone, Default)]
pub struct BatchTranslateOutput {
    pub translations: HashMap<usize, String>,
    pub warnings: HashMap<usize, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderTestResult {
    pub ok: bool,
    pub latency_ms: u64,
    pub sample_output: Option<String>,
    pub error: Option<String>,
}

/// Extracts game engine control tokens that should be preserved during translation.
pub fn extract_control_tokens(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0usize;

    while i < chars.len() {
        let ch = chars[i];
        if ch == '\\' && i + 1 < chars.len() {
            let next = chars[i + 1];
            let followed_by_bracket = i + 2 < chars.len() && chars[i + 2] == '[';
            if next == 'n'
                || (next == 'r' && !followed_by_bracket)
                || next == '\\'
                || matches!(next, 'G' | '{' | '}' | '.' | '|' | '!' | '$' | '%' | '^' | '@')
            {
                tokens.push(format!("\\{next}"));
                i += 2;
                continue;
            }
            if next.is_ascii_alphabetic() {
                let mut end = i + 2;
                while end < chars.len() && chars[end].is_ascii_alphabetic() {
                    end += 1;
                }
                if end < chars.len() && chars[end] == '[' {
                    if let Some(rel_close) = chars[end + 1..].iter().position(|&c| c == ']') {
                        let inner: String = chars[end + 1..end + 1 + rel_close].iter().collect();
                        end = end + 1 + rel_close + 1;
                        if inner.is_ascii() {
                            let tok: String = chars[i..end].iter().collect();
                            tokens.push(tok);
                        }
                        i = end;
                        continue;
                    }
                }
            }
        } else if ch == '%' && i + 1 < chars.len() {
            let next = chars[i + 1];
            if next.is_ascii_digit() || matches!(next, 's' | 'd' | 'f') {
                tokens.push(format!("%{next}"));
                i += 2;
                continue;
            }
        } else if ch == '[' || ch == '{' {
            let close = if ch == '[' { ']' } else { '}' };
            if let Some(rel_close) = chars[i + 1..].iter().position(|&c| c == close) {
                if rel_close > 0 && rel_close <= 32 {
                    let inner: String = chars[i + 1..i + 1 + rel_close].iter().collect();
                    if inner.is_ascii()
                        && !inner.starts_with('[')
                        && !inner.starts_with('{')
                        && inner.chars().any(|c| c.is_ascii_alphabetic())
                        && inner.chars().all(|c| {
                            c.is_ascii_alphanumeric()
                                || matches!(c, '_' | '/' | '=' | '#' | '.' | '-' | ',' | ':' | '+' | ' ')
                        })
                    {
                        tokens.push(format!("{ch}{inner}{close}"));
                        i += rel_close + 2;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }

    tokens
}

pub fn check_control_token_mismatch(original: &str, translated: &str) -> Option<String> {
    let orig_tokens = extract_control_tokens(original);
    if orig_tokens.is_empty() {
        return None;
    }
    let trans_tokens = extract_control_tokens(translated);
    let mut missing = Vec::new();
    for tok in orig_tokens {
        // Ignore literal newline `\n` when the model emits actual newline char
        if tok == "\\n" && translated.contains('\n') {
            continue;
        }
        if !trans_tokens.contains(&tok) && !translated.contains(&tok) {
            if !missing.contains(&tok) {
                missing.push(tok);
            }
        }
    }
    if missing.is_empty() {
        None
    } else {
        Some(format!("缺少控制符: {}", missing.join(", ")))
    }
}

pub fn build_batch_prompts(
    system_template: &str,
    source_lang: &str,
    target_lang: &str,
    items: &[BatchTranslateItem],
    term_glossary: &HashMap<String, String>,
) -> (String, String) {
    let mut matched_terms: BTreeMap<&str, &str> = BTreeMap::new();
    for (term, trans) in term_glossary {
        let tk = term.trim();
        let tv = trans.trim();
        if tk.is_empty() || tv.is_empty() {
            continue;
        }
        if items.iter().any(|it| it.original.contains(tk)) {
            matched_terms.insert(tk, tv);
            if matched_terms.len() >= 50 {
                break;
            }
        }
    }

    let mut sys = String::new();
    let base_prompt = system_template.trim();
    if !base_prompt.is_empty() {
        sys.push_str(base_prompt);
        sys.push_str("\n\n");
    }
    sys.push_str(&format!(
        "源语言: {source_lang}，目标语言: {target_lang}。\n\
         输出要求：\n\
         1. 仅返回合法的 JSON 对象，键名必须与输入 JSON 的数字字符串键名完全一致（例如 \"0\", \"1\"），值为对应译文字符串。\n\
         2. 不要输出 Markdown 代码块标记或任何解释。\n\
         3. 严格保留全部控制符与格式标记（如 \\N[1]、\\C[2]、\\cself[0]、\\s[1]、\\v[2]、\\cdb[0:0:0]、\\f[1]、\\r[汉字,注音]、\\@、\\n、[r]、%1、{{var}} 等）及原有换行位置。"
    ));

    if !matched_terms.is_empty() {
        sys.push_str("\n\n术语对照表（命中以下专有名词时必须严格采用指定译名）：\n");
        for (k, v) in matched_terms {
            sys.push_str(&format!("- {k} => {v}\n"));
        }
    }

    let mut payload = Map::new();
    for item in items {
        payload.insert(item.index.to_string(), Value::String(item.original.clone()));
    }
    let user_msg = serde_json::to_string_pretty(&Value::Object(payload)).unwrap_or_else(|_| "{}".into());
    (sys, user_msg)
}

pub fn parse_batch_json_response(
    raw: &str,
    expected_indices: &[usize],
) -> Result<HashMap<usize, String>, CoreError> {
    let mut s = raw.trim();
    if let Some(after_fence) = s.strip_prefix("```json") {
        s = after_fence.trim();
    } else if let Some(after_fence) = s.strip_prefix("```") {
        s = after_fence.trim();
    }
    if let Some(before_end) = s.strip_suffix("```") {
        s = before_end.trim();
    }

    let json_slice = if let (Some(start), Some(end)) = (s.find('{'), s.rfind('}')) {
        if end >= start {
            &s[start..=end]
        } else {
            s
        }
    } else {
        s
    };

    let val: Value = serde_json::from_str(json_slice).map_err(|e| {
        CoreError::InvalidConfig(format!("AI 返回非合法 JSON: {e}"))
    })?;
    let Some(obj) = val.as_object() else {
        return Err(CoreError::InvalidConfig(
            "AI 返回 JSON 根节点不是对象".into(),
        ));
    };

    let mut out = HashMap::new();
    for &idx in expected_indices {
        let key = idx.to_string();
        if let Some(v) = obj.get(&key) {
            if let Some(text) = v.as_str() {
                out.insert(idx, text.to_string());
            } else if !v.is_null() {
                out.insert(idx, v.to_string());
            }
        }
    }

    if out.is_empty() && !expected_indices.is_empty() {
        return Err(CoreError::InvalidConfig(
            "AI 返回的 JSON 中未包含任何匹配的条目键".into(),
        ));
    }

    Ok(out)
}

/// Salvages complete `"<digits>": "<string>"` pairs from a truncated JSON response.
pub fn parse_partial_json_strings(
    raw: &str,
    expected_indices: &[usize],
) -> HashMap<usize, String> {
    let mut out = HashMap::new();
    let expected: std::collections::HashSet<usize> = expected_indices.iter().copied().collect();
    let bytes = raw.as_bytes();
    let mut i = 0usize;

    fn read_json_string(src: &str, start_quote: usize) -> Option<(String, usize)> {
        let b = src.as_bytes();
        if start_quote >= b.len() || b[start_quote] != b'"' {
            return None;
        }
        let mut j = start_quote + 1;
        let mut esc = false;
        while j < b.len() {
            let ch = b[j];
            if esc {
                esc = false;
                j += 1;
                continue;
            }
            if ch == b'\\' {
                esc = true;
                j += 1;
                continue;
            }
            if ch == b'"' {
                let slice = &src[start_quote..=j];
                if let Ok(parsed) = serde_json::from_str::<String>(slice) {
                    return Some((parsed, j + 1));
                }
                return None;
            }
            j += 1;
        }
        None
    }

    while i < bytes.len() {
        if bytes[i] == b'"' {
            if let Some((key_str, after_key)) = read_json_string(raw, i) {
                let mut k = after_key;
                while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                    k += 1;
                }
                if k < bytes.len() && bytes[k] == b':' {
                    k += 1;
                    while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                        k += 1;
                    }
                    if let Ok(idx) = key_str.parse::<usize>() {
                        if expected.contains(&idx) && k < bytes.len() && bytes[k] == b'"' {
                            if let Some((val_str, after_val)) = read_json_string(raw, k) {
                                out.insert(idx, val_str);
                                i = after_val;
                                continue;
                            }
                        }
                    }
                }
                i = after_key;
                continue;
            }
        }
        i += 1;
    }

    out
}

fn is_response_truncated(protocol: AiProtocol, response_body: &str) -> bool {
    let Ok(val) = serde_json::from_str::<Value>(response_body) else {
        return false;
    };
    match protocol {
        AiProtocol::OpenAiCompatible => val["choices"][0]["finish_reason"]
            .as_str()
            .is_some_and(|r| r.eq_ignore_ascii_case("length")),
        AiProtocol::GeminiNative => val["candidates"][0]["finishReason"]
            .as_str()
            .is_some_and(|r| r.eq_ignore_ascii_case("MAX_TOKENS")),
        AiProtocol::AnthropicNative => val["stop_reason"]
            .as_str()
            .is_some_and(|r| r.eq_ignore_ascii_case("max_tokens")),
    }
}

fn strip_err_prefix(err: &CoreError) -> String {
    let mut msg = err.to_string();
    while let Some(rest) = msg.strip_prefix("invalid config: ") {
        msg = rest.to_string();
    }
    msg
}

fn trim_base(url: &str) -> &str {
    url.trim().trim_end_matches('/')
}

pub fn build_chat_request(
    provider: &AiProviderConfig,
    api_key: &str,
    system_prompt: &str,
    user_prompt: &str,
    force_json_mode: bool,
) -> Result<HttpRequest, CoreError> {
    let base = trim_base(&provider.base_url);
    let mut headers: Vec<(String, String)> = provider
        .custom_headers
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();

    let (url, body_val) = match provider.protocol {
        AiProtocol::OpenAiCompatible => {
            if !api_key.trim().is_empty() {
                headers.push(("Authorization".into(), format!("Bearer {}", api_key.trim())));
            }
            let endpoint = if base.ends_with("/chat/completions") {
                base.to_string()
            } else {
                format!("{base}/chat/completions")
            };
            let mut body = json!({
                "model": provider.model,
                "temperature": provider.temperature,
                "messages": [
                    { "role": "system", "content": system_prompt },
                    { "role": "user", "content": user_prompt }
                ]
            });
            if let Some(max_t) = provider.max_tokens {
                body["max_tokens"] = json!(max_t);
            }
            if force_json_mode
                && matches!(
                    provider.preset_id.as_deref(),
                    Some("openai") | Some("deepseek") | Some("openrouter") | Some("qwen") | Some("siliconflow")
                )
            {
                body["response_format"] = json!({ "type": "json_object" });
            }
            (endpoint, body)
        }
        AiProtocol::GeminiNative => {
            if !api_key.trim().is_empty() {
                headers.push(("x-goog-api-key".into(), api_key.trim().to_string()));
            }
            let prefix = if base.ends_with("/v1beta") || base.ends_with("/v1") {
                base.to_string()
            } else {
                format!("{base}/v1beta")
            };
            let model_clean = provider.model.trim().trim_start_matches("models/");
            let endpoint = format!("{prefix}/models/{model_clean}:generateContent");
            let mut gen_cfg = json!({
                "temperature": provider.temperature,
            });
            if let Some(max_t) = provider.max_tokens {
                gen_cfg["maxOutputTokens"] = json!(max_t);
            }
            if force_json_mode {
                gen_cfg["responseMimeType"] = json!("application/json");
            }
            let body = json!({
                "systemInstruction": {
                    "parts": [{ "text": system_prompt }]
                },
                "contents": [
                    {
                        "role": "user",
                        "parts": [{ "text": user_prompt }]
                    }
                ],
                "generationConfig": gen_cfg
            });
            (endpoint, body)
        }
        AiProtocol::AnthropicNative => {
            if !api_key.trim().is_empty() {
                headers.push(("x-api-key".into(), api_key.trim().to_string()));
            }
            headers.push(("anthropic-version".into(), "2023-06-01".into()));
            let endpoint = if base.ends_with("/v1/messages") {
                base.to_string()
            } else if base.ends_with("/v1") {
                format!("{base}/messages")
            } else {
                format!("{base}/v1/messages")
            };
            let body = json!({
                "model": provider.model,
                "max_tokens": provider.max_tokens.unwrap_or(4096),
                "temperature": provider.temperature,
                "system": system_prompt,
                "messages": [
                    { "role": "user", "content": user_prompt }
                ]
            });
            (endpoint, body)
        }
    };

    let bytes = serde_json::to_vec(&body_val)?;
    Ok(HttpRequest {
        method: "POST".into(),
        url,
        headers,
        body: Some(bytes),
        proxy_url: provider.proxy_url.clone(),
        timeout_secs: provider.timeout_secs,
    })
}

pub fn extract_chat_text(protocol: AiProtocol, response_body: &str) -> Result<String, CoreError> {
    let val: Value = serde_json::from_str(response_body).map_err(|e| {
        CoreError::InvalidConfig(format!("解析 AI 响应 JSON 失败: {e}"))
    })?;
    match protocol {
        AiProtocol::OpenAiCompatible => {
            let content = &val["choices"][0]["message"]["content"];
            if let Some(s) = content.as_str() {
                return Ok(s.to_string());
            }
            if let Some(arr) = content.as_array() {
                let mut joined = String::new();
                for part in arr {
                    if let Some(t) = part["text"].as_str() {
                        joined.push_str(t);
                    }
                }
                if !joined.is_empty() {
                    return Ok(joined);
                }
            }
            Err(CoreError::InvalidConfig(
                "OpenAI 响应中缺少 choices[0].message.content".into(),
            ))
        }
        AiProtocol::GeminiNative => {
            if let Some(parts) = val["candidates"][0]["content"]["parts"].as_array() {
                let mut joined = String::new();
                for p in parts {
                    if let Some(t) = p["text"].as_str() {
                        joined.push_str(t);
                    }
                }
                if !joined.is_empty() {
                    return Ok(joined);
                }
            }
            Err(CoreError::InvalidConfig(
                "Gemini 响应中缺少 candidates[0].content.parts[].text".into(),
            ))
        }
        AiProtocol::AnthropicNative => {
            if let Some(blocks) = val["content"].as_array() {
                let mut joined = String::new();
                for blk in blocks {
                    if blk["type"].as_str() == Some("text") {
                        if let Some(t) = blk["text"].as_str() {
                            joined.push_str(t);
                        }
                    }
                }
                if !joined.is_empty() {
                    return Ok(joined);
                }
            }
            Err(CoreError::InvalidConfig(
                "Claude 响应中缺少 content[].text".into(),
            ))
        }
    }
}

pub fn build_models_request(provider: &AiProviderConfig, api_key: &str) -> HttpRequest {
    let base = trim_base(&provider.base_url);
    let mut headers: Vec<(String, String)> = provider
        .custom_headers
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();

    let url = match provider.protocol {
        AiProtocol::OpenAiCompatible => {
            if !api_key.trim().is_empty() {
                headers.push(("Authorization".into(), format!("Bearer {}", api_key.trim())));
            }
            if base.ends_with("/models") {
                base.to_string()
            } else {
                format!("{base}/models")
            }
        }
        AiProtocol::GeminiNative => {
            if !api_key.trim().is_empty() {
                headers.push(("x-goog-api-key".into(), api_key.trim().to_string()));
            }
            let prefix = if base.ends_with("/v1beta") || base.ends_with("/v1") {
                base.to_string()
            } else {
                format!("{base}/v1beta")
            };
            format!("{prefix}/models")
        }
        AiProtocol::AnthropicNative => {
            if !api_key.trim().is_empty() {
                headers.push(("x-api-key".into(), api_key.trim().to_string()));
            }
            headers.push(("anthropic-version".into(), "2023-06-01".into()));
            if base.ends_with("/v1") {
                format!("{base}/models")
            } else {
                format!("{base}/v1/models")
            }
        }
    };

    HttpRequest {
        method: "GET".into(),
        url,
        headers,
        body: None,
        proxy_url: provider.proxy_url.clone(),
        timeout_secs: provider.timeout_secs.min(30),
    }
}

pub fn parse_models_response(protocol: AiProtocol, body: &str) -> Result<Vec<String>, CoreError> {
    let val: Value = serde_json::from_str(body)?;
    let mut models = Vec::new();
    match protocol {
        AiProtocol::OpenAiCompatible | AiProtocol::AnthropicNative => {
            if let Some(arr) = val["data"].as_array() {
                for item in arr {
                    if let Some(id) = item["id"].as_str() {
                        models.push(id.to_string());
                    }
                }
            }
        }
        AiProtocol::GeminiNative => {
            if let Some(arr) = val["models"].as_array() {
                for item in arr {
                    if let Some(name) = item["name"].as_str() {
                        models.push(name.trim_start_matches("models/").to_string());
                    }
                }
            }
        }
    }
    models.sort();
    models.dedup();
    Ok(models)
}

fn summarize_http_error(status: u16, body: &str, api_key: &str) -> String {
    let snippet: String = body.chars().take(280).collect();
    let msg = format!("HTTP {status}: {snippet}");
    redact_secret(&msg, api_key)
}

async fn execute_http_async(req: HttpRequest, api_key: &str) -> Result<(u16, String), CoreError> {
    let key_copy = api_key.to_string();
    let res = tokio::task::spawn_blocking(move || send_http_request(&req))
        .await
        .map_err(|e| CoreError::InvalidConfig(format!("HTTP task join error: {e}")))?;
    match res {
        Ok(r) => Ok((r.status, r.body)),
        Err(e) => Err(CoreError::InvalidConfig(redact_secret(
            &e.to_string(),
            &key_copy,
        ))),
    }
}

async fn translate_chunk_with_temp(
    provider: &AiProviderConfig,
    api_key: &str,
    system_template: &str,
    source_lang: &str,
    target_lang: &str,
    items: &[BatchTranslateItem],
    term_glossary: &HashMap<String, String>,
    temp_override: Option<f32>,
) -> (Result<HashMap<usize, String>, CoreError>, HashMap<usize, String>, bool) {
    let mut cfg = provider.clone();
    if let Some(t) = temp_override {
        cfg.temperature = t;
    }
    let (sys, user) = build_batch_prompts(
        system_template,
        source_lang,
        target_lang,
        items,
        term_glossary,
    );
    let expected_indices: Vec<usize> = items.iter().map(|it| it.index).collect();
    let backoffs_ms = [600u64, 1500u64];
    let mut last_err = None;
    let mut best_partial = HashMap::new();
    let mut saw_truncated = false;

    for attempt in 0..=backoffs_ms.len() {
        let req = match build_chat_request(&cfg, api_key, &sys, &user, true) {
            Ok(r) => r,
            Err(e) => return (Err(e), best_partial, saw_truncated),
        };
        match execute_http_async(req, api_key).await {
            Ok((status, body)) if (200..300).contains(&status) => {
                let truncated = is_response_truncated(cfg.protocol, &body);
                if truncated {
                    saw_truncated = true;
                }
                match extract_chat_text(cfg.protocol, &body) {
                    Ok(txt) => match parse_batch_json_response(&txt, &expected_indices) {
                        Ok(parsed) => {
                            if !truncated && parsed.len() >= expected_indices.len() {
                                return (Ok(parsed), HashMap::new(), false);
                            }
                            for (k, v) in parsed {
                                best_partial.insert(k, v);
                            }
                            last_err = Some(CoreError::InvalidConfig(
                                "AI 输出不完整或被截断，正在尝试拆批补全".into(),
                            ));
                            break;
                        }
                        Err(e) => {
                            let salvaged = parse_partial_json_strings(&txt, &expected_indices);
                            for (k, v) in salvaged {
                                best_partial.insert(k, v);
                            }
                            last_err = Some(CoreError::InvalidConfig(redact_secret(
                                &strip_err_prefix(&e),
                                api_key,
                            )));
                            break;
                        }
                    },
                    Err(e) => {
                        last_err = Some(CoreError::InvalidConfig(redact_secret(
                            &strip_err_prefix(&e),
                            api_key,
                        )));
                        break;
                    }
                }
            }
            Ok((status, body)) => {
                let err_msg = summarize_http_error(status, &body, api_key);
                let retryable = status == 429 || status >= 500;
                last_err = Some(CoreError::InvalidConfig(err_msg));
                if !retryable {
                    break;
                }
            }
            Err(e) => {
                last_err = Some(CoreError::InvalidConfig(redact_secret(
                    &strip_err_prefix(&e),
                    api_key,
                )));
            }
        }
        if attempt < backoffs_ms.len() {
            tokio::time::sleep(Duration::from_millis(backoffs_ms[attempt])).await;
        }
    }

    (
        Err(last_err.unwrap_or_else(|| CoreError::InvalidConfig("AI 翻译请求失败".into()))),
        best_partial,
        saw_truncated,
    )
}

fn translate_batch_recursive<'a>(
    provider: &'a AiProviderConfig,
    api_key: &'a str,
    system_template: &'a str,
    source_lang: &'a str,
    target_lang: &'a str,
    items: &'a [BatchTranslateItem],
    term_glossary: &'a HashMap<String, String>,
) -> std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<HashMap<usize, String>, CoreError>> + Send + 'a>,
> {
    Box::pin(async move {
        if items.is_empty() {
            return Ok(HashMap::new());
        }

        let mut acc: HashMap<usize, String> = HashMap::new();
        let (res1, partial1, _trunc1) = translate_chunk_with_temp(
            provider,
            api_key,
            system_template,
            source_lang,
            target_lang,
            items,
            term_glossary,
            None,
        )
        .await;

        match res1 {
            Ok(full) => return Ok(full),
            Err(e1) => {
                for (k, v) in partial1 {
                    acc.insert(k, v);
                }
                let remaining: Vec<BatchTranslateItem> = items
                    .iter()
                    .filter(|it| !acc.contains_key(&it.index))
                    .cloned()
                    .collect();

                if remaining.is_empty() {
                    return Ok(acc);
                }

                // If chunk has > 1 item, split in half to isolate repetition/truncation
                if remaining.len() > 1 {
                    let mid = remaining.len() / 2;
                    let (left, right) = remaining.split_at(mid);
                    let mut last_split_err: Option<CoreError> = None;

                    match translate_batch_recursive(
                        provider,
                        api_key,
                        system_template,
                        source_lang,
                        target_lang,
                        left,
                        term_glossary,
                    )
                    .await
                    {
                        Ok(m) => acc.extend(m),
                        Err(e) => last_split_err = Some(e),
                    }
                    match translate_batch_recursive(
                        provider,
                        api_key,
                        system_template,
                        source_lang,
                        target_lang,
                        right,
                        term_glossary,
                    )
                    .await
                    {
                        Ok(m) => acc.extend(m),
                        Err(e) => last_split_err = Some(e),
                    }

                    if !acc.is_empty() {
                        return Ok(acc);
                    }
                    return Err(last_split_err.unwrap_or(e1));
                }

                // Single item fallback: retry once with slightly higher temperature to break repetition
                let bumped = (provider.temperature + 0.35).clamp(0.45, 0.85);
                let (res2, partial2, _) = translate_chunk_with_temp(
                    provider,
                    api_key,
                    system_template,
                    source_lang,
                    target_lang,
                    &remaining,
                    term_glossary,
                    Some(bumped),
                )
                .await;
                match res2 {
                    Ok(m) => {
                        acc.extend(m);
                        Ok(acc)
                    }
                    Err(e2) => {
                        acc.extend(partial2);
                        if !acc.is_empty() {
                            Ok(acc)
                        } else {
                            Err(e2)
                        }
                    }
                }
            }
        }
    })
}

pub async fn translate_batch(
    provider: &AiProviderConfig,
    api_key: &str,
    system_template: &str,
    source_lang: &str,
    target_lang: &str,
    items: &[BatchTranslateItem],
    term_glossary: &HashMap<String, String>,
) -> Result<BatchTranslateOutput, CoreError> {
    if items.is_empty() {
        return Ok(BatchTranslateOutput::default());
    }
    if provider.model.trim().is_empty() {
        return Err(CoreError::InvalidConfig(
            "请先为当前 AI 提供商填写模型名称".into(),
        ));
    }

    let translations = translate_batch_recursive(
        provider,
        api_key,
        system_template,
        source_lang,
        target_lang,
        items,
        term_glossary,
    )
    .await?;

    let mut warnings = HashMap::new();
    for item in items {
        if let Some(tr) = translations.get(&item.index) {
            if let Some(warn) = check_control_token_mismatch(&item.original, tr) {
                warnings.insert(item.index, warn);
            }
        }
    }
    Ok(BatchTranslateOutput {
        translations,
        warnings,
    })
}

pub async fn test_provider_connection(
    provider: &AiProviderConfig,
    api_key: &str,
    source_lang: &str,
    target_lang: &str,
) -> ProviderTestResult {
    let started = Instant::now();
    let sample_items = vec![BatchTranslateItem {
        index: 0,
        original: "ポーション".into(),
        context: "test".into(),
    }];
    let empty_terms = HashMap::new();
    match translate_batch(
        provider,
        api_key,
        "你是游戏本地化助手。",
        source_lang,
        target_lang,
        &sample_items,
        &empty_terms,
    )
    .await
    {
        Ok(out) => ProviderTestResult {
            ok: true,
            latency_ms: started.elapsed().as_millis() as u64,
            sample_output: out.translations.get(&0).cloned(),
            error: None,
        },
        Err(e) => ProviderTestResult {
            ok: false,
            latency_ms: started.elapsed().as_millis() as u64,
            sample_output: None,
            error: Some(redact_secret(&e.to_string(), api_key)),
        },
    }
}

pub async fn fetch_provider_models(
    provider: &AiProviderConfig,
    api_key: &str,
) -> Result<Vec<String>, CoreError> {
    let req = build_models_request(provider, api_key);
    let (status, body) = execute_http_async(req, api_key).await?;
    if !(200..300).contains(&status) {
        return Err(CoreError::InvalidConfig(summarize_http_error(
            status, &body, api_key,
        )));
    }
    parse_models_response(provider.protocol, &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_provider(protocol: AiProtocol, base_url: &str, model: &str) -> AiProviderConfig {
        AiProviderConfig {
            id: "p1".into(),
            name: "Test".into(),
            preset_id: Some("openai".into()),
            protocol,
            base_url: base_url.into(),
            api_key_enc: String::new(),
            model: model.into(),
            custom_headers: HashMap::new(),
            proxy_url: None,
            temperature: 0.2,
            max_tokens: Some(1024),
            timeout_secs: 30,
            batch_size: 10,
            concurrency: 2,
            is_custom: false,
        }
    }

    #[test]
    fn control_tokens_and_mismatch_check() {
        let tokens = extract_control_tokens("\\C[2]\\N[1]\\nHPが%1回復した[r]!");
        assert_eq!(tokens, vec!["\\C[2]", "\\N[1]", "\\n", "%1", "[r]"]);
        assert!(check_control_token_mismatch(
            "\\C[2]\\N[1]の攻撃！",
            "\\C[2]\\N[1]的攻击！"
        )
        .is_none());
        let warn = check_control_token_mismatch("\\N[1]のHPが%1回復", "HP恢复了%1").unwrap();
        assert!(warn.contains("\\N[1]"));

        // CJK double-bracket dialogue must NOT be flagged as control token
        let cjk_tokens = extract_control_tokens("[[...まだ...だ...\\.こ、こんなで...]]\\.\\.\\.\\^");
        assert!(!cjk_tokens.iter().any(|t| t.contains("まだ")));
        assert!(check_control_token_mismatch(
            "[[...まだ...だ...\\.こ、こんなで...]]\\.\\.\\.\\^",
            "[[...还没...\\.这、这样...]]\\.\\.\\.\\^"
        )
        .is_none());

        // WOLF RPG multi-letter control tokens & non-ASCII ruby
        let wolf_tokens = extract_control_tokens("\\cself[0]のHPが\\cdb[0:1:2]回復\\@\\r[漢字,かんじ]");
        assert_eq!(wolf_tokens, vec!["\\cself[0]", "\\cdb[0:1:2]", "\\@"]);
        assert!(check_control_token_mismatch(
            "\\cself[0]のHPが\\cdb[0:1:2]回復\\@\\r[漢字,かんじ]",
            "\\cself[0]的HP恢复了\\cdb[0:1:2]\\@\\r[汉字,汉字]"
        )
        .is_none());
        let wolf_warn = check_control_token_mismatch(
            "\\cself[0]が攻撃",
            "发动了攻击"
        ).unwrap();
        assert!(wolf_warn.contains("\\cself[0]"));
    }

    #[test]
    fn partial_json_salvages_completed_entries_before_truncation() {
        let truncated = "{\n  \"0\": \"治疗药水\",\n  \"1\": \"黄金之\\\"剑\\\"\",\n  \"2\": \"未闭合的截断字符串";
        let salvaged = parse_partial_json_strings(truncated, &[0, 1, 2]);
        assert_eq!(salvaged.get(&0).map(String::as_str), Some("治疗药水"));
        assert_eq!(salvaged.get(&1).map(String::as_str), Some("黄金之\"剑\""));
        assert!(!salvaged.contains_key(&2));
    }

    #[test]
    fn prompt_builder_filters_terms_and_parses_fenced_json() {
        let mut terms = HashMap::new();
        terms.insert("エリクサー".into(), "万能药".into());
        terms.insert("未使用の用語".into(), "不会出现".into());
        let items = vec![BatchTranslateItem {
            index: 0,
            original: "エリクサーを手に入れた！".into(),
            context: "item".into(),
        }];
        let (sys, user) = build_batch_prompts("翻译RPG", "ja", "zh-CN", &items, &terms);
        assert!(sys.contains("エリクサー => 万能药"));
        assert!(!sys.contains("未使用の用語"));
        assert!(user.contains("\"0\""));

        let parsed = parse_batch_json_response(
            "```json\n{\"0\": \"获得了万能药！\"}\n```",
            &[0],
        )
        .unwrap();
        assert_eq!(parsed.get(&0).map(String::as_str), Some("获得了万能药！"));
    }

    #[test]
    fn protocol_builders_and_extractors() {
        // OpenAI
        let oa = sample_provider(
            AiProtocol::OpenAiCompatible,
            "https://api.deepseek.com/v1",
            "deepseek-chat",
        );
        let oa_req = build_chat_request(&oa, "sk-oa", "sys", "usr", true).unwrap();
        assert_eq!(oa_req.url, "https://api.deepseek.com/v1/chat/completions");
        assert!(oa_req
            .headers
            .iter()
            .any(|(k, v)| k == "Authorization" && v == "Bearer sk-oa"));
        let oa_text = extract_chat_text(
            AiProtocol::OpenAiCompatible,
            r#"{"choices":[{"message":{"content":"{\"0\":\"治疗药水\"}"}}]}"#,
        )
        .unwrap();
        assert!(oa_text.contains("治疗药水"));

        // Gemini (API key MUST be in header, never query string)
        let gm = sample_provider(
            AiProtocol::GeminiNative,
            "https://generativelanguage.googleapis.com",
            "gemini-2.5-flash",
        );
        let gm_req = build_chat_request(&gm, "gem-key", "sys", "usr", true).unwrap();
        assert_eq!(
            gm_req.url,
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:generateContent"
        );
        assert!(!gm_req.url.contains("gem-key"));
        assert!(gm_req
            .headers
            .iter()
            .any(|(k, v)| k == "x-goog-api-key" && v == "gem-key"));
        let gm_text = extract_chat_text(
            AiProtocol::GeminiNative,
            r#"{"candidates":[{"content":{"parts":[{"text":"{\"0\":\"药水\"}"}]}}]}"#,
        )
        .unwrap();
        assert!(gm_text.contains("药水"));

        // Anthropic
        let cl = sample_provider(
            AiProtocol::AnthropicNative,
            "https://api.anthropic.com",
            "claude-sonnet-4-20250514",
        );
        let cl_req = build_chat_request(&cl, "ant-key", "sys", "usr", false).unwrap();
        assert_eq!(cl_req.url, "https://api.anthropic.com/v1/messages");
        assert!(cl_req
            .headers
            .iter()
            .any(|(k, v)| k == "x-api-key" && v == "ant-key"));
        let cl_text = extract_chat_text(
            AiProtocol::AnthropicNative,
            r#"{"content":[{"type":"text","text":"{\"0\":\"回复药\"}"}]}"#,
        )
        .unwrap();
        assert!(cl_text.contains("回复药"));
    }
}
