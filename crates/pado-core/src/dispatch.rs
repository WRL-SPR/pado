//! Who gets which work. Judging a result stays with rules (the board's checks); *choosing* who
//! to give a piece of work to is a different kind of question, with no single right answer, and
//! this is where it is answered.
//!
//! Two things live here. The record: what happened each time work was given to an agent, kept
//! per folder in a form a model could later be trained on (one JSON object a line). And the part
//! that chooses, behind one small trait ([`Chooser`]) so it can be exchanged: today it counts the
//! record ([`ByRecord`]); a small local model that answers with a choice rather than with prose
//! can take its place without anything else changing.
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

/// The work a choice is made for.
pub struct Work<'a> {
    pub title: &'a str,
    pub files: &'a [String],
}

/// The part that chooses: ranks the candidates for a piece of work, best first, each with its
/// reason. It answers with choices, never with prose, so a model that does only that fits here.
pub trait Chooser {
    fn rank(&self, work: &Work, candidates: &[String], record: &[Outcome]) -> Vec<Advice>;
}

/// Chooses by counting the folder's record. Work on the same kinds of files counts three times
/// as much as other work; with little to go on a candidate stays near the middle (one imagined
/// good and one imagined bad outcome are added, so one lucky run doesn't make a favourite).
pub struct ByRecord;

/// How much more an outcome on the same kinds of files weighs.
const ALIKE_WEIGHT: f64 = 3.0;

impl Chooser for ByRecord {
    fn rank(&self, work: &Work, candidates: &[String], record: &[Outcome]) -> Vec<Advice> {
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
}

/// The candidate worth naming, when the record says enough: the first of a ranking that has at
/// least three outcomes and stands clearly ahead of the next. Otherwise nobody is named.
pub fn pick(ranked: &[Advice]) -> Option<&Advice> {
    let first = ranked.first().filter(|a| a.seen >= 3)?;
    match ranked.get(1) {
        Some(next) if first.score - next.score < 0.08 => None,
        _ => Some(first),
    }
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
        // Nothing known: everyone level, as given, and nobody named.
        let ranked = ByRecord.rank(&work, &who, &[]);
        assert_eq!(ranked.iter().map(|a| a.agent.as_str()).collect::<Vec<_>>(), ["codex", "claude", "opencode"]);
        assert!(ranked.iter().all(|a| a.score == 0.5 && a.why.contains("기록이 없어요")) && pick(&ranked).is_none());
        // One lucky run doesn't make a favourite.
        let ranked = ByRecord.rank(&work, &who, &[outcome("claude", true, &["src/x.tsx"])]);
        assert_eq!(ranked[0].agent, "claude");
        assert!(pick(&ranked).is_none());
        // Enough of a record, clearly ahead: named, with the reason.
        let mut record: Vec<Outcome> = (0..5).map(|_| outcome("claude", true, &["src/a.tsx"])).collect();
        record.extend((0..5).map(|i| outcome("codex", i == 0, &["src/b.tsx"])));
        let ranked = ByRecord.rank(&work, &who, &record);
        let named = pick(&ranked).unwrap();
        assert_eq!((named.agent.as_str(), named.seen, named.good, named.alike), ("claude", 5, 5, 5));
        assert_eq!(named.why, "이 폴더에서 5건 중 5건을 한 번에 끝냈어요 · 비슷한 파일의 일은 5건 중 5건");
        assert_eq!(ranked.iter().map(|a| a.agent.as_str()).collect::<Vec<_>>(), ["claude", "opencode", "codex"]);
        // Work on the same kinds of files counts for more: good at Rust, poor at this kind.
        let mut record: Vec<Outcome> = (0..6).map(|_| outcome("codex", true, &["crates/a.rs"])).collect();
        record.extend((0..3).map(|_| outcome("codex", false, &["src/c.tsx"])));
        record.extend((0..3).map(|_| outcome("claude", true, &["src/d.tsx"])));
        let ranked = ByRecord.rank(&work, &who, &record);
        assert_eq!(ranked[0].agent, "claude");
        // With no files to go by, only the plain count is used.
        let plain = ByRecord.rank(&Work { title: "", files: &[] }, &who, &record);
        assert_eq!((plain[0].agent.as_str(), plain.iter().find(|a| a.agent == "codex").map(|a| a.alike)), ("claude", Some(0)));
        // Two that are level: nobody is named.
        let level: Vec<Outcome> = (0..4).flat_map(|_| [outcome("codex", true, &[]), outcome("claude", true, &[])]).collect();
        assert!(pick(&ByRecord.rank(&work, &who[..2], &level)).is_none());
    }
}
