//! Engine 2, the verification gate (docs/verification-gate-plan.md): one report format, one policy
//! and one log for whatever needs checking before it reaches the user's computer or code.
//!
//! The first thing it guards is the agent's browser. The agent's Playwright MCP runs behind a relay
//! (this same program, started with `--mcp-gate`), which sees every tool call. A risky one is held
//! while the relay asks Pado over a local connection; Pado shows the question in the task and
//! answers when the user chooses. Held at the tool, so an agent that can't ask mid-run (Codex) waits
//! too. This guards against mistakes and against pages steering the agent; an agent with a shell
//! that sets out to get around it could (the browser's CDP port is local), which the plan notes.
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{mpsc, Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager};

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

/// When to ask and when to refuse outright. Decided here, never by the page.
pub struct Policy {
    pub ask_at: Level,
    pub block_at: Option<Level>,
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
fn date(ms: u64) -> String {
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

/// Appends a decided report to gate-log/<date>.jsonl. What was typed is never in a report.
fn log(app: &AppHandle, report: &Report) {
    let Ok(dir) = app.path().app_local_data_dir().map(|d| d.join("gate-log")) else { return };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join(format!("{}.jsonl", date(report.at)))) {
        let _ = writeln!(f, "{}", serde_json::to_string(report).unwrap_or_default());
    }
}

// ------------------------------------------------------------------------------- Pado's side

#[derive(Default)]
pub struct Gate {
    listener: Mutex<Option<(u16, String)>>,
    pending: Mutex<HashMap<String, (Report, mpsc::Sender<bool>)>>,
    /// (space, rule, host) the user said not to ask about again in that task.
    remembered: Mutex<HashSet<(String, String, String)>>,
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
}

/// The local port and token relays use to ask; listening starts on first use.
pub fn ensure(app: &AppHandle) -> Result<(u16, String), String> {
    let gate = app.state::<Gate>();
    let mut l = gate.listener.lock().unwrap();
    if let Some(v) = l.clone() {
        return Ok(v);
    }
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let token = format!("{:032x}{:016x}", rand_u128(), now_ms());
    let (app2, token2) = (app.clone(), token.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (app, token) = (app2.clone(), token2.clone());
            std::thread::spawn(move || {
                let _ = serve(&app, &token, stream);
            });
        }
    });
    *l = Some((port, token.clone()));
    Ok((port, token))
}

/// Randomness for the token without another crate: the OS-seeded hasher keys.
fn rand_u128() -> u128 {
    use std::hash::{BuildHasher, Hasher};
    let a = std::collections::hash_map::RandomState::new().build_hasher().finish() as u128;
    let b = std::collections::hash_map::RandomState::new().build_hasher().finish() as u128;
    (a << 64) | b
}

fn serve(app: &AppHandle, token: &str, stream: TcpStream) -> std::io::Result<()> {
    let mut line = String::new();
    BufReader::new(stream.try_clone()?).read_line(&mut line)?;
    let Ok(ask) = serde_json::from_str::<Ask>(&line) else { return Ok(()) };
    if ask.token != token {
        return Ok(());
    }
    let allow = decide(app, ask);
    let mut stream = stream;
    writeln!(stream, "{}", serde_json::json!({ "allow": allow }))
}

fn decide(app: &AppHandle, ask: Ask) -> bool {
    let gate = app.state::<Gate>();
    let verdict = Policy::default().verdict(&ask.findings);
    let report = Report {
        id: format!("gate-{:x}", rand_u128()),
        at: now_ms(),
        kind: "browser".into(),
        subject: ask.subject,
        place: ask.place,
        space: Some(ask.space.clone()),
        findings: ask.findings,
        verdict,
        decision: None,
    };
    let finish = |mut r: Report, decision: &str, allow: bool| {
        r.decision = Some(decision.into());
        log(app, &r);
        allow
    };
    match verdict {
        Verdict::Go => return true,
        Verdict::Block => return finish(report, "blocked", false),
        Verdict::Ask => {}
    }
    let asking: Vec<&Finding> = report.findings.iter().filter(|f| f.level >= Level::Warn).collect();
    let known = gate.remembered.lock().unwrap();
    if !asking.is_empty() && asking.iter().all(|f| known.contains(&(ask.space.clone(), f.rule.clone(), ask.host.clone()))) {
        drop(known);
        return finish(report, "remembered", true);
    }
    drop(known);
    let (tx, rx) = mpsc::channel();
    gate.pending.lock().unwrap().insert(report.id.clone(), (report.clone(), tx));
    let _ = app.emit("gate-ask", &report);
    // Until the user answers, or the task's space closes (which drops the sender).
    let allow = rx.recv().unwrap_or(false);
    gate.pending.lock().unwrap().remove(&report.id);
    let _ = app.emit("gate-done", &report.id);
    finish(report, if allow { "allowed" } else { "denied" }, allow)
}

