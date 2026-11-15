//! Session profiles (docs/multi-session-plan.md, step 1): a named way to start a session — agent,
//! its model and thinking choices, permission mode, where it works, a role, and environment
//! variables for the agent process. Kept in Pado's data folder, where the page can't write. The
//! variables reach every program the agent runs, so a change to them is shown in a native dialog
//! first, and secret values live in Credential Manager ("Pado" / "profile/<id>/<name>"), never in
//! the file or the page.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::io::Read;
use std::sync::Mutex;

use crate::{Confirm, Host};

#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Debug)]
pub struct EnvVar {
    pub name: String,
    /// Empty for a secret: its value is in Credential Manager.
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub secret: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub agent: String,
    /// "quick", "plan" or "plan-only".
    pub mode: String,
    /// "folder" (the open folder) or "copy" (a new worktree per session).
    pub place: String,
    #[serde(default)]
    pub role: String,
    /// The agent's own session choices (model, thinking level), by option id.
    #[serde(default)]
    pub options: BTreeMap<String, String>,
    #[serde(default)]
    pub env: Vec<EnvVar>,
}

/// Variables Pado itself relies on to find and start programs, and its own internal ones.
const RESERVED: [&str; 6] = ["PATH", "PATHEXT", "COMSPEC", "SYSTEMROOT", "WINDIR", "NODE_OPTIONS"];

fn check_name(name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 100 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') || name.starts_with(|c: char| c.is_ascii_digit()) {
        return Err(format!("환경 변수 이름은 영문, 숫자, _만 쓸 수 있어요: {name}"));
    }
    let upper = name.to_ascii_uppercase();
    if RESERVED.contains(&upper.as_str()) || upper.starts_with("PADO_") {
        return Err(format!("{name}은(는) Pado가 쓰는 변수라 정할 수 없어요"));
    }
    Ok(())
}

fn check(p: &Profile) -> Result<(), String> {
    if p.name.trim().is_empty() || p.name.len() > 60 {
        return Err("프로필 이름을 60자 안으로 적어 주세요".into());
    }
    if !["quick", "plan", "plan-only"].contains(&p.mode.as_str()) {
        return Err(format!("알 수 없는 작업 방식: {}", p.mode));
    }
    if !["folder", "copy"].contains(&p.place.as_str()) {
        return Err(format!("알 수 없는 작업 위치: {}", p.place));
    }
    if p.id.len() > 100 || p.agent.len() > 100 || p.role.len() > 64 || p.env.len() > 32 || p.options.len() > 16 {
        return Err("프로필의 항목 수나 글자 수가 한도를 넘었어요".into());
    }
    if p.options.iter().any(|(k,v)| k.len() > 64 || v.len() > 256 || k.contains('\0') || v.contains('\0')) {
        return Err("프로필 옵션이 너무 길거나 쓸 수 없는 글자가 있어요".into());
    }
    let mut seen = std::collections::HashSet::new();
    for v in &p.env {
        check_name(&v.name)?;
        if !seen.insert(v.name.to_ascii_uppercase()) {
            return Err(format!("같은 환경 변수가 두 번 있어요: {}", v.name));
        }
        if v.value.len() > 4000 || v.value.contains(['\0']) {
            return Err(format!("{}의 값이 너무 길거나 쓸 수 없는 글자가 있어요", v.name));
        }
    }
    Ok(())
}

mod secret {
    fn entry(id: &str, key: &str) -> Option<keyring::Entry> {
        keyring::Entry::new("Pado", &format!("profile/{id}/{key}")).ok()
    }
    pub fn set(id: &str, key: &str, value: &str) -> Result<(), String> {
        entry(id, key).ok_or("자격 증명 관리자를 열지 못했어요")?.set_password(value).map_err(|e| format!("비밀값을 저장하지 못했어요: {e}"))
    }
    pub fn get(id: &str, key: &str) -> Option<String> {
        entry(id, key)?.get_password().ok()
    }
    pub fn delete(id: &str, key: &str) {
        if let Some(e) = entry(id, key) {
            let _ = e.delete_credential();
        }
    }
}

static LOCK: Mutex<()> = Mutex::new(());

fn file(host: &dyn Host) -> Result<PathBuf, String> {
    Ok(host.data_dir()?.join("session-profiles.json"))
}

