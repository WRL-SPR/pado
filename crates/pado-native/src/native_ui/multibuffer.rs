//! Several files' changes in one scrolling view, each part kept or put back on its own: the
//! review's multibuffer (`pado_editor::multibuffer`), under the review view. A file open in a tab
//! is changed in that tab's buffer, so the tab and the rows are the one text.
use crate::i18n;
use super::*;
use crate::{Doc, workspace::Workspace};
use pado_editor::{Buffer, Syntax, buffer::Done, multibuffer::Row};
use pado_lsp::Place;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// How many rows are drawn at once; the rest are reached by moving the window.
const MULTI_ROWS: usize = 300;

/// The editor's open files, lent for a change made from the multibuffer.
pub(super) struct Open<'a> {
    pub path: Option<&'a Path>,
    pub buffer: &'a mut Buffer,
    pub syntax: &'a mut Option<Syntax>,
    pub unsent: &'a mut bool,
    pub parked: &'a mut HashMap<PathBuf, Doc>,
}

impl Open<'_> {
    /// The buffer and syntax of the tab `file` is open in, when it is.
    fn tab(&mut self, file: &Path) -> Option<(&mut Buffer, &mut Option<Syntax>)> {
        if self.path.is_some_and(|p| pado_lsp::same_file(p, file)) {
            // The language server hears of it as of any edit.
            *self.unsent = true;
            return Some((&mut *self.buffer, &mut *self.syntax));
        }
        self.parked.iter_mut().find(|(p, _)| pado_lsp::same_file(p, file)).map(|(_, doc)| (&mut doc.buffer, &mut doc.syntax))
    }
}

/// The parser of a tab whose buffer was changed from here hears where.
fn told(syntax: &mut Option<Syntax>, buffer: &Buffer, done: Option<Done>) {
    if let (Some(syntax), Some(done)) = (syntax.as_mut(), done) {
        syntax.edited_many(&done.edits, buffer.text());
    }
}

/// Does `act` to file `file` of the multibuffer, in its tab's buffer when it has one. When the
/// tab changed since the rows were laid out they are laid out again first, and nothing is done:
/// what was pressed may have moved. A file not in a tab is written at once: its path comes back,
/// for the edit to be noted as a save is (`note_saved`).
fn in_file(w: &mut Workspace, mut open: Open, file: usize, act: impl FnOnce(&mut Workspace, Option<&mut Buffer>) -> Result<Option<Done>, String>) -> Result<Option<PathBuf>, String> {
    if w.multi_busy() {
        return Err(i18n::t("multibuffer.busy").into());
    }
    let path = w.multibuffer.as_ref().and_then(|m| m.view.files().get(file)).map(|f| f.path().to_path_buf()).ok_or(i18n::t("multibuffer.closed"))?;
    match open.tab(&path) {
        Some((buffer, syntax)) => {
            if w.multibuffer.as_mut().is_some_and(|m| m.sync(file, buffer)) {
                return Err(i18n::t("multibuffer.reopened").into());
            }
            let done = act(w, Some(&mut *buffer))?;
            told(syntax, buffer, done);
            Ok(None)
        }
        None => act(w, None).map(|_| Some(path)),
    }
}

/// What was typed in the input box goes in place of the line being changed (`workspace_submit`).
/// As `in_file`, the path comes back when the file was written.
pub(super) fn edit_row(w: &mut Workspace, mut open: Open, text: &str) -> Result<Option<PathBuf>, String> {
    if w.multi_busy() {
        return Err(i18n::t("multibuffer.busy").into());
    }
    let m = w.multibuffer.as_mut().ok_or(i18n::t("multibuffer.closed"))?;
    let (file, line) = m.editing.and_then(|row| m.view.line_of(row)).ok_or(i18n::t("multibuffer.no_line"))?;
    let path = m.view.files()[file].path().to_path_buf();
    match open.tab(&path) {
        Some((buffer, syntax)) => {
            // Typed in the tab meanwhile: the same line, wherever its row went.
            m.sync(file, buffer);
            let row = m.view.row_of(file, line).ok_or(i18n::t("multibuffer.line_gone"))?;
            let done = m.edit_row(row, text, Some(&mut *buffer))?;
            told(syntax, buffer, done);
            Ok(None)
        }
        None => m.edit_row(m.editing.unwrap_or_default(), text, None).map(|_| Some(path)),
    }
}

