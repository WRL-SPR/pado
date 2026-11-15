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
        .map(|f| FindingOut { level: level(f.level), rule: f.rule, text: f.text })
        .collect()
}

/// What a reviewer's answer says, as findings (pado-board's `review_findings`): `[필수]` must be
/// seen, `[권장]` is a warning, `[참고]` a note; an answer with none of these found nothing.
#[tauri::command]
pub fn review_findings(reviewer: String, answer: String) -> Result<Vec<FindingOut>, String> {
    if !["claude", "codex"].contains(&reviewer.as_str()) {
        return Err("검토자는 claude나 codex예요".into());
    }
    Ok(pado_board::check::review_findings(&reviewer, &answer).into_iter().map(|f| FindingOut { level: level(f.level), rule: f.rule, text: f.text }).collect())
}

fn level(level: Level) -> &'static str {
    match level {
        Level::Danger => "danger",
        Level::Warn => "warn",
        Level::Info => "info",
        Level::Ok => "ok",
    }
}

/// The most a diff made for the page holds; past it the remaining files are named as left out.
const MAX_DIFF: usize = 200_000;

/// The files' changes as one diff a person or a reviewer can read (pado-board's `diff_text`: the
/// changed blocks with a few lines around them). `bare` leaves out the two lines naming the
/// file, for one file shown under its own heading; nothing changed is then an empty text.
#[tauri::command]
pub fn diff_text(files: Vec<FileIn>, bare: Option<bool>) -> String {
    let cut = |text: Option<String>| text.map(|t| if t.len() > MAX_CHARS { t.chars().take(MAX_CHARS).collect() } else { t });
    let files: Vec<Changed> = files.into_iter().take(MAX_FILES).map(|f| Changed { path: f.path, before: cut(f.before), after: cut(f.after) }).collect();
    let text = pado_board::check::diff_text(&files, MAX_DIFF);
    match bare.unwrap_or(false) {
        true => text.lines().filter(|l| !l.starts_with("--- ") && !l.starts_with("+++ ")).collect::<Vec<_>>().join("\n"),
        false => text,
    }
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

        // A reviewer's answer, read by the shared rule.
        let said = serde_json::to_value(review_findings("codex".into(), "- [필수] a.ts:2 키가 들어갔어요\n잡담\n[참고] 이름".into()).unwrap()).unwrap();
        assert_eq!((said[0]["level"].as_str(), said[0]["rule"].as_str(), said[1]["level"].as_str(), said.as_array().map(Vec::len)), (Some("danger"), Some("review-codex"), Some("info"), Some(2)));
        assert_eq!(serde_json::to_value(review_findings("claude".into(), "좋아요".into()).unwrap()).unwrap()[0]["level"], "ok");
        assert!(review_findings("other".into(), String::new()).is_err());

        // A diff for the page: with the file named, or bare for one file under its own heading.
        let one = |before: &str, after: &str| vec![FileIn { path: "SKILL.md".into(), before: Some(before.into()), after: Some(after.into()) }];
        let full = diff_text(one("a\nb\nc\n", "a\nB\nc\n"), None);
        assert!(full.starts_with("--- a/SKILL.md\n+++ b/SKILL.md\n@@") && full.contains("-b\n+B\n"));
        let bare = diff_text(one("a\nb\nc\n", "a\nB\nc\n"), Some(true));
        assert!(bare.starts_with("@@") && bare.contains("-b\n+B"));
        assert_eq!(diff_text(one("same\n", "same\n"), Some(true)), "");
    }
}
