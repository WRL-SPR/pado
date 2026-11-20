//! Terminals that outlive the window (docs/competitive-plan.md, M3), for users who turn it on: off
//! by default, so a default run stays one process. When on, the shell starts this same program with
//! `--pty-daemon` ([`server_main`]); it keeps the shells (the same ones [`crate::pty`] starts) and
//! the end of what each printed, and a window that comes back attaches again and sees it all.
//!
//! The daemon listens on 127.0.0.1 only, and every connection must first give a random token that
//! is kept in a file in the user's own data folder (`pty-daemon.json`), as the gate does. It holds
//! at most [`MAX_SESSIONS`] shells and [`SCROLLBACK_LINES`] lines (and [`SCROLLBACK_BYTES`]) of each,
//! and ends itself once it has had no shell for its idle time ([`IDLE`] by default).
//!
//! One JSON line per message. A client sends `{"op": …}`: `spawn`, `attach`, `detach`, `write`,
//! `resize`, `kill`, `kill_all`, `list`, `quit`; the daemon sends `{"ev": …}`: `output` (on `attach`, first
//! everything kept, then what comes), `exit`, `list`, `error`.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use crate::Host;
use crate::host::Confirm;
use crate::pty::PtyState;

pub const MAX_SESSIONS: usize = 6;
/// The most one message from a window may hold (a paste is one `write`).
const MAX_LINE: u64 = 64 << 20;
pub const SCROLLBACK_LINES: usize = 5_000;
pub const SCROLLBACK_BYTES: usize = 1 << 20;
/// How long the daemon stays with no shell before it ends itself.
pub const IDLE: Duration = Duration::from_secs(30);
const FILE: &str = "pty-daemon.json";
/// The most connections that have not given the token yet, each held up to
/// `gate::FIRST_LINE_TIME`; past it a new one is closed at once rather than given a thread.
const MAX_WAITING: usize = 32;

/// The end of what a terminal printed, as it printed it (control codes and all), within its limits.
#[derive(Default)]
pub struct Scrollback {
    text: String,
    lines: usize,
}

impl Scrollback {
    pub fn push(&mut self, data: &str) {
        self.text.push_str(data);
        self.lines += data.matches('\n').count();
        if self.lines <= SCROLLBACK_LINES && self.text.len() <= SCROLLBACK_BYTES {
            return;
        }
        // Whole lines go from the front until both limits hold.
        let mut cut = 0;
        while self.lines > SCROLLBACK_LINES || self.text.len() - cut > SCROLLBACK_BYTES {
            match self.text[cut..].find('\n') {
                Some(i) => {
                    cut += i + 1;
                    self.lines -= 1;
                }
                // One line longer than the whole limit: keep its end.
                None => {
                    cut = self.text.len() - SCROLLBACK_BYTES;
                    while !self.text.is_char_boundary(cut) {
                        cut += 1;
                    }
                    break;
                }
            }
        }
        self.text.drain(..cut);
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }
}

/// A shell the daemon holds, as `list` tells it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SessionInfo {
    pub id: String,
    pub cwd: String,
    pub title: String,
    /// Windows attached to it now.
    pub attached: usize,
}

struct Held {
    cwd: String,
    title: String,
    scrollback: Scrollback,
    /// Connections attached, by connection number: where its output goes.
    watchers: Vec<(u64, mpsc::Sender<String>)>,
}

#[derive(Default)]
struct Shared {
    sessions: Mutex<HashMap<String, Held>>,
    /// When the last shell ended (or the daemon started), while there is none.
    empty_since: Mutex<Option<Instant>>,
    /// Asked to end now (`quit`), as when the program is about to be removed or replaced.
    quit: AtomicBool,
}

/// What the shells' reader threads report to: kept in the scrollback and sent to who is attached.
struct DaemonHost {
    data: PathBuf,
    shared: Arc<Shared>,
}

fn event(ev: &str, id: &str, data: Option<&str>) -> String {
    let mut v = serde_json::json!({ "ev": ev, "id": id });
    if let Some(d) = data {
        v["data"] = d.into();
    }
    v.to_string()
}

