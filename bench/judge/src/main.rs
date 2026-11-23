//! The bench's window onto Pado's own verdict code: stdin JSON in, JSON or text out.
//!
//!   pado-bench-judge brief          the worker brief the board gives an item (rules::brief)
//!   pado-bench-judge review-prompt  what the cross reviewer is sent: rules::requirement, the turn's
//!                                   files through check::diff_text, then crossreview::prompt
//!   pado-bench-judge review-findings  a reviewer's answer read as the board reads it (check::review_findings)
//!   pado-bench-judge settle         the board's verdict on a turn (pado_core::supervise::settle)
//!
//! Every verdict comes from the same functions the app and the supervisor call; this program only
//! builds their inputs from a recorded turn. Not built from the code index: `untested` is empty.
use pado_board::{Board, Flow, Item, Reviewer, Status, check, rules, scoring::{Finding, Level}};
use pado_core::supervise;
use serde_json::{Value, json};
use std::io::Read;

fn strs(v: &Value) -> Vec<String> {
    v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default()
}

/// The board item a task stands for: its words as the goal, its range as the files.
fn item(v: &Value) -> Item {
    Item {
        id: "b1".into(),
        title: v["title"].as_str().unwrap_or("bench").into(),
        goal: v["goal"].as_str().unwrap_or("").into(),
        tests: true,
        files: strs(&v["scope"]),
        status: Status::Doing,
        session: "s1".into(),
        ..Default::default()
    }
}

fn level(s: &str) -> Level {
    match s {
        "danger" => Level::Danger,
        "warn" => Level::Warn,
        "info" => Level::Info,
        _ => Level::Ok,
    }
}

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_default();
    let mut s = String::new();
    std::io::stdin().read_to_string(&mut s).unwrap();
    let v: Value = serde_json::from_str(&s).unwrap();
    let it = item(&v);
    let board = Board { items: vec![it.clone()], ..Default::default() };
    let mut flow = Flow::default();
    match mode.as_str() {
        "brief" => {
            let bundle = rules::Bundle { test_command: v["test_command"].as_str(), ..Default::default() };
            print!("{}", rules::brief(&it, &board, &bundle, &flow));
        }
        "review-prompt" => {
            let req = rules::requirement(&it);
            let with = v["with_requirement"].as_bool().unwrap_or(true);
            let files: Vec<check::Changed> = v["files"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|f| check::Changed { path: f["path"].as_str().unwrap_or("").into(), before: f["before"].as_str().map(String::from), after: f["after"].as_str().map(String::from) })
                .collect();
            let diff = check::diff_text(&files, pado_core::crossreview::DIFF_LIMIT);
            print!("{}", pado_core::crossreview::prompt(with.then_some(req.as_str()), &diff));
        }
        "review-findings" => {
            let found = check::review_findings(v["reviewer"].as_str().unwrap_or("codex"), v["answer"].as_str().unwrap_or(""));
            let level = |l: Level| match l { Level::Danger => "danger", Level::Warn => "warn", Level::Info => "info", Level::Ok => "ok" };
            println!("{}", json!(found.iter().map(|f| json!({"level": level(f.level), "text": f.text})).collect::<Vec<_>>()));
        }
        "settle" => {
            let t = &v["tests"];
            let cmd = t["command"].as_str().unwrap_or("").to_string();
            let tests = match t["state"].as_str().unwrap_or("skipped") {
                "pass" => rules::Tests::Pass { command: cmd, seconds: t["seconds"].as_u64().unwrap_or(0) },
                "fail" => rules::Tests::Fail { command: cmd, output: t["output"].as_str().unwrap_or("").into() },
                "timeout" => rules::Tests::Timeout { command: cmd },
                "error" => rules::Tests::Error { message: t["output"].as_str().unwrap_or("").into() },
                _ => rules::Tests::None,
            };
            let found: Option<Vec<Finding>> = v["findings"].as_array().map(|a| {
                a.iter().map(|f| Finding { level: level(f["level"].as_str().unwrap_or("")), rule: f["rule"].as_str().unwrap_or("").into(), text: f["text"].as_str().unwrap_or("").into() }).collect()
            });
            let reviewer = v["review"]["reviewer"].as_str().unwrap_or("codex").to_string();
            let said: Option<Vec<Finding>> = v["review"]["answer"].as_str().map(|a| check::review_findings(&reviewer, a));
            let failed = v["review"]["error"].as_str().map(String::from);
            let review: Option<Result<&[Finding], &str>> = match (&said, &failed) {
                (Some(f), _) => Some(Ok(f.as_slice())),
                (None, Some(e)) => Some(Err(e.as_str())),
                _ => None,
            };
            if review.is_some() {
                flow.cross_review = Some(if reviewer == "codex" { Reviewer::Codex } else { Reviewer::Claude });
            }
            let files = strs(&v["changed"]);
            let turn = supervise::Turn { answer: v["reply"].as_str().unwrap_or(""), tests: &tests, check: found.as_deref(), review, files: &files, untested: &[] };
            let (out, back) = supervise::settle(&it, &board, &flow, &turn, &supervise::Korean, 1);
            let verdict = match (&back, out.status) {
                (Some(_), _) => "bounce",
                (None, Status::Done) => "done",
                (None, Status::Review) => "review",
                (None, Status::Blocked) => "blocked",
                (None, _) => "keep",
            };
            println!("{}", json!({"verdict": verdict, "reason": out.reason, "checked": out.checked, "stopped": out.stopped.map(|s| format!("{s:?}")), "signals": out.signals}));
        }
        _ => {
            eprintln!("usage: pado-bench-judge brief|review-prompt|review-findings|settle < input.json");
            std::process::exit(2);
        }
    }
}
