//! Snapshots of the open folder, taken in a private git repository that lives in the app's data
//! folder (never inside the project, and whether or not the project uses git). A snapshot before
//! each agent turn and a diff after it catch every file the agent changed, including edits made
//! through shell commands that no tool event reports.
use serde::Serialize;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

use crate::lsp::hidden_command;

/// One snapshot at a time: they share the index of the private repository.
static LOCK: Mutex<()> = Mutex::new(());

/// Big generated folders that would make every snapshot slow; projects usually ignore them too.
const EXCLUDE: &str = "node_modules/\ntarget/\ndist/\nbuild/\n.next/\n.venv/\nvenv/\n__pycache__/\n.gradle/\n.idea/\n*.log\n";

#[derive(Serialize)]
pub struct FileChange {
    /// Relative to the folder, with forward slashes.
    path: String,
    /// "A" added, "M" modified, "D" deleted.
    status: String,
}

/// A short stable name for a folder, used to keep per-folder data in the app's data folder.
/// FNV-1a, because std's DefaultHasher may hash differently after a Rust update.
pub fn folder_key(root: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in root.trim_end_matches(['\\', '/']).to_lowercase().bytes() {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// The name earlier versions used (DefaultHasher), to find data they left.
pub fn legacy_folder_key(root: &str) -> String {
    let mut h = DefaultHasher::new();
    root.trim_end_matches(['\\', '/']).to_lowercase().hash(&mut h);
    format!("{:016x}", h.finish())
}

/// `base/<folder key>`. Data an earlier version kept under the legacy name moves there first.
pub fn folder_dir(base: &Path, root: &str) -> PathBuf {
    let dir = base.join(folder_key(root));
    let old = base.join(legacy_folder_key(root));
    if !dir.exists() && old.is_dir() {
        let _ = std::fs::rename(&old, &dir);
    }
    dir
}

/// Deletes a folder's snapshots, for a folder that is going away (a task's worktree).
pub fn forget(app: &AppHandle, root: &str) {
    if let Ok(dir) = repo_dir(app, root) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

fn repo_dir(app: &AppHandle, root: &str) -> Result<PathBuf, String> {
    let base = app.path().app_local_data_dir().map_err(|e| e.to_string())?;
    Ok(folder_dir(&base.join("checkpoints"), root))
}

fn git(repo: &Path, root: &str, args: &[&str]) -> Result<Output, String> {
    let out = hidden_command("git")
        .arg(format!("--git-dir={}", repo.display()))
        .arg(format!("--work-tree={root}"))
        .args(["-c", "core.autocrlf=false", "-c", "core.safecrlf=false", "-c", "core.longpaths=true", "-c", "core.fsmonitor=false"])
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|e| format!("git을 실행하지 못했어요: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(out)
}

fn ensure_repo(repo: &Path, root: &str) -> Result<(), String> {
    if !repo.join("HEAD").is_file() {
        std::fs::create_dir_all(repo).map_err(|e| e.to_string())?;
        git(repo, root, &["init", "--quiet"])?;
    }
    // The project's own local excludes count too, alongside its .gitignore files.
    let own = std::fs::read_to_string(Path::new(root).join(".git").join("info").join("exclude")).unwrap_or_default();
    std::fs::create_dir_all(repo.join("info")).map_err(|e| e.to_string())?;
    std::fs::write(repo.join("info").join("exclude"), format!("{EXCLUDE}{own}")).map_err(|e| e.to_string())
}

fn snapshot(app: &AppHandle, root: &str) -> Result<String, String> {
    let repo = repo_dir(app, root)?;
    let _guard = LOCK.lock().unwrap();
    ensure_repo(&repo, root)?;
    git(&repo, root, &["add", "--all", "--ignore-errors", "."])?;
    let out = git(&repo, root, &["write-tree"])?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Records the folder as it is now and returns the snapshot id.
#[tauri::command]
pub async fn checkpoint_take(app: AppHandle, state: tauri::State<'_, crate::fs::Workspaces>, root: String) -> Result<String, String> {
    crate::fs::check_place(&app, &state, &root)?;
    tauri::async_runtime::spawn_blocking(move || {
        let tree = snapshot(&app, &root)?;
        let _guard = LOCK.lock().unwrap();
        pin(&repo_dir(&app, &root)?, &root, &tree);
        Ok(tree)
    })
        .await
        .map_err(|e| e.to_string())?
}

/// Files that differ between the snapshot `from` and the folder as it is now.
#[tauri::command]
pub async fn checkpoint_diff(app: AppHandle, state: tauri::State<'_, crate::fs::Workspaces>, root: String, from: String) -> Result<Vec<FileChange>, String> {
    crate::fs::check_place(&app, &state, &root)?;
    tauri::async_runtime::spawn_blocking(move || {
        let to = snapshot(&app, &root)?;
        let repo = repo_dir(&app, &root)?;
        let out = git(&repo, &root, &["diff-tree", "-r", "-z", "--no-renames", "--name-status", &from, &to])?;
        let text = String::from_utf8_lossy(&out.stdout);
        let parts: Vec<&str> = text.split('\0').filter(|s| !s.is_empty()).collect();
        Ok(parts
            .chunks(2)
            .filter(|c| c.len() == 2)
            .map(|c| FileChange { status: c[0][..1].to_string(), path: c[1].to_string() })
            .collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A file's text in a snapshot; None when it is not UTF-8 text (it then cannot be shown or put back).
#[tauri::command]
pub async fn checkpoint_read(app: AppHandle, state: tauri::State<'_, crate::fs::Workspaces>, root: String, tree: String, path: String) -> Result<Option<String>, String> {
    crate::fs::check_place(&app, &state, &root)?;
    tauri::async_runtime::spawn_blocking(move || {
        let repo = repo_dir(&app, &root)?;
        let out = git(&repo, &root, &["cat-file", "blob", &format!("{tree}:{path}")])?;
        Ok(String::from_utf8(out.stdout).ok())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Keeps a snapshot out of git's garbage collection, so it can still be restored much later.
fn pin(repo: &Path, root: &str, tree: &str) {
    let _ = git(repo, root, &["update-ref", &format!("refs/pado/{tree}"), tree]);
}

#[derive(Serialize)]
pub struct Restored {
    /// The folder as it was just before the restore, so the restore itself can be undone.
    undo: String,
    /// Files written or deleted, relative to the folder.
    files: Vec<String>,
}

/// Puts the folder back to the snapshot `tree`: files written since are deleted, changed ones get
/// their old bytes back. Ignored and excluded files (node_modules, build output) are left alone.
#[tauri::command]
pub async fn checkpoint_restore(app: AppHandle, state: tauri::State<'_, crate::fs::Workspaces>, root: String, tree: String) -> Result<Restored, String> {
    crate::fs::check_place(&app, &state, &root)?;
    tauri::async_runtime::spawn_blocking(move || {
        let undo = snapshot(&app, &root)?;
        let repo = repo_dir(&app, &root)?;
        let _guard = LOCK.lock().unwrap();
        pin(&repo, &root, &undo);
        let out = git(&repo, &root, &["diff-tree", "-r", "-z", "--no-renames", "--name-status", &undo, &tree])?;
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let parts: Vec<&str> = text.split('\0').filter(|s| !s.is_empty()).collect();
        let mut files = Vec::new();
        for c in parts.chunks(2).filter(|c| c.len() == 2) {
            let (status, rel) = (&c[0][..1], c[1]);
            let path = Path::new(&root).join(rel);
            if status == "D" {
                // In the folder now, not in the snapshot: the file was created after it.
                std::fs::remove_file(&path).map_err(|e| format!("{rel}: {e}"))?;
            } else {
                let blob = git(&repo, &root, &["cat-file", "blob", &format!("{tree}:{rel}")])?;
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| format!("{rel}: {e}"))?;
                }
                std::fs::write(&path, blob.stdout).map_err(|e| format!("{rel}: {e}"))?;
            }
            files.push(rel.to_string());
        }
        Ok(Restored { undo, files })
    })
    .await
    .map_err(|e| e.to_string())?
}