impl Host for DaemonHost {
    fn data_dir(&self) -> Result<PathBuf, String> {
        Ok(self.data.clone())
    }
    fn confirm(&self, _: &Confirm) -> bool {
        false
    }
    fn emit(&self, name: &str, payload: serde_json::Value) {
        let id = payload["id"].as_str().unwrap_or("");
        let mut all = self.shared.sessions.lock().unwrap();
        match name {
            "pty-data" => {
                let Some(held) = all.get_mut(id) else { return };
                let data = payload["data"].as_str().unwrap_or("");
                held.scrollback.push(data);
                let line = event("output", id, Some(data));
                held.watchers.retain(|(_, tx)| tx.send(line.clone()).is_ok());
            }
            "pty-exit" => {
                if let Some(held) = all.remove(id) {
                    for (_, tx) in held.watchers {
                        let _ = tx.send(event("exit", id, None));
                    }
                }
                if all.is_empty() {
                    *self.shared.empty_since.lock().unwrap() = Some(Instant::now());
                }
            }
            _ => {}
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Request {
    token: String,
    op: String,
    id: String,
    cwd: Option<String>,
    command: Option<String>,
    shell: Option<String>,
    title: String,
    data: String,
    cols: u16,
    rows: u16,
    /// Variables for the shell (`space::env`); only names of letters, digits and `_`.
    env: Vec<(String, String)>,
}

/// Randomness for the token without another crate: the OS-seeded hasher keys.
fn rand_u128() -> u128 {
    use std::hash::{BuildHasher, Hasher};
    let a = std::collections::hash_map::RandomState::new().build_hasher().finish() as u128;
    let b = std::collections::hash_map::RandomState::new().build_hasher().finish() as u128;
    (a << 64) | b
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

struct Daemon {
    host: Arc<DaemonHost>,
    pty: PtyState,
    token: String,
    /// Connections that have not given the token yet.
    waiting: AtomicUsize,
}

/// One connection counted in `Daemon::waiting` until it gives the token or ends.
struct Waiting<'a>(Option<&'a AtomicUsize>);

impl Waiting<'_> {
    fn done(&mut self) {
        if let Some(count) = self.0.take() {
            count.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.done();
    }
}

impl Daemon {
    fn handle(&self, conn: u64, req: Request, out: &mpsc::Sender<String>) {
        let shared = &self.host.shared;
        let error = |msg: String| {
            let _ = out.send(serde_json::json!({ "ev": "error", "id": req.id, "message": msg }).to_string());
        };
        if !matches!(req.op.as_str(), "list" | "kill_all" | "quit") && !valid_id(&req.id) {
            return error("잘못된 터미널 id예요".into());
        }
        let size = |n: u16, d: u16| if n == 0 { d } else { n.min(1000) };
        match req.op.as_str() {
            "spawn" => {
                {
                    let mut all = shared.sessions.lock().unwrap();
                    if all.contains_key(&req.id) {
                        return error("같은 id의 터미널이 이미 있어요".into());
                    }
                    if all.len() >= MAX_SESSIONS {
                        return error(format!("터미널은 {MAX_SESSIONS}개까지 유지해요"));
                    }
                    // In before the shell starts, so its first output is kept too.
                    let title: String = req.title.chars().take(100).collect();
                    all.insert(req.id.clone(), Held { cwd: req.cwd.clone().unwrap_or_default(), title, scrollback: Scrollback::default(), watchers: vec![(conn, out.clone())] });
                    *shared.empty_since.lock().unwrap() = None;
                }
                let host: Arc<dyn Host> = self.host.clone();
                let env: Vec<(String, String)> = req.env.iter().filter(|(k, v)| !k.is_empty() && k.len() <= 64 && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && v.len() <= 1024).take(16).cloned().collect();
                if let Err(e) = crate::pty::spawn_in_env(host, &self.pty, req.id.clone(), req.cwd, req.command, size(req.cols, 80), size(req.rows, 24), req.shell.as_deref(), &env) {
                    let mut all = shared.sessions.lock().unwrap();
                    all.remove(&req.id);
                    if all.is_empty() {
                        *shared.empty_since.lock().unwrap() = Some(Instant::now());
                    }
                    error(e);
                }
            }
            "attach" => {
                let mut all = shared.sessions.lock().unwrap();
                let Some(held) = all.get_mut(&req.id) else { return error("그런 터미널이 없어요".into()) };
                // Under the lock: what was kept, then everything after it, nothing twice.
                let _ = out.send(event("output", &req.id, Some(held.scrollback.as_str())));
                held.watchers.retain(|(c, _)| *c != conn);
                held.watchers.push((conn, out.clone()));
            }
            "detach" => {
                if let Some(held) = shared.sessions.lock().unwrap().get_mut(&req.id) {
                    held.watchers.retain(|(c, _)| *c != conn);
                }
            }
            "write" => {
                if let Err(e) = crate::pty::write(&self.pty, &req.id, &req.data) {
                    error(e);
                }
            }
            "resize" => {
                if let Err(e) = crate::pty::resize(&self.pty, &req.id, size(req.cols, 80), size(req.rows, 24)) {
                    error(e);
                }
            }
            "kill" => crate::pty::kill(&self.pty, &req.id),
            "kill_all" | "quit" => {
                let ids: Vec<String> = shared.sessions.lock().unwrap().keys().cloned().collect();
                for id in ids {
                    crate::pty::kill(&self.pty, &id);
                }
                if req.op == "quit" {
                    shared.quit.store(true, Ordering::Relaxed);
                }
            }
            "list" => {
                let mut list: Vec<SessionInfo> = shared.sessions.lock().unwrap().iter().map(|(id, h)| SessionInfo { id: id.clone(), cwd: h.cwd.clone(), title: h.title.clone(), attached: h.watchers.len() }).collect();
                list.sort_by(|a, b| a.id.cmp(&b.id));
                let _ = out.send(serde_json::json!({ "ev": "list", "sessions": list }).to_string());
            }
            other => error(format!("모르는 요청: {other}")),
        }
    }

    fn serve(&self, conn: u64, stream: TcpStream) -> std::io::Result<()> {
        let mut waiting = Waiting(Some(&self.waiting));
        let (tx, rx) = mpsc::channel::<String>();
        let mut writer = stream.try_clone()?;
        std::thread::spawn(move || {
            for line in rx {
                if writeln!(writer, "{line}").and_then(|_| writer.flush()).is_err() {
                    break;
                }
            }
        });
        let mut trusted = false;
        // Until the token is given, the line is bounded in size and time (any process may connect).
        stream.set_read_timeout(Some(crate::gate::FIRST_LINE_TIME))?;
        let mut input = BufReader::new(stream);
        loop {
            // A window whose process ended mid-line (on Windows a reset, not an end) is gone too:
            // the loop ends, and what follows it still runs.
            let mut line = String::new();
            let limit = if trusted { MAX_LINE } else { crate::gate::FIRST_LINE_BYTES };
            if !matches!(crate::gate::read_line_within(&mut input, &mut line, limit), Ok(1..)) {
                break;
            }
            let req = serde_json::from_str::<Request>(&line);
            // The first line must give the token; anything else and the connection ends.
            if !trusted {
                if !req.as_ref().is_ok_and(|r| crate::gate::same_token(&r.token, &self.token)) {
                    break;
                }
                trusted = true;
                waiting.done();
                input.get_ref().set_read_timeout(None)?;
            }
            let Ok(req) = req else { continue };
            if !req.op.is_empty() {
                self.handle(conn, req, &tx);
            }
        }
        // A window that went away: its shells stay, nothing is sent to it any more.
        for held in self.host.shared.sessions.lock().unwrap().values_mut() {
            held.watchers.retain(|(c, _)| *c != conn);
        }
        Ok(())
    }
}

/// Where a running daemon can be reached, as it wrote it.
#[derive(Serialize, Deserialize)]
struct WayIn {
    port: u16,
    token: String,
    pid: u32,
}

fn way_in_file(data: &Path) -> PathBuf {
    data.join(FILE)
}

/// Runs the daemon until it has had no shell for `idle`. Returns at once if one already runs for
/// this data folder.
pub fn run(data: &Path, idle: Duration) -> Result<(), String> {
    if Client::connect(data).is_ok() {
        return Ok(());
    }
    std::fs::create_dir_all(data).map_err(|e| e.to_string())?;
    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let token = format!("{:032x}", rand_u128());
    let file = way_in_file(data);
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string(&WayIn { port, token: token.clone(), pid: std::process::id() }).unwrap_or_default()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &file).map_err(|e| e.to_string())?;

    let shared = Arc::new(Shared { empty_since: Mutex::new(Some(Instant::now())), ..Default::default() });
    let daemon = Arc::new(Daemon { host: Arc::new(DaemonHost { data: data.to_path_buf(), shared: shared.clone() }), pty: PtyState::default(), token, waiting: AtomicUsize::new(0) });
    let accepting = daemon.clone();
    std::thread::spawn(move || {
        static CONN: AtomicU64 = AtomicU64::new(0);
        for stream in listener.incoming().flatten() {
            // Dropped, so closed, when too many are still to give the token.
            if accepting.waiting.fetch_add(1, Ordering::Relaxed) >= MAX_WAITING {
                accepting.waiting.fetch_sub(1, Ordering::Relaxed);
                continue;
            }
            let d = accepting.clone();
            let conn = CONN.fetch_add(1, Ordering::Relaxed);
            std::thread::spawn(move || {
                let _ = d.serve(conn, stream);
            });
        }
    });
    loop {
        std::thread::sleep(Duration::from_millis(200).min(idle));
        if shared.quit.load(Ordering::Relaxed) {
            break;
        }
        let since = *shared.empty_since.lock().unwrap();
        if since.is_some_and(|t| t.elapsed() >= idle) && shared.sessions.lock().unwrap().is_empty() {
            break;
        }
    }
    // Only our own file: a newer daemon may have written its own meanwhile.
    let ours = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<WayIn>(&t).ok()).is_some_and(|w| w.port == port);
    if ours {
        let _ = std::fs::remove_file(&file);
    }
    Ok(())
}

/// `pado --pty-daemon`: the daemon for the data folder `data`, with the usual idle time.
pub fn server_main(data: &Path) -> i32 {
    match run(data, IDLE) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("pado pty daemon: {e}");
            2
        }
    }
}

