//! Which names a file brings in, and from where. When several files define `get` or `State`, the
//! one this file imports is the one its code means; the others are noise to a model.
//!
//! Read from the text line by line, not from a syntax tree: it runs on every question, on a file
//! that is being typed in and often doesn't parse.
use crate::symbols::Lang;

/// Where an imported name comes from, as far as the import says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A file, from the indexed folder, without its extension (`src/agents/board`).
    Path(String),
    /// The end of such a path (`agents/board`): Python's dotted modules, whose root isn't known.
    Suffix(String),
    /// A Rust module by its name (`board`): `board.rs` or `board/mod.rs`, wherever it is.
    Module(String),
    /// A Go package by its import path (`example.com/app/internal/store`): the files of the folder
    /// that path ends with.
    Package(String),
    /// The root of the Rust crate (`crate::Name`): its `lib.rs` or `main.rs`, or whatever those
    /// re-export it from.
    Crate,
}

impl Source {
    /// Whether `path` is the file this names.
    pub fn is(&self, path: &str) -> bool {
        let bare = path.rsplit_once('.').map_or(path, |(p, _)| p);
        let ends = |whole: &str, end: &str| whole == end || whole.strip_suffix(end).is_some_and(|rest| rest.ends_with('/'));
        match self {
            Source::Path(p) => bare == p || bare.strip_suffix("/index") == Some(p),
            Source::Suffix(s) => ends(bare, s) || bare.strip_suffix("/__init__").is_some_and(|b| ends(b, s)),
            Source::Module(m) => ends(bare, m) || bare.strip_suffix("/mod").is_some_and(|b| ends(b, m)),
            Source::Crate => ends(bare, "lib") || ends(bare, "main"),
            Source::Package(import) => path.rsplit_once('/').is_some_and(|(dir, _)| ends(import, dir)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    /// The name as this file uses it.
    pub local: String,
    /// The name as it is defined (`A` in `A as B`); "*" when a whole module is brought in under `local`.
    pub name: String,
    pub from: Source,
}

/// The imports of a file. What can't be traced to a file of the project (packages, path aliases)
/// is left out: it says nothing about which definition is meant.
pub fn of(path: &str, text: &str) -> Vec<Import> {
    match Lang::of(path) {
        Some(Lang::Rust) => rust(text),
        Some(Lang::TypeScript | Lang::Tsx) => script(path, text),
        Some(Lang::Python) => python(text),
        Some(Lang::Go) => go(text),
        Some(Lang::Java | Lang::Kotlin) => dotted(text),
        Some(Lang::C | Lang::Cpp) => includes(path, text),
        Some(Lang::Php) => php(text),
        Some(Lang::Ruby) => ruby(path, text),
        // C# and Swift name namespaces and modules, not files; work.rs ties their files by the
        // names they mention instead.
        Some(Lang::CSharp | Lang::Swift) | None => vec![],
    }
}

/// A statement that starts on line `i` and ends where `done` says, joined into one line. Imports
/// are short; one that hasn't ended in 40 lines is being typed.
fn statement(lines: &[&str], i: usize, done: impl Fn(&str) -> bool) -> Option<String> {
    let mut all = String::new();
    for line in lines.iter().skip(i).take(40) {
        all.push_str(line.trim());
        all.push(' ');
        if done(line) {
            return Some(all);
        }
    }
    None
}

fn is_name(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
}

/// `A as B` → (A, B); `A` → (A, A).
fn renamed(part: &str) -> Option<(&str, &str)> {
    let part = part.trim();
    let (name, local) = part.split_once(" as ").map_or((part, part), |(a, b)| (a.trim(), b.trim()));
    (is_name(name) && is_name(local)).then_some((name, local))
}

fn script(path: &str, text: &str) -> Vec<Import> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = vec![];
    for (i, line) in lines.iter().enumerate() {
        let Some(rest) = line.trim_start().strip_prefix("import") else { continue };
        if !rest.starts_with([' ', '{', '*']) {
            continue;
        }
        let Some(all) = statement(&lines, i, |l| l.contains(" from ") || l.trim_start().starts_with("from ") || l.contains(';')) else { continue };
        let Some((clause, spec)) = all["import".len()..].rsplit_once(" from ") else { continue };
        let Some(spec) = spec.trim().trim_end_matches(';').trim().strip_prefix(['"', '\'']).and_then(|s| s.strip_suffix(['"', '\''])) else { continue };
        let Some(from) = relative(path, spec) else { continue };
        let clause = clause.trim().strip_prefix("type ").unwrap_or(clause.trim());
        let (plain, braces) = match clause.split_once('{') {
            Some((a, b)) => (a, b.split('}').next().unwrap_or("")),
            None => (clause, ""),
        };
        for part in plain.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            if let Some(local) = part.strip_prefix("* as ").map(str::trim).filter(|l| is_name(l)) {
                out.push(Import { local: local.to_string(), name: "*".to_string(), from: from.clone() });
            } else if is_name(part) {
                // A default export has no name of its own to look up; the local one is the best guess.
                out.push(Import { local: part.to_string(), name: part.to_string(), from: from.clone() });
            }
        }
        for part in braces.split(',') {
            let part = part.trim();
            if let Some((name, local)) = renamed(part.strip_prefix("type ").unwrap_or(part)) {
                out.push(Import { local: local.to_string(), name: name.to_string(), from: from.clone() });
            }
        }
    }
    out
}

/// `./board` seen from `src/agents/x.ts` is `src/agents/board`. Not relative: not a file we can name.
fn relative(path: &str, spec: &str) -> Option<Source> {
    if !spec.starts_with('.') {
        return None;
    }
    let mut parts: Vec<&str> = path.split('/').collect();
    parts.pop();
    for seg in spec.split('/') {
        match seg {
            "." | "" => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    let mut joined = parts.join("/");
    for ext in [".js", ".jsx", ".ts", ".tsx", ".mjs", ".cjs"] {
        if let Some(bare) = joined.strip_suffix(ext) {
            joined = bare.to_string();
            break;
        }
    }
    Some(Source::Path(joined))
}

fn rust(text: &str) -> Vec<Import> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = vec![];
    for (i, line) in lines.iter().enumerate() {
        let start = line.trim_start();
        let start = start.strip_prefix("pub(crate) ").or_else(|| start.strip_prefix("pub ")).unwrap_or(start);
        if !start.starts_with("use ") {
            continue;
        }
        let Some(all) = statement(&lines, i, |l| l.contains(';')) else { continue };
        let Some(tree) = all.split(';').next().and_then(|s| s.split_once("use ")).map(|(_, t)| t) else { continue };
        use_tree(tree, &mut vec![], &mut out);
    }
    out
}

/// One `use` tree under the path so far: `a::b::{C, d::E as F}` gives C from b and F from d.
fn use_tree(tree: &str, path: &mut Vec<String>, out: &mut Vec<Import>) {
    let tree = tree.trim();
    if let Some(open) = tree.find('{') {
        let before = path.len();
        path.extend(tree[..open].split("::").map(str::trim).filter(|s| !s.is_empty()).map(String::from));
        let inner = tree[open + 1..].rsplit_once('}').map_or(&tree[open + 1..], |(a, _)| a);
        // Commas inside nested braces belong to the nested tree.
        let (mut depth, mut from) = (0, 0);
        for (i, c) in inner.char_indices().chain([(inner.len(), ',')]) {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                ',' if depth == 0 => {
                    use_tree(&inner[from..i], path, out);
                    from = i + 1;
                }
                _ => {}
            }
        }
        path.truncate(before);
        return;
    }
    let (full, alias) = tree.split_once(" as ").map_or((tree, None), |(a, b)| (a.trim(), Some(b.trim())));
    let mut segs: Vec<&str> = path.iter().map(String::as_str).chain(full.split("::").map(str::trim)).filter(|s| !s.is_empty()).collect();
    // An empty place in a list (`{B, }`, or one still being typed) names nothing.
    if full.is_empty() {
        return;
    }
    // `module::{self}` is the module itself, under its own name.
    let whole = segs.last() == Some(&"self");
    if whole {
        segs.pop();
    }
    let Some(name) = segs.pop().filter(|n| is_name(n)) else { return };
    let local = alias.unwrap_or(name);
    if whole {
        if is_name(local) && !matches!(name, "crate" | "super") {
            out.push(Import { local: local.to_string(), name: "*".to_string(), from: Source::Module(name.to_string()) });
        }
        return;
    }
    // The module the name is in: the nearest part of the path that names one.
    let from = match segs.iter().rev().find(|s| !matches!(**s, "crate" | "super" | "self")) {
        Some(module) => Source::Module(module.to_string()),
        None if segs.first() == Some(&"crate") => Source::Crate,
        None => return,
    };
    if is_name(local) {
        out.push(Import { local: local.to_string(), name: name.to_string(), from });
    }
}

/// The text between the first pair of double quotes.
fn quoted(line: &str) -> Option<&str> {
    line.split_once('"').and_then(|(_, rest)| rest.split_once('"')).map(|(inner, _)| inner)
}

/// Go: `import "a/b"`, `import x "a/b"` and the same inside `import ( … )`. A package is brought
/// in whole, under its last part or the name given.
fn go(text: &str) -> Vec<Import> {
    let mut out = vec![];
    let mut block = false;
    for line in text.lines().map(str::trim) {
        let spec = if block {
            if line.starts_with(')') {
                block = false;
                continue;
            }
            line
        } else if let Some(rest) = line.strip_prefix("import") {
            if rest.trim_start().starts_with('(') {
                block = true;
                continue;
            }
            rest
        } else {
            continue;
        };
        let Some(path) = quoted(spec).filter(|p| p.contains('/')) else { continue };
        let alias = spec.split('"').next().unwrap_or("").trim();
        let local = if alias.is_empty() { path.rsplit('/').next().unwrap_or(path) } else { alias };
        if is_name(local) && local != "_" {
            out.push(Import { local: local.to_string(), name: "*".to_string(), from: Source::Package(path.to_string()) });
        }
    }
    out
}

/// Java and Kotlin: `import a.b.C;`, `import static a.b.C.member;`, `import a.b.C as D`. The file
/// is taken to be named after the class, as both languages have it by habit.
fn dotted(text: &str) -> Vec<Import> {
    let mut out = vec![];
    for line in text.lines().map(str::trim) {
        let Some(rest) = line.strip_prefix("import ") else { continue };
        let (rest, is_static) = rest.strip_prefix("static ").map_or((rest, false), |r| (r, true));
        let rest = rest.trim_end_matches(';').trim();
        let (full, alias) = rest.split_once(" as ").map_or((rest, None), |(a, b)| (a.trim(), Some(b.trim())));
        let segs: Vec<&str> = full.split('.').collect();
        let Some(name) = segs.last().copied().filter(|n| is_name(n)) else { continue };
        // A static member is in the class before it.
        let file = if is_static { &segs[..segs.len() - 1] } else { &segs[..] };
        let local = alias.unwrap_or(name);
        if file.len() >= 2 && is_name(local) {
            out.push(Import { local: local.to_string(), name: name.to_string(), from: Source::Suffix(file.join("/")) });
        }
    }
    out
}

/// C and C++: `#include "x/y.h"` brings in that header, and with it what the file beside it
/// defines. `<system>` headers aren't the project's.
fn includes(path: &str, text: &str) -> Vec<Import> {
    let mut out = vec![];
    for line in text.lines().map(str::trim_start) {
        let Some(rest) = line.strip_prefix('#').map(str::trim_start).and_then(|l| l.strip_prefix("include")) else { continue };
        let Some(spec) = quoted(rest) else { continue };
        let bare = spec.rsplit_once('.').map_or(spec, |(b, _)| b);
        let stem = bare.rsplit('/').next().unwrap_or(bare);
        // Beside the including file when it says so, anywhere the path ends that way otherwise.
        let from = match relative(path, &format!("./{bare}")) {
            Some(Source::Path(p)) if spec.starts_with('.') => Source::Path(p),
            _ => Source::Suffix(bare.trim_start_matches("./").to_string()),
        };
        if is_name(stem) {
            out.push(Import { local: stem.to_string(), name: "*".to_string(), from });
        }
    }
    out
}

/// PHP: `use A\B\C;`, `use A\B\C as D;`, `use function A\b\f;` and `use A\B\{C, D};` at the top
/// of a file. A `use` inside a class brings in a trait and is indented, so it isn't taken here.
fn php(text: &str) -> Vec<Import> {
    let mut out = vec![];
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("use ") else { continue };
        let rest = rest.trim_end().trim_end_matches(';');
        let rest = rest.strip_prefix("function ").or_else(|| rest.strip_prefix("const ")).unwrap_or(rest);
        let (base, names) = match rest.split_once('{') {
            Some((base, group)) => (base.trim().trim_end_matches('\\'), group.trim_end_matches('}').to_string()),
            None => ("", rest.to_string()),
        };
        for part in names.split(',') {
            let (full, alias) = part.trim().split_once(" as ").map_or((part.trim(), None), |(a, b)| (a.trim(), Some(b.trim())));
            let whole = if base.is_empty() { full.to_string() } else { format!("{base}\\{full}") };
            let segs: Vec<&str> = whole.trim_start_matches('\\').split('\\').collect();
            let Some(name) = segs.last().copied().filter(|n| is_name(n)) else { continue };
            let local = alias.unwrap_or(name);
            if is_name(local) {
                out.push(Import { local: local.to_string(), name: name.to_string(), from: Source::Suffix(segs.join("/")) });
            }
        }
    }
    out
}

