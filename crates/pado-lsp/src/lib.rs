//! Pado's language-server client without a window (ROADMAP.md, "편집기 기본기"). It starts a
//! server for a folder, keeps it told of the text being edited, and asks it where a name is
//! defined, where it is used and what it is; what the server finds wrong with a file comes back
//! on its own. A shell polls [`Client::poll`] between frames; nothing here blocks on the server
//! once it has started, and nothing knows a window.
//!
//! The server is a process of its own (that is how every language server is built), so it is
//! not counted in Pado's one process, and it is started only when a file of its language opens.
//!
//! Written from the Language Server Protocol specification. Messages are plain JSON; only the
//! handful Pado uses are given a shape here.
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// How a server is started.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Launch {
    pub program: String,
    pub args: Vec<String>,
    /// What the server calls the language of the files it is sent ("python", "typescript").
    pub language: &'static str,
}

/// The server for a file, by its name, when one is there to start. `servers` is the folder Pado
/// installs servers into: each in a folder of its own (`servers/<id>`, pado-core's `lspinstall`),
/// or all npm ones together in `servers/node_modules` as the Tauri app put them. Pado's own copy
/// comes first, then the PATH.
pub fn launch_for(path: &str, servers: &Path) -> Option<Launch> {
    let ext = path.rsplit('.').next()?.to_ascii_lowercase();
    let node = |id: &str, script: &[&str], args: &[&str], language| {
        let file = [servers.join(id).join("node_modules"), servers.join("node_modules")].into_iter().map(|d| script.iter().fold(d, |p, s| p.join(s))).find(|f| f.is_file())?;
        Some(Launch { program: "node".into(), args: std::iter::once(file.to_string_lossy().into_owned()).chain(args.iter().map(|a| a.to_string())).collect(), language })
    };
    let exe = |id: &str, inside: &[&str], program: &str, args: &[&str], language| {
        let own = inside.iter().fold(servers.join(id), |p, s| p.join(s));
        let program = if own.is_file() { own } else { on_path(program)? };
        Some(Launch { program: program.to_string_lossy().into_owned(), args: args.iter().map(|a| a.to_string()).collect(), language })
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
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(&name)).find(|p| p.is_file())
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

/// What comes back from the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Definition { id: u64, places: Vec<Place> },
    References { id: u64, places: Vec<Place> },
    /// What a name is: its type and what its documentation says. Empty when the server has nothing.
    Hover { id: u64, text: String },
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
}

/// A running server and the conversation with it.
pub struct Client {
    child: Child,
    stdin: ChildStdin,
    incoming: Receiver<Value>,
    next: u64,
    asked: HashMap<u64, Asked>,
    /// The version of each open file, which goes up with every change the server is told of.
    versions: HashMap<PathBuf, i64>,
    language: &'static str,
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
        }
        let mut child = command.spawn().map_err(|e| format!("언어 서버를 시작하지 못했어요 ({}): {e}", launch.program))?;
        let stdin = child.stdin.take().ok_or("언어 서버에 쓸 수 없어요")?;
        let stdout = child.stdout.take().ok_or("언어 서버에서 읽을 수 없어요")?;
        let (send, incoming) = channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            while let Some(message) = read_message(&mut reader) {
                if send.send(message).is_err() {
                    break;
                }
            }
        });
        let mut client = Client { child, stdin, incoming, next: 1, asked: HashMap::new(), versions: HashMap::new(), language: launch.language, exited: false };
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
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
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
        assert_eq!((rust.language, PathBuf::from(&rust.program)), ("rust", servers.join("rust").join("rust-analyzer.exe")));
        let cpp = launch_for("a.HPP", &servers).unwrap();
        assert_eq!((cpp.language, PathBuf::from(&cpp.program)), ("cpp", servers.join("cpp").join("bin").join("clangd.exe")));
        let python = launch_for("a.py", &servers).unwrap();
        assert_eq!((python.program.as_str(), PathBuf::from(&python.args[0])), ("node", ["python", "node_modules", "basedpyright", "langserver.index.js"].iter().fold(servers.clone(), |p, s| p.join(s))));
        let _ = std::fs::remove_dir_all(&servers);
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
