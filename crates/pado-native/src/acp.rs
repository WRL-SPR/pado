//! One turn with an agent that speaks ACP (Agent Client Protocol: Antigravity's `agy acp`,
//! OpenCode's `opencode acp`, Hermes Agent's `hermes acp`).
//! JSON-RPC lines over the agent's stdin and stdout: say who we are, open the conversation (or
//! reopen the one before), send the request, and take what comes back until the agent says the
//! turn is over.
//!
//! This file is the conversation's rules and nothing else: each line the agent sends becomes a
//! list of things for the workspace to do ([`step`]). It starts no process and keeps no state
//! beyond the turn's own ([`Run`]).
//!
//! Written from the protocol's public description and from what the agents send.
use crate::i18n;
use serde_json::{Value, json};

/// The agents reached this way, by their id in Pado, with the program that speaks ACP.
pub const AGENTS: [(&str, &str, &[&str]); 3] = [("antigravity", "agy", &["acp"]), ("opencode", "opencode", &["acp"]), ("hermes", "hermes", &["acp"])];

/// The ACP agents the user registered (`pado_core::registry`), as (id, label, command line).
/// Kept here so the rules that only have an agent's id can tell it speaks ACP.
static CUSTOM: std::sync::Mutex<Vec<(String, String, String)>> = std::sync::Mutex::new(Vec::new());

pub fn set_custom(list: Vec<(String, String, String)>) {
    *CUSTOM.lock().unwrap_or_else(|e| e.into_inner()) = list;
}

/// The registered ones' ids, in the order they were added.
pub fn custom_ids() -> Vec<String> {
    CUSTOM.lock().unwrap_or_else(|e| e.into_inner()).iter().map(|(id, _, _)| id.clone()).collect()
}

/// The program that speaks ACP for this agent and its arguments: a built-in one, or the command
/// the user registered.
pub fn program(kind: &str) -> Option<(String, Vec<String>)> {
    if let Some((_, program, args)) = AGENTS.iter().find(|(id, _, _)| *id == kind) {
        return Some((program.to_string(), args.iter().map(|a| a.to_string()).collect()));
    }
    let line = CUSTOM.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(id, _, _)| id == kind).map(|(_, _, line)| line.clone())?;
    let mut parts = pado_core::registry::split_command(&line).into_iter();
    Some((parts.next()?, parts.collect()))
}

/// The agent a word names: a built-in one by its id, or one the user registered by its id or by
/// the label they gave it (whatever the case). For where an agent is typed, as in a profile.
pub fn named(word: &str) -> Option<String> {
    let word = word.trim();
    if AGENTS.iter().any(|(id, _, _)| *id == word) {
        return Some(word.to_string());
    }
    CUSTOM.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(id, label, _)| id == word || label.to_lowercase() == word.to_lowercase()).map(|(id, _, _)| id.clone())
}

/// What the agent is called on screen: a built-in one by its product's name, a registered one by
/// the label the user gave it, else its id.
pub fn label(kind: &str) -> String {
    // The built-in agents by their products' names, not their ids.
    if let Some(name) = [("codex", "Codex"), ("claude", "Claude Code"), ("antigravity", "Antigravity"), ("opencode", "OpenCode")].iter().find(|(id, _)| *id == kind).map(|(_, name)| *name) {
        return name.to_string();
    }
    CUSTOM.lock().unwrap_or_else(|e| e.into_inner()).iter().find(|(id, _, _)| id == kind).map(|(_, label, _)| label.clone()).unwrap_or_else(|| kind.to_string())
}

#[derive(PartialEq, Debug)]
pub enum Stage {
    Init,
    Session,
    /// Waiting for the agent to take the mode the task asks for.
    Mode,
    /// Waiting for the agent to take the model the task asks for.
    Model,
    Prompt,
}

/// One turn's state.
pub struct Run {
    pub prompt: String,
    /// The conversation to reopen, when the task has one.
    pub resume: Option<String>,
    pub session: Option<String>,
    pub stage: Stage,
    /// The task may not change anything: requests to edit, delete, move or run are refused here.
    pub read_only: bool,
    /// The last thing shown was the agent's own words, so more of them continue that text.
    pub streaming: bool,
    /// The agent said the turn is over; its process ending after that is not a failure.
    pub done: bool,
    /// The model the task asks for, by the agent's own id. None leaves the agent's choice.
    pub model: Option<String>,
    /// The agent offers its models as a session option of this id (`configOptions`), so the
    /// model is set through that option rather than `session/set_model`.
    pub model_option: Option<String>,
    /// The agent's id in Pado, for the modes it works in ([`working`]). Empty: the usual ones.
    pub agent: String,
}

impl Run {
    pub fn new(prompt: String, resume: Option<String>, read_only: bool) -> Self {
        Run { prompt, resume, session: None, stage: Stage::Init, read_only, streaming: false, done: false, model: None, model_option: None, agent: String::new() }
    }
}

