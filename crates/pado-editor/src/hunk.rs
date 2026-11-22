//! What changed in a file since it was last looked at, as hunks: each run of lines that differs
//! from the text it was before. A hunk is accepted (the text before it now counts as what it is)
//! or reverted (the file goes back to what it was there, as an ordinary edit that undo takes back).
//!
//! Lines are counted the way the text splits at `\n`, each keeping its own ending, so a CRLF file
//! comes back CRLF and a last line without one stays without one. The diff is the `similar`
//! crate's; nothing else was read for this.
use crate::buffer::{Buffer, Done};
use similar::{Algorithm, DiffTag};
use std::ops::Range;
use std::time::{Duration, Instant};

/// How long a diff may look for the best answer before it settles for a rougher one.
pub const DIFF_TIME: Duration = Duration::from_millis(200);

/// One run of changed lines: `old_lines` (lines `old_range` of the text before) gave way to
/// `new_lines` (lines `new_range` of the text now). Either side may be empty.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub old_range: Range<usize>,
    pub new_range: Range<usize>,
    /// Each with its line ending, when it has one.
    pub old_lines: Vec<String>,
    pub new_lines: Vec<String>,
}

/// The lines of `text`, each with its `\n` (or `\r\n`); the last has none when the text doesn't
/// end in one. An empty text has no lines.
pub fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// A line without its ending.
pub fn bare(line: &str) -> &str {
    line.strip_suffix('\n').map_or(line, |l| l.strip_suffix('\r').unwrap_or(l))
}

/// Where each line of `text` starts, in chars, and then where the text ends: one more entry than
/// there are lines.
pub fn line_starts(text: &str) -> Vec<usize> {
    let mut at = 0;
    let mut starts = vec![0];
    for line in lines(text) {
        at += line.chars().count();
        starts.push(at);
    }
    starts
}

/// The hunks that turn `old` into `new`, first line first.
pub fn diff(old: &str, new: &str) -> Vec<Hunk> {
    let (a, b) = (lines(old), lines(new));
    let ops = similar::capture_diff_slices_deadline(Algorithm::Patience, &a, &b, Some(Instant::now() + DIFF_TIME));
    let mut hunks: Vec<Hunk> = vec![];
    for op in ops {
        let (tag, old_range, new_range) = op.as_tag_tuple();
        if tag == DiffTag::Equal {
            continue;
        }
        // A deletion right before an insertion is one change, not two.
        match hunks.last_mut() {
            Some(last) if last.old_range.end == old_range.start && last.new_range.end == new_range.start => {
                last.old_range.end = old_range.end;
                last.new_range.end = new_range.end;
            }
            _ => hunks.push(Hunk { old_range, new_range, old_lines: vec![], new_lines: vec![] }),
        }
    }
    for h in &mut hunks {
        h.old_lines = a[h.old_range.clone()].iter().map(|l| l.to_string()).collect();
        h.new_lines = b[h.new_range.clone()].iter().map(|l| l.to_string()).collect();
    }
    hunks
}

/// `old` with `hunk` applied: what the text before counts as once the hunk is accepted.
pub fn accept_text(old: &str, hunk: &Hunk) -> String {
    splice(old, hunk.old_range.clone(), &hunk.new_lines)
}

/// `new` with `hunk` taken back: what the text now is once the hunk is reverted.
pub fn revert_text(new: &str, hunk: &Hunk) -> String {
    splice(new, hunk.new_range.clone(), &hunk.old_lines)
}

fn splice(text: &str, range: Range<usize>, with: &[String]) -> String {
    let lines = lines(text);
    let mut out = String::with_capacity(text.len());
    lines[..range.start.min(lines.len())].iter().for_each(|l| out.push_str(l));
    with.iter().for_each(|l| out.push_str(l));
    lines[range.end.min(lines.len())..].iter().for_each(|l| out.push_str(l));
    out
}

/// Takes `hunk` back in `buffer`, as one edit of its own, so undo brings the change back. None
/// when the buffer no longer holds the hunk's new lines where the hunk says: the diff is stale.
pub fn revert(buffer: &mut Buffer, hunk: &Hunk) -> Option<Done> {
    let text = buffer.text().to_string();
    let lines = lines(&text);
    if hunk.new_range.end > lines.len() || lines[hunk.new_range.clone()].iter().ne(hunk.new_lines.iter()) {
        return None;
    }
    let starts = line_starts(&text);
    let range = starts[hunk.new_range.start]..starts[hunk.new_range.end];
    buffer.break_undo_group();
    let done = buffer.edit_many(&[(range, hunk.old_lines.concat())]);
    buffer.break_undo_group();
    Some(done)
}

