//! Every setting the settings view shows, in one list, so the search box can find any of them:
//! by its words in either language, its `settings.json` key, or a few other names people use.
use std::{collections::HashMap, sync::OnceLock};

/// The settings' seven parts, in the order the side list shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    General,
    Editor,
    Ai,
    Workspace,
    Verify,
    Terminal,
    Storage,
}

impl Category {
    pub const ALL: [Category; 7] = [Self::General, Self::Editor, Self::Ai, Self::Workspace, Self::Verify, Self::Terminal, Self::Storage];
    /// Where it is in the side list; the settings view keeps this number.
    pub fn index(self) -> u8 {
        self as u8
    }
    pub fn label_key(self) -> &'static str {
        match self {
            Self::General => "settings.nav.general.tab",
            Self::Editor => "settings.nav.editor.tab",
            Self::Ai => "settings.nav.ai.tab",
            Self::Workspace => "settings.nav.workspace.tab",
            Self::Verify => "settings.nav.verify.tab",
            Self::Terminal => "settings.nav.terminal.tab",
            Self::Storage => "settings.nav.storage.tab",
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            Self::General => "settings",
            Self::Editor => "pado-mode-code",
            Self::Ai => "sparkles",
            Self::Workspace => "bot",
            Self::Verify => "pado-tasks",
            Self::Terminal => "terminal",
            Self::Storage => "box",
        }
    }
}

/// One setting: where it is, the key it is kept under (empty for one kept elsewhere, such as a
/// folder's test command), its words, and other names for it.
#[derive(Debug)]
pub struct SettingMeta {
    pub id: &'static str,
    pub category: Category,
    pub json_key: &'static str,
    pub label_key: &'static str,
    pub desc_key: &'static str,
    pub aliases: &'static [&'static str],
}

const fn meta(id: &'static str, category: Category, json_key: &'static str, label_key: &'static str, desc_key: &'static str, aliases: &'static [&'static str]) -> SettingMeta {
    SettingMeta { id, category, json_key, label_key, desc_key, aliases }
}

