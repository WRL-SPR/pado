//! What changed in a folder, and each changed file's text before and after: from git for
//! `check` (the working tree, or a range of commits), from Pado's own snapshot for `run`.
use pado_board::check::Changed;
use pado_core::checkpoint::FileChange;
use pado_core::{Host, worktree};
use std::path::Path;

/// How many changed files are read for the check, as the app reads a turn's (`CHECK_FILES`),
/// and how much of each.
pub const READ_FILES: usize = 100;
const READ_CHARS: usize = 400_000;
/// How many changed paths the report lists.
pub const LISTED: usize = 500;

/// Git's id for a tree with nothing in it: what a repository without a commit is compared to.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

#[derive(Debug)]
pub struct Changes {
    /// What the folder was compared against, in words a person reads.
    pub against: String,
    pub files: Vec<FileChange>,
    /// The first [`READ_FILES`] of them, with their texts.
    pub texts: Vec<Changed>,
}

fn git(folder: &str, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = worktree::git(folder, args, None)?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(out.stdout)
}

fn text(bytes: Vec<u8>) -> Option<String> {
    String::from_utf8(bytes).ok().map(|t| t.chars().take(READ_CHARS).collect())
}

/// `git diff --name-status -z` (and `checkpoint::diff`'s) pairs of status and path.
fn name_status(out: &[u8]) -> Vec<FileChange> {
    let text = String::from_utf8_lossy(out);
    let parts: Vec<&str> = text.split('\0').filter(|s| !s.is_empty()).collect();
    parts.chunks(2).filter(|c| c.len() == 2).map(|c| FileChange { status: c[0][..1].to_string(), path: c[1].to_string() }).collect()
}

/// A revision as given on the command line; one that starts like a flag is refused, so it can't
/// become one of git's options.
fn revision(rev: &str) -> Result<&str, String> {
    let rev = rev.trim();
    if rev.starts_with('-') || rev.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("잘못된 리비전이에요: {rev}"));
    }
    Ok(if rev.is_empty() { "HEAD" } else { rev })
}

/// The folder's changes as git sees them. Without `range`, the working tree (untracked files
/// that aren't ignored included) against the last commit. With it: `A..B` is B against A,
/// `A...B` is B against where it left A (as a pull request shows it), and one revision is the
/// working tree against it.
pub fn from_git(folder: &str, range: Option<&str>) -> Result<Changes, String> {
    if git(folder, &["rev-parse", "--is-inside-work-tree"]).is_err() {
        return Err(format!("git 저장소가 아니에요: {folder}"));
    }
    let has_head = git(folder, &["rev-parse", "--verify", "--quiet", "HEAD"]).is_ok();
    let (base, head) = match range {
        None => (if has_head { "HEAD".to_string() } else { EMPTY_TREE.to_string() }, None),
        Some(range) => match (range.split_once("..."), range.split_once("..")) {
            (Some((a, b)), _) => {
                let (a, b) = (revision(a)?, revision(b)?);
                let base = git(folder, &["merge-base", a, b]).map_err(|e| format!("{a}와 {b}의 갈라진 곳을 찾지 못했어요: {e}"))?;
                (String::from_utf8_lossy(&base).trim().to_string(), Some(b.to_string()))
            }
            (None, Some((a, b))) => (revision(a)?.to_string(), Some(revision(b)?.to_string())),
            (None, None) => (revision(range)?.to_string(), None),
        },
    };
    for rev in std::iter::once(&base).chain(&head) {
        git(folder, &["rev-parse", "--verify", "--quiet", &format!("{rev}^{{tree}}")]).map_err(|_| format!("리비전을 찾지 못했어요: {rev}"))?;
    }
    let mut args = vec!["diff", "--name-status", "-z", "--no-renames", "--relative", base.as_str()];
    args.extend(head.as_deref());
    let mut files = name_status(&git(folder, &args)?);
    if head.is_none() {
        let others = git(folder, &["ls-files", "--others", "--exclude-standard", "-z"])?;
        files.extend(String::from_utf8_lossy(&others).split('\0').filter(|p| !p.is_empty()).map(|p| FileChange { status: "A".into(), path: p.to_string() }));
    }
    let show = |rev: &str, path: &str| git(folder, &["cat-file", "blob", &format!("{rev}:./{path}")]).ok().and_then(text);
    let texts = read(&files, |path| show(&base, path), |path| match &head {
        Some(head) => show(head, path),
        None => std::fs::read(Path::new(folder).join(path)).ok().and_then(text),
    });
    let against = match (range, &head) {
        (None, _) if has_head => "마지막 커밋(HEAD)".to_string(),
        (None, _) => "빈 저장소".to_string(),
        (Some(range), _) => range.to_string(),
    };
    Ok(Changes { against, files, texts })
}

