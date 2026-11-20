//! Rust adaptation of CBM pass_calls' staged resolution: imports, same file, then unique name.
//! Edges retain their strategy. Unknown receivers and ambiguous targets never become facts.
use crate::{Index, Lang, imports};
use std::collections::{HashMap, HashSet, VecDeque};
use tree_sitter::Node;

#[derive(Clone, Debug)]
pub struct Edge {
    pub from: String,
    pub to: String,
    pub path: String,
    pub line: u32,
    pub strategy: &'static str,
}
#[derive(Default)]
pub struct Graph {
    pub edges: Vec<Edge>,
    outgoing: HashMap<String, Vec<usize>>,
    incoming: HashMap<String, Vec<usize>>,
    pub unresolved: usize,
}

fn spelling<'a>(node: Node, text: &'a str) -> &'a str {
    node.utf8_text(text.as_bytes()).unwrap_or("")
}
fn plain(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'$')
}
fn target(node: Node, text: &str) -> Option<(String, Option<String>)> {
    let function = match node.kind() {
        "call" | "call_expression" | "invocation_expression" | "function_call_expression" => {
            node.child_by_field_name("function")
        }
        "method_invocation" => {
            let name = spelling(node.child_by_field_name("name")?, text);
            let receiver = node
                .child_by_field_name("object")
                .map(|n| spelling(n, text));
            return (plain(name) && receiver.is_none_or(plain))
                .then(|| (name.into(), receiver.map(str::to_string)));
        }
        _ => None,
    }?;
    let expr = spelling(function, text);
    if plain(expr) {
        return Some((expr.into(), None));
    }
    let (receiver, name) = expr.rsplit_once("::").or_else(|| expr.rsplit_once('.'))?;
    (plain(receiver) && plain(name)).then(|| (name.into(), Some(receiver.into())))
}

fn sites(root: Node, text: &str) -> Vec<(u32, String, Option<String>)> {
    let mut out = vec![];
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if let Some((name, receiver)) = target(node, text) {
            out.push((node.start_position().row as u32, name, receiver));
        }
        let mut cursor = node.walk();
        stack.extend(node.named_children(&mut cursor));
    }
    out.sort();
    out
}

fn key(path: &str, s: &crate::Symbol) -> String {
    format!(
        "{path}::{}{}",
        s.parent
            .as_ref()
            .map(|p| format!("{p}."))
            .unwrap_or_default(),
        s.name
    )
}

