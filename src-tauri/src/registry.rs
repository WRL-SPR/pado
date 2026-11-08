//! The commands the user registered: their own ACP agents and the MCP servers handed to every
//! agent. Kept in Pado's data folder, where the page can't write, and added only after the user
//! confirms the exact command in a native dialog, so a compromised page can't slip in a program.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

#[derive(Clone, Serialize, Deserialize)]
pub struct CustomAgent {
    pub id: String,
    pub label: String,
    pub command: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct McpServer {
    pub id: String,
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub enabled: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Registry {
    #[serde(default)]
    pub custom: Vec<CustomAgent>,
    #[serde(default)]
    pub mcp: Vec<McpServer>,
}

/// One write at a time, so two quick changes can't lose each other.
static LOCK: Mutex<()> = Mutex::new(());

fn file(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("registered-commands.json"))
}

pub fn load(app: &AppHandle) -> Registry {
    file(app)
        .ok()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn update(app: &AppHandle, f: impl FnOnce(&mut Registry)) -> Result<Registry, String> {
    let _guard = LOCK.lock().unwrap();
    let mut r = load(app);
    f(&mut r);
    let path = file(app)?;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(path, serde_json::to_string_pretty(&r).unwrap_or_default()).map_err(|e| e.to_string())?;
    Ok(r)
}

/// Splits a command line into program and arguments, honoring double quotes.
pub fn split_command(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut quoted, mut any) = (false, false);
    for c in line.trim().chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

fn new_id(prefix: &str) -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{prefix}-{t:x}")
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

#[tauri::command]
pub fn registry_get(app: AppHandle) -> Registry {
    load(&app)
}

#[derive(Deserialize)]
pub struct NewAgent {
    label: String,
    command: String,
}

#[derive(Deserialize)]
pub struct NewMcp {
    name: String,
    /// The whole command line ("node server.js --stdio").
    command: String,
    #[serde(default)]
    env: BTreeMap<String, String>,
}

/// Registers agents and MCP servers together, after one confirmation; also how commands kept by
/// an older version are brought over. Returns None when the user declines.
#[tauri::command]
pub async fn registry_add(app: AppHandle, agents: Vec<NewAgent>, mcp: Vec<NewMcp>) -> Result<Option<Registry>, String> {
    let agents: Vec<_> = agents.into_iter().filter(|a| !a.label.trim().is_empty() && !split_command(&a.command).is_empty()).collect();
    let mcp: Vec<_> = mcp.into_iter().filter(|m| !m.name.trim().is_empty() && !split_command(&m.command).is_empty()).collect();
    if agents.is_empty() && mcp.is_empty() {
        return Err("등록할 명령이 없어요".into());
    }
    if mcp.iter().any(|m| m.env.keys().any(|k| k.is_empty() || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))) {
        return Err("환경 변수 이름은 영문, 숫자, _만 쓸 수 있어요".into());
    }
    let lines = agents
        .iter()
        .map(|a| format!("에이전트 {}: {}", a.label.trim(), a.command.trim()))
        .chain(mcp.iter().map(|m| {
            let env = m.env.keys().map(String::as_str).collect::<Vec<_>>().join(", ");
            let env = if env.is_empty() { String::new() } else { format!(" (환경 변수 {env})") };
            format!("MCP {}: {}{env}", m.name.trim(), m.command.trim())
        }))
        .collect();
    if !confirm(&app, lines).await? {
        return Ok(None);
    }
    update(&app, |r| {
        for a in agents {
            r.custom.push(CustomAgent { id: new_id("custom"), label: a.label.trim().into(), command: a.command.trim().into() });
        }
        for m in mcp {
            let mut parts = split_command(&m.command).into_iter();
            let command = parts.next().unwrap_or_default();
            r.mcp.push(McpServer { id: new_id("mcp"), name: m.name.trim().into(), command, args: parts.collect(), env: m.env, enabled: true });
        }
    })
    .map(Some)
}

/// Turning a server off or on runs nothing new, so it needs no confirmation.
#[tauri::command]
pub fn mcp_set_enabled(app: AppHandle, id: String, enabled: bool) -> Result<Registry, String> {
    update(&app, |r| r.mcp.iter_mut().filter(|m| m.id == id).for_each(|m| m.enabled = enabled))
}

#[tauri::command]
pub fn registry_remove(app: AppHandle, id: String) -> Result<Registry, String> {
    update(&app, |r| {
        r.custom.retain(|a| a.id != id);
        r.mcp.retain(|m| m.id != id);
    })
}

#[cfg(test)]
mod tests {
    use super::split_command;

    #[test]
    fn splits_command_lines() {
        assert_eq!(split_command("npx -y @x/y --acp"), ["npx", "-y", "@x/y", "--acp"]);
        assert_eq!(split_command(r#""C:\Program Files\x\x.exe" --stdio"#), [r"C:\Program Files\x\x.exe", "--stdio"]);
        assert_eq!(split_command(r#"node "" a"#), ["node", "", "a"]);
        assert!(split_command("   ").is_empty());
    }
}
