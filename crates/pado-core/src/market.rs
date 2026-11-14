//! MCP servers from the official MCP Registry: reading its answer to a search, and turning an
//! entry into the line a user registers a server with (`name = command`, as the agents view takes
//! it), pinned to an exact version. Nothing here registers anything: the line goes into the box
//! for the user to finish, and registering shows the exact command in the system's own dialog
//! (`registry::check_new`).
//!
//! A value from the registry that could change what the command does (a shell character, a
//! package name or version of an odd shape) makes the entry unusable rather than being escaped.
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

/// Where the registry answers searches.
pub const REGISTRY: &str = "https://registry.modelcontextprotocol.io/v0.1/servers";
/// How many servers of an answer are read.
pub const MAX_OFFERS: usize = 40;

// Characters cmd.exe treats specially (npx runs as `cmd /c npx ...`).
static SAFE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^[^&|<>^%"\r\n]*$"#).expect("a pattern written here"));
static IDENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^@?[A-Za-z0-9_.-]+(/[A-Za-z0-9_.-]+)?$").expect("a pattern written here"));
static VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+(\.\d+)*([-+][A-Za-z0-9_.-]+)?$").expect("a pattern written here"));
static SECRET_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)key|token|secret|password|auth").expect("a pattern written here"));

/// Something the user has to add to the line before the server can work.
#[derive(Clone, Debug, PartialEq)]
pub struct Need {
    /// "env", "arg" or "header".
    pub kind: &'static str,
    pub name: String,
    pub secret: bool,
    pub required: bool,
    pub about: String,
}

/// A server the registry lists.
#[derive(Clone, Debug)]
pub struct Offer {
    /// The registry's name for it ("io.github.owner/server").
    pub id: String,
    pub title: String,
    pub about: String,
    pub version: String,
    /// The line to register it with, or why Pado can't run it.
    pub line: Result<String, String>,
    pub needs: Vec<Need>,
}

fn short(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

/// A name for the server in Pado's list: the last part of the registry's name, plain characters only.
fn local_name(id: &str) -> String {
    let last = id.rsplit('/').next().unwrap_or(id);
    let name: String = last.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).take(40).collect();
    if name.trim_matches('-').is_empty() { "mcp".into() } else { name }
}

fn quote(value: &str) -> String {
    if value.contains(char::is_whitespace) { format!("\"{value}\"") } else { value.to_string() }
}

/// The line for a package Pado can start on Windows: npm through npx, PyPI through uvx, over stdio.
fn package_line(name: &str, server: &Value, pkg: &Value, needs: &mut Vec<Need>) -> Result<String, String> {
    let ident = pkg["identifier"].as_str().unwrap_or("");
    let version = pkg["version"].as_str().or(server["version"].as_str()).unwrap_or("");
    if !IDENT.is_match(ident) {
        return Err(format!("패키지 이름이 이상해요: {}", short(ident, 80)));
    }
    if !VERSION.is_match(version) {
        return Err(format!("정확한 버전이 없어요 ({}). 버전을 고정할 수 없어 등록 줄을 만들지 않아요.", if version.is_empty() { "없음".into() } else { short(version, 40) }));
    }
    let mut parts: Vec<String> = if pkg["registryType"] == "npm" { vec!["cmd".into(), "/c".into(), "npx".into(), "-y".into(), format!("{ident}@{version}")] } else { vec!["uvx".into(), format!("{ident}=={version}")] };
    let args = pkg["runtimeArguments"].as_array().into_iter().flatten().filter(|a| !(a["type"] == "positional" && a["value"] == "-y")).chain(pkg["packageArguments"].as_array().into_iter().flatten());
    for (i, a) in args.enumerate() {
        let flag = if a["type"] == "named" { a["name"].as_str() } else { None };
        let required = a["isRequired"] == true;
        let fixed = a["value"].as_str().or(if required { None } else { a["default"].as_str() });
        match fixed {
            Some(value) => {
                if !SAFE.is_match(value) || flag.is_some_and(|f| !SAFE.is_match(f) || f.contains(char::is_whitespace)) {
                    return Err(format!("쓸 수 없는 글자가 있는 인자예요: {}", short(value, 80)));
                }
                parts.extend(flag.map(String::from));
                if !value.is_empty() {
                    parts.push(quote(value));
                }
            }
            // A value only the user knows: named, so they can put it in the command themselves.
            None if required => needs.push(Need {
                kind: "arg",
                name: short(&match flag { Some(flag) => format!("{flag} <값>"), None => a["name"].as_str().or(a["valueHint"].as_str()).map(String::from).unwrap_or_else(|| format!("값 {}", i + 1)) }, 80),
                secret: false,
                required: true,
                about: short(a["description"].as_str().unwrap_or(""), 200),
            }),
            None => {}
        }
    }
    let mut line = format!("{name} = {}", parts.join(" "));
    for e in pkg["environmentVariables"].as_array().into_iter().flatten() {
        let Some(key) = e["name"].as_str().filter(|k| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')) else {
            return Err("환경 변수 이름이 이상해요".into());
        };
        let secret = e["isSecret"] == true;
        // A value the registry gives goes into the line, where the user sees it; a secret never does.
        match e["default"].as_str().filter(|d| !secret && !d.is_empty() && SAFE.is_match(d) && !d.contains(" || ")) {
            Some(default) => line.push_str(&format!(" || {key}={default}")),
            None => needs.push(Need { kind: "env", name: key.into(), secret, required: e["isRequired"] == true, about: short(e["description"].as_str().unwrap_or(""), 200) }),
        }
    }
    Ok(line)
}

