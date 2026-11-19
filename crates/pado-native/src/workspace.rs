//! Native workbench state. Reuses pado-core stores/processes and pado-index; no webview bridge.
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
/// the tests: off the UI thread.
fn turn_check(host: &dyn pado_core::Host, index: &pado_index::service::Service, root: &Path, place: &str, tree: &str) -> Option<Value> {
    let changed = pado_core::checkpoint::diff(host, place, tree).ok()?;
    if changed.is_empty() {
        return None;
    }
    let looked = changed_texts(host, place, tree, &changed);
    // Who outside this turn's files stands on what it reshaped or removed (the open folder's index).
    let texts: Vec<(String, Option<String>, Option<String>)> = looked.iter().map(|f| (f.path.clone(), f.before.clone(), f.after.clone())).collect();
    let impact = index.with_index(root, |index| pado_index::board::impact(index, &texts)).ok().flatten();
    let mut findings: Vec<Value> = pado_board::check::risk_signals(&looked).into_iter().take(20).map(|f| json!({"level": match f.level { pado_board::scoring::Level::Danger => "danger", pado_board::scoring::Level::Warn => "warn", pado_board::scoring::Level::Info => "info", pado_board::scoring::Level::Ok => "ok" }, "rule": f.rule, "text": f.text.chars().take(300).collect::<String>()})).collect();
    findings.extend(impact.map(|text| json!({"level": "warn", "rule": "impact", "text": text.chars().take(400).collect::<String>()})));
    // `tree`: the folder as the turn found it, so a cross review asked for later reads the same change.
    let mut check = json!({"files": changed.len(), "names": changed.iter().take(5).map(|c| c.path.clone()).collect::<Vec<_>>(), "findings": findings, "tree": tree});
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
        let head = if tools.len() > TALK_TOOLS { format!("도구 사용 {}번 · 마지막 {TALK_TOOLS}개\n", tools.len()) } else { String::new() };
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
    let mut lines = vec![format!("차례 검사 · 바뀐 파일 {files}개{}", if names.is_empty() { String::new() } else { format!(": {}{}", names.join(", "), if files as usize > names.len() { " …" } else { "" }) })];
    for f in item["findings"].as_array().into_iter().flatten() {
        let (level, text) = (f["level"].as_str().unwrap_or(""), f["text"].as_str().unwrap_or(""));
        let word = match level {
            "danger" => {
                worst = "danger";
                "위험"
            }
            "warn" => {
                if worst == "ok" {
                    worst = "warn";
                }
                "주의"
            }
            // A reviewer's note, and its saying it found nothing.
            "info" if f["rule"].as_str().is_some_and(|r| r.starts_with("review-")) => "참고",
            "ok" if f["rule"].as_str().is_some_and(|r| r.starts_with("review-")) => {
                lines.push(text.to_string());
                continue;
            }
            _ => continue,
        };
        lines.push(format!("{word}: {text}"));
    }
    if lines.len() == 1 {
        lines.push("위험 신호는 찾지 못했어요.".into());
    }
    match (item["review"]["state"].as_str(), item["review"]["reviewer"].as_str().map(|r| if r == "codex" { "Codex" } else { "Claude Code" })) {
        (Some("running"), Some(who)) => lines.push(format!("{who}가 변경을 읽는 중이에요…")),
        (Some("error"), Some(who)) => lines.push(format!("{who}의 교차 검토를 받지 못했어요: {}", item["review"]["message"].as_str().unwrap_or(""))),
        _ => {}
    }
    let test = &item["test"];
    match test["state"].as_str() {
        Some("done") if test["timedOut"] == true => {
            if worst == "ok" {
                worst = "warn";
            }
            lines.push(format!("테스트가 제시간에 끝나지 않았어요 ({})", test["command"].as_str().unwrap_or("")));
        }
        Some("done") if test["success"] == true => lines.push(format!("테스트 통과 ({}, {})", test["command"].as_str().unwrap_or(""), pado_board::scoring::duration(test["seconds"].as_u64().unwrap_or(0)))),
        Some("done") => {
            worst = "danger";
            lines.push(format!("테스트 실패 ({})", test["command"].as_str().unwrap_or("")));
            lines.extend(test["output"].as_str().unwrap_or("").lines().rev().filter(|l| !l.trim().is_empty()).take(6).collect::<Vec<_>>().into_iter().rev().map(|l| format!("  {}", l.chars().take(160).collect::<String>())));
        }
        Some("error") => lines.push(format!("테스트를 돌리지 못했어요: {}", test["message"].as_str().unwrap_or(""))),
        _ => lines.push("테스트는 돌리지 않았어요 (설정에서 테스트 명령을 확인해 두면 차례마다 돌려요).".into()),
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
/// Where the shell chosen for new terminals is kept.
const SHELL_KEY: &str = "pado.native.shell";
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
    if !acp && !["claude", "codex"].contains(&profile.agent.as_str()) { return Err("이 프로필의 에이전트는 네이티브에 아직 연결되지 않았어요".into()); }
    // An agent reached over ACP takes a model (by its own id) in the conversation, and nothing else.
    if profile.options.iter().any(|(key,value)| !value.is_empty() && key != "model" && !(!acp && profile.agent == "codex" && key == "effort")) {
        return Err("이 프로필에 네이티브가 아직 적용하지 못하는 옵션이 있어요. 건너뛰지 않고 멈췄어요".into());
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
        _ => Err("알 수 없는 프로필 작업 방식".into()),
    }
}
/// A new profile as typed in the agents panel: `name = agent`, then after " || " each: `model=…`,
/// `effort=…`, a variable `NAME=value`, or a secret one `secret NAME=value`. It starts reading
/// only, in the open folder; the card's switches change that.
pub fn parse_profile(line: &str) -> Result<pado_core::profiles::Profile, String> {
    let shape = "이름 = 에이전트 꼴로 적어 주세요 (예: 검토자 = codex || model=gpt-5 || LOG=warn || secret API_KEY=…)";
    let mut parts = line.split(" || ");
    let (name, agent) = parts.next().and_then(|first| first.split_once('=')).map(|(n, a)| (n.trim(), a.trim())).filter(|(n, a)| !n.is_empty() && !a.is_empty()).ok_or(shape)?;
    // An agent the user registered is named by its label (or its id).
    let agent = match agent {
        "codex" | "claude" => agent.to_string(),
        other => crate::acp::named(other).ok_or_else(|| format!("에이전트는 codex, claude, {}, 또는 직접 등록한 에이전트의 이름이에요", crate::acp::AGENTS.iter().map(|(id, _, _)| *id).collect::<Vec<_>>().join(", ")))?,
    };
    let mut profile = pado_core::profiles::Profile { name: name.into(), agent, mode: "plan-only".into(), place: "folder".into(), ..Default::default() };
    for part in parts.map(str::trim).filter(|p| !p.is_empty()) {
        let (secret, pair) = match part.strip_prefix("secret ") {
            Some(rest) => (true, rest.trim()),
            None => (false, part),
        };
        let (key, value) = pair.split_once('=').map(|(k, v)| (k.trim(), v.trim())).filter(|(k, v)| !k.is_empty() && !v.is_empty()).ok_or("뒤에는 model=값, effort=값, 변수=값을 적어요 (비밀값은 앞에 secret)")?;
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
    if answer.len() > 128 * 1024 { return Err("계획 답이 128KiB를 넘었어요".into()); }
    let drafts = pado_board::plan::parse_plan(answer)?;
    if existing + drafts.len() > 200 { return Err("작업판은 200개까지예요. 계획을 추가하지 않았어요".into()); }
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
        Some("removed") => Err("이 작업의 복사본은 지웠어요. 대화는 볼 수 있지만 이어서 일하지는 못해요".into()),
        _ => Err("이 작업은 다른 폴더에서 한 일이에요. 그 폴더를 열어 이어가 주세요".into()),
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
            wait(&mut out, Stage::Result, said, "에이전트가 `결과:` 줄 없이 멈췄어요. 대화를 보고 이어서 시키거나 직접 확인해 주세요.".into(), "결과 줄 없음".into());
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
                Some(Err(why)) => (vec![format!("검토를 하지 못했어요 ({})", why.chars().take(160).collect::<String>())], &[]),
                None => (vec![], &[]),
            };
            let all: Vec<pado_board::scoring::Finding> = found.iter().chain(reviewed).cloned().collect();
            out.signals = pado_board::review::signals_of(&all);
            let judged = rules::judge(&out, reply.as_ref(), tests, &danger, flow, &insisted);
            let seen = out.clone();
            let outside = pado_board::review::outside(&seen);
            let bare: Vec<&str> = untested.iter().map(String::as_str).filter(|f| seen.changed.iter().any(|c| c == f)).collect();
            if !bare.is_empty() {
                let shown = if bare.len() > 5 { format!("{} 외 {}개", bare[..5].join(", "), bare.len() - 5) } else { bare.join(", ") };
                out.signals.push(format!("주의: 바뀐 코드를 다루는 테스트를 찾지 못했어요: {shown}"));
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
            out.reason = format!("돌려보냈어요 ({}/{}): {checked}", out.bounces, flow.bounce_limit);
            out.checked = checked;
            return (out, Some(text));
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
        Verdict::Done { result, checked } => wait(&mut out, Stage::Danger, result, "바뀐 파일을 읽지 못해 위험 신호 검사를 하지 못했어요. 변경을 직접 확인해 주세요.".into(), checked),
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
            return Err(format!("'{}'은(는) 범위로 쓸 수 없어요. 폴더 안의 경로를 적어 주세요 (예: src/store.ts, src/ui)", raw.trim()));
        }
        if path.chars().count() > 200 {
            return Err("경로가 너무 길어요".into());
        }
        if !out.iter().any(|p| p.eq_ignore_ascii_case(&path)) {
            out.push(path);
        }
    }
    if out.len() > 20 {
        return Err("범위는 20개까지 적을 수 있어요. 폴더로 묶어 주세요".into());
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
        task["id"].as_str().ok_or("작업 id 없음")?,
        &task.to_string(),
    )
}

/// What to do when the desktop tool is asked for and no driver is there.
pub const DESKTOP_MISSING: &str = "데스크톱 도구(Cua-Driver)가 아직 없어요. 작업 옵션의 \"받기\"로 받아 주세요";

/// Fetches the desktop tool's release zip: from `url` (Cua's release on GitHub, or a test's own
/// server), following GitHub's redirect to its download host only, and never more than
/// [`pado_core::desktop::DOWNLOAD_MAX`]. Whether it is the release is checked by the caller.
pub fn fetch_release(url: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    const HOSTS: &[&str] = &["github.com", "objects.githubusercontent.com", "release-assets.githubusercontent.com"];
    let client = reqwest::blocking::Client::builder()
        .user_agent("Pado")
        .connect_timeout(std::time::Duration::from_secs(10))
        .timeout(std::time::Duration::from_secs(300))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let ok = attempt.url().scheme() == "https" && attempt.url().host_str().is_some_and(|h| HOSTS.contains(&h));
            if ok && attempt.previous().len() <= 4 { attempt.follow() } else { attempt.stop() }
        }))
        .build()
        .map_err(|_| "연결을 만들지 못했어요".to_string())?;
    let response = client.get(url).send().map_err(|e| format!("받지 못했어요: {e}"))?;
    if !response.status().is_success() {
        return Err(format!("받지 못했어요: {}", response.status()));
    }
    let max = pado_core::desktop::DOWNLOAD_MAX;
    if response.content_length().is_some_and(|n| n > max) {
        return Err("받을 파일이 너무 커요. 받지 않았어요".into());
    }
    let mut bytes = Vec::new();
    response.take(max + 1).read_to_end(&mut bytes).map_err(|e| format!("받다가 끊겼어요: {e}"))?;
    if bytes.len() as u64 > max {
        return Err("받을 파일이 너무 커요. 받지 않았어요".into());
    }
    Ok(bytes)
}

