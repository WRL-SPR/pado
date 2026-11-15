//! Questions about a piece of work rather than a cursor (ROADMAP.md, "제대로 된 병렬"). A worker
//! that is handed a task spends most of its tokens finding out what the code around it looks like,
//! and every worker pays that again. The index already knows, so it answers up front:
//!
//! - the packet: what the files of a task define, and the declarations they take from outside it;
//! - who uses what: which declarations one task's files take from another's, so two tasks that
//!   would trip over each other aren't started together;
//! - what changed: the declarations a task added, removed or reshaped, worked out from the text
//!   rather than taken from the worker's own account.
//!
//! Imports are what ties a file to another here. A name reached without one (`crate::a::b()` in
//! the middle of a line, a glob import) is not seen, and a file in a language without a grammar is
//! reported as unread rather than guessed at: callers treat what they can't see as unknown.
use crate::symbols::{Lang, Parsers, Symbol};
use crate::{File, Index, family, imports};
use std::collections::{BTreeMap, HashMap, HashSet};

fn low(path: &str) -> String {
    crate::norm_path(path.trim()).trim_end_matches('/').to_lowercase()
}

/// Whether `path` is one of `ranges`, or inside one that is a folder. Case is ignored, as the
/// work board does for the paths a task names.
pub fn within(path: &str, ranges: &[String]) -> bool {
    let p = low(path);
    ranges.iter().map(|r| low(r)).any(|r| !r.is_empty() && (p == r || p.strip_prefix(&r).is_some_and(|rest| rest.starts_with('/'))))
}

/// Whether a path is a test by where it is or what it is called: `tests/`, `test_x.py`,
/// `x.test.ts`, `x_test.go`, `x.spec.ts`.
pub fn is_test(path: &str) -> bool {
    let p = low(path);
    p.starts_with("tests/") || p.starts_with("test/") || p.contains("/tests/") || p.contains("/test/") || p.contains("/__tests__/") || p.contains("test_") || p.contains(".test.") || p.contains("_test.") || p.contains(".spec.")
}

/// One file taking a declaration from another.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Use {
    /// The file that uses it.
    pub path: String,
    /// The name as it is defined; "*" when the whole module is brought in.
    pub name: String,
    /// The file that defines it.
    pub from: String,
}

/// A declaration a task's files take from outside the task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Need {
    pub path: String,
    /// From 0.
    pub line: u32,
    pub signature: String,
    /// How many of the task's files use it.
    pub users: usize,
}

/// What one of the task's files defines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Outline {
    pub path: String,
    pub lines: usize,
    /// Signatures in the order they appear; a method is indented under its type.
    pub symbols: Vec<String>,
}

/// What a worker is given about the code before it starts, within a budget of characters.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Packet {
    pub outlines: Vec<Outline>,
    pub needs: Vec<Need>,
    /// Signatures that didn't fit; above zero, the worker is told the picture is partial.
    pub left_out: usize,
    /// Files of the task the index can't read the declarations of (no grammar for the language).
    pub unread: Vec<String>,
}

/// One file of the code map a planner reads instead of the code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MapFile {
    pub path: String,
    pub lines: usize,
    /// The names it defines at the top, in order.
    pub names: Vec<String>,
    /// The files it takes declarations from.
    pub takes: Vec<String>,
    /// How many files take from it.
    pub users: usize,
}

/// How a declaration differs between two versions of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    /// `Type.method` for a method.
    pub name: String,
    /// Its signature before and after; None when it wasn't there.
    pub was: Option<String>,
    pub now: Option<String>,
}

fn qualified(s: &Symbol) -> String {
    match &s.parent {
        Some(p) => format!("{p}.{}", s.name),
        None => s.name.clone(),
    }
}

/// The declarations whose signature differs between `before` and `after`. A body that changed
/// under the same signature isn't listed: nothing that calls it has to know.
pub fn changed(path: &str, before: &str, after: &str) -> Vec<Change> {
    let mut parsers = Parsers::default();
    let table = |text: &str, parsers: &mut Parsers| {
        let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for s in parsers.symbols(path, text) {
            map.entry(qualified(&s)).or_default().push(s.signature);
        }
        map
    };
    let (old, new) = (table(before, &mut parsers), table(after, &mut parsers));
    let mut out = vec![];
    for (name, was) in &old {
        match new.get(name) {
            Some(now) if now == was => {}
            now => out.push(Change { name: name.clone(), was: Some(was.join(" | ")), now: now.map(|n| n.join(" | ")) }),
        }
    }
    for (name, now) in &new {
        if !old.contains_key(name) {
            out.push(Change { name: name.clone(), was: None, now: Some(now.join(" | ")) });
        }
    }
    out
}