/// Ruby: `require_relative "x/y"` is a file beside this one. A plain `require` goes by the load
/// path, which isn't known here.
fn ruby(path: &str, text: &str) -> Vec<Import> {
    let mut out = vec![];
    for line in text.lines().map(str::trim) {
        let Some(rest) = line.strip_prefix("require_relative") else { continue };
        let Some(spec) = rest.split(['"', '\'']).nth(1) else { continue };
        let spec = spec.strip_suffix(".rb").unwrap_or(spec);
        let stem = spec.rsplit('/').next().unwrap_or(spec);
        let Some(from) = relative(path, &if spec.starts_with('.') { spec.to_string() } else { format!("./{spec}") }) else { continue };
        if is_name(stem) {
            out.push(Import { local: stem.to_string(), name: "*".to_string(), from });
        }
    }
    out
}

fn python(text: &str) -> Vec<Import> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = vec![];
    for (i, line) in lines.iter().enumerate() {
        if !line.starts_with("from ") {
            continue;
        }
        let open = line.contains('(');
        let Some(all) = statement(&lines, i, |l| !open || l.contains(')')) else { continue };
        let Some((module, names)) = all["from ".len()..].split_once(" import ") else { continue };
        let module = module.trim().trim_start_matches('.').replace('.', "/");
        if module.is_empty() {
            continue;
        }
        for part in names.replace(['(', ')'], " ").split(',') {
            if let Some((name, local)) = renamed(part) {
                out.push(Import { local: local.to_string(), name: name.to_string(), from: Source::Suffix(module.clone()) });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn got(path: &str, text: &str) -> Vec<(String, String, Source)> {
        of(path, text).into_iter().map(|i| (i.local, i.name, i.from)).collect()
    }

    fn row(local: &str, name: &str, from: Source) -> (String, String, Source) {
        (local.to_string(), name.to_string(), from)
    }

    #[test]
    fn typescript_imports_name_their_file() {
        let text = "import React from \"react\";\nimport { type Board, judge as verdict } from \"./boardLogic\";\nimport * as ipc from '../lib/ipc.js';\nimport type {\n  Flow,\n} from \"./flow\";\nimport Panel, { Row } from \"./Panel\";\nimport \"./side.css\";\n";
        let board = Source::Path("src/agents/boardLogic".into());
        assert_eq!(
            got("src/agents/board.ts", text),
            [
                row("Board", "Board", board.clone()),
                row("verdict", "judge", board.clone()),
                row("ipc", "*", Source::Path("src/lib/ipc".into())),
                row("Flow", "Flow", Source::Path("src/agents/flow".into())),
                row("Panel", "Panel", Source::Path("src/agents/Panel".into())),
                row("Row", "Row", Source::Path("src/agents/Panel".into())),
            ]
        );
        assert!(board.is("src/agents/boardLogic.ts") && board.is("src/agents/boardLogic/index.tsx"));
        assert!(!board.is("src/other/boardLogic.ts") && !board.is("src/agents/boardLogic.test.ts"));
    }

    #[test]
    fn rust_uses_name_their_module() {
        let text = "use std::collections::HashMap;\nuse crate::board::{Board, rules::{judge, Verdict as V}, Item};\npub use super::flow::Flow;\nuse crate::scoring::{self, Score};\nuse crate::Thing;\n";
        let m = |s: &str| Source::Module(s.into());
        assert_eq!(
            got("src/lib.rs", text),
            [
                row("HashMap", "HashMap", m("collections")),
                row("Board", "Board", m("board")),
                row("judge", "judge", m("rules")),
                row("V", "Verdict", m("rules")),
                row("Item", "Item", m("board")),
                row("Flow", "Flow", m("flow")),
                // `scoring` itself and `Thing` come from the crate root, which names no file.
                // The module itself, then a name from the crate's root.
                row("scoring", "*", m("scoring")),
                row("Score", "Score", m("scoring")),
                row("Thing", "Thing", Source::Crate),
            ]
        );
        assert!(m("board").is("src-tauri/src/board.rs") && m("board").is("crates/x/src/board/mod.rs"));
        assert!(!m("board").is("src/workboard.rs") && !m("board").is("src/board/rules.rs"));
    }

    #[test]
    fn python_imports_name_the_end_of_a_path() {
        let text = "import os\nfrom .models import Item as Row, Board\nfrom app.rules import (\n    judge,\n    stages,\n)\nfrom . import x\n";
        let s = |p: &str| Source::Suffix(p.into());
        assert_eq!(got("app/views.py", text), [row("Row", "Item", s("models")), row("Board", "Board", s("models")), row("judge", "judge", s("app/rules")), row("stages", "stages", s("app/rules"))]);
        assert!(s("app/rules").is("src/app/rules.py") && s("app/rules").is("app/rules/__init__.py") && !s("app/rules").is("webapp/rules.py"));
    }

    #[test]
    fn other_languages_name_what_they_bring_in_their_own_way() {
        let rows = |path: &str, text: &str| of(path, text).into_iter().map(|i| format!("{} {} {:?}", i.local, i.name, i.from)).collect::<Vec<_>>();
        let go = "package main\n\nimport (\n\t\"fmt\"\n\t\"example.com/app/internal/store\"\n\tst \"example.com/app/state\"\n\t_ \"example.com/app/side\"\n)\nimport \"example.com/app/util\"\n";
        assert_eq!(rows("cmd/main.go", go), ["store * Package(\"example.com/app/internal/store\")", "st * Package(\"example.com/app/state\")", "util * Package(\"example.com/app/util\")"]);
        let pkg = Source::Package("example.com/app/internal/store".into());
        assert!(pkg.is("internal/store/db.go") && pkg.is("app/internal/store/db.go") && !pkg.is("internal/other/db.go") && !pkg.is("db.go"));
        let java = "package app;\nimport java.util.List;\nimport app.model.User;\nimport static app.util.Text.trim;\nimport app.model.*;\n";
        assert_eq!(rows("src/app/Main.java", java), ["List List Suffix(\"java/util/List\")", "User User Suffix(\"app/model/User\")", "trim trim Suffix(\"app/util/Text\")"]);
        assert!(Source::Suffix("app/model/User".into()).is("src/main/java/app/model/User.java"));
        assert_eq!(rows("src/Main.kt", "import app.model.User as U\n"), ["U User Suffix(\"app/model/User\")"]);
        let c = "#include <stdio.h>\n#include \"store.h\"\n  #  include \"util/text.h\"\n#include \"../base.h\"\n";
        assert_eq!(rows("src/app/main.c", c), ["store * Suffix(\"store\")", "text * Suffix(\"util/text\")", "base * Path(\"src/base\")"]);
        assert!(Source::Suffix("store".into()).is("src/app/store.h") && Source::Suffix("store".into()).is("src/app/store.c"));
        let php = "<?php\nuse App\\Models\\User;\nuse App\\Support\\{Text, Clock as C};\nuse function App\\helpers\\slug;\nclass A {\n    use Loggable;\n}\n";
        assert_eq!(rows("src/Http/A.php", php), ["User User Suffix(\"App/Models/User\")", "Text Text Suffix(\"App/Support/Text\")", "C Clock Suffix(\"App/Support/Clock\")", "slug slug Suffix(\"App/helpers/slug\")"]);
        let ruby = "require \"json\"\nrequire_relative \"store\"\nrequire_relative '../lib/text.rb'\n";
        assert_eq!(rows("app/models/user.rb", ruby), ["store * Path(\"app/models/store\")", "text * Path(\"app/lib/text\")"]);
        assert!(of("A.cs", "using System.Text;\n").is_empty() && of("A.swift", "import Foundation\n").is_empty());
    }

    #[test]
    fn a_half_typed_import_is_not_a_crash() {
        assert!(of("a.ts", "import { A, \n").is_empty());
        assert!(of("a.rs", "use crate::{a::{B, \n").is_empty());
        assert_eq!(of("a.rs", "use crate::a::{B, };\nuse ;\nuse x::*;\n").len(), 1);
        assert!(of("a.py", "from x import (\n").is_empty());
        assert!(of("a.css", "import x from './y'").is_empty());
    }
}
