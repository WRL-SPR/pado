//! Pado's language-server client without a window (ROADMAP.md, "편집기 기본기"). It starts a
//! server for a folder, keeps it told of the text being edited, and asks it where a name is
//! defined, where it is used and what it is, what could go at the cursor and what a call's
//! arguments are; what the server finds wrong with a file comes back on its own. A shell polls
//! [`Client::poll`] between frames; nothing here blocks on the server once it has started, and
//! nothing knows a window.
//!
//! The server is a process of its own (that is how every language server is built), so it is
//! not counted in Pado's one process, and it is started only when a file of its language opens.
//!
//! Written from the Language Server Protocol specification. Messages are plain JSON; only the
//! handful Pado uses are given a shape here.
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// How a server is started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub program: String,
    pub args: Vec<String>,
    /// What the server calls the language of the files it is sent ("python", "typescript").
    pub language: String,
}

/// The server for a file, by its name, when one is there to start. `servers` is the folder Pado
/// installs servers into: each in a folder of its own (`servers/<id>`, pado-core's `lspinstall`),
/// or all npm ones together in `servers/node_modules` as earlier versions put them. Pado's own copy
/// comes first, then the PATH.
pub fn launch_for(path: &str, servers: &Path) -> Option<Launch> {
    let ext = path.rsplit('.').next()?.to_ascii_lowercase();
    let node = |id: &str, script: &[&str], args: &[&str], language: &str| {
        let file = [servers.join(id).join("node_modules"), servers.join("node_modules")].into_iter().map(|d| script.iter().fold(d, |p, s| p.join(s))).find(|f| f.is_file())?;
        Some(Launch { program: "node".into(), args: std::iter::once(file.to_string_lossy().into_owned()).chain(args.iter().map(|a| a.to_string())).collect(), language: language.into() })
    };
    let exe = |id: &str, inside: &[&str], program: &str, args: &[&str], language: &str| {
        let own = inside.iter().fold(servers.join(id), |p, s| p.join(s));
        let program = if own.is_file() { own } else { on_path(program)? };
        Some(Launch { program: program.to_string_lossy().into_owned(), args: args.iter().map(|a| a.to_string()).collect(), language: language.into() })
    };
    let clangd = ["--background-index", "--header-insertion=never"];
    match ext.as_str() {
        "py" | "pyi" => node("python", &["basedpyright", "langserver.index.js"], &["--stdio"], "python"),
        "ts" | "mts" | "cts" => node("typescript", &["typescript", "bin", "tsc"], &["--lsp", "--stdio"], "typescript"),
        "tsx" => node("typescript", &["typescript", "bin", "tsc"], &["--lsp", "--stdio"], "typescriptreact"),
        "js" | "mjs" | "cjs" => node("typescript", &["typescript", "bin", "tsc"], &["--lsp", "--stdio"], "javascript"),
        "jsx" => node("typescript", &["typescript", "bin", "tsc"], &["--lsp", "--stdio"], "javascriptreact"),
        "rs" => exe("rust", &["rust-analyzer.exe"], "rust-analyzer", &[], "rust"),
        "c" | "h" => exe("cpp", &["bin", "clangd.exe"], "clangd", &clangd, "c"),
        "cpp" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => exe("cpp", &["bin", "clangd.exe"], "clangd", &clangd, "cpp"),
        "go" => exe("go", &["gopls.exe"], "gopls", &[], "go"),
        "cs" => exe("csharp", &["csharp-ls.exe"], "csharp-ls", &[], "csharp"),
        _ => None,
    }
}

/// A program on the PATH, as Windows finds one (`.exe` added).
fn on_path(program: &str) -> Option<PathBuf> {
    let name = if cfg!(windows) { format!("{program}.exe") } else { program.to_string() };
    find_on(&std::env::var_os("PATH")?, &[name])
}

/// The first of `names` in the folders of `path` (a PATH). Only folders written out in full are
/// looked in: a `.` or a bare folder name would mean the folder Pado was started in, which may be
/// a project's, and a program there is not one the user chose.
fn find_on(path: &std::ffi::OsStr, names: &[String]) -> Option<PathBuf> {
    std::env::split_paths(path).filter(|d| d.is_absolute()).find_map(|d| names.iter().map(|n| d.join(n)).find(|p| p.is_file()))
}

/// A language server the user named in their own settings (`pado.lsp.servers` in Pado's
/// settings.json, never a file in a project): which files it is for and what starts it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UserServer {
    /// Extensions without the dot, in lower case.
    pub extensions: Vec<String>,
    /// Whole file names, in lower case (`dockerfile`).
    pub file_names: Vec<String>,
    /// A program's full path, or a name looked for on the PATH.
    pub command: String,
    pub args: Vec<String>,
    /// What the server calls the files' language; when not given, what Pado calls it.
    pub language_id: Option<String>,
}

/// The servers listed under `pado.lsp.servers` in the user's settings. One that names no
/// program, or no file it is for, is left out.
///
/// ```json
/// "pado.lsp.servers": [
///   { "extensions": ["lua"], "command": "lua-language-server", "args": [], "languageId": "lua" }
/// ]
/// ```
pub fn user_servers(settings: &Value) -> Vec<UserServer> {
    let strings = |v: &Value| v.as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>()).unwrap_or_default();
    let Some(list) = settings["pado.lsp.servers"].as_array() else { return vec![] };
    list.iter()
        .filter_map(|s| {
            let command = s["command"].as_str().map(str::trim).filter(|c| !c.is_empty())?.to_string();
            let extensions: Vec<String> = strings(&s["extensions"]).iter().map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase()).filter(|e| !e.is_empty()).collect();
            let file_names: Vec<String> = strings(&s["fileNames"]).iter().map(|n| n.trim().to_ascii_lowercase()).filter(|n| !n.is_empty()).collect();
            if extensions.is_empty() && file_names.is_empty() {
                return None;
            }
            let language_id = s["languageId"].as_str().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string);
            Some(UserServer { extensions, file_names, command, args: strings(&s["args"]), language_id })
        })
        .collect()
}

/// The program a user's server names, as a full path: the path itself when it is one, else the
/// name looked for in the folders of `path` (a PATH; `.exe`, `.cmd`, `.bat` added on Windows).
/// A path of any other kind (`./server`, `tools\server.exe`) would be read from the folder Pado
/// happens to be in, so it is refused.
pub fn resolve_command(command: &str, path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let given = Path::new(command);
    if given.is_absolute() {
        return given.is_file().then(|| given.to_path_buf());
    }
    if command.contains(['/', '\\', ':']) || command.starts_with('.') {
        return None;
    }
    let mut names = vec![];
    if cfg!(windows) {
        if given.extension().is_some() {
            names.push(command.to_string());
        }
        names.extend(["exe", "cmd", "bat"].iter().map(|e| format!("{command}.{e}")));
    } else {
        names.push(command.to_string());
    }
    find_on(path?, &names)
}

