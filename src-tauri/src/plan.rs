//! What the code index says about the work board's items (ROADMAP.md, "제대로 된 병렬"): the code
//! a worker is handed before it starts, whether the open items can run side by side, and what an
//! item's changes did to declarations other code takes. The rules are in the `pado-board` crate
//! and the reading of code in `pado-index`; this file only brings the two together for the page.
//!
//! The index is built for each question and dropped again. It takes tens of milliseconds for a
//! project this size and is asked a few times an hour, so nothing is kept in memory for it.
use pado_board::plan::{self, Breach, Facts, Problem, Reshaped, Uses};
use pado_board::{Board, Status};
use pado_index::{Index, Lang, work};
use std::path::Path;
use tauri::{AppHandle, State};

use crate::fs::{check_place, Workspaces};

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
    blocking(move || packet_of(&cwd, &files, &goal)).await
}

fn packet_of(cwd: &str, files: &[String], goal: &str) -> String {
    if files.is_empty() {
        // No range was given: the route for the goal's words stands in, so the worker still
        // starts from the right files rather than from a search.
        return pado_index::chart::route_text(&Index::build(Path::new(cwd)), goal, 6)
            .map(|route| format!("## 해도 (Pado가 미리 그려 둔 항로예요. 이 파일들부터 보면 찾아다니지 않아도 돼요)\n{route}"))
            .unwrap_or_default();
    }
    let packet = Index::build(Path::new(cwd)).packet(files, PACKET_BUDGET);
    let needs: Vec<String> = packet.needs.iter().map(|n| format!("{}:{} {}", n.path, n.line + 1, n.signature)).collect();
    let outlines: Vec<plan::Outline> = packet.outlines.into_iter().map(|o| (o.path, o.lines, o.symbols)).collect();
    plan::packet_text(&needs, &outlines, packet.left_out, &packet.unread)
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
    blocking(move || plan_brief_of(&root, &id, &goal)).await
}

fn plan_brief_of(root: &str, id: &str, goal: &str) -> String {
    let files: Vec<plan::MapFile> = Index::build(Path::new(root)).map().into_iter().map(|f| (f.path, f.lines, f.names, f.takes, f.users)).collect();
    plan::plan_brief(id, goal, &plan::map_text(&files, MAP_BUDGET))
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
        env: [("PADO_CHART_ROOT".to_string(), cwd.to_string())].into(),
        enabled: true,
        ..Default::default()
    })
}

#[derive(serde::Serialize)]
pub struct ChartStats {
    files: usize,
    symbols: usize,
}

/// How much the chart of a folder holds, for the status bar.
#[tauri::command]
pub async fn chart_stats(app: AppHandle, state: State<'_, Workspaces>, root: String) -> Result<ChartStats, String> {
    check_place(&app, &state, &root)?;
    blocking(move || {
        let stats = Index::build(Path::new(&root)).stats();
        ChartStats { files: stats.files, symbols: stats.symbols }
    })
    .await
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
    blocking(move || problems_of(&root, &board)).await
}

fn problems_of(root: &str, board: &Board) -> Vec<Problem> {
    plan::check(board, &facts(&Index::build(Path::new(root)), board))
}

/// The declarations item `id` reshaped or removed that code outside its range takes. `before`
/// holds each changed file as it was when the item's work began (path, text): the session's
/// snapshot from then, not the last commit, or what an earlier item left uncommitted in the same
/// file would be laid at this one's door. A file not in `before` was new, or its start isn't
/// known; nothing is said about it.
#[tauri::command]
pub async fn board_breaches(app: AppHandle, state: State<'_, Workspaces>, cwd: String, board: Board, id: String, before: Vec<(String, String)>) -> Result<Vec<Breach>, String> {
    check_place(&app, &state, &cwd)?;
    blocking(move || breaches_of(&cwd, &board, &id, &before)).await
}

