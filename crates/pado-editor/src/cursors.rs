//! Several cursors at once, and what is done to whole lines: adding a cursor on the next line or
//! at the next place the selected word appears, and moving, copying or deleting the lines the
//! cursors are on. Each returns what to change and where the cursors are afterwards; the buffer
//! applies it as one edit, so one undo takes it back.
use ropey::Rope;
use std::ops::Range;

/// A selection, in chars: `anchor` stays, `head` is the cursor. Equal for a bare cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sel {
    pub anchor: usize,
    pub head: usize,
}

impl Sel {
    pub fn caret(at: usize) -> Sel {
        Sel { anchor: at, head: at }
    }
    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }
    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

/// What an operation changes and where the cursors are once it has: the edits are counted in the
/// text as it was, the selections in the text as it will be.
pub type Outcome = (Vec<(Range<usize>, String)>, Vec<Sel>);

/// The selections in order, with any that overlap or sit on the same spot made one. The order
/// they were given in is lost; a shell that has a "main" cursor finds it again by position.
pub fn normalize(mut sels: Vec<Sel>) -> Vec<Sel> {
    sels.sort_by_key(|s| (s.range().start, s.range().end));
    let mut out: Vec<Sel> = vec![];
    for s in sels {
        match out.last_mut() {
            Some(last) if s.range().start < last.range().end || (s.range().start == last.range().start) || (s.range().start == last.range().end && (s.is_empty() || last.is_empty())) => {
                let (start, end) = (last.range().start, last.range().end.max(s.range().end));
                // The merged selection points the way the later one did.
                *last = if s.head < s.anchor { Sel { anchor: end, head: start } } else { Sel { anchor: start, head: end } };
            }
            _ => out.push(s),
        }
    }
    out
}

/// A line's length in chars, without its line break.
pub fn line_len(text: &Rope, line: usize) -> usize {
    let l = text.line(line);
    let mut n = l.len_chars();
    while n > 0 && matches!(l.char(n - 1), '\n' | '\r') {
        n -= 1;
    }
    n
}

fn line_text(text: &Rope, line: usize) -> String {
    text.line(line).chars().take(line_len(text, line)).collect()
}

/// The line break the text uses.
fn eol(text: &Rope) -> &'static str {
    let first = text.line(0);
    let n = first.len_chars();
    if n >= 2 && first.char(n - 2) == '\r' { "\r\n" } else { "\n" }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The word a cursor is in or beside; empty when it is beside none.
pub fn word_at(text: &Rope, at: usize) -> Range<usize> {
    let len = text.len_chars();
    let at = at.min(len);
    let (mut start, mut end) = (at, at);
    while start > 0 && is_word(text.char(start - 1)) {
        start -= 1;
    }
    while end < len && is_word(text.char(end)) {
        end += 1;
    }
    start..end
}

/// What kind of char a word move stops between: a line break is a stop of its own, spaces and
/// tabs are skipped, and a word and a run of punctuation are each one step.
#[derive(PartialEq)]
enum Class {
    Break,
    Space,
    Word,
    Mark,
}

fn class(c: char) -> Class {
    match c {
        '\n' | '\r' => Class::Break,
        ' ' | '\t' => Class::Space,
        c if is_word(c) => Class::Word,
        _ => Class::Mark,
    }
}

/// Where Ctrl+→ lands from `at`: past the spaces after it and then the end of the word (or run of
/// punctuation) that follows. At the end of a line it goes over the line break only.
pub fn word_right(text: &Rope, at: usize) -> usize {
    let len = text.len_chars();
    let mut i = at.min(len);
    if i < len && class(text.char(i)) == Class::Break {
        return if text.char(i) == '\r' && i + 1 < len && text.char(i + 1) == '\n' { i + 2 } else { i + 1 };
    }
    while i < len && class(text.char(i)) == Class::Space {
        i += 1;
    }
    if i < len && class(text.char(i)) != Class::Break {
        let kind = class(text.char(i));
        while i < len && class(text.char(i)) == kind {
            i += 1;
        }
    }
    i
}

