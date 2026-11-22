//! A separate working copy per task (git worktree), so an agent can work without touching the
//! open folder. Worktrees live in the app's data folder and start detached at the folder's latest
//! commit, so no branches pile up in the project. Applying copies the task's result into the open
//! folder as uncommitted changes.
//!
//! Everything here runs git and waits for it. The shell calls these off its UI thread, for a
//! `root` that `places::check_place` allowed and a `path` that `places::in_copies` confirmed
//! (removing deletes that folder).
use serde::Serialize;
use std::io::Write;
use std::process::{Output, Stdio};

use crate::Host;
use crate::folders::{folder_key, legacy_folder_key};
use crate::proc::hidden_command;

/// How many copies one folder may have at a time. Each is a checkout of the whole repository, so
/// past this a new one is refused until a finished task's copy is brought in or deleted.
pub const MAX_COPIES: usize = 12;

/// A copy this young is never cleaned up as a leftover.
const FRESH: std::time::Duration = std::time::Duration::from_secs(600);

/// Names temporary merge folders apart when several applies run at once.
static MERGE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[derive(Serialize, Debug)]
pub struct Worktree {
    /// The worktree itself (a copy of the whole repository).
    pub path: String,
    /// Where the agent works: the open folder's place inside the worktree.
    pub cwd: String,
    pub base: String,
    /// The settings files git doesn't know (`.env`…) that were put into a new copy, relative to
    /// the repository's top folder.
    pub carried: Vec<String>,
}

/// The most settings files a new copy is given, and the most one may hold.
pub const MAX_CARRIED: usize = 20;
const MAX_CARRIED_BYTES: u64 = 64 * 1024;

/// Puts the repository's `.env` and `.env.*` files that git ignores into a new copy, so what the
/// task runs there (a dev server, tests) finds its settings. Only ignored ones: an untracked file
/// git would list comes back with the task's result, and these must not. Not from dependency or
/// build folders, not links, not big ones. They go away with the copy.
pub(crate) fn carry_settings(top: &str, copy: &std::path::Path) -> Vec<String> {
    let Ok(Ok(listed)) = git(top, &["ls-files", "--others", "--ignored", "--exclude-standard", "-z", "--", ":(glob)**/.env", ":(glob)**/.env.*"], None).map(ok) else { return vec![] };
    let mut carried = vec![];
    for rel in listed.split('\0').filter(|p| !p.is_empty()) {
        if carried.len() >= MAX_CARRIED {
            break;
        }
        let parts: Vec<&str> = rel.split('/').collect();
        if parts.iter().any(|p| *p == ".." || p.is_empty()) || parts[..parts.len() - 1].iter().any(|p| ["node_modules", "target", "dist", "build", "vendor", ".git", ".venv", "venv"].contains(p)) {
            continue;
        }
        let from = std::path::Path::new(top).join(rel);
        let to = copy.join(rel);
        let plain = std::fs::symlink_metadata(&from).map(|m| m.is_file() && m.len() <= MAX_CARRIED_BYTES).unwrap_or(false);
        if !plain || to.exists() {
            continue;
        }
        if to.parent().map(std::fs::create_dir_all).is_some_and(|made| made.is_ok()) && std::fs::copy(&from, &to).is_ok() {
            carried.push(rel.to_string());
        }
    }
    carried
}

#[derive(Serialize, Debug)]
pub struct Applied {
    /// Files the task changed, relative to the folder.
    pub files: Vec<String>,
    /// Files that already differed in the folder and now hold conflict markers.
    pub conflicts: Vec<String>,
    /// Where the next apply starts from, so a later turn brings only its own changes.
    pub base: String,
}

