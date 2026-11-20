//! Lending a login to a task, site by site (the old shell's login.rs, rebuilt for task browsers
//! that are windows of Edge's own, [`crate::taskbrowser`]). The user signs in to a site in Pado's
//! personal browser: Edge with a profile of its own that is kept, and no DevTools port, so no agent
//! can drive it or read it. When the user lends a site to a task, that site's cookies, and no
//! other site's, are copied into the task's browser; taking the site back deletes the site's
//! cookies there. Nothing goes from a task back to the personal browser, and the cookies of the
//! user's own Edge or Chrome are never read.
//!
//! How the personal browser is read, since it has no port. The ways weighed:
//!
//! - a DevTools port on the personal profile all the time: any program of the user's, an agent's
//!   shell among them, could connect and read every login. Refused;
//! - reading the profile's cookie file and decrypting it with the user's key (DPAPI): the same
//!   reach for whoever does it, newer Edge binds the key to the browser, and it breaks with each
//!   change of format. Refused;
//! - starting the personal browser again for a moment with a port (`--remote-debugging-port`):
//!   while it is up, anything on this computer can connect to the port before Pado does;
//! - **starting it for a moment with DevTools on a pipe** (`--remote-debugging-pipe`), what is
//!   done: windowless, at the user's click, with no port at all. Only Pado holds the two ends of
//!   the pipe, which no other process inherits; the cookies of the one site are read and the
//!   browser is closed at once. The personal browser's window has to be closed for it, since one
//!   profile is one browser.
//!
//! What this cannot do: an agent runs as the same Windows user, and one that sets out to read the
//! personal profile's files could; this keeps Pado from opening a way in. And once lent, the
//! site's cookies are in the task's browser, which the agent drives and can read: the screen says
//! so while a site is lent.
//!
//! On a lent site the gate asks before submitting, paying, deleting, uploading or running a
//! script, whatever the policy, every time ([`Loans::gate`], gate.rs `LENT_ASK`).
//!
//! Cookie values live only in memory, for the copy: they are never logged, written down or shown
//! ([`Cookie`]'s `Debug` leaves the value out). What is written is which sites a task was lent
//! (`browser/<task>/lent.json`), so a loan Pado could not take back before it ended (a crash) is
//! taken back the next time ([`sweep`]).
use crate::Host;
use crate::taskbrowser::Browsers;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The second level of a country's name under which others register ("shop.co.kr" is the site,
/// not "co.kr"; "x.com.au", "y.co.nz" the same).
const COUNTRY_SECOND: &[&str] = &[
    "co", "com", "net", "org", "or", "ne", "ac", "go", "gov", "edu", "re", "pe", "mil", "nom", "sch", "ltd", "plc", "gen", "biz", "info", "gob", "gouv", "es", "ms", "hs", "sc", "kg",
];

/// Hosts that give each of their users a name of their own under theirs: "me.github.io" and
/// "you.github.io" are two sites, so each is three labels long.
const SHARED_HOSTS: &[&str] = &[
    "github.io", "gitlab.io", "vercel.app", "netlify.app", "pages.dev", "workers.dev", "web.app", "firebaseapp.com", "herokuapp.com", "azurewebsites.net", "azurestaticapps.net", "cloudfront.net", "blogspot.com", "appspot.com", "onrender.com", "fly.dev", "glitch.me", "ngrok.io", "ngrok-free.app", "trycloudflare.com", "neocities.org", "wordpress.com", "notion.site", "readthedocs.io",
];

/// Whether a name is one others register under, not a site (`co.kr`, `github.io`).
fn shared(name: &str) -> bool {
    let labels: Vec<&str> = name.split('.').collect();
    SHARED_HOSTS.contains(&name) || (labels.len() == 2 && labels[1].len() == 2 && COUNTRY_SECOND.contains(&labels[0]))
}

/// The site a host belongs to: its last two labels, three under a name others register under.
pub fn site_of(host: &str) -> String {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[') || !host.contains('.') {
        return host;
    }
    let labels: Vec<&str> = host.split('.').collect();
    let two = labels[labels.len() - 2..].join(".");
    let keep = if shared(&two) { 3 } else { 2 };
    labels[labels.len().saturating_sub(keep)..].join(".")
}

/// The site to lend for an address the user gave ("https://github.com/login" or "github.com").
/// Only web sites with a name: no files, no addresses of this computer, and never a name others
/// register under, which would be every site under it.
pub fn site_for(address: &str) -> Result<String, String> {
    let address = address.trim();
    let (scheme, host) = match address.split_once("://") {
        Some((scheme, _)) => (scheme.to_ascii_lowercase(), crate::url::host_of(address)),
        None => ("https".into(), crate::url::host_of(&format!("https://{address}"))),
    };
    let site = site_of(&host);
    let local = site == "localhost" || site.parse::<std::net::IpAddr>().is_ok() || site.starts_with('[');
    if !matches!(scheme.as_str(), "http" | "https") || !site.contains('.') || local || shared(&site) || !site.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return Err("이 주소의 로그인은 빌려줄 수 없어요".into());
    }
    Ok(site)
}

/// Whether a cookie's domain (".github.com", "api.github.com") is on `site`.
fn on_site(domain: &str, site: &str) -> bool {
    let domain = domain.trim_start_matches('.').to_ascii_lowercase();
    domain == site || domain.ends_with(&format!(".{site}"))
}

/// One cookie as the DevTools protocol has it.
#[derive(Clone, PartialEq)]
pub struct Cookie {
    pub name: String,
    value: String,
    pub domain: String,
    pub path: String,
    /// Seconds since 1970; none for a session cookie.
    pub expires: Option<f64>,
    pub http_only: bool,
    pub secure: bool,
    pub same_site: Option<String>,
    /// How the protocol tells it apart: "Secure"/"NonSecure" and the port it was set from.
    source: Option<(Value, Value)>,
}

/// Never the value: a cookie printed in a log or an error says only which one it is.
impl std::fmt::Debug for Cookie {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Cookie({} on {}{})", self.name, self.domain, self.path)
    }
}

impl Cookie {
    fn from_cdp(v: &Value) -> Option<Self> {
        let expires = v["expires"].as_f64().filter(|e| *e > 0.0 && v["session"] != true);
        Some(Cookie {
            name: v["name"].as_str()?.to_string(),
            value: v["value"].as_str()?.to_string(),
            domain: v["domain"].as_str()?.to_string(),
            path: v["path"].as_str().unwrap_or("/").to_string(),
            expires,
            http_only: v["httpOnly"] == true,
            secure: v["secure"] == true,
            same_site: v["sameSite"].as_str().map(String::from),
            source: v.get("sourceScheme").map(|s| (s.clone(), v["sourcePort"].clone())),
        })
    }

