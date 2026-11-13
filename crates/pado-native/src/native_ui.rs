//! GPUI workbench views, using the same backend that the compatibility shell calls.
use crate::{Editor, ai, rgb, theme, workspace::View};
use gpui::{div, prelude::*, px, *};

/// Pado's mark, the one colour that is the same in both themes.
const ACCENT: u32 = 0xe04a2f;

fn tone(key: &str, fallback: u32) -> Rgba {
    gpui::rgb(theme::key(key, fallback))
}

fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py_1()
        .rounded_sm()
        .bg(rgb(0x252c37))
        // The resting and the hovered colour were the same in the theme: nothing answered the pointer.
        .hover(|s| s.bg(tone("list.activeSelectionBackground", 0x2a2a2a)))
        .cursor(CursorStyle::PointingHand)
        .child(label.into())
}

/// A choice among a few: the one in force is filled like the theme's own buttons.
fn choice(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    button(id, label).when(on, |v| v.bg(tone("button.background", 0xf4f0e6)).text_color(tone("button.foreground", 0x1a1a1a)).hover(|s| s.bg(tone("button.background", 0xf4f0e6))))
}

/// A button of the rail: the same width whatever its word, and unmistakable when it is the open view.
fn rail_button(id: impl Into<ElementId>, label: &'static str, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(46.))
        .py_1()
        .flex()
        .justify_center()
        .rounded_sm()
        .border_l_2()
        .border_color(if on { gpui::rgb(ACCENT) } else { gpui::rgba(0x00000000) })
        .text_color(if on { tone("activityBar.foreground", 0xededed) } else { tone("activityBar.inactiveForeground", 0x6a6a6a) })
        .when(on, |v| v.bg(tone("list.activeSelectionBackground", 0x2a2a2a)))
        .hover(|s| s.bg(tone("list.hoverBackground", 0x232323)).text_color(tone("activityBar.foreground", 0xededed)))
        .cursor(CursorStyle::PointingHand)
        .child(label)
}

/// A board item's state in the user's words rather than the file's.
fn status_word(status: &str) -> &'static str {
    match status {
        "todo" => "대기",
        "doing" => "진행 중",
        "review" => "확인 필요",
        "done" => "끝남",
        "blocked" => "막힘",
        _ => "알 수 없음",
    }
}