/// What a line from the agent asks of the workspace.
#[derive(Debug, PartialEq)]
pub enum Step {
    /// A line to write back to the agent.
    Send(String),
    /// More of the agent's answer.
    Text(String),
    /// Something it did, in a line.
    Tool(String),
    /// Files it read, as it named them: a task told later when another changes one (`filenotify`).
    Read(Vec<String>),
    /// Files it changes, as it named them: what its turn's check is about when another task
    /// shares the folder (`turnfiles`).
    Wrote(Vec<String>),
    /// A question for the user: {request_id, tool, input, acp: the options it offers}.
    Ask(Value),
    /// The conversation's id, to reopen it next turn.
    Session(String),
    /// The models the agent offers (id, name), as it said when the conversation opened.
    Models(Vec<(String, String)>),
    /// The turn is over: why it stopped, and what it used.
    Done { stop: String, usage: Value },
    Failed(String),
}

/// The files an edit, delete or move call names.
fn wrote(update: &Value) -> Option<Step> {
    if !matches!(update["kind"].as_str(), Some("edit" | "delete" | "move")) {
        return None;
    }
    let paths: Vec<String> = update["locations"].as_array().into_iter().flatten().filter_map(|l| l["path"].as_str()).take(20).map(String::from).collect();
    (!paths.is_empty()).then_some(Step::Wrote(paths))
}

/// The first line: who we are. Files are the agent's own to read and write (in its folder).
pub fn initialize() -> String {
    json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": 1,
        "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
        "clientInfo": {"name": "pado", "title": "Pado", "version": env!("CARGO_PKG_VERSION")},
    }})
    .to_string()
}

/// Opens the conversation. The folder and the MCP servers are filled in by pado-core as the line
/// is written (`agent::send`), so nothing here can name another folder.
fn open(resume: Option<&str>, can_load: bool) -> String {
    match resume.filter(|_| can_load) {
        Some(session) => json!({"jsonrpc": "2.0", "id": 2, "method": "session/load", "params": {"sessionId": session, "cwd": "", "mcpServers": []}}),
        None => json!({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {"cwd": "", "mcpServers": []}}),
    }
    .to_string()
}

/// A session option of the given category ("mode", "model") among the ones an agent offers when
/// a conversation opens (`configOptions`, the newer way to say what `modes` and `models` said):
/// its id and its values as (value, name). Values may come in groups; they are read flat.
pub fn option_in(result: &Value, category: &str) -> Option<(String, Vec<(String, String)>)> {
    let short = |v: &Value| v.as_str().map(|s| s.chars().take(100).collect::<String>());
    let option = result["configOptions"].as_array()?.iter().find(|o| o["category"] == category && o["type"] == "select")?;
    let id = short(&option["id"]).filter(|id| !id.is_empty())?;
    let mut values = vec![];
    for entry in option["options"].as_array().into_iter().flatten() {
        // A group of values, or a value.
        let inner = entry["options"].as_array();
        for v in inner.map(|list| list.iter().collect::<Vec<_>>()).unwrap_or_else(|| vec![entry]) {
            if let Some(value) = short(&v["value"]).filter(|value| !value.is_empty()) {
                values.push((value.clone(), short(&v["name"]).filter(|n| !n.is_empty()).unwrap_or(value)));
            }
        }
    }
    Some((id, values))
}

/// The models an agent lists when a conversation opens: (id, name), at most 64. Either way of
/// saying it is read.
pub fn models_in(result: &Value) -> Vec<(String, String)> {
    let short = |v: &Value| v.as_str().map(|s| s.chars().take(100).collect::<String>());
    let listed: Vec<(String, String)> = result["models"]["availableModels"].as_array().into_iter().flatten().filter_map(|m| {
        let id = short(&m["modelId"]).filter(|id| !id.is_empty())?;
        Some((id.clone(), short(&m["name"]).filter(|n| !n.is_empty()).unwrap_or(id)))
    }).take(64).collect();
    if !listed.is_empty() {
        return listed;
    }
    option_in(result, "model").map(|(_, values)| values.into_iter().take(64).collect()).unwrap_or_default()
}

/// The line that opens a conversation only to hear what the agent offers (its models): no request
/// follows it. `cwd` is given whole, as this line is not written through pado-core.
pub fn open_to_ask(cwd: &str) -> String {
    json!({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {"cwd": cwd, "mcpServers": []}}).to_string()
}

/// The user's answer to a question the agent asked. With no option of the wanted kind the
/// question is cancelled, which an agent takes as "no".
pub fn answer(request_id: &Value, options: &Value, allow: bool) -> String {
    let wanted: &[&str] = if allow { &["allow_once", "allow_always"] } else { &["reject_once", "reject_always"] };
    let pick = wanted.iter().find_map(|kind| options.as_array()?.iter().find(|o| o["kind"] == *kind)).and_then(|o| o["optionId"].as_str());
    let outcome = match pick {
        Some(id) => json!({"outcome": "selected", "optionId": id}),
        None => json!({"outcome": "cancelled"}),
    };
    json!({"jsonrpc": "2.0", "id": request_id, "result": {"outcome": outcome}}).to_string()
}

fn error_of(msg: &Value) -> Option<String> {
    let e = &msg["error"];
    (!e.is_null()).then(|| e["message"].as_str().map(String::from).unwrap_or_else(|| e.to_string()).chars().take(600).collect())
}

