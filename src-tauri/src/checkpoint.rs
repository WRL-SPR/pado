//! Snapshots of the open folder, for the page. The snapshots themselves are pado_core::checkpoint;
//! here each request is checked against the open folders and run off the UI thread.
use tauri::AppHandle;

use crate::fs::{Workspaces, check_place};
use crate::host::TauriHost;
pub use pado_core::checkpoint::{FileChange, Restored};
pub use pado_core::folders::folder_dir;

/// Runs one blocking snapshot call for `root`, after checking that Pado may act there.
async fn run<T: Send + 'static>(
    app: AppHandle,
    state: tauri::State<'_, Workspaces>,
    root: String,
    work: impl FnOnce(&TauriHost, &str) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    check_place(&app, &state, &root)?;
    tauri::async_runtime::spawn_blocking(move || work(&TauriHost(app), &root)).await.map_err(|e| e.to_string())?
}

/// Records the folder as it is now and returns the snapshot id.
#[tauri::command]
pub async fn checkpoint_take(app: AppHandle, state: tauri::State<'_, Workspaces>, root: String) -> Result<String, String> {
    run(app, state, root, |host, root| pado_core::checkpoint::take(host, root)).await
}

/// Files that differ between the snapshot `from` and the folder as it is now.
#[tauri::command]
pub async fn checkpoint_diff(app: AppHandle, state: tauri::State<'_, Workspaces>, root: String, from: String) -> Result<Vec<FileChange>, String> {
    run(app, state, root, move |host, root| pado_core::checkpoint::diff(host, root, &from)).await
}

/// A file's text in a snapshot; None when it is not UTF-8 text.
#[tauri::command]
pub async fn checkpoint_read(app: AppHandle, state: tauri::State<'_, Workspaces>, root: String, tree: String, path: String) -> Result<Option<String>, String> {
    run(app, state, root, move |host, root| pado_core::checkpoint::read(host, root, &tree, &path)).await
}

/// Puts the folder back to the snapshot `tree`.
#[tauri::command]
pub async fn checkpoint_restore(app: AppHandle, state: tauri::State<'_, Workspaces>, root: String, tree: String) -> Result<Restored, String> {
    run(app, state, root, move |host, root| pado_core::checkpoint::restore(host, root, &tree)).await
}
