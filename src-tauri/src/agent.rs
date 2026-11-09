//! Runs the vendors' agent CLIs (Claude Code, Codex) headless with JSON-line output, so the
//! webview can draw the conversation itself. Each stdout line is emitted as one `agent-line`
//! event; the webview writes JSON lines back with `agent_send`. Besides those two, agents that
//! speak ACP (Agent Client Protocol: Antigravity, OpenCode, commands the user registered) run the
//! same way. The page names an agent by id; the program, arguments, environment and MCP servers
//! are decided here, so a compromised page can't start a program of its choosing. Prompts always
//! go through stdin.
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::lsp::hidden_command;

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

/// Finds a bare command name on PATH (the PATH Windows has now). Windows only appends ".exe" by
/// itself, but npm tools are ".cmd" shims, so try every PATHEXT extension.
fn on_path(program: &str) -> Option<String> {
    let path = crate::lsp::current_path();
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
fn resolve(program: &str) -> String {
    if Path::new(program).extension().is_some() || program.contains(['/', '\\']) {
        return program.to_string();
    }
    on_path(program).unwrap_or_else(|| program.to_string())
}

/// What the page may choose about a run. The program, its other arguments and its environment are
/// decided here, from the agent's id.
#[derive(Deserialize, Default)]
pub struct StartOptions {
    mode: Option<String>,
    /// The conversation to continue.
    resume: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    /// Whether to hand the agent the code map's MCP server.
    #[serde(default)]
    codemap: bool,
    /// Whether to let the agent drive the task's browser (Playwright MCP).
    #[serde(default)]
    browser: bool,
    /// Whether to hand the agent GitHub's MCP server, and whether it may write (else read-only).
    #[serde(default)]
    github: bool,
    #[serde(default)]
    github_write: bool,
    /// Whether to hand the agent the library docs lookup (Context7).
    #[serde(default)]
    docs: bool,
    /// Whether to hand the agent Pado's memory store (memory.rs).
    #[serde(default)]
    memory: bool,
    /// The session profile whose environment variables the agent gets (profiles.rs). Only its id
    /// comes from the page; the values are read here.
    #[serde(default)]
    profile: Option<String>,
    /// The folder and agent id the run is for; set here, never by the page.
    #[serde(skip)]
    cwd: String,
    #[serde(skip)]
    agent: String,
    /// The task space the run belongs to; set here, never by the page.
    #[serde(skip)]
    space: Option<String>,
}

struct Launch {
    program: String,
    args: Vec<String>,
    env: Vec<(String, String)>,
    acp: bool,
}

/// A value that becomes one argument: never an option of its own.
fn plain(v: &Option<String>, what: &str) -> Result<Option<String>, String> {
    match v.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) if s.len() <= 200 && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || "._:/@[]-".contains(c)) => Ok(Some(s.into())),
        Some(s) => Err(format!("잘못된 {what}: {s}")),
    }
}

fn one_of(v: &Option<String>, allowed: &[&str], what: &str) -> Result<Option<String>, String> {
    match v.as_deref().filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) if allowed.contains(&s) => Ok(Some(s.into())),
        Some(s) => Err(format!("잘못된 {what}: {s}")),
    }
}

/// OpenCode as installed, or fetched by npx on first use.
fn opencode() -> (String, Vec<String>) {
    match on_path("opencode") {
        Some(p) => (p, vec!["acp".into()]),
        None => (resolve("npx"), ["-y", "opencode-ai", "acp"].map(String::from).to_vec()),
    }
}

