//! What a file defines: functions, types and constants with the line they start on and their
//! signature (the declaration without its body). Read from the syntax tree, so a name inside a
//! string or a comment is never taken for a definition.
use tree_sitter::{Node, Parser};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Rust,
    TypeScript,
    Tsx,
    Python,
}

impl Lang {
    /// The language of a path, for the ones symbols are read from. Other files are still indexed
    /// for similar code, which needs no grammar.
    pub fn of(path: &str) -> Option<Lang> {
        match path.rsplit('.').next()? {
            "rs" => Some(Lang::Rust),
            "ts" | "mts" | "cts" | "js" | "mjs" | "cjs" => Some(Lang::TypeScript),
            "tsx" | "jsx" => Some(Lang::Tsx),
            "py" | "pyi" => Some(Lang::Python),
            _ => None,
        }
    }

    fn grammar(self) -> tree_sitter::Language {
        match self {
            Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
            Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Lang::Python => tree_sitter_python::LANGUAGE.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    /// "function", "type", "const" or "method".
    pub kind: &'static str,
    /// First and last line, from 0.
    pub line: u32,
    pub end: u32,
    /// The declaration up to its body, on one line.
    pub signature: String,
    /// The type or class it belongs to, for a method.
    pub parent: Option<String>,
}

/// One parser per thread and language; making a parser is cheap, loading a grammar into it less so.
#[derive(Default)]
pub struct Parsers(Vec<(Lang, Parser)>);

impl Parsers {
    fn get(&mut self, lang: Lang) -> Option<&mut Parser> {
        if let Some(i) = self.0.iter().position(|(l, _)| *l == lang) {
            return Some(&mut self.0[i].1);
        }
        let mut parser = Parser::new();
        parser.set_language(&lang.grammar()).ok()?;
        self.0.push((lang, parser));
        self.0.last_mut().map(|(_, p)| p)
    }

    /// The symbols of `text`; none when the language isn't one of ours.
    pub fn symbols(&mut self, path: &str, text: &str) -> Vec<Symbol> {
        let Some(lang) = Lang::of(path) else { return vec![] };
        let Some(tree) = self.get(lang).and_then(|p| p.parse(text, None)) else { return vec![] };
        let mut out = vec![];
        walk(tree.root_node(), text.as_bytes(), lang, None, 0, &mut out);
        out
    }
}

/// How a node kind counts: a definition of some kind, a container to look inside, or neither.
enum Role {
    Define(&'static str),
    /// Holds definitions; its own name becomes their parent when it has one.
    Inside,
    Skip,
}

fn role(lang: Lang, kind: &str) -> Role {
    use Role::*;
    match lang {
        Lang::Rust => match kind {
            "function_item" | "function_signature_item" | "macro_definition" => Define("function"),
            "struct_item" | "enum_item" | "trait_item" | "type_item" | "union_item" => Define("type"),
            "const_item" | "static_item" => Define("const"),
            "impl_item" | "mod_item" | "declaration_list" | "source_file" => Inside,
            _ => Skip,
        },
        Lang::TypeScript | Lang::Tsx => match kind {
            "function_declaration" | "generator_function_declaration" | "function_signature" => Define("function"),
            "class_declaration" | "abstract_class_declaration" | "interface_declaration" | "type_alias_declaration" | "enum_declaration" => Define("type"),
            "method_definition" | "method_signature" | "abstract_method_signature" => Define("method"),
            "variable_declarator" => Define("const"),
            "program" | "export_statement" | "lexical_declaration" | "variable_declaration" | "class_body" | "ambient_declaration" | "internal_module" | "module" => Inside,
            _ => Skip,
        },
        Lang::Python => match kind {
            "function_definition" => Define("function"),
            "class_definition" => Define("type"),
            "module" | "decorated_definition" | "block" => Inside,
            _ => Skip,
        },
    }
}

fn text_of<'a>(node: Node, src: &'a [u8]) -> &'a str {
    std::str::from_utf8(&src[node.byte_range()]).unwrap_or("")
}

/// The declaration without its body, squeezed onto one line and cut to a sensible length.
fn signature(node: Node, src: &[u8]) -> String {
    let end = node.child_by_field_name("body").map_or(node.end_byte(), |b| b.start_byte());
    let raw = std::str::from_utf8(&src[node.start_byte()..end.max(node.start_byte())]).unwrap_or("");
    let mut out = String::new();
    for word in raw.split_whitespace() {
        if out.len() + word.len() > 240 {
            out.push('…');
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out.trim_end_matches(['{', ':', '=']).trim_end().to_string()
}

fn walk(node: Node, src: &[u8], lang: Lang, parent: Option<&str>, depth: u32, out: &mut Vec<Symbol>) {
    // Definitions nested deeper than this are locals, not something another file would name.
    if depth > 6 {
        return;
    }
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        match role(lang, child.kind()) {
            Role::Skip => {}
            Role::Inside => {
                // `impl Foo { … }` and `mod foo { … }` name what their contents belong to.
                let named = child.child_by_field_name("type").or_else(|| child.child_by_field_name("name")).map(|n| text_of(n, src));
                walk(child, src, lang, named.or(parent), depth + 1, out);
            }
            Role::Define(kind) => {
                let Some(name) = child.child_by_field_name("name").map(|n| text_of(n, src)) else { continue };
                // Destructuring (`const { a, b } = …`) has a pattern for a name; not one symbol.
                if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$') {
                    continue;
                }
                let kind = if kind == "function" && parent.is_some() && lang != Lang::Python { "method" } else { kind };
                out.push(Symbol {
                    name: name.to_string(),
                    kind,
                    line: child.start_position().row as u32,
                    end: child.end_position().row as u32,
                    signature: signature(child, src),
                    parent: parent.map(str::to_string),
                });
                // A type's methods are worth knowing by name too.
                if kind == "type" {
                    if let Some(body) = child.child_by_field_name("body") {
                        walk(body, src, lang, Some(name), depth + 1, out);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(path: &str, text: &str) -> Vec<String> {
        Parsers::default().symbols(path, text).iter().map(|s| format!("{} {}{}", s.kind, s.parent.as_ref().map(|p| format!("{p}.")).unwrap_or_default(), s.name)).collect()
    }

    #[test]
    fn rust_definitions_with_what_they_belong_to() {
        let src = "/// Adds.\npub fn add(a: i32, b: i32) -> i32 {\n    let inner = 1;\n    a + b\n}\n\npub struct Board { items: Vec<Item> }\n\nimpl Board {\n    pub fn item(&self, id: &str) -> Option<&Item> { None }\n}\n\nconst LIMIT: usize = 3;\nmod inner { pub fn deep() {} }\n// fn not_code() {}\nlet s = \"fn in_string() {}\";\n";
        assert_eq!(names("a.rs", src), ["function add", "type Board", "method Board.item", "const LIMIT", "method inner.deep"]);
        let syms = Parsers::default().symbols("a.rs", src);
        assert_eq!(syms[0].signature, "pub fn add(a: i32, b: i32) -> i32");
        assert_eq!((syms[0].line, syms[0].end), (1, 4));
        assert_eq!(syms[2].signature, "pub fn item(&self, id: &str) -> Option<&Item>");
    }

    #[test]
    fn typescript_definitions() {
        let src = "export function route(text: string): string {\n  const local = 1;\n  return text;\n}\nexport const count = (n: number) => n;\nexport interface Flow { limit: number }\nexport class WorkBoard {\n  private state = 1;\n  add(d: Draft): string | null { return null; }\n}\ntype Reply = { kind: 'done' };\nconst { a, b } = pair;\n";
        assert_eq!(names("a.ts", src), ["function route", "const count", "type Flow", "type WorkBoard", "method WorkBoard.add", "type Reply"]);
        // JSX parses with the TSX grammar.
        assert_eq!(names("a.tsx", "export function Card({ n }: { n: number }) {\n  return <div>{n}</div>;\n}\n"), ["function Card"]);
    }

    #[test]
    fn python_definitions() {
        let src = "import os\n\ndef add(a, b):\n    def helper():\n        pass\n    return a + b\n\nclass Calc:\n    def mul(self, a, b):\n        return a * b\n\n@decorated\ndef wrapped():\n    pass\n";
        assert_eq!(names("a.py", src), ["function add", "type Calc", "function Calc.mul", "function wrapped"]);
        assert_eq!(Parsers::default().symbols("a.py", src)[0].signature, "def add(a, b)");
    }

    #[test]
    fn other_files_and_broken_code_give_what_they_can() {
        assert!(names("notes.md", "# fn title() {}").is_empty());
        // A file being typed is rarely whole; what parses is still found.
        assert_eq!(names("a.rs", "fn ok() {}\nfn broken( {\nstruct After;\n")[0], "function ok");
    }
}
