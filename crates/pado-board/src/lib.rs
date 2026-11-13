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
    pub updated: u64,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
#[serde(default)]
pub struct Board {
    pub v: u32,
    /// Commit each item's files when it is done (one item, one commit).
    pub commit: bool,
    pub items: Vec<Item>,
}

impl Default for Board {
    fn default() -> Self {
        Board { v: 1, commit: false, items: vec![] }
    }
}

impl Board {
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
}

impl Default for Flow {
    fn default() -> Self {
        Flow { bounce_limit: 2, result_limit: 300, danger_review: true, no_tests_review: true, cross_review: None, auto_next: false }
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
    fn reads_the_files_the_tauri_app_writes() {
        let board: Board = serde_json::from_str(
            r#"{"v":1,"commit":true,"items":[{"id":"a","title":"t","status":"review","stopped":"tests","ran":["danger"],"after":[],"bounces":1},{"id":"b","title":"u","status":"todo","stopped":""}]}"#,
        )
        .unwrap();
        assert_eq!((board.items[0].status, board.items[0].stopped, &board.items[0].ran[..]), (Status::Review, Some(Stage::Tests), &[Stage::Danger][..]));
        assert_eq!(board.items[1].stopped, None);
        // And writes them back the same way.
        let text = serde_json::to_string(&board.items[1]).unwrap();
        assert!(text.contains(r#""stopped":"""#) && text.contains(r#""status":"todo""#), "{text}");
        let flow: Flow = serde_json::from_str(r#"{"bounce_limit":3,"cross_review":"codex"}"#).unwrap();
        assert_eq!((flow.bounce_limit, flow.cross_review, flow.danger_review), (3, Some(Reviewer::Codex), true));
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
    }
}
