//! Snapshots of the open folder, taken in a private git repository that lives in the app's data
//! folder (never inside the project, and whether or not the project uses git). A snapshot before
//! each agent turn and a diff after it catch every file the agent changed, including edits made
//! through shell commands that no tool event reports.
//!
//! Everything here runs git and waits for it, and `restore` deletes files: the shell calls these
//! off its UI thread, and only for a folder `places::check_place` allowed.
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::process::Output;
use std::sync::Mutex;

use crate::Host;
use crate::folders::folder_dir;
use crate::proc::hidden_command;

/// One snapshot at a time: they share the index of the private repository.
static LOCK: Mutex<()> = Mutex::new(());

/// Big generated folders that would make every snapshot slow; projects usually ignore them too.
const EXCLUDE: &str = "node_modules/\ntarget/\ndist/\nbuild/\n.next/\n.venv/\nvenv/\n__pycache__/\n.gradle/\n.idea/\n*.log\n";

/// Whether a path (relative, forward or back slashes) is one [`EXCLUDE`] leaves out of every
/// snapshot, so other counts of a folder's changes can leave it out the same way.
pub fn excluded(path: &str) -> bool {
    let parts: Vec<&str> = path.split(['/', '\\']).filter(|p| !p.is_empty()).collect();
    EXCLUDE.lines().any(|rule| match (rule.strip_suffix('/'), rule.strip_prefix('*')) {
        // A folder: any folder on the way down by that name.
        (Some(dir), _) => parts.iter().rev().skip(1).any(|p| *p == dir),
        (None, Some(ending)) => parts.last().is_some_and(|name| name.ends_with(ending)),
        _ => parts.last() == Some(&rule),
    })
}

#[derive(Serialize, Debug, PartialEq)]
pub struct FileChange {
    /// Relative to the folder, with forward slashes.
    pub path: String,
    /// "A" added, "M" modified, "D" deleted.
    pub status: String,
}

/// Deletes a folder's snapshots, for a folder that is going away (a task's worktree).
pub fn forget(host: &dyn Host, root: &str) {
    if let Ok(dir) = repo_dir(host, root) {
        let _ = std::fs::remove_dir_all(dir);
    }
}

