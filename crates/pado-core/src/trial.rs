//! Trying a task's copy out before it is brought in. Each task was checked on its own, in its
//! copy, with the folder as it was when the copy was made; what the folder holds now may have
//! moved on. So, before the work comes into the open folder, it is put together with the folder
//! as it stands (its last commit and its uncommitted changes) in a throwaway checkout, and the
//! project's confirmed test command runs there. The open folder and the task's copy are left as
//! they were whatever happens.
//!
//! A checkout holds only what git tracks, so the folder's dependency folders (`node_modules`,
//! a Python `.venv`) are linked in, not copied, and a Rust build writes to the folder's own
//! `target`. Its ignored `.env` files are put in as for a task's copy.
//!
//! The shell calls this off its UI thread, for a `root` that `places::check_place` allowed and a
//! `path` that `places::in_copies` confirmed.
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::Host;
use crate::folders::folder_key;
use crate::proc::hidden_command;
use crate::testrun::Run;
use crate::worktree::{git, ok};

/// One trial at a time: the checkout sits at a fixed place per folder, so a build there can be
/// picked up again by the next trial instead of starting over.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// Folders a test needs that git doesn't track, linked from the folder into the trial checkout.
const LINKED: [&str; 3] = ["node_modules", ".venv", "venv"];

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
pub struct Trial {
    /// Files the task changed, relative to the repository's top folder.
    pub files: Vec<String>,
    /// Files that would get conflict markers coming into the folder as it stands. Tests don't run
    /// then: the folder's version and the task's need to be put together by someone first.
    pub conflicts: Vec<String>,
    /// The confirmed test command's run over the two together; None when there were conflicts,
    /// no changes, or no confirmed command.
    pub test: Option<Run>,
    /// The dependency folders linked in for the run, relative to the repository's top folder.
    pub linked: Vec<String>,
}

/// Puts what the task changed in its copy `path` since `base` together with the folder `root` as
/// it stands, in a checkout of its own, and runs the confirmed test command there.
pub fn run(host: &dyn Host, root: &str, path: &str, base: &str) -> Result<Trial, String> {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let top = ok(git(root, &["rev-parse", "--show-toplevel"], None)?)?;
    let prefix = ok(git(root, &["rev-parse", "--show-prefix"], None)?)?;
    let prefix = prefix.trim_end_matches('/');
    let dir = host.data_dir()?.join("trials").join(folder_key(root)).join("merge");
    let place = |d: &Path| if prefix.is_empty() { d.to_path_buf() } else { d.join(prefix) };
    // One an earlier trial could not take away (the app closed during it).
    clear(&top, &dir, &place(&dir))?;
    let state = folder_state(&top)?;
    let dir_text = dir.to_string_lossy().into_owned();
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    ok(git(&top, &["worktree", "add", "--detach", "--quiet", &dir_text, &state], None)?)?;
    let tried = (|| -> Result<Trial, String> {
        let (files, conflicts) = crate::worktree::bring(&dir_text, path, base)?;
        let mut trial = Trial { files, conflicts, ..Default::default() };
        if trial.files.is_empty() || !trial.conflicts.is_empty() || crate::testrun::info(host, root).command.is_none() {
            return Ok(trial);
        }
        crate::worktree::carry_settings(&top, &dir);
        trial.linked = link_dependencies(Path::new(&top), &dir, prefix);
        let cwd = place(&dir).to_string_lossy().into_owned();
        trial.test = Some(crate::testrun::run_with(host, &cwd, &build_output(Path::new(&top), Path::new(root)))?);
        Ok(trial)
    })();
    let cleared = clear(&top, &dir, &place(&dir));
    let trial = tried?;
    cleared?;
    Ok(trial)
}

/// The folder as it stands, as a commit nothing points to: its last commit with its uncommitted
/// changes and the files git would add (not the ignored ones). The folder's own index and files
/// are not touched: a separate index file is used.
fn folder_state(top: &str) -> Result<String, String> {
    let index = std::env::temp_dir().join(format!("pado-trial-index-{}", std::process::id()));
    let _ = std::fs::remove_file(&index);
    let with_index = |args: &[&str]| -> Result<String, String> {
        let out = hidden_command("git")
            .args(["-C", top, "-c", "core.fsmonitor=false", "-c", "user.name=Pado", "-c", "user.email=pado@localhost"])
            .args(args)
            .env("GIT_INDEX_FILE", &index)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("git을 실행하지 못했어요: {e}"))?;
        ok(out)
    };
    let made = (|| -> Result<String, String> {
        with_index(&["read-tree", "HEAD"])?;
        with_index(&["add", "--all"])?;
        let tree = with_index(&["write-tree"])?;
        with_index(&["commit-tree", &tree, "-p", "HEAD", "-m", "Pado: 합쳐 보기"])
    })();
    let _ = std::fs::remove_file(&index);
    made
}

