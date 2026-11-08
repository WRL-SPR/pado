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

/// Whether `path` lies inside `root` once symbolic links are followed. A path that does not exist
/// yet is judged by its nearest existing folder; a `..` in the part that does not exist fails.
#[tauri::command]
pub fn path_inside(root: String, path: String) -> bool {
    let Ok(root) = std::fs::canonicalize(&root) else { return false };
    let mut probe = Path::new(&path);
    let mut rest = Vec::new();
    loop {
        if let Ok(mut real) = std::fs::canonicalize(probe) {
            real.extend(rest.iter().rev());
            return real.starts_with(&root);
        }
        match (probe.parent(), probe.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                probe = parent;
            }
            _ => return false,
        }
    }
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

fn writable(app: &AppHandle, state: &Workspaces, path: &str) -> bool {
    let mut roots: Vec<String> = state.roots.lock().unwrap().clone();
    if let Ok(data) = app.path().app_local_data_dir() {
        roots.push(data.to_string_lossy().into_owned());
    }
    roots.extend(crate::skills::roots().unwrap_or_default().into_iter().map(|p| p.to_string_lossy().into_owned()));
    roots.into_iter().any(|r| path_inside(r, path.to_string()))
}

/// Deletes one file (used to revert a file an agent created). Folders are left alone.
#[tauri::command]
pub fn remove_file(app: AppHandle, state: State<Workspaces>, path: String) -> Result<(), String> {
    if !writable(&app, &state, &path) {
        return Err(format!("열린 폴더 밖의 파일은 지울 수 없어요: {path}"));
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
        return Err(format!("열린 폴더 밖에는 쓸 수 없어요: {path}"));
    }
    if let Some(parent) = Path::new(path.as_ref()).parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path.as_ref(), data).map_err(|e| e.to_string())
}