    /// As `Storage.setCookies` takes it. `gone`: already expired, which deletes it.
    fn param(&self, gone: bool) -> Value {
        let mut p = json!({ "name": self.name, "value": if gone { "" } else { &self.value }, "domain": self.domain, "path": self.path, "httpOnly": self.http_only, "secure": self.secure });
        if let Some(same_site) = &self.same_site {
            p["sameSite"] = json!(same_site);
        }
        if gone {
            p["expires"] = json!(1);
        } else if let Some(expires) = self.expires {
            p["expires"] = json!(expires);
        }
        if let Some((scheme, port)) = &self.source {
            p["sourceScheme"] = scheme.clone();
            if port.is_i64() {
                p["sourcePort"] = port.clone();
            }
        }
        p
    }
}

/// A connection to a browser's DevTools, at the level of the browser (not of a page).
pub trait Devtools {
    /// Calls a method and waits for its answer; an error answer is an `Err`.
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String>;
}

/// The answer to call `id` among what a browser sends (events and other answers are passed by).
fn answer_of(message: &[u8], id: u64) -> Option<Result<Value, String>> {
    let v: Value = serde_json::from_slice(message).ok()?;
    if v["id"].as_u64() != Some(id) {
        return None;
    }
    // Only the protocol's own message: never anything of a cookie's.
    Some(match v.get("error") {
        Some(e) => Err(format!("DevTools: {}", e["message"].as_str().unwrap_or("error"))),
        None => Ok(v["result"].clone()),
    })
}

/// DevTools over a pipe (`--remote-debugging-pipe`): JSON messages, each ending in a NUL byte.
pub struct Pipe<R: Read, W: Write> {
    read: R,
    write: W,
    next: u64,
    buf: Vec<u8>,
}

impl<R: Read, W: Write> Pipe<R, W> {
    pub fn new(read: R, write: W) -> Self {
        Pipe { read, write, next: 0, buf: Vec::new() }
    }

    fn message(&mut self) -> Result<Vec<u8>, String> {
        let mut chunk = [0u8; 16384];
        loop {
            if let Some(end) = self.buf.iter().position(|b| *b == 0) {
                let rest = self.buf.split_off(end + 1);
                let mut message = std::mem::replace(&mut self.buf, rest);
                message.pop();
                return Ok(message);
            }
            // A browser's whole cookie jar is far below this.
            if self.buf.len() > 64 << 20 {
                return Err("DevTools answer too large".into());
            }
            match self.read.read(&mut chunk) {
                Ok(0) => return Err("브라우저가 끝났어요".into()),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}

impl<R: Read, W: Write> Pipe<R, W> {
    /// Sends a call without waiting for its answer.
    fn send(&mut self, method: &str, params: Value) -> Result<(), String> {
        self.next += 1;
        let mut out = json!({ "id": self.next, "method": method, "params": params }).to_string().into_bytes();
        out.push(0);
        self.write.write_all(&out).and_then(|_| self.write.flush()).map_err(|e| e.to_string())
    }
}

impl<R: Read, W: Write> Devtools for Pipe<R, W> {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.send(method, params)?;
        loop {
            if let Some(answer) = answer_of(&self.message()?, self.next) {
                return answer;
            }
        }
    }
}

/// DevTools of a browser on a local port, over its WebSocket (a task browser's window).
#[cfg(feature = "cdp")]
pub struct Socket {
    socket: tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<std::net::TcpStream>>,
    next: u64,
}

#[cfg(feature = "cdp")]
impl Socket {
    pub fn connect(port: u16) -> Result<Self, String> {
        let version: Value = serde_json::from_str(&crate::taskbrowser::devtools_get(port, "/json/version")?).map_err(|e| e.to_string())?;
        let url = version["webSocketDebuggerUrl"].as_str().ok_or("no browser endpoint")?;
        if !url.starts_with(&format!("ws://127.0.0.1:{port}/")) {
            return Err("the browser's endpoint is not on this computer's port".into());
        }
        let (socket, _) = tungstenite::connect(url).map_err(|e| e.to_string())?;
        if let tungstenite::stream::MaybeTlsStream::Plain(s) = socket.get_ref() {
            let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
        }
        Ok(Socket { socket, next: 0 })
    }
}

#[cfg(feature = "cdp")]
impl Devtools for Socket {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next += 1;
        let message = json!({ "id": self.next, "method": method, "params": params }).to_string();
        self.socket.send(tungstenite::Message::Text(message.into())).map_err(|e| e.to_string())?;
        loop {
            match self.socket.read().map_err(|e| e.to_string())? {
                tungstenite::Message::Text(text) => {
                    if let Some(answer) = answer_of(text.as_bytes(), self.next) {
                        return answer;
                    }
                }
                tungstenite::Message::Close(_) => return Err("브라우저가 끝났어요".into()),
                _ => {}
            }
        }
    }
}

/// The cookies of `site` in a browser. The browser hands over its whole jar; all but the site's
/// are dropped here at once.
pub fn site_cookies(browser: &mut dyn Devtools, site: &str) -> Result<Vec<Cookie>, String> {
    let all = browser.call("Storage.getCookies", json!({}))?;
    Ok(all["cookies"].as_array().into_iter().flatten().filter(|c| on_site(c["domain"].as_str().unwrap_or(""), site)).filter_map(Cookie::from_cdp).collect())
}

/// Puts cookies into a browser.
pub fn put(browser: &mut dyn Devtools, cookies: &[Cookie]) -> Result<(), String> {
    browser.call("Storage.setCookies", json!({ "cookies": cookies.iter().map(|c| c.param(false)).collect::<Vec<_>>() })).map(|_| ())
}

/// Deletes every cookie of `site` from a browser (set again as already expired, which is how the
/// browser deletes one), and checks they are gone. How many there were.
pub fn clear_site(browser: &mut dyn Devtools, site: &str) -> Result<usize, String> {
    let there = site_cookies(browser, site)?;
    if there.is_empty() {
        return Ok(0);
    }
    // Some browsers answer an expired cookie with an error though they deleted it: what counts
    // is what is left.
    let _ = browser.call("Storage.setCookies", json!({ "cookies": there.iter().map(|c| c.param(true)).collect::<Vec<_>>() }));
    let left = site_cookies(browser, site)?;
    if !left.is_empty() {
        return Err(format!("작업 브라우저에 {site} 쿠키가 {}개 남았어요", left.len()));
    }
    Ok(there.len())
}

/// Copies one site's cookies from one browser to another. How many.
pub fn copy_site(from: &mut dyn Devtools, to: &mut dyn Devtools, site: &str) -> Result<usize, String> {
    let cookies = site_cookies(from, site)?;
    if cookies.is_empty() {
        return Err(format!("개인 브라우저에 {site} 로그인이 없어요. 먼저 개인 브라우저에서 로그인해 주세요"));
    }
    put(to, &cookies)?;
    Ok(cookies.len())
}

// ------------------------------------------------------------------------------- What is lent

/// The sites lent to each task while Pado runs. Cloning gives another handle to the same list.
#[derive(Default, Clone)]
pub struct Loans(Arc<Mutex<HashMap<String, Vec<String>>>>);

impl Loans {
    /// Whether `host` is on a site lent to task `space`.
    pub fn is_lent(&self, space: &str, host: &str) -> bool {
        let site = site_of(host);
        self.0.lock().unwrap().get(space).is_some_and(|sites| sites.contains(&site))
    }

