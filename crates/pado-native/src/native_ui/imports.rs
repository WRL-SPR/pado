//! The settings' "themes and snippets from VS Code extensions": looking in Open VSX or in the
//! other editors' extension folders, what was not taken from the last one, and the kept list.
use crate::i18n;
use super::*;
use crate::workspace::imports::{skipped_line, VSX_FIELD};

/// One line of a list: its words on the left, its controls on the right.
fn item(title: String, detail: String) -> Div {
    let p = pal();
    div().flex().items_center().gap(px(8.)).pt(px(6.)).border_t_1().border_color(c(p.line))
        .child(div().flex_1().min_w(px(0.)).flex().flex_col()
            .child(div().text_size(px(12.5)).text_color(c(p.fg)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(title))
            .child(div().text_size(px(11.)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(detail)))
}

impl Editor {
    /// Opens the composer for an Open VSX search.
    fn start_vsx_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(w) = self.workspace.as_mut() {
            w.input = Some(ai::Prompt::default());
            w.ai_field = Some(VSX_FIELD);
            w.typing = true;
            w.error.clear();
        }
        window.focus(&self.native_input_focus);
        cx.notify();
    }

    /// The Open VSX search typed in the composer; true when it was one.
    pub(super) fn vsx_submit(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(w) = self.workspace.as_mut() else { return false };
        if w.ai_field != Some(VSX_FIELD) {
            return false;
        }
        let query = w.input.take().map(|i| i.text).unwrap_or_default();
        w.typing = false;
        w.ai_field = None;
        w.search_open_vsx(&query);
        cx.notify();
        true
    }

    /// The general settings' section: taking themes and snippets, and the kept list.
    pub(super) fn imports_section(&self, cx: &mut Context<Self>) -> Div {
        let p = pal();
        let Some(w) = self.workspace.as_ref() else { return div() };
        let data = w.host.data.clone();
        let offline = crate::vsixfetch::offline();
        let kept = pado_core::vsix::list(&data);
        let (found, local, busy, last) = (w.imports.found.clone(), w.imports.local.clone(), w.imports.busy.clone(), w.imports.last.clone());
        let in_use = theme::imported();
        let search = ui::secondary("native-vsx-search", i18n::t("settings.themes.search.btn"));
        let search = if offline || busy.is_some() {
            ui::disabled(search).tooltip(ui::tip(if offline { i18n::t("settings.themes.offline") } else { i18n::t("settings.themes.busy.tip") }))
        } else {
            search.tooltip(ui::tip(i18n::t("settings.themes.search.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.start_vsx_search(window, cx)))
        };
        let look = ui::secondary("native-vsx-local", i18n::t("settings.themes.local.btn"));
        let look = if busy.is_some() {
            ui::disabled(look)
        } else {
            look.tooltip(ui::tip(i18n::t("settings.themes.local.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if let Some(w) = this.workspace.as_mut() {
                    w.look_local();
                }
                cx.notify();
            }))
        };
        div().flex().flex_col().gap(px(12.))
            .child(ui::section(i18n::t("settings.themes.section")))
            .child(ui::card().gap(px(8.))
                .child(div().flex().items_center().gap(px(12.))
                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                        .child(super::settings::setting_label(i18n::t("settings.themes.label")))
                        .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.themes.desc"))))
                    .child(search)
                    .child(look))
                .when_some(busy, |v, doing| v.child(div().flex().items_center().gap(px(8.)).text_size(px(12.)).text_color(c(p.fg3)).child(ui::wave(16., 11.)).child(doing)))
                // Open VSX's answer; not in offline mode, where it could not be taken.
                .children(found.into_iter().filter(|_| !offline).take(30).enumerate().map(|(i, listing)| {
                    let detail = format!("{} · v{} · {}{}", listing.id, listing.version, i18n::tr!("settings.themes.downloads", n = listing.downloads), if listing.description.is_empty() { String::new() } else { format!(" · {}", listing.description) });
                    item(listing.name.clone(), detail)
                        .when(listing.verified, |v| v.child(ui::pill(i18n::t("settings.themes.verified.badge"), p.ok)))
                        .child(ui::secondary(("native-vsx-take", i), i18n::t("settings.themes.take.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.take_open_vsx(listing.clone());
                            }
                            cx.notify();
                        })))
                }))
                // The other editors' extensions.
                .when(local.as_ref().is_some_and(Vec::is_empty), |v| v.child(ui::muted(i18n::t("settings.themes.local.none")).text_size(px(12.))))
                .children(local.into_iter().flatten().take(60).enumerate().map(|(i, found)| {
                    let detail = format!("{} · {} · v{} · {}", found.editor_label, found.id, found.version, i18n::tr!("settings.themes.counts", themes = found.themes, snippets = found.snippets));
                    item(found.name.clone(), detail).child(ui::secondary(("native-vsx-local-take", i), i18n::t("settings.themes.take.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            w.take_local(found.clone());
                        }
                        cx.notify();
                    })))
                }))
                // The one just taken, and what of it Pado does not use.
                .when_some(last, |v, last| {
                    v.child(div().pt(px(6.)).border_t_1().border_color(c(p.line)).flex().flex_col().gap(px(2.)).text_size(px(12.))
                        .child(div().text_color(c(p.ok)).child(i18n::tr!("settings.themes.taken", v = last.name, themes = last.themes.len(), snippets = last.snippets.len())))
                        .when(!last.skipped.is_empty(), |v| v.child(div().pt(px(2.)).font_weight(FontWeight::MEDIUM).text_color(c(p.fg2)).child(i18n::t("settings.themes.skipped"))))
                        .children(last.skipped.iter().take(12).map(|s| div().text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(format!("· {}", skipped_line(s)))))
                        .when(last.skipped.len() > 12, |v| v.child(div().text_color(c(p.fg4)).child(i18n::tr!("settings.themes.skipped_more", n = last.skipped.len() - 12)))))
                }))
            .child(ui::card().gap(px(8.))
                .child(div().font_weight(FontWeight::MEDIUM).child(i18n::t("settings.themes.kept")))
                .when(kept.is_empty(), |v| v.child(ui::muted(i18n::t("settings.themes.kept.none")).text_size(px(12.))))
                .children(kept.into_iter().enumerate().map(|(i, imported)| {
                    let source = match imported.source.as_str() {
                        "openvsx" => "Open VSX".to_string(),
                        editor => pado_core::import::FAMILY.iter().find(|(id, ..)| *id == editor).map_or(editor.to_string(), |(_, label, _)| label.to_string()),
                    };
                    let languages = imported.snippets.iter().map(|s| format!("{} ({})", s.language, s.count)).collect::<Vec<_>>().join(", ");
                    let detail = if languages.is_empty() { format!("{} · v{} · {source}", imported.id, imported.version) } else { format!("{} · v{} · {source} · {}", imported.id, imported.version, i18n::tr!("settings.themes.snippets_for", v = languages)) };
                    let id = imported.id.clone();
                    div().flex().flex_col().gap(px(4.))
                        .child(item(imported.name.clone(), detail).child(ui::ghost(("native-vsx-remove", i), i18n::t("settings.themes.remove.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.remove_import(&id);
                            }
                            cx.notify();
                        }))))
                        .when(!imported.themes.is_empty(), |v| v.child(div().flex().flex_wrap().gap(px(4.)).children(imported.themes.into_iter().enumerate().map(|(j, kept)| {
                            let on = in_use == Some(kept.label.as_str());
                            ui::segment(("native-vsx-theme", i * 100 + j), kept.label.clone(), on).tooltip(ui::tip(i18n::t("settings.themes.use.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    if let Err(e) = theme::set_imported(&w.host.data, &kept.label) {
                                        w.error = e;
                                    }
                                }
                                cx.notify();
                            }))
                        }))))
                })))
    }

    /// The editor settings' row for the kept snippets, which leads to where they are taken.
    pub(super) fn snippets_row(&self, cx: &mut Context<Self>) -> Div {
        let p = pal();
        let Some(w) = self.workspace.as_ref() else { return div() };
        let mut languages: Vec<String> = pado_core::vsix::list(&w.host.data).into_iter().flat_map(|i| i.snippets.into_iter().map(|s| s.language)).collect();
        languages.sort();
        languages.dedup();
        ui::card().child(div().flex().items_center().gap(px(12.))
            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                .child(super::settings::setting_label(i18n::t("settings.themes.snippets.label")))
                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(if languages.is_empty() { i18n::t("settings.themes.snippets.desc").to_string() } else { i18n::tr!("settings.themes.snippets_for", v = languages.join(", ")) })))
            .child(ui::secondary("native-vsx-snippets", i18n::t("settings.themes.open.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if let Some(w) = this.workspace.as_mut() {
                    w.show_settings(crate::settings_meta::Category::General.index());
                }
                cx.notify();
            })))).child(self.snippet_settings_rows(cx))
    }
}
