//! `pado-cli`: Pado's checks without a window, for CI and for other tools to call. The same rules
//! the app judges a turn by (pado-board's risk signals, the code index's reach, the project's
//! confirmed tests), on a folder's changes (`check`), on one agent turn it runs (`run`), or with
//! another vendor's agent reading the changes too (`review`), or on the same work sent to several
//! agents and set side by side (`compare`), ending in a report and an exit code that says how it
//! went. `--scope` holds a change to the files it was meant to touch.
//!
//! A console program of its own, apart from the app's window: it links no UI toolkit and prints
//! where it was started.
mod allow;
mod changes;
mod compare;
mod report;
mod scope;
mod turn;

use clap::{Args, Parser, Subcommand, ValueEnum};
use pado_board::scoring::{Finding, Level};
use pado_core::{DirHost, Host, testrun};
use report::{Report, ReviewRun, ReviewState, Tests};
use scope::Scope;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

const EXIT_CODES: &str = "종료 코드:
  0  통과
  1  실행 오류 (프로그램을 찾지 못함, git 저장소가 아님 등)
  2  사용법 오류
  3  사람이 봐야 함 (권한 요청 거절, 교차 검토의 [필수] 지적, 검토자 무응답, --scope 밖 변경,
     compare에서 앞선 후보가 하나로 정해지지 않음)
     보고서의 reasons에 어느 이유인지 적혀요
  4  검사 실패 (테스트 실패, 위험 신호, --strict에서는 경고도)
  5  에이전트 시간 초과
  6  에이전트 사용량 한도

설정과 확인한 테스트 명령은 앱과 같은 데이터 폴더에서 읽어요(%LOCALAPPDATA%\\dev.pado.app).
--data-dir 또는 PADO_DATA_DIR로 바꿀 수 있어요.";

#[derive(Parser)]
#[command(name = "pado-cli", version, about = "Pado의 판정 엔진: 에이전트가 한 일을 앱과 같은 규칙으로 검사해요", after_help = EXIT_CODES)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// AI 없이 폴더의 변경을 검사해요: 위험 신호, 영향 범위, 테스트
    #[command(after_help = "예:\n  pado-cli check                         커밋하지 않은 변경 (HEAD와 비교)\n  pado-cli check --diff origin/main...HEAD --json   풀 리퀘스트의 변경\n  pado-cli check --test \"cargo test\" --strict")]
    Check(CheckArgs),
    /// 에이전트에게 한 차례 일을 맡기고, 끝나면 check와 같은 검사를 해요
    #[command(after_help = "주의: --copy 없이 부르면 에이전트가 지정한 폴더의 파일을 직접 고쳐요.\n      원래 폴더를 그대로 두려면 --copy(git 작업 복사본) 또는 --read-only를 쓰세요.\n화면이 없으니 에이전트의 권한 요청(Claude의 셸 명령 등)은 확실히 읽기 전용인 것(ls, cat, git status 등)과
사용자가 정한 테스트 명령(--test 또는 앱에서 확인한 명령)만 허용하고, 나머지는 거절해요.
허용한 것도 거절한 것도 등급과 이유를 보고서에 남겨요.\n\n예:\n  pado-cli run . --agent claude --prompt \"README의 오타를 고쳐 줘\"\n  pado-cli run . --agent codex --prompt-file task.md --copy --format ndjson")]
    Run(RunArgs),
    /// 이미 있는 변경을 check와 같이 검사하고, 다른 회사 에이전트가 읽기만 하며 교차 검토해요
    #[command(after_help = "교차 검토는 검토자 에이전트의 계정(토큰)을 써요. 테스트가 실패하면 검토하지 않아요(앱과 같아요).\n검토자는 변경을 만든 에이전트(--worker)와 다른 회사여야 해요. --reviewer를 빼면 --worker의 다른 회사를 골라요.\n[필수] 지적은 사람이 봐야 함(종료 코드 3), [권장]은 경고예요.\n\n예:\n  pado-cli review --diff origin/main...HEAD --worker claude --requirement task.md --json\n  pado-cli review --reviewer claude --model haiku --requirement \"빈 리스트면 ValueError\" --scope src/stats.py")]
    Review(ReviewArgs),
    /// 같은 일을 여러 에이전트에게 맡기고(각자 작업 복사본에서 동시에), 점수표로 비교해요. 고르거나 머지하지는 않아요
    #[command(after_help = "후보마다 마지막 커밋에서 만든 git 작업 복사본(run --copy와 같은 곳)에서 일하고, 끝나면 run과 같은 검사를 해요.
