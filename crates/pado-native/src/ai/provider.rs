//! What every inline-completion provider is to the editor: one request in, one suggestion out,
//! given up when the user types on. The providers are tried in the order the settings give, and
//! one that says it is out of requests is passed over until it said to come back.
use crate::i18n;
use std::{
    collections::BTreeMap,
    io::Read,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use serde_json::{Value, json};

/// What a provider is asked: the code around the cursor and what else in the project goes with it.
#[derive(Clone, Debug, Default)]
pub struct CompletionReq {
    /// The file, as a path in its folder (or its name when it is outside one).
    pub path: String,
    /// The text before the cursor, at most a few thousand characters of it.
    pub prefix: String,
    /// The text after the cursor.
    pub suffix: String,
    /// Other files' pieces ([`super::project_context`]): a name and a text each. A name ending in
    /// `.diff` is something just changed.
    pub extra: Vec<(String, String)>,
    /// How many lines a completion may hold.
    pub lines: usize,
    /// The file holds what looks like a secret, or is one by its name ([`super::sensitive`]): no
    /// provider off this computer gets it.
    pub sensitive: bool,
}

/// What comes back: text to put in at the cursor, or text that takes the place of some of the code
/// around it (a next-edit model rewrites a few lines, not only what follows the cursor).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompletionKind {
    Insert,
    /// Replaces `back` characters before the cursor and `ahead` after it.
    Replace { back: usize, ahead: usize },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionReply {
    pub text: String,
    pub kind: CompletionKind,
}

/// Why a provider gave no suggestion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    /// Out of requests for now (HTTP 429 or the like); the wait it asked for, if it said.
    Limited(Option<Duration>),
    /// Not there or too slow: the next provider is tried.
    Unavailable(String),
    /// It answered with something that is not a suggestion.
    Other(String),
    /// The user typed on; nobody waits for this answer any more.
    Cancelled,
}

/// Said once the user types on: a request still being put together is not sent, and an answer
/// that arrives is thrown away.
#[derive(Clone, Default, Debug)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

pub trait CompletionProvider: Send + Sync {
    /// The name the settings and the status line show, with where it is.
    fn label(&self) -> String;
    /// Off this computer: code goes over the network to someone else.
    fn remote(&self) -> bool;
    fn complete(&self, req: &CompletionReq, cancel: &CancelToken) -> Result<CompletionReply, Failure>;
}

/// The kinds of provider the settings offer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// llama.cpp's `/infill`.
    Infill,
    /// An OpenAI-compatible `/v1/completions` with `suffix` (Ollama, LM Studio, vLLM).
    OpenAi,
    /// Sweep's next-edit format, on a raw completion endpoint.
    Sweep,
    /// Zeta 2.1's next-edit format, on a raw completion endpoint.
    Zeta,
    /// GitHub Copilot's language server, as the user installed it.
    Copilot,
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Infill, Kind::OpenAi, Kind::Sweep, Kind::Zeta, Kind::Copilot];
    pub fn name(self) -> &'static str {
        match self {
            Kind::Infill => "llama.cpp",
            Kind::OpenAi => "OpenAI 호환",
            Kind::Sweep => "Sweep",
            Kind::Zeta => "Zeta 2.1",
            Kind::Copilot => "Copilot",
        }
    }
    /// The settings' field name for adding one of these.
    pub fn field(self) -> &'static str {
        match self {
            Kind::Infill => "fim:infill",
            Kind::OpenAi => "fim:openai",
            Kind::Sweep => "fim:sweep",
            Kind::Zeta => "fim:zeta",
            Kind::Copilot => "fim:copilot",
        }
    }
    pub fn of_field(field: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.field() == field)
    }
    /// What the box starts with when one is added.
    pub fn example(self) -> &'static str {
        match self {
            Kind::Infill => "http://127.0.0.1:8080/infill",
            Kind::OpenAi => "http://127.0.0.1:11434/v1/completions qwen2.5-coder:1.5b-base",
            Kind::Sweep => "http://127.0.0.1:8080/completion",
            Kind::Zeta => "http://127.0.0.1:8000/v1/completions zed-industries/zeta-2.1",
            Kind::Copilot => "C:\\...\\copilot-language-server.exe",
        }
    }
}

/// One provider in the settings' chain: its kind, its address (for Copilot: the program the user
/// installed), and the model to name where the server serves several.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Link {
    pub kind: Kind,
    pub url: String,
    #[serde(default)]
    pub model: String,
}