impl Editor {
    /// The workspace, and the open files beside it.
    fn with_tabs(&mut self) -> Option<(&mut Workspace, Open<'_>)> {
        let w = self.workspace.as_mut()?;
        Some((w, Open { path: self.path.as_deref(), buffer: &mut self.buffer, syntax: &mut self.syntax, unsent: &mut self.unsent, parked: &mut self.parked }))
    }
    /// Whether `file` is open in a tab: its changes from here wait there to be saved; any other
    /// file is written at once.
    fn in_a_tab(&self, file: &Path) -> bool {
        self.path.as_deref().is_some_and(|p| pado_lsp::same_file(p, file)) || self.parked.keys().any(|p| pado_lsp::same_file(p, file))
    }
    /// The files under review that are open in a tab show that tab's text.
    pub(crate) fn sync_tabs(&mut self) {
        let Some((w, mut open)) = self.with_tabs() else { return };
        let Some(m) = w.multibuffer.as_mut() else { return };
        for file in 0..m.view.files().len() {
            let path = m.view.files()[file].path().to_path_buf();
            if let Some((buffer, _)) = open.tab(&path) {
                m.sync(file, buffer);
            }
        }
    }
    /// Opens the selected task's last turn as one multibuffer.
    pub(super) fn open_multibuffer(&mut self, cx: &mut Context<Self>) {
        if let Some(w) = self.workspace.as_mut() {
            match w.open_multibuffer() {
                Ok(()) => w.error.clear(),
                Err(e) => w.error = e,
            }
        }
        self.sync_tabs();
        cx.notify();
    }
    /// Goes to where a line of a board item's report points: its work's multibuffer, at the file
    /// and line (`pado_board::review::Report::anchor`).
    pub(super) fn jump_to_report(&mut self, id: &str, path: &str, line: u32, cx: &mut Context<Self>) {
        let Some(w) = self.workspace.as_mut() else { return };
        w.open = true;
        if let Err(e) = w.jump_to(id, path, line) {
            w.error = e;
            return cx.notify();
        }
        w.error.clear();
        self.sync_tabs();
        // The tabs may have moved the rows: the place again.
        if let Some(m) = self.workspace.as_mut().and_then(|w| w.multibuffer.as_mut()) {
            m.jump(path, line);
        }
        cx.notify();
    }
    /// A change made from here to the tab on screen is an edit like any other: a suggestion for
    /// the text as it was goes with it (`invalidate_ai`).
    pub(super) fn edited_from_multi(&mut self, revision: u64) {
        if self.buffer.revision() != revision {
            self.invalidate_ai();
        }
    }
    fn multi_act(&mut self, file: usize, act: impl FnOnce(&mut Workspace, Option<&mut Buffer>) -> Result<Option<Done>, String>, cx: &mut Context<Self>) {
        let revision = self.buffer.revision();
        let Some((w, open)) = self.with_tabs() else { return };
        if let Some(m) = w.multibuffer.as_mut() {
            m.editing = None;
        }
        let result = in_file(w, open, file, act);
        if let Some(w) = self.workspace.as_mut() {
            match &result {
                Ok(_) => w.error.clear(),
                Err(e) => w.error = e.clone(),
            }
        }
        // A file not in a tab was written: among the user's edits, and a task that read it hears.
        if let Ok(Some(path)) = result {
            self.note_saved(&path);
        }
        self.edited_from_multi(revision);
        cx.notify();
    }