/// The questions waiting in a task's space (for a task view that opens after they were asked).
#[tauri::command]
pub fn gate_pending(app: AppHandle, space: String) -> Vec<Report> {
    let gate = app.state::<Gate>();
    let pending = gate.pending.lock().unwrap();
    let mut list: Vec<Report> = pending.values().filter(|(r, _)| r.space.as_deref() == Some(space.as_str())).map(|(r, _)| r.clone()).collect();
    list.sort_by_key(|r| r.at);
    list
}

/// The user's answer. `remember`: in this task, don't ask again about these rules on this site.
#[tauri::command]
pub fn gate_answer(app: AppHandle, id: String, allow: bool, remember: bool) -> Result<(), String> {
    let gate = app.state::<Gate>();
    let (report, tx) = {
        let pending = gate.pending.lock().unwrap();
        let (r, tx) = pending.get(&id).ok_or("이미 답했거나 끝난 질문이에요")?;
        (r.clone(), tx.clone())
    };
    if allow && remember {
        let host = host_of(&report.place);
        let mut known = gate.remembered.lock().unwrap();
        for f in report.findings.iter().filter(|f| f.level >= Level::Warn) {
            known.insert((report.space.clone().unwrap_or_default(), f.rule.clone(), host.clone()));
        }
    }
    tx.send(allow).map_err(|_| "이미 끝난 질문이에요".to_string())
}

/// The task's space is closing: its questions are answered "no" and what it remembered goes.
pub fn close_space(app: &AppHandle, space: &str) {
    let gate = app.state::<Gate>();
    gate.pending.lock().unwrap().retain(|_, (r, _)| r.space.as_deref() != Some(space));
    gate.remembered.lock().unwrap().retain(|(s, _, _)| s != space);
}

/// A report made in the page (the code check at the end of an agent's turn): Pado gives the verdict
/// by its own policy and logs it.
#[tauri::command]
pub fn gate_report(app: AppHandle, kind: String, subject: String, place: String, space: Option<String>, findings: Vec<Finding>) -> Report {
    let verdict = Policy::default().verdict(&findings);
    let report = Report { id: format!("gate-{:x}", rand_u128()), at: now_ms(), kind, subject, place, space, findings, verdict, decision: Some("reported".into()) };
    log(&app, &report);
    report
}

// ------------------------------------------------------------------------------- Tests

/// The project a folder belongs to: its repository (shared by the task copies made from it), or
/// the folder itself outside git.
fn project_key(cwd: &str) -> String {
    let out = crate::lsp::hidden_command("git").args(["rev-parse", "--path-format=absolute", "--git-common-dir"]).current_dir(cwd).output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_lowercase(),
        _ => cwd.to_lowercase(),
    }
}

fn tests_file(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("test-commands.json"))
}

