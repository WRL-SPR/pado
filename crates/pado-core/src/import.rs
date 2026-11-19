//! Settings from the editors on this computer, for the first-run guide: VS Code and the editors
//! built on it keep `User/settings.json` under `%APPDATA%` in one layout. Extensions are not
//! brought over; Pado has its features built in. Other editors are found and named, not read.
use serde::Serialize;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

/// VS Code and the editors built on it: id, name, and the folder under `%APPDATA%`.
pub const FAMILY: [(&str, &str, &str); 9] = [
    ("vscode", "VS Code", "Code"),
    ("insiders", "VS Code Insiders", "Code - Insiders"),
    ("cursor", "Cursor", "Cursor"),
    ("windsurf", "Windsurf", "Windsurf"),
    ("antigravity", "Antigravity", "Antigravity"),
    ("kiro", "Kiro", "Kiro"),
    ("trae", "Trae", "Trae"),
    ("vscodium", "VSCodium", "VSCodium"),
    ("positron", "Positron", "Positron"),
];

/// Editors whose settings are in another format: found, not read.
pub const OTHERS: [(&str, &str, &str); 2] = [("jetbrains", "JetBrains IDE", "JetBrains"), ("zed", "Zed", "Zed")];

/// The editor settings the native editor reads, and so the only ones taken.
pub const EDITOR_KEYS: [&str; 5] = ["editor.fontSize", "editor.lineHeight", "editor.tabSize", "editor.insertSpaces", "editor.lineNumbers"];

/// An editor found on this computer.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Source {
    pub id: &'static str,
    pub label: &'static str,
    /// What its settings file holds; empty when it has none or it could not be read.
    pub settings: Map<String, Value>,
    pub keybindings: bool,
    /// Found, but its settings are in a format Pado does not read.
    pub unsupported: bool,
}

/// Where the editors keep their settings: `%APPDATA%`.
pub fn app_data() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from).filter(|p| p.is_dir())
}

/// A settings file, which allows comments and trailing commas.
pub fn parse_jsonc(text: &str) -> Result<Value, String> {
    let chars: Vec<char> = text.trim_start_matches('\u{feff}').chars().collect();
    let mut out = String::with_capacity(chars.len());
    let (mut i, mut in_string) = (0, false);
    while i < chars.len() {
        let c = chars[i];
        if in_string {
            out.push(c);
            if c == '\\' {
                if let Some(&next) = chars.get(i + 1) {
                    out.push(next);
                    i += 1;
                }
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
            out.push(c);
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                i += 1;
            }
            i += 2;
            continue;
        } else if c == ',' {
            // A comma with only blanks and comments before the close is left out.
            let mut j = i + 1;
            loop {
                match chars.get(j) {
                    Some(c) if c.is_whitespace() => j += 1,
                    Some('/') if chars.get(j + 1) == Some(&'/') => {
                        while j < chars.len() && chars[j] != '\n' {
                            j += 1;
                        }
                    }
                    Some('/') if chars.get(j + 1) == Some(&'*') => {
                        j += 2;
                        while j < chars.len() && !(chars[j] == '*' && chars.get(j + 1) == Some(&'/')) {
                            j += 1;
                        }
                        j += 2;
                    }
                    _ => break,
                }
            }
            if !matches!(chars.get(j), Some('}' | ']')) {
                out.push(c);
            }
        } else {
            out.push(c);
        }
        i += 1;
    }
    serde_json::from_str(&out).map_err(|e| e.to_string())
}

/// Settings that would not work here: the other editor's themes (Pado may not have them), its
/// window and update behaviour, telemetry, its own AI features, and Pado's own keys.
pub fn skipped(key: &str) -> bool {
    const THEMES: [&str; 4] = ["workbench.colorTheme", "workbench.iconTheme", "workbench.productIconTheme", "workbench.preferredDarkColorTheme"];
    const PREFIXES: [&str; 11] = ["window.", "update.", "telemetry.", "cursor.", "windsurf.", "codeium.", "kiro.", "trae.", "antigravity.", "github.copilot", "pado."];
    THEMES.contains(&key) || (key.starts_with("workbench.preferred") && key.ends_with("ColorTheme")) || PREFIXES.iter().any(|p| key.starts_with(p))
}

