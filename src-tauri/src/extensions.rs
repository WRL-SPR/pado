//! Where installed extensions live (one folder each, unpacked from Open VSX), and removing one.
//! Unpacking happens in the frontend; files are written with fs::write_file.
use std::path::PathBuf;
use tauri::{AppHandle, Manager};

fn root(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("extensions");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

#[tauri::command]
pub fn extensions_dir(app: AppHandle) -> Result<String, String> {
    Ok(root(&app)?.to_string_lossy().into_owned())
}

/// Deletes one installed extension. Only folders directly inside the extensions folder qualify.
#[tauri::command]
pub fn extension_remove(app: AppHandle, name: String) -> Result<(), String> {
    if name.is_empty() || name.contains(['/', '\\']) || name.contains("..") {
        return Err("잘못된 확장 이름이에요".into());
    }
    let dir = root(&app)?.join(&name);
    if dir.is_dir() {
        std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("").to_ascii_lowercase().as_str() {
        "js" | "mjs" | "cjs" => "text/javascript",
        "json" => "application/json",
        "css" => "text/css",
        "html" => "text/html",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "wasm" => "application/wasm",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "md" => "text/markdown",
        _ => "application/octet-stream",
    }
}

/// The `padoext` scheme (`http://padoext.localhost/<extension id>/<file>` on Windows): serves the
/// installed extensions' files, read-only, to the extension host. A real address lets an extension's
/// code load its other files (webpack chunks) relative to itself. Pages in the Pado browser (views
/// labelled `browser-…`) get nothing: what a user has installed is not a website's business.
pub fn serve(app: &AppHandle, webview: &str, request: &tauri::http::Request<Vec<u8>>) -> tauri::http::Response<Vec<u8>> {
    let respond = |status: u16, body: Vec<u8>, kind: &str| {
        tauri::http::Response::builder()
            .status(status)
            .header("Content-Type", kind)
            .header("Access-Control-Allow-Origin", "*")
            .body(body)
            .unwrap()
    };
    if webview.starts_with("browser-") {
        return respond(403, Vec::new(), "text/plain");
    }
    let path = urlencoding::decode(request.uri().path()).map(|p| p.into_owned()).unwrap_or_default();
    let rel = path.trim_start_matches('/');
    // Only plain relative paths inside the extensions folder. An empty part also catches a leading
    // `\` (from `%5C`), which `join` would treat as the drive root on Windows.
    if rel.is_empty() || rel.split(['/', '\\']).any(|part| part.is_empty() || part == ".." || part.contains(':')) {
        return respond(400, Vec::new(), "text/plain");
    }
    let Ok(base) = root(app) else { return respond(500, Vec::new(), "text/plain") };
    match std::fs::read(base.join(rel)) {
        Ok(bytes) => respond(200, bytes, mime(rel)),
        Err(_) => respond(404, Vec::new(), "text/plain"),
    }
}

/// Development only: the webview's console warnings and errors, printed where `tauri dev` runs.
#[tauri::command]
pub fn dev_log(level: String, message: String) {
    if cfg!(debug_assertions) {
        eprintln!("[webview {level}] {message}");
    }
}
