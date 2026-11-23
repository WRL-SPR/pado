//! Agents and what they are given: skills and their library, MCP servers, flows, marketplaces, profiles, models, limits and the folder's record.
use crate::i18n;
use super::*;

impl Workspace {
    /// Starts typing an ACP agent of the user's own into the agents box: its name, then its
    /// command. Whatever else the box was doing, and a half-typed draft, is left.
    pub fn start_adding_agent(&mut self) {
        self.start_agents_line();
        self.adding_agent = true;
    }
    /// Starts typing an MCP server into the agents box: name, command, then its environment.
    pub fn start_adding_mcp(&mut self) {
        self.start_agents_line();
        self.mcp_needs.clear();
    }
    fn start_agents_line(&mut self) {
        self.input = Some(crate::ai::Prompt::default());
        self.typing = true;
        (self.naming_skill, self.fetching_skill, self.packing, self.naming_profile, self.searching_skill, self.searching_mcp, self.adding_market) = (false, false, false, false, false, false, false);
        self.flow_input = None;
        self.adding_agent = false;
        self.draft_parts.clear();
        self.error.clear();
    }
    /// The box was clicked, or its button pressed: typing goes on in whatever it was doing (an
    /// agent being added stays one; it is not taken for an MCP server).
    pub fn type_in_box(&mut self) {
        self.typing = true;
        if self.view == View::Tasks {
            self.input.get_or_insert_with(crate::ai::Prompt::chat);
        } else {
            self.input.get_or_insert_with(Default::default);
        }
    }
    pub(super) fn library_at(&self) -> Result<(PathBuf, Vec<PathBuf>), String> {
        Ok((pado_core::library::dir(&*self.host)?, pado_core::library::skill_roots()?))
    }
    /// Reads the skills an agent wrote into the open folder's drafts folder and checks each one.
    /// Only plain folders and files are read (a link could point anywhere), and nothing is taken in.
    pub fn read_drafts(&mut self) {
        let Some(root) = self.root.clone() else {
            self.error = i18n::t("editor.folder.open_first").into();
            return;
        };
        let mut found = vec![];
        if let Ok(read) = std::fs::read_dir(root.join(DRAFTS)) {
            for entry in read.flatten().take(50) {
                let name = entry.file_name().to_string_lossy().into_owned();
                if !entry.file_type().is_ok_and(|t| t.is_dir()) || !pado_core::library::valid_name(&name) {
                    continue;
                }
                let file = entry.path().join("SKILL.md");
                let plain = std::fs::symlink_metadata(&file).is_ok_and(|m| m.is_file() && m.len() as usize <= pado_core::library::MAX_BYTES);
                let Some(md) = plain.then(|| std::fs::read_to_string(&file).ok()).flatten() else { continue };
                let checks = pado_core::skills::inspect(&[("SKILL.md".to_string(), md.clone())], None).into_iter().map(|c| (c.level, c.text)).collect();
                found.push(Draft { name, md, checks });
            }
        }
        found.sort_by(|a, b| a.name.cmp(&b.name));
        self.error = if found.is_empty() { i18n::tr!("work.agents.drafts.none", DRAFTS = DRAFTS) } else { String::new() };
        self.drafts = found;
    }
    /// Takes a checked draft into the library. A draft the check marked dangerous is refused; the
    /// shell asks the user in the system's own dialog before it calls this.
    pub fn take_draft(&mut self, name: &str) -> Result<(), String> {
        let draft = self.drafts.iter().find(|d| d.name == name).cloned().ok_or(i18n::t("work.agents.drafts.not_found"))?;
        if draft.checks.iter().any(|(level, _)| level == "danger") {
            return Err(i18n::t("work.agents.drafts.danger").into());
        }
        let (root, roots) = self.library_at()?;
        if root.join(name).exists() {
            return Err(i18n::t("work.agents.skill.exists").into());
        }
        pado_core::library::save(&root, &roots, name, &draft.md, None)?;
        self.drafts.retain(|d| d.name != name);
        self.reload_library();
        Ok(())
    }
    pub fn reload_library(&mut self) {
        match self.library_at().and_then(|(root, roots)| pado_core::library::list(&root, &roots)) {
            Ok(list) => self.library = list,
            Err(error) => self.error = error,
        }
    }
    /// Starts a skill from a template and says where its SKILL.md is, to open it.
    pub fn new_skill(&mut self, name: &str) -> Result<PathBuf, String> {
        let (root, roots) = self.library_at()?;
        let recording = self.naming_flow && self.recording_flow;
        let (name, about) = match recording {
            true => name.split_once("||").map(|(name, about)| (name.trim(), about.trim())).ok_or(i18n::t("work.agents.flow.name_format"))?,
            false => (name.trim(), ""),
        };
        if pado_core::library::valid_name(name) && root.join(name).exists() {
            return Err(i18n::t("work.agents.name.exists").into());
        }
        if recording {
            // What the gate saw the task's agent do in its browser; a secret field's value was
            // never kept there. The draft is opened for the user to check before any run.
            let task = self.selected.clone().ok_or(i18n::t("work.agents.flow.choose_task"))?;
            let steps = pado_core::gate::steps(&self.gate, &task);
            let draft = pado_core::flows::draft(name, about, &steps)?;
            pado_core::library::save(&root, &roots, name, &draft.skill_md, Some(&draft.flow_js))?;
            self.skill_note = i18n::tr!("work.agents.flow.recorded", name = name, v = steps.len().min(pado_core::flows::MAX_DRAFT_STEPS), v2 = draft.inputs.len() + 1);
        } else if self.naming_flow {
            let (md, js) = pado_core::library::flow_template(name);
            pado_core::library::save(&root, &roots, name, &md, Some(&js))?;
        } else {
            let first = if self.naming_role { pado_core::library::role_template(name) } else { pado_core::library::template(name) };
            pado_core::library::save(&root, &roots, name, &first, None)?;
        }
        self.reload_library();
        Ok(root.join(name).join("SKILL.md"))
    }
    /// Copies a procedure into the agents' skill folders, or takes Pado's copies back out.
    /// `force` writes over (or removes) a copy that was edited there: **only after the system's
    /// own dialog** (`Editor::export_skill`).
    pub fn export_skill(&mut self, name: &str, on: bool, force: bool) -> Result<(), String> {
        let (root, roots) = self.library_at()?;
        if !force && self.library.iter().any(|p| p.name == name && p.changed_outside) {
            return Err(i18n::t("work.agents.copy.changed_outside").into());
        }
        let done = pado_core::library::export(&root, &roots, name, on, force);
        self.reload_library();
        done.map_err(|e| if e == "changed" { i18n::t("work.agents.copy.changed_outside").into() } else { e })
    }
    /// Brings back the version before this one, as a new version: nothing is lost by it.
    pub fn rollback_skill(&mut self, name: &str) -> Result<(), String> {
        let (root, _) = self.library_at()?;
        let last = pado_core::library::versions(&root, name)?.last().copied().ok_or(i18n::t("work.agents.no_older"))?;
        self.rollback_skill_to(name, last)
    }
    /// Brings back any earlier version, as a new version: nothing is lost by it.
    pub fn rollback_skill_to(&mut self, name: &str, version: u32) -> Result<(), String> {
        let (root, roots) = self.library_at()?;
        pado_core::library::rollback(&root, &roots, name, version)?;
        self.skill_compare = None;
        self.reload_library();
        Ok(())
    }
    /// Sets an earlier version (the latest one kept, when none is named) against what the
    /// procedure holds now.
    pub fn compare_skill(&mut self, name: &str, version: Option<u32>) -> Result<(), String> {
        let (root, _) = self.library_at()?;
        let versions = pado_core::library::versions(&root, name)?;
        let version = version.or(versions.last().copied()).ok_or(i18n::t("work.agents.no_older"))?;
        let diff = pado_core::library::compare(&root, name, version)?;
        self.skill_compare = Some(SkillCompare { name: name.into(), version, versions, diff });
        Ok(())
    }
    /// Writes the chosen procedures as a pack others can install (`library::pack_into`): a new
    /// folder under Documents\\Pado\\packs, never over one that is there. `text` is the pack's
    /// name, and after " || " what it is. Says where its README is, to open it.
    pub fn pack_skills(&mut self, text: &str) -> Result<PathBuf, String> {
        let (root, _) = self.library_at()?;
        let (name, about) = text.split_once("||").unwrap_or((text, ""));
        let (name, about) = (name.trim(), about.trim());
        if !pado_core::library::valid_name(name) {
            return Err(i18n::t("work.agents.pack.name_rule").into());
        }
        let about = if about.is_empty() { i18n::tr!("work.agents.pack.about", name = name) } else { about.chars().take(300).collect() };
        let dest = pado_core::library::packs_dir()?.join(name);
        pado_core::library::pack_into(&root, &self.pack_picked, name, &about, &dest)?;
        self.skill_note = i18n::tr!("work.agents.pack.done", n = self.pack_picked.len(), v = dest.display());
        self.packing = false;
        self.pack_picked.clear();
        Ok(dest.join("README.md"))
    }
    /// Looks where a skill was taken from for something newer. What is newer comes up as a skill
    /// to check, with what it would change; nothing is written by this.
    pub fn check_skill_update(&mut self, name: &str) -> Result<(), String> {
        let (root, _) = self.library_at()?;
        let origin = pado_core::library::origin(&root, name).ok_or(i18n::t("work.agents.origin.unknown"))?;
        let name = name.to_string();
        self.skill_note.clear();
        self.skill_work(i18n::tr!("work.agents.newer.checking", name = name), move || {
            let found = crate::skillfetch::find(&origin.repo)?.into_iter().find(|f| f.dir == origin.dir).ok_or(i18n::t("work.agents.newer.gone"))?;
            // Fetched even when the repository hasn't moved: what is here may have been edited or
            // rolled back since, and then the same commit is still a change.
            let moved = found.commit != origin.commit;
            let mut newer = crate::skillfetch::review(&found)?;
            // It comes in under the name it has here, whatever it calls itself now.
            newer.name = name.clone();
            if pado_core::library::diff_with(&root, &newer).is_empty() {
                return Ok(SkillStage::Done(format!("{name}: {}", if moved { i18n::t("work.agents.newer.same_moved") } else { i18n::t("work.agents.newer.same") })));
            }
            Ok(SkillStage::Review(Box::new(newer)))
        });
        Ok(())
    }
    /// Deletes a procedure, its versions and Pado's copies. **Called after the system's own
    /// dialog** (`Editor::delete_skill_dialog`): none of it comes back.
    pub fn delete_skill(&mut self, name: &str) -> Result<(), String> {
        let (root, roots) = self.library_at()?;
        let done = pado_core::library::delete(&root, &roots, name);
        self.reload_library();
        done
    }
    /// Looks for skills under a GitHub address. One alone is fetched and checked right away;
    /// several are listed to choose from. Nothing is written by this.
    pub fn find_skill(&mut self, address: &str) -> Result<(), String> {
        let address = address.trim().to_string();
        pado_core::skills::parse_github(&address)?;
        self.skill_note.clear();
        self.skill_work(i18n::t("work.agents.fetch.searching").into(), move || {
            let found = crate::skillfetch::find(&address)?;
            match found.len() {
                0 => Err(i18n::t("work.agents.fetch.none").into()),
                1 => crate::skillfetch::review(&found[0]).map(|c| SkillStage::Review(Box::new(c))),
                _ => Ok(SkillStage::Choose(found)),
            }
        });
        Ok(())
    }
    /// Asks npm and PyPI whether the packages the registered servers are pinned to have a newer
    /// release. Changes nothing: a newer one is offered, and taking it is a registration.
    pub fn check_mcp_updates(&mut self) {
        let pinned: Vec<(pado_core::registry::McpServer, pado_core::market::Pinned)> = self.mcp.iter().filter_map(|m| pado_core::market::pinned(m).map(|p| (m.clone(), p))).collect();
        let total = self.mcp.len();
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut newer, mut failed) = (vec![], vec![]);
            for (server, p) in &pinned {
                match crate::skillfetch::latest(p) {
                    Ok(to) if to != p.version => newer.push(McpUpdate { id: server.id.clone(), name: server.name.clone(), package: p.package.clone(), from: p.version.clone(), to }),
                    Ok(_) => {}
                    Err(error) => failed.push(format!("{} ({error})", server.name)),
                }
            }
            let mut note = if pinned.is_empty() { i18n::t("work.agents.updates.none_pinned").to_string() } else if newer.is_empty() { i18n::tr!("work.agents.updates.all_latest", n = pinned.len() - failed.len()) } else { i18n::tr!("work.agents.updates.newer", n = newer.len()) };
            if total > pinned.len() && !pinned.is_empty() {
                note.push_str(&i18n::tr!("work.agents.updates.skipped", n = total - pinned.len()));
            }
            if !failed.is_empty() {
                note.push_str(&i18n::tr!("work.agents.updates.failed", v = failed.join(", ")));
            }
            let _ = send.send((newer, note));
        });
        self.mcp_updates_rx = Some(receive);
        self.mcp_updates = McpUpdates::Checking;
    }
    /// What registering a server at a newer version would run, with the lines a confirmation shows.
    pub fn mcp_update_plan(&self, id: &str, to: &str) -> Result<(pado_core::registry::NewMcp, Vec<String>), String> {
        let server = self.mcp.iter().find(|m| m.id == id).ok_or(i18n::t("work.agents.mcp.not_listed"))?;
        let p = pado_core::market::pinned(server).ok_or(i18n::t("work.agents.mcp.not_pinned"))?;
        let new = pado_core::market::at_version(server, &p, to)?;
        let (_, checked, lines) = pado_core::registry::check_new(vec![], vec![new])?;
        Ok((checked.into_iter().next().ok_or(i18n::t("work.agents.mcp.nothing"))?, lines))
    }
    /// Registers the newer version and then takes the old entry off, its secrets carried over.
    /// **Called after the system's own dialog showed the new command** (`Editor::mcp_update_dialog`).
    pub fn update_mcp(&mut self, id: &str, new: pado_core::registry::NewMcp) -> Result<(), String> {
        let (agents, mcp, _) = pado_core::registry::check_new(vec![], vec![new])?;
        pado_core::registry::add_confirmed(&*self.host, agents, mcp)?;
        self.mcp = pado_core::registry::remove(&*self.host, id)?.mcp;
        if let McpUpdates::Found(list, _) = &mut self.mcp_updates {
            list.retain(|u| u.id != id);
        }
        Ok(())
    }
    /// Whether running a flow would first download the runner's playwright-core.
    pub fn flow_needs_download(&self) -> bool {
        pado_core::flows::runner_dir(&*self.host).is_ok_and(|dir| !pado_core::flows::installed(&dir))
    }
    /// The line a flow's run starts from (the inputs its SKILL.md lists, with the values
    /// recorded), and which of them are secret.
    pub fn flow_input_line(&self, name: &str) -> (String, Vec<String>) {
        let inputs = self.library_at().and_then(|(root, _)| pado_core::library::read(&root, name, None)).map(|content| pado_core::flows::inputs(&content.skill_md)).unwrap_or_default();
        (pado_core::flows::input_line(&inputs), inputs.into_iter().filter(|i| i.secret).map(|i| i.name).collect())
    }
    /// Runs a flow in the browser of the task on screen, with the input typed (`name=value`).
    /// Its acting steps go through the gate, whose questions wait in that task. `download` says
    /// the runner may be installed first: **only after the system's own dialog**
    /// (`Editor::mcp_submit`) when it isn't there yet.
    pub fn run_flow(&mut self, name: &str, input: &str, download: bool) -> Result<(), String> {
        if self.flow_run.as_ref().is_some_and(|run| run.done.is_none()) {
            return Err(i18n::t("work.agents.flow.running").into());
        }
        let task = self.selected.clone().ok_or(i18n::t("work.agents.flow.choose_run_task"))?;
        let (library, _) = self.library_at()?;
        let flow = pado_core::flows::flow_file(&library, name)?;
        let input = pado_core::flows::parse_input(input)?;
        let dir = pado_core::flows::runner_dir(&*self.host)?;
        if !download && !pado_core::flows::installed(&dir) {
            return Err(i18n::t("work.agents.flow.runner_first").into());
        }
        let (host, gate, browsers, unwatched) = (self.host.clone(), self.gate.clone(), self.browsers.clone(), self.flow_unwatched);
        self.flow_run = Some(FlowRun { name: if unwatched { i18n::tr!("work.agents.flow.unwatched", name = name) } else { name.into() }, steps: vec![], done: None });
        std::thread::spawn(move || {
            let done = (|| -> Result<Value, String> {
                let script = pado_core::flows::ensure_runner(&dir)?;
                // Unwatched: a light browser of the task's own (no window, no logins, no images),
                // gone when the run ends. The gate's questions still wait in the task.
                let light = if unwatched { Some(pado_core::taskbrowser::light(&*host, &task)?) } else { None };
                let cdp = match &light {
                    Some(light) => light.endpoint.clone(),
                    None => pado_core::taskbrowser::ensure(&*host, &browsers, &task)?,
                };
                let way_in = pado_core::gate::ensure(host.clone(), &gate)?;
                pado_core::flows::run(pado_core::flows::Run { script: &script, flow: &flow, cdp: &cdp, page_url: "", space: &task, gate: way_in, input }, |step| host.emit("native-flow", json!({"step": step})))
            })();
            host.emit("native-flow", json!({"done": done.as_ref().ok(), "error": done.as_ref().err()}));
        });
        Ok(())
    }
    /// Looks for MCP servers in the official registry. Nothing is registered by this.
    pub fn search_mcp(&mut self, query: &str) -> Result<(), String> {
        let query = query.trim().to_string();
        if query.is_empty() {
            return Err(i18n::t("work.agents.mcp.search_empty").into());
        }
        let (send, receive) = std::sync::mpsc::channel();
        self.mcp_search = McpSearch::Loading(i18n::tr!("work.agents.mcp.searching", v = query.chars().take(40).collect::<String>()));
        let markets = self.markets.clone();
        std::thread::spawn(move || {
            // The servers the marketplaces' plugins carry, then the registry's. A marketplace
            // that can't be read is passed over here; looking for skills says which.
            let mut found: Vec<pado_core::market::Offer> = markets.iter().filter_map(|repo| crate::skillfetch::marketplace(repo, false).ok()).flat_map(|listing| listing.servers).filter(|offer| pado_core::market::offer_answers(offer, &query)).collect();
            let _ = send.send(crate::skillfetch::registry(&query).map(|listed| {
                found.extend(listed);
                found
            }));
        });
        self.mcp_rx = Some(receive);
        Ok(())
    }
    pub fn drop_mcp_search(&mut self) {
        self.mcp_rx = None;
        self.mcp_search = McpSearch::Idle;
    }
    /// What a server found still needs, said so the user can add it to the line.
    pub fn needs_lines(needs: &[pado_core::market::Need]) -> Vec<String> {
        needs.iter().map(|n| {
            let how = match (n.kind, n.secret) {
                ("arg", _) => i18n::tr!("work.agents.mcp.need_arg", name = n.name),
                ("header", true) | ("env", true) => i18n::tr!("work.agents.mcp.need_secret", name = n.name),
                _ => i18n::tr!("work.agents.mcp.need_env", name = n.name),
            };
            let about = if n.about.is_empty() { String::new() } else { format!(" · {}", n.about) };
            format!("{}{how}{about}", if n.required { i18n::t("work.agents.mcp.required") } else { i18n::t("work.agents.mcp.optional") })
        }).collect()
    }
    /// Looks for skills: Pado's suggestions that match, then GitHub repositories tagged as agent
    /// skills. With no words, the suggestions alone, without asking GitHub.
    pub fn search_skills(&mut self, query: &str, with_markets: bool) {
        let query = query.trim().to_string();
        self.skill_note.clear();
        if query.is_empty() && !with_markets {
            self.skill_rx = None;
            self.skill_stage = SkillStage::Results(pado_core::skills::picks(""));
            return;
        }
        let markets = self.markets.clone();
        let host = self.host.clone();
        self.skill_work(if query.is_empty() { i18n::t("work.agents.market.reading").to_string() } else { i18n::tr!("work.agents.mcp.searching", v = query.chars().take(40).collect::<String>()) }, move || {
            let mut found = pado_core::skills::picks(&query);
            // A marketplace that can't be read doesn't hide the others; it is said in a line.
            let mut missed = Vec::new();
            for repo in &markets {
                match crate::skillfetch::marketplace(repo, false) {
                    Ok(listed) => found.extend(listed.skills.into_iter().filter(|hit| pado_core::skills::answers(hit, &query))),
                    Err(error) => missed.push(format!("{repo} ({error})")),
                }
            }
            if !query.is_empty() {
                match crate::skillfetch::search(&query) {
                    Ok(repos) => found.extend(repos),
                    Err(error) => missed.push(i18n::tr!("work.agents.search.github_failed", error = error)),
                }
            }
            if !missed.is_empty() {
                host.emit("native-skill-note", json!({"note": i18n::tr!("work.agents.search.missed", v = missed.join(", "))}));
            }
            Ok(SkillStage::Results(found))
        });
    }
    pub(super) fn keep_markets(&mut self) -> Result<(), String> {
        pado_core::appstate::set(&*self.host, MARKETS_KEY.into(), json!(self.markets))
    }
    /// Adds a marketplace by its GitHub address, once it has been read and lists something.
    pub fn add_market(&mut self, address: &str) -> Result<(), String> {
        let repo = pado_core::skills::parse_github(address)?.repo;
        if self.markets.iter().any(|m| m.eq_ignore_ascii_case(&repo)) {
            return Err(i18n::t("work.agents.market.exists").into());
        }
        if self.markets.len() >= pado_core::skills::MAX_MARKETS {
            return Err(i18n::tr!("work.agents.market.too_many", v = pado_core::skills::MAX_MARKETS));
        }
        self.skill_note.clear();
        let host = self.host.clone();
        self.skill_work(i18n::tr!("work.agents.market.reading_repo", repo = repo), move || {
            let listed = crate::skillfetch::marketplace(&repo, true)?.skills;
            if listed.is_empty() {
                return Err(i18n::t("work.agents.market.no_skills").into());
            }
            host.emit("native-market-added", json!({"repo": repo}));
            Ok(SkillStage::Results(listed))
        });
        Ok(())
    }
    pub fn remove_market(&mut self, repo: &str) {
        self.markets.retain(|m| m != repo);
        if let Err(error) = self.keep_markets() {
            self.error = error;
        }
    }
    /// Opens something found: a suggestion is fetched and checked; a repository is looked through.
    pub fn open_hit(&mut self, hit: pado_core::skills::Hit) -> Result<(), String> {
        let Some(dir) = hit.dir else { return self.find_skill(&hit.repo) };
        self.skill_note.clear();
        self.skill_work(i18n::tr!("work.agents.fetch.checking_title", title = hit.title), move || {
            let found = crate::skillfetch::find(&hit.repo)?.into_iter().find(|f| f.dir == dir).ok_or(i18n::t("work.agents.newer.gone"))?;
            crate::skillfetch::review(&found).map(|c| SkillStage::Review(Box::new(c)))
        });
        Ok(())
    }
    /// Fetches one of the skills found into memory and checks it.
    pub fn review_skill(&mut self, found: pado_core::skills::Found) {
        self.skill_work(i18n::tr!("work.agents.fetch.checking_name", name = found.name), move || crate::skillfetch::review(&found).map(|c| SkillStage::Review(Box::new(c))));
    }
    pub(super) fn skill_work(&mut self, text: String, work: impl FnOnce() -> Result<SkillStage, String> + Send + 'static) {
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(work());
        });
        self.skill_rx = Some(receive);
        self.skill_stage = SkillStage::Loading(text);
    }
    /// Lets go of the skill being looked at; what was fetched is only in memory and goes with it.
    pub fn drop_skill(&mut self) {
        self.skill_rx = None;
        self.skill_stage = SkillStage::Idle;
    }
    /// Keeps the skill on screen in the library (`library::import`), and notes it in the gate's
    /// log with the check the user saw. **Only from the button under that check.** The agents'
    /// folders get it only when the user turns "에이전트에게 보이기" on.
    pub fn import_skill(&mut self) -> Result<(), String> {
        let SkillStage::Review(c) = &self.skill_stage else { return Ok(()) };
        let (root, roots) = self.library_at()?;
        let kept = pado_core::library::import(&root, &roots, c, now())?;
        let findings = c.checks.iter().map(|k| pado_core::gate::Finding {
            level: match k.level.as_str() { "danger" => pado_core::gate::Level::Danger, "warn" => pado_core::gate::Level::Warn, "info" => pado_core::gate::Level::Info, _ => pado_core::gate::Level::Ok },
            rule: "skill-check".into(),
            text: k.text.clone(),
        }).collect();
        pado_core::gate::report(&*self.host, "skill".into(), i18n::tr!("work.agents.import.gate", name = c.name), c.source.clone(), None, findings);
        self.skill_note = i18n::tr!("work.agents.import.done", name = c.name, v = if kept > 0 { i18n::t("work.agents.import.kept") } else { "" });
        self.skill_stage = SkillStage::Idle;
        self.reload_library();
        Ok(())
    }
    /// Registers an MCP server every agent run is handed from then on. **The caller has already
    /// had the user confirm the exact command in the system's own dialog** (`Editor::mcp_submit`).
    pub fn add_mcp(&mut self, new: pado_core::registry::NewMcp) -> Result<(), String> {
        let (agents, mcp, _) = pado_core::registry::check_new(vec![], vec![new])?;
        self.mcp = pado_core::registry::add_confirmed(&*self.host, agents, mcp)?.mcp;
        Ok(())
    }
    /// Registers an ACP agent of the user's own: a command that speaks ACP on its standard input
    /// and output. **The caller has already had the user confirm the exact command in the
    /// system's own dialog** (`Editor::mcp_submit`): it is run whenever a task is given to it.
    pub fn add_agent(&mut self, new: pado_core::registry::NewAgent) -> Result<(), String> {
        let (agents, mcp, _) = pado_core::registry::check_new(vec![new], vec![])?;
        let registered = pado_core::registry::add_confirmed(&*self.host, agents, mcp)?;
        self.sync_agents(registered.custom);
        Ok(())
    }
    /// Takes a registered agent off the list. Its tasks stay and can be read; they can't go on.
    pub fn remove_agent(&mut self, id: &str) -> Result<(), String> {
        if !crate::acp::custom_ids().iter().any(|known| known == id) {
            return Err(i18n::t("work.agents.agent.only_custom").into());
        }
        if self.tasks.iter().any(|t| t["agent"]["kind"] == id && t["id"].as_str().is_some_and(|task| self.busy.contains_key(task))) {
            return Err(i18n::t("work.agents.agent.busy").into());
        }
        let registered = pado_core::registry::remove(&*self.host, id)?;
        self.sync_agents(registered.custom);
        if self.agent == id {
            self.choose_agent("codex");
        }
        Ok(())
    }
    pub(super) fn sync_agents(&mut self, custom: Vec<pado_core::registry::CustomAgent>) {
        crate::acp::set_custom(custom.into_iter().map(|a| (a.id, a.label, a.command)).collect());
        self.installed = installed_agents();
    }
    /// Off: still listed, no longer handed to agents. Runs nothing new, so nothing is asked.
    pub fn set_mcp(&mut self, id: &str, on: bool) -> Result<(), String> {
        self.mcp = pado_core::registry::set_enabled(&*self.host, id, on)?.mcp;
        Ok(())
    }
    /// Takes a server off the list, with the secret values stored for it. **Called after the
    /// system's own dialog** (`Editor::remove_mcp_dialog`): those values do not come back.
    pub fn remove_mcp(&mut self, id: &str) -> Result<(), String> {
        self.mcp = pado_core::registry::remove(&*self.host, id)?.mcp;
        Ok(())
    }
    pub fn refresh_profiles(&mut self) {
        if self.profiles_loading { return; }
        self.profiles_loading = true;
        let host = self.host.clone();
        std::thread::spawn(move || {
            let result = pado_core::profiles::load_checked(&*host).map(|mut list| { for p in &mut list { p.env.iter_mut().for_each(|v| v.value.clear()); } list });
            host.emit("native-profiles", json!({"profiles":result.as_ref().ok(),"error":result.as_ref().err()}));
        });
    }
    /// Chooses the agent new tasks start with, and keeps the choice for the next run.
    pub fn choose_agent(&mut self, kind: &str) {
        self.agent = kind.to_string();
        if let Err(error) = pado_core::appstate::set(&*self.host, AGENT_KEY.into(), json!(kind)) {
            self.error = error;
        }
    }
    /// Chooses the model new tasks with this agent ask for ("" leaves it to the agent), and keeps
    /// the choice for the next run. A profile's own model comes before this one.
    pub fn choose_model(&mut self, kind: &str, model: &str) {
        let kept = if model.is_empty() { self.agent_model.remove(kind); Value::Null } else { self.agent_model.insert(kind.into(), model.into()); json!(model) };
        if let Err(error) = pado_core::appstate::set(&*self.host, format!("{MODEL_KEY}{kind}"), kept) {
            self.error = error;
        }
    }
    /// Chooses how hard Codex thinks for new tasks ("" leaves it to the CLI), and keeps the choice.
    pub fn choose_effort(&mut self, kind: &str, effort: &str) {
        let kept = if effort.is_empty() { self.agent_effort.remove(kind); Value::Null } else { self.agent_effort.insert(kind.into(), effort.into()); json!(effort) };
        if let Err(error) = pado_core::appstate::set(&*self.host, format!("{EFFORT_KEY}{kind}"), kept) {
            self.error = error;
        }
    }
    /// Asks an agent what models it offers: its program is started, a conversation is opened and
    /// nothing is asked of it, and the program is ended. Up to 20 seconds.
    /// Fetches the desktop tool and puts it in place, off the UI thread; says how it went as
    /// `native-desktop-fetch`. Only after the user said yes in the system's own dialog.
    pub fn fetch_desktop(&mut self) {
        if self.desktop_fetching {
            return;
        }
        self.desktop_fetching = true;
        let host = self.host.clone();
        std::thread::spawn(move || {
            // A test may point at its own copy; what is put in place is still checked against the release.
            let url = std::env::var("PADO_CUA_DRIVER_URL").ok().filter(|u| u.starts_with("http")).unwrap_or_else(|| pado_core::desktop::RELEASE_URL.to_string());
            let done = fetch_release(&url).and_then(|zip| pado_core::desktop::install(&*host, &zip));
            host.emit("native-desktop-fetch", json!({"error": done.err()}));
        });
    }

    pub fn read_agent_models(&mut self, kind: &str) -> Result<(), String> {
        let (program, args) = crate::acp::program(kind).ok_or(i18n::t("work.agents.models.unsupported"))?;
        let exe = agent_exe(&program).ok_or(i18n::tr!("work.tasks.install_first", v = crate::acp::label(kind)))?;
        let cwd = self.root.clone().unwrap_or_else(std::env::temp_dir);
        let (host, kind) = (self.host.clone(), kind.to_string());
        self.models_reading = true;
        std::thread::spawn(move || {
            let asked = (|| -> Result<Vec<(String, String)>, String> {
                use std::io::{BufRead, Write};
                let mut child = pado_core::proc::hidden_command(&exe).args(args).current_dir(&cwd).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().map_err(|e| e.to_string())?;
                let (mut input, output) = (child.stdin.take().ok_or(i18n::t("work.agents.models.no_stdin"))?, child.stdout.take().ok_or(i18n::t("work.agents.models.no_stdout"))?);
                let (send, receive) = mpsc::channel();
                let cwd = cwd.to_string_lossy().into_owned();
                std::thread::spawn(move || {
                    let _ = send.send((|| -> Result<Vec<(String, String)>, String> {
                        writeln!(input, "{}", crate::acp::initialize()).map_err(|e| e.to_string())?;
                        // Only so many lines are read: an agent that says something else is given up on.
                        for line in std::io::BufReader::new(output).lines().take(400) {
                            let msg: Value = serde_json::from_str(&line.map_err(|e| e.to_string())?).unwrap_or(Value::Null);
                            if !msg["error"].is_null() && (msg["id"] == 1 || msg["id"] == 2) {
                                return Err(if msg["error"]["code"] == -32000 { i18n::t("work.agents.models.login").to_string() } else { msg["error"]["message"].as_str().unwrap_or(i18n::t("work.agents.models.refused")).chars().take(300).collect() });
                            }
                            if msg["id"] == 1 && !msg["result"].is_null() {
                                writeln!(input, "{}", crate::acp::open_to_ask(&cwd)).map_err(|e| e.to_string())?;
                            }
                            if msg["id"] == 2 && !msg["result"].is_null() {
                                return Ok(crate::acp::models_in(&msg["result"]));
                            }
                        }
                        Err(i18n::t("work.tasks.no_models").into())
                    })());
                });
                let answer = receive.recv_timeout(std::time::Duration::from_secs(20)).unwrap_or_else(|_| Err(i18n::t("work.agents.models.timeout").into()));
                let _ = child.kill();
                let _ = child.wait();
                answer
            })();
            host.emit("native-models", json!({"kind": kind, "models": asked.as_ref().ok(), "error": asked.as_ref().err()}));
        });
        Ok(())
    }
    pub(super) fn took_profiles(&mut self, mut list: Vec<pado_core::profiles::Profile>) {
        for p in &mut list {
            p.env.iter_mut().for_each(|v| v.value.clear());
        }
        if !list.iter().any(|p| p.id == self.profile) {
            self.profile.clear();
        }
        self.profiles = list;
    }
    /// Keeps a new profile. One with variables is kept only with `confirmed`: **the caller has
    /// shown them in the system's own dialog and the user said yes** (`Editor::profile_submit`).
    pub fn add_profile(&mut self, profile: pado_core::profiles::Profile, confirmed: bool) -> Result<(), String> {
        let saved = if confirmed { pado_core::profiles::save(&Confirmed(&*self.host), profile) } else { pado_core::profiles::save(&*self.host, profile) }?;
        self.took_profiles(saved.ok_or(i18n::t("work.agents.profile.env_confirm"))?);
        Ok(())
    }
    /// Changes how a profile works: read again from the file (the screen's copy has no values),
    /// changed, and saved. The variables stay as they are, so nothing needs asking.
    pub fn edit_profile(&mut self, id: &str, change: impl FnOnce(&mut pado_core::profiles::Profile)) -> Result<(), String> {
        let mut profile = pado_core::profiles::load_checked(&*self.host)?.into_iter().find(|p| p.id == id).ok_or(i18n::t("work.agents.profile.not_found"))?;
        change(&mut profile);
        native_profile(&profile)?;
        let saved = pado_core::profiles::save(&*self.host, profile)?;
        self.took_profiles(saved.ok_or(i18n::t("work.agents.profile.env_change"))?);
        Ok(())
    }
    /// The role after the one a profile has, among the library's roles; after the last, none.
    pub fn next_role(&self, current: &str) -> String {
        let roles: Vec<&str> = self.library.iter().filter(|p| p.kind == "role").map(|p| p.name.as_str()).collect();
        match roles.iter().position(|r| *r == current) {
            Some(at) => roles.get(at + 1).map(|r| r.to_string()).unwrap_or_default(),
            None => roles.first().map(|r| r.to_string()).unwrap_or_default(),
        }
    }
    /// Removes a profile and the secrets kept for it. **Called after the system's own dialog**
    /// (`Editor::remove_profile_dialog`): the secrets do not come back.
    pub fn remove_profile(&mut self, id: &str) -> Result<(), String> {
        let list = pado_core::profiles::remove(&*self.host, id)?;
        self.took_profiles(list);
        Ok(())
    }
    pub fn cycle_profile(&mut self, item: Option<&str>) -> Result<(), String> {
        let current = item.and_then(|id| self.board.items.iter().find(|i| i.id == id)).map(|i|i.profile.as_str()).unwrap_or(&self.profile);
        let next = if current.is_empty() { self.profiles.first().map(|p|p.id.clone()).unwrap_or_default() } else {
            self.profiles.iter().position(|p|p.id == current).and_then(|n|self.profiles.get(n+1)).map(|p|p.id.clone()).unwrap_or_default()
        };
        if let Some(id) = item {
            let item = self.board.items.iter_mut().find(|i| i.id == id && i.status == "todo").ok_or(i18n::t("work.agents.profile.todo_only"))?;
            item.profile = next;
            self.save_board()
        } else { self.choose_profile(&next); Ok(()) }
    }
    /// Chooses the profile new tasks start with ("" for none), and keeps the choice for the next run.
    pub fn choose_profile(&mut self, id: &str) {
        self.profile = id.to_string();
        if let Err(error) = pado_core::appstate::set(&*self.host, PROFILE_KEY.into(), if id.is_empty() { Value::Null } else { json!(id) }) {
            self.error = error;
        }
    }
    /// An agent said it hit its limit: written down with what Pado had seen it use before, which
    /// is what a limit is learned from.
    pub(super) fn note_limit_hit(&mut self, agent: &str) {
        let hours = self.limit_settings.get(agent).map(|s| s.hours).filter(|h| *h > 0).unwrap_or(pado_core::limits::DEFAULT_HOURS);
        match pado_core::limits::note_hit(&*self.host, &self.limit_uses, agent, now(), hours) {
            Ok(Some(hit)) => self.limit_hits.push(hit),
            Ok(None) => {}
            Err(error) => self.error = error,
        }
    }
    /// An agent's limit and how much of it is used, from what the user said or what Pado has seen.
    pub fn limit_status(&self, agent: &str) -> Option<pado_core::limits::Status> {
        let reported = self.limit_reported.get(agent).map(Vec::as_slice).unwrap_or(&[]);
        pado_core::limits::status(reported, self.limit_settings.get(agent), &self.limit_hits, &self.limit_uses, agent, now())
    }
    /// The windows the agent itself has reported that have not started over, shortest first.
    pub fn limit_windows(&self, agent: &str) -> Vec<pado_core::limits::Window> {
        let t = now();
        let mut windows: Vec<_> = self.limit_reported.get(agent).into_iter().flatten().filter(|w| w.resets_at.is_none_or(|at| at > t)).cloned().collect();
        windows.sort_by_key(|w| w.hours);
        windows
    }
    /// States an agent's limit (0 tokens takes it back); `hours` is one of `limits::HOURS`.
    pub fn choose_limit(&mut self, agent: &str, tokens: u64, hours: u64) {
        let setting = pado_core::limits::Setting { tokens, hours };
        let kept = (tokens > 0).then_some(&setting);
        match pado_core::limits::set_setting(&*self.host, agent, kept) {
            Ok(()) => {
                if tokens > 0 { self.limit_settings.insert(agent.to_string(), setting); } else { self.limit_settings.remove(agent); }
            }
            Err(error) => self.error = error,
        }
    }
    /// What the folder's record says of each agent and model it has seen, for the picker: how often
    /// the work was taken as it came, and the mean tokens and seconds.
    pub fn record_stats(&self) -> Vec<pado_core::dispatch::Stat> {
        pado_core::dispatch::stats(&self.dispatch)
    }
    /// Chooses the library role new tasks are given ("" for none), and keeps the choice. A profile's own role comes first.
    pub fn choose_role(&mut self, name: &str) {
        let name = if pado_core::library::valid_name(name) { name } else { "" };
        self.role = name.to_string();
        let kept = if name.is_empty() { Value::Null } else { json!(name) };
        if let Err(error) = pado_core::appstate::set(&*self.host, ROLE_KEY.into(), kept) {
            self.error = error;
        }
    }
    /// How work with each role went for an agent in this folder: (role, outcomes, good ones).
    pub fn role_stats(&self, agent: &str) -> Vec<(String, u32, u32)> {
        let mut out: Vec<(String, u32, u32)> = vec![];
        for o in self.dispatch.iter().filter(|o| o.agent == agent && !o.role.is_empty()) {
            match out.iter_mut().find(|(r, ..)| *r == o.role) {
                Some(row) => { row.1 += 1; row.2 += u32::from(o.good); }
                None => out.push((o.role.clone(), 1, u32::from(o.good))),
            }
        }
        out
    }
    /// The roles in the library, by name.
    pub fn role_names(&self) -> Vec<String> {
        self.library.iter().filter(|p| p.kind == "role").map(|p| p.name.clone()).collect()
    }
    /// Who the director would give a new task to, by agent and model, from this folder's record
    /// with the cost of each and what is left under each agent's limit weighed. Advice only.
    pub fn advised(&self) -> pado_core::dispatch::Advised {
        use pado_core::dispatch::Pick;
        let ready: Vec<&String> = self.installed.iter().filter(|(_, ready)| *ready).map(|(id, _)| id).collect();
        // The engine takes sixteen: each agent on its own choice first, then the models each is known to have.
        let mut picks: Vec<Pick> = ready.iter().map(|id| Pick { agent: (*id).clone(), model: String::new() }).collect();
        for id in &ready {
            let models: Vec<String> = if id.as_str() == "claude" { ["opus", "sonnet", "haiku"].map(String::from).to_vec() } else { self.agent_models.get(*id).map(|m| m.iter().map(|(model, _)| model.clone()).collect()).unwrap_or_default() };
            picks.extend(models.into_iter().map(|model| Pick { agent: (*id).clone(), model }));
        }
        picks.truncate(16);
        let room = ready.iter().filter_map(|id| self.limit_status(id).map(|s| ((*id).clone(), (1.0 - s.ratio()).clamp(0.0, 1.0)))).collect();
        pado_core::dispatch::advise_picks(&self.dispatch, "", &[], &picks, &room, (self.time_limit > 0).then_some(self.time_limit), &self.role_names())
    }
}

#[cfg(test)]
mod adding_tests {
    use super::*;

    #[test]
    fn an_agent_being_added_stays_one_when_the_box_is_clicked() {
        let mut w = Workspace::new(None).unwrap();
        w.view = View::Agents;
        w.draft_parts = vec!["half".into()];
        w.start_adding_agent();
        assert!(w.adding_agent && w.typing && w.draft_parts.is_empty());
        // Its name typed, then the box clicked to type the command.
        w.draft_parts.push("Hermes".into());
        w.type_in_box();
        assert!(w.adding_agent);
        assert_eq!(w.draft_parts, ["Hermes"]);
        // An MCP server is another line from the start.
        w.start_adding_mcp();
        assert!(!w.adding_agent && w.draft_parts.is_empty() && w.input.is_some());
    }

    #[test]
    fn the_agent_sheet_opened_by_its_button_takes_the_arrows_and_enter() {
        let mut w = Workspace::new(None).unwrap();
        w.type_in_box();
        assert!(w.typing);
        w.set_picking(true);
        assert!(w.picker_has_keys());
        // Clicking the box again gives the keys back to it, the sheet still open.
        w.type_in_box();
        assert!(w.picking && !w.picker_has_keys());
    }
}
