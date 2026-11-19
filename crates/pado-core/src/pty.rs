//! Terminals: a shell in a pseudo terminal per id. What the shell prints goes to the screen as
//! `pty-data` events and its end as `pty-exit`; the screen writes keys back with `write`.
use portable_pty::{Child, CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde_json::json;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::Host;

struct Session {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    /// Tells sessions under a reused id apart, so an old shell's exit never removes a new one.
    generation: u64,
}

static GENERATION: AtomicU64 = AtomicU64::new(0);

/// The terminals running now. Cloning gives another handle to the same set.
#[derive(Default, Clone)]
pub struct PtyState {
    sessions: Arc<Mutex<HashMap<String, Session>>>,
}

/// A shell a terminal can start.
#[derive(Clone, Debug, PartialEq)]
pub struct Shell {
    /// "pwsh", "powershell", "cmd", "bash", or "default" where there is only the user's own.
    pub id: &'static str,
    pub name: &'static str,
    pub program: String,
}

/// The shells found on this computer, the one a terminal starts with by default first.
pub fn shells() -> Vec<Shell> {
    if !cfg!(windows) {
        return vec![Shell { id: "default", name: "셸", program: default_shell() }];
    }
    let mut found = Vec::new();
    if which("pwsh.exe") {
        found.push(Shell { id: "pwsh", name: "PowerShell 7", program: "pwsh.exe".into() });
    }
    found.push(Shell { id: "powershell", name: "Windows PowerShell", program: "powershell.exe".into() });
    found.push(Shell { id: "cmd", name: "명령 프롬프트", program: std::env::var("COMSPEC").ok().filter(|c| std::path::Path::new(c).is_file()).unwrap_or_else(|| "cmd.exe".into()) });
    // Git's own bash, where Git for Windows puts it. (The "bash.exe" in System32 is WSL's launcher.)
    let git_bash = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().filter_map(|var| std::env::var_os(var)).map(std::path::PathBuf::from).flat_map(|base| [base.join("Git").join("bin").join("bash.exe"), base.join("Programs").join("Git").join("bin").join("bash.exe")]).find(|p| p.is_file());
    if let Some(bash) = git_bash {
        found.push(Shell { id: "bash", name: "Git Bash", program: bash.to_string_lossy().into_owned() });
    }
    found
}

/// What a shell is started with: nothing extra to sit at a prompt, or to run `command` and then
/// stay open.
fn shell_args(id: &str, command: Option<&str>) -> Vec<String> {
    let own = |args: &[&str]| args.iter().map(|a| a.to_string()).collect::<Vec<_>>();
    match (id, command) {
        ("pwsh" | "powershell", None) => own(&["-NoLogo"]),
        ("pwsh" | "powershell", Some(c)) => own(&["-NoLogo", "-NoExit", "-Command", c]),
        ("cmd", None) => vec![],
        ("cmd", Some(c)) => own(&["/K", c]),
        ("bash", None) => own(&["--login", "-i"]),
        ("bash", Some(c)) => own(&["--login", "-i", "-c", &format!("{c}; exec bash --login -i")]),
        (_, None) => vec![],
        (_, Some(c)) => own(&["-c", &format!("{c}; exec \"$SHELL\"")]),
    }
}

fn default_shell() -> String {
    if cfg!(windows) {
        if which("pwsh.exe") {
            "pwsh.exe".into()
        } else {
            "powershell.exe".into()
        }
    } else {
        std::env::var("SHELL").unwrap_or_else(|_| "/bin/bash".into())
    }
}

fn which(exe: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|p| p.join(exe).is_file()))
        .unwrap_or(false)
}

/// Makes sure Ctrl+C reaches what the shell runs. A process started with Ctrl+C turned off (from
/// a background job, by a launcher that makes a new process group) hands that down to every
/// child: the shell's prompt would still take the key, but a running program would never be
/// interrupted. Turning it back on here is inherited by the shell this is about to start.
fn allow_interrupt() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn SetConsoleCtrlHandler(handler: *const core::ffi::c_void, add: i32) -> i32;
        }
        // SAFETY: a null handler with FALSE only restores the normal handling of Ctrl+C for
        // this process; it registers nothing and touches no memory.
        unsafe {
            SetConsoleCtrlHandler(core::ptr::null(), 0);
        }
    }
}

/// Starts a shell in a pseudo terminal. When `command` is given (for example `claude`),
/// the shell runs it and stays open afterwards, so commands resolve the same way they do
/// in the user's own terminal (including `.cmd` shims on Windows).
pub fn spawn(host: Arc<dyn Host>, state: &PtyState, id: String, cwd: Option<String>, command: Option<String>, cols: u16, rows: u16) -> Result<(), String> {
    spawn_in(host, state, id, cwd, command, cols, rows, None)
}

/// [`spawn`], in the shell the user chose (an id from [`shells`]). One that is not there, or none
/// chosen, is the default shell.
#[allow(clippy::too_many_arguments)]
pub fn spawn_in(host: Arc<dyn Host>, state: &PtyState, id: String, cwd: Option<String>, command: Option<String>, cols: u16, rows: u16, shell: Option<&str>) -> Result<(), String> {
    spawn_in_env(host, state, id, cwd, command, cols, rows, shell, &[])
}

