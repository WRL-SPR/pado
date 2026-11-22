//! The first-run guide, drawn over the window: one card per step, Enter for the next and Esc to
//! leave. What each step does is in `workspace::onboarding`.
use crate::i18n;
use super::*;
use crate::workspace::onboarding::{Step, install_command, login_command};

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
            Step::Look => (i18n::t("onboarding.look.title"), i18n::t("onboarding.look.desc")),
            Step::Agents => (i18n::t("onboarding.agents.title"), i18n::t("onboarding.agents.desc")),
            Step::Start => (i18n::t("onboarding.start.title"), i18n::t("onboarding.start.desc")),
        };
        let body = div().flex().flex_col().gap(px(10.));
        let body = match step {
            Step::Look => {
                let (paper, system) = (theme::is_paper(), theme::follows_system());
                body.child(div().flex().gap(px(10.)).children([
                    (i18n::Choice::Ko, "\u{d55c}\u{ad6d}\u{c5b4}", "Korean"),
                    (i18n::Choice::En, "English", "\u{c601}\u{c5b4}"),
                ].into_iter().map(|(choice, name, other)| {
                    choice_card(("onboarding-language", choice as usize), name, other, i18n::lang() == choice.lang(), true)
                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() && let Err(e) = theme::set_language(&w.host.data, choice) { w.error = e; }
                            cx.notify();
                        }))
                })))
                .child(div().flex().gap(px(10.))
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
            Step::Agents => {
                let default = w.agent.clone();
                let none_ready = !w.installed.iter().any(|(_, ready)| *ready);
                // Copied, not run: Pado installs nothing and signs in to nothing for the user.
                let copy = |id: (&'static str, usize), command: &'static str, cx: &mut Context<Self>| ui::ghost(id, i18n::t("settings.ai.copy.btn")).tooltip(ui::tip_owned(command.to_string())).on_mouse_down(MouseButton::Left, cx.listener(move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(command.to_string()))));
                body.when(none_ready, |b| b.child(div().p(px(10.)).rounded(px(ui::CONTROL_RADIUS)).bg(c(p.sunken)).flex().flex_col().gap(px(4.)).text_size(px(12.))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(i18n::t("onboarding.agents.none.title")))
                        .child(div().text_color(c(p.fg2)).child(i18n::t("onboarding.agents.none.steps")))))
                    .children(w.installed.iter().cloned().enumerate().map(|(i, (id, ready))| {
                        let install = install_command(&id).filter(|_| !ready);
                        let login = login_command(&id);
                        let said = match (ready, install, login) {
                            (true, _, Some(cmd)) => i18n::tr!("onboarding.agents.ready_login", cmd = cmd),
                            (true, _, None) => i18n::t("onboarding.agents.ready").to_string(),
                            (false, Some(cmd), _) => i18n::tr!("onboarding.agents.install", cmd = cmd),
                            (false, None, _) => i18n::t("onboarding.agents.missing").to_string(),
                        };
                        div().flex().items_center().gap(px(10.)).px(px(10.)).py(px(8.)).rounded(px(ui::CONTROL_RADIUS)).border_1().border_color(c(if default == id && ready { p.fg3 } else { p.line }))
                            .child(ui::dot(if ready { p.ok } else { p.fg4 }))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col()
                                .child(div().font_weight(FontWeight::MEDIUM).child(crate::acp::label(&id)))
                                .child(div().text_size(px(11.5)).text_color(c(p.fg3)).child(said)))
                            .when_some(install, |d, cmd| d.child(copy(("onboarding-agent-install", i), cmd, cx)))
                            .when_some(login.filter(|_| ready), |d, cmd| d.child(copy(("onboarding-agent-login", i), cmd, cx)))
                            .when(ready, |d| d.child(ui::segment(("onboarding-agent-default", i), i18n::t("onboarding.agents.default.btn"), default == id).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.choose_agent(&id); w.set_default_agent(&id); } cx.notify(); }))))
                    }))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(ui::secondary("onboarding-agents-again", i18n::t("settings.ai.detect_again.btn")).tooltip(ui::tip(i18n::t("onboarding.agents.again.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.look_for_agents(); } cx.notify(); })))
                        .child(ui::ghost("onboarding-agents-more", i18n::t("onboarding.agents.more.btn")).tooltip(ui::tip(i18n::t("onboarding.agents.more.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            if let Some(w) = this.workspace.as_mut() { w.close_onboarding(true); }
                            this.toggle_view(View::Agents, window, cx);
                        }))))
                    .child(div().text_size(px(11.5)).text_color(c(p.fg3)).child(i18n::t("onboarding.agents.login_note")))
            }
            Step::Start => body
                .child(div().flex().gap(px(10.))
                    .child(choice_card("onboarding-sample", i18n::t("onboarding.start.sample"), i18n::t("onboarding.start.sample_desc"), true, true).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        if let Some(w) = this.workspace.as_mut() { w.close_onboarding(true); }
                        this.start_sample(window, cx);
                    })))
                    .child(choice_card("onboarding-open-folder", i18n::t("editor.title.open_folder"), i18n::t("onboarding.start.folder_desc"), false, true).on_mouse_down(MouseButton::Left, cx.listener(|this, e, window, cx| {
                        if let Some(w) = this.workspace.as_mut() { w.close_onboarding(true); }
                        this.open_project(e, window, cx);
                    }))))
                .child(div().flex().flex_col().gap(px(5.)).text_size(px(12.5)).text_color(c(p.fg2))
                    .children(crate::workspace::onboarding::KEYS.into_iter().map(|(what, keys)| div().flex().items_center().gap(px(8.)).child(div().flex_1().child(i18n::t(what))).child(div().flex_none().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg3)).child(keys.join(" + "))))))
                // What the guide left out, and where it is.
                .child(div().p(px(10.)).rounded(px(ui::CONTROL_RADIUS)).bg(c(p.sunken)).flex().flex_wrap().items_center().gap(px(6.)).text_size(px(12.))
                    .child(div().w_full().text_color(c(p.fg2)).child(i18n::t("onboarding.later.title")))
                    .children(crate::workspace::onboarding::LATER.into_iter().enumerate().map(|(i, (id, label))| {
                        ui::ghost(("onboarding-later", i), i18n::t(label)).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.close_onboarding(true);
                                if let Some(m) = crate::settings_meta::SETTINGS.iter().find(|m| m.id == id) { super::settings::seek(w, m, &this.settings_scroll); }
                            }
                            cx.notify();
                        }))
                    }))),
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
                    .child(if last { ui::secondary("onboarding-next", i18n::t("onboarding.look_around.btn")) } else { ui::primary("onboarding-next", i18n::t("onboarding.next.btn")) }.on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.onboarding_step(true); } cx.notify(); })))))))
    }
}
