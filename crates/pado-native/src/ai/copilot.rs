//! GitHub Copilot as an inline-completion provider, through its own language server
//! (`copilot-language-server`) as the user installed it: Pado neither ships nor downloads it.
//! It is started at the first request and spoken to over stdio in the language-server framing
//! `pado-lsp` already reads and writes. Signing in is the server's own business (it uses the
//! account the user signed in with elsewhere); Pado only says when it is needed.
use crate::i18n;
use std::{
    io::Write,
    sync::{Mutex, mpsc::{self, Receiver}},
    time::{Duration, Instant},
};
use serde_json::{Value, json};
use super::provider::{CancelToken, CompletionKind, CompletionProvider, CompletionReply, CompletionReq, Failure};

/// A program the user named as Copilot's language server: a file that is there and is called so.
pub fn checked_program(text: &str) -> Result<String, String> {
    let text = text.trim().trim_matches('"');
    let path = std::path::Path::new(text);
    let name = path.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if !name.starts_with("copilot-language-server") {
        return Err(i18n::t("ai.copilot.path").into());
    }
    if !path.is_file() {
        return Err(i18n::t("ai.copilot.missing").into());
    }
    Ok(text.to_string())
}

/// How long a suggestion is waited for.
const WAIT: Duration = Duration::from_secs(3);

/// One running server.
pub struct Session {
    send: Box<dyn FnMut(&Value) -> Result<(), String> + Send>,
    replies: Receiver<Value>,
    next: i64,
    version: i64,
    child: Option<std::process::Child>,
}

