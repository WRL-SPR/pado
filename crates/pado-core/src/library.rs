//! Engine 4, the procedure library (docs/procedure-library-plan.md): skills, roles and flows in one
//! SKILL.md format, kept in Pado's data folder (`library/<name>/`) as the source of truth. Every
//! save keeps the previous version; any version can be compared and brought back. Exporting copies
//! a procedure into the agents' skill folders ([`skill_roots`]), marked as Pado's, and a copy that
//! was edited there is not overwritten without the user saying so.
//!
//! What is kept is bounded: [`MAX_PROCEDURES`] procedures, [`MAX_BYTES`] a file, and [`KEEP`]
//! earlier versions of each, the oldest going first.
//!
//! Every function takes the library folder and the skill folders, so both can be somewhere else
//! in a test. Nothing here asks: a shell does that before a call that loses something.
use crate::Host;
use serde::Serialize;
use std::path::{Path, PathBuf};

const VERSIONS: &str = ".versions";
/// How many earlier versions of a procedure are kept.
pub const KEEP: usize = 20;
/// How many procedures the library holds; past it a new one is refused until one is deleted.
pub const MAX_PROCEDURES: usize = 500;
/// The longest SKILL.md or flow.js.
pub const MAX_BYTES: usize = 200_000;
/// Marks a skill folder Pado wrote; for exports it also records what was written.
pub const MARKER: &str = ".pado-skill.json";

pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') && !name.starts_with('-')
}

pub fn dir(host: &dyn Host) -> Result<PathBuf, String> {
    Ok(host.data_dir()?.join("library"))
}

/// The user-level skill folders the agents read, in the order Pado installs to them.
pub fn skill_roots() -> Result<Vec<PathBuf>, String> {
    let h = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).ok_or("홈 폴더를 찾지 못했어요")?;
    Ok(vec![
        // Codex, Gemini CLI and OpenCode.
        h.join(".agents").join("skills"),
        // Claude Code (OpenCode reads it too).
        h.join(".claude").join("skills"),
        // Antigravity CLI.
        h.join(".gemini").join("antigravity-cli").join("skills"),
    ])
}

fn proc_dir(root: &Path, name: &str) -> Result<PathBuf, String> {
    if !valid_name(name) {
        return Err("이름은 영문, 숫자, -, _만 쓸 수 있어요 (64자까지)".into());
    }
    Ok(root.join(name))
}

/// A cheap content fingerprint (FNV-1a), to tell whether an exported copy was edited.
fn fingerprint(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

/// `key: value` lines of SKILL.md's front matter.
pub(crate) fn front(md: &str) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    let Some(rest) = md.strip_prefix("---").map(|r| r.trim_start_matches(['\r', '\n'])) else { return out };
    let mut last: Option<String> = None;
    for line in rest.lines() {
        if line.trim() == "---" {
            break;
        }
        // An indented line continues a YAML block value ("description: >-" and the lines under it).
        if line.starts_with([' ', '\t']) {
            if let Some(k) = &last {
                let v = out.entry(k.clone()).or_default();
                if !v.is_empty() {
                    v.push(' ');
                }
                v.push_str(line.trim());
            }
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            let v = v.trim().trim_matches('"');
            let block = matches!(v, ">" | ">-" | "|" | "|-" | "");
            out.insert(k.trim().to_string(), if block { String::new() } else { v.to_string() });
            last = Some(k.trim().to_string());
        }
    }
    out
}

