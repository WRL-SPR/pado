//! The text of one file and what was done to it. Positions are in chars, as a cursor counts
//! them; each edit also comes back in bytes and rows, which is how the parser wants to be told.
//!
//! An edit may change several places at once (one for each cursor); it is undone as one.
use ropey::Rope;
use std::ops::Range;
use tree_sitter::{InputEdit, Point};

/// The most edits kept for undo; older ones fall off, so a long session doesn't grow without end.
pub const UNDO_KEEP: usize = 1000;

/// One place an edit changed: at `at` (counted in the text as it was before the edit),
/// `removed` gave way to `inserted`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Change {
    at: usize,
    removed: String,
    inserted: String,
}

/// An edit of one place as it was applied: for the parser, and where the cursor belongs afterwards.
#[derive(Clone, Copy, Debug)]
pub struct Applied {
    pub edit: InputEdit,
    /// In chars.
    pub cursor: usize,
}

/// An edit of several places as it was applied.
#[derive(Clone, Debug, Default)]
pub struct Done {
    /// For the parser, in the order the places were changed (last place first).
    pub edits: Vec<InputEdit>,
    /// Where each place's cursor belongs afterwards, first place first, in chars.
    pub cursors: Vec<usize>,
}

#[derive(Default)]
pub struct Buffer {
    revision: u64,
    undo_boundary: bool,
    text: Rope,
    /// Each entry is one edit: its places, first place first.
    undo: Vec<Vec<Change>>,
    redo: Vec<Vec<Change>>,
    /// How many edits (counting undone ones as negative) separate the text from what was saved.
    unsaved: isize,
}

fn point(text: &Rope, char_at: usize) -> (usize, Point) {
    let byte = text.char_to_byte(char_at);
    let row = text.char_to_line(char_at);
    (byte, Point { row, column: byte - text.line_to_byte(row) })
}

fn chars(s: &str) -> usize {
    s.chars().count()
}

impl Buffer {
    pub fn revision(&self) -> u64 { self.revision }
    /// Programmatic edits must remain a single, separate undo step.
    pub fn break_undo_group(&mut self) { self.undo_boundary = true; }
    pub fn from_text(text: &str) -> Buffer {
        Buffer { text: Rope::from_str(text), ..Default::default() }
    }

    pub fn from_rope(text: Rope) -> Buffer {
        Buffer { text, ..Default::default() }
    }

    pub fn text(&self) -> &Rope {
        &self.text
    }

    /// Whether the text differs from what was last saved.
    pub fn dirty(&self) -> bool {
        self.unsaved != 0
    }

    /// The text as it is now is what is on disk.
    pub fn saved(&mut self) {
        self.unsaved = 0;
    }

    fn apply(&mut self, at: usize, removed_chars: usize, inserted: &str) -> InputEdit {
        let (start_byte, start_position) = point(&self.text, at);
        let (old_end_byte, old_end_position) = point(&self.text, at + removed_chars);
        self.text.remove(at..at + removed_chars);
        self.text.insert(at, inserted);
        let (new_end_byte, new_end_position) = point(&self.text, at + chars(inserted));
        InputEdit { start_byte, old_end_byte, new_end_byte, start_position, old_end_position, new_end_position }
    }

    /// Does a step (`forward`) or takes it back. Places are changed last first, so the ones
    /// before them stay where they were counted.
    fn run(&mut self, step: &[Change], forward: bool) -> Done {
        self.revision = self.revision.wrapping_add(1);
        // Where each place is once the ones before it have changed.
        let mut shift: isize = 0;
        let mut after = Vec::with_capacity(step.len());
        for c in step {
            after.push((c.at as isize + shift) as usize);
            shift += chars(&c.inserted) as isize - chars(&c.removed) as isize;
        }
        let mut done = Done::default();
        for (i, c) in step.iter().enumerate().rev() {
            done.edits.push(if forward { self.apply(c.at, chars(&c.removed), &c.inserted) } else { self.apply(after[i], chars(&c.inserted), &c.removed) });
        }
        done.cursors = step.iter().enumerate().map(|(i, c)| if forward { after[i] + chars(&c.inserted) } else { c.at + chars(&c.removed) }).collect();
        done
    }

