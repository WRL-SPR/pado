//! The supervisor: the loop that moves a folder's work board along without a window. The board's
//! rules (`pado-board`) judge a turn, `dispatch` works out who gets what; this is what ties them
//! together, one beat at a time ([`Supervisor::tick`]), so the same loop runs in the app and in a
//! run without one. What it does to the work goes through a [`Driver`]: the app's starts a
//! session as a click on the board would, a command-line run's starts an agent process.
//!
//! What keeps it safe, whatever drives it:
//! - Work that needs a person waits for one: an item to look at, a decision to make before it
//!   starts, a stop the agent reported, work [`Policy::tries`] agents failed at. The supervisor
//!   lists these and never moves them on.
//! - Nothing starts by itself unless the policy says so ([`Policy::auto_start`], off by default)
//!   or a person approved that item ([`approve`]); otherwise what could start is only proposed.
//! - A turn that runs past [`Policy::turn_seconds`] is stopped and counts as a failure of that
//!   agent at that item, so the next try goes to another.
//! - [`pause`] stops new starts and leaves running work alone; [`halt`] stops the running work too.
//!   Both are kept in the folder's data, so a window and a run without one obey the same switch.
//! - Every decision it takes on its own is a line of the folder's log ([`log`]).
//!
//! Turning the policy up (more done unasked) asks the user first, in the host's own dialog, as
//! the board's flow does ([`policy_set`]).
use crate::board::{lock_file, replace_file};
use crate::dispatch::{self, Busy, Open, Outcome};
use crate::folders::folder_dir;
use crate::Host;
use pado_board::rules::{self, Reply, Tests, Verdict};
use pado_board::scoring::{Finding, Level};
use pado_board::{Board, Flow, Item, Stage, Status};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::PathBuf;

/// How long a supervisor's hold on a folder lasts without a beat: another one may take over after.
pub const LEASE_MS: u64 = 30_000;
/// The longest turn time limit a policy may set (four hours).
pub const TURN_SECONDS_MOST: u64 = 4 * 3600;
/// How many lines the folder's log keeps; older ones fall off.
pub const LOG_KEEP: usize = 2000;
/// The log is cut back to [`LOG_KEEP`] once it holds this many more.
const LOG_SLACK: usize = 200;
/// How many "already said" marks are kept, so a long-waiting item isn't logged every beat.
const TOLD_KEEP: usize = 500;

/// Whether the supervisor may act.
#[derive(Clone, Copy, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Control {
    /// Judges, enforces the time limit, and starts what the policy or a person allows.
    #[default]
    Running,
    /// Starts nothing new; running work goes on, and the time limit still holds.
    Paused,
    /// Stops the running work and starts nothing until resumed.
    Halted,
}

/// What the supervisor may do without asking. Every default is the one that does less.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Policy {
    /// What could start starts without a person approving it.
    pub auto_start: bool,
    /// The longest one turn may run, in seconds; 0 for no limit.
    pub turn_seconds: u64,
    /// How many agents may fail at one item before it is left for a person (at most
    /// [`dispatch::TRIES_MOST`]).
    pub tries: u32,
    /// A comparison's result is taken without a person choosing. Not decided yet: only off.
    pub auto_pick: bool,
    /// A lead agent's request for a worker starts it without a person approving. Not decided
    /// yet: only off.
    pub lead_may_start: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Policy { auto_start: false, turn_seconds: 0, tries: dispatch::TRIES_MOST, auto_pick: false, lead_may_start: false }
    }
}

impl Policy {
    pub fn check(&self) -> Result<(), String> {
        if !(1..=dispatch::TRIES_MOST).contains(&self.tries) {
            return Err(format!("다시 시도는 1번에서 {}번 사이로 정해 주세요", dispatch::TRIES_MOST));
        }
        if self.turn_seconds != 0 && !(60..=TURN_SECONDS_MOST).contains(&self.turn_seconds) {
            return Err(format!("턴 시간 제한은 1분에서 {}시간 사이로 정해 주세요", TURN_SECONDS_MOST / 3600));
        }
        // Owner decisions still open: kept off until they are made, not settled here.
        if self.auto_pick || self.lead_may_start {
            return Err("아직 정하지 않은 설정이라 켤 수 없어요".into());
        }
        Ok(())
    }

    /// What `new` does more on its own, or watches less, than `self`: the lines to show the user.
    pub fn loosened(&self, new: &Policy) -> Vec<&'static str> {
        let mut out = vec![];
        if !self.auto_start && new.auto_start {
            out.push("나눠 줄 수 있는 일을 묻지 않고 시작해요");
        }
        if self.turn_seconds != 0 && (new.turn_seconds == 0 || new.turn_seconds > self.turn_seconds) {
            out.push("오래 도는 턴을 더 오래 두거나 끊지 않아요");
        }
        if new.tries > self.tries {
            out.push("실패한 일을 더 여러 번 다른 에이전트에게 다시 맡겨요");
        }
        out
    }
}

/// One line of the folder's log: something the supervisor did or was told.
#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Entry {
    /// When (ms since 1970).
    pub at: u64,
    /// "start", "start-failed", "propose", "timeout", "halt-stop", "wait", "stuck", "judge",
    /// "pause", "resume", "halt", "approve", "policy".
    pub kind: String,
    pub item: String,
    pub agent: String,
    /// What and why, in the user's words.
    pub text: String,
}

/// A turn going on now, as the driver sees it.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Running {
    pub item: String,
    /// The session (task) it runs in.
    pub session: String,
    pub agent: String,
    pub files: Vec<String>,
    /// When the turn began (ms since 1970).
    pub since: u64,
}

