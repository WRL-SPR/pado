//! Making, renaming and deleting files from the tree. Only inside the folder the tree shows, never
//! over a file that is there already, and deleting takes files only: a whole folder is not
//! something to lose to one click. The shell asks the user first and updates its tabs afterwards
//! ([`crate::Tabs::renamed`], [`crate::Tabs::position`]).
use std::path::{Path, PathBuf};

/// Whether `path` is inside `root`: the folder it would be in, resolved, is `root` or below it.
/// A path whose folder doesn't exist is not.
fn within(root: &Path, path: &Path) -> bool {
    let (Ok(root), Some(Ok(parent))) = (std::fs::canonicalize(root), path.parent().map(std::fs::canonicalize)) else { return false };
    let named = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    parent.starts_with(&root) && !named.is_empty() && named != "." && named != ".."
}

/// A name a file may have on any system Pado runs on.
pub fn check_name(name: &str) -> Result<(), String> {
    let bad = name.trim().is_empty() || name == "." || name == ".." || name.ends_with([' ', '.']) || name.chars().any(|c| c.is_control() || "<>:\"/\\|?*".contains(c));
    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit());
    if bad || reserved {
        return Err(format!("쓸 수 없는 파일 이름이에요: {name}"));
    }
    Ok(())
}

fn check(root: &Path, path: &Path) -> Result<(), String> {
    check_name(&path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())?;
    if !within(root, path) {
        return Err("열린 폴더 안에서만 할 수 있어요".into());
    }
    Ok(())
}

/// Makes an empty file at `path`, inside `root`. Refuses one that is there already.
pub fn create(root: &Path, path: &Path) -> Result<(), String> {
    check(root, path)?;
    std::fs::OpenOptions::new().write(true).create_new(true).open(path).map(drop).map_err(|e| match e.kind() {
        std::io::ErrorKind::AlreadyExists => "같은 이름의 파일이 이미 있어요".to_string(),
        _ => e.to_string(),
    })
}

/// Gives the file or folder `from` the path `to`, both inside `root`. Never over something that is
/// there (a change of letter case alone is allowed: on Windows it is the same file).
pub fn rename(root: &Path, from: &Path, to: &Path) -> Result<(), String> {
    check(root, to)?;
    if !within(root, from) || std::fs::symlink_metadata(from).is_err() {
        return Err("바꿀 파일을 찾지 못했어요".into());
    }
    let case_only = from.parent() == to.parent() && from.file_name().map(|n| n.to_string_lossy().to_lowercase()) == to.file_name().map(|n| n.to_string_lossy().to_lowercase());
    if std::fs::symlink_metadata(to).is_ok() && !case_only {
        return Err("같은 이름의 파일이 이미 있어요".into());
    }
    std::fs::rename(from, to).map_err(|e| e.to_string())
}

/// Deletes the file `path` inside `root`. Not a folder, and not a link's target.
pub fn delete(root: &Path, path: &Path) -> Result<(), String> {
    if !within(root, path) {
        return Err("열린 폴더 안에서만 할 수 있어요".into());
    }
    let meta = std::fs::symlink_metadata(path).map_err(|_| "지울 파일을 찾지 못했어요".to_string())?;
    if meta.is_dir() {
        return Err("폴더는 여기서 지우지 않아요".into());
    }
    std::fs::remove_file(path).map_err(|e| e.to_string())
}

/// Where a file named `name` goes when it is made next to `beside` (a file or a folder in the tree).
pub fn sibling(beside: &Path, name: &str) -> PathBuf {
    if beside.is_dir() { beside.join(name) } else { beside.with_file_name(name) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_made_renamed_and_deleted_only_inside_the_folder() {
        let base = std::env::temp_dir().join(format!("pado-editor-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let root = base.join("project");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::create_dir_all(base.join("outside")).unwrap();

        let made = sibling(&root.join("src"), "main.rs");
        create(&root, &made).unwrap();
        assert!(made.is_file());
        assert!(create(&root, &made).unwrap_err().contains("이미"));
        // Names that don't work everywhere, and places outside the folder.
        for bad in ["", "a/b", "a:b", "con.txt", "COM1", "trailing.", ".."] {
            assert!(check_name(bad).is_err(), "{bad}");
        }
        assert!(check_name("한글.rs").is_ok() && check_name(".gitignore").is_ok());
        assert!(create(&root, &base.join("outside/x.txt")).is_err());
        assert!(create(&root, &root.join("missing/x.txt")).is_err());
        assert!(create(&root, &root.join("src/../../outside/y.txt")).is_err());

        // Renamed, never over another file; a change of case is fine.
        std::fs::write(root.join("src/lib.rs"), "x").unwrap();
        assert!(rename(&root, &made, &root.join("src/lib.rs")).unwrap_err().contains("이미"));
        assert_eq!(std::fs::read_to_string(root.join("src/lib.rs")).unwrap(), "x");
        let moved = sibling(&made, "app.rs");
        rename(&root, &made, &moved).unwrap();
        assert!(moved.is_file() && !made.exists());
        rename(&root, &moved, &root.join("src/App.rs")).unwrap();
        assert!(rename(&root, &root.join("src/App.rs"), &base.join("outside/App.rs")).is_err());

        // Deleted: a file, not a folder, not outside.
        std::fs::write(base.join("outside/keep.txt"), "keep").unwrap();
        assert!(delete(&root, &base.join("outside/keep.txt")).is_err());
        assert!(delete(&root, &root.join("src")).unwrap_err().contains("폴더"));
        delete(&root, &root.join("src/App.rs")).unwrap();
        assert!(!root.join("src/App.rs").exists() && base.join("outside/keep.txt").is_file());
        let _ = std::fs::remove_dir_all(&base);
    }
}
