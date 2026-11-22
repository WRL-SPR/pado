//! The review view: what the task's last turn changed, file by file.
use crate::i18n;
use super::*;

/// Where Ctrl+Tab goes among the file tabs and the review tab after them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabTarget {
    File(usize),
    Review,
}

/// The tab `delta` steps from the one in front: the files in order, then the review tab when it
/// is open, round the end.
pub(crate) fn tab_after(files: usize, at: Option<usize>, review: bool, on_review: bool, delta: isize) -> Option<TabTarget> {
    let count = files + review as usize;
    if count == 0 {
        return None;
    }
    let now = if on_review && review { files } else { at.unwrap_or(0).min(count - 1) };
    let next = (now as isize + delta).rem_euclid(count as isize) as usize;
    Some(if next == files { TabTarget::Review } else { TabTarget::File(next) })
}

impl Editor {
    /// Brings the review tab to the front, on the task its changes are from.
    pub(crate) fn show_review_tab(&mut self, cx: &mut Context<Self>) {
        let Some(w) = self.workspace.as_mut() else { return };
        let Some(task) = w.multibuffer.as_ref().map(|m| m.task.clone()) else { return };
        w.selected = Some(task);
        self.review_active = true;
        self.focus_review = true;
        cx.notify();
    }
    /// Ctrl+W on the review tab: the review closes; the file behind it comes back.
    fn review_close(&mut self, _: &crate::CloseTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(w) = self.workspace.as_mut() {
            w.close_multibuffer();
        }
        self.review_active = false;
        window.focus(&self.focus);
        cx.notify();
    }
    /// Esc: back to the file, the review kept as a tab.
    fn review_leave(&mut self, _: &crate::OneCursor, window: &mut Window, cx: &mut Context<Self>) {
        if self.path.is_some() {
            self.review_active = false;
            window.focus(&self.focus);
            cx.notify();
        }
    }
    fn review_next_tab(&mut self, _: &crate::NextTab, window: &mut Window, cx: &mut Context<Self>) {
        self.step_tab(1, window, cx);
    }
    fn review_prev_tab(&mut self, _: &crate::PrevTab, window: &mut Window, cx: &mut Context<Self>) {
        self.step_tab(-1, window, cx);
    }
    /// Ctrl+Tab and Ctrl+Shift+Tab among the file tabs and the review tab.
    pub(crate) fn step_tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let review = self.workspace.as_ref().is_some_and(|w| w.multibuffer.is_some());
        match tab_after(self.tabs.paths().len(), self.tabs.active_index(), review, self.review_active, delta) {
            Some(TabTarget::Review) => self.show_review_tab(cx),
            Some(TabTarget::File(i)) => {
                self.review_active = false;
                if let Some(path) = self.tabs.paths().get(i).cloned() {
                    self.load(path, cx);
                }
                window.focus(&self.focus);
                cx.notify();
            }
            None => {}
        }
    }
    fn review_scroll_by(&mut self, dy: f32, cx: &mut Context<Self>) {
        let (now, most) = (self.review_scroll.offset(), self.review_scroll.max_offset().height);
        let y = (now.y + px(dy)).clamp(-most, px(0.));
        self.review_scroll.set_offset(point(now.x, y));
        cx.notify();
    }
    fn review_up(&mut self, _: &crate::Up, _: &mut Window, cx: &mut Context<Self>) {
        self.review_scroll_by(40., cx);
    }
    fn review_down(&mut self, _: &crate::Down, _: &mut Window, cx: &mut Context<Self>) {
        self.review_scroll_by(-40., cx);
    }
    fn review_page_up(&mut self, _: &crate::PageUp, _: &mut Window, cx: &mut Context<Self>) {
        self.review_scroll_by(400., cx);
    }
    fn review_page_down(&mut self, _: &crate::PageDown, _: &mut Window, cx: &mut Context<Self>) {
        self.review_scroll_by(-400., cx);
    }
    /// Alt+F5 and Shift+Alt+F5: the next or the previous changed part, near the top.
    pub(crate) fn review_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(m) = self.workspace.as_mut().and_then(|w| w.multibuffer.as_mut()) && m.step_hunk(forward).is_some() {
            self.review_scroll.set_offset(point(px(0.), px(0.)));
        }
        cx.notify();
    }
    fn review_next_change(&mut self, _: &crate::NextChange, _: &mut Window, cx: &mut Context<Self>) {
        self.review_step(true, cx);
    }
    fn review_prev_change(&mut self, _: &crate::PrevChange, _: &mut Window, cx: &mut Context<Self>) {
        self.review_step(false, cx);
    }
    /// The review tab's page, in the middle where the file was: the turn's changes as one
    /// multibuffer, with room for long lines.
    pub(crate) fn review_tab_body(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = pal();
        div().id("review-tab").flex_1().min_h(px(0.)).flex().flex_col().key_context("ReviewTab").track_focus(&self.review_focus).font(font(ui::UI)).text_size(px(13.)).cursor(CursorStyle::Arrow)
            .on_action(cx.listener(Self::review_close))
            .on_action(cx.listener(Self::review_leave))
            .on_action(cx.listener(Self::review_next_tab))
            .on_action(cx.listener(Self::review_prev_tab))
            .on_action(cx.listener(Self::review_up))
            .on_action(cx.listener(Self::review_down))
            .on_action(cx.listener(Self::review_page_up))
            .on_action(cx.listener(Self::review_page_down))
            .on_action(cx.listener(Self::review_next_change))
            .on_action(cx.listener(Self::review_prev_change))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, _| window.focus(&this.review_focus)))
            .child(div().id("review-tab-scroll").flex_1().min_h(px(0.)).overflow_y_scroll().track_scroll(&self.review_scroll).px(px(18.)).py(px(12.))
                .child(self.multibuffer_view(div().id("review-tab-rows").flex().flex_col().gap(px(8.)).children(self.coach_mark(View::Review, cx)), cx))
                .child(div().pt(px(10.)).text_size(px(11.5)).text_color(c(p.fg4)).child(i18n::t("review.center.keys"))))
    }
    /// The review view: what the task's last turn changed, file by file.
    pub(super) fn review_view(&self, v: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(w) = self.workspace.as_ref() else { return v };
        let p = pal();
        let review = w.review.clone();
        let (review_files, revert_armed) = (w.review_files.clone(), w.revert_armed.clone());
        let (folder_files, folder_total) = (w.folder_files.clone(), w.folder_total);
        // The last file put back, when it belongs to the task on screen.
        let revert_undo = w.revert_undo.as_ref().filter(|(task, ..)| w.selected.as_deref() == Some(task.as_str())).map(|(_, path, _)| path.clone());
        let (some, whole) = (!review_files.is_empty(), revert_armed.as_deref() == Some(""));
        let any_later = review_files.iter().any(|file| file.later);
        // The turn's changes open as one multibuffer below: the list of files gives way to it.
        let multi_open = w.multibuffer.as_ref().is_some_and(|m| w.selected.as_deref() == Some(m.task.as_str()));
        let in_middle = multi_open && self.review_active;
        v.when(!in_middle, |v| v.children(self.coach_mark(View::Review, cx)))
        .child(div().flex().flex_wrap().items_center().gap(px(6.)).child(ui::ghost("native-review-refresh", i18n::t("review.refresh.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
            if let Some(w) = this.workspace.as_mut() {
                w.request_review();
            }
            cx.notify();
        })))
        .when(some && !multi_open, |v| v.child(ui::secondary("native-review-multi", i18n::t("review.multi.btn")).tooltip(ui::tip(i18n::t("review.multi.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.open_multibuffer(cx)))))
        .when(multi_open && !self.review_active, |v| v.child(ui::secondary("native-review-tab", i18n::t("review.center.show.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.show_review_tab(cx)))))
        .when(some, |v| {
            let label = if whole && any_later { i18n::t("review.revert.later.btn") } else if whole { i18n::t("review.revert.armed_all.btn") } else { i18n::t("review.revert.turn.btn") };
            let btn = if whole { ui::destructive("native-review-revert-all", label) } else { ui::secondary("native-review-revert-all", label) };
            v.child(btn.tooltip(ui::tip(i18n::t("review.revert.turn.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
            if let Some(w) = this.workspace.as_mut() {
                match w.revert_turn() {
                    Ok(()) => w.error.clear(),
                    Err(e) => w.error = e,
                }
            }
            cx.notify();
        })))
        }))
        // Nothing to say (no task chosen): no empty line where the words would be.
        .when(!review.is_empty(), |v| v.child(div().text_size(px(12.5)).line_height(px(19.)).text_color(c(p.fg2)).child(review.clone())))
        .when_some(revert_undo, |v, path| v.child(div().flex().items_center().gap(px(8.))
            .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.ok)).child(if path.is_empty() { i18n::t("review.reverted.all").to_string() } else { i18n::tr!("review.reverted.file", path = path) }))
            .child(ui::secondary("native-review-undo", i18n::t("review.reverted.undo.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if let Some(w) = this.workspace.as_mut() {
                    if let Err(e) = w.undo_revert() {
                        w.error = e;
                    }
                }
                cx.notify();
            })))))
        .children(review_files.into_iter().enumerate().map(|(i, file)| {
            let armed = revert_armed.as_deref() == Some(file.path.as_str()) && !file.path.is_empty();
            let path = file.path.clone();
            let what = match file.status.as_str() { "A" => i18n::t("review.file.added"), "D" => i18n::t("review.file.deleted"), _ => i18n::t("review.file.modified") };
            div().flex().flex_col().gap(px(5.))
                // The path on a line of its own: beside the note and the button it broke in two.
                .child(div().font(font(ui::MONO)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child(file.path.clone()))
                .child(div().flex().items_center().gap(px(8.))
                    .child(div().flex_1().min_w(px(0.)).text_size(px(11.5)).text_color(c(if file.later { p.warn } else { p.fg3 })).child(if file.later { i18n::tr!("review.file.later", what = what) } else { what.to_string() }))
                    .child({
                        let label = if armed && file.later { i18n::t("review.revert.later.btn") } else if armed { i18n::t("review.revert.armed.btn") } else { i18n::t("review.revert.file.btn") };
                        let btn = if armed { ui::destructive(("native-review-revert", i), label) } else { ui::ghost(("native-review-revert", i), label) };
                        btn.tooltip(ui::tip(match file.status.as_str() { "A" => i18n::t("review.revert.added.tip"), "D" => i18n::t("review.revert.deleted.tip"), _ => i18n::t("review.revert.modified.tip") })).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            match w.revert_file(&path) {
                                Ok(()) => w.error.clear(),
                                Err(e) => w.error = e,
                            }
                        }
                        cx.notify();
                    }))
                    }))
                // With the multibuffer in the middle, the list here is the files alone.
                .when(!multi_open, |d| d.child(if file.diff.trim().is_empty() { div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("review.no_diff")) } else { diff_block(&file.diff) }))
        }))
        // What the folder has not committed, apart from the turn above. Shown, not put
        // back from here: these may be the user's own work.
        .when(folder_total > 0, |v| v
            .child(div().pt(px(8.)).flex().flex_col().gap(px(3.))
                .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(if some { i18n::tr!("review.folder.other", folder_total = folder_total) } else { i18n::tr!("review.folder.all", folder_total = folder_total) }))
                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(if folder_total > folder_files.len() { i18n::tr!("review.folder.vs_commit_some", n = folder_files.len()) } else { i18n::t("review.folder.vs_commit").to_string() })))
            .children(folder_files.into_iter().map(|file| {
                let what = match file.status.as_str() { "A" => i18n::t("review.file.added"), "D" => i18n::t("review.file.deleted"), _ => i18n::t("review.file.modified") };
                div().flex().flex_col().gap(px(5.))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child(file.path.clone()))
                        .child(div().flex_none().text_size(px(11.5)).text_color(c(p.fg3)).child(what)))
                    .child(if file.diff.trim().is_empty() { div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("review.no_diff")) } else { diff_block(&file.diff) })
            })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn ctrl_tab_goes_through_the_files_then_the_review_round_the_end() {
        use TabTarget::*;
        assert_eq!(tab_after(2, Some(0), true, false, 1), Some(File(1)));
        assert_eq!(tab_after(2, Some(1), true, false, 1), Some(Review));
        assert_eq!(tab_after(2, Some(1), true, true, 1), Some(File(0)));
        assert_eq!(tab_after(2, Some(0), true, false, -1), Some(Review));
        assert_eq!(tab_after(2, Some(1), true, true, -1), Some(File(1)));
        // No review open: the files alone; no file: the review alone.
        assert_eq!(tab_after(2, Some(1), false, false, 1), Some(File(0)));
        assert_eq!(tab_after(0, None, true, true, 1), Some(Review));
        assert_eq!(tab_after(0, None, false, false, 1), None);
    }
}
