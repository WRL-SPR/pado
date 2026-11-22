//! Folding code away (Ctrl+Shift+[ and ]): a line that the lines after it are indented under can
//! hide them, as editors do when they have nothing better than the indentation to go by. The
//! line stays, so does the closing bracket that comes back to its indentation; blank lines at the
//! end of a block stay too.
//!
//! The shell scrolls by rows on screen: with nothing folded a row is a line, and the functions
//! here turn one into the other.
use ropey::Rope;
use std::ops::Range;
use tree_sitter::InputEdit;

/// How deep a line is indented, a tab counting as four spaces; None for a blank line.
fn indent(text: &Rope, line: usize) -> Option<usize> {
    let mut width = 0;
    for c in text.line(line).chars() {
        match c {
            ' ' => width += 1,
            '\t' => width += 4,
            '\n' | '\r' => return None,
            _ => return Some(width),
        }
    }
    None
}

/// Whether `line` has lines indented under it: the next line with text is deeper.
pub fn foldable(text: &Rope, line: usize) -> bool {
    let Some(own) = indent(text, line) else { return false };
    (line + 1..text.len_lines()).find_map(|l| indent(text, l)).is_some_and(|next| next > own)
}

/// The lines folding `line` would hide: those after it, as long as they are deeper than it (or
/// blank), up to the last deeper one. None when there are none.
pub fn block(text: &Rope, line: usize) -> Option<Range<usize>> {
    let own = indent(text, line)?;
    let mut end = None;
    for l in line + 1..text.len_lines() {
        match indent(text, l) {
            Some(i) if i > own => end = Some(l),
            Some(_) => break,
            None => {}
        }
    }
    end.map(|e| line + 1..e + 1)
}

/// The folds of one file, each the line that stays and the lines it hides.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Folds {
    folds: Vec<(usize, Range<usize>)>,
}

impl Folds {
    pub fn is_empty(&self) -> bool {
        self.folds.is_empty()
    }

    /// Whether `line` is a folded line (one that stays, with lines hidden under it).
    pub fn folded(&self, line: usize) -> bool {
        self.folds.iter().any(|(h, _)| *h == line)
    }

    /// Folds the block `line` heads, or else the nearest one it is inside. False when there is
    /// nothing to fold there, or it is folded already.
    pub fn fold(&mut self, text: &Rope, line: usize) -> bool {
        let head = (0..=line).rev().find(|&h| !self.folded(h) && block(text, h).is_some_and(|b| h == line || b.contains(&line)));
        let Some(head) = head else { return false };
        let hides = block(text, head).unwrap();
        self.folds.push((head, hides));
        self.folds.sort_by_key(|(h, _)| *h);
        true
    }

    /// Unfolds the fold `line` is the head of, or else the ones it is hidden in. False when it is
    /// in none.
    pub fn unfold(&mut self, line: usize) -> bool {
        let before = self.folds.len();
        if self.folded(line) {
            self.folds.retain(|(h, _)| *h != line);
        } else {
            self.folds.retain(|(_, hides)| !hides.contains(&line));
        }
        self.folds.len() != before
    }

    /// Folds `line` when it can be and isn't, else unfolds it (the gutter's triangle).
    pub fn toggle(&mut self, text: &Rope, line: usize) {
        if !self.unfold(line) && foldable(text, line) {
            self.fold(text, line);
        }
    }

    /// Every block that isn't inside another, folded.
    pub fn fold_all(&mut self, text: &Rope) {
        self.folds.clear();
        let mut line = 0;
        while line < text.len_lines() {
            match block(text, line) {
                Some(hides) => {
                    let end = hides.end;
                    self.folds.push((line, hides));
                    line = end;
                }
                None => line += 1,
            }
        }
    }

    pub fn unfold_all(&mut self) {
        self.folds.clear();
    }

    /// Unfolds whatever hides `line`, so a cursor that goes there is seen. True when anything
    /// was unfolded.
    pub fn reveal(&mut self, line: usize) -> bool {
        let before = self.folds.len();
        self.folds.retain(|(_, hides)| !hides.contains(&line));
        self.folds.len() != before
    }

