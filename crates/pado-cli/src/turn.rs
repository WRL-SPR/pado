//! One agent turn without a window: the vendor's own CLI started as the app starts it
//! (`agent::cli_args`), the prompt sent, its lines read until it ends. Nobody is there to answer
//! a permission request: one `allow` grades surely harmless is allowed, every other is declined
//! (as `DirHost` declines every question), and both are kept for the report.
use crate::allow::{self, Judgment, Rules};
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
    /// The permission requests declined: the tool, what it was for, its grade and why.
    pub denied: Vec<Value>,
    pub denied_count: usize,
    /// The permission requests allowed, kept the same way.
    pub allowed: Vec<Value>,
    pub allowed_count: usize,
    /// Safe requests, and the user's test command, may be allowed.
    pub auto_allow: (bool, bool),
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

/// A request as the report keeps it.
fn kept(tool: &Value, input: &str, j: &Judgment) -> Value {
    json!({"tool": tool, "input": input.chars().take(INPUT_KEPT).collect::<String>(), "grade": j.grade.id(), "reason": j.reason})
}

/// What a request is judged to be, with the tools still running beside it: Claude runs a
/// message's tools together, so a file another one writes could change what this one reads.
fn judge(rules: &Rules, request: &Value, open: &[(String, String, Value)]) -> Judgment {
    let (tool, input) = (request["tool_name"].as_str().unwrap_or(""), &request["input"]);
    let j = rules.judge(tool, input);
    if !rules.allows(&j) {
        return j;
    }
    let this = open.iter().position(|(id, ..)| Some(id.as_str()) == request["tool_use_id"].as_str()).or_else(|| open.iter().position(|(_, name, i)| name == tool && i == input));
    let beside = open.iter().enumerate().filter(|(n, _)| Some(*n) != this).find(|(_, (_, name, i))| !(allow::READ_TOOLS.contains(&name.as_str()) || (name == "Bash" && rules.allows(&rules.judge(name, i)))));
    match beside {
        Some((_, (_, name, _))) => Judgment::unknown(format!("함께 도는 다른 도구가 있어요: {name}")),
        None => j,
    }
}

