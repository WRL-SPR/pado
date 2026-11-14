//! The commands the user registered: their own ACP agents and the MCP servers handed to every
//! agent. The list, its checks and its limits live in pado-core (`registry`), shared with the
//! native app. Here: the page's commands, and the asking, in a native dialog the page can't draw
//! or click, so a compromised page can't slip in a program.
pub use pado_core::registry::{McpServer, NewAgent, NewMcp, Registry, secret, split_command};
use pado_core::registry as core;
use tauri::AppHandle;

fn host(app: &AppHandle) -> crate::host::TauriHost {
    crate::host::TauriHost(app.clone())
}

pub fn load(app: &AppHandle) -> Registry {
    core::load(&host(app))
}

/// Asks the user, in a dialog the page can't draw or click, whether to register these commands.
async fn confirm(app: &AppHandle, items: Vec<String>) -> Result<bool, String> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
    let text = format!(
        "다음 명령을 Pado에 등록할까요? 등록하면 에이전트를 시작할 때마다 이 명령이 실행돼요.\n\n{}\n\n직접 추가한 명령이 아니라면 취소하세요.",
        items.join("\n")
    );
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .message(text)
            .title("명령 등록")
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom("등록".into(), "취소".into()))
            .blocking_show()
    })
    .await
    .map_err(|e| e.to_string())
}

/// The page's view of the list. Credential-looking env values kept in plain text by older versions
/// are moved to Credential Manager on the way.
#[tauri::command]
pub fn registry_get(app: AppHandle) -> Registry {
    core::get(&host(&app))
}

/// Registers agents and MCP servers together, after one confirmation; also how commands kept by
/// an older version are brought over. Returns None when the user declines.
#[tauri::command]
pub async fn registry_add(app: AppHandle, agents: Vec<NewAgent>, mcp: Vec<NewMcp>) -> Result<Option<Registry>, String> {
    let (agents, mcp, lines) = core::check_new(agents, mcp)?;
    if !confirm(&app, lines).await? {
        return Ok(None);
    }
    core::add_confirmed(&host(&app), agents, mcp).map(Some)
}

/// Turning a server off or on runs nothing new, so it needs no confirmation.
#[tauri::command]
pub fn mcp_set_enabled(app: AppHandle, id: String, enabled: bool) -> Result<Registry, String> {
    core::set_enabled(&host(&app), &id, enabled)
}

#[tauri::command]
pub fn registry_remove(app: AppHandle, id: String) -> Result<Registry, String> {
    core::remove(&host(&app), &id)
}
