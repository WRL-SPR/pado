//! How a file's code is coloured. The file is parsed once into a syntax tree; each edit tells the
//! tree what moved and only the changed part is parsed again, so typing in a long file stays
//! cheap. Colours are asked for the lines on screen and nothing else.
//!
//! What gets which colour comes from the rules each grammar ships (its highlights query). They
//! name things in a few dozen ways; [`Kind`] is the handful a theme has colours for.
//!
//! A file can hold pieces in another language: a Markdown code block, an HTML page's script, a
//! Dockerfile's RUN line, the text of a Markdown paragraph. The grammar's injections query says
//! which; each piece on screen is parsed with its own grammar and coloured over its file's colours.
use pado_index::Grammar;
use ropey::Rope;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock};
use tree_sitter::{InputEdit, Node, Parser, Point, Query, QueryCursor, StreamingIterator, Tree};

/// What a piece of code is, as far as its colour goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Keyword,
    String,
    Comment,
    Number,
    /// true, nil, an enum's case, an escape in a string.
    Constant,
    Function,
    Type,
    Property,
    Operator,
    Punctuation,
    /// `#[derive]`, `@decorator`.
    Attribute,
}

impl Kind {
    /// The kind a rule's name stands for; None for what is drawn as plain text (a variable).
    fn of(capture: &str) -> Option<Kind> {
        // Documents name their parts (`text.title`, `markup.raw`) apart from code's.
        if let Some(part) = capture.strip_prefix("text.").or_else(|| capture.strip_prefix("markup.")) {
            return match part.split('.').next().unwrap_or(part) {
                "title" | "heading" | "strong" => Some(Kind::Keyword),
                "literal" | "raw" => Some(Kind::String),
                "uri" | "link" => Some(Kind::Constant),
                "reference" => Some(Kind::Function),
                _ => None,
            };
        }
        // A JSON key reads as a name, not as the string it is written as.
        if capture == "string.special.key" {
            return Some(Kind::Property);
        }
        let head = capture.split('.').next().unwrap_or(capture);
        Some(match head {
            "keyword" | "include" | "repeat" | "conditional" | "exception" | "storageclass" | "tag" => Kind::Keyword,
            "string" | "character" => Kind::String,
            "comment" => Kind::Comment,
            "number" | "float" => Kind::Number,
            "constant" | "boolean" | "escape" | "label" => Kind::Constant,
            "function" | "method" => Kind::Function,
            "type" | "constructor" | "module" | "namespace" => Kind::Type,
            "property" | "field" => Kind::Property,
            "operator" => Kind::Operator,
            "punctuation" | "delimiter" => Kind::Punctuation,
            "attribute" | "annotation" | "decorator" => Kind::Attribute,
            // CSS's at-rules.
            "charset" | "import" | "keyframes" | "media" | "supports" => Kind::Keyword,
            // A variable the language itself defines (`self`, `this`) reads as a keyword.
            "variable" if capture.ends_with(".builtin") => Kind::Keyword,
            _ => return None,
        })
    }
}

/// A coloured stretch of one line, in bytes from the line's start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub kind: Kind,
}

/// A grammar's rules, made once a run and shared by every file of its language.
struct Rules {
    /// How it is coloured and what each of the rules' names stands for; None when they don't fit.
    highlights: Option<(Query, Vec<Option<Kind>>)>,
    /// Which of its pieces are in another language; None for a grammar with none.
    injections: Option<Query>,
}

fn rules(grammar: Grammar) -> Arc<Rules> {
    static ALL: OnceLock<Mutex<HashMap<Grammar, Arc<Rules>>>> = OnceLock::new();
    let all = ALL.get_or_init(Default::default);
    if let Some(rules) = all.lock().unwrap_or_else(|e| e.into_inner()).get(&grammar) {
        return rules.clone();
    }
    let language = grammar.language();
    // Rules that don't fit the grammar leave the file plain rather than failing it.
    let highlights = Query::new(&language, &grammar.highlights()).ok().map(|q| {
        let kinds = q.capture_names().iter().map(|name| Kind::of(name)).collect();
        (q, kinds)
    });
    let injections = grammar.injections().and_then(|rules| Query::new(&language, rules).ok());
    let rules = Arc::new(Rules { highlights, injections });
    all.lock().unwrap_or_else(|e| e.into_inner()).insert(grammar, rules.clone());
    rules
}

