//! Snippets in the editor (`pado_editor::snippet`): where they come from and what Tab does with
//! them. They are the ones taken from VS Code extensions (`pado_core::vsix`, under `imports/`)
//! and the user's own, `snippets/<language>.json` in Pado's data folder in VS Code's format.
//! Pado brings none of its own.
use crate::ui::{self, c, pal};
use crate::{Editor, i18n, theme};
use gpui::{Context, Div, FontWeight, MouseButton, div, prelude::*, px};
use pado_editor::buffer::Done;
use pado_editor::snippet::{self, Expansion, Layout, Session, Snippet, TabAction, Vars};
use pado_editor::{Sel, cursors};
use ropey::Rope;
use serde_json::Value;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// Whether Tab lays out snippets; on unless set off.
pub const KEY: &str = "pado.editor.snippets";
/// The user's own snippets, one file per language, under Pado's data folder.
pub const DIR: &str = "snippets";

pub fn enabled(data: &Path) -> bool {
    theme::setting(data, KEY).and_then(|v| v.as_bool()).unwrap_or(true)
}

/// VS Code's name for a file's language, which its snippet files are named by.
pub fn language(path: &Path) -> &'static str {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "rs" => "rust",
        "ts" | "mts" | "cts" => "typescript",
        "tsx" => "typescriptreact",
        "js" | "mjs" | "cjs" => "javascript",
        "jsx" => "javascriptreact",
        "py" | "pyi" => "python",
        "go" => "go",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "cs" => "csharp",
        "c" | "h" => "c",
        "cpp" | "cc" | "cxx" | "hpp" | "hh" => "cpp",
        "swift" => "swift",
        "php" => "php",
        "rb" => "ruby",
        "md" | "markdown" => "markdown",
        "html" | "htm" => "html",
        "css" => "css",
        "scss" => "scss",
        "json" => "json",
        "jsonc" => "jsonc",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "sh" | "bash" => "shellscript",
        "ps1" | "psm1" => "powershell",
        "sql" => "sql",
        "lua" => "lua",
        "vue" => "vue",
        "svelte" => "svelte",
        _ => "plaintext",
    }
}

/// The user's snippet file for a language.
pub fn user_file(data: &Path, language: &str) -> PathBuf {
    data.join(DIR).join(format!("{language}.json"))
}

/// A new user snippets file: VS Code's format, with one example left as a comment.
const USER_TEMPLATE: &str = "{\n\t// \"Print to console\": {\n\t// \t\"prefix\": \"log\",\n\t// \t\"body\": [\"console.log('$1');\", \"$0\"],\n\t// \t\"description\": \"Log output to console\"\n\t// }\n}\n";

/// JSON with comments and trailing commas, as VS Code's snippet files may be, made plain JSON.
fn plain_json(text: &str) -> String {
    // Each pass keeps what is in a string as it is.
    let pass = |text: &str, keep: &dyn Fn(&[char], usize) -> usize| -> String {
        let chars: Vec<char> = text.chars().collect();
        let (mut out, mut i, mut string) = (String::with_capacity(text.len()), 0, false);
        while i < chars.len() {
            let c = chars[i];
            if string {
                out.push(c);
                if c == '\\' && i + 1 < chars.len() {
                    out.push(chars[i + 1]);
                    i += 1;
                } else if c == '"' {
                    string = false;
                }
                i += 1;
                continue;
            }
            let skip = keep(&chars, i);
            if skip > 0 {
                i += skip;
                continue;
            }
            string = c == '"';
            out.push(c);
            i += 1;
        }
        out
    };
    // Comments first, then the commas they may have stood behind.
    let comments = |chars: &[char], i: usize| -> usize {
        let rest = &chars[i..];
        match rest {
            ['/', '/', ..] => rest.iter().position(|c| *c == '\n').unwrap_or(rest.len()),
            ['/', '*', ..] => rest[2..].windows(2).position(|w| w == ['*', '/']).map_or(rest.len(), |at| at + 4),
            _ => 0,
        }
    };
    let commas = |chars: &[char], i: usize| -> usize { usize::from(chars[i] == ',' && chars[i + 1..].iter().find(|c| !c.is_whitespace()).is_some_and(|n| matches!(n, '}' | ']'))) };
    pass(&pass(text, &comments), &commas)
}

