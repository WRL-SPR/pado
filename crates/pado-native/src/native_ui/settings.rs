//! The settings view and what its choices do.
use super::*;

/// What a part of the data folder is, in the user's words.
pub(super) fn part_name(name: &str) -> &str {
    match name {
        "browser" => "작업별 브라우저 프로필",
        "EBWebView" => "호환 화면의 웹뷰 데이터",
        "servers" => "언어 서버",
        "checkpoints" => "폴더 스냅샷",
        "tasks" => "작업 기록",
        "boards" => "작업판",
        "worktrees" => "작업 복사본",
        "trials" => "합쳐 보기 복사본",
        "gate-log" => "관문 기록",
        "memory" => "기억 메모",
        "library" => "스킬·흐름",
        "extensions" => "확장",
        "tools" => "도구(데스크톱 도구)",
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
        lines.push(format!("작업 {}개의 브라우저가 스스로 받아 둔 부속과 캐시 ({}, 다시 받아요. 로그인은 그대로예요)", of(Why::Rebuildable).count(), size_text(total(Why::Rebuildable))));
    }
    if of(Why::NoTask).count() > 0 {
        lines.push(format!("작업이 없어진 브라우저 프로필 {}개 ({})", of(Why::NoTask).count(), size_text(total(Why::NoTask))));
    }
    if of(Why::IdleTask).count() > 0 {
        lines.push(format!("{}일 넘게 쓰지 않은 작업의 브라우저 프로필 {}개 ({})", pado_core::storage::PROFILE_DAYS, of(Why::IdleTask).count(), size_text(total(Why::IdleTask))));
    }
    if of(Why::OldLog).count() > 0 {
        lines.push(format!("{}일 지난 관문 기록 {}개 ({})", pado_core::storage::GATE_LOG_DAYS, of(Why::OldLog).count(), size_text(total(Why::OldLog))));
    }
    if of(Why::UnusedServer).count() > 0 {
        lines.push(format!("{}일 넘게 쓰지 않은 언어 서버 {}개 ({}, 필요하면 다시 설치해요)", pado_core::servers::UNUSED_DAYS, of(Why::UnusedServer).count(), size_text(total(Why::UnusedServer))));
    }
    if of(Why::OldVersion).count() > 0 {
        lines.push(format!("지금 쓰지 않는 예전 버전의 도구 {}개 ({})", of(Why::OldVersion).count(), size_text(total(Why::OldVersion))));
    }
    if of(Why::SignedIn).count() > 0 {
        lines.push(format!("Edge가 내 계정으로 저절로 로그인한 작업 브라우저 프로필 {}개 ({}, 동기화된 비밀번호·기록이 들어 있을 수 있어요)", of(Why::SignedIn).count(), size_text(total(Why::SignedIn))));
    }
    if of(Why::UnusedTool).count() > 0 {
        lines.push(format!("{}일 넘게 쓰지 않은 데스크톱 도구 ({}, 필요하면 다시 받아요)", pado_core::desktop::UNUSED_DAYS, size_text(total(Why::UnusedTool))));
    }
    if of(Why::OldSnapshots).count() > 0 {
        lines.push(format!("폴더마다 최근 {}개를 넘는 스냅샷 {}개", pado_core::storage::SNAPSHOTS_KEPT, of(Why::OldSnapshots).map(|r| r.count).sum::<usize>()));
    }
    lines
}

