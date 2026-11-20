//! Pado's Ink/Paper themes, and a VS Code extension's theme when the user takes one, as the window's colours.
use crate::i18n;
use pado_editor::Kind;
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::{
        OnceLock, RwLock,
        atomic::{AtomicBool, Ordering},
    },
};
static PAPER: AtomicBool = AtomicBool::new(false);
/// The theme follows Windows's light or dark app mode (`pado.theme.followSystem`).
static SYSTEM: AtomicBool = AtomicBool::new(false);
/// Where following the system is kept.
pub const FOLLOW_SYSTEM_KEY: &str = "pado.theme.followSystem";
static EDITOR_PREFS: RwLock<EditorPrefs> = RwLock::new(EditorPrefs::DEFAULT);
static INK: OnceLock<Value> = OnceLock::new();
static LIGHT: OnceLock<Value> = OnceLock::new();
/// A theme taken from a VS Code extension (`pado_core::vsix`), when one is chosen: its label,
/// the theme and its palette. Each one read is kept for the run, so switching back is free.
static IMPORTED: RwLock<Option<(&'static str, &'static Value, Palette)>> = RwLock::new(None);
static READ: std::sync::Mutex<Vec<(&'static str, &'static Value)>> = std::sync::Mutex::new(Vec::new());

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditorPrefs {
    pub font_size: f32,
    pub line_height: f32,
    pub tab_size: u8,
    pub insert_spaces: bool,
    pub line_numbers: bool,
    pub line_blame: bool,
}

impl EditorPrefs {
    pub const DEFAULT: Self = Self {
        font_size: 14.0,
        line_height: 20.0,
        tab_size: 4,
        insert_spaces: true,
        line_numbers: true,
        line_blame: true,
    };
}

impl Default for EditorPrefs {
    fn default() -> Self {
        Self::DEFAULT
    }
}

pub fn editor_prefs() -> EditorPrefs {
    *EDITOR_PREFS.read().unwrap()
}

