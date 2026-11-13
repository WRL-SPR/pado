//! Where Pado may act: the folders the user opened, and the tasks' own working copies. Everything
//! that writes, deletes, snapshots or starts a program asks here first, so a compromised screen (or
//! an agent's text reaching it) can't point Pado at any other place.
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::Host;

/// Where an absolute path really points once symbolic links and junctions are followed. A path
/// that does not exist yet is judged by its nearest existing folder; a `.` or `..` in the part that
/// does not exist gives None, as does a relative path.
pub fn real_path(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let mut probe = path;
    let mut rest = Vec::new();
    loop {
        if let Ok(mut real) = std::fs::canonicalize(probe) {
            for name in rest.iter().rev() {
                if name == Path::new(".") || name == Path::new("..") {
                    return None;
                }
                real.push(name);
            }
            return Some(real);
        }
        // `file_name` is None for a path ending in `..`, which then fails here.
        match (probe.parent(), probe.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                probe = parent;
            }
            _ => return None,
        }
    }
}

/// Whether `path` is `root` or inside it, both judged by `real_path`. Windows paths compare
/// without regard to case.
pub fn inside(root: &Path, path: &Path) -> bool {
    let (Some(root), Some(path)) = (real_path(root), real_path(path)) else { return false };
    if cfg!(windows) {
        let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
        lower(&path).starts_with(lower(&root))
    } else {
        path.starts_with(root)
    }
}

/// Whether a path goes through a `.git` folder or file. Git runs programs named in its config and
/// hooks, and Pado runs git, so the page may never write there. Windows ignores trailing dots and
/// spaces in a name, so `.git.` counts too.
fn in_git_dir(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str().to_string_lossy().trim_end_matches(['.', ' ']).eq_ignore_ascii_case(".git"))
}

/// Folders opened in this run. Writes from the page are allowed only inside these, the app's data
/// folder and the shared skill folders, so a compromised page can't write anywhere else.
#[derive(Default)]
pub struct Workspaces {
    roots: Mutex<Vec<String>>,
}

impl Clone for Workspaces {
    fn clone(&self) -> Self { Self { roots: Mutex::new(self.roots()) } }
}

impl Workspaces {
    /// The folders open in this run.
    pub fn roots(&self) -> Vec<String> {
        self.roots.lock().unwrap().clone()
    }
}

/// Folders the user picked in the folder dialog at some point (Pado's own record, not the page's).
fn trusted_file(host: &dyn Host) -> Result<PathBuf, String> {
    Ok(host.data_dir()?.join("trusted-folders.json"))
}

fn load_trusted(host: &dyn Host) -> Option<Vec<String>> {
    serde_json::from_str(&std::fs::read_to_string(trusted_file(host).ok()?).ok()?).ok()
}

fn key(path: &str) -> Option<String> {
    std::fs::canonicalize(path).ok().map(|p| p.to_string_lossy().to_lowercase())
}

