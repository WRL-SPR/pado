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
pub mod grammar;
pub mod service;
pub mod calls;
pub mod imports;
pub mod symbols;
pub mod work;
pub use grammar::Grammar;
pub use symbols::{Lang, Symbol};

/// Lines of code per piece compared for similarity, and how far the next piece starts after it.
const CHUNK: usize = 16;
const STRIDE: usize = 8;
/// Files larger than this are generated or data, not something to complete from.
const MAX_FILE: u64 = 400_000;
/// The most source one index holds, and the most files. Past either, the largest files are left
/// out (generated tables are the largest) and the index says it is partial.
const MAX_TOTAL: u64 = 512 * 1024 * 1024;
const MAX_FILES: usize = 100_000;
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

/// Folders of someone else's code kept in the project, and files a tool wrote: not the project's
/// own habits, and often the bulk of a big folder.
const VENDORED: [&str; 5] = ["node_modules", "vendor", "third_party", "third-party", "bower_components"];
const GENERATED: [&str; 7] = [".min.js", ".min.css", ".pb.go", "_pb2.py", ".generated.ts", ".g.dart", ".designer.cs"];

/// Whether the index takes a file at this path (relative, with forward slashes): source, and not
/// vendored or generated.
fn indexable(path: &str) -> bool {
    let low = path.to_ascii_lowercase();
    is_source(path) && !GENERATED.iter().any(|g| low.ends_with(g)) && !low.split('/').rev().skip(1).any(|dir| VENDORED.contains(&dir))
}

/// A file of a folder as the index last read it: its time and size.
pub(crate) type Stamp = (std::time::SystemTime, u64);

/// The files an index of `root` holds, with their stamps: every indexable file git wouldn't
/// ignore, up to [`MAX_FILE`] each and [`MAX_TOTAL`] and [`MAX_FILES`] in all (the smaller files
/// first). Also how many were left out for those two.
pub(crate) fn chosen(root: &Path) -> (Vec<(String, Stamp)>, usize) {
    let mut found = vec![];
    for entry in ignore::WalkBuilder::new(root).build().flatten() {
        let Some(rel) = entry.path().strip_prefix(root).ok().and_then(|p| p.to_str()) else { continue };
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let rel = norm_path(rel);
        if !indexable(&rel) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_file() && meta.len() <= MAX_FILE {
            found.push((rel, (meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH), meta.len())));
        }
    }
    limit(found, MAX_TOTAL, MAX_FILES)
}

/// The files kept of `found` within `total` bytes and `most` files, the smaller first, in the
/// order they were found; and how many were left out.
fn limit(found: Vec<(String, Stamp)>, total: u64, most: usize) -> (Vec<(String, Stamp)>, usize) {
    if found.iter().map(|(_, (_, len))| len).sum::<u64>() <= total && found.len() <= most {
        return (found, 0);
    }
    let mut by_size: Vec<usize> = (0..found.len()).collect();
    by_size.sort_by_key(|i| (found[*i].1.1, *i));
    let (mut keep, mut used) = (vec![false; found.len()], 0u64);
    for i in by_size.into_iter().take(most) {
        if used + found[i].1.1 > total {
            break;
        }
        used += found[i].1.1;
        keep[i] = true;
    }
    let all = found.len();
    let kept: Vec<_> = found.into_iter().zip(keep).filter_map(|(f, k)| k.then_some(f)).collect();
    let left = all - kept.len();
    (kept, left)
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
    /// How many lines it had. Where they start is not kept: the text is counted when it is read.
    lines: u32,
    symbols: Vec<Symbol>,
    /// How many tokens each chunk has.
    sizes: Vec<u16>,
    /// Whether its tokens are in the packed lists the folder was built into (see [`Postings`]).
    base: bool,
    /// Every token of the file once, for taking the file out of the plain lists again. Kept, and
    /// not read off the text then: by that time the folder may hold another text. Empty for a
    /// file in the packed lists, which is taken out by no longer counting it.
    tokens: Box<[u64]>,
}

/// Where each line of a text starts, counted once for taking several pieces of it.
pub(crate) struct Lines<'a> {
    text: &'a str,
    starts: Vec<usize>,
}

