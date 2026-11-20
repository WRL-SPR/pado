//! Fetching a skill from a public GitHub repository into memory, pinned to one commit, to be
//! checked and shown before anything is kept. What to take, the limits and the check itself are
//! `pado_core::skills`; this file only asks GitHub. Nothing here writes a file.
use crate::i18n;
use pado_core::skills::{self, Candidate, Found, TreeFile};
use serde_json::Value;
use std::io::Read;
use std::time::Duration;

/// The longest answers taken: a repository's or a commit's description, and its list of files.
const MAX_JSON: u64 = 4 * 1024 * 1024;
const MAX_TREE: u64 = 16 * 1024 * 1024;

/// Where GitHub's API and its raw files are. `PADO_SKILL_HOST` (development) puts a stand-in on
/// this computer in their place: only plain http to this computer itself is taken.
fn hosts() -> (String, String) {
    if let Ok(host) = std::env::var("PADO_SKILL_HOST") {
        let local = reqwest::Url::parse(&host).is_ok_and(|u| u.scheme() == "http" && matches!(u.host_str(), Some("127.0.0.1" | "localhost")));
        if local {
            let host = host.trim_end_matches('/');
            return (format!("{host}/api"), format!("{host}/raw"));
        }
    }
    ("https://api.github.com".into(), "https://raw.githubusercontent.com".into())
}

fn client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .user_agent("Pado")
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(30))
        // A renamed repository answers with a redirect; it is followed only on the same host.
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let same = attempt.previous().last().is_some_and(|from| from.host_str() == attempt.url().host_str() && from.scheme() == attempt.url().scheme());
            if same && attempt.previous().len() <= 3 { attempt.follow() } else { attempt.stop() }
        }))
        .build()
        .map_err(|_| i18n::t("work.fetch.no_client").to_string())
}

/// An address under `base` with each part as one path segment (so a name can't add segments).
fn url(base: &str, parts: &[&str]) -> Result<reqwest::Url, String> {
    let mut url = reqwest::Url::parse(base).map_err(|_| i18n::t("skills.bad_url").to_string())?;
    url.path_segments_mut().map_err(|_| i18n::t("skills.bad_url").to_string())?.pop_if_empty().extend(parts);
    Ok(url)
}

/// The offline gate (pado_core::net), in the screen's words.
fn gate(url: &reqwest::Url) -> Result<(), String> {
    pado_core::net::allow(url.as_str()).map_err(|b| i18n::core(&b.to_string()).into_owned())
}

fn get(client: &reqwest::blocking::Client, url: reqwest::Url, most: u64) -> Result<Vec<u8>, String> {
    gate(&url)?;
    let response = client.get(url).header("Accept", "application/vnd.github+json").send().map_err(|_| i18n::t("skills.github.no_connection").to_string())?;
    match response.status().as_u16() {
        403 | 429 => return Err(i18n::t("skills.github.rate_limited").into()),
        404 => return Err(i18n::t("skills.github.not_found").into()),
        code if !response.status().is_success() => return Err(i18n::tr!("skills.github.status", code = code)),
        _ => {}
    }
    let mut bytes = Vec::new();
    response.take(most + 1).read_to_end(&mut bytes).map_err(|_| i18n::t("skills.github.unreadable").to_string())?;
    if bytes.len() as u64 > most {
        return Err(i18n::t("skills.github.too_big").into());
    }
    Ok(bytes)
}

fn json(client: &reqwest::blocking::Client, url: reqwest::Url, most: u64) -> Result<Value, String> {
    serde_json::from_slice(&get(client, url, most)?).map_err(|_| i18n::t("skills.github.unreadable").to_string())
}

/// The files of a repository at one commit: the one a branch points at now, or the one named.
fn tree(client: &reqwest::blocking::Client, repo: &str, reference: Option<&str>) -> Result<(String, Vec<TreeFile>), String> {
    let (api, _) = hosts();
    let (owner, name) = repo.split_once('/').ok_or(i18n::t("skills.github.bad_repo"))?;
    let branch = match reference {
        Some(reference) => reference.to_string(),
        None => json(client, url(&api, &["repos", owner, name])?, MAX_JSON)?["default_branch"].as_str().ok_or(i18n::t("skills.github.no_branch"))?.to_string(),
    };
    let commit = json(client, url(&api, &["repos", owner, name, "commits", &branch])?, MAX_JSON)?["sha"].as_str().filter(|sha| sha.len() >= 7 && sha.chars().all(|c| c.is_ascii_hexdigit())).ok_or(i18n::t("skills.github.no_commit"))?.to_string();
    let mut at = url(&api, &["repos", owner, name, "git", "trees", &commit])?;
    at.set_query(Some("recursive=1"));
    let listed = json(client, at, MAX_TREE)?;
    let files = listed["tree"].as_array().ok_or(i18n::t("skills.github.no_tree"))?.iter().filter(|i| i["type"] == "blob").filter_map(|i| Some(TreeFile { path: i["path"].as_str()?.to_string(), size: i["size"].as_u64().unwrap_or(0) })).collect();
    Ok((commit, files))
}