/// [`spawn_in`], with variables set for the shell and what it starts: a task space's ports, say
/// (`space::env`).
#[allow(clippy::too_many_arguments)]
pub fn spawn_in_env(host: Arc<dyn Host>, state: &PtyState, id: String, cwd: Option<String>, command: Option<String>, cols: u16, rows: u16, shell: Option<&str>, env: &[(String, String)]) -> Result<(), String> {
    let pair = native_pty_system()
        .openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })
        .map_err(|e| e.to_string())?;

    let known = shells();
    let shell = shell.and_then(|wanted| known.iter().find(|s| s.id == wanted)).or(known.first()).cloned().ok_or("쓸 수 있는 셸이 없어요")?;
    let mut cmd = CommandBuilder::new(&shell.program);
    cmd.args(shell_args(shell.id, command.as_deref()));
    if shell.id == "bash" {
        // A login shell goes to the home folder unless told it was started where it should be.
        cmd.env("CHERE_INVOKING", "1");
    }
    if let Some(dir) = &cwd {
        cmd.cwd(dir);
    }
    cmd.env("TERM", "xterm-256color");
    for (k, v) in env {
        cmd.env(k, v);
    }
    // A terminal opened after installing something finds it right away.
    #[cfg(windows)]
    if let Some(path) = crate::proc::fresh_path() {
        cmd.env("PATH", path);
    }

    allow_interrupt();
    let child = pair.slave.spawn_command(cmd).map_err(|e| e.to_string())?;
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
    let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
    let generation = GENERATION.fetch_add(1, Ordering::Relaxed);
    state
        .sessions
        .lock()
        .unwrap()
        .insert(id.clone(), Session { master: pair.master, writer, child, generation });

    // On Windows the pseudo console outlives the shell, so the reader below never sees the end
    // when the shell exits (`exit`, a crash). Watch the shell itself and close the console then;
    // that ends the reader, which reports the exit.
    let (watched, wid) = (state.sessions.clone(), id.clone());
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_millis(400));
            let mut sessions = watched.lock().unwrap();
            match sessions.get_mut(&wid) {
                Some(s) if s.generation == generation => {
                    if !matches!(s.child.try_wait(), Ok(None)) {
                        sessions.remove(&wid);
                        break;
                    }
                }
                _ => break,
            }
        }
    });

    let (all, rid) = (state.sessions.clone(), id);
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        // Bytes of a UTF-8 character split across two reads wait here for the rest.
        let mut pending: Vec<u8> = Vec::new();
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    pending.extend_from_slice(&buf[..n]);
                    let valid = match std::str::from_utf8(&pending) {
                        Ok(_) => pending.len(),
                        Err(e) if e.error_len().is_none() => e.valid_up_to(),
                        Err(_) => pending.len(),
                    };
                    let data = String::from_utf8_lossy(&pending[..valid]).into_owned();
                    pending.drain(..valid);
                    host.emit("pty-data", json!({ "id": rid, "data": data }));
                }
            }
        }
        // The shell is gone: forget its session, unless the id already belongs to a newer one.
        let mut sessions = all.lock().unwrap();
        if sessions.get(&rid).is_some_and(|s| s.generation == generation) {
            sessions.remove(&rid);
        }
        drop(sessions);
        host.emit("pty-exit", json!({ "id": rid }));
    });

    Ok(())
}

pub fn write(state: &PtyState, id: &str, data: &str) -> Result<(), String> {
    let mut sessions = state.sessions.lock().unwrap();
    let s = sessions.get_mut(id).ok_or("세션을 찾을 수 없습니다.")?;
    s.writer.write_all(data.as_bytes()).map_err(|e| e.to_string())
}

pub fn resize(state: &PtyState, id: &str, cols: u16, rows: u16) -> Result<(), String> {
    let sessions = state.sessions.lock().unwrap();
    let s = sessions.get(id).ok_or("세션을 찾을 수 없습니다.")?;
    s.master
        .resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })
        .map_err(|e| e.to_string())
}

/// Ends the shell and whatever it started (a dev server keeps running after its shell otherwise).
pub fn kill(state: &PtyState, id: &str) {
    let Some(mut s) = state.sessions.lock().unwrap().remove(id) else { return };
    #[cfg(windows)]
    if let Some(pid) = s.child.process_id() {
        let _ = crate::proc::hidden_command("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).output();
    }
    let _ = s.child.kill();
}

#[cfg(test)]
mod shell_tests {
    use super::*;

    #[test]
    fn shells_are_listed_and_started_the_way_each_expects() {
        let found = shells();
        assert!(!found.is_empty());
        if cfg!(windows) {
            assert!(found.iter().any(|s| s.id == "powershell") && found.iter().any(|s| s.id == "cmd"));
            assert!(matches!(found[0].id, "pwsh" | "powershell"));
            // WSL's launcher is never taken for Git Bash.
            assert!(found.iter().filter(|s| s.id == "bash").all(|s| !s.program.to_lowercase().contains("system32")));
        }
        assert_eq!(shell_args("powershell", None), ["-NoLogo"]);
        assert_eq!(shell_args("pwsh", Some("claude")), ["-NoLogo", "-NoExit", "-Command", "claude"]);
        assert!(shell_args("cmd", None).is_empty());
        assert_eq!(shell_args("cmd", Some("dir")), ["/K", "dir"]);
        assert_eq!(shell_args("bash", None), ["--login", "-i"]);
        assert_eq!(shell_args("bash", Some("ls"))[2..], ["-c".to_string(), "ls; exec bash --login -i".to_string()]);
    }
}
