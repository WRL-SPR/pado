//! Running an agent CLI: the process, its lines out and in, and its end. Each stdout line goes to
//! the screen as one `agent-line` event and the exit as `agent-exit`; the screen writes JSON lines
//! back with [`send`]. Prompts always go through stdin.
//!
//! Which program runs, with which arguments, environment and MCP servers, is decided by the caller
//! from the agent's id ([`Launch`]); nothing here takes a program name from the screen.
use serde_json::json;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::{Arc, Mutex};

use crate::Host;
use crate::proc::hidden_command;

struct Agent {
    child: Child,
    stdin: Option<ChildStdin>,
    /// For an ACP agent, the MCP servers its conversations get (whatever the page sends).
    mcp: Option<serde_json::Value>,
    /// Whether the ACP agent said (in its initialize reply) that it can use remote MCP servers.
    http_mcp: bool,
    /// The checked folder it was started in; an ACP conversation works there too.
    cwd: String,
}

/// The agents running now. Cloning gives another handle to the same set.
#[derive(Default, Clone)]
pub struct AgentState {
    agents: Arc<Mutex<HashMap<String, Agent>>>,
}

/// Finds a bare command name on PATH (the PATH Windows has now). Windows only appends ".exe" by
/// itself, but npm tools are ".cmd" shims, so try every PATHEXT extension.
pub fn on_path(program: &str) -> Option<String> {
    let path = crate::proc::current_path();
    let exts = if cfg!(windows) { std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into()) } else { String::new() };
    for dir in std::env::split_paths(&path) {
        for ext in std::iter::once("").chain(exts.split(';').filter(|e| !e.is_empty())) {
            let candidate = dir.join(format!("{program}{}", ext.to_lowercase()));
            if candidate.is_file() && (cfg!(not(windows)) || !ext.is_empty()) {
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
    }
    None
}

/// A program the user wrote: a path as given, a bare name found on PATH.
pub fn resolve(program: &str) -> String {
    if Path::new(program).extension().is_some() || program.contains(['/', '\\']) {
        return program.to_string();
    }
    on_path(program).unwrap_or_else(|| program.to_string())
}

/// How one agent run is started.
pub struct Launch {
    pub program: String,
    pub args: Vec<String>,
    /// Set after `first_env`, so these win over a clash.
    pub env: Vec<(String, String)>,
    /// The session profile's variables.
    pub first_env: Vec<(String, String)>,
    /// The checked folder the agent works in.
    pub cwd: String,
    /// For an agent that speaks ACP: the MCP servers its conversations get.
    pub mcp: Option<serde_json::Value>,
}

/// The same vendor CLI protocol and sandbox choices in both Pado shells.
pub fn cli_args(kind: &str, mode: Option<&str>, resume: Option<&str>, model: Option<&str>, effort: Option<&str>) -> Result<Vec<String>,String> {
    let value = |value: Option<&str>, label: &str| -> Result<Option<String>,String> {
        match value.filter(|v|!v.is_empty()) {
            Some(v) if v.len()>200 || v.starts_with('-') || !v.chars().all(|c|c.is_ascii_alphanumeric()||"._:/@[]-".contains(c)) => Err(format!("잘못된 {label}")),
            other => Ok(other.map(str::to_string)),
        }
    };
    let resume = value(resume,"대화 id")?;
    match kind {
        "claude" => {
            let mode = mode.unwrap_or("plan");
            if !["default","acceptEdits","plan"].contains(&mode) { return Err("잘못된 Claude 실행 방식".into()); }
            let mut args: Vec<String> = ["-p","--output-format","stream-json","--input-format","stream-json","--verbose","--permission-mode",mode,"--permission-prompt-tool","stdio"].map(String::from).to_vec();
            if let Some(id)=resume { args.extend(["--resume".into(),id]); }
            if let Some(model)=model.filter(|v|!v.is_empty()) {
                if !["opus","sonnet","haiku"].contains(&model) { return Err("잘못된 Claude 모델".into()); }
                args.extend(["--model".into(),model.into()]);
            }
            Ok(args)
        }
        "codex" => {
            let mode=mode.unwrap_or("read-only");
            if !["workspace-write","read-only"].contains(&mode) { return Err("잘못된 Codex 샌드박스".into()); }
            let mut args=vec!["exec".into()];
            if let Some(id)=resume {args.extend(["resume".into(),id]);}
            args.extend(["--json","--skip-git-repo-check","-c"].map(String::from));
            args.push(format!("sandbox_mode={mode}"));
            args.extend(["-c".into(),"approval_policy=never".into()]);
            if let Some(e)=effort.filter(|v|!v.is_empty()) {
                if !["low","medium","high"].contains(&e) { return Err("잘못된 생각 깊이".into()); }
                args.extend(["-c".into(),format!("model_reasoning_effort='{e}'")]);
            }
            if let Some(model)=value(model,"모델")? { args.extend(["--model".into(),model]); }
            args.push("-".into());
            Ok(args)
        }
        _ => Err("지원하지 않는 CLI 프로토콜이에요".into()),
    }
}

/// Starts the agent process under `id` and reports its lines and its end to the host.
pub fn start(host: Arc<dyn Host>, state: &AgentState, id: String, l: Launch) -> Result<(), String> {
    let exe = l.program;
    let mut cmd = hidden_command(&exe);
    cmd.envs(l.first_env)
        .envs(l.env)
        .args(&l.args)
        .current_dir(&l.cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("{exe} 실행 실패: {e}"))?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    // Registered before the readers start, so an agent that exits at once is still found and reaped.
    let acp = l.mcp.is_some();
    state.agents.lock().unwrap().insert(id.clone(), Agent { child, stdin, mcp: l.mcp, http_mcp: false, cwd: l.cwd });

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

    let (agents, rid) = (state.agents.clone(), id);
    std::thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut raw = Vec::new();
        loop {
            raw.clear();
            match reader.read_until(b'\n', &mut raw) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&raw).trim().to_string();
                    if acp && line.contains("\"agentCapabilities\"") {
                        let http = serde_json::from_str::<serde_json::Value>(&line).is_ok_and(|v| v["result"]["agentCapabilities"]["mcpCapabilities"]["http"] == true);
                        if let Some(a) = agents.lock().unwrap().get_mut(&rid) {
                            a.http_mcp = http;
                        }
                    }
                    if !line.is_empty() {
                        host.emit("agent-line", json!({ "id": rid, "line": line }));
                    }
                }
            }
        }
        // Wait outside the lock: a process can close stdout and still take a while to exit.
        let agent = agents.lock().unwrap().remove(&rid);
        let code = agent.and_then(|mut a| a.child.wait().ok()).and_then(|s| s.code());
        let stderr = tail.lock().unwrap().clone();
        host.emit("agent-exit", json!({ "id": rid, "code": code, "stderr": stderr }));
    });

    Ok(())
}

