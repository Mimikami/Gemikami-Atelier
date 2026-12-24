pub mod carve;
pub mod crypto;
pub mod detect;
pub mod dictionary;
pub mod enc;
pub mod engines;
pub mod pipeline;
pub mod volumes;
pub mod zip_fast;

#[cfg(test)]
mod tests;

pub use detect::{
    analyze_file, analyze_file_with_allowed_volumes, AnalysisReport, ArchiveEntryPreview,
    PrepStep, XrayZone,
};
pub use dictionary::{
    default_unpack_history_path, default_unpack_passwords_path,
    default_unpack_resume_sessions_path, default_unpack_settings_path, ConflictPolicy,
    FolderNamingMode, PasswordImportReport, UnpackHistoryEntry, UnpackHistoryStore,
    UnpackPasswordEntry, UnpackPasswordStore, UnpackSettings,
};
pub use engines::{resolve_engines, EngineInfo, EngineKind};
pub use pipeline::{
    extract_batch, extract_batch_readonly, extract_batch_readonly_with_sessions,
    extract_universal, scan_games_in_dir, BatchExtractResult, DetectedGameCandidate,
    ExtractRequest, ResumeSession, ResumeSessionStore, SingleExtractResult, UnpackProgressEvent,
};
pub use volumes::{
    aggregate_input_paths, discover_volumes, discover_volumes_in_set, VolumeFamily, VolumeInfo,
};
