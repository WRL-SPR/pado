//! 해도, the chart: the index kept for an agent to find its way by, and the questions it asks of
//! it. A chart is the sea as someone already sounded it; an agent that has one doesn't grep its
//! way across the project, paying for every file it opens to find out it was the wrong one.
//!
//! - a route (항로) for a goal: which files to look at, and in what order, so what a file leans on
//!   is read before the file itself;
//! - where a name is defined and where it is used;
//! - what a file defines; what the project is made of.
//!
//! The app owns the shared chart; agent processes only forward MCP requests. Filesystem events
//! invalidate changed files. A periodic adaptive scan repairs lost events, without disk indexes.
use crate::symbols::Lang;
use crate::{CHUNK, File, Index, MAX_FILE, STRIDE, Stamp, hash, identifiers, indexable, norm_path};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;
use std::time::{Duration, Instant};
use std::sync::{Arc, Mutex};
use notify::Watcher;

/// A place a name is used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    pub path: String,
    /// From 0.
    pub line: u32,
    pub text: String,
}

/// The most rows one page of an answer can hold: each is at least a few characters and a page
/// holds about 7,600.
const PAGE_ROWS: usize = 1000;

/// Keep a tool answer small, without hiding the fact that more rows remain.
fn page(lines: impl IntoIterator<Item = String>, offset: usize) -> String {
    let mut lines = lines.into_iter().skip(offset).peekable();
    let mut out = String::new();
    let mut used = 0;
    let mut rows = 0;
    while let Some(line) = lines.peek() {
        let mut short: String = line.chars().take(1000).collect();
        if short.len() < line.len() {
            short.push('…');
        }
        let size = short.chars().count() + 1;
        if used + size > 7600 {
            break;
        }
        out.push_str(&short);
        out.push('\n');
        used += size;
        rows += 1;
        lines.next();
    }
    if lines.peek().is_some() {
        out.push_str(&format!("(더 있어요. 같은 요청에 offset: {}을 넣어 이어서 보세요.)", offset + rows));
    } else if out.is_empty() {
        out.push_str("이 offset 뒤에는 결과가 없어요.");
    }
    out.trim_end().to_string()
}

/// One file on a route.
#[derive(Clone, Debug, PartialEq)]
pub struct Stop {
    pub path: String,
    pub lines: usize,
    /// The words of the goal this file answers to.
    pub why: Vec<String>,
    /// Its declarations, the ones the goal names first.
    pub symbols: Vec<String>,
    /// The earlier stops it takes declarations from.
    pub takes: Vec<String>,
}

fn word_at(line: &str, at: usize, len: usize) -> bool {
    let b = line.as_bytes();
    let edge = |c: u8| !(c.is_ascii_alphanumeric() || c == b'_');
    (at == 0 || edge(b[at - 1])) && (at + len >= b.len() || edge(b[at + len]))
}

impl Index {
    /// Where `name` is used, apart from where it is defined, in path and line order, the first
    /// `limit` of them: whole words only, found through the same token lists similar code is
    /// found by, so no file is read that doesn't hold the word. Each file is read once, and none
    /// after the first `limit` are found.
    pub fn references(&self, name: &str, limit: usize) -> Vec<Reference> {
        let mut chunks: HashMap<u32, Vec<u32>> = HashMap::new();
        self.posted(hash(name), |f, c| chunks.entry(f).or_default().push(c));
        let mut files: Vec<(&File, Vec<u32>)> = chunks.into_iter().filter_map(|(f, c)| Some((self.files[f as usize].as_ref()?, c))).collect();
        files.sort_by(|a, b| a.0.path.cmp(&b.0.path));
        let mut out = vec![];
        for (file, chunks) in files {
            if out.len() >= limit {
                break;
            }
            let whole = file.text();
            let lines = crate::Lines::new(&whole);
            let mut look: Vec<usize> = chunks.iter().flat_map(|c| *c as usize * STRIDE..(*c as usize * STRIDE + CHUNK).min(lines.count())).collect();
            look.sort_unstable();
            look.dedup();
            let defined: HashSet<usize> = file.symbols.iter().filter(|s| s.name == name).map(|s| s.line as usize).collect();
            for line in look {
                let text = lines.slice(line, line + 1);
                if !defined.contains(&line) && text.match_indices(name).any(|(at, _)| word_at(text, at, name.len())) {
                    out.push(Reference { path: file.path.clone(), line: line as u32, text: text.trim().chars().take(160).collect() });
                    if out.len() >= limit {
                        break;
                    }
                }
            }
        }
        out
    }

