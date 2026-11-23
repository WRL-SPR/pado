//! The settings view and what its choices do.
use crate::i18n;
use super::*;
use crate::settings_meta::Category;
use crate::workspace::updater::{State as UpdateState, Updater};
use crate::{Save, file_name};

/// What a part of the data folder is, in the user's words.
pub(super) fn part_name(name: &str) -> &str {
    match name {
        "browser" => i18n::t("settings.part.browser"),
        "EBWebView" => i18n::t("settings.part.webview"),
        "servers" => i18n::t("settings.part.servers"),
        "checkpoints" => i18n::t("settings.part.checkpoints"),
        "tasks" => i18n::t("settings.part.tasks"),
        "boards" => i18n::t("settings.part.boards"),
        "worktrees" => i18n::t("settings.part.worktrees"),
        "trials" => i18n::t("settings.part.trials"),
        "gate-log" => i18n::t("settings.part.gate_log"),
        "memory" => i18n::t("settings.part.memory"),
        "library" => i18n::t("settings.part.library"),
        "extensions" => i18n::t("settings.part.extensions"),
        "tools" => i18n::t("settings.part.tools"),
        other => other,
    }
}

/// What a clean-up would remove, as lines for the dialog and the settings.
pub(super) fn removal_lines(plan: &[pado_core::storage::Removal]) -> Vec<String> {
    use pado_core::storage::Why;
    let of = |why: Why| plan.iter().filter(move |r| r.why == why);
    let total = |why: Why| of(why).map(|r| r.bytes).sum::<u64>();
    let mut lines = vec![];
    if of(Why::Rebuildable).count() > 0 {
        lines.push(i18n::tr!("settings.removal.rebuildable", n = of(Why::Rebuildable).count(), size = size_text(total(Why::Rebuildable))));
    }
    if of(Why::NoTask).count() > 0 {
        lines.push(i18n::tr!("settings.removal.no_task", n = of(Why::NoTask).count(), size = size_text(total(Why::NoTask))));
    }
    if of(Why::IdleTask).count() > 0 {
        lines.push(i18n::tr!("settings.removal.idle_task", v = pado_core::storage::PROFILE_DAYS, n = of(Why::IdleTask).count(), size = size_text(total(Why::IdleTask))));
    }
    if of(Why::OldLog).count() > 0 {
        lines.push(i18n::tr!("settings.removal.old_log", v = pado_core::storage::GATE_LOG_DAYS, n = of(Why::OldLog).count(), size = size_text(total(Why::OldLog))));
    }
    if of(Why::UnusedServer).count() > 0 {
        lines.push(i18n::tr!("settings.removal.unused_server", v = pado_core::servers::UNUSED_DAYS, n = of(Why::UnusedServer).count(), size = size_text(total(Why::UnusedServer))));
    }
    if of(Why::OldVersion).count() > 0 {
        lines.push(i18n::tr!("settings.removal.old_version", n = of(Why::OldVersion).count(), size = size_text(total(Why::OldVersion))));
    }
    if of(Why::SignedIn).count() > 0 {
        lines.push(i18n::tr!("settings.removal.signed_in", n = of(Why::SignedIn).count(), size = size_text(total(Why::SignedIn))));
    }
    if of(Why::UnusedTool).count() > 0 {
        lines.push(i18n::tr!("settings.removal.unused_tool", v = pado_core::desktop::UNUSED_DAYS, size = size_text(total(Why::UnusedTool))));
    }
    if of(Why::OldSnapshots).count() > 0 {
        lines.push(i18n::tr!("settings.removal.old_snapshots", v = pado_core::storage::SNAPSHOTS_KEPT, of = of(Why::OldSnapshots).map(|r| r.count).sum::<usize>()));
    }
    lines
}

/// The field the settings' search box types into.
pub(crate) const SEARCH_FIELD: &str = "search";

/// The setting a search hit was picked for, by its label as shown. The rows mark it as they are
/// drawn, and the first time it is drawn the settings scroll to it (`scroll` is then taken).
struct Sought {
    label: &'static str,
    category: u8,
    scroll: Option<ScrollHandle>,
}

thread_local! {
    static SOUGHT: std::cell::RefCell<Option<Sought>> = const { std::cell::RefCell::new(None) };
}

/// Goes to a setting a search found: its category, scrolled to it, its label marked.
pub(super) fn seek(w: &mut crate::workspace::Workspace, hit: &crate::settings_meta::SettingMeta, scroll: &ScrollHandle) {
    w.show_settings(hit.category.index());
    SOUGHT.with_borrow_mut(|s| *s = Some(Sought { label: i18n::t(hit.label_key), category: hit.category.index(), scroll: Some(scroll.clone()) }));
}

/// The label of the setting sought, if any.
fn sought(label: &str) -> bool {
    SOUGHT.with_borrow(|s| s.as_ref().is_some_and(|s| s.label == label))
}

/// Draws nothing; once laid out where the sought setting is, scrolls the settings to show it a
/// little below their top.
fn scroll_mark(label: &'static str) -> Option<impl IntoElement> {
    let handle = SOUGHT.with_borrow(|s| s.as_ref().filter(|s| s.label == label).and_then(|s| s.scroll.clone()))?;
    Some(canvas(|_, _, _| (), move |bounds, _, window, _| {
        let view = handle.bounds();
        let offset = handle.offset();
        let max = handle.max_offset().height;
        let y = (offset.y - (bounds.top() - view.top() - px(24.))).clamp(-max, px(0.));
        handle.set_offset(point(offset.x, y));
        SOUGHT.with_borrow_mut(|s| if let Some(s) = s.as_mut() { s.scroll = None; });
        window.refresh();
    }).absolute().size_full())
}

/// A setting's name as the rows show it; marked when a search went to it.
pub(crate) fn setting_label(label: &'static str) -> Div {
    let p = pal();
    div().relative().font_weight(FontWeight::MEDIUM)
        .when(sought(label), |v| v.mx(px(-4.)).px(px(4.)).rounded(px(ui::ITEM_RADIUS)).bg(c(p.warn_bg)).text_color(c(p.warn)))
        .children(scroll_mark(label))
        .child(label)
}

/// A section heading that a search can also go to.
pub(super) fn setting_section(label: &'static str) -> Div {
    div().relative().child(ui::section(label)).children(scroll_mark(label))
}

/// A setting's words on the left; the caller adds its control on the right.
fn row(label: &'static str, desc: &'static str) -> Div {
    let p = pal();
    div().flex().items_center().gap(px(12.))
        .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
            .child(setting_label(label))
            .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(desc)))
}

