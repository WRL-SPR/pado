//! The look at what a turn changed, for the page: which of the changed files deserve a second
//! look (a secret written into code, tests switched off, new packages, CI and settings). The
//! rules are pado-board's (`check::risk_signals`), shared with the native app and the work board.
use pado_board::check::{risk_signals, Changed};
use pado_board::scoring::Level;
use serde::{Deserialize, Serialize};

/// How many files of a turn are looked at, and how much of each.
const MAX_FILES: usize = 500;
const MAX_CHARS: usize = 400_000;

#[derive(Deserialize)]
pub struct FileIn {
    path: String,
    /// None: the file is new.
    before: Option<String>,
    /// None: the file was deleted.
    after: Option<String>,
}

#[derive(Serialize)]
pub struct FindingOut {
    level: &'static str,
    rule: String,
    text: String,
}

#[tauri::command]
pub fn turn_risk_signals(files: Vec<FileIn>) -> Vec<FindingOut> {
    let cut = |text: Option<String>| text.map(|t| if t.len() > MAX_CHARS { t.chars().take(MAX_CHARS).collect() } else { t });
    let files: Vec<Changed> = files.into_iter().take(MAX_FILES).map(|f| Changed { path: f.path, before: cut(f.before), after: cut(f.after) }).collect();
    risk_signals(&files)
        .into_iter()
        .map(|f| FindingOut { level: match f.level { Level::Danger => "danger", Level::Warn => "warn", Level::Info => "info", Level::Ok => "ok" }, rule: f.rule, text: f.text })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_gets_the_shared_findings() {
        let files: Vec<FileIn> = serde_json::from_str(r#"[
            {"path": "src/a.ts", "before": "const a = 1;\n", "after": "const a = 1;\nconst key = \"AKIAABCDEFGHIJKLMNOP\";\n"},
            {"path": "src/a.test.ts", "before": "it('x', () => {});\n", "after": null},
            {"path": ".env.local", "before": null, "after": "A=1\n"}
        ]"#).unwrap();
        let found = serde_json::to_value(turn_risk_signals(files)).unwrap();
        let rules: Vec<(&str, &str)> = found.as_array().unwrap().iter().map(|f| (f["level"].as_str().unwrap(), f["rule"].as_str().unwrap())).collect();
        assert_eq!(rules, [("danger", "secret"), ("warn", "test-removed"), ("warn", "env-file")]);
        assert!(found[0]["text"].as_str().unwrap().contains("a.ts:2"));
        assert!(turn_risk_signals(vec![]).is_empty());
    }
}