/// The server the user named for a file, when one is for it and its program is found
/// ([`resolve_command`]). `language` is what Pado calls the file's language, for a server that
/// doesn't say. The user's come before Pado's own ([`launch_for`]).
pub fn user_launch(path: &str, user: &[UserServer], language: Option<&str>) -> Option<Launch> {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_ascii_lowercase();
    let ext = name.rsplit_once('.').filter(|(stem, _)| !stem.is_empty()).map(|(_, e)| e.to_string());
    let server = user.iter().find(|s| s.file_names.contains(&name) || ext.as_ref().is_some_and(|e| s.extensions.contains(e)))?;
    let program = resolve_command(&server.command, std::env::var_os("PATH").as_deref())?;
    let language = server.language_id.clone().or_else(|| language.map(str::to_string)).or(ext).unwrap_or(name);
    Some(Launch { program: program.to_string_lossy().into_owned(), args: server.args.clone(), language })
}

/// One message as it goes over the wire: a length line, a blank line, the JSON.
pub fn frame(message: &Value) -> Vec<u8> {
    let body = message.to_string();
    format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
}

/// Reads one framed message; None when the stream ends or what comes isn't a message.
pub fn read_message(input: &mut impl BufRead) -> Option<Value> {
    let mut length = None;
    loop {
        let mut line = String::new();
        if input.read_line(&mut line).ok()? == 0 {
            return None;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse::<usize>().ok();
            }
        }
    }
    // A server that claims a body this big is not one to wait on.
    let length = length.filter(|n| *n <= 64 * 1024 * 1024)?;
    let mut body = vec![0; length];
    input.read_exact(&mut body).ok()?;
    serde_json::from_slice(&body).ok()
}

/// A path as the protocol names it: `file:///c%3A/folder/a%20b.rs`.
pub fn uri_of(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut out = String::from("file://");
    if !text.starts_with('/') {
        out.push('/');
    }
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'/' | b'-' | b'.' | b'_' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The path a `file:` address names; None for any other kind of address.
pub fn path_of(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() && let Some(v) = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()) {
            out.push(v);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let text = String::from_utf8(out).ok()?;
    // "/c:/folder" is "c:/folder" on Windows.
    let text = match text.as_bytes() {
        [b'/', drive, b':', ..] if drive.is_ascii_alphabetic() => text[1..].to_string(),
        _ => text,
    };
    Some(PathBuf::from(text))
}

/// Whether two paths name one file, as Windows sees it: the server may spell the drive or the
/// slashes differently from the shell.
pub fn same_file(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_lowercase();
    norm(a) == norm(b)
}

/// A place in a file. Columns count UTF-16 units, as the protocol does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub path: PathBuf,
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub end_col: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub end_col: u32,
    /// 1 error, 2 warning, 3 information, 4 hint.
    pub severity: u8,
    pub message: String,
}

/// What the server said it can do, of the things Pado asks for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Abilities {
    pub completion: bool,
    /// Typing one of these asks for completions (`.`, `::`).
    pub completion_triggers: Vec<String>,
    /// An item can be asked for its documentation and other edits once it is chosen.
    pub resolve: bool,
    pub signature: bool,
    /// Typing one of these asks what the call's arguments are (`(`, `,`); the second list only
    /// asks again while the help is up.
    pub signature_triggers: Vec<String>,
    pub signature_retriggers: Vec<String>,
}

pub fn abilities_of(capabilities: &Value) -> Abilities {
    let strings = |v: &Value| -> Vec<String> { v.as_array().map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect()).unwrap_or_default() };
    let completion = &capabilities["completionProvider"];
    let signature = &capabilities["signatureHelpProvider"];
    Abilities {
        completion: completion.is_object(),
        completion_triggers: strings(&completion["triggerCharacters"]),
        resolve: completion["resolveProvider"].as_bool().unwrap_or(false),
        signature: signature.is_object(),
        signature_triggers: strings(&signature["triggerCharacters"]),
        signature_retriggers: strings(&signature["retriggerCharacters"]),
    }
}

/// Text to put in place of a range. Columns count UTF-16 units.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    pub end_col: u32,
    pub text: String,
}

/// An edit, whichever of its two shapes: a range, or (for an editor that can choose) an
/// inserting range and a replacing one, of which the inserting one is taken.
fn text_edit_of(v: &Value, text: Option<&str>) -> Option<TextEdit> {
    let range = v.get("range").or(v.get("insert"))?;
    let (line, col, end_line, end_col) = range_of(range);
    Some(TextEdit { line, col, end_line, end_col, text: text.or(v["newText"].as_str())?.to_string() })
}

/// Documentation as a string or as marked-up content; Markdown and plain text both come as written.
fn doc_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Object(_) => v["value"].as_str().unwrap_or_default().to_string(),
        _ => String::new(),
    }
    .trim()
    .to_string()
}

/// One thing the server offers to put at the cursor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionItem {
    pub label: String,
    /// The protocol's kind: 2 method, 3 function, 6 variable, 7 class, 15 snippet, …; 0 unknown.
    pub kind: u8,
    /// A short word about it (its type, or where it comes from).
    pub detail: String,
    /// Its documentation, often Markdown; empty until it is resolved, for some servers.
    pub doc: String,
    /// The text typed so far is matched against this.
    pub filter: String,
    /// The server's order among items that match equally well.
    pub sort: String,
    /// What goes in: the edit's text, else the text to insert, else the label.
    pub insert: String,
    /// `insert` is in the snippet syntax (`$1`, `${2:x}`).
    pub snippet: bool,
    /// Where `insert` goes; None means over the word before the cursor.
    pub edit: Option<TextEdit>,
    /// Other edits made with it, elsewhere in the file (an import at the top).
    pub more: Vec<TextEdit>,
    pub preselect: bool,
    /// The item as it came, which is what the server is sent back to resolve it.
    pub raw: Value,
}

