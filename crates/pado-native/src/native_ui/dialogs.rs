//! The system's own dialogs, asked before something is deleted or changed for good.
use crate::i18n;
use super::*;

impl Editor {
    /// Asks in the system's own dialog before fetching the desktop tool: what it is, from where,
    /// how large, and what is (and isn't) changed on this computer.
    pub fn fetch_desktop_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.as_ref().is_none_or(|w| w.desktop_fetching) {
            return;
        }
        let detail = i18n::tr!("dialog.desktop_tool.detail", v = pado_core::desktop::CHECKED_VERSION, size = size_text(pado_core::desktop::RELEASE_BYTES), v2 = pado_core::desktop::UNUSED_DAYS);
        let answer = ui::ask(window, PromptLevel::Info, i18n::t("dialog.desktop_tool.title"), Some(&detail), &[i18n::t("dialog.desktop_tool.btn"), i18n::t("common.cancel")], cx);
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
    /// A skill an agent wrote is taken into the library only after the system's own dialog has
    /// shown what it says and what the check found.
    pub fn take_draft_dialog(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.workspace.as_ref().and_then(|w| w.drafts.iter().find(|d| d.name == name)).cloned() else { return };
        let checks = if draft.checks.is_empty() { i18n::t("dialog.skill_add.no_findings").to_string() } else { draft.checks.iter().map(|(level, text)| format!("[{}] {text}", match level.as_str() { "danger" => i18n::t("dialog.skill_add.level_danger"), "warn" => i18n::t("dialog.skill_add.level_warn"), _ => i18n::t("dialog.skill_add.level_note") })).collect::<Vec<_>>().join("\n") };
        let start: String = draft.md.chars().take(500).collect();
        let detail = i18n::tr!("dialog.skill_add.detail", name = draft.name, checks = checks, start = start, v = if draft.md.chars().count() > 500 { "\n…" } else { "" });
        let name = draft.name.clone();
        let answer = ui::ask(window, PromptLevel::Warning, i18n::t("dialog.skill_add.title"), Some(&detail), &[i18n::t("dialog.skill_add.btn"), i18n::t("common.cancel")], cx);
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
        let after = if secrets.is_empty() { i18n::t("dialog.session_remove.after").to_string() } else { i18n::tr!("dialog.session_remove.after_secrets", v = secrets.join(", ")) };
        let detail = format!("{} ({})\n\n{after}", profile.name, profile.agent);
        let id = id.to_string();
        let answer = ui::ask(window, PromptLevel::Warning, i18n::t("dialog.session_remove.title"), Some(&detail), &[i18n::t("common.delete.btn"), i18n::t("common.cancel")], cx);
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
        let detail = i18n::tr!("dialog.mcp_update.detail", v = lines.join("\n"));
        let id = id.to_string();
        let answer = ui::ask(window, PromptLevel::Warning, i18n::t("dialog.mcp_update.title"), Some(&detail), &[i18n::t("dialog.mcp_update.btn"), i18n::t("common.cancel")], cx);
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
        let after = if server.secrets.is_empty() { i18n::t("dialog.mcp_remove.after").to_string() } else { i18n::tr!("dialog.mcp_remove.after_secrets", v = server.secrets.join(", ")) };
        let detail = format!("{}: {}\n\n{after}", server.name, server.summary());
        let id = id.to_string();
        let answer = ui::ask(window, PromptLevel::Warning, i18n::t("dialog.mcp_remove.title"), Some(&detail), &[i18n::t("common.delete.btn"), i18n::t("common.cancel")], cx);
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
        let detail = i18n::tr!("dialog.skill_copy.detail", name = name, v = if on { i18n::t("dialog.skill_copy.overwrite_what") } else { i18n::t("dialog.skill_copy.remove_what") });
        let name = name.to_string();
        let answer = ui::ask(window, PromptLevel::Warning, if on { i18n::t("dialog.skill_copy.overwrite_title") } else { i18n::t("dialog.skill_copy.remove_title") }, Some(&detail), &[if on { i18n::t("dialog.skill_copy.overwrite_btn") } else { i18n::t("common.delete.btn") }, i18n::t("common.cancel")], cx);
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
        let detail = i18n::tr!("dialog.procedure_remove.detail", name = name, versions = p.versions, v = if p.exported { i18n::t("dialog.procedure_remove.exported") } else { "" });
        let name = name.to_string();
        let answer = ui::ask(window, PromptLevel::Warning, i18n::t("dialog.procedure_remove.title"), Some(&detail), &[i18n::t("common.delete.btn"), i18n::t("common.cancel")], cx);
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
            w.error = i18n::t("dialog.trial_clean.none").into();
            return cx.notify();
        }
        let files: usize = others.iter().map(|(_, waiting)| waiting.len()).sum();
        let detail = i18n::tr!("dialog.trial_clean.detail", n = others.len(), files = files);
        let id = id.to_string();
        let answer = ui::ask(window, PromptLevel::Warning, i18n::t("dialog.trial_clean.title"), Some(&detail), &[i18n::t("common.delete.btn"), i18n::t("common.cancel")], cx);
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
            match w.remove_copy(id) {
                Ok(()) => w.error.clear(),
                Err(e) => w.error = e,
            }
            return cx.notify();
        }
        let detail = i18n::tr!("dialog.copy_remove.detail", n = waiting.len(), v = waiting.iter().take(10).map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n"), v2 = if waiting.len() > 10 { "\n- …" } else { "" });
        let id = id.to_string();
        let answer = ui::ask(window, PromptLevel::Warning, i18n::t("dialog.copy_remove.title"), Some(&detail), &[i18n::t("common.delete.btn"), i18n::t("common.cancel")], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        match w.remove_copy(&id) {
                            Ok(()) => w.error.clear(),
                            Err(e) => w.error = e,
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
        let detail = i18n::tr!("dialog.stale_copies.detail", n = w.leftovers.len(), n2 = files.len(), v = files.iter().take(10).map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n"), v2 = if files.len() > 10 { "\n- …" } else { "" });
        let answer = ui::ask(window, PromptLevel::Warning, i18n::t("dialog.stale_copies.title"), Some(&detail), &[i18n::t("dialog.stale_copies.btn"), i18n::t("common.cancel")], cx);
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
    /// A deleted note does not come back, so the user is asked in the system's own dialog first.
    pub fn delete_note_dialog(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(note) = self.workspace.as_ref().and_then(|w| w.notes.iter().find(|n| n.id == id)) else { return };
        let detail = i18n::tr!("dialog.memory_remove.detail", v = note.title.chars().take(120).collect::<String>());
        let id = id.to_string();
        let answer = ui::ask(window, PromptLevel::Warning, i18n::t("dialog.memory_remove.title"), Some(&detail), &[i18n::t("common.delete.btn"), i18n::t("common.cancel")], cx);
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
        let detail = i18n::tr!("dialog.board_clean.detail", n = ids.len(), v = root.display());
        let answer = ui::ask(window, PromptLevel::Warning, i18n::t("dialog.board_clean.title"), Some(&detail), &[i18n::t("dialog.board_clean.btn"), i18n::t("common.cancel")], cx);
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
}