pub fn settings_path(data: &Path) -> PathBuf {
    data.join("settings.json")
}
fn source(paper: bool) -> &'static Value {
    if paper {
        LIGHT.get_or_init(|| {
            serde_json::from_str(include_str!(
                "../assets/themes/pado-paper-color-theme.json"
            ))
            .expect("Pado Paper")
        })
    } else {
        INK.get_or_init(|| {
            serde_json::from_str(include_str!(
                "../assets/themes/pado-ink-color-theme.json"
            ))
            .expect("Pado Ink")
        })
    }
}
/// The theme in use: the imported one, or Ink or Paper.
fn current() -> &'static Value {
    match *IMPORTED.read().unwrap() {
        Some((_, theme, _)) => theme,
        None => source(PAPER.load(Ordering::Relaxed)),
    }
}
/// Uses the imported theme `label` from the data folder; false (and Ink or Paper) when it is not
/// there or its file is broken.
fn use_imported(data: &Path, label: &str) -> bool {
    let mut read = READ.lock().unwrap_or_else(|e| e.into_inner());
    let found = match read.iter().find(|(l, _)| *l == label) {
        Some(&(l, theme)) => Some((l, theme)),
        None => pado_core::vsix::theme(data, label).map(|theme| {
            let kept: (&'static str, &'static Value) = (Box::leak(label.to_string().into_boxed_str()), Box::leak(Box::new(theme)));
            read.push(kept);
            kept
        }),
    };
    *IMPORTED.write().unwrap() = found.map(|(l, theme)| (l, theme, build(theme)));
    if let Some((_, theme)) = found {
        PAPER.store(theme["type"] == "light", Ordering::Relaxed);
    }
    found.is_some()
}
fn drop_imported() {
    *IMPORTED.write().unwrap() = None;
}
/// The imported theme's label, when one is in use.
pub fn imported() -> Option<&'static str> {
    IMPORTED.read().unwrap().map(|(label, _, _)| label)
}
/// Chooses a theme taken from a VS Code extension; like choosing Ink or Paper, it stops
/// following the system.
pub fn set_imported(data: &Path, label: &str) -> Result<(), String> {
    if !use_imported(data, label) {
        return Err(i18n::t("settings.themes.missing").to_string());
    }
    SYSTEM.store(false, Ordering::Relaxed);
    put_settings(data, &[("workbench.colorTheme", Value::String(label.into())), (FOLLOW_SYSTEM_KEY, Value::Null)])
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
fn read_settings(file: &Path) -> Result<Value, String> {
    match std::fs::read_to_string(file) {
        Ok(s) => serde_json::from_str::<Value>(&s)
            .map_err(|_| i18n::t("settings.file.unreadable").to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(serde_json::json!({})),
        Err(e) => Err(e.to_string()),
    }
}

fn write_settings(data: &Path, file: &Path, settings: &Value) -> Result<(), String> {
    std::fs::create_dir_all(data).map_err(|e| e.to_string())?;
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(settings).unwrap())
        .map_err(|e| e.to_string())?;
    std::fs::rename(tmp, file).map_err(|e| e.to_string())
}

/// One setting as `settings.json` has it; `None` when it is not set or the file can't be read.
pub fn setting(data: &Path, key: &str) -> Option<Value> {
    read_settings(&settings_path(data)).ok()?.get(key).cloned().filter(|v| !v.is_null())
}

/// Keeps settings in `settings.json`, the one file the settings view and the user both edit; a
/// null value removes the key.
pub fn put_settings(data: &Path, values: &[(&str, Value)]) -> Result<(), String> {
    let file = settings_path(data);
    let mut settings = read_settings(&file)?;
    let object = settings
        .as_object_mut()
        .ok_or_else(|| i18n::t("settings.file.bad_format").to_string())?;
    for (key, value) in values {
        if value.is_null() {
            object.remove(*key);
        } else {
            object.insert(key.to_string(), value.clone());
        }
    }
    write_settings(data, &file, &settings)
}
pub fn put_setting(data: &Path, key: &str, value: Value) -> Result<(), String> {
    put_settings(data, &[(key, value)])
}

/// Whether the first-run guide was gone through or skipped.
pub fn setup_done(data: &Path) -> bool {
    setting(data, "pado.setup.done").and_then(|v| v.as_bool()).unwrap_or(false)
}

/// Settings older versions kept in `state.json` (key there, key here). Copied once; the old keys
/// stay, so an older version still reads them.
pub const FROM_STATE: [(&str, &str); 7] = [
    ("pado.native.shell", "pado.terminal.shell"),
    ("pado.ai.fim_url", "pado.ai.tab.url"),
    ("pado.ai.edit_url", "pado.ai.edit.url"),
    ("pado.ai.edit_model", "pado.ai.edit.model"),
    ("pado.ai.chain", "pado.ai.chain"),
    ("pado.terminal.keepAlive", "pado.terminal.keepAlive"),
    ("pado.agent.recentContext", "pado.agent.recentContext"),
];
/// Set once the copy is made, so a setting the user later removes does not come back.
const COPIED_KEY: &str = "pado.settings.fromState";

/// Copies the settings `state.json` held into `settings.json`, once, where `settings.json` has
/// none of its own. How many were copied.
pub fn migrate(data: &Path) -> Result<usize, String> {
    let file = settings_path(data);
    let settings = read_settings(&file)?;
    if settings.get(COPIED_KEY).is_some() {
        return Ok(0);
    }
    let state: serde_json::Map<String, Value> = std::fs::read_to_string(data.join("state.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let mut values: Vec<(&str, Value)> = FROM_STATE
        .iter()
        .filter(|(_, here)| settings.get(*here).is_none())
        .filter_map(|(there, here)| Some((*here, state.get(*there).filter(|v| !v.is_null())?.clone())))
        .collect();
    let copied = values.len();
    if copied == 0 && state.is_empty() && !file.exists() {
        // Nothing kept anywhere yet: no file is made just to say so.
        return Ok(0);
    }
    values.push((COPIED_KEY, Value::Bool(true)));
    put_settings(data, &values)?;
    Ok(copied)
}

pub fn load(data: &Path) {
    if let Err(e) = migrate(data) {
        eprintln!("[pado-native] settings: {e}");
    }
    let val = std::fs::read_to_string(data.join("settings.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok());
    let paper = val
        .as_ref()
        .is_some_and(|v| v["workbench.colorTheme"] == "Pado Paper");
    PAPER.store(paper, Ordering::Relaxed);
    SYSTEM.store(val.as_ref().is_some_and(|v| v[FOLLOW_SYSTEM_KEY] == true), Ordering::Relaxed);
    // Another name is a theme taken from an extension; gone or broken, it is Ink.
    match val.as_ref().and_then(|v| v["workbench.colorTheme"].as_str()).filter(|n| !matches!(*n, "Pado Ink" | "Pado Paper")) {
        Some(label) if !SYSTEM.load(Ordering::Relaxed) => {
            use_imported(data, label);
        }
        _ => drop_imported(),
    }
    refresh_system();
    crate::i18n::choose(crate::i18n::Choice::parse(
        val.as_ref().and_then(|v| v["pado.ui.language"].as_str()).unwrap_or("auto"),
    ));
    if let Some(v) = val {
        let mut prefs = EditorPrefs::DEFAULT;
        if let Some(n) = v["editor.fontSize"].as_f64() {
            prefs.font_size = (n as f32).clamp(11.0, 24.0);
        }
        if let Some(n) = v["editor.lineHeight"].as_f64() {
            prefs.line_height = (n as f32).clamp(16.0, 36.0);
        }
        if let Some(n) = v["editor.tabSize"].as_u64() {
            if matches!(n, 2 | 4 | 8) {
                prefs.tab_size = n as u8;
            }
        }
        if let Some(b) = v["editor.insertSpaces"].as_bool() {
            prefs.insert_spaces = b;
        }
        if let Some(b) = v["editor.lineNumbers"].as_bool() {
            prefs.line_numbers = b;
        } else if let Some(s) = v["editor.lineNumbers"].as_str() {
            prefs.line_numbers = s != "off";
        }
        if let Some(b) = v["pado.editor.lineBlame"].as_bool() {
            prefs.line_blame = b;
        }
        *EDITOR_PREFS.write().unwrap() = prefs;
    }
}

pub fn set_editor_prefs(data: &Path, mut prefs: EditorPrefs) -> Result<(), String> {
    prefs.font_size = prefs.font_size.clamp(11.0, 24.0);
    prefs.line_height = prefs.line_height.clamp(16.0, 36.0);
    if !matches!(prefs.tab_size, 2 | 4 | 8) {
        prefs.tab_size = 4;
    }
    let file = settings_path(data);
    let mut settings = read_settings(&file)?;
    let object = settings
        .as_object_mut()
        .ok_or(i18n::t("settings.file.bad_format"))?;
    object.insert("editor.fontSize".into(), serde_json::json!(prefs.font_size));
    object.insert("editor.lineHeight".into(), serde_json::json!(prefs.line_height));
    object.insert("editor.tabSize".into(), serde_json::json!(prefs.tab_size));
    object.insert("editor.insertSpaces".into(), serde_json::json!(prefs.insert_spaces));
    object.insert(
        "editor.lineNumbers".into(),
        Value::String(if prefs.line_numbers { "on" } else { "off" }.into()),
    );
    object.insert("pado.editor.lineBlame".into(), serde_json::json!(prefs.line_blame));
    write_settings(data, &file, &settings)?;
    *EDITOR_PREFS.write().unwrap() = prefs;
    Ok(())
}

pub fn is_paper() -> bool {
    PAPER.load(Ordering::Relaxed)
}
pub fn name() -> &'static str {
    if let Some(label) = imported() {
        label
    } else if is_paper() {
        "Pado Paper"
    } else {
        "Pado Ink"
    }
}
pub fn toggle(data: &Path) -> Result<(), String> {
    let file = settings_path(data);
    let mut settings = read_settings(&file)?;
    let object = settings
        .as_object_mut()
        .ok_or(i18n::t("settings.file.bad_format"))?;
    let paper = !PAPER.load(Ordering::Relaxed);
    drop_imported();
    object.insert(
        "workbench.colorTheme".into(),
        Value::String(if paper { "Pado Paper" } else { "Pado Ink" }.into()),
    );
    write_settings(data, &file, &settings)?;
    PAPER.store(paper, Ordering::Relaxed);
    Ok(())
}
/// Keeps the screens' language (`pado.ui.language`) and switches to it; the caller redraws.
pub fn set_language(data: &Path, choice: crate::i18n::Choice) -> Result<(), String> {
    let file = settings_path(data);
    let mut settings = read_settings(&file)?;
    let object = settings
        .as_object_mut()
        .ok_or_else(|| crate::i18n::t("settings.file.bad_format").to_string())?;
    object.insert("pado.ui.language".into(), Value::String(choice.name().into()));
    write_settings(data, &file, &settings)?;
    crate::i18n::choose(choice);
    Ok(())
}
/// Sets the theme by name, in `settings.json`. Choosing one stops following the system.
pub fn set(data: &Path, paper: bool) -> Result<(), String> {
    if SYSTEM.load(Ordering::Relaxed) {
        put_setting(data, FOLLOW_SYSTEM_KEY, Value::Null)?;
        SYSTEM.store(false, Ordering::Relaxed);
    }
    if imported().is_some() {
        // Toggling from the imported theme's own lightness would land on the other one.
        PAPER.store(!paper, Ordering::Relaxed);
        return toggle(data);
    }
    if PAPER.load(Ordering::Relaxed) == paper { Ok(()) } else { toggle(data) }
}
/// Whether the theme follows Windows's app mode.
pub fn follows_system() -> bool {
    SYSTEM.load(Ordering::Relaxed)
}
/// Follows Windows's app mode from now on, and takes it at once.
pub fn follow_system(data: &Path) -> Result<(), String> {
    put_setting(data, FOLLOW_SYSTEM_KEY, Value::Bool(true))?;
    SYSTEM.store(true, Ordering::Relaxed);
    drop_imported();
    refresh_system();
    Ok(())
}
/// Reads Windows's app mode again when the theme follows it (the window asks when it comes to
/// the front or the system's look changes). True when the theme changed.
pub fn refresh_system() -> bool {
    if !SYSTEM.load(Ordering::Relaxed) {
        return false;
    }
    let Some(light) = system_light() else { return false };
    PAPER.swap(light, Ordering::Relaxed) != light
}
/// Whether Windows shows apps light (`AppsUseLightTheme`); None when it doesn't say.
#[cfg(windows)]
fn system_light() -> Option<bool> {
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(key: isize, sub: *const u16, value: *const u16, flags: u32, kind: *mut u32, data: *mut std::ffi::c_void, len: *mut u32) -> i32;
    }
    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    const RRF_RT_REG_DWORD: u32 = 0x10;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (sub, name) = (wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"), wide("AppsUseLightTheme"));
    let (mut value, mut len) = (0u32, 4u32);
    // SAFETY: the strings end in 0 and the buffer holds the DWORD asked for.
    let status = unsafe { RegGetValueW(HKEY_CURRENT_USER, sub.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), (&mut value as *mut u32).cast(), &mut len) };
    (status == 0).then_some(value != 0)
}
#[cfg(not(windows))]
fn system_light() -> Option<bool> {
    None
}
/// The seal: Pado's cursor and the square of its mark, the same in every theme.
pub const SEAL: u32 = 0xe04a2f;

/// The colours every screen is drawn with: ink and ivory. These are the old shell's CSS variables
/// (`src/App.css`), worked out from the colour theme the way `src/editor/appTheme.ts` does, so the
/// two shells look the same and a theme colours the whole window.
#[derive(Clone, Copy)]
pub struct Palette {
    /// Behind the panels.
    pub window: u32,
    pub panel: u32,
    pub raised: u32,
    pub hover: u32,
    pub sunken: u32,
    pub line: u32,
    pub line_strong: u32,
    pub fg: u32,
    pub fg2: u32,
    pub fg3: u32,
    pub fg4: u32,
    pub ok: u32,
    pub warn: u32,
    pub err: u32,
    pub warn_bg: u32,
    pub warn_line: u32,
    pub err_bg: u32,
    pub err_line: u32,
    /// Primary buttons, the active tab and the mark: ivory on dark themes, ink on light ones.
    pub accent: u32,
    pub accent_fg: u32,
    pub accent_hover: u32,
}

type Rgb = [f32; 3];
fn split(v: u32) -> Rgb {
    [(v >> 16 & 255) as f32, (v >> 8 & 255) as f32, (v & 255) as f32]
}
fn join(c: Rgb) -> u32 {
    (c[0].round() as u32) << 16 | (c[1].round() as u32) << 8 | c[2].round() as u32
}
/// `t` of `a` over `b`.
fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    [0, 1, 2].map(|i| a[i] * t + b[i] * (1. - t))
}
fn contrast(a: Rgb, b: Rgb) -> f32 {
    let lum = |c: Rgb| {
        let f = |v: f32| { let v = v / 255.; if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } };
        0.2126 * f(c[0]) + 0.7152 * f(c[1]) + 0.0722 * f(c[2])
    };
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}
/// A dimmer text colour: `share` of the text over the background, made stronger until it keeps
/// `min` contrast, so a light theme doesn't wash out.
fn dim(fg: Rgb, bg: Rgb, share: f32, min: f32) -> Rgb {
    let mut t = share;
    while t < 1. && contrast(mix(fg, bg, t), bg) < min {
        t = (t + 0.02).min(1.);
    }
    mix(fg, bg, t)
}
/// The first of `keys` the theme sets, with its opacity.
fn raw(theme: &Value, keys: &[&str]) -> Option<(Rgb, f32)> {
    keys.iter().find_map(|k| {
        let text = theme["colors"][*k].as_str()?.trim_start_matches('#');
        let v = u32::from_str_radix(text, 16).ok()?;
        match text.len() {
            6 => Some((split(v), 1.)),
            8 => Some((split(v >> 8), (v & 255) as f32 / 255.)),
            _ => None,
        }
    })
}
fn build(theme: &Value) -> Palette {
    let light = theme["type"] == "light";
    let panel = raw(theme, &["editor.background"]).map(|c| c.0).unwrap_or(split(if light { 0xffffff } else { 0x161616 }));
    // A colour of the theme made solid over the panel, or what is mixed in its place.
    let pick = |fallback: Rgb, keys: &[&str]| raw(theme, keys).map(|(c, a)| mix(c, panel, a)).unwrap_or(fallback);
    let fg = pick(split(if light { 0x1a1a1a } else { 0xededed }), &["foreground", "editor.foreground"]);
    let window = pick(mix([0.; 3], panel, if light { 0.04 } else { 0.45 }), &["titleBar.activeBackground", "sideBar.background", "activityBar.background"]);
    let warn = pick(split(if light { 0xa16e00 } else { 0xd8b94a }), &["editorWarning.foreground", "terminal.ansiYellow"]);
    let err = pick(split(if light { 0xc42b1c } else { 0xe0705a }), &["editorError.foreground", "terminal.ansiRed"]);
    let accent = split(if light { 0x1a1a1a } else { 0xf4f0e6 });
    Palette {
        window: join(window),
        panel: join(panel),
        raised: join(pick(mix(fg, panel, 0.05), &["editorWidget.background", "dropdown.background", "quickInput.background"])),
        hover: join(pick(mix(fg, panel, 0.07), &["list.hoverBackground"])),
        sunken: join(mix(panel, window, 0.55)),
        line: join(pick(mix(fg, panel, 0.09), &["editorGroup.border", "panel.border", "sideBar.border"])),
        line_strong: join(pick(mix(fg, panel, 0.16), &["editorWidget.border", "widget.border", "input.border", "dropdown.border"])),
        fg: join(fg),
        fg2: join(dim(fg, panel, 0.72, 6.)),
        fg3: join(dim(fg, panel, 0.52, 4.5)),
        fg4: join(dim(fg, panel, 0.34, 3.)),
        ok: join(pick(split(if light { 0x2e7d32 } else { 0x8fbf7f }), &["terminal.ansiGreen", "gitDecoration.addedResourceForeground"])),
        warn: join(warn),
        err: join(err),
        warn_bg: join(mix(warn, panel, 0.12)),
        warn_line: join(mix(warn, panel, 0.38)),
        err_bg: join(mix(err, panel, 0.12)),
        err_line: join(mix(err, panel, 0.38)),
        accent: join(accent),
        accent_fg: if light { join(panel) } else { 0x1a1a1a },
        accent_hover: join(mix(accent, fg, 0.88)),
    }
}
/// `t` of colour `a` over colour `b`.
pub fn blend(a: u32, b: u32, t: f32) -> u32 {
    join(mix(split(a), split(b), t))
}
/// A colour picked to read on ink, darkened so it reads on paper too.
pub fn deepen(color: u32) -> u32 {
    blend(color, 0x000000, 0.66)
}
/// The palette of the theme in use.
pub fn palette() -> Palette {
    if let Some((_, _, palette)) = *IMPORTED.read().unwrap() {
        return palette;
    }
    static BOTH: OnceLock<[Palette; 2]> = OnceLock::new();
    BOTH.get_or_init(|| [build(source(false)), build(source(true))])[PAPER.load(Ordering::Relaxed) as usize]
}
pub fn remap(value: u32) -> u32 {
    let theme = current();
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
    let theme = current();
    // A theme taken from an extension has each tree-sitter capture's colour.
    let capture = match kind {
        Kind::Keyword => "keyword",
        Kind::String => "string",
        Kind::Comment => "comment",
        Kind::Number => "number",
        Kind::Constant => "constant",
        Kind::Function => "function",
        Kind::Type => "type",
        Kind::Property => "property",
        Kind::Operator => "operator",
        Kind::Punctuation => "punctuation",
        Kind::Attribute => "attribute",
    };
    if let Some(color) = theme["pado"]["captures"][capture].as_str().and_then(hex) {
        return color;
    }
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
    #[test]
    fn the_system_app_mode_can_be_read() {
        // Every Windows that has app modes says one; elsewhere there is nothing to follow.
        if cfg!(windows) {
            let _ = system_light();
        }
        assert!(!refresh_system() || follows_system());
    }
    #[test]
    fn state_settings_are_copied_once_and_the_old_keys_stay() {
        let data = std::env::temp_dir().join(format!("pado-native-migrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(&data).unwrap();
        let state = serde_json::json!({"pado.native.shell": "pwsh", "pado.ai.edit_url": "http://127.0.0.1:1/v1", "pado.ai.chain": [{"kind": "infill", "url": "http://127.0.0.1:8080/infill"}], "pado.terminal.keepAlive": true, "pado.agent.recentContext": false, "pado.ai.stats": {"x": 1}});
        std::fs::write(data.join("state.json"), state.to_string()).unwrap();
        std::fs::write(settings_path(&data), "{\"pado.terminal.shell\": \"cmd\"}").unwrap();
        assert_eq!(migrate(&data).unwrap(), 4);
        // What settings.json already had wins; the counts stay where they were.
        assert_eq!(setting(&data, "pado.terminal.shell"), Some(serde_json::json!("cmd")));
        assert_eq!(setting(&data, "pado.ai.edit.url"), Some(serde_json::json!("http://127.0.0.1:1/v1")));
        assert_eq!(setting(&data, "pado.agent.recentContext"), Some(serde_json::json!(false)));
        assert_eq!(setting(&data, "pado.terminal.keepAlive"), Some(serde_json::json!(true)));
        assert!(setting(&data, "pado.ai.chain").is_some_and(|v| v.is_array()) && setting(&data, "pado.ai.stats").is_none());
        // Once: a removed setting does not come back, and state.json keeps its keys.
        put_setting(&data, "pado.ai.edit.url", Value::Null).unwrap();
        assert_eq!(migrate(&data).unwrap(), 0);
        assert!(setting(&data, "pado.ai.edit.url").is_none());
        let kept: Value = serde_json::from_str(&std::fs::read_to_string(data.join("state.json")).unwrap()).unwrap();
        assert_eq!(kept, state);
        // A fresh data folder gets no file from it.
        let fresh = data.join("fresh");
        assert_eq!(migrate(&fresh).unwrap(), 0);
        assert!(!settings_path(&fresh).exists() && !setup_done(&fresh));
        put_setting(&fresh, "pado.setup.done", Value::Bool(true)).unwrap();
        assert!(setup_done(&fresh));
        let _ = std::fs::remove_dir_all(&data);
    }
    #[test]
    fn an_imported_theme_colours_the_window_and_a_broken_one_falls_back_to_ink() {
        let data = std::env::temp_dir().join(format!("pado-native-imported-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let theme = serde_json::json!({"name": "Test Owl", "type": "dark", "colors": {"editor.background": "#102030"}, "tokenColors": [], "pado": {"captures": {"keyword": "#aabbcc"}}});
        let taken = pado_core::vsix::Extracted { id: "test.owl".into(), name: "Owl".into(), version: "1".into(), themes: vec![("Test Owl".into(), theme)], snippets: vec![], skipped: vec![] };
        let kept = pado_core::vsix::save(&data, &taken, "vscode", None).unwrap();
        assert!(set_imported(&data, "Nobody").is_err());
        // Choosing it stops following the system, as choosing Ink or Paper does.
        follow_system(&data).unwrap();
        set_imported(&data, "Test Owl").unwrap();
        assert!(!follows_system() && setting(&data, FOLLOW_SYSTEM_KEY).is_none());
        assert_eq!(setting(&data, "workbench.colorTheme"), Some(serde_json::json!("Test Owl")));
        assert_eq!((name(), palette().panel, syntax(Kind::Keyword)), ("Test Owl", 0x102030, 0xaabbcc));
        // A capture the theme has no colour for is the text's colour.
        assert_eq!(syntax(Kind::Comment), 0xd4d4d4);
        // Read again at start-up; once its file is broken, the window is Ink.
        load(&data);
        assert_eq!(imported(), Some("Test Owl"));
        std::fs::write(data.join("imports").join("test.owl").join(&kept.themes[0].file), "{oops").unwrap();
        drop_imported();
        READ.lock().unwrap().clear();
        load(&data);
        assert!(imported().is_none());
        assert_eq!((name(), palette().panel), ("Pado Ink", 0x161616));
        let _ = std::fs::remove_dir_all(&data);
    }
    #[test]
    fn the_palette_is_the_old_shells_ink_and_ivory() {
        // The values `src/App.css` starts from, which are Pado Ink's.
        let ink = build(source(false));
        assert_eq!((ink.window, ink.panel, ink.fg, ink.accent, ink.accent_fg), (0x0c0c0c, 0x161616, 0xededed, 0xf4f0e6, 0x1a1a1a));
        assert_eq!((ink.line, ink.line_strong), (0x262626, 0x333333));
        // Paper turns the accent to ink, and every dimmer text still reads on its panel.
        let paper = build(source(true));
        assert_eq!((paper.panel, paper.accent, paper.accent_fg), (0xfbf9f4, 0x1a1a1a, 0xfbf9f4));
        for p in [ink, paper] {
            assert!(contrast(split(p.fg2), split(p.panel)) >= 6. && contrast(split(p.fg3), split(p.panel)) >= 4.5 && contrast(split(p.fg4), split(p.panel)) >= 3.);
        }
    }
}