impl Editor {
    /// A test command typed in the settings: nothing is kept until the user says yes in the
    /// system's own dialog, with the command and the folder in front of them. It is a program
    /// Pado will run after an agent's work, so no click inside the window can stand in for that.
    pub fn settings_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.workspace.as_ref().is_some_and(|w| w.view == View::Agents) {
            return self.mcp_submit(window, cx);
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
                (adding, false) if adding.starts_with("fim:") => match ai::provider::Kind::of_field(adding).ok_or_else(|| "알 수 없는 제공자예요".to_string()).and_then(|kind| ai::provider::Link::parse(kind, &text)) {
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
            let what = if field.starts_with("fim") { "치다가 멈출 때마다 커서 앞뒤의 코드가" } else { "지시 편집을 할 때 고른 코드와 그 앞뒤의 코드, 적은 지시가" };
            let detail = format!("{}\n\n{what} 이 주소로 가요. 이 컴퓨터 밖의 주소예요. 직접 고른 제공자가 아니라면 취소하세요.", input.text.trim());
            let answer = window.prompt(PromptLevel::Warning, "이 주소를 AI 제공자로 쓸까요?", Some(&detail), &["쓰기", "취소"], cx);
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
            w.error = "폴더를 먼저 열어 주세요".into();
            cx.notify();
            return true;
        };
        let detail = format!("{command}\n\n폴더: {}\n\n테스트 통과가 조건인 일을 에이전트가 마치면 Pado가 이 명령을 실행해요. 직접 고른 명령이 아니라면 취소하세요.", root.display());
        let answer = window.prompt(PromptLevel::Warning, "이 프로젝트의 테스트를 이 명령으로 실행할까요?", Some(&detail), &["실행하기", "취소"], cx);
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
        let detail = format!("{}\n\n지운 것은 되돌릴 수 없어요. 통째로 지우는 브라우저 프로필에는 그 작업에 넘겨준 로그인이 들어 있어요. 내 프로필(personal)은 건드리지 않아요.", removal_lines(&plan).iter().map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n"));
        let answer = window.prompt(PromptLevel::Warning, "Pado가 쌓아 둔 것 가운데 이것들을 지울까요?", Some(&detail), &["지우기", "취소"], cx);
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
        let detail = format!("- 일이 끝나면 묻지 않고 다음 일을 에이전트에게 넘겨요\n\n폴더: {folder}");
        let answer = window.prompt(PromptLevel::Warning, "이 폴더의 작업판 흐름을 이렇게 바꿀까요?", Some(&detail), &["바꾸기", "취소"], cx);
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
        let detail = format!("- 다른 회사 에이전트의 교차 검토를 하지 않아요\n\n폴더: {folder}");
        let answer = window.prompt(PromptLevel::Warning, "이 폴더의 작업판 흐름을 이렇게 바꿀까요?", Some(&detail), &["바꾸기", "취소"], cx);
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
            (_, None) if now.block_at.is_some() => "위험한 동작을 막지 않고 묻기만 하도록",
            (Level::Danger, _) => "위험한 동작만 묻고 주의할 동작은 묻지 않도록",
            _ => "검증 관문이 덜 묻도록",
        };
        let detail = "에이전트가 브라우저에서 하는 동작을 덜 붙잡게 돼요. 직접 바꾼 것이 아니라면 취소하세요.";
        let answer = window.prompt(PromptLevel::Warning, &format!("검증 관문을 {what} 바꿀까요?"), Some(detail), &["바꾸기", "취소"], cx);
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
        let (storage, measuring, cleaned) = (w.storage.clone().filter(|_| view == View::Settings), w.measuring, w.cleaned.clone());
        let storage_folders = w.storage_folders.clone();
        let (copy_survey, surveying, copy_note, copies_done) = (w.copy_survey.clone().filter(|_| view == View::Settings), w.surveying, w.copy_note.clone(), w.copies_done().len());
        let auto_next = w.flow.auto_next;
        let settings_tab = w.settings_tab;
        let ai_field = w.ai_field;
        let shell_now = w.shell.clone();
        let editing = w.typing;
        // The inline providers, and what helps choose them: local servers already running (asked
        // only while this tab is open), and the agent asked for longer suggestions.
        let completion_links = ai::chain();
        let completion_env = ai::from_environment(false);
        if settings_tab == 1 && ai::detect::found().is_none() && !ai::detect::looking() {
            ai::detect::start();
        }
        let completion_found = ai::detect::found();
        let longer_agent = w.longer_agent().map(|(_, label, ..)| label);
        let paper = theme::name() == "Pado Paper";
        let nav_items: [(u8, &'static str, &'static str); 5] = [
            (0, "settings", "일반"),
            (4, "pado-mode-code", "편집기"),
            (1, "sparkles", "AI · 편집"),
            (2, "pado-tasks", "작업 · 검증"),
            (3, "box", "저장 공간"),
        ];
        let sidebar = div()
            .w(px(176.))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(2.))
            .children(nav_items.into_iter().map(|(idx, icon_name, label)| {
                let on = settings_tab == idx;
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
                            w.settings_tab = idx;
                        }
                        cx.notify();
                    }))
            }))
            .child(div().pt(px(8.)).mt(px(6.)).border_t_1().border_color(c(p.line))
                .child(div().id("native-settings-json").h(px(28.)).px(px(10.)).w_full().flex().items_center().gap(px(8.)).rounded(px(ui::CONTROL_RADIUS)).text_size(px(12.5)).text_color(c(p.fg2))
                    .hover(move |s| s.bg(c(p.hover)).text_color(c(p.fg))).active(move |s| s.bg(c(p.sunken))).cursor(CursorStyle::PointingHand)
                    .child(ui::icon("code", 13., p.fg3))
                    .child("settings.json 열기")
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
            .when(settings_tab == 4, |col| {
                let prefs = theme::editor_prefs();
                let update = |this: &mut Editor, next: theme::EditorPrefs, cx: &mut Context<Editor>| {
                    if let Some(w) = this.workspace.as_mut() {
                        if let Err(e) = theme::set_editor_prefs(&w.host.data, next) {
                            w.error = e;
                        }
                    }
                    cx.notify();
                };
                col.child(ui::section("글꼴 · 줄 간격"))
                    .child(ui::card().gap(px(10.))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                .child(div().font_weight(FontWeight::MEDIUM).child("글꼴 크기"))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("코드 편집기의 본문 글꼴 크기 (11~24px)")))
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
                                .child(div().font_weight(FontWeight::MEDIUM).child("줄 간격"))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("편집기 한 줄의 높이 (16~36px)")))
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
                    .child(ui::section("들여쓰기 · 표시"))
                    .child(ui::card().gap(px(10.))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                .child(div().font_weight(FontWeight::MEDIUM).child("탭 크기"))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("Tab 키를 눌렀을 때 들어가는 공백 칸 수")))
                            .child(ui::segmented()
                                .child(ui::segment("native-tab-2", "2칸", prefs.tab_size == 2).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { let mut next = prefs; next.tab_size = 2; update(this, next, cx); })))
                                .child(ui::segment("native-tab-4", "4칸", prefs.tab_size == 4).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { let mut next = prefs; next.tab_size = 4; update(this, next, cx); })))
                                .child(ui::segment("native-tab-8", "8칸", prefs.tab_size == 8).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| { let mut next = prefs; next.tab_size = 8; update(this, next, cx); })))))
                        .child(div().pt(px(8.)).border_t_1().border_color(c(p.line)).flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                .child(div().font_weight(FontWeight::MEDIUM).child("스페이스로 들여쓰기"))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("끄면 Tab 문자(\\t)를 그대로 넣어요")))
                            .child(ui::switch("native-insert-spaces", prefs.insert_spaces).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                let mut next = prefs;
                                next.insert_spaces = !next.insert_spaces;
                                update(this, next, cx);
                            }))))
                        .child(div().pt(px(8.)).border_t_1().border_color(c(p.line)).flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                .child(div().font_weight(FontWeight::MEDIUM).child("줄 번호 표시"))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("편집기 왼쪽 여백에 줄 번호를 보여줘요")))
                            .child(ui::switch("native-line-numbers", prefs.line_numbers).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                let mut next = prefs;
                                next.line_numbers = !next.line_numbers;
                                update(this, next, cx);
                            }))))
                        .child(div().pt(px(8.)).border_t_1().border_color(c(p.line)).flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                .child(div().font_weight(FontWeight::MEDIUM).child("커서 줄 Git Blame 표시"))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("상태바에 현재 줄의 마지막 작성자와 커밋 메시지를 보여줘요")))
                            .child(ui::switch("native-line-blame", prefs.line_blame).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                let mut next = prefs;
                                next.line_blame = !next.line_blame;
                                update(this, next, cx);
                            })))))
                    .child(div().flex().justify_end()
                        .child(ui::ghost("native-editor-prefs-reset", "편집기 기본값으로 되돌리기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            update(this, theme::EditorPrefs::DEFAULT, cx);
                        }))))
            })
            .when(settings_tab == 0, |col| {
                let shells = pado_core::pty::shells();
                let chosen = shells.iter().find(|s| s.id == shell_now).or(shells.first()).map(|s| s.id).unwrap_or("");
                col.child(ui::section("모양"))
                    .child(ui::card().gap(px(10.))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                .child(div().font_weight(FontWeight::MEDIUM).child("테마"))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("어두운 먹빛(Ink)과 밝은 종이(Paper) 가운데 고를 수 있어요")))
                            .child(ui::segmented()
                                .child(ui::segment("native-theme-ink", "Pado Ink", !paper).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        if let Err(e) = theme::set(&w.host.data, false) {
                                            w.error = e;
                                        }
                                    }
                                    cx.notify();
                                })))
                                .child(ui::segment("native-theme-paper", "Pado Paper", paper).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        if let Err(e) = theme::set(&w.host.data, true) {
                                            w.error = e;
                                        }
                                    }
                                    cx.notify();
                                }))))))
                    .child(ui::section("터미널"))
                    .child(ui::card().gap(px(8.))
                        .child(div().flex().items_center().justify_between().gap(px(12.))
                            .child(div().flex().flex_col().gap(px(2.))
                                .child(div().font_weight(FontWeight::MEDIUM).child("기본 셸"))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("새로 여는 터미널부터 이 셸로 시작해요"))))
                        .child(ui::segmented().flex_wrap().gap(px(2.)).children(shells.into_iter().enumerate().map(|(i, s)| {
                            ui::segment(("native-shell", i), s.name, s.id == chosen).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.choose_shell(s.id);
                                }
                                cx.notify();
                            }))
                        }))))
            })
            .when(settings_tab == 1, |col| {
                let chosen = ai::provider();
                let said = |editing: bool, url: &str| if ai::from_environment(editing) { "환경 변수로 정해져 있어요".to_string() } else if url.is_empty() { "꺼져 있어요".to_string() } else { url.chars().take(120).collect() };
                let ai_row = |id: &'static str, title: &'static str, value: String, on: bool, field: &'static str, start: String, tip: &'static str, cx: &mut Context<Self>| {
                    div().flex().items_center().gap(px(12.))
                        .child(ui::dot(if on { p.ok } else { p.fg4 }))
                        .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                            .child(div().font_weight(FontWeight::MEDIUM).child(title))
                            .child(div().text_size(px(12.)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(value)))
                        .child(ui::secondary(id, if start.is_empty() { "설정" } else { "바꾸기" }).tooltip(ui::tip(tip)).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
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
                    let limit = if resting { " · 한도 닿음".to_string() } else if counts.limited > 0 { format!(" · 한도 {}번 닿음", counts.limited) } else { String::new() };
                    let model = if link.model.is_empty() { String::new() } else { format!(" · {}", link.model) };
                    let detail = format!("{}{model} · 제안 {} · 수락 {} · 거절 {}{limit}", link.url.chars().take(80).collect::<String>(), counts.shown, counts.accepted, counts.rejected);
                    chain_rows.push(div().flex().items_center().gap(px(12.))
                        .child(ui::dot(if resting { p.warn } else { p.ok }))
                        .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                            .child(div().font_weight(FontWeight::MEDIUM).child(format!("{}. {label}{}", i + 1, if link.remote() { " · 외부로 보냄" } else { " · 이 컴퓨터" })))
                            .child(div().text_size(px(12.)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(detail)))
                        .when(!completion_env && i > 0, |v| v.child(ui::ghost(("native-ai-chain-up", i), "위로").tooltip(ui::tip("이 제공자를 먼저 묻기")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() && let Err(e) = w.raise_completion(i) { w.error = e; }
                            cx.notify();
                        }))))
                        .when(!completion_env, |v| v.child(ui::ghost(("native-ai-chain-remove", i), "빼기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() && let Err(e) = w.remove_completion(i) { w.error = e; }
                            cx.notify();
                        })))));
                }
                // Local servers already running, offered as they are; else how to start one.
                let mut found_rows = vec![];
                match &completion_found {
                    None => found_rows.push(div().text_size(px(12.)).text_color(c(p.fg3)).child("이 컴퓨터에서 실행 중인 모델 서버를 찾는 중…")),
                    Some(list) if list.is_empty() => {
                        found_rows.push(div().text_size(px(12.)).text_color(c(p.fg3)).child("실행 중인 로컬 서버가 없어요 (Ollama 11434 · LM Studio 1234 · llama.cpp 8080). Pado는 설치하거나 띄우지 않아요. 띄우는 명령:"));
                        for (i, (name, command)) in ai::detect::STARTS.iter().enumerate() {
                            found_rows.push(div().flex().items_center().gap(px(8.))
                                .child(div().w(px(130.)).flex_none().text_size(px(12.)).child(*name))
                                .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg2)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(*command))
                                .child(ui::ghost(("native-ai-start-copy", i), "복사").on_mouse_down(MouseButton::Left, cx.listener(move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(command.to_string()))))));
                        }
                    }
                    Some(list) => {
                        for (i, found) in list.iter().enumerate() {
                            let added = completion_links.contains(&found.link);
                            let link = found.link.clone();
                            found_rows.push(div().flex().items_center().gap(px(12.))
                                .child(ui::dot(p.ok))
                                .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                    .child(div().font_weight(FontWeight::MEDIUM).child(format!("{} 실행 중 · {}로 쓰기", found.name, found.link.kind.name())))
                                    .child(div().text_size(px(12.)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(format!("{}{}", found.link.url, if found.link.model.is_empty() { String::new() } else { format!(" · {}", found.link.model) }))))
                                .when(!added && !completion_env, |v| v.child(ui::secondary(("native-ai-found-add", i), "추가").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() && let Err(e) = w.add_completion(link.clone()) { w.error = e; }
                                    cx.notify();
                                }))))
                                .when(added, |v| v.child(div().text_size(px(12.)).text_color(c(p.fg3)).child("추가됨"))));
                        }
                    }
                }
                let adding = ai_field.and_then(ai::provider::Kind::of_field);
                let longer_counts = ai::provider::stats::get(ai::provider::stats::LONGER);
                col.child(ui::section("탭 자동완성"))
                    .child(ui::card().gap(px(10.))
                        .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(if completion_env { "환경 변수 PADO_FIM_URL로 정해져 있어요".to_string() } else if completion_links.is_empty() { "꺼져 있어요 · 제공자가 없으면 네트워크도 프로세스도 쓰지 않아요".to_string() } else { "위에서부터 차례로 물어요. 답이 없거나 한도에 닿은 제공자는 건너뛰어요 (.env·키 파일은 외부로 보내지 않음)".to_string() }))
                        .children(chain_rows)
                        .when(!completion_env, |v| v.child(div().flex().flex_wrap().items_center().gap(px(6.))
                            .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("추가:"))
                            .children(ai::provider::Kind::ALL.into_iter().enumerate().map(|(i, kind)| ui::secondary(("native-ai-add", i), kind.name()).tooltip(ui::tip(match kind {
                                ai::provider::Kind::Infill => "llama.cpp의 /infill · 로컬 1순위",
                                ai::provider::Kind::OpenAi => "Ollama·LM Studio·vLLM의 /v1/completions · 주소 뒤에 모델 이름",
                                ai::provider::Kind::Sweep => "Sweep Next-Edit 1.5B · 최근 편집을 보고 주변 줄을 고쳐 제안",
                                ai::provider::Kind::Zeta => "Zeta 2.1 (8B) · GPU 8GB 이상에서 추천 · vLLM/SGLang /v1/completions 또는 llama.cpp /completion",
                                ai::provider::Kind::Copilot => "직접 설치한 copilot-language-server 경로 · 코드가 GitHub로 가요 (확인 창)",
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
                                    .child(ui::primary("native-inline-save-fim", "추가").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { this.settings_submit(window, cx); })))
                                    .child(ui::ghost("native-inline-cancel-fim", "취소").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.input = None; w.typing = false; w.ai_field = None; w.error.clear(); } cx.notify(); })))
                            )
                        })
                        .child(div().h(px(1.)).bg(c(p.line)))
                        .children(found_rows)
                        .child(div().flex().items_center().gap(px(8.))
                            .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg3)).child("고르는 법: GPU 8GB 이상 → Zeta 2.1 (4비트 VRAM 약 5~6GB) · 작은 GPU → Sweep Next-Edit·Qwen2.5-Coder 1.5B (약 1~2GB) · CPU만 → 0.5B 모델 또는 보조 제공자"))
                            .child(ui::ghost("native-ai-detect", if ai::detect::looking() { "찾는 중" } else { "다시 찾기" }).on_mouse_down(MouseButton::Left, cx.listener(|_, _, _, cx| { ai::detect::start(); cx.notify(); }))))
                        .child(div().h(px(1.)).bg(c(p.line)))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(ui::dot(if longer_agent.is_ok() { p.ok } else { p.fg4 }))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                .child(div().font_weight(FontWeight::MEDIUM).child("더 길게 제안 (Alt+\\)"))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(match &longer_agent {
                                    Ok(label) => format!("누를 때만 {label}에게 물어요 · 처음 누를 때 세션을 열어 다시 써요 · 읽기 전용 · 사용 {}회 · 수락 {}", longer_counts.shown, longer_counts.accepted),
                                    Err(why) => why.clone(),
                                })))))
                    .child(ui::section("지시 편집"))
                    .child(ui::card().gap(px(10.))
                        .child(ai_row("native-ai-edit", "지시 편집 주소", said(true, &chosen.edit_url), ai::configured(true), "edit", chosen.edit_url.clone(), "chat-completions 전체 주소 · API 키는 환경 변수 PADO_EDIT_KEY 사용", cx))
                        .when(editing && ai_field == Some("edit"), |v| {
                            let val = input.clone().unwrap_or_default();
                            v.child(
                                div().flex().items_center().gap(px(6.)).px(px(10.)).py(px(7.)).rounded(px(8.)).bg(c(p.sunken)).border_1().border_color(c(p.fg4))
                                    .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(12.)).text_color(c(if val.is_empty() { p.fg4 } else { p.fg })).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if val.is_empty() { "https://.../chat/completions".to_string() } else { format!("{val}▏") }))
                                    .child(ui::primary("native-inline-save-edit", "저장").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { this.settings_submit(window, cx); })))
                                    .child(ui::ghost("native-inline-cancel-edit", "취소").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.input = None; w.typing = false; w.ai_field = None; w.error.clear(); } cx.notify(); })))
                            )
                        })
                        .child(ai_row("native-ai-model", "지시 편집 모델", if chosen.edit_model.is_empty() { "기본값".to_string() } else { chosen.edit_model.clone() }, !chosen.edit_model.is_empty(), "model", chosen.edit_model.clone(), "지시 편집 요청에 실어 보낼 모델 이름", cx))
                        .when(editing && ai_field == Some("model"), |v| {
                            let val = input.clone().unwrap_or_default();
                            v.child(
                                div().flex().items_center().gap(px(6.)).px(px(10.)).py(px(7.)).rounded(px(8.)).bg(c(p.sunken)).border_1().border_color(c(p.fg4))
                                    .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(12.)).text_color(c(if val.is_empty() { p.fg4 } else { p.fg })).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if val.is_empty() { "모델 이름 입력".to_string() } else { format!("{val}▏") }))
                                    .child(ui::primary("native-inline-save-model", "저장").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { this.settings_submit(window, cx); })))
                                    .child(ui::ghost("native-inline-cancel-model", "취소").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.input = None; w.typing = false; w.ai_field = None; w.error.clear(); } cx.notify(); })))
                            )
                        }))
                    .child(ui::section("테스트 명령"))
                    .child(ui::card().gap(px(8.))
                        .child(div().flex().items_center().gap(px(10.))
                            .child(ui::dot(if tests.command.is_some() { p.ok } else if tests.off { p.fg4 } else { p.warn }))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                .child(div().font_weight(FontWeight::MEDIUM).child("자동 검증 명령"))
                                .child(match (&tests.command, tests.off) {
                                    (Some(command), _) => div().font(font(ui::MONO)).text_size(px(12.)).text_color(c(p.fg2)).child(command.clone()),
                                    (None, true) => div().text_size(px(12.)).text_color(c(p.fg3)).child("이 폴더에서는 테스트를 돌리지 않아요"),
                                    (None, false) => div().text_size(px(12.)).text_color(c(p.fg3)).child("아직 정해지지 않았어요"),
                                }))
                            .child(ui::secondary("native-test-write", if tests.command.is_some() { "바꾸기" } else { "적기" }).tooltip(ui::tip("테스트 통과가 조건인 일을 에이전트가 마치면 이 명령을 실행해요")).on_mouse_down(MouseButton::Left, cx.listener({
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
                            .when(!tests.off, |v| v.child(ui::ghost("native-test-off", "끄기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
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
                                    .child(div().flex_1().min_w(px(0.)).font(font(ui::MONO)).text_size(px(12.)).text_color(c(if val.is_empty() { p.fg4 } else { p.fg })).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if val.is_empty() { "예: npm test".to_string() } else { format!("{val}▏") }))
                                    .child(ui::primary("native-inline-save-test", "저장").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| { this.settings_submit(window, cx); })))
                                    .child(ui::ghost("native-inline-cancel-test", "취소").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.input = None; w.typing = false; w.ai_field = None; w.error.clear(); } cx.notify(); })))
                            )
                        }))
            })
            .when(settings_tab == 2, |col| {
                col.child(ui::section("끝난 일 자동화"))
                    .child(ui::card().gap(px(10.))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                .child(div().font_weight(FontWeight::MEDIUM).child("끝나면 그 일의 파일만 커밋"))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("작업판에서 확인 완료한 항목의 변경분만 자동으로 커밋해요")))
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
                                .child(div().font_weight(FontWeight::MEDIUM).child("끝나면 다음 일을 묻지 않고 넘기기"))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("대기 중인 다음 작업을 자동으로 이어서 시작해요")))
                            .child(ui::switch("native-next-switch", auto_next).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.choose_auto_next(!auto_next, window, cx)))))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                .child(div().font_weight(FontWeight::MEDIUM).child("다른 회사 에이전트의 교차 검토"))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("작업 에이전트와 다른 에이전트가 변경을 읽기 전용으로 살펴봐요")))
                            .child(ui::segmented().children([("", "끔"), ("claude", "Claude"), ("codex", "Codex")].into_iter().enumerate().map(|(i, (id, label))| {
                                ui::segment(("native-reviewer", i), label, reviewer == id).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.choose_reviewer(id, window, cx)))
                            })))))
                    .child(ui::section("브라우저 검증 관문"))
                    .child(ui::card().gap(px(10.))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                .child(div().font_weight(FontWeight::MEDIUM).child("브라우저 동작 확인"))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("위험도에 따라 실행 전 사용자 확인을 요청해요")))
                            .child(ui::segmented().children([(pado_core::gate::Level::Info, "모두"), (pado_core::gate::Level::Warn, "주의부터"), (pado_core::gate::Level::Danger, "위험만")].into_iter().enumerate().map(|(i, (level, label))| {
                                ui::segment(("native-gate-ask", i), label, gate_policy.ask_at == level).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.choose_gate_policy(Some(level), None, window, cx)))
                            }))))
                        .child(div().flex().items_center().gap(px(12.))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(1.))
                                .child(div().font_weight(FontWeight::MEDIUM).child("위험한 동작은 묻지 않고 막기"))
                                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child("확인 창 없이 위험 수준 동작을 바로 차단해요")))
                            .child(ui::switch("native-gate-block-switch", gate_policy.block_at.is_some()).on_mouse_down(MouseButton::Left, cx.listener({
                                let blocked = gate_policy.block_at.is_some();
                                move |this, _, window, cx| this.choose_gate_policy(None, Some(!blocked), window, cx)
                            })))))
            })
            .when(settings_tab == 3, |col| {
                col.child(ui::section("디스크 저장 공간"))
                    .child(ui::card().gap(px(8.))
                        .child(match &storage {
                            None => ui::muted("Pado가 디스크에 두는 데이터와 정리 가능한 용량을 확인할 수 있어요.").text_size(px(12.)),
                            Some((parts, plan)) => {
                                let total: u64 = parts.iter().map(|part| part.bytes).sum();
                                let lines = removal_lines(plan);
                                div().flex().flex_col().gap(px(3.)).text_size(px(12.)).line_height(px(18.))
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("모두 {}", size_text(total))))
                                    .children(parts.iter().take(6).map(|part| div().flex().gap(px(8.)).text_color(c(p.fg2)).child(div().flex_1().min_w(px(0.)).child(part_name(&part.name).to_string())).child(div().flex_none().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg3)).child(size_text(part.bytes)))))
                                    .when(!storage_folders.is_empty(), |v| v.child(div().pt(px(6.)).font_weight(FontWeight::SEMIBOLD).child("폴더별")))
                                    .children(storage_folders.iter().take(6).map(|f| {
                                        let name = if f.folder.is_empty() { "어느 폴더인지 모름".to_string() } else { f.folder.rsplit(['/', '\\']).find(|s| !s.is_empty()).unwrap_or(f.folder.as_str()).to_string() };
                                        let made_of = f.parts.iter().take(2).map(|part| format!("{} {}", part_name(&part.name), size_text(part.bytes))).collect::<Vec<_>>().join(" · ");
                                        div().flex().gap(px(8.)).text_color(c(p.fg2))
                                            .child(div().flex_1().min_w(px(0.)).flex().flex_col()
                                                .child(div().whitespace_nowrap().overflow_hidden().text_ellipsis().child(name))
                                                .child(div().whitespace_nowrap().overflow_hidden().text_ellipsis().text_size(px(11.)).text_color(c(p.fg3)).child(if f.folder.is_empty() { made_of } else { format!("{} · {made_of}", f.folder) })))
                                            .child(div().flex_none().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg3)).child(size_text(f.bytes)))
                                    }))
                                    .child(div().pt(px(4.)).text_color(c(if lines.is_empty() { p.fg3 } else { p.warn })).child(if lines.is_empty() { "지워도 되는 것을 찾지 못했어요.".to_string() } else { format!("지워도 되는 것: {}", lines.join(" · ")) }))
                            }
                        })
                        .when(!cleaned.is_empty(), |v| v.child(div().text_size(px(12.)).text_color(c(p.ok)).child(cleaned.clone())))
                        .child(div().flex().items_center().gap(px(6.))
                            .child(ui::secondary("native-storage-measure", if storage.is_some() { "다시 재기" } else { "용량 재기" }).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.measure_storage();
                                }
                                cx.notify();
                            })))
                            .when(storage.as_ref().is_some_and(|(_, plan)| !plan.is_empty()), |v| v.child(ui::secondary("native-storage-clean", "정리하기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.clean_storage(window, cx)))))
                            .child(if measuring { ui::wave(16., 11.).into_any_element() } else { div().into_any_element() })))
                    .child(ui::section("이 폴더의 작업 복사본"))
                    .child(ui::card().gap(px(8.))
                        .child(match &copy_survey {
                            None => ui::muted("\"따로 복사본\"으로 일한 작업의 워크트리 복사본을 살펴보고 안전하게 비울 수 있어요.").text_size(px(12.)),
                            Some(rows) if rows.is_empty() => ui::muted("남아 있는 복사본이 없어요.").text_size(px(12.)),
                            Some(rows) => div().flex().flex_col().gap(px(3.)).text_size(px(12.)).line_height(px(18.))
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("복사본 {}개 · {}", rows.len(), size_text(rows.iter().map(|row| row.bytes).sum()))))
                                .children(rows.iter().take(pado_core::worktree::MAX_COPIES).map(|row| div().flex().gap(px(8.))
                                    .child(div().flex_1().min_w(px(0.)).text_color(c(p.fg2)).child(if row.title.is_empty() { "(제목 없음)".to_string() } else { row.title.clone() }))
                                    .child(div().flex_none().text_color(c(if row.waiting == Some(0) { p.fg3 } else { p.warn })).child(match row.waiting { Some(0) => "가져올 것 없음".to_string(), Some(n) => format!("가져오지 않은 파일 {n}개"), None => "확인하지 못함".to_string() }))
                                    .child(div().flex_none().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg3)).child(size_text(row.bytes))))),
                        })
                        .when(!copy_note.is_empty(), |v| v.child(div().text_size(px(12.)).text_color(c(p.ok)).child(copy_note.clone())))
                        .child(div().flex().items_center().gap(px(6.))
                            .child(ui::secondary("native-copies-survey", if copy_survey.is_some() { "다시 보기" } else { "복사본 살펴보기" }).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.copy_note.clear();
                                    w.survey_copies();
                                }
                                cx.notify();
                            })))
                            .when(copy_survey.is_some() && copies_done > 0, |v| v.child(ui::secondary("native-copies-sweep", format!("가져올 것이 없는 {copies_done}개 지우기")).tooltip(ui::tip("가져오지 않은 변경이 없는 복사본만 지워요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.sweep_copies();
                                }
                                cx.notify();
                            }))))
                            .child(if surveying { ui::wave(16., 11.).into_any_element() } else { div().into_any_element() })))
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
    }
}
