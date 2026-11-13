//! The comparison scorecard: what Pado already knows about each candidate of a "비교" (its turn
//! checks, tests, cross review, time and tokens), put side by side so picking one isn't a guess.
//! Only counting, no judging by a model.
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    Ok,
    Info,
    Warn,
    Danger,
}

/// One finding of a turn's check, in the form every check shares.
#[derive(Clone, Debug)]
pub struct Finding {
    pub level: Level,
    pub rule: String,
    pub text: String,
}

/// The check of one turn that changed files.
#[derive(Clone, Debug, Default)]
pub struct Check {
    pub findings: Vec<Finding>,
    /// How the project's tests went, when they ran after the turn.
    pub tests: Option<TestRun>,
    /// A cross review of this turn finished.
    pub reviewed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TestRun {
    pub success: bool,
    pub timed_out: bool,
}

/// What a candidate's session holds that the scorecard counts.
#[derive(Clone, Debug, Default)]
pub struct Candidate {
    /// Still working: its numbers aren't final.
    pub busy: bool,
    /// Its turn checks, oldest first.
    pub checks: Vec<Check>,
    /// Files it changed and didn't put back.
    pub files: u32,
    /// Lines added and removed against the originals; None while unknown.
    pub lines: Option<Lines>,
    /// Its turns' time, added up.
    pub seconds: u64,
    /// Input and output tokens it reported (cached input apart); None when the agent doesn't say.
    pub tokens: Option<u64>,
    pub cached: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lines {
    pub added: u32,
    pub removed: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestOutcome {
    Pass,
    Fail,
    Timeout,
    None,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Score {
    pub busy: bool,
    /// How the project's tests went the last time they ran after one of its turns.
    pub tests: TestOutcome,
    /// Danger and warning findings of its turn checks, each counted once.
    pub danger: u32,
    pub warn: u32,
    /// What another vendor's agent found in its diff (must fix, should fix); None when no cross review ran.
    pub review: Option<(u32, u32)>,
    pub files: u32,
    pub lines: Option<Lines>,
    pub seconds: u64,
    pub tokens: Option<u64>,
    pub cached: u64,
}

/// Lines `after` has that `before` hadn't, and the other way round, counted like a diff's + and -
/// but ignoring moves. None is a file that isn't there.
pub fn line_count(before: Option<&str>, after: Option<&str>) -> Lines {
    fn lines(t: Option<&str>) -> Vec<&str> {
        match t {
            None | Some("") => vec![],
            // `lines` drops one trailing line break and the \r of \r\n, as the count should.
            Some(t) => t.lines().collect(),
        }
    }
    let mut left: HashMap<&str, u32> = HashMap::new();
    for l in lines(before) {
        *left.entry(l).or_default() += 1;
    }
    let mut added = 0;
    for l in lines(after) {
        match left.get_mut(l) {
            Some(n) if *n > 0 => *n -= 1,
            _ => added += 1,
        }
    }
    Lines { added, removed: left.values().sum() }
}

pub fn score(c: &Candidate) -> Score {
    let tests = match c.checks.iter().rev().find_map(|k| k.tests) {
        None => TestOutcome::None,
        Some(t) if t.timed_out => TestOutcome::Timeout,
        Some(t) if t.success => TestOutcome::Pass,
        Some(_) => TestOutcome::Fail,
    };
    // The same finding in a later turn is one finding. (rule, text) → (from a cross review, level)
    let mut seen: HashMap<(&str, &str), (bool, Level)> = HashMap::new();
    for f in c.checks.iter().flat_map(|k| &k.findings) {
        if f.rule != "tests" && matches!(f.level, Level::Danger | Level::Warn) {
            seen.insert((&f.rule, &f.text), (f.rule.starts_with("review-"), f.level));
        }
    }
    let count = |review: bool, level: Level| seen.values().filter(|v| **v == (review, level)).count() as u32;
    Score {
        busy: c.busy,
        tests,
        danger: count(false, Level::Danger),
        warn: count(false, Level::Warn),
        review: c.checks.iter().any(|k| k.reviewed).then(|| (count(true, Level::Danger), count(true, Level::Warn))),
        files: c.files,
        lines: c.lines,
        seconds: c.seconds,
        tokens: c.tokens,
        cached: c.cached,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Column {
    Tests,
    Danger,
    Review,
    Lines,
    Seconds,
    Tokens,
}

impl Column {
    pub const ALL: [Column; 6] = [Column::Tests, Column::Danger, Column::Review, Column::Lines, Column::Seconds, Column::Tokens];
}

fn test_rank(t: TestOutcome) -> u64 {
    match t {
        TestOutcome::Pass => 0,
        TestOutcome::None => 1,
        TestOutcome::Timeout | TestOutcome::Fail => 2,
    }
}

/// A candidate's standing in a column, lower is better; None when it has nothing to compare there.
fn rank(s: &Score, col: Column) -> Option<u64> {
    match col {
        Column::Tests => Some(test_rank(s.tests)),
        Column::Danger => Some(s.danger as u64 * 1000 + s.warn as u64),
        Column::Review => s.review.map(|(must, should)| must as u64 * 1000 + should as u64),
        Column::Lines => s.lines.map(|l| (l.added + l.removed) as u64),
        Column::Seconds => (s.seconds > 0).then_some(s.seconds),
        Column::Tokens => s.tokens,
    }
}

/// The candidates that stand best in a column. Empty when the column says nothing: every candidate
/// is level, or fewer than two have a value. A candidate still working, or one that changed
/// nothing, is never best.
pub fn leaders(scores: &[Score], col: Column) -> Vec<usize> {
    let ranks: Vec<Option<u64>> = scores.iter().map(|s| if s.busy || s.files == 0 { None } else { rank(s, col) }).collect();
    let known: Vec<u64> = ranks.iter().flatten().copied().collect();
    let Some(&best) = known.iter().min() else { return vec![] };
    if known.len() < 2 || known.iter().all(|r| *r == best) {
        return vec![];
    }
    ranks.iter().enumerate().filter(|(_, r)| **r == Some(best)).map(|(i, _)| i).collect()
}

/// The one candidate ahead on what the checks can tell (tests, then danger signals, then what the
/// cross review insists on), or None when two are level or anyone is still working. Size, time and
/// tokens don't decide it: a smaller or cheaper change isn't a better one.
pub fn ahead(scores: &[Score]) -> Option<usize> {
    if scores.len() < 2 || scores.iter().any(|s| s.busy) {
        return None;
    }
    let key = |s: &Score| [u64::from(s.files == 0), test_rank(s.tests), s.danger as u64, s.review.map_or(0, |r| r.0) as u64, s.warn as u64];
    let mut order: Vec<(usize, [u64; 5])> = scores.iter().map(key).enumerate().collect();
    order.sort_by_key(|(_, k)| *k);
    let first = &scores[order[0].0];
    // The better of two failures isn't a recommendation.
    (order[0].1 < order[1].1 && !matches!(first.tests, TestOutcome::Fail | TestOutcome::Timeout)).then_some(order[0].0)
}

/// "1분 5초", "42초".
pub fn duration(seconds: u64) -> String {
    if seconds >= 60 { format!("{}분 {}초", seconds / 60, seconds % 60) } else { format!("{seconds}초") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(level: Level, rule: &str, text: &str) -> Finding {
        Finding { level, rule: rule.into(), text: text.into() }
    }
    fn base() -> Score {
        Score { busy: false, tests: TestOutcome::Pass, danger: 0, warn: 0, review: None, files: 1, lines: Some(Lines { added: 10, removed: 2 }), seconds: 60, tokens: Some(1000), cached: 0 }
    }

    #[test]
    fn lines_are_counted_like_a_diff_whatever_the_line_endings() {
        assert_eq!(line_count(Some("a\nb\nc\n"), Some("a\r\nB\r\nc\r\nd\r\n")), Lines { added: 2, removed: 1 });
        assert_eq!(line_count(None, Some("a\nb")), Lines { added: 2, removed: 0 });
        assert_eq!(line_count(Some("a\nb"), None), Lines { added: 0, removed: 2 });
        assert_eq!(line_count(Some("x\nx"), Some("x")), Lines { added: 0, removed: 1 });
        assert_eq!(line_count(Some(""), Some("")), Lines::default());
    }

    #[test]
    fn a_candidates_score_comes_from_its_turn_checks() {
        let secret = finding(Level::Danger, "secret", "비밀값");
        let c = Candidate {
            checks: vec![
                Check { findings: vec![secret.clone(), finding(Level::Danger, "tests", "테스트 실패")], tests: Some(TestRun { success: false, timed_out: false }), reviewed: false },
                // The same finding in a later turn is one finding; the last test run is the one that counts.
                Check {
                    findings: vec![secret, finding(Level::Warn, "ci", "CI"), finding(Level::Danger, "review-codex", "Codex: 필수"), finding(Level::Warn, "review-codex", "Codex: 권장")],
                    tests: Some(TestRun { success: true, timed_out: false }),
                    reviewed: true,
                },
            ],
            files: 2,
            seconds: 65,
            tokens: Some(1000),
            cached: 5000,
            ..Default::default()
        };
        let s = score(&c);
        assert_eq!((s.tests, s.danger, s.warn, s.review, s.files, s.seconds, s.tokens, s.cached), (TestOutcome::Pass, 1, 1, Some((1, 1)), 2, 65, Some(1000), 5000));
        // A check whose tests never ran (no command yet) says nothing about tests.
        assert_eq!(score(&Candidate { checks: vec![Check::default()], ..Default::default() }).tests, TestOutcome::None);
        assert!(score(&Candidate { busy: true, ..Default::default() }).busy);
        assert_eq!(score(&Candidate::default()).tokens, None);
    }

    #[test]
    fn a_column_names_a_best_candidate_only_when_it_tells_them_apart() {
        let scores = [base(), Score { tests: TestOutcome::Fail, danger: 1, seconds: 30, tokens: None, ..base() }, Score { lines: Some(Lines { added: 3, removed: 0 }), ..base() }];
        assert_eq!(leaders(&scores, Column::Tests), [0, 2]);
        assert_eq!(leaders(&scores, Column::Danger), [0, 2]);
        assert_eq!(leaders(&scores, Column::Lines), [2]);
        assert_eq!(leaders(&scores, Column::Seconds), [1]);
        // Level, or with nothing to compare against: no one is marked.
        assert!(leaders(&scores, Column::Tokens).is_empty());
        assert!(leaders(&scores, Column::Review).is_empty());
        // Still working, or having changed nothing, never counts as best.
        assert_eq!(leaders(&[Score { busy: true, seconds: 1, ..base() }, base(), Score { seconds: 90, ..base() }], Column::Seconds), [1]);
        assert_eq!(leaders(&[Score { files: 0, seconds: 1, ..base() }, base(), Score { seconds: 90, ..base() }], Column::Seconds), [1]);
    }

    #[test]
    fn one_candidate_is_ahead_only_on_what_the_checks_can_tell() {
        assert_eq!(ahead(&[base(), Score { tests: TestOutcome::Fail, ..base() }]), Some(0));
        assert_eq!(ahead(&[Score { danger: 1, ..base() }, base()]), Some(1));
        assert_eq!(ahead(&[base(), Score { review: Some((1, 0)), ..base() }]), Some(0));
        // Smaller, faster or cheaper doesn't decide it.
        assert_eq!(ahead(&[base(), Score { lines: Some(Lines { added: 1, removed: 0 }), seconds: 5, tokens: Some(10), ..base() }]), None);
        assert_eq!(ahead(&[base(), Score { busy: true, tests: TestOutcome::Fail, ..base() }]), None);
        // The better of two failures isn't a recommendation; nor is a candidate that changed nothing.
        assert_eq!(ahead(&[Score { tests: TestOutcome::Fail, ..base() }, Score { tests: TestOutcome::Fail, danger: 2, ..base() }]), None);
        assert_eq!(ahead(&[Score { files: 0, ..base() }, Score { warn: 3, ..base() }]), Some(1));
        assert_eq!(ahead(&[base()]), None);
    }

    #[test]
    fn time_reads_in_minutes_past_a_minute() {
        assert_eq!(duration(42), "42초");
        assert_eq!(duration(125), "2분 5초");
    }
}
