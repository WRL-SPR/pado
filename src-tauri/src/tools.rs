//! The external programs the app runs for its own features, one command per purpose. The page
//! can't run an arbitrary program through these: each takes only checked values, and paths,
//! versions and checksums are fixed here. (Agents, MCP servers and language servers are started
//! by id in agent.rs and lsp.rs; only the terminal runs whatever the user types, see pty.rs.)
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

use crate::lsp::hidden_command;

#[derive(Serialize)]
pub struct Output {
    pub success: bool,
    pub output: String,
}

pub fn run(cmd: &mut std::process::Command) -> Result<Output, String> {
    let out = cmd.output().map_err(|e| format!("실행 실패: {e}"))?;
    Ok(Output {
        success: out.status.success(),
        output: format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)),
    })
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

fn data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path().app_local_data_dir().map_err(|e| e.to_string())
}

#[derive(Serialize)]
pub struct Dirs {
    home: String,
    app_data: String,
    local_app_data: String,
    program_files: String,
}

/// The user's standard folders (home, %APPDATA%, %LOCALAPPDATA%, Program Files).
#[tauri::command]
pub fn env_dirs() -> Dirs {
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    Dirs {
        home: std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_default(),
        app_data: var("APPDATA"),
        local_app_data: var("LOCALAPPDATA"),
        program_files: var("ProgramFiles"),
    }
}

/// Opens a web page in the user's own browser (a repository from the marketplace, say). https
/// only: nothing local, no other scheme that could start a program.
#[tauri::command]
pub fn open_link(app: AppHandle, url: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let parsed: tauri::Url = url.parse().map_err(|_| "주소가 올바르지 않아요".to_string())?;
    if parsed.scheme() != "https" || parsed.host_str().is_none_or(|h| h.ends_with(".localhost") || h == "localhost") {
        return Err("https 웹 주소만 열 수 있어요".into());
    }
    app.opener().open_url(parsed.as_str(), None::<&str>).map_err(|e| e.to_string())
}

/// Whether a program is on PATH (the PATH Windows has now, so a fresh install counts).
#[tauri::command]
pub async fn tool_exists(name: String) -> Result<bool, String> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
        return Err("잘못된 프로그램 이름".into());
    }
    blocking(move || Ok(hidden_command("where").arg(&name).output().map(|o| o.status.success()).unwrap_or(false))).await
}

/// The providers OpenCode holds a sign-in for, by name only (never the tokens).
#[tauri::command]
pub async fn opencode_auth_list(installed: bool) -> Result<Output, String> {
    blocking(move || {
        if installed {
            run(hidden_command("opencode").args(["auth", "list"]))
        } else {
            run(hidden_command("cmd").args(["/C", "npx", "-y", "opencode-ai", "auth", "list"]))
        }
    })
    .await
}

/// The folder a clone of `url` goes in: its last part, as one plain folder name. Anything else
/// (a `\` in the URL, which Windows reads as a separator, `..`) is refused, so the clone can't land
/// outside the picked folder, which would then be trusted.
fn repo_name(url: &str) -> Option<String> {
    let name = url.trim_end_matches('/').trim_end_matches(".git").rsplit(['/', ':']).next()?;
    let plain = name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    (plain && !name.trim_matches('.').is_empty()).then(|| name.to_string())
}

/// Clones a repository into `parent` (a folder picked in the folder dialog); returns the new
/// folder, which may then be opened.
#[tauri::command]
pub async fn git_clone(app: AppHandle, url: String, parent: String) -> Result<String, String> {
    if !crate::fs::is_trusted(&app, &parent) {
        return Err("받을 위치는 폴더 열기 창에서 골라 주세요".into());
    }
    let ok_url = (url.starts_with("https://") || url.starts_with("git@"))
        && !url.chars().any(|c| c.is_whitespace() || c.is_control());
    if !ok_url {
        return Err("https:// 또는 git@ 주소만 받을 수 있어요".into());
    }
    let name = repo_name(&url).ok_or("저장소 이름을 알 수 없어요")?;
    let parent = PathBuf::from(parent);
    if !parent.is_dir() {
        return Err("받을 위치가 폴더가 아니에요".into());
    }
    blocking(move || {
        // `--` so a URL can never be read as an option.
        let out = run(hidden_command("git").current_dir(&parent).args(["clone", "--", &url, &name]))?;
        if !out.success {
            return Err(out.output.trim().lines().last().unwrap_or("git clone 실패").to_string());
        }
        let path = parent.join(&name).to_string_lossy().into_owned();
        crate::fs::trust(&app, &path)?;
        Ok(path)
    })
    .await
}