fn breaches_of(cwd: &str, board: &Board, id: &str, before: &[(String, String)]) -> Vec<Breach> {
    let Some(item) = board.item(id) else { return vec![] };
    let index = Index::build(Path::new(cwd));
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
        let packet = packet_of(&p.cwd(), &["src/ui".to_string()], "");
        assert!(packet.starts_with("## 코드"), "{packet}");
        assert!(packet.contains("- src/store.ts:2 function load(root: string): Item[]") && packet.contains("- src/ui/panel.ts (5줄)") && packet.contains("  - function Panel(root: string): Item[]"), "{packet}");
        // With no range, the route for the goal's words stands in; with neither, nothing.
        let route = packet_of(&p.cwd(), &[], "Panel이 load를 부르는 방식 바꾸기");
        assert!(route.starts_with("## 해도") && route.contains("1. src/store.ts (5줄)") && route.contains("2. src/ui/panel.ts (5줄) ← src/store.ts"), "{route}");
        assert_eq!(packet_of(&p.cwd(), &[], "아무 이름도 없는 목표"), "");
        // The plan: the panel builds on the store, and nothing says which goes first.
        let board = Board { items: vec![item("store", &["src/store.ts"], &[]), item("ui", &["src/ui"], &[]), item("misc", &["notes.lua"], &[])], ..Default::default() };
        let found = problems_of(&p.cwd(), &board);
        assert_eq!(found.iter().map(|x| (x.kind, x.items.join("+"))).collect::<Vec<_>>(), [(Kind::Order, "ui+store".to_string()), (Kind::Unread, "misc".to_string())]);
        assert_eq!(found[0].contract.as_ref().unwrap().files, ["src/store.ts"]);
        let ordered = Board { items: vec![item("store", &["src/store.ts"], &[]), item("ui", &["src/ui"], &["store"])], ..Default::default() };
        assert!(problems_of(&p.cwd(), &ordered).is_empty());
        // The planning brief carries the map of this folder.
        let brief = plan_brief_of(&p.cwd(), "p1", "저장에 재시도 넣기");
        assert!(brief.contains("- src/store.ts (5줄): Item, load, save") && brief.contains("- src/ui/panel.ts (5줄): Panel ← src/store.ts"), "{brief}");
    }

    #[test]
    fn a_declaration_reshaped_since_the_last_commit_is_found_with_who_stands_on_it() {
        let p = Project::new("breach", &[("src/store.ts", STORE), ("src/ui/panel.ts", PANEL), ("src/reset.ts", RESET)]);
        let mut board = Board { items: vec![item("store", &["src/store.ts"], &[]), item("ui", &["src/ui"], &[])], ..Default::default() };
        board.items[0].changed = vec!["src/store.ts".into(), "src/new.ts".into()];
        // The store as it was when the item's work began.
        let began = vec![("src/store.ts".to_string(), STORE.to_string())];
        // Nothing changed yet: nothing to say.
        assert!(breaches_of(&p.cwd(), &board, "store", &began).is_empty());
        // The worker reshapes `load`, drops `save`, leaves the body of nothing else, and adds a file.
        p.write("src/store.ts", "export interface Item { id: string }\nexport function load(root: string, limit: number): Item[] {\n  return [];\n}\n");
        p.write("src/new.ts", "export function fresh() {}\n");
        let found = breaches_of(&p.cwd(), &board, "store", &began);
        assert_eq!(found.len(), 2, "{found:?}");
        // The one another open item is built on comes first and stops the item for the user.
        assert!(found[0].conflict && found[0].text.contains("load") && found[0].text.contains("src/ui/panel.ts") && found[0].text.contains("'일 ui'"), "{found:?}");
        assert!(!found[1].conflict && found[1].text.contains("save") && found[1].text.contains("없앴어요") && found[1].text.contains("src/reset.ts"), "{found:?}");
        // A body that changed under the same signature is nobody else's business.
        p.write("src/store.ts", &STORE.replace("return [];", "return [{ id: root }];"));
        assert!(breaches_of(&p.cwd(), &board, "store", &began).is_empty());
        assert!(breaches_of(&p.cwd(), &board, "gone", &began).is_empty());
        // What an earlier item left in the file is not this one's doing: against the file as this
        // item found it, with `load` already reshaped and uncommitted, a change to a message says nothing.
        let left = "export interface Item { id: string }\nexport function load(root: string, limit: number): Item[] {\n  return [];\n}\nexport function save(root: string, items: Item[]): void {}\n";
        p.write("src/store.ts", &left.replace("return [];", "return [{ id: root }];"));
        assert!(breaches_of(&p.cwd(), &board, "store", &[("src/store.ts".to_string(), left.to_string())]).is_empty());
        // And with no record of how the file began, nothing is claimed.
        assert!(breaches_of(&p.cwd(), &board, "store", &[]).is_empty());
    }
}
