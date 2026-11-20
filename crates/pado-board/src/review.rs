//! The review queue and the one-page report (ROADMAP.md, "검토 병목 줄이기"). Agents make work
//! faster than a person can look at it, so the board holds new work back while enough waits, and
//! tells the reviewer where to look first. Nothing here approves anything; a person still does.
use crate::rules::{norm, short, stage_keys};
use crate::scoring::{Finding, Level};
use crate::{Board, Flow, Item, REVIEW_KEEP, Review, Stage, Start, Status};
use std::collections::HashSet;
use serde::{Deserialize, Serialize};

/// The items waiting for the user to look, the one that has waited longest first.
pub fn review_queue(board: &Board) -> Vec<&Item> {
    let mut queue: Vec<&Item> = board.items.iter().filter(|i| i.status == Status::Review).collect();
    // One kept before waiting was recorded: when it last changed stands in.
    queue.sort_by_key(|i| if i.waiting > 0 { i.waiting } else { i.updated });
    queue
}

/// Whether as much waits for the user as the flow lets pile up. Past this nothing new is handed
/// out: more would only be looked at worse.
pub fn queue_full(board: &Board, flow: &Flow) -> bool {
    flow.review_limit > 0 && board.items.iter().filter(|i| i.status == Status::Review).count() >= flow.review_limit as usize
}

/// What a turn's check found that a person should see, as the board keeps it: danger first, then warnings.
pub fn signals_of(findings: &[Finding]) -> Vec<String> {
    // The tests have their own step, and what the reviewer insisted on is already the reason the item waits.
    let said = |f: &Finding| f.rule == "tests" || (f.level == Level::Danger && f.rule.starts_with("review-"));
    let of = |level: Level, word: &'static str| {
        findings.iter().filter(move |f| f.level == level && !said(f)).map(move |f| short(&format!("{word}: {}", f.text.split_whitespace().collect::<Vec<_>>().join(" ")), 200))
    };
    of(Level::Danger, "위험").chain(of(Level::Warn, "주의")).take(10).collect()
}

/// The changed files an item wasn't given: outside the paths it named, or outside the session's
/// folder altogether.
pub fn outside(item: &Item) -> Vec<&str> {
    let allowed: Vec<String> = item.files.iter().map(|p| norm(p)).filter(|p| !p.is_empty()).collect();
    let absolute = |p: &str| p.starts_with('/') || p.as_bytes().get(1) == Some(&b':') && p.as_bytes()[0].is_ascii_alphabetic();
    item.changed
        .iter()
        .filter(|raw| {
            let p = norm(raw);
            absolute(raw) || (!allowed.is_empty() && !allowed.iter().any(|a| *a == p || p.starts_with(&format!("{a}/"))))
        })
        .map(String::as_str)
        .collect()
}

/// Why a line of the report asks for attention.
#[derive(Clone, Copy, Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Look {
    /// Why the item waits or is blocked.
    Why,
    /// A danger or warning the turn's check found.
    Signal,
    /// Files changed outside what the item was given.
    Outside,
    /// Checks the flow has for the item that never ran.
    Unchecked,
    /// It was sent back before it got here.
    Bounced,
    /// It says it is done and changed nothing.
    Untouched,
}

/// Where a line of the report points: a file as the item's changes name it, and a line in it (1
/// when only the file is known).
pub type Anchor = (String, u32);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// Where a person should look, most pressing first.
    pub look: Vec<(Look, String)>,
    /// What was checked and held; nothing here asks for attention.
    pub rest: Vec<String>,
    /// For each line of `look`, by position, the place it is about, if it is about one. Kept
    /// beside `look` so what reads only that still works; a report kept before had none.
    #[serde(default)]
    pub anchors: Vec<Option<Anchor>>,
}

impl Report {
    /// Where line `i` of `look` points, for jumping there.
    pub fn anchor(&self, i: usize) -> Option<&Anchor> {
        self.anchors.get(i).and_then(Option::as_ref)
    }
}

