//! A project's test command: which one the user confirmed, and running it.
//!
//! The command is a program Pado runs after an agent's work, so it is only ever one the user
//! said yes to. This module does not ask: [`store`] is called by a shell after its own
//! confirmation, in a dialog an agent can't draw or click. Nothing here takes a command from
//! anywhere else, and [`run`] runs only what is stored.
use crate::Host;
use crate::proc::hidden_command;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// How long a test run may take before it is stopped.
pub const LIMIT_SECONDS: u64 = 600;
/// How much of a run's output is kept: its end, where results and failures are.
const KEPT_LINES: usize = 40;

/// The project a folder belongs to: its repository (shared by the task copies made from it), or
/// the folder itself outside git.
pub fn project_key(cwd: &str) -> String {
    let out = hidden_command("git").args(["rev-parse", "--path-format=absolute", "--git-common-dir"]).current_dir(cwd).output();
    match out {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).trim().to_lowercase(),
        _ => cwd.to_lowercase(),
    }
}

fn file(host: &dyn Host) -> Result<PathBuf, String> {
    Ok(host.data_dir()?.join("test-commands.json"))
}

/// project → the confirmed test command, or "" when the user chose not to run tests.
fn commands(host: &dyn Host) -> HashMap<String, String> {
    file(host).ok().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// The usual test command for the project in `dir`, from the files at its top.
pub fn suggest(dir: &Path) -> Option<String> {
    let has = |n: &str| dir.join(n).exists();
    if let Ok(pkg) = std::fs::read_to_string(dir.join("package.json")) {
        let test = serde_json::from_str::<serde_json::Value>(&pkg).ok().and_then(|p| p["scripts"]["test"].as_str().map(String::from));
        if test.is_some_and(|t| !t.contains("no test specified")) {
            return Some("npm test".into());
        }
    }
    if has("Cargo.toml") {
        return Some("cargo test".into());
    }
    if has("go.mod") {
        return Some("go test ./...".into());
    }
    if has("pytest.ini") || has("pyproject.toml") || has("setup.cfg") || has("tox.ini") || has("tests") && has("requirements.txt") {
        return Some("python -m pytest -q".into());
    }
    let sln = std::fs::read_dir(dir).ok()?.flatten().any(|e| e.path().extension().is_some_and(|x| x == "sln"));
    sln.then(|| "dotnet test".into())
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Info {
    /// The confirmed command, if any.
    pub command: Option<String>,
    /// The user chose not to run tests in this project.
    pub off: bool,
    pub suggestion: Option<String>,
}

pub fn info(host: &dyn Host, cwd: &str) -> Info {
    let saved = commands(host).get(&project_key(cwd)).cloned();
    Info { off: saved.as_deref() == Some(""), command: saved.filter(|c| !c.is_empty()), suggestion: suggest(Path::new(cwd)) }
}

/// A command as it may be stored: one line, not too long.
pub fn checked(command: &str) -> Result<String, String> {
    let command = command.trim();
    if command.is_empty() || command.len() > 300 || command.contains(['\r', '\n']) {
        return Err("테스트 명령은 한 줄로 적어 주세요".into());
    }
    Ok(command.to_string())
}

/// Keeps the project's test command; None turns tests off. **The caller has already had the user
/// confirm a command in a dialog of the system's own**: this function does not ask.
pub fn store(host: &dyn Host, cwd: &str, command: Option<&str>) -> Result<(), String> {
    let command = command.map(checked).transpose()?;
    let mut all = commands(host);
    all.insert(project_key(cwd), command.unwrap_or_default());
    let path = file(host)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(path, serde_json::to_string_pretty(&all).unwrap_or_default()).map_err(|e| e.to_string())
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Run {
    pub command: String,
    pub success: bool,
    pub code: Option<i32>,
    pub seconds: u64,
    /// The end of the output, where results and failures are.
    pub output: String,
    pub timed_out: bool,
}

/// Runs the project's confirmed test command in `cwd`, for up to [`LIMIT_SECONDS`]. Only a
/// command the user confirmed runs; there is no way to name one here.
pub fn run(host: &dyn Host, cwd: &str) -> Result<Run, String> {
    let command = commands(host).get(&project_key(cwd)).cloned().filter(|c| !c.is_empty()).ok_or("확인한 테스트 명령이 없어요")?;
    run_command(command, cwd, &[], std::time::Duration::from_secs(LIMIT_SECONDS))
}

/// [`run`] with some variables added to the command's environment (where a trial copy finds the
/// folder's build output). Still only the stored command, still for the project of `cwd`.
pub fn run_with(host: &dyn Host, cwd: &str, envs: &[(String, String)]) -> Result<Run, String> {
    let command = commands(host).get(&project_key(cwd)).cloned().filter(|c| !c.is_empty()).ok_or("확인한 테스트 명령이 없어요")?;
    run_command(command, cwd, envs, std::time::Duration::from_secs(LIMIT_SECONDS))
}

/// Runs a test command the user typed on Pado's own command line (`pado-cli --test`): typing it
/// there is the confirmation, as nobody else writes that line. It is not stored, so the app's
/// confirmed command for the project stays as it was.
pub fn run_typed(command: &str, cwd: &str) -> Result<Run, String> {
    run_command(checked(command)?, cwd, &[], std::time::Duration::from_secs(LIMIT_SECONDS))
}

fn run_command(command: String, cwd: &str, envs: &[(String, String)], limit: std::time::Duration) -> Result<Run, String> {
    let start = std::time::Instant::now();
    let mut shell = if cfg!(windows) {
        let mut c = hidden_command("cmd");
        c.args(["/d", "/s", "/c", &command]);
        c
    } else {
        let mut c = hidden_command("sh");
        c.args(["-c", &command]);
        c
    };
    let mut child = shell
        .current_dir(cwd)
        .env("CI", "1")
        .envs(envs.iter().map(|(k, v)| (k, v)))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("실행하지 못했어요: {e}"))?;
    let collect = |r: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut s = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut s);
            }
            String::from_utf8_lossy(&s).into_owned()
        })
    };
    let out = collect(child.stdout.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>));
    let err = collect(child.stderr.take().map(|s| Box::new(s) as Box<dyn std::io::Read + Send>));
    let mut timed_out = false;
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break Some(s);
        }
        if start.elapsed() > limit {
            timed_out = true;
            // The whole tree: a test runner starts programs of its own.
            #[cfg(windows)]
            let _ = hidden_command("taskkill").args(["/PID", &child.id().to_string(), "/T", "/F"]).output();
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    let text = format!("{}{}", out.join().unwrap_or_default(), err.join().unwrap_or_default());
    let lines: Vec<&str> = text.lines().collect();
    let output = lines[lines.len().saturating_sub(KEPT_LINES)..].join("\n");
    Ok(Run { command, success: status.is_some_and(|s| s.success()), code: status.and_then(|s| s.code()), seconds: start.elapsed().as_secs(), output, timed_out })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DirHost;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pado-testrun-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn suggests_test_commands() {
        let dir = folder("suggest");
        assert_eq!(suggest(&dir), None);
        std::fs::write(dir.join("package.json"), r#"{"scripts":{"test":"echo \"Error: no test specified\" && exit 1"}}"#).unwrap();
        assert_eq!(suggest(&dir), None);
        std::fs::write(dir.join("Cargo.toml"), "").unwrap();
        assert_eq!(suggest(&dir).as_deref(), Some("cargo test"));
        std::fs::write(dir.join("package.json"), r#"{"scripts":{"test":"vitest run"}}"#).unwrap();
        assert_eq!(suggest(&dir).as_deref(), Some("npm test"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_a_stored_command_runs_and_its_outcome_is_told() {
        let (data, project) = (folder("data"), folder("project"));
        let host = DirHost(data.clone());
        let cwd = project.to_string_lossy().to_string();
        // Nothing confirmed: nothing runs.
        assert_eq!(info(&host, &cwd), Info::default());
        assert!(run(&host, &cwd).is_err());
        // More than one line, or nothing, is not a command.
        assert!(store(&host, &cwd, Some("echo a\necho b")).is_err());
        assert!(store(&host, &cwd, Some("   ")).is_err());
        store(&host, &cwd, Some(" echo tests-ran ")).unwrap();
        assert_eq!(info(&host, &cwd).command.as_deref(), Some("echo tests-ran"));
        let ok = run(&host, &cwd).unwrap();
        assert!(ok.success && !ok.timed_out && ok.output.contains("tests-ran") && ok.command == "echo tests-ran");
        // A failing command is a failed run, with its exit code.
        store(&host, &cwd, Some("exit 3")).unwrap();
        let bad = run(&host, &cwd).unwrap();
        assert!(!bad.success && bad.code == Some(3));
        // Turned off: remembered as off, and nothing runs.
        store(&host, &cwd, None).unwrap();
        assert!(info(&host, &cwd).off && info(&host, &cwd).command.is_none());
        assert!(run(&host, &cwd).is_err());
        // Another project has its own.
        assert_eq!(info(&host, &data.to_string_lossy()).command, None);
        // A command typed on the command line runs once and is not kept.
        let typed = run_typed(" echo typed-ran ", &cwd).unwrap();
        assert!(typed.success && typed.output.contains("typed-ran") && typed.command == "echo typed-ran");
        assert!(run_typed("echo a\necho b", &cwd).is_err());
        assert!(info(&host, &cwd).off);
        let _ = std::fs::remove_dir_all(&data);
        let _ = std::fs::remove_dir_all(&project);
    }

    #[test]
    fn a_run_past_its_time_is_stopped() {
        let project = folder("slow");
        let slow = if cfg!(windows) { "ping -n 20 127.0.0.1" } else { "sleep 20" };
        let run = run_command(slow.into(), &project.to_string_lossy(), &[], std::time::Duration::from_millis(600)).unwrap();
        assert!(run.timed_out && !run.success && run.seconds < 10);
        let _ = std::fs::remove_dir_all(&project);
    }
}