    /// The route for a goal: the files it is about, ordered so that what a file leans on comes
    /// before it. Empty when the goal names nothing the project has.
    ///
    /// A file starts with a score for the goal's words it answers to: its own name, a declaration
    /// of that name, the word in its code. The scores then spread along the ties between files,
    /// mostly towards what a file takes from and a little towards what takes from it, so the type
    /// everything in the answer is built on makes the route even if the goal never names it.
    pub fn route(&self, goal: &str, limit: usize) -> Vec<Stop> {
        let n = self.files.len();
        let low = goal.to_lowercase();
        let mut terms: Vec<&str> = vec![];
        for id in identifiers(goal) {
            if !terms.contains(&id) {
                terms.push(id);
            }
        }
        let mut seed = vec![0f32; n];
        let mut why: Vec<Vec<String>> = vec![vec![]; n];
        let mut note = |id: usize, word: &str, score: f32, seed: &mut Vec<f32>| {
            seed[id] += score;
            if !why[id].iter().any(|w| w == word) {
                why[id].push(word.to_string());
            }
        };
        for (id, file) in self.all() {
            let base = file.path.rsplit('/').next().unwrap_or(&file.path).to_lowercase();
            let stem = base.rsplit_once('.').map_or(base.as_str(), |(s, _)| s);
            if base.len() >= 4 && low.contains(&base) {
                note(id as usize, &base, 6.0, &mut seed);
            } else if terms.iter().any(|t| t.eq_ignore_ascii_case(stem)) {
                note(id as usize, stem, 3.0, &mut seed);
            }
        }
        for term in &terms {
            // A declaration of that name. A name many files declare (`add`, `new`) says little
            // about which of them is meant.
            let mut declared: Vec<u32> = self.named(term).into_iter().map(|(f, _)| f).collect();
            declared.sort_unstable();
            declared.dedup();
            for f in &declared {
                note(*f as usize, term, 4.0 / (declared.len() as f32).sqrt(), &mut seed);
            }
            // The word in the code, only when few places have it: a word found everywhere
            // (`dict`, `max`) would put the whole project on the route.
            let mut holders: Vec<u32> = vec![];
            self.posted(hash(term), |f, _| holders.push(f));
            holders.sort_unstable();
            holders.dedup();
            if !holders.is_empty() && holders.len() <= 12 {
                let each = 1.5 / (holders.len() as f32).sqrt();
                for f in holders {
                    note(f as usize, term, each, &mut seed);
                }
            }
        }
        // Tests answer to the same words as the code they test; the code comes first.
        for (id, file) in self.all() {
            if crate::work::is_test(&file.path) {
                seed[id as usize] *= 0.4;
            }
        }
        let total: f32 = seed.iter().sum();
        if total <= 0.0 {
            return vec![];
        }
        seed.iter_mut().for_each(|s| *s /= total);

        // The ties between files: `takes[i]` are the files i takes declarations from.
        let mut takes: Vec<Vec<u32>> = vec![vec![]; n];
        let mut taken_by: Vec<Vec<u32>> = vec![vec![]; n];
        for (id, file) in self.all() {
            let mut to: Vec<u32> = self.taken(file).into_iter().map(|(g, _, _)| g).filter(|g| *g != id).collect();
            to.sort_unstable();
            to.dedup();
            for g in &to {
                taken_by[*g as usize].push(id);
            }
            takes[id as usize] = to;
        }
        let mut rank = seed.clone();
        for _ in 0..12 {
            let mut next: Vec<f32> = seed.iter().map(|s| s * 0.3).collect();
            for i in 0..n {
                if rank[i] == 0.0 {
                    continue;
                }
                let (down, up) = (&takes[i], &taken_by[i]);
                for g in down {
                    next[*g as usize] += 0.7 * 0.7 * rank[i] / down.len() as f32;
                }
                for g in up {
                    next[*g as usize] += 0.7 * 0.3 * rank[i] / up.len() as f32;
                }
            }
            rank = next;
        }
        let mut order: Vec<usize> = (0..n).filter(|i| rank[*i] > 0.0 && self.files[*i].is_some()).collect();
        order.sort_by(|a, b| rank[*b].total_cmp(&rank[*a]).then(a.cmp(b)));
        // A route is the few places that matter; what trails far behind the first is left off.
        let top = order.first().map_or(0.0, |i| rank[*i]);
        order.retain(|i| rank[*i] >= top * 0.12);
        order.truncate(limit);

        // What a file leans on first. Among files free to go next, the one the goal is most about.
        let chosen: HashSet<usize> = order.iter().copied().collect();
        let mut placed: Vec<usize> = vec![];
        let mut left = order.clone();
        while !left.is_empty() {
            let free = left.iter().position(|i| takes[*i].iter().all(|g| !chosen.contains(&(*g as usize)) || placed.contains(&(*g as usize))));
            // Files that lean on each other in a ring: the most relevant breaks it.
            placed.push(left.remove(free.unwrap_or(0)));
        }
        placed
            .into_iter()
            .filter_map(|i| {
                let file = self.files[i].as_ref()?;
                let named = |s: &&crate::Symbol| terms.contains(&s.name.as_str());
                let brief = |s: &crate::Symbol| if s.signature.chars().count() > 120 { format!("{}…", s.signature.chars().take(119).collect::<String>()) } else { s.signature.clone() };
                let mut symbols: Vec<String> = file.symbols.iter().filter(named).map(brief).collect();
                symbols.extend(file.symbols.iter().filter(|s| !named(s) && s.parent.is_none()).map(brief));
                symbols.truncate(6);
                let leans = takes[i].iter().filter(|g| chosen.contains(&(**g as usize))).filter_map(|g| self.files[*g as usize].as_ref().map(|f| f.path.clone())).collect();
                Some(Stop { path: file.path.clone(), lines: file.line_count(), why: why[i].clone(), symbols, takes: leans })
            })
            .collect()
    }
}

/// A goal's route in words an agent reads; None when the goal names nothing the project has.
pub fn route_text(index: &Index, goal: &str, limit: usize) -> Option<String> {
    let route = index.route(goal, limit);
    if route.is_empty() {
        return None;
    }
    let mut out = vec![format!("항로: {}곳. 이 순서로 보세요. 앞의 파일이 뒤의 파일의 바탕이에요.", route.len())];
    for (n, stop) in route.iter().enumerate() {
        let leans = if stop.takes.is_empty() { String::new() } else { format!(" ← {}", stop.takes.join(", ")) };
        let why = if stop.why.is_empty() { "이 항로의 다른 파일이 기대는 곳".to_string() } else { format!("맞은 말: {}", stop.why.join(", ")) };
        out.push(format!("{}. {} ({}줄){leans} · {why}", n + 1, stop.path, stop.lines));
        out.extend(stop.symbols.iter().map(|sig| format!("   - {sig}")));
    }
    Some(out.join("\n"))
}

