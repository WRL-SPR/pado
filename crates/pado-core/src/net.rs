//! Offline mode (for networks cut off from the internet): one gate every connection Pado opens
//! itself goes through. With `pado.network.offline` on, [`allow`] lets through only this computer
//! (`localhost`, `127.0.0.1`, `::1`) and the private addresses the user listed under
//! `pado.network.allow`; anything else is refused before a socket is opened.
//!
//! What goes through it: remote AI providers, the MCP Registry and npm/PyPI version checks, GitHub
//! (skills, marketplaces), the desktop tool's download, and the downloads Pado starts through npm.
//! What it can't stop: an agent's own program (Claude Code, Codex…) talks to its company itself;
//! the shells warn before one starts ([`agent_reaches_out`]).
//!
//! The state is read from `settings.json` ([`load`]) and kept here, so a call site needs no
//! settings of its own.
use std::net::IpAddr;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, RwLock};

/// On: nothing off this computer and the allowed list is connected to.
pub const OFFLINE_KEY: &str = "pado.network.offline";
/// Private addresses still reached when offline: `10.0.0.0/8`, `192.168.0.20`, `fd00::/8`,
/// `llm.corp` or `.corp` (the name and every name under it).
pub const ALLOW_KEY: &str = "pado.network.allow";
/// The most entries the allowed list keeps.
pub const ALLOW_MOST: usize = 50;

static OFFLINE: AtomicBool = AtomicBool::new(false);
static ALLOWED: RwLock<Vec<Rule>> = RwLock::new(Vec::new());

/// A connection the gate refused: where it would have gone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blocked {
    pub host: String,
}

impl std::fmt::Display for Blocked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "오프라인 모드라 {}에 연결하지 않았어요", self.host)
    }
}

impl From<Blocked> for String {
    fn from(b: Blocked) -> String {
        b.to_string()
    }
}

/// One entry of the allowed list.
#[derive(Clone, Debug, PartialEq)]
enum Rule {
    /// An address range: its first address and how many leading bits must match.
    Range(IpAddr, u8),
    /// A name, and with `under` every name ending in `.name` too.
    Name { name: String, under: bool },
}

fn private(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_link_local() || v4.is_loopback(),
        // Unique local (fc00::/7) and link-local (fe80::/10).
        IpAddr::V6(v6) => (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80 || v6.is_loopback(),
    }
}

fn bits(ip: IpAddr) -> u128 {
    match ip {
        IpAddr::V4(v4) => u32::from(v4) as u128,
        IpAddr::V6(v6) => u128::from(v6),
    }
}

fn within(ip: IpAddr, start: IpAddr, prefix: u8) -> bool {
    let width = if ip.is_ipv4() { 32 } else { 128 };
    if ip.is_ipv4() != start.is_ipv4() {
        return false;
    }
    let keep = if prefix == 0 { 0 } else { (!0u128) << (width - prefix as u32) & if width == 32 { 0xffff_ffff } else { !0 } };
    bits(ip) & keep == bits(start) & keep
}

/// Reads one entry the user wrote. An address range must be private: the list is for a company's
/// own network, not a way around the mode.
fn rule(text: &str) -> Result<Rule, String> {
    let text = text.trim().trim_matches(['[', ']']).to_ascii_lowercase();
    let (address, prefix) = text.split_once('/').map_or((text.as_str(), None), |(a, p)| (a, Some(p)));
    if let Ok(ip) = address.parse::<IpAddr>() {
        let width = if ip.is_ipv4() { 32 } else { 128 };
        let prefix = match prefix {
            Some(p) => p.parse::<u8>().ok().filter(|p| *p as u32 <= width).ok_or_else(|| format!("범위 길이가 이상해요: {text}"))?,
            None => width as u8,
        };
        // Every address of the range must be private, so its first and last both are.
        let last = if ip.is_ipv4() { IpAddr::V4(std::net::Ipv4Addr::from((bits(ip) as u32) | (u32::MAX.checked_shr(prefix as u32).unwrap_or(0)))) } else { IpAddr::V6(std::net::Ipv6Addr::from(bits(ip) | (u128::MAX.checked_shr(prefix as u32).unwrap_or(0)))) };
        if !private(ip) || !private(last) || prefix < if ip.is_ipv4() { 8 } else { 7 } {
            return Err(format!("사설 주소만 허용할 수 있어요: {text}"));
        }
        return Ok(Rule::Range(ip, prefix));
    }
    let under = text.starts_with('.') || text.starts_with("*.");
    let name = text.trim_start_matches('*').trim_start_matches('.').to_string();
    let plain = !name.is_empty() && name.len() <= 253 && (under || name.contains('.')) && prefix.is_none() && name.split('.').all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
    if !plain {
        return Err(format!("주소나 이름이 아니에요: {text}"));
    }
    Ok(Rule::Name { name, under })
}

