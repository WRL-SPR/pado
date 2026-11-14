//! Single-line search: the text as typed or a regular expression, with or without regard to
//! case, anywhere or as a whole word. Positions use chars like the editor buffer.
use ropey::Rope;
use std::{ops::Range, sync::atomic::{AtomicBool, Ordering}};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub range: Range<usize>,
    pub line: usize,
    pub column: usize,
    pub preview: String,
}

/// One char as it is compared when case is ignored. Only chars whose lower case is one char are
/// folded, so a match is always as many chars long as what was typed and positions stay true.
fn fold(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

/// Whether `found` is `query` as the search understood it.
pub fn same(found: &str, query: &str, ignore_case: bool) -> bool {
    if ignore_case { found.chars().map(fold).eq(query.chars().map(fold)) } else { found == query }
}

/// [`find`], with a choice about case. Matches never overlap.
pub fn find_with(text: &Rope, query: &str, ignore_case: bool, limit: usize, cancel: &AtomicBool) -> Vec<Match> {
    if !ignore_case {
        return find(text, query, limit, cancel);
    }
    if query.is_empty() || query.contains(['\r', '\n']) { return vec![]; }
    let wanted: Vec<char> = query.chars().map(fold).collect();
    let mut out = vec![];
    let mut offset = 0;
    for (line, slice) in text.lines().enumerate() {
        if cancel.load(Ordering::Relaxed) { break; }
        let chars: Vec<char> = slice.chars().collect();
        let folded: Vec<char> = chars.iter().copied().map(fold).collect();
        let mut column = 0;
        while column + wanted.len() <= folded.len() {
            if folded[column..column + wanted.len()] != wanted[..] {
                column += 1;
                continue;
            }
            if cancel.load(Ordering::Relaxed) || out.len() >= limit { return out; }
            let preview: String = chars[column.saturating_sub(60)..(column + 140).min(chars.len())].iter().filter(|c| **c != '\r' && **c != '\n').collect();
            out.push(Match { range: offset + column..offset + column + wanted.len(), line, column, preview });
            column += wanted.len();
        }
        offset += chars.len();
    }
    out
}

/// How a search reads what was typed.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct How {
    pub ignore_case: bool,
    /// Only where it stands as a word of its own.
    pub word: bool,
    /// What was typed is a regular expression (the `regex` crate's kind: no look-around or
    /// back-references, and a search takes time in proportion to the text).
    pub regex: bool,
}

fn pattern(query: &str, how: How, whole: bool) -> Result<regex::Regex, String> {
    let inner = if how.regex { query.to_string() } else { regex::escape(query) };
    let full = if whole { format!("^(?:{inner})$") } else if how.word { format!(r"\b(?:{inner})\b") } else { inner };
    regex::RegexBuilder::new(&full).case_insensitive(how.ignore_case).size_limit(1 << 20).build().map_err(|_| "정규식이 올바르지 않아요".to_string())
}

/// [`find`], read the way `how` says. A regular expression that can't be read is an error; one
/// that matches nothing at a place (an empty match) finds nothing there.
pub fn find_how(text: &Rope, query: &str, how: How, limit: usize, cancel: &AtomicBool) -> Result<Vec<Match>, String> {
    if !how.word && !how.regex {
        return Ok(find_with(text, query, how.ignore_case, limit, cancel));
    }
    if query.is_empty() || query.contains(['\r', '\n']) { return Ok(vec![]); }
    let wanted = pattern(query, how, false)?;
    let mut out = vec![];
    let mut offset = 0;
    for (line, slice) in text.lines().enumerate() {
        if cancel.load(Ordering::Relaxed) { break; }
        let whole = slice.to_string();
        let text = whole.trim_end_matches(['\r', '\n']);
        let (mut byte, mut column) = (0, 0);
        for found in wanted.find_iter(text).filter(|m| !m.is_empty()) {
            if cancel.load(Ordering::Relaxed) || out.len() >= limit { return Ok(out); }
            column += text[byte..found.start()].chars().count();
            byte = found.start();
            let before: String = text[..byte].chars().rev().take(60).collect::<Vec<_>>().into_iter().rev().collect();
            let preview: String = before.chars().chain(text[byte..].chars().take(140)).collect();
            out.push(Match { range: offset + column..offset + column + found.as_str().chars().count(), line, column, preview });
        }
        offset += slice.len_chars();
    }
    Ok(out)
}

