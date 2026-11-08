//! Engine 4, the procedure library (docs/procedure-library-plan.md): skills, roles and flows in one
//! SKILL.md format, kept in Pado's data folder (`library/<name>/`) as the source of truth. Every
//! save keeps the previous version; any version can be compared and brought back. Exporting copies
//! a procedure into the agents' skill folders (skills.rs), marked as Pado's, and a copy that was
//! edited there is not overwritten without the user saying so.
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

const VERSIONS: &str = ".versions";
const KEEP: usize = 20;
/// The marker skills.rs knows ("installed by Pado"); for exports it also records what was written.
const MARKER: &str = ".pado-skill.json";

fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 64 && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') && !name.starts_with('-')
}

pub fn dir(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app.path().app_local_data_dir().map_err(|e| e.to_string())?.join("library"))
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
fn front(md: &str) -> std::collections::HashMap<String, String> {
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
    name: String,
    /// "skill", "role" or "flow" (`pado-kind` in the front matter; skill when absent).
    kind: String,
    description: String,
    /// How many earlier versions are kept.
    versions: usize,
    /// Copied into the agents' skill folders.
    exported: bool,
    /// An exported copy was edited outside Pado since the last export.
    changed_outside: bool,
    files: Vec<String>,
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

/// Saves SKILL.md (and, for a flow, flow.js), keeping what was there as the next version.
fn save_in(root: &Path, name: &str, skill_md: &str, flow_js: Option<&str>) -> Result<usize, String> {
    let dir = proc_dir(root, name)?;
    if !skill_md.trim_start().starts_with("---") {
        return Err("SKILL.md는 --- 로 시작하는 머리글(name, description)이 있어야 해요".into());
    }
    if skill_md.len() > 200_000 || flow_js.is_some_and(|f| f.len() > 200_000) {
        return Err("너무 길어요 (200KB까지)".into());
    }
    if dir.join("SKILL.md").is_file() {
        let n = versions_of(&dir).last().copied().unwrap_or(0) + 1;
        let keep = dir.join(VERSIONS).join(n.to_string());
        std::fs::create_dir_all(&keep).map_err(|e| e.to_string())?;
        copy_files(&dir, &keep)?;
        // Oldest go first.
        let all = versions_of(&dir);
        for old in all.iter().take(all.len().saturating_sub(KEEP)) {
            let _ = std::fs::remove_dir_all(dir.join(VERSIONS).join(old.to_string()));
        }
    }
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

// ------------------------------------------------------------------------------- Commands

#[tauri::command]
pub fn library_list(app: AppHandle) -> Result<Vec<Procedure>, String> {
    let root = dir(&app)?;
    // Skills Pado installed before the library existed come in once, as they are.
    if !root.exists() {
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        for r in crate::skills::roots()? {
            for e in std::fs::read_dir(&r).into_iter().flatten().flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if valid_name(&name) && e.path().join(MARKER).is_file() && e.path().join("SKILL.md").is_file() && !root.join(&name).exists() {
                    let _ = copy_files(&e.path(), &root.join(&name));
                }
            }
        }
    }
    Ok(list_in(&root, &crate::skills::roots()?))
}

#[derive(Serialize)]
pub struct Content {
    skill_md: String,
    flow_js: Option<String>,
}

fn read_at(dir: &Path) -> Result<Content, String> {
    Ok(Content {
        skill_md: std::fs::read_to_string(dir.join("SKILL.md")).map_err(|_| "SKILL.md가 없어요".to_string())?,
        flow_js: std::fs::read_to_string(dir.join("flow.js")).ok(),
    })
}

#[tauri::command]
pub fn library_read(app: AppHandle, name: String, version: Option<u32>) -> Result<Content, String> {
    let d = proc_dir(&dir(&app)?, &name)?;
    match version {
        Some(n) => read_at(&d.join(VERSIONS).join(n.to_string())),
        None => read_at(&d),
    }
}

#[tauri::command]
pub fn library_versions(app: AppHandle, name: String) -> Result<Vec<u32>, String> {
    Ok(versions_of(&proc_dir(&dir(&app)?, &name)?))
}

/// Saves a procedure (the page has run the skill check and shown it); returns how many earlier
/// versions are kept. An exported procedure is exported again, unless its copy was edited outside.
#[tauri::command]
pub fn library_save(app: AppHandle, name: String, skill_md: String, flow_js: Option<String>) -> Result<usize, String> {
    let root = dir(&app)?;
    let n = save_in(&root, &name, &skill_md, flow_js.as_deref())?;
    if describe(&root, &name, &crate::skills::roots()?).is_some_and(|p| p.exported) {
        for r in crate::skills::roots()? {
            if r.join(&name).join(MARKER).is_file() {
                let _ = export_to(&root.join(&name), &r.join(&name), false);
            }
        }
    }
    Ok(n)
}

/// Brings back an earlier version, as a new version (nothing is lost).
#[tauri::command]
pub fn library_rollback(app: AppHandle, name: String, version: u32) -> Result<usize, String> {
    let root = dir(&app)?;
    let old = read_at(&proc_dir(&root, &name)?.join(VERSIONS).join(version.to_string()))?;
    save_in(&root, &name, &old.skill_md, old.flow_js.as_deref())
}

/// Copies a procedure into every agent's skill folder, or takes Pado's copies back out. "changed"
/// when a copy was edited there since; `force` then overwrites it.
#[tauri::command]
pub fn library_export(app: AppHandle, name: String, on: bool, force: bool) -> Result<(), String> {
    let root = dir(&app)?;
    let src = proc_dir(&root, &name)?;
    if !src.join("SKILL.md").is_file() {
        return Err("그런 절차가 없어요".into());
    }
    for r in crate::skills::roots()? {
        let target = r.join(&name);
        if on {
            std::fs::create_dir_all(&r).map_err(|e| e.to_string())?;
            export_to(&src, &target, force)?;
        } else {
            unexport_from(&target)?;
        }
    }
    Ok(())
}

/// Deletes a procedure and Pado's copies of it (versions included).
#[tauri::command]
pub fn library_delete(app: AppHandle, name: String) -> Result<(), String> {
    let root = dir(&app)?;
    let d = proc_dir(&root, &name)?;
    for r in crate::skills::roots()? {
        unexport_from(&r.join(&name))?;
    }
    std::fs::remove_dir_all(d).map_err(|e| e.to_string())
}

/// Writes chosen procedures as a Claude Code plugin marketplace (the format of WRL-SPR/pado-skills):
/// `.claude-plugin/marketplace.json`, `plugins/<pack>/skills/<name>/…`, and a README. Only the
/// current version of each goes in; history and Pado's markers stay behind.
fn pack_into(root: &Path, names: &[String], pack: &str, description: &str, dest: &Path) -> Result<(), String> {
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
fn packs_dir() -> Result<PathBuf, String> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")).map(PathBuf::from).ok_or("홈 폴더를 찾지 못했어요")?;
    Ok(home.join("Documents").join("Pado").join("packs"))
}

/// Exports chosen procedures as a marketplace pack folder; returns where it is.
#[tauri::command]
pub fn library_pack(app: AppHandle, names: Vec<String>, pack: String, description: String) -> Result<String, String> {
    let dest = packs_dir()?.join(&pack);
    pack_into(&dir(&app)?, &names, &pack, description.trim(), &dest)?;
    Ok(dest.to_string_lossy().into_owned())
}

/// Shows an exported pack in Explorer (packs only).
#[tauri::command]
pub fn library_reveal_pack(app: AppHandle, pack: String) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    if !valid_name(&pack) {
        return Err("잘못된 팩 이름이에요".into());
    }
    let dest = packs_dir()?.join(&pack).join("README.md");
    app.opener().reveal_item_in_dir(dest).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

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