/// The files of a procedure (relative paths), without its version history.
fn files(dir: &Path) -> Vec<PathBuf> {
    fn walk(base: &Path, at: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(at).into_iter().flatten().flatten() {
            let p = e.path();
            let name = e.file_name();
            if name == VERSIONS || name == MARKER {
                continue;
            }
            if p.is_dir() {
                walk(base, &p, out);
            } else if let Ok(rel) = p.strip_prefix(base) {
                out.push(rel.to_path_buf());
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

fn copy_files(from: &Path, to: &Path) -> Result<(), String> {
    for rel in files(from) {
        let target = to.join(&rel);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::copy(from.join(&rel), &target).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn versions_of(dir: &Path) -> Vec<u32> {
    let mut v: Vec<u32> = std::fs::read_dir(dir.join(VERSIONS)).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.parse().ok()).collect();
    v.sort();
    v
}

#[derive(Serialize, Clone, Debug)]
pub struct Procedure {
    pub name: String,
    /// "skill", "role" or "flow" (`pado-kind` in the front matter; skill when absent).
    pub kind: String,
    pub description: String,
    /// How many earlier versions are kept.
    pub versions: usize,
    /// Copied into the agents' skill folders.
    pub exported: bool,
    /// An exported copy was edited outside Pado since the last export.
    pub changed_outside: bool,
    pub files: Vec<String>,
    /// Where it was taken from, for one that came from outside ([`import`]).
    pub source: Option<String>,
}

fn describe(root: &Path, name: &str, skill_roots: &[PathBuf]) -> Option<Procedure> {
    let dir = root.join(name);
    let md = std::fs::read_to_string(dir.join("SKILL.md")).ok()?;
    let fm = front(&md);
    let mut exported = false;
    let mut changed = false;
    for r in skill_roots {
        let copy = r.join(name);
        let Ok(marker) = std::fs::read_to_string(copy.join(MARKER)) else { continue };
        let marker: serde_json::Value = serde_json::from_str(&marker).unwrap_or_default();
        if marker["library"] != true {
            continue;
        }
        exported = true;
        let now = std::fs::read(copy.join("SKILL.md")).map(|b| fingerprint(&b)).unwrap_or_default();
        if marker["fingerprint"].as_str().is_some_and(|f| f != now) {
            changed = true;
        }
    }
    Some(Procedure {
        name: name.into(),
        kind: fm.get("pado-kind").cloned().filter(|k| ["skill", "role", "flow"].contains(&k.as_str())).unwrap_or_else(|| "skill".into()),
        description: fm.get("description").cloned().unwrap_or_default(),
        versions: versions_of(&dir).len(),
        exported,
        changed_outside: changed,
        files: files(&dir).iter().map(|p| p.to_string_lossy().replace('\\', "/")).collect(),
        source: std::fs::read_to_string(dir.join(MARKER)).ok().and_then(|m| serde_json::from_str::<serde_json::Value>(&m).ok()).and_then(|m| m["source"].as_str().map(String::from)),
    })
}

fn list_in(root: &Path, skill_roots: &[PathBuf]) -> Vec<Procedure> {
    let mut out: Vec<Procedure> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            valid_name(&name).then(|| describe(root, &name, skill_roots)).flatten()
        })
        .collect();
    out.sort_by(|a, b| a.kind.cmp(&b.kind).then(a.name.cmp(&b.name)));
    out
}

fn check_md(skill_md: &str) -> Result<(), String> {
    if !skill_md.trim_start().starts_with("---") {
        return Err("SKILL.md는 --- 로 시작하는 머리글(name, description)이 있어야 해요".into());
    }
    if skill_md.len() > MAX_BYTES {
        return Err("너무 길어요 (200KB까지)".into());
    }
    Ok(())
}

/// Keeps what a procedure holds now as its next version; past [`KEEP`] the oldest go.
fn keep_version(dir: &Path) -> Result<(), String> {
    if dir.join("SKILL.md").is_file() {
        let n = versions_of(dir).last().copied().unwrap_or(0) + 1;
        let keep = dir.join(VERSIONS).join(n.to_string());
        std::fs::create_dir_all(&keep).map_err(|e| e.to_string())?;
        copy_files(dir, &keep)?;
        let all = versions_of(dir);
        for old in all.iter().take(all.len().saturating_sub(KEEP)) {
            let _ = std::fs::remove_dir_all(dir.join(VERSIONS).join(old.to_string()));
        }
    }
    Ok(())
}

/// Saves SKILL.md (and, for a flow, flow.js), keeping what was there as the next version.
fn save_in(root: &Path, name: &str, skill_md: &str, flow_js: Option<&str>) -> Result<usize, String> {
    let dir = proc_dir(root, name)?;
    check_md(skill_md)?;
    if flow_js.is_some_and(|f| f.len() > MAX_BYTES) {
        return Err("너무 길어요 (200KB까지)".into());
    }
    if !dir.join("SKILL.md").is_file() && std::fs::read_dir(root).into_iter().flatten().flatten().filter(|e| e.path().join("SKILL.md").is_file()).count() >= MAX_PROCEDURES {
        return Err(format!("라이브러리에는 {MAX_PROCEDURES}개까지 둬요. 쓰지 않는 것을 지워 주세요"));
    }
    keep_version(&dir)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("SKILL.md"), skill_md).map_err(|e| e.to_string())?;
    if let Some(js) = flow_js {
        std::fs::write(dir.join("flow.js"), js).map_err(|e| e.to_string())?;
    }
    Ok(versions_of(&dir).len())
}

/// Copies a procedure into one skill folder, marking it Pado's with what was written. A folder the
/// user made there (no marker) is never touched; one Pado wrote but that was edited since needs `force`.
fn export_to(src: &Path, target: &Path, force: bool) -> Result<(), String> {
    if target.exists() {
        let marker = std::fs::read_to_string(target.join(MARKER)).map_err(|_| format!("{}에 직접 만든 같은 이름의 스킬이 있어요", target.display()))?;
        let marker: serde_json::Value = serde_json::from_str(&marker).unwrap_or_default();
        let now = std::fs::read(target.join("SKILL.md")).map(|b| fingerprint(&b)).unwrap_or_default();
        if !force && marker["fingerprint"].as_str().is_some_and(|f| f != now) {
            return Err("changed".into());
        }
        std::fs::remove_dir_all(target).map_err(|e| e.to_string())?;
    }
    std::fs::create_dir_all(target).map_err(|e| e.to_string())?;
    copy_files(src, target)?;
    let written = std::fs::read(target.join("SKILL.md")).map(|b| fingerprint(&b)).unwrap_or_default();
    let marker = serde_json::json!({ "source": "Pado 절차 라이브러리", "library": true, "fingerprint": written, "installedAt": 0 });
    std::fs::write(target.join(MARKER), marker.to_string()).map_err(|e| e.to_string())
}

fn unexport_from(target: &Path) -> Result<(), String> {
    let is_ours = std::fs::read_to_string(target.join(MARKER)).ok().and_then(|m| serde_json::from_str::<serde_json::Value>(&m).ok()).is_some_and(|m| m["library"] == true);
    if is_ours {
        std::fs::remove_dir_all(target).map_err(|e| e.to_string())?;
    }
    Ok(())
}

// ------------------------------------------------------------------------------- For shells

/// The procedures, by kind and name. The first time, skills Pado installed before the library
/// existed come in once, as they are.
pub fn list(root: &Path, skill_roots: &[PathBuf]) -> Result<Vec<Procedure>, String> {
    if !root.exists() {
        std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
        for r in skill_roots {
            for e in std::fs::read_dir(r).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if valid_name(&name) && e.path().join(MARKER).is_file() && e.path().join("SKILL.md").is_file() && !root.join(&name).exists() {
                    let _ = copy_files(&e.path(), &root.join(&name));
                }
            }
        }
    }
    Ok(list_in(root, skill_roots))
}

#[derive(Serialize)]
pub struct Content {
    pub skill_md: String,
    pub flow_js: Option<String>,
}

fn read_at(dir: &Path) -> Result<Content, String> {
    Ok(Content {
        skill_md: std::fs::read_to_string(dir.join("SKILL.md")).map_err(|_| "SKILL.md가 없어요".to_string())?,
        flow_js: std::fs::read_to_string(dir.join("flow.js")).ok(),
    })
}

pub fn read(root: &Path, name: &str, version: Option<u32>) -> Result<Content, String> {
    let d = proc_dir(root, name)?;
    match version {
        Some(n) => read_at(&d.join(VERSIONS).join(n.to_string())),
        None => read_at(&d),
    }
}

pub fn versions(root: &Path, name: &str) -> Result<Vec<u32>, String> {
    Ok(versions_of(&proc_dir(root, name)?))
}

/// Pado's copies of a procedure in the agents' folders are written again from the library, except
/// one that was edited there since.
fn refresh_exports(root: &Path, skill_roots: &[PathBuf], name: &str) {
    for r in skill_roots {
        if r.join(name).join(MARKER).is_file() {
            let _ = export_to(&root.join(name), &r.join(name), false);
        }
    }
}

/// Saves a procedure; returns how many earlier versions are kept. An exported procedure is
/// exported again, unless its copy was edited outside.
pub fn save(root: &Path, skill_roots: &[PathBuf], name: &str, skill_md: &str, flow_js: Option<&str>) -> Result<usize, String> {
    let n = save_in(root, name, skill_md, flow_js)?;
    refresh_exports(root, skill_roots, name);
    Ok(n)
}

/// Takes a checked skill from outside into the library, with where it came from. **The shell has
/// shown the user the check and the content first.** What a procedure of that name held is kept as
/// a version, so nothing is lost; the agents' folders get it only when it is exported.
pub fn import(root: &Path, skill_roots: &[PathBuf], c: &crate::skills::Candidate, now_ms: u64) -> Result<usize, String> {
    use crate::skills::{MAX_FILES, MAX_TOTAL, clashing, safe_path};
    let dir = proc_dir(root, &c.name)?;
    check_md(&c.skill_md)?;
    if c.files.len() > MAX_FILES || c.files.iter().map(|(_, b)| b.len() as u64).sum::<u64>() > MAX_TOTAL {
        return Err("스킬이 너무 커요".into());
    }
    // Nothing may land outside the folder, in the version history, or on Pado's own marker, by
    // any case of their names (Windows doesn't tell `.Versions` from `.versions`), nor on another
    // of its files: what is written is what the user was shown.
    let pado_own = |p: &str| p.split('/').next().is_some_and(|top| top.eq_ignore_ascii_case(VERSIONS)) || p.eq_ignore_ascii_case(MARKER);
    if let Some((bad, _)) = c.files.iter().find(|(p, _)| !safe_path(p) || pado_own(p)) {
        return Err(format!("가져올 수 없는 파일 이름이 있어요: {}", bad.chars().take(80).collect::<String>()));
    }
    if let Some(twin) = clashing(c.files.iter().map(|(p, _)| p.as_str())) {
        return Err(format!("대소문자만 다른 같은 이름의 파일이 있어요: {}", twin.chars().take(80).collect::<String>()));
    }
    if !dir.join("SKILL.md").is_file() && std::fs::read_dir(root).into_iter().flatten().flatten().filter(|e| e.path().join("SKILL.md").is_file()).count() >= MAX_PROCEDURES {
        return Err(format!("라이브러리에는 {MAX_PROCEDURES}개까지 둬요. 쓰지 않는 것을 지워 주세요"));
    }
    keep_version(&dir)?;
    for old in files(&dir) {
        let _ = std::fs::remove_file(dir.join(old));
    }
    for (path, bytes) in &c.files {
        let target = dir.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&target, bytes).map_err(|e| e.to_string())?;
    }
    let marker = serde_json::json!({ "source": c.source, "commit": c.commit, "installedAt": now_ms });
    std::fs::write(dir.join(MARKER), marker.to_string()).map_err(|e| e.to_string())?;
    refresh_exports(root, skill_roots, &c.name);
    Ok(versions_of(&dir).len())
}

