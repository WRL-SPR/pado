//! The first-run guide, three cards: how Pado looks (language and theme), the agent to work
//! with, then a start: the sample to try a first turn on, or a folder of one's own. The rest
//! (keys, another editor's settings, the recent context, tab completion) is in the settings,
//! which the last card points to. Shown until `pado.setup.done` is true, and again from the
//! settings at any time. Each card keeps its choice in `settings.json` as it is made; leaving
//! with Esc keeps only that the guide was seen, so a choice not made stays as it was.
use super::*;
use crate::workspace::settings::{DEFAULT_AGENT_KEY, KEYMAP_KEY};
use serde_json::Map;

/// The steps, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Look,
    Agents,
    Start,
}

impl Step {
    pub const ALL: [Step; 3] = [Self::Look, Self::Agents, Self::Start];
}

/// The keys the last card and the sample's last tip show, by what they do. Each is bound (a test
/// in `main` checks).
pub const KEYS: [(&str, &[&str]); 4] = [
    ("onboarding.keys.find", &["Ctrl", "P"]),
    ("onboarding.keys.agent", &["Ctrl", "L"]),
    ("onboarding.keys.palette", &["Ctrl", "Shift", "P"]),
    ("onboarding.keys.board", &["Ctrl", "Shift", "L"]),
];

/// The settings the guide leaves for later, by their place in the settings (`settings_meta`
/// ids), with what the last card calls them.
pub const LATER: [(&str, &str); 4] = [
    ("keymap", "onboarding.later.keys"),
    ("editor_import", "onboarding.later.import"),
    ("recent_context", "onboarding.later.context"),
    ("completion_chain", "onboarding.later.completion"),
];

/// Where the guide is.
#[derive(Clone, Debug, Default)]
pub struct Onboarding {
    pub at: usize,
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
/// where none was made yet (language, theme, keys, agent). Skipped, only that it was seen. On a
/// new install the recent context starts off: it sends what the user did lately to the agent's
/// company, which nobody should find on without having turned it on. An install that went
/// through the guide before keeps what it had.
pub fn finish(data: &Path, through: bool, agent: &str) -> Result<(), String> {
    let unset = |key: &str| crate::theme::setting(data, key).is_none();
    let mut values: Vec<(&str, Value)> = vec![("pado.setup.done", Value::Bool(true))];
    if !crate::theme::setup_done(data) && unset(tasks::RECENT_CONTEXT_KEY) {
        values.push((tasks::RECENT_CONTEXT_KEY, json!(false)));
    }
    if through {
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
    crate::theme::put_settings(data, &values)
}

/// Whether the recent context is on, as kept; when it was never chosen, on only for an install
/// that finished the guide before it started off (they have had it on all along).
pub fn recent_context(data: &Path) -> bool {
    crate::theme::setting(data, tasks::RECENT_CONTEXT_KEY).and_then(|v| v.as_bool()).unwrap_or_else(|| crate::theme::setup_done(data))
}

/// How to get an agent that is not installed, for the user to copy: Pado runs nothing.
pub fn install_command(id: &str) -> Option<&'static str> {
    match id {
        "claude" => Some("npm install -g @anthropic-ai/claude-code"),
        "codex" => Some("npm install -g @openai/codex"),
        "opencode" => Some("npm install -g opencode-ai"),
        // Its own installer, into the user's folder: no admin rights, `hermes` on the user's PATH.
        "hermes" => Some("iex (irm https://raw.githubusercontent.com/NousResearch/hermes-agent/main/scripts/install.ps1)"),
        _ => None,
    }
}

/// How to sign in to an agent, for the user to copy into a terminal. Pado can't tell whether an
/// installed agent is signed in until it is asked something, so this is shown for each one.
pub fn login_command(id: &str) -> Option<&'static str> {
    match id {
        "claude" => Some("claude auth login"),
        "codex" => Some("codex login"),
        "opencode" => Some("opencode auth login"),
        "antigravity" => Some("agy"),
        // Hermes has no sign-in of its own: it is told which model and provider to use.
        "hermes" => Some("hermes model"),
        _ => None,
    }
}