순서는 앱의 비교 점수표와 같아요: 바꾼 것이 있음, 테스트, 위험 신호, 교차 검토의 [필수], 경고 순. 크기·시간·토큰은 순서를 정하지 않아요.
자동 선택은 꺼져 있어요: 앞선 후보가 있어도 고르거나 머지하지 않고, 순위와 근거만 보고서에 적어요.
종료 코드: 앞선 후보 하나가 통과면 0, 모든 후보가 검사 실패면 4, 모두 실행 문제면 1/6/5, 그 밖에는 사람이 고름(3).
작업 복사본은 남겨 두고 마지막 줄에 경로를 알려 줘요. --cleanup이면 지워요.

예:
  pado-cli compare . --agents claude,codex --prompt-file task.md --test \"cargo test\" --json
  pado-cli compare . --agents claude:haiku,claude:sonnet --prompt \"README 오타 고치기\" --scope README.md --cleanup")]
    Compare(compare::CompareArgs),
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
    /// 사람이 읽는 요약
    Text,
    /// 끝에 보고서 JSON 하나
    Json,
    /// 한 줄에 이벤트 하나, 마지막 줄이 보고서
    Ndjson,
}

#[derive(Args)]
struct Common {
    /// 결과 형식
    #[arg(long, value_enum, default_value_t = Format::Text)]
    format: Format,
    /// --format json과 같아요
    #[arg(long)]
    json: bool,
    /// 경고만 있어도 실패로 봐요 (종료 코드 4)
    #[arg(long)]
    strict: bool,
    /// 이번에 돌릴 테스트 명령. 저장하지 않아요. 없으면 앱에서 확인한 이 프로젝트의 명령을 써요
    #[arg(long, value_name = "명령")]
    test: Option<String>,
    /// 테스트를 돌리지 않아요
    #[arg(long, conflicts_with = "test")]
    no_test: bool,
    /// 코드 색인으로 영향 범위(바뀐 선언을 가져다 쓰는 다른 파일)를 보지 않아요. 큰 저장소에서 빨라요
    #[arg(long)]
    no_impact: bool,
    /// 바꿔도 되는 파일·폴더 (여러 번 또는 쉼표로). 글롭 *, **, ? 를 써요. 글롭이 없으면 그 파일이나 그 폴더 아래 전체예요. 밖의 파일을 바꾸면 사람이 봐야 함(3)
    #[arg(long, value_name = "경로", value_delimiter = ',', value_parser = scope_entry)]
    scope: Vec<String>,
    /// Pado 데이터 폴더 (기본: 앱과 같은 폴더)
    #[arg(long, env = "PADO_DATA_DIR", value_name = "폴더")]
    data_dir: Option<PathBuf>,
}

impl Common {
    fn format(&self) -> Format {
        if self.json { Format::Json } else { self.format }
    }
}

#[derive(Args)]
struct CheckArgs {
    /// 검사할 폴더 (git 저장소 안)
    #[arg(default_value = ".")]
    folder: PathBuf,
    /// 검사할 변경: A..B, A...B(풀 리퀘스트처럼 갈라진 곳부터), 또는 리비전 하나(작업 트리와 비교). 없으면 HEAD와 비교
    #[arg(long, value_name = "범위")]
    diff: Option<String>,
    #[command(flatten)]
    common: Common,
}

#[derive(Args)]
struct RunArgs {
    /// 에이전트가 일할 폴더. --copy가 없으면 이 폴더의 파일을 직접 고쳐요
    #[arg(default_value = ".")]
    folder: PathBuf,
    /// 맡길 에이전트
    #[arg(long, value_parser = ["claude", "codex"])]
    agent: String,
    /// 맡길 일
    #[arg(long, value_name = "글", conflicts_with = "prompt_file", required_unless_present = "prompt_file")]
    prompt: Option<String>,
    /// 맡길 일이 적힌 파일 (-는 표준 입력)
    #[arg(long, value_name = "파일")]
    prompt_file: Option<PathBuf>,
    /// 모델 (Claude: opus, sonnet, haiku)
    #[arg(long)]
    model: Option<String>,
    /// 생각 깊이 (Codex: low, medium, high)
    #[arg(long)]
    effort: Option<String>,
    /// 원래 폴더 대신 git 작업 복사본(앱과 같은 곳)에서 일해요. 복사본은 남겨 두고 보고서에 경로를 적어요
    #[arg(long)]
    copy: bool,
    /// 파일을 바꾸지 못하게 해요 (Claude plan 모드, Codex read-only)
    #[arg(long)]
    read_only: bool,
    /// 권한 요청을 하나도 허용하지 않아요 (읽기 전용 명령도, 테스트 명령도)
    #[arg(long)]
    no_auto_allow: bool,
    /// 사용자가 정한 테스트 명령과 같은 권한 요청을 허용하지 않아요
    #[arg(long)]
    no_auto_allow_tests: bool,
    /// 에이전트의 제한 시간 (예: 90s, 30m, 1h)
    #[arg(long, value_parser = duration, default_value = "30m")]
    timeout: Duration,
    #[command(flatten)]
    common: Common,
}

