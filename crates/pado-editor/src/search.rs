//! Literal, case-sensitive, single-line search. Positions use chars like the editor buffer.
use ropey::Rope;
use std::{ops::Range, sync::atomic::{AtomicBool, Ordering}};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    pub range: Range<usize>,
    pub line: usize,
    pub column: usize,
    pub preview: String,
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
