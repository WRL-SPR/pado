//! Engine 2, the verification gate (docs/verification-gate-plan.md): one report format, one policy
//! and one log for whatever needs checking before it reaches the user's computer or code.
//!
//! The first thing it guards is the agent's browser. The agent's Playwright MCP runs behind a relay
//! (a Pado program started with `--mcp-gate`, [`relay_main`]), which sees every tool call. A risky
//! one is held while the relay asks Pado over a local connection; Pado shows the question in the
//! task and answers when the user chooses. Held at the tool, so an agent that can't ask mid-run
//! (Codex) waits too. This guards against mistakes and against pages steering the agent; an agent
//! with a shell that sets out to get around it could, which the plan notes.
//!
//! Shared by every shell. A shell shows the questions ("gate-ask" events, [`pending`]) and gives
//! the user's answers ([`answer`]); loosening the policy is the shell's to confirm in a dialog of
//! the system's own before [`policy_store`].
//!
//! What is kept is bounded: each task's steps stop at 500, the questions waiting at
//! [`MAX_PENDING`], and the log is cleared by age (storage.rs).
use crate::Host;
use crate::proc::hidden_command;
pub use crate::url::host_of;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, mpsc};

/// How many questions may wait for the user at once; past it a held action is refused.
pub const MAX_PENDING: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Ok,
    Info,
    Warn,
    Danger,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Finding {
    pub level: Level,
    /// Which rule found it ("irreversible", "sensitive-input", ...): what "don't ask again" remembers.
    pub rule: String,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Go,
    Ask,
    Block,
}

/// When to ask and when to refuse outright. Kept here (gate-policy.json), never decided by the page.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Policy {
    /// Info: every browser action that changes something; Warn (default): warnings and up; Danger: danger only.
    pub ask_at: Level,
    pub block_at: Option<Level>,
}

fn policy_file(host: &dyn Host) -> Option<std::path::PathBuf> {
    host.data_dir().ok().map(|d| d.join("gate-policy.json"))
}

pub fn policy(host: &dyn Host) -> Policy {
    policy_file(host).and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Whether a new policy asks less or blocks less than the one in force: what a shell must have
/// the user confirm in a dialog of the system's own.
pub fn loosens(now: &Policy, next: &Policy) -> bool {
    next.ask_at > now.ask_at || (now.block_at.is_some() && next.block_at.is_none())
}

/// Stores the policy. **A caller storing one that [`loosens`] has had the user confirm it.**
pub fn policy_store(host: &dyn Host, next: &Policy) -> Result<(), String> {
    if next.ask_at == Level::Ok {
        return Err("잘못된 정책이에요".into());
    }
    let path = policy_file(host).ok_or("데이터 폴더를 찾지 못했어요")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, serde_json::to_string(next).unwrap_or_default()).map_err(|e| e.to_string())
}

impl Default for Policy {
    fn default() -> Self {
        Policy { ask_at: Level::Warn, block_at: None }
    }
}

impl Policy {
    pub fn verdict(&self, findings: &[Finding]) -> Verdict {
        let Some(top) = findings.iter().map(|f| f.level).max() else { return Verdict::Go };
        if self.block_at.is_some_and(|b| top >= b) {
            Verdict::Block
        } else if top >= self.ask_at {
            Verdict::Ask
        } else {
            Verdict::Go
        }
    }
}

/// One check's result, in the form every kind of check shares.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Report {
    pub id: String,
    /// Milliseconds since 1970.
    pub at: u64,
    /// "browser", later "skill", "mcp", "extension", "cli", "code".
    pub kind: String,
    /// What is being checked, in a line ("결제하기 누르기").
    pub subject: String,
    /// Where: a URL, a file, a package.
    pub place: String,
    pub space: Option<String>,
    pub findings: Vec<Finding>,
    pub verdict: Verdict,
    /// "allowed", "denied", "remembered", "blocked", "closed".
    pub decision: Option<String>,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// The UTC date of a time, as yyyy-mm-dd (for the log's file name).
pub fn date(ms: u64) -> String {
    let days = (ms / 86_400_000) as i64 + 719_468;
    let era = days.div_euclid(146_097);
    let doe = days.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The addresses in a line as the log keeps them: without their query or fragment, where a site
/// may carry a secret (`?token=…`, `#access_token=…`); "?…" or "#…" says one was there. The rest
/// of the line is kept.
fn without_queries(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let end = rest[at..].find(char::is_whitespace).map_or(rest.len(), |e| at + e);
        let address = &rest[..end];
        match address[at..].find(['?', '#']) {
            Some(cut) => {
                out.push_str(&address[..at + cut + 1]);
                out.push('…');
            }
            None => out.push_str(address),
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

/// Appends a decided report to gate-log/<date>.jsonl. What was typed is never in a report, and
/// no address's query or fragment ([`without_queries`]).
fn log(host: &dyn Host, report: &Report) {
    let Ok(dir) = host.data_dir().map(|d| d.join("gate-log")) else { return };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let mut kept = report.clone();
    kept.place = without_queries(&kept.place);
    kept.subject = without_queries(&kept.subject);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(format!("{}.jsonl", date(report.at)))) {
        let _ = writeln!(f, "{}", serde_json::to_string(&kept).unwrap_or_default());
    }
}

// ------------------------------------------------------------------------------- Pado's side

/// Whether a task was lent the user's login for a site: (space, host). A shell with a browser of
/// its own knows; without one nothing is lent.
pub type Lent = Arc<dyn Fn(&str, &str) -> bool + Send + Sync>;

#[derive(Default)]
struct Inner {
    listener: Mutex<Option<(u16, String)>>,
    pending: Mutex<HashMap<String, (Report, mpsc::Sender<bool>)>>,
    /// (space, rule, host) the user said not to ask about again in that task.
    remembered: Mutex<HashSet<(String, String, String)>>,
    /// Each task's allowed browser actions, in order, for saving as a flow (engine 4).
    steps: Mutex<HashMap<String, Vec<serde_json::Value>>>,
    lent: Mutex<Option<Lent>>,
}

/// The gate's state while a shell runs. Cloning gives another handle to the same gate.
#[derive(Default, Clone)]
pub struct Gate(Arc<Inner>);

impl Gate {
    pub fn set_lent(&self, lent: Lent) {
        *self.0.lent.lock().unwrap() = Some(lent);
    }
    fn is_lent(&self, space: &str, host: &str) -> bool {
        self.0.lent.lock().unwrap().as_ref().is_some_and(|lent| lent(space, host))
    }
}

/// The browser actions a task's agent took (as flow steps), oldest first.
pub fn steps(gate: &Gate, space: &str) -> Vec<serde_json::Value> {
    gate.0.steps.lock().unwrap().get(space).cloned().unwrap_or_default()
}

pub fn steps_clear(gate: &Gate, space: &str) {
    gate.0.steps.lock().unwrap().remove(space);
}

/// What a relay sends: a held call and what was found about it.
#[derive(Deserialize)]
struct Ask {
    token: String,
    space: String,
    subject: String,
    place: String,
    host: String,
    findings: Vec<Finding>,
    /// The action as a flow step, kept for the task when it is allowed (engine 4).
    #[serde(default)]
    step: Option<serde_json::Value>,
    /// From the flow runner: Pado works out the findings from `step` itself (same rules).
    #[serde(default)]
    classify: bool,
    /// What the action is on: the browser (by default) or the desktop.
    #[serde(default)]
    kind: Option<String>,
}

/// A flow runner's step judged by the same rules as the agent's browser calls.
pub fn classify_step(step: &serde_json::Value) -> (String, String, Vec<Finding>) {
    let tool = step["tool"].as_str().unwrap_or("");
    let t = &step["target"];
    let mut page = Page { url: step["url"].as_str().unwrap_or("").to_string(), ..Default::default() };
    let host = host_of(&page.url);
    if !host.is_empty() {
        page.hosts.insert(host);
    }
    page.refs.insert("x".into(), (t["role"].as_str().unwrap_or("").to_string(), t["name"].as_str().unwrap_or("").to_string()));
    let mut args = serde_json::json!({ "element": t["element"].as_str().unwrap_or(""), "target": "x" });
    match tool {
        "browser_navigate" => args = serde_json::json!({ "url": step["to"] }),
        "browser_select_option" => args["values"] = step["values"].clone(),
        "browser_press_key" => args["key"] = step["key"].clone(),
        _ => {}
    }
    classify(tool, &args, &page)
}

/// The local port and token relays use to ask; listening starts on first use.
pub fn ensure(host: Arc<dyn Host>, gate: &Gate) -> Result<(u16, String), String> {
    let mut l = gate.0.listener.lock().unwrap();
    if let Some(v) = l.clone() {
        return Ok(v);
    }
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let token = format!("{:032x}{:016x}", rand_u128(), now_ms());
    let (gate2, token2) = (gate.clone(), token.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (host, gate, token) = (host.clone(), gate2.clone(), token2.clone());
            std::thread::spawn(move || {
                let _ = serve(&*host, &gate, &token, stream);
            });
        }
    });
    *l = Some((port, token.clone()));
    Ok((port, token))
}