impl<'a> Lines<'a> {
    pub(crate) fn new(text: &'a str) -> Lines<'a> {
        let mut starts = vec![0];
        starts.extend(text.bytes().enumerate().filter(|(_, b)| *b == b'\n').map(|(i, _)| i + 1));
        if starts.last().copied() == Some(text.len()) && starts.len() > 1 {
            starts.pop();
        }
        Lines { text, starts }
    }

    pub(crate) fn count(&self) -> usize {
        self.starts.len()
    }

    /// Lines `from..to`, without the line break after the last.
    pub(crate) fn slice(&self, from: usize, to: usize) -> &'a str {
        let start = self.starts.get(from).copied().unwrap_or(self.text.len());
        let end = self.starts.get(to).copied().unwrap_or(self.text.len());
        self.text[start..end.max(start)].trim_end_matches(['\r', '\n'])
    }
}

impl File {
    fn line_count(&self) -> usize {
        self.lines as usize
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

    /// Lines `from..to`, for one piece of a file. Reads the file when its text is not held. The
    /// lines are counted in the text as it is, so when the folder's file is no longer the one that
    /// was indexed a piece is still never cut in the wrong place. For several pieces of one file,
    /// read it once and count it once with [`Lines`].
    fn slice(&self, from: usize, to: usize) -> String {
        Lines::new(&self.text()).slice(from, to).to_string()
    }
}

/// A file read and parsed, not yet in the index (the part that runs in parallel), with each of
/// its tokens and the chunks it is in, by token.
struct Parsed(File, Vec<(u64, Vec<u32>)>);

/// The tokens of each chunk of a text, in order: the same every time for the same text.
fn chunk_tokens(lines: &Lines) -> Vec<Vec<u64>> {
    let n = lines.count();
    let (mut at, mut out) = (0, vec![]);
    loop {
        let mut set: Vec<u64> = tokens(lines.slice(at, (at + CHUNK).min(n))).into_iter().collect();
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
    let symbols = parsers.symbols(&path, &text);
    let lines = Lines::new(&text);
    let sets = chunk_tokens(&lines);
    let count = lines.count() as u32;
    let sizes = sets.iter().map(|set| set.len().min(u16::MAX as usize) as u16).collect();
    // By token, as the lists keep them: one look in the table per token of the file rather than
    // per token of each chunk.
    let mut pairs: Vec<(u64, u32)> = sets.iter().enumerate().flat_map(|(c, set)| set.iter().map(move |t| (*t, c as u32))).collect();
    pairs.sort_unstable();
    let mut groups: Vec<(u64, Vec<u32>)> = vec![];
    for (t, c) in pairs {
        match groups.last_mut() {
            Some((last, chunks)) if *last == t => chunks.push(c),
            _ => groups.push((t, vec![c])),
        }
    }
    let len = text.len() as u32;
    let file = File { path, held: Some(text), folder: None, len, lines: count, symbols, sizes, base: false, tokens: Box::default() };
    Parsed(file, groups)
}

/// Which chunks of which files each token is in. Most of an index's memory: a big folder has
/// hundreds of millions of these. The lists the folder is built into are packed, in file order,
/// as small differences (a byte or two each instead of eight), one after another in one block
/// with a table sorted by token (no hash table's spare room, no allocation per token), and never
/// change: a file taken out of them is no longer counted (its [`File::base`] goes), and what is
/// put in afterwards (an edit, a new file) goes into plain lists beside them.
#[derive(Default)]
struct Postings {
    /// (token, where its list ends in `bytes`, how many pairs it has), by token. A list starts
    /// where the one before it ends. Pairs of files since taken out still count.
    table: Box<[(u64, u32, u32)]>,
    bytes: Box<[u8]>,
    plain: HashMap<u64, Vec<(u32, u32)>>,
}

/// One token's packed list while the folder is built: for each file, the difference from the
/// file before, how many chunks, and the chunks (the first, then the difference from the one
/// before), each as a varint.
#[derive(Default)]
struct Packing {
    bytes: Vec<u8>,
    count: u32,
    last: u32,
}

fn put_varint(out: &mut Vec<u8>, mut n: u32) {
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

fn take_varint(bytes: &[u8], at: &mut usize) -> u32 {
    let (mut n, mut shift) = (0u32, 0);
    while let Some(b) = bytes.get(*at) {
        *at += 1;
        n |= ((b & 0x7f) as u32) << shift;
        if b & 0x80 == 0 {
            break;
        }
        shift += 7;
    }
    n
}

impl Packing {
    /// Files must come in rising order.
    fn push(&mut self, file: u32, chunks: &[u32]) {
        debug_assert!(self.bytes.is_empty() || file > self.last);
        let gap = file - if self.bytes.is_empty() { 0 } else { self.last };
        put_varint(&mut self.bytes, gap);
        put_varint(&mut self.bytes, chunks.len() as u32);
        let mut before = 0;
        for (i, c) in chunks.iter().enumerate() {
            put_varint(&mut self.bytes, if i == 0 { *c } else { c - before });
            before = *c;
        }
        self.last = file;
        self.count += chunks.len() as u32;
    }
}

/// Every (file, chunk) of one packed list.
fn unpack(bytes: &[u8], mut f: impl FnMut(u32, u32)) {
    let (mut at, mut file) = (0, 0u32);
    while at < bytes.len() {
        file += take_varint(bytes, &mut at);
        let n = take_varint(bytes, &mut at);
        let mut chunk = 0;
        for i in 0..n {
            let d = take_varint(bytes, &mut at);
            chunk = if i == 0 { d } else { chunk + d };
            f(file, chunk);
        }
    }
}

impl Postings {
    /// Lays the lists made while building one after another, as they are kept.
    fn pack(lists: HashMap<u64, Packing>) -> (Box<[(u64, u32, u32)]>, Box<[u8]>) {
        let mut lists: Vec<(u64, Packing)> = lists.into_iter().collect();
        lists.sort_unstable_by_key(|(t, _)| *t);
        let mut bytes = Vec::with_capacity(lists.iter().map(|(_, p)| p.bytes.len()).sum());
        let mut table = Vec::with_capacity(lists.len());
        for (token, list) in lists {
            bytes.extend_from_slice(&list.bytes);
            // An index holds at most MAX_TOTAL of source, which packs into far less than 4 GB.
            table.push((token, u32::try_from(bytes.len()).unwrap_or(u32::MAX), list.count));
        }
        (table.into_boxed_slice(), bytes.into_boxed_slice())
    }

    /// The token's packed list and how many pairs it holds.
    fn packed(&self, token: u64) -> Option<(&[u8], u32)> {
        let at = self.table.binary_search_by_key(&token, |(t, _, _)| *t).ok()?;
        let start = if at == 0 { 0 } else { self.table[at - 1].1 as usize };
        let (_, end, count) = self.table[at];
        Some((self.bytes.get(start..end as usize)?, count))
    }

    /// How many chunks have the token, a measure of how common it is. Files taken out of the
    /// packed lists still count there until the folder is built again.
    fn count(&self, token: u64) -> usize {
        self.packed(token).map_or(0, |(_, count)| count as usize) + self.plain.get(&token).map_or(0, Vec::len)
    }
}

/// Where each name is defined: (file, its symbol). Like [`Postings`], the folder's are a table
/// sorted by the name's hash, made once; names put in afterwards are kept by name beside it.
#[derive(Default)]
struct Names {
    /// (case-sensitive hash of the name, file, symbol), sorted.
    table: Box<[(u64, u32, u32)]>,
    plain: HashMap<String, Vec<(u32, u32)>>,
}

/// FNV-1a over the name as it is written: names are told apart by case.
fn name_hash(name: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
    }
    h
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
    names: Names,
    /// token → (file, chunk).
    postings: Postings,
    chunks: usize,
    /// Files of the folder left out for the limits on how much one index holds.
    left_out: usize,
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
    /// Files left out because the folder holds more than one index takes: the index is partial.
    pub left_out: usize,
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
        let (found, left_out) = chosen(root);
        let paths: Vec<String> = found.into_iter().map(|(path, _)| path).collect();
        Index::build_from(root, &paths, left_out)
    }

    /// Indexes these files of a folder (as [`chosen`] lists them), `left_out` others being left out.
    pub(crate) fn build_from(root: &Path, paths: &[String], left_out: usize) -> Index {
        // Not every core: each parsing thread leaves its working memory behind in the process
        // (measured on 12 MB of source: 53 MB with one thread, 61 with four, 77 with 24), and
        // past a few threads the build gains little.
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(BUILD_THREADS).min(paths.len().max(1));
        let folder: Arc<Path> = Arc::from(root);
        let mut index = Index { folder: Some(folder.clone()), left_out, ..Index::default() };
        // Each file's place is given out in the order the folder was walked, so the index comes
        // out the same however the threads take their turns.
        for path in paths {
            index.by_path.insert(path.clone(), index.files.len() as u32);
            index.files.push(None);
        }
        // Files are parsed on all cores and put in as they come, a few waiting at most. Parsed
        // files held until all were done cost several times the finished index while it was
        // built, and that memory did not go back to the system afterwards. They go in in the
        // order of their places, as the packed lists keep them; the few that come early wait.
        let next = std::sync::atomic::AtomicUsize::new(0);
        let (send, receive) = std::sync::mpsc::sync_channel::<(usize, Option<Parsed>)>(threads * 2);
        let mut lists: HashMap<u64, Packing> = HashMap::new();
        let mut names: Vec<(u64, u32, u32)> = vec![];
        std::thread::scope(|scope| {
            for _ in 0..threads {
                let (send, next) = (send.clone(), &next);
                scope.spawn(move || {
                    let mut parsers = symbols::Parsers::default();
                    loop {
                        let at = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some(rel) = paths.get(at) else { break };
                        // Not text (or not UTF-8): nothing to complete from.
                        let parsed = std::fs::read_to_string(root.join(rel)).ok().map(|text| {
                            let mut parsed = parse(&mut parsers, rel.clone(), text);
                            // The text is let go as soon as it is parsed: the folder has it.
                            parsed.0.held = None;
                            parsed
                        });
                        if send.send((at, parsed)).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(send);
            let (mut due, mut early) = (0, std::collections::BTreeMap::new());
            for (at, parsed) in receive {
                early.insert(at, parsed);
                while let Some(parsed) = early.remove(&due) {
                    if let Some(Parsed(mut file, groups)) = parsed {
                        let id = due as u32;
                        names.extend(file.symbols.iter().enumerate().map(|(i, s)| (name_hash(&s.name), id, i as u32)));
                        for (t, chunks) in &groups {
                            lists.entry(*t).or_default().push(id, chunks);
                        }
                        index.chunks += file.sizes.len();
                        file.folder = Some(folder.clone());
                        file.base = true;
                        index.files[id as usize] = Some(file);
                    }
                    due += 1;
                }
            }
        });
        (index.postings.table, index.postings.bytes) = Postings::pack(lists);
        names.sort_unstable();
        index.names.table = names.into_boxed_slice();
        // A file that could not be read gives its place back.
        let unread: Vec<String> = index.by_path.iter().filter(|(_, id)| index.files[**id as usize].is_none()).map(|(path, _)| path.clone()).collect();
        for path in unread {
            if let Some(id) = index.by_path.remove(&path) {
                index.vacant.push(id);
            }
        }
        index.vacant.sort_unstable_by(|a, b| b.cmp(a));
        index
    }

    fn insert(&mut self, Parsed(mut file, groups): Parsed) {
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
            self.names.plain.entry(s.name.clone()).or_default().push((id, i as u32));
        }
        for (t, chunks) in &groups {
            self.postings.plain.entry(*t).or_default().extend(chunks.iter().map(|c| (id, *c)));
        }
        self.chunks += file.sizes.len();
        file.tokens = groups.into_iter().map(|(t, _)| t).collect();
        self.files[id as usize] = Some(file);
    }

    fn take_out(&mut self, id: u32) {
        self.links.take();
        self.sources.take();
        let Some(file) = self.files[id as usize].take() else { return };
        for s in &file.symbols {
            if let Some(list) = self.names.plain.get_mut(&s.name) {
                list.retain(|(f, _)| *f != id);
                if list.is_empty() {
                    self.names.plain.remove(&s.name);
                }
            }
        }
        // A file in the packed lists is no longer counted there once its place is empty, or holds
        // a file put in since (which is not `base`).
        for t in file.tokens.iter() {
            if let Some(list) = self.postings.plain.get_mut(t) {
                list.retain(|(f, _)| *f != id);
                if list.is_empty() {
                    self.postings.plain.remove(t);
                }
            }
        }
        self.chunks -= file.sizes.len();
    }

    /// Every chunk of the files indexed now that has `token`.
    fn posted(&self, token: u64, mut f: impl FnMut(u32, u32)) {
        if let Some((bytes, _)) = self.postings.packed(token) {
            unpack(bytes, |file, chunk| {
                if self.files[file as usize].as_ref().is_some_and(|x| x.base) {
                    f(file, chunk);
                }
            });
        }
        for (file, chunk) in self.postings.plain.get(&token).into_iter().flatten() {
            f(*file, *chunk);
        }
    }

    /// A file changed (in the editor or on disk): only that file is read again.
    pub fn update(&mut self, path: &str, text: &str) {
        let path = norm_path(path);
        if let Some(&id) = self.by_path.get(&path) {
            self.take_out(id);
        }
        if indexable(&path) && text.len() as u64 <= MAX_FILE {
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
        Stats { files: files.len(), symbols: files.iter().map(|f| f.symbols.len()).sum(), chunks: self.chunks, bytes: files.iter().map(|f| f.len as usize).sum(), left_out: self.left_out }
    }

    /// About how many bytes each part of the index takes, for measuring where its memory goes
    /// (the tables' own slack and the allocator's are not counted).
    pub fn footprint(&self) -> Vec<(&'static str, usize)> {
        let files: Vec<&File> = self.files.iter().flatten().collect();
        let symbol = |s: &Symbol| std::mem::size_of::<Symbol>() + s.name.capacity() + s.signature.capacity() + s.parent.as_ref().map_or(0, String::capacity);
        vec![
            ("packed lists", self.postings.bytes.len() + self.postings.table.len() * 16),
            ("plain lists", self.postings.plain.values().map(|l| l.capacity() * 8 + 32).sum()),
            ("symbols", files.iter().map(|f| f.symbols.iter().map(symbol).sum::<usize>()).sum()),
            ("names", self.names.table.len() * 16 + self.names.plain.iter().map(|(k, v)| k.capacity() + v.capacity() * 8 + 48).sum::<usize>()),
            ("files", files.iter().map(|f| std::mem::size_of::<File>() + f.path.capacity() + f.sizes.capacity() * 2 + f.tokens.len() * 8 + f.held.as_ref().map_or(0, String::capacity)).sum::<usize>() + self.by_path.keys().map(|k| k.capacity() + 40).sum::<usize>()),
        ]
    }

    /// Where a name is defined, as (file, symbol): the folder's in file order, then those put in since.
    pub(crate) fn named(&self, name: &str) -> Vec<(u32, u32)> {
        let h = name_hash(name);
        let table = &self.names.table;
        let from = table.partition_point(|(k, _, _)| *k < h);
        let mut out: Vec<(u32, u32)> = table[from..]
            .iter()
            .take_while(|(k, _, _)| *k == h)
            .filter(|(_, f, s)| self.files[*f as usize].as_ref().is_some_and(|file| file.base && file.symbols.get(*s as usize).is_some_and(|x| x.name == name)))
            .map(|(_, f, s)| (*f, *s))
            .collect();
        out.extend(self.names.plain.get(name).into_iter().flatten().copied());
        out
    }

    /// Where a name is defined, most specific first.
    pub fn definitions(&self, name: &str) -> Vec<(&str, &Symbol)> {
        self.named(name).into_iter().filter_map(|(f, s)| self.files[f as usize].as_ref().map(|file| (file.path.as_str(), &file.symbols[s as usize]))).collect()
    }

    /// How telling a token is: one found in few places says more than one found everywhere.
    fn weight(&self, token: u64) -> f32 {
        let df = self.postings.count(token) as f32;
        (1.0 + self.chunks as f32 / (1.0 + df)).ln()
    }

    /// The pieces of the project most like `text`, best first, leaving out `skip` (the place the
    /// text itself came from).
    pub fn similar(&self, text: &str, skip: Option<(&str, usize)>, limit: usize) -> Vec<Snippet> {
        let query = tokens(text);
        let skip = skip.and_then(|(path, line)| self.by_path.get(&norm_path(path)).map(|id| (*id, line)));
        let mut scores: HashMap<(u32, u32), f32> = HashMap::new();
        for t in &query {
            let count = self.postings.count(*t);
            // A token in a quarter of the project (`let`, `self`, `return`) tells nothing and costs the most.
            if count == 0 || count * 4 > self.chunks.max(8) {
                continue;
            }
            let w = self.weight(*t);
            self.posted(*t, |f, c| *scores.entry((f, c)).or_default() += w);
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
                let defs = self.named(import.map_or(id, |m| m.name.as_str()));
                if defs.is_empty() {
                    continue;
                }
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

    #[test]
    fn packed_numbers_come_back_as_they_went_in() {
        let mut list = Packing::default();
        list.push(0, &[0, 1, 200]);
        list.push(130, &[5]);
        list.push(70_000, &[16_384, 3_000_000]);
        let mut back = vec![];
        unpack(&list.bytes, |f, c| back.push((f, c)));
        assert_eq!(back, [(0, 0), (0, 1), (0, 200), (130, 5), (70_000, 16_384), (70_000, 3_000_000)]);
        assert_eq!(list.count, 6);
    }

    /// A folder's index is built into packed tables, and what changes afterwards goes beside them:
    /// either way it answers as an index put together file by file does.
    #[test]
    fn a_built_index_answers_as_one_put_together_file_by_file() {
        let root = std::env::temp_dir().join(format!("pado-index-packed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        let mut files: Vec<(String, String)> = vec![("src/board.rs".into(), BOARD.into()), ("src/rules.rs".into(), RULES.into())];
        for n in 0..40 {
            files.push((format!("src/part{n:02}.rs"), format!("use crate::Board;\n\npub fn part{n}(board: &Board) -> usize {{\n    board.items.iter().filter(|i| is_ready(i, board)).count() + {n}\n}}\n{}", "// filler line\n".repeat(n * 3))));
        }
        for (path, text) in &files {
            std::fs::write(root.join(path), text).unwrap();
        }
        let mut built = Index::build(&root);
        let mut plain = Index::default();
        for (path, text) in &files {
            plain.update(path, text);
        }
        // How common a token is counts the files taken out of the packed lists until the next
        // build, so the order of similar code is compared only before anything changed.
        let same = |a: &Index, b: &Index, order: bool| {
            let refs = |i: &Index| i.references("is_ready", 100).into_iter().map(|r| format!("{}:{} {}", r.path, r.line, r.text)).collect::<Vec<_>>();
            assert_eq!(refs(a), refs(b));
            let defs = |i: &Index, n: &str| i.definitions(n).into_iter().map(|(p, s)| format!("{p}:{}", s.line)).collect::<Vec<_>>();
            for name in ["is_ready", "part7", "Board", "next_for"] {
                assert_eq!(defs(a, name), defs(b, name), "{name}");
            }
            let similar = |i: &Index| i.similar("board.items.iter().find(|i| i.status == Status::Done)", None, 5).into_iter().map(|s| (s.path, s.line)).collect::<Vec<_>>();
            if order {
                assert_eq!(similar(a), similar(b));
            } else {
                assert!(similar(a).iter().all(|(p, _)| a.by_path.contains_key(p) && p != "src/part03.rs"));
            }
            assert_eq!(a.stats(), b.stats());
        };
        assert!(built.files.iter().flatten().all(|f| f.base) && built.postings.plain.is_empty());
        same(&built, &plain, true);
        // A file changes, one goes, and a new one takes its place.
        let place = built.by_path["src/part03.rs"];
        for index in [&mut built, &mut plain] {
            index.update("src/board.rs", "pub fn is_ready(item: &Item) -> bool { item.done }\n");
            index.remove("src/part03.rs");
            index.update("src/fresh.rs", "pub fn part3(board: &Board) -> bool { is_ready(board.first()) }\n");
        }
        assert_eq!(built.by_path["src/fresh.rs"], place);
        assert!(!built.files[built.by_path["src/fresh.rs"] as usize].as_ref().unwrap().base);
        assert_eq!(built.definitions("part3").len(), 1);
        same(&built, &plain, false);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_folder_past_the_limits_keeps_its_smaller_files_and_says_so() {
        let stamp = |n: u64| (std::time::SystemTime::UNIX_EPOCH, n);
        let found: Vec<(String, Stamp)> = [("a", 50), ("b", 10), ("c", 30), ("d", 20)].iter().map(|(p, n)| (p.to_string(), stamp(*n))).collect();
        assert_eq!(limit(found.clone(), 200, 10).1, 0);
        let (kept, left) = limit(found.clone(), 60, 10);
        assert_eq!((kept.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), left), (vec!["b", "c", "d"], 1));
        let (kept, left) = limit(found, 1000, 2);
        assert_eq!((kept.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), left), (vec!["b", "d"], 2));
        // Someone else's code and what a tool wrote are not the project's.
        for path in ["web/node_modules/x/index.js", "vendor/lib.go", "third_party/a/b.c", "app.min.js", "api.pb.go"] {
            assert!(!indexable(path), "{path}");
        }
        for path in ["src/vendor.rs", "src/main.rs", "lib/third_party_notes.py"] {
            assert!(indexable(path), "{path}");
        }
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