/// Reads the allowed list as the user wrote it (split at commas, spaces or lines): the entries,
/// or the first that can't be taken.
pub fn parse_allow(text: &str) -> Result<Vec<String>, String> {
    let entries: Vec<String> = text.split([',', ' ', '\n', '\r', '\t']).map(str::trim).filter(|e| !e.is_empty()).map(str::to_string).collect();
    if entries.len() > ALLOW_MOST {
        return Err(format!("허용 목록은 {ALLOW_MOST}개까지예요"));
    }
    for entry in &entries {
        rule(entry)?;
    }
    Ok(entries)
}

/// Puts the mode and the allowed list to use. An entry that can't be read is left out.
pub fn set(offline: bool, allow: &[String]) {
    *ALLOWED.write().unwrap_or_else(|e| e.into_inner()) = allow.iter().take(ALLOW_MOST).filter_map(|e| rule(e).ok()).collect();
    OFFLINE.store(offline, Ordering::SeqCst);
}

/// Reads the mode and the allowed list from `settings.json` in `data` and puts them to use. A
/// file that can't be read leaves the mode as it was.
pub fn load(data: &Path) {
    let Ok(text) = std::fs::read_to_string(data.join("settings.json")) else {
        if !data.join("settings.json").exists() {
            set(false, &[]);
        }
        return;
    };
    let Ok(settings) = serde_json::from_str::<serde_json::Value>(&text) else { return };
    let allow: Vec<String> = settings[ALLOW_KEY].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
    set(settings[OFFLINE_KEY].as_bool().unwrap_or(false), &allow);
}

/// Whether offline mode is on.
pub fn offline() -> bool {
    OFFLINE.load(Ordering::SeqCst)
}

/// The allowed list in use, as written.
pub fn allowed() -> Vec<String> {
    ALLOWED.read().unwrap_or_else(|e| e.into_inner()).iter().map(|r| match r {
        Rule::Range(ip, p) if *p as u32 == if ip.is_ipv4() { 32 } else { 128 } => ip.to_string(),
        Rule::Range(ip, p) => format!("{ip}/{p}"),
        Rule::Name { name, under: true } => format!(".{name}"),
        Rule::Name { name, .. } => name.clone(),
    }).collect()
}

/// Whether a host is this computer: `localhost`, `127.0.0.1` or `::1`, nothing else.
pub fn is_local(host: &str) -> bool {
    matches!(host.trim_matches(['[', ']']).to_ascii_lowercase().as_str(), "localhost" | "127.0.0.1" | "::1")
}

/// Whether a host may be reached in offline mode: this computer or the allowed list.
pub fn reachable(host: &str) -> bool {
    let host = host.trim_matches(['[', ']']).trim_end_matches('.').to_ascii_lowercase();
    if is_local(&host) {
        return true;
    }
    let ip = host.parse::<IpAddr>().ok();
    ALLOWED.read().unwrap_or_else(|e| e.into_inner()).iter().any(|r| match (r, ip) {
        (Rule::Range(start, prefix), Some(ip)) => within(ip, *start, *prefix),
        (Rule::Name { name, under }, None) => host == *name || (*under && host.ends_with(&format!(".{name}"))),
        _ => false,
    })
}

/// The gate: whether Pado may open a connection to `url`. Always yes when offline mode is off.
/// Every call site that connects (HTTP, a download a program does for Pado) asks this first.
pub fn allow(url: &str) -> Result<(), Blocked> {
    if !offline() {
        return Ok(());
    }
    let host = crate::url::host_of(url);
    match host.is_empty() {
        false if reachable(&host) => Ok(()),
        true => Err(Blocked { host: "?".into() }),
        false => Err(Blocked { host }),
    }
}

