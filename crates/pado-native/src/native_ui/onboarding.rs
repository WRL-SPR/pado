//! The first-run guide, drawn over the window: one card per step, Enter for the next and Esc to
//! leave. What each step does is in `workspace::onboarding`.
use crate::i18n;
use super::*;
use crate::workspace::onboarding::{Step, install_command};

/// A choice in a step: a bordered card that shows whether it is the one chosen.
fn choice_card(id: impl Into<ElementId>, title: impl Into<SharedString>, desc: impl Into<SharedString>, on: bool, ready: bool) -> Stateful<Div> {
    let p = pal();
    div().id(id).flex_1().min_w(px(0.)).p(px(12.)).flex().flex_col().gap(px(4.)).rounded(px(ui::CONTROL_RADIUS)).border_1()
        .border_color(c(if on { p.fg3 } else { p.line }))
        .bg(c(if on { p.raised } else { p.panel }))
        .when(ready, |d| d.cursor(CursorStyle::PointingHand).hover(move |s| s.bg(c(p.hover))))
        .when(!ready, |d| d.opacity(0.5))
        .child(div().flex().items_center().gap(px(6.)).font_weight(FontWeight::SEMIBOLD).text_size(px(13.)).child(title.into()).when(on, |d| d.child(ui::icon("check", 13., p.ok))))
        .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(desc.into()))
}

