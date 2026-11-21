//! GPUI workbench views over pado-core's backend. How they look is `ui.rs`: Pado's ink and
//! ivory.
use crate::i18n;
use crate::{Editor, ai, theme, ui::{self, c, pal}, workspace::{McpSearch, McpUpdates, SkillStage, View}};
use gpui::{div, prelude::*, px, *};

pub(crate) mod agent_log;
mod agents;
mod board;
mod compare;
mod completion;
mod browser_login;
mod dialogs;
mod lsp_servers;
mod imports;
mod multibuffer;
mod onboarding;
mod rail;
mod review;
mod settings;
mod tasks;
pub(crate) use settings::{SEARCH_FIELD, setting_label};

/// A number of bytes as a person reads it.
pub fn size_text(bytes: u64) -> String {
    let mb = bytes as f64 / (1024. * 1024.);
    if mb >= 1024. { format!("{:.1}GB", mb / 1024.) } else if mb >= 1. { format!("{mb:.0}MB") } else { format!("{}KB", bytes.div_ceil(1024)) }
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
        .when(total > 400, |v| v.child(div().text_color(c(p.fg3)).child(i18n::tr!("ui.diff.truncated", total = total))))
}
fn view_title(view: View) -> &'static str {
    match view {
        View::Tasks => i18n::t("ui.view.tasks"),
        View::Board => i18n::t("ui.view.board"),
        View::Chart => i18n::t("ui.view.chart"),
        View::Review => i18n::t("ui.view.review"),
        View::Agents => i18n::t("ui.view.agents"),
        View::Memory => i18n::t("ui.view.memory"),
        View::Settings => i18n::t("ui.view.settings"),
    }
}
impl Editor {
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
    pub fn workspace_submit(&mut self, cx: &mut Context<Self>) -> bool {
        let revision = self.buffer.revision();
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
        // A multibuffer line of a file not in a tab, written to disk.
        let mut written: Option<std::path::PathBuf> = None;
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
            View::Review if w.editing_row() => multibuffer::edit_row(w, multibuffer::Open { path: self.path.as_deref(), buffer: &mut self.buffer, syntax: &mut self.syntax, unsent: &mut self.unsent, parked: &mut self.parked }, &input.text).map(|path| written = path),
            _ => w.send(input.text.clone()),
        };
        if let Err(error) = result {
            w.error = error;
            w.input = Some(input);
        } else {
            w.typing = false;
            // Sent: the agent sheet goes, or it hides what the agent asks next (a permission card).
            w.picking = false;
            // What went wrong before has been put right.
            w.error.clear();
        }
        // A multibuffer line changed in the tab on screen, or in a file written at once.
        self.edited_from_multi(revision);
        if let Some(path) = written {
            self.note_saved(&path);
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
        let selected = w.selected.clone();
        // The selected task's browser window, when it has one open: what the header brings forward.
        let task_browser = selected.clone().filter(|id| pado_core::taskbrowser::open(&w.browsers).contains(id));
        let pending = w.pending.clone();
        let gate_asks = w.gate_asks();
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
                    t["title"].as_str().unwrap_or(i18n::t("ui.view.tasks")).to_string(),
                    w.busy.contains_key(t["id"].as_str().unwrap_or("")),
                )
            })
            .collect::<Vec<_>>();
        let ranging = w.ranging.clone().filter(|_| w.view == View::Board);
        let returning = w.returning.clone().filter(|_| w.view == View::Board && ranging.is_none());
        // Which item the box is about, and what it is being asked.
        let ranging_title = ranging.as_ref().or(returning.as_ref()).and_then(|id| w.board.items.iter().find(|i| i.id == *id)).map(|i| format!("'{}'{}", i.title.chars().take(24).collect::<String>(), if ranging.is_some() { i18n::t("ui.box.ranging_suffix") } else { i18n::t("ui.box.returning_suffix") }));
        let error = w.error.clone();
        // The agents view is long: what went wrong is also said by the box that was just used.
        let error_near = if w.view == View::Agents { w.error.clone() } else { String::new() };
        // In the agents view a line may carry a secret (a server's or a profile's `secret NAME=…`,
        // a flow's secret input): its value is drawn as dots.
        let input = w.input.as_ref().map(|p| if w.view == View::Agents { crate::workspace::veiled(&p.text, if w.flow_input.is_some() { &w.flow_secrets } else { &[] }) } else { p.text.clone() });
        let naming_skill = w.naming_skill;
        let naming_role = w.naming_role;
        let (naming_flow, flow_input) = (w.naming_flow, w.flow_input.clone());
        let (recording_flow, flow_unwatched, adding_agent, draft_parts) = (w.recording_flow, w.flow_unwatched, w.adding_agent, w.draft_parts.clone());
        let ai_field = w.ai_field;
        let fetching_skill = w.fetching_skill;
        let packing = w.packing;
        let searching_skill = w.searching_skill;
        let adding_market = w.adding_market;
        let searching_mcp = w.searching_mcp;
        let naming_profile = w.naming_profile;
        let chart = w.chart.clone();
        let writable = w.writable;
        let goal_mode = w.goal_mode;
        let loading = w.loading;
        let editing = w.typing;
        let entity = cx.entity();
        let focus = self.native_input_focus.clone();
        let p = pal();
        let busy = tasks.iter().any(|t| t.2);
        let working = w.selected_busy();
        let overview = w.overview && view == View::Tasks;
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
        let body = div().id("native-workbench-scroll").flex_1().min_h(px(0.)).overflow_y_scroll().when(view == View::Tasks, |v| v.track_scroll(&chat_scroll)).when(view == View::Settings, |v| v.track_scroll(&self.settings_scroll)).px(px(12.)).pb(px(10.)).flex().flex_col().gap(px(10.)).line_height(px(20.))
            .when(loading, |v| v.child(ui::muted(i18n::t("ui.loading"))))
            .when(!error.is_empty(), |v| v.child(div().px(px(10.)).py(px(8.)).rounded(px(8.)).bg(c(p.err_bg)).border_1().border_color(c(p.err_line)).text_size(px(12.5)).text_color(c(p.err)).child(error)))
            .when(view == View::Memory, |v| {
                v.child(ui::muted(i18n::t("ui.memory.intro")).text_size(px(12.)))
                    .child(div().flex().items_center().gap(px(10.))
                        .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child(i18n::t("ui.memory.tool.label")))
                        .child(ui::segmented()
                            .child(ui::segment("native-memory-off", i18n::t("common.off.btn"), !memory_tool).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.memory_tool = false; } cx.notify(); })))
                            .child(ui::segment("native-memory-on", i18n::t("common.on.btn"), memory_tool).tooltip(ui::tip(i18n::t("ui.memory.tool.on.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.memory_tool = true; } cx.notify(); })))))
                    .child(div().flex().items_center().gap(px(6.))
                        .child(ui::primary("native-note-add", i18n::t("ui.memory.new.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.input = Some(ai::Prompt::default());
                                w.typing = true; w.adding_agent = false;
                                w.naming_note = true;
                                w.error.clear();
                            }
                            window.focus(&this.native_input_focus);
                            cx.notify();
                        })))
                        .child(ui::ghost("native-note-reload", i18n::t("ui.memory.reload.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.reload_notes();
                            }
                            cx.notify();
                        })))
                        .child(div().flex_1())
                        .child(div().flex_none().text_size(px(11.5)).text_color(c(p.fg3)).child(if note_query.is_empty() { i18n::tr!("ui.memory.count", note_total = note_total) } else { i18n::tr!("ui.memory.count_query", v = note_query.chars().take(20).collect::<String>(), n = notes.len(), note_total = note_total) })))
                    .when(notes.is_empty(), |v| v.child(ui::muted(if note_total == 0 { i18n::t("ui.memory.empty") } else { i18n::t("ui.memory.no_match") })))
                    .children(notes.into_iter().enumerate().map(|(i, n)| {
                        let (open, gone) = (n.id.clone(), n.id.clone());
                        // A project note belongs to one project: the memory tool shows it to agents working
                        // in that project only, so one of another project is marked as such.
                        let elsewhere = n.kind == "project" && !note_project.is_empty() && n.key != note_project;
                        let kind = match n.kind.as_str() { "project" if elsewhere => i18n::t("ui.memory.kind.other_project"), "project" => i18n::t("ui.memory.kind.project"), "site" => i18n::t("ui.memory.kind.site"), "task" => i18n::t("ui.memory.kind.task"), _ => i18n::t("ui.memory.kind.note") };
                        let about = [n.key.chars().take(60).collect::<String>(), if n.source == "user" { i18n::t("ui.memory.by_user").to_string() } else { n.source.chars().take(20).collect() }, pado_core::gate::date(n.updated)].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
                        let start: String = n.text.lines().filter(|l| !l.trim().is_empty()).take(2).collect::<Vec<_>>().join(" ").chars().take(160).collect();
                        ui::card()
                            .gap(px(5.))
                            .child(div().flex().items_center().gap(px(7.))
                                .child(ui::pill(kind, p.fg2))
                                .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(n.title.clone()))
                                .child(ui::ghost(("native-note-open", i), i18n::t("common.open.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                    if let Some(path) = this.workspace.as_ref().and_then(|w| w.note_path(&open)) {
                                        this.load(path, cx);
                                        window.focus(&this.focus);
                                    }
                                    cx.notify();
                                })))
                                .child(ui::icon_button(("native-note-remove", i), "x", 14., false).tooltip(ui::tip(i18n::t("ui.memory.remove.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.delete_note_dialog(&gone, window, cx)))))
                            .child(div().text_size(px(11.5)).line_height(px(17.)).max_h(px(17.)).overflow_hidden().text_color(c(p.fg3)).child(about))
                            .when(!start.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).max_h(px(36.)).overflow_hidden().text_color(c(p.fg2)).child(start)))
                    }))
            })
            .when(view == View::Agents, |v| self.agents_view(v, cx))
            .when(view == View::Tasks, |v| self.tasks_view(v, &active, tasks, talk, cx))
            .when(view == View::Board, |v| self.board_view(v, cx))
            .when(view == View::Review, |v| self.review_view(v, cx))
            .when(view == View::Review, |v| self.multibuffer_view(v, cx))
            .when(view == View::Chart, |v| v.child(self.native_chart(chart, cx)))
            .when(view == View::Settings, |v| self.settings_view(v, &input, cx))
            // The verification gate: a browser action an agent is held at until the user answers.
            .children(gate_asks.into_iter().enumerate().map(|(i, (report, title))| {
                use pado_core::gate::Level;
                let danger = report.findings.iter().any(|f| f.level == Level::Danger);
                let (allow, always, deny) = (report.id.clone(), report.id.clone(), report.id.clone());
                div().flex().flex_col().gap(px(8.)).p(px(12.)).rounded(px(ui::RADIUS)).bg(c(if danger { p.err_bg } else { p.warn_bg })).border_1().border_color(c(if danger { p.err_line } else { p.warn_line }))
                    .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(c(if danger { p.err } else { p.warn })).child(if report.subject.starts_with("흐름:") { i18n::t("ui.gate.flow_title") } else if report.kind == "desktop" { i18n::t("ui.gate.desktop_title") } else { i18n::t("ui.gate.browser_title") }))
                    .child(div().text_size(px(12.)).text_color(c(p.fg2)).child(i18n::tr!("ui.gate.task", title = title)))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(i18n::core(&report.subject).chars().take(200).collect::<String>()))
                    .when(!report.place.is_empty(), |v| v.child(div().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg2)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(report.place.chars().take(300).collect::<String>())))
                    .children(report.findings.iter().take(8).map(|f| {
                        div().flex().items_start().gap(px(6.)).text_size(px(12.)).line_height(px(18.))
                            .child(ui::dot(match f.level { Level::Danger => p.err, Level::Warn => p.warn, _ => p.fg4 }).mt(px(6.)))
                            .child(div().flex_1().min_w(px(0.)).child(i18n::core(&f.text).chars().take(300).collect::<String>()))
                    }))
                    .child(div().flex().flex_wrap().items_center().gap(px(6.))
                        .child((if danger { ui::destructive(("native-gate-allow", i), i18n::t("ui.gate.allow_danger.btn")) } else { ui::primary(("native-gate-allow", i), i18n::t("ui.gate.allow.btn")) }).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = w.gate_answer(&allow, true, false) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        })))
                        // Only where the site is known: there is no "this site" to stop asking about otherwise.
                        .when(!pado_core::gate::host_of(&report.place).is_empty(), |v| v.child(ui::ghost(("native-gate-always", i), i18n::t("ui.gate.always.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = w.gate_answer(&always, true, true) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        }))))
                        .child((if danger { ui::primary(("native-gate-deny", i), i18n::t("ui.gate.deny.btn")) } else { ui::secondary(("native-gate-deny", i), i18n::t("ui.gate.deny.btn")) }).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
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
                        .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(c(p.warn)).child(i18n::tr!("ui.permission.title", v = request["tool"].as_str().unwrap_or(i18n::t("ui.permission.tool")))))
                        // Whose request it is: with several tasks running, not always the one on screen.
                        .when_some(asking, |v, asking| {
                            let go = asking.task.clone();
                            v.child(div().flex().flex_wrap().items_center().gap(px(6.)).text_size(px(12.)).line_height(px(18.))
                                .child(div().text_color(c(p.fg2)).child(i18n::tr!("ui.gate.task", title = asking.title)))
                                .when_some(asking.place.clone(), |v, (place, look)| v.child(ui::pill(place, if look { p.warn } else { p.fg2 })))
                                .when(asking.behind > 0, |v| v.child(div().text_color(c(p.fg3)).child(i18n::tr!("ui.permission.behind", behind = asking.behind))))
                                .when(!asking.selected, |v| v.child(ui::secondary("native-asking-go", i18n::t("ui.permission.go.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        w.selected = Some(go.clone());
                                        w.view = View::Tasks;
                                    }
                                    cx.notify();
                                })))))
                            .when(!asking.selected, |v| v.child(div().text_size(px(12.)).text_color(c(p.warn)).child(i18n::t("ui.permission.other_task"))))
                        })
                        .child(div().font(font(ui::MONO)).text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg2)).child(request["input"].to_string().chars().take(2000).collect::<String>()))
                        .child(
                            div().flex().gap(px(6.))
                                .child(ui::primary("native-allow", i18n::t("ui.permission.allow.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        if let Err(e) = w.permission(true) {
                                            w.error = e;
                                        }
                                    }
                                    cx.notify();
                                })))
                                .child(ui::secondary("native-deny", i18n::t("ui.gate.deny.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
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
                        // And a multibuffer line being changed: what is typed next is not for it.
                        if w.leave_row() {
                            w.input = None;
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
                        .when(view == View::Tasks, |v| v.child(ui::icon_button("native-new-task", "plus", 15., false).tooltip(ui::tip(i18n::t("ui.task.new.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.selected = None;
                                w.overview = false;
                                w.input = Some(ai::Prompt::chat());
                                w.typing = true; w.adding_agent = false;
                            }
                            window.focus(&this.native_input_focus);
                            cx.notify();
                        }))))
                        .when_some(task_browser.filter(|_| view == View::Tasks), |v, id| v.child(ui::icon_button("native-task-browser", "globe", 15., false).tooltip(ui::tip(i18n::t("ui.task.browser.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = pado_core::taskbrowser::show(&w.browsers, &id) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        }))))
                        .when(view == View::Tasks && selected.is_some(), |v| v.child(self.login_key(cx)))
                        .when(view == View::Tasks, |v| v.child(ui::icon_button("chat-options", "settings", 15., chat_options).tooltip(ui::tip(i18n::t("ui.task.options.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { this.chat_options = !this.chat_options; cx.notify(); }))))
                        .child(ui::icon_button("native-close-panel", "x", 15., false).tooltip(ui::tip(i18n::t("ui.panel.close.tip"))).on_mouse_down(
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
                .when(view == View::Tasks, |v| v.children(self.login_panel(cx)))
                .child(body)
                .when(
                    matches!(view, View::Tasks | View::Board | View::Chart | View::Memory) || (view == View::Agents && editing),
                    |panel| {
                        panel.when(!error_near.is_empty(), |panel| panel.child(div().mx(px(10.)).mb(px(6.)).px(px(10.)).py(px(7.)).rounded(px(8.)).bg(c(p.err_bg)).border_1().border_color(c(p.err_line)).text_size(px(12.)).line_height(px(18.)).text_color(c(p.err)).child(error_near.clone())))
                        .when(view == View::Agents && !draft_parts.is_empty(), |panel| {
                            let step_summary = draft_parts.join(" · ");
                            panel.child(div().mx(px(12.)).mb(px(6.)).flex().items_center().gap(px(6.))
                                .child(div().flex_1().min_w(px(0.)).text_size(px(11.5)).text_color(c(p.fg2)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(i18n::tr!("ui.draft.typing", step_summary = step_summary)))
                                .child(ui::ghost("native-draft-reset", i18n::t("ui.draft.reset.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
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
                                        View::Board if ranging.is_some() => i18n::t("ui.placeholder.board_range").to_string(),
                                        View::Board if returning.is_some() => i18n::t("ui.placeholder.board_return").to_string(),
                                        View::Board if goal_mode => i18n::t("ui.placeholder.board_goal").to_string(),
                                        View::Board => i18n::t("ui.placeholder.board").to_string(),
                                        View::Chart => i18n::t("ui.placeholder.chart").to_string(),
                                        View::Memory if naming_note => i18n::t("ui.placeholder.memory_name").to_string(),
                                        View::Memory => i18n::t("ui.placeholder.memory").to_string(),
                                        View::Settings if ai_field == Some("fim") => i18n::t("ui.placeholder.ai_fim").to_string(),
                                        View::Settings if ai_field == Some("edit") => i18n::t("ui.placeholder.ai_edit").to_string(),
                                        View::Settings if ai_field == Some("model") => i18n::t("ui.placeholder.ai_model").to_string(),
                                        View::Settings if ai_field == Some("net_allow") => i18n::t("settings.net.allow.placeholder").to_string(),
                                        View::Settings if ai_field == Some(crate::workspace::imports::VSX_FIELD) => i18n::t("ui.placeholder.vsx").to_string(),
                                        View::Settings => i18n::t("ui.placeholder.test_command").to_string(),
                                        View::Agents if adding_agent && draft_parts.is_empty() => i18n::t("ui.placeholder.agent_name").to_string(),
                                        View::Agents if adding_agent => i18n::t("ui.placeholder.agent_command").to_string(),
                                        View::Agents if flow_input.is_some() => i18n::t("ui.placeholder.flow_input").to_string(),
                                        View::Agents if naming_skill && naming_flow && recording_flow && draft_parts.is_empty() => i18n::t("ui.placeholder.flow_record_name").to_string(),
                                        View::Agents if naming_skill && naming_flow && recording_flow => i18n::t("ui.placeholder.second_desc").to_string(),
                                        View::Agents if naming_skill && naming_flow => i18n::t("ui.placeholder.flow_name").to_string(),
                                        View::Agents if naming_skill && naming_role => i18n::t("ui.placeholder.role_name").to_string(),
                                        View::Agents if naming_skill => i18n::t("ui.placeholder.skill_name").to_string(),
                                        View::Agents if fetching_skill => i18n::t("ui.placeholder.skill_fetch").to_string(),
                                        View::Agents if packing && draft_parts.is_empty() => i18n::t("ui.placeholder.pack_name").to_string(),
                                        View::Agents if packing => i18n::t("ui.placeholder.second_desc").to_string(),
                                        View::Agents if adding_market => i18n::t("ui.placeholder.market").to_string(),
                                        View::Agents if searching_skill && searching_mcp => i18n::t("ui.placeholder.search_all").to_string(),
                                        View::Agents if searching_skill => i18n::t("ui.placeholder.search_skill").to_string(),
                                        View::Agents if searching_mcp => i18n::t("ui.placeholder.search_mcp").to_string(),
                                        View::Agents if naming_profile && draft_parts.is_empty() => i18n::t("ui.placeholder.profile_name").to_string(),
                                        View::Agents if naming_profile && draft_parts.len() == 1 => i18n::t("ui.placeholder.profile_agent").to_string(),
                                        View::Agents if naming_profile => i18n::t("ui.placeholder.profile_options").to_string(),
                                        View::Agents if draft_parts.is_empty() => i18n::t("ui.placeholder.mcp_name").to_string(),
                                        View::Agents if draft_parts.len() == 1 => i18n::t("ui.placeholder.mcp_command").to_string(),
                                        View::Agents => i18n::t("ui.placeholder.mcp_env").to_string(),
                                        View::Tasks if overview => i18n::t("ui.placeholder.overview").to_string(),
                                        _ => i18n::t("ui.placeholder.chat").to_string(),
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
                                                .child(self.effort_trigger(working, cx))
                                                .into_any_element()
                                        } else {
                                            div().flex_1().min_w(px(0.)).text_size(px(11.5)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(match view {
                                                View::Board if ranging.is_some() => i18n::t("ui.hint.board_range"),
                                                View::Board if returning.is_some() => i18n::t("ui.hint.board_return"),
                                                View::Board if goal_mode => i18n::t("ui.hint.board_goal"),
                                                View::Board => i18n::t("ui.hint.board"),
                                                View::Chart => i18n::t("ui.hint.chart"),
                                                View::Memory if naming_note => i18n::t("ui.hint.create_open"),
                                                View::Memory => i18n::t("ui.hint.chart"),
                                                View::Agents if adding_agent && draft_parts.is_empty() => i18n::t("ui.hint.agent_name"),
                                                View::Agents if adding_agent => i18n::t("ui.hint.confirm"),
                                                View::Agents if flow_input.is_some() => if flow_unwatched { i18n::t("ui.hint.flow_unwatched") } else { i18n::t("ui.hint.flow_watched") },
                                                View::Agents if naming_skill && naming_flow && recording_flow && draft_parts.is_empty() => i18n::t("ui.hint.next"),
                                                View::Agents if naming_skill && naming_flow && recording_flow => i18n::t("ui.hint.flow_draft"),
                                                View::Agents if naming_skill => i18n::t("ui.hint.create_open"),
                                                View::Agents if fetching_skill => i18n::t("ui.hint.skill_fetch"),
                                                View::Agents if packing && draft_parts.is_empty() => i18n::t("ui.hint.next"),
                                                View::Agents if packing => i18n::t("ui.hint.pack"),
                                                View::Agents if adding_market => i18n::t("ui.hint.market"),
                                                View::Agents if searching_skill && searching_mcp => i18n::t("ui.hint.search_all"),
                                                View::Agents if searching_skill => i18n::t("ui.hint.search_skill"),
                                                View::Agents if searching_mcp => i18n::t("ui.hint.search_mcp"),
                                                View::Agents if naming_profile && draft_parts.is_empty() => i18n::t("ui.hint.next"),
                                                View::Agents if naming_profile && draft_parts.len() == 1 => i18n::t("ui.hint.profile_agent"),
                                                View::Agents if naming_profile => i18n::t("ui.hint.profile_options"),
                                                View::Agents if draft_parts.len() < 2 => i18n::t("ui.hint.agent_name"),
                                                View::Agents => i18n::t("ui.hint.mcp_env"),
                                                View::Settings if ai_field.is_some() => i18n::t("ui.hint.ai_field"),
                                                View::Settings => i18n::t("ui.hint.confirm"),
                                                View::Tasks if overview => i18n::t("ui.hint.overview"),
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
                                                // While it can't change, the lock or the pencil says it: the room goes to Stop.
                                                .when(!busy, |v| v.child(if writable { i18n::t("ui.access.write.btn") } else { i18n::t("ui.access.read.btn") }))
                                                .tooltip(ui::tip_owned(if busy {
                                                    format!("{} · {}", if writable { i18n::t("ui.access.write.btn") } else { i18n::t("ui.access.read.btn") }, i18n::t("ui.access.locked.tip"))
                                                } else if writable {
                                                    i18n::t("ui.access.to_read.tip").to_string()
                                                } else {
                                                    i18n::t("ui.access.to_write.tip").to_string()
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
                                        .when(view == View::Tasks && !overview && working, |v| v.child(ui::secondary("native-stop-here", i18n::t("ui.stop.btn")).tooltip(ui::tip(i18n::t("ui.stop.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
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
                                                    View::Chart | View::Memory => i18n::t("ui.send.search"),
                                                    View::Board => i18n::t("ui.send.add"),
                                                    View::Settings | View::Agents => i18n::t("ui.send.confirm"),
                                                    _ => i18n::t("ui.send.send"),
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
            i18n::tr!("ui.finder.summary", count = count, v = if s.results.limited { i18n::t("ui.finder.limited") } else { "" }, v2 = if s.regex { i18n::t("ui.finder.regex") } else { i18n::t("ui.finder.literal") }, v3 = if s.word { i18n::t("ui.finder.word") } else { "" }, v4 = if s.ignore_case { i18n::t("ui.finder.case_ignored") } else { i18n::t("ui.finder.case_matched") }, v5 = if folder_search { i18n::t("ui.finder.on_disk") } else { i18n::t("ui.finder.unsaved") }, v6 = if s.results.skipped > 0 { i18n::tr!("ui.finder.skipped", skipped = s.results.skipped) } else { String::new() })
        });
        let full = !content && finder.truncated;
        // The command palette's rows are names with their keys, a page at a time as results are.
        let palette = finder.commands.is_some();
        let rows: Vec<(usize, String, bool, String)> = finder.hits.iter().enumerate().skip(if content || palette { finder.at / crate::finder::SHOWN * crate::finder::SHOWN } else { 0 }).take(crate::finder::SHOWN).map(|(i, hit)| (i, finder.files[*hit].clone(), i == finder.at, finder.commands.as_ref().map(|k| k[*hit].clone()).unwrap_or_default())).collect();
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
                                .child(div().id("finder-query").flex_1().min_w(px(0.)).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(f) = this.finder.as_mut() { f.replacing = false; } cx.notify(); })).text_size(px(14.)).whitespace_nowrap().overflow_hidden().text_color(c(if typed.is_empty() { p.fg4 } else { p.fg })).child(if typed.is_empty() && content && replacing { if folder_search { i18n::t("ui.finder.query_folder").to_string() } else { i18n::t("ui.finder.query_file").to_string() } } else if typed.is_empty() { if content { if folder_search { i18n::t("ui.finder.query_folder_cursor").to_string() } else { i18n::t("ui.finder.query_file_cursor").to_string() } } else if palette { i18n::t("palette.query").to_string() } else { i18n::t("ui.finder.query_name_cursor").to_string() } } else { format!("{typed}▏") }))
                                .when(content, |v| v.child(ui::segment("finder-case", "Aa", !ignore_case).tooltip(ui::tip(i18n::t("ui.finder.case.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { cx.stop_propagation(); this.toggle_case(&crate::ToggleCase, window, cx); }))))
                                .when(content, |v| v.child(ui::segment("finder-word", i18n::t("ui.finder.word.btn"), whole_word).tooltip(ui::tip(i18n::t("ui.finder.word.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { cx.stop_propagation(); this.toggle_word(&crate::ToggleWord, window, cx); }))))
                                .when(content, |v| v.child(ui::segment("finder-regex", ".*", as_regex).tooltip(ui::tip(i18n::t("ui.finder.regex.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { cx.stop_propagation(); this.toggle_regex(&crate::ToggleRegex, window, cx); }))))
                                .when(content && !with_replace, |v| v.child(ui::secondary("finder-replace-open", i18n::t("ui.finder.replace.btn")).tooltip(ui::tip(i18n::t("ui.finder.replace_open.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { cx.stop_propagation(); if let Some(f) = this.finder.as_mut() { f.with_replace = true; f.replacing = true; } cx.notify(); }))))
                                .child(ui::kbd("Esc")),
                        )
                        // What each match becomes. In the open file one undo takes it back; in the
                        // folder it is written to disk, on a second press, and can be taken back here.
                        .when(content && with_replace, |v| v.child(
                            div().h(px(42.)).flex_none().flex().items_center().gap(px(10.)).px(px(14.)).border_b_1().border_color(c(p.line))
                                .child(ui::icon("arrow-up", 16., p.fg3).with_transformation(Transformation::rotate(gpui::percentage(0.25))))
                                .child(div().id("finder-replacement").flex_1().min_w(px(0.)).text_size(px(14.)).whitespace_nowrap().overflow_hidden().text_color(c(if replacement.is_empty() { p.fg4 } else { p.fg }))
                                    .child(if replacement.is_empty() { i18n::tr!("ui.finder.replacement", v = if replacing { "▏" } else { "" }) } else { format!("{replacement}{}", if replacing { "▏" } else { "" }) })
                                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(f) = this.finder.as_mut() { f.replacing = true; } cx.notify(); })))
                                .when(!folder_search, |v| v
                                    .child(ui::secondary("finder-replace-one", i18n::t("ui.finder.replace.btn")).tooltip(ui::tip(i18n::t("ui.finder.replace_one.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { cx.stop_propagation(); this.replace_hits(false, cx); })))
                                    .child(ui::secondary("finder-replace-all", i18n::tr!("ui.finder.replace_all.btn", count = count)).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { cx.stop_propagation(); this.replace_hits(true, cx); }))))
                                .when(folder_search && folder_can_undo, |v| v.child(ui::secondary("finder-folder-undo", i18n::t("ui.finder.undo.btn")).tooltip(ui::tip(i18n::t("ui.finder.undo.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { cx.stop_propagation(); this.undo_folder_replace(cx); }))))
                                .when(folder_search, |v| v.child(if folder_armed { ui::primary("finder-folder-replace", i18n::tr!("ui.finder.folder_armed.btn", folder_files = folder_files)) } else { ui::secondary("finder-folder-replace", i18n::tr!("ui.finder.folder_replace.btn", count = count)) }
                                    .tooltip(ui::tip(i18n::t("ui.finder.folder_replace.tip")))
                                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { cx.stop_propagation(); this.replace_in_folder(cx); })))),
                        ))
                        .child(
                            div().p(px(6.)).flex().flex_col()
                                .when(rows.is_empty(), |v| v.child(div().p(px(8.)).text_color(c(p.fg3)).child(if reading { i18n::t("ui.finder.searching") } else if content { i18n::t("ui.finder.no_content") } else if palette { i18n::t("palette.none") } else { i18n::t("ui.finder.no_files") })))
                                .children(rows.into_iter().map(|(i, path, on, keys)| {
                                    let (folder, name) = match path.rsplit_once('/').filter(|_| !content && !palette) {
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
                                        .when(!palette, |v| v.child(ui::file_icon(&name)))
                                        .child(div().min_w(px(0.)).when(content || palette, |v| v.flex_1().overflow_hidden().text_ellipsis()).when(!content, |v| v.flex_none()).whitespace_nowrap().child(name))
                                        .when(!content && !palette, |v| v.child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(folder)))
                                        .when(palette && !keys.is_empty(), |v| v.child(ui::kbd(keys)))
                                        .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                            if let Some(f) = this.finder.as_mut() {
                                                f.at = i;
                                            }
                                            cx.stop_propagation();
                                            this.finder_pick(window, cx);
                                        }))
                                }))
                                .when_some(detail, |v, detail| v.child(div().px(px(10.)).py(px(6.)).text_size(px(11.)).text_color(c(p.fg3)).child(detail).child(if with_replace { i18n::t("ui.finder.keys_replace") } else { i18n::t("ui.finder.keys") })))
                                .when(palette, |v| v.child(div().px(px(10.)).py(px(6.)).text_size(px(11.)).text_color(c(p.fg3)).child(i18n::t("palette.keys"))))
                                .when(full, |v| v.child(div().px(px(10.)).pt(px(6.)).text_size(px(11.5)).text_color(c(p.fg4)).child(i18n::tr!("ui.finder.truncated", v = crate::finder::LIMIT)))),
                        ),
                ),
        )
    }
    pub fn open_project(&mut self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(i18n::t("ui.open_project").into()),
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
