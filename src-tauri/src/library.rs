//! Engine 4, the procedure library: the page's commands. The library itself (versions, exports,
//! packs, limits) is in pado-core (`library`), shared with the native app.
use pado_core::library as core;
pub use pado_core::library::{Content, Procedure};
use std::path::PathBuf;
use tauri::AppHandle;

pub fn dir(app: &AppHandle) -> Result<PathBuf, String> {
    core::dir(&crate::host::TauriHost(app.clone()))
}

#[tauri::command]
pub fn library_list(app: AppHandle) -> Result<Vec<Procedure>, String> {
    core::list(&dir(&app)?, &core::skill_roots()?)
}

#[tauri::command]
pub fn library_read(app: AppHandle, name: String, version: Option<u32>) -> Result<Content, String> {
    core::read(&dir(&app)?, &name, version)
}

#[tauri::command]
pub fn library_versions(app: AppHandle, name: String) -> Result<Vec<u32>, String> {
    core::versions(&dir(&app)?, &name)
}

/// Saves a procedure (the page has run the skill check and shown it); returns how many earlier
/// versions are kept. An exported procedure is exported again, unless its copy was edited outside.
#[tauri::command]
pub fn library_save(app: AppHandle, name: String, skill_md: String, flow_js: Option<String>) -> Result<usize, String> {
    core::save(&dir(&app)?, &core::skill_roots()?, &name, &skill_md, flow_js.as_deref())
}

/// Brings back an earlier version, as a new version (nothing is lost).
#[tauri::command]
pub fn library_rollback(app: AppHandle, name: String, version: u32) -> Result<usize, String> {
    core::rollback(&dir(&app)?, &core::skill_roots()?, &name, version)
}

/// Copies a procedure into every agent's skill folder, or takes Pado's copies back out. "changed"
/// when a copy was edited there since; `force` then overwrites it.
#[tauri::command]
pub fn library_export(app: AppHandle, name: String, on: bool, force: bool) -> Result<(), String> {
    core::export(&dir(&app)?, &core::skill_roots()?, &name, on, force)
}

/// Deletes a procedure and Pado's copies of it (versions included).
#[tauri::command]
pub fn library_delete(app: AppHandle, name: String) -> Result<(), String> {
    core::delete(&dir(&app)?, &core::skill_roots()?, &name)
}

/// Exports chosen procedures as a marketplace pack folder; returns where it is.
#[tauri::command]
pub fn library_pack(app: AppHandle, names: Vec<String>, pack: String, description: String) -> Result<String, String> {
    let dest = core::packs_dir()?.join(&pack);
    core::pack_into(&dir(&app)?, &names, &pack, description.trim(), &dest)?;
    Ok(dest.to_string_lossy().into_owned())
}

/// Shows an exported pack in Explorer (packs only).
#[tauri::command]
pub fn library_reveal_pack(app: AppHandle, pack: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    if !core::valid_name(&pack) {
        return Err("잘못된 팩 이름이에요".into());
    }
    let dest = core::packs_dir()?.join(&pack).join("README.md");
    app.opener().reveal_item_in_dir(dest).map_err(|e| e.to_string())
}
