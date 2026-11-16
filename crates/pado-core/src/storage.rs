//! What Pado keeps on disk, how much of it, and what may go.
//!
//! Everything Pado stores has a limit and a rule for what is dropped past it (ROADMAP.md,
//! "커지지 않는 저장"). The stores written line by line or item by item hold to their limits as
//! they write. The ones here grow by whole folders and files that outlive what they were for:
//! a task's browser profile after the task, a gate log from months ago, a snapshot of a folder
//! as it was a hundred turns back. This module measures them, says what a clean-up would remove
//! and why, and removes exactly that.
//!
//! One part runs by itself, when a shell starts ([`clear_rebuildable`]): what a task's browser
//! downloaded or built for itself and fetches again. Nothing is lost by it. Everything else here
//! can take something that doesn't come back (a task's logins, an old snapshot), so a shell
//! shows the plan and the user says yes (decided 2026-11-14).
use crate::Host;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// A task's browser profile is kept this long after the task was last saved.
pub const PROFILE_DAYS: u64 = 30;
/// A day's gate log is kept this long.
pub const GATE_LOG_DAYS: u64 = 30;
/// A folder keeps this many of its newest snapshots.
pub const SNAPSHOTS_KEPT: usize = 100;
/// What a browser downloads or builds for itself inside a profile and fetches again when it is
/// missing: its components and its caches. Measured on 2026-11-14, these were about 65MB of each
/// task's 70MB profile; the cookies and logins (in `Default`) were the small rest.
const REBUILDABLE: &[&str] = &["WidevineCdm", "component_crx_cache", "Subresource Filter", "GrShaderCache", "ShaderCache", "GraphiteDawnCache", "Speech Recognition", "hyphen-data", "BrowserMetrics", "PKIMetadata", "OriginTrials", "ZxcvbnData", "TrustTokenKeyCommitments", "OnDeviceHeadSuggestModel", "optimization_guide_model_store", "Crashpad"];
/// What a browser keeps per profile (`Default`, `Profile 1`…) and fills again as pages are
/// visited: its page, script and graphics caches. Cleared only while no browser has the data
/// folder open, so a running one never finds them gone under it.
const PROFILE_CACHES: &[&str] = &["Cache", "Code Cache", "GPUCache", "DawnGraphiteCache", "DawnWebGPUCache", "Service Worker/CacheStorage", "Service Worker/ScriptCache"];
/// Less than this in a profile isn't worth a line in the plan.
const WORTH_CLEARING: u64 = 1024 * 1024;
/// Browser profiles that belong to the user rather than to a task: never touched here.
const OWN_PROFILES: &[&str] = &["personal", "shared"];

/// One kind of thing in the data folder and how much room it takes.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Part {
    /// The folder's name in the data folder.
    pub name: String,
    pub bytes: u64,
    pub files: u64,
}

/// The bytes and files under a path. Links are not followed.
pub fn measure(path: &Path) -> (u64, u64) {
    let Ok(meta) = std::fs::symlink_metadata(path) else { return (0, 0) };
    if meta.is_file() {
        return (meta.len(), 1);
    }
    if !meta.is_dir() {
        return (0, 0);
    }
    let mut total = (0, 0);
    for entry in std::fs::read_dir(path).into_iter().flatten().flatten() {
        let (bytes, files) = measure(&entry.path());
        total = (total.0 + bytes, total.1 + files);
    }
    total
}

/// How much room each part of the data folder takes, biggest first. Walks every file, so it
/// takes a while on a big folder: off the UI thread, and only when asked.
pub fn usage(host: &dyn Host) -> Result<Vec<Part>, String> {
    let base = host.data_dir()?;
    let mut parts: Vec<Part> = std::fs::read_dir(&base)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|entry| {
            let (bytes, files) = measure(&entry.path());
            Part { name: entry.file_name().to_string_lossy().into_owned(), bytes, files }
        })
        .filter(|part| part.bytes > 0)
        .collect();
    parts.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.name.cmp(&b.name)));
    Ok(parts)
}

/// The parts of the data folder kept per open folder, each in a subfolder named by
/// [`crate::folders::folder_key`].
const PER_FOLDER: &[&str] = &["tasks", "boards", "worktrees", "checkpoints", "trials"];

