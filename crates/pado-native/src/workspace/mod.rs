//! Native workbench state. Reuses pado-core stores/processes and pado-index; no webview bridge.
use crate::i18n;
use pado_core::{Confirm, Host, agent, board, places};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    time::{SystemTime, UNIX_EPOCH},
};

mod agents;
pub(crate) mod compare;
mod browser_login;
// Not `board`: that name is pado-core's board, used all through.
#[path = "board.rs"]
mod work_board;
mod layout;
pub(crate) mod lsp_servers;
mod review;
pub(crate) mod settings;
pub(crate) mod onboarding;
pub(crate) mod imports;
mod tasks;
pub(crate) mod updater;

pub struct NativeHost {
    pub data: PathBuf,
    tx: SyncSender<(String, Value)>,
}
impl Host for NativeHost {
    fn data_dir(&self) -> Result<PathBuf, String> {
        Ok(self.data.clone())
    }
    fn confirm(&self, _: &Confirm) -> bool {
        false
    } // No rule is loosened without a native confirmation UI.
    fn emit(&self, event: &str, payload: Value) {
        let _ = self.tx.send((event.into(), payload));
    }
}
/// A skill from outside on its way in. Held in memory: nothing is kept until the user says so.
pub enum SkillStage {
    Idle,
    /// Being fetched or checked; what is being done.
    Loading(String),
    /// The address holds several: which one.
    Choose(Vec<pado_core::skills::Found>),
    /// Fetched and checked, shown for the user's word.
    Review(Box<pado_core::skills::Candidate>),
    /// Nothing to show after all; what to say instead.
    Done(String),
    /// What looking for skills found: Pado's suggestions, then repositories.
    Results(Vec<pado_core::skills::Hit>),
}
/// A registered server whose package has a newer release.
#[derive(Clone)]
pub struct McpUpdate {
    pub id: String,
    pub name: String,
    pub package: String,
    pub from: String,
    pub to: String,
}
/// Looking for newer versions of the registered servers' packages.
pub enum McpUpdates {
    Idle,
    Checking,
    /// What is newer, and a line on the rest.
    Found(Vec<McpUpdate>, String),
}
/// A flow being run, or the last one run: its steps as they came, and how it ended.
/// A typed line as the screen shows it: the value of a `secret NAME=value` part, and of a part
/// whose name is one of `secret_names`, is dots. Parts are split at " || " as the lines are read.
/// Only what is shown changes; the line itself is read as typed.
pub fn veiled(line: &str, secret_names: &[String]) -> String {
    line.split(" || ")
        .map(|part| {
            let Some((name, value)) = part.split_once('=') else { return part.to_string() };
            let plain = name.trim();
            if plain.starts_with("secret ") || secret_names.iter().any(|s| s == plain) {
                // Spaces around the value stay, so the caret at the end is where it was.
                format!("{name}={}", value.chars().map(|c| if c == ' ' { ' ' } else { '•' }).collect::<String>())
            } else {
                part.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" || ")
}

/// How many changed files the review shows, and how much of each one's diff.
const REVIEW_FILES: usize = 40;
const REVIEW_DIFF: usize = 12_000;

/// The board's waiting work shared out among the agents, shown before anything starts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShareOut {
    /// The board as it was when this was worked out: it is not started on a board that changed.
    stamp: String,
    /// (item, its title, the agent it would go to, what Pado read of the code for it).
    pub given: Vec<(String, String, String, String)>,
    /// (the item's title, why it waits).
    pub held: Vec<(String, String)>,
}

/// One changed file in the review of a task's last turn.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
pub struct ReviewFile {
    pub path: String,
    /// "A" added, "M" modified, "D" deleted.
    pub status: String,
    pub diff: String,
    /// Changed again after the turn ended: putting it back also loses that later change.
    #[serde(default)]
    pub later: bool,
}

/// How many of a turn's changed files are read for its check, and how much of the tests'
/// output is kept with it.
const CHECK_FILES: usize = 100;
const CHECK_OUTPUT: usize = 2000;

/// The look at what a turn changed, as the check item kept in the task (the shape the page's own
/// check items have): how many files, the risk signals in them (pado-board's rules), and how the
/// project's confirmed tests went. `None` when the turn changed nothing. Reads files and runs
/// the tests: off the UI thread. With `scope` (another task worked in the folder meanwhile), only
/// what this turn's agent said it wrote is read; another task's changes are left out, and changes
/// nobody named are listed apart as maybe another task's.
fn turn_check(host: &dyn pado_core::Host, index: &pado_index::service::Service, root: &Path, place: &str, tree: &str, scope: Option<&pado_core::turnfiles::Scope>) -> Option<Value> {
    let all = pado_core::checkpoint::diff(host, place, tree).ok()?;
    let split = pado_core::turnfiles::split(all.iter().map(|c| c.path.as_str()), scope);
    if split.own.is_empty() && split.unsure.is_empty() {
        return None;
    }
    let changed: Vec<pado_core::checkpoint::FileChange> = all.into_iter().filter(|c| split.own.contains(&c.path)).collect();
    let looked = changed_texts(host, place, tree, &changed);
    // Who outside this turn's files stands on what it reshaped or removed (the open folder's index).
    let texts: Vec<(String, Option<String>, Option<String>)> = looked.iter().map(|f| (f.path.clone(), f.before.clone(), f.after.clone())).collect();
    let impact = index.with_index(root, |index| pado_index::board::impact(index, &texts)).ok().flatten();
    let mut findings: Vec<Value> = pado_board::check::risk_signals(&looked).into_iter().take(20).map(|f| json!({"level": match f.level { pado_board::scoring::Level::Danger => "danger", pado_board::scoring::Level::Warn => "warn", pado_board::scoring::Level::Info => "info", pado_board::scoring::Level::Ok => "ok" }, "rule": f.rule, "text": f.text.chars().take(300).collect::<String>()})).collect();
    findings.extend(impact.map(|text| json!({"level": "warn", "rule": "impact", "text": text.chars().take(400).collect::<String>()})));
    // `tree`: the folder as the turn found it, so a cross review asked for later reads the same change.
    let mut check = json!({"files": changed.len(), "names": changed.iter().take(5).map(|c| c.path.clone()).collect::<Vec<_>>(), "findings": findings, "tree": tree});
    if !split.unsure.is_empty() {
        check["unsure"] = json!(split.unsure.len());
        check["unsureNames"] = json!(split.unsure.iter().take(5).collect::<Vec<_>>());
    }
    // The command the user confirmed for this project, and no other; none confirmed, none run.
    match pado_core::testrun::run(host, place) {
        Ok(run) => check["test"] = json!({"state": "done", "command": run.command, "success": run.success, "seconds": run.seconds, "output": tail(&run.output, CHECK_OUTPUT), "timedOut": run.timed_out}),
        Err(error) if error.contains("확인한 테스트 명령이 없어요") => {}
        Err(error) => check["test"] = json!({"state": "error", "message": error.chars().take(300).collect::<String>()}),
    }
    Some(check)
}
/// The changed files as they were in the snapshot and as they are now (the first [`CHECK_FILES`]).
fn changed_texts(host: &dyn pado_core::Host, place: &str, tree: &str, changed: &[pado_core::checkpoint::FileChange]) -> Vec<pado_board::check::Changed> {
    changed.iter().take(CHECK_FILES).map(|change| pado_board::check::Changed {
        path: change.path.clone(),
        before: if change.status == "A" { None } else { pado_core::checkpoint::read(host, place, tree, &change.path).ok().flatten() },
        after: if change.status == "D" { None } else { std::fs::read_to_string(Path::new(place).join(&change.path)).ok().map(|t| t.chars().take(400_000).collect()) },
    }).collect()
}
/// The end of a text, where a test run's results are.
fn tail(text: &str, most: usize) -> String {
    let count = text.chars().count();
    text.chars().skip(count.saturating_sub(most)).collect()
}

/// How much of a conversation is drawn: its last items, and of a run of tool uses its last few.
pub const TALK_ITEMS: usize = 80;
pub const TALK_TOOLS: usize = 3;

/// Who a row of the conversation is from.
pub const TALK_AGENT: u8 = 0;
pub const TALK_USER: u8 = 1;
/// A turn check: nothing found, a warning, a danger.
pub const TALK_CHECK: u8 = 2;
/// A run of the agent's tool uses, folded into one row.
pub const TALK_TOOLS_ROW: u8 = 5;

/// A task's conversation as rows to draw, oldest first: what was said, the turn checks, and the
/// agent's tool uses (the notices that start with "· ") folded so that a long run of them shows
/// as its count and its last few. Only the last [`TALK_ITEMS`] items are read.
pub fn talk_rows(items: &[Value]) -> Vec<(u8, String)> {
    let mut rows: Vec<(u8, String)> = vec![];
    let mut tools: Vec<&str> = vec![];
    let fold = |tools: &mut Vec<&str>, rows: &mut Vec<(u8, String)>| {
        if tools.is_empty() {
            return;
        }
        let shown: Vec<String> = tools.iter().rev().take(TALK_TOOLS).rev().map(|line| line.chars().take(200).collect()).collect();
        let head = if tools.len() > TALK_TOOLS { i18n::tr!("work.tools_head", n = tools.len(), TALK_TOOLS = TALK_TOOLS) } else { String::new() };
        rows.push((TALK_TOOLS_ROW, format!("{head}{}", shown.join("\n"))));
        tools.clear();
    };
    for item in &items[items.len().saturating_sub(TALK_ITEMS)..] {
        if item["kind"] == "check" {
            fold(&mut tools, &mut rows);
            let (worst, lines) = check_lines(item);
            rows.push((TALK_CHECK + match worst { "danger" => 2, "warn" => 1, _ => 0 }, lines.join("\n")));
            continue;
        }
        let Some(text) = item["text"].as_str() else { continue };
        if item["kind"] == "notice" && text.starts_with("· ") && !text.contains('\n') {
            tools.push(text);
            continue;
        }
        fold(&mut tools, &mut rows);
        rows.push((if item["kind"] == "user" { TALK_USER } else { TALK_AGENT }, text.chars().take(4000).collect()));
    }
    fold(&mut tools, &mut rows);
    rows
}

/// A check item as lines to show: the worst level in it ("danger", "warn" or "ok") and the lines.
pub fn check_lines(item: &Value) -> (&'static str, Vec<String>) {
    let mut worst = "ok";
    let names: Vec<&str> = item["names"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let files = item["files"].as_u64().unwrap_or(0);
    let mut lines = vec![i18n::tr!("work.turn.title", files = files, v = if names.is_empty() { String::new() } else { format!(": {}{}", names.join(", "), if files as usize > names.len() { " …" } else { "" }) })];
    for f in item["findings"].as_array().into_iter().flatten() {
        let (level, text) = (f["level"].as_str().unwrap_or(""), f["text"].as_str().unwrap_or(""));
        let word = match level {
            "danger" => {
                worst = "danger";
                i18n::t("dialog.skill_add.level_danger")
            }
            "warn" => {
                if worst == "ok" {
                    worst = "warn";
                }
                i18n::t("dialog.skill_add.level_warn")
            }
            // A reviewer's note, and its saying it found nothing.
            "info" if f["rule"].as_str().is_some_and(|r| r.starts_with("review-")) => i18n::t("dialog.skill_add.level_note"),
            "ok" if f["rule"].as_str().is_some_and(|r| r.starts_with("review-")) => {
                lines.push(text.to_string());
                continue;
            }
            _ => continue,
        };
        lines.push(format!("{word}: {text}"));
    }
    if lines.len() == 1 {
        lines.push(i18n::t("work.turn.no_risk").into());
    }
    // Changed while another task worked in the same folder, by nobody who said so.
    let unsure = item["unsure"].as_u64().unwrap_or(0);
    if unsure > 0 {
        let names: Vec<&str> = item["unsureNames"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        lines.push(i18n::tr!("work.turn.unsure", files = unsure, v = format!("{}{}", names.join(", "), if unsure as usize > names.len() { " …" } else { "" })));
    }
    match (item["review"]["state"].as_str(), item["review"]["reviewer"].as_str().map(|r| if r == "codex" { "Codex" } else { "Claude Code" })) {
        (Some("running"), Some(who)) => lines.push(i18n::tr!("work.turn.reviewing", who = who)),
        (Some("error"), Some(who)) => lines.push(i18n::tr!("work.turn.review_failed", who = who, v = item["review"]["message"].as_str().unwrap_or(""))),
        _ => {}
    }
    let test = &item["test"];
    match test["state"].as_str() {
        Some("done") if test["timedOut"] == true => {
            if worst == "ok" {
                worst = "warn";
            }
            lines.push(i18n::tr!("work.turn.tests_timeout", v = test["command"].as_str().unwrap_or("")));
        }
        Some("done") if test["success"] == true => lines.push(i18n::tr!("work.turn.tests_pass", v = test["command"].as_str().unwrap_or(""), v2 = pado_board::scoring::duration(test["seconds"].as_u64().unwrap_or(0)))),
        Some("done") => {
            worst = "danger";
            lines.push(i18n::tr!("work.turn.tests_fail", v = test["command"].as_str().unwrap_or("")));
            lines.extend(test["output"].as_str().unwrap_or("").lines().rev().filter(|l| !l.trim().is_empty()).take(6).collect::<Vec<_>>().into_iter().rev().map(|l| format!("  {}", l.chars().take(160).collect::<String>())));
        }
        Some("error") => lines.push(i18n::tr!("work.turn.tests_error", v = test["message"].as_str().unwrap_or(""))),
        _ => lines.push(i18n::t("work.turn.tests_none").into()),
    }
    (worst, lines)
}

/// How many of a candidate's changed files are read for its score.
const SCORE_FILES: usize = 50;

/// A comparison's scorecard (`Workspace::scorecard`).
pub struct ScoreTable {
    pub names: Vec<String>,
    pub scores: Vec<pado_board::scoring::Score>,
    /// The candidates standing best in: tests, risk signals, size of the change, time, tokens,
    /// cross review.
    pub best: [Vec<usize>; 6],
    pub ahead: Option<usize>,
}

/// The seconds a task's turns took, added up: from each request to the last thing said before
/// the next one, less the time its questions waited for the user's answer (`waitedMs`). Read
/// from the items' ids, which carry the time they were made.
fn turn_seconds(task: &Value) -> u64 {
    let at = |item: &Value| item["id"].as_str().and_then(|id| id.strip_prefix("n-")).and_then(|ms| ms.parse::<u64>().ok());
    let (mut total, mut began, mut last) = (0u64, None, None);
    for item in task["state"]["items"].as_array().into_iter().flatten() {
        let Some(time) = at(item) else { continue };
        if item["kind"] == "user" {
            total += began.zip(last).map_or(0, |(from, to): (u64, u64)| to.saturating_sub(from));
            (began, last) = (Some(time), None);
        } else if item["kind"] != "check" {
            last = Some(time);
        }
    }
    (total + began.zip(last).map_or(0, |(from, to)| to.saturating_sub(from))).saturating_sub(task["state"]["waitedMs"].as_u64().unwrap_or(0)) / 1000
}

/// How many agents one comparison may give the same request to.
pub const MAX_CANDIDATES: usize = 3;
/// Names task copies apart when several start in the same moment (a comparison's candidates).
static COPY_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// One candidate of a comparison: the same request given to another agent in a copy of its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub task: String,
    /// The agent, as it is called on screen.
    pub name: String,
    /// "running", "waiting", "error" or "idle".
    pub status: String,
    /// Files it changed in its copy and that are not in the folder; `None` until counted.
    pub files: Option<usize>,
    /// Its copy is still there.
    pub copy: bool,
}

/// One task's copy as a look at the folder's copies found it.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CopyRow {
    pub task: String,
    pub title: String,
    pub bytes: u64,
    /// Files changed there and not brought into the folder; `None` when that couldn't be read.
    pub waiting: Option<usize>,
}

#[derive(Clone, Default)]
pub struct FlowRun {
    pub name: String,
    pub steps: Vec<String>,
    /// Whether it went through, and what it said at the end. None while it runs.
    pub done: Option<(bool, String)>,
}
/// Looking for MCP servers in the registry.
pub enum McpSearch {
    Idle,
    Loading(String),
    Found(Vec<pado_core::market::Offer>),
}
/// An earlier version of a procedure set against what it holds now.
#[derive(Clone)]
pub struct SkillCompare {
    pub name: String,
    pub version: u32,
    /// Every version kept, oldest first.
    pub versions: Vec<u32>,
    pub diff: String,
}
/// A skill an agent wrote for the user to take in, with what the check over it said.
#[derive(Clone)]
pub struct Draft {
    pub name: String,
    pub md: String,
    /// (level, text) as `pado_core::skills::inspect` gave them.
    pub checks: Vec<(String, String)>,
}
/// Where an agent asked to make a skill puts it: inside the open folder, where it may write.
pub const DRAFTS: &str = ".pado/skill-drafts";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Tasks,
    Agents,
    Board,
    Chart,
    Review,
    Memory,
    Settings,
}