/// OpenCode (1.19) keeps a Copilot sign-in but leaves the provider out until the config names its
/// models. Named from OpenCode's own model catalog (no credentials). GPT-4.1 works on every plan.
fn copilot_env() -> String {
    let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default();
    let catalog: serde_json::Value = std::fs::read_to_string(Path::new(&home).join(".cache").join("opencode").join("models.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let mut models = serde_json::Map::new();
    models.insert("gpt-4.1".into(), json!({}));
    if let Some(m) = catalog["github-copilot"]["models"].as_object() {
        for id in m.keys() {
            models.insert(id.clone(), json!({}));
        }
    }
    json!({ "provider": { "github-copilot": { "models": models } } }).to_string()
}

/// Points OpenCode at a local OpenAI-style server.
fn local_env(provider: &str, name: &str, url: &str, model: &str) -> String {
    json!({
        "provider": { provider: { "npm": "@ai-sdk/openai-compatible", "name": name, "options": { "baseURL": url }, "models": { model: { "name": model } } } },
        "model": format!("{provider}/{model}"),
    })
    .to_string()
}

fn launch(app: &AppHandle, agent: &str, o: &StartOptions) -> Result<Launch, String> {
    let acp = |(program, args): (String, Vec<String>), env: Vec<(String, String)>| Launch { program, args, env, acp: true };
    let resume = plain(&o.resume, "대화 id")?;
    Ok(match agent {
        "claude" => {
            let mode = one_of(&o.mode, &["default", "acceptEdits", "plan"], "방식")?.unwrap_or("default".into());
            let mut args: Vec<String> = ["-p", "--output-format", "stream-json", "--input-format", "stream-json", "--verbose", "--permission-mode", &mode, "--permission-prompt-tool", "stdio"]
                .map(String::from)
                .to_vec();
            if let Some(r) = resume {
                args.extend(["--resume".into(), r]);
            }
            if let Some(m) = one_of(&o.model, &["opus", "sonnet", "haiku"], "모델")? {
                args.extend(["--model".into(), m]);
            }
            // MCP servers registered in Pado come on top of the user's own Claude Code settings.
            let (mcp, env) = claude_mcp_args(app, o)?;
            args.extend(mcp);
            // The task's browser asks through the verification gate, only for risky actions; Claude
            // Code's own card for every browser tool would ask twice.
            if o.browser {
                args.extend(["--allowedTools".into(), "mcp__browser".into()]);
            }
            // npm installs these as .cmd shims on Windows; Rust runs .cmd files through cmd.exe safely.
            Launch { program: if cfg!(windows) { "claude.cmd".into() } else { "claude".into() }, args, env, acp: false }
        }
        "codex" => {
            let mode = one_of(&o.mode, &["workspace-write", "read-only"], "방식")?.unwrap_or("workspace-write".into());
            let mut args = vec!["exec".to_string()];
            if let Some(r) = resume {
                args.extend(["resume".into(), r]);
            }
            // The sandbox holds (read-only, or writes only in the folder; checked on Windows too), and
            // "never" means a blocked command is never re-run outside it.
            args.extend(["--json", "--skip-git-repo-check", "-c"].map(String::from));
            args.push(format!("sandbox_mode={mode}"));
            args.extend(["-c".into(), "approval_policy=never".into()]);
            if let Some(e) = one_of(&o.effort, &["low", "medium", "high"], "생각 깊이")? {
                args.extend(["-c".into(), format!("model_reasoning_effort='{e}'")]);
            }
            let (mcp, env) = codex_mcp_args(app, o);
            args.extend(mcp);
            args.push("-".into());
            Launch { program: if cfg!(windows) { "codex.cmd".into() } else { "codex".into() }, args, env, acp: false }
        }
        // Google's subscription agent (Gemini CLI's successor).
        "antigravity" => acp((resolve("agy"), vec!["acp".into()]), vec![]),
        "opencode" => acp(opencode(), vec![]),
        "copilot" => acp(opencode(), vec![("OPENCODE_CONFIG_CONTENT".into(), copilot_env())]),
        "ollama" | "lmstudio" => {
            let model = o.model.as_deref().map(str::trim).filter(|m| !m.is_empty() && m.len() <= 200).ok_or("로컬 모델을 골라 주세요")?;
            let (name, url) = if agent == "ollama" { ("Ollama", "http://localhost:11434/v1") } else { ("LM Studio", "http://localhost:1234/v1") };
            acp(opencode(), vec![("OPENCODE_CONFIG_CONTENT".into(), local_env(agent, name, url, model))])
        }
        custom => {
            let entry = crate::registry::load(app).custom.into_iter().find(|c| c.id == custom).ok_or(format!("알 수 없는 에이전트: {custom}"))?;
            let mut parts = crate::registry::split_command(&entry.command).into_iter();
            let program = parts.next().ok_or("실행할 명령이 비어 있어요.")?;
            acp((resolve(&program), parts.collect()), vec![])
        }
    })
}

/// The pinned Playwright MCP release (Apache-2.0) that drives the agents' browser.
const PLAYWRIGHT_MCP: &str = "@playwright/mcp@0.0.83";

/// Where a task space keeps its browser: a profile of its own, never the user's, deleted with the
/// space (see space.rs).
pub fn browser_dir(app: &AppHandle, space: Option<&str>) -> Result<std::path::PathBuf, String> {
    Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("browser").join(space.unwrap_or("shared")))
}

/// The task's browser as an MCP server: Playwright MCP attached to Pado's own browser for this
/// task (browser.rs), so the user sees what the agent does in Pado. Tools a page registers for
/// agents (WebMCP) are off, so a page can't hand the agent instructions dressed as tools.
fn browser_server(app: &AppHandle, o: &StartOptions) -> Result<crate::registry::McpServer, String> {
    let space = o.space.as_deref().ok_or("작업 공간 밖에서는 브라우저를 쓸 수 없어요")?;
    let port = crate::browser::ensure(app, space)?;
    let dir = browser_dir(app, Some(space))?;
    let mut args: Vec<String> = vec!["-y".into(), PLAYWRIGHT_MCP.into(), "--no-webmcp".into()];
    args.extend(["--cdp-endpoint".into(), format!("http://127.0.0.1:{port}")]);
    args.extend(["--output-dir".into(), dir.join("output").to_string_lossy().into_owned()]);
    // Agents start MCP servers without a shell, and npx is a .cmd file on Windows.
    let (command, args) = if cfg!(windows) { ("cmd".to_string(), ["/c".to_string(), "npx".to_string()].into_iter().chain(args).collect()) } else { ("npx".to_string(), args) };
    // Behind the verification gate's relay (gate.rs), which holds risky actions until the user
    // answers in the task. The port and token reach it like secrets: never in a file or command line.
    let (port, token) = crate::gate::ensure(app)?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?.to_string_lossy().into_owned();
    let args = ["--mcp-gate".to_string(), "--space".into(), space.to_string(), "--".into(), command].into_iter().chain(args).collect();
    Ok(crate::registry::McpServer {
        id: "pado-browser".into(),
        name: "browser".into(),
        command: exe,
        args,
        enabled: true,
        given: vec![("PADO_GATE_PORT".into(), port.to_string()), ("PADO_GATE_TOKEN".into(), token)],
        // With memory on, the relay tells the agent when a site it opens has notes.
        env: if o.memory { [("PADO_MEMORY_DIR".to_string(), crate::memory::dir(app)?.to_string_lossy().into_owned())].into() } else { Default::default() },
        ..Default::default()
    })
}

/// Library docs lookup (Context7): current documentation for the libraries in use, so code isn't
/// written against an old API. Pinned like the browser; without a key, at the free rate limit.
const CONTEXT7_MCP: &str = "@upstash/context7-mcp@4.4.4";

fn docs_server() -> crate::registry::McpServer {
    let args: Vec<String> = vec!["-y".into(), CONTEXT7_MCP.into()];
    let (command, args) = if cfg!(windows) { ("cmd".to_string(), ["/c".to_string(), "npx".to_string()].into_iter().chain(args).collect()) } else { ("npx".to_string(), args) };
    crate::registry::McpServer { id: "pado-docs".into(), name: "docs".into(), command, args, enabled: true, ..Default::default() }
}

/// Pado's memory store for this run: notes of its project (the repository, shared by task copies),
/// its task, sites and general ones (memory.rs).
fn memory_server(app: &AppHandle, o: &StartOptions) -> Result<crate::registry::McpServer, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?.to_string_lossy().into_owned();
    let env = [
        ("PADO_MEMORY_DIR".to_string(), crate::memory::dir(app)?.to_string_lossy().into_owned()),
        ("PADO_MEMORY_PROJECT".to_string(), crate::gate::project_key(&o.cwd)),
        ("PADO_MEMORY_TASK".to_string(), o.space.clone().unwrap_or_default()),
        ("PADO_MEMORY_AGENT".to_string(), o.agent.clone()),
    ];
    Ok(crate::registry::McpServer { id: "pado-memory".into(), name: "memory".into(), command: exe, args: vec!["--mcp-memory".into()], env: env.into(), enabled: true, ..Default::default() })
}

