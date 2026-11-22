//! The work board: planning, handing items out, sharing out, checking finished work together, approving and closing.
use crate::i18n;
use super::*;

/// Whether `file` was written since the time last seen in `written`, which then holds the new
/// one. A file not there has not changed.
fn written_since(file: &Path, written: &mut Option<std::time::SystemTime>) -> bool {
    let Ok(now) = std::fs::metadata(file).and_then(|m| m.modified()) else { return false };
    written.replace(now) != Some(now)
}

impl Workspace {
    /// While the board is on screen it is read again when its file was written since: a lead or
    /// a worker changes it over the team MCP (`pado_core::team_mcp`) from a process of its own.
    /// Looked at every two seconds. True when what is shown changed.
    pub fn follow_board(&mut self) -> bool {
        if self.view != View::Board || !self.open || self.board_looked.elapsed() < std::time::Duration::from_secs(2) {
            return false;
        }
        self.board_looked = std::time::Instant::now();
        let Some(root) = self.root.as_ref().map(|r| r.to_string_lossy().to_string()) else { return false };
        let file = pado_core::folders::folder_dir(&self.host.data.join("boards"), &root).join("board.json");
        if !written_since(&file, &mut self.board_written) {
            return false;
        }
        match board::board_load(&*self.host, &self.places, root) {
            Ok(loaded) if loaded.board != self.board => {
                self.board = loaded.board;
                true
            }
            _ => false,
        }
    }
    /// Whether checking the plan asks the code anything: only an item still to do that names
    /// its files does (the size of its range, what in it can't be read, whose declarations it
    /// uses). Without one the board's own rules are the whole check, and no index is built.
    pub fn plan_needs_code(&self) -> bool {
        self.board.items.iter().any(|i| i.status == "todo" && !i.files.is_empty())
    }
    /// The plan as it stands is to be checked again: on its own when the board says nothing the
    /// code is needed for, or the folder's index is already there; otherwise only while the board
    /// is on screen, so opening a big folder never builds an index nobody looks at.
    pub(super) fn follow_plan(&mut self) {
        if self.loading || self.plan_pending {
            return;
        }
        let Some(root) = self.root.clone() else { return };
        let stamp = format!("{}:{}", root.display(), serde_json::to_string(&self.board).unwrap());
        if stamp == self.plan_stamp {
            return;
        }
        if !self.plan_needs_code() || self.index.built(&root) || (self.open && self.view == View::Board) {
            let _ = self.check_plan(None);
        }
    }
    /// One replaceable in-memory report; stale board/root results are discarded.
    pub fn check_plan(&mut self, assign: Option<String>) -> Result<(), String> {
        if self.plan_pending { return Err(i18n::t("work.board.plan_checking").into()); }
        let root = self.root.clone().ok_or(i18n::t("work.tasks.no_folder"))?;
        let board = recast::<_, pado_board::Board>(&self.board)?;
        let stamp = format!("{}:{}", root.display(), serde_json::to_string(&self.board).unwrap());
        if assign.is_none() && !self.plan_needs_code() {
            self.plan_problems = serde_json::to_value(pado_board::plan::check(&board, &Default::default())).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default();
            self.plan_stamp = stamp;
            return Ok(());
        }
        let (index, host) = (self.index.clone(), self.host.clone());
        self.plan_pending = true;
        std::thread::spawn(move || {
            let result = index.with_index(&root, |index| {
                let problems = pado_board::plan::check(&board, &pado_index::board::facts(index, &board));
                let code = assign.as_ref().and_then(|id| board.item(id)).map(|item| pado_index::board::packet(index, &item.files, &format!("{} {}", item.title, item.goal))).unwrap_or_default();
                let stop = assign.as_ref().and_then(|id| plan_stop(&problems, id));
                json!({"problems": problems, "code": code, "stop": stop})
            });
            host.emit("native-plan-check", json!({"stamp":stamp,"assign":assign,"result":result.as_ref().ok(),"error":result.as_ref().err()}));
        });
        Ok(())
    }
    pub fn plan_goal(&mut self, goal: String) -> Result<(), String> {
        if self.planning.is_some() { return Err(i18n::t("work.board.planning").into()); }
        if goal.trim().is_empty() || goal.len() > 8192 { return Err(i18n::t("work.board.goal_size").into()); }
        let root = self.root.clone().ok_or(i18n::t("work.tasks.no_folder"))?;
        let (index, host) = (self.index.clone(), self.host.clone());
        let token = format!("brief-{}", now());
        self.planning = Some(token.clone());
        std::thread::spawn(move || {
            let result = index.with_index(&root, |index| pado_index::board::plan_brief(index, &format!("native-{}", now()), &goal));
            host.emit("native-plan-brief", json!({"root":root,"token":token,"goal":goal,"brief":result.as_ref().ok(),"error":result.as_ref().err()}));
        });
        Ok(())
    }
    pub fn add_contract(&mut self, n: usize) -> Result<(), String> {
        let stamp = self.root.as_ref().map(|root| format!("{}:{}", root.display(), serde_json::to_string(&self.board).unwrap())).unwrap_or_default();
        if stamp != self.plan_stamp { return Err(i18n::t("work.board.board_changed").into()); }
        let problem = self.plan_problems.get(n).ok_or(i18n::t("work.board.check_again"))?;
        let contract = &problem["contract"];
        if contract.is_null() || self.board.items.len() >= 200 { return Err(i18n::t("work.board.contract_full").into()); }
        let ids: Vec<String> = serde_json::from_value(problem["items"].clone()).map_err(|e| e.to_string())?;
        if ids.iter().any(|id| !self.board.items.iter().any(|i| &i.id == id && i.status == "todo")) { return Err(i18n::t("work.board.already_started").into()); }
        let id = format!("contract-{}", now());
        let item = board::Item { id: id.clone(), title: contract["title"].as_str().unwrap_or("").into(), goal: contract["goal"].as_str().unwrap_or("").into(), files: serde_json::from_value(contract["files"].clone()).unwrap_or_default(), tests: true, output: i18n::t("work.board.contract_output").into(), status: "todo".into(), ..Default::default() };
        for other in self.board.items.iter_mut().filter(|i| ids.contains(&i.id)) { other.after.push(id.clone()); }
        self.board.items.insert(0, item);
        self.save_board()
    }
    pub fn decide(&mut self, id: &str) -> Result<(), String> {
        let item = self.board.items.iter_mut().find(|i| i.id == id && i.status == "todo").ok_or(i18n::t("work.board.no_todo"))?;
        item.decision = false;
        self.save_board()
    }
    /// Only after the user approved these ids in the system dialog.
    pub fn clear_done(&mut self, root: &Path, ids: &[String]) -> Result<(), String> {
        if self.root.as_deref() != Some(root) { return Err(i18n::t("work.board.folder_changed").into()); }
        let next = board::without_items(self.board.clone(), ids, true)?;
        let previous = std::mem::replace(&mut self.board, next);
        if let Err(error) = self.save_board() { self.board = previous; return Err(error); }
        self.error.clear();
        self.together = None;
        Ok(())
    }
    pub fn add_board(&mut self, title: String) -> Result<(), String> {
        if self.board.items.len() >= 200 || title.trim().is_empty() {
            return Err(i18n::t("work.board.check_items").into());
        }
        let id = format!("native-{}", now());
        self.board.items.push(board::Item {
            id,
            title: title.chars().take(100).collect(),
            goal: title,
            manual: i18n::t("work.board.manual").into(),
            status: "todo".into(),
            ..Default::default()
        });
        self.save_board()
    }
    /// Sets what an item may touch. Only before it is handed out: the worker was told its range
    /// then, and changing it afterwards would judge the work by a rule it was never given.
    pub fn set_range(&mut self, id: &str, text: &str) -> Result<(), String> {
        let files = parse_range(text)?;
        let root = self.root.clone().ok_or(i18n::t("work.tasks.no_folder"))?;
        // A range that names nothing in the folder would let every change count as outside it.
        if let Some(missing) = files.iter().find(|f| !root.join(f).exists()) {
            return Err(i18n::tr!("work.board.missing_path", missing = missing));
        }
        let item = self.board.items.iter_mut().find(|i| i.id == id).ok_or(i18n::t("work.board.no_item"))?;
        if item.status != "todo" {
            return Err(i18n::t("work.board.range_todo_only").into());
        }
        item.files = files;
        self.save_board()
    }
    /// Keeps the folder's test command. **Called only after the user said yes in the system's own
    /// dialog** (`Editor::settings_submit`); None turns tests off and needs no dialog.
    pub fn set_test_command(&mut self, command: Option<&str>) -> Result<(), String> {
        let root = self.root.as_ref().ok_or(i18n::t("editor.folder.open_first"))?.to_string_lossy().to_string();
        pado_core::testrun::store(&*self.host, &root, command)?;
        self.tests = pado_core::testrun::info(&*self.host, &root);
        Ok(())
    }
    /// Whether an item is done only once the tests pass. Only before it is handed out.
    pub fn toggle_tests(&mut self, id: &str) -> Result<(), String> {
        let item = self.board.items.iter_mut().find(|i| i.id == id).ok_or(i18n::t("work.board.no_item"))?;
        if item.status != "todo" {
            return Err(i18n::t("work.board.todo_only").into());
        }
        item.tests = !item.tests;
        self.save_board()
    }
    pub fn assign(&mut self, id: &str) -> Result<(), String> {
        self.check_plan(Some(id.into()))
    }
    /// Works out who would get which of the board's waiting items if they were handed out now,
    /// as many as can run side by side (`pado_core::dispatch::share`: one item to an agent, no
    /// two that may touch the same files). Nothing starts: the result is shown, and
    /// [`Self::share_start`] starts it when the user says so. Items with a session profile of
    /// their own are left for the user to hand over, and so are those the plan check stops.
    pub fn share_out(&mut self) -> Result<(), String> {
        if self.share_pending || self.plan_pending {
            return Err(i18n::t("work.board.plan_checking_again").into());
        }
        let root = self.root.clone().ok_or(i18n::t("work.tasks.no_folder"))?;
        let board = recast::<_, pado_board::Board>(&self.board)?;
        let stamp = format!("{}:{}", root.display(), serde_json::to_string(&self.board).unwrap());
        // The agent chosen for new tasks comes first: where the record knows no difference, it is
        // the one that gets the work, as it did before work was shared out.
        let mut agents: Vec<String> = self.installed.iter().filter(|(_, ready)| *ready).map(|(id, _)| id.clone()).collect();
        agents.sort_by_key(|id| *id != self.agent);
        let mut failed = self.stopped_on();
        // And the turns the supervisor stopped for running too long.
        if let Ok(state) = pado_core::supervise::load(&*self.host, &root.to_string_lossy()) {
            failed.extend(state.failed);
        }
        // Where an item an agent stopped on was being worked, and the folder as that work found
        // it: what the agent changed before it stopped is still there for whoever takes it next.
        let root_text = root.to_string_lossy().to_string();
        let stopped_at: Vec<(String, String, String)> = self.board.items.iter().filter(|i| i.status == "blocked" && i.stopped == "work").filter_map(|i| {
            let task = self.tasks.iter().find(|t| t["id"] == i.session.as_str())?;
            let snapshot = task["state"]["nativeSnapshot"].as_str()?;
            Some((i.id.clone(), task_place(&*self.host, task, &root_text).ok()?, snapshot.to_string()))
        }).collect();
        // What is being worked on, with the agent that has it.
        let going: Vec<(String, String, Vec<String>)> = self.board.items.iter().filter(|i| i.status == "doing" || i.status == "review").filter_map(|i| {
            let kind = self.tasks.iter().find(|t| t["id"] == i.session.as_str()).and_then(|t| t["agent"]["kind"].as_str())?;
            Some((i.id.clone(), kind.to_string(), i.files.clone()))
        }).collect();
        let record = self.dispatch.clone();
        let (index, host) = (self.index.clone(), self.host.clone());
        self.share_pending = true;
        self.share = None;
        std::thread::spawn(move || {
            let result = index.with_index(&root, |index| -> Result<Value, String> {
                let problems = pado_board::plan::check(&board, &pado_index::board::facts(index, &board));
                // What could start: items waiting with nothing in their way, and items an agent
                // stopped on with an error, which may go to another agent.
                let waiting: Vec<&pado_board::Item> = board.items.iter().filter(|i| (i.status == pado_board::Status::Todo && pado_board::rules::is_ready(i, &board)) || (i.status == pado_board::Status::Blocked && i.stopped == Some(pado_board::Stage::Work))).collect();
                let mut held: Vec<Value> = vec![];
                let mut open = vec![];
                for item in &waiting {
                    if !item.profile.is_empty() {
                        held.push(json!({"id": item.id, "why": i18n::t("work.board.share_held")}));
                    } else if let Some(stop) = plan_stop(&problems, &item.id) {
                        held.push(json!({"id": item.id, "why": stop}));
                    } else {
                        open.push(pado_core::dispatch::Open { id: &item.id, title: &item.title, files: &item.files });
                    }
                }
                let busy: Vec<pado_core::dispatch::Busy> = going.iter().map(|(id, agent, files)| pado_core::dispatch::Busy { id, agent, files }).collect();
                let shared = pado_core::dispatch::share_again(&record, &open, &busy, &agents, &failed)?;
                let given: Vec<Value> = shared.given.iter().filter_map(|(id, agent)| {
                    let item = board.item(id)?;
                    // Files the agent that stopped left changed (the first twenty).
                    let left: Vec<String> = stopped_at.iter().find(|(stopped, _, _)| stopped == id)
                        .and_then(|(_, place, snapshot)| pado_core::checkpoint::diff(&*host, place, snapshot).ok())
                        .map(|changes| changes.into_iter().take(20).map(|change| change.path).collect())
                        .unwrap_or_default();
                    Some(json!({"id": id, "agent": agent, "left": left, "code": pado_index::board::packet(index, &item.files, &format!("{} {}", item.title, item.goal))}))
                }).collect();
                held.extend(shared.held.iter().map(|(id, why)| json!({"id": id, "why": why})));
                Ok(json!({"given": given, "held": held, "waiting": waiting.len()}))
            }).and_then(|inner| inner);
            host.emit("native-share", json!({"stamp": stamp, "result": result.as_ref().ok(), "error": result.as_ref().err()}));
        });
        Ok(())
    }
    /// Who stopped on what: what was seen while this window was open, and for an item still
    /// stopped from before, the agent of the work it was given to.
    pub(super) fn stopped_on(&self) -> Vec<(String, String)> {
        let mut failed = self.share_failed.clone();
        for item in self.board.items.iter().filter(|i| i.status == "blocked" && i.stopped == "work") {
            if let Some(kind) = self.tasks.iter().find(|t| t["id"] == item.session.as_str()).and_then(|t| t["agent"]["kind"].as_str()) {
                if !failed.iter().any(|(id, agent)| *id == item.id && agent == kind) {
                    failed.push((item.id.clone(), kind.to_string()));
                }
            }
        }
        failed
    }
    /// Starts the sharing-out that was shown: each item goes to its agent as if handed over one
    /// by one, with the board's own rules checked again for each. Returns how many started; what
    /// could not start is said in `error` and stays on the board as it was.
    pub fn share_start(&mut self) -> Result<usize, String> {
        let share = self.share.take().ok_or(i18n::t("work.board.share_none"))?;
        let stamp = self.root.as_ref().map(|root| format!("{}:{}", root.display(), serde_json::to_string(&self.board).unwrap())).unwrap_or_default();
        if stamp != share.stamp {
            return Err(i18n::t("work.tasks.share_changed").into());
        }
        let (mut started, mut failed) = (0, vec![]);
        for (id, title, agent, code) in &share.given {
            match self.start_given(id, code, agent) {
                Ok(()) => started += 1,
                Err(error) => failed.push(format!("{title}: {error}")),
            }
        }
        if !failed.is_empty() {
            self.error = failed.join(" · ");
        }
        Ok(started)
    }
    /// Hands one item of a sharing-out to its agent. An item an agent stopped on goes back to
    /// waiting first, as it was before it was handed over; if it cannot start after all it stays
    /// as it was.
    pub(super) fn start_given(&mut self, id: &str, code: &str, agent: &str) -> Result<(), String> {
        let stopped = self.board.items.iter().find(|i| i.id == id && i.status == "blocked").cloned();
        if let Some(item) = self.board.items.iter_mut().find(|i| i.id == id && i.status == "blocked") {
            item.status = "todo".into();
            item.session.clear();
            item.reason.clear();
            item.stopped.clear();
        }
        let started = self.assign_checked(id, code, Some(agent));
        if started.is_err() {
            if let (Some(was), Some(item)) = (stopped, self.board.items.iter_mut().find(|i| i.id == id)) {
                *item = was;
            }
        }
        started
    }
    /// `agent`: the agent to give it to instead of the one chosen for new tasks (a sharing-out
    /// names one for each item); an item's own session profile still comes first.
    pub(super) fn assign_checked(&mut self, id: &str, code: &str, agent: Option<&str>) -> Result<(), String> {
        let b: pado_board::Board =
            serde_json::from_value(serde_json::to_value(&self.board).unwrap())
                .map_err(|e| e.to_string())?;
        let f: pado_board::Flow = serde_json::from_value(serde_json::to_value(&self.flow).unwrap())
            .map_err(|e| e.to_string())?;
        let item = b.item(id).ok_or(i18n::t("work.board.no_item"))?;
        if !item.profile.is_empty() {
            let profile = self.profiles.iter().find(|p| p.id == item.profile).ok_or(i18n::t("work.board.profile_missing"))?;
            native_profile(profile)?;
        }
        // A copy starts at the folder's latest commit. Work the board closed without committing
        // would be missing from the next item's copy, so the board's items go to copies only
        // while it commits what it closes.
        let in_copy = if item.profile.is_empty() { self.copy_new } else { self.profiles.iter().any(|p| p.id == item.profile && p.place == "copy") };
        if in_copy && !self.board.commit {
            return Err(i18n::t("work.board.copy_needs_commit").into());
        }
        if !pado_board::rules::is_ready(item, &b) {
            return Err(i18n::t("work.board.after_first").into());
        }
        if !pado_board::rules::clashes(item, &b).is_empty() {
            return Err(i18n::t("work.board.overlaps").into());
        }
        if f.review_limit > 0
            && b.items
                .iter()
                .filter(|i| i.status == pado_board::Status::Review)
                .count()
                >= f.review_limit as usize
        {
            self.note_hold();
            let _ = self.save_board();
            return Err(i18n::tr!("work.board.review_full", review_limit = f.review_limit));
        }
        // What Pado read of the code beforehand goes with the item, so the worker starts from the
        // right files instead of searching for them: its range's outlines, or with no range the
        // route for the goal's words.
        let prompt = i18n::core_lines(&pado_board::rules::brief(item, &b, &pado_board::rules::Bundle { code, ..Default::default() }, &f));
        let title: String = item.title.chars().take(28).collect();
        self.selected = None;
        let previous = std::mem::replace(&mut self.profile, item.profile.clone());
        // For this one start only: the user's choice for new tasks is put back, and not saved over.
        let chosen = agent.map(|agent| std::mem::replace(&mut self.agent, agent.to_string()));
        let sent = self.send(prompt);
        self.profile = previous;
        if let Some(chosen) = chosen {
            self.agent = chosen;
        }
        sent?;
        // The work is known by what it is for, not by the first words of Pado's own brief.
        if let Some(task) = self.selected.clone().and_then(|id| self.tasks.iter_mut().find(|t| t["id"] == id.as_str())) {
            task["title"] = json!(title);
        }
        let item = self.board.items.iter_mut().find(|i| i.id == id).unwrap();
        item.session = self.selected.clone().unwrap();
        item.status = "doing".into();
        // When it was handed over: what other items did before this is not this one's doing.
        item.updated = now();
        self.save_board()
    }
    /// What to look at first about an item's work, each with the place it points at when it
    /// names one (`pado_board::review::Report::anchor`), and under it what was checked.
    pub fn report(&self, id: &str) -> (Vec<(String, Option<pado_board::review::Anchor>)>, Vec<String>) {
        let Some(item) = self.board.items.iter().find(|i| i.id == id) else { return Default::default() };
        let (Ok(item), Ok(flow)) = (recast::<_, pado_board::Item>(item), recast::<_, pado_board::Flow>(&self.flow)) else { return Default::default() };
        let report = pado_board::review::report(&item, &flow, self.board.commit);
        // Why it waits is already on the card as its reason.
        let look = report.look.iter().enumerate().filter(|(_, (kind, _))| *kind != pado_board::review::Look::Why).map(|(i, (_, text))| (text.clone(), report.anchor(i).cloned())).collect();
        (look, report.rest)
    }
    /// Goes to the place a line of an item's report points at: the work it was done in, its
    /// last turn as one multibuffer, and there the file and line.
    pub fn jump_to(&mut self, id: &str, path: &str, line: u32) -> Result<(), String> {
        self.review_item(id);
        self.open_multibuffer()?;
        let found = self.multibuffer.as_mut().is_some_and(|m| m.jump(path, line));
        if found { Ok(()) } else { Err(i18n::tr!("work.board.not_in_turn", path = path)) }
    }
    /// Goes to the work an item was done in and reads what it changed.
    pub fn review_item(&mut self, id: &str) {
        let Some(session) = self.board.items.iter().find(|i| i.id == id).map(|i| i.session.clone()).filter(|s| !s.is_empty()) else { return };
        self.selected = Some(session);
        self.request_review();
    }
    /// Keeps what happened to a piece of work a task's agent did, for the advice on who to give
    /// work to (`pado_core::dispatch`). Kept on this computer only.
    pub(super) fn note_outcome(&mut self, task_id: &str, title: &str, files: Vec<String>, good: bool, how: &str, bounces: u32, risks: u32) {
        let Some(root) = self.root.as_ref().map(|r| r.to_string_lossy().to_string()) else { return };
        let Some(task) = self.tasks.iter().find(|t| t["id"] == task_id) else { return };
        let agent = task["agent"]["kind"].as_str().unwrap_or("").to_string();
        // The model the task ran on: its profile's, else the one chosen for the agent.
        let model = task["state"]["profile"]["id"].as_str().and_then(|id| self.profiles.iter().find(|p| p.id == id)).and_then(|p| p.options.get("model").cloned()).or_else(|| self.agent_model.get(&agent).cloned()).unwrap_or_default();
        let tokens = &task["state"]["tokens"];
        let role = task["state"]["role"].as_str().unwrap_or("").to_string();
        let outcome = pado_core::dispatch::Outcome { role, at: now(), agent, model, title: title.to_string(), files, good, how: how.to_string(), bounces, seconds: turn_seconds(task), tokens: tokens["input"].as_u64().unwrap_or(0) + tokens["output"].as_u64().unwrap_or(0), risks };
        match pado_core::dispatch::record(&*self.host, &root, outcome.clone()) {
            Ok(()) => {
                // What the agent was seen to use also counts toward its limit, whatever the folder.
                match pado_core::limits::note_use(&*self.host, &outcome.agent, outcome.at, outcome.tokens) {
                    Ok(Some(used)) => self.limit_uses.push(used),
                    Ok(None) => {}
                    Err(error) => self.error = error,
                }
                self.dispatch.push(outcome);
                let extra = self.dispatch.len().saturating_sub(pado_core::dispatch::KEEP);
                self.dispatch.drain(..extra);
            }
            Err(error) => self.error = error,
        }
    }
    /// What the user did with the work of a task given directly (not a board item's, not a
    /// comparison's candidate: those are recorded where they are decided): brought in, or put
    /// back, or thrown away. The plainest signal there is of whether the work was wanted.
    pub(super) fn note_direct(&mut self, task_id: &str, good: bool, how: &str) {
        let Some(task) = self.tasks.iter().find(|t| t["id"] == task_id) else { return };
        if task["compare"]["group"].is_string() || self.board.items.iter().any(|i| i.session == task_id) {
            return;
        }
        let title = task["title"].as_str().unwrap_or("").to_string();
        let checks: Vec<&Value> = task["state"]["items"].as_array().into_iter().flatten().filter(|i| i["kind"] == "check").collect();
        let files: Vec<String> = checks.last().and_then(|check| check["names"].as_array()).into_iter().flatten().filter_map(|n| n.as_str().map(String::from)).collect();
        let risks = checks.iter().flat_map(|check| check["findings"].as_array().into_iter().flatten()).filter(|f| matches!(f["level"].as_str(), Some("danger" | "warn"))).count() as u32;
        self.note_outcome(task_id, &title, files, good, how, 0, risks);
    }
    /// Who the folder's record would give a new task to, when it says enough (no files to go
    /// by: the plain count). The agent as it is called on screen, and good/seen.
    pub fn advice_plain(&self) -> Option<(String, u32, u32)> {
        let candidates: Vec<String> = self.installed.iter().filter(|(_, ready)| *ready).map(|(id, _)| id.clone()).collect();
        pado_core::dispatch::advise(&self.dispatch, "", &[], &candidates).map(|a| (crate::acp::label(&a.agent), a.good, a.seen))
    }
    /// Who the folder's record would give a board item to, when it says enough: the agent as it
    /// is called on screen, and how many of its pieces of work were taken as they came. Advice
    /// only: the user's profile and choice decide.
    pub fn advice_for(&self, id: &str) -> Option<(String, u32, u32)> {
        let item = self.board.items.iter().find(|i| i.id == id && i.status == "todo")?;
        let candidates: Vec<String> = self.installed.iter().filter(|(_, ready)| *ready).map(|(id, _)| id.clone()).collect();
        pado_core::dispatch::advise(&self.dispatch, &item.title, &item.files, &candidates).map(|a| (crate::acp::label(&a.agent), a.good, a.seen))
    }
    /// Keeps the record of a look the user took, the newest two hundred of them.
    pub(super) fn note_review(&mut self, id: &str, sent_back: bool) {
        let Some(item) = self.board.items.iter().find(|i| i.id == id) else { return };
        // The same look, as an outcome of having given this work to that agent.
        let (session, title, files, good, how, bounces, risks) = outcome_of(item, if sent_back { Closed::SentBack } else { Closed::Approved });
        if !session.is_empty() {
            self.note_outcome(&session, &title, files, good, how, bounces, risks);
        }
        let Some(item) = self.board.items.iter().find(|i| i.id == id) else { return };
        let (Ok(item), Ok(flow)) = (recast::<_, pado_board::Item>(item), recast::<_, pado_board::Flow>(&self.flow)) else { return };
        self.board.reviews.push(review_record(&item, &flow, self.board.commit, sent_back, now()));
        let extra = self.board.reviews.len().saturating_sub(pado_board::REVIEW_KEEP);
        self.board.reviews.drain(..extra);
    }
    /// The review queue's limit held new work back: counted, at most once a minute.
    pub(super) fn note_hold(&mut self) {
        let now = now();
        if now.saturating_sub(self.board.holds.last().copied().unwrap_or(0)) < 60_000 {
            return;
        }
        self.board.holds.push(now);
        let extra = self.board.holds.len().saturating_sub(pado_board::REVIEW_KEEP);
        self.board.holds.drain(..extra);
    }
    /// How many items have finished work in the folder that hasn't been committed for them: what a
    /// look at them together is about.
    pub fn finished_together(&self) -> usize {
        self.board.items.iter().filter(|i| (i.status == "review" || i.status == "done") && i.commit.is_empty() && !i.changed.is_empty()).count()
    }
    /// Looks at the finished work together. Each item was checked on its own, with the folder as
    /// it was then; this finds the checks that later work made stale and, with `run_tests`, runs
    /// the confirmed test command once over the folder as it stands now. On another thread.
    pub fn check_together(&mut self, run_tests: bool) {
        let (Some(root), Ok(board)) = (self.root.clone(), recast::<_, pado_board::Board>(&self.board)) else { return };
        if self.checking_together {
            return;
        }
        self.checking_together = true;
        let (host, index) = (self.host.clone(), self.index.clone());
        let mixed = self.board.items.iter().filter(|i| i.status == "doing").count();
        std::thread::spawn(move || {
            let root_text = root.to_string_lossy().to_string();
            let ids: Vec<String> = board.items.iter().filter(|i| matches!(i.status, pado_board::Status::Review | pado_board::Status::Done)).map(|i| i.id.clone()).collect();
            let stale: Vec<Value> = index
                .with_index(&root, |index| ids.iter().filter_map(|id| Some(pado_index::board::stale(index, &board, id)).filter(|said| !said.is_empty()).map(|said| json!({"item": id, "said": said}))).collect())
                .unwrap_or_default();
            let tests = if !run_tests {
                Value::Null
            } else {
                match pado_core::testrun::run(&*host, &root_text) {
                    Ok(run) if run.timed_out => json!({"line": i18n::tr!("work.board.tests_timeout", command = run.command), "failed": true}),
                    Ok(run) if run.success => json!({"line": i18n::tr!("work.board.tests_pass", command = run.command, seconds = run.seconds), "failed": false}),
                    Ok(run) => json!({"line": i18n::tr!("work.board.tests_fail", command = run.command), "failed": true, "output": run.output.chars().rev().take(1500).collect::<String>().chars().rev().collect::<String>()}),
                    Err(error) => json!({"line": error, "failed": true}),
                }
            };
            host.emit("native-together", json!({"root": root_text, "stale": stale, "tests": tests, "mixed": mixed}));
        });
    }
    /// The week's numbers, for the board: None when there is nothing to say yet.
    pub fn tally(&self) -> Option<pado_board::review::Tally> {
        let board = recast::<_, pado_board::Board>(&self.board).ok()?;
        let tally = pado_board::review::tally(&board.reviews, &board.holds, now().saturating_sub(WEEK));
        (tally.reviews > 0 || tally.holds > 0).then_some(tally)
    }
    pub fn approve(&mut self, id: &str) -> Result<(), String> {
        if self.board.items.iter().find(|i| i.id == id).ok_or(i18n::t("work.board.no_item"))?.status != "review" {
            return Err(i18n::t("work.board.review_only").into());
        }
        self.note_review(id, false);
        let item = self.board.items.iter_mut().find(|i| i.id == id).ok_or(i18n::t("work.board.no_item"))?;
        item.status = "done".into();
        item.reason = String::new();
        item.checked = if item.checked.is_empty() { i18n::t("work.board.checked_by_user").into() } else { i18n::tr!("work.board.checked_also_user", checked = item.checked) };
        item.stopped = String::new();
        item.signals.clear();
        item.waiting = 0;
        item.updated = now();
        self.save_board()?;
        if !self.close_done(id) {
            self.hand_next();
        }
        Ok(())
    }
    /// The user looked and it isn't right: back to the session that did it, with what is wrong.
    pub fn send_back(&mut self, id: &str, why: &str) -> Result<(), String> {
        let why = why.trim();
        if why.is_empty() {
            return Err(i18n::t("work.board.return_empty").into());
        }
        let item = self.board.items.iter().find(|i| i.id == id).ok_or(i18n::t("work.board.no_item"))?;
        if item.status != "review" {
            return Err(i18n::t("work.board.return_review_only").into());
        }
        let session = item.session.clone();
        if !self.tasks.iter().any(|t| t["id"] == session.as_str()) {
            return Err(i18n::t("work.board.return_no_task").into());
        }
        if self.busy.contains_key(&session) {
            return Err(i18n::t("work.board.return_busy").into());
        }
        let text = i18n::tr!("work.board.return_text", v = pado_board::rules::tag(id), v2 = why.chars().take(2000).collect::<String>());
        self.note_review(id, true);
        self.selected = Some(session);
        self.send(text)?;
        let item = self.board.items.iter_mut().find(|i| i.id == id).ok_or(i18n::t("work.board.no_item"))?;
        item.status = "doing".into();
        item.reason = String::new();
        item.bounces = 0;
        if item.stopped.is_empty() {
            item.stopped = "manual".into();
        }
        item.waiting = 0;
        item.updated = now();
        self.save_board()
    }
    /// The flow's "다음 일 자동": when an item closes, the next ready one is handed out without
    /// being asked. Not past the review queue's limit, and never an item that clashes with work
    /// in progress. Here the next item gets a session of its own.
    pub(super) fn hand_next(&mut self) {
        // A person paused or halted the board's supervisor: nothing new goes out.
        if !self.flow.auto_next || self.supervisor_holds() {
            return;
        }
        let (Ok(board), Ok(flow)) = (recast::<_, pado_board::Board>(&self.board), recast::<_, pado_board::Flow>(&self.flow)) else { return };
        if pado_board::rules::next_for(&board, None).is_none() {
            return;
        }
        if pado_board::review::queue_full(&board, &flow) {
            self.note_hold();
            self.error = i18n::tr!("work.board.auto_next_held", review_limit = flow.review_limit);
            let _ = self.save_board();
            return;
        }
        // The free places are filled by the same sharing-out the board's button asks for: one
        // item to an agent, nothing that may touch the files of work going on.
        match self.share_out() {
            Ok(()) => self.share_auto = true,
            // One is being worked out already: that one will find this item too.
            Err(_) => {}
        }
    }
    /// Whether the next ready item is handed out when one closes. Turning it on has Pado do more
    /// on its own: `confirmed` says the user has just agreed to that in the system's own dialog.
    pub fn set_auto_next(&mut self, on: bool, confirmed: bool) -> Result<(), String> {
        let root = self.root.as_ref().ok_or(i18n::t("editor.folder.open_first"))?.to_string_lossy().to_string();
        let mut flow = board::board_load(&*self.host, &self.places, root.clone())?.flow;
        flow.auto_next = on;
        let saved = if confirmed { board::board_flow_set(&Confirmed(&*self.host), &self.places, root, flow)? } else { board::board_flow_set(&*self.host, &self.places, root, flow)? };
        self.flow = saved.ok_or(i18n::t("work.board.flow_confirm"))?;
        Ok(())
    }
    /// An item the board closed by its rules, nobody asked: kept as an outcome like one the user
    /// approved ("auto-approved"), so the record isn't only the work someone looked at. Then
    /// what follows its closing (`close_done`).
    pub(super) fn close_item(&mut self, id: &str) -> bool {
        if let Some(item) = self.board.items.iter().find(|i| i.id == id) {
            let (session, title, files, good, how, bounces, risks) = outcome_of(item, Closed::Auto);
            if !session.is_empty() {
                self.note_outcome(&session, &title, files, good, how, bounces, risks);
            }
        }
        self.close_done(id)
    }
    /// What follows an item's closing. Work done in the open folder is committed (when the board
    /// asks for it). Work done in a copy is brought into the folder first, and the rest follows
    /// when that has happened: true then.
    pub(super) fn close_done(&mut self, id: &str) -> bool {
        let session = self.board.items.iter().find(|i| i.id == id).map(|i| i.session.clone()).unwrap_or_default();
        let in_copy = self.tasks.iter().any(|t| t["id"] == session.as_str() && t["worktree"]["state"] == "open");
        if in_copy {
            // With a confirmed test command, the work is first tried with the folder as it stands.
            let tried = if self.tests.command.is_some() { self.try_copy(&session, id) } else { self.bring_copy(&session, Some(id)) };
            match tried {
                Ok(()) => return true,
                Err(error) => self.copy_trouble(id, i18n::tr!("work.board.copy_apply_failed", error = error)),
            }
            return true;
        }
        self.commit_item(id);
        false
    }
    /// Before a closed item's copy comes into the folder: its work is put together with the folder
    /// as it stands in a checkout of its own, and the confirmed tests run there
    /// (`pado_core::trial`). The answer comes back as an event; only work that passes is brought in.
    pub(super) fn try_copy(&mut self, id: &str, item: &str) -> Result<(), String> {
        if self.busy.contains_key(id) {
            return Err(i18n::t("work.tasks.stop_first").into());
        }
        let (root, path, base, _) = self.copy_of(id)?;
        self.patch_copy(id, json!({"state": "trying", "result": null}));
        let (host, id, item) = (self.host.clone(), id.to_string(), item.to_string());
        std::thread::spawn(move || {
            let payload = match pado_core::trial::run(&*host, &root, &path, &base) {
                Ok(trial) => json!({"task": id, "item": item, "trial": trial}),
                Err(error) => json!({"task": id, "item": item, "error": error}),
            };
            host.emit("native-trial", payload);
        });
        Ok(())
    }
    /// What a trial found decides whether the closed item's work comes into the folder.
    pub(super) fn tried_copy(&mut self, p: &Value) {
        let (Some(id), Some(item)) = (p["task"].as_str().map(str::to_string), p["item"].as_str().map(str::to_string)) else { return };
        self.patch_copy(&id, json!({"state": "open"}));
        let trial = &p["trial"];
        let names = |v: &Value| v.as_array().into_iter().flatten().filter_map(Value::as_str).take(20).collect::<Vec<_>>().join(", ");
        let keep = i18n::t("work.board.trial_keep");
        let test = &trial["test"];
        let trouble = if let Some(error) = p["error"].as_str() {
            Some(i18n::tr!("work.board.trial_failed", v = error.chars().take(300).collect::<String>(), keep = keep))
        } else if trial["conflicts"].as_array().is_some_and(|c| !c.is_empty()) {
            Some(i18n::tr!("work.board.trial_conflicts", names = names(&trial["conflicts"]), keep = keep))
        } else if test["timed_out"] == true {
            Some(i18n::tr!("work.board.trial_timeout", v = test["command"].as_str().unwrap_or(""), keep = keep))
        } else if test.is_object() && test["success"] != true {
            let output = test["output"].as_str().unwrap_or("");
            let tail: String = output.chars().rev().take(600).collect::<Vec<_>>().into_iter().rev().collect();
            Some(i18n::tr!("work.board.trial_tests_failed", v = test["command"].as_str().unwrap_or(""), keep = keep, tail = tail))
        } else {
            None
        };
        if let Some(why) = trouble {
            self.copy_trouble(&item, why);
            return;
        }
        if test.is_object() {
            if let Some(i) = self.board.items.iter_mut().find(|i| i.id == item) {
                let line = i18n::tr!("work.board.trial_pass", v = test["seconds"].as_u64().unwrap_or(0));
                i.checked = if i.checked.is_empty() { line } else { format!("{}, {line}", i.checked) };
            }
            if let Err(error) = self.save_board() {
                self.error = error;
            }
        }
        if let Err(error) = self.bring_copy(&id, Some(&item)) {
            self.copy_trouble(&item, i18n::tr!("work.board.copy_apply_failed", error = error));
        }
    }
    /// A closed item whose work could not be brought in whole waits for the user again.
    pub(super) fn copy_trouble(&mut self, id: &str, why: String) {
        if let Some(item) = self.board.items.iter_mut().find(|i| i.id == id) {
            item.status = "review".into();
            item.reason = why;
            item.waiting = now();
            item.updated = now();
        }
        if let Err(error) = self.save_board() {
            self.error = error;
        }
    }
    /// Commits a finished item's own files as one commit, when the folder's board asks for it.
    /// On another thread: a repository's hooks can take a while. The answer comes back as an event.
    pub(super) fn commit_item(&mut self, id: &str) {
        let (Some(root), Some(item)) = (self.root.clone(), self.board.items.iter().find(|i| i.id == id)) else { return };
        // Only files inside the folder; the rest were named by absolute path and aren't the project's.
        let files: Vec<String> = item.changed.iter().filter(|f| !f.starts_with('/') && !f.contains(':')).cloned().collect();
        if !self.board.commit || item.status != "done" || !item.commit.is_empty() || files.is_empty() {
            return;
        }
        let (host, places, id, message) = (self.host.clone(), self.places.clone(), id.to_string(), i18n::tr!("work.board.task_title", title = item.title));
        std::thread::spawn(move || {
            let root_text = root.to_string_lossy().to_string();
            let done = board::board_commit(&*host, &places, root_text.clone(), files, message);
            host.emit("native-committed", match done {
                Ok(commit) => json!({"root": root_text, "item": id, "commit": commit}),
                Err(error) => json!({"root": root_text, "item": id, "error": error}),
            });
        });
    }
    /// Whether a finished item's files are committed for it.
    pub fn set_commit(&mut self, on: bool) -> Result<(), String> {
        self.board.commit = on;
        self.save_board()
    }
    /// Who reads a finished item's diff before it closes: "claude", "codex", or "" for nobody.
    /// Turning it on or changing the reader checks more and needs no asking. Turning it off
    /// checks less: `confirmed` says the user has just agreed to that in the system's own dialog.
    pub fn set_cross_review(&mut self, reviewer: &str, confirmed: bool) -> Result<(), String> {
        let root = self.root.as_ref().ok_or(i18n::t("editor.folder.open_first"))?.to_string_lossy().to_string();
        // From what is stored, not from memory: only this one setting changes, so the dialog the
        // user answered was about everything that is being loosened.
        let mut flow = board::board_load(&*self.host, &self.places, root.clone())?.flow;
        flow.cross_review = reviewer.into();
        let saved = if confirmed { board::board_flow_set(&Confirmed(&*self.host), &self.places, root, flow)? } else { board::board_flow_set(&*self.host, &self.places, root, flow)? };
        self.flow = saved.ok_or(i18n::t("work.board.flow_confirm"))?;
        Ok(())
    }
    pub(super) fn save_board(&self) -> Result<(), String> {
        let root = self
            .root
            .as_ref()
            .ok_or(i18n::t("work.tasks.no_folder"))?
            .to_string_lossy()
            .to_string();
        board::board_save_merging(&*self.host, &self.places, root, self.board.clone()).map(|_| ())
    }
}

