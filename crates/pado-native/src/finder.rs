//! Opening a file by a few letters of its name (Ctrl+P), as editors do.
//!
//! The list of files lives only while the box is open and is capped, so nothing is kept on disk
//! and a huge folder can't grow it without end.
use crate::ai;
use std::path::Path;
use std::sync::mpsc::Receiver;

/// No more files than this are listed; past it the box says so.
pub const LIMIT: usize = 20_000;
/// How many matches are shown.
pub const SHOWN: usize = 12;
/// Folders nobody opens files from by name, and which are big.
const SKIP: &[&str] = &[".git", "node_modules", "target", "dist", "build", ".next", ".venv", "venv", "__pycache__", ".gradle", ".idea"];

pub struct Finder {
    pub prompt: ai::Prompt,
    /// Paths under the folder, with `/` between the parts.
    pub files: Vec<String>,
    /// The listing still on its way from another thread.
    pub job: Option<Receiver<Vec<String>>>,
    /// The matches for `ranked_for`, best first, and the one the keys are on.
    pub hits: Vec<usize>,
    pub at: usize,
    ranked_for: Option<String>,
}

impl Finder {
    /// Starts listing `root` on another thread; the box is usable at once.
    pub fn open(root: &Path) -> Finder {
        let (tx, rx) = std::sync::mpsc::channel();
        let root = root.to_path_buf();
        std::thread::spawn(move || {
            let _ = tx.send(files(&root));
        });
        Finder { prompt: ai::Prompt::default(), files: vec![], job: Some(rx), hits: vec![], at: 0, ranked_for: None }
    }
    /// Takes the listing if it has arrived. True when something changed.
    pub fn poll(&mut self) -> bool {
        let Some(job) = &self.job else { return false };
        match job.try_recv() {
            Ok(files) => {
                self.files = files;
                self.job = None;
                self.ranked_for = None;
                true
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.job = None;
                true
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => false,
        }
    }
    /// Brings the matches up to date with what is typed.
    pub fn refresh(&mut self) {
        if self.ranked_for.as_deref() != Some(self.prompt.text.as_str()) {
            self.hits = rank(&self.files, &self.prompt.text, SHOWN);
            self.at = 0;
            self.ranked_for = Some(self.prompt.text.clone());
        }
    }
    pub fn step(&mut self, by: isize) {
        if !self.hits.is_empty() {
            self.at = (self.at as isize + by).rem_euclid(self.hits.len() as isize) as usize;
        }
    }
    pub fn chosen(&self) -> Option<&str> {
        self.hits.get(self.at).map(|i| self.files[*i].as_str())
    }
}

/// The files under `root`, nearest the top first, at most `LIMIT`. Links are not followed.
pub fn files(root: &Path) -> Vec<String> {
    let mut out = vec![];
    let mut folders = std::collections::VecDeque::from([(root.to_path_buf(), String::new())]);
    while let Some((folder, prefix)) = folders.pop_front() {
        let Ok(entries) = std::fs::read_dir(&folder) else { continue };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_symlink() {
                continue;
            }
            if kind.is_dir() {
                if !SKIP.contains(&name.as_str()) {
                    folders.push_back((entry.path(), format!("{prefix}{name}/")));
                }
            } else {
                out.push(format!("{prefix}{name}"));
                if out.len() >= LIMIT {
                    return out;
                }
            }
        }
    }
    out
}

/// How well `path` answers `query`, lower being better; None when it doesn't.
/// The file's own name counts for more than the folders it is in.
fn score(path: &str, query: &str) -> Option<usize> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let rank = if name == query {
        0
    } else if name.starts_with(query) {
        1
    } else if name.contains(query) {
        2
    } else if path.contains(query) {
        3
    } else {
        // The letters in order with anything between them: `ntui` finds `native_ui.rs`.
        let mut wanted = query.chars().peekable();
        let (mut first, mut last) = (None, 0);
        for (i, c) in path.chars().enumerate() {
            if wanted.peek() == Some(&c) {
                wanted.next();
                first.get_or_insert(i);
                last = i;
            }
        }
        if wanted.peek().is_some() {
            return None;
        }
        // The tighter the letters sit together, the better.
        4 + (last - first.unwrap_or(0)).min(900)
    };
    Some(rank * 1000 + path.len().min(999))
}

/// The best `limit` of `files` for `query`, best first. Nothing typed gives the first files.
pub fn rank(files: &[String], query: &str, limit: usize) -> Vec<usize> {
    let query = query.trim().to_lowercase().replace('\\', "/");
    if query.is_empty() {
        return (0..files.len().min(limit)).collect();
    }
    let mut scored: Vec<(usize, usize)> = files.iter().enumerate().filter_map(|(i, f)| score(&f.to_lowercase(), &query).map(|s| (s, i))).collect();
    scored.sort();
    scored.into_iter().take(limit).map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_few_letters_find_the_file_and_its_own_name_counts_most() {
        let files: Vec<String> = ["src/store.ts", "src/ui/panel.ts", "docs/store-notes.md", "src/restore/index.ts", "crates/pado-native/src/native_ui.rs", "README.md"].map(String::from).to_vec();
        let found = |q: &str| rank(&files, q, 10).into_iter().map(|i| files[i].as_str()).collect::<Vec<_>>();
        // The name itself, then names that start with it, then names and folders that hold it.
        assert_eq!(found("store"), ["src/store.ts", "docs/store-notes.md", "src/restore/index.ts"]);
        assert_eq!(found("STORE.TS")[0], "src/store.ts");
        assert_eq!(found("ui/pan"), ["src/ui/panel.ts"]);
        // Letters in order, with gaps.
        assert_eq!(found("ntui"), ["crates/pado-native/src/native_ui.rs"]);
        assert!(found("zzz").is_empty());
        // Nothing typed: the first files, as many as fit.
        assert_eq!(rank(&files, "  ", 2), [0, 1]);
    }

    #[test]
    fn listing_skips_the_big_folders_and_stays_under_its_limit() {
        let root = std::env::temp_dir().join(format!("pado-finder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for folder in ["src/ui", "node_modules/big", ".git/objects", "target"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        for file in ["b.md", "src/store.ts", "src/ui/panel.ts", "node_modules/big/index.js", ".git/objects/x", "target/out.bin"] {
            std::fs::write(root.join(file), "").unwrap();
        }
        // Nearest the top first; nothing from the skipped folders.
        assert_eq!(files(&root), ["b.md", "src/store.ts", "src/ui/panel.ts"]);
        let mut finder = Finder::open(&root);
        for _ in 0..200 {
            if finder.poll() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        finder.prompt.replace(None, "panel", None, false);
        finder.refresh();
        assert_eq!(finder.chosen(), Some("src/ui/panel.ts"));
        finder.step(-1);
        assert_eq!(finder.chosen(), Some("src/ui/panel.ts"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
