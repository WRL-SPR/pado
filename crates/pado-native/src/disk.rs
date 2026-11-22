//! The editor's file on disk: when it was last written, and writing it.
use std::io::BufWriter;
use std::path::Path;
use std::time::SystemTime;

use ropey::Rope;

/// When `path` was last written; None when it isn't there.
pub fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Whether something else wrote `path` after `seen`, when the editor last read or wrote it: saving
/// then would put the text over a change nobody has looked at (an agent's edit). A file the editor
/// never saw on disk (a new one, one deleted since) is not.
pub fn changed_since(path: &Path, seen: Option<SystemTime>) -> bool {
    seen.is_some_and(|seen| modified(path).is_some_and(|now| now != seen))
}

/// Writes `text` to `path` whole and then moves it into place, so a crash mid-write can't leave
/// half a file.
pub fn write(path: &Path, text: &Rope) -> std::io::Result<()> {
    let tmp = path.with_extension("pado-tmp");
    std::fs::File::create(&tmp).and_then(|f| text.write_to(BufWriter::new(f))).and_then(|_| std::fs::rename(&tmp, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_an_agent_wrote_after_it_was_read_is_not_saved_over_unasked() {
        let dir = std::env::temp_dir().join(format!("pado-disk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.rs");
        std::fs::write(&path, "fn a() {}\n").unwrap();
        // Read into the editor, then edited there and not saved.
        let seen = modified(&path);
        assert!(!changed_since(&path, seen));
        // An agent writes the file meanwhile.
        std::fs::write(&path, "fn agent() {}\n").unwrap();
        let later = seen.unwrap() + std::time::Duration::from_secs(2);
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(later).unwrap();
        assert!(changed_since(&path, seen), "saving now would put the edit over the agent's");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "fn agent() {}\n");
        // Overwriting once the user chose to: the file is the editor's, and seen as such.
        write(&path, &Rope::from_str("fn mine() {}\n")).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "fn mine() {}\n");
        assert!(!changed_since(&path, modified(&path)));
        // Never read from disk, or gone since: nothing to put an edit over.
        assert!(!changed_since(&path, None) && !changed_since(&dir.join("gone.rs"), seen));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