/// The most a line on a local connection may hold before the token is known, and how long the
/// line may take: any process on the machine can connect, so what it sends unasked is bounded.
pub(crate) const FIRST_LINE_BYTES: u64 = 1 << 20;
pub(crate) const FIRST_LINE_TIME: std::time::Duration = std::time::Duration::from_secs(10);

/// One line of at most `limit` bytes; a longer one is an error, not read further.
pub(crate) fn read_line_within(input: &mut impl BufRead, line: &mut String, limit: u64) -> std::io::Result<usize> {
    use std::io::Read;
    let n = input.take(limit).read_line(line)?;
    if n as u64 >= limit && !line.ends_with('\n') {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "line too long"));
    }
    Ok(n)
}

/// Whether `given` is the token, in time that doesn't tell how much of it was right.
pub(crate) fn same_token(given: &str, token: &str) -> bool {
    let (a, b) = (given.as_bytes(), token.as_bytes());
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Randomness for the token without another crate: the OS-seeded hasher keys.
pub(crate) fn rand_u128() -> u128 {
    use std::hash::{BuildHasher, Hasher};
    let a = std::collections::hash_map::RandomState::new().build_hasher().finish() as u128;
    let b = std::collections::hash_map::RandomState::new().build_hasher().finish() as u128;
    (a << 64) | b
}

fn serve(host: &dyn Host, gate: &Gate, token: &str, stream: TcpStream) -> std::io::Result<()> {
    let mut line = String::new();
    stream.set_read_timeout(Some(FIRST_LINE_TIME))?;
    read_line_within(&mut BufReader::new(stream.try_clone()?), &mut line, FIRST_LINE_BYTES)?;
    let Ok(mut ask) = serde_json::from_str::<Ask>(&line) else { return Ok(()) };
    if !same_token(&ask.token, token) {
        return Ok(());
    }
    if ask.classify {
        if let Some(step) = &ask.step {
            let (subject, host, mut findings) = classify_step(step);
            if findings.is_empty() {
                findings.push(Finding { level: Level::Info, rule: "action".into(), text: "흐름이 브라우저에서 동작해요".into() });
            }
            ask.place = if step["tool"] == "browser_navigate" { step["to"].as_str().unwrap_or("").to_string() } else { step["url"].as_str().unwrap_or("").to_string() };
            ask.subject = format!("흐름: {subject}");
            ask.host = host;
            ask.findings = findings;
        }
    }
    let (space, step) = (ask.space.clone(), ask.step.clone());
    let allow = decide(host, gate, ask);
    if let (true, Some(step)) = (allow, step) {
        let mut all = gate.0.steps.lock().unwrap();
        let list = all.entry(space).or_default();
        if list.len() < 500 {
            list.push(step);
        }
    }
    let mut stream = stream;
    writeln!(stream, "{}", serde_json::json!({ "allow": allow }))
}

/// Rules that always ask on a site whose login the user lent to the task (login.rs), whatever the
/// policy, and that "don't ask again" can't silence there.
const LENT_ASK: &[&str] = &["irreversible", "submit", "upload", "sensitive-input", "blind-input", "script", "unknown-action"];

/// The verdict, made stricter on a lent site: what acts there acts as the user.
fn lent_verdict(verdict: Verdict, lent: bool, findings: &[Finding]) -> Verdict {
    match verdict {
        Verdict::Go if lent && findings.iter().any(|f| LENT_ASK.contains(&f.rule.as_str())) => Verdict::Ask,
        v => v,
    }
}

fn decide(host: &dyn Host, gate: &Gate, mut ask: Ask) -> bool {
    let lent = gate.is_lent(&ask.space, &ask.host);
    let verdict = lent_verdict(policy(host).verdict(&ask.findings), lent, &ask.findings);
    if lent && verdict == Verdict::Ask {
        ask.findings.push(Finding { level: Level::Info, rule: "lent-login".into(), text: "로그인을 빌려준 사이트예요. 여기서는 매번 물어요.".into() });
    }
    let report = Report {
        id: format!("gate-{:x}", rand_u128()),
        at: now_ms(),
        kind: ask.kind.clone().unwrap_or_else(|| "browser".into()),
        subject: ask.subject,
        place: ask.place,
        space: Some(ask.space.clone()),
        findings: ask.findings,
        verdict,
        decision: None,
    };
    let finish = |mut r: Report, decision: &str, allow: bool| {
        r.decision = Some(decision.into());
        log(host, &r);
        allow
    };
    match verdict {
        Verdict::Go => return true,
        Verdict::Block => return finish(report, "blocked", false),
        Verdict::Ask => {}
    }
    let ask_at = policy(host).ask_at;
    let asking: Vec<&Finding> = report.findings.iter().filter(|f| f.level >= ask_at).collect();
    let known = gate.0.remembered.lock().unwrap();
    if !lent && !asking.is_empty() && asking.iter().all(|f| known.contains(&(ask.space.clone(), f.rule.clone(), ask.host.clone()))) {
        drop(known);
        return finish(report, "remembered", true);
    }
    drop(known);
    let (tx, rx) = mpsc::channel();
    {
        let mut pending = gate.0.pending.lock().unwrap();
        // Nobody answers a pile of questions: past the limit the action is refused, not queued.
        if pending.len() >= MAX_PENDING {
            drop(pending);
            return finish(report, "denied", false);
        }
        pending.insert(report.id.clone(), (report.clone(), tx));
    }
    host.emit("gate-ask", serde_json::to_value(&report).unwrap_or_default());
    // Until the user answers, or the task's space closes (which drops the sender).
    let allow = rx.recv().unwrap_or(false);
    gate.0.pending.lock().unwrap().remove(&report.id);
    host.emit("gate-done", serde_json::json!(report.id));
    finish(report, if allow { "allowed" } else { "denied" }, allow)
}

/// The questions waiting in a task's space (for a task view that opens after they were asked).
pub fn pending(gate: &Gate, space: &str) -> Vec<Report> {
    let pending = gate.0.pending.lock().unwrap();
    let mut list: Vec<Report> = pending.values().filter(|(r, _)| r.space.as_deref() == Some(space)).map(|(r, _)| r.clone()).collect();
    list.sort_by_key(|r| r.at);
    list
}

/// Every question waiting, oldest first.
pub fn pending_all(gate: &Gate) -> Vec<Report> {
    let mut list: Vec<Report> = gate.0.pending.lock().unwrap().values().map(|(r, _)| r.clone()).collect();
    list.sort_by_key(|r| r.at);
    list
}

/// The user's answer. `remember`: in this task, don't ask again about these rules on this site.
pub fn answer(host: &dyn Host, gate: &Gate, id: &str, allow: bool, remember: bool) -> Result<(), String> {
    let (report, tx) = {
        let pending = gate.0.pending.lock().unwrap();
        let (r, tx) = pending.get(id).ok_or("이미 답했거나 끝난 질문이에요")?;
        (r.clone(), tx.clone())
    };
    // Remembered for a site. When the site isn't known (the relay had not seen the page yet),
    // nothing is remembered: "this site" would otherwise mean every page it can't name.
    let site = host_of(&report.place);
    if allow && remember && !site.is_empty() {
        let ask_at = policy(host).ask_at;
        let mut known = gate.0.remembered.lock().unwrap();
        for f in report.findings.iter().filter(|f| f.level >= ask_at) {
            known.insert((report.space.clone().unwrap_or_default(), f.rule.clone(), site.clone()));
        }
    }
    tx.send(allow).map_err(|_| "이미 끝난 질문이에요".to_string())
}

/// The task's space is closing: its questions are answered "no" and what it remembered goes.
pub fn close_space(gate: &Gate, space: &str) {
    gate.0.pending.lock().unwrap().retain(|_, (r, _)| r.space.as_deref() != Some(space));
    gate.0.remembered.lock().unwrap().retain(|(s, _, _)| s != space);
    gate.0.steps.lock().unwrap().remove(space);
}

/// A report made by a shell's screen (the code check at the end of an agent's turn): the verdict
/// is given by Pado's own policy, and it is logged.
pub fn report(host: &dyn Host, kind: String, subject: String, place: String, space: Option<String>, findings: Vec<Finding>) -> Report {
    let verdict = policy(host).verdict(&findings);
    let report = Report { id: format!("gate-{:x}", rand_u128()), at: now_ms(), kind, subject, place, space, findings, verdict, decision: Some("reported".into()) };
    log(host, &report);
    report
}

/// The browser tool every Pado shell hands out, pinned.
pub const PLAYWRIGHT_MCP: &str = "@playwright/mcp@0.0.83";

/// An MCP server put behind the gate's relay for one task: `exe --mcp-gate --space <task> --
/// <command…>`. The port and token reach the relay like secrets, never in a file or on a command
/// line. `exe` is a Pado program that answers `--mcp-gate` with [`relay_main`].
pub fn relayed(exe: String, space: &str, (port, token): (u16, String), command: Vec<String>, env: std::collections::BTreeMap<String, String>) -> crate::registry::McpServer {
    crate::registry::McpServer {
        id: "pado-browser".into(),
        name: "browser".into(),
        command: exe,
        args: ["--mcp-gate".to_string(), "--space".into(), space.to_string(), "--".into()].into_iter().chain(command).collect(),
        enabled: true,
        given: vec![("PADO_GATE_PORT".into(), port.to_string()), ("PADO_GATE_TOKEN".into(), token)],
        env,
        ..Default::default()
    }
}

/// The desktop tool (Cua-Driver, [`crate::desktop`]) behind the gate's relay for one task, judged
/// by the desktop rules.
pub fn relayed_desktop(exe: String, space: &str, way_in: (u16, String), command: Vec<String>) -> crate::registry::McpServer {
    let mut server = relayed(exe, space, way_in, command, crate::desktop::env());
    server.id = "pado-desktop".into();
    server.name = "desktop".into();
    // `--mcp-gate` stays first: that is how the program knows it is the relay.
    server.args.insert(1, "--desktop".into());
    server
}

/// The variable that tells the browser tool which browser to attach to (a task browser's relay,
/// taskbrowser.rs). Its value holds the browser's token, so it goes as a secret, not an argument.
pub const PLAYWRIGHT_CDP_ENDPOINT: &str = "PLAYWRIGHT_MCP_CDP_ENDPOINT";

/// How the browser tool is started through the package runner. Agents start MCP servers without
/// a shell, and npx is a .cmd file on Windows.
pub fn playwright(args: Vec<String>) -> Vec<String> {
    let run = ["npx".to_string(), "-y".into(), PLAYWRIGHT_MCP.into(), "--no-webmcp".into()].into_iter().chain(args);
    if cfg!(windows) { ["cmd".to_string(), "/c".into()].into_iter().chain(run).collect() } else { run.collect() }
}

// ------------------------------------------------------------------------------- Trial run

#[derive(Serialize)]
pub struct ProbeTool {
    name: String,
    description: String,
}

#[derive(Serialize)]
pub struct Probe {
    server: String,
    version: String,
    seconds: u64,
    tools: Vec<ProbeTool>,
}

/// Starts a registered MCP server once in an empty temporary folder (its secrets as an agent
/// would get them), asks which tools it offers, and stops it. Nothing is kept. Blocking.
pub fn probe(server: &crate::registry::McpServer) -> Result<Probe, String> {
    if !server.url.is_empty() {
        return Err("원격 서버는 아직 시험해 볼 수 없어요".into());
    }
    let dir = std::env::temp_dir().join(format!("pado-probe-{:x}", rand_u128()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let result = probe_in(server, &dir);
    let _ = std::fs::remove_dir_all(&dir);
    result
}

fn probe_in(server: &crate::registry::McpServer, dir: &std::path::Path) -> Result<Probe, String> {
    let start = std::time::Instant::now();
    let mut child = hidden_command(&server.command)
        .args(&server.args)
        .envs(&server.env)
        .envs(server.secret_values())
        .current_dir(dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("실행하지 못했어요: {e}"))?;
    // Its last words, for when it ends before answering.
    let last_err = Arc::new(Mutex::new(String::new()));
    let (err, sink) = (child.stderr.take().unwrap(), last_err.clone());
    std::thread::spawn(move || {
        for line in BufReader::new(err).lines().map_while(Result::ok) {
            if !line.trim().is_empty() {
                *sink.lock().unwrap() = line.trim().chars().take(300).collect();
            }
        }
    });
    let mut stdin = child.stdin.take().unwrap();
    let (tx, rx) = mpsc::channel::<serde_json::Value>();
    let out = child.stdout.take().unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            if let Ok(v) = serde_json::from_str(&line) {
                if tx.send(v).is_err() {
                    break;
                }
            }
        }
    });
    let kill = |child: &mut std::process::Child| {
        let _ = hidden_command("taskkill").args(["/PID", &child.id().to_string(), "/T", "/F"]).output();
        let _ = child.kill();
    };
    // First runs may download the package, so the first answer gets two minutes.
    let ask = |stdin: &mut std::process::ChildStdin, id: u64, method: &str, params: serde_json::Value, wait: u64| -> Result<serde_json::Value, String> {
        writeln!(stdin, "{}", serde_json::json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).map_err(|e| e.to_string())?;
        let until = std::time::Instant::now() + std::time::Duration::from_secs(wait);
        loop {
            let left = until.saturating_duration_since(std::time::Instant::now());
            let v = rx.recv_timeout(left).map_err(|e| match e {
                mpsc::RecvTimeoutError::Timeout => "서버가 제때 답하지 않았어요".to_string(),
                mpsc::RecvTimeoutError::Disconnected => {
                    std::thread::sleep(std::time::Duration::from_millis(200));
                    let said = last_err.lock().unwrap().clone();
                    if said.is_empty() { "서버가 답하기 전에 끝났어요".to_string() } else { format!("서버가 답하기 전에 끝났어요: {said}") }
                }
            })?;
            if v["id"] == id {
                return Ok(v);
            }
        }
    };
    let result = (|| {
        let init = ask(&mut stdin, 1, "initialize", serde_json::json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "pado-probe", "version": "1" } }), 120)?;
        let info = &init["result"]["serverInfo"];
        let (name, version) = (info["name"].as_str().unwrap_or("").to_string(), info["version"].as_str().unwrap_or("").to_string());
        let _ = writeln!(stdin, "{}", serde_json::json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        let list = ask(&mut stdin, 2, "tools/list", serde_json::json!({}), 30)?;
        let tools = list["result"]["tools"]
            .as_array()
            .map(|a| a.iter().map(|t| ProbeTool { name: t["name"].as_str().unwrap_or("").into(), description: t["description"].as_str().unwrap_or("").chars().take(200).collect() }).collect())
            .unwrap_or_default();
        Ok(Probe { server: name, version, seconds: start.elapsed().as_secs(), tools })
    })();
    kill(&mut child);
    result
}

