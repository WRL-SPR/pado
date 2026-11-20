//! Who gets which work. Judging a result stays with rules (the board's checks); *choosing* who
//! to give a piece of work to is a different kind of question, with no single right answer, and
//! this is where it is answered.
//!
//! Two things live here. The record: what happened each time work was given to an agent, kept
//! per folder in a form a model could later be trained on (one JSON object a line). And one way
//! of judging candidates from that record ([`ByRecord`]).
//!
//! Choosing itself is `decision`'s: its engine checks the constraints and makes the plan, and
//! takes its judgments from any [`crate::decision::Judge`]. [`ByRecord`] is one such judge (it
//! counts the record); a small local model that scores candidates is another. There is one
//! engine, and what it is told can be exchanged.
//!
//! Nothing here leaves the computer. A choice is advice, shown with its reason; the user decides.
//!
//! Bounded: a folder keeps its newest [`KEEP`] outcomes, each a few hundred bytes.
use crate::folders::folder_key;
use crate::Host;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::PathBuf;

/// How many outcomes a folder keeps; older ones fall off.
pub const KEEP: usize = 2000;
/// The file is cut back to [`KEEP`] once it holds this many more.
const SLACK: usize = 200;
/// Files of the work that are kept with an outcome.
const MAX_FILES: usize = 20;

/// What happened when a piece of work was given to an agent.
#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Outcome {
    /// When it was decided (ms since 1970).
    pub at: u64,
    /// The agent that did the work, by its id in Pado.
    pub agent: String,
    /// The model it ran on, when one was named.
    pub model: String,
    /// What the work was, in a line.
    pub title: String,
    /// Files the work touched or was given, relative to the folder.
    pub files: Vec<String>,
    /// It was taken as it came: approved without having been sent back, or chosen over others.
    pub good: bool,
    /// A board item: "approved", "approved-after-rework", "sent-back", or "auto-approved" when the
    /// board's rules closed it without anyone asked (good then only when it was never sent back,
    /// `bounces == 0`). A comparison: "chosen", "passed-over". A task given directly:
    /// "brought-in", "reverted", "discarded".
    pub how: String,
    /// How many times it had been sent back before this.
    pub bounces: u32,
    pub seconds: u64,
    /// Input and output tokens it reported.
    pub tokens: u64,
    /// Warnings and dangers its checks raised.
    pub risks: u32,
    /// The role from the library the work was given, "" for none.
    pub role: String,
}

fn file(host: &dyn Host, root: &str) -> Result<PathBuf, String> {
    Ok(host.data_dir()?.join("dispatch").join(format!("{}.jsonl", folder_key(root))))
}

fn short(text: &str, most: usize) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(most).collect()
}

/// Keeps one outcome for the folder.
pub fn record(host: &dyn Host, root: &str, mut outcome: Outcome) -> Result<(), String> {
    outcome.agent = short(&outcome.agent, 80);
    outcome.model = short(&outcome.model, 100);
    outcome.title = short(&outcome.title, 200);
    outcome.how = short(&outcome.how, 40);
    outcome.role = short(&outcome.role, 64);
    outcome.files = outcome.files.iter().take(MAX_FILES).map(|f| short(&f.replace('\\', "/"), 200)).collect();
    if outcome.agent.is_empty() {
        return Err("누가 한 일인지 없는 기록은 남기지 않아요".into());
    }
    let path = file(host, root)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let line = serde_json::to_string(&outcome).map_err(|e| e.to_string())?;
    let mut out = std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(|e| e.to_string())?;
    writeln!(out, "{line}").map_err(|e| e.to_string())?;
    drop(out);
    // Cut back now and then, not on every line.
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.len() > KEEP + SLACK {
        let kept = lines[lines.len() - KEEP..].join("\n") + "\n";
        let tmp = path.with_extension("jsonl.pado-tmp");
        std::fs::write(&tmp, kept).and_then(|_| std::fs::rename(&tmp, &path)).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The folder's outcomes, oldest first (the newest [`KEEP`]). A line that can't be read is skipped.
pub fn load(host: &dyn Host, root: &str) -> Vec<Outcome> {
    let Ok(text) = file(host, root).and_then(|p| std::fs::read_to_string(p).map_err(|e| e.to_string())) else { return vec![] };
    let mut all: Vec<Outcome> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let extra = all.len().saturating_sub(KEEP);
    all.drain(..extra);
    all
}

/// What a piece of work is like, as far as its files say: their extensions, lower case.
fn kinds(files: &[String]) -> BTreeSet<String> {
    files.iter().filter_map(|f| {
        let name = f.rsplit(['/', '\\']).next().unwrap_or(f);
        name.rsplit_once('.').map(|(_, ext)| ext.to_lowercase()).filter(|ext| !ext.is_empty() && ext.len() <= 8)
    }).collect()
}

/// One candidate as the chooser sees it.
#[derive(Clone, Debug, PartialEq)]
pub struct Advice {
    pub agent: String,
    /// How likely it is to finish in one go, 0 to 1, as far as the record says.
    pub score: f64,
    /// Its outcomes in the record, and how many of them were good.
    pub seen: u32,
    pub good: u32,
    /// Those of them on work with the same kinds of files, and how many of those were good.
    pub alike: u32,
    pub alike_good: u32,
    /// The reason, to show.
    pub why: String,
}

/// The work a judgment is made for.
pub struct Work<'a> {
    pub title: &'a str,
    pub files: &'a [String],
}

/// How much more an outcome on the same kinds of files weighs.
const ALIKE_WEIGHT: f64 = 3.0;
/// The record says enough to name someone when the first candidate has at least this many
/// outcomes and stands this far ahead of the next.
const ENOUGH_SEEN: u32 = 3;
const CLEAR_LEAD: f64 = 0.08;

/// The candidates for a piece of work as the folder's record sees them, best first. Work on the
/// same kinds of files counts three times as much as other work; with little to go on a
/// candidate stays near the middle (one imagined good and one imagined bad outcome are added, so
/// one lucky run doesn't make a favourite).
pub fn rank(work: &Work, candidates: &[String], record: &[Outcome]) -> Vec<Advice> {
    let wanted = kinds(work.files);
    let mut out: Vec<(usize, Advice)> = candidates.iter().enumerate().map(|(order, agent)| {
        let (mut seen, mut good, mut alike, mut alike_good) = (0u32, 0u32, 0u32, 0u32);
        let (mut weight, mut won) = (0.0f64, 0.0f64);
        for o in record.iter().filter(|o| &o.agent == agent) {
            let same = !wanted.is_empty() && !kinds(&o.files).is_disjoint(&wanted);
            let w = if same { ALIKE_WEIGHT } else { 1.0 };
            seen += 1;
            weight += w;
            if o.good {
                good += 1;
                won += w;
            }
            if same {
                alike += 1;
                alike_good += u32::from(o.good);
            }
        }
        let score = (won + 1.0) / (weight + 2.0);
        let why = match (seen, alike) {
            (0, _) => "이 폴더에 아직 기록이 없어요".to_string(),
            (_, 0) => format!("이 폴더에서 {seen}건 중 {good}건을 한 번에 끝냈어요"),
            _ => format!("이 폴더에서 {seen}건 중 {good}건을 한 번에 끝냈어요 · 비슷한 파일의 일은 {alike}건 중 {alike_good}건"),
        };
        (order, Advice { agent: agent.clone(), score, seen, good, alike, alike_good, why })
    }).collect();
    // Best first; level ones by how much is known, then as they were given.
    out.sort_by(|(ao, a), (bo, b)| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal).then(b.seen.cmp(&a.seen)).then(ao.cmp(bo)));
    out.into_iter().map(|(_, a)| a).collect()
}