fn repo_dir(host: &dyn Host, root: &str) -> Result<PathBuf, String> {
    let base = host.data_dir()?;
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

fn snapshot(host: &dyn Host, root: &str) -> Result<String, String> {
    let repo = repo_dir(host, root)?;
    let _guard = LOCK.lock().unwrap();
    ensure_repo(&repo, root)?;
    git(&repo, root, &["add", "--all", "--ignore-errors", "."])?;
    let out = git(&repo, root, &["write-tree"])?;
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Records the folder as it is now and returns the snapshot id.
pub fn take(host: &dyn Host, root: &str) -> Result<String, String> {
    let tree = snapshot(host, root)?;
    let _guard = LOCK.lock().unwrap();
    pin(&repo_dir(host, root)?, root, &tree);
    Ok(tree)
}

/// Files that differ between the snapshot `from` and the folder as it is now.
pub fn diff(host: &dyn Host, root: &str, from: &str) -> Result<Vec<FileChange>, String> {
    let to = snapshot(host, root)?;
    let repo = repo_dir(host, root)?;
    let out = git(&repo, root, &["diff-tree", "-r", "-z", "--no-renames", "--name-status", from, &to])?;
    let text = String::from_utf8_lossy(&out.stdout);
    let parts: Vec<&str> = text.split('\0').filter(|s| !s.is_empty()).collect();
    Ok(parts
        .chunks(2)
        .filter(|c| c.len() == 2)
        .map(|c| FileChange { status: c[0][..1].to_string(), path: c[1].to_string() })
        .collect())
}

/// A file's text in a snapshot; None when it is not UTF-8 text (it then cannot be shown or put back).
pub fn read(host: &dyn Host, root: &str, tree: &str, path: &str) -> Result<Option<String>, String> {
    let repo = repo_dir(host, root)?;
    let out = git(&repo, root, &["cat-file", "blob", &format!("{tree}:{path}")])?;
    Ok(String::from_utf8(out.stdout).ok())
}

/// Keeps a snapshot out of git's garbage collection, so it can still be restored much later.
fn pin(repo: &Path, root: &str, tree: &str) {
    let _ = git(repo, root, &["update-ref", &format!("refs/pado/{tree}"), tree]);
}

#[derive(Serialize)]
pub struct Restored {
    /// The folder as it was just before the restore, so the restore itself can be undone.
    pub undo: String,
    /// Files written or deleted, relative to the folder.
    pub files: Vec<String>,
}

/// Puts the folder back to the snapshot `tree`: files written since are deleted, changed ones get
/// their old bytes back. Ignored and excluded files (node_modules, build output) are left alone.
pub fn restore(host: &dyn Host, root: &str, tree: &str) -> Result<Restored, String> {
    let undo = snapshot(host, root)?;
    let repo = repo_dir(host, root)?;
    let _guard = LOCK.lock().unwrap();
    pin(&repo, root, &undo);
    let out = git(&repo, root, &["diff-tree", "-r", "-z", "--no-renames", "--name-status", &undo, tree])?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let parts: Vec<&str> = text.split('\0').filter(|s| !s.is_empty()).collect();
    let mut files = Vec::new();
    for c in parts.chunks(2).filter(|c| c.len() == 2) {
        let (status, rel) = (&c[0][..1], c[1]);
        let path = Path::new(root).join(rel);
        if status == "D" {
            // In the folder now, not in the snapshot: the file was created after it.
            std::fs::remove_file(&path).map_err(|e| format!("{rel}: {e}"))?;
        } else {
            let blob = git(&repo, root, &["cat-file", "blob", &format!("{tree}:{rel}")])?;
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| format!("{rel}: {e}"))?;
            }
            std::fs::write(&path, blob.stdout).map_err(|e| format!("{rel}: {e}"))?;
        }
        files.push(rel.to_string());
    }
    Ok(Restored { undo, files })
}

/// Files that differ between two snapshots: what a turn changed, when the folder was recorded
/// both as it began and as it ended.
pub fn between(host: &dyn Host, root: &str, from: &str, to: &str) -> Result<Vec<FileChange>, String> {
    let repo = repo_dir(host, root)?;
    let out = git(&repo, root, &["diff-tree", "-r", "-z", "--no-renames", "--name-status", from, to])?;
    let text = String::from_utf8_lossy(&out.stdout);
    let parts: Vec<&str> = text.split('\0').filter(|s| !s.is_empty()).collect();
    Ok(parts.chunks(2).filter(|c| c.len() == 2).map(|c| FileChange { status: c[0][..1].to_string(), path: c[1].to_string() }).collect())
}

/// A path relative to the folder, as a file to put back is named: inside it, with forward slashes.
fn clean(rel: &str) -> Result<String, String> {
    let rel = rel.replace('\\', "/");
    if rel.is_empty() || rel.starts_with('/') || rel.contains(':') || rel.split('/').any(|part| part.is_empty() || part == "." || part == ".." || part == ".git") {
        return Err("폴더 안의 파일만 되돌릴 수 있어요".into());
    }
    Ok(rel)
}

/// One file as the snapshot `tree` has it: its old bytes, or gone when the snapshot didn't have it.
fn put_back(repo: &Path, root: &str, tree: &str, rel: &str) -> Result<(), String> {
    let path = Path::new(root).join(&rel);
    let blob = git(&repo, root, &["cat-file", "blob", &format!("{tree}:{rel}")]);
    match blob {
        Ok(blob) if blob.status.success() => {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir).map_err(|e| format!("{rel}: {e}"))?;
            }
            std::fs::write(&path, blob.stdout).map_err(|e| format!("{rel}: {e}"))?;
        }
        // Not in the snapshot: the file was made after it.
        _ => {
            if path.is_file() {
                std::fs::remove_file(&path).map_err(|e| format!("{rel}: {e}"))?;
            }
        }
    }
    Ok(())
}