pub struct Workspace {
    pub open: bool,
    pub view: View,
    pub root: Option<PathBuf>,
    pub input: Option<crate::ai::Prompt>,
    pub typing: bool,
    /// The board item whose range is being written in the box, by id.
    pub ranging: Option<String>,
    /// The waiting board item being sent back, by id: the box holds what is wrong with it.
    pub returning: Option<String>,
    /// The folder's test command as the user confirmed it, and what Pado would suggest.
    pub tests: pado_core::testrun::Info,
    /// The last look at the finished work together: what went stale, and how the tests went over
    /// the folder as it stands. Held in memory only; a new look replaces it.
    pub together: Option<Together>,
    /// A look at the finished work together is on its way.
    pub checking_together: bool,
    /// What Pado keeps on disk and what a clean-up would remove, as last measured. Measured only
    /// when asked: it walks every file.
    pub storage: Option<(Vec<pado_core::storage::Part>, Vec<pado_core::storage::Removal>)>,
    /// The same room, told per open folder, biggest first.
    pub storage_folders: Vec<pado_core::storage::FolderUse>,
    /// The open folder's task copies, as last looked at (Settings).
    pub copy_survey: Option<Vec<CopyRow>>,
    pub surveying: bool,
    pub copy_note: String,
    pub measuring: bool,
    /// What the last clean-up did, in a line.
    pub cleaned: String,
    /// The MCP servers the user registered, on or off (`pado_core::registry`). Not per folder.
    pub mcp: Vec<pado_core::registry::McpServer>,
    /// The procedure library: skills, roles and flows (`pado_core::library`). Not per folder.
    pub library: Vec<pado_core::library::Procedure>,
    /// The agents panel's box is taking a new skill's name (rather than an MCP server).
    pub naming_skill: bool,
    /// What the name being taken is for: a role rather than a skill.
    pub naming_role: bool,
    /// The name being taken is for a flow.
    pub naming_flow: bool,
    /// The new flow is drafted from the browser actions of the task on screen ("name || what it does").
    pub recording_flow: bool,
    /// The flow the agents panel's box is taking input for.
    pub flow_input: Option<String>,
    /// The inputs of the flow about to run whose values are shown as dots while typed.
    pub flow_secrets: Vec<String>,
    /// The flow about to run goes to a light browser nobody watches, not the task's window.
    pub flow_unwatched: bool,
    /// The line being typed registers an ACP agent ("label = command").
    pub adding_agent: bool,
    /// Step-by-step form values collected for guided multi-field inputs in `Agents`.
    pub draft_parts: Vec<String>,
    /// The agents a new task is given to at once, each in a copy of its own, to compare what
    /// they make. Fewer than two: an ordinary task.
    pub compare_picks: Vec<String>,
    /// Set while a comparison's candidates are being started: the group they belong to.
    compare_group: Option<String>,
    /// Files each candidate changed in its copy, as last counted.
    pub candidate_files: HashMap<String, Option<usize>>,
    /// What each candidate changed, as last read: {files, added, removed, found}.
    candidate_marks: HashMap<String, Value>,
    candidates_stale: bool,
    /// The checks comparisons start by themselves (`compare`).
    auto_checks: compare::AutoChecks,
    /// Each task's raw agent lines, masked, for this window only.
    pub agent_log: crate::native_ui::agent_log::RawLog,
    /// When the board's file was last looked at for another process's writes, and the time it
    /// said it was written then (`follow_board`).
    board_looked: std::time::Instant,
    board_written: Option<std::time::SystemTime>,
    /// The task whose last turn another vendor's agent is reading now.
    pub reviewing: Option<String>,
    /// The task whose tests are being run again now.
    pub retesting: Option<String>,
    /// What happened each time work was given to an agent in the open folder
    /// (`pado_core::dispatch`): what the advice on who to give work to is counted from.
    pub dispatch: Vec<pado_core::dispatch::Outcome>,
    pub flow_run: Option<FlowRun>,
    /// Which provider setting the settings view's box is taking ("fim", "edit" or "model");
    /// None when it is taking the test command.
    pub ai_field: Option<&'static str>,
    /// The shell new terminals start (an id from `pado_core::pty::shells`); "" is the default.
    pub shell: String,
    /// The models each agent reached over ACP has said it offers (id, name). Not kept between runs.
    pub agent_models: HashMap<String, Vec<(String, String)>>,
    /// The model chosen for an agent, by the agent's own id. None leaves the agent's choice.
    pub agent_model: HashMap<String, String>,
    /// An agent is being asked for its models.
    pub models_reading: bool,
    pub settings_tab: u8,
    pub board_filter: u8,
    /// Which part of the agents panel is shown: 0 connections, 1 profiles, 2 extensions.
    pub agents_tab: u8,
    /// The chart is shown as the city of files (3D) rather than as nodes.
    pub chart_city: bool,
    /// The folder picked on the city (its path, "" for the top), and the folder it is narrowed to.
    pub chart_dir: Option<String>,
    pub chart_focus: Option<String>,
    /// How many steps of dependency the narrowed view reaches out: 1 to 3.
    pub chart_depth: u8,
    /// Which dependency lines the city shows: 0 those of the building picked, 1 gathered by folder, 2 all, 3 none.
    pub chart_links: u8,
    /// The camera over the city, and the zoom and shift of the node picture.
    pub chart_cam: pado_core::chartlayout::Camera,
    pub chart_zoom: f32,
    pub chart_pan: (f32, f32),
    /// Where the pointer was at the last move of a drag on the chart (the drag turns or shifts it).
    pub chart_drag: Option<(f32, f32)>,
    /// How far the pointer has gone since the press on the chart: a press that went far was a drag, not a click.
    pub chart_moved: f32,
    /// The node (its id) or the file (its path) picked on the chart.
    pub chart_picked: String,
    /// The answer for the whole map of files; Null until asked.
    pub city: Value,
    city_version: u64,
    /// The node picture's layout, kept while the same nodes and edges are shown: (key, positions).
    pub node_layout: (u64, Vec<(f32, f32)>),
    /// Which part of the picker is opened under its row of chips: 0 none, 1 together, 2 limit, 3 role, 4 time.
    pub picker_more: u8,
    /// The time a new task is allowed, in seconds; 0 is no limit. The director leaves out agents and
    /// models whose work took longer than this on average in the folder's record.
    pub time_limit: u64,
    /// The library role new tasks are given when no profile says otherwise; "" is none.
    pub role: String,
    /// The limits the user stated for each agent's subscription.
    pub limit_settings: HashMap<String, pado_core::limits::Setting>,
    /// What Pado has seen each agent use, and the limits it has seen them hit (see `pado_core::limits`).
    limit_uses: Vec<pado_core::limits::Use>,
    limit_hits: Vec<pado_core::limits::Hit>,
    /// Agents whose failure line said a limit was reached, until the next poll writes them down.
    limit_seen: Vec<String>,
    /// What each agent has said about its own windows (Claude Code's rate_limit_event, Codex's rate_limits), the last time it did.
    limit_reported: HashMap<String, Vec<pado_core::limits::Window>>,
    /// What the extensions tab's search results show: 0 everything, 1 skills only, 2 MCP servers only.
    pub ext_kind: u8,
    /// Skills an agent was asked to write into `.pado/skill-drafts`, read and checked, not yet taken in.
    pub drafts: Vec<Draft>,
    /// The picker for the agent, model and effort a new task starts with is open.
    pub picking: bool,
    /// The reasoning effort chosen for an agent (Codex only), by the agent's id. None leaves it to the CLI.
    pub agent_effort: HashMap<String, String>,
    /// The agents panel's box is taking a GitHub address to fetch a skill from.
    pub fetching_skill: bool,
    pub skill_stage: SkillStage,
    /// What the last skill that came in did, in a line.
    pub skill_note: String,
    skill_rx: Option<std::sync::mpsc::Receiver<Result<SkillStage, String>>>,
    /// What taking the skill on screen in would change in the procedure of that name.
    pub skill_diff: String,
    pub skill_compare: Option<SkillCompare>,
    /// Procedures are being chosen for a pack, and the agents panel's box takes its name.
    pub packing: bool,
    /// The agents panel's box is taking a new session profile.
    pub naming_profile: bool,
    /// The agents panel's box is taking words to look for skills with.
    pub searching_skill: bool,
    /// The marketplaces looked through for skills (owner/name), and whether the agents panel's box
    /// is taking one more.
    pub markets: Vec<String>,
    pub adding_market: bool,
    /// The agents panel's box is taking words to look for MCP servers with.
    pub searching_mcp: bool,
    pub mcp_search: McpSearch,
    mcp_rx: Option<std::sync::mpsc::Receiver<Result<Vec<pado_core::market::Offer>, String>>>,
    /// What the line just put in the box still needs from the user, for a server found.
    pub mcp_needs: Vec<String>,
    pub mcp_updates: McpUpdates,
    mcp_updates_rx: Option<std::sync::mpsc::Receiver<(Vec<McpUpdate>, String)>>,
    pub pack_picked: Vec<String>,
    /// New tasks work in a copy of their own (a git worktree) rather than in the open folder.
    pub copy_new: bool,
    /// The open folder is a git repository with a commit, so a task can have a copy.
    pub copy_ok: bool,
    /// Copies no saved task owns that still hold work not brought in: (copy, where the next
    /// bringing-in starts). Found when the folder opens; clean ones were removed then.
    pub leftovers: Vec<(String, String)>,
    /// What settling the leftovers did.
    pub leftover_note: String,
    /// The tasks view shows every session as a card rather than one conversation.
    pub overview: bool,
    /// The turns running with an agent that speaks ACP, by run.
    acp: HashMap<String, crate::acp::Run>,
    /// The verification gate: the questions held for the user about agents' browser actions.
    pub gate: pado_core::gate::Gate,
    /// New runs get the browser tool, behind the gate.
    pub browser: bool,
    /// The tasks' browser windows, kept open between an agent's turns.
    pub browsers: pado_core::taskbrowser::Browsers,
    /// The sites lent to tasks from the personal browser, and the key menu (browser_login.rs).
    pub login: browser_login::LoginLend,
    /// The memory notes, newest first, each with only the start of its text (the list is for
    /// finding one; the whole note is read when it is opened).
    pub notes: Vec<pado_core::memory::Note>,
    /// The key the open folder's project notes carry (what the memory tool goes by), as it was
    /// when the notes were last read. Empty with no folder open.
    pub note_project: String,
    /// What the notes are being searched for.
    pub note_query: String,
    /// The memory panel's box is taking a new note's title (rather than a search).
    pub naming_note: bool,
    /// New runs get the memory tool: agents can search, read and save notes (never delete).
    pub memory_tool: bool,
    /// New runs get the desktop tool (Cua-Driver, behind the gate): agents work desktop apps
    /// with a cursor of their own, without the user's mouse or keyboard.
    pub desktop: bool,
    /// The desktop tool is being fetched (after the user said yes in the system's dialog).
    pub desktop_fetching: bool,
    /// The sessions a line typed on the overview goes to.
    pub chosen: Vec<String>,
    pub agent: String,
    pub profile: String,
    profiles_loading: bool,
    pub profiles: Vec<pado_core::profiles::Profile>,
    pub writable: bool,
    pub tasks: Vec<Value>,
    pub selected: Option<String>,
    pub busy: HashMap<String, String>,
    pub board: board::Board,
    pub flow: board::Flow,
    pub chart: Value,
    pub error: String,
    /// Themes and snippets taken from VS Code extensions (settings).
    pub imports: imports::Imports,
    pub pending: Option<Value>,
    pub review: String,
    /// The changed files of the selected task's last turn, as last read.
    pub review_files: Vec<ReviewFile>,
    /// What the folder holds that its last commit does not, apart from the turn's own changes
    /// shown above them, and how many such files there are in all.
    pub folder_files: Vec<ReviewFile>,
    pub folder_total: usize,
    /// The file a first press said would be put back ("" for the whole turn).
    pub revert_armed: Option<String>,
    /// The last thing put back: (task, path or "" for the whole turn, the folder as it was just before).
    pub revert_undo: Option<(String, String, String)>,
    pub installed: Vec<(String, bool)>,
    pub loading: bool,
    pub host: Arc<NativeHost>,
    pub places: places::Workspaces,
    rx: Receiver<(String, Value)>,
    state: agent::AgentState,
    pub index: Arc<pado_index::service::Service>,
    runs: HashMap<String, (String, String)>,
    snapshots: HashMap<String, String>,
    cancelled: HashMap<String, Arc<AtomicBool>>,
    permissions: VecDeque<Value>,
    chart_version: u64,
    pub goal_mode: bool,
    pub planning: Option<String>,
    pub plan_problems: Vec<Value>,
    plan_stamp: String,
    plan_pending: bool,
    /// The last sharing-out worked out and not yet started or dropped, and whether one is being
    /// worked out now.
    pub share: Option<ShareOut>,
    pub share_pending: bool,
    /// The sharing-out being worked out was asked for by the flow's "다음 일 자동": it starts
    /// as soon as it is known, without being shown first.
    share_auto: bool,
    /// (board item, agent) for each time an agent stopped with an error on an item, so the item
    /// is not given to that agent again. Kept while the window is open, the last 200.
    share_failed: Vec<(String, String)>,
    /// The review's multibuffer (멀티버퍼 검토 상태): the turn's changes as one text, while open.
    pub multibuffer: Option<review::Multi>,
    // 작업 공간 복구·알림·문맥 (W6): workspace/layout.rs, workspace/tasks.rs.
    /// Who read which file, and what another task changed in it since (`filenotify`), by task id.
    pub files: pado_core::filenotify::FileTracker,
    /// The turns working in the open folder now and the files their agents said they wrote, so a
    /// turn's check leaves out what another task changed meanwhile (`turnfiles`).
    turn_files: pado_core::turnfiles::SharedTurns,
    /// The user's last edits and commands, put before a message when `recent_context` is on.
    pub activity: pado_core::activity::ActivityRing,
    /// Where the user is in the editor and what is wrong there, as the window last said.
    pub place: Option<(pado_core::activity::Place, Vec<pado_core::activity::Diagnostic>)>,
    pub recent_context: bool,
    /// The first-run guide, while it is open.
    pub onboarding: Option<onboarding::Onboarding>,
    pub layout_saver: pado_core::appstate::LayoutSaver,
    /// The layout as last handed to `layout_saver`, so an unchanged one isn't handed again.
    pub layout_last: Option<pado_core::appstate::WorkspaceLayout>,
    /// The terminals open when the folder was last closed: started again when the panel opens.
    pub terminals_kept: Vec<pado_core::appstate::Terminal>,
    /// Each task's own ports and the terminals started in it (`space`).
    pub spaces: pado_core::space::Spaces,
    /// Terminals of a task that was closed, for the window to end (`space::close`).
    pub terminals_closing: Vec<String>,
    /// Pado's own updates: what the last check found, and a download under way.
    pub update: updater::Updater,
}
/// The host as it is, but answering yes: for the one question the user has just been asked, and
/// answered, in a dialog of the system's own (`Editor::loosen_review`). Never used otherwise.
struct Confirmed<'a>(&'a dyn Host);
impl Host for Confirmed<'_> {
    fn data_dir(&self) -> Result<PathBuf, String> {
        self.0.data_dir()
    }
    fn confirm(&self, _: &Confirm) -> bool {
        true
    }
    fn emit(&self, event: &str, payload: Value) {
        self.0.emit(event, payload)
    }
}
/// Where the agent chosen for new tasks is kept between runs (Pado's state file).
const AGENT_KEY: &str = "pado.native.agent";
/// Where the profile chosen for new tasks is kept.
const PROFILE_KEY: &str = "pado.native.profile";
/// Where the marketplaces to look through are kept (the old page keeps its list under the same key).
const MARKETS_KEY: &str = "pado.marketSources";
/// Where the shell chosen for new terminals is kept (settings.json).
const SHELL_KEY: &str = "pado.terminal.shell";
/// Where the model chosen for an agent is kept (the agent's id follows).
const MODEL_KEY: &str = "pado.native.model.";
const EFFORT_KEY: &str = "pado.native.effort.";
/// The times the picker offers, in seconds: five minutes, a quarter of an hour, half an hour, an hour.
pub const TIME_LIMITS: [u64; 4] = [300, 900, 1800, 3600];
const TIME_LIMIT_KEY: &str = "pado.native.time-limit";
const ROLE_KEY: &str = "pado.native.role";
/// Every agent the app can start and whether its program is there: the two with a CLI of their
/// own, the ones reached over ACP, then the ACP agents the user registered.
fn installed_agents() -> Vec<(String, bool)> {
    let acp = crate::acp::AGENTS.iter().map(|(id, _, _)| id.to_string()).chain(crate::acp::custom_ids());
    ["codex", "claude"].into_iter().map(|id| (id.to_string(), agent::on_path(id).is_some())).chain(acp.map(|id| {
        let ready = crate::acp::program(&id).is_some_and(|(program, _)| agent_exe(&program).is_some());
        (id, ready)
    })).collect()
}
/// An agent's program as it can be started: a path the user wrote that is a file, or a name on PATH.
fn agent_exe(program: &str) -> Option<String> {
    if program.contains(['/', '\\']) {
        return Path::new(program).is_file().then(|| program.to_string());
    }
    agent::on_path(program)
}
/// The same stop the old board's planStop presents, before starting a worker.
fn native_profile(profile: &pado_core::profiles::Profile) -> Result<(), String> {
    let acp = crate::acp::program(&profile.agent).is_some();
    if !acp && !["claude", "codex"].contains(&profile.agent.as_str()) { return Err(i18n::t("work.profile.not_native").into()); }
    // An agent reached over ACP takes a model (by its own id) in the conversation, and nothing else.
    if profile.options.iter().any(|(key,value)| !value.is_empty() && key != "model" && !(!acp && profile.agent == "codex" && key == "effort")) {
        return Err(i18n::t("work.profile.unsupported").into());
    }
    Ok(())
}
/// The way of working a profile asks for, as the agent's run takes it. An agent reached over ACP
/// is told only whether it may change files ("plan-only" may not).
fn profile_mode(agent: &str, mode: &str) -> Result<String, String> {
    if crate::acp::program(agent).is_none() {
        return pado_core::profiles::cli_mode(agent, mode);
    }
    match mode {
        "plan-only" => Ok("read-only".into()),
        "quick" | "plan" => Ok("workspace-write".into()),
        _ => Err(i18n::t("work.profile.unknown_mode").into()),
    }
}
/// A new profile as typed in the agents panel: `name = agent`, then after " || " each: `model=…`,
/// `effort=…`, a variable `NAME=value`, or a secret one `secret NAME=value`. It starts reading
/// only, in the open folder; the card's switches change that.
pub fn parse_profile(line: &str) -> Result<pado_core::profiles::Profile, String> {
    let shape = i18n::t("work.profile.shape");
    let mut parts = line.split(" || ");
    let (name, agent) = parts.next().and_then(|first| first.split_once('=')).map(|(n, a)| (n.trim(), a.trim())).filter(|(n, a)| !n.is_empty() && !a.is_empty()).ok_or(shape)?;
    // An agent the user registered is named by its label (or its id).
    let agent = match agent {
        "codex" | "claude" => agent.to_string(),
        other => crate::acp::named(other).ok_or_else(|| i18n::tr!("work.profile.agent_names", v = crate::acp::AGENTS.iter().map(|(id, _, _)| *id).collect::<Vec<_>>().join(", ")))?,
    };
    let mut profile = pado_core::profiles::Profile { name: name.into(), agent, mode: "plan-only".into(), place: "folder".into(), ..Default::default() };
    for part in parts.map(str::trim).filter(|p| !p.is_empty()) {
        let (secret, pair) = match part.strip_prefix("secret ") {
            Some(rest) => (true, rest.trim()),
            None => (false, part),
        };
        let (key, value) = pair.split_once('=').map(|(k, v)| (k.trim(), v.trim())).filter(|(k, v)| !k.is_empty() && !v.is_empty()).ok_or(i18n::t("work.profile.options"))?;
        if !secret && ["model", "effort"].contains(&key) {
            profile.options.insert(key.into(), value.into());
        } else {
            profile.env.push(pado_core::profiles::EnvVar { name: key.into(), value: value.into(), secret });
        }
    }
    // What native can't apply is refused now rather than when a task starts.
    native_profile(&profile)?;
    Ok(profile)
}
fn plan_stop(problems: &[pado_board::plan::Problem], id: &str) -> Option<String> {
    problems.iter().find(|p| p.blocks_start && p.items.iter().any(|i| i == id)).map(|p| p.text.clone())
}
fn planned_items(answer: &str, existing: usize, at: u64) -> Result<Vec<board::Item>, String> {
    if answer.len() > 128 * 1024 { return Err(i18n::t("work.plan.too_big").into()); }
    let drafts = pado_board::plan::parse_plan(answer)?;
    if existing + drafts.len() > 200 { return Err(i18n::t("work.plan.board_full").into()); }
    let ids: Vec<String> = (0..drafts.len()).map(|n| format!("plan-{at}-{n}")).collect();
    Ok(drafts.into_iter().enumerate().map(|(n, d)| board::Item { id: ids[n].clone(), title: d.title, goal: d.goal, files: d.files, after: d.after.into_iter().map(|n| ids[n-1].clone()).collect(), tests: d.tests, output: d.output, decision: true, status: "todo".into(), updated: at, ..Default::default() }).collect())
}
/// Where a task's agent works: the open folder, or the task's own copy while it has one.
fn task_place(host: &dyn Host, task: &Value, root: &str) -> Result<String, String> {
    let cwd = task["agent"]["cwd"].as_str().unwrap_or(root);
    if pado_lsp::same_file(Path::new(cwd), Path::new(root)) {
        return Ok(root.into());
    }
    match task["worktree"]["state"].as_str() {
        Some("open" | "applying" | "trying") if places::in_copies(host, cwd) && Path::new(cwd).is_dir() => Ok(cwd.into()),
        Some("removed") => Err(i18n::t("work.resume.removed").into()),
        _ => Err(i18n::t("work.resume.elsewhere").into()),
    }
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn text_item(text: &str, kind: &str) -> Value {
    json!({"kind":kind,"id":format!("n-{}",now()),"text":text})
}
/// What the board says of an item once its worker's turn has ended, by the same rules the old
/// shell applies (`pado-board`): the worker's closing line, the files it changed, whether it kept
/// to its range, and whether any test reaches what it changed.
///
/// `files` are the folder's changes since the turn began, `untested` those among them no test
/// takes from or names, `tests` how the project's confirmed test command went, and `check` what
/// the look at the changed text found (None when the files couldn't be read, so no look was
/// taken), and `review` what another vendor's agent said of the diff (None when it wasn't
/// asked; an error when it was asked and didn't answer). An item closes on its own only when the
/// look at its text really ran; the report names the checks that did not.
///
/// The second value is what to send back to the worker when its work didn't pass (failing tests,
/// a result too long); the item then stays with it.
pub fn settle(item: &pado_board::Item, board: &pado_board::Board, flow: &pado_board::Flow, answer: &str, tests: &pado_board::rules::Tests, check: Option<&[pado_board::scoring::Finding]>, review: Option<Result<&[pado_board::scoring::Finding], &str>>, files: &[String], untested: &[String], now: u64) -> (pado_board::Item, Option<String>) {
    use pado_board::{Stage, Status, rules::{self, Reply, Tests, Verdict}};
    let mut out = item.clone();
    for file in rules::own_changes(item, board, files) {
        if !out.changed.iter().any(|c| c == file) && out.changed.len() < 500 {
            out.changed.push(file.to_string());
        }
    }
    out.updated = now;
    out.ran = vec![];
    out.signals = vec![];
    let reply = rules::parse_reply(answer);
    let wait = |out: &mut pado_board::Item, at: Stage, result: String, reason: String, checked: String| {
        out.status = Status::Review;
        out.stopped = Some(at);
        out.result = result.chars().take(600).collect();
        out.reason = reason;
        out.checked = checked;
        out.waiting = now;
    };
    let verdict = match &reply {
        // The process has ended, so there is no more to wait for: a person reads what it said.
        None => {
            let said = answer.split_whitespace().collect::<Vec<_>>().join(" ");
            wait(&mut out, Stage::Result, said, i18n::t("work.verdict.no_result").into(), i18n::t("work.verdict.no_result_short").into());
            return (out, None);
        }
        Some(Reply::Blocked(_)) => rules::judge(&out, reply.as_ref(), &Tests::None, &[], flow, &[]),
        Some(Reply::Done(_)) => {
            // Only tests that ran and passed count as a check that ran.
            if out.tests && matches!(tests, Tests::Pass { .. }) {
                out.ran.push(Stage::Tests);
            }
            // What the look at the changed text found: dangers hold the item, the rest is read on its report.
            let found = check.unwrap_or(&[]);
            let danger: Vec<String> = found.iter().filter(|f| f.level == pado_board::scoring::Level::Danger && f.rule != "tests" && !f.rule.starts_with("review-")).map(|f| f.text.clone()).collect();
            if check.is_some() {
                out.ran.push(Stage::Danger);
            }
            // What the other agent insists on holds the item; a review that couldn't be had does too,
            // rather than passing for one that found nothing.
            let (insisted, reviewed): (Vec<String>, &[pado_board::scoring::Finding]) = match review {
                Some(Ok(said)) => {
                    out.ran.push(Stage::Review);
                    (said.iter().filter(|f| f.level == pado_board::scoring::Level::Danger).map(|f| f.text.clone()).collect(), said)
                }
                Some(Err(why)) => (vec![i18n::tr!("work.verdict.review_failed", v = why.chars().take(160).collect::<String>())], &[]),
                None => (vec![], &[]),
            };
            let all: Vec<pado_board::scoring::Finding> = found.iter().chain(reviewed).cloned().collect();
            out.signals = pado_board::review::signals_of(&all);
            let judged = rules::judge(&out, reply.as_ref(), tests, &danger, flow, &insisted);
            let seen = out.clone();
            let outside = pado_board::review::outside(&seen);
            let bare: Vec<&str> = untested.iter().map(String::as_str).filter(|f| seen.changed.iter().any(|c| c == f)).collect();
            if !bare.is_empty() {
                let shown = if bare.len() > 5 { i18n::tr!("agents.store.listed_more", v = bare[..5].join(", "), v2 = bare.len() - 5) } else { bare.join(", ") };
                out.signals.push(i18n::tr!("work.verdict.no_tests", shown = shown));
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
            out.reason = i18n::tr!("work.verdict.sent_back", bounces = out.bounces, bounce_limit = flow.bounce_limit, checked = i18n::core(&checked));
            out.checked = checked;
            return (out, Some(i18n::core(&text).into_owned()));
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
        Verdict::Done { result, checked } => wait(&mut out, Stage::Danger, result, i18n::t("work.verdict.unread").into(), checked),
    }
    (out, None)
}

/// The files and folders an item may touch, from what the user wrote: separated by commas or
/// line breaks, relative to the folder. A path that leaves the folder, or names a drive, is
/// refused rather than dropped, so a typo doesn't quietly widen or lose the range.
pub fn parse_range(text: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = vec![];
    for raw in text.split([',', '\n']) {
        let path = raw.trim().replace('\\', "/");
        let path = path.trim_start_matches("./").trim_end_matches('/').to_string();
        if path.is_empty() {
            continue;
        }
        if path.starts_with('/') || path.contains(':') || path.split('/').any(|part| part == "..") {
            return Err(i18n::tr!("work.range.bad", v = raw.trim()));
        }
        if path.chars().count() > 200 {
            return Err(i18n::t("work.range.too_long").into());
        }
        if !out.iter().any(|p| p.eq_ignore_ascii_case(&path)) {
            out.push(path);
        }
    }
    if out.len() > 20 {
        return Err(i18n::t("work.range.too_many").into());
    }
    Ok(out)
}

/// The record of one look the user took at a waiting item: how long it had waited, how often
/// Pado had sent it back first, what its report flagged, and whether the user sent it back. The
/// board keeps the newest of these; they are what shows whether looking gets quicker and whether
/// the report points at real trouble.
pub fn review_record(item: &pado_board::Item, flow: &pado_board::Flow, commit: bool, sent_back: bool, now: u64) -> board::Review {
    let since = if item.waiting > 0 { item.waiting } else { item.updated };
    board::Review {
        at: now,
        waited: now.saturating_sub(since) / 1000,
        bounces: item.bounces,
        flags: pado_board::review::flags_of(item, flow, commit).iter().filter_map(|look| serde_json::to_value(look).ok()?.as_str().map(String::from)).collect(),
        sent_back,
    }
}

/// What looking at the finished work together found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Together {
    /// When it was looked at (ms since 1970).
    pub at: u64,
    /// For each item whose check no longer says what it said: its id and why.
    pub stale: Vec<(String, Vec<String>)>,
    /// How the tests went over the folder as it stands, in a line; empty when they weren't run.
    pub tests: String,
    /// The end of a failing run's output.
    pub output: String,
    pub failed: bool,
    /// Work still in progress whose changes were in the folder too, when the tests ran.
    pub mixed: usize,
}

/// A week, in milliseconds: how far back the board's numbers look.
pub const WEEK: u64 = 7 * 24 * 3600 * 1000;

/// One board type as the other: the two crates keep the same fields under the same names.
fn recast<A: serde::Serialize, B: serde::de::DeserializeOwned>(value: &A) -> Result<B, String> {
    serde_json::from_value(serde_json::to_value(value).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

fn append(task: &mut Value, item: Value) {
    if let Some(items) = task["state"]["items"].as_array_mut() {
        items.push(item);
        if items.len() > 200 {
            items.drain(..items.len() - 200);
        }
    }
}
fn save(host: &dyn Host, root: &str, task: &Value) -> Result<(), String> {
    pado_core::taskstore::save(
        host,
        root,
        task["id"].as_str().ok_or(i18n::t("work.tasks.no_task_id"))?,
        &task.to_string(),
    )
}

/// What to do when the desktop tool is asked for and no driver is there.
pub fn desktop_missing() -> &'static str {
    i18n::t("work.desktop_missing")
}

/// Fetches the desktop tool's release zip: from `url` (Cua's release on GitHub, or a test's own
/// server), following GitHub's redirect to its download host only, and never more than
/// [`pado_core::desktop::DOWNLOAD_MAX`]. Whether it is the release is checked by the caller.
pub fn fetch_release(url: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    const HOSTS: &[&str] = &["github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"];
    pado_core::net::allow(url).map_err(|b| i18n::core(&b.to_string()).into_owned())?;
    let client = reqwest::blocking::Client::builder()
        .user_agent("Pado")
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(300))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let ok = attempt.url().scheme() == "https" && attempt.url().host_str().is_some_and(|h| HOSTS.contains(&h)) && pado_core::net::allow(attempt.url().as_str()).is_ok();
            if ok && attempt.previous().len() <= 4 { attempt.follow() } else { attempt.stop() }
        }))
        .build()
        .map_err(|_| i18n::t("work.fetch.no_client").to_string())?;
    let response = client.get(url).send().map_err(|e| i18n::tr!("work.fetch.failed", e = e))?;
    if !response.status().is_success() {
        return Err(i18n::tr!("work.fetch.failed_status", status = response.status()));
    }
    let max = pado_core::desktop::DOWNLOAD_MAX;
    if response.content_length().is_some_and(|n| n > max) {
        return Err(i18n::t("work.fetch.too_big").into());
    }
    let mut bytes = Vec::new();
    response.take(max + 1).read_to_end(&mut bytes).map_err(|e| i18n::tr!("work.fetch.cut", e = e))?;
    if bytes.len() as u64 > max {
        return Err(i18n::t("work.fetch.too_big").into());
    }
    Ok(bytes)
}

