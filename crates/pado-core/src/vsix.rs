//! The declared parts of a VS Code extension, without its code: colour themes and snippets, taken
//! from a VSIX (an Open VSX download checked against its published SHA-256) or from an extension
//! folder another editor already has. Nothing an extension would run is unpacked or kept; what
//! could not be taken is listed so the user sees it. Themes become Pado themes whose token colours
//! are keyed by tree-sitter capture names. Fetching is the shell's; this file reads and writes.
use crate::import::{parse_jsonc, FAMILY};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The largest VSIX taken, one file in it once unpacked, and all the files kept from it.
pub const MAX_VSIX: u64 = 64 * 1024 * 1024;
const MAX_FILE: usize = 8 * 1024 * 1024;
const MAX_KEPT: usize = 32 * 1024 * 1024;
/// The most JSON files kept from one VSIX, however small.
const MAX_FILES: usize = 4096;
/// The most themes, and the most snippet files, taken from one extension, and all the bytes read
/// for them: a manifest can name one large file thousands of times.
const MAX_PARTS: usize = 200;
const MAX_READ: usize = 64 * 1024 * 1024;
/// How deep a theme's `include` chain may go.
const MAX_INCLUDE: usize = 6;
/// The folder under Pado's data folder that holds what was taken, one folder per extension.
pub const DIR: &str = "imports";
const META: &str = "import.json";
/// Open VSX's API; the only place a VSIX or its digest is taken from.
pub const OPEN_VSX: &str = "https://open-vsx.org/api";

/// Why a part of an extension was not taken.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Why {
    /// Code the extension runs (`main`, `browser`): Pado runs no extension code.
    Code,
    /// A contribution other than themes and snippets (commands, grammars, settings, ...).
    Contribution,
    /// A theme whose token colours are a `.tmTheme` file.
    TmTheme,
    /// A file it names is missing or is not JSON.
    Unreadable,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Skipped {
    pub what: String,
    pub why: Why,
}

/// What was taken from one extension, before it is kept.
#[derive(Debug, Clone)]
pub struct Extracted {
    pub id: String,
    pub name: String,
    pub version: String,
    /// Converted themes: label and the Pado theme.
    pub themes: Vec<(String, Value)>,
    /// Snippets by language (`*` for every language), already checked.
    pub snippets: Vec<(String, Value)>,
    pub skipped: Vec<Skipped>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct KeptTheme {
    pub label: String,
    pub file: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct KeptSnippets {
    pub language: String,
    pub file: String,
    pub count: usize,
}

/// One extension's kept parts, as `import.json` beside them says.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Imported {
    pub id: String,
    pub name: String,
    pub version: String,
    /// `openvsx`, or the editor it was copied from (`vscode`, `cursor`, ...).
    pub source: String,
    pub sha256: Option<String>,
    pub themes: Vec<KeptTheme>,
    pub snippets: Vec<KeptSnippets>,
    pub skipped: Vec<Skipped>,
}

/// An extension in Open VSX's answer.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Listing {
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    pub downloads: u64,
    /// Open VSX has checked the publisher.
    pub verified: bool,
    pub download: String,
    pub sha256: Option<String>,
}

/// An extension another editor has on this computer that has a theme or snippets.
#[derive(Clone, Debug, PartialEq)]
pub struct Local {
    pub editor: &'static str,
    pub editor_label: &'static str,
    pub id: String,
    pub name: String,
    pub version: String,
    pub path: PathBuf,
    pub themes: usize,
    pub snippets: usize,
}

/// Where an extension's files are read from: a VSIX unpacked in memory or a folder on disk.
pub trait Files {
    /// A file by its path inside the extension (`/`-separated, already checked).
    fn read(&self, rel: &str) -> Option<Vec<u8>>;
}

impl Files for BTreeMap<String, Vec<u8>> {
    fn read(&self, rel: &str) -> Option<Vec<u8>> {
        self.get(rel).cloned()
    }
}

impl Files for PathBuf {
    fn read(&self, rel: &str) -> Option<Vec<u8>> {
        let path = rel.split('/').fold(self.to_path_buf(), |p, part| p.join(part));
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > MAX_FILE as u64 {
            return None;
        }
        std::fs::read(path).ok()
    }
}

/// Another `Files` that stops giving files once `left` bytes have been read through it.
struct Budget<'a> {
    files: &'a dyn Files,
    left: std::cell::Cell<usize>,
}

impl Files for Budget<'_> {
    fn read(&self, rel: &str) -> Option<Vec<u8>> {
        let bytes = self.files.read(rel)?;
        self.left.set(self.left.get().checked_sub(bytes.len())?);
        Some(bytes)
    }
}

/// A path an extension names, made plain and kept inside it: `./a/../b.json` is `b.json`, and
/// one that climbs out, names a drive or is empty is None. `base` is the folder it is relative to.
pub fn inside(base: &str, path: &str) -> Option<String> {
    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p if p.contains(':') => return None,
            p => parts.push(p),
        }
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn folder_of(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// Lower-case hex SHA-256.
pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether `bytes` are what Open VSX published: its `.sha256` file holds the digest first.
pub fn check_sha256(bytes: &[u8], published: &str) -> Result<String, String> {
    let want = published.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    if want.len() != 64 || !want.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Open VSX가 공개한 SHA-256을 읽지 못해서 가져오지 않았어요".into());
    }
    let have = sha256_hex(bytes);
    if have != want {
        return Err("받은 파일이 Open VSX가 공개한 것과 달라요(SHA-256이 맞지 않아요). 가져오지 않았어요".into());
    }
    Ok(have)
}

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as usize)
}
fn u32_at(b: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize)
}

