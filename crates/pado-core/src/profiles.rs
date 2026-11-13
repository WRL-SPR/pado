//! Session profiles (docs/multi-session-plan.md, step 1): a named way to start a session — agent,
//! its model and thinking choices, permission mode, where it works, a role, and environment
//! variables for the agent process. Kept in Pado's data folder, where the page can't write. The
//! variables reach every program the agent runs, so a change to them is shown in a native dialog
//! first, and secret values live in Credential Manager ("Pado" / "profile/<id>/<name>"), never in
//! the file or the page.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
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

pub fn load(host: &dyn Host) -> Vec<Profile> {
    file(host).ok().and_then(|f| std::fs::read_to_string(f).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn store(host: &dyn Host, list: &[Profile]) -> Result<(), String> {
    let path = file(host)?;
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(path, serde_json::to_string_pretty(list).unwrap_or_default()).map_err(|e| e.to_string())
}

/// The variables a profile gives its agent: plain values, and secrets read just now.
pub fn env_of(host: &dyn Host, id: &str) -> Result<Vec<(String, String)>, String> {
    let p = load(host).into_iter().find(|p| p.id == id).ok_or("세션 프로필을 찾지 못했어요")?;
    Ok(p.env.iter().filter_map(|v| if v.secret { secret::get(&p.id, &v.name).map(|s| (v.name.clone(), s)) } else { Some((v.name.clone(), v.value.clone())) }).collect())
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
    let old = load(host).into_iter().find(|p| !profile.id.is_empty() && p.id == profile.id);
    if env_changed(old.as_ref(), &profile) && !confirm(host, &profile.name, &profile.env) {
        return Ok(None);
    }
    if profile.id.is_empty() {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        profile.id = format!("profile-{t:x}");
    }
    for v in profile.env.iter_mut().filter(|v| v.secret) {
        if !v.value.is_empty() {
            secret::set(&profile.id, &v.name, &v.value)?;
        }
        v.value.clear();
    }
    let _guard = LOCK.lock().unwrap();
    let mut list = load(host);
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
    let mut list = load(host);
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
