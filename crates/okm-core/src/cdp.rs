use crate::CoreError;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use base64::Engine;
use okm_protocol::BootConfig;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::net::TcpListener;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdpTarget {
    pub id: String,
    #[serde(default)]
    pub title: String,
    #[serde(rename = "type", default)]
    pub target_type: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub web_socket_debugger_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdpInjectReport {
    pub cdp_port: u16,
    pub target_title: String,
    pub target_url: String,
}

pub fn pick_free_port() -> Result<u16, CoreError> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    Ok(listener.local_addr()?.port())
}

pub fn build_mvmz_injection_script(agent_js: &str, boot_config: &BootConfig) -> Result<String, CoreError> {
    let cfg_json = serde_json::to_string(boot_config)?;
    Ok(format!(
        "window.__OKM_BOOT_CONFIG__ = {cfg_json};\n{agent_js}\nif (typeof window.__OKM_START_MVMZ__ === 'function' && !window.__OKM_MVMZ_STARTED__) {{ window.__OKM_MVMZ_STARTED__ = true; window.__OKM_START_MVMZ__(window.__OKM_BOOT_CONFIG__); }}\n"
    ))
}

async fn http_get_json(port: u16, path: &str) -> Result<Value, CoreError> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).await?;
    let req = format!(
        "GET {path} HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Accept: application/json\r\n\
         Connection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await?;
    stream.flush().await?;

    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await?;
    let text = String::from_utf8_lossy(&raw);
    let Some((_, body)) = text.split_once("\r\n\r\n") else {
        return Err(CoreError::InvalidConfig("invalid HTTP response from CDP".into()));
    };
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return Err(CoreError::InvalidConfig("empty HTTP body from CDP".into()));
    }
    Ok(serde_json::from_str(trimmed)?)
}

pub async fn discover_cdp_target(port: u16) -> Result<Option<CdpTarget>, CoreError> {
    let val = match http_get_json(port, "/json/list").await {
        Ok(v) => v,
        Err(_) => http_get_json(port, "/json").await?,
    };
    let targets: Vec<CdpTarget> = serde_json::from_value(val)?;
    let chosen = targets
        .into_iter()
        .find(|t| {
            !t.web_socket_debugger_url.is_empty()
                && (t.target_type == "page" || t.target_type == "webview" || t.target_type.is_empty())
                && !t.url.starts_with("devtools://")
                && !t.url.contains("_generated_background_page")
        });
    Ok(chosen)
}

