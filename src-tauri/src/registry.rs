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

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct McpServer {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// A remote server (streamable HTTP) instead of a program; then `headers` instead of `env`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub headers: BTreeMap<String, String>,
    /// The env variables (headers, for a remote server) whose values are kept in Windows Credential
    /// Manager rather than here. Read only when an agent starts; never sent to the page.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub secrets: Vec<String>,
    pub enabled: bool,
    /// Secret values Pado's own servers get at start (a token read just then); never stored.
    #[serde(skip)]
    pub given: Vec<(String, String)>,
}

impl McpServer {
    /// The secret values, read from Credential Manager (and any given at start). A missing one is
    /// left out (the server then starts without it and says so itself).
    pub fn secret_values(&self) -> Vec<(String, String)> {
        let stored = self.secrets.iter().filter_map(|k| secret::get(&self.id, k).map(|v| (k.clone(), v)));
        self.given.iter().cloned().chain(stored).collect()
    }
}

/// Windows Credential Manager (keychain or secret service elsewhere), one entry per value:
/// "Pado" / "mcp/<server id>/<name>".
pub mod secret {
    fn entry(id: &str, key: &str) -> Option<keyring::Entry> {
        keyring::Entry::new("Pado", &format!("mcp/{id}/{key}")).ok()
    }
    pub fn set(id: &str, key: &str, value: &str) -> Result<(), String> {
        entry(id, key).ok_or("자격 증명 관리자를 열지 못했어요")?.set_password(value).map_err(|e| format!("비밀값을 저장하지 못했어요: {e}"))
    }
    pub fn get(id: &str, key: &str) -> Option<String> {
        entry(id, key)?.get_password().ok()
    }
    pub fn delete(id: &str, key: &str) {
        if let Some(e) = entry(id, key) {
            let _ = e.delete_credential();
        }
    }
}