/// The most of a comparison that is made, in characters; past it the rest is named, not shown.
pub const MAX_DIFF: usize = 20_000;

/// What each file of a procedure says. A file that isn't text (or is too long to compare) is
/// stood for by its size and fingerprint, so a change to it still shows as a change.
fn texts(files: impl Iterator<Item = (String, Vec<u8>)>) -> std::collections::BTreeMap<String, String> {
    files
        .map(|(path, bytes)| {
            let stand_in = || format!("(글이 아닌 파일 또는 긴 파일: {}바이트, {})", bytes.len(), fingerprint(&bytes));
            let text = if bytes.len() > MAX_BYTES { stand_in() } else { String::from_utf8(bytes.clone()).unwrap_or_else(|_| stand_in()) };
            (path, text)
        })
        .collect()
}

fn texts_in(dir: &Path) -> std::collections::BTreeMap<String, String> {
    texts(files(dir).into_iter().filter_map(|rel| Some((rel.to_string_lossy().replace('\\', "/"), std::fs::read(dir.join(&rel)).ok()?))))
}

/// The difference between two sets of files, in the usual `-`/`+` form (pado-board's, the one a
/// turn's review uses). Empty when nothing differs.
fn difference(before: &std::collections::BTreeMap<String, String>, after: &std::collections::BTreeMap<String, String>) -> String {
    let paths: std::collections::BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    let changed: Vec<pado_board::check::Changed> = paths
        .into_iter()
        .filter(|path| before.get(*path) != after.get(*path))
        .map(|path| pado_board::check::Changed { path: path.clone(), before: before.get(path).cloned(), after: after.get(path).cloned() })
        .collect();
    pado_board::check::diff_text(&changed, MAX_DIFF)
}

