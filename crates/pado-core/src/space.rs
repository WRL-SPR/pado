//! A task's space: everything that belongs to one task, made and cleared together: its working
//! folder (the open folder, or its own git worktree), its agent processes, the terminals opened
//! for it, and its browser. A virtual cursor is meant to join here later, so that closing a task
//! never leaves one of them behind.
//!
//! This keeps the record and clears what a space left on disk. Stopping the processes and closing
//! the browser is the shell's part: it takes the space's members with [`take`] (or [`close`]) and
//! ends each.
//!
//! Each space also gets local ports of its own, so two tasks' development servers don't fight over
//! one, and a task's copy can have the folder's dependency folders linked in instead of copied.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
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
    /// The first of the space's [`PORT_BLOCK`] local ports, when one was free.
    pub port: Option<u16>,
}

/// Where the ports for spaces come from, and how many each gets: one for its server, one spare.
const PORTS: std::ops::Range<u16> = 41_000..41_800;
pub const PORT_BLOCK: u16 = 2;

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
    let taken: HashSet<u16> = all.iter().filter(|(k, _)| **k != id).filter_map(|(_, s)| s.port).collect();
    let s = all.entry(id).or_default();
    s.cwd = cwd;
    if copy.is_some() {
        s.copy = copy;
    }
    if s.port.is_none() {
        s.port = allocate_port(&taken);
    }
    Ok(())
}

/// The first port of a block no other space has (`taken` holds their first ports) and nothing on
/// this machine listens on now. None when there is none; the task then runs without ports of its own.
pub fn allocate_port(taken: &HashSet<u16>) -> Option<u16> {
    let free = |p: u16| std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, p)).is_ok();
    PORTS.step_by(PORT_BLOCK as usize).find(|p| !taken.contains(p) && (0..PORT_BLOCK).all(|i| free(p + i)))
}

/// What the processes of space `id` are told about their ports: `PORT` and `PADO_PORT` for the
/// first, `PADO_PORT_ALT` for the spare. Empty for an unknown space or one without ports.
pub fn env(spaces: &Spaces, id: &str) -> Vec<(String, String)> {
    let Some(port) = spaces.spaces.lock().unwrap().get(id).and_then(|s| s.port) else { return vec![] };
    vec![("PORT".into(), port.to_string()), ("PADO_PORT".into(), port.to_string()), ("PADO_PORT_ALT".into(), (port + 1).to_string())]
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

/// [`take`], then `stop` for each of its terminals (`true`) and agents (`false`): nothing the task
/// started outlives it. Its ports are free again for the next space.
pub fn close(spaces: &Spaces, id: &str, stop: &mut dyn FnMut(&str, bool)) -> Option<Space> {
    let space = take(spaces, id)?;
    for t in &space.terminals {
        stop(t, true);
    }
    for a in &space.agents {
        stop(a, false);
    }
    Some(space)
}

/// Folders a task needs that git doesn't keep, linked from the open folder into its copy.
pub const LINKED: [&str; 3] = ["node_modules", ".venv", "venv"];

/// Links the dependency folders of `root` that `copy` doesn't have into `copy`, without copying
/// them. Returns the names linked.
pub fn link_dependencies(root: &Path, copy: &Path) -> Vec<String> {
    LINKED
        .iter()
        .filter(|name| root.join(name).is_dir() && std::fs::symlink_metadata(copy.join(name)).is_err() && link(&root.join(name), &copy.join(name)).is_ok())
        .map(|name| name.to_string())
        .collect()
}

/// Takes away the dependency links in `copy`, and only the links: what they point to is never
/// reached. A real folder of that name is left alone. Done before the copy is deleted.
pub fn unlink_dependencies(copy: &Path) -> Result<(), String> {
    for name in LINKED {
        let spot = copy.join(name);
        let Ok(meta) = std::fs::symlink_metadata(&spot) else { continue };
        if !meta.file_type().is_symlink() {
            continue;
        }
        // On Windows a junction goes with RemoveDirectoryW (`remove_dir`), which takes the link
        // itself; never `remove_dir_all`. A Unix link goes with `remove_file`.
        if std::fs::remove_dir(&spot).is_err() && std::fs::remove_file(&spot).is_err() {
            return Err(format!("의존성 폴더 연결을 지우지 못했어요: {}", spot.display()));
        }
    }
    Ok(())
}

#[cfg(unix)]
pub(crate) fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(from, to)
}