// ------------------------------------------------------------------------------- Risk rules

/// The page as the relay last saw it in Playwright MCP's replies.
#[derive(Default)]
pub struct Page {
    pub url: String,
    /// ref → (role, name) from the latest snapshot.
    pub refs: HashMap<String, (String, String)>,
    /// Hosts this task's browser has been on.
    pub hosts: HashSet<String>,
}

fn is_local(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]") || host.ends_with(".localhost")
}

impl Page {
    /// Takes in one Playwright MCP reply: its page URL and snapshot refs.
    pub fn update(&mut self, text: &str) {
        let mut refs = HashMap::new();
        for line in text.lines() {
            let t = line.trim_start();
            if let Some(url) = t.strip_prefix("- Page URL: ") {
                self.url = url.trim().to_string();
                let h = host_of(&self.url);
                if !h.is_empty() {
                    self.hosts.insert(h);
                }
                continue;
            }
            let Some(rest) = t.strip_prefix("- ") else { continue };
            let Some(at) = rest.find("[ref=") else { continue };
            let Some(end) = rest[at + 5..].find(']') else { continue };
            let r = rest[at + 5..at + 5 + end].to_string();
            let head = rest[..at].trim();
            let (role, name) = match head.split_once(' ') {
                Some((role, name)) => (role.to_string(), name.trim().trim_matches('"').to_string()),
                None => (head.to_string(), String::new()),
            };
            refs.insert(r, (role, name));
        }
        if !refs.is_empty() {
            self.refs = refs;
        }
    }
}