/// How the supervisor reaches the work: the board as it stands, who is running, and starting
/// or stopping a turn. The app implements it over its window's sessions; a run without a window
/// over agent processes of its own.
pub trait Driver {
    /// The folder's board and flow as they stand.
    fn board(&self) -> Result<(Board, Flow), String>;
    /// The turns going on now, one per item.
    fn running(&self) -> Vec<Running>;
    /// The agents that can take work, the preferred one first.
    fn agents(&self) -> Vec<String>;
    /// The folder's record of who did what (`dispatch::load`).
    fn record(&self) -> Vec<Outcome>;
    /// (item, agent) for each time an agent stopped on an item with an error the driver saw.
    fn failed(&self) -> Vec<(String, String)>;
    /// Whether a start may be asked for now (the app: not while it is working one out itself).
    fn can_start(&self) -> bool {
        true
    }
    /// Hands the item to the agent, as a person handing it over would, the board's own rules
    /// checked again.
    fn start(&mut self, item: &str, agent: &str) -> Result<(), String>;
    /// Stops the turn. `timed_out`: it ran past the policy's limit, which is the agent's failure;
    /// otherwise a person halted everything.
    fn stop(&mut self, run: &Running, timed_out: bool) -> Result<(), String>;
}

/// What the supervisor last found, kept so a window or a command can show it.
#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Report {
    pub at: u64,
    pub control: Control,
    /// Which supervisor holds the folder.
    pub owner: String,
    /// (item, agent, seconds so far).
    pub running: Vec<(String, String, u64)>,
    /// (item, agent): what could start once a person approves it.
    pub proposed: Vec<(String, String)>,
    /// (item, why): what waits for a person.
    pub waiting: Vec<(String, String)>,
    /// (item, why): what could not be given out this beat.
    pub held: Vec<(String, String)>,
    /// Nothing runs and nothing can start: only a person can move the board on.
    pub stuck: bool,
}

/// What the supervisor keeps of a folder between beats, shared by every client of it.
#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct State {
    pub control: Control,
    /// Items a person approved to start: started on the next beat that can, then dropped.
    pub approved: Vec<String>,
    /// (item, agent) for each turn the supervisor stopped for running too long.
    pub failed: Vec<(String, String)>,
    /// What was already logged, so a state that lasts isn't logged on every beat.
    pub told: Vec<String>,
    pub owner: String,
    /// Until when (ms since 1970) the owner holds the folder.
    pub until: u64,
    pub report: Report,
}

fn dir(host: &dyn Host, root: &str) -> Result<PathBuf, String> {
    let dir = folder_dir(&host.data_dir()?.join("boards"), root);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn read<T: Default + for<'de> Deserialize<'de>>(path: &std::path::Path) -> T {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// The folder's supervisor state as last kept.
pub fn load(host: &dyn Host, root: &str) -> Result<State, String> {
    let dir = dir(host, root)?;
    let _guard = lock_file(&dir.join("supervisor.lock"), true)?;
    Ok(read(&dir.join("supervisor.json")))
}

/// The folder's policy.
pub fn policy(host: &dyn Host, root: &str) -> Result<Policy, String> {
    let dir = dir(host, root)?;
    let _guard = lock_file(&dir.join("supervisor.lock"), true)?;
    Ok(read(&dir.join("supervisor-policy.json")))
}

/// Saves the folder's policy. A change that has Pado do more unasked is shown in the host's
/// dialog first; None when the user declines it.
pub fn policy_set(host: &dyn Host, root: &str, new: Policy, now: u64) -> Result<Option<Policy>, String> {
    new.check()?;
    let dir = dir(host, root)?;
    let old: Policy = read(&dir.join("supervisor-policy.json"));
    let more = old.loosened(&new);
    if !more.is_empty() {
        let list = more.iter().map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n");
        let text = format!("이 폴더의 감독자가 이렇게 하도록 바꿀까요?\n\n{list}\n\n폴더: {root}");
        if !host.confirm(&crate::Confirm { title: "작업판 감독자", text: &text, ok: "바꾸기", cancel: "취소" }) {
            return Ok(None);
        }
    }
    {
        let _guard = lock_file(&dir.join("supervisor.lock"), false)?;
        replace_file(&dir.join("supervisor-policy.json"), &serde_json::to_string_pretty(&new).unwrap_or_default())?;
    }
    let text = format!("자동 시작 {}, 턴 시간 제한 {}, 다시 시도 {}번", if new.auto_start { "켬" } else { "끔" }, if new.turn_seconds == 0 { "없음".to_string() } else { format!("{}초", new.turn_seconds) }, new.tries);
    note(host, root, Entry { at: now, kind: "policy".into(), text, ..Default::default() })?;
    Ok(Some(new))
}

/// Changes the state under the folder's lock and returns it.
fn update(host: &dyn Host, root: &str, change: impl FnOnce(&mut State)) -> Result<State, String> {
    let dir = dir(host, root)?;
    let _guard = lock_file(&dir.join("supervisor.lock"), false)?;
    let mut state: State = read(&dir.join("supervisor.json"));
    change(&mut state);
    replace_file(&dir.join("supervisor.json"), &serde_json::to_string(&state).unwrap_or_default())?;
    Ok(state)
}

fn set_control(host: &dyn Host, root: &str, control: Control, kind: &str, text: &str, now: u64) -> Result<(), String> {
    update(host, root, |s| {
        s.control = control;
        s.report.control = control;
    })?;
    note(host, root, Entry { at: now, kind: kind.into(), text: text.into(), ..Default::default() })
}

/// No new starts; what runs goes on.
pub fn pause(host: &dyn Host, root: &str, now: u64) -> Result<(), String> {
    set_control(host, root, Control::Paused, "pause", "새 일을 시작하지 않아요", now)
}

/// Starts again what the policy allows.
pub fn resume(host: &dyn Host, root: &str, now: u64) -> Result<(), String> {
    set_control(host, root, Control::Running, "resume", "다시 감독해요", now)
}

/// The emergency stop: the next beat stops every running turn, and nothing starts until resumed.
/// What was approved to start is forgotten.
pub fn halt(host: &dyn Host, root: &str, now: u64) -> Result<(), String> {
    update(host, root, |s| s.approved.clear())?;
    set_control(host, root, Control::Halted, "halt", "긴급 중단: 도는 일을 모두 멈춰요", now)
}

/// A person approves items to start: each starts on the next beat that can give it out.
pub fn approve(host: &dyn Host, root: &str, ids: &[String], now: u64) -> Result<(), String> {
    let ids: Vec<String> = ids.iter().filter(|id| !id.trim().is_empty()).take(16).cloned().collect();
    update(host, root, |s| {
        for id in &ids {
            if !s.approved.contains(id) {
                s.approved.push(id.clone());
            }
        }
    })?;
    for id in ids {
        note(host, root, Entry { at: now, kind: "approve".into(), item: id, text: "사람이 시작을 승인했어요".into(), ..Default::default() })?;
    }
    Ok(())
}

/// Adds a line to the folder's log.
pub fn note(host: &dyn Host, root: &str, mut entry: Entry) -> Result<(), String> {
    let short = |t: &str, most: usize| t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(most).collect::<String>();
    entry.kind = short(&entry.kind, 32);
    entry.item = short(&entry.item, 120);
    entry.agent = short(&entry.agent, 80);
    entry.text = short(&entry.text, 600);
    let dir = dir(host, root)?;
    let path = dir.join("supervisor.log");
    let _guard = lock_file(&dir.join("supervisor.lock"), false)?;
    let line = serde_json::to_string(&entry).map_err(|e| e.to_string())?;
    let mut out = std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|e| e.to_string())?;
    writeln!(out, "{line}").map_err(|e| e.to_string())?;
    drop(out);
    // Cut back now and then, not on every line.
    if std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) > ((LOG_KEEP + LOG_SLACK) * 200) as u64 {
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let lines: Vec<&str> = text.lines().collect();
        if lines.len() > LOG_KEEP + LOG_SLACK {
            replace_file(&path, &(lines[lines.len() - LOG_KEEP..].join("\n") + "\n"))?;
        }
    }
    Ok(())
}

