//! Many files' changes in one place to read and edit (the review's multibuffer): for each file,
//! its hunks with a few lines around them, one after another as rows. A row is a line of a file
//! as it is now, or a line the change took out (shown, never edited), or a file's name above its
//! part. Typing in a row edits the file's own [`Buffer`], so the file and its tab stay the one
//! text; the rows are laid out again from it afterwards.
//!
//! Lines are counted as [`crate::hunk::lines`] counts them. The idea is Zed's multibuffer; none of
//! its code was read.
use crate::buffer::{Buffer, Done};
use crate::hunk::{bare, line_starts, lines, Review};
use std::ops::Range;
use std::path::{Path, PathBuf};

/// The most files one review shows; the rest are named in [`MultiBuffer::left_out`].
pub const MAX_FILES: usize = 60;
/// A file larger than this, before or now, is one row saying so rather than its hunks.
pub const MAX_FILE_BYTES: usize = 400 * 1024;
/// How many unchanged lines are shown on each side of a hunk.
pub const CONTEXT: usize = 3;

/// A file to review: the text it is compared with and the text it has now.
#[derive(Clone, Debug)]
pub struct Source {
    pub path: PathBuf,
    pub base: String,
    pub current: String,
}

/// One row of the multibuffer. Files are counted in the order they were given, lines from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row {
    /// The file's name, above its part.
    Header { file: usize },
    /// Line `line` of the file as it is now.
    Line { file: usize, line: usize },
    /// Line `index` of what hunk `hunk` took out. Read only.
    Removed { file: usize, hunk: usize, index: usize },
    /// Unchanged lines left out between two parts of a file.
    Gap { file: usize },
    /// The file is larger than [`MAX_FILE_BYTES`]; its hunks aren't shown.
    TooLarge { file: usize, bytes: usize },
}

impl Row {
    pub fn file(&self) -> usize {
        match *self {
            Row::Header { file } | Row::Line { file, .. } | Row::Removed { file, .. } | Row::Gap { file } | Row::TooLarge { file, .. } => file,
        }
    }
}

/// A place in the multibuffer: a row, and a char in its line (not counting its ending).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub row: usize,
    pub col: usize,
}

/// Why an edit in the multibuffer was not made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// It starts or ends on a row that isn't a line of a file now.
    ReadOnly,
    /// It reaches across a file's name or lines that aren't shown.
    AcrossParts,
    /// The shell had no buffer for the file.
    NoBuffer,
}

/// One file under review.
#[derive(Clone, Debug)]
pub struct File {
    path: PathBuf,
    review: Review,
    /// Its size, when it is too large to show.
    too_large: Option<usize>,
}

impl File {
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn review(&self) -> &Review {
        &self.review
    }

    pub fn too_large(&self) -> Option<usize> {
        self.too_large
    }
}

#[derive(Default, Debug)]
pub struct MultiBuffer {
    files: Vec<File>,
    left_out: Vec<PathBuf>,
    rows: Vec<Row>,
    /// For each file, (line, row) of every line shown, by line.
    shown: Vec<Vec<(usize, usize)>>,
    /// For each file, the first row of each hunk.
    hunk_rows: Vec<Vec<usize>>,
}

impl MultiBuffer {
    /// The review of `sources`: the first [`MAX_FILES`] of them, each compared with its base.
    pub fn new(sources: Vec<Source>) -> MultiBuffer {
        let mut mb = MultiBuffer::default();
        for (i, s) in sources.into_iter().enumerate() {
            if i >= MAX_FILES {
                mb.left_out.push(s.path);
                continue;
            }
            let bytes = s.base.len().max(s.current.len());
            let file = if bytes > MAX_FILE_BYTES {
                File { path: s.path, review: Review::default(), too_large: Some(bytes) }
            } else {
                File { path: s.path, review: Review::new(&s.base, &s.current), too_large: None }
            };
            mb.files.push(file);
        }
        mb.lay_out();
        mb
    }

    pub fn files(&self) -> &[File] {
        &self.files
    }