#[derive(Args)]
struct ReviewArgs {
    /// 검토할 폴더 (git 저장소 안)
    #[arg(default_value = ".")]
    folder: PathBuf,
    /// 검토할 변경: check의 --diff와 같아요. 없으면 커밋하지 않은 변경
    #[arg(long, value_name = "범위")]
    diff: Option<String>,
    /// 작업 목표와 완료 기준: 파일 경로(그 내용), -(표준 입력), 또는 글. 앞 4000자만 보내요. 없으면 검토자에게 받지 못했다고 알려요
    #[arg(long, value_name = "파일|글")]
    requirement: Option<String>,
    /// 검토할 에이전트. 빼면 --worker와 다른 회사
    #[arg(long, value_parser = ["claude", "codex"])]
    reviewer: Option<String>,
    /// 변경을 만든 에이전트. 검토자는 이와 다른 회사여야 해요
    #[arg(long, value_parser = ["claude", "codex"])]
    worker: Option<String>,
    /// 검토자의 모델 (예: Claude haiku, sonnet)
    #[arg(long)]
    model: Option<String>,
    /// 검토의 제한 시간 (예: 90s, 5m)
    #[arg(long, value_parser = duration, default_value = "5m")]
    timeout: Duration,
    #[command(flatten)]
    common: Common,
}

fn scope_entry(text: &str) -> Result<String, String> {
    Scope::new(&[text.to_string()])?;
    Ok(text.trim().to_string())
}

fn duration(text: &str) -> Result<Duration, String> {
    let text = text.trim();
    let (number, unit) = text.split_at(text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len()));
    let n: u64 = number.parse().map_err(|_| "숫자와 단위로 적어 주세요 (예: 90s, 30m, 1h)".to_string())?;
    let seconds = match unit {
        "" | "s" => n,
        "m" => n * 60,
        "h" => n * 3600,
        _ => return Err("단위는 s, m, h 중 하나예요".into()),
    };
    if seconds == 0 {
        return Err("0보다 길어야 해요".into());
    }
    Ok(Duration::from_secs(seconds))
}

/// Pado's data folder: the one given, else the app's own.
fn data_dir(given: Option<&Path>) -> Result<PathBuf, String> {
    let dir = match given {
        Some(dir) => dir.to_path_buf(),
        None if cfg!(windows) => PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA가 없어요. --data-dir로 데이터 폴더를 정해 주세요")?).join("dev.pado.app"),
        None => {
            let share = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")));
            share.ok_or("HOME이 없어요. --data-dir로 데이터 폴더를 정해 주세요")?.join("dev.pado.app")
        }
    };
    std::path::absolute(&dir).map_err(|e| format!("데이터 폴더를 읽지 못했어요: {e}"))
}

/// A folder given on the command line, as an absolute path that is there.
fn folder(path: &Path) -> Result<String, String> {
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    if !path.is_dir() {
        return Err(format!("폴더가 없어요: {}", path.display()));
    }
    Ok(path.to_string_lossy().into_owned())
}

/// Where the report and the events are written, in the form asked for.
#[derive(Clone, Copy)]
struct Out {
    format: Format,
    /// The candidate of a comparison these events are about.
    candidate: Option<usize>,
}

impl Out {
    fn new(format: Format) -> Out {
        Out { format, candidate: None }
    }
    fn event(&self, event: &str, mut payload: Value) {
        if self.format == Format::Ndjson {
            payload["event"] = json!(event);
            if let Some(n) = self.candidate {
                payload["candidate"] = json!(n);
            }
            let _ = writeln!(std::io::stdout(), "{payload}");
        }
    }
    fn finding(&self, f: &Finding) {
        self.event("finding", json!({"level": match f.level { Level::Danger => "danger", Level::Warn => "warn", Level::Info => "info", Level::Ok => "ok" }, "rule": f.rule, "text": f.text}));
    }
    /// Progress a person watching wants, kept off stdout so the report stays clean.
    fn say(&self, text: &str) {
        if self.format == Format::Text {
            eprintln!("{text}");
        }
    }
    fn report(&self, report: &Report) -> ExitCode {
        let mut stdout = std::io::stdout();
        let _ = match self.format {
            Format::Text => write!(stdout, "{}", report.to_text()),
            Format::Json => writeln!(stdout, "{}", serde_json::to_string_pretty(&report.to_json()).unwrap_or_default()),
            Format::Ndjson => writeln!(stdout, "{}", json!({"event": "report", "report": report.to_json()})),
        };
        ExitCode::from(report.verdict().code())
    }
}

