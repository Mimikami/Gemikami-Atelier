use okm_core::lan_webui::LanWebUiServer;
use okm_core::session::SessionManager;
use okm_core::ws_bridge::{compute_ws_accept, WsBridgeServer};
use okm_protocol::EngineId;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

#[test]
fn rfc6455_accept_vector_matches_spec() {
    // RFC 6455 Section 1.3 official test vector
    let accept = compute_ws_accept("dGhlIHNhbXBsZSBub25jZQ==");
    assert_eq!(accept, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
}

async fn connect_raw_ws(addr: std::net::SocketAddr) -> TcpStream {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let req = format!(
        "GET /rpc HTTP/1.1\r\n\
         Host: {addr}\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
         Sec-WebSocket-Version: 13\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut reader = BufReader::new(&mut stream);
    let mut line = String::new();
    let mut status_ok = false;
    loop {
        line.clear();
        let n = reader.read_line(&mut line).await.unwrap();
        if n == 0 || line == "\r\n" {
            break;
        }
        if line.contains("101 Switching Protocols") {
            status_ok = true;
        }
    }
    assert!(status_ok);
    stream
}

async fn send_client_ws_text(stream: &mut TcpStream, text: &str) {
    let payload = text.as_bytes();
    let mut frame = Vec::with_capacity(6 + payload.len());
    frame.push(0x81);
    let mask = [0x11u8, 0x22, 0x33, 0x44];
    if payload.len() <= 125 {
        frame.push(0x80 | (payload.len() as u8));
    } else {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    }
    frame.extend_from_slice(&mask);
    for (i, b) in payload.iter().enumerate() {
        frame.push(b ^ mask[i % 4]);
    }
    stream.write_all(&frame).await.unwrap();
    stream.flush().await.unwrap();
}

async fn read_server_ws_text(stream: &mut TcpStream) -> Option<String> {
    let mut hdr = [0u8; 2];
    if stream.read_exact(&mut hdr).await.is_err() {
        return None;
    }
    let opcode = hdr[0] & 0x0F;
    let mut len = (hdr[1] & 0x7F) as usize;
    if len == 126 {
        let mut ext = [0u8; 2];
        stream.read_exact(&mut ext).await.ok()?;
        len = u16::from_be_bytes(ext) as usize;
    }
    let mut payload = vec![0u8; len];
    stream.read_exact(&mut payload).await.ok()?;
    if opcode == 0x8 {
        return None;
    }
    String::from_utf8(payload).ok()
}

#[tokio::test]
async fn ws_bridge_auth_and_lan_webui_flow() {
    let sessions = Arc::new(SessionManager::new());
    let ws_srv = WsBridgeServer::start(Arc::clone(&sessions)).await.unwrap();
    ws_srv.allow_token("valid-secret-nonce").await;

    // 1. Invalid token gets rejected
    let mut bad_ws = connect_raw_ws(ws_srv.addr()).await;
    send_client_ws_text(
        &mut bad_ws,
        r#"{"jsonrpc":"2.0","id":1,"method":"auth.hello","params":{"token":"wrong"}}"#,
    )
    .await;
    let err_msg = read_server_ws_text(&mut bad_ws).await.unwrap();
    assert!(err_msg.contains("-32008"));

    // 2. Valid token authenticates & registers session
    let mut good_ws = connect_raw_ws(ws_srv.addr()).await;
    send_client_ws_text(
        &mut good_ws,
        r#"{"jsonrpc":"2.0","id":1,"method":"auth.hello","params":{"token":"valid-secret-nonce"}}"#,
    )
    .await;
    let ok_msg = read_server_ws_text(&mut good_ws).await.unwrap();
    assert!(ok_msg.contains("\"authenticated\":true"));

    send_client_ws_text(
        &mut good_ws,
        r#"{"jsonrpc":"2.0","method":"session.ready","params":{"engineId":"rm-mvmz","engineVersion":"MZ 1.8","gameTitle":"WS Test","capabilities":["currency"]}}"#,
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(60)).await;
    let list = sessions.list_sessions().await;
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].transport, "ws");

    // 3. LAN WebUI PIN auth + /api/sessions + /api/rpc on demo session
    let demo_sid = sessions.start_demo_session(EngineId::RmMvmz).await;
    let lan = LanWebUiServer::start(Arc::clone(&sessions), None, 0)
        .await
        .unwrap();
    let st = lan.status();
    assert!(st.url.as_deref().unwrap_or_default().starts_with("http://127.0.0.1:"));
    let pin = st.pin.unwrap();
    let port = st.port.unwrap();

    // Auth with PIN
    let auth_body = format!(r#"{{"pin":"{pin}"}}"#);
    let (auth_raw, auth_resp) = http_post_raw(port, "/api/auth", None, &auth_body).await;
    assert!(!auth_raw.contains("Access-Control-Allow-Origin: *"));
    let auth_json: Value = serde_json::from_str(&auth_resp).unwrap();
    let token = auth_json["token"].as_str().unwrap().to_string();

    // RPC over LAN HTTP (allowed method)
    let rpc_body = json!({ "sessionId": demo_sid, "method": "state.overview", "params": {} }).to_string();
    let (_, rpc_resp) = http_post_raw(port, "/api/rpc", Some(&token), &rpc_body).await;
    let rpc_json: Value = serde_json::from_str(&rpc_resp).unwrap();
    assert_eq!(rpc_json["result"]["currency"], 12500);

    // RPC over LAN HTTP (dangerous method blocked with 403)
    let eval_body = json!({ "sessionId": demo_sid, "method": "script.eval", "params": { "code": "1+1" } }).to_string();
    let (eval_raw, _) = http_post_raw(port, "/api/rpc", Some(&token), &eval_body).await;
    assert!(eval_raw.starts_with("HTTP/1.1 403"));

    lan.shutdown().await;
    ws_srv.shutdown().await;
}

#[tokio::test]
async fn lan_webui_blocks_path_traversal_and_rate_limits_pin() {
    let sessions = Arc::new(SessionManager::new());
    let tmp_root = std::env::temp_dir().join(format!("okm_webui_sec_{}", std::process::id()));
    let dist_dir = tmp_root.join("dist");
    let _ = std::fs::create_dir_all(&dist_dir);
    let secret_outside = tmp_root.join("secret.txt");
    std::fs::write(&secret_outside, "TOP_SECRET_LEAK").unwrap();
    std::fs::write(dist_dir.join("index.html"), "<html>ok</html>").unwrap();

    let lan = LanWebUiServer::start(Arc::clone(&sessions), Some(dist_dir), 0)
        .await
        .unwrap();
    let st = lan.status();
    let pin = st.pin.unwrap();
    let port = st.port.unwrap();

    // Traversal & absolute path read must not return outside file
    let secret_abs = secret_outside.to_string_lossy().replace('\\', "/");
    let (_, abs_body) = http_get_raw(port, &secret_abs).await;
    assert!(!abs_body.contains("TOP_SECRET_LEAK"));

    let (_, trav_body) = http_get_raw(port, "/../secret.txt").await;
    assert!(!trav_body.contains("TOP_SECRET_LEAK"));

    // 5 wrong PINs trigger 429 lockout even for the real PIN right after
    for _ in 0..4 {
        let (hdr, _) = http_post_raw(port, "/api/auth", None, r#"{"pin":"000000"}"#).await;
        assert!(hdr.starts_with("HTTP/1.1 401"));
    }
    let (hdr5, _) = http_post_raw(port, "/api/auth", None, r#"{"pin":"000000"}"#).await;
    assert!(hdr5.starts_with("HTTP/1.1 429"));

    let valid_body = format!(r#"{{"pin":"{pin}"}}"#);
    let (locked_hdr, _) = http_post_raw(port, "/api/auth", None, &valid_body).await;
    assert!(locked_hdr.starts_with("HTTP/1.1 429"));

    lan.shutdown().await;
    let _ = std::fs::remove_dir_all(&tmp_root);
}

async fn http_get_raw(port: u16, path: &str) -> (String, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let req = format!(
        "GET {path} HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Connection: close\r\n\r\n"
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut resp = String::new();
    s.read_to_string(&mut resp).await.unwrap();
    resp.split_once("\r\n\r\n")
        .map(|(h, b)| (h.to_string(), b.to_string()))
        .unwrap_or_default()
}

async fn http_post_raw(port: u16, path: &str, bearer: Option<&str>, body: &str) -> (String, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let auth_hdr = match bearer {
        Some(t) => format!("Authorization: Bearer {t}\r\n"),
        None => String::new(),
    };
    let req = format!(
        "POST {path} HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         {auth_hdr}Connection: close\r\n\r\n{body}",
        body.len()
    );
    s.write_all(req.as_bytes()).await.unwrap();
    let mut resp = String::new();
    s.read_to_string(&mut resp).await.unwrap();
    resp.split_once("\r\n\r\n")
        .map(|(h, b)| (h.to_string(), b.to_string()))
        .unwrap_or_default()
}