/// The skills under a GitHub address.
pub fn find(address: &str) -> Result<Vec<Found>, String> {
    let at = skills::parse_github(address)?;
    let (commit, files) = tree(&client()?, &at.repo, at.reference.as_deref())?;
    Ok(skills::find(&at.repo, &commit, &files, &at.path))
}

/// MCP servers in the official registry that match the words, each at its latest version. Under
/// `PADO_SKILL_HOST` the stand-in is asked instead (`/registry`).
pub fn registry(query: &str) -> Result<Vec<pado_core::market::Offer>, String> {
    let at = match std::env::var("PADO_SKILL_HOST") {
        Ok(_) if hosts().0.starts_with("http://") => format!("{}/registry", hosts().0.trim_end_matches("/api")),
        _ => pado_core::market::REGISTRY.to_string(),
    };
    let mut at = reqwest::Url::parse(&at).map_err(|_| i18n::t("skills.bad_url").to_string())?;
    at.query_pairs_mut().append_pair("search", &query.trim().chars().take(100).collect::<String>()).append_pair("version", "latest").append_pair("limit", "40");
    gate(&at)?;
    let response = client()?.get(at).header("Accept", "application/json").send().map_err(|_| i18n::t("skills.registry.no_connection").to_string())?;
    if !response.status().is_success() {
        return Err(i18n::tr!("skills.registry.status", as_u16 = response.status().as_u16()));
    }
    let mut bytes = Vec::new();
    response.take(MAX_JSON + 1).read_to_end(&mut bytes).map_err(|_| i18n::t("skills.registry.unreadable").to_string())?;
    if bytes.len() as u64 > MAX_JSON {
        return Err(i18n::t("skills.registry.too_big").into());
    }
    Ok(pado_core::market::offers(&serde_json::from_slice(&bytes).map_err(|_| i18n::t("skills.registry.unreadable").to_string())?))
}

/// The newest released version of the package a registered server runs (npm or PyPI). Under
/// `PADO_SKILL_HOST` the stand-in is asked instead (`/npm/…`, `/pypi/…`).
pub fn latest(p: &pado_core::market::Pinned) -> Result<String, String> {
    let real = pado_core::market::latest_address(p);
    let at = match std::env::var("PADO_SKILL_HOST") {
        Ok(_) if hosts().0.starts_with("http://") => real.replace("https://registry.npmjs.org", &format!("{}/npm", hosts().0.trim_end_matches("/api"))).replace("https://pypi.org/pypi", &format!("{}/pypi", hosts().0.trim_end_matches("/api"))),
        _ => real,
    };
    let at = reqwest::Url::parse(&at).map_err(|_| i18n::t("skills.bad_url").to_string())?;
    gate(&at)?;
    let response = client()?.get(at).header("Accept", "application/json").send().map_err(|_| i18n::t("skills.package.no_connection").to_string())?;
    if !response.status().is_success() {
        return Err(i18n::tr!("skills.package.not_found", as_u16 = response.status().as_u16()));
    }
    let mut bytes = Vec::new();
    response.take(MAX_JSON + 1).read_to_end(&mut bytes).map_err(|_| i18n::t("skills.package.unreadable").to_string())?;
    if bytes.len() as u64 > MAX_JSON {
        return Err(i18n::t("skills.package.too_big").into());
    }
    let answer = serde_json::from_slice(&bytes).map_err(|_| i18n::t("skills.package.unreadable").to_string())?;
    pado_core::market::latest_in(p, &answer).ok_or_else(|| i18n::t("skills.package.no_latest").to_string())
}

/// Repositories tagged as agent skills that match the words, most starred first.
pub fn search(query: &str) -> Result<Vec<skills::Hit>, String> {
    let (api, _) = hosts();
    let mut at = url(&api, &["search", "repositories"])?;
    at.query_pairs_mut().append_pair("q", &skills::search_terms(query)).append_pair("sort", "stars").append_pair("per_page", "20");
    Ok(skills::hits(&json(&client()?, at, MAX_JSON)?))
}

/// What one marketplace lists: its skills, and the MCP servers its plugins carry.
#[derive(Clone)]
pub struct Listing {
    pub skills: Vec<skills::Hit>,
    pub servers: Vec<pado_core::market::Offer>,
}