impl Editor {
    /// The update badge or button pressed (workspace::updater): a release found is downloaded
    /// once the user says yes to its version, notes and hash; a downloaded one is installed once
    /// the user says yes again, with what would close named first. Nothing happens on its own.
    pub(crate) fn update_pressed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.workspace.as_ref() else { return };
        match w.update.state.clone() {
            UpdateState::Available(m) => {
                let mut detail = i18n::tr!("update.ask.detail", size = i18n::fmt::bytes(m.size), hash = m.short_hash());
                if !Updater::notes(&m).is_empty() { detail = format!("{}\n\n{detail}", Updater::notes(&m)); }
                let answer = ui::ask(window, PromptLevel::Info, &i18n::tr!("update.ask.title", version = m.version), Some(&detail), &[i18n::t("update.ask.download.btn"), i18n::t("common.cancel")], cx);
                cx.spawn(async move |this, cx| {
                    if answer.await == Ok(0) {
                        this.update(cx, |this, cx| {
                            if let Some(w) = this.workspace.as_mut() { w.update.download(); }
                            cx.notify();
                        }).ok();
                    }
                }).detach();
            }
            UpdateState::Ready(m, msi) => {
                // What quitting would end: unsaved files (saved first), agents at work, terminals.
                let dirty: Vec<std::path::PathBuf> = self.tabs.paths().iter().filter(|p| if self.path.as_ref() == Some(*p) { self.buffer.dirty() } else { self.parked.get(*p).is_some_and(|d| d.buffer.dirty()) }).cloned().collect();
                let terminals: Vec<String> = self.terminals.iter().filter(|t| t.alive).map(|t| if t.title().is_empty() { t.cwd.clone() } else { t.title().to_string() }).collect();
                let mut closing = vec![];
                if !dirty.is_empty() { closing.push(i18n::tr!("update.install.unsaved", v = dirty.iter().map(|p| file_name(p)).collect::<Vec<_>>().join(", "))); }
                if !w.busy.is_empty() { closing.push(i18n::tr!("update.install.agents", n = w.busy.len())); }
                if !terminals.is_empty() { closing.push(i18n::tr!("update.install.terminals", v = terminals.join(", "))); }
                let mut detail = i18n::t("update.install.detail").to_string();
                if !closing.is_empty() { detail = format!("{detail}\n\n{}", i18n::tr!("update.install.closing", v = closing.join("\n"))); }
                let yes = if dirty.is_empty() { i18n::t("update.install.btn") } else { i18n::t("update.install.save.btn") };
                let answer = ui::ask(window, PromptLevel::Warning, &i18n::tr!("update.install.title", version = m.version), Some(&detail), &[yes, i18n::t("common.cancel")], cx);
                cx.spawn_in(window, async move |this, cx| {
                    if answer.await != Ok(0) { return; }
                    this.update_in(cx, |this, window, cx| {
                        let shown = this.path.clone();
                        let mut unsaved = vec![];
                        for path in dirty {
                            this.load(path.clone(), cx);
                            this.save(&Save, window, cx);
                            if this.path.as_ref() != Some(&path) || this.buffer.dirty() { unsaved.push(file_name(&path)); }
                        }
                        if let Some(path) = shown { this.load(path, cx); }
                        let started = match unsaved.is_empty() {
                            false => Err(i18n::tr!("update.install.save_failed", v = unsaved.join(", "))),
                            true => crate::workspace::updater::install(&m, &msi),
                        };
                        match started {
                            Ok(()) => {
                                this.flush_layout();
                                cx.quit();
                            }
                            Err(why) => if let Some(w) = this.workspace.as_mut() { w.update.state = UpdateState::Failed(why); },
                        }
                        cx.notify();
                    }).ok();
                }).detach();
            }
            _ => {}
        }
    }
    /// Puts the cursor in the settings' search box (Ctrl+F while the settings are shown).
    pub fn focus_settings_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(w) = self.workspace.as_mut() {
            if w.ai_field != Some(SEARCH_FIELD) {
                w.input = Some(ai::Prompt::default());
                w.ai_field = Some(SEARCH_FIELD);
            }
            w.typing = true;
            w.adding_agent = false;
            w.error.clear();
        }
        window.focus(&self.native_input_focus);
        cx.notify();
    }
    /// A test command typed in the settings: nothing is kept until the user says yes in the
    /// system's own dialog, with the command and the folder in front of them. It is a program
    /// Pado will run after an agent's work, so no click inside the window can stand in for that.
    pub fn settings_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.workspace.as_ref().is_some_and(|w| w.view == View::Agents) {
            return self.mcp_submit(window, cx);
        }
        if self.vsx_submit(cx) {
            return true;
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
        if w.ai_field == Some(SEARCH_FIELD) {
            if let Some(first) = crate::settings_meta::search(&input.text).first() {
                seek(w, first, &self.settings_scroll);
            }
            cx.notify();
            return true;
        }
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
                // One more for the chain: "URL [model]", or Copilot's program (always elsewhere).
                (adding, false) if adding.starts_with("fim:") => match ai::provider::Kind::of_field(adding).ok_or_else(|| i18n::t("settings.ai.unknown_provider").to_string()).and_then(|kind| ai::provider::Link::parse(kind, &text)) {
                    Ok(link) => link.remote(),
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
            let what = if field.starts_with("fim") { i18n::t("settings.ai.remote_fim_what") } else { i18n::t("settings.ai.remote_edit_what") };
            let detail = i18n::tr!("settings.ai.remote_detail", v = input.text.trim(), what = what);
            let answer = ui::ask(window, PromptLevel::Warning, i18n::t("settings.ai.remote_title"), Some(&detail), &[i18n::t("settings.ai.remote.btn"), i18n::t("common.cancel")], cx);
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
            w.error = i18n::t("editor.folder.open_first").into();
            cx.notify();
            return true;
        };
        let detail = i18n::tr!("settings.test.confirm_detail", command = command, v = root.display());
        let answer = ui::ask(window, PromptLevel::Warning, i18n::t("settings.test.confirm_title"), Some(&detail), &[i18n::t("settings.test.confirm.btn"), i18n::t("common.cancel")], cx);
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
        let detail = i18n::tr!("settings.storage.clean_detail", removal_lines = removal_lines(&plan).iter().map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n"));
        let answer = ui::ask(window, PromptLevel::Warning, i18n::t("settings.storage.clean_title"), Some(&detail), &[i18n::t("common.delete.btn"), i18n::t("common.cancel")], cx);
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
        let detail = i18n::tr!("settings.flow.auto_next_detail", folder = folder);
        let answer = ui::ask(window, PromptLevel::Warning, i18n::t("settings.flow.change_title"), Some(&detail), &[i18n::t("settings.change.btn"), i18n::t("common.cancel")], cx);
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
    /// The board supervisor's policy. Doing less unasked, or watching closer, just happens; doing
    /// more unasked (starting work, a longer or no turn limit, more retries) is asked in the
    /// system's own dialog first.
    pub fn choose_supervisor_policy(&mut self, new: pado_core::supervise::Policy, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.workspace.as_mut() else { return };
        let old = w.supervise_policy.clone();
        if old == new {
            return;
        }
        if old.loosened(&new).is_empty() {
            if let Err(e) = w.set_supervisor_policy(new, false) {
                w.error = e;
            }
            return cx.notify();
        }
        let mut lines = vec![];
        if !old.auto_start && new.auto_start {
            lines.push(i18n::t("settings.supervisor.more.auto_start"));
        }
        if old.turn_seconds != 0 && (new.turn_seconds == 0 || new.turn_seconds > old.turn_seconds) {
            lines.push(i18n::t("settings.supervisor.more.turn"));
        }
        if new.tries > old.tries {
            lines.push(i18n::t("settings.supervisor.more.tries"));
        }
        let folder = w.root.as_ref().map(|r| r.display().to_string()).unwrap_or_default();
        let detail = i18n::tr!("settings.supervisor.detail", lines = lines.iter().map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n"), folder = folder);
        let answer = ui::ask(window, PromptLevel::Warning, i18n::t("settings.supervisor.change_title"), Some(&detail), &[i18n::t("settings.change.btn"), i18n::t("common.cancel")], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut()
                        && let Err(e) = w.set_supervisor_policy(new, true)
                    {
                        w.error = e;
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
        let detail = i18n::tr!("settings.flow.no_review_detail", folder = folder);
        let answer = ui::ask(window, PromptLevel::Warning, i18n::t("settings.flow.change_title"), Some(&detail), &[i18n::t("settings.change.btn"), i18n::t("common.cancel")], cx);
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
            (_, None) if now.block_at.is_some() => i18n::t("settings.gate.ask_only"),
            (Level::Danger, _) => i18n::t("settings.gate.danger_only"),
            _ => i18n::t("settings.gate.ask_less"),
        };
        let detail = i18n::t("settings.gate.less_detail");
        let answer = ui::ask(window, PromptLevel::Warning, &i18n::tr!("settings.gate.change_title", what = what), Some(detail), &[i18n::t("settings.change.btn"), i18n::t("common.cancel")], cx);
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
    /// The settings view: the gate, tests and commits, providers, the shell and storage.
    pub(super) fn settings_view(&self, v: Stateful<Div>, input: &Option<String>, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(w) = self.workspace.as_ref() else { return v };
        let view = w.view;
        let p = pal();
        let gate_policy = w.gate_policy();
        let tests = w.tests.clone();
        let (commits, reviewer) = (w.board.commit, w.flow.cross_review.clone());
        let auto_check = crate::workspace::compare::auto_check_on(&w.host.data);
        let (storage, measuring, cleaned) = (w.storage.clone().filter(|_| view == View::Settings), w.measuring, w.cleaned.clone());
        let storage_folders = w.storage_folders.clone();
        let (copy_survey, surveying, copy_note, copies_done) = (w.copy_survey.clone().filter(|_| view == View::Settings), w.surveying, w.copy_note.clone(), w.copies_done().len());
        let auto_next = w.flow.auto_next;
        let policy = w.supervise_policy.clone();
        let settings_tab = w.settings_tab;
        let ai_field = w.ai_field;
        let shell_now = w.shell.clone();
        let editing = w.typing;
        // The inline providers, and what helps choose them: local servers already running (asked
        // only while this tab is open), and the agent asked for longer suggestions.
        let completion_links = ai::chain();
        let completion_env = ai::from_environment(false);
        // A search shows the settings that match instead of a category.
        let query = input.clone().filter(|_| ai_field == Some(SEARCH_FIELD));
        let searching = query.as_deref().is_some_and(|q| !q.trim().is_empty());
        let tab = if searching { u8::MAX } else { settings_tab };
        // A setting gone to stays marked only while its category is shown.
        SOUGHT.with_borrow_mut(|s| if s.as_ref().is_some_and(|s| s.category != tab) { *s = None; });
        if tab == Category::Ai.index() && ai::detect::found().is_none() && !ai::detect::looking() {
            ai::detect::start();
        }
        let completion_found = ai::detect::found();
        let longer_agent = w.longer_agent().map(|(_, label, ..)| label);
        let paper = theme::name() == "Pado Paper";
        let data = w.host.data.clone();
        let (agent_now, agent_models, agent_efforts, installed) = (w.agent.clone(), w.agent_model.clone(), w.agent_effort.clone(), w.installed.clone());
        let defaults = crate::workspace::settings::AgentDefaults::load(&data);
        let recent_on = w.recent_context;
        let editor_import = w.editor_import.clone();
        let keep_on = self.terminal_keep();
        let (offline_on, allow_now) = (pado_core::net::offline(), pado_core::net::allowed().join(", "));
        let (update_settings, update_state, update_signed) = (pado_core::updater::Settings::load(&data), w.update.state.clone(), pado_core::updater::Source::github().signed());
        let search_val = query.clone().unwrap_or_default();
        let search_on = ai_field == Some(SEARCH_FIELD) && editing;
        let (entity, focus) = (cx.entity(), self.native_input_focus.clone());
        let (entity2, focus2) = (entity.clone(), focus.clone());
        let sidebar = div()
            .w(px(176.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(2.))
            // The search box: any setting by its words in either language, its key, or another name.
            .child(div().id("native-settings-search").relative().mb(px(6.)).h(px(30.)).px(px(9.)).flex().items_center().gap(px(7.)).rounded(px(ui::CONTROL_RADIUS)).border_1().border_color(c(if search_on { p.fg4 } else { p.line })).bg(c(p.sunken)).cursor(CursorStyle::IBeam)
                // What is typed comes here: no composer is drawn under the settings while searching.
                .when(search_on, |v| v.child(canvas(|_, _, _| (), move |bounds, _, window, cx| {
                    entity.update(cx, |editor, _| editor.native_input_bounds = Some(bounds));
                    window.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                }).absolute().size_full()))
                .child(ui::icon("search", 13., p.fg3))
                .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).text_color(c(if search_val.is_empty() { p.fg4 } else { p.fg })).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if search_val.is_empty() { i18n::t("settings.search.placeholder").to_string() } else if search_on { format!("{search_val}\u{258f}") } else { search_val.clone() }))
                .tooltip(ui::tip(i18n::t("settings.search.tip")))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.focus_settings_search(window, cx))))
            .children(Category::ALL.into_iter().map(|category| {
                let (idx, icon_name, label) = (category.index(), category.icon(), i18n::t(category.label_key()));
                let on = tab == idx;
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
                            w.show_settings(idx);
                        }
                        SOUGHT.with_borrow_mut(|s| *s = None);
                        this.settings_scroll.set_offset(point(px(0.), px(0.)));
                        cx.notify();
                    }))
            }))
            .child(div().pt(px(8.)).mt(px(6.)).border_t_1().border_color(c(p.line))
                .child(div().id("native-settings-json").h(px(28.)).px(px(10.)).w_full().flex().items_center().gap(px(8.)).rounded(px(ui::CONTROL_RADIUS)).text_size(px(12.5)).text_color(c(p.fg2))
                    .hover(move |s| s.bg(c(p.hover)).text_color(c(p.fg))).active(move |s| s.bg(c(p.sunken))).cursor(CursorStyle::PointingHand)
                    .child(ui::icon("code", 13., p.fg3))
                    .child(i18n::t("settings.open_json"))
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
            .when(tab == Category::Editor.index(), |col| {
                let prefs = theme::editor_prefs();
                let keymap_now = crate::workspace::settings::keymap(&data);
                let completion_now = crate::completion::prefs(&data);
                let update = |this: &mut Editor, next: theme::EditorPrefs, cx: &mut Context<Editor>| {
                    if let Some(w) = this.workspace.as_mut() {
                        if let Err(e) = theme::set_editor_prefs(&w.host.data, next) {
                            w.error = e;
                        }
                    }
                    cx.notify();
                };
                col.child(ui::section(i18n::t("settings.editor.font_section")))
                    .child(ui::card().gap(px(10.))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                .child(setting_label(i18n::t("settings.editor.font_size.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.editor.font_size.desc"))))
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
                                .child(setting_label(i18n::t("settings.editor.line_height.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.editor.line_height.desc"))))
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
                    .child(ui::section(i18n::t("settings.editor.indent_section")))
                    .child(ui::card().gap(px(10.))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                .child(setting_label(i18n::t("settings.editor.tab_size.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.editor.tab_size.desc"))))
                            .child(ui::segmented()
                                .child(ui::segment("native-tab-2", i18n::t("settings.editor.tab_2.btn"), prefs.tab_size == 2).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { let mut next = prefs; next.tab_size = 2; update(this, next, cx); })))
                                .child(ui::segment("native-tab-4", i18n::t("settings.editor.tab_4.btn"), prefs.tab_size == 4).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { let mut next = prefs; next.tab_size = 4; update(this, next, cx); })))
                                .child(ui::segment("native-tab-8", i18n::t("settings.editor.tab_8.btn"), prefs.tab_size == 8).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { let mut next = prefs; next.tab_size = 8; update(this, next, cx); })))))
                        .child(div().pt(px(8.)).border_t_1().border_color(c(p.line)).flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                .child(setting_label(i18n::t("settings.editor.spaces.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.editor.spaces.desc"))))
                            .child(ui::switch("native-insert-spaces", prefs.insert_spaces).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                let mut next = prefs;
                                next.insert_spaces = !next.insert_spaces;
                                update(this, next, cx);
                            }))))
                        .child(div().pt(px(8.)).border_t_1().border_color(c(p.line)).flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                .child(setting_label(i18n::t("settings.editor.line_numbers.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.editor.line_numbers.desc"))))
                            .child(ui::switch("native-line-numbers", prefs.line_numbers).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                let mut next = prefs;
                                next.line_numbers = !next.line_numbers;
                                update(this, next, cx);
                            }))))
                        .child(div().pt(px(8.)).border_t_1().border_color(c(p.line)).flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                .child(setting_label(i18n::t("settings.editor.blame.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.editor.blame.desc"))))
                            .child(ui::switch("native-line-blame", prefs.line_blame).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                let mut next = prefs;
                                next.line_blame = !next.line_blame;
                                update(this, next, cx);
                            })))))
                    .child(ui::section(i18n::t("settings.editor.keymap_section")))
                    .child(ui::card().gap(px(10.))
                        .child(row(i18n::t("settings.editor.keymap.label"), i18n::t("settings.editor.keymap.desc"))
                            .child(ui::segmented().children(crate::workspace::settings::KEYMAPS.into_iter().enumerate().map(|(i, id)| {
                                let label = match id { "vscode" => "VS Code", "jetbrains" => "JetBrains", _ => "Vim" };
                                let ready = id == "vscode";
                                let seg = ui::segment(("native-keymap", i), label, keymap_now == id);
                                if ready {
                                    seg.on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.put_setting(crate::workspace::settings::KEYMAP_KEY, serde_json::json!(id)); } cx.notify(); }))
                                } else {
                                    seg.opacity(0.5).tooltip(ui::tip(i18n::t("settings.editor.keymap.soon.tip")))
                                }
                            })))))
                    .child(ui::card().gap(px(10.))
                        .child(row(i18n::t("settings.editor.import.label"), i18n::t("settings.editor.import.desc"))
                            .child(ui::secondary("native-editor-import-find", if editor_import.is_some() { i18n::t("settings.ai.detect_again.btn") } else { i18n::t("settings.editor.import.find.btn") }).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() { w.find_editor_settings(); }
                                cx.notify();
                            }))))
                        .when_some(editor_import.clone(), |card, (found, done)| card
                            .when(found.is_empty(), |card| card.child(ui::muted(i18n::t("onboarding.import.none")).text_size(px(12.))))
                            .children(found.into_iter().enumerate().map(|(i, source)| {
                                let n = pado_core::import::editor_settings(&source.settings).len();
                                let note = match &done {
                                    Some((at, Ok(taken))) if *at == i => i18n::tr!("onboarding.import.done", n = taken),
                                    Some((at, Err(e))) if *at == i => e.clone(),
                                    _ if source.unsupported => i18n::t("onboarding.import.unsupported").to_string(),
                                    _ => i18n::tr!("onboarding.import.found", n = n),
                                };
                                div().flex().items_center().gap(px(10.)).text_size(px(12.5))
                                    .child(div().flex_1().min_w(px(0.)).flex().flex_col()
                                        .child(div().font_weight(FontWeight::MEDIUM).child(source.label))
                                        .child(div().text_size(px(11.5)).text_color(c(p.fg3)).child(note)))
                                    .when(!source.unsupported && n > 0, |d| d.child(ui::secondary(("native-editor-import", i), i18n::t("onboarding.import.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                        if let Some(w) = this.workspace.as_mut() { w.import_editor_settings(i); }
                                        cx.notify();
                                    }))))
                            }))
                            .child(div().text_size(px(11.5)).text_color(c(p.fg4)).child(i18n::t("onboarding.import.why")))))
                    .child(ui::section(i18n::t("settings.completion.section")))
                    .child(ui::card().gap(px(10.))
                        .child(row(i18n::t("settings.completion.auto.label"), i18n::t("settings.completion.auto.desc"))
                            .child(ui::switch("native-completion-auto", completion_now.auto).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() { w.put_setting(crate::completion::AUTO_KEY, serde_json::json!(!completion_now.auto)); }
                                this.completion_prefs_changed();
                                cx.notify();
                            }))))
                        .child(row(i18n::t("settings.completion.delay.label"), i18n::t("settings.completion.delay.desc")).pt(px(8.)).border_t_1().border_color(c(p.line))
                            .child(ui::segmented().children(crate::completion::DELAYS.into_iter().enumerate().map(|(i, ms)| {
                                ui::segment(("native-completion-delay", i), i18n::tr!("settings.completion.delay.ms", n = ms), completion_now.delay.as_millis() as u64 == ms).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() { w.put_setting(crate::completion::DELAY_KEY, serde_json::json!(ms)); }
                                    this.completion_prefs_changed();
                                    cx.notify();
                                }))
                            })))))
                    .child(self.lsp_servers_section(cx))
                    .child(ui::section(i18n::t("settings.themes.snippets.section")))
                    .child(self.snippets_row(cx))
                    .child(div().flex().justify_end()
                        .child(ui::ghost("native-editor-prefs-reset", i18n::t("settings.editor.reset.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            update(this, theme::EditorPrefs::DEFAULT, cx);
                        }))))
            })
            .when(tab == Category::General.index(), |col| {
                // How to begin, first: the sample, the guide, and what the guide leaves to here.
                col.child(ui::section(i18n::t("settings.onboarding.section")))
                    .child(ui::card().gap(px(10.))
                        .child(row(i18n::t("settings.sample.label"), i18n::t("settings.sample.desc"))
                            .child(ui::primary("native-sample-start", i18n::t("settings.sample.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.start_sample(window, cx)))))
                        .child(row(i18n::t("settings.onboarding.label"), i18n::t("settings.onboarding.desc")).pt(px(8.)).border_t_1().border_color(c(p.line))
                            .child(ui::secondary("native-onboarding-open", i18n::t("settings.onboarding.open.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                                if let Some(w) = this.workspace.as_mut() { w.open_onboarding(); }
                                window.focus(&this.onboarding_focus);
                                cx.notify();
                            }))))
                        .child(div().pt(px(8.)).border_t_1().border_color(c(p.line)).flex().flex_wrap().items_center().gap(px(6.))
                            .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("onboarding.later.title")))
                            .children(crate::workspace::onboarding::LATER.into_iter().enumerate().map(|(i, (id, label))| {
                                ui::ghost(("native-later", i), i18n::t(label)).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let (Some(w), Some(m)) = (this.workspace.as_mut(), crate::settings_meta::SETTINGS.iter().find(|m| m.id == id)) { seek(w, m, &this.settings_scroll); }
                                    cx.notify();
                                }))
                            }))))
                    .child(ui::section(i18n::t("settings.look.section")))
                    .child(ui::card().gap(px(10.))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                .child(setting_label(i18n::t("settings.look.theme.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.look.theme.desc"))))
                            .child(ui::segmented()
                                .child(ui::segment("native-theme-ink", "Pado Ink", !paper && !theme::follows_system() && theme::imported().is_none()).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        if let Err(e) = theme::set(&w.host.data, false) {
                                            w.error = e;
                                        }
                                    }
                                    cx.notify();
                                })))
                                .child(ui::segment("native-theme-paper", "Pado Paper", paper && !theme::follows_system()).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        if let Err(e) = theme::set(&w.host.data, true) {
                                            w.error = e;
                                        }
                                    }
                                    cx.notify();
                                })))
                                .child(ui::segment("native-theme-system", i18n::t("settings.look.theme_system.btn"), theme::follows_system()).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        if let Err(e) = theme::follow_system(&w.host.data) {
                                            w.error = e;
                                        }
                                    }
                                    cx.notify();
                                })))))
                        // The screens' language: the next frame is drawn in it, with no restart.
                        .child(div().flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                .child(setting_label(i18n::t("settings.look.language.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.look.language.desc"))))
                            .child(ui::segmented().children([
                                (i18n::Choice::Auto, i18n::t("settings.look.language_auto.btn")),
                                (i18n::Choice::Ko, "한국어"),
                                (i18n::Choice::En, "English"),
                            ].into_iter().map(|(choice, label)| ui::segment(("native-language", choice as usize), label, i18n::choice() == choice).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    if let Err(e) = theme::set_language(&w.host.data, choice) {
                                        w.error = e;
                                    }
                                }
                                cx.notify();
                            })))))))
                    .child(self.imports_section(cx))
                    // Badges in the window; Pado shows no system notifications.
                    .child(ui::section(i18n::t("settings.notify.section")))
                    .child(ui::card().gap(px(10.)).children(crate::workspace::settings::NOTIFY_KEYS.into_iter().enumerate().map(|(i, (key, _))| {
                        let on = crate::workspace::settings::notify(&data, key);
                        let (label, desc) = match i { 0 => (i18n::t("settings.notify.task_done.label"), i18n::t("settings.notify.task_done.desc")), 1 => (i18n::t("settings.notify.gate.label"), i18n::t("settings.notify.gate.desc")), _ => (i18n::t("settings.notify.workers.label"), i18n::t("settings.notify.workers.desc")) };
                        row(label, desc).child(ui::switch(("native-notify", i), on).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() { w.put_setting(key, serde_json::json!(!on)); }
                            cx.notify();
                        })))
                    })))
                    // Offline mode (pado_core::net): what Pado itself connects to, and the
                    // company addresses it still reaches.
                    .child(ui::section(i18n::t("settings.net.section")))
                    .child(ui::card().gap(px(10.))
                        .child(row(i18n::t("settings.net.offline.label"), i18n::t("settings.net.offline.desc"))
                            .child(ui::switch("native-offline", offline_on).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() { w.set_offline(!offline_on); }
                                cx.notify();
                            }))))
                        .child(div().pt(px(8.)).border_t_1().border_color(c(p.line)).flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                .child(setting_label(i18n::t("settings.net.allow.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.net.allow.desc")))
                                .child(div().text_size(px(12.)).font(font(ui::MONO)).text_color(c(p.fg2)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if allow_now.is_empty() { i18n::t("settings.net.allow.none").to_string() } else { allow_now.clone() })))
                            .child(ui::secondary("native-net-allow", if allow_now.is_empty() { i18n::t("settings.set.btn") } else { i18n::t("settings.change.btn") }).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    let mut prompt = ai::Prompt::default();
                                    prompt.replace(None, &pado_core::net::allowed().join(", "), None, false);
                                    w.input = Some(prompt);
                                    w.typing = true; w.adding_agent = false;
                                    w.ai_field = Some("net_allow");
                                    w.error.clear();
                                }
                                window.focus(&this.native_input_focus);
                                cx.notify();
                            }))))
                        .when(editing && ai_field == Some("net_allow"), |v| {
                            let val = input.clone().unwrap_or_default();
                            v.child(
                                div().flex().items_center().gap(px(6.)).px(px(10.)).py(px(7.)).rounded(px(8.)).bg(c(p.sunken)).border_1().border_color(c(p.fg4))
                                    .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(12.)).text_color(c(if val.is_empty() { p.fg4 } else { p.fg })).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if val.is_empty() { i18n::t("settings.net.allow.placeholder").to_string() } else { format!("{val}\u{258f}") }))
                                    .child(ui::primary("native-inline-save-net-allow", i18n::t("editor.empty.save")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { this.settings_submit(window, cx); })))
                                    .child(ui::ghost("native-inline-cancel-net-allow", i18n::t("common.cancel")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.input = None; w.typing = false; w.ai_field = None; w.error.clear(); } cx.notify(); })))
                            )
                        }))
                    // Pado's own updates (workspace::updater): whether to look on its own, which
                    // releases, and what the last look found.
                    .child(ui::section(i18n::t("settings.update.section")))
                    .child(ui::card().gap(px(10.))
                        .child(row(i18n::t("settings.update.check.label"), i18n::t("settings.update.check.desc"))
                            .child(ui::switch("native-update-check", update_settings.check).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() { w.put_setting(pado_core::updater::CHECK_KEY, if update_settings.check { serde_json::json!(false) } else { serde_json::Value::Null }); }
                                cx.notify();
                            }))))
                        .child(row(i18n::t("settings.update.prerelease.label"), i18n::t("settings.update.prerelease.desc"))
                            .child(ui::switch("native-update-prerelease", update_settings.channel == pado_core::updater::Channel::Prerelease).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                let pre = update_settings.channel == pado_core::updater::Channel::Prerelease;
                                if let Some(w) = this.workspace.as_mut() { w.put_setting(pado_core::updater::CHANNEL_KEY, if pre { serde_json::Value::Null } else { serde_json::json!("prerelease") }); }
                                cx.notify();
                            }))))
                        .child(div().pt(px(8.)).border_t_1().border_color(c(p.line)).flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                .child(div().font_weight(FontWeight::MEDIUM).child(i18n::tr!("settings.update.current", version = pado_core::updater::current())))
                                .child(div().text_size(px(12.)).text_color(c(if matches!(update_state, UpdateState::Failed(_)) { p.warn } else { p.fg3 })).child(match &update_state {
                                    _ if !update_signed => i18n::t("settings.update.no_key").to_string(),
                                    UpdateState::Idle => String::new(),
                                    UpdateState::Checking => i18n::t("settings.update.checking").to_string(),
                                    UpdateState::Latest => i18n::t("settings.update.latest").to_string(),
                                    UpdateState::Available(m) => i18n::tr!("settings.update.available", version = m.version),
                                    UpdateState::Downloading(m) => i18n::tr!("settings.update.downloading", version = m.version),
                                    UpdateState::Ready(m, _) => i18n::tr!("settings.update.ready", version = m.version),
                                    UpdateState::Failed(why) => why.clone(),
                                })))
                            .when(matches!(update_state, UpdateState::Available(_) | UpdateState::Ready(..)), |row| row.child(ui::primary("native-update-get", if matches!(update_state, UpdateState::Ready(..)) { i18n::t("settings.update.install.btn") } else { i18n::t("settings.update.get.btn") }).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.update_pressed(window, cx)))))
                            .when(update_signed, |row| row.child(ui::secondary("native-update-now", i18n::t("settings.update.now.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() { let data = w.host.data.clone(); w.update.check_now(&data); }
                                cx.notify();
                            }))))))
            })
            .when(tab == Category::Ai.index(), |col| {
                let chosen = ai::provider();
                let said = |editing: bool, url: &str| if ai::from_environment(editing) { i18n::t("settings.ai.from_env").to_string() } else if url.is_empty() { i18n::t("settings.ai.off").to_string() } else { url.chars().take(120).collect() };
                let ai_row = |id: &'static str, title: &'static str, value: String, on: bool, field: &'static str, start: String, tip: &'static str, cx: &mut Context<Self>| {
                    div().flex().items_center().gap(px(12.))
                        .child(ui::dot(if on { p.ok } else { p.fg4 }))
                        .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                            .child(setting_label(title))
                            .child(div().text_size(px(12.)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(value)))
                        .child(ui::secondary(id, if start.is_empty() { i18n::t("settings.set.btn") } else { i18n::t("settings.change.btn") }).tooltip(ui::tip(tip)).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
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
                // The chain: each provider with how it has done, in the order they are tried.
                let mut chain_rows = vec![];
                for (i, link) in completion_links.iter().enumerate() {
                    let label = link.label();
                    let counts = ai::provider::stats::get(&label);
                    let resting = ai::provider::resting(&label).is_some();
                    let limit = if resting { i18n::t("settings.ai.limit_now").to_string() } else if counts.limited > 0 { i18n::tr!("settings.ai.limit_count", limited = counts.limited) } else { String::new() };
                    let model = if link.model.is_empty() { String::new() } else { format!(" · {}", link.model) };
                    let detail = i18n::tr!("settings.ai.link_detail", v = link.url.chars().take(80).collect::<String>(), model = model, shown = counts.shown, accepted = counts.accepted, rejected = counts.rejected, limit = limit);
                    chain_rows.push(div().flex().items_center().gap(px(12.))
                        .child(ui::dot(if resting { p.warn } else { p.ok }))
                        .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                            .child(div().font_weight(FontWeight::MEDIUM).child(format!("{}. {}{}", i + 1, i18n::core(&label), if link.remote() { i18n::t("settings.ai.remote") } else { i18n::t("settings.ai.local") })))
                            .child(div().text_size(px(12.)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(detail)))
                        .when(!completion_env && i > 0, |v| v.child(ui::ghost(("native-ai-chain-up", i), i18n::t("settings.ai.up.btn")).tooltip(ui::tip(i18n::t("settings.ai.up.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() && let Err(e) = w.raise_completion(i) { w.error = e; }
                            cx.notify();
                        }))))
                        .when(!completion_env, |v| v.child(ui::ghost(("native-ai-chain-remove", i), i18n::t("settings.ai.remove.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() && let Err(e) = w.remove_completion(i) { w.error = e; }
                            cx.notify();
                        })))));
                }
                // Local servers already running, offered as they are; else how to start one.
                let mut found_rows = vec![];
                match &completion_found {
                    None => found_rows.push(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.ai.detecting"))),
                    Some(list) if list.is_empty() => {
                        found_rows.push(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.ai.none_found")));
                        for (i, (name, command)) in ai::detect::STARTS.iter().enumerate() {
                            found_rows.push(div().flex().items_center().gap(px(8.))
                                .child(div().w(px(130.)).flex_none().text_size(px(12.)).child(*name))
                                .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg2)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(*command))
                                .child(ui::ghost(("native-ai-start-copy", i), i18n::t("settings.ai.copy.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(command.to_string()))))));
                        }
                    }
                    Some(list) => {
                        for (i, found) in list.iter().enumerate() {
                            let added = completion_links.contains(&found.link);
                            let link = found.link.clone();
                            found_rows.push(div().flex().items_center().gap(px(12.))
                                .child(ui::dot(p.ok))
                                .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                    .child(div().font_weight(FontWeight::MEDIUM).child(i18n::tr!("settings.ai.found", name = found.name, name2 = found.link.kind.name())))
                                    .child(div().text_size(px(12.)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(format!("{}{}", found.link.url, if found.link.model.is_empty() { String::new() } else { format!(" · {}", found.link.model) }))))
                                .when(!added && !completion_env, |v| v.child(ui::secondary(("native-ai-found-add", i), i18n::t("settings.ai.add.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() && let Err(e) = w.add_completion(link.clone()) { w.error = e; }
                                    cx.notify();
                                }))))
                                .when(added, |v| v.child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.ai.added")))));
                        }
                    }
                }
                let adding = ai_field.and_then(ai::provider::Kind::of_field);
                let longer_counts = ai::provider::stats::get(ai::provider::stats::LONGER);
                col.child(ui::section(i18n::t("settings.ai.completion_section")))
                    .child(ui::card().gap(px(10.))
                        .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(if completion_env { i18n::t("settings.ai.completion_env").to_string() } else if completion_links.is_empty() { i18n::t("settings.ai.completion_off").to_string() } else { i18n::t("settings.ai.completion_chain").to_string() }))
                        .children(chain_rows)
                        .when(!completion_env, |v| v.child(div().flex().flex_wrap().items_center().gap(px(6.))
                            .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.ai.add_label")))
                            .children(ai::provider::Kind::ALL.into_iter().enumerate().map(|(i, kind)| ui::secondary(("native-ai-add", i), kind.name()).tooltip(ui::tip(match kind {
                                ai::provider::Kind::Infill => i18n::t("settings.ai.kind.infill"),
                                ai::provider::Kind::OpenAi => i18n::t("settings.ai.kind.openai"),
                                ai::provider::Kind::Sweep => i18n::t("settings.ai.kind.sweep"),
                                ai::provider::Kind::Zeta => i18n::t("settings.ai.kind.zeta"),
                                ai::provider::Kind::Copilot => i18n::t("settings.ai.kind.copilot"),
                            })).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.input = Some(ai::Prompt::default());
                                    w.typing = true; w.adding_agent = false;
                                    w.ai_field = Some(kind.field());
                                    w.error.clear();
                                }
                                window.focus(&this.native_input_focus);
                                cx.notify();
                            }))))))
                        .when_some(adding.filter(|_| editing), |v, kind| {
                            let val = input.clone().unwrap_or_default();
                            v.child(
                                div().flex().items_center().gap(px(6.)).px(px(10.)).py(px(7.)).rounded(px(8.)).bg(c(p.sunken)).border_1().border_color(c(p.fg4))
                                    .child(div().flex_none().text_size(px(12.)).text_color(c(p.fg3)).child(kind.name()))
                                    .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(12.)).text_color(c(if val.is_empty() { p.fg4 } else { p.fg })).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if val.is_empty() { kind.example().to_string() } else { format!("{val}▏") }))
                                    .child(ui::primary("native-inline-save-fim", i18n::t("settings.ai.add.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { this.settings_submit(window, cx); })))
                                    .child(ui::ghost("native-inline-cancel-fim", i18n::t("common.cancel")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.input = None; w.typing = false; w.ai_field = None; w.error.clear(); } cx.notify(); })))
                            )
                        })
                        .child(div().h(px(1.)).bg(c(p.line)))
                        .children(found_rows)
                        .child(div().flex().items_center().gap(px(8.))
                            .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.ai.how_to_choose")))
                            .child(ui::ghost("native-ai-detect", if ai::detect::looking() { i18n::t("settings.ai.detecting.btn") } else { i18n::t("settings.ai.detect_again.btn") }).on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| { ai::detect::start(); cx.notify(); }))))
                        .child(div().h(px(1.)).bg(c(p.line)))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(ui::dot(if longer_agent.is_ok() { p.ok } else { p.fg4 }))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                .child(setting_label(i18n::t("settings.ai.longer.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(match &longer_agent {
                                    Ok(label) => i18n::tr!("settings.ai.longer.desc", label = label, shown = longer_counts.shown, accepted = longer_counts.accepted),
                                    Err(why) => why.clone(),
                                })))))
                    .child(ui::card().gap(px(10.))
                        .child(ai_row("native-ai-exclude", i18n::t("settings.ai.exclude.label"), ai::excludes().join(", "), true, "exclude", ai::excludes().join(", "), i18n::t("settings.ai.exclude.tip"), cx))
                        .when(editing && ai_field == Some("exclude"), |v| {
                            let val = input.clone().unwrap_or_default();
                            v.child(
                                div().flex().items_center().gap(px(6.)).px(px(10.)).py(px(7.)).rounded(px(8.)).bg(c(p.sunken)).border_1().border_color(c(p.fg4))
                                    .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(12.)).text_color(c(if val.is_empty() { p.fg4 } else { p.fg })).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if val.is_empty() { ai::EXCLUDE_DEFAULT.join(", ") } else { format!("{val}\u{258f}") }))
                                    .child(ui::primary("native-inline-save-exclude", i18n::t("editor.empty.save")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { this.settings_submit(window, cx); })))
                                    .child(ui::ghost("native-inline-cancel-exclude", i18n::t("common.cancel")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.input = None; w.typing = false; w.ai_field = None; w.error.clear(); } cx.notify(); })))
                            )
                        }))
                    .child(ui::section(i18n::t("settings.ai.edit_section")))
                    .child(ui::card().gap(px(10.))
                        .child(ai_row("native-ai-edit", i18n::t("settings.ai.edit_url.label"), said(true, &chosen.edit_url), ai::configured(true), "edit", chosen.edit_url.clone(), i18n::t("settings.ai.edit_url.tip"), cx))
                        .when(editing && ai_field == Some("edit"), |v| {
                            let val = input.clone().unwrap_or_default();
                            v.child(
                                div().flex().items_center().gap(px(6.)).px(px(10.)).py(px(7.)).rounded(px(8.)).bg(c(p.sunken)).border_1().border_color(c(p.fg4))
                                    .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(12.)).text_color(c(if val.is_empty() { p.fg4 } else { p.fg })).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if val.is_empty() { "https://.../chat/completions".to_string() } else { format!("{val}▏") }))
                                    .child(ui::primary("native-inline-save-edit", i18n::t("editor.empty.save")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { this.settings_submit(window, cx); })))
                                    .child(ui::ghost("native-inline-cancel-edit", i18n::t("common.cancel")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.input = None; w.typing = false; w.ai_field = None; w.error.clear(); } cx.notify(); })))
                            )
                        })
                        .child(ai_row("native-ai-model", i18n::t("settings.ai.edit_model.label"), if chosen.edit_model.is_empty() { i18n::t("settings.ai.edit_model.default").to_string() } else { chosen.edit_model.clone() }, !chosen.edit_model.is_empty(), "model", chosen.edit_model.clone(), i18n::t("settings.ai.edit_model.tip"), cx))
                        .when(editing && ai_field == Some("model"), |v| {
                            let val = input.clone().unwrap_or_default();
                            v.child(
                                div().flex().items_center().gap(px(6.)).px(px(10.)).py(px(7.)).rounded(px(8.)).bg(c(p.sunken)).border_1().border_color(c(p.fg4))
                                    .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(12.)).text_color(c(if val.is_empty() { p.fg4 } else { p.fg })).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if val.is_empty() { i18n::t("settings.ai.edit_model.placeholder").to_string() } else { format!("{val}▏") }))
                                    .child(ui::primary("native-inline-save-model", i18n::t("editor.empty.save")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { this.settings_submit(window, cx); })))
                                    .child(ui::ghost("native-inline-cancel-model", i18n::t("common.cancel")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.input = None; w.typing = false; w.ai_field = None; w.error.clear(); } cx.notify(); })))
                            )
                        }))
                    .child(ui::section(i18n::t("settings.ai.stats_section")))
                    .child(ui::card().gap(px(8.))
                        .child(row(i18n::t("settings.ai.stats.label"), i18n::t("settings.ai.stats.desc"))
                            .child(ui::ghost("native-ai-stats-reset", i18n::t("settings.ai.stats.reset.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.reset_completion_stats(); } cx.notify(); }))))
                        .children(completion_links.iter().map(|l| l.label()).chain([ai::provider::stats::LONGER.to_string()]).map(|label| {
                            let n = ai::provider::stats::get(&label);
                            let rate = if n.shown == 0 { "-".to_string() } else { i18n::fmt::percent(n.accepted as f64 / n.shown as f64) };
                            div().flex().gap(px(8.)).text_size(px(12.)).text_color(c(p.fg2))
                                .child(div().flex_1().min_w(px(0.)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(i18n::core(&label).to_string()))
                                .child(div().flex_none().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg3)).child(i18n::tr!("settings.ai.stats.row", shown = n.shown, accepted = n.accepted, rate = rate)))
                        })))
            })
            .when(tab == Category::Workspace.index(), |col| {
                let agents = default_agent_choices(installed.iter().filter(|(_, ok)| *ok).map(|(id, _)| id.as_str()));
                let default_agent = if defaults.agent.is_empty() { agent_now.clone() } else { defaults.agent.clone() };
                let claude_model = defaults.models.get("claude").cloned().or_else(|| agent_models.get("claude").cloned()).unwrap_or_default();
                let codex_effort = defaults.efforts.get("codex").cloned().or_else(|| agent_efforts.get("codex").cloned()).unwrap_or_default();
                col.child(ui::section(i18n::t("settings.agents.section")))
                    .child(ui::card().gap(px(10.))
                        .child(row(i18n::t("settings.agents.default.label"), i18n::t("settings.agents.default.desc"))
                            .child(ui::segmented().flex_wrap().children(agents.into_iter().enumerate().map(|(i, id)| {
                                let on = default_agent == id;
                                ui::segment(("native-default-agent", i), crate::acp::label(&id), on).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.set_default_agent(&id); } cx.notify(); }))
                            }))))
                        .child(row(i18n::t("settings.agents.model.label"), i18n::t("settings.agents.model.desc"))
                            .child(ui::segmented().children([("", i18n::t("settings.agents.auto.btn")), ("opus", "Opus"), ("sonnet", "Sonnet"), ("haiku", "Haiku")].into_iter().enumerate().map(|(i, (id, label))| {
                                ui::segment(("native-default-model", i), label, claude_model == id).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.set_agent_default("claude", "model", id); } cx.notify(); }))
                            }))))
                        .child(row(i18n::t("settings.agents.effort.label"), i18n::t("settings.agents.effort.desc"))
                            .child(ui::segmented().children([("", i18n::t("settings.agents.auto.btn")), ("low", i18n::t("settings.agents.effort_low.btn")), ("medium", i18n::t("settings.agents.effort_medium.btn")), ("high", i18n::t("settings.agents.effort_high.btn"))].into_iter().enumerate().map(|(i, (id, label))| {
                                ui::segment(("native-default-effort", i), label, codex_effort == id).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.set_agent_default("codex", "effort", id); } cx.notify(); }))
                            })))))
                    .child(ui::section(i18n::t("settings.agents.context_section")))
                    .child(ui::card()
                        .child(row(i18n::t("settings.agents.recent.label"), i18n::t("settings.agents.recent.desc"))
                            .child(ui::switch("native-recent-context", recent_on).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.set_recent_context(!recent_on); } cx.notify(); })))))
            })
            .when(tab == Category::Verify.index(), |col| {
                col
                    .child(ui::section(i18n::t("settings.test.section")))
                    .child(ui::card().gap(px(8.))
                        .child(div().flex().items_center().gap(px(10.))
                            .child(ui::dot(if tests.command.is_some() { p.ok } else if tests.off { p.fg4 } else { p.warn }))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                .child(setting_label(i18n::t("settings.test.label")))
                                .child(match (&tests.command, tests.off) {
                                    (Some(command), _) => div().font(font(ui::MONO)).text_size(px(12.)).text_color(c(p.fg2)).child(command.clone()),
                                    (None, true) => div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.test.off")),
                                    (None, false) => div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.test.unset")),
                                }))
                            .child(ui::secondary("native-test-write", if tests.command.is_some() { i18n::t("settings.change.btn") } else { i18n::t("settings.test.write.btn") }).tooltip(ui::tip(i18n::t("settings.test.write.tip"))).on_mouse_down(MouseButton::Left, cx.listener({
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
                            .when(!tests.off, |v| v.child(ui::ghost("native-test-off", i18n::t("settings.test.off.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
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
                                    .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(12.)).text_color(c(if val.is_empty() { p.fg4 } else { p.fg })).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if val.is_empty() { i18n::t("settings.test.placeholder").to_string() } else { format!("{val}▏") }))
                                    .child(ui::primary("native-inline-save-test", i18n::t("editor.empty.save")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { this.settings_submit(window, cx); })))
                                    .child(ui::ghost("native-inline-cancel-test", i18n::t("common.cancel")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.input = None; w.typing = false; w.ai_field = None; w.error.clear(); } cx.notify(); })))
                            )
                        }))
                    .child(ui::section(i18n::t("settings.done.section")))
                    .child(ui::card().gap(px(10.))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                .child(setting_label(i18n::t("settings.done.commit.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.done.commit.desc"))))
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
                                .child(setting_label(i18n::t("settings.done.next.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.done.next.desc"))))
                            .child(ui::switch("native-next-switch", auto_next).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.choose_auto_next(!auto_next, window, cx)))))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                .child(setting_label(i18n::t("settings.done.review.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.done.review.desc"))))
                            .child(ui::segmented().children([("", i18n::t("common.off.btn")), ("claude", "Claude"), ("codex", "Codex")].into_iter().enumerate().map(|(i, (id, label))| {
                                ui::segment(("native-reviewer", i), label, reviewer == id).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.choose_reviewer(id, window, cx)))
                            }))))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                .child(setting_label(i18n::t("compare.auto.setting.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("compare.auto.setting.desc"))))
                            .child(ui::switch("native-compare-auto-switch", auto_check).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() { w.put_setting(crate::workspace::compare::AUTO_CHECK_KEY, serde_json::json!(!auto_check)); }
                                cx.notify();
                            })))))
                    .child(ui::section(i18n::t("settings.supervisor.section")))
                    .child(ui::card().gap(px(10.))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                .child(setting_label(i18n::t("settings.supervisor.auto_start.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.supervisor.auto_start.desc"))))
                            .child(ui::switch("native-supervisor-auto-switch", policy.auto_start).on_mouse_down(MouseButton::Left, cx.listener({
                                let policy = policy.clone();
                                move |this, _, window, cx| this.choose_supervisor_policy(pado_core::supervise::Policy { auto_start: !policy.auto_start, ..policy.clone() }, window, cx)
                            }))))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                .child(setting_label(i18n::t("settings.supervisor.turn.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.supervisor.turn.desc"))))
                            .child(ui::segmented().children([0u64, 600, 1800, 3600].into_iter().enumerate().map(|(i, seconds)| {
                                let label = if seconds == 0 { i18n::t("common.off.btn").to_string() } else { ui::seconds_text(seconds) };
                                let policy = policy.clone();
                                ui::segment(("native-supervisor-turn", i), label, policy.turn_seconds == seconds).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.choose_supervisor_policy(pado_core::supervise::Policy { turn_seconds: seconds, ..policy.clone() }, window, cx)))
                            }))))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                .child(setting_label(i18n::t("settings.supervisor.tries.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.supervisor.tries.desc"))))
                            .child(ui::segmented().children((1..=pado_core::dispatch::TRIES_MOST).map(|tries| {
                                let policy = policy.clone();
                                ui::segment(("native-supervisor-tries", tries as usize), tries.to_string(), policy.tries == tries).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.choose_supervisor_policy(pado_core::supervise::Policy { tries, ..policy.clone() }, window, cx)))
                            })))))
                    .child(ui::section(i18n::t("settings.gate.section")))
                    .child(ui::card().gap(px(10.))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                .child(setting_label(i18n::t("settings.gate.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.gate.desc"))))
                            .child(ui::segmented().children([(pado_core::gate::Level::Info, i18n::t("settings.gate.all.btn")), (pado_core::gate::Level::Warn, i18n::t("settings.gate.warn.btn")), (pado_core::gate::Level::Danger, i18n::t("settings.gate.danger.btn"))].into_iter().enumerate().map(|(i, (level, label))| {
                                ui::segment(("native-gate-ask", i), label, gate_policy.ask_at == level).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.choose_gate_policy(Some(level), None, window, cx)))
                            }))))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                .child(setting_label(i18n::t("settings.gate.block.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.gate.block.desc"))))
                            .child(ui::switch("native-gate-block-switch", gate_policy.block_at.is_some()).on_mouse_down(MouseButton::Left, cx.listener({
                                let blocked = gate_policy.block_at.is_some();
                                move |this, _, window, cx| this.choose_gate_policy(None, Some(!blocked), window, cx)
                            })))))
            })
            .when(tab == Category::Terminal.index(), |col| {
                let shells = pado_core::pty::shells();
                let chosen = shells.iter().find(|s| s.id == shell_now).or(shells.first()).map(|s| s.id).unwrap_or("");
                col.child(ui::section(i18n::t("settings.terminal.section")))
                    .child(ui::card().gap(px(8.))
                        .child(div().flex().items_center().justify_between().gap(px(12.))
                            .child(div().flex().flex_col().gap(px(2.))
                                .child(setting_label(i18n::t("settings.terminal.shell.label")))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.terminal.shell.desc")))))
                        .child(ui::segmented().flex_wrap().gap(px(2.)).children(shells.into_iter().enumerate().map(|(i, s)| {
                            ui::segment(("native-shell", i), s.name, s.id == chosen).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.choose_shell(s.id);
                                }
                                cx.notify();
                            }))
                        }))))
                    .child(ui::card()
                        .child(row(i18n::t("settings.terminal.keep.label"), i18n::t("settings.terminal.keep.desc"))
                            .child(ui::switch("native-terminal-keep", keep_on).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() { w.put_setting(crate::terminal::KEEP_ALIVE_KEY, serde_json::json!(!keep_on)); }
                                cx.notify();
                            }))))
                        .child(row(i18n::t("settings.terminal.end_all.label"), i18n::t("settings.terminal.end_all.desc"))
                            .child(ui::secondary("native-terminal-end-all", i18n::t("settings.terminal.end_all.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                this.end_kept_terminals();
                                cx.notify();
                            })))))
            })
            .when(tab == Category::Storage.index(), |col| {
                col.child(ui::section(i18n::t("settings.storage.section")))
                    .child(ui::card().gap(px(8.))
                        .child(match &storage {
                            None => ui::muted(i18n::t("settings.storage.intro")).text_size(px(12.)),
                            Some((parts, plan)) => {
                                let total: u64 = parts.iter().map(|part| part.bytes).sum();
                                let lines = removal_lines(plan);
                                div().flex().flex_col().gap(px(3.)).text_size(px(12.)).line_height(px(18.))
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child(i18n::tr!("settings.storage.total", size = size_text(total))))
                                    .children(parts.iter().take(6).map(|part| div().flex().gap(px(8.)).text_color(c(p.fg2)).child(div().flex_1().min_w(px(0.)).child(part_name(&part.name).to_string())).child(div().flex_none().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg3)).child(size_text(part.bytes)))))
                                    .when(!storage_folders.is_empty(), |v| v.child(div().pt(px(6.)).font_weight(FontWeight::SEMIBOLD).child(i18n::t("settings.storage.by_folder"))))
                                    .children(storage_folders.iter().take(6).map(|f| {
                                        let name = if f.folder.is_empty() { i18n::t("settings.storage.unknown_folder").to_string() } else { f.folder.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or(f.folder.as_str()).to_string() };
                                        let made_of = f.parts.iter().take(2).map(|part| format!("{} {}", part_name(&part.name), size_text(part.bytes))).collect::<Vec<_>>().join(" · ");
                                        div().flex().gap(px(8.)).text_color(c(p.fg2))
                                            .child(div().flex_1().min_w(px(0.)).flex().flex_col()
                                                .child(div().whitespace_nowrap().overflow_hidden().text_ellipsis().child(name))
                                                .child(div().whitespace_nowrap().overflow_hidden().text_ellipsis().text_size(px(11.)).text_color(c(p.fg3)).child(if f.folder.is_empty() { made_of } else { format!("{} · {made_of}", f.folder) })))
                                            .child(div().flex_none().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg3)).child(size_text(f.bytes)))
                                    }))
                                    .child(div().pt(px(4.)).text_color(c(if lines.is_empty() { p.fg3 } else { p.warn })).child(if lines.is_empty() { i18n::t("settings.storage.nothing").to_string() } else { i18n::tr!("settings.storage.removable", v = lines.join(" · ")) }))
                            }
                        })
                        .when(!cleaned.is_empty(), |v| v.child(div().text_size(px(12.)).text_color(c(p.ok)).child(cleaned.clone())))
                        .child(div().flex().items_center().gap(px(6.))
                            .child(ui::secondary("native-storage-measure", if storage.is_some() { i18n::t("settings.storage.measure_again.btn") } else { i18n::t("settings.storage.measure.btn") }).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.measure_storage();
                                }
                                cx.notify();
                            })))
                            .when(storage.as_ref().is_some_and(|(_, plan)| !plan.is_empty()), |v| v.child(ui::secondary("native-storage-clean", i18n::t("settings.storage.clean.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.clean_storage(window, cx)))))
                            .child(if measuring { ui::wave(16., 11.).into_any_element() } else { div().into_any_element() })))
                    .child(ui::section(i18n::t("settings.copies.section")))
                    .child(ui::card().gap(px(8.))
                        .child(match &copy_survey {
                            None => ui::muted(i18n::t("settings.copies.intro")).text_size(px(12.)),
                            Some(rows) if rows.is_empty() => ui::muted(i18n::t("settings.copies.none")).text_size(px(12.)),
                            Some(rows) => div().flex().flex_col().gap(px(3.)).text_size(px(12.)).line_height(px(18.))
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(i18n::tr!("settings.copies.total", n = rows.len(), size = size_text(rows.iter().map(|row| row.bytes).sum()))))
                                .children(rows.iter().take(pado_core::worktree::MAX_COPIES).map(|row| div().flex().gap(px(8.))
                                    .child(div().flex_1().min_w(px(0.)).text_color(c(p.fg2)).child(if row.title.is_empty() { i18n::t("settings.copies.untitled").to_string() } else { row.title.clone() }))
                                    .child(div().flex_none().text_color(c(if row.waiting == Some(0) { p.fg3 } else { p.warn })).child(match row.waiting { Some(0) => i18n::t("settings.copies.nothing_waiting").to_string(), Some(n) => i18n::tr!("settings.copies.waiting", n = n), None => i18n::t("settings.copies.unknown").to_string() }))
                                    .child(div().flex_none().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg3)).child(size_text(row.bytes))))),
                        })
                        .when(!copy_note.is_empty(), |v| v.child(div().text_size(px(12.)).text_color(c(p.ok)).child(copy_note.clone())))
                        .child(div().flex().items_center().gap(px(6.))
                            .child(ui::secondary("native-copies-survey", if copy_survey.is_some() { i18n::t("settings.copies.again.btn") } else { i18n::t("settings.copies.survey.btn") }).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.copy_note.clear();
                                    w.survey_copies();
                                }
                                cx.notify();
                            })))
                            .when(copy_survey.is_some() && copies_done > 0, |v| v.child(ui::secondary("native-copies-sweep", i18n::tr!("settings.copies.sweep.btn", copies_done = copies_done)).tooltip(ui::tip(i18n::t("settings.copies.sweep.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.sweep_copies();
                                }
                                cx.notify();
                            }))))
                            .child(if surveying { ui::wave(16., 11.).into_any_element() } else { div().into_any_element() })))
                    .child(setting_section(i18n::t("settings.privacy.label")))
                    .child(ui::card().child(ui::muted(i18n::t("settings.privacy.desc")).text_size(px(12.))))
            })
            .when(searching, |col| {
                let hits = crate::settings_meta::search(query.as_deref().unwrap_or(""));
                col.child(ui::section(i18n::tr!("settings.search.results", n = hits.len())))
                    .when(hits.is_empty(), |v| v.child(ui::card().child(ui::muted(i18n::t("settings.search.empty")).text_size(px(12.)))))
                    .children(hits.into_iter().enumerate().map(|(i, m)| {
                        div().id(("native-settings-hit", i)).cursor(CursorStyle::PointingHand).hover(move |s| s.bg(c(p.hover))).rounded(px(ui::CONTROL_RADIUS))
                            .child(ui::card().gap(px(3.))
                                .child(div().flex().items_center().gap(px(8.))
                                    .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::MEDIUM).child(i18n::t(m.label_key)))
                                    .child(div().flex_none().px(px(6.)).py(px(1.)).rounded(px(ui::ITEM_RADIUS)).bg(c(p.sunken)).text_size(px(11.)).text_color(c(p.fg3)).child(i18n::t(m.category.label_key()))))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t(m.desc_key)))
                                .when(!m.json_key.is_empty(), |v| v.child(div().font(font(ui::MONO)).text_size(px(11.)).text_color(c(p.fg4)).child(m.json_key))))
                            .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() { seek(w, m, &this.settings_scroll); }
                                cx.notify();
                            }))
                    }))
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
        // A setting being typed in its own row (a provider's address, the test command): no
        // composer is drawn under the settings, so what is typed is taken here.
        .when(editing && !search_on, |v| v.child(canvas(|_, _, _| (), move |bounds, _, window, cx| {
            entity2.update(cx, |editor, _| editor.native_input_bounds = Some(bounds));
            window.handle_input(&focus2, ElementInputHandler::new(bounds, entity2.clone()), cx);
        }).absolute().size_full()))
    }
}

