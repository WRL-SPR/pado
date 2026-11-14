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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
