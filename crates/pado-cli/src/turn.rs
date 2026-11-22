//! One agent turn without a window: the vendor's own CLI started as the app starts it
//! (`agent::cli_args`), the prompt sent, its lines read until it ends. Nobody is there to answer
//! a permission request, so every one is declined (as `DirHost` declines every question) and kept
//! for the report.
use pado_core::agent::{self, AgentState, Launch};
use pado_core::{Confirm, Host};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What the agent is told when it asks for a permission.
pub const DENIED: &str = "pado-cli는 화면 없이 돌아서 권한 요청에 답할 사람이 없어요. 이 요청은 거절했어요. 권한 없이 할 수 있는 만큼만 하고, 못 한 것은 답에 적어 주세요.";
/// How much of an agent's text or a request's input the report keeps.
const KEPT: usize = 4000;
const INPUT_KEPT: usize = 500;
/// The most declined requests the report lists; past it they are only counted.
const DENIED_LISTED: usize = 50;

/// A host with a data folder and no screen whose events come back to the caller.
struct Events {
    data: PathBuf,
    sent: Mutex<Sender<(String, Value)>>,
}

impl Host for Events {
    fn data_dir(&self) -> Result<PathBuf, String> {
        Ok(self.data.clone())
    }
    fn confirm(&self, _: &Confirm) -> bool {
        false
    }
    fn emit(&self, event: &str, payload: Value) {
        let _ = self.sent.lock().unwrap().send((event.to_string(), payload));
    }
}

/// How the turn went.
#[derive(Debug, Default)]
pub struct Outcome {
    pub agent: String,
    pub model: Option<String>,
    pub seconds: u64,
    /// Input, output and cached-input tokens, when the agent said.
    pub tokens: Option<(u64, u64, u64)>,
    /// What it said last.
    pub reply: Option<String>,
    pub session: Option<String>,
    pub exit_code: Option<i32>,
    /// What went wrong, in the agent's words.
    pub error: Option<String>,
    pub timed_out: bool,
    /// The error says a usage limit was reached.
    pub limit: bool,
    /// The permission requests declined: the tool and what it was for.
    pub denied: Vec<Value>,
    pub denied_count: usize,
}

impl Outcome {
    pub fn to_json(&self) -> Value {
        json!({
            "id": self.agent,
            "model": self.model,
            "seconds": self.seconds,
            "tokens": self.tokens.map(|(input, output, cached)| json!({"input": input, "output": output, "cached": cached})),
            "reply": self.reply,
            "session": self.session,
            "exit_code": self.exit_code,
            "error": self.error,
            "timed_out": self.timed_out,
            "limit": self.limit,
        })
    }

    /// Adds a turn's token counts: Codex counts cached input inside its input, Claude apart
    /// (as the app's `add_usage`).
    fn add_usage(&mut self, usage: &Value) {
        let n = |key: &str| usage[key].as_u64().unwrap_or(0);
        let inside = n("cached_input_tokens");
        let input = (n("input_tokens") + n("cache_creation_input_tokens")).saturating_sub(inside);
        let (output, cached) = (n("output_tokens"), n("cache_read_input_tokens") + inside);
        if input + output + cached == 0 {
            return;
        }
        let (a, b, c) = self.tokens.unwrap_or_default();
        self.tokens = Some((a + input, b + output, c + cached));
    }

    fn fail(&mut self, text: String) {
        if !text.trim().is_empty() && self.error.is_none() {
            self.limit |= pado_core::limits::is_limit_message(&text);
            self.error = Some(text.chars().take(KEPT).collect());
        }
    }
}

/// What an agent's failure line says: its message rather than the JSON around it.
fn error_text(message: &Value) -> String {
    let found = [&message["error"]["message"], &message["error"], &message["message"], &message["result"]].into_iter().find_map(|v| v.as_str().filter(|s| !s.trim().is_empty()).map(String::from));
    // Codex wraps the provider's answer as JSON in a string.
    let found = found.map(|text| serde_json::from_str::<Value>(&text).ok().and_then(|v| v["message"].as_str().or(v["error"]["message"].as_str()).map(String::from)).unwrap_or(text));
    found.unwrap_or_else(|| if message["error"].is_null() { String::new() } else { message["error"].to_string() })
}

