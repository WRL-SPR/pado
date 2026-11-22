//! The review view: what the task's last turn changed, file by file.
use crate::i18n;
use super::*;

impl Editor {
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
        v.children(self.coach_mark(View::Review, cx))
        .child(div().flex().flex_wrap().items_center().gap(px(6.)).child(ui::ghost("native-review-refresh", i18n::t("review.refresh.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
            if let Some(w) = this.workspace.as_mut() {
                w.request_review();
            }
            cx.notify();
        })))
        .when(some && !multi_open, |v| v.child(ui::secondary("native-review-multi", i18n::t("review.multi.btn")).tooltip(ui::tip(i18n::t("review.multi.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.open_multibuffer(cx)))))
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
        .children(review_files.into_iter().filter(|_| !multi_open).enumerate().map(|(i, file)| {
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
                .child(if file.diff.trim().is_empty() { div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("review.no_diff")) } else { diff_block(&file.diff) })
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
