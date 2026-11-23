//! The lines of the open file that changed, marked in the gutter: added, changed, and where lines
//! were removed. Against what the agent's last turn started from when that turn changed this
//! file (the task on screen), else against the repository's last commit; the status line says
//! which. The text to compare with is read off the UI thread (`Workspace::change_base`); the
//! marks are worked out again only when the buffer changes.
use pado_editor::hunk::{self, LineMark};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;

/// Past this, a file is not compared: the diff would hold up typing.
const MOST_BYTES: usize = 2 * 1024 * 1024;

/// What the marks are counted from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Base {
    /// The start of the last turn of the task by this name.
    Turn(String),
    /// The repository's last commit.
    Commit,
}

#[derive(Default)]
pub struct LineChanges {
    /// The file the base was read for.
    path: Option<PathBuf>,
    base: Option<(String, Base)>,
    /// The buffer's revision the marks were worked out for.
    revision: Option<u64>,
    pub marks: BTreeMap<usize, LineMark>,
    /// A base being read, for this file.
    pub job: Option<(PathBuf, Receiver<Option<(String, Base)>>)>,
}

impl LineChanges {
    /// A base read for `path` came back (None: nothing to compare with).
    pub fn set_base(&mut self, path: PathBuf, base: Option<(String, Base)>) {
        if self.path.as_ref() != Some(&path) || self.base != base {
            self.revision = None;
        }
        self.path = Some(path);
        self.base = base;
        if self.base.is_none() {
            self.marks.clear();
        }
    }
    /// The marks for `path` at `revision`, worked out again only when either changed. Whether
    /// they did.
    pub fn refresh(&mut self, path: &Path, revision: u64, text: impl FnOnce() -> String) -> bool {
        if self.path.as_deref() != Some(path) {
            let had = !self.marks.is_empty();
            self.marks.clear();
            return had;
        }
        if self.revision == Some(revision) {
            return false;
        }
        self.revision = Some(revision);
        let Some((base, _)) = &self.base else { return false };
        let now = text();
        self.marks = if now.len() > MOST_BYTES || base.len() > MOST_BYTES { BTreeMap::new() } else { hunk::line_marks(&hunk::diff(base, &now)).into_iter().collect() };
        true
    }
    /// What the marks shown are counted from, when there are any for `path`.
    pub fn base_of(&self, path: &Path) -> Option<&Base> {
        self.base.as_ref().filter(|_| self.path.as_deref() == Some(path) && !self.marks.is_empty()).map(|(_, base)| base)
    }
    /// Whether a base was read for `path` (whatever it said).
    pub fn read_for(&self, path: &Path) -> bool {
        self.path.as_deref() == Some(path)
    }
    /// How many lines are marked (a removal counts once).
    pub fn count(&self) -> usize {
        self.marks.len()
    }
    /// The first line of the next change after `line` (or before it, going back), round the end.
    pub fn next(&self, line: usize, forward: bool) -> Option<usize> {
        // The first line of each run of marked lines.
        let starts: Vec<usize> = self.marks.keys().copied().filter(|l| *l == 0 || !self.marks.contains_key(&(l - 1))).collect();
        if forward {
            starts.iter().copied().find(|l| *l > line).or_else(|| starts.first().copied())
        } else {
            starts.iter().rev().copied().find(|l| *l < line).or_else(|| starts.last().copied())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_follow_the_buffer_and_go_with_another_file() {
        let (a, b) = (PathBuf::from("a.py"), PathBuf::from("b.py"));
        let mut changes = LineChanges::default();
        changes.set_base(a.clone(), Some(("x\ny\nz\n".into(), Base::Commit)));
        assert!(changes.refresh(&a, 1, || "x\nY\nz\nnew\n".into()));
        assert_eq!(changes.marks.iter().map(|(l, m)| (*l, *m)).collect::<Vec<_>>(), [(1, LineMark::Modified), (3, LineMark::Added)]);
        assert_eq!(changes.base_of(&a), Some(&Base::Commit));
        // The same revision is not compared again.
        assert!(!changes.refresh(&a, 1, || unreachable!()));
        // Moving between changes, round the end.
        assert_eq!((changes.next(0, true), changes.next(1, true), changes.next(3, true)), (Some(1), Some(3), Some(1)));
        assert_eq!((changes.next(3, false), changes.next(1, false)), (Some(1), Some(3)));
        // Another file in the editor: no marks of this one.
        assert!(changes.refresh(&b, 1, || String::new()));
        assert!(changes.marks.is_empty() && changes.base_of(&b).is_none());
        // Nothing to compare with: nothing marked.
        changes.set_base(b.clone(), None);
        assert!(!changes.refresh(&b, 2, || "q\n".into()) && changes.marks.is_empty());
        // A turn's base is told by the task's name.
        changes.set_base(b.clone(), Some((String::new(), Base::Turn("fix".into()))));
        changes.refresh(&b, 3, || "q\n".into());
        assert_eq!((changes.count(), changes.base_of(&b)), (1, Some(&Base::Turn("fix".into()))));
    }
}