pub async fn wait_and_inject_cdp(
    port: u16,
    script: &str,
    timeout: Duration,
) -> Result<CdpInjectReport, CoreError> {
    let start = Instant::now();
    let target = loop {
        if let Ok(Some(t)) = discover_cdp_target(port).await {
            break t;
        }
        if start.elapsed() >= timeout {
            return Err(CoreError::Timeout(format!(
                "CDP target on 127.0.0.1:{port} did not appear within {}s",
                timeout.as_secs()
            )));
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    };

    inject_into_ws_url(&target.web_socket_debugger_url, script).await?;
    Ok(CdpInjectReport {
        cdp_port: port,
        target_title: target.title,
        target_url: target.url,
    })
}

async fn inject_into_ws_url(ws_url: &str, script: &str) -> Result<(), CoreError> {
    let rest = ws_url
        .strip_prefix("ws://")
        .ok_or_else(|| CoreError::InvalidConfig(format!("unsupported CDP URL: {ws_url}")))?;
    let (host_port, path) = match rest.split_once('/') {
        Some((hp, p)) => (hp, format!("/{p}")),
        None => (rest, "/".to_string()),
    };

    let mut stream = TcpStream::connect(host_port).await?;
    let key_bytes = Uuid::new_v4().into_bytes();
    let ws_key = BASE64_STD.encode(key_bytes);
    let handshake = format!(
        "GET {path} HTTP/1.1\r\n\
         Host: {host_port}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: {ws_key}\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(handshake.as_bytes()).await?;
    stream.flush().await?;

    // Read HTTP 101 response headers
    let mut hdr_buf = Vec::with_capacity(1024);
    let mut byte = [0u8; 1];
    loop {
        stream.read_exact(&mut byte).await?;
        hdr_buf.push(byte[0]);
        if hdr_buf.ends_with(b"\r\n\r\n") || hdr_buf.len() > 16384 {
            break;
        }
    }
    let hdr_str = String::from_utf8_lossy(&hdr_buf);
    if !hdr_str.contains("101") {
        return Err(CoreError::InvalidConfig(format!(
            "CDP WebSocket handshake rejected: {}",
            hdr_str.lines().next().unwrap_or("")
        )));
    }

    let cmds = [
        json!({ "id": 1, "method": "Page.enable", "params": {} }),
        json!({ "id": 2, "method": "Page.addScriptToEvaluateOnNewDocument", "params": { "source": script } }),
        json!({ "id": 3, "method": "Runtime.evaluate", "params": { "expression": script, "awaitPromise": false, "silent": false } }),
    ];

    for cmd in &cmds {
        let payload = serde_json::to_vec(cmd)?;
        write_client_ws_frame(&mut stream, 0x1, &payload).await?;
    }

    // Wait for id == 3 response
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(CoreError::Timeout("CDP Runtime.evaluate response".into()));
        }
        let (opcode, data) = tokio::time::timeout(remaining, read_server_ws_frame(&mut stream))
            .await
            .map_err(|_| CoreError::Timeout("CDP frame read".into()))??;

        match opcode {
            0x8 => break,
            0x9 => {
                write_client_ws_frame(&mut stream, 0xA, &data).await?;
            }
            0x1 => {
                if let Ok(val) = serde_json::from_slice::<Value>(&data) {
                    if val.get("id").and_then(|v| v.as_i64()) == Some(3) {
                        if let Some(err) = val.get("error") {
                            return Err(CoreError::InvalidConfig(format!(
                                "CDP Runtime.evaluate error: {err}"
                            )));
                        }
                        if let Some(exc) = val.pointer("/result/exceptionDetails") {
                            return Err(CoreError::InvalidConfig(format!(
                                "CDP Runtime.evaluate exception: {exc}"
                            )));
                        }
                        break;
                    }
                }
            }
            _ => {}
        }
    }

    let _ = write_client_ws_frame(&mut stream, 0x8, &[]).await;
    Ok(())
}

async fn write_client_ws_frame(
    stream: &mut TcpStream,
    opcode: u8,
    payload: &[u8],
) -> Result<(), CoreError> {
    let mut hdr = Vec::with_capacity(14);
    hdr.push(0x80 | (opcode & 0x0F));
    let len = payload.len();
    if len <= 125 {
        hdr.push(0x80 | (len as u8));
    } else if len <= 65535 {
        hdr.push(0x80 | 126);
        hdr.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        hdr.push(0x80 | 127);
        hdr.extend_from_slice(&(len as u64).to_be_bytes());
    }
    let mask = Uuid::new_v4().into_bytes();
    let mask_key = [mask[0], mask[1], mask[2], mask[3]];
    hdr.extend_from_slice(&mask_key);

    let mut masked = payload.to_vec();
    for (i, b) in masked.iter_mut().enumerate() {
        *b ^= mask_key[i % 4];
    }

    stream.write_all(&hdr).await?;
    stream.write_all(&masked).await?;
    stream.flush().await?;
    Ok(())
}

async fn read_server_ws_frame(stream: &mut TcpStream) -> Result<(u8, Vec<u8>), CoreError> {
    let mut hdr = [0u8; 2];
    stream.read_exact(&mut hdr).await?;
    let opcode = hdr[0] & 0x0F;
    let masked = (hdr[1] & 0x80) != 0;
    let mut len = (hdr[1] & 0x7F) as u64;

    if len == 126 {
        let mut ext = [0u8; 2];
        stream.read_exact(&mut ext).await?;
        len = u16::from_be_bytes(ext) as u64;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        stream.read_exact(&mut ext).await?;
        len = u64::from_be_bytes(ext);
    }

    let mut mask_key = [0u8; 4];
    if masked {
        stream.read_exact(&mut mask_key).await?;
    }

    let mut payload = vec![0u8; len as usize];
    stream.read_exact(&mut payload).await?;
    if masked {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask_key[i % 4];
        }
    }
    Ok((opcode, payload))
}