use Category::*;
pub static SETTINGS: &[SettingMeta] = &[
    meta("language", General, "pado.ui.language", "settings.look.language.label", "settings.look.language.desc", &["language", "locale", "english", "korean", "\u{c5b8}\u{c5b4}", "\u{d55c}\u{ad6d}\u{c5b4}", "\u{c601}\u{c5b4}"]),
    meta("theme", General, "workbench.colorTheme", "settings.look.theme.label", "settings.look.theme.desc", &["theme", "color", "dark", "light", "ink", "paper", "system", "pado.theme.followSystem", "\u{d14c}\u{b9c8}", "\u{c0c9}"]),
    meta("notify_task_done", General, "pado.notifications.taskDone", "settings.notify.task_done.label", "settings.notify.task_done.desc", &["notification", "badge", "\u{c54c}\u{b9bc}", "\u{bc30}\u{c9c0}"]),
    meta("notify_gate", General, "pado.notifications.gateAsk", "settings.notify.gate.label", "settings.notify.gate.desc", &["notification", "badge", "gate", "\u{c54c}\u{b9bc}", "\u{bc30}\u{c9c0}"]),
    meta("notify_workers", General, "pado.notifications.backgroundWorkers", "settings.notify.workers.label", "settings.notify.workers.desc", &["notification", "worker", "background", "\u{c54c}\u{b9bc}", "\u{c6cc}\u{CEE4}"]),
    meta("offline", General, "pado.network.offline", "settings.net.offline.label", "settings.net.offline.desc", &["offline", "air gap", "network", "internet", "proxy", "\u{C624}\u{D504}\u{B77C}\u{C778}", "\u{B9DD}\u{BD84}\u{B9AC}", "\u{B124}\u{D2B8}\u{C6CC}\u{D06C}", "\u{C778}\u{D130}\u{B137}"]),
    meta("network_allow", General, "pado.network.allow", "settings.net.allow.label", "settings.net.allow.desc", &["allow", "allowlist", "intranet", "private", "network", "\u{D5C8}\u{C6A9}", "\u{C0AC}\u{B0B4}\u{B9DD}", "\u{C0AC}\u{C124}"]),
    meta("update_check", General, "pado.update.check", "settings.update.check.label", "settings.update.check.desc", &["update", "upgrade", "version", "release", "msi", "\u{C5C5}\u{B370}\u{C774}\u{D2B8}", "\u{BC84}\u{C804}"]),
    meta("update_channel", General, "pado.update.channel", "settings.update.prerelease.label", "settings.update.prerelease.desc", &["update", "prerelease", "rc", "beta", "channel", "\u{C5C5}\u{B370}\u{C774}\u{D2B8}", "\u{D6C4}\u{BCF4}"]),
    meta("imports", General, "", "settings.themes.label", "settings.themes.desc", &["vscode", "vsix", "open vsx", "extension", "snippet", "import", "cursor", "\u{D655}\u{C7A5}", "\u{C2A4}\u{B2C8}\u{D3AB}", "\u{AC00}\u{C838}\u{C624}\u{AE30}"]),
    meta("sample", General, "", "settings.sample.label", "settings.sample.desc", &["sample", "tutorial", "tour", "try", "\u{C608}\u{C81C}", "\u{CCB4}\u{D5D8}", "\u{D29C}\u{D1A0}\u{B9AC}\u{C5BC}"]),
    meta("onboarding", General, "pado.setup.done", "settings.onboarding.label", "settings.onboarding.desc", &["onboarding", "welcome", "first run", "setup", "\u{CC98}\u{C74C}", "\u{C548}\u{B0B4}", "\u{D658}\u{C601}"]),
    meta("font_size", Editor, "editor.fontSize", "settings.editor.font_size.label", "settings.editor.font_size.desc", &["font", "size", "\u{D3F0}\u{D2B8}", "\u{AE00}\u{AF34}"]),
    meta("line_height", Editor, "editor.lineHeight", "settings.editor.line_height.label", "settings.editor.line_height.desc", &["line height", "spacing", "\u{C904} \u{AC04}\u{ACA9}"]),
    meta("tab_size", Editor, "editor.tabSize", "settings.editor.tab_size.label", "settings.editor.tab_size.desc", &["tab", "indent", "\u{D0ED}", "\u{B4E4}\u{C5EC}\u{C4F0}\u{AE30}"]),
    meta("insert_spaces", Editor, "editor.insertSpaces", "settings.editor.spaces.label", "settings.editor.spaces.desc", &["spaces", "indent", "\u{C2A4}\u{D398}\u{C774}\u{C2A4}", "\u{B4E4}\u{C5EC}\u{C4F0}\u{AE30}"]),
    meta("line_numbers", Editor, "editor.lineNumbers", "settings.editor.line_numbers.label", "settings.editor.line_numbers.desc", &["line numbers", "gutter", "\u{C904} \u{BC88}\u{D638}"]),
    meta("line_blame", Editor, "pado.editor.lineBlame", "settings.editor.blame.label", "settings.editor.blame.desc", &["blame", "git", "author", "\u{C791}\u{C131}\u{C790}"]),
    meta("snippets", Editor, "", "settings.themes.snippets.label", "settings.themes.snippets.desc", &["snippet", "snippets", "vscode", "\u{C2A4}\u{B2C8}\u{D3AB}"]),
    meta("snippets_enabled", Editor, "pado.editor.snippets", "settings.snippets.enabled.label", "settings.snippets.enabled.desc", &["snippet", "tab", "prefix", "expand", "\u{C2A4}\u{B2C8}\u{D3AB}", "\u{D3BC}\u{CE58}\u{AE30}"]),
    meta("completion_auto", Editor, "pado.editor.completion.auto", "settings.completion.auto.label", "settings.completion.auto.desc", &["completion", "autocomplete", "intellisense", "suggest", "ctrl+space", "\u{C790}\u{B3D9}\u{C644}\u{C131}", "\u{D6C4}\u{BCF4}"]),
    meta("completion_delay", Editor, "pado.editor.completion.delayMs", "settings.completion.delay.label", "settings.completion.delay.desc", &["completion", "delay", "debounce", "\u{C790}\u{B3D9}\u{C644}\u{C131}", "\u{C9C0}\u{C5F0}"]),
    meta("keymap", Editor, "pado.editor.keymap", "settings.editor.keymap.label", "settings.editor.keymap.desc", &["keymap", "keybindings", "shortcut", "vscode", "jetbrains", "vim", "\u{B2E8}\u{CD95}\u{D0A4}", "\u{D0A4}\u{B9F5}"]),
    meta("editor_import", Editor, "", "settings.editor.import.label", "settings.editor.import.desc", &["import", "vscode", "cursor", "font", "tab size", "\u{AC00}\u{C838}\u{C624}\u{AE30}", "\u{AE00}\u{AF34}"]),
    meta("lsp_servers", Editor, "", "settings.lsp.section", "settings.lsp.desc", &["language server", "lsp", "basedpyright", "rust-analyzer", "clangd", "gopls", "typescript", "\u{C5B8}\u{C5B4} \u{C11C}\u{BC84}", "\u{C124}\u{CE58}"]),
    meta("completion_chain", Ai, "pado.ai.chain", "settings.ai.chain.label", "settings.ai.chain.desc", &["tab", "completion", "autocomplete", "copilot", "ollama", "llama", "lm studio", "zeta", "sweep", "provider", "local server", "\u{C790}\u{B3D9}\u{C644}\u{C131}", "\u{CF54}\u{D30C}\u{C77C}\u{B7FF}", "\u{C81C}\u{ACF5}\u{C790}", "\u{B85C}\u{CEEC}"]),
    meta("completion_exclude", Ai, "pado.ai.tab.excludeGlobs", "settings.ai.exclude.label", "settings.ai.exclude.tip", &["exclude", "ignore", "glob", ".env", "\u{C81C}\u{C678}"]),
    meta("completion_stats", Ai, "pado.ai.stats", "settings.ai.stats.label", "settings.ai.stats.desc", &["stats", "acceptance", "accept rate", "\u{C218}\u{B77D}\u{B960}", "\u{D1B5}\u{ACC4}"]),
    meta("longer", Ai, "", "settings.ai.longer.label", "settings.ai.longer.search_desc", &["longer", "alt+\\", "acp", "\u{B354} \u{AE38}\u{AC8C}"]),
    meta("edit_url", Ai, "pado.ai.edit.url", "settings.ai.edit_url.label", "settings.ai.edit_url.tip", &["inline edit", "instruction", "ctrl+k", "\u{C9C0}\u{C2DC} \u{D3B8}\u{C9D1}"]),
    meta("edit_model", Ai, "pado.ai.edit.model", "settings.ai.edit_model.label", "settings.ai.edit_model.tip", &["model", "inline edit", "\u{BAA8}\u{B378}"]),
    meta("default_agent", Workspace, "pado.agents.default", "settings.agents.default.label", "settings.agents.default.desc", &["agent", "claude", "codex", "\u{C5D0}\u{C774}\u{C804}\u{D2B8}"]),
    meta("default_model", Workspace, "pado.agents.defaults", "settings.agents.model.label", "settings.agents.model.desc", &["model", "opus", "sonnet", "haiku", "\u{BAA8}\u{B378}"]),
    meta("default_effort", Workspace, "pado.agents.defaults", "settings.agents.effort.label", "settings.agents.effort.desc", &["effort", "reasoning", "thinking", "\u{C0DD}\u{AC01} \u{AE4A}\u{C774}"]),
    meta("recent_context", Workspace, "pado.agent.recentContext", "settings.agents.recent.label", "settings.agents.recent.desc", &["context", "recent", "activity", "\u{BB38}\u{B9E5}", "\u{CD5C}\u{ADFC}"]),
    meta("test_command", Verify, "", "settings.test.label", "settings.test.write.tip", &["test", "command", "\u{D14C}\u{C2A4}\u{D2B8}", "\u{BA85}\u{B839}"]),
    meta("auto_commit", Verify, "", "settings.done.commit.label", "settings.done.commit.desc", &["commit", "git", "\u{CEE4}\u{BC0B}"]),
    meta("auto_next", Verify, "", "settings.done.next.label", "settings.done.next.desc", &["next", "auto", "\u{B2E4}\u{C74C}"]),
    meta("compare_auto_check", Verify, "pado.compare.autoCheck", "compare.auto.setting.label", "compare.auto.setting.desc", &["compare", "candidate", "scorecard", "auto check", "\u{BE44}\u{AD50}", "\u{D6C4}\u{BCF4}", "\u{C810}\u{C218}\u{D45C}"]),
    meta("cross_review", Verify, "", "settings.done.review.label", "settings.done.review.desc", &["review", "reviewer", "cross", "\u{AD50}\u{CC28} \u{AC80}\u{D1A0}"]),
    meta("supervisor_auto_start", Verify, "", "settings.supervisor.auto_start.label", "settings.supervisor.auto_start.desc", &["supervisor", "auto start", "approve", "\u{AC10}\u{B3C5}\u{C790}", "\u{C790}\u{B3D9} \u{C2DC}\u{C791}"]),
    meta("supervisor_turn_limit", Verify, "", "settings.supervisor.turn.label", "settings.supervisor.turn.desc", &["supervisor", "timeout", "time limit", "\u{AC10}\u{B3C5}\u{C790}", "\u{C2DC}\u{AC04} \u{C81C}\u{D55C}"]),
    meta("supervisor_tries", Verify, "", "settings.supervisor.tries.label", "settings.supervisor.tries.desc", &["supervisor", "retry", "retries", "\u{AC10}\u{B3C5}\u{C790}", "\u{C7AC}\u{C2DC}\u{B3C4}"]),
    meta("gate_ask", Verify, "", "settings.gate.label", "settings.gate.desc", &["gate", "ask", "approval", "\u{AD00}\u{BB38}", "\u{C2B9}\u{C778}"]),
    meta("gate_block", Verify, "", "settings.gate.block.label", "settings.gate.block.desc", &["gate", "block", "danger", "\u{C704}\u{D5D8}", "\u{B9C9}\u{AE30}"]),
    meta("shell", Terminal, "pado.terminal.shell", "settings.terminal.shell.label", "settings.terminal.shell.desc", &["shell", "powershell", "pwsh", "cmd", "bash", "\u{C178}"]),
    meta("keep_alive", Terminal, "pado.terminal.keepAlive", "settings.terminal.keep.label", "settings.terminal.keep.desc", &["keep alive", "daemon", "pty", "background", "persist", "\u{B370}\u{BAAC}", "\u{C720}\u{C9C0}"]),
    meta("end_terminals", Terminal, "", "settings.terminal.end_all.label", "settings.terminal.end_all.desc", &["kill", "end", "stop", "\u{C885}\u{B8CC}"]),
    meta("storage", Storage, "", "settings.storage.label", "settings.storage.intro", &["disk", "storage", "clean", "space", "\u{B514}\u{C2A4}\u{D06C}", "\u{C6A9}\u{B7C9}", "\u{C815}\u{B9AC}"]),
    meta("copies", Storage, "", "settings.copies.label", "settings.copies.intro", &["worktree", "copy", "copies", "\u{BCF5}\u{C0AC}\u{BCF8}"]),
    meta("privacy", Storage, "", "settings.privacy.label", "settings.privacy.desc", &["privacy", "telemetry", "local", "\u{AC1C}\u{C778}\u{C815}\u{BCF4}", "\u{D154}\u{B808}\u{BA54}\u{D2B8}\u{B9AC}"]),
    meta("settings_json", Storage, "settings.json", "settings.open_json", "settings.json.desc", &["json", "file", "settings.json", "\u{D30C}\u{C77C}"]),
];