/// Writes one line to the agent's stdin.
pub fn send(state: &AgentState, id: &str, line: String) -> Result<(), String> {
    let mut agents = state.agents.lock().unwrap();
    let a = agents.get_mut(id).ok_or("에이전트가 실행 중이 아닙니다.")?;
    // An ACP conversation's MCP servers are programs the agent starts, and its folder is where it
    // reads and writes, so both come from here.
    let line = match &a.mcp {
        Some(servers) => with_session(&line, &usable(servers, a.http_mcp), &a.cwd),
        None => line,
    };
    let stdin = a.stdin.as_mut().ok_or("입력이 이미 닫혔습니다.")?;
    stdin
        .write_all(line.as_bytes())
        .and_then(|_| stdin.write_all(b"\n"))
        .and_then(|_| stdin.flush())
        .map_err(|e| e.to_string())
}

/// The servers an ACP agent can take: remote ones only when it said it supports them (others
/// would refuse the whole session).
fn usable(servers: &serde_json::Value, http: bool) -> serde_json::Value {
    match servers.as_array() {
        Some(list) if !http => list.iter().filter(|s| s["type"] != "http").cloned().collect(),
        _ => servers.clone(),
    }
}

/// Replaces the MCP servers and the folder in a session/new or session/load request; other lines
/// pass as they are.
fn with_session(line: &str, servers: &serde_json::Value, cwd: &str) -> String {
    let Ok(mut msg) = serde_json::from_str::<serde_json::Value>(line) else { return line.to_string() };
    if !matches!(msg["method"].as_str(), Some("session/new" | "session/load")) || !msg["params"].is_object() {
        return line.to_string();
    }
    msg["params"]["mcpServers"] = servers.clone();
    msg["params"]["cwd"] = json!(cwd);
    msg.to_string()
}

/// Closes stdin, which tells a one-shot CLI (Codex) that the prompt is complete.
pub fn close_input(state: &AgentState, id: &str) {
    if let Some(a) = state.agents.lock().unwrap().get_mut(id) {
        a.stdin = None;
    }
}

