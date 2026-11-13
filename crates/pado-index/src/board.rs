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
