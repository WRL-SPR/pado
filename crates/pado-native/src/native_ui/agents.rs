//! The agents view: agents, skills, MCP servers, flows and profiles, and the lines typed there.
use super::*;

impl Editor {
    /// An MCP server typed in the agents panel: nothing is kept until the user says yes in the
    /// system's own dialog, with the exact command in front of them. It is a program every agent
    /// run will start, so no click inside the window can stand in for that.
    pub fn mcp_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(w) = self.workspace.as_mut() else { return false };
        if w.view != View::Agents || !w.typing {
            return false;
        }
        let Some(input) = w.input.as_ref() else { return false };
        if input.marked.is_some() {
            return true;
        }
        // An ACP agent of the user's own: guided 2-step input (name -> command), or "label = command" paste.
        if w.adding_agent {
            let typed = input.text.trim().to_string();
            if w.draft_parts.is_empty() && !typed.contains('=') {
                if typed.is_empty() {
                    w.error = "에이전트 이름을 먼저 적어 주세요".into();
                } else {
                    w.draft_parts.push(typed);
                    w.input = Some(ai::Prompt::default());
                    w.error.clear();
                }
                cx.notify();
                return true;
            }
            let full = if w.draft_parts.len() == 1 && !typed.contains('=') {
                format!("{} = {}", w.draft_parts[0], typed)
            } else {
                typed
            };
            let checked = full.split_once('=').map(|(label, command)| pado_core::registry::NewAgent { label: label.trim().to_string(), command: command.trim().to_string() }).ok_or_else(|| "이름 = 명령 꼴로 적어 주세요 (예: OpenCode = opencode acp)".to_string()).and_then(|new| pado_core::registry::check_new(vec![new.clone()], vec![]).map(|(_, _, lines)| (new, lines)));
            let (new, lines) = match checked {
                Ok(found) => found,
                Err(error) => {
                    w.error = error;
                    cx.notify();
                    return true;
                }
            };
            let detail = format!("{}\n\n등록하면 이 에이전트에게 작업을 넘길 때마다 이 명령이 실행돼요. ACP로 말하는 프로그램이어야 해요. 직접 고른 명령이 아니라면 취소하세요.", lines.join("\n"));
            let answer = window.prompt(PromptLevel::Warning, "이 에이전트를 Pado에 등록할까요?", Some(&detail), &["등록하기", "취소"], cx);
            cx.spawn(async move |this, cx| {
                if answer.await == Ok(0) {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            match w.add_agent(new) {
                                Ok(()) => {
                                    w.input = None;
                                    w.typing = false;
                                    w.adding_agent = false;
                                    w.draft_parts.clear();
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
            return true;
        }
        // Words to look for MCP servers with. The box stays, to look again.
        if w.searching_mcp {
            // With the skill search on too, one set of words is looked for in both.
            let words = input.text.clone();
            if w.searching_skill {
                w.search_skills(&words, true);
            }
            match w.search_mcp(&words) {
                Ok(()) => w.error.clear(),
                Err(error) => w.error = error,
            }
            cx.notify();
            return true;
        }
        // Words to look for skills with. The box stays, to look again.
        // A flow's input: it runs in the browser of the task on screen. The first run needs the
        // runner's playwright-core from npm, which is asked about in the system's own dialog.
        if let Some(name) = w.flow_input.clone() {
            let text = input.text.clone();
            if !w.flow_needs_download() {
                match w.run_flow(&name, &text, false) {
                    Ok(()) => {
                        w.input = None;
                        w.typing = false;
                        w.flow_input = None;
                        w.error.clear();
                    }
                    Err(error) => w.error = error,
                }
                cx.notify();
                return true;
            }
            let detail = format!("흐름을 돌리는 실행기가 아직 없어요. {}을(를) npm에서 내려받아 Pado의 데이터 폴더(servers\\flow-runner)에 둬요. 한 번만 받아요. Node.js 23 이상과 npm이 필요해요.", pado_core::flows::PLAYWRIGHT_CORE);
            let answer = window.prompt(PromptLevel::Info, "흐름 실행기를 내려받을까요?", Some(&detail), &["내려받고 실행", "취소"], cx);
            cx.spawn(async move |this, cx| {
                if answer.await == Ok(0) {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            match w.run_flow(&name, &text, true) {
                                Ok(()) => {
                                    w.input = None;
                                    w.typing = false;
                                    w.flow_input = None;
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
            cx.notify();
            return true;
        }
        // One more marketplace: read first, kept once it lists something.
        if w.adding_market {
            match w.add_market(&input.text.clone()) {
                Ok(()) => {
                    w.input = None;
                    w.typing = false;
                    w.adding_market = false;
                    w.flow_input = None;
                    w.error.clear();
                }
                Err(error) => w.error = error,
            }
            cx.notify();
            return true;
        }
        if w.searching_skill {
            w.search_skills(&input.text.clone(), true);
            w.error.clear();
            cx.notify();
            return true;
        }
        // A new session profile: guided 3-step input (name -> agent -> optional options/env),
        // or direct "name = agent || ..." paste.
        if w.naming_profile {
            let typed = input.text.trim().to_string();
            if w.draft_parts.len() < 2 && !typed.contains('=') {
                if typed.is_empty() {
                    w.error = if w.draft_parts.is_empty() {
                        "프로필 이름을 먼저 적어 주세요".into()
                    } else {
                        "에이전트를 위에서 고르거나 적어 주세요 (예: codex, claude)".into()
                    };
                } else {
                    w.draft_parts.push(typed);
                    w.input = Some(ai::Prompt::default());
                    w.error.clear();
                }
                cx.notify();
                return true;
            }
            let full = if w.draft_parts.len() >= 2 && !typed.contains('=') {
                if typed.is_empty() {
                    format!("{} = {}", w.draft_parts[0], w.draft_parts[1])
                } else {
                    format!("{} = {} || {}", w.draft_parts[0], w.draft_parts[1], typed)
                }
            } else {
                typed
            };
            let profile = match crate::workspace::parse_profile(&full) {
                Ok(profile) => profile,
                Err(error) => {
                    w.error = error;
                    cx.notify();
                    return true;
                }
            };
            if profile.env.is_empty() {
                match w.add_profile(profile, false) {
                    Ok(()) => {
                        w.input = None;
                        w.typing = false;
                        w.naming_profile = false;
                        w.searching_skill = false;
                        w.searching_mcp = false;
                        w.adding_market = false;
                        w.flow_input = None;
                        w.draft_parts.clear();
                        w.error.clear();
                    }
                    Err(error) => w.error = error,
                }
                cx.notify();
                return true;
            }
            let lines: Vec<String> = profile.env.iter().map(|v| if v.secret { format!("{} = (비밀값, 자격 증명 관리자에 저장)", v.name) } else { format!("{} = {}", v.name, v.value.chars().take(200).collect::<String>()) }).collect();
            let detail = format!("세션 프로필 '{}'의 에이전트({})에게 다음 환경 변수를 줘요. 에이전트와 에이전트가 실행하는 모든 프로그램이 이 값을 받아요.\n\n{}\n\n직접 정한 값이 아니라면 취소하세요.", profile.name, profile.agent, lines.join("\n"));
            let answer = window.prompt(PromptLevel::Warning, "이 환경 변수로 프로필을 저장할까요?", Some(&detail), &["저장", "취소"], cx);
            cx.spawn(async move |this, cx| {
                if answer.await == Ok(0) {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            match w.add_profile(profile, true) {
                                Ok(()) => {
                                    w.input = None;
                                    w.typing = false;
                                    w.naming_profile = false;
                                    w.searching_skill = false;
                                    w.searching_mcp = false;
                                    w.adding_market = false;
                                    w.flow_input = None;
                                    w.draft_parts.clear();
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
            cx.notify();
            return true;
        }
        // A pack's name: guided 2-step input (name -> optional summary), or "name || summary" paste.
        if w.packing {
            let typed = input.text.trim().to_string();
            if w.draft_parts.is_empty() && !typed.contains("||") {
                if typed.is_empty() {
                    w.error = "팩 이름을 먼저 적어 주세요 (영문)".into();
                } else {
                    w.draft_parts.push(typed);
                    w.input = Some(ai::Prompt::default());
                    w.error.clear();
                }
                cx.notify();
                return true;
            }
            let full = if w.draft_parts.len() == 1 && !typed.contains("||") {
                if typed.is_empty() { w.draft_parts[0].clone() } else { format!("{} || {}", w.draft_parts[0], typed) }
            } else {
                typed
            };
            match w.pack_skills(&full) {
                Ok(path) => {
                    w.input = None;
                    w.typing = false;
                    w.draft_parts.clear();
                    w.error.clear();
                    self.load(path, cx);
                    window.focus(&self.focus);
                }
                Err(error) => w.error = error,
            }
            cx.notify();
            return true;
        }
        // A GitHub address: its skill is fetched into memory and checked; nothing is written yet.
        if w.fetching_skill {
            match w.find_skill(&input.text.clone()) {
                Ok(()) => {
                    w.input = None;
                    w.typing = false;
                    w.fetching_skill = false;
                    w.error.clear();
                }
                Err(error) => w.error = error,
            }
            cx.notify();
            return true;
        }
        // A new skill/flow/role's name: guided 2-step when recording a flow, otherwise single step.
        if w.naming_skill {
            let typed = input.text.trim().to_string();
            let full = if w.naming_flow && w.recording_flow {
                if w.draft_parts.is_empty() && !typed.contains("||") {
                    if typed.is_empty() {
                        w.error = "흐름 이름을 먼저 적어 주세요 (영문)".into();
                    } else {
                        w.draft_parts.push(typed);
                        w.input = Some(ai::Prompt::default());
                        w.error.clear();
                    }
                    cx.notify();
                    return true;
                }
                if w.draft_parts.len() == 1 && !typed.contains("||") {
                    if typed.is_empty() { w.draft_parts[0].clone() } else { format!("{} || {}", w.draft_parts[0], typed) }
                } else {
                    typed
                }
            } else {
                typed
            };
            match w.new_skill(&full) {
                Ok(path) => {
                    w.input = None;
                    w.typing = false;
                    w.naming_skill = false;
                    w.draft_parts.clear();
                    w.error.clear();
                    self.load(path, cx);
                    window.focus(&self.focus);
                }
                Err(error) => w.error = error,
            }
            cx.notify();
            return true;
        }
        // MCP server add: guided 3-step input (name -> command/url -> optional env/secrets),
        // or direct "name = command || ..." paste.
        let typed = input.text.trim().to_string();
        if w.draft_parts.len() < 2 && !typed.contains('=') {
            if typed.is_empty() {
                w.error = if w.draft_parts.is_empty() {
                    "서버 이름을 먼저 적어 주세요".into()
                } else {
                    "실행 명령이나 https:// 주소를 적어 주세요".into()
                };
            } else {
                w.draft_parts.push(typed);
                w.input = Some(ai::Prompt::default());
                w.error.clear();
            }
            cx.notify();
            return true;
        }
        let full = if w.draft_parts.len() >= 2 && !typed.contains('=') {
            if typed.is_empty() {
                format!("{} = {}", w.draft_parts[0], w.draft_parts[1])
            } else {
                format!("{} = {} || {}", w.draft_parts[0], w.draft_parts[1], typed)
            }
        } else {
            typed
        };
        let checked = crate::workspace::parse_mcp(&full).and_then(|new| pado_core::registry::check_new(vec![], vec![new.clone()]).map(|(_, _, lines)| (new, lines)));
        let (new, lines) = match checked {
            Ok(found) => found,
            Err(error) => {
                w.error = error;
                cx.notify();
                return true;
            }
        };
        let detail = format!("{}\n\n등록하면 에이전트를 시작할 때마다 이 명령이 실행돼요. 어느 폴더의 작업이든 넘겨요. 직접 고른 명령이 아니라면 취소하세요.", lines.join("\n"));
        let answer = window.prompt(PromptLevel::Warning, "이 MCP 서버를 Pado에 등록할까요?", Some(&detail), &["등록하기", "취소"], cx);
        cx.spawn(async move |this, cx| {
            if answer.await == Ok(0) {
                let _ = this.update(cx, |this, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        match w.add_mcp(new) {
                            Ok(()) => {
                                w.input = None;
                                w.typing = false;
                                w.draft_parts.clear();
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
    /// Opens a new task whose first message asks the agent to make a skill or to say how to
    /// attach an MCP server, with how Pado wants it done already written in. The cursor waits
    /// after "하고 싶은 일:" for the user's own words. Nothing is sent until they press Enter.
    pub(super) fn ask_to_make(&mut self, skill: bool, window: &mut Window, cx: &mut Context<Self>) {
        let head = if skill { "Skill을 하나 만들어 줘.\n하고 싶은 일: " } else { "MCP 서버를 붙이고 싶어.\n붙이고 싶은 서비스와 하고 싶은 일: " };
        let guide = if skill {
            format!("\n\n---\n제작 가이드 (Pado)\n- 위치: 열린 폴더의 {}/<이름>/SKILL.md (이름은 영문, 숫자, -, _ 만, 64자 이하). 이 폴더의 파일만 만들고 다른 파일은 바꾸지 마. 파일을 만들려면 \"수정 허용\"이 켜져 있어야 해\n- 모양: 맨 위에 ---로 둘러싼 front matter에 name과 description, 그 아래에 에이전트가 따를 절차를 짧은 단계로\n- 지킬 것: 비밀값(키, 토큰, 비밀번호)은 파일에 쓰지 마. 삭제하거나 네트워크로 나가는 명령은 꼭 필요한 이유를 적어\n- 끝나면: 만든 파일 경로와 쓰는 법을 알려 줘. Pado가 검사하고 내가 확인한 뒤에 등록해", crate::workspace::DRAFTS)
        } else {
            "\n\n---\n제작 가이드 (Pado)\n- 파일은 만들지 말고, 등록 줄 한 줄만 알려 줘: 이름 = 실행 명령 (예: 이름 = npx -y @scope/package). 원격 서버면 이름 = 주소\n- 필요한 환경 변수는 || 로 이어 변수=값 꼴로, 비밀값은 secret 토큰=값 꼴로 적되 값 자리에는 내가 채울 칸만 남겨 줘\n- 버전을 고정할 수 있으면 고정해 줘\n- 내가 확장 탭의 \"MCP 서버 더하기\"에 붙여 넣고 확인 창에서 승인할 거야".to_string()
        };
        let text = format!("{head}{guide}");
        let at = head.encode_utf16().count();
        if let Some(w) = self.workspace.as_mut() {
            w.view = View::Tasks;
            w.selected = None;
            w.typing = true;
            w.adding_agent = false;
            (w.naming_skill, w.fetching_skill, w.packing, w.naming_profile, w.searching_skill, w.searching_mcp, w.adding_market) = (false, false, false, false, false, false, false);
            w.flow_input = None;
            w.error.clear();
            w.input = Some(ai::Prompt { text, selection: at..at, marked: None, multiline: true });
        }
        window.focus(&self.native_input_focus);
        cx.notify();
    }
    /// The agents view: agents, skills, MCP servers, flows and profiles.
    pub(super) fn agents_view(&self, v: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(w) = self.workspace.as_ref() else { return v };
        let p = pal();
        let installed = w.installed.clone();
        let agents_tab = w.agents_tab;
        let (ext_kind, drafts) = (w.ext_kind, w.drafts.clone());
        let mcp = w.mcp.clone();
        let (library, library_at) = (w.library.clone(), pado_core::library::dir(&*w.host).ok());
        let flow_run = w.flow_run.clone();
        let skill_note = w.skill_note.clone();
        let (packing, pack_picked) = (w.packing, w.pack_picked.clone());
        let markets = w.markets.clone();
        let mcp_needs = w.mcp_needs.clone();
        let mcp_updates = match &w.mcp_updates {
            McpUpdates::Idle => McpUpdates::Idle,
            McpUpdates::Checking => McpUpdates::Checking,
            McpUpdates::Found(list, note) => McpUpdates::Found(list.clone(), note.clone()),
        };
        let mcp_search = match &w.mcp_search {
            McpSearch::Idle => McpSearch::Idle,
            McpSearch::Loading(text) => McpSearch::Loading(text.clone()),
            McpSearch::Found(found) => McpSearch::Found(found.clone()),
        };
        let (profile_cards, profile_now) = (w.profiles.clone(), w.profile.clone());
        let next_roles: Vec<String> = w.profiles.iter().map(|p| w.next_role(&p.role)).collect();
        let (skill_diff, skill_compare) = (w.skill_diff.clone(), w.skill_compare.clone());
        let library_names: Vec<String> = library.iter().map(|m| m.name.clone()).collect();
        // What of a skill on its way in the panel shows.
        let skill_stage = match &w.skill_stage {
            SkillStage::Idle => SkillStage::Idle,
            SkillStage::Loading(text) => SkillStage::Loading(text.clone()),
            SkillStage::Choose(found) => SkillStage::Choose(found.clone()),
            SkillStage::Review(c) => SkillStage::Review(c.clone()),
            SkillStage::Done(_) => SkillStage::Idle,
            SkillStage::Results(found) if ext_kind == 2 => { let _ = found; SkillStage::Idle }
            SkillStage::Results(found) => SkillStage::Results(found.clone()),
        };
        let agent = w.agent.clone();
        // What it is called on screen: a registered agent's label rather than its id.
        let agent_name = crate::acp::label(&agent);
        // The chosen agent's models, when it is one that says what it offers.
        let acp_agent = crate::acp::program(&w.agent).is_some();
        let (agent_models, agent_model, models_reading) = (w.agent_models.get(&w.agent).cloned().unwrap_or_default(), w.agent_model.get(&w.agent).cloned().unwrap_or_default(), w.models_reading);
        v.child(
            div().flex().items_center().justify_between().pb(px(4.)).child(
                ui::segmented().children([("연결", 0u8), ("프로필", 1), ("내 확장", 2), ("스토어", 3)].into_iter().map(|(label, which)| {
                    ui::segment(("native-agents-tab", which as usize), label, agents_tab == which).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            w.agents_tab = which;
                        }
                        cx.notify();
                    }))
                })),
            ),
        )
            .when(agents_tab == 0, |v| v.child(ui::muted("CLI 로그인과 설치 상태예요. 이미 로그인한 계정을 그대로 써요. API 키는 필요 없어요."))
            .child(div().grid().grid_cols(2).gap(px(8.)).children(installed.into_iter().enumerate().map(|(i, (id, ready))| {
                let name = id.clone();
                let on = agent == id;
                let own = id.starts_with("custom-");
                let (shown, drop_id, id_kind) = (crate::acp::label(&id), id.clone(), id.clone());
                ui::card()
                    .id(("native-agent", i))
                    .flex_row()
                    .items_center()
                    .gap(px(9.))
                    .when(on, |v| v.border_color(c(p.fg4)))
                    .hover(move |s| s.border_color(c(if on { p.fg4 } else { p.line_strong })))
                    .cursor(CursorStyle::PointingHand)
                    .child(ui::provider_tile(&id_kind, 32.))
                    .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                        .child(div().font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(shown))
                        .child(div().flex().items_center().gap(px(6.)).text_size(px(11.5)).text_color(c(if ready { p.fg3 } else { p.err }))
                            .child(ui::dot(if ready { p.ok } else { p.err }))
                            .child(div().whitespace_nowrap().overflow_hidden().text_ellipsis().child(match (ready, own) {
                                (false, true) => "명령을 찾지 못했어요",
                                (false, false) => "설치 필요 · 터미널에서 CLI를 설치해 주세요",
                                (true, true) => "직접 등록 · ACP · 설치됨",
                                (true, false) => "설치됨",
                            }))))
                    .when(on, |v| v.child(ui::pill("기본", p.fg2)).tooltip(ui::tip("새 작업이 처음 쓰는 에이전트예요. 작업을 시작할 때 입력창에서 바꿀 수 있어요")))
                    .when(own, |v| v.child(ui::destructive(("native-agent-drop", i), "지우기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            match w.remove_agent(&drop_id) {
                                Ok(()) => w.error.clear(),
                                Err(error) => w.error = error,
                            }
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }))))
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            w.choose_agent(&name);
                        }
                        cx.notify();
                    }))
            })))
            .child(div().flex().items_center().gap(px(6.))
                .child(ui::secondary("native-agent-add", "ACP 에이전트 추가").tooltip(ui::tip("ACP로 말하는 다른 에이전트를 명령으로 등록해요 (예: OpenCode = opencode acp). 등록 전에 확인 창을 거쳐요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.input = Some(ai::Prompt::default());
                        w.typing = true;
                        (w.naming_skill, w.fetching_skill, w.packing, w.naming_profile, w.searching_skill, w.searching_mcp, w.adding_market) = (false, false, false, false, false, false, false);
                        w.flow_input = None;
                        w.adding_agent = true;
                        w.error.clear();
                    }
                    window.focus(&this.native_input_focus);
                    cx.notify();
                }))))
            .when(acp_agent, |v| {
                let (kind_none, kind_read) = (agent.clone(), agent.clone());
                let named = agent_models.iter().find(|(id, _)| *id == agent_model).map(|(_, name)| name.clone());
                v.child(ui::card()
                    .gap(px(7.))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).line_height(px(19.)).child(if agent_model.is_empty() { format!("{agent_name}의 모델: 에이전트가 고르는 대로") } else { format!("{agent_name}의 모델: {}", named.unwrap_or_else(|| agent_model.clone())) }))
                        .child(ui::ghost("native-models-read", if models_reading { "읽는 중…" } else if agent_models.is_empty() { "모델 목록 읽기" } else { "다시 읽기" }).tooltip(ui::tip("에이전트를 잠깐 띄워 어떤 모델이 있는지만 물어요. 요청은 보내지 않아요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if !w.models_reading {
                                    if let Err(e) = w.read_agent_models(&kind_read) {
                                        w.error = e;
                                    }
                                }
                            }
                            cx.notify();
                        }))))
                    .when(!agent_models.is_empty(), |v| v.child(div().flex().flex_wrap().gap(px(5.))
                        .child(ui::segment("native-model-none", "에이전트가 고름", agent_model.is_empty()).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.choose_model(&kind_none, "");
                            }
                            cx.notify();
                        })))
                        .children(agent_models.iter().enumerate().map(|(i, (id, name))| {
                            let (kind, id, on) = (agent.clone(), id.clone(), *id == agent_model);
                            ui::segment(("native-model", i), name.clone(), on).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.choose_model(&kind, &id);
                                }
                                cx.notify();
                            }))
                        }))))
                    .child(ui::muted("새 작업부터 적용돼요. 세션 프로필에 모델이 있으면 그쪽이 먼저예요.").text_size(px(11.5))))
            })
            .child(ui::muted("로그인은 터미널에서 해요: codex login, claude auth login, agy(Antigravity는 한 번 실행해 로그인). 그 밖의 에이전트와 확장은 아직 호환 화면에서만 돼요.").text_size(px(12.)))
            )
            .when(agents_tab == 1, |v| v.child(ui::section("세션 프로필"))
            .child(ui::muted("새 작업을 시작하는 방식에 이름을 붙여 둬요: 에이전트, 작업 방식, 일하는 곳, 역할, 에이전트에게 줄 환경 변수. \"대화\"와 작업판에서 골라 써요.").text_size(px(12.)))
            .when(profile_cards.is_empty(), |v| v.child(ui::muted("저장한 프로필이 없어요.")))
            .children(profile_cards.into_iter().zip(next_roles).enumerate().map(|(i, (m, next_role))| {
                let ids: Vec<String> = (0..8).map(|_| m.id.clone()).collect();
                let options: Vec<String> = m.options.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{k}={v}")).collect();
                let secrets = m.env.iter().filter(|v| v.secret).count();
                let about = [options.join(", "), if m.env.is_empty() { String::new() } else if secrets > 0 { format!("환경 변수 {}개(비밀값 {secrets}개)", m.env.len()) } else { format!("환경 변수 {}개", m.env.len()) }].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
                let using = profile_now == m.id;
                let role_label = if m.role.is_empty() { "역할: 없음".to_string() } else { format!("역할: {}", m.role) };
                let mode = |n: usize, key: &'static str, label: &'static str, cx: &mut Context<Self>| {
                    let id = ids[n].clone();
                    ui::segment((key, i), label, m.mode == key).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            if let Err(e) = w.edit_profile(&id, |p| p.mode = key.into()) {
                                w.error = e;
                            }
                        }
                        cx.notify();
                    }))
                };
                let place = |n: usize, key: &'static str, label: &'static str, cx: &mut Context<Self>| {
                    let id = ids[n].clone();
                    ui::segment((key, i), label, m.place == key).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            if let Err(e) = w.edit_profile(&id, |p| p.place = key.into()) {
                                w.error = e;
                            }
                        }
                        cx.notify();
                    }))
                };
                let (role_id, use_id, gone) = (ids[5].clone(), ids[6].clone(), ids[7].clone());
                ui::card()
                    .gap(px(7.))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(ui::dot(if using { p.ok } else { p.fg4 }))
                        .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(m.name.clone()))
                        .child(ui::pill(crate::acp::label(&m.agent), p.fg2))
                        .child(ui::icon_button(("native-profile-remove", i), "x", 14., false).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.remove_profile_dialog(&gone, window, cx)))))
                    .when(!about.is_empty(), |v| v.child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(about)))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child("작업 방식"))
                        .child(ui::segmented().child(mode(0, "plan-only", "계획만", cx)).child(mode(1, "plan", "계획 후 구현", cx)).child(mode(2, "quick", "빠른 수정", cx))))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child("일하는 곳"))
                        .child(ui::segmented().child(place(3, "folder", "열린 폴더", cx)).child(place(4, "copy", "따로 복사본", cx))))
                    .child(div().flex().flex_wrap().items_center().gap(px(6.))
                        .child(ui::ghost(("native-profile-role", i), role_label).tooltip(ui::tip("누르면 라이브러리의 다음 역할 · 마지막 다음은 없음")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                let next = next_role.clone();
                                if let Err(e) = w.edit_profile(&role_id, |p| p.role = next) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        })))
                        .child(ui::secondary(("native-profile-use", i), if using { "새 작업에 쓰는 중" } else { "새 작업에 쓰기" }).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                let next = if w.profile == use_id { String::new() } else { use_id.clone() };
                                w.choose_profile(&next);
                            }
                            cx.notify();
                        }))))
            }))
            .child(div().flex().child(ui::secondary("native-profile-add", "새 프로필").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                if let Some(w) = this.workspace.as_mut() {
                    w.input = Some(ai::Prompt::default());
                    w.typing = true; w.adding_agent = false;
                    w.naming_skill = false;
                    w.fetching_skill = false;
                    w.packing = false;
                    w.naming_profile = true;
                    w.searching_skill = false;
                    w.searching_mcp = false;
                    w.adding_market = false;
                    w.flow_input = None;
                    w.error.clear();
                }
                window.focus(&this.native_input_focus);
                cx.notify();
            }))))
            .child(ui::muted("새 프로필은 계획만, 열린 폴더에서 시작해요. 모델(model=)과 생각 깊이(effort=, Codex만), 환경 변수는 만들 때 적어요: 바꾸려면 지우고 다시 만들어요. Antigravity의 모델은 그 에이전트가 쓰는 id로 적어요(예: model=gemini-3.8-flash-low). 없는 id면 시작하지 않고 쓸 수 있는 id를 알려 줘요.").text_size(px(12.)))
            )
            .when(agents_tab == 2, |v| v
            .child(ui::card().gap(px(8.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child("에이전트에게 만들어 달라고 하기"))
                .child(ui::muted("하고 싶은 일을 적으면 에이전트가 만들어요. 제작 가이드는 요청에 함께 들어가요.").text_size(px(12.)))
                .child(div().flex().flex_wrap().gap(px(6.))
                    .child(ui::primary("native-make-skill", "Skill 만들기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.ask_to_make(true, window, cx))))
                    .child(ui::secondary("native-make-mcp", "MCP 서버 붙이기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.ask_to_make(false, window, cx))))
                    .child(ui::secondary("native-drafts-read", "만든 초안 확인").tooltip(ui::tip("에이전트가 .pado/skill-drafts 에 쓴 스킬을 읽고 검사해요. 아무것도 등록하지 않아요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            w.read_drafts();
                        }
                        cx.notify();
                    })))))
            .children(drafts.into_iter().enumerate().map(|(i, d)| {
                let (name, worst) = (d.name.clone(), d.checks.iter().any(|(level, _)| level == "danger"));
                ui::card().gap(px(6.)).border_color(c(if worst { p.err_line } else { p.line }))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(d.name.clone()))
                        .child(ui::pill("초안", p.fg2))
                        .child(ui::secondary(("native-draft-take", i), "등록").tooltip(ui::tip("확인 창에서 내용과 검사 결과를 보고 등록해요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.take_draft_dialog(&name, window, cx)))))
                    .children(d.checks.iter().map(|(level, text)| div().flex().gap(px(6.)).text_size(px(11.5)).line_height(px(17.)).text_color(c(match level.as_str() { "danger" => p.err, "warn" => p.warn, _ => p.fg3 })).child(div().flex_none().child(match level.as_str() { "danger" => "위험", "warn" => "주의", _ => "참고" })).child(div().flex_1().min_w(px(0.)).child(text.clone()))))
            }))
            .child(ui::section("MCP 서버"))
            .child(ui::muted("에이전트가 시작할 때 함께 띄우는 도구 서버예요. 켜 둔 서버는 어느 폴더의 작업에든 넘겨요. Pado의 코드 해도는 늘 함께 가요.").text_size(px(12.)))
            .when(mcp.is_empty(), |v| v.child(ui::muted("등록한 서버가 없어요.")))
            .children(mcp.into_iter().enumerate().map(|(i, m)| {
                let (toggle, was_on, gone) = (m.id.clone(), m.enabled, m.id.clone());
                ui::card()
                    .flex_row()
                    .items_center()
                    .gap(px(9.))
                    .child(ui::dot(if m.enabled { p.ok } else { p.fg4 }))
                    .child(div().flex_1().min_w(px(0.)).flex().flex_col()
                        .child(div().font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(m.name.clone()))
                        .child(div().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if m.secrets.is_empty() { m.summary() } else { format!("{} · 비밀값 {}개", m.summary(), m.secrets.len()) })))
                    .child(ui::switch(("native-mcp-switch", i), m.enabled).tooltip(ui::tip(if m.enabled { "켜져 있어요 · 누르면 꺼요" } else { "꺼져 있어요 · 누르면 켜요" })).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            if let Err(e) = w.set_mcp(&toggle, !was_on) {
                                w.error = e;
                            }
                        }
                        cx.notify();
                    })))
                    .child(ui::icon_button(("native-mcp-remove", i), "x", 14., false).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.remove_mcp_dialog(&gone, window, cx))))
            }))
            .child(div().flex().flex_wrap().gap(px(6.)).child(ui::secondary("native-mcp-add", "MCP 서버 더하기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                if let Some(w) = this.workspace.as_mut() {
                    w.input = Some(ai::Prompt::default());
                    w.mcp_needs.clear();
                    w.typing = true; w.adding_agent = false;
                    w.naming_skill = false;
                    w.fetching_skill = false;
                    w.packing = false;
                    w.naming_profile = false;
                    w.searching_skill = false;
                    w.searching_mcp = false;
                    w.adding_market = false;
                    w.flow_input = None;
                    w.error.clear();
                }
                window.focus(&this.native_input_focus);
                cx.notify();
            })))
            .child(ui::secondary("native-mcp-updates", "업데이트 확인").tooltip(ui::tip("버전을 고정해 등록한 npx·uvx 서버에 새 버전이 있는지 npm과 PyPI에 물어요. 아무것도 바꾸지 않아요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if let Some(w) = this.workspace.as_mut() {
                    w.check_mcp_updates();
                }
                cx.notify();
            })))
            .child(ui::secondary("native-mcp-search", "레지스트리에서 찾기").tooltip(ui::tip("공식 MCP 레지스트리에서 찾아요. 찾은 서버는 등록 줄로 채워 드리고, 등록은 확인 창을 거쳐요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                if let Some(w) = this.workspace.as_mut() {
                    w.input = Some(ai::Prompt::default());
                    w.mcp_needs.clear();
                    w.typing = true; w.adding_agent = false;
                    w.naming_skill = false;
                    w.fetching_skill = false;
                    w.packing = false;
                    w.naming_profile = false;
                    w.searching_skill = false;
                    w.searching_mcp = true;
                    w.adding_market = false;
                    w.flow_input = None;
                    w.error.clear();
                }
                window.focus(&this.native_input_focus);
                cx.notify();
            }))))
            .children(match mcp_updates {
                McpUpdates::Idle => None,
                McpUpdates::Checking => Some(ui::card().child(div().text_size(px(12.5)).child("새 버전을 확인하는 중…"))),
                McpUpdates::Found(list, note) => Some(ui::card()
                    .gap(px(7.))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).line_height(px(19.)).child(note))
                        .child(ui::secondary("native-mcp-updates-close", "닫기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.mcp_updates = McpUpdates::Idle;
                            }
                            cx.notify();
                        }))))
                    .children(list.into_iter().enumerate().map(|(i, u)| {
                        let (id, to) = (u.id.clone(), u.to.clone());
                        div().flex().items_center().gap(px(8.)).pt(px(7.)).border_t_1().border_color(c(p.line))
                            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                                .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(u.name.clone()))
                                .child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(format!("{} · {} → {}", u.package, u.from, u.to))))
                            .child(ui::secondary(("native-mcp-update", i), "새 버전으로").tooltip(ui::tip("확인 창에 새 명령이 나와요. 승인해야 바뀌어요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.mcp_update_dialog(&id, &to, window, cx))))
                    }))),
            })
            .when(!mcp_needs.is_empty(), |v| v.child(ui::card().gap(px(5.)).border_color(c(p.warn_line))
                .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child("아래 칸의 줄에 더 적어야 하는 것"))
                .children(mcp_needs.into_iter().map(|line| div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.fg2)).child(line)))))
            .child(ui::muted("켜고 끈 것은 다음에 시작하는 에이전트부터 적용돼요. 변수는 명령 뒤에 \" || 이름=값\"으로 붙이고, 토큰 같은 비밀값은 \" || secret 이름=값\"으로 적어요. 비밀값은 목록이 아니라 Windows 자격 증명 관리자에 두고, 에이전트를 시작할 때만 읽어요.").text_size(px(12.)))
            .child(ui::section("스킬 · 역할 · 흐름"))
            .child(ui::muted("에이전트가 따를 절차를 Pado에 두고 고쳐요. 저장할 때마다 이전 내용을 버전으로 남겨요(20개까지). \"에이전트에게 보이기\"를 켜면 에이전트들의 스킬 폴더에 사본을 둬요.").text_size(px(12.)))
            .when(library.is_empty(), |v| v.child(ui::muted("라이브러리가 비어 있어요.")))
            .children(library.into_iter().enumerate().map(|(i, m)| {
                let (open, off, on, back, gone) = (library_at.as_ref().map(|d| d.join(&m.name).join("SKILL.md")), m.name.clone(), m.name.clone(), m.name.clone(), m.name.clone());
                let (versus, newer, from_outside) = (m.name.clone(), m.name.clone(), m.source.is_some());
                let (flow, runs, script) = (m.kind == "flow" && m.files.iter().any(|f| f == "flow.js"), m.name.clone(), library_at.as_ref().map(|d| d.join(&m.name).join("flow.js")));
                let (pick, picked) = (m.name.clone(), pack_picked.contains(&m.name));
                ui::card()
                    .gap(px(7.))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(ui::dot(if m.changed_outside { p.warn } else if m.exported { p.ok } else { p.fg4 }))
                        .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(m.name.clone()))
                        .child(ui::pill(match m.kind.as_str() { "role" => "역할", "flow" => "흐름", _ => "스킬" }, p.fg2))
                        .when(m.versions > 0, |v| v.child(div().flex_none().text_size(px(11.5)).text_color(c(p.fg3)).child(format!("이전 버전 {}", m.versions)))))
                    .when(!m.description.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.fg2)).max_h(px(36.)).overflow_hidden().child(m.description.chars().take(300).collect::<String>())))
                    .when_some(m.source.clone(), |v, source| v.child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(format!("가져온 곳: {source}"))))
                    .when(m.changed_outside, |v| v.child(div().text_size(px(12.)).text_color(c(p.warn)).child("에이전트 폴더의 사본이 Pado 바깥에서 고쳐졌어요.")))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child("에이전트에게 보이기"))
                        .child(ui::segmented()
                            .child(ui::segment(("native-skill-off", i), "끔", !m.exported).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.export_skill(&off, false, window, cx))))
                            .child(ui::segment(("native-skill-on", i), "켬", m.exported).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.export_skill(&on, true, window, cx))))))
                    .when(packing, |v| v.child(div().flex().items_center().gap(px(8.))
                        .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child("팩에 넣기"))
                        .child(ui::segmented()
                            .child(ui::segment(("native-pack-out", i), "빼기", !picked).on_mouse_down(MouseButton::Left, cx.listener({
                                let pick = pick.clone();
                                move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        w.pack_picked.retain(|n| *n != pick);
                                    }
                                    cx.notify();
                                }
                            })))
                            .child(ui::segment(("native-pack-in", i), "넣기", picked).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    if !w.pack_picked.contains(&pick) {
                                        w.pack_picked.push(pick.clone());
                                    }
                                }
                                cx.notify();
                            }))))))
                    .child(div().flex().flex_wrap().items_center().gap(px(6.))
                        .child(ui::ghost(("native-skill-open", i), "열기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                            if let Some(path) = open.clone() {
                                this.load(path, cx);
                                window.focus(&this.focus);
                            }
                            cx.notify();
                        })))
                        .when(m.versions > 0, |v| v.child(ui::ghost(("native-skill-back", i), "직전 버전으로").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = w.rollback_skill(&back) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        }))))
                        .when(flow, |v| v
                            .child(ui::ghost(("native-flow-open", i), "flow.js 열기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                if let Some(path) = script.clone() {
                                    this.load(path, cx);
                                    window.focus(&this.focus);
                                }
                                cx.notify();
                            })))
                            .child(ui::secondary(("native-flow-run", i), "실행").tooltip(ui::tip("지금 보는 작업의 브라우저에서 에이전트 없이 돌려요. 위험한 단계는 관문이 물어요")).on_mouse_down(MouseButton::Left, cx.listener({ let runs = runs.clone(); move |this, _, window, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    let mut line = ai::Prompt::default();
                                    let (first, secrets) = w.flow_input_line(&runs);
                                    line.replace(None, &first, None, false);
                                    w.flow_secrets = secrets;
                                    w.input = Some(line);
                                    w.typing = true; w.adding_agent = false;
                                    (w.naming_skill, w.fetching_skill, w.packing, w.naming_profile, w.searching_skill, w.searching_mcp, w.adding_market) = (false, false, false, false, false, false, false);
                                    w.flow_input = Some(runs.clone());
                                    w.flow_unwatched = false;
                                    w.error.clear();
                                }
                                window.focus(&this.native_input_focus);
                                cx.notify();
                            } })))
                            .child(ui::ghost(("native-flow-run-light", i), "보지 않고 실행").tooltip(ui::tip("창 없는 가벼운 브라우저에서 돌려요. 로그인이 없고 이미지를 받지 않아요. 끝나면 닫혀요. 위험한 단계는 관문이 물어요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    let mut line = ai::Prompt::default();
                                    let (first, secrets) = w.flow_input_line(&runs);
                                    line.replace(None, &first, None, false);
                                    w.flow_secrets = secrets;
                                    w.input = Some(line);
                                    w.typing = true; w.adding_agent = false;
                                    (w.naming_skill, w.fetching_skill, w.packing, w.naming_profile, w.searching_skill, w.searching_mcp, w.adding_market) = (false, false, false, false, false, false, false);
                                    w.flow_input = Some(runs.clone());
                                    w.flow_unwatched = true;
                                    w.error.clear();
                                }
                                window.focus(&this.native_input_focus);
                                cx.notify();
                            }))))
                        .when(m.versions > 0, |v| v.child(ui::ghost(("native-skill-versus", i), "버전 비교").tooltip(ui::tip("이전 버전에서 지금까지 바뀐 것을 봐요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = w.compare_skill(&versus, None) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        }))))
                        .when(from_outside, |v| v.child(ui::ghost(("native-skill-newer", i), "업데이트 확인").tooltip(ui::tip("가져온 저장소에 새 내용이 있는지 봐요. 있으면 검사해서 보여 드리고, 확인하기 전에는 바꾸지 않아요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = w.check_skill_update(&newer) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        }))))
                        .child(div().flex_1())
                        .child(ui::icon_button(("native-skill-remove", i), "x", 14., false).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.delete_skill_dialog(&gone, window, cx)))))
            }))
            .child(div().flex().flex_wrap().gap(px(6.))
                .child(ui::secondary("native-skill-add", "새 스킬").on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.input = Some(ai::Prompt::default());
                        w.typing = true; w.adding_agent = false;
                        w.naming_skill = true;
                        w.naming_role = false;
                        w.naming_flow = false;
                        w.recording_flow = false;
                        w.fetching_skill = false;
                        w.packing = false;
                        w.naming_profile = false;
                        w.searching_skill = false;
                        w.searching_mcp = false;
                        w.adding_market = false;
                        w.flow_input = None;
                        w.error.clear();
                    }
                    window.focus(&this.native_input_focus);
                    cx.notify();
                })))
                .child(ui::secondary("native-role-add", "새 역할").tooltip(ui::tip("에이전트에게 맡길 역할을 적어 둬요. 세션 프로필에서 골라 써요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.input = Some(ai::Prompt::default());
                        w.typing = true; w.adding_agent = false;
                        w.naming_skill = true;
                        w.naming_role = true;
                        w.naming_flow = false;
                        w.recording_flow = false;
                        w.fetching_skill = false;
                        w.packing = false;
                        w.naming_profile = false;
                        w.searching_skill = false;
                        w.searching_mcp = false;
                        w.adding_market = false;
                        w.flow_input = None;
                        w.error.clear();
                    }
                    window.focus(&this.native_input_focus);
                    cx.notify();
                })))
                .child(ui::secondary("native-flow-add", "새 흐름").tooltip(ui::tip("브라우저에서 할 일을 flow.js로 적어 두고, 에이전트 없이 돌려요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.input = Some(ai::Prompt::default());
                        w.typing = true; w.adding_agent = false;
                        w.naming_skill = true;
                        w.naming_role = false;
                        w.naming_flow = true;
                        w.recording_flow = false;
                        w.fetching_skill = false;
                        w.packing = false;
                        w.naming_profile = false;
                        w.searching_skill = false;
                        w.searching_mcp = false;
                        w.adding_market = false;
                        w.flow_input = None;
                        w.error.clear();
                    }
                    window.focus(&this.native_input_focus);
                    cx.notify();
                })))
                .child(ui::secondary("native-flow-record", "작업 동작을 흐름으로").tooltip(ui::tip("지금 보는 작업에서 에이전트가 브라우저로 한 동작을 flow.js 초안으로 저장해요. 비밀 칸에 넣은 값은 남기지 않아요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.input = Some(ai::Prompt::default());
                        w.typing = true; w.adding_agent = false;
                        w.naming_skill = true;
                        w.naming_role = false;
                        w.naming_flow = true;
                        w.recording_flow = true;
                        w.fetching_skill = false;
                        w.packing = false;
                        w.naming_profile = false;
                        w.searching_skill = false;
                        w.searching_mcp = false;
                        w.adding_market = false;
                        w.flow_input = None;
                        w.error.clear();
                    }
                    window.focus(&this.native_input_focus);
                    cx.notify();
                })))
                .child(ui::secondary("native-skill-fetch", "GitHub에서 가져오기").tooltip(ui::tip("받아서 검사하고 보여 드려요. 확인하기 전에는 아무것도 저장하지 않아요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.input = Some(ai::Prompt::default());
                        w.typing = true; w.adding_agent = false;
                        w.naming_skill = false;
                        w.fetching_skill = true;
                        w.packing = false;
                        w.naming_profile = false;
                        w.searching_skill = false;
                        w.searching_mcp = false;
                        w.adding_market = false;
                        w.flow_input = None;
                        w.error.clear();
                    }
                    window.focus(&this.native_input_focus);
                    cx.notify();
                })))
                .child(ui::secondary("native-skill-search", "찾아보기").tooltip(ui::tip("Pado 추천과, GitHub에서 agent-skills 주제를 단 저장소를 찾아요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.input = Some(ai::Prompt::default());
                        w.typing = true; w.adding_agent = false;
                        w.naming_skill = false;
                        w.fetching_skill = false;
                        w.packing = false;
                        w.naming_profile = false;
                        w.searching_skill = true;
                        w.searching_mcp = false;
                        w.adding_market = false;
                        w.flow_input = None;
                        w.error.clear();
                        w.search_skills("", false);
                    }
                    window.focus(&this.native_input_focus);
                    cx.notify();
                })))
                .child(ui::secondary("native-skill-reload", "다시 읽기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.reload_library();
                    }
                    cx.notify();
                })))
                .child(ui::secondary("native-skill-pack", if packing { "팩 그만두기" } else { "팩으로 내보내기" }).tooltip(ui::tip("고른 절차를 다른 사람이 설치할 수 있는 폴더로 써요: 문서\\Pado\\packs")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.packing = !w.packing;
                        w.pack_picked.clear();
                        w.naming_skill = false;
                        w.fetching_skill = false;
                        w.naming_profile = false;
                        w.searching_skill = false;
                        w.searching_mcp = false;
                        w.adding_market = false;
                        w.flow_input = None;
                        w.error.clear();
                        w.input = w.packing.then(ai::Prompt::default);
                        w.typing = w.packing;
                    }
                    if this.workspace.as_ref().is_some_and(|w| w.packing) {
                        window.focus(&this.native_input_focus);
                    }
                    cx.notify();
                }))))
            .when(packing, |v| v.child(ui::muted(format!("팩에 넣을 절차를 위에서 고르고({}개 골랐어요), 아래에 팩 이름을 적어 Enter를 눌러 주세요. 지금 버전만 들어가고 이전 버전과 출처 표시는 빠져요.", pack_picked.len())).text_size(px(12.))))
            .when_some(flow_run, |v, run| {
                let running = run.done.is_none();
                v.child(ui::card()
                    .gap(px(6.))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(ui::dot(match &run.done { None => p.warn, Some((true, _)) => p.ok, Some((false, _)) => p.err }))
                        .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(format!("흐름 {}{}", run.name, if running { " · 도는 중" } else { "" })))
                        .when(!running, |v| v.child(ui::ghost("native-flow-close", "닫기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.flow_run = None;
                            }
                            cx.notify();
                        })))))
                    .when(running, |v| v.child(ui::muted("작업의 브라우저 창에서 돌아요. 관문이 물으면 \"대화\"의 그 작업에 카드가 떠요: 거기서 답해야 이어가요.").text_size(px(12.))))
                    .children(run.steps.iter().map(|step| div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.fg2)).child(step.clone())))
                    .when_some(run.done.clone(), |v, (ok, said)| v.child(div().text_size(px(12.5)).line_height(px(19.)).text_color(c(if ok { p.ok } else { p.err })).child(said))))
            })
            .when_some(skill_compare, |v, k| {
                let at = k.versions.iter().position(|n| *n == k.version).unwrap_or(0);
                let (older, later) = (at.checked_sub(1).map(|i| k.versions[i]), k.versions.get(at + 1).copied());
                let (name_older, name_later, name_back, version) = (k.name.clone(), k.name.clone(), k.name.clone(), k.version);
                v.child(ui::card()
                    .gap(px(7.))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(format!("{}: 버전 {} → 지금", k.name, k.version)))
                        .child(div().flex_none().text_size(px(11.5)).text_color(c(p.fg3)).child(format!("{}개 가운데 {}번째", k.versions.len(), at + 1))))
                    .child(if k.diff.is_empty() { ui::muted("이 버전과 지금 내용이 같아요.").text_size(px(12.)) } else { diff_block(&k.diff) })
                    .child(div().flex().flex_wrap().items_center().gap(px(6.))
                        .when_some(older, |v, n| v.child(ui::ghost("native-compare-older", "더 이전").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = w.compare_skill(&name_older, Some(n)) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        }))))
                        .when_some(later, |v, n| v.child(ui::ghost("native-compare-later", "더 최근").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = w.compare_skill(&name_later, Some(n)) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        }))))
                        .child(ui::secondary("native-compare-back", "이 버전으로 되돌리기").tooltip(ui::tip("지금 내용은 새 버전으로 남아요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = w.rollback_skill_to(&name_back, version) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        })))
                        .child(ui::ghost("native-compare-close", "닫기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.skill_compare = None;
                            }
                            cx.notify();
                        })))))
            })
            .when(!skill_note.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.ok)).child(skill_note)))
            .child(ui::muted("\"작업 동작을 흐름으로\"는 지금 보는 작업에서 에이전트나 흐름이 브라우저로 한 동작(허락된 것만)을 초안으로 옮겨요.").text_size(px(12.))))
            .when(agents_tab == 3, |v| v
                .child(div().id("native-ext-search").h(px(36.)).flex_none().flex().items_center().gap(px(8.)).px(px(12.)).rounded(px(8.)).border_1().border_color(c(p.line)).bg(c(p.sunken)).text_color(c(p.fg3))
                    .hover(move |s| s.border_color(c(p.line_strong)).text_color(c(p.fg2)))
                    .active(move |s| s.bg(c(p.panel)))
                    .cursor(CursorStyle::PointingHand)
                    .child(ui::icon("search", 14., p.fg3))
                    .child(div().flex_1().min_w(px(0.)).child("MCP · GitHub Skill · 플러그인 검색"))
                    .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            w.input = Some(ai::Prompt::default());
                            w.mcp_needs.clear();
                            w.typing = true; w.adding_agent = false;
                            (w.naming_skill, w.fetching_skill, w.packing, w.naming_profile, w.adding_market) = (false, false, false, false, false);
                            w.searching_skill = true;
                            w.searching_mcp = true;
                            w.flow_input = None;
                            w.error.clear();
                        }
                        window.focus(&this.native_input_focus);
                        cx.notify();
                    })))
                .child(ui::segmented()
                    .child(ui::segment("native-ext-all", "전체", ext_kind == 0).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.ext_kind = 0; } cx.notify(); })))
                    .child(ui::segment("native-ext-mcp", "MCP 레지스트리", ext_kind == 2).tooltip(ui::tip("공식 MCP 레지스트리와 플러그인이 가진 MCP 서버를 봐요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.ext_kind = 2; } cx.notify(); })))
                    .child(ui::segment("native-ext-skill", "GitHub · Skill · 플러그인", ext_kind == 1).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.ext_kind = 1; } cx.notify(); }))))
                .child(ui::card().gap(px(8.))
                    .child(div().flex().items_center().justify_between().gap(px(8.))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child("GitHub · 마켓플레이스 출처"))
                        .child(div().flex().items_center().gap(px(6.))
                            .child(ui::secondary("native-market-read", "출처의 스킬·플러그인 보기").tooltip(ui::tip("등록된 GitHub 출처마다 marketplace.json을 읽어 모두 보여줘요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.search_skills("", true);
                                }
                                cx.notify();
                            })))
                            .child(ui::secondary("native-market-add", "출처 더하기").tooltip(ui::tip("marketplace.json이 있는 GitHub 저장소를 출처로 더해요")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.input = Some(ai::Prompt::default());
                                    w.typing = true; w.adding_agent = false;
                                    (w.naming_skill, w.fetching_skill, w.packing, w.naming_profile, w.searching_skill, w.searching_mcp) = (false, false, false, false, false, false);
                                    w.adding_market = true;
                                    w.flow_input = None;
                                    w.error.clear();
                                }
                                window.focus(&this.native_input_focus);
                                cx.notify();
                            })))))
                    .child(div().flex().flex_wrap().items_center().gap(px(5.))
                        .children(markets.iter().enumerate().map(|(i, repo)| {
                            let gone = repo.clone();
                            div().flex().items_center().gap(px(2.)).pl(px(8.)).rounded(px(999.)).border_1().border_color(c(p.line)).text_size(px(11.5)).text_color(c(p.fg2))
                                .child(repo.clone())
                                .child(ui::icon_button(("native-market-remove", i), "x", 12., false).tooltip(ui::tip("이 출처를 빼요. 가져온 스킬은 그대로예요")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        w.remove_market(&gone);
                                    }
                                    cx.notify();
                                })))
                        })))
                    .child(ui::muted("위 검색창에 키워드나 GitHub 주소를 입력하면 공식 MCP 레지스트리, 마켓플레이스 플러그인, GitHub 저장소를 함께 찾아 검사한 뒤 등록할 수 있어요.").text_size(px(12.))))
                .when(ext_kind != 1, |v| v
                .children(match mcp_search {
                    McpSearch::Idle => None,
                    McpSearch::Loading(text) => Some(ui::card().child(div().flex().items_center().gap(px(8.))
                        .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).child(text))
                        .child(ui::ghost("native-mcp-search-drop", "그만두기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.drop_mcp_search();
                            }
                            cx.notify();
                        }))))),
                    McpSearch::Found(found) => Some(ui::card()
                        .gap(px(9.))
                        .child(div().flex().items_center().gap(px(8.))
                            .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).child(if found.is_empty() { "찾은 MCP 서버가 없어요.".to_string() } else { format!("찾은 MCP 서버 {}개", found.len()) }))
                            .child(ui::ghost("native-mcp-search-drop", "닫기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.drop_mcp_search();
                                }
                                cx.notify();
                            }))))
                        .child(ui::muted("마켓플레이스 플러그인이 가진 서버와 공식 MCP 레지스트리 목록이에요. \"등록 줄 채우기\"를 누르면 아래 칸에 명령이 채워지고, Enter 후 확인 창에서 승인해야 등록돼요.").text_size(px(12.)))
                        .children(found.into_iter().enumerate().map(|(i, offer)| {
                            let (title, about, id) = (offer.title.clone(), offer.about.clone(), [offer.id.clone(), offer.version.clone()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · "));
                            let (line, needs) = (offer.line.clone(), crate::workspace::Workspace::needs_lines(&offer.needs));
                            let why = line.clone().err().unwrap_or_default();
                            div().flex().flex_col().gap(px(3.)).pt(px(7.)).border_t_1().border_color(c(p.line))
                                .child(div().flex().items_center().gap(px(8.))
                                    .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(title))
                                    .when_some(line.ok(), |v, line| v.child(ui::secondary(("native-mcp-offer", i), "등록 줄 채우기").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            let mut input = ai::Prompt::default();
                                            input.replace(None, &line, None, false);
                                            w.input = Some(input);
                                            w.typing = true; w.adding_agent = false;
                                            (w.naming_skill, w.fetching_skill, w.packing, w.naming_profile, w.searching_skill, w.searching_mcp) = (false, false, false, false, false, false);
                                            w.mcp_needs = needs.clone();
                                            w.error.clear();
                                        }
                                        window.focus(&this.native_input_focus);
                                        cx.notify();
                                    })))))
                                .child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(id))
                                .when(!about.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).max_h(px(36.)).overflow_hidden().text_color(c(p.fg2)).child(about)))
                                .when(!why.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.warn)).child(why)))
                        }))),
                }))
                .when(ext_kind != 2 || matches!(skill_stage, SkillStage::Review(_)), |v| v
                .children(match skill_stage {
                    SkillStage::Idle | SkillStage::Done(_) => None,
                    SkillStage::Loading(text) => Some(ui::card()
                        .child(div().flex().items_center().gap(px(8.))
                            .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).child(text))
                            .child(ui::ghost("native-skill-drop", "그만두기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.drop_skill();
                                }
                                cx.notify();
                            }))))),
                    SkillStage::Results(found) => Some(ui::card()
                        .gap(px(9.))
                        .child(div().flex().items_center().gap(px(8.))
                            .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).child(if found.is_empty() { "찾은 Skill · 플러그인이 없어요.".to_string() } else { format!("찾은 Skill · 플러그인 {}개", found.len()) }))
                            .child(ui::ghost("native-skill-drop", "닫기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.drop_skill();
                                }
                                cx.notify();
                            }))))
                        .child(ui::muted("Pado 추천, 마켓플레이스 출처, GitHub agent-skills 저장소예요. 받아서 자동 검사한 뒤 확인해야 저장됩니다.").text_size(px(12.)))
                        .children(found.into_iter().enumerate().map(|(i, hit)| {
                            let about = [hit.from.clone(), hit.stars.map(|n| format!("★ {n}")).unwrap_or_default(), hit.license.clone().unwrap_or_default(), if hit.repo != hit.from { hit.repo.clone() } else { String::new() }].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
                            let (title, text, pick) = (hit.title.clone(), hit.about.clone(), hit.dir.is_some());
                            div().flex().flex_col().gap(px(3.)).pt(px(7.)).border_t_1().border_color(c(p.line))
                                .child(div().flex().items_center().gap(px(8.))
                                    .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(title))
                                    .child(ui::secondary(("native-skill-hit", i), if pick { "받아서 검사" } else { "스킬 보기" }).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            if let Err(e) = w.open_hit(hit.clone()) {
                                                w.error = e;
                                            }
                                        }
                                        cx.notify();
                                    }))))
                                .when(!about.is_empty(), |v| v.child(div().text_size(px(11.5)).text_color(c(p.fg3)).child(about)))
                                .when(!text.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).max_h(px(36.)).overflow_hidden().text_color(c(p.fg2)).child(text)))
                        }))),
                    SkillStage::Choose(found) => {
                        let more = found.len().saturating_sub(30);
                        Some(ui::card()
                            .gap(px(7.))
                            .child(div().flex().items_center().gap(px(8.))
                                .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).child(format!("스킬 {}개를 찾았어요. 어느 것을 볼까요?", found.len())))
                                .child(ui::ghost("native-skill-drop", "그만두기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        w.drop_skill();
                                    }
                                    cx.notify();
                                }))))
                            .children(found.into_iter().take(30).enumerate().map(|(i, f)| {
                                let (name, dir) = (f.name.clone(), f.dir.clone());
                                div().flex().items_center().gap(px(8.))
                                    .child(div().flex_none().text_size(px(12.5)).child(name))
                                    .child(div().flex_1().min_w(px(0.)).text_size(px(11.5)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(dir))
                                    .child(ui::secondary(("native-skill-pick", i), "받아서 검사").on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            w.review_skill(f.clone());
                                        }
                                        cx.notify();
                                    })))
                            }))
                            .when(more > 0, |v| v.child(ui::muted(format!("{more}개가 더 있어요. 스킬 폴더의 주소를 넣으면 바로 그것을 봐요.")).text_size(px(12.)))))
                    }
                    SkillStage::Review(k) => {
                        let size: usize = k.files.iter().map(|(_, b)| b.len()).sum();
                        let danger = k.checks.iter().any(|x| x.level == "danger");
                        let exists = library_names.contains(&k.name);
                        let names: Vec<&str> = k.files.iter().map(|(path, _)| path.as_str()).collect();
                        let listed = if names.len() > 12 { format!("{} 외 {}개", names[..12].join(", "), names.len() - 12) } else { names.join(", ") };
                        let total = k.skill_md.lines().count();
                        let shown: String = k.skill_md.lines().take(200).collect::<Vec<_>>().join("\n").chars().take(12_000).collect();
                        let cut = total > 200 || shown.chars().count() >= 12_000;
                        Some(ui::card()
                            .gap(px(7.))
                            .child(div().flex().items_center().gap(px(8.))
                                .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(format!("가져오기 전에 확인: {}", k.name)))
                                .child(ui::pill(k.license.clone().map_or("라이선스 없음".to_string(), |l| l.chars().take(24).collect()), p.fg2)))
                            .child(ui::muted("자동 검사는 흔한 위험 신호만 찾아요. 아래 내용도 직접 읽어 보세요. 가져오기 전에는 아무것도 저장하지 않아요.").text_size(px(12.)))
                            .when(!k.description.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.fg2)).child(k.description.chars().take(400).collect::<String>())))
                            .child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(format!("{} · 파일 {}개 · {}", k.source, k.files.len(), if size < 1024 { format!("{size}B") } else { format!("{:.1}KB", size as f64 / 1024.) })))
                            .children(k.checks.iter().map(|x| {
                                let color = match x.level.as_str() { "danger" => p.err, "warn" => p.warn, "ok" => p.ok, _ => p.fg3 };
                                div().flex().items_start().gap(px(7.))
                                    .child(div().pt(px(6.)).child(ui::dot(color)))
                                    .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).line_height(px(18.)).text_color(c(if x.level == "danger" { p.err } else { p.fg })).child(x.text.clone()))
                            }))
                            .when(exists, |v| v.child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.warn)).child(if skill_diff.is_empty() { "같은 이름의 절차가 라이브러리에 있고, 내용이 지금과 같아요." } else { "같은 이름의 절차가 라이브러리에 있어요. 가져오면 아래처럼 바뀌고, 지금 내용은 이전 버전으로 남아요." })))
                            .when(exists && !skill_diff.is_empty(), |v| v.child(diff_block(&skill_diff)))
                            .child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(format!("파일: {listed}")))
                            .child(div().px(px(9.)).py(px(7.)).rounded(px(6.)).border_1().border_color(c(p.line)).bg(c(p.raised)).font(font(ui::MONO)).text_size(px(11.)).line_height(px(16.)).text_color(c(p.fg2)).child(shown))
                            .when(cut, |v| v.child(ui::muted(format!("SKILL.md는 모두 {total}줄이에요. 여기에는 앞부분만 보여요.")).text_size(px(12.))))
                            .child(div().flex().items_center().gap(px(6.))
                                .child((if danger { ui::destructive("native-skill-import", "위험 신호가 있지만 가져오기") } else { ui::primary("native-skill-import", "라이브러리로 가져오기") }).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        if let Err(e) = w.import_skill() {
                                            w.error = e;
                                        }
                                    }
                                    cx.notify();
                                })))
                                .child(ui::ghost("native-skill-drop", "그만두기").on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        w.drop_skill();
                                    }
                                    cx.notify();
                                })))))
                    }
                })))
    }
}