/// Listings read in the last few minutes, so looking again doesn't ask GitHub again (without
/// signing in it answers sixty requests an hour). At most 20, each for five minutes.
static LISTED: std::sync::Mutex<Vec<(String, std::time::Instant, Listing)>> = std::sync::Mutex::new(Vec::new());

/// What one marketplace lists, at its repository's current commit. `fresh` asks GitHub even when
/// it was read a moment ago.
pub fn marketplace(repo: &str, fresh: bool) -> Result<Listing, String> {
    if !fresh {
        let kept = LISTED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, _, listing)) = kept.iter().find(|(name, at, _)| name == repo && at.elapsed() < Duration::from_secs(300)) {
            return Ok(listing.clone());
        }
    }
    let client = client()?;
    let (_, raw) = hosts();
    let (owner, name) = repo.split_once('/').ok_or(i18n::t("skills.github.bad_repo"))?;
    let (commit, files) = tree(&client, repo, None)?;
    if !files.iter().any(|f| f.path == skills::MARKET_FILE) {
        return Err(i18n::tr!("skills.repo.missing", repo = repo, v = skills::MARKET_FILE));
    }
    let file = |path: &str, most: u64| -> Result<Value, String> {
        let mut parts = vec![owner, name, commit.as_str()];
        parts.extend(path.split('/'));
        serde_json::from_slice(&get(&client, url(&raw, &parts)?, most)?).map_err(|_| i18n::tr!("skills.repo.unreadable", repo = repo, path = path))
    };
    let manifest = file(skills::MARKET_FILE, 1024 * 1024)?;
    let mut servers = Vec::new();
    for (plugin, about, base, inline) in skills::market_plugins(&manifest) {
        // The servers are in the plugin's entry, or in its own .mcp.json. One that can't be read
        // is left out; the rest of the marketplace is still shown.
        let own = if base.is_empty() { ".mcp.json".to_string() } else { format!("{base}/.mcp.json") };
        let listed = if inline.is_object() { inline } else if files.iter().any(|f| f.path == own) { file(&own, 256 * 1024).map(|v| v["mcpServers"].clone()).unwrap_or(Value::Null) } else { Value::Null };
        let about = [plugin.as_str(), about.as_str()].into_iter().filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" · ");
        servers.extend(listed.as_object().into_iter().flatten().filter_map(|(key, config)| pado_core::market::plugin_offer(repo, &plugin, &about, key, config)));
        if servers.len() >= 100 {
            break;
        }
    }
    servers.truncate(100);
    let listing = Listing { skills: skills::market_skills(repo, &files, &manifest), servers };
    let mut kept = LISTED.lock().unwrap_or_else(|e| e.into_inner());
    kept.retain(|(name, at, _)| name != repo && at.elapsed() < Duration::from_secs(300));
    if kept.len() >= 20 {
        kept.remove(0);
    }
    kept.push((repo.to_string(), std::time::Instant::now(), listing.clone()));
    Ok(listing)
}

/// Fetches one skill into memory and checks it. Nothing is written.
pub fn review(found: &Found) -> Result<Candidate, String> {
    let client = client()?;
    let (api, raw) = hosts();
    let (owner, name) = found.repo.split_once('/').ok_or(i18n::t("skills.github.bad_repo"))?;
    let (commit, files) = tree(&client, &found.repo, Some(&found.commit))?;
    if commit != found.commit {
        return Err(i18n::t("skills.repo.changed").into());
    }
    let mut taken = Vec::new();
    let mut total = 0u64;
    for (path, inside) in skills::plan(found, &files)? {
        let mut parts = vec![owner, name, commit.as_str()];
        parts.extend(path.split('/'));
        let bytes = get(&client, url(&raw, &parts)?, skills::MAX_TOTAL).map_err(|e| format!("{inside}: {e}"))?;
        total += bytes.len() as u64;
        if total > skills::MAX_TOTAL {
            return Err(i18n::t("skills.skill.too_big").into());
        }
        taken.push((inside, bytes));
    }
    // The repository's license, for a skill that names none. Not knowing it is not a failure.
    let license = json(&client, url(&api, &["repos", owner, name])?, MAX_JSON).ok().and_then(|r| r["license"]["spdx_id"].as_str().map(String::from));
    skills::candidate(found, taken, license)
}

