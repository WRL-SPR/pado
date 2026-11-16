//! The language servers and tools Pado installs into its `servers` folder: which package each
//! one is, when each was last started, and taking one away again. Every one of them installs
//! again with a click, so one nobody has started for a while is worth offering to remove
//! (`storage::plan`); removing it is still the user's choice, because it stops working until then.
use crate::Host;
use crate::proc::hidden_command;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// A server Pado can install itself, and what it is made of on disk.
pub struct Installed {
    /// The id the shells use ("python", "typescript"…).
    pub id: &'static str,
    /// What `npm install` is given; empty for one that isn't an npm package.
    pub npm: &'static [&'static str],
    /// Its folder, relative to the servers folder.
    pub dir: &'static str,
}

/// Every server Pado installs. TypeScript 7 (the native Go compiler) has its own language server.
pub const INSTALLED: &[Installed] = &[
    Installed { id: "typescript", npm: &["typescript@7"], dir: "node_modules/typescript" },
    Installed { id: "eslint", npm: &["vscode-langservers-extracted@4"], dir: "node_modules/vscode-langservers-extracted" },
    Installed { id: "tailwind", npm: &["@tailwindcss/language-server"], dir: "node_modules/@tailwindcss/language-server" },
    Installed { id: "python", npm: &["basedpyright"], dir: "node_modules/basedpyright" },
    Installed { id: "csharp", npm: &[], dir: "csharp-ls" },
];

/// The version of the GitHub MCP server Pado installs; any other version in its folder is left
/// from an earlier Pado.
pub const GITHUB_MCP_VERSION: &str = "2.0.3";

/// A server not started for this many days may be offered for removal.
pub const UNUSED_DAYS: u64 = 30;

pub fn dir(host: &dyn Host) -> Result<PathBuf, String> {
    Ok(host.data_dir()?.join("servers"))
}

/// The npm packages for a server Pado installs, when it is one.
pub fn npm_packages(id: &str) -> Option<&'static [&'static str]> {
    INSTALLED.iter().find(|s| s.id == id && !s.npm.is_empty()).map(|s| s.npm)
}

/// The server a language's launch belongs to ("typescriptreact" is TypeScript's).
pub fn of_language(language: &str) -> Option<&'static str> {
    Some(match language {
        "typescript" | "typescriptreact" | "javascript" | "javascriptreact" => "typescript",
        "python" => "python",
        _ => return None,
    })
}

/// When each server was last started, in ms since 1970, and since when this has been written
/// down (`_since`): a server with no time of its own was not started since then.
fn used_file(servers: &Path) -> PathBuf {
    servers.join("used.json")
}

pub fn used(servers: &Path) -> BTreeMap<String, u64> {
    std::fs::read_to_string(used_file(servers)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Writes down that a server was just started. Quietly does nothing when it can't.
pub fn note_used(servers: &Path, id: &str, now_ms: u64) {
    if !INSTALLED.iter().any(|s| s.id == id) {
        return;
    }
    let mut all = used(servers);
    all.entry("_since".into()).or_insert(now_ms);
    all.insert(id.into(), now_ms);
    if std::fs::create_dir_all(servers).is_ok() {
        let _ = std::fs::write(used_file(servers), serde_json::to_string_pretty(&all).unwrap_or_default());
    }
}

/// The installed servers nobody started in the last [`UNUSED_DAYS`], as of `now_ms`. Only once
/// starts have been written down for that long: before, a server may have been in use without it.
pub fn unused(servers: &Path, now_ms: u64) -> Vec<&'static Installed> {
    let all = used(servers);
    let window = UNUSED_DAYS * 24 * 3600 * 1000;
    let Some(since) = all.get("_since").copied() else { return vec![] };
    let last = |id: &str| all.get(id).copied().unwrap_or(since);
    INSTALLED.iter().filter(|s| servers.join(s.dir).is_dir() && now_ms.saturating_sub(last(s.id)) > window).collect()
}

/// Takes a server away: an npm one through npm (so its dependencies and the folder's package list
/// go with it), the others by deleting their folder.
pub fn remove(servers: &Path, id: &str) -> Result<(), String> {
    let server = INSTALLED.iter().find(|s| s.id == id).ok_or("알 수 없는 언어 서버예요")?;
    if server.npm.is_empty() {
        return std::fs::remove_dir_all(servers.join(server.dir)).map_err(|e| e.to_string());
    }
    // The package's name, without the version it was installed at.
    let names: Vec<String> = server.npm.iter().map(|p| match p.rfind('@') { Some(at) if at > 0 => p[..at].to_string(), _ => p.to_string() }).collect();
    let mut cmd = if cfg!(windows) {
        let mut c = hidden_command("cmd");
        c.args(["/C", "npm"]);
        c
    } else {
        hidden_command("npm")
    };
    let out = cmd.current_dir(servers).args(["uninstall", "--no-fund", "--no-audit"]).args(&names).output().map_err(|e| format!("npm을 실행하지 못했어요: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().chars().take(300).collect());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_nobody_started_for_a_month_is_found() {
        let dir = std::env::temp_dir().join(format!("pado-servers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for s in ["node_modules/basedpyright", "node_modules/typescript", "csharp-ls"] {
            std::fs::create_dir_all(dir.join(s)).unwrap();
        }
        let day = 24 * 3600 * 1000;
        let start = 1_000 * day;
        // Nothing written down yet: nothing is offered, however old the folders are.
        assert!(unused(&dir, start + 365 * day).is_empty());
        note_used(&dir, "python", start);
        note_used(&dir, "unknown", start);
        assert!(!used(&dir).contains_key("unknown"));
        // Within the month: all in use, as far as Pado knows.
        assert!(unused(&dir, start + 10 * day).is_empty());
        note_used(&dir, "typescript", start + 20 * day);
        // Past it: Python was started a month and more ago, C# never since starts were written
        // down; TypeScript recently. Tailwind isn't installed.
        let ids: Vec<&str> = unused(&dir, start + 40 * day).iter().map(|s| s.id).collect();
        assert_eq!(ids, ["python", "csharp"]);
        // A folder server goes by deleting it.
        remove(&dir, "csharp").unwrap();
        assert!(!dir.join("csharp-ls").exists());
        assert_eq!(npm_packages("python"), Some(&["basedpyright"][..]));
        assert_eq!((of_language("typescriptreact"), of_language("rust")), (Some("typescript"), None));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
