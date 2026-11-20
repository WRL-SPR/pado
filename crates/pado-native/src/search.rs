//! Background text search. Closing the box cancels work; results are never saved.
use crate::i18n;
use std::{io::Read, path::PathBuf, sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc::{self, Receiver}}, time::{Duration, Instant}};
use pado_editor::search::Match;
use ropey::Rope;

pub const HITS: usize = 2000;
pub const FILE_BYTES: u64 = 2 * 1024 * 1024;
pub const BUFFER_BYTES: usize = 16 * 1024 * 1024;
const TOTAL_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone)]
pub enum Source {
    Buffer { path: PathBuf, text: Rope, epoch: u64, revision: u64 },
    Folder(PathBuf),
}
#[derive(Clone)]
pub struct Hit { pub path: PathBuf, pub found: Match }
#[derive(Default)]
pub struct Results {
    pub hits: Vec<Hit>,
    pub skipped: usize,
    pub limited: bool,
    pub error: String,
}
pub struct Search {
    pub source: Source,
    pub results: Results,
    pub job: Option<Receiver<Results>>,
    /// Whether "Needle" answers a search for "needle".
    pub ignore_case: bool,
    /// Only whole words; and whether what is typed is a regular expression.
    pub word: bool,
    pub regex: bool,
    cancel: Arc<AtomicBool>,
    wanted: String,
    started: String,
    changed: Instant,
}
impl Search {
    pub fn new(source: Source) -> Self {
        Self { source, results: Results::default(), job: None, ignore_case: false, word: false, regex: false, cancel: Arc::new(AtomicBool::new(false)), wanted: String::new(), started: String::new(), changed: Instant::now() }
    }
    pub fn folder(&self) -> bool { matches!(self.source, Source::Folder(_)) }
    pub fn how(&self) -> pado_editor::search::How {
        pado_editor::search::How { ignore_case: self.ignore_case, word: self.word, regex: self.regex }
    }
    /// Changes how what is typed is read; what was found the other way is dropped and looked for again.
    pub fn set_how(&mut self, how: pado_editor::search::How) {
        if self.how() != how {
            (self.ignore_case, self.word, self.regex) = (how.ignore_case, how.word, how.regex);
            self.cancel.store(true, Ordering::Relaxed);
            self.started.clear();
            self.results = Results::default();
            self.changed = Instant::now();
        }
    }
    pub fn query(&mut self, query: &str) {
        if self.wanted != query {
            self.cancel.store(true, Ordering::Relaxed);
            self.wanted = query.to_string();
            self.started.clear();
            self.changed = Instant::now();
            self.results = Results::default();
        }
    }
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Some(job) = &self.job {
            match job.try_recv() {
                Ok(results) => {
                    self.job = None;
                    if self.started == self.wanted && !self.cancel.load(Ordering::Relaxed) { self.results = results; }
                    changed = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.job = None;
                    self.results.error = i18n::t("search.unfinished").into();
                    changed = true;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.job.is_none() && self.started != self.wanted && self.changed.elapsed() >= Duration::from_millis(180) {
            self.started = self.wanted.clone();
            if !self.wanted.is_empty() {
                let (tx, rx) = mpsc::sync_channel(1);
                let (source, query, cancel, how) = (self.source.clone(), self.wanted.clone(), Arc::new(AtomicBool::new(false)), self.how());
                self.cancel = cancel.clone();
                self.job = Some(rx);
                std::thread::spawn(move || { let _ = tx.send(run(&source, &query, how, &cancel)); });
            }
            changed = true;
        }
        changed
    }
    pub fn waiting(&self) -> bool { self.job.is_some() || self.started != self.wanted }
}
impl Drop for Search {
    fn drop(&mut self) { self.cancel.store(true, Ordering::Relaxed); }
}
fn run(source: &Source, query: &str, how: pado_editor::search::How, cancel: &AtomicBool) -> Results {
    let mut out = Results::default();
    // A regular expression that can't be read is said once, before any file is opened.
    if let Err(error) = pado_editor::search::find_how(&Rope::new(), query, how, 1, cancel) {
        out.error = error;
        return out;
    }
    match source {
        Source::Buffer { path, text, .. } => {
            if text.len_bytes() > BUFFER_BYTES { out.error = i18n::t("search.too_big").into(); return out; }
            out.hits = pado_editor::search::find_how(text, query, how, HITS+1, cancel).unwrap_or_default().into_iter().map(|found| Hit { path: path.clone(), found }).collect();
        }
        Source::Folder(root) => {
            let began = Instant::now();
            let (files, limited) = crate::finder::listing(root, Some(cancel));
            out.limited = limited;
            let mut bytes = 0;
            for relative in files {
                if cancel.load(Ordering::Relaxed) { break; }
                if began.elapsed() > Duration::from_secs(3) || bytes >= TOTAL_BYTES { out.limited = true; break; }
                let path = root.join(&relative);
                let Ok(meta) = std::fs::symlink_metadata(&path) else { out.skipped += 1; continue };
                if !pado_core::places::inside(root, &path) || !meta.is_file() || meta.file_type().is_symlink() || meta.len() > FILE_BYTES { out.skipped += 1; continue; }
                let allowance = (TOTAL_BYTES - bytes).min(FILE_BYTES as usize);
                let read = std::fs::File::open(&path).and_then(|f| {
                    let mut data = vec![];
                    f.take(allowance as u64+1).read_to_end(&mut data)?;
                    Ok(data)
                });
                let Ok(data) = read else { out.skipped += 1; continue };
                if data.len() > allowance { out.limited = true; break; }
                bytes += data.len();
                if data.len() as u64 > FILE_BYTES || data.contains(&0) { out.skipped += 1; continue; }
                let Ok(text) = String::from_utf8(data) else { out.skipped += 1; continue };
                let text = Rope::from_str(&text);
                let found = pado_editor::search::find_how(&text, query, how, HITS+1-out.hits.len(), cancel).unwrap_or_default();
                out.hits.extend(found.into_iter().map(|found| Hit { path: path.clone(), found }));
                if out.hits.len() > HITS { break; }
            }
        }
    }
    if out.hits.len() > HITS { out.hits.truncate(HITS); out.limited = true; }
    out
}

/// The most a folder-wide replacement may hold of the files it changes: what they held is kept
/// (in memory, until the next one) so that it can be taken back.
pub const REPLACE_BYTES: usize = 32 * 1024 * 1024;

/// A file a folder-wide replacement changed: what it held, and what it holds now.
pub struct Rewritten {
    pub path: PathBuf,
    pub before: String,
    pub after: String,
    pub places: usize,
}
#[derive(Default)]
pub struct FolderReplace {
    pub done: Vec<Rewritten>,
    /// The files left as they were, with why.
    pub skipped: Vec<(PathBuf, String)>,
}

/// Writes whole, then moves into place, so a file is never left half written.
fn write_whole(path: &std::path::Path, text: &str) -> Result<(), String> {
    let mut name = path.file_name().ok_or(i18n::t("search.no_file_name"))?.to_os_string();
    name.push(".pado-tmp");
    let tmp = path.with_file_name(name);
    std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, path)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Puts the replacement over every match found, in the files on disk. Each file is read again
/// first: one whose matches are no longer what was found is left alone, as is one open in a tab
/// (its text in the editor may differ; the editor's own replace is for those). Nothing is written
/// until every file has been worked out, and nothing at all when what would change is more than
/// [`REPLACE_BYTES`].
pub fn replace_in_folder(root: &std::path::Path, hits: &[Hit], query: &str, with: &str, how: pado_editor::search::How, open: &[PathBuf]) -> Result<FolderReplace, String> {
    if with.contains(['\r', '\n']) {
        return Err(i18n::t("search.no_newline").into());
    }
    let mut files: Vec<(&PathBuf, Vec<std::ops::Range<usize>>)> = Vec::new();
    for hit in hits {
        match files.iter_mut().find(|(path, _)| *path == &hit.path) {
            Some((_, ranges)) => ranges.push(hit.found.range.clone()),
            None => files.push((&hit.path, vec![hit.found.range.clone()])),
        }
    }
    let mut out = FolderReplace::default();
    let mut held = 0;
    for (path, mut ranges) in files {
        let mut skip = |why: &str| out.skipped.push((path.clone(), why.to_string()));
        if open.contains(path) {
            skip(i18n::t("search.skip.open_in_tab"));
            continue;
        }
        let fine = std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && !m.file_type().is_symlink() && m.len() <= FILE_BYTES);
        if !fine || !pado_core::places::inside(root, path) {
            skip(i18n::t("search.skip.unreadable"));
            continue;
        }
        let Ok(before) = std::fs::read(path).map_err(|_| ()).and_then(|bytes| String::from_utf8(bytes).map_err(|_| ())) else {
            skip(i18n::t("search.skip.unreadable"));
            continue;
        };
        let text = Rope::from_str(&before);
        ranges.sort_by_key(|r| r.start);
        let still = ranges.windows(2).all(|w| w[0].end <= w[1].start) && ranges.iter().all(|r| r.end <= text.len_chars() && pado_editor::search::same_how(&text.slice(r.clone()).to_string(), query, how));
        if !still {
            skip(i18n::t("search.skip.changed"));
            continue;
        }
        let mut after = String::with_capacity(before.len());
        let mut at = 0;
        for r in &ranges {
            let (from, to) = (text.char_to_byte(r.start), text.char_to_byte(r.end));
            after.push_str(&before[at..from]);
            after.push_str(&pado_editor::search::replacement(&before[from..to], query, with, how));
            at = to;
        }
        after.push_str(&before[at..]);
        if after == before {
            continue;
        }
        held += before.len() + after.len();
        if held > REPLACE_BYTES {
            return Err(i18n::t("search.too_many_files").into());
        }
        out.done.push(Rewritten { path: path.clone(), before, after, places: ranges.len() });
    }
    // Only now is anything written. A file that can't be written is left out, as it was.
    let mut written = Vec::new();
    for file in out.done {
        match write_whole(&file.path, &file.after) {
            Ok(()) => written.push(file),
            Err(error) => out.skipped.push((file.path.clone(), i18n::tr!("search.skip.write_failed", error = error))),
        }
    }
    out.done = written;
    Ok(out)
}

/// Takes a folder-wide replacement back: each file that still holds exactly what the replacement
/// wrote gets what it held before. One changed since is left alone. Returns (put back, left).
pub fn undo_folder(done: &[Rewritten]) -> (usize, usize) {
    let mut back = 0;
    for file in done {
        let same = std::fs::read_to_string(&file.path).is_ok_and(|now| now == file.after);
        if same && write_whole(&file.path, &file.before).is_ok() {
            back += 1;
        }
    }
    (back, done.len() - back)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_wide_replacement_is_checked_written_whole_and_taken_back() {
        let root = std::env::temp_dir().join(format!("pado-replace-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        let file = |name: &str, text: &str| {
            let path = root.join("src").join(name);
            std::fs::write(&path, text).unwrap();
            path
        };
        let (a, b, open, stale) = (file("a.ts", "let total = sum(1);\r\nsum(2); // 합\r\n"), file("b.ts", "sum(3)\n"), file("open.ts", "sum(4)\n"), file("stale.ts", "sum(5)\n"));
        let how = pado_editor::search::How { regex: true, ..Default::default() };
        let cancel = AtomicBool::new(false);
        let found = run(&Source::Folder(root.clone()), r"sum\((\d)\)", how, &cancel);
        assert_eq!(found.hits.len(), 5);
        // One file changes after it was searched, and one is open in a tab.
        std::fs::write(&stale, "other\n").unwrap();
        let out = replace_in_folder(&root, &found.hits, r"sum\((\d)\)", "add(${1}, 0)", how, &[open.clone()]).unwrap();
        assert_eq!(out.done.iter().map(|f| (f.path.clone(), f.places)).collect::<Vec<_>>(), [(a.clone(), 2), (b.clone(), 1)]);
        assert_eq!(out.skipped.len(), 2);
        // Line endings and everything around the matches stay as they were.
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "let total = add(1, 0);\r\nadd(2, 0); // 합\r\n");
        assert_eq!((std::fs::read_to_string(&b).unwrap(), std::fs::read_to_string(&open).unwrap(), std::fs::read_to_string(&stale).unwrap()), ("add(3, 0)\n".to_string(), "sum(4)\n".to_string(), "other\n".to_string()));
        assert!(std::fs::read_dir(root.join("src")).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().ends_with(".pado-tmp")));
        // Taking it back leaves alone a file changed since.
        std::fs::write(&b, "add(3, 0) // edited\n").unwrap();
        assert_eq!(undo_folder(&out.done), (1, 1));
        assert_eq!((std::fs::read_to_string(&a).unwrap(), std::fs::read_to_string(&b).unwrap()), ("let total = sum(1);\r\nsum(2); // 합\r\n".to_string(), "add(3, 0) // edited\n".to_string()));
        // A line break can't be put in, and a file outside the folder is not touched.
        assert!(replace_in_folder(&root, &found.hits, "x", "a\nb", how, &[]).is_err());
        let outside = std::env::temp_dir().join(format!("pado-replace-out-{}.txt", std::process::id()));
        std::fs::write(&outside, "sum(9)\n").unwrap();
        let hit = Hit { path: outside.clone(), found: Match { range: 0..6, line: 0, column: 0, preview: String::new() } };
        let none = replace_in_folder(&root, &[hit], r"sum\((\d)\)", "x", how, &[]).unwrap();
        assert!(none.done.is_empty() && none.skipped.len() == 1 && std::fs::read_to_string(&outside).unwrap() == "sum(9)\n");
        let _ = std::fs::remove_file(&outside);
        let _ = std::fs::remove_dir_all(&root);
    }
    #[test]
    fn folder_search_skips_binary_large_and_generated_files_and_bounds_matches() {
        let root = std::env::temp_dir().join(format!("pado-search-{}", std::process::id()));
        std::fs::create_dir_all(root.join("node_modules")).unwrap();
        std::fs::write(root.join("a.txt"), "한글🙂 needle\r\nneedle").unwrap();
        std::fs::write(root.join("binary.bin"), b"needle\0").unwrap();
        std::fs::write(root.join("large.txt"), vec![b'x'; FILE_BYTES as usize+1]).unwrap();
        std::fs::write(root.join("node_modules/a.txt"), "needle").unwrap();
        let results = run(&Source::Folder(root.clone()), "needle", pado_editor::search::How { ignore_case: false, ..Default::default() }, &AtomicBool::new(false));
        assert_eq!(results.hits.len(), 2);
        assert_eq!(results.skipped, 2);
        assert_eq!(results.hits[0].found.range, 4..10);
        std::fs::write(root.join("a.txt"), "needle\n".repeat(HITS+1)).unwrap();
        let results = run(&Source::Folder(root.clone()), "needle", pado_editor::search::How { ignore_case: false, ..Default::default() }, &AtomicBool::new(false));
        assert!(results.limited && results.hits.len() == HITS);
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn changed_queries_discard_old_results_and_drop_cancels() {
        let mut search = Search::new(Source::Folder(PathBuf::new()));
        let (tx, rx) = mpsc::sync_channel(1);
        search.started = "old".into();
        search.wanted = "old".into();
        search.job = Some(rx);
        search.query("new");
        search.query("old"); // Returning to the same text must not revive its cancelled job.
        tx.send(Results { error: "old result".into(), ..Default::default() }).unwrap();
        search.poll();
        assert!(search.results.error.is_empty() && search.results.hits.is_empty());
        let cancelled = search.cancel.clone();
        drop(search);
        assert!(cancelled.load(Ordering::Relaxed));
    }
}
