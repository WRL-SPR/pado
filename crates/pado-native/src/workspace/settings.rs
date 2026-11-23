//! Settings: the gate's policy, providers, the shell, the model picker, time limits, and what Pado keeps on disk.
use crate::i18n;
use super::*;
use crate::ai::provider::{Kind, Link};

/// The inline providers, in the order they are tried (settings.json).
pub const CHAIN_KEY: &str = "pado.ai.chain";
/// How each provider's suggestions fared (shown, taken, turned down), on this computer only. Counts,
/// not a setting: kept in state.json.
pub const STATS_KEY: &str = "pado.ai.stats";
/// The single completion address older settings kept, and the instructed edit's address and model.
pub const TAB_URL_KEY: &str = "pado.ai.tab.url";
pub const EDIT_URL_KEY: &str = "pado.ai.edit.url";
pub const EDIT_MODEL_KEY: &str = "pado.ai.edit.model";
/// Files tab completion is not asked about, as patterns (`*.md`, `generated/*`).
pub const EXCLUDE_KEY: &str = "pado.ai.tab.excludeGlobs";
/// The agent new tasks start with when none was chosen last, and each agent's model and effort.
pub const DEFAULT_AGENT_KEY: &str = "pado.agents.default";
pub const AGENT_DEFAULTS_KEY: &str = "pado.agents.defaults";
/// The key preset. Only VS Code's is there yet.
pub const KEYMAP_KEY: &str = "pado.editor.keymap";
pub const KEYMAPS: [&str; 3] = ["vscode", "jetbrains", "vim"];
/// What the window marks with a badge: a task done, the gate asking, background workers.
pub const NOTIFY_KEYS: [(&str, bool); 3] = [("pado.notifications.taskDone", true), ("pado.notifications.gateAsk", true), ("pado.notifications.backgroundWorkers", false)];

/// The defaults for new tasks the settings and the first-run guide set: an agent, and a model and
/// an effort for each agent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentDefaults {
    pub agent: String,
    pub models: HashMap<String, String>,
    pub efforts: HashMap<String, String>,
}

impl AgentDefaults {
    pub fn load(data: &Path) -> Self {
        let agent = crate::theme::setting(data, DEFAULT_AGENT_KEY).and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default().chars().take(60).collect();
        let all = crate::theme::setting(data, AGENT_DEFAULTS_KEY).and_then(|v| v.as_object().cloned()).unwrap_or_default();
        let field = |name: &str| all.iter().filter_map(|(kind, v)| Some((kind.clone(), v[name].as_str().filter(|s| !s.is_empty())?.chars().take(100).collect()))).collect();
        Self { agent, models: field("model"), efforts: field("effort") }
    }
}

/// The key preset chosen; VS Code's when none is.
pub fn keymap(data: &Path) -> String {
    crate::theme::setting(data, KEYMAP_KEY).and_then(|v| v.as_str().map(str::to_string)).filter(|k| KEYMAPS.contains(&k.as_str())).unwrap_or_else(|| "vscode".into())
}
/// Whether a kind of badge is on.
pub fn notify(data: &Path, key: &str) -> bool {
    let default = NOTIFY_KEYS.iter().find(|(k, _)| *k == key).is_some_and(|(_, on)| *on);
    crate::theme::setting(data, key).and_then(|v| v.as_bool()).unwrap_or(default)
}