/// What changed from an earlier version of a procedure to what it holds now.
pub fn compare(root: &Path, name: &str, version: u32) -> Result<String, String> {
    let dir = proc_dir(root, name)?;
    let old = dir.join(VERSIONS).join(version.to_string());
    if !old.join("SKILL.md").is_file() {
        return Err("그 버전이 없어요".into());
    }
    Ok(difference(&texts_in(&old), &texts_in(&dir)))
}

/// What taking a skill in would change in the procedure of that name. Empty when there is no
/// such procedure, or it already holds exactly this.
pub fn diff_with(root: &Path, c: &crate::skills::Candidate) -> String {
    let Ok(dir) = proc_dir(root, &c.name) else { return String::new() };
    if !dir.join("SKILL.md").is_file() {
        return String::new();
    }
    difference(&texts_in(&dir), &texts(c.files.iter().cloned()))
}

/// Where a procedure that came from outside was taken from, to look there for something newer.
#[derive(Clone, Debug, PartialEq)]
pub struct Origin {
    /// owner/name
    pub repo: String,
    pub dir: String,
    pub commit: String,
}

pub fn origin(root: &Path, name: &str) -> Option<Origin> {
    let marker: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(proc_dir(root, name).ok()?.join(MARKER)).ok()?).ok()?;
    // github.com/owner/repo/tree/<commit>/<dir>, as `skills::candidate` writes it.
    let mut parts = marker["source"].as_str()?.strip_prefix("github.com/")?.splitn(5, '/');
    let (owner, repo, tree, _short) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if tree != "tree" || owner.is_empty() || repo.is_empty() {
        return None;
    }
    Some(Origin { repo: format!("{owner}/{repo}"), dir: parts.next().unwrap_or("").to_string(), commit: marker["commit"].as_str()?.to_string() })
}

