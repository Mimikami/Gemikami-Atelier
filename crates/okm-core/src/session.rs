use crate::boot_config::BootConfigMapping;
use crate::transport::{
    generate_auth_nonce, generate_pipe_name, read_frame, write_frame, NamedPipeServer,
};
use crate::CoreError;
use okm_hook_runtime::{read_boot_config, HookRuntime};
use okm_protocol::{
    capability, BootConfig, EngineId, JsonRpcRequest, JsonRpcResponse, LockRule, PingResult,
    RpcMessage, SessionReadyParams, ERR_INVALID_TARGET_ID, ERR_METHOD_NOT_FOUND,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{broadcast, mpsc, oneshot, Mutex};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionEvent {
    Ready {
        session_id: String,
        params: SessionReadyParams,
    },
    Notification {
        session_id: String,
        method: String,
        params: Value,
    },
    Closed {
        session_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub glossary_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation_launch_mode: Option<okm_protocol::TranslationLaunchMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lookahead_preset_override: Option<okm_protocol::LookaheadPreset>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preload_scene_override: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSummary {
    pub session_id: String,
    pub transport: String,
    pub ready: Option<SessionReadyParams>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<SessionMeta>,
}

struct SessionHandle {
    transport: String,
    outbound_tx: mpsc::Sender<Vec<u8>>,
    pending: Arc<Mutex<HashMap<i64, oneshot::Sender<JsonRpcResponse>>>>,
    ready: Arc<Mutex<Option<SessionReadyParams>>>,
    meta: Option<SessionMeta>,
    abort_handles: Arc<Mutex<Vec<tokio::task::AbortHandle>>>,
}

pub struct SessionManager {
    sessions: Arc<Mutex<HashMap<String, SessionHandle>>>,
    next_id: AtomicI64,
    events_tx: broadcast::Sender<SessionEvent>,
}

impl Default for SessionManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionManager {
    pub fn new() -> Self {
        let (events_tx, _) = broadcast::channel(64);
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
            next_id: AtomicI64::new(1),
            events_tx,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<SessionEvent> {
        self.events_tx.subscribe()
    }

    pub async fn register_stream<S>(&self, stream: S) -> String
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        self.register_stream_with_meta(stream, None).await
    }

    pub async fn register_stream_with_meta<S>(
        &self,
        stream: S,
        meta: Option<SessionMeta>,
    ) -> String
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let (mut reader, mut writer) = tokio::io::split(stream);
        let (inbound_tx, inbound_rx) = mpsc::channel::<Vec<u8>>(64);
        let (outbound_tx, mut outbound_rx) = mpsc::channel::<Vec<u8>>(64);
        let close_reason: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

        let writer_reason = Arc::clone(&close_reason);
        let writer_handle = tokio::spawn(async move {
            while let Some(payload) = outbound_rx.recv().await {
                if let Err(e) = write_frame(&mut writer, &payload).await {
                    let mut guard = writer_reason.lock().await;
                    if guard.is_none() {
                        *guard = Some(format!("write_frame failed: {e}"));
                    }
                    break;
                }
            }
        });

        let reader_reason = Arc::clone(&close_reason);
        let reader_handle = tokio::spawn(async move {
            loop {
                let bytes = match read_frame(&mut reader).await {
                    Ok(b) => b,
                    Err(e) => {
                        let mut guard = reader_reason.lock().await;
                        if guard.is_none() {
                            *guard = Some(format!("read_frame failed: {e}"));
                        }
                        break;
                    }
                };
                if inbound_tx.send(bytes).await.is_err() {
                    break;
                }
            }
        });

        self.register_channels_with_reason(
            "named-pipe",
            outbound_tx,
            inbound_rx,
            vec![writer_handle.abort_handle(), reader_handle.abort_handle()],
            close_reason,
            meta,
        )
        .await
    }

    pub async fn register_channels(
        &self,
        transport: &str,
        outbound_tx: mpsc::Sender<Vec<u8>>,
        inbound_rx: mpsc::Receiver<Vec<u8>>,
    ) -> String {
        self.register_channels_with_meta(transport, outbound_tx, inbound_rx, None)
            .await
    }

    pub async fn register_channels_with_meta(
        &self,
        transport: &str,
        outbound_tx: mpsc::Sender<Vec<u8>>,
        inbound_rx: mpsc::Receiver<Vec<u8>>,
        meta: Option<SessionMeta>,
    ) -> String {
        self.register_channels_with_reason(
            transport,
            outbound_tx,
            inbound_rx,
            Vec::new(),
            Arc::new(Mutex::new(None)),
            meta,
        )
        .await
    }

    pub async fn register_channels_with_handles(
        &self,
        transport: &str,
        outbound_tx: mpsc::Sender<Vec<u8>>,
        inbound_rx: mpsc::Receiver<Vec<u8>>,
        extra_handles: Vec<tokio::task::AbortHandle>,
    ) -> String {
        self.register_channels_with_reason(
            transport,
            outbound_tx,
            inbound_rx,
            extra_handles,
            Arc::new(Mutex::new(None)),
            None,
        )
        .await
    }

    async fn register_channels_with_reason(
        &self,
        transport: &str,
        outbound_tx: mpsc::Sender<Vec<u8>>,
        mut inbound_rx: mpsc::Receiver<Vec<u8>>,
        extra_handles: Vec<tokio::task::AbortHandle>,
        close_reason: Arc<Mutex<Option<String>>>,
        meta: Option<SessionMeta>,
    ) -> String {
        let session_id = Uuid::new_v4().to_string();
        let pending: Arc<Mutex<HashMap<i64, oneshot::Sender<JsonRpcResponse>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let ready: Arc<Mutex<Option<SessionReadyParams>>> = Arc::new(Mutex::new(None));
        let abort_handles: Arc<Mutex<Vec<tokio::task::AbortHandle>>> =
            Arc::new(Mutex::new(extra_handles));

        {
            let mut guard = self.sessions.lock().await;
            guard.insert(
                session_id.clone(),
                SessionHandle {
                    transport: transport.to_string(),
                    outbound_tx,
                    pending: Arc::clone(&pending),
                    ready: Arc::clone(&ready),
                    meta,
                    abort_handles: Arc::clone(&abort_handles),
                },
            );
        }

        let sessions_ref = Arc::clone(&self.sessions);
        let events_tx = self.events_tx.clone();
        let sid = session_id.clone();

        let dispatch_handle = tokio::spawn(async move {
            while let Some(bytes) = inbound_rx.recv().await {
                let Ok(text) = std::str::from_utf8(&bytes) else {
                    continue;
                };
                let Ok(msg) = RpcMessage::from_json_str(text) else {
                    continue;
                };
                match msg {
                    RpcMessage::Response(resp) => {
                        let tx = {
                            let mut guard = pending.lock().await;
                            guard.remove(&resp.id)
                        };
                        if let Some(tx) = tx {
                            let _ = tx.send(resp);
                        }
                    }
                    RpcMessage::Notification(notif) => {
                        if notif.method == "session.ready" {
                            if let Ok(params) =
                                serde_json::from_value::<SessionReadyParams>(notif.params.clone())
                            {
                                *ready.lock().await = Some(params.clone());
                                let _ = events_tx.send(SessionEvent::Ready {
                                    session_id: sid.clone(),
                                    params,
                                });
                                continue;
                            }
                        }
                        let _ = events_tx.send(SessionEvent::Notification {
                            session_id: sid.clone(),
                            method: notif.method,
                            params: notif.params,
                        });
                    }
                    RpcMessage::Request(_) => {}
                }
            }

            let removed = sessions_ref.lock().await.remove(&sid);
            pending.lock().await.clear();
            if removed.is_some() {
                let reason = close_reason.lock().await.clone();
                let _ = events_tx.send(SessionEvent::Closed {
                    session_id: sid,
                    reason,
                });
            }
        });
        abort_handles
            .lock()
            .await
            .push(dispatch_handle.abort_handle());

        session_id
    }

    pub async fn list_sessions(&self) -> Vec<SessionSummary> {
        let items: Vec<(String, String, Arc<Mutex<Option<SessionReadyParams>>>, Option<SessionMeta>)> = {
            let guard = self.sessions.lock().await;
            guard
                .iter()
                .map(|(id, h)| {
                    (
                        id.clone(),
                        h.transport.clone(),
                        Arc::clone(&h.ready),
                        h.meta.clone(),
                    )
                })
                .collect()
        };

        let mut out = Vec::with_capacity(items.len());
        for (session_id, transport, ready_arc, meta) in items {
            let ready = ready_arc.lock().await.clone();
            out.push(SessionSummary {
                session_id,
                transport,
                ready,
                meta,
            });
        }
        out
    }

    pub async fn get_session_meta(&self, session_id: &str) -> Option<SessionMeta> {
        let guard = self.sessions.lock().await;
        guard.get(session_id).and_then(|h| h.meta.clone())
    }

    pub async fn disconnect_session(&self, session_id: &str) -> bool {
        let removed = self.sessions.lock().await.remove(session_id);
        if let Some(handle) = removed {
            handle.pending.lock().await.clear();
            for ah in handle.abort_handles.lock().await.drain(..) {
                ah.abort();
            }
            let _ = self.events_tx.send(SessionEvent::Closed {
                session_id: session_id.to_string(),
                reason: Some("manual disconnect".to_string()),
            });
            true
        } else {
            false
        }
    }

    pub async fn disconnect_unready_sessions(&self) -> usize {
        let ids: Vec<String> = self
            .list_sessions()
            .await
            .into_iter()
            .filter(|s| s.ready.is_none())
            .map(|s| s.session_id)
            .collect();
        let mut count = 0usize;
        for id in ids {
            if self.disconnect_session(&id).await {
                count += 1;
            }
        }
        count
    }

    pub async fn disconnect_all_sessions(&self) -> usize {
        let ids: Vec<String> = {
            let guard = self.sessions.lock().await;
            guard.keys().cloned().collect()
        };
        let mut count = 0usize;
        for id in ids {
            if self.disconnect_session(&id).await {
                count += 1;
            }
        }
        count
    }

    pub async fn call(
        &self,
        session_id: &str,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, CoreError> {
        let (tx_out, pending_map) = {
            let guard = self.sessions.lock().await;
            let handle = guard
                .get(session_id)
                .ok_or_else(|| CoreError::SessionNotFound(session_id.to_string()))?;
            (handle.outbound_tx.clone(), Arc::clone(&handle.pending))
        };

        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let req = JsonRpcRequest::new(id, method, params);
        let bytes = serde_json::to_vec(&req)?;

        let (resp_tx, resp_rx) = oneshot::channel();
        pending_map.lock().await.insert(id, resp_tx);

        let deadline = tokio::time::Instant::now() + timeout;
        match tokio::time::timeout_at(deadline, tx_out.send(bytes)).await {
            Ok(Ok(())) => {}
            Ok(Err(_)) => {
                pending_map.lock().await.remove(&id);
                return Err(CoreError::SessionClosed(session_id.to_string()));
            }
            Err(_) => {
                pending_map.lock().await.remove(&id);
                return Err(CoreError::Timeout(method.to_string()));
            }
        }

        let resp = match tokio::time::timeout_at(deadline, resp_rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => {
                pending_map.lock().await.remove(&id);
                return Err(CoreError::SessionClosed(session_id.to_string()));
            }
            Err(_) => {
                pending_map.lock().await.remove(&id);
                return Err(CoreError::Timeout(method.to_string()));
            }
        };

        if let Some(err) = resp.error {
            return Err(CoreError::Rpc {
                code: err.code,
                message: err.message,
            });
        }

        Ok(resp.result.unwrap_or(Value::Null))
    }

    pub async fn ping(&self, session_id: &str) -> Result<PingResult, CoreError> {
        let val = self
            .call(session_id, "session.ping", json!({}), Duration::from_secs(3))
            .await?;
        Ok(serde_json::from_value(val)?)
    }

    pub async fn get_ready_info(&self, session_id: &str) -> Option<SessionReadyParams> {
        let ready_arc = {
            let guard = self.sessions.lock().await;
            guard.get(session_id).map(|h| Arc::clone(&h.ready))
        }?;
        let val = ready_arc.lock().await.clone();
        val
    }

    /// Starts an in-process simulated game adapter for testing/demoing all v1 UI panels.
    pub async fn start_demo_session(&self, engine_id: EngineId) -> String {
        let (outbound_tx, mut outbound_rx) = mpsc::channel::<Vec<u8>>(64);
        let (inbound_tx, inbound_rx) = mpsc::channel::<Vec<u8>>(64);
        let sid = self
            .register_channels("demo-sim", outbound_tx, inbound_rx)
            .await;

        let mut events = self.subscribe();
        let caps: Vec<String> = match engine_id {
            EngineId::WolfRpg => vec![
                capability::CURRENCY.into(),
                capability::WOLF_DB.into(),
                capability::LOCKS.into(),
                capability::BATTLE_GOD_MODE.into(),
            ],
            _ => vec![
                capability::CURRENCY.into(),
                capability::INVENTORY_ITEMS.into(),
                capability::INVENTORY_WEAPONS.into(),
                capability::INVENTORY_ARMORS.into(),
                capability::ACTORS_LIST.into(),
                capability::ACTORS_SKILLS.into(),
                capability::ACTORS_STATES.into(),
                capability::ACTORS_EQUIP.into(),
                capability::SWITCHES.into(),
                capability::VARIABLES.into(),
                capability::SELF_SWITCHES.into(),
                capability::LOCKS.into(),
                capability::BATTLE_GOD_MODE.into(),
                capability::BATTLE_INSTANT_WIN.into(),
                capability::BATTLE_NO_ENCOUNTER.into(),
                capability::BATTLE_ENEMIES.into(),
            ],
        };

        let ready_notif = json!({
            "jsonrpc": "2.0",
            "method": "session.ready",
            "params": {
                "engineId": engine_id,
                "engineVersion": "Demo 1.0",
                "gameTitle": format!("Gemikami Atelier Demo ({engine_id:?})"),
                "capabilities": caps,
            }
        });
        let _ = inbound_tx.send(serde_json::to_vec(&ready_notif).unwrap()).await;

        tokio::spawn(async move {
            let mut currency: i64 = 12500;
            let mut god_mode = false;
            let mut no_encounter = false;
            let mut in_battle = true;
            let mut locks: Vec<LockRule> = Vec::new();
            let mut switches: Vec<(u32, String, bool)> = (1..=30)
                .map(|i| (i, format!("ストーリー進行_{i}"), i % 3 == 0))
                .collect();
            let mut variables: Vec<(u32, String, i64)> = (1..=30)
                .map(|i| (i, format!("好感度_{i}"), (i as i64) * 10))
                .collect();
            let mut items: Vec<(u32, String, String, i32)> = vec![
                (1, "ポーション".into(), "HPを50回復する".into(), 5),
                (2, "ハイポーション".into(), "HPを200回復する".into(), 2),
                (3, "エーテル".into(), "MPを30回復する".into(), 0),
                (4, "魔王の鍵".into(), "城門を開く鍵".into(), 1),
            ];
            let mut actor_hp: i64 = 320;
            let mut actor_mp: i64 = 85;
            let mut actor_lv: i32 = 12;
            let mut enemy_hp: i64 = 450;
            let mut wolf_common_vars: Vec<i64> = vec![12500, 10, 20, 30, 1, 0];

            while let Some(raw) = outbound_rx.recv().await {
                let Ok(req) = serde_json::from_slice::<JsonRpcRequest>(&raw) else {
                    continue;
                };
                let resp = match req.method.as_str() {
                    "session.ping" => {
                        JsonRpcResponse::ok(req.id, json!({ "uptimeMs": 1000, "inBattle": in_battle }))
                    }
                    "state.overview" => JsonRpcResponse::ok(
                        req.id,
                        json!({
                            "currency": currency,
                            "mapName": "王都アストリア",
                            "inBattle": in_battle,
                            "godMode": god_mode,
                            "noEncounter": no_encounter,
                            "activeLockCount": locks.iter().filter(|l| l.enabled).count(),
                        }),
                    ),
                    "currency.set" => {
                        currency = req.params["value"].as_i64().unwrap_or(currency);
                        JsonRpcResponse::ok(req.id, json!({ "currency": currency }))
                    }
                    "inventory.list" => {
                        let owned_only = req.params["ownedOnly"].as_bool().unwrap_or(false);
                        let q = req.params["query"].as_str().unwrap_or("").to_lowercase();
                        let entries: Vec<Value> = items
                            .iter()
                            .filter(|(_, n, _, c)| (!owned_only || *c > 0) && (q.is_empty() || n.to_lowercase().contains(&q)))
                            .map(|(id, n, d, c)| json!({ "id": id, "name": n, "description": d, "count": c, "iconIndex": 176 }))
                            .collect();
                        JsonRpcResponse::ok(req.id, json!({ "total": entries.len(), "entries": entries }))
                    }
                    "inventory.set" => {
                        let id = req.params["id"].as_u64().unwrap_or(0) as u32;
                        let count = req.params["count"].as_i64().unwrap_or(0).max(0) as i32;
                        let mut actual = 0;
                        if let Some(it) = items.iter_mut().find(|x| x.0 == id) {
                            it.3 = count;
                            actual = it.3;
                        }
                        JsonRpcResponse::ok(req.id, json!({
                            "ok": true,
                            "count": actual,
                            "requested": count,
                            "clamped": actual != count
                        }))
                    }
                    "inventory.unlockAll" => {
                        let count = req.params["count"].as_i64().unwrap_or(99) as i32;
                        for it in &mut items {
                            it.3 = count;
                        }
                        JsonRpcResponse::ok(req.id, json!({ "ok": true }))
                    }
                    "actors.list" => JsonRpcResponse::ok(
                        req.id,
                        json!([{
                            "id": 1,
                            "name": "リード",
                            "nickname": "勇者",
                            "className": "剣士",
                            "inParty": true,
                            "level": actor_lv,
                            "exp": 4200,
                            "hp": actor_hp,
                            "maxHp": 500,
                            "mp": actor_mp,
                            "maxMp": 120,
                            "tp": 35,
                            "maxTp": 100,
                            "params": [500, 120, 48, 36, 28, 30, 42, 18]
                        }]),
                    ),
                    "actors.patch" => {
                        if let Some(v) = req.params["hp"].as_i64() { actor_hp = v; }
                        if let Some(v) = req.params["mp"].as_i64() { actor_mp = v; }
                        if let Some(v) = req.params["level"].as_i64() { actor_lv = v as i32; }
                        JsonRpcResponse::ok(req.id, json!({ "ok": true }))
                    }
                    "switches.list" => {
                        let q = req.params["query"].as_str().unwrap_or("").to_lowercase();
                        let val_filter = req.params["valueFilter"].as_bool();
                        let ids: Option<Vec<u32>> = req.params["ids"].as_array().map(|arr| {
                            arr.iter().filter_map(|v| v.as_u64().map(|n| n as u32)).collect()
                        });
                        let entries: Vec<Value> = switches
                            .iter()
                            .filter(|(id, name, v)| {
                                if let Some(ref allow) = ids {
                                    if !allow.contains(id) {
                                        return false;
                                    }
                                }
                                if let Some(vf) = val_filter {
                                    if *v != vf {
                                        return false;
                                    }
                                }
                                if !q.is_empty() {
                                    let val_txt = if *v { "on true" } else { "off false" };
                                    if !name.to_lowercase().contains(&q)
                                        && !id.to_string().contains(&q)
                                        && !val_txt.contains(&q)
                                    {
                                        return false;
                                    }
                                }
                                true
                            })
                            .map(|(id, name, v)| json!({ "id": id, "name": name, "value": v }))
                            .collect();
                        let total = entries.len();
                        let off = (req.params["offset"].as_u64().unwrap_or(1).max(1) - 1) as usize;
                        let lim = req.params["limit"].as_u64().unwrap_or(200).max(1) as usize;
                        let page: Vec<Value> = entries.into_iter().skip(off).take(lim).collect();
                        JsonRpcResponse::ok(req.id, json!({ "total": total, "entries": page }))
                    }
                    "switches.set" => {
                        let id = req.params["id"].as_u64().unwrap_or(0) as u32;
                        let val = req.params["value"].as_bool().unwrap_or(false);
                        if let Some(s) = switches.iter_mut().find(|x| x.0 == id) {
                            s.2 = val;
                        }
                        JsonRpcResponse::ok(req.id, json!({ "ok": true }))
                    }
                    "variables.list" => {
                        let q = req.params["query"].as_str().unwrap_or("").to_lowercase();
                        let val_filter = if req.params["valueFilter"].is_null() {
                            None
                        } else if let Some(n) = req.params["valueFilter"].as_i64() {
                            Some(n)
                        } else {
                            req.params["valueFilter"].as_str().and_then(|s| s.trim().parse::<i64>().ok())
                        };
                        let ids: Option<Vec<u32>> = req.params["ids"].as_array().map(|arr| {
                            arr.iter().filter_map(|v| v.as_u64().map(|n| n as u32)).collect()
                        });
                        let entries: Vec<Value> = variables
                            .iter()
                            .filter(|(id, name, v)| {
                                if let Some(ref allow) = ids {
                                    if !allow.contains(id) {
                                        return false;
                                    }
                                }
                                if let Some(vf) = val_filter {
                                    if *v != vf {
                                        return false;
                                    }
                                }
                                if !q.is_empty()
                                    && !name.to_lowercase().contains(&q)
                                    && !id.to_string().contains(&q)
                                    && !v.to_string().to_lowercase().contains(&q)
                                {
                                    return false;
                                }
                                true
                            })
                            .map(|(id, name, v)| json!({ "id": id, "name": name, "value": v }))
                            .collect();
                        let total = entries.len();
                        let off = (req.params["offset"].as_u64().unwrap_or(1).max(1) - 1) as usize;
                        let lim = req.params["limit"].as_u64().unwrap_or(200).max(1) as usize;
                        let page: Vec<Value> = entries.into_iter().skip(off).take(lim).collect();
                        JsonRpcResponse::ok(req.id, json!({ "total": total, "entries": page }))
                    }
                    "variables.set" => {
                        let id = req.params["id"].as_u64().unwrap_or(0) as u32;
                        let val = req.params["value"].as_i64().unwrap_or(0);
                        if let Some(v) = variables.iter_mut().find(|x| x.0 == id) {
                            v.2 = val;
                        }
                        JsonRpcResponse::ok(req.id, json!({ "ok": true }))
                    }
                    "selfSwitches.list" => JsonRpcResponse::ok(
                        req.id,
                        json!({ "mapId": 1, "entries": [{ "mapId": 1, "eventId": 4, "key": "A", "value": false }] }),
                    ),
                    "selfSwitches.set" => JsonRpcResponse::ok(req.id, json!({ "ok": true })),
                    "lock.list" => JsonRpcResponse::ok(req.id, json!(locks)),
                    "lock.set" => {
                        if let Ok(rule) = serde_json::from_value::<LockRule>(req.params["rule"].clone()) {
                            locks.retain(|l| l.id != rule.id);
                            locks.push(rule);
                        }
                        JsonRpcResponse::ok(req.id, json!({ "ok": true }))
                    }
                    "lock.remove" => {
                        let id = req.params["id"].as_str().unwrap_or("");
                        locks.retain(|l| l.id != id);
                        JsonRpcResponse::ok(req.id, json!({ "ok": true }))
                    }
                    "battle.setFlags" => {
                        if let Some(g) = req.params["godMode"].as_bool() { god_mode = g; }
                        if let Some(n) = req.params["noEncounter"].as_bool() { no_encounter = n; }
                        JsonRpcResponse::ok(req.id, json!({ "godMode": god_mode, "noEncounter": no_encounter }))
                    }
                    "battle.action" => {
                        let act = req.params["action"].as_str().unwrap_or("");
                        if act == "win" || act == "escape" || act == "lose" {
                            in_battle = false;
                        } else if act == "recoverParty" {
                            actor_hp = 500;
                            actor_mp = 120;
                        }
                        JsonRpcResponse::ok(req.id, json!({ "ok": true, "inBattle": in_battle }))
                    }
                    "battle.enemies.list" => JsonRpcResponse::ok(
                        req.id,
                        json!([{ "index": 0, "enemyId": 1, "name": "スライムキング", "hp": enemy_hp, "maxHp": 450, "mp": 20, "maxMp": 20, "alive": enemy_hp > 0 }]),
                    ),
                    "battle.enemies.patch" => {
                        if let Some(hp) = req.params["hp"].as_i64() { enemy_hp = hp; }
                        JsonRpcResponse::ok(req.id, json!({ "ok": true }))
                    }
                    "wolfDb.listTables" => {
                        let req_kind = req.params["dbKind"].as_str().unwrap_or("all");
                        let all_tables = vec![
                            json!({ "dbKind": "user", "typeIndex": 0, "name": "ステータス", "rowCount": 2, "fieldCount": 3 }),
                            json!({ "dbKind": "changeable", "typeIndex": 0, "name": "主人公データ", "rowCount": 1, "fieldCount": 3 }),
                            json!({ "dbKind": "system", "typeIndex": 0, "name": "システム設定", "rowCount": 1, "fieldCount": 2 }),
                            json!({ "dbKind": "variables", "typeIndex": 0, "name": "通常変数 (V0)", "rowCount": 1, "fieldCount": wolf_common_vars.len() }),
                        ];
                        let filtered: Vec<Value> = if req_kind == "all" || req_kind.is_empty() {
                            all_tables
                        } else {
                            all_tables.into_iter().filter(|t| t["dbKind"].as_str() == Some(req_kind)).collect()
                        };
                        JsonRpcResponse::ok(req.id, json!(filtered))
                    }
                    "wolfDb.queryRows" => {
                        let kind = req.params["dbKind"].as_str().unwrap_or("variables");
                        let rows: Vec<Value> = match kind {
                            "user" => vec![
                                json!({
                                    "rowIndex": 0,
                                    "name": "",
                                    "cells": [
                                        { "fieldIndex": 0, "name": "名前", "kind": "string", "value": "主人公", "maxBytes": 15 },
                                        { "fieldIndex": 1, "name": "最大バトル回数", "kind": "int", "value": 10 },
                                        { "fieldIndex": 2, "name": "持ちポイント", "kind": "int", "value": currency }
                                    ]
                                }),
                                json!({
                                    "rowIndex": 1,
                                    "name": "主人公",
                                    "cells": [
                                        { "fieldIndex": 0, "name": "名前", "kind": "string", "value": "主人公", "maxBytes": 15 },
                                        { "fieldIndex": 1, "name": "最大バトル回数", "kind": "int", "value": 99 },
                                        { "fieldIndex": 2, "name": "持ちポイント", "kind": "int", "value": currency }
                                    ]
                                }),
                            ],
                            "changeable" => vec![json!({
                                "rowIndex": 0,
                                "name": "主人公",
                                "cells": [
                                    { "fieldIndex": 0, "name": "HP", "kind": "int", "value": actor_hp },
                                    { "fieldIndex": 1, "name": "MP", "kind": "int", "value": actor_mp },
                                    { "fieldIndex": 2, "name": "攻撃力", "kind": "int", "value": 55 }
                                ]
                            })],
                            "system" => vec![json!({
                                "rowIndex": 0,
                                "name": "システム",
                                "cells": [
                                    { "fieldIndex": 0, "name": "BGM音量", "kind": "int", "value": 80 },
                                    { "fieldIndex": 1, "name": "SE音量", "kind": "int", "value": 80 }
                                ]
                            })],
                            _ => {
                                let cells: Vec<Value> = wolf_common_vars
                                    .iter()
                                    .enumerate()
                                    .map(|(f, v)| json!({ "fieldIndex": f, "name": format!("V0[{f}]"), "kind": "int", "value": v }))
                                    .collect();
                                vec![json!({ "rowIndex": 0, "name": format!("0 ~ {}", wolf_common_vars.len().saturating_sub(1)), "cells": cells })]
                            }
                        };
                        let total = rows.len();
                        JsonRpcResponse::ok(req.id, json!({ "total": total, "rows": rows }))
                    }
                    "wolfDb.getRow" => {
                        let kind = req.params["dbKind"].as_str().unwrap_or("variables");
                        let row_idx = req.params["rowIndex"].as_u64().unwrap_or(0) as usize;
                        let row = match kind {
                            "user" => json!({
                                "rowIndex": row_idx,
                                "name": if row_idx == 1 { "主人公" } else { "" },
                                "cells": [
                                    { "fieldIndex": 0, "name": "名前", "kind": "string", "value": "主人公", "maxBytes": 15 },
                                    { "fieldIndex": 1, "name": "最大バトル回数", "kind": "int", "value": 99 },
                                    { "fieldIndex": 2, "name": "持ちポイント", "kind": "int", "value": currency }
                                ]
                            }),
                            "changeable" => json!({
                                "rowIndex": row_idx,
                                "name": "主人公",
                                "cells": [
                                    { "fieldIndex": 0, "name": "HP", "kind": "int", "value": actor_hp },
                                    { "fieldIndex": 1, "name": "MP", "kind": "int", "value": actor_mp },
                                    { "fieldIndex": 2, "name": "攻撃力", "kind": "int", "value": 55 }
                                ]
                            }),
                            "system" => json!({
                                "rowIndex": row_idx,
                                "name": "システム",
                                "cells": [
                                    { "fieldIndex": 0, "name": "BGM音量", "kind": "int", "value": 80 },
                                    { "fieldIndex": 1, "name": "SE音量", "kind": "int", "value": 80 }
                                ]
                            }),
                            _ => {
                                let cells: Vec<Value> = wolf_common_vars
                                    .iter()
                                    .enumerate()
                                    .map(|(f, v)| json!({ "fieldIndex": f, "name": format!("V0[{f}]"), "kind": "int", "value": v }))
                                    .collect();
                                json!({ "rowIndex": row_idx, "name": format!("0 ~ {}", wolf_common_vars.len().saturating_sub(1)), "cells": cells })
                            }
                        };
                        JsonRpcResponse::ok(req.id, row)
                    }
                    "wolfDb.setCell" => {
                        let kind = req.params["dbKind"].as_str().unwrap_or("variables");
                        let field_idx = req.params["fieldIndex"].as_u64().unwrap_or(0) as usize;
                        let data_idx = req.params["dataIndex"].as_u64().unwrap_or(0) as usize;
                        let idx = if kind == "variables" { data_idx * 100 + field_idx } else { field_idx };
                        if kind == "variables" {
                            if let Some(cell) = wolf_common_vars.get_mut(idx) {
                                *cell = req.params["value"].as_i64().unwrap_or(*cell);
                                JsonRpcResponse::ok(req.id, json!({ "ok": true }))
                            } else {
                                JsonRpcResponse::err(req.id, ERR_INVALID_TARGET_ID, "index out of range", None)
                            }
                        } else {
                            JsonRpcResponse::ok(req.id, json!({ "ok": true }))
                        }
                    }
                    "wolfDb.search" => {
                        let vf = req.params["valueFilter"].as_i64();
                        let q = req.params["query"].as_str().unwrap_or("").to_lowercase();
                        let mut hits = Vec::new();
                        for (i, v) in wolf_common_vars.iter().enumerate() {
                            if let Some(target) = vf {
                                if *v != target { continue; }
                            } else if !q.is_empty() && !format!("v0[{i}]").contains(&q) && !v.to_string().contains(&q) {
                                continue;
                            }
                            hits.push(json!({
                                "dbKind": "variables",
                                "typeIndex": 0,
                                "typeName": "通常変数 (V0)",
                                "dataIndex": i / 100,
                                "dataName": format!("0 ~ {}", wolf_common_vars.len().saturating_sub(1)),
                                "fieldIndex": i % 100,
                                "fieldName": format!("V0[{i}]"),
                                "kind": "int",
                                "value": v
                            }));
                        }
                        let total = hits.len();
                        JsonRpcResponse::ok(req.id, json!({ "total": total, "hits": hits }))
                    }
                    other => JsonRpcResponse::err(req.id, ERR_METHOD_NOT_FOUND, format!("unknown method: {other}"), None),
                };
                if inbound_tx.send(serde_json::to_vec(&resp).unwrap()).await.is_err() {
                    break;
                }
            }
        });

        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            while let Ok(ev) = events.recv().await {
                if let SessionEvent::Ready { session_id, .. } = ev {
                    if session_id == sid {
                        break;
                    }
                }
            }
        })
        .await;

        sid
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelftestReport {
    pub ok: bool,
    pub pipe_name: String,
    pub boot_config_verified: bool,
    pub engine_id: EngineId,
    pub capabilities: Vec<String>,
    pub rtt_ms: f64,
}

/// Runs a full in-process Milestone 0 Named Pipe + Shared-Memory BootConfig selftest.
pub async fn run_ipc_selftest() -> Result<SelftestReport, CoreError> {
    let pid = std::process::id();
    let pipe_name = generate_pipe_name(pid);
    let auth_nonce = generate_auth_nonce();

    let boot_cfg = BootConfig {
        pipe_name: pipe_name.clone(),
        ws_url: None,
        auth_nonce: auth_nonce.clone(),
        engine_id: EngineId::RmMvmz,
        game_dir: None,
        runtime_dir: None,
        cdp_port: None,
        save_redirect_dir: None,
        jp_locale: false,
    };

    let _shm = BootConfigMapping::create(pid, &boot_cfg)?;
    let server = NamedPipeServer::bind(&pipe_name)?;
    let manager = Arc::new(SessionManager::new());
    let mut events = manager.subscribe();

    let accept_mgr = Arc::clone(&manager);
    let accept_task = tokio::spawn(async move {
        let stream = server.accept().await?;
        Ok::<String, CoreError>(accept_mgr.register_stream(stream).await)
    });

    let read_raw = read_boot_config(pid)?;
    let parsed_cfg: BootConfig = serde_json::from_str(&read_raw)?;
    let boot_config_verified = parsed_cfg == boot_cfg;

    let pipe_clone = parsed_cfg.pipe_name.clone();
    let started_at = Instant::now();

    let runtime_slot: Arc<std::sync::Mutex<Option<HookRuntime>>> =
        Arc::new(std::sync::Mutex::new(None));
    let rt_ref = Arc::clone(&runtime_slot);

    let connect_handle = tokio::task::spawn_blocking(move || -> Result<(), CoreError> {
        let rt_for_cb = Arc::clone(&rt_ref);
        let rt = HookRuntime::connect(
            &pipe_clone,
            Arc::new(move |req| {
                if req.method == "session.ping" {
                    if let Ok(guard) = rt_for_cb.lock() {
                        if let Some(ref runtime) = *guard {
                            let _ = runtime.reply_ok(
                                req.id,
                                json!({
                                    "uptimeMs": started_at.elapsed().as_millis() as u64,
                                    "inBattle": false
                                }),
                            );
                        }
                    }
                }
            }),
        )?;

        rt.notify(
            "session.ready",
            json!({
                "engineId": "rm-mvmz",
                "engineVersion": "selftest-1.0",
                "gameTitle": "Gemikami Atelier IPC Selftest",
                "capabilities": [
                    capability::CURRENCY,
                    capability::LOCKS,
                    capability::SWITCHES,
                    capability::VARIABLES
                ]
            }),
        )?;

        *rt_ref.lock().unwrap() = Some(rt);
        Ok(())
    });

    connect_handle
        .await
        .map_err(|e| CoreError::InvalidConfig(e.to_string()))??;

    let session_id = accept_task
        .await
        .map_err(|e| CoreError::InvalidConfig(e.to_string()))??;

    let ready_params = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match events.recv().await {
                Ok(SessionEvent::Ready {
                    session_id: sid,
                    params,
                }) if sid == session_id => return Ok(params),
                Ok(_) => continue,
                Err(e) => return Err(CoreError::InvalidConfig(e.to_string())),
            }
        }
    })
    .await
    .map_err(|_| CoreError::Timeout("session.ready".into()))??;

    let ping_start = Instant::now();
    let _ping = manager.ping(&session_id).await?;
    let rtt_ms = ping_start.elapsed().as_secs_f64() * 1000.0;

    if let Some(mut rt) = runtime_slot.lock().unwrap().take() {
        rt.shutdown();
    }

    Ok(SelftestReport {
        ok: boot_config_verified,
        pipe_name,
        boot_config_verified,
        engine_id: ready_params.engine_id,
        capabilities: ready_params.capabilities,
        rtt_ms,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn auto_disconnect_on_channel_drop_emits_closed_once() {
        let mgr = SessionManager::new();
        let mut events = mgr.subscribe();

        let (outbound_tx, _outbound_rx) = mpsc::channel::<Vec<u8>>(8);
        let (inbound_tx, inbound_rx) = mpsc::channel::<Vec<u8>>(8);
        let sid = mgr.register_channels("named-pipe", outbound_tx, inbound_rx).await;
        assert_eq!(mgr.list_sessions().await.len(), 1);

        // Simulate game exit closing the pipe/socket
        drop(inbound_tx);

        let ev = tokio::time::timeout(Duration::from_secs(2), events.recv())
            .await
            .expect("Closed event expected")
            .expect("broadcast open");
        match ev {
            SessionEvent::Closed { session_id, .. } => assert_eq!(session_id, sid),
            other => panic!("unexpected event: {other:?}"),
        }
        assert!(mgr.list_sessions().await.is_empty());
        assert!(!mgr.disconnect_session(&sid).await);
    }

    #[tokio::test]
    async fn manual_disconnect_does_not_emit_duplicate_closed_event() {
        let mgr = SessionManager::new();
        let mut events = mgr.subscribe();

        let (outbound_tx, _outbound_rx) = mpsc::channel::<Vec<u8>>(8);
        let (inbound_tx, inbound_rx) = mpsc::channel::<Vec<u8>>(8);
        let sid = mgr.register_channels("named-pipe", outbound_tx, inbound_rx).await;

        assert!(mgr.disconnect_session(&sid).await);
        let ev = tokio::time::timeout(Duration::from_secs(2), events.recv())
            .await
            .expect("Closed event expected")
            .expect("broadcast open");
        match ev {
            SessionEvent::Closed { session_id, .. } => assert_eq!(session_id, sid),
            other => panic!("unexpected event: {other:?}"),
        }

        // Subsequent transport EOF must not emit a duplicate Closed event
        drop(inbound_tx);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(events.try_recv().is_err());
    }

    #[tokio::test]
    async fn disconnect_stream_closes_transport_immediately() {
        use tokio::io::AsyncReadExt;
        let mgr = SessionManager::new();
        let (server_side, mut peer_side) = tokio::io::duplex(1024);
        let sid = mgr.register_stream(server_side).await;
        assert_eq!(mgr.list_sessions().await.len(), 1);
        assert!(mgr.disconnect_session(&sid).await);

        let mut buf = [0u8; 16];
        let n = tokio::time::timeout(Duration::from_millis(500), peer_side.read(&mut buf))
            .await
            .expect("peer read should observe EOF immediately")
            .expect("read ok");
        assert_eq!(n, 0);
    }

    #[tokio::test]
    async fn oversized_frame_closes_session_with_reason() {
        use tokio::io::AsyncWriteExt;
        let mgr = SessionManager::new();
        let mut events = mgr.subscribe();
        let (server_side, mut peer_side) = tokio::io::duplex(1024);
        let sid = mgr.register_stream(server_side).await;

        let too_big = ((okm_protocol::MAX_FRAME_SIZE + 1) as u32).to_le_bytes();
        peer_side.write_all(&too_big).await.expect("write header");
        peer_side.flush().await.expect("flush header");

        let ev = tokio::time::timeout(Duration::from_secs(2), events.recv())
            .await
            .expect("Closed event expected")
            .expect("broadcast open");
        match ev {
            SessionEvent::Closed { session_id, reason } => {
                assert_eq!(session_id, sid);
                let msg = reason.expect("reason should be present");
                assert!(
                    msg.contains("exceeds max size"),
                    "unexpected close reason: {msg}"
                );
            }
            other => panic!("unexpected event: {other:?}"),
        }
    }

    #[tokio::test]
    async fn call_times_out_when_outbound_channel_is_full() {
        let mgr = SessionManager::new();
        let (outbound_tx, _outbound_rx) = mpsc::channel::<Vec<u8>>(1);
        let (_inbound_tx, inbound_rx) = mpsc::channel::<Vec<u8>>(4);
        outbound_tx.send(b"prefill".to_vec()).await.unwrap();

        let sid = mgr
            .register_channels("full-out", outbound_tx, inbound_rx)
            .await;

        let start = Instant::now();
        let res = mgr
            .call(&sid, "session.ping", json!({}), Duration::from_millis(80))
            .await;
        assert!(matches!(res, Err(CoreError::Timeout(_))), "got {res:?}");
        assert!(start.elapsed() < Duration::from_millis(500));
    }
}