impl Workspace {
    pub fn new(root: Option<PathBuf>) -> Result<Self, String> {
        let (tx, rx) = mpsc::sync_channel(256);
        let data = crate::cli::data_dir().ok_or(i18n::t("work.no_app_data"))?;
        let host = Arc::new(NativeHost { data, tx });
        // The agent chosen last time, when it is still one Pado knows.
        // The agents the user registered are known before the kept choice is read: one of them
        // may be the choice.
        crate::acp::set_custom(pado_core::registry::load(&*host).custom.into_iter().map(|a| (a.id, a.label, a.command)).collect());
        // Settings older versions kept in state.json move to settings.json before any is read.
        if let Err(error) = crate::theme::migrate(&host.data) {
            eprintln!("[pado-native] settings: {error}");
        }
        // Offline mode is in force before anything below could connect. A test that opens a
        // workspace waits for the tests that set the mode (`pado_core::net::serial`) rather than
        // changing it under one of them.
        {
            #[cfg(test)]
            let _one = pado_core::net::serial();
            pado_core::net::load(&host.data);
        }
        // The last choice of agent, model and effort comes first; without one, the defaults set in
        // the settings or the first-run guide.
        let defaults = settings::AgentDefaults::load(&host.data);
        let known = |kind: &&str| ["codex", "claude"].contains(kind) || crate::acp::program(kind).is_some();
        let agent = pado_core::appstate::load(&*host).get(AGENT_KEY).and_then(|v| v.as_str()).filter(known).or(Some(defaults.agent.as_str()).filter(known)).unwrap_or("codex").to_string();
        let mut models_kept: HashMap<String, String> = defaults.models.clone();
        models_kept.extend(pado_core::appstate::load(&*host).iter().filter_map(|(key, value)| Some((key.strip_prefix(MODEL_KEY)?.to_string(), value.as_str()?.chars().take(100).collect()))));
        models_kept.retain(|kind, _| kind == "claude" || crate::acp::program(kind).is_some());
        let mut efforts_kept: HashMap<String, String> = defaults.efforts.clone();
        efforts_kept.extend(pado_core::appstate::load(&*host).iter().filter_map(|(key, value)| Some((key.strip_prefix(EFFORT_KEY)?.to_string(), value.as_str()?.to_string()))));
        efforts_kept.retain(|kind, effort| kind == "codex" && ["low", "medium", "high"].contains(&effort.as_str()));
        let (limit_settings, limit_uses, limit_hits) = (pado_core::limits::settings(&*host), pado_core::limits::load_uses(&*host), pado_core::limits::load_hits(&*host));
        let time_limit = pado_core::appstate::load(&*host).get(TIME_LIMIT_KEY).and_then(|v| v.as_u64()).filter(|s| TIME_LIMITS.contains(s)).unwrap_or(0);
        let role: String = pado_core::appstate::load(&*host).get(ROLE_KEY).and_then(|v| v.as_str()).filter(|r| pado_core::library::valid_name(r)).unwrap_or("").to_string();
        let shell: String = crate::theme::setting(&host.data, SHELL_KEY).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default().chars().take(20).collect();
        // The providers chosen in settings, for the editor's suggestions and instructed edits.
        {
            let text = |key: &str| crate::theme::setting(&host.data, key).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default().chars().take(2000).collect::<String>();
            crate::ai::set_provider(crate::ai::Provider { fim_url: text(settings::TAB_URL_KEY), edit_url: text(settings::EDIT_URL_KEY), edit_model: text(settings::EDIT_MODEL_KEY) });
        }
        let markets = pado_core::skills::markets(pado_core::appstate::load(&*host).get(MARKETS_KEY));
        let profile_kept: String = pado_core::appstate::load(&*host).get(PROFILE_KEY).and_then(|v| v.as_str()).unwrap_or("").chars().take(100).collect();
        let mut this = Self {
            open: true,
            view: View::Tasks,
            root: None,
            input: None,
            typing: false,
            agent,
            profile: profile_kept,
            profiles_loading: false,
            profiles: vec![],
            writable: false,
            tasks: vec![],
            selected: None,
            busy: HashMap::new(),
            board: board::Board::default(),
            flow: board::Flow::default(),
            chart: Value::Null,
            error: String::new(),
            imports: Default::default(),
            pending: None,
            review: String::new(),
            review_files: vec![],
            folder_files: vec![],
            folder_total: 0,
            revert_armed: None,
            revert_undo: None,
            installed: vec![],
            loading: false,
            host,
            places: places::Workspaces::default(),
            rx,
            state: agent::AgentState::default(),
            index: Arc::new(pado_index::service::Service::start()?),
            runs: HashMap::new(),
            ranging: None,
            returning: None,
            tests: Default::default(),
            together: None,
            checking_together: false,
            storage: None,
            storage_folders: vec![],
            measuring: false,
            cleaned: String::new(),
            mcp: vec![],
            library: vec![],
            naming_skill: false,
            naming_role: false,
            naming_flow: false,
            copy_survey: None,
            surveying: false,
            copy_note: String::new(),
            recording_flow: false,
            flow_input: None,
            flow_secrets: vec![],
            flow_unwatched: false,
            adding_agent: false,
            draft_parts: Vec::new(),
            compare_picks: vec![],
            compare_group: None,
            candidate_files: HashMap::new(),
            candidate_marks: HashMap::new(),
            candidates_stale: false,
            auto_checks: Default::default(),
            agent_log: Default::default(),
            board_looked: std::time::Instant::now(),
            board_written: None,
            reviewing: None,
            retesting: None,
            dispatch: vec![],
            flow_run: None,
            ai_field: None,
            shell,
            agent_models: HashMap::new(),
            agent_model: models_kept,
            models_reading: false,
            settings_tab: 0,
            board_filter: 0,
            agents_tab: 0,
            chart_city: false,
            chart_links: 0,
            chart_dir: None,
            chart_focus: None,
            chart_depth: 1,
            chart_cam: pado_core::chartlayout::Camera::default(),
            chart_zoom: 1.0,
            chart_pan: (0.0, 0.0),
            chart_drag: None,
            chart_moved: 0.0,
            chart_picked: String::new(),
            city: Value::Null,
            city_version: 0,
            node_layout: (0, vec![]),
            picker_more: 0,
            time_limit,
            role,
            limit_settings,
            limit_uses,
            limit_hits,
            limit_seen: vec![],
            limit_reported: HashMap::new(),
            ext_kind: 0,
            drafts: vec![],
            picking: false,
            agent_effort: efforts_kept,
            fetching_skill: false,
            skill_stage: SkillStage::Idle,
            skill_note: String::new(),
            skill_rx: None,
            skill_diff: String::new(),
            skill_compare: None,
            packing: false,
            naming_profile: false,
            searching_skill: false,
            markets,
            adding_market: false,
            searching_mcp: false,
            mcp_search: McpSearch::Idle,
            mcp_rx: None,
            mcp_needs: vec![],
            mcp_updates: McpUpdates::Idle,
            mcp_updates_rx: None,
            pack_picked: vec![],
            copy_new: false,
            copy_ok: false,
            leftovers: vec![],
            leftover_note: String::new(),
            overview: false,
            acp: HashMap::new(),
            gate: Default::default(),
            browser: false,
            browsers: Default::default(),
            login: Default::default(),
            note_project: String::new(),
            notes: vec![],
            note_query: String::new(),
            naming_note: false,
            memory_tool: false,
            desktop: false,
            desktop_fetching: false,
            chosen: vec![],
            snapshots: HashMap::new(),
            cancelled: HashMap::new(),
            permissions: VecDeque::new(),
            chart_version: 0,
            goal_mode: false,
            planning: None,
            plan_problems: vec![],
            plan_stamp: String::new(),
            plan_pending: false,
            share: None,
            share_pending: false,
            share_auto: false,
            share_failed: vec![],
            multibuffer: None,
            files: Default::default(),
            turn_files: Default::default(),
            activity: Default::default(),
            place: None,
            recent_context: true,
            onboarding: None,
            layout_saver: Default::default(),
            layout_last: None,
            terminals_kept: vec![],
            spaces: Default::default(),
            terminals_closing: vec![],
            update: updater::Updater::default(),
        };
        this.recent_context = crate::theme::setting(&this.host.data, tasks::RECENT_CONTEXT_KEY).and_then(|v| v.as_bool()).unwrap_or(true);
        if !crate::theme::setup_done(&this.host.data) {
            this.open_onboarding();
        }
        let registered = pado_core::registry::load(&*this.host);
        crate::acp::set_custom(registered.custom.into_iter().map(|a| (a.id, a.label, a.command)).collect());
        this.mcp = registered.mcp;
        this.reload_library();
        this.login_start();
        // What task browsers and an earlier version's webview fetched for themselves is cleared as the
        // app starts: it comes back when wanted and nothing else is touched
        // (`storage::clear_rebuildable`, `storage::clear_compat_caches`).
        let host = this.host.clone();
        std::thread::spawn(move || {
            let compat = pado_core::storage::clear_compat_caches(&*host).unwrap_or_default();
            if let Ok(mut done) = pado_core::storage::clear_rebuildable(&*host) {
                done.bytes += compat.bytes;
                if done.bytes > 0 {
                    host.emit("native-storage-auto", json!({"bytes": done.bytes, "profiles": done.removed}));
                }
            }
        });
        // A look for a newer Pado, on a thread of its own once the window is up; tests make none.
        if !cfg!(test) {
            this.update.start(&this.host.data);
        }
        if let Some(root) = root {
            this.set_root(root)?;
        }
        Ok(this)
    }
    pub fn set_root(&mut self, root: PathBuf) -> Result<(), String> {
        if !self.busy.is_empty() {
            return Err(i18n::t("work.folder.stop_first").into());
        }
        let root = root.canonicalize().map_err(|e| e.to_string())?;
        #[cfg(windows)]
        let root = {
            let text = root.to_string_lossy();
            PathBuf::from(if let Some(unc) = text.strip_prefix(r"\\?\UNC\") {
                format!(r"\\{unc}")
            } else {
                text.strip_prefix(r"\\?\").unwrap_or(&text).to_string()
            })
        };
        let root_text = root.to_string_lossy().to_string();
        places::trust(&*self.host, &root_text)?;
        places::open(&*self.host, &self.places, root_text.clone())?;
        self.root = Some(root);
        self.planning = None;
        self.plan_problems.clear();
        self.plan_stamp.clear();
        self.tasks.clear();
        self.selected = None;
        self.chart = Value::Null;
        self.loading = true;
        self.chart_version += 1;
        let (host, places) = (self.host.clone(), self.places.clone());
        std::thread::spawn(move || {
            let result = (|| -> Result<Value, String> {
                let tasks = pado_core::taskstore::load(&*host, &root_text)?
                    .into_iter()
                    .filter_map(|t| serde_json::from_str::<Value>(&t).ok())
                    .collect::<Vec<_>>();
                let loaded = board::board_load(&*host, &places, root_text.clone())?;
                // The two with a CLI of their own, then the ones reached over ACP.
                let installed = installed_agents().into_iter().map(|(id, ready)| json!([id, ready])).collect::<Vec<_>>();
                let tests = pado_core::testrun::info(&*host, &root_text);
                let (mut profiles, profiles_error) = match pado_core::profiles::load_checked(&*host) { Ok(list) => (list, None), Err(error) => (vec![], Some(error)) };
                for p in &mut profiles { p.env.iter_mut().for_each(|v| v.value.clear()); }
                // Copies none of the saved tasks owns: the clean ones go, the rest are shown so
                // their work can still be kept. Every saved task counts, not only the ones listed.
                let copies = pado_core::worktree::supported(&root_text);
                let owned: Vec<String> = tasks.iter().filter(|t| t["worktree"]["state"] != "removed").filter_map(|t| t["worktree"]["path"].as_str().map(String::from)).collect();
                let leftovers: Vec<Value> = if copies { pado_core::worktree::leftovers(&*host, &root_text, &owned).unwrap_or_default().into_iter().map(|w| json!([w.path, w.base])).collect() } else { vec![] };
                Ok(
                    json!({"root":root_text,"tasks":tasks,"board":loaded.board,"flow":loaded.flow,"installed":installed,"tests":tests,"profiles":profiles,"profiles_error":profiles_error,"copies":copies,"leftovers":leftovers}),
                )
            })();
            host.emit(
                "workspace-loaded",
                result.unwrap_or_else(|e| json!({"error":e,"root":root_text})),
            );
        });
        Ok(())
    }
    pub fn active(&self) -> Option<&Value> {
        self.selected
            .as_ref()
            .and_then(|id| self.tasks.iter().find(|t| t["id"].as_str() == Some(id)))
    }
    /// The agent of the selected task, which is the one working on it: each candidate of a
    /// comparison has its own. Without a task, the one picked for the next request.
    pub fn selected_agent(&self) -> &str {
        self.active().and_then(|t| t["agent"]["kind"].as_str()).filter(|kind| !kind.is_empty()).unwrap_or(&self.agent)
    }
    pub fn selected_busy(&self) -> bool {
        self.selected
            .as_ref()
            .is_some_and(|id| self.busy.contains_key(id))
    }
    /// Reads the memory notes again. Only the start of each text is kept in the list.
    pub fn reload_notes(&mut self) {
        self.note_project = self.root.as_ref().map(|root| pado_core::testrun::project_key(&root.to_string_lossy())).unwrap_or_default();
        match pado_core::memory::dir(&*self.host) {
            Ok(dir) => {
                self.notes = pado_core::memory::list(&dir).into_iter().map(|mut n| {
                    // Searched whole, shown short.
                    if n.text.len() > 4000 {
                        n.text = n.text.chars().take(4000).collect();
                    }
                    n
                }).collect();
            }
            Err(error) => self.error = error,
        }
    }
    /// The notes to show: all of them, or the ones matching what was searched for, best first.
    pub fn shown_notes(&self) -> Vec<pado_core::memory::Note> {
        let list = if self.note_query.trim().is_empty() { self.notes.clone() } else { pado_core::memory::search(&self.notes, &self.note_query).into_iter().map(|(n, _)| n).collect() };
        list.into_iter().take(200).collect()
    }
    /// Starts a general note of the user's with this title and says where its file is.
    pub fn new_note(&mut self, title: &str) -> Result<PathBuf, String> {
        let dir = pado_core::memory::dir(&*self.host)?;
        let note = pado_core::memory::save(&dir, pado_core::memory::Note { kind: "note".into(), title: title.trim().into(), source: "user".into(), ..Default::default() })?;
        self.reload_notes();
        pado_core::memory::path(&dir, &note.id).ok_or_else(|| i18n::t("work.memory.no_file").into())
    }
    pub fn note_path(&self, id: &str) -> Option<PathBuf> {
        pado_core::memory::path(&pado_core::memory::dir(&*self.host).ok()?, id)
    }
    /// Deletes a note. **Called after the system's own dialog** (`Editor::delete_note_dialog`):
    /// it does not come back.
    pub fn delete_note(&mut self, id: &str) -> Result<(), String> {
        let done = pado_core::memory::delete(&pado_core::memory::dir(&*self.host)?, id);
        self.reload_notes();
        done
    }
    pub fn query_chart(&mut self, goal: String) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.chart_version += 1;
        let version = self.chart_version;
        let (index, host) = (self.index.clone(), self.host.clone());
        std::thread::spawn(move || {
            let result = index
                .with_chart(&root, |c| c.visual(&goal, "", "calls", "both", 2))
                .and_then(|v| v);
            host.emit(
                "native-chart",
                json!({"version":version,"result":result.unwrap_or_else(|e|json!({"error":e}))}),
            );
        });
    }
    /// Asks for the whole map of the folder's files, for the city picture.
    pub fn query_city(&mut self) {
        let Some(root) = self.root.clone() else { return };
        self.city_version += 1;
        let version = self.city_version;
        let (index, host) = (self.index.clone(), self.host.clone());
        std::thread::spawn(move || {
            let result = index.with_chart(&root, |c| c.visual("", "", "structure", "", 0)).and_then(|v| v);
            host.emit("native-city", json!({"version": version, "result": result.unwrap_or_else(|e| json!({"error": e}))}));
        });
    }
    /// A drag of the chart by `dx`, `dy` pixels: it turns the city, or shifts the nodes.
    pub fn chart_turn(&mut self, dx: f32, dy: f32) {
        self.chart_moved += dx.abs() + dy.abs();
        if self.chart_city {
            self.chart_cam = self.chart_cam.dragged(dx, dy);
        } else {
            self.chart_pan = (self.chart_pan.0 + dx, self.chart_pan.1 + dy);
        }
    }
    /// Zooms the chart by a factor.
    pub fn chart_zoom_by(&mut self, by: f32) {
        if self.chart_city {
            self.chart_cam = self.chart_cam.zoomed(by);
        } else {
            self.chart_zoom = (self.chart_zoom * by).clamp(0.4, 5.0);
        }
    }
    /// Back to the first view.
    pub fn chart_reset(&mut self) {
        self.chart_cam = pado_core::chartlayout::Camera::default();
        self.chart_zoom = 1.0;
        self.chart_pan = (0.0, 0.0);
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        self.login_end();
        pado_core::taskbrowser::close_all(&self.browsers);
        for c in self.cancelled.values() {
            c.store(true, Ordering::Relaxed);
        }
        for run in self.busy.values() {
            agent::kill(&self.state, run);
        }
    }
}

