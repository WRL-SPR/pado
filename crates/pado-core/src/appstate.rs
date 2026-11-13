//! What the app remembers between runs (the last folder, open tabs, chosen models), as one JSON
//! object in the data folder. Browser storage would do, but a release build doesn't share it with
//! a development build, and it can be cleared with the webview's cache.
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::sync::Mutex;

use crate::Host;

static LOCK: Mutex<()> = Mutex::new(());

fn file(host: &dyn Host) -> Result<PathBuf, String> {
    Ok(host.data_dir()?.join("state.json"))
}

pub fn load(host: &dyn Host) -> Map<String, Value> {
    file(host).ok().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Sets one key; null removes it.
pub fn set(host: &dyn Host, key: String, value: Value) -> Result<(), String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut state = load(host);
    if value.is_null() {
        state.remove(&key);
    } else {
        state.insert(key, value);
    }
    let path = file(host)?;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    // Written whole and then moved into place, so a crash mid-write can't leave half a file.
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&state).unwrap_or_default()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DirHost;

    #[test]
    fn keys_are_set_and_removed() {
        let host = DirHost(std::env::temp_dir().join(format!("pado-core-state-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&host.0);
        assert!(load(&host).is_empty());
        set(&host, "folder".into(), Value::String("c:/repo".into())).unwrap();
        set(&host, "tabs".into(), serde_json::json!(["a", "b"])).unwrap();
        assert_eq!(load(&host)["folder"], "c:/repo");
        set(&host, "folder".into(), Value::Null).unwrap();
        let state = load(&host);
        assert!(!state.contains_key("folder") && state["tabs"][1] == "b");
        let _ = std::fs::remove_dir_all(&host.0);
    }
}