/// Whether a ranking says enough to name its first candidate.
fn says_enough(ranked: &[Advice]) -> bool {
    let Some(first) = ranked.first().filter(|a| a.seen >= ENOUGH_SEEN) else { return false };
    ranked.get(1).is_none_or(|next| first.score - next.score >= CLEAR_LEAD)
}

/// A judge for `decision`'s engine that counts the folder's record: a candidate's suitability
/// for a task is how its past work went (work on the same kinds of files weighing more), and a
/// task is judged with enough information only when the record names someone clearly. It reads
/// a candidate's `agent`: the record is kept by agent.
pub struct ByRecord<'a>(pub &'a [Outcome]);

impl crate::decision::Judge for ByRecord<'_> {
    fn judge(&self, state: &crate::decision::State) -> Result<crate::decision::Judgments, String> {
        use crate::decision::{Judgments, Score, Sufficiency};
        let agents: Vec<String> = state.candidates.iter().map(|c| c.agent.clone()).collect();
        let (mut scores, mut sufficiency) = (vec![], vec![]);
        for task in &state.tasks {
            let ranked = rank(&Work { title: &task.request, files: &task.files }, &agents, self.0);
            for candidate in &state.candidates {
                let suitability = ranked.iter().find(|a| a.agent == candidate.agent).map_or(0.5, |a| a.score);
                scores.push(Score { task: task.id.clone(), candidate: candidate.id.clone(), suitability });
            }
            sufficiency.push(Sufficiency { task: task.id.clone(), sufficient: if says_enough(&ranked) { 1.0 } else { 0.0 } });
        }
        Ok(Judgments { basis: state.clone(), scorer: "record".into(), sufficiency, scores })
    }
}

/// What the record says of one agent on one model: how often its work was taken as it came, and
/// what that cost on average in tokens and seconds. The numbers a chooser that weighs cost needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Stat {
    pub agent: String,
    /// "" when no model was named.
    pub model: String,
    pub seen: u32,
    pub good: u32,
    /// The mean over the outcomes that reported any; 0 when none did.
    pub avg_tokens: u64,
    pub avg_seconds: u64,
}

/// The record by (agent, model), most seen first. Outcomes that reported no tokens or no time
/// leave that mean to the ones that did, so an agent that reports nothing does not look free.
pub fn stats(record: &[Outcome]) -> Vec<Stat> {
    let mut out: Vec<(Stat, u64, u32, u64, u32)> = Vec::new();
    for o in record.iter().filter(|o| !o.agent.is_empty()) {
        let at = match out.iter().position(|(s, ..)| s.agent == o.agent && s.model == o.model) {
            Some(at) => at,
            None => {
                out.push((Stat { agent: o.agent.clone(), model: o.model.clone(), seen: 0, good: 0, avg_tokens: 0, avg_seconds: 0 }, 0, 0, 0, 0));
                out.len() - 1
            }
        };
        let (stat, tokens, with_tokens, seconds, with_seconds) = &mut out[at];
        stat.seen += 1;
        stat.good += o.good as u32;
        if o.tokens > 0 {
            *tokens += o.tokens;
            *with_tokens += 1;
        }
        if o.seconds > 0 {
            *seconds += o.seconds;
            *with_seconds += 1;
        }
    }
    let mut stats: Vec<Stat> = out
        .into_iter()
        .map(|(mut s, tokens, with_tokens, seconds, with_seconds)| {
            s.avg_tokens = if with_tokens > 0 { tokens / with_tokens as u64 } else { 0 };
            s.avg_seconds = if with_seconds > 0 { seconds / with_seconds as u64 } else { 0 };
            s
        })
        .collect();
    stats.sort_by(|a, b| b.seen.cmp(&a.seen).then_with(|| a.agent.cmp(&b.agent)).then_with(|| a.model.cmp(&b.model)));
    stats
}

/// Tokens the record shows an agent using since `since` (ms since 1970). Only what Pado ran and
/// saw reported: work done with the agent outside Pado, and the subscription's own limit, are
/// not in it.
pub fn spent_since(record: &[Outcome], agent: &str, since: u64) -> u64 {
    record.iter().filter(|o| o.agent == agent && o.at >= since).map(|o| o.tokens).sum()
}

/// Who the folder's record would give one piece of work to, when it says enough: asked of
/// `decision`'s engine with the record as its judge, so the same constraints and the same plan
/// apply as anywhere else work is given out. `candidates` are agents that can be started now.
/// Returns the advice for the one chosen, with its reason; nobody when the record says too little.
pub fn advise(record: &[Outcome], title: &str, files: &[String], candidates: &[String]) -> Option<Advice> {
    use crate::decision::{plan, Candidate, Judge, Policy, State, Status, Task};
    // The engine takes paths inside the folder; anything else says nothing about the kind of work.
    let files: Vec<String> = files.iter().map(|f| f.replace('\\', "/")).filter(|f| !f.trim().is_empty() && !f.starts_with('/') && !f.contains(':') && !f.split('/').any(|part| part.is_empty() || part == "." || part == "..")).take(MAX_FILES).collect();
    let candidates: Vec<&String> = candidates.iter().filter(|c| !c.trim().is_empty()).take(16).collect();
    if candidates.is_empty() {
        return None;
    }
    let state = State {
        revision: 0,
        context: String::new(),
        budget: 0,
        max_parallel: 1,
        max_attempts: 1,
        granted: vec![],
        tasks: vec![Task { id: "work".into(), request: if title.trim().is_empty() { "work".into() } else { short(title, 200) }, context: String::new(), capabilities: vec![], permissions: vec![], files: files.clone(), writes: false, after: vec![], status: Status::Pending, attempts: 0, failed_candidates: vec![], candidate: None, run_id: None }],
        candidates: candidates.iter().map(|agent| Candidate { id: (*agent).clone(), agent: (*agent).clone(), model: "default".into(), description: String::new(), capabilities: vec![], permissions: vec![], available: true, capacity: 1, cost: 0 }).collect(),
    };
    let judgments = ByRecord(record).judge(&state).ok()?;
    let chosen = plan(&state, &judgments, &Policy { min_suitability: 0.0, min_sufficiency: 0.5 }).ok()?.assignments.into_iter().next()?;
    let agents: Vec<String> = candidates.into_iter().cloned().collect();
    rank(&Work { title, files: &files }, &agents, record).into_iter().find(|a| a.agent == chosen.candidate)
}

