//! The editor split in two side by side (Ctrl+\): one side is typed in, the other shows a file
//! (or the same one elsewhere) and takes the keys once it is clicked or chosen (Ctrl+1, Ctrl+2).
//!
//! The side being typed in is the editor's own fields, as before there was a split; this keeps
//! the other side's view: which file, where its cursors are, how far down it is and what is folded.
use pado_editor::Sel;
use pado_editor::fold::Folds;
use std::path::{Path, PathBuf};

/// Where one side of the split is in its file.
#[derive(Clone, Debug, PartialEq)]
pub struct Pane {
    pub path: PathBuf,
    pub sels: Vec<Sel>,
    pub scroll: f32,
    pub folds: Folds,
}

impl Pane {
    /// The view as far as a text of `chars` chars and `rows` rows goes: the file may have
    /// changed under it while the other side was typed in.
    pub fn clamped(mut self, chars: usize, rows: usize) -> Pane {
        for s in &mut self.sels {
            (s.anchor, s.head) = (s.anchor.min(chars), s.head.min(chars));
        }
        self.scroll = self.scroll.min(rows.saturating_sub(1) as f32);
        self
    }
}

#[derive(Default)]
pub struct Split {
    /// The side not typed in; None when the editor isn't split.
    pub other: Option<Pane>,
    /// Whether that side is the right one.
    pub other_right: bool,
}

impl Split {
    pub fn is_split(&self) -> bool {
        self.other.is_some()
    }

    /// Ctrl+\: splits, the new side on the right showing the same view and taking the keys; or,
    /// when split, goes back to the side being typed in alone.
    pub fn toggle(&mut self, current: Option<Pane>) {
        self.other = match self.other.take() {
            Some(_) => None,
            None => current,
        };
        self.other_right = false;
    }

    /// Whether the keys going to that side (left or right) means changing sides.
    pub fn is_other(&self, right: bool) -> bool {
        self.is_split() && self.other_right == right
    }

    /// Changes sides: `current` (the side typed in until now) is kept as the other side, on the
    /// side it was on, and the view to show now is given back.
    pub fn swap(&mut self, current: Pane) -> Option<Pane> {
        let next = self.other.replace(current)?;
        self.other_right = !self.other_right;
        Some(next)
    }

    /// The other side's file was closed: the split goes with it.
    pub fn closed(&mut self, open: &[&Path]) {
        if self.other.as_ref().is_some_and(|o| !open.contains(&o.path.as_path())) {
            self.other = None;
        }
    }

    /// The other side shows `path`: the edits made to it from this side move its folds.
    pub fn other_on(&mut self, path: Option<&Path>) -> Option<&mut Pane> {
        self.other.as_mut().filter(|o| Some(o.path.as_path()) == path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(path: &str, at: usize) -> Pane {
        Pane { path: path.into(), sels: vec![Sel::caret(at)], scroll: at as f32, folds: Folds::default() }
    }

    #[test]
    fn splitting_keeps_the_view_on_the_left_and_types_on_the_right() {
        let mut split = Split::default();
        assert!(!split.is_other(false) && !split.is_other(true));
        split.toggle(Some(pane("a.rs", 3)));
        assert_eq!(split.other, Some(pane("a.rs", 3)));
        // The left side is the other one: Ctrl+1 changes sides, Ctrl+2 doesn't.
        assert!(split.is_other(false) && !split.is_other(true));
        split.toggle(Some(pane("a.rs", 9)));
        assert!(!split.is_split());
        // Nothing open: nothing to split.
        split.toggle(None);
        assert!(!split.is_split());
    }

    #[test]
    fn changing_sides_keeps_each_view_where_it_was() {
        let mut split = Split::default();
        split.toggle(Some(pane("a.rs", 3)));
        // Typed on the right in b.rs, then the left is chosen: a.rs comes back as it was.
        assert_eq!(split.swap(pane("b.rs", 7)), Some(pane("a.rs", 3)));
        assert_eq!(split.other, Some(pane("b.rs", 7)));
        assert!(split.is_other(true) && !split.is_other(false));
        assert_eq!(split.swap(pane("a.rs", 4)), Some(pane("b.rs", 7)));
        assert!(split.is_other(false));
        // Not split: there is no other side to go to.
        assert_eq!(Split::default().swap(pane("a.rs", 0)), None);
    }

    #[test]
    fn the_split_goes_when_the_other_file_is_closed() {
        let mut split = Split::default();
        split.toggle(Some(pane("a.rs", 0)));
        split.closed(&[Path::new("a.rs"), Path::new("b.rs")]);
        assert!(split.is_split());
        assert!(split.other_on(Some(Path::new("a.rs"))).is_some() && split.other_on(Some(Path::new("b.rs"))).is_none());
        split.closed(&[Path::new("b.rs")]);
        assert!(!split.is_split());
    }

    #[test]
    fn a_view_is_kept_inside_a_text_that_got_shorter() {
        let p = Pane { path: "a.rs".into(), sels: vec![Sel { anchor: 2, head: 50 }], scroll: 40., folds: Folds::default() }.clamped(10, 5);
        assert_eq!((p.sels[0], p.scroll), (Sel { anchor: 2, head: 10 }, 4.));
    }
}
