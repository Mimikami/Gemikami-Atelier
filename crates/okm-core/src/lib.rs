pub mod ai_client;
pub mod ai_providers;
pub mod boot_config;
pub mod cdp;
pub mod covers;
pub mod detector;
pub mod dpapi;
pub mod extractors;
pub mod glossary;
pub mod http_client;
pub mod lan_webui;
pub mod library;
pub mod locale;
pub mod logging;
pub mod pe;
pub mod session;
pub mod storage;
pub mod translation;
pub mod transport;
pub mod unpacker;
pub mod updater;
pub mod wolf_runtime;
pub mod wolf_signatures;
pub mod ws_bridge;

use okm_hook_runtime::RuntimeError;
use okm_protocol::FramingError;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("framing error: {0}")]
    Framing(#[from] FramingError),
    #[error("hook runtime error: {0}")]
    Runtime(#[from] RuntimeError),
    #[error("invalid config: {0}")]
    InvalidConfig(String),
    #[error("{0}")]
    AiFatal(String),
    #[error("session not found: {0}")]
    SessionNotFound(String),
    #[error("session closed: {0}")]
    SessionClosed(String),
    #[error("rpc call timed out: {0}")]
    Timeout(String),
    #[error("rpc error {code}: {message}")]
    Rpc { code: i32, message: String },
}
