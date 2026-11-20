//! The language servers in the editor and the settings: the card that offers one for a file that
//! has none, the system's own dialog that shows exactly what would be fetched, and the list with
//! each server's state.
use crate::i18n;
use crate::workspace::lsp_servers as servers;
use pado_core::lspinstall::{self, Check, Server, Status};
use super::*;

/// What would be fetched, line by line: each address and the hash it must have.
fn sources(server: &Server) -> String {
    server
        .downloads()
        .iter()
        .map(|(url, check)| match check {
            Check::Sha256(hex) => format!("{url}\n  SHA-256 {hex}"),
            Check::Sri(sri) => format!("{url}\n  {sri}"),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// How to put a server in place without Pado fetching it: the command, or the files to fetch on
/// another computer and where to unpack them.
fn by_hand(server: &Server) -> String {
    if server.installable() {
        i18n::tr!("lsp.manual.files", v = sources(server), folder = lspinstall::folder(&servers::servers_dir(), server).display(), command = server.manual)
    } else {
        i18n::tr!("lsp.manual.command", command = server.manual)
    }
}

fn status_text(server: &Server, status: &Status) -> String {
    match status {
        Status::Installed(v) if lspinstall::outdated(server, status) => i18n::tr!("lsp.status.outdated", v = v, v2 = server.version),
        Status::Installed(v) => i18n::tr!("lsp.status.installed", v = if v.is_empty() { server.version } else { v.as_str() }),
        Status::OnPath(at) => i18n::tr!("lsp.status.path", v = at.display()),
        Status::Missing => i18n::t("lsp.status.missing").to_string(),
    }
}

impl Editor {
    /// Asks in the system's own dialog before fetching a server: what, from where, checked how,
    /// and into which folder.
    pub fn lsp_install_dialog(&mut self, server: &'static Server, window: &mut Window, cx: &mut Context<Self>) {
        if servers::installing().is_some() {
            return;
        }
        if servers::offline() {
            self.note = i18n::t("lsp.offline").into();
            cx.notify();
            return;
        }
        let folder = lspinstall::folder(&servers::servers_dir(), server);
        let detail = i18n::tr!("lsp.dialog.detail", name = server.name, v = server.version, license = server.license, size = size_text(server.bytes()), sources = sources(server), folder = folder.display());
        let answer = ui::ask(window, PromptLevel::Info, &i18n::tr!("lsp.dialog.title", name = server.name), Some(&detail), &[i18n::t("lsp.install.btn"), i18n::t("common.cancel")], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                servers::install(server);
                let _ = this.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }

    /// The card over the text when the open file's language has no server and Pado can fetch one.
    pub(crate) fn lsp_install_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        let server = servers::offer(self.path.as_deref()?)?;
        let p = pal();
        let (busy, offline) = (servers::installing() == Some(server.id), servers::offline());
        let line = match (busy, offline, servers::failed(server.id)) {
            (true, ..) => i18n::tr!("lsp.card.installing", name = server.name),
            (_, true, _) => i18n::tr!("lsp.card.offline", name = server.name),
            (_, _, Some(why)) => i18n::tr!("lsp.card.failed", name = server.name, e = why),
            _ => i18n::tr!("lsp.card.ask", name = server.name, v = server.version, size = size_text(server.bytes())),
        };
        let install = ui::primary("lsp-card-install", if busy { i18n::t("lsp.installing.btn") } else { i18n::t("lsp.install.btn") });
        let install = if busy || offline || servers::installing().is_some() {
            ui::disabled(install).tooltip(ui::tip_owned(by_hand(server)))
        } else {
            install.tooltip(ui::tip(i18n::t("lsp.install.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.lsp_install_dialog(server, window, cx)))
        };
        Some(div().px(px(16.)).py(px(8.)).flex_none().flex().items_center().gap(px(10.)).bg(c(p.raised)).border_b_1().border_color(c(p.line)).text_size(px(12.5))
            .child(ui::icon("box", 14., p.fg3))
            .child(div().flex_1().min_w(px(0.)).text_color(c(p.fg2)).child(line))
            .child(install)
            .when(!busy, |v| v.child(ui::ghost("lsp-card-later", i18n::t("lsp.later.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |_, _, _, cx| {
                servers::later(server.id);
                cx.notify();
            })))))
    }

    /// The settings' list of language servers: where each stands, and installing, updating and
    /// removing Pado's own copies.
    pub(crate) fn lsp_servers_section(&self, cx: &mut Context<Self>) -> Div {
        let p = pal();
        let offline = servers::offline();
        let busy = servers::installing();
        div().flex().flex_col().gap(px(12.))
            .child(div().flex().items_center().child(div().flex_1().child(super::settings::setting_section(i18n::t("settings.lsp.section"))))
                .child(ui::ghost("lsp-refresh", i18n::t("settings.lsp.check.btn")).tooltip(ui::tip(i18n::t("settings.lsp.check.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| {
                    servers::refresh();
                    cx.notify();
                }))))
            .child(ui::card().gap(px(10.))
                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(if offline { i18n::t("settings.lsp.offline") } else { i18n::t("settings.lsp.desc") }))
                .children(lspinstall::SERVERS.iter().enumerate().map(|(i, server)| {
                    let status = servers::status(server);
                    let mut desc = status_text(server, &status);
                    if let Some(why) = servers::failed(server.id) {
                        desc = format!("{desc} · {why}");
                    }
                    if !server.runs {
                        desc = format!("{desc} · {}", i18n::t("settings.lsp.not_yet"));
                    }
                    let actions = div().flex().flex_none().gap(px(6.)).items_center();
                    let actions = match &status {
                        _ if busy == Some(server.id) => actions.child(ui::disabled(ui::secondary(("lsp-busy", i), i18n::t("lsp.installing.btn")))),
                        Status::Installed(_) => {
                            let update = lspinstall::outdated(server, &status) && server.installable();
                            actions
                                .when(update, |v| {
                                    let b = ui::secondary(("lsp-update", i), i18n::t("settings.lsp.update.btn"));
                                    v.child(if offline || busy.is_some() { ui::disabled(b).tooltip(ui::tip_owned(by_hand(server))) } else { b.on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.lsp_install_dialog(server, window, cx))) })
                                })
                                .child(ui::destructive(("lsp-remove", i), i18n::t("settings.lsp.remove.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    match servers::remove(server) {
                                        Ok(()) => this.note = i18n::tr!("settings.lsp.removed", name = server.name).into(),
                                        Err(e) => this.note = e.into(),
                                    }
                                    cx.notify();
                                })))
                        }
                        Status::OnPath(_) => actions.child(ui::pill("PATH", p.ok)),
                        Status::Missing if server.installable() => {
                            let b = ui::secondary(("lsp-install", i), i18n::t("lsp.install.btn"));
                            actions.child(if offline || busy.is_some() { ui::disabled(b).tooltip(ui::tip_owned(by_hand(server))) } else { b.on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.lsp_install_dialog(server, window, cx))) })
                        }
                        Status::Missing => actions.child(div().id(("lsp-manual", i)).max_w(px(260.)).font(font(ui::MONO)).text_size(px(11.)).text_color(c(p.fg3)).overflow_hidden().text_ellipsis().whitespace_nowrap().child(server.manual).tooltip(ui::tip_owned(by_hand(server)))),
                    };
                    div().flex().items_center().gap(px(12.)).when(i > 0, |v| v.pt(px(8.)).border_t_1().border_color(c(p.line)))
                        .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                            .child(div().font_weight(FontWeight::MEDIUM).child(format!("{} {}", server.name, server.version)))
                            .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(desc)))
                        .child(actions)
                })))
    }
}
