//! The report every command ends with: the same findings the app shows, a verdict, and the exit
//! code that says it. Its JSON keys, rule ids and verdicts are the contract (`pado.report/1`);
//! the texts are for a person to read.
use crate::changes::{Changes, LISTED};
use crate::scope::Scope;
use crate::turn::Outcome;
use pado_board::scoring::{Finding, Level};
use pado_core::testrun;
use serde_json::{Value, json};

pub const SCHEMA: &str = "pado.report/1";
/// How much of the tests' output the report keeps: its end, where the results are.
const TEST_OUTPUT: usize = 2000;
/// How much of a cross reviewer's answer it keeps.
const ANSWER_KEPT: usize = 4000;

/// Why a person has to look, by id (`reasons` in the report): exit code 3 says one of these.
pub const DENIED: &str = "denied";
pub const REVIEW_MUST: &str = "review-must";
pub const REVIEW_FAILED: &str = "review-failed";
pub const OUT_OF_SCOPE: &str = "out-of-scope";
pub const NO_LEADER: &str = "no-leader";

/// How the command ended, and the exit code each way has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    /// Something it could not do (a program missing, a folder that isn't a repository).
    Error,
    /// A person has to decide: the agent asked for something nobody was there to allow.
    NeedsHuman,
    /// The tests failed, or a danger was found (a warning too, with `--strict`).
    Fail,
    /// The agent ran past its time.
    Timeout,
    /// The agent's usage limit was reached.
    Limit,
}

impl Verdict {
    pub fn code(self) -> u8 {
        match self {
            Verdict::Pass => 0,
            Verdict::Error => 1,
            Verdict::NeedsHuman => 3,
            Verdict::Fail => 4,
            Verdict::Timeout => 5,
            Verdict::Limit => 6,
        }
    }
    fn id(self) -> &'static str {
        match self {
            Verdict::Pass => "pass",
            Verdict::Error => "error",
            Verdict::NeedsHuman => "needs_human",
            Verdict::Fail => "fail",
            Verdict::Timeout => "timeout",
            Verdict::Limit => "limit",
        }
    }
    pub fn words(self) -> &'static str {
        match self {
            Verdict::Pass => "통과",
            Verdict::Error => "실행 오류",
            Verdict::NeedsHuman => "사람이 봐야 해요",
            Verdict::Fail => "검사 실패",
            Verdict::Timeout => "시간 초과",
            Verdict::Limit => "에이전트 사용량 한도",
        }
    }
}

/// How another vendor's agent's reading of the change went.
pub enum ReviewState {
    /// It answered: its words.
    Done(String),
    /// It was asked and gave no answer, and why.
    Failed(String),
    /// It wasn't asked, and why.
    Skipped(String),
}

/// The cross review a command asked for.
pub struct ReviewRun {
    pub reviewer: String,
    /// The agent that made the change, when known.
    pub worker: Option<String>,
    pub model: Option<String>,
    pub seconds: u64,
    pub state: ReviewState,
}

/// How the project's tests went.
pub enum Tests {
    /// Not run, and why.
    Skipped(String),
    Ran(testrun::Run),
    /// The command could not be started.
    Failed(String),
}

pub struct Report {
    pub command: &'static str,
    pub folder: String,
    /// Where the agent worked, when not in `folder` (its copy).
    pub place: Option<String>,
    pub changes: Option<Changes>,
    pub findings: Vec<Finding>,
    pub tests: Tests,
    pub agent: Option<Outcome>,
    /// What went wrong before the checks could be made.
    pub error: Option<String>,
    pub notes: Vec<String>,
    pub strict: bool,
    /// The range the change was to keep to, and the changed files outside it.
    pub scope: Scope,
    pub outside: Vec<String>,
    pub review: Option<ReviewRun>,
    /// Why a person has to look that the report's other parts don't say (a comparison's).
    pub more_reasons: Vec<&'static str>,
    /// A comparison's own verdict, from its candidates', and what it adds to the report: its
    /// fields, its lines for a person, and the last line it ends with.
    pub decided: Option<Verdict>,
    pub extra: Vec<(&'static str, Value)>,
    pub lines: Vec<String>,
    pub footer: Option<String>,
}

fn level(level: Level) -> &'static str {
    match level {
        Level::Danger => "danger",
        Level::Warn => "warn",
        Level::Info => "info",
        Level::Ok => "ok",
    }
}

