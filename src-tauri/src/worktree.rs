//! A separate working copy per task (git worktree), for the page. The copies themselves are
//! pado_core::worktree; here each request is checked (an open folder, one of the tasks' copies)
//! and run off the UI thread.
use tauri::{AppHandle, State};

use crate::fs::{Workspaces, check_place, in_copies};
use crate::host::TauriHost;
pub use pado_core::worktree::git;
use pado_core::worktree::{Applied, Worktree};

/// One of the tasks' own copies, never any other folder (removing deletes it).
fn copy(app: &AppHandle, path: &str) -> Result<(), String> {
    if in_copies(app, path) {
        Ok(())
    } else {
        Err(format!("작업 복사본이 아니에요: {path}"))
    }
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())?
}

/// Whether the folder is a git repository with at least one commit to start from.
#[tauri::command]
pub async fn worktree_supported(app: AppHandle, state: State<'_, Workspaces>, root: String) -> Result<bool, String> {
    check_place(&app, &state, &root)?;
    Ok(blocking(move || Ok(pado_core::worktree::supported(&root))).await.unwrap_or(false))
}

#[tauri::command]
pub async fn worktree_create(app: AppHandle, state: State<'_, Workspaces>, root: String, name: String) -> Result<Worktree, String> {
    check_place(&app, &state, &root)?;
    blocking(move || pado_core::worktree::create(&TauriHost(app), &root, &name)).await
}

/// Brings everything the task changed since `base` into the open folder, without committing.
#[tauri::command]
pub async fn worktree_apply(app: AppHandle, state: State<'_, Workspaces>, root: String, path: String, base: String) -> Result<Applied, String> {
    check_place(&app, &state, &root)?;
    copy(&app, &path)?;
    blocking(move || pado_core::worktree::apply(&root, &path, &base)).await
}

/// Worktrees of this folder left from an earlier run that still hold unapplied work.
#[tauri::command]
pub async fn worktree_leftovers(app: AppHandle, state: State<'_, Workspaces>, root: String, owned: Vec<String>) -> Result<Vec<Worktree>, String> {
    check_place(&app, &state, &root)?;
    blocking(move || pado_core::worktree::leftovers(&TauriHost(app), &root, &owned)).await
}

/// Files changed in the worktree since its last apply, i.e. what deleting it would lose.
#[tauri::command]
pub async fn worktree_unapplied(app: AppHandle, path: String) -> Result<Vec<String>, String> {
    copy(&app, &path)?;
    blocking(move || pado_core::worktree::unapplied(&path)).await
}

/// Deletes a worktree and the snapshots taken in it (`cwd`: where its agent worked).
#[tauri::command]
pub async fn worktree_remove(app: AppHandle, state: State<'_, Workspaces>, root: String, path: String, cwd: Option<String>) -> Result<(), String> {
    check_place(&app, &state, &root)?;
    // It deletes the folder, so only ever one of the tasks' copies.
    copy(&app, &path)?;
    blocking(move || remove_copy(&app, &root, &path, cwd.as_deref())).await
}

/// Deletes a task's copy and its snapshots. Blocking; callers have checked both folders.
pub fn remove_copy(app: &AppHandle, root: &str, path: &str, cwd: Option<&str>) -> Result<(), String> {
    pado_core::worktree::remove_copy(&TauriHost(app.clone()), root, path, cwd)
}