/// A snippets file's entries as snippets; those scoped to other languages are left out.
fn from_set(set: &serde_json::Map<String, Value>, language: &str) -> Vec<Snippet> {
    let lines = |v: &Value| -> Vec<String> { v.as_array().map(|a| a.iter().filter_map(|l| l.as_str().map(String::from)).collect()).unwrap_or_default() };
    set.iter()
        .filter(|(_, s)| s["scope"].as_str().is_none_or(|scope| scope.split(',').any(|l| l.trim() == language)))
        .map(|(name, s)| Snippet {
            name: name.clone(),
            prefixes: lines(&s["prefix"]),
            body: lines(&s["body"]).join("\n"),
            description: s["description"].as_str().unwrap_or_default().to_string(),
        })
        .collect()
}

/// Every snippet for a language: the imported ones, then the user's (which win a shared name).
pub fn load(data: &Path, language: &str) -> Vec<Snippet> {
    let mut set = pado_core::vsix::snippets(data, language);
    let file = user_file(data, language);
    if let Ok(text) = std::fs::read_to_string(&file) {
        match serde_json::from_str::<Value>(&plain_json(&text)) {
            Ok(value) => set.extend(pado_core::vsix::check_snippets(&value)),
            Err(e) => eprintln!("[pado-native] snippets {}: {e}", file.display()),
        }
    }
    from_set(&set, language)
}

/// What Tab does with snippets on or off: off, a prefix before the cursor is not looked at, and
/// the rest of the order stays.
pub fn tab_choice(suggestion: bool, live: bool, enabled: bool, prefix_before: bool) -> TabAction {
    snippet::tab_action(suggestion, live, enabled && prefix_before)
}

/// What the line the cursor is on says about laying a snippet out there.
pub struct Place<'a> {
    pub text: &'a Rope,
    pub at: usize,
    pub path: Option<&'a Path>,
    pub unit: &'a str,
    pub crlf: bool,
}

/// The snippet whose prefix is before the cursor, laid out for its line: the prefix's range
/// (which the text replaces) and the text with its places.
pub fn prepare(snippets: &[Snippet], place: &Place) -> Option<(Range<usize>, Expansion)> {
    let (found, range) = snippet::find(snippets, place.text, place.at)?;
    let line = place.text.char_to_line(range.start);
    let start = place.text.line_to_char(line);
    let current_line: String = place.text.slice(start..start + cursors::line_len(place.text, line)).to_string();
    let indent: String = current_line.chars().take_while(|c| *c == ' ' || *c == '\t').collect();
    let vars = Vars { path: place.path.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(), selected: String::new(), line, current_line, current_word: String::new() };
    let layout = Layout { indent: &indent, unit: place.unit, eol: if place.crlf { "\r\n" } else { "\n" } };
    Some((range, snippet::expand(&found.body, layout, &vars)))
}

/// A snippet being filled in, and the file it is in.
pub struct Active {
    session: Session,
    path: Option<PathBuf>,
}

impl Editor {
    fn snippet_data(&self) -> Option<PathBuf> {
        self.workspace.as_ref().map(|w| w.host.data.clone()).or_else(crate::cli::data_dir)
    }

    /// The snippet being filled in, if the text is still as it left it.
    fn snippet_live(&mut self) -> bool {
        let live = self.snippet.as_ref().is_some_and(|a| a.path == self.path && a.session.current(self.buffer.text()));
        if !live {
            self.snippet = None;
        }
        live
    }

    fn indent_unit() -> String {
        let prefs = theme::editor_prefs();
        if prefs.insert_spaces { " ".repeat(prefs.tab_size as usize) } else { "\t".to_string() }
    }

    /// The snippet that Tab would lay out here: one bare cursor, snippets on, a prefix before it.
    fn snippet_here(&self) -> Option<(Range<usize>, Expansion)> {
        if !self.more.is_empty() || self.anchor != self.head || self.ai_prompt.is_some() {
            return None;
        }
        let data = self.snippet_data()?;
        let snippets = load(&data, self.path.as_deref().map_or("plaintext", language));
        let unit = Self::indent_unit();
        prepare(&snippets, &Place { text: self.buffer.text(), at: self.head, path: self.path.as_deref(), unit: &unit, crlf: self.crlf })
    }