impl Editor {
    pub fn render_onboarding(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let w = self.workspace.as_ref()?;
        let ob = w.onboarding.as_ref()?;
        let p = pal();
        let step = ob.step();
        let (at, count, last) = (ob.at, Step::ALL.len(), ob.last());
        let (title, desc) = match step {
            Step::Language => (i18n::t("onboarding.language.title"), i18n::t("onboarding.language.desc")),
            Step::Theme => (i18n::t("onboarding.theme.title"), i18n::t("onboarding.theme.desc")),
            Step::Keymap => (i18n::t("onboarding.keymap.title"), i18n::t("onboarding.keymap.desc")),
            Step::Import => (i18n::t("onboarding.import.title"), i18n::t("onboarding.import.desc")),
            Step::Agents => (i18n::t("onboarding.agents.title"), i18n::t("onboarding.agents.desc")),
            Step::Context => (i18n::t("onboarding.context.title"), i18n::t("onboarding.context.desc")),
            Step::Completion => (i18n::t("onboarding.completion.title"), i18n::t("onboarding.completion.desc")),
            Step::Done => (i18n::t("onboarding.done.title"), i18n::t("onboarding.done.desc")),
        };
        let body = div().flex().flex_col().gap(px(10.));
        let body = match step {
            Step::Language => body.child(div().flex().gap(px(10.)).children([
                (i18n::Choice::Ko, "\u{d55c}\u{ad6d}\u{c5b4}", "Korean"),
                (i18n::Choice::En, "English", "\u{c601}\u{c5b4}"),
            ].into_iter().map(|(choice, name, other)| {
                choice_card(("onboarding-language", choice as usize), name, other, i18n::lang() == choice.lang(), true)
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() && let Err(e) = theme::set_language(&w.host.data, choice) { w.error = e; }
                        cx.notify();
                    }))
            }))),
            Step::Theme => {
                let (paper, system) = (theme::is_paper(), theme::follows_system());
                body.child(div().flex().gap(px(10.))
                    .child(choice_card("onboarding-theme-ink", "Pado Ink", i18n::t("onboarding.theme.ink"), !paper && !system, true).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() && let Err(e) = theme::set(&w.host.data, false) { w.error = e; }
                        cx.notify();
                    })))
                    .child(choice_card("onboarding-theme-paper", "Pado Paper", i18n::t("onboarding.theme.paper"), paper, true).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() && let Err(e) = theme::set(&w.host.data, true) { w.error = e; }
                        cx.notify();
                    })))
                    .child(choice_card("onboarding-theme-system", i18n::t("settings.look.theme_system.btn"), i18n::t("onboarding.theme.system"), system, true).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() && let Err(e) = theme::follow_system(&w.host.data) { w.error = e; }
                        cx.notify();
                    }))))
                    // A few lines of code in the theme now in use.
                    .child(div().p(px(10.)).rounded(px(ui::CONTROL_RADIUS)).bg(c(p.sunken)).font(font(ui::MONO)).text_size(px(12.)).flex().flex_col()
                        .child(div().flex().child(div().text_color(c(theme::syntax(pado_editor::Kind::Keyword))).child("fn ")).child(div().text_color(c(theme::syntax(pado_editor::Kind::Function))).child("wave")).child(div().text_color(c(p.fg)).child("() {")))
                        .child(div().flex().pl(px(16.)).child(div().text_color(c(theme::syntax(pado_editor::Kind::Comment))).child("// Pado")))
                        .child(div().flex().pl(px(16.)).child(div().text_color(c(theme::syntax(pado_editor::Kind::String))).child("\"ink & paper\"")))
                        .child(div().text_color(c(p.fg)).child("}")))
            }
            Step::Keymap => {
                let now = crate::workspace::settings::keymap(&w.host.data);
                body.child(div().flex().gap(px(10.)).children(crate::workspace::settings::KEYMAPS.into_iter().enumerate().map(|(i, id)| {
                    let (name, ready) = match id { "vscode" => ("VS Code", true), "jetbrains" => ("JetBrains", false), _ => ("Vim", false) };
                    let card = choice_card(("onboarding-keymap", i), name, if ready { i18n::t("onboarding.keymap.default") } else { i18n::t("onboarding.keymap.soon") }, now == id, ready);
                    if ready { card.on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.put_setting(crate::workspace::settings::KEYMAP_KEY, serde_json::json!(id)); } cx.notify(); })) } else { card }
                })))
                .child(div().flex().flex_col().gap(px(5.)).text_size(px(12.5)).text_color(c(p.fg2)).children([
                    (i18n::t("onboarding.keys.find"), &["Ctrl", "P"][..]),
                    (i18n::t("onboarding.keys.agent"), &["Ctrl", "L"]),
                    (i18n::t("onboarding.keys.board"), &["Ctrl", "Shift", "L"]),
                    (i18n::t("onboarding.keys.longer"), &["Alt", "\\"]),
                    (i18n::t("onboarding.keys.terminal"), &["Ctrl", "`"]),
                    (i18n::t("onboarding.keys.settings"), &["Ctrl", ","]),
                ].into_iter().map(|(what, keys)| div().flex().items_center().gap(px(8.)).child(div().flex_1().child(what)).child(div().flex_none().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg3)).child(keys.join(" + "))))))
            }
            Step::Import => {
                let sources = ob.sources.clone().unwrap_or_default();
                let picked = ob.picked;
                let preview = picked.and_then(|i| sources.get(i)).map(|s| pado_core::import::editor_settings(&s.settings)).unwrap_or_default();
                body.when(sources.is_empty(), |b| b.child(ui::muted(i18n::t("onboarding.import.none")).text_size(px(12.))))
                    .children(sources.iter().enumerate().map(|(i, s)| {
                        let n = pado_core::import::editor_settings(&s.settings).len();
                        let note = if s.unsupported { i18n::t("onboarding.import.unsupported").to_string() } else { i18n::tr!("onboarding.import.found", n = n) };
                        choice_card(("onboarding-import", i), s.label, note, picked == Some(i), !s.unsupported && n > 0)
                            .when(!s.unsupported && n > 0, |d| d.on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(ob) = this.workspace.as_mut().and_then(|w| w.onboarding.as_mut()) { ob.picked = Some(i); ob.imported = None; }
                                cx.notify();
                            })))
                    }))
                    .when(!preview.is_empty(), |b| b.child(div().p(px(10.)).rounded(px(ui::CONTROL_RADIUS)).bg(c(p.sunken)).font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg2)).flex().flex_col()
                        .children(preview.iter().map(|(k, v)| div().child(format!("{k}: {v}"))))))
                    .child(div().flex().items_center().gap(px(8.))
                        .when(!preview.is_empty(), |d| d.child(ui::secondary("onboarding-import-run", i18n::t("onboarding.import.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.onboarding_import(); } cx.notify(); }))))
                        .child(div().flex_1().text_size(px(12.)).text_color(c(match &ob.imported { Some(Err(_)) => p.err, Some(Ok(_)) => p.ok, None => p.fg3 })).child(match &ob.imported {
                            Some(Ok(n)) => i18n::tr!("onboarding.import.done", n = n),
                            Some(Err(e)) => e.clone(),
                            None => i18n::t("onboarding.import.why").to_string(),
                        })))
            }
            Step::Agents => {
                let default = if w.agent.is_empty() { String::new() } else { w.agent.clone() };
                body.children(w.installed.iter().cloned().enumerate().map(|(i, (id, ready))| {
                    let install = install_command(&id).filter(|_| !ready);
                    div().flex().items_center().gap(px(10.)).px(px(10.)).py(px(8.)).rounded(px(ui::CONTROL_RADIUS)).border_1().border_color(c(if default == id { p.fg3 } else { p.line }))
                        .child(ui::dot(if ready { p.ok } else { p.fg4 }))
                        .child(div().flex_1().min_w(px(0.)).flex().flex_col()
                            .child(div().font_weight(FontWeight::MEDIUM).child(crate::acp::label(&id)))
                            .child(div().text_size(px(11.5)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(match (ready, install) { (true, _) => i18n::t("onboarding.agents.ready").to_string(), (false, Some(cmd)) => cmd.to_string(), (false, None) => i18n::t("onboarding.agents.missing").to_string() })))
                        .when_some(install, |d, cmd| d.child(ui::ghost(("onboarding-agent-copy", i), i18n::t("settings.ai.copy.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(cmd.to_string()))))))
                        .when(ready, |d| d.child(ui::segment(("onboarding-agent-default", i), i18n::t("onboarding.agents.default.btn"), default == id).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.set_default_agent(&id); } cx.notify(); }))))
                }))
            }
            Step::Context => {
                let on = ob.recent.unwrap_or(w.recent_context);
                body.child(div().flex().gap(px(10.))
                    .child(choice_card("onboarding-context-on", i18n::t("onboarding.context.on"), i18n::t("onboarding.context.on_desc"), on, true).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(ob) = this.workspace.as_mut().and_then(|w| w.onboarding.as_mut()) { ob.recent = Some(true); } cx.notify(); })))
                    .child(choice_card("onboarding-context-off", i18n::t("onboarding.context.off"), i18n::t("onboarding.context.off_desc"), !on, true).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(ob) = this.workspace.as_mut().and_then(|w| w.onboarding.as_mut()) { ob.recent = Some(false); } cx.notify(); }))))
                    .child(div().text_size(px(12.)).text_color(c(p.warn)).child(i18n::t("onboarding.context.sent")))
            }
            Step::Completion => {
                let chain = ai::chain();
                match ai::detect::found() {
                    None => body.child(div().flex().items_center().gap(px(8.)).child(ui::wave(16., 11.)).child(ui::muted(i18n::t("settings.ai.detecting")).text_size(px(12.)))),
                    Some(list) if list.is_empty() => body.child(ui::muted(i18n::t("onboarding.completion.none")).text_size(px(12.)))
                        .children(ai::detect::STARTS.iter().enumerate().map(|(i, (name, command))| div().flex().items_center().gap(px(8.))
                            .child(div().w(px(130.)).flex_none().text_size(px(12.)).child(*name))
                            .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg2)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(*command))
                            .child(ui::ghost(("onboarding-start-copy", i), i18n::t("settings.ai.copy.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(command.to_string())))))))
                        .child(ui::ghost("onboarding-detect", i18n::t("settings.ai.detect_again.btn")).on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| { ai::detect::start(); cx.notify(); }))),
                    Some(list) => body.children(list.into_iter().enumerate().map(|(i, found)| {
                        let added = chain.contains(&found.link);
                        let link = found.link.clone();
                        div().flex().items_center().gap(px(10.))
                            .child(ui::dot(p.ok))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col()
                                .child(div().font_weight(FontWeight::MEDIUM).child(i18n::tr!("settings.ai.found", name = found.name, name2 = found.link.kind.name())))
                                .child(div().text_size(px(11.5)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(format!("{} {}", found.link.url, found.link.model))))
                            .child(if added { div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.ai.added")).into_any_element() } else {
                                ui::secondary(("onboarding-found-add", i), i18n::t("onboarding.completion.use.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() && let Err(e) = w.add_completion(link.clone()) { w.error = e; } cx.notify(); })).into_any_element()
                            })
                    })),
                }
                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("onboarding.completion.later")))
            }
            Step::Done => body.child(div().flex().gap(px(8.))
                .child(ui::primary("onboarding-open-folder", i18n::t("editor.title.open_folder")).on_mouse_down(MouseButton::Left, cx.listener(|this, e, window, cx| {
                    if let Some(w) = this.workspace.as_mut() { w.close_onboarding(true); }
                    this.open_project(e, window, cx);
                })))
                .child(ui::secondary("onboarding-empty", i18n::t("onboarding.done.empty.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                    if let Some(w) = this.workspace.as_mut() { w.close_onboarding(true); }
                    window.focus(&this.focus);
                    cx.notify();
                })))),
        };
        let error = w.error.clone();
        Some(div().id("onboarding").absolute().top_0().left_0().size_full().flex().items_center().justify_center().bg(gpui::rgba(0x00000099))
            .key_context("Onboarding")
            .track_focus(&self.onboarding_focus)
            .on_action(cx.listener(|this, _: &crate::Enter, _, cx| { if let Some(w) = this.workspace.as_mut() { w.onboarding_step(true); } cx.notify(); }))
            .on_action(cx.listener(|this, _: &crate::OneCursor, window, cx| { if let Some(w) = this.workspace.as_mut() { w.close_onboarding(false); } window.focus(&this.focus); cx.notify(); }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // At most 620px, and never taller than the window allows.
            .child(div().max_h(relative(0.94)).flex().flex_col().child(div().w(px(580.)).max_h(px(620.)).min_h(px(0.)).flex_shrink().flex().flex_col().gap(px(14.)).p(px(22.)).rounded(px(12.)).bg(c(p.panel)).border_1().border_color(c(p.line_strong)).shadow_lg().text_color(c(p.fg))
                .child(div().flex().items_center().gap(px(10.))
                    .child(ui::mark(22., p.fg, theme::SEAL))
                    .child(div().flex_1().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::tr!("onboarding.progress", v = at + 1, v2 = count)))
                    .child(div().flex().gap(px(4.)).children((0..count).map(|i| div().w(px(14.)).h(px(3.)).rounded(px(2.)).bg(c(if i <= at { p.fg2 } else { p.line }))))))
                .child(div().flex().flex_col().gap(px(4.))
                    .child(div().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().text_size(px(12.5)).text_color(c(p.fg3)).child(desc)))
                // As tall as its content until the box is full; then it scrolls, and says there is more.
                .child(div().id("onboarding-body").flex_shrink().min_h(px(0.)).overflow_y_scroll().track_scroll(&self.onboarding_scroll).child(body))
                .when(self.onboarding_more, |d| d.child(div().id("onboarding-more").flex_none().flex().items_center().justify_center().gap(px(4.)).mt(px(-8.)).text_size(px(11.5)).text_color(c(p.fg3)).cursor_pointer().hover(move |s| s.text_color(c(p.fg)))
                    .child(ui::icon("chevron-down", 12., p.fg3)).child(i18n::t("onboarding.more"))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                        let bottom = this.onboarding_scroll.max_offset().height;
                        this.onboarding_scroll.set_offset(point(px(0.), -bottom));
                        cx.notify();
                    }))))
                .when(!error.is_empty(), |d| d.child(div().text_size(px(12.)).text_color(c(p.err)).child(error)))
                .child(div().flex().items_center().gap(px(8.)).pt(px(6.)).border_t_1().border_color(c(p.line))
                    .child(ui::ghost("onboarding-skip", i18n::t("onboarding.skip.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { if let Some(w) = this.workspace.as_mut() { w.close_onboarding(false); } window.focus(&this.focus); cx.notify(); })))
                    .child(div().flex_1())
                    .when(at > 0, |d| d.child(ui::secondary("onboarding-back", i18n::t("onboarding.back.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.onboarding_step(false); } cx.notify(); }))))
                    .child(ui::primary("onboarding-next", if last { i18n::t("onboarding.start.btn") } else { i18n::t("onboarding.next.btn") }).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.onboarding_step(true); } cx.notify(); })))))))
    }
}