/// Links the folder's dependency folders into the trial checkout `dir`: at the repository's top
/// and at the open folder's place in it. Only ones the checkout doesn't have.
fn link_dependencies(top: &Path, dir: &Path, prefix: &str) -> Vec<String> {
    let mut places = vec![String::new()];
    if !prefix.is_empty() {
        places.push(format!("{prefix}/"));
    }
    let mut linked = vec![];
    for at in &places {
        for name in LINKED {
            let rel = format!("{at}{name}");
            let (from, to) = (top.join(&rel), dir.join(&rel));
            if from.is_dir() && std::fs::symlink_metadata(&to).is_err() && crate::space::link(&from, &to).is_ok() {
                linked.push(rel);
            }
        }
    }
    linked
}

/// Where a Rust build in the trial writes: the folder's own `target`, so what is built already
/// is used again, and nothing new piles up beside it except the trial checkout's own crates.
fn build_output(top: &Path, root: &Path) -> Vec<(String, String)> {
    [root, top]
        .iter()
        .find(|d| d.join("Cargo.toml").is_file() && d.join("target").is_dir())
        .map(|d| vec![("CARGO_TARGET_DIR".to_string(), d.join("target").to_string_lossy().into_owned())])
        .unwrap_or_default()
}


/// Takes the trial checkout away. The dependency links go first, on their own, so removing the
/// checkout can never reach into the folder's dependencies; if one can't be taken away, the
/// checkout stays.
fn clear(top: &str, dir: &Path, place: &Path) -> Result<(), String> {
    if std::fs::symlink_metadata(dir).is_err() {
        let _ = git(top, &["worktree", "prune"], None);
        return Ok(());
    }
    let mut spots: Vec<PathBuf> = LINKED.iter().map(|n| dir.join(n)).collect();
    if place != dir {
        spots.extend(LINKED.iter().map(|n| place.join(n)));
    }
    for spot in spots {
        let Ok(meta) = std::fs::symlink_metadata(&spot) else { continue };
        if meta.file_type().is_symlink() && std::fs::remove_file(&spot).is_err() && std::fs::remove_dir(&spot).is_err() {
            return Err(format!("합쳐 본 복사본의 연결을 지우지 못했어요: {}", spot.display()));
        }
    }
    let dir_text = dir.to_string_lossy();
    let _ = git(top, &["worktree", "remove", "--force", &dir_text], None);
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let _ = git(top, &["worktree", "prune"], None);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::DirHost;

    // Only the trial below needs a repository; it runs where its POSIX test command does.
    #[cfg(unix)]
    fn run_git(dir: &Path, args: &[&str]) {
        let out = git(&dir.to_string_lossy(), args, None).unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    #[cfg(unix)]
    fn status(dir: &Path) -> String {
        String::from_utf8_lossy(&git(&dir.to_string_lossy(), &["status", "--porcelain", "--untracked-files=all"], None).unwrap().stdout).into_owned()
    }

    /// Work that passed its tests on its own fails them once it meets what the folder did
    /// meanwhile; the trial says so, and neither the folder nor the copy changes. (The stand-in
    /// test command is a POSIX shell line.)
    #[cfg(unix)]
    #[test]
    fn work_is_tried_with_the_folder_as_it_stands() {
        let base = std::env::temp_dir().join(format!("pado-core-trial-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let host = DirHost(base.join("data"));
        let repo = base.join("repo");
        std::fs::create_dir_all(repo.join("node_modules/dep")).unwrap();
        let root = repo.to_string_lossy().into_owned();
        run_git(&repo, &["init", "--quiet"]);
        for (k, v) in [("user.name", "t"), ("user.email", "t@localhost"), ("core.autocrlf", "false"), ("commit.gpgsign", "false")] {
            run_git(&repo, &["config", k, v]);
        }
        // The "test": every name used in use.txt must be defined in defs.txt, and the dependency
        // folder (which git ignores) must be there.
        std::fs::write(repo.join("defs.txt"), "alpha\n").unwrap();
        std::fs::write(repo.join("use.txt"), "alpha\n").unwrap();
        std::fs::write(repo.join("other.txt"), "one\ntwo\nthree\n").unwrap();
        std::fs::write(repo.join(".gitignore"), "node_modules/\n").unwrap();
        std::fs::write(repo.join("node_modules/dep/ok"), "").unwrap();
        run_git(&repo, &["add", "--all"]);
        run_git(&repo, &["commit", "--quiet", "-m", "init"]);
        let check = "test -f node_modules/dep/ok && while read n; do grep -qx \"$n\" defs.txt || { echo \"missing $n\"; exit 1; }; done < use.txt";

        // No confirmed command: the work is put together, nothing runs.
        let copy = crate::worktree::create(&host, &root, "t-1").unwrap();
        let work = Path::new(&copy.cwd);
        std::fs::write(work.join("use.txt"), "alpha\nbeta\n").unwrap();
        std::fs::write(work.join("defs.txt"), "alpha\nbeta\n").unwrap();
        let tried = run(&host, &root, &copy.path, &copy.base).unwrap();
        assert_eq!((tried.files.len(), tried.conflicts.len(), tried.test.is_none()), (2, 0, true));

        // On its own the work passes; with the folder as it stands it does too.
        crate::testrun::store(&host, &root, Some(check)).unwrap();
        let tried = run(&host, &root, &copy.path, &copy.base).unwrap();
        let test = tried.test.clone().unwrap();
        assert!(test.success, "{}", test.output);
        assert_eq!(tried.linked, ["node_modules"]);

        // Meanwhile the folder (uncommitted, and a new file git doesn't know yet) takes "beta"
        // out of the definitions the work relies on.
        std::fs::write(repo.join("defs.txt"), "alpha\n\ngamma\n").unwrap();
        std::fs::write(repo.join("notes.txt"), "new\n").unwrap();
        // The work now leaves the definitions alone and only adds a use of "beta".
        std::fs::write(work.join("defs.txt"), "alpha\n").unwrap();
        std::fs::write(work.join("use.txt"), "alpha\nbeta\n").unwrap();
        let before = (status(&repo), std::fs::read_to_string(repo.join("defs.txt")).unwrap());
        let tried = run(&host, &root, &copy.path, &copy.base).unwrap();
        let test = tried.test.clone().unwrap();
        assert!(!test.success && test.output.contains("missing beta"), "{test:?}");
        // The folder and its dependencies are as they were; the copy still has its work waiting.
        assert_eq!((status(&repo), std::fs::read_to_string(repo.join("defs.txt")).unwrap()), before);
        assert!(repo.join("node_modules/dep/ok").exists());
        assert!(!crate::worktree::unapplied(&copy.path).unwrap().is_empty());
        assert!(!host.0.join("trials").join(folder_key(&root)).join("merge").exists());

        // Both changed the same line: a conflict, told before anything is written in the folder.
        std::fs::write(repo.join("other.txt"), "one\nTWO (folder)\nthree\n").unwrap();
        std::fs::write(work.join("other.txt"), "one\nTWO (task)\nthree\n").unwrap();
        let tried = run(&host, &root, &copy.path, &copy.base).unwrap();
        assert_eq!((tried.conflicts.as_slice(), tried.test.is_none()), (["other.txt".to_string()].as_slice(), true));
        assert_eq!(std::fs::read_to_string(repo.join("other.txt")).unwrap(), "one\nTWO (folder)\nthree\n");

        crate::worktree::remove_copy(&host, &root, &copy.path, Some(&copy.cwd)).unwrap();
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A repository whose folder name holds `&` gets its dependencies linked, and nothing of the
    /// name runs as a command (cmd would run `mkdir,injected\…` after it, unquoted).
    #[test]
    fn a_repository_name_is_never_read_as_a_command() {
        let base = std::env::temp_dir().join(format!("pado-core-trial-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (top, dir) = (base.join("r&mkdir,injected"), base.join("merge"));
        std::fs::create_dir_all(top.join("app").join("node_modules")).unwrap();
        std::fs::create_dir_all(top.join("node_modules")).unwrap();
        std::fs::create_dir_all(dir.join("app")).unwrap();
        let here = std::env::current_dir().unwrap();
        assert_eq!(link_dependencies(&top, &dir, "app"), ["node_modules", "app/node_modules"]);
        assert!(!here.join("injected").exists() && !base.join("injected").exists(), "the name ran as a command");
        clear(&top.to_string_lossy(), &dir, &dir.join("app")).unwrap();
        assert!(top.join("node_modules").is_dir() && top.join("app").join("node_modules").is_dir());
        let _ = std::fs::remove_dir_all(&base);
    }
}