    /// Tab in the editor, in `snippet::tab_action`'s order.
    pub(crate) fn snippet_tab(&mut self, cx: &mut Context<Self>) {
        let suggestion = self.suggestion.as_ref().is_some_and(|s| self.ai_stamp().as_ref() == Some(&s.stamp));
        let live = self.snippet_live();
        let on = self.snippet_data().is_some_and(|d| enabled(&d));
        let here = if suggestion || live || !on { None } else { self.snippet_here() };
        match tab_choice(suggestion, live, on, here.is_some()) {
            TabAction::Accept => {
                self.accept_suggestion(cx);
            }
            TabAction::NextStop => self.snippet_step(true, cx),
            TabAction::Expand => {
                let Some((range, expansion)) = here else { return };
                self.snippet_lay_out(range, expansion, cx);
            }
            TabAction::Indent => {
                let indent = Self::indent_unit();
                self.insert(&indent, cx);
            }
        }
    }

    /// Puts a laid-out snippet in place of `range` and selects its first place; Tab goes on
    /// from there. A completion that is a snippet comes in this way too.
    pub(crate) fn snippet_lay_out(&mut self, range: Range<usize>, expansion: Expansion, cx: &mut Context<Self>) {
        self.buffer.break_undo_group();
        let done = self.buffer.edit_many(&[(range.clone(), expansion.text.clone())]);
        self.buffer.break_undo_group();
        self.settle(done, 0, cx);
        let session = Session::start(&expansion, range.start, self.buffer.text());
        self.snippet = Some(Active { session, path: self.path.clone() });
        let sels = self.snippet.as_ref().map(|a| a.session.sels()).unwrap_or_default();
        self.snippet_select(sels, cx);
        if self.snippet.as_ref().is_some_and(|a| a.session.done()) {
            self.snippet = None;
        }
    }

    /// Shift+Tab: back to the place before, when a snippet is being filled in.
    pub(crate) fn snippet_back(&mut self, cx: &mut Context<Self>) {
        if self.snippet_live() {
            self.snippet_step(false, cx);
        }
    }

