//! What a file defines: functions, types and constants with the line they start on and their
//! signature (the declaration without its body). Read from the syntax tree, so a name inside a
//! string or a comment is never taken for a definition.
use std::borrow::Cow;
use tree_sitter::{Node, Parser};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    Rust,
    TypeScript,
    Tsx,
    Python,
    Go,
    Java,
    CSharp,
    C,
    Cpp,
    Ruby,
    Php,
    Kotlin,
    Swift,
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
            "go" => Some(Lang::Go),
            "java" => Some(Lang::Java),
            "cs" => Some(Lang::CSharp),
            "c" => Some(Lang::C),
            // A header may be either; the C++ grammar reads both.
            "h" | "hpp" | "hh" | "hxx" | "cpp" | "cc" | "cxx" => Some(Lang::Cpp),
            "rb" => Some(Lang::Ruby),
            "php" => Some(Lang::Php),
            "kt" | "kts" => Some(Lang::Kotlin),
            "swift" => Some(Lang::Swift),
            _ => None,
        }
    }

    /// The rules that say how this language's code is coloured, as its grammar ships them
    /// (tree-sitter's highlights query). Kotlin's grammar ships none, so its rules are Pado's own.
    pub fn highlights(self) -> Cow<'static, str> {
        match self {
            Lang::Rust => tree_sitter_rust::HIGHLIGHTS_QUERY.into(),
            // TypeScript's rules add to JavaScript's, and JSX's to both.
            Lang::TypeScript => format!("{}
{}", tree_sitter_javascript::HIGHLIGHT_QUERY, tree_sitter_typescript::HIGHLIGHTS_QUERY).into(),
            Lang::Tsx => format!("{}
{}
{}", tree_sitter_javascript::HIGHLIGHT_QUERY, tree_sitter_javascript::JSX_HIGHLIGHT_QUERY, tree_sitter_typescript::HIGHLIGHTS_QUERY).into(),
            Lang::Python => tree_sitter_python::HIGHLIGHTS_QUERY.into(),
            Lang::Go => tree_sitter_go::HIGHLIGHTS_QUERY.into(),
            Lang::Java => tree_sitter_java::HIGHLIGHTS_QUERY.into(),
            Lang::CSharp => tree_sitter_c_sharp::HIGHLIGHTS_QUERY.into(),
            Lang::C => tree_sitter_c::HIGHLIGHT_QUERY.into(),
            Lang::Cpp => format!("{}
{}", tree_sitter_c::HIGHLIGHT_QUERY, tree_sitter_cpp::HIGHLIGHT_QUERY).into(),
            Lang::Ruby => tree_sitter_ruby::HIGHLIGHTS_QUERY.into(),
            Lang::Php => tree_sitter_php::HIGHLIGHTS_QUERY.into(),
            Lang::Swift => tree_sitter_swift::HIGHLIGHTS_QUERY.into(),
            Lang::Kotlin => include_str!("../queries/kotlin-highlights.scm").into(),
        }
    }

    /// The grammar itself, for a caller that parses on its own (the editor keeps a tree per file).
    pub fn grammar(self) -> tree_sitter::Language {
        match self {
            Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
            Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
            Lang::Python => tree_sitter_python::LANGUAGE.into(),
            Lang::Go => tree_sitter_go::LANGUAGE.into(),
            Lang::Java => tree_sitter_java::LANGUAGE.into(),
            Lang::CSharp => tree_sitter_c_sharp::LANGUAGE.into(),
            Lang::C => tree_sitter_c::LANGUAGE.into(),
            Lang::Cpp => tree_sitter_cpp::LANGUAGE.into(),
            Lang::Ruby => tree_sitter_ruby::LANGUAGE.into(),
            Lang::Php => tree_sitter_php::LANGUAGE_PHP.into(),
            Lang::Kotlin => tree_sitter_kotlin_ng::LANGUAGE.into(),
            Lang::Swift => tree_sitter_swift::LANGUAGE.into(),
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

    /// The syntax tree of `text` as the grammar sees it, for finding out what a language's
    /// declarations are called when teaching this file a new one.
    pub fn tree(&mut self, path: &str, text: &str) -> Option<String> {
        let lang = Lang::of(path)?;
        let tree = self.get(lang)?.parse(text, None)?;
        fn show(node: Node, depth: usize, field: Option<&str>, out: &mut String) {
            if depth > 7 {
                return;
            }
            out.push_str(&format!("{}{}{}\n", "  ".repeat(depth), field.map(|f| format!("{f}: ")).unwrap_or_default(), node.kind()));
            let mut cursor = node.walk();
            for (i, child) in node.children(&mut cursor).enumerate() {
                if child.is_named() {
                    show(child, depth + 1, node.field_name_for_child(i as u32), out);
                }
            }
        }
        let mut out = String::new();
        show(tree.root_node(), 0, None, &mut out);
        Some(out)
    }
}

/// How a node kind counts: a definition of some kind, a container to look inside, or neither.
enum Role {
    Define(&'static str),
    /// Holds definitions; its own name becomes their parent when it has one.
    Inside,
    /// Holds definitions without owning them: a namespace, a header guard, a list of declarations.
    Through,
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
        Lang::Go => match kind {
            "function_declaration" | "method_declaration" | "method_elem" => Define("function"),
            "type_spec" | "type_alias" => Define("type"),
            "const_spec" | "var_spec" => Define("const"),
            "source_file" | "type_declaration" | "const_declaration" | "var_declaration" | "var_spec_list" => Through,
            _ => Skip,
        },
        Lang::Java => match kind {
            "class_declaration" | "interface_declaration" | "enum_declaration" | "record_declaration" | "annotation_type_declaration" => Define("type"),
            "method_declaration" | "constructor_declaration" => Define("function"),
            "program" | "enum_body_declarations" => Through,
            _ => Skip,
        },
        Lang::CSharp => match kind {
            "class_declaration" | "struct_declaration" | "interface_declaration" | "enum_declaration" | "record_declaration" | "delegate_declaration" => Define("type"),
            "method_declaration" | "constructor_declaration" => Define("function"),
            "property_declaration" => Define("const"),
            "compilation_unit" | "namespace_declaration" | "file_scoped_namespace_declaration" | "declaration_list" => Through,
            _ => Skip,
        },
        Lang::C | Lang::Cpp => match kind {
            "function_definition" | "declaration" | "field_declaration" | "preproc_function_def" => Define("function"),
            "struct_specifier" | "union_specifier" | "enum_specifier" | "class_specifier" | "type_definition" | "alias_declaration" | "concept_definition" => Define("type"),
            "preproc_def" => Define("const"),
            "translation_unit" | "preproc_ifdef" | "preproc_if" | "preproc_else" | "preproc_elif" | "linkage_specification" | "declaration_list" | "namespace_definition" | "template_declaration" => Through,
            _ => Skip,
        },
        Lang::Ruby => match kind {
            "method" | "singleton_method" => Define("function"),
            "class" | "module" => Define("type"),
            "program" | "body_statement" => Through,
            _ => Skip,
        },
        Lang::Php => match kind {
            "function_definition" | "method_declaration" => Define("function"),
            "class_declaration" | "interface_declaration" | "trait_declaration" | "enum_declaration" => Define("type"),
            "program" | "namespace_definition" | "compound_statement" | "declaration_list" => Through,
            _ => Skip,
        },
        Lang::Kotlin => match kind {
            "function_declaration" => Define("function"),
            "class_declaration" | "object_declaration" | "type_alias" => Define("type"),
            "source_file" | "class_body" | "enum_class_body" | "companion_object" => Through,
            _ => Skip,
        },
        Lang::Swift => match kind {
            "function_declaration" | "protocol_function_declaration" | "init_declaration" => Define("function"),
            "class_declaration" | "protocol_declaration" | "typealias_declaration" => Define("type"),
            "source_file" | "class_body" | "protocol_body" | "enum_class_body" => Through,
            _ => Skip,
        },
    }
}

/// The name a definition gives. Most grammars have a field for it; C's is at the bottom of its
/// declarator (`int *(*name)(void)`), and there only a declaration of a function is one of ours.
fn name_of<'a>(node: Node, src: &'a [u8], lang: Lang) -> Option<&'a str> {
    if let Some(name) = node.child_by_field_name("name") {
        // `A::B` and `A\B` name B.
        return text_of(name, src).rsplit([':', '\\', '.']).next();
    }
    // Kotlin's `typealias Id = Int` keeps its name under "type".
    if (lang, node.kind()) == (Lang::Kotlin, "type_alias") {
        return node.child_by_field_name("type").map(|n| text_of(n, src));
    }
    if !matches!(lang, Lang::C | Lang::Cpp) {
        return None;
    }
    let wants_function = matches!(node.kind(), "declaration" | "field_declaration");
    let (mut at, mut function) = (node, false);
    while let Some(next) = at.child_by_field_name("declarator") {
        function |= next.kind() == "function_declarator";
        at = next;
    }
    if at.id() == node.id() || (wants_function && !function) {
        return None;
    }
    // `Type::method` defined outside its class: the method.
    let leaf = if at.kind() == "qualified_identifier" { at.child_by_field_name("name").unwrap_or(at) } else { at };
    matches!(leaf.kind(), "identifier" | "field_identifier" | "type_identifier").then(|| text_of(leaf, src))
}

fn text_of<'a>(node: Node, src: &'a [u8]) -> &'a str {
    std::str::from_utf8(&src[node.byte_range()]).unwrap_or("")
}