impl Workspace {
    /// Opens the guide at its first card.
    pub fn open_onboarding(&mut self) {
        self.onboarding = Some(Onboarding::default());
    }
    /// Moves one card on (or back).
    pub fn onboarding_step(&mut self, forward: bool) {
        let Some(ob) = self.onboarding.as_mut() else { return };
        if forward {
            if ob.last() {
                return self.close_onboarding(true);
            }
            ob.at += 1;
        } else {
            ob.at = ob.at.saturating_sub(1);
        }
        if ob.step() == Step::Agents {
            self.look_for_agents();
        }
    }
    /// Looks for the agents again, after one was installed or signed in to in a terminal. When
    /// the chosen one isn't ready and another is, that one is chosen.
    pub fn look_for_agents(&mut self) {
        self.installed = installed_agents();
        if !self.installed.iter().any(|(id, ready)| *id == self.agent && *ready) {
            if let Some((id, _)) = self.installed.iter().find(|(_, ready)| *ready).cloned() {
                self.choose_agent(&id);
            }
        }
    }
    /// Closes the guide; `through` when it was gone through to the end rather than skipped.
    pub fn close_onboarding(&mut self, through: bool) {
        if self.onboarding.take().is_none() {
            return;
        }
        if let Err(error) = finish(&self.host.data, through, &self.agent) {
            self.error = error;
        }
        self.recent_context = recent_context(&self.host.data);
    }
    /// Looks for other editors' settings on this computer (Settings → Editor).
    pub fn find_editor_settings(&mut self) {
        let found = pado_core::import::app_data().map(|dir| pado_core::import::find(&dir)).unwrap_or_default();
        self.editor_import = Some((found, None));
    }
    /// Brings the settings of the editor found at `at` over.
    pub fn import_editor_settings(&mut self, at: usize) {
        let data = self.host.data.clone();
        let Some((found, done)) = self.editor_import.as_mut() else { return };
        let Some(source) = found.get(at) else { return };
        *done = Some((at, import_into(&data, &source.settings)));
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
        finish(&data, true, "claude").unwrap();
        assert!(crate::theme::setup_done(&data));
        for key in ["pado.ui.language", "workbench.colorTheme", KEYMAP_KEY, DEFAULT_AGENT_KEY, tasks::RECENT_CONTEXT_KEY] {
            assert!(crate::theme::setting(&data, key).is_some(), "{key} was not kept");
        }
        assert_eq!(crate::theme::setting(&data, KEYMAP_KEY), Some(json!("vscode")));
        // Gone through again with other choices already made: those stay.
        crate::theme::put_setting(&data, DEFAULT_AGENT_KEY, json!("codex")).unwrap();
        finish(&data, true, "claude").unwrap();
        assert_eq!(crate::theme::setting(&data, DEFAULT_AGENT_KEY), Some(json!("codex")));
        // Opened again from the settings: from the first card; three in all.
        assert_eq!(Onboarding::default().step(), Step::Look);
        assert_eq!(Onboarding { at: 2 }.step(), Step::Start);
        assert!(Onboarding { at: 2 }.last() && !Onboarding { at: 1 }.last());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn skipping_keeps_only_that_the_guide_was_seen() {
        let data = folder("skip");
        crate::theme::put_setting(&data, tasks::RECENT_CONTEXT_KEY, json!(true)).unwrap();
        finish(&data, false, "claude").unwrap();
        assert!(crate::theme::setup_done(&data));
        assert_eq!(crate::theme::setting(&data, tasks::RECENT_CONTEXT_KEY), Some(json!(true)));
        assert!(crate::theme::setting(&data, KEYMAP_KEY).is_none() && crate::theme::setting(&data, DEFAULT_AGENT_KEY).is_none());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn the_recent_context_starts_off_on_a_new_install_only() {
        // A new install, skipped or gone through: off, and kept so.
        let fresh = folder("recent-new");
        assert!(!recent_context(&fresh));
        finish(&fresh, false, "").unwrap();
        assert_eq!(crate::theme::setting(&fresh, tasks::RECENT_CONTEXT_KEY), Some(json!(false)));
        assert!(!recent_context(&fresh));
        // An install that finished the guide before, never having chosen: on, as it was, and
        // going through the guide again does not change that.
        let old = folder("recent-old");
        crate::theme::put_setting(&old, "pado.setup.done", json!(true)).unwrap();
        assert!(recent_context(&old));
        finish(&old, true, "codex").unwrap();
        assert!(crate::theme::setting(&old, tasks::RECENT_CONTEXT_KEY).is_none() && recent_context(&old));
        // What the user chose is kept either way.
        crate::theme::put_setting(&old, tasks::RECENT_CONTEXT_KEY, json!(false)).unwrap();
        assert!(!recent_context(&old));
        let _ = std::fs::remove_dir_all(&fresh);
        let _ = std::fs::remove_dir_all(&old);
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
    fn install_and_sign_in_commands_are_offered_for_the_agents_pado_knows() {
        assert!(install_command("claude").is_some() && install_command("codex").is_some() && install_command("hermes").is_some());
        assert!(install_command("someone-else").is_none());
        assert_eq!((login_command("codex"), login_command("claude")), (Some("codex login"), Some("claude auth login")));
        assert_eq!(login_command("hermes"), Some("hermes model"));
        assert!(login_command("custom-1").is_none());
    }

    #[test]
    fn what_the_guide_leaves_for_later_is_in_the_settings() {
        for (id, _) in LATER {
            assert!(crate::settings_meta::SETTINGS.iter().any(|m| m.id == id), "{id} is not a setting");
        }
    }
}