/// `pado --pty-daemon-stop`: ends the daemon for the data folder `data`, if one runs. The
/// installer runs it before it removes or replaces the program the daemon runs from.
pub fn stop_main(data: &Path) -> i32 {
    match stop(data, Duration::from_secs(10)) {
        Ok(_) => 0,
        Err(e) => {
            eprintln!("pado pty daemon: {e}");
            1
        }
    }
}

/// Asks the daemon for data folder `data` to end its shells and itself, and waits up to `wait`
/// for it to be gone. One from before `quit` only ends its shells, and would stay its idle time:
/// past `wait` its process is ended. True when one ran.
pub fn stop(data: &Path, wait: Duration) -> Result<bool, String> {
    let Ok(text) = std::fs::read_to_string(way_in_file(data)) else { return Ok(false) };
    let way: WayIn = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    // Only one that answers with the token: the file may be left from one that is gone.
    let Ok(mut client) = Client::connect(data) else { return Ok(false) };
    client.quit()?;
    client.kill_all()?;
    let end = Instant::now() + wait;
    let ours = || std::fs::read_to_string(way_in_file(data)).ok().and_then(|t| serde_json::from_str::<WayIn>(&t).ok()).is_some_and(|w| w.port == way.port);
    while ours() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
    }
    // A daemon run inside this process (the tests) has no process of its own to wait for.
    if way.pid != std::process::id() {
        end_process(way.pid, end.saturating_duration_since(Instant::now()));
        // One that was ended could not take its file away.
        if ours() {
            let _ = std::fs::remove_file(way_in_file(data));
        }
    }
    Ok(true)
}