/// The newest `most` lines of the folder's log, oldest first.
pub fn log(host: &dyn Host, root: &str, most: usize) -> Result<Vec<Entry>, String> {
    let path = dir(host, root)?.join("supervisor.log");
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    Ok(lines[lines.len().saturating_sub(most)..].iter().filter_map(|l| serde_json::from_str(l).ok()).collect())
}

/// The supervisor of one folder. Holding it is what a beat needs; the folder's state is in its
/// data, so two of them (a window and a command) take turns rather than both acting.
pub struct Supervisor {
    pub root: String,
    /// Who this one is, for the folder's hold.
    pub me: String,
}

impl Supervisor {
    pub fn new(root: &str, who: &str) -> Self {
        Supervisor { root: root.to_string(), me: format!("{who}:{}", std::process::id()) }
    }

    /// One beat: stops what ran too long, lists what waits for a person, and gives out what
    /// could start — starting it only where the policy or a person allows. Returns what it found.
    pub fn tick(&self, host: &dyn Host, driver: &mut dyn Driver, now: u64) -> Result<Report, String> {
        let policy = policy(host, &self.root)?;
        let mut state = load(host, &self.root)?;
        // Another supervisor holds the folder and is alive: it acts, this one only shows.
        if state.owner != self.me && state.until > now && !state.owner.is_empty() {
            return Ok(state.report);
        }
        let approved_before = state.approved.clone();
        let mut lines: Vec<Entry> = vec![];
        let entry = |kind: &str, item: &str, agent: &str, text: String| Entry { at: now, kind: kind.into(), item: item.into(), agent: agent.into(), text };
        let mut told: Vec<String> = vec![];
        // A state that lasts is logged once: when it is first seen.
        let mut once = |key: String, line: Entry, lines: &mut Vec<Entry>| {
            if !state.told.contains(&key) {
                lines.push(line);
            }
            told.push(key);
        };
        let mut report = Report { at: now, control: state.control, owner: self.me.clone(), ..Default::default() };
        let mut running = driver.running();

        if state.control == Control::Halted {
            for run in std::mem::take(&mut running) {
                match driver.stop(&run, false) {
                    Ok(()) => lines.push(entry("halt-stop", &run.item, &run.agent, "긴급 중단으로 멈췄어요".into())),
                    Err(error) => {
                        lines.push(entry("halt-stop", &run.item, &run.agent, format!("멈추지 못했어요: {error}")));
                        running.push(run);
                    }
                }
            }
        }
        // The time limit holds while paused too: it is a safety, not a start.
        if policy.turn_seconds > 0 {
            let limit = policy.turn_seconds * 1000;
            let (over, rest): (Vec<Running>, Vec<Running>) = running.into_iter().partition(|r| now.saturating_sub(r.since) > limit);
            running = rest;
            for run in over {
                match driver.stop(&run, true) {
                    Ok(()) => {
                        state.failed.push((run.item.clone(), run.agent.clone()));
                        lines.push(entry("timeout", &run.item, &run.agent, format!("턴이 {}초를 넘어 멈췄어요", policy.turn_seconds)));
                    }
                    Err(error) => {
                        lines.push(entry("timeout", &run.item, &run.agent, format!("시간을 넘었지만 멈추지 못했어요: {error}")));
                        running.push(run);
                    }
                }
            }
            let extra = state.failed.len().saturating_sub(200);
            state.failed.drain(..extra);
        }
        // Read after the stops, so what was just stopped can go to another agent on this beat.
        let (board, flow) = driver.board()?;
        report.running = running.iter().map(|r| (r.item.clone(), r.agent.clone(), now.saturating_sub(r.since) / 1000)).collect();

        let mut failed = driver.failed();
        failed.extend(state.failed.iter().cloned());
        let tries = |id: &str| failed.iter().filter(|(item, _)| item == id).count() as u32;
        // What waits for a person: never moved on from here.
        for item in &board.items {
            let why = match (item.status, item.stopped) {
                (Status::Review, _) => Some(if item.reason.is_empty() { "사람이 확인하기를 기다려요".to_string() } else { item.reason.clone() }),
                (Status::Todo, _) if item.decision => Some("시작하기 전에 사람이 정할 것이 있어요".to_string()),
                (Status::Blocked, Some(Stage::Work)) if tries(&item.id) >= policy.tries => Some(format!("{}번 실패해 사람에게 넘겼어요", tries(&item.id))),
                (Status::Blocked, Some(Stage::Work)) => None,
                (Status::Blocked, _) => Some(if item.reason.is_empty() { "막혔어요".to_string() } else { item.reason.clone() }),
                _ => None,
            };
            if let Some(why) = why {
                let key = format!("wait:{}:{:?}:{}", item.id, item.status, tries(&item.id));
                once(key, entry("wait", &item.id, "", why.clone()), &mut lines);
                report.waiting.push((item.id.clone(), why));
            }
        }

        // What could start, with what is going on.
        let open: Vec<&Item> = board.items.iter().filter(|i| i.profile.is_empty() && ((rules::is_ready(i, &board)) || (i.status == Status::Blocked && i.stopped == Some(Stage::Work) && tries(&i.id) < policy.tries))).filter(|i| !running.iter().any(|r| r.item == i.id)).collect();
        for item in board.items.iter().filter(|i| !i.profile.is_empty() && rules::is_ready(i, &board)) {
            report.held.push((item.id.clone(), "세션 프로필이 정해진 일은 사람이 넘겨요".into()));
        }
        let mut given: Vec<(String, String)> = vec![];
        if state.control != Control::Halted && !open.is_empty() {
            if pado_board::review::queue_full(&board, &flow) {
                let why = format!("확인을 기다리는 일이 {}개라 새 일을 나눠 주지 않아요", flow.review_limit);
                once(format!("full:{}", flow.review_limit), entry("wait", "", "", why.clone()), &mut lines);
                report.held.extend(open.iter().map(|i| (i.id.clone(), why.clone())));
            } else {
                let busy: Vec<Busy> = running.iter().map(|r| Busy { id: &r.item, agent: &r.agent, files: &r.files }).collect();
                let open: Vec<Open> = open.iter().map(|i| Open { id: &i.id, title: &i.title, files: &i.files }).collect();
                let shared = dispatch::share_again(&driver.record(), &open, &busy, &driver.agents(), &failed)?;
                report.held.extend(shared.held);
                given = shared.given;
            }
        }
        for (id, agent) in &given {
            let approved = state.approved.contains(id);
            if state.control == Control::Running && (policy.auto_start || approved) && driver.can_start() {
                state.approved.retain(|a| a != id);
                let how = if approved { "사람이 승인해" } else { "자동 시작 정책으로" };
                match driver.start(id, agent) {
                    Ok(()) => lines.push(entry("start", id, agent, format!("{how} 시작했어요"))),
                    Err(error) => {
                        lines.push(entry("start-failed", id, agent, format!("{how} 시작하려 했지만 못 했어요: {error}")));
                        report.held.push((id.clone(), error));
                    }
                }
            } else {
                once(format!("propose:{id}:{agent}"), entry("propose", id, agent, "시작할 수 있어요. 사람이 승인하면 시작해요".into()), &mut lines);
                report.proposed.push((id.clone(), agent.clone()));
            }
        }
        // An approval for an item that can no longer start is not kept for later.
        state.approved.retain(|id| board.items.iter().any(|i| i.id == *id && matches!(i.status, Status::Todo | Status::Blocked)));

        let unfinished = board.items.iter().any(|i| i.status != Status::Done);
        report.stuck = unfinished && running.is_empty() && given.is_empty() && !report.waiting.is_empty() && state.control != Control::Halted;
        if report.stuck {
            once("stuck".into(), entry("stuck", "", "", format!("도는 일 없이 {}개가 사람을 기다려요", report.waiting.len())), &mut lines);
        }

        state.told = told;
        state.told.truncate(TOLD_KEEP);
        for line in lines {
            note(host, &self.root, line)?;
        }
        let me = self.me.clone();
        let kept = report.clone();
        // Approvals used or dropped on this beat; one a person gave while it ran stays.
        let used: Vec<String> = approved_before.into_iter().filter(|id| !state.approved.contains(id)).collect();
        let failed = state.failed.clone();
        let saved = update(host, &self.root, move |s| {
            // A pause or halt a person asked for while this beat ran is not undone by it.
            let control = s.control;
            s.approved.retain(|id| !used.contains(id));
            s.failed = failed;
            s.told = state.told;
            s.owner = me;
            s.until = now + LEASE_MS;
            s.report = Report { control, ..kept };
        })?;
        Ok(saved.report)
    }