/// How often the whole folder is looked at again while the watcher is alive: only to repair
/// events it lost, and in the background, so no question waits for it.
const REPAIR: Duration = Duration::from_secs(600);

/// The chart of one folder, kept current by looking at the folder again before it is asked.
pub struct Chart {
    root: PathBuf,
    index: Index,
    /// Each indexed file's time and size when it was last read, in path order (so the files
    /// under a folder are found together).
    stamps: BTreeMap<String, Stamp>,
    pending: Arc<Mutex<Pending>>,
    _watcher: Option<notify::RecommendedWatcher>,
    scanned: Instant,
    /// A look over the whole folder going on in the background, to come back to the next question.
    walking: Option<std::sync::mpsc::Receiver<(Vec<(String, Stamp)>, usize)>>,
    graph: Option<crate::calls::Graph>,
}

#[derive(Default)]
struct Pending {
    paths: HashSet<PathBuf>,
    /// Paths that appeared (made, or renamed to): a folder among them is looked into. Any other
    /// event on a folder only says something in it changed, and that has its own event.
    fresh: HashSet<PathBuf>,
    rescan: bool,
}

impl Chart {
    pub fn open(root: &Path) -> Chart {
        let pending = Arc::new(Mutex::new(Pending::default()));
        let changes = pending.clone();
        let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let Ok(mut pending) = changes.lock() else { return };
            match event {
                Ok(e) if !matches!(e.kind, notify::EventKind::Access(_)) => {
                    pending.rescan |= e.need_rescan();
                    let fresh = matches!(e.kind, notify::EventKind::Create(_) | notify::EventKind::Modify(notify::event::ModifyKind::Name(_)));
                    for path in e.paths {
                        if pending.paths.len() >= 4096 { pending.rescan = true; break; }
                        if fresh { pending.fresh.insert(path.clone()); }
                        pending.paths.insert(path);
                    }
                }
                Err(_) => pending.rescan = true,
                _ => {}
            }
        }).ok().and_then(|mut watcher| watcher.watch(root, notify::RecursiveMode::Recursive).ok().map(|_| watcher));
        // One walk gives both what is indexed and the stamps it is checked against.
        let (found, left_out) = crate::chosen(root);
        let paths: Vec<String> = found.iter().map(|(path, _)| path.clone()).collect();
        let index = Index::build_from(root, &paths, left_out);
        Chart { root: root.to_path_buf(), index, stamps: found.into_iter().collect(), pending, _watcher: watcher, scanned: Instant::now(), walking: None, graph: None }
    }

    /// Watch events are taken in on every question, each for the files it names. The whole folder
    /// is looked at again only to repair what the watcher missed: with a watcher, every
    /// [`REPAIR`] in the background; without one, CBM's adaptive interval (5 seconds + 1 per 500
    /// files, at most one minute) before the question.
    pub fn sync(&mut self) {
        let pending = self.pending.lock().map(|mut p| std::mem::take(&mut *p)).unwrap_or(Pending { rescan: true, ..Default::default() });
        if let Some(walked) = self.walking.as_ref().and_then(|w| w.try_recv().ok()) {
            self.walking = None;
            self.apply(walked, true);
        }
        let ignores = pending.paths.iter().any(|p| p.file_name().is_some_and(|n| n == ".gitignore" || n == ".ignore" || n == "exclude"));
        let adaptive = Duration::from_secs((5 + self.stamps.len() as u64 / 500).min(60));
        if pending.rescan || ignores || (self._watcher.is_none() && self.scanned.elapsed() >= adaptive) {
            self.refresh();
            return;
        }
        if self._watcher.is_some() && self.walking.is_none() && self.scanned.elapsed() >= REPAIR {
            let (send, receive) = std::sync::mpsc::channel();
            let root = self.root.clone();
            self.scanned = Instant::now();
            self.walking = Some(receive);
            std::thread::spawn(move || {
                let _ = send.send(crate::chosen(&root));
            });
        }
        for path in pending.paths {
            if path.is_dir() {
                if pending.fresh.contains(&path) {
                    self.look_under(&path);
                }
                continue;
            }
            let Ok(relative) = path.strip_prefix(&self.root) else { continue };
            let Some(relative) = relative.to_str() else { continue };
            let relative = norm_path(relative);
            // A folder that went: what was indexed under it goes too.
            if !path.exists() && !self.stamps.contains_key(&relative) {
                let under: Vec<String> = self.stamps.range(format!("{relative}/")..).take_while(|(p, _)| p.starts_with(&format!("{relative}/"))).map(|(p, _)| p.clone()).collect();
                for gone in under {
                    self.index.remove(&gone);
                    self.stamps.remove(&gone);
                    self.graph = None;
                }
                continue;
            }
            if !indexable(&relative) { continue; }
            // Walk only the ancestors of a new path, preserving gitignore and symlink rules.
            let target = path.clone();
            let visible = path.canonicalize().is_ok_and(|p| p.starts_with(self.root.canonicalize().unwrap_or_else(|_| self.root.clone()))) && (self.stamps.contains_key(&relative) || ignore::WalkBuilder::new(&self.root)
                .filter_entry(move |e| target.starts_with(e.path()))
                .build().flatten().any(|e| e.path() == path && e.file_type().is_some_and(|t| t.is_file())));
            let metadata = std::fs::symlink_metadata(&path).ok().filter(|m| m.is_file() && !m.file_type().is_symlink() && m.len() <= MAX_FILE);
            if visible && let Some(meta) = metadata {
                if let Ok(text) = std::fs::read_to_string(&path) {
                    self.index.update(&relative, &text);
                    self.stamps.insert(relative, (meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len()));
                } else {
                    // Do not acknowledge an unreadable change; the repair scan must retry it.
                    self.stamps.remove(&relative);
                    self.index.remove(&relative);
                }
            } else {
                self.index.remove(&relative);
                self.stamps.remove(&relative);
            }
            self.graph = None;
        }
    }

    /// A folder appeared (made, or moved in with what it holds): its files are read, through the
    /// same rules as the whole folder's walk, and nothing outside it is looked at.
    fn look_under(&mut self, dir: &Path) {
        let Ok(relative) = dir.strip_prefix(&self.root) else { return };
        let prefix = format!("{}/", norm_path(&relative.to_string_lossy()));
        let target = dir.to_path_buf();
        let mut found = HashSet::new();
        for entry in ignore::WalkBuilder::new(&self.root).filter_entry(move |e| target.starts_with(e.path()) || e.path().starts_with(&target)).build().flatten() {
            let Some(rel) = entry.path().strip_prefix(&self.root).ok().and_then(|p| p.to_str()).map(norm_path) else { continue };
            let Ok(meta) = entry.metadata() else { continue };
            if !rel.starts_with(&prefix) || !entry.file_type().is_some_and(|t| t.is_file()) || !indexable(&rel) || meta.len() > MAX_FILE {
                continue;
            }
            let stamp = (meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len());
            if self.stamps.get(&rel) != Some(&stamp) {
                match std::fs::read_to_string(entry.path()) {
                    Ok(text) => {
                        self.index.update(&rel, &text);
                        self.stamps.insert(rel.clone(), stamp);
                    }
                    Err(_) => {
                        self.index.remove(&rel);
                        self.stamps.remove(&rel);
                    }
                }
                self.graph = None;
            }
            found.insert(rel);
        }
        let gone: Vec<String> = self.stamps.range(prefix.clone()..).take_while(|(p, _)| p.starts_with(&prefix)).filter(|(p, _)| !found.contains(*p)).map(|(p, _)| p.clone()).collect();
        for path in gone {
            self.index.remove(&path);
            self.stamps.remove(&path);
            self.graph = None;
        }
    }

    /// Rereads what changed on disk since the last look; returns how many files that was.
    pub fn refresh(&mut self) -> usize {
        let walked = crate::chosen(&self.root);
        self.walking = None;
        self.scanned = Instant::now();
        self.apply(walked, false)
    }

    /// Brings the index to a walk of the folder: files whose stamp differs are read again, files
    /// the walk no longer has are taken out. `late`: the walk ran in the background while events
    /// were taken in, so a file it missed is taken out only if it is really gone.
    fn apply(&mut self, (now, left_out): (Vec<(String, Stamp)>, usize), late: bool) -> usize {
        let mut changed = 0;
        let mut failed = HashSet::new();
        let mut seen: HashSet<&str> = HashSet::new();
        for (path, stamp) in &now {
            seen.insert(path);
            if self.stamps.get(path) != Some(stamp) {
                match std::fs::read_to_string(self.root.join(path)) {
                    Ok(text) => self.index.update(path, &text),
                    Err(_) => { self.index.remove(path); failed.insert(path.clone()); }
                }
                changed += 1;
            }
        }
        let gone: Vec<String> = self.stamps.keys().filter(|p| !seen.contains(p.as_str()) && !(late && self.root.join(p).is_file())).cloned().collect();
        for path in &gone {
            self.index.remove(path);
            changed += 1;
        }
        let kept: Vec<(String, Stamp)> = if late { self.stamps.iter().filter(|(p, _)| !seen.contains(p.as_str()) && !gone.contains(p)).map(|(p, s)| (p.clone(), *s)).collect() } else { vec![] };
        self.stamps = now.into_iter().filter(|(p,_)| !failed.contains(p)).chain(kept).collect();
        self.index.left_out = left_out;
        if changed > 0 { self.graph = None; }
        changed
    }

    pub fn index(&self) -> &Index {
        &self.index
    }

    /// Takes a file's text as the editor has it, saved or not. The index keeps it only while it
    /// differs from what the folder holds: giving the folder's own text gives it back.
    pub fn hold(&mut self, path: &str, text: &str) {
        self.index.update(path, text);
        self.graph = None;
    }

    /// Remembers an edit the user just made in the editor (the index keeps the last few).
    pub fn note_edit(&mut self, edit: crate::Edit) {
        self.index.note_edit(edit);
    }

    pub fn visual(&mut self, goal: &str, path: &str, mode: &str, direction: &str, depth: usize) -> Result<serde_json::Value,String> {
        self.sync();
        if mode == "calls" {
            let graph = self.graph.get_or_insert_with(|| crate::calls::Graph::build(&self.index));
            return Ok(graph.view(&self.index,goal,path,direction,depth.min(3)));
        }
        let stats = self.index.stats();
        let mut files = self.index.map();
        files.sort_by(|a,b| b.users.cmp(&a.users).then(a.path.cmp(&b.path)));
        let total = files.len();
        files.truncate(120);
        let files: Vec<_> = files.iter().map(|f| serde_json::json!({"path":f.path,"lines":f.lines,"names":f.names.iter().take(6).collect::<Vec<_>>(),"takes":f.takes.iter().take(12).collect::<Vec<_>>(),"users":f.users})).collect();
        let route: Vec<_> = self.index.route(goal,8).iter().map(|s| serde_json::json!({"path":s.path,"takes":s.takes,"why":s.why})).collect();
        Ok(serde_json::json!({"files":files,"route":route,"total":total,"symbols":stats.symbols,"bytes":stats.bytes,"left_out":stats.left_out}))
    }

    fn file(&self, path: &str) -> Option<&File> {
        let want = norm_path(path.trim()).to_lowercase();
        self.index.all().map(|(_, f)| f).find(|f| f.path.to_lowercase() == want)
    }

    /// What an answer adds when the folder was more than one index holds: that it may miss things.
    fn partial(&self) -> String {
        match self.index.left_out {
            0 => String::new(),
            n => format!("\n(이 폴더는 해도 한 장에 다 담기에 커서 큰 파일 {n}개는 빼고 그렸어요. 여기서 못 찾으면 직접 검색해 보세요.)"),
        }
    }

    /// Answers one tool call in words an agent reads.
    pub fn call(&mut self, name: &str, args: &serde_json::Value) -> Result<String, String> {
        self.sync();
        let s = |k: &str| args.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        let offset = match args.get("offset") {
            None => 0,
            Some(v) => v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or("offset은 0 이상의 정수여야 해요")?,
        };
        match name {
            "chart_route" => {
                let goal = s("goal");
                if goal.is_empty() {
                    return Err("goal이 비어 있어요".into());
                }
                Ok(route_text(&self.index, &goal, 8).unwrap_or_else(|| "목표에서 이 프로젝트의 파일이나 선언 이름을 찾지 못했어요. 파일 이름이나 함수·타입 이름을 넣어 다시 물어 주세요.".into()) + &self.partial())
            }
            "chart_find" => {
                let what = s("name");
                if what.is_empty() {
                    return Err("name이 비어 있어요".into());
                }
                let defs = self.index.definitions(&what);
                // Only as many uses as this page can show, and one more to know there are more:
                // a name used everywhere is not gathered whole for one page of it.
                let want = offset.saturating_add(PAGE_ROWS + 1);
                let refs = self.index.references(&what, want);
                if defs.is_empty() && refs.is_empty() {
                    return Ok(format!("'{what}'을(를) 정의하거나 쓰는 곳을 찾지 못했어요. 대소문자까지 같은 이름이어야 해요.{}", self.partial()));
                }
                let mut out = vec![];
                if !defs.is_empty() {
                    out.push(format!("정의 {}곳:", defs.len()));
                    out.extend(defs.iter().map(|(path, sym)| format!("- {path}:{} {}{}", sym.line + 1, sym.signature, sym.parent.as_ref().map(|p| format!(" // in {p}")).unwrap_or_default())));
                }
                if !refs.is_empty() {
                    let many = if refs.len() >= want { format!("{}곳 넘게", want - 1) } else { format!("{}곳", refs.len()) };
                    out.push(format!("쓰는 곳 {many} (이름이 같은 곳, 의미상 참조와 다를 수 있어요):"));
                    out.extend(refs.iter().map(|r| format!("- {}:{} {}", r.path, r.line + 1, r.text)));
                }
                Ok(format!("{}{}", page(out, offset), self.partial()))
            }
            "chart_outline" => {
                let path = s("path");
                let Some(file) = self.file(&path) else { return Err(format!("해도에 없는 파일이에요: {path}")) };
                if Lang::of(&file.path).is_none() {
                    return Ok(format!("{} ({}줄): 이 언어의 선언은 읽지 못해요. 파일을 직접 열어 보세요.", file.path, file.line_count()));
                }
                let mut out = vec![format!("{} ({}줄)", file.path, file.line_count())];
                out.extend(file.symbols.iter().filter(|x| x.parent.as_deref() != Some("tests")).map(|x| format!("{}{}: {}", if x.parent.is_some() { "  " } else { "" }, x.line + 1, x.signature)));
                Ok(page(out, offset))
            }
            "chart_map" => {
                let under = norm_path(&s("under")).trim_end_matches('/').to_lowercase();
                let mut files: Vec<_> = self.index.map().into_iter().filter(|f| under.is_empty() || f.path.to_lowercase().starts_with(&format!("{under}/")) || f.path.to_lowercase() == under).collect();
                if files.is_empty() {
                    return Ok("해도에 그런 곳이 없어요.".into());
                }
                // Short of room, what the others lean on stays in.
                let total = files.len();
                files.sort_by(|a, b| b.users.cmp(&a.users).then(a.path.cmp(&b.path)));
                let mut left = 8000usize;
                let mut kept = vec![];
                for f in files {
                    let names: Vec<&str> = f.names.iter().take(8).map(String::as_str).collect();
                    let more = if f.names.len() > 8 { format!(" 외 {}개", f.names.len() - 8) } else { String::new() };
                    let leans = if f.takes.is_empty() { String::new() } else { format!(" ← {}", f.takes.iter().take(4).cloned().collect::<Vec<_>>().join(", ")) };
                    let line = format!("- {} ({}줄): {}{more}{leans}", f.path, f.lines, names.join(", "));
                    if line.len() <= left {
                        left -= line.len();
                        kept.push((f.path, line));
                    }
                }
                kept.sort();
                let mut out: Vec<String> = kept.iter().map(|(_, l)| l.clone()).collect();
                if kept.len() < total {
                    out.push(format!("(파일 {}개는 자리가 모자라 뺐어요. under로 폴더를 좁혀 물어 보세요.)", total - kept.len()));
                }
                Ok(out.join("\n") + &self.partial())
            }
            "chart_calls" | "chart_trace" => {
                let graph = self.graph.get_or_insert_with(|| crate::calls::Graph::build(&self.index));
                if name == "chart_calls" {
                    let what = s("name");
                    if what.is_empty() { return Err("name이 비어 있어요".into()); }
                    let direction = s("direction");
                    if !matches!(direction.as_str(), "" | "incoming" | "outgoing") { return Err("direction은 incoming 또는 outgoing이에요".into()); }
                    let calls = graph.calls(&what, direction != "outgoing");
                    let mut out = vec![format!("구문 기반 호출 후보 {}곳. 타입 해석으로 확인한 참조가 아니에요. 해석하지 못한 호출 {}곳.", calls.len(), graph.unresolved)];
                    out.extend(calls.iter().map(|e| format!("- {}:{} {} → {} [{}]", e.path,e.line+1,e.from,e.to,e.strategy)));
                    Ok(page(out,offset))
                } else {
                    let (from,to) = (s("from"),s("to"));
                    if from.is_empty() || to.is_empty() { return Err("from과 to를 적어 주세요".into()); }
                    if graph.matching(&from).len() != 1 || graph.matching(&to).len() != 1 {
                        return Err("호출 그래프에서 이름이 없거나 여러 곳이에요. chart_calls로 확인한 path::name을 사용해 주세요".into());
                    }
                    let (path,limited) = graph.trace(&from,&to,12);
                    let Some(path) = path else { return Ok(format!("기록된 호출 후보에서 경로를 찾지 못했어요.{} 동적 호출이나 해석하지 못한 호출이 없다는 뜻은 아니에요.",if limited { " 탐색 한도에 닿았어요." } else { "" })); };
                    let mut out = vec!["구문 기반 최단 호출 후보 경로 (실제 실행이나 타입 해석으로 검증한 경로가 아니에요):".to_string()];
                    out.extend(path.iter().map(|e| format!("- {}:{} {} → {} [{}]",e.path,e.line+1,e.from,e.to,e.strategy)));
                    Ok(page(out,offset))
                }
            }
            _ => Err(format!("모르는 도구: {name}")),
        }
    }
}