/// The first `file:line` a line of text names (the check writes its findings so), as one of the
/// item's changed files. A bare file name counts when one changed file has it.
fn anchor_in(item: &Item, text: &str) -> Option<Anchor> {
    let file_name = |p: &str| norm(p).rsplit('/').next().unwrap_or("").to_string();
    text.split(|c: char| c.is_whitespace() || matches!(c, ',' | '(' | ')')).find_map(|word| {
        let (file, line) = word.trim_end_matches(['.', ':']).rsplit_once(':')?;
        let line: u32 = line.parse().ok().filter(|n| *n > 0)?;
        if file.is_empty() || !file.contains(['.', '/', '\\']) {
            return None;
        }
        let same = |p: &&String| norm(p) == norm(file) || (!file.contains(['/', '\\']) && file_name(p) == norm(file));
        let found: Vec<&String> = item.changed.iter().filter(same).collect();
        match found.as_slice() {
            [one] => Some(((*one).clone(), line)),
            _ => None,
        }
    })
}

fn some(list: &[&str], n: usize) -> String {
    if list.len() > n { format!("{} 외 {}개", list[..n].join(", "), list.len() - n) } else { list.join(", ") }
}

/// One page about an item's work for whoever reviews it: what to look at first, and under it what
/// was checked. Made only from what the board keeps.
pub fn report(item: &Item, flow: &Flow, commit: bool) -> Report {
    let mut look = vec![];
    if !item.reason.is_empty() {
        look.push((Look::Why, item.reason.clone()));
    }
    look.extend(item.signals.iter().map(|s| (Look::Signal, s.clone())));
    let out = outside(item);
    if !out.is_empty() {
        look.push((Look::Outside, format!("건드리기로 한 범위 밖의 파일 {}개: {}", out.len(), some(&out, 5))));
    }
    // A check the flow has for this item that never ran did not pass. The step it waits at says so itself.
    let checks: Vec<Stage> = stage_keys(item.tests, !item.manual.is_empty(), flow, commit).into_iter().filter(|k| matches!(k, Stage::Tests | Stage::Review | Stage::Danger)).collect();
    let labels = |ran: bool| checks.iter().filter(|k| item.ran.contains(k) == ran && (ran || Some(**k) != item.stopped)).map(|k| k.label()).collect::<Vec<_>>();
    let missed = labels(false);
    if !missed.is_empty() {
        look.push((Look::Unchecked, format!("돌지 않은 검사: {}", missed.join(", "))));
    }
    if item.bounces > 0 {
        look.push((Look::Bounced, format!("{}번 돌려보낸 뒤에 올라왔어요", item.bounces)));
    }
    if item.changed.is_empty() {
        look.push((Look::Untouched, "바뀐 파일이 없어요".into()));
    }
    let anchors = look
        .iter()
        .map(|(kind, text)| match kind {
            Look::Signal | Look::Why => anchor_in(item, text),
            Look::Outside => out.first().map(|f| (f.to_string(), 1)),
            _ => None,
        })
        .collect();
    let passed = labels(true);
    let mut rest = vec![];
    if !item.checked.is_empty() {
        rest.push(item.checked.clone());
    }
    if !passed.is_empty() {
        rest.push(format!("돈 검사: {}", passed.join(", ")));
    }
    if !item.changed.is_empty() {
        rest.push(format!("바뀐 파일 {}개{}", item.changed.len(), if !item.files.is_empty() && out.is_empty() { " (모두 범위 안)" } else { "" }));
    }
    if !item.commit.is_empty() {
        rest.push(format!("커밋 {}", item.commit));
    }
    Report { look, rest, anchors }
}

/// What the report flags about an item, besides why it waits: kept with the user's decision.
pub fn flags_of(item: &Item, flow: &Flow, commit: bool) -> Vec<Look> {
    let mut flags = vec![];
    for (kind, _) in report(item, flow, commit).look {
        if kind != Look::Why && !flags.contains(&kind) {
            flags.push(kind);
        }
    }
    flags
}

/// Adds `one` to `list`, keeping only the newest [`REVIEW_KEEP`].
pub fn keep<T>(list: &mut Vec<T>, one: T) {
    list.push(one);
    if list.len() > REVIEW_KEEP {
        list.drain(..list.len() - REVIEW_KEEP);
    }
}

