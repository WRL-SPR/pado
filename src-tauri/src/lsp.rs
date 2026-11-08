//! Bridges language servers (stdio, LSP framing) to the webview. Each server message is
//! emitted as one `lsp-message` event; the webview sends messages back with `lsp_send`.
use serde::Serialize;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State};

struct Server {
    child: Child,
    stdin: ChildStdin,
}

#[derive(Default)]
pub struct LspState {
    servers: Mutex<HashMap<String, Server>>,
}

#[derive(Clone, Serialize)]
struct LspMessage {
    id: String,
    message: String,
}

#[derive(Clone, Serialize)]
struct LspExit {
    id: String,
    stderr: String,
}

/// Builds a command that never opens a console window on Windows.
pub fn hidden_command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
        if let Some(path) = fresh_path() {
            cmd.env("PATH", path);
        }
    }
    cmd
}

/// PATH as Windows has it now. Pado keeps the PATH it was started with, so a tool installed while
/// it runs (an agent CLI from the setup screen, say) would stay invisible until a restart.
/// Read from the registry, at most every few seconds.
#[cfg(windows)]
pub fn fresh_path() -> Option<String> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, String)>> = Mutex::new(None);
    let mut cache = CACHE.lock().ok()?;
    if let Some((at, path)) = cache.as_ref() {
        if at.elapsed() < Duration::from_secs(3) {
            return Some(path.clone());
        }
    }
    let read = |key: &str| -> Option<String> {
        use std::os::windows::process::CommandExt;
        let out = Command::new("reg").args(["query", key, "/v", "Path"]).creation_flags(0x0800_0000).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let line = text.lines().find(|l| l.trim_start().to_ascii_lowercase().starts_with("path "))?;
        let value = line.splitn(2, "REG_").nth(1)?.split_once(char::is_whitespace)?.1.trim().to_string();
        Some(expand(&value))
    };
    let machine = read(r"HKLM\SYSTEM\CurrentControlSet\Control\Session Manager\Environment")?;
    let user = read(r"HKCU\Environment").unwrap_or_default();
    // Entries only this process has (set by whoever started Pado) are kept at the end.
    let mut parts: Vec<String> = Vec::new();
    let current = std::env::var("PATH").unwrap_or_default();
    for p in machine.split(';').chain(user.split(';')).chain(current.split(';')) {
        let p = p.trim();
        if !p.is_empty() && !parts.iter().any(|q| q.eq_ignore_ascii_case(p)) {
            parts.push(p.to_string());
        }
    }
    let path = parts.join(";");
    *cache = Some((Instant::now(), path.clone()));
    Some(path)
}

/// Expands %VAR% the way REG_EXPAND_SZ values are meant to be read.
#[cfg(windows)]
fn expand(value: &str) -> String {
    let mut out = String::new();
    let mut rest = value;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) => {
                let name = &after[..end];
                out.push_str(&std::env::var(name).unwrap_or_else(|_| format!("%{name}%")));
                rest = &after[end + 1..];
            }
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

#[tauri::command]
pub fn lsp_start(
    app: AppHandle,
    state: State<LspState>,
    id: String,
    command: String,
    args: Vec<String>,
    cwd: Option<String>,
) -> Result<(), String> {
    let mut cmd = hidden_command(&command);
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(dir) = &cwd {
        cmd.current_dir(dir);
    }
    let mut child = cmd.spawn().map_err(|e| format!("{command} 실행 실패: {e}"))?;
    let stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    // Registered before the readers start, so a server that exits at once is removed again.
    state.servers.lock().unwrap().insert(id.clone(), Server { child, stdin });

    // Keep the tail of stderr so a crash can be explained to the user.
    let stderr_tail = std::sync::Arc::new(Mutex::new(String::new()));
    let tail = stderr_tail.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = stderr.read(&mut buf) {
            if n == 0 {
                break;
            }
            let mut t = tail.lock().unwrap();
            t.push_str(&String::from_utf8_lossy(&buf[..n]));
            if t.len() > 8000 {
                let cut = t.len() - 8000;
                let cut = (cut..t.len()).find(|&i| t.is_char_boundary(i)).unwrap_or(t.len());
                t.drain(..cut);
            }
        }
    });

    let rid = id.clone();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        loop {
            let mut length = None;
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => {
                        let stderr = stderr_tail.lock().unwrap().clone();
                        let _ = app.emit("lsp-exit", LspExit { id: rid.clone(), stderr });
                        app.state::<LspState>().servers.lock().unwrap().remove(&rid);
                        return;
                    }
                    Ok(_) => {}
                }
                let header = line.trim_end();
                if header.is_empty() {
                    break;
                }
                if let Some(v) = header.strip_prefix("Content-Length:") {
                    length = v.trim().parse::<usize>().ok();
                }
            }
            let Some(len) = length else { continue };
            let mut body = vec![0u8; len];
            if reader.read_exact(&mut body).is_err() {
                continue;
            }
            let message = String::from_utf8_lossy(&body).into_owned();
            let _ = app.emit("lsp-message", LspMessage { id: rid.clone(), message });
        }
    });

    Ok(())
}

#[tauri::command]
pub fn lsp_send(state: State<LspState>, id: String, message: String) -> Result<(), String> {
    let mut servers = state.servers.lock().unwrap();
    let s = servers.get_mut(&id).ok_or("언어 서버가 실행 중이 아닙니다.")?;
    let frame = format!("Content-Length: {}\r\n\r\n{}", message.len(), message);
    s.stdin
        .write_all(frame.as_bytes())
        .and_then(|_| s.stdin.flush())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn lsp_stop(state: State<LspState>, id: String) -> Result<(), String> {
    if let Some(mut s) = state.servers.lock().unwrap().remove(&id) {
        let _ = s.child.kill();
    }
    Ok(())
}

#[derive(Serialize)]
pub struct CommandOutput {
    success: bool,
    output: String,
}

/// Runs a one-off command (used to install language servers) and returns its combined output.
#[tauri::command]
pub async fn run_command(
    program: String,
    args: Vec<String>,
    cwd: Option<String>,
    env: Option<std::collections::HashMap<String, String>>,
) -> Result<CommandOutput, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut cmd = hidden_command(&program);
        cmd.args(&args).envs(env.unwrap_or_default());
        if let Some(dir) = &cwd {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            cmd.current_dir(dir);
        }
        let out = cmd.output().map_err(|e| format!("{program} 실행 실패: {e}"))?;
        Ok(CommandOutput {
            success: out.status.success(),
            output: format!(
                "{}{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            ),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Where Pado keeps the language servers it installs.
#[tauri::command]
pub fn servers_dir(app: AppHandle) -> Result<String, String> {
    let dir = app
        .path()
        .app_local_data_dir()
        .map_err(|e| e.to_string())?
        .join("servers");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir.to_string_lossy().into_owned())
}
