//! Pado's own code index. It answers one question fast enough to ask on every keystroke: "the
//! cursor is here; what else in this project should a model see?" The answer is drawn from three
//! things kept in memory (the files' own text is not: it is read from the folder when a piece of
//! it is shown, and only what the editor holds differently from the folder is kept):
//!
//! - what every file defines (symbols.rs), so the names used near the cursor come with their
//!   signatures instead of being guessed;
//! - where similar code is, found by the identifiers two pieces of code share, so the project's
//!   own habits are shown rather than described. No embedding model and no GPU;
//! - what was just edited, the strongest hint of what comes next.
//!
//! Built once per folder in parallel, then kept current file by file as the user types. Nothing
//! here knows a window or model; shells and the completion engine call it. The service module
//! provides authenticated loopback transport for the app's thin MCP clients.
use std::collections::{HashMap, HashSet, VecDeque};
use std::borrow::Cow;
use std::path::Path;
use std::sync::Arc;

pub mod board;
pub mod chart;
pub mod service;
pub mod calls;
pub mod imports;
pub mod symbols;
pub mod work;
pub use symbols::{Lang, Symbol};

/// Lines of code per piece compared for similarity, and how far the next piece starts after it.
const CHUNK: usize = 16;
const STRIDE: usize = 8;
/// Files larger than this are generated or data, not something to complete from.
const MAX_FILE: u64 = 400_000;
/// The most threads a folder is indexed with.
const BUILD_THREADS: usize = 8;
const RECENT: usize = 8;

const SOURCE: [&str; 34] = [
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts", "py", "pyi", "go", "java", "kt", "cs", "c", "h", "cpp", "hpp", "cc", "rb", "swift", "php", "css", "scss", "html", "vue", "svelte", "sql", "sh", "ps1",
    "lua", "dart", "zig",
];

fn is_source(path: &str) -> bool {
    path.rsplit('.').next().is_some_and(|ext| SOURCE.contains(&ext.to_ascii_lowercase().as_str()))
}

/// FNV-1a: token strings are compared millions of times, their hashes are enough.
fn hash(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h = (h ^ b.to_ascii_lowercase() as u64).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// The identifiers of a piece of code, each once: whole (`parse_reply`) and by part (`parse`,
/// `reply`), so `parseReply` and `parse_reply` are known to be about the same thing.
pub fn identifiers(text: &str) -> Vec<&str> {
    let mut out = vec![];
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i].is_ascii_alphabetic() || bytes[i] == b'_' {
            let start = i;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            if i - start >= 3 {
                out.push(&text[start..i]);
            }
        } else {
            i += 1;
        }
    }
    out
}

fn tokens(text: &str) -> HashSet<u64> {
    let mut set = HashSet::new();
    for id in identifiers(text) {
        set.insert(hash(id));
        // Parts: at an underscore, and where lower case turns to upper.
        let b = id.as_bytes();
        let mut start = 0;
        for i in 1..=b.len() {
            let cut = i == b.len() || b[i] == b'_' || (b[i].is_ascii_uppercase() && b[i - 1].is_ascii_lowercase());
            if cut {
                let part = id[start..i].trim_matches('_');
                if part.len() >= 3 && part.len() < id.len() {
                    set.insert(hash(part));
                }
                start = i;
            }
        }
    }
    set
}

struct File {
    path: String,
    /// The text, when it is not what the folder holds: an editor's unsaved text, or a file of an
    /// index that has no folder. Otherwise the text is read from the folder when it is needed.
    held: Option<String>,
    /// The folder the text is read from when it is not held.
    folder: Option<Arc<Path>>,
    /// How long the indexed text was, in bytes.
    len: u32,
    /// Byte offset of each line's start.
    lines: Vec<u32>,
    symbols: Vec<Symbol>,
    /// How many tokens each chunk has.
    sizes: Vec<u16>,
    /// Every token of the file once, for taking the file out of the index again. Kept, and not
    /// read off the text then: by that time the folder may hold another text.
    tokens: Box<[u64]>,
}

impl File {
    fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// The file's text: the held one, or the folder's as it is now (empty when it can't be read).
    /// Reads a file: take it once for several pieces.
    fn text(&self) -> Cow<'_, str> {
        match (&self.held, &self.folder) {
            (Some(text), _) => Cow::Borrowed(text.as_str()),
            (None, Some(folder)) => Cow::Owned(std::fs::read_to_string(folder.join(&self.path)).unwrap_or_default()),
            (None, None) => Cow::Borrowed(""),
        }
    }

    /// Lines `from..to` of `text`, which is this file's text as [`File::text`] gave it. When the
    /// folder's file is no longer the one that was indexed, the lines are counted in what is
    /// there now, so a piece is never cut in the wrong place.
    fn slice_in<'a>(&self, text: &'a str, from: usize, to: usize) -> &'a str {
        if text.len() == self.len as usize {
            let start = self.lines.get(from).copied().unwrap_or(self.len) as usize;
            let end = self.lines.get(to).copied().unwrap_or(self.len) as usize;
            if let Some(part) = text.get(start..end.max(start)) {
                return part.trim_end_matches(['\r', '\n']);
            }
        }
        let at = |line: usize| if line == 0 { 0 } else { text.match_indices('\n').nth(line - 1).map_or(text.len(), |(i, _)| i + 1) };
        let (start, end) = (at(from), at(to));
        text[start..end.max(start)].trim_end_matches(['\r', '\n'])
    }

    /// Lines `from..to`, for one piece of a file. Reads the file when its text is not held.
    fn slice(&self, from: usize, to: usize) -> String {
        self.slice_in(&self.text(), from, to).to_string()
    }
}

