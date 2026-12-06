use crate::session::SessionManager;
use crate::CoreError;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::net::{SocketAddr, UdpSocket};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Mutex};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LanWebUiStatus {
    pub running: bool,
    pub url: Option<String>,
    pub pin: Option<String>,
    pub port: Option<u16>,
}

#[derive(Deserialize)]
struct AuthRequest {
    pin: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RpcProxyRequest {
    session_id: String,
    method: String,
    #[serde(default)]
    params: Value,
}

pub struct LanWebUiServer {
    addr: SocketAddr,
    url: String,
    pin: String,
    shutdown_tx: mpsc::Sender<()>,
}

impl LanWebUiServer {
    pub async fn start(
        sessions: Arc<SessionManager>,
        dist_dir: Option<PathBuf>,
        port: u16,
    ) -> Result<Self, CoreError> {
        let bind_addr = format!("0.0.0.0:{port}");
        let listener = match TcpListener::bind(&bind_addr).await {
            Ok(l) => l,
            Err(_) => TcpListener::bind("0.0.0.0:0").await?,
        };
        let addr = listener.local_addr()?;
        let pin = generate_pin();
        let lan_ip = detect_lan_ip().unwrap_or_else(|| "127.0.0.1".to_string());
        let url = format!("http://{lan_ip}:{}", addr.port());

        let valid_tokens: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
        let (shutdown_tx, mut shutdown_rx) = mpsc::channel::<()>(1);

        let pin_ref = pin.clone();
        let dist_ref = dist_dir.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shutdown_rx.recv() => break,
                    res = listener.accept() => {
                        let Ok((stream, _)) = res else { break; };
                        let mgr = Arc::clone(&sessions);
                        let tokens = Arc::clone(&valid_tokens);
                        let p = pin_ref.clone();
                        let d = dist_ref.clone();
                        tokio::spawn(async move {
                            let _ = handle_http(stream, mgr, tokens, p, d).await;
                        });
                    }
                }
            }
        });

        Ok(Self {
            addr,
            url,
            pin,
            shutdown_tx,
        })
    }

    pub fn status(&self) -> LanWebUiStatus {
        LanWebUiStatus {
            running: true,
            url: Some(self.url.clone()),
            pin: Some(self.pin.clone()),
            port: Some(self.addr.port()),
        }
    }

    pub async fn shutdown(self) {
        let _ = self.shutdown_tx.send(()).await;
    }
}

fn generate_pin() -> String {
    let bytes = Uuid::new_v4().into_bytes();
    let num = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) % 1_000_000;
    format!("{num:06}")
}

fn detect_lan_ip() -> Option<String> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    Some(sock.local_addr().ok()?.ip().to_string())
}