/// How the agent is started for this turn: its program found on PATH, its arguments the app's.
pub fn launch(kind: &str, place: &str, read_only: bool, model: Option<&str>, effort: Option<&str>) -> Result<Launch, String> {
    let mode = match (kind, read_only) {
        ("claude", false) => "acceptEdits",
        ("claude", true) => "plan",
        ("codex", false) => "workspace-write",
        ("codex", true) => "read-only",
        _ => return Err(format!("지원하지 않는 에이전트예요: {kind} (claude, codex 중 하나)")),
    };
    let args = agent::cli_args(kind, Some(mode), None, model, effort)?;
    let program = agent::on_path(kind).ok_or_else(|| format!("{kind} 명령을 찾지 못했어요. 설치하고 PATH에 있는지 확인해 주세요"))?;
    Ok(Launch { program, args, env: vec![], first_env: vec![], cwd: place.to_string(), mcp: None })
}

/// Runs one turn of `kind` with `prompt`, for up to `limit`. Each line the agent prints goes to
/// `seen` as it comes, for an event stream.
pub fn run(data: PathBuf, kind: &str, model: Option<&str>, l: Launch, prompt: &str, limit: Duration, seen: &mut dyn FnMut(&Value)) -> Outcome {
    let (sent, got) = channel::<(String, Value)>();
    let host: Arc<dyn Host> = Arc::new(Events { data, sent: Mutex::new(sent) });
    let state = AgentState::default();
    let mut out = Outcome { agent: kind.to_string(), model: model.map(String::from), ..Default::default() };
    let start = Instant::now();
    const RUN: &str = "pado-cli";
    if let Err(error) = agent::start(host, &state, RUN.into(), l) {
        out.fail(error);
        return out;
    }
    let first = if kind == "claude" { json!({"type":"user","message":{"role":"user","content":prompt}}).to_string() } else { prompt.to_string() };
    if let Err(error) = agent::send(&state, RUN, first) {
        out.fail(error);
    }
    if kind == "codex" {
        agent::close_input(&state, RUN);
    }
    loop {
        let left = limit.saturating_sub(start.elapsed());
        let (event, payload) = match got.recv_timeout(if out.timed_out { Duration::from_secs(10) } else { left }) {
            Ok(next) => next,
            Err(_) if out.timed_out => break,
            Err(_) => {
                // Past its time: the whole tree is ended, and its end still awaited.
                out.timed_out = true;
                agent::kill(&state, RUN);
                continue;
            }
        };
        if event == "agent-exit" {
            out.exit_code = payload["code"].as_i64().map(|c| c as i32);
            if out.exit_code.is_some_and(|c| c != 0) && !out.timed_out {
                let stderr = payload["stderr"].as_str().unwrap_or("").trim().to_string();
                out.fail(if stderr.is_empty() { format!("에이전트가 코드 {}로 끝났어요", out.exit_code.unwrap_or(-1)) } else { stderr });
            }
            break;
        }
        let Some(line) = payload["line"].as_str() else { continue };
        let message: Value = serde_json::from_str(line).unwrap_or(Value::Null);
        seen(&if message.is_null() { json!(line) } else { message.clone() });
        if message["type"] == "control_request" && message["request"]["subtype"] == "can_use_tool" {
            let input = message["request"]["input"].to_string();
            if out.denied.len() < DENIED_LISTED {
                out.denied.push(json!({"tool": message["request"]["tool_name"], "input": input.chars().take(INPUT_KEPT).collect::<String>()}));
            }
            out.denied_count += 1;
            let answer = json!({"type":"control_response","response":{"subtype":"success","request_id":message["request_id"],"response":{"behavior":"deny","message":DENIED}}});
            let _ = agent::send(&state, RUN, answer.to_string());
        }
        if let Some(session) = message["session_id"].as_str().or(message["thread_id"].as_str()) {
            out.session = Some(session.to_string());
        }
        let texts: Vec<&str> = match (kind, message["type"].as_str()) {
            ("claude", Some("assistant")) => message["message"]["content"].as_array().into_iter().flatten().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect(),
            ("codex", Some("item.completed")) if message["item"]["type"] == "agent_message" => message["item"]["text"].as_str().into_iter().collect(),
            _ => vec![],
        };
        if let Some(text) = texts.last() {
            out.reply = Some(text.chars().take(KEPT).collect());
        }
        if matches!(message["type"].as_str(), Some("turn.failed" | "error")) || message["is_error"] == true {
            out.fail(error_text(&message));
        }
        if (kind == "claude" && message["type"] == "result") || (kind == "codex" && message["type"] == "turn.completed") {
            out.add_usage(&message["usage"]);
        }
        // Claude waits for more input after its result; the turn is over.
        if kind == "claude" && message["type"] == "result" {
            agent::close_input(&state, RUN);
        }
    }
    out.seconds = start.elapsed().as_secs();
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A stand-in for Claude Code: reads the prompt, asks for one permission, writes the answer
    /// it got and a file into its folder, then ends its turn with a result.
    pub fn fake_claude(cwd: &str) -> Launch {
        let ask = r#"{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"rm -rf build"}}}"#;
        let say = r#"{"type":"assistant","session_id":"s-1","message":{"content":[{"type":"text","text":"done"}]}}"#;
        let result = r#"{"type":"result","is_error":false,"usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":2}}"#;
        if cfg!(windows) {
            let script = format!("$p = [Console]::In.ReadLine(); '{ask}'; $a = [Console]::In.ReadLine(); Set-Content -Path answer.txt -Value $a; Set-Content -Path made.txt -Value $p; '{say}'; '{result}'; $null = [Console]::In.ReadLine()");
            Launch { program: "powershell.exe".into(), args: ["-NoProfile", "-NonInteractive", "-Command", &script].map(String::from).to_vec(), env: vec![], first_env: vec![], cwd: cwd.into(), mcp: None }
        } else {
            let script = format!("read p; echo '{ask}'; read a; printf '%s\\n' \"$a\" > answer.txt; printf '%s\\n' \"$p\" > made.txt; echo '{say}'; echo '{result}'; read rest");
            Launch { program: "sh".into(), args: vec!["-c".into(), script], env: vec![], first_env: vec![], cwd: cwd.into(), mcp: None }
        }
    }

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pado-cli-turn-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_permission_request_is_declined_and_kept_and_the_turn_is_read() {
        let dir = folder("claude");
        let cwd = dir.to_string_lossy().to_string();
        let mut lines = 0;
        let out = run(dir.clone(), "claude", None, fake_claude(&cwd), "fix it", Duration::from_secs(60), &mut |_| lines += 1);
        assert_eq!(out.error, None, "{out:?}");
        assert_eq!(out.denied, [json!({"tool": "Bash", "input": r#"{"command":"rm -rf build"}"#})]);
        // Read loosely: Windows PowerShell writes the reason's Korean in the system's code page.
        let answer: Value = serde_json::from_str(String::from_utf8_lossy(&std::fs::read(dir.join("answer.txt")).unwrap()).trim()).unwrap();
        assert_eq!((answer["response"]["request_id"].as_str(), answer["response"]["response"]["behavior"].as_str()), (Some("r1"), Some("deny")));
        // The prompt went in as Claude's stream-json user line.
        let prompt: Value = serde_json::from_str(std::fs::read_to_string(dir.join("made.txt")).unwrap().trim()).unwrap();
        assert_eq!(prompt["message"]["content"], "fix it");
        assert_eq!((out.reply.as_deref(), out.session.as_deref(), out.tokens, out.exit_code, lines), (Some("done"), Some("s-1"), Some((10, 5, 2)), Some(0), 3));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_turn_past_its_time_is_stopped() {
        let dir = folder("slow");
        let slow = if cfg!(windows) { Launch { program: "powershell.exe".into(), args: ["-NoProfile", "-Command", "Start-Sleep 30"].map(String::from).to_vec(), env: vec![], first_env: vec![], cwd: dir.to_string_lossy().into(), mcp: None } } else { Launch { program: "sh".into(), args: vec!["-c".into(), "exec sleep 30".into()], env: vec![], first_env: vec![], cwd: dir.to_string_lossy().into(), mcp: None } };
        let out = run(dir.clone(), "codex", None, slow, "x", Duration::from_millis(800), &mut |_| {});
        assert!(out.timed_out && out.seconds < 20 && out.error.is_none(), "{out:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn codex_lines_and_failures_are_read() {
        let mut out = Outcome::default();
        out.add_usage(&json!({"input_tokens": 100, "cached_input_tokens": 40, "output_tokens": 7}));
        assert_eq!(out.tokens, Some((60, 7, 40)));
        out.fail(error_text(&json!({"type": "error", "message": "{\"error\":{\"message\":\"You've hit your usage limit\"}}"})));
        assert!(out.limit && out.error.as_deref() == Some("You've hit your usage limit"));
        assert!(launch("gemini", ".", false, None, None).is_err());
        assert!(launch("claude", ".", false, Some("gpt"), None).is_err());
    }
}