    /// The sites lent to task `space`, in order.
    pub fn sites(&self, space: &str) -> Vec<String> {
        self.0.lock().unwrap().get(space).cloned().unwrap_or_default()
    }

    /// What the gate asks to know whether a site is lent ([`crate::gate::Gate::set_lent`]).
    pub fn gate(&self) -> crate::gate::Lent {
        let loans = self.clone();
        Arc::new(move |space, host| loans.is_lent(space, host))
    }

    fn add(&self, space: &str, site: &str) {
        let mut all = self.0.lock().unwrap();
        let sites = all.entry(space.to_string()).or_default();
        if !sites.iter().any(|s| s == site) {
            sites.push(site.to_string());
            sites.sort();
        }
    }

    fn remove(&self, space: &str, site: &str) {
        let mut all = self.0.lock().unwrap();
        if let Some(sites) = all.get_mut(space) {
            sites.retain(|s| s != site);
            if sites.is_empty() {
                all.remove(space);
            }
        }
    }

    /// The task is gone, and its browser profile with it: its loans end.
    pub fn forget(&self, space: &str) {
        self.0.lock().unwrap().remove(space);
    }

    fn spaces(&self) -> Vec<String> {
        self.0.lock().unwrap().keys().cloned().collect()
    }
}

/// Where a task's loans are written down (the sites only).
fn record_file(host: &dyn Host, space: &str) -> Result<PathBuf, String> {
    Ok(crate::space::browser_dir(host, Some(space))?.join("lent.json"))
}

fn record(host: &dyn Host, loans: &Loans, space: &str) -> Result<(), String> {
    let file = record_file(host, space)?;
    let sites = loans.sites(space);
    if sites.is_empty() {
        let _ = std::fs::remove_file(&file);
        return Ok(());
    }
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(file, serde_json::to_string(&sites).unwrap_or_default()).map_err(|e| e.to_string())
}

// ------------------------------------------------------------------------------- The browsers

/// The personal browser's profile, which the storage rules keep (storage.rs `OWN_PROFILES`).
pub fn personal_profile(host: &dyn Host) -> Result<PathBuf, String> {
    Ok(crate::space::browser_dir(host, Some("personal"))?.join("profile"))
}

/// The personal browser's arguments: its own profile, never the user's account, and no DevTools
/// port of any kind.
fn personal_args(profile: &Path, page: &str) -> Vec<String> {
    vec![
        format!("--user-data-dir={}", profile.display()),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-features=msImplicitSignin".into(),
        "--disable-sync".into(),
        page.into(),
    ]
}

/// A profile read through a pipe for a moment: windowless, nothing fetched, nothing it could be
/// driven by but the pipe.
fn piped_args(profile: &Path) -> Vec<String> {
    vec![
        format!("--user-data-dir={}", profile.display()),
        "--remote-debugging-pipe".into(),
        // Edge otherwise starts itself again through a compatibility layer, and the process
        // holding the pipe ends at once (seen with Edge 157, 2026-11-20).
        "--edge-skip-compat-layer-relaunch".into(),
        "--headless=new".into(),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--disable-component-update".into(),
        "--disable-features=msImplicitSignin".into(),
        "--disable-sync".into(),
        "--disable-extensions".into(),
        "--mute-audio".into(),
        "about:blank".into(),
    ]
}

/// Opens Pado's personal browser at a site, for the user to sign in there. It is the user's to
/// close.
// NET: the personal browser opens the site the user signs in to (the browser fetches it, Pado
// doesn't).
pub fn open_personal(host: &dyn Host, address: &str) -> Result<(), String> {
    let page = match address.trim() {
        "" => "about:blank".to_string(),
        _ => format!("https://{}/", site_for(address)?),
    };
    let program = crate::taskbrowser::edge().ok_or("Microsoft Edge를 찾지 못했어요. 개인 브라우저는 Edge로 띄워요")?;
    let profile = personal_profile(host)?;
    std::fs::create_dir_all(&profile).map_err(|e| e.to_string())?;
    std::process::Command::new(program).args(personal_args(&profile, &page)).spawn().map(|_| ()).map_err(|e| format!("개인 브라우저를 띄우지 못했어요: {e}"))
}

/// Whether a browser has the profile open now (it keeps `lockfile` open; one left behind by a
/// browser that ended can be deleted).
fn in_use(profile: &Path) -> bool {
    let lock = profile.join("lockfile");
    lock.exists() && std::fs::remove_file(&lock).is_err()
}

/// A browser started on a profile with DevTools on a pipe, closed when this is dropped.
pub struct Piped {
    pipe: Pipe<std::fs::File, std::fs::File>,
    pid: u32,
    done: Arc<std::sync::atomic::AtomicBool>,
}

impl Devtools for Piped {
    fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.pipe.call(method, params)
    }
}

impl Drop for Piped {
    fn drop(&mut self) {
        self.done.store(true, std::sync::atomic::Ordering::Relaxed);
        // Not waited for: it may end before it answers.
        let _ = self.pipe.send("Browser.close", json!({}));
        #[cfg(windows)]
        pipe::end(self.pid);
        #[cfg(not(windows))]
        let _ = self.pid;
    }
}

