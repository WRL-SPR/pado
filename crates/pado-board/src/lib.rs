//! The work board's rules, apart from any window or file (docs/multi-session-plan.md, step 2):
//! what is ready to start, what a worker is told, how its answer is read, whether its work counts
//! as done, where an item stands in the flow, and how the candidates of a comparison score. Every
//! Pado shell judges the same way by calling this crate; nothing here reads a file, starts a
//! process or names a UI toolkit.
//!
//! The same rules as src/agents/boardLogic.ts and src/agents/scoring.ts, which the Tauri app's
//! page still runs, with the same tests. Until the page calls into this crate, a change to one is
//! a change to both.
use serde::{Deserialize, Serialize};

pub mod check;
pub mod plan;
pub mod review;
pub mod rules;
pub mod scoring;

/// The most a result may hold on disk; the flow sets the limit a worker is held to.
pub const RESULT_LIMIT: usize = 1000;

#[derive(Clone, Copy, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Todo,
    Doing,
    Review,
    Done,
    Blocked,
}

/// A step of the flow, in the order an item goes through them.
#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Assign,
    Work,
    Result,
    Tests,
    Review,
    Danger,
    Manual,
    Commit,
    Done,
}

impl Stage {
    pub const ALL: [Stage; 9] = [Stage::Assign, Stage::Work, Stage::Result, Stage::Tests, Stage::Review, Stage::Danger, Stage::Manual, Stage::Commit, Stage::Done];

    pub fn label(self) -> &'static str {
        match self {
            Stage::Assign => "넘김",
            Stage::Work => "작업",
            Stage::Result => "결과 줄",
            Stage::Tests => "테스트",
            Stage::Review => "교차 검토",
            Stage::Danger => "위험 신호",
            Stage::Manual => "직접 확인",
            Stage::Commit => "커밋",
            Stage::Done => "끝남",
        }
    }
}

/// The step an item stopped at is "" in the file when it never did.
mod stopped {
    use super::Stage;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(v: &Option<Stage>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            Some(stage) => stage.serialize(s),
            None => s.serialize_str(""),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Stage>, D::Error> {
        let text = String::deserialize(d)?;
        if text.is_empty() {
            return Ok(None);
        }
        Stage::deserialize(serde::de::value::StrDeserializer::<D::Error>::new(&text)).map(Some)
    }
}

/// One thing to do, as the board file holds it.
#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Item {
    pub id: String,
    pub title: String,
    /// What and why, short; long material is pointed to.
    pub goal: String,
    /// What the worker must hand back.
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
    /// The session that has it.
    pub session: String,
    pub status: Status,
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
    /// How many times it was sent back to the worker.
    pub bounces: u32,
    /// The step of the flow it last stopped at.
    #[serde(with = "stopped")]
    pub stopped: Option<Stage>,
    /// The checking steps that really ran for it; one that was skipped isn't shown as passed.
    pub ran: Vec<Stage>,
    /// What the turn's check found that a person should see, worst first: "위험: …", "주의: …".
    pub signals: Vec<String>,
    /// When it began waiting for the user to look (ms since 1970); 0 when it isn't.
    pub waiting: u64,
    pub updated: u64,
}

/// One look the user took at an item that waited for them: what the week's numbers are made of.
#[derive(Clone, Default, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Review {
    /// When they decided (ms since 1970).
    pub at: u64,
    /// How long the item had waited, in seconds.
    pub waited: u64,
    /// How many times it had been sent back to its worker before it got to them.
    pub bounces: u32,
    /// What the report told them to look at, besides why it waited.
    pub flags: Vec<review::Look>,
    /// They sent it back rather than approve it.
    pub sent_back: bool,
}

/// What a worker did before its first edit: how much it had to find out for itself.
#[derive(Clone, Copy, Default, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct Start {
    /// When the item's work came back (ms since 1970).
    pub at: u64,
    /// Its brief came with code read beforehand.
    pub packet: bool,
    /// Files it read outside the range it was given.
    pub reads: u32,
    /// Files it read inside its range; those it has to.
    pub own: u32,
    /// Searches for files or text.
    pub searches: u32,
    /// Commands it ran; some agents read and search only this way.
    pub commands: u32,
}