/// The numbers the review work is judged by (ROADMAP.md, "일주일 써 보기").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tally {
    /// Looks the user took.
    pub reviews: usize,
    /// Seconds an item waited: the middle one, and the longest.
    pub wait_median: u64,
    pub wait_longest: u64,
    pub sent_back: usize,
    /// Looks where the report flagged something, and how many of those were sent back.
    pub flagged: usize,
    pub flagged_sent_back: usize,
    /// Looks where it flagged nothing, and how many of those were sent back all the same.
    pub clean: usize,
    pub clean_sent_back: usize,
    /// Times those items had been sent back to their workers before the user saw them.
    pub bounces: u32,
    /// Times the queue's limit held new work back.
    pub holds: usize,
}

/// What happened since `since`. If the report is any use, flagged items are sent back more often
/// than clean ones.
pub fn tally(reviews: &[Review], holds: &[u64], since: u64) -> Tally {
    let rs: Vec<&Review> = reviews.iter().filter(|r| r.at >= since).collect();
    let mut waits: Vec<u64> = rs.iter().map(|r| r.waited).collect();
    waits.sort_unstable();
    let count = |flagged: bool, back_only: bool| rs.iter().filter(|r| r.flags.is_empty() != flagged && (!back_only || r.sent_back)).count();
    Tally {
        reviews: rs.len(),
        wait_median: if waits.is_empty() { 0 } else { waits[(waits.len() - 1) / 2] },
        wait_longest: waits.last().copied().unwrap_or(0),
        sent_back: rs.iter().filter(|r| r.sent_back).count(),
        flagged: count(true, false),
        flagged_sent_back: count(true, true),
        clean: count(false, false),
        clean_sent_back: count(false, true),
        bounces: rs.iter().map(|r| r.bounces).sum(),
        holds: holds.iter().filter(|t| **t >= since).count(),
    }
}

/// What a worker did before the first file it changed, from its tool calls in order: each a
/// title as a session shows it and the file it was about. A worker that changed nothing is
/// counted to the end; a file counts once however often it was read. `at` and `packet` are the
/// caller's to fill.
pub fn explored(steps: &[(&str, Option<&str>)], files: &[String]) -> Start {
    let allowed: Vec<String> = files.iter().map(|f| norm(f)).filter(|f| !f.is_empty()).collect();
    let inside = |file: &str| allowed.iter().any(|a| *a == file || file.starts_with(&format!("{a}/")));
    let mut seen = HashSet::new();
    let mut out = Start::default();
    for (title, file) in steps {
        match (*title, file) {
            ("파일 쓰기" | "파일 수정" | "파일 삭제" | "파일 이동", _) => break,
            ("파일 읽기", Some(file)) => {
                let file = norm(file);
                if !seen.insert(file.clone()) {
                    continue;
                }
                if inside(&file) { out.own += 1 } else { out.reads += 1 }
            }
            ("파일 찾기" | "내용 검색", _) => out.searches += 1,
            ("명령 실행", _) => out.commands += 1,
            _ => {}
        }
    }
    out
}

/// Per item, to one decimal: reads outside the range, searches and commands, and their sum.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StartTally {
    pub n: usize,
    pub reads: f32,
    pub searches: f32,
    pub commands: f32,
    pub steps: f32,
}

