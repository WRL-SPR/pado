//! The code mode's runner (docs/code-mode-plan.md): runs a saved flow (library/<name>/flow.js) in a
//! task's Pado browser without any AI, through runner.mjs on a pinned playwright-core. Every step
//! goes through the verification gate (gate.rs), so a risky one stops and asks as it would for an
//! agent. Steps are sent to the page as `flow-step` events while the run goes on.
use serde::Serialize;
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

use crate::lsp::hidden_command;

const PLAYWRIGHT_CORE: &str = "playwright-core@1.64.1";
const RUNNER: &str = include_str!("runner.mjs");
// The runner stops itself after two minutes of running time (not counting the gate's questions); this
// is the hard stop in case it hangs.
const LIMIT: std::time::Duration = std::time::Duration::from_secs(15 * 60);

fn runner_dir(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("servers").join("flow-runner"))
}

/// Installs the pinned playwright-core the first time, and writes this version's runner.
fn ensure_runner(app: &AppHandle) -> Result<PathBuf, String> {
    static INSTALLING: Mutex<()> = Mutex::new(());
    let _one = INSTALLING.lock().unwrap();
    let dir = runner_dir(app)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let installed = std::fs::read_to_string(dir.join("node_modules").join("playwright-core").join("package.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| v["version"].as_str().map(String::from));
    if installed.as_deref() != PLAYWRIGHT_CORE.split('@').nth(1) {
        if !dir.join("package.json").is_file() {
            std::fs::write(dir.join("package.json"), r#"{ "private": true, "type": "module" }"#).map_err(|e| e.to_string())?;
        }
        let out = hidden_command("cmd")
            .current_dir(&dir)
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

#[derive(Clone, Serialize)]
struct StepEvent {
    space: String,
    run: String,
    step: serde_json::Value,
}

/// Runs a flow in a task's browser with `input`; returns the runner's "done" line. Steps arrive as
/// `flow-step` events first. The gate's questions wait in the task as usual. With `unwatched`, it
/// runs in a light browser of the task (lite.rs) opened at the page in front, closed afterwards.
#[tauri::command]
pub async fn flow_run(app: AppHandle, space: String, name: String, input: serde_json::Map<String, serde_json::Value>, run: String, unwatched: Option<bool>) -> Result<serde_json::Value, String> {
    crate::space::check_open(&app, &space)?;
    let flow = crate::library::dir(&app)?.join(&name).join("flow.js");
    if !flow.is_file() || name.contains(['/', '\\', '.']) {
        return Err("그런 흐름이 없어요".into());
    }
    let (port, url, _lite) = match unwatched.unwrap_or(false) {
        true => {
            let at = crate::browser::active_url(&app, &space).unwrap_or_default();
            let lite = crate::lite::borrow(&app, &space, &at)?;
            (lite.lite.port, at, Some(lite))
        }
        false => (crate::browser::ensure(&app, &space)?, crate::browser::active_url(&app, &space).unwrap_or_default(), None),
    };
    let (gate_port, token) = crate::gate::ensure(&app)?;
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let script = ensure_runner(&app2)?;
        let dir = script.parent().unwrap();
        // Playwright writes a little when it connects; it gets a temp folder of its own for that.
        let tmp = dir.join("tmp");
        std::fs::create_dir_all(&tmp).map_err(|e| e.to_string())?;
        // Node's permission model: the runner may read only its own folder and the flow, write only
        // its temp folder, and may not start processes, workers or addons. (Network stays open for
        // CDP and the gate.)
        let mut child = hidden_command("node")
            .args(["--permission", "--allow-net"])
            .arg(format!("--allow-fs-read={}", dir.display()))
            .arg(format!("--allow-fs-read={}", flow.display()))
            .arg(format!("--allow-fs-write={}", tmp.display()))
            .env("TMP", &tmp)
            .env("TEMP", &tmp)
            .arg(&script)
            .args([format!("http://127.0.0.1:{port}"), flow.to_string_lossy().into_owned(), space.clone(), url])
            .env("PADO_GATE_PORT", gate_port.to_string())
            .current_dir(dir)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| format!("Node.js로 실행하지 못했어요: {e}"))?;
        {
            // The gate token first (kept out of the environment), then the input.
            let mut stdin = child.stdin.take().unwrap();
            let _ = stdin.write_all(format!("{token}\n{}", serde_json::Value::Object(input)).as_bytes());
        }
        let stderr = child.stderr.take().unwrap();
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
        for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
            if v["type"] == "done" {
                done = Some(v);
            } else {
                let _ = app2.emit("flow-step", StepEvent { space: space.clone(), run: run.clone(), step: v });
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
    })
    .await
    .map_err(|e| e.to_string())?
}
