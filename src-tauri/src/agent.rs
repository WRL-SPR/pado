//! Runs the vendors' agent CLIs (Claude Code, Codex) headless with JSON-line output, so the
//! webview can draw the conversation itself. Each stdout line is emitted as one `agent-line`
//! event; the webview writes JSON lines back with `agent_send`. Besides those two, any agent
//! that speaks ACP (Agent Client Protocol: Gemini CLI, OpenCode, adapters, custom commands) runs
//! as kind "acp" with the program the user configured. Prompts always go through stdin.
use serde::Serialize;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::lsp::hidden_command;

struct Agent {
    child: Child,
    stdin: Option<ChildStdin>,
}

#[derive(Default)]
pub struct AgentState {
    agents: Mutex<HashMap<String, Agent>>,
}

#[derive(Clone, Serialize)]
struct AgentLine {
    id: String,
    line: String,
}

#[derive(Clone, Serialize)]
struct AgentExit {
    id: String,
    code: Option<i32>,
    stderr: String,
}

fn program(kind: &str, custom: Option<String>) -> Result<String, String> {
    if kind == "acp" {
        let p = custom.filter(|p| !p.trim().is_empty()).ok_or("실행할 명령이 비어 있어요.")?;
        return Ok(resolve(p.trim()));
    }
    // npm installs these as .cmd shims on Windows; Rust runs .cmd files through cmd.exe safely.
    match (kind, cfg!(windows)) {
        ("claude", true) => Ok("claude.cmd".into()),
        ("claude", false) => Ok("claude".into()),
        ("codex", true) => Ok("codex.cmd".into()),
        ("codex", false) => Ok("codex".into()),
        _ => Err(format!("알 수 없는 에이전트: {kind}")),
    }
}

/// Finds a bare command name on PATH. Windows only appends ".exe" by itself, but npm tools are
/// ".cmd" shims, so try every PATHEXT extension.
fn resolve(program: &str) -> String {
    if !cfg!(windows) || std::path::Path::new(program).extension().is_some() || program.contains(['/', '\\']) {
        return program.to_string();
    }
    let exts = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    let path = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path) {
        for ext in exts.split(';').filter(|e| !e.is_empty()) {
            let candidate = dir.join(format!("{program}{}", ext.to_lowercase()));
            if candidate.is_file() {
                return candidate.to_string_lossy().into_owned();
            }
        }
    }
    program.to_string()
}

#[tauri::command]
pub fn agent_start(
    app: AppHandle,
    state: State<AgentState>,
    id: String,
    kind: String,
    args: Vec<String>,
    cwd: String,
    program: Option<String>,
    env: Option<HashMap<String, String>>,
) -> Result<(), String> {
    let exe = self::program(&kind, program)?;
    let mut cmd = hidden_command(&exe);
    cmd.envs(env.unwrap_or_default())
        .args(&args)
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("{exe} 실행 실패: {e}"))?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    // Registered before the readers start, so an agent that exits at once is still found and reaped.
    state.agents.lock().unwrap().insert(id.clone(), Agent { child, stdin });

    let tail = Arc::new(Mutex::new(String::new()));
    let tail_w = tail.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = stderr.read(&mut buf) {
            if n == 0 {
                break;
            }
            let mut t = tail_w.lock().unwrap();
            t.push_str(&String::from_utf8_lossy(&buf[..n]));
            if t.len() > 4000 {
                let cut = t.len() - 4000;
                let cut = (cut..t.len()).find(|&i| t.is_char_boundary(i)).unwrap_or(t.len());
                t.drain(..cut);
            }
        }
    });

    let rid = id.clone();
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut raw = Vec::new();
        loop {
            raw.clear();
            match reader.read_until(b'\n', &mut raw) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&raw).trim().to_string();
                    if !line.is_empty() {
                        let _ = app.emit("agent-line", AgentLine { id: rid.clone(), line });
                    }
                }
            }
        }
        // Wait outside the lock: a process can close stdout and still take a while to exit.
        let agent = app.state::<AgentState>().agents.lock().unwrap().remove(&rid);
        let code = agent.and_then(|mut a| a.child.wait().ok()).and_then(|s| s.code());
        let stderr = tail.lock().unwrap().clone();
        let _ = app.emit("agent-exit", AgentExit { id: rid, code, stderr });
    });

    Ok(())
}

/// Writes one line to the agent's stdin.
#[tauri::command]
pub fn agent_send(state: State<AgentState>, id: String, line: String) -> Result<(), String> {
    let mut agents = state.agents.lock().unwrap();
    let a = agents.get_mut(&id).ok_or("에이전트가 실행 중이 아닙니다.")?;
    let stdin = a.stdin.as_mut().ok_or("입력이 이미 닫혔습니다.")?;
    stdin
        .write_all(line.as_bytes())
        .and_then(|_| stdin.write_all(b"\n"))
        .and_then(|_| stdin.flush())
        .map_err(|e| e.to_string())
}

/// Closes stdin, which tells a one-shot CLI (Codex) that the prompt is complete.
#[tauri::command]
pub fn agent_close_input(state: State<AgentState>, id: String) -> Result<(), String> {
    if let Some(a) = state.agents.lock().unwrap().get_mut(&id) {
        a.stdin = None;
    }
    Ok(())
}

#[tauri::command]
pub fn agent_kill(state: State<AgentState>, id: String) -> Result<(), String> {
    if let Some(a) = state.agents.lock().unwrap().get_mut(&id) {
        kill_tree(&mut a.child);
    }
    Ok(())
}

/// The CLI runs under cmd.exe on Windows, so kill the whole tree, not just the shim.
fn kill_tree(child: &mut Child) {
    #[cfg(windows)]
    {
        let _ = hidden_command("taskkill")
            .args(["/PID", &child.id().to_string(), "/T", "/F"])
            .output();
    }
    let _ = child.kill();
}
