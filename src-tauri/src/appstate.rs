//! What the app remembers between runs; the store itself is pado_core::appstate.
use serde_json::{Map, Value};
use tauri::AppHandle;

use crate::host::TauriHost;

#[tauri::command]
pub fn state_load(app: AppHandle) -> Map<String, Value> {
    pado_core::appstate::load(&TauriHost(app))
}

/// Sets one key; null removes it.
#[tauri::command]
pub fn state_set(app: AppHandle, key: String, value: Value) -> Result<(), String> {
    pado_core::appstate::set(&TauriHost(app), key, value)
}