fn tools() -> serde_json::Value {
    serde_json::json!([
        { "name": "chart_route", "description": "Before reading or searching the project for a task, ask for its route: the files the task is about, in the order to read them (what a file builds on comes first), with their declarations. Name the files, functions or types the task mentions in `goal`. Cheaper than grep and it already knows which file defines what.",
          "inputSchema": { "type": "object", "properties": { "goal": { "type": "string", "description": "the task in a sentence, with the names it mentions" } }, "required": ["goal"] } },
        { "name": "chart_find", "description": "Where a function, type or constant is defined (with its signature), and textual uses of that exact name (not semantic reference resolution). Answers are bounded; repeat with the returned offset to continue. Results may change if files change between pages.",
          "inputSchema": { "type": "object", "properties": { "name": { "type": "string" }, "offset": { "type": "integer", "minimum": 0, "description": "row offset returned by the previous answer; omit for the first page" } }, "required": ["name"] } },
        { "name": "chart_outline", "description": "What one file declares, with line numbers, without reading the file. Answers are bounded; repeat with the returned offset to continue. Long signatures are shortened; read the source for their full text.",
          "inputSchema": { "type": "object", "properties": { "path": { "type": "string", "description": "relative to the project folder" }, "offset": { "type": "integer", "minimum": 0, "description": "row offset returned by the previous answer; omit for the first page" } }, "required": ["path"] } },
        { "name": "chart_map", "description": "The project's files with what each declares and which files it builds on. Give `under` to look at one folder.",
          "inputSchema": { "type": "object", "properties": { "under": { "type": "string", "description": "a folder, relative to the project folder" } } } },
        { "name": "chart_calls", "description": "Syntactic call candidates, resolved by imports, same file or unique name. Not type-checked: unknown receivers and ambiguous targets are omitted. Use path::name (path::Type.method for methods) to disambiguate. Repeat with returned offset for more.",
          "inputSchema": { "type": "object", "properties": { "name": { "type": "string" }, "direction": { "type": "string", "enum": ["incoming","outgoing"] }, "offset": { "type": "integer", "minimum": 0 } }, "required": ["name"] } },
        { "name": "chart_trace", "description": "Shortest directed path through syntactic call candidates. Not proof of runtime reachability. Bounded to 12 hops and 10000 visited nodes; use path::name if a name is ambiguous.",
          "inputSchema": { "type": "object", "properties": { "from": { "type": "string" }, "to": { "type": "string" }, "offset": { "type": "integer", "minimum": 0 } }, "required": ["from","to"] } },
    ])
}