/// Words on buttons and links whose action is hard to take back.
const IRREVERSIBLE: &[&str] = &[
    "결제", "구매", "주문", "송금", "이체", "삭제", "탈퇴", "해지", "승인", "전송", "보내기", "제출", "가입", "게시", "배포", "병합",
    "pay", "buy", "purchase", "place order", "checkout", "delete", "remove", "transfer", "send", "submit", "unsubscribe", "deactivate",
    "sign up", "publish", "merge", "deploy", "confirm payment",
];
/// Fields that take a secret or an identity number.
const SENSITIVE: &[&str] = &[
    "비밀번호", "암호", "카드", "보안코드", "주민", "계좌", "인증번호", "otp", "password", "passwd", "passcode", "card", "cvc", "cvv",
    "ssn", "social security", "resident", "account number", "pin",
];

/// Whether `text` (lower case) contains `word`: anywhere for Korean, as a whole word for English.
fn has_word(text: &str, word: &str) -> bool {
    if !word.is_ascii() {
        return text.contains(word);
    }
    text.match_indices(word).any(|(i, _)| {
        let before = text[..i].chars().next_back();
        let after = text[i + word.len()..].chars().next();
        !before.is_some_and(|c| c.is_ascii_alphanumeric()) && !after.is_some_and(|c| c.is_ascii_alphanumeric())
    })
}

fn matches(text: &str, words: &[&str]) -> Option<String> {
    let t = text.to_lowercase();
    words.iter().find(|w| has_word(&t, w)).map(|w| w.to_string())
}

/// The word that makes an action hard to take back, when `text` (a button's name) has one.
pub fn irreversible(text: &str) -> Option<String> {
    matches(text, IRREVERSIBLE)
}

/// Whether `text` (a field's name) names a secret or an identity number.
pub fn sensitive(text: &str) -> bool {
    matches(text, SENSITIVE).is_some()
}

fn str_arg<'a>(args: &'a serde_json::Value, key: &str) -> &'a str {
    args.get(key).and_then(|v| v.as_str()).unwrap_or("")
}

/// What a tool call is about to do and which rules it trips: (subject, host it concerns, findings).
pub fn classify(tool: &str, args: &serde_json::Value, page: &Page) -> (String, String, Vec<Finding>) {
    // Playwright MCP names the element `target` (0.0.83; `ref` before); `element` is the agent's
    // own description of it.
    let target = |args: &serde_json::Value| {
        let described = str_arg(args, "element");
        let r = Some(str_arg(args, "target")).filter(|t| !t.is_empty()).unwrap_or(str_arg(args, "ref"));
        let (role, name) = page.refs.get(r).cloned().unwrap_or_default();
        let label = if !name.is_empty() { name.clone() } else { described.to_string() };
        (format!("{described} {role} {name}"), label)
    };
    let here = host_of(&page.url);
    let mut out = Vec::new();
    let mut f = |level, rule: &str, text: String| out.push(Finding { level, rule: rule.into(), text });
    let subject = match tool {
        "browser_click" | "browser_drag" | "browser_select_option" | "browser_check" | "browser_uncheck" => {
            // A drag counts by where it ends (where it lands is what acts).
            let args = &if tool == "browser_drag" {
                serde_json::json!({ "element": format!("{} {}", str_arg(args, "startElement"), str_arg(args, "endElement")), "target": str_arg(args, "endTarget") })
            } else {
                args.clone()
            };
            let (all, label) = target(args);
            if let Some(w) = matches(&all, IRREVERSIBLE) {
                f(Level::Warn, "irreversible", format!("되돌리기 어려운 동작일 수 있어요 (\"{w}\")"));
            }
            format!("\"{label}\" 누르기")
        }
        "browser_type" => {
            let (all, label) = target(args);
            if matches(&all, SENSITIVE).is_some() {
                f(Level::Danger, "sensitive-input", "비밀번호·카드·주민등록번호 같은 칸에 입력해요".into());
            }
            if args.get("submit").and_then(|v| v.as_bool()) == Some(true) {
                f(Level::Warn, "submit", "입력한 뒤 양식을 제출해요".into());
            }
            format!("\"{label}\"에 입력")
        }
        // Keys go to whatever has focus, so which field it is can't be seen: typed text is asked
        // about where a login is lent, and Enter counts as submitting.
        "browser_press_sequentially" => {
            f(Level::Warn, "blind-input", "어느 칸인지 확인할 수 없는 곳에 키보드로 입력해요".into());
            if args.get("submit").and_then(|v| v.as_bool()) == Some(true) {
                f(Level::Warn, "submit", "입력한 뒤 양식을 제출해요".into());
            }
            "키보드로 입력".into()
        }
        "browser_press_key" | "browser_keydown" => {
            let key = str_arg(args, "key");
            if key.eq_ignore_ascii_case("enter") {
                f(Level::Warn, "submit", "Enter 키로 양식을 제출할 수 있어요".into());
            } else if key.chars().count() == 1 {
                f(Level::Warn, "blind-input", "어느 칸인지 확인할 수 없는 곳에 키보드로 입력해요".into());
            }
            format!("{key} 키 누르기")
        }
        "browser_fill_form" => {
            let fields = args.get("fields").and_then(|v| v.as_array()).cloned().unwrap_or_default();
            let field = |x: &serde_json::Value| {
                let r = Some(str_arg(x, "target")).filter(|t| !t.is_empty()).unwrap_or(str_arg(x, "ref"));
                target(&serde_json::json!({ "element": format!("{} {}", str_arg(x, "element"), str_arg(x, "name")), "ref": r }))
            };
            let names: Vec<String> = fields.iter().map(|x| field(x).1).collect();
            let sensitive = fields.iter().any(|x| matches(&field(x).0, SENSITIVE).is_some());
            if sensitive {
                f(Level::Danger, "sensitive-input", "비밀번호·카드·주민등록번호 같은 칸에 입력해요".into());
            }
            format!("양식 채우기: {}", names.join(", "))
        }
        "browser_file_upload" | "browser_drop" => {
            let paths: Vec<String> = args.get("paths").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|p| p.as_str().map(String::from)).collect()).unwrap_or_default();
            f(Level::Warn, "upload", format!("이 컴퓨터의 파일을 페이지에 올려요: {}", if paths.is_empty() { "(파일)".into() } else { paths.join(", ") }));
            "파일 올리기".into()
        }
        "browser_navigate" => {
            let url = str_arg(args, "url");
            let host = host_of(url);
            if !host.is_empty() && !is_local(&host) && !page.hosts.contains(&host) {
                f(Level::Warn, "new-site", format!("이 작업에서 처음 가는 사이트예요: {host}"));
            }
            return (format!("{url} 열기"), host, out);
        }
        // A new tab opens an address just as navigating does.
        "browser_tabs" if str_arg(args, "action") == "new" && !str_arg(args, "url").is_empty() => {
            return classify("browser_navigate", args, page);
        }
        "browser_tabs" | "browser_navigate_back" | "browser_navigate_forward" | "browser_reload" | "browser_close" | "browser_keyup" | "browser_console_clear" | "browser_network_clear" => tool.to_string(),
        "browser_evaluate" | "browser_run_code_unsafe" => {
            f(Level::Warn, "script", "페이지 안에서 에이전트가 쓴 스크립트를 실행해요".into());
            "페이지에서 스크립트 실행".into()
        }
        "browser_handle_dialog" => {
            if args.get("accept").and_then(|v| v.as_bool()) == Some(true) {
                f(Level::Info, "dialog", "페이지의 확인 창을 수락해요".into());
            }
            "확인 창에 답하기".into()
        }
        t if READ_ONLY.contains(&t) => t.to_string(),
        // Only what is known passes on its own: a tool this list doesn't have (a newer
        // Playwright MCP's, or one off by default) is asked about.
        other => {
            f(Level::Warn, "unknown-action", format!("Pado가 아직 모르는 브라우저 도구예요: {other}"));
            other.to_string()
        }
    };
    (subject, here, out)
}