/// Where Ctrl+← lands from `at`: back over the spaces before it and then to the start of the
/// word (or run of punctuation) before them. At the start of a line it goes over the line break
/// only.
pub fn word_left(text: &Rope, at: usize) -> usize {
    let mut i = at.min(text.len_chars());
    if i > 0 && class(text.char(i - 1)) == Class::Break {
        return if text.char(i - 1) == '\n' && i > 1 && text.char(i - 2) == '\r' { i - 2 } else { i - 1 };
    }
    while i > 0 && class(text.char(i - 1)) == Class::Space {
        i -= 1;
    }
    if i > 0 && class(text.char(i - 1)) != Class::Break {
        let kind = class(text.char(i - 1));
        while i > 0 && class(text.char(i - 1)) == kind {
            i -= 1;
        }
    }
    i
}

/// One more cursor on the line below the lowest one (or above the highest), in the same column
/// as far as that line reaches. None when there is no such line.
pub fn add_on_next_line(text: &Rope, sels: &[Sel], down: bool) -> Option<Vec<Sel>> {
    let from = if down { sels.iter().max_by_key(|s| s.head)? } else { sels.iter().min_by_key(|s| s.head)? };
    let line = text.char_to_line(from.head);
    let col = from.head - text.line_to_char(line);
    let target = if down { (line + 1 < text.len_lines()).then_some(line + 1)? } else { line.checked_sub(1)? };
    let mut out = sels.to_vec();
    out.push(Sel::caret(text.line_to_char(target) + col.min(line_len(text, target))));
    Some(normalize(out))
}

/// Selects the word under a bare cursor; with a word already selected, also selects the next
/// place it appears (going round to the top), each one becoming a cursor of its own. None when
/// there is nothing to select or every place is already selected.
pub fn add_next_occurrence(text: &Rope, sels: &[Sel]) -> Option<Vec<Sel>> {
    let last = *sels.iter().max_by_key(|s| s.range().start)?;
    if last.is_empty() {
        let word = word_at(text, last.head);
        if word.is_empty() {
            return None;
        }
        let mut out: Vec<Sel> = sels.iter().filter(|s| **s != last).copied().collect();
        out.push(Sel { anchor: word.start, head: word.end });
        return Some(normalize(out));
    }
    let needle: Vec<char> = text.slice(last.range()).chars().collect();
    let len = text.len_chars();
    if needle.is_empty() || needle.len() > len {
        return None;
    }
    let taken = |at: usize| sels.iter().any(|s| s.range().start == at && s.range().end == at + needle.len());
    let matches_at = |at: usize| at + needle.len() <= len && text.slice(at..at + needle.len()).chars().eq(needle.iter().copied());
    // From the end of the last selection to the end, then from the top.
    let found = (last.range().end..=len - needle.len()).chain(0..last.range().start).find(|at| !taken(*at) && matches_at(*at))?;
    let mut out = sels.to_vec();
    out.push(Sel { anchor: found, head: found + needle.len() });
    Some(normalize(out))
}