impl Link {
    /// "URL [model]" as typed in the settings' box, checked.
    pub fn parse(kind: Kind, text: &str) -> Result<Link, String> {
        let text = text.trim();
        if kind == Kind::Copilot {
            return super::copilot::checked_program(text).map(|url| Link { kind, url, model: String::new() });
        }
        let (url, model) = text.split_once(char::is_whitespace).map(|(u, m)| (u, m.trim())).unwrap_or((text, ""));
        let (url, _) = super::checked_url(url)?;
        Ok(Link { kind, url, model: model.chars().take(200).collect() })
    }
    pub fn remote(&self) -> bool {
        match self.kind {
            Kind::Copilot => true,
            _ => reqwest::Url::parse(&self.url).map_or(true, |u| !super::local(&u)),
        }
    }
    pub fn label(&self) -> String {
        let place = match self.kind {
            Kind::Copilot => "언어 서버".to_string(),
            _ => reqwest::Url::parse(&self.url).ok().map(|u| format!("{}:{}", u.host_str().unwrap_or(""), u.port_or_known_default().unwrap_or(0))).unwrap_or_default(),
        };
        format!("{} · {place}", self.kind.name())
    }
    pub fn provider(&self) -> Box<dyn CompletionProvider> {
        match self.kind {
            Kind::Infill => Box::new(super::fim::Infill { url: self.url.clone() }),
            Kind::OpenAi => Box::new(super::fim::OpenAi { url: self.url.clone(), model: self.model.clone() }),
            Kind::Sweep => Box::new(super::next_edit::Sweep { url: self.url.clone(), model: self.model.clone() }),
            Kind::Zeta => Box::new(super::next_edit::Zeta { url: self.url.clone(), model: self.model.clone() }),
            Kind::Copilot => Box::new(super::copilot::Copilot { program: self.url.clone() }),
        }
    }
}

/// The most providers a chain holds.
pub const CHAIN_MOST: usize = 6;

/// How long a provider that said it is out of requests, without saying for how long, is passed over.
pub const LIMITED_WAIT: Duration = Duration::from_secs(60);

/// Providers passed over until the time each was told to come back, by label.
static RESTING: Mutex<BTreeMap<String, Instant>> = Mutex::new(BTreeMap::new());

/// Until when a provider is passed over, if it is.
pub fn resting(label: &str) -> Option<Instant> {
    RESTING.lock().unwrap_or_else(|e| e.into_inner()).get(label).copied().filter(|until| *until > Instant::now())
}

/// Asks the providers in order and gives the first suggestion, with who gave it. A provider off
/// this computer does not get a sensitive file, nor the pieces of other files that look so.
pub fn complete_chain(chain: &[Box<dyn CompletionProvider>], req: &CompletionReq, cancel: &CancelToken) -> Result<(String, CompletionReply), String> {
    let mut why = String::from(i18n::t("ai.why.none"));
    let mut kept: Option<CompletionReq> = None;
    for provider in chain {
        let label = provider.label();
        if cancel.cancelled() {
            return Err(String::new());
        }
        if resting(&label).is_some() {
            why = i18n::tr!("ai.why.limited", label = label);
            continue;
        }
        let asked = if provider.remote() {
            if req.sensitive {
                why = i18n::t("ai.why.sensitive").into();
                continue;
            }
            kept.get_or_insert_with(|| CompletionReq { extra: req.extra.iter().filter(|(name, text)| !super::sensitive(name, text)).cloned().collect(), ..req.clone() })
        } else {
            req
        };
        match provider.complete(asked, cancel) {
            Ok(reply) => return Ok((label, reply)),
            Err(Failure::Cancelled) => return Err(String::new()),
            Err(Failure::Limited(wait)) => {
                RESTING.lock().unwrap_or_else(|e| e.into_inner()).insert(label.clone(), Instant::now() + wait.unwrap_or(LIMITED_WAIT).min(Duration::from_secs(3600)));
                stats::limited(&label);
                why = i18n::tr!("ai.why.limited", label = label);
            }
            Err(Failure::Unavailable(message) | Failure::Other(message)) => why = message,
        }
    }
    Err(why)
}

/// The one HTTP client every request shares, made at the first request (none before: a Pado with
/// no provider set never makes it). Connections to a provider stay open between requests.
pub fn client() -> &'static reqwest::blocking::Client {
    static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    CLIENT.get_or_init(|| reqwest::blocking::Client::builder().connect_timeout(Duration::from_secs(2)).redirect(reqwest::redirect::Policy::none()).build().unwrap_or_default())
}

