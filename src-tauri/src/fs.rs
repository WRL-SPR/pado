use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;
use tauri::ipc::{InvokeBody, Request, Response};
use tauri::{AppHandle, Manager, State};

#[derive(Serialize)]
pub struct DirEntry {
    name: String,
    path: String,
    is_dir: bool,
}

/// Lists one directory level, folders first, then files, each sorted by name.
#[tauri::command]
pub fn read_dir(path: String) -> Result<Vec<DirEntry>, String> {
    let mut entries: Vec<DirEntry> = std::fs::read_dir(&path)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok())
        .map(|e| {
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            DirEntry {
                name: e.file_name().to_string_lossy().into_owned(),
                path: e.path().to_string_lossy().into_owned(),
                is_dir,
            }
        })
        .collect();
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(entries)
}

#[derive(Serialize)]
pub struct Stat {
    is_dir: bool,
    size: u64,
    mtime: u64,
    ctime: u64,
}

fn millis(t: std::io::Result<std::time::SystemTime>) -> u64 {
    t.ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Errors start with `ENOENT:` when the path does not exist, so the webview can tell it apart.
#[tauri::command]
pub fn stat(path: String) -> Result<Stat, String> {
    let m = std::fs::metadata(&path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("ENOENT: {path}"),
        _ => e.to_string(),
    })?;
    Ok(Stat {
        is_dir: m.is_dir(),
        size: m.len(),
        mtime: millis(m.modified()),
        ctime: millis(m.created()),
    })
}

/// Raw file bytes; arrives in the webview as an ArrayBuffer instead of a JSON number array.
#[tauri::command]
pub fn read_file(path: String) -> Result<Response, String> {
    std::fs::read(&path).map(Response::new).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => format!("ENOENT: {path}"),
        _ => e.to_string(),
    })
}

/// Where an absolute path really points once symbolic links and junctions are followed. A path
/// that does not exist yet is judged by its nearest existing folder; a `.` or `..` in the part that
/// does not exist gives None, as does a relative path.
pub fn real_path(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let mut probe = path;
    let mut rest = Vec::new();
    loop {
        if let Ok(mut real) = std::fs::canonicalize(probe) {
            for name in rest.iter().rev() {
                if name == Path::new(".") || name == Path::new("..") {
                    return None;
                }
                real.push(name);
            }
            return Some(real);
        }
        // `file_name` is None for a path ending in `..`, which then fails here.
        match (probe.parent(), probe.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                probe = parent;
            }
            _ => return None,
        }
    }
}

/// Whether `path` is `root` or inside it, both judged by `real_path`. Windows paths compare
/// without regard to case.
pub fn inside(root: &Path, path: &Path) -> bool {
    let (Some(root), Some(path)) = (real_path(root), real_path(path)) else { return false };
    if cfg!(windows) {
        let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
        lower(&path).starts_with(lower(&root))
    } else {
        path.starts_with(root)
    }
}

/// Whether a path goes through a `.git` folder or file. Git runs programs named in its config and
/// hooks, and Pado runs git, so the page may never write there. Windows ignores trailing dots and
/// spaces in a name, so `.git.` counts too.
fn in_git_dir(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str().to_string_lossy().trim_end_matches(['.', ' ']).eq_ignore_ascii_case(".git"))
}

#[tauri::command]
pub fn path_inside(root: String, path: String) -> bool {
    inside(Path::new(&root), Path::new(&path))
}

/// Folders opened in this run. Writes from the page are allowed only inside these, the app's data
/// folder and the shared skill folders, so a compromised page can't write anywhere else.
#[derive(Default)]
pub struct Workspaces {
    roots: Mutex<Vec<String>>,
}

/// Folders the user picked in the folder dialog at some point (Pado's own record, not the page's).
fn trusted_file(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("trusted-folders.json"))
}

fn load_trusted(app: &AppHandle) -> Option<Vec<String>> {
    serde_json::from_str(&std::fs::read_to_string(trusted_file(app).ok()?).ok()?).ok()
}

fn key(path: &str) -> Option<String> {
    std::fs::canonicalize(path).ok().map(|p| p.to_string_lossy().to_lowercase())
}