/// How much room Pado keeps for one open folder.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct FolderUse {
    /// The folder, as the user opened it; empty when Pado can't tell which folder it was (one the
    /// user no longer has on the list, or a task copy's own snapshots left behind).
    pub folder: String,
    /// The name it is kept under.
    pub key: String,
    pub bytes: u64,
    /// What it is made of: tasks, its board, copies, snapshots, trials, and the tasks' browser profiles
    /// ("browser"), biggest first.
    pub parts: Vec<Part>,
}

/// The ways a folder's name may have been written when its data was named: as the user picked
/// it, and without the long-path prefix Windows puts on a resolved name.
fn spellings(folder: &str) -> Vec<String> {
    let plain = folder.strip_prefix(r"\\?\").unwrap_or(folder);
    let mut out = vec![folder.to_string(), plain.to_string()];
    out.dedup();
    out
}

/// How much room Pado keeps for each open folder, biggest first. A folder is named from the
/// folders the user picked (`trusted-folders.json`), or else from where one of its tasks worked.
/// Walks every file, like [`usage`]: off the UI thread, and only when asked.
pub fn by_folder(host: &dyn Host) -> Result<Vec<FolderUse>, String> {
    let base = host.data_dir()?;
    let picked: Vec<String> = std::fs::read_to_string(base.join("trusted-folders.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let mut names = std::collections::HashMap::new();
    for folder in &picked {
        for spelled in spellings(folder) {
            names.entry(crate::folders::folder_key(&spelled)).or_insert_with(|| spelled.clone());
            names.entry(crate::folders::legacy_folder_key(&spelled)).or_insert_with(|| spelled.clone());
        }
    }
    let mut found: std::collections::BTreeMap<String, FolderUse> = Default::default();
    let mut add = |key: &str, part: &str, bytes: u64, files: u64| {
        if bytes == 0 {
            return;
        }
        let entry = found.entry(key.to_string()).or_insert_with(|| FolderUse { folder: String::new(), key: key.to_string(), bytes: 0, parts: vec![] });
        entry.bytes += bytes;
        match entry.parts.iter_mut().find(|p| p.name == part) {
            Some(p) => (p.bytes, p.files) = (p.bytes + bytes, p.files + files),
            None => entry.parts.push(Part { name: part.to_string(), bytes, files }),
        }
    };
    for part in PER_FOLDER {
        for entry in std::fs::read_dir(base.join(part)).into_iter().flatten().flatten() {
            if entry.path().is_dir() {
                let (bytes, files) = measure(&entry.path());
                add(&entry.file_name().to_string_lossy(), part, bytes, files);
            }
        }
    }
    // A task's browser profile belongs to the folder its task is kept for; one whose task is gone
    // is in the total (and in the clean-up plan) but in no folder here.
    let mut worked_in = std::collections::HashMap::new();
    for folder in std::fs::read_dir(base.join("tasks")).into_iter().flatten().flatten() {
        let key = folder.file_name().to_string_lossy().into_owned();
        for file in std::fs::read_dir(folder.path()).into_iter().flatten().flatten() {
            let path = file.path();
            let Some(id) = path.extension().is_some_and(|e| e == "json").then(|| path.file_stem().map(|s| s.to_string_lossy().into_owned())).flatten() else { continue };
            let profile = base.join("browser").join(&id);
            if !OWN_PROFILES.contains(&id.as_str()) && profile.is_dir() {
                let (bytes, files) = measure(&profile);
                add(&key, "browser", bytes, files);
            }
            if !names.contains_key(&key) && !worked_in.contains_key(&key) {
                let cwd = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()).and_then(|v| v["agent"]["cwd"].as_str().map(String::from));
                // Only a place that is named by this key: a task in a copy worked elsewhere.
                if let Some(cwd) = cwd.filter(|c| spellings(c).iter().any(|s| crate::folders::folder_key(s) == key || crate::folders::legacy_folder_key(s) == key)) {
                    worked_in.insert(key.clone(), cwd);
                }
            }
        }
    }
    let mut out: Vec<FolderUse> = found
        .into_values()
        .map(|mut f| {
            f.folder = names.get(&f.key).or_else(|| worked_in.get(&f.key)).cloned().unwrap_or_default();
            f.parts.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.name.cmp(&b.name)));
            f
        })
        .collect();
    // The same folder may be kept under both its names (one an earlier version used).
    out.sort_by(|a, b| a.folder.cmp(&b.folder));
    let mut merged: Vec<FolderUse> = vec![];
    for f in out {
        match merged.last_mut().filter(|m| !f.folder.is_empty() && m.folder == f.folder) {
            Some(m) => {
                m.bytes += f.bytes;
                for part in f.parts {
                    match m.parts.iter_mut().find(|p| p.name == part.name) {
                        Some(p) => (p.bytes, p.files) = (p.bytes + part.bytes, p.files + part.files),
                        None => m.parts.push(part),
                    }
                }
                m.parts.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.name.cmp(&b.name)));
            }
            None => merged.push(f),
        }
    }
    merged.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.folder.cmp(&b.folder)));
    Ok(merged)
}