/// `pado --mcp-chart`: the chart of the folder in PADO_CHART_ROOT as an MCP server over stdio.
/// The folder is read when the first question comes, so a session that never asks pays nothing.
pub fn server_main() -> i32 {
    let root = std::env::var("PADO_CHART_ROOT").unwrap_or_default();
    let address = std::env::var("PADO_CHART_ADDRESS").unwrap_or_default();
    let key = std::env::var("PADO_CHART_KEY").unwrap_or_default();
    if address.is_empty() && (root.is_empty() || !Path::new(&root).is_dir()) {
        eprintln!("pado chart: PADO_CHART_ROOT is not a folder");
        return 2;
    }
    let mut chart: Option<Chart> = None;
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(msg) = serde_json::from_str::<serde_json::Value>(&line) else { continue };
        let Some(id) = msg.get("id").cloned() else { continue };
        let result = match msg["method"].as_str().unwrap_or("") {
            "initialize" => serde_json::json!({
                "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "pado-chart", "version": env!("CARGO_PKG_VERSION") },
            }),
            "tools/list" => serde_json::json!({ "tools": tools() }),
            "tools/call" => {
                let name = msg["params"]["name"].as_str().unwrap_or("");
                let args = &msg["params"]["arguments"];
                let answer = if address.is_empty() {
                    chart.get_or_insert_with(|| Chart::open(Path::new(&root))).call(name,args)
                } else {
                    crate::service::forward(&address,&key,name,args)
                };
                let (text, error) = match answer {
                    Ok(t) => (t, false),
                    Err(e) => (e, true),
                };
                serde_json::json!({ "content": [{ "type": "text", "text": text }], "isError": error })
            }
            "ping" => serde_json::json!({}),
            _ => {
                let _ = writeln!(out, "{}", serde_json::json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "method not found" } }));
                let _ = out.flush();
                continue;
            }
        };
        let _ = writeln!(out, "{}", serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": result }));
        let _ = out.flush();
    }
    0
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

    const CALC: &str = "def add(a, b):\n    return a + b\n\n\ndef div(a, b):\n    if b == 0:\n        raise ValueError(\"zero\")\n    return a / b\n";
    const APP: &str = "from calc import add, div\n\n\ndef total(items):\n    result = 0\n    for item in items:\n        result = add(result, item)\n    return result\n\n\ndef average(items):\n    return div(total(items), len(items))\n";
    const REPORT: &str = "from app import average\n\n\ndef show(items):\n    print(average(items))\n";
    const OTHER: &str = "def greet(name):\n    return 'hi ' + name\n";

    fn project() -> Index {
        index(&[("calc.py", CALC), ("app.py", APP), ("report.py", REPORT), ("sub/greet.py", OTHER)])
    }

    #[test]
    fn watcher_updates_coalesced_files_without_scanning_on_every_request() {
        let root = std::env::temp_dir().join(format!("pado-chart-watch-{}",std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.py"), "def before():\n    pass\n").unwrap();
        let mut chart = Chart::open(&root);
        assert!(chart._watcher.is_some());
        chart.sync();
        let scanned = chart.scanned;
        for _ in 0..10 { chart.call("chart_find",&serde_json::json!({"name":"before"})).unwrap(); }
        assert_eq!(chart.scanned,scanned);
        std::fs::write(root.join("a.py"), "def after_():\n    pass\n").unwrap();
        let until = Instant::now() + Duration::from_secs(3);
        while chart.index.definitions("after_").is_empty() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10)); chart.sync();
        }
        assert_eq!(chart.index.definitions("after_").len(),1);
        assert!(chart.index.definitions("before").is_empty());
        assert_eq!(chart.scanned,scanned);
        // Simulate event overflow: a full repair must recover a newly created file.
        std::fs::write(root.join("fresh.py"), "def fresh(): pass\n").unwrap();
        chart.pending.lock().unwrap().rescan = true;
        chart.sync();
        assert_eq!(chart.index.definitions("fresh").len(),1);
        std::fs::write(root.join(".ignore"), "fresh.py\n").unwrap();
        chart.pending.lock().unwrap().rescan = true;
        chart.sync();
        assert!(chart.index.definitions("fresh").is_empty());
        drop(chart);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A folder made, changed in and taken away while the chart is open: only what is in it is
    /// read, and the whole folder is not walked again for any of it.
    #[test]
    fn folders_that_come_and_go_are_read_without_walking_the_whole_folder() {
        let root = std::env::temp_dir().join(format!("pado-chart-dirs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.py"), "def first():\n    pass\n").unwrap();
        let mut chart = Chart::open(&root);
        assert!(chart._watcher.is_some());
        let scanned = chart.scanned;
        let until = |chart: &mut Chart, done: &dyn Fn(&Index) -> bool| {
            let end = Instant::now() + Duration::from_secs(5);
            while !done(&chart.index) && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
                chart.sync();
            }
            assert!(done(&chart.index));
        };
        // Made with a file in it at once (as a checkout or a move does).
        let made = std::env::temp_dir().join(format!("pado-chart-dirs-made-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&made);
        std::fs::create_dir_all(made.join("deep")).unwrap();
        std::fs::write(made.join("deep/b.py"), "def second():\n    pass\n").unwrap();
        std::fs::rename(&made, root.join("pkg")).unwrap();
        until(&mut chart, &|i| i.definitions("second").len() == 1);
        // Files written in it again and again: each is read, and the folder's own event is let be.
        for n in 0..5 {
            std::fs::write(root.join("pkg/deep/b.py"), format!("def second_{n}():\n    pass\n")).unwrap();
            until(&mut chart, &|i| i.definitions(&format!("second_{n}")).len() == 1);
        }
        // Taken away whole.
        std::fs::remove_dir_all(root.join("pkg")).unwrap();
        until(&mut chart, &|i| i.definitions("second_4").is_empty() && i.stats().files == 1);
        assert_eq!(chart.scanned, scanned, "the whole folder was walked again");
        assert!(chart.stamps.keys().all(|p| p == "a.py"));
        drop(chart);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A name used in thousands of places: the first page is found without gathering them all,
    /// and the next pages go on from where it stopped.
    #[test]
    fn a_common_name_is_paged_without_gathering_every_use() {
        let lines: String = (0..1500).map(|n| format!("x{n} = probe({n})\n")).collect();
        let i = index(&[("a.py", "def probe(n):\n    return n\n"), ("b.py", &lines), ("c.py", "probe(0)\n")]);
        assert_eq!(i.references("probe", 10).iter().map(|r| r.line).collect::<Vec<_>>(), (0..10).collect::<Vec<_>>());
        let mut chart = Chart { root: PathBuf::new(), index: i, stamps: BTreeMap::new(), pending: Default::default(), _watcher: None, scanned: Instant::now(), walking: None, graph: None };
        let mut offset = 0;
        let mut rows = vec![];
        loop {
            let answer = chart.call("chart_find", &serde_json::json!({ "name": "probe", "offset": offset })).unwrap();
            if offset == 0 {
                assert!(answer.contains("쓰는 곳 1000곳 넘게"), "{}", &answer[..200]);
            }
            let got: Vec<String> = answer.lines().filter(|l| l.starts_with("- ")).map(str::to_string).collect();
            offset += answer.lines().filter(|l| !l.starts_with("(더 있어요")).count();
            rows.extend(got);
            if !answer.contains("(더 있어요") {
                break;
            }
        }
        // The definition, then every use: 1,500 in b.py and one in c.py.
        assert_eq!(rows.len(), 1 + 1501);
        assert_eq!(rows.last().unwrap(), "- c.py:1 probe(0)");
    }

    #[test]
    fn large_answers_have_a_budget_and_can_be_read_without_losing_rows() {
        let lines: Vec<String> = (0..180).map(|i| format!("{i}: {}", "한글".repeat(60))).collect();
        let mut offset = 0;
        let mut read = vec![];
        loop {
            let answer = page(lines.clone(), offset);
            assert!(answer.chars().count() <= 8000);
            let rows: Vec<_> = answer.lines().filter(|l| !l.starts_with("(더 있어요")).map(str::to_string).collect();
            offset += rows.len();
            read.extend(rows);
            if !answer.contains("(더 있어요") {
                break;
            }
            assert!(answer.contains(&format!("offset: {offset}")));
        }
        assert_eq!(read, lines);
        assert!(page(["가".repeat(20000)], 0).ends_with('…'));
        assert!(page(lines, usize::MAX).contains("결과가 없어요"));
    }

    #[test]
    fn a_name_is_found_where_it_is_used_not_where_it_is_defined() {
        let i = project();
        let got: Vec<String> = i.references("add", 10).iter().map(|r| format!("{}:{} {}", r.path, r.line + 1, r.text)).collect();
        assert_eq!(got, ["app.py:1 from calc import add, div", "app.py:7 result = add(result, item)"]);
        // A word inside another word is not a use of it.
        assert!(i.references("tot", 10).is_empty());
        assert_eq!(i.references("average", 1).len(), 1);
    }

    #[test]
    fn a_route_reads_what_a_file_leans_on_before_the_file() {
        let i = project();
        let route = i.route("average가 0으로 나눌 때 오류 문구를 바꾸기", 8);
        let paths: Vec<&str> = route.iter().map(|s| s.path.as_str()).collect();
        // The goal names only `average`; calc.py is there because app.py is built on it, and
        // comes first. report.py uses `average`, so it follows. The greeting has no part in it.
        assert_eq!(paths, ["calc.py", "app.py", "report.py"]);
        assert_eq!(route[1].symbols[0], "def average(items)");
        assert_eq!(route[1].takes, ["calc.py"]);
        assert!(route[1].why.contains(&"average".to_string()) && route[0].why.is_empty());
        // A file named in the goal is on its route even when no declaration is.
        assert_eq!(i.route("sub/greet.py 맨 위에 주석", 8)[0].path, "sub/greet.py");
        // Nothing the project has: no route, rather than a guess.
        assert!(i.route("결제 모듈을 새로 만들기", 8).is_empty());
        assert_eq!(i.route("add", 1).len(), 1);
    }

    #[test]
    fn the_chart_rereads_only_what_changed_and_answers_in_words() {
        let dir = std::env::temp_dir().join(format!("pado-chart-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        for (path, text) in [("calc.py", CALC), ("app.py", APP), ("sub/greet.py", OTHER)] {
            std::fs::write(dir.join(path), text).unwrap();
        }
        let mut chart = Chart::open(&dir);
        assert_eq!(chart.refresh(), 0);
        let arg = |k: &str, v: &str| serde_json::json!({ k: v });
        let route = chart.call("chart_route", &arg("goal", "average 고치기")).unwrap();
        assert!(route.starts_with("항로: 2곳") && route.contains("1. calc.py (8줄)") && route.contains("2. app.py (12줄) ← calc.py · 맞은 말: average"), "{route}");
        let found = chart.call("chart_find", &arg("name", "div")).unwrap();
        assert!(found.contains("정의 1곳:\n- calc.py:5 def div(a, b)") && found.contains("- app.py:12 return div(total(items), len(items))"), "{found}");
        assert_eq!(chart.call("chart_outline", &arg("path", "sub\\greet.py")).unwrap(), "sub/greet.py (2줄)\n1: def greet(name)");
        let map = chart.call("chart_map", &serde_json::json!({})).unwrap();
        assert!(map.contains("- app.py (12줄): total, average ← calc.py") && map.contains("- sub/greet.py (2줄): greet"), "{map}");
        assert_eq!(chart.call("chart_map", &arg("under", "sub")).unwrap(), "- sub/greet.py (2줄): greet");
        // A file changes, one appears and one goes: the next answer knows, and only those were read.
        std::fs::write(dir.join("calc.py"), format!("{CALC}\n\ndef sqrt(a):\n    return a ** 0.5\n")).unwrap();
        std::fs::write(dir.join("new.py"), "def fresh():\n    pass\n").unwrap();
        std::fs::remove_file(dir.join("sub/greet.py")).unwrap();
        assert_eq!(chart.refresh(), 3);
        assert!(chart.call("chart_find", &arg("name", "sqrt")).unwrap().contains("calc.py:11 def sqrt(a)"));
        assert!(chart.call("chart_outline", &arg("path", "sub/greet.py")).is_err());
        assert!(chart.call("chart_find", &arg("name", "nothing_like_this")).unwrap().contains("찾지 못했어요"));
        assert!(chart.call("chart_route", &arg("goal", "")).is_err() && chart.call("nope", &serde_json::json!({})).is_err());
        assert!(chart.call("chart_outline", &serde_json::json!({ "path": "app.py", "offset": -1 })).is_err());
        let rest = chart.call("chart_outline", &serde_json::json!({ "path": "app.py", "offset": 1 })).unwrap();
        assert!(rest.starts_with("4: def total(items)"), "{rest}");
        let rest = chart.call("chart_find", &serde_json::json!({ "name": "div", "offset": 1 })).unwrap();
        assert!(rest.starts_with("- calc.py:5 def div(a, b)"), "{rest}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
