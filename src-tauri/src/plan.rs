//! What the code index says about the work board's items (ROADMAP.md, "제대로 된 병렬"): the code
//! a worker is handed before it starts, whether the open items can run side by side, and what an
//! item's changes did to declarations other code takes. The rules are in the `pado-board` crate
//! and the reading of code in `pado-index`; this file only brings the two together for the page.
//!
//! The app's shared service owns one watched index per folder, also used by agent MCP clients.
use pado_board::plan::{self, Breach, Facts, Problem, Reshaped, Uses};
use pado_board::{Board, Status};
use pado_index::{Index, Lang, work};
use std::path::Path;
use tauri::{AppHandle, State};

use crate::fs::{check_place, Workspaces};

fn shared() -> Result<&'static pado_index::service::Service, String> {
    static SERVICE: std::sync::OnceLock<Result<pado_index::service::Service, String>> = std::sync::OnceLock::new();
    SERVICE.get_or_init(pado_index::service::Service::start).as_ref().map_err(Clone::clone)
}

fn with_index<T>(root: &str, f: impl FnOnce(&Index) -> T) -> Result<T, String> {
    shared()?.with_index(Path::new(root), f)
}

/// Characters of code a worker's brief may hold: about 1,500 tokens, less than reading one file.
const PACKET_BUDGET: usize = 6000;

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(work).await.map_err(|e| e.to_string())
}

/// The part of a worker's brief about the code its item may touch; empty when the item names no
/// files or the index reads none of them.
#[tauri::command]
pub async fn board_packet(app: AppHandle, state: State<'_, Workspaces>, cwd: String, files: Vec<String>, goal: String) -> Result<String, String> {
    check_place(&app, &state, &cwd)?;
    blocking(move || packet_of(&cwd, &files, &goal)).await?
}

fn packet_of(cwd: &str, files: &[String], goal: &str) -> Result<String,String> {
    with_index(cwd, |index| {
    if files.is_empty() {
        // No range was given: the route for the goal's words stands in, so the worker still
        // starts from the right files rather than from a search.
        return pado_index::chart::route_text(index, goal, 6)
            .map(|route| format!("## 해도 (Pado가 미리 그려 둔 항로예요. 이 파일들부터 보면 찾아다니지 않아도 돼요)\n{route}"))
            .unwrap_or_default();
    }
    let packet = index.packet(files, PACKET_BUDGET);
    let needs: Vec<String> = packet.needs.iter().map(|n| format!("{}:{} {}", n.path, n.line + 1, n.signature)).collect();
    let outlines: Vec<plan::Outline> = packet.outlines.into_iter().map(|o| (o.path, o.lines, o.symbols)).collect();
    plan::packet_text(&needs, &outlines, packet.left_out, &packet.unread)
    })
}

/// Characters of code map a planning request may hold: about 3,000 tokens for the whole project.
const MAP_BUDGET: usize = 12000;

/// What a session is asked to split `goal` into items: the goal, the project's code map and the
/// rules for splitting. `id` goes into the tag its answer is found by.
#[tauri::command]
pub async fn board_plan_brief(app: AppHandle, state: State<'_, Workspaces>, root: String, id: String, goal: String) -> Result<String, String> {
    check_place(&app, &state, &root)?;
    if goal.trim().is_empty() || goal.chars().count() > 4000 {
        return Err("목표를 4,000자 안으로 적어 주세요".into());
    }
    if id.is_empty() || id.len() > 40 || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err("잘못된 계획 id예요".into());
    }
    blocking(move || plan_brief_of(&root, &id, &goal)).await?
}

fn plan_brief_of(root: &str, id: &str, goal: &str) -> Result<String,String> {
    with_index(root, |index| {
    let files: Vec<plan::MapFile> = index.map().into_iter().map(|f| (f.path, f.lines, f.names, f.takes, f.users)).collect();
    plan::plan_brief(id, goal, &plan::map_text(&files, MAP_BUDGET))
    })
}

/// The plan in a session's answer, held to the board's limits; an error says what is wrong with it.
#[tauri::command]
pub fn board_plan_parse(text: String) -> Result<Vec<plan::Draft>, String> {
    plan::parse_plan(&text)
}

