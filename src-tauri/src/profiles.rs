//! Session profiles for the page (docs/multi-session-plan.md, step 1). The profiles, their checks
//! and the native confirmation of changed variables are pado_core::profiles.
use tauri::AppHandle;

use crate::host::TauriHost;
pub use pado_core::profiles::Profile;

/// The variables a profile gives its agent: plain values, and secrets read just now.
pub fn env_of(app: &AppHandle, id: &str) -> Result<Vec<(String, String)>, String> {
    pado_core::profiles::env_of(&TauriHost(app.clone()), id)
}

#[tauri::command]
pub fn profiles_get(app: AppHandle) -> Vec<Profile> {
    pado_core::profiles::load(&TauriHost(app))
}

/// Adds or replaces a profile; None when the user declines the variables in the dialog.
#[tauri::command]
pub async fn profiles_save(app: AppHandle, profile: Profile) -> Result<Option<Vec<Profile>>, String> {
    // The dialog waits for the user, so off the UI thread.
    tauri::async_runtime::spawn_blocking(move || pado_core::profiles::save(&TauriHost(app), profile)).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn profiles_remove(app: AppHandle, id: String) -> Result<Vec<Profile>, String> {
    pado_core::profiles::remove(&TauriHost(app), &id)
}

#[tauri::command]
pub async fn profiles_prepare(app: AppHandle, id: String) -> Result<pado_core::profiles::Prepared, String> {
    tauri::async_runtime::spawn_blocking(move || pado_core::profiles::prepare(&TauriHost(app), &id)).await.map_err(|e| e.to_string())?
}
#[tauri::command]
pub fn profiles_role_preamble(name: String, md: String) -> Result<String, String> {
    pado_core::profiles::role_preamble(&name, &md)
}
