//! Thin compatibility commands; the native and Tauri shells use the same board store.
use crate::{fs::Workspaces, host::TauriHost};
pub use pado_core::board::{Board, Flow};
use tauri::{AppHandle, State};

#[tauri::command]
pub fn board_load(
    app: AppHandle,
    state: State<Workspaces>,
    root: String,
) -> Result<pado_core::board::Loaded, String> {
    pado_core::board::board_load(&TauriHost(app), &state, root)
}
#[tauri::command]
pub fn board_save(
    app: AppHandle,
    state: State<Workspaces>,
    root: String,
    board: Board,
) -> Result<(), String> {
    pado_core::board::board_save(&TauriHost(app), &state, root, board)
}
#[tauri::command]
pub fn board_progress(
    app: AppHandle,
    state: State<Workspaces>,
    root: String,
    line: String,
) -> Result<Vec<String>, String> {
    pado_core::board::board_progress(&TauriHost(app), &state, root, line)
}
#[tauri::command]
pub async fn board_flow_set(
    app: AppHandle,
    state: State<'_, Workspaces>,
    root: String,
    flow: Flow,
) -> Result<Option<Flow>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        pado_core::board::board_flow_set(&TauriHost(app), &state, root, flow)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn board_commits(
    app: AppHandle,
    state: State<'_, Workspaces>,
    cwd: String,
) -> Result<Vec<String>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        pado_core::board::board_commits(&TauriHost(app), &state, cwd)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn board_commit(
    app: AppHandle,
    state: State<'_, Workspaces>,
    cwd: String,
    files: Vec<String>,
    message: String,
) -> Result<String, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        pado_core::board::board_commit(&TauriHost(app), &state, cwd, files, message)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn board_without_items(board: Board, ids: Vec<String>) -> Result<Board, String> {
    pado_core::board::without_items(board, &ids, false)
}