/// A file read and parsed, not yet in the index (the part that runs in parallel).
struct Parsed(File, Vec<Vec<u64>>);

/// The tokens of each chunk of a file, in order: the same every time for the same text.
fn chunk_tokens(file: &File) -> Vec<Vec<u64>> {
    let n = file.line_count();
    let text = file.text();
    let (mut at, mut out) = (0, vec![]);
    loop {
        let mut set: Vec<u64> = tokens(file.slice_in(&text, at, (at + CHUNK).min(n))).into_iter().collect();
        set.sort_unstable();
        out.push(set);
        if at + CHUNK >= n {
            break;
        }
        at += STRIDE;
    }
    out
}

fn parse(parsers: &mut symbols::Parsers, path: String, text: String) -> Parsed {
    let mut lines = vec![0u32];
    lines.extend(text.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i as u32 + 1));
    if lines.last().copied() == Some(text.len() as u32) && lines.len() > 1 {
        lines.pop();
    }
    let symbols = parsers.symbols(&path, &text);
    let len = text.len() as u32;
    let mut file = File { path, held: Some(text), folder: None, len, lines, symbols, sizes: vec![], tokens: Box::default() };
    let sets = chunk_tokens(&file);
    file.sizes = sets.iter().map(|set| set.len().min(u16::MAX as usize) as u16).collect();
    let mut all: Vec<u64> = sets.iter().flatten().copied().collect();
    all.sort_unstable();
    all.dedup();
    file.tokens = all.into_boxed_slice();
    Parsed(file, sets)
}

/// An edit the user just made, kept to show the model what they are in the middle of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub path: String,
    pub line: u32,
    pub before: String,
    pub after: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// The signature of something named near the cursor.
    Definition,
    /// Code elsewhere in the project that shares its identifiers.
    Similar,
    /// A recent edit.
    Recent,
}

/// One piece of context for a model.
#[derive(Clone, Debug)]
pub struct Snippet {
    pub kind: Kind,
    pub path: String,
    /// Where it starts in its file, from 0.
    pub line: u32,
    pub text: String,
    pub score: f32,
}

/// Where the cursor is and how much context is wanted.
pub struct Query<'a> {
    /// The file being edited, relative to the indexed folder, with forward slashes.
    pub path: &'a str,
    /// Its text as it is in the editor now, saved or not.
    pub text: &'a str,
    /// The cursor's line, from 0.
    pub line: usize,
    /// The most characters of context to return.
    pub budget: usize,
}

#[derive(Default)]
pub struct Index {
    files: Vec<Option<File>>,
    by_path: HashMap<String, u32>,
    /// name → (file, symbol).
    names: HashMap<String, Vec<(u32, u32)>>,
    /// token → (file, chunk).
    postings: HashMap<u64, Vec<(u32, u32)>>,
    chunks: usize,
    recent: VecDeque<Edit>,
    vacant: Vec<u32>,
    /// The folder the index was built from: its files' text is read from there, not kept.
    folder: Option<Arc<Path>>,
    links: std::sync::OnceLock<Vec<Vec<(u32, Option<u32>, String)>>>,
    sources: std::sync::OnceLock<HashMap<String,Vec<u32>>>,
}

/// What an index holds, for showing the user and for tests.
#[derive(Debug, PartialEq, Eq)]
pub struct Stats {
    pub files: usize,
    pub symbols: usize,
    pub chunks: usize,
    pub bytes: usize,
}

/// Languages that share their names: TypeScript and TSX are one family.
fn family(lang: Lang) -> u8 {
    match lang {
        Lang::Rust => 0,
        Lang::TypeScript | Lang::Tsx => 1,
        Lang::Python => 2,
        Lang::Go => 3,
        Lang::Java | Lang::Kotlin => 4,
        Lang::CSharp => 5,
        Lang::C | Lang::Cpp => 6,
        Lang::Ruby => 7,
        Lang::Php => 8,
        Lang::Swift => 9,
    }
}

