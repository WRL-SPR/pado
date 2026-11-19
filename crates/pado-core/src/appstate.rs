//! What the app remembers between runs (the last folder, open tabs, chosen models), as one JSON
//! object in the data folder. Browser storage would do, but a release build doesn't share it with
//! a development build, and it can be cleared with the webview's cache.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::Host;

fn file(host: &dyn Host) -> Result<PathBuf, String> {
    Ok(host.data_dir()?.join("state.json"))
}

pub fn load(host: &dyn Host) -> Map<String, Value> {
    file(host).ok().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Reads the state, lets `change` edit it and writes it back, holding a lock other processes of
/// Pado respect too, so two changes at once both stay.
fn update(host: &dyn Host, change: impl FnOnce(&mut Map<String, Value>) -> Result<(), String>) -> Result<(), String> {
    let path = file(host)?;
    let _guard = crate::board::lock_file(&path.with_extension("lock"), false)?;
    let mut state = load(host);
    change(&mut state)?;
    // Written whole and then moved into place, so a crash mid-write can't leave half a file.
    crate::board::replace_file(&path, &serde_json::to_string_pretty(&state).unwrap_or_default())
}

/// Sets one key; null removes it.
pub fn set(host: &dyn Host, key: String, value: Value) -> Result<(), String> {
    update(host, |state| {
        if value.is_null() {
            state.remove(&key);
        } else {
            state.insert(key, value);
        }
        Ok(())
    })
}

// ------------------------------------------------------------------------- A folder's layout

/// Where the layouts of folders are kept in the state, by [`crate::folders::folder_key`].
const LAYOUTS_KEY: &str = "layouts";
/// Folders whose layout is kept; the one used longest ago goes first.
pub const MAX_LAYOUTS: usize = 20;
/// Tabs and terminals kept per folder.
pub const MAX_TABS: usize = 32;
pub const MAX_TERMINALS: usize = 6;
/// How long a change to the layout waits before it is written, so dragging a divider writes once.
pub const SAVE_AFTER: Duration = Duration::from_secs(1);

/// An open file: where its cursor and its view were.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Tab {
    pub path: String,
    /// The cursor's line and column, from 0.
    pub line: u32,
    pub column: u32,
    /// The first line in view.
    pub scroll: u32,
}

/// A terminal that was open: enough to open it again where it was, not what ran in it.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Terminal {
    pub cwd: String,
    /// The shell's id as `pty::shells` names it; empty for the default.
    pub shell: String,
    pub title: String,
}

/// How a folder was laid out when it was last open. Every field may be missing in what an older
/// version kept.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct WorkspaceLayout {
    /// The folder, as it was opened.
    pub folder: String,
    pub tabs: Vec<Tab>,
    /// Which of `tabs` was in front.
    pub active: Option<usize>,
    pub side_width: Option<f32>,
    pub panel_width: Option<f32>,
    pub terminal_height: Option<f32>,
    /// The view that was showing, as the shell names it.
    pub view: String,
    pub terminals: Vec<Terminal>,
    /// When it was last saved, in milliseconds since 1970: which folder goes first past the limit.
    pub used: u64,
}

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

impl WorkspaceLayout {
    /// Kept within its limits, so the state file can't grow with it.
    fn bounded(mut self) -> Self {
        self.tabs.retain(|t| !t.path.is_empty() && t.path.len() <= 1024);
        self.tabs.truncate(MAX_TABS);
        self.active = self.active.filter(|i| *i < self.tabs.len());
        self.terminals.truncate(MAX_TERMINALS);
        for t in &mut self.terminals {
            (t.cwd, t.shell, t.title) = (chars(&t.cwd, 1024), chars(&t.shell, 20), chars(&t.title, 100));
        }
        self.view = chars(&self.view, 40);
        let size = |v: Option<f32>| v.filter(|x| x.is_finite() && (0.0..=10_000.0).contains(x));
        (self.side_width, self.panel_width, self.terminal_height) = (size(self.side_width), size(self.panel_width), size(self.terminal_height));
        self
    }
}

/// How folder `folder` was laid out, if it was kept.
pub fn layout(host: &dyn Host, folder: &str) -> Option<WorkspaceLayout> {
    let key = crate::folders::folder_key(folder);
    load(host).get(LAYOUTS_KEY)?.get(&key).and_then(|v| serde_json::from_value::<WorkspaceLayout>(v.clone()).ok()).map(WorkspaceLayout::bounded)
}

/// Keeps how folder `folder` is laid out, forgetting the folder used longest ago past
/// [`MAX_LAYOUTS`].
pub fn save_layout(host: &dyn Host, folder: &str, layout: WorkspaceLayout) -> Result<(), String> {
    let mut layout = layout.bounded();
    layout.folder = folder.to_string();
    layout.used = layout.used.max(now_ms());
    let layout = serde_json::to_value(&layout).map_err(|e| e.to_string())?;
    // Read and written under one lock, so another window saving its folder at once isn't lost.
    update(host, |state| {
        let mut all = state.get(LAYOUTS_KEY).and_then(|v| v.as_object().cloned()).unwrap_or_default();
        all.insert(crate::folders::folder_key(folder), layout);
        let used = |v: &Value| v.get("used").and_then(Value::as_u64).unwrap_or(0);
        while all.len() > MAX_LAYOUTS {
            let Some(oldest) = all.iter().min_by_key(|(_, v)| used(v)).map(|(k, _)| k.clone()) else { break };
            all.remove(&oldest);
        }
        state.insert(LAYOUTS_KEY.into(), Value::Object(all));
        Ok(())
    })
}

/// Holds the newest layout until it has stopped changing for [`SAVE_AFTER`]; the shell asks
/// [`LayoutSaver::due`] on its timer and writes what comes back off the UI thread.
#[derive(Default)]
pub struct LayoutSaver {
    waiting: Option<(String, WorkspaceLayout, Instant)>,
}

