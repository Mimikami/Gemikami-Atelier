use crate::session::{SessionManager, SessionMeta};
use crate::CoreError;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use base64::Engine;
use okm_protocol::{JsonRpcRequest, JsonRpcResponse, ERR_AUTH_FAILED};
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Mutex};

const WS_MAGIC_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

#[derive(Deserialize)]
struct AuthHelloParams {
    token: String,
}

pub struct WsBridgeServer {
    addr: SocketAddr,
    allowed_tokens: Arc<Mutex<HashMap<String, Option<SessionMeta>>>>,
    shutdown_tx: mpsc::Sender<()>,
}

impl WsBridgeServer {
    pub async fn start(sessions: Arc<SessionManager>) -> Result<Self, CoreError> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let allowed_tokens: Arc<Mutex<HashMap<String, Option<SessionMeta>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let (shutdown_tx, mut shutdown_rx) = mpsc::channel::<()>(1);

        let tokens_ref = Arc::clone(&allowed_tokens);
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shutdown_rx.recv() => break,
                    accept_res = listener.accept() => {
                        let Ok((stream, _)) = accept_res else { break; };
                        let mgr = Arc::clone(&sessions);
                        let toks = Arc::clone(&tokens_ref);
                        tokio::spawn(async move {
                            let _ = handle_ws_client(stream, mgr, toks).await;
                        });
                    }
                }
            }
        });

        Ok(Self {
            addr,
            allowed_tokens,
            shutdown_tx,
        })
    }

    pub fn ws_url(&self) -> String {
        format!("ws://{}/rpc", self.addr)
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub async fn allow_token(&self, token: impl Into<String>) {
        self.allowed_tokens.lock().await.insert(token.into(), None);
    }

    pub async fn allow_token_with_meta(&self, token: impl Into<String>, meta: SessionMeta) {
        self.allowed_tokens
            .lock()
            .await
            .insert(token.into(), Some(meta));
    }

    pub async fn revoke_token(&self, token: &str) {
        self.allowed_tokens.lock().await.remove(token);
    }

    pub async fn shutdown(self) {
        let _ = self.shutdown_tx.send(()).await;
    }
}

async fn handle_ws_client(
    stream: TcpStream,
    sessions: Arc<SessionManager>,
    allowed_tokens: Arc<Mutex<HashMap<String, Option<SessionMeta>>>>,
) -> Result<(), CoreError> {
    let mut reader = BufReader::new(stream);
    let mut req_lines = Vec::new();
    loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).await?;
        if n == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        req_lines.push(line.trim_end_matches(&['\r', '\n'][..]).to_string());
    }

    let sec_key = req_lines
        .iter()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            if k.trim().eq_ignore_ascii_case("sec-websocket-key") {
                Some(v.trim().to_string())
            } else {
                None
            }
        })
        .ok_or_else(|| CoreError::InvalidConfig("missing Sec-WebSocket-Key".into()))?;

    let accept = compute_ws_accept(&sec_key);
    let handshake_resp = format!(
        "HTTP/1.1 101 Switching Protocols\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Accept: {accept}\r\n\r\n"
    );

    let mut raw_stream = reader.into_inner();
    raw_stream.write_all(handshake_resp.as_bytes()).await?;
    raw_stream.flush().await?;

    let (mut rd, mut wr) = raw_stream.into_split();

    // First frame must be auth.hello within 3s
    let first_text = tokio::time::timeout(Duration::from_secs(3), read_ws_text(&mut rd, &mut wr))
        .await
        .map_err(|_| CoreError::Timeout("auth.hello".into()))??;

    let Some(first_json) = first_text else {
        send_ws_close(&mut wr, 4001, "auth required").await;
        return Ok(());
    };

    let Ok(req) = serde_json::from_str::<JsonRpcRequest>(&first_json) else {
        send_ws_close(&mut wr, 4001, "invalid auth.hello").await;
        return Ok(());
    };
    if req.method != "auth.hello" {
        send_ws_close(&mut wr, 4001, "expected auth.hello").await;
        return Ok(());
    }
    let Ok(hello) = serde_json::from_value::<AuthHelloParams>(req.params) else {
        send_ws_close(&mut wr, 4001, "missing token").await;
        return Ok(());
    };

    let meta_opt = allowed_tokens.lock().await.get(&hello.token).cloned();
    let Some(session_meta) = meta_opt else {
        let err_resp = JsonRpcResponse::err(req.id, ERR_AUTH_FAILED, "invalid session token", None);
        let _ = write_ws_text(&mut wr, &serde_json::to_vec(&err_resp)?).await;
        send_ws_close(&mut wr, 4001, "unauthorized").await;
        return Ok(());
    };

    let ok_resp = JsonRpcResponse::ok(req.id, json!({ "authenticated": true }));
    write_ws_text(&mut wr, &serde_json::to_vec(&ok_resp)?).await?;

    let (inbound_tx, inbound_rx) = mpsc::channel::<Vec<u8>>(64);
    let (outbound_tx, mut outbound_rx) = mpsc::channel::<Vec<u8>>(64);
    let _sid = sessions
        .register_channels_with_meta("ws", outbound_tx, inbound_rx, session_meta)
        .await;

    let writer_task = tokio::spawn(async move {
        while let Some(payload) = outbound_rx.recv().await {
            if write_ws_text(&mut wr, &payload).await.is_err() {
                break;
            }
        }
    });

    // Note: ping/pong on ws_rx handled without writer contention via separate check
    while let Ok(Some(text)) = read_ws_text_only(&mut rd).await {
        if inbound_tx.send(text.into_bytes()).await.is_err() {
            break;
        }
    }

    drop(inbound_tx);
    let _ = writer_task.await;
    Ok(())
}