/// What `id` is asked of on its line: `board` in `board::load` (a path: a module or a type) or in
/// `board.load` (a value, or a module brought in whole).
fn qualifier<'a>(line: &'a str, id: &str) -> Option<(&'a str, bool)> {
    let at = (id.as_ptr() as usize).checked_sub(line.as_ptr() as usize).filter(|at| *at <= line.len())?;
    let before = &line[..at];
    let (rest, path) = match before.strip_suffix("::") {
        Some(rest) => (rest, true),
        None => (before.strip_suffix('.')?, false),
    };
    let start = rest.rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).map_or(0, |i| i + 1);
    (start < rest.len()).then(|| (&rest[start..], path))
}

pub fn norm_path(path: &str) -> String {
    path.replace('\\', "/").trim_start_matches("./").to_string()
}

impl Index {
    /// Indexes a folder: every source file that git wouldn't ignore, read and parsed on all cores.
    pub fn build(root: &Path) -> Index {
        let mut paths = vec![];
        for entry in ignore::WalkBuilder::new(root).build().flatten() {
            let Some(rel) = entry.path().strip_prefix(root).ok().and_then(|p| p.to_str()) else { continue };
            if entry.file_type().is_some_and(|t| t.is_file()) && is_source(rel) && entry.metadata().is_ok_and(|m| m.len() <= MAX_FILE) {
                paths.push(norm_path(rel));
            }
        }
        // Not every core: each parsing thread leaves its working memory behind in the process
        // (measured on 12 MB of source: 53 MB with one thread, 61 with four, 77 with 24), and
        // past a few threads the build gains little.
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(BUILD_THREADS).min(paths.len().max(1));
        let folder: Arc<Path> = Arc::from(root);
        let mut index = Index { folder: Some(folder.clone()), ..Index::default() };
        // Each file's place is given out in the order the folder was walked, so the index comes
        // out the same however the threads take their turns.
        for path in &paths {
            index.by_path.insert(path.clone(), index.files.len() as u32);
            index.files.push(None);
        }
        // Files are parsed on all cores and put in as they come, a few waiting at most. Parsed
        // files held until all were done cost several times the finished index while it was
        // built, and that memory did not go back to the system afterwards.
        let next = std::sync::atomic::AtomicUsize::new(0);
        let (send, receive) = std::sync::mpsc::sync_channel::<Parsed>(threads * 2);
        std::thread::scope(|scope| {
            for _ in 0..threads {
                let (send, next, paths) = (send.clone(), &next, &paths);
                scope.spawn(move || {
                    let mut parsers = symbols::Parsers::default();
                    while let Some(rel) = paths.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        // Not text (or not UTF-8): nothing to complete from.
                        let Ok(text) = std::fs::read_to_string(root.join(rel)) else { continue };
                        let mut parsed = parse(&mut parsers, rel.clone(), text);
                        // The text is let go as soon as it is parsed: the folder has it.
                        parsed.0.held = None;
                        if send.send(parsed).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(send);
            for mut parsed in receive {
                parsed.0.folder = Some(folder.clone());
                index.insert(parsed);
            }
        });
        // A file that could not be read gives its place back.
        let unread: Vec<String> = index.by_path.iter().filter(|(_, id)| index.files[**id as usize].is_none()).map(|(path, _)| path.clone()).collect();
        for path in unread {
            if let Some(id) = index.by_path.remove(&path) {
                index.vacant.push(id);
            }
        }
        index.vacant.sort_unstable_by(|a, b| b.cmp(a));
        // In file order, as if the files had been put in one after another; and lists grown one
        // push at a time hold room they will not use.
        for list in index.postings.values_mut() {
            list.sort_unstable();
            list.shrink_to_fit();
        }
        for list in index.names.values_mut() {
            list.sort_unstable();
            list.shrink_to_fit();
        }
        index.postings.shrink_to_fit();
        index.names.shrink_to_fit();
        index
    }

    fn insert(&mut self, Parsed(file, sets): Parsed) {
        self.links.take();
        self.sources.take();
        let id = match self.by_path.get(&file.path) {
            Some(&id) => id,
            None => {
                let id = self.vacant.pop().unwrap_or_else(|| {
                    self.files.push(None);
                    self.files.len() as u32 - 1
                });
                self.by_path.insert(file.path.clone(), id);
                id
            }
        };
        for (i, s) in file.symbols.iter().enumerate() {
            self.names.entry(s.name.clone()).or_default().push((id, i as u32));
        }
        for (c, set) in sets.iter().enumerate() {
            for t in set {
                self.postings.entry(*t).or_default().push((id, c as u32));
            }
        }
        self.chunks += sets.len();
        self.files[id as usize] = Some(file);
    }

    fn take_out(&mut self, id: u32) {
        self.links.take();
        self.sources.take();
        let Some(file) = self.files[id as usize].take() else { return };
        for s in &file.symbols {
            if let Some(list) = self.names.get_mut(&s.name) {
                list.retain(|(f, _)| *f != id);
                if list.is_empty() {
                    self.names.remove(&s.name);
                }
            }
        }
        for t in file.tokens.iter() {
            if let Some(list) = self.postings.get_mut(t) {
                list.retain(|(f, _)| *f != id);
                if list.is_empty() {
                    self.postings.remove(t);
                }
            }
        }
        self.chunks -= file.sizes.len();
    }

    /// A file changed (in the editor or on disk): only that file is read again.
    pub fn update(&mut self, path: &str, text: &str) {
        let path = norm_path(path);
        if let Some(&id) = self.by_path.get(&path) {
            self.take_out(id);
        }
        if is_source(&path) && text.len() as u64 <= MAX_FILE {
            let mut parsed = parse(&mut symbols::Parsers::default(), path, text.to_string());
            // What the folder already holds is not kept a second time; an unsaved text is.
            if let Some(folder) = &self.folder {
                if std::fs::read(folder.join(&parsed.0.path)).is_ok_and(|bytes| bytes == text.as_bytes()) {
                    parsed.0.held = None;
                    parsed.0.folder = Some(folder.clone());
                }
            }
            self.insert(parsed);
        }
    }

    pub fn remove(&mut self, path: &str) {
        if let Some(id) = self.by_path.remove(&norm_path(path)) {
            self.take_out(id);
            self.vacant.push(id);
        }
    }

    /// Remembers an edit the user just made; the last few are offered as context.
    pub fn note_edit(&mut self, edit: Edit) {
        // Typing on in the same place replaces the note rather than filling the list with it.
        if self.recent.back().is_some_and(|last| last.path == edit.path && last.line.abs_diff(edit.line) <= 1) {
            let first = self.recent.pop_back().map(|l| l.before).unwrap_or_default();
            self.recent.push_back(Edit { before: first, ..edit });
        } else {
            self.recent.push_back(edit);
        }
        while self.recent.len() > RECENT {
            self.recent.pop_front();
        }
    }

    /// Drops the remembered edits (a different folder was opened, or a measurement starts over).
    pub fn forget_edits(&mut self) {
        self.recent.clear();
    }

    pub fn stats(&self) -> Stats {
        let files: Vec<&File> = self.files.iter().flatten().collect();
        Stats { files: files.len(), symbols: files.iter().map(|f| f.symbols.len()).sum(), chunks: self.chunks, bytes: files.iter().map(|f| f.len as usize).sum() }
    }

    /// Where a name is defined, most specific first.
    pub fn definitions(&self, name: &str) -> Vec<(&str, &Symbol)> {
        self.names.get(name).into_iter().flatten().filter_map(|(f, s)| self.files[*f as usize].as_ref().map(|file| (file.path.as_str(), &file.symbols[*s as usize]))).collect()
    }

    /// How telling a token is: one found in few places says more than one found everywhere.
    fn weight(&self, token: u64) -> f32 {
        let df = self.postings.get(&token).map_or(0, Vec::len) as f32;
        (1.0 + self.chunks as f32 / (1.0 + df)).ln()
    }

    /// The pieces of the project most like `text`, best first, leaving out `skip` (the place the
    /// text itself came from).
    pub fn similar(&self, text: &str, skip: Option<(&str, usize)>, limit: usize) -> Vec<Snippet> {
        let query = tokens(text);
        let skip = skip.and_then(|(path, line)| self.by_path.get(&norm_path(path)).map(|id| (*id, line)));
        let mut scores: HashMap<(u32, u32), f32> = HashMap::new();
        for t in &query {
            let Some(list) = self.postings.get(t) else { continue };
            // A token in a quarter of the project (`let`, `self`, `return`) tells nothing and costs the most.
            if list.len() * 4 > self.chunks.max(8) {
                continue;
            }
            let w = self.weight(*t);
            for key in list {
                *scores.entry(*key).or_default() += w;
            }
        }
        let mut ranked: Vec<((u32, u32), f32)> = scores
            .into_iter()
            .filter(|((f, c), _)| skip.is_none_or(|(sf, line)| *f != sf || (*c as usize * STRIDE).abs_diff(line) > CHUNK + STRIDE))
            .map(|((f, c), s)| {
                // Long chunks match more by size alone.
                let size = self.files[f as usize].as_ref().and_then(|file| file.sizes.get(c as usize)).map_or(1, |size| *size as usize).max(1) as f32;
                ((f, c), s / size.sqrt())
            })
            .collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        let mut out: Vec<Snippet> = vec![];
        let mut taken: Vec<(u32, u32)> = vec![];
        for ((f, c), score) in ranked {
            // Neighbouring chunks overlap by half; one of them is enough.
            if taken.iter().any(|(tf, tc)| *tf == f && tc.abs_diff(c) <= 1) {
                continue;
            }
            let Some(file) = self.files[f as usize].as_ref() else { continue };
            let from = c as usize * STRIDE;
            taken.push((f, c));
            out.push(Snippet { kind: Kind::Similar, path: file.path.clone(), line: from as u32, text: file.slice(from, (from + CHUNK).min(file.line_count())), score });
            if out.len() >= limit {
                break;
            }
        }
        out
    }

    /// The signatures of what the code around the cursor names, when the name is defined somewhere
    /// the model can't see: another file, or this one far from the cursor.
    ///
    /// A name defined in several places is settled by what the file says about it: the definition
    /// it imports, or the one its qualifier names (`board::load`, `Board::new`), and failing those
    /// the one in this file. The others are then left out, however many there are.
    fn near_definitions(&self, q: &Query, lines: &[&str]) -> Vec<Snippet> {
        let to = (q.line + 4).min(lines.len());
        let from = q.line.saturating_sub(10).min(to);
        let here = self.by_path.get(&norm_path(q.path)).copied();
        let imports = imports::of(q.path, q.text);
        let imported = |local: &str| imports.iter().find(|m| m.local == local);
        let mut seen = HashSet::new();
        let mut out = vec![];
        for (i, line) in lines[from..to].iter().enumerate() {
            for id in identifiers(line) {
                if !seen.insert(id) {
                    continue;
                }
                let import = imported(id).filter(|m| m.name != "*");
                let Some(defs) = self.names.get(import.map_or(id, |m| m.name.as_str())) else { continue };
                let qualifier = qualifier(line, id);
                // How sure it is that a definition is the one meant: 2 the file says so, 1 it is in
                // this file, 0 nothing says.
                let rank = |f: u32, file: &File, sym: &Symbol| -> u8 {
                    let named = import.is_some_and(|m| m.from.is(&file.path))
                        || qualifier.is_some_and(|(name, path)| {
                            imported(name).is_some_and(|m| m.from.is(&file.path)) || (path && (sym.parent.as_deref() == Some(name) || imports::Source::Module(name.to_string()).is(&file.path)))
                        });
                    if named {
                        2
                    } else if Some(f) == here {
                        1
                    } else {
                        0
                    }
                };
                let found: Vec<(u32, &File, &Symbol, u8)> = defs
                    .iter()
                    .filter_map(|(f, s)| {
                        let file = self.files[*f as usize].as_ref()?;
                        let sym = &file.symbols[*s as usize];
                        // A Rust `board` says nothing about a TypeScript `board`.
                        (Lang::of(&file.path).map(family) == Lang::of(q.path).map(family)).then(|| (*f, file, sym, rank(*f, file, sym)))
                    })
                    .collect();
                let best = found.iter().map(|d| d.3).max().unwrap_or(0);
                // `new`, `default`, `run`: defined in many places, and nothing says which is meant.
                if best == 0 && defs.len() > 4 {
                    continue;
                }
                // `item.title` is a field or a method of something; a free `fn title` elsewhere is
                // another thing with the same name.
                let member = best < 2 && qualifier.is_some_and(|(_, path)| !path);
                let meant = found.iter().filter(|d| d.3 == best).count().max(1);
                for (f, file, sym, r) in found {
                    if r < best || (member && sym.kind != "method") {
                        continue;
                    }
                    // Already on screen for the model.
                    if Some(f) == here && (sym.line as usize).abs_diff(q.line) <= 40 {
                        continue;
                    }
                    // A test's helper is rarely what code outside the tests means by the name.
                    let in_tests = sym.parent.as_deref() == Some("tests") || file.path.contains(".test.") || file.path.contains("/tests/");
                    let closeness = if in_tests { 0.0 } else { 1.0 } / (1.0 + (from + i).abs_diff(q.line) as f32) - if in_tests { 0.7 } else { 0.0 };
                    let text = match &sym.parent {
                        Some(p) => format!("{} // in {p}", sym.signature),
                        None => sym.signature.clone(),
                    };
                    // One the file names is worth more than one that merely has the name.
                    let sure = if r == 2 { 1.5 } else { 1.0 };
                    out.push(Snippet { kind: Kind::Definition, path: file.path.clone(), line: sym.line, text, score: sure * (1.0 + closeness) / meant as f32 });
                }
            }
        }
        out.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.path.cmp(&b.path)).then(a.line.cmp(&b.line)));
        // More than a handful stops being context and starts being noise.
        out.truncate(8);
        out
    }

    /// The context for a cursor: definitions, similar code and recent edits, the best of each
    /// within the budget. Definitions are short and the most often needed, so they go first.
    pub fn context(&self, q: &Query) -> Vec<Snippet> {
        let lines: Vec<&str> = q.text.lines().collect();
        let around = lines[q.line.saturating_sub(12).min(lines.len())..(q.line + 3).min(lines.len())].join("\n");
        let definitions = self.near_definitions(q, &lines);
        let similar = self.similar(&around, Some((q.path, q.line)), 6);
        let recent: Vec<Snippet> = self
            .recent
            .iter()
            .rev()
            .enumerate()
            .map(|(i, e)| Snippet { kind: Kind::Recent, path: e.path.clone(), line: e.line, text: format!("-{}\n+{}", e.before.replace('\n', "\n-"), e.after.replace('\n', "\n+")), score: 1.0 / (1 + i) as f32 })
            .collect();
        let mut out = vec![];
        let mut left = q.budget;
        // Each kind gets a share first, so a few long similar chunks can't crowd the rest out;
        // what a kind leaves unused goes to the others in a second pass.
        let mut rest = vec![];
        for (list, share) in [(definitions, 0.4), (recent, 0.2), (similar, 0.4)] {
            let mut room = (q.budget as f32 * share) as usize;
            for s in list {
                if s.text.len() <= room && s.text.len() <= left {
                    room -= s.text.len();
                    left -= s.text.len();
                    out.push(s);
                } else {
                    rest.push(s);
                }
            }
        }
        for s in rest {
            if s.text.len() <= left {
                left -= s.text.len();
                out.push(s);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(files: &[(&str, &str)]) -> Index {
        let mut index = Index::default();
        for (path, text) in files {
            index.update(path, text);
        }
        index
    }

    const BOARD: &str = "pub struct Board { pub items: Vec<Item> }\n\nimpl Board {\n    pub fn item(&self, id: &str) -> Option<&Item> {\n        self.items.iter().find(|i| i.id == id)\n    }\n}\n\npub fn is_ready(item: &Item, board: &Board) -> bool {\n    item.status == Status::Todo && !item.decision\n}\n";
    const RULES: &str = "use crate::Board;\n\npub fn next_for(board: &Board, profile: Option<&str>) -> Option<&Item> {\n    board.items.iter().find(|i| is_ready(i, board))\n}\n";

    #[test]
    fn identifiers_are_split_into_their_parts() {
        assert_eq!(identifiers("let x = parse_reply(text); // ok"), ["let", "parse_reply", "text"]);
        let t = tokens("parseReply parse_reply");
        assert!(t.contains(&hash("parse")) && t.contains(&hash("reply")) && t.contains(&hash("Reply")));
        // The same part from either spelling is one token.
        assert_eq!(tokens("parseReply").intersection(&tokens("parse_reply")).count(), 2);
    }

    #[test]
    fn names_near_the_cursor_come_with_their_signatures() {
        let i = index(&[("src/board.rs", BOARD), ("src/rules.rs", RULES)]);
        assert_eq!(i.stats().files, 2);
        let text = "fn hand_next(board: &Board) {\n    let next = next_for(board, None);\n    if is_ready(\n}\n";
        let got = i.context(&Query { path: "src/assign.rs", text, line: 2, budget: 2000 });
        let defs: Vec<&str> = got.iter().filter(|s| s.kind == Kind::Definition).map(|s| s.text.as_str()).collect();
        assert!(defs.contains(&"pub fn is_ready(item: &Item, board: &Board) -> bool"), "{defs:?}");
        assert!(defs.contains(&"pub fn next_for(board: &Board, profile: Option<&str>) -> Option<&Item>"), "{defs:?}");
        assert!(defs.contains(&"pub struct Board"), "{defs:?}");
        // The name on the cursor's own line counts for more than one two lines up.
        assert!(defs[0].contains("is_ready"), "{defs:?}");
    }

    #[test]
    fn the_definition_the_file_imports_is_the_one_shown() {
        let store = "export function load(key: string): Store { return read(key); }\n";
        let files: Vec<(String, String)> = (0..6).map(|n| (format!("src/other{n}.ts"), format!("export function load(n: number): Thing{n} {{ return n; }}\n"))).collect();
        let mut all: Vec<(&str, &str)> = files.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
        all.push(("src/lib/store.ts", store));
        let i = index(&all);
        let defs = |text: &str| -> Vec<String> { i.context(&Query { path: "src/agents/x.ts", text, line: text.lines().count() - 1, budget: 2000 }).into_iter().filter(|s| s.kind == Kind::Definition).map(|s| s.text).collect() };
        // Seven files define `load`: without a word from the file, none is shown.
        assert!(defs("const s = load(\n").is_empty());
        // The import names one.
        assert_eq!(defs("import { load } from \"../lib/store\";\nconst s = load(\n"), ["function load(key: string): Store"]);
        // Under another name, and through the module as a whole.
        assert_eq!(defs("import { load as open } from \"../lib/store\";\nconst s = open(\n"), ["function load(key: string): Store"]);
        assert_eq!(defs("import * as store from \"../lib/store\";\nconst s = store.load(\n"), ["function load(key: string): Store"]);
    }

    #[test]
    fn a_qualifier_says_which_definition_is_meant() {
        let board = "pub struct Board;\nimpl Board {\n    pub fn new(name: &str) -> Board { Board }\n}\npub fn load(app: &App) -> Board { Board }\n";
        let flow = "pub struct Flow;\nimpl Flow {\n    pub fn new(limit: u32) -> Flow { Flow }\n}\npub fn load(app: &App) -> Flow { Flow }\n";
        let i = index(&[("src/board.rs", board), ("src/flow.rs", flow)]);
        let defs = |text: &str| -> Vec<String> { i.context(&Query { path: "src/lib.rs", text, line: 0, budget: 2000 }).into_iter().filter(|s| s.kind == Kind::Definition && s.text.contains("fn ")).map(|s| s.text).collect() };
        assert_eq!(defs("let f = flow::load(\n"), ["pub fn load(app: &App) -> Flow"]);
        assert_eq!(defs("let b = Board::new(\n"), ["pub fn new(name: &str) -> Board // in Board"]);
        // With nothing said, both are offered.
        assert_eq!(defs("let b = load(\n").len(), 2);
    }

    #[test]
    fn a_field_is_not_taken_for_a_function_of_the_same_name() {
        let i = index(&[("src/view.ts", "export function title(key: string): string { return key; }\nexport class Row {\n  label(): string { return \"\"; }\n}\n")]);
        let defs = |text: &str| -> Vec<String> { i.context(&Query { path: "src/x.ts", text, line: 0, budget: 2000 }).into_iter().filter(|s| s.kind == Kind::Definition).map(|s| s.text).collect() };
        assert!(defs("if (!item.title.trim()) return;\n").is_empty());
        assert_eq!(defs("const t = title(\n"), ["function title(key: string): string"]);
        // A method is what a member can be.
        assert_eq!(defs("const l = row.label(\n"), ["label(): string // in Row"]);
    }

    #[test]
    fn a_name_defined_in_this_file_is_not_looked_for_elsewhere() {
        let own = format!("fn helper(a: u32) -> u32 {{ a }}\n{}fn main() {{\n    helper(\n}}\n", "// filler\n".repeat(60));
        let i = index(&[("src/a.rs", &own), ("src/b.rs", "fn helper(text: &str) -> String { text.into() }\n")]);
        let got = i.context(&Query { path: "src/a.rs", text: &own, line: 62, budget: 2000 });
        let defs: Vec<&str> = got.iter().filter(|s| s.kind == Kind::Definition).map(|s| s.text.as_str()).collect();
        assert_eq!(defs, ["fn helper(a: u32) -> u32"]);
    }

    #[test]
    fn what_is_on_screen_is_not_repeated() {
        let i = index(&[("src/board.rs", BOARD)]);
        let got = i.context(&Query { path: "src/board.rs", text: BOARD, line: 9, budget: 2000 });
        assert!(got.iter().all(|s| s.kind != Kind::Definition), "{got:?}");
    }

    #[test]
    fn similar_code_is_found_by_shared_identifiers() {
        let other = "fn unrelated() {\n    let window = open_window();\n    window.draw(color);\n}\n";
        let i = index(&[("src/board.rs", BOARD), ("src/rules.rs", RULES), ("src/ui.rs", other)]);
        let got = i.similar("board.items.iter().find(|i| i.status == Status::Done)", None, 3);
        assert_eq!(got[0].path, "src/board.rs", "{got:?}");
        assert!(got.iter().all(|s| s.path != "src/ui.rs"));
        // The place the text came from is left out.
        let own = i.similar(BOARD, Some(("src/board.rs", 4)), 3);
        assert!(own.iter().all(|s| s.path != "src/board.rs"), "{own:?}");
    }

    #[test]
    fn removed_file_slots_and_dependency_caches_do_not_accumulate_or_go_stale() {
        let mut index = Index::default();
        index.update("calc.py","def add(): pass\n");
        for i in 0..100 {
            let path = format!("app{i}.py");
            index.update(&path,"from calc import add\n\ndef total():\n    return add()\n");
            assert!(index.map().iter().find(|f| f.path == path).unwrap().takes.contains(&"calc.py".to_string()));
            index.remove(&path);
            assert_eq!(index.map().len(),1);
        }
        assert_eq!(index.files.len(),2);
        assert_eq!(index.by_path.len(),1);
        assert_eq!(index.vacant.len(),1);
    }

    #[test]
    fn a_changed_file_replaces_what_it_said_before() {
        let mut i = index(&[("src/board.rs", BOARD), ("src/rules.rs", RULES)]);
        assert_eq!(i.definitions("is_ready").len(), 1);
        i.update("src/board.rs", "pub fn is_waiting(item: &Item) -> bool { item.decision }\n");
        assert!(i.definitions("is_ready").is_empty());
        assert_eq!(i.definitions("is_waiting")[0].0, "src/board.rs");
        assert!(i.similar("Status::Todo decision", None, 3).iter().all(|s| !s.text.contains("Status::Todo")));
        i.remove("src\\board.rs");
        assert_eq!(i.stats().files, 1);
        assert!(i.definitions("is_waiting").is_empty());
        // Not source, or too big to be: left out.
        i.update("package-lock.json", "{}");
        assert_eq!(i.stats().files, 1);
    }

    #[test]
    fn recent_edits_are_offered_and_typing_on_does_not_flood_them() {
        let mut i = index(&[("src/board.rs", BOARD)]);
        for n in 0..3 {
            i.note_edit(Edit { path: "src/a.rs".into(), line: 10, before: format!("old{n}"), after: format!("new{n}") });
        }
        i.note_edit(Edit { path: "src/b.rs".into(), line: 3, before: "x".into(), after: "y".into() });
        let got = i.context(&Query { path: "src/c.rs", text: "fn main() {}\n", line: 0, budget: 500 });
        let recent: Vec<&str> = got.iter().filter(|s| s.kind == Kind::Recent).map(|s| s.text.as_str()).collect();
        // Newest first; the three edits in one place are one, from where it started to where it is.
        assert_eq!(recent, ["-x\n+y", "-old0\n+new2"]);
    }

    #[test]
    fn context_stays_inside_the_budget() {
        let i = index(&[("src/board.rs", BOARD), ("src/rules.rs", RULES)]);
        let text = "fn f(board: &Board) {\n    next_for(board, None); is_ready(\n}\n";
        for budget in [0, 60, 200, 5000] {
            let got = i.context(&Query { path: "src/x.rs", text, line: 1, budget });
            assert!(got.iter().map(|s| s.text.len()).sum::<usize>() <= budget, "budget {budget}");
        }
        // A cursor past the end of the text is not a crash.
        assert!(i.context(&Query { path: "src/x.rs", text: "", line: 50, budget: 100 }).len() <= 3);
    }

    /// The text of a folder's files is read from the folder, not kept; only what the editor
    /// holds differently is kept, and a file that changed or went behind the index's back is
    /// neither a crash nor a wrongly cut piece.
    #[test]
    fn text_is_read_from_the_folder_when_it_is_needed() {
        let root = std::env::temp_dir().join(format!("pado-index-text-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        let alpha = "pub fn alpha_total(prices: &[u32]) -> u32 {
    prices.iter().sum()
}
";
        std::fs::write(root.join("src/alpha.rs"), alpha).unwrap();
        let beta = "pub fn beta_label(name: &str) -> String {
    name.trim().to_string()
}
";
        std::fs::write(root.join("src/beta.rs"), beta).unwrap();
        let mut index = Index::build(&root);
        let held = |index: &Index, path: &str| index.files[index.by_path[path] as usize].as_ref().unwrap().held.is_some();
        assert_eq!(index.stats().files, 2);
        assert!(!held(&index, "src/alpha.rs") && !held(&index, "src/beta.rs"), "nothing is kept for files the folder has");
        assert_eq!(index.stats().bytes, alpha.len() + beta.len());
        // A piece is read from the folder when it is shown.
        let found = index.similar("alpha_total prices", None, 3);
        assert!(found.iter().any(|s| s.path == "src/alpha.rs" && s.text.contains("prices.iter().sum()")), "{found:?}");
        // What the editor holds and the folder does not is kept, and is what is shown.
        let unsaved = "pub fn alpha_total(prices: &[u32]) -> u32 {
    prices.iter().copied().max().unwrap_or(0)
}
";
        index.update("src/alpha.rs", unsaved);
        assert!(held(&index, "src/alpha.rs"));
        assert!(index.similar("alpha_total prices", None, 3).iter().any(|s| s.text.contains("copied().max()")));
        // Saved: the folder has it now, so it is let go again.
        std::fs::write(root.join("src/alpha.rs"), unsaved).unwrap();
        index.update("src/alpha.rs", unsaved);
        assert!(!held(&index, "src/alpha.rs"));
        assert!(index.similar("alpha_total prices", None, 3).iter().any(|s| s.text.contains("copied().max()")));
        // The folder's file changes without the index being told: what is there now is shown,
        // cut at its own lines, and telling the index afterwards leaves nothing of the old one.
        std::fs::write(root.join("src/beta.rs"), "// 한글 주석이 앞에 붙었어요
pub fn beta_label(name: &str) -> String {
    name.to_uppercase()
}
").unwrap();
        let shown = index.similar("beta_label name", None, 3);
        assert!(shown.iter().any(|s| s.path == "src/beta.rs" && s.text.contains("to_uppercase")), "{shown:?}");
        index.update("src/beta.rs", "pub fn gamma() {}
");
        assert!(index.similar("beta_label", None, 3).is_empty() && index.references("beta_label", 5).is_empty());
        // The file is gone from the folder: nothing to show, and no crash.
        std::fs::remove_file(root.join("src/alpha.rs")).unwrap();
        assert!(index.similar("alpha_total prices", None, 3).iter().all(|s| s.text.is_empty()));
        index.remove("src/alpha.rs");
        assert_eq!(index.stats().files, 1);
        let _ = std::fs::remove_dir_all(&root);
    }
}
