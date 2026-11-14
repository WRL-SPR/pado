//! Background text search. Closing the box cancels work; results are never saved.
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
                    self.results.error = "검색을 끝내지 못했어요".into();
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
            if text.len_bytes() > BUFFER_BYTES { out.error = "파일 안 검색은 16MiB까지예요".into(); return out; }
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

#[cfg(test)]
mod tests {
    use super::*;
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