/// The line for a remote server every agent can reach: streamable HTTP over https.
fn remote_line(name: &str, remote: &Value, needs: &mut Vec<Need>) -> Result<String, String> {
    let url = remote["url"].as_str().unwrap_or("");
    if url.contains(['{', '}']) {
        return Err(format!("주소에 직접 채울 값이 있어요. \"MCP 서버 더하기\"에 주소를 채워서 적어 주세요: {}", short(url, 200)));
    }
    if url.contains(char::is_whitespace) || url.contains(" || ") {
        return Err("주소가 이상해요".into());
    }
    for h in remote["headers"].as_array().into_iter().flatten() {
        let key = h["name"].as_str().unwrap_or("");
        needs.push(Need { kind: "header", name: short(key, 80), secret: h["isSecret"] == true || SECRET_NAME.is_match(key), required: h["isRequired"] == true, about: short(h["description"].as_str().unwrap_or(""), 200) });
    }
    Ok(format!("{name} = {url}"))
}

/// The servers in the registry's answer to a search, at most [`MAX_OFFERS`].
pub fn offers(answer: &Value) -> Vec<Offer> {
    answer["servers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let s = &entry["server"];
            let id = s["name"].as_str().filter(|n| !n.is_empty())?;
            let name = local_name(id);
            let packages: Vec<&Value> = s["packages"].as_array().into_iter().flatten().collect();
            let runnable = packages.iter().find(|p| p["transport"]["type"].as_str().unwrap_or("stdio") == "stdio" && (p["registryType"] == "npm" || p["registryType"] == "pypi"));
            let remote = s["remotes"].as_array().into_iter().flatten().find(|r| r["type"] == "streamable-http" && r["url"].as_str().is_some_and(|u| u.starts_with("https://")));
            let mut needs = Vec::new();
            let line = match (runnable, remote) {
                (Some(pkg), _) => package_line(&name, s, pkg, &mut needs),
                (None, Some(remote)) => remote_line(&name, remote, &mut needs),
                (None, None) if packages.is_empty() && s["remotes"].as_array().is_some_and(|r| !r.is_empty()) => Err("SSE 방식 원격 서버예요. 원격 서버는 streamable HTTP만 지원해요.".into()),
                (None, None) => {
                    let kinds: Vec<String> = packages.iter().filter_map(|p| p["registryType"].as_str()).map(|k| short(k, 20)).collect();
                    Err(format!("Pado가 아직 실행할 수 없는 패키지예요 ({}).", if kinds.is_empty() { "패키지 없음".into() } else { kinds.join(", ") }))
                }
            };
            if line.is_err() {
                needs.clear();
            }
            Some(Offer {
                id: short(id, 200),
                // The last part alone is often just "mcp"; the full name says whose it is.
                title: short(s["title"].as_str().map(str::trim).filter(|t| !t.is_empty()).unwrap_or(id), 120),
                about: short(s["description"].as_str().unwrap_or(""), 300),
                version: short(s["version"].as_str().unwrap_or(""), 40),
                line,
                needs,
            })
        })
        .take(MAX_OFFERS)
        .collect()
}

// ------------------------------------------------------------------------------- Marketplace plugins