/// project → the confirmed test command, or "" when the user chose not to run tests.
fn test_commands(app: &AppHandle) -> HashMap<String, String> {
    tests_file(app).ok().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// The usual test command for the project in `dir`, from the files at its top.
fn suggest_tests(dir: &std::path::Path) -> Option<String> {
    let has = |n: &str| dir.join(n).exists();
    if let Ok(pkg) = std::fs::read_to_string(dir.join("package.json")) {
        let test = serde_json::from_str::<serde_json::Value>(&pkg).ok().and_then(|p| p["scripts"]["test"].as_str().map(String::from));
        if test.is_some_and(|t| !t.contains("no test specified")) {
            return Some("npm test".into());
        }
    }
    if has("Cargo.toml") {
        return Some("cargo test".into());
    }
    if has("go.mod") {
        return Some("go test ./...".into());
    }
    if has("pytest.ini") || has("pyproject.toml") || has("setup.cfg") || has("tox.ini") || has("tests") && has("requirements.txt") {
        return Some("python -m pytest -q".into());
    }
    let sln = std::fs::read_dir(dir).ok()?.flatten().any(|e| e.path().extension().is_some_and(|x| x == "sln"));
    sln.then(|| "dotnet test".into())
}

#[derive(Serialize)]
pub struct TestInfo {
    /// The confirmed command, if any.
    command: Option<String>,
    /// The user chose not to run tests in this project.
    off: bool,
    suggestion: Option<String>,
}

fn checked_place(app: &AppHandle, cwd: &str) -> Result<(), String> {
    let workspaces = app.state::<crate::fs::Workspaces>();
    crate::fs::check_place(app, &workspaces, cwd).map_err(|_| "열린 폴더나 작업 복사본에서만 테스트를 실행할 수 있어요".to_string())
}

#[tauri::command]
pub async fn gate_test_info(app: AppHandle, cwd: String) -> Result<TestInfo, String> {
    checked_place(&app, &cwd)?;
    tauri::async_runtime::spawn_blocking(move || {
        let saved = test_commands(&app).get(&project_key(&cwd)).cloned();
        TestInfo {
            off: saved.as_deref() == Some(""),
            command: saved.filter(|c| !c.is_empty()),
            suggestion: suggest_tests(std::path::Path::new(&cwd)),
        }
    })
    .await
    .map_err(|e| e.to_string())
}

/// Sets the project's test command after the user confirms it in a dialog the page can't draw or
/// click (it is a program Pado will run after every agent turn). None turns tests off, no dialog.
#[tauri::command]
pub async fn gate_test_set(app: AppHandle, cwd: String, command: Option<String>) -> Result<bool, String> {
    checked_place(&app, &cwd)?;
    let command = command.map(|c| c.trim().to_string());
    if let Some(c) = &command {
        if c.is_empty() || c.len() > 300 || c.contains(['\r', '\n']) {
            return Err("테스트 명령은 한 줄로 적어 주세요".into());
        }
        use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
        let text = format!(
            "에이전트가 코드를 바꿀 때마다 이 프로젝트에서 다음 명령으로 테스트를 실행할까요?\n\n{c}\n\n폴더: {cwd}\n\n직접 고른 명령이 아니라면 취소하세요."
        );
        let dialog = app.clone();
        let ok = tauri::async_runtime::spawn_blocking(move || {
            dialog
                .dialog()
                .message(text)
                .title("테스트 명령")
                .kind(MessageDialogKind::Warning)
                .buttons(MessageDialogButtons::OkCancelCustom("실행하기".into(), "취소".into()))
                .blocking_show()
        })
        .await
        .map_err(|e| e.to_string())?;
        if !ok {
            return Ok(false);
        }
    }
    let key = project_key(&cwd);
    let mut all = test_commands(&app);
    all.insert(key, command.unwrap_or_default());
    let path = tests_file(&app)?;
    std::fs::write(path, serde_json::to_string_pretty(&all).unwrap_or_default()).map_err(|e| e.to_string())?;
    Ok(true)
}

#[derive(Serialize)]
pub struct TestRun {
    command: String,
    success: bool,
    code: Option<i32>,
    seconds: u64,
    /// The end of the output, where results and failures are.
    output: String,
    timed_out: bool,
}

/// Runs the project's confirmed test command in `cwd` (the task's folder or copy), for up to ten
/// minutes. Only a command the user confirmed runs; the page can't name one.
#[tauri::command]
pub async fn gate_test_run(app: AppHandle, cwd: String) -> Result<TestRun, String> {
    checked_place(&app, &cwd)?;
    tauri::async_runtime::spawn_blocking(move || {
        let command = test_commands(&app).get(&project_key(&cwd)).cloned().filter(|c| !c.is_empty()).ok_or("확인한 테스트 명령이 없어요")?;
        let start = std::time::Instant::now();
        let mut child = crate::lsp::hidden_command("cmd")
            .args(["/d", "/s", "/c", &command])
            .current_dir(&cwd)
            .env("CI", "1")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("실행하지 못했어요: {e}"))?;
        let collect = |r: Option<Box<dyn std::io::Read + Send>>| {
            std::thread::spawn(move || {
                let mut s = Vec::new();
                if let Some(mut r) = r {
                    let _ = r.read_to_end(&mut s);
                }
                String::from_utf8_lossy(&s).into_owned()
            })
        };
        let out = collect(child.stdout.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>));
        let err = collect(child.stderr.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>));
        let limit = std::time::Duration::from_secs(600);
        let mut timed_out = false;
        let status = loop {
            if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
                break Some(s);
            }
            if start.elapsed() > limit {
                timed_out = true;
                let _ = crate::lsp::hidden_command("taskkill").args(["/PID", &child.id().to_string(), "/T", "/F"]).output();
                let _ = child.wait();
                break None;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        };
        let text = format!("{}{}", out.join().unwrap_or_default(), err.join().unwrap_or_default());
        let lines: Vec<&str> = text.lines().collect();
        let output = lines[lines.len().saturating_sub(40)..].join("\n");
        Ok(TestRun { command, success: status.is_some_and(|s| s.success()), code: status.and_then(|s| s.code()), seconds: start.elapsed().as_secs(), output, timed_out })
    })
    .await
    .map_err(|e| e.to_string())?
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

pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or("");
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once('@').map(|(_, h)| h).unwrap_or(host);
    let host = if host.starts_with('[') { host.split(']').next().map(|h| format!("{h}]")).unwrap_or_default() } else { host.split(':').next().unwrap_or("").to_string() };
    host.to_ascii_lowercase()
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
        "browser_click" | "browser_drag" | "browser_select_option" => {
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
        other => other.to_string(),
    };
    (subject, here, out)
}

// ------------------------------------------------------------------------------- The relay

/// `pado --mcp-gate --space <id> -- <program> <args…>`: sits between the agent and Playwright MCP
/// and holds risky tool calls until Pado answers. Returns the exit code.
pub fn relay_main() -> i32 {
    let args: Vec<String> = std::env::args().collect();
    let space = args.iter().position(|a| a == "--space").and_then(|i| args.get(i + 1)).cloned().unwrap_or_default();
    let Some(sep) = args.iter().position(|a| a == "--") else { return 2 };
    let Some(program) = args.get(sep + 1) else { return 2 };
    let port = std::env::var("PADO_GATE_PORT").ok().and_then(|p| p.parse::<u16>().ok());
    let token = std::env::var("PADO_GATE_TOKEN").unwrap_or_default();

    let mut child = match crate::lsp::hidden_command(program).args(&args[sep + 2..]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn() {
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

    // Server → agent, noting the page as it goes by.
    let (out, pg) = (to_agent.clone(), page.clone());
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(from_server).lines().map_while(Result::ok) {
            if let Ok(msg) = serde_json::from_str::<serde_json::Value>(&line) {
                for c in msg["result"]["content"].as_array().into_iter().flatten() {
                    if let Some(t) = c["text"].as_str() {
                        pg.lock().unwrap().update(t);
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
        let (subject, host, findings) = classify(&tool, &call["params"]["arguments"], &page.lock().unwrap());
        if !findings.iter().any(|f| f.level >= Level::Warn) {
            send(&to_server, &line);
            continue;
        }
        let place = page.lock().unwrap().url.clone();
        let place = if tool == "browser_navigate" { call["params"]["arguments"]["url"].as_str().unwrap_or("").to_string() } else { place };
        let ask = serde_json::json!({ "token": token, "space": space, "subject": subject, "place": place, "host": host, "findings": findings });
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
    fn policy_asks_from_warnings() {
        let f = |level| vec![Finding { level, rule: "r".into(), text: String::new() }];
        let p = Policy::default();
        assert_eq!(p.verdict(&[]), Verdict::Go);
        assert_eq!(p.verdict(&f(Level::Info)), Verdict::Go);
        assert_eq!(p.verdict(&f(Level::Warn)), Verdict::Ask);
        assert_eq!(p.verdict(&f(Level::Danger)), Verdict::Ask);
        assert_eq!(Policy { block_at: Some(Level::Danger), ..Policy::default() }.verdict(&f(Level::Danger)), Verdict::Block);
    }

    #[test]
    fn suggests_test_commands() {
        let dir = std::env::temp_dir().join(format!("pado-suggest-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(suggest_tests(&dir), None);
        std::fs::write(dir.join("package.json"), r#"{"scripts":{"test":"echo \"Error: no test specified\" && exit 1"}}"#).unwrap();
        assert_eq!(suggest_tests(&dir), None);
        std::fs::write(dir.join("Cargo.toml"), "").unwrap();
        assert_eq!(suggest_tests(&dir).as_deref(), Some("cargo test"));
        std::fs::write(dir.join("package.json"), r#"{"scripts":{"test":"vitest run"}}"#).unwrap();
        assert_eq!(suggest_tests(&dir).as_deref(), Some("npm test"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hosts_and_dates() {
        assert_eq!(host_of("https://User@Example.COM:8443/a?b"), "example.com");
        assert_eq!(host_of("http://[::1]:3000/"), "[::1]");
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(1_794_096_000_000), "2026-11-08");
    }
}