/// The most looks and holds a board keeps; older ones fall off.
pub const REVIEW_KEEP: usize = 200;

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Board {
    pub v: u32,
    /// Commit each item's files when it is done (one item, one commit).
    pub commit: bool,
    pub items: Vec<Item>,
    /// The user's last looks at waiting items, oldest first, at most [`REVIEW_KEEP`].
    pub reviews: Vec<Review>,
    /// When the review queue's limit held new work back (ms since 1970), oldest first, at most [`REVIEW_KEEP`].
    pub holds: Vec<u64>,
    /// What workers did before their first edit, oldest first, at most [`REVIEW_KEEP`].
    pub starts: Vec<Start>,
}

impl Default for Board {
    fn default() -> Self {
        Board { v: 1, commit: false, items: vec![], reviews: vec![], holds: vec![], starts: vec![] }
    }
}

impl Board {
    /// Removing a card also releases its dependants; running work is never removed.
    /// Cleanup uses only the approved done ids, so work finished later is kept.
    pub fn remove_items(&mut self, ids: &[String], done_only: bool) -> usize {
        let removed: std::collections::HashSet<String> = self.items.iter()
            .filter(|i| ids.contains(&i.id) && if done_only { i.status == Status::Done } else { i.status != Status::Doing })
            .map(|i| i.id.clone()).collect();
        self.items.retain(|i| !removed.contains(&i.id));
        for item in &mut self.items { item.after.retain(|id| !removed.contains(id)); }
        removed.len()
    }
    pub fn item(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }
}

/// Another vendor's agent that reads a diff before an item closes.
#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Reviewer {
    Claude,
    Codex,
}

/// "" in the file for no cross review.
mod reviewer {
    use super::Reviewer;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(v: &Option<Reviewer>, s: S) -> Result<S::Ok, S::Error> {
        match v {
            Some(r) => r.serialize(s),
            None => s.serialize_str(""),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Reviewer>, D::Error> {
        let text = String::deserialize(d)?;
        if text.is_empty() {
            return Ok(None);
        }
        Reviewer::deserialize(serde::de::value::StrDeserializer::<D::Error>::new(&text)).map(Some)
    }
}

/// The flow: the rules every item of a folder's board goes through, as data the user can see and
/// change. It decides how much is checked before an item closes, so a shell keeps it where the
/// agent can't write it and asks the user before a change that checks less ([`Flow::loosened`]).
#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Flow {
    /// How many times an item is sent back to its worker before the user is asked.
    pub bounce_limit: u32,
    /// The longest result a worker may leave, in characters.
    pub result_limit: u32,
    /// Danger findings in a turn's check wait for the user.
    pub danger_review: bool,
    /// An item that wants tests waits for the user when the project has no confirmed test command.
    pub no_tests_review: bool,
    #[serde(with = "reviewer")]
    pub cross_review: Option<Reviewer>,
    /// When an item closes, its session gets the next ready one without being asked.
    pub auto_next: bool,
    /// No new item is handed out while this many wait for the user to look; 0 for no limit.
    pub review_limit: u32,
}

impl Default for Flow {
    fn default() -> Self {
        Flow { bounce_limit: 2, result_limit: 300, danger_review: true, no_tests_review: true, cross_review: None, auto_next: false, review_limit: 3 }
    }
}

impl Flow {
    pub fn check(&self) -> Result<(), String> {
        if self.bounce_limit > 5 {
            return Err("돌려보내기는 5번까지 정할 수 있어요".into());
        }
        if !(100..=RESULT_LIMIT as u32).contains(&self.result_limit) {
            return Err(format!("결과 길이는 100자에서 {RESULT_LIMIT}자 사이로 정해 주세요"));
        }
        if self.review_limit > 20 {
            return Err("검토 줄 한도는 20개까지 정할 수 있어요".into());
        }
        Ok(())
    }