/// An MCP server a marketplace plugin carries (`mcpServers` in its entry or its `.mcp.json`), as
/// something to register. Only a package pinned to an exact version becomes a line: a server that
/// runs a file from the plugin's own folder can't be registered from here, and one without a
/// version would run whatever is newest each time.
pub fn plugin_offer(market: &str, plugin: &str, about: &str, key: &str, config: &Value) -> Option<Offer> {
    let command = config["command"].as_str().filter(|c| !c.trim().is_empty())?;
    let args: Vec<String> = config["args"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect();
    let server = crate::registry::McpServer { command: command.into(), args: args.clone(), ..Default::default() };
    let mut needs = Vec::new();
    let line = match pinned(&server) {
        None => {
            let program = command.to_lowercase();
            let runner = ["npx", "uvx", "cmd"].iter().any(|r| program == *r || program.strip_suffix(".cmd").or(program.strip_suffix(".exe")) == Some(*r));
            Err(if runner { "버전이 고정되지 않은 패키지예요. \"MCP 서버 더하기\"에 정확한 버전을 적어 직접 등록해 주세요.".to_string() } else { "플러그인 폴더의 파일을 실행하는 서버라 여기서는 등록할 수 없어요 (npx·uvx 패키지만 돼요).".to_string() })
        }
        Some(_) if args.iter().any(|a| !SAFE.is_match(a)) => Err("쓸 수 없는 글자가 있는 명령이에요".into()),
        Some(p) => {
            // Started the way a registry's package is: npx through cmd (it is a .cmd on Windows),
            // the package at its exact version, then what the plugin passes after it.
            let mut parts: Vec<String> = if p.runtime == "npx" { vec!["cmd".into(), "/c".into(), "npx".into(), "-y".into(), format!("{}@{}", p.package, p.version)] } else { vec!["uvx".into(), format!("{}=={}", p.package, p.version)] };
            parts.extend(args[p.at + 1..].iter().map(|a| quote(a)));
            let mut line = format!("{} = {}", local_name(key), parts.join(" "));
            let mut bad = false;
            for (name, value) in config["env"].as_object().into_iter().flatten() {
                if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                    bad = true;
                    break;
                }
                let value = value.as_str().unwrap_or("");
                let secret = SECRET_NAME.is_match(name);
                // "${VAR}" stands for a value of the user's; a secret-looking name never goes in the line.
                if !secret && !value.is_empty() && !value.contains("${") && SAFE.is_match(value) && !value.contains(" || ") {
                    line.push_str(&format!(" || {name}={value}"));
                } else {
                    needs.push(Need { kind: "env", name: name.clone(), secret, required: true, about: String::new() });
                }
            }
            if bad { Err("환경 변수 이름이 이상해요".into()) } else { Ok(line) }
        }
    };
    if line.is_err() {
        needs.clear();
    }
    Some(Offer {
        id: short(&format!("{market} · {plugin}"), 200),
        title: short(key, 120),
        about: short(about, 300),
        version: pinned(&server).map(|p| p.version).unwrap_or_default(),
        line,
        needs,
    })
}

/// Whether an offer answers the words looked for.
pub fn offer_answers(offer: &Offer, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    q.is_empty() || format!("{} {} {}", offer.title, offer.about, offer.id).to_lowercase().contains(&q)
}

// ------------------------------------------------------------------------------- Newer versions

/// The npm or PyPI package a registered server runs, with the version it is pinned to.
#[derive(Clone, Debug, PartialEq)]
pub struct Pinned {
    /// "npx" or "uvx".
    pub runtime: &'static str,
    pub package: String,
    pub version: String,
    /// Which of the server's arguments names the package.
    at: usize,
}

/// The package and exact version a server's command runs; None for anything else (a program of
/// the user's own, a remote server, a package with no version pinned).
pub fn pinned(server: &crate::registry::McpServer) -> Option<Pinned> {
    let plain = |s: &str| {
        let s = s.to_lowercase();
        s.strip_suffix(".cmd").or(s.strip_suffix(".exe")).map(String::from).unwrap_or(s)
    };
    let (mut program, mut skip) = (plain(&server.command), 0);
    if program == "cmd" && server.args.first().is_some_and(|a| a.eq_ignore_ascii_case("/c")) {
        program = plain(server.args.get(1)?);
        skip = 2;
    }
    let (runtime, split) = match program.as_str() {
        "npx" => ("npx", "@"),
        "uvx" => ("uvx", "=="),
        _ => return None,
    };
    let at = skip + server.args[skip..].iter().position(|a| !a.starts_with('-'))?;
    let named = &server.args[at];
    // "@scope/name@1.2.3": the version follows the last "@", which is not the first character.
    let cut = if runtime == "npx" { named.char_indices().skip(1).filter(|(_, c)| *c == '@').map(|(i, _)| i).last()? } else { named.find(split)? };
    let (package, version) = (&named[..cut], &named[cut + split.len()..]);
    (IDENT.is_match(package) && VERSION.is_match(version)).then(|| Pinned { runtime, package: package.into(), version: version.into(), at })
}