/// Whether starting an agent reaches out on its own (its company's API) while offline: every
/// agent but those that run a model on this computer (OpenCode, Ollama). Pado can't stop that
/// connection, only say so first.
pub fn agent_reaches_out(agent: &str) -> bool {
    offline() && !matches!(agent, "opencode" | "ollama")
}

/// Tests that change the mode hold this, so they don't change it under each other.
#[doc(hidden)]
pub fn serial() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_lets_everything_through_and_on_only_this_computer_and_the_list() {
        let _one = serial();
        set(false, &[]);
        assert!(allow("https://api.github.com/repos").is_ok());
        set(true, &["10.0.0.0/8".into(), "192.168.0.20".into(), ".corp".into(), "llm.example.kr".into(), "fd00::/8".into()]);
        for ok in ["http://127.0.0.1:11434/v1", "http://localhost:8080", "http://[::1]:1234/x", "http://10.2.3.4:8000/v1", "https://192.168.0.20/", "https://llm.corp/v1", "https://a.b.corp", "https://llm.example.kr", "http://[fd12::1]:80/"] {
            assert!(allow(ok).is_ok(), "{ok}");
        }
        for no in ["https://api.github.com/repos", "https://registry.modelcontextprotocol.io/v0.1/servers", "http://127.0.0.2:9/", "https://192.168.0.21/", "https://corp.evil.com", "https://x.llm.example.kr", "https://11.0.0.1", "not a url", "https://localhost.evil.com"] {
            assert_eq!(allow(no).is_err(), true, "{no}");
        }
        assert_eq!(allow("https://api.github.com/x").unwrap_err().to_string(), "오프라인 모드라 api.github.com에 연결하지 않았어요");
        set(false, &[]);
    }

    #[test]
    fn a_backslash_does_not_pass_another_host_off_as_this_computer() {
        let _one = serial();
        set(true, &[]);
        for no in [r"http://evil.com\@127.0.0.1/", r"https://evil.com\@localhost:8080/", r"http://evil.com\\@[::1]/", r"http:\\evil.com\@127.0.0.1/", r"http:/\evil.com\@127.0.0.1/"] {
            assert!(allow(no).is_err(), "{no}");
        }
        assert!(allow(r"http://127.0.0.1:8080\x").is_ok());
        set(false, &[]);
    }

    #[test]
    fn the_list_takes_only_private_ranges_and_plain_names() {
        assert!(parse_allow("10.0.0.0/8, 172.16.0.0/12\n192.168.1.0/24 fd00::/8 .corp llm.corp").is_ok());
        for bad in ["8.8.8.8", "0.0.0.0/0", "10.0.0.0/4", "172.0.0.0/8", "2001:db8::/32", "evil", "a/b", "*.", "llm .corp", "10.0.0.0/40"] {
            assert!(parse_allow(bad).is_err(), "{bad}");
        }
        let _one = serial();
        set(false, &["10.1.0.0/16".into(), "1.1.1.1".into(), ".corp".into()]);
        assert_eq!(allowed(), ["10.1.0.0/16", ".corp"]);
        set(false, &[]);
    }

    #[test]
    fn the_mode_is_read_from_settings() {
        let _one = serial();
        let dir = std::env::temp_dir().join(format!("pado-net-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("settings.json"), r#"{"pado.network.offline": true, "pado.network.allow": ["10.0.0.0/8"]}"#).unwrap();
        load(&dir);
        assert!(offline() && allow("http://10.9.9.9/").is_ok() && allow("https://pypi.org/").is_err());
        std::fs::remove_file(dir.join("settings.json")).unwrap();
        load(&dir);
        assert!(!offline());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn agents_that_reach_out_are_named_only_when_offline() {
        let _one = serial();
        set(true, &[]);
        assert!(agent_reaches_out("claude") && agent_reaches_out("codex") && !agent_reaches_out("opencode") && !agent_reaches_out("ollama"));
        set(false, &[]);
        assert!(!agent_reaches_out("claude"));
    }

    #[test]
    fn the_flow_runners_download_is_not_started_offline() {
        let _one = serial();
        set(true, &[]);
        let dir = std::env::temp_dir().join(format!("pado-net-flows-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let error = crate::flows::ensure_runner(&dir).unwrap_err();
        assert!(error.contains("오프라인 모드라 registry.npmjs.org"), "{error}");
        // npm was never started: it would have written its lock file.
        assert!(!dir.join("package-lock.json").exists() && !dir.join("node_modules").exists());
        set(false, &[]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
