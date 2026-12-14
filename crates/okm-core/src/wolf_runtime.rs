use crate::CoreError;
use std::fs;
use std::path::{Path, PathBuf};

pub const ISOLATED_SAVE_DIR_NAME: &str = "Save_Gemikami";

pub fn prepare_isolated_save_dir(game_dir: &Path) -> Result<PathBuf, CoreError> {
    let save_dir = game_dir.join(ISOLATED_SAVE_DIR_NAME);
    fs::create_dir_all(&save_dir)?;

    let orig_save = game_dir.join("Save");
    if orig_save.is_dir() {
        for entry in fs::read_dir(&orig_save)? {
            let entry = entry?;
            let src_path = entry.path();
            if src_path.is_file() {
                let dst_path = save_dir.join(entry.file_name());
                if !dst_path.exists() {
                    fs::copy(&src_path, &dst_path)?;
                }
            }
        }
    }

    Ok(save_dir)
}