/// Whether a file in a VSIX may be unpacked: only JSON, which is all themes and snippets are.
/// Scripts, binaries and the rest stay packed and are never written.
fn declared(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    [".json", ".jsonc", ".code-snippets"].iter().any(|ext| lower.ends_with(ext))
}

/// The JSON files under `extension/` in a VSIX (a zip), by their paths inside the extension.
/// Read from the zip's own directory; entries with unsafe names, encryption or a compression
/// other than stored or deflate are left packed.
pub fn unzip(zip: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let bad = || "확장 파일(VSIX)을 읽지 못했어요".to_string();
    if zip.len() as u64 > MAX_VSIX {
        return Err("확장 파일이 너무 커요".into());
    }
    // The end of the central directory: 22 bytes, then a comment of at most 64 KiB.
    let from = zip.len().saturating_sub(22 + 65535);
    let end = (from..zip.len().saturating_sub(21)).rev().find(|&i| zip[i..i + 4] == [0x50, 0x4b, 0x05, 0x06]).ok_or_else(bad)?;
    let count = u16_at(zip, end + 10).ok_or_else(bad)?;
    let mut at = u32_at(zip, end + 16).ok_or_else(bad)?;
    let mut files = BTreeMap::new();
    let mut kept = 0usize;
    for _ in 0..count {
        if zip.get(at..at + 4) != Some(&[0x50, 0x4b, 0x01, 0x02]) {
            return Err(bad());
        }
        let flags = u16_at(zip, at + 8).ok_or_else(bad)?;
        let method = u16_at(zip, at + 10).ok_or_else(bad)?;
        let packed = u32_at(zip, at + 20).ok_or_else(bad)?;
        let size = u32_at(zip, at + 24).ok_or_else(bad)?;
        let (name_len, extra, comment) = (u16_at(zip, at + 28).ok_or_else(bad)?, u16_at(zip, at + 30).ok_or_else(bad)?, u16_at(zip, at + 32).ok_or_else(bad)?);
        let local = u32_at(zip, at + 42).ok_or_else(bad)?;
        let name = String::from_utf8_lossy(zip.get(at + 46..at + 46 + name_len).ok_or_else(bad)?).into_owned();
        at += 46 + name_len + extra + comment;
        let Some(rel) = name.strip_prefix("extension/") else { continue };
        // Only a plain path inside the extension, named the same once made plain.
        if inside("", rel).as_deref() != Some(rel) || !declared(rel) || flags & 1 != 0 || size > MAX_FILE {
            continue;
        }
        if zip.get(local..local + 4) != Some(&[0x50, 0x4b, 0x03, 0x04]) {
            return Err(bad());
        }
        let start = local + 30 + u16_at(zip, local + 26).ok_or_else(bad)? + u16_at(zip, local + 28).ok_or_else(bad)?;
        let data = zip.get(start..start.checked_add(packed).ok_or_else(bad)?).ok_or_else(bad)?;
        let bytes = match method {
            0 => data.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(data, MAX_FILE).map_err(|_| bad())?,
            _ => continue,
        };
        if bytes.len() != size {
            return Err(bad());
        }
        kept += bytes.len();
        if kept > MAX_KEPT || files.len() >= MAX_FILES {
            return Err("확장에 든 테마·스니펫 파일이 너무 커요".into());
        }
        files.insert(rel.to_string(), bytes);
    }
    Ok(files)
}

fn read_json(files: &dyn Files, rel: &str) -> Option<Value> {
    let bytes = files.read(rel)?;
    parse_jsonc(&String::from_utf8_lossy(&bytes)).ok()
}

/// An extension's `%key%` text in English, from `package.nls.json`.
fn localized(text: &str, nls: &Value) -> String {
    match text.strip_prefix('%').and_then(|t| t.strip_suffix('%')) {
        Some(key) => nls[key].as_str().or_else(|| nls[key]["message"].as_str()).unwrap_or(text).to_string(),
        None => text.to_string(),
    }
}

/// An extension's id, `publisher.name`, when it is safe as a folder name.
fn extension_id(manifest: &Value) -> Result<String, String> {
    let (publisher, name) = (manifest["publisher"].as_str().unwrap_or(""), manifest["name"].as_str().unwrap_or(""));
    let id = format!("{publisher}.{name}");
    // Windows drops a last `.`, so `a.b.` would be the folder of `a.b`.
    let ok = |s: &str| !s.is_empty() && s.len() <= 100 && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) && !s.starts_with('.') && !s.ends_with('.') && !s.contains("..");
    if ok(publisher) && ok(name) { Ok(id.to_ascii_lowercase()) } else { Err(format!("확장 이름이 올바르지 않아요: {id}")) }
}