    /// What `new` checks less, or does more on its own, than `self`: the lines to show the user.
    pub fn loosened(&self, new: &Flow) -> Vec<&'static str> {
        let mut out = vec![];
        if self.danger_review && !new.danger_review {
            out.push("검사에서 위험 신호가 나와도 사용자 확인 없이 끝내요");
        }
        if self.no_tests_review && !new.no_tests_review {
            out.push("테스트 명령이 없으면 테스트 없이 끝내요");
        }
        if self.cross_review.is_some() && new.cross_review.is_none() {
            out.push("다른 회사 에이전트의 교차 검토를 하지 않아요");
        }
        if !self.auto_next && new.auto_next {
            out.push("일이 끝나면 묻지 않고 다음 일을 같은 세션에 넘겨요");
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removing_approved_done_cards_keeps_work_reviews_and_later_finished_cards() {
        let mut b = Board { items: vec![
            Item { id: "done".into(), status: Status::Done, ..Default::default() },
            Item { id: "later".into(), status: Status::Done, ..Default::default() },
            Item { id: "todo".into(), after: vec!["done".into(), "later".into()], ..Default::default() },
            Item { id: "doing".into(), status: Status::Doing, ..Default::default() },
            Item { id: "review".into(), status: Status::Review, ..Default::default() },
        ], holds: vec![7], reviews: vec![Review::default()], ..Default::default() };
        assert_eq!(b.remove_items(&["done".into(), "todo".into(), "review".into(), "doing".into()], true), 1);
        assert_eq!(b.item("todo").unwrap().after, ["later"]);
        assert!(b.item("review").is_some() && b.item("doing").is_some() && b.item("later").is_some());
        assert_eq!((b.holds.clone(), b.reviews.len()), (vec![7], 1));
        assert_eq!(b.remove_items(&["doing".into(), "review".into()], false), 1);
        assert!(b.item("doing").is_some());
    }
    #[test]
    fn reads_the_files_the_tauri_app_writes() {
        let board: Board = serde_json::from_str(
            r#"{"v":1,"commit":true,"items":[{"id":"a","title":"t","status":"review","stopped":"tests","ran":["danger"],"after":[],"bounces":1},{"id":"b","title":"u","status":"todo","stopped":""}]}"#,
        )
        .unwrap();
        assert_eq!((board.items[0].status, board.items[0].stopped, &board.items[0].ran[..]), (Status::Review, Some(Stage::Tests), &[Stage::Danger][..]));
        assert_eq!(board.items[1].stopped, None);
        // A board from before looks were kept has none; one that has them reads their flags by name.
        assert!(board.reviews.is_empty() && board.holds.is_empty());
        let kept: Board = serde_json::from_str(r#"{"reviews":[{"at":5,"waited":60,"flags":["signal","outside"],"sent_back":true}],"holds":[7]}"#).unwrap();
        assert_eq!((&kept.reviews[0].flags[..], kept.reviews[0].sent_back, &kept.holds[..]), (&[review::Look::Signal, review::Look::Outside][..], true, &[7][..]));
        // And writes them back the same way.
        let text = serde_json::to_string(&board.items[1]).unwrap();
        assert!(text.contains(r#""stopped":"""#) && text.contains(r#""status":"todo""#), "{text}");
        let flow: Flow = serde_json::from_str(r#"{"bounce_limit":3,"cross_review":"codex"}"#).unwrap();
        assert_eq!((flow.bounce_limit, flow.cross_review, flow.danger_review, flow.review_limit), (3, Some(Reviewer::Codex), true, 3));
        assert!(serde_json::to_string(&Flow::default()).unwrap().contains(r#""cross_review":"""#));
        assert!(serde_json::from_str::<Flow>(r#"{"cross_review":"cmd.exe"}"#).is_err());
    }

    #[test]
    fn a_flow_that_checks_less_is_named() {
        let d = Flow::default();
        assert!(d.check().is_ok());
        assert!(d.loosened(&d).is_empty());
        assert!(d.loosened(&Flow { cross_review: Some(Reviewer::Codex), bounce_limit: 0, result_limit: 500, ..d.clone() }).is_empty());
        assert_eq!(d.loosened(&Flow { danger_review: false, no_tests_review: false, auto_next: true, ..d.clone() }).len(), 3);
        assert_eq!(Flow { cross_review: Some(Reviewer::Codex), ..d.clone() }.loosened(&d).len(), 1);
        assert!(Flow { bounce_limit: 6, ..d.clone() }.check().is_err());
        assert!(Flow { result_limit: 5000, ..d.clone() }.check().is_err());
        assert!(Flow { review_limit: 21, ..d.clone() }.check().is_err());
        // How much may wait for the user is theirs to pace; no check is lost by changing it.
        assert!(d.loosened(&Flow { review_limit: 0, ..d.clone() }).is_empty());
    }
}