/// One item, with the list's defaults for what it leaves out.
pub fn item_of(v: &Value, defaults: &Value) -> CompletionItem {
    let label = v["label"].as_str().unwrap_or_default().to_string();
    let format = v["insertTextFormat"].as_u64().or(defaults["insertTextFormat"].as_u64());
    let edit = match v.get("textEdit") {
        Some(e) => text_edit_of(e, None),
        None => defaults.get("editRange").and_then(|range| {
            let text = v["textEditText"].as_str().or(v["insertText"].as_str()).unwrap_or(&label);
            // The default is a range, or an inserting and a replacing one.
            if range.get("start").is_some() { text_edit_of(&json!({ "range": range }), Some(text)) } else { text_edit_of(range, Some(text)) }
        }),
    };
    let insert = edit.as_ref().map(|e| e.text.clone()).or(v["insertText"].as_str().map(String::from)).unwrap_or_else(|| label.clone());
    let detail = v["detail"].as_str().or(v["labelDetails"]["description"].as_str()).unwrap_or_default().trim().to_string();
    CompletionItem {
        kind: v["kind"].as_u64().unwrap_or(0).min(255) as u8,
        detail,
        doc: doc_text(&v["documentation"]),
        filter: v["filterText"].as_str().unwrap_or(&label).to_string(),
        sort: v["sortText"].as_str().unwrap_or(&label).to_string(),
        insert,
        snippet: format == Some(2),
        edit,
        more: v["additionalTextEdits"].as_array().map(|a| a.iter().filter_map(|e| text_edit_of(e, None)).collect()).unwrap_or_default(),
        preselect: v["preselect"].as_bool().unwrap_or(false),
        raw: v.clone(),
        label,
    }
}

/// An answer to "what could go here": whether it is incomplete (typing on must ask again), and
/// its items. The answer is a list, or an object with the list and its defaults.
pub fn completion_of(result: &Value) -> (bool, Vec<CompletionItem>) {
    match result {
        Value::Array(items) => (false, items.iter().map(|i| item_of(i, &Value::Null)).collect()),
        Value::Object(_) => {
            let defaults = &result["itemDefaults"];
            let items = result["items"].as_array().map(|a| a.iter().map(|i| item_of(i, defaults)).collect()).unwrap_or_default();
            (result["isIncomplete"].as_bool().unwrap_or(false), items)
        }
        _ => (false, vec![]),
    }
}

/// One way a function can be called: its label, the places of its arguments in the label (in
/// chars), and which one the cursor is at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    pub label: String,
    pub doc: String,
    pub params: Vec<std::ops::Range<usize>>,
    pub active: Option<usize>,
}

/// An answer to "what are this call's arguments": its signatures, and the one being typed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignatureHelp {
    pub signatures: Vec<Signature>,
    pub active: usize,
}

/// None when the cursor is in no call the server knows of.
pub fn signature_help_of(result: &Value) -> Option<SignatureHelp> {
    let list = result["signatures"].as_array().filter(|a| !a.is_empty())?;
    let active_param = result["activeParameter"].as_u64();
    let signatures = list
        .iter()
        .map(|s| {
            let label = s["label"].as_str().unwrap_or_default().to_string();
            // An argument's label is a piece of the signature's label, or where it is in UTF-16 units.
            let params = s["parameters"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|p| match &p["label"] {
                            Value::String(name) => {
                                let at = label.find(name.as_str())?;
                                let from = label[..at].chars().count();
                                Some(from..from + name.chars().count())
                            }
                            Value::Array(two) => {
                                let n = |i: usize| two.get(i).and_then(Value::as_u64).map(|u| char_col(&label, u as u32));
                                Some(n(0)?..n(1)?)
                            }
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            let active = s["activeParameter"].as_u64().or(active_param).map(|a| a as usize);
            Signature { doc: doc_text(&s["documentation"]), params, active, label }
        })
        .collect::<Vec<_>>();
    let active = (result["activeSignature"].as_u64().unwrap_or(0) as usize).min(signatures.len() - 1);
    Some(SignatureHelp { signatures, active })
}

/// Why completions are asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// Asked for (Ctrl+Space), or typed a word.
    Invoked,
    /// A character the server named was typed.
    Char(String),
    /// The last list was incomplete and typing went on.
    Incomplete,
}

/// What comes back from the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Definition { id: u64, places: Vec<Place> },
    References { id: u64, places: Vec<Place> },
    /// What a name is: its type and what its documentation says. Empty when the server has nothing.
    Hover { id: u64, text: String },
    /// What could go at the cursor.
    Completion { id: u64, incomplete: bool, items: Vec<CompletionItem> },
    /// An item asked about again, with its documentation and other edits filled in.
    Resolved { id: u64, item: CompletionItem },
    /// The call the cursor is in; None when it is in none.
    Signature { id: u64, help: Option<SignatureHelp> },
    /// Everything the server finds wrong with a file now; it replaces what was said before.
    Diagnostics { path: PathBuf, items: Vec<Diagnostic> },
    /// A request the server couldn't answer.
    Failed { id: u64, message: String },
    /// The server is gone.
    Exited,
}

fn range_of(v: &Value) -> (u32, u32, u32, u32) {
    let n = |a: &str, b: &str| v[a][b].as_u64().unwrap_or(0) as u32;
    (n("start", "line"), n("start", "character"), n("end", "line"), n("end", "character"))
}

/// The places in an answer to "where is this defined" or "where is this used": one location, a
/// list of them, or a list of links (which name the target in their own words).
pub fn places_of(result: &Value) -> Vec<Place> {
    let one = |v: &Value| {
        let (uri, range) = match v.get("targetUri") {
            Some(uri) => (uri, v.get("targetSelectionRange").or(v.get("targetRange"))?),
            None => (v.get("uri")?, v.get("range")?),
        };
        let (line, col, end_line, end_col) = range_of(range);
        Some(Place { path: path_of(uri.as_str()?)?, line, col, end_line, end_col })
    };
    match result {
        Value::Array(list) => list.iter().filter_map(one).collect(),
        Value::Object(_) => one(result).into_iter().collect(),
        _ => vec![],
    }
}

/// The text of a hover answer, whichever of its shapes the server chose.
pub fn hover_text(result: &Value) -> String {
    fn of(v: &Value) -> String {
        match v {
            Value::String(s) => s.clone(),
            Value::Array(list) => list.iter().map(of).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n\n"),
            Value::Object(_) => v["value"].as_str().unwrap_or_default().to_string(),
            _ => String::new(),
        }
    }
    of(&result["contents"]).trim().to_string()
}