    /// Replaces each range of chars with its text, all at once: one edit, one undo. The ranges
    /// are counted in the text as it is now; they are put in order, and one that reaches into
    /// the one before it is cut back to start where that one ends.
    pub fn edit_many(&mut self, edits: &[(Range<usize>, String)]) -> Done {
        let len = self.text.len_chars();
        let mut order: Vec<usize> = (0..edits.len()).collect();
        order.sort_by_key(|i| (edits[*i].0.start, edits[*i].0.end));
        let mut step: Vec<Change> = vec![];
        let mut floor = 0;
        for i in order {
            let (range, new) = &edits[i];
            let start = range.start.min(len).max(floor);
            let end = range.end.min(len).max(start);
            floor = end;
            step.push(Change { at: start, removed: self.text.slice(start..end).to_string(), inserted: new.clone() });
        }
        if step.is_empty() {
            return Done::default();
        }
        // Typing on from where the last edit ended, at every cursor, joins it: one undo then
        // takes back a word rather than a letter.
        let typed_on = !self.undo_boundary && self.unsaved != 0 && self.redo.is_empty() && self.undo.last().is_some_and(|last| {
            let mut shift: isize = 0;
            last.len() == step.len()
                && last.iter().zip(&step).all(|(l, c)| {
                    let end = (l.at as isize + shift) as usize + chars(&l.inserted);
                    shift += chars(&l.inserted) as isize - chars(&l.removed) as isize;
                    c.removed.is_empty() && !c.inserted.is_empty() && !c.inserted.contains(['\n', ' ']) && l.removed.is_empty() && !l.inserted.ends_with(['\n', ' ']) && c.at == end
                })
        });
        let done = self.run(&step, true);
        self.undo_boundary = false;
        if typed_on {
            if let Some(last) = self.undo.last_mut() {
                for (l, c) in last.iter_mut().zip(&step) {
                    l.inserted.push_str(&c.inserted);
                }
            }
        } else {
            // Kept as counted before this edit, so it can be taken back from the text it left.
            self.undo.push(step);
            if self.undo.len() > UNDO_KEEP {
                self.undo.remove(0);
            }
            self.unsaved += 1;
        }
        // A saved state that was reached by undoing can't be reached again once this is typed.
        if !self.redo.is_empty() && self.unsaved <= 0 {
            self.unsaved = isize::MAX / 2;
        }
        self.redo.clear();
        done
    }

    /// Replaces the chars in `range` with `new`.
    pub fn edit(&mut self, range: Range<usize>, new: &str) -> Applied {
        let done = self.edit_many(&[(range, new.to_string())]);
        Applied { edit: done.edits[0], cursor: done.cursors[0] }
    }

    /// Takes the last edit back; None when there is none.
    pub fn undo(&mut self) -> Option<Done> {
        let step = self.undo.pop()?;
        // A step that was joined holds positions counted before its first letter, which is what
        // taking it back needs.
        let done = self.run(&step, false);
        self.redo.push(step);
        self.unsaved -= 1;
        Some(done)
    }