/// A junction: unlike a symbolic link it needs no special right on Windows. cmd reads its own
/// command line, so the paths go in quotes (where `&`, `|`, `^` are plain text), and a path with
/// `"` or `%`, which quotes don't keep plain, is refused: a folder named `a&del …` stays a name.
#[cfg(windows)]
pub(crate) fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    let (from, to) = (from.to_string_lossy(), to.to_string_lossy());
    if [&from, &to].iter().any(|p| p.contains(['"', '%', '\r', '\n'])) {
        return Err(std::io::Error::other("이 경로에는 연결을 만들 수 없어요"));
    }
    let out = crate::proc::hidden_command("cmd").raw_arg(format!("/d /v:off /c mklink /J \"{to}\" \"{from}\"")).output()?;
    if out.status.success() { Ok(()) } else { Err(std::io::Error::other(String::from_utf8_lossy(&out.stderr).into_owned())) }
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
        // The links first, on their own, so deleting the copy can never reach the folder's dependencies.
        unlink_dependencies(Path::new(copy))?;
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
        let mut stopped = vec![];
        let held = close(&spaces, "task-1", &mut |p, terminal| stopped.push((p.to_string(), terminal))).unwrap();
        assert_eq!(stopped, [("term-1".to_string(), true), ("agent-a".to_string(), false)]);
        assert!(held.agents.contains("agent-a") && held.terminals.contains("term-1") && held.copy.is_none());
        assert!(check_open(&spaces, "task-1").is_err() && take(&spaces, "task-1").is_none());
        clear(&host, &cwd, "task-1", &held).unwrap();
        assert!(!profile.exists() && !mcp.exists() && folder.exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn open_spaces_get_ports_no_other_has() {
        let base = std::env::temp_dir().join(format!("pado-core-space-ports-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let host = DirHost(base.join("data"));
        std::fs::create_dir_all(base.join("project")).unwrap();
        let cwd = base.join("project").to_string_lossy().into_owned();
        let (workspaces, spaces) = (Workspaces::default(), Spaces::default());
        crate::places::open(&host, &workspaces, cwd.clone()).unwrap();
        let mut ports = HashSet::new();
        for n in 0..4 {
            open(&host, &workspaces, &spaces, format!("t-{n}"), cwd.clone(), None).unwrap();
            let p = spaces.spaces.lock().unwrap()[&format!("t-{n}")].port.expect("a free port");
            assert!(PORTS.contains(&p) && (p - PORTS.start) % PORT_BLOCK == 0);
            assert!(ports.insert(p) && ports.insert(p + 1), "blocks overlap: {ports:?}");
        }
        // Something on this machine already listens on a block's spare port: that block is skipped.
        let first = allocate_port(&HashSet::new()).unwrap();
        let busy = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, first + 1)).unwrap();
        assert_ne!(allocate_port(&HashSet::new()), Some(first));
        drop(busy);
        // Opening again keeps the port; the environment says it.
        let p0 = spaces.spaces.lock().unwrap()["t-0"].port.unwrap();
        open(&host, &workspaces, &spaces, "t-0".into(), cwd.clone(), None).unwrap();
        assert_eq!(env(&spaces, "t-0"), [("PORT".to_string(), p0.to_string()), ("PADO_PORT".to_string(), p0.to_string()), ("PADO_PORT_ALT".to_string(), (p0 + 1).to_string())]);
        assert!(env(&spaces, "nope").is_empty());
        // A closed space's port goes to the next one.
        take(&spaces, "t-0").unwrap();
        open(&host, &workspaces, &spaces, "t-9".into(), cwd, None).unwrap();
        assert_eq!(spaces.spaces.lock().unwrap()["t-9"].port, Some(p0));
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn dependency_links_go_without_touching_what_they_point_to() {
        let base = std::env::temp_dir().join(format!("pado-core-space-links-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (root, copy) = (base.join("root"), base.join("copy"));
        std::fs::create_dir_all(root.join("node_modules").join("dep")).unwrap();
        std::fs::write(root.join("node_modules").join("dep").join("index.js"), "x").unwrap();
        std::fs::create_dir_all(root.join(".venv")).unwrap();
        // The copy has a folder of its own by one of the names: it stays as it is.
        std::fs::create_dir_all(copy.join(".venv")).unwrap();
        std::fs::write(copy.join(".venv").join("own"), "y").unwrap();
        assert_eq!(link_dependencies(&root, &copy), ["node_modules"]);
        assert_eq!(std::fs::read_to_string(copy.join("node_modules").join("dep").join("index.js")).unwrap(), "x");
        unlink_dependencies(&copy).unwrap();
        assert!(std::fs::symlink_metadata(copy.join("node_modules")).is_err());
        assert!(root.join("node_modules").join("dep").join("index.js").is_file(), "the folder's own dependencies stay");
        assert!(copy.join(".venv").join("own").is_file());
        // Deleting the whole copy after: still nothing of the folder's goes.
        link_dependencies(&root, &copy);
        unlink_dependencies(&copy).unwrap();
        std::fs::remove_dir_all(&copy).unwrap();
        assert!(root.join("node_modules").join("dep").join("index.js").is_file());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_folder_name_is_never_read_as_a_command() {
        let base = std::env::temp_dir().join(format!("pado-core-space-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        // cmd would run `mkdir,injected\node_modules` after `&` if the path went in unquoted.
        let (root, copy) = (base.join("r&mkdir,injected"), base.join("copy"));
        std::fs::create_dir_all(root.join("node_modules")).unwrap();
        std::fs::write(root.join("node_modules").join("dep.js"), "x").unwrap();
        std::fs::create_dir_all(&copy).unwrap();
        let here = std::env::current_dir().unwrap();
        assert_eq!(link_dependencies(&root, &copy), ["node_modules"]);
        assert!(copy.join("node_modules").join("dep.js").is_file());
        assert!(!here.join("injected").exists() && !base.join("injected").exists(), "the name ran as a command");
        // `%` is expanded by cmd even in quotes: no link, rather than another path.
        let percent = base.join("p%PATH%");
        std::fs::create_dir_all(percent.join("node_modules")).unwrap();
        std::fs::create_dir_all(base.join("copy2")).unwrap();
        if cfg!(windows) {
            assert!(link_dependencies(&percent, &base.join("copy2")).is_empty());
        }
        unlink_dependencies(&copy).unwrap();
        assert!(root.join("node_modules").join("dep.js").is_file());
        let _ = std::fs::remove_dir_all(&base);
    }
}