// The code map (Codebase Memory MCP): one pinned, checksum-checked release.
const CODEMAP_VERSION: &str = "0.12.1";
const CODEMAP_ZIP: &str = "https://github.com/DeusData/codebase-memory-mcp/releases/download/v0.12.1/codebase-memory-mcp-windows-amd64.zip";
const CODEMAP_SHA256: &str = "4e4e0f16b45233af5c757a1fcbe3c3b16e9056375b1fbe2ce020b6de75dedcc0";

fn codemap_paths(app: &AppHandle) -> Result<(PathBuf, PathBuf, PathBuf), String> {
    let base = data_dir(app)?;
    let dir = base.join("servers").join("codebase-memory").join(format!("v{CODEMAP_VERSION}"));
    Ok((dir.clone(), dir.join("codebase-memory-mcp.exe"), base.join("codemap")))
}

#[derive(Serialize)]
pub struct Codemap {
    exe: String,
    cache: String,
    installed: bool,
}

/// The code map's MCP server, once installed: the same program, reading the index Pado builds.
pub fn codemap_server(app: &AppHandle) -> Result<crate::registry::McpServer, String> {
    let (_, exe, cache) = codemap_paths(app)?;
    if !exe.is_file() {
        return Err("코드 지도가 설치되지 않았어요".into());
    }
    Ok(crate::registry::McpServer {
        id: "pado-codemap".into(),
        name: "codemap".into(),
        command: exe.to_string_lossy().into_owned(),
        args: vec![],
        env: [("CBM_CACHE_DIR".to_string(), cache.to_string_lossy().into_owned())].into(),
        enabled: true,
        ..Default::default()
    })
}

/// Where the code map program and its index live, and whether it is installed.
#[tauri::command]
pub fn codemap_paths_info(app: AppHandle) -> Result<Codemap, String> {
    let (_, exe, cache) = codemap_paths(&app)?;
    Ok(Codemap { installed: exe.is_file(), exe: exe.to_string_lossy().into_owned(), cache: cache.to_string_lossy().into_owned() })
}

/// Downloads the pinned release, refuses it unless its SHA-256 matches, and unpacks it.
#[tauri::command]
pub async fn codemap_install(app: AppHandle) -> Result<(), String> {
    let (dir, _, _) = codemap_paths(&app)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let dir = dir.to_string_lossy().replace('\'', "''");
    let script = [
        "$ErrorActionPreference = 'Stop'".to_string(),
        // Started from PowerShell 7, Windows PowerShell inherits its module path and can't load its
        // own Get-FileHash or Expand-Archive; the machine-wide path is Windows PowerShell's own.
        "$env:PSModulePath = [Environment]::GetEnvironmentVariable('PSModulePath', 'Machine')".to_string(),
        format!("$zip = Join-Path '{dir}' 'cbm.zip'"),
        format!("Invoke-WebRequest '{CODEMAP_ZIP}' -OutFile $zip -UseBasicParsing"),
        format!("if ((Get-FileHash $zip -Algorithm SHA256).Hash.ToLower() -ne '{CODEMAP_SHA256}') {{ Remove-Item $zip; throw 'checksum mismatch' }}"),
        format!("Expand-Archive $zip -DestinationPath '{dir}' -Force"),
        "Remove-Item $zip".to_string(),
    ]
    .join("; ");
    let out = blocking(move || run(hidden_command("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &script]))).await?;
    if out.success {
        Ok(())
    } else {
        let tail: String = out.output.trim().chars().rev().take(600).collect::<Vec<_>>().into_iter().rev().collect();
        Err(format!("설치 실패: {tail}"))
    }
}

/// Indexes (or refreshes) a folder into the code map.
#[tauri::command]
pub async fn codemap_index(app: AppHandle, root: String) -> Result<Output, String> {
    let (_, exe, cache) = codemap_paths(&app)?;
    if !exe.is_file() {
        return Err("코드 지도가 설치되지 않았어요".into());
    }
    if !Path::new(&root).is_dir() {
        return Err("폴더가 아니에요".into());
    }
    let arg = serde_json::json!({ "repo_path": root }).to_string();
    blocking(move || run(hidden_command(&exe.to_string_lossy()).current_dir(&root).env("CBM_CACHE_DIR", &cache).args(["cli", "--quiet", "index_repository", &arg]))).await
}

#[cfg(test)]
mod tests {
    use super::repo_name;

    #[test]
    fn repo_names() {
        assert_eq!(repo_name("https://github.com/a/pado.git").as_deref(), Some("pado"));
        assert_eq!(repo_name("https://github.com/a/my-repo_1.js/").as_deref(), Some("my-repo_1.js"));
        assert_eq!(repo_name("git@github.com:a/pado.git").as_deref(), Some("pado"));
        assert_eq!(repo_name(r"https://evil.example/x\..\..\target"), None);
        assert_eq!(repo_name("https://evil.example/.."), None);
        assert_eq!(repo_name("https://evil.example/..."), None);
        assert_eq!(repo_name("https://evil.example/a%5C..%5Cb"), None);
    }
}
