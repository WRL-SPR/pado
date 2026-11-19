//! The board view: the folder's work items, planning and sharing out.
use super::*;

/// A board item's state in the user's words rather than the file's, and the colour that goes with it.
pub(super) fn status_word(status: &str) -> (&'static str, u32) {
    let p = pal();
    match status {
        "todo" => ("대기", p.fg3),
        "doing" => ("진행 중", p.fg),
        "review" => ("확인 필요", p.warn),
        "done" => ("끝남", p.ok),
        "blocked" => ("막힘", p.err),
        _ => ("알 수 없음", p.fg3),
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
        v.when(board.is_empty(), |v| v.child(ui::muted("끝났는지는 에이전트가 정하지 않아요. 직접 보고 끝내요.")))
            .when(board_full, |v| v.child(div().text_size(px(12.)).text_color(c(p.warn)).child(if done_count > 0 { "작업판이 200개로 꽉 찼어요. 끝난 일을 정리하면 새 일을 적을 수 있어요." } else { "작업판이 200개로 꽉 찼어요. 정리할 끝난 일이 없으니 기존 일을 먼저 마쳐 주세요." })))
            .when(done_count > 0, |v| v.child(div().flex().child(ui::secondary("native-clear-done", format!("끝난 일 {done_count}개 정리")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.clear_done_dialog(window, cx))))))
            .child(div().flex().flex_wrap().items_center().gap(px(6.))
                .child(ui::segmented()
                    .child(ui::segment("native-board-item", "할 일 적기", !goal_mode).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.goal_mode = false; } cx.notify(); })))
                    .child(ui::segment("native-board-goal", "목표 쪼개기", goal_mode).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        if let Some(w) = this.workspace.as_mut() { w.goal_mode = true; w.ranging = None; w.returning = None; w.input = Some(ai::Prompt::default()); w.typing = true; w.adding_agent = false; }
                        window.focus(&this.native_input_focus); cx.notify();
                    }))))
                .child(ui::ghost("native-plan-refresh", "계획 검사").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { if let Err(e) = w.check_plan(None) { w.error = e; } } cx.notify(); })))
                .when(can_share, |v| v.child(ui::secondary("native-share-out", if share_pending { "나누는 중…" } else { "한꺼번에 나누기" }).tooltip(ui::tip("지금 시작할 수 있는 일을 에이전트들에게 나눠요: 에이전트마다 하나씩, 같은 파일을 건드릴 수 있는 일은 함께 가지 않아요 (한 번에 셋까지). 누구에게 무엇이 갈지 먼저 보여 줘요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { match w.share_out() { Ok(()) => w.error.clear(), Err(e) => w.error = e } } cx.notify(); })))))
            .when(!board.is_empty(), |v| {
                v.child(
                    div().flex().items_center().justify_between().flex_wrap().gap(px(6.)).child(
                        ui::segmented()
                            .child(ui::segment("native-filter-all", format!("전체 {total_count}"), board_filter == 0).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.board_filter = 0; } cx.notify(); })))
                            .child(ui::segment("native-filter-todo", format!("대기 {todo_count}"), board_filter == 1).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.board_filter = 1; } cx.notify(); })))
                            .child(ui::segment("native-filter-doing", format!("진행 중 {doing_count}"), board_filter == 2).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.board_filter = 2; } cx.notify(); })))
                            .child(ui::segment("native-filter-review", format!("확인 필요 {review_count}"), board_filter == 3).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.board_filter = 3; } cx.notify(); })))
                            .child(ui::segment("native-filter-done", format!("끝남 {done_count}"), board_filter == 4).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.board_filter = 4; } cx.notify(); })))
                    ),
                )
            })
            .when_some(share_view, |v, (given, held)| v.child(ui::card().gap(px(6.))
                .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(if given.is_empty() { "지금 넘길 수 있는 일이 없어요".to_string() } else { format!("이렇게 {}개를 함께 넘겨요", given.len()) }))
                .children(given.iter().map(|line| div().text_size(px(12.5)).line_height(px(19.)).child(line.clone())))
                .when(!held.is_empty(), |v| v.child(div().pt(px(2.)).text_size(px(12.)).text_color(c(p.fg3)).child(format!("기다리는 일 {}개", held.len()))))
                .children(held.iter().take(8).map(|line| div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.fg3)).child(line.clone())))
                .when(held.len() > 8, |v| v.child(div().text_size(px(12.)).text_color(c(p.fg4)).child(format!("… 그 밖에 {}개", held.len() - 8))))
                .child(div().flex().gap(px(6.)).pt(px(2.))
                    .when(!given.is_empty(), |v| v.child(ui::primary("native-share-start", "이대로 넘기기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.error.clear(); if let Err(e) = w.share_start() { w.error = e; } } cx.notify(); }))))
                    .child(ui::ghost("native-share-drop", "그만두기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.share = None; } cx.notify(); }))))))
            .when(goal_mode, |v| v.child(ui::muted(format!("{}에게 해도 지도를 붙여 읽기 전용으로 계획을 청해요. 만든 일은 '결정했어요'를 눌러야 시작해요.", agent))))
            .when(planning, |v| v.child(ui::muted("계획을 기다리는 중이에요… 작업 탭에서 대화를 보거나 중지할 수 있어요.")))
            // An item with no range is one line for all of them, and the rest stop at five cards:
            // a full board would otherwise bury its items under two hundred warnings.
            .when(plan_problems.iter().filter(|problem| problem["kind"] == "norange").count() > 0, |v| {
                let unranged = plan_problems.iter().filter(|problem| problem["kind"] == "norange").count();
                v.child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.warn)).child(format!("범위가 없는 일 {unranged}개는 다른 일과 겹치는지 알 수 없어요. 카드의 '범위 적기'로 정해요.")))
            })
            .when(plan_problems.iter().filter(|problem| problem["kind"] != "norange").count() > 5, |v| {
                let more = plan_problems.iter().filter(|problem| problem["kind"] != "norange").count() - 5;
                v.child(ui::muted(format!("계획 문제가 {more}개 더 있어요. 아래 것부터 풀면 이어서 보여요.")).text_size(px(12.)))
            })
            .children(plan_problems.into_iter().enumerate().filter(|(_, problem)| problem["kind"] != "norange").take(5).map(|(n, problem)| {
                div().flex().flex_col().gap(px(6.)).px(px(12.)).py(px(10.)).rounded(px(ui::RADIUS)).border_1().border_color(c(p.warn_line)).bg(c(p.sunken))
                    .child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.warn)).child(problem["text"].as_str().unwrap_or("").to_string()))
                    .when(!problem["contract"].is_null(), |v| v.child(ui::secondary(("native-contract", n), "선언을 먼저 정하는 일 만들기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { if let Err(e) = w.add_contract(n) { w.error = e; } } cx.notify(); }))))
            }))
            .when(board.is_empty(), |v| v.child(ui::muted("할 일이 없어요. 아래에 적으면 여기에 쌓여요.").py(px(8.))))
            // The finished work together: each item was checked alone, with the folder as it was then.
            .when(finished >= 2, |v| {
                v.child(
                    div().flex().flex_col().gap(px(6.)).px(px(12.)).py(px(10.)).rounded(px(ui::RADIUS)).border_1().border_color(c(match &together { Some(t) if t.failed || !t.stale.is_empty() => p.warn_line, _ => p.line })).bg(c(p.sunken))
                        .child(div().flex().items_center().gap(px(8.))
                            .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(format!("끝난 일 {finished}개를 함께 보기")))
                            .child(if checking { ui::wave(16., 11.).into_any_element() } else { div().into_any_element() })
                            .child(ui::secondary("native-together", if has_command { "함께 테스트하기" } else { "다시 보기" }).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.check_together(has_command);
                                }
                                cx.notify();
                            }))))
                        .child(match &together {
                            None => ui::muted("일마다 따로 확인했어요. 함께 두었을 때 어긋나는 곳이 있는지 볼 수 있어요.").text_size(px(12.)),
                            Some(t) => {
                                let mut lines = vec![];
                                lines.push(if t.stale.is_empty() { "뒤에 온 일 때문에 확인이 낡은 일은 찾지 못했어요.".to_string() } else { format!("확인이 낡은 일 {}개: 아래 카드의 '먼저 볼 곳'에 적었어요.", t.stale.len()) });
                                if !t.tests.is_empty() {
                                    lines.push(format!("지금 폴더 그대로: {}", t.tests));
                                    if t.mixed > 0 {
                                        lines.push(format!("진행 중인 일 {}개의 변경도 섞여 있었어요.", t.mixed));
                                    }
                                } else if !has_command {
                                    lines.push("확인한 테스트 명령이 없어서 테스트는 돌리지 않았어요.".to_string());
                                }
                                div().text_size(px(12.)).line_height(px(18.)).text_color(c(if t.failed { p.warn } else { p.fg2 })).child(lines.join(" "))
                            }
                        })
                        .when_some(together.as_ref().filter(|t| !t.output.is_empty()), |v, t| v.child(div().font(font(ui::MONO)).text_size(px(11.)).line_height(px(16.)).text_color(c(p.fg3)).child(t.output.clone()))),
                )
            })
            // Whether looking takes less time, and whether the report points at real trouble.
            .when_some(tally, |v, t| {
                let span = |seconds: u64| if seconds < 90 { format!("{seconds}초") } else if seconds < 5400 { format!("{}분", (seconds + 30) / 60) } else { format!("{}시간", (seconds + 1800) / 3600) };
                let mut lines = vec![format!("최근 7일: 확인 {}번", t.reviews)];
                if t.reviews > 0 {
                    lines.push(format!("기다린 시간 가운데값 {}, 가장 길게 {}", span(t.wait_median), span(t.wait_longest)));
                    lines.push(format!("내가 돌려보낸 것 {}번 · 그 전에 Pado가 돌려보낸 것 {}번", t.sent_back, t.bounces));
                }
                if t.flagged > 0 {
                    lines.push(format!("볼 곳을 짚은 {}번 가운데 {}번을 돌려보냈어요", t.flagged, t.flagged_sent_back));
                }
                if t.clean > 0 {
                    lines.push(format!("볼 곳이 없다던 {}번 가운데 {}번을 돌려보냈어요", t.clean, t.clean_sent_back));
                }
                if t.holds > 0 {
                    lines.push(format!("검토 줄 한도에 닿아 새 일이 멈춘 것 {}번", t.holds));
                }
                v.child(div().px(px(10.)).py(px(7.)).rounded(px(8.)).bg(c(p.raised)).text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(lines.join(" · ")))
            })
            .when(filter_empty, |v| v.child(ui::muted("이 상태에 해당하는 일이 없어요.").py(px(8.))))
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
                let profile_name = if item.profile.is_empty() { "없음".to_string() } else { profiles.get(&item.profile).cloned().unwrap_or_else(|| "찾을 수 없음".into()) };
                let decide_id = id.clone();
                let decision = item.decision;
                let needs_tests = item.tests;
                let (mut look, rest) = reports.get(&item.id).cloned().unwrap_or_default();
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
                    .when(!after.is_empty(), |v| v.child(ui::muted(format!("먼저 끝낼 일: {after}"))))
                    .when(being_ranged, |v| v.border_color(c(p.fg4)))
                    // What it may touch: said before it goes out, and held to afterwards.
                    .when_some(range, |v, range| v.child(div().flex().items_start().gap(px(6.)).font(font(ui::MONO)).text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(ui::icon("folder", 13., p.fg4).mt(px(2.))).child(div().flex_1().min_w(px(0.)).child(range))))
                    .when(!item.result.is_empty(), |v| v.child(div().text_size(px(12.5)).text_color(c(p.fg2)).child(item.result)))
                    .when(!item.reason.is_empty(), |v| v.child(div().text_size(px(12.)).text_color(c(if waiting { p.warn } else { p.fg3 })).child(item.reason)))
                    // The report: where to look first, then what was checked.
                    .when(!look.is_empty(), |v| v.child(div().flex().flex_col().gap(px(3.)).pt(px(2.))
                        .child(div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(c(p.fg3)).child("먼저 볼 곳"))
                        // A line that names a file and line goes there, in the work's multibuffer.
                        .children(look.into_iter().enumerate().map(|(n, (line, anchor))| div().id(("native-look", i * 100 + n)).flex().items_start().gap(px(7.)).text_size(px(12.)).line_height(px(18.)).child(ui::dot(p.warn).mt(px(6.))).child(div().flex_1().min_w(px(0.)).child(line))
                            .when_some(anchor, |v, (path, line)| {
                                let id = look_id.clone();
                                v.cursor_pointer().child(div().flex_none().font(font(ui::MONO)).text_size(px(11.)).text_color(c(p.fg3)).child(format!("{path}:{line} →"))).tooltip(ui::tip("멀티버퍼에서 이 곳을 열어요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| this.jump_to_report(&id, &path, line, cx)))
                            })))))
                    .when(!rest.is_empty(), |v| v.child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg4)).child(rest.join(" · "))))
                    // A finished item's own commit, when the board makes one.
                    .when(item.status == "done" && !item.commit.is_empty(), |v| v.child(div().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg4)).child(format!("커밋 {}", item.commit))))
                    .when_some(advised, |v, (who, good, seen)| {
                        v.child(div().flex().items_center().pt(px(2.)).child(
                            ui::pill(format!("기록으로는 {who} ({good}/{seen})"), p.fg2)
                                .id(("native-advice", i))
                                .tooltip(ui::tip("이 폴더에서 일을 맡겼던 기록으로 고른 추천이에요. 괄호는 한 번에 끝낸 횟수/맡긴 횟수예요. 비슷한 파일의 일을 더 쳐줘요. 정하는 것은 사용자예요")),
                        ))
                    })
                    .when(todo || waiting || has_work, |v| {
                        v.child(
                            div().flex().flex_wrap().items_center().justify_between().gap(px(8.)).pt(px(4.)).border_t_1().border_color(c(p.line))
                                .child(
                                    div().flex().flex_wrap().items_center().gap(px(4.))
                                        .when(has_work, |v| v.child(ui::ghost(("native-see", i), "변경 보기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                            if let Some(w) = this.workspace.as_mut() {
                                                w.review_item(&id3);
                                            }
                                            cx.notify();
                                        }))))
                                        .when(todo, |v| v.child(ui::ghost(("native-range", i), if range_text.is_empty() { "범위 적기" } else { "범위 바꾸기" }).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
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
                                        .when(todo, |v| v.child(ui::ghost(("native-tests", i), if needs_tests { "테스트 필수" } else { "테스트 조건 없음" }).when(needs_tests, |v| v.bg(c(p.raised)).text_color(c(p.fg))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                            if let Some(w) = this.workspace.as_mut() {
                                                if let Err(e) = w.toggle_tests(&id5) {
                                                    w.error = e;
                                                }
                                            }
                                            cx.notify();
                                        }))))
                                        .when(todo, |v| v.child(ui::ghost(("native-item-profile", i), format!("프로필: {profile_name}")).tooltip(ui::tip("누르면 다음 프로필")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { if let Err(e) = w.cycle_profile(Some(&profile_id)) { w.error = e; } } cx.notify(); }))))
                                )
                                .child(
                                    div().flex().flex_wrap().items_center().gap(px(6.))
                                        .when(todo && decision, |v| v.child(ui::primary(("native-decide", i), "결정했어요").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { if let Err(e) = w.decide(&decide_id) { w.error = e; } } cx.notify(); }))))
                                        .when(todo && !decision, |v| v.child(ui::primary(("native-assign", i), "에이전트에게 넘기기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                            if let Some(w) = this.workspace.as_mut() {
                                                if let Err(e) = w.assign(&id) {
                                                    w.error = e;
                                                }
                                            }
                                            cx.notify();
                                        }))))
                                        .when(waiting && has_work, |v| v.child(ui::secondary(("native-return", i), "돌려보내기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                            if let Some(w) = this.workspace.as_mut() {
                                                w.ranging = None;
                                                w.returning = Some(id6.clone());
                                                w.input = Some(ai::Prompt::chat());
                                                w.typing = true; w.adding_agent = false;
                                            }
                                            window.focus(&this.native_input_focus);
                                            cx.notify();
                                        }))))
                                        .when(waiting, |v| v.child(ui::primary(("native-approve", i), "확인했어요, 끝내기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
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