/// How much workers looked around before their first edit since `since`: with a packet, and without.
pub fn start_tally(starts: &[Start], since: u64) -> (StartTally, StartTally) {
    let of = |packet: bool| {
        let list: Vec<&Start> = starts.iter().filter(|s| s.at >= since && s.packet == packet).collect();
        let mean = |pick: &dyn Fn(&Start) -> u32| if list.is_empty() { 0.0 } else { (list.iter().map(|s| pick(s)).sum::<u32>() as f32 / list.len() as f32 * 10.0).round() / 10.0 };
        StartTally { n: list.len(), reads: mean(&|s| s.reads), searches: mean(&|s| s.searches), commands: mean(&|s| s.commands), steps: mean(&|s| s.reads + s.searches + s.commands) }
    };
    (of(true), of(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Reviewer;

    #[test]
    fn what_a_worker_did_before_its_first_edit_is_counted_from_its_tool_calls() {
        let steps = [
            ("파일 읽기", Some("src/ui/panel.ts")),
            ("내용 검색", None),
            ("파일 읽기", Some("src/store.ts")),
            ("파일 읽기", Some("SRC\\store.ts")),
            ("명령 실행", None),
            ("파일 찾기", None),
            ("생각", None),
            ("파일 수정", Some("src/ui/panel.ts")),
            ("파일 읽기", Some("src/other.ts")),
            ("명령 실행", None),
        ];
        let count = |s: Start| (s.reads, s.own, s.searches, s.commands);
        assert_eq!(count(explored(&steps, &s(&["src/ui"]))), (1, 1, 2, 1));
        assert_eq!(count(explored(&steps, &[])), (2, 0, 2, 1));
        assert_eq!(count(explored(&[("명령 실행", None), ("파일 읽기", Some("a.ts"))], &s(&["a.ts"]))), (0, 1, 0, 1));
    }

    #[test]
    fn looking_around_is_averaged_apart_for_work_with_a_packet_and_without() {
        let st = |at, packet, reads, searches, commands| Start { at, packet, reads, own: 1, searches, commands };
        let starts = [st(50, true, 9, 9, 9), st(100, true, 1, 0, 0), st(200, true, 0, 1, 1), st(300, false, 4, 3, 2), st(400, true, 2, 0, 0)];
        let (with, without) = start_tally(&starts, 100);
        assert_eq!(with, StartTally { n: 3, reads: 1.0, searches: 0.3, commands: 0.3, steps: 1.7 });
        assert_eq!(without, StartTally { n: 1, reads: 4.0, searches: 3.0, commands: 2.0, steps: 9.0 });
        assert_eq!(start_tally(&[], 0).0, StartTally::default());
    }

    #[test]
    fn a_look_is_kept_with_what_the_report_flagged_and_only_the_newest_are_kept() {
        let it = Item {
            status: Status::Review,
            reason: "직접 확인해 주세요".into(),
            signals: s(&["위험: 키", "주의: 큼"]),
            files: s(&["src"]),
            changed: s(&["src/a.ts", "x.ts"]),
            ran: vec![Stage::Tests, Stage::Danger],
            ..item("a")
        };
        assert_eq!(flags_of(&it, &Flow::default(), false), [Look::Signal, Look::Outside]);
        let clean = Item { status: Status::Review, reason: "직접 확인해 주세요".into(), changed: s(&["a.ts"]), ran: vec![Stage::Tests, Stage::Danger], ..item("b") };
        assert!(flags_of(&clean, &Flow::default(), false).is_empty());
        let mut list = vec![];
        for n in 0..REVIEW_KEEP + 5 {
            keep(&mut list, n);
        }
        assert_eq!((list.len(), list[0], list[list.len() - 1]), (REVIEW_KEEP, 5, REVIEW_KEEP + 4));
    }

    #[test]
    fn the_tally_counts_the_looks_since_a_time_flagged_apart_from_clean() {
        let r = |at, waited, flags: &[Look], sent_back, bounces| Review { at, waited, bounces, flags: flags.to_vec(), sent_back };
        let reviews = [
            r(50, 9999, &[Look::Signal], true, 0),
            r(100, 600, &[Look::Signal], true, 2),
            r(200, 60, &[], false, 0),
            r(300, 7200, &[Look::Outside, Look::Bounced], false, 1),
            r(400, 120, &[], true, 0),
        ];
        assert_eq!(
            tally(&reviews, &[10, 150, 250], 100),
            Tally { reviews: 4, wait_median: 120, wait_longest: 7200, sent_back: 2, flagged: 2, flagged_sent_back: 1, clean: 2, clean_sent_back: 1, bounces: 3, holds: 2 }
        );
        assert_eq!(tally(&[], &[], 0), Tally::default());
    }

    fn item(id: &str) -> Item {
        Item { id: id.into(), title: format!("일 {id}"), tests: true, ..Default::default() }
    }
    fn s(list: &[&str]) -> Vec<String> {
        list.iter().map(|x| x.to_string()).collect()
    }
    fn finding(level: Level, rule: &str, text: &str) -> Finding {
        Finding { level, rule: rule.into(), text: text.into() }
    }
    fn kinds(item: Item, flow: &Flow) -> Vec<Look> {
        report(&item, flow, false).look.into_iter().map(|(k, _)| k).collect()
    }

    #[test]
    fn the_review_queue_is_longest_wait_first_and_full_at_the_flows_limit() {
        let b = Board {
            items: vec![
                Item { status: Status::Review, waiting: 300, ..item("a") },
                Item { status: Status::Review, waiting: 100, ..item("b") },
                Item { status: Status::Doing, ..item("c") },
                Item { status: Status::Review, updated: 200, ..item("d") },
            ],
            ..Default::default()
        };
        assert_eq!(review_queue(&b).iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["b", "d", "a"]);
        assert!(queue_full(&b, &Flow::default()));
        assert!(!queue_full(&b, &Flow { review_limit: 4, ..Flow::default() }));
        assert!(!queue_full(&b, &Flow { review_limit: 0, ..Flow::default() }));
        assert!(!queue_full(&Board::default(), &Flow::default()));
    }

    #[test]
    fn signals_kept_for_the_reviewer_are_danger_first_without_what_is_said_elsewhere() {
        let got = signals_of(&[
            finding(Level::Warn, "big", "한 파일에서  400줄이\n바뀜"),
            finding(Level::Info, "impact", "3곳에서 불러요"),
            finding(Level::Danger, "tests", "테스트 실패"),
            finding(Level::Danger, "review-codex", "검토자가 꼭 보라고 한 것"),
            finding(Level::Warn, "review-codex", "이름이 헷갈려요"),
            finding(Level::Danger, "secret", "키로 보이는 값"),
        ]);
        assert_eq!(got, ["위험: 키로 보이는 값", "주의: 한 파일에서 400줄이 바뀜", "주의: 이름이 헷갈려요"]);
        let many: Vec<Finding> = (0..30).map(|_| finding(Level::Warn, "x", &"가".repeat(500))).collect();
        let kept = signals_of(&many);
        assert_eq!(kept.len(), 10);
        assert!(kept.iter().all(|t| t.chars().count() <= 200));
    }

    #[test]
    fn lines_of_the_report_point_at_the_file_and_line_they_are_about() {
        let it = Item {
            status: Status::Review,
            reason: "검사에서 위험 신호가 나왔어요".into(),
            signals: s(&["위험: 비밀값처럼 보이는 글이 코드에 들어갔어요: config.ts:2 (API 키), main.ts:9 (GitHub 토큰)", "주의: lib/a.ts:14, 3곳에서 불러요", "주의: 12:30에 멈춤"]),
            files: s(&["src"]),
            changed: s(&["src/config.ts", "src/main.ts", "lib/a.ts", "a/main.ts"]),
            ran: vec![Stage::Tests, Stage::Danger],
            ..item("a")
        };
        let r = report(&it, &Flow::default(), false);
        assert_eq!(r.look.iter().map(|(k, _)| *k).collect::<Vec<_>>(), [Look::Why, Look::Signal, Look::Signal, Look::Signal, Look::Outside]);
        assert_eq!(r.anchors.len(), r.look.len());
        // The first place a line names; a bare name two changed files share points nowhere.
        assert_eq!(r.anchor(1), Some(&("src/config.ts".to_string(), 2)));
        assert_eq!(r.anchor(2), Some(&("lib/a.ts".to_string(), 14)));
        assert_eq!((r.anchor(0), r.anchor(3)), (None, None));
        assert_eq!(r.anchor(4), Some(&("lib/a.ts".to_string(), 1)));
        assert_eq!(r.anchor(99), None);
        let shared = Item { signals: s(&["위험: main.ts:3 (API 키)"]), ..it };
        assert_eq!(report(&shared, &Flow::default(), false).anchor(1), None);
    }

    #[test]
    fn a_report_kept_before_anchors_still_reads() {
        let old: Report = serde_json::from_str(r#"{"look":[["signal","위험: 키"],["outside","범위 밖"]],"rest":["돈 검사: 테스트"]}"#).unwrap();
        assert_eq!((old.look.len(), old.anchors.len(), old.anchor(0)), (2, 0, None));
        let r = Report { look: vec![(Look::Signal, "x".into())], rest: vec![], anchors: vec![Some(("a.ts".into(), 3))] };
        assert_eq!(serde_json::from_str::<Report>(&serde_json::to_string(&r).unwrap()).unwrap(), r);
    }

    #[test]
    fn files_outside_what_an_item_was_given_are_found() {
        let it = Item { files: s(&["src/auth", "docs/login.md"]), changed: s(&["src/auth/a.ts", "SRC\\Auth\\b.ts", "docs/login.md", "src/authz.ts", "package.json"]), ..item("a") };
        assert_eq!(outside(&it), ["src/authz.ts", "package.json"]);
        // No range was named, so nothing inside the folder is outside it; a path out of the folder always is.
        let it = Item { changed: s(&["a.ts", "C:/other/b.ts", "/etc/hosts"]), ..item("a") };
        assert_eq!(outside(&it), ["C:/other/b.ts", "/etc/hosts"]);
    }

    #[test]
    fn the_report_puts_what_to_look_at_first_and_decides_nothing() {
        let d = Flow::default();
        // Clean work: every check the flow has ran, and it stayed in its range.
        let clean = report(
            &Item {
                status: Status::Review,
                stopped: Some(Stage::Manual),
                manual: "화면".into(),
                reason: "직접 확인해 주세요: 화면".into(),
                files: s(&["src"]),
                changed: s(&["src/a.ts"]),
                ran: vec![Stage::Tests, Stage::Danger],
                checked: "테스트 통과 (npm test, 3초)".into(),
                ..item("a")
            },
            &d,
            false,
        );
        assert_eq!(clean.look, [(Look::Why, "직접 확인해 주세요: 화면".to_string())]);
        assert_eq!(clean.rest, ["테스트 통과 (npm test, 3초)", "돈 검사: 테스트, 위험 신호", "바뀐 파일 1개 (모두 범위 안)"]);
        // Everything at once, in the order a person should read it.
        let bad = report(
            &Item {
                status: Status::Review,
                stopped: Some(Stage::Danger),
                reason: "검사에서 위험 신호가 나왔어요".into(),
                signals: s(&["위험: 키로 보이는 값"]),
                files: s(&["src"]),
                changed: s(&["src/a.ts", "package.json"]),
                ran: vec![Stage::Tests, Stage::Danger],
                bounces: 2,
                ..item("a")
            },
            &Flow { cross_review: Some(Reviewer::Codex), ..d.clone() },
            false,
        );
        assert_eq!(bad.look.iter().map(|(k, _)| *k).collect::<Vec<_>>(), [Look::Why, Look::Signal, Look::Outside, Look::Unchecked, Look::Bounced]);
        assert_eq!(bad.look[2].1, "건드리기로 한 범위 밖의 파일 1개: package.json");
        assert_eq!(bad.look[3].1, "돌지 않은 검사: 교차 검토");
        // Waiting at the tests because there is no command: the reason says so, the list doesn't repeat it.
        let waiting = Item { status: Status::Review, stopped: Some(Stage::Tests), reason: "확인한 테스트 명령이 없어요".into(), changed: s(&["a.ts"]), ran: vec![Stage::Danger], ..item("a") };
        assert_eq!(kinds(waiting, &d), [Look::Why]);
        // Closed with nothing changed and nothing run.
        let closed = Item { status: Status::Done, tests: false, ..item("a") };
        assert_eq!(kinds(closed.clone(), &d), [Look::Unchecked, Look::Untouched]);
        assert_eq!(kinds(closed, &Flow { danger_review: false, ..d }), [Look::Untouched]);
    }
}
