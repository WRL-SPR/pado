//! A task's space, for the page: its folder, agents, terminals and browser, made and cleared
//! together. The record and what it leaves on disk are pado_core::space; stopping the space's
//! processes and closing its browsers happens here, where they live.
use tauri::{AppHandle, Manager, State};

use crate::fs::{Workspaces, check_place};
use crate::host::TauriHost;
pub use pado_core::space::Spaces;

/// Opens (or refreshes) a task's space. Calling it again is harmless; processes already in the
/// space stay with it.
#[tauri::command]
pub fn space_open(app: AppHandle, workspaces: State<Workspaces>, spaces: State<Spaces>, id: String, cwd: String, copy: Option<String>) -> Result<(), String> {
    pado_core::space::open(&TauriHost(app), &workspaces, &spaces, id, cwd, copy)
}

/// Whether Pado opened space `id` (so something may be made for it).
pub fn check_open(app: &AppHandle, id: &str) -> Result<(), String> {
    pado_core::space::check_open(&app.state::<Spaces>(), id)
}

/// The folder a process of space `id` runs in, recording the process as part of the space.
pub fn join(app: &AppHandle, id: &str, process: &str, terminal: bool) -> Result<String, String> {
    pado_core::space::join(&app.state::<Spaces>(), id, process, terminal)
}

/// Closes a task's space: stops its agents and terminals (whole process trees, so the agents'
/// browsers too), and with `remove_copy` deletes what the space keeps on disk: its copy and its
/// browser profile. `root` is the open folder the copy was made from.
#[tauri::command]
pub async fn space_close(app: AppHandle, workspaces: State<'_, Workspaces>, id: String, root: String, remove_copy: bool) -> Result<(), String> {
    pado_core::space::check_id(&id)?;
    check_place(&app, &workspaces, &root)?;
    let Some(space) = pado_core::space::take(&app.state::<Spaces>(), &id) else { return Ok(()) };
    for a in &space.agents {
        crate::agent::kill(&app.state::<crate::agent::AgentState>(), a);
    }
    for t in &space.terminals {
        crate::pty::kill(&app.state::<crate::pty::PtyState>(), t);
    }
    crate::browser::close(&app, &id);
    crate::servo::close(&app, &id);
    crate::lite::close(&app, &id);
    crate::login::close(&app, &id);
    if !remove_copy {
        return Ok(());
    }
    tauri::async_runtime::spawn_blocking(move || pado_core::space::clear(&TauriHost(app), &root, &id, &space)).await.map_err(|e| e.to_string())?
}