fn view_title(view: View) -> &'static str {
    match view {
        View::Tasks => "작업",
        View::Board => "작업판",
        View::Chart => "해도",
        View::Review => "변경 검토",
        View::Agents => "에이전트 연결",
        View::Settings => "설정",
    }
}
impl Editor {
    fn task_tabs(
        &self,
        tasks: Vec<(String, String, bool)>,
        selected: Option<String>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id("native-task-tabs")
            .h(px(36.))
            .flex_none()
            .flex()
            .gap_1()
            .overflow_x_scroll()
            .children(
                tasks
                    .into_iter()
                    .enumerate()
                    .map(|(i, (id, title, running))| {
                        let close = id.clone();
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap_1()
                            .child(
                                button(
                                    ("native-task", i),
                                    format!("{}{}", if running { "● " } else { "" }, title),
                                )
                                .max_w(px(170.))
                                .text_ellipsis()
                                .when(selected.as_ref() == Some(&id), |v| v.bg(rgb(0x344156)))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            w.typing = false;
                                            w.selected = Some(id.clone());
                                        }
                                        cx.notify();
                                    }),
                                ),
                            )
                            .child(button(("native-task-delete", i), "×").on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        if let Err(e) = w.remove_task(&close) {
                                            w.error = e;
                                        }
                                    }
                                    cx.notify();
                                }),
                            ))
                    }),
            )
    }
    pub fn render_rail(&self, cx: &mut Context<Self>) -> Div {
        let selected = self.workspace.as_ref().filter(|w| w.open).map(|w| w.view);
        let files = self.sidebar;
        div()
            .w(px(58.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .py_3()
            .bg(rgb(0x0c0c0c))
            .border_r_1()
            .border_color(rgb(0x292e38))
            .text_size(px(11.))
            .font(font("Malgun Gothic"))
            .child(
                div()
                    .text_size(px(22.))
                    .text_color(gpui::rgb(0xe04a2f))
                    .child("≈"),
            )
            .child(rail_button("rail-files", "파일", files).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.sidebar = !this.sidebar;
                    cx.notify();
                }),
            ))
            .children(
                [
                    (View::Tasks, "작업"),
                    (View::Board, "작업판"),
                    (View::Chart, "해도"),
                    (View::Review, "검토"),
                    (View::Agents, "연결"),
                ]
                .into_iter()
                .enumerate()
                .map(|(i, (view, label))| {
                    rail_button(("native-rail", i), label, selected == Some(view))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.input = None;
                                    w.typing = false;
                                    w.open = !(w.open && w.view == view);
                                    w.view = view;
                                    if w.open && view == View::Chart {
                                        w.query_chart(String::new());
                                    }
                                    if w.open && view == View::Review {
                                        w.request_review();
                                    }
                                }
                                cx.notify();
                            }),
                        )
                }),
            )
            .child(div().flex_1())
            .child(rail_button("rail-settings", "설정", selected == Some(View::Settings)).on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.input = None;
                        w.typing = false;
                        // Like the other rail buttons: a second press puts the panel away.
                        w.open = !(w.open && w.view == View::Settings);
                        w.view = View::Settings;
                    }
                    cx.notify();
                }),
            ))
    }
    pub fn workspace_input(&self) -> Option<&ai::Prompt> {
        self.workspace
            .as_ref()
            .filter(|w| w.typing)
            .and_then(|w| w.input.as_ref())
            .or(self.ai_prompt.as_ref())
    }
    pub fn workspace_input_mut(&mut self) -> Option<&mut ai::Prompt> {
        self.workspace
            .as_mut()
            .filter(|w| w.typing)
            .and_then(|w| w.input.as_mut())
            .or(self.ai_prompt.as_mut())
    }
    pub fn workspace_submit(&mut self, cx: &mut Context<Self>) -> bool {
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
        let result = match w.view {
            View::Board => w.add_board(input.text.clone()),
            View::Chart => {
                w.query_chart(input.text.clone());
                Ok(())
            }
            _ => w.send(input.text.clone()),
        };
        if let Err(error) = result {
            w.error = error;
            w.input = Some(input);
        } else {
            w.typing = false;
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
        let pending = w.pending.clone();
        let tasks = w
            .tasks
            .iter()
            .take(40)
            .map(|t| {
                (
                    t["id"].as_str().unwrap_or("").to_string(),
                    t["title"].as_str().unwrap_or("작업").to_string(),
                    w.busy.contains_key(t["id"].as_str().unwrap_or("")),
                )
            })
            .collect::<Vec<_>>();
        let board = w.board.items.clone();
        let error = w.error.clone();
        let input = w.input.as_ref().map(|p| p.text.clone());
        let root = w.root.clone();
        let installed = w.installed.clone();
        let chart = w.chart.clone();
        let review = w.review.clone();
        let writable = w.writable;
        let agent = w.agent.clone();
        let loading = w.loading;
        let editing = w.typing;
        let entity = cx.entity();
        let focus = self.native_input_focus.clone();
        let body=div().id("native-workbench-scroll").flex_1().min_h(px(0.)).overflow_y_scroll().px_3().py_2().flex().flex_col().gap_2()
            .when(loading,|v|v.child("읽는 중…"))
            .when(!error.is_empty(),|v|v.child(div().text_color(rgb(0xe6a0a0)).child(error)))
            .when(view==View::Agents,|v|v.child(div().text_color(rgb(0x9aa6b8)).child("이미 로그인한 CLI 계정을 그대로 써요. API 키나 Pado 구독은 필요 없어요."))
                .children(installed.into_iter().enumerate().map(|(i,(id,ready))|{let name=id.clone();let on=agent==id;div().flex().items_center().gap_2().child(choice(("native-agent",i),id.clone(),on).on_mouse_down(MouseButton::Left,cx.listener(move|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){w.agent=name.clone();w.selected=None;w.view=View::Tasks;}cx.notify();}))).child(div().text_color(rgb(if ready{0x9aa6b8}else{0xe6a0a0})).child(if ready{if on{"설치됨 · 지금 쓰는 에이전트"}else{"설치됨"}}else{"설치가 필요해요"}))}))
                .child(div().text_color(rgb(0x9aa6b8)).child("로그인은 터미널에서 해요: codex login, claude auth login. 다른 에이전트와 확장은 아직 호환 화면에서만 돼요.")))
            .when(view==View::Tasks,|v|v.child(div().flex().gap_2().child(button("native-new-task","새 작업").on_mouse_down(MouseButton::Left,cx.listener(|this,_,window,cx|{if let Some(w)=this.workspace.as_mut(){w.selected=None;w.input=Some(ai::Prompt::chat());w.typing=true;}window.focus(&this.native_input_focus);cx.notify();}))).child(button("native-stop","멈추기").on_mouse_down(MouseButton::Left,cx.listener(|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){w.stop();}cx.notify();}))))
                .child(div().flex().items_center().gap_2().child(div().text_color(rgb(0x9aa6b8)).child("에이전트 권한")).child(choice("native-read-only","읽기 전용",!writable).on_mouse_down(MouseButton::Left,cx.listener(|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){if w.busy.is_empty(){w.writable=false;}}cx.notify();}))).child(choice("native-writable","수정 허용",writable).on_mouse_down(MouseButton::Left,cx.listener(|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){if w.busy.is_empty(){w.writable=true;}}cx.notify();}))))
                .child(self.task_tabs(tasks,selected,cx))
                .when_some(active,|v,t|v.child(div().mt_2().border_t_1().border_color(rgb(0x394252)).pt_2().children(t["state"]["items"].as_array().into_iter().flatten().rev().take(12).collect::<Vec<_>>().into_iter().rev().filter_map(|item|item["text"].as_str().map(|s|div().mb_2().text_color(rgb(if item["kind"]=="user"{0xaac8ec}else{0xc9cdd4})).child(s.chars().take(4000).collect::<String>())))))))
            .when(view==View::Board,|v|v.child(div().text_color(rgb(0x9aa6b8)).child("끝났는지는 에이전트가 정하지 않아요. 결과와 변경을 본 뒤 직접 끝내요."))
                .when(board.is_empty(),|v|v.child(div().py_3().text_color(rgb(0x9aa6b8)).child("할 일이 없어요. 아래에 적으면 여기에 쌓여요.")))
                .children(board.into_iter().enumerate().map(|(i,item)|{let id=item.id.clone();let id2=id.clone();let waiting=item.status=="review";div().py_2().border_b_1().border_color(rgb(0x303847)).flex().flex_col().gap_1().child(div().flex().items_center().gap_2().child(div().flex_none().px_1().rounded_sm().bg(rgb(0x252c37)).text_size(px(10.)).text_color(if waiting{tone("editorWarning.foreground",0xd8b94a)}else if item.status=="blocked"{tone("editorError.foreground",0xe0705a)}else{tone("descriptionForeground",0x9a9a9a)}).child(status_word(&item.status))).child(div().min_w(px(0.)).text_ellipsis().child(item.title))).when(!item.reason.is_empty(),|v|v.child(div().text_color(rgb(0x9aa6b8)).child(item.reason))).child(div().flex().gap_2().when(item.status=="todo",|v|v.child(button(("native-assign",i),"넘기기").on_mouse_down(MouseButton::Left,cx.listener(move|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){if let Err(e)=w.assign(&id){w.error=e;}}cx.notify();})))).when(waiting,|v|v.child(button(("native-approve",i),"확인했어요, 끝내기").on_mouse_down(MouseButton::Left,cx.listener(move|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){if let Err(e)=w.approve(&id2){w.error=e;}}cx.notify();})))))})))
            .when(view==View::Review,|v|v.child(div().flex().gap_2().child(button("native-review-refresh","변경 다시 읽기").on_mouse_down(MouseButton::Left,cx.listener(|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){w.request_review();}cx.notify();})))).child(review))
            .when(view==View::Chart,|v|v.child(self.native_graph(chart,cx)))
            .when(view==View::Settings,|v|{let paper=theme::name()=="Pado Paper";v.child(div().text_color(rgb(0x9aa6b8)).child("테마"))
                .child(div().flex().gap_2().child(choice("native-theme-ink","Pado Ink",!paper).on_mouse_down(MouseButton::Left,cx.listener(|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){if let Err(e)=theme::set(&w.host.data,false){w.error=e;}}cx.notify();}))).child(choice("native-theme-paper","Pado Paper",paper).on_mouse_down(MouseButton::Left,cx.listener(|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){if let Err(e)=theme::set(&w.host.data,true){w.error=e;}}cx.notify();}))))
                .child(div().mt_2().text_color(rgb(0x9aa6b8)).child("줄 안 제안"))
                .child(if ai::configured(false){"제공자가 정해져 있어요. 치다가 멈추면 제안이 떠요."}else{"제공자를 정하지 않아서 꺼져 있어요. 지금은 환경 변수(PADO_FIM_URL)로 정해요."})
                .child(div().mt_2().text_color(rgb(0x9aa6b8)).child("그 밖의 설정"))
                .child("스킬, MCP, 확장, 터미널 설정은 아직 호환 화면에 있어요.")})
            .when_some(pending,|v,p|v.child(div().bg(rgb(0x493521)).p_2().child(format!("권한 요청: {}\n{}",p["tool"],p["input"].to_string().chars().take(2000).collect::<String>())).child(div().flex().gap_2().child(button("native-allow","이번 요청 허락").on_mouse_down(MouseButton::Left,cx.listener(|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){if let Err(e)=w.permission(true){w.error=e;}}cx.notify();}))).child(button("native-deny","거부").on_mouse_down(MouseButton::Left,cx.listener(|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){if let Err(e)=w.permission(false){w.error=e;}}cx.notify();}))))));
        Some(
            div()
                .w(px(380.))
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
                .on_action(cx.listener(|this, _: &crate::Enter, _, cx| {
                    this.workspace_submit(cx);
                }))
                .on_action(cx.listener(|this, _: &crate::Newline, _, cx| {
                    if let Some(p) = this.workspace_input_mut() {
                        p.replace(None, "\n", None, false);
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|this, _: &crate::Left, _, cx| {
                    if let Some(p) = this.workspace_input_mut() {
                        p.move_cursor(false, false);
                        cx.notify();
                    }
                }))
                .on_action(cx.listener(|this, _: &crate::Right, _, cx| {
                    if let Some(p) = this.workspace_input_mut() {
                        p.move_cursor(true, false);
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
                    }
                    window.focus(&this.focus);
                    cx.notify();
                }))
                .h_full()
                .flex_none()
                .flex()
                .flex_col()
                .bg(rgb(0x191e27))
                .border_l_1()
                .border_color(rgb(0x343d4a))
                .text_size(px(12.))
                .font(font("Malgun Gothic"))
                .child(
                    div()
                        .px_3()
                        .py_2()
                        .flex()
                        .items_center()
                        .gap_2()
                        .border_b_1()
                        .border_color(rgb(0x343d4a))
                        .child(div().text_size(px(13.)).child(view_title(view)))
                        .child(div().flex_1().min_w(px(0.)).text_color(rgb(0x8b919c)).text_ellipsis().child(match &root {
                            // A long path keeps its end, where the folder's own name is.
                            Some(p) => {
                                let full = p.display().to_string();
                                let n = full.chars().count();
                                if n > 34 { format!("…{}", full.chars().skip(n - 33).collect::<String>()) } else { full }
                            }
                            None => "폴더를 열어 주세요".to_string(),
                        }))
                        .child(
                            button("native-folder", "폴더 열기")
                                .flex_none()
                                .on_mouse_down(MouseButton::Left, cx.listener(Self::open_project)),
                        )
                        .child(button("native-close-panel", "×").flex_none().on_mouse_down(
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
                .child(body)
                .when(
                    matches!(view, View::Tasks | View::Board | View::Chart),
                    |panel| {
                        panel.child(
                            button(
                                "native-prompt",
                                match input {
                                    Some(s) => format!("› {}{}", s, if editing { "▏" } else { "" }),
                                    None => {
                                        if view == View::Board {
                                            "+ 할 일 적기".into()
                                        } else if view == View::Chart {
                                            "함수·타입 이름으로 찾기".into()
                                        } else {
                                            "에이전트에게 요청하기".into()
                                        }
                                    }
                                },
                            )
                            .m_2()
                            .min_h(px(38.))
                            .relative()
                            .text_ellipsis()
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
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        w.typing = true;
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
                )
                // What the keys do here, only where there is something to type into.
                .when_some(
                    match view {
                        View::Tasks => Some("Enter 보내기 · Shift+Enter 줄바꿈 · Esc 편집기로"),
                        View::Board => Some("Enter 적기 · Esc 편집기로"),
                        View::Chart => Some("Enter 찾기 · 비워서 Enter 전체 보기 · Esc 편집기로"),
                        _ => None,
                    },
                    |panel, hint| panel.child(div().px_3().pb_2().text_size(px(10.)).text_color(rgb(0x8b919c)).child(hint)),
                ),
        )
    }
    fn native_graph(&mut self, chart: serde_json::Value, cx: &mut Context<Self>) -> Div {
        let mut nodes = chart["nodes"].as_array().cloned().unwrap_or_default();
        let total = nodes.len();
        nodes.truncate(30);
        let edges = chart["edges"].as_array().cloned().unwrap_or_default();
        // Two columns, one name a row: who calls on the left, who is only called on the right, so
        // a line mostly runs left to right and no name sits on another. A ring of thirty names
        // put them on top of each other.
        const ROW: f32 = 24.;
        const LEFT: f32 = 4.;
        const RIGHT: f32 = 190.;
        const WIDE: f32 = 164.;
        let calls: std::collections::HashSet<&str> = edges.iter().filter_map(|e| e["from"].as_str()).collect();
        let half = nodes.len().div_ceil(2).max(1);
        let (mut left, mut right): (Vec<usize>, Vec<usize>) = (0..nodes.len()).partition(|i| calls.contains(nodes[*i]["id"].as_str().unwrap_or("")));
        // Neither column longer than half, so the picture stays short.
        while left.len() > half { right.push(left.pop().unwrap()); }
        while right.len() > half { left.push(right.pop().unwrap()); }
        let rows = left.len().max(right.len());
        let mut place: std::collections::HashMap<String, (f32, f32)> = Default::default();
        for (column, x) in [(&left, LEFT), (&right, RIGHT)] {
            for (row, i) in column.iter().enumerate() {
                place.insert(nodes[*i]["id"].as_str().unwrap_or("").to_string(), (x, row as f32 * ROW));
            }
        }
        // A line leaves the side of a name that faces the other column.
        let anchor = |p: (f32, f32)| (if p.0 == LEFT { LEFT + WIDE } else { RIGHT }, p.1 + ROW / 2. - 2.);
        let points = place.iter().map(|(id, p)| (id.clone(), anchor(*p))).collect::<std::collections::HashMap<_, _>>();
        let lines = edges
            .iter()
            .filter_map(|e| {
                Some((
                    *points.get(e["from"].as_str()?)?,
                    *points.get(e["to"].as_str()?)?,
                ))
            })
            .collect::<Vec<_>>();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(div().text_color(rgb(0x9aa6b8)).child(format!(
                "이름 {}개 · 호출 {}개{} · 왼쪽이 부르고 오른쪽이 불려요. 이름을 누르면 그 자리로 가요.",
                nodes.len(),
                lines.len(),
                if total > nodes.len() { format!(" · 전체 {total}개 가운데 앞의 30개") } else { String::new() }
            )))
            .when(nodes.is_empty(), |v| v.child(div().py_3().text_color(rgb(0x9aa6b8)).child("보여 줄 이름이 없어요. 아래에 함수나 타입 이름을 적어 찾아보세요.")))
            .child(
                div()
                    .relative()
                    .w(px(358.))
                    .h(px(rows as f32 * ROW + 4.))
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                for (a, b) in &lines {
                                    let mut p = PathBuilder::stroke(px(1.));
                                    p.move_to(bounds.origin + point(px(a.0), px(a.1)));
                                    p.line_to(bounds.origin + point(px(b.0), px(b.1)));
                                    if let Ok(p) = p.build() {
                                        window.paint_path(p, rgb(0x7187a4));
                                    }
                                }
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                    .children(nodes.into_iter().take(30).enumerate().map(|(i, n)| {
                        let id = n["id"].as_str().unwrap_or("").to_string();
                        let point = place.get(&id).copied().unwrap_or_default();
                        let path = n["path"].as_str().unwrap_or("").to_string();
                        let line = n["line"].as_u64().unwrap_or(1) as usize;
                        button(
                            ("native-chart-node", i),
                            n["label"].as_str().unwrap_or("이름").to_string(),
                        )
                        .absolute()
                        .left(px(point.0))
                        .top(px(point.1))
                        .w(px(WIDE))
                        .h(px(ROW - 4.))
                        .py_0()
                        .flex()
                        .items_center()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    if let Some(root) = w.root.clone() {
                                        let target = root.join(&path);
                                        if pado_core::places::inside(&root, &target) {
                                            this.load(target, cx);
                                            let row = line
                                                .saturating_sub(1)
                                                .min(this.text().len_lines().saturating_sub(1));
                                            this.head = this.text().line_to_char(row);
                                            this.anchor = this.head;
                                        }
                                    }
                                }
                                cx.notify();
                            }),
                        )
                    })),
            )
    }
    pub fn open_project(&mut self, _: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("프로젝트 열기".into()),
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
