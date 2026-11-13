//! Saved tasks for the page; the store is pado_core::taskstore.
use tauri::AppHandle;

use crate::host::TauriHost;

#[tauri::command]
pub fn tasks_load(app: AppHandle, root: String) -> Result<Vec<String>, String> {
    pado_core::taskstore::load(&TauriHost(app), &root)
}

#[tauri::command]
pub fn tasks_save(app: AppHandle, root: String, id: String, data: String) -> Result<(), String> {
    pado_core::taskstore::save(&TauriHost(app), &root, &id, &data)
}

#[tauri::command]
pub fn tasks_delete(app: AppHandle, root: String, id: String) -> Result<(), String> {
    pado_core::taskstore::delete(&TauriHost(app), &root, &id)
}
