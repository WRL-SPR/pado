//! A task's space: everything that belongs to one task, made and cleared together: its working
//! folder (the open folder, or its own git worktree), its agent processes, the terminals opened
//! for it, and its browser (browser.rs). A virtual cursor is meant to join here later, so that
//! closing a task never leaves one of them behind.
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use tauri::{AppHandle, Manager, State};

use crate::fs::{check_place, in_copies, Workspaces};

#[derive(Default)]
struct Space {
    /// Where the task works; its agents and terminals start here.
    cwd: String,
    /// The task's own copy of the repository, when it has one.
    copy: Option<String>,
    agents: HashSet<String>,
    terminals: HashSet<String>,
}

#[derive(Default)]
pub struct Spaces {
    spaces: Mutex<HashMap<String, Space>>,
}

fn check_id(id: &str) -> Result<(), String> {
    if !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        Ok(())
    } else {
        Err(format!("잘못된 작업 공간 이름: {id}"))
    }
}

/// Opens (or refreshes) a task's space. Calling it again is harmless; processes already in the
/// space stay with it.
#[tauri::command]
pub fn space_open(app: AppHandle, workspaces: State<Workspaces>, spaces: State<Spaces>, id: String, cwd: String, copy: Option<String>) -> Result<(), String> {
    check_id(&id)?;
    check_place(&app, &workspaces, &cwd)?;
    if let Some(c) = &copy {
        if !in_copies(&app, c) {
            return Err(format!("작업 복사본이 아니에요: {c}"));
        }
    }
    let mut all = spaces.spaces.lock().unwrap();
    let s = all.entry(id).or_default();
    s.cwd = cwd;
    if copy.is_some() {
        s.copy = copy;
    }
    Ok(())
}

/// Whether Pado opened space `id` (so something may be made for it).
pub fn check_open(app: &AppHandle, id: &str) -> Result<(), String> {
    match app.state::<Spaces>().spaces.lock().unwrap().contains_key(id) {
        true => Ok(()),
        false => Err("작업 공간이 열려 있지 않아요.".into()),
    }
}

/// The folder a process of space `id` runs in, recording the process as part of the space.
/// Unknown spaces are refused, so a process can only join a space Pado opened.
pub fn join(app: &AppHandle, id: &str, process: &str, terminal: bool) -> Result<String, String> {
    let spaces = app.state::<Spaces>();
    let mut all = spaces.spaces.lock().unwrap();
    let s = all.get_mut(id).ok_or("작업 공간이 열려 있지 않아요.")?;
    if terminal {
        s.terminals.insert(process.to_string());
    } else {
        s.agents.insert(process.to_string());
    }
    Ok(s.cwd.clone())
}

/// Closes a task's space: stops its agents and terminals (whole process trees, so the agents'
/// browsers too), and with `remove` deletes what the space keeps on disk: its copy and its browser
/// profile. `root` is the open folder the copy was made from.
#[tauri::command]
pub async fn space_close(app: AppHandle, workspaces: State<'_, Workspaces>, id: String, root: String, remove_copy: bool) -> Result<(), String> {
    check_id(&id)?;
    check_place(&app, &workspaces, &root)?;
    let space = app.state::<Spaces>().spaces.lock().unwrap().remove(&id);
    let Some(space) = space else { return Ok(()) };
    for a in &space.agents {
        crate::agent::kill(&app.state::<crate::agent::AgentState>(), a);
    }
    for t in &space.terminals {
        crate::pty::kill(&app.state::<crate::pty::PtyState>(), t);
    }
    crate::browser::close(&app, &id);
    crate::lite::close(&app, &id);
    crate::login::close(&app, &id);
    if !remove_copy {
        return Ok(());
    }
    let browser = crate::agent::browser_dir(&app, Some(&id))?;
    let mcp_file = app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("mcp").join(format!("claude-mcp-{id}.json"));
    let (copy, cwd) = (space.copy, space.cwd);
    tauri::async_runtime::spawn_blocking(move || {
        // Windows keeps a folder in use for a moment after its processes end.
        let retry = |f: &dyn Fn() -> Result<(), String>| {
            f().or_else(|_| {
                std::thread::sleep(std::time::Duration::from_millis(1500));
                f()
            })
        };
        let _ = std::fs::remove_file(&mcp_file);
        let gone = retry(&|| match browser.exists() {
            true => std::fs::remove_dir_all(&browser).map_err(|e| e.to_string()),
            false => Ok(()),
        });
        if let Some(copy) = &copy {
            retry(&|| crate::worktree::remove_copy(&app, &root, copy, Some(&cwd)))?;
        }
        gone.map_err(|e| format!("브라우저 기록을 지우지 못했어요: {e}"))
    })
    .await
    .map_err(|e| e.to_string())?
}