/// The checks both commands make on what changed: risk signals, the code index's reach, tests.
fn judge(report: &mut Report, out: &Out, host: &dyn Host, place: &str, common: &Common, tests_too: bool) {
    let Some(changes) = &report.changes else { return };
    report.findings = pado_board::check::risk_signals(&changes.texts);
    report.scope = Scope::new(&common.scope).unwrap_or_default();
    report.outside = report.scope.outside(changes.files.iter().map(|f| f.path.as_str())).into_iter().map(String::from).collect();
    if !report.outside.is_empty() {
        let shown = if report.outside.len() > 5 { format!("{} 외 {}개", report.outside[..5].join(", "), report.outside.len() - 5) } else { report.outside.join(", ") };
        report.findings.push(Finding { level: Level::Warn, rule: report::OUT_OF_SCOPE.into(), text: format!("건드리기로 한 범위 밖의 파일을 바꿨어요: {shown}") });
    }
    if !common.no_impact && changes.texts.iter().any(|c| c.before.is_some()) {
        let index = pado_index::Index::build(Path::new(place));
        let texts: Vec<(String, Option<String>, Option<String>)> = changes.texts.iter().map(|c| (c.path.clone(), c.before.clone(), c.after.clone())).collect();
        report.findings.extend(pado_index::board::impact(&index, &texts).map(|text| Finding { level: Level::Warn, rule: "impact".into(), text }));
    }
    if changes.files.len() > changes::READ_FILES {
        report.notes.push(format!("바뀐 파일이 많아 처음 {}개만 읽었어요", changes::READ_FILES));
    }
    for f in &report.findings {
        out.finding(f);
    }
    report.tests = if !tests_too {
        Tests::Skipped("에이전트가 제대로 끝나지 않았어요".into())
    } else if common.no_test {
        Tests::Skipped("--no-test".into())
    } else {
        out.say("테스트를 돌리는 중…");
        let run = match &common.test {
            Some(command) => testrun::run_typed(command, place),
            None => testrun::run(host, place),
        };
        match run {
            Ok(run) => Tests::Ran(run),
            Err(error) if error.contains("확인한 테스트 명령이 없어요") => Tests::Skipped("확인한 테스트 명령이 없어요. --test \"명령\"으로 정하거나 앱에서 확인해 주세요".into()),
            Err(error) => Tests::Failed(error),
        }
    };
    if let Tests::Ran(run) = &report.tests {
        out.event("tests", json!({"command": run.command, "success": run.success, "code": run.code, "seconds": run.seconds, "timed_out": run.timed_out}));
    }
}

fn check(args: &CheckArgs) -> Report {
    let out = Out::new(args.common.format());
    let mut report = Report::new("check", args.folder.to_string_lossy().into(), args.common.strict);
    let result = (|| -> Result<(), String> {
        let place = folder(&args.folder)?;
        report.folder = place.clone();
        let host = DirHost(data_dir(args.common.data_dir.as_deref())?);
        report.changes = Some(changes::from_git(&place, args.diff.as_deref())?);
        judge(&mut report, &out, &host, &place, &args.common, true);
        Ok(())
    })();
    report.error = result.err();
    report
}

/// The prompt, from the line or the file (or stdin) it was given in.
fn prompt(given: &Option<String>, file: &Option<PathBuf>) -> Result<String, String> {
    let text = match (given, file) {
        (Some(text), _) => text.clone(),
        (None, Some(file)) if file == Path::new("-") => {
            let mut text = String::new();
            std::io::stdin().read_to_string(&mut text).map_err(|e| format!("표준 입력을 읽지 못했어요: {e}"))?;
            text
        }
        (None, Some(file)) => std::fs::read_to_string(file).map_err(|e| format!("{}을(를) 읽지 못했어요: {e}", file.display()))?,
        (None, None) => String::new(),
    };
    if text.trim().is_empty() {
        return Err("맡길 일이 비어 있어요".into());
    }
    Ok(text)
}