/// Why something may go.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Why {
    /// A browser profile whose task is gone.
    NoTask,
    /// A browser profile whose task hasn't been touched for [`PROFILE_DAYS`].
    IdleTask,
    /// A gate log older than [`GATE_LOG_DAYS`].
    OldLog,
    /// Snapshots of a folder beyond its newest [`SNAPSHOTS_KEPT`].
    OldSnapshots,
    /// What a task's browser fetched or built for itself and will fetch again: the profile and
    /// its logins stay.
    Rebuildable,
    /// A language server or tool nobody started for [`crate::servers::UNUSED_DAYS`]. It installs
    /// again with a click.
    UnusedServer,
    /// A tool's version an earlier Pado installed and this one doesn't use.
    OldVersion,
    /// The desktop tool Pado fetched, unused for [`crate::desktop::UNUSED_DAYS`]: fetched again
    /// when wanted.
    UnusedTool,
    /// A task's browser profile that Edge signed in to the user's own account by itself (before
    /// task browsers were started with that turned off, 2026-11-15): it may hold what the account
    /// syncs, saved passwords included. Offered whatever the task's state.
    SignedIn,
}

/// One thing a clean-up would remove.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Removal {
    pub why: Why,
    pub path: PathBuf,
    pub bytes: u64,
    /// For snapshots: how many of them. Otherwise 1.
    pub count: usize,
}

fn older_than(path: &Path, now: SystemTime, days: u64) -> bool {
    std::fs::metadata(path).and_then(|m| m.modified()).is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > Duration::from_secs(days * 24 * 3600)))
}

/// Whether a browser has the WebView2 data folder `ebwebview` open: it holds its `lockfile` open
/// then, and Windows won't delete a file in use. One left by a browser that has closed goes.
fn in_use(ebwebview: &Path) -> bool {
    let lock = ebwebview.join("lockfile");
    lock.exists() && std::fs::remove_file(&lock).is_err()
}

/// In a WebView2 data folder, what the browser fetches or builds again: its components, and its
/// profiles' caches unless a browser has the folder open.
fn webview_rebuildable(ebwebview: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    let open = in_use(ebwebview);
    for entry in std::fs::read_dir(ebwebview).into_iter().flatten().flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        if REBUILDABLE.contains(&entry.file_name().to_string_lossy().as_ref()) {
            out.push(path);
        } else if !open && path.join("Preferences").is_file() {
            out.extend(PROFILE_CACHES.iter().map(|c| path.join(c)).filter(|c| c.is_dir()));
        }
    }
    out
}

/// The folders inside a browser profile that hold only what the browser fetches again.
fn rebuildable(profile: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    // The browser's own folder sits one or two levels down, depending on which browser it is.
    let mut level = vec![profile.to_path_buf()];
    for _ in 0..3 {
        let mut next = vec![];
        for dir in &level {
            for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                if entry.file_name() == "EBWebView" {
                    out.extend(webview_rebuildable(&path));
                } else {
                    next.push(path);
                }
            }
        }
        level = next;
    }
    out
}

/// Every saved task's id, with when its file was last written.
fn tasks(base: &Path) -> Vec<(String, PathBuf)> {
    let mut out = vec![];
    for folder in std::fs::read_dir(base.join("tasks")).into_iter().flatten().flatten() {
        for file in std::fs::read_dir(folder.path()).into_iter().flatten().flatten() {
            let path = file.path();
            if path.extension().is_some_and(|e| e == "json") {
                if let Some(id) = path.file_stem().map(|s| s.to_string_lossy().into_owned()) {
                    out.push((id, path));
                }
            }
        }
    }
    out
}

