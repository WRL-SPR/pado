//! Literal, single-line search, with or without regard to case. Positions use chars like the
//! editor buffer.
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
