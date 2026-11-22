//! The first-run guide: language, theme, keys, settings from another editor, agents, the recent
//! context, tab completion, then a start. Shown until `pado.setup.done` is true, and again from
//! the settings at any time. Each step keeps its choice in `settings.json` as it is made; leaving
//! with Esc keeps only that the guide was seen, so a choice not made stays as it was.
use super::*;
use crate::workspace::settings::{DEFAULT_AGENT_KEY, KEYMAP_KEY};
use pado_core::import::Source;
use serde_json::Map;

/// The steps, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Language,
    Theme,
    Keymap,
    Import,
    Agents,
    Context,
    Completion,
    Done,
}

impl Step {
    pub const ALL: [Step; 8] = [Self::Language, Self::Theme, Self::Keymap, Self::Import, Self::Agents, Self::Context, Self::Completion, Self::Done];
}

/// The keys the keys step shows, by what they do. Each is bound (a test in `main` checks).
pub const KEYS: [(&str, &[&str]); 7] = [
    ("onboarding.keys.find", &["Ctrl", "P"]),
    ("onboarding.keys.palette", &["Ctrl", "Shift", "P"]),
    ("onboarding.keys.agent", &["Ctrl", "L"]),
    ("onboarding.keys.board", &["Ctrl", "Shift", "L"]),
    ("onboarding.keys.longer", &["Alt", "\\"]),
    ("onboarding.keys.terminal", &["Ctrl", "`"]),
    ("onboarding.keys.settings", &["Ctrl", ","]),
];

/// Where the guide is and what it has found so far.
#[derive(Clone, Debug, Default)]
pub struct Onboarding {
    pub at: usize,
    /// The editors found on this computer; looked for when the step is first shown.
    pub sources: Option<Vec<Source>>,
    pub picked: Option<usize>,
    /// What the last import did: how many settings it took, or why it couldn't.
    pub imported: Option<Result<usize, String>>,
    /// The recent-context choice on screen; the current setting until the user picks.
    pub recent: Option<bool>,
}

impl Onboarding {
    pub fn step(&self) -> Step {
        Step::ALL[self.at.min(Step::ALL.len() - 1)]
    }
    pub fn last(&self) -> bool {
        self.at + 1 >= Step::ALL.len()
    }
}

/// Takes `settings` (an editor's, as found) into the editor's own settings: the keys the native
/// editor reads, kept the way it keeps them. How many were taken.
pub fn import_into(data: &Path, settings: &Map<String, Value>) -> Result<usize, String> {
    let taken = pado_core::import::editor_settings(settings);
    if taken.is_empty() {
        return Ok(0);
    }
    let mut prefs = crate::theme::editor_prefs();
    for (key, value) in &taken {
        match key.as_str() {
            "editor.fontSize" => prefs.font_size = value.as_f64().unwrap_or(prefs.font_size as f64) as f32,
            "editor.lineHeight" => {
                // VS Code reads a small number as a multiple of the font size.
                let n = value.as_f64().unwrap_or(0.) as f32;
                if n > 0. {
                    prefs.line_height = if n < 8. { (n * prefs.font_size).round() } else { n };
                }
            }
            "editor.tabSize" => prefs.tab_size = value.as_u64().unwrap_or(prefs.tab_size as u64).min(8) as u8,
            "editor.insertSpaces" => prefs.insert_spaces = value.as_bool().unwrap_or(prefs.insert_spaces),
            "editor.lineNumbers" => prefs.line_numbers = value.as_bool().unwrap_or_else(|| value.as_str() != Some("off")),
            _ => {}
        }
    }
    crate::theme::set_editor_prefs(data, prefs)?;
    Ok(taken.len())
}

/// Keeps the end of the guide. Gone through to the end, what is on screen becomes the setting
/// where none was made yet (language, theme, keys, agent; `recent` when the step was passed).
/// Skipped, only that it was seen.
pub fn finish(data: &Path, through: bool, agent: &str, recent: Option<bool>) -> Result<(), String> {
    let mut values: Vec<(&str, Value)> = vec![("pado.setup.done", Value::Bool(true))];
    if through {
        let unset = |key: &str| crate::theme::setting(data, key).is_none();
        if unset("pado.ui.language") {
            values.push(("pado.ui.language", json!(crate::i18n::choice().name())));
        }
        if unset("workbench.colorTheme") {
            values.push(("workbench.colorTheme", json!(crate::theme::name())));
        }
        if unset(KEYMAP_KEY) {
            values.push((KEYMAP_KEY, json!("vscode")));
        }
        if unset(DEFAULT_AGENT_KEY) && !agent.is_empty() {
            values.push((DEFAULT_AGENT_KEY, json!(agent)));
        }
    }
    if let Some(on) = recent {
        values.push((tasks::RECENT_CONTEXT_KEY, json!(on)));
    }
    crate::theme::put_settings(data, &values)
}

/// How to get an agent that is not installed, for the user to copy: Pado runs nothing.
pub fn install_command(id: &str) -> Option<&'static str> {
    match id {
        "claude" => Some("npm install -g @anthropic-ai/claude-code"),
        "codex" => Some("npm install -g @openai/codex"),
        "opencode" => Some("npm install -g opencode-ai"),
        _ => None,
    }
}

