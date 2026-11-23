//! The report every command ends with: the same findings the app shows, a verdict, and the exit
//! code that says it. Its JSON keys, rule ids and verdicts are the contract (`pado.report/1`);
//! the texts are for a person to read.
use crate::changes::{Changes, LISTED};
use crate::turn::Outcome;
use pado_board::scoring::{Finding, Level};
use pado_core::testrun;
use serde_json::{Value, json};

pub const SCHEMA: &str = "pado.report/1";
/// How much of the tests' output the report keeps: its end, where the results are.
const TEST_OUTPUT: usize = 2000;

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
    fn words(self) -> &'static str {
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
}

fn level(level: Level) -> &'static str {
    match level {
        Level::Danger => "danger",
        Level::Warn => "warn",
        Level::Info => "info",
        Level::Ok => "ok",
    }
}

fn tail(text: &str, most: usize) -> String {
    let count = text.chars().count();
    text.chars().skip(count.saturating_sub(most)).collect()
}

impl Report {
    pub fn new(command: &'static str, folder: String, strict: bool) -> Report {
        Report { command, folder, place: None, changes: None, findings: vec![], tests: Tests::Skipped(String::new()), agent: None, error: None, notes: vec![], strict }
    }

    /// The worst of what was found. A failure to run comes first, then the agent's own end, then
    /// the checks, then what a person still has to allow.
    pub fn verdict(&self) -> Verdict {
        if self.error.is_some() {
            return Verdict::Error;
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
        let worst = |l: Level| self.findings.iter().any(|f| f.level == l);
        if tests_failed || worst(Level::Danger) || (self.strict && worst(Level::Warn)) {
            return Verdict::Fail;
        }
        if self.agent.as_ref().is_some_and(|a| a.denied_count > 0) {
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
            "verdict": verdict.id(),
            "exit": verdict.code(),
        });
        if let Some(place) = &self.place {
            out["place"] = json!(place);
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
        out.extend(self.notes.iter().map(|n| format!("참고: {n}")));
        let verdict = self.verdict();
        out.push(format!("판정: {} (종료 코드 {})", verdict.words(), verdict.code()));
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
}