/// Brings back an earlier version, as a new version (nothing is lost). Every file of that
/// version comes back, and files it didn't have go: a skill from outside may hold more than
/// SKILL.md.
pub fn rollback(root: &Path, skill_roots: &[PathBuf], name: &str, version: u32) -> Result<usize, String> {
    let dir = proc_dir(root, name)?;
    let old = dir.join(VERSIONS).join(version.to_string());
    check_md(&read_at(&old)?.skill_md)?;
    keep_version(&dir)?;
    for file in files(&dir) {
        let _ = std::fs::remove_file(dir.join(file));
    }
    copy_files(&old, &dir)?;
    refresh_exports(root, skill_roots, name);
    Ok(versions_of(&dir).len())
}

/// Copies a procedure into every agent's skill folder, or takes Pado's copies back out. "changed"
/// when a copy was edited there since; `force` then overwrites it.
pub fn export(root: &Path, skill_roots: &[PathBuf], name: &str, on: bool, force: bool) -> Result<(), String> {
    let src = proc_dir(root, name)?;
    if !src.join("SKILL.md").is_file() {
        return Err("그런 절차가 없어요".into());
    }
    for r in skill_roots {
        let target = r.join(name);
        if on {
            std::fs::create_dir_all(r).map_err(|e| e.to_string())?;
            export_to(&src, &target, force)?;
        } else {
            unexport_from(&target)?;
        }
    }
    Ok(())
}

/// Deletes a procedure and Pado's copies of it (versions included).
pub fn delete(root: &Path, skill_roots: &[PathBuf], name: &str) -> Result<(), String> {
    let d = proc_dir(root, name)?;
    for r in skill_roots {
        unexport_from(&r.join(name))?;
    }
    std::fs::remove_dir_all(d).map_err(|e| e.to_string())
}

/// A first SKILL.md for a new procedure of this name.
pub fn template(name: &str) -> String {
    format!("---\nname: {name}\ndescription: 언제 이 스킬을 쓰는지 한두 문장으로 적어요\n---\n\n# {name}\n\n에이전트가 따를 절차를 여기에 적어요.\n")
}

/// A first SKILL.md for a new role of this name: what an agent is told it is for one task
/// (a session profile names it).
pub fn role_template(name: &str) -> String {
    format!("---\nname: {name}\ndescription: 이 역할이 하는 일을 한 문장으로 적어요\npado-kind: role\n---\n\n# {name}\n\n이 작업에서 당신은 …예요.\n\n- 할 것\n- 하지 않을 것\n")
}

/// A first SKILL.md and flow.js for a new flow of this name: steps in a browser, run without an
/// agent (`flows`).
pub fn flow_template(name: &str) -> (String, String) {
    (
        format!("---\nname: {name}\ndescription: 이 흐름이 하는 일과 언제 쓰는지 적어요\npado-kind: flow\n---\n\n# {name}\n\n입력값: url\n\nflow.js를 작업의 브라우저에서 실행해요. 위험한 단계는 검증 관문이 물어요.\n"),
        "// page는 작업 브라우저의 탭이고, input에는 실행할 때 적은 입력값이 들어 있어요.\nexport default async function run(page, input) {\n  await page.goto(input.url);\n}\n".to_string(),
    )
}

/// The procedure a file belongs to, when it is a library procedure's own SKILL.md or flow.js.
pub fn owner(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let mut parts = rel.components();
    let (name, file) = (parts.next()?.as_os_str().to_str()?, parts.next()?.as_os_str().to_str()?);
    (parts.next().is_none() && valid_name(name) && ["SKILL.md", "flow.js"].contains(&file)).then(|| name.to_string())
}

/// For a shell whose editor writes a library file itself: called before the write with the text
/// about to be written, it checks the text and keeps what is there as the next version. Returns
/// the procedure, or None for a file that isn't the library's. [`wrote`] follows the write.
pub fn writing(root: &Path, path: &Path, text: &str) -> Result<Option<String>, String> {
    let Some(name) = owner(root, path) else { return Ok(None) };
    if path.ends_with("SKILL.md") {
        check_md(text)?;
    } else if text.len() > MAX_BYTES {
        return Err("너무 길어요 (200KB까지)".into());
    }
    keep_version(&root.join(&name))?;
    Ok(Some(name))
}

/// After the write [`writing`] allowed: Pado's exported copies follow the library.
pub fn wrote(root: &Path, skill_roots: &[PathBuf], name: &str) {
    refresh_exports(root, skill_roots, name);
}