impl Index {
    pub(crate) fn all(&self) -> impl Iterator<Item = (u32, &File)> {
        self.files.iter().enumerate().filter_map(|(i, f)| f.as_ref().map(|f| (i as u32, f)))
    }

    /// The indexed files a task's ranges cover, in path order.
    pub fn files_in(&self, ranges: &[String]) -> Vec<&str> {
        let mut out: Vec<&str> = self.all().map(|(_, f)| f.path.as_str()).filter(|p| within(p, ranges)).collect();
        out.sort_unstable();
        out
    }

    /// What `file` imports from other files of the project: (file, symbol in it or None for the
    /// whole module, the name as defined).
    pub(crate) fn taken(&self, file: &File) -> Vec<(u32, Option<u32>, String)> {
        let links = self.links.get_or_init(|| {
            let mut links = vec![vec![]; self.files.len()];
            for (id, file) in self.all() { links[id as usize] = self.resolve_taken(file); }
            links
        });
        self.by_path.get(&file.path).map(|id| links[*id as usize].clone()).unwrap_or_default()
    }

    /// Reverse module-path table: imports do not scan every file in a large project.
    fn source_ids(&self, source: &imports::Source) -> Vec<u32> {
        let table = self.sources.get_or_init(|| {
            let mut table: std::collections::HashMap<String,Vec<u32>> = std::collections::HashMap::new();
            for (id,file) in self.all() {
                let bare = file.path.rsplit_once('.').map_or(file.path.as_str(),|(p,_)|p);
                let mut add = |prefix: &str, value: &str| { table.entry(format!("{prefix}:{value}")).or_default().push(id); };
                add("path",bare);
                if let Some(parent) = bare.strip_suffix("/index") { add("path",parent); }
                for (prefix,alias) in [("suffix",bare.strip_suffix("/__init__").unwrap_or(bare)),("module",bare.strip_suffix("/mod").unwrap_or(bare))] {
                    for value in [bare,alias] {
                        add(prefix,value);
                        for (i,_) in value.match_indices('/') { add(prefix,&value[i+1..]); }
                    }
                }
                if let Some((dir,_)) = file.path.rsplit_once('/') { add("dir",dir); }
                if matches!(bare.rsplit('/').next(),Some("lib"|"main")) { add("crate",""); }
            }
            for ids in table.values_mut() { ids.sort_unstable(); ids.dedup(); }
            table
        });
        let lookup = |prefix: &str,value: &str| table.get(&format!("{prefix}:{value}")).cloned().unwrap_or_default();
        match source {
            imports::Source::Path(p) => lookup("path",p),
            imports::Source::Suffix(p) => lookup("suffix",p),
            imports::Source::Module(p) => lookup("module",p),
            imports::Source::Crate => lookup("crate",""),
            imports::Source::Package(p) => {
                let mut out = lookup("dir",p);
                for (i,_) in p.match_indices('/') { out.extend(lookup("dir",&p[i+1..])); }
                out.sort_unstable();out.dedup();out
            }
        }
    }

