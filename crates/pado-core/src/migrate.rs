use std::path::{Path, PathBuf};

use crate::proc::hidden_command;

/// The data folder's name before the app identifier changed from the codename.
const OLD: &str = "dev.nuri.app";
const NEW: &str = "dev.pado.app";

/// Moves the old data folder (language servers, extensions, settings, saved tasks, task copies,
/// web storage) to the new identifier's place, once, before anything opens files in it.
pub fn data_folder() {
    let Some(base) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) else { return };
    let (old, new) = (base.join(OLD), base.join(NEW));
    if new.exists() || !old.is_dir() {
        return;
    }
    if let Err(e) = std::fs::rename(&old, &new) {
        eprintln!("데이터 폴더를 옮기지 못했어요 ({} → {}): {e}", old.display(), new.display());
        return;
    }
    rewrite_saved_tasks(&new.join("tasks"));
    repair_worktrees(&new.join("worktrees"));
}

/// Saved tasks name their task copies by full path.
fn rewrite_saved_tasks(dir: &Path) {
    for file in walk(dir).into_iter().filter(|p| p.extension().is_some_and(|e| e == "json")) {
        let Ok(text) = std::fs::read_to_string(&file) else { continue };
        // Paths are JSON strings, so their backslashes are doubled.
        let from = format!("\\\\{OLD}\\\\");
        if text.contains(&from) {
            let _ = std::fs::write(&file, text.replace(&from, &format!("\\\\{NEW}\\\\")));
        }
    }
}

/// Task copies are git worktrees; git keeps their location on both sides of the link.
fn repair_worktrees(dir: &Path) {
    let Ok(folders) = std::fs::read_dir(dir) else { return };
    for folder in folders.flatten() {
        let Ok(copies) = std::fs::read_dir(folder.path()) else { continue };
        for copy in copies.flatten().filter(|c| c.path().join(".git").is_file()) {
            let _ = hidden_command("git").arg("-C").arg(copy.path()).args(["worktree", "repair"]).output();
        }
    }
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            out.extend(walk(&path));
        } else {
            out.push(path);
        }
    }
    out
}