impl Workspace {
    pub fn new(root: Option<PathBuf>) -> Result<Self, String> {
        let (tx, rx) = mpsc::sync_channel(256);
        let data = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .ok_or("앱 데이터 폴더를 찾지 못했어요")?
            .join("dev.pado.app");
        let host = Arc::new(NativeHost { data, tx });
        // The agent chosen last time, when it is still one Pado knows.
        // The agents the user registered are known before the kept choice is read: one of them
        // may be the choice.
        crate::acp::set_custom(pado_core::registry::load(&*host).custom.into_iter().map(|a| (a.id, a.label, a.command)).collect());
        let agent = pado_core::appstate::load(&*host).get(AGENT_KEY).and_then(|v| v.as_str()).filter(|kind| ["codex", "claude"].contains(kind) || crate::acp::program(kind).is_some()).unwrap_or("codex").to_string();
        let models_kept: HashMap<String, String> = pado_core::appstate::load(&*host).iter().filter_map(|(key, value)| Some((key.strip_prefix(MODEL_KEY)?.to_string(), value.as_str()?.chars().take(100).collect()))).filter(|(kind, _)| kind == "claude" || crate::acp::program(kind).is_some()).collect();
        let efforts_kept: HashMap<String, String> = pado_core::appstate::load(&*host).iter().filter_map(|(key, value)| Some((key.strip_prefix(EFFORT_KEY)?.to_string(), value.as_str()?.to_string()))).filter(|(kind, effort)| kind == "codex" && ["low", "medium", "high"].contains(&effort.as_str())).collect();
        let (limit_settings, limit_uses, limit_hits) = (pado_core::limits::settings(&*host), pado_core::limits::load_uses(&*host), pado_core::limits::load_hits(&*host));
        let time_limit = pado_core::appstate::load(&*host).get(TIME_LIMIT_KEY).and_then(|v| v.as_u64()).filter(|s| TIME_LIMITS.contains(s)).unwrap_or(0);
        let role: String = pado_core::appstate::load(&*host).get(ROLE_KEY).and_then(|v| v.as_str()).filter(|r| pado_core::library::valid_name(r)).unwrap_or("").to_string();
        let shell: String = pado_core::appstate::load(&*host).get(SHELL_KEY).and_then(|v| v.as_str()).unwrap_or("").chars().take(20).collect();
        // The providers chosen in settings, for the editor's suggestions and instructed edits.
        {
            let kept = pado_core::appstate::load(&*host);
            let text = |key: &str| kept.get(key).and_then(|v| v.as_str()).unwrap_or("").chars().take(2000).collect::<String>();
            crate::ai::set_provider(crate::ai::Provider { fim_url: text("pado.ai.fim_url"), edit_url: text("pado.ai.edit_url"), edit_model: text("pado.ai.edit_model") });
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
        };
        let registered = pado_core::registry::load(&*this.host);
        crate::acp::set_custom(registered.custom.into_iter().map(|a| (a.id, a.label, a.command)).collect());
        this.mcp = registered.mcp;
        this.reload_library();
        // What task browsers and the compatibility screen fetched for themselves is cleared as the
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
        if let Some(root) = root {
            this.set_root(root)?;
        }
        Ok(this)
    }
    pub fn set_root(&mut self, root: PathBuf) -> Result<(), String> {
        if !self.busy.is_empty() {
            return Err("실행 중인 작업을 멈춘 뒤 폴더를 바꿔 주세요".into());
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
    pub fn selected_busy(&self) -> bool {
        self.selected
            .as_ref()
            .is_some_and(|id| self.busy.contains_key(id))
    }
    pub fn send(&mut self, prompt: String) -> Result<(), String> {
        if self.selected.is_none() && self.compare_picks.len() >= 2 {
            return self.start_compare(prompt);
        }
        self.send_bounded(prompt, 16000, true)
    }
    /// Picks or unpicks an agent for the next comparison (up to [`MAX_CANDIDATES`]).
    pub fn toggle_compare(&mut self, kind: &str) {
        if let Some(at) = self.compare_picks.iter().position(|k| k == kind) {
            self.compare_picks.remove(at);
        } else if self.compare_picks.len() < MAX_CANDIDATES && self.installed.iter().any(|(id, ready)| id == kind && *ready) {
            self.compare_picks.push(kind.to_string());
        }
    }
    /// Gives the same request to each picked agent as a new task in a copy of its own, so their
    /// results can be put side by side and one brought into the folder. No profile is applied.
    fn start_compare(&mut self, prompt: String) -> Result<(), String> {
        if !self.copy_ok {
            return Err("비교는 후보마다 복사본이 필요해요. 커밋이 있는 git 저장소에서만 할 수 있어요".into());
        }
        if !self.writable {
            return Err("비교는 에이전트가 복사본의 파일을 고쳐야 해요. \"수정 허용\"을 고른 뒤 보내 주세요".into());
        }
        let picks: Vec<String> = self.compare_picks.iter().filter(|kind| self.installed.iter().any(|(id, ready)| id == *kind && *ready)).cloned().collect();
        if picks.len() < 2 {
            return Err("비교할 에이전트를 둘 이상 골라 주세요".into());
        }
        if self.tasks.len() + picks.len() > 200 {
            return Err("작업이 200개예요. 기존 작업을 정리해 주세요".into());
        }
        let group = format!("cmp-{:x}", now());
        let (agent, profile, copy_new) = (self.agent.clone(), std::mem::take(&mut self.profile), self.copy_new);
        self.copy_new = true;
        self.compare_group = Some(group);
        let mut started: Vec<String> = vec![];
        let mut trouble = None;
        for kind in picks {
            self.agent = kind;
            self.selected = None;
            match self.send_bounded(prompt.clone(), 16000, true) {
                Ok(()) => started.extend(self.selected.clone()),
                Err(error) => {
                    trouble = Some(error);
                    break;
                }
            }
            // Task ids are made from the clock.
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        (self.agent, self.profile, self.copy_new) = (agent, profile, copy_new);
        self.compare_group = None;
        self.selected = started.first().cloned();
        match (started.len(), trouble) {
            (0, Some(error)) => Err(error),
            (_, Some(error)) => {
                self.error = format!("후보 {}개만 시작했어요: {error}", started.len());
                Ok(())
            }
            _ => Ok(()),
        }
    }
    /// Who may read the last turn check of a task: the other vendors' agents that are installed,
    /// when the task isn't working, that check has no review yet (or it failed) and none is being
    /// asked for. The check's id comes with them.
    pub fn reviewers_for(&self, id: &str) -> Option<(String, Vec<&'static str>)> {
        if self.busy.contains_key(id) || self.reviewing.is_some() {
            return None;
        }
        let task = self.tasks.iter().find(|t| t["id"] == id)?;
        // A task whose copy is gone has nothing left to read.
        if task["worktree"]["state"] == "removed" {
            return None;
        }
        let check = task["state"]["items"].as_array()?.iter().rev().find(|i| i["kind"] == "check")?;
        if check["tree"].as_str().is_none() || matches!(check["review"]["state"].as_str(), Some("done" | "running")) {
            return None;
        }
        let kind = task["agent"]["kind"].as_str().unwrap_or("");
        let who: Vec<&'static str> = ["claude", "codex"].into_iter().filter(|r| *r != kind && self.installed.iter().any(|(id, ready)| id == r && *ready)).collect();
        (!who.is_empty()).then(|| (check["id"].as_str().unwrap_or("").to_string(), who))
    }
    /// The task's last turn check, when its tests can be run again: the task isn't working, its
    /// place is still there, and no run is going on.
    pub fn can_retest(&self, id: &str) -> Option<String> {
        if self.busy.contains_key(id) || self.retesting.is_some() {
            return None;
        }
        let task = self.tasks.iter().find(|t| t["id"] == id)?;
        if task["worktree"]["state"] == "removed" {
            return None;
        }
        task["state"]["items"].as_array()?.iter().rev().find(|i| i["kind"] == "check").and_then(|check| check["id"].as_str()).map(String::from)
    }
    /// Runs the project's confirmed test command again where the task worked, and puts the
    /// result into the task's last turn check. For after the user fixed something by hand, or
    /// confirmed a test command later. One run at a time.
    pub fn retest_turn(&mut self, id: &str) -> Result<(), String> {
        let check_id = self.can_retest(id).ok_or("지금은 테스트를 다시 돌릴 수 없어요")?;
        let root = self.root.as_ref().ok_or("폴더를 먼저 열어 주세요")?.to_string_lossy().to_string();
        places::check_place(&*self.host, &self.places, &root)?;
        let task = self.tasks.iter().find(|t| t["id"] == id).ok_or("작업을 찾지 못했어요")?;
        let place = task_place(&*self.host, task, &root)?;
        if pado_core::testrun::info(&*self.host, &place).command.is_none() {
            return Err("확인해 둔 테스트 명령이 없어요. 설정에서 테스트 명령을 먼저 확인해 주세요".into());
        }
        self.retesting = Some(id.to_string());
        let (host, task_id) = (self.host.clone(), id.to_string());
        std::thread::spawn(move || {
            let test = match pado_core::testrun::run(&*host, &place) {
                Ok(run) => json!({"state": "done", "command": run.command, "success": run.success, "seconds": run.seconds, "output": tail(&run.output, CHECK_OUTPUT), "timedOut": run.timed_out}),
                Err(error) => json!({"state": "error", "message": error.chars().take(300).collect::<String>()}),
            };
            host.emit("native-turn-tests", json!({"task": task_id, "check": check_id, "test": test}));
        });
        Ok(())
    }
    /// Has another vendor's agent read what the task's last checked turn changed, read-only, and
    /// adds what it says to that check. Uses that agent's account, once. One review at a time.
    pub fn review_turn(&mut self, id: &str, reviewer: &str) -> Result<(), String> {
        let (check_id, who) = self.reviewers_for(id).ok_or("지금은 교차 검토를 받을 수 없어요")?;
        if !who.contains(&reviewer) {
            return Err("이 작업을 한 에이전트와 다른 회사의 에이전트만 검토할 수 있어요".into());
        }
        let root = self.root.as_ref().ok_or("폴더를 먼저 열어 주세요")?.to_string_lossy().to_string();
        places::check_place(&*self.host, &self.places, &root)?;
        let task = self.tasks.iter_mut().find(|t| t["id"] == id).ok_or("작업을 찾지 못했어요")?;
        let place = task_place(&*self.host, task, &root)?;
        let check = task["state"]["items"].as_array_mut().and_then(|items| items.iter_mut().find(|i| i["id"] == check_id.as_str())).ok_or("차례 검사를 찾지 못했어요")?;
        let tree = check["tree"].as_str().unwrap_or("").to_string();
        check["review"] = json!({"state": "running", "reviewer": reviewer});
        self.reviewing = Some(id.to_string());
        let (host, task_id, reviewer) = (self.host.clone(), id.to_string(), reviewer.to_string());
        std::thread::spawn(move || {
            let answer = (|| -> Result<String, String> {
                let changed = pado_core::checkpoint::diff(&*host, &place, &tree)?;
                if changed.is_empty() {
                    return Err("그 차례의 변경이 지금은 남아 있지 않아요".into());
                }
                let diff = pado_board::check::diff_text(&changed_texts(&*host, &place, &tree, &changed), pado_core::crossreview::DIFF_LIMIT);
                pado_core::crossreview::run(&place, &reviewer, &diff)
            })();
            let found: Option<Vec<Value>> = answer.as_ref().ok().map(|said| pado_board::check::review_findings(&reviewer, said).into_iter().map(|f| json!({"level": match f.level { pado_board::scoring::Level::Danger => "danger", pado_board::scoring::Level::Warn => "warn", pado_board::scoring::Level::Info => "info", pado_board::scoring::Level::Ok => "ok" }, "rule": f.rule, "text": f.text})).collect());
            host.emit("native-turn-review", json!({"task": task_id, "check": check_id, "reviewer": reviewer, "findings": found, "error": answer.err().map(|e| e.chars().take(300).collect::<String>())}));
        });
        Ok(())
    }
    /// The candidates of the comparison a task belongs to, oldest first, and the one chosen.
    pub fn candidates(&self, id: &str) -> Option<(Vec<Candidate>, Option<String>)> {
        let task = self.tasks.iter().find(|t| t["id"] == id)?;
        let group = task["compare"]["group"].as_str()?;
        let mut rows: Vec<(u64, Candidate)> = self.tasks.iter().filter(|t| t["compare"]["group"] == group).filter_map(|t| {
            let task = t["id"].as_str()?.to_string();
            let status = if self.pending.as_ref().is_some_and(|p| p["run"].as_str().is_some_and(|run| self.runs.get(run).is_some_and(|(owner, _)| *owner == task))) { "waiting" } else if self.busy.contains_key(&task) { "running" } else if t["state"]["status"] == "error" { "error" } else { "idle" };
            Some((t["createdAt"].as_u64().unwrap_or(0), Candidate { name: crate::acp::label(t["agent"]["kind"].as_str().unwrap_or("")), status: status.into(), files: self.candidate_files.get(&task).copied().flatten(), copy: t["worktree"]["state"] == "open", task }))
        }).collect();
        rows.sort_by_key(|(at, _)| *at);
        Some((rows.into_iter().map(|(_, row)| row).collect(), task["compare"]["chosen"].as_str().map(String::from)))
    }
    /// Counts what each candidate with a copy changed there (asks git): off this thread.
    pub fn count_candidates(&mut self) {
        // (task, the copy, where its agent works, the folder as it was when the task began)
        let copies: Vec<(String, String, String, Option<String>)> = self.tasks.iter().filter(|t| t["compare"]["group"].is_string() && t["worktree"]["state"] == "open").filter_map(|t| {
            let path = t["worktree"]["path"].as_str()?.to_string();
            Some((t["id"].as_str()?.to_string(), t["agent"]["cwd"].as_str().unwrap_or(&path).to_string(), path, t["state"]["nativeSnapshot"].as_str().map(String::from)))
        }).map(|(task, cwd, path, snapshot)| (task, path, cwd, snapshot)).filter(|(_, path, cwd, _)| places::in_copies(&*self.host, path) && places::in_copies(&*self.host, cwd)).take(60).collect();
        if copies.is_empty() {
            return;
        }
        let host = self.host.clone();
        std::thread::spawn(move || {
            let rows: Vec<Value> = copies.into_iter().map(|(task, path, cwd, snapshot)| {
                let waiting = pado_core::worktree::unapplied(&path).ok().map(|files| files.len());
                // What it changed since it began: how much, and what in it deserves a second look.
                let mark = snapshot.and_then(|tree| {
                    let changed = pado_core::checkpoint::diff(&*host, &cwd, &tree).ok()?;
                    let looked: Vec<pado_board::check::Changed> = changed.iter().take(SCORE_FILES).map(|change| pado_board::check::Changed {
                        path: change.path.clone(),
                        before: if change.status == "A" { None } else { pado_core::checkpoint::read(&*host, &cwd, &tree, &change.path).ok().flatten() },
                        after: if change.status == "D" { None } else { std::fs::read_to_string(Path::new(&cwd).join(&change.path)).ok().map(|t| t.chars().take(400_000).collect()) },
                    }).collect();
                    let lines = looked.iter().map(|f| pado_board::scoring::line_count(f.before.as_deref(), f.after.as_deref())).fold((0u32, 0u32), |sum, l| (sum.0 + l.added, sum.1 + l.removed));
                    let found: Vec<Value> = pado_board::check::risk_signals(&looked).into_iter().filter(|f| matches!(f.level, pado_board::scoring::Level::Danger | pado_board::scoring::Level::Warn)).take(20).map(|f| json!([f.level == pado_board::scoring::Level::Danger, f.rule, f.text.chars().take(200).collect::<String>()])).collect();
                    Some(json!({"files": changed.len(), "added": lines.0, "removed": lines.1, "found": found}))
                });
                json!([task, waiting, mark])
            }).collect();
            host.emit("native-candidates", json!({"rows": rows}));
        });
    }
    /// The scorecard of the comparison a task belongs to: each candidate's numbers, the columns
    /// each stands best in, and the one ahead on what the checks can tell. The rules are
    /// pado-board's (`scoring`), shared with the page. Here a candidate's numbers are: how the
    /// tests went after its turns (its turn checks), risk signals in what it changed, how much
    /// it changed, its time and its tokens, and what a cross review of a turn found when one was asked.
    pub fn scorecard(&self, id: &str) -> Option<ScoreTable> {
        use pado_board::scoring::{self, Column};
        let (rows, _) = self.candidates(id)?;
        if rows.len() < 2 {
            return None;
        }
        let scores: Vec<scoring::Score> = rows.iter().map(|row| {
            let task = self.tasks.iter().find(|t| t["id"] == row.task.as_str());
            let mark = self.candidate_marks.get(&row.task);
            let findings = mark.and_then(|m| m["found"].as_array()).into_iter().flatten().map(|f| scoring::Finding { level: if f[0] == true { scoring::Level::Danger } else { scoring::Level::Warn }, rule: f[1].as_str().unwrap_or("").into(), text: f[2].as_str().unwrap_or("").into() }).collect();
            // Its turn checks, oldest first: their signals and how the tests went after each.
            let mut checks: Vec<scoring::Check> = task.and_then(|t| t["state"]["items"].as_array()).into_iter().flatten().filter(|i| i["kind"] == "check").map(|i| scoring::Check {
                findings: i["findings"].as_array().into_iter().flatten().map(|f| scoring::Finding { level: match f["level"].as_str() { Some("danger") => scoring::Level::Danger, Some("warn") => scoring::Level::Warn, Some("ok") => scoring::Level::Ok, _ => scoring::Level::Info }, rule: f["rule"].as_str().unwrap_or("").into(), text: f["text"].as_str().unwrap_or("").into() }).collect(),
                tests: (i["test"]["state"] == "done").then(|| scoring::TestRun { success: i["test"]["success"] == true, timed_out: i["test"]["timedOut"] == true }),
                reviewed: i["review"]["state"] == "done",
            }).collect();
            // And what its whole change holds now (the same finding counts once).
            checks.push(scoring::Check { findings, tests: None, reviewed: false });
            let tokens = task.map(|t| &t["state"]["tokens"]).filter(|t| t.is_object());
            scoring::score(&scoring::Candidate {
                busy: row.status == "running" || row.status == "waiting",
                checks,
                files: mark.and_then(|m| m["files"].as_u64()).unwrap_or(0) as u32,
                lines: mark.map(|m| scoring::Lines { added: m["added"].as_u64().unwrap_or(0) as u32, removed: m["removed"].as_u64().unwrap_or(0) as u32 }),
                seconds: task.map_or(0, turn_seconds),
                tokens: tokens.map(|t| t["input"].as_u64().unwrap_or(0) + t["output"].as_u64().unwrap_or(0)),
                cached: tokens.map_or(0, |t| t["cached"].as_u64().unwrap_or(0)),
            })
        }).collect();
        let best = [Column::Tests, Column::Danger, Column::Lines, Column::Seconds, Column::Tokens, Column::Review].map(|col| scoring::leaders(&scores, col));
        let ahead = scoring::ahead(&scores);
        Some(ScoreTable { names: rows.into_iter().map(|row| row.name).collect(), ahead, best, scores })
    }
    /// Decides on a candidate: its result is brought into the open folder, uncommitted, and the
    /// comparison is marked as decided. The other candidates' copies stay until the user deletes
    /// them (`drop_other_candidates`, after the system's own dialog).
    pub fn choose_candidate(&mut self, id: &str) -> Result<(), String> {
        let (rows, chosen) = self.candidates(id).ok_or("비교하는 작업이 아니에요")?;
        if chosen.is_some() {
            return Err("이미 결과를 골랐어요".into());
        }
        self.copy_of(id)?;
        if self.busy.contains_key(id) {
            return Err("이 후보는 아직 일하는 중이에요".into());
        }
        let root = self.root.as_ref().ok_or("폴더를 먼저 열어 주세요")?.to_string_lossy().to_string();
        for row in &rows {
            if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == row.task) {
                task["compare"]["chosen"] = json!(id);
                save(&*self.host, &root, task)?;
            }
        }
        // Chosen over the others on the same request: the plainest thing the record can learn.
        for row in &rows {
            let Some(task) = self.tasks.iter().find(|t| t["id"] == row.task.as_str()) else { continue };
            let title = task["title"].as_str().unwrap_or("").to_string();
            let checks: Vec<&Value> = task["state"]["items"].as_array().into_iter().flatten().filter(|i| i["kind"] == "check").collect();
            let files: Vec<String> = checks.last().and_then(|check| check["names"].as_array()).into_iter().flatten().filter_map(|n| n.as_str().map(String::from)).collect();
            let risks = checks.iter().flat_map(|check| check["findings"].as_array().into_iter().flatten()).filter(|f| matches!(f["level"].as_str(), Some("danger" | "warn"))).count() as u32;
            let chosen = row.task == id;
            self.note_outcome(&row.task.clone(), &title, files, chosen, if chosen { "chosen" } else { "passed-over" }, 0, risks);
        }
        self.apply_copy(id)
    }
    /// The other candidates of a decided comparison that still have a copy: (task, files not
    /// brought in). Running ones are left out; they are stopped first.
    pub fn other_candidates(&self, id: &str) -> Vec<(String, Vec<String>)> {
        let Some((rows, Some(chosen))) = self.candidates(id) else { return vec![] };
        rows.into_iter().filter(|row| row.task != chosen && row.copy && !self.busy.contains_key(&row.task)).map(|row| { let waiting = self.copy_waiting(&row.task); (row.task, waiting) }).collect()
    }
    /// Deletes the copies of the candidates that were not chosen; their conversations stay.
    /// **Called only after the system's own dialog** (`Editor::drop_candidates_dialog`): what
    /// they changed is lost.
    pub fn drop_other_candidates(&mut self, id: &str) -> Result<usize, String> {
        let mut gone = 0;
        for (task, _) in self.other_candidates(id) {
            self.remove_copy(&task)?;
            gone += 1;
        }
        Ok(gone)
    }
    /// `may_copy`: a new task may get a copy of its own. Not for the board's hand-offs, whose
    /// results are judged in the open folder.
    fn send_bounded(&mut self, prompt: String, limit: usize, may_copy: bool) -> Result<(), String> {
        if prompt.trim().is_empty() || prompt.len() > limit {
            return Err(format!("요청을 {limit}바이트 안으로 적어 주세요"));
        }
        if self.loading {
            return Err("저장된 작업을 읽고 있어요".into());
        }
        let root = self
            .root
            .as_ref()
            .ok_or("프로젝트 폴더를 먼저 열어 주세요")?
            .to_string_lossy()
            .to_string();
        places::check_place(&*self.host, &self.places, &root)?;
        if self.selected_busy() {
            return Err("작업이 진행 중이에요".into());
        }
        if self.selected.is_none() {
            if self.tasks.len() >= 200 {
                return Err("작업이 200개예요. 기존 작업을 정리해 주세요".into());
            }
            let profile = if self.profile.is_empty() { None } else {
                let profile = self.profiles.iter().find(|p| p.id == self.profile).ok_or("세션 프로필을 찾지 못했어요. 폴더를 다시 열어 주세요")?;
                native_profile(profile)?;
                Some(profile)
            };
            let profile_mode = profile.map(|p| profile_mode(&p.agent, &p.mode)).transpose()?;
            let kind = profile.map(|p| p.agent.as_str()).unwrap_or(&self.agent);
            let copy = may_copy && profile.map(|p| p.place == "copy").unwrap_or(self.copy_new);
            if copy && !self.copy_ok {
                return Err("따로 복사본은 커밋이 있는 git 저장소에서만 만들 수 있어요".into());
            }
            let id = format!("native-{}-{}", std::process::id(), now());
            self.tasks.insert(0,json!({"v":1,"id":id,"title":prompt.chars().take(28).collect::<String>(),"createdAt":now(),"agent":{"kind":kind,"cwd":root},"state":{"items":[],"status":"idle","profile":profile.map(|p|json!({"id":p.id,"name":p.name})),"mode":profile_mode.unwrap_or_else(|| if self.writable{"workspace-write".into()}else{"read-only".into()}),"changes":[],"log":[]}}));
            // Made when the run starts, off this thread (it checks out the whole repository).
            if copy {
                self.tasks[0]["worktree"] = json!({"state": "new"});
            }
            if let Some(group) = &self.compare_group {
                self.tasks[0]["compare"] = json!({"group": group});
            }
            self.selected = Some(id);
        }
        let id = self.selected.clone().unwrap();
        let task = self.tasks.iter_mut().find(|t| t["id"] == id).unwrap();
        let kind = task["agent"]["kind"]
            .as_str()
            .unwrap_or("codex")
            .to_string();
        let place = task_place(&*self.host, task, &root)?;
        let new_copy = task["worktree"]["state"] == "new";
        if !["claude", "codex"].contains(&kind.as_str()) && crate::acp::program(&kind).is_none() {
            return Err(
                "이 에이전트의 네이티브 연결은 아직 없어요. 기존 기록은 보존돼요".into(),
            );
        }
        if !task["state"]["changes"]
            .as_array()
            .is_none_or(|v| v.is_empty())
        {
            return Err("기존 변경 검토가 남은 작업은 먼저 기존 앱에서 확인해 주세요".into());
        }
        append(task, text_item(&prompt, "user"));
        task["state"]["status"] = json!("starting");
        let resume = task["state"]["sessionId"].as_str().map(str::to_string);
        let profile_id = task["state"]["profile"]["id"].as_str().map(str::to_string);
        let initial_task = task.clone();
        let run = format!("{}-{}", id, now());
        self.busy.insert(id.clone(), run.clone());
        self.runs.insert(run.clone(), (id.clone(), kind.clone()));
        let cancelled = Arc::new(AtomicBool::new(false));
        self.cancelled.insert(run.clone(), cancelled.clone());
        self.error.clear();
        let (host, state, index) = (self.host.clone(), self.state.clone(), self.index.clone());
        let writable = self.writable;
        let (gate, browser, browsers) = (self.gate.clone(), self.browser, self.browsers.clone());
        let memory_tool = self.memory_tool;
        let desktop_tool = self.desktop;
        // The model chosen for this agent, used when the task's profile names none.
        let own_model = self.agent_model.get(&kind).cloned();
        let own_effort = self.agent_effort.get(&kind).cloned();
        // The role given to a task with no profile: the one chosen for new tasks.
        let own_role = Some(self.role.clone()).filter(|r| !r.is_empty());
        std::thread::spawn(move || {
            let result = (|| -> Result<(), String> {
                let prepared = profile_id.as_ref().map(|id| pado_core::profiles::prepare(&*host, id)).transpose()?;
                if let Some(p) = &prepared {
                    native_profile(&p.profile)?;
                    if p.profile.agent != kind { return Err("프로필의 에이전트가 바뀌었어요. 새 작업으로 시작해 주세요".into()); }
                }
                let first_env = profile_id.as_ref().map(|id| pado_core::profiles::env_of(&*host, id)).transpose()?.unwrap_or_default();
                let mut task = initial_task;
                let mut place = place;
                if new_copy {
                    let made = pado_core::worktree::create(&*host, &root, &format!("t-{:x}-{}", now(), COPY_SEQ.fetch_add(1, Ordering::Relaxed)))?;
                    task["worktree"] = json!({"path": made.path, "base": made.base, "state": "open", "applied": 0});
                    if !made.carried.is_empty() {
                        // Said on the copy's card: these hold settings (often keys) the agent there can read.
                        task["worktree"]["result"] = json!({"tone": "info", "text": format!("git이 모르는 설정 파일 {}개를 복사본에 넣었어요: {}. 복사본을 지우면 함께 지워져요.", made.carried.len(), made.carried.join(", "))});
                    }
                    task["agent"]["cwd"] = json!(made.cwd);
                    host.emit("native-copy", json!({"task": task["id"], "worktree": task["worktree"], "cwd": made.cwd}));
                    place = made.cwd;
                }
                let snapshot = pado_core::checkpoint::take(&*host, &place)?;
                if cancelled.load(Ordering::Relaxed) {
                    return Err("시작 전에 중지됐어요".into());
                }
                // The role the work is given, kept with the task so the record can say how it went with it.
                let role_name = prepared.as_ref().map(|p| p.profile.role.clone()).filter(|r| !r.is_empty()).or_else(|| own_role.clone().filter(|_| prepared.is_none()));
                if let Some(name) = &role_name {
                    task["state"]["role"] = json!(name);
                }
                task["state"]["nativeSnapshot"] = json!(snapshot);
                task["state"]["nativeSnapshotEnd"] = Value::Null;
                save(&*host, &root, &task)?;
                host.emit("native-snapshot", json!({"run":run,"snapshot":snapshot}));
                let mode = if kind == "claude" {
                    if writable { "default" } else { "plan" }
                } else if writable {
                    "workspace-write"
                } else {
                    "read-only"
                };
                // `prepare` leaves an ACP agent's way of working as the profile has it.
                let prepared_mode = prepared.as_ref().map(|p| profile_mode(&p.profile.agent, &p.profile.mode)).transpose()?;
                let mode = prepared_mode.as_deref().unwrap_or(mode);
                let options = prepared.as_ref().map(|p| &p.profile.options);
                // An agent that speaks ACP is started bare; the conversation itself says the rest.
                let acp = crate::acp::program(&kind);
                let mut args = match &acp {
                    Some((_, args)) => args.clone(),
                    None => agent::cli_args(&kind, Some(mode), resume.as_deref(), options.and_then(|o|o.get("model").map(String::as_str)).or_else(|| own_model.as_deref().filter(|_| prepared.is_none())), options.and_then(|o|o.get("effort").map(String::as_str)).or_else(|| own_effort.as_deref().filter(|_| prepared.is_none())))?,
                };
                let role_preamble = match (&prepared, &own_role) {
                    (Some(p), _) => p.role.clone(),
                    (None, Some(name)) => pado_core::profiles::role_text(&*host, name)?,
                    (None, None) => String::new(),
                };
                let prompt = if resume.is_none() { format!("{role_preamble}{prompt}") } else { prompt };
                let capability = index.client_env(Path::new(&root))?;
                let exe = std::env::current_exe()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .to_string();
                let mut env = vec![];
                if exe.contains('\'') {
                    return Err("실행 경로에 작은따옴표가 있어요".into());
                }
                // Pado's read-only chart, then the servers the user registered and left on. The
                // chart's capability and any stored secret go by environment, never on a command
                // line or into a file (`pado_core::registry`).
                let chart = pado_core::registry::McpServer {
                    id: "pado-chart".into(),
                    name: "chart".into(),
                    command: if kind == "codex" { exe.replace('\\', "/") } else { exe },
                    args: vec!["--mcp-chart".into()],
                    enabled: true,
                    given: std::collections::BTreeMap::from_iter(capability).into_iter().collect(),
                    ..Default::default()
                };
                // The browser tool, when asked for: behind the gate's relay, which holds a risky
                // action until the user answers in the task. Its own browser and profile, per task.
                let browser = if browser {
                    let dir = pado_core::space::browser_dir(&*host, Some(&id))?;
                    let command = match std::env::var("PADO_BROWSER_MCP").ok().map(|line| pado_core::registry::split_command(&line)).filter(|parts| !parts.is_empty()) {
                        // A browser tool of the user's own choosing (installed locally, say).
                        Some(parts) => parts,
                        // Attached to the task's own browser window, which stays open between
                        // turns: the pages it has open are still there on the next one.
                        None => {
                            let port = pado_core::taskbrowser::ensure(&*host, &browsers, &id)?;
                            pado_core::gate::playwright(vec!["--cdp-endpoint".into(), format!("http://127.0.0.1:{port}"), "--output-dir".into(), dir.join("output").to_string_lossy().into_owned()])
                        }
                    };
                    let way_in = pado_core::gate::ensure(host.clone(), &gate)?;
                    Some(pado_core::gate::relayed(std::env::current_exe().map_err(|e| e.to_string())?.to_string_lossy().to_string(), &id, way_in, command, Default::default()))
                } else {
                    None
                };
                // The memory store, when asked for: notes on this project, this task, sites and
                // general ones. Agents search, read and save; only the user deletes.
                let memory = if memory_tool {
                    Some(pado_core::memory::server(std::env::current_exe().map_err(|e| e.to_string())?.to_string_lossy().to_string(), &pado_core::memory::dir(&*host)?, pado_core::testrun::project_key(&root), id.clone(), kind.clone()))
                } else {
                    None
                };
                // The desktop tool, when asked for: one driver for this run, gone when it ends,
                // behind the gate's relay with the desktop rules.
                let desktop = if desktop_tool {
                    let driver = pado_core::desktop::driver(&*host).ok_or(DESKTOP_MISSING)?;
                    pado_core::desktop::mark_used(&*host);
                    let way_in = pado_core::gate::ensure(host.clone(), &gate)?;
                    Some(pado_core::gate::relayed_desktop(std::env::current_exe().map_err(|e| e.to_string())?.to_string_lossy().to_string(), &id, way_in, pado_core::desktop::command(&driver)))
                } else {
                    None
                };
                let servers = pado_core::registry::keyed(std::iter::once(chart).chain(browser).chain(desktop).chain(memory).chain(pado_core::registry::enabled(&*host)).collect());
                let mut acp_servers = None;
                if acp.is_some() {
                    acp_servers = Some(pado_core::registry::acp_servers(servers));
                } else if kind == "codex" {
                    args.pop();
                    let (more, vars) = pado_core::registry::codex_args(servers);
                    args.extend(more);
                    args.push("-".into());
                    env.extend(vars);
                } else {
                    // Windows .cmd shims do not preserve inline JSON; keep only env references on disk.
                    let (servers, vars) = pado_core::registry::claude_config(servers);
                    env.extend(vars);
                    let config = host.data.join("mcp").join(format!("claude-mcp-{id}.json"));
                    std::fs::create_dir_all(config.parent().unwrap()).map_err(|e| e.to_string())?;
                    std::fs::write(&config, json!({"mcpServers": servers}).to_string()).map_err(|e| e.to_string())?;
                    args.extend(["--mcp-config".into(), config.to_string_lossy().to_string()]);
                }
                let program = match &acp {
                    Some((program, _)) => agent_exe(program),
                    None => agent::on_path(kind.as_str()),
                }
                .ok_or(format!("{} CLI를 먼저 설치하고 로그인해 주세요", crate::acp::label(&kind)))?;
                // The turn's state is in place before the agent's first line can arrive.
                if acp.is_some() {
                    host.emit("native-acp", json!({"run": run, "prompt": prompt, "resume": resume, "read_only": mode == "plan" || mode == "read-only", "model": options.and_then(|o| o.get("model")).filter(|m| !m.is_empty()).or(own_model.as_ref().filter(|_| prepared.is_none()))}));
                }
                agent::start(
                    host.clone(),
                    &state,
                    run.clone(),
                    agent::Launch {
                        program,
                        args,
                        env,
                        first_env,
                        cwd: place.clone(),
                        mcp: acp_servers,
                    },
                )?;
                if cancelled.load(Ordering::Relaxed) {
                    agent::kill(&state, &run);
                    return Err("중지됐어요".into());
                }
                let message = if acp.is_some() {
                    crate::acp::initialize()
                } else if kind == "claude" {
                    json!({"type":"user","message":{"role":"user","content":prompt}}).to_string()
                } else {
                    prompt
                };
                agent::send(&state, &run, message)?;
                if kind == "codex" {
                    agent::close_input(&state, &run);
                }
                Ok(())
            })();
            if let Err(error) = result {
                host.emit("native-failed", json!({"id":run,"error":error}));
            }
        });
        Ok(())
    }
    pub fn stop(&mut self) {
        if let Some(id) = self.selected.clone() {
            self.stop_task(&id);
        }
    }
    /// Stops a session's agent. What was waiting to be sent to it is dropped: it was meant for
    /// after work that has now been cut short.
    pub fn stop_task(&mut self, id: &str) {
        if let Some(run) = self.busy.get(id) {
            if let Some(c) = self.cancelled.get(run) {
                c.store(true, Ordering::Relaxed);
            }
            agent::kill(&self.state, run);
            if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == id) {
                task["state"]["queued"] = Value::Null;
            }
        }
    }
    /// Every session of the open folder, oldest first, numbered from 1.
    pub fn sessions(&self) -> Vec<SessionCard> {
        let mut tasks: Vec<&Value> = self.tasks.iter().collect();
        tasks.sort_by_key(|t| t["createdAt"].as_u64().unwrap_or(0));
        tasks.into_iter().enumerate().filter_map(|(i, t)| {
            let id = t["id"].as_str()?.to_string();
            let items = t["state"]["items"].as_array();
            // What it said or was told last, in a line.
            let now = items.into_iter().flatten().rev().filter(|i| matches!(i["kind"].as_str(), Some("text" | "notice"))).find_map(|i| i["text"].as_str()).and_then(|text| text.lines().find(|l| !l.trim().is_empty())).unwrap_or("").chars().take(160).collect();
            let tokens = &t["state"]["tokens"];
            Some(SessionCard {
                n: i + 1,
                title: t["title"].as_str().unwrap_or("작업").chars().take(60).collect(),
                kind: t["agent"]["kind"].as_str().unwrap_or("").to_string(),
                status: if self.pending.as_ref().is_some_and(|p| p["run"].as_str().is_some_and(|run| self.runs.get(run).is_some_and(|(owner, _)| *owner == id))) { "waiting".into() } else if self.busy.contains_key(&id) { "running".into() } else { t["state"]["status"].as_str().filter(|s| *s == "error").unwrap_or("idle").to_string() },
                profile: t["state"]["profile"]["name"].as_str().unwrap_or("").to_string(),
                copy: matches!(t["worktree"]["state"].as_str(), Some("open" | "applying" | "trying" | "new")),
                job: self.board.items.iter().find(|item| item.session == id && matches!(item.status.as_str(), "doing" | "review")).map(|item| item.title.chars().take(80).collect()).unwrap_or_default(),
                now,
                tokens: tokens["input"].as_u64().map(|input| (input, tokens["output"].as_u64().unwrap_or(0), tokens["cached"].as_u64().unwrap_or(0))),
                queued: t["state"]["queued"].as_array().map_or(0, Vec::len),
                chosen: self.chosen.contains(&id),
                id,
            })
        }).collect()
    }
    pub fn choose_session(&mut self, id: &str) {
        match self.chosen.iter().position(|c| c == id) {
            Some(i) => {
                self.chosen.remove(i);
            }
            None => self.chosen.push(id.to_string()),
        }
    }
    /// A line typed on the overview: to the sessions it names ("@2 …"), else to the chosen ones.
    /// A session that is working gets it after its turn. Says where it went.
    pub fn send_to_sessions(&mut self, text: String) -> Result<String, String> {
        let cards = self.sessions();
        let numbers: Vec<usize> = cards.iter().map(|c| c.n).collect();
        let chosen: Vec<usize> = cards.iter().filter(|c| c.chosen).map(|c| c.n).collect();
        let (to, text) = pado_board::rules::route(&text, &numbers, &chosen);
        if text.is_empty() {
            return Err("보낼 말을 적어 주세요".into());
        }
        if to.is_empty() {
            return Err("보낼 세션을 고르거나 @번호로 적어 주세요 (예: @2 테스트 돌려 줘)".into());
        }
        let (mut sent, mut waiting, mut failed) = (vec![], vec![], vec![]);
        for n in to {
            let Some(card) = cards.iter().find(|c| c.n == n) else { continue };
            match self.tell(&card.id, &text) {
                Ok(true) => waiting.push(format!("@{n}")),
                Ok(false) => sent.push(format!("@{n}")),
                Err(error) => failed.push(format!("@{n}: {error}")),
            }
        }
        if !failed.is_empty() {
            return Err(format!("보내지 못했어요. {}", failed.join(" / ")));
        }
        Ok(match (sent.is_empty(), waiting.is_empty()) {
            (false, true) => format!("{}에 보냈어요", sent.join(", ")),
            (true, false) => format!("{}은(는) 일하는 중이라 차례 뒤에 전해요", waiting.join(", ")),
            _ => format!("{}에 보냈고, {}은(는) 차례 뒤에 전해요", sent.join(", "), waiting.join(", ")),
        })
    }
    /// Sends to one session without leaving the one on screen. True when it was put in line
    /// behind the session's current turn instead.
    fn tell(&mut self, id: &str, text: &str) -> Result<bool, String> {
        if self.busy.contains_key(id) {
            if text.len() > 16000 {
                return Err("요청을 16000바이트 안으로 적어 주세요".into());
            }
            let task = self.tasks.iter_mut().find(|t| t["id"] == id).ok_or("세션이 없어요")?;
            let mut queue = task["state"]["queued"].as_array().cloned().unwrap_or_default();
            if queue.len() >= MAX_QUEUED {
                return Err(format!("기다리는 말이 이미 {MAX_QUEUED}개예요"));
            }
            queue.push(json!(text));
            task["state"]["queued"] = json!(queue);
            return Ok(true);
        }
        let shown = std::mem::replace(&mut self.selected, Some(id.to_string()));
        let sent = self.send(text.to_string());
        self.selected = shown;
        sent.map(|()| false)
    }
    pub fn clear_queue(&mut self, id: &str) {
        if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == id) {
            task["state"]["queued"] = Value::Null;
        }
    }
    /// A session's turn ended: the next thing waiting for it goes out. Not while the board is
    /// still judging its work (it may be sent back first), and not after an error.
    fn send_queued(&mut self, id: &str) {
        if self.busy.contains_key(id) || self.board.items.iter().any(|item| item.session == id && item.status == "doing") {
            return;
        }
        let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == id) else { return };
        if task["state"]["status"] == "error" {
            return;
        }
        let mut queue = task["state"]["queued"].as_array().cloned().unwrap_or_default();
        if queue.is_empty() {
            return;
        }
        let next = queue.remove(0);
        task["state"]["queued"] = if queue.is_empty() { Value::Null } else { json!(queue) };
        let shown = std::mem::replace(&mut self.selected, Some(id.to_string()));
        if let Err(error) = self.send(next.as_str().unwrap_or("").to_string()) {
            self.error = format!("기다리던 말을 보내지 못했어요. {error}");
        }
        self.selected = shown;
    }
    /// The files the leftover copies hold that were never brought in.
    pub fn leftover_files(&self) -> Vec<String> {
        self.leftovers.iter().filter(|(path, _)| places::in_copies(&*self.host, path)).flat_map(|(path, _)| pado_core::worktree::unapplied(path).unwrap_or_else(|_| vec!["(확인하지 못함)".into()])).collect()
    }
    /// Settles the copies earlier runs left behind: their work is brought into the open folder
    /// (uncommitted) and they go, or with `keep` false they just go. **Throwing work away is done
    /// only after the system's own dialog** (`Editor::drop_leftovers_dialog`).
    pub fn settle_leftovers(&mut self, keep: bool) -> Result<(), String> {
        let root = self.root.as_ref().ok_or("폴더를 먼저 열어 주세요")?.to_string_lossy().to_string();
        places::check_place(&*self.host, &self.places, &root)?;
        let copies = std::mem::take(&mut self.leftovers);
        let host = self.host.clone();
        std::thread::spawn(move || {
            let (mut files, mut conflicts, mut failed) = (0, vec![], vec![]);
            for (path, base) in copies {
                // Removing deletes the folder, so only ever one of the tasks' own copies.
                if !places::in_copies(&*host, &path) {
                    continue;
                }
                let brought = if keep { pado_core::worktree::apply(&root, &path, &base).map(|done| { files += done.files.len(); conflicts.extend(done.conflicts); }) } else { Ok(()) };
                // A copy whose work could not be brought in stays, to be tried again.
                if let Err(error) = brought.and_then(|()| pado_core::worktree::remove_copy(&*host, &root, &path, None)) {
                    failed.push(error);
                }
            }
            let (text, problem) = if !failed.is_empty() {
                (format!("일부를 처리하지 못했어요: {}", failed.join(" / ").chars().take(400).collect::<String>()), true)
            } else if !conflicts.is_empty() {
                (format!("{files}개 파일을 가져왔어요. 충돌 표시가 생긴 파일을 확인해 주세요: {}", conflicts.iter().take(20).cloned().collect::<Vec<_>>().join(", ")), true)
            } else if keep {
                (format!("{files}개 파일을 원래 폴더에 가져왔어요. 커밋은 하지 않았어요."), false)
            } else {
                ("지난 복사본을 지웠어요.".to_string(), false)
            };
            host.emit("native-leftovers", json!({"root": root, "text": text, "problem": problem, "again": !failed.is_empty()}));
        });
        Ok(())
    }
    /// A task's copy: (the open folder, the copy, where the next apply starts, where its agent works).
    fn copy_of(&self, id: &str) -> Result<(String, String, String, String), String> {
        let root = self.root.as_ref().ok_or("폴더를 먼저 열어 주세요")?.to_string_lossy().to_string();
        places::check_place(&*self.host, &self.places, &root)?;
        let task = self.tasks.iter().find(|t| t["id"] == id).ok_or("작업을 찾지 못했어요")?;
        let w = &task["worktree"];
        let (Some(path), Some(base)) = (w["path"].as_str(), w["base"].as_str()) else { return Err("이 작업에는 복사본이 없어요".into()) };
        // Applying reads it and removing deletes it, so only ever one of the tasks' own copies.
        if w["state"] != "open" || !places::in_copies(&*self.host, path) {
            return Err("이 작업의 복사본을 쓸 수 없어요".into());
        }
        Ok((root, path.into(), base.into(), task["agent"]["cwd"].as_str().unwrap_or(path).into()))
    }
    fn patch_copy(&mut self, id: &str, patch: Value) {
        let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == id) else { return };
        for (key, value) in patch.as_object().into_iter().flatten() {
            task["worktree"][key.as_str()] = value.clone();
        }
        let task = task.clone();
        if let Some(root) = self.root.as_ref() {
            if let Err(error) = save(&*self.host, &root.to_string_lossy(), &task) {
                self.error = error;
            }
        }
    }
    /// Brings what the task changed in its copy into the open folder, uncommitted. A file the
    /// folder changed meanwhile is merged; one that can't be gets conflict marks and is named.
    pub fn apply_copy(&mut self, id: &str) -> Result<(), String> {
        self.bring_copy(id, None)
    }
    /// `item`: the board item this closes, whose commit and copy are dealt with once it is in.
    fn bring_copy(&mut self, id: &str, item: Option<&str>) -> Result<(), String> {
        if self.busy.contains_key(id) {
            return Err("실행 중인 작업은 먼저 멈춰 주세요".into());
        }
        let (root, path, base, _) = self.copy_of(id)?;
        self.patch_copy(id, json!({"state": "applying", "result": null}));
        let (host, id, item) = (self.host.clone(), id.to_string(), item.map(str::to_string));
        std::thread::spawn(move || {
            let payload = match pado_core::worktree::apply(&root, &path, &base) {
                Ok(done) => json!({"task": id, "item": item, "files": done.files, "conflicts": done.conflicts, "base": done.base}),
                Err(error) => json!({"task": id, "item": item, "error": error}),
            };
            host.emit("native-copy-applied", payload);
        });
        Ok(())
    }
    /// The files deleting the task's copy would lose: changed there and not brought in since.
    pub fn copy_waiting(&self, id: &str) -> Vec<String> {
        match self.copy_of(id) {
            // If the copy can't be read, say there is something rather than lose it silently.
            Ok((_, path, ..)) => pado_core::worktree::unapplied(&path).unwrap_or_else(|_| vec!["(확인하지 못함)".into()]),
            Err(_) => vec![],
        }
    }
    /// Deletes the task's copy; its conversation stays. **When the copy holds changes that were
    /// not brought in, the caller has asked in the system's own dialog first**
    /// (`Editor::remove_copy_dialog`).
    pub fn remove_copy(&mut self, id: &str) -> Result<(), String> {
        if self.busy.contains_key(id) {
            return Err("실행 중인 작업은 먼저 멈춰 주세요".into());
        }
        let (root, path, _, cwd) = self.copy_of(id)?;
        // Changes nobody brought in go with the copy: that work was not wanted.
        let thrown = pado_core::worktree::unapplied(&path).is_ok_and(|waiting| !waiting.is_empty());
        pado_core::worktree::remove_copy(&*self.host, &root, &path, Some(&cwd))?;
        self.patch_copy(id, json!({"state": "removed", "result": null}));
        if thrown {
            self.note_direct(id, false, "discarded");
        }
        Ok(())
    }
    pub fn remove_task(&mut self, id: &str) -> Result<(), String> {
        if self.busy.contains_key(id) {
            return Err("실행 중인 작업은 먼저 멈춰 주세요".into());
        }
        if self.tasks.iter().any(|t| t["id"] == id && matches!(t["worktree"]["state"].as_str(), Some("open" | "applying" | "trying"))) {
            return Err("이 작업의 복사본이 남아 있어요. 먼저 가져오거나 복사본을 지워 주세요".into());
        }
        let root = self
            .root
            .as_ref()
            .ok_or("폴더 없음")?
            .to_string_lossy()
            .to_string();
        // Its questions are answered "no" and what it was told not to ask again is forgotten.
        pado_core::gate::close_space(&self.gate, id);
        pado_core::taskbrowser::close(&self.browsers, id);
        pado_core::taskstore::delete(&*self.host, &root, id)?;
        self.tasks.retain(|t| t["id"] != id);
        if self.selected.as_deref() == Some(id) {
            self.selected = None;
        }
        Ok(())
    }
    pub fn request_review(&mut self) {
        // Said plainly that it is about the task's last turn: the folder may well have other changes.
        const NO_TURN_CHANGES: &str = "이 작업의 마지막 차례에 바뀐 파일이 없어요";
        let Some(open) = self.root.clone() else {
            return;
        };
        let open_text = open.to_string_lossy().into_owned();
        // A task in a copy of its own is reviewed there: that is where its changes are. With no
        // task chosen there is no turn to show, only what the folder has not committed.
        let picked = self.active().map(|task| task_place(&*self.host, task, &open_text).map(|place| (task["id"].clone(), task["state"]["nativeSnapshot"].as_str().map(str::to_string), task["state"]["nativeSnapshotEnd"].as_str().map(str::to_string), PathBuf::from(place))));
        let (task_id, snapshot, ended, root) = match picked {
            Some(Ok(found)) => found,
            Some(Err(error)) => {
                self.error = error;
                return;
            }
            None => (Value::Null, None, None, open),
        };
        let host = self.host.clone();
        self.view = View::Review;
        std::thread::spawn(move || {
            let root_text = root.to_string_lossy().into_owned();
            // The files of the turn, so the folder's list below doesn't show them a second time.
            let mut turn: Vec<String> = vec![];
            let result = (|| -> Result<String, String> {
                if task_id.is_null() {
                    return Ok(String::new());
                }
                let snapshot=snapshot.ok_or("이 작업에는 네이티브 체크포인트가 없어요. 기존 기록은 원본 앱에서 검토해 주세요")?;
                let changes = pado_core::checkpoint::diff(&*host, &root_text, &snapshot)?;
                // With the folder on record as the turn left it, the turn's files are the ones it
                // changed. What changed only afterwards is not its, and what changed again
                // afterwards is marked.
                let (changes, later) = match &ended {
                    Some(ended) => {
                        let own: Vec<String> = pado_core::checkpoint::between(&*host, &root_text, &snapshot, ended)?.into_iter().map(|change| change.path).collect();
                        let later: Vec<String> = pado_core::checkpoint::diff(&*host, &root_text, ended)?.into_iter().map(|change| change.path).collect();
                        (changes.into_iter().filter(|change| own.contains(&change.path)).collect::<Vec<_>>(), later)
                    }
                    None => (changes, vec![]),
                };
                if changes.is_empty() {
                    return Ok(NO_TURN_CHANGES.into());
                }
                // Each changed file with its diff: the changed blocks with a few lines around them.
                let files: Vec<Value> = changes.iter().take(REVIEW_FILES).filter(|change| pado_core::places::inside(&root, &root.join(&change.path))).map(|change| {
                    let one = changed_texts(&*host, &root_text, &snapshot, std::slice::from_ref(change));
                    let diff = pado_board::check::diff_text(&one, REVIEW_DIFF);
                    json!({"path": change.path, "status": change.status, "later": later.contains(&change.path), "diff": diff.lines().filter(|l| !l.starts_with("--- ") && !l.starts_with("+++ ")).collect::<Vec<_>>().join("\n")})
                }).collect();
                turn = changes.iter().map(|change| change.path.clone()).collect();
                host.emit("native-review-files", json!({"id": task_id, "files": files}));
                Ok(format!("이 차례에 바뀐 파일 {}개{}", changes.len(), if changes.len() > REVIEW_FILES { format!(" · 앞의 {REVIEW_FILES}개만 보여요") } else { String::new() }))
            })();
            if result.is_err() || result.as_deref() == Ok(NO_TURN_CHANGES) || task_id.is_null() {
                host.emit("native-review-files", json!({"id": task_id, "files": []}));
            }
            // What the folder has not committed, apart from the turn's files. A folder that is
            // not a repository has nothing to say here.
            let (folder, others) = match pado_core::worktree::uncommitted(&root_text, REVIEW_FILES + turn.len()) {
                Ok((found, total)) => {
                    let files: Vec<Value> = found.iter().filter(|f| !turn.contains(&f.path) && pado_core::places::inside(&root, &root.join(&f.path))).take(REVIEW_FILES).map(|f| {
                        let after = if f.status == "D" { None } else { std::fs::read_to_string(root.join(&f.path)).ok().map(|t| t.chars().take(400_000).collect()) };
                        let one = [pado_board::check::Changed { path: f.path.clone(), before: f.before.clone(), after }];
                        let diff = pado_board::check::diff_text(&one, REVIEW_DIFF);
                        json!({"path": f.path, "status": f.status, "diff": diff.lines().filter(|l| !l.starts_with("--- ") && !l.starts_with("+++ ")).collect::<Vec<_>>().join("\n")})
                    }).collect();
                    (files, total.saturating_sub(found.iter().filter(|f| turn.contains(&f.path)).count()))
                }
                Err(_) => (vec![], 0),
            };
            host.emit("native-folder-changes", json!({"files": folder, "total": others}));
            host.emit(
                "native-review",
                json!({"id":task_id,"text":result.unwrap_or_else(|e|e)}),
            );
        });
    }
    /// Puts one file of the task's last turn back to how it was before the turn. **Two presses**:
    /// the first says so, the second does it. The folder as it was just before is kept, so the
    /// last one can be taken back (`undo_revert`). Not while the task is working.
    pub fn revert_file(&mut self, path: &str) -> Result<(), String> {
        let task = self.active().ok_or("작업을 먼저 골라 주세요")?;
        let id = task["id"].as_str().unwrap_or("").to_string();
        if self.busy.contains_key(&id) {
            return Err("일하는 중인 작업의 파일은 되돌릴 수 없어요. 먼저 멈춰 주세요".into());
        }
        if self.revert_armed.as_deref() != Some(path) {
            self.revert_armed = Some(path.to_string());
            return Ok(());
        }
        let snapshot = task["state"]["nativeSnapshot"].as_str().ok_or("이 작업에는 시작할 때의 기록이 없어요")?.to_string();
        let open = self.root.as_ref().ok_or("폴더를 먼저 열어 주세요")?.to_string_lossy().to_string();
        places::check_place(&*self.host, &self.places, &open)?;
        let place = task_place(&*self.host, task, &open)?;
        self.revert_armed = None;
        let undo = pado_core::checkpoint::restore_file(&*self.host, &place, &snapshot, path)?;
        self.revert_undo = Some((id, path.to_string(), undo));
        self.candidates_stale = true;
        self.request_review();
        Ok(())
    }
    /// Puts everything the task's last turn changed back to how it was before the turn: changed
    /// files get their old bytes, new ones go, deleted ones return. **Two presses**, like one
    /// file; the folder as it was just before is kept, so it can be taken back (`undo_revert`).
    /// Not while the task is working.
    pub fn revert_turn(&mut self) -> Result<(), String> {
        let task = self.active().ok_or("작업을 먼저 골라 주세요")?;
        let id = task["id"].as_str().unwrap_or("").to_string();
        if self.busy.contains_key(&id) {
            return Err("일하는 중인 작업은 되돌릴 수 없어요. 먼저 멈춰 주세요".into());
        }
        if self.revert_armed.as_deref() != Some("") {
            self.revert_armed = Some(String::new());
            return Ok(());
        }
        let snapshot = task["state"]["nativeSnapshot"].as_str().ok_or("이 작업에는 시작할 때의 기록이 없어요")?.to_string();
        let ended = task["state"]["nativeSnapshotEnd"].as_str().map(str::to_string);
        let open = self.root.as_ref().ok_or("폴더를 먼저 열어 주세요")?.to_string_lossy().to_string();
        places::check_place(&*self.host, &self.places, &open)?;
        let place = task_place(&*self.host, task, &open)?;
        self.revert_armed = None;
        // With the turn's end on record only its own files go back: what the user changed
        // elsewhere afterwards stays.
        let back = match ended.as_deref() {
            Some(ended) => {
                let own: Vec<String> = pado_core::checkpoint::between(&*self.host, &place, &snapshot, ended)?.into_iter().map(|change| change.path).collect();
                pado_core::checkpoint::restore_files(&*self.host, &place, &snapshot, &own)?
            }
            None => pado_core::checkpoint::restore(&*self.host, &place, &snapshot)?,
        };
        if !back.files.is_empty() {
            self.note_direct(&id, false, "reverted");
        }
        self.revert_undo = Some((id, String::new(), back.undo));
        self.candidates_stale = true;
        self.request_review();
        Ok(())
    }
    /// Takes the last file put back to how it was before that.
    pub fn undo_revert(&mut self) -> Result<(), String> {
        let (id, path, tree) = self.revert_undo.clone().ok_or("되돌린 것이 없어요")?;
        if self.selected.as_deref() != Some(id.as_str()) {
            return Err("되돌린 작업을 골라 주세요".into());
        }
        if self.busy.contains_key(&id) {
            return Err("일하는 중인 작업의 파일은 건드릴 수 없어요. 먼저 멈춰 주세요".into());
        }
        let open = self.root.as_ref().ok_or("폴더를 먼저 열어 주세요")?.to_string_lossy().to_string();
        let task = self.active().ok_or("작업을 찾지 못했어요")?;
        let place = task_place(&*self.host, task, &open)?;
        if path.is_empty() {
            pado_core::checkpoint::restore(&*self.host, &place, &tree)?;
        } else {
            pado_core::checkpoint::restore_file(&*self.host, &place, &tree, &path)?;
        }
        self.revert_undo = None;
        self.candidates_stale = true;
        self.request_review();
        Ok(())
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
        pado_core::memory::path(&dir, &note.id).ok_or_else(|| "메모 파일을 찾지 못했어요".into())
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
    /// The gate's questions waiting for the user, oldest first, each with the task it is about.
    pub fn gate_asks(&self) -> Vec<(pado_core::gate::Report, String)> {
        pado_core::gate::pending_all(&self.gate).into_iter().map(|report| {
            let title = self.tasks.iter().find(|t| t["id"].as_str() == report.space.as_deref()).and_then(|t| t["title"].as_str()).unwrap_or("작업").chars().take(40).collect();
            (report, title)
        }).collect()
    }
    /// The user's answer to one. `remember`: in that task, don't ask again about this on this site.
    pub fn gate_answer(&mut self, id: &str, allow: bool, remember: bool) -> Result<(), String> {
        pado_core::gate::answer(&*self.host, &self.gate, id, allow, remember)
    }
    pub fn gate_policy(&self) -> pado_core::gate::Policy {
        pado_core::gate::policy(&*self.host)
    }
    /// Changes when the gate asks and whether it blocks danger. Asking more or blocking just
    /// happens; `confirmed` says the user has just agreed, in the system's own dialog, to a
    /// change that asks less or no longer blocks.
    pub fn set_gate_policy(&mut self, next: pado_core::gate::Policy, confirmed: bool) -> Result<(), String> {
        if pado_core::gate::loosens(&self.gate_policy(), &next) && !confirmed {
            return Err("확인이 필요한 변경이에요".into());
        }
        pado_core::gate::policy_store(&*self.host, &next)
    }
    /// Whose request is waiting for an answer. With several tasks running at once, the card must
    /// say which one is asking: it is not always the one on screen.
    pub fn asking(&self) -> Option<Asking> {
        let request = self.pending.as_ref()?;
        let (id, _) = self.runs.get(request["run"].as_str()?)?;
        let task = self.tasks.iter().find(|t| t["id"] == id.as_str())?;
        let copy = task["worktree"]["path"].as_str().filter(|_| task["worktree"]["state"] != "removed").map(PathBuf::from);
        // The path the tool names, when it names one.
        let named = ["file_path", "path", "notebook_path"].into_iter().find_map(|key| request["input"][key].as_str()).map(PathBuf::from).filter(|p| p.is_absolute());
        Some(Asking {
            task: id.clone(),
            title: task["title"].as_str().unwrap_or("작업").chars().take(40).collect(),
            selected: self.selected.as_deref() == Some(id.as_str()),
            place: named.map(|path| path_place(&path, self.root.as_deref(), copy.as_deref())),
            behind: self.permissions.len(),
        })
    }
    pub fn permission(&mut self, allow: bool) -> Result<(), String> {
        let p = self.pending.take().ok_or("기다리는 권한 요청이 없어요")?;
        self.pending = self.permissions.pop_front();
        let run = p["run"].as_str().ok_or("작업 id 없음")?;
        // How long the question waited is kept with the task and left out of its working time.
        if let (Some(asked), Some((task_id, _))) = (p["asked"].as_u64(), self.runs.get(run)) {
            if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == task_id.as_str()) {
                let waited = task["state"]["waitedMs"].as_u64().unwrap_or(0) + now().saturating_sub(asked);
                task["state"]["waitedMs"] = json!(waited);
            }
        }
        // An ACP agent is answered with one of the options it offered.
        if !p["acp"].is_null() {
            return agent::send(&self.state, run, crate::acp::answer(&p["request_id"], &p["acp"], allow));
        }
        let response = if allow {
            json!({"behavior":"allow","updatedInput":p["input"]})
        } else {
            json!({"behavior":"deny","message":"사용자가 거부했어요"})
        };
        agent::send(&self.state,run,json!({"type":"control_response","response":{"subtype":"success","request_id":p["request_id"],"response":response}}).to_string())
    }
    fn library_at(&self) -> Result<(PathBuf, Vec<PathBuf>), String> {
        Ok((pado_core::library::dir(&*self.host)?, pado_core::library::skill_roots()?))
    }
    /// Reads the skills an agent wrote into the open folder's drafts folder and checks each one.
    /// Only plain folders and files are read (a link could point anywhere), and nothing is taken in.
    pub fn read_drafts(&mut self) {
        let Some(root) = self.root.clone() else {
            self.error = "폴더를 먼저 열어 주세요".into();
            return;
        };
        let mut found = vec![];
        if let Ok(read) = std::fs::read_dir(root.join(DRAFTS)) {
            for entry in read.flatten().take(50) {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !entry.file_type().is_ok_and(|t| t.is_dir()) || !pado_core::library::valid_name(&name) {
                    continue;
                }
                let file = entry.path().join("SKILL.md");
                let plain = std::fs::symlink_metadata(&file).is_ok_and(|m| m.is_file() && m.len() as usize <= pado_core::library::MAX_BYTES);
                let Some(md) = plain.then(|| std::fs::read_to_string(&file).ok()).flatten() else { continue };
                let checks = pado_core::skills::inspect(&[("SKILL.md".to_string(), md.clone())], None).into_iter().map(|c| (c.level, c.text)).collect();
                found.push(Draft { name, md, checks });
            }
        }
        found.sort_by(|a, b| a.name.cmp(&b.name));
        self.error = if found.is_empty() { format!("{DRAFTS} 에 만들어 둔 스킬이 아직 없어요") } else { String::new() };
        self.drafts = found;
    }
    /// Takes a checked draft into the library. A draft the check marked dangerous is refused; the
    /// shell asks the user in the system's own dialog before it calls this.
    pub fn take_draft(&mut self, name: &str) -> Result<(), String> {
        let draft = self.drafts.iter().find(|d| d.name == name).cloned().ok_or("그 초안을 찾지 못했어요")?;
        if draft.checks.iter().any(|(level, _)| level == "danger") {
            return Err("검사에서 위험 표시가 있어 등록하지 않아요. 초안을 고친 뒤 다시 읽어 주세요".into());
        }
        let (root, roots) = self.library_at()?;
        if root.join(name).exists() {
            return Err("같은 이름의 스킬이 이미 있어요".into());
        }
        pado_core::library::save(&root, &roots, name, &draft.md, None)?;
        self.drafts.retain(|d| d.name != name);
        self.reload_library();
        Ok(())
    }
    pub fn reload_library(&mut self) {
        match self.library_at().and_then(|(root, roots)| pado_core::library::list(&root, &roots)) {
            Ok(list) => self.library = list,
            Err(error) => self.error = error,
        }
    }
    /// Starts a skill from a template and says where its SKILL.md is, to open it.
    pub fn new_skill(&mut self, name: &str) -> Result<PathBuf, String> {
        let (root, roots) = self.library_at()?;
        let recording = self.naming_flow && self.recording_flow;
        let (name, about) = match recording {
            true => name.split_once("||").map(|(name, about)| (name.trim(), about.trim())).ok_or("이름 || 설명 꼴로 적어 주세요 (예: checkout || 장바구니에 담고 결제 화면까지 가요)")?,
            false => (name.trim(), ""),
        };
        if pado_core::library::valid_name(name) && root.join(name).exists() {
            return Err("같은 이름이 이미 있어요".into());
        }
        if recording {
            // What the gate saw the task's agent do in its browser; a secret field's value was
            // never kept there. The draft is opened for the user to check before any run.
            let task = self.selected.clone().ok_or("\"대화\"에서 작업을 하나 고른 뒤에 해 주세요. 그 작업의 브라우저 동작으로 만들어요")?;
            let steps = pado_core::gate::steps(&self.gate, &task);
            let draft = pado_core::flows::draft(name, about, &steps)?;
            pado_core::library::save(&root, &roots, name, &draft.skill_md, Some(&draft.flow_js))?;
            self.skill_note = format!("\"{name}\" 흐름을 만들었어요 ({}단계, 입력값 {}개). 초안이니 flow.js의 단계가 맞는지 확인한 뒤에 실행해 주세요.", steps.len().min(pado_core::flows::MAX_DRAFT_STEPS), draft.inputs.len() + 1);
        } else if self.naming_flow {
            let (md, js) = pado_core::library::flow_template(name);
            pado_core::library::save(&root, &roots, name, &md, Some(&js))?;
        } else {
            let first = if self.naming_role { pado_core::library::role_template(name) } else { pado_core::library::template(name) };
            pado_core::library::save(&root, &roots, name, &first, None)?;
        }
        self.reload_library();
        Ok(root.join(name).join("SKILL.md"))
    }
    /// Copies a procedure into the agents' skill folders, or takes Pado's copies back out.
    /// `force` writes over (or removes) a copy that was edited there: **only after the system's
    /// own dialog** (`Editor::export_skill`).
    pub fn export_skill(&mut self, name: &str, on: bool, force: bool) -> Result<(), String> {
        let (root, roots) = self.library_at()?;
        if !force && self.library.iter().any(|p| p.name == name && p.changed_outside) {
            return Err("에이전트 폴더의 사본이 바깥에서 고쳐졌어요".into());
        }
        let done = pado_core::library::export(&root, &roots, name, on, force);
        self.reload_library();
        done.map_err(|e| if e == "changed" { "에이전트 폴더의 사본이 바깥에서 고쳐졌어요".into() } else { e })
    }
    /// Brings back the version before this one, as a new version: nothing is lost by it.
    pub fn rollback_skill(&mut self, name: &str) -> Result<(), String> {
        let (root, _) = self.library_at()?;
        let last = pado_core::library::versions(&root, name)?.last().copied().ok_or("이전 버전이 없어요")?;
        self.rollback_skill_to(name, last)
    }
    /// Brings back any earlier version, as a new version: nothing is lost by it.
    pub fn rollback_skill_to(&mut self, name: &str, version: u32) -> Result<(), String> {
        let (root, roots) = self.library_at()?;
        pado_core::library::rollback(&root, &roots, name, version)?;
        self.skill_compare = None;
        self.reload_library();
        Ok(())
    }
    /// Sets an earlier version (the latest one kept, when none is named) against what the
    /// procedure holds now.
    pub fn compare_skill(&mut self, name: &str, version: Option<u32>) -> Result<(), String> {
        let (root, _) = self.library_at()?;
        let versions = pado_core::library::versions(&root, name)?;
        let version = version.or(versions.last().copied()).ok_or("이전 버전이 없어요")?;
        let diff = pado_core::library::compare(&root, name, version)?;
        self.skill_compare = Some(SkillCompare { name: name.into(), version, versions, diff });
        Ok(())
    }
    /// Writes the chosen procedures as a pack others can install (`library::pack_into`): a new
    /// folder under Documents\\Pado\\packs, never over one that is there. `text` is the pack's
    /// name, and after " || " what it is. Says where its README is, to open it.
    pub fn pack_skills(&mut self, text: &str) -> Result<PathBuf, String> {
        let (root, _) = self.library_at()?;
        let (name, about) = text.split_once("||").unwrap_or((text, ""));
        let (name, about) = (name.trim(), about.trim());
        if !pado_core::library::valid_name(name) {
            return Err("팩 이름은 영문, 숫자, -, _만 쓸 수 있어요".into());
        }
        let about = if about.is_empty() { format!("{name} 절차 모음") } else { about.chars().take(300).collect() };
        let dest = pado_core::library::packs_dir()?.join(name);
        pado_core::library::pack_into(&root, &self.pack_picked, name, &about, &dest)?;
        self.skill_note = format!("절차 {}개를 {}에 팩으로 내보냈어요. GitHub에 올리는 것과 라이선스는 직접 해 주세요(README에 적어 뒀어요).", self.pack_picked.len(), dest.display());
        self.packing = false;
        self.pack_picked.clear();
        Ok(dest.join("README.md"))
    }
    /// Looks where a skill was taken from for something newer. What is newer comes up as a skill
    /// to check, with what it would change; nothing is written by this.
    pub fn check_skill_update(&mut self, name: &str) -> Result<(), String> {
        let (root, _) = self.library_at()?;
        let origin = pado_core::library::origin(&root, name).ok_or("이 절차를 가져온 곳을 알 수 없어요")?;
        let name = name.to_string();
        self.skill_note.clear();
        self.skill_work(format!("{name}의 새 버전을 확인하는 중…"), move || {
            let found = crate::skillfetch::find(&origin.repo)?.into_iter().find(|f| f.dir == origin.dir).ok_or("저장소에 이 스킬의 폴더가 이제 없어요.")?;
            // Fetched even when the repository hasn't moved: what is here may have been edited or
            // rolled back since, and then the same commit is still a change.
            let moved = found.commit != origin.commit;
            let mut newer = crate::skillfetch::review(&found)?;
            // It comes in under the name it has here, whatever it calls itself now.
            newer.name = name.clone();
            if pado_core::library::diff_with(&root, &newer).is_empty() {
                return Ok(SkillStage::Done(format!("{name}: {}", if moved { "저장소는 바뀌었지만 이 스킬은 지금 내용과 같아요." } else { "가져온 그대로이고, 저장소도 바뀌지 않았어요." })));
            }
            Ok(SkillStage::Review(Box::new(newer)))
        });
        Ok(())
    }
    /// Deletes a procedure, its versions and Pado's copies. **Called after the system's own
    /// dialog** (`Editor::delete_skill_dialog`): none of it comes back.
    pub fn delete_skill(&mut self, name: &str) -> Result<(), String> {
        let (root, roots) = self.library_at()?;
        let done = pado_core::library::delete(&root, &roots, name);
        self.reload_library();
        done
    }
    /// Looks for skills under a GitHub address. One alone is fetched and checked right away;
    /// several are listed to choose from. Nothing is written by this.
    pub fn find_skill(&mut self, address: &str) -> Result<(), String> {
        let address = address.trim().to_string();
        pado_core::skills::parse_github(&address)?;
        self.skill_note.clear();
        self.skill_work("저장소에서 스킬을 찾는 중…".into(), move || {
            let found = crate::skillfetch::find(&address)?;
            match found.len() {
                0 => Err("이 주소에서 SKILL.md가 있는 폴더를 찾지 못했어요.".into()),
                1 => crate::skillfetch::review(&found[0]).map(|c| SkillStage::Review(Box::new(c))),
                _ => Ok(SkillStage::Choose(found)),
            }
        });
        Ok(())
    }
    /// Asks npm and PyPI whether the packages the registered servers are pinned to have a newer
    /// release. Changes nothing: a newer one is offered, and taking it is a registration.
    pub fn check_mcp_updates(&mut self) {
        let pinned: Vec<(pado_core::registry::McpServer, pado_core::market::Pinned)> = self.mcp.iter().filter_map(|m| pado_core::market::pinned(m).map(|p| (m.clone(), p))).collect();
        let total = self.mcp.len();
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut newer, mut failed) = (vec![], vec![]);
            for (server, p) in &pinned {
                match crate::skillfetch::latest(p) {
                    Ok(to) if to != p.version => newer.push(McpUpdate { id: server.id.clone(), name: server.name.clone(), package: p.package.clone(), from: p.version.clone(), to }),
                    Ok(_) => {}
                    Err(error) => failed.push(format!("{} ({error})", server.name)),
                }
            }
            let mut note = if pinned.is_empty() { "버전을 고정해 등록한 npx·uvx 서버가 없어요.".to_string() } else if newer.is_empty() { format!("확인한 {}개가 모두 최신이에요.", pinned.len() - failed.len()) } else { format!("새 버전이 있는 서버 {}개.", newer.len()) };
            if total > pinned.len() && !pinned.is_empty() {
                note.push_str(&format!(" 직접 적은 명령이나 원격 서버 {}개는 확인하지 않아요.", total - pinned.len()));
            }
            if !failed.is_empty() {
                note.push_str(&format!(" 확인하지 못한 것: {}", failed.join(", ")));
            }
            let _ = send.send((newer, note));
        });
        self.mcp_updates_rx = Some(receive);
        self.mcp_updates = McpUpdates::Checking;
    }
    /// What registering a server at a newer version would run, with the lines a confirmation shows.
    pub fn mcp_update_plan(&self, id: &str, to: &str) -> Result<(pado_core::registry::NewMcp, Vec<String>), String> {
        let server = self.mcp.iter().find(|m| m.id == id).ok_or("그 서버가 목록에 없어요")?;
        let p = pado_core::market::pinned(server).ok_or("버전을 고정한 패키지가 아니에요")?;
        let new = pado_core::market::at_version(server, &p, to)?;
        let (_, checked, lines) = pado_core::registry::check_new(vec![], vec![new])?;
        Ok((checked.into_iter().next().ok_or("등록할 명령이 없어요")?, lines))
    }
    /// Registers the newer version and then takes the old entry off, its secrets carried over.
    /// **Called after the system's own dialog showed the new command** (`Editor::mcp_update_dialog`).
    pub fn update_mcp(&mut self, id: &str, new: pado_core::registry::NewMcp) -> Result<(), String> {
        let (agents, mcp, _) = pado_core::registry::check_new(vec![], vec![new])?;
        pado_core::registry::add_confirmed(&*self.host, agents, mcp)?;
        self.mcp = pado_core::registry::remove(&*self.host, id)?.mcp;
        if let McpUpdates::Found(list, _) = &mut self.mcp_updates {
            list.retain(|u| u.id != id);
        }
        Ok(())
    }
    /// Whether running a flow would first download the runner's playwright-core.
    pub fn flow_needs_download(&self) -> bool {
        pado_core::flows::runner_dir(&*self.host).is_ok_and(|dir| !pado_core::flows::installed(&dir))
    }
    /// The line a flow's run starts from (the inputs its SKILL.md lists, with the values
    /// recorded), and which of them are secret.
    pub fn flow_input_line(&self, name: &str) -> (String, Vec<String>) {
        let inputs = self.library_at().and_then(|(root, _)| pado_core::library::read(&root, name, None)).map(|content| pado_core::flows::inputs(&content.skill_md)).unwrap_or_default();
        (pado_core::flows::input_line(&inputs), inputs.into_iter().filter(|i| i.secret).map(|i| i.name).collect())
    }
    /// Runs a flow in the browser of the task on screen, with the input typed (`name=value`).
    /// Its acting steps go through the gate, whose questions wait in that task. `download` says
    /// the runner may be installed first: **only after the system's own dialog**
    /// (`Editor::mcp_submit`) when it isn't there yet.
    pub fn run_flow(&mut self, name: &str, input: &str, download: bool) -> Result<(), String> {
        if self.flow_run.as_ref().is_some_and(|run| run.done.is_none()) {
            return Err("흐름이 이미 돌고 있어요. 끝난 뒤에 다시 해 주세요".into());
        }
        let task = self.selected.clone().ok_or("흐름은 작업의 브라우저에서 돌려요. \"대화\"에서 작업을 하나 고른 뒤 실행해 주세요")?;
        let (library, _) = self.library_at()?;
        let flow = pado_core::flows::flow_file(&library, name)?;
        let input = pado_core::flows::parse_input(input)?;
        let dir = pado_core::flows::runner_dir(&*self.host)?;
        if !download && !pado_core::flows::installed(&dir) {
            return Err("흐름 실행기를 먼저 내려받아야 해요".into());
        }
        let (host, gate, browsers, unwatched) = (self.host.clone(), self.gate.clone(), self.browsers.clone(), self.flow_unwatched);
        self.flow_run = Some(FlowRun { name: if unwatched { format!("{name} (보지 않고)") } else { name.into() }, steps: vec![], done: None });
        std::thread::spawn(move || {
            let done = (|| -> Result<Value, String> {
                let script = pado_core::flows::ensure_runner(&dir)?;
                // Unwatched: a light browser of the task's own (no window, no logins, no images),
                // gone when the run ends. The gate's questions still wait in the task.
                let light = if unwatched { Some(pado_core::taskbrowser::light(&*host, &task)?) } else { None };
                let cdp_port = match &light {
                    Some(light) => light.port,
                    None => pado_core::taskbrowser::ensure(&*host, &browsers, &task)?,
                };
                let way_in = pado_core::gate::ensure(host.clone(), &gate)?;
                pado_core::flows::run(pado_core::flows::Run { script: &script, flow: &flow, cdp_port, page_url: "", space: &task, gate: way_in, input }, |step| host.emit("native-flow", json!({"step": step})))
            })();
            host.emit("native-flow", json!({"done": done.as_ref().ok(), "error": done.as_ref().err()}));
        });
        Ok(())
    }
    /// Looks for MCP servers in the official registry. Nothing is registered by this.
    pub fn search_mcp(&mut self, query: &str) -> Result<(), String> {
        let query = query.trim().to_string();
        if query.is_empty() {
            return Err("찾을 말을 적어 주세요 (예: github, postgres)".into());
        }
        let (send, receive) = std::sync::mpsc::channel();
        self.mcp_search = McpSearch::Loading(format!("\"{}\" 찾는 중…", query.chars().take(40).collect::<String>()));
        let markets = self.markets.clone();
        std::thread::spawn(move || {
            // The servers the marketplaces' plugins carry, then the registry's. A marketplace
            // that can't be read is passed over here; looking for skills says which.
            let mut found: Vec<pado_core::market::Offer> = markets.iter().filter_map(|repo| crate::skillfetch::marketplace(repo, false).ok()).flat_map(|listing| listing.servers).filter(|offer| pado_core::market::offer_answers(offer, &query)).collect();
            let _ = send.send(crate::skillfetch::registry(&query).map(|listed| {
                found.extend(listed);
                found
            }));
        });
        self.mcp_rx = Some(receive);
        Ok(())
    }
    pub fn drop_mcp_search(&mut self) {
        self.mcp_rx = None;
        self.mcp_search = McpSearch::Idle;
    }
    /// What a server found still needs, said so the user can add it to the line.
    pub fn needs_lines(needs: &[pado_core::market::Need]) -> Vec<String> {
        needs.iter().map(|n| {
            let how = match (n.kind, n.secret) {
                ("arg", _) => format!("명령 끝(\" || \" 앞)에 {}", n.name),
                ("header", true) | ("env", true) => format!("줄 끝에 \" || secret {}=값\"", n.name),
                _ => format!("줄 끝에 \" || {}=값\"", n.name),
            };
            let about = if n.about.is_empty() { String::new() } else { format!(" · {}", n.about) };
            format!("{}{how}{about}", if n.required { "꼭: " } else { "필요하면: " })
        }).collect()
    }
    /// Looks for skills: Pado's suggestions that match, then GitHub repositories tagged as agent
    /// skills. With no words, the suggestions alone, without asking GitHub.
    pub fn search_skills(&mut self, query: &str, with_markets: bool) {
        let query = query.trim().to_string();
        self.skill_note.clear();
        if query.is_empty() && !with_markets {
            self.skill_rx = None;
            self.skill_stage = SkillStage::Results(pado_core::skills::picks(""));
            return;
        }
        let markets = self.markets.clone();
        let host = self.host.clone();
        self.skill_work(if query.is_empty() { "마켓플레이스를 읽는 중…".to_string() } else { format!("\"{}\" 찾는 중…", query.chars().take(40).collect::<String>()) }, move || {
            let mut found = pado_core::skills::picks(&query);
            // A marketplace that can't be read doesn't hide the others; it is said in a line.
            let mut missed = Vec::new();
            for repo in &markets {
                match crate::skillfetch::marketplace(repo, false) {
                    Ok(listed) => found.extend(listed.skills.into_iter().filter(|hit| pado_core::skills::answers(hit, &query))),
                    Err(error) => missed.push(format!("{repo} ({error})")),
                }
            }
            if !query.is_empty() {
                match crate::skillfetch::search(&query) {
                    Ok(repos) => found.extend(repos),
                    Err(error) => missed.push(format!("GitHub 검색 ({error})")),
                }
            }
            if !missed.is_empty() {
                host.emit("native-skill-note", json!({"note": format!("읽지 못한 곳: {}", missed.join(", "))}));
            }
            Ok(SkillStage::Results(found))
        });
    }
    fn keep_markets(&mut self) -> Result<(), String> {
        pado_core::appstate::set(&*self.host, MARKETS_KEY.into(), json!(self.markets))
    }
    /// Adds a marketplace by its GitHub address, once it has been read and lists something.
    pub fn add_market(&mut self, address: &str) -> Result<(), String> {
        let repo = pado_core::skills::parse_github(address)?.repo;
        if self.markets.iter().any(|m| m.eq_ignore_ascii_case(&repo)) {
            return Err("이미 있는 출처예요".into());
        }
        if self.markets.len() >= pado_core::skills::MAX_MARKETS {
            return Err(format!("출처는 {}곳까지 둬요. 쓰지 않는 것을 빼 주세요", pado_core::skills::MAX_MARKETS));
        }
        self.skill_note.clear();
        let host = self.host.clone();
        self.skill_work(format!("{repo}을(를) 읽는 중…"), move || {
            let listed = crate::skillfetch::marketplace(&repo, true)?.skills;
            if listed.is_empty() {
                return Err("이 저장소의 marketplace.json에서 스킬을 찾지 못했어요.".into());
            }
            host.emit("native-market-added", json!({"repo": repo}));
            Ok(SkillStage::Results(listed))
        });
        Ok(())
    }
    pub fn remove_market(&mut self, repo: &str) {
        self.markets.retain(|m| m != repo);
        if let Err(error) = self.keep_markets() {
            self.error = error;
        }
    }
    /// Opens something found: a suggestion is fetched and checked; a repository is looked through.
    pub fn open_hit(&mut self, hit: pado_core::skills::Hit) -> Result<(), String> {
        let Some(dir) = hit.dir else { return self.find_skill(&hit.repo) };
        self.skill_note.clear();
        self.skill_work(format!("{} 받아서 검사하는 중…", hit.title), move || {
            let found = crate::skillfetch::find(&hit.repo)?.into_iter().find(|f| f.dir == dir).ok_or("저장소에 이 스킬의 폴더가 이제 없어요.")?;
            crate::skillfetch::review(&found).map(|c| SkillStage::Review(Box::new(c)))
        });
        Ok(())
    }
    /// Fetches one of the skills found into memory and checks it.
    pub fn review_skill(&mut self, found: pado_core::skills::Found) {
        self.skill_work(format!("{} 받아서 검사하는 중…", found.name), move || crate::skillfetch::review(&found).map(|c| SkillStage::Review(Box::new(c))));
    }
    fn skill_work(&mut self, text: String, work: impl FnOnce() -> Result<SkillStage, String> + Send + 'static) {
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(work());
        });
        self.skill_rx = Some(receive);
        self.skill_stage = SkillStage::Loading(text);
    }
    /// Lets go of the skill being looked at; what was fetched is only in memory and goes with it.
    pub fn drop_skill(&mut self) {
        self.skill_rx = None;
        self.skill_stage = SkillStage::Idle;
    }
    /// Keeps the skill on screen in the library (`library::import`), and notes it in the gate's
    /// log with the check the user saw. **Only from the button under that check.** The agents'
    /// folders get it only when the user turns "에이전트에게 보이기" on.
    pub fn import_skill(&mut self) -> Result<(), String> {
        let SkillStage::Review(c) = &self.skill_stage else { return Ok(()) };
        let (root, roots) = self.library_at()?;
        let kept = pado_core::library::import(&root, &roots, c, now())?;
        let findings = c.checks.iter().map(|k| pado_core::gate::Finding {
            level: match k.level.as_str() { "danger" => pado_core::gate::Level::Danger, "warn" => pado_core::gate::Level::Warn, "info" => pado_core::gate::Level::Info, _ => pado_core::gate::Level::Ok },
            rule: "skill-check".into(),
            text: k.text.clone(),
        }).collect();
        pado_core::gate::report(&*self.host, "skill".into(), format!("{} 가져오기", c.name), c.source.clone(), None, findings);
        self.skill_note = format!("{}을(를) 라이브러리에 가져왔어요.{} \"에이전트에게 보이기\"를 켜면 에이전트가 써요.", c.name, if kept > 0 { " 전에 있던 내용은 이전 버전으로 남겼어요." } else { "" });
        self.skill_stage = SkillStage::Idle;
        self.reload_library();
        Ok(())
    }
    /// Registers an MCP server every agent run is handed from then on. **The caller has already
    /// had the user confirm the exact command in the system's own dialog** (`Editor::mcp_submit`).
    pub fn add_mcp(&mut self, new: pado_core::registry::NewMcp) -> Result<(), String> {
        let (agents, mcp, _) = pado_core::registry::check_new(vec![], vec![new])?;
        self.mcp = pado_core::registry::add_confirmed(&*self.host, agents, mcp)?.mcp;
        Ok(())
    }
    /// Registers an ACP agent of the user's own: a command that speaks ACP on its standard input
    /// and output. **The caller has already had the user confirm the exact command in the
    /// system's own dialog** (`Editor::mcp_submit`): it is run whenever a task is given to it.
    pub fn add_agent(&mut self, new: pado_core::registry::NewAgent) -> Result<(), String> {
        let (agents, mcp, _) = pado_core::registry::check_new(vec![new], vec![])?;
        let registered = pado_core::registry::add_confirmed(&*self.host, agents, mcp)?;
        self.sync_agents(registered.custom);
        Ok(())
    }
    /// Takes a registered agent off the list. Its tasks stay and can be read; they can't go on.
    pub fn remove_agent(&mut self, id: &str) -> Result<(), String> {
        if !crate::acp::custom_ids().iter().any(|known| known == id) {
            return Err("직접 등록한 에이전트만 지울 수 있어요".into());
        }
        if self.tasks.iter().any(|t| t["agent"]["kind"] == id && t["id"].as_str().is_some_and(|task| self.busy.contains_key(task))) {
            return Err("이 에이전트가 일하는 중이에요. 먼저 멈춰 주세요".into());
        }
        let registered = pado_core::registry::remove(&*self.host, id)?;
        self.sync_agents(registered.custom);
        if self.agent == id {
            self.choose_agent("codex");
        }
        Ok(())
    }
    fn sync_agents(&mut self, custom: Vec<pado_core::registry::CustomAgent>) {
        crate::acp::set_custom(custom.into_iter().map(|a| (a.id, a.label, a.command)).collect());
        self.installed = installed_agents();
    }
    /// Off: still listed, no longer handed to agents. Runs nothing new, so nothing is asked.
    pub fn set_mcp(&mut self, id: &str, on: bool) -> Result<(), String> {
        self.mcp = pado_core::registry::set_enabled(&*self.host, id, on)?.mcp;
        Ok(())
    }
    /// Takes a server off the list, with the secret values stored for it. **Called after the
    /// system's own dialog** (`Editor::remove_mcp_dialog`): those values do not come back.
    pub fn remove_mcp(&mut self, id: &str) -> Result<(), String> {
        self.mcp = pado_core::registry::remove(&*self.host, id)?.mcp;
        Ok(())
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
    /// One replaceable in-memory report; stale board/root results are discarded.
    pub fn check_plan(&mut self, assign: Option<String>) -> Result<(), String> {
        if self.plan_pending { return Err("계획을 검사하는 중이에요. 잠시 뒤 넘겨 주세요".into()); }
        let root = self.root.clone().ok_or("폴더 없음")?;
        let board = recast::<_, pado_board::Board>(&self.board)?;
        let stamp = format!("{}:{}", root.display(), serde_json::to_string(&self.board).unwrap());
        let (index, host) = (self.index.clone(), self.host.clone());
        self.plan_pending = true;
        std::thread::spawn(move || {
            let result = index.with_index(&root, |index| {
                let problems = pado_board::plan::check(&board, &pado_index::board::facts(index, &board));
                let code = assign.as_ref().and_then(|id| board.item(id)).map(|item| pado_index::board::packet(index, &item.files, &format!("{} {}", item.title, item.goal))).unwrap_or_default();
                let stop = assign.as_ref().and_then(|id| plan_stop(&problems, id));
                json!({"problems": problems, "code": code, "stop": stop})
            });
            host.emit("native-plan-check", json!({"stamp":stamp,"assign":assign,"result":result.as_ref().ok(),"error":result.as_ref().err()}));
        });
        Ok(())
    }
    pub fn plan_goal(&mut self, goal: String) -> Result<(), String> {
        if self.planning.is_some() { return Err("계획을 기다리는 중이에요".into()); }
        if goal.trim().is_empty() || goal.len() > 8192 { return Err("목표는 1~8192바이트로 적어 주세요".into()); }
        let root = self.root.clone().ok_or("폴더 없음")?;
        let (index, host) = (self.index.clone(), self.host.clone());
        let token = format!("brief-{}", now());
        self.planning = Some(token.clone());
        std::thread::spawn(move || {
            let result = index.with_index(&root, |index| pado_index::board::plan_brief(index, &format!("native-{}", now()), &goal));
            host.emit("native-plan-brief", json!({"root":root,"token":token,"goal":goal,"brief":result.as_ref().ok(),"error":result.as_ref().err()}));
        });
        Ok(())
    }
    pub fn add_contract(&mut self, n: usize) -> Result<(), String> {
        let stamp = self.root.as_ref().map(|root| format!("{}:{}", root.display(), serde_json::to_string(&self.board).unwrap())).unwrap_or_default();
        if stamp != self.plan_stamp { return Err("작업판이 바뀌었어요. 계획을 다시 검사해 주세요".into()); }
        let problem = self.plan_problems.get(n).ok_or("계획을 다시 검사해 주세요")?;
        let contract = &problem["contract"];
        if contract.is_null() || self.board.items.len() >= 200 { return Err("선언 일을 만들 수 없어요 (최대 200개)".into()); }
        let ids: Vec<String> = serde_json::from_value(problem["items"].clone()).map_err(|e| e.to_string())?;
        if ids.iter().any(|id| !self.board.items.iter().any(|i| &i.id == id && i.status == "todo")) { return Err("이미 시작한 일은 기다리게 할 수 없어요".into()); }
        let id = format!("contract-{}", now());
        let item = board::Item { id: id.clone(), title: contract["title"].as_str().unwrap_or("").into(), goal: contract["goal"].as_str().unwrap_or("").into(), files: serde_json::from_value(contract["files"].clone()).unwrap_or_default(), tests: true, output: "정한 선언의 목록".into(), status: "todo".into(), ..Default::default() };
        for other in self.board.items.iter_mut().filter(|i| ids.contains(&i.id)) { other.after.push(id.clone()); }
        self.board.items.insert(0, item);
        self.save_board()
    }
    pub fn decide(&mut self, id: &str) -> Result<(), String> {
        let item = self.board.items.iter_mut().find(|i| i.id == id && i.status == "todo").ok_or("시작 전의 일이 없어요")?;
        item.decision = false;
        self.save_board()
    }
    pub fn refresh_profiles(&mut self) {
        if self.profiles_loading { return; }
        self.profiles_loading = true;
        let host = self.host.clone();
        std::thread::spawn(move || {
            let result = pado_core::profiles::load_checked(&*host).map(|mut list| { for p in &mut list { p.env.iter_mut().for_each(|v| v.value.clear()); } list });
            host.emit("native-profiles", json!({"profiles":result.as_ref().ok(),"error":result.as_ref().err()}));
        });
    }
    /// Keeps one provider setting ("fim", "edit": an address; "model": a name) and puts it to use.
    /// An empty value turns it off. **An address that is not on this computer is kept only after
    /// the system's own dialog** (`Editor::settings_submit`): code goes to it.
    pub fn set_ai(&mut self, field: &str, value: &str) -> Result<(), String> {
        let value = value.trim();
        let kept = match field {
            "fim" | "edit" if !value.is_empty() => crate::ai::checked_url(value)?.0,
            "model" => value.chars().take(200).collect(),
            _ => String::new(),
        };
        let mut provider = crate::ai::provider();
        let key = match field {
            "fim" => { provider.fim_url = kept.clone(); "pado.ai.fim_url" }
            "edit" => { provider.edit_url = kept.clone(); "pado.ai.edit_url" }
            "model" => { provider.edit_model = kept.clone(); "pado.ai.edit_model" }
            _ => return Err("알 수 없는 설정이에요".into()),
        };
        pado_core::appstate::set(&*self.host, key.into(), if kept.is_empty() { Value::Null } else { json!(kept) })?;
        crate::ai::set_provider(provider);
        Ok(())
    }
    /// Chooses the shell new terminals start, and keeps the choice for the next run.
    pub fn choose_shell(&mut self, id: &str) {
        self.shell = id.to_string();
        if let Err(error) = pado_core::appstate::set(&*self.host, SHELL_KEY.into(), json!(id)) {
            self.error = error;
        }
    }
    /// Steps through ready providers in the model picker (`delta` = -1 or +1).
    pub fn step_picker_agent(&mut self, delta: isize) {
        let ready: Vec<String> = self.installed.iter().filter(|(_, ok)| *ok).map(|(id, _)| id.clone()).collect();
        if ready.is_empty() {
            return;
        }
        let cur = ready.iter().position(|id| id == &self.agent).unwrap_or(0) as isize;
        let next = &ready[(cur + delta).rem_euclid(ready.len() as isize) as usize];
        self.choose_agent(next);
    }
    /// Steps through models (or Codex effort levels) for the active provider in the model picker.
    pub fn step_picker_model(&mut self, delta: isize) {
        if self.agent == "codex" {
            let levels = ["", "low", "medium", "high"];
            let cur_val = self.agent_effort.get("codex").map(String::as_str).unwrap_or("");
            let cur = levels.iter().position(|&v| v == cur_val).unwrap_or(0) as isize;
            let next = levels[(cur + delta).rem_euclid(levels.len() as isize) as usize];
            self.choose_effort("codex", next);
            return;
        }
        let mut choices: Vec<String> = vec![String::new()];
        if self.agent == "claude" {
            choices.extend(["opus", "sonnet", "haiku"].map(str::to_string));
        } else if let Some(list) = self.agent_models.get(&self.agent) {
            choices.extend(list.iter().map(|(id, _)| id.clone()));
        }
        if choices.len() <= 1 {
            return;
        }
        let cur_val = self.agent_model.get(&self.agent).map(String::as_str).unwrap_or("");
        let cur = choices.iter().position(|v| v == cur_val).unwrap_or(0) as isize;
        let next = choices[(cur + delta).rem_euclid(choices.len() as isize) as usize].clone();
        let kind = self.agent.clone();
        self.choose_model(&kind, &next);
    }
    /// Chooses the agent new tasks start with, and keeps the choice for the next run.
    pub fn choose_agent(&mut self, kind: &str) {
        self.agent = kind.to_string();
        if let Err(error) = pado_core::appstate::set(&*self.host, AGENT_KEY.into(), json!(kind)) {
            self.error = error;
        }
    }
    /// Chooses the model new tasks with this agent ask for ("" leaves it to the agent), and keeps
    /// the choice for the next run. A profile's own model comes before this one.
    pub fn choose_model(&mut self, kind: &str, model: &str) {
        let kept = if model.is_empty() { self.agent_model.remove(kind); Value::Null } else { self.agent_model.insert(kind.into(), model.into()); json!(model) };
        if let Err(error) = pado_core::appstate::set(&*self.host, format!("{MODEL_KEY}{kind}"), kept) {
            self.error = error;
        }
    }
    /// Chooses how hard Codex thinks for new tasks ("" leaves it to the CLI), and keeps the choice.
    pub fn choose_effort(&mut self, kind: &str, effort: &str) {
        let kept = if effort.is_empty() { self.agent_effort.remove(kind); Value::Null } else { self.agent_effort.insert(kind.into(), effort.into()); json!(effort) };
        if let Err(error) = pado_core::appstate::set(&*self.host, format!("{EFFORT_KEY}{kind}"), kept) {
            self.error = error;
        }
    }
    /// Asks an agent what models it offers: its program is started, a conversation is opened and
    /// nothing is asked of it, and the program is ended. Up to 20 seconds.
    /// Fetches the desktop tool and puts it in place, off the UI thread; says how it went as
    /// `native-desktop-fetch`. Only after the user said yes in the system's own dialog.
    pub fn fetch_desktop(&mut self) {
        if self.desktop_fetching {
            return;
        }
        self.desktop_fetching = true;
        let host = self.host.clone();
        std::thread::spawn(move || {
            // A test may point at its own copy; what is put in place is still checked against the release.
            let url = std::env::var("PADO_CUA_DRIVER_URL").ok().filter(|u| u.starts_with("http")).unwrap_or_else(|| pado_core::desktop::RELEASE_URL.to_string());
            let done = fetch_release(&url).and_then(|zip| pado_core::desktop::install(&*host, &zip));
            host.emit("native-desktop-fetch", json!({"error": done.err()}));
        });
    }

    pub fn read_agent_models(&mut self, kind: &str) -> Result<(), String> {
        let (program, args) = crate::acp::program(kind).ok_or("이 에이전트는 모델 목록을 알려 주지 않아요")?;
        let exe = agent_exe(&program).ok_or(format!("{} CLI를 먼저 설치하고 로그인해 주세요", crate::acp::label(kind)))?;
        let cwd = self.root.clone().unwrap_or_else(std::env::temp_dir);
        let (host, kind) = (self.host.clone(), kind.to_string());
        self.models_reading = true;
        std::thread::spawn(move || {
            let asked = (|| -> Result<Vec<(String, String)>, String> {
                use std::io::{BufRead, Write};
                let mut child = pado_core::proc::hidden_command(&exe).args(args).current_dir(&cwd).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().map_err(|e| e.to_string())?;
                let (mut input, output) = (child.stdin.take().ok_or("에이전트에 말을 걸지 못했어요")?, child.stdout.take().ok_or("에이전트의 답을 읽지 못했어요")?);
                let (send, receive) = mpsc::channel();
                let cwd = cwd.to_string_lossy().into_owned();
                std::thread::spawn(move || {
                    let _ = send.send((|| -> Result<Vec<(String, String)>, String> {
                        writeln!(input, "{}", crate::acp::initialize()).map_err(|e| e.to_string())?;
                        // Only so many lines are read: an agent that says something else is given up on.
                        for line in std::io::BufReader::new(output).lines().take(400) {
                            let msg: Value = serde_json::from_str(&line.map_err(|e| e.to_string())?).unwrap_or(Value::Null);
                            if !msg["error"].is_null() && (msg["id"] == 1 || msg["id"] == 2) {
                                return Err(if msg["error"]["code"] == -32000 { "로그인이 필요해요. 터미널에서 한 번 실행해 로그인해 주세요.".to_string() } else { msg["error"]["message"].as_str().unwrap_or("에이전트가 거절했어요").chars().take(300).collect() });
                            }
                            if msg["id"] == 1 && !msg["result"].is_null() {
                                writeln!(input, "{}", crate::acp::open_to_ask(&cwd)).map_err(|e| e.to_string())?;
                            }
                            if msg["id"] == 2 && !msg["result"].is_null() {
                                return Ok(crate::acp::models_in(&msg["result"]));
                            }
                        }
                        Err("에이전트가 모델 목록을 알려 주지 않았어요".into())
                    })());
                });
                let answer = receive.recv_timeout(std::time::Duration::from_secs(20)).unwrap_or_else(|_| Err("에이전트가 20초 안에 답하지 않았어요".into()));
                let _ = child.kill();
                let _ = child.wait();
                answer
            })();
            host.emit("native-models", json!({"kind": kind, "models": asked.as_ref().ok(), "error": asked.as_ref().err()}));
        });
        Ok(())
    }
    fn took_profiles(&mut self, mut list: Vec<pado_core::profiles::Profile>) {
        for p in &mut list {
            p.env.iter_mut().for_each(|v| v.value.clear());
        }
        if !list.iter().any(|p| p.id == self.profile) {
            self.profile.clear();
        }
        self.profiles = list;
    }
    /// Keeps a new profile. One with variables is kept only with `confirmed`: **the caller has
    /// shown them in the system's own dialog and the user said yes** (`Editor::profile_submit`).
    pub fn add_profile(&mut self, profile: pado_core::profiles::Profile, confirmed: bool) -> Result<(), String> {
        let saved = if confirmed { pado_core::profiles::save(&Confirmed(&*self.host), profile) } else { pado_core::profiles::save(&*self.host, profile) }?;
        self.took_profiles(saved.ok_or("환경 변수는 확인 창을 거쳐야 저장해요")?);
        Ok(())
    }
    /// Changes how a profile works: read again from the file (the screen's copy has no values),
    /// changed, and saved. The variables stay as they are, so nothing needs asking.
    pub fn edit_profile(&mut self, id: &str, change: impl FnOnce(&mut pado_core::profiles::Profile)) -> Result<(), String> {
        let mut profile = pado_core::profiles::load_checked(&*self.host)?.into_iter().find(|p| p.id == id).ok_or("세션 프로필을 찾지 못했어요")?;
        change(&mut profile);
        native_profile(&profile)?;
        let saved = pado_core::profiles::save(&*self.host, profile)?;
        self.took_profiles(saved.ok_or("환경 변수가 바뀌는 수정은 여기서 하지 않아요")?);
        Ok(())
    }
    /// The role after the one a profile has, among the library's roles; after the last, none.
    pub fn next_role(&self, current: &str) -> String {
        let roles: Vec<&str> = self.library.iter().filter(|p| p.kind == "role").map(|p| p.name.as_str()).collect();
        match roles.iter().position(|r| *r == current) {
            Some(at) => roles.get(at + 1).map(|r| r.to_string()).unwrap_or_default(),
            None => roles.first().map(|r| r.to_string()).unwrap_or_default(),
        }
    }
    /// Removes a profile and the secrets kept for it. **Called after the system's own dialog**
    /// (`Editor::remove_profile_dialog`): the secrets do not come back.
    pub fn remove_profile(&mut self, id: &str) -> Result<(), String> {
        let list = pado_core::profiles::remove(&*self.host, id)?;
        self.took_profiles(list);
        Ok(())
    }
    /// Only after the user approved these ids in the system dialog.
    pub fn clear_done(&mut self, root: &Path, ids: &[String]) -> Result<(), String> {
        if self.root.as_deref() != Some(root) { return Err("폴더가 바뀌었어요. 정리하지 않았어요".into()); }
        let next = board::without_items(self.board.clone(), ids, true)?;
        let previous = std::mem::replace(&mut self.board, next);
        if let Err(error) = self.save_board() { self.board = previous; return Err(error); }
        self.error.clear();
        self.together = None;
        Ok(())
    }
    pub fn cycle_profile(&mut self, item: Option<&str>) -> Result<(), String> {
        let current = item.and_then(|id| self.board.items.iter().find(|i| i.id == id)).map(|i|i.profile.as_str()).unwrap_or(&self.profile);
        let next = if current.is_empty() { self.profiles.first().map(|p|p.id.clone()).unwrap_or_default() } else {
            self.profiles.iter().position(|p|p.id == current).and_then(|n|self.profiles.get(n+1)).map(|p|p.id.clone()).unwrap_or_default()
        };
        if let Some(id) = item {
            let item = self.board.items.iter_mut().find(|i| i.id == id && i.status == "todo").ok_or("시작 전의 일만 프로필을 바꿀 수 있어요")?;
            item.profile = next;
            self.save_board()
        } else { self.choose_profile(&next); Ok(()) }
    }
    /// Chooses the profile new tasks start with ("" for none), and keeps the choice for the next run.
    pub fn choose_profile(&mut self, id: &str) {
        self.profile = id.to_string();
        if let Err(error) = pado_core::appstate::set(&*self.host, PROFILE_KEY.into(), if id.is_empty() { Value::Null } else { json!(id) }) {
            self.error = error;
        }
    }
    pub fn add_board(&mut self, title: String) -> Result<(), String> {
        if self.board.items.len() >= 200 || title.trim().is_empty() {
            return Err("할 일을 확인해 주세요 (최대 200개)".into());
        }
        let id = format!("native-{}", now());
        self.board.items.push(board::Item {
            id,
            title: title.chars().take(100).collect(),
            goal: title,
            manual: "네이티브 변경 검토에서 사용자가 확인".into(),
            status: "todo".into(),
            ..Default::default()
        });
        self.save_board()
    }
    /// Sets what an item may touch. Only before it is handed out: the worker was told its range
    /// then, and changing it afterwards would judge the work by a rule it was never given.
    pub fn set_range(&mut self, id: &str, text: &str) -> Result<(), String> {
        let files = parse_range(text)?;
        let root = self.root.clone().ok_or("폴더 없음")?;
        // A range that names nothing in the folder would let every change count as outside it.
        if let Some(missing) = files.iter().find(|f| !root.join(f).exists()) {
            return Err(format!("'{missing}'이(가) 폴더에 없어요. 새로 만들 파일이면 그 파일이 들어갈 폴더를 적어 주세요"));
        }
        let item = self.board.items.iter_mut().find(|i| i.id == id).ok_or("할 일이 없어요")?;
        if item.status != "todo" {
            return Err("넘기기 전의 일만 범위를 바꿀 수 있어요".into());
        }
        item.files = files;
        self.save_board()
    }
    /// Keeps the folder's test command. **Called only after the user said yes in the system's own
    /// dialog** (`Editor::settings_submit`); None turns tests off and needs no dialog.
    pub fn set_test_command(&mut self, command: Option<&str>) -> Result<(), String> {
        let root = self.root.as_ref().ok_or("폴더를 먼저 열어 주세요")?.to_string_lossy().to_string();
        pado_core::testrun::store(&*self.host, &root, command)?;
        self.tests = pado_core::testrun::info(&*self.host, &root);
        Ok(())
    }
    /// Whether an item is done only once the tests pass. Only before it is handed out.
    pub fn toggle_tests(&mut self, id: &str) -> Result<(), String> {
        let item = self.board.items.iter_mut().find(|i| i.id == id).ok_or("할 일이 없어요")?;
        if item.status != "todo" {
            return Err("넘기기 전의 일만 바꿀 수 있어요".into());
        }
        item.tests = !item.tests;
        self.save_board()
    }
    pub fn assign(&mut self, id: &str) -> Result<(), String> {
        self.check_plan(Some(id.into()))
    }
    /// Works out who would get which of the board's waiting items if they were handed out now,
    /// as many as can run side by side (`pado_core::dispatch::share`: one item to an agent, no
    /// two that may touch the same files). Nothing starts: the result is shown, and
    /// [`Self::share_start`] starts it when the user says so. Items with a session profile of
    /// their own are left for the user to hand over, and so are those the plan check stops.
    pub fn share_out(&mut self) -> Result<(), String> {
        if self.share_pending || self.plan_pending {
            return Err("계획을 검사하는 중이에요. 잠시 뒤 다시 눌러 주세요".into());
        }
        let root = self.root.clone().ok_or("폴더 없음")?;
        let board = recast::<_, pado_board::Board>(&self.board)?;
        let stamp = format!("{}:{}", root.display(), serde_json::to_string(&self.board).unwrap());
        // The agent chosen for new tasks comes first: where the record knows no difference, it is
        // the one that gets the work, as it did before work was shared out.
        let mut agents: Vec<String> = self.installed.iter().filter(|(_, ready)| *ready).map(|(id, _)| id.clone()).collect();
        agents.sort_by_key(|id| *id != self.agent);
        // Who stopped on what: what was seen while this window was open, and for an item still
        // stopped from before, the agent of the work it was given to.
        let mut failed = self.share_failed.clone();
        for item in self.board.items.iter().filter(|i| i.status == "blocked" && i.stopped == "work") {
            if let Some(kind) = self.tasks.iter().find(|t| t["id"] == item.session.as_str()).and_then(|t| t["agent"]["kind"].as_str()) {
                if !failed.iter().any(|(id, agent)| *id == item.id && agent == kind) {
                    failed.push((item.id.clone(), kind.to_string()));
                }
            }
        }
        // Where an item an agent stopped on was being worked, and the folder as that work found
        // it: what the agent changed before it stopped is still there for whoever takes it next.
        let root_text = root.to_string_lossy().to_string();
        let stopped_at: Vec<(String, String, String)> = self.board.items.iter().filter(|i| i.status == "blocked" && i.stopped == "work").filter_map(|i| {
            let task = self.tasks.iter().find(|t| t["id"] == i.session.as_str())?;
            let snapshot = task["state"]["nativeSnapshot"].as_str()?;
            Some((i.id.clone(), task_place(&*self.host, task, &root_text).ok()?, snapshot.to_string()))
        }).collect();
        // What is being worked on, with the agent that has it.
        let going: Vec<(String, String, Vec<String>)> = self.board.items.iter().filter(|i| i.status == "doing" || i.status == "review").filter_map(|i| {
            let kind = self.tasks.iter().find(|t| t["id"] == i.session.as_str()).and_then(|t| t["agent"]["kind"].as_str())?;
            Some((i.id.clone(), kind.to_string(), i.files.clone()))
        }).collect();
        let record = self.dispatch.clone();
        let (index, host) = (self.index.clone(), self.host.clone());
        self.share_pending = true;
        self.share = None;
        std::thread::spawn(move || {
            let result = index.with_index(&root, |index| -> Result<Value, String> {
                let problems = pado_board::plan::check(&board, &pado_index::board::facts(index, &board));
                // What could start: items waiting with nothing in their way, and items an agent
                // stopped on with an error, which may go to another agent.
                let waiting: Vec<&pado_board::Item> = board.items.iter().filter(|i| (i.status == pado_board::Status::Todo && pado_board::rules::is_ready(i, &board)) || (i.status == pado_board::Status::Blocked && i.stopped == Some(pado_board::Stage::Work))).collect();
                let mut held: Vec<Value> = vec![];
                let mut open = vec![];
                for item in &waiting {
                    if !item.profile.is_empty() {
                        held.push(json!({"id": item.id, "why": "세션 프로필이 정해진 일이에요. 카드에서 직접 넘겨 주세요"}));
                    } else if let Some(stop) = plan_stop(&problems, &item.id) {
                        held.push(json!({"id": item.id, "why": stop}));
                    } else {
                        open.push(pado_core::dispatch::Open { id: &item.id, title: &item.title, files: &item.files });
                    }
                }
                let busy: Vec<pado_core::dispatch::Busy> = going.iter().map(|(id, agent, files)| pado_core::dispatch::Busy { id, agent, files }).collect();
                let shared = pado_core::dispatch::share_again(&record, &open, &busy, &agents, &failed)?;
                let given: Vec<Value> = shared.given.iter().filter_map(|(id, agent)| {
                    let item = board.item(id)?;
                    // Files the agent that stopped left changed (the first twenty).
                    let left: Vec<String> = stopped_at.iter().find(|(stopped, _, _)| stopped == id)
                        .and_then(|(_, place, snapshot)| pado_core::checkpoint::diff(&*host, place, snapshot).ok())
                        .map(|changes| changes.into_iter().take(20).map(|change| change.path).collect())
                        .unwrap_or_default();
                    Some(json!({"id": id, "agent": agent, "left": left, "code": pado_index::board::packet(index, &item.files, &format!("{} {}", item.title, item.goal))}))
                }).collect();
                held.extend(shared.held.iter().map(|(id, why)| json!({"id": id, "why": why})));
                Ok(json!({"given": given, "held": held, "waiting": waiting.len()}))
            }).and_then(|inner| inner);
            host.emit("native-share", json!({"stamp": stamp, "result": result.as_ref().ok(), "error": result.as_ref().err()}));
        });
        Ok(())
    }
    /// Starts the sharing-out that was shown: each item goes to its agent as if handed over one
    /// by one, with the board's own rules checked again for each. Returns how many started; what
    /// could not start is said in `error` and stays on the board as it was.
    pub fn share_start(&mut self) -> Result<usize, String> {
        let share = self.share.take().ok_or("나눈 것이 없어요. 다시 나눠 주세요")?;
        let stamp = self.root.as_ref().map(|root| format!("{}:{}", root.display(), serde_json::to_string(&self.board).unwrap())).unwrap_or_default();
        if stamp != share.stamp {
            return Err("나누는 동안 작업판이 바뀌었어요. 다시 나눠 주세요".into());
        }
        let (mut started, mut failed) = (0, vec![]);
        for (id, title, agent, code) in &share.given {
            // An item an agent stopped on goes back to waiting first, as it was before it was
            // handed over; if it cannot start after all it stays as it was.
            let stopped = self.board.items.iter().find(|i| i.id == *id && i.status == "blocked").cloned();
            if let Some(item) = self.board.items.iter_mut().find(|i| i.id == *id && i.status == "blocked") {
                item.status = "todo".into();
                item.session.clear();
                item.reason.clear();
                item.stopped.clear();
            }
            match self.assign_checked(id, code, Some(agent)) {
                Ok(()) => started += 1,
                Err(error) => {
                    if let (Some(was), Some(item)) = (stopped, self.board.items.iter_mut().find(|i| i.id == *id)) {
                        *item = was;
                    }
                    failed.push(format!("{title}: {error}"));
                }
            }
        }
        if !failed.is_empty() {
            self.error = failed.join(" · ");
        }
        Ok(started)
    }
    /// `agent`: the agent to give it to instead of the one chosen for new tasks (a sharing-out
    /// names one for each item); an item's own session profile still comes first.
    fn assign_checked(&mut self, id: &str, code: &str, agent: Option<&str>) -> Result<(), String> {
        let b: pado_board::Board =
            serde_json::from_value(serde_json::to_value(&self.board).unwrap())
                .map_err(|e| e.to_string())?;
        let f: pado_board::Flow = serde_json::from_value(serde_json::to_value(&self.flow).unwrap())
            .map_err(|e| e.to_string())?;
        let item = b.item(id).ok_or("할 일이 없어요")?;
        if !item.profile.is_empty() {
            let profile = self.profiles.iter().find(|p| p.id == item.profile).ok_or("이 일의 세션 프로필이 없어요. 프로필을 다시 골라 주세요")?;
            native_profile(profile)?;
        }
        // A copy starts at the folder's latest commit. Work the board closed without committing
        // would be missing from the next item's copy, so the board's items go to copies only
        // while it commits what it closes.
        let in_copy = if item.profile.is_empty() { self.copy_new } else { self.profiles.iter().any(|p| p.id == item.profile && p.place == "copy") };
        if in_copy && !self.board.commit {
            return Err("작업판의 일을 따로 복사본에서 하려면 설정에서 \"끝나면 그 일의 파일만 커밋\"을 켜 주세요. 복사본은 최근 커밋에서 시작해서, 커밋하지 않은 앞선 일의 결과를 보지 못해요.".into());
        }
        if !pado_board::rules::is_ready(item, &b) {
            return Err("선행 작업이나 결정을 먼저 완료해 주세요".into());
        }
        if !pado_board::rules::clashes(item, &b).is_empty() {
            return Err("진행 중인 일과 파일 범위가 겹쳐요".into());
        }
        if f.review_limit > 0
            && b.items
                .iter()
                .filter(|i| i.status == pado_board::Status::Review)
                .count()
                >= f.review_limit as usize
        {
            self.note_hold();
            let _ = self.save_board();
            return Err(format!("확인을 기다리는 일이 {}개예요. 먼저 그것들을 확인해 주세요.", f.review_limit));
        }
        // What Pado read of the code beforehand goes with the item, so the worker starts from the
        // right files instead of searching for them: its range's outlines, or with no range the
        // route for the goal's words.
        let prompt = pado_board::rules::brief(item, &b, &pado_board::rules::Bundle { code, ..Default::default() }, &f);
        let title: String = item.title.chars().take(28).collect();
        self.selected = None;
        let previous = std::mem::replace(&mut self.profile, item.profile.clone());
        // For this one start only: the user's choice for new tasks is put back, and not saved over.
        let chosen = agent.map(|agent| std::mem::replace(&mut self.agent, agent.to_string()));
        let sent = self.send(prompt);
        self.profile = previous;
        if let Some(chosen) = chosen {
            self.agent = chosen;
        }
        sent?;
        // The work is known by what it is for, not by the first words of Pado's own brief.
        if let Some(task) = self.selected.clone().and_then(|id| self.tasks.iter_mut().find(|t| t["id"] == id.as_str())) {
            task["title"] = json!(title);
        }
        let item = self.board.items.iter_mut().find(|i| i.id == id).unwrap();
        item.session = self.selected.clone().unwrap();
        item.status = "doing".into();
        // When it was handed over: what other items did before this is not this one's doing.
        item.updated = now();
        self.save_board()
    }
    /// What to look at first about an item's work, and under it what was checked.
    pub fn report(&self, id: &str) -> (Vec<String>, Vec<String>) {
        let Some(item) = self.board.items.iter().find(|i| i.id == id) else { return Default::default() };
        let (Ok(item), Ok(flow)) = (recast::<_, pado_board::Item>(item), recast::<_, pado_board::Flow>(&self.flow)) else { return Default::default() };
        let report = pado_board::review::report(&item, &flow, self.board.commit);
        // Why it waits is already on the card as its reason.
        (report.look.into_iter().filter(|(kind, _)| *kind != pado_board::review::Look::Why).map(|(_, text)| text).collect(), report.rest)
    }
    /// Goes to the work an item was done in and reads what it changed.
    pub fn review_item(&mut self, id: &str) {
        let Some(session) = self.board.items.iter().find(|i| i.id == id).map(|i| i.session.clone()).filter(|s| !s.is_empty()) else { return };
        self.selected = Some(session);
        self.request_review();
    }
    /// Keeps what happened to a piece of work a task's agent did, for the advice on who to give
    /// work to (`pado_core::dispatch`). Kept on this computer only.
    fn note_outcome(&mut self, task_id: &str, title: &str, files: Vec<String>, good: bool, how: &str, bounces: u32, risks: u32) {
        let Some(root) = self.root.as_ref().map(|r| r.to_string_lossy().to_string()) else { return };
        let Some(task) = self.tasks.iter().find(|t| t["id"] == task_id) else { return };
        let agent = task["agent"]["kind"].as_str().unwrap_or("").to_string();
        // The model the task ran on: its profile's, else the one chosen for the agent.
        let model = task["state"]["profile"]["id"].as_str().and_then(|id| self.profiles.iter().find(|p| p.id == id)).and_then(|p| p.options.get("model").cloned()).or_else(|| self.agent_model.get(&agent).cloned()).unwrap_or_default();
        let tokens = &task["state"]["tokens"];
        let role = task["state"]["role"].as_str().unwrap_or("").to_string();
        let outcome = pado_core::dispatch::Outcome { role, at: now(), agent, model, title: title.to_string(), files, good, how: how.to_string(), bounces, seconds: turn_seconds(task), tokens: tokens["input"].as_u64().unwrap_or(0) + tokens["output"].as_u64().unwrap_or(0), risks };
        match pado_core::dispatch::record(&*self.host, &root, outcome.clone()) {
            Ok(()) => {
                // What the agent was seen to use also counts toward its limit, whatever the folder.
                match pado_core::limits::note_use(&*self.host, &outcome.agent, outcome.at, outcome.tokens) {
                    Ok(Some(used)) => self.limit_uses.push(used),
                    Ok(None) => {}
                    Err(error) => self.error = error,
                }
                self.dispatch.push(outcome);
                let extra = self.dispatch.len().saturating_sub(pado_core::dispatch::KEEP);
                self.dispatch.drain(..extra);
            }
            Err(error) => self.error = error,
        }
    }
    /// What the user did with the work of a task given directly (not a board item's, not a
    /// comparison's candidate: those are recorded where they are decided): brought in, or put
    /// back, or thrown away. The plainest signal there is of whether the work was wanted.
    fn note_direct(&mut self, task_id: &str, good: bool, how: &str) {
        let Some(task) = self.tasks.iter().find(|t| t["id"] == task_id) else { return };
        if task["compare"]["group"].is_string() || self.board.items.iter().any(|i| i.session == task_id) {
            return;
        }
        let title = task["title"].as_str().unwrap_or("").to_string();
        let checks: Vec<&Value> = task["state"]["items"].as_array().into_iter().flatten().filter(|i| i["kind"] == "check").collect();
        let files: Vec<String> = checks.last().and_then(|check| check["names"].as_array()).into_iter().flatten().filter_map(|n| n.as_str().map(String::from)).collect();
        let risks = checks.iter().flat_map(|check| check["findings"].as_array().into_iter().flatten()).filter(|f| matches!(f["level"].as_str(), Some("danger" | "warn"))).count() as u32;
        self.note_outcome(task_id, &title, files, good, how, 0, risks);
    }
    /// Who the folder's record would give a new task to, when it says enough (no files to go
    /// by: the plain count). The agent as it is called on screen, and good/seen.
    pub fn advice_plain(&self) -> Option<(String, u32, u32)> {
        let candidates: Vec<String> = self.installed.iter().filter(|(_, ready)| *ready).map(|(id, _)| id.clone()).collect();
        pado_core::dispatch::advise(&self.dispatch, "", &[], &candidates).map(|a| (crate::acp::label(&a.agent), a.good, a.seen))
    }
    /// An agent said it hit its limit: written down with what Pado had seen it use before, which
    /// is what a limit is learned from.
    fn note_limit_hit(&mut self, agent: &str) {
        let hours = self.limit_settings.get(agent).map(|s| s.hours).filter(|h| *h > 0).unwrap_or(pado_core::limits::DEFAULT_HOURS);
        match pado_core::limits::note_hit(&*self.host, &self.limit_uses, agent, now(), hours) {
            Ok(Some(hit)) => self.limit_hits.push(hit),
            Ok(None) => {}
            Err(error) => self.error = error,
        }
    }
    /// An agent's limit and how much of it is used, from what the user said or what Pado has seen.
    pub fn limit_status(&self, agent: &str) -> Option<pado_core::limits::Status> {
        let reported = self.limit_reported.get(agent).map(Vec::as_slice).unwrap_or(&[]);
        pado_core::limits::status(reported, self.limit_settings.get(agent), &self.limit_hits, &self.limit_uses, agent, now())
    }
    /// The windows the agent itself has reported that have not started over, shortest first.
    pub fn limit_windows(&self, agent: &str) -> Vec<pado_core::limits::Window> {
        let t = now();
        let mut windows: Vec<_> = self.limit_reported.get(agent).into_iter().flatten().filter(|w| w.resets_at.is_none_or(|at| at > t)).cloned().collect();
        windows.sort_by_key(|w| w.hours);
        windows
    }
    /// States an agent's limit (0 tokens takes it back); `hours` is one of `limits::HOURS`.
    pub fn choose_limit(&mut self, agent: &str, tokens: u64, hours: u64) {
        let setting = pado_core::limits::Setting { tokens, hours };
        let kept = (tokens > 0).then_some(&setting);
        match pado_core::limits::set_setting(&*self.host, agent, kept) {
            Ok(()) => {
                if tokens > 0 { self.limit_settings.insert(agent.to_string(), setting); } else { self.limit_settings.remove(agent); }
            }
            Err(error) => self.error = error,
        }
    }
    /// What the folder's record says of each agent and model it has seen, for the picker: how often
    /// the work was taken as it came, and the mean tokens and seconds.
    pub fn record_stats(&self) -> Vec<pado_core::dispatch::Stat> {
        pado_core::dispatch::stats(&self.dispatch)
    }
    /// Chooses the time new tasks are allowed (0 for none), and keeps the choice.
    pub fn choose_time_limit(&mut self, seconds: u64) {
        let seconds = if TIME_LIMITS.contains(&seconds) { seconds } else { 0 };
        self.time_limit = seconds;
        let kept = if seconds == 0 { Value::Null } else { json!(seconds) };
        if let Err(error) = pado_core::appstate::set(&*self.host, TIME_LIMIT_KEY.into(), kept) {
            self.error = error;
        }
    }
    /// Chooses the library role new tasks are given ("" for none), and keeps the choice. A profile's own role comes first.
    pub fn choose_role(&mut self, name: &str) {
        let name = if pado_core::library::valid_name(name) { name } else { "" };
        self.role = name.to_string();
        let kept = if name.is_empty() { Value::Null } else { json!(name) };
        if let Err(error) = pado_core::appstate::set(&*self.host, ROLE_KEY.into(), kept) {
            self.error = error;
        }
    }
    /// How work with each role went for an agent in this folder: (role, outcomes, good ones).
    pub fn role_stats(&self, agent: &str) -> Vec<(String, u32, u32)> {
        let mut out: Vec<(String, u32, u32)> = vec![];
        for o in self.dispatch.iter().filter(|o| o.agent == agent && !o.role.is_empty()) {
            match out.iter_mut().find(|(r, ..)| *r == o.role) {
                Some(row) => { row.1 += 1; row.2 += u32::from(o.good); }
                None => out.push((o.role.clone(), 1, u32::from(o.good))),
            }
        }
        out
    }
    /// The roles in the library, by name.
    pub fn role_names(&self) -> Vec<String> {
        self.library.iter().filter(|p| p.kind == "role").map(|p| p.name.clone()).collect()
    }
    /// Who the director would give a new task to, by agent and model, from this folder's record
    /// with the cost of each and what is left under each agent's limit weighed. Advice only.
    pub fn advised(&self) -> pado_core::dispatch::Advised {
        use pado_core::dispatch::Pick;
        let ready: Vec<&String> = self.installed.iter().filter(|(_, ready)| *ready).map(|(id, _)| id).collect();
        // The engine takes sixteen: each agent on its own choice first, then the models each is known to have.
        let mut picks: Vec<Pick> = ready.iter().map(|id| Pick { agent: (*id).clone(), model: String::new() }).collect();
        for id in &ready {
            let models: Vec<String> = if id.as_str() == "claude" { ["opus", "sonnet", "haiku"].map(String::from).to_vec() } else { self.agent_models.get(*id).map(|m| m.iter().map(|(model, _)| model.clone()).collect()).unwrap_or_default() };
            picks.extend(models.into_iter().map(|model| Pick { agent: (*id).clone(), model }));
        }
        picks.truncate(16);
        let room = ready.iter().filter_map(|id| self.limit_status(id).map(|s| ((*id).clone(), (1.0 - s.ratio()).clamp(0.0, 1.0)))).collect();
        pado_core::dispatch::advise_picks(&self.dispatch, "", &[], &picks, &room, (self.time_limit > 0).then_some(self.time_limit), &self.role_names())
    }
    /// Who the folder's record would give a board item to, when it says enough: the agent as it
    /// is called on screen, and how many of its pieces of work were taken as they came. Advice
    /// only: the user's profile and choice decide.
    pub fn advice_for(&self, id: &str) -> Option<(String, u32, u32)> {
        let item = self.board.items.iter().find(|i| i.id == id && i.status == "todo")?;
        let candidates: Vec<String> = self.installed.iter().filter(|(_, ready)| *ready).map(|(id, _)| id.clone()).collect();
        pado_core::dispatch::advise(&self.dispatch, &item.title, &item.files, &candidates).map(|a| (crate::acp::label(&a.agent), a.good, a.seen))
    }
    /// Keeps the record of a look the user took, the newest two hundred of them.
    fn note_review(&mut self, id: &str, sent_back: bool) {
        let Some(item) = self.board.items.iter().find(|i| i.id == id) else { return };
        // The same look, as an outcome of having given this work to that agent.
        let (session, title, files, bounces, risks) = (item.session.clone(), item.title.clone(), if item.changed.is_empty() { item.files.clone() } else { item.changed.clone() }, item.bounces, item.signals.len() as u32);
        if !session.is_empty() {
            self.note_outcome(&session, &title, files, !sent_back && bounces == 0, if sent_back { "sent-back" } else if bounces == 0 { "approved" } else { "approved-after-rework" }, bounces, risks);
        }
        let Some(item) = self.board.items.iter().find(|i| i.id == id) else { return };
        let (Ok(item), Ok(flow)) = (recast::<_, pado_board::Item>(item), recast::<_, pado_board::Flow>(&self.flow)) else { return };
        self.board.reviews.push(review_record(&item, &flow, self.board.commit, sent_back, now()));
        let extra = self.board.reviews.len().saturating_sub(pado_board::REVIEW_KEEP);
        self.board.reviews.drain(..extra);
    }
    /// The review queue's limit held new work back: counted, at most once a minute.
    fn note_hold(&mut self) {
        let now = now();
        if now.saturating_sub(self.board.holds.last().copied().unwrap_or(0)) < 60_000 {
            return;
        }
        self.board.holds.push(now);
        let extra = self.board.holds.len().saturating_sub(pado_board::REVIEW_KEEP);
        self.board.holds.drain(..extra);
    }
    /// Measures what Pado keeps on disk and works out what a clean-up would remove. Reads only.
    pub fn measure_storage(&mut self) {
        if self.measuring {
            return;
        }
        self.measuring = true;
        let host = self.host.clone();
        std::thread::spawn(move || {
            let parts = pado_core::storage::usage(&*host).unwrap_or_default();
            let plan = pado_core::storage::plan(&*host, SystemTime::now()).unwrap_or_default();
            let folders = pado_core::storage::by_folder(&*host).unwrap_or_default();
            host.emit("native-storage", json!({"parts": parts, "plan": plan, "folders": folders}));
        });
    }
    /// Looks at the open folder's task copies: how much room each takes and whether it holds
    /// changes that were not brought in. Reads only (walks the files and asks git).
    pub fn survey_copies(&mut self) {
        let Some(root) = self.root.as_ref().map(|r| r.to_string_lossy().to_string()) else { return };
        if self.surveying {
            return;
        }
        self.surveying = true;
        let copies: Vec<(String, String, String)> = self.tasks.iter().filter(|t| t["worktree"]["state"] == "open").filter_map(|t| Some((t["id"].as_str()?.to_string(), t["title"].as_str().unwrap_or("").chars().take(60).collect(), t["worktree"]["path"].as_str()?.to_string()))).filter(|(_, _, path)| places::in_copies(&*self.host, path)).collect();
        let host = self.host.clone();
        std::thread::spawn(move || {
            let rows: Vec<CopyRow> = copies.into_iter().map(|(task, title, path)| CopyRow { task, title, bytes: pado_core::storage::measure(Path::new(&path)).0, waiting: pado_core::worktree::unapplied(&path).ok().map(|files| files.len()) }).collect();
            host.emit("native-copies", json!({"root": root, "rows": rows}));
        });
    }
    /// The copies of the last look that deleting loses nothing from: nothing waiting there and
    /// the task not running.
    pub fn copies_done(&self) -> Vec<String> {
        self.copy_survey.iter().flatten().filter(|row| row.waiting == Some(0) && !self.busy.contains_key(&row.task)).map(|row| row.task.clone()).collect()
    }
    /// Deletes those copies; the conversations stay. Each is asked again first, so one that got
    /// changes since the look stays.
    pub fn sweep_copies(&mut self) {
        let (mut gone, mut bytes, mut kept) = (0, 0, 0);
        for id in self.copies_done() {
            let size = self.copy_survey.iter().flatten().find(|row| row.task == id).map_or(0, |row| row.bytes);
            if !self.copy_waiting(&id).is_empty() || self.remove_copy(&id).is_err() {
                kept += 1;
                continue;
            }
            gone += 1;
            bytes += size;
        }
        self.copy_note = format!("복사본 {gone}개를 지워 {} 비웠어요. 대화는 그대로예요.{}", crate::native_ui::size_text(bytes), if kept > 0 { format!(" {kept}개는 그 사이 바뀌었거나 지우지 못해서 남겼어요.") } else { String::new() });
        self.survey_copies();
    }
    /// Removes what the last measurement said may go. **Called only after the user said yes in
    /// the system's own dialog**, which listed it (`Editor::clean_storage`).
    pub fn clean_storage(&mut self) {
        let Some((_, plan)) = self.storage.clone() else { return };
        if self.measuring || plan.is_empty() {
            return;
        }
        self.measuring = true;
        let host = self.host.clone();
        std::thread::spawn(move || {
            let done = pado_core::storage::clean(&*host, &plan);
            let parts = pado_core::storage::usage(&*host).unwrap_or_default();
            let left = pado_core::storage::plan(&*host, SystemTime::now()).unwrap_or_default();
            let folders = pado_core::storage::by_folder(&*host).unwrap_or_default();
            host.emit("native-storage", json!({"parts": parts, "plan": left, "folders": folders, "cleaned": done.as_ref().ok(), "error": done.as_ref().err()}));
        });
    }
    /// How many items have finished work in the folder that hasn't been committed for them: what a
    /// look at them together is about.
    pub fn finished_together(&self) -> usize {
        self.board.items.iter().filter(|i| (i.status == "review" || i.status == "done") && i.commit.is_empty() && !i.changed.is_empty()).count()
    }
    /// Looks at the finished work together. Each item was checked on its own, with the folder as
    /// it was then; this finds the checks that later work made stale and, with `run_tests`, runs
    /// the confirmed test command once over the folder as it stands now. On another thread.
    pub fn check_together(&mut self, run_tests: bool) {
        let (Some(root), Ok(board)) = (self.root.clone(), recast::<_, pado_board::Board>(&self.board)) else { return };
        if self.checking_together {
            return;
        }
        self.checking_together = true;
        let (host, index) = (self.host.clone(), self.index.clone());
        let mixed = self.board.items.iter().filter(|i| i.status == "doing").count();
        std::thread::spawn(move || {
            let root_text = root.to_string_lossy().to_string();
            let ids: Vec<String> = board.items.iter().filter(|i| matches!(i.status, pado_board::Status::Review | pado_board::Status::Done)).map(|i| i.id.clone()).collect();
            let stale: Vec<Value> = index
                .with_index(&root, |index| ids.iter().filter_map(|id| Some(pado_index::board::stale(index, &board, id)).filter(|said| !said.is_empty()).map(|said| json!({"item": id, "said": said}))).collect())
                .unwrap_or_default();
            let tests = if !run_tests {
                Value::Null
            } else {
                match pado_core::testrun::run(&*host, &root_text) {
                    Ok(run) if run.timed_out => json!({"line": format!("테스트가 시간 안에 끝나지 않았어요 ({})", run.command), "failed": true}),
                    Ok(run) if run.success => json!({"line": format!("테스트 통과 ({}, {}초)", run.command, run.seconds), "failed": false}),
                    Ok(run) => json!({"line": format!("테스트 실패 ({})", run.command), "failed": true, "output": run.output.chars().rev().take(1500).collect::<String>().chars().rev().collect::<String>()}),
                    Err(error) => json!({"line": error, "failed": true}),
                }
            };
            host.emit("native-together", json!({"root": root_text, "stale": stale, "tests": tests, "mixed": mixed}));
        });
    }
    /// The week's numbers, for the board: None when there is nothing to say yet.
    pub fn tally(&self) -> Option<pado_board::review::Tally> {
        let board = recast::<_, pado_board::Board>(&self.board).ok()?;
        let tally = pado_board::review::tally(&board.reviews, &board.holds, now().saturating_sub(WEEK));
        (tally.reviews > 0 || tally.holds > 0).then_some(tally)
    }
    pub fn approve(&mut self, id: &str) -> Result<(), String> {
        if self.board.items.iter().find(|i| i.id == id).ok_or("할 일이 없어요")?.status != "review" {
            return Err("확인 대기 중인 일만 완료할 수 있어요".into());
        }
        self.note_review(id, false);
        let item = self.board.items.iter_mut().find(|i| i.id == id).ok_or("할 일이 없어요")?;
        item.status = "done".into();
        item.reason = String::new();
        item.checked = if item.checked.is_empty() { "사용자가 확인".into() } else { format!("{}, 사용자가 확인", item.checked) };
        item.stopped = String::new();
        item.signals.clear();
        item.waiting = 0;
        item.updated = now();
        self.save_board()?;
        if !self.close_item(id) {
            self.hand_next();
        }
        Ok(())
    }
    /// The user looked and it isn't right: back to the session that did it, with what is wrong.
    pub fn send_back(&mut self, id: &str, why: &str) -> Result<(), String> {
        let why = why.trim();
        if why.is_empty() {
            return Err("무엇이 잘못됐는지 적어 주세요".into());
        }
        let item = self.board.items.iter().find(|i| i.id == id).ok_or("할 일이 없어요")?;
        if item.status != "review" {
            return Err("확인을 기다리는 일만 돌려보낼 수 있어요".into());
        }
        let session = item.session.clone();
        if !self.tasks.iter().any(|t| t["id"] == session.as_str()) {
            return Err("이 일을 맡았던 작업이 없어요".into());
        }
        if self.busy.contains_key(&session) {
            return Err("그 작업의 에이전트가 아직 일하는 중이에요".into());
        }
        let text = format!("{} 사용자가 확인했는데 아직 끝나지 않았어요: {}\n고친 뒤 마지막 줄에 `결과: `를 다시 적어 주세요.", pado_board::rules::tag(id), why.chars().take(2000).collect::<String>());
        self.note_review(id, true);
        self.selected = Some(session);
        self.send(text)?;
        let item = self.board.items.iter_mut().find(|i| i.id == id).ok_or("할 일이 없어요")?;
        item.status = "doing".into();
        item.reason = String::new();
        item.bounces = 0;
        if item.stopped.is_empty() {
            item.stopped = "manual".into();
        }
        item.waiting = 0;
        item.updated = now();
        self.save_board()
    }
    /// The flow's "다음 일 자동": when an item closes, the next ready one is handed out without
    /// being asked. Not past the review queue's limit, and never an item that clashes with work
    /// in progress. Here the next item gets a session of its own.
    fn hand_next(&mut self) {
        if !self.flow.auto_next {
            return;
        }
        let (Ok(board), Ok(flow)) = (recast::<_, pado_board::Board>(&self.board), recast::<_, pado_board::Flow>(&self.flow)) else { return };
        if pado_board::rules::next_for(&board, None).is_none() {
            return;
        }
        if pado_board::review::queue_full(&board, &flow) {
            self.note_hold();
            self.error = format!("확인을 기다리는 일이 {}개라서 다음 일을 자동으로 넘기지 않았어요. 확인한 뒤에 넘겨 주세요.", flow.review_limit);
            let _ = self.save_board();
            return;
        }
        // The free places are filled by the same sharing-out the board's button asks for: one
        // item to an agent, nothing that may touch the files of work going on.
        match self.share_out() {
            Ok(()) => self.share_auto = true,
            // One is being worked out already: that one will find this item too.
            Err(_) => {}
        }
    }
    /// Whether the next ready item is handed out when one closes. Turning it on has Pado do more
    /// on its own: `confirmed` says the user has just agreed to that in the system's own dialog.
    pub fn set_auto_next(&mut self, on: bool, confirmed: bool) -> Result<(), String> {
        let root = self.root.as_ref().ok_or("폴더를 먼저 열어 주세요")?.to_string_lossy().to_string();
        let mut flow = board::board_load(&*self.host, &self.places, root.clone())?.flow;
        flow.auto_next = on;
        let saved = if confirmed { board::board_flow_set(&Confirmed(&*self.host), &self.places, root, flow)? } else { board::board_flow_set(&*self.host, &self.places, root, flow)? };
        self.flow = saved.ok_or("확인이 필요한 변경이에요")?;
        Ok(())
    }
    /// What follows an item's closing. Work done in the open folder is committed (when the board
    /// asks for it). Work done in a copy is brought into the folder first, and the rest follows
    /// when that has happened: true then.
    fn close_item(&mut self, id: &str) -> bool {
        let session = self.board.items.iter().find(|i| i.id == id).map(|i| i.session.clone()).unwrap_or_default();
        let in_copy = self.tasks.iter().any(|t| t["id"] == session.as_str() && t["worktree"]["state"] == "open");
        if in_copy {
            // With a confirmed test command, the work is first tried with the folder as it stands.
            let tried = if self.tests.command.is_some() { self.try_copy(&session, id) } else { self.bring_copy(&session, Some(id)) };
            match tried {
                Ok(()) => return true,
                Err(error) => self.copy_trouble(id, format!("복사본의 변경을 원래 폴더로 가져오지 못했어요: {error}")),
            }
            return true;
        }
        self.commit_item(id);
        false
    }
    /// Before a closed item's copy comes into the folder: its work is put together with the folder
    /// as it stands in a checkout of its own, and the confirmed tests run there
    /// (`pado_core::trial`). The answer comes back as an event; only work that passes is brought in.
    fn try_copy(&mut self, id: &str, item: &str) -> Result<(), String> {
        if self.busy.contains_key(id) {
            return Err("실행 중인 작업은 먼저 멈춰 주세요".into());
        }
        let (root, path, base, _) = self.copy_of(id)?;
        self.patch_copy(id, json!({"state": "trying", "result": null}));
        let (host, id, item) = (self.host.clone(), id.to_string(), item.to_string());
        std::thread::spawn(move || {
            let payload = match pado_core::trial::run(&*host, &root, &path, &base) {
                Ok(trial) => json!({"task": id, "item": item, "trial": trial}),
                Err(error) => json!({"task": id, "item": item, "error": error}),
            };
            host.emit("native-trial", payload);
        });
        Ok(())
    }
    /// What a trial found decides whether the closed item's work comes into the folder.
    fn tried_copy(&mut self, p: &Value) {
        let (Some(id), Some(item)) = (p["task"].as_str().map(str::to_string), p["item"].as_str().map(str::to_string)) else { return };
        self.patch_copy(&id, json!({"state": "open"}));
        let trial = &p["trial"];
        let names = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).take(20).collect::<Vec<_>>().join(", ");
        let keep = "열린 폴더는 그대로예요. 돌려보내거나, 그래도 가져오려면 작업의 '원래 폴더로 가져오기'를 눌러 주세요.";
        let test = &trial["test"];
        let trouble = if let Some(error) = p["error"].as_str() {
            Some(format!("열린 폴더와 합쳐 보지 못했어요: {}. {keep}", error.chars().take(300).collect::<String>()))
        } else if trial["conflicts"].as_array().is_some_and(|c| !c.is_empty()) {
            Some(format!("열린 폴더와 합치면 충돌이 생겨요: {}. {keep}", names(&trial["conflicts"])))
        } else if test["timed_out"] == true {
            Some(format!("열린 폴더와 합쳐 본 상태에서 테스트가 시간 안에 끝나지 않았어요 ({}). {keep}", test["command"].as_str().unwrap_or("")))
        } else if test.is_object() && test["success"] != true {
            let output = test["output"].as_str().unwrap_or("");
            let tail: String = output.chars().rev().take(600).collect::<Vec<_>>().into_iter().rev().collect();
            Some(format!("열린 폴더와 합쳐 본 상태에서 테스트가 실패했어요 ({}). {keep}\n{tail}", test["command"].as_str().unwrap_or("")))
        } else {
            None
        };
        if let Some(why) = trouble {
            self.copy_trouble(&item, why);
            return;
        }
        if test.is_object() {
            if let Some(i) = self.board.items.iter_mut().find(|i| i.id == item) {
                let line = format!("합친 뒤 테스트 통과 ({}초)", test["seconds"].as_u64().unwrap_or(0));
                i.checked = if i.checked.is_empty() { line } else { format!("{}, {line}", i.checked) };
            }
            if let Err(error) = self.save_board() {
                self.error = error;
            }
        }
        if let Err(error) = self.bring_copy(&id, Some(&item)) {
            self.copy_trouble(&item, format!("복사본의 변경을 원래 폴더로 가져오지 못했어요: {error}"));
        }
    }
    /// A closed item whose work could not be brought in whole waits for the user again.
    fn copy_trouble(&mut self, id: &str, why: String) {
        if let Some(item) = self.board.items.iter_mut().find(|i| i.id == id) {
            item.status = "review".into();
            item.reason = why;
            item.waiting = now();
            item.updated = now();
        }
        if let Err(error) = self.save_board() {
            self.error = error;
        }
    }
    /// Commits a finished item's own files as one commit, when the folder's board asks for it.
    /// On another thread: a repository's hooks can take a while. The answer comes back as an event.
    fn commit_item(&mut self, id: &str) {
        let (Some(root), Some(item)) = (self.root.clone(), self.board.items.iter().find(|i| i.id == id)) else { return };
        // Only files inside the folder; the rest were named by absolute path and aren't the project's.
        let files: Vec<String> = item.changed.iter().filter(|f| !f.starts_with('/') && !f.contains(':')).cloned().collect();
        if !self.board.commit || item.status != "done" || !item.commit.is_empty() || files.is_empty() {
            return;
        }
        let (host, places, id, message) = (self.host.clone(), self.places.clone(), id.to_string(), format!("{} (Pado 작업판)", item.title));
        std::thread::spawn(move || {
            let root_text = root.to_string_lossy().to_string();
            let done = board::board_commit(&*host, &places, root_text.clone(), files, message);
            host.emit("native-committed", match done {
                Ok(commit) => json!({"root": root_text, "item": id, "commit": commit}),
                Err(error) => json!({"root": root_text, "item": id, "error": error}),
            });
        });
    }
    /// Whether a finished item's files are committed for it.
    pub fn set_commit(&mut self, on: bool) -> Result<(), String> {
        self.board.commit = on;
        self.save_board()
    }
    /// Who reads a finished item's diff before it closes: "claude", "codex", or "" for nobody.
    /// Turning it on or changing the reader checks more and needs no asking. Turning it off
    /// checks less: `confirmed` says the user has just agreed to that in the system's own dialog.
    pub fn set_cross_review(&mut self, reviewer: &str, confirmed: bool) -> Result<(), String> {
        let root = self.root.as_ref().ok_or("폴더를 먼저 열어 주세요")?.to_string_lossy().to_string();
        // From what is stored, not from memory: only this one setting changes, so the dialog the
        // user answered was about everything that is being loosened.
        let mut flow = board::board_load(&*self.host, &self.places, root.clone())?.flow;
        flow.cross_review = reviewer.into();
        let saved = if confirmed { board::board_flow_set(&Confirmed(&*self.host), &self.places, root, flow)? } else { board::board_flow_set(&*self.host, &self.places, root, flow)? };
        self.flow = saved.ok_or("확인이 필요한 변경이에요")?;
        Ok(())
    }
    fn save_board(&self) -> Result<(), String> {
        let root = self
            .root
            .as_ref()
            .ok_or("폴더 없음")?
            .to_string_lossy()
            .to_string();
        board::board_save(&*self.host, &self.places, root, self.board.clone())
    }
    pub fn poll(&mut self) -> bool {
        for kind in std::mem::take(&mut self.limit_seen) {
            self.note_limit_hit(&kind);
        }
        let mut changed = false;
        // A candidate's run ended, or a result was brought in: its count is old.
        if std::mem::take(&mut self.candidates_stale) {
            self.count_candidates();
        }
        if let Some(Ok((newer, note))) = self.mcp_updates_rx.as_ref().map(|rx| rx.try_recv()) {
            self.mcp_updates_rx = None;
            self.mcp_updates = McpUpdates::Found(newer, note);
            changed = true;
        }
        // A search of the MCP registry: has it come.
        if let Some(came) = self.mcp_rx.as_ref().map(|rx| rx.try_recv()) {
            use std::sync::mpsc::TryRecvError;
            let done = match came {
                Ok(done) => Some(done),
                Err(TryRecvError::Disconnected) => Some(Err("찾다가 멈췄어요. 다시 해 주세요.".into())),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(done) = done {
                self.mcp_rx = None;
                match done {
                    Ok(found) => self.mcp_search = McpSearch::Found(found),
                    Err(error) => {
                        self.mcp_search = McpSearch::Idle;
                        self.error = error;
                    }
                }
                changed = true;
            }
        }
        // A skill being fetched: has it come.
        if let Some(came) = self.skill_rx.as_ref().map(|rx| rx.try_recv()) {
            use std::sync::mpsc::TryRecvError;
            let done = match came {
                Ok(done) => Some(done),
                Err(TryRecvError::Disconnected) => Some(Err("스킬을 받아 오다 멈췄어요. 다시 해 주세요.".into())),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(done) = done {
                self.skill_rx = None;
                match done {
                    Ok(SkillStage::Done(note)) => {
                        self.skill_note = note;
                        self.skill_stage = SkillStage::Idle;
                    }
                    Ok(stage) => {
                        // With a procedure of that name already here: what taking it in would change.
                        self.skill_diff = match (&stage, self.library_at()) {
                            (SkillStage::Review(c), Ok((root, _))) => pado_core::library::diff_with(&root, c),
                            _ => String::new(),
                        };
                        self.skill_stage = stage;
                    }
                    Err(error) => {
                        self.skill_stage = SkillStage::Idle;
                        self.error = error;
                    }
                }
                changed = true;
            }
        }
        if !self.loading && !self.plan_pending && self.root.is_some() {
            let stamp = format!("{}:{}", self.root.as_ref().unwrap().display(), serde_json::to_string(&self.board).unwrap());
            if stamp != self.plan_stamp { let _ = self.check_plan(None); }
        }
        for _ in 0..128 {
            let Ok((event, p)) = self.rx.try_recv() else {
                break;
            };
            changed = true;
            if event == "native-profiles" {
                self.profiles_loading = false;
                if let Some(error) = p["error"].as_str() { self.error = error.into(); }
                else { self.profiles = serde_json::from_value(p["profiles"].clone()).unwrap_or_default(); }
                continue;
            }
            if event == "native-plan-brief" {
                if self.planning.as_deref() != p["token"].as_str() || self.root.as_ref().map(|r| json!(r)) != Some(p["root"].clone()) { continue; }
                self.planning = None;
                if let Some(brief) = p["brief"].as_str() {
                    let writable = self.writable;
                    let selected = self.selected.take();
                    self.writable = false;
                    let profile = std::mem::take(&mut self.profile);
                    let result = self.send_bounded(brief.into(), 64 * 1024, false);
                    self.writable = writable;
                    self.profile = profile;
                    if result.is_ok() {
                        self.planning = self.selected.clone();
                        if let Some(task) = self.tasks.iter_mut().find(|t| t["id"].as_str() == self.selected.as_deref()) {
                            task["title"] = json!(format!("계획: {}", p["goal"].as_str().unwrap_or("").chars().take(24).collect::<String>()));
                        }
                    } else { self.selected = selected; self.error = result.unwrap_err(); }
                } else { self.error = format!("계획 안내문을 만들지 못했어요: {}", p["error"]); }
                continue;
            }
            if event == "native-share" {
                self.share_pending = false;
                let stamp = self.root.as_ref().map(|root| format!("{}:{}", root.display(), serde_json::to_string(&self.board).unwrap())).unwrap_or_default();
                if p["stamp"].as_str() != Some(&stamp) {
                    self.error = "나누는 동안 작업판이 바뀌었어요. 다시 나눠 주세요".into();
                    continue;
                }
                if let Some(error) = p["error"].as_str() {
                    self.error = format!("일을 나누지 못했어요: {error}");
                    continue;
                }
                let title = |id: &str| self.board.items.iter().find(|i| i.id == id).map(|i| i.title.clone()).unwrap_or_default();
                let given = p["result"]["given"].as_array().into_iter().flatten().filter_map(|g| {
                    let (id, agent) = (g["id"].as_str()?, g["agent"].as_str()?);
                    let code = g["code"].as_str().unwrap_or("");
                    let left: Vec<&str> = g["left"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    if left.is_empty() {
                        return Some((id.to_string(), title(id), agent.to_string(), code.to_string()));
                    }
                    // The next agent is told what it starts from, and so is the user before it starts.
                    let note = format!("주의: 앞서 다른 에이전트가 이 일을 하다 오류로 멈췄어요. 그때 바뀐 파일이 그대로 남아 있어요: {}. 그 변경을 먼저 읽고, 이어서 쓸지 고쳐 쓸지 판단해 주세요.", left.join(", "));
                    Some((id.to_string(), format!("{} (앞선 에이전트가 고치다 만 파일 {}개)", title(id), left.len()), agent.to_string(), format!("{note}\n\n{code}")))
                }).collect();
                let held = p["result"]["held"].as_array().into_iter().flatten().filter_map(|h| Some((title(h["id"].as_str()?), h["why"].as_str()?.to_string()))).collect();
                self.share = Some(ShareOut { stamp, given, held });
                // Asked for by "다음 일 자동": the user turned that on, so it starts without
                // being shown, and what waits is not left on screen as a question.
                if std::mem::take(&mut self.share_auto) {
                    if let Err(error) = self.share_start() {
                        self.error = error;
                    }
                    self.share = None;
                }
                continue;
            }
            if event == "native-plan-check" {
                self.plan_pending = false;
                let stamp = self.root.as_ref().map(|root| format!("{}:{}", root.display(), serde_json::to_string(&self.board).unwrap())).unwrap_or_default();
                if p["stamp"].as_str() != Some(&stamp) {
                    if p["assign"].is_string() { self.error = "검사하는 동안 작업판이 바뀌었어요. 다시 넘겨 주세요".into(); }
                    continue;
                }
                self.plan_stamp = stamp;
                if let Some(error) = p["error"].as_str() { self.error = format!("계획을 검사하지 못했어요: {error}"); continue; }
                self.plan_problems = p["result"]["problems"].as_array().cloned().unwrap_or_default();
                if let Some(id) = p["assign"].as_str() {
                    if let Some(stop) = p["result"]["stop"].as_str() { self.error = stop.into(); }
                    else if let Err(error) = self.assign_checked(id, p["result"]["code"].as_str().unwrap_or(""), None) { self.error = error; }
                }
                continue;
            }
            if event == "workspace-loaded" {
                if p["root"].as_str().is_some_and(|root| {
                    self.root
                        .as_ref()
                        .is_none_or(|r| r.to_string_lossy() != root)
                }) {
                    continue;
                }
                self.loading = false;
                if let Some(e) = p["error"].as_str() {
                    self.error = e.into();
                    continue;
                }
                self.tasks = p["tasks"].as_array().cloned().unwrap_or_default();
                self.tasks
                    .sort_by_key(|t| std::cmp::Reverse(t["createdAt"].as_u64().unwrap_or(0)));
                self.tasks.truncate(200);
                self.board = serde_json::from_value(p["board"].clone()).unwrap_or_default();
                self.flow = serde_json::from_value(p["flow"].clone()).unwrap_or_default();
                self.profiles = serde_json::from_value(p["profiles"].clone()).unwrap_or_default();
                // A profile kept from last time that is no longer there is let go, not left to fail a task.
                if p["profiles_error"].is_null() && !self.profile.is_empty() && !self.profiles.iter().any(|profile| profile.id == self.profile) {
                    self.choose_profile("");
                }
                if let Some(error) = p["profiles_error"].as_str() { self.error = error.into(); }
                self.tests = serde_json::from_value(p["tests"].clone()).unwrap_or_default();
                self.copy_ok = p["copies"].as_bool().unwrap_or(false);
                self.leftovers = p["leftovers"].as_array().into_iter().flatten().filter_map(|w| Some((w[0].as_str()?.to_string(), w[1].as_str()?.to_string()))).collect();
                self.leftover_note.clear();
                self.copy_new &= self.copy_ok;
                // An apply or a trial that was running when the app closed did not finish.
                for task in self.tasks.iter_mut().filter(|t| matches!(t["worktree"]["state"].as_str(), Some("applying" | "trying"))) {
                    task["worktree"]["state"] = json!("open");
                }
                self.installed = p["installed"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| Some((v[0].as_str()?.into(), v[1].as_bool()?)))
                    .collect();
                self.dispatch = p["root"].as_str().map(|root| pado_core::dispatch::load(&*self.host, root)).unwrap_or_default();
                continue;
            }
            if event == "native-city" {
                if p["version"].as_u64() == Some(self.city_version) {
                    self.city = p["result"].clone();
                }
                continue;
            }
            if event == "native-chart" {
                if p["version"].as_u64() == Some(self.chart_version) {
                    self.chart = p["result"].clone();
                }
                continue;
            }
            if event == "native-review-files" {
                if p["id"].as_str() == self.selected.as_deref() {
                    self.review_files = serde_json::from_value(p["files"].clone()).unwrap_or_default();
                    self.revert_armed = None;
                }
                continue;
            }
            if event == "native-folder-changes" {
                self.folder_files = serde_json::from_value(p["files"].clone()).unwrap_or_default();
                self.folder_total = p["total"].as_u64().unwrap_or(0) as usize;
                continue;
            }
            if event == "native-review" {
                if p["id"].as_str() == self.selected.as_deref() {
                    self.review = p["text"].as_str().unwrap_or("").into();
                }
                continue;
            }
            if event == "native-storage-auto" {
                self.cleaned = format!("시작하면서 작업 {}개의 브라우저 부속과 캐시 {}를 비웠어요. 로그인은 그대로예요.", p["profiles"].as_u64().unwrap_or(0), crate::native_ui::size_text(p["bytes"].as_u64().unwrap_or(0)));
                continue;
            }
            if event == "native-turn-tests" {
                self.retesting = None;
                let root = self.root.as_ref().map(|r| r.to_string_lossy().to_string());
                if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == p["task"]) {
                    if let Some(check) = task["state"]["items"].as_array_mut().and_then(|items| items.iter_mut().find(|i| i["kind"] == "check" && i["id"] == p["check"])) {
                        check["test"] = p["test"].clone();
                    }
                    self.candidates_stale |= task["compare"]["group"].is_string();
                    if let Some(root) = root {
                        if let Err(error) = save(&*self.host, &root, task) {
                            self.error = error;
                        }
                    }
                }
                continue;
            }
            if event == "native-turn-review" {
                self.reviewing = None;
                let root = self.root.as_ref().map(|r| r.to_string_lossy().to_string());
                if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == p["task"]) {
                    let reviewer = p["reviewer"].as_str().unwrap_or("").to_string();
                    let rule = format!("review-{reviewer}");
                    if let Some(check) = task["state"]["items"].as_array_mut().and_then(|items| items.iter_mut().find(|i| i["kind"] == "check" && i["id"] == p["check"])) {
                        match p["findings"].as_array() {
                            Some(found) => {
                                let mut all: Vec<Value> = check["findings"].as_array().cloned().unwrap_or_default().into_iter().filter(|f| f["rule"] != rule.as_str()).collect();
                                all.extend(found.iter().cloned());
                                check["findings"] = json!(all);
                                check["review"] = json!({"state": "done", "reviewer": reviewer});
                            }
                            None => check["review"] = json!({"state": "error", "reviewer": reviewer, "message": p["error"]}),
                        }
                    }
                    self.candidates_stale |= task["compare"]["group"].is_string();
                    if let Some(root) = root {
                        if let Err(error) = save(&*self.host, &root, task) {
                            self.error = error;
                        }
                    }
                }
                continue;
            }
            if event == "native-turn-end" {
                let root = self.root.as_ref().map(|r| r.to_string_lossy().to_string());
                // Not when the task has gone on to another turn meanwhile.
                if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == p["task"]).filter(|t| !matches!(t["state"]["status"].as_str(), Some("running" | "starting" | "waiting"))) {
                    task["state"]["nativeSnapshotEnd"] = p["tree"].clone();
                    if let Some(root) = root {
                        if let Err(error) = save(&*self.host, &root, task) {
                            self.error = error;
                        }
                    }
                }
                continue;
            }
            if event == "native-turn-check" {
                let root = self.root.as_ref().map(|r| r.to_string_lossy().to_string());
                if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == p["task"]) {
                    let mut check = p["check"].clone();
                    check["kind"] = json!("check");
                    check["id"] = json!(format!("n-{}", now()));
                    check["status"] = json!("done");
                    append(task, check);
                    self.candidates_stale |= task["compare"]["group"].is_string();
                    if let Some(root) = root {
                        if let Err(error) = save(&*self.host, &root, task) {
                            self.error = error;
                        }
                    }
                }
                continue;
            }
            if event == "native-candidates" {
                for row in p["rows"].as_array().into_iter().flatten() {
                    if let Some(task) = row[0].as_str() {
                        self.candidate_files.insert(task.to_string(), row[1].as_u64().map(|n| n as usize));
                        if row[2].is_object() {
                            self.candidate_marks.insert(task.to_string(), row[2].clone());
                        }
                    }
                }
                // Only the tasks that are still there are kept.
                let known: std::collections::HashSet<&str> = self.tasks.iter().filter_map(|t| t["id"].as_str()).collect();
                self.candidate_files.retain(|task, _| known.contains(task.as_str()));
                self.candidate_marks.retain(|task, _| known.contains(task.as_str()));
                continue;
            }
            if event == "native-copies" {
                self.surveying = false;
                if self.root.as_ref().map(|r| r.to_string_lossy().to_string()).as_deref() == p["root"].as_str() {
                    self.copy_survey = serde_json::from_value(p["rows"].clone()).ok();
                }
                continue;
            }
            if event == "native-storage" {
                self.measuring = false;
                self.storage = Some((serde_json::from_value(p["parts"].clone()).unwrap_or_default(), serde_json::from_value(p["plan"].clone()).unwrap_or_default()));
                self.storage_folders = serde_json::from_value(p["folders"].clone()).unwrap_or_default();
                if let Ok(done) = serde_json::from_value::<pado_core::storage::Cleaned>(p["cleaned"].clone()) {
                    self.cleaned = format!("{}개를 지워 {} 비웠어요.{}", done.removed, crate::native_ui::size_text(done.bytes), if done.kept.is_empty() { String::new() } else { format!(" 쓰는 중이라 남긴 것 {}개.", done.kept.len()) });
                }
                if let Some(error) = p["error"].as_str() {
                    self.error = error.into();
                }
                continue;
            }
            if event == "native-together" {
                self.checking_together = false;
                if self.root.as_ref().map(|r| r.to_string_lossy().to_string()).as_deref() != p["root"].as_str() {
                    continue;
                }
                self.together = Some(Together {
                    at: now(),
                    stale: p["stale"].as_array().into_iter().flatten().filter_map(|s| Some((s["item"].as_str()?.to_string(), s["said"].as_array()?.iter().filter_map(|l| l.as_str().map(String::from)).collect()))).collect(),
                    tests: p["tests"]["line"].as_str().unwrap_or("").to_string(),
                    output: p["tests"]["output"].as_str().unwrap_or("").to_string(),
                    failed: p["tests"]["failed"] == true,
                    mixed: p["mixed"].as_u64().unwrap_or(0) as usize,
                });
                continue;
            }
            if event == "native-committed" {
                if self.root.as_ref().map(|r| r.to_string_lossy().to_string()).as_deref() != p["root"].as_str() {
                    continue;
                }
                if let Some(item) = p["item"].as_str().and_then(|id| self.board.items.iter_mut().find(|i| i.id == id)) {
                    match (p["commit"].as_str(), p["error"].as_str()) {
                        (Some(commit), _) => item.commit = commit.chars().take(40).collect(),
                        (_, Some(error)) => item.reason = format!("커밋하지 못했어요: {}", error.chars().take(300).collect::<String>()),
                        _ => {}
                    }
                }
                if let Err(error) = self.save_board() {
                    self.error = error;
                }
                self.hand_next();
                continue;
            }
            if event == "native-settled" {
                let (Some(id), Some(root)) = (p["task"].as_str(), self.root.as_ref()) else { continue };
                if p["root"].as_str() != Some(&*root.to_string_lossy()) {
                    continue;
                }
                let list = |key: &str| p[key].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect::<Vec<_>>();
                let (files, untested) = (list("changed"), list("untested"));
                let breaches: Vec<(String, String, bool)> = p["breaches"].as_array().into_iter().flatten().filter_map(|b| Some((b["item"].as_str()?.to_string(), b["text"].as_str()?.to_string(), b["conflict"] == true))).collect();
                let tests = {
                    use pado_board::rules::Tests;
                    let text = |key: &str| p["tests"][key].as_str().unwrap_or("").to_string();
                    match p["tests"]["state"].as_str() {
                        Some("pass") => Tests::Pass { command: text("command"), seconds: p["tests"]["seconds"].as_u64().unwrap_or(0) },
                        Some("fail") => Tests::Fail { command: text("command"), output: text("output") },
                        Some("timeout") => Tests::Timeout { command: text("command") },
                        Some("error") => Tests::Error { message: text("message") },
                        _ => Tests::None,
                    }
                };
                // None when the look could not be taken (the files' start wasn't known).
                let check: Option<Vec<pado_board::scoring::Finding>> = p["check"].as_array().map(|list| {
                    list.iter().filter_map(|f| {
                        let level = match f["level"].as_str()? {
                            "danger" => pado_board::scoring::Level::Danger,
                            "warn" => pado_board::scoring::Level::Warn,
                            _ => pado_board::scoring::Level::Info,
                        };
                        Some(pado_board::scoring::Finding { level, rule: f["rule"].as_str()?.into(), text: f["text"].as_str()?.into() })
                    }).collect()
                });
                // What the other agent said, on the second pass; nothing on the first.
                let reviewer = self.flow.cross_review.clone();
                let said: Option<Result<Vec<pado_board::scoring::Finding>, String>> = match p["review"]["state"].as_str() {
                    Some("done") => Some(Ok(pado_board::check::review_findings(&reviewer, p["review"]["answer"].as_str().unwrap_or("")))),
                    Some(_) => Some(Err(p["review"]["message"].as_str().unwrap_or("알 수 없는 오류").to_string())),
                    None => None,
                };
                let review_arg = || said.as_ref().map(|r| r.as_ref().map(Vec::as_slice).map_err(String::as_str));
                // Another vendor reads the diff: never the one that wrote it.
                let worker = self.tasks.iter().find(|t| t["id"] == id).and_then(|t| t["agent"]["kind"].as_str()).unwrap_or("").to_string();
                let diff = p["diff"].as_str().unwrap_or("").to_string();
                let can_review = said.is_none() && !reviewer.is_empty() && reviewer != worker && !diff.trim().is_empty();
                let mut ask_review = false;
                let mut done: Vec<String> = vec![];
                let mut back: Vec<(String, String)> = vec![];
                let answer = self.tasks.iter().find(|t| t["id"] == id).and_then(|t| t["state"]["items"].as_array().into_iter().flatten().rev().filter(|i| i["kind"] == "text").find_map(|i| i["text"].as_str().map(String::from))).unwrap_or_default();
                if let (Ok(board), Ok(flow)) = (recast::<_, pado_board::Board>(&self.board), recast::<_, pado_board::Flow>(&self.flow)) {
                    for item in board.items.iter().filter(|i| i.session == id && i.status == pado_board::Status::Doing) {
                        let (mut settled, bounce) = settle(item, &board, &flow, &answer, &tests, check.as_deref(), review_arg(), &files, &untested, now());
                        // It costs the other agent's tokens, so only work that got past the tests is read.
                        let past_tests = bounce.is_none() && (settled.status == pado_board::Status::Done || (settled.status == pado_board::Status::Review && !matches!(settled.stopped, Some(pado_board::Stage::Tests | pado_board::Stage::Result))));
                        if can_review && past_tests {
                            ask_review = true;
                            if let Some(slot) = self.board.items.iter_mut().find(|i| i.id == item.id) {
                                slot.reason = format!("{}가 변경을 검토하는 중이에요…", if reviewer == "codex" { "Codex" } else { "Claude Code" });
                            }
                            continue;
                        }
                        if let Some(text) = bounce {
                            back.push((item.id.clone(), text));
                        }
                        if settled.status == pado_board::Status::Done {
                            done.push(item.id.clone());
                        }
                        // A declaration other code takes was reshaped: said while the item is still open.
                        let mine: Vec<&(String, String, bool)> = breaches.iter().filter(|b| b.0 == item.id).collect();
                        if settled.status == pado_board::Status::Review {
                            for (i, (_, text, _)) in mine.iter().enumerate().take(5) {
                                settled.signals.insert(i, format!("주의: {}", text.chars().take(190).collect::<String>()));
                            }
                            if mine.iter().any(|b| b.2) {
                                settled.reason = "다른 일이 쓰고 있는 선언을 바꿨어요. 아래 '먼저 볼 곳'을 확인해 주세요.".into();
                                settled.stopped = Some(pado_board::Stage::Danger);
                            }
                            settled.signals.truncate(10);
                        }
                        if let Some(error) = p["error"].as_str() {
                            settled.signals.insert(0, format!("주의: 바뀐 파일을 읽지 못했어요 ({})", error.chars().take(120).collect::<String>()));
                        }
                        if let (Ok(settled), Some(slot)) = (recast::<_, board::Item>(&settled), self.board.items.iter_mut().find(|i| i.id == item.id)) {
                            *slot = settled;
                        }
                    }
                }
                // The same event comes back with the reviewer's answer in it, and is judged again then.
                if ask_review {
                    let (host, mut again, cwd) = (self.host.clone(), p.clone(), root.to_string_lossy().to_string());
                    std::thread::spawn(move || {
                        again["review"] = match pado_core::crossreview::run(&cwd, &reviewer, &diff) {
                            Ok(answer) => json!({"state": "done", "answer": answer.chars().take(20_000).collect::<String>()}),
                            Err(error) => json!({"state": "error", "message": error}),
                        };
                        again["diff"] = Value::Null;
                        host.emit("native-settled", again);
                    });
                }
                // Work done in a copy comes into the folder first; its commit and the next item follow that.
                let mut closed = false;
                for id in done {
                    closed |= !self.close_item(&id);
                }
                if !ask_review && self.finished_together() >= 2 {
                    self.check_together(false);
                }
                if closed {
                    self.hand_next();
                }
                // Work that didn't pass goes back to the session that did it, with only what failed.
                let task = id.to_string();
                for (item, text) in back {
                    self.selected = Some(task.clone());
                    if let Err(error) = self.send(text) {
                        if let Some(item) = self.board.items.iter_mut().find(|i| i.id == item) {
                            item.status = "review".into();
                            item.waiting = now();
                            item.reason = format!("돌려보내지 못했어요 ({error}). {}", item.reason);
                        }
                    }
                }
                if let Err(error) = self.save_board() {
                    self.error = error;
                }
                continue;
            }
            // A held browser action is waiting for an answer: the panel comes forward.
            if event == "gate-ask" {
                self.open = true;
                continue;
            }
            if event == "gate-done" {
                continue;
            }
            if event == "native-skill-note" {
                self.skill_note = p["note"].as_str().unwrap_or("").chars().take(600).collect();
                continue;
            }
            if event == "native-market-added" {
                if let Some(repo) = p["repo"].as_str().filter(|r| !self.markets.iter().any(|m| m.eq_ignore_ascii_case(r))) {
                    self.markets.push(repo.to_string());
                    if let Err(error) = self.keep_markets() {
                        self.error = error;
                    }
                }
                continue;
            }
            if event == "native-flow" {
                let short = |v: &Value, most: usize| v.as_str().unwrap_or("").chars().take(most).collect::<String>();
                if let Some(run) = self.flow_run.as_mut() {
                    let step = &p["step"];
                    if !step.is_null() && run.steps.len() < 200 {
                        let how = match step["status"].as_str() { Some("ok") => "됨".to_string(), Some("refused") => "허락하지 않음".to_string(), Some("failed") => format!("실패: {}", short(&step["error"], 200)), _ => String::new() };
                        run.steps.push(format!("{}. {}{}", step["n"].as_u64().unwrap_or(0), short(&step["what"], 200), if how.is_empty() { String::new() } else { format!(" · {how}") }));
                    } else if let Some(error) = p["error"].as_str() {
                        run.done = Some((false, error.chars().take(600).collect()));
                    } else if !p["done"].is_null() {
                        let done = &p["done"];
                        let ok = done["ok"] == true;
                        let said = if ok { let result = short(&done["result"], 600); if result.is_empty() { format!("{}단계를 마쳤어요.", done["steps"].as_u64().unwrap_or(0)) } else { format!("{}단계를 마쳤어요 · 결과: {result}", done["steps"].as_u64().unwrap_or(0)) } } else if done["refused"] == true { format!("멈췄어요: {}", short(&done["error"], 400)) } else { format!("{}번째 단계에서 실패했어요: {}", done["failedStep"].as_u64().unwrap_or(0), short(&done["error"], 400)) };
                        run.done = Some((ok, said));
                    }
                }
                continue;
            }
            if event == "native-desktop-fetch" {
                self.desktop_fetching = false;
                match p["error"].as_str() {
                    Some(error) => self.error = error.into(),
                    None => {
                        // Fetched to be used: on for the next runs.
                        self.desktop = true;
                        self.error.clear();
                    }
                }
                continue;
            }
            if event == "native-models" {
                self.models_reading = false;
                match (p["kind"].as_str(), p["error"].as_str()) {
                    (_, Some(error)) => self.error = error.into(),
                    (Some(kind), None) => {
                        let models: Vec<(String, String)> = serde_json::from_value(p["models"].clone()).unwrap_or_default();
                        if models.is_empty() {
                            self.error = "에이전트가 모델 목록을 알려 주지 않았어요".into();
                        } else {
                            self.agent_models.insert(kind.into(), models);
                        }
                    }
                    _ => {}
                }
                continue;
            }
            if event == "native-acp" {
                if let Some(run) = p["run"].as_str() {
                    let mut turn = crate::acp::Run::new(p["prompt"].as_str().unwrap_or("").into(), p["resume"].as_str().map(String::from), p["read_only"] == true);
                    turn.model = p["model"].as_str().map(String::from);
                    self.acp.insert(run.into(), turn);
                }
                continue;
            }
            if event == "native-leftovers" {
                if self.root.as_ref().map(|r| r.to_string_lossy().to_string()).as_deref() == p["root"].as_str() {
                    self.leftover_note = p["text"].as_str().unwrap_or("").into();
                    if p["problem"] == true {
                        self.error = self.leftover_note.clone();
                    }
                    // Something stayed behind: look again at what is left.
                    if p["again"] == true {
                        if let Some(root) = self.root.clone() {
                            let owned: Vec<String> = self.tasks.iter().filter(|t| t["worktree"]["state"] != "removed").filter_map(|t| t["worktree"]["path"].as_str().map(String::from)).collect();
                            self.leftovers = pado_core::worktree::leftovers(&*self.host, &root.to_string_lossy(), &owned).unwrap_or_default().into_iter().map(|w| (w.path, w.base)).collect();
                        }
                    }
                }
                continue;
            }
            if event == "native-copy" {
                if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == p["task"]) {
                    task["worktree"] = p["worktree"].clone();
                    task["agent"]["cwd"] = p["cwd"].clone();
                }
                continue;
            }
            if event == "native-trial" {
                self.tried_copy(&p);
                continue;
            }
            if event == "native-copy-applied" {
                let Some(id) = p["task"].as_str().map(str::to_string) else { continue };
                self.candidates_stale = true;
                let patch = match p["error"].as_str() {
                    Some(error) => json!({"state": "open", "result": {"tone": "error", "text": format!("가져오지 못했어요: {error}")}}),
                    None => {
                        let (files, conflicts) = (p["files"].as_array().map_or(0, Vec::len), p["conflicts"].as_array().cloned().unwrap_or_default());
                        let result = if files == 0 {
                            json!({"tone": "info", "text": "가져올 변경이 없어요."})
                        } else if !conflicts.is_empty() {
                            json!({"tone": "error", "text": format!("{files}개 파일을 가져왔어요. 폴더에서도 바뀐 {}개 파일에 충돌 표시가 생겼으니 확인해 주세요: {}", conflicts.len(), conflicts.iter().filter_map(Value::as_str).take(20).collect::<Vec<_>>().join(", "))})
                        } else {
                            json!({"tone": "info", "text": format!("{files}개 파일을 원래 폴더에 가져왔어요. 커밋은 하지 않았어요.")})
                        };
                        let applied = self.tasks.iter().find(|t| t["id"] == *id).and_then(|t| t["worktree"]["applied"].as_u64()).unwrap_or(0) + u64::from(files > 0);
                        json!({"state": "open", "base": p["base"], "result": result, "applied": applied})
                    }
                };
                self.patch_copy(&id, patch);
                if p["error"].is_null() && p["files"].as_array().is_some_and(|f| !f.is_empty()) && p["conflicts"].as_array().is_none_or(|c| c.is_empty()) {
                    self.note_direct(&id, true, "brought-in");
                }
                // A board item closed on this work: with it in the folder, its files are committed
                // and the copy, now holding nothing the folder lacks, goes. Trouble bringing it in
                // puts the item back in front of the user.
                if let Some(item) = p["item"].as_str().map(str::to_string) {
                    let conflicts: Vec<&str> = p["conflicts"].as_array().into_iter().flatten().filter_map(Value::as_str).take(20).collect();
                    if let Some(error) = p["error"].as_str() {
                        self.copy_trouble(&item, format!("복사본의 변경을 원래 폴더로 가져오지 못했어요: {}", error.chars().take(300).collect::<String>()));
                    } else if !conflicts.is_empty() {
                        self.copy_trouble(&item, format!("복사본을 가져오다 폴더에서도 바뀐 파일에 충돌 표시가 생겼어요. 폴더에서 고친 뒤 다시 완료해 주세요: {}", conflicts.join(", ")));
                    } else {
                        let commits = self.board.commit && self.board.items.iter().any(|i| i.id == item && i.commit.is_empty() && i.changed.iter().any(|f| !f.starts_with('/') && !f.contains(':')));
                        self.commit_item(&item);
                        if !self.board.items.iter().any(|i| i.session == id && i.id != item && matches!(i.status.as_str(), "doing" | "review")) {
                            if let Err(error) = self.remove_copy(&id) {
                                self.error = error;
                            }
                        }
                        // The next item's copy starts at the latest commit: after this one's, when there is one.
                        if !commits {
                            self.hand_next();
                        }
                    }
                }
                continue;
            }
            if event == "native-snapshot" {
                if let (Some(run), Some(s)) = (p["run"].as_str(), p["snapshot"].as_str()) {
                    self.snapshots.insert(run.into(), s.into());
                    if let Some((id, _)) = self.runs.get(run) {
                        if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == *id) {
                            task["state"]["nativeSnapshot"] = json!(s);
                            task["state"]["nativeSnapshotEnd"] = Value::Null;
                        }
                    }
                }
                continue;
            }
            let Some(run) = p["id"].as_str() else {
                continue;
            };
            let Some((id, kind)) = self.runs.get(run).cloned() else {
                continue;
            };
            let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == id) else {
                continue;
            };
            if event == "agent-line" {
                let Ok(message) = serde_json::from_str::<Value>(p["line"].as_str().unwrap_or(""))
                else {
                    continue;
                };
                // An agent that says how much of its limit is used: kept as it said it.
                if let Some(windows) = pado_core::limits::reported_in(&message, now()) {
                    if let Some((_, kind)) = self.runs.get(run) {
                        self.limit_reported.insert(kind.clone(), windows);
                    }
                }
                // An agent that speaks ACP: its line becomes things to do (acp.rs).
                if let Some(turn) = self.acp.get_mut(run) {
                    use crate::acp::Step;
                    for step in crate::acp::step(turn, &message) {
                        match step {
                            Step::Send(line) => {
                                let _ = agent::send(&self.state, run, line);
                            }
                            Step::Text(text) => {
                                // Its words arrive in pieces: they continue the text being shown.
                                let last = task["state"]["items"].as_array_mut().and_then(|items| items.last_mut()).filter(|last| turn.streaming && last["kind"] == "text");
                                match last {
                                    Some(last) => last["text"] = json!(format!("{}{}", last["text"].as_str().unwrap_or(""), text).chars().take(16000).collect::<String>()),
                                    None => append(task, text_item(&text, "text")),
                                }
                                turn.streaming = true;
                                task["state"]["status"] = json!("running");
                            }
                            Step::Tool(text) => {
                                turn.streaming = false;
                                append(task, text_item(&format!("· {text}"), "notice"));
                            }
                            Step::Ask(mut ask) => {
                                ask["run"] = json!(run);
                                // When it was asked: the wait for an answer is the user's time, not the agent's.
                                ask["asked"] = json!(now());
                                if self.permissions.len() >= 32 || ask["input"].to_string().len() > 128 * 1024 {
                                    let _ = agent::send(&self.state, run, crate::acp::answer(&ask["request_id"], &ask["acp"], false));
                                } else if self.pending.is_none() {
                                    self.pending = Some(ask);
                                } else {
                                    self.permissions.push_back(ask);
                                }
                                task["state"]["status"] = json!("waiting");
                            }
                            Step::Session(session) => task["state"]["sessionId"] = json!(session),
                            Step::Models(offered) => {
                                self.agent_models.insert(kind.clone(), offered);
                            }
                            Step::Done { stop, usage } => {
                                add_usage(task, &usage);
                                match stop.as_str() {
                                    "refusal" => append(task, text_item("에이전트가 이 요청을 거절했어요.", "notice")),
                                    "max_tokens" | "max_turn_requests" => append(task, text_item("한도에 닿아 중간에 멈췄어요. 이어서 말하면 계속해요.", "notice")),
                                    _ => {}
                                }
                                // The turn is over; the agent's process is ended, which closes the run.
                                agent::kill(&self.state, run);
                            }
                            Step::Failed(error) => {
                                task["state"]["status"] = json!("error");
                                append(task, text_item(&error, "notice"));
                                agent::kill(&self.state, run);
                            }
                        }
                    }
                }
                if matches!(message["type"].as_str(), Some("turn.failed" | "error"))
                    || message["is_error"] == true
                {
                    task["state"]["status"] = json!("error");
                    // Said once: Codex tells the same failure in two lines, one of them without a text.
                    let said = error_text(&message);
                    if pado_core::limits::is_limit_message(&said) {
                        if let Some(kind) = task["agent"]["kind"].as_str() {
                            self.limit_seen.push(kind.to_string());
                        }
                    }
                    let repeated = task["state"]["items"].as_array().and_then(|items| items.last()).is_some_and(|last| last["text"].as_str() == Some(said.as_str()));
                    if !said.is_empty() && !repeated {
                        append(task, text_item(&said, "notice"));
                    }
                }
                if let Some(session) = message["session_id"]
                    .as_str()
                    .or(message["thread_id"].as_str())
                {
                    task["state"]["sessionId"] = json!(session);
                }
                if message["type"] == "control_request"
                    && message["request"]["subtype"] == "can_use_tool"
                {
                    let ask = json!({"run":run,"request_id":message["request_id"],"tool":message["request"]["tool_name"],"input":message["request"]["input"],"asked":now()});
                    if self.permissions.len() >= 32 || ask["input"].to_string().len() > 128 * 1024 {
                        let _=agent::send(&self.state,run,json!({"type":"control_response","response":{"subtype":"success","request_id":message["request_id"],"response":{"behavior":"deny","message":"권한 요청 대기 한도 초과"}}}).to_string());
                    } else if self.pending.is_none() {
                        self.pending = Some(ask);
                    } else {
                        self.permissions.push_back(ask);
                    }
                    task["state"]["status"] = json!("waiting");
                }
                for text in output_text(&message, &kind) {
                    append(task, text_item(&text, "text"));
                }
                // What the turn cost, as each agent reports it at the end of a turn.
                if (kind == "claude" && message["type"] == "result") || (kind == "codex" && message["type"] == "turn.completed") {
                    add_usage(task, &message["usage"]);
                }
                if kind == "claude" && message["type"] == "result" {
                    agent::close_input(&self.state, run);
                }
            } else if event == "agent-exit" || event == "native-failed" {
                self.busy.remove(&id);
                self.candidates_stale |= task["compare"]["group"].is_string();
                self.runs.remove(run);
                let stopped = self.cancelled.remove(run).is_some_and(|c| c.load(Ordering::Relaxed));
                let snapshot = self.snapshots.remove(run).or_else(|| task["state"]["nativeSnapshot"].as_str().map(String::from));
                self.permissions.retain(|p| p["run"] != run);
                if self.pending.as_ref().is_some_and(|p| p["run"] == run) {
                    self.pending = self.permissions.pop_front();
                }
                // An ACP turn that ended properly had its process ended by us: not a failure.
                let finished = self.acp.remove(run).is_some_and(|turn| turn.done);
                let said = task["state"]["status"] == "error";
                let failed = event == "native-failed"
                    || (p["code"].as_i64().is_some_and(|n| n != 0) && !finished)
                    || said;
                task["state"]["status"] = json!(if failed { "error" } else { "idle" });
                // What went wrong is already on screen when the turn itself said it: the process
                // ending after that adds nothing, unless it has words of its own.
                let nothing_more = said && !stopped && [&p["error"], &p["stderr"]].iter().all(|text| text.as_str().is_none_or(|t| t.trim().is_empty()));
                if failed && !nothing_more {
                    append(
                        task,
                        text_item(
                            // A stop the user asked for is said as that, not as an empty error.
                            Some("멈췄어요.").filter(|_| stopped)
                                .or(p["error"].as_str().filter(|e| !e.trim().is_empty()))
                                .or(p["stderr"].as_str().filter(|e| !e.trim().is_empty()))
                                .unwrap_or("에이전트 실행 오류"),
                            "notice",
                        ),
                    );
                }
                if self.planning.as_deref() == Some(&id) {
                    let answer = task["state"]["items"].as_array().into_iter().flatten().rev().filter(|i| i["kind"] == "text").find_map(|i| i["text"].as_str()).unwrap_or("").to_string();
                    let snapshot = task.clone();
                    if let Some(root) = self.root.as_ref() { if let Err(error) = save(&*self.host, &root.to_string_lossy(), &snapshot) { self.error = error; } }
                    self.planning = None;
                    let result = if failed || stopped { Err("계획 세우기가 멈췄어요. 작업판은 그대로예요".into()) } else { planned_items(&answer, self.board.items.len(), now()).map(|items| self.board.items.extend(items)) };
                    if let Err(error) = result { self.error = error; }
                    if let Err(error) = self.save_board() { self.error = error; }
                    continue;
                }
                // The tests run only for work that says it is done and whose item asked for them.
                let said_done = matches!(
                    task["state"]["items"].as_array().into_iter().flatten().rev().filter(|i| i["kind"] == "text").find_map(|i| i["text"].as_str()).and_then(pado_board::rules::parse_reply),
                    Some(pado_board::rules::Reply::Done(_))
                );
                let run_tests = !failed && said_done && self.board.items.iter().any(|i| i.session == id && i.status == "doing" && i.tests);
                let mut waiting = false;
                let failed_kind = task["agent"]["kind"].as_str().unwrap_or("").to_string();
                for item in self
                    .board
                    .items
                    .iter_mut()
                    .filter(|i| i.session == id && i.status == "doing")
                {
                    if failed {
                        // Remembered, so the item is not given to the same agent again. A stop
                        // the user asked for is not the agent's failure.
                        if !stopped && !failed_kind.is_empty() {
                            self.share_failed.push((item.id.clone(), failed_kind.clone()));
                            let extra = self.share_failed.len().saturating_sub(200);
                            self.share_failed.drain(..extra);
                        }
                        item.status = "blocked".into();
                        item.stopped = "work".into();
                        item.reason = "에이전트가 오류로 멈췄어요. 대화에서 무슨 일인지 확인해 주세요.".into();
                    } else {
                        // What it changed is read off the folder first; the item is judged when that arrives.
                        item.reason = if run_tests && item.tests { "테스트를 돌리고 바뀐 파일을 확인하는 중이에요…" } else { "바뀐 파일을 확인하는 중이에요…" }.into();
                        waiting = true;
                    }
                }
                // The folder as the turn left it, kept so that what changes afterwards (the user's
                // own edits, say) is not taken for the turn's. Mostly the same tree the next turn
                // starts from, so it costs next to nothing to keep.
                if let (Some(root), true) = (self.root.clone(), snapshot.is_some()) {
                    let place = task_place(&*self.host, task, &root.to_string_lossy()).unwrap_or_else(|_| root.to_string_lossy().to_string());
                    let (host, task_id) = (self.host.clone(), id.clone());
                    std::thread::spawn(move || {
                        if let Ok(tree) = pado_core::checkpoint::take(&*host, &place) {
                            host.emit("native-turn-end", json!({"task": task_id, "tree": tree}));
                        }
                    });
                }
                // A task that isn't a board item's work gets a look of its own when its turn ends:
                // what it changed is read for risk signals, and the project's confirmed tests run.
                if !failed && !stopped && !waiting && !self.board.items.iter().any(|i| i.session == id) {
                    if let (Some(root), Some(tree)) = (self.root.clone(), snapshot.clone()) {
                        let place = task_place(&*self.host, task, &root.to_string_lossy()).unwrap_or_else(|_| root.to_string_lossy().to_string());
                        let (host, index, task_id) = (self.host.clone(), self.index.clone(), id.clone());
                        std::thread::spawn(move || {
                            if let Some(check) = turn_check(&*host, &index, &root, &place, &tree) {
                                host.emit("native-turn-check", json!({"task": task_id, "check": check}));
                            }
                        });
                    }
                }
                if waiting {
                    if let Some(root) = self.root.clone() {
                        // A task in a copy of its own is judged there: its tests, and what it changed.
                        let place = task_place(&*self.host, task, &root.to_string_lossy()).map(PathBuf::from).unwrap_or_else(|_| root.clone());
                        let (host, index, task_id) = (self.host.clone(), self.index.clone(), id.clone());
                        let board = recast::<_, pado_board::Board>(&self.board).ok();
                        let want_diff = !self.flow.cross_review.is_empty();
                        std::thread::spawn(move || {
                            let root_text = root.to_string_lossy().to_string();
                            let place_text = place.to_string_lossy().to_string();
                            let in_copy = place != root;
                            let snapshot_for_read = snapshot.clone();
                            // The command the user confirmed for this project, and no other.
                            let tests = if !run_tests {
                                json!({"state": "none"})
                            } else {
                                match pado_core::testrun::run(&*host, &place_text) {
                                    Ok(run) if run.timed_out => json!({"state": "timeout", "command": run.command}),
                                    Ok(run) if run.success => json!({"state": "pass", "command": run.command, "seconds": run.seconds}),
                                    Ok(run) => json!({"state": "fail", "command": run.command, "output": run.output}),
                                    Err(error) if error.contains("확인한 테스트 명령이 없어요") => json!({"state": "none"}),
                                    Err(error) => json!({"state": "error", "message": error}),
                                }
                            };
                            let changed = match snapshot {
                                Some(snapshot) => pado_core::checkpoint::diff(&*host, &place_text, &snapshot).map(|c| c.into_iter().take(500).map(|c| (c.path, c.status)).collect::<Vec<_>>()),
                                None => Err("이 작업에는 시작할 때의 기록이 없어요".into()),
                            };
                            let before_tree = snapshot_for_read.clone();
                            let (changed, error) = match changed {
                                Ok(files) => (files, None),
                                Err(error) => (vec![], Some(error)),
                            };
                            // The look at the changed text: each file as it was and as it is. Without
                            // the folder's start there is nothing to compare, and no look is claimed.
                            let mut diff = String::new();
                            let check = match (&before_tree, &error) {
                                (Some(tree), None) => {
                                    let looked: Vec<pado_board::check::Changed> = changed.iter().take(pado_index::board::CHANGED_LOOKED_AT).map(|(path, status)| pado_board::check::Changed {
                                        path: path.clone(),
                                        before: if status == "A" { None } else { pado_core::checkpoint::read(&*host, &place_text, tree, path).ok().flatten() },
                                        after: if status == "D" { None } else { std::fs::read_to_string(place.join(path)).ok().map(|t| t.chars().take(400_000).collect()) },
                                    }).collect();
                                    let found: Vec<Value> = pado_board::check::risk_signals(&looked).into_iter().map(|f| json!({"level": match f.level { pado_board::scoring::Level::Danger => "danger", pado_board::scoring::Level::Warn => "warn", _ => "info" }, "rule": f.rule, "text": f.text})).collect();
                                    if want_diff {
                                        diff = pado_board::check::diff_text(&looked, pado_core::crossreview::DIFF_LIMIT);
                                    }
                                    json!(found)
                                }
                                _ => Value::Null,
                            };
                            let changed: Vec<String> = changed.into_iter().map(|(path, _)| path).collect();
                            // Each changed file as it was when the work began, to see what was reshaped.
                            let mut breaches = vec![];
                            if let (Some(mut board), Some(tree)) = (board, before_tree) {
                                let before: Vec<(String, String)> = changed.iter().take(pado_index::board::CHANGED_LOOKED_AT).filter_map(|path| pado_core::checkpoint::read(&*host, &place_text, &tree, path).ok().flatten().map(|text| (path.clone(), text))).collect();
                                let ids: Vec<String> = board.items.iter().filter(|i| i.session == task_id && i.status == pado_board::Status::Doing).map(|i| i.id.clone()).collect();
                                for id in ids {
                                    let own: Vec<String> = board.item(&id).map(|item| pado_board::rules::own_changes(item, &board, &changed).into_iter().map(String::from).collect()).unwrap_or_default();
                                    if let Some(item) = board.items.iter_mut().find(|i| i.id == id) {
                                        item.changed = own;
                                    }
                                    // The chart reads the open folder, which a copy's work has not reached yet:
                                    // reshaped declarations are looked for only for work done in the folder.
                                    let found = if in_copy { vec![] } else { index.with_index(&root, |index| pado_index::board::breaches(index, &root, &board, &id, &before)).unwrap_or_default() };
                                    breaches.extend(found.into_iter().map(|b| json!({"item": id, "text": b.text, "conflict": b.conflict})));
                                }
                            }
                            let look: Vec<String> = changed.iter().take(60).cloned().collect();
                            let untested = index.with_index(&root, |i| i.untested(&look).unwrap_or_default().into_iter().map(String::from).collect::<Vec<_>>()).unwrap_or_default();
                            host.emit("native-settled", json!({"task": task_id, "root": root_text, "changed": changed, "untested": untested, "breaches": breaches, "tests": tests, "check": check, "diff": diff, "error": error}));
                        });
                    }
                }
                let snapshot = task.clone();
                if let Some(root) = self.root.as_ref() {
                    if let Err(error) = save(&*self.host, &root.to_string_lossy(), &snapshot) {
                        self.error = error;
                    }
                }
                if let Err(error) = self.save_board() {
                    self.error = error;
                }
                if event == "agent-exit" || event == "native-failed" {
                    self.send_queued(&id);
                }
            }
        }
        changed
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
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