    fn resolve_taken(&self, file: &File) -> Vec<(u32, Option<u32>, String)> {
        let Some(lang) = Lang::of(&file.path) else { return vec![] };
        let mut out = vec![];
        let text = file.text();
        for imp in imports::of(&file.path, &text) {
            let sources: Vec<(u32, &File)> = self.source_ids(&imp.from).into_iter().filter_map(|id| self.files[id as usize].as_ref().map(|g|(id,g))).filter(|(_,g)|g.path != file.path).collect();
            if imp.name == "*" {
                out.extend(sources.iter().map(|(id, _)| (*id, None, "*".to_string())));
                continue;
            }
            let top = |g: &File| g.symbols.iter().position(|s| s.name == imp.name && s.parent.is_none()).or_else(|| g.symbols.iter().position(|s| s.name == imp.name));
            let mut found: Vec<(u32, u32)> = sources.iter().filter_map(|(id, g)| top(g).map(|s| (*id, s as u32))).collect();
            if found.is_empty() {
                // The import names a place the index can't follow (`crate::Name`, a re-export): a
                // name defined in exactly one file of the language is that one.
                let same: Vec<(u32, u32)> = self
                    .names
                    .get(&imp.name)
                    .into_iter()
                    .flatten()
                    .filter(|(f, s)| self.files[*f as usize].as_ref().is_some_and(|g| g.path != file.path && Lang::of(&g.path).map(family) == Some(family(lang)) && g.symbols[*s as usize].parent.is_none()))
                    .copied()
                    .collect();
                if same.len() == 1 {
                    found = same;
                }
            }
            // The file is there and the name isn't (any more): still a tie to that file. A
            // declaration that was just removed is found by who was using it this way. Not for
            // Rust, where a `use` names a module and not a file: `std::path::Path` would tie
            // every file to whichever of the project's is called path.rs.
            if found.is_empty() && lang != Lang::Rust {
                out.extend(sources.iter().map(|(id, _)| (*id, None, imp.name.clone())));
            }
            out.extend(found.into_iter().map(|(f, s)| (f, Some(s), imp.name.clone())));
        }
        // Where files reach each other without naming one (a Go package, a Java package, a C#
        // namespace, a Swift module, Ruby's constants): a type or function this file mentions
        // that exactly one other file of the language defines is taken from there. Exactly one,
        // so a common name ties nothing.
        if family(lang) > 2 {
            let mut seen: HashSet<&str> = HashSet::new();
            for id in crate::identifiers(&text) {
                if !seen.insert(id) || out.iter().any(|(_, _, n)| n == id) {
                    continue;
                }
                let defined: Vec<(u32, u32)> = self
                    .names
                    .get(id)
                    .into_iter()
                    .flatten()
                    .filter(|(f, s)| self.files[*f as usize].as_ref().is_some_and(|g| Lang::of(&g.path).map(family) == Some(family(lang)) && g.symbols[*s as usize].parent.is_none() && g.symbols[*s as usize].kind != "const"))
                    .copied()
                    .collect();
                // Defined here too: this file means its own.
                if defined.len() == 1 && self.files[defined[0].0 as usize].as_ref().is_some_and(|g| g.path != file.path) {
                    out.push((defined[0].0, Some(defined[0].1), id.to_string()));
                }
            }
        }
        out
    }