/// Records a folder the user picked themselves (in the folder dialog) as one Pado may open.
pub fn trust(host: &dyn Host, path: &str) -> Result<(), String> {
    let k = key(path).ok_or("폴더를 찾을 수 없어요")?;
    let mut list = load_trusted(host).unwrap_or_default();
    if !list.contains(&k) {
        list.push(k);
        let file = trusted_file(host)?;
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(file, serde_json::to_string_pretty(&list).unwrap_or_default()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn is_trusted(host: &dyn Host, path: &str) -> bool {
    match (key(path), load_trusted(host)) {
        (Some(k), Some(list)) => list.contains(&k),
        _ => false,
    }
}

/// Opens a folder for this run: one picked in the folder dialog before (or, the first time this
/// record exists, the folder an earlier version had open).
pub fn open(host: &dyn Host, state: &Workspaces, path: String) -> Result<(), String> {
    if !Path::new(&path).is_dir() {
        return Err("폴더를 찾을 수 없어요".into());
    }
    match load_trusted(host) {
        None => trust(host, &path)?,
        Some(_) if !is_trusted(host, &path) => return Err("폴더 열기로 고른 적이 없는 폴더예요. 폴더 열기로 다시 골라 주세요.".into()),
        Some(_) => {}
    }
    let mut roots = state.roots.lock().unwrap();
    if !roots.contains(&path) {
        roots.push(path);
    }
    Ok(())
}

/// Whether one of the folders open in this run is `path` or contains it.
pub fn is_open(state: &Workspaces, path: &str) -> bool {
    state.roots.lock().unwrap().iter().any(|r| inside(Path::new(r), Path::new(path)))
}

/// Whether `path` is one of the tasks' own working copies (or inside one), not the folder holding them.
pub fn in_copies(host: &dyn Host, path: &str) -> bool {
    let Ok(copies) = host.data_dir().map(|d| d.join("worktrees")) else { return false };
    let p = Path::new(path);
    inside(&copies, p) && real_path(p) != real_path(&copies)
}

/// Where the page may have Pado run git, snapshot, restore or start a program: an open folder, or
/// a task's own copy. Restoring deletes files, so this is never anywhere else.
pub fn check_place(host: &dyn Host, state: &Workspaces, path: &str) -> Result<(), String> {
    if is_open(state, path) || in_copies(host, path) {
        Ok(())
    } else {
        Err(format!("열린 폴더나 작업 복사본이 아니에요: {path}"))
    }
}

/// Whether the page may write `path`: inside one of `roots`, and not in a `.git` folder.
pub fn allowed(roots: &[PathBuf], path: &Path) -> bool {
    let Some(real) = real_path(path) else { return false };
    !in_git_dir(&real) && roots.iter().any(|r| inside(r, &real))
}

#[cfg(test)]
mod place_tests {
    use super::*;
    use crate::DirHost;

    #[test]
    fn only_picked_folders_open_and_only_open_ones_are_places() {
        let base = std::env::temp_dir().join(format!("pado-core-places-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let host = DirHost(base.join("data"));
        let (picked, other, copy) = (base.join("picked"), base.join("other"), base.join("data").join("worktrees").join("k").join("t-1"));
        for d in [&picked, &other, &copy] {
            std::fs::create_dir_all(d).unwrap();
        }
        let s = |p: &Path| p.to_string_lossy().into_owned();
        let state = Workspaces::default();
        // The first folder ever opened is trusted as it is; after that only picked ones.
        open(&host, &state, s(&picked)).unwrap();
        assert!(open(&host, &state, s(&other)).is_err());
        trust(&host, &s(&other)).unwrap();
        assert!(is_trusted(&host, &s(&other)));

        assert!(check_place(&host, &state, &s(&picked.join("src"))).is_ok());
        assert!(check_place(&host, &state, &s(&other)).is_err(), "trusted but not open in this run");
        assert!(check_place(&host, &state, &s(&copy)).is_ok(), "a task's copy");
        assert!(check_place(&host, &state, &s(&base.join("data").join("worktrees"))).is_err(), "the folder holding the copies");
        assert!(check_place(&host, &state, &s(&base.join("data"))).is_err());
        assert_eq!(state.roots(), [s(&picked)]);
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod tests {
    use super::allowed;
    use std::path::{Path, PathBuf};

    /// A fresh folder with `ws` (the open folder) and `outside` next to it.
    fn sandbox(name: &str) -> (PathBuf, PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!("pado-core-fs-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (ws, outside) = (base.join("ws"), base.join("outside"));
        std::fs::create_dir_all(ws.join("src")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        (base, ws, outside)
    }

    fn ok(ws: &Path, path: impl AsRef<Path>) -> bool {
        allowed(&[ws.to_path_buf()], path.as_ref())
    }

    #[test]
    fn inside_the_folder() {
        let (_, ws, _) = sandbox("inside");
        assert!(ok(&ws, ws.join("a.txt")));
        assert!(ok(&ws, ws.join("src").join("main.rs")));
        // Folders that don't exist yet are created by write_file.
        assert!(ok(&ws, ws.join("new").join("deeper").join("x.ts")));
        assert!(ok(&ws, ws.join("src").join("..").join("b.txt")), "`..` that stays inside");
    }

    #[test]
    fn dot_dot_traversal() {
        let (_, ws, outside) = sandbox("dotdot");
        assert!(!ok(&ws, ws.join("..").join("outside").join("x.txt")));
        assert!(!ok(&ws, ws.join("src").join("..").join("..").join("x.txt")));
        // Through a folder that doesn't exist, so the OS can't resolve it first.
        assert!(!ok(&ws, ws.join("missing").join("..").join("..").join("outside").join("x.txt")));
        assert!(!ok(&ws, ws.join("missing").join("..").join("..")));
        assert!(!ok(&ws, outside.join("x.txt")));
    }

    #[test]
    fn absolute_and_relative_paths_elsewhere() {
        let (base, ws, _) = sandbox("abs");
        assert!(!ok(&ws, base.join("x.txt")));
        assert!(!ok(&ws, std::env::temp_dir().join("x.txt")));
        assert!(!ok(&ws, "a.txt"), "relative path");
        if cfg!(windows) {
            assert!(!ok(&ws, r"C:\Windows\x.txt"));
            assert!(!ok(&ws, r"\Windows\x.txt"), "rooted without a drive");
            assert!(!ok(&ws, r"C:x.txt"), "drive-relative");
        } else {
            assert!(!ok(&ws, "/etc/x"));
        }
    }

    #[test]
    fn git_folders() {
        let (_, ws, _) = sandbox("git");
        std::fs::create_dir_all(ws.join(".git").join("hooks")).unwrap();
        assert!(!ok(&ws, ws.join(".git").join("config")));
        assert!(!ok(&ws, ws.join(".git").join("hooks").join("post-checkout")));
        assert!(!ok(&ws, ws.join(".GIT").join("config")));
        assert!(!ok(&ws, ws.join("sub").join(".git").join("config")), "a nested repository");
        assert!(!ok(&ws, ws.join(".git")), "a worktree's .git file");
        if cfg!(windows) {
            assert!(!ok(&ws, ws.join(".git.").join("config")), "trailing dot");
            assert!(!ok(&ws, ws.join(".git ").join("config")), "trailing space");
        }
        assert!(ok(&ws, ws.join(".gitignore")));
        assert!(ok(&ws, ws.join(".github").join("ci.yml")));
    }

    #[cfg(windows)]
    #[test]
    fn junction_pointing_out() {
        let (_, ws, outside) = sandbox("junction");
        let link = ws.join("link");
        // A junction needs no special rights, unlike a symbolic link.
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&link)
            .arg(&outside)
            .output()
            .unwrap();
        assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        assert!(!ok(&ws, link.join("x.txt")));
        assert!(!ok(&ws, link.join("new").join("x.txt")));
        // A junction from inside to inside is fine.
        let inner = ws.join("inner");
        std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&inner).arg(ws.join("src")).output().unwrap();
        assert!(ok(&ws, inner.join("x.txt")));
        // A junction to the repository's .git folder.
        std::fs::create_dir_all(ws.join(".git")).unwrap();
        let g = ws.join("g");
        std::process::Command::new("cmd").args(["/C", "mklink", "/J"]).arg(&g).arg(ws.join(".git")).output().unwrap();
        assert!(!ok(&ws, g.join("config")));
    }

    #[test]
    fn symlink_pointing_out() {
        let (_, ws, outside) = sandbox("symlink");
        let link = ws.join("link");
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_dir(&outside, &link);
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(&outside, &link);
        if let Err(e) = made {
            // Windows needs Developer Mode or admin rights for symbolic links.
            eprintln!("skipped: can't make a symbolic link here ({e})");
            return;
        }
        assert!(!ok(&ws, link.join("x.txt")));
        std::fs::write(outside.join("target.txt"), "").unwrap();
        #[cfg(windows)]
        let file_link = std::os::windows::fs::symlink_file(outside.join("target.txt"), ws.join("file-link"));
        #[cfg(unix)]
        let file_link = std::os::unix::fs::symlink(outside.join("target.txt"), ws.join("file-link"));
        if file_link.is_ok() {
            assert!(!ok(&ws, ws.join("file-link")), "a file link pointing out");
        }
    }

    #[cfg(windows)]
    #[test]
    fn unc_paths() {
        let (_, ws, outside) = sandbox("unc");
        let s = ws.to_string_lossy().to_string();
        let drive = &s[..1];
        let tail = &s[3..];
        // The same folder through the administrative share: refused, as a different volume.
        let share = format!(r"\\localhost\{drive}$\{tail}\x.txt");
        assert!(!ok(&ws, &share));
        assert!(!ok(&ws, format!(r"\\?\UNC\localhost\{drive}$\{tail}\x.txt")));
        assert!(!ok(&ws, r"\\some-server\share\x.txt"));
        let o = outside.to_string_lossy().to_string();
        assert!(!ok(&ws, format!(r"\\?\{o}\x.txt")));
        // The verbatim form of a path inside is the same path.
        assert!(ok(&ws, format!(r"\\?\{s}\x.txt")));
        // Device paths.
        assert!(!ok(&ws, r"\\.\PhysicalDrive0"));
        assert!(!ok(&ws, r"\\.\pipe\x"));
    }

    #[cfg(windows)]
    #[test]
    fn drive_letter_case() {
        let (_, ws, outside) = sandbox("case");
        let flip = |p: &Path| {
            let s = p.to_string_lossy().to_string();
            let first = s[..1].to_string();
            let swapped = if first == first.to_uppercase() { first.to_lowercase() } else { first.to_uppercase() };
            PathBuf::from(format!("{swapped}{}", &s[1..]))
        };
        assert!(ok(&ws, flip(&ws).join("x.txt")), "same folder, other drive-letter case");
        assert!(ok(&flip(&ws), ws.join("x.txt")), "root given in the other case");
        assert!(ok(&ws, PathBuf::from(ws.to_string_lossy().to_uppercase()).join("x.txt")), "whole path upper-case");
        assert!(!ok(&ws, flip(&outside).join("x.txt")));
        assert!(!ok(&ws, flip(&ws).join("..").join("outside").join("x.txt")));
    }
}