pub const MAX_PROFILES: usize = 64;
const MAX_BYTES: u64 = 8 * 1024 * 1024;
pub fn load_checked(host: &dyn Host) -> Result<Vec<Profile>, String> {
    let file = match std::fs::File::open(file(host)?) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(format!("프로필을 읽지 못했어요: {e}")),
    };
    let mut data = vec![];
    file.take(MAX_BYTES+1).read_to_end(&mut data).map_err(|e| e.to_string())?;
    if data.len() as u64 > MAX_BYTES { return Err("프로필 파일은 8MiB까지 읽어요".into()); }
    let list: Vec<Profile> = serde_json::from_slice(&data).map_err(|e| format!("프로필 파일을 읽지 못했어요: {e}"))?;
    if list.len() > MAX_PROFILES { return Err("프로필은 64개까지예요. 기존 파일은 그대로 두었어요".into()); }
    for p in &list { check(p)?; }
    Ok(list)
}
pub fn load(host: &dyn Host) -> Vec<Profile> { load_checked(host).unwrap_or_default() }

/// Permission mapping shared by profile starts in both shells.
pub fn cli_mode(agent: &str, mode: &str) -> Result<String, String> {
    if !["quick", "plan", "plan-only"].contains(&mode) { return Err("알 수 없는 프로필 작업 방식".into()); }
    Ok(match agent {
        "claude" => if mode == "quick" { "acceptEdits" } else if mode == "plan-only" { "plan" } else { "default" },
        "codex" => if mode == "plan-only" { "read-only" } else { "workspace-write" },
        _ => return Err("이 프로필은 ACP 연결이 필요해요".into()),
    }.into())
}
pub fn role_preamble(name: &str, md: &str) -> Result<String, String> {
    if name.is_empty() || name.len() > 64 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err("잘못된 역할 이름이에요".into());
    }
    if md.len() > 128 * 1024 { return Err("역할 문서는 128KiB까지 읽어요".into()); }
    let body = if md.starts_with("---") {
        md.lines().skip(1).position(|line| line.trim() == "---").map(|end| md.lines().skip(end+2).collect::<Vec<_>>().join("\n")).ok_or("역할 문서의 머리말이 끝나지 않았어요")?
    } else { md.to_string() };
    if body.len() > 16000 { return Err("역할 본문은 16,000바이트까지예요".into()); }
    Ok(format!("[역할: {name}] 이 작업 동안 아래 역할대로 일해 주세요. (Pado 절차 라이브러리의 역할이에요.)\n\n{}\n\n---\n\n", body.trim()))
}
/// What a role from the library says, as the start of a prompt. The name is checked before it is
/// joined to the library path, and the file must lie inside the library.
pub fn role_text(host: &dyn Host, name: &str) -> Result<String, String> {
    role_preamble(name, "")?;
    let base = host.data_dir()?.join("library");
    let path = base.join(name).join("SKILL.md");
    if !crate::places::inside(&base, &path) { return Err("역할이 절차 라이브러리 밖을 가리켜요".into()); }
    let mut md = String::new();
    std::fs::File::open(path).and_then(|f| f.take(128*1024+1).read_to_string(&mut md)).map_err(|e| format!("역할을 읽지 못했어요: {e}"))?;
    role_preamble(name, &md)
}
#[derive(Serialize)]
pub struct Prepared { pub profile: Profile, pub mode: String, pub role: String }
pub fn prepare(host: &dyn Host, id: &str) -> Result<Prepared, String> {
    let mut profile = load_checked(host)?.into_iter().find(|p| p.id == id).ok_or("세션 프로필을 찾지 못했어요")?;
    let mode = if ["claude", "codex"].contains(&profile.agent.as_str()) { cli_mode(&profile.agent, &profile.mode)? } else { profile.mode.clone() };
    let role = if profile.role.is_empty() { String::new() } else { role_text(host, &profile.role)? };
    // A prepared profile is sent to a screen; environment values stay in the backend.
    profile.env.clear();
    Ok(Prepared { profile, mode, role })
}

fn store(host: &dyn Host, list: &[Profile]) -> Result<(), String> {
    let path = file(host)?;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    let text = serde_json::to_vec_pretty(list).map_err(|e| e.to_string())?;
    if list.len() > MAX_PROFILES || text.len() as u64 > MAX_BYTES { return Err("프로필 저장 한도에 닿았어요. 사용하지 않는 프로필을 정리해 주세요".into()); }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(|e| e.to_string())?;
    std::fs::rename(tmp, path).map_err(|e| e.to_string())
}

/// The variables a profile gives its agent: plain values, and secrets read just now.
pub fn env_of(host: &dyn Host, id: &str) -> Result<Vec<(String, String)>, String> {
    let p = load_checked(host)?.into_iter().find(|p| p.id == id).ok_or("세션 프로필을 찾지 못했어요")?;
    p.env.iter().map(|v| if v.secret { secret::get(&p.id, &v.name).map(|s| (v.name.clone(), s)).ok_or_else(|| format!("{}의 비밀값을 찾지 못했어요", v.name)) } else { Ok((v.name.clone(), v.value.clone())) }).collect()
}

