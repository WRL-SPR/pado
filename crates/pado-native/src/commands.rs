//! What the command palette (Ctrl+Shift+P) lists: each command by its name in the window's
//! language and the action it sends, as if its keys had been pressed. The keys shown beside a
//! name are read from the bindings when the box opens, so they can't drift from them.
use crate::i18n;
use gpui::Action;

pub struct Command {
    pub label: fn() -> &'static str,
    pub action: fn() -> Box<dyn Action>,
}

macro_rules! commands {
    ($($key:literal => $action:ident),* $(,)?) => {
        pub const ALL: &[Command] = &[$(Command { label: || i18n::t($key), action: || Box::new(crate::$action) }),*];
    };
}

commands! {
    "palette.quick_open" => QuickOpen,
    "palette.open" => Open,
    "palette.save" => Save,
    "palette.new_file" => NewFile,
    "palette.rename_file" => RenameFile,
    "palette.close_tab" => CloseTab,
    "palette.next_tab" => NextTab,
    "palette.prev_tab" => PrevTab,
    "palette.find" => FindText,
    "palette.replace" => ReplaceText,
    "palette.find_folder" => FindFolder,
    "palette.toggle_comment" => ToggleComment,
    "palette.undo" => Undo,
    "palette.redo" => Redo,
    "palette.select_all" => SelectAll,
    "palette.select_next" => SelectNext,
    "palette.cursor_above" => CursorAbove,
    "palette.cursor_below" => CursorBelow,
    "palette.move_line_up" => MoveLineUp,
    "palette.move_line_down" => MoveLineDown,
    "palette.copy_line_down" => CopyLineDown,
    "palette.delete_line" => DeleteLine,
    "palette.go_to_bracket" => GoToBracket,
    "palette.fold" => Fold,
    "palette.unfold" => Unfold,
    "palette.fold_all" => FoldAll,
    "palette.unfold_all" => UnfoldAll,
    "palette.split" => SplitEditor,
    "palette.focus_left" => FocusLeftPane,
    "palette.focus_right" => FocusRightPane,
    "palette.go_to_definition" => GoToDefinition,
    "palette.find_references" => FindReferences,
    "palette.describe" => Describe,
    "palette.go_back" => GoBack,
    "palette.show_completions" => ShowCompletions,
    "palette.request_completion" => RequestCompletion,
    "palette.inline_edit" => InlineEdit,
    "palette.file_history" => FileHistory,
    "palette.toggle_sidebar" => ToggleSidebar,
    "palette.toggle_terminal" => ToggleTerminal,
    "palette.focus_agent" => FocusAgent,
    "palette.board" => ToggleBoard,
    "palette.review" => ToggleReview,
    "palette.sample" => StartSample,
    "palette.next_change" => NextChange,
    "palette.prev_change" => PrevChange,
    "palette.model_picker" => ToggleModelPicker,
    "palette.settings" => OpenSettings,
    "palette.quit" => Quit,
}

/// The names, in the order listed, for the box to rank.
pub fn labels() -> Vec<String> {
    ALL.iter().map(|c| (c.label)().to_string()).collect()
}

/// Keys as the rest of the window writes them: `Ctrl+Shift+P`, a chord's steps apart.
pub fn shown_keys(keys: &[gpui::KeybindingKeystroke]) -> String {
    keys.iter().map(|k| shown(k.modifiers(), k.key())).collect::<Vec<_>>().join(" ")
}

fn shown(m: &gpui::Modifiers, key: &str) -> String {
    let mut out = String::new();
    for (on, name) in [(m.control, "Ctrl+"), (m.alt, "Alt+"), (m.shift, "Shift+")] {
        if on {
            out.push_str(name);
        }
    }
    let key = match key {
        "left" => "←".to_string(),
        "right" => "→".to_string(),
        "up" => "↑".to_string(),
        "down" => "↓".to_string(),
        "pageup" => "PgUp".to_string(),
        "pagedown" => "PgDn".to_string(),
        "escape" => "Esc".to_string(),
        k if k.len() > 1 && k.starts_with('f') && k[1..].bytes().all(|b| b.is_ascii_digit()) => k.to_uppercase(),
        k => k.chars().next().map(|c| c.to_uppercase().chain(k.chars().skip(1)).collect()).unwrap_or_default(),
    };
    out + &key
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_read_as_the_window_writes_them() {
        let m = |control, alt, shift| gpui::Modifiers { control, alt, shift, ..Default::default() };
        assert_eq!(shown(&m(true, false, true), "p"), "Ctrl+Shift+P");
        assert_eq!(shown(&m(true, true, false), "/"), "Ctrl+Alt+/");
        assert_eq!(shown(&m(false, false, true), "f12"), "Shift+F12");
        assert_eq!(shown(&m(true, false, false), "pagedown"), "Ctrl+PgDn");
        assert_eq!(shown(&m(false, true, false), "up"), "Alt+↑");
        assert_eq!(shown(&m(true, false, false), "backspace"), "Ctrl+Backspace");
    }

    #[test]
    fn every_command_has_its_own_name_and_action() {
        let names = labels();
        // The catalogue's scan doesn't see keys inside the macro, so a missing one is caught here.
        assert!(names.iter().all(|n| !n.starts_with("palette.")), "a command's name is not in the catalogue");
        let unique: std::collections::BTreeSet<_> = names.iter().collect();
        assert_eq!(unique.len(), names.len(), "two commands share a name");
        let actions: std::collections::BTreeSet<_> = ALL.iter().map(|c| (c.action)().name()).collect();
        assert_eq!(actions.len(), ALL.len(), "two commands send the same action");
        // The palette never lists itself.
        assert!(!actions.contains(CommandPalette.name()));
    }

    #[test]
    fn a_few_letters_find_a_command() {
        let names = labels();
        let found = |q: &str| crate::finder::rank(&names, q, 3).into_iter().map(|i| (ALL[i].action)().name()).collect::<Vec<_>>();
        assert_eq!(found(i18n::t("palette.toggle_comment"))[0], ToggleComment.name());
        assert_eq!(found(i18n::t("palette.save"))[0], Save.name());
    }
    use crate::{CommandPalette, Save, ToggleComment};
}
