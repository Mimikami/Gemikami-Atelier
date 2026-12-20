use crate::storage::{default_data_dir, sanitize_game_id};
use crate::CoreError;
use std::fs;
use std::path::{Path, PathBuf};
use super::models::*;

pub fn translations_dir() -> PathBuf {
    default_data_dir().join("translations")
}

pub fn project_path_in(base_dir: &Path, project_id: &str) -> PathBuf {
    base_dir
        .join("translations")
        .join(format!("{}.json", sanitize_game_id(project_id)))
}

pub fn project_path(project_id: &str) -> PathBuf {
    project_path_in(&default_data_dir(), project_id)
}

pub fn load_or_create_project_in(
    base_dir: &Path,
    project_id: &str,
    title: &str,
) -> Result<TranslationProject, CoreError> {
    let path = project_path_in(base_dir, project_id);
    if path.is_file() {
        let raw = fs::read_to_string(&path)?;
        let mut proj: TranslationProject = serde_json::from_str(&raw)?;
        if !title.trim().is_empty() && proj.title.trim().is_empty() {
            proj.title = title.trim().to_string();
        }
        return Ok(proj);
    }
    Ok(TranslationProject::new(project_id, title))
}

pub fn load_or_create_project(
    project_id: &str,
    title: &str,
) -> Result<TranslationProject, CoreError> {
    load_or_create_project_in(&default_data_dir(), project_id, title)
}

pub fn save_project_atomic_in(
    base_dir: &Path,
    project: &TranslationProject,
) -> Result<PathBuf, CoreError> {
    let path = project_path_in(base_dir, &project.project_id);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(project)?;
    fs::write(&tmp, bytes)?;
    let backoffs = [10u64, 30u64];
    for attempt in 0..=backoffs.len() {
        match fs::rename(&tmp, &path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && attempt < backoffs.len() => {
                std::thread::sleep(std::time::Duration::from_millis(backoffs[attempt]));
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(path)
}

pub fn save_project_atomic(project: &TranslationProject) -> Result<PathBuf, CoreError> {
    save_project_atomic_in(&default_data_dir(), project)
}

pub fn list_projects_in(base_dir: &Path) -> Result<Vec<TranslationProjectSummary>, CoreError> {
    let dir = base_dir.join("translations");
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let p = entry.path();
        if p.is_file() && p.extension().and_then(|s| s.to_str()) == Some("json") {
            if let Ok(raw) = fs::read_to_string(&p) {
                if let Ok(proj) = serde_json::from_str::<TranslationProject>(&raw) {
                    out.push(proj.summary());
                }
            }
        }
    }
    out.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(out)
}

pub fn list_projects() -> Result<Vec<TranslationProjectSummary>, CoreError> {
    list_projects_in(&default_data_dir())
}

pub fn delete_project_in(base_dir: &Path, project_id: &str) -> Result<bool, CoreError> {
    let path = project_path_in(base_dir, project_id);
    if path.is_file() {
        fs::remove_file(&path)?;
        Ok(true)
    } else {
        Ok(false)
    }
}

pub fn delete_project(project_id: &str) -> Result<bool, CoreError> {
    delete_project_in(&default_data_dir(), project_id)
}