/// Writes chosen procedures as a Claude Code plugin marketplace (the format of WRL-SPR/pado-skills):
/// `.claude-plugin/marketplace.json`, `plugins/<pack>/skills/<name>/…`, and a README. Only the
/// current version of each goes in; history and Pado's markers stay behind.
pub fn pack_into(root: &Path, names: &[String], pack: &str, description: &str, dest: &Path) -> Result<(), String> {
    if !valid_name(pack) {
        return Err("팩 이름은 영문, 숫자, -, _만 쓸 수 있어요".into());
    }
    if names.is_empty() {
        return Err("내보낼 절차를 골라 주세요".into());
    }
    if dest.exists() {
        return Err(format!("{}이(가) 이미 있어요. 다른 팩 이름을 써 주세요.", dest.display()));
    }
    let mut rows = Vec::new();
    for name in names {
        let src = proc_dir(root, name)?;
        let md = std::fs::read_to_string(src.join("SKILL.md")).map_err(|_| format!("{name}: SKILL.md가 없어요"))?;
        copy_files(&src, &dest.join("plugins").join(pack).join("skills").join(name))?;
        let fm = front(&md);
        rows.push((name.clone(), fm.get("pado-kind").cloned().unwrap_or_else(|| "skill".into()), fm.get("description").cloned().unwrap_or_default()));
    }
    let manifest = serde_json::json!({
        "name": pack,
        "owner": { "name": "" },
        "metadata": { "description": description, "version": "0.1.0" },
        "plugins": [{
            "name": pack,
            "description": description,
            "source": format!("./plugins/{pack}"),
            "skills": names.iter().map(|n| format!("./skills/{n}")).collect::<Vec<_>>(),
        }],
    });
    std::fs::create_dir_all(dest.join(".claude-plugin")).map_err(|e| e.to_string())?;
    std::fs::write(dest.join(".claude-plugin").join("marketplace.json"), serde_json::to_string_pretty(&manifest).unwrap_or_default()).map_err(|e| e.to_string())?;
    let kind = |k: &str| match k {
        "role" => "역할",
        "flow" => "흐름",
        _ => "스킬",
    };
    let table: Vec<String> = rows.iter().map(|(n, k, d)| format!("| {n} | {} | {} |", kind(k), d.replace('|', "/"))).collect();
    let readme = format!(
        "# {pack}\n\n{description}\n\nPado 절차 라이브러리에서 내보낸 팩이에요. Claude Code 플러그인 마켓플레이스 형식이라 Pado와 Claude Code에서 함께 쓸 수 있어요.\n\n| 이름 | 종류 | 설명 |\n|---|---|---|\n{}\n\n## 쓰는 법\n\n이 폴더를 GitHub 저장소로 올린 뒤:\n\n- **Pado:** 에이전트 연결 → 찾아보기 → 출처에 `owner/저장소`를 더해요.\n- **Claude Code:** `/plugin marketplace add owner/저장소` 다음 `/plugin install {pack}@{pack}`\n\n공개하기 전에 라이선스 파일(LICENSE)을 넣고, `.claude-plugin/marketplace.json`의 owner를 채워 주세요.\n",
        table.join("\n")
    );
    std::fs::write(dest.join("README.md"), readme).map_err(|e| e.to_string())
}