/// What the dialog lists: each variable with its value, secrets hidden.
fn describe(env: &[EnvVar]) -> Vec<String> {
    env.iter().map(|v| if v.secret { format!("{} = (비밀값, 자격 증명 관리자에 저장)", v.name) } else { format!("{} = {}", v.name, v.value) }).collect()
}

/// Whether saving `new` over `old` changes what the agent process gets.
fn env_changed(old: Option<&Profile>, new: &Profile) -> bool {
    let names = |p: &Profile| p.env.iter().map(|v| (v.name.clone(), v.secret, if v.secret { String::new() } else { v.value.clone() })).collect::<Vec<_>>();
    // A secret with a value typed in is a new value, even under the same name.
    old.map_or(!new.env.is_empty(), |o| names(o) != names(new)) || new.env.iter().any(|v| v.secret && !v.value.is_empty())
}

fn confirm(host: &dyn Host, name: &str, env: &[EnvVar]) -> bool {
    let text = format!(
        "세션 프로필 '{name}'의 에이전트에게 다음 환경 변수를 줄까요? 에이전트와 에이전트가 실행하는 모든 프로그램이 이 값을 받아요.\n\n{}\n\n직접 정한 값이 아니라면 취소하세요.",
        if env.is_empty() { "(환경 변수 없음)".to_string() } else { describe(env).join("\n") }
    );
    host.confirm(&Confirm { title: "환경 변수 확인", text: &text, ok: "저장", cancel: "취소" })
}

/// Adds or replaces a profile (an empty id makes a new one). A secret sent without a value keeps
/// the one stored. Returns None when the user declines the variables. Waits for that answer, so
/// not for the UI thread.
pub fn save(host: &dyn Host, mut profile: Profile) -> Result<Option<Vec<Profile>>, String> {
    profile.name = profile.name.trim().to_string();
    check(&profile)?;
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut list = load_checked(host)?;
    let old = list.iter().find(|p| !profile.id.is_empty() && p.id == profile.id).cloned();
    if old.is_none() && list.len() >= MAX_PROFILES { return Err("프로필은 64개까지예요. 사용하지 않는 프로필을 정리해 주세요".into()); }
    if env_changed(old.as_ref(), &profile) && !confirm(host, &profile.name, &profile.env) {
        return Ok(None);
    }
    if profile.id.is_empty() {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        profile.id = format!("profile-{t:x}");
    }
    let mut preview = profile.clone();
    for v in preview.env.iter_mut().filter(|v| v.secret) { v.value.clear(); }
    let mut proposed = list.clone();
    match proposed.iter_mut().find(|p|p.id == preview.id) { Some(p) => *p = preview, None => proposed.push(preview) }
    if serde_json::to_vec_pretty(&proposed).map_err(|e|e.to_string())?.len() as u64 > MAX_BYTES { return Err("프로필 파일 저장 한도에 닿았어요".into()); }
    for v in profile.env.iter_mut().filter(|v| v.secret) {
        if !v.value.is_empty() {
            secret::set(&profile.id, &v.name, &v.value)?;
        }
        v.value.clear();
    }
    if let Some(o) = list.iter().find(|p| p.id == profile.id) {
        // Secrets that are gone, or no longer secret, leave Credential Manager.
        for v in o.env.iter().filter(|v| v.secret && !profile.env.iter().any(|n| n.secret && n.name == v.name)) {
            secret::delete(&o.id, &v.name);
        }
    }
    match list.iter_mut().find(|p| p.id == profile.id) {
        Some(p) => *p = profile,
        None => list.push(profile),
    }
    store(host, &list)?;
    Ok(Some(list))
}

