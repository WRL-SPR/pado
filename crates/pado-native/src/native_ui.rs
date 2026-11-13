//! GPUI workbench views, using the same backend that the compatibility shell calls.
use crate::{Editor, ai, rgb, theme, workspace::View};
use gpui::{div, prelude::*, px, *};

fn button(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .px_2()
        .py_1()
        .rounded_sm()
        .bg(rgb(0x252c37))
        .hover(|s| s.bg(rgb(0x354154)))
        .cursor(CursorStyle::PointingHand)
        .child(label.into())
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
        div()
            .w(px(52.))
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
            .child(button("rail-files", "파일").on_mouse_down(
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
                    button(("native-rail", i), label)
                        .when(selected == Some(view), |v| v.bg(rgb(0x344156)))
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
            .child(button("rail-settings", "설정").on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.input = None;
                        w.typing = false;
                        w.open = true;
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
        let nav = div().flex().gap_1().px_2().py_2().children(
            [
                (View::Tasks, "작업"),
                (View::Agents, "연결"),
                (View::Board, "작업판"),
                (View::Chart, "해도"),
                (View::Review, "검토"),
            ]
            .into_iter()
            .enumerate()
            .map(|(i, (v, label))| {
                button(("native-view", i), label)
                    .when(v == view, |s| s.bg(rgb(0x3b506c)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.view = v;
                                if v == View::Review {
                                    w.request_review();
                                }
                                if v == View::Chart {
                                    w.query_chart(String::new());
                                }
                            }
                            cx.notify();
                        }),
                    )
            }),
        );
        let body=div().id("native-workbench-scroll").flex_1().min_h(px(0.)).overflow_y_scroll().px_3().py_2().flex().flex_col().gap_2()
            .when(loading,|v|v.child("읽는 중…"))
            .when(!error.is_empty(),|v|v.child(div().text_color(rgb(0xe6a0a0)).child(error)))
            .when(view==View::Agents,|v|v.child(div().text_color(rgb(0x9aa6b8)).child("기존 CLI 로그인 계정을 그대로 사용해요. API 키나 Pado 구독은 필요하지 않아요."))
                .children(installed.into_iter().enumerate().map(|(i,(id,ready))|{let name=id.clone();button(("native-agent",i),format!("{} · {}{}",id,if ready{"설치됨"}else{"설치 필요"},if agent==id{" · 선택됨"}else{""})).on_mouse_down(MouseButton::Left,cx.listener(move|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){w.agent=name.clone();w.selected=None;w.view=View::Tasks;}cx.notify();}))}))
                .child("로그인: codex login / claude auth login\n현재는 이미 로그인한 CLI를 연결합니다. 다른 에이전트·확장은 호환 모드에서 사용할 수 있습니다."))
            .when(view==View::Tasks,|v|v.child(div().flex().gap_2().child(button("native-new-task","새 작업").on_mouse_down(MouseButton::Left,cx.listener(|this,_,window,cx|{if let Some(w)=this.workspace.as_mut(){w.selected=None;w.input=Some(ai::Prompt::chat());w.typing=true;}window.focus(&this.native_input_focus);cx.notify();}))).child(button("native-stop","멈추기").on_mouse_down(MouseButton::Left,cx.listener(|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){w.stop();}cx.notify();}))))
                .child(button("native-write-mode",if writable{"수정 허용 · 눌러 읽기 전용"}else{"읽기 전용 · 눌러 수정 허용"}).on_mouse_down(MouseButton::Left,cx.listener(|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){if w.busy.is_empty(){w.writable=!w.writable;}}cx.notify();})))
                .child(self.task_tabs(tasks,selected,cx))
                .when_some(active,|v,t|v.child(div().mt_2().border_t_1().border_color(rgb(0x394252)).pt_2().children(t["state"]["items"].as_array().into_iter().flatten().rev().take(12).collect::<Vec<_>>().into_iter().rev().filter_map(|item|item["text"].as_str().map(|s|div().mb_2().text_color(rgb(if item["kind"]=="user"{0xaac8ec}else{0xc9cdd4})).child(s.chars().take(4000).collect::<String>())))))))
            .when(view==View::Board,|v|v.child("에이전트는 완료를 결정하지 않아요. 결과와 변경을 검토한 뒤 직접 완료합니다.")
                .children(board.into_iter().enumerate().map(|(i,item)|{let id=item.id.clone();let id2=id.clone();div().py_2().border_b_1().border_color(rgb(0x303847)).child(format!("{} · {}",item.title,item.status)).child(div().text_color(rgb(0x9aa6b8)).child(item.reason)).child(div().flex().gap_2().child(button(("native-assign",i),"넘기기").on_mouse_down(MouseButton::Left,cx.listener(move|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){if let Err(e)=w.assign(&id){w.error=e;}}cx.notify();}))).when(item.status=="review",|v|v.child(button(("native-approve",i),"직접 확인 후 완료").on_mouse_down(MouseButton::Left,cx.listener(move|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){if let Err(e)=w.approve(&id2){w.error=e;}}cx.notify();})))))})))
            .when(view==View::Review,|v|v.child(div().flex().gap_2().child(button("native-review-refresh","변경 다시 읽기").on_mouse_down(MouseButton::Left,cx.listener(|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){w.request_review();}cx.notify();})))).child(review))
            .when(view==View::Chart,|v|v.child(self.native_graph(chart,cx)))
            .when(view==View::Settings,|v|v.child("모양과 실행 방식").child(button("native-theme",format!("{} · 눌러 테마 전환",theme::name())).on_mouse_down(MouseButton::Left,cx.listener(|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){if let Err(e)=theme::toggle(&w.host.data){w.error=e;}}cx.notify();}))).child("Pado Ink / Pado Paper 원본 테마를 사용합니다. 자동완성은 지정한 제공자가 있을 때만 실행합니다."))
            .when_some(pending,|v,p|v.child(div().bg(rgb(0x493521)).p_2().child(format!("권한 요청: {}\n{}",p["tool"],p["input"].to_string().chars().take(2000).collect::<String>())).child(div().flex().gap_2().child(button("native-allow","이번 요청 허락").on_mouse_down(MouseButton::Left,cx.listener(|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){if let Err(e)=w.permission(true){w.error=e;}}cx.notify();}))).child(button("native-deny","거부").on_mouse_down(MouseButton::Left,cx.listener(|this,_,_,cx|{if let Some(w)=this.workspace.as_mut(){if let Err(e)=w.permission(false){w.error=e;}}cx.notify();}))))));
        Some(
            div()
                .w(px(400.))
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
                        .justify_between()
                        .child("Pado · 작업 공간")
                        .child(
                            button("native-folder", "폴더 열기")
                                .on_mouse_down(MouseButton::Left, cx.listener(Self::open_project)),
                        ),
                )
                .child(
                    div()
                        .px_3()
                        .text_color(rgb(0x8b919c))
                        .text_ellipsis()
                        .child(
                            root.map(|p| p.display().to_string())
                                .unwrap_or_else(|| "프로젝트를 열어 주세요".into()),
                        ),
                )
                .child(nav)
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
                .child(
                    div()
                        .px_3()
                        .pb_2()
                        .text_size(px(10.))
                        .text_color(rgb(0x8b919c))
                        .child("Enter 요청 · Shift+Enter 줄바꿈 · Esc 편집기로 · 기존 기록 보존"),
                ),
        )
    }
    fn native_graph(&mut self, chart: serde_json::Value, cx: &mut Context<Self>) -> Div {
        let mut nodes = chart["nodes"].as_array().cloned().unwrap_or_default();
        let total = nodes.len();
        nodes.truncate(30);
        let edges = chart["edges"].as_array().cloned().unwrap_or_default();
        let points = nodes
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let angle = i as f32 / nodes.len().max(1) as f32 * std::f32::consts::TAU;
                (
                    n["id"].as_str().unwrap_or("").to_string(),
                    (180. + 120. * angle.cos(), 145. + 100. * angle.sin()),
                )
            })
            .collect::<std::collections::HashMap<_, _>>();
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
            .child(format!(
                "{}개 노드 · {}개 연결 · 구문 기반 호출 후보",
                nodes.len(),
                lines.len()
            ))
            .when(total > nodes.len(), |v| {
                v.child(format!("전체 {total}개 중 30개 표시"))
            })
            .child(
                div()
                    .relative()
                    .w(px(370.))
                    .h(px(300.))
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
                        let point = points.get(&id).copied().unwrap_or_default();
                        let path = n["path"].as_str().unwrap_or("").to_string();
                        let line = n["line"].as_u64().unwrap_or(1) as usize;
                        button(
                            ("native-chart-node", i),
                            n["label"].as_str().unwrap_or("이름").to_string(),
                        )
                        .absolute()
                        .left(px(point.0 - 35.))
                        .top(px(point.1 - 10.))
                        .max_w(px(100.))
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