/// Merges the task's version of one file into the folder's version, both changed since `base`.
/// Returns false when the result holds conflict markers, or when the file was added or deleted on
/// one side (then the folder's file is left as it was).
fn merge_file(root: &str, path: &str, base: &str, file: &str) -> Result<bool, String> {
    let ours_path = std::path::Path::new(root).join(file);
    let original = git(path, &["show", &format!("{base}:{file}")], None)?;
    let (Ok(ours), Ok(theirs), true) = (
        std::fs::read(&ours_path),
        std::fs::read(std::path::Path::new(path).join(file)),
        original.status.success(),
    ) else {
        return Ok(false);
    };
    // Only text merges; line endings may differ between checkouts, so merge with LF and give the
    // result the folder file's own line endings.
    let text = |b: &[u8]| String::from_utf8(b.to_vec()).ok().map(|s| s.replace("\r\n", "\n"));
    let (Some(o), Some(b), Some(t)) = (text(&ours), text(&original.stdout), text(&theirs)) else {
        return Ok(false);
    };
    let seq = MERGE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("pado-merge-{}-{seq}", std::process::id()));
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let names = ["ours", "base", "theirs"].map(|n| dir.join(n));
    for (p, s) in names.iter().zip([&o, &b, &t]) {
        std::fs::write(p, s).map_err(|e| e.to_string())?;
    }
    let [po, pb, pt] = names.each_ref().map(|p| p.to_string_lossy().into_owned());
    // The exit code counts the conflicts (up to 127; errors are negative, i.e. 255 here); the
    // merged text, with markers, comes on stdout.
    let merged = git(root, &["merge-file", "-p", "-L", "내 폴더", "-L", "원래", "-L", "에이전트", &po, &pb, &pt], None);
    let _ = std::fs::remove_dir_all(&dir);
    let merged = merged?;
    let Some(code) = merged.status.code().filter(|c| (0..128).contains(c)) else {
        return Err(String::from_utf8_lossy(&merged.stderr).trim().to_string());
    };
    let mut result = String::from_utf8_lossy(&merged.stdout).into_owned();
    if ours.windows(2).any(|w| w == b"\r\n") {
        result = result.replace('\n', "\r\n");
    }
    std::fs::write(&ours_path, result).map_err(|e| e.to_string())?;
    Ok(code == 0)
}

/// Records the applied state inside the worktree (a detached commit, no branch).
fn mark_applied(path: &str) -> Result<String, String> {
    ok(git(path, &["-c", "user.name=Pado", "-c", "user.email=pado@localhost", "commit", "--quiet", "--no-verify", "-m", "Pado: 원래 폴더에 적용함"], None)?)?;
    ok(git(path, &["rev-parse", "HEAD"], None)?)
}

/// Runs git in `dir`, with `input` on its stdin when given. The folder's config doesn't get to
/// run a program of its own on `status` (core.fsmonitor).
pub fn git(dir: &str, args: &[&str], input: Option<&[u8]>) -> Result<Output, String> {
    let mut child = hidden_command("git")
        .args(["-C", dir, "-c", "core.fsmonitor=false"])
        .args(args)
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("git을 실행하지 못했어요: {e}"))?;
    if let (Some(data), Some(mut stdin)) = (input, child.stdin.take()) {
        stdin.write_all(data).map_err(|e| e.to_string())?;
    }
    child.wait_with_output().map_err(|e| e.to_string())
}

pub(crate) fn ok(out: Output) -> Result<String, String> {
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn lines(s: &str) -> Vec<String> {
    s.lines().filter(|l| !l.is_empty()).map(String::from).collect()
}

/// Whether the folder is a git repository with at least one commit to start from.
pub fn supported(root: &str) -> bool {
    git(root, &["rev-parse", "--verify", "--quiet", "HEAD"], None).map(|o| o.status.success()).unwrap_or(false)
}

/// Makes a task's copy of the repository `root` belongs to, at its latest commit.
pub fn create(host: &dyn Host, root: &str, name: &str) -> Result<Worktree, String> {
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(format!("잘못된 작업 공간 이름: {name}"));
    }
    let copies = host.data_dir()?.join("worktrees").join(folder_key(root));
    if std::fs::read_dir(&copies).into_iter().flatten().flatten().filter(|e| e.path().is_dir()).count() >= MAX_COPIES {
        return Err(format!("이 폴더의 작업 복사본이 {MAX_COPIES}개예요. 끝난 작업의 복사본을 가져오거나 지워 주세요"));
    }
    let base = ok(git(root, &["rev-parse", "HEAD"], None)?)?;
    let dir = copies.join(name);
    let path = dir.to_string_lossy().into_owned();
    // The open folder may be a subfolder of the repository.
    let prefix = ok(git(root, &["rev-parse", "--show-prefix"], None)?)?;
    ok(git(root, &["worktree", "add", "--detach", "--quiet", &path, &base], None)?)?;
    let cwd = dir.join(prefix.trim_end_matches('/')).to_string_lossy().into_owned();
    let carried = ok(git(root, &["rev-parse", "--show-toplevel"], None)?).map(|top| carry_settings(&top, &dir)).unwrap_or_default();
    Ok(Worktree { path, cwd: cwd.trim_end_matches(['\\', '/']).to_string(), base, carried })
}

