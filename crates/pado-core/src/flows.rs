//! The code mode's runner (docs/code-mode-plan.md): runs a saved flow (library/<name>/flow.js) in a
//! task's browser without any AI, through runner.mjs on a pinned playwright-core. Every acting
//! step goes through the verification gate (gate.rs), so a risky one stops and asks as it would
//! for an agent.
//!
//! A shell says which browser (a DevTools port on this computer) and which gate; this module
//! installs the runner, starts it under Node's permission model and reads its steps.
//!
//! Installing downloads playwright-core from npm: [`ensure_runner`] does that only when the
//! pinned version isn't there, and a shell that wants to ask first looks at [`installed`].
use crate::proc::hidden_command;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// The exact playwright-core the runner is written for.
pub const PLAYWRIGHT_CORE: &str = "playwright-core@1.64.1";
const RUNNER: &str = include_str!("runner.mjs");
/// The runner stops itself after two minutes of running time (not counting the gate's
/// questions); this is the hard stop in case it hangs.
pub const LIMIT: Duration = Duration::from_secs(15 * 60);
/// The most a flow's input may hold: names and values, as text.
pub const MAX_INPUT: usize = 32;

/// Where the runner and its playwright-core live, in Pado's data folder.
pub fn runner_dir(host: &dyn crate::Host) -> Result<PathBuf, String> {
    Ok(host.data_dir()?.join("servers").join("flow-runner"))
}

/// Whether the pinned playwright-core is there, so running needs no download.
pub fn installed(dir: &Path) -> bool {
    std::fs::read_to_string(dir.join("node_modules").join("playwright-core").join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["version"].as_str().map(String::from))
        .as_deref()
        == PLAYWRIGHT_CORE.split('@').nth(1)
}

/// Installs the pinned playwright-core the first time (a download from npm), and writes this
/// version's runner. Returns the runner script.
pub fn ensure_runner(dir: &Path) -> Result<PathBuf, String> {
    static INSTALLING: Mutex<()> = Mutex::new(());
    let _one = INSTALLING.lock().unwrap_or_else(|e| e.into_inner());
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    if !installed(dir) {
        if !dir.join("package.json").is_file() {
            std::fs::write(dir.join("package.json"), r#"{ "private": true, "type": "module" }"#).map_err(|e| e.to_string())?;
        }
        let out = hidden_command("cmd")
            .current_dir(dir)
            .args(["/C", "npm", "install", "--no-fund", "--no-audit", "--save-exact", PLAYWRIGHT_CORE])
            .output()
            .map_err(|e| format!("npm을 실행하지 못했어요 (Node.js가 필요해요): {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!("흐름 실행기를 설치하지 못했어요: {}", err.lines().last().unwrap_or("")));
        }
    }
    let script = dir.join("runner.mjs");
    if std::fs::read_to_string(&script).ok().as_deref() != Some(RUNNER) {
        std::fs::write(&script, RUNNER).map_err(|e| e.to_string())?;
    }
    Ok(script)
}

/// A flow's file in the library, when there is such a flow.
pub fn flow_file(library: &Path, name: &str) -> Result<PathBuf, String> {
    let flow = library.join(name).join("flow.js");
    if !crate::library::valid_name(name) || !flow.is_file() {
        return Err("그런 흐름이 없어요".into());
    }
    Ok(flow)
}

/// A flow's input typed on one line: `name=value`, more after " || ". Names are plain words; at
/// most [`MAX_INPUT`] of them, each value up to 2,000 characters.
pub fn parse_input(line: &str) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    let mut input = serde_json::Map::new();
    for part in line.split(" || ").map(str::trim).filter(|p| !p.is_empty()) {
        let (name, value) = part.split_once('=').map(|(n, v)| (n.trim(), v.trim())).filter(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).ok_or("입력값은 이름=값 꼴로 적어 주세요 (여럿이면 \" || \"로 나눠요)")?;
        if input.len() >= MAX_INPUT || value.chars().count() > 2000 {
            return Err(format!("입력값은 {MAX_INPUT}개까지, 값마다 2,000자까지예요"));
        }
        input.insert(name.to_string(), serde_json::Value::String(value.to_string()));
    }
    Ok(input)
}

/// What one run needs.
pub struct Run<'a> {
    /// The runner script ([`ensure_runner`]).
    pub script: &'a Path,
    pub flow: &'a Path,
    /// The DevTools port of the browser to run in, on this computer.
    pub cdp_port: u16,
    /// The address of the tab to run in, when known; else the last tab.
    pub page_url: &'a str,
    /// Whose task this is: the gate's questions wait there.
    pub space: &'a str,
    /// The gate's port and token (`gate::ensure`).
    pub gate: (u16, String),
    pub input: serde_json::Map<String, serde_json::Value>,
}

