//! Snippets: a word typed and Tab pressed becomes a piece of code with places to fill in. The
//! body is VS Code's snippet syntax, the common part of it: `$1`, `${1:default}`, `${1|a,b|}`
//! (the first choice is taken), `$0`, a few `$TM_...` variables and `\$` for a plain `$`. The
//! places with one number are filled in together, one cursor in each; Tab and Shift+Tab go from
//! one number to the next and `$0` (or the end) is the last.
//!
//! Written from VS Code's documentation of the syntax. No editor's source was read for it.
use crate::Sel;
use ropey::Rope;
use std::collections::BTreeMap;
use std::ops::Range;
use tree_sitter::InputEdit;

/// One snippet: the words that call it up, and its body (lines joined with `\n`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snippet {
    pub name: String,
    pub prefixes: Vec<String>,
    pub body: String,
    pub description: String,
}

/// What the variables in a body stand for where it goes. Unknown ones become their name, as in
/// VS Code; one with a default (`${NAME:default}`) and no value takes the default.
#[derive(Clone, Debug, Default)]
pub struct Vars {
    /// The file's whole path; empty for a file not yet saved.
    pub path: String,
    pub selected: String,
    /// The line the cursor is on, from 0, and its text.
    pub line: usize,
    pub current_line: String,
    /// What the word before the cursor was (the prefix itself is gone by then).
    pub current_word: String,
}

impl Vars {
    fn get(&self, name: &str) -> Option<String> {
        let path = std::path::Path::new(&self.path);
        let some = |s: Option<&std::ffi::OsStr>| s.map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        Some(match name {
            "TM_FILENAME" => some(path.file_name()),
            "TM_FILENAME_BASE" => some(path.file_stem()),
            "TM_DIRECTORY" => path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
            "TM_FILEPATH" => self.path.clone(),
            "TM_SELECTED_TEXT" => self.selected.clone(),
            "TM_CURRENT_LINE" => self.current_line.clone(),
            "TM_CURRENT_WORD" => self.current_word.clone(),
            "TM_LINE_INDEX" => self.line.to_string(),
            "TM_LINE_NUMBER" => (self.line + 1).to_string(),
            _ => return None,
        })
    }
}

/// How the body is laid into the text: each new line takes the cursor line's indentation, a tab
/// in the body becomes one step of indentation, and line breaks are the file's own.
#[derive(Clone, Copy, Debug)]
pub struct Layout<'a> {
    pub indent: &'a str,
    pub unit: &'a str,
    pub eol: &'a str,
}

/// A body laid out: its text, and the places to fill in, number by number (the last is `$0`, or
/// the end when the body has none), in chars from where the text goes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expansion {
    pub text: String,
    pub stops: Vec<Vec<Range<usize>>>,
}

struct Parser<'a> {
    s: Vec<char>,
    i: usize,
    out: String,
    len: usize,
    stops: BTreeMap<u32, Vec<Range<usize>>>,
    /// The text of each number's placeholder, for its places that have none of their own.
    defaults: BTreeMap<u32, String>,
    vars: &'a Vars,
    layout: Layout<'a>,
}