pub fn diagnostics_of(params: &Value) -> Option<(PathBuf, Vec<Diagnostic>)> {
    let path = path_of(params["uri"].as_str()?)?;
    let items = params["diagnostics"]
        .as_array()?
        .iter()
        .map(|d| {
            let (line, col, end_line, end_col) = range_of(&d["range"]);
            Diagnostic { line, col, end_line, end_col, severity: d["severity"].as_u64().unwrap_or(1) as u8, message: d["message"].as_str().unwrap_or_default().to_string() }
        })
        .collect();
    Some((path, items))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    Definition,
    References,
    Hover,
    Completion,
    Resolve,
    Signature,
}

/// A running server and the conversation with it.
pub struct Client {
    /// None for a server that is not a process of its own (`fake`).
    child: Option<Child>,
    stdin: Box<dyn Write + Send>,
    incoming: Receiver<Value>,
    next: u64,
    asked: HashMap<u64, Asked>,
    /// The version of each open file, which goes up with every change the server is told of.
    versions: HashMap<PathBuf, i64>,
    language: String,
    abilities: Abilities,
    exited: bool,
}

impl Client {
    /// Starts the server for the folder `root` and waits, up to `timeout`, for it to say what it
    /// can do. The server's own error output is dropped.
    pub fn start(launch: &Launch, root: &Path, timeout: Duration) -> Result<Client, String> {
        let mut command = Command::new(&launch.program);
        command.args(&launch.args).current_dir(root).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // No console window flashing up behind the editor.
            command.creation_flags(0x0800_0000);
            // A server installed as a .cmd shim runs in cmd.exe, which would otherwise take a
            // node.cmd from the opened folder before PATH's (pado-core proc::NO_CWD_LOOKUP).
            command.env("NoDefaultCurrentDirectoryInExePath", "1");
        }
        let mut child = command.spawn().map_err(|e| format!("언어 서버를 시작하지 못했어요 ({}): {e}", launch.program))?;
        let stdin = child.stdin.take().ok_or("언어 서버에 쓸 수 없어요")?;
        let stdout = child.stdout.take().ok_or("언어 서버에서 읽을 수 없어요")?;
        Client::connect(Some(child), Box::new(stdin), stdout, launch.language.clone(), root, timeout)
    }

    /// Talks to a server that reads `output` and writes `input`, a stand-in in this process
    /// (`fake`); otherwise as [`Client::start`].
    pub fn over(input: impl Read + Send + 'static, output: impl Write + Send + 'static, language: &str, root: &Path, timeout: Duration) -> Result<Client, String> {
        Client::connect(None, Box::new(output), input, language.to_string(), root, timeout)
    }

    fn connect(child: Option<Child>, stdin: Box<dyn Write + Send>, stdout: impl Read + Send + 'static, language: String, root: &Path, timeout: Duration) -> Result<Client, String> {
        let (send, incoming) = channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            while let Some(message) = read_message(&mut reader) {
                if send.send(message).is_err() {
                    break;
                }
            }
        });
        let mut client = Client { child, stdin, incoming, next: 1, asked: HashMap::new(), versions: HashMap::new(), language, abilities: Abilities::default(), exited: false };
        let id = client.next_id();
        let root_uri = uri_of(root);
        client.send(&json!({
            "jsonrpc": "2.0", "id": id, "method": "initialize",
            "params": {
                "processId": std::process::id(),
                "rootUri": root_uri,
                "workspaceFolders": [{ "uri": root_uri, "name": root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }],
                "capabilities": {
                    "general": { "positionEncodings": ["utf-16"] },
                    "textDocument": {
                        "synchronization": { "didSave": true },
                        "definition": { "linkSupport": true },
                        "references": {},
                        "hover": { "contentFormat": ["plaintext", "markdown"] },
                        "completion": {
                            "completionItem": {
                                "snippetSupport": true,
                                "documentationFormat": ["markdown", "plaintext"],
                                "preselectSupport": true,
                                "labelDetailsSupport": true,
                                "resolveSupport": { "properties": ["documentation", "detail", "additionalTextEdits"] }
                            },
                            "contextSupport": true,
                            "completionList": { "itemDefaults": ["editRange", "insertTextFormat"] }
                        },
                        "signatureHelp": {
                            "signatureInformation": { "documentationFormat": ["markdown", "plaintext"], "parameterInformation": { "labelOffsetSupport": true }, "activeParameterSupport": true },
                            "contextSupport": true
                        },
                        "publishDiagnostics": {}
                    },
                    "workspace": { "workspaceFolders": true, "configuration": true }
                }
            }
        }))?;
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.checked_duration_since(Instant::now()).ok_or("언어 서버가 제때 답하지 않았어요")?;
            let message = client.incoming.recv_timeout(left).map_err(|_| "언어 서버가 제때 답하지 않았어요".to_string())?;
            if message["id"].as_u64() == Some(id) && message.get("method").is_none() {
                if let Some(error) = message.get("error") {
                    return Err(format!("언어 서버가 시작을 거절했어요: {}", error["message"].as_str().unwrap_or("?")));
                }
                client.abilities = abilities_of(&message["result"]["capabilities"]);
                break;
            }
            client.answer(&message);
        }
        client.send(&json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }))?;
        Ok(client)
    }

    fn next_id(&mut self) -> u64 {
        self.next += 1;
        self.next - 1
    }

    fn send(&mut self, message: &Value) -> Result<(), String> {
        self.stdin.write_all(&frame(message)).and_then(|_| self.stdin.flush()).map_err(|e| {
            self.exited = true;
            format!("언어 서버에 보내지 못했어요: {e}")
        })
    }

    /// A server asks things too (its settings, leave to report progress). It gets an empty yes,
    /// or it would wait for good.
    fn answer(&mut self, message: &Value) {
        let (Some(id), Some(method)) = (message.get("id"), message["method"].as_str()) else { return };
        let result = match method {
            // One answer per section asked for; null means "your default". The Python server's
            // default flags every type it can't fully work out, which buries the real mistakes,
            // so it is asked for its ordinary level.
            "workspace/configuration" => Value::Array(
                message["params"]["items"]
                    .as_array()
                    .map(|items| items.iter().map(|item| if item["section"].as_str().is_some_and(|s| s.ends_with(".analysis")) { json!({ "typeCheckingMode": "standard" }) } else { Value::Null }).collect())
                    .unwrap_or_default(),
            ),
            _ => Value::Null,
        };
        let _ = self.send(&json!({ "jsonrpc": "2.0", "id": id, "result": result }));
    }

    /// Tells the server a file is open, with its text.
    pub fn open(&mut self, path: &Path, text: &str) {
        self.versions.insert(path.to_path_buf(), 1);
        let _ = self.send(&json!({
            "jsonrpc": "2.0", "method": "textDocument/didOpen",
            "params": { "textDocument": { "uri": uri_of(path), "languageId": self.language, "version": 1, "text": text } }
        }));
    }

    /// Tells the server how an open file reads now. The whole text is sent; servers take that
    /// whatever else they support, and a file an editor holds is small next to what they index.
    pub fn change(&mut self, path: &Path, text: &str) {
        let Some(version) = self.versions.get_mut(path) else { return self.open(path, text) };
        *version += 1;
        let version = *version;
        let _ = self.send(&json!({
            "jsonrpc": "2.0", "method": "textDocument/didChange",
            "params": { "textDocument": { "uri": uri_of(path), "version": version }, "contentChanges": [{ "text": text }] }
        }));
    }

    pub fn close(&mut self, path: &Path) {
        if self.versions.remove(path).is_some() {
            let _ = self.send(&json!({ "jsonrpc": "2.0", "method": "textDocument/didClose", "params": { "textDocument": { "uri": uri_of(path) } } }));
        }
    }

    fn ask(&mut self, what: Asked, method: &str, path: &Path, line: u32, col: u32, extra: Value) -> u64 {
        let id = self.next_id();
        let mut params = json!({ "textDocument": { "uri": uri_of(path) }, "position": { "line": line, "character": col } });
        if let (Some(p), Some(e)) = (params.as_object_mut(), extra.as_object()) {
            p.extend(e.clone());
        }
        if self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })).is_ok() {
            self.asked.insert(id, what);
        }
        id
    }

    /// Asks where the name at a place is defined; the answer comes through [`Client::poll`] with this id.
    pub fn definition(&mut self, path: &Path, line: u32, col: u32) -> u64 {
        self.ask(Asked::Definition, "textDocument/definition", path, line, col, Value::Null)
    }

    /// Asks where the name at a place is used, its definition included.
    pub fn references(&mut self, path: &Path, line: u32, col: u32) -> u64 {
        self.ask(Asked::References, "textDocument/references", path, line, col, json!({ "context": { "includeDeclaration": true } }))
    }

    /// Asks what the name at a place is.
    pub fn hover(&mut self, path: &Path, line: u32, col: u32) -> u64 {
        self.ask(Asked::Hover, "textDocument/hover", path, line, col, Value::Null)
    }

    /// What the server said it can do.
    pub fn abilities(&self) -> &Abilities {
        &self.abilities
    }

    /// Asks what could go at a place.
    pub fn completion(&mut self, path: &Path, line: u32, col: u32, trigger: &Trigger) -> u64 {
        let context = match trigger {
            Trigger::Invoked => json!({ "triggerKind": 1 }),
            Trigger::Char(c) => json!({ "triggerKind": 2, "triggerCharacter": c }),
            Trigger::Incomplete => json!({ "triggerKind": 3 }),
        };
        self.ask(Asked::Completion, "textDocument/completion", path, line, col, json!({ "context": context }))
    }

    /// Asks for the rest of an item: its documentation, and edits it makes elsewhere.
    pub fn resolve(&mut self, item: &CompletionItem) -> u64 {
        let id = self.next_id();
        if self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": "completionItem/resolve", "params": item.raw })).is_ok() {
            self.asked.insert(id, Asked::Resolve);
        }
        id
    }

    /// Asks what the arguments are of the call the place is in. `retrigger` when the help is
    /// already up and the cursor moved in it.
    pub fn signature_help(&mut self, path: &Path, line: u32, col: u32, typed: Option<&str>, retrigger: bool) -> u64 {
        let mut context = json!({ "triggerKind": if typed.is_some() { 2 } else { 1 }, "isRetrigger": retrigger });
        if let Some(c) = typed {
            context["triggerCharacter"] = json!(c);
        }
        self.ask(Asked::Signature, "textDocument/signatureHelp", path, line, col, json!({ "context": context }))
    }

    fn event(&mut self, message: Value) -> Option<Event> {
        if message.get("method").is_some() {
            if message.get("id").is_some() {
                self.answer(&message);
                return None;
            }
            return match message["method"].as_str() {
                Some("textDocument/publishDiagnostics") => diagnostics_of(&message["params"]).map(|(path, items)| Event::Diagnostics { path, items }),
                _ => None,
            };
        }
        let id = message["id"].as_u64()?;
        let what = self.asked.remove(&id)?;
        if let Some(error) = message.get("error") {
            return Some(Event::Failed { id, message: error["message"].as_str().unwrap_or("?").to_string() });
        }
        let result = &message["result"];
        Some(match what {
            Asked::Definition => Event::Definition { id, places: places_of(result) },
            Asked::References => Event::References { id, places: places_of(result) },
            Asked::Hover => Event::Hover { id, text: hover_text(result) },
            Asked::Completion => {
                let (incomplete, items) = completion_of(result);
                Event::Completion { id, incomplete, items }
            }
            Asked::Resolve => Event::Resolved { id, item: item_of(result, &Value::Null) },
            Asked::Signature => Event::Signature { id, help: signature_help_of(result) },
        })
    }

    /// What the server has said since the last call. Never waits.
    pub fn poll(&mut self) -> Vec<Event> {
        let mut out = vec![];
        loop {
            match self.incoming.try_recv() {
                Ok(message) => out.extend(self.event(message)),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if !self.exited {
                        self.exited = true;
                        out.push(Event::Exited);
                    }
                    break;
                }
            }
        }
        out
    }

    /// Waits up to `timeout` for the first event `wanted` picks; the others seen meanwhile are
    /// dropped. For tests and for a caller that has nothing else to do.
    pub fn wait<T>(&mut self, timeout: Duration, mut wanted: impl FnMut(&Event) -> Option<T>) -> Option<T> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.checked_duration_since(Instant::now())?;
            let message = self.incoming.recv_timeout(left).ok()?;
            if let Some(found) = self.event(message).as_ref().and_then(&mut wanted) {
                return Some(found);
            }
        }
    }
}