/// Runs a flow and returns the runner's "done" line; each step is handed to `step` as it comes.
/// Waits for the run (and for the user's answers to the gate): never for a UI thread.
pub fn run(r: Run, mut step: impl FnMut(serde_json::Value)) -> Result<serde_json::Value, String> {
    let dir = r.script.parent().ok_or("흐름 실행기의 폴더를 찾지 못했어요")?;
    // Playwright writes a little when it connects; it gets a temp folder of its own for that.
    let tmp = dir.join("tmp");
    std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
    // Node's permission model: the runner may read only its own folder and the flow, write only
    // its temp folder, and may not start processes, workers or addons. (Network stays open for
    // CDP and the gate.)
    let mut child = hidden_command("node")
        .args(["--permission", "--allow-net"])
        .arg(format!("--allow-fs-read={}", dir.display()))
        .arg(format!("--allow-fs-read={}", r.flow.display()))
        .arg(format!("--allow-fs-write={}", tmp.display()))
        .env("TMP", &tmp)
        .env("TEMP", &tmp)
        .arg(r.script)
        .args([format!("http://127.0.0.1:{}", r.cdp_port), r.flow.to_string_lossy().into_owned(), r.space.to_string(), r.page_url.to_string()])
        .env("PADO_GATE_PORT", r.gate.0.to_string())
        .current_dir(dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| format!("Node.js로 실행하지 못했어요: {e}"))?;
    {
        // The gate token first (kept out of the environment), then the input.
        let mut stdin = child.stdin.take().ok_or("흐름 실행기에 입력을 주지 못했어요")?;
        let _ = stdin.write_all(format!("{}\n{}", r.gate.1, serde_json::Value::Object(r.input)).as_bytes());
    }
    let stderr = child.stderr.take().ok_or("흐름 실행기의 오류를 읽지 못했어요")?;
    let last_err = std::thread::spawn(move || BufReader::new(stderr).lines().map_while(Result::ok).filter(|l| !l.trim().is_empty()).last());
    let pid = child.id();
    // Ends the run after the limit, unless told it finished first (the id could be reused later).
    let (finished, wait) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(move || {
        if let Err(std::sync::mpsc::RecvTimeoutError::Timeout) = wait.recv_timeout(LIMIT) {
            let _ = hidden_command("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).output();
        }
    });
    let mut done = None;
    let stdout = child.stdout.take().ok_or("흐름 실행기의 답을 읽지 못했어요")?;
    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
        if v["type"] == "done" {
            done = Some(v);
        } else {
            step(v);
        }
    }
    let _ = child.wait();
    let _ = finished.send(());
    // No "done" line: Node too old for --permission, or the runner died. Say what it said last.
    let err = last_err.join().ok().flatten().unwrap_or_default();
    done.ok_or_else(|| match err.contains("--permission") || err.contains("bad option") {
        true => "흐름 실행에는 Node.js 23 이상이 필요해요".to_string(),
        false if err.is_empty() => "흐름 실행기가 멈췄어요".to_string(),
        false => format!("흐름 실행기가 멈췄어요: {err}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_is_read_from_a_line_and_a_flow_must_be_there() {
        let input = parse_input("url=https://example.com/a?b=c || name = 한글 값 ").unwrap();
        assert_eq!((input["url"].as_str(), input["name"].as_str()), (Some("https://example.com/a?b=c"), Some("한글 값")));
        assert!(parse_input("").unwrap().is_empty());
        for bad in ["novalue", "=x", "a b=c", "x=1 || y"] {
            assert!(parse_input(bad).is_err(), "{bad}");
        }
        let many: Vec<String> = (0..=MAX_INPUT).map(|i| format!("k{i}=v")).collect();
        assert!(parse_input(&many.join(" || ")).is_err());

        let library = std::env::temp_dir().join(format!("pado-flows-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&library);
        std::fs::create_dir_all(library.join("open-page")).unwrap();
        assert!(flow_file(&library, "open-page").is_err());
        std::fs::write(library.join("open-page").join("flow.js"), "export default async () => {}").unwrap();
        assert!(flow_file(&library, "open-page").is_ok());
        assert!(flow_file(&library, "../open-page").is_err() && flow_file(&library, "none").is_err());
        // Nothing installed there: running would need the download first.
        assert!(!installed(&library));
        let _ = std::fs::remove_dir_all(&library);
    }
}