/// Takes the themes and snippets an extension declares, and lists what was not taken.
pub fn extract(files: &dyn Files) -> Result<Extracted, String> {
    let files = &Budget { files, left: std::cell::Cell::new(MAX_READ) };
    let manifest = read_json(files, "package.json").ok_or("확장에 package.json이 없거나 읽을 수 없어요")?;
    let nls = read_json(files, "package.nls.json").unwrap_or(Value::Null);
    let id = extension_id(&manifest)?;
    let name = localized(manifest["displayName"].as_str().or(manifest["name"].as_str()).unwrap_or(&id), &nls);
    let version = manifest["version"].as_str().unwrap_or("").chars().take(40).collect();
    let mut skipped = Vec::new();
    for key in ["main", "browser"] {
        if let Some(entry) = manifest[key].as_str() {
            skipped.push(Skipped { what: format!("{key}: {entry}"), why: Why::Code });
        }
    }
    let contributes = manifest["contributes"].as_object().cloned().unwrap_or_default();
    for key in contributes.keys().filter(|k| !matches!(k.as_str(), "themes" | "snippets")) {
        skipped.push(Skipped { what: key.clone(), why: Why::Contribution });
    }
    for key in ["extensionPack", "extensionDependencies"] {
        if manifest[key].as_array().is_some_and(|a| !a.is_empty()) {
            skipped.push(Skipped { what: key.into(), why: Why::Contribution });
        }
    }
    // Past MAX_PARTS, one line says how many more there were.
    for key in ["themes", "snippets"] {
        let more = contributes.get(key).and_then(Value::as_array).map_or(0, |a| a.len().saturating_sub(MAX_PARTS));
        if more > 0 {
            skipped.push(Skipped { what: format!("{key}: +{more}"), why: Why::Unreadable });
        }
    }
    let mut themes = Vec::new();
    for theme in contributes.get("themes").and_then(Value::as_array).into_iter().flatten().take(MAX_PARTS) {
        let label = localized(theme["label"].as_str().or(theme["id"].as_str()).unwrap_or(""), &nls);
        let Some(path) = theme["path"].as_str().and_then(|p| inside("", p)) else {
            skipped.push(Skipped { what: label, why: Why::Unreadable });
            continue;
        };
        if label.trim().is_empty() {
            skipped.push(Skipped { what: path, why: Why::Unreadable });
            continue;
        }
        match convert_theme(files, &path, &label, theme["uiTheme"].as_str().unwrap_or("vs-dark")) {
            Ok(converted) => themes.push((label, converted)),
            Err(why) => skipped.push(Skipped { what: format!("{label} ({path})"), why }),
        }
    }
    let mut snippets: Vec<(String, Value)> = Vec::new();
    for entry in contributes.get("snippets").and_then(Value::as_array).into_iter().flatten().take(MAX_PARTS) {
        let language = entry["language"].as_str().filter(|l| !l.is_empty()).unwrap_or("*");
        let language: String = language.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '*')).take(60).collect();
        let found = entry["path"].as_str().and_then(|p| inside("", p)).and_then(|p| read_json(files, &p).map(|v| (p, v)));
        let Some((path, value)) = found else {
            skipped.push(Skipped { what: format!("snippets: {}", entry["path"].as_str().unwrap_or("?")), why: Why::Unreadable });
            continue;
        };
        let checked = check_snippets(&value);
        if checked.is_empty() || language.is_empty() || language.starts_with('.') {
            skipped.push(Skipped { what: format!("snippets: {path}"), why: Why::Unreadable });
            continue;
        }
        // Two files for one language are one set.
        match snippets.iter_mut().find(|(l, _)| *l == language) {
            Some((_, kept)) => kept.as_object_mut().unwrap().extend(checked),
            None => snippets.push((language, Value::Object(checked))),
        }
    }
    Ok(Extracted { id, name, version, themes, snippets, skipped })
}

/// The snippets of a VS Code snippets file that have a prefix and a body, in one shape:
/// `prefix` a list, `body` a list of lines, `description` a string.
pub fn check_snippets(value: &Value) -> Map<String, Value> {
    let lines = |v: &Value| -> Option<Vec<Value>> {
        match v {
            Value::String(s) => Some(vec![Value::String(s.clone())]),
            Value::Array(a) if !a.is_empty() && a.iter().all(Value::is_string) => Some(a.clone()),
            _ => None,
        }
    };
    let mut out = Map::new();
    for (name, snippet) in value.as_object().into_iter().flatten() {
        let (Some(prefix), Some(body)) = (lines(&snippet["prefix"]), lines(&snippet["body"])) else { continue };
        let mut kept = json!({"prefix": prefix, "body": body});
        if let Some(description) = snippet["description"].as_str() {
            kept["description"] = json!(description);
        }
        if let Some(scope) = snippet["scope"].as_str() {
            kept["scope"] = json!(scope);
        }
        out.insert(name.clone(), kept);
    }
    out
}

/// tree-sitter capture names (the head of a rule's name, as `pado_editor` reads them) and the
/// TextMate scopes that stand for each, the most telling first.
pub const CAPTURES: [(&str, &[&str]); 11] = [
    ("keyword", &["keyword.control", "keyword", "storage.type", "storage.modifier", "storage"]),
    ("string", &["string.quoted.double", "string.quoted", "string"]),
    ("comment", &["comment.line", "comment.block", "comment"]),
    ("number", &["constant.numeric", "constant"]),
    ("constant", &["constant.language", "support.constant", "constant.character.escape", "constant.other", "constant"]),
    ("function", &["entity.name.function", "support.function", "meta.function-call"]),
    ("type", &["entity.name.type", "entity.name.class", "support.type", "support.class", "storage.type"]),
    ("property", &["variable.other.property", "variable.other.object.property", "support.type.property-name", "meta.object-literal.key", "variable.other.member"]),
    ("operator", &["keyword.operator"]),
    ("punctuation", &["punctuation"]),
    ("attribute", &["entity.other.attribute-name", "meta.decorator", "meta.attribute", "storage.type.annotation"]),
];

