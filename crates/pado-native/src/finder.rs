//! Opening a file by a few letters of its name (Ctrl+P), as editors do.
//!
//! The box lists the whole folder, a batch at a time as it is walked, so it can be typed in at
//! once. A list that isn't too big is kept in memory (never on disk) for the next time the box
//! opens on the same folder, and walked again behind it.
use crate::ai;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

/// No more entries than this are listed by a folder search; past it the box says so.
pub const LIMIT: usize = 20_000;
/// No more entries than this are listed by the box: a drive's root or a home folder could
/// otherwise grow it without end. Past it the box says so.
pub const ALL: usize = 1_000_000;
/// A list is kept for the next time only while it is at most this many files and bytes.
const KEPT_FILES: usize = 200_000;
const KEPT_BYTES: usize = 20 * 1024 * 1024;

/// What the walk sends the box: some more files, then that it is done (and whether it stopped
/// before the end).
pub enum Listed {
    More(Vec<String>),
    Done(bool),
}
/// How many matches are shown.
pub const SHOWN: usize = 12;
/// Folders nobody opens files from by name, and which are big.
const SKIP: &[&str] = &[".git", "node_modules", "target", "dist", "build", ".next", ".venv", "venv", "__pycache__", ".gradle", ".idea"];

pub struct Finder {
    pub prompt: ai::Prompt,
    pub content: Option<crate::search::Search>,
    /// What each match is to become, when the box is also replacing.
    pub replace: ai::Prompt,
    /// The replacement's row is showing.
    pub with_replace: bool,
    /// The keys go to the replacement rather than to what is looked for.
    pub replacing: bool,
    /// Paths under the folder, with `/` between the parts.
    pub files: Vec<String>,
    /// The listing still on its way from another thread.
    pub job: Option<Receiver<Listed>>,
    /// The folder listed.
    pub root: PathBuf,
    /// While a kept list is shown, the new walk's files gather here and take its place at the end.
    fresh: Option<Vec<String>>,
    /// The walk reached its end, and the list is small enough to keep: taken by [`Finder::to_keep`].
    complete: bool,
    /// The matches for `ranked_for`, best first, and the one the keys are on.
    pub hits: Vec<usize>,
    pub at: usize,
    pub truncated: bool,
    /// The box lists commands (Ctrl+Shift+P) rather than files: `files` holds their names and
    /// this the keys of each, in the same order.
    pub commands: Option<Vec<String>>,
    ranked_for: Option<String>,
}