/// What an agent's failure line says, in words: its message rather than the JSON around it.
fn error_text(message: &Value) -> String {
    let found = [&message["error"]["message"], &message["error"], &message["message"], &message["result"]].into_iter().find_map(|v| v.as_str().filter(|s| !s.trim().is_empty()).map(String::from));
    // Codex wraps the provider's answer as JSON in a string: its message is what matters.
    let found = found.map(|text| serde_json::from_str::<Value>(&text).ok().and_then(|v| v["message"].as_str().or(v["error"]["message"].as_str()).map(String::from)).unwrap_or(text));
    let text = found.unwrap_or_else(|| if message["error"].is_null() { String::new() } else { message["error"].to_string() });
    text.chars().take(2000).collect()
}

/// How many lines may wait behind a session's current turn.
const MAX_QUEUED: usize = 5;

/// A session as the overview shows it.
pub struct SessionCard {
    /// Its number on the board, to name it by ("@2").
    pub n: usize,
    pub id: String,
    pub title: String,
    pub kind: String,
    /// "running", "waiting" (for a permission), "error" or "idle".
    pub status: String,
    pub profile: String,
    /// It works in a copy of its own.
    pub copy: bool,
    /// The board item it is doing or whose result waits to be looked at.
    pub job: String,
    pub now: String,
    /// Input, output and cached tokens so far, once a turn has reported them.
    pub tokens: Option<(u64, u64, u64)>,
    pub queued: usize,
    pub chosen: bool,
}