/// A reason's id in the words a person reads.
pub fn reason_words(id: &str) -> &'static str {
    match id {
        DENIED => "권한 요청을 거절했어요",
        REVIEW_MUST => "교차 검토에 꼭 볼 것이 있어요",
        REVIEW_FAILED => "교차 검토를 하지 못했어요",
        OUT_OF_SCOPE => "범위 밖 파일을 바꿨어요",
        NO_LEADER => "앞선 후보가 하나로 정해지지 않았어요",
        _ => "확인이 필요해요",
    }
}

fn tail(text: &str, most: usize) -> String {
    let count = text.chars().count();
    text.chars().skip(count.saturating_sub(most)).collect()
}

impl Report {
    pub fn new(command: &'static str, folder: String, strict: bool) -> Report {
        Report { command, folder, place: None, changes: None, findings: vec![], tests: Tests::Skipped(String::new()), agent: None, error: None, notes: vec![], strict, scope: Scope::default(), outside: vec![], review: None, more_reasons: vec![], decided: None, extra: vec![], lines: vec![], footer: None }
    }

    /// Why a person has to look, by id: a permission declined, what the cross reviewer insists
    /// on or a review that didn't answer, a change outside the range. Each is what the board holds
    /// an item for a person for.
    pub fn reasons(&self) -> Vec<&'static str> {
        let mut out = vec![];
        if self.agent.as_ref().is_some_and(|a| a.denied_count > 0) {
            out.push(DENIED);
        }
        if self.findings.iter().any(|f| f.level == Level::Danger && f.rule.starts_with("review-")) {
            out.push(REVIEW_MUST);
        }
        if matches!(self.review, Some(ReviewRun { state: ReviewState::Failed(_), .. })) {
            out.push(REVIEW_FAILED);
        }
        if !self.outside.is_empty() {
            out.push(OUT_OF_SCOPE);
        }
        out.extend(self.more_reasons.iter().copied());
        out
    }

    /// The worst of what was found. A failure to run comes first, then the agent's own end, then
    /// the checks, then what a person still has to allow.
    pub fn verdict(&self) -> Verdict {
        if self.error.is_some() {
            return Verdict::Error;
        }
        if let Some(verdict) = self.decided {
            return verdict;
        }
        if let Some(agent) = &self.agent {
            if agent.limit {
                return Verdict::Limit;
            }
            if agent.timed_out {
                return Verdict::Timeout;
            }
            if agent.error.is_some() {
                return Verdict::Error;
            }
        }
        let tests_failed = matches!(&self.tests, Tests::Ran(run) if !run.success) || matches!(self.tests, Tests::Failed(_));
        // What the cross reviewer insists on is for a person to weigh, as the board has it.
        let worst = |l: Level| self.findings.iter().any(|f| f.level == l && !(l == Level::Danger && f.rule.starts_with("review-")));
        if tests_failed || worst(Level::Danger) || (self.strict && worst(Level::Warn)) {
            return Verdict::Fail;
        }
        if !self.reasons().is_empty() {
            return Verdict::NeedsHuman;
        }
        Verdict::Pass
    }

    pub fn to_json(&self) -> Value {
        let verdict = self.verdict();
        let changed = self.changes.as_ref().map(|c| c.files.iter().take(LISTED).map(|f| json!({"path": f.path, "status": f.status})).collect::<Vec<_>>());
        let tests = match &self.tests {
            Tests::Skipped(why) => json!({"state": "skipped", "reason": why}),
            Tests::Ran(run) => json!({"state": if run.timed_out { "timeout" } else if run.success { "pass" } else { "fail" }, "command": run.command, "code": run.code, "seconds": run.seconds, "output": tail(&run.output, TEST_OUTPUT)}),
            Tests::Failed(error) => json!({"state": "error", "message": error}),
        };
        let mut out = json!({
            "schema": SCHEMA,
            "command": self.command,
            "folder": self.folder,
            "against": self.changes.as_ref().map(|c| c.against.clone()),
            "changed": changed,
            "changed_count": self.changes.as_ref().map(|c| c.files.len()),
            "findings": self.findings.iter().map(|f| json!({"level": level(f.level), "rule": f.rule, "text": f.text})).collect::<Vec<_>>(),
            "tests": tests,
            "error": self.error,
            "notes": self.notes,
            "reasons": self.reasons(),
            "verdict": verdict.id(),
            "exit": verdict.code(),
        });
        if let Some(place) = &self.place {
            out["place"] = json!(place);
        }
        if !self.scope.is_empty() {
            out["scope"] = json!({"given": self.scope.given, "outside": self.outside.iter().take(LISTED).collect::<Vec<_>>(), "outside_count": self.outside.len()});
        }
        if let Some(review) = &self.review {
            let (state, key, text) = match &review.state {
                ReviewState::Done(answer) => ("done", "answer", tail(answer, ANSWER_KEPT)),
                ReviewState::Failed(why) => ("error", "message", why.clone()),
                ReviewState::Skipped(why) => ("skipped", "reason", why.clone()),
            };
            out["review"] = json!({"reviewer": review.reviewer, "worker": review.worker, "model": review.model, "seconds": review.seconds, "state": state, key: text});
        }
        for (key, value) in &self.extra {
            out[*key] = value.clone();
        }
        if let Some(agent) = &self.agent {
            out["agent"] = agent.to_json();
            out["denied"] = json!(agent.denied);
            out["denied_count"] = json!(agent.denied_count);
            out["allowed"] = json!(agent.allowed);
            out["allowed_count"] = json!(agent.allowed_count);
            out["auto_allow"] = json!({"safe": agent.auto_allow.0, "tests": agent.auto_allow.1});
        }
        out
    }

    /// The report as a person reads it in a terminal.
    pub fn to_text(&self) -> String {
        let mut out = vec![format!("pado-cli {}: {}", self.command, self.folder)];
        if let Some(place) = &self.place {
            out.push(format!("작업 복사본: {place}"));
        }
        if let Some(agent) = &self.agent {
            let tokens = agent.tokens.map(|(i, o, c)| format!(", 토큰 입력 {i} · 출력 {o} · 캐시 {c}")).unwrap_or_default();
            out.push(format!("에이전트: {} ({}초{tokens})", agent.agent, agent.seconds));
            if let Some(error) = &agent.error {
                out.push(format!("  오류: {error}"));
            }
            if agent.timed_out {
                out.push("  제한 시간이 지나 멈췄어요".into());
            }
            if let Some(reply) = &agent.reply {
                let first: Vec<&str> = reply.lines().filter(|l| !l.trim().is_empty()).take(6).collect();
                out.push(format!("  마지막 답: {}", first.join("\n    ")));
            }
            let line = |ask: &Value| {
                let input: String = ask["input"].as_str().unwrap_or("").chars().take(120).collect();
                let grade = match ask["grade"].as_str() {
                    Some("safe") => "안전",
                    Some("test") => "테스트",
                    Some("danger") => "위험",
                    _ => "불명",
                };
                format!("  - [{grade}] {} {input} — {}", ask["tool"].as_str().unwrap_or("?"), ask["reason"].as_str().unwrap_or(""))
            };
            if agent.allowed_count > 0 {
                out.push(format!("자동 허용한 권한 요청 {}개:", agent.allowed_count));
                out.extend(agent.allowed.iter().map(line));
            }
            if agent.denied_count > 0 {
                out.push(format!("거절한 권한 요청 {}개 (화면이 없어 확실히 안전한 것만 허용해요):", agent.denied_count));
                out.extend(agent.denied.iter().map(line));
            }
        }
        if let Some(error) = &self.error {
            out.push(format!("오류: {error}"));
        }
        if !self.scope.is_empty() {
            out.push(format!("범위: {}", self.scope.given.join(", ")));
        }
        if let Some(changes) = &self.changes {
            let names: Vec<&str> = changes.files.iter().take(5).map(|f| f.path.as_str()).collect();
            let more = if changes.files.len() > 5 { format!(" 외 {}개", changes.files.len() - 5) } else { String::new() };
            out.push(if changes.files.is_empty() { format!("바뀐 파일 없음 ({}와 비교)", changes.against) } else { format!("바뀐 파일 {}개 ({}와 비교): {}{more}", changes.files.len(), changes.against, names.join(", ")) });
        }
        for f in &self.findings {
            let mark = match f.level {
                Level::Danger => "[위험]",
                Level::Warn => "[경고]",
                Level::Info => "[참고]",
                Level::Ok => "[좋음]",
            };
            out.push(format!("{mark} {}", f.text));
        }
        match &self.tests {
            Tests::Skipped(why) if why.is_empty() => {}
            Tests::Skipped(why) => out.push(format!("테스트: 돌리지 않았어요 ({why})")),
            Tests::Ran(run) => {
                let how = if run.timed_out { "시간 초과".to_string() } else if run.success { "통과".to_string() } else { format!("실패 (코드 {})", run.code.map_or("없음".to_string(), |c| c.to_string())) };
                out.push(format!("테스트: {} — {how}, {}초", run.command, run.seconds));
                if !run.success {
                    let lines: Vec<&str> = run.output.lines().collect();
                    out.extend(lines[lines.len().saturating_sub(15)..].iter().map(|l| format!("  | {l}")));
                }
            }
            Tests::Failed(error) => out.push(format!("테스트: 실행하지 못했어요 ({error})")),
        }
        if let Some(review) = &self.review {
            let who = if review.reviewer == "codex" { "Codex" } else { "Claude Code" };
            out.push(match &review.state {
                ReviewState::Done(_) => format!("교차 검토: {who} ({}초)", review.seconds),
                ReviewState::Failed(why) => format!("교차 검토: {who}가 답하지 않았어요 ({why})"),
                ReviewState::Skipped(why) => format!("교차 검토: 하지 않았어요 ({why})"),
            });
        }
        out.extend(self.lines.iter().cloned());
        out.extend(self.notes.iter().map(|n| format!("참고: {n}")));
        let verdict = self.verdict();
        if verdict == Verdict::NeedsHuman {
            out.push(format!("사람이 볼 이유: {}", self.reasons().into_iter().map(reason_words).collect::<Vec<_>>().join(", ")));
        }
        out.push(format!("판정: {} (종료 코드 {})", verdict.words(), verdict.code()));
        out.extend(self.footer.clone());
        out.join("\n") + "\n"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(level: Level) -> Finding {
        Finding { level, rule: "r".into(), text: "t".into() }
    }
    fn ran(success: bool) -> Tests {
        Tests::Ran(testrun::Run { command: "t".into(), success, code: Some(if success { 0 } else { 1 }), seconds: 1, output: "out".into(), timed_out: false })
    }

    #[test]
    fn the_worst_finding_decides_the_exit_code() {
        let mut r = Report::new("check", "f".into(), false);
        assert_eq!(r.verdict(), Verdict::Pass);
        r.findings.push(finding(Level::Warn));
        assert_eq!(r.verdict().code(), 0, "a warning alone passes");
        r.strict = true;
        assert_eq!(r.verdict().code(), 4, "unless asked to be strict");
        r.strict = false;
        r.tests = ran(false);
        assert_eq!(r.verdict(), Verdict::Fail);
        r.tests = ran(true);
        r.findings.push(finding(Level::Danger));
        assert_eq!(r.verdict(), Verdict::Fail);
        r.findings.clear();
        // A declined request asks for a person, but a failed check says more.
        r.agent = Some(Outcome { denied_count: 1, ..Default::default() });
        assert_eq!(r.verdict().code(), 3);
        r.findings.push(finding(Level::Danger));
        assert_eq!(r.verdict().code(), 4);
        assert_eq!(r.reasons(), [DENIED]);
        r.agent.as_mut().unwrap().timed_out = true;
        assert_eq!(r.verdict().code(), 5);
        r.agent.as_mut().unwrap().limit = true;
        assert_eq!(r.verdict().code(), 6);
        r.error = Some("x".into());
        assert_eq!(r.verdict().code(), 1);
        let json = r.to_json();
        assert_eq!((json["schema"].as_str(), json["verdict"].as_str(), json["exit"].as_u64()), (Some(SCHEMA), Some("error"), Some(1)));
        assert!(r.to_text().ends_with("판정: 실행 오류 (종료 코드 1)\n"));
    }

    #[test]
    fn what_the_reviewer_insists_on_and_a_change_out_of_range_ask_for_a_person() {
        let mut r = Report::new("review", "f".into(), false);
        r.findings.push(Finding { level: Level::Danger, rule: "review-codex".into(), text: "Codex: a.py:1 — x".into() });
        assert_eq!((r.verdict(), r.reasons()), (Verdict::NeedsHuman, vec![REVIEW_MUST]));
        r.outside = vec!["README.md".into()];
        r.review = Some(ReviewRun { reviewer: "codex".into(), worker: None, model: None, seconds: 1, state: ReviewState::Failed("x".into()) });
        assert_eq!(r.reasons(), [REVIEW_MUST, REVIEW_FAILED, OUT_OF_SCOPE]);
        let json = r.to_json();
        assert_eq!((json["exit"].as_u64(), json["review"]["state"].as_str(), json["reasons"].as_array().map(Vec::len)), (Some(3), Some("error"), Some(3)));
        assert!(r.to_text().contains("사람이 볼 이유: 교차 검토에 꼭 볼 것이 있어요, 교차 검토를 하지 못했어요, 범위 밖 파일을 바꿨어요"));
        // A danger of the checks themselves still fails.
        r.findings.push(finding(Level::Danger));
        assert_eq!(r.verdict(), Verdict::Fail);
        // Nothing to look at: no reasons, and the list is there all the same.
        let plain = Report::new("check", "f".into(), false).to_json();
        assert_eq!(plain["reasons"], json!([]));
        assert!(plain.get("review").is_none() && plain.get("scope").is_none());
    }
}
