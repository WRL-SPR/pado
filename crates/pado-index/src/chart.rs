//! 해도, the chart: the index kept for an agent to find its way by, and the questions it asks of
//! it. A chart is the sea as someone already sounded it; an agent that has one doesn't grep its
//! way across the project, paying for every file it opens to find out it was the wrong one.
//!
//! - a route (항로) for a goal: which files to look at, and in what order, so what a file leans on
//!   is read before the file itself;
//! - where a name is defined and where it is used;
//! - what a file defines; what the project is made of.
//!
//! The chart is kept in the memory of the process that serves it (`pado --mcp-chart`, one per
//! agent session) and nowhere on disk. Before each answer it looks at the folder again and
//! rereads only the files whose time or size changed: building the index anew took 0.2 to 0.6
//! seconds on projects of a few hundred files, a look that finds nothing changed a few
//! milliseconds.
use crate::symbols::Lang;
use crate::{CHUNK, File, Index, MAX_FILE, STRIDE, hash, identifiers, is_source, norm_path};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A place a name is used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    pub path: String,
    /// From 0.
    pub line: u32,
    pub text: String,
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
    /// Where `name` is used, apart from where it is defined: whole words only, found through the
    /// same token lists similar code is found by, so no file is read that doesn't hold the word.
    pub fn references(&self, name: &str, limit: usize) -> Vec<Reference> {
        let mut seen: HashSet<(u32, u32)> = HashSet::new();
        let mut out = vec![];
        for (file_id, chunk) in self.postings.get(&hash(name)).into_iter().flatten() {
            let Some(file) = self.files[*file_id as usize].as_ref() else { continue };
            let from = *chunk as usize * STRIDE;
            for line in from..(from + CHUNK).min(file.line_count()) {
                if !seen.insert((*file_id, line as u32)) {
                    continue;
                }
                let text = file.slice(line, line + 1);
                let used = text.match_indices(name).any(|(at, _)| word_at(text, at, name.len()));
                let defined = file.symbols.iter().any(|s| s.name == name && s.line as usize == line);
                if used && !defined {
                    out.push(Reference { path: file.path.clone(), line: line as u32, text: text.trim().chars().take(160).collect() });
                }
            }
        }
        out.sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
        out.truncate(limit);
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
            let mut declared: Vec<u32> = self.names.get(*term).into_iter().flatten().map(|(f, _)| *f).collect();
            declared.sort_unstable();
            declared.dedup();
            for f in &declared {
                note(*f as usize, term, 4.0 / (declared.len() as f32).sqrt(), &mut seed);
            }
            // The word in the code, only when few places have it: a word found everywhere
            // (`dict`, `max`) would put the whole project on the route.
            let mut holders: Vec<u32> = self.postings.get(&hash(term)).into_iter().flatten().map(|(f, _)| *f).collect();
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
            let p = file.path.to_lowercase();
            if p.starts_with("tests/") || p.contains("/tests/") || p.contains("/test/") || p.contains("test_") || p.contains(".test.") || p.contains("_test.") {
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

/// The chart of one folder, kept current by looking at the folder again before it is asked.
pub struct Chart {
    root: PathBuf,
    index: Index,
    /// Each indexed file's time and size when it was last read.
    stamps: HashMap<String, (SystemTime, u64)>,
}

impl Chart {
    fn walk(root: &Path) -> Vec<(String, (SystemTime, u64))> {
        let mut out = vec![];
        for entry in ignore::WalkBuilder::new(root).build().flatten() {
            let Some(rel) = entry.path().strip_prefix(root).ok().and_then(|p| p.to_str()) else { continue };
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_file() && is_source(rel) && meta.len() <= MAX_FILE {
                out.push((norm_path(rel), (meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), meta.len())));
            }
        }
        out
    }

    pub fn open(root: &Path) -> Chart {
        Chart { root: root.to_path_buf(), index: Index::build(root), stamps: Chart::walk(root).into_iter().collect() }
    }

    /// Rereads what changed on disk since the last look; returns how many files that was.
    pub fn refresh(&mut self) -> usize {
        let now = Chart::walk(&self.root);
        let mut changed = 0;
        let mut seen: HashSet<&str> = HashSet::new();
        for (path, stamp) in &now {
            seen.insert(path);
            if self.stamps.get(path) != Some(stamp) {
                match std::fs::read_to_string(self.root.join(path)) {
                    Ok(text) => self.index.update(path, &text),
                    Err(_) => self.index.remove(path),
                }
                changed += 1;
            }
        }
        let gone: Vec<String> = self.stamps.keys().filter(|p| !seen.contains(p.as_str())).cloned().collect();
        for path in &gone {
            self.index.remove(path);
            changed += 1;
        }
        self.stamps = now.into_iter().collect();
        changed
    }

    pub fn index(&self) -> &Index {
        &self.index
    }

    fn file(&self, path: &str) -> Option<&File> {
        let want = norm_path(path.trim()).to_lowercase();
        self.index.all().map(|(_, f)| f).find(|f| f.path.to_lowercase() == want)
    }

    /// Answers one tool call in words an agent reads.
    pub fn call(&mut self, name: &str, args: &serde_json::Value) -> Result<String, String> {
        self.refresh();
        let s = |k: &str| args.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
        match name {
            "chart_route" => {
                let goal = s("goal");
                if goal.is_empty() {
                    return Err("goal이 비어 있어요".into());
                }
                Ok(route_text(&self.index, &goal, 8).unwrap_or_else(|| "목표에서 이 프로젝트의 파일이나 선언 이름을 찾지 못했어요. 파일 이름이나 함수·타입 이름을 넣어 다시 물어 주세요.".into()))
            }
            "chart_find" => {
                let what = s("name");
                if what.is_empty() {
                    return Err("name이 비어 있어요".into());
                }
                let defs = self.index.definitions(&what);
                let refs = self.index.references(&what, 40);
                if defs.is_empty() && refs.is_empty() {
                    return Ok(format!("'{what}'을(를) 정의하거나 쓰는 곳을 찾지 못했어요. 대소문자까지 같은 이름이어야 해요."));
                }
                let mut out = vec![];
                if !defs.is_empty() {
                    out.push(format!("정의 {}곳:", defs.len()));
                    out.extend(defs.iter().map(|(path, sym)| format!("- {path}:{} {}{}", sym.line + 1, sym.signature, sym.parent.as_ref().map(|p| format!(" // in {p}")).unwrap_or_default())));
                }
                if !refs.is_empty() {
                    out.push(format!("쓰는 곳 {}곳{}:", refs.len(), if refs.len() == 40 { " (더 있을 수 있어요)" } else { "" }));
                    out.extend(refs.iter().map(|r| format!("- {}:{} {}", r.path, r.line + 1, r.text)));
                }
                Ok(out.join("\n"))
            }
            "chart_outline" => {
                let path = s("path");
                let Some(file) = self.file(&path) else { return Err(format!("해도에 없는 파일이에요: {path}")) };
                if Lang::of(&file.path).is_none() {
                    return Ok(format!("{} ({}줄): 이 언어의 선언은 읽지 못해요. 파일을 직접 열어 보세요.", file.path, file.line_count()));
                }
                let mut out = vec![format!("{} ({}줄)", file.path, file.line_count())];
                out.extend(file.symbols.iter().filter(|x| x.parent.as_deref() != Some("tests")).map(|x| format!("{}{}: {}", if x.parent.is_some() { "  " } else { "" }, x.line + 1, x.signature)));
                Ok(out.join("\n"))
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
                Ok(out.join("\n"))
            }
            _ => Err(format!("모르는 도구: {name}")),
        }
    }
}

fn tools() -> serde_json::Value {
    serde_json::json!([
        { "name": "chart_route", "description": "Before reading or searching the project for a task, ask for its route: the files the task is about, in the order to read them (what a file builds on comes first), with their declarations. Name the files, functions or types the task mentions in `goal`. Cheaper than grep and it already knows which file defines what.",
          "inputSchema": { "type": "object", "properties": { "goal": { "type": "string", "description": "the task in a sentence, with the names it mentions" } }, "required": ["goal"] } },
        { "name": "chart_find", "description": "Where a function, type or constant is defined (with its signature) and every place it is used. Use instead of grep for a name; the name must match case.",
          "inputSchema": { "type": "object", "properties": { "name": { "type": "string" } }, "required": ["name"] } },
        { "name": "chart_outline", "description": "What one file declares, with line numbers, without reading the file.",
          "inputSchema": { "type": "object", "properties": { "path": { "type": "string", "description": "relative to the project folder" } }, "required": ["path"] } },
        { "name": "chart_map", "description": "The project's files with what each declares and which files it builds on. Give `under` to look at one folder.",
          "inputSchema": { "type": "object", "properties": { "under": { "type": "string", "description": "a folder, relative to the project folder" } } } },
    ])
}

/// `pado --mcp-chart`: the chart of the folder in PADO_CHART_ROOT as an MCP server over stdio.
/// The folder is read when the first question comes, so a session that never asks pays nothing.
pub fn server_main() -> i32 {
    let root = std::env::var("PADO_CHART_ROOT").unwrap_or_default();
    if root.is_empty() || !Path::new(&root).is_dir() {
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
                let chart = chart.get_or_insert_with(|| Chart::open(Path::new(&root)));
                let (text, error) = match chart.call(msg["params"]["name"].as_str().unwrap_or(""), &msg["params"]["arguments"]) {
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
        let _ = std::fs::remove_dir_all(&dir);
    }
}
