//! Pado's existing Ink/Paper assets, shared with the legacy UI rather than a new visual language.
use pado_editor::Kind;
use serde_json::Value;
use std::{
    path::Path,
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};
static PAPER: AtomicBool = AtomicBool::new(false);
static INK: OnceLock<Value> = OnceLock::new();
static LIGHT: OnceLock<Value> = OnceLock::new();
fn source(paper: bool) -> &'static Value {
    if paper {
        LIGHT.get_or_init(|| {
            serde_json::from_str(include_str!(
                "../../../src/themes/pado-paper-color-theme.json"
            ))
            .expect("Pado Paper")
        })
    } else {
        INK.get_or_init(|| {
            serde_json::from_str(include_str!(
                "../../../src/themes/pado-ink-color-theme.json"
            ))
            .expect("Pado Ink")
        })
    }
}
fn hex(text: &str) -> Option<u32> {
    let text = text.trim_start_matches('#');
    (text.len() == 6)
        .then(|| u32::from_str_radix(text, 16).ok())
        .flatten()
}
fn color_from(theme: &Value, key: &str, fallback: u32) -> u32 {
    theme["colors"][key]
        .as_str()
        .and_then(hex)
        .unwrap_or(fallback)
}
pub fn load(data: &Path) {
    let paper = std::fs::read_to_string(data.join("settings.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .is_some_and(|v| v["workbench.colorTheme"] == "Pado Paper");
    PAPER.store(paper, Ordering::Relaxed);
}
pub fn name() -> &'static str {
    if PAPER.load(Ordering::Relaxed) {
        "Pado Paper"
    } else {
        "Pado Ink"
    }
}
pub fn toggle(data: &Path) -> Result<(), String> {
    let file = data.join("settings.json");
    let mut settings = match std::fs::read_to_string(&file) {
        Ok(s) => serde_json::from_str::<Value>(&s)
            .map_err(|_| "기존 설정을 읽지 못해 덮어쓰지 않았어요")?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
        Err(e) => return Err(e.to_string()),
    };
    let object = settings
        .as_object_mut()
        .ok_or("설정 형식이 올바르지 않아요")?;
    let paper = !PAPER.load(Ordering::Relaxed);
    object.insert(
        "workbench.colorTheme".into(),
        Value::String(if paper { "Pado Paper" } else { "Pado Ink" }.into()),
    );
    std::fs::create_dir_all(data).map_err(|e| e.to_string())?;
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(&settings).unwrap())
        .map_err(|e| e.to_string())?;
    std::fs::rename(tmp, file).map_err(|e| e.to_string())?;
    PAPER.store(paper, Ordering::Relaxed);
    Ok(())
}
/// A colour of the theme in use by its key, for what no literal in `remap` stands for.
pub fn key(key: &str, fallback: u32) -> u32 {
    color_from(source(PAPER.load(Ordering::Relaxed)), key, fallback)
}
/// Sets the theme by name; the same file the old shell keeps it in.
pub fn set(data: &Path, paper: bool) -> Result<(), String> {
    if PAPER.load(Ordering::Relaxed) == paper { Ok(()) } else { toggle(data) }
}
pub fn remap(value: u32) -> u32 {
    let theme = source(PAPER.load(Ordering::Relaxed));
    let key = match value {
        0x16181d => "editor.background",
        0x191c22 | 0x191e27 => "sideBar.background",
        0x13161b | 0x0c0c0c => "titleBar.activeBackground",
        0x20242c | 0x222730 | 0x252c37 | 0x293647 | 0x354154 => "list.hoverBackground",
        0x243247 | 0x344156 | 0x3b506c => "list.activeSelectionBackground",
        0x292e38 | 0x242933 | 0x303847 | 0x343d4a | 0x394252 => "panel.border",
        0xd7dae0 | 0xc9cdd4 | 0xcbd8ed => "foreground",
        0x8b919c | 0x9aa0aa | 0x9aa6b8 | 0xabb2bf => "descriptionForeground",
        0x61afef | 0xaac8ec => "button.background",
        0x5c6370 => "editorLineNumber.foreground",
        0x3b82f6 => "editor.selectionBackground",
        0x493521 | 0x302a21 => "editorWidget.background",
        0xe6a0a0 => "editorError.foreground",
        _ => return value,
    };
    color_from(theme, key, value)
}
pub fn syntax(kind: Kind) -> u32 {
    let theme = source(PAPER.load(Ordering::Relaxed));
    let scope = match kind {
        Kind::Keyword => "keyword",
        Kind::String => "string",
        Kind::Comment => "comment",
        Kind::Number | Kind::Constant => "constant.numeric",
        Kind::Function => "entity.name.function",
        Kind::Type => "entity.name.type",
        Kind::Property => "variable.other.property",
        Kind::Operator => "keyword.operator",
        Kind::Punctuation => "punctuation",
        Kind::Attribute => "entity.other.attribute-name",
    };
    for rule in theme["tokenColors"].as_array().into_iter().flatten() {
        if rule["scope"]
            .as_array()
            .is_some_and(|s| s.iter().any(|s| s.as_str() == Some(scope)))
        {
            if let Some(color) = rule["settings"]["foreground"].as_str().and_then(hex) {
                return color;
            }
        }
    }
    color_from(theme, "editor.foreground", 0xd4d4d4)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_palettes_are_the_original_theme_assets() {
        assert_eq!(color_from(source(false), "editor.background", 0), 0x161616);
        assert_eq!(color_from(source(true), "editor.background", 0), 0xfbf9f4);
        assert!(source(false)["tokenColors"].as_array().unwrap().len() > 10);
        assert!(hex("#00000000").is_none());
    }
}