/// The chart (해도) for a session's agent: this program again with `--mcp-chart`, reading the
/// folder the session works in. Nothing to install and nothing kept on disk.
pub fn chart_server(cwd: &str) -> Result<crate::registry::McpServer, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?.to_string_lossy().into_owned();
    Ok(crate::registry::McpServer {
        id: "pado-chart".into(),
        name: "chart".into(),
        command: exe,
        args: vec!["--mcp-chart".into()],
        env: shared()?.client_env(Path::new(cwd))?.into_iter().collect(),
        enabled: true,
        ..Default::default()
    })
}

#[derive(serde::Serialize)]
pub struct ChartStats {
    files: usize,
    symbols: usize,
}

/// A small view, drawn from the same index as the workers; no separate GUI database.
#[tauri::command]
pub async fn chart_view(app: AppHandle, state: State<'_, Workspaces>, root: String, goal: String, path: String, mode: String, direction: String, depth: usize) -> Result<serde_json::Value, String> {
    check_place(&app, &state, &root)?;
    if goal.chars().count() > 4000 { return Err("목표는 4,000자 이내예요".into()); }
    if !matches!(mode.as_str(),"calls"|"structure"|"route") || !matches!(direction.as_str(),"incoming"|"outgoing"|"both") || !(1..=3).contains(&depth) { return Err("잘못된 해도 보기 옵션이에요".into()); }
    blocking(move || shared()?.with_chart(Path::new(&root), |chart| chart.visual(&goal,&path,&mode,&direction,depth))?).await?
}

/// How much the chart of a folder holds, for the status bar.
#[tauri::command]
pub async fn chart_stats(app: AppHandle, state: State<'_, Workspaces>, root: String) -> Result<ChartStats, String> {
    check_place(&app, &state, &root)?;
    blocking(move || with_index(&root, |index| {
        let stats = index.stats();
        ChartStats { files: stats.files, symbols: stats.symbols }
    }))
    .await?
}

fn facts(index: &Index, board: &Board) -> Facts {
    let open: Vec<_> = board.items.iter().filter(|i| matches!(i.status, Status::Todo | Status::Doing | Status::Review) && !i.files.is_empty()).collect();
    let mut facts = Facts::default();
    for a in &open {
        let inside = index.files_in(&a.files);
        facts.sizes.push((a.id.clone(), inside.len()));
        let unread: Vec<String> = inside.iter().filter(|p| Lang::of(p).is_none()).map(|p| p.to_string()).collect();
        if !unread.is_empty() {
            facts.unread.push((a.id.clone(), unread));
        }
        for b in open.iter().filter(|b| b.id != a.id) {
            let found = index.uses(&a.files, &b.files);
            if found.is_empty() {
                continue;
            }
            let mut uses = Uses { from: a.id.clone(), on: b.id.clone(), ..Default::default() };
            for u in found {
                if !uses.names.contains(&u.name) {
                    uses.names.push(u.name);
                }
                if !uses.files.contains(&u.from) {
                    uses.files.push(u.from);
                }
            }
            facts.uses.push(uses);
        }
    }
    facts
}

/// What stands in the way of working on the board's open items side by side.
#[tauri::command]
pub async fn board_plan(app: AppHandle, state: State<'_, Workspaces>, root: String, board: Board) -> Result<Vec<Problem>, String> {
    check_place(&app, &state, &root)?;
    blocking(move || problems_of(&root, &board)).await?
}

fn problems_of(root: &str, board: &Board) -> Result<Vec<Problem>,String> {
    with_index(root, |index| plan::check(board, &facts(index, board)))
}

/// The declarations item `id` reshaped or removed that code outside its range takes. `before`
/// holds each changed file as it was when the item's work began (path, text): the session's
/// snapshot from then, not the last commit, or what an earlier item left uncommitted in the same
/// file would be laid at this one's door. A file not in `before` was new, or its start isn't
/// known; nothing is said about it.
#[tauri::command]
pub async fn board_breaches(app: AppHandle, state: State<'_, Workspaces>, cwd: String, board: Board, id: String, before: Vec<(String, String)>) -> Result<Vec<Breach>, String> {
    check_place(&app, &state, &cwd)?;
    blocking(move || breaches_of(&cwd, &board, &id, &before)).await?
}