    /// Does again the edit that was last taken back.
    pub fn redo(&mut self) -> Option<Done> {
        let step = self.redo.pop()?;
        let done = self.run(&step, true);
        self.undo.push(step);
        self.unsaved += 1;
        Some(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_says_where_it_happened_in_bytes_and_rows() {
        let mut b = Buffer::from_text("가나\nabc\n");
        // Replace "b" on the second line with "한글".
        let a = b.edit(4..5, "한글");
        assert_eq!(b.text().to_string(), "가나\na한글c\n");
        assert_eq!(a.cursor, 6);
        assert_eq!((a.edit.start_byte, a.edit.old_end_byte, a.edit.new_end_byte), (8, 9, 14));
        assert_eq!((a.edit.start_position.row, a.edit.start_position.column, a.edit.new_end_position.column), (1, 1, 7));
        // A range past the end is held to the text.
        b.edit(100..200, "!");
        assert!(b.text().to_string().ends_with("\n!"));
    }

    #[test]
    fn undo_takes_back_a_word_at_a_time_and_redo_brings_it_back() {
        let mut b = Buffer::from_text("");
        for (i, c) in "let x".chars().enumerate() {
            b.edit(i..i, &c.to_string());
        }
        assert!(b.dirty());
        // "let", then the space, then "x": three steps, not five.
        assert_eq!(b.undo().map(|d| d.cursors), Some(vec![4]));
        assert_eq!(b.text().to_string(), "let ");
        b.undo();
        b.undo();
        assert_eq!(b.text().to_string(), "");
        assert!(!b.dirty() && b.undo().is_none());
        b.redo();
        assert_eq!(b.text().to_string(), "let");
        // A replacement comes back whole.
        let mut b = Buffer::from_text("one two");
        b.edit(4..7, "three");
        assert_eq!(b.undo().map(|d| d.cursors), Some(vec![7]));
        assert_eq!(b.text().to_string(), "one two");
        assert_eq!(b.redo().map(|d| d.cursors), Some(vec![9]));
        // Typing after an undo forgets what was undone.
        b.undo();
        b.edit(0..0, "x");
        assert!(b.redo().is_none());
    }

    #[test]
    fn several_places_change_at_once_and_come_back_at_once() {
        let mut b = Buffer::from_text("a1\nb2\nc3\n");
        // A cursor at the end of each line types "!", given out of order.
        let done = b.edit_many(&[(8..8, "!".into()), (2..2, "!".into()), (5..5, "!".into())]);
        assert_eq!(b.text().to_string(), "a1!\nb2!\nc3!\n");
        // Each cursor after its own "!", first place first.
        assert_eq!(done.cursors, [3, 7, 11]);
        assert_eq!(done.edits.len(), 3);
        // Typing on at all three joins: one undo takes "!?" back everywhere.
        b.edit_many(&[(3..3, "?".into()), (7..7, "?".into()), (11..11, "?".into())]);
        assert_eq!(b.text().to_string(), "a1!?\nb2!?\nc3!?\n");
        assert_eq!(b.undo().map(|d| d.cursors), Some(vec![2, 5, 8]));
        assert_eq!(b.text().to_string(), "a1\nb2\nc3\n");
        assert!(b.undo().is_none());
        assert_eq!(b.redo().map(|d| d.cursors), Some(vec![4, 9, 14]));
        // Replacing selections of different lengths.
        let mut b = Buffer::from_text("one two three");
        let done = b.edit_many(&[(0..3, "1".into()), (4..7, "22".into()), (8..13, "".into())]);
        assert_eq!((b.text().to_string().as_str(), &done.cursors[..]), ("1 22 ", &[1, 4, 5][..]));
        b.undo();
        assert_eq!(b.text().to_string(), "one two three");
        // Ranges that run into each other are cut back rather than applied twice.
        let mut b = Buffer::from_text("abcdef");
        b.edit_many(&[(0..4, "X".into()), (2..5, "Y".into())]);
        assert_eq!(b.text().to_string(), "XYf");
        assert!(b.edit_many(&[]).cursors.is_empty());
    }

    #[test]
    fn programmatic_edit_is_one_separate_undo_step() {
        let mut b = Buffer::from_text("");
        b.edit(0..0,"a");
        b.break_undo_group();
        b.edit(1..1,"completion");
        b.break_undo_group();
        b.edit(11..11,"x");
        b.undo();
        assert_eq!(b.text().to_string(),"acompletion");
        b.undo();
        assert_eq!(b.text().to_string(),"a");
        b.redo();
        assert_eq!(b.text().to_string(),"acompletion");
    }

    #[test]
    fn typing_after_save_does_not_merge_into_the_saved_step() {
        let mut b = Buffer::from_text("a");
        b.edit(1..1, "b");
        b.saved();
        b.edit(2..2, "c");
        assert!(b.dirty());
        b.undo();
        assert_eq!(b.text().to_string(), "ab");
        assert!(!b.dirty());
        b.redo();
        assert_eq!(b.text().to_string(), "abc");
        assert!(b.dirty());
    }

    #[test]
    fn saved_is_remembered_across_undo() {
        let mut b = Buffer::from_text("a");
        b.edit(1..1, "b");
        b.saved();
        assert!(!b.dirty());
        b.edit(2..2, " c");
        assert!(b.dirty());
        b.undo();
        assert!(!b.dirty());
        b.undo();
        assert!(b.dirty());
        // Typing something else from here can never be the saved text again by redoing.
        b.edit(0..0, "z");
        b.undo();
        assert!(b.dirty());
    }

    #[test]
    fn old_edits_fall_off_the_undo_list() {
        let mut b = Buffer::from_text("");
        for i in 0..UNDO_KEEP + 10 {
            b.edit(i * 2..i * 2, "a ");
        }
        let mut steps = 0;
        while b.undo().is_some() {
            steps += 1;
        }
        assert_eq!(steps, UNDO_KEEP);
    }
}
