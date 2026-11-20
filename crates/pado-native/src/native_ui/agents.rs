//! The agents view: agents, skills, MCP servers, flows and profiles, and the lines typed there.
use crate::i18n;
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
                    w.error = i18n::t("agents.add.name_first").into();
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
            let checked = full.split_once('=').map(|(label, command)| pado_core::registry::NewAgent { label: label.trim().to_string(), command: command.trim().to_string() }).ok_or_else(|| i18n::t("agents.add.format").to_string()).and_then(|new| pado_core::registry::check_new(vec![new.clone()], vec![]).map(|(_, _, lines)| (new, lines)));
            let (new, lines) = match checked {
                Ok(found) => found,
                Err(error) => {
                    w.error = error;
                    cx.notify();
                    return true;
                }
            };
            let detail = i18n::tr!("agents.add.detail", v = lines.join("\n"));
            let answer = ui::ask(window, PromptLevel::Warning, i18n::t("agents.add.title"), Some(&detail), &[i18n::t("agents.add.btn"), i18n::t("common.cancel")], cx);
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
            let detail = i18n::tr!("agents.runner.detail", v = pado_core::flows::PLAYWRIGHT_CORE);
            let answer = ui::ask(window, PromptLevel::Info, i18n::t("agents.runner.title"), Some(&detail), &[i18n::t("agents.runner.btn"), i18n::t("common.cancel")], cx);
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
                        i18n::t("agents.profile.name_first").into()
                    } else {
                        i18n::t("agents.profile.agent_first").into()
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
            let lines: Vec<String> = profile.env.iter().map(|v| if v.secret { i18n::tr!("agents.profile.secret_line", name = v.name) } else { format!("{} = {}", v.name, v.value.chars().take(200).collect::<String>()) }).collect();
            let detail = i18n::tr!("agents.profile.env_detail", name = profile.name, agent = profile.agent, v = lines.join("\n"));
            let answer = ui::ask(window, PromptLevel::Warning, i18n::t("agents.profile.env_title"), Some(&detail), &[i18n::t("editor.empty.save"), i18n::t("common.cancel")], cx);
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
                    w.error = i18n::t("agents.pack.name_first").into();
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
                        w.error = i18n::t("agents.flow.name_first").into();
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
                    i18n::t("agents.mcp.name_first").into()
                } else {
                    i18n::t("agents.mcp.command_first").into()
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
        let detail = i18n::tr!("agents.mcp.add_detail", v = lines.join("\n"));
        let answer = ui::ask(window, PromptLevel::Warning, i18n::t("agents.mcp.add_title"), Some(&detail), &[i18n::t("agents.add.btn"), i18n::t("common.cancel")], cx);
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
        let head = if skill { i18n::t("agents.make.skill_head") } else { i18n::t("agents.make.mcp_head") };
        let guide = if skill {
            i18n::tr!("agents.make.skill_guide", v = crate::workspace::DRAFTS)
        } else {
            i18n::t("agents.make.mcp_guide").to_string()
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
                ui::segmented().children([(i18n::t("agents.tab.connections.btn"), 0u8), (i18n::t("agents.tab.profiles.btn"), 1), (i18n::t("agents.tab.extensions.btn"), 2), (i18n::t("agents.tab.store.btn"), 3)].into_iter().map(|(label, which)| {
                    ui::segment(("native-agents-tab", which as usize), label, agents_tab == which).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            w.agents_tab = which;
                        }
                        cx.notify();
                    }))
                })),
            ),
        )
            .when(agents_tab == 0, |v| v.child(ui::muted(i18n::t("agents.connections.intro")))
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
                                (false, true) => i18n::t("agents.status.not_found"),
                                (false, false) => i18n::t("agents.status.install"),
                                (true, true) => i18n::t("agents.status.custom"),
                                (true, false) => i18n::t("agents.status.installed"),
                            }))))
                    .when(on, |v| v.child(ui::pill(i18n::t("tasks.effort.default"), p.fg2)).tooltip(ui::tip(i18n::t("agents.default.tip"))))
                    .when(own, |v| v.child(ui::destructive(("native-agent-drop", i), i18n::t("common.delete.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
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
                .child(ui::secondary("native-agent-add", i18n::t("agents.agent_add.btn")).tooltip(ui::tip(i18n::t("agents.agent_add.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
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
                        .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).line_height(px(19.)).child(if agent_model.is_empty() { i18n::tr!("agents.model.agent_picks", agent_name = agent_name) } else { i18n::tr!("agents.model.chosen", agent_name = agent_name, v = named.unwrap_or_else(|| agent_model.clone())) }))
                        .child(ui::ghost("native-models-read", if models_reading { i18n::t("ui.loading") } else if agent_models.is_empty() { i18n::t("agents.model.read.btn") } else { i18n::t("ui.memory.reload.btn") }).tooltip(ui::tip(i18n::t("agents.model.read.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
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
                        .child(ui::segment("native-model-none", i18n::t("tasks.picker.agent_chooses"), agent_model.is_empty()).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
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
                    .child(ui::muted(i18n::t("agents.model.note")).text_size(px(11.5))))
            })
            .child(ui::muted(i18n::t("agents.login.note")).text_size(px(12.)))
            )
            .when(agents_tab == 1, |v| v.child(ui::section(i18n::t("agents.profiles.section")))
            .child(ui::muted(i18n::t("agents.profiles.intro")).text_size(px(12.)))
            .when(profile_cards.is_empty(), |v| v.child(ui::muted(i18n::t("agents.profiles.empty"))))
            .children(profile_cards.into_iter().zip(next_roles).enumerate().map(|(i, (m, next_role))| {
                let ids: Vec<String> = (0..8).map(|_| m.id.clone()).collect();
                let options: Vec<String> = m.options.iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| format!("{k}={v}")).collect();
                let secrets = m.env.iter().filter(|v| v.secret).count();
                let about = [options.join(", "), if m.env.is_empty() { String::new() } else if secrets > 0 { i18n::tr!("agents.profiles.env_secrets", n = m.env.len(), secrets = secrets) } else { i18n::tr!("agents.profiles.env", n = m.env.len()) }].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
                let using = profile_now == m.id;
                let role_label = if m.role.is_empty() { i18n::t("agents.profiles.role_none").to_string() } else { i18n::tr!("agents.profiles.role", role = m.role) };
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
                        .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child(i18n::t("agents.profiles.mode")))
                        .child(ui::segmented().child(mode(0, "plan-only", i18n::t("agents.profiles.mode_plan_only.btn"), cx)).child(mode(1, "plan", i18n::t("agents.profiles.mode_plan.btn"), cx)).child(mode(2, "quick", i18n::t("agents.profiles.mode_quick.btn"), cx))))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child(i18n::t("agents.profiles.place")))
                        .child(ui::segmented().child(place(3, "folder", i18n::t("tasks.place.folder.btn"), cx)).child(place(4, "copy", i18n::t("tasks.place.copy.btn"), cx))))
                    .child(div().flex().flex_wrap().items_center().gap(px(6.))
                        .child(ui::ghost(("native-profile-role", i), role_label).tooltip(ui::tip(i18n::t("agents.profiles.role.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                let next = next_role.clone();
                                if let Err(e) = w.edit_profile(&role_id, |p| p.role = next) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        })))
                        .child(ui::secondary(("native-profile-use", i), if using { i18n::t("agents.profiles.using.btn") } else { i18n::t("agents.profiles.use.btn") }).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                let next = if w.profile == use_id { String::new() } else { use_id.clone() };
                                w.choose_profile(&next);
                            }
                            cx.notify();
                        }))))
            }))
            .child(div().flex().child(ui::secondary("native-profile-add", i18n::t("agents.profiles.add.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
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
            .child(ui::muted(i18n::t("agents.profiles.add_note")).text_size(px(12.)))
            )
            .when(agents_tab == 2, |v| v
            .child(ui::card().gap(px(8.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(i18n::t("agents.make.title")))
                .child(ui::muted(i18n::t("agents.make.intro")).text_size(px(12.)))
                .child(div().flex().flex_wrap().gap(px(6.))
                    .child(ui::primary("native-make-skill", i18n::t("agents.make.skill.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.ask_to_make(true, window, cx))))
                    .child(ui::secondary("native-make-mcp", i18n::t("agents.make.mcp.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.ask_to_make(false, window, cx))))
                    .child(ui::secondary("native-drafts-read", i18n::t("agents.drafts.read.btn")).tooltip(ui::tip(i18n::t("agents.drafts.read.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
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
                        .child(ui::pill(i18n::t("agents.drafts.pill"), p.fg2))
                        .child(ui::secondary(("native-draft-take", i), i18n::t("dialog.skill_add.btn")).tooltip(ui::tip(i18n::t("agents.drafts.take.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.take_draft_dialog(&name, window, cx)))))
                    .children(d.checks.iter().map(|(level, text)| div().flex().gap(px(6.)).text_size(px(11.5)).line_height(px(17.)).text_color(c(match level.as_str() { "danger" => p.err, "warn" => p.warn, _ => p.fg3 })).child(div().flex_none().child(match level.as_str() { "danger" => i18n::t("dialog.skill_add.level_danger"), "warn" => i18n::t("dialog.skill_add.level_warn"), _ => i18n::t("dialog.skill_add.level_note") })).child(div().flex_1().min_w(px(0.)).child(text.clone()))))
            }))
            .child(ui::section(i18n::t("agents.mcp.section")))
            .child(ui::muted(i18n::t("agents.mcp.intro")).text_size(px(12.)))
            .when(mcp.is_empty(), |v| v.child(ui::muted(i18n::t("agents.mcp.empty"))))
            .children(mcp.into_iter().enumerate().map(|(i, m)| {
                let (toggle, was_on, gone) = (m.id.clone(), m.enabled, m.id.clone());
                ui::card()
                    .flex_row()
                    .items_center()
                    .gap(px(9.))
                    .child(ui::dot(if m.enabled { p.ok } else { p.fg4 }))
                    .child(div().flex_1().min_w(px(0.)).flex().flex_col()
                        .child(div().font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(m.name.clone()))
                        .child(div().font(font(ui::MONO)).text_size(px(11.5)).text_color(c(p.fg3)).whitespace_nowrap().overflow_hidden().text_ellipsis().child(if m.secrets.is_empty() { m.summary() } else { i18n::tr!("agents.mcp.summary_secrets", summary = m.summary(), n = m.secrets.len()) })))
                    .child(ui::switch(("native-mcp-switch", i), m.enabled).tooltip(ui::tip(if m.enabled { i18n::t("agents.mcp.on.tip") } else { i18n::t("agents.mcp.off.tip") })).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        if let Some(w) = this.workspace.as_mut() {
                            if let Err(e) = w.set_mcp(&toggle, !was_on) {
                                w.error = e;
                            }
                        }
                        cx.notify();
                    })))
                    .child(ui::icon_button(("native-mcp-remove", i), "x", 14., false).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.remove_mcp_dialog(&gone, window, cx))))
            }))
            .child(div().flex().flex_wrap().gap(px(6.)).child(ui::secondary("native-mcp-add", i18n::t("agents.mcp.add.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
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
            .child(ui::secondary("native-mcp-updates", i18n::t("agents.updates.btn")).tooltip(ui::tip(i18n::t("agents.mcp.updates.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                if let Some(w) = this.workspace.as_mut() {
                    w.check_mcp_updates();
                }
                cx.notify();
            })))
            .child(ui::secondary("native-mcp-search", i18n::t("agents.mcp.search.btn")).tooltip(ui::tip(i18n::t("agents.mcp.search.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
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
                McpUpdates::Checking => Some(ui::card().child(div().text_size(px(12.5)).child(i18n::t("agents.mcp.checking")))),
                McpUpdates::Found(list, note) => Some(ui::card()
                    .gap(px(7.))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).line_height(px(19.)).child(note))
                        .child(ui::secondary("native-mcp-updates-close", i18n::t("tasks.picker.keys.close")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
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
                            .child(ui::secondary(("native-mcp-update", i), i18n::t("agents.mcp.update.btn")).tooltip(ui::tip(i18n::t("agents.mcp.update.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.mcp_update_dialog(&id, &to, window, cx))))
                    }))),
            })
            .when(!mcp_needs.is_empty(), |v| v.child(ui::card().gap(px(5.)).border_color(c(p.warn_line))
                .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).child(i18n::t("agents.mcp.needs")))
                .children(mcp_needs.into_iter().map(|line| div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.fg2)).child(line)))))
            .child(ui::muted(i18n::t("agents.mcp.note")).text_size(px(12.)))
            .child(ui::section(i18n::t("agents.library.section")))
            .child(ui::muted(i18n::t("agents.library.intro")).text_size(px(12.)))
            .when(library.is_empty(), |v| v.child(ui::muted(i18n::t("agents.library.empty"))))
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
                        .child(ui::pill(match m.kind.as_str() { "role" => i18n::t("tasks.picker.role.tab"), "flow" => i18n::t("agents.library.kind.flow"), _ => i18n::t("agents.library.kind.skill") }, p.fg2))
                        .when(m.versions > 0, |v| v.child(div().flex_none().text_size(px(11.5)).text_color(c(p.fg3)).child(i18n::tr!("agents.library.versions", versions = m.versions)))))
                    .when(!m.description.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.fg2)).max_h(px(36.)).overflow_hidden().child(m.description.chars().take(300).collect::<String>())))
                    .when_some(m.source.clone(), |v, source| v.child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(i18n::tr!("agents.library.source", source = source))))
                    .when(m.changed_outside, |v| v.child(div().text_size(px(12.)).text_color(c(p.warn)).child(i18n::t("agents.library.outside"))))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child(i18n::t("agents.library.export")))
                        .child(ui::segmented()
                            .child(ui::segment(("native-skill-off", i), i18n::t("common.off.btn"), !m.exported).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.export_skill(&off, false, window, cx))))
                            .child(ui::segment(("native-skill-on", i), i18n::t("common.on.btn"), m.exported).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.export_skill(&on, true, window, cx))))))
                    .when(packing, |v| v.child(div().flex().items_center().gap(px(8.))
                        .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).text_color(c(p.fg2)).child(i18n::t("agents.library.pack")))
                        .child(ui::segmented()
                            .child(ui::segment(("native-pack-out", i), i18n::t("settings.ai.remove.btn"), !picked).on_mouse_down(MouseButton::Left, cx.listener({
                                let pick = pick.clone();
                                move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        w.pack_picked.retain(|n| *n != pick);
                                    }
                                    cx.notify();
                                }
                            })))
                            .child(ui::segment(("native-pack-in", i), i18n::t("agents.library.pack_in.btn"), picked).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    if !w.pack_picked.contains(&pick) {
                                        w.pack_picked.push(pick.clone());
                                    }
                                }
                                cx.notify();
                            }))))))
                    .child(div().flex().flex_wrap().items_center().gap(px(6.))
                        .child(ui::ghost(("native-skill-open", i), i18n::t("common.open.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                            if let Some(path) = open.clone() {
                                this.load(path, cx);
                                window.focus(&this.focus);
                            }
                            cx.notify();
                        })))
                        .when(m.versions > 0, |v| v.child(ui::ghost(("native-skill-back", i), i18n::t("agents.library.back.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = w.rollback_skill(&back) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        }))))
                        .when(flow, |v| v
                            .child(ui::ghost(("native-flow-open", i), i18n::t("agents.library.flow_open.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
                                if let Some(path) = script.clone() {
                                    this.load(path, cx);
                                    window.focus(&this.focus);
                                }
                                cx.notify();
                            })))
                            .child(ui::secondary(("native-flow-run", i), i18n::t("agents.library.flow_run.btn")).tooltip(ui::tip(i18n::t("agents.library.flow_run.tip"))).on_mouse_down(MouseButton::Left, cx.listener({ let runs = runs.clone(); move |this, _, window, cx| {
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
                            .child(ui::ghost(("native-flow-run-light", i), i18n::t("agents.library.flow_light.btn")).tooltip(ui::tip(i18n::t("agents.library.flow_light.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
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
                        .when(m.versions > 0, |v| v.child(ui::ghost(("native-skill-versus", i), i18n::t("agents.library.versus.btn")).tooltip(ui::tip(i18n::t("agents.library.versus.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = w.compare_skill(&versus, None) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        }))))
                        .when(from_outside, |v| v.child(ui::ghost(("native-skill-newer", i), i18n::t("agents.updates.btn")).tooltip(ui::tip(i18n::t("agents.library.newer.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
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
                .child(ui::secondary("native-skill-add", i18n::t("agents.library.skill_add.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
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
                .child(ui::secondary("native-role-add", i18n::t("agents.library.role_add.btn")).tooltip(ui::tip(i18n::t("agents.library.role_add.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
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
                .child(ui::secondary("native-flow-add", i18n::t("agents.library.flow_add.btn")).tooltip(ui::tip(i18n::t("agents.library.flow_add.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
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
                .child(ui::secondary("native-flow-record", i18n::t("agents.library.record.btn")).tooltip(ui::tip(i18n::t("agents.library.record.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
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
                .child(ui::secondary("native-skill-fetch", i18n::t("agents.library.fetch.btn")).tooltip(ui::tip(i18n::t("agents.library.fetch.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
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
                .child(ui::secondary("native-skill-search", i18n::t("agents.library.search.btn")).tooltip(ui::tip(i18n::t("agents.library.search.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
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
                .child(ui::secondary("native-skill-reload", i18n::t("ui.memory.reload.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    if let Some(w) = this.workspace.as_mut() {
                        w.reload_library();
                    }
                    cx.notify();
                })))
                .child(ui::secondary("native-skill-pack", if packing { i18n::t("agents.library.pack_stop.btn") } else { i18n::t("agents.library.pack.btn") }).tooltip(ui::tip(i18n::t("agents.library.pack.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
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
            .when(packing, |v| v.child(ui::muted(i18n::tr!("agents.library.packing", n = pack_picked.len())).text_size(px(12.))))
            .when_some(flow_run, |v, run| {
                let running = run.done.is_none();
                v.child(ui::card()
                    .gap(px(6.))
                    .child(div().flex().items_center().gap(px(8.))
                        .child(ui::dot(match &run.done { None => p.warn, Some((true, _)) => p.ok, Some((false, _)) => p.err }))
                        .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(i18n::tr!("agents.flow.run_title", name = run.name, v = if running { i18n::t("agents.flow.running") } else { "" })))
                        .when(!running, |v| v.child(ui::ghost("native-flow-close", i18n::t("tasks.picker.keys.close")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.flow_run = None;
                            }
                            cx.notify();
                        })))))
                    .when(running, |v| v.child(ui::muted(i18n::t("agents.flow.running_note")).text_size(px(12.))))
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
                        .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(i18n::tr!("agents.compare.title", name = k.name, version = k.version)))
                        .child(div().flex_none().text_size(px(11.5)).text_color(c(p.fg3)).child(i18n::tr!("agents.compare.position", n = k.versions.len(), v = at + 1))))
                    .child(if k.diff.is_empty() { ui::muted(i18n::t("agents.compare.same")).text_size(px(12.)) } else { diff_block(&k.diff) })
                    .child(div().flex().flex_wrap().items_center().gap(px(6.))
                        .when_some(older, |v, n| v.child(ui::ghost("native-compare-older", i18n::t("agents.compare.older.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = w.compare_skill(&name_older, Some(n)) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        }))))
                        .when_some(later, |v, n| v.child(ui::ghost("native-compare-later", i18n::t("agents.compare.later.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = w.compare_skill(&name_later, Some(n)) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        }))))
                        .child(ui::secondary("native-compare-back", i18n::t("agents.compare.back.btn")).tooltip(ui::tip(i18n::t("agents.compare.back.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                if let Err(e) = w.rollback_skill_to(&name_back, version) {
                                    w.error = e;
                                }
                            }
                            cx.notify();
                        })))
                        .child(ui::ghost("native-compare-close", i18n::t("tasks.picker.keys.close")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.skill_compare = None;
                            }
                            cx.notify();
                        })))))
            })
            .when(!skill_note.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.ok)).child(skill_note)))
            .child(ui::muted(i18n::t("agents.record.note")).text_size(px(12.))))
            .when(agents_tab == 3, |v| v
                .child(div().id("native-ext-search").h(px(36.)).flex_none().flex().items_center().gap(px(8.)).px(px(12.)).rounded(px(8.)).border_1().border_color(c(p.line)).bg(c(p.sunken)).text_color(c(p.fg3))
                    .hover(move |s| s.border_color(c(p.line_strong)).text_color(c(p.fg2)))
                    .active(move |s| s.bg(c(p.panel)))
                    .cursor(CursorStyle::PointingHand)
                    .child(ui::icon("search", 14., p.fg3))
                    .child(div().flex_1().min_w(px(0.)).child(i18n::t("agents.store.title")))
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
                    .child(ui::segment("native-ext-all", i18n::t("agents.store.all.btn"), ext_kind == 0).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.ext_kind = 0; } cx.notify(); })))
                    .child(ui::segment("native-ext-mcp", i18n::t("agents.store.mcp.btn"), ext_kind == 2).tooltip(ui::tip(i18n::t("agents.store.mcp.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.ext_kind = 2; } cx.notify(); })))
                    .child(ui::segment("native-ext-skill", i18n::t("agents.store.skill.btn"), ext_kind == 1).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| { if let Some(w) = this.workspace.as_mut() { w.ext_kind = 1; } cx.notify(); }))))
                .child(ui::card().gap(px(8.))
                    .child(div().flex().items_center().justify_between().gap(px(8.))
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(i18n::t("agents.store.sources")))
                        .child(div().flex().items_center().gap(px(6.))
                            .child(ui::secondary("native-market-read", i18n::t("agents.store.market_read.btn")).tooltip(ui::tip(i18n::t("agents.store.market_read.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.search_skills("", true);
                                }
                                cx.notify();
                            })))
                            .child(ui::secondary("native-market-add", i18n::t("agents.store.market_add.btn")).tooltip(ui::tip(i18n::t("agents.store.market_add.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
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
                                .child(ui::icon_button(("native-market-remove", i), "x", 12., false).tooltip(ui::tip(i18n::t("agents.store.market_remove.tip"))).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        w.remove_market(&gone);
                                    }
                                    cx.notify();
                                })))
                        })))
                    .child(ui::muted(i18n::t("agents.store.intro")).text_size(px(12.))))
                .when(ext_kind != 1, |v| v
                .children(match mcp_search {
                    McpSearch::Idle => None,
                    McpSearch::Loading(text) => Some(ui::card().child(div().flex().items_center().gap(px(8.))
                        .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).child(text))
                        .child(ui::ghost("native-mcp-search-drop", i18n::t("board.share.drop.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            if let Some(w) = this.workspace.as_mut() {
                                w.drop_mcp_search();
                            }
                            cx.notify();
                        }))))),
                    McpSearch::Found(found) => Some(ui::card()
                        .gap(px(9.))
                        .child(div().flex().items_center().gap(px(8.))
                            .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).child(if found.is_empty() { i18n::t("agents.store.mcp_none").to_string() } else { i18n::tr!("agents.store.mcp_found", n = found.len()) }))
                            .child(ui::ghost("native-mcp-search-drop", i18n::t("tasks.picker.keys.close")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.drop_mcp_search();
                                }
                                cx.notify();
                            }))))
                        .child(ui::muted(i18n::t("agents.store.mcp_note")).text_size(px(12.)))
                        .children(found.into_iter().enumerate().map(|(i, offer)| {
                            let (title, about, id) = (offer.title.clone(), offer.about.clone(), [offer.id.clone(), offer.version.clone()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · "));
                            let (line, needs) = (offer.line.clone(), crate::workspace::Workspace::needs_lines(&offer.needs));
                            let why = line.clone().err().unwrap_or_default();
                            div().flex().flex_col().gap(px(3.)).pt(px(7.)).border_t_1().border_color(c(p.line))
                                .child(div().flex().items_center().gap(px(8.))
                                    .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(title))
                                    .when_some(line.ok(), |v, line| v.child(ui::secondary(("native-mcp-offer", i), i18n::t("agents.store.mcp_offer.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| {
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
                            .child(ui::ghost("native-skill-drop", i18n::t("board.share.drop.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.drop_skill();
                                }
                                cx.notify();
                            }))))),
                    SkillStage::Results(found) => Some(ui::card()
                        .gap(px(9.))
                        .child(div().flex().items_center().gap(px(8.))
                            .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).child(if found.is_empty() { i18n::t("agents.store.skill_none").to_string() } else { i18n::tr!("agents.store.skill_found", n = found.len()) }))
                            .child(ui::ghost("native-skill-drop", i18n::t("tasks.picker.keys.close")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                if let Some(w) = this.workspace.as_mut() {
                                    w.drop_skill();
                                }
                                cx.notify();
                            }))))
                        .child(ui::muted(i18n::t("agents.store.skill_note")).text_size(px(12.)))
                        .children(found.into_iter().enumerate().map(|(i, hit)| {
                            let about = [hit.from.clone(), hit.stars.map(|n| format!("★ {n}")).unwrap_or_default(), hit.license.clone().unwrap_or_default(), if hit.repo != hit.from { hit.repo.clone() } else { String::new() }].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
                            let (title, text, pick) = (hit.title.clone(), hit.about.clone(), hit.dir.is_some());
                            div().flex().flex_col().gap(px(3.)).pt(px(7.)).border_t_1().border_color(c(p.line))
                                .child(div().flex().items_center().gap(px(8.))
                                    .child(div().flex_1().min_w(px(0.)).text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(title))
                                    .child(ui::secondary(("native-skill-hit", i), if pick { i18n::t("agents.store.fetch_check.btn") } else { i18n::t("agents.store.see_skill.btn") }).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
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
                                .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).child(i18n::tr!("agents.store.pick", n = found.len())))
                                .child(ui::ghost("native-skill-drop", i18n::t("board.share.drop.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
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
                                    .child(ui::secondary(("native-skill-pick", i), i18n::t("agents.store.fetch_check.btn")).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                                        if let Some(w) = this.workspace.as_mut() {
                                            w.review_skill(f.clone());
                                        }
                                        cx.notify();
                                    })))
                            }))
                            .when(more > 0, |v| v.child(ui::muted(i18n::tr!("agents.store.more", more = more)).text_size(px(12.)))))
                    }
                    SkillStage::Review(k) => {
                        let size: usize = k.files.iter().map(|(_, b)| b.len()).sum();
                        let danger = k.checks.iter().any(|x| x.level == "danger");
                        let exists = library_names.contains(&k.name);
                        let names: Vec<&str> = k.files.iter().map(|(path, _)| path.as_str()).collect();
                        let listed = if names.len() > 12 { i18n::tr!("agents.store.listed_more", v = names[..12].join(", "), v2 = names.len() - 12) } else { names.join(", ") };
                        let total = k.skill_md.lines().count();
                        let shown: String = k.skill_md.lines().take(200).collect::<Vec<_>>().join("\n").chars().take(12_000).collect();
                        let cut = total > 200 || shown.chars().count() >= 12_000;
                        Some(ui::card()
                            .gap(px(7.))
                            .child(div().flex().items_center().gap(px(8.))
                                .child(div().flex_1().min_w(px(0.)).font_weight(FontWeight::SEMIBOLD).whitespace_nowrap().overflow_hidden().text_ellipsis().child(i18n::tr!("agents.import.title", name = k.name)))
                                .child(ui::pill(k.license.clone().map_or(i18n::t("agents.import.no_license").to_string(), |l| l.chars().take(24).collect()), p.fg2)))
                            .child(ui::muted(i18n::t("agents.import.note")).text_size(px(12.)))
                            .when(!k.description.is_empty(), |v| v.child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.fg2)).child(k.description.chars().take(400).collect::<String>())))
                            .child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(i18n::tr!("agents.import.source", source = k.source, n = k.files.len(), v = if size < 1024 { format!("{size}B") } else { format!("{:.1}KB", size as f64 / 1024.) })))
                            .children(k.checks.iter().map(|x| {
                                let color = match x.level.as_str() { "danger" => p.err, "warn" => p.warn, "ok" => p.ok, _ => p.fg3 };
                                div().flex().items_start().gap(px(7.))
                                    .child(div().pt(px(6.)).child(ui::dot(color)))
                                    .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).line_height(px(18.)).text_color(c(if x.level == "danger" { p.err } else { p.fg })).child(x.text.clone()))
                            }))
                            .when(exists, |v| v.child(div().text_size(px(12.)).line_height(px(18.)).text_color(c(p.warn)).child(if skill_diff.is_empty() { i18n::t("agents.import.same") } else { i18n::t("agents.import.differs") })))
                            .when(exists && !skill_diff.is_empty(), |v| v.child(diff_block(&skill_diff)))
                            .child(div().text_size(px(11.5)).line_height(px(17.)).text_color(c(p.fg3)).child(i18n::tr!("agents.import.files", listed = listed)))
                            .child(div().px(px(9.)).py(px(7.)).rounded(px(6.)).border_1().border_color(c(p.line)).bg(c(p.raised)).font(font(ui::MONO)).text_size(px(11.)).line_height(px(16.)).text_color(c(p.fg2)).child(shown))
                            .when(cut, |v| v.child(ui::muted(i18n::tr!("agents.import.cut", total = total)).text_size(px(12.))))
                            .child(div().flex().items_center().gap(px(6.))
                                .child((if danger { ui::destructive("native-skill-import", i18n::t("agents.import.danger.btn")) } else { ui::primary("native-skill-import", i18n::t("agents.import.btn")) }).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        if let Err(e) = w.import_skill() {
                                            w.error = e;
                                        }
                                    }
                                    cx.notify();
                                })))
                                .child(ui::ghost("native-skill-drop", i18n::t("board.share.drop.btn")).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                                    if let Some(w) = this.workspace.as_mut() {
                                        w.drop_skill();
                                    }
                                    cx.notify();
                                })))))
                    }
                })))
    }
}
