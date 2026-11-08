use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use serde::Serialize;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};

struct Session {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn Child + Send + Sync>,
    /// Tells sessions under a reused id apart, so an old shell's exit never removes a new one.
    generation: u64,
}

static GENERATION: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
pub struct PtyState {
    sessions: Mutex<HashMap<String, Session>>,
}

#[derive(Clone, Serialize)]
struct PtyData {
    id: String,
    data: String,
}

#[derive(Clone, Serialize)]
struct PtyExit {
    id: String,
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

/// Starts a shell in a pseudo terminal. When `command` is given (for example `claude`),
/// the shell runs it and stays open afterwards, so commands resolve the same way they do
/// in the user's own terminal (including `.cmd` shims on Windows).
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
    let pair = native_pty_system()
        .openpty(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })
        .map_err(|e| e.to_string())?;

    let shell = default_shell();
    let mut cmd = CommandBuilder::new(&shell);
    if cfg!(windows) {
        cmd.arg("-NoLogo");
        if let Some(c) = &command {
            cmd.args(["-NoExit", "-Command", c]);
        }
    } else if let Some(c) = &command {
        cmd.args(["-c", &format!("{c}; exec {shell}")]);
    }
    if let Some(dir) = &cwd {
        cmd.cwd(dir);
    }
    cmd.env("TERM", "xterm-256color");
    // A terminal opened after installing something finds it right away.
    #[cfg(windows)]
    if let Some(path) = crate::lsp::fresh_path() {
        cmd.env("PATH", path);
    }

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
    let (wapp, wid) = (app.clone(), id.clone());
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(400));
        let state = wapp.state::<PtyState>();
        let mut sessions = state.sessions.lock().unwrap();
        match sessions.get_mut(&wid) {
            Some(s) if s.generation == generation => {
                if !matches!(s.child.try_wait(), Ok(None)) {
                    sessions.remove(&wid);
                    break;
                }
            }
            _ => break,
        }
    });

    let rid = id.clone();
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
                    let _ = app.emit("pty-data", PtyData { id: rid.clone(), data });
                }
            }
        }
        // The shell is gone: forget its session, unless the id already belongs to a newer one.
        let state = app.state::<PtyState>();
        let mut sessions = state.sessions.lock().unwrap();
        if sessions.get(&rid).is_some_and(|s| s.generation == generation) {
            sessions.remove(&rid);
        }
        drop(sessions);
        let _ = app.emit("pty-exit", PtyExit { id: rid });
    });

    Ok(())
}

#[tauri::command]
pub fn pty_write(state: State<PtyState>, id: String, data: String) -> Result<(), String> {
    let mut sessions = state.sessions.lock().unwrap();
    let s = sessions.get_mut(&id).ok_or("세션을 찾을 수 없습니다.")?;
    s.writer.write_all(data.as_bytes()).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn pty_resize(state: State<PtyState>, id: String, cols: u16, rows: u16) -> Result<(), String> {
    let sessions = state.sessions.lock().unwrap();
    let s = sessions.get(&id).ok_or("세션을 찾을 수 없습니다.")?;
    s.master
        .resize(PtySize { rows, cols, pixel_width: 0, pixel_height: 0 })
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn pty_kill(state: State<PtyState>, id: String) -> Result<(), String> {
    kill(&state, &id);
    Ok(())
}

/// Ends the shell and whatever it started (a dev server keeps running after its shell otherwise).
pub fn kill(state: &PtyState, id: &str) {
    let Some(mut s) = state.sessions.lock().unwrap().remove(id) else { return };
    #[cfg(windows)]
    if let Some(pid) = s.child.process_id() {
        let _ = crate::lsp::hidden_command("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).output();
    }
    let _ = s.child.kill();
}