/// How an item's work came to an end, for the record of who to give work to.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Closed {
    /// The user looked and took it.
    Approved,
    /// The user looked and sent it back.
    SentBack,
    /// The board's rules closed it without asking.
    Auto,
}

/// What the record keeps of an item's work closed so: (session, title, files, good, how,
/// bounces, risks).
fn outcome_of(item: &board::Item, closed: Closed) -> (String, String, Vec<String>, bool, &'static str, u32, u32) {
    let files = if item.changed.is_empty() { item.files.clone() } else { item.changed.clone() };
    let first = item.bounces == 0;
    let (good, how) = match closed {
        Closed::SentBack => (false, "sent-back"),
        Closed::Approved if first => (true, "approved"),
        Closed::Approved => (false, "approved-after-rework"),
        // Taken as it came only when the board hadn't sent it back first, as for a look.
        Closed::Auto => (first, "auto-approved"),
    };
    (item.session.clone(), item.title.clone(), files, good, how, item.bounces, item.signals.len() as u32)
}

#[cfg(test)]
mod outcome_tests {
    use super::*;

    #[test]
    fn work_the_board_closed_itself_is_kept_as_auto_approved() {
        let item = board::Item { id: "i1".into(), title: "목록 고치기".into(), session: "s1".into(), files: vec!["src".into()], changed: vec!["src/a.ts".into()], signals: vec!["주의: x".into()], ..Default::default() };
        assert_eq!(outcome_of(&item, Closed::Auto), ("s1".into(), "목록 고치기".into(), vec!["src/a.ts".into()], true, "auto-approved", 0, 1));
        assert!(!outcome_of(&board::Item { bounces: 2, ..item.clone() }, Closed::Auto).3);
        assert_eq!((outcome_of(&item, Closed::Approved).4, outcome_of(&item, Closed::SentBack).4), ("approved", "sent-back"));
        // As it goes to the folder's record, and comes back from it.
        let data = std::env::temp_dir().join(format!("pado-w5-outcome-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let host = pado_core::DirHost(data.clone());
        let (_, title, files, good, how, bounces, risks) = outcome_of(&item, Closed::Auto);
        let outcome = pado_core::dispatch::Outcome { at: 1, agent: "codex".into(), title, files, good, how: how.into(), bounces, risks, ..Default::default() };
        pado_core::dispatch::record(&host, "C:/folder", outcome).unwrap();
        let kept = pado_core::dispatch::load(&host, "C:/folder");
        assert_eq!((kept.len(), kept[0].how.as_str(), kept[0].good), (1, "auto-approved", true));
        let _ = std::fs::remove_dir_all(&data);
    }
}

#[cfg(test)]
mod follow_tests {
    use super::*;

    #[test]
    fn a_board_file_written_again_is_seen_once() {
        let dir = std::env::temp_dir().join(format!("pado-w10-follow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("board.json");
        let mut written = None;
        assert!(!written_since(&file, &mut written), "no file yet");
        std::fs::write(&file, "{}").unwrap();
        assert!(written_since(&file, &mut written));
        assert!(!written_since(&file, &mut written), "the same write twice");
        // Another process writes it: a later time than the one seen.
        let later = std::fs::metadata(&file).unwrap().modified().unwrap() + std::time::Duration::from_secs(5);
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(later).unwrap();
        assert!(written_since(&file, &mut written));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Opening a folder checks its plan without building the folder's index when the board asks
    /// nothing of the code, and leaves a check that does for when the board is on screen.
    #[test]
    fn opening_a_folder_builds_no_index_for_a_plan_that_asks_nothing_of_the_code() {
        let root = std::env::temp_dir().join(format!("pado-r6b-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/a.rs"), "pub fn a() {}
").unwrap();
        let mut w = Workspace::new(Some(root.clone())).unwrap();
        // The folder by the full name the workspace keeps: a temp path in the short (8.3) form,
        // as CI runners have, never matches the plan's stamp.
        let root = w.root.clone().unwrap();
        let settle = |w: &mut Workspace| {
            for _ in 0..500 {
                w.poll();
                if !w.loading && !w.plan_pending {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        };
        settle(&mut w);
        let checked = |w: &Workspace| w.plan_stamp == format!("{}:{}", root.display(), serde_json::to_string(&w.board).unwrap());
        w.board.items.clear();
        settle(&mut w);
        assert!(checked(&w) && w.plan_problems.is_empty());
        assert!(!w.index.built(&root), "an empty board built the index");
        // Items without files: the board's own rules answer, still without the index.
        for id in ["x", "y"] {
            w.board.items.push(board::Item { id: id.into(), title: id.into(), status: "todo".into(), ..Default::default() });
        }
        settle(&mut w);
        assert!(checked(&w) && w.plan_problems.iter().any(|p| p["kind"] == "norange"), "{:?}", w.plan_problems);
        assert!(!w.index.built(&root));
        // An item that names its files asks the code: not while the board is off screen.
        w.board.items[0].files = vec!["src/a.rs".into()];
        w.view = View::Tasks;
        settle(&mut w);
        assert!(!checked(&w) && !w.index.built(&root));
        w.open = true;
        w.view = View::Board;
        settle(&mut w);
        assert!(checked(&w) && w.index.built(&root));
        drop(w);
        let _ = std::fs::remove_dir_all(&root);
    }
}