    /// Lets the folder go, so another supervisor need not wait out the hold.
    pub fn release(&self, host: &dyn Host) -> Result<(), String> {
        let me = self.me.clone();
        update(host, &self.root, |s| {
            if s.owner == me {
                s.owner.clear();
                s.until = 0;
            }
        })
        .map(|_| ())
    }
}

/// What a finished turn brought to the judging: the worker's last words and what was found.
pub struct Turn<'a> {
    /// The worker's last text.
    pub answer: &'a str,
    /// How the project's confirmed test command went.
    pub tests: &'a Tests,
    /// What the look at the changed text found; None when the files couldn't be read.
    pub check: Option<&'a [Finding]>,
    /// What another vendor's agent said of the diff: None when it wasn't asked, an error when it
    /// was asked and didn't answer.
    pub review: Option<Result<&'a [Finding], &'a str>>,
    /// The folder's changes since the turn began.
    pub files: &'a [String],
    /// Those among them no test takes from or names.
    pub untested: &'a [String],
}

/// The supervisor's own words on a card, in the shell's language. [`Korean`] is the default.
pub trait Words {
    fn no_result(&self) -> String;
    fn no_result_short(&self) -> String;
    fn review_failed(&self, why: &str) -> String;
    fn no_tests(&self, shown: &str) -> String;
    fn listed_more(&self, shown: &str, more: usize) -> String;
    fn sent_back(&self, bounces: u32, limit: u32, checked: &str) -> String;
    fn unread(&self) -> String;
    /// A line pado-board wrote for the worker, in the shell's language.
    fn board_line(&self, text: &str) -> String {
        text.to_string()
    }
}

