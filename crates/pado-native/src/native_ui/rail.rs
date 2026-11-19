//! The rail down the side: the views, and the tasks under them.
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

/// A thin line between groups of rail buttons.
pub(super) fn rail_divider() -> Div {
    div().w(px(24.)).h(px(1.)).flex_none().my(px(4.)).bg(c(pal().line))
}

impl Editor {
    /// Rail buttons that open a view of the workbench panel; a second press puts the panel away.
    pub(super) fn rail_group(&self, items: &[(View, &'static str, &'static str, usize)], selected: Option<View>, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        items
            .iter()
            .map(|&(view, name, label, i)| {
                rail_button(("native-rail", i), name, label, selected == Some(view)).on_mouse_down(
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
            .child(rail_button("rail-files", "files", "탐색기 · 파일 트리 (Ctrl+B)", files).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.sidebar = !this.sidebar;
                    cx.notify();
                }),
            ))
            .children(self.rail_group(&[
                (View::Chart, "pado-chart", "해도 · 코드 구조 지도", 0),
                (View::Review, "git-compare-arrows", "변경 검토 · 에이전트가 고친 diff", 1),
            ], selected, cx))
            .child(rail_divider())
            .children(self.rail_group(&[
                (View::Tasks, "pado-tasks", "에이전트 작업 · 맡긴 일", 2),
                (View::Board, "layout-dashboard", "작업판 · 할 일 보드", 3),
                (View::Memory, "pado-memory", "기억 · 프로젝트 메모", 4),
            ], selected, cx))
            .child(rail_divider())
            .children(self.rail_group(&[(View::Agents, "pado-agents", "에이전트 · 스킬 · MCP 연결 관리", 5)], selected, cx))
            .child(div().flex_1())
            .child(rail_button("rail-settings", "settings", "설정 (Ctrl+, · 모양·AI·저장 공간)", selected == Some(View::Settings)).on_mouse_down(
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