/// A piece of work that could start now.
pub struct Open<'a> {
    pub id: &'a str,
    pub title: &'a str,
    /// The files and folders it may touch; none means it may touch anything.
    pub files: &'a [String],
}

/// A piece of work an agent has now (being done, or waiting for the user's look).
pub struct Busy<'a> {
    pub id: &'a str,
    pub agent: &'a str,
    pub files: &'a [String],
}

/// Several pieces of work given out at once: who gets which, and what waits and why.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shared {
    /// (work, agent), in the order the work was given.
    pub given: Vec<(String, String)>,
    /// (work, why it waits, in the user's words).
    pub held: Vec<(String, String)>,
}

/// The most pieces of work started by one sharing-out.
pub const SHARE_MOST: usize = 3;
/// How many agents may fail at one piece of work before it is left for the user.
pub const TRIES_MOST: u32 = 3;

/// Gives the work that could start now to the agents that can take it, as many pieces as can
/// run side by side: asked of `decision`'s engine, so the same rules hold as for one piece. An
/// agent takes one piece at a time, two pieces that may touch the same files (or one with no
/// range) do not run together, and at most [`SHARE_MOST`] start at once. Where the folder's
/// record knows the agents apart, the better one for the kind of work gets it; where it does
/// not, they are taken as they were given. Nothing is started here: the caller shows the result
/// and starts what the user accepts.
pub fn share(record: &[Outcome], open: &[Open], busy: &[Busy], agents: &[String]) -> Result<Shared, String> {
    share_again(record, open, busy, agents, &[])
}

/// [`share`], knowing who has already failed at what: `failed` is (work, agent) for each time an
/// agent stopped with an error on a piece of work. That agent is not given the work again, and
/// work [`TRIES_MOST`] agents have failed at is left for the user rather than tried on and on.
pub fn share_again(record: &[Outcome], open: &[Open], busy: &[Busy], agents: &[String], failed: &[(String, String)]) -> Result<Shared, String> {
    use crate::decision::{plan, Candidate, Judge, Policy, State, Status, Task};
    let inside = |files: &[String]| files.iter().all(|f| {
        let f = f.replace('\\', "/");
        !f.trim().is_empty() && !f.starts_with('/') && !f.contains(':') && !f.split('/').any(|part| part.is_empty() || part == "." || part == "..")
    });
    let task = |id: &str, request: &str, files: &[String], status: Status, candidate: Option<&str>| Task {
        id: id.to_string(),
        request: if request.trim().is_empty() { "work".into() } else { short(request, 200) },
        context: String::new(),
        capabilities: vec![],
        permissions: vec![],
        files: files.to_vec(),
        writes: true,
        after: vec![],
        status,
        attempts: 0,
        failed_candidates: vec![],
        candidate: candidate.map(String::from),
        run_id: candidate.map(|_| id.to_string()),
    };
    let mut out = Shared::default();
    // The engine takes sixteen pieces and sixteen agents: what is going on comes first, since
    // new work must not collide with it.
    let busy: Vec<&Busy> = busy.iter().filter(|b| !b.id.is_empty() && !b.agent.trim().is_empty()).take(8).collect();
    let mut names: Vec<&str> = vec![];
    for agent in agents.iter().map(String::as_str).chain(busy.iter().map(|b| b.agent)) {
        if !agent.trim().is_empty() && !names.contains(&agent) && names.len() < 16 {
            names.push(agent);
        }
    }
    let mut tasks: Vec<Task> = busy.iter().map(|b| task(b.id, "work", if inside(b.files) { b.files } else { &[] }, Status::Running, Some(b.agent))).collect();
    for o in open {
        if tasks.iter().any(|t| t.id == o.id) || o.id.is_empty() {
            continue;
        }
        if !inside(o.files) {
            out.held.push((o.id.to_string(), "범위가 폴더 안의 경로가 아니에요".into()));
        } else if tasks.len() >= 16 {
            out.held.push((o.id.to_string(), "한 번에 살필 수 있는 수를 넘었어요. 다음에 나눠요".into()));
        } else {
            let mut task = task(o.id, o.title, o.files, Status::Pending, None);
            // Who failed at it: counted every time, and named where the agent can still be chosen.
            let tried: Vec<&str> = failed.iter().filter(|(work, _)| work == o.id).map(|(_, agent)| agent.as_str()).collect();
            task.attempts = tried.len() as u32;
            for agent in tried {
                if names.contains(&agent) && !task.failed_candidates.iter().any(|a| a == agent) {
                    task.failed_candidates.push(agent.to_string());
                }
            }
            tasks.push(task);
        }
    }
    let candidates: Vec<Candidate> = names.iter().map(|agent| Candidate {
        id: agent.to_string(),
        agent: agent.to_string(),
        model: "default".into(),
        description: String::new(),
        capabilities: vec![],
        permissions: vec![],
        // An agent only known from the work it has is not one to give more to.
        available: agents.iter().any(|a| a == agent),
        capacity: 1,
        cost: 0,
    }).collect();
    let going = busy.len();
    let state = State { revision: 0, context: String::new(), budget: 0, max_parallel: (going + SHARE_MOST).min(16), max_attempts: TRIES_MOST, granted: vec![], tasks, candidates };
    let judgments = ByRecord(record).judge(&state)?;
    // Any agent may take any work: the record only orders them where it knows something.
    let planned = plan(&state, &judgments, &Policy { min_suitability: 0.0, min_sufficiency: 0.0 })?;
    out.given = state.tasks.iter().filter_map(|t| planned.assignments.iter().find(|a| a.task == t.id).map(|a| (a.task.clone(), a.candidate.clone()))).collect();
    for hold in planned.held.iter().filter(|h| !busy.iter().any(|b| b.id == h.task)) {
        let tried = state.tasks.iter().find(|t| t.id == hold.task).map(|t| (t.attempts, t.failed_candidates.clone())).unwrap_or_default();
        let why = if !state.candidates.iter().any(|c| c.available) {
            "쓸 수 있는 에이전트가 없어요".to_string()
        } else if hold.reason == "attempt_limit" {
            format!("에이전트가 {}번 오류로 멈췄어요. 직접 봐 주세요", tried.0)
        } else if tried.0 > 0 && state.candidates.iter().filter(|c| c.available).all(|c| tried.1.contains(&c.id)) {
            "쓸 수 있는 에이전트가 모두 이 일에서 오류로 멈췄어요. 직접 봐 주세요".to_string()
        } else {
            "지금은 자리가 없어요: 에이전트가 모두 일하고 있거나, 같은 파일을 건드릴 수 있는 일이 먼저 가요".to_string()
        };
        out.held.push((hold.task.clone(), why));
    }
    Ok(out)
}

/// Tokens as people say them: 1,234 below ten thousand, 1.2만 above.
pub fn tokens_text(tokens: u64) -> String {
    if tokens < 10_000 {
        return format!("{tokens}");
    }
    let tenths = tokens / 1000;
    if tenths % 10 == 0 { format!("{}만", tenths / 10) } else { format!("{}.{}만", tenths / 10, tenths % 10) }
}