pub struct Korean;

impl Words for Korean {
    fn no_result(&self) -> String {
        "에이전트가 `결과:` 줄 없이 멈췄어요. 대화를 보고 이어서 시키거나 직접 확인해 주세요.".into()
    }
    fn no_result_short(&self) -> String {
        "결과 줄 없음".into()
    }
    fn review_failed(&self, why: &str) -> String {
        format!("검토를 하지 못했어요 ({why})")
    }
    fn no_tests(&self, shown: &str) -> String {
        format!("주의: 바뀐 코드를 다루는 테스트를 찾지 못했어요: {shown}")
    }
    fn listed_more(&self, shown: &str, more: usize) -> String {
        format!("{shown} 외 {more}개")
    }
    fn sent_back(&self, bounces: u32, limit: u32, checked: &str) -> String {
        format!("돌려보냈어요 ({bounces}/{limit}): {checked}")
    }
    fn unread(&self) -> String {
        "바뀐 파일을 읽지 못해 위험 신호 검사를 하지 못했어요. 변경을 직접 확인해 주세요.".into()
    }
}

/// What the board says of an item once its worker's turn has ended, by the board's rules
/// (`pado-board`): the worker's closing line, the files it changed, whether it kept to its range,
/// and whether any test reaches what it changed. An item closes on its own only when the look at
/// its text really ran; the report names the checks that did not.
///
/// The second value is what to send back to the worker when its work didn't pass (failing tests,
/// a result too long); the item then stays with it.
pub fn settle(item: &Item, board: &Board, flow: &Flow, turn: &Turn, words: &dyn Words, now: u64) -> (Item, Option<String>) {
    let mut out = item.clone();
    for file in rules::own_changes(item, board, turn.files) {
        if !out.changed.iter().any(|c| c == file) && out.changed.len() < 500 {
            out.changed.push(file.to_string());
        }
    }
    out.updated = now;
    out.ran = vec![];
    out.signals = vec![];
    let reply = rules::parse_reply(turn.answer);
    let wait = |out: &mut Item, at: Stage, result: String, reason: String, checked: String| {
        out.status = Status::Review;
        out.stopped = Some(at);
        out.result = result.chars().take(600).collect();
        out.reason = reason;
        out.checked = checked;
        out.waiting = now;
    };
    let check = turn.check;
    let verdict = match &reply {
        // The process has ended, so there is no more to wait for: a person reads what it said.
        None => {
            let said = turn.answer.split_whitespace().collect::<Vec<_>>().join(" ");
            wait(&mut out, Stage::Result, said, words.no_result(), words.no_result_short());
            return (out, None);
        }
        Some(Reply::Blocked(_)) => rules::judge(&out, reply.as_ref(), &Tests::None, &[], flow, &[]),
        Some(Reply::Done(_)) => {
            // Only tests that ran and passed count as a check that ran.
            if out.tests && matches!(turn.tests, Tests::Pass { .. }) {
                out.ran.push(Stage::Tests);
            }
            // What the look at the changed text found: dangers hold the item, the rest is read on its report.
            let found = check.unwrap_or(&[]);
            let danger: Vec<String> = found.iter().filter(|f| f.level == Level::Danger && f.rule != "tests" && !f.rule.starts_with("review-")).map(|f| f.text.clone()).collect();
            if check.is_some() {
                out.ran.push(Stage::Danger);
            }
            // What the other agent insists on holds the item; a review that couldn't be had does too,
            // rather than passing for one that found nothing.
            let (insisted, reviewed): (Vec<String>, &[Finding]) = match turn.review {
                Some(Ok(said)) => {
                    out.ran.push(Stage::Review);
                    (said.iter().filter(|f| f.level == Level::Danger).map(|f| f.text.clone()).collect(), said)
                }
                Some(Err(why)) => (vec![words.review_failed(&why.chars().take(160).collect::<String>())], &[]),
                None => (vec![], &[]),
            };
            let all: Vec<Finding> = found.iter().chain(reviewed).cloned().collect();
            out.signals = pado_board::review::signals_of(&all);
            let judged = rules::judge(&out, reply.as_ref(), turn.tests, &danger, flow, &insisted);
            let seen = out.clone();
            let outside = pado_board::review::outside(&seen);
            let bare: Vec<&str> = turn.untested.iter().map(String::as_str).filter(|f| seen.changed.iter().any(|c| c == f)).collect();
            if !bare.is_empty() {
                let shown = if bare.len() > 5 { words.listed_more(&bare[..5].join(", "), bare.len() - 5) } else { bare.join(", ") };
                out.signals.push(words.no_tests(&shown));
                out.signals.truncate(10);
            }
            rules::hold_untested(rules::hold_outside(judged, &outside), &seen, &bare)
        }
    };
    match verdict {
        Verdict::Keep => {}
        Verdict::Blocked { reason, at } => {
            out.status = Status::Blocked;
            out.reason = reason;
            out.stopped = Some(at);
        }
        // Back to the worker with only what failed; the item stays with it.
        Verdict::Bounce { text, checked, at } => {
            out.bounces += 1;
            out.stopped = Some(at);
            out.reason = words.sent_back(out.bounces, flow.bounce_limit, &words.board_line(&checked));
            out.checked = checked;
            return (out, Some(words.board_line(&text)));
        }
        Verdict::Review { result, reason, checked, at } => wait(&mut out, at, result, reason, checked),
        // Nothing asked for a person and every check ran: the item is done.
        Verdict::Done { result, checked } if check.is_some() => {
            out.status = Status::Done;
            out.stopped = None;
            out.result = result.chars().take(600).collect();
            out.reason = String::new();
            out.checked = checked;
            out.waiting = 0;
        }
        Verdict::Done { result, checked } => wait(&mut out, Stage::Danger, result, words.unread(), checked),
    }
    (out, None)
}

