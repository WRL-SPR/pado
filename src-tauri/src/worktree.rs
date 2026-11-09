//! A separate working copy per task (git worktree), so an agent can work without touching the
//! open folder. Worktrees live in the app's data folder and start detached at the folder's latest
//! commit, so no branches pile up in the project. Applying copies the task's result into the open
//! folder as uncommitted changes.
use serde::Serialize;
use std::io::Write;
use std::process::{Output, Stdio};
use tauri::{AppHandle, Manager, State};

use crate::fs::{check_place, in_copies, Workspaces};

use crate::checkpoint::{folder_key, legacy_folder_key};

/// Names temporary merge folders apart when several applies run at once.
static MERGE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
use crate::lsp::hidden_command;

#[derive(Serialize)]
pub struct Worktree {
    /// The worktree itself (a copy of the whole repository).
    path: String,
    /// Where the agent works: the open folder's place inside the worktree.
    cwd: String,
    base: String,
}

#[derive(Serialize)]
pub struct Applied {
    /// Files the task changed, relative to the folder.
    files: Vec<String>,
    /// Files that already differed in the folder and now hold conflict markers.
    conflicts: Vec<String>,
    /// Where the next apply starts from, so a later turn brings only its own changes.
    base: String,
}

/// Merges the task's version of one file into the folder's version, both changed since `base`.
/// Returns false when the result holds conflict markers, or when the file was added or deleted on
/// one side (then the folder's file is left as it was).
fn merge_file(root: &str, path: &str, base: &str, file: &str) -> Result<bool, String> {
    let ours_path = std::path::Path::new(root).join(file);
    let original = git(path, &["show", &format!("{base}:{file}")], None)?;
    let (Ok(ours), Ok(theirs), true) = (
        std::fs::read(&ours_path),
        std::fs::read(std::path::Path::new(path).join(file)),
        original.status.success(),
    ) else {
        return Ok(false);
    };
    // Only text merges; line endings may differ between checkouts, so merge with LF and give the
    // result the folder file's own line endings.
    let text = |b: &[u8]| String::from_utf8(b.to_vec()).ok().map(|s| s.replace("\r\n", "\n"));
    let (Some(o), Some(b), Some(t)) = (text(&ours), text(&original.stdout), text(&theirs)) else {
        return Ok(false);
    };
    let seq = MERGE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("pado-merge-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let names = ["ours", "base", "theirs"].map(|n| dir.join(n));
    for (p, s) in names.iter().zip([&o, &b, &t]) {
        std::fs::write(p, s).map_err(|e| e.to_string())?;
    }
    let [po, pb, pt] = names.each_ref().map(|p| p.to_string_lossy().into_owned());
    // The exit code counts the conflicts (up to 127; errors are negative, i.e. 255 here); the
    // merged text, with markers, comes on stdout.
    let merged = git(root, &["merge-file", "-p", "-L", "내 폴더", "-L", "원래", "-L", "에이전트", &po, &pb, &pt], None);
    let _ = std::fs::remove_dir_all(&dir);
    let merged = merged?;
    let Some(code) = merged.status.code().filter(|c| (0..128).contains(c)) else {
        return Err(String::from_utf8_lossy(&merged.stderr).trim().to_string());
    };
    let mut result = String::from_utf8_lossy(&merged.stdout).into_owned();
    if ours.windows(2).any(|w| w == b"\r\n") {
        result = result.replace('\n', "\r\n");
    }
    std::fs::write(&ours_path, result).map_err(|e| e.to_string())?;
    Ok(code == 0)
}

/// Records the applied state inside the worktree (a detached commit, no branch).
fn mark_applied(path: &str) -> Result<String, String> {
    ok(git(path, &["-c", "user.name=Pado", "-c", "user.email=pado@localhost", "commit", "--quiet", "--no-verify", "-m", "Pado: 원래 폴더에 적용함"], None)?)?;
    ok(git(path, &["rev-parse", "HEAD"], None)?)
}

pub(crate) fn git(dir: &str, args: &[&str], input: Option<&[u8]>) -> Result<Output, String> {
    let mut child = hidden_command("git")
        .args(["-C", dir])
        .args(args)
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("git을 실행하지 못했어요: {e}"))?;
    if let (Some(data), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin.write_all(data).map_err(|e| e.to_string())?;
    }
    child.wait_with_output().map_err(|e| e.to_string())
}