impl Drop for Client {
    /// Asks the server to leave, and makes sure it has: no server outlives the editor.
    fn drop(&mut self) {
        let id = self.next_id();
        let _ = self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": "shutdown" }));
        let _ = self.send(&json!({ "jsonrpc": "2.0", "method": "exit" }));
        let Some(child) = self.child.as_mut() else { return };
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            if matches!(child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// A server in this process that answers from a script, for tests of what is done with its
/// answers: `answer` is given each request's method and params and returns the result. It
/// says it can complete (after `.`), resolve, and help with arguments (after `(` and `,`),
/// unless `abilities` says otherwise.
pub mod fake {
    use super::*;

    pub fn abilities() -> Value {
        json!({
            "completionProvider": { "triggerCharacters": ["."], "resolveProvider": true },
            "signatureHelpProvider": { "triggerCharacters": ["(", ","], "retriggerCharacters": [")"] }
        })
    }

    pub fn client(abilities: Value, mut answer: impl FnMut(&str, &Value) -> Value + Send + 'static) -> Client {
        let (from_editor, to_server) = std::io::pipe().expect("a pipe");
        let (from_server, to_editor) = std::io::pipe().expect("a pipe");
        std::thread::spawn(move || {
            let (mut input, mut output) = (BufReader::new(from_editor), to_editor);
            while let Some(message) = read_message(&mut input) {
                let method = message["method"].as_str().unwrap_or_default().to_string();
                let result = match method.as_str() {
                    "initialize" => json!({ "capabilities": abilities }),
                    "shutdown" | "exit" => Value::Null,
                    _ => answer(&method, &message["params"]),
                };
                if let Some(id) = message.get("id") {
                    if output.write_all(&frame(&json!({ "jsonrpc": "2.0", "id": id, "result": result }))).is_err() {
                        break;
                    }
                }
                if method == "exit" {
                    break;
                }
            }
        });
        Client::over(from_server, to_server, "rust", Path::new("."), Duration::from_secs(10)).expect("the stand-in server starts")
    }
}

/// A column in chars as the protocol counts it (UTF-16 units), for a line's text.
pub fn utf16_col(line: &str, char_col: usize) -> u32 {
    line.chars().take(char_col).map(|c| c.len_utf16() as u32).sum()
}

/// A column in UTF-16 units as chars, for a line's text.
pub fn char_col(line: &str, utf16: u32) -> usize {
    let mut seen = 0;
    line.chars().take_while(|c| { let before = seen; seen += c.len_utf16() as u32; before < utf16 }).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_framed_and_read_back() {
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "x", "params": { "글": "한글" } });
        let mut wire = frame(&message);
        // The length counts bytes, not chars.
        assert!(String::from_utf8_lossy(&wire).starts_with(&format!("Content-Length: {}\r\n\r\n", message.to_string().len())));
        wire.extend(b"content-length: 2\r\nContent-Type: x\r\n\r\n{}");
        let mut input = std::io::Cursor::new(wire);
        assert_eq!(read_message(&mut input), Some(message));
        assert_eq!(read_message(&mut input), Some(json!({})));
        assert_eq!(read_message(&mut input), None);
        // No length, or a body that isn't JSON: not a message.
        assert_eq!(read_message(&mut std::io::Cursor::new(b"X: 1\r\n\r\n{}".to_vec())), None);
        assert_eq!(read_message(&mut std::io::Cursor::new(b"Content-Length: 3\r\n\r\nabc".to_vec())), None);
    }

    #[test]
    fn paths_and_addresses_go_both_ways() {
        let path = Path::new(r"C:\Users\me\내 폴더\a b.rs");
        let uri = uri_of(path);
        assert!(uri.starts_with("file:///C%3A/Users/me/") && uri.ends_with("/a%20b.rs"), "{uri}");
        assert!(same_file(&path_of(&uri).unwrap(), path));
        // As servers spell it.
        assert!(same_file(&path_of("file:///c%3A/Users/me/x.py").unwrap(), Path::new("C:/Users/me/x.py")));
        assert_eq!(path_of("file:///home/me/x.py"), Some(PathBuf::from("/home/me/x.py")));
        assert_eq!(path_of("untitled:1"), None);
        assert!(!same_file(Path::new("C:/a/x.py"), Path::new("C:/a/y.py")));
    }

    #[test]
    fn answers_are_read_whichever_shape_the_server_chose() {
        let location = json!({ "uri": "file:///c%3A/p/calc.py", "range": { "start": { "line": 3, "character": 4 }, "end": { "line": 3, "character": 7 } } });
        let want = Place { path: PathBuf::from("c:/p/calc.py"), line: 3, col: 4, end_line: 3, end_col: 7 };
        assert_eq!(places_of(&location), [want.clone()]);
        assert_eq!(places_of(&json!([location])), [want.clone()]);
        let link = json!([{ "targetUri": "file:///c%3A/p/calc.py", "targetRange": { "start": { "line": 3, "character": 0 }, "end": { "line": 5, "character": 0 } }, "targetSelectionRange": { "start": { "line": 3, "character": 4 }, "end": { "line": 3, "character": 7 } } }]);
        assert_eq!(places_of(&link), [want]);
        assert!(places_of(&Value::Null).is_empty());
        assert_eq!(hover_text(&json!({ "contents": { "kind": "markdown", "value": "def add(a, b)\n" } })), "def add(a, b)");
        assert_eq!(hover_text(&json!({ "contents": ["x", { "language": "py", "value": "y" }] })), "x\n\ny");
        assert_eq!(hover_text(&Value::Null), "");
        let (path, items) = diagnostics_of(&json!({ "uri": "file:///c%3A/p/a.py", "diagnostics": [{ "range": { "start": { "line": 1, "character": 2 }, "end": { "line": 1, "character": 5 } }, "severity": 2, "message": "안 쓰는 이름" }] })).unwrap();
        assert_eq!((path, items.len(), items[0].severity, items[0].message.as_str()), (PathBuf::from("c:/p/a.py"), 1, 2, "안 쓰는 이름"));
    }

    #[test]
    fn completion_answers_are_read_whichever_shape_the_server_chose() {
        // A bare list: the label is everything.
        let (incomplete, items) = completion_of(&json!([{ "label": "len" }]));
        assert!(!incomplete);
        assert_eq!((items[0].insert.as_str(), items[0].filter.as_str(), items[0].edit.is_none(), items[0].snippet), ("len", "len", true, false));
        // A list with defaults: the range and the format come from them.
        let list = json!({
            "isIncomplete": true,
            "itemDefaults": { "editRange": { "insert": { "start": { "line": 2, "character": 4 }, "end": { "line": 2, "character": 6 } }, "replace": { "start": { "line": 2, "character": 4 }, "end": { "line": 2, "character": 9 } } }, "insertTextFormat": 2 },
            "items": [
                { "label": "push", "kind": 2, "labelDetails": { "description": "Vec<T>" }, "insertText": "push(${1:value})", "sortText": "0001", "documentation": { "kind": "markdown", "value": "Appends.\n" } },
                { "label": "HashMap", "kind": 22, "insertTextFormat": 1, "textEdit": { "range": { "start": { "line": 2, "character": 4 }, "end": { "line": 2, "character": 6 } }, "newText": "HashMap" },
                  "additionalTextEdits": [{ "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 0 } }, "newText": "use std::collections::HashMap;\n" }] }
            ]
        });
        let (incomplete, items) = completion_of(&list);
        assert!(incomplete);
        let push = &items[0];
        assert_eq!((push.kind, push.detail.as_str(), push.doc.as_str(), push.sort.as_str(), push.snippet), (2, "Vec<T>", "Appends.", "0001", true));
        assert_eq!(push.edit, Some(TextEdit { line: 2, col: 4, end_line: 2, end_col: 6, text: "push(${1:value})".into() }));
        let map = &items[1];
        assert!(!map.snippet);
        assert_eq!(map.more, [TextEdit { line: 0, col: 0, end_line: 0, end_col: 0, text: "use std::collections::HashMap;\n".into() }]);
        assert_eq!(completion_of(&Value::Null), (false, vec![]));
    }

    #[test]
    fn signature_help_marks_the_argument_being_typed() {
        let help = signature_help_of(&json!({
            "signatures": [{ "label": "fn add(a: i32, b: i32) -> i32", "parameters": [{ "label": "a: i32" }, { "label": [15, 21] }], "documentation": "Adds." }],
            "activeSignature": 0, "activeParameter": 1
        }))
        .unwrap();
        let s = &help.signatures[help.active];
        assert_eq!(s.params, [7..13, 15..21]);
        assert_eq!((s.active, s.doc.as_str()), (Some(1), "Adds."));
        assert_eq!(&s.label[s.params[1].clone()], "b: i32");
        assert_eq!(signature_help_of(&Value::Null), None);
        assert_eq!(signature_help_of(&json!({ "signatures": [] })), None);
    }

    /// A server in this process, talked to as any other: the abilities it names are kept, and
    /// each of the new requests gets its answer by its id.
    #[test]
    fn a_stand_in_server_completes_resolves_and_helps_with_arguments() {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
        let log = seen.clone();
        let mut client = fake::client(fake::abilities(), move |method, params| {
            log.lock().unwrap().push((method.to_string(), params.clone()));
            match method {
                "textDocument/completion" => json!({ "isIncomplete": params["context"]["triggerKind"] == 1, "items": [{ "label": "len", "kind": 2, "data": 7 }] }),
                "completionItem/resolve" => json!({ "label": params["label"], "kind": 2, "documentation": "How many.", "data": params["data"] }),
                "textDocument/signatureHelp" => json!({ "signatures": [{ "label": "f(x)", "parameters": [{ "label": "x" }] }], "activeParameter": 0 }),
                _ => Value::Null,
            }
        });
        assert_eq!(client.abilities().completion_triggers, ["."]);
        assert!(client.abilities().resolve && client.abilities().signature);
        assert_eq!(client.abilities().signature_triggers, ["(", ","]);
        let path = Path::new("C:/p/a.rs");
        client.open(path, "fn main() { v. }");
        let id = client.completion(path, 0, 14, &Trigger::Char(".".into()));
        let items = client.wait(Duration::from_secs(5), |e| match e {
            Event::Completion { id: got, incomplete: false, items } if *got == id => Some(items.clone()),
            _ => None,
        });
        let item = items.expect("a list").remove(0);
        assert_eq!(item.label, "len");
        let id = client.resolve(&item);
        let resolved = client.wait(Duration::from_secs(5), |e| match e {
            Event::Resolved { id: got, item } if *got == id => Some(item.clone()),
            _ => None,
        });
        assert_eq!(resolved.map(|i| (i.doc, i.raw["data"].clone())), Some(("How many.".into(), json!(7))));
        let id = client.signature_help(path, 0, 2, Some("("), false);
        let help = client.wait(Duration::from_secs(5), |e| match e {
            Event::Signature { id: got, help } if *got == id => Some(help.clone()),
            _ => None,
        });
        assert_eq!(help.flatten().map(|h| h.signatures[0].params.clone()), Some(vec![2..3]));
        let log = seen.lock().unwrap();
        let asked = log.iter().find(|(m, _)| m == "textDocument/completion").unwrap();
        assert_eq!(asked.1["context"], json!({ "triggerKind": 2, "triggerCharacter": "." }));
        assert_eq!(asked.1["position"], json!({ "line": 0, "character": 14 }));
    }

    #[test]
    fn columns_are_counted_the_protocols_way() {
        let line = "a😀한b";
        assert_eq!((utf16_col(line, 0), utf16_col(line, 2), utf16_col(line, 3), utf16_col(line, 99)), (0, 3, 4, 5));
        assert_eq!((char_col(line, 0), char_col(line, 3), char_col(line, 4), char_col(line, 99)), (0, 2, 3, 4));
    }

    #[test]
    fn a_server_is_picked_by_the_files_name() {
        let none = Path::new("C:/nowhere");
        // Not installed: nothing to start.
        assert!(launch_for("a.py", none).is_none() && launch_for("notes.md", none).is_none());
        // Pado's own copies, each in its folder, come before the PATH.
        let servers = std::env::temp_dir().join(format!("pado-lsp-servers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&servers);
        for file in ["rust/rust-analyzer.exe", "cpp/bin/clangd.exe", "python/node_modules/basedpyright/langserver.index.js"] {
            std::fs::create_dir_all(servers.join(file).parent().unwrap()).unwrap();
            std::fs::write(servers.join(file), b"").unwrap();
        }
        let rust = launch_for("a.rs", &servers).unwrap();
        // Paths compared as paths: the folder is joined with `\`, the names above with `/`.
        assert_eq!((rust.language.as_str(), PathBuf::from(&rust.program)), ("rust", servers.join("rust").join("rust-analyzer.exe")));
        let cpp = launch_for("a.HPP", &servers).unwrap();
        assert_eq!((cpp.language.as_str(), PathBuf::from(&cpp.program)), ("cpp", servers.join("cpp").join("bin").join("clangd.exe")));
        let python = launch_for("a.py", &servers).unwrap();
        assert_eq!((python.program.as_str(), PathBuf::from(&python.args[0])), ("node", ["python", "node_modules", "basedpyright", "langserver.index.js"].iter().fold(servers.clone(), |p, s| p.join(s))));
        let _ = std::fs::remove_dir_all(&servers);
    }

    #[test]
    fn a_users_own_server_is_read_from_their_settings() {
        let settings = json!({ "pado.lsp.servers": [
            { "extensions": [".LUA", "luau"], "command": "lua-language-server", "args": ["--stdio"], "languageId": "lua" },
            { "fileNames": ["Dockerfile"], "command": "C:/tools/docker-langserver.exe" },
            { "extensions": ["x"] },
            { "command": "nothing-for-it" },
            "not a server"
        ]});
        let all = user_servers(&settings);
        assert_eq!(all.len(), 2, "{all:?}");
        assert_eq!((all[0].extensions.clone(), all[0].args.clone(), all[0].language_id.as_deref()), (vec!["lua".to_string(), "luau".to_string()], vec!["--stdio".to_string()], Some("lua")));
        assert_eq!((all[1].file_names.clone(), all[1].language_id.clone()), (vec!["dockerfile".to_string()], None));
        assert!(user_servers(&json!({})).is_empty() && user_servers(&json!({ "pado.lsp.servers": "lua" })).is_empty());
    }

    #[test]
    fn a_users_server_program_is_a_full_path_or_found_on_the_path_never_in_the_folder_pado_is_in() {
        let base = std::env::temp_dir().join(format!("pado-lsp-user-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let (tools, here) = (base.join("tools"), base.join("project"));
        for dir in [&tools, &here.join("bin")] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let exe = if cfg!(windows) { "myls.exe" } else { "myls" };
        std::fs::write(tools.join(exe), b"").unwrap();
        std::fs::write(here.join(exe), b"").unwrap();
        std::fs::write(here.join("bin").join(exe), b"").unwrap();
        let path = std::env::join_paths([tools.clone()]).unwrap();
        // A name is looked for on the PATH, with the extension Windows adds.
        assert_eq!(resolve_command("myls", Some(&path)), Some(tools.join(exe)));
        // A full path is taken as it is, when there is a program there.
        assert_eq!(resolve_command(&tools.join(exe).to_string_lossy(), None), Some(tools.join(exe)));
        assert_eq!(resolve_command(&tools.join("gone.exe").to_string_lossy(), None), None);
        // A path from where Pado is (a project's folder) is never taken, though a program is there.
        for relative in ["./myls", ".\\myls.exe", "bin/myls", "bin\\myls.exe", "..\\project\\myls.exe", "C:myls.exe"] {
            assert_eq!(resolve_command(relative, Some(&path)), None, "{relative}");
        }
        // Nor does the PATH reach the current folder through a `.` or a bare folder name.
        let sneaky = std::env::join_paths([PathBuf::from("."), PathBuf::from("bin"), PathBuf::from("")]).unwrap();
        assert_eq!(resolve_command("myls", Some(&sneaky)), None);
        assert_eq!(resolve_command("myls", None), None);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_users_server_is_picked_by_extension_or_whole_name_and_says_the_language() {
        let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let user = user_servers(&json!({ "pado.lsp.servers": [
            { "extensions": ["lua"], "command": exe, "args": ["--stdio"] },
            { "fileNames": ["dockerfile"], "command": exe, "languageId": "dockerfile" },
            { "extensions": ["py"], "command": exe, "languageId": "python" },
            { "extensions": ["zig"], "command": "./zls" }
        ]}));
        let lua = user_launch("C:\\p\\init.LUA", &user, None).unwrap();
        assert_eq!((lua.program.as_str(), lua.args.clone(), lua.language.as_str()), (exe.as_str(), vec!["--stdio".to_string()], "lua"));
        // Pado's name for the language is used when the server doesn't give one.
        assert_eq!(user_launch("init.lua", &user, Some("lua-pado")).unwrap().language, "lua-pado");
        assert_eq!(user_launch("deploy/Dockerfile", &user, None).unwrap().language, "dockerfile");
        assert!(user_launch("Dockerfile.dev", &user, None).is_none() && user_launch("a.rs", &user, None).is_none());
        // The user's comes before Pado's own for the same files.
        assert_eq!(user_launch("a.py", &user, Some("python")).unwrap().program, exe);
        // A program that can't be found safely starts nothing.
        assert!(user_launch("a.zig", &user, None).is_none());
    }

    /// With a Python server Pado installed: a real conversation, start to finish. `PADO_LSP_SERVERS`
    /// names another servers folder (one a test installed into).
    #[test]
    fn a_real_server_says_where_a_name_is_defined_and_what_is_wrong() {
        let Some(servers) = std::env::var_os("PADO_LSP_SERVERS").map(PathBuf::from).or_else(|| std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("dev.pado.app").join("servers"))) else { return };
        let Some(launch) = launch_for("app.py", &servers) else {
            eprintln!("skipped: the Python server isn't installed");
            return;
        };
        let dir = std::env::temp_dir().join(format!("pado-lsp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (calc, app) = (dir.join("calc.py"), dir.join("app.py"));
        let app_text = "from calc import add\n\n\ndef total(items):\n    return add(items[0], items[1])\n";
        std::fs::write(&calc, "def add(a, b):\n    \"\"\"Return the sum.\"\"\"\n    return a + b\n").unwrap();
        std::fs::write(&app, app_text).unwrap();

        let mut client = Client::start(&launch, &dir, Duration::from_secs(30)).unwrap();
        client.open(&app, app_text);
        // `add` on the last line, at its second letter.
        let col = utf16_col("    return add(items[0], items[1])", 12);
        let id = client.definition(&app, 4, col);
        let places = client.wait(Duration::from_secs(30), |e| match e {
            Event::Definition { id: got, places } if *got == id => Some(places.clone()),
            _ => None,
        });
        let places = places.expect("no answer to where add is defined");
        assert!(places.iter().any(|p| same_file(&p.path, &calc) && p.line == 0), "{places:?}");

        let id = client.hover(&app, 4, col);
        let text = client.wait(Duration::from_secs(30), |e| match e {
            Event::Hover { id: got, text } if *got == id => Some(text.clone()),
            _ => None,
        });
        assert!(text.is_some_and(|t| t.contains("add")), "no hover text for add");

        let id = client.references(&app, 4, col);
        let places = client.wait(Duration::from_secs(30), |e| match e {
            Event::References { id: got, places } if *got == id => Some(places.clone()),
            _ => None,
        });
        // The definition in calc.py, the import and the call.
        assert!(places.is_some_and(|p| p.len() >= 3 && p.iter().any(|x| same_file(&x.path, &calc))), "references to add");

        // Break the file: the server says so on its own.
        client.change(&app, "from calc import add\n\n\ndef total(items):\n    return ad(items[0], items[1])\n");
        let found = client.wait(Duration::from_secs(30), |e| match e {
            Event::Diagnostics { path, items } if same_file(path, &app) && items.iter().any(|d| d.line == 4 && d.message.contains("ad")) => Some(items.len()),
            _ => None,
        });
        assert!(found.is_some(), "the server said nothing about the undefined name");
        drop(client);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