    /// The files past [`MAX_FILES`], which aren't shown.
    pub fn left_out(&self) -> &[PathBuf] {
        &self.left_out
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// The row showing line `line` of file `file`; None when that line isn't shown.
    pub fn row_of(&self, file: usize, line: usize) -> Option<usize> {
        let shown = self.shown.get(file)?;
        shown.binary_search_by_key(&line, |(l, _)| *l).ok().map(|i| shown[i].1)
    }

    /// The file and line a row stands for: its line, or for a line taken out, the line now where
    /// it was. None for the other rows.
    pub fn line_of(&self, row: usize) -> Option<(usize, usize)> {
        match *self.rows.get(row)? {
            Row::Line { file, line } => Some((file, line)),
            Row::Removed { file, hunk, .. } => Some((file, self.files[file].review.hunks()[hunk].new_range.start)),
            _ => None,
        }
    }

    /// The first row of hunk `hunk` of file `file`: where its lines taken out start, or its new
    /// lines when it took none out.
    pub fn hunk_row(&self, file: usize, hunk: usize) -> Option<usize> {
        self.hunk_rows.get(file)?.get(hunk).copied()
    }

    /// The hunk (file, hunk) a row belongs to, taken-out lines and new lines alike.
    pub fn hunk_at(&self, row: usize) -> Option<(usize, usize)> {
        let file = self.rows.get(row)?.file();
        let hunks = self.files[file].review.hunks();
        self.hunk_rows[file].iter().enumerate().find_map(|(i, &first)| {
            let len = hunks[i].old_lines.len() + hunks[i].new_lines.len();
            (first..first + len).contains(&row).then_some((file, i))
        })
    }

    /// Where `pos` is in its file's buffer, in chars; `text` is that buffer's text. A column past
    /// the line's end is held to it.
    fn char_at(&self, pos: Pos, text: &str, starts: &[usize]) -> Option<usize> {
        let Some(Row::Line { line, .. }) = self.rows.get(pos.row).copied() else { return None };
        let lines = lines(text);
        let len = lines.get(line).map_or(0, |l| bare(l).chars().count());
        Some(starts.get(line).copied().unwrap_or(*starts.last()?) + pos.col.min(len))
    }

    /// Replaces the text between `range`'s ends with `text`, in the file those rows show.
    /// `buffer_of` gives that file's buffer. Both ends must be on lines of one part of one file.
    pub fn edit<'b>(&mut self, range: Range<Pos>, text: &str, buffer_of: impl FnOnce(&Path) -> Option<&'b mut Buffer>) -> Result<Done, Refused> {
        let (from, to) = if range.start <= range.end { (range.start, range.end) } else { (range.end, range.start) };
        let (Some(Row::Line { file, .. }), Some(Row::Line { .. })) = (self.rows.get(from.row), self.rows.get(to.row)) else { return Err(Refused::ReadOnly) };
        let file = *file;
        let one_part = self.rows[from.row..=to.row].iter().all(|r| matches!(*r, Row::Line { file: f, .. } | Row::Removed { file: f, .. } if f == file));
        if !one_part {
            return Err(Refused::AcrossParts);
        }
        let buffer = buffer_of(&self.files[file].path).ok_or(Refused::NoBuffer)?;
        let now = buffer.text().to_string();
        let starts = line_starts(&now);
        let (Some(start), Some(end)) = (self.char_at(from, &now, &starts), self.char_at(to, &now, &starts)) else { return Err(Refused::ReadOnly) };
        let done = buffer.edit_many(&[(start..end, text.to_string())]);
        self.refresh(file, buffer);
        Ok(done)
    }

    /// File `file`'s buffer changed (here or in its own tab): its hunks and rows again.
    pub fn refresh(&mut self, file: usize, buffer: &Buffer) {
        let Some(f) = self.files.get_mut(file) else { return };
        if f.too_large.is_some() {
            return;
        }
        f.review.refresh(&buffer.text().to_string());
        self.lay_out();
    }

    /// Accepts hunk `hunk` of file `file`; false when there is none.
    pub fn accept(&mut self, file: usize, hunk: usize) -> bool {
        let accepted = self.files.get_mut(file).is_some_and(|f| f.review.accept(hunk));
        if accepted {
            self.lay_out();
        }
        accepted
    }