/// Brings everything the task changed since `base` into the open folder, without committing.
pub fn apply(root: &str, path: &str, base: &str) -> Result<Applied, String> {
    let (files, conflicts) = bring(root, path, base)?;
    if files.is_empty() {
        return Ok(Applied { files, conflicts, base: base.to_string() });
    }
    Ok(Applied { files, conflicts, base: mark_applied(path)? })
}

/// Writes what the task changed in its copy `path` since `base` into the working files of the
/// checkout `root` belongs to: the changed files and the ones left with conflict markers. The copy
/// is not marked as brought in, so this also serves to try the work out somewhere else first.
pub(crate) fn bring(root: &str, path: &str, base: &str) -> Result<(Vec<String>, Vec<String>), String> {
    // Patch paths are relative to the repository's top folder.
    let root = ok(git(root, &["rev-parse", "--show-toplevel"], None)?)?;
    ok(git(path, &["add", "--all"], None)?)?;
    let files = lines(&ok(git(path, &["diff", "--no-ext-diff", "--cached", "--name-only", base], None)?)?);
    if files.is_empty() {
        return Ok((files, vec![]));
    }
    let patch = git(path, &["diff", "--no-ext-diff", "--no-textconv", "--cached", "--binary", base], None)?;
    if !patch.status.success() {
        return Err(String::from_utf8_lossy(&patch.stderr).trim().to_string());
    }
    // A clean apply leaves the index alone; only when the folder moved on do we need a merge.
    if git(&root, &["apply", "--whitespace=nowarn", "-"], Some(&patch.stdout))?.status.success() {
        return Ok((files, vec![]));
    }
    // File by file: patch what still applies, three-way merge the rest. (`apply --3way` would
    // refuse files with uncommitted changes, which is exactly the state after an earlier apply.)
    let mut conflicts = vec![];
    for file in &files {
        // --include takes a pattern: escape the characters that would make the name one.
        let mut literal = String::new();
        for c in file.chars() {
            if "*?[\\".contains(c) {
                literal.push('\\');
            }
            literal.push(c);
        }
        let one = git(&root, &["apply", "--whitespace=nowarn", &format!("--include={literal}"), "-"], Some(&patch.stdout))?;
        if !one.status.success() && !merge_file(&root, path, base, file)? {
            conflicts.push(file.clone());
        }
    }
    Ok((files, conflicts))
}

