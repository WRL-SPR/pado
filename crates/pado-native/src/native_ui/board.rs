//! The board view: the folder's work items, planning and sharing out.
use crate::i18n;
use super::*;

/// A board item's state in the user's words rather than the file's, and the colour that goes with it.
pub(super) fn status_word(status: &str) -> (&'static str, u32) {
    let p = pal();
    match status {
        "todo" => (i18n::t("board.status.todo"), p.fg3),
        "doing" => (i18n::t("board.status.doing"), p.fg),
        "review" => (i18n::t("board.status.review"), p.warn),
        "done" => (i18n::t("board.status.done"), p.ok),
        "blocked" => (i18n::t("board.status.blocked"), p.err),
        _ => (i18n::t("board.status.unknown"), p.fg3),
    }
}

impl Editor {
    /// The board view: the folder's work items, planning and sharing out.
    pub(super) fn board_view(&self, v: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(w) = self.workspace.as_ref() else { return v };
        let view = w.view;
        let p = pal();
        let board = w.board.items.clone();
        let ranging = w.ranging.clone().filter(|_| w.view == View::Board);
        let tally = w.tally().filter(|_| view == View::Board);
        let together = w.together.clone().filter(|_| view == View::Board);
        let (finished, checking, has_command) = (w.finished_together(), w.checking_together, w.tests.command.is_some());
        let stale_of: std::collections::HashMap<String, Vec<String>> = together.as_ref().map(|t| t.stale.iter().cloned().collect()).unwrap_or_default();
        // What to look at first about each item that waits or is stuck.
        let reports: std::collections::HashMap<String, (Vec<(String, Option<pado_board::review::Anchor>)>, Vec<String>)> = w.board.items.iter().filter(|i| i.status == "review" || i.status == "blocked").map(|i| (i.id.clone(), w.report(&i.id))).collect();
        let board_filter = w.board_filter;
        let profiles = w.profiles.iter().map(|p|(p.id.clone(),p.name.clone())).collect::<std::collections::HashMap<_,_>>();
        let done_count = w.board.items.iter().filter(|i| i.status == "done").count();
        let board_full = w.board.items.len() >= 200;
        let goal_mode = w.goal_mode;
        let planning = w.planning.is_some();
        let plan_problems = w.plan_problems.clone();
        // Sharing the waiting work out is offered once there is something to share and someone
        // to share it among; what was worked out is shown before anything starts.
        // An item an agent stopped on with an error counts too: it can go to another agent, and
        // one such item is reason enough to offer it.
        let stopped_on = w.board.items.iter().filter(|i| i.status == "blocked" && i.stopped == "work").count();
        let can_share = (stopped_on >= 1 || w.board.items.iter().filter(|i| i.status == "todo").count() >= 2) && w.installed.iter().filter(|(_, ready)| *ready).count() >= 2;
        let share_pending = w.share_pending;
        let share_view = w.share.as_ref().map(|share| (share.given.iter().map(|(_, title, agent, _)| format!("{title} → {}", crate::acp::label(agent))).collect::<Vec<_>>(), share.held.iter().map(|(title, why)| format!("{title} · {why}")).collect::<Vec<_>>()));
        let agent = w.agent.clone();
        let todo_count = board.iter().filter(|i| i.status == "todo").count();
        let doing_count = board.iter().filter(|i| i.status == "doing").count();
        let review_count = board.iter().filter(|i| i.status == "review").count();
        let total_count = board.len();
        let filtered_board: Vec<_> = board
            .iter()
            .filter(|item| match board_filter {
                1 => item.status == "todo",
                2 => item.status == "doing",
                3 => item.status == "review",
                4 => item.status == "done",
                _ => true,
            })
            .cloned()
            .collect();
        let filter_empty = filtered_board.is_empty() && !board.is_empty();
        let supervisor = self.supervisor_card(cx);
        v.when(board.is_empty(), |v| v.child(ui::muted(i18n::t("board.intro"))))
            .when(board_full, |v| v.child(div().text_size(px(12.)).text_color(c(p.warn)).child(if done_count > 0 { i18n::t("board.full_with_done") } else { i18n::t("board.full") })))
            .when(done_count > 0, |v| v.child(div().flex().child(ui::secondary("native-clear-done", i18n::tr!("board.clear_done.btn", done_count = done_count)).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.clear_done_dialog(window, cx))))))
            .child(div().flex().flex_wrap().items_center().gap(px(6.))
                .child(ui::segmented()
                    .child(ui::segment("native-board-item", i18n::t("ui.placeholder.board"), !goal_mode).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.goal_mode = false; } cx.notify(); })))
                    .child(ui::segment("native-board-goal", i18n::t("board.goal.btn"), goal_mode).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        if let Some(w) = this.workspace.as_mut() { w.goal_mode = true; w.ranging = None; w.returning = None; w.input = Some(ai::Prompt::default()); w.typing = true; w.adding_agent = false; }
                        window.focus(&this.native_input_focus); cx.notify();
                    }))))
                .child(ui::ghost("native-plan-refresh", i18n::t("board.plan_check.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { if let Err(e) = w.check_plan(None) { w.error = e; } } cx.notify(); })))
                .when(can_share, |v| v.child(ui::secondary("native-share-out", if share_pending { i18n::t("board.share.pending.btn") } else { i18n::t("board.share.btn") }).tooltip(ui::tip(i18n::t("board.share.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { match w.share_out() { Ok(()) => w.error.clear(), Err(e) => w.error = e } } cx.notify(); })))))
            .when(!board.is_empty(), |v| {
                v.child(
                    div().flex().items_center().justify_between().flex_wrap().gap(px(6.)).child(
                        ui::segmented()
                            .child(ui::segment("native-filter-all", i18n::tr!("board.filter.all.btn", total_count = total_count), board_filter == 0).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.board_filter = 0; } cx.notify(); })))
                            .child(ui::segment("native-filter-todo", i18n::tr!("board.filter.todo.btn", todo_count = todo_count), board_filter == 1).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.board_filter = 1; } cx.notify(); })))
                            .child(ui::segment("native-filter-doing", i18n::tr!("board.filter.doing.btn", doing_count = doing_count), board_filter == 2).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.board_filter = 2; } cx.notify(); })))
                            .child(ui::segment("native-filter-review", i18n::tr!("board.filter.review.btn", review_count = review_count), board_filter == 3).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.board_filter = 3; } cx.notify(); })))
                            .child(ui::segment("native-filter-done", i18n::tr!("board.filter.done.btn", done_count = done_count), board_filter == 4).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.board_filter = 4; } cx.notify(); })))
                    ),
                )
            })
            .when_some(share_view, |v, (given, held)| v.child(ui::card().gap(px(6.))
                .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(if given.is_empty() { i18n::t("board.share.none").to_string() } else { i18n::tr!("board.share.plan", n = given.len()) }))
                .children(given.iter().map(|line| div().text_size(px(12.5)).line_height(px(19.)).child(line.clone())))
                .when(!held.is_empty(), |v| v.child(div().pt(px(2.)).text_size(px(12.)).text_color(c(p.fg3)).child(i18n::tr!("board.share.waiting", n = held.len()))))
                .children(held.iter().take(8).map(|line| div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.fg3)).child(line.clone())))
                .when(held.len() > 8, |v| v.child(div().text_size(px(12.)).text_color(c(p.fg4)).child(i18n::tr!("board.share.more", v = held.len() - 8))))
                .child(div().flex().gap(px(6.)).pt(px(2.))
                    .when(!given.is_empty(), |v| v.child(ui::primary("native-share-start", i18n::t("board.share.start.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.error.clear(); if let Err(e) = w.share_start() { w.error = e; } } cx.notify(); }))))
                    .child(ui::ghost("native-share-drop", i18n::t("board.share.drop.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.share = None; } cx.notify(); }))))))
            .when_some(supervisor, |v, card| v.child(card))
            .when(goal_mode, |v| v.child(ui::muted(i18n::tr!("board.goal.note", agent = agent))))
            .when(planning, |v| v.child(ui::muted(i18n::t("board.goal.planning"))))
            // An item with no range is one line for all of them, and the rest stop at five cards:
            // a full board would otherwise bury its items under two hundred warnings.
            .when(plan_problems.iter().filter(|problem| problem["kind"] == "norange").count() > 0, |v| {
                let unranged = plan_problems.iter().filter(|problem| problem["kind"] == "norange").count();
                v.child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.warn)).child(i18n::tr!("board.unranged", unranged = unranged)))
            })
            .when(plan_problems.iter().filter(|problem| problem["kind"] != "norange").count() > 5, |v| {
                let more = plan_problems.iter().filter(|problem| problem["kind"] != "norange").count() - 5;
                v.child(ui::muted(i18n::tr!("board.plan.more", more = more)).text_size(px(12.)))
            })
            .children(plan_problems.into_iter().enumerate().filter(|(_, problem)| problem["kind"] != "norange").take(5).map(|(n, problem)| {
                div().flex().flex_col().gap(px(6.)).px(px(12.)).py(px(10.)).rounded(px(ui::RADIUS)).border_1().border_color(c(p.warn_line)).bg(c(p.sunken))
                    .child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.warn)).child(problem["text"].as_str().unwrap_or("").to_string()))
                    .when(!problem["contract"].is_null(), |v| v.child(ui::secondary(("native-contract", n), i18n::t("board.contract.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { if let Err(e) = w.add_contract(n) { w.error = e; } } cx.notify(); }))))
            }))
            .when(board.is_empty(), |v| v.child(ui::muted(i18n::t("board.empty")).py(px(8.))))
            // The finished work together: each item was checked alone, with the folder as it was then.
            .when(finished >= 2, |v| {
                v.child(
                    div().flex().flex_col().gap(px(6.)).px(px(12.)).py(px(10.)).rounded(px(ui::RADIUS)).border_1().border_color(c(match &together { Some(t) if t.failed || !t.stale.is_empty() => p.warn_line, _ => p.line })).bg(c(p.sunken))
                        .child(div().flex().items_center().gap(px(8.))
                            .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(i18n::tr!("board.together.title", finished = finished)))
                            .child(if checking { ui::wave(16., 11.).into_any_element() } else { div().into_any_element() })
                            .child(ui::secondary("native-together", if has_command { i18n::t("board.together.test.btn") } else { i18n::t("settings.copies.again.btn") }).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.check_together(has_command);
                                }
                                cx.notify();
                            }))))
                        .child(match &together {
                            None => ui::muted(i18n::t("board.together.intro")).text_size(px(12.)),
                            Some(t) => {
                                let mut lines = vec![];
                                lines.push(if t.stale.is_empty() { i18n::t("board.together.no_stale").to_string() } else { i18n::tr!("board.together.stale", n = t.stale.len()) });
                                if !t.tests.is_empty() {
                                    lines.push(i18n::tr!("board.together.as_is", tests = t.tests));
                                    if t.mixed > 0 {
                                        lines.push(i18n::tr!("board.together.mixed", mixed = t.mixed));
                                    }
                                } else if !has_command {
                                    lines.push(i18n::t("board.together.no_tests").to_string());
                                }
                                div().text_size(px(12.)).line_height(px(18.)).text_color(c(if t.failed { p.warn } else { p.fg2 })).child(lines.join(" "))
                            }
                        })
                        .when_some(together.as_ref().filter(|t| !t.output.is_empty()), |v, t| v.child(div().font(font(ui::MONO)).text_size(px(11.)).line_height(px(16.)).text_color(c(p.fg3)).child(t.output.clone()))),
                )
            })
            // Whether looking takes less time, and whether the report points at real trouble.
            .when_some(tally, |v, t| {
                let span = |seconds: u64| if seconds < 90 { i18n::tr!("board.span.seconds", seconds = seconds) } else if seconds < 5400 { i18n::tr!("board.span.minutes", v = (seconds + 30) / 60) } else { i18n::tr!("board.span.hours", v = (seconds + 1800) / 3600) };
                let mut lines = vec![i18n::tr!("board.stats.reviews", reviews = t.reviews)];
                if t.reviews > 0 {
                    lines.push(i18n::tr!("board.stats.wait", span = span(t.wait_median), span2 = span(t.wait_longest)));
                    lines.push(i18n::tr!("board.stats.sent_back", sent_back = t.sent_back, bounces = t.bounces));
                }
                if t.flagged > 0 {
                    lines.push(i18n::tr!("board.stats.flagged", flagged = t.flagged, flagged_sent_back = t.flagged_sent_back));
                }
                if t.clean > 0 {
                    lines.push(i18n::tr!("board.stats.clean", clean = t.clean, clean_sent_back = t.clean_sent_back));
                }
                if t.holds > 0 {
                    lines.push(i18n::tr!("board.stats.holds", holds = t.holds));
                }
                v.child(div().px(px(10.)).py(px(7.)).rounded(px(8.)).bg(c(p.raised)).text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(lines.join(" · ")))
            })
            .when(filter_empty, |v| v.child(ui::muted(i18n::t("board.filter.empty")).py(px(8.))))
            .children(filtered_board.into_iter().enumerate().map(|(i, item)| {
                let id = item.id.clone();
                let id2 = id.clone();
                let id3 = id.clone();
                let id4 = id.clone();
                let after = item.after.iter().filter_map(|id| self.workspace.as_ref()?.board.items.iter().find(|i| &i.id == id).map(|i| i.title.clone())).collect::<Vec<_>>().join(", ");
                let range = if item.files.is_empty() { None } else { Some(item.files.join(", ")) };
                let range_text = range.clone().unwrap_or_default();
                let being_ranged = ranging.as_deref() == Some(item.id.as_str());
                let id5 = id.clone();
                let id6 = id.clone();
                let look_id = id.clone();
                let profile_id = id.clone();
                let profile_name = if item.profile.is_empty() { i18n::t("tasks.none").to_string() } else { profiles.get(&item.profile).cloned().unwrap_or_else(|| i18n::t("tasks.profile.missing").into()) };
                let decide_id = id.clone();
                let decision = item.decision;
                let needs_tests = item.tests;
                let (look, rest) = reports.get(&item.id).cloned().unwrap_or_default();
                // pado-board writes the report in Korean; the screen's language comes in here.
                let mut look: Vec<_> = look.into_iter().map(|(line, anchor)| (i18n::core(&line).into_owned(), anchor)).collect();
                let rest: Vec<String> = rest.iter().map(|line| i18n::core(line).into_owned()).collect();
                // What later work did to this item's check comes first: it is the newest news.
                if let Some(said) = stale_of.get(&item.id) {
                    look.splice(0..0, said.iter().map(|line| (line.clone(), None)));
                }
                let has_work = !item.session.is_empty() && item.status != "todo";
                let waiting = item.status == "review";
                let todo = item.status == "todo";
                // Who the folder's record would give this to, when it says enough.
                let advised = self.workspace.as_ref().and_then(|w| w.advice_for(&item.id));
                let (word, color) = status_word(&item.status);
                let doing = item.status == "doing";
                ui::card()
                    .when(waiting, |v| v.border_color(c(p.warn_line)))
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(8.))
                            .child(div().flex_1().min_w(px(0.)).child(item.title))
                            .when(doing, |v| v.child(ui::wave(18., 11.).mt(px(4.))))
                            .child(ui::pill(word, color)),
                    )
                    .when(!after.is_empty(), |v| v.child(ui::muted(i18n::tr!("board.after", after = after))))
                    .when(being_ranged, |v| v.border_color(c(p.fg4)))
                    // What it may touch: said before it goes out, and held to afterwards.
                    .when_some(range, |v, range| v.child(div().flex().items_start().gap(px(6.)).font(font(ui::MONO)).text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(ui::icon("folder", 13., p.fg4).mt(px(2.))).child(div().flex_1().min_w(px(0.)).child(range))))
                    .when(!item.result.is_empty(), |v| v.child(div().text_size(px(12.5)).text_color(c(p.fg2)).child(item.result)))
                    .when(!item.reason.is_empty(), |v| v.child(div().text_size(px(12.)).text_color(c(if waiting { p.warn } else { p.fg3 })).child(i18n::core(&item.reason).into_owned())))
                    // The report: where to look first, then what was checked.
                    .when(!look.is_empty(), |v| v.child(div().flex().flex_col().gap(px(3.)).pt(px(2.))
                        .child(div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(c(p.fg3)).child(i18n::t("board.look_first")))
                        // A line that names a file and line goes there, in the work's multibuffer.
                        .children(look.into_iter().enumerate().map(|(n, (line, anchor))| div().id(("native-look", i * 100 + n)).flex().items_start().gap(px(7.)).text_size(px(12.)).line_height(px(18.)).child(ui::dot(p.warn).mt(px(6.))).child(div().flex_1().min_w(px(0.)).child(line))
                            .when_some(anchor, |v, (path, line)| {
                                let id = look_id.clone();
                                v.cursor_pointer().child(div().flex_none().font(font(ui::MONO)).text_size(px(11.)).text_color(c(p.fg3)).child(format!("{path}:{line} →"))).tooltip(ui::tip(i18n::t("board.look_first.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.jump_to_report(&id, &path, line, cx)))
                            })))))
                    .when(!rest.is_empty(), |v| v.child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg4)).child(rest.join(" · "))))
                    // A finished item's own commit, when the board makes one.
                    .when(item.status == "done" && !item.commit.is_empty(), |v| v.child(div().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg4)).child(i18n::tr!("board.commit", commit = item.commit))))
                    .when_some(advised, |v, (who, good, seen)| {
                        v.child(div().flex().items_center().pt(px(2.)).child(
                            ui::pill(i18n::tr!("board.advice", who = who, good = good, seen = seen), p.fg2)
                                .id(("native-advice", i))
                                .tooltip(ui::tip(i18n::t("board.advice.tip"))),
                        ))
                    })
                    .when(todo || waiting || has_work, |v| {
                        v.child(
                            div().flex().flex_wrap().items_center().justify_between().gap(px(8.)).pt(px(4.)).border_t_1().border_color(c(p.line))
                                .child(
                                    div().flex().flex_wrap().items_center().gap(px(4.))
                                        .when(has_work, |v| v.child(ui::ghost(("native-see", i), i18n::t("board.see.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                            if let Some(w) = this.workspace.as_mut() {
                                                w.review_item(&id3);
                                            }
                                            cx.notify();
                                        }))))
                                        .when(todo, |v| v.child(ui::ghost(("native-range", i), if range_text.is_empty() { i18n::t("board.range.set.btn") } else { i18n::t("board.range.change.btn") }).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                            if let Some(w) = this.workspace.as_mut() {
                                                w.ranging = Some(id4.clone());
                                                let mut prompt = ai::Prompt::default();
                                                prompt.replace(None, &range_text, None, false);
                                                w.input = Some(prompt);
                                                w.typing = true; w.adding_agent = false;
                                            }
                                            window.focus(&this.native_input_focus);
                                            cx.notify();
                                        }))))
                                        .when(todo, |v| v.child(ui::ghost(("native-tests", i), if needs_tests { i18n::t("board.tests.required.btn") } else { i18n::t("board.tests.none.btn") }).when(needs_tests, |v| v.bg(c(p.raised)).text_color(c(p.fg))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                            if let Some(w) = this.workspace.as_mut() {
                                                if let Err(e) = w.toggle_tests(&id5) {
                                                    w.error = e;
                                                }
                                            }
                                            cx.notify();
                                        }))))
                                        .when(todo, |v| v.child(ui::ghost(("native-item-profile", i), i18n::tr!("board.profile.btn", profile_name = profile_name)).tooltip(ui::tip(i18n::t("board.profile.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { if let Err(e) = w.cycle_profile(Some(&profile_id)) { w.error = e; } } cx.notify(); }))))
                                )
                                .child(
                                    div().flex().flex_wrap().items_center().gap(px(6.))
                                        .when(todo && decision, |v| v.child(ui::primary(("native-decide", i), i18n::t("board.decide.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { if let Err(e) = w.decide(&decide_id) { w.error = e; } } cx.notify(); }))))
                                        .when(todo && !decision, |v| v.child(ui::primary(("native-assign", i), i18n::t("board.assign.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                            if let Some(w) = this.workspace.as_mut() {
                                                if let Err(e) = w.assign(&id) {
                                                    w.error = e;
                                                }
                                            }
                                            cx.notify();
                                        }))))
                                        .when(waiting && has_work, |v| v.child(ui::secondary(("native-return", i), i18n::t("board.return.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                            if let Some(w) = this.workspace.as_mut() {
                                                w.ranging = None;
                                                w.returning = Some(id6.clone());
                                                w.input = Some(ai::Prompt::chat());
                                                w.typing = true; w.adding_agent = false;
                                            }
                                            window.focus(&this.native_input_focus);
                                            cx.notify();
                                        }))))
                                        .when(waiting, |v| v.child(ui::primary(("native-approve", i), i18n::t("board.approve.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                            if let Some(w) = this.workspace.as_mut() {
                                                if let Err(e) = w.approve(&id2) {
                                                    w.error = e;
                                                }
                                            }
                                            cx.notify();
                                        })))),
                                ),
                        )
                    })
            }))
    }
}