/// The scope Pado's own themes give each capture its colour under, so a converted theme is read
/// the same way as Ink and Paper.
const PADO_SCOPES: [(&str, &str); 11] = [
    ("keyword", "keyword"),
    ("string", "string"),
    ("comment", "comment"),
    ("number", "constant.numeric"),
    ("constant", "constant.language"),
    ("function", "entity.name.function"),
    ("type", "entity.name.type"),
    ("property", "variable.other.property"),
    ("operator", "keyword.operator"),
    ("punctuation", "punctuation"),
    ("attribute", "entity.other.attribute-name"),
];

/// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa` as `#rrggbb` or `#rrggbbaa`; None for anything else.
pub fn color(text: &str) -> Option<String> {
    let hex = text.trim().strip_prefix('#')?;
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let long = match hex.len() {
        3 | 4 => hex.chars().flat_map(|c| [c, c]).collect(),
        6 | 8 => hex.to_string(),
        _ => return None,
    };
    Some(format!("#{}", long.to_ascii_lowercase()))
}

/// The colour a theme's token rules give `scope`: the rule whose selector is the longest prefix
/// of it, the later of two alike. Selectors with descendants or exclusions are not matched.
fn token_color(rules: &[Value], scope: &str) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    for rule in rules {
        let Some(fg) = rule["settings"]["foreground"].as_str().and_then(color) else { continue };
        let selectors: Vec<String> = match &rule["scope"] {
            Value::String(s) => s.split(',').map(|s| s.trim().to_string()).collect(),
            Value::Array(a) => a.iter().filter_map(Value::as_str).flat_map(|s| s.split(',')).map(|s| s.trim().to_string()).collect(),
            _ => continue,
        };
        for selector in selectors.iter().filter(|s| !s.is_empty() && !s.contains(' ') && !s.starts_with('-')) {
            let hit = scope == selector || scope.strip_prefix(selector.as_str()).is_some_and(|rest| rest.starts_with('.'));
            let depth = selector.split('.').count();
            if hit && best.as_ref().is_none_or(|(d, _)| depth >= *d) {
                best = Some((depth, fg[..7].to_string()));
            }
        }
    }
    best.map(|(_, c)| c)
}

/// One theme file with what it includes merged under it: colours and token rules.
fn theme_layers(files: &dyn Files, path: &str, depth: usize) -> Result<(Map<String, Value>, Vec<Value>), Why> {
    if depth > MAX_INCLUDE {
        return Err(Why::Unreadable);
    }
    let theme = read_json(files, path).ok_or(Why::Unreadable)?;
    let (mut colors, mut rules) = match theme["include"].as_str() {
        Some(include) => theme_layers(files, &inside(folder_of(path), include).ok_or(Why::Unreadable)?, depth + 1)?,
        None => (Map::new(), Vec::new()),
    };
    colors.extend(theme["colors"].as_object().cloned().unwrap_or_default());
    match &theme["tokenColors"] {
        Value::Array(own) => rules.extend(own.iter().cloned()),
        // A file of its own: JSON is read, a TextMate .tmTheme (a plist) is not.
        Value::String(file) => {
            let file = inside(folder_of(path), file).ok_or(Why::Unreadable)?;
            if !file.to_ascii_lowercase().ends_with(".json") {
                return Err(Why::TmTheme);
            }
            let other = read_json(files, &file).ok_or(Why::Unreadable)?;
            rules.extend(other.as_array().or(other["tokenColors"].as_array()).cloned().unwrap_or_default());
        }
        _ => {}
    }
    Ok((colors, rules))
}

/// A VS Code colour theme as a Pado theme: its UI colours (hex only), one token rule per capture
/// under the scopes Pado's themes use, and `pado.captures` with the colour of each capture name.
pub fn convert_theme(files: &dyn Files, path: &str, label: &str, ui_theme: &str) -> Result<Value, Why> {
    let (raw_colors, rules) = theme_layers(files, path, 0)?;
    let colors: Map<String, Value> = raw_colors.iter().filter_map(|(k, v)| Some((k.clone(), Value::String(color(v.as_str()?)?)))).collect();
    let light = matches!(ui_theme, "vs" | "hc-light");
    let mut captures = Map::new();
    for (capture, scopes) in CAPTURES {
        if let Some(found) = scopes.iter().find_map(|s| token_color(&rules, s)) {
            captures.insert(capture.into(), Value::String(found));
        }
    }
    // The rule with no scope is the text's own colour.
    let plain = rules.iter().find(|r| r.get("scope").is_none()).and_then(|r| r["settings"]["foreground"].as_str()).and_then(color);
    let mut colors = colors;
    if let Some(plain) = plain {
        colors.entry("editor.foreground").or_insert(Value::String(plain));
    }
    let token_colors: Vec<Value> = PADO_SCOPES.iter().filter_map(|(capture, scope)| Some(json!({"scope": [scope], "settings": {"foreground": captures.get(*capture)?}}))).collect();
    Ok(json!({
        "name": label,
        "type": if light { "light" } else { "dark" },
        "colors": colors,
        "tokenColors": token_colors,
        "pado": {"captures": captures},
    }))
}