    /// Reverts hunk `hunk` of file `file` in `buffer`, that file's buffer, as one edit undo takes
    /// back. None when there is no such hunk or the buffer has moved on from it.
    pub fn revert(&mut self, file: usize, hunk: usize, buffer: &mut Buffer) -> Option<Done> {
        let done = self.files.get_mut(file)?.review.revert(hunk, buffer)?;
        self.lay_out();
        Some(done)
    }

    fn lay_out(&mut self) {
        self.rows.clear();
        self.shown = vec![vec![]; self.files.len()];
        self.hunk_rows = vec![vec![]; self.files.len()];
        for (fi, f) in self.files.iter().enumerate() {
            if let Some(bytes) = f.too_large {
                self.rows.push(Row::Header { file: fi });
                self.rows.push(Row::TooLarge { file: fi, bytes });
                continue;
            }
            let hunks = f.review.hunks();
            if hunks.is_empty() {
                continue;
            }
            self.rows.push(Row::Header { file: fi });
            // The parts: each hunk's new lines with CONTEXT around them, joined where they meet.
            let count = f.review.line_count();
            let mut parts: Vec<Range<usize>> = vec![];
            for h in hunks {
                let part = h.new_range.start.saturating_sub(CONTEXT)..(h.new_range.end + CONTEXT).min(count);
                match parts.last_mut() {
                    Some(last) if part.start <= last.end => last.end = last.end.max(part.end),
                    _ => parts.push(part),
                }
            }
            let mut next = 0;
            for (pi, part) in parts.iter().enumerate() {
                if pi > 0 {
                    self.rows.push(Row::Gap { file: fi });
                }
                // The lines a hunk took out go just before where its new lines start.
                let mut removed_before = |line: usize, rows: &mut Vec<Row>, hunk_rows: &mut Vec<usize>| {
                    while next < hunks.len() && hunks[next].new_range.start <= line {
                        hunk_rows.push(rows.len());
                        rows.extend((0..hunks[next].old_lines.len()).map(|index| Row::Removed { file: fi, hunk: next, index }));
                        next += 1;
                    }
                };
                for line in part.clone() {
                    removed_before(line, &mut self.rows, &mut self.hunk_rows[fi]);
                    self.shown[fi].push((line, self.rows.len()));
                    self.rows.push(Row::Line { file: fi, line });
                }
                removed_before(part.end, &mut self.rows, &mut self.hunk_rows[fi]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn source(path: &str, base: &str, current: &str) -> Source {
        Source { path: PathBuf::from(path), base: base.into(), current: current.into() }
    }

    fn numbered(n: usize) -> String {
        (0..n).map(|i| format!("line {i}\n")).collect()
    }

    #[test]
    fn files_lay_out_as_hunks_with_their_context() {
        let base = numbered(20);
        // Line 2 changed, line 15 taken out.
        let current = base.replace("line 2\n", "줄 2 바뀜\n").replace("line 15\n", "");
        let mb = MultiBuffer::new(vec![source("a.rs", &base, &current), source("same.rs", "x\n", "x\n"), source("b.rs", "", "new\n")]);
        let rows = mb.rows();
        // a.rs: its name, lines 0..6 with line 2's old text before it, a gap, lines 11..17 with
        // line 15's old text before line 15 now.
        assert_eq!(rows[0], Row::Header { file: 0 });
        assert_eq!(&rows[1..4], &[Row::Line { file: 0, line: 0 }, Row::Line { file: 0, line: 1 }, Row::Removed { file: 0, hunk: 0, index: 0 }]);
        assert_eq!(rows[4], Row::Line { file: 0, line: 2 });
        assert_eq!(rows[8], Row::Gap { file: 0 });
        assert_eq!(rows[9], Row::Line { file: 0, line: 12 });
        assert_eq!(mb.row_of(0, 15), Some(13));
        assert_eq!(rows[12], Row::Removed { file: 0, hunk: 1, index: 0 });
        // An unchanged file shows nothing; a new one shows its line.
        assert_eq!(&rows[rows.len() - 2..], &[Row::Header { file: 2 }, Row::Line { file: 2, line: 0 }]);
        assert!(!rows.iter().any(|r| r.file() == 1));
        // Rows and lines map both ways.
        for (row, r) in rows.iter().enumerate() {
            if let Row::Line { file, line } = *r {
                assert_eq!(mb.row_of(file, line), Some(row));
                assert_eq!(mb.line_of(row), Some((file, line)));
            }
        }
        assert_eq!(mb.row_of(0, 8), None);
        assert_eq!(mb.line_of(12), Some((0, 15)));
        assert_eq!(mb.line_of(0), None);
        // Hunks: where they start and which rows are theirs.
        assert_eq!(mb.hunk_row(0, 0), Some(3));
        assert_eq!((mb.hunk_at(3), mb.hunk_at(4), mb.hunk_at(5)), (Some((0, 0)), Some((0, 0)), None));
        assert_eq!(mb.hunk_at(12), Some((0, 1)));
        assert_eq!(mb.hunk_row(2, 0), Some(rows.len() - 1));
    }

    #[test]
    fn typing_in_the_multibuffer_edits_the_files_own_buffer() {
        let base_a = "가\r\n나\r\n다\r\n";
        let cur_a = "가\r\n나 바뀜\r\n다\r\n";
        let base_b = "one\ntwo\n";
        let cur_b = "one\nTWO\n";
        let mut buffers: HashMap<PathBuf, Buffer> = HashMap::new();
        buffers.insert("a.rs".into(), Buffer::from_text(cur_a));
        buffers.insert("b.rs".into(), Buffer::from_text(cur_b));
        let mut mb = MultiBuffer::new(vec![source("a.rs", base_a, cur_a), source("b.rs", base_b, cur_b)]);
        // At the end of "나 바뀜", before its CRLF.
        let row = mb.row_of(0, 1).unwrap();
        let at = Pos { row, col: 99 };
        mb.edit(at..at, "!", |p| buffers.get_mut(p)).unwrap();
        assert_eq!(buffers[Path::new("a.rs")].text().to_string(), "가\r\n나 바뀜!\r\n다\r\n");
        assert_eq!(mb.files()[0].review().hunks()[0].new_lines, ["나 바뀜!\r\n"]);
        // Across lines of b.rs: "e\nTW" becomes "-".
        let (r0, r1) = (mb.row_of(1, 0).unwrap(), mb.row_of(1, 1).unwrap());
        mb.edit(Pos { row: r1, col: 2 }..Pos { row: r0, col: 2 }, "-", |p| buffers.get_mut(p)).unwrap();
        assert_eq!(buffers[Path::new("b.rs")].text().to_string(), "on-O\n");
        assert_eq!(mb.row_of(1, 1), None);
        // Undo in the file's buffer, then the multibuffer catches up.
        buffers.get_mut(Path::new("b.rs")).unwrap().undo();
        mb.refresh(1, &buffers[Path::new("b.rs")]);
        assert_eq!(mb.files()[1].review().hunks()[0].new_lines, ["TWO\n"]);
        // Not on a removed line or a name, not across files, not without the buffer.
        let removed = mb.hunk_row(0, 0).unwrap();
        let p = |row| Pos { row, col: 0 };
        assert_eq!(mb.edit(p(removed)..p(removed), "x", |p| buffers.get_mut(p)).err(), Some(Refused::ReadOnly));
        assert_eq!(mb.edit(p(0)..p(1), "x", |p| buffers.get_mut(p)).err(), Some(Refused::ReadOnly));
        let last = mb.rows().len() - 1;
        assert_eq!(mb.edit(p(row)..p(last), "x", |p| buffers.get_mut(p)).err(), Some(Refused::AcrossParts));
        assert_eq!(mb.edit(p(row)..p(row), "x", |_| None).err(), Some(Refused::NoBuffer));
        assert_eq!(buffers[Path::new("a.rs")].text().to_string(), "가\r\n나 바뀜!\r\n다\r\n");
    }

    #[test]
    fn an_edit_does_not_reach_across_hidden_lines() {
        let base = numbered(20);
        let current = base.replace("line 1\n", "x\n").replace("line 18\n", "y\n");
        let mut buffer = Buffer::from_text(&current);
        let mut mb = MultiBuffer::new(vec![source("a", &base, &current)]);
        let (from, to) = (mb.row_of(0, 1).unwrap(), mb.row_of(0, 18).unwrap());
        assert!(mb.rows()[from..to].contains(&Row::Gap { file: 0 }));
        let r = mb.edit(Pos { row: from, col: 0 }..Pos { row: to, col: 0 }, "", |_| Some(&mut buffer));
        assert_eq!(r.err(), Some(Refused::AcrossParts));
        assert_eq!(buffer.text().to_string(), current);
    }

    #[test]
    fn hunks_are_accepted_and_reverted_one_at_a_time() {
        let base = "a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n";
        let current = "a\nB\nc\nd\ne\nf\ng\nh\nI\nj\n";
        let mut buffer = Buffer::from_text(current);
        let mut mb = MultiBuffer::new(vec![source("f", base, current)]);
        assert_eq!(mb.files()[0].review().hunks().len(), 2);
        // Accepting the first: it is no longer shown, the second still is.
        assert!(mb.accept(0, 0));
        assert_eq!(mb.files()[0].review().hunks().len(), 1);
        assert_eq!(mb.hunk_at(mb.row_of(0, 8).unwrap()), Some((0, 0)));
        assert!(!mb.accept(0, 5) && !mb.accept(3, 0));
        // Reverting the second puts "i" back; the file then has nothing left to review.
        mb.revert(0, 0, &mut buffer).unwrap();
        assert_eq!(buffer.text().to_string(), "a\nB\nc\nd\ne\nf\ng\nh\ni\nj\n");
        assert!(mb.rows().is_empty());
        // Undo brings "I" back, and with it the hunk.
        buffer.undo();
        mb.refresh(0, &buffer);
        assert_eq!(mb.files()[0].review().hunks()[0].new_lines, ["I\n"]);
        assert!(mb.revert(0, 3, &mut buffer).is_none());
    }

    #[test]
    fn empty_files_and_a_last_line_without_a_newline() {
        let mut emptied = Buffer::from_text("");
        let mut no_newline = Buffer::from_text("a\nb\nc");
        let mut mb = MultiBuffer::new(vec![source("emptied", "x\ny\n", ""), source("tail", "a\nb", "a\nb\nc")]);
        // A file emptied: its name and the lines it lost, nothing of it now.
        assert_eq!(&mb.rows()[..3], &[Row::Header { file: 0 }, Row::Removed { file: 0, hunk: 0, index: 0 }, Row::Removed { file: 0, hunk: 0, index: 1 }]);
        assert_eq!(mb.line_of(1), Some((0, 0)));
        // Typing at the end of the last line, which has no newline.
        let row = mb.row_of(1, 2).unwrap();
        mb.edit(Pos { row, col: 5 }..Pos { row, col: 5 }, "한", |_| Some(&mut no_newline)).unwrap();
        assert_eq!(no_newline.text().to_string(), "a\nb\nc한");
        // Reverting both puts back what was there, ending and all.
        mb.revert(1, 0, &mut no_newline).unwrap();
        assert_eq!(no_newline.text().to_string(), "a\nb");
        mb.revert(0, 0, &mut emptied).unwrap();
        assert_eq!(emptied.text().to_string(), "x\ny\n");
        assert!(mb.rows().is_empty());
    }

    #[test]
    fn too_many_or_too_large_files_say_so() {
        let mut sources: Vec<Source> = (0..MAX_FILES + 2).map(|i| source(&format!("f{i}"), "a\n", "b\n")).collect();
        let big = "가".repeat(MAX_FILE_BYTES / 3 + 1);
        sources[1] = source("big", "", &big);
        let mb = MultiBuffer::new(sources);
        assert_eq!(mb.files().len(), MAX_FILES);
        assert_eq!(mb.left_out(), &[PathBuf::from(format!("f{MAX_FILES}")), PathBuf::from(format!("f{}", MAX_FILES + 1))]);
        assert_eq!(mb.files()[1].too_large(), Some(big.len()));
        assert!(mb.files()[1].review().hunks().is_empty());
        let at = mb.rows().iter().position(|r| *r == Row::Header { file: 1 }).unwrap();
        assert_eq!(mb.rows()[at + 1], Row::TooLarge { file: 1, bytes: big.len() });
        assert_eq!(mb.files()[0].too_large(), None);
    }
}