/// Sends the request; from here on what the agent says is the answer.
fn prompt(run: &mut Run) -> Step {
    run.stage = Stage::Prompt;
    Step::Send(json!({"jsonrpc": "2.0", "id": 3, "method": "session/prompt", "params": {"sessionId": run.session, "prompt": [{"type": "text", "text": run.prompt}]}}).to_string())
}

/// With the mode settled: the model the task asks for is set before the request goes out; with
/// none asked for, the request goes out as it is.
fn model_or_prompt(run: &mut Run) -> Step {
    match run.model.clone() {
        Some(model) => {
            run.stage = Stage::Model;
            Step::Send(match &run.model_option {
                Some(option) => json!({"jsonrpc": "2.0", "id": 5, "method": "session/set_config_option", "params": {"sessionId": run.session, "configId": option, "value": model}}),
                None => json!({"jsonrpc": "2.0", "id": 5, "method": "session/set_model", "params": {"sessionId": run.session, "modelId": model}}),
            }.to_string())
        }
        None => prompt(run),
    }
}

/// The modes a task that may change files puts the agent in, the first it offers, as a mode and
/// as a session option's value. Hermes asks before every edit in its "default" mode, so it works
/// in the one that takes edits inside the task's folder (as Claude Code's acceptEdits does) and
/// still asks about sensitive files (.env, .git, .ssh) and commands it thinks dangerous. The
/// built-in one only: a command the user registered keeps the usual modes.
fn working(agent: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match agent {
        "hermes" => (&["accept_edits", "default"], &["workspace_session", "ask"]),
        _ => (&["default"], &["default", "build"]),
    }
}

/// With the conversation open: what is still to settle before the request goes out.
fn opened(run: &mut Run, msg: &Value, session: String) -> Vec<Step> {
    // A model the agent doesn't list is not asked for: the task does not start on another
    // one. The ones it has are named, so the profile can be put right.
    let offered = models_in(&msg["result"]);
    let listed: Vec<&str> = offered.iter().map(|(id, _)| id.as_str()).collect();
    if msg["result"]["models"]["availableModels"].as_array().is_none_or(|list| list.is_empty()) {
        run.model_option = option_in(&msg["result"], "model").map(|(id, _)| id);
    }
    if let Some(model) = run.model.as_deref().filter(|model| !listed.is_empty() && !listed.contains(model)) {
        return vec![Step::Session(session), Step::Failed(i18n::tr!("acp.no_model", v = model.chars().take(80).collect::<String>(), v2 = listed.iter().take(30).copied().collect::<Vec<_>>().join(", ")))];
    }
    // An agent decides by its own settings what it asks about, so a read-only task is not
    // kept read-only by refusing questions alone: the agent is put in its planning mode,
    // where it changes nothing. A task that may change things is put in its working one.
    let has = |id: &str| msg["result"]["modes"]["availableModes"].as_array().is_some_and(|modes| modes.iter().any(|m| m["id"] == id));
    let (modes, working_values) = working(&run.agent);
    if let Some(wanted) = if run.read_only { Some("plan").filter(|m| has(m)) } else { modes.iter().copied().find(|m| has(m)) } {
        run.stage = Stage::Mode;
        return vec![Step::Session(session.clone()), Step::Send(json!({"jsonrpc": "2.0", "id": 4, "method": "session/set_mode", "params": {"sessionId": session, "modeId": wanted}}).to_string())];
    }
    // The same said as a session option: its planning value for a read-only task, its working
    // value ("default", or "build" as some agents call it) for one that may change things.
    if let Some((option, values)) = option_in(&msg["result"], "mode") {
        let offers = |value: &str| values.iter().any(|(v, _)| v == value);
        let wanted = if run.read_only { ["plan"].iter().find(|v| offers(v)) } else { working_values.iter().find(|v| offers(v)) };
        if let Some(value) = wanted {
            run.stage = Stage::Mode;
            return vec![Step::Session(session.clone()), Step::Send(json!({"jsonrpc": "2.0", "id": 4, "method": "session/set_config_option", "params": {"sessionId": session, "configId": option, "value": value}}).to_string())];
        }
    }
    if run.read_only {
        return vec![Step::Session(session), Step::Failed(i18n::t("acp.no_read_only").into())];
    }
    vec![Step::Session(session), model_or_prompt(run)]
}

