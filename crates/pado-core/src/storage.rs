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
                if dir.file_name().is_some_and(|n| n == "EBWebView") && REBUILDABLE.contains(&entry.file_name().to_string_lossy().as_ref()) {
                    out.push(path);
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
        let home = base.join(match item.why {
            Why::NoTask | Why::IdleTask | Why::Rebuildable | Why::SignedIn => "browser",
            Why::OldLog => "gate-log",
            Why::OldSnapshots => "checkpoints",
            Why::UnusedTool => "tools",
        });
        let name = item.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if item.path.parent() != Some(home.as_path()) || name.is_empty() || OWN_PROFILES.contains(&name.as_str()) {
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