fn ok(out: Output) -> Result<String, String> {
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// One of the tasks' own copies, never any other folder (removing deletes it).
fn copy(app: &AppHandle, path: &str) -> Result<(), String> {
    if in_copies(app, path) {
        Ok(())
    } else {
        Err(format!("작업 복사본이 아니에요: {path}"))
    }
}

fn lines(s: &str) -> Vec<String> {
    s.lines().filter(|l| !l.is_empty()).map(String::from).collect()
}

/// Whether the folder is a git repository with at least one commit to start from.
#[tauri::command]
pub async fn worktree_supported(app: AppHandle, state: State<'_, Workspaces>, root: String) -> Result<bool, String> {
    check_place(&app, &state, &root)?;
    Ok(tauri::async_runtime::spawn_blocking(move || git(&root, &["rev-parse", "--verify", "--quiet", "HEAD"], None).map(|o| o.status.success()).unwrap_or(false))
        .await
        .unwrap_or(false))
}

#[tauri::command]
pub async fn worktree_create(app: AppHandle, state: State<'_, Workspaces>, root: String, name: String) -> Result<Worktree, String> {
    check_place(&app, &state, &root)?;
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(format!("잘못된 작업 공간 이름: {name}"));
    }
    tauri::async_runtime::spawn_blocking(move || {
        let base = ok(git(&root, &["rev-parse", "HEAD"], None)?)?;
        let dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("worktrees").join(folder_key(&root)).join(&name);
        let path = dir.to_string_lossy().into_owned();
        // The open folder may be a subfolder of the repository.
        let prefix = ok(git(&root, &["rev-parse", "--show-prefix"], None)?)?;
        ok(git(&root, &["worktree", "add", "--detach", "--quiet", &path, &base], None)?)?;
        let cwd = dir.join(prefix.trim_end_matches('/')).to_string_lossy().into_owned();
        Ok(Worktree { path, cwd: cwd.trim_end_matches(['\\', '/']).to_string(), base })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Brings everything the task changed since `base` into the open folder, without committing.
#[tauri::command]
pub async fn worktree_apply(app: AppHandle, state: State<'_, Workspaces>, root: String, path: String, base: String) -> Result<Applied, String> {
    check_place(&app, &state, &root)?;
    copy(&app, &path)?;
    tauri::async_runtime::spawn_blocking(move || {
        // Patch paths are relative to the repository's top folder.
        let root = ok(git(&root, &["rev-parse", "--show-toplevel"], None)?)?;
        ok(git(&path, &["add", "--all"], None)?)?;
        let files = lines(&ok(git(&path, &["diff", "--cached", "--name-only", &base], None)?)?);
        if files.is_empty() {
            return Ok(Applied { files, conflicts: vec![], base });
        }
        let patch = git(&path, &["diff", "--cached", "--binary", &base], None)?;
        if !patch.status.success() {
            return Err(String::from_utf8_lossy(&patch.stderr).trim().to_string());
        }
        // A clean apply leaves the index alone; only when the folder moved on do we need a merge.
        if git(&root, &["apply", "--whitespace=nowarn", "-"], Some(&patch.stdout))?.status.success() {
            return Ok(Applied { files, conflicts: vec![], base: mark_applied(&path)? });
        }
        // File by file: patch what still applies, three-way merge the rest. (`apply --3way` would
        // refuse files with uncommitted changes, which is exactly the state after an earlier apply.)
        let mut conflicts = vec![];
        for file in &files {
            // --include takes a pattern: escape the characters that would make the name one.
            let mut literal = String::new();
            for c in file.chars() {
                if "*?[\\".contains(c) {
                    literal.push('\\');
                }
                literal.push(c);
            }
            let one = git(&root, &["apply", "--whitespace=nowarn", &format!("--include={literal}"), "-"], Some(&patch.stdout))?;
            if !one.status.success() && !merge_file(&root, &path, &base, file)? {
                conflicts.push(file.clone());
            }
        }
        Ok(Applied { files, conflicts, base: mark_applied(&path)? })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Worktrees of this folder left from an earlier run (tasks only live while the app runs). Ones
/// with nothing unapplied are deleted; the rest are returned so their work can still be kept.
#[tauri::command]
pub async fn worktree_leftovers(app: AppHandle, state: State<'_, Workspaces>, root: String, owned: Vec<String>) -> Result<Vec<Worktree>, String> {
    check_place(&app, &state, &root)?;
    tauri::async_runtime::spawn_blocking(move || {
        let base = app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("worktrees");
        // Opening the folder moves worktrees to the new folder name (taskstore.rs); one that was
        // in use then is still under the name earlier versions used, so look there too.
        let mut keys = vec![folder_key(&root), legacy_folder_key(&root)];
        keys.dedup();
        let entries = keys.iter().filter_map(|k| std::fs::read_dir(base.join(k)).ok()).flatten();
        // The open folder's place in the repository, so a kept task works where it did before.
        let prefix = ok(git(&root, &["rev-parse", "--show-prefix"], None)?).unwrap_or_default();
        let mut kept = vec![];
        for entry in entries.flatten() {
            let path = entry.path().to_string_lossy().into_owned();
            // Saved tasks still use these.
            if owned.iter().any(|o| o.eq_ignore_ascii_case(&path)) {
                continue;
            }
            let changed = git(&path, &["status", "--porcelain"], None).ok().filter(|o| o.status.success()).map(|o| !o.stdout.is_empty());
            match changed {
                Some(true) => {
                    let base = ok(git(&path, &["rev-parse", "HEAD"], None)?)?;
                    let cwd = entry.path().join(prefix.trim_end_matches('/')).to_string_lossy().into_owned();
                    kept.push(Worktree { cwd: cwd.trim_end_matches(['\\', '/']).to_string(), path, base });
                }
                // Clean, or no longer a working copy at all.
                _ => {
                    crate::checkpoint::forget(&app, &path);
                    let _ = git(&root, &["worktree", "remove", "--force", &path], None);
                    let _ = std::fs::remove_dir_all(&path);
                }
            }
        }
        let _ = git(&root, &["worktree", "prune"], None);
        Ok(kept)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Files changed in the worktree since its last apply, i.e. what deleting it would lose.
#[tauri::command]
pub async fn worktree_unapplied(app: AppHandle, path: String) -> Result<Vec<String>, String> {
    copy(&app, &path)?;
    tauri::async_runtime::spawn_blocking(move || {
        // -z: names unquoted, and a rename's old name as the next entry. Not through `ok`, which
        // would trim the leading space of the first status (" M file").
        let out = git(&path, &["status", "--porcelain", "-z", "--untracked-files=all"], None)?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let mut entries = text.split('\0').filter(|e| !e.is_empty());
        let mut files = vec![];
        while let Some(e) = entries.next() {
            if e.len() <= 3 {
                continue;
            }
            files.push(e[3..].to_string());
            if e.starts_with(['R', 'C']) {
                entries.next();
            }
        }
        Ok(files)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Deletes a worktree and the snapshots taken in it (`cwd`: where its agent worked).
#[tauri::command]
pub async fn worktree_remove(app: AppHandle, state: State<'_, Workspaces>, root: String, path: String, cwd: Option<String>) -> Result<(), String> {
    check_place(&app, &state, &root)?;
    // It deletes the folder, so only ever one of the tasks' copies.
    copy(&app, &path)?;
    tauri::async_runtime::spawn_blocking(move || remove_copy(&app, &root, &path, cwd.as_deref())).await.map_err(|e| e.to_string())?
}

/// Deletes a task's copy and its snapshots. Blocking; callers have checked both folders.
pub fn remove_copy(app: &AppHandle, root: &str, path: &str, cwd: Option<&str>) -> Result<(), String> {
    crate::checkpoint::forget(app, path);
    if let Some(cwd) = cwd {
        crate::checkpoint::forget(app, cwd);
    }
    // git may unregister the worktree and still fail to delete a folder that is in use.
    let _ = git(root, &["worktree", "remove", "--force", path], None);
    if std::path::Path::new(path).exists() {
        std::fs::remove_dir_all(path).map_err(|e| e.to_string())?;
    }
    let _ = git(root, &["worktree", "prune"], None);
    Ok(())
}