/// The most pieces in another language coloured at once; past them the file's own colours show.
const MAX_PIECES: usize = 256;

pub struct Syntax {
    grammar: Grammar,
    parser: Parser,
    tree: Option<Tree>,
    rules: Arc<Rules>,
    /// The pieces in another language parsed so far: where each is, its grammar and its tree.
    /// Every edit empties it; scrolling over the same text parses nothing again.
    pieces: Mutex<Vec<(Range<usize>, Grammar, Option<Tree>)>>,
}

/// The coloured pieces a highlights query finds in `tree` between `from` and `to`, pushed as
/// (bytes, how big the piece is, which layer, which rule, kind).
fn captured(found: &mut Vec<(Range<usize>, usize, usize, usize, Kind)>, (query, kinds): &(Query, Vec<Option<Kind>>), tree: &Tree, text: &Rope, (from, to): (usize, usize), layer: usize) {
    let mut cursor = QueryCursor::new();
    cursor.set_byte_range(from..to);
    let provider = |node: Node| text.byte_slice(node.byte_range()).chunks().map(str::as_bytes);
    let mut matches = cursor.matches(query, tree.root_node(), provider);
    while let Some(m) = matches.next() {
        for capture in m.captures() {
            let Some(kind) = kinds[capture.index as usize] else { continue };
            let range = capture.node.byte_range();
            // Some grammars file a number under their constants; a theme colours the two apart.
            let kind = if kind == Kind::Constant && range.start < text.len_bytes() && text.byte(range.start).is_ascii_digit() { Kind::Number } else { kind };
            if range.end > from && range.start < to {
                found.push((range.clone(), range.len(), layer, m.pattern_index, kind));
            }
        }
    }
}

fn parse(parser: &mut Parser, text: &Rope, old: Option<&Tree>) -> Option<Tree> {
    let len = text.len_bytes();
    // The parser asks for the text from a byte on; it is handed the piece of the rope that starts there.
    let mut read = |byte: usize, _: Point| -> &[u8] {
        if byte >= len {
            return &[];
        }
        let (chunk, start, _, _) = text.chunk_at_byte(byte);
        &chunk.as_bytes()[byte - start..]
    };
    parser.parse_with_options(&mut read, old, None)
}

/// The largest text that is parsed. A syntax tree takes around sixteen times the text it is of
/// (measured: about 163 MB for a 10 MB file), so a bigger file is drawn plain rather than
/// taking that much memory.
pub const MAX_BYTES: usize = 2 * 1024 * 1024;

impl Syntax {
    /// The syntax of `text`, read as the language `path` names; None for a file whose language
    /// has no grammar here, or that is larger than [`MAX_BYTES`]: those are drawn plain.
    pub fn new(path: &str, text: &Rope) -> Option<Syntax> {
        if text.len_bytes() > MAX_BYTES {
            return None;
        }
        let grammar = Grammar::of(path)?;
        let mut parser = Parser::new();
        parser.set_language(&grammar.language()).ok()?;
        let tree = parse(&mut parser, text, None);
        Some(Syntax { grammar, parser, tree, rules: rules(grammar), pieces: Mutex::default() })
    }

    /// A copy to parse again elsewhere (another thread) from the tree as it is: parsing it after
    /// [`moved`](Self::moved) only reads again what the edits touched.
    pub fn fork(&self) -> Option<Syntax> {
        let mut parser = Parser::new();
        parser.set_language(&self.grammar.language()).ok()?;
        Some(Syntax { grammar: self.grammar, parser, tree: self.tree.clone(), rules: self.rules.clone(), pieces: Mutex::default() })
    }

