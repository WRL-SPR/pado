//! What the app remembers between runs (the last folder, open tabs, chosen models), as one JSON
//! object in the data folder. Browser storage would do, but a release build doesn't share it with
//! a development build, and it can be cleared with the webview's cache.
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

static LOCK: Mutex<()> = Mutex::new(());

fn file(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("state.json"))
}

fn read(app: &AppHandle) -> Map<String, Value> {
    file(app)
        .ok()
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

#[tauri::command]
pub fn state_load(app: AppHandle) -> Map<String, Value> {
    read(&app)
}

/// Sets one key; null removes it.
#[tauri::command]
pub fn state_set(app: AppHandle, key: String, value: Value) -> Result<(), String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut state = read(&app);
    if value.is_null() {
        state.remove(&key);
    } else {
        state.insert(key, value);
    }
    let path = file(&app)?;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    // Written whole and then moved into place, so a crash mid-write can't leave half a file.
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&state).unwrap_or_default()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}