impl Graph {
    /// A bounded neighborhood for the editor's graph view; edges keep their evidence labels.
    pub fn view(
        &self,
        index: &Index,
        focus: &str,
        path: &str,
        direction: &str,
        depth: usize,
    ) -> serde_json::Value {
        let mut roots = if focus.is_empty() {
            let mut nodes: Vec<_> = self
                .outgoing
                .keys()
                .chain(self.incoming.keys())
                .filter(|k| path.is_empty() || k.starts_with(&format!("{path}::")))
                .cloned()
                .collect();
            nodes.sort_by(|a, b| {
                let degree = |n: &String| {
                    self.outgoing.get(n).map_or(0, Vec::len)
                        + self.incoming.get(n).map_or(0, Vec::len)
                };
                degree(b).cmp(&degree(a)).then(a.cmp(b))
            });
            nodes.dedup();
            nodes.truncate(12);
            nodes
        } else {
            self.matching(focus)
        };
        roots.truncate(12);
        let mut seen: HashSet<String> = roots.iter().cloned().collect();
        let mut queue: VecDeque<_> = roots.into_iter().map(|n| (n, 0usize)).collect();
        let mut edge_ids = HashSet::new();
        let mut limited = false;
        while let Some((node, d)) = queue.pop_front() {
            if d >= depth {
                continue;
            }
            let out = if direction != "incoming" {
                self.outgoing.get(&node)
            } else {
                None
            };
            let inc = if direction != "outgoing" {
                self.incoming.get(&node)
            } else {
                None
            };
            for id in out.into_iter().flatten().chain(inc.into_iter().flatten()) {
                if edge_ids.len() >= 120 {
                    limited = true;
                    break;
                }
                let edge = &self.edges[*id];
                let neighbor = if edge.from == node {
                    &edge.to
                } else {
                    &edge.from
                };
                if !seen.contains(neighbor) {
                    if seen.len() >= 60 {
                        limited = true;
                        continue;
                    }
                    seen.insert(neighbor.clone());
                    queue.push_back((neighbor.clone(), d + 1));
                }
                edge_ids.insert(*id);
            }
        }
        let mut symbols = HashMap::new();
        for (_, file) in index.all() {
            for symbol in &file.symbols {
                symbols.insert(key(&file.path, symbol), symbol);
            }
        }
        let mut names: Vec<_> = seen.into_iter().collect();
        names.sort();
        let nodes: Vec<_> = names.iter().map(|id| {
            let (path,label) = id.rsplit_once("::").unwrap_or((id,id));
            let symbol = symbols.get(id);
            serde_json::json!({"id":id,"path":path,"label":label,"line":symbol.map_or(1,|s|s.line+1),"kind":symbol.map_or("module",|s|s.kind),"signature":symbol.map(|s|s.signature.chars().take(240).collect::<String>()),"degree":self.outgoing.get(id).map_or(0,Vec::len)+self.incoming.get(id).map_or(0,Vec::len)})
        }).collect();
        let mut ids: Vec<_> = edge_ids.into_iter().collect();
        ids.sort();
        let edges: Vec<_> = ids
            .iter()
            .map(|i| {
                let e = &self.edges[*i];
                serde_json::json!({"from":e.from,"to":e.to,"line":e.line+1,"strategy":e.strategy})
            })
            .collect();
        serde_json::json!({"nodes":nodes,"edges":edges,"unresolved":self.unresolved,"limited":limited,"total_edges":self.edges.len()})
    }

    pub fn build(index: &Index) -> Self {
        let mut graph = Self::default();
        for (_, file) in index.all() {
            let Some(lang) = Lang::of(&file.path) else {
                continue;
            };
            let mut parser = tree_sitter::Parser::new();
            if parser.set_language(&lang.grammar()).is_err() {
                continue;
            }
            let text = file.text();
            let Some(tree) = parser.parse(text.as_ref(), None) else {
                continue;
            };
            let imports = imports::of(&file.path, &text);
            let lines = crate::Lines::new(&text);
            for (line, name, receiver) in sites(tree.root_node(), &text) {
                let owner = file
                    .symbols
                    .iter()
                    .filter(|s| {
                        matches!(s.kind, "function" | "method") && s.line <= line && line <= s.end
                    })
                    .min_by_key(|s| s.end - s.line);
                let mut strategy = "";
                let mut candidates = vec![];
                // Imported aliases and module aliases take priority over a global same-name hit.
                for imp in &imports {
                    let imported = match &receiver {
                        None => imp.local == name && imp.name != "*",
                        Some(r) => imp.local == *r && imp.name == "*",
                    };
                    if imported {
                        let wanted = if receiver.is_some() { &name } else { &imp.name };
                        candidates.extend(
                            index
                                .definitions(wanted)
                                .into_iter()
                                .filter(|(p, s)| imp.from.is(p) && s.parent.is_none())
                                .map(|(p, s)| key(p, s)),
                        );
                        strategy = "import";
                    }
                }
                if candidates.is_empty() && receiver.is_none() {
                    candidates.extend(
                        file.symbols
                            .iter()
                            .filter(|s| s.name == name && s.parent.is_none())
                            .map(|s| key(&file.path, s)),
                    );
                    strategy = "same-file";
                }
                if candidates.is_empty()
                    && receiver.is_none()
                    && !imports.iter().any(|i| i.local == name)
                {
                    candidates.extend(
                        index
                            .definitions(&name)
                            .into_iter()
                            .filter(|(p, s)| Lang::of(p) == Some(lang) && s.parent.is_none())
                            .map(|(p, s)| key(p, s)),
                    );
                    strategy = "unique-name (candidate)";
                }
                if candidates.is_empty()
                    && let Some(r) = &receiver
                {
                    // Only explicit module/type paths, not `value.method()` whose type is unknown.
                    let static_path = lang == Lang::Rust
                        && lines
                            .slice(line as usize, line as usize + 1)
                            .contains(&format!("{r}::{name}"));
                    if static_path {
                        candidates.extend(
                            index
                                .definitions(&name)
                                .into_iter()
                                .filter(|(p, s)| {
                                    Lang::of(p) == Some(lang)
                                        && (s.parent.as_deref() == Some(r)
                                            || imports::Source::Module(r.clone()).is(p))
                                })
                                .map(|(p, s)| key(p, s)),
                        );
                        strategy = "static-path (candidate)";
                    }
                }
                candidates.sort();
                candidates.dedup();
                if candidates.len() != 1 {
                    graph.unresolved += 1;
                    continue;
                }
                let from = owner
                    .map(|s| key(&file.path, s))
                    .unwrap_or_else(|| format!("{}::<module>", file.path));
                graph.edges.push(Edge {
                    from,
                    to: candidates.remove(0),
                    path: file.path.clone(),
                    line,
                    strategy,
                });
            }
        }
        graph
            .edges
            .sort_by(|a, b| (&a.from, &a.to, a.line).cmp(&(&b.from, &b.to, b.line)));
        for (i, e) in graph.edges.iter().enumerate() {
            graph.outgoing.entry(e.from.clone()).or_default().push(i);
            graph.incoming.entry(e.to.clone()).or_default().push(i);
        }
        graph
    }

