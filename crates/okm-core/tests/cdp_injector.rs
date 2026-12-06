use okm_core::cdp::{build_mvmz_injection_script, wait_and_inject_cdp};
use okm_core::ws_bridge::compute_ws_accept;
use okm_protocol::{BootConfig, EngineId};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

#[tokio::test]
async fn cdp_discovers_target_and_injects_mvmz_script() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let captured: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
    let cap_clone = Arc::clone(&captured);

    tokio::spawn(async move {
        // 1. Handle GET /json/list
        let (mut http_sock, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 2048];
        let _ = http_sock.read(&mut buf).await;
        let targets = json!([{
            "id": "page-1",
            "title": "Mock RPG Maker MZ",
            "type": "page",
            "url": "file:///C:/Games/MockMZ/index.html",
            "webSocketDebuggerUrl": format!("ws://127.0.0.1:{port}/devtools/page/1")
        }])
        .to_string();
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{targets}",
            targets.len()
        );
        http_sock.write_all(resp.as_bytes()).await.unwrap();
        drop(http_sock);

        // 2. Handle WebSocket /devtools/page/1
        let (ws_sock, _) = listener.accept().await.unwrap();
        let mut reader = BufReader::new(ws_sock);
        let mut key = String::new();
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).await.unwrap();
            if n == 0 || line == "\r\n" {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("sec-websocket-key") {
                    key = v.trim().to_string();
                }
            }
        }
        let accept = compute_ws_accept(&key);
        let mut ws = reader.into_inner();
        let hs = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
        );
        ws.write_all(hs.as_bytes()).await.unwrap();

        for _ in 0..3 {
            let mut hdr = [0u8; 2];
            ws.read_exact(&mut hdr).await.unwrap();
            let mut len = (hdr[1] & 0x7F) as usize;
            if len == 126 {
                let mut ext = [0u8; 2];
                ws.read_exact(&mut ext).await.unwrap();
                len = u16::from_be_bytes(ext) as usize;
            }
            let mut mask = [0u8; 4];
            ws.read_exact(&mut mask).await.unwrap();
            let mut payload = vec![0u8; len];
            ws.read_exact(&mut payload).await.unwrap();
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i % 4];
            }
            let val: Value = serde_json::from_slice(&payload).unwrap();
            let id = val["id"].as_i64().unwrap();
            cap_clone.lock().unwrap().push(val);

            let reply = json!({ "id": id, "result": {} }).to_string();
            let rb = reply.as_bytes();
            let mut frame = vec![0x81u8];
            if rb.len() <= 125 {
                frame.push(rb.len() as u8);
            } else {
                frame.push(126);
                frame.extend_from_slice(&(rb.len() as u16).to_be_bytes());
            }
            frame.extend_from_slice(rb);
            ws.write_all(&frame).await.unwrap();
        }
    });

    let cfg = BootConfig {
        pipe_name: r"\\.\pipe\OpenKamiMod.1.abcd".into(),
        ws_url: Some("ws://127.0.0.1:12345/rpc".into()),
        auth_nonce: "nonce123".into(),
        engine_id: EngineId::RmMvmz,
        game_dir: None,
        runtime_dir: None,
        cdp_port: Some(port),
        save_redirect_dir: None,
        jp_locale: false,
    };
    let script = build_mvmz_injection_script("console.log('okm');", &cfg).unwrap();
    let report = wait_and_inject_cdp(port, &script, Duration::from_secs(3))
        .await
        .expect("CDP injection should succeed");

    assert_eq!(report.cdp_port, port);
    assert_eq!(report.target_title, "Mock RPG Maker MZ");

    let msgs = captured.lock().unwrap();
    assert_eq!(msgs.len(), 3);
    assert_eq!(msgs[0]["method"], "Page.enable");
    assert_eq!(msgs[1]["method"], "Page.addScriptToEvaluateOnNewDocument");
    assert_eq!(msgs[2]["method"], "Runtime.evaluate");
    assert!(msgs[2]["params"]["expression"]
        .as_str()
        .unwrap()
        .contains("nonce123"));
}

#[tokio::test]
async fn cdp_handles_http_keep_alive_without_closing_socket() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();

    tokio::spawn(async move {
        let (mut http_sock, _) = listener.accept().await.unwrap();
        let mut buf = [0u8; 2048];
        let _ = http_sock.read(&mut buf).await;
        let targets = json!([{
            "id": "page-ka",
            "title": "Electron Tyrano Keep-Alive",
            "type": "page",
            "url": "file:///C:/Games/Tyrano/index.html",
            "webSocketDebuggerUrl": format!("ws://127.0.0.1:{port}/devtools/page/ka")
        }])
        .to_string();
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{targets}",
            targets.len()
        );
        http_sock.write_all(resp.as_bytes()).await.unwrap();
        // Intentionally hold HTTP socket open (Keep-Alive, no TCP FIN) while WS connects
        tokio::time::sleep(Duration::from_secs(5)).await;
        drop(http_sock);
    });

    let found = tokio::time::timeout(
        Duration::from_secs(2),
        okm_core::cdp::discover_cdp_target(port),
    )
    .await
    .expect("discover_cdp_target must not hang on HTTP/1.1 Keep-Alive")
    .unwrap()
    .expect("target should be discovered");

    assert_eq!(found.title, "Electron Tyrano Keep-Alive");
}