/// Runs one turn of `kind` with `prompt`, for up to `limit`, its permission requests judged by
/// `rules`. Each line the agent prints goes to `seen` as it comes, for an event stream.
#[allow(clippy::too_many_arguments)]
pub fn run(data: PathBuf, kind: &str, model: Option<&str>, l: Launch, prompt: &str, limit: Duration, rules: &mut Rules, seen: &mut dyn FnMut(&Value)) -> Outcome {
    let (sent, got) = channel::<(String, Value)>();
    let host: Arc<dyn Host> = Arc::new(Events { data, sent: Mutex::new(sent) });
    let state = AgentState::default();
    let mut out = Outcome { agent: kind.to_string(), model: model.map(String::from), auto_allow: (rules.safe, rules.tests()), ..Default::default() };
    // The tools Claude has started and not yet answered: id, name, input.
    let mut open: Vec<(String, String, Value)> = vec![];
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
        let blocks = message["message"]["content"].as_array().into_iter().flatten();
        match message["type"].as_str() {
            Some("assistant") => open.extend(blocks.filter(|b| b["type"] == "tool_use").map(|b| (b["id"].as_str().unwrap_or("").to_string(), b["name"].as_str().unwrap_or("").to_string(), b["input"].clone()))),
            Some("user") => {
                let done: Vec<&str> = blocks.filter(|b| b["type"] == "tool_result").filter_map(|b| b["tool_use_id"].as_str()).collect();
                open.retain(|(id, ..)| !done.contains(&id.as_str()));
            }
            _ => {}
        }
        if message["type"] == "control_request" && message["request"]["subtype"] == "can_use_tool" {
            let request = &message["request"];
            let j = judge(rules, request, &open);
            let input = request["input"].to_string();
            let response = if rules.allows(&j) {
                rules.allowed(&j);
                if out.allowed.len() < DENIED_LISTED {
                    out.allowed.push(kept(&request["tool_name"], &input, &j));
                }
                out.allowed_count += 1;
                json!({"behavior":"allow","updatedInput":request["input"]})
            } else {
                if out.denied.len() < DENIED_LISTED {
                    out.denied.push(kept(&request["tool_name"], &input, &j));
                }
                out.denied_count += 1;
                json!({"behavior":"deny","message":DENIED})
            };
            let answer = json!({"type":"control_response","response":{"subtype":"success","request_id":message["request_id"],"response":response}});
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
        fake_claude_with(cwd, &[r#"{"type":"control_request","request_id":"r1","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"rm -rf build"}}}"#])
    }

    /// The same, printing these lines first; after each permission request it reads the answer,
    /// and writes them all, one a line, into answer.txt.
    pub fn fake_claude_with(cwd: &str, lines: &[&str]) -> Launch {
        let say = r#"{"type":"assistant","session_id":"s-1","message":{"content":[{"type":"text","text":"done"}]}}"#;
        let result = r#"{"type":"result","is_error":false,"usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":2}}"#;
        let asks = |line: &str| line.contains("control_request");
        if cfg!(windows) {
            let body: String = lines.iter().map(|l| if asks(l) { format!("'{l}'; $a += [Console]::In.ReadLine(); ") } else { format!("'{l}'; ") }).collect();
            let script = format!("$p = [Console]::In.ReadLine(); $a = @(); {body}Set-Content -Path answer.txt -Value $a; Set-Content -Path made.txt -Value $p; '{say}'; '{result}'; $null = [Console]::In.ReadLine()");
            Launch { program: "powershell.exe".into(), args: ["-NoProfile", "-NonInteractive", "-Command", &script].map(String::from).to_vec(), env: vec![], first_env: vec![], cwd: cwd.into(), mcp: None }
        } else {
            let body: String = lines.iter().map(|l| if asks(l) { format!("echo '{l}'; read a; printf '%s\\n' \"$a\" >> answer.txt; ") } else { format!("echo '{l}'; ") }).collect();
            let script = format!("read p; : > answer.txt; {body}printf '%s\\n' \"$p\" > made.txt; echo '{say}'; echo '{result}'; read rest");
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
        let mut rules = Rules::new(&cwd, true, None).0;
        let out = run(dir.clone(), "claude", None, fake_claude(&cwd), "fix it", Duration::from_secs(60), &mut rules, &mut |_| lines += 1);
        assert_eq!(out.error, None, "{out:?}");
        assert_eq!(out.denied, [json!({"tool": "Bash", "input": r#"{"command":"rm -rf build"}"#, "grade": "danger", "reason": "삭제 명령이 있어요: rm"})]);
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
    fn a_safe_request_is_allowed_unless_a_writing_tool_runs_beside_it() {
        let dir = crate::allow::tests::work("turn");
        let cwd = dir.to_string_lossy().to_string();
        let ask = |id: &str, command: &str| format!(r#"{{"type":"control_request","request_id":"{id}","request":{{"subtype":"can_use_tool","tool_name":"Bash","tool_use_id":"{id}","input":{{"command":"{command}"}}}}}}"#);
        let uses = |blocks: &str| format!(r#"{{"type":"assistant","message":{{"content":[{blocks}]}}}}"#);
        let bash = |id: &str, command: &str| format!(r#"{{"type":"tool_use","id":"{id}","name":"Bash","input":{{"command":"{command}"}}}}"#);
        let lines = [
            uses(&bash("t1", "ls src")),
            ask("t1", "ls src"),
            r#"{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"t1"}]}}"#.to_string(),
            uses(&format!(r#"{},{{"type":"tool_use","id":"t3","name":"Edit","input":{{"file_path":"x"}}}}"#, bash("t2", "git status --short"))),
            ask("t2", "git status --short"),
            ask("t4", "rm -rf src"),
        ];
        let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
        let mut rules = Rules::new(&cwd, true, None).0;
        let out = run(dir.clone(), "claude", None, fake_claude_with(&cwd, &lines), "x", Duration::from_secs(60), &mut rules, &mut |_| {});
        assert_eq!((out.allowed_count, out.denied_count, out.auto_allow), (1, 2, (true, false)), "{out:?}");
        assert_eq!((out.allowed[0]["grade"].as_str(), out.denied[0]["grade"].as_str(), out.denied[1]["grade"].as_str()), (Some("safe"), Some("unknown"), Some("danger")));
        assert!(out.denied[0]["reason"].as_str().unwrap().contains("Edit"), "{out:?}");
        let answers: Vec<Value> = String::from_utf8_lossy(&std::fs::read(dir.join("answer.txt")).unwrap()).lines().filter(|l| !l.trim().is_empty()).map(|l| serde_json::from_str(l).unwrap()).collect();
        let said: Vec<(&str, &str)> = answers.iter().map(|a| (a["response"]["request_id"].as_str().unwrap(), a["response"]["response"]["behavior"].as_str().unwrap())).collect();
        assert_eq!(said, [("t1", "allow"), ("t2", "deny"), ("t4", "deny")]);
        assert_eq!(answers[0]["response"]["response"]["updatedInput"], json!({"command": "ls src"}));
        // Off, the same safe request is declined, and still graded.
        let mut off = Rules::new(&cwd, false, None).0;
        let out = run(dir.clone(), "claude", None, fake_claude_with(&cwd, &lines[..2]), "x", Duration::from_secs(60), &mut off, &mut |_| {});
        assert_eq!((out.allowed_count, out.denied_count, out.denied[0]["grade"].as_str()), (0, 1, Some("safe")));
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn a_turn_past_its_time_is_stopped() {
        let dir = folder("slow");
        let slow = if cfg!(windows) { Launch { program: "powershell.exe".into(), args: ["-NoProfile", "-Command", "Start-Sleep 30"].map(String::from).to_vec(), env: vec![], first_env: vec![], cwd: dir.to_string_lossy().into(), mcp: None } } else { Launch { program: "sh".into(), args: vec!["-c".into(), "exec sleep 30".into()], env: vec![], first_env: vec![], cwd: dir.to_string_lossy().into(), mcp: None } };
        let out = run(dir.clone(), "codex", None, slow, "x", Duration::from_millis(800), &mut Rules::new(".", false, None).0, &mut |_| {});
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
