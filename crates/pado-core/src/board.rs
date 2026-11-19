//! The work board (docs/multi-session-plan.md, step 2): the open folder's shared list of things to
//! do, with what must be done first, who has each one, and a short result. Sessions don't talk to
//! each other; they get one item and leave a result here. Kept as JSON in Pado's data folder (R6),
//! with a progress log beside it, one line per event (R7), whose oldest lines are dropped once it
//! is long so the folder stops growing. Pado, not the agent,
//! decides when an item is done (R5); that logic is on the page (src/agents/board.ts), and this
//! file only stores what it is given after checking its shape.
use crate::Host;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::folders::folder_dir;
use crate::places::{Workspaces, check_place};
use crate::worktree::git;

const MAX_ITEMS: usize = 200;
/// A result is a pointer and a line, never the work itself (R3, R9). The flow sets the limit a
/// worker is held to; this is the most the file will hold.
pub const RESULT_LIMIT: usize = 1000;
const STATUSES: [&str; 5] = ["todo", "doing", "review", "done", "blocked"];

#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Item {
    pub id: String,
    pub title: String,
    /// What and why, short; long material is pointed to (R2, R3).
    pub goal: String,
    /// What the worker must hand back (R9).
    pub output: String,
    /// Done only once the project's confirmed test command passes.
    pub tests: bool,
    /// Something the user looks at themself before it counts as done.
    pub manual: String,
    /// Items that must be done first.
    pub after: Vec<String>,
    /// The session profile it wants, by id; empty for any.
    pub profile: String,
    /// Files and folders it may touch; overlapping items don't run at the same time.
    pub files: Vec<String>,
    /// The task (session) that has it.
    pub session: String,
    pub status: String,
    pub result: String,
    /// Files changed while it was worked on, relative to the session's folder.
    pub changed: Vec<String>,
    pub commit: String,
    /// What the check found, in one line.
    pub checked: String,
    /// Why it is blocked or waiting for the user.
    pub reason: String,
    /// The user must decide something before it can start.
    pub decision: bool,
    /// How many times Pado sent it back to the worker.
    pub bounces: u32,
    /// The step of the flow it last stopped at ("result", "tests", "review", "danger", "manual", "work").
    pub stopped: String,
    /// The checking steps that really ran for it ("tests", "review", "danger"); a step that was
    /// skipped, or stood in for by the user, isn't shown as passed.
    pub ran: Vec<String>,
    /// What the turn's check found that a person should see, worst first.
    pub signals: Vec<String>,
    /// When it began waiting for the user to look (ms since 1970); 0 when it isn't.
    pub waiting: u64,
    pub updated: u64,
}

/// One look the user took at an item that waited for them (src/agents/boardLogic.ts counts them).
#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Review {
    pub at: u64,
    /// How long the item had waited, in seconds.
    pub waited: u64,
    pub bounces: u32,
    /// What the report flagged about it.
    pub flags: Vec<String>,
    pub sent_back: bool,
}

/// What a worker did before its first edit (src/agents/boardLogic.ts counts and averages them).
#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Start {
    pub at: u64,
    pub packet: bool,
    pub reads: u32,
    pub own: u32,
    pub searches: u32,
    pub commands: u32,
}

/// The most looks and holds a board keeps; the page drops older ones before it saves.
const REVIEW_KEEP: usize = 200;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Board {
    pub v: u32,
    /// Commit each item's files when it is done (one item, one commit).
    pub commit: bool,
    pub items: Vec<Item>,
    /// The user's last looks at waiting items, oldest first.
    pub reviews: Vec<Review>,
    /// When the review queue's limit held new work back (ms since 1970), oldest first.
    pub holds: Vec<u64>,
    /// What workers did before their first edit, oldest first.
    pub starts: Vec<Start>,
}

impl Default for Board {
    fn default() -> Self {
        Board {
            v: 1,
            commit: false,
            items: vec![],
            reviews: vec![],
            holds: vec![],
            starts: vec![],
        }
    }
}

