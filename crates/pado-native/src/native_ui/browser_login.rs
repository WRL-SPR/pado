//! The task header's key: lending a login to the selected task (workspace/browser_login.rs). The
//! menu opens below the header; while a site is lent, a line there says the agent can read that
//! site's cookies, menu open or not.
use crate::i18n;
use crate::{Editor, ui::{self, c, pal}};
use gpui::{div, prelude::*, px, *};

impl Editor {
    /// The key beside the task browser's button: lit while the menu is open or a site is lent.
    pub(super) fn login_key(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let lit = self.workspace.as_ref().is_some_and(|w| w.login.menu || !w.login_lent().is_empty());
        ui::icon_button("native-login-key", "lock", 15., lit).tooltip(ui::tip(i18n::t("ui.login.key.tip"))).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, _, cx| {
                if let Some(w) = this.workspace.as_mut() {
                    w.login_menu_toggle();
                }
                cx.notify();
            }),
        )
    }

    /// Asks the user, in a dialog of the system's own, before a site is lent.
    fn login_ask_lend(&mut self, site: String, window: &mut Window, cx: &mut Context<Self>) {
        let detail = i18n::tr!("ui.login.lend.confirm", site = site);
        let answer = ui::ask(window, PromptLevel::Warning, i18n::t("ui.login.lend.confirm_title"), Some(&detail), &[i18n::t("ui.login.lend.btn"), i18n::t("common.cancel")], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.login_lend(site);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// The menu, and the line that says what is lent. Nothing when neither is there.
    pub(super) fn login_panel(&self, cx: &mut Context<Self>) -> Option<Div> {
        let w = self.workspace.as_ref()?;
        w.selected.as_ref()?;
        let (lent, menu, busy, note, page) = (w.login_lent(), w.login.menu, w.login.busy.clone(), w.login.note.clone(), w.login.page_site.clone());
        if !menu && lent.is_empty() {
            return None;
        }
        let p = pal();
        let row = || div().flex().flex_wrap().items_center().gap(px(6.));
        let mut panel = div().mx(px(10.)).mb(px(6.)).px(px(10.)).py(px(8.)).rounded(px(8.)).flex().flex_col().gap(px(6.)).text_size(px(12.)).line_height(px(18.));
        panel = if lent.is_empty() { panel.bg(c(p.raised)).border_1().border_color(c(p.line)) } else { panel.bg(c(p.warn_bg)).border_1().border_color(c(p.warn_line)) };
        // What is lent, and that the agent can read it: shown for as long as it is.
        for (i, site) in lent.iter().enumerate() {
            let back = site.clone();
            panel = panel.child(
                row()
                    .child(ui::icon("lock", 13., p.warn))
                    .child(div().flex_1().min_w(px(0.)).text_color(c(p.warn)).child(i18n::tr!("ui.login.lent_line", site = site)))
                    .when(busy.is_none(), |r| {
                        r.child(ui::ghost(("native-login-back", i), i18n::t("ui.login.take_back.btn")).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.login_take_back(back.clone());
                                }
                                cx.notify();
                            }),
                        ))
                    }),
            );
        }
        if !menu {
            return Some(panel);
        }
        panel = panel.child(div().text_color(c(p.fg3)).child(i18n::t("ui.login.about")));
        if let Some(site) = busy {
            return Some(panel.child(div().text_color(c(p.fg2)).child(i18n::tr!("ui.login.busy", site = site))));
        }
        let lendable = page.filter(|site| !lent.contains(site));
        panel = panel.child(match lendable {
            Some(site) => {
                let (open, lend) = (site.clone(), site.clone());
                row()
                    .child(ui::secondary("native-login-personal", i18n::tr!("ui.login.sign_in.btn", site = site)).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.login_open_personal(Some(&open));
                            }
                            cx.notify();
                        }),
                    ))
                    .child(ui::primary("native-login-lend", i18n::tr!("ui.login.lend_site.btn", site = site)).on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| this.login_ask_lend(lend.clone(), window, cx)),
                    ))
            }
            None => row()
                .child(div().flex_1().min_w(px(0.)).text_color(c(p.fg3)).child(i18n::t("ui.login.no_page")))
                .child(ui::secondary("native-login-personal", i18n::t("ui.login.personal.btn")).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            w.login_open_personal(None);
                        }
                        cx.notify();
                    }),
                )),
        });
        Some(panel.when(!note.is_empty(), |v| v.child(div().text_color(c(p.ok)).child(note))))
    }
}