    /// The hidden lines as runs that don't overlap, in order.
    fn hidden(&self) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = vec![];
        for (_, hides) in &self.folds {
            match out.last_mut() {
                Some(last) if hides.start <= last.end => last.end = last.end.max(hides.end),
                _ => out.push(hides.clone()),
            }
        }
        out
    }

    pub fn is_hidden(&self, line: usize) -> bool {
        self.folds.iter().any(|(_, hides)| hides.contains(&line))
    }

    /// The row a line is drawn on; a hidden line is on its fold's row.
    pub fn row_of(&self, line: usize) -> usize {
        let mut above = 0;
        for run in self.hidden() {
            if run.start > line {
                break;
            }
            if line < run.end {
                // The row of the line the run is folded under.
                return run.start - 1 - above;
            }
            above += run.end - run.start;
        }
        line - above
    }

    /// The line drawn on `row`, as far as `lines` lines go.
    pub fn line_of(&self, row: usize, lines: usize) -> usize {
        let mut line = row;
        for run in self.hidden() {
            if run.start > line {
                break;
            }
            line += run.end - run.start;
        }
        line.min(lines.saturating_sub(1))
    }

    /// How many rows a text of `lines` lines takes.
    pub fn rows(&self, lines: usize) -> usize {
        lines - self.hidden().iter().map(|r| r.end.min(lines).saturating_sub(r.start)).sum::<usize>()
    }

    /// The text was edited (the parser's edits, last place first) and is now `text`: each fold
    /// moves with its line, and hides again what is indented under it now. A fold whose line was
    /// taken away, or that has nothing left under it, goes.
    pub fn edited(&mut self, edits: &[InputEdit], text: &Rope) {
        if self.folds.is_empty() {
            return;
        }
        let mut heads: Vec<usize> = self.folds.iter().map(|(h, _)| *h).collect();
        for edit in edits {
            let (start, old_end, new_end) = (edit.start_position.row, edit.old_end_position.row, edit.new_end_position.row);
            // An edit that ends at the very start of the line leaves the line whole.
            let kept = |h: usize| h > old_end || (h == old_end && h > start && edit.old_end_position.column == 0);
            heads.retain_mut(|h| {
                if kept(*h) {
                    *h = *h + new_end - old_end;
                    true
                } else {
                    *h <= start
                }
            });
        }
        self.folds = heads.into_iter().filter_map(|h| Some((h, block(text, h)?))).collect();
        self.folds.sort_by_key(|(h, _)| *h);
        self.folds.dedup_by_key(|(h, _)| *h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = "fn a() {\n    if x {\n        y();\n    }\n\n    z();\n}\nfn b() {}\n";

    #[test]
    fn a_block_is_what_is_indented_under_a_line() {
        let text = Rope::from_str(CODE);
        assert_eq!(block(&text, 0), Some(1..6));
        assert_eq!(block(&text, 1), Some(2..3));
        assert_eq!(block(&text, 2), None);
        assert_eq!(block(&text, 7), None);
        assert!(foldable(&text, 0) && foldable(&text, 1) && !foldable(&text, 3));
        // A blank line at a block's end stays out of it.
        assert_eq!(block(&Rope::from_str("a:\n  b\n\nc\n"), 0), Some(1..2));
    }

    #[test]
    fn folding_hides_lines_and_rows_skip_them() {
        let text = Rope::from_str(CODE);
        let mut folds = Folds::default();
        assert!(folds.fold(&text, 1));
        assert!(folds.folded(1) && folds.is_hidden(2) && !folds.is_hidden(3));
        assert_eq!((folds.row_of(1), folds.row_of(2), folds.row_of(3)), (1, 1, 2));
        assert_eq!((folds.line_of(1, 9), folds.line_of(2, 9)), (1, 3));
        assert_eq!(folds.rows(9), 8);
        // From inside a block, the block around it; an outer fold over an inner one.
        assert!(folds.fold(&text, 5));
        assert!(folds.folded(0));
        assert_eq!((folds.row_of(6), folds.line_of(1, 9), folds.rows(9)), (1, 6, 4));
        assert!(!folds.fold(&text, 7));
        // Unfolding the outer one leaves the inner one folded.
        assert!(folds.unfold(0));
        assert_eq!(folds.rows(9), 8);
        assert!(folds.reveal(2) && folds.is_empty());
        assert!(!folds.unfold(4));
    }

    #[test]
    fn fold_all_folds_the_outermost_blocks() {
        let text = Rope::from_str(CODE);
        let mut folds = Folds::default();
        folds.fold_all(&text);
        assert!(folds.folded(0) && !folds.folded(1));
        assert_eq!(folds.rows(9), 4);
        folds.toggle(&text, 0);
        assert!(folds.is_empty());
        folds.toggle(&text, 0);
        assert!(folds.folded(0));
        folds.unfold_all();
        assert!(folds.is_empty());
    }

    #[test]
    fn folds_move_with_their_lines_when_the_text_changes() {
        let mut buffer = crate::Buffer::from_text(CODE);
        let mut folds = Folds::default();
        folds.fold(buffer.text(), 1);
        // Two lines added above the fold.
        let done = buffer.edit_many(&[(0..0, "// a\n// b\n".into())]);
        folds.edited(&done.edits, buffer.text());
        assert!(folds.folded(3) && folds.is_hidden(4));
        // A line added inside the block: it is hidden too.
        let at = buffer.text().line_to_char(4);
        let done = buffer.edit_many(&[(at..at, "        w();\n".into())]);
        folds.edited(&done.edits, buffer.text());
        assert!(folds.is_hidden(4) && folds.is_hidden(5) && !folds.is_hidden(6));
        // The line above deleted: the fold goes up with its line.
        let (from, to) = (buffer.text().line_to_char(1), buffer.text().line_to_char(2));
        let done = buffer.edit_many(&[(from..to, String::new())]);
        folds.edited(&done.edits, buffer.text());
        assert!(folds.folded(2) && folds.is_hidden(3) && folds.is_hidden(4));
        // The folded line deleted together with the line above it: the fold goes.
        let (from, to) = (buffer.text().line_to_char(1), buffer.text().line_to_char(3));
        let done = buffer.edit_many(&[(from..to, String::new())]);
        folds.edited(&done.edits, buffer.text());
        assert!(folds.is_empty());
    }
}