    fn snippet_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(active) = self.snippet.as_mut() else { return };
        let sels = if forward { active.session.next() } else { active.session.prev() };
        if active.session.done() {
            self.snippet = None;
            self.note = i18n::t("editor.snippet.done").into();
        }
        self.snippet_select(sels, cx);
    }

    fn snippet_select(&mut self, sels: Vec<Sel>, cx: &mut Context<Self>) {
        let main = sels.first().map_or(self.head, |s| s.head);
        self.set_sels(sels, main);
        self.goal_col = None;
        self.reveal();
        cx.notify();
    }

    /// The settings' snippet rows, under the imported ones: Tab on or off, and the user's file.
    pub(crate) fn snippet_settings_rows(&self, cx: &mut Context<Self>) -> Div {
        let p = pal();
        let Some(data) = self.snippet_data() else { return div() };
        let on = enabled(&data);
        div().pt(px(8.)).border_t_1().border_color(c(p.line)).flex().items_center().gap(px(12.))
            .child(div().flex_1().min_w(px(0.)).flex().flex_col().gap(px(2.))
                .child(div().font_weight(FontWeight::MEDIUM).child(i18n::t("settings.snippets.enabled.label")))
                .child(div().text_size(px(12.)).text_color(c(p.fg3)).child(i18n::t("settings.snippets.enabled.desc"))))
            .child(ui::secondary("native-snippets-user", i18n::t("settings.snippets.user.btn")).tooltip(ui::tip(i18n::t("settings.snippets.user.tip"))).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                let Some(data) = this.snippet_data() else { return };
                let path = user_file(&data, this.path.as_deref().map_or("plaintext", language));
                if !path.exists() {
                    if let Some(parent) = path.parent() {
                        let _ = std::fs::create_dir_all(parent);
                    }
                    let _ = std::fs::write(&path, USER_TEMPLATE);
                }
                if let Some(w) = this.workspace.as_mut() {
                    w.open = false;
                }
                this.load(path, cx);
                window.focus(&this.focus);
                cx.notify();
            })))
            .child(ui::switch("native-snippets-enabled", on).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                if let Some(w) = this.workspace.as_mut() {
                    w.put_setting(KEY, serde_json::json!(!on));
                }
                this.snippet = None;
                cx.notify();
            })))
    }

    /// Esc: the snippet is left as it is. True when there was one.
    pub(crate) fn snippet_end(&mut self) -> bool {
        self.snippet.take().is_some()
    }

    /// The text changed; the places follow it, or the snippet ends when it was changed elsewhere.
    pub(crate) fn snippet_edited(&mut self, done: &Done) {
        let Some(active) = self.snippet.as_mut() else { return };
        if !active.session.edited(&done.edits, self.buffer.text()) {
            self.snippet = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pado_editor::Buffer;

    fn data() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pado-snippets-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn comments_and_trailing_commas_are_read_past() {
        let text = "{\n  // a note\n  \"log\": { \"prefix\": \"log\", /* inline */ \"body\": [\"console.log('//', $1);\",], },\n}";
        let value: Value = serde_json::from_str(&plain_json(text)).unwrap();
        assert_eq!(value["log"]["body"][0], "console.log('//', $1);");
    }

    #[test]
    fn an_imported_snippet_is_laid_out_where_its_prefix_is_typed() {
        let data = data();
        // As P4's import keeps it: a VS Code extension's Rust snippets under `imports/`.
        let rust = serde_json::json!({
            "Test function": { "prefix": ["tfn", "testfn"], "body": ["#[test]", "fn ${1:name}() {", "\t$0", "}"], "description": "A test" },
            "Only Python": { "prefix": "tfn2", "body": "x", "scope": "python" },
        });
        let taken = pado_core::vsix::Extracted { id: "test.rusty".into(), name: "Rusty".into(), version: "1".into(), themes: vec![], snippets: vec![("rust".into(), Value::Object(pado_core::vsix::check_snippets(&rust)))], skipped: vec![] };
        pado_core::vsix::save(&data, &taken, "vscode", None).unwrap();
        // And one of the user's own, in VS Code's format with a comment.
        std::fs::create_dir_all(data.join(DIR)).unwrap();
        std::fs::write(user_file(&data, "rust"), "{ // mine\n \"Print\": { \"prefix\": \"pr\", \"body\": \"println!(\\\"{}\\\", ${1:x});\" } }").unwrap();

        let snippets = load(&data, "rust");
        let mut names: Vec<&str> = snippets.iter().map(|s| s.name.as_str()).collect();
        names.sort();
        assert_eq!(names, ["Print", "Test function"]);
        assert!(load(&data, "python").is_empty());

        let mut buffer = Buffer::from_text("mod t {\r\n    tfn\r\n}\r\n");
        let at = "mod t {\r\n    tfn".chars().count();
        let path = Path::new("C:/src/lib.rs");
        let (range, expansion) = prepare(&snippets, &Place { text: buffer.text(), at, path: Some(path), unit: "    ", crlf: true }).unwrap();
        let done = buffer.edit_many(&[(range.clone(), expansion.text.clone())]);
        assert_eq!(buffer.text().to_string(), "mod t {\r\n    #[test]\r\n    fn name() {\r\n        \r\n    }\r\n}\r\n");
        let mut session = Session::start(&expansion, range.start, buffer.text());
        let sels = session.sels();
        assert_eq!(buffer.text().slice(sels[0].range()).to_string(), "name");
        // The name typed in, then Tab to the body.
        let done2 = buffer.edit_many(&[(sels[0].range(), "works".into())]);
        assert!(session.edited(&done2.edits, buffer.text()));
        let end = session.next();
        assert!(session.done());
        assert_eq!(end[0].head, "mod t {\r\n    #[test]\r\n    fn works() {\r\n        ".chars().count());
        let _ = (done, std::fs::remove_dir_all(&data));
    }

    #[test]
    fn snippets_off_leave_only_the_prefix_out_of_tab() {
        use TabAction::*;
        // On: the whole order.
        assert_eq!(tab_choice(true, true, true, true), Accept);
        assert_eq!(tab_choice(false, true, true, true), NextStop);
        assert_eq!(tab_choice(false, false, true, true), Expand);
        assert_eq!(tab_choice(false, false, true, false), Indent);
        // Off: a prefix indents; a suggestion and a snippet already being filled in are as before.
        assert_eq!(tab_choice(false, false, false, true), Indent);
        assert_eq!(tab_choice(true, false, false, true), Accept);
        assert_eq!(tab_choice(false, true, false, true), NextStop);
    }

    #[test]
    fn the_user_template_is_an_empty_set() {
        let value: Value = serde_json::from_str(&plain_json(USER_TEMPLATE)).unwrap();
        assert!(value.as_object().unwrap().is_empty());
    }

    #[test]
    fn languages_are_named_as_vs_code_names_them() {
        assert_eq!(language(Path::new("a/b.RS")), "rust");
        assert_eq!(language(Path::new("x.tsx")), "typescriptreact");
        assert_eq!(language(Path::new("Makefile")), "plaintext");
    }
}