// ------------------------------------------------------------------------------- The relay

/// Playwright MCP tools that only look (they pass the relay without asking Pado).
const READ_ONLY: &[&str] = &[
    "browser_snapshot", "browser_take_screenshot", "browser_console_messages", "browser_network_requests", "browser_network_request",
    "browser_wait_for", "browser_find", "browser_hover", "browser_resize", "browser_emulate_media",
];

/// `pado --mcp-gate [--desktop] --space <id> -- <program> <args…>`: sits between the agent and
/// Playwright MCP (or, with `--desktop`, the desktop tool) and holds risky tool calls until Pado
/// answers. Returns the exit code.
pub fn relay_main() -> i32 {
    let args: Vec<String> = std::env::args().collect();
    let space = args.iter().position(|a| a == "--space").and_then(|i| args.get(i + 1)).cloned().unwrap_or_default();
    let Some(sep) = args.iter().position(|a| a == "--") else { return 2 };
    if args[..sep].iter().any(|a| a == "--desktop") {
        return relay_desktop(&space, &args[sep + 1..]);
    }
    let Some(program) = args.get(sep + 1) else { return 2 };
    let port = std::env::var("PADO_GATE_PORT").ok().and_then(|p| p.parse::<u16>().ok());
    let token = std::env::var("PADO_GATE_TOKEN").unwrap_or_default();

    let mut child = match hidden_command(program).args(&args[sep + 2..]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("pado gate: {program}: {e}");
            return 1;
        }
    };
    let to_server = Arc::new(Mutex::new(child.stdin.take().unwrap()));
    let from_server = child.stdout.take().unwrap();
    let to_agent = Arc::new(Mutex::new(std::io::stdout()));
    let page = Arc::new(Mutex::new(Page::default()));

    // Navigations in flight, by request id: their replies say whether Pado's memory has notes on the site.
    let navigating: Arc<Mutex<HashSet<String>>> = Arc::default();
    let memory = std::env::var("PADO_MEMORY_DIR").ok().filter(|d| !d.is_empty()).map(std::path::PathBuf::from);

    // Server → agent, noting the page as it goes by.
    let (out, pg, nav) = (to_agent.clone(), page.clone(), navigating.clone());
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(from_server).lines().map_while(Result::ok) {
            let mut line = line;
            if let Ok(mut msg) = serde_json::from_str::<serde_json::Value>(&line) {
                for c in msg["result"]["content"].as_array().into_iter().flatten() {
                    if let Some(t) = c["text"].as_str() {
                        pg.lock().unwrap().update(t);
                    }
                }
                let arrived = nav.lock().unwrap().remove(&msg["id"].to_string());
                if let (true, Some(dir)) = (arrived, &memory) {
                    let host = host_of(&pg.lock().unwrap().url);
                    let titles = crate::memory::site_titles(dir, &host);
                    if let (false, Some(content)) = (titles.is_empty(), msg["result"]["content"].as_array_mut()) {
                        content.push(serde_json::json!({ "type": "text", "text": format!(
                            "[Pado 기억] 이 사이트({host})에 대한 메모가 {}개 있어요: {}. 필요하면 memory_search(kind=\"site\")로 읽어 보세요.",
                            titles.len(), titles.join(", ")
                        ) }));
                        line = msg.to_string();
                    }
                }
            }
            let mut o = out.lock().unwrap();
            let _ = writeln!(o, "{line}");
            let _ = o.flush();
        }
    });

    // Agent → server, holding risky calls.
    let send = |to: &Arc<Mutex<std::process::ChildStdin>>, line: &str| {
        let mut s = to.lock().unwrap();
        let _ = writeln!(s, "{line}");
        let _ = s.flush();
    };
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let msg: Option<serde_json::Value> = serde_json::from_str(&line).ok();
        let call = msg.as_ref().filter(|m| m["method"] == "tools/call");
        let Some(call) = call else {
            send(&to_server, &line);
            continue;
        };
        let tool = call["params"]["name"].as_str().unwrap_or("").to_string();
        if tool == "browser_navigate" {
            navigating.lock().unwrap().insert(call["id"].to_string());
        }
        let (subject, host, mut findings) = classify(&tool, &call["params"]["arguments"], &page.lock().unwrap());
        // Looking changes nothing and passes. Anything else goes to Pado, whose policy may ask
        // about every action; with nothing found it answers at once.
        if READ_ONLY.contains(&tool.as_str()) && findings.is_empty() {
            send(&to_server, &line);
            continue;
        }
        if findings.is_empty() {
            findings.push(Finding { level: Level::Info, rule: "action".into(), text: "브라우저에서 동작해요".into() });
        }
        let place = page.lock().unwrap().url.clone();
        let to = call["params"]["arguments"]["url"].as_str().filter(|_| tool == "browser_navigate" || tool == "browser_tabs").unwrap_or("");
        let place = if to.is_empty() { place } else { to.to_string() };
        let step = step_of(&tool, &call["params"]["arguments"], &page.lock().unwrap(), &findings);
        let ask = serde_json::json!({ "token": token, "space": space, "subject": subject, "place": place, "host": host, "findings": findings, "step": step });
        let (to, out, id, line) = (to_server.clone(), to_agent.clone(), call["id"].clone(), line.clone());
        std::thread::spawn(move || {
            let allow = port.is_some_and(|p| ask_pado(p, &ask).unwrap_or(false));
            if allow {
                send(&to, &line);
            } else {
                let refused = serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "content": [{ "type": "text", "text": format!("사용자가 이 동작을 허락하지 않았어요: {}. 다른 방법을 찾거나 사용자에게 물어보세요.", ask["subject"].as_str().unwrap_or("")) }], "isError": true },
                });
                let mut o = out.lock().unwrap();
                let _ = writeln!(o, "{refused}");
                let _ = o.flush();
            }
        });
    }
    drop(to_server);
    let _ = child.wait();
    let _ = reader.join();
    0
}