/// Where packs go: Documents\Pado\packs\<pack> (or the home folder's, elsewhere).
pub fn packs_dir() -> Result<PathBuf, String> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).ok_or("홈 폴더를 찾지 못했어요")?;
    Ok(home.join("Documents").join("Pado").join("packs"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imports_a_checked_skill_and_keeps_what_was_there() {
        let (root, agents) = (temp("imp"), temp("imp-agents"));
        let found = crate::skills::Found { repo: "o/r".into(), commit: "abc1234def".into(), dir: "skills/rev".into(), name: "rev".into() };
        let take = |md: &str, more: Vec<(String, Vec<u8>)>| {
            let mut files = vec![("SKILL.md".to_string(), md.as_bytes().to_vec())];
            files.extend(more);
            crate::skills::candidate(&found, files, Some("MIT".into())).unwrap()
        };
        std::fs::create_dir_all(&root).unwrap();
        let first = take(MD, vec![("scripts/run.sh".into(), b"echo 1".to_vec())]);
        assert_eq!(import(&root, &[agents.clone()], &first, 5).unwrap(), 0);
        assert_eq!(std::fs::read(root.join("rev/scripts/run.sh")).unwrap(), b"echo 1");
        let listed = &list(&root, &[agents.clone()]).unwrap()[0];
        assert_eq!((listed.source.as_deref(), listed.exported), (Some("github.com/o/r/tree/abc1234/skills/rev"), false));
        // The marker is Pado's own: not among the files, and not in an exported copy's content.
        assert_eq!(listed.files, ["SKILL.md", "scripts/run.sh"]);
        assert!(!agents.join("rev").exists());

        // Again, with a file gone: the earlier content is a version, the copy in the agents' folder follows.
        export(&root, &[agents.clone()], "rev", true, false).unwrap();
        assert_eq!(import(&root, &[agents.clone()], &take(&MD.replace("본문 1", "본문 2"), vec![]), 6).unwrap(), 1);
        assert!(!root.join("rev/scripts/run.sh").exists() && root.join("rev").join(VERSIONS).join("1/scripts/run.sh").is_file());
        assert!(std::fs::read_to_string(agents.join("rev/SKILL.md")).unwrap().contains("본문 2"));

        // What came from where, and what changed: between versions, and against what would come in.
        assert_eq!(origin(&root, "rev"), Some(Origin { repo: "o/r".into(), dir: "skills/rev".into(), commit: "abc1234def".into() }));
        assert_eq!(origin(&root, "none"), None);
        let since = compare(&root, "rev", 1).unwrap();
        assert!(since.contains("-본문 1") && since.contains("+본문 2") && since.contains("+++ /dev/null"), "{since}");
        assert!(compare(&root, "rev", 9).is_err());
        assert_eq!(diff_with(&root, &take(&MD.replace("본문 1", "본문 2"), vec![])), "");
        let coming = diff_with(&root, &take(&MD.replace("본문 1", "본문 3"), vec![("tool.bin".into(), vec![0xff, 0xfe])]));
        assert!(coming.contains("-본문 2") && coming.contains("+본문 3") && coming.contains("+(글이 아닌 파일"), "{coming}");
        let mut other = first.clone();
        other.name = "not-there".into();
        assert_eq!(diff_with(&root, &other), "");

        // What can't be written safely, or isn't a skill, is refused and nothing changes.
        let mut out = first.clone();
        out.files.push(("../x".into(), vec![]));
        assert!(import(&root, &[], &out, 7).is_err());
        let mut history = first.clone();
        history.files.push((format!("{VERSIONS}/9/SKILL.md"), vec![]));
        assert!(import(&root, &[], &history, 7).is_err());
        // Pado's own names in another case, and a second SKILL.md in another case that would be
        // written over the one checked and shown.
        for name in [".Versions/9/SKILL.md".to_string(), MARKER.to_uppercase(), "skill.md".into(), "SKILL.md.".into()] {
            let mut twin = first.clone();
            twin.files.push((name.clone(), b"---\nname: rev\n---\nother".to_vec()));
            assert!(import(&root, &[], &twin, 7).is_err(), "{name}");
        }
        assert!(std::fs::read_to_string(root.join("rev/SKILL.md")).unwrap().contains("본문 2"));
        let mut plain = first.clone();
        plain.skill_md = "머리글 없음".into();
        assert!(import(&root, &[], &plain, 7).is_err());
        assert_eq!(versions(&root, "rev").unwrap().len(), 1);

        // Going back to a version brings back all its files, and what it didn't have goes.
        import(&root, &[agents.clone()], &take(&MD.replace("본문 1", "본문 3"), vec![("extra.md".into(), b"x".to_vec())]), 8).unwrap();
        assert_eq!(rollback(&root, &[agents.clone()], "rev", 1).unwrap(), 3);
        assert!(root.join("rev/scripts/run.sh").is_file() && !root.join("rev/extra.md").exists());
        assert_eq!(compare(&root, "rev", 1).unwrap(), "");
        assert!(agents.join("rev/scripts/run.sh").is_file() && !agents.join("rev/extra.md").exists());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&agents);
    }

    #[test]
    fn a_new_role_is_a_role() {
        let root = temp("role");
        save_in(&root, "reviewer", &role_template("reviewer"), None).unwrap();
        save_in(&root, "plain", &template("plain"), None).unwrap();
        let kinds: Vec<(String, String)> = list_in(&root, &[]).into_iter().map(|p| (p.name, p.kind)).collect();
        assert_eq!(kinds, [("reviewer".to_string(), "role".to_string()), ("plain".to_string(), "skill".to_string())]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn packs_in_the_marketplace_layout() {
        let (root, out) = (temp("p"), temp("p-out"));
        save_in(&root, "rev", MD, None).unwrap();
        save_in(&root, "rev", &MD.replace("본문 1", "본문 2"), None).unwrap();
        save_in(&root, "flow-a", "---\nname: flow-a\ndescription: 흐름\npado-kind: flow\n---\nx", Some("export default async () => {}")).unwrap();
        pack_into(&root, &["rev".into(), "flow-a".into()], "team", "팀 절차", &out).unwrap();
        let m: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(out.join(".claude-plugin/marketplace.json")).unwrap()).unwrap();
        assert_eq!(m["plugins"][0]["skills"], serde_json::json!(["./skills/rev", "./skills/flow-a"]));
        let skills = out.join("plugins/team/skills");
        assert!(std::fs::read_to_string(skills.join("rev/SKILL.md")).unwrap().contains("본문 2"));
        assert!(skills.join("flow-a/flow.js").is_file() && !skills.join("rev").join(VERSIONS).exists());
        assert!(std::fs::read_to_string(out.join("README.md")).unwrap().contains("| flow-a | 흐름 | 흐름 |"));
        assert!(pack_into(&root, &["rev".into()], "team", "", &out).is_err());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&out);
    }

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("pado-library-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }
    const MD: &str = "---\nname: rev\ndescription: 리뷰어\npado-kind: role\n---\n본문 1";

    #[test]
    fn an_editor_s_own_write_keeps_a_version_and_updates_exports() {
        let (root, agents) = (temp("w"), temp("w-agents"));
        let roots = [agents.clone()];
        save(&root, &roots, "rev", MD, None).unwrap();
        export(&root, &roots, "rev", true, false).unwrap();
        let file = root.join("rev").join("SKILL.md");
        // Not the library's: left to the editor, nothing kept.
        assert_eq!(writing(&root, &root.join("rev").join("notes").join("SKILL.md"), "x").unwrap(), None);
        assert_eq!(writing(&root, &agents.join("rev").join("SKILL.md"), "x").unwrap(), None);
        assert_eq!(owner(&root, &root.join("rev").join("flow.js")).as_deref(), Some("rev"));
        // A text without its head is refused before anything is kept.
        assert!(writing(&root, &file, "no header").is_err() && versions(&root, "rev").unwrap().is_empty());
        let next = MD.replace("본문 1", "본문 2");
        assert_eq!(writing(&root, &file, &next).unwrap().as_deref(), Some("rev"));
        std::fs::write(&file, &next).unwrap();
        wrote(&root, &roots, "rev");
        assert_eq!(read(&root, "rev", Some(1)).unwrap().skill_md, MD);
        assert!(std::fs::read_to_string(agents.join("rev").join("SKILL.md")).unwrap().contains("본문 2"));
        // Back to the first text, as a new version; then gone, with Pado's copy.
        assert_eq!(rollback(&root, &roots, "rev", 1).unwrap(), 2);
        assert_eq!(read(&root, "rev", None).unwrap().skill_md, MD);
        delete(&root, &roots, "rev").unwrap();
        assert!(!root.join("rev").exists() && !agents.join("rev").exists());
        assert!(template("my-skill").starts_with("---\nname: my-skill\n") && check_md(&template("x")).is_ok());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&agents);
    }

    #[test]
    fn versions_and_rollback() {
        let root = temp("v");
        assert_eq!(save_in(&root, "rev", MD, None).unwrap(), 0);
        assert_eq!(save_in(&root, "rev", &MD.replace("본문 1", "본문 2"), None).unwrap(), 1);
        assert_eq!(read_at(&root.join("rev").join(VERSIONS).join("1")).unwrap().skill_md, MD);
        let p = describe(&root, "rev", &[]).unwrap();
        assert_eq!((p.kind.as_str(), p.description.as_str(), p.versions), ("role", "리뷰어", 1));
        assert_eq!(p.files, ["SKILL.md"]);
        assert!(save_in(&root, "../x", MD, None).is_err());
        assert!(save_in(&root, "x", "no header", None).is_err());
        for i in 0..25 {
            save_in(&root, "rev", &format!("{MD}{i}"), None).unwrap();
        }
        assert_eq!(versions_of(&root.join("rev")).len(), KEEP);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reads_block_descriptions() {
        let fm = front("---\nname: ponytail\ndescription: >-\n  Lazy senior dev mode:\n  the smallest change.\nlicense: MIT\n---\nbody");
        assert_eq!(fm["description"], "Lazy senior dev mode: the smallest change.");
        assert_eq!(fm["license"], "MIT");
    }

    #[test]
    fn export_respects_edits_and_the_users_own_skills() {
        let (root, agents) = (temp("e"), temp("e-agents"));
        save_in(&root, "rev", MD, None).unwrap();
        let target = agents.join("rev");
        export_to(&root.join("rev"), &target, false).unwrap();
        assert!(describe(&root, "rev", std::slice::from_ref(&agents)).unwrap().exported);
        // Edited in the agent's folder: not overwritten without force.
        std::fs::write(target.join("SKILL.md"), "---\nname: rev\n---\n고침").unwrap();
        assert!(describe(&root, "rev", std::slice::from_ref(&agents)).unwrap().changed_outside);
        assert_eq!(export_to(&root.join("rev"), &target, false).unwrap_err(), "changed");
        export_to(&root.join("rev"), &target, true).unwrap();
        assert!(!describe(&root, "rev", std::slice::from_ref(&agents)).unwrap().changed_outside);
        // A skill the user made by hand under the same name is left alone.
        let own = agents.join("mine");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join("SKILL.md"), "x").unwrap();
        save_in(&root, "mine", MD, None).unwrap();
        assert!(export_to(&root.join("mine"), &own, true).is_err());
        unexport_from(&own).unwrap();
        assert!(own.join("SKILL.md").is_file());
        unexport_from(&target).unwrap();
        assert!(!target.exists());
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&agents);
    }
}
