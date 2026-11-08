use serde::Serialize;
use std::path::Path;
use std::time::UNIX_EPOCH;
use tauri::ipc::{InvokeBody, Request, Response};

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

/// Deletes one file (used to revert a file an agent created). Folders are left alone.
#[tauri::command]
pub fn remove_file(path: String) -> Result<(), String> {
    if Path::new(&path).is_dir() {
        return Err("폴더는 지울 수 없습니다.".into());
    }
    std::fs::remove_file(&path).map_err(|e| e.to_string())
}

/// Writes the raw request body to the file named by the percent-encoded `path` header.
#[tauri::command]
pub fn write_file(request: Request<'_>) -> Result<(), String> {
    let InvokeBody::Raw(data) = request.body() else {
        return Err("파일 내용이 없습니다.".into());
    };
    let encoded = request
        .headers()
        .get("path")
        .and_then(|v| v.to_str().ok())
        .ok_or("경로가 없습니다.")?;
    let path = urlencoding::decode(encoded).map_err(|e| e.to_string())?;
    if let Some(parent) = Path::new(path.as_ref()).parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::write(path.as_ref(), data).map_err(|e| e.to_string())
}
