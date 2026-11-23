//! The five-minute sample on screen: starting it, its four tips, and what to do once every part
//! of a turn is looked at. What moves the tips on is in `workspace::tour`.
use crate::i18n;
use super::*;
use crate::workspace::tour::TourStep;

impl Editor {
    /// Unpacks the sample and opens it, with its main file in the editor and the request in the
    /// box, ready to send.
    pub(crate) fn start_sample(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_close(cx) {
            return;
        }
        let Some(started) = self.workspace.as_mut().map(|w| w.start_tour()) else { return };
        match started {
            Ok(root) => {
                while !self.tabs.paths().is_empty() {
                    self.finish_close(0, cx);
                }
                self.tree = Some(pado_editor::Tree::new(&root));
                self.load(root.join(crate::workspace::tour::SAMPLE_FILES[0].0), cx);
                window.focus(&self.native_input_focus);
            }
            Err(error) => {
                if let Some(w) = self.workspace.as_mut() {
                    w.error = error;
                }
            }
        }
        cx.notify();
    }

    /// The sample's tip for the view `here`, when it has one there.
    pub(super) fn coach_mark(&self, here: View, cx: &mut Context<Self>) -> Option<Div> {
        let w = self.workspace.as_ref()?;
        let step = w.tour.as_ref()?.step;
        let (view, text) = match step {
            TourStep::Send => (View::Tasks, i18n::t("tour.tip.send")),
            TourStep::Working => (View::Tasks, i18n::t("tour.tip.working")),
            TourStep::Review => (View::Review, i18n::t("tour.tip.review")),
            TourStep::Edit => (View::Review, i18n::t("tour.tip.edit")),
            TourStep::Next => (View::Review, i18n::t("tour.tip.next")),
        };
        if view != here {
            return None;
        }
        let p = pal();
        Some(div().mx(px(if here == View::Tasks { 10. } else { 0. })).mb(px(6.)).p(px(10.)).flex_none().flex().flex_col().gap(px(6.)).rounded(px(ui::RADIUS)).border_1().border_color(c(p.accent)).bg(c(p.raised)).text_size(px(12.5)).line_height(px(18.))
            .child(div().flex().items_center().gap(px(6.))
                .child(ui::icon("sparkles", 13., p.accent))
                .child(div().flex_1().text_size(px(11.5)).text_color(c(p.fg3)).child(i18n::tr!("tour.tip.count", n = step.tip())))
                .child(ui::ghost("tour-end", i18n::t("tour.end.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.end_tour();
                    }
                    cx.notify();
                }))))
            .child(div().text_color(c(p.fg)).child(text))
            // The last tip: what to remember, and a folder of one's own next.
            .when(step == TourStep::Next, |d| d
                .child(div().flex().flex_col().gap(px(3.)).text_size(px(12.)).text_color(c(p.fg2))
                    .children(crate::workspace::onboarding::KEYS.into_iter().map(|(what, keys)| div().flex().items_center().gap(px(8.)).child(div().flex_1().child(i18n::t(what))).child(div().flex_none().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg3)).child(keys.join(" + "))))))
                .child(div().flex().gap(px(6.))
                    .child(ui::primary("tour-own-folder", i18n::t("tour.own_folder.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, e, window, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            w.end_tour();
                        }
                        this.open_project(e, window, cx);
                    }))))))
    }

    /// Once every part of the turn is looked at: commit its files, ask for more, or put it all
    /// back. In place of the empty multibuffer.
    pub(super) fn next_steps(&self, cx: &mut Context<Self>) -> Div {
        let p = pal();
        let Some(w) = self.workspace.as_ref() else { return div() };
        let can_commit = w.copy_ok && !w.review_files.is_empty();
        let (committing, note, armed) = (w.committing, w.turn_note.clone(), w.revert_armed.as_deref() == Some(""));
        div().p(px(10.)).flex().flex_col().gap(px(8.)).rounded(px(ui::RADIUS)).border_1().border_color(c(p.line)).bg(c(p.panel))
            .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(i18n::t("review.next.title")))
            .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("review.next.desc")))
            .child(div().flex().flex_wrap().gap(px(6.))
                .when(can_commit, |d| d.child(ui::primary("review-next-commit", if committing { i18n::t("review.next.committing") } else { i18n::t("review.next.commit.btn") }).tooltip(ui::tip(i18n::t("review.next.commit.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    if let Some(w) = this.workspace.as_mut() && let Err(e) = w.commit_turn() {
                        w.error = e;
                    }
                    cx.notify();
                }))))
                .child(ui::secondary("review-next-more", i18n::t("review.next.more.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.open = true;
                        w.view = View::Tasks;
                        w.overview = false;
                        w.typing = true;
                        w.input.get_or_insert_with(ai::Prompt::chat);
                    }
                    window.focus(&this.native_input_focus);
                    cx.notify();
                })))
                .child(if armed { ui::destructive("review-next-revert", i18n::t("review.revert.armed_all.btn")) } else { ui::ghost("review-next-revert", i18n::t("review.next.revert.btn")) }.tooltip(ui::tip(i18n::t("review.revert.turn.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        match w.revert_turn() {
                            Ok(()) => w.error.clear(),
                            Err(e) => w.error = e,
                        }
                    }
                    cx.notify();
                }))))
            .when(!can_commit, |d| d.child(div().text_size(px(11.5)).text_color(c(p.fg4)).child(i18n::t("review.next.no_git"))))
            .when(!note.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(c(p.ok)).child(note)))
    }
}