    /// Parses `text` again, from the tree as it is.
    pub fn reparse(&mut self, text: &Rope) {
        self.tree = parse(&mut self.parser, text, self.tree.as_ref());
        self.pieces.get_mut().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// The text changed by `edits` but is not parsed again yet: the colours move with the text
    /// they were on, and what was typed takes its colour when [`reparse`](Self::reparse)d.
    pub fn moved(&mut self, edits: &[InputEdit]) {
        if let Some(tree) = &mut self.tree {
            for edit in edits {
                tree.edit(edit);
            }
        }
        self.pieces.get_mut().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// The text changed: `edit` says where, `text` is how it reads now.
    pub fn edited(&mut self, edit: &InputEdit, text: &Rope) {
        self.edited_many(std::slice::from_ref(edit), text);
    }

    /// The text changed in several places at once: `edits` in the order they were made.
    pub fn edited_many(&mut self, edits: &[InputEdit], text: &Rope) {
        self.moved(edits);
        self.reparse(text);
    }

    /// The pieces in another language that reach into `from..to`: where each is and its grammar.
    fn injected(&self, query: &Query, tree: &Tree, text: &Rope, (from, to): (usize, usize)) -> Vec<(tree_sitter::Range, Grammar)> {
        let content = query.capture_index_for_name("injection.content");
        let named = query.capture_index_for_name("injection.language");
        let mut cursor = QueryCursor::new();
        cursor.set_byte_range(from..to);
        let provider = |node: Node| text.byte_slice(node.byte_range()).chunks().map(str::as_bytes);
        let mut matches = cursor.matches(query, tree.root_node(), provider);
        let mut out = vec![];
        while let Some(m) = matches.next() {
            // The language is written in the file (a code block's "```ts") or in the rule itself.
            let language = m.captures().iter().find(|c| Some(c.index) == named).map(|c| text.byte_slice(c.node.byte_range()).to_string())
                .or_else(|| query.property_settings(m.pattern_index).iter().find(|p| &*p.key == "injection.language").and_then(|p| p.value.as_deref().map(str::to_string)));
            let Some(grammar) = language.and_then(|l: String| Grammar::named(&l)) else { continue };
            for c in m.captures().iter().filter(|c| Some(c.index) == content) {
                if out.len() < MAX_PIECES && c.node.end_byte() > c.node.start_byte() {
                    out.push((c.node.range(), grammar));
                }
            }
        }
        out
    }

    /// The tree of one piece in another language, parsed the first time it is asked for.
    fn piece(&self, range: tree_sitter::Range, grammar: Grammar, text: &Rope) -> Option<Tree> {
        let bytes = range.start_byte..range.end_byte;
        let mut pieces = self.pieces.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, _, tree)) = pieces.iter().find(|(r, g, _)| *r == bytes && *g == grammar) {
            return tree.clone();
        }
        let mut parser = Parser::new();
        let tree = (parser.set_language(&grammar.language()).is_ok() && parser.set_included_ranges(&[range]).is_ok()).then(|| parse(&mut parser, text, None)).flatten();
        if pieces.len() >= 4 * MAX_PIECES {
            pieces.clear();
        }
        pieces.push((bytes, grammar, tree.clone()));
        tree
    }

    /// Whether the tree has a part the parser could make no sense of (code being typed often does).
    pub fn has_errors(&self) -> bool {
        self.tree.as_ref().is_some_and(|t| t.root_node().has_error())
    }

    /// The coloured stretches of each line in `lines`, in order and never overlapping. Where two
    /// rules speak of the same code the inner one wins (an escape inside a string), and of two
    /// on the very same piece the one that comes later in the grammar's rules, as they are written.
    pub fn spans(&self, text: &Rope, lines: Range<usize>) -> Vec<Vec<Span>> {
        self.spans_within(text, lines, usize::MAX)
    }

