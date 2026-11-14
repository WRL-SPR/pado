//! Engine 2, the verification gate: this shell's side of it. The gate itself (the rules, the
//! relay, the policy, the log, the questions) is pado-core's `gate`, shared with the native app.
//! Here: the page's commands, and the dialogs the page can't draw or click.
use pado_core::gate as core;
pub use pado_core::gate::{Finding, Gate, Level, Policy, Probe, Report, relay_main};
pub use pado_core::testrun::project_key;
use pado_core::testrun::{Info as TestInfo, Run as TestRun};
use std::sync::Arc;
use tauri::{AppHandle, Manager};

fn host(app: &AppHandle) -> crate::host::TauriHost {
    crate::host::TauriHost(app.clone())
}

fn gate(app: &AppHandle) -> Gate {
    app.state::<Gate>().inner().clone()
}

/// The local port and token relays use to ask; listening starts on first use.
pub fn ensure(app: &AppHandle) -> Result<(u16, String), String> {
    let gate = gate(app);
    // A site whose login the user lent to a task is asked about every time (login.rs).
    let lender = app.clone();
    gate.set_lent(Arc::new(move |space, site| crate::login::is_lent(&lender, space, site)));
    core::ensure(Arc::new(host(app)), &gate)
}

/// The task's space is closing: its questions are answered "no" and what it remembered goes.
pub fn close_space(app: &AppHandle, space: &str) {
    core::close_space(&gate(app), space)
}

#[tauri::command]
pub fn gate_policy_get(app: AppHandle) -> Policy {
    core::policy(&host(&app))
}

/// Changes the policy. Asking more, or blocking danger, goes through at once; asking less or no
/// longer blocking needs the user's yes in a native dialog, so a page can't turn the gate down.
#[tauri::command]
pub async fn gate_policy_set(app: AppHandle, ask_at: Level, block_danger: bool) -> Result<bool, String> {
    if ask_at == Level::Ok {
        return Err("잘못된 정책이에요".into());
    }
    let now = core::policy(&host(&app));
    let next = Policy { ask_at, block_at: block_danger.then_some(Level::Danger) };
    if core::loosens(&now, &next) {
        use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
        let what = match (next.ask_at, next.block_at) {
            (_, None) if now.block_at.is_some() => "위험한 동작을 막지 않고 묻기만 하도록",
            (Level::Danger, _) => "위험한 동작만 묻고 주의할 동작은 묻지 않도록",
            _ => "검증 관문이 덜 묻도록",
        };
        let dialog = app.clone();
        let text = format!("검증 관문을 {what} 바꿀까요?\n\n직접 바꾼 것이 아니라면 취소하세요.");
        let ok = tauri::async_runtime::spawn_blocking(move || {
            dialog
                .dialog()
                .message(text)
                .title("검증 관문")
                .kind(MessageDialogKind::Warning)
                .buttons(MessageDialogButtons::OkCancelCustom("바꾸기".into(), "취소".into()))
                .blocking_show()
        })
        .await
        .map_err(|e| e.to_string())?;
        if !ok {
            return Ok(false);
        }
    }
    core::policy_store(&host(&app), &next)?;
    Ok(true)
}

/// The browser actions a task's agent took (as flow steps), oldest first.
#[tauri::command]
pub fn gate_steps(app: AppHandle, space: String) -> Vec<serde_json::Value> {
    core::steps(&gate(&app), &space)
}

#[tauri::command]
pub fn gate_steps_clear(app: AppHandle, space: String) {
    core::steps_clear(&gate(&app), &space)
}

/// The questions waiting in a task's space (for a task view that opens after they were asked).
#[tauri::command]
pub fn gate_pending(app: AppHandle, space: String) -> Vec<Report> {
    core::pending(&gate(&app), &space)
}

/// The user's answer. `remember`: in this task, don't ask again about these rules on this site.
#[tauri::command]
pub fn gate_answer(app: AppHandle, id: String, allow: bool, remember: bool) -> Result<(), String> {
    core::answer(&host(&app), &gate(&app), &id, allow, remember)
}

