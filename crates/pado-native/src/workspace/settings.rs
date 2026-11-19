//! Settings: the gate's policy, providers, the shell, the model picker, time limits, and what Pado keeps on disk.
use super::*;

impl Workspace {
    pub fn gate_policy(&self) -> pado_core::gate::Policy {
        pado_core::gate::policy(&*self.host)
    }
    /// Changes when the gate asks and whether it blocks danger. Asking more or blocking just
    /// happens; `confirmed` says the user has just agreed, in the system's own dialog, to a
    /// change that asks less or no longer blocks.
    pub fn set_gate_policy(&mut self, next: pado_core::gate::Policy, confirmed: bool) -> Result<(), String> {
        if pado_core::gate::loosens(&self.gate_policy(), &next) && !confirmed {
            return Err("확인이 필요한 변경이에요".into());
        }
        pado_core::gate::policy_store(&*self.host, &next)
    }
    /// Keeps one provider setting ("fim", "edit": an address; "model": a name) and puts it to use.
    /// An empty value turns it off. **An address that is not on this computer is kept only after
    /// the system's own dialog** (`Editor::settings_submit`): code goes to it.
    pub fn set_ai(&mut self, field: &str, value: &str) -> Result<(), String> {
        let value = value.trim();
        let kept = match field {
            "fim" | "edit" if !value.is_empty() => crate::ai::checked_url(value)?.0,
            "model" => value.chars().take(200).collect(),
            _ => String::new(),
        };
        let mut provider = crate::ai::provider();
        let key = match field {
            "fim" => { provider.fim_url = kept.clone(); "pado.ai.fim_url" }
            "edit" => { provider.edit_url = kept.clone(); "pado.ai.edit_url" }
            "model" => { provider.edit_model = kept.clone(); "pado.ai.edit_model" }
            _ => return Err("알 수 없는 설정이에요".into()),
        };
        pado_core::appstate::set(&*self.host, key.into(), if kept.is_empty() { Value::Null } else { json!(kept) })?;
        crate::ai::set_provider(provider);
        Ok(())
    }
    /// Chooses the shell new terminals start, and keeps the choice for the next run.
    pub fn choose_shell(&mut self, id: &str) {
        self.shell = id.to_string();
        if let Err(error) = pado_core::appstate::set(&*self.host, SHELL_KEY.into(), json!(id)) {
            self.error = error;
        }
    }
    /// Steps through ready providers in the model picker (`delta` = -1 or +1).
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
        self.copy_note = format!("복사본 {gone}개를 지워 {} 비웠어요. 대화는 그대로예요.{}", crate::native_ui::size_text(bytes), if kept > 0 { format!(" {kept}개는 그 사이 바뀌었거나 지우지 못해서 남겼어요.") } else { String::new() });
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
