//! How a file's code is coloured. The file is parsed once into a syntax tree; each edit tells the
//! tree what moved and only the changed part is parsed again, so typing in a long file stays
//! cheap. Colours are asked for the lines on screen and nothing else.
//!
//! What gets which colour comes from the rules each grammar ships (its highlights query). They
//! name things in a few dozen ways; [`Kind`] is the handful a theme has colours for.
use pado_index::Lang;
use ropey::Rope;
use std::ops::Range;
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

pub struct Syntax {
    parser: Parser,
    tree: Option<Tree>,
    /// The grammar's colouring rules and what each of its names stands for; None when it ships none.
    query: Option<(Query, Vec<Option<Kind>>)>,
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
        let lang = Lang::of(path)?;
        let grammar = lang.grammar();
        let mut parser = Parser::new();
        parser.set_language(&grammar).ok()?;
        // Rules that don't fit the grammar leave the file plain rather than failing it.
        let query = lang.highlights().and_then(|rules| Query::new(&grammar, &rules).ok()).map(|q| {
            let kinds = q.capture_names().iter().map(|name| Kind::of(name)).collect();
            (q, kinds)
        });
        let tree = parse(&mut parser, text, None);
        Some(Syntax { parser, tree, query })
    }

    /// The text changed: `edit` says where, `text` is how it reads now.
    pub fn edited(&mut self, edit: &InputEdit, text: &Rope) {
        if let Some(tree) = &mut self.tree {
            tree.edit(edit);
        }
        self.tree = parse(&mut self.parser, text, self.tree.as_ref());
    }

    /// The text changed in several places at once: `edits` in the order they were made.
    pub fn edited_many(&mut self, edits: &[InputEdit], text: &Rope) {
        if let Some(tree) = &mut self.tree {
            for edit in edits {
                tree.edit(edit);
            }
        }
        self.tree = parse(&mut self.parser, text, self.tree.as_ref());
    }

    /// Whether the tree has a part the parser could make no sense of (code being typed often does).
    pub fn has_errors(&self) -> bool {
        self.tree.as_ref().is_some_and(|t| t.root_node().has_error())
    }

    /// The coloured stretches of each line in `lines`, in order and never overlapping. Where two
    /// rules speak of the same code the inner one wins (an escape inside a string), and of two
    /// on the very same piece the one that comes later in the grammar's rules, as they are written.
    pub fn spans(&self, text: &Rope, lines: Range<usize>) -> Vec<Vec<Span>> {
        let lines = lines.start.min(text.len_lines())..lines.end.min(text.len_lines());
        let mut out = vec![vec![]; lines.len()];
        let (Some(tree), Some((query, kinds))) = (&self.tree, &self.query) else { return out };
        if lines.is_empty() {
            return out;
        }
        let from = text.line_to_byte(lines.start);
        let to = text.line_to_byte(lines.end);
        let mut cursor = QueryCursor::new();
        cursor.set_byte_range(from..to);
        // (bytes, how big the piece is, which rule): bigger pieces are laid down first.
        let mut found: Vec<(Range<usize>, usize, usize, Kind)> = vec![];
        let provider = |node: Node| text.byte_slice(node.byte_range()).chunks().map(str::as_bytes);
        let mut matches = cursor.matches(query, tree.root_node(), provider);
        while let Some(m) = matches.next() {
            for capture in m.captures() {
                let Some(kind) = kinds[capture.index as usize] else { continue };
                let range = capture.node.byte_range();
                // Some grammars file a number under their constants; a theme colours the two apart.
                let kind = if kind == Kind::Constant && range.start < text.len_bytes() && text.byte(range.start).is_ascii_digit() { Kind::Number } else { kind };
                if range.end > from && range.start < to {
                    found.push((range.clone(), range.len(), m.pattern_index, kind));
                }
            }
        }
        found.sort_by(|a, b| b.1.cmp(&a.1).then(a.2.cmp(&b.2)));
        // One slot per byte of the lines asked for; what is laid down later covers what was there.
        let mut paint: Vec<Option<Kind>> = vec![None; to - from];
        for (range, _, _, kind) in found {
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
        for path in ["a.rs", "a.ts", "a.tsx", "a.js", "a.py", "a.go", "A.java", "A.cs", "a.c", "a.cpp", "a.h", "a.rb", "a.php", "a.swift"] {
            let syntax = Syntax::new(path, &Rope::from_str("x")).unwrap();
            assert!(syntax.query.is_some(), "{path}: its colouring rules don't fit its grammar");
        }
        // Kotlin's grammar ships no rules: it parses, and is drawn plain.
        assert!(Syntax::new("a.kt", &Rope::from_str("fun x() {}")).unwrap().query.is_none());
        assert!(Syntax::new("notes.md", &Rope::from_str("# x")).is_none());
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
}
