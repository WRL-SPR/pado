//! The code mode's runner for the page (docs/code-mode-plan.md): runs a saved flow in a task's
//! Pado browser without any AI. The runner itself is pado-core's (`flows`), shared with the
//! native app; this file says which browser and task, and sends the steps to the page as
//! `flow-step` events while the run goes on.
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::host::TauriHost;

#[derive(Clone, Serialize)]
struct StepEvent {
    space: String,
    run: String,
    step: serde_json::Value,
}

/// A draft flow from a task's browser actions (`gate_steps`): pado-core's rule, shared with the
/// native app.
#[tauri::command]
pub fn flow_draft(name: String, description: String, steps: Vec<serde_json::Value>) -> Result<pado_core::flows::Draft, String> {
    pado_core::flows::draft(&name, &description, &steps)
}

/// A flow's inputs, read from its SKILL.md.
#[tauri::command]
pub fn flow_inputs(skill_md: String) -> Vec<pado_core::flows::Input> {
    pado_core::flows::inputs(&skill_md)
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
    let gate = crate::gate::ensure(&app)?;
    let app2 = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        // Installing, starting under Node's permission model and reading the steps are pado-core's
        // (`flows`), shared with the native app.
        let script = pado_core::flows::ensure_runner(&pado_core::flows::runner_dir(&TauriHost(app2.clone()))?)?;
        pado_core::flows::run(pado_core::flows::Run { script: &script, flow: &flow, cdp_port: port, page_url: &url, space: &space, gate, input }, |step| {
            let _ = app2.emit("flow-step", StepEvent { space: space.clone(), run: run.clone(), step });
        })
    })
    .await
    .map_err(|e| e.to_string())?
}