/// The registered servers that are on, plus Pado's own (the code map while it is on and
/// installed, the task's browser while it is on), each under a key every agent accepts
/// (letters, digits, - and _), made unique.
fn mcp_servers(app: &AppHandle, o: &StartOptions) -> Vec<(String, crate::registry::McpServer)> {
    let mut list = Vec::new();
    if o.codemap {
        if let Ok(c) = crate::tools::codemap_server(app) {
            list.push(c);
        }
    }
    if o.browser {
        if let Ok(b) = browser_server(app, o) {
            list.push(b);
        }
    }
    if o.github {
        if let Ok(g) = crate::tools::github_server(app, o.github_write) {
            list.push(g);
        }
    }
    if o.docs {
        list.push(docs_server());
    }
    if o.memory {
        if let Ok(m) = memory_server(app, o) {
            list.push(m);
        }
    }
    list.extend(crate::registry::load(app).mcp.into_iter().filter(|m| m.enabled && !(m.command.is_empty() && m.url.is_empty())));
    let mut used = std::collections::HashSet::new();
    list.into_iter()
        .map(|s| {
            let base: String = s.name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
            let base = match base.trim_matches('_') {
                "" => s.id.clone(),
                b => b.to_string(),
            };
            let mut key = base.clone();
            let mut n = 2;
            while !used.insert(key.clone()) {
                key = format!("{base}_{n}");
                n += 1;
            }
            (key, s)
        })
        .collect()
}