impl LayoutSaver {
    /// The layout changed: it is written once nothing changes for [`SAVE_AFTER`].
    pub fn changed(&mut self, folder: &str, layout: WorkspaceLayout, now: Instant) {
        self.waiting = Some((folder.to_string(), layout, now + SAVE_AFTER));
    }

    /// The folder and layout to write, once nothing changed for [`SAVE_AFTER`].
    pub fn due(&mut self, now: Instant) -> Option<(String, WorkspaceLayout)> {
        if self.waiting.as_ref().is_some_and(|(_, _, at)| *at <= now) { self.flush() } else { None }
    }

    /// What waits, whatever the time: for when the window closes.
    pub fn flush(&mut self) -> Option<(String, WorkspaceLayout)> {
        self.waiting.take().map(|(f, l, _)| (f, l))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DirHost;

    #[test]
    fn a_folders_layout_comes_back_within_its_limits() {
        let host = DirHost(std::env::temp_dir().join(format!("pado-core-layout-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&host.0);
        assert_eq!(layout(&host, "c:/repo"), None);
        let tabs: Vec<Tab> = (0..40).map(|n| Tab { path: format!("src/{n}.rs"), line: n, column: 2, scroll: n / 2 }).collect();
        let kept = WorkspaceLayout {
            tabs,
            active: Some(35),
            side_width: Some(240.0),
            panel_width: Some(f32::NAN),
            terminal_height: Some(180.0),
            view: "Tasks".into(),
            terminals: (0..9).map(|n| Terminal { cwd: "c:/repo".into(), shell: "pwsh".into(), title: format!("터미널 {n}") }).collect(),
            ..Default::default()
        };
        save_layout(&host, "c:/repo", kept).unwrap();
        let back = layout(&host, "C:/Repo/").unwrap();
        assert_eq!((back.tabs.len(), back.active, back.terminals.len()), (MAX_TABS, None, MAX_TERMINALS));
        assert_eq!((back.side_width, back.panel_width, back.terminal_height), (Some(240.0), None, Some(180.0)));
        assert_eq!((back.folder.as_str(), back.view.as_str(), &back.tabs[3]), ("c:/repo", "Tasks", &Tab { path: "src/3.rs".into(), line: 3, column: 2, scroll: 1 }));
        // What an older version kept, with fields missing, still reads.
        set(&host, LAYOUTS_KEY.into(), serde_json::json!({ crate::folders::folder_key("c:/old"): { "tabs": [{ "path": "a.rs" }] } })).unwrap();
        assert_eq!(layout(&host, "c:/old").unwrap().tabs, [Tab { path: "a.rs".into(), ..Default::default() }]);
        let _ = std::fs::remove_dir_all(&host.0);
    }

    #[test]
    fn only_the_folders_used_most_recently_are_kept() {
        let host = DirHost(std::env::temp_dir().join(format!("pado-core-layouts-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&host.0);
        let start = now_ms();
        for n in 0..MAX_LAYOUTS + 5 {
            save_layout(&host, &format!("c:/f{n}"), WorkspaceLayout { used: start + n as u64 * 1000, ..Default::default() }).unwrap();
        }
        assert_eq!(load(&host)[LAYOUTS_KEY].as_object().unwrap().len(), MAX_LAYOUTS);
        assert!(layout(&host, "c:/f4").is_none() && layout(&host, "c:/f5").is_some());
        // Saving an old one again makes it the newest.
        save_layout(&host, "c:/f5", WorkspaceLayout { used: start + 1_000_000, ..Default::default() }).unwrap();
        save_layout(&host, "c:/new", WorkspaceLayout { used: start + 2_000_000, ..Default::default() }).unwrap();
        assert!(layout(&host, "c:/f5").is_some() && layout(&host, "c:/f6").is_none());
        let _ = std::fs::remove_dir_all(&host.0);
    }

    #[test]
    fn a_layout_is_written_once_it_stops_changing() {
        let mut saver = LayoutSaver::default();
        let t0 = Instant::now();
        assert!(saver.due(t0).is_none());
        saver.changed("c:/repo", WorkspaceLayout { view: "a".into(), ..Default::default() }, t0);
        saver.changed("c:/repo", WorkspaceLayout { view: "b".into(), ..Default::default() }, t0 + Duration::from_millis(500));
        assert!(saver.due(t0 + Duration::from_millis(1200)).is_none());
        let (folder, l) = saver.due(t0 + Duration::from_millis(1500)).unwrap();
        assert_eq!((folder.as_str(), l.view.as_str()), ("c:/repo", "b"));
        assert!(saver.due(t0 + Duration::from_secs(9)).is_none());
        saver.changed("c:/repo", WorkspaceLayout::default(), t0);
        assert!(saver.flush().is_some() && saver.flush().is_none());
    }

    #[test]
    fn layouts_saved_at_once_all_stay() {
        let host = DirHost(std::env::temp_dir().join(format!("pado-core-layouts-race-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&host.0);
        let savers: Vec<_> = (0..4)
            .map(|w| {
                let host = DirHost(host.0.clone());
                std::thread::spawn(move || {
                    for n in 0..4 {
                        save_layout(&host, &format!("c:/w{w}-{n}"), WorkspaceLayout::default()).unwrap();
                        set(&host, format!("k{w}-{n}"), Value::Bool(true)).unwrap();
                    }
                })
            })
            .collect();
        savers.into_iter().for_each(|s| s.join().unwrap());
        let state = load(&host);
        assert_eq!((state[LAYOUTS_KEY].as_object().unwrap().len(), state.len()), (16, 17));
        let _ = std::fs::remove_dir_all(&host.0);
    }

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