impl Parser<'_> {
    fn peek(&self, at: usize) -> Option<char> {
        self.s.get(self.i + at).copied()
    }

    fn emit(&mut self, c: char) {
        match c {
            '\r' => {}
            '\n' => {
                let (eol, indent) = (self.layout.eol, self.layout.indent);
                self.out.push_str(eol);
                self.out.push_str(indent);
                self.len += eol.chars().count() + indent.chars().count();
            }
            '\t' => {
                self.out.push_str(self.layout.unit);
                self.len += self.layout.unit.chars().count();
            }
            c => {
                self.out.push(c);
                self.len += 1;
            }
        }
    }

    fn emit_str(&mut self, s: &str) {
        s.chars().for_each(|c| self.emit(c));
    }

    fn number(&mut self) -> Option<u32> {
        let start = self.i;
        while self.peek(0).is_some_and(|c| c.is_ascii_digit()) {
            self.i += 1;
        }
        (self.i > start).then(|| self.s[start..self.i].iter().collect::<String>().parse().ok()).flatten()
    }

    fn name(&mut self) -> Option<String> {
        let start = self.i;
        if !self.peek(0).is_some_and(|c| c.is_ascii_alphabetic() || c == '_') {
            return None;
        }
        while self.peek(0).is_some_and(|c| c.is_ascii_alphanumeric() || c == '_') {
            self.i += 1;
        }
        Some(self.s[start..self.i].iter().collect())
    }

    /// Text up to an unescaped `}` (taken) when `nested`, or to the end.
    fn body(&mut self, nested: bool) {
        while let Some(c) = self.peek(0) {
            match c {
                '}' if nested => {
                    self.i += 1;
                    return;
                }
                '\\' if self.peek(1).is_some_and(|n| matches!(n, '$' | '}' | '\\')) => {
                    self.emit(self.s[self.i + 1]);
                    self.i += 2;
                }
                '$' => {
                    let back = self.i;
                    self.i += 1;
                    if !self.dollar() {
                        self.i = back + 1;
                        self.emit('$');
                    }
                }
                c => {
                    self.emit(c);
                    self.i += 1;
                }
            }
        }
    }

    /// What follows a `$`; false when it is a plain `$`.
    fn dollar(&mut self) -> bool {
        if let Some(n) = self.number() {
            self.mirror(n);
            return true;
        }
        if let Some(name) = self.name() {
            self.variable(&name, false);
            return true;
        }
        if self.peek(0) != Some('{') {
            return false;
        }
        self.i += 1;
        if let Some(n) = self.number() {
            match self.peek(0) {
                Some('}') => {
                    self.i += 1;
                    self.mirror(n);
                }
                Some(':') => {
                    self.i += 1;
                    let start = self.len;
                    let from = self.out.len();
                    self.body(true);
                    self.defaults.entry(n).or_insert_with(|| self.out[from..].to_string());
                    self.stops.entry(n).or_default().push(start..self.len);
                }
                Some('|') => {
                    self.i += 1;
                    let choices = self.choices();
                    let start = self.len;
                    let first = choices.into_iter().next().unwrap_or_default();
                    self.emit_str(&first);
                    self.defaults.entry(n).or_insert(first);
                    self.stops.entry(n).or_default().push(start..self.len);
                }
                _ => return false,
            }
            return true;
        }
        let Some(name) = self.name() else { return false };
        match self.peek(0) {
            Some('}') => {
                self.i += 1;
                self.variable(&name, false);
            }
            Some(':') => {
                self.i += 1;
                self.variable(&name, true);
            }
            // A transform (`${NAME/regex/format/}`) is not done: the value goes in as it is.
            Some('/') => {
                let mut depth = 0;
                while let Some(c) = self.peek(0) {
                    self.i += 1;
                    match c {
                        '\\' => self.i += 1,
                        '{' => depth += 1,
                        '}' if depth == 0 => break,
                        '}' => depth -= 1,
                        _ => {}
                    }
                }
                self.variable(&name, false);
            }
            _ => return false,
        }
        true
    }

    /// `|a,b|}` after `${n`: the choices, unescaped.
    fn choices(&mut self) -> Vec<String> {
        let (mut all, mut one) = (vec![], String::new());
        while let Some(c) = self.peek(0) {
            self.i += 1;
            match c {
                '\\' if self.peek(0).is_some_and(|n| matches!(n, ',' | '|' | '\\' | '$' | '}')) => {
                    one.push(self.s[self.i]);
                    self.i += 1;
                }
                ',' => all.push(std::mem::take(&mut one)),
                '|' if self.peek(0) == Some('}') => {
                    self.i += 1;
                    break;
                }
                c => one.push(c),
            }
        }
        all.push(one);
        all
    }

    /// A place with no text of its own: it takes its number's placeholder text.
    fn mirror(&mut self, n: u32) {
        let start = self.len;
        if let Some(text) = self.defaults.get(&n).cloned() {
            // Laid out already: put in as it stands.
            self.len += text.chars().count();
            self.out.push_str(&text);
        }
        self.stops.entry(n).or_default().push(start..self.len);
    }

    /// A variable; `default` when its default text follows (up to `}`).
    fn variable(&mut self, name: &str, default: bool) {
        match self.vars.get(name) {
            Some(value) if !value.is_empty() || !default => {
                if default {
                    // The default is read past, not written.
                    let (out, len, stops) = (self.out.len(), self.len, self.stops.clone());
                    self.body(true);
                    self.out.truncate(out);
                    self.len = len;
                    self.stops = stops;
                }
                self.emit_str(&value);
            }
            Some(_) => self.body(true),
            None if default => self.body(true),
            None => self.emit_str(name),
        }
    }
}