/// The declaration without its body, squeezed onto one line and cut to a sensible length.
fn signature(node: Node, src: &[u8], lang: Lang) -> String {
    let end = node.child_by_field_name("body").map_or(node.end_byte(), |b| b.start_byte());
    let raw = std::str::from_utf8(&src[node.start_byte()..end.max(node.start_byte())]).unwrap_or("");
    let raw = match (lang, node.kind()) {
        // A typedef's name comes after its body, so it is kept whole.
        (Lang::C | Lang::Cpp, "type_definition") => raw,
        // A method with nothing in it has no body to stop at; its first line is the declaration.
        (Lang::Ruby, _) => raw.split(['\n', ';']).next().unwrap_or(raw),
        // Where the grammar has no field for the body, the opening brace still ends the declaration.
        _ if node.child_by_field_name("body").is_none() => raw.split_once('{').map_or(raw, |(head, _)| head),
        _ => raw,
    };
    // Go writes the keyword once for a group; each declaration is shown with its own.
    let keyword = match (lang, node.kind()) {
        (Lang::Go, "type_spec" | "type_alias") => "type ",
        (Lang::Go, "const_spec") => "const ",
        (Lang::Go, "var_spec") => "var ",
        _ => "",
    };
    let mut out = String::from(keyword.trim_end());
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
            Role::Through => walk(child, src, lang, parent, depth + 1, out),
            Role::Inside => {
                // `impl Foo { … }` and `mod foo { … }` name what their contents belong to.
                let named = child.child_by_field_name("type").or_else(|| child.child_by_field_name("name")).map(|n| text_of(n, src));
                walk(child, src, lang, named.or(parent), depth + 1, out);
            }
            Role::Define(kind) => {
                let Some(name) = name_of(child, src, lang) else { continue };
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
                    signature: signature(child, src, lang),
                    parent: parent.map(str::to_string),
                });
                // A type's methods are worth knowing by name too.
                if kind == "type" {
                    // Not every grammar names the body; then the members are among the children.
                    // In C what is among them is the type being named again, not a member.
                    let body = child.child_by_field_name("body").or((!matches!(lang, Lang::C | Lang::Cpp)).then_some(child));
                    if let Some(body) = body {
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

    fn lines(path: &str, text: &str) -> Vec<String> {
        Parsers::default().symbols(path, text).iter().map(|s| format!("{}{}", if s.parent.is_some() { "  " } else { "" }, s.signature)).collect()
    }

    #[test]
    fn go_java_and_c_sharp_definitions() {
        let go = "package store\n\nimport \"fmt\"\n\nconst Limit = 3\n\ntype Item struct {\n\tID string\n}\n\ntype Reader interface {\n\tRead(id string) (Item, error)\n}\n\nfunc Load(root string) ([]Item, error) {\n\treturn nil, nil\n}\n\nfunc (i *Item) Title() string { return fmt.Sprint(i.ID) }\n";
        assert_eq!(lines("a.go", go), ["const Limit = 3", "type Item struct", "type Reader interface", "func Load(root string) ([]Item, error)", "func (i *Item) Title() string"]);
        let java = "package app.model;\n\npublic class User implements Named {\n    private final String name;\n    public User(String name) { this.name = name; }\n    public String name() { return name; }\n}\ninterface Named { String name(); }\nenum Kind { A, B; int size() { return 1; } }\nrecord Point(int x, int y) {}\n";
        assert_eq!(lines("A.java", java), ["public class User implements Named", "  public User(String name)", "  public String name()", "interface Named", "  String name();", "enum Kind", "  int size()", "record Point(int x, int y)"]);
        assert_eq!(names("A.java", java)[1], "method User.User");
        let cs = "using System;\nnamespace App.Models\n{\n    public class User : INamed\n    {\n        public string Name { get; set; }\n        public User(string name) { Name = name; }\n        public string Title() => Name;\n    }\n    public interface INamed { string Title(); }\n    public enum Kind { A, B }\n    public struct Size { public int W; }\n}\n";
        // A namespace holds its types without owning them.
        assert_eq!(lines("A.cs", cs), ["public class User : INamed", "  public string Name", "  public User(string name)", "  public string Title()", "public interface INamed", "  string Title();", "public enum Kind", "public struct Size"]);
    }

    #[test]
    fn c_and_cpp_definitions() {
        let h = "#ifndef STORE_H\n#define STORE_H\n#define LIMIT 3\n#define MAX(a, b) ((a) > (b) ? (a) : (b))\ntypedef struct item { int id; } item_t;\nstruct board { int n; };\nenum kind { KIND_A, KIND_B };\nint load(const char *root, item_t *out);\nstatic inline int size(void) { return 1; }\nextern int counter;\n#endif\n";
        // Inside the header guard; a variable is not a declaration anyone calls.
        assert_eq!(
            names("a.h", h),
            ["const STORE_H", "const LIMIT", "function MAX", "type item_t", "type board", "type kind", "function load", "function size"]
        );
        assert_eq!(lines("a.h", h)[3], "typedef struct item { int id; } item_t;");
        assert_eq!(names("a.c", "#include \"a.h\"\nint counter = 0;\nint load(const char *root, item_t *out) { return 0; }\nstatic int helper(int x) { return x; }\n"), ["function load", "function helper"]);
        let cpp = "namespace app {\nclass Board {\npublic:\n    Board(int n);\n    int size() const;\n    void add(int x) { n_ += x; }\nprivate:\n    int n_;\n};\ntemplate <typename T> T twice(T x) { return x + x; }\nusing Id = int;\nint Board::size() const { return n_; }\n}\n";
        assert_eq!(names("a.cpp", cpp), ["type Board", "method Board.Board", "method Board.size", "method Board.add", "function twice", "type Id", "function size"]);
    }

    #[test]
    fn ruby_php_kotlin_and_swift_definitions() {
        let rb = "module App\n  class User < Base\n    def initialize(name)\n      @name = name\n    end\n    def self.find(id)\n    end\n    def title; @name; end\n  end\nend\ndef top_level(x)\nend\n";
        assert_eq!(lines("a.rb", rb), ["module App", "  class User < Base", "  def initialize(name)", "  def self.find(id)", "  def title", "def top_level(x)"]);
        assert_eq!(names("a.rb", rb)[2], "method User.initialize");
        let php = "<?php\nnamespace App\\Models;\ninterface Named { public function name(): string; }\nclass User implements Named {\n    public function name(): string { return $this->name; }\n    public static function find(int $id): ?User { return null; }\n}\nenum Kind: string { case A = 'a'; }\nfunction slug(string $s): string { return $s; }\n";
        assert_eq!(lines("a.php", php), ["interface Named", "  public function name(): string;", "class User implements Named", "  public function name(): string", "  public static function find(int $id): ?User", "enum Kind: string", "function slug(string $s): string"]);
        let kt = "package app.model\n\nclass User(val name: String) : Named {\n    fun title(): String = name\n\n    companion object {\n        fun make(): User = User(\"x\")\n    }\n}\n\ninterface Named {\n    fun title(): String\n}\n\nobject Registry {\n    fun find(id: Int): User? = null\n}\n\ntypealias Id = Int\n\nfun topLevel(x: Int): Int = x\n";
        assert_eq!(names("a.kt", kt), ["type User", "method User.title", "method User.make", "type Named", "method Named.title", "type Registry", "method Registry.find", "type Id", "function topLevel"]);
        let swift = "protocol Named { func title() -> String }\nclass User: Named {\n    let name: String\n    init(name: String) { self.name = name }\n    func title() -> String { return name }\n}\nstruct Point { var x: Int }\nextension User { func shout() -> String { name } }\ntypealias Id = Int\nfunc topLevel(x: Int) -> Int { x }\n";
        assert_eq!(
            lines("a.swift", swift),
            ["protocol Named", "  func title() -> String", "class User: Named", "  init(name: String)", "  func title() -> String", "struct Point", "extension User", "  func shout() -> String", "typealias Id = Int", "func topLevel(x: Int) -> Int"]
        );
    }

    #[test]
    fn other_files_and_broken_code_give_what_they_can() {
        assert!(names("notes.md", "# fn title() {}").is_empty());
        // A file being typed is rarely whole; what parses is still found.
        assert_eq!(names("a.rs", "fn ok() {}\nfn broken( {\nstruct After;\n")[0], "function ok");
    }
}