/// Requests sent and not yet answered, by what they were told. One given up on still holds a
/// connection until its answer or its time limit; past a few of those, no more are sent until
/// some are done (a slow local server is not buried under requests nobody waits for).
static IN_FLIGHT: Mutex<Vec<(u64, CancelToken)>> = Mutex::new(Vec::new());
const ABANDONED_MOST: usize = 2;

struct Flight(u64);
impl Drop for Flight {
    fn drop(&mut self) {
        IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner()).retain(|(id, _)| *id != self.0);
    }
}

/// Whether too many of the requests in flight were given up on to send another.
fn crowded<'a>(flying: impl Iterator<Item = &'a CancelToken>) -> bool {
    flying.filter(|c| c.cancelled()).count() >= ABANDONED_MOST
}

fn take_off(cancel: &CancelToken) -> Option<Flight> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let mut flying = IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner());
    if crowded(flying.iter().map(|(_, c)| c)) {
        return None;
    }
    let id = NEXT.fetch_add(1, Ordering::Relaxed) as u64;
    flying.push((id, cancel.clone()));
    Some(Flight(id))
}

/// Posts JSON and reads JSON back: https anywhere, http only to this computer, at most 128 KB of
/// answer. The provider's own error text is not passed on (it may hold what it was sent).
pub fn post(url: &str, body: &Value, key: Option<&str>, timeout: Duration, cancel: &CancelToken) -> Result<Value, Failure> {
    let parsed = reqwest::Url::parse(url).map_err(|_| Failure::Other(i18n::t("ai.bad_url").into()))?;
    // Offline, nothing off this computer and the allowed list is asked (pado_core::net).
    pado_core::net::allow(parsed.as_str()).map_err(|b| Failure::Unavailable(i18n::core(&b.to_string()).into_owned()))?;
    // Explicit remote configuration must still protect code and credentials in transit.
    if parsed.scheme() != "https" && !(parsed.scheme() == "http" && super::local(&parsed)) {
        return Err(Failure::Other(i18n::t("ai.http_local_only").into()));
    }
    if cancel.cancelled() {
        return Err(Failure::Cancelled);
    }
    let Some(_flight) = take_off(cancel) else { return Err(Failure::Unavailable(i18n::t("ai.busy").into())) };
    let mut call = client().post(parsed).timeout(timeout).json(body);
    if let Some(key) = key {
        call = call.bearer_auth(key);
    }
    let response = call.send().map_err(|_| Failure::Unavailable(i18n::t("ai.unavailable").into()))?;
    if cancel.cancelled() {
        return Err(Failure::Cancelled);
    }
    let status = response.status().as_u16();
    if status == 429 {
        let wait = response.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse::<u64>().ok()).map(Duration::from_secs);
        return Err(Failure::Limited(wait));
    }
    if !response.status().is_success() {
        return Err(Failure::Other(i18n::tr!("ai.status", status = status)));
    }
    let mut bytes = Vec::new();
    response.take(128 * 1024 + 1).read_to_end(&mut bytes).map_err(|_| Failure::Other(i18n::t("ai.unreadable").into()))?;
    if bytes.len() > 128 * 1024 {
        return Err(Failure::Other(i18n::t("ai.too_big").into()));
    }
    serde_json::from_slice(&bytes).map_err(|_| Failure::Other(i18n::t("ai.not_json").into()))
}

/// Asks a plain completion endpoint to go on from `prompt`: OpenAI's shape (`/v1/completions`,
/// the text in `choices[0].text`) where the address says so, llama.cpp's `/completion` otherwise.
pub fn raw_completion(url: &str, model: &str, prompt: &str, suffix: Option<&str>, most_tokens: u32, stop: &[&str], timeout: Duration, cancel: &CancelToken) -> Result<String, Failure> {
    let openai = url.trim_end_matches('/').ends_with("/completions");
    let mut body = if openai {
        json!({"prompt": prompt, "max_tokens": most_tokens, "temperature": 0, "stream": false, "stop": stop})
    } else {
        json!({"prompt": prompt, "n_predict": most_tokens, "temperature": 0, "stream": false, "cache_prompt": true, "stop": stop})
    };
    if !model.is_empty() {
        body["model"] = json!(model);
    }
    if let Some(suffix) = suffix {
        body["suffix"] = json!(suffix);
    }
    let value = post(url, &body, None, timeout, cancel)?;
    let text = if openai { value.pointer("/choices/0/text") } else { value.get("content") };
    text.and_then(Value::as_str).map(str::to_string).ok_or(Failure::Other(i18n::t("ai.no_code").into()))
}