/// Adds a turn's token counts to a task's running total. Codex counts cached input inside its
/// input; Claude counts it apart, with what it wrote to the cache.
fn add_usage(task: &mut Value, usage: &Value) {
    let n = |key: &str| usage[key].as_u64().unwrap_or(0);
    let inside = n("cached_input_tokens");
    // The CLIs' names, and the ones ACP agents use.
    let (input, output, cached) = ((n("input_tokens") + n("cache_creation_input_tokens") + n("inputTokens") + n("cachedWriteTokens")).saturating_sub(inside), n("output_tokens") + n("outputTokens") + n("thoughtTokens"), n("cache_read_input_tokens") + n("cachedReadTokens") + inside);
    if input + output + cached == 0 {
        return;
    }
    let had = |key: &str| task["state"]["tokens"][key].as_u64().unwrap_or(0);
    task["state"]["tokens"] = json!({"input": had("input") + input, "output": had("output") + output, "cached": had("cached") + cached});
}

/// "1.2만" (or "12k"), "3,400": short enough for a card.
pub fn count_text(n: u64) -> String {
    if n >= 10_000 && i18n::lang() == i18n::Lang::En {
        return if n >= 100_000 { format!("{}k", n / 1000) } else { format!("{:.1}k", n as f64 / 1000.) };
    }
    if n >= 100_000 {
        format!("{}만", n / 10_000)
    } else if n >= 10_000 {
        format!("{:.1}만", n as f64 / 10_000.)
    } else {
        let digits = n.to_string();
        let mut out = String::new();
        for (i, ch) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i) % 3 == 0 {
                out.push(',');
            }
            out.push(ch);
        }
        out
    }
}