/// Seconds as 45초, 3분, 3분 20초.
pub fn seconds_text(seconds: u64) -> String {
    match (seconds / 60, seconds % 60) {
        (0, s) => format!("{s}초"),
        (m, 0) => format!("{m}분"),
        (m, s) => format!("{m}분 {s}초"),
    }
}

/// One thing to give work to: an agent on a model ("" is the agent's own choice of model).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Pick {
    pub agent: String,
    pub model: String,
}

/// What the chooser says of the pick it chose.
#[derive(Clone, Debug, PartialEq)]
pub struct PickAdvice {
    pub pick: Pick,
    /// How likely it is to finish in one go, 0 to 1, as the record says (before cost was weighed).
    pub score: f64,
    /// Its outcomes on this model (or on the agent, when the model has none), and the good ones.
    pub seen: u32,
    pub good: u32,
    pub alike: u32,
    pub alike_good: u32,
    /// What it costs here on average; 0 when unknown.
    pub avg_tokens: u64,
    pub avg_seconds: u64,
    /// A cheaper pick stood in for one with the same standing: the one it stood in for.
    pub instead_of: Option<Pick>,
    /// A role from the library the record says does well with it, when it does clearly.
    pub role: Option<RoleAdvice>,
    pub why: String,
}

/// A role the record says went well with a pick: how its work went with the role, and without.
#[derive(Clone, Debug, PartialEq)]
pub struct RoleAdvice {
    pub name: String,
    pub seen: u32,
    pub good: u32,
    /// The same agent's work given with no role.
    pub bare_seen: u32,
    pub bare_good: u32,
}

/// The choice, and the picks left out: those with no room under their agent's limit, and those
/// whose work took longer on average than the time allowed.
#[derive(Clone, Debug, PartialEq)]
pub struct Advised {
    pub best: Option<PickAdvice>,
    pub left_out: Vec<Pick>,
    /// With the mean seconds the record shows for each.
    pub too_slow: Vec<(Pick, u64)>,
}

/// An agent with less than this share of its limit free is not offered the work.
pub const MIN_ROOM: f64 = 0.05;
/// Standings closer than this count as the same, and the cheaper pick takes the work.
const SAME_STANDING: f64 = 0.05;
/// How many imagined outcomes at the agent's level a model starts with.
const PRIOR_WEIGHT: f64 = 2.0;

struct Tally {
    seen: u32,
    good: u32,
    alike: u32,
    alike_good: u32,
    weight: f64,
    won: f64,
}

fn tally<'a>(record: impl Iterator<Item = &'a Outcome>, wanted: &BTreeSet<String>) -> Tally {
    let mut t = Tally { seen: 0, good: 0, alike: 0, alike_good: 0, weight: 0.0, won: 0.0 };
    for o in record {
        let same = !wanted.is_empty() && !kinds(&o.files).is_disjoint(wanted);
        let w = if same { ALIKE_WEIGHT } else { 1.0 };
        t.seen += 1;
        t.weight += w;
        if o.good {
            t.good += 1;
            t.won += w;
        }
        if same {
            t.alike += 1;
            t.alike_good += u32::from(o.good);
        }
    }
    t
}

/// A pick's standing: how its past work went on its model, starting from how its agent's went
/// (so a model nobody has tried yet is as good as its agent, not a stranger). Work on the same
/// kinds of files weighs more, as in [`rank`].
fn standing(work: &Work, pick: &Pick, record: &[Outcome]) -> (f64, Tally, u32) {
    let wanted = kinds(work.files);
    let agent = tally(record.iter().filter(|o| o.agent == pick.agent), &wanted);
    let prior = (agent.won + 1.0) / (agent.weight + 2.0);
    let own = tally(record.iter().filter(|o| o.agent == pick.agent && o.model == pick.model), &wanted);
    let score = (own.won + PRIOR_WEIGHT * prior) / (own.weight + PRIOR_WEIGHT);
    (score, own, agent.seen)
}

/// The mean tokens a pick costs, from the record: its own, else its agent's, else 0 (unknown).
fn expected(stats: &[Stat], pick: &Pick) -> (u64, u64) {
    let own = stats.iter().find(|s| s.agent == pick.agent && s.model == pick.model).filter(|s| s.avg_tokens > 0);
    let (mut tokens, mut seconds, mut n) = (0u64, 0u64, 0u64);
    if let Some(s) = own {
        return (s.avg_tokens, s.avg_seconds);
    }
    for s in stats.iter().filter(|s| s.agent == pick.agent && s.avg_tokens > 0) {
        tokens += s.avg_tokens;
        seconds += s.avg_seconds;
        n += 1;
    }
    if n == 0 { (0, 0) } else { (tokens / n, seconds / n) }
}

fn candidate_id(p: &Pick) -> String {
    format!("{}|{}", p.agent, p.model)
}

/// A judge for the engine that counts the record by agent and model. Its standings are rounded to
/// steps of [`SAME_STANDING`], so picks that stand about the same are level to the engine, which
/// then takes the cheaper (it minimizes cost among equals). What it takes as enough to name
/// someone: the best pick's agent has [`ENOUGH_SEEN`] outcomes and leads every other agent's
/// picks by [`CLEAR_LEAD`]. Picks with no room are not looked at for that.
struct ByRecordPicks<'a>(&'a [Outcome]);

impl crate::decision::Judge for ByRecordPicks<'_> {
    fn judge(&self, state: &crate::decision::State) -> Result<crate::decision::Judgments, String> {
        use crate::decision::{Judgments, Score, Sufficiency};
        let (mut scores, mut sufficiency) = (vec![], vec![]);
        for task in &state.tasks {
            let work = Work { title: &task.request, files: &task.files };
            let mut standings: Vec<(&crate::decision::Candidate, f64, u32)> = vec![];
            for c in &state.candidates {
                let pick = Pick { agent: c.agent.clone(), model: if c.model == "default" { String::new() } else { c.model.clone() } };
                let (score, _, agent_seen) = standing(&work, &pick, self.0);
                let level = (score / SAME_STANDING).round() * SAME_STANDING;
                scores.push(Score { task: task.id.clone(), candidate: c.id.clone(), suitability: level.clamp(0.0, 1.0) });
                if c.available {
                    standings.push((c, score, agent_seen));
                }
            }
            standings.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            let enough = standings.first().is_some_and(|(first, score, seen)| {
                *seen >= ENOUGH_SEEN && standings.iter().filter(|(c, ..)| c.agent != first.agent).all(|(_, other, _)| score - other >= CLEAR_LEAD)
            });
            sufficiency.push(Sufficiency { task: task.id.clone(), sufficient: if enough { 1.0 } else { 0.0 } });
        }
        Ok(Judgments { basis: state.clone(), scorer: "record-by-model".into(), sufficiency, scores })
    }
}

