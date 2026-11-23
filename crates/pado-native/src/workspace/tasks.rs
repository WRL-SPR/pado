//! Tasks: sending to agents, sessions and their queues, task copies, comparisons, the gate's questions, and what comes back from running work (`poll`).
use crate::i18n;
use super::*;

/// The setting that puts the user's recent work before a message (`pado_core::activity`); on
/// unless the user turns it off.
pub(super) const RECENT_CONTEXT_KEY: &str = "pado.agent.recentContext";

/// The files an agent's line says it read (Claude's Read, Grep and the like), as it named them.
fn read_paths(message: &Value) -> Vec<String> {
    if message["type"] != "assistant" {
        return vec![];
    }
    message["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["type"] == "tool_use" && matches!(b["name"].as_str(), Some("Read" | "NotebookRead" | "Grep" | "Glob" | "Edit" | "MultiEdit" | "Write")))
        .filter_map(|b| ["file_path", "notebook_path", "path"].into_iter().find_map(|k| b["input"][k].as_str()))
        .take(20)
        .map(String::from)
        .collect()
}

/// The files an agent's line says it wrote (Claude's Edit and Write, Codex's file changes), as
/// it named them: what its turn's check is about when another task shares the folder (`turnfiles`).
pub(super) fn wrote_paths(message: &Value) -> Vec<String> {
    if message["type"] == "assistant" {
        return message["message"]["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|b| b["type"] == "tool_use" && matches!(b["name"].as_str(), Some("Edit" | "MultiEdit" | "Write" | "NotebookEdit")))
            .filter_map(|b| ["file_path", "notebook_path"].into_iter().find_map(|k| b["input"][k].as_str()))
            .take(20)
            .map(String::from)
            .collect();
    }
    if matches!(message["type"].as_str(), Some("item.started" | "item.completed")) && message["item"]["type"] == "file_change" {
        return message["item"]["changes"].as_array().into_iter().flatten().filter_map(|c| c["path"].as_str()).take(50).map(String::from).collect();
    }
    vec![]
}

/// A path an agent named, as the open folder's files are named in `filenotify`: relative, with
/// forward slashes. None for one outside the folder.
pub(super) fn in_folder(root: &Path, path: &str) -> Option<String> {
    let p = Path::new(path);
    let rel = if p.is_absolute() { p.strip_prefix(root).ok()?.to_path_buf() } else { p.to_path_buf() };
    let rel = rel.to_string_lossy().replace('\\', "/");
    (!rel.is_empty() && !rel.starts_with("../")).then_some(rel)
}

impl Workspace {
    /// The user's recent work as it would go before a message now; "" when off or when there is
    /// nothing to tell.
    pub fn recent_block(&self) -> String {
        if !self.recent_context {
            return String::new();
        }
        let (place, errors) = match &self.place {
            Some((place, errors)) => (Some(place), errors.as_slice()),
            None => (None, &[][..]),
        };
        i18n::core_lines(&pado_core::activity::build_context_block(&self.activity, now(), place, errors))
    }
    /// Turns the recent-work block on or off, and keeps the choice.
    pub fn set_recent_context(&mut self, on: bool) {
        self.recent_context = on;
        if let Err(error) = crate::theme::put_setting(&self.host.data, RECENT_CONTEXT_KEY, json!(on)) {
            self.error = error;
        }
    }
    /// The ports of task `id`'s space, opening the space when it isn't yet: a task with its own
    /// copy gets ports of its own, for its agent and its terminals. Empty for any other task.
    pub fn space_env(&self, id: &str) -> Vec<(String, String)> {
        let Some(task) = self.tasks.iter().find(|t| t["id"] == id) else { return vec![] };
        if !matches!(task["worktree"]["state"].as_str(), Some("new" | "open")) {
            return vec![];
        }
        let Some(root) = self.root.as_ref().map(|r| r.to_string_lossy().to_string()) else { return vec![] };
        let cwd = task["agent"]["cwd"].as_str().filter(|c| Path::new(c).is_dir()).unwrap_or(&root).to_string();
        let copy = task["worktree"]["path"].as_str().filter(|_| task["worktree"]["state"] == "open").map(String::from);
        if pado_core::space::open(&*self.host, &self.places, &self.spaces, id.to_string(), cwd, copy).is_err() {
            return vec![];
        }
        pado_core::space::env(&self.spaces, id)
    }
    /// Task `id` is closing: its terminals and agents end with it, and its ports are free again.
    fn close_space(&mut self, id: &str) {
        let state = self.state.clone();
        let mut ending = vec![];
        pado_core::space::close(&self.spaces, id, &mut |process, terminal| {
            if terminal {
                ending.push(process.to_string());
            } else {
                agent::kill(&state, process);
            }
        });
        self.terminals_closing.extend(ending);
        self.files.forget(id);
    }
    pub fn send(&mut self, prompt: String) -> Result<(), String> {
        if self.selected.is_none() && self.compare_picks.len() >= 2 {
            return self.start_compare(prompt);
        }
        self.send_bounded(prompt, 16000, true)
    }
    /// Picks or unpicks an agent for the next comparison (up to [`MAX_CANDIDATES`]).
    pub fn toggle_compare(&mut self, kind: &str) {
        if let Some(at) = self.compare_picks.iter().position(|k| k == kind) {
            self.compare_picks.remove(at);
        } else if self.compare_picks.len() < MAX_CANDIDATES && self.installed.iter().any(|(id, ready)| id == kind && *ready) {
            self.compare_picks.push(kind.to_string());
        }
    }
    /// Gives the same request to each picked agent as a new task in a copy of its own, so their
    /// results can be put side by side and one brought into the folder. No profile is applied.
    pub(super) fn start_compare(&mut self, prompt: String) -> Result<(), String> {
        if !self.copy_ok {
            return Err(i18n::t("work.tasks.compare.needs_git").into());
        }
        if !self.writable {
            return Err(i18n::t("work.tasks.compare.needs_write").into());
        }
        let picks: Vec<String> = self.compare_picks.iter().filter(|kind| self.installed.iter().any(|(id, ready)| id == *kind && *ready)).cloned().collect();
        if picks.len() < 2 {
            return Err(i18n::t("work.tasks.compare.two").into());
        }
        if self.tasks.len() + picks.len() > 200 {
            return Err(i18n::t("work.tasks.too_many").into());
        }
        let group = format!("cmp-{:x}", now());
        let (agent, profile, copy_new) = (self.agent.clone(), std::mem::take(&mut self.profile), self.copy_new);
        self.copy_new = true;
        self.compare_group = Some(group);
        let mut started: Vec<String> = vec![];
        let mut trouble = None;
        for kind in picks {
            self.agent = kind;
            self.selected = None;
            match self.send_bounded(prompt.clone(), 16000, true) {
                Ok(()) => started.extend(self.selected.clone()),
                Err(error) => {
                    trouble = Some(error);
                    break;
                }
            }
            // Task ids are made from the clock.
            std::thread::sleep(std::time::Duration::from_millis(3));
        }
        (self.agent, self.profile, self.copy_new) = (agent, profile, copy_new);
        self.compare_group = None;
        self.selected = started.first().cloned();
        match (started.len(), trouble) {
            (0, Some(error)) => Err(error),
            (_, Some(error)) => {
                self.error = i18n::tr!("work.tasks.compare.some_started", n = started.len(), error = error);
                Ok(())
            }
            _ => Ok(()),
        }
    }
    /// The candidates of the comparison a task belongs to, oldest first, and the one chosen.
    pub fn candidates(&self, id: &str) -> Option<(Vec<Candidate>, Option<String>)> {
        let task = self.tasks.iter().find(|t| t["id"] == id)?;
        let group = task["compare"]["group"].as_str()?;
        let mut rows: Vec<(u64, Candidate)> = self.tasks.iter().filter(|t| t["compare"]["group"] == group).filter_map(|t| {
            let task = t["id"].as_str()?.to_string();
            let status = if self.pending.as_ref().is_some_and(|p| p["run"].as_str().is_some_and(|run| self.runs.get(run).is_some_and(|(owner, _)| *owner == task))) { "waiting" } else if self.busy.contains_key(&task) { "running" } else if t["state"]["status"] == "error" { "error" } else { "idle" };
            Some((t["createdAt"].as_u64().unwrap_or(0), Candidate { name: crate::acp::label(t["agent"]["kind"].as_str().unwrap_or("")), status: status.into(), files: self.candidate_files.get(&task).copied().flatten(), copy: t["worktree"]["state"] == "open", task }))
        }).collect();
        rows.sort_by_key(|(at, _)| *at);
        Some((rows.into_iter().map(|(_, row)| row).collect(), task["compare"]["chosen"].as_str().map(String::from)))
    }
    /// Counts what each candidate with a copy changed there (asks git): off this thread.
    pub fn count_candidates(&mut self) {
        // (task, the copy, where its agent works, the folder as it was when the task began)
        let copies: Vec<(String, String, String, Option<String>)> = self.tasks.iter().filter(|t| t["compare"]["group"].is_string() && t["worktree"]["state"] == "open").filter_map(|t| {
            let path = t["worktree"]["path"].as_str()?.to_string();
            Some((t["id"].as_str()?.to_string(), t["agent"]["cwd"].as_str().unwrap_or(&path).to_string(), path, t["state"]["nativeSnapshot"].as_str().map(String::from)))
        }).map(|(task, cwd, path, snapshot)| (task, path, cwd, snapshot)).filter(|(_, path, cwd, _)| places::in_copies(&*self.host, path) && places::in_copies(&*self.host, cwd)).take(60).collect();
        if copies.is_empty() {
            return;
        }
        let host = self.host.clone();
        std::thread::spawn(move || {
            let rows: Vec<Value> = copies.into_iter().map(|(task, path, cwd, snapshot)| {
                // Counted by the snapshot's rule, as the scorecard counts: not `__pycache__` and the like.
                let waiting = pado_core::worktree::unapplied(&path).ok().map(|files| files.iter().filter(|f| !pado_core::checkpoint::excluded(f)).count());
                // What it changed since it began: how much, and what in it deserves a second look.
                let mark = snapshot.and_then(|tree| {
                    let changed = pado_core::checkpoint::diff(&*host, &cwd, &tree).ok()?;
                    let looked: Vec<pado_board::check::Changed> = changed.iter().take(SCORE_FILES).map(|change| pado_board::check::Changed {
                        path: change.path.clone(),
                        before: if change.status == "A" { None } else { pado_core::checkpoint::read(&*host, &cwd, &tree, &change.path).ok().flatten() },
                        after: if change.status == "D" { None } else { std::fs::read_to_string(Path::new(&cwd).join(&change.path)).ok().map(|t| t.chars().take(400_000).collect()) },
                    }).collect();
                    let lines = looked.iter().map(|f| pado_board::scoring::line_count(f.before.as_deref(), f.after.as_deref())).fold((0u32, 0u32), |sum, l| (sum.0 + l.added, sum.1 + l.removed));
                    let found: Vec<Value> = pado_board::check::risk_signals(&looked).into_iter().filter(|f| matches!(f.level, pado_board::scoring::Level::Danger | pado_board::scoring::Level::Warn)).take(20).map(|f| json!([f.level == pado_board::scoring::Level::Danger, f.rule, f.text.chars().take(200).collect::<String>()])).collect();
                    Some(json!({"files": changed.len(), "added": lines.0, "removed": lines.1, "found": found}))
                });
                json!([task, waiting, mark])
            }).collect();
            host.emit("native-candidates", json!({"rows": rows}));
        });
    }
    /// The scorecard of the comparison a task belongs to: each candidate's numbers, the columns
    /// each stands best in, and the one ahead on what the checks can tell. The rules are
    /// pado-board's (`scoring`), shared with the page. Here a candidate's numbers are: how the
    /// tests went after its turns (its turn checks), risk signals in what it changed, how much
    /// it changed, its time and its tokens, and what a cross review of a turn found when one was asked.
    pub fn scorecard(&self, id: &str) -> Option<ScoreTable> {
        use pado_board::scoring::{self, Column};
        let (rows, _) = self.candidates(id)?;
        if rows.len() < 2 {
            return None;
        }
        let scores: Vec<scoring::Score> = rows.iter().map(|row| {
            let task = self.tasks.iter().find(|t| t["id"] == row.task.as_str());
            let mark = self.candidate_marks.get(&row.task);
            let findings = mark.and_then(|m| m["found"].as_array()).into_iter().flatten().map(|f| scoring::Finding { level: if f[0] == true { scoring::Level::Danger } else { scoring::Level::Warn }, rule: f[1].as_str().unwrap_or("").into(), text: f[2].as_str().unwrap_or("").into() }).collect();
            // Its turn checks, oldest first: their signals and how the tests went after each.
            let mut checks = super::compare::turn_checks(task);
            // And what its whole change holds now (the same finding counts once).
            checks.push(scoring::Check { findings, tests: None, reviewed: false });
            let tokens = task.map(|t| &t["state"]["tokens"]).filter(|t| t.is_object());
            scoring::score(&scoring::Candidate {
                busy: row.status == "running" || row.status == "waiting",
                checks,
                files: mark.and_then(|m| m["files"].as_u64()).unwrap_or(0) as u32,
                lines: mark.map(|m| scoring::Lines { added: m["added"].as_u64().unwrap_or(0) as u32, removed: m["removed"].as_u64().unwrap_or(0) as u32 }),
                seconds: task.map_or(0, turn_seconds),
                tokens: tokens.map(|t| t["input"].as_u64().unwrap_or(0) + t["output"].as_u64().unwrap_or(0)),
                cached: tokens.map_or(0, |t| t["cached"].as_u64().unwrap_or(0)),
            })
        }).collect();
        let best = [Column::Tests, Column::Danger, Column::Lines, Column::Seconds, Column::Tokens, Column::Review].map(|col| scoring::leaders(&scores, col));
        let ahead = scoring::ahead(&scores);
        Some(ScoreTable { names: rows.into_iter().map(|row| row.name).collect(), ahead, best, scores })
    }
    /// Decides on a candidate: its result is brought into the open folder, uncommitted, and the
    /// comparison is marked as decided. The other candidates' copies stay until the user deletes
    /// them (`drop_other_candidates`, after the system's own dialog).
    pub fn choose_candidate(&mut self, id: &str) -> Result<(), String> {
        let (rows, chosen) = self.candidates(id).ok_or(i18n::t("work.tasks.compare.not_trial"))?;
        if chosen.is_some() {
            return Err(i18n::t("work.tasks.compare.already").into());
        }
        self.copy_of(id)?;
        if self.busy.contains_key(id) {
            return Err(i18n::t("work.tasks.compare.still_working").into());
        }
        let root = self.root.as_ref().ok_or(i18n::t("editor.folder.open_first"))?.to_string_lossy().to_string();
        for row in &rows {
            if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == row.task) {
                task["compare"]["chosen"] = json!(id);
                save(&*self.host, &root, task)?;
            }
        }
        // Chosen over the others on the same request: the plainest thing the record can learn.
        for row in &rows {
            let Some(task) = self.tasks.iter().find(|t| t["id"] == row.task.as_str()) else { continue };
            let title = task["title"].as_str().unwrap_or("").to_string();
            let checks: Vec<&Value> = task["state"]["items"].as_array().into_iter().flatten().filter(|i| i["kind"] == "check").collect();
            let files: Vec<String> = checks.last().and_then(|check| check["names"].as_array()).into_iter().flatten().filter_map(|n| n.as_str().map(String::from)).collect();
            let risks = checks.iter().flat_map(|check| check["findings"].as_array().into_iter().flatten()).filter(|f| matches!(f["level"].as_str(), Some("danger" | "warn"))).count() as u32;
            let chosen = row.task == id;
            self.note_outcome(&row.task.clone(), &title, files, chosen, if chosen { "chosen" } else { "passed-over" }, 0, risks);
        }
        self.apply_copy(id)
    }
    /// The other candidates of a decided comparison that still have a copy: (task, files not
    /// brought in). Running ones are left out; they are stopped first.
    pub fn other_candidates(&self, id: &str) -> Vec<(String, Vec<String>)> {
        let Some((rows, Some(chosen))) = self.candidates(id) else { return vec![] };
        rows.into_iter().filter(|row| row.task != chosen && row.copy && !self.busy.contains_key(&row.task)).map(|row| { let waiting = self.copy_waiting(&row.task); (row.task, waiting) }).collect()
    }
    /// Deletes the copies of the candidates that were not chosen; their conversations stay.
    /// **Called only after the system's own dialog** (`Editor::drop_candidates_dialog`): what
    /// they changed is lost.
    pub fn drop_other_candidates(&mut self, id: &str) -> Result<usize, String> {
        let mut gone = 0;
        for (task, _) in self.other_candidates(id) {
            self.remove_copy(&task)?;
            gone += 1;
        }
        Ok(gone)
    }
    /// `may_copy`: a new task may get a copy of its own. Not for the board's hand-offs, whose
    /// results are judged in the open folder.
    pub(super) fn send_bounded(&mut self, prompt: String, limit: usize, may_copy: bool) -> Result<(), String> {
        if prompt.trim().is_empty() || prompt.len() > limit {
            return Err(i18n::tr!("work.tasks.request_too_long", limit = limit));
        }
        if self.loading {
            return Err(i18n::t("work.tasks.loading").into());
        }
        let root = self
            .root
            .as_ref()
            .ok_or(i18n::t("work.tasks.open_project_first"))?
            .to_string_lossy()
            .to_string();
        places::check_place(&*self.host, &self.places, &root)?;
        if self.selected_busy() {
            return Err(i18n::t("work.tasks.running").into());
        }
        if self.selected.is_none() {
            if self.tasks.len() >= 200 {
                return Err(i18n::t("work.tasks.too_many").into());
            }
            let profile = if self.profile.is_empty() { None } else {
                let profile = self.profiles.iter().find(|p| p.id == self.profile).ok_or(i18n::t("work.tasks.profile_missing"))?;
                native_profile(profile)?;
                Some(profile)
            };
            let profile_mode = profile.map(|p| profile_mode(&p.agent, &p.mode)).transpose()?;
            let kind = profile.map(|p| p.agent.as_str()).unwrap_or(&self.agent);
            let copy = may_copy && profile.map(|p| p.place == "copy").unwrap_or(self.copy_new);
            if copy && !self.copy_ok {
                return Err(i18n::t("work.tasks.copy_needs_git").into());
            }
            let id = format!("native-{}-{}", std::process::id(), now());
            self.tasks.insert(0,json!({"v":1,"id":id,"title":prompt.chars().take(28).collect::<String>(),"createdAt":now(),"agent":{"kind":kind,"cwd":root},"state":{"items":[],"status":"idle","profile":profile.map(|p|json!({"id":p.id,"name":p.name})),"mode":profile_mode.unwrap_or_else(|| if self.writable{"workspace-write".into()}else{"read-only".into()}),"changes":[],"log":[]}}));
            // Made when the run starts, off this thread (it checks out the whole repository).
            if copy {
                self.tasks[0]["worktree"] = json!({"state": "new"});
            }
            if let Some(group) = &self.compare_group {
                self.tasks[0]["compare"] = json!({"group": group});
            }
            self.selected = Some(id);
        }
        let id = self.selected.clone().unwrap();
        // A board item's worker, by its session or by Pado's own brief for it; or the lead that
        // breaks a goal into items. Either gets the team board as a tool (`--mcp-team`).
        let team = match self.board.items.iter().find(|i| i.session == id || prompt.starts_with(&pado_board::rules::tag(&i.id))) {
            Some(item) => Some((pado_core::team_mcp::Role::Worker, item.id.clone())),
            None if self.goal_mode => Some((pado_core::team_mcp::Role::Lead, String::new())),
            None => None,
        };
        // Before the message, for the agent only: what other tasks changed in files this one
        // read, and (for the user's own messages) what the user did lately.
        let notices = i18n::core_lines(&pado_core::filenotify::preamble(&self.files.drain_notices(&id)));
        let recent = if team.is_none() { self.recent_block() } else { String::new() };
        let space_env = self.space_env(&id);
        let task = self.tasks.iter_mut().find(|t| t["id"] == id).unwrap();
        let kind = task["agent"]["kind"]
            .as_str()
            .unwrap_or("codex")
            .to_string();
        let place = task_place(&*self.host, task, &root)?;
        let new_copy = task["worktree"]["state"] == "new";
        if !["claude", "codex"].contains(&kind.as_str()) && crate::acp::program(&kind).is_none() {
            return Err(
                i18n::t("work.tasks.no_native_link").into(),
            );
        }
        if !task["state"]["changes"]
            .as_array()
            .is_none_or(|v| v.is_empty())
        {
            return Err(i18n::t("work.tasks.legacy_review").into());
        }
        append(task, text_item(&prompt, "user"));
        // Offline, Pado still can't keep an agent's own program from its company's servers: said
        // once, at the task's first message.
        if task["state"]["sessionId"].is_null() && pado_core::net::agent_reaches_out(&kind) {
            append(task, text_item(&i18n::tr!("work.tasks.offline_agent", label = crate::acp::label(&kind)), "notice"));
        }
        task["state"]["status"] = json!("starting");
        let resume = task["state"]["sessionId"].as_str().map(str::to_string);
        let profile_id = task["state"]["profile"]["id"].as_str().map(str::to_string);
        // What the turn starts from, for what it took once it ends (`usage`).
        task["state"]["turnStart"] = json!(now());
        task["state"]["turnTokens"] = task["state"]["tokens"].clone();
        task["state"]["turnCost"] = Value::Null;
        task["state"]["turnModel"] = json!(self.agent_model.get(&kind).cloned().unwrap_or_default());
        let initial_task = task.clone();
        let run = format!("{}-{}", id, now());
        if !space_env.is_empty() {
            let _ = pado_core::space::join(&self.spaces, &id, &run, false);
        }
        let prompt = [notices, recent, prompt].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n\n");
        self.busy.insert(id.clone(), run.clone());
        self.runs.insert(run.clone(), (id.clone(), kind.clone()));
        // Work in the open folder itself shares it with any other task working there now.
        if !new_copy && place == root {
            self.turn_files.start(&run, &id);
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        self.cancelled.insert(run.clone(), cancelled.clone());
        self.error.clear();
        let (host, state, index) = (self.host.clone(), self.state.clone(), self.index.clone());
        let writable = self.writable;
        let (gate, browser, browsers) = (self.gate.clone(), self.browser, self.browsers.clone());
        let memory_tool = self.memory_tool;
        let desktop_tool = self.desktop;
        // The model chosen for this agent, used when the task's profile names none.
        let own_model = self.agent_model.get(&kind).cloned();
        let own_effort = self.agent_effort.get(&kind).cloned();
        // The role given to a task with no profile: the one chosen for new tasks.
        let own_role = Some(self.role.clone()).filter(|r| !r.is_empty());
        std::thread::spawn(move || {
            let result = (|| -> Result<(), String> {
                let prepared = profile_id.as_ref().map(|id| pado_core::profiles::prepare(&*host, id)).transpose()?;
                if let Some(p) = &prepared {
                    native_profile(&p.profile)?;
                    if p.profile.agent != kind { return Err(i18n::t("work.tasks.profile_agent_changed").into()); }
                }
                let first_env = profile_id.as_ref().map(|id| pado_core::profiles::env_of(&*host, id)).transpose()?.unwrap_or_default();
                let mut task = initial_task;
                let mut place = place;
                if new_copy {
                    let made = pado_core::worktree::create(&*host, &root, &format!("t-{:x}-{}", now(), COPY_SEQ.fetch_add(1, Ordering::Relaxed)))?;
                    task["worktree"] = json!({"path": made.path, "base": made.base, "state": "open", "applied": 0});
                    if !made.carried.is_empty() {
                        // Said on the copy's card: these hold settings (often keys) the agent there can read.
                        task["worktree"]["result"] = json!({"tone": "info", "text": i18n::tr!("work.tasks.copied_untracked", n = made.carried.len(), v = made.carried.join(", "))});
                    }
                    task["agent"]["cwd"] = json!(made.cwd);
                    host.emit("native-copy", json!({"task": task["id"], "worktree": task["worktree"], "cwd": made.cwd}));
                    place = made.cwd;
                }
                let snapshot = pado_core::checkpoint::take(&*host, &place)?;
                if cancelled.load(Ordering::Relaxed) {
                    return Err(i18n::t("work.tasks.stopped_before_start").into());
                }
                // The role the work is given, kept with the task so the record can say how it went with it.
                let role_name = prepared.as_ref().map(|p| p.profile.role.clone()).filter(|r| !r.is_empty()).or_else(|| own_role.clone().filter(|_| prepared.is_none()));
                if let Some(name) = &role_name {
                    task["state"]["role"] = json!(name);
                }
                task["state"]["nativeSnapshot"] = json!(snapshot);
                task["state"]["nativeSnapshotEnd"] = Value::Null;
                save(&*host, &root, &task)?;
                host.emit("native-snapshot", json!({"run":run,"snapshot":snapshot}));
                let mode = if kind == "claude" {
                    if writable { "default" } else { "plan" }
                } else if writable {
                    "workspace-write"
                } else {
                    "read-only"
                };
                // `prepare` leaves an ACP agent's way of working as the profile has it.
                let prepared_mode = prepared.as_ref().map(|p| profile_mode(&p.profile.agent, &p.profile.mode)).transpose()?;
                let mode = prepared_mode.as_deref().unwrap_or(mode);
                let options = prepared.as_ref().map(|p| &p.profile.options);
                // An agent that speaks ACP is started bare; the conversation itself says the rest.
                let acp = crate::acp::program(&kind);
                let mut args = match &acp {
                    Some((_, args)) => args.clone(),
                    None => agent::cli_args(&kind, Some(mode), resume.as_deref(), options.and_then(|o|o.get("model").map(String::as_str)).or_else(|| own_model.as_deref().filter(|_| prepared.is_none())), options.and_then(|o|o.get("effort").map(String::as_str)).or_else(|| own_effort.as_deref().filter(|_| prepared.is_none())))?,
                };
                let role_preamble = match (&prepared, &own_role) {
                    (Some(p), _) => p.role.clone(),
                    (None, Some(name)) => pado_core::profiles::role_text(&*host, name)?,
                    (None, None) => String::new(),
                };
                let prompt = if resume.is_none() { format!("{role_preamble}{prompt}") } else { prompt };
                let capability = index.client_env(Path::new(&root))?;
                let exe = std::env::current_exe()
                    .map_err(|e| e.to_string())?
                    .to_string_lossy()
                    .to_string();
                // The task's own ports, when it works in a copy (`space::env`).
                let mut env = space_env;
                if exe.contains('\'') {
                    return Err(i18n::t("work.tasks.quote_in_path").into());
                }
                // Pado's read-only chart, then the servers the user registered and left on. The
                // chart's capability and any stored secret go by environment, never on a command
                // line or into a file (`pado_core::registry`).
                let chart = pado_core::registry::McpServer {
                    id: "pado-chart".into(),
                    name: "chart".into(),
                    command: if kind == "codex" { exe.replace('\\', "/") } else { exe },
                    args: vec!["--mcp-chart".into()],
                    enabled: true,
                    given: std::collections::BTreeMap::from_iter(capability).into_iter().collect(),
                    ..Default::default()
                };
                // The browser tool, when asked for: behind the gate's relay, which holds a risky
                // action until the user answers in the task. Its own browser and profile, per task.
                let browser = if browser {
                    let dir = pado_core::space::browser_dir(&*host, Some(&id))?;
                    let mut endpoint = None;
                    let command = match std::env::var("PADO_BROWSER_MCP").ok().map(|line| pado_core::registry::split_command(&line)).filter(|parts| !parts.is_empty()) {
                        // A browser tool of the user's own choosing (installed locally, say).
                        Some(parts) => parts,
                        // Attached to the task's own browser window, which stays open between
                        // turns: the pages it has open are still there on the next one.
                        None => {
                            endpoint = Some(pado_core::taskbrowser::ensure(&*host, &browsers, &id)?);
                            pado_core::gate::playwright(vec!["--output-dir".into(), dir.join("output").to_string_lossy().into_owned()])
                        }
                    };
                    let way_in = pado_core::gate::ensure(host.clone(), &gate)?;
                    let mut server = pado_core::gate::relayed(std::env::current_exe().map_err(|e| e.to_string())?.to_string_lossy().to_string(), &id, way_in, command, Default::default());
                    // The browser's address holds its token: handed over as a secret, never on a
                    // command line or in a file.
                    if let Some(endpoint) = endpoint {
                        server.given.push((pado_core::gate::PLAYWRIGHT_CDP_ENDPOINT.into(), endpoint));
                    }
                    Some(server)
                } else {
                    None
                };
                // The memory store, when asked for: notes on this project, this task, sites and
                // general ones. Agents search, read and save; only the user deletes.
                let memory = if memory_tool {
                    Some(pado_core::memory::server(std::env::current_exe().map_err(|e| e.to_string())?.to_string_lossy().to_string(), &pado_core::memory::dir(&*host)?, pado_core::testrun::project_key(&root), id.clone(), kind.clone()))
                } else {
                    None
                };
                // The desktop tool, when asked for: one driver for this run, gone when it ends,
                // behind the gate's relay with the desktop rules.
                let desktop = if desktop_tool {
                    let driver = pado_core::desktop::driver(&*host).ok_or(desktop_missing())?;
                    pado_core::desktop::mark_used(&*host);
                    let way_in = pado_core::gate::ensure(host.clone(), &gate)?;
                    Some(pado_core::gate::relayed_desktop(std::env::current_exe().map_err(|e| e.to_string())?.to_string_lossy().to_string(), &id, way_in, pado_core::desktop::command(&driver)))
                } else {
                    None
                };
                // The team board, for a lead or a worker: its questions wait at the gate as cards.
                let team = match team {
                    Some((role, item)) => {
                        let way_in = pado_core::gate::ensure(host.clone(), &gate)?;
                        Some(pado_core::team_mcp::server(std::env::current_exe().map_err(|e| e.to_string())?.to_string_lossy().to_string(), &host.data, &root, &id, role, &item, way_in))
                    }
                    None => None,
                };
                let servers = pado_core::registry::keyed(std::iter::once(chart).chain(browser).chain(desktop).chain(memory).chain(team).chain(pado_core::registry::enabled(&*host)).collect());
                let mut acp_servers = None;
                if acp.is_some() {
                    acp_servers = Some(pado_core::registry::acp_servers(servers));
                } else if kind == "codex" {
                    args.pop();
                    let (more, vars) = pado_core::registry::codex_args(servers);
                    args.extend(more);
                    args.push("-".into());
                    env.extend(vars);
                } else {
                    // Windows .cmd shims do not preserve inline JSON; keep only env references on disk.
                    let (servers, vars) = pado_core::registry::claude_config(servers);
                    env.extend(vars);
                    let config = host.data.join("mcp").join(format!("claude-mcp-{id}.json"));
                    std::fs::create_dir_all(config.parent().unwrap()).map_err(|e| e.to_string())?;
                    std::fs::write(&config, json!({"mcpServers": servers}).to_string()).map_err(|e| e.to_string())?;
                    args.extend(["--mcp-config".into(), config.to_string_lossy().to_string()]);
                }
                let program = match &acp {
                    Some((program, _)) => agent_exe(program),
                    None => agent::on_path(kind.as_str()),
                }
                .ok_or(i18n::tr!("work.tasks.install_first", v = crate::acp::label(&kind)))?;
                // The turn's state is in place before the agent's first line can arrive.
                if acp.is_some() {
                    host.emit("native-acp", json!({"run": run, "agent": kind, "prompt": prompt, "resume": resume, "read_only": mode == "plan" || mode == "read-only", "model": options.and_then(|o| o.get("model")).filter(|m| !m.is_empty()).or(own_model.as_ref().filter(|_| prepared.is_none()))}));
                }
                agent::start(
                    host.clone(),
                    &state,
                    run.clone(),
                    agent::Launch {
                        program,
                        args,
                        env,
                        first_env,
                        cwd: place.clone(),
                        mcp: acp_servers,
                    },
                )?;
                if cancelled.load(Ordering::Relaxed) {
                    agent::kill(&state, &run);
                    return Err(i18n::t("work.tasks.stopped").into());
                }
                let message = if acp.is_some() {
                    crate::acp::initialize()
                } else if kind == "claude" {
                    json!({"type":"user","message":{"role":"user","content":prompt}}).to_string()
                } else {
                    prompt
                };
                agent::send(&state, &run, message)?;
                if kind == "codex" {
                    agent::close_input(&state, &run);
                }
                Ok(())
            })();
            if let Err(error) = result {
                host.emit("native-failed", json!({"id":run,"error":error}));
            }
        });
        Ok(())
    }
    pub fn stop(&mut self) {
        if let Some(id) = self.selected.clone() {
            self.stop_task(&id);
        }
    }
    /// Stops a session's agent. What was waiting to be sent to it is dropped: it was meant for
    /// after work that has now been cut short.
    pub fn stop_task(&mut self, id: &str) {
        if let Some(run) = self.busy.get(id) {
            if let Some(c) = self.cancelled.get(run) {
                c.store(true, Ordering::Relaxed);
            }
            agent::kill(&self.state, run);
            if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == id) {
                task["state"]["queued"] = Value::Null;
            }
        }
    }
    /// Every session of the open folder, oldest first, numbered from 1.
    pub fn sessions(&self) -> Vec<SessionCard> {
        let mut tasks: Vec<&Value> = self.tasks.iter().collect();
        tasks.sort_by_key(|t| t["createdAt"].as_u64().unwrap_or(0));
        tasks.into_iter().enumerate().filter_map(|(i, t)| {
            let id = t["id"].as_str()?.to_string();
            let items = t["state"]["items"].as_array();
            // What it said or was told last, in a line.
            let now = items.into_iter().flatten().rev().filter(|i| matches!(i["kind"].as_str(), Some("text" | "notice"))).find_map(|i| i["text"].as_str()).and_then(|text| text.lines().find(|l| !l.trim().is_empty())).unwrap_or("").chars().take(160).collect();
            let tokens = &t["state"]["tokens"];
            Some(SessionCard {
                n: i + 1,
                title: t["title"].as_str().unwrap_or(i18n::t("ui.memory.kind.task")).chars().take(60).collect(),
                kind: t["agent"]["kind"].as_str().unwrap_or("").to_string(),
                status: if self.pending.as_ref().is_some_and(|p| p["run"].as_str().is_some_and(|run| self.runs.get(run).is_some_and(|(owner, _)| *owner == id))) { "waiting".into() } else if self.busy.contains_key(&id) { "running".into() } else { t["state"]["status"].as_str().filter(|s| *s == "error").unwrap_or("idle").to_string() },
                profile: t["state"]["profile"]["name"].as_str().unwrap_or("").to_string(),
                copy: matches!(t["worktree"]["state"].as_str(), Some("open" | "applying" | "trying" | "new")),
                job: self.board.items.iter().find(|item| item.session == id && matches!(item.status.as_str(), "doing" | "review")).map(|item| item.title.chars().take(80).collect()).unwrap_or_default(),
                now,
                tokens: tokens["input"].as_u64().map(|input| (input, tokens["output"].as_u64().unwrap_or(0), tokens["cached"].as_u64().unwrap_or(0))),
                queued: t["state"]["queued"].as_array().map_or(0, Vec::len),
                chosen: self.chosen.contains(&id),
                id,
            })
        }).collect()
    }
    pub fn choose_session(&mut self, id: &str) {
        match self.chosen.iter().position(|c| c == id) {
            Some(i) => {
                self.chosen.remove(i);
            }
            None => self.chosen.push(id.to_string()),
        }
    }
    /// A line typed on the overview: to the sessions it names ("@2 …"), else to the chosen ones.
    /// A session that is working gets it after its turn. Says where it went.
    pub fn send_to_sessions(&mut self, text: String) -> Result<String, String> {
        let cards = self.sessions();
        let numbers: Vec<usize> = cards.iter().map(|c| c.n).collect();
        let chosen: Vec<usize> = cards.iter().filter(|c| c.chosen).map(|c| c.n).collect();
        let (to, text) = pado_board::rules::route(&text, &numbers, &chosen);
        if text.is_empty() {
            return Err(i18n::t("work.tasks.send.empty").into());
        }
        if to.is_empty() {
            return Err(i18n::t("work.tasks.send.choose").into());
        }
        let (mut sent, mut waiting, mut failed) = (vec![], vec![], vec![]);
        for n in to {
            let Some(card) = cards.iter().find(|c| c.n == n) else { continue };
            match self.tell(&card.id, &text) {
                Ok(true) => waiting.push(format!("@{n}")),
                Ok(false) => sent.push(format!("@{n}")),
                Err(error) => failed.push(format!("@{n}: {error}")),
            }
        }
        if !failed.is_empty() {
            return Err(i18n::tr!("work.tasks.send.failed", v = failed.join(" / ")));
        }
        Ok(match (sent.is_empty(), waiting.is_empty()) {
            (false, true) => i18n::tr!("work.tasks.send.sent", v = sent.join(", ")),
            (true, false) => i18n::tr!("work.tasks.send.queued", v = waiting.join(", ")),
            _ => i18n::tr!("work.tasks.send.both", v = sent.join(", "), v2 = waiting.join(", ")),
        })
    }
    /// Sends to one session without leaving the one on screen. True when it was put in line
    /// behind the session's current turn instead.
    pub(super) fn tell(&mut self, id: &str, text: &str) -> Result<bool, String> {
        if self.busy.contains_key(id) {
            if text.len() > 16000 {
                return Err(i18n::t("work.tasks.send.too_long").into());
            }
            let task = self.tasks.iter_mut().find(|t| t["id"] == id).ok_or(i18n::t("work.tasks.send.no_session"))?;
            let mut queue = task["state"]["queued"].as_array().cloned().unwrap_or_default();
            if queue.len() >= MAX_QUEUED {
                return Err(i18n::tr!("work.tasks.send.queue_full", MAX_QUEUED = MAX_QUEUED));
            }
            queue.push(json!(text));
            task["state"]["queued"] = json!(queue);
            return Ok(true);
        }
        let shown = std::mem::replace(&mut self.selected, Some(id.to_string()));
        let sent = self.send(text.to_string());
        self.selected = shown;
        sent.map(|()| false)
    }
    pub fn clear_queue(&mut self, id: &str) {
        if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == id) {
            task["state"]["queued"] = Value::Null;
        }
    }
    /// A session's turn ended: the next thing waiting for it goes out. Not while the board is
    /// still judging its work (it may be sent back first), and not after an error.
    pub(super) fn send_queued(&mut self, id: &str) {
        if self.busy.contains_key(id) || self.board.items.iter().any(|item| item.session == id && item.status == "doing") {
            return;
        }
        let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == id) else { return };
        if task["state"]["status"] == "error" {
            return;
        }
        let mut queue = task["state"]["queued"].as_array().cloned().unwrap_or_default();
        if queue.is_empty() {
            return;
        }
        let next = queue.remove(0);
        task["state"]["queued"] = if queue.is_empty() { Value::Null } else { json!(queue) };
        let shown = std::mem::replace(&mut self.selected, Some(id.to_string()));
        if let Err(error) = self.send(next.as_str().unwrap_or("").to_string()) {
            self.error = i18n::tr!("work.tasks.send.queue_failed", error = error);
        }
        self.selected = shown;
    }
    /// The files the leftover copies hold that were never brought in.
    pub fn leftover_files(&self) -> Vec<String> {
        self.leftovers.iter().filter(|(path, _)| places::in_copies(&*self.host, path)).flat_map(|(path, _)| pado_core::worktree::unapplied(path).unwrap_or_else(|_| vec![i18n::t("work.tasks.unchecked").into()])).collect()
    }
    /// Settles the copies earlier runs left behind: their work is brought into the open folder
    /// (uncommitted) and they go, or with `keep` false they just go. **Throwing work away is done
    /// only after the system's own dialog** (`Editor::drop_leftovers_dialog`).
    pub fn settle_leftovers(&mut self, keep: bool) -> Result<(), String> {
        let root = self.root.as_ref().ok_or(i18n::t("editor.folder.open_first"))?.to_string_lossy().to_string();
        places::check_place(&*self.host, &self.places, &root)?;
        let copies = std::mem::take(&mut self.leftovers);
        let host = self.host.clone();
        std::thread::spawn(move || {
            let (mut files, mut conflicts, mut failed) = (0, vec![], vec![]);
            for (path, base) in copies {
                // Removing deletes the folder, so only ever one of the tasks' own copies.
                if !places::in_copies(&*host, &path) {
                    continue;
                }
                let brought = if keep { pado_core::worktree::apply(&root, &path, &base).map(|done| { files += done.files.len(); conflicts.extend(done.conflicts); }) } else { Ok(()) };
                // A copy whose work could not be brought in stays, to be tried again.
                if let Err(error) = brought.and_then(|()| pado_core::worktree::remove_copy(&*host, &root, &path, None)) {
                    failed.push(error);
                }
            }
            let (text, problem) = if !failed.is_empty() {
                (i18n::tr!("work.tasks.apply.partial", v = failed.join(" / ").chars().take(400).collect::<String>()), true)
            } else if !conflicts.is_empty() {
                (i18n::tr!("work.tasks.apply.conflicts", files = files, v = conflicts.iter().take(20).cloned().collect::<Vec<_>>().join(", ")), true)
            } else if keep {
                (i18n::tr!("work.tasks.apply.done", files = files), false)
            } else {
                (i18n::t("work.tasks.apply.removed").to_string(), false)
            };
            host.emit("native-leftovers", json!({"root": root, "text": text, "problem": problem, "again": !failed.is_empty()}));
        });
        Ok(())
    }
    /// A task's copy: (the open folder, the copy, where the next apply starts, where its agent works).
    pub(super) fn copy_of(&self, id: &str) -> Result<(String, String, String, String), String> {
        let root = self.root.as_ref().ok_or(i18n::t("editor.folder.open_first"))?.to_string_lossy().to_string();
        places::check_place(&*self.host, &self.places, &root)?;
        let task = self.tasks.iter().find(|t| t["id"] == id).ok_or(i18n::t("work.tasks.not_found"))?;
        let w = &task["worktree"];
        let (Some(path), Some(base)) = (w["path"].as_str(), w["base"].as_str()) else { return Err(i18n::t("work.tasks.no_copy").into()) };
        // Applying reads it and removing deletes it, so only ever one of the tasks' own copies.
        if w["state"] != "open" || !places::in_copies(&*self.host, path) {
            return Err(i18n::t("work.tasks.copy_unusable").into());
        }
        Ok((root, path.into(), base.into(), task["agent"]["cwd"].as_str().unwrap_or(path).into()))
    }
    pub(super) fn patch_copy(&mut self, id: &str, patch: Value) {
        let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == id) else { return };
        for (key, value) in patch.as_object().into_iter().flatten() {
            task["worktree"][key.as_str()] = value.clone();
        }
        let task = task.clone();
        if let Some(root) = self.root.as_ref() {
            if let Err(error) = save(&*self.host, &root.to_string_lossy(), &task) {
                self.error = error;
            }
        }
    }
    /// Brings what the task changed in its copy into the open folder, uncommitted. A file the
    /// folder changed meanwhile is merged; one that can't be gets conflict marks and is named.
    pub fn apply_copy(&mut self, id: &str) -> Result<(), String> {
        self.bring_copy(id, None)
    }
    /// `item`: the board item this closes, whose commit and copy are dealt with once it is in.
    pub(super) fn bring_copy(&mut self, id: &str, item: Option<&str>) -> Result<(), String> {
        if self.busy.contains_key(id) {
            return Err(i18n::t("work.tasks.stop_first").into());
        }
        let (root, path, base, _) = self.copy_of(id)?;
        self.patch_copy(id, json!({"state": "applying", "result": null}));
        let (host, id, item) = (self.host.clone(), id.to_string(), item.map(str::to_string));
        std::thread::spawn(move || {
            let payload = match pado_core::worktree::apply(&root, &path, &base) {
                Ok(done) => json!({"task": id, "item": item, "files": done.files, "conflicts": done.conflicts, "base": done.base}),
                Err(error) => json!({"task": id, "item": item, "error": error}),
            };
            host.emit("native-copy-applied", payload);
        });
        Ok(())
    }
    /// The files deleting the task's copy would lose: changed there and not brought in since.
    pub fn copy_waiting(&self, id: &str) -> Vec<String> {
        match self.copy_of(id) {
            // If the copy can't be read, say there is something rather than lose it silently.
            Ok((_, path, ..)) => pado_core::worktree::unapplied(&path).unwrap_or_else(|_| vec![i18n::t("work.tasks.unchecked").into()]),
            Err(_) => vec![],
        }
    }
    /// Deletes the task's copy; its conversation stays. **When the copy holds changes that were
    /// not brought in, the caller has asked in the system's own dialog first**
    /// (`Editor::remove_copy_dialog`).
    pub fn remove_copy(&mut self, id: &str) -> Result<(), String> {
        if self.busy.contains_key(id) {
            return Err(i18n::t("work.tasks.stop_first").into());
        }
        let (root, path, _, cwd) = self.copy_of(id)?;
        // Changes nobody brought in go with the copy: that work was not wanted.
        let thrown = pado_core::worktree::unapplied(&path).is_ok_and(|waiting| !waiting.is_empty());
        // Its terminals and dev servers go before the folder they run in.
        self.close_space(id);
        pado_core::worktree::remove_copy(&*self.host, &root, &path, Some(&cwd))?;
        self.patch_copy(id, json!({"state": "removed", "result": null}));
        if thrown {
            self.note_direct(id, false, "discarded");
        }
        Ok(())
    }
    pub fn remove_task(&mut self, id: &str) -> Result<(), String> {
        if self.busy.contains_key(id) {
            return Err(i18n::t("work.tasks.stop_first").into());
        }
        if self.tasks.iter().any(|t| t["id"] == id && matches!(t["worktree"]["state"].as_str(), Some("open" | "applying" | "trying"))) {
            return Err(i18n::t("work.tasks.copy_left").into());
        }
        let root = self
            .root
            .as_ref()
            .ok_or(i18n::t("work.tasks.no_folder"))?
            .to_string_lossy()
            .to_string();
        // Its questions are answered "no" and what it was told not to ask again is forgotten.
        pado_core::gate::close_space(&self.gate, id);
        pado_core::taskbrowser::close(&self.browsers, id);
        // Its browser profile goes with the space, and the lent cookies in it.
        self.login.loans.forget(id);
        self.close_space(id);
        pado_core::taskstore::delete(&*self.host, &root, id)?;
        self.tasks.retain(|t| t["id"] != id);
        if self.selected.as_deref() == Some(id) {
            self.selected = None;
        }
        Ok(())
    }
    /// The gate's questions waiting for the user, oldest first, each with the task it is about.
    pub fn gate_asks(&self) -> Vec<(pado_core::gate::Report, String)> {
        pado_core::gate::pending_all(&self.gate).into_iter().map(|report| {
            let title = self.tasks.iter().find(|t| t["id"].as_str() == report.space.as_deref()).and_then(|t| t["title"].as_str()).unwrap_or(i18n::t("ui.memory.kind.task")).chars().take(40).collect();
            (report, title)
        }).collect()
    }
    /// The user's answer to one. `remember`: in that task, don't ask again about this on this site.
    pub fn gate_answer(&mut self, id: &str, allow: bool, remember: bool) -> Result<(), String> {
        // A lead asking for another worker (`team_mcp`'s request_worker): once the user says yes,
        // the item it named is started, as if the user had handed it out.
        let worker = pado_core::gate::pending_all(&self.gate)
            .into_iter()
            .find(|r| r.id == id && r.kind == "team" && r.findings.first().is_some_and(|f| f.rule == "team-worker"))
            .and_then(|r| r.place.strip_prefix("item:").map(String::from));
        pado_core::gate::answer(&*self.host, &self.gate, id, allow, remember)?;
        match worker {
            Some(item) if allow => self.start_requested_worker(&item),
            _ => Ok(()),
        }
    }
    /// Starts the item a lead asked a worker for, from the board as it is on disk: the lead may
    /// have added the item over MCP since the board was read.
    fn start_requested_worker(&mut self, item: &str) -> Result<(), String> {
        let root = self.root.as_ref().ok_or(i18n::t("editor.folder.open_first"))?.to_string_lossy().to_string();
        self.board = board::board_load(&*self.host, &self.places, root)?.board;
        if !self.board.items.iter().any(|i| i.id == item && i.status == "todo") {
            return Err(i18n::tr!("work.tasks.item_not_ready", item = item));
        }
        self.assign(item)
    }
    /// Whose request is waiting for an answer. With several tasks running at once, the card must
    /// say which one is asking: it is not always the one on screen.
    pub fn asking(&self) -> Option<Asking> {
        let request = self.pending.as_ref()?;
        let (id, _) = self.runs.get(request["run"].as_str()?)?;
        let task = self.tasks.iter().find(|t| t["id"] == id.as_str())?;
        let copy = task["worktree"]["path"].as_str().filter(|_| task["worktree"]["state"] != "removed").map(PathBuf::from);
        // The path the tool names, when it names one.
        let named = ["file_path", "path", "notebook_path"].into_iter().find_map(|key| request["input"][key].as_str()).map(PathBuf::from).filter(|p| p.is_absolute());
        Some(Asking {
            task: id.clone(),
            title: task["title"].as_str().unwrap_or(i18n::t("ui.memory.kind.task")).chars().take(40).collect(),
            selected: self.selected.as_deref() == Some(id.as_str()),
            place: named.map(|path| path_place(&path, self.root.as_deref(), copy.as_deref())),
            behind: self.permissions.len(),
        })
    }
    pub fn permission(&mut self, allow: bool) -> Result<(), String> {
        let p = self.pending.take().ok_or(i18n::t("work.tasks.no_permission_request"))?;
        self.pending = self.permissions.pop_front();
        let run = p["run"].as_str().ok_or(i18n::t("work.tasks.no_task_id"))?;
        // How long the question waited is kept with the task and left out of its working time.
        if let (Some(asked), Some((task_id, _))) = (p["asked"].as_u64(), self.runs.get(run)) {
            if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == task_id.as_str()) {
                let waited = task["state"]["waitedMs"].as_u64().unwrap_or(0) + now().saturating_sub(asked);
                task["state"]["waitedMs"] = json!(waited);
            }
        }
        // An ACP agent is answered with one of the options it offered.
        if !p["acp"].is_null() {
            return agent::send(&self.state, run, crate::acp::answer(&p["request_id"], &p["acp"], allow));
        }
        let response = if allow {
            json!({"behavior":"allow","updatedInput":p["input"]})
        } else {
            json!({"behavior":"deny","message":i18n::t("work.tasks.user_denied")})
        };
        agent::send(&self.state,run,json!({"type":"control_response","response":{"subtype":"success","request_id":p["request_id"],"response":response}}).to_string())
    }
    pub fn poll(&mut self) -> bool {
        for kind in std::mem::take(&mut self.limit_seen) {
            self.note_limit_hit(&kind);
        }
        let mut changed = self.follow_board();
        changed |= self.supervise();
        changed |= self.login_poll();
        changed |= self.poll_imports();
        // A candidate's run ended, or a result was brought in: its count is old.
        if std::mem::take(&mut self.candidates_stale) {
            self.count_candidates();
            self.auto_check();
        }
        if let Some(Ok((newer, note))) = self.mcp_updates_rx.as_ref().map(|rx| rx.try_recv()) {
            self.mcp_updates_rx = None;
            self.mcp_updates = McpUpdates::Found(newer, note);
            changed = true;
        }
        // A search of the MCP registry: has it come.
        if let Some(came) = self.mcp_rx.as_ref().map(|rx| rx.try_recv()) {
            use std::sync::mpsc::TryRecvError;
            let done = match came {
                Ok(done) => Some(done),
                Err(TryRecvError::Disconnected) => Some(Err(i18n::t("work.tasks.search_stopped").into())),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(done) = done {
                self.mcp_rx = None;
                match done {
                    Ok(found) => self.mcp_search = McpSearch::Found(found),
                    Err(error) => {
                        self.mcp_search = McpSearch::Idle;
                        self.error = error;
                    }
                }
                changed = true;
            }
        }
        // A skill being fetched: has it come.
        if let Some(came) = self.skill_rx.as_ref().map(|rx| rx.try_recv()) {
            use std::sync::mpsc::TryRecvError;
            let done = match came {
                Ok(done) => Some(done),
                Err(TryRecvError::Disconnected) => Some(Err(i18n::t("work.tasks.skill_fetch_stopped").into())),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(done) = done {
                self.skill_rx = None;
                match done {
                    Ok(SkillStage::Done(note)) => {
                        self.skill_note = note;
                        self.skill_stage = SkillStage::Idle;
                    }
                    Ok(stage) => {
                        // With a procedure of that name already here: what taking it in would change.
                        self.skill_diff = match (&stage, self.library_at()) {
                            (SkillStage::Review(c), Ok((root, _))) => pado_core::library::diff_with(&root, c),
                            _ => String::new(),
                        };
                        self.skill_stage = stage;
                    }
                    Err(error) => {
                        self.skill_stage = SkillStage::Idle;
                        self.error = error;
                    }
                }
                changed = true;
            }
        }
        self.follow_plan();
        for _ in 0..128 {
            let Ok((event, p)) = self.rx.try_recv() else {
                break;
            };
            changed = true;
            if event == "native-profiles" {
                self.profiles_loading = false;
                if let Some(error) = p["error"].as_str() { self.error = error.into(); }
                else { self.profiles = serde_json::from_value(p["profiles"].clone()).unwrap_or_default(); }
                continue;
            }
            if event == "native-plan-brief" {
                if self.planning.as_deref() != p["token"].as_str() || self.root.as_ref().map(|r| json!(r)) != Some(p["root"].clone()) { continue; }
                self.planning = None;
                if let Some(brief) = p["brief"].as_str() {
                    let writable = self.writable;
                    let selected = self.selected.take();
                    self.writable = false;
                    let profile = std::mem::take(&mut self.profile);
                    let result = self.send_bounded(brief.into(), 64 * 1024, false);
                    self.writable = writable;
                    self.profile = profile;
                    if result.is_ok() {
                        self.planning = self.selected.clone();
                        if let Some(task) = self.tasks.iter_mut().find(|t| t["id"].as_str() == self.selected.as_deref()) {
                            task["title"] = json!(i18n::tr!("work.tasks.plan_title", v = p["goal"].as_str().unwrap_or("").chars().take(24).collect::<String>()));
                        }
                    } else { self.selected = selected; self.error = result.unwrap_err(); }
                } else { self.error = i18n::tr!("work.tasks.plan_prompt_failed", v = p["error"]); }
                continue;
            }
            if event == "native-share" {
                self.share_pending = false;
                let stamp = self.root.as_ref().map(|root| format!("{}:{}", root.display(), serde_json::to_string(&self.board).unwrap())).unwrap_or_default();
                if p["stamp"].as_str() != Some(&stamp) {
                    self.error = i18n::t("work.tasks.share_changed").into();
                    continue;
                }
                if let Some(error) = p["error"].as_str() {
                    self.error = i18n::tr!("work.tasks.share_failed", error = error);
                    continue;
                }
                let title = |id: &str| self.board.items.iter().find(|i| i.id == id).map(|i| i.title.clone()).unwrap_or_default();
                let given = p["result"]["given"].as_array().into_iter().flatten().filter_map(|g| {
                    let (id, agent) = (g["id"].as_str()?, g["agent"].as_str()?);
                    let code = g["code"].as_str().unwrap_or("");
                    let left: Vec<&str> = g["left"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    if left.is_empty() {
                        return Some((id.to_string(), title(id), agent.to_string(), code.to_string()));
                    }
                    // The next agent is told what it starts from, and so is the user before it starts.
                    let note = i18n::tr!("work.tasks.resume_note", v = left.join(", "));
                    Some((id.to_string(), i18n::tr!("work.tasks.resume_title", title = title(id), n = left.len()), agent.to_string(), format!("{note}\n\n{code}")))
                }).collect();
                let held = p["result"]["held"].as_array().into_iter().flatten().filter_map(|h| Some((title(h["id"].as_str()?), h["why"].as_str()?.to_string()))).collect();
                self.share = Some(ShareOut { stamp, given, held });
                // Asked for by "다음 일 자동": the user turned that on, so it starts without
                // being shown, and what waits is not left on screen as a question.
                if std::mem::take(&mut self.share_auto) {
                    if let Err(error) = self.share_start() {
                        self.error = error;
                    }
                    self.share = None;
                }
                continue;
            }
            if event == "native-plan-check" {
                self.plan_pending = false;
                let stamp = self.root.as_ref().map(|root| format!("{}:{}", root.display(), serde_json::to_string(&self.board).unwrap())).unwrap_or_default();
                if p["stamp"].as_str() != Some(&stamp) {
                    if p["assign"].is_string() { self.error = i18n::t("work.tasks.assign_changed").into(); }
                    continue;
                }
                self.plan_stamp = stamp;
                if let Some(error) = p["error"].as_str() { self.error = i18n::tr!("work.tasks.plan_check_failed", error = error); continue; }
                self.plan_problems = p["result"]["problems"].as_array().cloned().unwrap_or_default();
                if let Some(id) = p["assign"].as_str() {
                    if let Some(stop) = p["result"]["stop"].as_str() { self.error = stop.into(); }
                    else if let Err(error) = self.assign_checked(id, p["result"]["code"].as_str().unwrap_or(""), None) { self.error = error; }
                }
                continue;
            }
            if event == "workspace-loaded" {
                if p["root"].as_str().is_some_and(|root| {
                    self.root
                        .as_ref()
                        .is_none_or(|r| r.to_string_lossy() != root)
                }) {
                    continue;
                }
                self.loading = false;
                if let Some(e) = p["error"].as_str() {
                    self.error = e.into();
                    continue;
                }
                self.tasks = p["tasks"].as_array().cloned().unwrap_or_default();
                self.tasks
                    .sort_by_key(|t| std::cmp::Reverse(t["createdAt"].as_u64().unwrap_or(0)));
                self.tasks.truncate(200);
                self.board = serde_json::from_value(p["board"].clone()).unwrap_or_default();
                self.flow = serde_json::from_value(p["flow"].clone()).unwrap_or_default();
                self.profiles = serde_json::from_value(p["profiles"].clone()).unwrap_or_default();
                // A profile kept from last time that is no longer there is let go, not left to fail a task.
                if p["profiles_error"].is_null() && !self.profile.is_empty() && !self.profiles.iter().any(|profile| profile.id == self.profile) {
                    self.choose_profile("");
                }
                if let Some(error) = p["profiles_error"].as_str() { self.error = error.into(); }
                self.tests = serde_json::from_value(p["tests"].clone()).unwrap_or_default();
                self.copy_ok = p["copies"].as_bool().unwrap_or(false);
                self.leftovers = p["leftovers"].as_array().into_iter().flatten().filter_map(|w| Some((w[0].as_str()?.to_string(), w[1].as_str()?.to_string()))).collect();
                self.leftover_note.clear();
                self.copy_new &= self.copy_ok;
                // An apply or a trial that was running when the app closed did not finish.
                for task in self.tasks.iter_mut().filter(|t| matches!(t["worktree"]["state"].as_str(), Some("applying" | "trying"))) {
                    task["worktree"]["state"] = json!("open");
                }
                self.installed = p["installed"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| Some((v[0].as_str()?.into(), v[1].as_bool()?)))
                    .collect();
                self.dispatch = p["root"].as_str().map(|root| pado_core::dispatch::load(&*self.host, root)).unwrap_or_default();
                continue;
            }
            if event == "native-city" {
                if p["version"].as_u64() == Some(self.city_version) {
                    self.city = p["result"].clone();
                }
                continue;
            }
            if event == "native-chart" {
                if p["version"].as_u64() == Some(self.chart_version) {
                    self.chart = p["result"].clone();
                }
                continue;
            }
            if event == "native-review-files" {
                if p["id"].as_str() == self.selected.as_deref() {
                    self.review_files = serde_json::from_value(p["files"].clone()).unwrap_or_default();
                    self.revert_armed = None;
                }
                continue;
            }
            if event == "native-turn-committed" {
                self.committing = false;
                match p["commit"].as_str() {
                    Some(commit) => {
                        self.turn_note = i18n::tr!("review.next.committed", commit = commit);
                        self.request_review();
                    }
                    None => self.error = p["error"].as_str().unwrap_or("").to_string(),
                }
                continue;
            }
            if event == "native-folder-changes" {
                self.folder_files = serde_json::from_value(p["files"].clone()).unwrap_or_default();
                self.folder_total = p["total"].as_u64().unwrap_or(0) as usize;
                continue;
            }
            if event == "native-review" {
                if p["id"].as_str() == self.selected.as_deref() {
                    self.review = p["text"].as_str().unwrap_or("").into();
                }
                continue;
            }
            if event == "native-storage-auto" {
                self.cleaned = i18n::tr!("work.tasks.cleaned_start", v = p["profiles"].as_u64().unwrap_or(0), v2 = crate::native_ui::size_text(p["bytes"].as_u64().unwrap_or(0)));
                continue;
            }
            if event == "native-turn-tests" {
                self.retesting = None;
                let root = self.root.as_ref().map(|r| r.to_string_lossy().to_string());
                if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == p["task"]) {
                    if let Some(check) = task["state"]["items"].as_array_mut().and_then(|items| items.iter_mut().find(|i| i["kind"] == "check" && i["id"] == p["check"])) {
                        check["test"] = p["test"].clone();
                    }
                    self.candidates_stale |= task["compare"]["group"].is_string();
                    if let Some(root) = root {
                        if let Err(error) = save(&*self.host, &root, task) {
                            self.error = error;
                        }
                    }
                }
                continue;
            }
            if event == "native-auto-check" {
                self.auto_checked(&p);
                continue;
            }
            if event == "native-turn-review" {
                self.reviewing = None;
                let root = self.root.as_ref().map(|r| r.to_string_lossy().to_string());
                if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == p["task"]) {
                    let reviewer = p["reviewer"].as_str().unwrap_or("").to_string();
                    let rule = format!("review-{reviewer}");
                    if let Some(check) = task["state"]["items"].as_array_mut().and_then(|items| items.iter_mut().find(|i| i["kind"] == "check" && i["id"] == p["check"])) {
                        match p["findings"].as_array() {
                            Some(found) => {
                                let mut all: Vec<Value> = check["findings"].as_array().cloned().unwrap_or_default().into_iter().filter(|f| f["rule"] != rule.as_str()).collect();
                                all.extend(found.iter().cloned());
                                check["findings"] = json!(all);
                                check["review"] = json!({"state": "done", "reviewer": reviewer});
                            }
                            None => check["review"] = json!({"state": "error", "reviewer": reviewer, "message": p["error"]}),
                        }
                    }
                    self.candidates_stale |= task["compare"]["group"].is_string();
                    if let Some(root) = root {
                        if let Err(error) = save(&*self.host, &root, task) {
                            self.error = error;
                        }
                    }
                }
                continue;
            }
            if event == "native-files-written" {
                let files: Vec<(String, Vec<(u32, u32)>)> = p["files"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|f| (f.to_string(), vec![])).collect();
                self.files.record_write(p["task"].as_str().unwrap_or(""), &files);
                continue;
            }
            if event == "native-turn-end" {
                let root = self.root.as_ref().map(|r| r.to_string_lossy().to_string());
                // Not when the task has gone on to another turn meanwhile.
                if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == p["task"]).filter(|t| !matches!(t["state"]["status"].as_str(), Some("running" | "starting" | "waiting"))) {
                    task["state"]["nativeSnapshotEnd"] = p["tree"].clone();
                    if let Some(root) = root {
                        if let Err(error) = save(&*self.host, &root, task) {
                            self.error = error;
                        }
                    }
                }
                continue;
            }
            if event == "native-turn-check" {
                let root = self.root.as_ref().map(|r| r.to_string_lossy().to_string());
                if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == p["task"]) {
                    let mut check = p["check"].clone();
                    check["kind"] = json!("check");
                    check["id"] = json!(format!("n-{}", now()));
                    check["status"] = json!("done");
                    append(task, check);
                    self.candidates_stale |= task["compare"]["group"].is_string();
                    if let Some(root) = root {
                        if let Err(error) = save(&*self.host, &root, task) {
                            self.error = error;
                        }
                    }
                }
                continue;
            }
            if event == "native-candidates" {
                for row in p["rows"].as_array().into_iter().flatten() {
                    if let Some(task) = row[0].as_str() {
                        self.candidate_files.insert(task.to_string(), row[1].as_u64().map(|n| n as usize));
                        if row[2].is_object() {
                            self.candidate_marks.insert(task.to_string(), row[2].clone());
                        }
                    }
                }
                // Only the tasks that are still there are kept.
                let known: std::collections::HashSet<&str> = self.tasks.iter().filter_map(|t| t["id"].as_str()).collect();
                self.candidate_files.retain(|task, _| known.contains(task.as_str()));
                self.candidate_marks.retain(|task, _| known.contains(task.as_str()));
                continue;
            }
            if event == "native-copies" {
                self.surveying = false;
                if self.root.as_ref().map(|r| r.to_string_lossy().to_string()).as_deref() == p["root"].as_str() {
                    self.copy_survey = serde_json::from_value(p["rows"].clone()).ok();
                }
                continue;
            }
            if event == "native-storage" {
                self.measuring = false;
                self.storage = Some((serde_json::from_value(p["parts"].clone()).unwrap_or_default(), serde_json::from_value(p["plan"].clone()).unwrap_or_default()));
                self.storage_folders = serde_json::from_value(p["folders"].clone()).unwrap_or_default();
                if let Ok(done) = serde_json::from_value::<pado_core::storage::Cleaned>(p["cleaned"].clone()) {
                    self.cleaned = i18n::tr!("work.tasks.cleaned", removed = done.removed, v = crate::native_ui::size_text(done.bytes), v2 = if done.kept.is_empty() { String::new() } else { i18n::tr!("work.tasks.cleaned_kept", n = done.kept.len()) });
                }
                if let Some(error) = p["error"].as_str() {
                    self.error = error.into();
                }
                continue;
            }
            if event == "native-together" {
                self.checking_together = false;
                if self.root.as_ref().map(|r| r.to_string_lossy().to_string()).as_deref() != p["root"].as_str() {
                    continue;
                }
                self.together = Some(Together {
                    at: now(),
                    stale: p["stale"].as_array().into_iter().flatten().filter_map(|s| Some((s["item"].as_str()?.to_string(), s["said"].as_array()?.iter().filter_map(|l| l.as_str().map(String::from)).collect()))).collect(),
                    tests: p["tests"]["line"].as_str().unwrap_or("").to_string(),
                    output: p["tests"]["output"].as_str().unwrap_or("").to_string(),
                    failed: p["tests"]["failed"] == true,
                    mixed: p["mixed"].as_u64().unwrap_or(0) as usize,
                });
                continue;
            }
            if event == "native-committed" {
                if self.root.as_ref().map(|r| r.to_string_lossy().to_string()).as_deref() != p["root"].as_str() {
                    continue;
                }
                if let Some(item) = p["item"].as_str().and_then(|id| self.board.items.iter_mut().find(|i| i.id == id)) {
                    match (p["commit"].as_str(), p["error"].as_str()) {
                        (Some(commit), _) => item.commit = commit.chars().take(40).collect(),
                        (_, Some(error)) => item.reason = i18n::tr!("work.tasks.commit_failed", v = error.chars().take(300).collect::<String>()),
                        _ => {}
                    }
                }
                if let Err(error) = self.save_board() {
                    self.error = error;
                }
                self.hand_next();
                continue;
            }
            if event == "native-settled" {
                let (Some(id), Some(root)) = (p["task"].as_str(), self.root.as_ref()) else { continue };
                if p["root"].as_str() != Some(&*root.to_string_lossy()) {
                    continue;
                }
                let list = |key: &str| p[key].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect::<Vec<_>>();
                let (files, untested) = (list("changed"), list("untested"));
                let breaches: Vec<(String, String, bool)> = p["breaches"].as_array().into_iter().flatten().filter_map(|b| Some((b["item"].as_str()?.to_string(), b["text"].as_str()?.to_string(), b["conflict"] == true))).collect();
                let tests = {
                    use pado_board::rules::Tests;
                    let text = |key: &str| p["tests"][key].as_str().unwrap_or("").to_string();
                    match p["tests"]["state"].as_str() {
                        Some("pass") => Tests::Pass { command: text("command"), seconds: p["tests"]["seconds"].as_u64().unwrap_or(0) },
                        Some("fail") => Tests::Fail { command: text("command"), output: text("output") },
                        Some("timeout") => Tests::Timeout { command: text("command") },
                        Some("error") => Tests::Error { message: text("message") },
                        _ => Tests::None,
                    }
                };
                // None when the look could not be taken (the files' start wasn't known).
                let check: Option<Vec<pado_board::scoring::Finding>> = p["check"].as_array().map(|list| {
                    list.iter().filter_map(|f| {
                        let level = match f["level"].as_str()? {
                            "danger" => pado_board::scoring::Level::Danger,
                            "warn" => pado_board::scoring::Level::Warn,
                            _ => pado_board::scoring::Level::Info,
                        };
                        Some(pado_board::scoring::Finding { level, rule: f["rule"].as_str()?.into(), text: f["text"].as_str()?.into() })
                    }).collect()
                });
                // What the other agent said, on the second pass; nothing on the first.
                let reviewer = self.flow.cross_review.clone();
                let said: Option<Result<Vec<pado_board::scoring::Finding>, String>> = match p["review"]["state"].as_str() {
                    Some("done") => Some(Ok(pado_board::check::review_findings(&reviewer, p["review"]["answer"].as_str().unwrap_or("")))),
                    Some(_) => Some(Err(p["review"]["message"].as_str().unwrap_or(i18n::t("work.tasks.unknown_error")).to_string())),
                    None => None,
                };
                let review_arg = || said.as_ref().map(|r| r.as_ref().map(Vec::as_slice).map_err(String::as_str));
                // Another vendor reads the diff: never the one that wrote it.
                let worker = self.tasks.iter().find(|t| t["id"] == id).and_then(|t| t["agent"]["kind"].as_str()).unwrap_or("").to_string();
                let diff = p["diff"].as_str().unwrap_or("").to_string();
                let can_review = said.is_none() && !reviewer.is_empty() && reviewer != worker && !diff.trim().is_empty();
                let mut ask_review = false;
                // What the items under review asked for, for the reviewer to read the diff against.
                let mut asked: Vec<String> = vec![];
                let mut done: Vec<String> = vec![];
                let mut back: Vec<(String, String)> = vec![];
                let mut judged: Vec<pado_core::supervise::Entry> = vec![];
                let answer = self.tasks.iter().find(|t| t["id"] == id).and_then(|t| t["state"]["items"].as_array().into_iter().flatten().rev().filter(|i| i["kind"] == "text").find_map(|i| i["text"].as_str().map(String::from))).unwrap_or_default();
                if let (Ok(board), Ok(flow)) = (recast::<_, pado_board::Board>(&self.board), recast::<_, pado_board::Flow>(&self.flow)) {
                    for item in board.items.iter().filter(|i| i.session == id && i.status == pado_board::Status::Doing) {
                        let (mut settled, bounce) = settle(item, &board, &flow, &answer, &tests, check.as_deref(), review_arg(), &files, &untested, now());
                        // It costs the other agent's tokens, so only work that got past the tests is read.
                        let past_tests = bounce.is_none() && (settled.status == pado_board::Status::Done || (settled.status == pado_board::Status::Review && !matches!(settled.stopped, Some(pado_board::Stage::Tests | pado_board::Stage::Result))));
                        if can_review && past_tests {
                            ask_review = true;
                            asked.push(pado_board::rules::requirement(item));
                            if let Some(slot) = self.board.items.iter_mut().find(|i| i.id == item.id) {
                                slot.reason = i18n::tr!("work.tasks.reviewing", v = if reviewer == "codex" { "Codex" } else { "Claude Code" });
                            }
                            continue;
                        }
                        // What the rules made of it is kept, the reviewer's turn aside.
                        judged.push(pado_core::supervise::judged(item, &settled, bounce.is_some(), now()));
                        if let Some(text) = bounce {
                            back.push((item.id.clone(), text));
                        }
                        if settled.status == pado_board::Status::Done {
                            done.push(item.id.clone());
                        }
                        // A declaration other code takes was reshaped: said while the item is still open.
                        let mine: Vec<&(String, String, bool)> = breaches.iter().filter(|b| b.0 == item.id).collect();
                        if settled.status == pado_board::Status::Review {
                            for (i, (_, text, _)) in mine.iter().enumerate().take(5) {
                                settled.signals.insert(i, i18n::tr!("work.tasks.signal_caution", v = text.chars().take(190).collect::<String>()));
                            }
                            if mine.iter().any(|b| b.2) {
                                settled.reason = i18n::t("work.tasks.contract_changed").into();
                                settled.stopped = Some(pado_board::Stage::Danger);
                            }
                            settled.signals.truncate(10);
                        }
                        if let Some(error) = p["error"].as_str() {
                            settled.signals.insert(0, i18n::tr!("work.tasks.signal_unread", v = error.chars().take(120).collect::<String>()));
                        }
                        if let (Ok(settled), Some(slot)) = (recast::<_, board::Item>(&settled), self.board.items.iter_mut().find(|i| i.id == item.id)) {
                            *slot = settled;
                        }
                    }
                }
                // The same event comes back with the reviewer's answer in it, and is judged again then.
                if ask_review {
                    let (host, mut again, cwd, asked) = (self.host.clone(), p.clone(), root.to_string_lossy().to_string(), asked.join("\n\n"));
                    std::thread::spawn(move || {
                        again["review"] = match pado_core::crossreview::run(&cwd, &reviewer, Some(&asked), &diff) {
                            Ok(answer) => json!({"state": "done", "answer": answer.chars().take(20_000).collect::<String>()}),
                            Err(error) => json!({"state": "error", "message": error}),
                        };
                        again["diff"] = Value::Null;
                        host.emit("native-settled", again);
                    });
                }
                for entry in judged {
                    self.supervisor_note(entry);
                }
                // Work done in a copy comes into the folder first; its commit and the next item follow that.
                let mut closed = false;
                for id in done {
                    closed |= !self.close_item(&id);
                }
                if !ask_review && self.finished_together() >= 2 {
                    self.check_together(false);
                }
                if closed {
                    self.hand_next();
                }
                // Work that didn't pass goes back to the session that did it, with only what failed.
                let task = id.to_string();
                for (item, text) in back {
                    self.selected = Some(task.clone());
                    if let Err(error) = self.send(text) {
                        if let Some(item) = self.board.items.iter_mut().find(|i| i.id == item) {
                            item.status = "review".into();
                            item.waiting = now();
                            item.reason = i18n::tr!("work.tasks.return_failed", error = error, reason = item.reason);
                        }
                    }
                }
                if let Err(error) = self.save_board() {
                    self.error = error;
                }
                continue;
            }
            // A held browser action is waiting for an answer: the panel comes forward.
            if event == "gate-ask" {
                self.open = true;
                continue;
            }
            if event == "gate-done" {
                continue;
            }
            if event == "native-skill-note" {
                self.skill_note = p["note"].as_str().unwrap_or("").chars().take(600).collect();
                continue;
            }
            if event == "native-market-added" {
                if let Some(repo) = p["repo"].as_str().filter(|r| !self.markets.iter().any(|m| m.eq_ignore_ascii_case(r))) {
                    self.markets.push(repo.to_string());
                    if let Err(error) = self.keep_markets() {
                        self.error = error;
                    }
                }
                continue;
            }
            if event == "native-flow" {
                let short = |v: &Value, most: usize| v.as_str().unwrap_or("").chars().take(most).collect::<String>();
                if let Some(run) = self.flow_run.as_mut() {
                    let step = &p["step"];
                    if !step.is_null() && run.steps.len() < 200 {
                        let how = match step["status"].as_str() { Some("ok") => i18n::t("work.tasks.flow.step_ok").to_string(), Some("refused") => i18n::t("work.tasks.flow.step_refused").to_string(), Some("failed") => i18n::tr!("work.tasks.flow.step_failed", short = short(&step["error"], 200)), _ => String::new() };
                        run.steps.push(format!("{}. {}{}", step["n"].as_u64().unwrap_or(0), short(&step["what"], 200), if how.is_empty() { String::new() } else { format!(" · {how}") }));
                    } else if let Some(error) = p["error"].as_str() {
                        run.done = Some((false, error.chars().take(600).collect()));
                    } else if !p["done"].is_null() {
                        let done = &p["done"];
                        let ok = done["ok"] == true;
                        let said = if ok { let result = short(&done["result"], 600); if result.is_empty() { i18n::tr!("work.tasks.flow.done", v = done["steps"].as_u64().unwrap_or(0)) } else { i18n::tr!("work.tasks.flow.done_result", v = done["steps"].as_u64().unwrap_or(0), result = result) } } else if done["refused"] == true { i18n::tr!("work.tasks.flow.stopped", short = short(&done["error"], 400)) } else { i18n::tr!("work.tasks.flow.failed_at", v = done["failedStep"].as_u64().unwrap_or(0), short = short(&done["error"], 400)) };
                        run.done = Some((ok, said));
                    }
                }
                continue;
            }
            if event == "native-desktop-fetch" {
                self.desktop_fetching = false;
                match p["error"].as_str() {
                    Some(error) => self.error = error.into(),
                    None => {
                        // Fetched to be used: on for the next runs.
                        self.desktop = true;
                        self.error.clear();
                    }
                }
                continue;
            }
            if event == "native-models" {
                self.models_reading = false;
                match (p["kind"].as_str(), p["error"].as_str()) {
                    (_, Some(error)) => self.error = error.into(),
                    (Some(kind), None) => {
                        let models: Vec<(String, String)> = serde_json::from_value(p["models"].clone()).unwrap_or_default();
                        if models.is_empty() {
                            self.error = i18n::t("work.tasks.no_models").into();
                        } else {
                            self.agent_models.insert(kind.into(), models);
                        }
                    }
                    _ => {}
                }
                continue;
            }
            if event == "native-acp" {
                if let Some(run) = p["run"].as_str() {
                    let mut turn = crate::acp::Run::new(p["prompt"].as_str().unwrap_or("").into(), p["resume"].as_str().map(String::from), p["read_only"] == true);
                    turn.model = p["model"].as_str().map(String::from);
                    turn.agent = p["agent"].as_str().unwrap_or("").into();
                    self.acp.insert(run.into(), turn);
                }
                continue;
            }
            if event == "native-leftovers" {
                if self.root.as_ref().map(|r| r.to_string_lossy().to_string()).as_deref() == p["root"].as_str() {
                    self.leftover_note = p["text"].as_str().unwrap_or("").into();
                    if p["problem"] == true {
                        self.error = self.leftover_note.clone();
                    }
                    // Something stayed behind: look again at what is left.
                    if p["again"] == true {
                        if let Some(root) = self.root.clone() {
                            let owned: Vec<String> = self.tasks.iter().filter(|t| t["worktree"]["state"] != "removed").filter_map(|t| t["worktree"]["path"].as_str().map(String::from)).collect();
                            self.leftovers = pado_core::worktree::leftovers(&*self.host, &root.to_string_lossy(), &owned).unwrap_or_default().into_iter().map(|w| (w.path, w.base)).collect();
                        }
                    }
                }
                continue;
            }
            if event == "native-copy" {
                if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == p["task"]) {
                    task["worktree"] = p["worktree"].clone();
                    task["agent"]["cwd"] = p["cwd"].clone();
                }
                continue;
            }
            if event == "native-trial" {
                self.tried_copy(&p);
                continue;
            }
            if event == "native-copy-applied" {
                let Some(id) = p["task"].as_str().map(str::to_string) else { continue };
                self.candidates_stale = true;
                let patch = match p["error"].as_str() {
                    Some(error) => json!({"state": "open", "result": {"tone": "error", "text": i18n::tr!("work.tasks.apply.failed", error = error)}}),
                    None => {
                        let (files, conflicts) = (p["files"].as_array().map_or(0, Vec::len), p["conflicts"].as_array().cloned().unwrap_or_default());
                        let result = if files == 0 {
                            json!({"tone": "info", "text": i18n::t("work.tasks.apply.nothing")})
                        } else if !conflicts.is_empty() {
                            json!({"tone": "error", "text": i18n::tr!("work.tasks.apply.folder_conflicts", files = files, n = conflicts.len(), v = conflicts.iter().filter_map(Value::as_str).take(20).collect::<Vec<_>>().join(", "))})
                        } else {
                            json!({"tone": "info", "text": i18n::tr!("work.tasks.apply.done", files = files)})
                        };
                        let applied = self.tasks.iter().find(|t| t["id"] == *id).and_then(|t| t["worktree"]["applied"].as_u64()).unwrap_or(0) + u64::from(files > 0);
                        json!({"state": "open", "base": p["base"], "result": result, "applied": applied})
                    }
                };
                self.patch_copy(&id, patch);
                if p["error"].is_null() && p["files"].as_array().is_some_and(|f| !f.is_empty()) && p["conflicts"].as_array().is_none_or(|c| c.is_empty()) {
                    self.note_direct(&id, true, "brought-in");
                }
                // A board item closed on this work: with it in the folder, its files are committed
                // and the copy, now holding nothing the folder lacks, goes. Trouble bringing it in
                // puts the item back in front of the user.
                if let Some(item) = p["item"].as_str().map(str::to_string) {
                    let conflicts: Vec<&str> = p["conflicts"].as_array().into_iter().flatten().filter_map(Value::as_str).take(20).collect();
                    if let Some(error) = p["error"].as_str() {
                        self.copy_trouble(&item, i18n::tr!("work.tasks.board_apply_failed", v = error.chars().take(300).collect::<String>()));
                    } else if !conflicts.is_empty() {
                        self.copy_trouble(&item, i18n::tr!("work.tasks.board_apply_conflicts", v = conflicts.join(", ")));
                    } else {
                        let commits = self.board.commit && self.board.items.iter().any(|i| i.id == item && i.commit.is_empty() && i.changed.iter().any(|f| !f.starts_with('/') && !f.contains(':')));
                        self.commit_item(&item);
                        if !self.board.items.iter().any(|i| i.session == id && i.id != item && matches!(i.status.as_str(), "doing" | "review")) {
                            if let Err(error) = self.remove_copy(&id) {
                                self.error = error;
                            }
                        }
                        // The next item's copy starts at the latest commit: after this one's, when there is one.
                        if !commits {
                            self.hand_next();
                        }
                    }
                }
                continue;
            }
            if event == "native-snapshot" {
                if let (Some(run), Some(s)) = (p["run"].as_str(), p["snapshot"].as_str()) {
                    self.snapshots.insert(run.into(), s.into());
                    if let Some((id, _)) = self.runs.get(run) {
                        if let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == *id) {
                            task["state"]["nativeSnapshot"] = json!(s);
                            task["state"]["nativeSnapshotEnd"] = Value::Null;
                        }
                    }
                }
                continue;
            }
            let Some(run) = p["id"].as_str() else {
                continue;
            };
            let Some((id, kind)) = self.runs.get(run).cloned() else {
                continue;
            };
            let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == id) else {
                continue;
            };
            if event == "agent-line" {
                self.agent_log.push(&id, p["line"].as_str().unwrap_or(""));
                let Ok(message) = serde_json::from_str::<Value>(p["line"].as_str().unwrap_or(""))
                else {
                    continue;
                };
                // An agent that says how much of its limit is used: kept as it said it.
                if let Some(windows) = pado_core::limits::reported_in(&message, now()) {
                    if let Some((_, kind)) = self.runs.get(run) {
                        self.limit_reported.insert(kind.clone(), windows);
                    }
                }
                // An agent that speaks ACP: its line becomes things to do (acp.rs).
                if let Some(turn) = self.acp.get_mut(run) {
                    use crate::acp::Step;
                    for step in crate::acp::step(turn, &message) {
                        match step {
                            Step::Send(line) => {
                                let _ = agent::send(&self.state, run, line);
                            }
                            Step::Text(text) => {
                                // Its words arrive in pieces: they continue the text being shown.
                                let last = task["state"]["items"].as_array_mut().and_then(|items| items.last_mut()).filter(|last| turn.streaming && last["kind"] == "text");
                                match last {
                                    Some(last) => last["text"] = json!(format!("{}{}", last["text"].as_str().unwrap_or(""), text).chars().take(16000).collect::<String>()),
                                    None => append(task, text_item(&text, "text")),
                                }
                                turn.streaming = true;
                                task["state"]["status"] = json!("running");
                            }
                            Step::Tool(text) => {
                                turn.streaming = false;
                                append(task, text_item(&format!("· {text}"), "notice"));
                            }
                            Step::Read(paths) => {
                                // Only in the open folder: a copy's files are its own.
                                if let (Some(root), false) = (self.root.as_deref(), matches!(task["worktree"]["state"].as_str(), Some("new" | "open"))) {
                                    for rel in paths.iter().filter_map(|p| in_folder(root, p)) {
                                        self.files.record_read(&id, &rel);
                                    }
                                }
                            }
                            Step::Wrote(paths) => {
                                if let Some(root) = self.root.as_deref() {
                                    self.turn_files.wrote(run, &paths.iter().filter_map(|p| in_folder(root, p)).collect::<Vec<_>>());
                                }
                            }
                            Step::Ask(mut ask) => {
                                ask["run"] = json!(run);
                                // When it was asked: the wait for an answer is the user's time, not the agent's.
                                ask["asked"] = json!(now());
                                if self.permissions.len() >= 32 || ask["input"].to_string().len() > 128 * 1024 {
                                    let _ = agent::send(&self.state, run, crate::acp::answer(&ask["request_id"], &ask["acp"], false));
                                } else if self.pending.is_none() {
                                    self.pending = Some(ask);
                                } else {
                                    self.permissions.push_back(ask);
                                }
                                task["state"]["status"] = json!("waiting");
                            }
                            Step::Session(session) => task["state"]["sessionId"] = json!(session),
                            Step::Models(offered) => {
                                self.agent_models.insert(kind.clone(), offered);
                            }
                            Step::Done { stop, usage } => {
                                add_usage(task, &usage);
                                match stop.as_str() {
                                    "refusal" => append(task, text_item(i18n::t("work.tasks.refused"), "notice")),
                                    "max_tokens" | "max_turn_requests" => append(task, text_item(i18n::t("work.tasks.limit_stopped"), "notice")),
                                    _ => {}
                                }
                                // The turn is over; the agent's process is ended, which closes the run.
                                agent::kill(&self.state, run);
                            }
                            Step::Failed(error) => {
                                task["state"]["status"] = json!("error");
                                append(task, text_item(&error, "notice"));
                                agent::kill(&self.state, run);
                            }
                        }
                    }
                }
                if matches!(message["type"].as_str(), Some("turn.failed" | "error"))
                    || message["is_error"] == true
                {
                    task["state"]["status"] = json!("error");
                    // Said once: Codex tells the same failure in two lines, one of them without a text.
                    let said = error_text(&message);
                    if pado_core::limits::is_limit_message(&said) {
                        if let Some(kind) = task["agent"]["kind"].as_str() {
                            self.limit_seen.push(kind.to_string());
                        }
                    }
                    let repeated = task["state"]["items"].as_array().and_then(|items| items.last()).is_some_and(|last| last["text"].as_str() == Some(said.as_str()));
                    if !said.is_empty() && !repeated {
                        append(task, text_item(&said, "notice"));
                    }
                }
                if let Some(session) = message["session_id"]
                    .as_str()
                    .or(message["thread_id"].as_str())
                {
                    task["state"]["sessionId"] = json!(session);
                }
                if message["type"] == "control_request"
                    && message["request"]["subtype"] == "can_use_tool"
                {
                    let ask = json!({"run":run,"request_id":message["request_id"],"tool":message["request"]["tool_name"],"input":message["request"]["input"],"asked":now()});
                    if self.permissions.len() >= 32 || ask["input"].to_string().len() > 128 * 1024 {
                        let _=agent::send(&self.state,run,json!({"type":"control_response","response":{"subtype":"success","request_id":message["request_id"],"response":{"behavior":"deny","message":i18n::t("work.tasks.permission_timeout")}}}).to_string());
                    } else if self.pending.is_none() {
                        self.pending = Some(ask);
                    } else {
                        self.permissions.push_back(ask);
                    }
                    task["state"]["status"] = json!("waiting");
                }
                for text in output_text(&message, &kind) {
                    append(task, text_item(&text, "text"));
                }
                // What it read, so it is told when another task changes one of those files.
                if let (Some(root), false) = (self.root.as_deref(), matches!(task["worktree"]["state"].as_str(), Some("new" | "open"))) {
                    for rel in read_paths(&message).iter().filter_map(|p| in_folder(root, p)) {
                        self.files.record_read(&id, &rel);
                    }
                }
                if let Some(root) = self.root.as_deref() {
                    self.turn_files.wrote(run, &wrote_paths(&message).iter().filter_map(|p| in_folder(root, p)).collect::<Vec<_>>());
                }
                // What the turn cost, as each agent reports it at the end of a turn.
                if (kind == "claude" && message["type"] == "result") || (kind == "codex" && message["type"] == "turn.completed") {
                    add_usage(task, &message["usage"]);
                }
                if kind == "claude" && message["type"] == "result" {
                    // Claude Code says what the turn cost, and which model did the work.
                    if let Some(cost) = message["total_cost_usd"].as_f64() {
                        task["state"]["turnCost"] = json!(cost);
                    }
                    if let Some(model) = message["modelUsage"].as_object().and_then(|m| m.keys().next()) {
                        task["state"]["turnModel"] = json!(model);
                    }
                    agent::close_input(&self.state, run);
                }
            } else if event == "agent-exit" || event == "native-failed" {
                self.busy.remove(&id);
                // What the turn took, under it in the conversation.
                if let Some(start) = task["state"]["turnStart"].as_u64() {
                    let record = crate::usage::turn_record(now().saturating_sub(start) / 1000, &task["state"]["turnTokens"], &task["state"]["tokens"], task["state"]["turnModel"].as_str().unwrap_or(""), task["state"]["turnCost"].as_f64());
                    task["state"]["turnStart"] = Value::Null;
                    append(task, record);
                }
                self.candidates_stale |= task["compare"]["group"].is_string();
                self.runs.remove(run);
                let stopped = self.cancelled.remove(run).is_some_and(|c| c.load(Ordering::Relaxed));
                let snapshot = self.snapshots.remove(run).or_else(|| task["state"]["nativeSnapshot"].as_str().map(String::from));
                // Another task worked in the same folder meanwhile: what changed is split by who said they wrote it.
                let scope = self.turn_files.end(run);
                self.permissions.retain(|p| p["run"] != run);
                if self.pending.as_ref().is_some_and(|p| p["run"] == run) {
                    self.pending = self.permissions.pop_front();
                }
                // An ACP turn that ended properly had its process ended by us: not a failure.
                let finished = self.acp.remove(run).is_some_and(|turn| turn.done);
                let said = task["state"]["status"] == "error";
                let failed = event == "native-failed"
                    || (p["code"].as_i64().is_some_and(|n| n != 0) && !finished)
                    || said;
                task["state"]["status"] = json!(if failed { "error" } else { "idle" });
                // What went wrong is already on screen when the turn itself said it: the process
                // ending after that adds nothing, unless it has words of its own.
                let nothing_more = said && !stopped && [&p["error"], &p["stderr"]].iter().all(|text| text.as_str().is_none_or(|t| t.trim().is_empty()));
                if failed && !nothing_more {
                    append(
                        task,
                        text_item(
                            // A stop the user asked for is said as that, not as an empty error.
                            Some(i18n::t("work.tasks.stopped_dot")).filter(|_| stopped)
                                .or(p["error"].as_str().filter(|e| !e.trim().is_empty()))
                                .or(p["stderr"].as_str().filter(|e| !e.trim().is_empty()))
                                .unwrap_or(i18n::t("work.tasks.agent_error")),
                            "notice",
                        ),
                    );
                }
                if self.planning.as_deref() == Some(&id) {
                    let answer = task["state"]["items"].as_array().into_iter().flatten().rev().filter(|i| i["kind"] == "text").find_map(|i| i["text"].as_str()).unwrap_or("").to_string();
                    let snapshot = task.clone();
                    if let Some(root) = self.root.as_ref() { if let Err(error) = save(&*self.host, &root.to_string_lossy(), &snapshot) { self.error = error; } }
                    self.planning = None;
                    let result = if failed || stopped { Err(i18n::t("work.tasks.plan_stopped").into()) } else { planned_items(&answer, self.board.items.len(), now()).map(|items| self.board.items.extend(items)) };
                    if let Err(error) = result { self.error = error; }
                    if let Err(error) = self.save_board() { self.error = error; }
                    continue;
                }
                // The tests run only for work that says it is done and whose item asked for them.
                let said_done = matches!(
                    task["state"]["items"].as_array().into_iter().flatten().rev().filter(|i| i["kind"] == "text").find_map(|i| i["text"].as_str()).and_then(pado_board::rules::parse_reply),
                    Some(pado_board::rules::Reply::Done(_))
                );
                let run_tests = !failed && said_done && self.board.items.iter().any(|i| i.session == id && i.status == "doing" && i.tests);
                let mut waiting = false;
                let failed_kind = task["agent"]["kind"].as_str().unwrap_or("").to_string();
                // Stopped by the supervisor for running too long: its own record counts the failure.
                let timed_out = self.timed_out.remove(&id);
                for item in self
                    .board
                    .items
                    .iter_mut()
                    .filter(|i| i.session == id && i.status == "doing")
                {
                    if failed {
                        // Remembered, so the item is not given to the same agent again. A stop
                        // the user asked for is not the agent's failure.
                        if !stopped && !timed_out && !failed_kind.is_empty() {
                            self.share_failed.push((item.id.clone(), failed_kind.clone()));
                            let extra = self.share_failed.len().saturating_sub(200);
                            self.share_failed.drain(..extra);
                        }
                        item.status = "blocked".into();
                        item.stopped = "work".into();
                        item.reason = if timed_out { i18n::t("work.tasks.turn_timeout") } else { i18n::t("work.tasks.agent_failed") }.into();
                    } else {
                        // What it changed is read off the folder first; the item is judged when that arrives.
                        item.reason = if run_tests && item.tests { i18n::t("work.tasks.checking_tests") } else { i18n::t("work.tasks.checking") }.into();
                        waiting = true;
                    }
                }
                // The folder as the turn left it, kept so that what changes afterwards (the user's
                // own edits, say) is not taken for the turn's. Mostly the same tree the next turn
                // starts from, so it costs next to nothing to keep.
                if let (Some(root), true) = (self.root.clone(), snapshot.is_some()) {
                    let place = task_place(&*self.host, task, &root.to_string_lossy()).unwrap_or_else(|_| root.to_string_lossy().to_string());
                    let (host, task_id) = (self.host.clone(), id.clone());
                    // Work in the open folder itself: the files it changed are told to the other
                    // tasks that read them (`filenotify`).
                    let shared = place == root.to_string_lossy();
                    let before = snapshot.clone();
                    let scope = scope.clone();
                    std::thread::spawn(move || {
                        if let Ok(tree) = pado_core::checkpoint::take(&*host, &place) {
                            if let (true, Some(before)) = (shared, before) {
                                let changed = pado_core::checkpoint::between(&*host, &place, &before, &tree).unwrap_or_default();
                                // Sharing the folder, only what this task's agent said it wrote is told as its.
                                let files = pado_core::turnfiles::split(changed.iter().map(|c| c.path.as_str()), scope.as_ref()).own;
                                if !files.is_empty() {
                                    host.emit("native-files-written", json!({"task": task_id, "files": files}));
                                }
                            }
                            host.emit("native-turn-end", json!({"task": task_id, "tree": tree}));
                        }
                    });
                }
                // A task that isn't a board item's work gets a look of its own when its turn ends:
                // what it changed is read for risk signals, and the project's confirmed tests run.
                if !failed && !stopped && !waiting && !self.board.items.iter().any(|i| i.session == id) {
                    if let (Some(root), Some(tree)) = (self.root.clone(), snapshot.clone()) {
                        let place = task_place(&*self.host, task, &root.to_string_lossy()).unwrap_or_else(|_| root.to_string_lossy().to_string());
                        let (host, index, task_id, scope) = (self.host.clone(), self.index.clone(), id.clone(), scope.clone());
                        std::thread::spawn(move || {
                            if let Some(check) = turn_check(&*host, &index, &root, &place, &tree, scope.as_ref()) {
                                host.emit("native-turn-check", json!({"task": task_id, "check": check}));
                            }
                        });
                    }
                }
                if waiting {
                    if let Some(root) = self.root.clone() {
                        // A task in a copy of its own is judged there: its tests, and what it changed.
                        let place = task_place(&*self.host, task, &root.to_string_lossy()).map(PathBuf::from).unwrap_or_else(|_| root.clone());
                        let (host, index, task_id) = (self.host.clone(), self.index.clone(), id.clone());
                        let board = recast::<_, pado_board::Board>(&self.board).ok();
                        let want_diff = !self.flow.cross_review.is_empty();
                        let scope = scope.clone();
                        std::thread::spawn(move || {
                            let root_text = root.to_string_lossy().to_string();
                            let place_text = place.to_string_lossy().to_string();
                            let in_copy = place != root;
                            let snapshot_for_read = snapshot.clone();
                            // The command the user confirmed for this project, and no other.
                            let tests = if !run_tests {
                                json!({"state": "none"})
                            } else {
                                match pado_core::testrun::run(&*host, &place_text) {
                                    Ok(run) if run.timed_out => json!({"state": "timeout", "command": run.command}),
                                    Ok(run) if run.success => json!({"state": "pass", "command": run.command, "seconds": run.seconds}),
                                    Ok(run) => json!({"state": "fail", "command": run.command, "output": run.output}),
                                    Err(error) if error.contains("확인한 테스트 명령이 없어요") => json!({"state": "none"}),
                                    Err(error) => json!({"state": "error", "message": error}),
                                }
                            };
                            let changed = match snapshot {
                                // Sharing the folder, what another task's agent said it wrote is not this work's.
                                Some(snapshot) => pado_core::checkpoint::diff(&*host, &place_text, &snapshot).map(|c| {
                                    c.into_iter().filter(|c| !scope.as_ref().is_some_and(|s| s.is_other(&c.path))).take(500).map(|c| (c.path, c.status)).collect::<Vec<_>>()
                                }),
                                None => Err(i18n::t("work.tasks.no_start_record").into()),
                            };
                            let before_tree = snapshot_for_read.clone();
                            let (changed, error) = match changed {
                                Ok(files) => (files, None),
                                Err(error) => (vec![], Some(error)),
                            };
                            // The look at the changed text: each file as it was and as it is. Without
                            // the folder's start there is nothing to compare, and no look is claimed.
                            let mut diff = String::new();
                            let check = match (&before_tree, &error) {
                                (Some(tree), None) => {
                                    let looked: Vec<pado_board::check::Changed> = changed.iter().take(pado_index::board::CHANGED_LOOKED_AT).map(|(path, status)| pado_board::check::Changed {
                                        path: path.clone(),
                                        before: if status == "A" { None } else { pado_core::checkpoint::read(&*host, &place_text, tree, path).ok().flatten() },
                                        after: if status == "D" { None } else { std::fs::read_to_string(place.join(path)).ok().map(|t| t.chars().take(400_000).collect()) },
                                    }).collect();
                                    let found: Vec<Value> = pado_board::check::risk_signals(&looked).into_iter().map(|f| json!({"level": match f.level { pado_board::scoring::Level::Danger => "danger", pado_board::scoring::Level::Warn => "warn", _ => "info" }, "rule": f.rule, "text": f.text})).collect();
                                    if want_diff {
                                        diff = pado_board::check::diff_text(&looked, pado_core::crossreview::DIFF_LIMIT);
                                    }
                                    json!(found)
                                }
                                _ => Value::Null,
                            };
                            let changed: Vec<String> = changed.into_iter().map(|(path, _)| path).collect();
                            // Each changed file as it was when the work began, to see what was reshaped.
                            let mut breaches = vec![];
                            if let (Some(mut board), Some(tree)) = (board, before_tree) {
                                let before: Vec<(String, String)> = changed.iter().take(pado_index::board::CHANGED_LOOKED_AT).filter_map(|path| pado_core::checkpoint::read(&*host, &place_text, &tree, path).ok().flatten().map(|text| (path.clone(), text))).collect();
                                let ids: Vec<String> = board.items.iter().filter(|i| i.session == task_id && i.status == pado_board::Status::Doing).map(|i| i.id.clone()).collect();
                                for id in ids {
                                    let own: Vec<String> = board.item(&id).map(|item| pado_board::rules::own_changes(item, &board, &changed).into_iter().map(String::from).collect()).unwrap_or_default();
                                    if let Some(item) = board.items.iter_mut().find(|i| i.id == id) {
                                        item.changed = own;
                                    }
                                    // The chart reads the open folder, which a copy's work has not reached yet:
                                    // reshaped declarations are looked for only for work done in the folder.
                                    let found = if in_copy { vec![] } else { index.with_index(&root, |index| pado_index::board::breaches(index, &root, &board, &id, &before)).unwrap_or_default() };
                                    breaches.extend(found.into_iter().map(|b| json!({"item": id, "text": b.text, "conflict": b.conflict})));
                                }
                            }
                            let look: Vec<String> = changed.iter().take(60).cloned().collect();
                            let untested = index.with_index(&root, |i| i.untested(&look).unwrap_or_default().into_iter().map(String::from).collect::<Vec<_>>()).unwrap_or_default();
                            host.emit("native-settled", json!({"task": task_id, "root": root_text, "changed": changed, "untested": untested, "breaches": breaches, "tests": tests, "check": check, "diff": diff, "error": error}));
                        });
                    }
                }
                let snapshot = task.clone();
                if let Some(root) = self.root.as_ref() {
                    if let Err(error) = save(&*self.host, &root.to_string_lossy(), &snapshot) {
                        self.error = error;
                    }
                }
                if let Err(error) = self.save_board() {
                    self.error = error;
                }
                if event == "agent-exit" || event == "native-failed" {
                    self.send_queued(&id);
                }
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn the_files_an_agent_read_are_named_inside_the_folder() {
        let line = json!({"type": "assistant", "message": {"content": [
            {"type": "text", "text": "읽을게요"},
            {"type": "tool_use", "name": "Read", "input": {"file_path": "C:\\p\\src\\a.rs"}},
            {"type": "tool_use", "name": "Grep", "input": {"pattern": "x", "path": "src/b"}},
            {"type": "tool_use", "name": "Bash", "input": {"command": "cat c.rs"}},
        ]}});
        assert_eq!(read_paths(&line), ["C:\\p\\src\\a.rs", "src/b"]);
        assert!(read_paths(&json!({"type": "user"})).is_empty());
        let root = Path::new("C:\\p");
        assert_eq!(in_folder(root, "C:\\p\\src\\a.rs").as_deref(), Some("src/a.rs"));
        assert_eq!(in_folder(root, "src/b").as_deref(), Some("src/b"));
        assert_eq!(in_folder(root, "D:\\q\\c.rs"), None);
        assert_eq!(in_folder(root, "../c.rs"), None);
    }

    #[core::prelude::v1::test]
    fn the_files_an_agent_wrote_are_named_from_claude_and_codex_lines() {
        let claude = json!({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "name": "Read", "input": {"file_path": "a.rs"}},
            {"type": "tool_use", "name": "Edit", "input": {"file_path": "C:\\p\\b.rs"}},
            {"type": "tool_use", "name": "Write", "input": {"file_path": "c.rs"}},
            {"type": "tool_use", "name": "Bash", "input": {"command": "rm d.rs"}},
        ]}});
        assert_eq!(wrote_paths(&claude), ["C:\\p\\b.rs", "c.rs"]);
        let codex = json!({"type": "item.completed", "item": {"type": "file_change", "changes": [{"path": "/p/x.py", "kind": "update"}, {"path": "/p/y.py", "kind": "add"}]}});
        assert_eq!(wrote_paths(&codex), ["/p/x.py", "/p/y.py"]);
        assert!(wrote_paths(&json!({"type": "item.completed", "item": {"type": "command_execution", "command": "touch z"}})).is_empty());
    }
}