/// A line of the supervisor's log in the user's words: what it did, to which item, by whom.
fn log_line(entry: &pado_core::supervise::Entry, title: &str) -> String {
    let what = match entry.kind.as_str() {
        "start" => i18n::t("board.supervisor.log.start"),
        "start-failed" => i18n::t("board.supervisor.log.start_failed"),
        "propose" => i18n::t("board.supervisor.log.propose"),
        "timeout" => i18n::t("board.supervisor.log.timeout"),
        "halt-stop" => i18n::t("board.supervisor.log.halt_stop"),
        "wait" => i18n::t("board.supervisor.log.wait"),
        "stuck" => i18n::t("board.supervisor.log.stuck"),
        "judge" => i18n::t("board.supervisor.log.judge"),
        "pause" => i18n::t("board.supervisor.log.pause"),
        "resume" => i18n::t("board.supervisor.log.resume"),
        "halt" => i18n::t("board.supervisor.log.halt"),
        "approve" => i18n::t("board.supervisor.log.approve"),
        "policy" => i18n::t("board.supervisor.log.policy"),
        _ => i18n::t("board.status.unknown"),
    };
    let mut line = what.to_string();
    if !title.is_empty() {
        line = format!("{line} · {title}");
    }
    if !entry.agent.is_empty() {
        line = format!("{line} → {}", crate::acp::label(&entry.agent));
    }
    line
}

