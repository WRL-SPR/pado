//! `compare`: the same work sent to several agents at once, each in a git copy of its own, then
//! each one's turn checked as `run` checks it and the candidates set side by side on the app's
//! scorecard (`pado_board::scoring`). Nothing is picked or merged: the owner turned picking by
//! itself (`auto_pick`) off, so the report gives the order and what it rests on, and a person
//! chooses from the copies it leaves.
use crate::report::{self, Report, ReviewRun, ReviewState, Tests, Verdict};
use crate::scope::Scope;
use crate::{Common, Out, allow, changes, cross_review, data_dir, duration, folder, judge, prompt, turn, with_scope};
use clap::Args;
use pado_board::scoring::{self, Column, Score, TestOutcome};
use pado_core::agent::Launch;
use pado_core::{DirHost, testrun};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How many agents one comparison sends the work to.
pub const MOST: usize = 4;
/// How long each cross review may take.
const REVIEW_LIMIT: Duration = Duration::from_secs(300);

/// One candidate as asked for: the agent, and its model when given (`claude:haiku`).
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub agent: String,
    pub model: Option<String>,
}

pub fn spec(text: &str) -> Result<Spec, String> {
    let (agent, model) = match text.trim().split_once(':') {
        Some((agent, model)) => (agent, Some(model.trim())),
        None => (text.trim(), None),
    };
    if !["claude", "codex"].contains(&agent) {
        return Err(format!("claude나 codex만 쓸 수 있어요: {agent}"));
    }
    if model.is_some_and(|m| m.is_empty() || m.starts_with('-')) {
        return Err(format!("모델 이름이 비었거나 잘못됐어요: {text}"));
    }
    Ok(Spec { agent: agent.into(), model: model.map(String::from) })
}

#[derive(Args)]
pub struct CompareArgs {
    /// 원래 폴더 (git 저장소, 커밋이 하나 이상). 후보마다 마지막 커밋에서 만든 작업 복사본에서 일해요
    #[arg(default_value = ".")]
    pub folder: PathBuf,
    /// 맡길 에이전트들: 에이전트[:모델]을 쉼표로 (2~4개, 같은 에이전트 여러 번 가능). 예: claude,codex,claude:haiku
    #[arg(long, value_delimiter = ',', value_parser = spec, required = true)]
    pub agents: Vec<Spec>,
    /// 맡길 일
    #[arg(long, value_name = "글", conflicts_with = "prompt_file", required_unless_present = "prompt_file")]
    pub prompt: Option<String>,
    /// 맡길 일이 적힌 파일 (-는 표준 입력)
    #[arg(long, value_name = "파일")]
    pub prompt_file: Option<PathBuf>,
    /// --review에서 검토자가 읽을 작업 목표와 완료 기준 (파일, -, 또는 글). 없으면 맡긴 일
    #[arg(long, value_name = "파일|글")]
    pub requirement: Option<String>,
    /// 각 후보를 그 후보와 다른 회사 에이전트가 읽기만 하며 교차 검토해요 (검토자 계정의 토큰을 써요)
    #[arg(long)]
    pub review: bool,
    /// 끝난 뒤 작업 복사본을 지워요. 없으면 남겨 두고 경로를 알려 줘요
    #[arg(long)]
    pub cleanup: bool,
    /// 생각 깊이 (Codex: low, medium, high)
    #[arg(long)]
    pub effort: Option<String>,
    /// 권한 요청을 하나도 허용하지 않아요 (읽기 전용 명령도, 테스트 명령도)
    #[arg(long)]
    pub no_auto_allow: bool,
    /// 사용자가 정한 테스트 명령과 같은 권한 요청을 허용하지 않아요
    #[arg(long)]
    pub no_auto_allow_tests: bool,
    /// 후보 하나의 제한 시간 (예: 90s, 30m, 1h)
    #[arg(long, value_parser = duration, default_value = "30m")]
    pub timeout: Duration,
    #[command(flatten)]
    pub common: Common,
}