/// A file name for a label or a language: letters, digits, `-`, `_`, `.`; the rest become `-`.
fn file_name(text: &str) -> String {
    let name: String = text.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') { c.to_ascii_lowercase() } else { '-' }).take(60).collect();
    if name.trim_matches('-').is_empty() { "x".into() } else { name }
}

pub fn root(data: &Path) -> PathBuf {
    data.join(DIR)
}

/// Keeps what was taken under `imports/<id>/`, in place of an earlier copy of the same extension.
/// Written aside first and swapped in whole.
pub fn save(data: &Path, taken: &Extracted, source: &str, sha256: Option<String>) -> Result<Imported, String> {
    if taken.themes.is_empty() && taken.snippets.is_empty() {
        return Err("이 확장에는 가져올 수 있는 테마나 스니펫이 없어요".into());
    }
    let root = root(data);
    let staging = root.join(format!("{}.new", taken.id));
    let _ = std::fs::remove_dir_all(&staging);
    let write = |rel: &str, value: &Value| -> Result<(), String> {
        let path = staging.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(path, serde_json::to_vec_pretty(value).unwrap()).map_err(|e| e.to_string())
    };
    let mut imported = Imported { id: taken.id.clone(), name: taken.name.clone(), version: taken.version.clone(), source: source.into(), sha256, themes: vec![], snippets: vec![], skipped: taken.skipped.clone() };
    let result = (|| -> Result<(), String> {
        for (i, (label, theme)) in taken.themes.iter().enumerate() {
            let file = format!("themes/{i}-{}.json", file_name(label));
            write(&file, theme)?;
            imported.themes.push(KeptTheme { label: label.clone(), file });
        }
        for (language, set) in &taken.snippets {
            let file = format!("snippets/{}.json", file_name(language));
            write(&file, set)?;
            imported.snippets.push(KeptSnippets { language: language.clone(), file, count: set.as_object().map_or(0, Map::len) });
        }
        write(META, &serde_json::to_value(&imported).unwrap())?;
        let target = root.join(&taken.id);
        let _ = std::fs::remove_dir_all(&target);
        std::fs::rename(&staging, &target).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    result.map(|_| imported)
}

/// Every extension whose parts are kept, by name.
pub fn list(data: &Path) -> Vec<Imported> {
    let mut found: Vec<Imported> = std::fs::read_dir(root(data))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().ends_with(".new"))
        .filter_map(|e| serde_json::from_slice(&std::fs::read(e.path().join(META)).ok()?).ok())
        .collect();
    found.sort_by_key(|i: &Imported| i.name.to_lowercase());
    found
}

/// Removes one extension's kept parts. Only a folder directly under `imports` qualifies.
pub fn remove(data: &Path, id: &str) -> Result<(), String> {
    if id.is_empty() || id.contains(['/', '\\', ':']) || id.contains("..") {
        return Err(format!("확장 이름이 올바르지 않아요: {id}"));
    }
    let dir = root(data).join(id);
    if dir.is_dir() {
        std::fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Every kept theme's label.
pub fn theme_labels(data: &Path) -> Vec<String> {
    list(data).into_iter().flat_map(|i| i.themes.into_iter().map(|t| t.label)).collect()
}

/// A kept theme by its label; None when none has it or its file is gone or broken.
pub fn theme(data: &Path, label: &str) -> Option<Value> {
    list(data).into_iter().find_map(|i| {
        let kept = i.themes.into_iter().find(|t| t.label == label)?;
        let value: Value = serde_json::from_slice(&std::fs::read(root(data).join(&i.id).join(&kept.file)).ok()?).ok()?;
        value["colors"].is_object().then_some(value)
    })
}

/// The kept snippets for a language (and those for every language), merged.
pub fn snippets(data: &Path, language: &str) -> Map<String, Value> {
    let mut out = Map::new();
    for i in list(data) {
        for kept in i.snippets.iter().filter(|s| s.language == language || s.language == "*") {
            if let Some(set) = std::fs::read(root(data).join(&i.id).join(&kept.file)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
                out.extend(set.as_object().cloned().unwrap_or_default());
            }
        }
    }
    out
}

/// Open VSX's search answer as listings; those without a download are left out.
pub fn listings(answer: &Value) -> Vec<Listing> {
    let one = |e: &Value| -> Option<Listing> {
        let (namespace, name) = (e["namespace"].as_str()?, e["name"].as_str()?);
        Some(Listing {
            id: format!("{namespace}.{name}"),
            name: e["displayName"].as_str().filter(|s| !s.is_empty()).unwrap_or(name).to_string(),
            description: e["description"].as_str().unwrap_or("").chars().take(200).collect(),
            version: e["version"].as_str().unwrap_or("").to_string(),
            downloads: e["downloadCount"].as_u64().unwrap_or(0),
            verified: e["verified"].as_bool().unwrap_or(false),
            download: e["files"]["download"].as_str()?.to_string(),
            sha256: e["files"]["sha256"].as_str().map(String::from),
        })
    };
    match answer["extensions"].as_array() {
        Some(all) => all.iter().filter_map(one).collect(),
        None => one(answer).into_iter().collect(),
    }
}

/// Where the editors of the VS Code family keep their extensions, under the user's home.
const EXTENSION_DIRS: [(&str, &str); 9] = [
    ("vscode", ".vscode"),
    ("insiders", ".vscode-insiders"),
    ("cursor", ".cursor"),
    ("windsurf", ".windsurf"),
    ("antigravity", ".antigravity"),
    ("kiro", ".kiro"),
    ("trae", ".trae"),
    ("vscodium", ".vscode-oss"),
    ("positron", ".positron"),
];

/// The extensions the other editors under `home` have that declare a theme or snippets.
pub fn find_local(home: &Path) -> Vec<Local> {
    let mut found = Vec::new();
    for (editor, editor_label, _) in FAMILY {
        let Some((_, dir)) = EXTENSION_DIRS.iter().find(|(id, _)| *id == editor) else { continue };
        for entry in std::fs::read_dir(home.join(dir).join("extensions")).into_iter().flatten().flatten() {
            let path = entry.path();
            let Some(manifest) = read_json(&path, "package.json") else { continue };
            let count = |key: &str| manifest["contributes"][key].as_array().map_or(0, Vec::len);
            let (themes, snippets) = (count("themes"), count("snippets"));
            let Ok(id) = extension_id(&manifest) else { continue };
            if themes + snippets == 0 {
                continue;
            }
            let nls = read_json(&path, "package.nls.json").unwrap_or(Value::Null);
            let name = localized(manifest["displayName"].as_str().or(manifest["name"].as_str()).unwrap_or(&id), &nls);
            let version = manifest["version"].as_str().unwrap_or("").to_string();
            found.push(Local { editor, editor_label, id, name, version, path, themes, snippets });
        }
    }
    found.sort_by(|a, b| (a.name.to_lowercase(), a.editor).cmp(&(b.name.to_lowercase(), b.editor)));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A zip of `(name, bytes, deflate)` entries, as a VSIX is.
    fn zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
        let (mut out, mut dir) = (Vec::new(), Vec::new());
        for (name, bytes, deflate) in entries {
            let data = if *deflate { miniz_oxide::deflate::compress_to_vec(bytes, 6) } else { bytes.to_vec() };
            let offset = out.len() as u32;
            let method: u16 = if *deflate { 8 } else { 0 };
            out.extend([0x50, 0x4b, 0x03, 0x04]);
            out.extend([20, 0, 0, 0]);
            out.extend(method.to_le_bytes());
            out.extend([0; 8]);
            out.extend((data.len() as u32).to_le_bytes());
            out.extend((bytes.len() as u32).to_le_bytes());
            out.extend((name.len() as u16).to_le_bytes());
            out.extend([0, 0]);
            out.extend(name.as_bytes());
            out.extend(&data);
            dir.extend([0x50, 0x4b, 0x01, 0x02, 20, 0, 20, 0, 0, 0]);
            dir.extend(method.to_le_bytes());
            dir.extend([0; 8]);
            dir.extend((data.len() as u32).to_le_bytes());
            dir.extend((bytes.len() as u32).to_le_bytes());
            dir.extend((name.len() as u16).to_le_bytes());
            dir.extend([0; 12]);
            dir.extend(offset.to_le_bytes());
            dir.extend(name.as_bytes());
        }
        let at = out.len() as u32;
        out.extend(&dir);
        out.extend([0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0]);
        out.extend((entries.len() as u16).to_le_bytes());
        out.extend((entries.len() as u16).to_le_bytes());
        out.extend((dir.len() as u32).to_le_bytes());
        out.extend(at.to_le_bytes());
        out.extend([0, 0]);
        out
    }

    const MANIFEST: &str = r#"{
        "publisher": "Night", "name": "owl-theme", "displayName": "%name%", "version": "2.1.0",
        "main": "./out/extension.js",
        "contributes": {
            "themes": [
                {"label": "Night Owl", "uiTheme": "vs-dark", "path": "./themes/night.json"},
                {"label": "Day Owl", "uiTheme": "vs", "path": "./themes/day.json"},
                {"label": "Old Owl", "uiTheme": "vs-dark", "path": "./themes/old.json"}
            ],
            "snippets": [{"language": "rust", "path": "./snippets/rust.code-snippets"}],
            "commands": [{"command": "owl.x", "title": "X"}],
            "grammars": []
        }
    }"#;

    fn owl() -> Vec<u8> {
        zip(&[
            ("[Content_Types].xml", b"<Types/>", false),
            ("extension/package.json", MANIFEST.as_bytes(), true),
            ("extension/package.nls.json", br#"{"name": "Night Owl Pack"}"#, false),
            ("extension/out/extension.js", b"require('child_process')", true),
            ("extension/themes/base.json", br##"{"colors": {"editor.background": "#011627", "foreground": "#d6deeb"}, "tokenColors": [{"settings": {"foreground": "#d6deeb"}}, {"scope": "keyword", "settings": {"foreground": "#c792ea"}}]}"##, true),
            ("extension/themes/night.json", br##"{
                // comments are allowed
                "include": "./base.json",
                "colors": {"editor.background": "#011628", "button.background": "#7e57c2cc", "bad": "red"},
                "tokenColors": [
                    {"scope": ["string", "string.quoted"], "settings": {"foreground": "#ecc48d"}},
                    {"scope": "keyword.control, storage.type", "settings": {"foreground": "#C792EA"}},
                    {"scope": "constant.numeric", "settings": {"foreground": "#F78C6C"}},
                    {"scope": "constant.language", "settings": {"foreground": "#ff5874"}},
                    {"scope": "entity.name.function", "settings": {"foreground": "#82AAFF"}},
                    {"scope": "source.js entity.name.function", "settings": {"foreground": "#000000"}},
                    {"scope": "comment", "settings": {"foreground": "#637777", "fontStyle": "italic"}},
                ],
            }"##, true),
            ("extension/themes/day.json", br##"{"colors": {"editor.background": "#FBFBFB"}, "tokenColors": [{"scope": "comment", "settings": {"foreground": "#989fb1ff"}}]}"##, false),
            ("extension/themes/old.json", br##"{"tokenColors": "./old.tmTheme"}"##, false),
            ("extension/snippets/rust.code-snippets", br#"{"fn": {"prefix": "fn", "body": ["fn ${1:name}() {", "\t$0", "}"], "description": "A function"}, "broken": {"body": "x"}}"#, true),
            ("extension/../evil.json", b"{}", false),
        ])
    }

    #[test]
    fn a_vsix_gives_only_its_json_and_nothing_outside_it() {
        let files = unzip(&owl()).unwrap();
        assert!(files.contains_key("package.json") && files.contains_key("themes/night.json") && files.contains_key("snippets/rust.code-snippets"));
        // Code stays packed, and a name that climbs out is never a file.
        assert!(!files.contains_key("out/extension.js") && !files.keys().any(|k| k.contains("..") || k.contains("evil")));
        assert!(unzip(b"not a zip").is_err());
        assert_eq!(inside("themes", "../a/./b.json").as_deref(), Some("a/b.json"));
        assert!(inside("", "../x").is_none() && inside("", "C:/x").is_none() && inside("", "./").is_none());
    }

    #[test]
    fn the_digest_must_be_the_published_one() {
        let bytes = owl();
        let digest = sha256_hex(&bytes);
        assert_eq!(check_sha256(&bytes, &format!("{}  owl.vsix\n", digest.to_uppercase())).unwrap(), digest);
        assert!(check_sha256(&bytes, &"0".repeat(64)).is_err());
        assert!(check_sha256(&bytes, "").is_err());
        assert_eq!(sha256_hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn themes_and_snippets_are_taken_and_the_rest_is_listed() {
        let taken = extract(&unzip(&owl()).unwrap()).unwrap();
        assert_eq!((taken.id.as_str(), taken.name.as_str(), taken.version.as_str()), ("night.owl-theme", "Night Owl Pack", "2.1.0"));
        assert_eq!(taken.themes.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>(), ["Night Owl", "Day Owl"]);
        let skipped: Vec<(&str, Why)> = taken.skipped.iter().map(|s| (s.what.as_str(), s.why)).collect();
        assert!(skipped.contains(&("main: ./out/extension.js", Why::Code)));
        assert!(skipped.contains(&("commands", Why::Contribution)) && skipped.contains(&("grammars", Why::Contribution)));
        assert!(skipped.contains(&("Old Owl (themes/old.json)", Why::TmTheme)));
        let (language, set) = &taken.snippets[0];
        assert_eq!(language, "rust");
        assert_eq!(set, &json!({"fn": {"prefix": ["fn"], "body": ["fn ${1:name}() {", "\t$0", "}"], "description": "A function"}}));
    }

    #[test]
    fn token_colours_become_capture_colours() {
        let taken = extract(&unzip(&owl()).unwrap()).unwrap();
        let night = &taken.themes[0].1;
        assert_eq!(night["type"], "dark");
        // The theme's own colours over the included ones; only hex is kept.
        assert_eq!(night["colors"]["editor.background"], "#011628");
        assert_eq!(night["colors"]["foreground"], "#d6deeb");
        assert_eq!(night["colors"]["button.background"], "#7e57c2cc");
        assert!(night["colors"].get("bad").is_none());
        let captures = &night["pado"]["captures"];
        assert_eq!(captures["keyword"], "#c792ea");
        assert_eq!(captures["string"], "#ecc48d");
        assert_eq!(captures["number"], "#f78c6c");
        assert_eq!(captures["constant"], "#ff5874");
        // A rule for one language only is not taken for every language.
        assert_eq!(captures["function"], "#82aaff");
        assert_eq!(captures["comment"], "#637777");
        assert_eq!(captures["type"], "#c792ea", "storage.type stands for a type when nothing closer is set");
        // `storage.type` is a prefix of `storage.type.annotation`, as a TextMate selector is.
        assert_eq!(captures["attribute"], "#c792ea");
        assert_eq!(captures["operator"], "#c792ea", "keyword.operator falls to the included keyword rule");
        assert!(captures.get("punctuation").is_none());
        // Pado's own scopes, so the theme reads the way Ink and Paper do.
        assert!(night["tokenColors"].as_array().unwrap().iter().any(|r| r["scope"][0] == "entity.name.function" && r["settings"]["foreground"] == "#82aaff"));
        let day = &taken.themes[1].1;
        assert_eq!((day["type"].as_str(), day["pado"]["captures"]["comment"].as_str()), (Some("light"), Some("#989fb1")));
        assert_eq!(color("#abc").as_deref(), Some("#aabbcc"));
        assert!(color("rgb(1,2,3)").is_none() && color("#12345").is_none());
    }

    #[test]
    fn one_file_named_thousands_of_times_is_read_only_so_far() {
        let manifest = |themes: usize, snippets: usize| {
            json!({"publisher": "a", "name": "many", "contributes": {
                "themes": (0..themes).map(|i| json!({"label": format!("T{i}"), "path": "./t.json"})).collect::<Vec<_>>(),
                "snippets": (0..snippets).map(|_| json!({"language": "rust", "path": "./s.json"})).collect::<Vec<_>>(),
            }})
            .to_string()
        };
        let small = BTreeMap::from([
            ("package.json".to_string(), manifest(300, 250).into_bytes()),
            ("t.json".to_string(), br##"{"colors": {"editor.background": "#000000"}}"##.to_vec()),
            ("s.json".to_string(), br#"{"fn": {"prefix": "fn", "body": "fn"}}"#.to_vec()),
        ]);
        let taken = extract(&small).unwrap();
        assert_eq!(taken.themes.len(), MAX_PARTS);
        let skipped: Vec<_> = taken.skipped.iter().map(|s| s.what.as_str()).collect();
        assert_eq!(skipped, ["themes: +100", "snippets: +50"]);
        // A large file, named again and again: past MAX_READ it is not read, and is listed.
        let mut large = small.clone();
        large.insert("package.json".into(), manifest(150, 0).into_bytes());
        let padding = " ".repeat(MAX_FILE - 100);
        large.insert("t.json".into(), format!(r##"{{"colors": {{"editor.background": "#000000"}}}}{padding}"##).into_bytes());
        let taken = extract(&large).unwrap();
        assert!(taken.themes.len() < MAX_READ / (MAX_FILE - 100) && !taken.themes.is_empty());
        assert_eq!(taken.themes.len() + taken.skipped.iter().filter(|s| s.why == Why::Unreadable).count(), 150);
    }

    #[test]
    fn a_vsix_of_many_small_files_is_refused() {
        let names: Vec<String> = (0..=MAX_FILES).map(|i| format!("extension/{i}.json")).collect();
        let entries: Vec<(&str, &[u8], bool)> = names.iter().map(|n| (n.as_str(), &b"{}"[..], false)).collect();
        assert!(unzip(&zip(&entries)).is_err());
        assert_eq!(unzip(&zip(&entries[..MAX_FILES])).unwrap().len(), MAX_FILES);
    }

    #[test]
    fn an_id_that_windows_would_shorten_is_refused() {
        for (publisher, name) in [("a", "b."), ("a.", "b"), ("a", "b"), ("a", ".b")] {
            let ok = extension_id(&json!({"publisher": publisher, "name": name}));
            assert_eq!(ok.is_ok(), (publisher, name) == ("a", "b"), "{publisher}.{name}");
        }
    }

    #[test]
    fn kept_parts_are_listed_found_and_removed() {
        let data = std::env::temp_dir().join(format!("pado-vsix-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let taken = extract(&unzip(&owl()).unwrap()).unwrap();
        let kept = save(&data, &taken, "openvsx", Some("ab".into())).unwrap();
        assert_eq!(kept.themes.len(), 2);
        assert_eq!(list(&data), vec![kept.clone()]);
        assert_eq!(theme_labels(&data), ["Night Owl", "Day Owl"]);
        assert_eq!(theme(&data, "Night Owl").unwrap()["colors"]["editor.background"], "#011628");
        assert!(theme(&data, "Nobody").is_none());
        assert!(snippets(&data, "rust").contains_key("fn") && snippets(&data, "python").is_empty());
        // Taking it again replaces it; a broken theme file is not a theme.
        save(&data, &taken, "openvsx", None).unwrap();
        assert_eq!(list(&data).len(), 1);
        std::fs::write(root(&data).join(&kept.id).join(&kept.themes[0].file), "{oops").unwrap();
        assert!(theme(&data, "Night Owl").is_none());
        assert!(remove(&data, "../x").is_err());
        remove(&data, &kept.id).unwrap();
        assert!(list(&data).is_empty());
        let nothing = Extracted { themes: vec![], snippets: vec![], ..taken };
        assert!(save(&data, &nothing, "openvsx", None).is_err());
        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn extensions_of_other_editors_are_found_and_read_from_their_folders() {
        let home = std::env::temp_dir().join(format!("pado-vsix-home-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let folder = home.join(".cursor").join("extensions").join("night.owl-theme-2.1.0");
        let files = unzip(&owl()).unwrap();
        for (rel, bytes) in &files {
            let path = folder.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, bytes).unwrap();
        }
        let plain = home.join(".vscode").join("extensions").join("a.tool-1.0.0");
        std::fs::create_dir_all(&plain).unwrap();
        std::fs::write(plain.join("package.json"), r#"{"publisher": "a", "name": "tool", "main": "x.js"}"#).unwrap();
        let found = find_local(&home);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].editor, found[0].id.as_str(), found[0].name.as_str(), found[0].themes, found[0].snippets), ("cursor", "night.owl-theme", "Night Owl Pack", 3, 1));
        let taken = extract(&found[0].path).unwrap();
        assert_eq!(taken.themes.len(), 2);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn open_vsx_answers_become_listings() {
        let answer = json!({"extensions": [
            {"namespace": "sdras", "name": "night-owl", "displayName": "Night Owl", "version": "2.0.1", "downloadCount": 12, "verified": true, "files": {"download": "https://open-vsx.org/x.vsix", "sha256": "https://open-vsx.org/x.sha256"}},
            {"namespace": "no", "name": "file"},
        ]});
        let found = listings(&answer);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].id.as_str(), found[0].name.as_str(), found[0].verified, found[0].sha256.is_some()), ("sdras.night-owl", "Night Owl", true, true));
        assert_eq!(listings(&answer["extensions"][0]).len(), 1);
    }
}