/// The agent process's variable that carries one secret, unique per server.
fn secret_var(key: &str, name: &str) -> String {
    let clean = |s: &str| s.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect::<String>();
    format!("PADO_MCP_{}__{}", clean(key), clean(name))
}

/// Claude Code reads extra servers from a file given to --mcp-config. A file rather than inline JSON,
/// because on Windows the CLI is a .cmd shim and JSON on its command line does not survive cmd.exe.
/// Secrets stay out of the file: it names `${PADO_MCP_…}`, which Claude Code fills from its own
/// environment, set here.
fn claude_mcp_args(app: &AppHandle, o: &StartOptions) -> Result<(Vec<String>, Vec<(String, String)>), String> {
    let servers = mcp_servers(app, o);
    if servers.is_empty() {
        return Ok((vec![], vec![]));
    }
    let mut env = Vec::new();
    let mut config = serde_json::Map::new();
    for (k, s) in servers {
        let mut values = if s.url.is_empty() { s.env.clone() } else { s.headers.clone() };
        for (name, value) in s.secret_values() {
            let var = secret_var(&k, &name);
            values.insert(name, format!("${{{var}}}"));
            env.push((var, value));
        }
        let entry = if s.url.is_empty() {
            json!({ "command": s.command, "args": s.args, "env": values })
        } else {
            json!({ "type": "http", "url": s.url, "headers": values })
        };
        config.insert(k, entry);
    }
    let dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("mcp");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // One file per task: each task's browser has its own profile.
    let path = dir.join(format!("claude-mcp-{}.json", o.space.as_deref().unwrap_or("shared")));
    std::fs::write(&path, serde_json::to_string_pretty(&json!({ "mcpServers": config })).unwrap_or_default()).map_err(|e| e.to_string())?;
    Ok((vec!["--mcp-config".into(), path.to_string_lossy().into_owned()], env))
}

/// A TOML string for a Codex -c override. Codex runs through a .cmd shim on Windows, where cmd.exe
/// strips double quotes, so literal (single-quoted) strings are used whenever the value allows it.
fn toml(v: &str) -> String {
    if v.contains(['\'', '\r', '\n']) {
        serde_json::to_string(v).unwrap_or_default()
    } else {
        format!("'{v}'")
    }
}

/// Codex takes config overrides as TOML values. Secrets are not put on its command line (anyone on
/// the computer can read that): Codex is told which of its own environment variables to pass on.
fn codex_mcp_args(app: &AppHandle, o: &StartOptions) -> (Vec<String>, Vec<(String, String)>) {
    let mut out = Vec::new();
    let mut env = Vec::new();
    for (key, s) in mcp_servers(app, o) {
        let secrets = s.secret_values();
        if s.url.is_empty() {
            out.extend(["-c".into(), format!("mcp_servers.{key}.command={}", toml(&s.command))]);
            out.extend(["-c".into(), format!("mcp_servers.{key}.args=[{}]", s.args.iter().map(|a| toml(a)).collect::<Vec<_>>().join(","))]);
            for (k, v) in &s.env {
                out.extend(["-c".into(), format!("mcp_servers.{key}.env.{k}={}", toml(v))]);
            }
            // Passed on under their own names, which is how Codex forwards them.
            if !secrets.is_empty() {
                out.extend(["-c".into(), format!("mcp_servers.{key}.env_vars=[{}]", secrets.iter().map(|(k, _)| toml(k)).collect::<Vec<_>>().join(","))]);
                env.extend(secrets);
            }
        } else {
            out.extend(["-c".into(), format!("mcp_servers.{key}.url={}", toml(&s.url))]);
            for (h, v) in &s.headers {
                out.extend(["-c".into(), format!("mcp_servers.{key}.http_headers.{h}={}", toml(v))]);
            }
            for (h, v) in secrets {
                let var = secret_var(&key, &h);
                out.extend(["-c".into(), format!("mcp_servers.{key}.env_http_headers.{h}={}", toml(&var))]);
                env.push((var, v));
            }
        }
        // Pado runs Codex with approval "never" (it can't be asked mid-run), which otherwise
        // refuses every MCP tool call. These servers are Pado's own or ones the user confirmed
        // when registering them, so their tools may run.
        out.extend(["-c".into(), format!("mcp_servers.{key}.default_tools_approval_mode='approve'")]);
    }
    (out, env)
}