/// A usage mistake the line's grammar can't catch.
pub fn usage(args: &CompareArgs) -> Result<(), String> {
    if !(2..=MOST).contains(&args.agents.len()) {
        return Err(format!("--agents에는 2~{MOST}개를 적어 주세요 (지금 {}개)", args.agents.len()));
    }
    Ok(())
}

/// A stand-in for a reviewer's CLI, given the vendor it stands for.
pub type Reviewer = dyn Fn(&str) -> std::process::Command + Send + Sync;

/// Stand-ins for the agents and the reviewers (the tests').
pub struct Fakes {
    pub launches: Vec<Launch>,
    pub reviewer: Option<Box<Reviewer>>,
}

/// One candidate's end: its report as `run` makes it, and its copy (path, where it worked).
struct Done {
    spec: Spec,
    report: Report,
    copy: Option<(String, String)>,
    removed: bool,
}

/// The other vendor than `agent`, who may read its work.
fn other(agent: &str) -> &'static str {
    if agent == "claude" { "codex" } else { "claude" }
}

/// A candidate's report as the scorecard counts it. One that didn't get to the end of its turn
/// (an error, its time, a usage limit) counts as having changed nothing, so it is never ahead.
fn score(report: &Report) -> Score {
    let finished = !matches!(report.verdict(), Verdict::Error | Verdict::Timeout | Verdict::Limit);
    let changes = report.changes.as_ref();
    let lines = changes.map(|c| c.texts.iter().fold(scoring::Lines::default(), |sum, t| {
        let l = scoring::line_count(t.before.as_deref(), t.after.as_deref());
        scoring::Lines { added: sum.added + l.added, removed: sum.removed + l.removed }
    }));
    let tests = match &report.tests {
        Tests::Ran(run) => Some(scoring::TestRun { success: run.success, timed_out: run.timed_out }),
        Tests::Failed(_) => Some(scoring::TestRun { success: false, timed_out: false }),
        Tests::Skipped(_) => None,
    };
    let reviewed = matches!(report.review, Some(ReviewRun { state: ReviewState::Done(_), .. }));
    let agent = report.agent.as_ref();
    scoring::score(&scoring::Candidate {
        busy: false,
        checks: vec![scoring::Check { findings: report.findings.clone(), tests, reviewed }],
        files: if finished { changes.map_or(0, |c| c.files.len() as u32) } else { 0 },
        lines,
        seconds: agent.map_or(0, |a| a.seconds),
        tokens: agent.and_then(|a| a.tokens).map(|(input, output, _)| input + output),
        cached: agent.and_then(|a| a.tokens).map_or(0, |t| t.2),
    })
}

fn test_word(t: TestOutcome) -> &'static str {
    match t {
        TestOutcome::Pass => "pass",
        TestOutcome::Fail => "fail",
        TestOutcome::Timeout => "timeout",
        TestOutcome::None => "none",
    }
}

/// The order the scorecard puts candidates in (`scoring::ahead`): changed something, then the
/// tests, danger signals, what the cross review insists on, warnings. Size, time and tokens
/// don't count.
fn key(s: &Score) -> [u64; 5] {
    let tests = match s.tests {
        TestOutcome::Pass => 0,
        TestOutcome::None => 1,
        TestOutcome::Fail | TestOutcome::Timeout => 2,
    };
    [u64::from(s.files == 0), tests, s.danger as u64, s.review.map_or(0, |r| r.0) as u64, s.warn as u64]
}

/// What a candidate's place in the order rests on, in words.
fn why(s: &Score) -> String {
    let tests = match s.tests {
        TestOutcome::Pass => "테스트 통과",
        TestOutcome::Fail => "테스트 실패",
        TestOutcome::Timeout => "테스트 시간 초과",
        TestOutcome::None => "테스트 없음",
    };
    let review = s.review.map(|(must, should)| format!(", 교차 검토 필수 {must}·권장 {should}")).unwrap_or_default();
    let changed = if s.files == 0 { "바꾼 파일 없음(또는 끝나지 못함)".to_string() } else { format!("파일 {}개", s.files) };
    format!("{tests}, 위험 {}·경고 {}{review}, {changed}", s.danger, s.warn)
}