async fn handle_http(
    mut stream: TcpStream,
    sessions: Arc<SessionManager>,
    valid_tokens: Arc<Mutex<HashSet<String>>>,
    pin: String,
    dist_dir: Option<PathBuf>,
) -> Result<(), CoreError> {
    let mut buf = vec![0u8; 64 * 1024];
    let n = stream.read(&mut buf).await?;
    if n == 0 {
        return Ok(());
    }
    let req_str = String::from_utf8_lossy(&buf[..n]);
    let Some((head, body)) = req_str.split_once("\r\n\r\n") else {
        return Ok(());
    };

    let mut lines = head.lines();
    let Some(req_line) = lines.next() else {
        return Ok(());
    };
    let parts: Vec<&str> = req_line.split_whitespace().collect();
    if parts.len() < 2 {
        return Ok(());
    }
    let method = parts[0];
    let path = parts[1];

    let mut auth_token: Option<String> = None;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("authorization") {
                let val = v.trim();
                if let Some(tok) = val.strip_prefix("Bearer ") {
                    auth_token = Some(tok.trim().to_string());
                }
            }
        }
    }

    if method == "OPTIONS" {
        write_http_response(&mut stream, "204 No Content", "text/plain", b"").await?;
        return Ok(());
    }

    if method == "POST" && path == "/api/auth" {
        let Ok(req) = serde_json::from_str::<AuthRequest>(body.trim()) else {
            write_json(&mut stream, "400 Bad Request", &json!({ "error": "invalid body" })).await?;
            return Ok(());
        };
        if req.pin != pin {
            write_json(&mut stream, "401 Unauthorized", &json!({ "error": "invalid PIN" })).await?;
            return Ok(());
        }
        let token = Uuid::new_v4().simple().to_string();
        valid_tokens.lock().await.insert(token.clone());
        write_json(&mut stream, "200 OK", &json!({ "token": token })).await?;
        return Ok(());
    }

    if path.starts_with("/api/") {
        let authorized = match auth_token {
            Some(ref t) => valid_tokens.lock().await.contains(t),
            None => false,
        };
        if !authorized {
            write_json(&mut stream, "401 Unauthorized", &json!({ "error": "unauthorized" })).await?;
            return Ok(());
        }

        if method == "GET" && path == "/api/sessions" {
            let list = sessions.list_sessions().await;
            write_json(&mut stream, "200 OK", &json!({ "sessions": list })).await?;
            return Ok(());
        }

        if method == "POST" && path == "/api/rpc" {
            let Ok(rpc_req) = serde_json::from_str::<RpcProxyRequest>(body.trim()) else {
                write_json(&mut stream, "400 Bad Request", &json!({ "error": "invalid rpc body" })).await?;
                return Ok(());
            };
            match sessions
                .call(
                    &rpc_req.session_id,
                    &rpc_req.method,
                    rpc_req.params,
                    Duration::from_secs(5),
                )
                .await
            {
                Ok(result) => {
                    write_json(&mut stream, "200 OK", &json!({ "result": result })).await?;
                }
                Err(e) => {
                    write_json(
                        &mut stream,
                        "502 Bad Gateway",
                        &json!({ "error": e.to_string() }),
                    )
                    .await?;
                }
            }
            return Ok(());
        }

        write_json(&mut stream, "404 Not Found", &json!({ "error": "not found" })).await?;
        return Ok(());
    }

    // Serve static frontend/dist if available, else built-in mobile remote HTML
    if let Some(ref dir) = dist_dir {
        let rel = if path == "/" { "index.html" } else { path.trim_start_matches('/') };
        if !rel.contains("..") {
            let target = dir.join(rel);
            if target.is_file() {
                if let Ok(bytes) = std::fs::read(&target) {
                    let mime = guess_mime(rel);
                    write_http_response(&mut stream, "200 OK", mime, &bytes).await?;
                    return Ok(());
                }
            }
        }
    }

    write_http_response(&mut stream, "200 OK", "text/html; charset=utf-8", FALLBACK_HTML.as_bytes()).await?;
    Ok(())
}

fn guess_mime(path: &str) -> &'static str {
    if path.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if path.ends_with(".js") {
        "application/javascript; charset=utf-8"
    } else if path.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if path.ends_with(".json") {
        "application/json"
    } else if path.ends_with(".png") {
        "image/png"
    } else if path.ends_with(".ico") {
        "image/x-icon"
    } else if path.ends_with(".svg") {
        "image/svg+xml"
    } else {
        "application/octet-stream"
    }
}

async fn write_json(stream: &mut TcpStream, status: &str, val: &Value) -> Result<(), CoreError> {
    let bytes = serde_json::to_vec(val)?;
    write_http_response(stream, status, "application/json", &bytes).await
}

async fn write_http_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
) -> Result<(), CoreError> {
    let header = format!(
        "HTTP/1.1 {status}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Access-Control-Allow-Headers: Content-Type, Authorization\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await?;
    Ok(())
}

const FALLBACK_HTML: &str = r#"<!doctype html>
<html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Gemikami Atelier LAN Remote</title>
<style>body{font-family:system-ui,sans-serif;background:#020617;color:#e2e8f0;padding:20px;max-width:640px;margin:0 auto}
input,button{padding:8px 12px;border-radius:8px;border:1px solid #334155;background:#0f172a;color:#f8fafc}
button{background:#4f46e5;border-color:#6366f1;cursor:pointer}</style></head>
<body><h2>Gemikami Atelier LAN Remote</h2>
<div><input id="pin" placeholder="6-digit PIN"><button onclick="login()">Connect</button></div>
<pre id="out" style="margin-top:16px;background:#0f172a;padding:12px;border-radius:8px;overflow:auto"></pre>
<script>
let token="";
async function login(){
  const r=await fetch('/api/auth',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({pin:document.getElementById('pin').value})});
  const d=await r.json(); if(d.token){token=d.token; loadSessions();}else{out.textContent=JSON.stringify(d,null,2);}
}
async function loadSessions(){
  const r=await fetch('/api/sessions',{headers:{'Authorization':'Bearer '+token}});
  out.textContent=JSON.stringify(await r.json(),null,2);
}
</script></body></html>"#;