fn check(b: &Board) -> Result<(), String> {
    if b.items.len() > MAX_ITEMS {
        return Err(format!("할 일은 {MAX_ITEMS}개까지 둘 수 있어요"));
    }
    if b.reviews.len() > REVIEW_KEEP
        || b.holds.len() > REVIEW_KEEP
        || b.starts.len() > REVIEW_KEEP
        || b.reviews
            .iter()
            .any(|r| r.flags.len() > 8 || r.flags.iter().any(|f| f.len() > 20))
    {
        return Err("검토 기록이 너무 많아요".into());
    }
    let mut ids = HashSet::new();
    for i in &b.items {
        if i.id.is_empty()
            || i.id.len() > 40
            || !i.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return Err(format!("잘못된 할 일 id: {}", i.id));
        }
        if !ids.insert(i.id.as_str()) {
            return Err(format!("같은 id가 두 번 있어요: {}", i.id));
        }
        if i.title.trim().is_empty() || i.title.chars().count() > 120 {
            return Err("할 일 제목을 120자 안으로 적어 주세요".into());
        }
        if i.stopped.len() > 20 {
            return Err(format!("알 수 없는 단계: {}", i.stopped));
        }
        if !STATUSES.contains(&i.status.as_str()) {
            return Err(format!("알 수 없는 상태: {}", i.status));
        }
        if i.result.chars().count() > RESULT_LIMIT {
            return Err(format!("'{}'의 결과가 {RESULT_LIMIT}자를 넘어요", i.title));
        }
        if i.goal.chars().count() > 2000
            || i.output.chars().count() > 300
            || i.manual.chars().count() > 300
            || i.reason.chars().count() > 600
            || i.checked.chars().count() > 300
        {
            return Err(format!(
                "'{}'에 너무 긴 칸이 있어요. 긴 자료는 파일이나 기억 메모를 가리켜 주세요",
                i.title
            ));
        }
        if i.files.len() > 50
            || i.changed.len() > 500
            || i.after.len() > 50
            || i.ran.len() > 10
            || i.signals.len() > 10
            || i.signals.iter().any(|s| s.chars().count() > 200)
        {
            return Err(format!("'{}'에 항목이 너무 많아요", i.title));
        }
    }
    for i in &b.items {
        if let Some(missing) = i
            .after
            .iter()
            .find(|a| !ids.contains(a.as_str()) || **a == i.id)
        {
            return Err(format!(
                "'{}'가 없는 일이나 자기 자신을 기다려요: {missing}",
                i.title
            ));
        }
    }
    if let Some(title) = cycle(b) {
        return Err(format!("선후 관계가 돌고 돌아요: '{title}'"));
    }
    Ok(())
}

/// The title of an item that waits, directly or not, for itself.
fn cycle(b: &Board) -> Option<String> {
    let after: HashMap<&str, &Item> = b.items.iter().map(|i| (i.id.as_str(), i)).collect();
    // 0 unseen, 1 on the path, 2 finished.
    let mut mark: HashMap<&str, u8> = HashMap::new();
    fn visit<'a>(
        id: &'a str,
        after: &HashMap<&'a str, &'a Item>,
        mark: &mut HashMap<&'a str, u8>,
    ) -> bool {
        match mark.get(id) {
            Some(1) => return true,
            Some(2) => return false,
            _ => {}
        }
        mark.insert(id, 1);
        let looped = after
            .get(id)
            .is_some_and(|i| i.after.iter().any(|a| visit(a.as_str(), after, mark)));
        mark.insert(id, 2);
        looped
    }
    b.items
        .iter()
        .find(|i| visit(i.id.as_str(), &after, &mut mark))
        .map(|i| i.title.clone())
}

/// The file in a folder's board directory that [`lock_file`] holds.
const LOCK_NAME: &str = "board.lock";
/// How long a write waits for another (the app, or a team MCP server in its own process) to
/// finish with the same files before it gives up.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// A lock on a file that other processes respect: held while a folder's board files, or the
/// app's state, are read and written again, so a change made in between can't be lost. The OS
/// lets go when the holder exits, so a crash can't leave it stuck.
pub struct FileLock(#[allow(dead_code)] std::fs::File);

/// Takes the lock kept in `path` (an empty file beside what it guards), waiting for whoever has
/// it. `shared` for reading: readers don't wait for each other.
pub fn lock_file(path: &Path, shared: bool) -> Result<FileLock, String> {
    use std::fs::TryLockError;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let start = std::time::Instant::now();
    loop {
        // Opening can fail for a moment too on Windows, while something else has the file open.
        let file = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path);
        if let Ok(file) = file {
            match if shared { file.try_lock_shared() } else { file.try_lock() } {
                Ok(()) => return Ok(FileLock(file)),
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(e)) => return Err(e.to_string()),
            }
        }
        if start.elapsed() > LOCK_WAIT {
            return Err("다른 곳에서 같은 파일을 쓰고 있어요. 잠시 뒤 다시 해 주세요".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// Writes `text` beside `path` and moves it into place, so a reader sees the old file or the new
/// one and never half of either. Moving over a file another program has open (a virus scanner, an
/// editor) can fail for a moment on Windows, so it is tried again a few times.
pub fn replace_file(path: &Path, text: &str) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    let mut tries = 0;
    loop {
        match std::fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(_) if tries < 50 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e.to_string());
            }
        }
    }
}

