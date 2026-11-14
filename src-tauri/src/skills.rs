use std::path::PathBuf;

/// Marks a skill folder Pado installed; only those may be removed from here.
const MARKER: &str = ".pado-skill.json";

/// The user-level skill folders the agents read (pado-core, `library::skill_roots`).
pub fn roots() -> Result<Vec<PathBuf>, String> {
    pado_core::library::skill_roots()
}

#[tauri::command]
pub fn skill_roots() -> Result<Vec<String>, String> {
    // Made here, so installing into a folder that didn't exist yet passes the write check.
    for root in roots()? {
        let _ = std::fs::create_dir_all(&root);
    }
    Ok(roots()?.into_iter().map(|p| p.to_string_lossy().into_owned()).collect())
}

/// The check a skill gets before it is installed or saved (pado-core, `skills::inspect`): the
/// same one the native app runs. `files` is each file's path and text; a binary's text is empty.
#[tauri::command]
pub fn skill_inspect(files: Vec<(String, String)>, license: Option<String>) -> Vec<pado_core::skills::Check> {
    pado_core::skills::inspect(&files, license.as_deref())
}

/// The rules for a skill from GitHub, shared with the native app (pado-core, `skills`): the page
/// does the fetching and asks here what an address means, which folders are skills, and which
/// files may be taken (the limits, and names that could not be written safely).
#[tauri::command]
pub fn skill_parse(address: String) -> Result<pado_core::skills::Address, String> {
    pado_core::skills::parse_github(&address)
}

fn tree(files: Vec<(String, u64)>) -> Vec<pado_core::skills::TreeFile> {
    files.into_iter().map(|(path, size)| pado_core::skills::TreeFile { path, size }).collect()
}

#[tauri::command]
pub fn skill_find(repo: String, commit: String, files: Vec<(String, u64)>, under: String) -> Vec<pado_core::skills::Found> {
    pado_core::skills::find(&repo, &commit, &tree(files), &under)
}

/// The files to fetch for one skill: (path in the repository, path in the skill).
#[tauri::command]
pub fn skill_plan(found: pado_core::skills::Found, files: Vec<(String, u64)>) -> Result<Vec<(String, String)>, String> {
    pado_core::skills::plan(&found, &tree(files))
}

/// Pado's suggested skills.
#[tauri::command]
pub fn skill_picks() -> Vec<pado_core::skills::Pick> {
    pado_core::skills::PICKS.to_vec()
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
