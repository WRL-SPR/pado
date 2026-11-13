//! Saved tasks, one JSON file per task under the data folder, grouped by open folder, so a task's
//! conversation, changes and worktree survive closing the app.
use std::path::{Path, PathBuf};

use crate::Host;
use crate::folders::{folder_dir, folder_key, legacy_folder_key};

fn dir(host: &dyn Host, root: &str) -> Result<PathBuf, String> {
    Ok(folder_dir(&host.data_dir()?.join("tasks"), root))
}

fn file(host: &dyn Host, root: &str, id: &str) -> Result<PathBuf, String> {
    if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(format!("잘못된 작업 id: {id}"));
    }
    Ok(dir(host, root)?.join(format!("{id}.json")))
}

/// Every saved task of the folder, as the JSON text it was saved with.
pub fn load(host: &dyn Host, root: &str) -> Result<Vec<String>, String> {
    // The tasks' snapshots move to the stable folder name now too, not on their next use: the old
    // name is std's DefaultHasher, which a Rust update may change, and then they'd be lost.
    let base = host.data_dir()?;
    folder_dir(&base.join("checkpoints"), root);
    let moved = move_worktrees(&base.join("worktrees"), root);
    let Ok(entries) = std::fs::read_dir(dir(host, root)?) else { return Ok(vec![]) };
    Ok(entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| {
            let text = std::fs::read_to_string(e.path()).ok()?;
            // Saved tasks name their worktree by full path (backslashes doubled in JSON).
            let Some((old, new)) = &moved else { return Some(text) };
            let (old, new) = (format!("\\\\{old}\\\\"), format!("\\\\{new}\\\\"));
            if !text.contains(&old) {
                return Some(text);
            }
            let text = text.replace(&old, &new);
            let _ = std::fs::write(e.path(), &text);
            Some(text)
        })
        .collect())
}

/// Moves this folder's task worktrees from the old folder name to the stable one, and lets git
/// fix its links both ways. Returns the old and new names when something moved.
fn move_worktrees(base: &Path, root: &str) -> Option<(String, String)> {
    let (old, new) = (legacy_folder_key(root), folder_key(root));
    let (from, to) = (base.join(&old), base.join(&new));
    if old == new || to.exists() || !from.is_dir() || std::fs::rename(&from, &to).is_err() {
        return None;
    }
    for copy in std::fs::read_dir(&to).into_iter().flatten().flatten() {
        if copy.path().join(".git").is_file() {
            let _ = crate::proc::hidden_command("git").arg("-C").arg(copy.path()).args(["worktree", "repair"]).output();
        }
    }
    Some((old, new))
}

/// Writes through a temporary file so a crash mid-write never leaves half a task.
pub fn save(host: &dyn Host, root: &str, id: &str, data: &str) -> Result<(), String> {
    let path = file(host, root, id)?;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

pub fn delete(host: &dyn Host, root: &str, id: &str) -> Result<(), String> {
    let path = file(host, root, id)?;
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DirHost;

    #[test]
    fn tasks_are_kept_per_folder() {
        let host = DirHost(std::env::temp_dir().join(format!("pado-core-tasks-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&host.0);
        assert!(load(&host, "C:\\repo").unwrap().is_empty());
        save(&host, "C:\\repo", "task-1", "{\"v\":1}").unwrap();
        save(&host, "C:\\other", "task-2", "{\"v\":2}").unwrap();
        // The same folder, however it is written.
        assert_eq!(load(&host, "c:\\REPO\\").unwrap(), ["{\"v\":1}"]);
        // An id can't reach outside the folder's own place.
        assert!(save(&host, "C:\\repo", "..\\x", "{}").is_err());
        delete(&host, "C:\\repo", "task-1").unwrap();
        delete(&host, "C:\\repo", "task-1").unwrap();
        assert!(load(&host, "C:\\repo").unwrap().is_empty());
        assert_eq!(load(&host, "C:\\other").unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&host.0);
    }
}
