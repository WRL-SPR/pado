//! What the work board asks of the code index, in one place for every shell: the code a worker
//! starts with, what stands in the way of working side by side, and which changed declarations
//! other code stands on. The board's rules (`pado-board`) know no files; the index knows no
//! board; this is where the two meet.
use crate::{Index, Lang, work};
use pado_board::plan::{self, Breach, Facts, Reshaped, Uses};
use pado_board::{Board, Status};
use std::path::Path;

/// Characters of code a worker's brief may hold: about 1,500 tokens, less than reading one file.
pub const PACKET_BUDGET: usize = 6000;
/// Characters of code map a planning request may hold: about 3,000 tokens for the whole project.
pub const MAP_BUDGET: usize = 12000;
/// How many changed files are looked into for reshaped declarations.
pub const CHANGED_LOOKED_AT: usize = 60;

/// The part of a worker's brief about the code its item may touch; empty when the index reads
/// none of it.
pub fn packet(index: &Index, files: &[String], goal: &str) -> String {
    if files.is_empty() {
        // No range was given: the route for the goal's words stands in, so the worker still
        // starts from the right files rather than from a search.
        return crate::chart::route_text(index, goal, 6)
            .map(|route| format!("## 해도 (Pado가 미리 그려 둔 항로예요. 이 파일들부터 보면 찾아다니지 않아도 돼요)\n{route}"))
            .unwrap_or_default();
    }
    let packet = index.packet(files, PACKET_BUDGET);
    let needs: Vec<String> = packet.needs.iter().map(|n| format!("{}:{} {}", n.path, n.line + 1, n.signature)).collect();
    let outlines: Vec<plan::Outline> = packet.outlines.into_iter().map(|o| (o.path, o.lines, o.symbols)).collect();
    plan::packet_text(&needs, &outlines, packet.left_out, &packet.unread)
}

/// What a session is asked to split `goal` into items: the goal, the project's code map and the
/// rules for splitting.
pub fn plan_brief(index: &Index, id: &str, goal: &str) -> String {
    let files: Vec<plan::MapFile> = index.map().into_iter().map(|f| (f.path, f.lines, f.names, f.takes, f.users)).collect();
    plan::plan_brief(id, goal, &plan::map_text(&files, MAP_BUDGET))
}