/// The runs of lines the selections touch, first to last line of each, with the ones that are
/// next to each other joined.
pub(crate) fn blocks(text: &Rope, sels: &[Sel]) -> Vec<(usize, usize)> {
    let mut lines: Vec<(usize, usize)> = sels
        .iter()
        .map(|s| {
            let r = s.range();
            let first = text.char_to_line(r.start);
            let mut last = text.char_to_line(r.end);
            // A selection that ends at the very start of a line doesn't hold that line.
            if last > first && r.end == text.line_to_char(last) {
                last -= 1;
            }
            (first, last)
        })
        .collect();
    lines.sort();
    let mut out: Vec<(usize, usize)> = vec![];
    for (a, b) in lines {
        match out.last_mut() {
            Some(last) if a <= last.1 + 1 => last.1 = last.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// The chars of lines `a..=b`, without the last one's line break.
fn span(text: &Rope, a: usize, b: usize) -> Range<usize> {
    text.line_to_char(a)..text.line_to_char(b) + line_len(text, b)
}

fn shifted(sel: &Sel, by: isize) -> Sel {
    Sel { anchor: (sel.anchor as isize + by) as usize, head: (sel.head as isize + by) as usize }
}

/// Moves the lines the cursors are on up or down by one, the cursors with them. None when a
/// line is already at the top (or bottom).
pub fn move_lines(text: &Rope, sels: &[Sel], up: bool) -> Option<Outcome> {
    let blocks = blocks(text, sels);
    let br = eol(text);
    let mut edits = vec![];
    let mut out = sels.to_vec();
    for &(a, b) in &blocks {
        // The line that changes places with the block.
        let other = if up { a.checked_sub(1)? } else { (b + 1 < text.len_lines()).then_some(b + 1)? };
        let (first, last) = if up { (other, b) } else { (a, other) };
        let block: Vec<String> = (a..=b).map(|l| line_text(text, l)).collect();
        let other_text = line_text(text, other);
        let new = if up { format!("{}{br}{}", block.join(br), other_text) } else { format!("{}{br}{}", other_text, block.join(br)) };
        edits.push((span(text, first, last), new));
        // Every cursor in the block goes along: by the other line's length and one line break.
        let by = (other_text.chars().count() + br.len()) as isize * if up { -1 } else { 1 };
        let held = span(text, a, b);
        for (sel, old) in out.iter_mut().zip(sels) {
            if old.range().start >= held.start && old.range().end <= held.end {
                *sel = shifted(old, by);
            }
        }
    }
    Some((edits, out))
}

/// Copies the lines the cursors are on to just below them; the cursors go to the copy.
pub fn duplicate_lines(text: &Rope, sels: &[Sel]) -> Outcome {
    let br = eol(text);
    let mut edits = vec![];
    let mut out = sels.to_vec();
    let mut added = 0;
    for (a, b) in blocks(text, sels) {
        let held = span(text, a, b);
        let copy = format!("{br}{}", text.slice(held.clone()));
        let by = copy.chars().count();
        added += by;
        for (sel, old) in out.iter_mut().zip(sels) {
            if old.range().start >= held.start && old.range().end <= held.end {
                // Past every copy made above it, and its own.
                *sel = shifted(old, added as isize);
            }
        }
        edits.push((held.end..held.end, copy));
    }
    (edits, out)
}

/// Deletes the lines the cursors are on; one cursor is left where each run of lines was.
pub fn delete_lines(text: &Rope, sels: &[Sel]) -> Outcome {
    let mut edits = vec![];
    let mut out = vec![];
    let mut removed = 0;
    let last_line = text.len_lines().saturating_sub(1);
    for (a, b) in blocks(text, sels) {
        let held = span(text, a, b);
        // With the line break after it; the last lines of the text take the one before instead.
        let range = if b < last_line { held.start..text.line_to_char(b + 1) } else if a > 0 { text.line_to_char(a - 1) + line_len(text, a - 1)..held.end } else { held.clone() };
        let at = if b < last_line || a == 0 { range.start } else { text.line_to_char(a - 1) };
        out.push(Sel::caret(at - removed.min(at)));
        removed += range.end - range.start;
        edits.push((range, String::new()));
    }
    (edits, normalize(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Buffer;

    /// Runs an operation on text where `|` marks cursors and `[` `]` a selection (cursor at `]`),
    /// and shows the result the same way.
    fn run(marked: &str, op: impl Fn(&Rope, &[Sel]) -> Option<Outcome>) -> Option<String> {
        let (text, sels) = parse(marked);
        let mut buffer = Buffer::from_text(&text);
        let (edits, sels) = op(buffer.text(), &sels)?;
        buffer.edit_many(&edits);
        Some(show(&buffer.text().to_string(), &sels))
    }

    fn parse(marked: &str) -> (String, Vec<Sel>) {
        let (mut text, mut sels, mut open) = (String::new(), vec![], None);
        for c in marked.chars() {
            let at = text.chars().count();
            match c {
                '|' => sels.push(Sel::caret(at)),
                '[' => open = Some(at),
                ']' => sels.push(Sel { anchor: open.take().unwrap(), head: at }),
                c => text.push(c),
            }
        }
        (text, sels)
    }

    fn show(text: &str, sels: &[Sel]) -> String {
        let mut marks: Vec<(usize, char)> = vec![];
        for s in sels {
            if s.is_empty() {
                marks.push((s.head, '|'));
            } else {
                marks.push((s.range().start, '['));
                marks.push((s.range().end, ']'));
            }
        }
        marks.sort_by_key(|m| (m.0, m.1 == '['));
        let mut out = String::new();
        let mut chars = text.chars();
        let mut at = 0;
        for (pos, mark) in marks {
            while at < pos {
                out.extend(chars.next());
                at += 1;
            }
            out.push(mark);
        }
        out.extend(chars);
        out
    }

    fn sels_only(marked: &str, op: impl Fn(&Rope, &[Sel]) -> Option<Vec<Sel>>) -> Option<String> {
        let (text, sels) = parse(marked);
        op(&Rope::from_str(&text), &sels).map(|s| show(&text, &s))
    }

    #[test]
    fn selections_that_meet_become_one() {
        let n = |v: Vec<(usize, usize)>| normalize(v.into_iter().map(|(a, h)| Sel { anchor: a, head: h }).collect()).iter().map(|s| (s.anchor, s.head)).collect::<Vec<_>>();
        assert_eq!(n(vec![(5, 5), (1, 3), (2, 4), (5, 5)]), [(1, 4), (5, 5)]);
        // Two selections that only touch stay two; a cursor at a selection's edge is part of it.
        assert_eq!(n(vec![(0, 2), (2, 4)]), [(0, 2), (2, 4)]);
        assert_eq!(n(vec![(0, 2), (2, 2)]), [(0, 2)]);
        // Merged, it points the way the later one did.
        assert_eq!(n(vec![(1, 3), (4, 2)]), [(4, 1)]);
    }

    #[test]
    fn a_cursor_is_added_on_the_next_line_in_the_same_column() {
        let down = |t: &Rope, s: &[Sel]| add_on_next_line(t, s, true);
        let up = |t: &Rope, s: &[Sel]| add_on_next_line(t, s, false);
        assert_eq!(sels_only("ab|cd\nxyz\nq\n", down).as_deref(), Some("ab|cd\nxy|z\nq\n"));
        // A shorter line takes it at its end; again, and it goes one further down.
        assert_eq!(sels_only("ab|cd\nxy|z\nq\n", down).as_deref(), Some("ab|cd\nxy|z\nq|\n"));
        assert_eq!(sels_only("ab\nxy|z\n", up).as_deref(), Some("ab|\nxy|z\n"));
        assert_eq!(sels_only("a|b\n", up), None);
    }

    #[test]
    fn the_next_place_a_word_appears_gets_a_cursor_too() {
        let next = |t: &Rope, s: &[Sel]| add_next_occurrence(t, s);
        // First the word under the cursor, then each next one, going round to the top.
        assert_eq!(sels_only("let it = i|tem + it;\n", next).as_deref(), Some("let it = [item] + it;\n"));
        assert_eq!(sels_only("it, [it], it\n", next).as_deref(), Some("it, [it], [it]\n"));
        assert_eq!(sels_only("it, [it], [it]\n", next).as_deref(), Some("[it], [it], [it]\n"));
        assert_eq!(sels_only("[it], [it], [it]\n", next), None);
        assert_eq!(sels_only("a | b\n", next), None);
        assert_eq!(word_at(&Rope::from_str("가나_1 x"), 2), 0..4);
    }

    #[test]
    fn lines_move_with_their_cursors() {
        let up = |t: &Rope, s: &[Sel]| move_lines(t, s, true);
        let down = |t: &Rope, s: &[Sel]| move_lines(t, s, false);
        assert_eq!(run("one\ntw|o\nthree\n", up).as_deref(), Some("tw|o\none\nthree\n"));
        assert_eq!(run("one\ntw|o\nthree\n", down).as_deref(), Some("one\nthree\ntw|o\n"));
        // A selection over two lines moves both; the last line of a text without a final break too.
        assert_eq!(run("a\nb[b\ncc]c\nd", down).as_deref(), Some("a\nd\nb[b\ncc]c"));
        assert_eq!(run("a\nb\nc|", up).as_deref(), Some("a\nc|\nb"));
        // Two cursors on lines apart move each its own line.
        assert_eq!(run("a\n|b\nc\n|d\n", up).as_deref(), Some("|b\na\n|d\nc\n"));
        // Nowhere to go.
        assert_eq!(run("|a\nb\n", up), None);
        assert_eq!(run("a\n|b", down), None);
        // Windows line breaks are kept.
        assert_eq!(run("a\r\n|b\r\nc\r\n", up).as_deref(), Some("|b\r\na\r\nc\r\n"));
    }

    #[test]
    fn lines_are_copied_below_and_deleted() {
        let dup = |t: &Rope, s: &[Sel]| Some(duplicate_lines(t, s));
        let del = |t: &Rope, s: &[Sel]| Some(delete_lines(t, s));
        assert_eq!(run("a\nb|b\nc\n", dup).as_deref(), Some("a\nbb\nb|b\nc\n"));
        assert_eq!(run("a\n[b\nc]", dup).as_deref(), Some("a\nb\nc\n[b\nc]"));
        assert_eq!(run("|a\nb\n|c\n", dup).as_deref(), Some("a\n|a\nb\nc\n|c\n"));
        assert_eq!(run("a\nb|b\nc\n", del).as_deref(), Some("a\n|c\n"));
        // The last line goes with the break before it; the only line just empties.
        assert_eq!(run("a\nb|", del).as_deref(), Some("|a"));
        assert_eq!(run("on|ly", del).as_deref(), Some("|"));
        assert_eq!(run("|a\nb\n|c\nd\n", del).as_deref(), Some("|b\n|d\n"));
    }

    #[test]
    fn word_moves_stop_at_words_punctuation_and_line_ends() {
        let right = |marked: &str| sels_only(marked, |t, s| Some(vec![Sel::caret(word_right(t, s[0].head))]));
        let left = |marked: &str| sels_only(marked, |t, s| Some(vec![Sel::caret(word_left(t, s[0].head))]));
        assert_eq!(right("|let foo = bar.baz();").as_deref(), Some("let| foo = bar.baz();"));
        assert_eq!(right("let| foo = bar.baz();").as_deref(), Some("let foo| = bar.baz();"));
        assert_eq!(right("let foo = bar|.baz();").as_deref(), Some("let foo = bar.|baz();"));
        assert_eq!(right("let foo = bar.baz|();").as_deref(), Some("let foo = bar.baz();|"));
        // A line's end goes over the break only, a Windows one whole.
        assert_eq!(right("ab|\n  cd").as_deref(), Some("ab\n|  cd"));
        assert_eq!(right("ab|\r\ncd").as_deref(), Some("ab\r\n|cd"));
        assert_eq!(right("ab  |").as_deref(), Some("ab  |"));
        assert_eq!(left("let foo = bar.baz();|").as_deref(), Some("let foo = bar.baz|();"));
        assert_eq!(left("let foo| = bar").as_deref(), Some("let |foo = bar"));
        assert_eq!(left("let foo |= bar").as_deref(), Some("let |foo = bar"));
        assert_eq!(left("ab\r\n|cd").as_deref(), Some("ab|\r\ncd"));
        assert_eq!(left("ab\n  |cd").as_deref(), Some("ab\n|  cd"));
        assert_eq!(left("|ab").as_deref(), Some("|ab"));
        // Hangul and `_` are word chars.
        assert_eq!(right("|한글_이름 x").as_deref(), Some("한글_이름| x"));
    }
}