impl Finder {
    /// Starts listing `root` on another thread; the box is usable at once. `kept`, the list from
    /// the last time, is shown until the walk is done, and then the new one in its place.
    pub fn open(root: &Path, kept: Option<Vec<String>>) -> Finder {
        let (tx, rx) = std::sync::mpsc::channel();
        let walked = root.to_path_buf();
        std::thread::spawn(move || {
            let mut batch = vec![];
            let mut sent = std::time::Instant::now();
            // The box going away drops the receiver, and the walk stops at its next batch.
            let gone = std::cell::Cell::new(false);
            let partial = walk(&walked, ALL, &mut || gone.get(), &mut |files| {
                batch.extend(files);
                if batch.len() >= 2_000 || sent.elapsed() >= std::time::Duration::from_millis(100) {
                    gone.set(tx.send(Listed::More(std::mem::take(&mut batch))).is_err());
                    sent = std::time::Instant::now();
                }
            });
            let _ = tx.send(Listed::More(batch));
            let _ = tx.send(Listed::Done(partial));
        });
        let fresh = kept.is_some().then(Vec::new);
        Finder { prompt: ai::Prompt::default(), content: None, replace: ai::Prompt::default(), with_replace: false, replacing: false, files: kept.unwrap_or_default(), job: Some(rx), root: root.to_path_buf(), fresh, complete: false, hits: vec![], at: 0, truncated: false, commands: None, ranked_for: None }
    }
    /// The whole list once the walk is done, if it is small enough to keep for the next time.
    pub fn to_keep(&mut self) -> Option<(PathBuf, Vec<String>)> {
        if !std::mem::take(&mut self.complete) { return None; }
        let bytes: usize = self.files.iter().map(|f| f.len() + std::mem::size_of::<String>()).sum();
        (self.files.len() <= KEPT_FILES && bytes <= KEPT_BYTES).then(|| (self.root.clone(), self.files.clone()))
    }
    pub fn content(source: crate::search::Source, query: &str) -> Finder {
        let mut finder = Finder { prompt: ai::Prompt::default(), content: Some(crate::search::Search::new(source)), replace: ai::Prompt::default(), with_replace: false, replacing: false, files: vec![], job: None, root: PathBuf::new(), fresh: None, complete: false, hits: vec![], at: 0, truncated: false, commands: None, ranked_for: None };
        finder.prompt.replace(None, query, None, false);
        finder.prompt.selection = 0..finder.prompt.text.encode_utf16().count();
        finder
    }
    /// The command palette: `names` ranked as files are, `keys` shown beside them.
    pub fn commands(names: Vec<String>, keys: Vec<String>) -> Finder {
        Finder { prompt: ai::Prompt::default(), content: None, replace: ai::Prompt::default(), with_replace: false, replacing: false, files: names, job: None, root: PathBuf::new(), fresh: None, complete: false, hits: vec![], at: 0, truncated: false, commands: Some(keys), ranked_for: None }
    }
    /// The field the keys are going to.
    pub fn field(&mut self) -> &mut ai::Prompt {
        if self.replacing { &mut self.replace } else { &mut self.prompt }
    }
    /// The text was changed under the box (a replacement was made): look again, in the new text.
    pub fn rescan(&mut self, source: crate::search::Source) {
        let how = self.content.as_ref().map(|c| c.how()).unwrap_or_default();
        let mut search = crate::search::Search::new(source);
        (search.ignore_case, search.word, search.regex) = (how.ignore_case, how.word, how.regex);
        self.content = Some(search);
        self.files.clear();
        self.hits.clear();
        self.at = 0;
        self.ranked_for = None;
    }
    /// Takes the listing if it has arrived. True when something changed.
    pub fn poll(&mut self) -> bool {
        if self.content.is_some() {
            self.refresh();
            let content = self.content.as_mut().unwrap();
            let changed = content.poll();
            if changed {
                self.files = content.results.hits.iter().map(|h| {
                    let path = match &content.source { crate::search::Source::Folder(root) => h.path.strip_prefix(root).unwrap_or(&h.path), _ => std::path::Path::new(h.path.file_name().unwrap_or_default()) };
                    format!("{}:{}:{}  {}", path.display(), h.found.line+1, h.found.column+1, h.found.preview)
                }).collect();
                self.hits = (0..self.files.len()).collect();
                self.at = 0;
            }
            return changed;
        }
        let Some(job) = &self.job else { return false };
        let mut changed = false;
        loop {
            match job.try_recv() {
                Ok(Listed::More(files)) => match self.fresh.as_mut() {
                    Some(fresh) => fresh.extend(files),
                    None if files.is_empty() => {}
                    None => {
                        self.files.extend(files);
                        self.ranked_for = None;
                        changed = true;
                    }
                },
                Ok(Listed::Done(truncated)) => {
                    // A file gone since the kept list goes with it; one made since comes in.
                    if let Some(fresh) = self.fresh.take() { self.files = fresh; }
                    (self.truncated, self.complete) = (truncated, !truncated);
                    self.job = None;
                    self.ranked_for = None;
                    return true;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.job = None;
                    return true;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => return changed,
            }
        }
    }
    /// Brings the matches up to date with what is typed.
    pub fn refresh(&mut self) {
        if let Some(content) = self.content.as_mut() {
            if self.prompt.marked.is_none() && self.ranked_for.as_deref() != Some(&self.prompt.text) {
                content.query(&self.prompt.text);
                self.files.clear();
                self.hits.clear();
                self.at = 0;
                self.ranked_for = Some(self.prompt.text.clone());
            }
            return;
        }
        if self.ranked_for.as_deref() != Some(self.prompt.text.as_str()) {
            // Every command can be reached with the arrows; files only the best few. More files
            // arriving keep the row the keys are on, as far as it is still among the best.
            let was = self.chosen_index();
            self.hits = rank(&self.files, &self.prompt.text, if self.commands.is_some() { self.files.len() } else { SHOWN });
            self.at = was.and_then(|w| self.hits.iter().position(|h| *h == w)).unwrap_or(0);
            self.ranked_for = Some(self.prompt.text.clone());
        }
    }
    pub fn step(&mut self, by: isize) {
        if !self.hits.is_empty() {
            self.at = (self.at as isize + by).rem_euclid(self.hits.len() as isize) as usize;
        }
    }
    /// Which of the listed things the keys are on, by its place in `files`.
    pub fn chosen_index(&self) -> Option<usize> {
        self.hits.get(self.at).copied()
    }
    pub fn chosen(&self) -> Option<&str> {
        self.hits.get(self.at).map(|i| self.files[*i].as_str())
    }
}

/// The files under `root`, nearest the top first, at most `LIMIT`. Links are not followed.
#[cfg(test)]
pub fn files(root: &Path) -> Vec<String> { listing(root, None).0 }

/// At most LIMIT directory entries and three seconds, including empty directories.
/// Links are skipped and cancellation also interrupts directory listing.
pub fn listing(root: &Path, cancel: Option<&std::sync::atomic::AtomicBool>) -> (Vec<String>, bool) {
    use std::sync::atomic::Ordering;
    let began = std::time::Instant::now();
    let mut stopped = || began.elapsed() > std::time::Duration::from_secs(3) || cancel.is_some_and(|c| c.load(Ordering::Relaxed));
    let mut out = vec![];
    let partial = walk(root, LIMIT, &mut stopped, &mut |files| out.extend(files));
    (out, partial)
}

/// Walks `root` nearest the top first, a folder at a time, handing `found` each folder's files;
/// no more than `limit` directory entries (empty directories too), and links are skipped.
/// True when it ended early (`stopped`, or the limit) or something couldn't be read.
fn walk(root: &Path, limit: usize, stopped: &mut dyn FnMut() -> bool, found: &mut dyn FnMut(Vec<String>)) -> bool {
    let mut folders = std::collections::VecDeque::from([(root.to_path_buf(), String::new())]);
    let mut count = 0;
    let mut partial = false;
    while let Some((folder, prefix)) = folders.pop_front() {
        let mut out = vec![];
        if stopped() { return true; }
        let Ok(entries) = std::fs::read_dir(&folder) else { partial = true; continue };
        let mut sorted = vec![];
        for entry in entries {
            let Ok(entry) = entry else { partial = true; continue };
            if stopped() { return true; }
            if count >= limit { break; }
            count += 1;
            sorted.push(entry);
        }
        sorted.sort_by_key(|e| e.file_name());
        for entry in sorted {
            if stopped() { found(out); return true; }
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else { partial = true; continue };
            if kind.is_symlink() { continue; }
            if kind.is_dir() {
                if !SKIP.contains(&name.as_str()) { folders.push_back((entry.path(), format!("{prefix}{name}/"))); }
            } else if kind.is_file() {
                out.push(format!("{prefix}{name}"));
            }
        }
        found(out);
        if count >= limit { return true; }
    }
    partial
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
    fn content_results_survive_refresh_and_a_changed_query_replaces_them() {
        let source = crate::search::Source::Buffer { path: "notes.txt".into(), text: ropey::Rope::from_str("한글🙂 한글\r\nnext"), epoch: 1, revision: 0 };
        let mut finder = Finder::content(source, "한글");
        let wait = |finder: &mut Finder| {
            for _ in 0..200 {
                finder.poll();
                if !finder.content.as_ref().unwrap().waiting() { return; }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            panic!("search did not finish");
        };
        wait(&mut finder);
        assert_eq!(finder.hits.len(), 2);
        finder.refresh();
        assert_eq!(finder.hits.len(), 2);
        finder.prompt.replace(Some(0..2), "next", None, false);
        wait(&mut finder);
        assert_eq!(finder.hits.len(), 1);
        assert!(finder.files[0].contains("notes.txt:2:1"));
    }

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
    fn the_command_palette_ranks_every_command_and_keeps_their_keys() {
        let names: Vec<String> = (0..SHOWN + 5).map(|i| format!("command {i}")).collect();
        let keys: Vec<String> = (0..names.len()).map(|i| format!("Ctrl+{i}")).collect();
        let mut finder = Finder::commands(names.clone(), keys);
        finder.refresh();
        // More than a page, and the arrows reach the last one.
        assert_eq!(finder.hits.len(), names.len());
        finder.step(-1);
        assert_eq!(finder.chosen_index(), Some(names.len() - 1));
        finder.prompt.replace(None, "command 7", None, false);
        finder.refresh();
        let at = finder.chosen_index().unwrap();
        assert_eq!((finder.files[at].as_str(), finder.commands.as_ref().unwrap()[at].as_str()), ("command 7", "Ctrl+7"));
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
        let mut finder = Finder::open(&root, None);
        for _ in 0..200 {
            if finder.poll() && finder.job.is_none() {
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

    fn walked(finder: &mut Finder) {
        for _ in 0..500 {
            finder.poll();
            if finder.job.is_none() { return; }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("the walk did not finish");
    }

    /// The box lists past the folder search's limit, and its list is kept for the next time:
    /// shown at once, then put right by the new walk (a file gone goes, a new one comes).
    #[test]
    fn the_box_lists_every_file_and_keeps_the_list_for_next_time() {
        let root = std::env::temp_dir().join(format!("pado-finder-all-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for i in 0..30 {
            let folder = root.join(format!("d{i:02}"));
            std::fs::create_dir_all(&folder).unwrap();
            for j in 0..(LIMIT / 30 + 50) { std::fs::write(folder.join(format!("f{j}")), "").unwrap(); }
        }
        std::fs::create_dir_all(root.join("x/y/z")).unwrap();
        std::fs::write(root.join("x/y/z/deep_one.rs"), "").unwrap();
        // The folder search still stops at its limit.
        assert!(listing(&root, None).1);
        let mut finder = Finder::open(&root, None);
        walked(&mut finder);
        assert!(!finder.truncated && finder.files.len() > LIMIT);
        finder.prompt.replace(None, "deep_one", None, false);
        finder.refresh();
        assert_eq!(finder.chosen(), Some("x/y/z/deep_one.rs"));
        let (kept_root, kept) = finder.to_keep().expect("small enough to keep");
        assert!(kept_root == root && finder.to_keep().is_none());
        std::fs::remove_file(root.join("x/y/z/deep_one.rs")).unwrap();
        std::fs::write(root.join("x/new_one.rs"), "").unwrap();
        let mut again = Finder::open(&root, Some(kept));
        again.prompt.replace(None, "deep_one", None, false);
        again.refresh();
        assert_eq!(again.chosen(), Some("x/y/z/deep_one.rs"));
        walked(&mut again);
        again.refresh();
        assert_eq!(again.chosen(), None);
        again.prompt = ai::Prompt::default();
        again.prompt.replace(None, "new_one", None, false);
        again.refresh();
        assert_eq!(again.chosen(), Some("x/new_one.rs"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
