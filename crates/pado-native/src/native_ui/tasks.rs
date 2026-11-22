//! The tasks view: the conversation, its tabs and the model picker.
use crate::i18n;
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
                                        // What it said before (a copy left) is put right once it goes.
                                        match w.remove_task(&close) {
                                            Ok(()) => w.error.clear(),
                                            Err(e) => w.error = e,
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
        // The agent's name is kept whole; what follows it gives way first in a narrow panel.
        let (name, rest) = if w.compare_picks.len() >= 2 {
            (i18n::tr!("tasks.compare_n", n = w.compare_picks.len()), String::new())
        } else {
            (crate::acp::label(&kind).to_string(), [
                models.iter().find(|(id, _)| *id == model).map(|(_, name)| name.clone()),
                (!w.role.is_empty()).then(|| i18n::tr!("tasks.role_n", role = w.role)),
                (w.time_limit > 0).then(|| i18n::tr!("tasks.within", v = ui::seconds_text(w.time_limit))),
            ]
            .into_iter()
            .flatten()
            .map(|part| format!(" · {part}"))
            .collect::<String>())
        };
        let tip = if other_advised { i18n::t("tasks.picker.advised.tip") } else { i18n::t("tasks.picker.tip") };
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
            .tooltip(ui::tip_owned(format!("{name}{rest}
{tip}")))
            .child(ui::provider_icon(&kind, 13., if open { p.fg } else { p.fg2 }))
            .child(div().flex_none().whitespace_nowrap().child(name))
            .when(!rest.is_empty(), |v| v.child(div().min_w(px(0.)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(rest)))
            .when(other_advised, |v| v.child(ui::dot(p.accent)))
            .child(ui::icon(if open { "chevron-down" } else { "chevron-right" }, 12., p.fg3))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                // As Ctrl+/ does: the sheet takes the arrows and Enter, wherever the focus was.
                if let Some(w) = this.workspace.as_mut() {
                    let on = !w.picking;
                    w.set_picking(on);
                }
                window.focus(&this.native_input_focus);
                cx.stop_propagation();
                cx.notify();
            }))
            .into_any_element()
    }
    /// One-click reasoning effort pill in the composer footer for Codex. `compact` while the task
    /// works: the bars alone, the level in the tooltip.
    pub(super) fn effort_trigger(&self, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let p = pal();
        let Some(w) = self.workspace.as_ref().filter(|w| w.agent == "codex") else {
            return div().into_any_element();
        };
        let effort = w.agent_effort.get("codex").cloned().unwrap_or_default();
        let (level, label, next) = match effort.as_str() {
            "low" => (1u8, "Low", "medium"),
            "medium" => (2, "Medium", "high"),
            "high" => (3, "High", ""),
            _ => (0, i18n::t("tasks.effort.default"), "low"),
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
            .tooltip(ui::tip_owned(if compact { format!("{label} · {}", i18n::t("tasks.effort.tip")) } else { i18n::t("tasks.effort.tip").to_string() }))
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
            .when(!compact, |v| v.child(label))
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
                    (s.avg_tokens > 0).then(|| i18n::tr!("tasks.tokens_n", v = ui::tokens_text(s.avg_tokens))),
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
                    .child(div().flex_1().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(c(p.fg2)).child(i18n::t("tasks.director.title")))
                    .child(div().text_size(px(11.)).text_color(c(p.fg4)).child(i18n::t("tasks.director.history"))))
                .child(match advice.clone() {
                    None => ui::muted(i18n::t("tasks.director.too_little")).text_size(px(11.5)).into_any_element(),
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
                                                .child(i18n::t("tasks.director.applied"))
                                                .into_any_element()
                                        } else {
                                            ui::secondary("native-director-take", i18n::t("tasks.director.take.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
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
                                                .child(if more == 5 { i18n::t("tasks.director.fold.btn") } else { i18n::t("tasks.director.why.btn") })
                                                .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                                    if let Some(w) = this.workspace.as_mut() {
                                                        w.picker_more = if w.picker_more == 5 { 0 } else { 5 };
                                                    }
                                                    cx.notify();
                                                })))))
                                    })
                                    .when_some(advice_limit.clone().filter(|s| s.ratio() >= 0.8), |v, s| v.child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.warn)).child(i18n::tr!("tasks.director.near_limit", v = crate::acp::label(&a.pick.agent), v2 = (s.ratio() * 100.0).round() as u64))))
                                    .child(div().text_size(px(11.)).text_color(c(p.fg4)).child(i18n::t("tasks.director.only_advice")))
                                    .into_any_element()
                            }
                        })
                        .when(!advised.too_slow.is_empty(), |v| {
                            let names: Vec<String> = advised.too_slow.iter().map(|(pk, secs)| i18n::tr!("tasks.director.slow_item", advised_agent_name = advised_agent_name(&pk.agent, &pk.model), v = ui::seconds_text(*secs))).collect();
                            v.child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.warn)).child(i18n::tr!("tasks.director.too_slow", v = names.join(", "))))
                        })
                        .when(!advised.left_out.is_empty(), |v| {
                            let mut agents: Vec<String> = advised.left_out.iter().map(|pk| crate::acp::label(&pk.agent)).collect();
                            agents.dedup();
                            v.child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.warn)).child(i18n::tr!("tasks.director.full", v = agents.join(", "))))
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
                            .tooltip(ui::tip_owned(if ready { label } else { i18n::tr!("tasks.picker.not_ready", label = label) }))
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
                        .child(div().flex_1().text_size(px(11.5)).text_color(c(p.fg3)).child(i18n::t("tasks.picker.model_label")))
                        .when(acp, |v| v.child(div().id("native-models-reread").px(px(7.)).py(px(2.)).rounded(px(6.)).text_size(px(11.)).text_color(c(p.fg2))
                            .hover(move |s| s.bg(c(p.hover)).text_color(c(p.fg)))
                            .active(move |s| s.bg(c(p.sunken)))
                            .cursor(CursorStyle::PointingHand)
                            .tooltip(ui::tip(i18n::t("tasks.picker.models.tip")))
                            .child(if reading { i18n::t("ui.loading") } else if models.is_empty() { i18n::t("tasks.picker.read_models.btn") } else { i18n::t("ui.memory.reload.btn") })
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut().filter(|w| !w.models_reading) {
                                    if let Err(e) = w.read_agent_models(&kind_for_read) {
                                        w.error = e;
                                    }
                                }
                                cx.notify();
                            })))))
                    .when(kind == "codex", |v| v.child(ui::muted(i18n::t("tasks.picker.codex_models")).text_size(px(12.))))
                    .when(kind != "codex" && !(acp && models.is_empty()), |v| v.child(
                        row("native-model-none", 0, i18n::t("tasks.picker.agent_chooses").into(), detail(""), model.is_empty()).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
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
                    .when(acp && models.is_empty(), |v| v.child(ui::muted(if reading { i18n::t("tasks.picker.asking_models") } else { i18n::t("tasks.picker.models_unread") }).text_size(px(12.))))
                    .when(kind == "codex", |v| v.child(ui::section(i18n::t("tasks.picker.effort_section")))
                        .child(ui::segmented().w_full().children([("", i18n::t("tasks.picker.cli_default.btn")), ("low", "Low"), ("medium", "Medium"), ("high", "High")].into_iter().enumerate().map(|(i, (value, label))| {
                            ui::segment(("native-effort", i), label, effort == value).flex_1().justify_center().on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.choose_effort("codex", value);
                                }
                                cx.notify();
                            }))
                        })))
                        .child(ui::muted(i18n::t("tasks.picker.effort_note")).text_size(px(11.5))))
                    .child(div().flex().flex_wrap().gap(px(6.))
                        .children([
                            (1u8, i18n::t("tasks.picker.compare.tab"), if compare_picks.len() >= 2 { i18n::tr!("tasks.picker.compare_n", n = compare_picks.len()) } else { i18n::t("common.off.btn").to_string() }, copy_ok && together.len() >= 2, false),
                            (2, i18n::t("tasks.picker.limit.tab"), limit.as_ref().map(|s| format!("{}%", (s.ratio() * 100.0).round() as u64)).unwrap_or_else(|| i18n::t("tasks.picker.unknown").to_string()), true, limit.as_ref().is_some_and(|s| s.ratio() >= 0.8)),
                            (3, i18n::t("tasks.picker.role.tab"), if role.is_empty() { i18n::t("tasks.none").to_string() } else { role.clone() }, !roles.is_empty(), false),
                            (4, i18n::t("tasks.picker.time.tab"), if time_limit > 0 { ui::seconds_text(time_limit) } else { i18n::t("tasks.none").to_string() }, true, false),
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
                        .child(ui::section(i18n::t("tasks.picker.compare.tab")))
                        .child(ui::muted(i18n::t("tasks.picker.compare_note")).text_size(px(11.5)))
                        .child(ui::segmented().flex_wrap().max_w_full().children(together.iter().enumerate().map(|(i, (id, name, on))| {
                            let kind = id.clone();
                            ui::segment(("native-compare-pick", i), name.clone(), *on).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.toggle_compare(&kind); } cx.notify(); }))
                        }))))
                    .when(more == 2, |v| v
                    .child(ui::section(i18n::t("tasks.picker.limit.tab")))
                    .child(if !reported.is_empty() {
                        // The agent's own account: a share of each window and when it starts over.
                        div().flex().flex_col().gap(px(8.))
                            .children(reported.iter().map(|win| {
                                let near = win.used >= 0.8;
                                let name = if win.hours >= 168 { i18n::t("tasks.window.week").to_string() } else { i18n::tr!("tasks.window.hours", hours = win.hours) };
                                div().flex().flex_col().gap(px(4.))
                                    .child(div().flex().items_center().gap(px(8.))
                                        .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).child(i18n::tr!("tasks.window.used", name = name, v = (win.used * 100.0).round() as u64)))
                                        .when_some(win.resets_at, |v, at| v.child(div().text_size(px(11.5)).text_color(c(p.fg3)).child(i18n::tr!("tasks.window.resets", v = ui::until_text(at.saturating_sub(now_ms)))))))
                                    .child(div().h(px(4.)).w_full().rounded(px(2.)).bg(c(p.line)).child(div().h_full().w(relative(win.used.clamp(0.0, 1.0) as f32)).rounded(px(2.)).bg(c(if near { p.warn } else { p.fg2 }))))
                                    .when(near, |v| v.child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.warn)).child(i18n::t("tasks.window.near"))))
                            }))
                            .child(div().flex().items_center().gap(px(6.)).child(ui::pill(i18n::t("tasks.window.from_cli"), p.fg3)).child(div().text_size(px(11.)).text_color(c(p.fg4)).child(i18n::t("tasks.window.account"))))
                            .into_any_element()
                    } else { match limit.clone() {
                        None => ui::muted(i18n::t("tasks.window.unknown")).text_size(px(11.5)).into_any_element(),
                        Some(s) => {
                            let ratio = s.ratio();
                            let near = ratio >= 0.8;
                            div().flex().flex_col().gap(px(5.))
                                .child(div().flex().items_center().gap(px(8.))
                                    .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).child(i18n::tr!("tasks.window.own", v = if s.hours >= 168 { i18n::t("tasks.window.week").to_string() } else { i18n::tr!("tasks.window.hours", hours = s.hours) }, v2 = ui::tokens_text(s.spent), v3 = ui::tokens_text(s.tokens), v4 = (ratio * 100.0).round() as u64)))
                                    .child(ui::pill(if s.source == pado_core::limits::Source::User { i18n::t("tasks.window.set_by_you") } else { i18n::t("tasks.window.estimated") }, p.fg3)))
                                .child(div().h(px(4.)).w_full().rounded(px(2.)).bg(c(p.line)).child(div().h_full().w(relative(ratio.clamp(0.0, 1.0) as f32)).rounded(px(2.)).bg(c(if near { p.warn } else { p.fg2 }))))
                                .when(near, |v| v.child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.warn)).child(i18n::t("tasks.window.near"))))
                                .child(div().text_size(px(11.)).line_height(px(16.)).text_color(c(p.fg4)).child(i18n::t("tasks.window.pado_only")))
                                .into_any_element()
                        }
                    } })
                    .when(reported.is_empty(), |v| v.child(div().flex().flex_col().gap(px(6.))
                        .child(ui::segmented().w_full().children([(i18n::t("tasks.none"), 0u64), (i18n::t("tasks.limit.100k.btn"), 100_000), (i18n::t("tasks.limit.500k.btn"), 500_000), (i18n::t("tasks.limit.1m.btn"), 1_000_000), (i18n::t("tasks.limit.5m.btn"), 5_000_000)].into_iter().enumerate().map(|(i, (label, tokens))| {
                            let (agent, hours) = (kind.clone(), own_limit.as_ref().map(|s| s.hours).unwrap_or(pado_core::limits::DEFAULT_HOURS));
                            let on = own_limit.as_ref().map_or(0, |s| s.tokens) == tokens;
                            ui::segment(("native-limit-tokens", i), label, on).flex_1().justify_center().on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.choose_limit(&agent, tokens, hours);
                                }
                                cx.notify();
                            }))
                        })))
                        .when(own_limit.is_some(), |v| v.child(ui::segmented().w_full().children([(i18n::t("tasks.limit.5h.btn"), 5u64), (i18n::t("tasks.limit.24h.btn"), 24), (i18n::t("tasks.window.week"), 168)].into_iter().enumerate().map(|(i, (label, hours))| {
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
                        .child(ui::section(i18n::t("tasks.picker.role.tab")))
                        .child(ui::muted(i18n::t("tasks.role.note")).text_size(px(11.5)))
                        .child(ui::picker_row_with(("native-role-pick", 0usize), i18n::t("tasks.none"), "", role.is_empty()).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.choose_role(""); } cx.notify(); })))
                        .children(roles.iter().enumerate().map(|(i, name)| {
                            let (pick, detail) = (name.clone(), role_stats.iter().find(|(r, ..)| r == name).map(|(_, seen, good)| format!("{good}/{seen}")).unwrap_or_else(|| i18n::t("tasks.role.no_history").to_string()));
                            ui::picker_row_with(("native-role-pick", i + 1), name.clone(), detail, *name == role).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.choose_role(&pick); } cx.notify(); }))
                        })))
                    .when(more == 4, |v| v
                    .child(ui::section(i18n::t("tasks.picker.time.tab")))
                    .child(ui::muted(i18n::t("time.note")).text_size(px(11.5)))
                    .child(ui::segmented().w_full().children([(i18n::t("tasks.none"), 0u64), (i18n::t("time.5m.btn"), 300), (i18n::t("time.15m.btn"), 900), (i18n::t("time.30m.btn"), 1800), (i18n::t("time.1h.btn"), 3600)].into_iter().enumerate().map(|(i, (label, seconds))| {
                        ui::segment(("native-time-limit", i), label, time_limit == seconds).flex_1().justify_center().on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.choose_time_limit(seconds);
                            }
                            cx.notify();
                        }))
                    }))))
                    .child(div().pt(px(6.)).mt(px(2.)).border_t_1().border_color(c(p.line)).flex().flex_wrap().items_center().gap(px(10.)).text_size(px(11.)).text_color(c(p.fg4))
                        .child(div().flex().items_center().gap(px(4.)).child(ui::kbd("←→")).child(i18n::t("tasks.picker.keys.provider")))
                        .child(div().flex().items_center().gap(px(4.)).child(ui::kbd("↑↓")).child(i18n::t("tasks.picker.keys.model")))
                        .child(div().flex().items_center().gap(px(4.)).child(ui::kbd("Enter")).child(i18n::t("tasks.picker.keys.confirm")))
                        .child(div().flex().items_center().gap(px(4.)).child(ui::kbd("Esc")).child(i18n::t("tasks.picker.keys.close"))))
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
            let said = if working { i18n::t("tasks.score.working").to_string() } else { match table.ahead { None => i18n::t("tasks.score.tie").to_string(), Some(i) if changed == 1 => i18n::tr!("tasks.score.only_changed", v = table.names[i]), Some(i) => i18n::tr!("tasks.score.ahead", v = table.names[i]) } };
            let rows: Vec<(String, bool, Vec<(String, bool)>)> = table.scores.iter().enumerate().map(|(i, s)| {
                use pado_board::scoring::TestOutcome;
                let tested = table.scores.iter().any(|s| s.tests != TestOutcome::None);
                let mut cells = if tested { vec![(match s.tests { TestOutcome::Pass => i18n::t("tasks.score.tests_pass"), TestOutcome::Fail => i18n::t("tasks.score.tests_fail"), TestOutcome::Timeout => i18n::t("tasks.score.tests_timeout"), TestOutcome::None => i18n::t("tasks.score.tests_none") }.to_string(), table.best[0].contains(&i))] } else { vec![] };
                cells.extend(vec![
                    (if s.danger + s.warn > 0 { i18n::tr!("tasks.score.risk", danger = s.danger, warn = s.warn) } else { i18n::t("tasks.score.no_risk").to_string() }, table.best[1].contains(&i)),
                    (if s.files == 0 { i18n::t("tasks.score.no_change").to_string() } else { match s.lines { Some(l) => i18n::tr!("tasks.score.files_lines", files = s.files, added = l.added, removed = l.removed), None => i18n::tr!("tasks.score.files", files = s.files) } }, table.best[2].contains(&i)),
                    (if s.seconds > 0 { duration(s.seconds) } else { "–".to_string() }, table.best[3].contains(&i)),
                    (match s.tokens { Some(n) => i18n::tr!("tasks.score.tokens", v = crate::workspace::count_text(n), v2 = if s.cached > 0 { i18n::tr!("tasks.score.cached", v = crate::workspace::count_text(s.cached)) } else { String::new() }), None => i18n::t("tasks.score.tokens_none").to_string() }, table.best[4].contains(&i)),
                ]);
                if table.scores.iter().any(|s| s.review.is_some()) {
                    cells.push((match s.review { Some((0, 0)) => i18n::t("tasks.score.review_clean").to_string(), Some((must, should)) => i18n::tr!("tasks.score.review", must = must, should = should), None => i18n::t("tasks.score.review_none").to_string() }, table.best[5].contains(&i)));
                }
                (table.names[i].clone(), table.ahead == Some(i), cells)
            }).collect();
            (said, rows)
        });
        let (leftovers, leftover_note) = (w.leftovers.len(), w.leftover_note.clone());
        // The selected task's copy: (task, state, what the last bringing-in said, whether that was a problem).
        let copy = w.active().and_then(|t| Some((t["id"].as_str()?.to_string(), t["worktree"]["state"].as_str()?.to_string(), t["worktree"]["result"]["text"].as_str().unwrap_or("").to_string(), t["worktree"]["result"]["tone"] == "error")));
        let profile_label = w.profiles.iter().find(|p| p.id == w.profile).map(|p|p.name.clone()).unwrap_or_else(|| if w.profile.is_empty() { i18n::t("tasks.none").into() } else { i18n::t("tasks.profile.missing").into() });
        // Who works on the selected task, as it is called on screen: a registered agent's label
        // rather than its id.
        let agent_name = crate::acp::label(w.selected_agent());
        let busy = tasks.iter().any(|t| t.2);
        let working = w.selected_busy();
        let working_for = active.as_ref().and_then(|t| t["state"]["turnStart"].as_u64()).filter(|_| working).map(|start| crate::workspace::now_ms().saturating_sub(start) / 1000);
        let overview = w.overview && view == View::Tasks;
        let cards = if overview { w.sessions() } else { vec![] };
        let width = self.panel_width;
        let chat_options = self.chat_options;
        v.when(busy, |v| v.child(
            div().flex().items_center().gap(px(8.))
                .child(ui::destructive("native-stop", i18n::t("ui.stop.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.stop();
                    }
                    cx.notify();
                }))),
        ))
        .when(chat_options, |v| v.child(div().flex().gap(px(6.)).items_center()
            .child(ui::secondary("native-profile", i18n::tr!("tasks.profile.btn", profile_label = profile_label)).tooltip(ui::tip(i18n::t("tasks.profile.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { if let Err(e) = w.cycle_profile(None) { w.error = e; } } cx.notify(); })))
            .child(ui::ghost("native-profile-reload", i18n::t("tasks.profile.reload.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.refresh_profiles(); } cx.notify(); }))))
        .when(profile_label != i18n::t("tasks.none"), |v| v.child(ui::muted(i18n::t("tasks.profile.note")))))
        .when(leftovers > 0, |v| v.child(ui::card().gap(px(7.)).border_color(c(p.warn_line))
            .child(div().text_size(px(12.5)).line_height(px(19.)).child(i18n::tr!("tasks.leftovers.text", leftovers = leftovers)))
            .child(div().flex().items_center().gap(px(6.))
                .child(ui::secondary("native-leftovers-keep", i18n::t("tasks.leftovers.keep.btn")).tooltip(ui::tip(i18n::t("tasks.leftovers.keep.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        if let Err(e) = w.settle_leftovers(true) {
                            w.error = e;
                        }
                    }
                    cx.notify();
                })))
                .child(ui::destructive("native-leftovers-drop", i18n::t("dialog.stale_copies.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.drop_leftovers_dialog(window, cx)))))))
        .when(leftovers == 0 && !leftover_note.is_empty(), |v| v.child(div().text_size(px(12.)).text_color(c(p.fg3)).child(leftover_note.clone())))
        .when(chat_options, |v| v.child(div().flex().items_center().gap(px(10.))
            .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child(i18n::t("tasks.tools.browser")))
            .child(ui::segmented()
                .child(ui::segment("native-browser-off", i18n::t("common.off.btn"), !browser_tool).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.browser = false; } cx.notify(); })))
                .child(ui::segment("native-browser-on", i18n::t("common.on.btn"), browser_tool).tooltip(ui::tip(i18n::t("tasks.tools.browser_on.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.browser = true; } cx.notify(); })))))
        .when(chat_options, |v| v.child(div().flex().items_center().gap(px(10.))
            .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child(i18n::t("tasks.tools.desktop")))
            .when(!desktop_ready, |v| v.child(ui::secondary("native-desktop-fetch", if desktop_fetching { i18n::t("tasks.tools.fetching.btn") } else { i18n::t("tasks.tools.fetch.btn") }).tooltip(ui::tip(i18n::t("tasks.tools.fetch.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.fetch_desktop_dialog(window, cx)))))
            .when(desktop_ready, |v| v.child(ui::segmented()
                .child(ui::segment("native-desktop-off", i18n::t("common.off.btn"), !desktop_tool).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.desktop = false; } cx.notify(); })))
                .child(ui::segment("native-desktop-on", i18n::t("common.on.btn"), desktop_tool).tooltip(ui::tip(i18n::t("tasks.tools.desktop_on.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        if pado_core::desktop::driver(&*w.host).is_some() {
                            w.desktop = true;
                        } else {
                            w.error = crate::workspace::desktop_missing().into();
                        }
                    }
                    cx.notify();
                })))))))
        .when(copy_ok, |v| v.child(div().flex().items_center().gap(px(10.))
            .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child(i18n::t("tasks.place.label")))
            .child(ui::segmented()
                .child(ui::segment("native-place-folder", i18n::t("tasks.place.folder.btn"), !copy_new).tooltip(ui::tip(i18n::t("tasks.place.folder.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.copy_new = false; } cx.notify(); })))
                .child(ui::segment("native-place-copy", i18n::t("tasks.place.copy.btn"), copy_new).tooltip(ui::tip(i18n::t("tasks.place.copy.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.copy_new = true; } cx.notify(); })))))))
        .child(div().flex().items_center().gap(px(10.))
            // One line beside the notices: what doesn't fit ends in "…", and is whole in the tooltip.
            .child({
                let label = match (recent_on, recent_len) {
                    (false, _) => i18n::t("tasks.recent.off").to_string(),
                    (true, 0) => i18n::t("tasks.recent.empty").to_string(),
                    (true, n) => i18n::tr!("tasks.recent.n", n = n),
                };
                div().id("native-recent-label").flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).whitespace_nowrap().overflow_hidden().text_ellipsis().tooltip(ui::tip_owned(label.clone())).child(label)
            })
            .when(notices > 0, |v| v.child(ui::pill(i18n::tr!("tasks.recent.notices", notices = notices), p.warn)))
            .child(ui::segmented()
                .child(ui::segment("native-recent-off", i18n::t("common.off.btn"), !recent_on).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.set_recent_context(false); } cx.notify(); })))
                .child(ui::segment("native-recent-on", i18n::t("common.on.btn"), recent_on).tooltip(ui::tip(i18n::t("tasks.recent.on.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.set_recent_context(true); } cx.notify(); })))))
        .when(!tasks.is_empty(), |v| v.child(div().flex().items_center().gap(px(10.))
            .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child(i18n::tr!("tasks.sessions_n", n = tasks.len())))
            .child(ui::segmented()
                .child(ui::segment("native-view-talk", i18n::t("tasks.view.talk.btn"), !overview).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.overview = false; } cx.notify(); })))
                .child(ui::segment("native-view-all", i18n::t("tasks.view.all.btn"), overview).tooltip(ui::tip(i18n::t("tasks.view.all.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.overview = true; } cx.notify(); }))))))
        .when(overview && cards.is_empty(), |v| v.child(ui::muted(i18n::t("tasks.overview.empty"))))
        .when(overview, |v| v.children(cards.into_iter().enumerate().map(|(i, card)| {
            let (pick, open, stop, clear) = (card.id.clone(), card.id.clone(), card.id.clone(), card.id.clone());
            let (dot, status) = match card.status.as_str() {
                "running" => (p.accent, i18n::t("tasks.state.running")),
                "waiting" => (p.warn, i18n::t("tasks.state.waiting")),
                "error" => (p.err, i18n::t("tasks.state.error")),
                _ => (p.fg4, i18n::t("tasks.state.idle")),
            };
            let running = matches!(card.status.as_str(), "running" | "waiting");
            let meta = [status.to_string(), card.kind.clone(), card.profile.clone(), if card.copy { i18n::t("tasks.place.copy.btn").to_string() } else { String::new() }].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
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
                    .when(running, |v| v.child(ui::secondary(("native-session-stop", i), i18n::t("ui.stop.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            w.stop_task(&stop);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }))))
                    .child(ui::secondary(("native-session-open", i), i18n::t("common.open.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            w.selected = Some(open.clone());
                            w.overview = false;
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }))))
                .child(div().flex().items_center().gap(px(6.)).text_size(px(12.)).text_color(c(p.fg2)).child(ui::dot(dot)).child(div().flex_1().min_w(px(0.)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(meta)))
                .when(!card.job.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).max_h(px(18.)).overflow_hidden().text_color(c(p.fg2)).child(i18n::tr!("tasks.card.job", job = card.job))))
                .child(div().text_size(px(12.)).line_height(px(18.)).max_h(px(36.)).overflow_hidden().text_color(c(if card.now.is_empty() { p.fg4 } else { p.fg })).child(if card.now.is_empty() { i18n::t("tasks.card.nothing_yet").to_string() } else { card.now.clone() }))
                .child(div().flex().items_center().gap(px(8.)).text_size(px(11.5)).text_color(c(p.fg3))
                    .child(div().flex_1().min_w(px(0.)).child(match card.tokens {
                        Some((input, output, cached)) => i18n::tr!("tasks.card.tokens", v = crate::workspace::count_text(input), v2 = crate::workspace::count_text(output), v3 = if cached > 0 { i18n::tr!("tasks.score.cached", v = crate::workspace::count_text(cached)) } else { String::new() }),
                        None => i18n::t("tasks.card.no_tokens").to_string(),
                    }))
                    .when(card.queued > 0, |v| v.child(div().flex_none().text_color(c(p.warn)).child(i18n::tr!("tasks.card.queued", queued = card.queued))).child(ui::secondary(("native-session-clear", i), i18n::t("tasks.card.clear.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            w.clear_queue(&clear);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    })))))
        })))
        .when(!tasks.is_empty() && !overview, |v| v.child(self.task_tabs(tasks.clone(), selected, cx)))
        .children(self.agent_log_card(cx).filter(|_| !overview))
        .when_some(comparison.filter(|_| !overview), |v, (current, rows, chosen, can_choose, others)| {
            let (decide, clear) = (current.clone(), current.clone());
            v.child(ui::card().gap(px(7.))
                .child(div().flex().items_center().gap(px(8.))
                    .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(match &chosen { None => i18n::t("tasks.trial.intro").to_string(), Some(id) if *id == current => i18n::t("tasks.trial.picked_this").to_string(), Some(_) => i18n::t("tasks.trial.picked_other").to_string() })))
                .child(div().flex().flex_wrap().gap(px(6.)).children(rows.iter().enumerate().map(|(i, row)| {
                    let (open, here, picked) = (row.task.clone(), row.task == current, chosen.as_deref() == Some(row.task.as_str()));
                    let about = if picked { i18n::t("tasks.trial.picked").to_string() } else { match (row.status.as_str(), row.copy, row.files) { ("running", ..) => i18n::t("tasks.trial.working").to_string(), ("waiting", ..) => i18n::t("tasks.state.waiting").to_string(), ("error", ..) => i18n::t("tasks.state.error").to_string(), (_, false, _) => i18n::t("tasks.trial.no_copy").to_string(), (_, _, Some(n)) => i18n::tr!("common.files", n = n), _ => i18n::t("tasks.trial.counting").to_string() } };
                    div().id(("native-candidate", i)).flex().items_center().gap(px(6.)).px(px(9.)).py(px(4.)).rounded(px(ui::RADIUS)).border_1().border_color(c(if here { p.fg4 } else { p.line })).cursor(CursorStyle::PointingHand)
                        .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(i18n::tr!("tasks.trial.candidate", v = i + 1, name = row.name)))
                        .child(div().text_size(px(12.)).text_color(c(if picked { p.ok } else if row.status == "error" { p.err } else { p.fg3 })).child(about))
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.selected = Some(open.clone()); } cx.notify(); }))
                })))
                .when_some(score_lines, |v, (said, lines)| v.child(div().flex().flex_col().gap(px(3.)).pt(px(2.)).text_size(px(12.)).line_height(px(18.))
                    .child(div().text_color(c(p.fg3)).child(i18n::tr!("tasks.trial.scores", said = said)))
                    .children(lines.into_iter().enumerate().map(|(i, (name, lead, cells))| div().flex().flex_wrap().gap_x(px(10.))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(i18n::tr!("tasks.trial.candidate_row", v = i + 1, name = name, v2 = if lead { i18n::t("tasks.trial.lead") } else { "" })))
                        .children(cells.into_iter().map(|(text, best)| div().text_color(c(if best { p.fg } else { p.fg3 })).when(best, |v| v.font_weight(FontWeight::SEMIBOLD)).child(text)))))
                    .child(div().text_color(c(p.fg4)).child(i18n::t("tasks.trial.bold_note")))))
                .children(self.auto_check_line(cx))
                .when(can_choose || others > 0, |v| v.child(div().flex().items_center().gap(px(6.))
                    .when(can_choose, |v| v.child(ui::secondary("native-candidate-choose", i18n::t("tasks.trial.choose.btn")).tooltip(ui::tip(i18n::t("tasks.trial.choose.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            if let Err(e) = w.choose_candidate(&decide) {
                                w.error = e;
                            }
                        }
                        cx.notify();
                    }))))
                    .when(others > 0, |v| v.child(ui::secondary("native-candidate-clear", i18n::tr!("tasks.trial.clear.btn", others = others)).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.drop_candidates_dialog(&clear, window, cx))))))))
        })
        .when_some(copy.filter(|_| !overview), |v, (id, state, said, problem)| {
            let (bring, gone) = (id.clone(), id);
            v.child(ui::card().gap(px(7.))
                .child(div().flex().items_center().gap(px(8.))
                    .child(ui::icon("git-compare-arrows", 14., p.fg3))
                    .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).child(match state.as_str() {
                        "removed" => i18n::t("tasks.copy.removed"),
                        "new" => i18n::t("tasks.copy.new"),
                        "applying" => i18n::t("tasks.copy.applying"),
                        "trying" => i18n::t("tasks.copy.trying"),
                        _ => i18n::t("tasks.copy.working"),
                    })))
                .when(!said.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(if problem { p.warn } else { p.ok })).child(said)))
                .when(state == "open", |v| v.child(div().flex().items_center().gap(px(6.))
                    .child(ui::secondary("native-copy-apply", i18n::t("tasks.leftovers.keep.btn")).tooltip(ui::tip(i18n::t("tasks.copy.apply.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            if let Err(e) = w.apply_copy(&bring) {
                                w.error = e;
                            }
                        }
                        cx.notify();
                    })))
                    .child(ui::secondary("native-copy-remove", i18n::t("tasks.copy.remove.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.remove_copy_dialog(&gone, window, cx)))))))
        })
        .when(talk.is_none() && !overview, |v| {
            v.child(
                div().py(px(14.)).flex().flex_col().gap(px(4.))
                    .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(i18n::t("tasks.empty.title")))

                    .when_some(advised_plain, |v, (who, good, seen)| v.child(div().pt(px(4.)).text_size(px(12.)).text_color(c(p.fg3)).child(i18n::tr!("tasks.empty.advice", who = who, good = good, seen = seen)))),
            )
        })
        .when_some(talk.filter(|_| !overview), |v, talk| {
            v.child(div().pt(px(10.)).border_t_1().border_color(c(p.line)).flex().flex_col().gap(px(10.)).children(talk.into_iter().map(|(user, text)| {
                if user == crate::workspace::TALK_USAGE {
                    // What the turn took: time, tokens, cost.
                    div().flex().justify_end().text_size(px(11.5)).text_color(c(p.fg4)).child(text)
                } else if user == crate::workspace::TALK_TOOLS_ROW {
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
        .when(retesting && !overview, |v| v.child(div().flex().items_center().gap(px(8.)).text_size(px(12.)).text_color(c(p.fg3)).child(ui::wave(16., 11.)).child(i18n::t("tasks.turn.retesting"))))
        .when_some(turn_retest.filter(|_| !overview), |v, task| v.child(div().flex().child(ui::secondary("native-turn-retest", i18n::t("tasks.turn.retest.btn")).tooltip(ui::tip(i18n::t("tasks.turn.retest.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
            if let Some(w) = this.workspace.as_mut() {
                match w.retest_turn(&task) {
                    Ok(()) => w.error.clear(),
                    Err(e) => w.error = e,
                }
            }
            cx.notify();
        })))))
        .when_some(turn_reviewers.filter(|_| !overview), |v, (task, who)| v.child(div().flex().items_center().flex_wrap().gap(px(6.))
            .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("tasks.turn.review_label")))
            .children(who.into_iter().enumerate().map(|(i, reviewer)| {
                let task = task.clone();
                ui::secondary(("native-turn-review", i), if reviewer == "codex" { i18n::t("tasks.turn.review_codex.btn") } else { i18n::t("tasks.turn.review_claude.btn") }).tooltip(ui::tip(i18n::t("tasks.turn.review.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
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
                .child(i18n::tr!("tasks.working", agent_name = agent_name))
                // How long it has been at it, so a long quiet turn reads as working, not stuck.
                .when_some(working_for, |v, secs| v.child(div().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg3)).child(crate::usage::clock(secs)))),
        ))
    }
}