/// The changes in `place` since Pado's snapshot `tree` of it.
pub fn since_snapshot(host: &dyn Host, place: &str, tree: &str) -> Result<Changes, String> {
    let files = pado_core::checkpoint::diff(host, place, tree)?;
    let texts = read(&files, |path| pado_core::checkpoint::read(host, place, tree, path).ok().flatten(), |path| std::fs::read(Path::new(place).join(path)).ok().and_then(text));
    Ok(Changes { against: "실행 전 폴더".into(), files, texts })
}

fn read(files: &[FileChange], before: impl Fn(&str) -> Option<String>, after: impl Fn(&str) -> Option<String>) -> Vec<Changed> {
    files
        .iter()
        .take(READ_FILES)
        .map(|f| Changed { path: f.path.clone(), before: if f.status == "A" { None } else { before(&f.path) }, after: if f.status == "D" { None } else { after(&f.path) } })
        .collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A git repository of its own in the temp folder, with one commit.
    pub fn repo(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("pado-cli-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let path = dir.to_string_lossy().to_string();
        git(&path, &["init", "--quiet"]).unwrap();
        std::fs::write(dir.join("src/a.rs"), "fn a() {}\n").unwrap();
        std::fs::write(dir.join("old.txt"), "old\n").unwrap();
        commit(&path, "first");
        dir
    }
    pub fn commit(path: &str, message: &str) {
        git(path, &["add", "--all"]).unwrap();
        git(path, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "--quiet", "--no-verify", "-m", message]).unwrap();
    }

    #[test]
    fn the_working_tree_is_read_against_the_last_commit() {
        let dir = repo("tree");
        let path = dir.to_string_lossy().to_string();
        std::fs::write(dir.join("src/a.rs"), "fn a() { 1 }\n").unwrap();
        std::fs::remove_file(dir.join("old.txt")).unwrap();
        std::fs::write(dir.join("new.txt"), "new\n").unwrap();
        let changes = from_git(&path, None).unwrap();
        let mut got: Vec<(String, String)> = changes.files.iter().map(|f| (f.status.clone(), f.path.clone())).collect();
        got.sort();
        assert_eq!(got, [("A".to_string(), "new.txt".to_string()), ("D".into(), "old.txt".into()), ("M".into(), "src/a.rs".into())]);
        let a = changes.texts.iter().find(|c| c.path == "src/a.rs").unwrap();
        assert_eq!((a.before.as_deref(), a.after.as_deref()), (Some("fn a() {}\n"), Some("fn a() { 1 }\n")));
        let old = changes.texts.iter().find(|c| c.path == "old.txt").unwrap();
        assert_eq!((old.before.as_deref(), old.after.as_deref()), (Some("old\n"), None));
        // A subfolder sees its own part, by paths of its own.
        let sub = from_git(&dir.join("src").to_string_lossy(), None).unwrap();
        assert_eq!(sub.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["a.rs"]);
        assert_eq!(sub.texts[0].before.as_deref(), Some("fn a() {}\n"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_range_of_commits_is_read_as_a_pull_request_shows_it() {
        let dir = repo("range");
        let path = dir.to_string_lossy().to_string();
        git(&path, &["branch", "base"]).unwrap();
        std::fs::write(dir.join("src/a.rs"), "fn a() { 2 }\n").unwrap();
        commit(&path, "second");
        // Uncommitted work is not part of a range.
        std::fs::write(dir.join("loose.txt"), "x\n").unwrap();
        for range in ["base..HEAD", "base...HEAD", "base..."] {
            let changes = from_git(&path, Some(range)).unwrap();
            assert_eq!(changes.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["src/a.rs"], "{range}");
            assert_eq!((changes.texts[0].before.as_deref(), changes.texts[0].after.as_deref()), (Some("fn a() {}\n"), Some("fn a() { 2 }\n")));
        }
        // One revision: the working tree against it, loose files too.
        assert_eq!(from_git(&path, Some("base")).unwrap().files.len(), 2);
        assert!(from_git(&path, Some("nope..HEAD")).unwrap_err().contains("nope"));
        assert!(from_git(&path, Some("--output=x")).is_err());
        assert!(from_git(&std::env::temp_dir().join("pado-cli-not-a-repo-at-all").to_string_lossy(), None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_repository_without_a_commit_is_all_new() {
        let dir = std::env::temp_dir().join(format!("pado-cli-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.to_string_lossy().to_string();
        git(&path, &["init", "--quiet"]).unwrap();
        std::fs::write(dir.join("a.txt"), "a\n").unwrap();
        let changes = from_git(&path, None).unwrap();
        assert_eq!(changes.files, [FileChange { status: "A".into(), path: "a.txt".into() }]);
        assert_eq!(changes.against, "빈 저장소");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