impl Editor {
    /// The board's supervisor: whether it acts, what runs, what waits for a person, what it
    /// would start once approved, and its last decisions, with a person's switches over it.
    pub(super) fn supervisor_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        use pado_core::supervise::Control;
        let w = self.workspace.as_ref()?;
        let report = w.supervisor_report()?.clone();
        if w.board.items.is_empty() {
            return None;
        }
        let p = pal();
        let title = |id: &str| w.board.items.iter().find(|i| i.id == id).map(|i| i.title.chars().take(60).collect::<String>()).unwrap_or_default();
        let state = match report.control {
            Control::Running => i18n::t("board.supervisor.running"),
            Control::Paused => i18n::t("board.supervisor.paused"),
            Control::Halted => i18n::t("board.supervisor.halted"),
        };
        let counts = i18n::tr!("board.supervisor.counts", running = report.running.len(), waiting = report.waiting.len(), proposed = report.proposed.len());
        let elsewhere = !report.owner.is_empty() && !report.owner.starts_with("window:");
        let proposed: Vec<(String, String)> = report.proposed.iter().take(3).map(|(id, agent)| (id.clone(), format!("{} → {}", title(id), crate::acp::label(agent)))).collect();
        let lines: Vec<String> = w.supervise_lines.iter().rev().take(4).map(|e| log_line(e, &title(&e.item))).collect();
        let control = report.control;
        Some(ui::card().gap(px(6.))
            .child(div().flex().items_center().gap(px(8.))
                .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(format!("{} · {state}", i18n::t("board.supervisor.title"))))
                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(counts)))
            .when(elsewhere, |v| v.child(ui::muted(i18n::t("board.supervisor.elsewhere")).text_size(px(12.))))
            .when(report.stuck, |v| v.child(div().text_size(px(12.)).text_color(c(p.warn)).child(i18n::t("board.supervisor.stuck"))))
            .children(proposed.into_iter().enumerate().map(|(n, (id, line))| div().flex().items_center().gap(px(6.))
                .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).overflow_hidden().text_ellipsis().child(line))
                .when(control == Control::Running, |v| v.child(ui::secondary(("native-supervisor-approve", n), i18n::t("board.supervisor.approve.btn")).tooltip(ui::tip(i18n::t("board.supervisor.approve.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                    if let Some(w) = this.workspace.as_mut() && let Err(e) = w.supervisor_approve(&id) { w.error = e; }
                    cx.notify();
                }))))))
            .children(lines.into_iter().map(|line| div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.fg3)).child(line)))
            .child(div().flex().gap(px(6.)).pt(px(2.))
                .child(ui::secondary("native-supervisor-pause", if control == Control::Running { i18n::t("board.supervisor.pause.btn") } else { i18n::t("board.supervisor.resume.btn") }).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                    if let Some(w) = this.workspace.as_mut() && let Err(e) = w.supervisor_control(if control == Control::Running { "pause" } else { "resume" }) { w.error = e; }
                    cx.notify();
                })))
                .when(control != Control::Halted, |v| v.child(ui::ghost("native-supervisor-halt", i18n::t("board.supervisor.halt.btn")).tooltip(ui::tip(i18n::t("board.supervisor.halt.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    if let Some(w) = this.workspace.as_mut() && let Err(e) = w.supervisor_control("halt") { w.error = e; }
                    cx.notify();
                }))))))
    }
}