/// Takes one line from the agent.
pub fn step(run: &mut Run, msg: &Value) -> Vec<Step> {
    let method = msg["method"].as_str();
    // The agent asks something of us.
    if let (Some(method), false) = (method, msg["id"].is_null()) {
        if method != "session/request_permission" {
            return vec![Step::Send(json!({"jsonrpc": "2.0", "id": msg["id"], "error": {"code": -32601, "message": i18n::tr!("acp.unsupported", method = method)}}).to_string())];
        }
        let call = &msg["params"]["toolCall"];
        let title: String = call["title"].as_str().or(call["kind"].as_str()).unwrap_or(i18n::t("acp.tool_use")).chars().take(200).collect();
        let options = &msg["params"]["options"];
        run.streaming = false;
        // A task that may only read does not get to change things by asking.
        if run.read_only && matches!(call["kind"].as_str(), Some("edit" | "delete" | "move" | "execute")) {
            return vec![Step::Send(answer(&msg["id"], options, false)), Step::Tool(i18n::tr!("acp.refused_read_only", title = title))];
        }
        let input = if call["rawInput"].is_null() { json!(title) } else { call["rawInput"].clone() };
        return vec![Step::Ask(json!({"request_id": msg["id"], "tool": title, "input": input, "acp": options}))];
    }
    // It tells us something.
    if method == Some("session/update") {
        // Reopening a conversation replays all of it, and that is already on screen.
        if run.stage != Stage::Prompt {
            return vec![];
        }
        let update = &msg["params"]["update"];
        return match update["sessionUpdate"].as_str() {
            Some("agent_message_chunk") => update["content"]["text"].as_str().filter(|t| !t.is_empty()).map(|t| vec![Step::Text(t.to_string())]).unwrap_or_default(),
            Some("tool_call") => {
                let title: String = update["title"].as_str().or(update["kind"].as_str()).unwrap_or(i18n::t("acp.tool_use")).chars().take(200).collect();
                let read: Vec<String> = if update["kind"] == "read" { update["locations"].as_array().into_iter().flatten().filter_map(|l| l["path"].as_str()).take(20).map(String::from).collect() } else { vec![] };
                let mut steps = vec![Step::Tool(title)];
                if !read.is_empty() {
                    steps.push(Step::Read(read));
                }
                steps.extend(wrote(update));
                steps
            }
            // Where an edit lands may be said only once it is under way.
            Some("tool_call_update") => wrote(update).into_iter().collect(),
            _ => vec![],
        };
    }
    if method.is_some() {
        return vec![];
    }
    // It answers one of ours.
    match (msg["id"].as_i64(), &run.stage) {
        (Some(1), Stage::Init) => {
            if let Some(error) = error_of(msg) {
                return vec![Step::Failed(i18n::tr!("acp.connect_failed", error = error))];
            }
            let can_load = msg["result"]["agentCapabilities"]["loadSession"] == true;
            run.stage = Stage::Session;
            let mut steps = vec![Step::Send(open(run.resume.as_deref(), can_load))];
            if run.resume.is_some() && !can_load {
                run.resume = None;
                steps.push(Step::Tool(i18n::t("acp.no_resume").into()));
            }
            steps
        }
        (Some(2), Stage::Session) => {
            if let Some(error) = error_of(msg) {
                let login = msg["error"]["code"] == -32000;
                return vec![Step::Failed(if login { i18n::tr!("acp.login", error = error) } else { i18n::tr!("acp.open_failed", error = error) })];
            }
            let Some(session) = msg["result"]["sessionId"].as_str().map(String::from).or(run.resume.clone()) else { return vec![Step::Failed(i18n::t("acp.no_session_id").into())] };
            run.session = Some(session.clone());
            let mut steps = Vec::new();
            let offered = models_in(&msg["result"]);
            if !offered.is_empty() {
                steps.push(Step::Models(offered));
            }
            steps.extend(opened(run, msg, session));
            steps
        }
        (Some(4), Stage::Mode) => match error_of(msg) {
            // Without the mode a read-only task would not be read-only, so it does not start.
            Some(error) if run.read_only => vec![Step::Failed(i18n::tr!("acp.read_only_failed", error = error))],
            _ => vec![model_or_prompt(run)],
        },
        (Some(5), Stage::Model) => match error_of(msg) {
            // The profile names a model; running on another one would not be what was asked.
            Some(error) => vec![Step::Failed(i18n::tr!("acp.model_failed", error = error))],
            None => vec![prompt(run)],
        },
        (Some(3), Stage::Prompt) => match error_of(msg) {
            Some(error) => vec![Step::Failed(error)],
            None => {
                run.done = true;
                vec![Step::Done { stop: msg["result"]["stopReason"].as_str().unwrap_or("").to_string(), usage: msg["result"]["usage"].clone() }]
            }
        },
        _ => vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_agents_are_called_by_their_names() {
        assert_eq!((label("codex"), label("claude"), label("opencode")), ("Codex".to_string(), "Claude Code".to_string(), "OpenCode".to_string()));
        assert_eq!(label("someone"), "someone");
    }

    fn sent(steps: &[Step]) -> Value {
        steps.iter().find_map(|s| match s {
            Step::Send(line) => serde_json::from_str(line).ok(),
            _ => None,
        }).unwrap_or(Value::Null)
    }

    #[test]
    fn a_turn_goes_from_hello_to_the_answer() {
        let mut run = Run::new("할 일".into(), None, false);
        assert_eq!(serde_json::from_str::<Value>(&initialize()).unwrap()["method"], "initialize");
        // The agent says hello: a new conversation is opened.
        let steps = step(&mut run, &json!({"jsonrpc": "2.0", "id": 1, "result": {"agentCapabilities": {"loadSession": true}}}));
        assert_eq!(sent(&steps)["method"], "session/new");
        // It is open: its id is kept and the request goes out.
        let steps = step(&mut run, &json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s-1"}}));
        assert_eq!(steps[0], Step::Session("s-1".into()));
        assert_eq!((sent(&steps)["method"].as_str(), sent(&steps)["params"]["prompt"][0]["text"].as_str()), (Some("session/prompt"), Some("할 일")));
        // Its words arrive in pieces, and what it does in lines.
        let chunk = |text: &str| json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}}});
        assert_eq!(step(&mut run, &chunk("안녕")), [Step::Text("안녕".into())]);
        assert_eq!(step(&mut run, &json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {"sessionUpdate": "tool_call", "title": "src/a.ts 읽기", "kind": "read"}}})), [Step::Tool("src/a.ts 읽기".into())]);
        // A read that names its file says which, for the notice when another task changes it.
        let read = json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {"sessionUpdate": "tool_call", "title": "b 읽기", "kind": "read", "locations": [{"path": "C:/p/src/b.ts", "line": 3}]}}});
        assert_eq!(step(&mut run, &read), [Step::Tool("b 읽기".into()), Step::Read(vec!["C:/p/src/b.ts".into()])]);
        // An edit names what it changes, at once or once it is under way.
        let edit = json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {"sessionUpdate": "tool_call", "title": "a 고치기", "kind": "edit", "locations": [{"path": "C:/p/src/a.ts"}]}}});
        assert_eq!(step(&mut run, &edit), [Step::Tool("a 고치기".into()), Step::Wrote(vec!["C:/p/src/a.ts".into()])]);
        let later = json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {"sessionUpdate": "tool_call_update", "kind": "delete", "locations": [{"path": "C:/p/old.ts"}]}}});
        assert_eq!(step(&mut run, &later), [Step::Wrote(vec!["C:/p/old.ts".into()])]);
        assert!(step(&mut run, &json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {"sessionUpdate": "tool_call_update", "status": "completed"}}})).is_empty());
        // The turn ends.
        let steps = step(&mut run, &json!({"jsonrpc": "2.0", "id": 3, "result": {"stopReason": "end_turn", "usage": {"inputTokens": 5}}}));
        assert!(run.done && matches!(&steps[0], Step::Done { stop, .. } if stop == "end_turn"));
    }

    #[test]
    fn a_conversation_is_reopened_without_showing_it_twice() {
        let mut run = Run::new("이어서".into(), Some("s-9".into()), false);
        let steps = step(&mut run, &json!({"jsonrpc": "2.0", "id": 1, "result": {"agentCapabilities": {"loadSession": true}}}));
        assert_eq!((sent(&steps)["method"].as_str(), sent(&steps)["params"]["sessionId"].as_str()), (Some("session/load"), Some("s-9")));
        // What it replays while reopening is already on screen.
        assert!(step(&mut run, &json!({"jsonrpc": "2.0", "method": "session/update", "params": {"update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "예전 말"}}}})).is_empty());
        // A reopened conversation keeps its id even when the answer doesn't repeat it.
        let steps = step(&mut run, &json!({"jsonrpc": "2.0", "id": 2, "result": {}}));
        assert_eq!(steps[0], Step::Session("s-9".into()));
        // An agent that can't reopen starts anew and says so.
        let mut run = Run::new("이어서".into(), Some("s-9".into()), false);
        let steps = step(&mut run, &json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
        assert!(sent(&steps)["method"] == "session/new" && steps.iter().any(|s| matches!(s, Step::Tool(_))) && run.resume.is_none());
    }

    #[test]
    fn questions_are_asked_answered_and_refused_when_read_only() {
        let ask = json!({"jsonrpc": "2.0", "id": 7, "method": "session/request_permission", "params": {
            "toolCall": {"title": "src/a.ts 고치기", "kind": "edit", "rawInput": {"path": "src/a.ts"}},
            "options": [{"optionId": "yes", "kind": "allow_once"}, {"optionId": "always", "kind": "allow_always"}, {"optionId": "no", "kind": "reject_once"}],
        }});
        let mut run = Run::new("x".into(), None, false);
        run.stage = Stage::Prompt;
        let steps = step(&mut run, &ask);
        let Step::Ask(question) = &steps[0] else { panic!("{steps:?}") };
        assert_eq!((question["tool"].as_str(), question["input"]["path"].as_str(), question["request_id"].as_i64()), (Some("src/a.ts 고치기"), Some("src/a.ts"), Some(7)));
        // Yes is this once, never "always"; no is no.
        let yes: Value = serde_json::from_str(&answer(&question["request_id"], &question["acp"], true)).unwrap();
        assert_eq!((yes["id"].as_i64(), yes["result"]["outcome"]["optionId"].as_str()), (Some(7), Some("yes")));
        let no: Value = serde_json::from_str(&answer(&question["request_id"], &question["acp"], false)).unwrap();
        assert_eq!(no["result"]["outcome"]["optionId"], "no");
        assert_eq!(serde_json::from_str::<Value>(&answer(&json!(7), &json!([]), true)).unwrap()["result"]["outcome"]["outcome"], "cancelled");
        // A read-only task refuses a change without asking, and still asks about reading.
        let mut run = Run::new("x".into(), None, true);
        run.stage = Stage::Prompt;
        let steps = step(&mut run, &ask);
        assert_eq!(sent(&steps)["result"]["outcome"]["optionId"], "no");
        assert!(matches!(&steps[1], Step::Tool(text) if text.contains("읽기 전용")));
        let mut reading = ask.clone();
        reading["params"]["toolCall"]["kind"] = json!("read");
        assert!(matches!(step(&mut run, &reading)[0], Step::Ask(_)));
        // What it asks of us that we don't do is refused as such.
        assert_eq!(sent(&step(&mut run, &json!({"jsonrpc": "2.0", "id": 8, "method": "fs/write_text_file", "params": {}})))["error"]["code"], -32601);
    }

    #[test]
    fn failures_are_said_in_words() {
        let mut run = Run::new("x".into(), None, false);
        step(&mut run, &json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
        let steps = step(&mut run, &json!({"jsonrpc": "2.0", "id": 2, "error": {"code": -32000, "message": "auth required"}}));
        assert!(matches!(&steps[0], Step::Failed(text) if text.contains("로그인") && text.contains("auth required")));
        // A read-only task puts the agent in its planning mode first, and does not start without it.
        let modes = json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s", "modes": {"availableModes": [{"id": "default"}, {"id": "plan"}]}}});
        let mut run = Run::new("x".into(), None, true);
        step(&mut run, &json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
        let steps = step(&mut run, &modes);
        assert_eq!((sent(&steps)["method"].as_str(), sent(&steps)["params"]["modeId"].as_str()), (Some("session/set_mode"), Some("plan")));
        assert_eq!(sent(&step(&mut run, &json!({"jsonrpc": "2.0", "id": 4, "result": {}})))["method"], "session/prompt");
        let mut run = Run::new("x".into(), None, true);
        step(&mut run, &json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
        step(&mut run, &modes);
        assert!(matches!(&step(&mut run, &json!({"jsonrpc": "2.0", "id": 4, "error": {"message": "no"}}))[0], Step::Failed(_)));
        let mut run = Run::new("x".into(), None, true);
        step(&mut run, &json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
        assert!(step(&mut run, &json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s"}})).iter().any(|s| matches!(s, Step::Failed(_))));
        // One that may change things goes back to the usual mode.
        let mut run = Run::new("x".into(), None, false);
        step(&mut run, &json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
        assert_eq!(sent(&step(&mut run, &modes))["params"]["modeId"], "default");
        // What the agent offers is passed on when the conversation opens.
        let mut run = Run::new("x".into(), None, false);
        step(&mut run, &json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
        let told = step(&mut run, &json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s", "models": {"availableModels": [{"modelId": "fast", "name": "Fast"}, {"modelId": "deep"}, {"name": "no id"}]}}}));
        assert_eq!(told[0], Step::Models(vec![("fast".into(), "Fast".into()), ("deep".into(), "deep".into())]));
        assert!(models_in(&json!({})).is_empty());
        assert_eq!(serde_json::from_str::<Value>(&open_to_ask("C:\\repo")).unwrap()["params"]["cwd"], "C:\\repo");
        // A model asked for is set after the mode and before the request; one the agent doesn't
        // have, or won't take, stops the task.
        let with_models = json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s", "modes": {"availableModes": [{"id": "default"}, {"id": "plan"}]}, "models": {"availableModels": [{"modelId": "fast"}, {"modelId": "deep"}]}}});
        let start = |model: &str| {
            let mut run = Run::new("x".into(), None, false);
            run.model = Some(model.into());
            step(&mut run, &json!({"jsonrpc": "2.0", "id": 1, "result": {}}));
            run
        };
        let mut run = start("deep");
        assert_eq!(sent(&step(&mut run, &with_models))["method"], "session/set_mode");
        let steps = step(&mut run, &json!({"jsonrpc": "2.0", "id": 4, "result": {}}));
        assert_eq!((sent(&steps)["method"].as_str(), sent(&steps)["params"]["modelId"].as_str(), sent(&steps)["params"]["sessionId"].as_str()), (Some("session/set_model"), Some("deep"), Some("s")));
        assert_eq!(sent(&step(&mut run, &json!({"jsonrpc": "2.0", "id": 5, "result": {}})))["method"], "session/prompt");
        let mut run = start("deep");
        step(&mut run, &with_models);
        step(&mut run, &json!({"jsonrpc": "2.0", "id": 4, "result": {}}));
        assert!(matches!(&step(&mut run, &json!({"jsonrpc": "2.0", "id": 5, "error": {"message": "Unknown model ID"}}))[0], Step::Failed(text) if text.contains("Unknown model ID")));
        let mut run = start("other");
        assert!(step(&mut run, &with_models).iter().any(|s| matches!(s, Step::Failed(text) if text.contains("fast, deep"))));
        // An agent that lists no models is asked anyway, with no mode to set first.
        let mut run = start("deep");
        assert_eq!(sent(&step(&mut run, &json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s"}})))["method"], "session/set_model");
        // An agent that says its modes and models as session options (OpenCode): the planning
        // value for a read-only task, the working value otherwise, and the model through its option.
        let options = json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s", "configOptions": [
            {"id": "model", "category": "model", "type": "select", "currentValue": "a/one", "options": [{"group": "g", "name": "G", "options": [{"value": "a/one", "name": "One"}, {"value": "a/two"}]}, {"value": "b/three", "name": "Three"}]},
            {"id": "mode", "category": "mode", "type": "select", "currentValue": "build", "options": [{"value": "build", "name": "Build"}, {"value": "plan", "name": "Plan"}]},
        ]}});
        assert_eq!(models_in(&options["result"]), [("a/one".to_string(), "One".to_string()), ("a/two".to_string(), "a/two".to_string()), ("b/three".to_string(), "Three".to_string())]);
        let mut run = Run::new("p".into(), None, true);
        run.stage = Stage::Session;
        let steps = step(&mut run, &options);
        assert!(steps.iter().any(|s| matches!(s, Step::Models(list) if list.len() == 3)));
        assert_eq!((sent(&steps)["method"].as_str(), sent(&steps)["params"]["configId"].as_str(), sent(&steps)["params"]["value"].as_str()), (Some("session/set_config_option"), Some("mode"), Some("plan")));
        let mut run = Run::new("p".into(), None, false);
        run.stage = Stage::Session;
        run.model = Some("a/two".into());
        assert_eq!(sent(&step(&mut run, &options))["params"]["value"], "build");
        let next = step(&mut run, &json!({"jsonrpc": "2.0", "id": 4, "result": {}}));
        assert_eq!((sent(&next)["method"].as_str(), sent(&next)["params"]["configId"].as_str(), sent(&next)["params"]["value"].as_str()), (Some("session/set_config_option"), Some("model"), Some("a/two")));
        // A model it doesn't offer is not asked for; an option with no planning value can't be read-only.
        let mut run = Run::new("p".into(), None, false);
        run.stage = Stage::Session;
        run.model = Some("z/none".into());
        assert!(step(&mut run, &options).iter().any(|s| matches!(s, Step::Failed(text) if text.contains("a/one, a/two, b/three"))));
        let only_build = json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s", "configOptions": [{"id": "mode", "category": "mode", "type": "select", "options": [{"value": "build"}]}]}});
        let mut run = Run::new("p".into(), None, true);
        run.stage = Stage::Session;
        assert!(step(&mut run, &only_build).iter().any(|s| matches!(s, Step::Failed(text) if text.contains("읽기만 하는 모드"))));
        assert_eq!(program("antigravity"), Some(("agy".to_string(), vec!["acp".to_string()])));
        assert_eq!(program("claude"), None);
        // One the user registered: its command line, split as typed; gone once it is removed.
        assert_eq!(program("custom-1"), None);
        set_custom(vec![("custom-1".into(), "My agent".into(), "\"C:\\tools\\my agent.exe\" acp --quiet".into())]);
        assert_eq!(program("custom-1"), Some(("C:\\tools\\my agent.exe".to_string(), vec!["acp".to_string(), "--quiet".to_string()])));
        assert_eq!((label("custom-1"), label("antigravity"), custom_ids()), ("My agent".to_string(), "Antigravity".to_string(), vec!["custom-1".to_string()]));
        // Typed by its label or its id; a built-in one by its id.
        assert_eq!((named("my AGENT"), named("custom-1"), named("opencode"), named("nobody")), (Some("custom-1".to_string()), Some("custom-1".to_string()), Some("opencode".to_string()), None));
        assert_eq!(program("opencode"), Some(("opencode".to_string(), vec!["acp".to_string()])));
        set_custom(vec![]);
        assert_eq!(program("custom-1"), None);
    }

    /// What `hermes acp` (Hermes Agent, 2026-11) said and asked in a real run, trimmed: modes with
    /// no planning one, the same as a session option, and questions whose id is 0.
    #[test]
    fn hermes_is_asked_and_kept_as_it_answers() {
        assert_eq!((program("hermes"), named("hermes")), (Some(("hermes".to_string(), vec!["acp".to_string()])), Some("hermes".to_string())));
        let opened = json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "local-1",
            "modes": {"currentModeId": "default", "availableModes": [{"id": "default", "name": "Default"}, {"id": "accept_edits", "name": "Accept Edits"}, {"id": "dont_ask", "name": "Don't Ask"}]},
            "models": {"availableModels": [{"modelId": "custom:fake-model", "name": "Custom · fake-model"}]},
            "configOptions": [
                {"id": "edit_approval_policy", "category": "mode", "type": "select", "currentValue": "ask", "options": [{"value": "ask", "name": "Default"}, {"value": "workspace_session", "name": "Accept Edits"}, {"value": "session", "name": "Don't Ask"}]},
                {"id": "reasoning_effort", "category": "thought_level", "type": "select", "options": [{"value": "low"}]},
            ]}});
        // Its terminal runs what it doesn't think dangerous without asking, so with no planning
        // mode a read-only task does not start.
        let mut run = Run::new("x".into(), None, true);
        run.stage = Stage::Session;
        assert!(step(&mut run, &opened).iter().any(|s| matches!(s, Step::Failed(text) if text.contains("읽기만 하는 모드"))));
        // Read-only stays refused for the built-in one too.
        let mut run = Run::new("x".into(), None, true);
        run.agent = "hermes".into();
        run.stage = Stage::Session;
        assert!(step(&mut run, &opened).iter().any(|s| matches!(s, Step::Failed(text) if text.contains("읽기만 하는 모드"))));
        // A task that may change files: the built-in one takes edits inside the folder, as a
        // mode or as the option's value when it says only that.
        let start = |agent: &str| {
            let mut run = Run::new("x".into(), None, false);
            run.agent = agent.into();
            run.stage = Stage::Session;
            run
        };
        let mut run = start("hermes");
        let steps = step(&mut run, &opened);
        assert!(steps.contains(&Step::Models(vec![("custom:fake-model".into(), "Custom · fake-model".into())])));
        assert_eq!((sent(&steps)["method"].as_str(), sent(&steps)["params"]["modeId"].as_str()), (Some("session/set_mode"), Some("accept_edits")));
        assert_eq!(sent(&step(&mut run, &json!({"jsonrpc": "2.0", "id": 4, "result": {}})))["method"], "session/prompt");
        let mut as_option = opened.clone();
        as_option["result"].as_object_mut().unwrap().remove("modes");
        let steps = step(&mut start("hermes"), &as_option);
        assert_eq!((sent(&steps)["params"]["configId"].as_str(), sent(&steps)["params"]["value"].as_str()), (Some("edit_approval_policy"), Some("workspace_session")));
        // One without that mode still goes to its usual one rather than none.
        let mut older = opened.clone();
        older["result"]["modes"]["availableModes"] = json!([{"id": "default"}]);
        assert_eq!(sent(&step(&mut start("hermes"), &older))["params"]["modeId"], "default");
        // The same agent registered by the user, and every other one, keep the usual modes.
        for agent in ["custom-1", "antigravity", "opencode", ""] {
            assert_eq!(sent(&step(&mut start(agent), &opened))["params"]["modeId"], "default", "{agent}");
        }
        let opencode = json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s", "configOptions": [{"id": "mode", "category": "mode", "type": "select", "options": [{"value": "build"}, {"value": "plan"}, {"value": "workspace_session"}]}]}});
        assert_eq!(sent(&step(&mut start("opencode"), &opencode))["params"]["value"], "build");
        let mut run = start("hermes");
        step(&mut run, &opened);
        step(&mut run, &json!({"jsonrpc": "2.0", "id": 4, "result": {}}));
        // An edit it asks about, and a command it thinks dangerous: yes is once, no is "deny".
        let edit = json!({"jsonrpc": "2.0", "id": 0, "method": "session/request_permission", "params": {"sessionId": "local-1",
            "toolCall": {"toolCallId": "edit-approval-1", "title": "Approve edit: NEW.md", "kind": "edit", "status": "pending", "rawInput": {"tool": "write_file", "arguments": {"path": "NEW.md"}}},
            "options": [{"optionId": "allow_once", "kind": "allow_once", "name": "Allow edit"}, {"optionId": "deny", "kind": "reject_once", "name": "Deny"}]}});
        let command = json!({"jsonrpc": "2.0", "id": 1, "method": "session/request_permission", "params": {"sessionId": "local-1",
            "toolCall": {"toolCallId": "perm-check-1", "title": "recursive delete: rm -rf NEW.md", "kind": "execute", "status": "pending", "rawInput": {"command": "rm -rf NEW.md"}},
            "options": [{"optionId": "allow_once", "kind": "allow_once"}, {"optionId": "allow_session", "kind": "allow_always"}, {"optionId": "allow_always", "kind": "allow_always"}, {"optionId": "deny", "kind": "reject_once"}, {"optionId": "deny_always", "kind": "reject_always"}]}});
        run.stage = Stage::Prompt;
        for (ask, id) in [(&edit, 0), (&command, 1)] {
            let steps = step(&mut run, ask);
            let Step::Ask(question) = &steps[0] else { panic!("{steps:?}") };
            assert_eq!(question["request_id"].as_i64(), Some(id));
            let yes: Value = serde_json::from_str(&answer(&question["request_id"], &question["acp"], true)).unwrap();
            let no: Value = serde_json::from_str(&answer(&question["request_id"], &question["acp"], false)).unwrap();
            assert_eq!((yes["id"].as_i64(), yes["result"]["outcome"]["optionId"].as_str(), no["result"]["outcome"]["optionId"].as_str()), (Some(id), Some("allow_once"), Some("deny")));
        }
        // Read-only, both are refused without asking.
        let mut run = Run::new("x".into(), None, true);
        run.stage = Stage::Prompt;
        for ask in [&edit, &command] {
            let steps = step(&mut run, ask);
            assert_eq!(sent(&steps)["result"]["outcome"]["optionId"], "deny");
            assert!(matches!(&steps[1], Step::Tool(_)));
        }
    }
}
