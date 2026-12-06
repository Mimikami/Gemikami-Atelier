use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const JSONRPC_VERSION: &str = "2.0";

pub const ERR_PARSE_ERROR: i32 = -32700;
pub const ERR_INVALID_REQUEST: i32 = -32600;
pub const ERR_METHOD_NOT_FOUND: i32 = -32601;
pub const ERR_INVALID_PARAMS: i32 = -32602;
pub const ERR_INTERNAL_ERROR: i32 = -32603;

pub const ERR_ENGINE_NOT_READY: i32 = -32001;
pub const ERR_UNSUPPORTED_CAPABILITY: i32 = -32002;
pub const ERR_NOT_IN_BATTLE: i32 = -32003;
pub const ERR_INVALID_TARGET_ID: i32 = -32004;
pub const ERR_MAIN_THREAD_TIMEOUT: i32 = -32005;
pub const ERR_SIGNATURE_NOT_FOUND: i32 = -32006;
pub const ERR_CONFLICT_DETECTED: i32 = -32007;
pub const ERR_AUTH_FAILED: i32 = -32008;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct JsonRpcRequest {
    pub jsonrpc: String,
    pub id: i64,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl JsonRpcRequest {
    pub fn new(id: i64, method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            id,
            method: method.into(),
            params,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct JsonRpcError {
    pub code: i32,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct JsonRpcResponse {
    pub jsonrpc: String,
    pub id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<JsonRpcError>,
}

impl JsonRpcResponse {
    pub fn ok(id: i64, result: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn err(id: i64, code: i32, message: impl Into<String>, data: Option<Value>) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            id,
            result: None,
            error: Some(JsonRpcError {
                code,
                message: message.into(),
                data,
            }),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct JsonRpcNotification {
    pub jsonrpc: String,
    pub method: String,
    #[serde(default)]
    pub params: Value,
}

impl JsonRpcNotification {
    pub fn new(method: impl Into<String>, params: Value) -> Self {
        Self {
            jsonrpc: JSONRPC_VERSION.to_string(),
            method: method.into(),
            params,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum RpcMessage {
    Request(JsonRpcRequest),
    Response(JsonRpcResponse),
    Notification(JsonRpcNotification),
}

impl RpcMessage {
    pub fn from_json_str(raw: &str) -> Result<Self, serde_json::Error> {
        let val: Value = serde_json::from_str(raw)?;
        let has_id = val.get("id").is_some_and(|v| !v.is_null());
        let has_method = val.get("method").is_some_and(|v| v.is_string());

        match (has_id, has_method) {
            (true, true) => Ok(Self::Request(serde_json::from_value(val)?)),
            (true, false) => Ok(Self::Response(serde_json::from_value(val)?)),
            (false, true) => Ok(Self::Notification(serde_json::from_value(val)?)),
            (false, false) => Err(serde::de::Error::custom(
                "invalid JSON-RPC 2.0 message: missing both id and method",
            )),
        }
    }

    pub fn to_json_bytes(&self) -> Result<Vec<u8>, serde_json::Error> {
        match self {
            Self::Request(r) => serde_json::to_vec(r),
            Self::Response(r) => serde_json::to_vec(r),
            Self::Notification(n) => serde_json::to_vec(n),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rpc_message_roundtrip() {
        let req = RpcMessage::Request(JsonRpcRequest::new(1, "session.ping", json!({})));
        let raw = String::from_utf8(req.to_json_bytes().unwrap()).unwrap();
        assert_eq!(RpcMessage::from_json_str(&raw).unwrap(), req);

        let resp = RpcMessage::Response(JsonRpcResponse::ok(1, json!({"uptimeMs": 42})));
        let raw = String::from_utf8(resp.to_json_bytes().unwrap()).unwrap();
        assert_eq!(RpcMessage::from_json_str(&raw).unwrap(), resp);

        let notif = RpcMessage::Notification(JsonRpcNotification::new(
            "session.ready",
            json!({"engineId": "rm-mvmz"}),
        ));
        let raw = String::from_utf8(notif.to_json_bytes().unwrap()).unwrap();
        assert_eq!(RpcMessage::from_json_str(&raw).unwrap(), notif);
    }

    #[test]
    fn rpc_message_rejects_empty_object() {
        assert!(RpcMessage::from_json_str("{}").is_err());
    }
}
