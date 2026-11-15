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
    /// A board item: "approved", "approved-after-rework", "sent-back". A comparison: "chosen",
    /// "passed-over". A task given directly: "brought-in", "reverted", "discarded".
    pub how: String,
    /// How many times it had been sent back before this.
    pub bounces: u32,
    pub seconds: u64,
    /// Input and output tokens it reported.
    pub tokens: u64,
    /// Warnings and dangers its checks raised.
    pub risks: u32,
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

/// Gives the work that could start now to the agents that can take it, as many pieces as can
/// run side by side: asked of `decision`'s engine, so the same rules hold as for one piece. An
/// agent takes one piece at a time, two pieces that may touch the same files (or one with no
/// range) do not run together, and at most [`SHARE_MOST`] start at once. Where the folder's
/// record knows the agents apart, the better one for the kind of work gets it; where it does
/// not, they are taken as they were given. Nothing is started here: the caller shows the result
/// and starts what the user accepts.
pub fn share(record: &[Outcome], open: &[Open], busy: &[Busy], agents: &[String]) -> Result<Shared, String> {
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
            tasks.push(task(o.id, o.title, o.files, Status::Pending, None));
        }
    }
    let mut names: Vec<&str> = vec![];
    for agent in agents.iter().map(String::as_str).chain(busy.iter().map(|b| b.agent)) {
        if !agent.trim().is_empty() && !names.contains(&agent) && names.len() < 16 {
            names.push(agent);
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
    let state = State { revision: 0, context: String::new(), budget: 0, max_parallel: (going + SHARE_MOST).min(16), max_attempts: 1, granted: vec![], tasks, candidates };
    let judgments = ByRecord(record).judge(&state)?;
    // Any agent may take any work: the record only orders them where it knows something.
    let planned = plan(&state, &judgments, &Policy { min_suitability: 0.0, min_sufficiency: 0.0 })?;
    out.given = state.tasks.iter().filter_map(|t| planned.assignments.iter().find(|a| a.task == t.id).map(|a| (a.task.clone(), a.candidate.clone()))).collect();
    for hold in planned.held.iter().filter(|h| !busy.iter().any(|b| b.id == h.task)) {
        let why = if !state.candidates.iter().any(|c| c.available) {
            "쓸 수 있는 에이전트가 없어요"
        } else {
            "지금은 자리가 없어요: 에이전트가 모두 일하고 있거나, 같은 파일을 건드릴 수 있는 일이 먼저 가요"
        };
        out.held.push((hold.task.clone(), why.into()));
    }
    Ok(out)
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
}