/// Waits up to `wait` for process `pid` to end, then ends it.
#[cfg(windows)]
fn end_process(pid: u32, wait: Duration) {
    use windows_sys::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject};
    // SAFETY: a handle opened here, used and closed here; a null one (the process is gone) is not used.
    unsafe {
        let process = OpenProcess(PROCESS_SYNCHRONIZE | PROCESS_TERMINATE, 0, pid);
        if process.is_null() {
            return;
        }
        if WaitForSingleObject(process, wait.as_millis().min(u32::MAX as u128) as u32) != WAIT_OBJECT_0 {
            TerminateProcess(process, 1);
            WaitForSingleObject(process, 5_000);
        }
        CloseHandle(process);
    }
}

#[cfg(not(windows))]
fn end_process(_pid: u32, _wait: Duration) {}

/// What the daemon sends a window.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Output { id: String, data: String },
    Exit { id: String },
    List(Vec<SessionInfo>),
    Error { id: String, message: String },
}

/// A window's connection to the daemon. Events arrive on [`Client::events`].
pub struct Client {
    stream: TcpStream,
    events: mpsc::Receiver<Event>,
}

impl Client {
    /// Connects to the daemon running for data folder `data`; an error when none runs (the shell
    /// then starts one, or uses its own terminals).
    pub fn connect(data: &Path) -> Result<Client, String> {
        let text = std::fs::read_to_string(way_in_file(data)).map_err(|_| "터미널 유지 프로세스가 없어요".to_string())?;
        let way: WayIn = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let mut stream = TcpStream::connect_timeout(&(std::net::Ipv4Addr::LOCALHOST, way.port).into(), Duration::from_millis(500)).map_err(|e| e.to_string())?;
        writeln!(stream, "{}", serde_json::json!({ "token": way.token })).map_err(|e| e.to_string())?;
        let (tx, events) = mpsc::channel();
        let reader = stream.try_clone().map_err(|e| e.to_string())?;
        std::thread::spawn(move || {
            for line in BufReader::new(reader).lines().map_while(Result::ok) {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
                let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
                let ev = match v["ev"].as_str().unwrap_or("") {
                    "output" => Event::Output { id: s("id"), data: s("data") },
                    "exit" => Event::Exit { id: s("id") },
                    "list" => Event::List(serde_json::from_value(v["sessions"].clone()).unwrap_or_default()),
                    "error" => Event::Error { id: s("id"), message: s("message") },
                    _ => continue,
                };
                if tx.send(ev).is_err() {
                    break;
                }
            }
        });
        Ok(Client { stream, events })
    }

