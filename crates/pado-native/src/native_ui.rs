//! GPUI workbench views, using the same backend that the compatibility shell calls. How they
//! look is `ui.rs`: the old shell's ink and ivory.
use crate::{Editor, ai, theme, ui::{self, c, pal}, workspace::{McpSearch, McpUpdates, SkillStage, View}};
use gpui::{div, prelude::*, px, *};

/// Compact tools with their names available on hover.
fn rail_button(id: impl Into<ElementId>, name: &'static str, label: &'static str, on: bool) -> Stateful<Div> {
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
fn rail_divider() -> Div {
    div().w(px(24.)).h(px(1.)).flex_none().my(px(4.)).bg(c(pal().line))
}

/// A board item's state in the user's words rather than the file's, and the colour that goes with it.
fn status_word(status: &str) -> (&'static str, u32) {
    let p = pal();
    match status {
        "todo" => ("대기", p.fg3),
        "doing" => ("진행 중", p.fg),
        "review" => ("확인 필요", p.warn),
        "done" => ("끝남", p.ok),
        "blocked" => ("막힘", p.err),
        _ => ("알 수 없음", p.fg3),
    }
}

/// A number of bytes as a person reads it.
pub fn size_text(bytes: u64) -> String {
    let mb = bytes as f64 / (1024. * 1024.);
    if mb >= 1024. { format!("{:.1}GB", mb / 1024.) } else if mb >= 1. { format!("{mb:.0}MB") } else { format!("{}KB", bytes.div_ceil(1024)) }
}
/// What a part of the data folder is, in the user's words.
fn part_name(name: &str) -> &str {
    match name {
        "browser" => "작업별 브라우저 프로필",
        "EBWebView" => "호환 화면의 웹뷰 데이터",
        "servers" => "언어 서버",
        "checkpoints" => "폴더 스냅샷",
        "tasks" => "작업 기록",
        "boards" => "작업판",
        "worktrees" => "작업 복사본",
        "trials" => "합쳐 보기 복사본",
        "gate-log" => "관문 기록",
        "memory" => "기억 메모",
        "library" => "스킬·흐름",
        "extensions" => "확장",
        "tools" => "도구(데스크톱 도구)",
        other => other,
    }
}
impl Editor {
    /// Asks in the system's own dialog before fetching the desktop tool: what it is, from where,
    /// how large, and what is (and isn't) changed on this computer.
    pub fn fetch_desktop_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.as_ref().is_none_or(|w| w.desktop_fetching) {
            return;
        }
        let detail = format!(
            "Cua-Driver {} (MIT, Cua AI)를 GitHub의 trycua/cua 릴리스에서 받아요. 약 {}예요.\n\nCua가 공개한 SHA-256과 같을 때만 Pado의 데이터 폴더(tools\\cua-driver)에 풀어요. 설치 프로그램은 돌리지 않아서 시작 프로그램, PATH, 다른 에이전트의 설정은 바뀌지 않아요. 쓸 때는 사용 통계와 업데이트 확인을 꺼요.\n\n{}일 넘게 쓰지 않으면 저장 공간 정리에 나와요.",
            pado_core::desktop::CHECKED_VERSION,
            size_text(pado_core::desktop::RELEASE_BYTES),
            pado_core::desktop::UNUSED_DAYS
        );
        let answer = window.prompt(PromptLevel::Info, "데스크톱 도구를 내려받을까요?", Some(&detail), &["내려받기", "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.fetch_desktop();
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

/// What a clean-up would remove, as lines for the dialog and the settings.
fn removal_lines(plan: &[pado_core::storage::Removal]) -> Vec<String> {
    use pado_core::storage::Why;
    let of = |why: Why| plan.iter().filter(move |r| r.why == why);
    let total = |why: Why| of(why).map(|r| r.bytes).sum::<u64>();
    let mut lines = vec![];
    if of(Why::Rebuildable).count() > 0 {
        lines.push(format!("작업 {}개의 브라우저가 스스로 받아 둔 부속과 캐시 ({}, 다시 받아요. 로그인은 그대로예요)", of(Why::Rebuildable).count(), size_text(total(Why::Rebuildable))));
    }
    if of(Why::NoTask).count() > 0 {
        lines.push(format!("작업이 없어진 브라우저 프로필 {}개 ({})", of(Why::NoTask).count(), size_text(total(Why::NoTask))));
    }
    if of(Why::IdleTask).count() > 0 {
        lines.push(format!("{}일 넘게 쓰지 않은 작업의 브라우저 프로필 {}개 ({})", pado_core::storage::PROFILE_DAYS, of(Why::IdleTask).count(), size_text(total(Why::IdleTask))));
    }
    if of(Why::OldLog).count() > 0 {
        lines.push(format!("{}일 지난 관문 기록 {}개 ({})", pado_core::storage::GATE_LOG_DAYS, of(Why::OldLog).count(), size_text(total(Why::OldLog))));
    }
    if of(Why::UnusedServer).count() > 0 {
        lines.push(format!("{}일 넘게 쓰지 않은 언어 서버 {}개 ({}, 필요하면 다시 설치해요)", pado_core::servers::UNUSED_DAYS, of(Why::UnusedServer).count(), size_text(total(Why::UnusedServer))));
    }
    if of(Why::OldVersion).count() > 0 {
        lines.push(format!("지금 쓰지 않는 예전 버전의 도구 {}개 ({})", of(Why::OldVersion).count(), size_text(total(Why::OldVersion))));
    }
    if of(Why::SignedIn).count() > 0 {
        lines.push(format!("Edge가 내 계정으로 저절로 로그인한 작업 브라우저 프로필 {}개 ({}, 동기화된 비밀번호·기록이 들어 있을 수 있어요)", of(Why::SignedIn).count(), size_text(total(Why::SignedIn))));
    }
    if of(Why::UnusedTool).count() > 0 {
        lines.push(format!("{}일 넘게 쓰지 않은 데스크톱 도구 ({}, 필요하면 다시 받아요)", pado_core::desktop::UNUSED_DAYS, size_text(total(Why::UnusedTool))));
    }
    if of(Why::OldSnapshots).count() > 0 {
        lines.push(format!("폴더마다 최근 {}개를 넘는 스냅샷 {}개", pado_core::storage::SNAPSHOTS_KEPT, of(Why::OldSnapshots).map(|r| r.count).sum::<usize>()));
    }
    lines
}

/// A comparison in the usual `-`/`+` form, a line each, coloured by what the line is. Shows up to
/// 400 lines and says so when there are more.
fn diff_block(text: &str) -> Div {
    let p = pal();
    let total = text.lines().count();
    div().flex().flex_col().px(px(9.)).py(px(7.)).rounded(px(6.)).border_1().border_color(c(p.line)).bg(c(p.raised)).font(font(ui::MONO)).text_size(px(11.)).line_height(px(16.))
        .children(text.lines().take(400).map(|line| {
            let color = if line.starts_with("+++") || line.starts_with("---") || line.starts_with("@@") { p.fg3 } else if line.starts_with('+') { p.ok } else if line.starts_with('-') { p.err } else { p.fg2 };
            div().min_h(px(16.)).text_color(c(color)).child(line.chars().take(400).collect::<String>())
        }))
        .when(total > 400, |v| v.child(div().text_color(c(p.fg3)).child(format!("… 모두 {total}줄 가운데 앞의 400줄"))))
}
fn view_title(view: View) -> &'static str {
    match view {
        View::Tasks => "작업",
        View::Board => "작업판",
        View::Chart => "해도",
        View::Review => "변경 검토",
        View::Agents => "에이전트 연결",
        View::Memory => "기억",
        View::Settings => "설정",
    }
}
impl Editor {
    fn task_tabs(
        &self,
        tasks: Vec<(String, String, bool)>,
        selected: Option<String>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = pal();
        div()
            .id("native-task-tabs")
            .h(px(32.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(4.))
            .overflow_x_scroll()
            .children(tasks.into_iter().enumerate().map(|(i, (id, title, running))| {
                let close = id.clone();
                let on = selected.as_ref() == Some(&id);
                div()
                    .id(("native-task", i))
                    .h(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .pl(px(10.))
                    .pr(px(3.))
                    .rounded(px(7.))
                    .text_size(px(12.5))
                    .text_color(c(if on { p.fg } else { p.fg2 }))
                    .when(on, |v| v.bg(c(p.raised)))
                    .hover(move |s| s.bg(c(if on { p.raised } else { p.hover })).text_color(c(p.fg)))
                    .cursor(CursorStyle::PointingHand)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.typing = false;
                                w.selected = Some(id.clone());
                            }
                            cx.notify();
                        }),
                    )
                    .child(if running { ui::wave(16., 11.).into_any_element() } else { ui::dot(p.fg4).into_any_element() })
                    .child(div().max_w(px(150.)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(title))
                    .child(
                        div()
                            .id(("native-task-delete", i))
                            .group("icon-button")
                            .w(px(22.))
                            .h(px(22.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(5.))
                            .hover(move |s| s.bg(c(p.line_strong)))
                            .child(ui::icon("x", 13., p.fg3).group_hover("icon-button", move |s| s.text_color(c(p.fg))))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        if let Err(e) = w.remove_task(&close) {
                                            w.error = e;
                                        }
                                    }
                                    cx.stop_propagation();
                                    cx.notify();
                                }),
                            ),
                    )
            }))
    }
    /// Rail buttons that open a view of the workbench panel; a second press puts the panel away.
    fn rail_group(&self, items: &[(View, &'static str, &'static str, usize)], selected: Option<View>, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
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
    /// Compact trigger placed in the composer footer so agent/model/effort are always one click away.
    fn model_picker_trigger(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = pal();
        let Some(w) = self.workspace.as_ref() else { return div().into_any_element() };
        let kind = w.agent.clone();
        let models: Vec<(String, String)> = if kind == "claude" {
            ["opus", "sonnet", "haiku"].map(|m| (m.to_string(), m[..1].to_uppercase() + &m[1..])).to_vec()
        } else {
            w.agent_models.get(&kind).cloned().unwrap_or_default()
        };
        let model = w.agent_model.get(&kind).cloned().unwrap_or_default();
        let open = w.picking;
        let advice = w.advised().best;
        let other_advised = advice.as_ref().is_some_and(|a| a.pick.agent != kind || a.pick.model != model);
        let summary = if w.compare_picks.len() >= 2 {
            format!("{}개로 비교", w.compare_picks.len())
        } else {
            [
                Some(crate::acp::label(&kind)),
                models.iter().find(|(id, _)| *id == model).map(|(_, name)| name.clone()),
                (!w.role.is_empty()).then(|| format!("역할 {}", w.role)),
                (w.time_limit > 0).then(|| format!("{} 안", ui::seconds_text(w.time_limit))),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ")
        };
        div()
            .id("native-pick-toggle")
            .h(px(26.))
            .max_w_full()
            .min_w(px(0.))
            .flex()
            .items_center()
            .gap(px(5.))
            .pl(px(5.))
            .pr(px(7.))
            .rounded(px(ui::CONTROL_RADIUS))
            .border_1()
            .border_color(c(if open { p.line_strong } else { 0x00000000 }))
            .when(open, |v| v.bg(c(p.raised)))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(c(if open { p.fg } else { p.fg2 }))
            .hover(move |s| s.bg(c(p.hover)).text_color(c(p.fg)))
            .focus(move |s| s.border_color(c(p.line_strong)))
            .active(move |s| s.bg(c(p.sunken)))
            .cursor(CursorStyle::PointingHand)
            .tooltip(ui::tip(if other_advised { "에이전트 · 모델 · 생각 깊이 (Ctrl+/ · 총괄이 다른 에이전트를 추천해요)" } else { "에이전트 · 모델 · 생각 깊이 고르기 (Ctrl+/)" }))
            .child(ui::provider_icon(&kind, 13., if open { p.fg } else { p.fg2 }))
            .child(div().min_w(px(0.)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(summary))
            .when(other_advised, |v| v.child(ui::dot(p.accent)))
            .child(ui::icon(if open { "chevron-down" } else { "chevron-right" }, 12., p.fg3))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if let Some(w) = this.workspace.as_mut() {
                    w.picking = !w.picking;
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .into_any_element()
    }
    /// One-click reasoning effort pill in the composer footer for Codex.
    fn effort_trigger(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = pal();
        let Some(w) = self.workspace.as_ref().filter(|w| w.agent == "codex") else {
            return div().into_any_element();
        };
        let effort = w.agent_effort.get("codex").cloned().unwrap_or_default();
        let (level, label, next) = match effort.as_str() {
            "low" => (1u8, "Low", "medium"),
            "medium" => (2, "Medium", "high"),
            "high" => (3, "High", ""),
            _ => (0, "기본", "low"),
        };
        div()
            .id("native-composer-effort")
            .h(px(26.))
            .px(px(8.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(5.))
            .rounded(px(ui::CONTROL_RADIUS))
            .border_1()
            .border_color(c(0x00000000))
            .when(level > 0, |v| v.bg(c(p.raised)))
            .text_size(px(12.))
            .text_color(c(if level > 0 { p.fg } else { p.fg2 }))
            .hover(move |s| s.bg(c(p.hover)).text_color(c(p.fg)))
            .focus(move |s| s.border_color(c(p.line_strong)))
            .active(move |s| s.bg(c(p.sunken)))
            .cursor(CursorStyle::PointingHand)
            .tooltip(ui::tip("추론 강도 · 누르면 전환 (기본 → Low → Medium → High)"))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(1.5))
                    .h(px(10.))
                    .children([(1u8, 4.0f32), (2, 7.0), (3, 10.0)].into_iter().map(|(bar, h)| {
                        div()
                            .w(px(2.))
                            .h(px(h))
                            .rounded(px(1.))
                            .bg(c(if level >= bar { p.fg } else { p.line_strong }))
                    })),
            )
            .child(label)
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                if let Some(w) = this.workspace.as_mut() {
                    w.choose_effort("codex", next);
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .into_any_element()
    }
    /// Expandable agent/model/effort sheet opened right above the composer.
    fn model_picker_sheet(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = pal();
        let Some(w) = self.workspace.as_ref().filter(|w| w.picking) else { return div().into_any_element() };
        let kind = w.agent.clone();
        let acp = crate::acp::program(&kind).is_some();
        let models: Vec<(String, String)> = if kind == "claude" {
            ["opus", "sonnet", "haiku"].map(|m| (m.to_string(), m[..1].to_uppercase() + &m[1..])).to_vec()
        } else {
            w.agent_models.get(&kind).cloned().unwrap_or_default()
        };
        let model = w.agent_model.get(&kind).cloned().unwrap_or_default();
        let effort = w.agent_effort.get(&kind).cloned().unwrap_or_default();
        let (reading, installed) = (w.models_reading, w.installed.clone());
        let (copy_ok, compare_picks) = (w.copy_ok, w.compare_picks.clone());
        // Each agent's models as they are called on screen, for naming the director's pick whichever agent it is.
        let model_names: Vec<(String, String, String)> = w.installed.iter().flat_map(|(id, _)| -> Vec<(String, String, String)> {
            if id == "claude" { ["opus", "sonnet", "haiku"].map(|m| (id.clone(), m.to_string(), m[..1].to_uppercase() + &m[1..])).to_vec() } else { w.agent_models.get(id).into_iter().flatten().map(|(m, name)| (id.clone(), m.clone(), name.clone())).collect() }
        }).collect();
        let models_name = |agent: &str, model: &str| -> String { model_names.iter().find(|(a, id, _)| a == agent && id == model).map(|(_, _, name)| name.clone()).unwrap_or_else(|| model.to_string()) };
        let advised = w.advised();
        let advice = advised.best.clone();
        let stats = w.record_stats();
        let (time_limit, role, roles, role_stats, more) = (w.time_limit, w.role.clone(), w.role_names(), w.role_stats(&kind), w.picker_more);
        let (limit, own_limit) = (w.limit_status(&kind), w.limit_settings.get(&kind).cloned());
        let advice_limit = advice.as_ref().and_then(|a| w.limit_status(&a.pick.agent));
        // How much of each agent's limit is used, for the slim bar under its tab.
        let use_of: std::collections::HashMap<String, f64> = installed.iter().filter_map(|(id, _)| w.limit_status(id).map(|s| (id.clone(), s.ratio()))).collect();
        let advised_agent_name = |agent: &str, model: &str| -> String { if model.is_empty() { crate::acp::label(agent) } else { format!("{} · {}", crate::acp::label(agent), models_name(agent, model)) } };
        let reported = w.limit_windows(&kind);
        let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
        let current_model = w.agent_model.get(&kind).cloned().unwrap_or_default();
        let together: Vec<(String, String, bool)> = installed.iter().filter(|(_, ready)| *ready).map(|(id, _)| (id.clone(), crate::acp::label(id), compare_picks.contains(id))).collect();
        // What this folder's record says the model costs: the mean tokens and time, and how often it was taken as it came.
        let detail = |model: &str| -> String {
            match stats.iter().find(|s| s.agent == kind && s.model == model) {
                Some(s) => [
                    (s.avg_tokens > 0).then(|| format!("{} 토큰", ui::tokens_text(s.avg_tokens))),
                    (s.avg_seconds > 0).then(|| ui::seconds_text(s.avg_seconds)),
                    Some(format!("{}/{}", s.good, s.seen)),
                ].into_iter().flatten().collect::<Vec<_>>().join(" · "),
                None => String::new(),
            }
        };
        let row = |id: &'static str, i: usize, name: String, detail: String, on: bool| {
            ui::picker_row_with((id, i), name, detail, on)
        };
        let (kind_for_none, kind_for_read) = (kind.clone(), kind.clone());
        let active_label = crate::acp::label(&kind);
        div().id("native-pick-sheet").mx(px(10.)).mb(px(6.)).flex_none().max_h(px(360.)).overflow_y_scroll().flex().flex_col().gap(px(8.)).p(px(8.)).rounded(px(ui::RADIUS)).border_1().border_color(c(p.line_strong)).bg(c(p.raised)).shadow_md()
            .child(div().flex().flex_col().gap(px(6.)).p(px(10.)).rounded(px(10.)).bg(c(p.panel)).border_1().border_color(c(p.line))
                .child(div().flex().items_center().gap(px(6.))
                    .child(ui::icon("sparkles", 13., p.fg2))
                    .child(div().flex_1().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(c(p.fg2)).child("총괄 추천"))
                    .child(div().text_size(px(11.)).text_color(c(p.fg4)).child("이 폴더의 기록")))
                .child(match advice.clone() {
                    None => ui::muted("기록이 아직 적어서 추천하지 않아요. 일이 쌓이면 이 폴더에서 누가 한 번에 끝냈는지, 토큰이 얼마나 들었는지로 골라 드려요.").text_size(px(11.5)).into_any_element(),
                            Some(a) => {
                                let (take_agent, take_model, who) = (a.pick.agent.clone(), a.pick.model.clone(), a.pick.agent.clone());
                                let take_role = a.role.as_ref().map(|r| r.name.clone());
                                let same = a.pick.agent == kind && a.pick.model == current_model && a.role.as_ref().is_none_or(|r| r.name == role);
                                div().flex().flex_col().gap(px(6.))
                                    .child(div().flex().items_center().gap(px(8.))
                                        .child(ui::provider_tile(&who, 24.))
                                        .child(div().flex_1().min_w(px(0.)).flex().flex_col()
                                            .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(advised_agent_name(&a.pick.agent, &a.pick.model))))
                                        .child(if same {
                                            div().flex().items_center().gap(px(4.)).text_size(px(11.5)).font_weight(FontWeight::MEDIUM).text_color(c(p.fg2))
                                                .child(ui::icon("check", 12., p.ok))
                                                .child("적용됨")
                                                .into_any_element()
                                        } else {
                                            ui::secondary("native-director-take", "이 조합으로").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                                if let Some(w) = this.workspace.as_mut() {
                                                    w.choose_agent(&take_agent);
                                                    w.choose_model(&take_agent, &take_model);
                                                    if let Some(name) = &take_role {
                                                        w.choose_role(name);
                                                    }
                                                }
                                                cx.notify();
                                            })).into_any_element()
                                        }))
                                    .when(!a.why.is_empty(), |v| {
                                        // One reason is enough to read; the rest is a press away.
                                        let first = a.why.split(" · ").next().unwrap_or("").to_string();
                                        let more_parts = a.why.contains(" · ");
                                        v.child(div().flex().items_start().gap(px(6.))
                                            .child(div().flex_1().min_w(px(0.)).text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(if more == 5 { a.why.clone() } else { first }))
                                            .when(more_parts, |v| v.child(div().id("native-why-toggle").flex_none().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg2)).cursor(CursorStyle::PointingHand)
                                                .hover(move |s| s.text_color(c(p.fg)))
                                                .child(if more == 5 { "접기" } else { "이유 보기" })
                                                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                                    if let Some(w) = this.workspace.as_mut() {
                                                        w.picker_more = if w.picker_more == 5 { 0 } else { 5 };
                                                    }
                                                    cx.notify();
                                                })))))
                                    })
                                    .when_some(advice_limit.clone().filter(|s| s.ratio() >= 0.8), |v, s| v.child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.warn)).child(format!("{}는 한도의 {}%를 이미 썼어요. 추천이어도 여유를 보고 고르세요.", crate::acp::label(&a.pick.agent), (s.ratio() * 100.0).round() as u64))))
                                    .child(div().text_size(px(11.)).text_color(c(p.fg4)).child("추천만 해요. 정하는 것은 사용자예요."))
                                    .into_any_element()
                            }
                        })
                        .when(!advised.too_slow.is_empty(), |v| {
                            let names: Vec<String> = advised.too_slow.iter().map(|(pk, secs)| format!("{} (평균 {})", advised_agent_name(&pk.agent, &pk.model), ui::seconds_text(*secs))).collect();
                            v.child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.warn)).child(format!("시간이 모자라서 뺀 것: {}", names.join(", "))))
                        })
                        .when(!advised.left_out.is_empty(), |v| {
                            let mut agents: Vec<String> = advised.left_out.iter().map(|pk| crate::acp::label(&pk.agent)).collect();
                            agents.dedup();
                            v.child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.warn)).child(format!("한도가 거의 다 차서 뺀 것: {}", agents.join(", "))))
                        }))
                    // Uniform icon-only segmented provider bar (Apple/Zed style): no layout jump or squeezed text on select.
                    .child(div().flex().gap(px(3.)).p(px(3.)).rounded(px(10.)).bg(c(p.window)).border_1().border_color(c(p.line)).children(installed.into_iter().enumerate().map(|(i, (id, ready))| {
                        let on = id == kind;
                        let pick = id.clone();
                        let used = use_of.get(&id).copied();
                        let label = crate::acp::label(&id);
                        div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(3.))
                            .child(div().id(("native-pick-agent", i)).h(px(28.)).w_full().flex().items_center().justify_center().rounded(px(7.))
                            .border_1().border_color(c(if on { p.line_strong } else { 0x00000000 })).when(on, |v| v.bg(c(p.raised)).shadow_sm())
                            .opacity(if ready { 1. } else { 0.4 })
                            .when(ready && !on, |v| v.hover(move |s| s.bg(c(p.hover))).active(move |s| s.bg(c(p.sunken))))
                            .cursor(if ready { CursorStyle::PointingHand } else { CursorStyle::OperationNotAllowed })
                            .tooltip(ui::tip_owned(if ready { label } else { format!("{label} · 설치하거나 로그인해야 쓸 수 있어요") }))
                            .child(ui::provider_icon(&id, 15., if on { p.fg } else { p.fg3 }))
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut().filter(|_| ready) {
                                    w.choose_agent(&pick);
                                }
                                cx.notify();
                            })))
                            // A slim bar of how much of the agent's limit is used, when something says: none when nothing does.
                            .when(used.is_some(), |col| col.child(div().h(px(2.5)).mx(px(6.)).rounded(px(2.)).bg(c(p.line)).when_some(used, |v, ratio| v.child(div().h_full().w(relative(ratio.clamp(0.0, 1.0) as f32)).rounded(px(2.)).bg(c(if ratio >= 0.8 { p.warn } else { p.fg3 }))))))
                    })))
                    .child(div().flex().items_center().gap(px(6.)).px(px(2.)).pt(px(2.))
                        .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(c(p.fg)).child(active_label))
                        .child(div().flex_1().text_size(px(11.5)).text_color(c(p.fg3)).child("· 모델"))
                        .when(acp, |v| v.child(div().id("native-models-reread").px(px(7.)).py(px(2.)).rounded(px(6.)).text_size(px(11.)).text_color(c(p.fg2))
                            .hover(move |s| s.bg(c(p.hover)).text_color(c(p.fg)))
                            .active(move |s| s.bg(c(p.sunken)))
                            .cursor(CursorStyle::PointingHand)
                            .tooltip(ui::tip("목록은 에이전트가 알려 준 대로예요"))
                            .child(if reading { "읽는 중…" } else if models.is_empty() { "목록 읽기" } else { "다시 읽기" })
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut().filter(|w| !w.models_reading) {
                                    if let Err(e) = w.read_agent_models(&kind_for_read) {
                                        w.error = e;
                                    }
                                }
                                cx.notify();
                            })))))
                    .when(kind == "codex", |v| v.child(ui::muted("모델은 Codex CLI 설정을 따라요. 프로필에서는 model=로 정할 수 있어요.").text_size(px(12.))))
                    .when(kind != "codex" && !(acp && models.is_empty()), |v| v.child(
                        row("native-model-none", 0, "에이전트가 고름".into(), detail(""), model.is_empty()).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.choose_model(&kind_for_none, "");
                            }
                            cx.notify();
                        }))))
                    .children(models.iter().enumerate().map(|(i, (id, name))| {
                        let (kind, id, on) = (kind.clone(), id.clone(), *id == model);
                        row("native-model-pick", i + 1, name.clone(), detail(&id), on).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.choose_model(&kind, &id);
                            }
                            cx.notify();
                        }))
                    }))
                    .when(acp && models.is_empty(), |v| v.child(ui::muted(if reading { "에이전트에게 모델 목록을 묻는 중…" } else { "아직 목록을 읽지 않았어요." }).text_size(px(12.))))
                    .when(kind == "codex", |v| v.child(ui::section("생각 깊이 (effort)"))
                        .child(ui::segmented().w_full().children([("", "CLI 기본"), ("low", "Low"), ("medium", "Medium"), ("high", "High")].into_iter().enumerate().map(|(i, (value, label))| {
                            ui::segment(("native-effort", i), label, effort == value).flex_1().justify_center().on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.choose_effort("codex", value);
                                }
                                cx.notify();
                            }))
                        })))
                        .child(ui::muted("새 작업부터 적용돼요. 프로필에 effort가 있으면 그쪽이 먼저예요.").text_size(px(11.5))))
                    .child(div().flex().flex_wrap().gap(px(6.))
                        .children([
                            (1u8, "함께 돌리기", if compare_picks.len() >= 2 { format!("{}개", compare_picks.len()) } else { "끔".to_string() }, copy_ok && together.len() >= 2, false),
                            (2, "한도", limit.as_ref().map(|s| format!("{}%", (s.ratio() * 100.0).round() as u64)).unwrap_or_else(|| "모름".to_string()), true, limit.as_ref().is_some_and(|s| s.ratio() >= 0.8)),
                            (3, "역할", if role.is_empty() { "없음".to_string() } else { role.clone() }, !roles.is_empty(), false),
                            (4, "제한 시간", if time_limit > 0 { ui::seconds_text(time_limit) } else { "없음".to_string() }, true, false),
                        ].into_iter().filter(|chip| chip.3).map(|(which, label, value, _, hot)| {
                            let on = more == which;
                            div().id(("native-pick-more", which as usize)).h(px(26.)).flex_none().flex().items_center().gap(px(5.)).px(px(10.)).rounded(px(ui::CAPSULE))
                                .border_1().border_color(c(if on { p.line_strong } else { p.line })).when(on, |v| v.bg(c(p.panel)).shadow_sm())
                                .text_size(px(12.)).font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::NORMAL }).text_color(c(if on { p.fg } else { p.fg2 }))
                                .hover(move |s| s.border_color(c(p.line_strong)).text_color(c(p.fg)))
                                .active(move |s| s.bg(c(p.sunken)))
                                .cursor(CursorStyle::PointingHand)
                                .child(label)
                                .child(div().text_color(c(if hot { p.warn } else { p.fg3 })).child(value))
                                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        w.picker_more = if w.picker_more == which { 0 } else { which };
                                    }
                                    cx.notify();
                                }))
                        })))
                    .when(more == 1 && copy_ok && together.len() >= 2, |v| v
                        .child(ui::section("함께 돌리기"))
                        .child(ui::muted("같은 요청을 에이전트마다 따로 복사본에서 시켜서 비교해요. 둘에서 셋까지 골라요. 수정 허용이어야 해요.").text_size(px(11.5)))
                        .child(ui::segmented().flex_wrap().max_w_full().children(together.iter().enumerate().map(|(i, (id, name, on))| {
                            let kind = id.clone();
                            ui::segment(("native-compare-pick", i), name.clone(), *on).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.toggle_compare(&kind); } cx.notify(); }))
                        }))))
                    .when(more == 2, |v| v
                    .child(ui::section("한도"))
                    .child(if !reported.is_empty() {
                        // The agent's own account: a share of each window and when it starts over.
                        div().flex().flex_col().gap(px(8.))
                            .children(reported.iter().map(|win| {
                                let near = win.used >= 0.8;
                                let name = if win.hours >= 168 { "7일".to_string() } else { format!("{}시간", win.hours) };
                                div().flex().flex_col().gap(px(4.))
                                    .child(div().flex().items_center().gap(px(8.))
                                        .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).child(format!("{name} 창 {}% 사용", (win.used * 100.0).round() as u64)))
                                        .when_some(win.resets_at, |v, at| v.child(div().text_size(px(11.5)).text_color(c(p.fg3)).child(format!("{} 뒤 새로 시작", ui::until_text(at.saturating_sub(now_ms)))))))
                                    .child(div().h(px(4.)).w_full().rounded(px(2.)).bg(c(p.line)).child(div().h_full().w(relative(win.used.clamp(0.0, 1.0) as f32)).rounded(px(2.)).bg(c(if near { p.warn } else { p.fg2 }))))
                                    .when(near, |v| v.child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.warn)).child("한도에 가까워요. 더 작은 모델이나 다른 에이전트를 써 보세요.")))
                            }))
                            .child(div().flex().items_center().gap(px(6.)).child(ui::pill("CLI가 알려 줌", p.fg3)).child(div().text_size(px(11.)).text_color(c(p.fg4)).child("이 계정 전체의 사용률이에요.")))
                            .into_any_element()
                    } else { match limit.clone() {
                        None => ui::muted("이 에이전트는 아직 한도를 알려 주지 않았어요. 알려 주는 도구는 일을 한 번 시키면 여기에 나와요. 그 전에는 아래에서 정하거나, 한도에 닿은 기록으로 추정해요.").text_size(px(11.5)).into_any_element(),
                        Some(s) => {
                            let ratio = s.ratio();
                            let near = ratio >= 0.8;
                            div().flex().flex_col().gap(px(5.))
                                .child(div().flex().items_center().gap(px(8.))
                                    .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).child(format!("최근 {} 쓴 {} / {} 토큰 ({}%)", if s.hours >= 168 { "7일".to_string() } else { format!("{}시간", s.hours) }, ui::tokens_text(s.spent), ui::tokens_text(s.tokens), (ratio * 100.0).round() as u64)))
                                    .child(ui::pill(if s.source == pado_core::limits::Source::User { "직접 정함" } else { "기록에서 추정" }, p.fg3)))
                                .child(div().h(px(4.)).w_full().rounded(px(2.)).bg(c(p.line)).child(div().h_full().w(relative(ratio.clamp(0.0, 1.0) as f32)).rounded(px(2.)).bg(c(if near { p.warn } else { p.fg2 }))))
                                .when(near, |v| v.child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.warn)).child("한도에 가까워요. 더 작은 모델이나 다른 에이전트를 써 보세요.")))
                                .child(div().text_size(px(11.)).line_height(px(16.)).text_color(c(p.fg4)).child("Pado에서 쓴 양만 세서, 다른 곳에서 쓴 만큼은 빠져 있어요."))
                                .into_any_element()
                        }
                    } })
                    .when(reported.is_empty(), |v| v.child(div().flex().flex_col().gap(px(6.))
                        .child(ui::segmented().w_full().children([("없음", 0u64), ("10만", 100_000), ("50만", 500_000), ("100만", 1_000_000), ("500만", 5_000_000)].into_iter().enumerate().map(|(i, (label, tokens))| {
                            let (agent, hours) = (kind.clone(), own_limit.as_ref().map(|s| s.hours).unwrap_or(pado_core::limits::DEFAULT_HOURS));
                            let on = own_limit.as_ref().map_or(0, |s| s.tokens) == tokens;
                            ui::segment(("native-limit-tokens", i), label, on).flex_1().justify_center().on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.choose_limit(&agent, tokens, hours);
                                }
                                cx.notify();
                            }))
                        })))
                        .when(own_limit.is_some(), |v| v.child(ui::segmented().w_full().children([("5시간", 5u64), ("24시간", 24), ("7일", 168)].into_iter().enumerate().map(|(i, (label, hours))| {
                            let (agent, tokens) = (kind.clone(), own_limit.as_ref().map(|s| s.tokens).unwrap_or(0));
                            let on = own_limit.as_ref().map_or(0, |s| s.hours) == hours;
                            ui::segment(("native-limit-hours", i), label, on).flex_1().justify_center().on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.choose_limit(&agent, tokens, hours);
                                }
                                cx.notify();
                            }))
                        })))))))
                    .when(more == 3 && !roles.is_empty(), |v| v
                        .child(ui::section("역할"))
                        .child(ui::muted("새 작업에 붙일 역할이에요. 프로필에 역할이 있으면 프로필이 먼저예요.").text_size(px(11.5)))
                        .child(ui::picker_row_with(("native-role-pick", 0usize), "없음", "", role.is_empty()).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.choose_role(""); } cx.notify(); })))
                        .children(roles.iter().enumerate().map(|(i, name)| {
                            let (pick, detail) = (name.clone(), role_stats.iter().find(|(r, ..)| r == name).map(|(_, seen, good)| format!("{good}/{seen}")).unwrap_or_else(|| "기록 없음".to_string()));
                            ui::picker_row_with(("native-role-pick", i + 1), name.clone(), detail, *name == role).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.choose_role(&pick); } cx.notify(); }))
                        })))
                    .when(more == 4, |v| v
                    .child(ui::section("제한 시간"))
                    .child(ui::muted("이 시간보다 평균이 오래 걸린 모델은 추천에서 빼요. 일을 실제로 멈추지는 않아요.").text_size(px(11.5)))
                    .child(ui::segmented().w_full().children([("없음", 0u64), ("5분", 300), ("15분", 900), ("30분", 1800), ("1시간", 3600)].into_iter().enumerate().map(|(i, (label, seconds))| {
                        ui::segment(("native-time-limit", i), label, time_limit == seconds).flex_1().justify_center().on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.choose_time_limit(seconds);
                            }
                            cx.notify();
                        }))
                    }))))
                    .child(div().pt(px(6.)).mt(px(2.)).border_t_1().border_color(c(p.line)).flex().flex_wrap().items_center().gap(px(10.)).text_size(px(11.)).text_color(c(p.fg4))
                        .child(div().flex().items_center().gap(px(4.)).child(ui::kbd("←→")).child("제공업체"))
                        .child(div().flex().items_center().gap(px(4.)).child(ui::kbd("↑↓")).child("모델"))
                        .child(div().flex().items_center().gap(px(4.)).child(ui::kbd("Enter")).child("확정"))
                        .child(div().flex().items_center().gap(px(4.)).child(ui::kbd("Esc")).child("닫기")))
                    .into_any_element()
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
    pub fn workspace_input(&self) -> Option<&ai::Prompt> {
        if let Some(finder) = self.finder.as_ref() {
            return Some(if finder.replacing { &finder.replace } else { &finder.prompt });
        }
        self.workspace
            .as_ref()
            .filter(|w| w.typing)
            .and_then(|w| w.input.as_ref())
            .or(self.ai_prompt.as_ref())
    }
    pub fn workspace_input_mut(&mut self) -> Option<&mut ai::Prompt> {
        if let Some(finder) = self.finder.as_mut() {
            return Some(finder.field());
        }
        self.workspace
            .as_mut()
            .filter(|w| w.typing)
            .and_then(|w| w.input.as_mut())
            .or(self.ai_prompt.as_mut())
    }
    /// A test command typed in the settings: nothing is kept until the user says yes in the
    /// system's own dialog, with the command and the folder in front of them. It is a program
    /// Pado will run after an agent's work, so no click inside the window can stand in for that.
    pub fn settings_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.workspace.as_ref().is_some_and(|w| w.view == View::Agents) {
            return self.mcp_submit(window, cx);
        }
        let Some(w) = self.workspace.as_mut() else { return false };
        if w.view != View::Settings || !w.typing {
            return false;
        }
        let Some(input) = w.input.as_ref() else { return false };
        if input.marked.is_some() {
            return true;
        }
        // A provider setting. One on this computer is kept at once; an address elsewhere gets the
        // code around the cursor, so it is kept only after the system's own dialog.
        if let Some(field) = w.ai_field {
            let text = input.text.trim().to_string();
            let elsewhere = match (field, text.is_empty()) {
                ("fim" | "edit", false) => match ai::checked_url(&text) {
                    Ok((_, here)) => !here,
                    Err(error) => {
                        w.error = error;
                        cx.notify();
                        return true;
                    }
                },
                _ => false,
            };
            let keep = move |w: &mut crate::workspace::Workspace| match w.set_ai(field, &text) {
                Ok(()) => {
                    w.input = None;
                    w.typing = false;
                    w.ai_field = None;
                    w.error.clear();
                }
                Err(error) => w.error = error,
            };
            if !elsewhere {
                keep(w);
                cx.notify();
                return true;
            }
            let what = if field == "fim" { "치다가 멈출 때마다 커서 앞뒤의 코드가" } else { "지시 편집을 할 때 고른 코드와 그 앞뒤의 코드, 적은 지시가" };
            let detail = format!("{}\n\n{what} 이 주소로 가요. 이 컴퓨터 밖의 주소예요. 직접 고른 제공자가 아니라면 취소하세요.", input.text.trim());
            let answer = window.prompt(PromptLevel::Warning, "이 주소를 AI 제공자로 쓸까요?", Some(&detail), &["쓰기", "취소"], cx);
            cx.spawn(async move |this, cx| {
                if answer.await == Ok(0) {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            keep(w);
                        }
                        cx.notify();
                    });
                }
            })
            .detach();
            return true;
        }
        let command = match pado_core::testrun::checked(&input.text) {
            Ok(command) => command,
            Err(error) => {
                w.error = error;
                cx.notify();
                return true;
            }
        };
        let Some(root) = w.root.clone() else {
            w.error = "폴더를 먼저 열어 주세요".into();
            cx.notify();
            return true;
        };
        let detail = format!("{command}\n\n폴더: {}\n\n테스트 통과가 조건인 일을 에이전트가 마치면 Pado가 이 명령을 실행해요. 직접 고른 명령이 아니라면 취소하세요.", root.display());
        let answer = window.prompt(PromptLevel::Warning, "이 프로젝트의 테스트를 이 명령으로 실행할까요?", Some(&detail), &["실행하기", "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        match w.set_test_command(Some(&command)) {
                            Ok(()) => {
                                w.input = None;
                                w.typing = false;
                                w.error.clear();
                            }
                            Err(error) => w.error = error,
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        true
    }
    /// Removes what the last measurement said may go, once the user has agreed to exactly that
    /// list in the system's own dialog. A browser profile holds the logins the user gave that
    /// task, and none of this comes back.
    pub fn clean_storage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plan) = self.workspace.as_ref().and_then(|w| w.storage.as_ref()).map(|(_, plan)| plan.clone()).filter(|plan| !plan.is_empty()) else { return };
        let detail = format!("{}\n\n지운 것은 되돌릴 수 없어요. 통째로 지우는 브라우저 프로필에는 그 작업에 넘겨준 로그인이 들어 있어요. 내 프로필(personal)은 건드리지 않아요.", removal_lines(&plan).iter().map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n"));
        let answer = window.prompt(PromptLevel::Warning, "Pado가 쌓아 둔 것 가운데 이것들을 지울까요?", Some(&detail), &["지우기", "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.clean_storage();
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    /// Whether the next ready item goes out by itself when one closes. Turning it off just
    /// happens. Turning it on has Pado do more unasked, so the user is asked in the system's own
    /// dialog first.
    pub fn choose_auto_next(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.workspace.as_mut() else { return };
        if w.flow.auto_next == on {
            return;
        }
        if !on {
            if let Err(e) = w.set_auto_next(false, false) {
                w.error = e;
            }
            return cx.notify();
        }
        let folder = w.root.as_ref().map(|r| r.display().to_string()).unwrap_or_default();
        let detail = format!("- 일이 끝나면 묻지 않고 다음 일을 에이전트에게 넘겨요\n\n폴더: {folder}");
        let answer = window.prompt(PromptLevel::Warning, "이 폴더의 작업판 흐름을 이렇게 바꿀까요?", Some(&detail), &["바꾸기", "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        if let Err(e) = w.set_auto_next(true, true) {
                            w.error = e;
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    /// Who reads a finished item's diff. Asking for a reader, or another one, checks more and just
    /// happens. Asking for none checks less, so the user is asked in the system's own dialog first.
    pub fn choose_reviewer(&mut self, reviewer: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.workspace.as_mut() else { return };
        if w.flow.cross_review == reviewer {
            return;
        }
        if !reviewer.is_empty() {
            if let Err(e) = w.set_cross_review(reviewer, false) {
                w.error = e;
            }
            return cx.notify();
        }
        let folder = w.root.as_ref().map(|r| r.display().to_string()).unwrap_or_default();
        let detail = format!("- 다른 회사 에이전트의 교차 검토를 하지 않아요\n\n폴더: {folder}");
        let answer = window.prompt(PromptLevel::Warning, "이 폴더의 작업판 흐름을 이렇게 바꿀까요?", Some(&detail), &["바꾸기", "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        if let Err(e) = w.set_cross_review("", true) {
                            w.error = e;
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    /// An MCP server typed in the agents panel: nothing is kept until the user says yes in the
    /// system's own dialog, with the exact command in front of them. It is a program every agent
    /// run will start, so no click inside the window can stand in for that.
    pub fn mcp_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(w) = self.workspace.as_mut() else { return false };
        if w.view != View::Agents || !w.typing {
            return false;
        }
        let Some(input) = w.input.as_ref() else { return false };
        if input.marked.is_some() {
            return true;
        }
        // An ACP agent of the user's own: guided 2-step input (name -> command), or "label = command" paste.
        if w.adding_agent {
            let typed = input.text.trim().to_string();
            if w.draft_parts.is_empty() && !typed.contains('=') {
                if typed.is_empty() {
                    w.error = "에이전트 이름을 먼저 적어 주세요".into();
                } else {
                    w.draft_parts.push(typed);
                    w.input = Some(ai::Prompt::default());
                    w.error.clear();
                }
                cx.notify();
                return true;
            }
            let full = if w.draft_parts.len() == 1 && !typed.contains('=') {
                format!("{} = {}", w.draft_parts[0], typed)
            } else {
                typed
            };
            let checked = full.split_once('=').map(|(label, command)| pado_core::registry::NewAgent { label: label.trim().to_string(), command: command.trim().to_string() }).ok_or_else(|| "이름 = 명령 꼴로 적어 주세요 (예: OpenCode = opencode acp)".to_string()).and_then(|new| pado_core::registry::check_new(vec![new.clone()], vec![]).map(|(_, _, lines)| (new, lines)));
            let (new, lines) = match checked {
                Ok(found) => found,
                Err(error) => {
                    w.error = error;
                    cx.notify();
                    return true;
                }
            };
            let detail = format!("{}\n\n등록하면 이 에이전트에게 작업을 넘길 때마다 이 명령이 실행돼요. ACP로 말하는 프로그램이어야 해요. 직접 고른 명령이 아니라면 취소하세요.", lines.join("\n"));
            let answer = window.prompt(PromptLevel::Warning, "이 에이전트를 Pado에 등록할까요?", Some(&detail), &["등록하기", "취소"], cx);
            cx.spawn(async move |this, cx| {
                if answer.await == Ok(0) {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            match w.add_agent(new) {
                                Ok(()) => {
                                    w.input = None;
                                    w.typing = false;
                                    w.adding_agent = false;
                                    w.draft_parts.clear();
                                    w.error.clear();
                                }
                                Err(error) => w.error = error,
                            }
                        }
                        cx.notify();
                    });
                }
            })
            .detach();
            return true;
        }
        // Words to look for MCP servers with. The box stays, to look again.
        if w.searching_mcp {
            // With the skill search on too, one set of words is looked for in both.
            let words = input.text.clone();
            if w.searching_skill {
                w.search_skills(&words, true);
            }
            match w.search_mcp(&words) {
                Ok(()) => w.error.clear(),
                Err(error) => w.error = error,
            }
            cx.notify();
            return true;
        }
        // Words to look for skills with. The box stays, to look again.
        // A flow's input: it runs in the browser of the task on screen. The first run needs the
        // runner's playwright-core from npm, which is asked about in the system's own dialog.
        if let Some(name) = w.flow_input.clone() {
            let text = input.text.clone();
            if !w.flow_needs_download() {
                match w.run_flow(&name, &text, false) {
                    Ok(()) => {
                        w.input = None;
                        w.typing = false;
                        w.flow_input = None;
                        w.error.clear();
                    }
                    Err(error) => w.error = error,
                }
                cx.notify();
                return true;
            }
            let detail = format!("흐름을 돌리는 실행기가 아직 없어요. {}을(를) npm에서 내려받아 Pado의 데이터 폴더(servers\\flow-runner)에 둬요. 한 번만 받아요. Node.js 23 이상과 npm이 필요해요.", pado_core::flows::PLAYWRIGHT_CORE);
            let answer = window.prompt(PromptLevel::Info, "흐름 실행기를 내려받을까요?", Some(&detail), &["내려받고 실행", "취소"], cx);
            cx.spawn(async move |this, cx| {
                if answer.await == Ok(0) {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            match w.run_flow(&name, &text, true) {
                                Ok(()) => {
                                    w.input = None;
                                    w.typing = false;
                                    w.flow_input = None;
                                    w.error.clear();
                                }
                                Err(error) => w.error = error,
                            }
                        }
                        cx.notify();
                    });
                }
            })
            .detach();
            cx.notify();
            return true;
        }
        // One more marketplace: read first, kept once it lists something.
        if w.adding_market {
            match w.add_market(&input.text.clone()) {
                Ok(()) => {
                    w.input = None;
                    w.typing = false;
                    w.adding_market = false;
                    w.flow_input = None;
                    w.error.clear();
                }
                Err(error) => w.error = error,
            }
            cx.notify();
            return true;
        }
        if w.searching_skill {
            w.search_skills(&input.text.clone(), true);
            w.error.clear();
            cx.notify();
            return true;
        }
        // A new session profile: guided 3-step input (name -> agent -> optional options/env),
        // or direct "name = agent || ..." paste.
        if w.naming_profile {
            let typed = input.text.trim().to_string();
            if w.draft_parts.len() < 2 && !typed.contains('=') {
                if typed.is_empty() {
                    w.error = if w.draft_parts.is_empty() {
                        "프로필 이름을 먼저 적어 주세요".into()
                    } else {
                        "에이전트를 위에서 고르거나 적어 주세요 (예: codex, claude)".into()
                    };
                } else {
                    w.draft_parts.push(typed);
                    w.input = Some(ai::Prompt::default());
                    w.error.clear();
                }
                cx.notify();
                return true;
            }
            let full = if w.draft_parts.len() >= 2 && !typed.contains('=') {
                if typed.is_empty() {
                    format!("{} = {}", w.draft_parts[0], w.draft_parts[1])
                } else {
                    format!("{} = {} || {}", w.draft_parts[0], w.draft_parts[1], typed)
                }
            } else {
                typed
            };
            let profile = match crate::workspace::parse_profile(&full) {
                Ok(profile) => profile,
                Err(error) => {
                    w.error = error;
                    cx.notify();
                    return true;
                }
            };
            if profile.env.is_empty() {
                match w.add_profile(profile, false) {
                    Ok(()) => {
                        w.input = None;
                        w.typing = false;
                        w.naming_profile = false;
                        w.searching_skill = false;
                        w.searching_mcp = false;
                        w.adding_market = false;
                        w.flow_input = None;
                        w.draft_parts.clear();
                        w.error.clear();
                    }
                    Err(error) => w.error = error,
                }
                cx.notify();
                return true;
            }
            let lines: Vec<String> = profile.env.iter().map(|v| if v.secret { format!("{} = (비밀값, 자격 증명 관리자에 저장)", v.name) } else { format!("{} = {}", v.name, v.value.chars().take(200).collect::<String>()) }).collect();
            let detail = format!("세션 프로필 '{}'의 에이전트({})에게 다음 환경 변수를 줘요. 에이전트와 에이전트가 실행하는 모든 프로그램이 이 값을 받아요.\n\n{}\n\n직접 정한 값이 아니라면 취소하세요.", profile.name, profile.agent, lines.join("\n"));
            let answer = window.prompt(PromptLevel::Warning, "이 환경 변수로 프로필을 저장할까요?", Some(&detail), &["저장", "취소"], cx);
            cx.spawn(async move |this, cx| {
                if answer.await == Ok(0) {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            match w.add_profile(profile, true) {
                                Ok(()) => {
                                    w.input = None;
                                    w.typing = false;
                                    w.naming_profile = false;
                                    w.searching_skill = false;
                                    w.searching_mcp = false;
                                    w.adding_market = false;
                                    w.flow_input = None;
                                    w.draft_parts.clear();
                                    w.error.clear();
                                }
                                Err(error) => w.error = error,
                            }
                        }
                        cx.notify();
                    });
                }
            })
            .detach();
            cx.notify();
            return true;
        }
        // A pack's name: guided 2-step input (name -> optional summary), or "name || summary" paste.
        if w.packing {
            let typed = input.text.trim().to_string();
            if w.draft_parts.is_empty() && !typed.contains("||") {
                if typed.is_empty() {
                    w.error = "팩 이름을 먼저 적어 주세요 (영문)".into();
                } else {
                    w.draft_parts.push(typed);
                    w.input = Some(ai::Prompt::default());
                    w.error.clear();
                }
                cx.notify();
                return true;
            }
            let full = if w.draft_parts.len() == 1 && !typed.contains("||") {
                if typed.is_empty() { w.draft_parts[0].clone() } else { format!("{} || {}", w.draft_parts[0], typed) }
            } else {
                typed
            };
            match w.pack_skills(&full) {
                Ok(path) => {
                    w.input = None;
                    w.typing = false;
                    w.draft_parts.clear();
                    w.error.clear();
                    self.load(path, cx);
                    window.focus(&self.focus);
                }
                Err(error) => w.error = error,
            }
            cx.notify();
            return true;
        }
        // A GitHub address: its skill is fetched into memory and checked; nothing is written yet.
        if w.fetching_skill {
            match w.find_skill(&input.text.clone()) {
                Ok(()) => {
                    w.input = None;
                    w.typing = false;
                    w.fetching_skill = false;
                    w.error.clear();
                }
                Err(error) => w.error = error,
            }
            cx.notify();
            return true;
        }
        // A new skill/flow/role's name: guided 2-step when recording a flow, otherwise single step.
        if w.naming_skill {
            let typed = input.text.trim().to_string();
            let full = if w.naming_flow && w.recording_flow {
                if w.draft_parts.is_empty() && !typed.contains("||") {
                    if typed.is_empty() {
                        w.error = "흐름 이름을 먼저 적어 주세요 (영문)".into();
                    } else {
                        w.draft_parts.push(typed);
                        w.input = Some(ai::Prompt::default());
                        w.error.clear();
                    }
                    cx.notify();
                    return true;
                }
                if w.draft_parts.len() == 1 && !typed.contains("||") {
                    if typed.is_empty() { w.draft_parts[0].clone() } else { format!("{} || {}", w.draft_parts[0], typed) }
                } else {
                    typed
                }
            } else {
                typed
            };
            match w.new_skill(&full) {
                Ok(path) => {
                    w.input = None;
                    w.typing = false;
                    w.naming_skill = false;
                    w.draft_parts.clear();
                    w.error.clear();
                    self.load(path, cx);
                    window.focus(&self.focus);
                }
                Err(error) => w.error = error,
            }
            cx.notify();
            return true;
        }
        // MCP server add: guided 3-step input (name -> command/url -> optional env/secrets),
        // or direct "name = command || ..." paste.
        let typed = input.text.trim().to_string();
        if w.draft_parts.len() < 2 && !typed.contains('=') {
            if typed.is_empty() {
                w.error = if w.draft_parts.is_empty() {
                    "서버 이름을 먼저 적어 주세요".into()
                } else {
                    "실행 명령이나 https:// 주소를 적어 주세요".into()
                };
            } else {
                w.draft_parts.push(typed);
                w.input = Some(ai::Prompt::default());
                w.error.clear();
            }
            cx.notify();
            return true;
        }
        let full = if w.draft_parts.len() >= 2 && !typed.contains('=') {
            if typed.is_empty() {
                format!("{} = {}", w.draft_parts[0], w.draft_parts[1])
            } else {
                format!("{} = {} || {}", w.draft_parts[0], w.draft_parts[1], typed)
            }
        } else {
            typed
        };
        let checked = crate::workspace::parse_mcp(&full).and_then(|new| pado_core::registry::check_new(vec![], vec![new.clone()]).map(|(_, _, lines)| (new, lines)));
        let (new, lines) = match checked {
            Ok(found) => found,
            Err(error) => {
                w.error = error;
                cx.notify();
                return true;
            }
        };
        let detail = format!("{}\n\n등록하면 에이전트를 시작할 때마다 이 명령이 실행돼요. 어느 폴더의 작업이든 넘겨요. 직접 고른 명령이 아니라면 취소하세요.", lines.join("\n"));
        let answer = window.prompt(PromptLevel::Warning, "이 MCP 서버를 Pado에 등록할까요?", Some(&detail), &["등록하기", "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        match w.add_mcp(new) {
                            Ok(()) => {
                                w.input = None;
                                w.typing = false;
                                w.draft_parts.clear();
                                w.error.clear();
                            }
                            Err(error) => w.error = error,
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        true
    }
    /// Opens a new task whose first message asks the agent to make a skill or to say how to
    /// attach an MCP server, with how Pado wants it done already written in. The cursor waits
    /// after "하고 싶은 일:" for the user's own words. Nothing is sent until they press Enter.
    fn ask_to_make(&mut self, skill: bool, window: &mut Window, cx: &mut Context<Self>) {
        let head = if skill { "Skill을 하나 만들어 줘.\n하고 싶은 일: " } else { "MCP 서버를 붙이고 싶어.\n붙이고 싶은 서비스와 하고 싶은 일: " };
        let guide = if skill {
            format!("\n\n---\n제작 가이드 (Pado)\n- 위치: 열린 폴더의 {}/<이름>/SKILL.md (이름은 영문, 숫자, -, _ 만, 64자 이하). 이 폴더의 파일만 만들고 다른 파일은 바꾸지 마. 파일을 만들려면 \"수정 허용\"이 켜져 있어야 해\n- 모양: 맨 위에 ---로 둘러싼 front matter에 name과 description, 그 아래에 에이전트가 따를 절차를 짧은 단계로\n- 지킬 것: 비밀값(키, 토큰, 비밀번호)은 파일에 쓰지 마. 삭제하거나 네트워크로 나가는 명령은 꼭 필요한 이유를 적어\n- 끝나면: 만든 파일 경로와 쓰는 법을 알려 줘. Pado가 검사하고 내가 확인한 뒤에 등록해", crate::workspace::DRAFTS)
        } else {
            "\n\n---\n제작 가이드 (Pado)\n- 파일은 만들지 말고, 등록 줄 한 줄만 알려 줘: 이름 = 실행 명령 (예: 이름 = npx -y @scope/package). 원격 서버면 이름 = 주소\n- 필요한 환경 변수는 || 로 이어 변수=값 꼴로, 비밀값은 secret 토큰=값 꼴로 적되 값 자리에는 내가 채울 칸만 남겨 줘\n- 버전을 고정할 수 있으면 고정해 줘\n- 내가 확장 탭의 \"MCP 서버 더하기\"에 붙여 넣고 확인 창에서 승인할 거야".to_string()
        };
        let text = format!("{head}{guide}");
        let at = head.encode_utf16().count();
        if let Some(w) = self.workspace.as_mut() {
            w.view = View::Tasks;
            w.selected = None;
            w.typing = true;
            w.adding_agent = false;
            (w.naming_skill, w.fetching_skill, w.packing, w.naming_profile, w.searching_skill, w.searching_mcp, w.adding_market) = (false, false, false, false, false, false, false);
            w.flow_input = None;
            w.error.clear();
            w.input = Some(ai::Prompt { text, selection: at..at, marked: None, multiline: true });
        }
        window.focus(&self.native_input_focus);
        cx.notify();
    }
    /// A skill an agent wrote is taken into the library only after the system's own dialog has
    /// shown what it says and what the check found.
    pub fn take_draft_dialog(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.workspace.as_ref().and_then(|w| w.drafts.iter().find(|d| d.name == name)).cloned() else { return };
        let checks = if draft.checks.is_empty() { "검사에서 걸린 것이 없어요.".to_string() } else { draft.checks.iter().map(|(level, text)| format!("[{}] {text}", match level.as_str() { "danger" => "위험", "warn" => "주의", _ => "참고" })).collect::<Vec<_>>().join("\n") };
        let start: String = draft.md.chars().take(500).collect();
        let detail = format!("{}\n\n검사 결과\n{checks}\n\n내용의 처음\n{start}{}", draft.name, if draft.md.chars().count() > 500 { "\n…" } else { "" });
        let name = draft.name.clone();
        let answer = window.prompt(PromptLevel::Warning, "이 스킬을 라이브러리에 등록할까요?", Some(&detail), &["등록", "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        match w.take_draft(&name) {
                            Ok(()) => w.error.clear(),
                            Err(error) => w.error = error,
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    /// A removed profile and its secrets do not come back, so the user is asked in the system's
    /// own dialog first.
    pub fn remove_profile_dialog(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(profile) = self.workspace.as_ref().and_then(|w| w.profiles.iter().find(|p| p.id == id)) else { return };
        let secrets: Vec<&str> = profile.env.iter().filter(|v| v.secret).map(|v| v.name.as_str()).collect();
        let after = if secrets.is_empty() { "목록에서 지워요. 이 프로필을 고른 할 일은 프로필을 다시 골라야 해요.".to_string() } else { format!("목록에서 지우고, 이 프로필에 저장해 둔 비밀값({})도 자격 증명 관리자에서 지워요. 되돌릴 수 없어요.", secrets.join(", ")) };
        let detail = format!("{} ({})\n\n{after}", profile.name, profile.agent);
        let id = id.to_string();
        let answer = window.prompt(PromptLevel::Warning, "이 세션 프로필을 지울까요?", Some(&detail), &["지우기", "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        if let Err(e) = w.remove_profile(&id) {
                            w.error = e;
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    /// A newer version is another program for every agent run to start, so it is registered like
    /// any server: the exact command in the system's own dialog, and only on the user's yes.
    pub fn mcp_update_dialog(&mut self, id: &str, to: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.workspace.as_mut() else { return };
        let (new, lines) = match w.mcp_update_plan(id, to) {
            Ok(plan) => plan,
            Err(error) => {
                w.error = error;
                cx.notify();
                return;
            }
        };
        let detail = format!("{}\n\n등록하면 에이전트를 시작할 때마다 이 명령이 실행돼요. 지금 등록된 이전 버전은 목록에서 지우고, 저장해 둔 비밀값은 새 등록으로 옮겨요. 직접 고른 서버가 아니라면 취소하세요.", lines.join("\n"));
        let id = id.to_string();
        let answer = window.prompt(PromptLevel::Warning, "이 MCP 서버를 새 버전으로 바꿀까요?", Some(&detail), &["바꾸기", "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        if let Err(e) = w.update_mcp(&id, new) {
                            w.error = e;
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    /// Taking a server off the list also removes the secret values kept for it, which do not come
    /// back, so the user is asked in the system's own dialog first.
    pub fn remove_mcp_dialog(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(server) = self.workspace.as_ref().and_then(|w| w.mcp.iter().find(|m| m.id == id)) else { return };
        let after = if server.secrets.is_empty() { "목록에서 지워요. 다시 쓰려면 다시 등록해야 해요.".to_string() } else { format!("목록에서 지우고, 이 서버에 저장해 둔 비밀값({})도 자격 증명 관리자에서 지워요. 되돌릴 수 없어요.", server.secrets.join(", ")) };
        let detail = format!("{}: {}\n\n{after}", server.name, server.summary());
        let id = id.to_string();
        let answer = window.prompt(PromptLevel::Warning, "이 MCP 서버를 지울까요?", Some(&detail), &["지우기", "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        if let Err(e) = w.remove_mcp(&id) {
                            w.error = e;
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    /// Showing a procedure to the agents, or taking it back, just happens. When Pado's copy in an
    /// agent's folder was edited there, writing over it or removing it loses those edits, so the
    /// user is asked in the system's own dialog first.
    pub fn export_skill(&mut self, name: &str, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.workspace.as_mut() else { return };
        let Some(p) = w.library.iter().find(|p| p.name == name) else { return };
        if p.exported == on && !p.changed_outside {
            return;
        }
        if !p.changed_outside {
            if let Err(e) = w.export_skill(name, on, false) {
                w.error = e;
            }
            return cx.notify();
        }
        let detail = format!("{name}\n\n에이전트의 스킬 폴더에 있는 사본이 Pado 바깥에서 고쳐졌어요. {} 거기서 고친 내용은 사라지고 되돌릴 수 없어요.", if on { "라이브러리의 내용으로 덮어써요." } else { "그 사본을 지워요." });
        let name = name.to_string();
        let answer = window.prompt(PromptLevel::Warning, if on { "바깥에서 고친 사본을 덮어쓸까요?" } else { "바깥에서 고친 사본을 지울까요?" }, Some(&detail), &[if on { "덮어쓰기" } else { "지우기" }, "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        if let Err(e) = w.export_skill(&name, on, true) {
                            w.error = e;
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    /// A deleted procedure takes its earlier versions and Pado's copies with it.
    pub fn delete_skill_dialog(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.workspace.as_ref().and_then(|w| w.library.iter().find(|p| p.name == name)) else { return };
        let detail = format!("{name}\n\n라이브러리에서 지워요. 이전 버전 {}개{}도 함께 지워요. 되돌릴 수 없어요.", p.versions, if p.exported { "와 에이전트 폴더에 둔 Pado의 사본" } else { "" });
        let name = name.to_string();
        let answer = window.prompt(PromptLevel::Warning, "이 절차를 지울까요?", Some(&detail), &["지우기", "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        if let Err(e) = w.delete_skill(&name) {
                            w.error = e;
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    /// Deleting a task's copy just happens when everything in it was brought in. When it still
    /// holds changes, those are lost, so the user is asked in the system's own dialog first.
    /// The candidates that were not chosen hold changes nobody brought in: deleting their copies
    /// loses those, so the user is asked in the system's own dialog first.
    pub fn drop_candidates_dialog(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.workspace.as_mut() else { return };
        let others = w.other_candidates(id);
        if others.is_empty() {
            w.error = "지울 복사본이 없어요. 일하는 중인 후보는 먼저 멈춰 주세요".into();
            return cx.notify();
        }
        let files: usize = others.iter().map(|(_, waiting)| waiting.len()).sum();
        let detail = format!("고르지 않은 후보 {}개의 복사본을 지워요. 거기서 바뀐 {files}개 파일은 사라지고 되돌릴 수 없어요. 대화는 남아요.", others.len());
        let id = id.to_string();
        let answer = window.prompt(PromptLevel::Warning, "다른 후보의 복사본을 지울까요?", Some(&detail), &["지우기", "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        if let Err(e) = w.drop_other_candidates(&id) {
                            w.error = e;
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    pub fn remove_copy_dialog(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.workspace.as_mut() else { return };
        let waiting = w.copy_waiting(id);
        if waiting.is_empty() {
            if let Err(e) = w.remove_copy(id) {
                w.error = e;
            }
            return cx.notify();
        }
        let detail = format!("가져오지 않은 변경이 {}개 파일에 있어요:\n{}{}\n\n복사본을 지우면 이 변경은 사라지고 되돌릴 수 없어요. 대화는 남아요.", waiting.len(), waiting.iter().take(10).map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n"), if waiting.len() > 10 { "\n- …" } else { "" });
        let id = id.to_string();
        let answer = window.prompt(PromptLevel::Warning, "가져오지 않은 변경이 있는 복사본을 지울까요?", Some(&detail), &["지우기", "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        if let Err(e) = w.remove_copy(&id) {
                            w.error = e;
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    /// Throwing away what earlier runs' copies still hold loses that work, so the user is asked in
    /// the system's own dialog first, with the files in front of them.
    pub fn drop_leftovers_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.workspace.as_ref() else { return };
        let files = w.leftover_files();
        let detail = format!("복사본 {}개에 가져오지 않은 변경이 {}개 파일에 있어요:\n{}{}\n\n버리면 이 변경은 사라지고 되돌릴 수 없어요.", w.leftovers.len(), files.len(), files.iter().take(10).map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n"), if files.len() > 10 { "\n- …" } else { "" });
        let answer = window.prompt(PromptLevel::Warning, "지난 실행이 남긴 복사본을 버릴까요?", Some(&detail), &["버리기", "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        if let Err(e) = w.settle_leftovers(false) {
                            w.error = e;
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    /// When the gate asks, and whether it blocks danger. Asking more or blocking just happens.
    /// Asking less, or no longer blocking, turns the gate down: the user is asked in the system's
    /// own dialog first.
    pub fn choose_gate_policy(&mut self, ask_at: Option<pado_core::gate::Level>, block: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        use pado_core::gate::{Level, Policy};
        let Some(w) = self.workspace.as_mut() else { return };
        let now = w.gate_policy();
        let next = Policy { ask_at: ask_at.unwrap_or(now.ask_at), block_at: match block { Some(on) => on.then_some(Level::Danger), None => now.block_at } };
        if !pado_core::gate::loosens(&now, &next) {
            if let Err(e) = w.set_gate_policy(next, false) {
                w.error = e;
            }
            return cx.notify();
        }
        let what = match (next.ask_at, next.block_at) {
            (_, None) if now.block_at.is_some() => "위험한 동작을 막지 않고 묻기만 하도록",
            (Level::Danger, _) => "위험한 동작만 묻고 주의할 동작은 묻지 않도록",
            _ => "검증 관문이 덜 묻도록",
        };
        let detail = "에이전트가 브라우저에서 하는 동작을 덜 붙잡게 돼요. 직접 바꾼 것이 아니라면 취소하세요.";
        let answer = window.prompt(PromptLevel::Warning, &format!("검증 관문을 {what} 바꿀까요?"), Some(detail), &["바꾸기", "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        if let Err(e) = w.set_gate_policy(next, true) {
                            w.error = e;
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    /// A deleted note does not come back, so the user is asked in the system's own dialog first.
    pub fn delete_note_dialog(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.workspace.as_ref().and_then(|w| w.notes.iter().find(|n| n.id == id)) else { return };
        let detail = format!("{}\n\n이 메모를 지워요. 되돌릴 수 없어요.", note.title.chars().take(120).collect::<String>());
        let id = id.to_string();
        let answer = window.prompt(PromptLevel::Warning, "이 메모를 지울까요?", Some(&detail), &["지우기", "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        if let Err(e) = w.delete_note(&id) {
                            w.error = e;
                        }
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }
    pub fn clear_done_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.workspace.as_ref() else { return };
        let Some(root) = w.root.clone() else { return };
        let ids: Vec<String> = w.board.items.iter().filter(|i| i.status == "done").map(|i| i.id.clone()).collect();
        if ids.is_empty() { return; }
        let detail = format!("끝난 일 {}개의 작업판 카드와 그 카드를 기다리던 연결만 지워요. 진행 중·확인 대기·막힌 일은 남아요.\n\n대화, 파일, 커밋, 체크포인트와 최근 검토 기록은 지우지 않아요. 지운 카드는 되돌릴 수 없어요.\n\n폴더: {}", ids.len(), root.display());
        let answer = window.prompt(PromptLevel::Warning, "끝난 일의 작업판 기록을 정리할까요?", Some(&detail), &["정리하기", "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        if let Err(e) = w.clear_done(&root, &ids) { w.error = e; }
                    }
                    cx.notify();
                });
            }
        }).detach();
    }
    pub fn workspace_submit(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(w) = self.workspace.as_mut() else {
            return false;
        };
        if !w.typing {
            return false;
        }
        if w.input.as_ref().is_some_and(|p| p.marked.is_some()) {
            return true;
        }
        let Some(input) = w.input.take() else {
            return false;
        };
        let mut opened: Option<std::path::PathBuf> = None;
        let result = match w.view {
            View::Board => match (w.ranging.clone(), w.returning.clone()) {
                (Some(id), _) => w.set_range(&id, &input.text).map(|()| w.ranging = None),
                (_, Some(id)) => w.send_back(&id, &input.text).map(|()| w.returning = None),
                _ if w.goal_mode => w.plan_goal(input.text.clone()),
                _ => w.add_board(input.text.clone()),
            },
            View::Chart => {
                w.query_chart(input.text.clone());
                Ok(())
            }
            // A new note's title, or what to look for among the notes.
            View::Memory if w.naming_note => w.new_note(&input.text).map(|path| {
                w.naming_note = false;
                opened = Some(path);
            }),
            View::Memory => {
                w.note_query = input.text.trim().to_string();
                Ok(())
            }
            View::Tasks if w.overview => w.send_to_sessions(input.text.clone()).map(|said| w.leftover_note = said),
            _ => w.send(input.text.clone()),
        };
        if let Err(error) = result {
            w.error = error;
            w.input = Some(input);
        } else {
            w.typing = false;
            // What went wrong before has been put right.
            w.error.clear();
        }
        // A new note is opened to be written.
        if let Some(path) = opened {
            self.load(path, cx);
        }
        cx.notify();
        true
    }
    pub fn render_workspace(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        let w = self.workspace.as_ref()?;
        if !w.open {
            return None;
        }
        let view = w.view;
        let active = w.active().cloned();
        // Who may be asked to read the selected task's last checked turn.
        let turn_reviewers = active.as_ref().and_then(|t| t["id"].as_str()).and_then(|id| w.reviewers_for(id).map(|(_, who)| (id.to_string(), who)));
        // Whether the last turn check's tests can be run again, and whether they are running now.
        let turn_retest = active.as_ref().and_then(|t| t["id"].as_str()).filter(|id| w.can_retest(id).is_some()).map(String::from);
        let retesting = active.as_ref().and_then(|t| t["id"].as_str()).is_some_and(|id| w.retesting.as_deref() == Some(id));
        let selected = w.selected.clone();
        // The selected task's browser window, when it has one open: what the header brings forward.
        let task_browser = selected.clone().filter(|id| pado_core::taskbrowser::open(&w.browsers).contains(id));
        let pending = w.pending.clone();
        let gate_asks = w.gate_asks();
        let (gate_policy, browser_tool, desktop_tool) = (w.gate_policy(), w.browser, w.desktop);
        // Looked for only while the options are open: whether there is a driver to turn on.
        let (desktop_ready, desktop_fetching) = (self.chat_options && pado_core::desktop::driver(&*w.host).is_some(), w.desktop_fetching);
        let note_project = w.note_project.clone();
        let (notes, note_total, note_query, naming_note, memory_tool) = (if view == View::Memory { w.shown_notes() } else { vec![] }, w.notes.len(), w.note_query.clone(), w.naming_note, w.memory_tool);
        let asking = w.asking();
        let tasks = w
            .tasks
            .iter()
            .take(40)
            .map(|t| {
                (
                    t["id"].as_str().unwrap_or("").to_string(),
                    t["title"].as_str().unwrap_or("작업").to_string(),
                    w.busy.contains_key(t["id"].as_str().unwrap_or("")),
                )
            })
            .collect::<Vec<_>>();
        let board = w.board.items.clone();
        let ranging = w.ranging.clone().filter(|_| w.view == View::Board);
        let tests = w.tests.clone();
        let (commits, reviewer) = (w.board.commit, w.flow.cross_review.clone());
        let (storage, measuring, cleaned) = (w.storage.clone().filter(|_| view == View::Settings), w.measuring, w.cleaned.clone());
        let storage_folders = w.storage_folders.clone();
        let (copy_survey, surveying, copy_note, copies_done) = (w.copy_survey.clone().filter(|_| view == View::Settings), w.surveying, w.copy_note.clone(), w.copies_done().len());
        let returning = w.returning.clone().filter(|_| w.view == View::Board && ranging.is_none());
        // Which item the box is about, and what it is being asked.
        let ranging_title = ranging.as_ref().or(returning.as_ref()).and_then(|id| w.board.items.iter().find(|i| i.id == *id)).map(|i| format!("'{}'{}", i.title.chars().take(24).collect::<String>(), if ranging.is_some() { "의 범위" } else { "을(를) 돌려보내기" }));
        let tally = w.tally().filter(|_| view == View::Board);
        let auto_next = w.flow.auto_next;
        let together = w.together.clone().filter(|_| view == View::Board);
        let (finished, checking, has_command) = (w.finished_together(), w.checking_together, w.tests.command.is_some());
        let stale_of: std::collections::HashMap<String, Vec<String>> = together.as_ref().map(|t| t.stale.iter().cloned().collect()).unwrap_or_default();
        // What to look at first about each item that waits or is stuck.
        let reports: std::collections::HashMap<String, (Vec<String>, Vec<String>)> = w.board.items.iter().filter(|i| i.status == "review" || i.status == "blocked").map(|i| (i.id.clone(), w.report(&i.id))).collect();
        let error = w.error.clone();
        // The agents view is long: what went wrong is also said by the box that was just used.
        let error_near = if w.view == View::Agents { w.error.clone() } else { String::new() };
        // In the agents view a line may carry a secret (a server's or a profile's `secret NAME=…`,
        // a flow's secret input): its value is drawn as dots.
        let input = w.input.as_ref().map(|p| if w.view == View::Agents { crate::workspace::veiled(&p.text, if w.flow_input.is_some() { &w.flow_secrets } else { &[] }) } else { p.text.clone() });
        let installed = w.installed.clone();
        let settings_tab = w.settings_tab;
        let board_filter = w.board_filter;
        let agents_tab = w.agents_tab;
        let (ext_kind, drafts) = (w.ext_kind, w.drafts.clone());
        let mcp = w.mcp.clone();
        let (library, naming_skill, library_at) = (w.library.clone(), w.naming_skill, pado_core::library::dir(&*w.host).ok());
        let naming_role = w.naming_role;
        let (naming_flow, flow_input, flow_run) = (w.naming_flow, w.flow_input.clone(), w.flow_run.clone());
        let (recording_flow, flow_unwatched, adding_agent, draft_parts) = (w.recording_flow, w.flow_unwatched, w.adding_agent, w.draft_parts.clone());
        let ai_field = w.ai_field;
        let shell_now = w.shell.clone();
        let (fetching_skill, skill_note) = (w.fetching_skill, w.skill_note.clone());
        let (packing, pack_picked) = (w.packing, w.pack_picked.clone());
        let searching_skill = w.searching_skill;
        let (markets, adding_market) = (w.markets.clone(), w.adding_market);
        let (searching_mcp, mcp_needs) = (w.searching_mcp, w.mcp_needs.clone());
        let mcp_updates = match &w.mcp_updates {
            McpUpdates::Idle => McpUpdates::Idle,
            McpUpdates::Checking => McpUpdates::Checking,
            McpUpdates::Found(list, note) => McpUpdates::Found(list.clone(), note.clone()),
        };
        let mcp_search = match &w.mcp_search {
            McpSearch::Idle => McpSearch::Idle,
            McpSearch::Loading(text) => McpSearch::Loading(text.clone()),
            McpSearch::Found(found) => McpSearch::Found(found.clone()),
        };
        let (naming_profile, profile_cards, profile_now) = (w.naming_profile, w.profiles.clone(), w.profile.clone());
        let next_roles: Vec<String> = w.profiles.iter().map(|p| w.next_role(&p.role)).collect();
        let (skill_diff, skill_compare) = (w.skill_diff.clone(), w.skill_compare.clone());
        let library_names: Vec<String> = library.iter().map(|m| m.name.clone()).collect();
        // What of a skill on its way in the panel shows.
        let skill_stage = match &w.skill_stage {
            SkillStage::Idle => SkillStage::Idle,
            SkillStage::Loading(text) => SkillStage::Loading(text.clone()),
            SkillStage::Choose(found) => SkillStage::Choose(found.clone()),
            SkillStage::Review(c) => SkillStage::Review(c.clone()),
            SkillStage::Done(_) => SkillStage::Idle,
            SkillStage::Results(found) if ext_kind == 2 => { let _ = found; SkillStage::Idle }
            SkillStage::Results(found) => SkillStage::Results(found.clone()),
        };
        let chart = w.chart.clone();
        let review = w.review.clone();
        let (review_files, revert_armed) = (w.review_files.clone(), w.revert_armed.clone());
        let (folder_files, folder_total) = (w.folder_files.clone(), w.folder_total);
        // The last file put back, when it belongs to the task on screen.
        let revert_undo = w.revert_undo.as_ref().filter(|(task, ..)| w.selected.as_deref() == Some(task.as_str())).map(|(_, path, _)| path.clone());
        let writable = w.writable;
        let (copy_new, copy_ok) = (w.copy_new, w.copy_ok);
        // Who the folder's record would give a new task to, when it says enough.
        let advised_plain = w.advice_plain();
        // Agents a comparison can be given to, and whether each is picked.
        // The agents a new task can be given to, and the one chosen now.
        // The comparison the selected task belongs to: its candidates, the one chosen, and whether this one can be decided on.
        let comparison = w.active().and_then(|t| t["id"].as_str().map(String::from)).and_then(|id| {
            let (rows, chosen) = w.candidates(&id)?;
            let can_choose = chosen.is_none() && rows.iter().any(|row| row.task == id && row.copy && row.status == "idle");
            let others = if chosen.is_some() { w.candidates(&id).map(|(rows, chosen)| rows.iter().filter(|row| Some(&row.task) != chosen.as_ref() && row.copy).count()).unwrap_or(0) } else { 0 };
            Some((id, rows, chosen, can_choose, others))
        });
        // Its scorecard, as lines of text: (name, ahead, [(text, best in its column)]), and what the checks say overall.
        let score_lines = comparison.as_ref().and_then(|(id, ..)| w.scorecard(id)).map(|table| {
            use pado_board::scoring::duration;
            let working = table.scores.iter().any(|s| s.busy);
            let changed = table.scores.iter().filter(|s| s.files > 0).count();
            let said = if working { "아직 작업 중인 후보가 있어 숫자가 바뀔 수 있어요".to_string() } else { match table.ahead { None => "검사로는 우열이 갈리지 않아요. 변경 내용을 보고 골라 주세요".to_string(), Some(i) if changed == 1 => format!("변경을 낸 후보는 {}뿐이에요", table.names[i]), Some(i) => format!("검사 기준으로 {}이(가) 앞서요", table.names[i]) } };
            let rows: Vec<(String, bool, Vec<(String, bool)>)> = table.scores.iter().enumerate().map(|(i, s)| {
                use pado_board::scoring::TestOutcome;
                let tested = table.scores.iter().any(|s| s.tests != TestOutcome::None);
                let mut cells = if tested { vec![(match s.tests { TestOutcome::Pass => "테스트 통과", TestOutcome::Fail => "테스트 실패", TestOutcome::Timeout => "테스트 시간 초과", TestOutcome::None => "테스트 안 돌림" }.to_string(), table.best[0].contains(&i))] } else { vec![] };
                cells.extend(vec![
                    (if s.danger + s.warn > 0 { format!("위험 {} · 주의 {}", s.danger, s.warn) } else { "위험 신호 없음".to_string() }, table.best[1].contains(&i)),
                    (if s.files == 0 { "변경 없음".to_string() } else { match s.lines { Some(l) => format!("파일 {}개 · +{} −{}", s.files, l.added, l.removed), None => format!("파일 {}개", s.files) } }, table.best[2].contains(&i)),
                    (if s.seconds > 0 { duration(s.seconds) } else { "–".to_string() }, table.best[3].contains(&i)),
                    (match s.tokens { Some(n) => format!("토큰 {}{}", crate::workspace::count_text(n), if s.cached > 0 { format!(" · 캐시 {}", crate::workspace::count_text(s.cached)) } else { String::new() }), None => "토큰 –".to_string() }, table.best[4].contains(&i)),
                ]);
                if table.scores.iter().any(|s| s.review.is_some()) {
                    cells.push((match s.review { Some((0, 0)) => "교차 검토 문제 없음".to_string(), Some((must, should)) => format!("교차 검토 필수 {must} · 권장 {should}"), None => "교차 검토 안 함".to_string() }, table.best[5].contains(&i)));
                }
                (table.names[i].clone(), table.ahead == Some(i), cells)
            }).collect();
            (said, rows)
        });
        let (leftovers, leftover_note) = (w.leftovers.len(), w.leftover_note.clone());
        // The selected task's copy: (task, state, what the last bringing-in said, whether that was a problem).
        let copy = w.active().and_then(|t| Some((t["id"].as_str()?.to_string(), t["worktree"]["state"].as_str()?.to_string(), t["worktree"]["result"]["text"].as_str().unwrap_or("").to_string(), t["worktree"]["result"]["tone"] == "error")));
        let profile_label = w.profiles.iter().find(|p| p.id == w.profile).map(|p|p.name.clone()).unwrap_or_else(|| if w.profile.is_empty() { "없음".into() } else { "찾을 수 없음".into() });
        let profiles = w.profiles.iter().map(|p|(p.id.clone(),p.name.clone())).collect::<std::collections::HashMap<_,_>>();
        let done_count = w.board.items.iter().filter(|i| i.status == "done").count();
        let board_full = w.board.items.len() >= 200;
        let goal_mode = w.goal_mode;
        let planning = w.planning.is_some();
        let plan_problems = w.plan_problems.clone();
        // Sharing the waiting work out is offered once there is something to share and someone
        // to share it among; what was worked out is shown before anything starts.
        // An item an agent stopped on with an error counts too: it can go to another agent, and
        // one such item is reason enough to offer it.
        let stopped_on = w.board.items.iter().filter(|i| i.status == "blocked" && i.stopped == "work").count();
        let can_share = (stopped_on >= 1 || w.board.items.iter().filter(|i| i.status == "todo").count() >= 2) && w.installed.iter().filter(|(_, ready)| *ready).count() >= 2;
        let share_pending = w.share_pending;
        let share_view = w.share.as_ref().map(|share| (share.given.iter().map(|(_, title, agent, _)| format!("{title} → {}", crate::acp::label(agent))).collect::<Vec<_>>(), share.held.iter().map(|(title, why)| format!("{title} · {why}")).collect::<Vec<_>>()));
        let agent = w.agent.clone();
        // What it is called on screen: a registered agent's label rather than its id.
        let agent_name = crate::acp::label(&agent);
        // The chosen agent's models, when it is one that says what it offers.
        let acp_agent = crate::acp::program(&w.agent).is_some();
        let (agent_models, agent_model, models_reading) = (w.agent_models.get(&w.agent).cloned().unwrap_or_default(), w.agent_model.get(&w.agent).cloned().unwrap_or_default(), w.models_reading);
        let loading = w.loading;
        let editing = w.typing;
        let entity = cx.entity();
        let focus = self.native_input_focus.clone();
        let p = pal();
        let busy = tasks.iter().any(|t| t.2);
        let working = w.selected_busy();
        let overview = w.overview && view == View::Tasks;
        let cards = if overview { w.sessions() } else { vec![] };
        let width = self.panel_width;
        let chat_options = self.chat_options;
        // A new message, or another task: the conversation goes to its newest end.
        let seen = (selected.clone(), active.as_ref().and_then(|t| t["state"]["items"].as_array().map(|a| a.len())).unwrap_or(0) + working as usize);
        if view == View::Tasks && self.chat_seen != seen {
            // Another task always starts at its newest end. More of the same conversation follows
            // only when the reader is already there: someone who scrolled up to read, or to reach
            // a button above, is left where they are.
            let other_task = self.chat_seen.0 != seen.0;
            let at_end = self.chat_scroll.max_offset().height + self.chat_scroll.offset().y <= px(80.);
            self.chat_seen = seen;
            if other_task || at_end {
                self.chat_scroll.scroll_to_bottom();
            }
        }
        let chat_scroll = self.chat_scroll.clone();
        let talk = active.as_ref().map(|t| {
            // (who: the agent, the user, a turn check by its worst level, a folded run of tool uses; the text)
            crate::workspace::talk_rows(t["state"]["items"].as_array().map(Vec::as_slice).unwrap_or(&[]))
        });
        let body = div().id("native-workbench-scroll").flex_1().min_h(px(0.)).overflow_y_scroll().when(view == View::Tasks, |v| v.track_scroll(&chat_scroll)).px(px(12.)).pb(px(10.)).flex().flex_col().gap(px(10.)).line_height(px(20.))
            .when(loading, |v| v.child(ui::muted("읽는 중…")))
            .when(!error.is_empty(), |v| v.child(div().px(px(10.)).py(px(8.)).rounded(px(8.)).bg(c(p.err_bg)).border_1().border_color(c(p.err_line)).text_size(px(12.5)).text_color(c(p.err)).child(error)))
            .when(view == View::Memory, |v| {
                v.child(ui::muted("에이전트와 내가 남겨 둔 메모예요: 프로젝트, 사이트, 작업에 대한 것과 일반 메모. 이 컴퓨터에만 있고, 에이전트는 찾고 읽고 저장만 해요. 지우는 것은 나만 해요. \"다른 프로젝트\" 메모는 여기서 일하는 에이전트에게 보이지 않아요.").text_size(px(12.)))
                    .child(div().flex().items_center().gap(px(10.))
                        .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child("에이전트의 기억 도구"))
                        .child(ui::segmented()
                            .child(ui::segment("native-memory-off", "끔", !memory_tool).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.memory_tool = false; } cx.notify(); })))
                            .child(ui::segment("native-memory-on", "켬", memory_tool).tooltip(ui::tip("다음에 시작하는 차례부터 에이전트가 메모를 찾고 저장할 수 있어요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.memory_tool = true; } cx.notify(); })))))
                    .child(div().flex().items_center().gap(px(6.))
                        .child(ui::primary("native-note-add", "새 메모").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.input = Some(ai::Prompt::default());
                                w.typing = true; w.adding_agent = false;
                                w.naming_note = true;
                                w.error.clear();
                            }
                            window.focus(&this.native_input_focus);
                            cx.notify();
                        })))
                        .child(ui::ghost("native-note-reload", "다시 읽기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.reload_notes();
                            }
                            cx.notify();
                        })))
                        .child(div().flex_1())
                        .child(div().flex_none().text_size(px(11.5)).text_color(c(p.fg3)).child(if note_query.is_empty() { format!("메모 {note_total}개") } else { format!("\"{}\" · {}개 / 모두 {note_total}개", note_query.chars().take(20).collect::<String>(), notes.len()) })))
                    .when(notes.is_empty(), |v| v.child(ui::muted(if note_total == 0 { "아직 메모가 없어요." } else { "찾는 메모가 없어요. 비우고 Enter를 누르면 모두 보여요." })))
                    .children(notes.into_iter().enumerate().map(|(i, n)| {
                        let (open, gone) = (n.id.clone(), n.id.clone());
                        // A project note belongs to one project: the memory tool shows it to agents working
                        // in that project only, so one of another project is marked as such.
                        let elsewhere = n.kind == "project" && !note_project.is_empty() && n.key != note_project;
                        let kind = match n.kind.as_str() { "project" if elsewhere => "다른 프로젝트", "project" => "이 프로젝트", "site" => "사이트", "task" => "작업", _ => "메모" };
                        let about = [n.key.chars().take(60).collect::<String>(), if n.source == "user" { "내가 씀".to_string() } else { n.source.chars().take(20).collect() }, pado_core::gate::date(n.updated)].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
                        let start: String = n.text.lines().filter(|l| !l.trim().is_empty()).take(2).collect::<Vec<_>>().join(" ").chars().take(160).collect();
                        ui::card()
                            .gap(px(5.))
                            .child(div().flex().items_center().gap(px(7.))
                                .child(ui::pill(kind, p.fg2))
                                .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(n.title.clone()))
                                .child(ui::ghost(("native-note-open", i), "열기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                    if let Some(path) = this.workspace.as_ref().and_then(|w| w.note_path(&open)) {
                                        this.load(path, cx);
                                        window.focus(&this.focus);
                                    }
                                    cx.notify();
                                })))
                                .child(ui::icon_button(("native-note-remove", i), "x", 14., false).tooltip(ui::tip("메모 지우기")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.delete_note_dialog(&gone, window, cx)))))
                            .child(div().text_size(px(11.5)).line_height(px(17.)).max_h(px(17.)).overflow_hidden().text_color(c(p.fg3)).child(about))
                            .when(!start.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).max_h(px(36.)).overflow_hidden().text_color(c(p.fg2)).child(start)))
                    }))
            })
            .when(view == View::Agents, |v| {
                v.child(
                    div().flex().items_center().justify_between().pb(px(4.)).child(
                        ui::segmented().children([("연결", 0u8), ("프로필", 1), ("내 확장", 2), ("스토어", 3)].into_iter().map(|(label, which)| {
                            ui::segment(("native-agents-tab", which as usize), label, agents_tab == which).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.agents_tab = which;
                                }
                                cx.notify();
                            }))
                        })),
                    ),
                )
                    .when(agents_tab == 0, |v| v.child(ui::muted("CLI 로그인과 설치 상태예요. 이미 로그인한 계정을 그대로 써요. API 키는 필요 없어요."))
                    .child(div().grid().grid_cols(2).gap(px(8.)).children(installed.into_iter().enumerate().map(|(i, (id, ready))| {
                        let name = id.clone();
                        let on = agent == id;
                        let own = id.starts_with("custom-");
                        let (shown, drop_id, id_kind) = (crate::acp::label(&id), id.clone(), id.clone());
                        ui::card()
                            .id(("native-agent", i))
                            .flex_row()
                            .items_center()
                            .gap(px(9.))
                            .when(on, |v| v.border_color(c(p.fg4)))
                            .hover(move |s| s.border_color(c(if on { p.fg4 } else { p.line_strong })))
                            .cursor(CursorStyle::PointingHand)
                            .child(ui::provider_tile(&id_kind, 32.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                .child(div().font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(shown))
                                .child(div().flex().items_center().gap(px(6.)).text_size(px(11.5)).text_color(c(if ready { p.fg3 } else { p.err }))
                                    .child(ui::dot(if ready { p.ok } else { p.err }))
                                    .child(div().whitespace_nowrap().overflow_hidden().text_ellipsis().child(match (ready, own) {
                                        (false, true) => "명령을 찾지 못했어요",
                                        (false, false) => "설치 필요 · 터미널에서 CLI를 설치해 주세요",
                                        (true, true) => "직접 등록 · ACP · 설치됨",
                                        (true, false) => "설치됨",
                                    }))))
                            .when(on, |v| v.child(ui::pill("기본", p.fg2)).tooltip(ui::tip("새 작업이 처음 쓰는 에이전트예요. 작업을 시작할 때 입력창에서 바꿀 수 있어요")))
                            .when(own, |v| v.child(ui::destructive(("native-agent-drop", i), "지우기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    match w.remove_agent(&drop_id) {
                                        Ok(()) => w.error.clear(),
                                        Err(error) => w.error = error,
                                    }
                                }
                                cx.stop_propagation();
                                cx.notify();
                            }))))
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.choose_agent(&name);
                                }
                                cx.notify();
                            }))
                    })))
                    .child(div().flex().items_center().gap(px(6.))
                        .child(ui::secondary("native-agent-add", "ACP 에이전트 추가").tooltip(ui::tip("ACP로 말하는 다른 에이전트를 명령으로 등록해요 (예: OpenCode = opencode acp). 등록 전에 확인 창을 거쳐요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.input = Some(ai::Prompt::default());
                                w.typing = true;
                                (w.naming_skill, w.fetching_skill, w.packing, w.naming_profile, w.searching_skill, w.searching_mcp, w.adding_market) = (false, false, false, false, false, false, false);
                                w.flow_input = None;
                                w.adding_agent = true;
                                w.error.clear();
                            }
                            window.focus(&this.native_input_focus);
                            cx.notify();
                        }))))
                    .when(acp_agent, |v| {
                        let (kind_none, kind_read) = (agent.clone(), agent.clone());
                        let named = agent_models.iter().find(|(id, _)| *id == agent_model).map(|(_, name)| name.clone());
                        v.child(ui::card()
                            .gap(px(7.))
                            .child(div().flex().items_center().gap(px(8.))
                                .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).line_height(px(19.)).child(if agent_model.is_empty() { format!("{agent_name}의 모델: 에이전트가 고르는 대로") } else { format!("{agent_name}의 모델: {}", named.unwrap_or_else(|| agent_model.clone())) }))
                                .child(ui::ghost("native-models-read", if models_reading { "읽는 중…" } else if agent_models.is_empty() { "모델 목록 읽기" } else { "다시 읽기" }).tooltip(ui::tip("에이전트를 잠깐 띄워 어떤 모델이 있는지만 물어요. 요청은 보내지 않아요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        if !w.models_reading {
                                            if let Err(e) = w.read_agent_models(&kind_read) {
                                                w.error = e;
                                            }
                                        }
                                    }
                                    cx.notify();
                                }))))
                            .when(!agent_models.is_empty(), |v| v.child(div().flex().flex_wrap().gap(px(5.))
                                .child(ui::segment("native-model-none", "에이전트가 고름", agent_model.is_empty()).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        w.choose_model(&kind_none, "");
                                    }
                                    cx.notify();
                                })))
                                .children(agent_models.iter().enumerate().map(|(i, (id, name))| {
                                    let (kind, id, on) = (agent.clone(), id.clone(), *id == agent_model);
                                    ui::segment(("native-model", i), name.clone(), on).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            w.choose_model(&kind, &id);
                                        }
                                        cx.notify();
                                    }))
                                }))))
                            .child(ui::muted("새 작업부터 적용돼요. 세션 프로필에 모델이 있으면 그쪽이 먼저예요.").text_size(px(11.5))))
                    })
                    .child(ui::muted("로그인은 터미널에서 해요: codex login, claude auth login, agy(Antigravity는 한 번 실행해 로그인). 그 밖의 에이전트와 확장은 아직 호환 화면에서만 돼요.").text_size(px(12.)))
                    )
                    .when(agents_tab == 1, |v| v.child(ui::section("세션 프로필"))
                    .child(ui::muted("새 작업을 시작하는 방식에 이름을 붙여 둬요: 에이전트, 작업 방식, 일하는 곳, 역할, 에이전트에게 줄 환경 변수. \"대화\"와 작업판에서 골라 써요.").text_size(px(12.)))
                    .when(profile_cards.is_empty(), |v| v.child(ui::muted("저장한 프로필이 없어요.")))
                    .children(profile_cards.into_iter().zip(next_roles).enumerate().map(|(i, (m, next_role))| {
                        let ids: Vec<String> = (0..8).map(|_| m.id.clone()).collect();
                        let options: Vec<String> = m.options.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{k}={v}")).collect();
                        let secrets = m.env.iter().filter(|v| v.secret).count();
                        let about = [options.join(", "), if m.env.is_empty() { String::new() } else if secrets > 0 { format!("환경 변수 {}개(비밀값 {secrets}개)", m.env.len()) } else { format!("환경 변수 {}개", m.env.len()) }].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
                        let using = profile_now == m.id;
                        let role_label = if m.role.is_empty() { "역할: 없음".to_string() } else { format!("역할: {}", m.role) };
                        let mode = |n: usize, key: &'static str, label: &'static str, cx: &mut Context<Self>| {
                            let id = ids[n].clone();
                            ui::segment((key, i), label, m.mode == key).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    if let Err(e) = w.edit_profile(&id, |p| p.mode = key.into()) {
                                        w.error = e;
                                    }
                                }
                                cx.notify();
                            }))
                        };
                        let place = |n: usize, key: &'static str, label: &'static str, cx: &mut Context<Self>| {
                            let id = ids[n].clone();
                            ui::segment((key, i), label, m.place == key).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    if let Err(e) = w.edit_profile(&id, |p| p.place = key.into()) {
                                        w.error = e;
                                    }
                                }
                                cx.notify();
                            }))
                        };
                        let (role_id, use_id, gone) = (ids[5].clone(), ids[6].clone(), ids[7].clone());
                        ui::card()
                            .gap(px(7.))
                            .child(div().flex().items_center().gap(px(8.))
                                .child(ui::dot(if using { p.ok } else { p.fg4 }))
                                .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(m.name.clone()))
                                .child(ui::pill(crate::acp::label(&m.agent), p.fg2))
                                .child(ui::icon_button(("native-profile-remove", i), "x", 14., false).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.remove_profile_dialog(&gone, window, cx)))))
                            .when(!about.is_empty(), |v| v.child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(about)))
                            .child(div().flex().items_center().gap(px(8.))
                                .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child("작업 방식"))
                                .child(ui::segmented().child(mode(0, "plan-only", "계획만", cx)).child(mode(1, "plan", "계획 후 구현", cx)).child(mode(2, "quick", "빠른 수정", cx))))
                            .child(div().flex().items_center().gap(px(8.))
                                .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child("일하는 곳"))
                                .child(ui::segmented().child(place(3, "folder", "열린 폴더", cx)).child(place(4, "copy", "따로 복사본", cx))))
                            .child(div().flex().flex_wrap().items_center().gap(px(6.))
                                .child(ui::ghost(("native-profile-role", i), role_label).tooltip(ui::tip("누르면 라이브러리의 다음 역할 · 마지막 다음은 없음")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        let next = next_role.clone();
                                        if let Err(e) = w.edit_profile(&role_id, |p| p.role = next) {
                                            w.error = e;
                                        }
                                    }
                                    cx.notify();
                                })))
                                .child(ui::secondary(("native-profile-use", i), if using { "새 작업에 쓰는 중" } else { "새 작업에 쓰기" }).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        let next = if w.profile == use_id { String::new() } else { use_id.clone() };
                                        w.choose_profile(&next);
                                    }
                                    cx.notify();
                                }))))
                    }))
                    .child(div().flex().child(ui::secondary("native-profile-add", "새 프로필").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            w.input = Some(ai::Prompt::default());
                            w.typing = true; w.adding_agent = false;
                            w.naming_skill = false;
                            w.fetching_skill = false;
                            w.packing = false;
                            w.naming_profile = true;
                            w.searching_skill = false;
                            w.searching_mcp = false;
                            w.adding_market = false;
                            w.flow_input = None;
                            w.error.clear();
                        }
                        window.focus(&this.native_input_focus);
                        cx.notify();
                    }))))
                    .child(ui::muted("새 프로필은 계획만, 열린 폴더에서 시작해요. 모델(model=)과 생각 깊이(effort=, Codex만), 환경 변수는 만들 때 적어요: 바꾸려면 지우고 다시 만들어요. Antigravity의 모델은 그 에이전트가 쓰는 id로 적어요(예: model=gemini-3.8-flash-low). 없는 id면 시작하지 않고 쓸 수 있는 id를 알려 줘요.").text_size(px(12.)))
                    )
                    .when(agents_tab == 2, |v| v
                    .child(ui::card().gap(px(8.))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child("에이전트에게 만들어 달라고 하기"))
                        .child(ui::muted("하고 싶은 일을 적으면 에이전트가 만들어요. 제작 가이드는 요청에 함께 들어가요.").text_size(px(12.)))
                        .child(div().flex().flex_wrap().gap(px(6.))
                            .child(ui::primary("native-make-skill", "Skill 만들기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.ask_to_make(true, window, cx))))
                            .child(ui::secondary("native-make-mcp", "MCP 서버 붙이기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.ask_to_make(false, window, cx))))
                            .child(ui::secondary("native-drafts-read", "만든 초안 확인").tooltip(ui::tip("에이전트가 .pado/skill-drafts 에 쓴 스킬을 읽고 검사해요. 아무것도 등록하지 않아요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.read_drafts();
                                }
                                cx.notify();
                            })))))
                    .children(drafts.into_iter().enumerate().map(|(i, d)| {
                        let (name, worst) = (d.name.clone(), d.checks.iter().any(|(level, _)| level == "danger"));
                        ui::card().gap(px(6.)).border_color(c(if worst { p.err_line } else { p.line }))
                            .child(div().flex().items_center().gap(px(8.))
                                .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(d.name.clone()))
                                .child(ui::pill("초안", p.fg2))
                                .child(ui::secondary(("native-draft-take", i), "등록").tooltip(ui::tip("확인 창에서 내용과 검사 결과를 보고 등록해요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.take_draft_dialog(&name, window, cx)))))
                            .children(d.checks.iter().map(|(level, text)| div().flex().gap(px(6.)).text_size(px(11.5)).line_height(px(17.)).text_color(c(match level.as_str() { "danger" => p.err, "warn" => p.warn, _ => p.fg3 })).child(div().flex_none().child(match level.as_str() { "danger" => "위험", "warn" => "주의", _ => "참고" })).child(div().flex_1().min_w(px(0.)).child(text.clone()))))
                    }))
                    .child(ui::section("MCP 서버"))
                    .child(ui::muted("에이전트가 시작할 때 함께 띄우는 도구 서버예요. 켜 둔 서버는 어느 폴더의 작업에든 넘겨요. Pado의 코드 해도는 늘 함께 가요.").text_size(px(12.)))
                    .when(mcp.is_empty(), |v| v.child(ui::muted("등록한 서버가 없어요.")))
                    .children(mcp.into_iter().enumerate().map(|(i, m)| {
                        let (toggle, was_on, gone) = (m.id.clone(), m.enabled, m.id.clone());
                        ui::card()
                            .flex_row()
                            .items_center()
                            .gap(px(9.))
                            .child(ui::dot(if m.enabled { p.ok } else { p.fg4 }))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col()
                                .child(div().font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(m.name.clone()))
                                .child(div().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if m.secrets.is_empty() { m.summary() } else { format!("{} · 비밀값 {}개", m.summary(), m.secrets.len()) })))
                            .child(ui::switch(("native-mcp-switch", i), m.enabled).tooltip(ui::tip(if m.enabled { "켜져 있어요 · 누르면 꺼요" } else { "꺼져 있어요 · 누르면 켜요" })).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    if let Err(e) = w.set_mcp(&toggle, !was_on) {
                                        w.error = e;
                                    }
                                }
                                cx.notify();
                            })))
                            .child(ui::icon_button(("native-mcp-remove", i), "x", 14., false).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.remove_mcp_dialog(&gone, window, cx))))
                    }))
                    .child(div().flex().flex_wrap().gap(px(6.)).child(ui::secondary("native-mcp-add", "MCP 서버 더하기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            w.input = Some(ai::Prompt::default());
                            w.mcp_needs.clear();
                            w.typing = true; w.adding_agent = false;
                            w.naming_skill = false;
                            w.fetching_skill = false;
                            w.packing = false;
                            w.naming_profile = false;
                            w.searching_skill = false;
                            w.searching_mcp = false;
                            w.adding_market = false;
                            w.flow_input = None;
                            w.error.clear();
                        }
                        window.focus(&this.native_input_focus);
                        cx.notify();
                    })))
                    .child(ui::secondary("native-mcp-updates", "업데이트 확인").tooltip(ui::tip("버전을 고정해 등록한 npx·uvx 서버에 새 버전이 있는지 npm과 PyPI에 물어요. 아무것도 바꾸지 않아요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            w.check_mcp_updates();
                        }
                        cx.notify();
                    })))
                    .child(ui::secondary("native-mcp-search", "레지스트리에서 찾기").tooltip(ui::tip("공식 MCP 레지스트리에서 찾아요. 찾은 서버는 등록 줄로 채워 드리고, 등록은 확인 창을 거쳐요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            w.input = Some(ai::Prompt::default());
                            w.mcp_needs.clear();
                            w.typing = true; w.adding_agent = false;
                            w.naming_skill = false;
                            w.fetching_skill = false;
                            w.packing = false;
                            w.naming_profile = false;
                            w.searching_skill = false;
                            w.searching_mcp = true;
                            w.adding_market = false;
                            w.flow_input = None;
                            w.error.clear();
                        }
                        window.focus(&this.native_input_focus);
                        cx.notify();
                    }))))
                    .children(match mcp_updates {
                        McpUpdates::Idle => None,
                        McpUpdates::Checking => Some(ui::card().child(div().text_size(px(12.5)).child("새 버전을 확인하는 중…"))),
                        McpUpdates::Found(list, note) => Some(ui::card()
                            .gap(px(7.))
                            .child(div().flex().items_center().gap(px(8.))
                                .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).line_height(px(19.)).child(note))
                                .child(ui::secondary("native-mcp-updates-close", "닫기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        w.mcp_updates = McpUpdates::Idle;
                                    }
                                    cx.notify();
                                }))))
                            .children(list.into_iter().enumerate().map(|(i, u)| {
                                let (id, to) = (u.id.clone(), u.to.clone());
                                div().flex().items_center().gap(px(8.)).pt(px(7.)).border_t_1().border_color(c(p.line))
                                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                        .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(u.name.clone()))
                                        .child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(format!("{} · {} → {}", u.package, u.from, u.to))))
                                    .child(ui::secondary(("native-mcp-update", i), "새 버전으로").tooltip(ui::tip("확인 창에 새 명령이 나와요. 승인해야 바뀌어요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.mcp_update_dialog(&id, &to, window, cx))))
                            }))),
                    })
                    .when(!mcp_needs.is_empty(), |v| v.child(ui::card().gap(px(5.)).border_color(c(p.warn_line))
                        .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child("아래 칸의 줄에 더 적어야 하는 것"))
                        .children(mcp_needs.into_iter().map(|line| div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.fg2)).child(line)))))
                    .child(ui::muted("켜고 끈 것은 다음에 시작하는 에이전트부터 적용돼요. 변수는 명령 뒤에 \" || 이름=값\"으로 붙이고, 토큰 같은 비밀값은 \" || secret 이름=값\"으로 적어요. 비밀값은 목록이 아니라 Windows 자격 증명 관리자에 두고, 에이전트를 시작할 때만 읽어요.").text_size(px(12.)))
                    .child(ui::section("스킬 · 역할 · 흐름"))
                    .child(ui::muted("에이전트가 따를 절차를 Pado에 두고 고쳐요. 저장할 때마다 이전 내용을 버전으로 남겨요(20개까지). \"에이전트에게 보이기\"를 켜면 에이전트들의 스킬 폴더에 사본을 둬요.").text_size(px(12.)))
                    .when(library.is_empty(), |v| v.child(ui::muted("라이브러리가 비어 있어요.")))
                    .children(library.into_iter().enumerate().map(|(i, m)| {
                        let (open, off, on, back, gone) = (library_at.as_ref().map(|d| d.join(&m.name).join("SKILL.md")), m.name.clone(), m.name.clone(), m.name.clone(), m.name.clone());
                        let (versus, newer, from_outside) = (m.name.clone(), m.name.clone(), m.source.is_some());
                        let (flow, runs, script) = (m.kind == "flow" && m.files.iter().any(|f| f == "flow.js"), m.name.clone(), library_at.as_ref().map(|d| d.join(&m.name).join("flow.js")));
                        let (pick, picked) = (m.name.clone(), pack_picked.contains(&m.name));
                        ui::card()
                            .gap(px(7.))
                            .child(div().flex().items_center().gap(px(8.))
                                .child(ui::dot(if m.changed_outside { p.warn } else if m.exported { p.ok } else { p.fg4 }))
                                .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(m.name.clone()))
                                .child(ui::pill(match m.kind.as_str() { "role" => "역할", "flow" => "흐름", _ => "스킬" }, p.fg2))
                                .when(m.versions > 0, |v| v.child(div().flex_none().text_size(px(11.5)).text_color(c(p.fg3)).child(format!("이전 버전 {}", m.versions)))))
                            .when(!m.description.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.fg2)).max_h(px(36.)).overflow_hidden().child(m.description.chars().take(300).collect::<String>())))
                            .when_some(m.source.clone(), |v, source| v.child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(format!("가져온 곳: {source}"))))
                            .when(m.changed_outside, |v| v.child(div().text_size(px(12.)).text_color(c(p.warn)).child("에이전트 폴더의 사본이 Pado 바깥에서 고쳐졌어요.")))
                            .child(div().flex().items_center().gap(px(8.))
                                .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child("에이전트에게 보이기"))
                                .child(ui::segmented()
                                    .child(ui::segment(("native-skill-off", i), "끔", !m.exported).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.export_skill(&off, false, window, cx))))
                                    .child(ui::segment(("native-skill-on", i), "켬", m.exported).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.export_skill(&on, true, window, cx))))))
                            .when(packing, |v| v.child(div().flex().items_center().gap(px(8.))
                                .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child("팩에 넣기"))
                                .child(ui::segmented()
                                    .child(ui::segment(("native-pack-out", i), "빼기", !picked).on_mouse_down(MouseButton::Left, cx.listener({
                                        let pick = pick.clone();
                                        move |this, _, _, cx| {
                                            if let Some(w) = this.workspace.as_mut() {
                                                w.pack_picked.retain(|n| *n != pick);
                                            }
                                            cx.notify();
                                        }
                                    })))
                                    .child(ui::segment(("native-pack-in", i), "넣기", picked).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            if !w.pack_picked.contains(&pick) {
                                                w.pack_picked.push(pick.clone());
                                            }
                                        }
                                        cx.notify();
                                    }))))))
                            .child(div().flex().flex_wrap().items_center().gap(px(6.))
                                .child(ui::ghost(("native-skill-open", i), "열기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                    if let Some(path) = open.clone() {
                                        this.load(path, cx);
                                        window.focus(&this.focus);
                                    }
                                    cx.notify();
                                })))
                                .when(m.versions > 0, |v| v.child(ui::ghost(("native-skill-back", i), "직전 버전으로").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        if let Err(e) = w.rollback_skill(&back) {
                                            w.error = e;
                                        }
                                    }
                                    cx.notify();
                                }))))
                                .when(flow, |v| v
                                    .child(ui::ghost(("native-flow-open", i), "flow.js 열기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                        if let Some(path) = script.clone() {
                                            this.load(path, cx);
                                            window.focus(&this.focus);
                                        }
                                        cx.notify();
                                    })))
                                    .child(ui::secondary(("native-flow-run", i), "실행").tooltip(ui::tip("지금 보는 작업의 브라우저에서 에이전트 없이 돌려요. 위험한 단계는 관문이 물어요")).on_mouse_down(MouseButton::Left, cx.listener({ let runs = runs.clone(); move |this, _, window, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            let mut line = ai::Prompt::default();
                                            let (first, secrets) = w.flow_input_line(&runs);
                                            line.replace(None, &first, None, false);
                                            w.flow_secrets = secrets;
                                            w.input = Some(line);
                                            w.typing = true; w.adding_agent = false;
                                            (w.naming_skill, w.fetching_skill, w.packing, w.naming_profile, w.searching_skill, w.searching_mcp, w.adding_market) = (false, false, false, false, false, false, false);
                                            w.flow_input = Some(runs.clone());
                                            w.flow_unwatched = false;
                                            w.error.clear();
                                        }
                                        window.focus(&this.native_input_focus);
                                        cx.notify();
                                    } })))
                                    .child(ui::ghost(("native-flow-run-light", i), "보지 않고 실행").tooltip(ui::tip("창 없는 가벼운 브라우저에서 돌려요. 로그인이 없고 이미지를 받지 않아요. 끝나면 닫혀요. 위험한 단계는 관문이 물어요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            let mut line = ai::Prompt::default();
                                            let (first, secrets) = w.flow_input_line(&runs);
                                            line.replace(None, &first, None, false);
                                            w.flow_secrets = secrets;
                                            w.input = Some(line);
                                            w.typing = true; w.adding_agent = false;
                                            (w.naming_skill, w.fetching_skill, w.packing, w.naming_profile, w.searching_skill, w.searching_mcp, w.adding_market) = (false, false, false, false, false, false, false);
                                            w.flow_input = Some(runs.clone());
                                            w.flow_unwatched = true;
                                            w.error.clear();
                                        }
                                        window.focus(&this.native_input_focus);
                                        cx.notify();
                                    }))))
                                .when(m.versions > 0, |v| v.child(ui::ghost(("native-skill-versus", i), "버전 비교").tooltip(ui::tip("이전 버전에서 지금까지 바뀐 것을 봐요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        if let Err(e) = w.compare_skill(&versus, None) {
                                            w.error = e;
                                        }
                                    }
                                    cx.notify();
                                }))))
                                .when(from_outside, |v| v.child(ui::ghost(("native-skill-newer", i), "업데이트 확인").tooltip(ui::tip("가져온 저장소에 새 내용이 있는지 봐요. 있으면 검사해서 보여 드리고, 확인하기 전에는 바꾸지 않아요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        if let Err(e) = w.check_skill_update(&newer) {
                                            w.error = e;
                                        }
                                    }
                                    cx.notify();
                                }))))
                                .child(div().flex_1())
                                .child(ui::icon_button(("native-skill-remove", i), "x", 14., false).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.delete_skill_dialog(&gone, window, cx)))))
                    }))
                    .child(div().flex().flex_wrap().gap(px(6.))
                        .child(ui::secondary("native-skill-add", "새 스킬").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.input = Some(ai::Prompt::default());
                                w.typing = true; w.adding_agent = false;
                                w.naming_skill = true;
                                w.naming_role = false;
                                w.naming_flow = false;
                                w.recording_flow = false;
                                w.fetching_skill = false;
                                w.packing = false;
                                w.naming_profile = false;
                                w.searching_skill = false;
                                w.searching_mcp = false;
                                w.adding_market = false;
                                w.flow_input = None;
                                w.error.clear();
                            }
                            window.focus(&this.native_input_focus);
                            cx.notify();
                        })))
                        .child(ui::secondary("native-role-add", "새 역할").tooltip(ui::tip("에이전트에게 맡길 역할을 적어 둬요. 세션 프로필에서 골라 써요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.input = Some(ai::Prompt::default());
                                w.typing = true; w.adding_agent = false;
                                w.naming_skill = true;
                                w.naming_role = true;
                                w.naming_flow = false;
                                w.recording_flow = false;
                                w.fetching_skill = false;
                                w.packing = false;
                                w.naming_profile = false;
                                w.searching_skill = false;
                                w.searching_mcp = false;
                                w.adding_market = false;
                                w.flow_input = None;
                                w.error.clear();
                            }
                            window.focus(&this.native_input_focus);
                            cx.notify();
                        })))
                        .child(ui::secondary("native-flow-add", "새 흐름").tooltip(ui::tip("브라우저에서 할 일을 flow.js로 적어 두고, 에이전트 없이 돌려요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.input = Some(ai::Prompt::default());
                                w.typing = true; w.adding_agent = false;
                                w.naming_skill = true;
                                w.naming_role = false;
                                w.naming_flow = true;
                                w.recording_flow = false;
                                w.fetching_skill = false;
                                w.packing = false;
                                w.naming_profile = false;
                                w.searching_skill = false;
                                w.searching_mcp = false;
                                w.adding_market = false;
                                w.flow_input = None;
                                w.error.clear();
                            }
                            window.focus(&this.native_input_focus);
                            cx.notify();
                        })))
                        .child(ui::secondary("native-flow-record", "작업 동작을 흐름으로").tooltip(ui::tip("지금 보는 작업에서 에이전트가 브라우저로 한 동작을 flow.js 초안으로 저장해요. 비밀 칸에 넣은 값은 남기지 않아요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.input = Some(ai::Prompt::default());
                                w.typing = true; w.adding_agent = false;
                                w.naming_skill = true;
                                w.naming_role = false;
                                w.naming_flow = true;
                                w.recording_flow = true;
                                w.fetching_skill = false;
                                w.packing = false;
                                w.naming_profile = false;
                                w.searching_skill = false;
                                w.searching_mcp = false;
                                w.adding_market = false;
                                w.flow_input = None;
                                w.error.clear();
                            }
                            window.focus(&this.native_input_focus);
                            cx.notify();
                        })))
                        .child(ui::secondary("native-skill-fetch", "GitHub에서 가져오기").tooltip(ui::tip("받아서 검사하고 보여 드려요. 확인하기 전에는 아무것도 저장하지 않아요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.input = Some(ai::Prompt::default());
                                w.typing = true; w.adding_agent = false;
                                w.naming_skill = false;
                                w.fetching_skill = true;
                                w.packing = false;
                                w.naming_profile = false;
                                w.searching_skill = false;
                                w.searching_mcp = false;
                                w.adding_market = false;
                                w.flow_input = None;
                                w.error.clear();
                            }
                            window.focus(&this.native_input_focus);
                            cx.notify();
                        })))
                        .child(ui::secondary("native-skill-search", "찾아보기").tooltip(ui::tip("Pado 추천과, GitHub에서 agent-skills 주제를 단 저장소를 찾아요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.input = Some(ai::Prompt::default());
                                w.typing = true; w.adding_agent = false;
                                w.naming_skill = false;
                                w.fetching_skill = false;
                                w.packing = false;
                                w.naming_profile = false;
                                w.searching_skill = true;
                                w.searching_mcp = false;
                                w.adding_market = false;
                                w.flow_input = None;
                                w.error.clear();
                                w.search_skills("", false);
                            }
                            window.focus(&this.native_input_focus);
                            cx.notify();
                        })))
                        .child(ui::secondary("native-skill-reload", "다시 읽기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.reload_library();
                            }
                            cx.notify();
                        })))
                        .child(ui::secondary("native-skill-pack", if packing { "팩 그만두기" } else { "팩으로 내보내기" }).tooltip(ui::tip("고른 절차를 다른 사람이 설치할 수 있는 폴더로 써요: 문서\\Pado\\packs")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.packing = !w.packing;
                                w.pack_picked.clear();
                                w.naming_skill = false;
                                w.fetching_skill = false;
                                w.naming_profile = false;
                                w.searching_skill = false;
                                w.searching_mcp = false;
                                w.adding_market = false;
                                w.flow_input = None;
                                w.error.clear();
                                w.input = w.packing.then(ai::Prompt::default);
                                w.typing = w.packing;
                            }
                            if this.workspace.as_ref().is_some_and(|w| w.packing) {
                                window.focus(&this.native_input_focus);
                            }
                            cx.notify();
                        }))))
                    .when(packing, |v| v.child(ui::muted(format!("팩에 넣을 절차를 위에서 고르고({}개 골랐어요), 아래에 팩 이름을 적어 Enter를 눌러 주세요. 지금 버전만 들어가고 이전 버전과 출처 표시는 빠져요.", pack_picked.len())).text_size(px(12.))))
                    .when_some(flow_run, |v, run| {
                        let running = run.done.is_none();
                        v.child(ui::card()
                            .gap(px(6.))
                            .child(div().flex().items_center().gap(px(8.))
                                .child(ui::dot(match &run.done { None => p.warn, Some((true, _)) => p.ok, Some((false, _)) => p.err }))
                                .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(format!("흐름 {}{}", run.name, if running { " · 도는 중" } else { "" })))
                                .when(!running, |v| v.child(ui::ghost("native-flow-close", "닫기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        w.flow_run = None;
                                    }
                                    cx.notify();
                                })))))
                            .when(running, |v| v.child(ui::muted("작업의 브라우저 창에서 돌아요. 관문이 물으면 \"대화\"의 그 작업에 카드가 떠요: 거기서 답해야 이어가요.").text_size(px(12.))))
                            .children(run.steps.iter().map(|step| div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.fg2)).child(step.clone())))
                            .when_some(run.done.clone(), |v, (ok, said)| v.child(div().text_size(px(12.5)).line_height(px(19.)).text_color(c(if ok { p.ok } else { p.err })).child(said))))
                    })
                    .when_some(skill_compare, |v, k| {
                        let at = k.versions.iter().position(|n| *n == k.version).unwrap_or(0);
                        let (older, later) = (at.checked_sub(1).map(|i| k.versions[i]), k.versions.get(at + 1).copied());
                        let (name_older, name_later, name_back, version) = (k.name.clone(), k.name.clone(), k.name.clone(), k.version);
                        v.child(ui::card()
                            .gap(px(7.))
                            .child(div().flex().items_center().gap(px(8.))
                                .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(format!("{}: 버전 {} → 지금", k.name, k.version)))
                                .child(div().flex_none().text_size(px(11.5)).text_color(c(p.fg3)).child(format!("{}개 가운데 {}번째", k.versions.len(), at + 1))))
                            .child(if k.diff.is_empty() { ui::muted("이 버전과 지금 내용이 같아요.").text_size(px(12.)) } else { diff_block(&k.diff) })
                            .child(div().flex().flex_wrap().items_center().gap(px(6.))
                                .when_some(older, |v, n| v.child(ui::ghost("native-compare-older", "더 이전").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        if let Err(e) = w.compare_skill(&name_older, Some(n)) {
                                            w.error = e;
                                        }
                                    }
                                    cx.notify();
                                }))))
                                .when_some(later, |v, n| v.child(ui::ghost("native-compare-later", "더 최근").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        if let Err(e) = w.compare_skill(&name_later, Some(n)) {
                                            w.error = e;
                                        }
                                    }
                                    cx.notify();
                                }))))
                                .child(ui::secondary("native-compare-back", "이 버전으로 되돌리기").tooltip(ui::tip("지금 내용은 새 버전으로 남아요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        if let Err(e) = w.rollback_skill_to(&name_back, version) {
                                            w.error = e;
                                        }
                                    }
                                    cx.notify();
                                })))
                                .child(ui::ghost("native-compare-close", "닫기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        w.skill_compare = None;
                                    }
                                    cx.notify();
                                })))))
                    })
                    .when(!skill_note.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.ok)).child(skill_note)))
                    .child(ui::muted("\"작업 동작을 흐름으로\"는 지금 보는 작업에서 에이전트나 흐름이 브라우저로 한 동작(허락된 것만)을 초안으로 옮겨요.").text_size(px(12.))))
                    .when(agents_tab == 3, |v| v
                        .child(div().id("native-ext-search").h(px(36.)).flex_none().flex().items_center().gap(px(8.)).px(px(12.)).rounded(px(8.)).border_1().border_color(c(p.line)).bg(c(p.sunken)).text_color(c(p.fg3))
                            .hover(move |s| s.border_color(c(p.line_strong)).text_color(c(p.fg2)))
                            .active(move |s| s.bg(c(p.panel)))
                            .cursor(CursorStyle::PointingHand)
                            .child(ui::icon("search", 14., p.fg3))
                            .child(div().flex_1().min_w(px(0.)).child("MCP · GitHub Skill · 플러그인 검색"))
                            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.input = Some(ai::Prompt::default());
                                    w.mcp_needs.clear();
                                    w.typing = true; w.adding_agent = false;
                                    (w.naming_skill, w.fetching_skill, w.packing, w.naming_profile, w.adding_market) = (false, false, false, false, false);
                                    w.searching_skill = true;
                                    w.searching_mcp = true;
                                    w.flow_input = None;
                                    w.error.clear();
                                }
                                window.focus(&this.native_input_focus);
                                cx.notify();
                            })))
                        .child(ui::segmented()
                            .child(ui::segment("native-ext-all", "전체", ext_kind == 0).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.ext_kind = 0; } cx.notify(); })))
                            .child(ui::segment("native-ext-mcp", "MCP 레지스트리", ext_kind == 2).tooltip(ui::tip("공식 MCP 레지스트리와 플러그인이 가진 MCP 서버를 봐요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.ext_kind = 2; } cx.notify(); })))
                            .child(ui::segment("native-ext-skill", "GitHub · Skill · 플러그인", ext_kind == 1).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.ext_kind = 1; } cx.notify(); }))))
                        .child(ui::card().gap(px(8.))
                            .child(div().flex().items_center().justify_between().gap(px(8.))
                                .child(div().font_weight(FontWeight::SEMIBOLD).child("GitHub · 마켓플레이스 출처"))
                                .child(div().flex().items_center().gap(px(6.))
                                    .child(ui::secondary("native-market-read", "출처의 스킬·플러그인 보기").tooltip(ui::tip("등록된 GitHub 출처마다 marketplace.json을 읽어 모두 보여줘요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            w.search_skills("", true);
                                        }
                                        cx.notify();
                                    })))
                                    .child(ui::secondary("native-market-add", "출처 더하기").tooltip(ui::tip("marketplace.json이 있는 GitHub 저장소를 출처로 더해요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            w.input = Some(ai::Prompt::default());
                                            w.typing = true; w.adding_agent = false;
                                            (w.naming_skill, w.fetching_skill, w.packing, w.naming_profile, w.searching_skill, w.searching_mcp) = (false, false, false, false, false, false);
                                            w.adding_market = true;
                                            w.flow_input = None;
                                            w.error.clear();
                                        }
                                        window.focus(&this.native_input_focus);
                                        cx.notify();
                                    })))))
                            .child(div().flex().flex_wrap().items_center().gap(px(5.))
                                .children(markets.iter().enumerate().map(|(i, repo)| {
                                    let gone = repo.clone();
                                    div().flex().items_center().gap(px(2.)).pl(px(8.)).rounded(px(999.)).border_1().border_color(c(p.line)).text_size(px(11.5)).text_color(c(p.fg2))
                                        .child(repo.clone())
                                        .child(ui::icon_button(("native-market-remove", i), "x", 12., false).tooltip(ui::tip("이 출처를 빼요. 가져온 스킬은 그대로예요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                            if let Some(w) = this.workspace.as_mut() {
                                                w.remove_market(&gone);
                                            }
                                            cx.notify();
                                        })))
                                })))
                            .child(ui::muted("위 검색창에 키워드나 GitHub 주소를 입력하면 공식 MCP 레지스트리, 마켓플레이스 플러그인, GitHub 저장소를 함께 찾아 검사한 뒤 등록할 수 있어요.").text_size(px(12.))))
                        .when(ext_kind != 1, |v| v
                        .children(match mcp_search {
                            McpSearch::Idle => None,
                            McpSearch::Loading(text) => Some(ui::card().child(div().flex().items_center().gap(px(8.))
                                .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).child(text))
                                .child(ui::ghost("native-mcp-search-drop", "그만두기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        w.drop_mcp_search();
                                    }
                                    cx.notify();
                                }))))),
                            McpSearch::Found(found) => Some(ui::card()
                                .gap(px(9.))
                                .child(div().flex().items_center().gap(px(8.))
                                    .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).child(if found.is_empty() { "찾은 MCP 서버가 없어요.".to_string() } else { format!("찾은 MCP 서버 {}개", found.len()) }))
                                    .child(ui::ghost("native-mcp-search-drop", "닫기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            w.drop_mcp_search();
                                        }
                                        cx.notify();
                                    }))))
                                .child(ui::muted("마켓플레이스 플러그인이 가진 서버와 공식 MCP 레지스트리 목록이에요. \"등록 줄 채우기\"를 누르면 아래 칸에 명령이 채워지고, Enter 후 확인 창에서 승인해야 등록돼요.").text_size(px(12.)))
                                .children(found.into_iter().enumerate().map(|(i, offer)| {
                                    let (title, about, id) = (offer.title.clone(), offer.about.clone(), [offer.id.clone(), offer.version.clone()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · "));
                                    let (line, needs) = (offer.line.clone(), crate::workspace::Workspace::needs_lines(&offer.needs));
                                    let why = line.clone().err().unwrap_or_default();
                                    div().flex().flex_col().gap(px(3.)).pt(px(7.)).border_t_1().border_color(c(p.line))
                                        .child(div().flex().items_center().gap(px(8.))
                                            .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(title))
                                            .when_some(line.ok(), |v, line| v.child(ui::secondary(("native-mcp-offer", i), "등록 줄 채우기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                                if let Some(w) = this.workspace.as_mut() {
                                                    let mut input = ai::Prompt::default();
                                                    input.replace(None, &line, None, false);
                                                    w.input = Some(input);
                                                    w.typing = true; w.adding_agent = false;
                                                    (w.naming_skill, w.fetching_skill, w.packing, w.naming_profile, w.searching_skill, w.searching_mcp) = (false, false, false, false, false, false);
                                                    w.mcp_needs = needs.clone();
                                                    w.error.clear();
                                                }
                                                window.focus(&this.native_input_focus);
                                                cx.notify();
                                            })))))
                                        .child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(id))
                                        .when(!about.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).max_h(px(36.)).overflow_hidden().text_color(c(p.fg2)).child(about)))
                                        .when(!why.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.warn)).child(why)))
                                }))),
                        }))
                        .when(ext_kind != 2 || matches!(skill_stage, SkillStage::Review(_)), |v| v
                        .children(match skill_stage {
                            SkillStage::Idle | SkillStage::Done(_) => None,
                            SkillStage::Loading(text) => Some(ui::card()
                                .child(div().flex().items_center().gap(px(8.))
                                    .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).child(text))
                                    .child(ui::ghost("native-skill-drop", "그만두기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            w.drop_skill();
                                        }
                                        cx.notify();
                                    }))))),
                            SkillStage::Results(found) => Some(ui::card()
                                .gap(px(9.))
                                .child(div().flex().items_center().gap(px(8.))
                                    .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).child(if found.is_empty() { "찾은 Skill · 플러그인이 없어요.".to_string() } else { format!("찾은 Skill · 플러그인 {}개", found.len()) }))
                                    .child(ui::ghost("native-skill-drop", "닫기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            w.drop_skill();
                                        }
                                        cx.notify();
                                    }))))
                                .child(ui::muted("Pado 추천, 마켓플레이스 출처, GitHub agent-skills 저장소예요. 받아서 자동 검사한 뒤 확인해야 저장됩니다.").text_size(px(12.)))
                                .children(found.into_iter().enumerate().map(|(i, hit)| {
                                    let about = [hit.from.clone(), hit.stars.map(|n| format!("★ {n}")).unwrap_or_default(), hit.license.clone().unwrap_or_default(), if hit.repo != hit.from { hit.repo.clone() } else { String::new() }].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
                                    let (title, text, pick) = (hit.title.clone(), hit.about.clone(), hit.dir.is_some());
                                    div().flex().flex_col().gap(px(3.)).pt(px(7.)).border_t_1().border_color(c(p.line))
                                        .child(div().flex().items_center().gap(px(8.))
                                            .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(title))
                                            .child(ui::secondary(("native-skill-hit", i), if pick { "받아서 검사" } else { "스킬 보기" }).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                                if let Some(w) = this.workspace.as_mut() {
                                                    if let Err(e) = w.open_hit(hit.clone()) {
                                                        w.error = e;
                                                    }
                                                }
                                                cx.notify();
                                            }))))
                                        .when(!about.is_empty(), |v| v.child(div().text_size(px(11.5)).text_color(c(p.fg3)).child(about)))
                                        .when(!text.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).max_h(px(36.)).overflow_hidden().text_color(c(p.fg2)).child(text)))
                                }))),
                            SkillStage::Choose(found) => {
                                let more = found.len().saturating_sub(30);
                                Some(ui::card()
                                    .gap(px(7.))
                                    .child(div().flex().items_center().gap(px(8.))
                                        .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).child(format!("스킬 {}개를 찾았어요. 어느 것을 볼까요?", found.len())))
                                        .child(ui::ghost("native-skill-drop", "그만두기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                            if let Some(w) = this.workspace.as_mut() {
                                                w.drop_skill();
                                            }
                                            cx.notify();
                                        }))))
                                    .children(found.into_iter().take(30).enumerate().map(|(i, f)| {
                                        let (name, dir) = (f.name.clone(), f.dir.clone());
                                        div().flex().items_center().gap(px(8.))
                                            .child(div().flex_none().text_size(px(12.5)).child(name))
                                            .child(div().flex_1().min_w(px(0.)).text_size(px(11.5)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(dir))
                                            .child(ui::secondary(("native-skill-pick", i), "받아서 검사").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                                if let Some(w) = this.workspace.as_mut() {
                                                    w.review_skill(f.clone());
                                                }
                                                cx.notify();
                                            })))
                                    }))
                                    .when(more > 0, |v| v.child(ui::muted(format!("{more}개가 더 있어요. 스킬 폴더의 주소를 넣으면 바로 그것을 봐요.")).text_size(px(12.)))))
                            }
                            SkillStage::Review(k) => {
                                let size: usize = k.files.iter().map(|(_, b)| b.len()).sum();
                                let danger = k.checks.iter().any(|x| x.level == "danger");
                                let exists = library_names.contains(&k.name);
                                let names: Vec<&str> = k.files.iter().map(|(path, _)| path.as_str()).collect();
                                let listed = if names.len() > 12 { format!("{} 외 {}개", names[..12].join(", "), names.len() - 12) } else { names.join(", ") };
                                let total = k.skill_md.lines().count();
                                let shown: String = k.skill_md.lines().take(200).collect::<Vec<_>>().join("\n").chars().take(12_000).collect();
                                let cut = total > 200 || shown.chars().count() >= 12_000;
                                Some(ui::card()
                                    .gap(px(7.))
                                    .child(div().flex().items_center().gap(px(8.))
                                        .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(format!("가져오기 전에 확인: {}", k.name)))
                                        .child(ui::pill(k.license.clone().map_or("라이선스 없음".to_string(), |l| l.chars().take(24).collect()), p.fg2)))
                                    .child(ui::muted("자동 검사는 흔한 위험 신호만 찾아요. 아래 내용도 직접 읽어 보세요. 가져오기 전에는 아무것도 저장하지 않아요.").text_size(px(12.)))
                                    .when(!k.description.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.fg2)).child(k.description.chars().take(400).collect::<String>())))
                                    .child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(format!("{} · 파일 {}개 · {}", k.source, k.files.len(), if size < 1024 { format!("{size}B") } else { format!("{:.1}KB", size as f64 / 1024.) })))
                                    .children(k.checks.iter().map(|x| {
                                        let color = match x.level.as_str() { "danger" => p.err, "warn" => p.warn, "ok" => p.ok, _ => p.fg3 };
                                        div().flex().items_start().gap(px(7.))
                                            .child(div().pt(px(6.)).child(ui::dot(color)))
                                            .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).line_height(px(18.)).text_color(c(if x.level == "danger" { p.err } else { p.fg })).child(x.text.clone()))
                                    }))
                                    .when(exists, |v| v.child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.warn)).child(if skill_diff.is_empty() { "같은 이름의 절차가 라이브러리에 있고, 내용이 지금과 같아요." } else { "같은 이름의 절차가 라이브러리에 있어요. 가져오면 아래처럼 바뀌고, 지금 내용은 이전 버전으로 남아요." })))
                                    .when(exists && !skill_diff.is_empty(), |v| v.child(diff_block(&skill_diff)))
                                    .child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(format!("파일: {listed}")))
                                    .child(div().px(px(9.)).py(px(7.)).rounded(px(6.)).border_1().border_color(c(p.line)).bg(c(p.raised)).font(font(ui::MONO)).text_size(px(11.)).line_height(px(16.)).text_color(c(p.fg2)).child(shown))
                                    .when(cut, |v| v.child(ui::muted(format!("SKILL.md는 모두 {total}줄이에요. 여기에는 앞부분만 보여요.")).text_size(px(12.))))
                                    .child(div().flex().items_center().gap(px(6.))
                                        .child((if danger { ui::destructive("native-skill-import", "위험 신호가 있지만 가져오기") } else { ui::primary("native-skill-import", "라이브러리로 가져오기") }).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                            if let Some(w) = this.workspace.as_mut() {
                                                if let Err(e) = w.import_skill() {
                                                    w.error = e;
                                                }
                                            }
                                            cx.notify();
                                        })))
                                        .child(ui::ghost("native-skill-drop", "그만두기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                            if let Some(w) = this.workspace.as_mut() {
                                                w.drop_skill();
                                            }
                                            cx.notify();
                                        })))))
                            }
                        })))
            })
            .when(view == View::Tasks, |v| {
                v.when(busy, |v| v.child(
                    div().flex().items_center().gap(px(8.))
                        .child(ui::destructive("native-stop", "멈추기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.stop();
                            }
                            cx.notify();
                        }))),
                ))
                .when(chat_options, |v| v.child(div().flex().gap(px(6.)).items_center()
                    .child(ui::secondary("native-profile", format!("새 작업 프로필: {profile_label}")).tooltip(ui::tip("누르면 다음 프로필 · 프로필의 작업 방식이 위 설정보다 우선해요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { if let Err(e) = w.cycle_profile(None) { w.error = e; } } cx.notify(); })))
                    .child(ui::ghost("native-profile-reload", "목록 다시 읽기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.refresh_profiles(); } cx.notify(); }))))
                .when(profile_label != "없음", |v| v.child(ui::muted("프로필의 모델·작업 방식·역할·환경 변수대로 새 작업을 시작해요. 프로필은 에이전트 연결 화면에서 만들고 고쳐요."))))
                .when(leftovers > 0, |v| v.child(ui::card().gap(px(7.)).border_color(c(p.warn_line))
                    .child(div().text_size(px(12.5)).line_height(px(19.)).child(format!("지난 실행이 남긴 복사본 {leftovers}개에 가져오지 않은 변경이 있어요. 맡았던 작업은 남아 있지 않아요.")))
                    .child(div().flex().items_center().gap(px(6.))
                        .child(ui::secondary("native-leftovers-keep", "원래 폴더로 가져오기").tooltip(ui::tip("변경을 열린 폴더에 커밋 없이 가져오고 복사본을 지워요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = w.settle_leftovers(true) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        })))
                        .child(ui::destructive("native-leftovers-drop", "버리기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.drop_leftovers_dialog(window, cx)))))))
                .when(leftovers == 0 && !leftover_note.is_empty(), |v| v.child(div().text_size(px(12.)).text_color(c(p.fg3)).child(leftover_note.clone())))
                .when(chat_options, |v| v.child(div().flex().items_center().gap(px(10.))
                    .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child("브라우저 도구"))
                    .child(ui::segmented()
                        .child(ui::segment("native-browser-off", "끔", !browser_tool).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.browser = false; } cx.notify(); })))
                        .child(ui::segment("native-browser-on", "켬", browser_tool).tooltip(ui::tip("다음에 시작하는 차례부터 에이전트가 브라우저를 쓸 수 있어요 · 위험한 동작은 관문이 붙잡고 물어요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.browser = true; } cx.notify(); })))))
                .when(chat_options, |v| v.child(div().flex().items_center().gap(px(10.))
                    .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child("데스크톱 도구"))
                    .when(!desktop_ready, |v| v.child(ui::secondary("native-desktop-fetch", if desktop_fetching { "받는 중…" } else { "받기" }).tooltip(ui::tip("에이전트가 자기 커서로 데스크톱 앱을 다루는 도구(Cua-Driver)를 받아요 · 받기 전에 물어요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.fetch_desktop_dialog(window, cx)))))
                    .when(desktop_ready, |v| v.child(ui::segmented()
                        .child(ui::segment("native-desktop-off", "끔", !desktop_tool).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.desktop = false; } cx.notify(); })))
                        .child(ui::segment("native-desktop-on", "켬", desktop_tool).tooltip(ui::tip("다음 차례부터 에이전트가 자기 커서로 데스크톱 앱을 다뤄요(Cua-Driver) · 내 마우스와 키보드는 그대로예요 · 위험한 동작은 관문이 물어요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if pado_core::desktop::driver(&*w.host).is_some() {
                                    w.desktop = true;
                                } else {
                                    w.error = crate::workspace::DESKTOP_MISSING.into();
                                }
                            }
                            cx.notify();
                        })))))))
                .when(copy_ok, |v| v.child(div().flex().items_center().gap(px(10.))
                    .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child("새 작업이 일하는 곳"))
                    .child(ui::segmented()
                        .child(ui::segment("native-place-folder", "열린 폴더", !copy_new).tooltip(ui::tip("열린 폴더의 파일을 바로 고쳐요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.copy_new = false; } cx.notify(); })))
                        .child(ui::segment("native-place-copy", "따로 복사본", copy_new).tooltip(ui::tip("최근 커밋에서 만든 복사본에서 일하고, 끝나면 가져와요 · 여러 작업을 동시에 돌려도 서로 건드리지 않아요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.copy_new = true; } cx.notify(); })))))))
                .when(!tasks.is_empty(), |v| v.child(div().flex().items_center().gap(px(10.))
                    .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child(format!("세션 {}개", tasks.len())))
                    .child(ui::segmented()
                        .child(ui::segment("native-view-talk", "대화", !overview).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.overview = false; } cx.notify(); })))
                        .child(ui::segment("native-view-all", "모아 보기", overview).tooltip(ui::tip("모든 세션을 카드로 보고, 고른 세션이나 @번호로 한 번에 말해요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.overview = true; } cx.notify(); }))))))
                .when(overview && cards.is_empty(), |v| v.child(ui::muted("아직 세션이 없어요. 아래에 적으면 새 작업으로 시작하지 않아요: \"대화\"에서 새 작업을 시작해 주세요.")))
                .when(overview, |v| v.children(cards.into_iter().enumerate().map(|(i, card)| {
                    let (pick, open, stop, clear) = (card.id.clone(), card.id.clone(), card.id.clone(), card.id.clone());
                    let (dot, status) = match card.status.as_str() {
                        "running" => (p.accent, "일하는 중"),
                        "waiting" => (p.warn, "허락 대기"),
                        "error" => (p.err, "오류"),
                        _ => (p.fg4, "기다림"),
                    };
                    let running = matches!(card.status.as_str(), "running" | "waiting");
                    let meta = [status.to_string(), card.kind.clone(), card.profile.clone(), if card.copy { "따로 복사본".to_string() } else { String::new() }].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
                    ui::card()
                        .id(("native-session", i))
                        .gap(px(5.))
                        .when(card.chosen, |v| v.border_color(c(p.fg4)))
                        .cursor(CursorStyle::PointingHand)
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.choose_session(&pick);
                            }
                            cx.notify();
                        }))
                        .child(div().flex().items_center().gap(px(7.))
                            .child(ui::pill(format!("@{}", card.n), if card.chosen { p.fg } else { p.fg3 }))
                            .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(card.title.clone()))
                            .when(running, |v| v.child(ui::secondary(("native-session-stop", i), "멈추기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.stop_task(&stop);
                                }
                                cx.stop_propagation();
                                cx.notify();
                            }))))
                            .child(ui::secondary(("native-session-open", i), "열기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.selected = Some(open.clone());
                                    w.overview = false;
                                }
                                cx.stop_propagation();
                                cx.notify();
                            }))))
                        .child(div().flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(c(p.fg2)).child(ui::dot(dot)).child(div().flex_1().min_w(px(0.)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(meta)))
                        .when(!card.job.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).max_h(px(18.)).overflow_hidden().text_color(c(p.fg2)).child(format!("맡은 일: {}", card.job))))
                        .child(div().text_size(px(12.)).line_height(px(18.)).max_h(px(36.)).overflow_hidden().text_color(c(if card.now.is_empty() { p.fg4 } else { p.fg })).child(if card.now.is_empty() { "아직 없음".to_string() } else { card.now.clone() }))
                        .child(div().flex().items_center().gap(px(8.)).text_size(px(11.5)).text_color(c(p.fg3))
                            .child(div().flex_1().min_w(px(0.)).child(match card.tokens {
                                Some((input, output, cached)) => format!("입력 {} · 출력 {}{}", crate::workspace::count_text(input), crate::workspace::count_text(output), if cached > 0 { format!(" · 캐시 {}", crate::workspace::count_text(cached)) } else { String::new() }),
                                None => "토큰 정보 없음".to_string(),
                            }))
                            .when(card.queued > 0, |v| v.child(div().flex_none().text_color(c(p.warn)).child(format!("대기 {}", card.queued))).child(ui::secondary(("native-session-clear", i), "비우기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.clear_queue(&clear);
                                }
                                cx.stop_propagation();
                                cx.notify();
                            })))))
                })))
                .when(!tasks.is_empty() && !overview, |v| v.child(self.task_tabs(tasks.clone(), selected, cx)))
                .when_some(comparison.filter(|_| !overview), |v, (current, rows, chosen, can_choose, others)| {
                    let (decide, clear) = (current.clone(), current.clone());
                    v.child(ui::card().gap(px(7.))
                        .child(div().flex().items_center().gap(px(8.))
                            .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(match &chosen { None => "같은 요청을 여러 에이전트에게 줬어요. 결과를 보고 하나를 골라요.".to_string(), Some(id) if *id == current => "이 결과를 골라서 원래 폴더로 가져왔어요.".to_string(), Some(_) => "다른 후보를 골랐어요.".to_string() })))
                        .child(div().flex().flex_wrap().gap(px(6.)).children(rows.iter().enumerate().map(|(i, row)| {
                            let (open, here, picked) = (row.task.clone(), row.task == current, chosen.as_deref() == Some(row.task.as_str()));
                            let about = if picked { "골랐음".to_string() } else { match (row.status.as_str(), row.copy, row.files) { ("running", ..) => "작업 중".to_string(), ("waiting", ..) => "허락 대기".to_string(), ("error", ..) => "오류".to_string(), (_, false, _) => "복사본 없음".to_string(), (_, _, Some(n)) => format!("파일 {n}개"), _ => "세는 중".to_string() } };
                            div().id(("native-candidate", i)).flex().items_center().gap(px(6.)).px(px(9.)).py(px(4.)).rounded(px(ui::RADIUS)).border_1().border_color(c(if here { p.fg4 } else { p.line })).cursor(CursorStyle::PointingHand)
                                .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(format!("후보 {} · {}", i + 1, row.name)))
                                .child(div().text_size(px(12.)).text_color(c(if picked { p.ok } else if row.status == "error" { p.err } else { p.fg3 })).child(about))
                                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.selected = Some(open.clone()); } cx.notify(); }))
                        })))
                        .when_some(score_lines, |v, (said, lines)| v.child(div().flex().flex_col().gap(px(3.)).pt(px(2.)).text_size(px(12.)).line_height(px(18.))
                            .child(div().text_color(c(p.fg3)).child(format!("점수표 · {said}")))
                            .children(lines.into_iter().enumerate().map(|(i, (name, lead, cells))| div().flex().flex_wrap().gap_x(px(10.))
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("후보 {} · {name}{}", i + 1, if lead { " · 앞섬" } else { "" })))
                                .children(cells.into_iter().map(|(text, best)| div().text_color(c(if best { p.fg } else { p.fg3 })).when(best, |v| v.font_weight(FontWeight::SEMIBOLD)).child(text)))))
                            .child(div().text_color(c(p.fg4)).child("굵은 칸은 그 항목에서 가장 나은 후보예요. '앞섬'은 테스트, 위험 신호, 교차 검토만 보고 정해요. 테스트는 설정에서 명령을 확인해 뒀을 때 차례마다 돌려요."))))
                        .when(can_choose || others > 0, |v| v.child(div().flex().items_center().gap(px(6.))
                            .when(can_choose, |v| v.child(ui::secondary("native-candidate-choose", "이 결과로 결정").tooltip(ui::tip("이 후보의 변경을 열린 폴더에 커밋 없이 가져와요. 다른 후보의 복사본은 그대로 두고, 지울지는 따로 물어요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    if let Err(e) = w.choose_candidate(&decide) {
                                        w.error = e;
                                    }
                                }
                                cx.notify();
                            }))))
                            .when(others > 0, |v| v.child(ui::secondary("native-candidate-clear", format!("다른 후보의 복사본 {others}개 지우기")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.drop_candidates_dialog(&clear, window, cx))))))))
                })
                .when_some(copy.filter(|_| !overview), |v, (id, state, said, problem)| {
                    let (bring, gone) = (id.clone(), id);
                    v.child(ui::card().gap(px(7.))
                        .child(div().flex().items_center().gap(px(8.))
                            .child(ui::icon("git-compare-arrows", 14., p.fg3))
                            .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).child(match state.as_str() {
                                "removed" => "복사본을 지웠어요. 대화는 그대로 볼 수 있어요.",
                                "new" => "시작하면 따로 복사본을 만들어 거기서 일해요.",
                                "applying" => "원래 폴더로 가져오는 중이에요…",
                                "trying" => "가져오기 전에 열린 폴더와 합쳐 테스트를 돌리는 중이에요…",
                                _ => "이 작업은 따로 복사본에서 일해요. 열린 폴더는 가져올 때까지 그대로예요.",
                            })))
                        .when(!said.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(if problem { p.warn } else { p.ok })).child(said)))
                        .when(state == "open", |v| v.child(div().flex().items_center().gap(px(6.))
                            .child(ui::secondary("native-copy-apply", "원래 폴더로 가져오기").tooltip(ui::tip("복사본에서 바뀐 것을 열린 폴더에 커밋 없이 가져와요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    if let Err(e) = w.apply_copy(&bring) {
                                        w.error = e;
                                    }
                                }
                                cx.notify();
                            })))
                            .child(ui::secondary("native-copy-remove", "복사본 지우기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.remove_copy_dialog(&gone, window, cx)))))))
                })
                .when(talk.is_none() && !overview, |v| {
                    v.child(
                        div().py(px(14.)).flex().flex_col().gap(px(4.))
                            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child("무엇을 만들까요?"))

                            .when_some(advised_plain, |v, (who, good, seen)| v.child(div().pt(px(4.)).text_size(px(12.)).text_color(c(p.fg3)).child(format!("이 폴더의 기록으로는 {who}가 한 번에 끝낸 일이 많아요 ({good}/{seen}). 정하는 것은 사용자예요.")))),
                    )
                })
                .when_some(talk.filter(|_| !overview), |v, talk| {
                    v.child(div().pt(px(10.)).border_t_1().border_color(c(p.line)).flex().flex_col().gap(px(10.)).children(talk.into_iter().map(|(user, text)| {
                        if user == crate::workspace::TALK_TOOLS_ROW {
                            // What the agent did with its tools: small and quiet, the newest last.
                            div().flex().flex_col().text_size(px(12.)).line_height(px(18.)).text_color(c(p.fg3)).children(text.lines().map(|l| div().whitespace_nowrap().overflow_hidden().child(l.to_string())))
                        } else if user >= 2 {
                            // A turn check: what Pado saw in the changes, apart from what the agent said.
                            let (line, ink) = match user { 4 => (p.err_line, p.err), 3 => (p.warn_line, p.warn), _ => (p.line, p.fg3) };
                            let mut lines = text.lines().map(String::from).collect::<Vec<_>>().into_iter();
                            div().flex().flex_col().gap(px(2.)).px(px(11.)).py(px(8.)).rounded(px(ui::RADIUS)).border_1().border_color(c(line)).text_size(px(12.)).line_height(px(18.))
                                .children(lines.next().map(|head| div().font_weight(FontWeight::SEMIBOLD).text_color(c(ink)).child(head)))
                                .children(lines.map(|l| div().text_color(c(p.fg2)).child(l)))
                        } else if user == 1 {
                            div().flex().justify_end().child(div().max_w(px(width - 70.)).px(px(12.)).py(px(8.)).rounded(px(12.)).bg(c(p.raised)).border_1().border_color(c(p.line_strong)).child(text))
                        } else {
                            // What the agent said, read as the little Markdown agents write.
                            div().flex().flex_col().gap(px(6.)).text_color(c(theme::blend(p.fg, p.panel, 0.88))).children(crate::md::blocks(&text).into_iter().map(|block| match block {
                                crate::md::Block::Text(text) => div().child(text),
                                crate::md::Block::Heading(text) => div().pt(px(2.)).font_weight(FontWeight::SEMIBOLD).text_color(c(p.fg)).child(text),
                                crate::md::Block::Item(text) => div().flex().gap(px(7.)).child(div().flex_none().text_color(c(p.fg4)).child("•")).child(div().flex_1().min_w(px(0.)).child(text)),
                                crate::md::Block::Code(code, _) => div().px(px(10.)).py(px(7.)).rounded(px(ui::RADIUS)).bg(c(p.raised)).border_1().border_color(c(p.line)).font(font(ui::MONO)).text_size(px(12.)).line_height(px(18.)).text_color(c(p.fg2)).child(code),
                            }))
                        }
                    })))
                })
                .when(retesting && !overview, |v| v.child(div().flex().items_center().gap(px(8.)).text_size(px(12.)).text_color(c(p.fg3)).child(ui::wave(16., 11.)).child("테스트를 다시 돌리는 중이에요…")))
                .when_some(turn_retest.filter(|_| !overview), |v, task| v.child(div().flex().child(ui::secondary("native-turn-retest", "테스트 다시 돌리기").tooltip(ui::tip("확인해 둔 테스트 명령을 이 작업이 일한 자리에서 다시 돌리고, 차례 검사 카드의 결과를 바꿔요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        match w.retest_turn(&task) {
                            Ok(()) => w.error.clear(),
                            Err(e) => w.error = e,
                        }
                    }
                    cx.notify();
                })))))
                .when_some(turn_reviewers.filter(|_| !overview), |v, (task, who)| v.child(div().flex().items_center().flex_wrap().gap(px(6.))
                    .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("이 차례의 변경을 다른 회사 에이전트에게"))
                    .children(who.into_iter().enumerate().map(|(i, reviewer)| {
                        let task = task.clone();
                        ui::secondary(("native-turn-review", i), if reviewer == "codex" { "Codex 검토" } else { "Claude 검토" }).tooltip(ui::tip("변경을 읽기만 하고 봐요. 그 에이전트의 사용량을 한 번 써요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = w.review_turn(&task, reviewer) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        }))
                    }))))
                // Something is happening even when nothing has been said yet.
                .when(working && !overview, |v| v.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(ui::CARD_RADIUS))
                        .bg(c(p.raised))
                        .text_size(px(12.5))
                        .text_color(c(p.fg2))
                        .child(ui::wave(36., 16.))
                        .child(format!("{agent_name}가 일하는 중이에요")),
                ))
            })
            .when(view == View::Board, |v| {
                let todo_count = board.iter().filter(|i| i.status == "todo").count();
                let doing_count = board.iter().filter(|i| i.status == "doing").count();
                let review_count = board.iter().filter(|i| i.status == "review").count();
                let total_count = board.len();
                let filtered_board: Vec<_> = board
                    .iter()
                    .filter(|item| match board_filter {
                        1 => item.status == "todo",
                        2 => item.status == "doing",
                        3 => item.status == "review",
                        4 => item.status == "done",
                        _ => true,
                    })
                    .cloned()
                    .collect();
                let filter_empty = filtered_board.is_empty() && !board.is_empty();
                v.when(board.is_empty(), |v| v.child(ui::muted("끝났는지는 에이전트가 정하지 않아요. 직접 보고 끝내요.")))
                    .when(board_full, |v| v.child(div().text_size(px(12.)).text_color(c(p.warn)).child(if done_count > 0 { "작업판이 200개로 꽉 찼어요. 끝난 일을 정리하면 새 일을 적을 수 있어요." } else { "작업판이 200개로 꽉 찼어요. 정리할 끝난 일이 없으니 기존 일을 먼저 마쳐 주세요." })))
                    .when(done_count > 0, |v| v.child(div().flex().child(ui::secondary("native-clear-done", format!("끝난 일 {done_count}개 정리")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.clear_done_dialog(window, cx))))))
                    .child(div().flex().flex_wrap().items_center().gap(px(6.))
                        .child(ui::segmented()
                            .child(ui::segment("native-board-item", "할 일 적기", !goal_mode).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.goal_mode = false; } cx.notify(); })))
                            .child(ui::segment("native-board-goal", "목표 쪼개기", goal_mode).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                                if let Some(w) = this.workspace.as_mut() { w.goal_mode = true; w.ranging = None; w.returning = None; w.input = Some(ai::Prompt::default()); w.typing = true; w.adding_agent = false; }
                                window.focus(&this.native_input_focus); cx.notify();
                            }))))
                        .child(ui::ghost("native-plan-refresh", "계획 검사").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { if let Err(e) = w.check_plan(None) { w.error = e; } } cx.notify(); })))
                        .when(can_share, |v| v.child(ui::secondary("native-share-out", if share_pending { "나누는 중…" } else { "한꺼번에 나누기" }).tooltip(ui::tip("지금 시작할 수 있는 일을 에이전트들에게 나눠요: 에이전트마다 하나씩, 같은 파일을 건드릴 수 있는 일은 함께 가지 않아요 (한 번에 셋까지). 누구에게 무엇이 갈지 먼저 보여 줘요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { match w.share_out() { Ok(()) => w.error.clear(), Err(e) => w.error = e } } cx.notify(); })))))
                    .when(!board.is_empty(), |v| {
                        v.child(
                            div().flex().items_center().justify_between().flex_wrap().gap(px(6.)).child(
                                ui::segmented()
                                    .child(ui::segment("native-filter-all", format!("전체 {total_count}"), board_filter == 0).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.board_filter = 0; } cx.notify(); })))
                                    .child(ui::segment("native-filter-todo", format!("대기 {todo_count}"), board_filter == 1).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.board_filter = 1; } cx.notify(); })))
                                    .child(ui::segment("native-filter-doing", format!("진행 중 {doing_count}"), board_filter == 2).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.board_filter = 2; } cx.notify(); })))
                                    .child(ui::segment("native-filter-review", format!("확인 필요 {review_count}"), board_filter == 3).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.board_filter = 3; } cx.notify(); })))
                                    .child(ui::segment("native-filter-done", format!("끝남 {done_count}"), board_filter == 4).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.board_filter = 4; } cx.notify(); })))
                            ),
                        )
                    })
                    .when_some(share_view, |v, (given, held)| v.child(ui::card().gap(px(6.))
                        .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(if given.is_empty() { "지금 넘길 수 있는 일이 없어요".to_string() } else { format!("이렇게 {}개를 함께 넘겨요", given.len()) }))
                        .children(given.iter().map(|line| div().text_size(px(12.5)).line_height(px(19.)).child(line.clone())))
                        .when(!held.is_empty(), |v| v.child(div().pt(px(2.)).text_size(px(12.)).text_color(c(p.fg3)).child(format!("기다리는 일 {}개", held.len()))))
                        .children(held.iter().take(8).map(|line| div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.fg3)).child(line.clone())))
                        .when(held.len() > 8, |v| v.child(div().text_size(px(12.)).text_color(c(p.fg4)).child(format!("… 그 밖에 {}개", held.len() - 8))))
                        .child(div().flex().gap(px(6.)).pt(px(2.))
                            .when(!given.is_empty(), |v| v.child(ui::primary("native-share-start", "이대로 넘기기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.error.clear(); if let Err(e) = w.share_start() { w.error = e; } } cx.notify(); }))))
                            .child(ui::ghost("native-share-drop", "그만두기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.share = None; } cx.notify(); }))))))
                    .when(goal_mode, |v| v.child(ui::muted(format!("{}에게 해도 지도를 붙여 읽기 전용으로 계획을 청해요. 만든 일은 '결정했어요'를 눌러야 시작해요.", agent))))
                    .when(planning, |v| v.child(ui::muted("계획을 기다리는 중이에요… 작업 탭에서 대화를 보거나 중지할 수 있어요.")))
                    // An item with no range is one line for all of them, and the rest stop at five cards:
                    // a full board would otherwise bury its items under two hundred warnings.
                    .when(plan_problems.iter().filter(|problem| problem["kind"] == "norange").count() > 0, |v| {
                        let unranged = plan_problems.iter().filter(|problem| problem["kind"] == "norange").count();
                        v.child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.warn)).child(format!("범위가 없는 일 {unranged}개는 다른 일과 겹치는지 알 수 없어요. 카드의 '범위 적기'로 정해요.")))
                    })
                    .when(plan_problems.iter().filter(|problem| problem["kind"] != "norange").count() > 5, |v| {
                        let more = plan_problems.iter().filter(|problem| problem["kind"] != "norange").count() - 5;
                        v.child(ui::muted(format!("계획 문제가 {more}개 더 있어요. 아래 것부터 풀면 이어서 보여요.")).text_size(px(12.)))
                    })
                    .children(plan_problems.into_iter().enumerate().filter(|(_, problem)| problem["kind"] != "norange").take(5).map(|(n, problem)| {
                        div().flex().flex_col().gap(px(6.)).px(px(12.)).py(px(10.)).rounded(px(ui::RADIUS)).border_1().border_color(c(p.warn_line)).bg(c(p.sunken))
                            .child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.warn)).child(problem["text"].as_str().unwrap_or("").to_string()))
                            .when(!problem["contract"].is_null(), |v| v.child(ui::secondary(("native-contract", n), "선언을 먼저 정하는 일 만들기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { if let Err(e) = w.add_contract(n) { w.error = e; } } cx.notify(); }))))
                    }))
                    .when(board.is_empty(), |v| v.child(ui::muted("할 일이 없어요. 아래에 적으면 여기에 쌓여요.").py(px(8.))))
                    // The finished work together: each item was checked alone, with the folder as it was then.
                    .when(finished >= 2, |v| {
                        v.child(
                            div().flex().flex_col().gap(px(6.)).px(px(12.)).py(px(10.)).rounded(px(ui::RADIUS)).border_1().border_color(c(match &together { Some(t) if t.failed || !t.stale.is_empty() => p.warn_line, _ => p.line })).bg(c(p.sunken))
                                .child(div().flex().items_center().gap(px(8.))
                                    .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(format!("끝난 일 {finished}개를 함께 보기")))
                                    .child(if checking { ui::wave(16., 11.).into_any_element() } else { div().into_any_element() })
                                    .child(ui::secondary("native-together", if has_command { "함께 테스트하기" } else { "다시 보기" }).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            w.check_together(has_command);
                                        }
                                        cx.notify();
                                    }))))
                                .child(match &together {
                                    None => ui::muted("일마다 따로 확인했어요. 함께 두었을 때 어긋나는 곳이 있는지 볼 수 있어요.").text_size(px(12.)),
                                    Some(t) => {
                                        let mut lines = vec![];
                                        lines.push(if t.stale.is_empty() { "뒤에 온 일 때문에 확인이 낡은 일은 찾지 못했어요.".to_string() } else { format!("확인이 낡은 일 {}개: 아래 카드의 '먼저 볼 곳'에 적었어요.", t.stale.len()) });
                                        if !t.tests.is_empty() {
                                            lines.push(format!("지금 폴더 그대로: {}", t.tests));
                                            if t.mixed > 0 {
                                                lines.push(format!("진행 중인 일 {}개의 변경도 섞여 있었어요.", t.mixed));
                                            }
                                        } else if !has_command {
                                            lines.push("확인한 테스트 명령이 없어서 테스트는 돌리지 않았어요.".to_string());
                                        }
                                        div().text_size(px(12.)).line_height(px(18.)).text_color(c(if t.failed { p.warn } else { p.fg2 })).child(lines.join(" "))
                                    }
                                })
                                .when_some(together.as_ref().filter(|t| !t.output.is_empty()), |v, t| v.child(div().font(font(ui::MONO)).text_size(px(11.)).line_height(px(16.)).text_color(c(p.fg3)).child(t.output.clone()))),
                        )
                    })
                    // Whether looking takes less time, and whether the report points at real trouble.
                    .when_some(tally, |v, t| {
                        let span = |seconds: u64| if seconds < 90 { format!("{seconds}초") } else if seconds < 5400 { format!("{}분", (seconds + 30) / 60) } else { format!("{}시간", (seconds + 1800) / 3600) };
                        let mut lines = vec![format!("최근 7일: 확인 {}번", t.reviews)];
                        if t.reviews > 0 {
                            lines.push(format!("기다린 시간 가운데값 {}, 가장 길게 {}", span(t.wait_median), span(t.wait_longest)));
                            lines.push(format!("내가 돌려보낸 것 {}번 · 그 전에 Pado가 돌려보낸 것 {}번", t.sent_back, t.bounces));
                        }
                        if t.flagged > 0 {
                            lines.push(format!("볼 곳을 짚은 {}번 가운데 {}번을 돌려보냈어요", t.flagged, t.flagged_sent_back));
                        }
                        if t.clean > 0 {
                            lines.push(format!("볼 곳이 없다던 {}번 가운데 {}번을 돌려보냈어요", t.clean, t.clean_sent_back));
                        }
                        if t.holds > 0 {
                            lines.push(format!("검토 줄 한도에 닿아 새 일이 멈춘 것 {}번", t.holds));
                        }
                        v.child(div().px(px(10.)).py(px(7.)).rounded(px(8.)).bg(c(p.raised)).text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(lines.join(" · ")))
                    })
                    .when(filter_empty, |v| v.child(ui::muted("이 상태에 해당하는 일이 없어요.").py(px(8.))))
                    .children(filtered_board.into_iter().enumerate().map(|(i, item)| {
                        let id = item.id.clone();
                        let id2 = id.clone();
                        let id3 = id.clone();
                        let id4 = id.clone();
                        let after = item.after.iter().filter_map(|id| self.workspace.as_ref()?.board.items.iter().find(|i| &i.id == id).map(|i| i.title.clone())).collect::<Vec<_>>().join(", ");
                        let range = if item.files.is_empty() { None } else { Some(item.files.join(", ")) };
                        let range_text = range.clone().unwrap_or_default();
                        let being_ranged = ranging.as_deref() == Some(item.id.as_str());
                        let id5 = id.clone();
                        let id6 = id.clone();
                        let profile_id = id.clone();
                        let profile_name = if item.profile.is_empty() { "없음".to_string() } else { profiles.get(&item.profile).cloned().unwrap_or_else(|| "찾을 수 없음".into()) };
                        let decide_id = id.clone();
                        let decision = item.decision;
                        let needs_tests = item.tests;
                        let (mut look, rest) = reports.get(&item.id).cloned().unwrap_or_default();
                        // What later work did to this item's check comes first: it is the newest news.
                        if let Some(said) = stale_of.get(&item.id) {
                            look.splice(0..0, said.iter().cloned());
                        }
                        let has_work = !item.session.is_empty() && item.status != "todo";
                        let waiting = item.status == "review";
                        let todo = item.status == "todo";
                        // Who the folder's record would give this to, when it says enough.
                        let advised = self.workspace.as_ref().and_then(|w| w.advice_for(&item.id));
                        let (word, color) = status_word(&item.status);
                        let doing = item.status == "doing";
                        ui::card()
                            .when(waiting, |v| v.border_color(c(p.warn_line)))
                            .child(
                                div()
                                    .flex()
                                    .items_start()
                                    .gap(px(8.))
                                    .child(div().flex_1().min_w(px(0.)).child(item.title))
                                    .when(doing, |v| v.child(ui::wave(18., 11.).mt(px(4.))))
                                    .child(ui::pill(word, color)),
                            )
                            .when(!after.is_empty(), |v| v.child(ui::muted(format!("먼저 끝낼 일: {after}"))))
                            .when(being_ranged, |v| v.border_color(c(p.fg4)))
                            // What it may touch: said before it goes out, and held to afterwards.
                            .when_some(range, |v, range| v.child(div().flex().items_start().gap(px(6.)).font(font(ui::MONO)).text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(ui::icon("folder", 13., p.fg4).mt(px(2.))).child(div().flex_1().min_w(px(0.)).child(range))))
                            .when(!item.result.is_empty(), |v| v.child(div().text_size(px(12.5)).text_color(c(p.fg2)).child(item.result)))
                            .when(!item.reason.is_empty(), |v| v.child(div().text_size(px(12.)).text_color(c(if waiting { p.warn } else { p.fg3 })).child(item.reason)))
                            // The report: where to look first, then what was checked.
                            .when(!look.is_empty(), |v| v.child(div().flex().flex_col().gap(px(3.)).pt(px(2.))
                                .child(div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(c(p.fg3)).child("먼저 볼 곳"))
                                .children(look.into_iter().map(|line| div().flex().items_start().gap(px(7.)).text_size(px(12.)).line_height(px(18.)).child(ui::dot(p.warn).mt(px(6.))).child(div().flex_1().min_w(px(0.)).child(line))))))
                            .when(!rest.is_empty(), |v| v.child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg4)).child(rest.join(" · "))))
                            // A finished item's own commit, when the board makes one.
                            .when(item.status == "done" && !item.commit.is_empty(), |v| v.child(div().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg4)).child(format!("커밋 {}", item.commit))))
                            .when_some(advised, |v, (who, good, seen)| {
                                v.child(div().flex().items_center().pt(px(2.)).child(
                                    ui::pill(format!("기록으로는 {who} ({good}/{seen})"), p.fg2)
                                        .id(("native-advice", i))
                                        .tooltip(ui::tip("이 폴더에서 일을 맡겼던 기록으로 고른 추천이에요. 괄호는 한 번에 끝낸 횟수/맡긴 횟수예요. 비슷한 파일의 일을 더 쳐줘요. 정하는 것은 사용자예요")),
                                ))
                            })
                            .when(todo || waiting || has_work, |v| {
                                v.child(
                                    div().flex().flex_wrap().items_center().justify_between().gap(px(8.)).pt(px(4.)).border_t_1().border_color(c(p.line))
                                        .child(
                                            div().flex().flex_wrap().items_center().gap(px(4.))
                                                .when(has_work, |v| v.child(ui::ghost(("native-see", i), "변경 보기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                                    if let Some(w) = this.workspace.as_mut() {
                                                        w.review_item(&id3);
                                                    }
                                                    cx.notify();
                                                }))))
                                                .when(todo, |v| v.child(ui::ghost(("native-range", i), if range_text.is_empty() { "범위 적기" } else { "범위 바꾸기" }).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                                    if let Some(w) = this.workspace.as_mut() {
                                                        w.ranging = Some(id4.clone());
                                                        let mut prompt = ai::Prompt::default();
                                                        prompt.replace(None, &range_text, None, false);
                                                        w.input = Some(prompt);
                                                        w.typing = true; w.adding_agent = false;
                                                    }
                                                    window.focus(&this.native_input_focus);
                                                    cx.notify();
                                                }))))
                                                .when(todo, |v| v.child(ui::ghost(("native-tests", i), if needs_tests { "테스트 필수" } else { "테스트 조건 없음" }).when(needs_tests, |v| v.bg(c(p.raised)).text_color(c(p.fg))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                                    if let Some(w) = this.workspace.as_mut() {
                                                        if let Err(e) = w.toggle_tests(&id5) {
                                                            w.error = e;
                                                        }
                                                    }
                                                    cx.notify();
                                                }))))
                                                .when(todo, |v| v.child(ui::ghost(("native-item-profile", i), format!("프로필: {profile_name}")).tooltip(ui::tip("누르면 다음 프로필")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { if let Err(e) = w.cycle_profile(Some(&profile_id)) { w.error = e; } } cx.notify(); }))))
                                        )
                                        .child(
                                            div().flex().flex_wrap().items_center().gap(px(6.))
                                                .when(todo && decision, |v| v.child(ui::primary(("native-decide", i), "결정했어요").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { if let Err(e) = w.decide(&decide_id) { w.error = e; } } cx.notify(); }))))
                                                .when(todo && !decision, |v| v.child(ui::primary(("native-assign", i), "에이전트에게 넘기기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                                    if let Some(w) = this.workspace.as_mut() {
                                                        if let Err(e) = w.assign(&id) {
                                                            w.error = e;
                                                        }
                                                    }
                                                    cx.notify();
                                                }))))
                                                .when(waiting && has_work, |v| v.child(ui::secondary(("native-return", i), "돌려보내기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                                    if let Some(w) = this.workspace.as_mut() {
                                                        w.ranging = None;
                                                        w.returning = Some(id6.clone());
                                                        w.input = Some(ai::Prompt::chat());
                                                        w.typing = true; w.adding_agent = false;
                                                    }
                                                    window.focus(&this.native_input_focus);
                                                    cx.notify();
                                                }))))
                                                .when(waiting, |v| v.child(ui::primary(("native-approve", i), "확인했어요, 끝내기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                                    if let Some(w) = this.workspace.as_mut() {
                                                        if let Err(e) = w.approve(&id2) {
                                                            w.error = e;
                                                        }
                                                    }
                                                    cx.notify();
                                                })))),
                                        ),
                                )
                            })
                    }))
            })
            .when(view == View::Review, |v| {
                let (some, whole) = (!review_files.is_empty(), revert_armed.as_deref() == Some(""));
                let any_later = review_files.iter().any(|file| file.later);
                v.child(div().flex().items_center().gap(px(6.)).child(ui::ghost("native-review-refresh", "변경 다시 읽기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.request_review();
                    }
                    cx.notify();
                })))
                .when(some, |v| {
                    let label = if whole && any_later { "뒤에 고친 것도 사라져요 · 한 번 더" } else if whole { "한 번 더 누르면 모두 되돌려요" } else { "차례 전체 되돌리기" };
                    let btn = if whole { ui::destructive("native-review-revert-all", label) } else { ui::secondary("native-review-revert-all", label) };
                    v.child(btn.tooltip(ui::tip("이 차례가 바꾼 파일을 모두 차례 전으로 돌려요. 바로 뒤에 취소할 수 있어요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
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
                    .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.ok)).child(if path.is_empty() { "이 차례의 변경을 모두 차례 전으로 되돌렸어요.".to_string() } else { format!("{path}을(를) 차례 전으로 되돌렸어요.") }))
                    .child(ui::secondary("native-review-undo", "되돌린 것 취소").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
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
                    let what = match file.status.as_str() { "A" => "새 파일", "D" => "지운 파일", _ => "고친 파일" };
                    div().flex().flex_col().gap(px(5.))
                        // The path on a line of its own: beside the note and the button it broke in two.
                        .child(div().font(font(ui::MONO)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child(file.path.clone()))
                        .child(div().flex().items_center().gap(px(8.))
                            .child(div().flex_1().min_w(px(0.)).text_size(px(11.5)).text_color(c(if file.later { p.warn } else { p.fg3 })).child(if file.later { format!("{what} · 뒤에 또 바뀜") } else { what.to_string() }))
                            .child({
                                let label = if armed && file.later { "뒤에 고친 것도 사라져요 · 한 번 더" } else if armed { "한 번 더 누르면 되돌려요" } else { "이 파일 되돌리기" };
                                let btn = if armed { ui::destructive(("native-review-revert", i), label) } else { ui::ghost(("native-review-revert", i), label) };
                                btn.tooltip(ui::tip(match file.status.as_str() { "A" => "이 차례가 만든 파일을 지워요. 바로 뒤에 취소할 수 있어요", "D" => "이 차례가 지운 파일을 되살려요. 바로 뒤에 취소할 수 있어요", _ => "이 파일을 차례 전의 내용으로 돌려요. 바로 뒤에 취소할 수 있어요" })).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    match w.revert_file(&path) {
                                        Ok(()) => w.error.clear(),
                                        Err(e) => w.error = e,
                                    }
                                }
                                cx.notify();
                            }))
                            }))
                        .child(if file.diff.trim().is_empty() { div().text_size(px(12.)).text_color(c(p.fg3)).child("글이 아니거나 너무 길어서 차이를 보여 줄 수 없어요.") } else { diff_block(&file.diff) })
                }))
                // What the folder has not committed, apart from the turn above. Shown, not put
                // back from here: these may be the user's own work.
                .when(folder_total > 0, |v| v
                    .child(div().pt(px(8.)).flex().flex_col().gap(px(3.))
                        .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(if some { format!("커밋하지 않은 다른 변경 {folder_total}개") } else { format!("폴더에서 커밋하지 않은 변경 {folder_total}개") }))
                        .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(if folder_total > folder_files.len() { format!("마지막 커밋과 견준 것이에요 · 앞의 {}개만 보여요", folder_files.len()) } else { "마지막 커밋과 견준 것이에요".to_string() })))
                    .children(folder_files.into_iter().map(|file| {
                        let what = match file.status.as_str() { "A" => "새 파일", "D" => "지운 파일", _ => "고친 파일" };
                        div().flex().flex_col().gap(px(5.))
                            .child(div().flex().items_center().gap(px(8.))
                                .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child(file.path.clone()))
                                .child(div().flex_none().text_size(px(11.5)).text_color(c(p.fg3)).child(what)))
                            .child(if file.diff.trim().is_empty() { div().text_size(px(12.)).text_color(c(p.fg3)).child("글이 아니거나 너무 길어서 차이를 보여 줄 수 없어요.") } else { diff_block(&file.diff) })
                    })))
            })
            .when(view == View::Chart, |v| v.child(self.native_chart(chart, cx)))
            .when(view == View::Settings, |v| {
                let paper = theme::name() == "Pado Paper";
                let nav_items: [(u8, &'static str, &'static str); 5] = [
                    (0, "settings", "일반"),
                    (4, "pado-mode-code", "편집기"),
                    (1, "sparkles", "AI · 편집"),
                    (2, "pado-tasks", "작업 · 검증"),
                    (3, "box", "저장 공간"),
                ];
                let sidebar = div()
                    .w(px(176.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .children(nav_items.into_iter().map(|(idx, icon_name, label)| {
                        let on = settings_tab == idx;
                        div()
                            .id(("native-settings-tab", idx as usize))
                            .h(px(32.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .rounded(px(ui::CONTROL_RADIUS))
                            .border_1()
                            .border_color(c(if on { p.line } else { 0x00000000 }))
                            .when(on, |s| s.bg(c(p.raised)).shadow_sm())
                            .when(!on, |s| s.hover(move |h| h.bg(c(p.hover)).text_color(c(p.fg))).active(move |h| h.bg(c(p.sunken))))
                            .text_size(px(13.))
                            .font_weight(if on { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                            .text_color(c(if on { p.fg } else { p.fg2 }))
                            .cursor(CursorStyle::PointingHand)
                            .child(ui::icon(icon_name, 14., if on { p.fg } else { p.fg3 }))
                            .child(label)
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.settings_tab = idx;
                                }
                                cx.notify();
                            }))
                    }))
                    .child(div().pt(px(8.)).mt(px(6.)).border_t_1().border_color(c(p.line))
                        .child(div().id("native-settings-json").h(px(28.)).px(px(10.)).w_full().flex().items_center().gap(px(8.)).rounded(px(ui::CONTROL_RADIUS)).text_size(px(12.5)).text_color(c(p.fg2))
                            .hover(move |s| s.bg(c(p.hover)).text_color(c(p.fg))).active(move |s| s.bg(c(p.sunken))).cursor(CursorStyle::PointingHand)
                            .child(ui::icon("code", 13., p.fg3))
                            .child("settings.json 열기")
                            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            let path = this.workspace.as_ref().map(|w| theme::settings_path(&w.host.data));
                            if let Some(path) = path {
                                if !path.exists() {
                                    if let Some(parent) = path.parent() {
                                        let _ = std::fs::create_dir_all(parent);
                                    }
                                    let _ = std::fs::write(&path, "{}\n");
                                }
                                if let Some(w) = this.workspace.as_mut() {
                                    w.open = false;
                                }
                                this.load(path, cx);
                                window.focus(&this.focus);
                            }
                            cx.notify();
                        }))));
                let detail = div()
                    .flex_1()
                    .min_w(px(0.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .when(settings_tab == 4, |col| {
                        let prefs = theme::editor_prefs();
                        let update = |this: &mut Editor, next: theme::EditorPrefs, cx: &mut Context<Editor>| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = theme::set_editor_prefs(&w.host.data, next) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        };
                        col.child(ui::section("글꼴 · 줄 간격"))
                            .child(ui::card().gap(px(10.))
                                .child(div().flex().items_center().gap(px(12.))
                                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                        .child(div().font_weight(FontWeight::MEDIUM).child("글꼴 크기"))
                                        .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("코드 편집기의 본문 글꼴 크기 (11~24px)")))
                                    .child(ui::segmented().p(px(2.)).gap(px(2.)).items_center()
                                        .child(ui::stepper_btn("native-font-dec", "−", prefs.font_size > 11.0).when(prefs.font_size > 11.0, |b| b.on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                            let mut next = prefs;
                                            next.font_size = (next.font_size - 1.0).max(11.0);
                                            update(this, next, cx);
                                        }))))
                                        .child(div().w(px(46.)).text_center().font(font(ui::MONO)).text_size(px(12.)).text_color(c(p.fg)).child(format!("{}px", prefs.font_size.round() as i32)))
                                        .child(ui::stepper_btn("native-font-inc", "+", prefs.font_size < 24.0).when(prefs.font_size < 24.0, |b| b.on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                            let mut next = prefs;
                                            next.font_size = (next.font_size + 1.0).min(24.0);
                                            update(this, next, cx);
                                        }))))))
                                .child(div().pt(px(8.)).border_t_1().border_color(c(p.line)).flex().items_center().gap(px(12.))
                                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                        .child(div().font_weight(FontWeight::MEDIUM).child("줄 간격"))
                                        .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("편집기 한 줄의 높이 (16~36px)")))
                                    .child(ui::segmented().p(px(2.)).gap(px(2.)).items_center()
                                        .child(ui::stepper_btn("native-lh-dec", "−", prefs.line_height > 16.0).when(prefs.line_height > 16.0, |b| b.on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                            let mut next = prefs;
                                            next.line_height = (next.line_height - 1.0).max(16.0);
                                            update(this, next, cx);
                                        }))))
                                        .child(div().w(px(46.)).text_center().font(font(ui::MONO)).text_size(px(12.)).text_color(c(p.fg)).child(format!("{}px", prefs.line_height.round() as i32)))
                                        .child(ui::stepper_btn("native-lh-inc", "+", prefs.line_height < 36.0).when(prefs.line_height < 36.0, |b| b.on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                            let mut next = prefs;
                                            next.line_height = (next.line_height + 1.0).min(36.0);
                                            update(this, next, cx);
                                        })))))))
                            .child(ui::section("들여쓰기 · 표시"))
                            .child(ui::card().gap(px(10.))
                                .child(div().flex().items_center().gap(px(12.))
                                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                        .child(div().font_weight(FontWeight::MEDIUM).child("탭 크기"))
                                        .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("Tab 키를 눌렀을 때 들어가는 공백 칸 수")))
                                    .child(ui::segmented()
                                        .child(ui::segment("native-tab-2", "2칸", prefs.tab_size == 2).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { let mut next = prefs; next.tab_size = 2; update(this, next, cx); })))
                                        .child(ui::segment("native-tab-4", "4칸", prefs.tab_size == 4).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { let mut next = prefs; next.tab_size = 4; update(this, next, cx); })))
                                        .child(ui::segment("native-tab-8", "8칸", prefs.tab_size == 8).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { let mut next = prefs; next.tab_size = 8; update(this, next, cx); })))))
                                .child(div().pt(px(8.)).border_t_1().border_color(c(p.line)).flex().items_center().gap(px(12.))
                                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                        .child(div().font_weight(FontWeight::MEDIUM).child("스페이스로 들여쓰기"))
                                        .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("끄면 Tab 문자(\\t)를 그대로 넣어요")))
                                    .child(ui::switch("native-insert-spaces", prefs.insert_spaces).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                        let mut next = prefs;
                                        next.insert_spaces = !next.insert_spaces;
                                        update(this, next, cx);
                                    }))))
                                .child(div().pt(px(8.)).border_t_1().border_color(c(p.line)).flex().items_center().gap(px(12.))
                                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                        .child(div().font_weight(FontWeight::MEDIUM).child("줄 번호 표시"))
                                        .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("편집기 왼쪽 여백에 줄 번호를 보여줘요")))
                                    .child(ui::switch("native-line-numbers", prefs.line_numbers).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                        let mut next = prefs;
                                        next.line_numbers = !next.line_numbers;
                                        update(this, next, cx);
                                    }))))
                                .child(div().pt(px(8.)).border_t_1().border_color(c(p.line)).flex().items_center().gap(px(12.))
                                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                        .child(div().font_weight(FontWeight::MEDIUM).child("커서 줄 Git Blame 표시"))
                                        .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("상태바에 현재 줄의 마지막 작성자와 커밋 메시지를 보여줘요")))
                                    .child(ui::switch("native-line-blame", prefs.line_blame).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                        let mut next = prefs;
                                        next.line_blame = !next.line_blame;
                                        update(this, next, cx);
                                    })))))
                            .child(div().flex().justify_end()
                                .child(ui::ghost("native-editor-prefs-reset", "편집기 기본값으로 되돌리기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    update(this, theme::EditorPrefs::DEFAULT, cx);
                                }))))
                    })
                    .when(settings_tab == 0, |col| {
                        let shells = pado_core::pty::shells();
                        let chosen = shells.iter().find(|s| s.id == shell_now).or(shells.first()).map(|s| s.id).unwrap_or("");
                        col.child(ui::section("모양"))
                            .child(ui::card().gap(px(10.))
                                .child(div().flex().items_center().gap(px(12.))
                                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                        .child(div().font_weight(FontWeight::MEDIUM).child("테마"))
                                        .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("어두운 먹빛(Ink)과 밝은 종이(Paper) 가운데 고를 수 있어요")))
                                    .child(ui::segmented()
                                        .child(ui::segment("native-theme-ink", "Pado Ink", !paper).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                            if let Some(w) = this.workspace.as_mut() {
                                                if let Err(e) = theme::set(&w.host.data, false) {
                                                    w.error = e;
                                                }
                                            }
                                            cx.notify();
                                        })))
                                        .child(ui::segment("native-theme-paper", "Pado Paper", paper).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                            if let Some(w) = this.workspace.as_mut() {
                                                if let Err(e) = theme::set(&w.host.data, true) {
                                                    w.error = e;
                                                }
                                            }
                                            cx.notify();
                                        }))))))
                            .child(ui::section("터미널"))
                            .child(ui::card().gap(px(8.))
                                .child(div().flex().items_center().justify_between().gap(px(12.))
                                    .child(div().flex().flex_col().gap(px(2.))
                                        .child(div().font_weight(FontWeight::MEDIUM).child("기본 셸"))
                                        .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("새로 여는 터미널부터 이 셸로 시작해요"))))
                                .child(ui::segmented().flex_wrap().gap(px(2.)).children(shells.into_iter().enumerate().map(|(i, s)| {
                                    ui::segment(("native-shell", i), s.name, s.id == chosen).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            w.choose_shell(s.id);
                                        }
                                        cx.notify();
                                    }))
                                }))))
                    })
                    .when(settings_tab == 1, |col| {
                        let chosen = ai::provider();
                        let said = |editing: bool, url: &str| if ai::from_environment(editing) { "환경 변수로 정해져 있어요".to_string() } else if url.is_empty() { "꺼져 있어요".to_string() } else { url.chars().take(120).collect() };
                        let ai_row = |id: &'static str, title: &'static str, value: String, on: bool, field: &'static str, start: String, tip: &'static str, cx: &mut Context<Self>| {
                            div().flex().items_center().gap(px(12.))
                                .child(ui::dot(if on { p.ok } else { p.fg4 }))
                                .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                    .child(div().font_weight(FontWeight::MEDIUM).child(title))
                                    .child(div().text_size(px(12.)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(value)))
                                .child(ui::secondary(id, if start.is_empty() { "설정" } else { "바꾸기" }).tooltip(ui::tip(tip)).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        let mut prompt = ai::Prompt::default();
                                        prompt.replace(None, &start, None, false);
                                        w.input = Some(prompt);
                                        w.typing = true; w.adding_agent = false;
                                        w.ai_field = Some(field);
                                        w.error.clear();
                                    }
                                    window.focus(&this.native_input_focus);
                                    cx.notify();
                                })))
                        };
                        col.child(ui::section("줄 안 제안 · 지시 편집"))
                            .child(ui::card().gap(px(10.))
                                .child(ai_row("native-ai-fim", "줄 안 제안 주소", said(false, &chosen.fim_url), ai::configured(false), "fim", chosen.fim_url.clone(), "http는 127.0.0.1만, 외부는 https만 허용 · 비우고 Enter로 끔", cx))
                                .when(editing && ai_field == Some("fim"), |v| {
                                    let val = input.clone().unwrap_or_default();
                                    v.child(
                                        div().flex().items_center().gap(px(6.)).px(px(10.)).py(px(7.)).rounded(px(8.)).bg(c(p.sunken)).border_1().border_color(c(p.fg4))
                                            .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(12.)).text_color(c(if val.is_empty() { p.fg4 } else { p.fg })).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if val.is_empty() { "http://127.0.0.1:8089/infill".to_string() } else { format!("{val}▏") }))
                                            .child(ui::primary("native-inline-save-fim", "저장").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { this.settings_submit(window, cx); })))
                                            .child(ui::ghost("native-inline-cancel-fim", "취소").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.input = None; w.typing = false; w.ai_field = None; w.error.clear(); } cx.notify(); })))
                                    )
                                })
                                .child(ai_row("native-ai-edit", "지시 편집 주소", said(true, &chosen.edit_url), ai::configured(true), "edit", chosen.edit_url.clone(), "chat-completions 전체 주소 · API 키는 환경 변수 PADO_EDIT_KEY 사용", cx))
                                .when(editing && ai_field == Some("edit"), |v| {
                                    let val = input.clone().unwrap_or_default();
                                    v.child(
                                        div().flex().items_center().gap(px(6.)).px(px(10.)).py(px(7.)).rounded(px(8.)).bg(c(p.sunken)).border_1().border_color(c(p.fg4))
                                            .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(12.)).text_color(c(if val.is_empty() { p.fg4 } else { p.fg })).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if val.is_empty() { "https://.../chat/completions".to_string() } else { format!("{val}▏") }))
                                            .child(ui::primary("native-inline-save-edit", "저장").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { this.settings_submit(window, cx); })))
                                            .child(ui::ghost("native-inline-cancel-edit", "취소").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.input = None; w.typing = false; w.ai_field = None; w.error.clear(); } cx.notify(); })))
                                    )
                                })
                                .child(ai_row("native-ai-model", "지시 편집 모델", if chosen.edit_model.is_empty() { "기본값".to_string() } else { chosen.edit_model.clone() }, !chosen.edit_model.is_empty(), "model", chosen.edit_model.clone(), "지시 편집 요청에 실어 보낼 모델 이름", cx))
                                .when(editing && ai_field == Some("model"), |v| {
                                    let val = input.clone().unwrap_or_default();
                                    v.child(
                                        div().flex().items_center().gap(px(6.)).px(px(10.)).py(px(7.)).rounded(px(8.)).bg(c(p.sunken)).border_1().border_color(c(p.fg4))
                                            .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(12.)).text_color(c(if val.is_empty() { p.fg4 } else { p.fg })).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if val.is_empty() { "모델 이름 입력".to_string() } else { format!("{val}▏") }))
                                            .child(ui::primary("native-inline-save-model", "저장").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { this.settings_submit(window, cx); })))
                                            .child(ui::ghost("native-inline-cancel-model", "취소").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.input = None; w.typing = false; w.ai_field = None; w.error.clear(); } cx.notify(); })))
                                    )
                                }))
                            .child(ui::section("테스트 명령"))
                            .child(ui::card().gap(px(8.))
                                .child(div().flex().items_center().gap(px(10.))
                                    .child(ui::dot(if tests.command.is_some() { p.ok } else if tests.off { p.fg4 } else { p.warn }))
                                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                        .child(div().font_weight(FontWeight::MEDIUM).child("자동 검증 명령"))
                                        .child(match (&tests.command, tests.off) {
                                            (Some(command), _) => div().font(font(ui::MONO)).text_size(px(12.)).text_color(c(p.fg2)).child(command.clone()),
                                            (None, true) => div().text_size(px(12.)).text_color(c(p.fg3)).child("이 폴더에서는 테스트를 돌리지 않아요"),
                                            (None, false) => div().text_size(px(12.)).text_color(c(p.fg3)).child("아직 정해지지 않았어요"),
                                        }))
                                    .child(ui::secondary("native-test-write", if tests.command.is_some() { "바꾸기" } else { "적기" }).tooltip(ui::tip("테스트 통과가 조건인 일을 에이전트가 마치면 이 명령을 실행해요")).on_mouse_down(MouseButton::Left, cx.listener({
                                        let start = tests.command.clone().or(tests.suggestion.clone()).unwrap_or_default();
                                        move |this, _, window, cx| {
                                            if let Some(w) = this.workspace.as_mut() {
                                                let mut prompt = ai::Prompt::default();
                                                prompt.replace(None, &start, None, false);
                                                w.input = Some(prompt);
                                                w.typing = true; w.adding_agent = false;
                                                w.ai_field = None;
                                            }
                                            window.focus(&this.native_input_focus);
                                            cx.notify();
                                        }
                                    })))
                                    .when(!tests.off, |v| v.child(ui::ghost("native-test-off", "끄기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            if let Err(e) = w.set_test_command(None) {
                                                w.error = e;
                                            }
                                        }
                                        cx.notify();
                                    })))))
                                .when(editing && ai_field.is_none(), |v| {
                                    let val = input.clone().unwrap_or_default();
                                    v.child(
                                        div().flex().items_center().gap(px(6.)).px(px(10.)).py(px(7.)).rounded(px(8.)).bg(c(p.sunken)).border_1().border_color(c(p.fg4))
                                            .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(12.)).text_color(c(if val.is_empty() { p.fg4 } else { p.fg })).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if val.is_empty() { "예: npm test".to_string() } else { format!("{val}▏") }))
                                            .child(ui::primary("native-inline-save-test", "저장").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { this.settings_submit(window, cx); })))
                                            .child(ui::ghost("native-inline-cancel-test", "취소").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.input = None; w.typing = false; w.ai_field = None; w.error.clear(); } cx.notify(); })))
                                    )
                                }))
                    })
                    .when(settings_tab == 2, |col| {
                        col.child(ui::section("끝난 일 자동화"))
                            .child(ui::card().gap(px(10.))
                                .child(div().flex().items_center().gap(px(12.))
                                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                        .child(div().font_weight(FontWeight::MEDIUM).child("끝나면 그 일의 파일만 커밋"))
                                        .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("작업판에서 확인 완료한 항목의 변경분만 자동으로 커밋해요")))
                                    .child(ui::switch("native-commit-switch", commits).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            if let Err(e) = w.set_commit(!commits) {
                                                w.error = e;
                                            }
                                        }
                                        cx.notify();
                                    }))))
                                .child(div().flex().items_center().gap(px(12.))
                                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                        .child(div().font_weight(FontWeight::MEDIUM).child("끝나면 다음 일을 묻지 않고 넘기기"))
                                        .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("대기 중인 다음 작업을 자동으로 이어서 시작해요")))
                                    .child(ui::switch("native-next-switch", auto_next).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.choose_auto_next(!auto_next, window, cx)))))
                                .child(div().flex().items_center().gap(px(12.))
                                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                        .child(div().font_weight(FontWeight::MEDIUM).child("다른 회사 에이전트의 교차 검토"))
                                        .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("작업 에이전트와 다른 에이전트가 변경을 읽기 전용으로 살펴봐요")))
                                    .child(ui::segmented().children([("", "끔"), ("claude", "Claude"), ("codex", "Codex")].into_iter().enumerate().map(|(i, (id, label))| {
                                        ui::segment(("native-reviewer", i), label, reviewer == id).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.choose_reviewer(id, window, cx)))
                                    })))))
                            .child(ui::section("브라우저 검증 관문"))
                            .child(ui::card().gap(px(10.))
                                .child(div().flex().items_center().gap(px(12.))
                                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                        .child(div().font_weight(FontWeight::MEDIUM).child("브라우저 동작 확인"))
                                        .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("위험도에 따라 실행 전 사용자 확인을 요청해요")))
                                    .child(ui::segmented().children([(pado_core::gate::Level::Info, "모두"), (pado_core::gate::Level::Warn, "주의부터"), (pado_core::gate::Level::Danger, "위험만")].into_iter().enumerate().map(|(i, (level, label))| {
                                        ui::segment(("native-gate-ask", i), label, gate_policy.ask_at == level).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.choose_gate_policy(Some(level), None, window, cx)))
                                    }))))
                                .child(div().flex().items_center().gap(px(12.))
                                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                        .child(div().font_weight(FontWeight::MEDIUM).child("위험한 동작은 묻지 않고 막기"))
                                        .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("확인 창 없이 위험 수준 동작을 바로 차단해요")))
                                    .child(ui::switch("native-gate-block-switch", gate_policy.block_at.is_some()).on_mouse_down(MouseButton::Left, cx.listener({
                                        let blocked = gate_policy.block_at.is_some();
                                        move |this, _, window, cx| this.choose_gate_policy(None, Some(!blocked), window, cx)
                                    })))))
                    })
                    .when(settings_tab == 3, |col| {
                        col.child(ui::section("디스크 저장 공간"))
                            .child(ui::card().gap(px(8.))
                                .child(match &storage {
                                    None => ui::muted("Pado가 디스크에 두는 데이터와 정리 가능한 용량을 확인할 수 있어요.").text_size(px(12.)),
                                    Some((parts, plan)) => {
                                        let total: u64 = parts.iter().map(|part| part.bytes).sum();
                                        let lines = removal_lines(plan);
                                        div().flex().flex_col().gap(px(3.)).text_size(px(12.)).line_height(px(18.))
                                            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("모두 {}", size_text(total))))
                                            .children(parts.iter().take(6).map(|part| div().flex().gap(px(8.)).text_color(c(p.fg2)).child(div().flex_1().min_w(px(0.)).child(part_name(&part.name).to_string())).child(div().flex_none().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg3)).child(size_text(part.bytes)))))
                                            .when(!storage_folders.is_empty(), |v| v.child(div().pt(px(6.)).font_weight(FontWeight::SEMIBOLD).child("폴더별")))
                                            .children(storage_folders.iter().take(6).map(|f| {
                                                let name = if f.folder.is_empty() { "어느 폴더인지 모름".to_string() } else { f.folder.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or(f.folder.as_str()).to_string() };
                                                let made_of = f.parts.iter().take(2).map(|part| format!("{} {}", part_name(&part.name), size_text(part.bytes))).collect::<Vec<_>>().join(" · ");
                                                div().flex().gap(px(8.)).text_color(c(p.fg2))
                                                    .child(div().flex_1().min_w(px(0.)).flex().flex_col()
                                                        .child(div().whitespace_nowrap().overflow_hidden().text_ellipsis().child(name))
                                                        .child(div().whitespace_nowrap().overflow_hidden().text_ellipsis().text_size(px(11.)).text_color(c(p.fg3)).child(if f.folder.is_empty() { made_of } else { format!("{} · {made_of}", f.folder) })))
                                                    .child(div().flex_none().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg3)).child(size_text(f.bytes)))
                                            }))
                                            .child(div().pt(px(4.)).text_color(c(if lines.is_empty() { p.fg3 } else { p.warn })).child(if lines.is_empty() { "지워도 되는 것을 찾지 못했어요.".to_string() } else { format!("지워도 되는 것: {}", lines.join(" · ")) }))
                                    }
                                })
                                .when(!cleaned.is_empty(), |v| v.child(div().text_size(px(12.)).text_color(c(p.ok)).child(cleaned.clone())))
                                .child(div().flex().items_center().gap(px(6.))
                                    .child(ui::secondary("native-storage-measure", if storage.is_some() { "다시 재기" } else { "용량 재기" }).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            w.measure_storage();
                                        }
                                        cx.notify();
                                    })))
                                    .when(storage.as_ref().is_some_and(|(_, plan)| !plan.is_empty()), |v| v.child(ui::secondary("native-storage-clean", "정리하기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.clean_storage(window, cx)))))
                                    .child(if measuring { ui::wave(16., 11.).into_any_element() } else { div().into_any_element() })))
                            .child(ui::section("이 폴더의 작업 복사본"))
                            .child(ui::card().gap(px(8.))
                                .child(match &copy_survey {
                                    None => ui::muted("\"따로 복사본\"으로 일한 작업의 워크트리 복사본을 살펴보고 안전하게 비울 수 있어요.").text_size(px(12.)),
                                    Some(rows) if rows.is_empty() => ui::muted("남아 있는 복사본이 없어요.").text_size(px(12.)),
                                    Some(rows) => div().flex().flex_col().gap(px(3.)).text_size(px(12.)).line_height(px(18.))
                                        .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("복사본 {}개 · {}", rows.len(), size_text(rows.iter().map(|row| row.bytes).sum()))))
                                        .children(rows.iter().take(pado_core::worktree::MAX_COPIES).map(|row| div().flex().gap(px(8.))
                                            .child(div().flex_1().min_w(px(0.)).text_color(c(p.fg2)).child(if row.title.is_empty() { "(제목 없음)".to_string() } else { row.title.clone() }))
                                            .child(div().flex_none().text_color(c(if row.waiting == Some(0) { p.fg3 } else { p.warn })).child(match row.waiting { Some(0) => "가져올 것 없음".to_string(), Some(n) => format!("가져오지 않은 파일 {n}개"), None => "확인하지 못함".to_string() }))
                                            .child(div().flex_none().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg3)).child(size_text(row.bytes))))),
                                })
                                .when(!copy_note.is_empty(), |v| v.child(div().text_size(px(12.)).text_color(c(p.ok)).child(copy_note.clone())))
                                .child(div().flex().items_center().gap(px(6.))
                                    .child(ui::secondary("native-copies-survey", if copy_survey.is_some() { "다시 보기" } else { "복사본 살펴보기" }).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            w.copy_note.clear();
                                            w.survey_copies();
                                        }
                                        cx.notify();
                                    })))
                                    .when(copy_survey.is_some() && copies_done > 0, |v| v.child(ui::secondary("native-copies-sweep", format!("가져올 것이 없는 {copies_done}개 지우기")).tooltip(ui::tip("가져오지 않은 변경이 없는 복사본만 지워요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            w.sweep_copies();
                                        }
                                        cx.notify();
                                    }))))
                                    .child(if surveying { ui::wave(16., 11.).into_any_element() } else { div().into_any_element() })))
                    });
                v.child(
                    div()
                        .w_full()
                        .max_w(px(760.))
                        .mx_auto()
                        .flex()
                        .items_start()
                        .gap(px(20.))
                        .pt(px(4.))
                        .child(sidebar)
                        .child(detail),
                )
            })
            // The verification gate: a browser action an agent is held at until the user answers.
            .children(gate_asks.into_iter().enumerate().map(|(i, (report, title))| {
                use pado_core::gate::Level;
                let danger = report.findings.iter().any(|f| f.level == Level::Danger);
                let (allow, always, deny) = (report.id.clone(), report.id.clone(), report.id.clone());
                div().flex().flex_col().gap(px(8.)).p(px(12.)).rounded(px(ui::RADIUS)).bg(c(if danger { p.err_bg } else { p.warn_bg })).border_1().border_color(c(if danger { p.err_line } else { p.warn_line }))
                    .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(c(if danger { p.err } else { p.warn })).child(if report.subject.starts_with("흐름:") { "흐름이 브라우저에서 이 동작을 하려고 해요" } else if report.kind == "desktop" { "에이전트가 데스크톱 앱에서 이 동작을 하려고 해요" } else { "에이전트가 브라우저에서 이 동작을 하려고 해요" }))
                    .child(div().text_size(px(12.)).text_color(c(p.fg2)).child(format!("작업: {title}")))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(report.subject.chars().take(200).collect::<String>()))
                    .when(!report.place.is_empty(), |v| v.child(div().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg2)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(report.place.chars().take(300).collect::<String>())))
                    .children(report.findings.iter().take(8).map(|f| {
                        div().flex().items_start().gap(px(6.)).text_size(px(12.)).line_height(px(18.))
                            .child(ui::dot(match f.level { Level::Danger => p.err, Level::Warn => p.warn, _ => p.fg4 }).mt(px(6.)))
                            .child(div().flex_1().min_w(px(0.)).child(f.text.chars().take(300).collect::<String>()))
                    }))
                    .child(div().flex().flex_wrap().items_center().gap(px(6.))
                        .child((if danger { ui::destructive(("native-gate-allow", i), "위험 감수하고 허락") } else { ui::primary(("native-gate-allow", i), "허락") }).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = w.gate_answer(&allow, true, false) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        })))
                        // Only where the site is known: there is no "this site" to stop asking about otherwise.
                        .when(!pado_core::gate::host_of(&report.place).is_empty(), |v| v.child(ui::ghost(("native-gate-always", i), "이 작업에서 이 사이트는 다시 묻지 않기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = w.gate_answer(&always, true, true) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        }))))
                        .child((if danger { ui::primary(("native-gate-deny", i), "거부") } else { ui::secondary(("native-gate-deny", i), "거부") }).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = w.gate_answer(&deny, false, false) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        }))))
            }))
            .when_some(pending, |v, request| {
                v.child(
                    div().flex().flex_col().gap(px(10.)).p(px(12.)).rounded(px(ui::RADIUS)).bg(c(p.warn_bg)).border_1().border_color(c(p.warn_line))
                        .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(c(p.warn)).child(format!("권한 요청 · {}", request["tool"].as_str().unwrap_or("도구"))))
                        // Whose request it is: with several tasks running, not always the one on screen.
                        .when_some(asking, |v, asking| {
                            let go = asking.task.clone();
                            v.child(div().flex().flex_wrap().items_center().gap(px(6.)).text_size(px(12.)).line_height(px(18.))
                                .child(div().text_color(c(p.fg2)).child(format!("작업: {}", asking.title)))
                                .when_some(asking.place.clone(), |v, (place, look)| v.child(ui::pill(place, if look { p.warn } else { p.fg2 })))
                                .when(asking.behind > 0, |v| v.child(div().text_color(c(p.fg3)).child(format!("· 뒤에 {}개 더 기다려요", asking.behind))))
                                .when(!asking.selected, |v| v.child(ui::secondary("native-asking-go", "그 작업 보기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        w.selected = Some(go.clone());
                                        w.view = View::Tasks;
                                    }
                                    cx.notify();
                                })))))
                            .when(!asking.selected, |v| v.child(div().text_size(px(12.)).text_color(c(p.warn)).child("지금 보고 있는 작업이 아니라 다른 작업의 요청이에요.")))
                        })
                        .child(div().font(font(ui::MONO)).text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg2)).child(request["input"].to_string().chars().take(2000).collect::<String>()))
                        .child(
                            div().flex().gap(px(6.))
                                .child(ui::primary("native-allow", "이번 요청 허락").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        if let Err(e) = w.permission(true) {
                                            w.error = e;
                                        }
                                    }
                                    cx.notify();
                                })))
                                .child(ui::secondary("native-deny", "거부").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        if let Err(e) = w.permission(false) {
                                            w.error = e;
                                        }
                                    }
                                    cx.notify();
                                }))),
                        ),
                )
            });
        let has_text = input.as_ref().is_some_and(|s| !s.trim().is_empty());
        Some(
            ui::panel()
                .w(px(width))
                .key_context("NativePrompt")
                .track_focus(&self.native_input_focus)
                .on_action(cx.listener(|this, _: &crate::Backspace, _, cx| {
                    if let Some(p) = this.workspace_input_mut() {
                        p.backspace();
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|this, _: &crate::Delete, _, cx| {
                    if let Some(p) = this.workspace_input_mut() {
                        p.delete();
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|this, _: &crate::Enter, window, cx| {
                    if let Some(w) = this.workspace.as_mut().filter(|w| w.picking && !w.typing) {
                        w.picking = false;
                        cx.notify();
                        return;
                    }
                    if !this.settings_submit(window, cx) {
                        this.workspace_submit(cx);
                    }
                }))
                .on_action(cx.listener(|this, _: &crate::Newline, _, cx| {
                    if let Some(p) = this.workspace_input_mut() {
                        p.replace(None, "\n", None, false);
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|this, _: &crate::Left, _, cx| {
                    if let Some(w) = this.workspace.as_mut().filter(|w| w.picking && !w.typing) {
                        w.step_picker_agent(-1);
                        cx.notify();
                        return;
                    }
                    if let Some(p) = this.workspace_input_mut() {
                        p.move_cursor(false, false);
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|this, _: &crate::Right, _, cx| {
                    if let Some(w) = this.workspace.as_mut().filter(|w| w.picking && !w.typing) {
                        w.step_picker_agent(1);
                        cx.notify();
                        return;
                    }
                    if let Some(p) = this.workspace_input_mut() {
                        p.move_cursor(true, false);
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|this, _: &crate::Up, _, cx| {
                    if let Some(w) = this.workspace.as_mut().filter(|w| w.picking) {
                        w.step_picker_model(-1);
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|this, _: &crate::Down, _, cx| {
                    if let Some(w) = this.workspace.as_mut().filter(|w| w.picking) {
                        w.step_picker_model(1);
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|this, _: &crate::SelectAll, _, cx| {
                    if let Some(p) = this.workspace_input_mut() {
                        p.selection = 0..p.text.encode_utf16().count();
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|this, _: &crate::Copy, _, cx| {
                    if let Some(p) = this.workspace_input() {
                        cx.write_to_clipboard(ClipboardItem::new_string(
                            p.read(p.selection.clone()),
                        ));
                    }
                }))
                .on_action(cx.listener(|this, _: &crate::Paste, _, cx| {
                    if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
                        if let Some(p) = this.workspace_input_mut() {
                            p.replace(None, &text, None, false);
                            cx.notify();
                        }
                    }
                }))
                .on_action(cx.listener(|this, _: &crate::OneCursor, window, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.typing = false;
                        // Leaving the box while writing a range, or a test command, gives it up.
                        if w.ranging.take().is_some() | w.returning.take().is_some() || matches!(w.view, View::Settings | View::Agents) {
                            w.input = None;
                            w.draft_parts.clear();
                        }
                    }
                    window.focus(&this.focus);
                    cx.notify();
                }))
                .h_full()
                .flex_none()
                .child(
                    ui::panel_header()
                        .child(ui::panel_title(view_title(view)))
                        .child(div().flex_1())
                        .when(view == View::Tasks, |v| v.child(ui::icon_button("native-new-task", "plus", 15., false).tooltip(ui::tip("새 작업 시작")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.selected = None;
                                w.overview = false;
                                w.input = Some(ai::Prompt::chat());
                                w.typing = true; w.adding_agent = false;
                            }
                            window.focus(&this.native_input_focus);
                            cx.notify();
                        }))))
                        .when_some(task_browser.filter(|_| view == View::Tasks), |v, id| v.child(ui::icon_button("native-task-browser", "globe", 15., false).tooltip(ui::tip("이 작업의 브라우저 창을 옆에 띄워요 · 에이전트가 가리키고 누르는 곳에 파란 화살표가 보여요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = pado_core::taskbrowser::show(&w.browsers, &id) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        }))))
                        .when(view == View::Tasks, |v| v.child(ui::icon_button("chat-options", "settings", 15., chat_options).tooltip(ui::tip("작업 옵션 · 프로필 · 브라우저 · 실행 위치")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { this.chat_options = !this.chat_options; cx.notify(); }))))
                        .child(ui::icon_button("native-close-panel", "x", 15., false).tooltip(ui::tip("패널 닫기")).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, window, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.open = false;
                                    w.typing = false;
                                }
                                window.focus(&this.focus);
                                cx.notify();
                            }),
                        )),
                )
                .child(body)
                .when(
                    matches!(view, View::Tasks | View::Board | View::Chart | View::Memory) || (view == View::Agents && editing),
                    |panel| {
                        panel.when(!error_near.is_empty(), |panel| panel.child(div().mx(px(10.)).mb(px(6.)).px(px(10.)).py(px(7.)).rounded(px(8.)).bg(c(p.err_bg)).border_1().border_color(c(p.err_line)).text_size(px(12.)).line_height(px(18.)).text_color(c(p.err)).child(error_near.clone())))
                        .when(view == View::Agents && !draft_parts.is_empty(), |panel| {
                            let step_summary = draft_parts.join(" · ");
                            panel.child(div().mx(px(12.)).mb(px(6.)).flex().items_center().gap(px(6.))
                                .child(div().flex_1().min_w(px(0.)).text_size(px(11.5)).text_color(c(p.fg2)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(format!("입력 중: {step_summary}")))
                                .child(ui::ghost("native-draft-reset", "처음부터").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        w.draft_parts.clear();
                                        w.input = Some(ai::Prompt::default());
                                        w.error.clear();
                                    }
                                    window.focus(&this.native_input_focus);
                                    cx.notify();
                                }))))
                        })
                        .when(view == View::Agents && naming_profile && draft_parts.len() == 1, |panel| {
                            panel.child(div().mx(px(12.)).mb(px(6.)).flex().flex_wrap().items_center().gap(px(5.))
                                .children(["claude", "codex", "antigravity", "opencode"].into_iter().enumerate().map(|(i, kind)| {
                                    ui::secondary(("native-profile-pick-agent", i), crate::acp::label(kind)).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            w.draft_parts.push(kind.to_string());
                                            w.input = Some(ai::Prompt::default());
                                            w.error.clear();
                                        }
                                        window.focus(&this.native_input_focus);
                                        cx.notify();
                                    }))
                                })))
                        })
                        .when_some(ranging_title.clone(), |panel, title| panel.child(div().mx(px(12.)).mb(px(4.)).text_size(px(11.5)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(title)))
                        .when(view == View::Tasks && !overview, |panel| panel.child(self.model_picker_sheet(cx)))
                        .child(
                            div()
                                .id("native-prompt")
                                .mx(px(10.))
                                .mb(px(10.))
                                .flex_none()
                                .relative()
                                .flex()
                                .flex_col()
                                .rounded(px(12.))
                                .border_1()
                                .border_color(c(if editing { p.fg4 } else { p.line_strong }))
                                .bg(c(p.window))
                                .cursor(CursorStyle::IBeam)
                                .child(
                                    canvas(
                                        |_, _, _| (),
                                        move |bounds, _, window, cx| {
                                            if editing {
                                                entity.update(cx, |editor, _| {
                                                    editor.native_input_bounds = Some(bounds)
                                                });
                                                window.handle_input(
                                                    &focus,
                                                    ElementInputHandler::new(bounds, entity.clone()),
                                                    cx,
                                                );
                                            }
                                        },
                                    )
                                    .absolute()
                                    .size_full(),
                                )
                                .child({
                                    let empty_input = input.as_deref().is_none_or(str::is_empty);
                                    let placeholder = match view {
                                        View::Board if ranging.is_some() => "건드릴 파일·폴더 (예: src/store.ts, src/ui)".to_string(),
                                        View::Board if returning.is_some() => "무엇이 아직 잘못됐는지".to_string(),
                                        View::Board if goal_mode => "쪼갤 목표 적기".to_string(),
                                        View::Board => "할 일 적기".to_string(),
                                        View::Chart => "함수·타입 이름으로 찾기".to_string(),
                                        View::Memory if naming_note => "새 메모의 제목".to_string(),
                                        View::Memory => "메모에서 찾기".to_string(),
                                        View::Settings if ai_field == Some("fim") => "줄 안 제안 주소 (예: http://127.0.0.1:8089/infill)".to_string(),
                                        View::Settings if ai_field == Some("edit") => "지시 편집 주소 (chat-completions의 전체 주소)".to_string(),
                                        View::Settings if ai_field == Some("model") => "지시 편집 모델 이름".to_string(),
                                        View::Settings => "테스트 명령 (예: npm test)".to_string(),
                                        View::Agents if adding_agent && draft_parts.is_empty() => "1/2 · 에이전트 이름 (예: OpenCode)".to_string(),
                                        View::Agents if adding_agent => "2/2 · 실행 명령 (예: opencode acp)".to_string(),
                                        View::Agents if flow_input.is_some() => "입력값 (예: url=https://example.com || 이름=값)".to_string(),
                                        View::Agents if naming_skill && naming_flow && recording_flow && draft_parts.is_empty() => "1/2 · 흐름 이름 (영문)".to_string(),
                                        View::Agents if naming_skill && naming_flow && recording_flow => "2/2 · 한 줄 설명 (선택 · 비우고 Enter)".to_string(),
                                        View::Agents if naming_skill && naming_flow => "새 흐름 이름 (영문, 숫자, -, _)".to_string(),
                                        View::Agents if naming_skill && naming_role => "새 역할 이름 (영문, 숫자, -, _)".to_string(),
                                        View::Agents if naming_skill => "새 스킬 이름 (영문, 숫자, -, _)".to_string(),
                                        View::Agents if fetching_skill => "github.com/owner/repo 또는 스킬 폴더의 주소".to_string(),
                                        View::Agents if packing && draft_parts.is_empty() => "1/2 · 팩 이름 (영문, 예: team-skills)".to_string(),
                                        View::Agents if packing => "2/2 · 한 줄 설명 (선택 · 비우고 Enter)".to_string(),
                                        View::Agents if adding_market => "마켓플레이스 저장소 (예: owner/repo)".to_string(),
                                        View::Agents if searching_skill && searching_mcp => "Skill · MCP · 플러그인 찾기 (예: github, code review)".to_string(),
                                        View::Agents if searching_skill => "스킬 찾기 (예: code review)".to_string(),
                                        View::Agents if searching_mcp => "MCP 서버 찾기 (예: github, postgres)".to_string(),
                                        View::Agents if naming_profile && draft_parts.is_empty() => "1/3 · 프로필 이름 (예: 코드 검토자)".to_string(),
                                        View::Agents if naming_profile && draft_parts.len() == 1 => "2/3 · 에이전트 고르기 또는 입력 (예: codex)".to_string(),
                                        View::Agents if naming_profile => "3/3 · 추가 옵션 (선택 · 비우고 Enter로 바로 저장)".to_string(),
                                        View::Agents if draft_parts.is_empty() => "1/3 · MCP 서버 이름 (예: github)".to_string(),
                                        View::Agents if draft_parts.len() == 1 => "2/3 · 실행 명령 또는 https:// 주소".to_string(),
                                        View::Agents => "3/3 · 환경 변수·비밀값 (선택 · 비우고 Enter)".to_string(),
                                        View::Tasks if overview => "고른 세션에 말하기 · @2 처럼 번호로도".to_string(),
                                        _ => "에이전트에게 요청하기".to_string(),
                                    };
                                    div().min_h(px(40.)).px(px(12.)).pt(px(10.)).pb(px(4.)).line_height(px(20.)).text_color(c(if empty_input { p.fg4 } else { p.fg })).child(if empty_input {
                                        if editing { format!("▏{placeholder}") } else { placeholder }
                                    } else {
                                        format!("{}{}", input.as_deref().unwrap_or(""), if editing { "▏" } else { "" })
                                    })
                                })
                                .child(
                                    div().flex().items_center().gap(px(6.)).pl(if view == View::Tasks && !overview { px(6.) } else { px(12.) }).pr(px(6.)).pb(px(6.))
                                        // Agent/model & reasoning effort pickers in Tasks composer; contextual key hint in other modes.
                                        .child(if view == View::Tasks && !overview {
                                            div()
                                                .flex_1()
                                                .min_w(px(0.))
                                                .flex()
                                                .items_center()
                                                .gap(px(4.))
                                                .child(self.model_picker_trigger(cx))
                                                .child(self.effort_trigger(cx))
                                                .into_any_element()
                                        } else {
                                            div().flex_1().min_w(px(0.)).text_size(px(11.5)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(match view {
                                                View::Board if ranging.is_some() => "Enter 범위 정하기 · 비우고 Enter 범위 없음 · Esc 그만두기",
                                                View::Board if returning.is_some() => "Enter 돌려보내기 · Shift+Enter 줄바꿈 · Esc 그만두기",
                                                View::Board if goal_mode => "Enter 목표 쪼개기 · Esc 편집기로",
                                                View::Board => "Enter 적기 · Esc 편집기로",
                                                View::Chart => "Enter 찾기 · 비우고 Enter 전체 · Esc 편집기로",
                                                View::Memory if naming_note => "Enter 만들고 열기 · Esc 그만두기",
                                                View::Memory => "Enter 찾기 · 비우고 Enter 전체 · Esc 편집기로",
                                                View::Agents if adding_agent && draft_parts.is_empty() => "Enter 다음 단계 · (이름 = 명령 붙여넣기도 가능) · Esc 그만두기",
                                                View::Agents if adding_agent => "Enter 확인 창 열기 · Esc 그만두기",
                                                View::Agents if flow_input.is_some() => if flow_unwatched { "Enter 실행 · 창 없는 가벼운 브라우저 · 비밀값은 가려요" } else { "Enter 실행 · 지금 보는 작업의 브라우저 · 비밀값은 가려요" },
                                                View::Agents if naming_skill && naming_flow && recording_flow && draft_parts.is_empty() => "Enter 다음 단계 · Esc 그만두기",
                                                View::Agents if naming_skill && naming_flow && recording_flow => "Enter 초안 만들고 열기 (설명은 생략 가능) · Esc 그만두기",
                                                View::Agents if naming_skill => "Enter 만들고 열기 · Esc 그만두기",
                                                View::Agents if fetching_skill => "Enter 받아서 검사 · 저장은 확인한 뒤에 · Esc 그만두기",
                                                View::Agents if packing && draft_parts.is_empty() => "Enter 다음 단계 · Esc 그만두기",
                                                View::Agents if packing => "Enter 팩 만들기 (설명은 생략 가능) · Esc 그만두기",
                                                View::Agents if adding_market => "Enter 읽어 보고 더하기 · Esc 그만두기",
                                                View::Agents if searching_skill && searching_mcp => "Enter 스킬 출처·GitHub·MCP 레지스트리에서 한꺼번에 찾기 · Esc 그만두기",
                                                View::Agents if searching_skill => "Enter 출처와 GitHub에서 찾기 · 비우고 Enter 전체 · Esc 그만두기",
                                                View::Agents if searching_mcp => "Enter 레지스트리에서 찾기 · 아무것도 등록하지 않아요 · Esc 그만두기",
                                                View::Agents if naming_profile && draft_parts.is_empty() => "Enter 다음 단계 · Esc 그만두기",
                                                View::Agents if naming_profile && draft_parts.len() == 1 => "위에서 에이전트를 누르거나 입력 후 Enter · Esc 그만두기",
                                                View::Agents if naming_profile => "Enter 저장 (추가 옵션 없으면 비우고 Enter) · Esc 그만두기",
                                                View::Agents if draft_parts.len() < 2 => "Enter 다음 단계 · (이름 = 명령 붙여넣기도 가능) · Esc 그만두기",
                                                View::Agents => "Enter 확인 창 열기 (변수 없으면 비우고 Enter) · Esc 그만두기",
                                                View::Settings if ai_field.is_some() => "Enter 저장 · 비우고 Enter 끄기 · Esc 그만두기",
                                                View::Settings => "Enter 확인 창 열기 · Esc 그만두기",
                                                View::Tasks if overview => "Enter 고른 세션에 보내기 · 일하는 중이면 차례 뒤에 · Esc 편집기로",
                                                _ => "",
                                            }).into_any_element()
                                        })
                                        // Permission toggle right beside Send, where the user acts.
                                        .when(view == View::Tasks && !overview, |v| {
                                            let btn = div()
                                                .id("native-toggle-writable")
                                                .h(px(26.))
                                                .px(px(9.))
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .gap(px(5.))
                                                .rounded(px(ui::CONTROL_RADIUS))
                                                .border_1()
                                                .border_color(c(0x00000000))
                                                .text_size(px(12.))
                                                .text_color(c(if writable { p.fg } else { p.fg2 }))
                                                .when(writable, |v| v.bg(c(p.raised)))
                                                .when(!busy, |v| v.hover(move |s| s.bg(c(p.hover)).text_color(c(p.fg))).focus(move |s| s.border_color(c(p.line_strong))).active(move |s| s.bg(c(p.sunken))).cursor(CursorStyle::PointingHand))
                                                .when(busy, ui::disabled)
                                                .child(ui::icon(if writable { "pencil" } else { "lock" }, 12., if writable { p.ok } else { p.fg3 }))
                                                .child(if writable { "수정 허용" } else { "읽기 전용" })
                                                .tooltip(ui::tip(if busy {
                                                    "작업이 진행 중일 때는 권한을 바꿀 수 없어요"
                                                } else if writable {
                                                    "현재 수정 허용 · 누르면 읽기 전용으로 전환"
                                                } else {
                                                    "현재 읽기 전용 · 누르면 수정 허용으로 전환"
                                                }))
                                                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                                    if let Some(w) = this.workspace.as_mut() {
                                                        if w.busy.is_empty() {
                                                            w.writable = !w.writable;
                                                        }
                                                    }
                                                    cx.stop_propagation();
                                                    cx.notify();
                                                }));
                                            v.child(btn)
                                        })
                                        // Stopping is always within reach: the conversation above scrolls.
                                        .when(view == View::Tasks && !overview && working, |v| v.child(ui::secondary("native-stop-here", "멈추기").tooltip(ui::tip("이 작업의 에이전트를 멈춰요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                            if let Some(w) = this.workspace.as_mut() {
                                                w.stop();
                                            }
                                            cx.stop_propagation();
                                            cx.notify();
                                        }))))
                                        .child(
                                            div()
                                                .id("native-send")
                                                .w(px(30.))
                                                .h(px(30.))
                                                .flex_none()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded(px(ui::CONTROL_RADIUS))
                                                .bg(c(if has_text { p.accent } else { p.raised }))
                                                .when(has_text, |v| v.hover(move |s| s.bg(c(p.accent_hover))).active(|s| s.opacity(0.86)).cursor(CursorStyle::PointingHand))
                                                .when(!has_text, ui::disabled)
                                                .child(ui::icon(match view { View::Chart | View::Memory => "search", View::Board => "plus", View::Settings | View::Agents => "check", _ => "arrow-up" }, 16., if has_text { p.accent_fg } else { p.fg3 }))
                                                .tooltip(ui::tip(match view {
                                                    View::Chart | View::Memory => "찾기 (Enter)",
                                                    View::Board => "추가 (Enter)",
                                                    View::Settings | View::Agents => "확인 (Enter)",
                                                    _ => "보내기 (Enter) · 줄바꿈 (Shift+Enter)",
                                                }))
                                                .on_mouse_down(
                                                    MouseButton::Left,
                                                    cx.listener(|this, _, window, cx| {
                                                        if let Some(w) = this.workspace.as_mut() {
                                                            if w.input.is_some() {
                                                                w.typing = true; w.adding_agent = false;
                                                            }
                                                        }
                                                        if !this.settings_submit(window, cx) {
                                                            this.workspace_submit(cx);
                                                        }
                                                        cx.stop_propagation();
                                                    }),
                                                ),
                                        ),
                                )
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            w.typing = true; w.adding_agent = false;
                                            if w.view == View::Tasks {
                                                w.input.get_or_insert_with(ai::Prompt::chat);
                                            } else {
                                                w.input.get_or_insert_with(Default::default);
                                            }
                                        }
                                        window.focus(&this.native_input_focus);
                                        cx.notify();
                                    }),
                                ),
                        )
                    },
                ),
        )
    }
    /// The box that opens a file by a few letters of its name, over everything else.
    pub fn render_finder(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        self.finder.as_mut()?.refresh();
        let (folder_armed, folder_can_undo) = (self.folder_replace_armed(), self.folder_undo.is_some());
        let finder = self.finder.as_mut()?;
        let p = pal();
        let typed = finder.prompt.text.clone();
        let content = finder.content.is_some();
        let ignore_case = finder.content.as_ref().is_some_and(|s| s.ignore_case);
        let (whole_word, as_regex) = finder.content.as_ref().map(|s| (s.word, s.regex)).unwrap_or_default();
        let (with_replace, replacing, replacement) = (finder.with_replace, finder.replacing, finder.replace.text.clone());
        let folder_search = finder.content.as_ref().is_some_and(|s| s.folder());
        let folder_files = if folder_search { finder.content.as_ref().map_or(0, |s| s.results.hits.iter().map(|h| &h.path).collect::<std::collections::HashSet<_>>().len()) } else { 0 };
        let reading = finder.job.is_some() || finder.content.as_ref().is_some_and(|s| s.waiting());
        let count = finder.hits.len();
        let detail = finder.content.as_ref().map(|s| {
            if !s.results.error.is_empty() { return s.results.error.clone(); }
            format!("{}곳{} · {}{} · 대소문자 {}{}{}",
                count, if s.results.limited { " 이상 (한도에 닿아 일부만 찾았어요)" } else { "" }, if s.regex { "정규식" } else { "글자 그대로" }, if s.word { " · 낱말 단위" } else { "" }, if s.ignore_case { "구분 안 함" } else { "구분" },
                if folder_search { " · 디스크 기준" } else { " · 미저장 내용 포함" },
                if s.results.skipped > 0 { format!(" · 읽지 않은 파일 {}개", s.results.skipped) } else { String::new() })
        });
        let full = !content && finder.truncated;
        let rows: Vec<(usize, String, bool)> = finder.hits.iter().enumerate().skip(if content { finder.at / crate::finder::SHOWN * crate::finder::SHOWN } else { 0 }).take(crate::finder::SHOWN).map(|(i, hit)| (i, finder.files[*hit].clone(), i == finder.at)).collect();
        let entity = cx.entity();
        let focus = self.finder_focus.clone();
        Some(
            div()
                .id("finder-backdrop")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .flex()
                .justify_center()
                .pt(px(64.))
                .bg(gpui::rgba(if crate::theme::name() == "Pado Paper" { 0x0000002e } else { 0x00000059 }))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close_finder(window, cx)))
                .child(
                    div()
                        .id("finder")
                        .key_context("Finder")
                        .track_focus(&self.finder_focus)
                        .on_action(cx.listener(|this, _: &crate::OneCursor, window, cx| this.close_finder(window, cx)))
                        .on_action(cx.listener(|this, _: &crate::Enter, window, cx| this.finder_pick(window, cx)))
                        .on_action(cx.listener(Self::toggle_case))
                        .on_action(cx.listener(Self::toggle_word))
                        .on_action(cx.listener(Self::toggle_regex))
                        // Tab goes between what is looked for and what it becomes.
                        .on_action(cx.listener(|this, _: &crate::Tab, _, cx| { if let Some(f) = this.finder.as_mut().filter(|f| f.with_replace) { f.replacing = !f.replacing; } cx.notify(); }))
                        .on_action(cx.listener(|this, _: &crate::Up, _, cx| { if let Some(f) = this.finder.as_mut() { f.step(-1); } cx.notify(); }))
                        .on_action(cx.listener(|this, _: &crate::Down, _, cx| { if let Some(f) = this.finder.as_mut() { f.step(1); } cx.notify(); }))
                        .on_action(cx.listener(|this, _: &crate::Backspace, _, cx| { if let Some(f) = this.finder.as_mut() { f.field().backspace(); } cx.notify(); }))
                        .on_action(cx.listener(|this, _: &crate::Delete, _, cx| { if let Some(f) = this.finder.as_mut() { f.field().delete(); } cx.notify(); }))
                        .on_action(cx.listener(|this, _: &crate::Left, _, cx| { if let Some(f) = this.finder.as_mut() { f.field().move_cursor(false, false); } cx.notify(); }))
                        .on_action(cx.listener(|this, _: &crate::Right, _, cx| { if let Some(f) = this.finder.as_mut() { f.field().move_cursor(true, false); } cx.notify(); }))
                        .on_action(cx.listener(|this, _: &crate::SelectAll, _, cx| { if let Some(f) = this.finder.as_mut() { let field = f.field(); field.selection = 0..field.text.encode_utf16().count(); } cx.notify(); }))
                        .on_action(cx.listener(|this, _: &crate::Paste, _, cx| {
                            // A path copied from somewhere else: its first line.
                            if let Some(text) = cx.read_from_clipboard().and_then(|i| i.text()) {
                                if let Some(f) = this.finder.as_mut() {
                                    f.field().replace(None, text.lines().next().unwrap_or(""), None, false);
                                }
                                cx.notify();
                            }
                        }))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .w(px(620.))
                        .max_w(gpui::relative(0.92))
                        .h_auto()
                        .mb_auto()
                        .flex()
                        .flex_col()
                        .bg(c(p.raised))
                        .border_1()
                        .border_color(c(p.line_strong))
                        .rounded(px(12.))
                        .shadow_lg()
                        .overflow_hidden()
                        .child(
                            div().relative().h(px(46.)).flex_none().flex().items_center().gap(px(10.)).px(px(14.)).border_b_1().border_color(c(p.line))
                                .child(
                                    canvas(|_, _, _| (), move |bounds, _, window, cx| {
                                        entity.update(cx, |editor, _| editor.finder_bounds = Some(bounds));
                                        window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                                    })
                                    .absolute()
                                    .size_full(),
                                )
                                .child(ui::icon("search", 16., p.fg3))
                                .child(div().id("finder-query").flex_1().min_w(px(0.)).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(f) = this.finder.as_mut() { f.replacing = false; } cx.notify(); })).text_size(px(14.)).whitespace_nowrap().overflow_hidden().text_color(c(if typed.is_empty() { p.fg4 } else { p.fg })).child(if typed.is_empty() && content && replacing { if folder_search { "폴더 전체에서 찾을 내용".to_string() } else { "파일 안에서 찾을 내용".to_string() } } else if typed.is_empty() { if content { if folder_search { "▏폴더 전체에서 찾을 내용".to_string() } else { "▏파일 안에서 찾을 내용".to_string() } } else { "▏파일 이름 몇 글자".to_string() } } else { format!("{typed}▏") }))
                                .when(content, |v| v.child(ui::segment("finder-case", "Aa", !ignore_case).tooltip(ui::tip("대소문자 구분 (Alt+C)")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { cx.stop_propagation(); this.toggle_case(&crate::ToggleCase, window, cx); }))))
                                .when(content, |v| v.child(ui::segment("finder-word", "낱말", whole_word).tooltip(ui::tip("낱말 단위로만 (Alt+W)")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { cx.stop_propagation(); this.toggle_word(&crate::ToggleWord, window, cx); }))))
                                .when(content, |v| v.child(ui::segment("finder-regex", ".*", as_regex).tooltip(ui::tip("정규식으로 읽기 (Alt+R) · 바꿀 글에 ${1}, ${2}로 묶음을 쓸 수 있어요 ($ 자체는 $$)")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { cx.stop_propagation(); this.toggle_regex(&crate::ToggleRegex, window, cx); }))))
                                .when(content && !with_replace, |v| v.child(ui::secondary("finder-replace-open", "바꾸기").tooltip(ui::tip("찾아서 바꾸기 (Ctrl+H)")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { cx.stop_propagation(); if let Some(f) = this.finder.as_mut() { f.with_replace = true; f.replacing = true; } cx.notify(); }))))
                                .child(ui::kbd("Esc")),
                        )
                        // What each match becomes. In the open file one undo takes it back; in the
                        // folder it is written to disk, on a second press, and can be taken back here.
                        .when(content && with_replace, |v| v.child(
                            div().h(px(42.)).flex_none().flex().items_center().gap(px(10.)).px(px(14.)).border_b_1().border_color(c(p.line))
                                .child(ui::icon("arrow-up", 16., p.fg3).with_transformation(Transformation::rotate(gpui::percentage(0.25))))
                                .child(div().id("finder-replacement").flex_1().min_w(px(0.)).text_size(px(14.)).whitespace_nowrap().overflow_hidden().text_color(c(if replacement.is_empty() { p.fg4 } else { p.fg }))
                                    .child(if replacement.is_empty() { format!("{}바꿀 글 (비우면 지워요)", if replacing { "▏" } else { "" }) } else { format!("{replacement}{}", if replacing { "▏" } else { "" }) })
                                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(f) = this.finder.as_mut() { f.replacing = true; } cx.notify(); })))
                                .when(!folder_search, |v| v
                                    .child(ui::secondary("finder-replace-one", "바꾸기").tooltip(ui::tip("고른 곳 하나 (바꿀 글 칸에서 Enter)")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { cx.stop_propagation(); this.replace_hits(false, cx); })))
                                    .child(ui::secondary("finder-replace-all", format!("모두 바꾸기 ({count}곳)")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { cx.stop_propagation(); this.replace_hits(true, cx); }))))
                                .when(folder_search && folder_can_undo, |v| v.child(ui::secondary("finder-folder-undo", "방금 것 되돌리기").tooltip(ui::tip("마지막 폴더 바꾸기를 되돌려요. 그 뒤에 바뀐 파일은 그대로 둬요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { cx.stop_propagation(); this.undo_folder_replace(cx); }))))
                                .when(folder_search, |v| v.child(if folder_armed { ui::primary("finder-folder-replace", format!("한 번 더: 파일 {folder_files}개를 바꿔요")) } else { ui::secondary("finder-folder-replace", format!("폴더에서 모두 바꾸기 ({count}곳)")) }
                                    .tooltip(ui::tip("디스크의 파일을 바꿔요. 탭에 열린 파일과, 찾은 뒤 달라진 파일은 건너뛰어요"))
                                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { cx.stop_propagation(); this.replace_in_folder(cx); })))),
                        ))
                        .child(
                            div().p(px(6.)).flex().flex_col()
                                .when(rows.is_empty(), |v| v.child(div().p(px(8.)).text_color(c(p.fg3)).child(if reading { "찾는 중이에요…" } else if content { "맞는 내용이 없어요." } else { "맞는 파일이 없어요." })))
                                .children(rows.into_iter().map(|(i, path, on)| {
                                    let (folder, name) = match path.rsplit_once('/').filter(|_| !content) {
                                        Some((folder, name)) => (folder.to_string(), name.to_string()),
                                        None => (String::new(), path.clone()),
                                    };
                                    div()
                                        .id(("finder-row", i))
                                        .h(px(32.))
                                        .flex()
                                        .items_center()
                                        .gap(px(9.))
                                        .px(px(10.))
                                        .rounded(px(7.))
                                        .text_color(c(if on { p.fg } else { p.fg2 }))
                                        .when(on, |v| v.bg(c(p.hover)))
                                        .hover(move |s| s.bg(c(p.hover)).text_color(c(p.fg)))
                                        .cursor(CursorStyle::PointingHand)
                                        .child(ui::file_icon(&name))
                                        .child(div().min_w(px(0.)).when(content, |v| v.flex_1().overflow_hidden().text_ellipsis()).when(!content, |v| v.flex_none()).whitespace_nowrap().child(name))
                                        .when(!content, |v| v.child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(folder)))
                                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                            if let Some(f) = this.finder.as_mut() {
                                                f.at = i;
                                            }
                                            cx.stop_propagation();
                                            this.finder_pick(window, cx);
                                        }))
                                }))
                                .when_some(detail, |v, detail| v.child(div().px(px(10.)).py(px(6.)).text_size(px(11.)).text_color(c(p.fg3)).child(detail).child(if with_replace { "↑↓ 결과 이동 · Tab 칸 옮기기 · 바꿀 글 칸에서 Enter 하나 바꾸기 · Esc 닫기" } else { "↑↓ 결과 이동 · Enter 열기 · Alt+C 대소문자 · Alt+W 낱말 · Alt+R 정규식 · Esc 닫기" })))
                                .when(full, |v| v.child(div().px(px(10.)).pt(px(6.)).text_size(px(11.5)).text_color(c(p.fg4)).child(format!("목록을 일부만 읽었어요 (항목 {}개·3초까지).", crate::finder::LIMIT)))),
                        ),
                ),
        )
    }
    pub fn open_project(&mut self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("프로젝트 열기".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                if let Some(path) = paths.first() {
                    let path = path.clone();
                    let _ = this.update(cx, |this, cx| {
                        if !this.can_close(cx) {
                            return;
                        }
                        if let Some(w) = this.workspace.as_mut() {
                            match w.set_root(path.clone()) {
                                Ok(()) => {
                                    while !this.tabs.paths().is_empty() {
                                        this.finish_close(0, cx);
                                    }
                                    this.tree = Some(pado_editor::Tree::new(&path));
                                }
                                Err(e) => w.error = e,
                            }
                        }
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }
}