/// The log line for a turn's judging: what became of the item, and why.
pub fn judged(before: &Item, after: &Item, bounce: bool, now: u64) -> Entry {
    let word = match (bounce, after.status) {
        (true, _) => "되돌려 보냈어요",
        (_, Status::Done) => "규칙으로 끝냈어요",
        (_, Status::Review) => "사람 확인을 기다려요",
        (_, Status::Blocked) => "막혔어요",
        _ => "아직 진행 중이에요",
    };
    let why = if after.reason.is_empty() { after.checked.clone() } else { after.reason.clone() };
    Entry { at: now, kind: "judge".into(), item: before.id.clone(), text: if why.is_empty() { word.to_string() } else { format!("{word}: {why}") }, ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Confirm, DirHost};
    use std::sync::atomic::{AtomicBool, Ordering};

    fn data(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pado-supervise-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// A host that answers its dialogs as told.
    struct Answering(PathBuf, AtomicBool);
    impl Host for Answering {
        fn data_dir(&self) -> Result<PathBuf, String> {
            Ok(self.0.clone())
        }
        fn confirm(&self, _: &Confirm) -> bool {
            self.1.load(Ordering::Relaxed)
        }
        fn emit(&self, _: &str, _: serde_json::Value) {}
    }

    /// A driver over a board in memory: what it was asked to do is kept for the test to read.
    #[derive(Default)]
    struct Fake {
        board: Board,
        flow: Flow,
        running: Vec<Running>,
        agents: Vec<String>,
        failed: Vec<(String, String)>,
        started: Vec<(String, String)>,
        stopped: Vec<(String, bool)>,
        refuse: bool,
    }
    impl Driver for Fake {
        fn board(&self) -> Result<(Board, Flow), String> {
            Ok((self.board.clone(), self.flow.clone()))
        }
        fn running(&self) -> Vec<Running> {
            self.running.clone()
        }
        fn agents(&self) -> Vec<String> {
            self.agents.clone()
        }
        fn record(&self) -> Vec<Outcome> {
            vec![]
        }
        fn failed(&self) -> Vec<(String, String)> {
            self.failed.clone()
        }
        fn start(&mut self, item: &str, agent: &str) -> Result<(), String> {
            if self.refuse {
                return Err("겹쳐요".into());
            }
            self.started.push((item.into(), agent.into()));
            let it = self.board.items.iter_mut().find(|i| i.id == item).unwrap();
            it.status = Status::Doing;
            self.running.push(Running { item: item.into(), session: format!("s-{item}"), agent: agent.into(), files: it.files.clone(), since: 0 });
            Ok(())
        }
        fn stop(&mut self, run: &Running, timed_out: bool) -> Result<(), String> {
            self.stopped.push((run.item.clone(), timed_out));
            self.running.retain(|r| r.item != run.item);
            if let Some(it) = self.board.items.iter_mut().find(|i| i.id == run.item) {
                it.status = Status::Blocked;
                it.stopped = Some(Stage::Work);
            }
            Ok(())
        }
    }

    fn todo(id: &str, file: &str) -> Item {
        Item { id: id.into(), title: id.into(), files: vec![file.into()], status: Status::Todo, ..Default::default() }
    }

    fn fake(items: Vec<Item>) -> Fake {
        Fake { board: Board { items, ..Default::default() }, agents: vec!["claude".into(), "codex".into()], ..Default::default() }
    }

    fn kinds(host: &dyn Host, root: &str) -> Vec<String> {
        log(host, root, 100).unwrap().into_iter().map(|e| e.kind).collect()
    }

    #[test]
    fn by_default_nothing_starts_until_a_person_approves_it() {
        let host = DirHost(data("approve"));
        let root = "C:/folder";
        let sup = Supervisor::new(root, "test");
        let mut d = fake(vec![todo("a", "src/a.rs"), todo("b", "src/b.rs")]);
        let report = sup.tick(&host, &mut d, 1_000).unwrap();
        assert!(d.started.is_empty(), "started without being asked: {:?}", d.started);
        assert_eq!(report.proposed.len(), 2);
        // The same proposal is logged once, not on every beat.
        sup.tick(&host, &mut d, 2_000).unwrap();
        assert_eq!(kinds(&host, root).iter().filter(|k| *k == "propose").count(), 2);
        approve(&host, root, &["b".into()], 3_000).unwrap();
        let report = sup.tick(&host, &mut d, 4_000).unwrap();
        assert_eq!(d.started.iter().map(|(i, _)| i.as_str()).collect::<Vec<_>>(), ["b"]);
        assert_eq!(report.proposed.iter().map(|(i, _)| i.as_str()).collect::<Vec<_>>(), ["a"]);
        assert!(load(&host, root).unwrap().approved.is_empty(), "an approval is used once");
        assert!(kinds(&host, root).contains(&"start".to_string()));
        let _ = std::fs::remove_dir_all(&host.0);
    }

    #[test]
    fn work_waiting_for_a_person_is_never_moved_on() {
        let host = DirHost(data("wait"));
        let root = "C:/folder";
        let sup = Supervisor::new(root, "test");
        let mut d = fake(vec![
            Item { status: Status::Review, reason: "직접 확인".into(), ..todo("look", "a") },
            Item { decision: true, ..todo("decide", "b") },
            Item { status: Status::Blocked, stopped: Some(Stage::Manual), reason: "막힘: 키가 없어요".into(), ..todo("stuck", "c") },
        ]);
        let host2 = Answering(host.0.clone(), AtomicBool::new(true));
        policy_set(&host2, root, Policy { auto_start: true, ..Default::default() }, 0).unwrap().unwrap();
        let report = sup.tick(&host, &mut d, 1_000).unwrap();
        assert!(d.started.is_empty());
        assert_eq!(report.waiting.iter().map(|(i, _)| i.as_str()).collect::<Vec<_>>(), ["look", "decide", "stuck"]);
        assert!(report.stuck, "nothing runs and only people can move it");
        assert_eq!(d.board.items[0].status, Status::Review);
        let _ = std::fs::remove_dir_all(&host.0);
    }

    #[test]
    fn a_turn_past_the_limit_is_stopped_and_the_next_try_goes_to_another_agent() {
        let host = Answering(data("timeout"), AtomicBool::new(true));
        let root = "C:/folder";
        let sup = Supervisor::new(root, "test");
        policy_set(&host, root, Policy { auto_start: true, turn_seconds: 60, ..Default::default() }, 0).unwrap().unwrap();
        let mut d = fake(vec![Item { status: Status::Doing, ..todo("a", "src/a.rs") }]);
        d.running.push(Running { item: "a".into(), session: "s1".into(), agent: "claude".into(), files: vec!["src/a.rs".into()], since: 0 });
        // Under the limit: left alone.
        sup.tick(&host, &mut d, 59_000).unwrap();
        assert!(d.stopped.is_empty());
        sup.tick(&host, &mut d, 61_000).unwrap();
        assert_eq!(d.stopped, [("a".to_string(), true)]);
        // Stopped, it is tried again on the same beat, by the agent that hadn't failed at it.
        assert_eq!(d.started, [("a".to_string(), "codex".to_string())]);
        assert!(kinds(&host, root).contains(&"timeout".to_string()));
        let _ = std::fs::remove_dir_all(&host.0);
    }

    #[test]
    fn retries_stop_at_the_policys_count_and_go_to_a_person() {
        let host = Answering(data("tries"), AtomicBool::new(true));
        let root = "C:/folder";
        let sup = Supervisor::new(root, "test");
        policy_set(&host, root, Policy { auto_start: true, tries: 1, ..Default::default() }, 0).unwrap();
        // Turning retries down checks more: no dialog asked.
        host.1.store(false, Ordering::Relaxed);
        let mut d = fake(vec![Item { status: Status::Blocked, stopped: Some(Stage::Work), ..todo("a", "src/a.rs") }]);
        d.failed.push(("a".into(), "claude".into()));
        let report = sup.tick(&host, &mut d, 1_000).unwrap();
        assert!(d.started.is_empty());
        assert_eq!(report.waiting.len(), 1);
        assert!(report.waiting[0].1.contains("1번 실패"));
        let _ = std::fs::remove_dir_all(&host.0);
    }

    #[test]
    fn pause_keeps_running_work_and_halt_stops_it() {
        let host = Answering(data("halt"), AtomicBool::new(true));
        let root = "C:/folder";
        let sup = Supervisor::new(root, "test");
        policy_set(&host, root, Policy { auto_start: true, ..Default::default() }, 0).unwrap();
        let mut d = fake(vec![Item { status: Status::Doing, ..todo("a", "src/a.rs") }, todo("b", "src/b.rs")]);
        d.running.push(Running { item: "a".into(), session: "s1".into(), agent: "claude".into(), files: vec!["src/a.rs".into()], since: 0 });
        pause(&host, root, 1).unwrap();
        let report = sup.tick(&host, &mut d, 1_000).unwrap();
        assert!(d.started.is_empty() && d.stopped.is_empty());
        assert_eq!((report.control, report.proposed.len()), (Control::Paused, 1));
        halt(&host, root, 2).unwrap();
        let report = sup.tick(&host, &mut d, 2_000).unwrap();
        assert_eq!(d.stopped, [("a".to_string(), false)]);
        assert!(d.started.is_empty() && report.proposed.is_empty() && !report.stuck);
        assert_eq!(report.control, Control::Halted);
        // Resuming is a person's doing: what the halt stopped may start again, with the rest.
        resume(&host, root, 3).unwrap();
        sup.tick(&host, &mut d, 3_000).unwrap();
        assert_eq!(d.started.len(), 2, "{:?}", d.started);
        let k = kinds(&host, root);
        for kind in ["pause", "halt", "halt-stop", "resume", "start", "policy"] {
            assert!(k.contains(&kind.to_string()), "{kind} missing from {k:?}");
        }
        let _ = std::fs::remove_dir_all(&host.0);
    }

    #[test]
    fn loosening_the_policy_asks_first_and_undecided_settings_stay_off() {
        let host = Answering(data("policy"), AtomicBool::new(false));
        let root = "C:/folder";
        assert_eq!(policy(&host, root).unwrap(), Policy::default());
        assert!(!Policy::default().auto_start && !Policy::default().auto_pick && !Policy::default().lead_may_start);
        assert_eq!(policy_set(&host, root, Policy { auto_start: true, ..Default::default() }, 0).unwrap(), None);
        assert!(!policy(&host, root).unwrap().auto_start);
        // Watching more is never asked about.
        assert!(policy_set(&host, root, Policy { turn_seconds: 600, ..Default::default() }, 0).unwrap().is_some());
        assert_eq!(policy_set(&host, root, Policy { turn_seconds: 0, ..Default::default() }, 0).unwrap(), None);
        assert!(policy_set(&host, root, Policy { auto_pick: true, ..Default::default() }, 0).is_err());
        assert!(policy_set(&host, root, Policy { lead_may_start: true, ..Default::default() }, 0).is_err());
        assert!(policy_set(&host, root, Policy { tries: 9, ..Default::default() }, 0).is_err());
        assert!(policy_set(&host, root, Policy { turn_seconds: 5, ..Default::default() }, 0).is_err());
        let _ = std::fs::remove_dir_all(&host.0);
    }

    #[test]
    fn a_second_supervisor_only_shows_while_the_first_holds_the_folder() {
        let host = Answering(data("lease"), AtomicBool::new(true));
        let root = "C:/folder";
        policy_set(&host, root, Policy { auto_start: true, ..Default::default() }, 0).unwrap();
        let first = Supervisor { root: root.into(), me: "window:1".into() };
        let second = Supervisor { root: root.into(), me: "cli:2".into() };
        let mut d = fake(vec![todo("a", "src/a.rs")]);
        d.refuse = true;
        first.tick(&host, &mut d, 1_000).unwrap();
        d.refuse = false;
        second.tick(&host, &mut d, 2_000).unwrap();
        assert!(d.started.is_empty(), "two supervisors acted on one folder");
        // Once the hold runs out, or is let go, the other takes over.
        first.release(&host).unwrap();
        second.tick(&host, &mut d, 3_000).unwrap();
        assert_eq!(d.started.len(), 1);
        assert_eq!(load(&host, root).unwrap().owner, "cli:2");
        let _ = std::fs::remove_dir_all(&host.0);
    }

    #[test]
    fn a_full_review_queue_holds_new_work() {
        let host = Answering(data("full"), AtomicBool::new(true));
        let root = "C:/folder";
        policy_set(&host, root, Policy { auto_start: true, ..Default::default() }, 0).unwrap();
        let sup = Supervisor::new(root, "test");
        let mut d = fake(vec![Item { status: Status::Review, ..todo("r", "x") }, todo("a", "src/a.rs")]);
        d.flow.review_limit = 1;
        let report = sup.tick(&host, &mut d, 1_000).unwrap();
        assert!(d.started.is_empty());
        assert!(report.held.iter().any(|(id, _)| id == "a"));
        let _ = std::fs::remove_dir_all(&host.0);
    }

    #[test]
    fn the_log_keeps_its_newest_lines() {
        let host = DirHost(data("log"));
        let root = "C:/folder";
        for n in 0..(LOG_KEEP + LOG_SLACK + 50) {
            note(&host, root, Entry { at: n as u64, kind: "judge".into(), text: "x".repeat(200), ..Default::default() }).unwrap();
        }
        let all = log(&host, root, usize::MAX).unwrap();
        assert!(all.len() <= LOG_KEEP + LOG_SLACK, "{}", all.len());
        assert_eq!(all.last().unwrap().at, (LOG_KEEP + LOG_SLACK + 49) as u64);
        let _ = std::fs::remove_dir_all(&host.0);
    }

    #[test]
    fn a_turn_is_judged_without_a_window() {
        let board = Board::default();
        let flow = Flow::default();
        let item = Item { id: "i1".into(), status: Status::Doing, tests: true, ..Default::default() };
        let failing = Tests::Fail { command: "cargo test".into(), output: "boom".into() };
        let turn = Turn { answer: "결과: 고쳤어요", tests: &failing, check: Some(&[]), review: None, files: &[], untested: &[] };
        let (after, bounce) = settle(&item, &board, &flow, &turn, &Korean, 5);
        assert!(bounce.is_some());
        assert_eq!((after.status, after.bounces), (Status::Doing, 1));
        assert!(after.reason.starts_with("돌려보냈어요 (1/2)"));
        let line = judged(&item, &after, true, 5);
        assert_eq!((line.kind.as_str(), line.item.as_str()), ("judge", "i1"));
        assert!(line.text.starts_with("되돌려 보냈어요"));
        let passing = Tests::Pass { command: "cargo test".into(), seconds: 1 };
        let turn = Turn { tests: &passing, ..turn };
        let (after, bounce) = settle(&item, &board, &flow, &turn, &Korean, 5);
        assert_eq!((after.status, bounce), (Status::Done, None));
        let silent = Turn { answer: "음", ..turn };
        assert_eq!(settle(&item, &board, &flow, &silent, &Korean, 5).0.status, Status::Review);
    }
}