/// A report made in the page (the code check at the end of an agent's turn): Pado gives the verdict
/// by its own policy and logs it.
#[tauri::command]
pub fn gate_report(app: AppHandle, kind: String, subject: String, place: String, space: Option<String>, findings: Vec<Finding>) -> Report {
    core::report(&host(&app), kind, subject, place, space, findings)
}

// ------------------------------------------------------------------------------- Tests

fn checked_place(app: &AppHandle, cwd: &str) -> Result<(), String> {
    let workspaces = app.state::<crate::fs::Workspaces>();
    crate::fs::check_place(app, &workspaces, cwd).map_err(|_| "열린 폴더나 작업 복사본에서만 테스트를 실행할 수 있어요".to_string())
}

#[tauri::command]
pub async fn gate_test_info(app: AppHandle, cwd: String) -> Result<TestInfo, String> {
    checked_place(&app, &cwd)?;
    tauri::async_runtime::spawn_blocking(move || pado_core::testrun::info(&crate::host::TauriHost(app), &cwd)).await.map_err(|e| e.to_string())
}

/// Sets the project's test command after the user confirms it in a dialog the page can't draw or
/// click (it is a program Pado will run after every agent turn). None turns tests off, no dialog.
#[tauri::command]
pub async fn gate_test_set(app: AppHandle, cwd: String, command: Option<String>) -> Result<bool, String> {
    checked_place(&app, &cwd)?;
    let command = command.map(|c| c.trim().to_string());
    if let Some(c) = &command {
        pado_core::testrun::checked(c)?;
        use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
        let text = format!(
            "에이전트가 코드를 바꿀 때마다 이 프로젝트에서 다음 명령으로 테스트를 실행할까요?\n\n{c}\n\n폴더: {cwd}\n\n직접 고른 명령이 아니라면 취소하세요."
        );
        let dialog = app.clone();
        let ok = tauri::async_runtime::spawn_blocking(move || {
            dialog
                .dialog()
                .message(text)
                .title("테스트 명령")
                .kind(MessageDialogKind::Warning)
                .buttons(MessageDialogButtons::OkCancelCustom("실행하기".into(), "취소".into()))
                .blocking_show()
        })
        .await
        .map_err(|e| e.to_string())?;
        if !ok {
            return Ok(false);
        }
    }
    // The dialog above is the user's yes; the shared store does not ask again.
    pado_core::testrun::store(&crate::host::TauriHost(app), &cwd, command.as_deref())?;
    Ok(true)
}

/// Runs the project's confirmed test command in `cwd` (the task's folder or copy), for up to ten
/// minutes. Only a command the user confirmed runs; the page can't name one.
#[tauri::command]
pub async fn gate_test_run(app: AppHandle, cwd: String) -> Result<TestRun, String> {
    checked_place(&app, &cwd)?;
    tauri::async_runtime::spawn_blocking(move || pado_core::testrun::run(&crate::host::TauriHost(app), &cwd)).await.map_err(|e| e.to_string())?
}

// ------------------------------------------------------------------------------- Cross review

/// Another vendor's agent reviews a turn's changes, read-only (Codex in its read-only sandbox,
/// Claude Code in plan mode), in the task's folder. Returns its answer as text.
#[tauri::command]
pub async fn gate_cross_review(app: AppHandle, cwd: String, reviewer: String, diff: String) -> Result<String, String> {
    checked_place(&app, &cwd)?;
    tauri::async_runtime::spawn_blocking(move || pado_core::crossreview::run(&cwd, &reviewer, &diff)).await.map_err(|e| e.to_string())?
}

// ------------------------------------------------------------------------------- Trial run

/// Starts a registered MCP server once in an empty temporary folder (its secrets as an agent
/// would get them), asks which tools it offers, and stops it. Nothing is kept.
#[tauri::command]
pub async fn gate_mcp_probe(app: AppHandle, id: String) -> Result<Probe, String> {
    let server = crate::registry::load(&app).mcp.into_iter().find(|m| m.id == id).ok_or("등록된 서버가 아니에요")?;
    tauri::async_runtime::spawn_blocking(move || core::probe(&server)).await.map_err(|e| e.to_string())?
}