    fn send(&mut self, msg: serde_json::Value) -> Result<(), String> {
        writeln!(self.stream, "{msg}").and_then(|_| self.stream.flush()).map_err(|e| e.to_string())
    }

    /// Starts a shell kept by the daemon, attached to this window. Arguments as [`crate::pty::spawn_in`].
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(&mut self, id: &str, cwd: Option<&str>, command: Option<&str>, shell: Option<&str>, title: &str, cols: u16, rows: u16) -> Result<(), String> {
        self.spawn_env(id, cwd, command, shell, title, cols, rows, &[])
    }
    /// [`Client::spawn`], with variables for the shell (`space::env`).
    #[allow(clippy::too_many_arguments)]
    pub fn spawn_env(&mut self, id: &str, cwd: Option<&str>, command: Option<&str>, shell: Option<&str>, title: &str, cols: u16, rows: u16, env: &[(String, String)]) -> Result<(), String> {
        self.send(serde_json::json!({ "op": "spawn", "id": id, "cwd": cwd, "command": command, "shell": shell, "title": title, "cols": cols, "rows": rows, "env": env }))
    }
    pub fn attach(&mut self, id: &str) -> Result<(), String> {
        self.send(serde_json::json!({ "op": "attach", "id": id }))
    }
    pub fn detach(&mut self, id: &str) -> Result<(), String> {
        self.send(serde_json::json!({ "op": "detach", "id": id }))
    }
    pub fn write(&mut self, id: &str, data: &str) -> Result<(), String> {
        self.send(serde_json::json!({ "op": "write", "id": id, "data": data }))
    }
    pub fn resize(&mut self, id: &str, cols: u16, rows: u16) -> Result<(), String> {
        self.send(serde_json::json!({ "op": "resize", "id": id, "cols": cols, "rows": rows }))
    }
    pub fn kill(&mut self, id: &str) -> Result<(), String> {
        self.send(serde_json::json!({ "op": "kill", "id": id }))
    }
    /// Ends every shell the daemon keeps (the settings' "백그라운드 터미널 모두 종료").
    pub fn kill_all(&mut self) -> Result<(), String> {
        self.send(serde_json::json!({ "op": "kill_all" }))
    }
    /// Ends every shell and then the daemon itself ([`stop`]).
    pub fn quit(&mut self) -> Result<(), String> {
        self.send(serde_json::json!({ "op": "quit" }))
    }
    /// Asks for the shells kept; the answer comes as [`Event::List`].
    pub fn list(&mut self) -> Result<(), String> {
        self.send(serde_json::json!({ "op": "list" }))
    }
    pub fn events(&self) -> &mpsc::Receiver<Event> {
        &self.events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scrollback_keeps_the_last_lines_within_its_limits() {
        let mut s = Scrollback::default();
        for n in 0..SCROLLBACK_LINES + 100 {
            s.push(&format!("line {n}\n"));
        }
        assert_eq!(s.as_str().lines().count(), SCROLLBACK_LINES);
        assert!(s.as_str().starts_with("line 100\n") && s.as_str().ends_with(&format!("line {}\n", SCROLLBACK_LINES + 99)));
        let mut big = Scrollback::default();
        for _ in 0..40 {
            big.push(&format!("{}\n", "가".repeat(20_000)));
        }
        assert!(big.as_str().len() <= SCROLLBACK_BYTES && big.as_str().ends_with('\n'));
        let mut one = Scrollback::default();
        one.push(&"나".repeat(SCROLLBACK_BYTES));
        assert!(one.as_str().len() <= SCROLLBACK_BYTES && one.as_str().starts_with('나'));
    }

    /// Waits for an event `want` accepts, keeping the output seen on the way. A Windows pseudo
    /// console asks where the cursor is before it shows anything; a terminal on screen answers,
    /// and so does this.
    fn wait(c: &mut Client, seen: &mut String, want: impl Fn(&Event, &str) -> bool) -> Event {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let left = end.saturating_duration_since(Instant::now());
            let ev = c.events().recv_timeout(left).unwrap_or_else(|_| panic!("timed out; seen: {seen:?}"));
            if let Event::Output { id, data } = &ev {
                if data.contains("\u{1b}[6n") {
                    c.write(id, "\u{1b}[1;1R").unwrap();
                }
                seen.push_str(data);
            }
            if want(&ev, seen) {
                return ev;
            }
        }
    }