/// Where a package's newest released version is told.
pub fn latest_address(p: &Pinned) -> String {
    if p.runtime == "npx" { format!("https://registry.npmjs.org/{}/latest", p.package.replace('/', "%2F")) } else { format!("https://pypi.org/pypi/{}/json", p.package) }
}

/// The version in that answer; None when it isn't an exact version.
pub fn latest_in(p: &Pinned, answer: &Value) -> Option<String> {
    let version = if p.runtime == "npx" { answer["version"].as_str() } else { answer["info"]["version"].as_str() };
    version.filter(|v| VERSION.is_match(v)).map(String::from)
}

/// The same server at another version, to register in place of the one there: the same name,
/// arguments and variables, with its stored secrets carried over (`secrets_from`). It goes through
/// `registry::check_new` and the user's confirmation like any new server.
pub fn at_version(server: &crate::registry::McpServer, p: &Pinned, version: &str) -> Result<crate::registry::NewMcp, String> {
    if !VERSION.is_match(version) {
        return Err("정확한 버전이 아니에요".into());
    }
    let mut args = server.args.clone();
    *args.get_mut(p.at).ok_or("등록된 명령이 바뀌었어요")? = format!("{}{}{version}", p.package, if p.runtime == "npx" { "@" } else { "==" });
    if args.iter().any(|a| !SAFE.is_match(a)) {
        return Err("쓸 수 없는 글자가 있는 인자가 있어요".into());
    }
    let mut env = server.env.clone();
    // A secret is named without a value: the stored one is taken over when it is registered.
    env.extend(server.secrets.iter().map(|k| (k.clone(), String::new())));
    Ok(crate::registry::NewMcp {
        name: server.name.clone(),
        command: std::iter::once(server.command.clone()).chain(args).map(|a| quote(&a)).collect::<Vec<_>>().join(" "),
        env,
        secrets: server.secrets.clone(),
        secrets_from: Some(server.id.clone()),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_plugins_server_is_offered_only_when_pinned() {
        let offer = |config: Value| plugin_offer("m/market", "tools", "도구 모음", "docs server", &config).unwrap();
        let pinned = offer(json!({"command": "npx", "args": ["-y", "@acme/docs-mcp@1.2.3", "--root", "my docs"], "env": {"LOG": "warn", "API_TOKEN": "${API_TOKEN}", "REGION": "${REGION}", "HOME_DIR": ""}}));
        assert_eq!(pinned.line.as_deref(), Ok("docs-server = cmd /c npx -y @acme/docs-mcp@1.2.3 --root \"my docs\" || LOG=warn"));
        assert_eq!((pinned.id.as_str(), pinned.title.as_str(), pinned.version.as_str()), ("m/market · tools", "docs server", "1.2.3"));
        let mut needs: Vec<(String, bool)> = pinned.needs.iter().map(|n| (n.name.clone(), n.secret)).collect();
        needs.sort();
        assert_eq!(needs, [("API_TOKEN".to_string(), true), ("HOME_DIR".to_string(), false), ("REGION".to_string(), false)]);
        // The line it gives is one the registering check takes.
        assert!(pinned.line.as_ref().unwrap().split_once(" = ").is_some());
        assert!(offer(json!({"command": "npx", "args": ["-y", "@acme/docs-mcp"]})).line.unwrap_err().contains("버전이 고정되지"));
        assert!(offer(json!({"command": "node", "args": ["${CLAUDE_PLUGIN_ROOT}/server.js"]})).line.unwrap_err().contains("플러그인 폴더의 파일"));
        assert!(offer(json!({"command": "npx", "args": ["-y", "pkg@1.0.0", "a & b"]})).line.unwrap_err().contains("쓸 수 없는 글자"));
        assert!(offer(json!({"command": "npx", "args": ["-y", "pkg@1.0.0"], "env": {"A B": "x"}})).line.is_err());
        assert!(plugin_offer("m", "p", "", "k", &json!({"args": []})).is_none());
        assert!(offer_answers(&pinned, "") && offer_answers(&pinned, "DOCS") && offer_answers(&pinned, "도구") && !offer_answers(&pinned, "postgres"));
    }

    #[test]
    fn a_pinned_server_is_found_and_moved_to_another_version() {
        let server = |command: &str, args: &[&str]| crate::registry::McpServer { id: "mcp-1".into(), name: "docs".into(), command: command.into(), args: args.iter().map(|a| a.to_string()).collect(), env: [("LOG".to_string(), "warn".to_string())].into(), secrets: vec!["TOKEN".into()], enabled: true, ..Default::default() };
        let npm = server("cmd", &["/c", "npx", "-y", "@acme/docs-mcp@1.2.3", "--root", "my docs"]);
        let p = pinned(&npm).unwrap();
        assert_eq!((p.runtime, p.package.as_str(), p.version.as_str()), ("npx", "@acme/docs-mcp", "1.2.3"));
        assert_eq!(latest_address(&p), "https://registry.npmjs.org/@acme%2Fdocs-mcp/latest");
        assert_eq!(latest_in(&p, &json!({"version": "1.3.0"})).as_deref(), Some("1.3.0"));
        assert_eq!(latest_in(&p, &json!({"version": "next & more"})), None);
        let new = at_version(&npm, &p, "1.3.0").unwrap();
        assert_eq!((new.name.as_str(), new.command.as_str()), ("docs", "cmd /c npx -y @acme/docs-mcp@1.3.0 --root \"my docs\""));
        assert_eq!((new.env.get("LOG").map(String::as_str), new.env.get("TOKEN").map(String::as_str), new.secrets.as_slice(), new.secrets_from.as_deref()), (Some("warn"), Some(""), &["TOKEN".to_string()][..], Some("mcp-1")));
        // What comes out is what the registering check takes, and splits back into the same arguments.
        let (_, checked, _) = crate::registry::check_new(vec![], vec![new.clone()]).unwrap();
        assert_eq!(crate::registry::split_command(&checked[0].command), ["cmd", "/c", "npx", "-y", "@acme/docs-mcp@1.3.0", "--root", "my docs"]);
        assert!(at_version(&npm, &p, "latest").is_err());

        let py = server("uvx.exe", &["py-mcp==0.4.0"]);
        let p = pinned(&py).unwrap();
        assert_eq!((p.runtime, latest_address(&p).as_str(), latest_in(&p, &json!({"info": {"version": "0.5.0"}})).as_deref()), ("uvx", "https://pypi.org/pypi/py-mcp/json", Some("0.5.0")));
        assert_eq!(at_version(&py, &p, "0.5.0").unwrap().command, "uvx.exe py-mcp==0.5.0");
        // No exact version, or not a package at all: nothing to look up.
        for (command, args) in [("npx", &["-y", "@acme/docs-mcp"][..]), ("npx", &["-y", "plain"]), ("npx", &["-y"]), ("node", &["server.js"]), ("uvx", &["py-mcp"]), ("cmd", &["/c", "dir"])] {
            assert_eq!(pinned(&server(command, args)), None, "{command} {args:?}");
        }
    }

    fn one(server: Value) -> Offer {
        offers(&json!({"servers": [{"server": server}]})).remove(0)
    }

    #[test]
    fn a_package_becomes_a_pinned_line_and_says_what_is_missing() {
        let o = one(json!({
            "name": "io.github.acme/docs.mcp", "title": " Acme Docs ", "description": "문서 찾기", "version": "1.2.3",
            "packages": [{
                "registryType": "npm", "identifier": "@acme/docs-mcp", "version": "1.2.3",
                "runtimeArguments": [{"type": "positional", "value": "-y"}],
                "packageArguments": [{"type": "named", "name": "--mode", "value": "read only"}, {"type": "named", "name": "--root", "isRequired": true, "description": "문서 폴더"}, {"type": "positional", "default": "skipped-when-optional-with-default-is-fixed"}],
                "environmentVariables": [{"name": "LOG", "default": "warn"}, {"name": "API_KEY", "isSecret": true, "isRequired": true, "default": "never-shown"}, {"name": "REGION", "description": "지역"}],
            }],
        }));
        assert_eq!((o.title.as_str(), o.version.as_str()), ("Acme Docs", "1.2.3"));
        assert_eq!(o.line.as_deref(), Ok("docs-mcp = cmd /c npx -y @acme/docs-mcp@1.2.3 --mode \"read only\" skipped-when-optional-with-default-is-fixed || LOG=warn"));
        assert_eq!(o.needs.iter().map(|n| (n.kind, n.name.as_str(), n.secret, n.required)).collect::<Vec<_>>(), [("arg", "--root <값>", false, true), ("env", "API_KEY", true, true), ("env", "REGION", false, false)]);

        let py = one(json!({"name": "o/py", "version": "0.4.0", "packages": [{"registryType": "pypi", "identifier": "py-mcp"}]}));
        assert_eq!(py.line.as_deref(), Ok("py = uvx py-mcp==0.4.0"));
    }

    #[test]
    fn what_could_change_the_command_is_refused() {
        let pkg = |ident: &str, version: &str, args: Value| one(json!({"name": "o/x", "version": version, "packages": [{"registryType": "npm", "identifier": ident, "packageArguments": args}]})).line;
        assert!(pkg("ok-name", "1.0.0", json!([])).is_ok());
        assert!(pkg("bad & calc", "1.0.0", json!([])).unwrap_err().contains("패키지 이름"));
        assert!(pkg("ok-name", "latest", json!([])).unwrap_err().contains("정확한 버전"));
        assert!(pkg("ok-name", "", json!([])).unwrap_err().contains("없음"));
        assert!(pkg("ok-name", "1.0.0", json!([{"type": "positional", "value": "a & del x"}])).unwrap_err().contains("쓸 수 없는 글자"));
        assert!(pkg("ok-name", "1.0.0", json!([{"type": "named", "name": "--a | b", "value": "v"}])).is_err());
        let env = one(json!({"name": "o/x", "version": "1.0.0", "packages": [{"registryType": "npm", "identifier": "ok", "environmentVariables": [{"name": "A B"}]}]}));
        assert!(env.line.is_err() && env.needs.is_empty());
        // A default that would read as another part of the line is asked for instead.
        let split = one(json!({"name": "o/x", "version": "1.0.0", "packages": [{"registryType": "npm", "identifier": "ok", "environmentVariables": [{"name": "A", "default": "x || secret B=y"}]}]}));
        assert_eq!((split.line.as_deref(), split.needs.len()), (Ok("x = cmd /c npx -y ok@1.0.0"), 1));
    }

    #[test]
    fn remotes_and_what_pado_cannot_run() {
        let remote = one(json!({"name": "com.acme/remote", "version": "2.0.0", "remotes": [{"type": "sse", "url": "https://old.example/sse"}, {"type": "streamable-http", "url": "https://mcp.example/mcp", "headers": [{"name": "Authorization", "isRequired": true}, {"name": "X-Team"}]}]}));
        assert_eq!(remote.line.as_deref(), Ok("remote = https://mcp.example/mcp"));
        assert_eq!(remote.needs.iter().map(|n| (n.kind, n.name.as_str(), n.secret)).collect::<Vec<_>>(), [("header", "Authorization", true), ("header", "X-Team", false)]);
        assert!(one(json!({"name": "o/x", "remotes": [{"type": "streamable-http", "url": "https://{tenant}.example/mcp"}]})).line.unwrap_err().contains("직접 채울 값"));
        assert!(one(json!({"name": "o/x", "remotes": [{"type": "sse", "url": "https://old.example/sse"}]})).line.unwrap_err().contains("SSE"));
        assert!(one(json!({"name": "o/x", "remotes": [{"type": "streamable-http", "url": "http://plain.example/mcp"}]})).line.is_err());
        assert!(one(json!({"name": "o/x", "packages": [{"registryType": "oci", "identifier": "img"}]})).line.unwrap_err().contains("oci"));
        assert!(one(json!({"name": "o/x", "packages": [{"registryType": "npm", "identifier": "x", "version": "1.0.0", "transport": {"type": "sse"}}]})).line.is_err());
        assert_eq!(one(json!({"name": "o/???"})).line.unwrap_err(), "Pado가 아직 실행할 수 없는 패키지예요 (패키지 없음).");
        assert_eq!(local_name("o/???"), "mcp");
        // Entries without a name are left out, and no more than the limit are read.
        let many: Vec<Value> = (0..MAX_OFFERS + 5).map(|i| json!({"server": {"name": format!("o/s{i}")}})).chain([json!({"server": {}})]).collect();
        assert_eq!(offers(&json!({"servers": many})).len(), MAX_OFFERS);
        assert!(offers(&json!({})).is_empty());
    }
}