/// What the code says about the board's open items: how big each one's range is, what in it the
/// index can't read, and which item's files take declarations from another's.
pub fn facts(index: &Index, board: &Board) -> Facts {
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

/// The declarations item `id` reshaped or removed that code outside its range takes. `before`
/// holds each changed file as it was when the item's work began (path, text): the session's
/// snapshot from then, not the last commit, or what an earlier item left uncommitted in the same
/// file would be laid at this one's door. A file not in `before` was new, or its start isn't
/// known; nothing is said about it.
pub fn breaches(index: &Index, cwd: &Path, board: &Board, id: &str, before: &[(String, String)]) -> Vec<Breach> {
    let Some(item) = board.item(id) else { return vec![] };
    let mut reshaped = vec![];
    // Only files inside the folder; the rest were named by absolute path and aren't the project's.
    for path in item.changed.iter().filter(|p| !p.starts_with('/') && p.as_bytes().get(1) != Some(&b':')).take(CHANGED_LOOKED_AT) {
        let Some((_, before)) = before.iter().find(|(p, _)| p.replace('\\', "/").eq_ignore_ascii_case(path)) else { continue };
        let after = std::fs::read_to_string(cwd.join(path)).unwrap_or_default();
        for change in work::changed(path, before, &after).into_iter().filter(|c| c.was.is_some()) {
            let users = index.users_of(path, &change.name).into_iter().map(String::from).collect();
            reshaped.push(Reshaped { path: path.clone(), name: change.name, removed: change.now.is_none(), users });
        }
    }
    plan::breaches(item, board, &reshaped)
}

/// What a change did to declarations that files outside the change take: one line to show, or
/// None when nothing outside stands on what was reshaped or removed. `files` holds each changed
/// file's path with its text before and after (None after: deleted). A file that was new says
/// nothing, and a body changed under the same signature is not a change here.
///
/// Only what the index can read, and only users the index knows: it says where to look, not
/// that something is broken.
pub fn impact(index: &Index, files: &[(String, Option<String>, Option<String>)]) -> Option<String> {
    let same = |a: &str, b: &str| a.replace('\\', "/").eq_ignore_ascii_case(&b.replace('\\', "/"));
    let (mut names, mut users): (Vec<String>, Vec<String>) = (vec![], vec![]);
    for (path, before, after) in files.iter().take(CHANGED_LOOKED_AT) {
        let Some(before) = before else { continue };
        for change in work::changed(path, before, after.as_deref().unwrap_or("")).into_iter().filter(|c| c.was.is_some()) {
            // Files changed along with it were brought up to date by the same work.
            let outside: Vec<String> = index.users_of(path, &change.name).into_iter().filter(|user| !files.iter().any(|(changed, _, _)| same(changed, user))).map(String::from).collect();
            if !outside.is_empty() {
                names.push(format!("{}{}", change.name, if change.now.is_none() { " (없어짐)" } else { "" }));
                users.extend(outside);
            }
        }
    }
    users.sort();
    users.dedup();
    if names.is_empty() {
        return None;
    }
    let some = |list: &[String]| if list.len() > 3 { format!("{} 외 {}개", list[..3].join(", "), list.len() - 3) } else { list.join(", ") };
    Some(format!("모양이 바뀌거나 없어진 {}을(를) 이 차례가 고치지 않은 파일 {}개가 가져다 써요: {}", some(&names), users.len(), some(&users)))
}

/// A check that no longer says what it said. An item was looked at (its tests, its report) with
/// the folder as it was then; since then another item's work changed a file this one changed
/// too, or a file whose declarations this one's files take. Each item passing on its own says
/// nothing about the two together, and this is where that shows: one line per other item, for
/// the report of the item that waits.
///
/// Only work that stopped after this item did is counted (by the time each was last touched),
/// and only what the index can read. It says where to look again, not that something is broken.
pub fn stale(index: &Index, board: &Board, id: &str) -> Vec<String> {
    let Some(item) = board.item(id).filter(|i| matches!(i.status, Status::Review | Status::Done) && !i.changed.is_empty()) else { return vec![] };
    let some = |list: &[String]| if list.len() > 3 { format!("{} 외 {}개", list[..3].join(", "), list.len() - 3) } else { list.join(", ") };
    let same = |a: &str, b: &str| a.replace('\\', "/").eq_ignore_ascii_case(&b.replace('\\', "/"));
    let mut out = vec![];
    for other in board.items.iter().filter(|o| o.id != item.id && o.updated > item.updated && matches!(o.status, Status::Doing | Status::Review | Status::Done) && !o.changed.is_empty()) {
        let both: Vec<String> = item.changed.iter().filter(|f| other.changed.iter().any(|g| same(f, g))).cloned().collect();
        if !both.is_empty() {
            out.push(format!("이 일이 확인된 뒤에 '{}'이(가) 같은 파일을 고쳤어요: {}", other.title, some(&both)));
        }
        let mut taken: Vec<String> = index.uses(&item.changed, &other.changed).into_iter().map(|u| format!("{} ({})", u.name, u.from)).collect();
        taken.dedup();
        if !taken.is_empty() {
            out.push(format!("이 일이 확인된 뒤에 '{}'이(가) 이 일이 가져다 쓰는 코드를 고쳤어요: {}", other.title, some(&taken)));
        }
    }
    out.truncate(6);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use pado_board::Item;

    fn index(files: &[(&str, &str)]) -> Index {
        let mut index = Index::default();
        for (path, text) in files {
            index.update(path, text);
        }
        index
    }
    fn item(id: &str, status: Status, updated: u64, changed: &[&str]) -> Item {
        Item { id: id.into(), title: format!("일 {id}"), status, updated, changed: changed.iter().map(|c| c.to_string()).collect(), session: format!("s-{id}"), ..Default::default() }
    }

    #[test]
    fn a_change_says_who_outside_it_stands_on_what_it_reshaped() {
        let store_before = "export function load(root: string): string[] {\n  return [];\n}\nexport function save(root: string) {}\n";
        let panel = "import { load } from \"./store\";\nexport function panel(root: string) {\n  return load(root);\n}\n";
        let index = index(&[("src/store.ts", store_before), ("src/panel.ts", panel), ("src/other.ts", "export const other = 1;\n")]);
        let change = |after: Option<&str>| vec![("src/store.ts".to_string(), Some(store_before.to_string()), after.map(String::from))];
        // The signature of something another file takes changed: said, with who takes it.
        let said = impact(&index, &change(Some("export function load(root: string, deep: boolean): string[] {\n  return [];\n}\nexport function save(root: string) {}\n"))).unwrap();
        assert!(said.contains("load") && said.contains("파일 1개") && said.contains("src/panel.ts") && !said.contains("save"), "{said}");
        // Removed altogether.
        assert!(impact(&index, &change(None)).unwrap().contains("load (없어짐)"));
        // Only the body changed, or something nobody else takes: nothing to say.
        assert_eq!(impact(&index, &change(Some("export function load(root: string): string[] {\n  return [root];\n}\nexport function save(root: string) {}\n"))), None);
        assert_eq!(impact(&index, &change(Some("export function load(root: string): string[] {\n  return [];\n}\nexport function save(root: string, now: boolean) {}\n"))), None);
        // The user was changed in the same turn: brought up to date by the same work.
        let mut both = change(Some("export function load(root: string, deep: boolean): string[] {\n  return [];\n}\n"));
        both.push(("src\\panel.ts".to_string(), Some(panel.to_string()), Some(panel.replace("load(root)", "load(root, true)"))));
        assert_eq!(impact(&index, &both), None);
        // A new file says nothing.
        assert_eq!(impact(&index, &[("src/new.ts".to_string(), None, Some("export const n = 1;\n".to_string()))]), None);
    }

    #[test]
    fn a_check_goes_stale_when_later_work_changes_what_it_stood_on() {
        let index = index(&[
            ("src/store.ts", "export function load(root: string): string[] {\n  return [];\n}\n"),
            ("src/panel.ts", "import { load } from \"./store\";\nexport function panel(root: string) {\n  return load(root);\n}\n"),
            ("src/other.ts", "export const other = 1;\n"),
        ]);
        let board = |items: Vec<Item>| Board { items, ..Default::default() };
        // The panel was looked at; then the store it calls was changed by another item.
        let b = board(vec![item("panel", Status::Review, 100, &["src/panel.ts"]), item("store", Status::Review, 200, &["src/store.ts"])]);
        let said = stale(&index, &b, "panel");
        assert!(said.len() == 1 && said[0].contains("'일 store'") && said[0].contains("load (src/store.ts)"), "{said:?}");
        // The later item's own check is fresh: nothing after it.
        assert!(stale(&index, &b, "store").is_empty());
        // The same file changed by both: said as that.
        let b = board(vec![item("a", Status::Done, 100, &["src\\store.ts"]), item("b", Status::Doing, 200, &["src/store.ts", "src/other.ts"])]);
        assert!(stale(&index, &b, "a")[0].contains("같은 파일을 고쳤어요: src\\store.ts"));
        // Unrelated later work, earlier work, and an item not yet looked at say nothing.
        let b = board(vec![item("panel", Status::Review, 100, &["src/panel.ts"]), item("x", Status::Review, 200, &["src/other.ts"]), item("old", Status::Done, 50, &["src/store.ts"]), item("busy", Status::Doing, 10, &["src/panel.ts"])]);
        assert!(stale(&index, &b, "panel").is_empty() && stale(&index, &b, "busy").is_empty() && stale(&index, &b, "none").is_empty());
    }
}