/// Whose request the permission card is showing, and what it would touch.
pub struct Asking {
    pub task: String,
    pub title: String,
    /// The task the user is looking at.
    pub selected: bool,
    /// Where the file it names is: in the open folder, in the task's copy, or neither.
    pub place: Option<(String, bool)>,
    /// Requests waiting behind this one.
    pub behind: usize,
}

/// Where a path an agent names lies: (what to call it, whether that deserves a second look).
fn path_place(path: &Path, root: Option<&Path>, copy: Option<&Path>) -> (String, bool) {
    if copy.is_some_and(|c| places::inside(c, path)) {
        (i18n::t("work.place.copy").into(), false)
    } else if root.is_some_and(|r| places::inside(r, path)) {
        (i18n::t("work.place.folder").into(), copy.is_some())
    } else {
        (i18n::t("work.place.outside").into(), true)
    }
}

fn output_text(message: &Value, kind: &str) -> Vec<String> {
    let mut texts = vec![];
    if kind == "claude" && message["type"] == "assistant" {
        for block in message["message"]["content"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if block["type"] == "text" {
                if let Some(text) = block["text"].as_str() {
                    texts.push(text.chars().take(16000).collect());
                }
            }
        }
    }
    if kind == "codex"
        && message["type"] == "item.completed"
        && message["item"]["type"] == "agent_message"
    {
        if let Some(text) = message["item"]["text"].as_str() {
            texts.push(text.chars().take(16000).collect());
        }
    }
    texts
}