/// "1.2만", "3,400": short enough for a card.
pub fn count_text(n: u64) -> String {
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
        ("이 작업의 복사본 안".into(), false)
    } else if root.is_some_and(|r| places::inside(r, path)) {
        ("열린 폴더 안".into(), copy.is_some())
    } else {
        ("열린 폴더 밖".into(), true)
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
        return Err(format!("작업 공간 읽기 실패: {}", w.error));
    }
    let tasks = w.tasks.len();
    let items = w.board.items.len();
    w.query_chart("total".into());
    while w.chart.is_null() && start.elapsed() < std::time::Duration::from_secs(20) {
        w.poll();
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    if w.chart["error"].is_string() || w.chart.is_null() {
        return Err(format!("해도 검증 실패: {}", w.chart));
    }
    if with_agent {
        w.send("네이티브 연결 검증입니다. 파일 수정과 셸 명령 없이 chart MCP의 chart_calls(name: add, direction: incoming)와 chart_trace(from: total, to: add)를 사용하고 호출 위치를 한 문장으로 알려 주세요.".into())?;
        let run = std::time::Instant::now();
        while !w.busy.is_empty() && run.elapsed() < std::time::Duration::from_secs(120) {
            w.poll();
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        if !w.busy.is_empty() {
            w.stop();
            return Err("에이전트 왕복 시간 초과".into());
        }
        let task = w.active().ok_or("에이전트 작업이 없어요")?;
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
            .ok_or("에이전트 응답이 없어요")?;
        return Ok(
            json!({"stored_tasks_loaded":tasks,"board_items_loaded":items,"graph_nodes":w.chart["nodes"].as_array().map(Vec::len),"agent_reply":reply,"gui_verified":false}),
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
    let shape = "이름 = 명령 꼴로 적어 주세요 (예: docs = npx -y @acme/docs-mcp || LOG=warn || secret API_KEY=…)";
    let mut parts = line.split(" || ");
    let (name, what) = parts.next().and_then(|first| first.split_once('=')).map(|(n, w)| (n.trim(), w.trim())).filter(|(n, w)| !n.is_empty() && !w.is_empty()).ok_or(shape)?;
    let remote = what.starts_with("http://") || what.starts_with("https://");
    let (mut named, mut secrets) = (std::collections::BTreeMap::new(), vec![]);
    for part in parts.map(str::trim).filter(|p| !p.is_empty()) {
        let (secret, pair) = match part.strip_prefix("secret ") {
            Some(rest) => (true, rest.trim()),
            None => (false, part),
        };
        let (key, value) = pair.split_once('=').map(|(k, v)| (k.trim(), v.trim())).filter(|(k, v)| !k.is_empty() && !v.is_empty()).ok_or("변수는 이름=값 꼴로 적어 주세요 (비밀값은 앞에 secret)")?;
        if named.insert(key.to_string(), value.to_string()).is_some() {
            return Err(format!("{key}를 두 번 적었어요"));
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