/// Worktrees of this folder left from an earlier run (tasks only live while the app runs). Ones
/// with nothing unapplied are deleted; the rest are returned so their work can still be kept.
pub fn leftovers(host: &dyn Host, root: &str, owned: &[String]) -> Result<Vec<Worktree>, String> {
    let base = host.data_dir()?.join("worktrees");
    // Opening the folder moves worktrees to the new folder name (taskstore.rs); one that was
    // in use then is still under the name earlier versions used, so look there too.
    let mut keys = vec![folder_key(root), legacy_folder_key(root)];
    keys.dedup();
    let entries = keys.iter().filter_map(|k| std::fs::read_dir(base.join(k)).ok()).flatten();
    // The open folder's place in the repository, so a kept task works where it did before.
    let prefix = ok(git(root, &["rev-parse", "--show-prefix"], None)?).unwrap_or_default();
    let mut kept = vec![];
    for entry in entries.flatten() {
        let path = entry.path().to_string_lossy().into_owned();
        // Saved tasks still use these.
        if owned.iter().any(|o| o.eq_ignore_ascii_case(&path)) {
            continue;
        }
        let changed = git(&path, &["status", "--porcelain"], None).ok().filter(|o| o.status.success()).map(|o| !o.stdout.is_empty());
        match changed {
            Some(true) => {
                let base = ok(git(&path, &["rev-parse", "HEAD"], None)?)?;
                let cwd = entry.path().join(prefix.trim_end_matches('/')).to_string_lossy().into_owned();
                kept.push(Worktree { cwd: cwd.trim_end_matches(['\\', '/']).to_string(), path, base, carried: vec![] });
            }
            // Just made: another window may be starting a task in it whose record isn't saved yet.
            _ if entry.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age < FRESH) => {}
            // Clean, or no longer a working copy at all.
            _ => {
                crate::checkpoint::forget(host, &path);
                let _ = git(root, &["worktree", "remove", "--force", &path], None);
                let _ = std::fs::remove_dir_all(&path);
            }
        }
    }
    let _ = git(root, &["worktree", "prune"], None);
    Ok(kept)
}

/// Files changed in the worktree since its last apply, i.e. what deleting it would lose.
pub fn unapplied(path: &str) -> Result<Vec<String>, String> {
    // -z: names unquoted, and a rename's old name as the next entry. Not through `ok`, which
    // would trim the leading space of the first status (" M file").
    let out = git(path, &["status", "--porcelain", "-z", "--untracked-files=all"], None)?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut entries = text.split('\0').filter(|e| !e.is_empty());
    let mut files = vec![];
    while let Some(e) = entries.next() {
        if e.len() <= 3 {
            continue;
        }
        files.push(e[3..].to_string());
        if e.starts_with(['R', 'C']) {
            entries.next();
        }
    }
    Ok(files)
}

/// One file a folder holds differently from its last commit.
#[derive(Clone, Debug, PartialEq)]
pub struct Uncommitted {
    /// Relative to the folder, with forward slashes.
    pub path: String,
    /// "A" new (also one git doesn't know yet), "M" changed, "D" deleted.
    pub status: String,
    /// The text it had in the last commit; None for a new file, or one that isn't text.
    pub before: Option<String>,
}

/// How much of a committed file's text is read for a comparison.
const BEFORE_CHARS: usize = 400_000;

/// What the folder holds that its last commit does not: changed, new and deleted files, the
/// first `most` of them with the text each had in the last commit, and how many there are in
/// all. Only what is under the folder, when the repository starts above it. Reads only.
pub fn uncommitted(path: &str, most: usize) -> Result<(Vec<Uncommitted>, usize), String> {
    // Names come relative to the repository's top; the folder may be below it.
    let prefix = ok(git(path, &["rev-parse", "--show-prefix"], None)?)?;
    let out = git(path, &["status", "--porcelain", "-z", "--untracked-files=all", "--", "."], None)?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut entries = text.split('\0').filter(|e| !e.is_empty());
    let mut found = vec![];
    while let Some(e) = entries.next() {
        if e.len() <= 3 || !e.is_char_boundary(3) {
            continue;
        }
        let (code, name) = e.split_at(3);
        // A rename or copy is followed by the name it had: the new name is a new file here.
        let moved = code.starts_with(['R', 'C']);
        if moved {
            entries.next();
        }
        let Some(rel) = name.strip_prefix(prefix.as_str()) else { continue };
        let status = if moved || code.starts_with("??") || code.starts_with('A') { "A" } else if code[..2].contains('D') { "D" } else { "M" };
        found.push((rel.to_string(), status));
    }
    let total = found.len();
    let files = found.into_iter().take(most).map(|(rel, status)| {
        let before = if status == "A" { None } else { git(path, &["show", &format!("HEAD:./{rel}")], None).ok().filter(|o| o.status.success()).and_then(|o| String::from_utf8(o.stdout).ok()).map(|t| t.chars().take(BEFORE_CHARS).collect()) };
        Uncommitted { path: rel, status: status.to_string(), before }
    }).collect();
    Ok((files, total))
}