/// Exercises the native backend without driving a GUI or marking GUI checks as passed.
pub fn verify(root: PathBuf, with_agent: bool) -> Result<Value, String> {
    let mut w = Workspace::new(Some(root))?;
    let start = std::time::Instant::now();
    while w.loading && start.elapsed() < std::time::Duration::from_secs(10) {
        w.poll();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    if w.loading || !w.error.is_empty() {
        return Err(i18n::tr!("work.verify.workspace_failed", error = w.error));
    }
    let tasks = w.tasks.len();
    let items = w.board.items.len();
    w.query_chart("total".into());
    while w.chart.is_null() && start.elapsed() < std::time::Duration::from_secs(20) {
        w.poll();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    if w.chart["error"].is_string() || w.chart.is_null() {
        return Err(i18n::tr!("work.verify.chart_failed", chart = w.chart));
    }
    if with_agent {
        w.send(i18n::t("work.verify.prompt").into())?;
        let run = std::time::Instant::now();
        while !w.busy.is_empty() && run.elapsed() < std::time::Duration::from_secs(120) {
            w.poll();
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        if !w.busy.is_empty() {
            w.stop();
            return Err(i18n::t("work.verify.timeout").into());
        }
        let task = w.active().ok_or(i18n::t("work.verify.no_task"))?;
        if task["state"]["status"] == "error" {
            return Err(task["state"]["items"].to_string());
        }
        let reply = task["state"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .rev()
            .find(|i| i["kind"] == "text")
            .and_then(|i| i["text"].as_str())
            .ok_or(i18n::t("work.verify.no_answer"))?;
        return Ok(
            json!({"stored_tasks_loaded":tasks,"board_items_loaded":items,"graph_nodes":w.chart["nodes"].as_array().map(Vec::len),"agent_reply":reply,"processes_left":pado_core::proc::still_running(),"gui_verified":false}),
        );
    }
    Ok(
        json!({"stored_tasks_loaded":tasks,"board_items_loaded":items,"graph_nodes":w.chart["nodes"].as_array().map(Vec::len),"gui_verified":false}),
    )
}

/// What was typed to add an MCP server: "이름 = 명령", or "이름 = https://…" for a remote one.
/// After it, parts set apart by " || " give it variables (headers, for a remote one):
/// "KEY=value", or "secret KEY=value" for one kept in Credential Manager instead of the list.
pub fn parse_mcp(line: &str) -> Result<pado_core::registry::NewMcp, String> {
    let shape = i18n::t("work.mcp.shape");
    let mut parts = line.split(" || ");
    let (name, what) = parts.next().and_then(|first| first.split_once('=')).map(|(n, w)| (n.trim(), w.trim())).filter(|(n, w)| !n.is_empty() && !w.is_empty()).ok_or(shape)?;
    let remote = what.starts_with("http://") || what.starts_with("https://");
    let (mut named, mut secrets) = (std::collections::BTreeMap::new(), vec![]);
    for part in parts.map(str::trim).filter(|p| !p.is_empty()) {
        let (secret, pair) = match part.strip_prefix("secret ") {
            Some(rest) => (true, rest.trim()),
            None => (false, part),
        };
        let (key, value) = pair.split_once('=').map(|(k, v)| (k.trim(), v.trim())).filter(|(k, v)| !k.is_empty() && !v.is_empty()).ok_or(i18n::t("work.mcp.var_shape"))?;
        if named.insert(key.to_string(), value.to_string()).is_some() {
            return Err(i18n::tr!("work.mcp.twice", key = key));
        }
        if secret {
            secrets.push(key.to_string());
        }
    }
    let (env, headers) = if remote { (Default::default(), named) } else { (named, Default::default()) };
    Ok(pado_core::registry::NewMcp { name: name.into(), command: if remote { String::new() } else { what.into() }, url: if remote { what.into() } else { String::new() }, env, headers, secrets, ..Default::default() })
}

#[cfg(test)]
mod asking_tests {
    use super::*;

    #[test]
    fn counts_a_turns_tokens_the_way_each_agent_reports_them() {
        let mut task = json!({"state": {}});
        // Claude: cached input apart from input, with what it wrote to the cache.
        add_usage(&mut task, &json!({"input_tokens": 100, "cache_creation_input_tokens": 20, "cache_read_input_tokens": 900, "output_tokens": 50}));
        assert_eq!(task["state"]["tokens"], json!({"input": 120, "output": 50, "cached": 900}));
        // Codex: cached input inside input. Added to what was there.
        add_usage(&mut task, &json!({"input_tokens": 1000, "cached_input_tokens": 800, "output_tokens": 30}));
        assert_eq!(task["state"]["tokens"], json!({"input": 320, "output": 80, "cached": 1700}));
        // A line without counts changes nothing.
        add_usage(&mut task, &Value::Null);
        assert_eq!(task["state"]["tokens"]["input"], 320);
        assert_eq!((count_text(999).as_str(), count_text(3400).as_str(), count_text(12_345).as_str(), count_text(1_234_567).as_str()), ("999", "3,400", "1.2만", "123만"));
    }

    #[test]
    fn says_a_failure_in_words_and_where_a_path_lies() {
        // Codex: the provider's answer as JSON inside a string, then the same thing bare.
        assert_eq!(error_text(&json!({"type": "error", "message": "{\"message\":\"한도에 닿았어요\"}"})), "한도에 닿았어요");
        assert_eq!(error_text(&json!({"type": "turn.failed", "error": {"message": "한도에 닿았어요"}})), "한도에 닿았어요");
        assert_eq!(error_text(&json!({"type": "result", "is_error": true, "result": "로그인이 필요해요"})), "로그인이 필요해요");
        assert_eq!(error_text(&json!({"type": "error"})), "");
        assert_eq!(error_text(&json!({"type": "error", "error": {"code": 7}})), "{\"code\":7}");
        let base = std::env::temp_dir().join(format!("pado-asking-{}", std::process::id()));
        let (root, copy) = (base.join("project"), base.join("copies").join("t-1"));
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(copy.join("src")).unwrap();
        // In the task's own copy: as expected. In the open folder while the task has a copy, or
        // outside both: worth a second look.
        assert_eq!(path_place(&copy.join("src").join("a.ts"), Some(&root), Some(&copy)), ("이 작업의 복사본 안".to_string(), false));
        assert_eq!(path_place(&root.join("src").join("a.ts"), Some(&root), Some(&copy)), ("열린 폴더 안".to_string(), true));
        assert_eq!(path_place(&root.join("src").join("a.ts"), Some(&root), None), ("열린 폴더 안".to_string(), false));
        assert_eq!(path_place(&base.join("elsewhere.txt"), Some(&root), Some(&copy)), ("열린 폴더 밖".to_string(), true));
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod mcp_tests {
    #[test]
    fn reads_a_typed_server() {
        let m = super::parse_mcp(" docs = npx -y @acme/docs --mode=fast ").unwrap();
        assert_eq!((m.name.as_str(), m.command.as_str(), m.url.as_str()), ("docs", "npx -y @acme/docs --mode=fast", ""));
        let m = super::parse_mcp("far=https://mcp.example.com/mcp").unwrap();
        assert_eq!((m.name.as_str(), m.command.as_str(), m.url.as_str()), ("far", "", "https://mcp.example.com/mcp"));
        assert!(super::parse_mcp("npx -y x").is_err() && super::parse_mcp(" = x").is_err() && super::parse_mcp("x = ").is_err());
        // Variables after it; a secret one is named apart, so it is kept out of the list.
        let m = super::parse_mcp("gh = npx -y gh-mcp || LOG=warn || secret GITHUB_TOKEN=abc=def").unwrap();
        assert_eq!((m.command.as_str(), m.env["LOG"].as_str(), m.env["GITHUB_TOKEN"].as_str(), m.secrets.as_slice()), ("npx -y gh-mcp", "warn", "abc=def", &["GITHUB_TOKEN".to_string()][..]));
        // For a remote server they are headers.
        let m = super::parse_mcp("far = https://mcp.example.com || secret Authorization=Bearer x").unwrap();
        assert!(m.env.is_empty() && m.headers["Authorization"] == "Bearer x" && m.secrets == ["Authorization"]);
        assert!(super::parse_mcp("a = b || LOG").is_err() && super::parse_mcp("a = b || X=1 || X=2").is_err());
        // What the confirmation shows names the secret and never its value.
        let (_, _, lines) = pado_core::registry::check_new(vec![], vec![super::parse_mcp("gh = npx gh || LOG=warn || secret TOKEN=hunter2").unwrap()]).unwrap();
        assert!(lines[0].contains("TOKEN") && lines[0].contains("자격 증명 관리자") && !lines[0].contains("hunter2") && !lines[0].contains("warn"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_compared_candidate_is_told_working_under_its_own_agent() {
        let mut w = Workspace::new(None).unwrap();
        w.agent = "codex".into();
        assert_eq!(w.selected_agent(), "codex");
        w.tasks = vec![
            json!({"id": "t1", "agent": {"kind": "codex"}, "compare": {"group": "g"}}),
            json!({"id": "t2", "agent": {"kind": "claude"}, "compare": {"group": "g"}}),
        ];
        w.selected = Some("t2".into());
        assert_eq!(w.selected_agent(), "claude");
        w.selected = Some("t1".into());
        assert_eq!(w.selected_agent(), "codex");
    }
    #[test]
    fn unsupported_profiles_never_silently_lose_their_place_agent_or_options() {
        let p = pado_core::profiles::Profile { agent: "codex".into(), place: "folder".into(), mode: "plan-only".into(), ..Default::default() };
        assert!(native_profile(&p).is_ok());
        assert!(native_profile(&pado_core::profiles::Profile { place: "copy".into(), ..p.clone() }).is_ok());
        assert!(native_profile(&pado_core::profiles::Profile { agent: "acp".into(), ..p.clone() }).is_err());
        // An agent reached over ACP runs, told only whether it may change files; it takes no options.
        let agy = pado_core::profiles::Profile { agent: "antigravity".into(), ..p.clone() };
        assert!(native_profile(&agy).is_ok());
        assert_eq!((profile_mode("antigravity", "plan-only").unwrap(), profile_mode("antigravity", "plan").unwrap(), profile_mode("codex", "plan-only").unwrap(), profile_mode("claude", "quick").unwrap()), ("read-only".into(), "workspace-write".into(), "read-only".into(), "acceptEdits".into()));
        assert!(profile_mode("antigravity", "other").is_err());
        let typed = parse_profile("검토자 = codex || model=gpt-x || effort=high || LOG=warn || secret API_KEY=abc").unwrap();
        assert_eq!((typed.name.as_str(), typed.agent.as_str(), typed.mode.as_str(), typed.place.as_str()), ("검토자", "codex", "plan-only", "folder"));
        assert_eq!(typed.options.get("model").map(String::as_str), Some("gpt-x"));
        assert_eq!(typed.env.iter().map(|v| (v.name.as_str(), v.secret)).collect::<Vec<_>>(), [("LOG", false), ("API_KEY", true)]);
        assert!(parse_profile("a = antigravity").is_ok());
        assert_eq!(parse_profile("a = antigravity || model=gemini-x").unwrap().options.get("model").map(String::as_str), Some("gemini-x"));
        for bad in ["이름만", "a = other", "a = antigravity || effort=high", "a = claude || effort=high", "a = codex || nothing"] {
            assert!(parse_profile(bad).is_err(), "{bad}");
        }
        let mut options = std::collections::BTreeMap::new();
        options.insert("unknown".into(), "value".into());
        assert!(native_profile(&pado_core::profiles::Profile { options, ..p }).is_err());
    }
    #[test]
    fn a_plan_stops_work_on_declarations_still_owned_by_a_running_or_waiting_item() {
        use pado_board::{Board, Item, Status, plan::{check, Facts, Uses}};
        let mut board = Board { items: vec![
            Item { id: "store".into(), title: "store".into(), files: vec!["src/store.ts".into()], status: Status::Doing, ..Default::default() },
            Item { id: "ui".into(), title: "ui".into(), files: vec!["src/ui.ts".into()], ..Default::default() },
        ], ..Default::default() };
        let facts = Facts { uses: vec![Uses { from: "ui".into(), on: "store".into(), names: vec!["load".into()], files: vec!["src/store.ts".into()] }], ..Default::default() };
        assert!(plan_stop(&check(&board, &facts), "ui").unwrap().contains("load"));
        board.items[0].status = Status::Review;
        assert!(plan_stop(&check(&board, &facts), "ui").is_some());
        board.items[0].status = Status::Todo;
        assert!(plan_stop(&check(&board, &facts), "ui").is_none());
        board.items[0].status = Status::Done;
        assert!(plan_stop(&check(&board, &facts), "ui").is_none());
    }
    #[test]
    fn plans_keep_dependencies_require_decisions_and_fail_without_partial_items() {
        let answer = r#"[{"title":"store","files":["src/store.ts"]},{"title":"ui","after":[1],"files":["src/ui.ts"]}]"#;
        let items = super::planned_items(answer, 198, 7).unwrap();
        assert_eq!(items[1].after, [items[0].id.clone()]);
        assert!(items.iter().all(|i| i.decision && i.status == "todo"));
        assert!(super::planned_items(answer, 199, 7).is_err());
        assert!(super::planned_items(r#"[{"title":"x","after":[1]}]"#, 0, 7).is_err());
        assert!(super::planned_items(r#"[{"title":"x","files":["../outside"]}]"#, 0, 7).is_err());
        assert!(super::planned_items(&"x".repeat(128 * 1024 + 1), 0, 7).is_err());
    }
    #[test]
    fn saved_task_items_are_compatible_and_bounded() {
        let mut t = json!({"state":{"items":[]}});
        for i in 0..250 {
            append(&mut t, text_item(&i.to_string(), "text"));
        }
        assert_eq!(t["state"]["items"].as_array().unwrap().len(), 200);
        assert_eq!(t["state"]["items"][0]["text"], "50");
    }
    #[test]
    fn a_finished_turn_is_judged_by_the_boards_rules_and_never_closes_itself() {
        use pado_board::{Board, Flow, Item, Stage, Status};
        let item = |files: &[&str]| Item { id: "a".into(), title: "저장 고치기".into(), manual: "직접 확인".into(), session: "s1".into(), status: Status::Doing, files: files.iter().map(|f| f.to_string()).collect(), ..Default::default() };
        let board = |item: &Item| Board { items: vec![item.clone()], ..Default::default() };
        let flow = Flow::default();
        let files = vec!["src/store.ts".to_string(), "src/reset.ts".to_string()];
        // Said it is done, stayed in its range: waits for the look its item asked for.
        let it = item(&["src"]);
        let settle = |item: &Item, board: &Board, flow: &Flow, answer: &str, files: &[String], untested: &[String], now: u64| super::settle(item, board, flow, answer, &pado_board::rules::Tests::None, None, None, files, untested, now).0;
        let done = settle(&it, &board(&it), &flow, "고쳤어요.\n결과: load가 빈 목록을 돌려주던 것을 고침", &files, &[], 7);
        assert_eq!((done.status, done.stopped, done.waiting), (Status::Review, Some(Stage::Manual), 7));
        assert!(done.result.contains("고침") && done.reason.contains("직접 확인") && done.changed == files);
        // The checks this window can't run are not shown as run.
        assert!(done.ran.is_empty());
        let report = pado_board::review::report(&done, &flow, false);
        assert!(report.look.iter().any(|(_, text)| text.contains("돌지 않은 검사")));
        // Went outside its range: the report names the file.
        let it = item(&["src/store.ts"]);
        let out = settle(&it, &board(&it), &flow, "결과: 고침", &files, &["src/reset.ts".into()], 7);
        assert!(pado_board::review::report(&out, &flow, false).look.iter().any(|(_, text)| text.contains("범위 밖") && text.contains("src/reset.ts")));
        assert!(out.signals.iter().any(|s| s.contains("테스트를 찾지 못했어요") && s.contains("src/reset.ts")));
        // Stopped without its closing line: a person reads what it said.
        let it = item(&[]);
        let quiet = settle(&it, &board(&it), &flow, "어느 쪽으로 할까요?", &files, &[], 7);
        assert_eq!((quiet.status, quiet.stopped), (Status::Review, Some(Stage::Result)));
        assert!(quiet.reason.contains("결과:") && quiet.result.contains("어느 쪽"));
        // Said it is blocked.
        let stuck = settle(&it, &board(&it), &flow, "막힘: 권한이 없어요", &[], &[], 7);
        assert_eq!(stuck.status, Status::Blocked);
        assert!(stuck.reason.contains("권한"));
        // An item nobody asked to look at would close by the rules; here it still waits, and says why.
        let it = Item { manual: String::new(), ..item(&[]) };
        let free = settle(&it, &board(&it), &flow, "결과: 고침", &files, &[], 7);
        assert_eq!(free.status, Status::Review);
        assert!(free.reason.contains("위험 신호 검사를 하지 못했어요"));
        // With the look taken and nothing found, that same item is done, and says what ran.
        let (closed, _) = super::settle(&it, &board(&it), &flow, "결과: 고침", &pado_board::rules::Tests::None, Some(&[]), None, &files, &[], 7);
        assert_eq!((closed.status, closed.waiting, closed.ran.clone()), (Status::Done, 0, vec![Stage::Danger]));
        // A secret in the changed text holds it for a person, whatever else passed.
        let secret = [pado_board::scoring::Finding { level: pado_board::scoring::Level::Danger, rule: "secret".into(), text: "비밀값처럼 보이는 글이 코드에 들어갔어요: config.ts:2 (API 키)".into() }, pado_board::scoring::Finding { level: pado_board::scoring::Level::Warn, rule: "ci".into(), text: "CI 설정이 바뀌었어요: ci.yml".into() }];
        let (held, _) = super::settle(&it, &board(&it), &flow, "결과: 고침", &pado_board::rules::Tests::None, Some(&secret), None, &files, &[], 7);
        assert_eq!((held.status, held.stopped), (Status::Review, Some(Stage::Danger)));
        assert!(held.reason.contains("위험 신호") && held.signals[0].starts_with("위험:") && held.signals[1].starts_with("주의: CI"));
        // Another agent read the diff. What it insists on holds the item; the rest is read on the card.
        let said = pado_board::check::review_findings("claude", "[필수] store.ts:4 — 빈 목록이면 터져요\n[권장] store.ts:9 — 이름");
        let (reviewed, _) = super::settle(&it, &board(&it), &flow, "결과: 고침", &pado_board::rules::Tests::None, Some(&[]), Some(Ok(&said)), &files, &[], 7);
        assert_eq!((reviewed.status, reviewed.stopped), (Status::Review, Some(Stage::Review)));
        assert!(reviewed.ran.contains(&Stage::Review) && reviewed.reason.contains("빈 목록이면 터져요") && reviewed.signals.iter().any(|s| s.contains("이름")));
        // It found nothing: counted as a check that ran, and the item goes on.
        let clean = pado_board::check::review_findings("claude", "[없음]");
        let (passed, _) = super::settle(&it, &board(&it), &flow, "결과: 고침", &pado_board::rules::Tests::None, Some(&[]), Some(Ok(&clean)), &files, &[], 7);
        assert!(passed.status == Status::Done && passed.ran == [Stage::Danger, Stage::Review]);
        // It was asked and didn't answer: that is not a pass.
        let (unread, _) = super::settle(&it, &board(&it), &flow, "결과: 고침", &pado_board::rules::Tests::None, Some(&[]), Some(Err("시간 초과")), &files, &[], 7);
        assert!(unread.status == Status::Review && unread.reason.contains("검토를 하지 못했어요 (시간 초과)") && !unread.ran.contains(&Stage::Review));
        // Both crates read the item the same way.
        let core: pado_core::board::Item = recast(&done).unwrap();
        assert_eq!((core.status.as_str(), core.stopped.as_str(), core.changed.len()), ("review", "manual", 2));
    }
    #[test]
    fn tests_that_fail_send_the_work_back_and_tests_that_pass_are_counted() {
        use pado_board::{Board, Flow, Item, Stage, Status, rules::Tests};
        let it = Item { id: "a".into(), title: "저장 고치기".into(), tests: true, manual: "직접 확인".into(), session: "s1".into(), status: Status::Doing, ..Default::default() };
        let board = Board { items: vec![it.clone()], ..Default::default() };
        let flow = Flow::default();
        let files = vec!["src/store.ts".to_string()];
        // Passed: counted as a check that ran, and the item goes on to the look it asked for.
        let (passed, back) = settle(&it, &board, &flow, "결과: 고침", &Tests::Pass { command: "npm test".into(), seconds: 3 }, Some(&[]), None, &files, &[], 7);
        assert!(back.is_none() && passed.status == Status::Review && passed.ran == [Stage::Tests, Stage::Danger] && passed.checked.contains("테스트 통과 (npm test, 3초)"));
        // Failed: back to the worker with the end of the output; the item stays with it.
        let (failed, back) = settle(&it, &board, &flow, "결과: 고침", &Tests::Fail { command: "npm test".into(), output: "expected 3 got 4".into() }, Some(&[]), None, &files, &[], 7);
        assert_eq!((failed.status, failed.bounces, failed.stopped), (Status::Doing, 1, Some(Stage::Tests)));
        let text = back.unwrap();
        assert!(text.contains("expected 3 got 4") && text.contains(&pado_board::rules::tag("a")) && failed.reason.contains("1/2") && !failed.ran.contains(&Stage::Tests));
        // Sent back as often as the flow allows and still failing: a person looks.
        let tired = Item { bounces: flow.bounce_limit, ..it.clone() };
        let (stuck, back) = settle(&tired, &board, &flow, "결과: 고침", &Tests::Fail { command: "npm test".into(), output: "x".into() }, Some(&[]), None, &files, &[], 7);
        assert!(back.is_none() && stuck.status == Status::Blocked && stuck.reason.contains("통과하지 못했어요"));
        // No command was confirmed: the item says nobody checked, and waits.
        let (none, back) = settle(&it, &board, &flow, "결과: 고침", &Tests::None, Some(&[]), None, &files, &[], 7);
        assert!(back.is_none() && none.status == Status::Review && none.stopped == Some(Stage::Tests) && none.reason.contains("테스트 명령이 없어서") && !none.ran.contains(&Stage::Tests));
        // An item that didn't ask for tests is not held to them even if some ran.
        let plain = Item { tests: false, ..it.clone() };
        let (plain, _) = settle(&plain, &board, &flow, "결과: 고침", &Tests::Fail { command: "npm test".into(), output: "x".into() }, Some(&[]), None, &files, &[], 7);
        assert!(plain.status == Status::Review && plain.stopped == Some(Stage::Manual) && !plain.ran.contains(&Stage::Tests));
    }
    #[test]
    fn a_look_the_user_took_is_recorded_with_what_the_report_flagged() {
        use pado_board::{Flow, Item, Stage, Status};
        let waiting = Item { id: "a".into(), status: Status::Review, manual: "직접 확인".into(), waiting: 10_000, updated: 5_000, bounces: 1, changed: vec!["src/a.ts".into()], signals: vec!["주의: CI 설정이 바뀌었어요".into()], ran: vec![Stage::Danger], stopped: Some(Stage::Manual), ..Default::default() };
        let record = review_record(&waiting, &Flow::default(), false, true, 70_000);
        // A minute of waiting, sent back once by Pado, flagged for a signal and for having been sent back.
        assert_eq!((record.at, record.waited, record.bounces, record.sent_back), (70_000, 60, 1, true));
        assert_eq!(record.flags, ["signal", "bounced"]);
        // A clean item flags nothing; one that never noted when it began waiting counts from its last change.
        let clean = Item { waiting: 0, bounces: 0, signals: vec![], ..waiting.clone() };
        let record = review_record(&clean, &Flow::default(), false, false, 65_000);
        assert!(record.flags.is_empty() && record.waited == 60 && !record.sent_back);
        // The board's own type reads it back as the rules' type, for the week's numbers.
        let read: pado_board::Review = recast(&review_record(&waiting, &Flow::default(), false, true, 70_000)).unwrap();
        let tally = pado_board::review::tally(&[read], &[69_000], 0);
        assert_eq!((tally.reviews, tally.sent_back, tally.flagged, tally.flagged_sent_back, tally.wait_median, tally.holds), (1, 1, 1, 1, 60, 1));
    }
    #[test]
    fn a_turn_check_reads_as_lines_with_its_worst_level() {
        let clean = json!({"kind": "check", "files": 1, "names": ["src/a.ts"], "findings": []});
        let (worst, lines) = check_lines(&clean);
        assert_eq!((worst, lines[0].as_str(), lines.len()), ("ok", "차례 검사 · 바뀐 파일 1개: src/a.ts", 3));
        let risky = json!({"files": 7, "names": ["a", "b"], "findings": [{"level": "warn", "rule": "new-package", "text": "새 패키지"}, {"level": "info", "rule": "x", "text": "참고"}, {"level": "danger", "rule": "secret", "text": "키"}], "test": {"state": "done", "command": "npm test", "success": true, "seconds": 65, "timedOut": false}});
        let (worst, lines) = check_lines(&risky);
        assert_eq!(worst, "danger");
        assert_eq!(lines, ["차례 검사 · 바뀐 파일 7개: a, b …", "주의: 새 패키지", "위험: 키", "테스트 통과 (npm test, 1분 5초)"]);
        let failed = json!({"files": 1, "findings": [], "test": {"state": "done", "command": "npm test", "success": false, "output": "a\n\nFAIL x\n1 failed\n", "timedOut": false}});
        let (worst, lines) = check_lines(&failed);
        assert_eq!((worst, lines[2].as_str(), lines.last().map(String::as_str)), ("danger", "테스트 실패 (npm test)", Some("  1 failed")));
        assert_eq!(tail("abcdef", 3), "def");
        // A cross review's findings and state are part of the card.
        let reviewed = json!({"files": 1, "findings": [{"level": "danger", "rule": "review-codex", "text": "Codex: 빈 목록이면 터져요"}, {"level": "info", "rule": "review-codex", "text": "Codex: 이름"}], "review": {"state": "done", "reviewer": "codex"}});
        let (worst, lines) = check_lines(&reviewed);
        assert_eq!((worst, lines[1].as_str(), lines[2].as_str()), ("danger", "위험: Codex: 빈 목록이면 터져요", "참고: Codex: 이름"));
        let clean = json!({"files": 1, "findings": [{"level": "ok", "rule": "review-claude", "text": "Claude Code 검토: 문제를 찾지 못했어요"}], "review": {"state": "done", "reviewer": "claude"}});
        assert_eq!(check_lines(&clean).1[1], "Claude Code 검토: 문제를 찾지 못했어요");
        let asking = json!({"files": 1, "findings": [], "review": {"state": "running", "reviewer": "codex"}});
        assert!(check_lines(&asking).1.contains(&"Codex가 변경을 읽는 중이에요…".to_string()));
        // The check's own arrival, after the tests ran, is not part of the turn's time.
        let item = |kind: &str, ms: u64| json!({"kind": kind, "id": format!("n-{ms}"), "text": ""});
        assert_eq!(turn_seconds(&json!({"state": {"items": [item("user", 0), item("text", 4_000), item("check", 90_000)]}})), 4);
    }

    #[test]
    fn a_conversation_is_rows_with_tool_uses_folded() {
        let item = |kind: &str, text: &str| json!({"kind": kind, "id": "n-1", "text": text});
        let mut items = vec![item("user", "고쳐 줘"), item("notice", "· File a.ts")];
        items.extend((0..6).map(|i| item("notice", &format!("· Run step {i}"))));
        items.extend([item("text", "다 했어요"), item("notice", "멈췄어요."), item("notice", "· File b.ts"), json!({"kind": "check", "id": "n-2", "files": 1, "findings": [{"level": "warn", "rule": "ci", "text": "CI"}]})]);
        let rows = talk_rows(&items);
        let kinds: Vec<u8> = rows.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(kinds, [TALK_USER, TALK_TOOLS_ROW, TALK_AGENT, TALK_AGENT, TALK_TOOLS_ROW, TALK_CHECK + 1]);
        // Seven tool uses: their count and the last three. A notice that isn't a tool use stays a row.
        assert_eq!(rows[1].1, "도구 사용 7번 · 마지막 3개\n· Run step 3\n· Run step 4\n· Run step 5");
        assert_eq!((rows[3].1.as_str(), rows[4].1.as_str()), ("멈췄어요.", "· File b.ts"));
        // Only the end of a long conversation is read.
        let long: Vec<Value> = (0..TALK_ITEMS + 30).map(|i| item("text", &i.to_string())).collect();
        let rows = talk_rows(&long);
        assert_eq!((rows.len(), rows[0].1.as_str()), (TALK_ITEMS, "30"));
        assert!(talk_rows(&[]).is_empty());
    }

    #[test]
    fn a_tasks_time_is_its_turns_added_up() {
        let item = |kind: &str, ms: u64| json!({"kind": kind, "id": format!("n-{ms}"), "text": ""});
        // Two turns: 12 s and 3 s. The wait between them, and a request never answered, don't count.
        let task = json!({"state": {"items": [item("user", 1_000), item("text", 5_000), item("notice", 13_000), item("user", 100_000), item("text", 103_900), item("user", 200_000)]}});
        assert_eq!(turn_seconds(&task), 15);
        // Time a question waited for the user's answer is not the agent's.
        let asked = json!({"state": {"waitedMs": 9_000, "items": [item("user", 1_000), item("text", 21_000)]}});
        assert_eq!(turn_seconds(&asked), 11);
        assert_eq!(turn_seconds(&json!({"state": {"waitedMs": 99_000, "items": [item("user", 1_000), item("text", 21_000)]}})), 0);
        assert_eq!(turn_seconds(&json!({"state": {"items": []}})), 0);
        assert_eq!(turn_seconds(&json!({"state": {"items": [{"kind": "text", "id": "odd"}]}})), 0);
    }

    #[test]
    fn secret_values_on_a_typed_line_are_shown_as_dots() {
        assert_eq!(veiled("docs = npx -y x || LOG=warn || secret API_KEY=sk-12 3", &[]), "docs = npx -y x || LOG=warn || secret API_KEY=••••• •");
        let names = ["password".to_string(), "비밀번호".to_string()];
        assert_eq!(veiled("url=https://a.test/?q=1 || password=hunter2 || 비밀번호 = 한글", &names), "url=https://a.test/?q=1 || password=••••••• || 비밀번호 = ••");
        // The same length either way, so the caret and what is being typed stay in place.
        assert_eq!(veiled("password=ab || x", &names).chars().count(), "password=ab || x".chars().count());
        assert_eq!(veiled("secret", &names), "secret");
        assert_eq!(veiled("", &names), "");
    }

    #[test]
    fn a_range_is_paths_inside_the_folder_and_nothing_else() {
        assert_eq!(parse_range(" src/store.ts, .\\src\\ui\\ ,\n docs/ , SRC/store.ts").unwrap(), ["src/store.ts", "src/ui", "docs"]);
        assert_eq!(parse_range("  ").unwrap(), Vec::<String>::new());
        for bad in ["../other", "src/../../x", "/etc/passwd", "C:\\Windows", "a, b/../.."] {
            assert!(parse_range(bad).is_err(), "{bad}");
        }
        assert!(parse_range(&(0..21).map(|i| format!("f{i}")).collect::<Vec<_>>().join(",")).is_err());
    }
    #[test]
    fn protocol_text_does_not_execute_tool_requests() {
        let m = json!({"type":"control_request","request":{"tool_name":"Bash","input":{"command":"danger"}}});
        assert!(output_text(&m, "claude").is_empty());
        let m = json!({"type":"item.completed","item":{"type":"agent_message","text":"안녕"}});
        assert_eq!(output_text(&m, "codex"), ["안녕"]);
    }
}

#[cfg(test)]
mod desktop_fetch_tests {
    use std::io::{Read, Write};

    /// A one-request server on 127.0.0.1 that answers with `reply`; returns its address.
    fn serve(reply: Vec<u8>) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf);
                let _ = s.write_all(&reply);
            }
        });
        format!("http://127.0.0.1:{port}/cua.zip")
    }

    #[test]
    fn the_desktop_tool_is_fetched_within_its_limit() {
        // What is served comes back as it was.
        let ok = serve(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello".to_vec());
        assert_eq!(super::fetch_release(&ok).unwrap(), b"hello");
        // Larger than the limit: not read at all.
        let big = serve(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", pado_core::desktop::DOWNLOAD_MAX + 1).into_bytes());
        assert!(super::fetch_release(&big).unwrap_err().contains("너무"));
        // Not there: an error, nothing kept.
        let missing = serve(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec());
        assert!(super::fetch_release(&missing).is_err());
        // A redirect away from GitHub's download hosts is not followed.
        let away = serve(b"HTTP/1.1 302 Found\r\nLocation: https://example.com/x.zip\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec());
        assert!(super::fetch_release(&away).is_err());
    }
}

#[cfg(test)]
mod shared_folder_tests {
    use super::*;

    /// Two tasks change different files of one folder at once: each turn's check names only the
    /// files its own agent wrote, and a change nobody named is set apart as maybe another's.
    #[test]
    fn two_tasks_in_one_folder_do_not_mix_in_each_others_turn_check() {
        let base = std::env::temp_dir().join(format!("pado-w11-shared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (folder, data) = (base.join("repo"), base.join("data"));
        std::fs::create_dir_all(folder.join("src")).unwrap();
        std::fs::write(folder.join("README.md"), "# 시험\n").unwrap();
        std::fs::write(folder.join("src/calc.py"), "def add(a, b):\n    return a + b\n").unwrap();
        let host = pado_core::DirHost(data);
        let index = pado_index::service::Service::start().unwrap();
        let place = folder.to_string_lossy().to_string();
        // Both turns start on the same folder.
        let (tree_a, tree_b) = (pado_core::checkpoint::take(&host, &place).unwrap(), pado_core::checkpoint::take(&host, &place).unwrap());
        let mut turns = pado_core::turnfiles::SharedTurns::default();
        turns.start("a-1", "a");
        turns.start("b-1", "b");
        // a (Claude) writes the README, b (Codex) the code; a build step leaves a file nobody named.
        std::fs::write(folder.join("README.md"), "# 시험\n\n사용법\n").unwrap();
        std::fs::write(folder.join("src/calc.py"), "def add(a, b):\n    return a + b\n\ndef mul(a, b):\n    return a * b\n").unwrap();
        std::fs::write(folder.join("out.txt"), "built\n").unwrap();
        let claude = json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "name": "Edit", "input": {"file_path": folder.join("README.md").to_string_lossy()}}]}});
        let codex = json!({"type": "item.completed", "item": {"type": "file_change", "changes": [{"path": folder.join("src").join("calc.py").to_string_lossy(), "kind": "update"}], "status": "completed"}});
        for (run, line) in [("a-1", &claude), ("b-1", &codex)] {
            let named: Vec<String> = tasks::wrote_paths(line).iter().filter_map(|p| tasks::in_folder(&folder, p)).collect();
            turns.wrote(run, &named);
        }
        let b = turns.end("b-1");
        let check_b = turn_check(&host, &index, &folder, &place, &tree_b, b.as_ref()).unwrap();
        assert_eq!((check_b["files"].as_u64(), check_b["names"].clone()), (Some(1), json!(["src/calc.py"])));
        assert_eq!((check_b["unsure"].as_u64(), check_b["unsureNames"].clone()), (Some(1), json!(["out.txt"])));
        let a = turns.end("a-1");
        let check_a = turn_check(&host, &index, &folder, &place, &tree_a, a.as_ref()).unwrap();
        assert_eq!(check_a["names"], json!(["README.md"]));
        let lines = check_lines(&check_a).1;
        assert_eq!(lines[0], "차례 검사 · 바뀐 파일 1개: README.md");
        assert!(lines.iter().any(|l| l == "다른 작업일 수 있음 · 어느 에이전트도 썼다고 하지 않은 파일 1개: out.txt"), "{lines:?}");
        // Alone in the folder, the same change is all the turn's own.
        let alone = turn_check(&host, &index, &folder, &place, &tree_a, None).unwrap();
        assert_eq!((alone["files"].as_u64(), alone.get("unsure")), (Some(3), None));
        let _ = std::fs::remove_dir_all(&base);
    }
}
