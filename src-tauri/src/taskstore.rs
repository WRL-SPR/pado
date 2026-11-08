//! Saved tasks, one JSON file per task under the app's data folder, grouped by open folder, so a
//! task's conversation, changes and worktree survive closing the app.
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

use crate::checkpoint::folder_dir;

fn dir(app: &AppHandle, root: &str) -> Result<PathBuf, String> {
    let base = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    Ok(folder_dir(&base.join("tasks"), root))
}

fn file(app: &AppHandle, root: &str, id: &str) -> Result<PathBuf, String> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(format!("잘못된 작업 id: {id}"));
    }
    Ok(dir(app, root)?.join(format!("{id}.json")))
}

#[tauri::command]
pub fn tasks_load(app: AppHandle, root: String) -> Result<Vec<String>, String> {
    let Ok(entries) = std::fs::read_dir(dir(&app, &root)?) else { return Ok(vec![]) };
    Ok(entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .collect())
}

/// Writes through a temporary file so a crash mid-write never leaves half a task.
#[tauri::command]
pub fn tasks_save(app: AppHandle, root: String, id: String, data: String) -> Result<(), String> {
    let path = file(&app, &root, &id)?;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn tasks_delete(app: AppHandle, root: String, id: String) -> Result<(), String> {
    let path = file(&app, &root, &id)?;
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}
