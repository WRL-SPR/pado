use std::path::PathBuf;

/// Marks a skill folder Pado installed; only those may be removed from here.
const MARKER: &str = ".pado-skill.json";

fn home() -> Result<PathBuf, String> {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .ok_or_else(|| "홈 폴더를 찾지 못했어요".into())
}

/// The user-level skill folders the agents read, in the order Pado installs to them.
pub fn roots() -> Result<Vec<PathBuf>, String> {
    let h = home()?;
    Ok(vec![
        // Codex, Gemini CLI and OpenCode.
        h.join(".agents").join("skills"),
        // Claude Code (OpenCode reads it too).
        h.join(".claude").join("skills"),
        // Antigravity CLI.
        h.join(".gemini").join("antigravity-cli").join("skills"),
    ])
}

#[tauri::command]
pub fn skill_roots() -> Result<Vec<String>, String> {
    // Made here, so installing into a folder that didn't exist yet passes the write check.
    for root in roots()? {
        let _ = std::fs::create_dir_all(&root);
    }
    Ok(roots()?.into_iter().map(|p| p.to_string_lossy().into_owned()).collect())
}

/// Removes one Pado-installed skill from every skill folder. Folders without Pado's marker
/// (installed by hand or by another tool) are left alone.
#[tauri::command]
pub fn skill_remove(name: String) -> Result<(), String> {
    if name.is_empty() || name.contains(['/', '\\', ':']) || name.contains("..") {
        return Err("잘못된 스킬 이름이에요".into());
    }
    for root in roots()? {
        let dir = root.join(&name);
        if dir.join(MARKER).is_file() {
            std::fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
    }
    Ok(())
}