/// A role that did clearly better for an agent than work given with none: at least
/// [`ENOUGH_SEEN`] outcomes with it, and a standing [`CLEAR_LEAD`] above that of work with no
/// role (each counted with an imagined good and bad outcome). Only roles still in the library.
fn role_for(record: &[Outcome], agent: &str, roles: &[String]) -> Option<RoleAdvice> {
    let standing = |seen: u32, good: u32| (good as f64 + 1.0) / (seen as f64 + 2.0);
    let count = |role: &str| {
        let of: Vec<&Outcome> = record.iter().filter(|o| o.agent == agent && o.role == role).collect();
        (of.len() as u32, of.iter().filter(|o| o.good).count() as u32)
    };
    let (bare_seen, bare_good) = count("");
    let mut best: Option<RoleAdvice> = None;
    for name in roles.iter().filter(|r| !r.is_empty()) {
        let (seen, good) = count(name);
        if seen < ENOUGH_SEEN || standing(seen, good) - standing(bare_seen, bare_good) < CLEAR_LEAD {
            continue;
        }
        if best.as_ref().is_none_or(|b| standing(seen, good) > standing(b.seen, b.good)) {
            best = Some(RoleAdvice { name: name.clone(), seen, good, bare_seen, bare_good });
        }
    }
    best
}

