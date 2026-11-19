//! The tasks view: the conversation, its tabs and the model picker.
use super::*;

impl Editor {
    pub(super) fn task_tabs(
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
    /// Compact trigger placed in the composer footer so agent/model/effort are always one click away.
    pub(super) fn model_picker_trigger(&self, cx: &mut Context<Self>) -> AnyElement {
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
    pub(super) fn effort_trigger(&self, cx: &mut Context<Self>) -> AnyElement {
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
    pub(super) fn model_picker_sheet(&self, cx: &mut Context<Self>) -> AnyElement {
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
    /// The tasks view: the selected task's conversation, or every session as a card.
    pub(super) fn tasks_view(&self, v: Stateful<Div>, active: &Option<serde_json::Value>, tasks: Vec<(String, String, bool)>, talk: Option<Vec<(u8, String)>>, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(w) = self.workspace.as_ref() else { return v };
        let view = w.view;
        let p = pal();
        // Who may be asked to read the selected task's last checked turn.
        let turn_reviewers = active.as_ref().and_then(|t| t["id"].as_str()).and_then(|id| w.reviewers_for(id).map(|(_, who)| (id.to_string(), who)));
        // Whether the last turn check's tests can be run again, and whether they are running now.
        let turn_retest = active.as_ref().and_then(|t| t["id"].as_str()).filter(|id| w.can_retest(id).is_some()).map(String::from);
        let retesting = active.as_ref().and_then(|t| t["id"].as_str()).is_some_and(|id| w.retesting.as_deref() == Some(id));
        let selected = w.selected.clone();
        let (browser_tool, desktop_tool) = (w.browser, w.desktop);
        // Looked for only while the options are open: whether there is a driver to turn on.
        let (desktop_ready, desktop_fetching) = (self.chat_options && pado_core::desktop::driver(&*w.host).is_some(), w.desktop_fetching);
        let (copy_new, copy_ok) = (w.copy_new, w.copy_ok);
        // What goes before the next message: the user's recent work (its length), and how many
        // files other tasks changed that the selected one read.
        let (recent_on, recent_len) = (w.recent_context, w.recent_block().chars().count());
        let notices = selected.as_deref().map(|id| w.files.pending(id)).unwrap_or(0);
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
        let agent = w.agent.clone();
        // What it is called on screen: a registered agent's label rather than its id.
        let agent_name = crate::acp::label(&agent);
        let busy = tasks.iter().any(|t| t.2);
        let working = w.selected_busy();
        let overview = w.overview && view == View::Tasks;
        let cards = if overview { w.sessions() } else { vec![] };
        let width = self.panel_width;
        let chat_options = self.chat_options;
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
        .child(div().flex().items_center().gap(px(10.))
            .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child(match (recent_on, recent_len) {
                (false, _) => "최근 문맥 포함 안 함".to_string(),
                (true, 0) => "최근 문맥 포함 (지금은 붙일 것 없음)".to_string(),
                (true, n) => format!("최근 문맥 포함 ({n}자)"),
            }))
            .when(notices > 0, |v| v.child(ui::pill(format!("파일 바뀜 알림 {notices}건"), p.warn)))
            .child(ui::segmented()
                .child(ui::segment("native-recent-off", "끔", !recent_on).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.set_recent_context(false); } cx.notify(); })))
                .child(ui::segment("native-recent-on", "켬", recent_on).tooltip(ui::tip("보내는 메시지 앞에 지금 보는 곳·오류·최근 고친 파일·터미널 명령의 끝을 2,000자 안으로 붙여요 · 비밀값은 가려요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.set_recent_context(true); } cx.notify(); })))))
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
    }
}