/// One file's changes under review: the text it is compared with, and its hunks against the text
/// it has now.
#[derive(Clone, Debug, Default)]
pub struct Review {
    base: String,
    hunks: Vec<Hunk>,
    /// How many lines the text now has.
    lines: usize,
}

impl Review {
    pub fn new(base: &str, current: &str) -> Review {
        Review { base: base.to_string(), hunks: diff(base, current), lines: lines(current).len() }
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn hunks(&self) -> &[Hunk] {
        &self.hunks
    }

    /// How many lines the text now has, as [`lines`] counts them.
    pub fn line_count(&self) -> usize {
        self.lines
    }

    /// The text changed: its hunks again.
    pub fn refresh(&mut self, current: &str) {
        self.hunks = diff(&self.base, current);
        self.lines = lines(current).len();
    }

    /// Accepts hunk `index`: the text before takes its new lines, and it is no longer a change.
    /// The other hunks stay as they are. False when there is no such hunk.
    pub fn accept(&mut self, index: usize) -> bool {
        if index >= self.hunks.len() {
            return false;
        }
        let hunk = self.hunks.remove(index);
        self.base = accept_text(&self.base, &hunk);
        let shift = hunk.new_lines.len() as isize - hunk.old_lines.len() as isize;
        for h in &mut self.hunks[index..] {
            h.old_range = (h.old_range.start as isize + shift) as usize..(h.old_range.end as isize + shift) as usize;
        }
        true
    }

    /// Reverts hunk `index` in `buffer` (which holds this file), then finds the hunks again. None
    /// when there is no such hunk or the buffer has moved on from it.
    pub fn revert(&mut self, index: usize, buffer: &mut Buffer) -> Option<Done> {
        let done = revert(buffer, self.hunks.get(index)?)?;
        self.refresh(&buffer.text().to_string());
        Some(done)
    }
}

/// How a line of the text now differs from the text before, for the editor's gutter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineMark {
    /// New: nothing stood in its place before.
    Added,
    /// It took the place of other lines.
    Modified,
    /// Lines that were before it are gone (it is unchanged itself). At the text's end, past the
    /// last line, this is the line count.
    RemovedAbove,
}