/// Who the folder's record would give a piece of work to, by agent and model, with what each
/// costs and what is left under each agent's limit weighed: a pick whose agent has under
/// [`MIN_ROOM`] of its limit free is left out, and among picks that stand about the same the one
/// that costs fewer tokens takes it. `room` is the share of an agent's limit still free (0 to 1)
/// where something says it. Advice only; the engine's constraints apply as everywhere else.
pub fn advise_picks(record: &[Outcome], title: &str, files: &[String], picks: &[Pick], room: &std::collections::HashMap<String, f64>, max_seconds: Option<u64>, roles: &[String]) -> Advised {
    use crate::decision::{plan, Candidate, Judge, Policy, State, Status, Task};
    let files: Vec<String> = files.iter().map(|f| f.replace('\\', "/")).filter(|f| !f.trim().is_empty() && !f.starts_with('/') && !f.contains(':') && !f.split('/').any(|part| part.is_empty() || part == "..")).collect();
    let mut unique: Vec<Pick> = vec![];
    for p in picks.iter().filter(|p| !p.agent.trim().is_empty()) {
        if !unique.contains(p) && unique.len() < 16 {
            unique.push(p.clone());
        }
    }
    let stats = stats(record);
    let has_room = |p: &Pick| room.get(&p.agent).is_none_or(|r| *r >= MIN_ROOM);
    // Longer on average than the time allowed; a pick with no time in the record is not guessed at.
    let slow = |p: &Pick| max_seconds.and_then(|max| Some(expected(&stats, p).1).filter(|secs| *secs > max));
    let left_out: Vec<Pick> = unique.iter().filter(|p| !has_room(p)).cloned().collect();
    let too_slow: Vec<(Pick, u64)> = unique.iter().filter(|p| has_room(p)).filter_map(|p| slow(p).map(|secs| (p.clone(), secs))).collect();
    let open = |p: &Pick| has_room(p) && slow(p).is_none();
    if unique.is_empty() {
        return Advised { best: None, left_out, too_slow };
    }
    let state = State {
        revision: 0,
        context: String::new(),
        budget: u64::MAX / 4,
        max_parallel: 1,
        max_attempts: 1,
        granted: vec![],
        tasks: vec![Task { id: "work".into(), request: if title.trim().is_empty() { "work".into() } else { short(title, 200) }, context: String::new(), capabilities: vec![], permissions: vec![], files: files.clone(), writes: false, after: vec![], status: Status::Pending, attempts: 0, failed_candidates: vec![], candidate: None, run_id: None }],
        candidates: unique.iter().map(|p| Candidate { id: candidate_id(p), agent: p.agent.clone(), model: if p.model.is_empty() { "default".into() } else { p.model.clone() }, description: String::new(), capabilities: vec![], permissions: vec![], available: open(p), capacity: 1, cost: expected(&stats, p).0 }).collect(),
    };
    let none = || Advised { best: None, left_out: left_out.clone(), too_slow: too_slow.clone() };
    let Ok(judgments) = ByRecordPicks(record).judge(&state) else { return none() };
    let Ok(done) = plan(&state, &judgments, &Policy { min_suitability: 0.0, min_sufficiency: 0.5 }) else { return none() };
    let Some(chosen) = done.assignments.into_iter().next() else { return none() };
    let Some(pick) = unique.iter().find(|p| candidate_id(p) == chosen.candidate).cloned() else { return none() };
    let work = Work { title, files: &files };
    let (score, own, agent_seen) = standing(&work, &pick, record);
    let (avg_tokens, avg_seconds) = expected(&stats, &pick);
    // The pick that stood highest before cost was weighed, when that is not this one.
    // Of those that stand as high, the one that costs most: the one the cheaper pick stood in for.
    let top = unique.iter().filter(|p| open(p)).map(|p| (p, standing(&work, p, record).0)).max_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal).then(expected(&stats, a.0).0.cmp(&expected(&stats, b.0).0)));
    let instead_of = top.filter(|(p, top_score)| **p != pick && *top_score >= score && expected(&stats, p).0 > avg_tokens && avg_tokens > 0).map(|(p, _)| p.clone());
    let (seen, good) = if own.seen > 0 { (own.seen, own.good) } else { (agent_seen, 0) };
    let mut why = if own.seen > 0 {
        format!("이 모델로는 이 폴더에서 {}건 중 {}건을 한 번에 끝냈어요", own.seen, own.good)
    } else {
        "이 모델은 이 폴더에서 아직 안 써 봐서, 에이전트 전체의 기록으로 봤어요".to_string()
    };
    if own.alike > 0 {
        why.push_str(&format!(" · 비슷한 파일의 일은 {}건 중 {}건", own.alike, own.alike_good));
    }
    if avg_tokens > 0 {
        why.push_str(&format!(" · 평균 {} 토큰", tokens_text(avg_tokens)));
        if avg_seconds > 0 {
            why.push_str(&format!("·{}", seconds_text(avg_seconds)));
        }
    }
    if let Some(other) = &instead_of {
        why.push_str(&format!(" · {}와 거의 비슷하면서 토큰이 적어서 골랐어요", if other.model.is_empty() { other.agent.clone() } else { format!("{} {}", other.agent, other.model) }));
    }
    let role = role_for(record, &pick.agent, roles);
    if let Some(r) = &role {
        why.push_str(&format!(" · 역할 {}을 붙였을 땐 {}건 중 {}건", r.name, r.seen, r.good));
    }
    Advised { best: Some(PickAdvice { pick, score, seen, good: if own.seen > 0 { own.good } else { good }, alike: own.alike, alike_good: own.alike_good, avg_tokens, avg_seconds, instead_of, role, why }), left_out, too_slow }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DirHost;

    fn outcome(agent: &str, good: bool, files: &[&str]) -> Outcome {
        Outcome { agent: agent.into(), good, files: files.iter().map(|f| f.to_string()).collect(), ..Default::default() }
    }

    #[test]
    fn outcomes_are_kept_per_folder_and_cut_back() {
        let base = std::env::temp_dir().join(format!("pado-core-dispatch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let host = DirHost(base.clone());
        assert!(load(&host, "C:/proj").is_empty());
        record(&host, "C:/proj", Outcome { at: 1, agent: "codex".into(), title: "  로그인  고치기\n둘째 줄 ".into(), files: vec!["src\\a.ts".into()], good: true, how: "approved".into(), ..Default::default() }).unwrap();
        record(&host, "C:/proj", outcome("claude", false, &[])).unwrap();
        record(&host, "C:/other", outcome("codex", false, &[])).unwrap();
        let kept = load(&host, "C:/proj");
        assert_eq!((kept.len(), kept[0].title.as_str(), kept[0].files[0].as_str(), kept[1].agent.as_str()), (2, "로그인 고치기 둘째 줄", "src/a.ts", "claude"));
        assert_eq!(load(&host, "C:/other").len(), 1);
        // One with no agent says nothing about anyone.
        assert!(record(&host, "C:/proj", Outcome::default()).is_err());
        // A line that can't be read is skipped, and the file is cut back to the newest.
        let path = file(&host, "C:/proj").unwrap();
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str("not json\n");
        for i in 0..KEEP + SLACK {
            text.push_str(&format!("{}\n", serde_json::to_string(&Outcome { at: 10 + i as u64, agent: "codex".into(), ..Default::default() }).unwrap()));
        }
        std::fs::write(&path, text).unwrap();
        record(&host, "C:/proj", Outcome { at: 99_999, agent: "claude".into(), ..Default::default() }).unwrap();
        let kept = load(&host, "C:/proj");
        assert_eq!((kept.len(), kept.last().map(|o| o.at)), (KEEP, Some(99_999)));
        assert_eq!(std::fs::read_to_string(&path).unwrap().lines().count(), KEEP);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn the_record_names_someone_only_when_it_says_enough() {
        let files = vec!["src/panel.tsx".to_string()];
        let work = Work { title: "패널 고치기", files: &files };
        let who = ["codex".to_string(), "claude".to_string(), "opencode".to_string()];
        let named = |record: &[Outcome], who: &[String]| advise(record, "패널 고치기", &files, who);
        // Nothing known: everyone level, as given, and nobody named.
        let ranked = rank(&work, &who, &[]);
        assert_eq!(ranked.iter().map(|a| a.agent.as_str()).collect::<Vec<_>>(), ["codex", "claude", "opencode"]);
        assert!(ranked.iter().all(|a| a.score == 0.5 && a.why.contains("기록이 없어요")) && named(&[], &who).is_none());
        // One lucky run doesn't make a favourite.
        let lucky = [outcome("claude", true, &["src/x.tsx"])];
        assert_eq!(rank(&work, &who, &lucky)[0].agent, "claude");
        assert!(named(&lucky, &who).is_none());
        // Enough of a record, clearly ahead: named by the engine, with the reason.
        let mut record: Vec<Outcome> = (0..5).map(|_| outcome("claude", true, &["src/a.tsx"])).collect();
        record.extend((0..5).map(|i| outcome("codex", i == 0, &["src/b.tsx"])));
        let chosen = named(&record, &who).unwrap();
        assert_eq!((chosen.agent.as_str(), chosen.seen, chosen.good, chosen.alike), ("claude", 5, 5, 5));
        assert_eq!(chosen.why, "이 폴더에서 5건 중 5건을 한 번에 끝냈어요 · 비슷한 파일의 일은 5건 중 5건");
        assert_eq!(rank(&work, &who, &record).iter().map(|a| a.agent.as_str()).collect::<Vec<_>>(), ["claude", "opencode", "codex"]);
        // Work on the same kinds of files counts for more: good at Rust, poor at this kind.
        let mut record: Vec<Outcome> = (0..6).map(|_| outcome("codex", true, &["crates/a.rs"])).collect();
        record.extend((0..3).map(|_| outcome("codex", false, &["src/c.tsx"])));
        record.extend((0..3).map(|_| outcome("claude", true, &["src/d.tsx"])));
        assert_eq!(named(&record, &who).map(|a| a.agent), Some("claude".to_string()));
        // With no files to go by, only the plain count is used.
        let plain = rank(&Work { title: "", files: &[] }, &who, &record);
        assert_eq!((plain[0].agent.as_str(), plain.iter().find(|a| a.agent == "codex").map(|a| a.alike)), ("claude", Some(0)));
        // Two that are level: nobody is named. Nobody to choose from, or paths the engine won't take: no trouble.
        let level: Vec<Outcome> = (0..4).flat_map(|_| [outcome("codex", true, &[]), outcome("claude", true, &[])]).collect();
        assert!(named(&level, &who[..2]).is_none() && named(&record, &[]).is_none());
        assert_eq!(advise(&record, "", &["C:/abs.tsx".to_string(), "../up.tsx".to_string()], &who).map(|a| (a.agent, a.alike)), Some(("claude".to_string(), 0)));
    }

    /// Several pieces at once: one to an agent, no two that may touch the same files, and what
    /// is already going on is not collided with.
    #[test]
    fn work_is_shared_out_to_as_many_agents_as_can_run_side_by_side() {
        let files = |list: &[&str]| list.iter().map(|f| f.to_string()).collect::<Vec<String>>();
        let (ui, api, docs, same, any) = (files(&["src/ui"]), files(&["src/api"]), files(&["docs"]), files(&["src/ui/panel.tsx"]), files(&[]));
        let agents = ["codex".to_string(), "claude".to_string(), "opencode".to_string()];
        let open = [Open { id: "a", title: "패널", files: &ui }, Open { id: "b", title: "API", files: &api }, Open { id: "c", title: "문서", files: &docs }, Open { id: "d", title: "패널 단추", files: &same }];
        let shared = share(&[], &open, &[], &agents).unwrap();
        // Three run side by side, each with an agent of its own; the fourth touches the first's files.
        assert_eq!(shared.given, [("a".to_string(), "codex".to_string()), ("b".to_string(), "claude".to_string()), ("c".to_string(), "opencode".to_string())]);
        assert_eq!(shared.held.len(), 1);
        assert!(shared.held[0].0 == "d" && shared.held[0].1.contains("자리가 없어요"));
        // An agent that has work takes no more, and work on the same files as what is going on waits.
        let going = [Busy { id: "x", agent: "codex", files: &ui }];
        let shared = share(&[], &open, &going, &agents).unwrap();
        assert_eq!(shared.given, [("b".to_string(), "claude".to_string()), ("c".to_string(), "opencode".to_string())]);
        assert_eq!(shared.held.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["a", "d"]);
        // Work with no range may touch anything: it goes alone.
        let loose = [Open { id: "n", title: "아무 데나", files: &any }, Open { id: "b", title: "API", files: &api }];
        let shared = share(&[], &loose, &[], &agents).unwrap();
        assert_eq!(shared.given.len(), 1);
        // The record orders the agents where it knows them: the one good at this kind of file gets it.
        let mut record: Vec<Outcome> = (0..5).map(|_| outcome("claude", true, &["src/ui/a.tsx"])).collect();
        record.extend((0..5).map(|_| outcome("codex", false, &["src/ui/b.tsx"])));
        let shared = share(&record, &[Open { id: "d", title: "패널 단추", files: &same }], &[], &agents).unwrap();
        assert_eq!(shared.given, [("d".to_string(), "claude".to_string())]);
        // Nobody to give to, a range outside the folder, and more than can be looked at: said, not failed.
        let shared = share(&[], &open[..1], &[], &[]).unwrap();
        assert!(shared.given.is_empty() && shared.held[0].1.contains("에이전트가 없어요"));
        let outside = files(&["../elsewhere"]);
        let shared = share(&[], &[Open { id: "o", title: "밖", files: &outside }], &[], &agents).unwrap();
        assert!(shared.given.is_empty() && shared.held[0].1.contains("폴더 안의 경로"));
        let many: Vec<String> = (0..20).map(|n| format!("m{n}")).collect();
        let ranges: Vec<Vec<String>> = (0..20).map(|n| files(&[&format!("part{n}")])).collect();
        let lots: Vec<Open> = many.iter().zip(&ranges).map(|(id, files)| Open { id, title: "일", files }).collect();
        let shared = share(&[], &lots, &[], &agents).unwrap();
        assert_eq!((shared.given.len(), shared.held.len()), (SHARE_MOST, 17));
        assert!(shared.held.iter().any(|(_, why)| why.contains("다음에 나눠요")));
    }

    /// Work an agent failed at goes to another, and is left for the user once enough have failed.
    #[test]
    fn work_an_agent_failed_at_goes_to_another_and_then_to_the_user() {
        let range = vec!["src/ui".to_string()];
        let open = [Open { id: "a", title: "패널", files: &range }];
        let agents = ["codex".to_string(), "claude".to_string(), "opencode".to_string()];
        let failed = |list: &[&str]| list.iter().map(|agent| ("a".to_string(), agent.to_string())).collect::<Vec<_>>();
        // Nobody failed: the first agent. It failed: the next one, not the same again.
        assert_eq!(share_again(&[], &open, &[], &agents, &[]).unwrap().given, [("a".to_string(), "codex".to_string())]);
        assert_eq!(share_again(&[], &open, &[], &agents, &failed(&["codex"])).unwrap().given, [("a".to_string(), "claude".to_string())]);
        assert_eq!(share_again(&[], &open, &[], &agents, &failed(&["codex", "claude"])).unwrap().given, [("a".to_string(), "opencode".to_string())]);
        // A failure on other work says nothing about this one.
        assert_eq!(share_again(&[], &open, &[], &agents, &[("other".to_string(), "codex".to_string())]).unwrap().given, [("a".to_string(), "codex".to_string())]);
        // Three have failed: it is left for the user, with the count.
        let left = share_again(&[], &open, &[], &agents, &failed(&["codex", "claude", "opencode"])).unwrap();
        assert!(left.given.is_empty() && left.held[0].1.contains("3번 오류로 멈췄어요"), "{left:?}");
        // Fewer agents than tries: everyone who can take it has failed.
        let two = &agents[..2];
        let left = share_again(&[], &open, &[], two, &failed(&["codex", "claude"])).unwrap();
        assert!(left.given.is_empty() && left.held[0].1.contains("모두 이 일에서 오류로 멈췄어요"), "{left:?}");
        // An agent that failed and can no longer be chosen still counts as a try, without breaking the plan.
        let left = share_again(&[], &open, &[], two, &failed(&["gone", "gone", "gone"])).unwrap();
        assert!(left.given.is_empty() && left.held[0].1.contains("3번"));
    }

    #[test]
    fn the_record_is_a_judge_for_the_engine() {
        use crate::decision::{Candidate, Judge, State, Status, Task};
        let record: Vec<Outcome> = (0..4).map(|_| outcome("claude", true, &["a.ts"])).collect();
        let candidate = |id: &str, agent: &str| Candidate { id: id.into(), agent: agent.into(), model: "m".into(), description: String::new(), capabilities: vec![], permissions: vec![], available: true, capacity: 1, cost: 0 };
        let state = State { revision: 1, context: String::new(), budget: 0, max_parallel: 1, max_attempts: 1, granted: vec![], tasks: vec![Task { id: "t".into(), request: "r".into(), context: String::new(), capabilities: vec![], permissions: vec![], files: vec!["b.ts".into()], writes: false, after: vec![], status: Status::Pending, attempts: 0, failed_candidates: vec![], candidate: None, run_id: None }], candidates: vec![candidate("c1", "claude"), candidate("c2", "codex")] };
        let judged = ByRecord(&record).judge(&state).unwrap();
        // Scores are by candidate id, read off the candidate's agent; the state judged is carried along.
        let score = |id: &str| judged.scores.iter().find(|s| s.candidate == id).map(|s| s.suitability).unwrap();
        assert!(score("c1") > 0.9 && score("c2") == 0.5 && judged.basis == state && judged.scorer == "record");
        assert_eq!(judged.sufficiency[0].sufficient, 1.0);
        assert_eq!(ByRecord(&[]).judge(&state).unwrap().sufficiency[0].sufficient, 0.0);
    }

    #[test]
    fn the_record_by_model_with_what_it_cost() {
        let mut a = outcome("claude", true, &[]);
        a.model = "sonnet".into();
        a.tokens = 10_000;
        a.seconds = 60;
        a.at = 100;
        let mut b = a.clone();
        b.good = false;
        b.tokens = 20_000;
        b.seconds = 0;
        b.at = 200;
        let mut c = outcome("claude", true, &[]);
        c.model = "opus".into();
        c.tokens = 50_000;
        c.seconds = 180;
        c.at = 300;
        let silent = outcome("codex", true, &[]);
        let all = [a, b, c, silent];
        let stats = stats(&all);
        // Most seen first; a missing time is left out of the mean, not counted as nothing.
        assert_eq!((stats[0].agent.as_str(), stats[0].model.as_str(), stats[0].seen, stats[0].good, stats[0].avg_tokens, stats[0].avg_seconds), ("claude", "sonnet", 2, 1, 15_000, 60));
        assert_eq!((stats[1].model.as_str(), stats[1].avg_tokens, stats[1].avg_seconds), ("opus", 50_000, 180));
        // An agent that reported nothing is 0, which the screen shows as unknown, not as free.
        assert_eq!((stats[2].agent.as_str(), stats[2].avg_tokens, stats[2].avg_seconds), ("codex", 0, 0));
        assert_eq!(spent_since(&all, "claude", 150), 70_000);
        assert_eq!(spent_since(&all, "claude", 0), 80_000);
        assert_eq!(spent_since(&all, "nobody", 0), 0);
    }

    fn with(agent: &str, model: &str, good: bool, tokens: u64) -> Outcome {
        Outcome { agent: agent.into(), model: model.into(), good, tokens, seconds: 60, ..Default::default() }
    }
    fn pick(agent: &str, model: &str) -> Pick {
        Pick { agent: agent.into(), model: model.into() }
    }
    fn nobody() -> std::collections::HashMap<String, f64> {
        std::collections::HashMap::new()
    }

    #[test]
    fn the_cheaper_model_takes_work_it_does_about_as_well() {
        let mut record = vec![];
        for _ in 0..4 {
            record.push(with("claude", "opus", true, 50_000));
            record.push(with("claude", "sonnet", true, 10_000));
        }
        let picks = [pick("claude", "opus"), pick("claude", "sonnet"), pick("codex", "")];
        let advised = advise_picks(&record, "", &[], &picks, &nobody(), None, &[]);
        let best = advised.best.expect("the record says enough");
        assert_eq!(best.pick, pick("claude", "sonnet"));
        assert_eq!(best.instead_of, Some(pick("claude", "opus")));
        assert!(best.why.contains("토큰이 적어서"), "{}", best.why);
        assert_eq!((best.avg_tokens, best.seen, best.good), (10_000, 4, 4));
        assert!(advised.left_out.is_empty());
    }

    #[test]
    fn a_clear_lead_in_quality_beats_a_lower_cost() {
        let mut record = vec![];
        for _ in 0..4 {
            record.push(with("claude", "opus", true, 50_000));
        }
        record.push(with("claude", "sonnet", true, 10_000));
        for _ in 0..3 {
            record.push(with("claude", "sonnet", false, 10_000));
        }
        let picks = [pick("claude", "opus"), pick("claude", "sonnet"), pick("codex", "")];
        let best = advise_picks(&record, "", &[], &picks, &nobody(), None, &[]).best.unwrap();
        assert_eq!(best.pick, pick("claude", "opus"));
        assert_eq!(best.instead_of, None);
    }

    #[test]
    fn an_agent_with_no_room_left_is_left_out_and_the_next_is_named() {
        let mut record = vec![];
        for i in 0..4 {
            record.push(with("claude", "sonnet", true, 10_000));
            // Codex has done about half as well here.
            record.push(with("codex", "", i % 2 == 0, 20_000));
        }
        let picks = [pick("claude", "sonnet"), pick("claude", "opus"), pick("codex", "")];
        // Nothing said about room: claude's record is clearly the better.
        assert_eq!(advise_picks(&record, "", &[], &picks, &nobody(), None, &[]).best.unwrap().pick, pick("claude", "sonnet"));
        // Claude's window is nearly used up.
        let mut room = nobody();
        room.insert("claude".into(), 0.02);
        let advised = advise_picks(&record, "", &[], &picks, &room, None, &[]);
        assert_eq!(advised.best.unwrap().pick, pick("codex", ""));
        assert_eq!(advised.left_out, vec![pick("claude", "sonnet"), pick("claude", "opus")]);
        // Everyone out of room: nobody is named, and the picks that were left out say so.
        room.insert("codex".into(), 0.0);
        let advised = advise_picks(&record, "", &[], &picks, &room, None, &[]);
        assert!(advised.best.is_none());
        assert_eq!(advised.left_out.len(), 3);
    }

    #[test]
    fn a_model_nobody_tried_is_as_good_as_its_agent_and_too_little_record_names_nobody() {
        let mut record = vec![];
        for _ in 0..4 {
            record.push(with("claude", "", true, 10_000));
        }
        // The new model has no record of its own: it stands where its agent stands, and costs what its agent costs.
        let picks = [pick("claude", ""), pick("claude", "haiku"), pick("codex", "")];
        let best = advise_picks(&record, "", &[], &picks, &nobody(), None, &[]).best.unwrap();
        assert_eq!(best.pick.agent, "claude");
        // Two outcomes are too few to name anyone.
        assert!(advise_picks(&record[..2], "", &[], &picks, &nobody(), None, &[]).best.is_none());
        // Nothing to choose among.
        assert_eq!(advise_picks(&record, "", &[], &[], &nobody(), None, &[]), Advised { best: None, left_out: vec![], too_slow: vec![] });
    }

    #[test]
    fn work_that_takes_longer_than_the_time_allowed_is_left_out() {
        let mut record = vec![];
        for _ in 0..4 {
            let mut slow = with("claude", "opus", true, 50_000);
            slow.seconds = 600;
            record.push(slow);
            let mut quick = with("claude", "sonnet", true, 30_000);
            quick.seconds = 90;
            record.push(quick);
        }
        for i in 0..4 {
            record.push(with("codex", "", i % 2 == 0, 20_000));
        }
        let picks = [pick("claude", "opus"), pick("claude", "sonnet"), pick("codex", "")];
        // Ten minutes allowed: opus averages exactly ten, which is not over.
        let all = advise_picks(&record, "", &[], &picks, &nobody(), Some(600), &[]);
        assert!(all.too_slow.is_empty());
        // Five minutes: opus is left out, with the time the record shows for it.
        let advised = advise_picks(&record, "", &[], &picks, &nobody(), Some(300), &[]);
        assert_eq!(advised.too_slow, vec![(pick("claude", "opus"), 600)]);
        assert_eq!(advised.best.unwrap().pick, pick("claude", "sonnet"));
        // A pick with no time in the record is not guessed at: codex stays, though its seconds are 60.
        assert!(!advised.too_slow.iter().any(|(p, _)| p.agent == "codex"));
        // One minute: sonnet is out too, and so is opus; codex (60 seconds) is all that is left.
        let tight = advise_picks(&record, "", &[], &picks, &nobody(), Some(60), &[]);
        assert_eq!(tight.too_slow.len(), 2);
        assert_eq!(tight.best.unwrap().pick, pick("codex", ""));
    }

    #[test]
    fn a_role_is_named_only_when_it_did_clearly_better_than_none() {
        let role = |agent: &str, role: &str, good: bool| Outcome { agent: agent.into(), role: role.into(), good, ..Default::default() };
        let mut record = vec![];
        // With the reviewer role: 4 of 4. With none: 2 of 6.
        for _ in 0..4 {
            record.push(role("claude", "reviewer", true));
        }
        for i in 0..6 {
            record.push(role("claude", "", i < 2));
        }
        let roles = ["reviewer".to_string(), "planner".to_string()];
        let advice = role_for(&record, "claude", &roles).expect("clearly better");
        assert_eq!((advice.name.as_str(), advice.seen, advice.good, advice.bare_seen, advice.bare_good), ("reviewer", 4, 4, 6, 2));
        // A role that is no longer in the library is not named, and another agent has its own record.
        assert!(role_for(&record, "claude", &["planner".to_string()]).is_none());
        assert!(role_for(&record, "codex", &roles).is_none());
        // Too few with the role, or no better than none: not named.
        assert!(role_for(&record[..2], "claude", &roles).is_none());
        let mut even = vec![];
        for i in 0..8 {
            even.push(role("claude", if i % 2 == 0 { "reviewer" } else { "" }, i % 4 < 2));
        }
        assert!(role_for(&even, "claude", &roles).is_none());
    }
}