/// Lays a body out: its text and where its places are.
pub fn expand(body: &str, layout: Layout, vars: &Vars) -> Expansion {
    let run = |defaults: BTreeMap<u32, String>| {
        let mut p = Parser { s: body.chars().collect(), i: 0, out: String::new(), len: 0, stops: BTreeMap::new(), defaults, vars, layout };
        p.body(false);
        p
    };
    // Twice: a `$1` before its `${1:text}` takes that text too.
    let first = run(BTreeMap::new());
    let p = run(first.defaults);
    let end = p.stops.get(&0).cloned().unwrap_or_else(|| vec![p.len..p.len]);
    let mut stops: Vec<Vec<Range<usize>>> = p.stops.into_iter().filter(|(n, _)| *n != 0).map(|(_, r)| r).collect();
    stops.push(end);
    Expansion { text: p.out, stops }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The snippet whose prefix the text ends with at `at`, the longest one, and where that prefix
/// is. A prefix that starts with a letter must start a word: `xfor` doesn't call up `for`.
pub fn find<'a>(snippets: &'a [Snippet], text: &Rope, at: usize) -> Option<(&'a Snippet, Range<usize>)> {
    let at = at.min(text.len_chars());
    snippets
        .iter()
        .flat_map(|s| s.prefixes.iter().map(move |p| (s, p)))
        .filter_map(|(s, p)| {
            let n = p.chars().count();
            if n == 0 || n > at || !text.slice(at - n..at).chars().eq(p.chars()) {
                return None;
            }
            let starts_word = p.chars().next().is_some_and(is_word);
            if starts_word && at > n && is_word(text.char(at - n - 1)) {
                return None;
            }
            Some((s, at - n..at, n))
        })
        .max_by_key(|(_, _, n)| *n)
        .map(|(s, r, _)| (s, r))
}

/// What Tab does, first to last: take the suggestion on screen, go to the snippet's next place,
/// lay out the snippet whose prefix is before the cursor, or indent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabAction {
    Accept,
    NextStop,
    Expand,
    Indent,
}

pub fn tab_action(suggestion: bool, in_snippet: bool, prefix_before: bool) -> TabAction {
    if suggestion {
        TabAction::Accept
    } else if in_snippet {
        TabAction::NextStop
    } else if prefix_before {
        TabAction::Expand
    } else {
        TabAction::Indent
    }
}

/// A snippet being filled in: its places in the text, which number is being filled, and the
/// text as it was last told of, to read the next edit against.
#[derive(Clone, Debug)]
pub struct Session {
    stops: Vec<Vec<Range<usize>>>,
    at: usize,
    seen: Rope,
}

impl Session {
    /// The snippet laid out at `start` is in `text`.
    pub fn start(expansion: &Expansion, start: usize, text: &Rope) -> Session {
        let stops: Vec<Vec<Range<usize>>> = expansion.stops.iter().map(|rs| rs.iter().map(|r| r.start + start..r.end + start).collect()).collect();
        Session { stops, at: 0, seen: text.clone() }
    }

    /// The cursors for the place being filled: its text selected, one cursor for each.
    pub fn sels(&self) -> Vec<Sel> {
        self.stops[self.at].iter().map(|r| Sel { anchor: r.start, head: r.end }).collect()
    }

    /// At the last place (`$0` or the end): nothing is left to fill in.
    pub fn done(&self) -> bool {
        self.at + 1 >= self.stops.len()
    }

    pub fn next(&mut self) -> Vec<Sel> {
        self.at = (self.at + 1).min(self.stops.len() - 1);
        self.sels()
    }

    pub fn prev(&mut self) -> Vec<Sel> {
        self.at = self.at.saturating_sub(1);
        self.sels()
    }

    /// Whether `text` is still the text this session was last told of.
    pub fn current(&self, text: &Rope) -> bool {
        self.seen.len_chars() == text.len_chars() && self.seen == *text
    }