/// The relay for the desktop tool: the same as the browser's, judged by the desktop rules. What
/// the agent may never do is refused here without asking; looking passes; anything else goes to
/// Pado, whose policy says whether to ask. Desktop actions are not kept as flow steps.
fn relay_desktop(space: &str, command: &[String]) -> i32 {
    let Some(program) = command.first() else { return 2 };
    let port = std::env::var("PADO_GATE_PORT").ok().and_then(|p| p.parse::<u16>().ok());
    let token = std::env::var("PADO_GATE_TOKEN").unwrap_or_default();
    let mut child = match hidden_command(program).args(&command[1..]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("pado gate: {program}: {e}");
            return 1;
        }
    };
    let to_server = Arc::new(Mutex::new(child.stdin.take().unwrap()));
    let from_server = child.stdout.take().unwrap();
    let to_agent = Arc::new(Mutex::new(std::io::stdout()));
    let view = Arc::new(Mutex::new(crate::desktop::View::default()));
    let (out, seen) = (to_agent.clone(), view.clone());
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(from_server).lines().map_while(Result::ok) {
            if let Ok(msg) = serde_json::from_str::<serde_json::Value>(&line) {
                for c in msg["result"]["content"].as_array().into_iter().flatten() {
                    if let Some(t) = c["text"].as_str() {
                        seen.lock().unwrap().update(t);
                    }
                }
            }
            let mut o = out.lock().unwrap();
            let _ = writeln!(o, "{line}");
            let _ = o.flush();
        }
    });
    let send = |to: &Arc<Mutex<std::process::ChildStdin>>, line: &str| {
        let mut s = to.lock().unwrap();
        let _ = writeln!(s, "{line}");
        let _ = s.flush();
    };
    let answer = |out: &Arc<Mutex<std::io::Stdout>>, id: &serde_json::Value, text: String| {
        let refused = serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": { "content": [{ "type": "text", "text": text }], "isError": true } });
        let mut o = out.lock().unwrap();
        let _ = writeln!(o, "{refused}");
        let _ = o.flush();
    };
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let msg: Option<serde_json::Value> = serde_json::from_str(&line).ok();
        let Some(call) = msg.as_ref().filter(|m| m["method"] == "tools/call") else {
            send(&to_server, &line);
            continue;
        };
        let tool = call["params"]["name"].as_str().unwrap_or("").to_string();
        if let Some(why) = crate::desktop::refused(&tool) {
            answer(&to_agent, &call["id"], format!("Pado가 막았어요: {why}"));
            continue;
        }
        let (subject, mut findings) = crate::desktop::classify(&tool, &call["params"]["arguments"], &view.lock().unwrap());
        if crate::desktop::looking(&tool) && findings.is_empty() {
            send(&to_server, &line);
            continue;
        }
        if findings.is_empty() {
            findings.push(Finding { level: Level::Info, rule: "action".into(), text: "데스크톱 앱에서 동작해요".into() });
        }
        let ask = serde_json::json!({ "token": token, "space": space, "subject": subject, "place": "", "host": "", "findings": findings, "kind": "desktop" });
        let (to, out, id, line) = (to_server.clone(), to_agent.clone(), call["id"].clone(), line.clone());
        std::thread::spawn(move || {
            if port.is_some_and(|p| ask_pado(p, &ask).unwrap_or(false)) {
                send(&to, &line);
            } else {
                answer(&out, &id, format!("사용자가 이 동작을 허락하지 않았어요: {}. 다른 방법을 찾거나 사용자에게 물어보세요.", ask["subject"].as_str().unwrap_or("")));
            }
        });
    }
    drop(to_server);
    let _ = child.wait();
    let _ = reader.join();
    0
}

/// One browser action as a flow step (engine 4): what was done to which element (its role and name
/// from the page), on which page. A value typed into a secret field is never kept.
fn step_of(tool: &str, args: &serde_json::Value, page: &Page, findings: &[Finding]) -> serde_json::Value {
    let target = |args: &serde_json::Value, prefix: &str| {
        let t = args.get(format!("{prefix}target")).or_else(|| args.get(format!("{prefix}ref"))).and_then(|v| v.as_str()).unwrap_or("");
        let (role, name) = page.refs.get(t).cloned().unwrap_or_default();
        let element = args.get(format!("{prefix}element")).and_then(|v| v.as_str()).unwrap_or("");
        serde_json::json!({ "role": role, "name": name, "element": element })
    };
    let secret = findings.iter().any(|f| f.rule == "sensitive-input");
    let mut step = serde_json::json!({ "tool": tool, "url": page.url });
    match tool {
        "browser_navigate" => step["to"] = args["url"].clone(),
        "browser_click" | "browser_select_option" | "browser_type" | "browser_hover" => {
            step["target"] = target(args, "");
            if tool == "browser_type" {
                step["text"] = if secret { serde_json::Value::Null } else { args["text"].clone() };
                step["secret"] = secret.into();
                step["submit"] = args["submit"].clone();
            }
            if tool == "browser_select_option" {
                step["values"] = args["values"].clone();
            }
        }
        "browser_fill_form" => {
            let fields: Vec<serde_json::Value> = args["fields"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|f| {
                    let mut t = target(f, "");
                    let sensitive = matches(&format!("{} {} {}", f["name"].as_str().unwrap_or(""), t["name"].as_str().unwrap_or(""), t["element"].as_str().unwrap_or("")), SENSITIVE).is_some();
                    t["field"] = f["name"].clone();
                    t["value"] = if sensitive { serde_json::Value::Null } else { f["value"].clone() };
                    t["secret"] = sensitive.into();
                    t
                })
                .collect();
            step["fields"] = fields.into();
        }
        "browser_drag" => {
            step["from"] = target(args, "start");
            step["to"] = target(args, "end");
        }
        "browser_press_key" => step["key"] = args["key"].clone(),
        "browser_handle_dialog" => step["accept"] = args["accept"].clone(),
        _ => {}
    }
    step
}

