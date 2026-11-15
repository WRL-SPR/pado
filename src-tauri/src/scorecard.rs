//! The comparison scorecard for the page: the page hands over what each candidate's session holds
//! and gets the scores back. The rules are pado-board's (`scoring`), shared with the native app;
//! nothing is counted or ranked in the page.
use pado_board::scoring::{self, Column, Level, TestOutcome};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How many candidates and how many checks of each are looked at.
const MAX_CANDIDATES: usize = 8;
const MAX_CHECKS: usize = 500;

#[derive(Deserialize)]
pub struct FindingIn {
    level: String,
    rule: String,
    text: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestIn {
    success: bool,
    timed_out: bool,
}

#[derive(Deserialize)]
pub struct CheckIn {
    #[serde(default)]
    findings: Vec<FindingIn>,
    /// How the tests went, when they ran after the turn.
    tests: Option<TestIn>,
    #[serde(default)]
    reviewed: bool,
}

#[derive(Deserialize, Serialize, Clone, Copy)]
pub struct LinesIo {
    added: u32,
    removed: u32,
}

#[derive(Deserialize)]
pub struct CandidateIn {
    busy: bool,
    #[serde(default)]
    checks: Vec<CheckIn>,
    files: u32,
    lines: Option<LinesIo>,
    seconds: u64,
    tokens: Option<u64>,
    #[serde(default)]
    cached: u64,
}

#[derive(Serialize)]
pub struct ReviewOut {
    must: u32,
    should: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScoreOut {
    busy: bool,
    /// "pass", "fail", "timeout" or "none".
    tests: &'static str,
    danger: u32,
    warn: u32,
    review: Option<ReviewOut>,
    files: u32,
    lines: Option<LinesIo>,
    seconds: u64,
    /// "1분 5초".
    seconds_text: String,
    tokens: Option<u64>,
    cached: u64,
}

#[derive(Serialize)]
pub struct Table {
    scores: Vec<ScoreOut>,
    /// Per column, the candidates that stand best there.
    leaders: BTreeMap<&'static str, Vec<usize>>,
    /// The one candidate ahead on what the checks can tell.
    ahead: Option<usize>,
}

fn candidate(c: CandidateIn) -> scoring::Candidate {
    scoring::Candidate {
        busy: c.busy,
        checks: c
            .checks
            .into_iter()
            .take(MAX_CHECKS)
            .map(|k| scoring::Check {
                findings: k.findings.into_iter().map(|f| scoring::Finding { level: match f.level.as_str() { "danger" => Level::Danger, "warn" => Level::Warn, "ok" => Level::Ok, _ => Level::Info }, rule: f.rule, text: f.text }).collect(),
                tests: k.tests.map(|t| scoring::TestRun { success: t.success, timed_out: t.timed_out }),
                reviewed: k.reviewed,
            })
            .collect(),
        files: c.files,
        lines: c.lines.map(|l| scoring::Lines { added: l.added, removed: l.removed }),
        seconds: c.seconds,
        tokens: c.tokens,
        cached: c.cached,
    }
}

/// The scores of a comparison's candidates, in the order given.
#[tauri::command]
pub fn score_table(candidates: Vec<CandidateIn>) -> Table {
    let scores: Vec<scoring::Score> = candidates.into_iter().take(MAX_CANDIDATES).map(|c| scoring::score(&candidate(c))).collect();
    let name = |col: Column| match col {
        Column::Tests => "tests",
        Column::Danger => "danger",
        Column::Review => "review",
        Column::Lines => "lines",
        Column::Seconds => "seconds",
        Column::Tokens => "tokens",
    };
    Table {
        leaders: Column::ALL.into_iter().map(|col| (name(col), scoring::leaders(&scores, col))).collect(),
        ahead: scoring::ahead(&scores),
        scores: scores
            .into_iter()
            .map(|s| ScoreOut {
                busy: s.busy,
                tests: match s.tests { TestOutcome::Pass => "pass", TestOutcome::Fail => "fail", TestOutcome::Timeout => "timeout", TestOutcome::None => "none" },
                danger: s.danger,
                warn: s.warn,
                review: s.review.map(|(must, should)| ReviewOut { must, should }),
                files: s.files,
                lines: s.lines.map(|l| LinesIo { added: l.added, removed: l.removed }),
                seconds: s.seconds,
                seconds_text: scoring::duration(s.seconds),
                tokens: s.tokens,
                cached: s.cached,
            })
            .collect(),
    }
}

/// Lines a file gained and lost against how it was; a missing side is a file that isn't there.
#[tauri::command]
pub fn score_lines(before: Option<String>, after: Option<String>) -> LinesIo {
    let l = scoring::line_count(before.as_deref(), after.as_deref());
    LinesIo { added: l.added, removed: l.removed }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_gets_scores_leaders_and_who_is_ahead() {
        let from = |text: &str| serde_json::from_str::<Vec<CandidateIn>>(text).unwrap();
        let table = score_table(from(
            r#"[
              {"busy": false, "checks": [{"findings": [{"level": "danger", "rule": "secret", "text": "키"}, {"level": "warn", "rule": "tests", "text": "x"}], "tests": {"success": false, "timedOut": false}, "reviewed": false}], "files": 2, "lines": {"added": 9, "removed": 1}, "seconds": 65, "tokens": 900, "cached": 10},
              {"busy": false, "checks": [{"findings": [], "tests": {"success": true, "timedOut": false}, "reviewed": true}], "files": 1, "lines": {"added": 3, "removed": 0}, "seconds": 40, "tokens": null}
            ]"#,
        ));
        let v = serde_json::to_value(&table).unwrap();
        assert_eq!((v["scores"][0]["tests"].as_str(), v["scores"][0]["danger"].as_u64(), v["scores"][0]["secondsText"].as_str()), (Some("fail"), Some(1), Some("1분 5초")));
        assert_eq!((v["scores"][1]["tests"].as_str(), v["scores"][1]["review"]["must"].as_u64(), v["scores"][1]["tokens"].is_null()), (Some("pass"), Some(0), true));
        assert_eq!((v["ahead"].as_u64(), v["leaders"]["tests"][0].as_u64(), v["leaders"]["lines"][0].as_u64(), v["leaders"]["tokens"].as_array().map(Vec::len)), (Some(1), Some(1), Some(1), Some(0)));
        // Fields the page leaves out are nothing, and lines are counted like a diff.
        assert_eq!(serde_json::to_value(score_table(from(r#"[{"busy": true, "files": 0, "lines": null, "seconds": 0, "tokens": null}]"#))).unwrap()["ahead"], serde_json::Value::Null);
        let l = score_lines(Some("a\nb\n".into()), Some("a\nc\nd\n".into()));
        assert_eq!((l.added, l.removed), (2, 1));
    }
}