/// For ACP session/new and session/load, which go over the agent's stdin, so secret values are put
/// in as they are. Remote servers are marked so they can be left out for an agent that can't use them.
fn acp_mcp_servers(app: &AppHandle, o: &StartOptions) -> serde_json::Value {
    mcp_servers(app, o)
        .into_iter()
        .map(|(key, s)| {
            let mut values = if s.url.is_empty() { s.env.clone() } else { s.headers.clone() };
            values.extend(s.secret_values());
            let pairs: Vec<_> = values.iter().map(|(name, value)| json!({ "name": name, "value": value })).collect();
            if s.url.is_empty() {
                json!({ "name": key, "command": s.command, "args": s.args, "env": pairs })
            } else {
                json!({ "type": "http", "name": key, "url": s.url, "headers": pairs })
            }
        })
        .collect()
}

/// Starts agent `agent` (an id: "claude", "codex", "opencode", a registered custom agent, ...).
// Async, so off the main thread: starting the task's browser (browser.rs) waits for it.
#[tauri::command]
pub async fn agent_start(
    app: AppHandle,
    state: State<'_, AgentState>,
    workspaces: State<'_, crate::fs::Workspaces>,
    id: String,
    agent: String,
    cwd: String,
    options: Option<StartOptions>,
    space: Option<String>,
) -> Result<(), String> {
    // A task's agent runs in the task's space (and is stopped with it).
    let cwd = match &space {
        Some(s) => crate::space::join(&app, s, &id, false)?,
        None => cwd,
    };
    // The open folder, or a task's own copy of it.
    if crate::fs::check_place(&app, &workspaces, &cwd).is_err() {
        return Err("열린 폴더에서만 에이전트를 시작할 수 있어요.".into());
    }
    let mut options = options.unwrap_or_default();
    options.space = space.clone();
    options.cwd = cwd.clone();
    options.agent = agent.clone();
    let l = launch(&app, &agent, &options)?;
    let exe = l.program;
    let mcp = l.acp.then(|| acp_mcp_servers(&app, &options));
    // The profile's variables first, so Pado's own (MCP secrets, configs) win over a clash.
    let profile_env = match &options.profile {
        Some(p) => crate::profiles::env_of(&app, p)?,
        None => vec![],
    };
    let mut cmd = hidden_command(&exe);
    cmd.envs(profile_env)
        .envs(l.env)
        .args(&l.args)
        .current_dir(&cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("{exe} 실행 실패: {e}"))?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    // Registered before the readers start, so an agent that exits at once is still found and reaped.
    let acp = mcp.is_some();
    state.agents.lock().unwrap().insert(id.clone(), Agent { child, stdin, mcp, http_mcp: false, cwd });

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
                    if acp && line.contains("\"agentCapabilities\"") {
                        let http = serde_json::from_str::<serde_json::Value>(&line).is_ok_and(|v| v["result"]["agentCapabilities"]["mcpCapabilities"]["http"] == true);
                        if let Some(a) = app.state::<AgentState>().agents.lock().unwrap().get_mut(&rid) {
                            a.http_mcp = http;
                        }
                    }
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

#[cfg(test)]
mod tests {
    use super::{secret_var, usable, with_session};
    use serde_json::{json, Value};

    #[test]
    fn remote_servers_only_for_agents_that_take_them() {
        let servers = json!([{ "name": "a", "command": "x" }, { "type": "http", "name": "b", "url": "https://x" }]);
        assert_eq!(usable(&servers, true), servers);
        assert_eq!(usable(&servers, false), json!([{ "name": "a", "command": "x" }]));
        assert_eq!(secret_var("my-server", "X-Api-Key"), "PADO_MCP_MY_SERVER__X_API_KEY");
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
    kill(&state, &id);
    Ok(())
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