fn run(args: &RunArgs, launch: Option<pado_core::agent::Launch>) -> Report {
    let out = Out::new(args.common.format());
    let mut report = Report::new("run", args.folder.to_string_lossy().into(), args.common.strict);
    let result = (|| -> Result<(), String> {
        let root = folder(&args.folder)?;
        report.folder = root.clone();
        let data = data_dir(args.common.data_dir.as_deref())?;
        let host = DirHost(data.clone());
        let prompt = prompt(&args.prompt, &args.prompt_file)?;
        pado_core::net::load(&data);
        if pado_core::net::agent_reaches_out(&args.agent) {
            report.notes.push(format!("오프라인 모드가 켜져 있지만 {}는 자기 회사 서버에 직접 연결해요. Pado가 막을 수 없어요", args.agent));
        }
        let place = if args.copy {
            if !pado_core::worktree::supported(&root) {
                return Err("--copy는 커밋이 하나 이상 있는 git 저장소에서만 쓸 수 있어요".into());
            }
            let name = format!("cli-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis()));
            let copy = pado_core::worktree::create(&host, &root, &name)?;
            report.place = Some(copy.path.clone());
            copy.cwd
        } else {
            root.clone()
        };
        let tree = pado_core::checkpoint::take(&host, &place)?;
        let launch = match launch {
            // A stand-in (the tests'), started where the work is.
            Some(launch) => pado_core::agent::Launch { cwd: place.clone(), ..launch },
            None => turn::launch(&args.agent, &place, args.read_only, args.model.as_deref(), args.effort.as_deref())?,
        };
        out.event("start", json!({"agent": args.agent, "folder": root, "place": place, "read_only": args.read_only}));
        out.say(&format!("{}이(가) 일하는 중… ({place})", args.agent));
        // The test command a request may match: only one the user gave or confirmed, and only
        // when Pado runs it after the turn too.
        let test = if args.no_auto_allow || args.no_auto_allow_tests || args.common.no_test { None } else { args.common.test.clone().or_else(|| testrun::info(&host, &place).command) };
        let (mut rules, note) = allow::Rules::new(&place, !args.no_auto_allow, test.as_deref());
        report.notes.extend(note);
        let outcome = turn::run(data, &args.agent, args.model.as_deref(), launch, &prompt, args.timeout, &mut rules, &mut |line| out.event("agent-line", json!({"line": line})));
        let finished = outcome.error.is_none() && !outcome.timed_out;
        report.agent = Some(outcome);
        report.changes = Some(changes::since_snapshot(&host, &place, &tree)?);
        judge(&mut report, &out, &host, &place, &args.common, finished);
        Ok(())
    })();
    report.error = result.err();
    report
}

/// What the work was for, from `--requirement`: a file's text, stdin's, or the words given.
fn requirement(given: Option<&str>) -> Result<Option<String>, String> {
    let Some(given) = given else { return Ok(None) };
    let text = if given == "-" {
        let mut text = String::new();
        std::io::stdin().read_to_string(&mut text).map_err(|e| format!("표준 입력을 읽지 못했어요: {e}"))?;
        text
    } else if Path::new(given).is_file() {
        std::fs::read_to_string(given).map_err(|e| format!("{given}을(를) 읽지 못했어요: {e}"))?
    } else {
        given.to_string()
    };
    Ok(Some(text).filter(|t| !t.trim().is_empty()))
}

/// The requirement the reviewer reads: the one given, with the range in the board's words.
fn with_scope(requirement: Option<String>, scope: &Scope) -> Option<String> {
    if scope.is_empty() {
        return requirement;
    }
    // The range goes first, so cutting a long requirement doesn't lose it.
    Some(match requirement {
        Some(text) => format!("{}\n{text}", scope.requirement_line()),
        None => scope.requirement_line(),
    })
}

/// Who reviews: the one asked for, else the other vendor than the one that made the change. The
/// same vendor reading its own work is refused, as the app refuses it. Err is a usage mistake.
fn reviewer_of(args: &ReviewArgs) -> Result<(String, Option<String>), String> {
    match (&args.reviewer, &args.worker) {
        (Some(r), Some(w)) if r == w => Err(format!("검토자({r})가 변경을 만든 에이전트와 같은 회사예요. 다른 회사 에이전트를 골라 주세요")),
        (Some(r), Some(_)) => Ok((r.clone(), None)),
        (Some(r), None) => Ok((r.clone(), Some("변경을 만든 에이전트(--worker)를 알려 주지 않아 같은 회사 규칙을 확인하지 못했어요".into()))),
        (None, Some(w)) => Ok((if w == "claude" { "codex" } else { "claude" }.to_string(), None)),
        (None, None) => Err("--reviewer나 --worker 중 하나는 정해 주세요".into()),
    }
}

/// Has `reviewer` read the report's changes against what they were for, and puts what it said
/// into the report. `program` stands in for the reviewer's CLI (the tests').
#[allow(clippy::too_many_arguments)]
fn cross_review(report: &mut Report, out: &Out, place: &str, reviewer: &str, model: Option<&str>, asked: Option<&str>, limit: Duration, program: Option<std::process::Command>) -> Result<(), String> {
    let mut run = ReviewRun { reviewer: reviewer.to_string(), worker: None, model: model.map(String::from), seconds: 0, state: ReviewState::Skipped(String::new()) };
    let tests_failed = matches!(&report.tests, Tests::Ran(r) if !r.success) || matches!(report.tests, Tests::Failed(_));
    let changes = report.changes.as_ref().filter(|c| !c.files.is_empty());
    run.state = match changes {
        _ if tests_failed => ReviewState::Skipped("테스트가 통과하지 못해 검토하지 않았어요".into()),
        None => ReviewState::Skipped("바뀐 파일이 없어요".into()),
        Some(changes) => {
            let program = match program {
                Some(program) => program,
                None => pado_core::proc::hidden_command(&pado_core::agent::on_path(reviewer).ok_or_else(|| format!("{reviewer} 명령을 찾지 못했어요. 설치하고 PATH에 있는지 확인해 주세요"))?),
            };
            let diff = pado_board::check::diff_text(&changes.texts, pado_core::crossreview::DIFF_LIMIT);
            out.say(&format!("{reviewer}이(가) 변경을 읽는 중…"));
            let start = std::time::Instant::now();
            let answer = pado_core::crossreview::run_program(program, place, reviewer, model, asked, &diff, limit);
            run.seconds = start.elapsed().as_secs();
            match answer {
                Ok(answer) => {
                    let found = pado_board::check::review_findings(reviewer, &answer);
                    for f in &found {
                        out.finding(f);
                    }
                    report.findings.extend(found);
                    ReviewState::Done(answer)
                }
                Err(why) => {
                    let f = Finding { level: Level::Warn, rule: report::REVIEW_FAILED.into(), text: format!("검토를 하지 못했어요 ({})", why.chars().take(160).collect::<String>()) };
                    out.finding(&f);
                    report.findings.push(f);
                    ReviewState::Failed(why)
                }
            }
        }
    };
    out.event("review", json!({"reviewer": reviewer, "state": match run.state { ReviewState::Done(_) => "done", ReviewState::Failed(_) => "error", ReviewState::Skipped(_) => "skipped" }, "seconds": run.seconds}));
    report.review = Some(run);
    Ok(())
}

fn review(args: &ReviewArgs, program: Option<std::process::Command>) -> Report {
    let out = Out::new(args.common.format());
    let mut report = Report::new("review", args.folder.to_string_lossy().into(), args.common.strict);
    let result = (|| -> Result<(), String> {
        let (reviewer, note) = reviewer_of(args)?;
        report.notes.extend(note);
        let place = folder(&args.folder)?;
        report.folder = place.clone();
        let data = data_dir(args.common.data_dir.as_deref())?;
        let host = DirHost(data.clone());
        let asked = with_scope(requirement(args.requirement.as_deref())?, &Scope::new(&args.common.scope)?);
        pado_core::net::load(&data);
        if pado_core::net::agent_reaches_out(&reviewer) {
            report.notes.push(format!("오프라인 모드가 켜져 있지만 {reviewer}는 자기 회사 서버에 직접 연결해요. Pado가 막을 수 없어요"));
        }
        report.changes = Some(changes::from_git(&place, args.diff.as_deref())?);
        judge(&mut report, &out, &host, &place, &args.common, true);
        cross_review(&mut report, &out, &place, &reviewer, args.model.as_deref(), asked.as_deref(), args.timeout, program)?;
        if let Some(run) = report.review.as_mut() {
            run.worker = args.worker.clone();
        }
        Ok(())
    })();
    report.error = result.err();
    report
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let (format, report) = match &cli.command {
        Command::Check(args) => (args.common.format(), check(args)),
        Command::Run(args) => {
            // What the agent starts ends with this program, however it was left.
            let _ = pado_core::proc::end_with_this_process();
            (args.common.format(), run(args, None))
        }
        Command::Compare(args) => {
            if let Err(why) = compare::usage(args) {
                use clap::CommandFactory;
                Cli::command().error(clap::error::ErrorKind::WrongNumberOfValues, why).exit();
            }
            let _ = pado_core::proc::end_with_this_process();
            (args.common.format(), compare::compare(args, None))
        }
        Command::Review(args) => {
            if let Err(why) = reviewer_of(args) {
                use clap::CommandFactory;
                Cli::command().error(clap::error::ErrorKind::ArgumentConflict, why).exit();
            }
            let _ = pado_core::proc::end_with_this_process();
            (args.common.format(), review(args, None))
        }
    };
    Out::new(format).report(&report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_args(folder: &Path, data: &Path, more: &[&str]) -> RunArgs {
        let mut line = vec!["pado-cli", "run", folder.to_str().unwrap(), "--agent", "claude", "--prompt", "fix it", "--data-dir", data.to_str().unwrap(), "--format", "json"];
        line.extend(more);
        match Cli::try_parse_from(line).unwrap().command {
            Command::Run(args) => args,
            _ => unreachable!(),
        }
    }

    #[test]
    fn a_run_reports_what_it_changed_and_the_permission_it_declined() {
        let dir = changes::tests::repo("run");
        let data = dir.with_extension("data");
        let cwd = dir.to_string_lossy().to_string();
        let report = run(&run_args(&dir, &data, &["--test", "echo tests-ran"]), Some(turn::tests::fake_claude(&cwd))).to_json();
        assert_eq!(report["error"], Value::Null, "{report}");
        assert_eq!((report["verdict"].as_str(), report["exit"].as_u64()), (Some("needs_human"), Some(3)));
        assert_eq!(report["denied"], json!([{"tool": "Bash", "input": r#"{"command":"rm -rf build"}"#, "grade": "danger", "reason": "삭제 명령이 있어요: rm"}]));
        assert_eq!((report["denied_count"].as_u64(), report["allowed_count"].as_u64()), (Some(1), Some(0)));
        assert_eq!(report["auto_allow"], json!({"safe": true, "tests": true}));
        let mut changed: Vec<&str> = report["changed"].as_array().unwrap().iter().map(|c| c["path"].as_str().unwrap()).collect();
        changed.sort();
        assert_eq!(changed, ["answer.txt", "made.txt"]);
        assert_eq!((report["tests"]["state"].as_str(), report["agent"]["reply"].as_str()), (Some("pass"), Some("done")));
        // In a copy: the folder stays as it was, and the copy is where the work is.
        std::fs::remove_file(dir.join("answer.txt")).unwrap();
        let report = run(&run_args(&dir, &data, &["--copy", "--no-test"]), Some(turn::tests::fake_claude(&cwd))).to_json();
        let place = report["place"].as_str().map(PathBuf::from).expect("the copy's path");
        assert!(place.starts_with(&data) && place.join("answer.txt").is_file() && place.join("src/a.rs").is_file(), "{report}");
        assert!(!dir.join("answer.txt").exists(), "the folder itself is left as it was");
        assert_eq!(report["tests"]["state"], "skipped");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn durations_and_usage_are_read_from_the_line() {
        assert_eq!(duration("90s"), Ok(Duration::from_secs(90)));
        assert_eq!(duration("30m"), Ok(Duration::from_secs(1800)));
        assert_eq!(duration("2h"), Ok(Duration::from_secs(7200)));
        assert_eq!(duration("45"), Ok(Duration::from_secs(45)));
        assert!(duration("0s").is_err() && duration("3d").is_err() && duration("m").is_err());
        // A prompt is needed, in one way; an agent Pado doesn't run is refused.
        assert!(Cli::try_parse_from(["pado-cli", "run", "--agent", "claude"]).is_err());
        assert!(Cli::try_parse_from(["pado-cli", "run", "--agent", "claude", "--prompt", "a", "--prompt-file", "b"]).is_err());
        assert!(Cli::try_parse_from(["pado-cli", "run", "--agent", "gemini", "--prompt", "a"]).is_err());
        assert!(Cli::try_parse_from(["pado-cli", "check", "--test", "x", "--no-test"]).is_err());
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }

    fn review_args(folder: &Path, data: &Path, more: &[&str]) -> ReviewArgs {
        let mut line = vec!["pado-cli", "review", folder.to_str().unwrap(), "--data-dir", data.to_str().unwrap(), "--format", "json"];
        line.extend(more);
        match Cli::try_parse_from(line).unwrap().command {
            Command::Review(args) => args,
            _ => unreachable!(),
        }
    }

    /// A stand-in for a reviewer's CLI: keeps the prompt it read and the arguments it was given
    /// beside its script, and prints `answer` as Claude Code prints its result. ASCII only, so no
    /// code page can change it: the answer's Korean is in JSON escapes.
    fn fake_reviewer(dir: &Path, answer: &str) -> std::process::Command {
        std::fs::create_dir_all(dir).unwrap();
        if cfg!(windows) {
            let script = dir.join("reviewer.ps1");
            let body = format!("$p = [Console]::In.ReadToEnd()\r\n[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'prompt.txt'), $p)\r\n[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'args.txt'), ($args -join ' '))\r\n$b = [Text.Encoding]::UTF8.GetBytes('{answer}')\r\n$o = [Console]::OpenStandardOutput()\r\n$o.Write($b, 0, $b.Length)\r\n");
            std::fs::write(&script, body).unwrap();
            let mut cmd = std::process::Command::new("powershell.exe");
            cmd.args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]).arg(&script);
            cmd
        } else {
            let script = dir.join("reviewer.sh");
            std::fs::write(&script, format!("d=$(dirname \"$0\")\ncat > \"$d/prompt.txt\"\necho \"$*\" > \"$d/args.txt\"\nprintf '%s' '{answer}'\n")).unwrap();
            let mut cmd = std::process::Command::new("sh");
            cmd.arg(&script);
            cmd
        }
    }

    #[test]
    fn a_review_reads_the_change_against_what_it_was_for_and_its_range() {
        let dir = changes::tests::repo("review");
        let data = dir.with_extension("data");
        let fake = dir.with_extension("reviewer");
        std::fs::write(dir.join("src/a.rs"), "fn a() { 1 }\n").unwrap();
        std::fs::write(dir.join("README.md"), "x\n").unwrap();
        let must = r#"{"result":"[\ud544\uc218] src/a.rs:1 \u2014 empty input\n[\uad8c\uc7a5] src/a.rs:1 \u2014 name"}"#;
        let args = review_args(&dir, &data, &["--no-test", "--reviewer", "claude", "--worker", "codex", "--model", "haiku", "--requirement", "GOAL-XYZ: return one", "--scope", "src"]);
        let report = review(&args, Some(fake_reviewer(&fake, must))).to_json();
        assert_eq!(report["error"], Value::Null, "{report}");
        assert_eq!((report["verdict"].as_str(), report["exit"].as_u64()), (Some("needs_human"), Some(3)), "{report}");
        assert_eq!(report["reasons"], json!(["review-must", "out-of-scope"]), "{}", report["review"]);
        assert_eq!(report["scope"], json!({"given": ["src"], "outside": ["README.md"], "outside_count": 1}));
        assert_eq!((report["review"]["state"].as_str(), report["review"]["reviewer"].as_str(), report["review"]["worker"].as_str()), (Some("done"), Some("claude"), Some("codex")));
        let rules: Vec<(&str, &str)> = report["findings"].as_array().unwrap().iter().map(|f| (f["rule"].as_str().unwrap(), f["level"].as_str().unwrap())).collect();
        assert!(rules.contains(&("out-of-scope", "warn")) && rules.contains(&("review-claude", "danger")) && rules.contains(&("review-claude", "warn")), "{rules:?}");
        // The reviewer read the requirement, the range and the diff, read-only, with its model.
        let prompt = String::from_utf8_lossy(&std::fs::read(fake.join("prompt.txt")).unwrap()).to_string();
        assert!(prompt.contains("GOAL-XYZ: return one") && prompt.contains("```diff") && prompt.contains("+++ b/src/a.rs") && prompt.contains("+++ b/README.md"), "{prompt}");
        let given = std::fs::read_to_string(fake.join("args.txt")).unwrap();
        assert!(given.contains("--permission-mode plan") && given.contains("--model haiku"), "{given}");

        // A reviewer that finds nothing, with no range: the change passes.
        std::fs::remove_file(dir.join("README.md")).unwrap();
        let args = review_args(&dir, &data, &["--no-test", "--worker", "codex"]);
        let report = review(&args, Some(fake_reviewer(&fake, r#"{"result":"[\uc5c6\uc74c]"}"#))).to_json();
        assert_eq!((report["exit"].as_u64(), report["reasons"].clone(), report["review"]["reviewer"].as_str()), (Some(0), json!([]), Some("claude")), "{report}");
        let prompt = String::from_utf8_lossy(&std::fs::read(fake.join("prompt.txt")).unwrap()).to_string();
        assert!(!prompt.contains("GOAL-XYZ") && !prompt.contains("## "), "no requirement, said so: {prompt}");

        // One that doesn't answer is for a person to see, not a pass.
        let report = review(&args, Some(fake_reviewer(&fake, "oops"))).to_json();
        assert_eq!((report["exit"].as_u64(), report["reasons"].clone(), report["review"]["state"].as_str()), (Some(3), json!(["review-failed"]), Some("error")), "{report}");

        // Failing tests: no tokens are spent on a review.
        let args = review_args(&dir, &data, &["--worker", "codex", "--test", "exit 1"]);
        let report = review(&args, Some(fake_reviewer(&fake, "oops"))).to_json();
        assert_eq!((report["exit"].as_u64(), report["review"]["state"].as_str()), (Some(4), Some("skipped")), "{report}");
        for d in [&dir, &data, &fake] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn a_reviewer_is_never_of_the_company_that_made_the_change() {
        let args = |more: &[&str]| {
            let mut line = vec!["pado-cli", "review"];
            line.extend(more);
            match Cli::try_parse_from(line).unwrap().command {
                Command::Review(args) => args,
                _ => unreachable!(),
            }
        };
        assert!(reviewer_of(&args(&["--reviewer", "codex", "--worker", "codex"])).is_err());
        assert!(reviewer_of(&args(&[])).is_err());
        assert_eq!(reviewer_of(&args(&["--worker", "claude"])), Ok(("codex".into(), None)));
        assert_eq!(reviewer_of(&args(&["--worker", "codex"])).unwrap().0, "claude");
        let (who, note) = reviewer_of(&args(&["--reviewer", "codex"])).unwrap();
        assert!(who == "codex" && note.is_some_and(|n| n.contains("--worker")));
        assert!(Cli::try_parse_from(["pado-cli", "review", "--reviewer", "gemini"]).is_err());
        // A range is the folder's own; the requirement says it first.
        assert!(Cli::try_parse_from(["pado-cli", "check", "--scope", "../x"]).is_err());
        let scope = Scope::new(&["src".to_string()]).unwrap();
        assert_eq!(with_scope(Some("goal".into()), &scope).as_deref(), Some("- 건드릴 범위: src (이 밖의 파일은 바꾸면 안 돼요)\ngoal"));
        assert_eq!(with_scope(None, &Scope::default()), None);
        assert_eq!(requirement(Some("  ")), Ok(None));
        assert_eq!(requirement(Some("words")), Ok(Some("words".into())));
    }
}
