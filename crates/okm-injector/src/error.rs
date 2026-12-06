use thiserror::Error;

#[derive(Debug, Error)]
pub enum InjectorError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("core error: {0}")]
    Core(#[from] okm_core::CoreError),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("executable not found (Win32 error 2): {0}")]
    FileNotFound(String),
    #[error("path not found (Win32 error 3): {0}")]
    PathNotFound(String),
    #[error("access denied (Win32 error 5): {0}")]
    AccessDenied(String),
    #[error("not a valid Windows executable (Win32 error 193): {0}")]
    InvalidExecutable(String),
    #[error("architecture mismatch (Win32 error 216): {0}")]
    ArchMismatch(String),
    #[error("target requires administrator elevation (Win32 error 740): {0}")]
    ElevationRequired(String),
    #[error("foreign DLL conflict in game directory ({filename}): {path}")]
    ForeignDllConflict { filename: String, path: String },
    #[error("waiting for external process timed out")]
    WaitTimeout,
    #[error("remote LoadLibraryW failed in target process")]
    RemoteLoadFailed,
    #[error("operation cancelled")]
    Cancelled,
    #[error("win32 error {0}: {1}")]
    Win32(u32, String),
}

impl InjectorError {
    pub fn from_win32(code: u32, context: impl Into<String>) -> Self {
        let ctx = context.into();
        match code {
            2 => Self::FileNotFound(ctx),
            3 => Self::PathNotFound(ctx),
            5 => Self::AccessDenied(ctx),
            193 => Self::InvalidExecutable(ctx),
            216 => Self::ArchMismatch(ctx),
            740 => Self::ElevationRequired(ctx),
            other => Self::Win32(other, ctx),
        }
    }
}