impl Workspace {
    /// Opens the guide at its first step, with the current settings chosen.
    pub fn open_onboarding(&mut self) {
        self.onboarding = Some(Onboarding { recent: Some(self.recent_context), ..Default::default() });
    }
    /// Moves one step on (or back), looking for what the next step needs the first time it shows.
    /// Passing the context step keeps the choice on screen.
    pub fn onboarding_step(&mut self, forward: bool) {
        let Some(ob) = self.onboarding.as_mut() else { return };
        if forward && ob.step() == Step::Context {
            let on = ob.recent.unwrap_or(self.recent_context);
            self.set_recent_context(on);
        }
        let Some(ob) = self.onboarding.as_mut() else { return };
        if forward {
            if ob.last() {
                return self.close_onboarding(true);
            }
            ob.at += 1;
        } else {
            ob.at = ob.at.saturating_sub(1);
        }
        match ob.step() {
            Step::Import if ob.sources.is_none() => {
                ob.sources = Some(pado_core::import::app_data().map(|dir| pado_core::import::find(&dir)).unwrap_or_default());
                ob.picked = ob.sources.as_ref().and_then(|list| list.iter().position(|s| !s.unsupported && !pado_core::import::editor_settings(&s.settings).is_empty()));
            }
            Step::Agents => self.installed = installed_agents(),
            Step::Completion if crate::ai::detect::found().is_none() && !crate::ai::detect::looking() => crate::ai::detect::start(),
            _ => {}
        }
    }
    /// Brings the picked editor's settings over.
    pub fn onboarding_import(&mut self) {
        let Some(ob) = self.onboarding.as_mut() else { return };
        let Some(source) = ob.picked.and_then(|i| ob.sources.as_ref()?.get(i)) else { return };
        ob.imported = Some(import_into(&self.host.data, &source.settings));
    }
    /// Closes the guide; `through` when it was gone through to the end rather than skipped.
    pub fn close_onboarding(&mut self, through: bool) {
        let Some(ob) = self.onboarding.take() else { return };
        // The context choice counts only when its step was passed.
        let recent = (through || ob.at > Step::ALL.iter().position(|s| *s == Step::Context).unwrap_or(0)).then_some(self.recent_context);
        if let Err(error) = finish(&self.host.data, through, &self.agent, recent) {
            self.error = error;
        }
    }
    /// Shows a part of the settings, leaving a search.
    pub fn show_settings(&mut self, index: u8) {
        self.settings_tab = index;
        if self.ai_field == Some(crate::native_ui::SEARCH_FIELD) {
            self.input = None;
            self.typing = false;
            self.ai_field = None;
        }
        self.open = true;
        self.view = View::Settings;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pado-onboarding-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn going_through_keeps_every_choice_and_reopening_starts_again() {
        let data = folder("through");
        assert!(!crate::theme::setup_done(&data));
        finish(&data, true, "claude", Some(false)).unwrap();
        assert!(crate::theme::setup_done(&data));
        for key in ["pado.ui.language", "workbench.colorTheme", KEYMAP_KEY, DEFAULT_AGENT_KEY, tasks::RECENT_CONTEXT_KEY] {
            assert!(crate::theme::setting(&data, key).is_some(), "{key} was not kept");
        }
        assert_eq!(crate::theme::setting(&data, KEYMAP_KEY), Some(json!("vscode")));
        // Gone through again with other choices already made: those stay.
        crate::theme::put_setting(&data, DEFAULT_AGENT_KEY, json!("codex")).unwrap();
        finish(&data, true, "claude", None).unwrap();
        assert_eq!(crate::theme::setting(&data, DEFAULT_AGENT_KEY), Some(json!("codex")));
        assert_eq!(crate::theme::setting(&data, tasks::RECENT_CONTEXT_KEY), Some(json!(false)));
        // Opened again from the settings: from the first step.
        let ob = Onboarding::default();
        assert_eq!(ob.step(), Step::Language);
        assert_eq!(Onboarding { at: 7, ..Default::default() }.step(), Step::Done);
        assert!(Onboarding { at: 7, ..Default::default() }.last());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn skipping_keeps_only_that_the_guide_was_seen() {
        let data = folder("skip");
        crate::theme::put_setting(&data, tasks::RECENT_CONTEXT_KEY, json!(true)).unwrap();
        finish(&data, false, "claude", None).unwrap();
        assert!(crate::theme::setup_done(&data));
        assert_eq!(crate::theme::setting(&data, tasks::RECENT_CONTEXT_KEY), Some(json!(true)));
        assert!(crate::theme::setting(&data, KEYMAP_KEY).is_none() && crate::theme::setting(&data, DEFAULT_AGENT_KEY).is_none());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn an_editors_settings_come_over_from_a_fake_vs_code_folder() {
        let app_data = folder("appdata");
        let user = app_data.join("Code").join("User");
        std::fs::create_dir_all(&user).unwrap();
        std::fs::write(user.join("settings.json"), "{\n  // from VS Code\n  \"editor.fontSize\": 16,\n  \"editor.tabSize\": 2,\n  \"editor.lineNumbers\": \"off\",\n  \"workbench.colorTheme\": \"Monokai\",\n}").unwrap();
        let found = pado_core::import::find(&app_data);
        assert_eq!(found.len(), 1);
        let data = folder("imported");
        assert_eq!(import_into(&data, &found[0].settings).unwrap(), 3);
        assert_eq!(crate::theme::setting(&data, "editor.fontSize"), Some(json!(16.0)));
        assert_eq!(crate::theme::setting(&data, "editor.tabSize"), Some(json!(2)));
        assert_eq!(crate::theme::setting(&data, "editor.lineNumbers"), Some(json!("off")));
        // The other editor's theme is not taken.
        assert!(crate::theme::setting(&data, "workbench.colorTheme").is_none());
        let _ = std::fs::remove_dir_all(&app_data);
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn install_commands_are_offered_for_the_agents_pado_knows() {
        assert!(install_command("claude").is_some() && install_command("codex").is_some());
        assert!(install_command("someone-else").is_none());
    }
}