/// Puts these files, and no others, back to how the snapshot `tree` has them. One snapshot of
/// the folder as it was just before is returned with them, so the whole step can be taken back.
pub fn restore_files(host: &dyn Host, root: &str, tree: &str, rels: &[String]) -> Result<Restored, String> {
    let rels = rels.iter().map(|rel| clean(rel)).collect::<Result<Vec<_>, _>>()?;
    let undo = snapshot(host, root)?;
    let repo = repo_dir(host, root)?;
    let _guard = LOCK.lock().unwrap();
    pin(&repo, root, &undo);
    for rel in &rels {
        put_back(&repo, root, tree, rel)?;
    }
    Ok(Restored { undo, files: rels })
}

/// Puts one file back to how the snapshot `tree` has it: its old bytes, or gone when the snapshot
/// didn't have it. `rel` is relative to the folder. Returns a snapshot of the folder as it was
/// just before, so this can be taken back (with this same function).
pub fn restore_file(host: &dyn Host, root: &str, tree: &str, rel: &str) -> Result<String, String> {
    let rel = clean(rel)?;
    let undo = snapshot(host, root)?;
    let repo = repo_dir(host, root)?;
    let _guard = LOCK.lock().unwrap();
    pin(&repo, root, &undo);
    put_back(&repo, root, tree, &rel)?;
    Ok(undo)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DirHost;

    /// The generated files a snapshot leaves out are told by the same rule elsewhere.
    #[test]
    fn generated_files_are_told_by_the_snapshot_rule() {
        assert!(excluded("src/__pycache__/calc.cpython-312.pyc"));
        assert!(excluded("node_modules\\a\\index.js"));
        assert!(excluded("web/build/app.js"));
        assert!(excluded("run.log"));
        assert!(!excluded("src/calc.py"));
        assert!(!excluded("build.rs"));
        assert!(!excluded("src/build"));
        assert!(!excluded("logs/today.txt"));
    }

    /// What a turn changed is told from what changed after it, and only the turn's files go back.
    #[test]
    fn a_turn_is_told_from_what_came_after_it() {
        let base = std::env::temp_dir().join(format!("pado-core-checkpoint-after-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let host = DirHost(base.join("data"));
        let folder = base.join("project");
        std::fs::create_dir_all(&folder).unwrap();
        let root = folder.to_string_lossy().into_owned();
        let write = |rel: &str, text: &str| std::fs::write(folder.join(rel), text).unwrap();
        let text = |rel: &str| std::fs::read_to_string(folder.join(rel)).ok();
        write("agent.txt", "before");
        write("mine.txt", "before");
        let began = take(&host, &root).unwrap();
        write("agent.txt", "the turn");
        write("made.txt", "the turn");
        let ended = take(&host, &root).unwrap();
        // Afterwards the user writes: a file of their own, and on top of one the turn changed.
        write("mine.txt", "the user");
        write("made.txt", "the turn, then the user");
        let mut own: Vec<String> = between(&host, &root, &began, &ended).unwrap().into_iter().map(|c| c.path).collect();
        own.sort();
        assert_eq!(own, ["agent.txt", "made.txt"]);
        let mut later: Vec<String> = diff(&host, &root, &ended).unwrap().into_iter().map(|c| c.path).collect();
        later.sort();
        assert_eq!(later, ["made.txt", "mine.txt"]);
        // Only the turn's files go back; the user's own file stays.
        let back = restore_files(&host, &root, &began, &own).unwrap();
        assert_eq!((text("agent.txt").as_deref(), text("made.txt"), text("mine.txt").as_deref()), (Some("before"), None, Some("the user")));
        // And the step can be taken back whole.
        restore(&host, &root, &back.undo).unwrap();
        assert_eq!((text("agent.txt").as_deref(), text("made.txt").as_deref(), text("mine.txt").as_deref()), (Some("the turn"), Some("the turn, then the user"), Some("the user")));
        assert!(restore_files(&host, &root, &began, &["../out.txt".to_string()]).is_err());
        assert_eq!(text("agent.txt").as_deref(), Some("the turn"), "nothing is touched when a name is refused");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A turn as Pado sees it: snapshot, changes of every kind, the diff, then back and forth.
    #[test]
    fn a_turn_is_found_restored_and_brought_back() {
        let base = std::env::temp_dir().join(format!("pado-core-checkpoint-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let host = DirHost(base.join("data"));
        let folder = base.join("project");
        std::fs::create_dir_all(folder.join("src")).unwrap();
        std::fs::create_dir_all(folder.join("node_modules")).unwrap();
        let root = folder.to_string_lossy().into_owned();
        let write = |rel: &str, text: &str| std::fs::write(folder.join(rel), text).unwrap();
        let text = |rel: &str| std::fs::read_to_string(folder.join(rel)).ok();
        write("src/keep.txt", "그대로\r\n");
        write("src/edit.txt", "처음");
        write("gone.txt", "지워질 파일");

        let before = take(&host, &root).unwrap();
        write("src/edit.txt", "고침");
        write("new.txt", "새 파일");
        write("node_modules/big.js", "무시되는 폴더");
        std::fs::remove_file(folder.join("gone.txt")).unwrap();

        let mut changed = diff(&host, &root, &before).unwrap();
        changed.sort_by(|a, b| a.path.cmp(&b.path));
        let pairs: Vec<(&str, &str)> = changed.iter().map(|c| (c.status.as_str(), c.path.as_str())).collect();
        assert_eq!(pairs, [("D", "gone.txt"), ("A", "new.txt"), ("M", "src/edit.txt")]);
        assert_eq!(read(&host, &root, &before, "src/edit.txt").unwrap().as_deref(), Some("처음"));

        let back = restore(&host, &root, &before).unwrap();
        assert_eq!(back.files.len(), 3);
        assert_eq!((text("src/edit.txt").as_deref(), text("gone.txt").as_deref(), text("new.txt")), (Some("처음"), Some("지워질 파일"), None));
        assert_eq!(text("src/keep.txt").as_deref(), Some("그대로\r\n"), "line endings untouched");
        assert!(folder.join("node_modules/big.js").is_file(), "excluded folders are left alone");
        assert!(!folder.join(".git").exists(), "nothing is written into the project");

        // The restore itself can be taken back.
        restore(&host, &root, &back.undo).unwrap();
        assert_eq!((text("src/edit.txt").as_deref(), text("gone.txt"), text("new.txt").as_deref()), (Some("고침"), None, Some("새 파일")));

        // One file at a time: a changed one gets its old text, a new one goes, a deleted one comes
        // back; the others stay as they are, and each step can be taken back.
        let undo = restore_file(&host, &root, &before, "src\\edit.txt").unwrap();
        assert_eq!((text("src/edit.txt").as_deref(), text("new.txt").as_deref(), text("gone.txt")), (Some("처음"), Some("새 파일"), None));
        restore_file(&host, &root, &undo, "src/edit.txt").unwrap();
        assert_eq!(text("src/edit.txt").as_deref(), Some("고침"));
        let undo = restore_file(&host, &root, &before, "new.txt").unwrap();
        assert_eq!(text("new.txt"), None);
        restore_file(&host, &root, &undo, "new.txt").unwrap();
        assert_eq!(text("new.txt").as_deref(), Some("새 파일"));
        restore_file(&host, &root, &before, "gone.txt").unwrap();
        assert_eq!(text("gone.txt").as_deref(), Some("지워질 파일"));
        std::fs::remove_file(folder.join("gone.txt")).unwrap();
        for bad in ["../outside.txt", "/abs.txt", "C:/x.txt", ".git/config", "src//x", ""] {
            assert!(restore_file(&host, &root, &before, bad).is_err(), "{bad}");
        }

        forget(&host, &root);
        assert!(take(&host, &root).is_ok(), "a forgotten folder starts over");
        let _ = std::fs::remove_dir_all(&base);
    }
}