/// Starts Edge on `profile` with DevTools on a pipe. Fails when a browser has the profile open.
fn piped(profile: &Path) -> Result<Piped, String> {
    if in_use(profile) {
        return Err("브라우저 창이 열려 있어요".into());
    }
    let program = crate::taskbrowser::edge().ok_or("Microsoft Edge를 찾지 못했어요")?;
    #[cfg(windows)]
    {
        let (read, write, pid) = pipe::spawn(&program, &piped_args(profile))?;
        // A browser that stops answering is ended, which ends the pipe and whatever waits on it.
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let watching = done.clone();
        std::thread::spawn(move || {
            for _ in 0..150 {
                std::thread::sleep(Duration::from_millis(200));
                if watching.load(std::sync::atomic::Ordering::Relaxed) {
                    return;
                }
            }
            pipe::end(pid);
        });
        let mut browser = Piped { pipe: Pipe::new(read, write), pid, done };
        // Ready when it answers; one that handed over to another browser on the profile ends
        // instead, and the pipe with it.
        browser.call("Browser.getVersion", json!({}))?;
        Ok(browser)
    }
    #[cfg(not(windows))]
    {
        let _ = program;
        Err("로그인 빌려주기는 아직 Windows에서만 돼요".into())
    }
}

/// A child process with two pipes as its descriptors 3 and 4, the way Chromium reads
/// `--remote-debugging-pipe`, and no other handle of Pado's.
#[cfg(windows)]
mod pipe {
    use std::ffi::c_void;
    use std::os::windows::io::FromRawHandle;
    use std::path::Path;

    type Handle = isize;
    #[repr(C)]
    struct SecurityAttributes {
        length: u32,
        descriptor: *mut c_void,
        inherit: i32,
    }
    #[repr(C)]
    struct StartupInfo {
        cb: u32,
        reserved: *mut u16,
        desktop: *mut u16,
        title: *mut u16,
        x: u32,
        y: u32,
        x_size: u32,
        y_size: u32,
        x_chars: u32,
        y_chars: u32,
        fill: u32,
        flags: u32,
        show: u16,
        cb_reserved2: u16,
        reserved2: *mut u8,
        stdin: Handle,
        stdout: Handle,
        stderr: Handle,
    }
    #[repr(C)]
    struct StartupInfoEx {
        info: StartupInfo,
        attributes: *mut c_void,
    }
    #[repr(C)]
    #[derive(Default)]
    struct ProcessInformation {
        process: Handle,
        thread: Handle,
        pid: u32,
        tid: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreatePipe(read: *mut Handle, write: *mut Handle, attributes: *const SecurityAttributes, size: u32) -> i32;
        fn SetHandleInformation(handle: Handle, mask: u32, flags: u32) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
        fn InitializeProcThreadAttributeList(list: *mut c_void, count: u32, flags: u32, size: *mut usize) -> i32;
        fn UpdateProcThreadAttribute(list: *mut c_void, flags: u32, attribute: usize, value: *const c_void, size: usize, previous: *mut c_void, returned: *mut usize) -> i32;
        fn DeleteProcThreadAttributeList(list: *mut c_void);
        fn CreateProcessW(app: *const u16, command: *mut u16, pa: *const c_void, ta: *const c_void, inherit: i32, flags: u32, env: *const c_void, dir: *const u16, info: *const StartupInfoEx, out: *mut ProcessInformation) -> i32;
        fn WaitForSingleObject(handle: Handle, ms: u32) -> u32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
    }
    const HANDLE_FLAG_INHERIT: u32 = 1;
    const PROC_THREAD_ATTRIBUTE_HANDLE_LIST: usize = 0x20002;
    const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const SYNCHRONIZE: u32 = 0x0010_0000;
    /// The C runtime's marks for a descriptor that is open and a pipe.
    const FOPEN_PIPE: u8 = 0x01 | 0x08;