    /// The declarations the files of `a` take from the files of `b`. A file in both is left out:
    /// that is an overlap, which is its own problem.
    pub fn uses(&self, a: &[String], b: &[String]) -> Vec<Use> {
        let mut out = vec![];
        for (_, file) in self.all().filter(|(_, f)| within(&f.path, a) && !within(&f.path, b)) {
            for (from, _, name) in self.taken(file) {
                let Some(g) = self.files[from as usize].as_ref().filter(|g| within(&g.path, b)) else { continue };
                out.push(Use { path: file.path.clone(), name, from: g.path.clone() });
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// The files that take `name` from `path` (or the whole of it).
    pub fn users_of(&self, path: &str, name: &str) -> Vec<&str> {
        let path = crate::norm_path(path);
        let Some(&id) = self.by_path.get(&path) else { return vec![] };
        // A method is reached through its type.
        let base = name.split('.').next().unwrap_or(name);
        let mut out: Vec<&str> = self.all().filter(|(_, f)| self.taken(f).iter().any(|(g, _, n)| *g == id && (n == base || n == "*"))).map(|(_, f)| f.path.as_str()).collect();
        out.sort_unstable();
        out
    }

    /// The files among `files` whose code no test reaches: no test file takes anything from them
    /// and none names one of their declarations. None when the project has no test files at all,
    /// which is a different thing to say; files in a language the index can't read, and tests
    /// themselves, are left out.
    ///
    /// Passing tests say nothing about code they never touch. This is a look at names, not a
    /// coverage run: a test that reaches a file only through another file is not seen.
    pub fn untested<'a>(&self, files: &'a [String]) -> Option<Vec<&'a str>> {
        let tests: Vec<(u32, &File)> = self.all().filter(|(_, f)| is_test(&f.path)).collect();
        if tests.is_empty() {
            return None;
        }
        let mut out = vec![];
        for path in files {
            let Some(&id) = self.by_path.get(&crate::norm_path(path)) else { continue };
            let Some(file) = self.files[id as usize].as_ref() else { continue };
            if is_test(&file.path) || Lang::of(&file.path).is_none() || file.symbols.is_empty() {
                continue;
            }
            let taken = tests.iter().any(|(_, t)| self.taken(t).iter().any(|(g, _, _)| *g == id));
            let named = || file.symbols.iter().filter(|s| s.parent.is_none() && s.name.len() >= 4).take(20).any(|s| self.references(&s.name, 200).iter().any(|r| is_test(&r.path)));
            if !taken && !named() {
                out.push(path.as_str());
            }
        }
        Some(out)
    }

    /// The whole project as a planner needs it: what each file defines and which files it leans
    /// on. Files that define nothing the index reads are left out.
    pub fn map(&self) -> Vec<MapFile> {
        let mut users: HashMap<u32, usize> = HashMap::new();
        let mut out = vec![];
        for (id, file) in self.all() {
            let mut takes: Vec<u32> = self.taken(file).into_iter().map(|(g, _, _)| g).collect();
            takes.sort_unstable();
            takes.dedup();
            for g in &takes {
                *users.entry(*g).or_default() += 1;
            }
            let names: Vec<String> = file.symbols.iter().filter(|s| s.parent.is_none()).map(|s| s.name.clone()).collect();
            if names.is_empty() {
                continue;
            }
            let takes = takes.iter().filter_map(|g| self.files[*g as usize].as_ref().map(|f| f.path.clone())).collect();
            out.push((id, MapFile { path: file.path.clone(), lines: file.line_count(), names, takes, users: 0 }));
        }
        let mut out: Vec<MapFile> = out.into_iter().map(|(id, f)| MapFile { users: users.get(&id).copied().unwrap_or(0), ..f }).collect();
        out.sort_by(|a, b| a.path.cmp(&b.path));
        out
    }

    /// The packet for a task that may touch `ranges`: the declarations it takes from outside
    /// first (the ones most of its files use first), then what its own files define.
    pub fn packet(&self, ranges: &[String], budget: usize) -> Packet {
        let mut inside: Vec<&File> = self.all().map(|(_, f)| f).filter(|f| within(&f.path, ranges)).collect();
        inside.sort_by(|a, b| a.path.cmp(&b.path));
        let unread = inside.iter().filter(|f| Lang::of(&f.path).is_none()).map(|f| f.path.clone()).collect();

        // (file, symbol) outside the task → how many of its files use it.
        let mut wanted: HashMap<(u32, u32), usize> = HashMap::new();
        for file in &inside {
            let mut seen = vec![];
            for (g, s, name) in self.taken(file) {
                let Some(other) = self.files[g as usize].as_ref().filter(|o| !within(&o.path, ranges)) else { continue };
                // A module brought in whole: what it offers at the top, as far as that is short.
                let symbols: Vec<u32> = match s {
                    Some(s) => vec![s],
                    // A name the file doesn't define has no declaration to show.
                    None if name != "*" => vec![],
                    None => other.symbols.iter().enumerate().filter(|(_, x)| x.parent.is_none()).map(|(i, _)| i as u32).take(12).collect(),
                };
                for s in symbols {
                    if !seen.contains(&(g, s)) {
                        seen.push((g, s));
                        *wanted.entry((g, s)).or_default() += 1;
                    }
                }
            }
        }
        let mut needs: Vec<Need> = wanted
            .into_iter()
            .filter_map(|((g, s), users)| {
                let file = self.files[g as usize].as_ref()?;
                let sym = &file.symbols[s as usize];
                let owner = sym.parent.as_ref().map(|p| format!(" // in {p}")).unwrap_or_default();
                Some(Need { path: file.path.clone(), line: sym.line, signature: format!("{}{owner}", sym.signature), users })
            })
            .collect();
        needs.sort_by(|a, b| b.users.cmp(&a.users).then_with(|| a.path.cmp(&b.path)).then(a.line.cmp(&b.line)));

        let mut packet = Packet { unread, ..Default::default() };
        let mut left = budget;
        // What comes from outside can't be seen by opening the task's own files, so it goes first;
        // it gets no more than 40% while there are outlines still to fit.
        let mut room = budget * 2 / 5;
        let mut later = vec![];
        for need in needs {
            let cost = need.path.len() + need.signature.len() + 8;
            if cost <= room {
                room -= cost;
                left -= cost;
                packet.needs.push(need);
            } else {
                later.push((cost, need));
            }
        }
        for file in &inside {
            let mut symbols = vec![];
            // A Rust file's own tests say nothing a worker needs before it starts.
            for s in file.symbols.iter().filter(|s| s.parent.as_deref() != Some("tests")) {
                let line = format!("{}{}", if s.parent.is_some() { "  " } else { "" }, s.signature);
                if line.len() < left {
                    left -= line.len() + 1;
                    symbols.push(line);
                } else {
                    packet.left_out += 1;
                }
            }
            if !symbols.is_empty() {
                left = left.saturating_sub(file.path.len() + 12);
                packet.outlines.push(Outline { path: file.path.clone(), lines: file.line_count(), symbols });
            }
        }
        for (cost, need) in later {
            if cost <= left {
                left -= cost;
                packet.needs.push(need);
            } else {
                packet.left_out += 1;
            }
        }
        packet
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverse_module_lookup_matches_the_previous_path_rules() {
        let files = ["src/a.rs","src/a/mod.rs","src/lib.rs","src/ui/index.ts","pkg/a.py","pkg/a/__init__.py","internal/store/value.go","src/main.rs"];
        let mut i = Index::default();
        for path in files { i.update(path,"// code\n"); }
        for source in [imports::Source::Path("src/ui".into()),imports::Source::Suffix("a".into()),imports::Source::Module("a".into()),imports::Source::Crate,imports::Source::Package("example.com/app/internal/store".into())] {
            let mut expected: Vec<_> = i.all().filter(|(_,f)|source.is(&f.path)).map(|(id,_)|id).collect();
            expected.sort_unstable();
            assert_eq!(i.source_ids(&source),expected,"{source:?}");
        }
    }

    fn index(files: &[(&str, &str)]) -> Index {
        let mut index = Index::default();
        for (path, text) in files {
            index.update(path, text);
        }
        index
    }
    fn s(list: &[&str]) -> Vec<String> {
        list.iter().map(|x| x.to_string()).collect()
    }

    const STORE: &str = "export interface Item { id: string }\nexport function load(root: string): Item[] {\n  return [];\n}\nexport function save(root: string, items: Item[]): void {}\n";
    const FORMAT: &str = "export function title(item: { id: string }): string {\n  return item.id;\n}\nexport function date(ms: number): string {\n  return String(ms);\n}\n";
    const OTHER: &str = "import { save } from \"./store\";\nexport function reset(root: string) {\n  save(root, []);\n}\n";

    fn project() -> Index {
        index(&[("src/store.ts", STORE), ("src/ui/panel.ts", "import { load, type Item } from \"../store\";\nimport * as fmt from \"../format\";\n\nexport function Panel(root: string) {\n  return load(root).map(fmt.title);\n}\n"), ("src/format.ts", FORMAT), ("src/reset.ts", OTHER), ("tools/gen.lua", "package main\n\nfunc main() {}\n")])
    }

    #[test]
    fn a_path_is_within_a_file_or_a_folder_range() {
        let r = s(&["src/ui", "Docs/notes.md", " "]);
        assert!(within("src/ui/panel.ts", &r) && within("src\\UI\\panel.ts", &r) && within("docs/notes.md", &r));
        assert!(!within("src/uix/panel.ts", &r) && !within("src/store.ts", &r) && !within("src", &r));
    }

    #[test]
    fn one_tasks_files_are_seen_taking_declarations_from_anothers() {
        let i = project();
        let uses = i.uses(&s(&["src/ui"]), &s(&["src/store.ts", "src/format.ts"]));
        let got: Vec<String> = uses.iter().map(|u| format!("{} {} {}", u.path, u.name, u.from)).collect();
        assert_eq!(got, ["src/ui/panel.ts * src/format.ts", "src/ui/panel.ts Item src/store.ts", "src/ui/panel.ts load src/store.ts"]);
        // Nothing the other way round, and a file in both ranges isn't a use of itself.
        assert!(i.uses(&s(&["src/store.ts"]), &s(&["src/ui"])).is_empty());
        assert!(i.uses(&s(&["src"]), &s(&["src"])).is_empty());
        assert_eq!(i.users_of("src/store.ts", "save"), ["src/reset.ts"]);
        assert_eq!(i.users_of("src/format.ts", "date"), ["src/ui/panel.ts"]);
        // A name its file no longer defines still has the files that import it: how a removed
        // declaration is traced to what it breaks.
        let mut gone = project();
        gone.update("src/store.ts", "export interface Item { id: string }\n");
        assert_eq!(gone.users_of("src/store.ts", "save"), ["src/reset.ts"]);
        assert!(gone.packet(&s(&["src/reset.ts"]), 4000).needs.is_empty());
        assert_eq!(i.files_in(&s(&["src/ui", "tools"])), ["src/ui/panel.ts", "tools/gen.lua"]);
    }

    #[test]
    fn rust_names_brought_in_from_the_crate_root_are_followed_to_their_one_definition() {
        let i = index(&[
            ("crates/b/src/lib.rs", "pub mod rules;\npub struct Board { pub items: Vec<Item> }\npub struct Item;\n"),
            ("crates/b/src/rules.rs", "use crate::{Board, Item};\n\npub fn is_ready(item: &Item, board: &Board) -> bool {\n    true\n}\n"),
            ("crates/b/src/review.rs", "use crate::rules::is_ready;\n\npub fn queue() {}\n"),
        ]);
        let got: Vec<String> = i.uses(&s(&["crates/b/src/rules.rs"]), &s(&["crates/b/src/lib.rs"])).iter().map(|u| u.name.clone()).collect();
        assert_eq!(got, ["Board", "Item"]);
        assert_eq!(i.uses(&s(&["crates/b/src/review.rs"]), &s(&["crates/b/src/rules.rs"]))[0].name, "is_ready");
    }

    #[test]
    fn the_packet_gives_what_comes_from_outside_and_what_the_task_holds() {
        let i = project();
        let p = i.packet(&s(&["src/ui", "tools"]), 4000);
        let needs: Vec<String> = p.needs.iter().map(|n| format!("{}:{} {}", n.path, n.line + 1, n.signature)).collect();
        assert_eq!(
            needs,
            [
                "src/format.ts:1 function title(item: { id: string }): string",
                "src/format.ts:4 function date(ms: number): string",
                "src/store.ts:1 interface Item",
                "src/store.ts:2 function load(root: string): Item[]",
            ]
        );
        assert_eq!(p.outlines.len(), 1);
        assert_eq!((p.outlines[0].path.as_str(), &p.outlines[0].symbols[..]), ("src/ui/panel.ts", &["function Panel(root: string)".to_string()][..]));
        assert_eq!((p.left_out, &p.unread[..]), (0, &["tools/gen.lua".to_string()][..]));
        // Too little room: what doesn't fit is counted, never cut in the middle.
        let small = i.packet(&s(&["src/ui"]), 90);
        assert!(small.left_out > 0 && small.needs.len() + small.outlines.len() < 5);
        assert!(i.packet(&s(&["nowhere"]), 4000) == Packet::default());
    }

    #[test]
    fn changed_declarations_are_worked_out_from_the_text() {
        let before = "pub struct Board;\nimpl Board {\n    pub fn item(&self, id: &str) -> Option<&Item> { None }\n}\npub fn load(root: &str) -> Board { Board }\nfn gone() {}\n";
        let after = "pub struct Board;\nimpl Board {\n    pub fn item(&self, id: u32) -> Option<&Item> { None }\n}\npub fn load(root: &str) -> Board { todo!() }\npub fn fresh() {}\n";
        let got: Vec<String> = changed("src/board.rs", before, after).iter().map(|c| format!("{} {} {}", c.name, c.was.is_some(), c.now.is_some())).collect();
        // `load` kept its signature, so it isn't a change anyone else has to know about.
        assert_eq!(got, ["Board.item true true", "gone true false", "fresh false true"]);
        assert!(changed("notes.md", "a", "b").is_empty());
    }

    #[test]
    fn files_of_other_languages_are_tied_by_what_they_bring_in_or_mention() {
        let uses = |i: &Index, a: &str, b: &str| i.uses(&s(&[a]), &s(&[b])).iter().map(|u| format!("{} {}", u.name, u.from)).collect::<Vec<_>>();
        // Go: a package by its import path, and the files of one package by the names they share.
        let go = index(&[
            ("internal/store/store.go", "package store\n\ntype Item struct{}\n\nfunc Load(root string) []Item { return nil }\n"),
            ("internal/store/cache.go", "package store\n\nfunc warm() { _ = Load(\"x\") }\n"),
            ("cmd/main.go", "package main\n\nimport \"example.com/app/internal/store\"\n\nfunc main() { store.Load(\".\") }\n"),
        ]);
        // The package whole, and the one name in it the file is seen to call.
        assert_eq!(uses(&go, "cmd", "internal/store"), ["* internal/store/cache.go", "* internal/store/store.go", "Load internal/store/store.go"]);
        assert_eq!(uses(&go, "internal/store/cache.go", "internal/store/store.go"), ["Load internal/store/store.go"]);
        // C: the header a file includes.
        let c = index(&[("src/store.h", "int load(const char *root);\n"), ("src/main.c", "#include \"store.h\"\nint main(void) { return load(\".\"); }\n")]);
        assert_eq!(uses(&c, "src/main.c", "src/store.h"), ["* src/store.h", "load src/store.h"]);
        // C#: no file is named anywhere, so the one definition of a mentioned type is it.
        let cs = index(&[
            ("Models/User.cs", "namespace App.Models { public class User { public string Name { get; set; } } }\n"),
            ("Models/Other.cs", "namespace App.Models { public class Clock { } }\n"),
            ("Web/Page.cs", "using App.Models;\nnamespace App.Web { public class Page { User current; } }\n"),
        ]);
        assert_eq!(uses(&cs, "Web", "Models"), ["User Models/User.cs"]);
        // A name two files define ties nothing, and a mention never crosses languages.
        let both = index(&[("a/User.cs", "public class User { }\n"), ("b/User.cs", "public class User { }\n"), ("c/Page.cs", "public class Page { User u; }\n"), ("d/User.java", "public class User { }\n"), ("e/Page.java", "class Page { Clock c; }\n"), ("f/Clock.cs", "public class Clock { }\n")]);
        assert!(uses(&both, "c", "a").is_empty() && uses(&both, "c", "b").is_empty() && uses(&both, "e", "f").is_empty());
        // Java: a class by its import, and one of the same package by its name alone.
        let java = index(&[
            ("src/app/model/User.java", "package app.model;\npublic class User { }\n"),
            ("src/app/model/Team.java", "package app.model;\npublic class Team { User lead; }\n"),
            ("src/app/web/Page.java", "package app.web;\nimport app.model.User;\npublic class Page { User current; }\n"),
        ]);
        assert_eq!(uses(&java, "src/app/web", "src/app/model"), ["User src/app/model/User.java"]);
        assert_eq!(uses(&java, "src/app/model/Team.java", "src/app/model/User.java"), ["User src/app/model/User.java"]);
    }

    #[test]
    fn the_map_says_what_each_file_defines_and_leans_on() {
        let got: Vec<String> = project().map().iter().map(|f| format!("{} {:?} <- {:?} ({} users)", f.path, f.names, f.takes, f.users)).collect();
        assert_eq!(
            got,
            [
                "src/format.ts [\"title\", \"date\"] <- [] (1 users)",
                "src/reset.ts [\"reset\"] <- [\"src/store.ts\"] (0 users)",
                "src/store.ts [\"Item\", \"load\", \"save\"] <- [] (2 users)",
                "src/ui/panel.ts [\"Panel\"] <- [\"src/store.ts\", \"src/format.ts\"] (0 users)",
            ]
        );
    }

    #[test]
    fn changed_code_no_test_reaches_is_named() {
        let i = index(&[
            ("src/store.ts", STORE),
            ("src/format.ts", FORMAT),
            ("src/reset.ts", OTHER),
            ("src/store.test.ts", "import { load } from \"./store\";\ntest(\"loads\", () => load(\".\"));\n"),
            ("tests/titles.py", "# checks title() by hand\n"),
            ("notes.lua", "x = 1\n"),
        ]);
        assert!(is_test("src/store.test.ts") && is_test("tests/a.py") && is_test("pkg/x_test.go") && is_test("a/test_x.py") && is_test("web/x.spec.ts"));
        assert!(!is_test("src/store.ts") && !is_test("src/contest.ts") && !is_test("latest/x.ts"));
        // The store is imported by a test; format.ts is only named in one; reset.ts is neither.
        let changed = s(&["src/store.ts", "src/format.ts", "src/reset.ts", "src/store.test.ts", "notes.lua", "gone.ts"]);
        assert_eq!(i.untested(&changed), Some(vec!["src/reset.ts"]));
        // A project without tests: nothing to say file by file.
        assert_eq!(project().untested(&s(&["src/store.ts"])), None);
    }
}