    /// [`spans`](Self::spans), but of each line only its first `bytes`: a line of megabytes
    /// costs no more than a short one. Short lines are looked at together, a long one alone.
    pub fn spans_within(&self, text: &Rope, lines: Range<usize>, bytes: usize) -> Vec<Vec<Span>> {
        let lines = lines.start.min(text.len_lines())..lines.end.min(text.len_lines());
        let long = |l: usize| text.line_to_byte(l + 1) - text.line_to_byte(l) > bytes;
        let mut out = Vec::with_capacity(lines.len());
        let mut at = lines.start;
        while at < lines.end {
            let mut end = at;
            while end < lines.end && !long(end) {
                end += 1;
            }
            if end > at {
                out.extend(self.spans_upto(text, at..end, text.line_to_byte(end)));
                at = end;
            } else {
                out.extend(self.spans_upto(text, at..at + 1, text.line_to_byte(at) + bytes));
                at += 1;
            }
        }
        out
    }

    /// The spans of `lines`, looking no further than byte `to`.
    fn spans_upto(&self, text: &Rope, lines: Range<usize>, to: usize) -> Vec<Vec<Span>> {
        let mut out = vec![vec![]; lines.len()];
        let Some(tree) = &self.tree else { return out };
        if lines.is_empty() {
            return out;
        }
        let from = text.line_to_byte(lines.start);
        // (bytes, how big the piece is, which layer, which rule): bigger pieces are laid down
        // first, and of two the same size the one in the piece's own language.
        let mut found = vec![];
        if let Some(highlights) = &self.rules.highlights {
            captured(&mut found, highlights, tree, text, (from, to), 0);
        }
        if let Some(injections) = &self.rules.injections {
            for (range, grammar) in self.injected(injections, tree, text, (from, to)) {
                if let (Some(highlights), Some(piece)) = (&rules(grammar).highlights, self.piece(range, grammar, text)) {
                    captured(&mut found, highlights, &piece, text, (from.max(range.start_byte), to.min(range.end_byte)), 1);
                }
            }
        }
        found.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)).then(a.3.cmp(&b.3)));
        // One slot per byte of the lines asked for; what is laid down later covers what was there.
        let mut paint: Vec<Option<Kind>> = vec![None; to - from];
        for (range, _, _, _, kind) in found {
            for slot in &mut paint[range.start.max(from) - from..range.end.min(to) - from] {
                *slot = Some(kind);
            }
        }
        for (n, line) in lines.clone().enumerate() {
            let start = text.line_to_byte(line) - from;
            let end = text.line_to_byte(line + 1).min(to) - from;
            let mut at = start;
            while at < end {
                let Some(kind) = paint[at] else {
                    at += 1;
                    continue;
                };
                let mut stop = at + 1;
                while stop < end && paint[stop] == Some(kind) {
                    stop += 1;
                }
                out[n].push(Span { start: at - start, end: stop - start, kind });
                at = stop;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Buffer;

    /// A file past the limit is left plain; one just under it is parsed.
    #[test]
    fn a_very_large_file_is_not_parsed() {
        let line = "const value = 1;
";
        let under = Rope::from_str(&line.repeat(MAX_BYTES / line.len()));
        let over = Rope::from_str(&line.repeat(MAX_BYTES / line.len() + 1));
        assert!(under.len_bytes() <= MAX_BYTES && over.len_bytes() > MAX_BYTES);
        assert!(Syntax::new("a.ts", &under).is_some() && Syntax::new("a.ts", &over).is_none());
    }

    /// Each coloured stretch of a line as "text:Kind".
    fn coloured(path: &str, text: &str, line: usize) -> Vec<String> {
        let rope = Rope::from_str(text);
        let syntax = Syntax::new(path, &rope).unwrap();
        let spans = syntax.spans(&rope, line..line + 1).remove(0);
        let whole = rope.line(line).to_string();
        spans.iter().filter(|s| !whole[s.start..s.end].trim().is_empty()).map(|s| format!("{}:{:?}", &whole[s.start..s.end], s.kind)).collect()
    }

    /// A long line is coloured only as far as asked, and the lines around it as they always are.
    #[test]
    fn a_long_line_is_coloured_only_as_far_as_asked() {
        let src = format!("let a = 1;\nlet b = [{}];\nlet c = 3;\n", "42, ".repeat(10_000));
        let rope = Rope::from_str(&src);
        let syntax = Syntax::new("a.ts", &rope).unwrap();
        let whole = syntax.spans(&rope, 0..3);
        let cut = syntax.spans_within(&rope, 0..3, 100);
        assert_eq!(cut.len(), 3);
        assert_eq!((&cut[0], &cut[2]), (&whole[0], &whole[2]));
        assert!(!cut[1].is_empty() && cut[1].iter().all(|s| s.end <= 100), "{:?}", cut[1]);
        assert_eq!(cut[1], whole[1].iter().filter(|s| s.end <= 100).cloned().collect::<Vec<_>>());
    }

    #[test]
    fn rust_code_is_coloured_by_what_each_piece_is() {
        let src = "// 합을 구해요\npub fn add(a: i32, b: i32) -> i32 {\n    let s = \"hi\\n\";\n    a + 42\n}\n";
        assert_eq!(coloured("a.rs", src, 0), ["// 합을 구해요:Comment"]);
        let line = coloured("a.rs", src, 1);
        assert!(line.contains(&"pub:Keyword".to_string()) && line.contains(&"fn:Keyword".to_string()) && line.contains(&"add:Function".to_string()), "{line:?}");
        assert!(line.iter().filter(|s| *s == "i32:Type").count() == 3, "{line:?}");
        let line = coloured("a.rs", src, 2);
        // The escape inside the string keeps its own colour.
        assert!(line.contains(&"let:Keyword".to_string()) && line.contains(&"\\n:Constant".to_string()) && line.iter().any(|s| s.ends_with(":String")), "{line:?}");
        assert!(coloured("a.rs", src, 3).contains(&"42:Number".to_string()));
    }

    #[test]
    fn python_and_typescript_are_coloured_too() {
        let py = "def greet(name):\n    return 'hi ' + name  # 인사\n";
        let line = coloured("a.py", py, 0);
        assert!(line.contains(&"def:Keyword".to_string()) && line.contains(&"greet:Function".to_string()), "{line:?}");
        let line = coloured("a.py", py, 1);
        assert!(line.contains(&"return:Keyword".to_string()) && line.contains(&"'hi ':String".to_string()) && line.contains(&"# 인사:Comment".to_string()), "{line:?}");
        let ts = "export function load(root: string): Item[] {\n  return [];\n}\n";
        let line = coloured("a.ts", ts, 0);
        assert!(line.contains(&"export:Keyword".to_string()) && line.contains(&"function:Keyword".to_string()) && line.contains(&"load:Function".to_string()), "{line:?}");
        assert!(line.contains(&"string:Type".to_string()) && line.contains(&"Item:Type".to_string()), "{line:?}");
        let tsx = "export function Card() {\n  return <div className=\"x\">hi</div>;\n}\n";
        assert!(coloured("a.tsx", tsx, 1).iter().any(|s| s == "\"x\":String"));
    }

    #[test]
    fn every_language_with_rules_gets_a_query_that_fits_its_grammar() {
        let paths = ["a.rs", "a.ts", "a.tsx", "a.js", "a.py", "a.go", "A.java", "A.cs", "a.c", "a.cpp", "a.h", "a.rb", "a.php", "a.swift", "a.kt"];
        let documents = ["a.json", "a.yaml", "a.toml", "a.md", "a.html", "a.css", "a.sh", "Dockerfile"];
        for path in paths.into_iter().chain(documents) {
            let syntax = Syntax::new(path, &Rope::from_str("x")).unwrap();
            assert!(syntax.rules.highlights.is_some(), "{path}: its colouring rules don't fit its grammar");
        }
        for path in ["a.md", "a.html", "Dockerfile"] {
            assert!(Syntax::new(path, &Rope::from_str("x")).unwrap().rules.injections.is_some(), "{path}: its injections don't fit its grammar");
        }
        // Every language a piece can be in has rules that fit, too.
        assert!(rules(Grammar::MarkdownInline).highlights.is_some());
        assert!(Syntax::new("Makefile", &Rope::from_str("all:\n")).is_none() && Syntax::new("LICENSE", &Rope::from_str("x")).is_none());
    }

    /// Whether `piece` on line `line` of the file gets `kind` somewhere.
    fn has(path: &str, text: &str, line: usize, piece: &str, kind: Kind) -> bool {
        // A comment that runs to the end of its line takes the line break with it.
        coloured(path, text, line).iter().any(|s| s.rsplit_once(':').is_some_and(|(p, k)| p.trim_end() == piece && k == format!("{kind:?}")))
    }

    #[test]
    fn kotlin_is_coloured_by_pados_own_rules() {
        let kt = "// 인사\nfun greet(name: String): String {\n    val n = 42\n    return \"hi $name\" + null\n}\n";
        assert!(has("a.kt", kt, 0, "// 인사", Kind::Comment));
        assert!(has("a.kt", kt, 1, "fun", Kind::Keyword) && has("a.kt", kt, 1, "greet", Kind::Function) && has("a.kt", kt, 1, "String", Kind::Type), "{:?}", coloured("a.kt", kt, 1));
        assert!(has("a.kt", kt, 2, "val", Kind::Keyword) && has("a.kt", kt, 2, "42", Kind::Number));
        assert!(has("a.kt", kt, 3, "return", Kind::Keyword) && has("a.kt", kt, 3, "null", Kind::Constant), "{:?}", coloured("a.kt", kt, 3));
        assert!(coloured("a.kt", kt, 3).iter().any(|s| s.ends_with(":String")));
    }

    #[test]
    fn settings_files_are_coloured() {
        let json = "{\n  \"name\": \"pado\",\n  \"n\": 3, \"ok\": true\n}\n";
        assert!(has("package.json", json, 1, "\"name\"", Kind::Property) && has("package.json", json, 1, "\"pado\"", Kind::String), "{:?}", coloured("package.json", json, 1));
        assert!(has("package.json", json, 2, "3", Kind::Number) && has("package.json", json, 2, "true", Kind::Constant));
        let yaml = "# ci\non:\n  push: [main]\n  n: 3\n";
        assert!(has("ci.yml", yaml, 0, "# ci", Kind::Comment) && has("ci.yml", yaml, 2, "push", Kind::Property) && has("ci.yml", yaml, 3, "3", Kind::Number), "{:?}", coloured("ci.yml", yaml, 2));
        let toml = "[package]\nname = \"pado\" # x\n";
        assert!(has("Cargo.toml", toml, 1, "name", Kind::Property) && has("Cargo.toml", toml, 1, "\"pado\"", Kind::String) && has("Cargo.toml", toml, 1, "# x", Kind::Comment), "{:?}", coloured("Cargo.toml", toml, 1));
        let env = "# secret\nTOKEN=\"abc\"\n";
        assert!(has(".env.local", env, 0, "# secret", Kind::Comment) && has(".env.local", env, 1, "\"abc\"", Kind::String), "{:?}", coloured(".env.local", env, 1));
    }

    #[test]
    fn web_files_are_coloured_and_their_scripts_in_their_own_language() {
        let html = "<!-- top -->\n<div class=\"x\">hi</div>\n<script>\nconst n = 1;\n</script>\n<style>\na { color: red; }\n</style>\n";
        assert!(has("index.html", html, 0, "<!-- top -->", Kind::Comment));
        let line = coloured("index.html", html, 1);
        assert!(line.contains(&"div:Keyword".into()) && line.contains(&"class:Attribute".into()) && line.contains(&"\"x\":String".into()), "{line:?}");
        // The script is JavaScript and the style is CSS, though the file is HTML.
        assert!(has("index.html", html, 3, "const", Kind::Keyword) && has("index.html", html, 3, "1", Kind::Number), "{:?}", coloured("index.html", html, 3));
        assert!(has("index.html", html, 6, "color", Kind::Property), "{:?}", coloured("index.html", html, 6));
        let css = "/* a */\n.card > a:hover { margin: 4px; }\n@media screen {}\n";
        assert!(has("a.css", css, 0, "/* a */", Kind::Comment) && has("a.css", css, 1, "margin", Kind::Property) && has("a.css", css, 2, "@media", Kind::Keyword), "{:?}", coloured("a.css", css, 1));
    }

    #[test]
    fn markdown_is_coloured_inside_its_paragraphs_and_code_blocks() {
        let md = "# 제목\n\nSome `code` and **bold** [link](https://x.y).\n\n```rust\nfn main() {}\n```\n\n- item\n";
        assert!(has("README.md", md, 0, "제목", Kind::Keyword), "{:?}", coloured("README.md", md, 0));
        let line = coloured("README.md", md, 2);
        assert!(line.contains(&"code:String".into()) && line.contains(&"bold:Keyword".into()) && line.contains(&"https://x.y:Constant".into()), "{line:?}");
        // The block says it is Rust, and is coloured as Rust.
        assert!(has("README.md", md, 5, "fn", Kind::Keyword) && has("README.md", md, 5, "main", Kind::Function), "{:?}", coloured("README.md", md, 5));
        assert!(has("README.md", md, 8, "-", Kind::Punctuation), "{:?}", coloured("README.md", md, 8));
        // A block in a language not known here keeps the block's own colour.
        let odd = "```klingon\nqapla'\n```\n";
        assert!(coloured("a.md", odd, 1).iter().all(|s| s.ends_with(":String")), "{:?}", coloured("a.md", odd, 1));
    }

    #[test]
    fn shell_scripts_and_dockerfiles_are_coloured() {
        let sh = "#!/bin/sh\nif [ -n \"$X\" ]; then\n  echo hi # 인사\nfi\n";
        assert!(has("run.sh", sh, 1, "if", Kind::Keyword) && has("run.sh", sh, 2, "echo", Kind::Function) && has("run.sh", sh, 2, "# 인사", Kind::Comment), "{:?}", coloured("run.sh", sh, 2));
        let docker = "# build\nFROM rust:1.80 AS build\nRUN cargo build --release && echo done\n";
        assert!(has("Dockerfile", docker, 0, "# build", Kind::Comment) && has("Dockerfile", docker, 1, "FROM", Kind::Keyword), "{:?}", coloured("Dockerfile", docker, 1));
        // A RUN line is a shell command, coloured as one.
        assert!(has("Dockerfile.dev", docker, 2, "RUN", Kind::Keyword) && has("Dockerfile.dev", docker, 2, "echo", Kind::Function), "{:?}", coloured("Dockerfile.dev", docker, 2));
    }

    #[test]
    fn a_piece_in_another_language_follows_edits() {
        let mut buffer = Buffer::from_text("# x\n\n```py\nx = 1\n```\n");
        let mut syntax = Syntax::new("a.md", buffer.text()).unwrap();
        let before = syntax.spans(buffer.text(), 3..4);
        assert!(before[0].iter().any(|s| s.kind == Kind::Number), "{before:?}");
        // Saying the block is Rust colours it as Rust on the next look.
        let at = buffer.text().to_string().find("py").unwrap();
        let applied = buffer.edit(at..at + 2, "rust");
        syntax.edited(&applied.edit, buffer.text());
        let at = buffer.text().to_string().find("x = 1").unwrap();
        let applied = buffer.edit(at..at + 5, "let x = 1;");
        syntax.edited(&applied.edit, buffer.text());
        let fresh = Syntax::new("a.md", buffer.text()).unwrap();
        let lines = 0..buffer.text().len_lines();
        assert_eq!(syntax.spans(buffer.text(), lines.clone()), fresh.spans(buffer.text(), lines));
        assert!(syntax.spans(buffer.text(), 3..4)[0].iter().any(|s| s.kind == Kind::Keyword));
    }

    #[test]
    fn spans_stay_inside_their_lines_and_in_order() {
        let src = "/* one\n   two */ fn f() {}\n\nstruct S;\n";
        let rope = Rope::from_str(src);
        let syntax = Syntax::new("a.rs", &rope).unwrap();
        let all = syntax.spans(&rope, 0..rope.len_lines());
        assert_eq!(all.len(), rope.len_lines());
        for (n, spans) in all.iter().enumerate() {
            let len = rope.line(n).len_bytes();
            let mut at = 0;
            for s in spans {
                assert!(s.start >= at && s.start < s.end && s.end <= len, "line {n}: {spans:?}");
                at = s.end;
            }
        }
        // A comment over two lines colours both.
        assert_eq!(all[0][0].kind, Kind::Comment);
        assert_eq!(all[1][0].kind, Kind::Comment);
        // Asking past the end gives what there is.
        assert_eq!(syntax.spans(&rope, 3..99).len(), rope.len_lines() - 3);
    }

    #[test]
    fn an_edit_reparses_only_what_changed_and_reads_the_same_as_parsing_afresh() {
        let mut buffer = Buffer::from_text("fn main() {\n    let x = 1;\n}\n");
        let mut syntax = Syntax::new("a.rs", buffer.text()).unwrap();
        // Type a string in, a char at a time, as a person would.
        let at = buffer.text().to_string().find("1").unwrap();
        let applied = buffer.edit(at..at + 1, "");
        syntax.edited(&applied.edit, buffer.text());
        for (i, c) in "\"one\"".chars().enumerate() {
            let applied = buffer.edit(at + i..at + i, &c.to_string());
            syntax.edited(&applied.edit, buffer.text());
        }
        let fresh = Syntax::new("a.rs", buffer.text()).unwrap();
        let lines = 0..buffer.text().len_lines();
        assert_eq!(syntax.spans(buffer.text(), lines.clone()), fresh.spans(buffer.text(), lines));
        assert!(syntax.spans(buffer.text(), 1..2)[0].iter().any(|s| s.kind == Kind::String));
        assert!(!syntax.has_errors());
        // Half-typed code still gets its colours where it can.
        // Several places at once read the same as parsing afresh, too.
        let done = buffer.edit_many(&[(0..0, "// top\n".into()), (3..7, "start".into())]);
        syntax.edited_many(&done.edits, buffer.text());
        let fresh = Syntax::new("a.rs", buffer.text()).unwrap();
        let lines = 0..buffer.text().len_lines();
        assert_eq!(syntax.spans(buffer.text(), lines.clone()), fresh.spans(buffer.text(), lines));
        let applied = buffer.edit(0..0, "fn broken( {\n");
        syntax.edited(&applied.edit, buffer.text());
        assert!(syntax.has_errors());
        assert!(syntax.spans(buffer.text(), 0..1)[0].iter().any(|s| s.kind == Kind::Keyword));
    }

    /// An edit not parsed yet keeps the colours where their text went; a fork parsed again
    /// colours what was typed, and the same as parsing it all.
    #[test]
    fn colours_move_with_an_edit_until_it_is_parsed_again() {
        let mut buffer = Buffer::from_text("let a = 1;\nlet b = 2;\n");
        let mut syntax = Syntax::new("a.ts", buffer.text()).unwrap();
        let before = syntax.spans(buffer.text(), 1..2);
        let typed = buffer.edit(0..0, "// x\n");
        syntax.moved(&[typed.edit]);
        assert_eq!(syntax.spans(buffer.text(), 2..3), before);
        assert!(!syntax.spans(buffer.text(), 0..1)[0].iter().any(|s| s.kind == Kind::Comment));
        let mut fork = syntax.fork().unwrap();
        fork.reparse(buffer.text());
        assert!(fork.spans(buffer.text(), 0..1)[0].iter().any(|s| s.kind == Kind::Comment));
        assert_eq!(fork.spans(buffer.text(), 0..3), Syntax::new("a.ts", buffer.text()).unwrap().spans(buffer.text(), 0..3));
    }
}
