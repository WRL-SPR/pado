//! The commands the user registered: their own ACP agents and the MCP servers handed to every
//! agent. Kept in Pado's data folder and added only after the user confirms the exact command in
//! a dialog of the system's own, so nothing can slip in a program to run.
//!
//! This module does not ask. [`add_confirmed`] is called by a shell after its own confirmation of
//! the lines [`check_new`] gives it to show.
use crate::Host;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// How many agents and servers the list keeps; past it a new one is refused until one is removed.
pub const MAX_ENTRIES: usize = 64;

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
    /// Manager rather than here. Read only when an agent starts; never sent to a screen.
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
    /// What it runs or where it is, in a line, for a list.
    pub fn summary(&self) -> String {
        if self.url.is_empty() { std::iter::once(self.command.as_str()).chain(self.args.iter().map(String::as_str)).collect::<Vec<_>>().join(" ") } else { self.url.clone() }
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
pub fn looks_secret(name: &str) -> bool {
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

fn file(host: &dyn Host) -> Result<PathBuf, String> {
    Ok(host.data_dir()?.join("registered-commands.json"))
}

pub fn load(host: &dyn Host) -> Registry {
    file(host).ok().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

pub fn update(host: &dyn Host, f: impl FnOnce(&mut Registry)) -> Result<Registry, String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut r = load(host);
    f(&mut r);
    let path = file(host)?;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    // Written whole and moved into place, so a crash can't leave half a list.
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&r).unwrap_or_default()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    Ok(r)
}

/// The list as a screen sees it. Credential-looking env values kept in plain text by older
/// versions are moved to Credential Manager on the way.
pub fn get(host: &dyn Host) -> Registry {
    let r = load(host);
    let plain = |m: &McpServer| m.env.iter().any(|(k, v)| looks_secret(k) && !v.is_empty());
    if !r.mcp.iter().any(plain) {
        return r;
    }
    update(host, |r| {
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
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{prefix}-{t:x}{:x}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

#[derive(Clone, Default, Deserialize)]
pub struct NewAgent {
    pub label: String,
    pub command: String,
}

#[derive(Clone, Default, Deserialize)]
pub struct NewMcp {
    pub name: String,
    /// The whole command line ("node server.js --stdio"); empty for a remote server.
    #[serde(default)]
    pub command: String,
    /// A remote (streamable HTTP) server's address.
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// Which of `env` (or `headers`) go to Credential Manager instead of the list.
    #[serde(default)]
    pub secrets: Vec<String>,
    /// A registered server whose stored secrets carry over (updating it to a newer version): a
    /// secret named here without a value takes that server's.
    #[serde(default)]
    pub secrets_from: Option<String>,
}

/// https anywhere, http only to this computer.
pub fn valid_url(url: &str) -> bool {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://").filter(|r| ["localhost", "127.0.0.1", "[::1]"].iter().any(|h| r.starts_with(h) && matches!(r[h.len()..].chars().next(), None | Some(':' | '/')))));
    rest.is_some_and(|r| !r.is_empty() && !r.starts_with('/') && !url.chars().any(|c| c.is_whitespace() || c.is_control()))
}

fn valid_header(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
}

/// What the user is about to register, checked, with the lines a confirmation must show them:
/// the exact commands, and which values go to Credential Manager.
pub fn check_new(agents: Vec<NewAgent>, mcp: Vec<NewMcp>) -> Result<(Vec<NewAgent>, Vec<NewMcp>, Vec<String>), String> {
    let agents: Vec<_> = agents.into_iter().filter(|a| !a.label.trim().is_empty() && !split_command(&a.command).is_empty()).collect();
    let mcp: Vec<_> = mcp.into_iter().filter(|m| !m.name.trim().is_empty() && (!split_command(&m.command).is_empty() || !m.url.trim().is_empty())).collect();
    if agents.is_empty() && mcp.is_empty() {
        return Err("등록할 명령이 없어요".into());
    }
    if agents.iter().any(|a| a.label.chars().count() > 80 || a.command.len() > 2000) || mcp.iter().any(|m| m.name.chars().count() > 80 || m.command.len() > 2000 || m.url.len() > 2000 || m.env.len() > 32 || m.headers.len() > 32) {
        return Err("이름은 80자, 명령과 주소는 2,000바이트, 변수는 32개까지예요".into());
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
            if remote { format!("원격 MCP {}: {}{notes}", m.name.trim(), m.url.trim()) } else { format!("MCP {}: {}{notes}", m.name.trim(), m.command.trim()) }
        }))
        .collect();
    Ok((agents, mcp, lines))
}

/// Registers what [`check_new`] passed. **The caller has already had the user confirm its lines
/// in a dialog of the system's own**: this function does not ask.
pub fn add_confirmed(host: &dyn Host, agents: Vec<NewAgent>, mcp: Vec<NewMcp>) -> Result<Registry, String> {
    let now = load(host);
    if now.custom.len() + agents.len() > MAX_ENTRIES || now.mcp.len() + mcp.len() > MAX_ENTRIES {
        return Err(format!("에이전트와 MCP 서버는 각각 {MAX_ENTRIES}개까지 등록해요. 쓰지 않는 것을 지워 주세요"));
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
        servers.push(McpServer { id, name: m.name.trim().into(), command, args, env: m.env, url: m.url.trim().into(), headers: m.headers, secrets: m.secrets, enabled: true, given: vec![] });
    }
    update(host, |r| {
        for a in agents {
            r.custom.push(CustomAgent { id: new_id("custom"), label: a.label.trim().into(), command: a.command.trim().into() });
        }
        r.mcp.extend(servers);
    })
}

/// Turning a server off or on runs nothing the user hasn't confirmed, so it needs no asking.
pub fn set_enabled(host: &dyn Host, id: &str, enabled: bool) -> Result<Registry, String> {
    update(host, |r| r.mcp.iter_mut().filter(|m| m.id == id).for_each(|m| m.enabled = enabled))
}

pub fn remove(host: &dyn Host, id: &str) -> Result<Registry, String> {
    update(host, |r| {
        r.custom.retain(|a| a.id != id);
        for m in r.mcp.iter().filter(|m| m.id == id) {
            m.secrets.iter().for_each(|k| secret::delete(&m.id, k));
        }
        r.mcp.retain(|m| m.id != id);
    })
}

/// The registered servers that are on and have something to run or reach.
pub fn enabled(host: &dyn Host) -> Vec<McpServer> {
    load(host).mcp.into_iter().filter(|m| m.enabled && !(m.command.is_empty() && m.url.is_empty())).collect()
}

/// Each server under a key every agent accepts (letters, digits, - and _), made unique. A server
/// the agent starts itself is told not to run programs from its folder (`cmd /c npx` would take
/// the repository's npx.cmd): agents give their MCP servers only some of their own variables.
pub fn keyed(list: Vec<McpServer>) -> Vec<(String, McpServer)> {
    let mut used = std::collections::HashSet::new();
    list.into_iter()
        .map(|mut s| {
            if cfg!(windows) && s.url.is_empty() {
                s.env.entry(crate::proc::NO_CWD_LOOKUP.into()).or_insert_with(|| "1".into());
            }
            let base: String = s.name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
            let base = match base.trim_matches('_') {
                "" => s.id.clone(),
                b => b.to_string(),
            };
            let mut key = base.clone();
            let mut n = 2;
            while !used.insert(key.clone()) {
                key = format!("{base}_{n}");
                n += 1;
            }
            (key, s)
        })
        .collect()
}

/// The agent process's variable that carries one secret, unique per server.
pub fn secret_var(key: &str, name: &str) -> String {
    let clean = |s: &str| s.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' }).collect::<String>();
    format!("PADO_MCP_{}__{}", clean(key), clean(name))
}

/// The servers as Claude Code's `mcpServers` object, and the variables to set on its process.
/// Secrets stay out of the object: it names `${PADO_MCP_…}`, which Claude Code fills from its own
/// environment.
pub fn claude_config(servers: Vec<(String, McpServer)>) -> (serde_json::Map<String, serde_json::Value>, Vec<(String, String)>) {
    let mut env = Vec::new();
    let mut config = serde_json::Map::new();
    for (k, s) in servers {
        let mut values = if s.url.is_empty() { s.env.clone() } else { s.headers.clone() };
        for (name, value) in s.secret_values() {
            let var = secret_var(&k, &name);
            values.insert(name, format!("${{{var}}}"));
            env.push((var, value));
        }
        let entry = if s.url.is_empty() { json!({ "command": s.command, "args": s.args, "env": values }) } else { json!({ "type": "http", "url": s.url, "headers": values }) };
        config.insert(k, entry);
    }
    (config, env)
}

/// The servers as an ACP conversation takes them (session/new, session/load). These go over the
/// agent's stdin, so secret values are put in as they are. Remote servers are marked, so they
/// can be left out for an agent that can't use them.
pub fn acp_servers(servers: Vec<(String, McpServer)>) -> serde_json::Value {
    servers
        .into_iter()
        .map(|(key, s)| {
            let mut values = if s.url.is_empty() { s.env.clone() } else { s.headers.clone() };
            values.extend(s.secret_values());
            let pairs: Vec<_> = values.iter().map(|(name, value)| json!({ "name": name, "value": value })).collect();
            if s.url.is_empty() { json!({ "name": key, "command": s.command, "args": s.args, "env": pairs }) } else { json!({ "type": "http", "name": key, "url": s.url, "headers": pairs }) }
        })
        .collect()
}

/// A TOML string for a Codex -c override. Codex runs through a .cmd shim on Windows, where cmd.exe
/// strips double quotes, so literal (single-quoted) strings are used whenever the value allows it.
pub fn toml(v: &str) -> String {
    if v.contains(['\'', '\r', '\n']) { serde_json::to_string(v).unwrap_or_default() } else { format!("'{v}'") }
}

/// The servers as Codex config overrides, and the variables to set on its process. Secrets are
/// not put on its command line (anyone on the computer can read that): Codex is told which of its
/// own environment variables to pass on.
pub fn codex_args(servers: Vec<(String, McpServer)>) -> (Vec<String>, Vec<(String, String)>) {
    let mut out = Vec::new();
    let mut env = Vec::new();
    for (key, s) in servers {
        let secrets = s.secret_values();
        if s.url.is_empty() {
            out.extend(["-c".into(), format!("mcp_servers.{key}.command={}", toml(&s.command))]);
            out.extend(["-c".into(), format!("mcp_servers.{key}.args=[{}]", s.args.iter().map(|a| toml(a)).collect::<Vec<_>>().join(","))]);
            for (k, v) in &s.env {
                out.extend(["-c".into(), format!("mcp_servers.{key}.env.{k}={}", toml(v))]);
            }
            // Passed on under their own names, which is how Codex forwards them.
            if !secrets.is_empty() {
                out.extend(["-c".into(), format!("mcp_servers.{key}.env_vars=[{}]", secrets.iter().map(|(k, _)| toml(k)).collect::<Vec<_>>().join(","))]);
                env.extend(secrets);
            }
        } else {
            out.extend(["-c".into(), format!("mcp_servers.{key}.url={}", toml(&s.url))]);
            for (h, v) in &s.headers {
                out.extend(["-c".into(), format!("mcp_servers.{key}.http_headers.{h}={}", toml(v))]);
            }
            for (h, v) in secrets {
                let var = secret_var(&key, &h);
                out.extend(["-c".into(), format!("mcp_servers.{key}.env_http_headers.{h}={}", toml(&var))]);
                env.push((var, v));
            }
        }
        // Pado runs Codex with approval "never" (it can't be asked mid-run), which otherwise
        // refuses every MCP tool call. These servers are Pado's own or ones the user confirmed
        // when registering them, so their tools may run.
        out.extend(["-c".into(), format!("mcp_servers.{key}.default_tools_approval_mode='approve'")]);
    }
    (out, env)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DirHost;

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
        for n in ["GITHUB_TOKEN", "OPENAI_API_KEY", "DB_PASSWORD", "api_auth", "GITHUB_PERSONAL_ACCESS_TOKEN", "APIKEY"] {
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

    #[test]
    fn a_confirmed_server_is_kept_switched_and_handed_to_both_agents() {
        let host = DirHost(std::env::temp_dir().join(format!("pado-registry-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&host.0);
        // What a confirmation shows: the command as it will run, and nothing for what isn't a command.
        let new = NewMcp { name: "docs lookup".into(), command: "npx -y \"@x/docs server\"".into(), env: [("LOG_LEVEL".to_string(), "warn".to_string())].into(), ..Default::default() };
        let (agents, mcp, lines) = check_new(vec![], vec![new, NewMcp { name: "  ".into(), command: "x".into(), ..Default::default() }]).unwrap();
        assert_eq!(lines, ["MCP docs lookup: npx -y \"@x/docs server\" (환경 변수 LOG_LEVEL)"]);
        assert!(check_new(vec![], vec![NewMcp { name: "r".into(), url: "http://example.com".into(), ..Default::default() }]).is_err());
        assert!(check_new(vec![], vec![]).is_err());
        let r = add_confirmed(&host, agents, mcp).unwrap();
        let id = r.mcp[0].id.clone();
        assert!(r.mcp.len() == 1 && r.mcp[0].enabled && r.mcp[0].command == "npx" && r.mcp[0].args == ["-y", "@x/docs server"]);
        assert_eq!(r.mcp[0].summary(), "npx -y @x/docs server");
        // Off: still listed, no longer handed out. On again: back.
        assert!(set_enabled(&host, &id, false).unwrap().mcp.len() == 1 && enabled(&host).is_empty());
        set_enabled(&host, &id, true).unwrap();
        // The key is one every agent takes, and stays apart from Pado's own "chart".
        let servers = keyed(std::iter::once(McpServer { name: "chart".into(), ..Default::default() }).chain(enabled(&host)).chain(std::iter::once(McpServer { id: "x".into(), name: "chart".into(), command: "c".into(), enabled: true, ..Default::default() })).collect());
        assert_eq!(servers.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(), ["chart", "docs_lookup", "chart_2"]);
        let (config, env) = claude_config(servers[1..2].to_vec());
        let vars = if cfg!(windows) { json!({ "LOG_LEVEL": "warn", "NoDefaultCurrentDirectoryInExePath": "1" }) } else { json!({ "LOG_LEVEL": "warn" }) };
        assert_eq!(config["docs_lookup"], json!({ "command": "npx", "args": ["-y", "@x/docs server"], "env": vars }));
        assert!(env.is_empty());
        let (args, _) = codex_args(servers[1..2].to_vec());
        assert!(args.contains(&"mcp_servers.docs_lookup.command='npx'".to_string()) && args.contains(&"mcp_servers.docs_lookup.args=['-y','@x/docs server']".to_string()) && args.contains(&"mcp_servers.docs_lookup.default_tools_approval_mode='approve'".to_string()));
        assert_eq!(secret_var("my-server", "X-Api-Key"), "PADO_MCP_MY_SERVER__X_API_KEY");
        // Removed: gone from the list. The list stops at its limit.
        assert!(remove(&host, &id).unwrap().mcp.is_empty());
        let many: Vec<NewMcp> = (0..MAX_ENTRIES + 1).map(|n| NewMcp { name: format!("s{n}"), command: "x".into(), ..Default::default() }).collect();
        assert!(add_confirmed(&host, vec![], many).is_err() && load(&host).mcp.is_empty());
        let _ = std::fs::remove_dir_all(&host.0);
    }
}