pub fn trust(app: &AppHandle, path: &str) -> Result<(), String> {
    let k = key(path).ok_or("폴더를 찾을 수 없어요")?;
    let mut list = load_trusted(app).unwrap_or_default();
    if !list.contains(&k) {
        list.push(k);
        let file = trusted_file(app)?;
        std::fs::write(file, serde_json::to_string_pretty(&list).unwrap_or_default()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn is_trusted(app: &AppHandle, path: &str) -> bool {
    match (key(path), load_trusted(app)) {
        (Some(k), Some(list)) => list.contains(&k),
        _ => false,
    }
}

/// Shows the folder dialog; the chosen folder becomes one Pado may open and write in.
#[tauri::command]
pub async fn pick_folder(app: AppHandle, title: String) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    let picked = tauri::async_runtime::spawn_blocking({
        let app = app.clone();
        move || app.dialog().file().set_title(title).blocking_pick_folder()
    })
    .await
    .map_err(|e| e.to_string())?;
    let Some(path) = picked.and_then(|p| p.into_path().ok()) else { return Ok(None) };
    let path = path.to_string_lossy().into_owned();
    trust(&app, &path)?;
    Ok(Some(path))
}

/// Opens a folder for this run: one picked in the folder dialog before (or, the first time this
/// record exists, the folder an earlier version had open).
#[tauri::command]
pub fn workspace_open(app: AppHandle, state: State<Workspaces>, path: String) -> Result<(), String> {
    if !Path::new(&path).is_dir() {
        return Err("폴더를 찾을 수 없어요".into());
    }
    match load_trusted(&app) {
        None => trust(&app, &path)?,
        Some(_) if !is_trusted(&app, &path) => return Err("폴더 열기로 고른 적이 없는 폴더예요. 폴더 열기로 다시 골라 주세요.".into()),
        Some(_) => {}
    }
    let mut roots = state.roots.lock().unwrap();
    if !roots.contains(&path) {
        roots.push(path);
    }
    Ok(())
}

/// Whether one of the folders open in this run is `path` or contains it.
pub fn is_open(state: &Workspaces, path: &str) -> bool {
    state.roots.lock().unwrap().iter().any(|r| inside(Path::new(r), Path::new(path)))
}

/// Whether `path` is one of the tasks' own working copies (or inside one), not the folder holding them.
pub fn in_copies(app: &AppHandle, path: &str) -> bool {
    let Ok(copies) = app.path().app_local_data_dir().map(|d| d.join("worktrees")) else { return false };
    let p = Path::new(path);
    inside(&copies, p) && real_path(p) != real_path(&copies)
}

/// Where the page may have Pado run git, snapshot, restore or start a program: an open folder, or
/// a task's own copy. Restoring deletes files, so this is never anywhere else.
pub fn check_place(app: &AppHandle, state: &Workspaces, path: &str) -> Result<(), String> {
    if is_open(state, path) || in_copies(app, path) {
        Ok(())
    } else {
        Err(format!("열린 폴더나 작업 복사본이 아니에요: {path}"))
    }
}

/// Whether the page may write `path`: inside one of `roots`, and not in a `.git` folder.
pub fn allowed(roots: &[PathBuf], path: &Path) -> bool {
    let Some(real) = real_path(path) else { return false };
    !in_git_dir(&real) && roots.iter().any(|r| inside(r, &real))
}

fn writable(app: &AppHandle, state: &Workspaces, path: &str) -> bool {
    let mut roots: Vec<PathBuf> = state.roots.lock().unwrap().iter().map(PathBuf::from).collect();
    // Of the app's own data, only what the page itself keeps there. Everything else (language
    // servers, the folder record, agent and MCP commands, snapshots) is Pado's, and some of it runs.
    if let Ok(data) = app.path().app_local_data_dir() {
        roots.extend(["extensions", "worktrees", "settings.json"].map(|p| data.join(p)));
    }
    roots.extend(crate::skills::roots().unwrap_or_default());
    allowed(&roots, Path::new(path))
}

/// Deletes one file (used to revert a file an agent created). Folders are left alone.
#[tauri::command]
pub fn remove_file(app: AppHandle, state: State<Workspaces>, path: String) -> Result<(), String> {
    if !writable(&app, &state, &path) {
        return Err(format!("Pado가 지울 수 없는 위치예요 (열린 폴더 밖, .git, Pado 내부 파일): {path}"));
    }
    if Path::new(&path).is_dir() {
        return Err("폴더는 지울 수 없습니다.".into());
    }
    std::fs::remove_file(&path).map_err(|e| e.to_string())
}

/// Writes the raw request body to the file named by the percent-encoded `path` header.
#[tauri::command]
pub fn write_file(app: AppHandle, state: State<Workspaces>, request: Request<'_>) -> Result<(), String> {
    let InvokeBody::Raw(data) = request.body() else {
        return Err("파일 내용이 없습니다.".into());
    };
    let encoded = request
        .headers()
        .get("path")
        .and_then(|v| v.to_str().ok())
        .ok_or("경로가 없습니다.")?;
    let path = urlencoding::decode(encoded).map_err(|e| e.to_string())?;
    if !writable(&app, &state, &path) {
        return Err(format!("Pado가 쓸 수 없는 위치예요 (열린 폴더 밖, .git, Pado 내부 파일): {path}"));
    }
    if let Some(parent) = Path::new(path.as_ref()).parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path.as_ref(), data).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::allowed;
    use std::path::{Path, PathBuf};

    /// A fresh folder with `ws` (the open folder) and `outside` next to it.
    fn sandbox(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("pado-fs-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (ws, outside) = (base.join("ws"), base.join("outside"));
        std::fs::create_dir_all(ws.join("src")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        (base, ws, outside)
    }

    fn ok(ws: &Path, path: impl AsRef<Path>) -> bool {
        allowed(&[ws.to_path_buf()], path.as_ref())
    }

    #[test]
    fn inside_the_folder() {
        let (_, ws, _) = sandbox("inside");
        assert!(ok(&ws, ws.join("a.txt")));
        assert!(ok(&ws, ws.join("src").join("main.rs")));
        // Folders that don't exist yet are created by write_file.
        assert!(ok(&ws, ws.join("new").join("deeper").join("x.ts")));
        assert!(ok(&ws, ws.join("src").join("..").join("b.txt")), "`..` that stays inside");
    }

    #[test]
    fn dot_dot_traversal() {
        let (_, ws, outside) = sandbox("dotdot");
        assert!(!ok(&ws, ws.join("..").join("outside").join("x.txt")));
        assert!(!ok(&ws, ws.join("src").join("..").join("..").join("x.txt")));
        // Through a folder that doesn't exist, so the OS can't resolve it first.
        assert!(!ok(&ws, ws.join("missing").join("..").join("..").join("outside").join("x.txt")));
        assert!(!ok(&ws, ws.join("missing").join("..").join("..")));
        assert!(!ok(&ws, outside.join("x.txt")));
    }

    #[test]
    fn absolute_and_relative_paths_elsewhere() {
        let (base, ws, _) = sandbox("abs");
        assert!(!ok(&ws, base.join("x.txt")));
        assert!(!ok(&ws, std::env::temp_dir().join("x.txt")));
        assert!(!ok(&ws, "a.txt"), "relative path");
        if cfg!(windows) {
            assert!(!ok(&ws, r"C:\Windows\x.txt"));
            assert!(!ok(&ws, r"\Windows\x.txt"), "rooted without a drive");
            assert!(!ok(&ws, r"C:x.txt"), "drive-relative");
        } else {
            assert!(!ok(&ws, "/etc/x"));
        }
    }

    #[test]
    fn git_folders() {
        let (_, ws, _) = sandbox("git");
        std::fs::create_dir_all(ws.join(".git").join("hooks")).unwrap();
        assert!(!ok(&ws, ws.join(".git").join("config")));
        assert!(!ok(&ws, ws.join(".git").join("hooks").join("post-checkout")));
        assert!(!ok(&ws, ws.join(".GIT").join("config")));
        assert!(!ok(&ws, ws.join("sub").join(".git").join("config")), "a nested repository");
        assert!(!ok(&ws, ws.join(".git")), "a worktree's .git file");
        if cfg!(windows) {
            assert!(!ok(&ws, ws.join(".git.").join("config")), "trailing dot");
            assert!(!ok(&ws, ws.join(".git ").join("config")), "trailing space");
        }
        assert!(ok(&ws, ws.join(".gitignore")));
        assert!(ok(&ws, ws.join(".github").join("ci.yml")));
    }

    #[cfg(windows)]
    #[test]
    fn junction_pointing_out() {
        let (_, ws, outside) = sandbox("junction");
        let link = ws.join("link");
        // A junction needs no special rights, unlike a symbolic link.
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .output()
            .unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        assert!(!ok(&ws, link.join("x.txt")));
        assert!(!ok(&ws, link.join("new").join("x.txt")));
        // A junction from inside to inside is fine.
        let inner = ws.join("inner");
        std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&inner).arg(ws.join("src")).output().unwrap();
        assert!(ok(&ws, inner.join("x.txt")));
        // A junction to the repository's .git folder.
        std::fs::create_dir_all(ws.join(".git")).unwrap();
        let g = ws.join("g");
        std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&g).arg(ws.join(".git")).output().unwrap();
        assert!(!ok(&ws, g.join("config")));
    }

    #[test]
    fn symlink_pointing_out() {
        let (_, ws, outside) = sandbox("symlink");
        let link = ws.join("link");
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_dir(&outside, &link);
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&outside, &link);
        if let Err(e) = made {
            // Windows needs Developer Mode or admin rights for symbolic links.
            eprintln!("skipped: can't make a symbolic link here ({e})");
            return;
        }
        assert!(!ok(&ws, link.join("x.txt")));
        std::fs::write(outside.join("target.txt"), "").unwrap();
        #[cfg(windows)]
        let file_link = std::os::windows::fs::symlink_file(outside.join("target.txt"), ws.join("file-link"));
        #[cfg(unix)]
        let file_link = std::os::unix::fs::symlink(outside.join("target.txt"), ws.join("file-link"));
        if file_link.is_ok() {
            assert!(!ok(&ws, ws.join("file-link")), "a file link pointing out");
        }
    }

    #[cfg(windows)]
    #[test]
    fn unc_paths() {
        let (_, ws, outside) = sandbox("unc");
        let s = ws.to_string_lossy().to_string();
        let drive = &s[..1];
        let tail = &s[3..];
        // The same folder through the administrative share: refused, as a different volume.
        let share = format!(r"\\localhost\{drive}$\{tail}\x.txt");
        assert!(!ok(&ws, &share));
        assert!(!ok(&ws, format!(r"\\?\UNC\localhost\{drive}$\{tail}\x.txt")));
        assert!(!ok(&ws, r"\\some-server\share\x.txt"));
        let o = outside.to_string_lossy().to_string();
        assert!(!ok(&ws, format!(r"\\?\{o}\x.txt")));
        // The verbatim form of a path inside is the same path.
        assert!(ok(&ws, format!(r"\\?\{s}\x.txt")));
        // Device paths.
        assert!(!ok(&ws, r"\\.\PhysicalDrive0"));
        assert!(!ok(&ws, r"\\.\pipe\x"));
    }

    #[cfg(windows)]
    #[test]
    fn drive_letter_case() {
        let (_, ws, outside) = sandbox("case");
        let flip = |p: &Path| {
            let s = p.to_string_lossy().to_string();
            let first = s[..1].to_string();
            let swapped = if first == first.to_uppercase() { first.to_lowercase() } else { first.to_uppercase() };
            PathBuf::from(format!("{swapped}{}", &s[1..]))
        };
        assert!(ok(&ws, flip(&ws).join("x.txt")), "same folder, other drive-letter case");
        assert!(ok(&flip(&ws), ws.join("x.txt")), "root given in the other case");
        assert!(ok(&ws, PathBuf::from(ws.to_string_lossy().to_uppercase()).join("x.txt")), "whole path upper-case");
        assert!(!ok(&ws, flip(&outside).join("x.txt")));
        assert!(!ok(&ws, flip(&ws).join("..").join("outside").join("x.txt")));
    }
}