/// Deletes a task's copy and its snapshots (`cwd`: where its agent worked). Callers have checked
/// both folders.
pub fn remove_copy(host: &dyn Host, root: &str, path: &str, cwd: Option<&str>) -> Result<(), String> {
    crate::checkpoint::forget(host, path);
    if let Some(cwd) = cwd {
        crate::checkpoint::forget(host, cwd);
    }
    // git may unregister the worktree and still fail to delete a folder that is in use.
    let _ = git(root, &["worktree", "remove", "--force", path], None);
    if std::path::Path::new(path).exists() {
        std::fs::remove_dir_all(path).map_err(|e| e.to_string())?;
    }
    let _ = git(root, &["worktree", "prune"], None);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DirHost;
    use std::path::Path;

    fn run(dir: &Path, args: &[&str]) {
        let out = git(&dir.to_string_lossy(), args, None).unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    }

    /// What a folder holds that its last commit does not, also from a folder below the top.
    #[test]
    fn uncommitted_changes_are_listed_with_what_was_committed() {
        let base = std::env::temp_dir().join(format!("pado-core-uncommitted-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let repo = base.join("repo");
        std::fs::create_dir_all(repo.join("sub")).unwrap();
        let root = repo.to_string_lossy().into_owned();
        assert!(uncommitted(&root, 10).is_err(), "not a repository");
        run(&repo, &["init", "--quiet"]);
        for (k, v) in [("user.name", "t"), ("user.email", "t@localhost"), ("core.autocrlf", "false"), ("commit.gpgsign", "false")] {
            run(&repo, &["config", k, v]);
        }
        std::fs::write(repo.join("a.txt"), "one\n").unwrap();
        std::fs::write(repo.join("gone.txt"), "bye\n").unwrap();
        std::fs::write(repo.join("sub/in.txt"), "in\n").unwrap();
        run(&repo, &["add", "--all"]);
        run(&repo, &["commit", "--quiet", "-m", "init"]);
        assert_eq!(uncommitted(&root, 10).unwrap(), (vec![], 0));
        std::fs::write(repo.join("a.txt"), "one\ntwo\n").unwrap();
        std::fs::remove_file(repo.join("gone.txt")).unwrap();
        std::fs::write(repo.join("new file.txt"), "new\n").unwrap();
        std::fs::write(repo.join("sub/in.txt"), "changed\n").unwrap();
        let (mut files, total) = uncommitted(&root, 10).unwrap();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let seen: Vec<(&str, &str, Option<&str>)> = files.iter().map(|f| (f.path.as_str(), f.status.as_str(), f.before.as_deref())).collect();
        assert_eq!(seen, [("a.txt", "M", Some("one\n")), ("gone.txt", "D", Some("bye\n")), ("new file.txt", "A", None), ("sub/in.txt", "M", Some("in\n"))]);
        assert_eq!(total, 4);
        // Only the first few are read, and the count still says how many there are.
        let (few, total) = uncommitted(&root, 1).unwrap();
        assert_eq!((few.len(), total), (1, 4));
        // From a folder below the top: only what is under it, named from it.
        let (below, total) = uncommitted(&repo.join("sub").to_string_lossy(), 10).unwrap();
        assert_eq!((below.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), below[0].before.as_deref(), total), (vec!["in.txt"], Some("in\n"), 1));
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A task works in its own copy; its result comes into the folder uncommitted, a file the
    /// folder changed meanwhile is merged, and the copy goes away afterwards.
    #[test]
    fn a_task_copy_is_made_applied_and_removed() {
        let base = std::env::temp_dir().join(format!("pado-core-worktree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let host = DirHost(base.join("data"));
        let repo = base.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let root = repo.to_string_lossy().into_owned();
        assert!(!supported(&root), "not a repository yet");
        run(&repo, &["init", "--quiet"]);
        for (k, v) in [("user.name", "t"), ("user.email", "t@localhost"), ("core.autocrlf", "false"), ("commit.gpgsign", "false")] {
            run(&repo, &["config", k, v]);
        }
        std::fs::write(repo.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        std::fs::write(repo.join("b.txt"), "b\n").unwrap();
        std::fs::write(repo.join(".gitignore"), ".env*\nnode_modules/\n").unwrap();
        run(&repo, &["add", "--all"]);
        run(&repo, &["commit", "--quiet", "-m", "init"]);
        assert!(supported(&root));
        // Settings git ignores: the copy gets the small ones outside dependency folders.
        for dir in ["web", "node_modules/pkg"] {
            std::fs::create_dir_all(repo.join(dir)).unwrap();
        }
        std::fs::write(repo.join(".env"), "KEY=1\n").unwrap();
        std::fs::write(repo.join("web/.env.local"), "PORT=5173\n").unwrap();
        std::fs::write(repo.join("node_modules/pkg/.env"), "X=1\n").unwrap();
        std::fs::write(repo.join(".env.big"), vec![b'x'; 70 * 1024]).unwrap();
        std::fs::write(repo.join("web/env.txt"), "not a settings file\n").unwrap();

        assert!(create(&host, &root, "../x").is_err(), "a name can't leave the copies folder");
        // A folder's copies stop at their limit.
        let slots = host.0.join("worktrees").join(folder_key(&root));
        for n in 0..MAX_COPIES {
            std::fs::create_dir_all(slots.join(format!("full-{n}"))).unwrap();
        }
        assert!(create(&host, &root, "t-0").unwrap_err().contains("복사본"));
        std::fs::remove_dir_all(&slots).unwrap();
        let copy = create(&host, &root, "t-1").unwrap();
        assert!(crate::places::in_copies(&host, &copy.path));
        let work = Path::new(&copy.cwd);
        let mut carried = copy.carried.clone();
        carried.sort();
        assert_eq!(carried, [".env", "web/.env.local"]);
        assert_eq!(std::fs::read_to_string(work.join("web/.env.local")).unwrap(), "PORT=5173\n");
        assert!(!work.join(".env.big").exists() && !work.join("node_modules").exists() && !work.join("web/env.txt").exists());
        std::fs::remove_file(repo.join("web/env.txt")).unwrap();
        // The agent changes two files and adds one; the user changes another line of a.txt meanwhile.
        std::fs::write(work.join("a.txt"), "one\ntwo\nTHREE\n").unwrap();
        std::fs::write(work.join("b.txt"), "b changed\n").unwrap();
        std::fs::write(work.join("new.txt"), "new\n").unwrap();
        std::fs::write(repo.join("a.txt"), "ONE\ntwo\nthree\n").unwrap();
        let mut waiting = unapplied(&copy.path).unwrap();
        waiting.sort();
        assert_eq!(waiting, ["a.txt", "b.txt", "new.txt"]);

        let applied = apply(&root, &copy.path, &copy.base).unwrap();
        assert_eq!(applied.files.len(), 3);
        assert!(applied.conflicts.is_empty(), "{:?}", applied.conflicts);
        let text = |f: &str| std::fs::read_to_string(repo.join(f)).unwrap();
        assert_eq!((text("a.txt").as_str(), text("b.txt").as_str(), text("new.txt").as_str()), ("ONE\ntwo\nTHREE\n", "b changed\n", "new\n"));
        assert!(unapplied(&copy.path).unwrap().is_empty());
        // Nothing new since: the next apply brings nothing.
        assert!(apply(&root, &copy.path, &applied.base).unwrap().files.is_empty());

        // A copy no saved task owns, with nothing unapplied, is cleaned up; an owned one stays.
        assert!(leftovers(&host, &root, &[copy.path.clone()]).unwrap().is_empty());
        assert!(Path::new(&copy.path).exists());
        remove_copy(&host, &root, &copy.path, Some(&copy.cwd)).unwrap();
        assert!(!Path::new(&copy.path).exists());
        let _ = std::fs::remove_dir_all(&base);
    }
}