    /// The changes under review as one text, when it is open for the task on screen: each
    /// file's name, its hunks with a few lines around them, and for each hunk 수락 and 되돌리기.
    pub(super) fn multibuffer_view(&self, v: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(w) = self.workspace.as_ref() else { return v };
        let Some(m) = w.multibuffer.as_ref().filter(|m| w.selected.as_deref() == Some(m.task.as_str())) else { return v };
        let p = pal();
        let rows = m.view.rows();
        let files = m.view.files();
        let hunks: usize = files.iter().map(|f| f.review().hunks().len()).sum();
        let shown = files.iter().filter(|f| !f.review().hunks().is_empty() || f.too_large().is_some()).count();
        let top = m.top.min(rows.len().saturating_sub(1));
        let end = (top + MULTI_ROWS).min(rows.len());
        let left_out = m.view.left_out().len();
        let editing = m.editing;
        v.child(div().flex().items_center().gap(px(6.)).pt(px(4.))
            .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(i18n::tr!("multibuffer.title", shown = shown, hunks = hunks)))
            .when(m.reverted.is_some(), |v| v.child(ui::secondary("native-mb-undo", i18n::t("multibuffer.undo.btn")).tooltip(ui::tip(i18n::t("multibuffer.undo.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                let Some(file) = this.workspace.as_ref().and_then(|w| w.multibuffer.as_ref()).and_then(|m| m.reverted).map(|(file, _)| file) else { return };
                this.multi_act(file, |w, tab| w.multibuffer.as_mut().ok_or(i18n::t("multibuffer.closed"))?.undo(tab), cx);
            }))))
            .child(ui::ghost("native-mb-close", i18n::t("tasks.picker.keys.close")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if let Some(w) = this.workspace.as_mut() {
                    w.close_multibuffer();
                }
                cx.notify();
            }))))
        .when(left_out > 0, |v| v.child(div().text_size(px(12.)).text_color(c(p.warn)).child(i18n::tr!("multibuffer.left_out", v = pado_editor::multibuffer::MAX_FILES, left_out = left_out))))
        .when(hunks == 0 && shown == 0, |v| v.child(ui::muted(i18n::t("multibuffer.empty"))).child(self.next_steps(cx)))
        .when_some(editing, |v, row| v.child(div().flex().items_center().gap(px(8.))
            .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child(i18n::tr!("multibuffer.editing", v = m.file_at(row).map(|(f, _)| m.name(f)).unwrap_or_default(), v2 = m.view.line_of(row).map_or(0, |(_, l)| l + 1))))
            .child(ui::ghost("native-mb-edit-cancel", i18n::t("board.share.drop.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if let Some(w) = this.workspace.as_mut() {
                    if let Some(m) = w.multibuffer.as_mut() {
                        m.editing = None;
                    }
                    w.input = None;
                    w.typing = false;
                }
                cx.notify();
            })))))
        .when(top > 0, |v| v.child(ui::ghost("native-mb-up", i18n::tr!("multibuffer.up.btn", top = top)).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
            if let Some(m) = this.workspace.as_mut().and_then(|w| w.multibuffer.as_mut()) {
                m.top = m.top.saturating_sub(MULTI_ROWS);
            }
            cx.notify();
        }))))
        .child(div().flex().flex_col().rounded(px(6.)).border_1().border_color(c(p.line)).bg(c(p.raised)).font(font(ui::MONO)).text_size(px(11.5)).line_height(px(17.)).overflow_hidden()
            .children((top..end).map(|row| {
                let kind = rows[row];
                let hunk = m.view.hunk_at(row);
                // Above the first row of each hunk, what can be done with it.
                let bar = hunk.filter(|&(f, h)| m.view.hunk_row(f, h) == Some(row)).map(|(f, h)| {
                    let review = files[f].review();
                    let one = &review.hunks()[h];
                    div().flex().items_center().gap(px(6.)).px(px(8.)).py(px(3.)).bg(c(p.panel)).font(font(ui::UI)).text_size(px(11.5)).text_color(c(p.fg3))
                        .child(div().flex_1().min_w(px(0.)).child(i18n::tr!("multibuffer.hunk", v = h + 1, n = one.old_lines.len(), n2 = one.new_lines.len())))
                        .child(ui::ghost(("native-mb-accept", row), i18n::t("multibuffer.accept.btn")).tooltip(ui::tip(i18n::t("multibuffer.accept.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(m) = this.workspace.as_mut().and_then(|w| w.multibuffer.as_mut()) {
                                m.editing = None;
                                m.accept(f, h);
                            }
                            cx.notify();
                        })))
                        .child(ui::ghost(("native-mb-revert", row), i18n::t("multibuffer.revert.btn")).tooltip(ui::tip(i18n::t("multibuffer.revert.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            this.multi_act(f, move |w, tab| w.multibuffer.as_mut().ok_or(i18n::t("multibuffer.closed"))?.revert(f, h, tab), cx);
                        })))
                });
                let marked = m.target == Some(row) || editing == Some(row);
                let text = m.row_text(row).unwrap_or("").chars().take(400).collect::<String>();
                let line = match kind {
                    Row::Header { file } => {
                        let path = files[file].path().to_path_buf();
                        let first = files[file].review().hunks().first().map_or(0, |h| h.new_range.start);
                        // Where a change made here goes: the tab, or straight to the disk.
                        let (saves, tip, color) = if self.in_a_tab(&path) { ("multibuffer.in_tab", "multibuffer.in_tab.tip", p.fg3) } else { ("multibuffer.saves_now", "multibuffer.saves_now.tip", p.warn) };
                        div().id(("native-mb-row", row)).flex().items_center().gap(px(6.)).px(px(8.)).py(px(4.)).border_t_1().border_color(c(p.line)).font(font(ui::UI)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(c(p.fg)).cursor_pointer()
                            .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).child(m.name(file)))
                            .child(div().id(("native-mb-saves", row)).flex_none().text_size(px(11.)).font_weight(FontWeight::NORMAL).text_color(c(color)).child(i18n::t(saves)).tooltip(ui::tip(i18n::t(tip))))
                            .tooltip(ui::tip(i18n::t("multibuffer.open.tip")))
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                this.jump(Place { path: path.clone(), line: first as u32, col: 0, end_line: first as u32, end_col: 0 }, cx);
                                window.focus(&this.focus);
                                this.sync_tabs();
                            }))
                    }
                    Row::Line { line, .. } => {
                        let changed = hunk.is_some();
                        div().id(("native-mb-row", row)).flex().px(px(8.)).cursor_text()
                            .when(changed, |v| v.bg(c(p.hover)))
                            .child(div().w(px(44.)).flex_none().text_color(c(p.fg4)).child(format!("{:>4}", line + 1)))
                            .child(div().w(px(12.)).flex_none().text_color(c(p.ok)).child(if changed { "+" } else { "" }))
                            .child(div().flex_1().min_w(px(0.)).whitespace_nowrap().overflow_hidden().text_color(c(if changed { p.ok } else { p.fg2 })).child(text.clone()))
                            .tooltip(ui::tip(i18n::t("multibuffer.line.tip")))
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    if let Some(m) = w.multibuffer.as_mut() {
                                        m.editing = Some(row);
                                        m.target = Some(row);
                                    }
                                    let mut prompt = ai::Prompt::default();
                                    prompt.replace(None, &text, None, false);
                                    w.input = Some(prompt);
                                    w.typing = true;
                                }
                                window.focus(&this.native_input_focus);
                                cx.notify();
                            }))
                    }
                    Row::Removed { .. } => div().id(("native-mb-row", row)).flex().px(px(8.)).bg(c(p.err_bg))
                        .child(div().w(px(44.)).flex_none())
                        .child(div().w(px(12.)).flex_none().text_color(c(p.err)).child("-"))
                        .child(div().flex_1().min_w(px(0.)).whitespace_nowrap().overflow_hidden().text_color(c(p.err)).child(text)),
                    Row::Gap { .. } => div().id(("native-mb-row", row)).px(px(8.)).text_color(c(p.fg4)).child("⋯"),
                    Row::TooLarge { bytes, .. } => div().id(("native-mb-row", row)).px(px(8.)).py(px(3.)).font(font(ui::UI)).text_size(px(12.)).text_color(c(p.fg3))
                        .child(i18n::tr!("multibuffer.too_big", size = size_text(bytes as u64), size2 = size_text(pado_editor::multibuffer::MAX_FILE_BYTES as u64))),
                };
                let line = if marked { line.border_l_2().border_color(c(p.accent)) } else { line };
                div().flex().flex_col().children(bar).child(line)
            })))
        .when(end < rows.len(), |v| v.child(ui::ghost("native-mb-down", i18n::tr!("multibuffer.down.btn", v = rows.len() - end)).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
            if let Some(m) = this.workspace.as_mut().and_then(|w| w.multibuffer.as_mut()) {
                m.top += MULTI_ROWS;
            }
            cx.notify();
        }))))
    }
}