pub fn remove(host: &dyn Host, id: &str) -> Result<Vec<Profile>, String> {
    let _guard = LOCK.lock().unwrap();
    let mut list = load_checked(host)?;
    for p in list.iter().filter(|p| p.id == id) {
        p.env.iter().filter(|v| v.secret).for_each(|v| secret::delete(&p.id, &v.name));
    }
    list.retain(|p| p.id != id);
    store(host, &list)?;
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(env: Vec<EnvVar>) -> Profile {
        Profile { id: "p".into(), name: "작업자".into(), agent: "codex".into(), mode: "quick".into(), place: "copy".into(), env, ..Default::default() }
    }
    fn var(name: &str, value: &str, secret: bool) -> EnvVar {
        EnvVar { name: name.into(), value: value.into(), secret }
    }

    #[test]
    fn permissions_roles_and_profile_fields_are_bounded_and_shared() {
        assert_eq!(cli_mode("claude", "quick").unwrap(), "acceptEdits");
        assert_eq!(cli_mode("claude", "plan").unwrap(), "default");
        assert_eq!(cli_mode("codex", "plan-only").unwrap(), "read-only");
        assert!(cli_mode("codex", "yolo").is_err());
        let role = role_preamble("reviewer", "---\r\nname: reviewer\r\n---\r\n\r\n읽기만 해요").unwrap();
        assert!(role.contains("읽기만 해요") && !role.contains("name: reviewer"));
        assert!(role_preamble("../outside", "x").is_err());
        assert!(role_preamble("reviewer", &"x".repeat(16001)).is_err());
        assert!(check(&Profile { env: vec![var("X", "a", false); 33], ..profile(vec![]) }).is_err());
    }
    #[test]
    fn refuses_variables_pado_relies_on() {
        for n in ["PATH", "Path", "NODE_OPTIONS", "ComSpec", "PADO_GATE_TOKEN", "1ABC", "A-B", ""] {
            assert!(check(&profile(vec![var(n, "x", false)])).is_err(), "{n}");
        }
        assert!(check(&profile(vec![var("RUST_LOG", "debug", false), var("OPENAI_API_KEY", "", true)])).is_ok());
        assert!(check(&profile(vec![var("A", "1", false), var("a", "2", false)])).is_err());
        assert!(check(&Profile { mode: "yolo".into(), ..profile(vec![]) }).is_err());
    }

    #[test]
    fn asks_again_only_when_the_variables_change() {
        let old = profile(vec![var("RUST_LOG", "debug", false), var("TOKEN", "", true)]);
        assert!(!env_changed(Some(&old), &old.clone()));
        assert!(env_changed(Some(&old), &profile(vec![var("RUST_LOG", "info", false), var("TOKEN", "", true)])));
        assert!(env_changed(Some(&old), &profile(vec![var("RUST_LOG", "debug", false), var("TOKEN", "new", true)])));
        assert!(env_changed(Some(&old), &profile(vec![var("RUST_LOG", "debug", false)])));
        assert!(!env_changed(None, &profile(vec![])));
        assert!(env_changed(None, &profile(vec![var("A", "1", false)])));
    }

    #[test]
    fn hides_secret_values_in_the_dialog() {
        let lines = describe(&[var("RUST_LOG", "debug", false), var("TOKEN", "abc", true)]);
        assert_eq!(lines[0], "RUST_LOG = debug");
        assert!(!lines[1].contains("abc"));
    }
}

#[cfg(test)]
mod host_tests {
    use super::*;
    use crate::DirHost;

    #[test]
    fn prepared_profiles_hide_variables_and_invalid_files_are_never_replaced() {
        let host = DirHost(std::env::temp_dir().join(format!("pado-prepared-profiles-{}", std::process::id())));
        std::fs::create_dir_all(host.0.join("library/reviewer")).unwrap();
        std::fs::write(host.0.join("library/reviewer/SKILL.md"), "---\nname: reviewer\n---\n읽기만 해요").unwrap();
        let p = Profile { id: "p".into(), name: "검토".into(), agent: "codex".into(), mode: "plan-only".into(), place: "folder".into(), role: "reviewer".into(), env: vec![EnvVar { name: "RUST_LOG".into(), value: "warn".into(), secret: false }], ..Default::default() };
        store(&host, &[p.clone()]).unwrap();
        let prepared = prepare(&host, "p").unwrap();
        assert!(prepared.profile.env.is_empty() && prepared.role.contains("읽기만 해요"));
        assert_eq!(prepared.mode, "read-only");
        assert_eq!(env_of(&host, "p").unwrap(), [("RUST_LOG".into(), "warn".into())]);
        let path = file(&host).unwrap();
        std::fs::write(&path, "broken").unwrap();
        assert!(save(&host, Profile { env: vec![], ..p.clone() }).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "broken");
        std::fs::write(&path, serde_json::to_vec(&vec![p; MAX_PROFILES+1]).unwrap()).unwrap();
        assert!(load_checked(&host).is_err());
        std::fs::remove_dir_all(host.0).unwrap();
    }
    #[test]
    fn variables_nobody_confirmed_are_not_saved() {
        let host = DirHost(std::env::temp_dir().join(format!("pado-core-profiles-{}", std::process::id())));
        let _ = std::fs::remove_dir_all(&host.0);
        let plain = Profile { name: "검토자".into(), agent: "claude".into(), mode: "plan".into(), place: "folder".into(), ..Default::default() };
        let saved = save(&host, plain.clone()).unwrap().unwrap();
        assert_eq!((saved.len(), saved[0].name.as_str()), (1, "검토자"));
        // DirHost declines every question, as a closed dialog would.
        let with_env = Profile { env: vec![EnvVar { name: "RUST_LOG".into(), value: "debug".into(), secret: false }], ..plain };
        assert!(save(&host, with_env).unwrap().is_none());
        assert_eq!(load(&host).len(), 1);
        assert!(remove(&host, &saved[0].id).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&host.0);
    }
}