fn dir(app: &dyn Host, root: &str) -> Result<PathBuf, String> {
    let base = app.data_dir()?;
    Ok(folder_dir(&base.join("boards"), root))
}

fn tail(path: &std::path::Path, n: usize) -> Vec<String> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    lines[lines.len().saturating_sub(n)..]
        .iter()
        .map(|l| l.to_string())
        .collect()
}

/// The flow: the rules every item of this folder's board goes through, as data the user can see
/// and change (src/agents/boardLogic.ts applies them). It decides how much Pado checks before an
/// item closes, so it is kept apart from the board, where the page can't write it, and a change
/// that checks less is shown in a native dialog first.
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Flow {
    /// How many times Pado sends an item back to its worker before asking the user.
    pub bounce_limit: u32,
    /// The longest result a worker may leave, in characters.
    pub result_limit: u32,
    /// Danger findings in a turn's check wait for the user.
    pub danger_review: bool,
    /// An item that wants tests waits for the user when the project has no confirmed test command.
    pub no_tests_review: bool,
    /// Another vendor's agent reads the diff before an item closes: "", "claude" or "codex".
    pub cross_review: String,
    /// When an item closes, its session gets the next ready one without being asked.
    pub auto_next: bool,
    /// No new item is handed out while this many wait for the user to look; 0 for no limit.
    pub review_limit: u32,
}

impl Default for Flow {
    fn default() -> Self {
        Flow {
            bounce_limit: 2,
            result_limit: 300,
            danger_review: true,
            no_tests_review: true,
            cross_review: String::new(),
            auto_next: false,
            review_limit: 3,
        }
    }
}

fn check_flow(f: &Flow) -> Result<(), String> {
    if f.bounce_limit > 5 {
        return Err("돌려보내기는 5번까지 정할 수 있어요".into());
    }
    if !(100..=RESULT_LIMIT as u32).contains(&f.result_limit) {
        return Err(format!(
            "결과 길이는 100자에서 {RESULT_LIMIT}자 사이로 정해 주세요"
        ));
    }
    if !["", "claude", "codex"].contains(&f.cross_review.as_str()) {
        return Err(format!("알 수 없는 검토자: {}", f.cross_review));
    }
    if f.review_limit > 20 {
        return Err("검토 줄 한도는 20개까지 정할 수 있어요".into());
    }
    Ok(())
}

/// What `new` checks less, or does more on its own, than `old`: the lines the dialog lists.
fn loosened(old: &Flow, new: &Flow) -> Vec<&'static str> {
    let mut out = vec![];
    if old.danger_review && !new.danger_review {
        out.push("검사에서 위험 신호가 나와도 사용자 확인 없이 끝내요");
    }
    if old.no_tests_review && !new.no_tests_review {
        out.push("테스트 명령이 없으면 테스트 없이 끝내요");
    }
    if !old.cross_review.is_empty() && new.cross_review.is_empty() {
        out.push("다른 회사 에이전트의 교차 검토를 하지 않아요");
    }
    if !old.auto_next && new.auto_next {
        out.push("일이 끝나면 묻지 않고 다음 일을 같은 세션에 넘겨요");
    }
    out
}