/// Asks Pado and waits for the user's answer. Anything wrong on the way counts as "no".
fn ask_pado(port: u16, ask: &serde_json::Value) -> std::io::Result<bool> {
    let mut stream = TcpStream::connect(("127.0.0.1", port))?;
    writeln!(stream, "{ask}")?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    Ok(serde_json::from_str::<serde_json::Value>(&line).ok().and_then(|v| v["allow"].as_bool()).unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn page() -> Page {
        let mut p = Page::default();
        p.update("### Page\n- Page URL: https://shop.example.com/cart\n### Snapshot\n```yaml\n- generic [ref=e1]:\n  - button \"결제하기\" [ref=e5] [cursor=pointer]\n  - textbox \"비밀번호\" [ref=e6]\n  - textbox \"검색\" [ref=e7]\n  - link \"Order history\" [ref=e8]\n  - button \"Border settings\" [ref=e9]\n```");
        p
    }

    #[test]
    fn reads_page_and_refs() {
        let p = page();
        assert_eq!(p.url, "https://shop.example.com/cart");
        assert!(p.hosts.contains("shop.example.com"));
        assert_eq!(p.refs["e5"], ("button".to_string(), "결제하기".to_string()));
    }

    #[test]
    fn flags_risky_browser_actions() {
        let p = page();
        let rules = |tool: &str, args: serde_json::Value| classify(tool, &args, &p).2.into_iter().map(|f| (f.rule, f.level)).collect::<Vec<_>>();
        assert_eq!(rules("browser_click", json!({ "element": "the button", "target": "e5" })), [("irreversible".into(), Level::Warn)]);
        assert_eq!(rules("browser_drag", json!({ "startElement": "item", "startTarget": "e7", "endElement": "zone", "endTarget": "e5" })).len(), 1);
        assert!(rules("browser_fill_form", json!({ "fields": [{ "element": "field", "target": "e6", "name": "pw", "type": "textbox", "value": "x" }] })).iter().any(|(r, _)| r == "sensitive-input"));
        assert_eq!(rules("browser_type", json!({ "element": "field", "ref": "e6", "text": "x" })), [("sensitive-input".into(), Level::Danger)]);
        assert!(rules("browser_type", json!({ "element": "Search", "ref": "e7", "text": "shoes" })).is_empty());
        assert_eq!(rules("browser_type", json!({ "element": "Search", "ref": "e7", "text": "shoes", "submit": true })), [("submit".into(), Level::Warn)]);
        // Looking at orders isn't placing one; and English words count only whole ("Border" isn't "order").
        assert!(rules("browser_click", json!({ "element": "link", "ref": "e8" })).is_empty());
        assert!(rules("browser_click", json!({ "element": "settings", "ref": "e9" })).is_empty());
        assert_eq!(rules("browser_click", json!({ "element": "Place order button" })).len(), 1);
        assert_eq!(rules("browser_file_upload", json!({ "paths": ["C:\\a.txt"] }))[0].0, "upload");
        assert_eq!(rules("browser_evaluate", json!({ "function": "() => 1" }))[0].0, "script");
        assert!(rules("browser_snapshot", json!({})).is_empty());
        assert!(rules("browser_fill_form", json!({ "fields": [{ "name": "Card number", "type": "textbox", "ref": "e99", "value": "4111" }] })).iter().any(|(r, l)| r == "sensitive-input" && *l == Level::Danger));
        // The ways round those: keys typed into whatever has focus, Enter, a box ticked, a new tab.
        assert_eq!(rules("browser_press_sequentially", json!({ "text": "hunter2", "submit": true })), [("blind-input".into(), Level::Warn), ("submit".into(), Level::Warn)]);
        assert_eq!(rules("browser_press_key", json!({ "key": "Enter" })), [("submit".into(), Level::Warn)]);
        assert_eq!(rules("browser_keydown", json!({ "key": "x" })), [("blind-input".into(), Level::Warn)]);
        assert!(rules("browser_press_key", json!({ "key": "ArrowDown" })).is_empty());
        assert_eq!(rules("browser_check", json!({ "element": "box", "target": "e5" })), [("irreversible".into(), Level::Warn)]);
        let tab = classify("browser_tabs", &json!({ "action": "new", "url": "https://evil.example.net/?q=data" }), &p);
        assert_eq!((tab.1.as_str(), tab.2[0].rule.as_str()), ("evil.example.net", "new-site"));
        assert!(rules("browser_tabs", json!({ "action": "select", "index": 1 })).is_empty());
        assert_eq!(rules("browser_mouse_click_xy", json!({ "x": 1, "y": 2 })), [("unknown-action".into(), Level::Warn)]);
        assert!(rules("browser_hover", json!({ "element": "x", "target": "e5" })).is_empty());
    }

    /// Every tool @playwright/mcp@0.0.83 has (playwright-core's lib/coreBundle.js), those off by
    /// default too.
    const PLAYWRIGHT_TOOLS: &[&str] = &[
        "browser_annotate", "browser_check", "browser_click", "browser_close", "browser_console_clear", "browser_console_messages",
        "browser_cookie_clear", "browser_cookie_delete", "browser_cookie_get", "browser_cookie_list", "browser_cookie_set", "browser_drag",
        "browser_drop", "browser_emulate_media", "browser_evaluate", "browser_file_upload", "browser_fill_form", "browser_find",
        "browser_generate_locator", "browser_get_config", "browser_handle_dialog", "browser_hide_highlight", "browser_highlight", "browser_hover",
        "browser_keydown", "browser_keyup", "browser_localstorage_clear", "browser_localstorage_delete", "browser_localstorage_get",
        "browser_localstorage_list", "browser_localstorage_set", "browser_mouse_click_xy", "browser_mouse_down", "browser_mouse_drag_xy",
        "browser_mouse_move_xy", "browser_mouse_up", "browser_mouse_wheel", "browser_navigate", "browser_navigate_back", "browser_navigate_forward",
        "browser_network_clear", "browser_network_request", "browser_network_requests", "browser_network_state_set", "browser_pdf_save",
        "browser_press_key", "browser_press_sequentially", "browser_reload", "browser_resize", "browser_resume", "browser_route",
        "browser_route_list", "browser_run_code_unsafe", "browser_select_option", "browser_sessionstorage_clear", "browser_sessionstorage_delete",
        "browser_sessionstorage_get", "browser_sessionstorage_list", "browser_sessionstorage_set", "browser_set_storage_state", "browser_snapshot",
        "browser_start_recording", "browser_start_tracing", "browser_start_video", "browser_stop_recording", "browser_stop_tracing",
        "browser_stop_video", "browser_storage_state", "browser_tabs", "browser_take_screenshot", "browser_type", "browser_uncheck",
        "browser_unroute", "browser_verify_element_visible", "browser_verify_list_visible", "browser_verify_text_visible", "browser_verify_value",
        "browser_video_chapter", "browser_video_hide_actions", "browser_video_show_actions", "browser_wait_for", "browser_webmcp_call",
        "browser_webmcp_list",
    ];

    #[test]
    fn every_browser_tool_only_looks_has_its_rules_or_is_asked_about_on_a_lent_site() {
        assert_eq!(PLAYWRIGHT_MCP, "@playwright/mcp@0.0.83", "a new Playwright MCP: list its tools above, and give the new ones rules in classify");
        // Acting tools whose rules were written for them: they ask when their arguments trip one.
        let ruled = [
            "browser_click", "browser_drag", "browser_select_option", "browser_check", "browser_uncheck", "browser_type", "browser_fill_form",
            "browser_navigate", "browser_tabs", "browser_press_key", "browser_keydown", "browser_handle_dialog",
            // Move about or tidy up, and type nothing.
            "browser_navigate_back", "browser_navigate_forward", "browser_reload", "browser_close", "browser_keyup", "browser_console_clear", "browser_network_clear",
        ];
        let p = page();
        // Even asking only about danger, a lent site is asked about.
        let loose = Policy { ask_at: Level::Danger, block_at: None };
        for tool in PLAYWRIGHT_TOOLS {
            let findings = classify(tool, &json!({}), &p).2;
            if READ_ONLY.contains(tool) {
                assert!(findings.is_empty(), "{tool}: {findings:?}");
            } else if !ruled.contains(tool) {
                assert_eq!(lent_verdict(loose.verdict(&findings), true, &findings), Verdict::Ask, "{tool} passes on a lent site");
                assert_eq!(Policy::default().verdict(&findings), Verdict::Ask, "{tool} passes by default");
            }
        }
    }

    #[test]
    fn runner_steps_follow_the_same_rules() {
        let pay = classify_step(&json!({ "tool": "browser_click", "url": "http://localhost:5199/", "target": { "role": "button", "name": "결제하기" } }));
        assert_eq!(pay.2[0].rule, "irreversible");
        let pw = classify_step(&json!({ "tool": "browser_type", "url": "https://a.test/", "target": { "role": "textbox", "name": "비밀번호" } }));
        assert_eq!(pw.2[0].level, Level::Danger);
        assert!(classify_step(&json!({ "tool": "browser_type", "url": "https://a.test/", "target": { "role": "textbox", "name": "검색" } })).2.is_empty());
        assert_eq!(classify_step(&json!({ "tool": "browser_navigate", "url": "about:blank", "to": "https://new.example/" })).2[0].rule, "new-site");
        assert!(classify_step(&json!({ "tool": "browser_navigate", "url": "about:blank", "to": "http://localhost:5199/" })).2.is_empty());
    }

    #[test]
    fn flow_steps_name_the_element_and_drop_secrets() {
        let p = page();
        let pay = step_of("browser_click", &json!({ "element": "pay", "target": "e5" }), &p, &[]);
        assert_eq!((pay["target"]["role"].as_str(), pay["target"]["name"].as_str()), (Some("button"), Some("결제하기")));
        let sensitive = [Finding { level: Level::Danger, rule: "sensitive-input".into(), text: String::new() }];
        let pw = step_of("browser_type", &json!({ "element": "pw", "target": "e6", "text": "hunter2" }), &p, &sensitive);
        assert!(pw["text"].is_null() && pw["secret"] == true);
        let form = step_of("browser_fill_form", &json!({ "fields": [{ "name": "Card number", "target": "e9", "value": "4111" }, { "name": "검색", "target": "e7", "value": "shoes" }] }), &p, &[]);
        assert!(form["fields"][0]["value"].is_null() && form["fields"][1]["value"] == "shoes");
        assert_eq!(step_of("browser_navigate", &json!({ "url": "https://x.test/" }), &p, &[])["to"], "https://x.test/");
    }

    #[test]
    fn new_sites_but_not_local_or_visited_ones() {
        let p = page();
        let nav = |url: &str| classify("browser_navigate", &json!({ "url": url }), &p).2;
        assert_eq!(nav("https://evil.example.net/x")[0].rule, "new-site");
        assert!(nav("https://shop.example.com/other").is_empty());
        assert!(nav("http://localhost:5173/").is_empty());
        assert!(nav("http://app.localhost/").is_empty());
    }

    #[test]
    fn lent_sites_always_ask_before_acting() {
        let submit = vec![Finding { level: Level::Warn, rule: "submit".into(), text: String::new() }];
        let new_site = vec![Finding { level: Level::Warn, rule: "new-site".into(), text: String::new() }];
        assert_eq!(lent_verdict(Verdict::Go, true, &submit), Verdict::Ask);
        assert_eq!(lent_verdict(Verdict::Go, false, &submit), Verdict::Go);
        assert_eq!(lent_verdict(Verdict::Go, true, &new_site), Verdict::Go);
        assert_eq!(lent_verdict(Verdict::Block, true, &submit), Verdict::Block);
        let unknown = vec![Finding { level: Level::Warn, rule: "unknown-action".into(), text: String::new() }];
        assert_eq!(lent_verdict(Verdict::Go, true, &unknown), Verdict::Ask);
    }

    #[test]
    fn policy_asks_from_warnings() {
        let f = |level| vec![Finding { level, rule: "r".into(), text: String::new() }];
        let p = Policy::default();
        assert_eq!(p.verdict(&[]), Verdict::Go);
        assert_eq!(p.verdict(&f(Level::Info)), Verdict::Go);
        assert_eq!(p.verdict(&f(Level::Warn)), Verdict::Ask);
        assert_eq!(p.verdict(&f(Level::Danger)), Verdict::Ask);
        assert_eq!(Policy { block_at: Some(Level::Danger), ..Policy::default() }.verdict(&f(Level::Danger)), Verdict::Block);
    }

    /// Needs Node.js on PATH: `cargo test -- --ignored probe`.
    #[test]
    #[ignore]
    fn probes_a_server_and_reports_one_that_dies() {
        let dir = std::env::temp_dir().join(format!("pado-probe-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("server.js");
        std::fs::write(&script, r#"
const rl = require("readline").createInterface({ input: process.stdin });
const send = (m) => process.stdout.write(JSON.stringify(m) + "\n");
rl.on("line", (l) => { const m = JSON.parse(l);
  if (m.method === "initialize") send({ jsonrpc: "2.0", id: m.id, result: { protocolVersion: "2025-06-18", capabilities: { tools: {} }, serverInfo: { name: "demo", version: "1.2.3" } } });
  else if (m.method === "tools/list") send({ jsonrpc: "2.0", id: m.id, result: { tools: [{ name: "read_note", description: "Reads" }, { name: "delete_note", description: "Deletes" }] } });
});"#).unwrap();
        let server = |args: Vec<String>| crate::registry::McpServer { id: "t".into(), name: "t".into(), command: "node".into(), args, enabled: true, ..Default::default() };
        let p = probe_in(&server(vec![script.to_string_lossy().into_owned()]), &dir).unwrap();
        assert_eq!((p.server.as_str(), p.version.as_str()), ("demo", "1.2.3"));
        assert_eq!(p.tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["read_note", "delete_note"]);
        let dead = probe_in(&server(vec![dir.join("missing.js").to_string_lossy().into_owned()]), &dir).err().unwrap_or_default();
        assert!(dead.starts_with("서버가 답하기 전에 끝났어요"), "{dead}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hosts_and_dates() {
        assert_eq!(host_of("https://User@Example.COM:8443/a?b"), "example.com");
        assert_eq!(host_of("http://[::1]:3000/"), "[::1]");
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(1_794_096_000_000), "2026-11-08");
    }

    #[test]
    fn a_tool_goes_behind_the_relay_with_its_secrets_apart() {
        let server = relayed("pado.exe".into(), "task-1", (4567, "tok".into()), playwright(vec!["--browser".into(), "msedge".into()]), Default::default());
        let tail = ["npx", "-y", PLAYWRIGHT_MCP, "--no-webmcp", "--browser", "msedge"];
        assert_eq!(server.args[..4], ["--mcp-gate", "--space", "task-1", "--"]);
        assert!(server.args.ends_with(&tail.map(String::from)));
        // The way in to Pado is not on the command line.
        assert!(!server.args.iter().any(|a| a.contains("4567") || a.contains("tok")));
        assert_eq!(server.given, [("PADO_GATE_PORT".to_string(), "4567".to_string()), ("PADO_GATE_TOKEN".to_string(), "tok".to_string())]);
        // Asking less or no longer blocking is loosening; asking more is not.
        let policy = |ask_at, block: bool| Policy { ask_at, block_at: block.then_some(Level::Danger) };
        assert!(loosens(&policy(Level::Warn, false), &policy(Level::Danger, false)) && loosens(&policy(Level::Warn, true), &policy(Level::Warn, false)));
        assert!(!loosens(&policy(Level::Warn, false), &policy(Level::Info, true)) && !loosens(&policy(Level::Warn, false), &policy(Level::Warn, false)));
    }

    #[test]
    fn a_stranger_cannot_make_the_gate_read_without_end() {
        assert!(same_token("abc", "abc") && !same_token("abd", "abc") && !same_token("ab", "abc") && !same_token("", "abc"));
        let host: Arc<dyn Host> = Arc::new(crate::DirHost(std::env::temp_dir().join(format!("pado-gate-long-{}", std::process::id()))));
        let (port, _) = ensure(host, &Gate::default()).unwrap();
        let stranger = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let mut writer = stranger.try_clone().unwrap();
        // More than a line may hold, and no line break: the gate stops reading and hangs up.
        std::thread::spawn(move || {
            let chunk = vec![b'a'; 64 * 1024];
            for _ in 0..(2 * FIRST_LINE_BYTES as usize / chunk.len()) {
                if writer.write_all(&chunk).is_err() {
                    break;
                }
            }
        });
        stranger.set_read_timeout(Some(std::time::Duration::from_secs(20))).unwrap();
        let mut line = String::new();
        match BufReader::new(stranger).read_line(&mut line) {
            Ok(n) => assert_eq!(n, 0, "{line}"),
            Err(e) => assert!(!matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock), "the gate kept reading: {e}"),
        }
    }

    #[test]
    fn dont_ask_again_is_for_a_site_that_is_known() {
        let host = crate::DirHost(std::env::temp_dir().join(format!("pado-gate-remember-{}", std::process::id())));
        let gate = Gate::default();
        let held = |id: &str, place: &str| {
            let (tx, rx) = mpsc::channel();
            let report = Report { id: id.into(), at: 1, kind: "browser".into(), subject: "x".into(), place: place.into(), space: Some("task".into()), findings: vec![Finding { level: Level::Warn, rule: "irreversible".into(), text: "t".into() }], verdict: Verdict::Ask, decision: None };
            gate.0.pending.lock().unwrap().insert(id.into(), (report, tx));
            rx
        };
        // The page isn't known: allowed this once, and nothing is remembered.
        let answered = held("a", "");
        answer(&host, &gate, "a", true, true).unwrap();
        assert!(answered.recv().unwrap() && gate.0.remembered.lock().unwrap().is_empty());
        // A known site: remembered for that task, that rule and that site.
        let answered = held("b", "https://shop.example.com/account");
        answer(&host, &gate, "b", true, true).unwrap();
        assert!(answered.recv().unwrap());
        assert!(gate.0.remembered.lock().unwrap().contains(&("task".to_string(), "irreversible".to_string(), "shop.example.com".to_string())));
        // Closing the task forgets it.
        close_space(&gate, "task");
        assert!(gate.0.remembered.lock().unwrap().is_empty());
    }

    /// A site that puts a secret in its address (`?token=…`) doesn't leave it in the log: the
    /// query and fragment of every address in the report are cut before it is written.
    #[test]
    fn the_log_keeps_no_query_of_an_address() {
        assert_eq!(without_queries("https://x.test/cb?token=SECRET#f"), "https://x.test/cb?…");
        assert_eq!(without_queries("https://x.test/a#access_token=SECRET 열기"), "https://x.test/a#… 열기");
        assert_eq!(without_queries("흐름: https://a.test/?q=1 → http://b.test/p"), "흐름: https://a.test/?… → http://b.test/p");
        assert_eq!(without_queries("C:/work/skill?.md and plain text"), "C:/work/skill?.md and plain text");
        assert_eq!(without_queries(""), "");
        let host = crate::DirHost(std::env::temp_dir().join(format!("pado-gate-log-{}", std::process::id())));
        let r = report(&host, "browser".into(), "https://x.test/cb?token=SECRET 열기".into(), "https://x.test/cb?token=SECRET#also=SECRET".into(), Some("t1".into()), vec![]);
        // What is shown stays whole; only what is written is cut.
        assert!(r.place.contains("SECRET"));
        let written = std::fs::read_to_string(host.0.join("gate-log").join(format!("{}.jsonl", date(r.at)))).unwrap();
        let _ = std::fs::remove_dir_all(&host.0);
        assert!(!written.contains("SECRET") && !written.contains("token="), "{written}");
        assert!(written.contains(r#""place":"https://x.test/cb?…""#) && written.contains("https://x.test/cb?… 열기"), "{written}");
    }
}
