pub mod c_api;
pub mod pipe_client;
pub mod shm;

use okm_protocol::FramingError;
use thiserror::Error;

pub use pipe_client::{HookRuntime, RequestHandler};
pub use shm::{boot_config_mapping_name, read_boot_config, read_boot_config_retry};

#[derive(Debug, Error)]
pub enum RuntimeError {
    #[error("win32 error: {0}")]
    Win32(#[from] std::io::Error),
    #[error("framing error: {0}")]
    Framing(#[from] FramingError),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid boot config: {0}")]
    InvalidBootConfig(String),
    #[error("named pipe connection timed out")]
    ConnectTimeout,
    #[error("runtime connection closed")]
    Closed,
}