/// The comparison's verdict from its candidates': every one stopped short says how the first
/// did (an error, then a limit, then its time); every one failing its checks is a failure; one
/// candidate ahead that passed is a pass; anything else is for a person to choose.
fn decide(verdicts: &[Verdict], ahead: Option<usize>, leader_reasons: &[&'static str]) -> (Verdict, Vec<&'static str>) {
    let stopped = |v: &Verdict| matches!(v, Verdict::Error | Verdict::Limit | Verdict::Timeout);
    if verdicts.iter().all(stopped) {
        let first = [Verdict::Error, Verdict::Limit, Verdict::Timeout].into_iter().find(|v| verdicts.contains(v)).unwrap_or(Verdict::Error);
        return (first, vec![]);
    }
    if verdicts.iter().filter(|v| !stopped(v)).all(|v| *v == Verdict::Fail) {
        return (Verdict::Fail, vec![]);
    }
    match ahead.map(|i| verdicts[i]) {
        Some(Verdict::Pass) => (Verdict::Pass, vec![]),
        Some(Verdict::NeedsHuman) => (Verdict::NeedsHuman, leader_reasons.to_vec()),
        _ => (Verdict::NeedsHuman, vec![report::NO_LEADER]),
    }
}

/// One candidate's turn, in its copy, judged as `run` judges one.
#[allow(clippy::too_many_arguments)]
fn candidate(n: usize, spec: &Spec, args: &CompareArgs, data: &Path, root: &str, place: &str, tree: &str, task: &str, asked: Option<&str>, launch: Option<Launch>, reviewer: Option<std::process::Command>) -> Result<Report, String> {
    let out = Out { format: args.common.format(), candidate: Some(n) };
    let host = DirHost(data.to_path_buf());
    let mut report = Report::new("run", root.to_string(), args.common.strict);
    let result = (|| -> Result<(), String> {
        let launch = match launch {
            Some(launch) => Launch { cwd: place.to_string(), ..launch },
            None => turn::launch(&spec.agent, place, false, spec.model.as_deref(), args.effort.as_deref())?,
        };
        out.event("start", json!({"agent": spec.agent, "model": spec.model, "folder": root, "place": place, "read_only": false}));
        let test = if args.no_auto_allow || args.no_auto_allow_tests || args.common.no_test { None } else { args.common.test.clone().or_else(|| testrun::info(&host, place).command) };
        let (mut rules, note) = allow::Rules::new(place, !args.no_auto_allow, test.as_deref());
        report.notes.extend(note);
        let outcome = turn::run(data.to_path_buf(), &spec.agent, spec.model.as_deref(), launch, task, args.timeout, &mut rules, &mut |line| out.event("agent-line", json!({"line": line})));
        let finished = outcome.error.is_none() && !outcome.timed_out;
        report.agent = Some(outcome);
        report.changes = Some(changes::since_snapshot(&host, place, tree)?);
        judge(&mut report, &out, &host, place, &args.common, finished);
        if args.review && finished {
            let who = other(&spec.agent);
            if let Err(why) = cross_review(&mut report, &out, place, who, None, asked, REVIEW_LIMIT, reviewer) {
                report.review = Some(ReviewRun { reviewer: who.into(), worker: None, model: None, seconds: 0, state: ReviewState::Failed(why) });
            }
            if let Some(run) = report.review.as_mut() {
                run.worker = Some(spec.agent.clone());
            }
        }
        Ok(())
    })();
    report.error = result.err();
    Ok(report)
}

pub fn compare(args: &CompareArgs, mut fakes: Option<Fakes>) -> Report {
    let out = Out::new(args.common.format());
    let mut report = Report::new("compare", args.folder.to_string_lossy().into(), args.common.strict);
    let mut done: Vec<Done> = vec![];
    let result = (|| -> Result<(), String> {
        usage(args)?;
        let root = folder(&args.folder)?;
        report.folder = root.clone();
        let data = data_dir(args.common.data_dir.as_deref())?;
        let host = DirHost(data.clone());
        let task = prompt(&args.prompt, &args.prompt_file)?;
        let asked = with_scope(Some(crate::requirement(args.requirement.as_deref())?.unwrap_or_else(|| task.clone())), &Scope::new(&args.common.scope)?);
        pado_core::net::load(&data);
        let mut reaching: Vec<&str> = args.agents.iter().map(|s| s.agent.as_str()).filter(|a| pado_core::net::agent_reaches_out(a)).collect();
        reaching.sort();
        reaching.dedup();
        if !reaching.is_empty() {
            report.notes.push(format!("오프라인 모드가 켜져 있지만 {}는 자기 회사 서버에 직접 연결해요. Pado가 막을 수 없어요", reaching.join(", ")));
        }
        if !pado_core::worktree::supported(&root) {
            return Err("compare는 커밋이 하나 이상 있는 git 저장소에서만 쓸 수 있어요".into());
        }
        // The copies and their snapshots one after another: git locks the repository's worktree
        // list while it adds one.
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let mut places = vec![];
        for (n, spec) in args.agents.iter().enumerate() {
            let copy = pado_core::worktree::create(&host, &root, &format!("cli-cmp-{stamp}-{n}"))?;
            let tree = pado_core::checkpoint::take(&host, &copy.cwd)?;
            done.push(Done { spec: spec.clone(), report: Report::new("run", root.clone(), args.common.strict), copy: Some((copy.path.clone(), copy.cwd.clone())), removed: false });
            places.push((copy.cwd, tree));
        }
        out.say(&format!("{}개 에이전트가 각자 작업 복사본에서 일하는 중…", args.agents.len()));
        let mut launches: Vec<Option<Launch>> = match fakes.as_mut() {
            Some(f) => std::mem::take(&mut f.launches).into_iter().map(Some).collect(),
            None => vec![],
        };
        launches.resize_with(args.agents.len(), || None);
        let reviewer = fakes.as_ref().and_then(|f| f.reviewer.as_ref());
        let reports: Vec<Result<Report, String>> = std::thread::scope(|s| {
            let started: Vec<_> = args.agents.iter().zip(places.iter()).zip(launches).enumerate().map(|(n, ((spec, (place, tree)), launch))| {
                let (data, root, task, asked) = (&data, &root, &task, asked.as_deref());
                let program = reviewer.map(|f| f(other(&spec.agent)));
                s.spawn(move || candidate(n, spec, args, data, root, place, tree, task, asked, launch, program))
            }).collect();
            started.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("후보를 판정하다 멈췄어요".into()))).collect()
        });
        for (d, r) in done.iter_mut().zip(reports) {
            d.report = r.unwrap_or_else(|e| Report { error: Some(e), ..Report::new("run", root.clone(), args.common.strict) });
            d.report.place = d.copy.as_ref().map(|c| c.0.clone());
        }
        if args.cleanup {
            for d in done.iter_mut() {
                if let Some((path, cwd)) = &d.copy {
                    match pado_core::worktree::remove_copy(&host, &root, path, Some(cwd)) {
                        Ok(()) => d.removed = true,
                        Err(e) => report.notes.push(format!("작업 복사본을 지우지 못했어요 ({path}): {e}")),
                    }
                }
            }
        }
        Ok(())
    })();
    report.error = result.err();
    conclude(&mut report, &done, args.cleanup);
    report
}