/// Whether `found` is still something the search would find: checked before a replacement is
/// made over it. (Whether it still stands as a word of its own is not something a piece of text
/// can say; the place is checked, not its neighbours.)
pub fn same_how(found: &str, query: &str, how: How) -> bool {
    if !how.word && !how.regex {
        return same(found, query, how.ignore_case);
    }
    pattern(query, how, true).is_ok_and(|p| p.is_match(found))
}

/// What goes in place of `found`. For a regular expression, `$1`, `${name}` and `$0` in `with`
/// stand for what its groups took at this place (`$$` is a dollar sign); otherwise, and when the
/// place no longer matches, `with` goes in as typed.
pub fn replacement(found: &str, query: &str, with: &str, how: How) -> String {
    if !how.regex {
        return with.to_string();
    }
    let Some(groups) = pattern(query, how, true).ok().and_then(|p| p.captures(found).map(|c| {
        let mut out = String::new();
        c.expand(with, &mut out);
        out
    })) else { return with.to_string() };
    // What a group took is one line's text; a replacement never brings a line break with it.
    groups.chars().filter(|c| *c != '\r' && *c != '\n').collect()
}

/// Bounded results; cancellation is checked between lines and matches.
/// An extra result lets callers say that the limit was reached.
pub fn find(text: &Rope, query: &str, limit: usize, cancel: &AtomicBool) -> Vec<Match> {
    if query.is_empty() || query.contains(['\r', '\n']) { return vec![]; }
    let mut out = vec![];
    let mut offset = 0;
    let length = query.chars().count();
    for (line, slice) in text.lines().enumerate() {
        if cancel.load(Ordering::Relaxed) { break; }
        let text = slice.to_string();
        let mut byte = 0;
        let mut column = 0;
        for (at, _) in text.match_indices(query) {
            if cancel.load(Ordering::Relaxed) || out.len() >= limit { return out; }
            column += text[byte..at].chars().count();
            byte = at;
            let before: String = text[..at].chars().rev().take(60).collect::<Vec<_>>().into_iter().rev().collect();
            let preview: String = before.chars().chain(text[at..].chars().take(140)).filter(|c| *c != '\r' && *c != '\n').collect();
            out.push(Match { range: offset+column..offset+column+length, line, column, preview });
        }
        offset += slice.len_chars();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ignoring_case_keeps_positions_and_never_overlaps() {
        let text = Rope::from_str("Needle needle NEEDLE\r\n한글 Ａａ aaa\n");
        let cancel = AtomicBool::new(false);
        let hits = find_with(&text, "needle", true, 10, &cancel);
        assert_eq!(hits.iter().map(|m| m.range.clone()).collect::<Vec<_>>(), [0..6, 7..13, 14..20]);
        assert!(hits.iter().all(|m| same(&text.slice(m.range.clone()).to_string(), "NEEDLE", true)));
        // With case, only the one that is typed that way.
        assert_eq!(find_with(&text, "needle", false, 10, &cancel).len(), 1);
        // Wide letters fold too; Hangul has no case and is found as it is.
        assert_eq!(find_with(&text, "ａａ", true, 10, &cancel)[0].range, 25..27);
        assert_eq!((find_with(&text, "한글", true, 10, &cancel)[0].line, find_with(&text, "한글", true, 10, &cancel)[0].column), (1, 0));
        // "aaa" holds "aa" once, not twice.
        assert_eq!(find_with(&text, "AA", true, 10, &cancel).iter().filter(|m| m.line == 1 && m.column > 4).count(), 1);
        assert!(!same("Needle", "needle", false) && same("Needle", "needle", true) && !same("Needl", "needle", true));
        assert_eq!(find_with(&text, "needle", true, 2, &cancel).len(), 2);
    }
    #[test]
    fn whole_words_and_regular_expressions() {
        let text = Rope::from_str("cat concat Cat cat_x\r\n한글 cat. (cat)\nab12 ab34\n");
        let cancel = AtomicBool::new(false);
        let ranges = |query: &str, how: How| find_how(&text, query, how, 50, &cancel).unwrap().into_iter().map(|m| m.range).collect::<Vec<_>>();
        let word = How { word: true, ..How::default() };
        // As a word of its own: not inside "concat" or "cat_x".
        assert_eq!(ranges("cat", word), [0..3, 25..28, 31..34]);
        assert_eq!(ranges("cat", How { word: true, ignore_case: true, ..How::default() }).len(), 4);
        // What is typed is not read as a pattern unless asked.
        assert!(ranges("c.t", How::default()).is_empty());
        let regex = How { regex: true, ..How::default() };
        assert_eq!(ranges("c.t", regex).len(), 5);
        let found = find_how(&text, r"ab\d+", regex, 50, &cancel).unwrap();
        assert_eq!(found.iter().map(|m| (m.line, m.column, m.range.clone())).collect::<Vec<_>>(), [(2, 0, 36..40), (2, 5, 41..45)]);
        assert_eq!(text.slice(found[1].range.clone()).to_string(), "ab34");
        // A match never takes the line's end with it, and an empty match finds nothing.
        assert_eq!(ranges("cat_x.*", regex), [15..20]);
        assert!(ranges("x*", regex).iter().all(|r| r.end > r.start));
        assert!(find_how(&text, "(", regex, 50, &cancel).is_err());
        assert_eq!(find_how(&text, "cat", word, 2, &cancel).unwrap().len(), 2);
        // Before a replacement: is what is there still what was looked for.
        assert!(same_how("ab99", r"ab\d+", regex) && !same_how("ab", r"ab\d+", regex) && !same_how("xab99", r"ab\d+", regex));
        assert!(same_how("Cat", "cat", How { word: true, ignore_case: true, ..How::default() }) && !same_how("Cat", "cat", word));
        assert!(same_how("c.t", "c.t", How::default()) && !same_how("cat", "c.t", How::default()));
        // A replacement can use what the groups took, only when it is a regular expression.
        assert_eq!(replacement("ab12", r"(ab)(\d+)", "$2-$1 $$ $0", regex), "12-ab $ ab12");
        assert_eq!(replacement("ab12", r"(?P<word>ab)\d+", "${word}!", regex), "ab!");
        // A group that isn't there puts nothing; a name runs on through letters and digits, so
        // "$1x" is the group "1x" and braces are needed to follow a number with a letter.
        assert_eq!(replacement("ab12", r"(ab)(\d+)", "${3}x", regex), "x");
        assert_eq!((replacement("ab12", r"(ab)(\d+)", "$1x", regex), replacement("ab12", r"(ab)(\d+)", "${1}x", regex)), (String::new(), "abx".to_string()));
        assert_eq!(replacement("$1", "$1", "$1", How::default()), "$1");
        assert_eq!(replacement("cat", "cat", "$0s", word), "$0s");
    }
    #[test]
    fn unicode_crlf_limits_cancellation_and_literal_case_are_preserved() {
        let text = Rope::from_str("한글🙂 한글\r\n[a] a A 한글\n");
        let cancel = AtomicBool::new(false);
        let hits = find(&text, "한글", 10, &cancel);
        assert_eq!(hits.iter().map(|m| m.range.clone()).collect::<Vec<_>>(), [0..2, 4..6, 16..18]);
        assert_eq!((hits[2].line, hits[2].column), (1, 8));
        assert_eq!(find(&text, "[a]", 10, &cancel).len(), 1);
        assert_eq!(find(&text, "A", 10, &cancel).len(), 1);
        assert_eq!(find(&text, "한글", 1, &cancel).len(), 1);
        assert!(find(&text, "", 10, &cancel).is_empty());
        cancel.store(true, Ordering::Relaxed);
        assert!(find(&text, "한글", 10, &cancel).is_empty());
        let long = Rope::from_str(&format!("{}needle", "가".repeat(2000)));
        let hit = find(&long, "needle", 1, &AtomicBool::new(false));
        assert_eq!(hit[0].range, 2000..2006);
        assert!(hit[0].preview.chars().count() <= 200 && hit[0].preview.contains("needle"));
    }
}
