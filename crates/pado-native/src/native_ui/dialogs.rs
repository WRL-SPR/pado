//! The system's own dialogs, asked before something is deleted or changed for good.
use super::*;

impl Editor {
    /// Asks in the system's own dialog before fetching the desktop tool: what it is, from where,
    /// how large, and what is (and isn't) changed on this computer.
    pub fn fetch_desktop_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.workspace.as_ref().is_none_or(|w| w.desktop_fetching) {
            return;
        }
        let detail = format!(
            "Cua-Driver {} (MIT, Cua AI)를 GitHub의 trycua/cua 릴리스에서 받아요. 약 {}예요.\n\nCua가 공개한 SHA-256과 같을 때만 Pado의 데이터 폴더(tools\\cua-driver)에 풀어요. 설치 프로그램은 돌리지 않아서 시작 프로그램, PATH, 다른 에이전트의 설정은 바뀌지 않아요. 쓸 때는 사용 통계와 업데이트 확인을 꺼요.\n\n{}일 넘게 쓰지 않으면 저장 공간 정리에 나와요.",
            pado_core::desktop::CHECKED_VERSION,
            size_text(pado_core::desktop::RELEASE_BYTES),
            pado_core::desktop::UNUSED_DAYS
        );
        let answer = window.prompt(PromptLevel::Info, "데스크톱 도구를 내려받을까요?", Some(&detail), &["내려받기", "취소"], cx);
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
        let checks = if draft.checks.is_empty() { "검사에서 걸린 것이 없어요.".to_string() } else { draft.checks.iter().map(|(level, text)| format!("[{}] {text}", match level.as_str() { "danger" => "위험", "warn" => "주의", _ => "참고" })).collect::<Vec<_>>().join("\n") };
        let start: String = draft.md.chars().take(500).collect();
        let detail = format!("{}\n\n검사 결과\n{checks}\n\n내용의 처음\n{start}{}", draft.name, if draft.md.chars().count() > 500 { "\n…" } else { "" });
        let name = draft.name.clone();
        let answer = window.prompt(PromptLevel::Warning, "이 스킬을 라이브러리에 등록할까요?", Some(&detail), &["등록", "취소"], cx);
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
        let after = if secrets.is_empty() { "목록에서 지워요. 이 프로필을 고른 할 일은 프로필을 다시 골라야 해요.".to_string() } else { format!("목록에서 지우고, 이 프로필에 저장해 둔 비밀값({})도 자격 증명 관리자에서 지워요. 되돌릴 수 없어요.", secrets.join(", ")) };
        let detail = format!("{} ({})\n\n{after}", profile.name, profile.agent);
        let id = id.to_string();
        let answer = window.prompt(PromptLevel::Warning, "이 세션 프로필을 지울까요?", Some(&detail), &["지우기", "취소"], cx);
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
        let detail = format!("{}\n\n등록하면 에이전트를 시작할 때마다 이 명령이 실행돼요. 지금 등록된 이전 버전은 목록에서 지우고, 저장해 둔 비밀값은 새 등록으로 옮겨요. 직접 고른 서버가 아니라면 취소하세요.", lines.join("\n"));
        let id = id.to_string();
        let answer = window.prompt(PromptLevel::Warning, "이 MCP 서버를 새 버전으로 바꿀까요?", Some(&detail), &["바꾸기", "취소"], cx);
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
        let after = if server.secrets.is_empty() { "목록에서 지워요. 다시 쓰려면 다시 등록해야 해요.".to_string() } else { format!("목록에서 지우고, 이 서버에 저장해 둔 비밀값({})도 자격 증명 관리자에서 지워요. 되돌릴 수 없어요.", server.secrets.join(", ")) };
        let detail = format!("{}: {}\n\n{after}", server.name, server.summary());
        let id = id.to_string();
        let answer = window.prompt(PromptLevel::Warning, "이 MCP 서버를 지울까요?", Some(&detail), &["지우기", "취소"], cx);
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
        let detail = format!("{name}\n\n에이전트의 스킬 폴더에 있는 사본이 Pado 바깥에서 고쳐졌어요. {} 거기서 고친 내용은 사라지고 되돌릴 수 없어요.", if on { "라이브러리의 내용으로 덮어써요." } else { "그 사본을 지워요." });
        let name = name.to_string();
        let answer = window.prompt(PromptLevel::Warning, if on { "바깥에서 고친 사본을 덮어쓸까요?" } else { "바깥에서 고친 사본을 지울까요?" }, Some(&detail), &[if on { "덮어쓰기" } else { "지우기" }, "취소"], cx);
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
        let detail = format!("{name}\n\n라이브러리에서 지워요. 이전 버전 {}개{}도 함께 지워요. 되돌릴 수 없어요.", p.versions, if p.exported { "와 에이전트 폴더에 둔 Pado의 사본" } else { "" });
        let name = name.to_string();
        let answer = window.prompt(PromptLevel::Warning, "이 절차를 지울까요?", Some(&detail), &["지우기", "취소"], cx);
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
            w.error = "지울 복사본이 없어요. 일하는 중인 후보는 먼저 멈춰 주세요".into();
            return cx.notify();
        }
        let files: usize = others.iter().map(|(_, waiting)| waiting.len()).sum();
        let detail = format!("고르지 않은 후보 {}개의 복사본을 지워요. 거기서 바뀐 {files}개 파일은 사라지고 되돌릴 수 없어요. 대화는 남아요.", others.len());
        let id = id.to_string();
        let answer = window.prompt(PromptLevel::Warning, "다른 후보의 복사본을 지울까요?", Some(&detail), &["지우기", "취소"], cx);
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
            if let Err(e) = w.remove_copy(id) {
                w.error = e;
            }
            return cx.notify();
        }
        let detail = format!("가져오지 않은 변경이 {}개 파일에 있어요:\n{}{}\n\n복사본을 지우면 이 변경은 사라지고 되돌릴 수 없어요. 대화는 남아요.", waiting.len(), waiting.iter().take(10).map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n"), if waiting.len() > 10 { "\n- …" } else { "" });
        let id = id.to_string();
        let answer = window.prompt(PromptLevel::Warning, "가져오지 않은 변경이 있는 복사본을 지울까요?", Some(&detail), &["지우기", "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        if let Err(e) = w.remove_copy(&id) {
                            w.error = e;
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
        let detail = format!("복사본 {}개에 가져오지 않은 변경이 {}개 파일에 있어요:\n{}{}\n\n버리면 이 변경은 사라지고 되돌릴 수 없어요.", w.leftovers.len(), files.len(), files.iter().take(10).map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n"), if files.len() > 10 { "\n- …" } else { "" });
        let answer = window.prompt(PromptLevel::Warning, "지난 실행이 남긴 복사본을 버릴까요?", Some(&detail), &["버리기", "취소"], cx);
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
        let detail = format!("{}\n\n이 메모를 지워요. 되돌릴 수 없어요.", note.title.chars().take(120).collect::<String>());
        let id = id.to_string();
        let answer = window.prompt(PromptLevel::Warning, "이 메모를 지울까요?", Some(&detail), &["지우기", "취소"], cx);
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
        let detail = format!("끝난 일 {}개의 작업판 카드와 그 카드를 기다리던 연결만 지워요. 진행 중·확인 대기·막힌 일은 남아요.\n\n대화, 파일, 커밋, 체크포인트와 최근 검토 기록은 지우지 않아요. 지운 카드는 되돌릴 수 없어요.\n\n폴더: {}", ids.len(), root.display());
        let answer = window.prompt(PromptLevel::Warning, "끝난 일의 작업판 기록을 정리할까요?", Some(&detail), &["정리하기", "취소"], cx);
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