/// Every setting's searchable words, both languages, lower case; built at the first search.
fn haystacks() -> &'static Vec<String> {
    static HAY: OnceLock<Vec<String>> = OnceLock::new();
    HAY.get_or_init(|| {
        let ko: HashMap<String, String> = serde_json::from_str(include_str!("../assets/i18n/ko.json")).unwrap_or_default();
        let en: HashMap<String, String> = serde_json::from_str(include_str!("../assets/i18n/en.json")).unwrap_or_default();
        SETTINGS
            .iter()
            .map(|m| {
                let mut words = vec![m.id.to_string(), m.json_key.to_string()];
                for key in [m.label_key, m.desc_key, m.category.label_key()] {
                    words.extend([ko.get(key), en.get(key)].into_iter().flatten().cloned());
                }
                words.extend(m.aliases.iter().map(|a| a.to_string()));
                words.join("\n").to_lowercase()
            })
            .collect()
    })
}

/// The settings that have every word of `query` somewhere in their words, in list order; all of
/// them for an empty query.
pub fn search(query: &str) -> Vec<&'static SettingMeta> {
    let query = query.trim().to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    SETTINGS.iter().zip(haystacks()).filter(|(_, hay)| words.iter().all(|w| hay.contains(w))).map(|(m, _)| m).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn catalogue(lang: &str) -> HashMap<String, String> {
        let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("assets/i18n/{lang}.json"))).unwrap();
        serde_json::from_str(&text).unwrap()
    }

    #[test]
    fn every_setting_is_found_by_its_words_its_key_and_its_other_names() {
        let (ko, en) = (catalogue("ko"), catalogue("en"));
        let mut ids: Vec<&str> = SETTINGS.iter().map(|m| m.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), SETTINGS.len(), "two settings share an id");
        for m in SETTINGS {
            let found = |q: &str| search(q).iter().any(|hit| hit.id == m.id);
            for key in [m.label_key, m.desc_key] {
                assert!(ko.contains_key(key) && en.contains_key(key), "{}: {key} is not in both catalogues", m.id);
            }
            for q in [ko[m.label_key].as_str(), en[m.label_key].as_str(), &en[m.label_key].to_uppercase(), m.id] {
                assert!(found(q), "{} is not found by {q:?}", m.id);
            }
            if !m.json_key.is_empty() {
                assert!(found(m.json_key), "{} is not found by its key", m.id);
            }
            for alias in m.aliases {
                assert!(found(alias), "{} is not found by {alias:?}", m.id);
            }
        }
        assert_eq!(search("").len(), SETTINGS.len());
        assert!(search("no such setting anywhere").is_empty());
        // Words of a query may come from different places: a key and a category.
        assert!(search("copilot \u{d0ed}").iter().any(|m| m.id == "completion_chain"));
    }

    #[test]
    fn every_category_has_settings_and_every_row_on_screen_is_listed() {
        for category in Category::ALL {
            assert!(SETTINGS.iter().any(|m| m.category == category), "{category:?} is empty");
        }
        // Each row the settings view draws has a label key; each of those is a setting here.
        let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/native_ui/settings.rs")).unwrap();
        let mut from = 0;
        let mut shown = vec![];
        while let Some(at) = src[from..].find("i18n::t(\"settings.").map(|a| a + from) {
            from = at + 9;
            let key = &src[from..from + src[from..].find('"').unwrap()];
            if key.ends_with(".label") {
                shown.push(key.to_string());
            }
        }
        assert!(shown.len() >= 20, "the scan found only {} rows", shown.len());
        let missing: Vec<_> = shown.iter().filter(|key| !SETTINGS.iter().any(|m| m.label_key == key.as_str())).collect();
        assert!(missing.is_empty(), "rows on screen that search can't find: {missing:?}");
    }

    #[test]
    fn every_key_kept_in_settings_json_is_listed() {
        use crate::workspace::settings as s;
        let mut kept: Vec<&str> = crate::theme::FROM_STATE.iter().map(|(_, here)| *here).filter(|k| *k != "pado.ai.tab.url").collect();
        kept.extend([s::EXCLUDE_KEY, s::DEFAULT_AGENT_KEY, s::AGENT_DEFAULTS_KEY, s::KEYMAP_KEY, s::CHAIN_KEY, s::EDIT_URL_KEY, s::EDIT_MODEL_KEY, s::STATS_KEY, "pado.ui.language", "workbench.colorTheme", "pado.setup.done", "pado.editor.lineBlame"]);
        kept.extend(s::NOTIFY_KEYS.iter().map(|(k, _)| *k));
        kept.push(crate::workspace::compare::AUTO_CHECK_KEY);
        kept.extend(pado_core::import::EDITOR_KEYS);
        for key in kept {
            assert!(SETTINGS.iter().any(|m| m.json_key == key), "{key} is kept but not listed");
        }
    }
}