    #[test]
    fn a_shell_survives_its_window_and_the_daemon_ends_when_idle() {
        let data = std::env::temp_dir().join(format!("pado-pty-daemon-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        assert!(Client::connect(&data).is_err(), "none runs yet");
        let d = data.clone();
        let daemon = std::thread::spawn(move || run(&d, Duration::from_secs(2)));
        let mut first = None;
        for _ in 0..100 {
            if let Ok(c) = Client::connect(&data) {
                first = Some(c);
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let mut c = first.expect("the daemon listens");
        // A second daemon for the same folder sees the first and leaves.
        run(&data, Duration::from_secs(2)).unwrap();

        let shell = if cfg!(windows) { Some("cmd") } else { None };
        c.spawn("t-1", Some(&data.to_string_lossy()), Some("echo first-marker"), shell, "터미널 1", 80, 24).unwrap();
        let mut seen = String::new();
        wait(&mut c, &mut seen, |_, s| s.contains("first-marker"));
        c.spawn("t-1", None, None, shell, "", 80, 24).unwrap();
        assert!(matches!(wait(&mut c, &mut seen, |e, _| matches!(e, Event::Error { .. })), Event::Error { .. }));
        c.spawn("../x", None, None, shell, "", 80, 24).unwrap();
        assert!(matches!(wait(&mut c, &mut seen, |e, _| matches!(e, Event::Error { .. })), Event::Error { .. }));
        c.detach("t-1").unwrap();
        drop(c);

        // The window comes back: the shell is still there, with what it printed.
        let mut c = Client::connect(&data).unwrap();
        c.list().unwrap();
        let mut seen = String::new();
        match wait(&mut c, &mut seen, |e, _| matches!(e, Event::List(_))) {
            Event::List(list) => assert_eq!((list.len(), list[0].id.as_str(), list[0].title.as_str()), (1, "t-1", "터미널 1")),
            _ => unreachable!(),
        }
        c.attach("t-1").unwrap();
        wait(&mut c, &mut seen, |_, s| s.contains("first-marker"));
        c.write("t-1", "echo second-marker\r").unwrap();
        wait(&mut c, &mut seen, |_, s| s.matches("second-marker").count() >= 2);
        c.kill_all().unwrap();
        assert_eq!(wait(&mut c, &mut seen, |e, _| matches!(e, Event::Exit { .. })), Event::Exit { id: "t-1".into() });

        // No shell left: the daemon ends after its idle time and takes its file away.
        daemon.join().unwrap().unwrap();
        assert!(!way_in_file(&data).exists());
        assert!(Client::connect(&data).is_err());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn stop_ends_the_shells_and_the_daemon_at_once() {
        let data = std::env::temp_dir().join(format!("pado-pty-daemon-stop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        assert!(!stop(&data, Duration::from_secs(1)).unwrap(), "none runs");
        let d = data.clone();
        // An idle time far longer than the test: only `quit` can end it.
        let daemon = std::thread::spawn(move || run(&d, Duration::from_secs(600)));
        let mut first = None;
        for _ in 0..100 {
            if let Ok(c) = Client::connect(&data) {
                first = Some(c);
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let mut c = first.expect("the daemon listens");
        let shell = if cfg!(windows) { Some("cmd") } else { None };
        c.spawn("stop-1", Some(&data.to_string_lossy()), Some("echo stop-marker"), shell, "t", 80, 24).unwrap();
        let mut seen = String::new();
        wait(&mut c, &mut seen, |_, s| s.contains("stop-marker"));
        let started = Instant::now();
        assert!(stop(&data, Duration::from_secs(10)).unwrap());
        assert_eq!(wait(&mut c, &mut seen, |e, _| matches!(e, Event::Exit { .. })), Event::Exit { id: "stop-1".into() });
        daemon.join().unwrap().unwrap();
        assert!(started.elapsed() < Duration::from_secs(5), "it waited for its idle time");
        assert!(!way_in_file(&data).exists() && Client::connect(&data).is_err());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn connections_that_never_give_the_token_are_few_and_a_window_still_gets_in_after() {
        let data = std::env::temp_dir().join(format!("pado-pty-daemon-waiting-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let d = data.clone();
        let daemon = std::thread::spawn(move || run(&d, Duration::from_secs(4)));
        let mut way = None;
        for _ in 0..100 {
            if let Some(w) = std::fs::read_to_string(way_in_file(&data)).ok().and_then(|t| serde_json::from_str::<WayIn>(&t).ok()) {
                way = Some(w);
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let way = way.expect("the daemon wrote where it listens");
        // Silent connections up to the limit are each held; the next one is closed at once.
        let silent: Vec<TcpStream> = (0..MAX_WAITING).map(|_| TcpStream::connect(("127.0.0.1", way.port)).unwrap()).collect();
        std::thread::sleep(Duration::from_millis(300));
        let mut over = TcpStream::connect(("127.0.0.1", way.port)).unwrap();
        over.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let started = Instant::now();
        let read = std::io::Read::read(&mut over, &mut [0u8; 1]);
        assert!(matches!(read, Ok(0)) || read.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionReset), "{read:?}");
        assert!(started.elapsed() < Duration::from_secs(4), "it was held, not closed");
        // Once they are gone, a window gets in again.
        drop(silent);
        std::thread::sleep(Duration::from_millis(300));
        let mut window = None;
        for _ in 0..100 {
            if let Ok(c) = Client::connect(&data) {
                window = Some(c);
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let mut c = window.expect("a window gets in once the silent ones are gone");
        c.list().unwrap();
        let mut seen = String::new();
        wait(&mut c, &mut seen, |e, _| matches!(e, Event::List(_)));
        drop(c);
        daemon.join().unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_window_cut_off_mid_read_leaves_its_shell_unattached() {
        let data = std::env::temp_dir().join(format!("pado-pty-daemon-cut-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let d = data.clone();
        let daemon = std::thread::spawn(move || run(&d, Duration::from_millis(1500)));
        let mut way = None;
        for _ in 0..100 {
            if let Some(w) = std::fs::read_to_string(way_in_file(&data)).ok().and_then(|t| serde_json::from_str::<WayIn>(&t).ok()) {
                way = Some(w);
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let way = way.expect("the daemon wrote where it listens");
        // A window starts a shell, then its connection fails to read: what a window whose process
        // ended looks like when the end comes as an error rather than as the end of the stream.
        let shell = if cfg!(windows) { "cmd" } else { "sh" };
        let mut window = TcpStream::connect(("127.0.0.1", way.port)).unwrap();
        writeln!(window, "{}", serde_json::json!({ "token": way.token })).unwrap();
        // An id of its own, apart from the other daemon test that may run beside it.
        writeln!(window, "{}", serde_json::json!({ "token": way.token, "op": "spawn", "id": "cut-1", "cwd": data.to_string_lossy(), "command": "echo cut-marker", "shell": shell, "title": "t", "cols": 80, "rows": 24 })).unwrap();
        window.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut first = String::new();
        BufReader::new(window.try_clone().unwrap()).read_line(&mut first).unwrap();
        window.write_all(&[0xff, 0xfe, 0x0a]).unwrap();
        drop(window);

        // The next window finds the shell kept and attached to no one, and can take it back.
        let mut c = Client::connect(&data).unwrap();
        let mut seen = String::new();
        let mut attached = usize::MAX;
        // The daemon hears of the failed read on its own time; under a loaded test run, a while.
        for _ in 0..200 {
            c.list().unwrap();
            if let Event::List(list) = wait(&mut c, &mut seen, |e, _| matches!(e, Event::List(_))) {
                attached = list.iter().find(|s| s.id == "cut-1").map(|s| s.attached).unwrap_or(usize::MAX);
                if attached == 0 {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(attached, 0, "the cut-off window still counts as attached");
        c.attach("cut-1").unwrap();
        wait(&mut c, &mut seen, |_, s| s.contains("cut-marker"));
        c.kill_all().unwrap();
        wait(&mut c, &mut seen, |e, _| matches!(e, Event::Exit { .. }));
        daemon.join().unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn a_connection_without_the_token_gets_nothing() {
        let data = std::env::temp_dir().join(format!("pado-pty-daemon-token-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let d = data.clone();
        let daemon = std::thread::spawn(move || run(&d, Duration::from_millis(1500)));
        let mut way = None;
        for _ in 0..100 {
            if let Some(w) = std::fs::read_to_string(way_in_file(&data)).ok().and_then(|t| serde_json::from_str::<WayIn>(&t).ok()) {
                way = Some(w);
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let way = way.expect("the daemon wrote where it listens");
        let mut stranger = TcpStream::connect(("127.0.0.1", way.port)).unwrap();
        writeln!(stranger, "{}", serde_json::json!({ "token": "wrong", "op": "list" })).unwrap();
        stranger.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut line = String::new();
        // Closed without an answer.
        assert_eq!(BufReader::new(stranger).read_line(&mut line).unwrap_or(0), 0, "{line}");
        // A first line longer than one may be before the token: not read to its end, the
        // connection is closed (not left waiting while the daemon gathers it).
        let long = TcpStream::connect(("127.0.0.1", way.port)).unwrap();
        let mut writer = long.try_clone().unwrap();
        std::thread::spawn(move || {
            let chunk = vec![b'a'; 64 * 1024];
            for _ in 0..(2 * crate::gate::FIRST_LINE_BYTES as usize / chunk.len()) {
                if writer.write_all(&chunk).is_err() {
                    break;
                }
            }
        });
        long.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        match BufReader::new(long).read_line(&mut line) {
            Ok(n) => assert_eq!(n, 0, "{line}"),
            Err(e) => assert!(!matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock), "the daemon kept reading: {e}"),
        }
        daemon.join().unwrap().unwrap();
        let _ = std::fs::remove_dir_all(&data);
    }
}