fn breaches_of(cwd: &str, board: &Board, id: &str, before: &[(String, String)]) -> Result<Vec<Breach>,String> {
    with_index(cwd, |index| {
    let Some(item) = board.item(id) else { return vec![] };
    let mut reshaped = vec![];
    // Only files inside the folder; the rest were named by absolute path and aren't the project's.
    for path in item.changed.iter().filter(|p| !p.starts_with('/') && p.as_bytes().get(1) != Some(&b':')).take(60) {
        let Some((_, before)) = before.iter().find(|(p, _)| p.replace('\\', "/").eq_ignore_ascii_case(path)) else { continue };
        let after = std::fs::read_to_string(Path::new(cwd).join(path)).unwrap_or_default();
        for change in work::changed(path, before, &after).into_iter().filter(|c| c.was.is_some()) {
            let users = index.users_of(path, &change.name).into_iter().map(String::from).collect();
            reshaped.push(Reshaped { path: path.clone(), name: change.name, removed: change.now.is_none(), users });
        }
    }
    plan::breaches(item, board, &reshaped)
    })
}

/// The changed files of a turn that no test reaches; empty when every one is reached, or when
/// the folder has no tests to speak of.
#[tauri::command]
pub async fn board_untested(app: AppHandle, state: State<'_, Workspaces>, cwd: String, files: Vec<String>) -> Result<Vec<String>, String> {
    check_place(&app, &state, &cwd)?;
    blocking(move || untested_of(&cwd, &files)).await?
}