/// The snapshot names of one folder's store, newest first.
fn snapshots(repo: &Path) -> Vec<PathBuf> {
    let mut refs: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(repo.join("refs").join("pado"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    refs.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    refs.into_iter().map(|(_, path)| path).collect()
}

/// Whether a task's browser profile is signed in to an account (Edge's own record of it; nothing
/// the account holds is read).
fn signed_in(dir: &Path) -> bool {
    ["profile", "light"].iter().any(|p| {
        std::fs::read_to_string(dir.join(p).join("Default").join("Preferences"))
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
            .is_some_and(|prefs| prefs["account_info"].as_array().is_some_and(|a| !a.is_empty()))
    })
}

/// What a clean-up would remove as of `now`, and why. Reads only.
pub fn plan(host: &dyn Host, now: SystemTime) -> Result<Vec<Removal>, String> {
    let base = host.data_dir()?;
    let mut out = vec![];
    let saved = tasks(&base);
    let known: HashSet<&str> = saved.iter().map(|(id, _)| id.as_str()).collect();
    for entry in std::fs::read_dir(base.join("browser")).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.path().is_dir() || OWN_PROFILES.contains(&name.as_str()) {
            continue;
        }
        if signed_in(&entry.path()) {
            out.push(Removal { why: Why::SignedIn, bytes: measure(&entry.path()).0, path: entry.path(), count: 1 });
            continue;
        }
        let why = if !known.contains(name.as_str()) {
            // A profile made a moment ago may belong to a task that hasn't been saved yet.
            if !older_than(&entry.path(), now, 1) {
                continue;
            }
            Why::NoTask
        } else if saved.iter().filter(|(id, _)| *id == name).all(|(_, file)| older_than(file, now, PROFILE_DAYS)) {
            Why::IdleTask
        } else {
            // A task still in use keeps its profile; what its browser can fetch again may still go.
            let bytes: u64 = rebuildable(&entry.path()).iter().map(|dir| measure(dir).0).sum();
            if bytes >= WORTH_CLEARING {
                out.push(Removal { why: Why::Rebuildable, bytes, path: entry.path(), count: 1 });
            }
            continue;
        };
        out.push(Removal { why, bytes: measure(&entry.path()).0, path: entry.path(), count: 1 });
    }
    for entry in std::fs::read_dir(base.join("gate-log")).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "jsonl") && older_than(&path, now, GATE_LOG_DAYS) {
            out.push(Removal { why: Why::OldLog, bytes: measure(&path).0, path, count: 1 });
        }
    }
    let servers = base.join("servers");
    let now_ms = now.duration_since(SystemTime::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
    for server in crate::servers::unused(&servers, now_ms) {
        let path = servers.join(server.dir);
        out.push(Removal { why: Why::UnusedServer, bytes: measure(&path).0, path, count: 1 });
    }
    let current = format!("v{}", crate::servers::GITHUB_MCP_VERSION);
    for entry in std::fs::read_dir(servers.join("github-mcp-server")).into_iter().flatten().flatten() {
        if entry.path().is_dir() && entry.file_name().to_string_lossy() != current {
            out.push(Removal { why: Why::OldVersion, bytes: measure(&entry.path()).0, path: entry.path(), count: 1 });
        }
    }
    for entry in std::fs::read_dir(base.join("checkpoints")).into_iter().flatten().flatten() {
        let old = snapshots(&entry.path()).len().saturating_sub(SNAPSHOTS_KEPT);
        if old > 0 {
            // How much room they free isn't known until git has packed what is left.
            out.push(Removal { why: Why::OldSnapshots, bytes: 0, path: entry.path(), count: old });
        }
    }
    let unused = |at: SystemTime| now.duration_since(at).is_ok_and(|age| age > Duration::from_secs(crate::desktop::UNUSED_DAYS * 24 * 3600));
    if let (Ok(dir), Some(at)) = (crate::desktop::own_dir(host), crate::desktop::last_used(host)) {
        if unused(at) {
            out.push(Removal { why: Why::UnusedTool, bytes: measure(&dir).0, path: dir, count: 1 });
        }
    }
    Ok(out)
}

/// Clears, in every task's browser profile, what the browser fetches again, and nothing else: the
/// profiles, their logins and the user's own profile are left as they are. This is the one
/// clean-up that needs no asking, and shells run it once as they start, off the UI thread. A
/// browser that is open keeps what it holds; the rest goes and comes back when it is wanted.
pub fn clear_rebuildable(host: &dyn Host) -> Result<Cleaned, String> {
    let base = host.data_dir()?;
    let mut done = Cleaned::default();
    for entry in std::fs::read_dir(base.join("browser")).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !entry.path().is_dir() || OWN_PROFILES.contains(&name.as_str()) {
            continue;
        }
        let dirs = rebuildable(&entry.path());
        let before: u64 = dirs.iter().map(|dir| measure(dir).0).sum();
        if before < WORTH_CLEARING {
            continue;
        }
        for dir in &dirs {
            let _ = std::fs::remove_dir_all(dir);
        }
        let freed = before.saturating_sub(dirs.iter().map(|dir| measure(dir).0).sum());
        done.removed += usize::from(freed > 0);
        done.bytes += freed;
    }
    Ok(done)
}