/// The agents to choose the default from: Codex and Claude always, then the others found ready,
/// each once.
fn default_agent_choices<'a>(ready: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut agents: Vec<String> = vec!["codex".into(), "claude".into()];
    for id in ready {
        if !agents.iter().any(|a| a == id) {
            agents.push(id.to_string());
        }
    }
    agents
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn each_agent_is_offered_once_as_the_default() {
        assert_eq!(default_agent_choices(["codex", "claude", "antigravity"]), ["codex", "claude", "antigravity"]);
        assert_eq!(default_agent_choices(["antigravity", "codex"]), ["codex", "claude", "antigravity"]);
        assert_eq!(default_agent_choices([]), ["codex", "claude"]);
    }

    #[core::prelude::v1::test]
    fn a_search_hit_goes_to_its_setting_and_marks_it_until_another_category() {
        let mut w = crate::workspace::Workspace::new(None).unwrap();
        let hit = crate::settings_meta::search("pado.update.check")[0];
        seek(&mut w, hit, &ScrollHandle::new());
        assert_eq!(w.settings_tab, Category::General.index());
        assert!(sought(i18n::t("settings.update.check.label")) && !sought(i18n::t("settings.net.offline.label")));
        assert!(scroll_mark(i18n::t("settings.update.check.label")).is_some() && scroll_mark(i18n::t("settings.net.offline.label")).is_none());
        SOUGHT.with_borrow_mut(|s| *s = None);
        assert!(!sought(i18n::t("settings.update.check.label")));
    }

    /// Every setting the search can find is drawn where it can be marked and scrolled to: by its
    /// label in a row, or by the section it heads.
    #[core::prelude::v1::test]
    fn every_setting_shown_is_drawn_where_a_search_can_mark_it() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let text: String = ["native_ui/settings.rs", "native_ui/imports.rs", "native_ui/lsp_servers.rs", "snippets.rs"].iter().map(|f| std::fs::read_to_string(dir.join(f)).unwrap().split("#[cfg(test)]").next().unwrap().to_string()).collect();
        // The side list's own button is always in sight.
        for m in crate::settings_meta::SETTINGS.iter().filter(|m| m.id != "settings_json") {
            let shown = format!("i18n::t(\"{}\")", m.label_key);
            for (at, _) in text.match_indices(&shown) {
                let before = &text[..at];
                assert!(["setting_label(", "row(", "setting_section(", "=> ("].iter().any(|p| before.ends_with(p)) || before.trim_end().ends_with(','), "{} is drawn where a search cannot mark it", m.id);
            }
        }
    }
}
