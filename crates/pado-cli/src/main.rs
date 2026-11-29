//! `pado-cli`: Pado's checks without a window, for CI and for other tools to call. The same rules
//! the app judges a turn by (pado-board's risk signals, the code index's reach, the project's
//! confirmed tests), on a folder's changes (`check`) or on one agent turn it runs (`run`), ending
//! in a report and an exit code that says how it went.
//!
//! A console program of its own, apart from the app's window: it links no UI toolkit and prints
//! where it was started.
mod allow;
mod changes;
mod report;
mod turn;

use clap::{Args, Parser, Subcommand, ValueEnum};
use pado_board::scoring::{Finding, Level};
use pado_core::{DirHost, Host, testrun};
use report::{Report, Tests};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

const EXIT_CODES: &str = "종료 코드:
  0  통과
  1  실행 오류 (프로그램을 찾지 못함, git 저장소가 아님 등)
  2  사용법 오류
  3  사람이 봐야 함 (에이전트의 권한 요청을 거절했음)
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
struct Out {
    format: Format,
}

impl Out {
    fn event(&self, event: &str, mut payload: Value) {
        if self.format == Format::Ndjson {
            payload["event"] = json!(event);
            let _ = writeln!(std::io::stdout(), "{payload}");
        }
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
    if !common.no_impact && changes.texts.iter().any(|c| c.before.is_some()) {
        let index = pado_index::Index::build(Path::new(place));
        let texts: Vec<(String, Option<String>, Option<String>)> = changes.texts.iter().map(|c| (c.path.clone(), c.before.clone(), c.after.clone())).collect();
        report.findings.extend(pado_index::board::impact(&index, &texts).map(|text| Finding { level: Level::Warn, rule: "impact".into(), text }));
    }
    if changes.files.len() > changes::READ_FILES {
        report.notes.push(format!("바뀐 파일이 많아 처음 {}개만 읽었어요", changes::READ_FILES));
    }
    for f in &report.findings {
        out.event("finding", json!({"level": match f.level { Level::Danger => "danger", Level::Warn => "warn", Level::Info => "info", Level::Ok => "ok" }, "rule": f.rule, "text": f.text}));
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
    let out = Out { format: args.common.format() };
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
fn prompt(args: &RunArgs) -> Result<String, String> {
    let text = match (&args.prompt, &args.prompt_file) {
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
    let out = Out { format: args.common.format() };
    let mut report = Report::new("run", args.folder.to_string_lossy().into(), args.common.strict);
    let result = (|| -> Result<(), String> {
        let root = folder(&args.folder)?;
        report.folder = root.clone();
        let data = data_dir(args.common.data_dir.as_deref())?;
        let host = DirHost(data.clone());
        let prompt = prompt(args)?;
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

fn main() -> ExitCode {
    let cli = Cli::parse();
    let (format, report) = match &cli.command {
        Command::Check(args) => (args.common.format(), check(args)),
        Command::Run(args) => {
            // What the agent starts ends with this program, however it was left.
            let _ = pado_core::proc::end_with_this_process();
            (args.common.format(), run(args, None))
        }
    };
    Out { format }.report(&report)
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
}
