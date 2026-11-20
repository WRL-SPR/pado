//! The rail down the side: the views, and the tasks under them.
use crate::i18n;
use super::*;

/// Compact tools with their names available on hover.
pub(super) fn rail_button(id: impl Into<ElementId>, name: &'static str, label: &'static str, on: bool) -> Stateful<Div> {
    let p = pal();
    div()
        .id(id)
        .group("rail")
        .w(px(36.))
        .h(px(36.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .relative()
        .rounded(px(12.))
        .when(on, |v| v.bg(c(p.raised)))
        .hover(move |s| s.bg(c(if on { p.raised } else { p.hover })))
        .cursor(CursorStyle::PointingHand)
        // The chosen button is also marked by a bar on its left edge, for when the fill is hard to tell.
        .when(on, |v| v.child(div().absolute().left(px(-5.)).top(px(11.)).w(px(3.)).h(px(14.)).rounded(px(2.)).bg(c(p.accent))))
        .child(ui::icon(name, 19., if on { p.fg } else { p.fg3 }).group_hover("rail", move |s| s.text_color(c(p.fg))))
        .tooltip(ui::tip(label))
}

/// A count on a rail button's corner.
fn rail_badge(n: usize) -> Div {
    let p = pal();
    div().absolute().top(px(2.)).right(px(1.)).min_w(px(15.)).h(px(15.)).px(px(3.)).flex().items_center().justify_center().rounded(px(8.)).bg(c(theme::SEAL)).text_size(px(9.5)).font_weight(FontWeight::SEMIBOLD).text_color(c(0xffffff)).border_1().border_color(c(p.window))
        .child(if n > 99 { "99+".to_string() } else { n.to_string() })
}

/// A thin line between groups of rail buttons.
pub(super) fn rail_divider() -> Div {
    div().w(px(24.)).h(px(1.)).flex_none().my(px(4.)).bg(c(pal().line))
}

impl Editor {
    /// Rail buttons that open a view of the workbench panel; a second press puts the panel away.
    pub(super) fn rail_group(&self, items: &[(View, &'static str, &'static str, usize)], selected: Option<View>, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        // What finished or asks while the tasks were not in view, by the badge settings.
        let waiting = self.badge_done.0 + self.badge_done.1 + if self.badge_gates.1 { self.badge_gates.0 } else { 0 };
        items
            .iter()
            .map(|&(view, name, label, i)| {
                rail_button(("native-rail", i), name, label, selected == Some(view))
                    .when(view == View::Tasks && waiting > 0, |b| b.child(rail_badge(waiting)))
                    .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            w.input = None;
                            w.ranging = None;
                            w.returning = None;
                            w.typing = false;
                            w.open = !(w.open && w.view == view);
                            w.view = view;
                            if w.open && view == View::Chart {
                                w.query_chart(String::new());
                                if w.chart_city {
                                    w.query_city();
                                }
                            }
                            if w.open && view == View::Review {
                                w.request_review();
                            }
                            if w.open && view == View::Memory {
                                w.naming_note = false;
                                w.reload_notes();
                            }
                        }
                        if view == View::Board {
                            window.focus(&this.native_input_focus);
                        }
                        cx.notify();
                    }),
                )
            })
            .collect()
    }
    pub fn render_rail(&self, cx: &mut Context<Self>) -> Div {
        let selected = self.workspace.as_ref().filter(|w| w.open).map(|w| w.view);
        let files = self.sidebar;
        div()
            .w(px(48.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .pt(px(2.))
            .pb(px(6.))
            .child(rail_button("rail-files", "files", i18n::t("rail.files.tip"), files).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.sidebar = !this.sidebar;
                    cx.notify();
                }),
            ))
            .children(self.rail_group(&[
                (View::Chart, "pado-chart", i18n::t("rail.chart.tip"), 0),
                (View::Review, "git-compare-arrows", i18n::t("rail.review.tip"), 1),
            ], selected, cx))
            .child(rail_divider())
            .children(self.rail_group(&[
                (View::Tasks, "pado-tasks", i18n::t("rail.tasks.tip"), 2),
                (View::Board, "layout-dashboard", i18n::t("rail.board.tip"), 3),
                (View::Memory, "pado-memory", i18n::t("rail.memory.tip"), 4),
            ], selected, cx))
            .child(rail_divider())
            .children(self.rail_group(&[(View::Agents, "pado-agents", i18n::t("rail.agents.tip"), 5)], selected, cx))
            .child(div().flex_1())
            .child(rail_button("rail-settings", "settings", i18n::t("rail.settings.tip"), selected == Some(View::Settings)).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.input = None;
                        w.ranging = None;
                        w.returning = None;
                        w.typing = false;
                        // Like the other rail buttons: a second press puts the panel away.
                        w.open = !(w.open && w.view == View::Settings);
                        w.view = View::Settings;
                    }
                    cx.notify();
                }),
            ))
    }
}
