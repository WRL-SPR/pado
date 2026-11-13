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
        None => vec![],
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
    // `module::{self}` is the module itself, under its own name.
    if segs.last() == Some(&"self") {
        segs.pop();
    }
    let Some(name) = segs.pop().filter(|n| is_name(n)) else { return };
    let local = alias.unwrap_or(name);
    // The module the name is in: the nearest part of the path that names one.
    let Some(module) = segs.iter().rev().find(|s| !matches!(**s, "crate" | "super" | "self")) else { return };
    if is_name(local) {
        out.push(Import { local: local.to_string(), name: name.to_string(), from: Source::Module(module.to_string()) });
    }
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
                row("Score", "Score", m("scoring")),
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
    fn a_half_typed_import_is_not_a_crash() {
        assert!(of("a.ts", "import { A, \n").is_empty());
        assert!(of("a.rs", "use crate::{a::{B, \n").is_empty());
        assert_eq!(of("a.rs", "use crate::a::{B, };\nuse ;\nuse x::*;\n").len(), 1);
        assert!(of("a.py", "from x import (\n").is_empty());
        assert!(of("a.css", "import x from './y'").is_empty());
    }
}