/// What of `settings` the native editor takes: its editor keys, with values of the right kind.
pub fn editor_settings(settings: &Map<String, Value>) -> Map<String, Value> {
    settings
        .iter()
        .filter(|(key, _)| !skipped(key) && EDITOR_KEYS.contains(&key.as_str()))
        .filter(|(key, value)| match key.as_str() {
            "editor.insertSpaces" => value.is_boolean(),
            "editor.lineNumbers" => value.is_boolean() || value.is_string(),
            _ => value.is_number(),
        })
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// The editors under `app_data`: the VS Code family with a settings or keybindings file, then
/// the others whose folder is there.
pub fn find(app_data: &Path) -> Vec<Source> {
    let mut found = vec![];
    for (id, label, dir) in FAMILY {
        let user = app_data.join(dir).join("User");
        let text = std::fs::read_to_string(user.join("settings.json")).ok();
        let keybindings = user.join("keybindings.json").is_file();
        if text.is_none() && !keybindings {
            continue;
        }
        let settings = text.and_then(|t| parse_jsonc(&t).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default();
        found.push(Source { id, label, settings, keybindings, unsupported: false });
    }
    for (id, label, dir) in OTHERS {
        if app_data.join(dir).is_dir() {
            found.push(Source { id, label, settings: Map::new(), keybindings: false, unsupported: true });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn settings_files_may_have_comments_and_trailing_commas() {
        let text = "\u{feff}{\n  // the size\n  \"editor.fontSize\": 15, /* block */\n  \"a\": \"http://x//y, }\",\n  \"b\": [1, 2,],\n  \"c\": {\"d\": \"\\\"/*\",},\n}\n";
        assert_eq!(parse_jsonc(text).unwrap(), json!({"editor.fontSize": 15, "a": "http://x//y, }", "b": [1, 2], "c": {"d": "\"/*"}}));
        assert!(parse_jsonc("{\"a\": }").is_err());
    }

    #[test]
    fn only_the_editor_keys_of_the_right_kind_are_taken() {
        let settings = json!({
            "editor.fontSize": 16, "editor.tabSize": 2, "editor.insertSpaces": false, "editor.lineNumbers": "off", "editor.lineHeight": "big",
            "workbench.colorTheme": "Dark+", "window.zoomLevel": 1, "telemetry.telemetryLevel": "off", "cursor.cpp.enabled": true, "github.copilot.enable": {}, "pado.setup.done": true, "files.autoSave": "afterDelay",
        });
        let taken = editor_settings(settings.as_object().unwrap());
        assert_eq!(Value::Object(taken), json!({"editor.fontSize": 16, "editor.tabSize": 2, "editor.insertSpaces": false, "editor.lineNumbers": "off"}));
        for key in ["workbench.colorTheme", "workbench.preferredLightColorTheme", "window.zoomLevel", "update.mode", "telemetry.x", "windsurf.x", "github.copilot.enable", "pado.ui.language"] {
            assert!(skipped(key), "{key}");
        }
        assert!(!skipped("editor.fontSize") && !skipped("workbench.startupEditor"));
    }

    #[test]
    fn editors_are_found_in_a_fake_app_data_folder() {
        let dir = std::env::temp_dir().join(format!("pado-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let code = dir.join("Code").join("User");
        std::fs::create_dir_all(&code).unwrap();
        std::fs::write(code.join("settings.json"), "{\n // mine\n \"editor.fontSize\": 17,\n \"editor.tabSize\": 2,\n}").unwrap();
        let cursor = dir.join("Cursor").join("User");
        std::fs::create_dir_all(&cursor).unwrap();
        std::fs::write(cursor.join("keybindings.json"), "[]").unwrap();
        std::fs::create_dir_all(dir.join("Windsurf").join("User")).unwrap();
        std::fs::create_dir_all(dir.join("Zed")).unwrap();
        let found = find(&dir);
        assert_eq!(found.iter().map(|s| s.id).collect::<Vec<_>>(), ["vscode", "cursor", "zed"]);
        assert_eq!(Value::Object(editor_settings(&found[0].settings)), json!({"editor.fontSize": 17, "editor.tabSize": 2}));
        assert!(found[1].settings.is_empty() && found[1].keybindings && !found[1].unsupported);
        assert!(found[2].unsupported);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