/// Offline mode (pado_core::net) at every place Pado connects from: nothing is connected to off
/// this computer, which a stand-in for a remote server counts.
#[cfg(test)]
pub(crate) mod offline_tests {
    use super::*;
    use crate::ai::provider::{CompletionProvider, CompletionReq, Failure};
    use std::io::Write;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A server on 127.0.0.2, which the gate doesn't count as this computer, answering every
    /// request with `reply`: its address, and how many connections reached it.
    pub(crate) fn remote_server(reply: &'static [u8]) -> (String, Arc<AtomicUsize>) {
        let listener = std::net::TcpListener::bind("127.0.0.2:0").expect("Windows answers on all of 127.0.0.0/8");
        let address = listener.local_addr().unwrap();
        let count = Arc::new(AtomicUsize::new(0));
        let counted = count.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                counted.fetch_add(1, Ordering::SeqCst);
                let mut stream = stream;
                let mut buf = [0u8; 4096];
                let _ = std::io::Read::read(&mut stream, &mut buf);
                let _ = stream.write_all(reply);
            }
        });
        (format!("http://{address}"), count)
    }

    const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";

    fn offline(allow: &[&str]) {
        pado_core::net::set(true, &allow.iter().map(|a| a.to_string()).collect::<Vec<_>>());
    }

    fn said_offline(error: &str) -> bool {
        error.contains("오프라인 모드라")
    }

    #[test]
    fn github_the_registry_and_package_checks_are_not_asked() {
        let _one = pado_core::net::serial();
        let (remote, count) = remote_server(OK);
        offline(&[]);
        let blocked = get(&client().unwrap(), reqwest::Url::parse(&format!("{remote}/repos/o/r")).unwrap(), MAX_JSON).unwrap_err();
        assert!(said_offline(&blocked), "{blocked}");
        // Each way out, at its real address: refused before a connection, with the reason.
        assert!(said_offline(&find("github.com/o/r").unwrap_err()));
        assert!(said_offline(&search("review").unwrap_err()));
        assert!(said_offline(&registry("files").unwrap_err()));
        assert!(said_offline(&marketplace("o/market", true).err().unwrap()));
        let server = pado_core::registry::McpServer { command: "npx".into(), args: vec!["-y".into(), "@acme/docs-mcp@1.2.3".into()], ..Default::default() };
        let pinned = pado_core::market::pinned(&server).unwrap();
        assert!(said_offline(&latest(&pinned).unwrap_err()));
        let found = Found { repo: "o/r".into(), commit: "abc1234".into(), dir: String::new(), name: "x".into() };
        assert!(said_offline(&review(&found).err().unwrap()));
        assert_eq!(count.load(Ordering::SeqCst), 0);
        // Off again, the stand-in is reached: it was the gate that held the connection back.
        pado_core::net::set(false, &[]);
        assert!(get(&client().unwrap(), reqwest::Url::parse(&format!("{remote}/repos/o/r")).unwrap(), MAX_JSON).is_ok());
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn remote_providers_and_copilot_are_not_asked() {
        let _one = pado_core::net::serial();
        let (remote, count) = remote_server(OK);
        offline(&[]);
        let cancel = crate::ai::provider::CancelToken::default();
        match crate::ai::provider::post(&format!("{remote}/v1/chat/completions"), &serde_json::json!({}), None, Duration::from_secs(2), &cancel) {
            Err(Failure::Unavailable(why)) => assert!(said_offline(&why), "{why}"),
            other => panic!("{:?}", other.map(|_| ())),
        }
        // The chain goes on past a provider the mode holds back, and says why when none is left.
        let chain: Vec<Box<dyn CompletionProvider>> = vec![Box::new(crate::ai::fim::Infill { url: format!("{remote}/infill") }), Box::new(crate::ai::copilot::Copilot { program: r"C:\nowhere\copilot-language-server.exe".into() })];
        let why = crate::ai::provider::complete_chain(&chain, &CompletionReq::default(), &cancel).unwrap_err();
        // Copilot's server would have failed to start; it isn't started at all.
        assert!(said_offline(&why) && why.contains("api.githubcopilot.com"), "{why}");
        assert_eq!(count.load(Ordering::SeqCst), 0);
        pado_core::net::set(false, &[]);
    }

    #[test]
    fn this_computer_and_the_allowed_list_are_still_reached() {
        let _one = pado_core::net::serial();
        let (remote, count) = remote_server(OK);
        // 127.0.0.2 on the list stands for a server on the company's network.
        offline(&["127.0.0.2"]);
        assert!(get(&client().unwrap(), reqwest::Url::parse(&format!("{remote}/x")).unwrap(), MAX_JSON).is_ok());
        assert_eq!(count.load(Ordering::SeqCst), 1);
        // This computer itself needs no list.
        let local = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = local.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut s, _)) = local.accept() {
                let mut buf = [0u8; 4096];
                let _ = std::io::Read::read(&mut s, &mut buf);
                let _ = s.write_all(OK);
            }
        });
        offline(&[]);
        let cancel = crate::ai::provider::CancelToken::default();
        assert!(crate::ai::provider::post(&format!("http://127.0.0.1:{port}/v1"), &serde_json::json!({}), None, Duration::from_secs(5), &cancel).is_ok());
        pado_core::net::set(false, &[]);
    }
}