    /// One argument as Windows splits a command line back.
    fn quote(arg: &str) -> String {
        if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
            return arg.to_string();
        }
        let mut out = String::from("\"");
        let mut slashes = 0;
        for ch in arg.chars() {
            match ch {
                '\\' => slashes += 1,
                '"' => {
                    out.push_str(&"\\".repeat(slashes * 2 + 1));
                    slashes = 0;
                }
                _ => {
                    out.push_str(&"\\".repeat(slashes));
                    slashes = 0;
                }
            }
            if ch != '\\' {
                out.push(ch);
            }
        }
        out.push_str(&"\\".repeat(slashes * 2));
        out.push('"');
        out
    }

    /// Starts `program`; Pado's ends of the pipes (what it reads from the child, what it writes to
    /// it) and the child's id.
    pub fn spawn(program: &Path, args: &[String]) -> Result<(std::fs::File, std::fs::File, u32), String> {
        let attributes = SecurityAttributes { length: std::mem::size_of::<SecurityAttributes>() as u32, descriptor: std::ptr::null_mut(), inherit: 1 };
        let (mut child_in, mut to_child, mut from_child, mut child_out) = (0, 0, 0, 0);
        // Safety: each call writes two handles; the attributes outlive it.
        unsafe {
            if CreatePipe(&mut child_in, &mut to_child, &attributes, 0) == 0 {
                return Err("파이프를 만들지 못했어요".into());
            }
            if CreatePipe(&mut from_child, &mut child_out, &attributes, 0) == 0 {
                CloseHandle(child_in);
                CloseHandle(to_child);
                return Err("파이프를 만들지 못했어요".into());
            }
            // Pado's own ends stay with Pado.
            SetHandleInformation(to_child, HANDLE_FLAG_INHERIT, 0);
            SetHandleInformation(from_child, HANDLE_FLAG_INHERIT, 0);
        }
        // Descriptors 0–4 for the C runtime: three closed, then the two pipes.
        let mut fds = Vec::with_capacity(4 + 5 + 5 * 8);
        fds.extend_from_slice(&5i32.to_le_bytes());
        fds.extend_from_slice(&[0, 0, 0, FOPEN_PIPE, FOPEN_PIPE]);
        for handle in [-1isize, -1, -1, child_in, child_out] {
            fds.extend_from_slice(&handle.to_le_bytes());
        }
        // Only these two are inherited, whatever else Pado has open that could be.
        let inherited = [child_in, child_out];
        let mut size = 0usize;
        let result = unsafe {
            InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut size);
            let mut list = vec![0u8; size];
            let list = list.as_mut_ptr() as *mut c_void;
            let made = InitializeProcThreadAttributeList(list, 1, 0, &mut size) != 0
                && UpdateProcThreadAttribute(list, 0, PROC_THREAD_ATTRIBUTE_HANDLE_LIST, inherited.as_ptr() as *const c_void, std::mem::size_of_val(&inherited), std::ptr::null_mut(), std::ptr::null_mut()) != 0;
            let result = if made {
                let info = StartupInfoEx {
                    info: StartupInfo {
                        cb: std::mem::size_of::<StartupInfoEx>() as u32,
                        reserved: std::ptr::null_mut(),
                        desktop: std::ptr::null_mut(),
                        title: std::ptr::null_mut(),
                        x: 0,
                        y: 0,
                        x_size: 0,
                        y_size: 0,
                        x_chars: 0,
                        y_chars: 0,
                        fill: 0,
                        flags: 0,
                        show: 0,
                        cb_reserved2: fds.len() as u16,
                        reserved2: fds.as_mut_ptr(),
                        stdin: 0,
                        stdout: 0,
                        stderr: 0,
                    },
                    attributes: list,
                };
                let line = std::iter::once(program.to_string_lossy().into_owned()).chain(args.iter().cloned()).map(|a| quote(&a)).collect::<Vec<_>>().join(" ");
                let mut line: Vec<u16> = line.encode_utf16().chain([0]).collect();
                let mut out = ProcessInformation::default();
                let ok = CreateProcessW(std::ptr::null(), line.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 1, EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW, std::ptr::null(), std::ptr::null(), &info, &mut out) != 0;
                ok.then(|| {
                    CloseHandle(out.thread);
                    CloseHandle(out.process);
                    out.pid
                })
            } else {
                None
            };
            if made {
                DeleteProcThreadAttributeList(list);
            }
            // The child has its own copies now (or there is no child).
            CloseHandle(child_in);
            CloseHandle(child_out);
            result
        };
        match result {
            // Safety: both handles are Pado's own and owned by the files from here on.
            Some(pid) => Ok(unsafe { (std::fs::File::from_raw_handle(from_child as _), std::fs::File::from_raw_handle(to_child as _), pid) }),
            None => {
                unsafe {
                    CloseHandle(to_child);
                    CloseHandle(from_child);
                }
                Err("브라우저를 띄우지 못했어요".into())
            }
        }
    }

    /// Waits a moment for the browser to end by itself, then ends it and what it started.
    pub fn end(pid: u32) {
        // Safety: a handle of our own, closed below.
        let process = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
        if process != 0 {
            let ended = unsafe { WaitForSingleObject(process, 5000) } == 0;
            unsafe { CloseHandle(process) };
            if ended {
                return;
            }
        }
        let _ = crate::proc::hidden_command("taskkill").args(["/PID", &pid.to_string(), "/T", "/F"]).output();
    }

    #[cfg(test)]
    #[test]
    fn arguments_reach_the_child_whole() {
        assert_eq!(quote("--headless=new"), "--headless=new");
        assert_eq!(quote(r"--user-data-dir=C:\My Data\profile"), r#""--user-data-dir=C:\My Data\profile""#);
        assert_eq!(quote(r"C:\a b\"), r#""C:\a b\\""#);
        assert_eq!(quote(""), r#""""#);
    }
}

/// A task's browser to work on: its window when it is open, otherwise its profile for a moment.
fn task_browser(host: &dyn Host, browsers: &Browsers, space: &str) -> Result<Box<dyn Devtools>, String> {
    #[cfg(feature = "cdp")]
    if let Some(port) = crate::taskbrowser::port(browsers, space) {
        return Ok(Box::new(Socket::connect(port)?));
    }
    #[cfg(not(feature = "cdp"))]
    let _ = browsers;
    let profile = crate::space::browser_dir(host, Some(space))?.join("profile");
    if !profile.exists() {
        return Err("no profile".into());
    }
    piped(&profile).map(|b| Box::new(b) as Box<dyn Devtools>).map_err(|e| format!("작업 브라우저를 열지 못했어요: {e}"))
}

fn task_id(space: &str) -> Result<(), String> {
    crate::space::check_id(space)?;
    if matches!(space, "personal" | "shared") {
        return Err(format!("잘못된 작업 공간 이름: {space}"));
    }
    Ok(())
}

/// Lends the personal browser's login on the site of `address` to task `space`: the personal
/// browser is read for a moment (its window must be closed), and the site's cookies go into the
/// task's browser, whose window opens. The site and how many cookies. Waits on browsers: call off
/// the UI thread.
#[cfg(feature = "cdp")]
pub fn lend(host: &dyn Host, browsers: &Browsers, loans: &Loans, space: &str, address: &str) -> Result<(String, usize), String> {
    task_id(space)?;
    let site = site_for(address)?;
    let profile = personal_profile(host)?;
    if !profile.join("Default").exists() {
        return Err(format!("개인 브라우저에 {site} 로그인이 없어요. 먼저 개인 브라우저에서 로그인해 주세요"));
    }
    if in_use(&profile) {
        return Err("개인 브라우저 창을 닫고 다시 해 주세요. 열려 있는 동안에는 읽을 수 없어요".into());
    }
    let port = crate::taskbrowser::ensure(host, browsers, space)?;
    let mut task = Socket::connect(port)?;
    let count = {
        let mut personal = piped(&profile).map_err(|e| format!("개인 브라우저를 읽지 못했어요: {e}"))?;
        copy_site(&mut personal, &mut task, &site)?
        // The personal browser closes here.
    };
    loans.add(space, &site);
    record(host, loans, space)?;
    Ok((site, count))
}

/// Takes a lent site back: its cookies leave the task's browser. How many there were. Waits on
/// browsers: call off the UI thread.
pub fn take_back(host: &dyn Host, browsers: &Browsers, loans: &Loans, space: &str, site: &str) -> Result<usize, String> {
    task_id(space)?;
    let count = match task_browser(host, browsers, space) {
        Ok(mut browser) => clear_site(&mut *browser, site)?,
        // Nothing to take back from a profile that is not there.
        Err(e) if e == "no profile" => 0,
        Err(e) => return Err(e),
    };
    loans.remove(space, site);
    record(host, loans, space)?;
    Ok(count)
}

/// Takes back every loan: Pado is ending. What could not be taken back stays written down for
/// [`sweep`].
pub fn take_back_all(host: &dyn Host, browsers: &Browsers, loans: &Loans) {
    for space in loans.spaces() {
        for site in loans.sites(&space) {
            if let Err(e) = take_back(host, browsers, loans, &space, &site) {
                eprintln!("login lent to {space} on {site}: {e}");
            }
        }
    }
}

/// Takes back loans written down by a Pado that ended without taking them back: run once when
/// a shell starts, off the UI thread. A task whose browser is open now is left for next time.
pub fn sweep(host: &dyn Host, browsers: &Browsers, loans: &Loans) {
    let Ok(base) = host.data_dir().map(|d| d.join("browser")) else { return };
    let Ok(dirs) = std::fs::read_dir(&base) else { return };
    for dir in dirs.flatten() {
        let space = dir.file_name().to_string_lossy().into_owned();
        let Ok(text) = std::fs::read_to_string(dir.path().join("lent.json")) else { continue };
        if task_id(&space).is_err() || !loans.sites(&space).is_empty() || crate::taskbrowser::port(browsers, &space).is_some() {
            continue;
        }
        let sites: Vec<String> = serde_json::from_str(&text).unwrap_or_default();
        // Written down again for each site, so these are lent until each is taken back.
        for site in &sites {
            loans.add(&space, site);
        }
        for site in &sites {
            if let Err(e) = take_back(host, browsers, loans, &space, site) {
                eprintln!("login left lent to {space} on {site}: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sites_of_hosts_and_addresses() {
        assert_eq!(site_of("www.github.com"), "github.com");
        assert_eq!(site_of("shop.example.co.kr"), "example.co.kr");
        assert_eq!(site_of("localhost"), "localhost");
        assert_eq!(site_of("GitHub.com."), "github.com");
        assert_eq!(site_for("https://accounts.google.com/signin?x=1").unwrap(), "google.com");
        assert_eq!(site_for("github.com").unwrap(), "github.com");
        for bad in ["file:///C:/x", "http://localhost:3000/", "http://127.0.0.1/", "https://intranet/", "", "javascript:alert(1)"] {
            assert!(site_for(bad).is_err(), "{bad}");
        }
        assert!(on_site(".github.com", "github.com") && on_site("api.github.com", "github.com"));
        assert!(!on_site("notgithub.com", "github.com") && !on_site("github.com.evil.io", "github.com"));
    }

    /// A name others register under is not one site: lending "me.github.io" or "shop.co.nz" lends
    /// that one, never every site under "github.io" or "co.nz".
    #[test]
    fn a_shared_name_is_never_lent_whole() {
        assert_eq!(site_of("me.github.io"), "me.github.io");
        assert_eq!(site_of("www.shop.co.nz"), "shop.co.nz");
        assert_eq!(site_of("a.b.example.com.sg"), "example.com.sg");
        assert_eq!(site_of("app.vercel.app"), "app.vercel.app");
        assert_eq!(site_of("t.co"), "t.co");
        assert_eq!(site_of("go.dev"), "go.dev");
        assert_eq!(site_for("https://me.github.io/blog").unwrap(), "me.github.io");
        for bad in ["github.io", "https://co.nz/", "com.sg", "vercel.app", "http://co.kr"] {
            assert!(site_for(bad).is_err(), "{bad}");
        }
        let personal = Jar(vec![cookie("sid", "mine", "me.github.io"), cookie("sid", "theirs", "you.github.io"), cookie("sid", "bank", ".bank.co.nz"), cookie("sid", "shop", ".shop.co.nz")]);
        let (mut from, personal_thread) = fake_pipe(personal);
        let (mut to, task_thread) = fake_pipe(Jar(vec![]));
        assert_eq!(copy_site(&mut from, &mut to, &site_for("me.github.io").unwrap()).unwrap(), 1);
        assert_eq!(copy_site(&mut from, &mut to, &site_for("www.shop.co.nz").unwrap()).unwrap(), 1);
        drop((from, to));
        personal_thread.join().unwrap();
        let mut lent: Vec<String> = task_thread.join().unwrap().0.iter().map(|c| c["domain"].as_str().unwrap().to_string()).collect();
        lent.sort();
        assert_eq!(lent, [".shop.co.nz", "me.github.io"]);
        let loans = Loans::default();
        loans.add("t1", "me.github.io");
        assert!(loans.is_lent("t1", "me.github.io") && !loans.is_lent("t1", "you.github.io"));
    }

    #[test]
    fn the_personal_browser_has_no_way_in() {
        let profile = Path::new("C:/data/browser/personal/profile");
        let open = personal_args(profile, "https://github.com/");
        assert!(!open.iter().any(|a| a.contains("remote-debugging")), "the personal browser must not have a DevTools port");
        assert!(open.contains(&"--disable-features=msImplicitSignin".to_string()) && open.contains(&"--disable-sync".to_string()));
        assert_eq!(open.last().map(String::as_str), Some("https://github.com/"));
        // Read only through a pipe: no port, no window.
        let read = piped_args(profile);
        assert!(read.contains(&"--remote-debugging-pipe".to_string()) && read.contains(&"--headless=new".to_string()));
        assert!(!read.iter().any(|a| a.contains("remote-debugging-port") || a.contains("remote-allow-origins")));
    }

    #[test]
    fn a_cookie_never_shows_its_value() {
        let c = Cookie::from_cdp(&json!({"name": "sid", "value": "s3cr3t", "domain": ".github.com", "path": "/", "expires": -1, "session": true})).unwrap();
        assert_eq!(c.expires, None);
        assert!(!format!("{c:?}").contains("s3cr3t"));
        assert_eq!(c.param(true)["expires"], 1);
        assert_eq!(c.param(true)["value"], "");
    }

    /// A browser's DevTools for tests: a cookie jar that answers what Pado calls.
    pub(super) struct Jar(pub Vec<Value>);

    impl Jar {
        pub fn answer(&mut self, request: &Value) -> Value {
            let id = request["id"].clone();
            let result = match request["method"].as_str().unwrap_or("") {
                "Storage.getCookies" => json!({ "cookies": self.0 }),
                "Storage.setCookies" => {
                    for c in request["params"]["cookies"].as_array().into_iter().flatten() {
                        let same = |x: &Value| x["name"] == c["name"] && x["domain"] == c["domain"] && x["path"] == c["path"];
                        self.0.retain(|x| !same(x));
                        // Set as already expired: deleted, and the browser says so.
                        if c["expires"].as_f64().is_some_and(|e| e > 0.0 && e < 1e9) {
                            continue;
                        }
                        let mut stored = c.clone();
                        stored["session"] = json!(c.get("expires").is_none());
                        self.0.push(stored);
                    }
                    json!({})
                }
                "Browser.getVersion" => json!({ "product": "Fake/1" }),
                _ => return json!({ "id": id, "error": { "message": "unknown" } }),
            };
            json!({ "id": id, "result": result })
        }
    }

    fn cookie(name: &str, value: &str, domain: &str) -> Value {
        json!({ "name": name, "value": value, "domain": domain, "path": "/", "expires": 2_000_000_000.0, "httpOnly": true, "secure": true, "session": false, "sameSite": "Lax", "sourceScheme": "Secure", "sourcePort": 443 })
    }

    /// A fake browser on a pipe, in a thread: events between answers, as a real one sends.
    fn fake_pipe(jar: Jar) -> (Pipe<std::io::PipeReader, std::io::PipeWriter>, std::thread::JoinHandle<Jar>) {
        let (from_pado, pado_writes) = std::io::pipe().unwrap();
        let (pado_reads, to_pado) = std::io::pipe().unwrap();
        let thread = std::thread::spawn(move || {
            let (mut jar, mut to_pado, mut reader) = (jar, to_pado, Pipe::new(from_pado, std::io::sink()));
            while let Ok(message) = reader.message() {
                let request: Value = serde_json::from_slice(&message).unwrap();
                let mut out = json!({ "method": "Target.targetCreated", "params": {} }).to_string().into_bytes();
                out.push(0);
                out.extend(jar.answer(&request).to_string().into_bytes());
                out.push(0);
                to_pado.write_all(&out).unwrap();
            }
            jar
        });
        (Pipe::new(pado_reads, pado_writes), thread)
    }

    #[test]
    fn only_the_lent_sites_cookies_are_copied_and_taken_back() {
        let personal = Jar(vec![cookie("sid", "github-secret", ".github.com"), cookie("tok", "api-secret", "api.github.com"), cookie("sid", "bank-secret", ".mybank.co.kr"), cookie("x", "evil", "github.com.evil.io")]);
        let task = Jar(vec![cookie("pref", "dark", ".example.com")]);
        let (mut from, personal_thread) = fake_pipe(personal);
        let (mut to, task_thread) = fake_pipe(task);
        assert_eq!(copy_site(&mut from, &mut to, "github.com").unwrap(), 2);
        // Nothing of another site's, and nothing at all when the personal browser has no login there.
        assert!(copy_site(&mut from, &mut to, "nologin.com").unwrap_err().contains("nologin.com"));
        let names: Vec<(String, String)> = site_cookies(&mut to, "github.com").unwrap().iter().map(|c| (c.name.clone(), c.domain.clone())).collect();
        assert_eq!(names, vec![("sid".to_string(), ".github.com".to_string()), ("tok".into(), "api.github.com".into())]);
        assert!(site_cookies(&mut to, "mybank.co.kr").unwrap().is_empty() && site_cookies(&mut to, "evil.io").unwrap().is_empty());
        // Taken back: the site's cookies leave, the task's own stay.
        assert_eq!(clear_site(&mut to, "github.com").unwrap(), 2);
        assert_eq!(clear_site(&mut to, "github.com").unwrap(), 0);
        drop((from, to));
        let (personal, task) = (personal_thread.join().unwrap(), task_thread.join().unwrap());
        assert_eq!(personal.0.len(), 4, "the personal browser is only read");
        assert_eq!(task.0.len(), 1);
        assert_eq!(task.0[0]["domain"], ".example.com");
    }

    #[test]
    fn a_browser_that_ends_or_refuses_is_an_error() {
        let (pado_reads, browser_writes) = std::io::pipe().unwrap();
        drop(browser_writes);
        let mut gone = Pipe::new(pado_reads, std::io::sink());
        assert!(gone.call("Storage.getCookies", json!({})).is_err());
        let (mut browser, thread) = fake_pipe(Jar(vec![]));
        assert!(browser.call("Nothing.here", json!({})).unwrap_err().contains("unknown"));
        drop(browser);
        thread.join().unwrap();
    }

    /// The same over a task browser's WebSocket: a fake DevTools server on a local port.
    #[cfg(feature = "cdp")]
    #[test]
    fn a_task_browser_window_is_reached_over_its_port() {
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let mut jar = Jar(vec![cookie("pref", "dark", ".example.com")]);
            for stream in listener.incoming().flatten() {
                // The request may come in pieces: look until its head is all there.
                let mut first = [0u8; 1024];
                let mut n = 0;
                for _ in 0..200 {
                    n = stream.peek(&mut first).unwrap();
                    if first[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                if String::from_utf8_lossy(&first[..n]).starts_with("GET /json/version") {
                    let body = json!({ "webSocketDebuggerUrl": format!("ws://127.0.0.1:{port}/devtools/browser/x") }).to_string();
                    let mut stream = stream;
                    let mut buf = [0u8; 1024];
                    let _ = stream.read(&mut buf);
                    write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
                    continue;
                }
                let mut ws = tungstenite::accept(stream).unwrap();
                while let Ok(tungstenite::Message::Text(text)) = ws.read() {
                    let request: Value = serde_json::from_str(&text).unwrap();
                    ws.send(tungstenite::Message::Text(jar.answer(&request).to_string().into())).unwrap();
                }
                return jar;
            }
            jar
        });
        let mut task = Socket::connect(port).unwrap();
        let (mut personal, personal_thread) = fake_pipe(Jar(vec![cookie("sid", "s", ".github.com"), cookie("sid", "b", ".mybank.co.kr")]));
        assert_eq!(copy_site(&mut personal, &mut task, "github.com").unwrap(), 1);
        assert_eq!(site_cookies(&mut task, "github.com").unwrap().len(), 1);
        assert_eq!(clear_site(&mut task, "github.com").unwrap(), 1);
        drop((task, personal));
        personal_thread.join().unwrap();
        let jar = server.join().unwrap();
        assert_eq!(jar.0.len(), 1);
    }

    #[test]
    fn loans_are_by_task_and_site_and_written_without_cookies() {
        let host = crate::DirHost(std::env::temp_dir().join(format!("pado-browserlogin-{}", std::process::id())));
        let loans = Loans::default();
        loans.add("t1", "github.com");
        assert!(loans.is_lent("t1", "api.github.com") && loans.is_lent("t1", "github.com"));
        assert!(!loans.is_lent("t2", "github.com") && !loans.is_lent("t1", "example.com"));
        record(&host, &loans, "t1").unwrap();
        let written = std::fs::read_to_string(record_file(&host, "t1").unwrap()).unwrap();
        assert_eq!(written, r#"["github.com"]"#);
        // Taken back with no browser profile there: nothing to delete, and the loan ends.
        assert_eq!(take_back(&host, &Browsers::default(), &loans, "t1", "github.com").unwrap(), 0);
        assert!(!loans.is_lent("t1", "github.com") && !record_file(&host, "t1").unwrap().exists());
        assert!(take_back(&host, &Browsers::default(), &loans, "personal", "github.com").is_err());
        assert!(take_back(&host, &Browsers::default(), &loans, "../x", "github.com").is_err());
        loans.add("t3", "github.com");
        loans.forget("t3");
        assert!(loans.sites("t3").is_empty());
        let _ = std::fs::remove_dir_all(&host.0);
    }

    /// Reads and writes a real Edge profile through the pipe: a cookie put in stays after the
    /// browser ends, is read back with only its site's, and is deleted when taken back. Starts
    /// Edge (no window), so not run by default: `cargo test --features cdp -- --ignored real_edge`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn real_edge_profile_is_read_through_a_pipe() {
        let dir = std::env::temp_dir().join(format!("pado-browserlogin-edge-{}", std::process::id()));
        let profile = dir.join("profile");
        std::fs::create_dir_all(&profile).unwrap();
        let wanted = [cookie("sid", "github-secret", ".github.com"), cookie("sid", "bank-secret", ".mybank.co.kr")];
        {
            let mut edge = piped(&profile).unwrap();
            put(&mut edge, &wanted.iter().filter_map(Cookie::from_cdp).collect::<Vec<_>>()).unwrap();
        }
        // The profile is free again once the browser has ended.
        std::thread::sleep(Duration::from_secs(1));
        assert!(!in_use(&profile), "the browser is still running");
        {
            let mut edge = piped(&profile).unwrap();
            let read = site_cookies(&mut edge, "github.com").unwrap();
            assert_eq!(read.len(), 1);
            assert_eq!(read[0].value, "github-secret");
            assert_eq!(clear_site(&mut edge, "github.com").unwrap(), 1);
            assert_eq!(site_cookies(&mut edge, "mybank.co.kr").unwrap().len(), 1);
        }
        std::thread::sleep(Duration::from_secs(1));
        {
            let mut edge = piped(&profile).unwrap();
            assert!(site_cookies(&mut edge, "github.com").unwrap().is_empty(), "taken back, yet still there");
        }
        std::thread::sleep(Duration::from_secs(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The whole loan with real Edge: a login in the personal profile is lent to a task whose
    /// browser window opens, is there and nowhere else, and is gone when taken back; with the
    /// personal browser's window open, nothing is read. Opens windows, so not run by default:
    /// `cargo test --features cdp -- --ignored real_edge_loan`.
    #[cfg(all(windows, feature = "cdp"))]
    #[test]
    #[ignore]
    fn real_edge_loan_end_to_end() {
        let host = crate::DirHost(std::env::temp_dir().join(format!("pado-browserlogin-loan-{}", std::process::id())));
        let profile = personal_profile(&host).unwrap();
        std::fs::create_dir_all(&profile).unwrap();
        {
            let mut edge = piped(&profile).unwrap();
            let signed_in = [cookie("sid", "github-secret", ".github.com"), cookie("sid", "bank-secret", ".mybank.co.kr")];
            put(&mut edge, &signed_in.iter().filter_map(Cookie::from_cdp).collect::<Vec<_>>()).unwrap();
        }
        std::thread::sleep(Duration::from_secs(1));
        let (browsers, loans) = (Browsers::default(), Loans::default());
        let result = (|| -> Result<(), String> {
            let (site, n) = lend(&host, &browsers, &loans, "loan-test", "https://github.com/login")?;
            assert_eq!((site.as_str(), n), ("github.com", 1));
            assert!(loans.is_lent("loan-test", "github.com") && record_file(&host, "loan-test")?.exists());
            let mut task = Socket::connect(crate::taskbrowser::port(&browsers, "loan-test").ok_or("no task browser")?)?;
            assert_eq!(site_cookies(&mut task, "github.com")?.len(), 1);
            assert!(site_cookies(&mut task, "mybank.co.kr")?.is_empty(), "another site's login was copied");
            assert_eq!(take_back(&host, &browsers, &loans, "loan-test", "github.com")?, 1);
            assert!(site_cookies(&mut task, "github.com")?.is_empty() && !loans.is_lent("loan-test", "github.com"));
            assert!(!record_file(&host, "loan-test")?.exists());
            // The personal browser's window open: it is not read.
            open_personal(&host, "")?;
            std::thread::sleep(Duration::from_secs(3));
            let refused = lend(&host, &browsers, &loans, "loan-test", "github.com").unwrap_err();
            assert!(refused.contains("개인 브라우저 창을 닫고"), "{refused}");
            Ok(())
        })();
        crate::taskbrowser::close(&browsers, "loan-test");
        let _ = crate::proc::hidden_command("powershell").args(["-NoProfile", "-Command", &format!("Get-CimInstance Win32_Process -Filter \"name='msedge.exe'\" | Where-Object {{ $_.CommandLine -like '*{}*' }} | ForEach-Object {{ Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }}", host.0.display())]).output();
        std::thread::sleep(Duration::from_secs(2));
        let _ = std::fs::remove_dir_all(&host.0);
        result.unwrap();
    }

    /// The gate asks on a lent site whatever the policy, every time, and only there.
    #[test]
    fn the_gate_always_asks_on_a_lent_site() {
        use crate::gate::{self, Level, Policy};
        use std::io::{BufRead, BufReader};
        let host = Arc::new(crate::DirHost(std::env::temp_dir().join(format!("pado-browserlogin-gate-{}", std::process::id()))));
        // The loosest policy: only danger is asked about, so submitting is not.
        gate::policy_store(&*host, &Policy { ask_at: Level::Danger, block_at: None }).unwrap();
        let g = gate::Gate::default();
        let loans = Loans::default();
        loans.add("t1", "example.com");
        g.set_lent(loans.gate());
        let (port, token) = gate::ensure(host.clone(), &g).unwrap();
        let ask = |host_name: &str, rule: &str| {
            let line = json!({ "token": token, "space": "t1", "subject": "\"주문\" 누르기", "place": format!("https://{host_name}/cart"), "host": host_name, "findings": [{ "level": "warn", "rule": rule, "text": "x" }] }).to_string();
            std::thread::spawn(move || {
                let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
                writeln!(s, "{line}").unwrap();
                let mut answer = String::new();
                BufReader::new(s).read_line(&mut answer).unwrap();
                serde_json::from_str::<Value>(&answer).unwrap()["allow"] == true
            })
        };
        let waiting = |g: &gate::Gate| {
            for _ in 0..100 {
                if let Some(r) = gate::pending(g, "t1").pop() {
                    return r;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
            panic!("the gate did not ask");
        };
        for rule in ["submit", "irreversible", "upload", "script"] {
            let held = ask("shop.example.com", rule);
            let question = waiting(&g);
            assert!(question.findings.iter().any(|f| f.rule == "lent-login"));
            // "Don't ask again" is not for a lent site: the same action is asked about again.
            gate::answer(&*host, &g, &question.id, true, true).unwrap();
            assert!(held.join().unwrap());
            let held = ask("shop.example.com", rule);
            let again = waiting(&g);
            gate::answer(&*host, &g, &again.id, false, false).unwrap();
            assert!(!held.join().unwrap(), "{rule}");
        }
        // Elsewhere the policy decides: not asked.
        assert!(ask("other.com", "submit").join().unwrap());
        // Taken back: the site goes back to the policy.
        loans.remove("t1", "example.com");
        assert!(ask("shop.example.com", "submit").join().unwrap());
        assert!(gate::pending(&g, "t1").is_empty());
        let _ = std::fs::remove_dir_all(&host.0);
    }
}