/// Clears the compatibility screen's own WebView2 caches while that screen isn't open (its
/// cookies and storage stay). Only the native app calls this: the compatibility app's own
/// window would be starting on that folder as it runs.
pub fn clear_compat_caches(host: &dyn Host) -> Result<Cleaned, String> {
    let base = host.data_dir()?;
    let mut done = Cleaned::default();
    let compat = webview_rebuildable(&base.join("EBWebView"));
    let before: u64 = compat.iter().map(|dir| measure(dir).0).sum();
    if before >= WORTH_CLEARING {
        for dir in &compat {
            let _ = std::fs::remove_dir_all(dir);
        }
        let freed = before.saturating_sub(compat.iter().map(|dir| measure(dir).0).sum());
        done.removed += usize::from(freed > 0);
        done.bytes += freed;
    }
    Ok(done)
}

/// What a clean-up did.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Cleaned {
    pub removed: usize,
    pub bytes: u64,
    /// What couldn't be removed (in use, most likely), by path.
    pub kept: Vec<String>,
}

/// Removes what `plan` named, and nothing else: each path must still be where the plan's kind
/// keeps its things, inside the data folder. A browser profile is renamed before it is deleted,
/// which Windows refuses while a browser still has it open, so a profile in use is left whole
/// rather than half deleted.
pub fn clean(host: &dyn Host, plan: &[Removal]) -> Result<Cleaned, String> {
    let base = host.data_dir()?;
    let mut done = Cleaned::default();
    for item in plan {
        let servers = base.join("servers");
        if item.why == Why::UnusedServer {
            // Only one of the servers Pado installs, at its own place.
            let gone = crate::servers::INSTALLED.iter().find(|s| servers.join(s.dir) == item.path).map(|s| crate::servers::remove(&servers, s.id));
            match gone {
                Some(Ok(())) => (done.removed, done.bytes) = (done.removed + 1, done.bytes + item.bytes),
                _ => done.kept.push(item.path.display().to_string()),
            }
            continue;
        }
        let home = match item.why {
            Why::NoTask | Why::IdleTask | Why::Rebuildable | Why::SignedIn => base.join("browser"),
            Why::OldLog => base.join("gate-log"),
            Why::OldSnapshots => base.join("checkpoints"),
            Why::OldVersion => servers.join("github-mcp-server"),
            Why::UnusedTool => base.join("tools"),
            Why::UnusedServer => unreachable!(),
        };
        let name = item.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let kept_version = item.why == Why::OldVersion && name == format!("v{}", crate::servers::GITHUB_MCP_VERSION);
        if item.path.parent() != Some(home.as_path()) || name.is_empty() || OWN_PROFILES.contains(&name.as_str()) || kept_version {
            done.kept.push(item.path.display().to_string());
            continue;
        }
        let gone = match item.why {
            // A driver in use is held open and refuses the rename: left whole, like a profile.
            Why::NoTask | Why::IdleTask | Why::UnusedTool | Why::SignedIn => {
                let aside = home.join(format!("{name}.removing"));
                std::fs::rename(&item.path, &aside).and_then(|()| std::fs::remove_dir_all(&aside)).is_ok()
            }
            // A browser that is running holds some of these open; what it holds stays, which harms nothing.
            Why::Rebuildable => {
                let before = measure(&item.path).0;
                for dir in rebuildable(&item.path) {
                    let _ = std::fs::remove_dir_all(dir);
                }
                let freed = before.saturating_sub(measure(&item.path).0);
                done.removed += usize::from(freed > 0);
                done.bytes += freed;
                continue;
            }
            Why::OldLog => std::fs::remove_file(&item.path).is_ok(),
            Why::OldVersion => std::fs::remove_dir_all(&item.path).is_ok(),
            Why::UnusedServer => unreachable!(),
            Why::OldSnapshots => {
                let old: Vec<PathBuf> = snapshots(&item.path).into_iter().skip(SNAPSHOTS_KEPT).collect();
                let all = old.iter().all(|r| std::fs::remove_file(r).is_ok());
                // What the dropped snapshots alone held is let go; a failure here only leaves it on disk.
                let _ = crate::proc::hidden_command("git").arg(format!("--git-dir={}", item.path.display())).args(["gc", "--quiet", "--prune=now"]).output();
                all
            }
        };
        if gone {
            done.removed += item.count;
            done.bytes += item.bytes;
        } else {
            done.kept.push(item.path.display().to_string());
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DirHost;

    fn write(path: &Path, bytes: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![b'x'; bytes]).unwrap();
    }

    #[test]
    fn a_clean_up_removes_what_outlived_its_use_and_nothing_else() {
        let base = std::env::temp_dir().join(format!("pado-storage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let host = DirHost(base.clone());
        // A task that is saved, with its browser profile; a profile whose task is gone; the user's own.
        write(&base.join("tasks/aaaa/live.json"), 10);
        write(&base.join("browser/live/profile/EBWebView/Default/Cookies"), 300);
        write(&base.join("browser/live/profile/EBWebView/WidevineCdm/4.10/widevinecdm.dll"), 2 * 1024 * 1024);
        write(&base.join("browser/live/profile/EBWebView/component_crx_cache/a.crx"), 1024 * 1024);
        write(&base.join("browser/personal/profile/EBWebView/WidevineCdm/4.10/widevinecdm.dll"), 2 * 1024 * 1024);
        write(&base.join("browser/gone/Default/Cookies"), 500);
        write(&base.join("browser/personal/Default/Cookies"), 700);
        write(&base.join("gate-log/2026-01-01.jsonl"), 40);
        write(&base.join("settings.json"), 5);
        for i in 0..SNAPSHOTS_KEPT + 3 {
            write(&base.join(format!("checkpoints/ffff/refs/pado/{i:04}")), 41);
        }

        let parts = usage(&host).unwrap();
        assert_eq!(parts[0].name, "browser");
        assert_eq!(parts.iter().find(|p| p.name == "browser").map(|p| (p.bytes, p.files)), Some((1500 + 5 * 1024 * 1024, 6)));

        // What clears itself at start-up: only what a task's browser fetches again. Tried on a copy
        // of the folder, so the rest of this test still sees it untouched.
        {
            let copy = DirHost(base.with_extension("auto"));
            let _ = std::fs::remove_dir_all(&copy.0);
            write(&copy.0.join("browser/t1/profile/EBWebView/Default/Cookies"), 300);
            write(&copy.0.join("browser/t1/profile/EBWebView/WidevineCdm/x.dll"), 2 * 1024 * 1024);
            write(&copy.0.join("browser/t2/profile/EBWebView/GrShaderCache/data"), 10);
            write(&copy.0.join("browser/personal/profile/EBWebView/WidevineCdm/x.dll"), 2 * 1024 * 1024);
            write(&copy.0.join("gate-log/2020-01-01.jsonl"), 40);
            let auto = clear_rebuildable(&copy).unwrap();
            assert_eq!((auto.removed, auto.bytes), (1, 2 * 1024 * 1024));
            assert!(copy.0.join("browser/t1/profile/EBWebView/Default/Cookies").is_file() && !copy.0.join("browser/t1/profile/EBWebView/WidevineCdm").exists());
            // Too little to bother with, the user's own profile, and everything that isn't a browser's own: left.
            assert!(copy.0.join("browser/t2/profile/EBWebView/GrShaderCache/data").is_file() && copy.0.join("browser/personal/profile/EBWebView/WidevineCdm/x.dll").is_file() && copy.0.join("gate-log/2020-01-01.jsonl").is_file());
            assert_eq!(clear_rebuildable(&copy).unwrap(), Cleaned::default());
            let _ = std::fs::remove_dir_all(&copy.0);
        }
        // Today nothing is old enough. What the live task's browser fetched for itself may go, and a
        // folder holds more snapshots than it keeps. The user's own profile isn't looked into.
        let today = plan(&host, SystemTime::now()).unwrap();
        assert_eq!(today.iter().map(|r| (r.why, r.count)).collect::<Vec<_>>(), [(Why::Rebuildable, 1), (Why::OldSnapshots, 3)]);
        assert!(today[0].path.ends_with("live") && today[0].bytes == 3 * 1024 * 1024);
        // Clearing it leaves the task's logins where they were.
        let cleared = clean(&host, &today[..1]).unwrap();
        assert_eq!((cleared.removed, cleared.bytes), (1, 3 * 1024 * 1024));
        assert!(base.join("browser/live/profile/EBWebView/Default/Cookies").is_file() && !base.join("browser/live/profile/EBWebView/WidevineCdm").exists());
        assert!(base.join("browser/personal/profile/EBWebView/WidevineCdm/4.10/widevinecdm.dll").is_file());

        // Two days on: the profile nobody owns may go. Its task's profile and the user's own stay.
        let later = SystemTime::now() + Duration::from_secs(2 * 24 * 3600);
        let soon = plan(&host, later).unwrap();
        assert_eq!(soon.iter().map(|r| r.why).collect::<Vec<_>>(), [Why::NoTask, Why::OldSnapshots]);
        assert!(soon[0].path.ends_with("gone") && soon[0].bytes == 500);

        // Two months on: the idle task's profile and the old log too. Never the user's own profile.
        let much_later = SystemTime::now() + Duration::from_secs(60 * 24 * 3600);
        let all = plan(&host, much_later).unwrap();
        let mut kinds: Vec<Why> = all.iter().map(|r| r.why).collect();
        kinds.sort_by_key(|k| format!("{k:?}"));
        assert_eq!(kinds, [Why::IdleTask, Why::NoTask, Why::OldLog, Why::OldSnapshots]);
        assert!(all.iter().all(|r| !r.path.ends_with("personal")));

        // A plan that names something outside its place removes nothing of it.
        let forged = vec![
            Removal { why: Why::NoTask, path: base.join("tasks").join("aaaa"), bytes: 1, count: 1 },
            Removal { why: Why::NoTask, path: base.join("browser").join("personal"), bytes: 1, count: 1 },
            Removal { why: Why::OldLog, path: base.join("settings.json"), bytes: 1, count: 1 },
        ];
        let refused = clean(&host, &forged).unwrap();
        assert!(refused.removed == 0 && refused.kept.len() == 3 && base.join("tasks/aaaa/live.json").is_file() && base.join("settings.json").is_file());

        let done = clean(&host, &all).unwrap();
        assert_eq!((done.removed, done.kept.len()), (1 + 1 + 1 + 3, 0));
        assert!(!base.join("browser/gone").exists() && !base.join("browser/live").exists() && !base.join("gate-log/2026-01-01.jsonl").exists());
        assert!(base.join("browser/personal/Default/Cookies").is_file() && base.join("browser/personal/profile/EBWebView/WidevineCdm").is_dir() && base.join("tasks/aaaa/live.json").is_file());
        assert_eq!(snapshots(&base.join("checkpoints/ffff")).len(), SNAPSHOTS_KEPT);
        // Nothing left to do.
        assert!(plan(&host, much_later).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// Each open folder's tasks, copies, snapshots and its tasks' browser profiles are counted
    /// for it, under the name the user knows it by.
    #[test]
    fn room_is_told_per_folder() {
        let base = std::env::temp_dir().join(format!("pado-storage-folders-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let host = DirHost(base.clone());
        let (one, two, gone) = ("/work/one", "/work/two", "/work/gone");
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(base.join("trusted-folders.json"), serde_json::to_string(&[one]).unwrap()).unwrap();
        let key = crate::folders::folder_key;
        // One: picked by the user; a task with a browser profile, a copy, snapshots.
        write(&base.join("tasks").join(key(one)).join("t1.json"), 100);
        write(&base.join("browser/t1/Default/Cookies"), 5000);
        write(&base.join("worktrees").join(key(one)).join("c1/a.txt"), 3000);
        write(&base.join("checkpoints").join(key(one)).join("objects/x"), 2000);
        // Data an earlier version kept under the old name counts for the same folder.
        write(&base.join("checkpoints").join(crate::folders::legacy_folder_key(one)).join("objects/y"), 400);
        // Two: not on the list, named from where its task worked.
        std::fs::create_dir_all(base.join("tasks").join(key(two))).unwrap();
        std::fs::write(base.join("tasks").join(key(two)).join("t2.json"), serde_json::json!({"agent": {"cwd": two}}).to_string()).unwrap();
        // Gone: nothing says which folder it was.
        write(&base.join("checkpoints").join(key(gone)).join("objects/z"), 700);
        // The user's own profile and a profile without a task are in no folder.
        write(&base.join("browser/personal/Default/Cookies"), 9000);
        write(&base.join("browser/orphan/Default/Cookies"), 9000);

        let folders = by_folder(&host).unwrap();
        let seen: Vec<(&str, u64)> = folders.iter().map(|f| (f.folder.as_str(), f.bytes)).collect();
        let two_bytes = std::fs::metadata(base.join("tasks").join(key(two)).join("t2.json")).unwrap().len();
        assert_eq!(seen, [(one, 10_500), ("", 700), (two, two_bytes)]);
        let parts: Vec<(&str, u64)> = folders[0].parts.iter().map(|p| (p.name.as_str(), p.bytes)).collect();
        assert_eq!(parts, [("browser", 5000), ("worktrees", 3000), ("checkpoints", 2400), ("tasks", 100)]);
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The compatibility screen's caches clear themselves while it is closed; an old tool version
    /// and a server nobody started for a month are offered, and go when the user says yes.
    #[test]
    fn webview_caches_old_tools_and_unused_servers() {
        let base = std::env::temp_dir().join(format!("pado-storage-servers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let host = DirHost(base.clone());
        let web = base.join("EBWebView");
        write(&web.join("Default/Preferences"), 10);
        write(&web.join("Default/Cookies"), 10);
        write(&web.join("Default/Cache/Cache_Data/data_1"), 2 * 1024 * 1024);
        write(&web.join("Default/Code Cache/js/x"), 1024);
        write(&web.join("lockfile"), 0);
        // The lock left by a closed screen goes; its caches go and its cookies stay.
        assert_eq!(clear_rebuildable(&host).unwrap(), Cleaned::default(), "not the task browsers' part");
        let auto = clear_compat_caches(&host).unwrap();
        assert_eq!(auto.removed, 1);
        assert!(web.join("Default/Cookies").is_file() && !web.join("Default/Cache").exists() && !web.join("Default/Code Cache").exists());

        let day = 24 * 3600 * 1000;
        let servers = base.join("servers");
        write(&servers.join("github-mcp-server/v1.0.0/github-mcp-server.exe"), 500);
        write(&servers.join(format!("github-mcp-server/v{}/github-mcp-server.exe", crate::servers::GITHUB_MCP_VERSION)), 500);
        write(&servers.join("csharp-ls/csharp-ls.exe"), 700);
        let now = SystemTime::now();
        let now_ms = now.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_millis() as u64;
        crate::servers::note_used(&servers, "python", now_ms - 40 * day);
        let planned = plan(&host, now).unwrap();
        let seen: Vec<(Why, String)> = planned.iter().map(|r| (r.why, r.path.file_name().unwrap().to_string_lossy().into_owned())).collect();
        assert_eq!(seen, [(Why::UnusedServer, "csharp-ls".to_string()), (Why::OldVersion, "v1.0.0".to_string())]);
        // A plan naming the version in use, or a server's folder somewhere else, removes nothing.
        let wrong = [
            Removal { why: Why::OldVersion, path: servers.join(format!("github-mcp-server/v{}", crate::servers::GITHUB_MCP_VERSION)), bytes: 1, count: 1 },
            Removal { why: Why::UnusedServer, path: base.join("csharp-ls"), bytes: 1, count: 1 },
        ];
        assert_eq!(clean(&host, &wrong).unwrap().kept.len(), 2);
        let done = clean(&host, &planned).unwrap();
        assert_eq!((done.removed, done.bytes), (2, 1200));
        assert!(!servers.join("csharp-ls").exists() && !servers.join("github-mcp-server/v1.0.0").exists());
        assert!(servers.join(format!("github-mcp-server/v{}", crate::servers::GITHUB_MCP_VERSION)).is_dir());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_profile_signed_in_to_the_users_account_is_offered() {
        let base = std::env::temp_dir().join(format!("pado-storage-signed-{}", std::process::id()));
        let host = DirHost(base.clone());
        let prefs = |dir: &str, accounts: &str| {
            let d = base.join("browser").join(dir).join("profile").join("Default");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("Preferences"), format!(r#"{{"account_info": {accounts}}}"#)).unwrap();
        };
        prefs("t-signed", r#"[{"email": "x"}]"#);
        prefs("t-clean", "[]");
        prefs("personal", r#"[{"email": "x"}]"#);
        let plan = plan(&host, SystemTime::now()).unwrap();
        let signed: Vec<_> = plan.iter().filter(|r| r.why == Why::SignedIn).collect();
        // Only the task's signed-in profile: never one without an account, never the user's own.
        assert_eq!(signed.len(), 1);
        assert!(signed[0].path.ends_with("t-signed"));
        assert_eq!(clean(&host, &plan.iter().filter(|r| r.why == Why::SignedIn).cloned().collect::<Vec<_>>()).unwrap().removed, 1);
        assert!(!base.join("browser").join("t-signed").exists() && base.join("browser").join("personal").exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