async fn read_ws_text(
    rd: &mut OwnedReadHalf,
    wr: &mut OwnedWriteHalf,
) -> Result<Option<String>, CoreError> {
    loop {
        match read_ws_frame(rd).await? {
            WsFrame::Text(s) => return Ok(Some(s)),
            WsFrame::Ping(p) => {
                write_ws_frame(wr, 0xA, &p).await?;
            }
            WsFrame::Pong => continue,
            WsFrame::Close => return Ok(None),
        }
    }
}

async fn read_ws_text_only(rd: &mut OwnedReadHalf) -> Result<Option<String>, CoreError> {
    loop {
        match read_ws_frame(rd).await? {
            WsFrame::Text(s) => return Ok(Some(s)),
            WsFrame::Ping(_) | WsFrame::Pong => continue,
            WsFrame::Close => return Ok(None),
        }
    }
}

enum WsFrame {
    Text(String),
    Ping(Vec<u8>),
    Pong,
    Close,
}

async fn read_ws_frame(rd: &mut OwnedReadHalf) -> Result<WsFrame, CoreError> {
    let mut hdr = [0u8; 2];
    rd.read_exact(&mut hdr).await?;
    let opcode = hdr[0] & 0x0F;
    let masked = (hdr[1] & 0x80) != 0;
    let mut len = (hdr[1] & 0x7F) as u64;

    if len == 126 {
        let mut ext = [0u8; 2];
        rd.read_exact(&mut ext).await?;
        len = u16::from_be_bytes(ext) as u64;
    } else if len == 127 {
        let mut ext = [0u8; 8];
        rd.read_exact(&mut ext).await?;
        len = u64::from_be_bytes(ext);
    }

    if len > okm_protocol::MAX_FRAME_SIZE as u64 {
        return Err(CoreError::InvalidConfig("websocket frame too large".into()));
    }

    let mut mask_key = [0u8; 4];
    if masked {
        rd.read_exact(&mut mask_key).await?;
    }

    let mut payload = vec![0u8; len as usize];
    rd.read_exact(&mut payload).await?;
    if masked {
        for (i, b) in payload.iter_mut().enumerate() {
            *b ^= mask_key[i % 4];
        }
    }

    match opcode {
        0x8 => Ok(WsFrame::Close),
        0x9 => Ok(WsFrame::Ping(payload)),
        0xA => Ok(WsFrame::Pong),
        0x1 | 0x2 | 0x0 => {
            let text = String::from_utf8(payload)
                .map_err(|e| CoreError::InvalidConfig(e.to_string()))?;
            Ok(WsFrame::Text(text))
        }
        _ => Ok(WsFrame::Close),
    }
}

async fn write_ws_text(wr: &mut OwnedWriteHalf, payload: &[u8]) -> Result<(), CoreError> {
    write_ws_frame(wr, 0x1, payload).await
}

async fn write_ws_frame(
    wr: &mut OwnedWriteHalf,
    opcode: u8,
    payload: &[u8],
) -> Result<(), CoreError> {
    let mut hdr = Vec::with_capacity(10);
    hdr.push(0x80 | (opcode & 0x0F));
    let len = payload.len();
    if len <= 125 {
        hdr.push(len as u8);
    } else if len <= 65535 {
        hdr.push(126);
        hdr.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        hdr.push(127);
        hdr.extend_from_slice(&(len as u64).to_be_bytes());
    }
    wr.write_all(&hdr).await?;
    wr.write_all(payload).await?;
    wr.flush().await?;
    Ok(())
}

async fn send_ws_close(wr: &mut OwnedWriteHalf, code: u16, reason: &str) {
    let mut body = Vec::with_capacity(2 + reason.len());
    body.extend_from_slice(&code.to_be_bytes());
    body.extend_from_slice(reason.as_bytes());
    let _ = write_ws_frame(wr, 0x8, &body).await;
}

pub fn compute_ws_accept(client_key: &str) -> String {
    let mut combined = String::with_capacity(client_key.len() + WS_MAGIC_GUID.len());
    combined.push_str(client_key.trim());
    combined.push_str(WS_MAGIC_GUID);
    let digest = sha1_digest(combined.as_bytes());
    BASE64_STD.encode(digest)
}

/// Minimal FIPS-180-1 SHA-1 strictly for RFC 6455 Sec-WebSocket-Accept handshake.
fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476, 0xC3D2E1F0];
    let bit_len = (data.len() as u64) * 8;
    let mut padded = data.to_vec();
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let [mut a, mut b, mut c, mut d, mut e] = h;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }

    let mut out = [0u8; 20];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}