impl Workspace {
    pub fn gate_policy(&self) -> pado_core::gate::Policy {
        pado_core::gate::policy(&*self.host)
    }
    /// Changes when the gate asks and whether it blocks danger. Asking more or blocking just
    /// happens; `confirmed` says the user has just agreed, in the system's own dialog, to a
    /// change that asks less or no longer blocks.
    pub fn set_gate_policy(&mut self, next: pado_core::gate::Policy, confirmed: bool) -> Result<(), String> {
        if pado_core::gate::loosens(&self.gate_policy(), &next) && !confirmed {
            return Err(i18n::t("work.board.flow_confirm").into());
        }
        pado_core::gate::policy_store(&*self.host, &next)
    }
    /// Keeps one provider setting ("fim", "edit": an address; "model": a name) and puts it to use.
    /// An empty value turns it off. **An address that is not on this computer is kept only after
    /// the system's own dialog** (`Editor::settings_submit`): code goes to it.
    pub fn set_ai(&mut self, field: &str, value: &str) -> Result<(), String> {
        let value = value.trim();
        // One more provider for the chain ("fim:zeta" and the like): "URL [model]", or Copilot's program.
        if let Some(kind) = Kind::of_field(field) {
            return if value.is_empty() { Ok(()) } else { self.add_completion(Link::parse(kind, value)?) };
        }
        // The files left out: patterns split at commas or spaces. Empty brings the default back.
        // The private addresses offline mode still reaches. Empty leaves only this computer.
        if field == "net_allow" {
            let entries = pado_core::net::parse_allow(value).map_err(|e| i18n::core(&e).into_owned())?;
            crate::theme::put_setting(&self.host.data, pado_core::net::ALLOW_KEY, if entries.is_empty() { Value::Null } else { json!(entries) })?;
            pado_core::net::set(pado_core::net::offline(), &entries);
            return Ok(());
        }
        if field == "exclude" {
            let globs: Vec<String> = value.split([',', ' ']).map(str::trim).filter(|g| !g.is_empty()).take(50).map(|g| g.chars().take(200).collect()).collect();
            crate::theme::put_setting(&self.host.data, EXCLUDE_KEY, if globs.is_empty() { Value::Null } else { json!(globs) })?;
            crate::ai::set_excludes((!globs.is_empty()).then_some(globs));
            return Ok(());
        }
        let kept = match field {
            "fim" | "edit" if !value.is_empty() => crate::ai::checked_url(value)?.0,
            "model" => value.chars().take(200).collect(),
            _ => String::new(),
        };
        let mut provider = crate::ai::provider();
        let key = match field {
            "fim" => { provider.fim_url = kept.clone(); TAB_URL_KEY }
            "edit" => { provider.edit_url = kept.clone(); EDIT_URL_KEY }
            "model" => { provider.edit_model = kept.clone(); EDIT_MODEL_KEY }
            _ => return Err(i18n::t("work.settings.unknown").into()),
        };
        crate::theme::put_setting(&self.host.data, key, if kept.is_empty() { Value::Null } else { json!(kept) })?;
        crate::ai::set_provider(provider);
        Ok(())
    }
    /// Puts the kept inline providers and their counts to use. Read once, when the editor first
    /// has a workspace: before that no provider is asked.
    pub fn load_completion(&self) {
        let chain: Vec<Link> = crate::theme::setting(&self.host.data, CHAIN_KEY).and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
        crate::ai::set_chain(chain);
        crate::ai::set_excludes(crate::theme::setting(&self.host.data, EXCLUDE_KEY).and_then(|v| serde_json::from_value(v).ok()));
        crate::ai::provider::stats::load(pado_core::appstate::load(&*self.host).get(STATS_KEY));
    }
    /// Starts the counts over, on screen and on disk.
    pub fn reset_completion_stats(&mut self) {
        crate::ai::provider::stats::load(None);
        if let Err(error) = pado_core::appstate::set(&*self.host, STATS_KEY.into(), Value::Null) {
            self.error = error;
        }
    }
    /// Keeps the counts, when they changed since the last time.
    pub fn save_completion_stats(&self) {
        if let Some(counts) = crate::ai::provider::stats::changed() {
            let _ = pado_core::appstate::set(&*self.host, STATS_KEY.into(), counts);
        }
    }
    fn keep_chain(&mut self, chain: Vec<Link>) -> Result<(), String> {
        crate::theme::put_setting(&self.host.data, CHAIN_KEY, if chain.is_empty() { Value::Null } else { json!(chain) })?;
        if !chain.iter().any(|l| l.kind == Kind::Copilot) {
            crate::ai::copilot::stop();
        }
        crate::ai::set_chain(chain);
        Ok(())
    }
    /// The chain as the settings show it: the kept one, or the single address older settings kept.
    fn shown_chain(&self) -> Vec<Link> {
        let kept = crate::ai::kept_chain();
        if !kept.is_empty() {
            return kept;
        }
        Some(crate::ai::provider().fim_url).filter(|u| !u.is_empty()).map(|url| vec![Link { kind: Kind::Infill, url, model: String::new() }]).unwrap_or_default()
    }
    /// Adds a provider at the end of the chain. **One off this computer only after the system's
    /// own dialog** (`Editor::settings_submit` and the settings' "add" buttons).
    pub fn add_completion(&mut self, link: Link) -> Result<(), String> {
        let mut chain = self.shown_chain();
        if chain.contains(&link) {
            return Err(i18n::t("work.settings.provider_exists").into());
        }
        if chain.len() >= crate::ai::provider::CHAIN_MOST {
            return Err(i18n::tr!("work.settings.provider_limit", v = crate::ai::provider::CHAIN_MOST));
        }
        chain.push(link);
        self.keep_chain(chain)?;
        // The older single address is now in the chain.
        self.set_ai("fim", "")
    }
    /// Moves a provider one place earlier in the chain.
    pub fn raise_completion(&mut self, i: usize) -> Result<(), String> {
        let mut chain = self.shown_chain();
        if i == 0 || i >= chain.len() {
            return Ok(());
        }
        chain.swap(i - 1, i);
        self.keep_chain(chain)?;
        self.set_ai("fim", "")
    }
    pub fn remove_completion(&mut self, i: usize) -> Result<(), String> {
        let mut chain = self.shown_chain();
        if i >= chain.len() {
            return Ok(());
        }
        chain.remove(i);
        self.keep_chain(chain)?;
        self.set_ai("fim", "")
    }
    /// The agent "suggest more" (Alt+\) asks: the one chosen for tasks, when it speaks ACP. Its
    /// id, name, program, arguments, and the folder it works in.
    pub fn longer_agent(&self) -> Result<(String, String, String, Vec<String>, PathBuf), String> {
        let label = crate::acp::label(&self.agent);
        let Some((program, args)) = crate::acp::program(&self.agent) else {
            return Err(i18n::tr!("work.settings.longer_acp_only", label = label));
        };
        let exe = agent_exe(&program).ok_or(i18n::tr!("work.settings.install_first", label = label))?;
        Ok((self.agent.clone(), label, exe, args, self.root.clone().unwrap_or_else(std::env::temp_dir)))
    }
    /// Chooses the shell new terminals start, and keeps the choice for the next run.
    pub fn choose_shell(&mut self, id: &str) {
        self.shell = id.to_string();
        if let Err(error) = crate::theme::put_setting(&self.host.data, SHELL_KEY, json!(id)) {
            self.error = error;
        }
    }
    /// Sets the agent new tasks start with when none was chosen last, and uses it now.
    pub fn set_default_agent(&mut self, kind: &str) {
        if let Err(error) = crate::theme::put_setting(&self.host.data, DEFAULT_AGENT_KEY, json!(kind)) {
            self.error = error;
            return;
        }
        self.choose_agent(kind);
    }
    /// Sets an agent's default model or effort (`field` "model" or "effort"; "" leaves it to the
    /// agent), and uses it now.
    pub fn set_agent_default(&mut self, kind: &str, field: &str, value: &str) {
        let mut all = crate::theme::setting(&self.host.data, AGENT_DEFAULTS_KEY).and_then(|v| v.as_object().cloned()).unwrap_or_default();
        let entry = all.entry(kind.to_string()).or_insert_with(|| json!({}));
        if !entry.is_object() {
            *entry = json!({});
        }
        let object = entry.as_object_mut().expect("an object");
        if value.is_empty() { object.remove(field); } else { object.insert(field.into(), json!(value)); }
        if object.is_empty() {
            all.remove(kind);
        }
        if let Err(error) = crate::theme::put_setting(&self.host.data, AGENT_DEFAULTS_KEY, if all.is_empty() { Value::Null } else { Value::Object(all) }) {
            self.error = error;
            return;
        }
        if field == "model" { self.choose_model(kind, value) } else { self.choose_effort(kind, value) }
    }
    /// Turns offline mode on or off, and keeps it. On, nothing Pado itself opens goes off this
    /// computer and the allowed list (pado_core::net); Copilot's server is stopped with it.
    pub fn set_offline(&mut self, on: bool) {
        if let Err(error) = crate::theme::put_setting(&self.host.data, pado_core::net::OFFLINE_KEY, if on { json!(true) } else { Value::Null }) {
            self.error = error;
            return;
        }
        pado_core::net::set(on, &pado_core::net::allowed());
        if on {
            crate::ai::copilot::stop();
        }
    }
    /// Keeps one plain setting the settings view switches (a badge, the key preset).
    pub fn put_setting(&mut self, key: &str, value: Value) {
        if let Err(error) = crate::theme::put_setting(&self.host.data, key, value) {
            self.error = error;
        }
    }
    /// Steps through ready providers in the model picker (`delta` = -1 or +1).
    /// Opens the agent/model sheet or puts it away. Open, its arrows and Enter are its own, not
    /// the box's: typing stops until the box is clicked again.
    pub fn set_picking(&mut self, on: bool) {
        self.picking = on;
        if on {
            self.typing = false;
        }
    }
    /// Whether the arrows and Enter go to the agent/model sheet rather than the box.
    pub fn picker_has_keys(&self) -> bool {
        self.picking && !self.typing
    }
    pub fn step_picker_agent(&mut self, delta: isize) {
        let ready: Vec<String> = self.installed.iter().filter(|(_, ok)| *ok).map(|(id, _)| id.clone()).collect();
        if ready.is_empty() {
            return;
        }
        let cur = ready.iter().position(|id| id == &self.agent).unwrap_or(0) as isize;
        let next = &ready[(cur + delta).rem_euclid(ready.len() as isize) as usize];
        self.choose_agent(next);
    }
    /// Steps through models (or Codex effort levels) for the active provider in the model picker.
    pub fn step_picker_model(&mut self, delta: isize) {
        if self.agent == "codex" {
            let levels = ["", "low", "medium", "high"];
            let cur_val = self.agent_effort.get("codex").map(String::as_str).unwrap_or("");
            let cur = levels.iter().position(|&v| v == cur_val).unwrap_or(0) as isize;
            let next = levels[(cur + delta).rem_euclid(levels.len() as isize) as usize];
            self.choose_effort("codex", next);
            return;
        }
        let mut choices: Vec<String> = vec![String::new()];
        if self.agent == "claude" {
            choices.extend(["opus", "sonnet", "haiku"].map(str::to_string));
        } else if let Some(list) = self.agent_models.get(&self.agent) {
            choices.extend(list.iter().map(|(id, _)| id.clone()));
        }
        if choices.len() <= 1 {
            return;
        }
        let cur_val = self.agent_model.get(&self.agent).map(String::as_str).unwrap_or("");
        let cur = choices.iter().position(|v| v == cur_val).unwrap_or(0) as isize;
        let next = choices[(cur + delta).rem_euclid(choices.len() as isize) as usize].clone();
        let kind = self.agent.clone();
        self.choose_model(&kind, &next);
    }
    /// Chooses the time new tasks are allowed (0 for none), and keeps the choice.
    pub fn choose_time_limit(&mut self, seconds: u64) {
        let seconds = if TIME_LIMITS.contains(&seconds) { seconds } else { 0 };
        self.time_limit = seconds;
        let kept = if seconds == 0 { Value::Null } else { json!(seconds) };
        if let Err(error) = pado_core::appstate::set(&*self.host, TIME_LIMIT_KEY.into(), kept) {
            self.error = error;
        }
    }
    /// Measures what Pado keeps on disk and works out what a clean-up would remove. Reads only.
    pub fn measure_storage(&mut self) {
        if self.measuring {
            return;
        }
        self.measuring = true;
        let host = self.host.clone();
        std::thread::spawn(move || {
            let parts = pado_core::storage::usage(&*host).unwrap_or_default();
            let plan = pado_core::storage::plan(&*host, SystemTime::now()).unwrap_or_default();
            let folders = pado_core::storage::by_folder(&*host).unwrap_or_default();
            host.emit("native-storage", json!({"parts": parts, "plan": plan, "folders": folders}));
        });
    }
    /// Looks at the open folder's task copies: how much room each takes and whether it holds
    /// changes that were not brought in. Reads only (walks the files and asks git).
    pub fn survey_copies(&mut self) {
        let Some(root) = self.root.as_ref().map(|r| r.to_string_lossy().to_string()) else { return };
        if self.surveying {
            return;
        }
        self.surveying = true;
        let copies: Vec<(String, String, String)> = self.tasks.iter().filter(|t| t["worktree"]["state"] == "open").filter_map(|t| Some((t["id"].as_str()?.to_string(), t["title"].as_str().unwrap_or("").chars().take(60).collect(), t["worktree"]["path"].as_str()?.to_string()))).filter(|(_, _, path)| places::in_copies(&*self.host, path)).collect();
        let host = self.host.clone();
        std::thread::spawn(move || {
            let rows: Vec<CopyRow> = copies.into_iter().map(|(task, title, path)| CopyRow { task, title, bytes: pado_core::storage::measure(Path::new(&path)).0, waiting: pado_core::worktree::unapplied(&path).ok().map(|files| files.len()) }).collect();
            host.emit("native-copies", json!({"root": root, "rows": rows}));
        });
    }
    /// The copies of the last look that deleting loses nothing from: nothing waiting there and
    /// the task not running.
    pub fn copies_done(&self) -> Vec<String> {
        self.copy_survey.iter().flatten().filter(|row| row.waiting == Some(0) && !self.busy.contains_key(&row.task)).map(|row| row.task.clone()).collect()
    }
    /// Deletes those copies; the conversations stay. Each is asked again first, so one that got
    /// changes since the look stays.
    pub fn sweep_copies(&mut self) {
        let (mut gone, mut bytes, mut kept) = (0, 0, 0);
        for id in self.copies_done() {
            let size = self.copy_survey.iter().flatten().find(|row| row.task == id).map_or(0, |row| row.bytes);
            if !self.copy_waiting(&id).is_empty() || self.remove_copy(&id).is_err() {
                kept += 1;
                continue;
            }
            gone += 1;
            bytes += size;
        }
        self.copy_note = i18n::tr!("work.settings.copies_cleaned", gone = gone, v = crate::native_ui::size_text(bytes), v2 = if kept > 0 { i18n::tr!("work.settings.copies_kept", kept = kept) } else { String::new() });
        self.survey_copies();
    }
    /// Removes what the last measurement said may go. **Called only after the user said yes in
    /// the system's own dialog**, which listed it (`Editor::clean_storage`).
    pub fn clean_storage(&mut self) {
        let Some((_, plan)) = self.storage.clone() else { return };
        if self.measuring || plan.is_empty() {
            return;
        }
        self.measuring = true;
        let host = self.host.clone();
        std::thread::spawn(move || {
            let done = pado_core::storage::clean(&*host, &plan);
            let parts = pado_core::storage::usage(&*host).unwrap_or_default();
            let left = pado_core::storage::plan(&*host, SystemTime::now()).unwrap_or_default();
            let folders = pado_core::storage::by_folder(&*host).unwrap_or_default();
            host.emit("native-storage", json!({"parts": parts, "plan": left, "folders": folders, "cleaned": done.as_ref().ok(), "error": done.as_ref().err()}));
        });
    }
}