    /// The nodes a name stands for: a function of that name, a method of that name whatever
    /// type it is on, every method of a type of that name, or `Type.method` in full. A node is
    /// named `path::function` or `path::Type.method`.
    pub fn matching(&self, name: &str) -> Vec<String> {
        let mut names: Vec<_> = self
            .outgoing
            .keys()
            .chain(self.incoming.keys())
            .filter(|k| {
                let last = k.rsplit("::").next().unwrap_or(k);
                *k == name || last == name || last.split_once('.').is_some_and(|(owner, method)| owner == name || method == name)
            })
            .cloned()
            .collect();
        names.sort();
        names.dedup();
        names
    }

    pub fn calls(&self, name: &str, incoming: bool) -> Vec<&Edge> {
        let map = if incoming {
            &self.incoming
        } else {
            &self.outgoing
        };
        let mut rows = vec![];
        for key in self.matching(name) {
            rows.extend(map.get(&key).into_iter().flatten().map(|i| &self.edges[*i]));
        }
        rows
    }

    /// Bounded multi-source BFS: shortest directed call path, never a recursive unbounded walk.
    pub fn trace(&self, from: &str, to: &str, depth: usize) -> (Option<Vec<&Edge>>, bool) {
        let starts = self.matching(from);
        let targets: HashSet<_> = self.matching(to).into_iter().collect();
        let mut queue: VecDeque<_> = starts
            .into_iter()
            .map(|s| (s, Vec::<usize>::new()))
            .collect();
        let mut seen = HashSet::new();
        let mut limited = false;
        while let Some((node, path)) = queue.pop_front() {
            if !seen.insert(node.clone()) {
                continue;
            }
            if seen.len() > 10000 {
                return (None, true);
            }
            if targets.contains(&node) {
                return (
                    Some(path.iter().map(|i| &self.edges[*i]).collect()),
                    limited,
                );
            }
            let next = self.outgoing.get(&node).map(Vec::as_slice).unwrap_or(&[]);
            if path.len() >= depth {
                limited |= !next.is_empty();
                continue;
            }
            for i in next {
                if !seen.contains(&self.edges[*i].to) {
                    let mut path = path.clone();
                    path.push(*i);
                    queue.push_back((self.edges[*i].to.clone(), path));
                }
                if queue.len() > 10000 {
                    return (None, true);
                }
            }
        }
        (None, limited)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A type's name finds its methods, a method's name finds it on whatever type, and the full
    /// `Type.method` still finds the one.
    #[test]
    fn a_name_finds_functions_methods_and_a_types_methods() {
        let mut index = Index::default();
        index.update("keys.rs", "pub struct Keystroke;
impl Keystroke {
    pub fn parse(text: &str) -> Keystroke { helper(); Keystroke }
    pub fn unparse(&self) -> String { helper(); String::new() }
}
pub fn helper() {}
pub fn parse() { helper(); }
");
        let graph = Graph::build(&index);
        assert_eq!(graph.matching("Keystroke"), ["keys.rs::Keystroke.parse", "keys.rs::Keystroke.unparse"]);
        assert_eq!(graph.matching("parse"), ["keys.rs::Keystroke.parse", "keys.rs::parse"]);
        assert_eq!(graph.matching("Keystroke.parse"), ["keys.rs::Keystroke.parse"]);
        assert_eq!(graph.matching("helper"), ["keys.rs::helper"]);
        assert!(graph.matching("Key").is_empty() && graph.matching("stroke").is_empty());
    }

    #[test]
    fn typescript_import_aliases_and_rust_module_calls_keep_their_evidence() {
        let mut index = Index::default();
        index.update(
            "calc.ts",
            "export function add(a: number,b: number) { return a+b; }",
        );
        index.update(
            "app.ts",
            "import { add as sum } from './calc';\nexport function start() { return sum(1,2); }",
        );
        index.update("math.rs", "pub fn plus() {}\n");
        index.update("lib.rs", "mod math;\nfn begin() { math::plus(); }\n");
        let graph = Graph::build(&index);
        assert_eq!(graph.calls("add", true)[0].from, "app.ts::start");
        assert_eq!(graph.calls("add", true)[0].strategy, "import");
        assert_eq!(graph.calls("plus", true)[0].from, "lib.rs::begin");
        assert!(graph.calls("plus", true)[0].strategy.contains("candidate"));
        let view = graph.view(&index, "start", "", "outgoing", 1);
        assert_eq!(view["nodes"].as_array().unwrap().len(), 2);
        assert_eq!(view["edges"].as_array().unwrap().len(), 1);
        assert!(
            view["edges"][0]["strategy"]
                .as_str()
                .unwrap()
                .contains("import")
        );
    }

    #[test]
    fn aliases_comments_ambiguous_names_and_cycles_are_not_confused() {
        let mut index = Index::default();
        index.update(
            "a.py",
            "def leaf():\n    return 1\n\ndef middle():\n    return leaf()\n",
        );
        index.update("other.py", "def leaf():\n    return 2\n");
        index.update("app.py", "from a import middle as run\n\ndef start():\n    # leaf()\n    text = 'leaf()'\n    return run()\n\ndef unknown(value):\n    value.leaf()\n    leaf()\n");
        let graph = Graph::build(&index);
        assert_eq!(graph.edges.len(), 2, "{:?}", graph.edges);
        assert_eq!(graph.calls("middle", true)[0].strategy, "import");
        let (path, limited) = graph.trace("start", "a.py::leaf", 8);
        assert_eq!(path.unwrap().len(), 2);
        assert!(!limited);
        assert!(graph.trace("start", "leaf", 1).1);
        assert!(graph.unresolved >= 2);
        index.update(
            "cycle.py",
            "def one():\n    two()\n\ndef two():\n    one()\n",
        );
        let graph = Graph::build(&index);
        assert!(graph.trace("one", "start", 8).0.is_none());
    }

    #[test]
    fn a_graph_view_does_not_expand_without_bounds() {
        let mut index = Index::default();
        let mut source = String::new();
        for i in 0..100 {
            source.push_str(&format!("def leaf{i}(): pass\n"));
        }
        source.push_str("def main():\n");
        for i in 0..100 {
            source.push_str(&format!("    leaf{i}()\n"));
        }
        index.update("a.py", &source);
        let graph = Graph::build(&index);
        let view = graph.view(&index, "main", "", "outgoing", 3);
        assert_eq!(view["nodes"].as_array().unwrap().len(), 60);
        assert!(view["edges"].as_array().unwrap().len() <= 120);
        assert_eq!(view["limited"], true);
    }
}