fn untested_of(cwd: &str, files: &[String]) -> Result<Vec<String>, String> {
    with_index(cwd, |index| index.untested(files).unwrap_or_default().into_iter().map(String::from).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worktree::git;
    use pado_board::Item;
    use pado_board::plan::Kind;

    /// A small project in a folder of its own, committed, and removed again when dropped.
    struct Project(std::path::PathBuf);

    impl Project {
        fn new(name: &str, files: &[(&str, &str)]) -> Project {
            let dir = std::env::temp_dir().join(format!("pado-plan-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let project = Project(dir);
            for (path, text) in files {
                project.write(path, text);
            }
            for args in [&["init", "-q"][..], &["add", "-A"], &["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", "commit", "-q", "-m", "start"]] {
                let out = git(&project.cwd(), args, None).unwrap();
                assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
            }
            project
        }
        fn cwd(&self) -> String {
            self.0.to_string_lossy().into_owned()
        }
        fn write(&self, path: &str, text: &str) {
            let file = self.0.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
    }

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const STORE: &str = "export interface Item { id: string }\nexport function load(root: string): Item[] {\n  return [];\n}\nexport function save(root: string, items: Item[]): void {}\n";
    const PANEL: &str = "import { load, type Item } from \"../store\";\n\nexport function Panel(root: string): Item[] {\n  return load(root);\n}\n";
    const RESET: &str = "import { save } from \"./store\";\nexport function reset(root: string) {\n  save(root, []);\n}\n";

    fn item(id: &str, files: &[&str], after: &[&str]) -> Item {
        Item { id: id.into(), title: format!("일 {id}"), files: files.iter().map(|s| s.to_string()).collect(), after: after.iter().map(|s| s.to_string()).collect(), ..Default::default() }
    }

    #[test]
    fn a_real_folder_gives_a_packet_a_plan_check_and_a_planning_brief() {
        let p = Project::new("plan", &[("src/store.ts", STORE), ("src/ui/panel.ts", PANEL), ("src/reset.ts", RESET), ("notes.lua", "x = 1\n")]);
        // The packet for the panel: what it takes from the store, then what it defines itself.
        let packet = packet_of(&p.cwd(), &["src/ui".to_string()], "").unwrap();
        assert!(packet.starts_with("## 코드"), "{packet}");
        assert!(packet.contains("- src/store.ts:2 function load(root: string): Item[]") && packet.contains("- src/ui/panel.ts (5줄)") && packet.contains("  - function Panel(root: string): Item[]"), "{packet}");
        // With no range, the route for the goal's words stands in; with neither, nothing.
        let route = packet_of(&p.cwd(), &[], "Panel이 load를 부르는 방식 바꾸기").unwrap();
        assert!(route.starts_with("## 해도") && route.contains("1. src/store.ts (5줄)") && route.contains("2. src/ui/panel.ts (5줄) ← src/store.ts"), "{route}");
        assert_eq!(packet_of(&p.cwd(), &[], "아무 이름도 없는 목표").unwrap(), "");
        // The plan: the panel builds on the store, and nothing says which goes first.
        let board = Board { items: vec![item("store", &["src/store.ts"], &[]), item("ui", &["src/ui"], &[]), item("misc", &["notes.lua"], &[])], ..Default::default() };
        let found = problems_of(&p.cwd(), &board).unwrap();
        assert_eq!(found.iter().map(|x| (x.kind, x.items.join("+"))).collect::<Vec<_>>(), [(Kind::Order, "ui+store".to_string()), (Kind::Unread, "misc".to_string())]);
        assert_eq!(found[0].contract.as_ref().unwrap().files, ["src/store.ts"]);
        let ordered = Board { items: vec![item("store", &["src/store.ts"], &[]), item("ui", &["src/ui"], &["store"])], ..Default::default() };
        assert!(problems_of(&p.cwd(), &ordered).unwrap().is_empty());
        // The planning brief carries the map of this folder.
        let brief = plan_brief_of(&p.cwd(), "p1", "저장에 재시도 넣기").unwrap();
        assert!(brief.contains("- src/store.ts (5줄): Item, load, save") && brief.contains("- src/ui/panel.ts (5줄): Panel ← src/store.ts"), "{brief}");
    }

    #[test]
    fn changed_code_no_test_reaches_is_found_in_a_real_folder() {
        let test = "import { load } from \"./store\";\ntest(\"loads\", () => load(\".\"));\n".replace("\n", "
");
        let p = Project::new("untested", &[("src/store.ts", STORE), ("src/ui/panel.ts", PANEL), ("src/reset.ts", RESET), ("src/store.test.ts", &test)]);
        let changed = vec!["src/store.ts".to_string(), "src/reset.ts".to_string(), "src/ui/panel.ts".to_string()];
        // The store has a test that imports it; the other two have none.
        assert_eq!(untested_of(&p.cwd(), &changed).unwrap(), ["src/reset.ts", "src/ui/panel.ts"]);
        // A folder with no tests at all: nothing is said file by file.
        let bare = Project::new("untested-none", &[("src/store.ts", STORE), ("src/reset.ts", RESET)]);
        assert!(untested_of(&bare.cwd(), &changed).unwrap().is_empty());
    }

    #[test]
    fn a_declaration_reshaped_since_the_last_commit_is_found_with_who_stands_on_it() {
        let p = Project::new("breach", &[("src/store.ts", STORE), ("src/ui/panel.ts", PANEL), ("src/reset.ts", RESET)]);
        let mut board = Board { items: vec![item("store", &["src/store.ts"], &[]), item("ui", &["src/ui"], &[])], ..Default::default() };
        board.items[0].changed = vec!["src/store.ts".into(), "src/new.ts".into()];
        // The store as it was when the item's work began.
        let began = vec![("src/store.ts".to_string(), STORE.to_string())];
        // Nothing changed yet: nothing to say.
        assert!(breaches_of(&p.cwd(), &board, "store", &began).unwrap().is_empty());
        // The worker reshapes `load`, drops `save`, leaves the body of nothing else, and adds a file.
        p.write("src/store.ts", "export interface Item { id: string }\nexport function load(root: string, limit: number): Item[] {\n  return [];\n}\n");
        p.write("src/new.ts", "export function fresh() {}\n");
        let found = breaches_of(&p.cwd(), &board, "store", &began).unwrap();
        assert_eq!(found.len(), 2, "{found:?}");
        // The one another open item is built on comes first and stops the item for the user.
        assert!(found[0].conflict && found[0].text.contains("load") && found[0].text.contains("src/ui/panel.ts") && found[0].text.contains("'일 ui'"), "{found:?}");
        assert!(!found[1].conflict && found[1].text.contains("save") && found[1].text.contains("없앴어요") && found[1].text.contains("src/reset.ts"), "{found:?}");
        // A body that changed under the same signature is nobody else's business.
        p.write("src/store.ts", &STORE.replace("return [];", "return [{ id: root }];"));
        assert!(breaches_of(&p.cwd(), &board, "store", &began).unwrap().is_empty());
        assert!(breaches_of(&p.cwd(), &board, "gone", &began).unwrap().is_empty());
        // What an earlier item left in the file is not this one's doing: against the file as this
        // item found it, with `load` already reshaped and uncommitted, a change to a message says nothing.
        let left = "export interface Item { id: string }\nexport function load(root: string, limit: number): Item[] {\n  return [];\n}\nexport function save(root: string, items: Item[]): void {}\n";
        p.write("src/store.ts", &left.replace("return [];", "return [{ id: root }];"));
        assert!(breaches_of(&p.cwd(), &board, "store", &[("src/store.ts".to_string(), left.to_string())]).unwrap().is_empty());
        // And with no record of how the file began, nothing is claimed.
        assert!(breaches_of(&p.cwd(), &board, "store", &[]).unwrap().is_empty());
    }
}