impl Drop for Session {
    fn drop(&mut self) {
        if let Some(child) = &mut self.child {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Session {
    fn start(program: &str) -> Result<Session, Failure> {
        let mut child = pado_core::proc::hidden_command(program).arg("--stdio").stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().map_err(|_| Failure::Unavailable(i18n::t("ai.copilot.spawn_failed").into()))?;
        let (Some(mut input), Some(output)) = (child.stdin.take(), child.stdout.take()) else { return Err(Failure::Unavailable(i18n::t("ai.copilot.no_pipe").into())) };
        let (said, replies) = mpsc::channel();
        std::thread::spawn(move || {
            let mut output = std::io::BufReader::new(output);
            while let Some(msg) = pado_lsp::read_message(&mut output) {
                if said.send(msg).is_err() {
                    break;
                }
            }
        });
        let send = Box::new(move |msg: &Value| input.write_all(&pado_lsp::frame(msg)).and_then(|_| input.flush()).map_err(|_| i18n::t("ai.copilot.ended").to_string()));
        let mut session = Session { send, replies, next: 1, version: 0, child: Some(child) };
        session.open()?;
        Ok(session)
    }
    /// Says who we are, and waits for the server to be ready.
    fn open(&mut self) -> Result<(), Failure> {
        let version = env!("CARGO_PKG_VERSION");
        self.call("initialize", json!({"processId": std::process::id(), "capabilities": {}, "clientInfo": {"name": "Pado", "version": version}, "initializationOptions": {"editorInfo": {"name": "Pado", "version": version}, "editorPluginInfo": {"name": "pado-copilot", "version": version}}}), Duration::from_secs(10), &CancelToken::default())?;
        self.notify("initialized", json!({}))
    }
    fn notify(&mut self, method: &str, params: Value) -> Result<(), Failure> {
        (self.send)(&json!({"jsonrpc": "2.0", "method": method, "params": params})).map_err(Failure::Unavailable)
    }
    /// Sends a request and waits for its answer. What the server asks of us meanwhile is answered
    /// with nothing (it asks for settings and to show messages).
    fn call(&mut self, method: &str, params: Value, wait: Duration, cancel: &CancelToken) -> Result<Value, Failure> {
        let id = self.next;
        self.next += 1;
        (self.send)(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).map_err(Failure::Unavailable)?;
        let deadline = Instant::now() + wait;
        loop {
            if cancel.cancelled() {
                let _ = self.notify("$/cancelRequest", json!({"id": id}));
                return Err(Failure::Cancelled);
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                let _ = self.notify("$/cancelRequest", json!({"id": id}));
                return Err(Failure::Unavailable(i18n::t("ai.copilot.timeout").into()));
            }
            let msg = match self.replies.recv_timeout(left.min(Duration::from_millis(50))) {
                Ok(msg) => msg,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Failure::Unavailable(i18n::t("ai.copilot.ended").into())),
            };
            if msg["method"].is_string() {
                if !msg["id"].is_null() {
                    (self.send)(&json!({"jsonrpc": "2.0", "id": msg["id"], "result": Value::Null})).map_err(Failure::Unavailable)?;
                }
                continue;
            }
            if msg["id"] != id {
                continue;
            }
            if !msg["error"].is_null() {
                return Err(failure_of(&msg["error"]));
            }
            return Ok(msg["result"].clone());
        }
    }
    /// The text around the cursor as the document, and a suggestion for the cursor.
    fn suggest(&mut self, req: &CompletionReq, cancel: &CancelToken) -> Result<CompletionReply, Failure> {
        let uri = format!("file:///pado/{}", req.path.trim_start_matches('/'));
        let text = format!("{}{}", req.prefix, req.suffix);
        self.version += 1;
        if self.version == 1 {
            self.notify("textDocument/didOpen", json!({"textDocument": {"uri": uri, "languageId": language(&req.path), "version": self.version, "text": text}}))?;
        } else {
            self.notify("textDocument/didChange", json!({"textDocument": {"uri": uri, "version": self.version}, "contentChanges": [{"text": text}]}))?;
        }
        let line = req.prefix.matches('\n').count();
        let before = req.prefix.rsplit('\n').next().unwrap_or("");
        let position = json!({"line": line, "character": before.encode_utf16().count()});
        let result = self.call("textDocument/inlineCompletion", json!({"textDocument": {"uri": uri, "version": self.version}, "position": position, "context": {"triggerKind": 2}, "formattingOptions": {"tabSize": 4, "insertSpaces": true}}), WAIT, cancel)?;
        reply_of(&result, before).ok_or(Failure::Other(String::new()))
    }
}

fn language(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "rs" => "rust",
        "ts" => "typescript",
        "tsx" => "typescriptreact",
        "js" | "mjs" | "cjs" => "javascript",
        "py" => "python",
        "go" => "go",
        "java" => "java",
        "cs" => "csharp",
        "c" | "h" => "c",
        "cpp" | "hpp" | "cc" => "cpp",
        "md" => "markdown",
        _ => "plaintext",
    }
}

/// A server's error as the chain takes it: out of requests, not signed in, or something else.
pub fn failure_of(error: &Value) -> Failure {
    let message = error["message"].as_str().unwrap_or("").to_ascii_lowercase();
    if message.contains("quota") || message.contains("rate limit") || message.contains("limit reached") || message.contains("too many requests") {
        Failure::Limited(None)
    } else if message.contains("not signed in") || message.contains("notsignedin") || message.contains("not authorized") {
        Failure::Other(i18n::t("ai.copilot.login").into())
    } else {
        Failure::Other(i18n::t("ai.copilot.no_suggestion").into())
    }
}

/// The first item of an `inlineCompletion` answer, where the cursor is: what it puts after the
/// cursor, when it starts with the line's text up to it (it usually does), else as a rewrite of
/// that much of the line.
pub fn reply_of(result: &Value, before: &str) -> Option<CompletionReply> {
    let items = result["items"].as_array().or(result.as_array())?;
    let item = items.first()?;
    let text = item["insertText"].as_str().or(item["insertText"]["value"].as_str())?;
    let from = item["range"]["start"]["character"].as_u64().unwrap_or(before.encode_utf16().count() as u64) as usize;
    // Where the item's range starts on the line, as a byte in `before`.
    let mut units = 0;
    let at = before.char_indices().find(|(_, c)| {
        let past = units >= from;
        units += c.len_utf16();
        past
    }).map_or(before.len(), |(at, _)| at);
    let replaced = &before[at..];
    match text.strip_prefix(replaced) {
        Some(rest) => Some(CompletionReply { text: rest.to_string(), kind: CompletionKind::Insert }),
        None => Some(CompletionReply { text: text.to_string(), kind: CompletionKind::Replace { back: replaced.chars().count(), ahead: 0 } }),
    }
}

/// Where the server sends what it is asked, for the offline gate.
const SERVICE: &str = "https://api.githubcopilot.com";

/// The one server kept, with the program it was started from.
static SESSION: Mutex<Option<(String, Session)>> = Mutex::new(None);

pub struct Copilot {
    pub program: String,
}

impl CompletionProvider for Copilot {
    fn label(&self) -> String {
        super::provider::Link { kind: super::provider::Kind::Copilot, url: self.program.clone(), model: String::new() }.label()
    }
    fn remote(&self) -> bool {
        true
    }
    fn complete(&self, req: &CompletionReq, cancel: &CancelToken) -> Result<CompletionReply, Failure> {
        // The server asks GitHub for every suggestion: offline it isn't started at all.
        pado_core::net::allow(SERVICE).map_err(|b| Failure::Unavailable(i18n::core(&b.to_string()).into_owned()))?;
        let mut kept = SESSION.lock().unwrap_or_else(|e| e.into_inner());
        if kept.as_ref().is_none_or(|(program, _)| *program != self.program) {
            *kept = None;
            *kept = Some((self.program.clone(), Session::start(&self.program)?));
        }
        let Some((_, session)) = kept.as_mut() else { return Err(Failure::Cancelled) };
        let answer = session.suggest(req, cancel);
        // A server that ended is started again next time.
        if matches!(&answer, Err(Failure::Unavailable(why)) if why == i18n::t("ai.copilot.ended")) {
            *kept = None;
        }
        answer
    }
}

/// Stops the server, when the settings no longer name it.
pub fn stop() {
    *SESSION.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_program_the_user_installed_is_taken() {
        assert!(checked_program("C:\\nowhere\\copilot-language-server.exe").is_err());
        assert!(checked_program("C:\\Windows\\System32\\cmd.exe").is_err());
        let dir = std::env::temp_dir().join(format!("pado-copilot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("copilot-language-server.exe");
        std::fs::write(&program, b"").unwrap();
        assert_eq!(checked_program(&format!("\"{}\"", program.display())).unwrap(), program.display().to_string());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_answer_is_read_as_what_follows_the_cursor() {
        let result = json!({"items":[{"insertText":"    let 합 = total(items);","range":{"start":{"line":3,"character":0},"end":{"line":3,"character":12}}}]});
        assert_eq!(reply_of(&result, "    let 합 = "), Some(CompletionReply { text: "total(items);".into(), kind: CompletionKind::Insert }));
        // A range that starts mid-line, counted in UTF-16 (😀 is two).
        let result = json!({"items":[{"insertText":"b + c","range":{"start":{"line":0,"character":3}}}]});
        assert_eq!(reply_of(&result, "a😀b"), Some(CompletionReply { text: " + c".into(), kind: CompletionKind::Insert }), "{:?}", reply_of(&result, "a😀b"));
        let result = json!({"items":[{"insertText":"other","range":{"start":{"line":0,"character":0}}}]});
        assert_eq!(reply_of(&result, "ab").unwrap().kind, CompletionKind::Replace { back: 2, ahead: 0 });
        assert_eq!(reply_of(&json!({"items":[]}), ""), None);
    }

    #[test]
    fn being_out_of_requests_is_a_limit() {
        assert_eq!(failure_of(&json!({"code":-32000,"message":"Monthly quota exceeded"})), Failure::Limited(None));
        assert!(matches!(failure_of(&json!({"message":"Not signed in"})), Failure::Other(m) if m.contains("로그인")));
    }

    #[test]
    fn a_session_opens_the_document_and_asks_at_the_cursor() {
        let (to_server, server_reads) = mpsc::channel::<Value>();
        let (server_says, replies) = mpsc::channel::<Value>();
        let (seen_out, seen) = mpsc::channel::<Value>();
        std::thread::spawn(move || {
            for msg in server_reads {
                let _ = seen_out.send(msg.clone());
                match msg["method"].as_str() {
                    Some("initialize") => server_says.send(json!({"id": msg["id"], "result": {"capabilities": {}}})).unwrap(),
                    Some("textDocument/inlineCompletion") => {
                        // It asks for settings first.
                        server_says.send(json!({"id": 77, "method": "workspace/configuration", "params": {}})).unwrap();
                        server_says.send(json!({"id": msg["id"], "result": {"items": [{"insertText": "fn 합계() {}", "range": {"start": {"line": 1, "character": 0}}}]}})).unwrap();
                    }
                    _ => {}
                }
            }
        });
        let send = Box::new(move |msg: &Value| to_server.send(msg.clone()).map_err(|_| "Copilot 언어 서버가 끝났어요".to_string()));
        let mut session = Session { send, replies, next: 1, version: 0, child: None };
        session.open().unwrap();
        let reply = session.suggest(&CompletionReq { path: "src/a.rs".into(), prefix: "// 위\nfn 합".into(), suffix: "\n".into(), ..Default::default() }, &CancelToken::default()).unwrap();
        assert_eq!(reply.text, "계() {}");
        let sent: Vec<Value> = (0..5).map(|_| seen.recv_timeout(Duration::from_secs(5)).unwrap()).collect();
        assert_eq!(sent[1]["method"], "initialized");
        assert_eq!(sent[2]["params"]["textDocument"]["text"], "// 위\nfn 합\n");
        assert_eq!(sent[3]["params"]["position"], json!({"line": 1, "character": 4}));
        assert_eq!(sent[4]["id"], 77, "the server's own question was answered");
    }
}