/// Each changed line of the text now, by its number (from 0), first line first.
pub fn line_marks(hunks: &[Hunk]) -> Vec<(usize, LineMark)> {
    let mut marks = vec![];
    for h in hunks {
        if h.new_range.is_empty() {
            marks.push((h.new_range.start, LineMark::RemovedAbove));
        } else {
            let mark = if h.old_range.is_empty() { LineMark::Added } else { LineMark::Modified };
            marks.extend(h.new_range.clone().map(|line| (line, mark)));
        }
    }
    marks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_changed_line_is_marked_as_added_changed_or_after_a_removal() {
        let before = "a\nb\nc\nd\n";
        let after = "a\nB\nc\nnew\n";
        // b became B; d gave way to new at the end.
        assert_eq!(line_marks(&diff(before, after)), [(1, LineMark::Modified), (3, LineMark::Modified)]);
        assert_eq!(line_marks(&diff("a\nc\n", "a\nb\nc\n")), [(1, LineMark::Added)]);
        assert_eq!(line_marks(&diff("a\nb\nc\n", "a\nc\n")), [(1, LineMark::RemovedAbove)]);
        // A new file is all added; the same text is nothing.
        assert_eq!(line_marks(&diff("", "x\ny\n")), [(0, LineMark::Added), (1, LineMark::Added)]);
        assert!(line_marks(&diff(after, after)).is_empty());
    }

    fn s(lines: &[&str]) -> Vec<String> {
        lines.iter().map(|l| l.to_string()).collect()
    }

    #[test]
    fn changes_come_out_as_runs_of_lines() {
        let old = "a\nb\nc\nd\ne\n";
        let new = "a\nB\nc\nd\nnew\ne\n";
        let hunks = diff(old, new);
        assert_eq!(hunks.len(), 2);
        // "b" became "B": a deletion and an insertion, one hunk.
        assert_eq!((hunks[0].old_range.clone(), hunks[0].new_range.clone()), (1..2, 1..2));
        assert_eq!((hunks[0].old_lines.clone(), hunks[0].new_lines.clone()), (s(&["b\n"]), s(&["B\n"])));
        // A line put in before "e" removes nothing.
        assert_eq!((hunks[1].old_range.clone(), hunks[1].new_range.clone()), (4..4, 4..5));
        assert!(diff(old, old).is_empty());
    }

    #[test]
    fn korean_and_crlf_lines_keep_their_endings() {
        let old = "가나\r\n다라\r\n마바\r\n";
        let new = "가나\r\n다라 수정\r\n마바\r\n";
        let hunks = diff(old, new);
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].old_lines, s(&["다라\r\n"]));
        assert_eq!(hunks[0].new_lines, s(&["다라 수정\r\n"]));
        assert_eq!(bare(&hunks[0].new_lines[0]), "다라 수정");
        assert_eq!(accept_text(old, &hunks[0]), new);
        assert_eq!(revert_text(new, &hunks[0]), old);
        // Counted in chars, not bytes.
        assert_eq!(line_starts("가나\r\n다\n"), [0, 4, 6]);
    }

    #[test]
    fn empty_files_and_a_missing_last_newline() {
        // A file made from nothing, and one emptied.
        let made = diff("", "새 줄\n");
        assert_eq!((made[0].old_range.clone(), made[0].new_range.clone()), (0..0, 0..1));
        assert_eq!(revert_text("새 줄\n", &made[0]), "");
        let emptied = diff("a\nb", "");
        assert_eq!((emptied[0].old_range.clone(), emptied[0].new_range.clone()), (0..2, 0..0));
        assert_eq!(revert_text("", &emptied[0]), "a\nb");
        assert!(diff("", "").is_empty());
        // A line added after a last line that had no newline changes that line too.
        let old = "a\nb";
        let new = "a\nb\nc";
        let hunks = diff(old, new);
        assert_eq!(hunks.len(), 1);
        assert_eq!((hunks[0].old_lines.clone(), hunks[0].new_lines.clone()), (s(&["b"]), s(&["b\n", "c"])));
        assert_eq!(revert_text(new, &hunks[0]), old);
        assert_eq!(accept_text(old, &hunks[0]), new);
    }

    #[test]
    fn a_reverted_hunk_comes_back_with_undo() {
        let old = "one\ntwo\nthree\nfour\n";
        let new = "one\nTWO\nthree\nFOUR\nfive\n";
        let mut b = Buffer::from_text(new);
        let mut review = Review::new(old, new);
        assert_eq!(review.hunks().len(), 2);
        // Reverting the second leaves the first.
        review.revert(1, &mut b).unwrap();
        assert_eq!(b.text().to_string(), "one\nTWO\nthree\nfour\n");
        assert_eq!(review.hunks().len(), 1);
        assert_eq!(review.line_count(), 4);
        // Ctrl+Z takes the revert back whole.
        b.undo();
        assert_eq!(b.text().to_string(), new);
        review.refresh(&b.text().to_string());
        assert_eq!(review.hunks().len(), 2);
        // Typing right after a revert is a step of its own.
        review.revert(0, &mut b).unwrap();
        let end = b.text().len_chars();
        b.edit(end..end, "z");
        b.undo();
        assert_eq!(b.text().to_string(), "one\ntwo\nthree\nFOUR\nfive\n");
        // A hunk the buffer no longer holds is not reverted.
        let stale = diff(old, new)[1].clone();
        let mut other = Buffer::from_text("something else\n");
        assert!(revert(&mut other, &stale).is_none());
        assert!(review.revert(9, &mut b).is_none());
    }

    #[test]
    fn accepting_one_hunk_leaves_the_others() {
        let old = "a\nb\nc\nd\n";
        let new = "a\nb1\nb2\nc\nD\n";
        let mut review = Review::new(old, new);
        assert_eq!(review.hunks().len(), 2);
        assert!(review.accept(0));
        assert_eq!(review.base(), "a\nb1\nb2\nc\nd\n");
        // The second still says where it is, now one line further down the text before.
        assert_eq!(review.hunks(), diff(review.base(), new).as_slice());
        assert_eq!(review.hunks()[0].old_range, 4..5);
        assert!(review.accept(0));
        assert_eq!(review.base(), new);
        assert!(review.hunks().is_empty() && !review.accept(0));
    }
}
