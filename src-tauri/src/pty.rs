//! Terminals for the page; the terminals themselves are pado_core::pty.
use std::sync::Arc;
use tauri::{AppHandle, State};

use crate::host::TauriHost;
pub use pado_core::pty::PtyState;

/// Starts a shell in a pseudo terminal; with `command`, the shell runs it and stays open.
#[tauri::command]
pub fn pty_spawn(
    app: AppHandle,
    state: State<PtyState>,
    id: String,
    cwd: Option<String>,
    command: Option<String>,
    cols: u16,
    rows: u16,
    space: Option<String>,
) -> Result<(), String> {
    // A task's terminal opens in the task's folder and closes with the task.
    let cwd = match &space {
        Some(s) => Some(crate::space::join(&app, s, &id, true)?),
        None => cwd,
    };
    pado_core::pty::spawn(Arc::new(TauriHost(app)), &state, id, cwd, command, cols, rows)
}

#[tauri::command]
pub fn pty_write(state: State<PtyState>, id: String, data: String) -> Result<(), String> {
    pado_core::pty::write(&state, &id, &data)
}

#[tauri::command]
pub fn pty_resize(state: State<PtyState>, id: String, cols: u16, rows: u16) -> Result<(), String> {
    pado_core::pty::resize(&state, &id, cols, rows)
}

#[tauri::command]
pub fn pty_kill(state: State<PtyState>, id: String) -> Result<(), String> {
    kill(&state, &id);
    Ok(())
}

/// Ends the shell and whatever it started.
pub fn kill(state: &PtyState, id: &str) {
    pado_core::pty::kill(state, id)
}
