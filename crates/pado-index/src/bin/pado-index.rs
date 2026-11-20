//! Tries the index on a real folder: how long it takes to build, how fast it answers, and what it
//! says for a cursor.
//!
//!   pado-index bench <folder>
//!   pado-index context <folder> <file> <line from 1> [budget]
//!   pado-index batch <requests.jsonl>
//!   pado-index packet <folder> <budget> <file or folder>...
//!   pado-index uses <folder> <file or folder> <file or folder>
//!   pado-index route <folder> <goal in words>
//!   pado-index find <folder> <name>
//!
//! `packet` prints what a worker would be handed for a task that may touch those paths, and how
//! it compares with reading the files; `uses` prints what the first path takes from the second.
//!
//! `batch` answers many cursors in one run, for measurements. Each line of the file is one request:
//! `{"root", "path", "text", "line" (from 0), "budget", "edits": [{"path", "line", "before", "after"}]}`.
//! `text` is the file as the editor has it; `edits` are what the user just did, oldest first. One
//! line of JSON comes back per request: its snippets. Requests for the same root share one index.
use pado_index::{Edit, Index, Kind, Query};
use serde_json::{Value, json};
use std::path::Path;
use std::time::Instant;

fn batch(file: &str) {
    let input = std::fs::read_to_string(file).unwrap_or_else(|e| {
        eprintln!("{file}: {e}");
        std::process::exit(2);
    });
    let mut built: Option<(String, Index)> = None;
    for line in input.lines().filter(|l| !l.trim().is_empty()) {
        let Ok(req) = serde_json::from_str::<Value>(line) else {
            println!("[]");
            continue;
        };
        let text_of = |v: &Value, key: &str| v[key].as_str().unwrap_or_default().to_string();
        let (root, path, text) = (text_of(&req, "root"), text_of(&req, "path"), text_of(&req, "text"));
        if built.as_ref().is_none_or(|(r, _)| *r != root) {
            built = Some((root.clone(), Index::build(Path::new(&root))));
        }
        let Some((_, index)) = built.as_mut() else { continue };
        // The file as it is on disk, to put back once this cursor is answered.
        let saved = std::fs::read_to_string(Path::new(&root).join(&path)).ok();
        index.update(&path, &text);
        index.forget_edits();
        for e in req["edits"].as_array().into_iter().flatten() {
            index.note_edit(Edit { path: text_of(e, "path"), line: e["line"].as_u64().unwrap_or(0) as u32, before: text_of(e, "before"), after: text_of(e, "after") });
        }
        let got = index.context(&Query { path: &path, text: &text, line: req["line"].as_u64().unwrap_or(0) as usize, budget: req["budget"].as_u64().unwrap_or(2000) as usize });
        let out: Vec<Value> = got
            .iter()
            .map(|s| json!({ "kind": match s.kind { Kind::Definition => "definition", Kind::Similar => "similar", Kind::Recent => "recent" }, "path": s.path, "line": s.line, "text": s.text, "score": s.score }))
            .collect();
        println!("{}", Value::Array(out));
        match saved {
            Some(saved) => index.update(&path, &saved),
            None => index.remove(&path),
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let (Some("batch"), Some(file)) = (args.first().map(String::as_str), args.get(1)) {
        return batch(file);
    }
    // The syntax tree of one file, for teaching symbols.rs a language.
    if let (Some("tree"), Some(file)) = (args.first().map(String::as_str), args.get(1)) {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        print!("{}", pado_index::symbols::Parsers::default().tree(file, &text).unwrap_or_else(|| "no grammar for this file\n".into()));
        return;
    }
    let (Some(mode), Some(root)) = (args.first(), args.get(1)) else {
        eprintln!("usage: pado-index bench <folder> | context <folder> <file> <line> [budget] | batch <requests.jsonl> | packet <folder> <budget> <path>... | uses <folder> <path> <path>");
        std::process::exit(2);
    };
    let started = Instant::now();
    if mode == "chart-bench" {
        let goal = args.get(2).map(String::as_str).unwrap_or("Index");
        let mut chart = pado_index::chart::Chart::open(Path::new(root));
        let built = started.elapsed().as_secs_f64() * 1000.0;
        let stats = chart.index().stats();
        let before = Instant::now(); chart.index().map();
        let map_first = before.elapsed().as_secs_f64() * 1000.0;
        let before = Instant::now(); chart.index().map();
        let map_cached = before.elapsed().as_secs_f64() * 1000.0;
        let mut times = vec![];
        for _ in 0..30 {
            let before = Instant::now();
            chart.call("chart_route", &json!({"goal":goal})).unwrap();
            times.push(before.elapsed().as_secs_f64() * 1000.0);
        }
        times.sort_by(f64::total_cmp);
        let before = Instant::now(); chart.refresh();
        let repair = before.elapsed().as_secs_f64() * 1000.0;
        let before = Instant::now(); chart.call("chart_calls", &json!({"name":goal})).unwrap();
        let calls_first = before.elapsed().as_secs_f64() * 1000.0;
        let before = Instant::now(); chart.call("chart_calls", &json!({"name":goal})).unwrap();
        let calls_cached = before.elapsed().as_secs_f64() * 1000.0;
        println!("{}", json!({"files":stats.files,"symbols":stats.symbols,"source_bytes":stats.bytes,"build_ms":built,"map_first_ms":map_first,"map_cached_ms":map_cached,"route_median_ms":times[15],"route_p90_ms":times[27],"repair_ms":repair,"calls_first_ms":calls_first,"calls_cached_ms":calls_cached}));
        return;
    }
    let mut index = Index::build(Path::new(root));
    let built = started.elapsed();
    let stats = index.stats();
    match mode.as_str() {
        // Where the index's memory goes, part by part.
        "size" => {
            println!("built in {:.0} ms: {} files ({} left out), {} symbols, {} chunks, {:.1} MB of source", built.as_secs_f64() * 1000.0, stats.files, stats.left_out, stats.symbols, stats.chunks, stats.bytes as f64 / 1e6);
            for (part, bytes) in index.footprint() {
                println!("{part}: {:.1} MB", bytes as f64 / 1e6);
            }
        }
        "bench" => {
            println!("built in {:.0} ms: {} files, {} symbols, {} chunks, {:.1} MB of source", built.as_secs_f64() * 1000.0, stats.files, stats.symbols, stats.chunks, stats.bytes as f64 / 1e6);
            // Ask at a spread of cursors in the largest files, as typing would.
            let mut files: Vec<(String, String)> = ignore::WalkBuilder::new(root)
                .build()
                .flatten()
                .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
                .filter_map(|e| Some((e.path().strip_prefix(root).ok()?.to_str().map(pado_index::norm_path)?, std::fs::read_to_string(e.path()).ok()?)))
                .filter(|(p, t)| pado_index::Lang::of(p).is_some() && t.len() < 400_000)
                .collect();
            files.sort_by_key(|(_, t)| std::cmp::Reverse(t.len()));
            files.truncate(40);
            let mut times = vec![];
            let mut found = [0usize; 3];
            for (path, text) in &files {
                let lines = text.lines().count();
                for k in 1..10 {
                    let t = Instant::now();
                    let got = index.context(&Query { path, text, line: lines * k / 10, budget: 3000 });
                    times.push(t.elapsed().as_secs_f64() * 1000.0);
                    for s in got {
                        found[match s.kind { Kind::Definition => 0, Kind::Recent => 1, Kind::Similar => 2 }] += 1;
                    }
                }
            }
            times.sort_by(f64::total_cmp);
            let at = |q: f64| times[((times.len() - 1) as f64 * q) as usize];
            println!("context: {} queries, median {:.2} ms, p90 {:.2} ms, worst {:.2} ms", times.len(), at(0.5), at(0.9), at(1.0));
            println!("per query: {:.1} definitions, {:.1} similar chunks", found[0] as f64 / times.len() as f64, found[2] as f64 / times.len() as f64);
            // One file changing, as on every pause in typing.
            let mut updates = vec![];
            for (path, text) in files.iter().take(20) {
                let t = Instant::now();
                index.update(path, text);
                updates.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            updates.sort_by(f64::total_cmp);
            println!("update of one large file: median {:.2} ms, worst {:.2} ms", updates[updates.len() / 2], updates[updates.len() - 1]);
            // The whole project's map, as a planner is sent it: every file's ties to the others.
            let fresh = Index::build(Path::new(root));
            let t = Instant::now();
            let map = fresh.map();
            let first = t.elapsed().as_secs_f64() * 1000.0;
            let t = Instant::now();
            let again = fresh.map().len();
            println!("map: {} files with ties in {:.1} ms, again in {:.1} ms", map.len().max(again), first, t.elapsed().as_secs_f64() * 1000.0);
            if args.iter().any(|a| a == "--hold") {
                std::thread::sleep(std::time::Duration::from_secs(4));
            }
        }
        "context" => {
            let (Some(file), Some(line)) = (args.get(2), args.get(3).and_then(|l| l.parse::<usize>().ok())) else {
                eprintln!("context needs a file and a line");
                std::process::exit(2);
            };
            let text = std::fs::read_to_string(Path::new(root).join(file)).unwrap_or_default();
            let budget = args.get(4).and_then(|b| b.parse().ok()).unwrap_or(2000);
            let t = Instant::now();
            let got = index.context(&Query { path: file, text: &text, line: line.saturating_sub(1), budget });
            println!("# {} snippets in {:.2} ms (index built in {:.0} ms)", got.len(), t.elapsed().as_secs_f64() * 1000.0, built.as_secs_f64() * 1000.0);
            for s in got {
                println!("--- {:?} {}:{} (score {:.2})\n{}", s.kind, s.path, s.line + 1, s.score, s.text);
            }
        }
        "packet" => {
            let budget = args.get(2).and_then(|b| b.parse().ok()).unwrap_or(6000);
            let ranges: Vec<String> = args.iter().skip(3).cloned().collect();
            let t = Instant::now();
            let packet = index.packet(&ranges, budget);
            let took = t.elapsed();
            let mut size = 0;
            for n in &packet.needs {
                let line = format!("{}:{} {}", n.path, n.line + 1, n.signature);
                size += line.len() + 3;
                println!("need  {line}  ({} files)", n.users);
            }
            for o in &packet.outlines {
                size += o.path.len() + 12 + o.symbols.iter().map(|s| s.len() + 5).sum::<usize>();
                println!("file  {} ({} lines)", o.path, o.lines);
                for s in &o.symbols {
                    println!("        {s}");
                }
            }
            // What a worker would otherwise open: the task's own files and each file it takes from.
            let mut read: Vec<&str> = index.files_in(&ranges);
            let from: Vec<String> = packet.needs.iter().map(|n| n.path.clone()).collect();
            read.extend(from.iter().map(String::as_str));
            read.sort_unstable();
            read.dedup();
            let whole: u64 = read.iter().filter_map(|p| std::fs::metadata(Path::new(root).join(p)).ok()).map(|m| m.len()).sum();
            println!(
                "# {} needs, {} files outlined, {} left out, {} unread, in {:.2} ms (index built in {:.0} ms)",
                packet.needs.len(),
                packet.outlines.len(),
                packet.left_out,
                packet.unread.len(),
                took.as_secs_f64() * 1000.0,
                built.as_secs_f64() * 1000.0
            );
            println!("# packet about {size} characters; the {} files it stands for are {whole} bytes", read.len());
        }
        "route" | "find" => {
            // The chart as an agent is answered, and what looking at the folder again costs.
            let mut chart = pado_index::chart::Chart::open(Path::new(root));
            let t = Instant::now();
            let changed = chart.refresh();
            let look = t.elapsed().as_secs_f64() * 1000.0;
            let (tool, key) = if mode == "route" { ("chart_route", "goal") } else { ("chart_find", "name") };
            let t = Instant::now();
            let answer = chart.call(tool, &json!({ key: args[2..].join(" ") })).unwrap_or_else(|e| e);
            println!("{answer}");
            println!("# answered in {:.1} ms (a look at the folder that found {changed} changed: {look:.1} ms; built in {:.0} ms)", t.elapsed().as_secs_f64() * 1000.0, built.as_secs_f64() * 1000.0);
        }
        "uses" => {
            let (Some(a), Some(b)) = (args.get(2), args.get(3)) else {
                eprintln!("uses needs two paths");
                std::process::exit(2);
            };
            for u in index.uses(std::slice::from_ref(a), std::slice::from_ref(b)) {
                println!("{} takes {} from {}", u.path, u.name, u.from);
            }
        }
        _ => std::process::exit(2),
    }
}