fn read_flow(dir: &std::path::Path) -> Flow {
    std::fs::read_to_string(dir.join("flow.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Saves the folder's flow. Returns None when the user declines a change that checks less.
pub fn board_flow_set(
    app: &dyn Host,
    state: &Workspaces,
    root: String,
    flow: Flow,
) -> Result<Option<Flow>, String> {
    check_place(app, state, &root)?;
    check_flow(&flow)?;
    let dir = dir(app, &root)?;
    let less = loosened(&read_flow(&dir), &flow);
    if !less.is_empty() {
        let list = less
            .iter()
            .map(|l| format!("- {l}"))
            .collect::<Vec<_>>()
            .join("\n");
        let text = format!("이 폴더의 작업판 흐름을 이렇게 바꿀까요?\n\n{list}\n\n폴더: {root}");
        let ok = app.confirm(&crate::Confirm {
            title: "작업판 흐름",
            text: &text,
            ok: "바꾸기",
            cancel: "취소",
        });
        if !ok {
            return Ok(None);
        }
    }
    let _guard = lock_file(&dir.join(LOCK_NAME), false)?;
    replace_file(
        &dir.join("flow.json"),
        &serde_json::to_string_pretty(&flow).unwrap_or_default(),
    )?;
    Ok(Some(flow))
}

#[derive(Serialize)]
pub struct Loaded {
    pub board: Board,
    pub flow: Flow,
    /// The end of the progress log, oldest first.
    pub progress: Vec<String>,
}

pub fn board_load(app: &dyn Host, state: &Workspaces, root: String) -> Result<Loaded, String> {
    check_place(app, state, &root)?;
    let dir = dir(app, &root)?;
    let board = if dir.exists() {
        let _guard = lock_file(&dir.join(LOCK_NAME), true)?;
        let board = read_board(&dir)?;
        seen(&dir, &board);
        board
    } else {
        Board::default()
    };
    Ok(Loaded {
        board,
        flow: read_flow(&dir),
        progress: tail(&dir.join("progress.log"), 30),
    })
}

fn read_board(dir: &Path) -> Result<Board, String> {
    match std::fs::read_to_string(dir.join("board.json")) {
        Ok(text) => {
            serde_json::from_str(&text).map_err(|e| format!("작업판 파일을 읽지 못했어요: {e}"))
        }
        Err(_) => Ok(Board::default()),
    }
}

/// Written whole and then moved into place, so a crash mid-write can't leave half a board.
pub fn board_save(
    app: &dyn Host,
    state: &Workspaces,
    root: String,
    board: Board,
) -> Result<(), String> {
    check_place(app, state, &root)?;
    check(&board)?;
    let dir = dir(app, &root)?;
    let _guard = lock_file(&dir.join(LOCK_NAME), false)?;
    replace_file(
        &dir.join("board.json"),
        &serde_json::to_string_pretty(&board).unwrap_or_default(),
    )?;
    seen(&dir, &board);
    Ok(())
}

/// The board as this process last read or wrote it, per folder: what [`board_save_merging`]
/// tells another process's changes by.
static SEEN: std::sync::Mutex<Option<HashMap<PathBuf, Board>>> = std::sync::Mutex::new(None);

fn seen(dir: &Path, board: &Board) {
    let mut all = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    all.get_or_insert_with(HashMap::new).insert(dir.to_path_buf(), board.clone());
}

/// `ours` with what someone else changed since `base` put back in: items they added, and each
/// field of an item that they changed and we left as it was. Where both changed a field, ours
/// stands; an item we removed stays removed.
fn merged(base: &Board, ours: Board, theirs: &Board) -> Board {
    let value = |i: &Item| serde_json::to_value(i).unwrap_or_default();
    let mut out = ours;
    for t in &theirs.items {
        let b = base.items.iter().find(|i| i.id == t.id);
        let Some(o) = out.items.iter_mut().find(|i| i.id == t.id) else {
            if b.is_none() {
                out.items.push(t.clone());
            }
            continue;
        };
        let Some(b) = b else { continue };
        if b == t {
            continue;
        }
        let (bv, tv, mut ov) = (value(b), value(t), value(o));
        if let (Some(bm), Some(tm), Some(om)) = (bv.as_object(), tv.as_object(), ov.as_object_mut()) {
            for (k, tval) in tm {
                if bm.get(k) != Some(tval) && om.get(k) == bm.get(k) {
                    om.insert(k.clone(), tval.clone());
                }
            }
        }
        if let Ok(item) = serde_json::from_value(ov) {
            *o = item;
        }
    }
    out
}

/// [`board_save`] for a shell that keeps the board in memory while a team MCP server writes the
/// same file: what the server changed since this process last read or wrote it (a worker's
/// result, an item blocked, one the lead added) is kept, not written over. Returns the board as
/// written.
pub fn board_save_merging(
    app: &dyn Host,
    state: &Workspaces,
    root: String,
    board: Board,
) -> Result<Board, String> {
    check_place(app, state, &root)?;
    check(&board)?;
    let dir = dir(app, &root)?;
    let _guard = lock_file(&dir.join(LOCK_NAME), false)?;
    let theirs = read_board(&dir)?;
    let base = SEEN.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|all| all.get(&dir).cloned());
    let board = match base {
        Some(base) => merged(&base, board, &theirs),
        None => board,
    };
    check(&board)?;
    replace_file(
        &dir.join("board.json"),
        &serde_json::to_string_pretty(&board).unwrap_or_default(),
    )?;
    seen(&dir, &board);
    Ok(board)
}

/// Reads the board, lets `change` edit it, and writes it back, holding the folder's lock the
/// whole time: what the app and a team MCP server change at once both stay. Nothing is written
/// when `change` fails or leaves a board [`board_save`] would refuse.
pub fn board_update<T>(
    app: &dyn Host,
    state: &Workspaces,
    root: String,
    change: impl FnOnce(&mut Board) -> Result<T, String>,
) -> Result<T, String> {
    check_place(app, state, &root)?;
    let dir = dir(app, &root)?;
    let _guard = lock_file(&dir.join(LOCK_NAME), false)?;
    let mut board = read_board(&dir)?;
    let out = change(&mut board)?;
    check(&board)?;
    replace_file(
        &dir.join("board.json"),
        &serde_json::to_string_pretty(&board).unwrap_or_default(),
    )?;
    seen(&dir, &board);
    Ok(out)
}

/// One line of the log: no line breaks, a sensible length.
fn log_line(now_secs: u64, text: &str) -> String {
    let text: String = text
        .replace(['\r', '\n'], " ")
        .trim()
        .chars()
        .take(500)
        .collect();
    format!("{} {text}", stamp(now_secs))
}

/// "2026-11-13 09:05" in UTC, from seconds since 1970 (no date crate for one line).
fn stamp(secs: u64) -> String {
    let (days, rest) = (secs / 86400, secs % 86400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (
        doy - (153 * mp + 2) / 5 + 1,
        if mp < 10 { mp + 3 } else { mp - 9 },
    );
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60
    )
}

/// The log is cut back to its newest `LOG_KEEP` lines once it passes `LOG_MAX`: the page shows
/// the last 30 and a worker gets 5, so older ones only take up disk.
const LOG_MAX: usize = 1000;
const LOG_KEEP: usize = 500;

/// The log with its oldest lines dropped, when it has grown past `max` lines.
fn trimmed(text: &str, max: usize, keep: usize) -> Option<String> {
    let lines: Vec<&str> = text.lines().filter(|l| !l.is_empty()).collect();
    (lines.len() > max).then(|| {
        lines[lines.len() - keep..]
            .iter()
            .map(|l| format!("{l}\n"))
            .collect()
    })
}

/// Adds a line to the progress log and returns its end. Lines are only added; old ones fall off the front.
pub fn board_progress(
    app: &dyn Host,
    state: &Workspaces,
    root: String,
    line: String,
) -> Result<Vec<String>, String> {
    check_place(app, state, &root)?;
    let dir = dir(app, &root)?;
    let _guard = lock_file(&dir.join(LOCK_NAME), false)?;
    let path = dir.join("progress.log");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    writeln!(f, "{}", log_line(now, &line)).map_err(|e| e.to_string())?;
    drop(f);
    // Written whole and moved into place, like the board; a failure here only leaves the log long.
    if let Some(short) = std::fs::read_to_string(&path)
        .ok()
        .and_then(|t| trimmed(&t, LOG_MAX, LOG_KEEP))
    {
        let _ = replace_file(&path, &short);
    }
    Ok(tail(&path, 30))
}

/// The last few commits of the folder a session works in, for its starting bundle (R8).
pub fn board_commits(
    app: &dyn Host,
    state: &Workspaces,
    cwd: String,
) -> Result<Vec<String>, String> {
    check_place(app, state, &cwd)?;
    Ok({
        git(&cwd, &["log", "-5", "--pretty=format:%h %s"], None)
            .ok()
            .filter(|o| o.status.success())
            .map(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .map(|l| l.chars().take(100).collect())
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// Relative paths inside the folder only: nothing absolute, nothing that climbs out, no options.
fn commit_paths(files: &[String]) -> Result<Vec<String>, String> {
    if files.is_empty() {
        return Err("커밋할 파일이 없어요".into());
    }
    files
        .iter()
        .map(|f| {
            let p = f.replace('\\', "/");
            let bad = p.is_empty()
                || p.starts_with('/')
                || p.starts_with('-')
                || p.contains(':')
                || p.split('/').any(|part| part == ".." || part == ".git");
            if bad {
                Err(format!("커밋할 수 없는 경로예요: {f}"))
            } else {
                Ok(p)
            }
        })
        .collect()
}

/// Commits just these files of the session's folder as one finished item (R7), leaving anything
/// else that is changed or staged there alone. Returns the new commit's short id.
pub fn board_commit(
    app: &dyn Host,
    state: &Workspaces,
    cwd: String,
    files: Vec<String>,
    message: String,
) -> Result<String, String> {
    check_place(app, state, &cwd)?;
    let files = commit_paths(&files)?;
    let message: String = message
        .replace(['\r', '\n'], " ")
        .trim()
        .chars()
        .take(200)
        .collect();
    if message.is_empty() {
        return Err("커밋 메시지가 비어 있어요".into());
    }
    {
        let run = |args: &[&str]| -> Result<String, String> {
            let out = git(&cwd, args, None)?;
            if out.status.success() {
                Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
            } else {
                Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
            }
        };
        let paths: Vec<&str> = files.iter().map(String::as_str).collect();
        // Literal names, so a file called "*.rs" is that file and not every Rust file.
        run(&[&["--literal-pathspecs", "add", "--all", "--"], &paths[..]].concat())?;
        run(&[
            &[
                "--literal-pathspecs",
                "commit",
                "--quiet",
                "--only",
                "-m",
                &message,
                "--",
            ],
            &paths[..],
        ]
        .concat())?;
        run(&["rev-parse", "--short", "HEAD"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(id: &str, after: &[&str]) -> Item {
        Item {
            id: id.into(),
            title: format!("일 {id}"),
            status: "todo".into(),
            after: after.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }
    fn board(items: Vec<Item>) -> Board {
        Board {
            items,
            ..Default::default()
        }
    }

    #[test]
    fn card_removal_uses_the_shared_rule_and_preserves_board_history() {
        let b = Board { items: vec![
            Item { id: "done".into(), title: "끝난 일".into(), status: "done".into(), ..Default::default() },
            Item { id: "todo".into(), title: "다음 일".into(), status: "todo".into(), after: vec!["done".into()], ..Default::default() },
        ], holds: vec![1], reviews: vec![Review::default()], ..Default::default() };
        let next = without_items(b, &["done".into(), "todo".into()], true).unwrap();
        assert_eq!(next.items.len(), 1);
        assert!(next.items[0].after.is_empty());
        assert_eq!((next.holds, next.reviews.len()), (vec![1], 1));
    }

    #[test]
    fn accepts_a_plain_board_and_reads_old_files() {
        assert!(
            check(&board(vec![
                item("a", &[]),
                item("b", &["a"]),
                item("c", &["a", "b"])
            ]))
            .is_ok()
        );
        // A file from before a field existed still loads.
        let old: Board =
            serde_json::from_str(r#"{"items":[{"id":"a","title":"t","status":"todo"}]}"#).unwrap();
        assert_eq!(old.v, 1);
        assert!(!old.items[0].tests);
    }

    #[test]
    fn refuses_broken_order() {
        assert!(check(&board(vec![item("a", &["a"])])).is_err());
        assert!(check(&board(vec![item("a", &["zz"])])).is_err());
        assert!(
            check(&board(vec![
                item("a", &["b"]),
                item("b", &["c"]),
                item("c", &["a"])
            ]))
            .is_err()
        );
        assert!(check(&board(vec![item("a", &[]), item("a", &[])])).is_err());
    }

    #[test]
    fn refuses_bad_fields() {
        let with = |f: fn(&mut Item)| {
            let mut i = item("a", &[]);
            f(&mut i);
            check(&board(vec![i]))
        };
        assert!(with(|i| i.status = "finished".into()).is_err());
        assert!(with(|i| i.title = "  ".into()).is_err());
        assert!(with(|i| i.id = "../x".into()).is_err());
        assert!(with(|i| i.result = "가".repeat(RESULT_LIMIT + 1)).is_err());
        // The limit counts characters, not bytes.
        assert!(with(|i| i.result = "가".repeat(RESULT_LIMIT)).is_ok());
    }

    #[test]
    fn a_flow_that_checks_less_is_named() {
        let d = Flow::default();
        assert!(check_flow(&d).is_ok());
        assert!(loosened(&d, &d).is_empty());
        // Checking more, or only changing numbers, needs no dialog.
        assert!(
            loosened(
                &d,
                &Flow {
                    cross_review: "codex".into(),
                    bounce_limit: 0,
                    result_limit: 500,
                    ..d.clone()
                }
            )
            .is_empty()
        );
        assert_eq!(
            loosened(
                &d,
                &Flow {
                    danger_review: false,
                    no_tests_review: false,
                    auto_next: true,
                    ..d.clone()
                }
            )
            .len(),
            3
        );
        assert_eq!(
            loosened(
                &Flow {
                    cross_review: "codex".into(),
                    ..d.clone()
                },
                &d
            )
            .len(),
            1
        );
        assert!(
            check_flow(&Flow {
                bounce_limit: 6,
                ..d.clone()
            })
            .is_err()
        );
        assert!(
            check_flow(&Flow {
                result_limit: 5000,
                ..d.clone()
            })
            .is_err()
        );
        assert!(
            check_flow(&Flow {
                cross_review: "cmd.exe".into(),
                ..d.clone()
            })
            .is_err()
        );
        assert!(
            check_flow(&Flow {
                review_limit: 21,
                ..d.clone()
            })
            .is_err()
        );
        // A file from before a rule existed keeps the careful default for it.
        let old: Flow = serde_json::from_str(r#"{"bounce_limit":1}"#).unwrap();
        assert!(old.danger_review && old.no_tests_review && !old.auto_next);
    }

    #[test]
    fn a_long_log_loses_its_oldest_lines() {
        let text: String = (1..=12).map(|n| format!("line {n}\n")).collect();
        assert_eq!(trimmed(&text, 12, 5), None);
        assert_eq!(
            trimmed(&text, 10, 5).as_deref(),
            Some("line 8\nline 9\nline 10\nline 11\nline 12\n")
        );
        assert_eq!(trimmed("", 10, 5), None);
    }

    #[test]
    fn log_lines_stay_one_line() {
        assert_eq!(
            log_line(0, " 끝남:\n로그인 \r\n"),
            "1970-01-01 00:00Z 끝남: 로그인"
        );
        assert_eq!(stamp(1_794_560_700), "2026-11-13 09:05Z");
        assert_eq!(stamp(951_782_400), "2000-02-29 00:00Z");
    }

    #[test]
    fn commits_only_paths_inside_the_folder() {
        assert_eq!(
            commit_paths(&["src\\a.rs".into(), "b.txt".into()]).unwrap(),
            vec!["src/a.rs", "b.txt"]
        );
        for bad in [
            "",
            "/etc/passwd",
            "C:\\x",
            "../x",
            "a/../../x",
            "--all",
            ".git/config",
            "a/.git/hooks/x",
        ] {
            assert!(commit_paths(&[bad.to_string()]).is_err(), "{bad}");
        }
        assert!(commit_paths(&[]).is_err());
    }

    /// A data folder with one opened project in it, as a team MCP server sees it.
    fn opened(data: &Path) -> (crate::DirHost, Workspaces, String) {
        let root = data.join("project");
        std::fs::create_dir_all(&root).unwrap();
        let (host, places) = (crate::DirHost(data.to_path_buf()), Workspaces::default());
        let root = root.to_string_lossy().into_owned();
        crate::places::open(&host, &places, root.clone()).unwrap();
        (host, places, root)
    }

    /// Adds `n` items named `<who>-<k>`, each in its own read and write of the board.
    fn add_items(data: &Path, who: &str, n: usize) {
        let (host, places, root) = opened(data);
        for k in 0..n {
            board_update(&host, &places, root.clone(), |b| {
                b.items.push(Item { id: format!("{who}-{k}"), title: format!("{who} {k}"), status: "todo".into(), ..Default::default() });
                Ok(())
            })
            .unwrap();
            board_progress(&host, &places, root.clone(), format!("{who} {k}")).unwrap();
        }
    }

    fn ids(data: &Path) -> HashSet<String> {
        let (host, places, root) = opened(data);
        board_load(&host, &places, root).unwrap().board.items.into_iter().map(|i| i.id).collect()
    }

    #[test]
    fn writers_in_turn_lose_nothing() {
        let data = std::env::temp_dir().join(format!("pado-board-threads-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        opened(&data);
        let writers: Vec<_> = (0..4)
            .map(|w| {
                let data = data.clone();
                std::thread::spawn(move || add_items(&data, &format!("t{w}"), 25))
            })
            .collect();
        writers.into_iter().for_each(|w| w.join().unwrap());
        assert_eq!(ids(&data).len(), 100);
        // A change that fails, or leaves a board that doesn't check, writes nothing.
        let (host, places, root) = opened(&data);
        assert!(board_update(&host, &places, root.clone(), |b| { b.items.clear(); Err::<(), _>("no".into()) }).is_err());
        assert!(board_update(&host, &places, root, |b| { b.items[0].status = "?".into(); Ok(()) }).is_err());
        assert_eq!(ids(&data).len(), 100);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn saving_from_memory_keeps_what_another_process_wrote() {
        let data = std::env::temp_dir().join(format!("pado-board-merge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let (host, places, root) = opened(&data);
        board_save(&host, &places, root.clone(), board(vec![item("a", &[]), item("b", &[]), item("c", &[])])).unwrap();
        // The app reads it and keeps it in memory.
        let mut ours = board_load(&host, &places, root.clone()).unwrap().board;
        // Meanwhile, in another process, a worker leaves a result on "a" and blocks "b"; the lead adds "d".
        let mut theirs = ours.clone();
        theirs.items[0].result = "끝".into();
        theirs.items[1].status = "blocked".into();
        theirs.items[1].reason = "막힘".into();
        theirs.items.push(item("d", &[]));
        let file = folder_dir(&data.join("boards"), &root).join("board.json");
        replace_file(&file, &serde_json::to_string(&theirs).unwrap()).unwrap();
        // The app changes "b" too, removes "c", and saves what it has.
        ours.items[1].status = "doing".into();
        ours.items.retain(|i| i.id != "c");
        let saved = board_save_merging(&host, &places, root.clone(), ours).unwrap();
        let on_disk = board_load(&host, &places, root).unwrap().board;
        assert_eq!(saved, on_disk);
        let get = |id: &str| on_disk.items.iter().find(|i| i.id == id).cloned();
        assert_eq!(get("a").unwrap().result, "끝");
        assert_eq!((get("b").unwrap().status.as_str(), get("b").unwrap().reason.as_str()), ("doing", "막힘"));
        assert!(get("c").is_none() && get("d").is_some());
        let _ = std::fs::remove_dir_all(&data);
    }

    /// The app and a team MCP server are two processes: this runs the test binary twice more as
    /// writers (each sees `PADO_BOARD_WRITER` and only adds its items), alongside this one.
    #[test]
    fn writers_in_other_processes_lose_nothing() {
        if let Ok(spec) = std::env::var("PADO_BOARD_WRITER") {
            let (data, who) = spec.split_once('|').unwrap();
            return add_items(Path::new(data), who, 40);
        }
        let data = std::env::temp_dir().join(format!("pado-board-processes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        opened(&data);
        let exe = std::env::current_exe().unwrap();
        let children: Vec<_> = ["p1", "p2"]
            .iter()
            .map(|who| {
                std::process::Command::new(&exe)
                    .args(["board::tests::writers_in_other_processes_lose_nothing", "--exact", "--test-threads=1"])
                    .env("PADO_BOARD_WRITER", format!("{}|{who}", data.display()))
                    .stdout(std::process::Stdio::null())
                    .spawn()
                    .unwrap()
            })
            .collect();
        add_items(&data, "p0", 40);
        for mut c in children {
            assert!(c.wait().unwrap().success());
        }
        let got = ids(&data);
        assert_eq!(got.len(), 120, "every process's items are on the board");
        assert!(["p0", "p1", "p2"].iter().all(|w| (0..40).all(|k| got.contains(&format!("{w}-{k}")))));
        let dir = folder_dir(&data.join("boards"), &data.join("project").to_string_lossy());
        assert_eq!(tail(&dir.join("progress.log"), 1000).len(), 120);
        assert!(!dir.join("board.json.tmp").exists());
        let _ = std::fs::remove_dir_all(&data);
    }
}

/// Shared card removal for both shells. It never touches tasks, snapshots or project files.
pub fn without_items(board: Board, ids: &[String], done_only: bool) -> Result<Board, String> {
    check(&board)?;
    if ids.len() > MAX_ITEMS { return Err("한 번에 정리할 일은 200개까지예요".into()); }
    let mut shared: pado_board::Board = serde_json::from_value(serde_json::to_value(board).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
    shared.remove_items(ids, done_only);
    serde_json::from_value(serde_json::to_value(shared).map_err(|e|e.to_string())?).map_err(|e|e.to_string())
}