    /// The text changed (`edits` as `pado_editor::buffer::Done` gives them); the places move with
    /// it. False when an edit fell outside the place being filled, which ends the snippet.
    pub fn edited(&mut self, edits: &[InputEdit], text: &Rope) -> bool {
        // In chars: each edit's start and end in the text before, and how many chars came in.
        // The edits come last place first, so each one's start is counted in the text before;
        // in the text after, the places before it (later in the list) have moved it.
        let mut later_bytes: isize = edits.iter().map(|e| e.new_end_byte as isize - e.old_end_byte as isize).sum();
        let mut changes = vec![];
        for e in edits {
            later_bytes -= e.new_end_byte as isize - e.old_end_byte as isize;
            let after = (e.start_byte as isize + later_bytes) as usize;
            let len = text.len_bytes();
            let inserted = text.byte_to_char((after + e.new_end_byte - e.start_byte).min(len)) - text.byte_to_char(after.min(len));
            let seen = self.seen.len_bytes();
            changes.push((self.seen.byte_to_char(e.start_byte.min(seen))..self.seen.byte_to_char(e.old_end_byte.min(seen)), inserted));
        }
        self.seen = text.clone();
        changes.into_iter().all(|(range, inserted)| self.change(range, inserted))
    }

    /// One change, counted in the text before it; the changes after it are already in. The place
    /// it falls in grows by it, and so does a place around that one (`${1:a ${2:b}}`); a place
    /// that was typed over is left at the end of what came in.
    fn change(&mut self, range: Range<usize>, inserted: usize) -> bool {
        let (s, e) = (range.start, range.end);
        let Some(held) = self.stops[self.at].iter().find(|r| r.start <= s && e <= r.end).cloned() else { return false };
        let by = inserted as isize - (e - s) as isize;
        // A point where text was only inserted stays before it unless it `grows`.
        let map = |p: usize, grows: bool| if p < s || (p == s && !grows) { p } else if p >= e { (p as isize + by) as usize } else { s };
        for r in self.stops.iter_mut().flatten() {
            let around = r.start <= held.start && held.end <= r.end;
            *r = if !around && r.start < e && r.end > s { s + inserted..s + inserted } else { map(r.start, !around)..map(r.end, around || r.start == r.end) };
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Buffer;

    const LF: Layout = Layout { indent: "", unit: "    ", eol: "\n" };

    fn lay(body: &str) -> Expansion {
        expand(body, LF, &Vars::default())
    }

    /// The text with each place's number shown: `[1:text]`, `[0:]` for the end.
    fn marked(e: &Expansion) -> String {
        let last = e.stops.len() - 1;
        // At one spot a place that ends comes first, then one that starts; an empty one opens
        // and closes in between.
        let mut marks: Vec<(usize, u8, String)> = vec![];
        for (i, rs) in e.stops.iter().enumerate() {
            let n = if i == last { 0 } else { i + 1 };
            for r in rs {
                marks.push((r.start, 1, format!("[{n}:")));
                marks.push((r.end, if r.is_empty() { 2 } else { 0 }, "]".into()));
            }
        }
        marks.sort_by_key(|(at, order, _)| (*at, *order));
        let chars: Vec<char> = e.text.chars().collect();
        let (mut out, mut at) = (String::new(), 0);
        for (pos, _, m) in marks {
            out.extend(&chars[at..pos]);
            at = pos;
            out.push_str(&m);
        }
        out.extend(&chars[at..]);
        out
    }

    #[test]
    fn places_placeholders_and_choices() {
        assert_eq!(marked(&lay("for ${1:i} in ${2:items} {$0}")), "for [1:i] in [2:items] {[0:]}");
        // No `$0`: the end is the last place. `${1}` is `$1`.
        assert_eq!(lay("f(${1}, $2)"), Expansion { text: "f(, )".into(), stops: vec![vec![2..2], vec![4..4], vec![5..5]] });
        // A choice is its first value.
        assert_eq!(marked(&lay("let ${1|mut,const|} x")), "let [1:mut] x[0:]");
        // Places are taken by number, not by where they stand.
        assert_eq!(lay("$2 $1").stops, vec![vec![1..1], vec![0..0], vec![1..1]]);
        // A placeholder inside another.
        assert_eq!(lay("${1:a ${2:b}}").stops, vec![vec![0..3], vec![2..3], vec![3..3]]);
    }

    #[test]
    fn a_number_used_twice_is_one_place_in_two_spots() {
        // The text of `${1:name}` goes to `$1` too, before it or after.
        assert_eq!(marked(&lay("$1 = ${1:name}; $1")), "[1:name] = [1:name]; [1:name][0:]");
        assert_eq!(lay("<${1:div}>$0</$1>").stops[0], vec![1..4, 7..10]);
    }

    #[test]
    fn escapes_and_plain_dollars() {
        assert_eq!(lay(r"cost \$1 \} \\ $ 5$").text, r"cost $1 } \ $ 5$");
        assert_eq!(lay(r"${1:a\}b}").text, "a}b");
        assert_eq!(lay(r"${1|a\,b,c|}").text, "a,b");
        assert_eq!(lay(r"\$1").stops, vec![vec![2..2]]);
    }

    #[test]
    fn variables_take_the_file_and_the_line() {
        let vars = Vars { path: "C:/src/app/main.rs".into(), selected: "x + 1".into(), line: 4, current_line: "  go".into(), current_word: String::new() };
        let e = expand("// $TM_FILENAME (${TM_FILENAME_BASE}) line $TM_LINE_NUMBER: ${TM_SELECTED_TEXT}", LF, &vars);
        assert_eq!(e.text, "// main.rs (main) line 5: x + 1");
        // An empty one takes its default; an unknown one is its name.
        assert_eq!(expand("${TM_CURRENT_WORD:word} $NOPE ${NOPE:dflt}", LF, &vars).text, "word NOPE dflt");
        let skipped = expand("${TM_FILENAME:skipped ${1:x}}", LF, &vars);
        assert_eq!((skipped.text.as_str(), skipped.stops.len()), ("main.rs", 1));
        // A transform isn't done; the value goes in as it is.
        assert_eq!(expand("${TM_FILENAME/(.*)/${1:/upcase}/}!", LF, &vars).text, "main.rs!");
    }

    #[test]
    fn lines_take_the_indentation_and_the_line_break_of_the_file() {
        let crlf = Layout { indent: "  ", unit: "\t", eol: "\r\n" };
        let e = expand("if ${1:x} {\n\t$0\n}", crlf, &Vars::default());
        assert_eq!(e.text, "if x {\r\n  \t\r\n  }");
        // The places are counted in the laid-out text: the end is after "\r\n  \t".
        assert_eq!(e.stops, vec![vec![3..4], vec![11..11]]);
        let spaces = Layout { indent: "    ", unit: "  ", eol: "\n" };
        assert_eq!(expand("a\n\tb\r\nc", spaces, &Vars::default()).text, "a\n      b\n    c");
    }

    fn snippet(prefix: &str) -> Snippet {
        Snippet { name: prefix.into(), prefixes: vec![prefix.into()], body: prefix.into(), description: String::new() }
    }

    #[test]
    fn the_prefix_is_found_before_the_cursor() {
        let all = [snippet("for"), snippet("fore"), snippet("!html"), snippet("log")];
        let text = Rope::from_str("  fore xfor a!html\nlog");
        let name = |at: usize| find(&all, &text, at).map(|(s, r)| (s.name.clone(), r));
        assert_eq!(name(6), Some(("fore".into(), 2..6)));
        assert_eq!(name(5), Some(("for".into(), 2..5)));
        // Inside a longer word it isn't one; one that starts with a sign needs no word break.
        assert_eq!(name(11), None);
        assert_eq!(name(18), Some(("!html".into(), 13..18)));
        assert_eq!(name(text.len_chars()), Some(("log".into(), 19..22)));
        assert_eq!(name(0), None);
    }

    #[test]
    fn tab_takes_a_suggestion_then_a_place_then_a_prefix_then_indents() {
        use TabAction::*;
        assert_eq!(tab_action(true, true, true), Accept);
        assert_eq!(tab_action(true, false, false), Accept);
        assert_eq!(tab_action(false, true, true), NextStop);
        assert_eq!(tab_action(false, true, false), NextStop);
        assert_eq!(tab_action(false, false, true), Expand);
        assert_eq!(tab_action(false, false, false), Indent);
    }

    /// Lays `body` out over the prefix `fn` that ends at the `|` in `marked`, as the shell does.
    fn start(marked: &str, body: &str, layout: Layout) -> (Buffer, Session) {
        let at = marked.chars().position(|c| c == '|').unwrap();
        let mut buffer = Buffer::from_text(&marked.replace('|', ""));
        let all = [Snippet { name: "s".into(), prefixes: vec!["fn".into()], body: body.into(), description: String::new() }];
        let (s, range) = find(&all, buffer.text(), at).unwrap();
        let e = expand(&s.body, layout, &Vars::default());
        buffer.edit_many(&[(range.clone(), e.text.clone())]);
        let session = Session::start(&e, range.start, buffer.text());
        (buffer, session)
    }

    /// Types `new` over every cursor's selection, and tells the session.
    fn type_in(buffer: &mut Buffer, session: &mut Session, sels: &[Sel], new: &str) -> (Vec<Sel>, bool) {
        let done = buffer.edit_many(&sels.iter().map(|s| (s.range(), new.to_string())).collect::<Vec<_>>());
        let kept = session.edited(&done.edits, buffer.text());
        (done.cursors.iter().map(|c| Sel::caret(*c)).collect(), kept)
    }

    fn picked(buffer: &Buffer, sels: &[Sel]) -> Vec<String> {
        sels.iter().map(|s| buffer.text().slice(s.range()).to_string()).collect()
    }

    #[test]
    fn tab_goes_from_place_to_place_and_typing_fills_each_spot_of_one() {
        let (mut buffer, mut session) = start("x\nfn|\n", "fn ${1:name}(${2:arg}) -> $1 {\n\t$0\n}", LF);
        assert_eq!(buffer.text().to_string(), "x\nfn name(arg) -> name {\n    \n}\n");
        // The first place is both "name"s, selected: one cursor in each.
        let sels = session.sels();
        assert_eq!(picked(&buffer, &sels), ["name", "name"]);
        let (sels, kept) = type_in(&mut buffer, &mut session, &sels, "가나");
        assert!(kept);
        let (_, kept) = type_in(&mut buffer, &mut session, &sels, "다");
        assert!(kept);
        assert_eq!(buffer.text().to_string(), "x\nfn 가나다(arg) -> 가나다 {\n    \n}\n");
        assert!(session.current(buffer.text()));
        // The places moved with the text.
        let sels = session.next();
        assert_eq!(picked(&buffer, &sels), ["arg"]);
        assert!(!session.done());
        assert_eq!(picked(&buffer, &session.prev()), ["가나다", "가나다"]);
        session.next();
        // The last place, `$0`, ends it.
        let end = session.next();
        assert!(session.done());
        assert_eq!(end, vec![Sel::caret("x\nfn 가나다(arg) -> 가나다 {\n    ".chars().count())]);
    }

    #[test]
    fn an_edit_outside_the_place_ends_the_snippet() {
        let (mut buffer, mut session) = start("fn|", "${1:a} ${2:b}", LF);
        // At the start of "a" is inside the first place.
        let (_, kept) = type_in(&mut buffer, &mut session, &[Sel::caret(0)], "z");
        assert!(kept);
        let (_, kept) = type_in(&mut buffer, &mut session, &[Sel::caret(3)], "y");
        assert!(!kept);
    }

    #[test]
    fn deleting_a_placeholder_keeps_the_places_after_it() {
        let (mut buffer, mut session) = start("fn|", "${1:abc}$2!", LF);
        let sels = session.sels();
        let (_, kept) = type_in(&mut buffer, &mut session, &sels, "");
        assert!(kept);
        assert_eq!(buffer.text().to_string(), "!");
        assert_eq!(session.next(), vec![Sel::caret(0)]);
        // Typing at the end of a place grows it, not the empty place right after it.
        let (mut buffer, mut session) = start("fn|", "${1:a}$2;", LF);
        type_in(&mut buffer, &mut session, &[Sel::caret(1)], "b");
        assert_eq!(picked(&buffer, &session.sels()), ["ab"]);
        assert_eq!(session.next(), vec![Sel::caret(2)]);
        // A nested place goes when the place around it is typed over.
        let (mut buffer, mut session) = start("fn|", "${1:a ${2:b}}c", LF);
        let sels = session.sels();
        type_in(&mut buffer, &mut session, &sels, "xy");
        assert_eq!(buffer.text().to_string(), "xyc");
        assert_eq!(session.next(), vec![Sel::caret(2)]);
    }

    #[test]
    fn indentation_and_crlf_of_the_line_are_kept() {
        let crlf = Layout { indent: "    ", unit: "    ", eol: "\r\n" };
        let (buffer, mut session) = start("a\r\n    fn|\r\n", "if ${1:c} {\n\t$0\n}", crlf);
        assert_eq!(buffer.text().to_string(), "a\r\n    if c {\r\n        \r\n    }\r\n");
        assert_eq!(picked(&buffer, &session.sels()), ["c"]);
        assert_eq!(session.next(), vec![Sel::caret("a\r\n    if c {\r\n        ".chars().count())]);
    }
}