/// How each provider has done, kept on this computer only and shown in the settings: suggestions
/// shown, taken (wholly or in part), turned down, and times it said it was out of requests.
pub mod stats {
    use super::*;

    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
    pub struct Counts {
        #[serde(default)]
        pub shown: u64,
        #[serde(default)]
        pub accepted: u64,
        #[serde(default)]
        pub rejected: u64,
        #[serde(default)]
        pub limited: u64,
    }

    /// The most providers remembered; the least used goes first.
    const MOST: usize = 16;
    /// The label the "longer suggestion" through an agent is counted under.
    pub const LONGER: &str = "에이전트 · 더 길게";

    static COUNTS: Mutex<(BTreeMap<String, Counts>, bool)> = Mutex::new((BTreeMap::new(), false));

    fn change(label: &str, f: impl FnOnce(&mut Counts)) {
        let mut all = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
        if !all.0.contains_key(label) && all.0.len() >= MOST {
            let least = all.0.iter().min_by_key(|(_, c)| c.shown + c.accepted + c.rejected).map(|(k, _)| k.clone());
            if let Some(least) = least {
                all.0.remove(&least);
            }
        }
        f(all.0.entry(label.chars().take(120).collect()).or_default());
        all.1 = true;
    }
    pub fn shown(label: &str) {
        change(label, |c| c.shown += 1);
    }
    pub fn accepted(label: &str) {
        change(label, |c| c.accepted += 1);
    }
    pub fn rejected(label: &str) {
        change(label, |c| c.rejected += 1);
    }
    pub fn limited(label: &str) {
        change(label, |c| c.limited += 1);
    }
    pub fn get(label: &str) -> Counts {
        COUNTS.lock().unwrap_or_else(|e| e.into_inner()).0.get(label).copied().unwrap_or_default()
    }
    /// Takes what was kept on disk.
    pub fn load(kept: Option<&Value>) {
        *COUNTS.lock().unwrap_or_else(|e| e.into_inner()) = (read(kept), false);
    }
    pub(super) fn read(kept: Option<&Value>) -> BTreeMap<String, Counts> {
        let read: BTreeMap<String, Counts> = kept.and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default();
        read.into_iter().take(MOST).collect()
    }
    /// What to keep on disk, once something changed since the last time this was asked.
    pub fn changed() -> Option<Value> {
        let mut all = COUNTS.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut all.1).then(|| json!(all.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake {
        name: &'static str,
        answer: Result<&'static str, Failure>,
        remote: bool,
        asked: Arc<Mutex<Vec<CompletionReq>>>,
    }
    impl CompletionProvider for Fake {
        fn label(&self) -> String {
            self.name.into()
        }
        fn remote(&self) -> bool {
            self.remote
        }
        fn complete(&self, req: &CompletionReq, _: &CancelToken) -> Result<CompletionReply, Failure> {
            self.asked.lock().unwrap().push(req.clone());
            self.answer.clone().map(|text| CompletionReply { text: text.into(), kind: CompletionKind::Insert })
        }
    }
    fn fake(name: &'static str, answer: Result<&'static str, Failure>, remote: bool) -> (Box<dyn CompletionProvider>, Arc<Mutex<Vec<CompletionReq>>>) {
        let asked = Arc::new(Mutex::new(vec![]));
        (Box::new(Fake { name, answer, remote, asked: asked.clone() }), asked)
    }

    #[test]
    fn a_limited_provider_is_passed_over_until_it_said_to_come_back() {
        let (first, first_asked) = fake("test-chain-limited", Err(Failure::Limited(Some(Duration::from_secs(30)))), false);
        let (second, _) = fake("test-chain-second", Ok("x"), false);
        let chain = vec![first, second];
        let req = CompletionReq::default();
        assert_eq!(complete_chain(&chain, &req, &CancelToken::default()).unwrap().0, "test-chain-second");
        assert!(resting("test-chain-limited").is_some_and(|until| until > Instant::now() + Duration::from_secs(20)));
        // Asked again: the first is not asked at all.
        complete_chain(&chain, &req, &CancelToken::default()).unwrap();
        assert_eq!(first_asked.lock().unwrap().len(), 1);
        assert_eq!(stats::get("test-chain-limited").limited, 1);
    }

    #[test]
    fn a_provider_that_is_not_there_hands_on_to_the_next() {
        let (first, _) = fake("test-chain-down", Err(Failure::Unavailable("down".into())), false);
        let (second, _) = fake("test-chain-up", Ok("y"), false);
        assert_eq!(complete_chain(&[first, second], &CompletionReq::default(), &CancelToken::default()).unwrap().1.text, "y");
        let (only, _) = fake("test-chain-alone", Err(Failure::Unavailable("없어요".into())), false);
        assert_eq!(complete_chain(&[only], &CompletionReq::default(), &CancelToken::default()).unwrap_err(), "없어요");
    }

    #[test]
    fn a_sensitive_file_never_goes_off_this_computer() {
        let (remote, remote_asked) = fake("test-chain-remote", Ok("r"), true);
        let (local, local_asked) = fake("test-chain-local", Ok("l"), false);
        let chain = vec![remote, local];
        let req = CompletionReq { path: ".env".into(), prefix: "KEY=".into(), sensitive: true, ..Default::default() };
        assert_eq!(complete_chain(&chain, &req, &CancelToken::default()).unwrap().1.text, "l");
        assert!(remote_asked.lock().unwrap().is_empty());
        assert_eq!(local_asked.lock().unwrap()[0].prefix, "KEY=");
        // Other files' pieces that look secret stay here too, while the rest go.
        let req = CompletionReq { extra: vec![("src/a.rs".into(), "fn a() {}".into()), (".env.local".into(), "X=1".into()), ("cfg.ts".into(), "const apiKey = \"sk-proj-abcdefghijklmnopqrstuvwx\";".into())], ..Default::default() };
        complete_chain(&chain, &req, &CancelToken::default()).unwrap();
        let sent = &remote_asked.lock().unwrap()[0].extra;
        assert_eq!(sent.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["src/a.rs"]);
    }

    #[test]
    fn a_cancelled_request_asks_nobody() {
        let (only, asked) = fake("test-chain-cancel", Ok("z"), false);
        let cancel = CancelToken::default();
        cancel.cancel();
        assert_eq!(complete_chain(&[only], &CompletionReq::default(), &cancel).unwrap_err(), "");
        assert!(asked.lock().unwrap().is_empty());
    }

    #[test]
    fn requests_given_up_on_hold_back_new_ones_until_they_end() {
        let flying: Vec<CancelToken> = (0..ABANDONED_MOST + 1).map(|_| CancelToken::default()).collect();
        assert!(!crowded(flying.iter()), "requests still waited for do not count");
        flying.iter().take(ABANDONED_MOST).for_each(CancelToken::cancel);
        assert!(crowded(flying.iter()));
        assert!(!crowded(flying.iter().skip(1)), "one ended");
    }

    #[test]
    fn a_link_is_typed_as_an_address_and_a_model() {
        let link = Link::parse(Kind::OpenAi, " http://127.0.0.1:11434/v1/completions  qwen2.5-coder:1.5b-base ").unwrap();
        assert_eq!((link.url.as_str(), link.model.as_str()), ("http://127.0.0.1:11434/v1/completions", "qwen2.5-coder:1.5b-base"));
        assert!(!link.remote());
        assert_eq!(link.label(), "OpenAI 호환 · 127.0.0.1:11434");
        assert!(Link::parse(Kind::Zeta, "http://example.com/v1/completions").is_err());
        assert!(Link::parse(Kind::Zeta, "https://example.com/v1/completions zeta").unwrap().remote());
        assert_eq!(Kind::of_field("fim:zeta"), Some(Kind::Zeta));
        let kept = serde_json::to_value(&link).unwrap();
        assert_eq!(kept["kind"], "openai");
        assert_eq!(serde_json::from_value::<Link>(kept).unwrap(), link);
    }

    #[test]
    fn counts_are_kept_and_given_back_once_changed() {
        stats::shown("test-stats-a");
        stats::accepted("test-stats-a");
        stats::rejected("test-stats-a");
        let kept = stats::changed().unwrap();
        assert_eq!(kept["test-stats-a"]["shown"], 1);
        assert_eq!(stats::read(Some(&kept))["test-stats-a"], stats::Counts { shown: 1, accepted: 1, rejected: 1, limited: 0 });
        assert!(stats::read(Some(&json!("not counts"))).is_empty());
    }
}
