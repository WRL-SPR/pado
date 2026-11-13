//! Engine 3, the memory store, for the page. The store and its MCP server are pado_core::memory.
use std::path::PathBuf;
use tauri::AppHandle;

use crate::host::TauriHost;
pub use pado_core::memory::{Note, server_main, site_titles};
use pado_core::memory::{delete, list, save};

pub fn dir(app: &AppHandle) -> Result<PathBuf, String> {
    pado_core::memory::dir(&TauriHost(app.clone()))
}

#[tauri::command]
pub fn memory_list(app: AppHandle) -> Result<Vec<Note>, String> {
    Ok(list(&dir(&app)?))
}

#[tauri::command]
pub fn memory_save(app: AppHandle, note: Note) -> Result<Note, String> {
    save(&dir(&app)?, Note { source: "user".into(), ..note })
}

#[tauri::command]
pub fn memory_delete(app: AppHandle, id: String) -> Result<(), String> {
    delete(&dir(&app)?, &id)
}