/// Env names that usually hold a credential; used to move values older versions kept in plain text.
fn looks_secret(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    ["KEY", "TOKEN", "SECRET", "PASSWORD", "PASSWD", "PAT", "AUTH", "CREDENTIAL"].iter().any(|w| n.split('_').any(|part| part == *w) || n.ends_with(w))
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

/// The page's view of the list. Credential-looking env values kept in plain text by older versions
/// are moved to Credential Manager on the way.
#[tauri::command]
pub fn registry_get(app: AppHandle) -> Registry {
    let r = load(&app);
    let plain = |m: &McpServer| m.env.iter().any(|(k, v)| looks_secret(k) && !v.is_empty());
    if !r.mcp.iter().any(plain) {
        return r;
    }
    update(&app, |r| {
        for m in &mut r.mcp {
            let moved: Vec<String> = m.env.iter().filter(|(k, v)| looks_secret(k) && !v.is_empty()).map(|(k, _)| k.clone()).collect();
            for k in moved {
                if secret::set(&m.id, &k, &m.env[&k]).is_ok() {
                    m.env.remove(&k);
                    m.secrets.push(k);
                }
            }
        }
    })
    .unwrap_or(r)
}

#[derive(Deserialize)]
pub struct NewAgent {
    label: String,
    command: String,
}

#[derive(Deserialize)]
pub struct NewMcp {
    name: String,
    /// The whole command line ("node server.js --stdio"); empty for a remote server.
    #[serde(default)]
    command: String,
    /// A remote (streamable HTTP) server's address.
    #[serde(default)]
    url: String,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    headers: BTreeMap<String, String>,
    /// Which of `env` (or `headers`) go to Credential Manager instead of the list.
    #[serde(default)]
    secrets: Vec<String>,
    /// A registered server whose stored secrets carry over (updating it to a newer version): a
    /// secret named here without a value takes that server's.
    #[serde(default)]
    secrets_from: Option<String>,
}

/// https anywhere, http only to this computer.
fn valid_url(url: &str) -> bool {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://").filter(|r| ["localhost", "127.0.0.1", "[::1]"].iter().any(|h| r.starts_with(h) && matches!(r[h.len()..].chars().next(), None | Some(':' | '/')))));
    rest.is_some_and(|r| !r.is_empty() && !r.starts_with('/') && !url.chars().any(|c| c.is_whitespace() || c.is_control()))
}

fn valid_header(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
}

/// Registers agents and MCP servers together, after one confirmation; also how commands kept by
/// an older version are brought over. Returns None when the user declines.
#[tauri::command]
pub async fn registry_add(app: AppHandle, agents: Vec<NewAgent>, mcp: Vec<NewMcp>) -> Result<Option<Registry>, String> {
    let agents: Vec<_> = agents.into_iter().filter(|a| !a.label.trim().is_empty() && !split_command(&a.command).is_empty()).collect();
    let mcp: Vec<_> = mcp
        .into_iter()
        .filter(|m| !m.name.trim().is_empty() && (!split_command(&m.command).is_empty() || !m.url.trim().is_empty()))
        .collect();
    if agents.is_empty() && mcp.is_empty() {
        return Err("등록할 명령이 없어요".into());
    }
    for m in &mcp {
        if m.env.keys().any(|k| k.is_empty() || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) {
            return Err("환경 변수 이름은 영문, 숫자, _만 쓸 수 있어요".into());
        }
        if !m.url.trim().is_empty() && !valid_url(m.url.trim()) {
            return Err("원격 MCP 주소는 https://로 시작해야 해요 (http는 이 컴퓨터만)".into());
        }
        if m.headers.keys().any(|k| !valid_header(k)) || m.headers.values().any(|v| v.contains(['\r', '\n'])) {
            return Err("헤더 이름은 영문, 숫자, -, _만 쓸 수 있어요".into());
        }
        let named = if m.url.trim().is_empty() { &m.env } else { &m.headers };
        if m.secrets.iter().any(|k| !named.contains_key(k)) {
            return Err("비밀값으로 고른 이름이 목록에 없어요".into());
        }
        if m.secrets.iter().any(|k| named[k].len() > 1200) {
            return Err("비밀값이 너무 길어요 (1200자까지)".into());
        }
    }
    let lines = agents
        .iter()
        .map(|a| format!("에이전트 {}: {}", a.label.trim(), a.command.trim()))
        .chain(mcp.iter().map(|m| {
            let remote = !m.url.trim().is_empty();
            let names = if remote { &m.headers } else { &m.env };
            let mut notes = Vec::new();
            let plain: Vec<_> = names.keys().filter(|k| !m.secrets.contains(k)).map(String::as_str).collect();
            if !plain.is_empty() {
                notes.push(format!("{} {}", if remote { "헤더" } else { "환경 변수" }, plain.join(", ")));
            }
            if !m.secrets.is_empty() {
                notes.push(format!("비밀값 {} → 자격 증명 관리자", m.secrets.join(", ")));
            }
            let notes = if notes.is_empty() { String::new() } else { format!(" ({})", notes.join(" · ")) };
            if remote {
                format!("원격 MCP {}: {}{notes}", m.name.trim(), m.url.trim())
            } else {
                format!("MCP {}: {}{notes}", m.name.trim(), m.command.trim())
            }
        }))
        .collect();
    if !confirm(&app, lines).await? {
        return Ok(None);
    }
    let mut servers = Vec::new();
    for mut m in mcp {
        let id = new_id("mcp");
        let remote = !m.url.trim().is_empty();
        let from = m.secrets_from.take();
        let named = if remote { &mut m.headers } else { &mut m.env };
        for k in &m.secrets {
            let value = named.remove(k).unwrap_or_default();
            let value = match (&from, value.is_empty()) {
                (Some(old), true) => secret::get(old, k).unwrap_or_default(),
                _ => value,
            };
            if !value.is_empty() {
                secret::set(&id, k, &value)?;
            }
        }
        let (command, args) = if remote {
            (String::new(), vec![])
        } else {
            let mut parts = split_command(&m.command).into_iter();
            (parts.next().unwrap_or_default(), parts.collect())
        };
        servers.push(McpServer {
            id,
            name: m.name.trim().into(),
            command,
            args,
            env: m.env,
            url: m.url.trim().into(),
            headers: m.headers,
            secrets: m.secrets,
            enabled: true,
            given: vec![],
        });
    }
    update(&app, |r| {
        for a in agents {
            r.custom.push(CustomAgent { id: new_id("custom"), label: a.label.trim().into(), command: a.command.trim().into() });
        }
        r.mcp.extend(servers);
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
        for m in r.mcp.iter().filter(|m| m.id == id) {
            m.secrets.iter().for_each(|k| secret::delete(&m.id, k));
        }
        r.mcp.retain(|m| m.id != id);
    })
}

#[cfg(test)]
mod tests {
    use super::{looks_secret, secret, split_command, valid_url};

    #[test]
    fn checks_remote_addresses() {
        assert!(valid_url("https://mcp.example.com/mcp"));
        assert!(valid_url("http://localhost:3000/mcp"));
        assert!(valid_url("http://127.0.0.1"));
        assert!(!valid_url("http://example.com/mcp"));
        assert!(!valid_url("http://localhost.evil.com/mcp"));
        assert!(!valid_url("https://"));
        assert!(!valid_url("https:///x"));
        assert!(!valid_url("https://a.com/x y"));
        assert!(!valid_url("file:///C:/x"));
    }

    #[test]
    fn spots_credential_names() {
        for n in ["GITHUB_TOKEN", "OPENAI_API_KEY", "DB_PASSWORD", "api_auth","GITHUB_PERSONAL_ACCESS_TOKEN", "APIKEY"] {
            assert!(looks_secret(n), "{n}");
        }
        for n in ["PATH", "DB_PATH", "LOG_LEVEL", "REGION", "MONKEY_MODE"] {
            assert!(!looks_secret(n), "{n}");
        }
    }

    #[test]
    fn keeps_secrets_in_credential_manager() {
        let id = format!("test-{}", std::process::id());
        secret::set(&id, "TOKEN", "abc").unwrap();
        assert_eq!(secret::get(&id, "TOKEN").as_deref(), Some("abc"));
        secret::delete(&id, "TOKEN");
        assert_eq!(secret::get(&id, "TOKEN"), None);
    }

    #[test]
    fn splits_command_lines() {
        assert_eq!(split_command("npx -y @x/y --acp"), ["npx", "-y", "@x/y", "--acp"]);
        assert_eq!(split_command(r#""C:\Program Files\x\x.exe" --stdio"#), [r"C:\Program Files\x\x.exe", "--stdio"]);
        assert_eq!(split_command(r#"node "" a"#), ["node", "", "a"]);
        assert!(split_command("   ").is_empty());
    }
}
