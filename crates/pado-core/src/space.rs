//! A task's space: everything that belongs to one task, made and cleared together: its working
//! folder (the open folder, or its own git worktree), its agent processes, the terminals opened
//! for it, and its browser. A virtual cursor is meant to join here later, so that closing a task
//! never leaves one of them behind.
//!
//! This keeps the record and clears what a space left on disk. Stopping the processes and closing
//! the browser is the shell's part: it takes the space's members with [`take`] and ends each.
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

use crate::Host;
use crate::places::{Workspaces, check_place, in_copies};

/// What a space holds.
#[derive(Default)]
pub struct Space {
    /// Where the task works; its agents and terminals start here.
    pub cwd: String,
    /// The task's own copy of the repository, when it has one.
    pub copy: Option<String>,
    pub agents: HashSet<String>,
    pub terminals: HashSet<String>,
}

#[derive(Default)]
pub struct Spaces {
    spaces: Mutex<HashMap<String, Space>>,
}

pub fn check_id(id: &str) -> Result<(), String> {
    if !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        Ok(())
    } else {
        Err(format!("잘못된 작업 공간 이름: {id}"))
    }
}

/// Opens (or refreshes) a task's space. Calling it again is harmless; processes already in the
/// space stay with it.
pub fn open(host: &dyn Host, workspaces: &Workspaces, spaces: &Spaces, id: String, cwd: String, copy: Option<String>) -> Result<(), String> {
    check_id(&id)?;
    check_place(host, workspaces, &cwd)?;
    if let Some(c) = &copy {
        if !in_copies(host, c) {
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
pub fn check_open(spaces: &Spaces, id: &str) -> Result<(), String> {
    match spaces.spaces.lock().unwrap().contains_key(id) {
        true => Ok(()),
        false => Err("작업 공간이 열려 있지 않아요.".into()),
    }
}

/// The folder a process of space `id` runs in, recording the process as part of the space.
/// Unknown spaces are refused, so a process can only join a space Pado opened.
pub fn join(spaces: &Spaces, id: &str, process: &str, terminal: bool) -> Result<String, String> {
    let mut all = spaces.spaces.lock().unwrap();
    let s = all.get_mut(id).ok_or("작업 공간이 열려 있지 않아요.")?;
    if terminal {
        s.terminals.insert(process.to_string());
    } else {
        s.agents.insert(process.to_string());
    }
    Ok(s.cwd.clone())
}

/// Closes the record of a space and hands back what it held, for the shell to stop.
pub fn take(spaces: &Spaces, id: &str) -> Option<Space> {
    spaces.spaces.lock().unwrap().remove(id)
}

/// Where a task space keeps its browser: a profile of its own, never the user's, deleted with the
/// space.
pub fn browser_dir(host: &dyn Host, space: Option<&str>) -> Result<PathBuf, String> {
    Ok(host.data_dir()?.join("browser").join(space.unwrap_or("shared")))
}

/// Deletes what a closed space kept on disk: its MCP config, its browser profile and its copy of
/// the repository (`root` is the open folder the copy was made from). Waits and retries, so off
/// the UI thread, and only after the space's processes were stopped.
pub fn clear(host: &dyn Host, root: &str, id: &str, space: &Space) -> Result<(), String> {
    check_id(id)?;
    let browser = browser_dir(host, Some(id))?;
    let mcp_file = host.data_dir()?.join("mcp").join(format!("claude-mcp-{id}.json"));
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
    if let Some(copy) = &space.copy {
        retry(&|| crate::worktree::remove_copy(host, root, copy, Some(&space.cwd)))?;
    }
    gone.map_err(|e| format!("브라우저 기록을 지우지 못했어요: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DirHost;

    #[test]
    fn processes_join_only_an_open_space_and_leave_with_it() {
        let base = std::env::temp_dir().join(format!("pado-core-space-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let host = DirHost(base.join("data"));
        let folder = base.join("project");
        std::fs::create_dir_all(&folder).unwrap();
        let cwd = folder.to_string_lossy().into_owned();
        let (workspaces, spaces) = (Workspaces::default(), Spaces::default());
        crate::places::open(&host, &workspaces, cwd.clone()).unwrap();

        assert!(join(&spaces, "task-1", "agent-a", false).is_err(), "not opened yet");
        assert!(open(&host, &workspaces, &spaces, "../x".into(), cwd.clone(), None).is_err());
        let elsewhere = base.to_string_lossy().into_owned();
        assert!(open(&host, &workspaces, &spaces, "task-1".into(), elsewhere.clone(), None).is_err(), "not an open folder");
        assert!(open(&host, &workspaces, &spaces, "task-1".into(), cwd.clone(), Some(elsewhere)).is_err(), "not a task copy");
        open(&host, &workspaces, &spaces, "task-1".into(), cwd.clone(), None).unwrap();
        check_open(&spaces, "task-1").unwrap();
        assert_eq!(join(&spaces, "task-1", "agent-a", false).unwrap(), cwd);
        join(&spaces, "task-1", "term-1", true).unwrap();

        // What the space left on disk goes with it.
        let profile = browser_dir(&host, Some("task-1")).unwrap();
        std::fs::create_dir_all(profile.join("Default")).unwrap();
        std::fs::create_dir_all(base.join("data").join("mcp")).unwrap();
        let mcp = base.join("data").join("mcp").join("claude-mcp-task-1.json");
        std::fs::write(&mcp, "{}").unwrap();
        let held = take(&spaces, "task-1").unwrap();
        assert!(held.agents.contains("agent-a") && held.terminals.contains("term-1") && held.copy.is_none());
        assert!(check_open(&spaces, "task-1").is_err() && take(&spaces, "task-1").is_none());
        clear(&host, &cwd, "task-1", &held).unwrap();
        assert!(!profile.exists() && !mcp.exists() && folder.exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