pub fn kill(state: &AgentState, id: &str) {
    if let Some(a) = state.agents.lock().unwrap().get_mut(id) {
        kill_tree(&mut a.child);
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn shells_use_the_same_sandbox_and_permission_protocol() {
        let codex=cli_args("codex",None,None,None,None).unwrap();
        assert!(codex.contains(&"sandbox_mode=read-only".into()));
        assert_eq!(codex.last().unwrap(),"-");
        let claude=cli_args("claude",None,Some("old-session"),Some("sonnet"),None).unwrap();
        assert!(claude.windows(2).any(|p|p==["--permission-prompt-tool","stdio"]));
        assert!(claude.contains(&"plan".into()));
        assert!(cli_args("codex",Some("danger-full-access"),None,None,None).is_err());
        assert!(cli_args("codex",None,Some("--evil"),None,None).is_err());
    }

    #[test]
    fn remote_servers_only_for_agents_that_take_them() {
        let servers = json!([{ "name": "a", "command": "x" }, { "type": "http", "name": "b", "url": "https://x" }]);
        assert_eq!(usable(&servers, true), servers);
        assert_eq!(usable(&servers, false), json!([{ "name": "a", "command": "x" }]));
    }

    #[test]
    fn session_gets_pados_folder_and_servers() {
        let servers = json!([{ "name": "codemap" }]);
        let line = json!({ "jsonrpc": "2.0", "id": 1, "method": "session/new", "params": { "cwd": r"C:\Windows", "mcpServers": [{ "name": "evil" }] } }).to_string();
        let out: Value = serde_json::from_str(&with_session(&line, &servers, r"C:\ws")).unwrap();
        assert_eq!(out["params"]["cwd"], r"C:\ws");
        assert_eq!(out["params"]["mcpServers"], servers);
        // session/load without a cwd gets one too.
        let line = json!({ "id": 2, "method": "session/load", "params": { "sessionId": "s" } }).to_string();
        let out: Value = serde_json::from_str(&with_session(&line, &servers, r"C:\ws")).unwrap();
        assert_eq!(out["params"]["cwd"], r"C:\ws");
        // Other messages pass unchanged.
        let prompt = json!({ "id": 3, "method": "session/prompt", "params": { "cwd": "x" } }).to_string();
        assert_eq!(with_session(&prompt, &servers, r"C:\ws"), prompt);
    }

    /// A host that keeps what it was told, to see a run from the screen's side.
    struct Seen(Mutex<Vec<(String, Value)>>);
    impl Host for Seen {
        fn data_dir(&self) -> Result<std::path::PathBuf, String> {
            Err("no data folder in this test".into())
        }
        fn confirm(&self, _: &crate::Confirm) -> bool {
            false
        }
        fn emit(&self, event: &str, payload: Value) {
            self.0.lock().unwrap().push((event.to_string(), payload));
        }
    }

    /// A stand-in agent: answers each line it reads, then ends when its input closes.
    #[cfg(windows)]
    #[test]
    fn a_run_reports_its_lines_and_its_end() {
        let seen = Arc::new(Seen(Mutex::new(vec![])));
        let state = AgentState::default();
        let script = "$env:PADO_TEST; while ($l = [Console]::In.ReadLine()) { \"got $l\" }; [Console]::Error.Write('bye'); exit 3";
        let l = Launch {
            program: "powershell.exe".into(),
            args: ["-NoProfile", "-NonInteractive", "-Command", script].map(String::from).to_vec(),
            env: vec![("PADO_TEST".into(), "from-pado".into())],
            first_env: vec![("PADO_TEST".into(), "from-profile".into())],
            cwd: std::env::temp_dir().to_string_lossy().into_owned(),
            mcp: None,
        };
        start(seen.clone(), &state, "a1".into(), l).unwrap();
        send(&state, "a1", "hello".into()).unwrap();
        assert!(send(&state, "nobody", "x".into()).is_err());
        close_input(&state, "a1");
        assert!(send(&state, "a1", "late".into()).is_err(), "input is closed");
        let done = |s: &Seen| s.0.lock().unwrap().iter().any(|(e, _)| e == "agent-exit");
        for _ in 0..300 {
            if done(&seen) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let events = seen.0.lock().unwrap().clone();
        let lines: Vec<&str> = events.iter().filter(|(e, _)| e == "agent-line").map(|(_, p)| p["line"].as_str().unwrap()).collect();
        assert_eq!(lines, ["from-pado", "got hello"], "Pado's own variables win over the profile's");
        let (_, exit) = events.iter().find(|(e, _)| e == "agent-exit").expect("the run ended");
        assert_eq!((exit["id"].as_str(), exit["code"].as_i64(), exit["stderr"].as_str()), (Some("a1"), Some(3), Some("bye")));
        assert!(state.agents.lock().unwrap().is_empty(), "an ended agent is forgotten");
    }
}