/// The scorecard, the order and the verdict, into the comparison's report.
fn conclude(report: &mut Report, done: &[Done], cleanup: bool) {
    if done.is_empty() {
        return;
    }
    let scores: Vec<Score> = done.iter().map(|d| score(&d.report)).collect();
    let ahead = scoring::ahead(&scores);
    let mut order: Vec<usize> = (0..done.len()).collect();
    order.sort_by_key(|i| key(&scores[*i]));
    let verdicts: Vec<Verdict> = done.iter().map(|d| d.report.verdict()).collect();
    let leader_reasons = ahead.map(|i| done[i].report.reasons()).unwrap_or_default();
    let (verdict, reasons) = decide(&verdicts, ahead, &leader_reasons);
    if report.error.is_none() {
        report.decided = Some(verdict);
        report.more_reasons = reasons;
    }
    let name = |i: usize| match &done[i].spec.model {
        Some(model) => format!("[{}] {} ({model})", i + 1, done[i].spec.agent),
        None => format!("[{}] {}", i + 1, done[i].spec.agent),
    };
    let candidates: Vec<Value> = done.iter().enumerate().map(|(i, d)| {
        let s = &scores[i];
        let mut one = d.report.to_json();
        one["candidate"] = json!(i);
        one["spec"] = json!({"agent": d.spec.agent, "model": d.spec.model});
        one["place_removed"] = json!(d.removed);
        one["score"] = json!({
            "tests": test_word(s.tests), "danger": s.danger, "warn": s.warn,
            "review": s.review.map(|(must, should)| json!({"must": must, "should": should})),
            "files": s.files, "lines": s.lines.map(|l| json!({"added": l.added, "removed": l.removed})),
            "seconds": s.seconds, "tokens": s.tokens, "cached": s.cached,
        });
        one
    }).collect();
    let ranking: Vec<Value> = order.iter().enumerate().map(|(rank, &i)| json!({"rank": rank + 1, "candidate": i, "why": why(&scores[i])})).collect();
    let column = |c: Column| match c {
        Column::Tests => "tests",
        Column::Danger => "danger",
        Column::Review => "review",
        Column::Lines => "lines",
        Column::Seconds => "seconds",
        Column::Tokens => "tokens",
    };
    let leaders: serde_json::Map<String, Value> = Column::ALL.iter().map(|c| (column(*c).to_string(), json!(scoring::leaders(&scores, *c)))).collect();
    report.extra = vec![("candidates", json!(candidates)), ("ahead", json!(ahead)), ("ranking", json!(ranking)), ("leaders", Value::Object(leaders)), ("picked", Value::Null)];

    // For a person: one line a candidate, in order, then who is ahead.
    report.lines.push("후보 (앞선 순서):".into());
    for (rank, &i) in order.iter().enumerate() {
        let d = &done[i];
        let v = verdicts[i];
        let more = match (&d.report.error, &d.report.agent) {
            (Some(e), _) => format!(" — 오류: {e}"),
            (None, Some(a)) if a.error.is_some() || a.timed_out => format!(" — {}", a.error.clone().unwrap_or_else(|| "제한 시간이 지나 멈췄어요".into())),
            _ => String::new(),
        };
        let time = scoring::duration(scores[i].seconds);
        let tokens = scores[i].tokens.map(|t| format!(", 토큰 {t}")).unwrap_or_default();
        report.lines.push(format!("  {}. {}: {}, {time}{tokens} → {} ({}){more}", rank + 1, name(i), why(&scores[i]), v.words(), v.code()));
        for f in d.report.findings.iter().filter(|f| matches!(f.level, pado_board::scoring::Level::Danger | pado_board::scoring::Level::Warn)).take(3) {
            report.lines.push(format!("       - {}", f.text.chars().take(160).collect::<String>()));
        }
    }
    report.lines.push(match ahead {
        Some(i) => format!("앞선 후보: {} — 자동으로 고르거나 머지하지 않았어요. 작업 복사본에서 확인하고 골라 주세요", name(i)),
        None => "앞선 후보가 하나로 정해지지 않았어요. 점수표를 보고 골라 주세요".into(),
    });
    let kept: Vec<String> = done.iter().enumerate().filter(|(_, d)| !d.removed).filter_map(|(i, d)| d.copy.as_ref().map(|c| format!("{} {}", name(i), c.0))).collect();
    report.footer = Some(if kept.is_empty() {
        if cleanup { "작업 복사본은 지웠어요".into() } else { "남은 작업 복사본이 없어요".into() }
    } else {
        format!("작업 복사본을 남겨 뒀어요(--cleanup으로 지울 수 있어요): {}", kept.join(" · "))
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates_are_read_from_the_line() {
        assert_eq!(spec("claude"), Ok(Spec { agent: "claude".into(), model: None }));
        assert_eq!(spec("claude:haiku"), Ok(Spec { agent: "claude".into(), model: Some("haiku".into()) }));
        assert!(spec("gemini").is_err() && spec("codex:").is_err() && spec("codex:--yolo").is_err());
    }

    #[test]
    fn the_verdict_comes_from_the_one_ahead_and_no_one_is_picked() {
        use Verdict::*;
        assert_eq!(decide(&[Pass, Fail], Some(0), &[]), (Pass, vec![]));
        assert_eq!(decide(&[Pass, Pass], None, &[]), (NeedsHuman, vec![report::NO_LEADER]));
        assert_eq!(decide(&[NeedsHuman, Fail], Some(0), &[report::DENIED]), (NeedsHuman, vec![report::DENIED]));
        assert_eq!(decide(&[Fail, Fail], None, &[]), (Fail, vec![]));
        assert_eq!(decide(&[Fail, Timeout], None, &[]), (Fail, vec![]));
        assert_eq!(decide(&[Timeout, Limit], None, &[]), (Limit, vec![]));
        assert_eq!(decide(&[Timeout, Error], None, &[]), (Error, vec![]));
        // A leader whose own checks failed is no recommendation.
        assert_eq!(decide(&[Fail, NeedsHuman], Some(0), &[]), (NeedsHuman, vec![report::NO_LEADER]));
    }

    /// A stand-in for Claude Code that writes `content` into `file` where it works and ends its
    /// turn, asking for nothing.
    fn writes(file: &str, content: &str) -> Launch {
        let say = r#"{"type":"assistant","session_id":"s-1","message":{"content":[{"type":"text","text":"done"}]}}"#;
        let result = r#"{"type":"result","is_error":false,"usage":{"input_tokens":10,"output_tokens":5}}"#;
        if cfg!(windows) {
            let script = format!("$p = [Console]::In.ReadLine(); Set-Content -Path {file} -Value '{content}'; '{say}'; '{result}'; $null = [Console]::In.ReadLine()");
            Launch { program: "powershell.exe".into(), args: ["-NoProfile", "-NonInteractive", "-Command", &script].map(String::from).to_vec(), env: vec![], first_env: vec![], cwd: ".".into(), mcp: None }
        } else {
            let script = format!("read p; printf '%s\\n' '{content}' > {file}; echo '{say}'; echo '{result}'; read rest");
            Launch { program: "sh".into(), args: vec!["-c".into(), script], env: vec![], first_env: vec![], cwd: ".".into(), mcp: None }
        }
    }

    fn args(dir: &Path, data: &Path, more: &[&str]) -> CompareArgs {
        let mut line = vec!["pado-cli", "compare", dir.to_str().unwrap(), "--agents", "claude,claude:haiku", "--prompt", "add a", "--no-test", "--no-impact", "--data-dir", data.to_str().unwrap(), "--format", "json"];
        line.extend(more);
        use clap::Parser;
        match crate::Cli::try_parse_from(line).unwrap().command {
            crate::Command::Compare(args) => args,
            _ => unreachable!(),
        }
    }

    #[test]
    fn each_candidate_works_in_a_copy_and_the_one_ahead_is_named_not_picked() {
        let dir = crate::changes::tests::repo("compare");
        let data = dir.with_extension("data");
        let secret = format!("const k = \"AKIA{}\";", "ABCDEFGHIJ123456");
        let fakes = Fakes { launches: vec![writes("ok.ts", "export const a = 1;"), writes("bad.ts", &secret)], reviewer: None };
        let report = compare(&args(&dir, &data, &[]), Some(fakes)).to_json();
        assert_eq!(report["error"], Value::Null, "{report}");
        assert_eq!((report["command"].as_str(), report["verdict"].as_str(), report["exit"].as_u64()), (Some("compare"), Some("pass"), Some(0)), "{report}");
        assert_eq!((report["ahead"].as_u64(), report["picked"].clone(), report["ranking"][0]["candidate"].as_u64()), (Some(0), Value::Null, Some(0)));
        let c = &report["candidates"];
        assert_eq!((c[0]["verdict"].as_str(), c[1]["verdict"].as_str(), c[1]["score"]["danger"].as_u64()), (Some("pass"), Some("fail"), Some(1)), "{report}");
        assert_eq!((c[0]["spec"]["model"].clone(), c[1]["spec"]["model"].as_str(), c[0]["command"].as_str()), (Value::Null, Some("haiku"), Some("run")));
        // Each worked in a copy of its own, left for a person to look at; the folder is as it was.
        let places: Vec<PathBuf> = (0..2).map(|i| PathBuf::from(c[i]["place"].as_str().unwrap())).collect();
        assert!(places[0] != places[1] && places[0].join("ok.ts").is_file() && places[1].join("bad.ts").is_file(), "{report}");
        assert!(!dir.join("ok.ts").exists() && !dir.join("bad.ts").exists());
        assert_eq!(c[0]["place_removed"], false);

        // Level candidates: nobody is ahead, a person chooses; --cleanup takes the copies away.
        let fakes = Fakes { launches: vec![writes("ok.ts", "export const a = 1;"), writes("ok.ts", "export const a = 2;")], reviewer: None };
        let compared = compare(&args(&dir, &data, &["--cleanup"]), Some(fakes));
        let report = compared.to_json();
        assert_eq!((report["exit"].as_u64(), report["reasons"].clone(), report["ahead"].clone()), (Some(3), json!(["no-leader"]), Value::Null), "{report}");
        let c = &report["candidates"];
        assert!((0..2).all(|i| c[i]["place_removed"] == true && !Path::new(c[i]["place"].as_str().unwrap()).exists()), "{report}");
        assert!(compared.to_text().ends_with("작업 복사본은 지웠어요\n"));
        // Too few agents is a usage mistake.
        assert!(usage(&CompareArgs { agents: vec![spec("claude").unwrap()], ..args(&dir, &data, &[]) }).is_err());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn with_review_each_is_read_by_the_other_company() {
        let dir = crate::changes::tests::repo("compare-review");
        let data = dir.with_extension("data");
        let asked = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let seen = asked.clone();
        // The reviewer stand-in, told which vendor it stands for. The reviewer CLI's own arguments
        // come after its script: PowerShell reads them as a comment, sh as its $1 and on.
        let reviewer = move |who: &str| {
            seen.lock().unwrap().push(who.to_string());
            if cfg!(windows) {
                let mut cmd = std::process::Command::new("powershell.exe");
                cmd.args(["-NoProfile", "-NonInteractive", "-Command", "$null = [Console]::In.ReadToEnd(); '{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"[\\uc5c6\\uc74c]\"}}' #"]);
                cmd
            } else {
                let mut cmd = std::process::Command::new("sh");
                cmd.args(["-c", "cat > /dev/null; printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"[\\uc5c6\\uc74c]\"}}'", "sh"]);
                cmd
            }
        };
        let fakes = Fakes { launches: vec![writes("a.ts", "export const a = 1;"), writes("b.ts", "export const b = 1;")], reviewer: Some(Box::new(reviewer)) };
        let report = compare(&args(&dir, &data, &["--review", "--cleanup"]), Some(fakes)).to_json();
        assert_eq!(report["error"], Value::Null, "{report}");
        // Both are Claude's: Codex reads both, and says it found nothing.
        assert_eq!(*asked.lock().unwrap(), ["codex", "codex"]);
        let c = &report["candidates"];
        assert_eq!((c[0]["review"]["reviewer"].as_str(), c[0]["review"]["worker"].as_str(), c[0]["review"]["state"].as_str()), (Some("codex"), Some("claude"), Some("done")), "{report}");
        assert_eq!(c[1]["score"]["review"], json!({"must": 0, "should": 0}));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&data);
    }
}
