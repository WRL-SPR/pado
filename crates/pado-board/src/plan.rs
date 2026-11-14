//! Whether a board's items can really be worked on side by side (ROADMAP.md, "제대로 된 병렬").
//! Splitting work is where running agents in parallel goes wrong: two items touch the same file,
//! or one builds on a declaration the other is about to reshape, and each worker finds out alone,
//! after the tokens are spent. So the split is checked before anything starts, by rule and from
//! what the code index says, never by asking a model whether its own plan is good.
//!
//! This crate reads no code. A shell asks the index which item's files take declarations from
//! which other's and hands the answers in as [`Facts`].
use crate::rules::overlaps;
use crate::{Board, Item, Status};
use serde::{Deserialize, Serialize};

/// An item whose range holds more indexed files than this is worth splitting again: its worker
/// would read more than it writes.
pub const BIG: usize = 20;

/// The files of `from` take declarations from files in the range of `on`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Uses {
    pub from: String,
    pub on: String,
    pub names: Vec<String>,
    /// The files that define them.
    pub files: Vec<String>,
}

/// What a shell worked out from the code index about a board's items, by item id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub uses: Vec<Uses>,
    /// How many indexed files each item's range covers.
    pub sizes: Vec<(String, usize)>,
    /// Files in an item's range whose declarations the index can't read.
    pub unread: Vec<(String, Vec<String>)>,
}

#[derive(Clone, Copy, Serialize, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Two items that could run together touch the same files.
    Overlap,
    /// One uses declarations in the other's range, and nothing says which goes first.
    Order,
    /// An item names no files, so nothing can be said about it.
    NoRange,
    /// An item's range is wide.
    Big,
    /// Part of an item's range is in a language the index doesn't read.
    Unread,
}

#[derive(Clone, Serialize, Debug, PartialEq, Eq)]
pub struct Problem {
    pub kind: Kind,
    /// Starting either item would build on declarations a worker may still reshape.
    pub blocks_start: bool,
    /// The ids of the items it is about.
    pub items: Vec<String>,
    pub text: String,
    /// For an order problem: the item that would settle it if both waited for it.
    pub contract: Option<Contract>,
}

/// A small item that fixes the shape of shared declarations before the items that share them
/// start. It owns the files those declarations are in; the others then build on a shape that
/// no longer moves under them.
#[derive(Clone, Serialize, Debug, PartialEq, Eq)]
pub struct Contract {
    pub title: String,
    pub goal: String,
    pub files: Vec<String>,
}

fn contract(names: &[&str], files: &[String], from: &Item, on: &Item) -> Contract {
    let places: Vec<&str> = files.iter().map(String::as_str).collect();
    Contract {
        title: cut(&format!("선언 먼저 정하기: {}", some(names, 3)), 120),
        goal: format!(
            "'{}'와(과) '{}'이(가) 함께 쓰는 선언의 모양만 먼저 정해 주세요: {} ({}). 두 일에 필요한 인자, 반환, 칸을 정해 선언을 고치고, 몸통은 지금 동작을 유지하거나 비워 둬요. 이 일이 끝나면 두 일이 이 모양에 맞춰 따로 일해요.",
            from.title,
            on.title,
            some(names, 8),
            some(&places, 4)
        ),
        files: files.to_vec(),
    }
}

/// Whether `a` waits, directly or not, for `b`.
fn waits_for(board: &Board, a: &Item, b: &str) -> bool {
    fn walk<'a>(board: &'a Board, item: &'a Item, b: &str, seen: &mut Vec<&'a str>) -> bool {
        item.after.iter().any(|id| {
            if id == b {
                return true;
            }
            if seen.contains(&id.as_str()) {
                return false;
            }
            seen.push(id);
            board.item(id).is_some_and(|next| walk(board, next, b, seen))
        })
    }
    walk(board, a, b, &mut vec![])
}

fn some(list: &[&str], n: usize) -> String {
    if list.len() > n { format!("{} 외 {}개", list[..n].join(", "), list.len() - n) } else { list.join(", ") }
}

/// What stands in the way of working on the board's open items side by side, the ones that
/// break work first. An empty list doesn't prove the split is good, only that nothing here
/// can fault it.
pub fn check(board: &Board, facts: &Facts) -> Vec<Problem> {
    // What is still to do, and what is being done now: an item about to start can trip on either.
    let open: Vec<&Item> = board.items.iter().filter(|i| matches!(i.status, Status::Todo | Status::Doing | Status::Review)).collect();
    let together = |a: &Item, b: &Item| !waits_for(board, a, &b.id) && !waits_for(board, b, &a.id);
    let planned = |a: &Item, b: &Item| a.status == Status::Todo || b.status == Status::Todo;
    let mut out = vec![];
    for (n, a) in open.iter().enumerate() {
        for b in &open[n + 1..] {
            if !planned(a, b) || !together(a, b) {
                continue;
            }
            let paths = overlaps(&a.files, &b.files);
            if !paths.is_empty() {
                out.push(Problem {
                    kind: Kind::Overlap,
                    blocks_start: false,
                    items: vec![a.id.clone(), b.id.clone()],
                    text: format!("'{}'와(과) '{}'이(가) 같은 파일을 건드려요: {}. 어느 쪽이 먼저인지 정하거나 범위를 나눠 주세요.", a.title, b.title, some(&paths, 4)),
                    contract: None,
                });
            }
        }
    }
    for u in &facts.uses {
        let (Some(from), Some(on)) = (open.iter().find(|i| i.id == u.from), open.iter().find(|i| i.id == u.on)) else { continue };
        if !planned(from, on) || !together(from, on) || u.names.is_empty() {
            continue;
        }
        // Settled beforehand: an item both wait for owns every file those declarations are in.
        let settled = board.items.iter().any(|c| {
            c.id != from.id && c.id != on.id && waits_for(board, from, &c.id) && waits_for(board, on, &c.id) && !u.files.is_empty() && overlaps(&u.files, &c.files).len() == u.files.len()
        });
        if settled {
            continue;
        }
        let names: Vec<&str> = u.names.iter().map(String::as_str).collect();
        out.push(Problem {
            kind: Kind::Order,
            blocks_start: matches!(from.status, Status::Doing | Status::Review) || matches!(on.status, Status::Doing | Status::Review),
            items: vec![from.id.clone(), on.id.clone()],
            text: format!(
                "'{}'은(는) '{}'의 범위에 있는 선언을 써요: {}. 같이 돌리면 그 선언이 바뀔 때 깨져요. 어느 쪽이 먼저인지 정하거나, 그 선언만 먼저 정하는 일을 둘 앞에 두세요.",
                from.title,
                on.title,
                some(&names, 5)
            ),
            // Only where the declarations' files are known, and for work that hasn't begun: an item
            // in progress can't be made to wait.
            contract: (!u.files.is_empty() && from.status == Status::Todo && on.status == Status::Todo).then(|| contract(&names, &u.files, from, on)),
        });
    }
    let todo: Vec<&&Item> = open.iter().filter(|i| i.status == Status::Todo).collect();
    for item in &todo {
        if item.files.is_empty() && open.iter().any(|o| o.id != item.id && together(item, o)) {
            out.push(Problem {
                kind: Kind::NoRange,
                blocks_start: false,
                items: vec![item.id.clone()],
                text: format!("'{}'에 건드릴 파일이 적혀 있지 않아서, 다른 일과 겹치는지 알 수 없어요.", item.title),
                contract: None,
            });
        }
        if let Some((_, n)) = facts.sizes.iter().find(|(id, n)| *id == item.id && *n > BIG) {
            out.push(Problem { kind: Kind::Big, blocks_start: false, items: vec![item.id.clone()], text: format!("'{}'의 범위가 넓어요(파일 {n}개). 더 쪼개면 작업자가 덜 읽고 시작해요.", item.title), contract: None });
        }
        if let Some((_, files)) = facts.unread.iter().find(|(id, files)| *id == item.id && !files.is_empty()) {
            let files: Vec<&str> = files.iter().map(String::as_str).collect();
            out.push(Problem {
                kind: Kind::Unread,
                blocks_start: false,
                items: vec![item.id.clone()],
                text: format!("'{}'의 범위에 Pado가 선언을 읽지 못하는 파일이 있어요: {}. 이 파일들이 다른 일과 얽히는지는 계산하지 못했어요.", item.title, some(&files, 4)),
                contract: None,
            });
        }
    }
    out
}

/// A declaration an item reshaped or removed, and the files that take it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reshaped {
    pub path: String,
    pub name: String,
    /// Gone altogether, rather than given a different signature.
    pub removed: bool,
    pub users: Vec<String>,
}

#[derive(Clone, Serialize, Debug, PartialEq, Eq)]
pub struct Breach {
    pub text: String,
    /// Another open item is built on it: someone should look before this one closes.
    pub conflict: bool,
}

/// What an item's changes do to code outside its range: a declaration other files take was
/// reshaped. Text that merges cleanly and breaks when run starts here, so it is said while the
/// item is still open rather than found after the merge.
pub fn breaches(item: &Item, board: &Board, reshaped: &[Reshaped]) -> Vec<Breach> {
    let mut out = vec![];
    for r in reshaped {
        let outside: Vec<&str> = r.users.iter().map(String::as_str).filter(|u| item.files.is_empty() || overlaps(std::slice::from_ref(&u.to_string()), &item.files).is_empty()).collect();
        if outside.is_empty() {
            continue;
        }
        let others: Vec<&str> = board
            .items
            .iter()
            .filter(|o| o.id != item.id && matches!(o.status, Status::Todo | Status::Doing | Status::Review))
            .filter(|o| outside.iter().any(|u| !overlaps(std::slice::from_ref(&u.to_string()), &o.files).is_empty()))
            .map(|o| o.title.as_str())
            .collect();
        let what = if r.removed { "없앴어요" } else { "모양을 바꿨어요" };
        let whom = if others.is_empty() { String::new() } else { format!(" 다른 일 {}이(가) 그 위에서 일해요.", others.iter().map(|t| format!("'{t}'")).collect::<Vec<_>>().join(", ")) };
        out.push(Breach { text: format!("{}의 {} 선언의 {what}. 범위 밖 {}이(가) 써요.{whom}", r.path, r.name, some(&outside, 3)), conflict: !others.is_empty() });
    }
    // The ones another item is built on first.
    out.sort_by_key(|b| !b.conflict);
    out
}

/// A file of the item's range, as the packet shows it: path, lines, signatures.
pub type Outline = (String, usize, Vec<String>);

/// The part of a worker's brief about the code: what Pado read beforehand so the worker doesn't
/// have to. `needs` are lines of `path:line signature`.
pub fn packet_text(needs: &[String], outlines: &[Outline], left_out: usize, unread: &[String]) -> String {
    if needs.is_empty() && outlines.is_empty() {
        return String::new();
    }
    let mut out = vec!["## 코드 (Pado가 미리 읽어 둔 것이에요. 여기 있는 것은 다시 찾아 읽지 않아도 돼요)".to_string()];
    if !needs.is_empty() {
        out.push("범위 밖에서 가져다 쓰는 선언이에요. 바꾸지 말고 이 모양에 맞춰 쓰세요.".into());
        out.extend(needs.iter().map(|n| format!("- {n}")));
    }
    if !outlines.is_empty() {
        out.push("범위 안의 파일이 정의하는 것이에요.".into());
        for (path, lines, symbols) in outlines {
            out.push(format!("- {path} ({lines}줄)"));
            // A method sits under its type.
            out.extend(symbols.iter().map(|s| if s.starts_with(' ') { format!("    - {}", s.trim_start()) } else { format!("  - {s}") }));
        }
    }
    if left_out > 0 {
        out.push(format!("(자리가 모자라 선언 {left_out}개는 넣지 못했어요. 필요하면 그 파일만 열어 보세요.)"));
    }
    if !unread.is_empty() {
        let files: Vec<&str> = unread.iter().map(String::as_str).collect();
        out.push(format!("(Pado가 선언을 읽지 못하는 파일이에요. 직접 열어 보세요: {})", some(&files, 6)));
    }
    out.join("\n")
}

/// The most items a plan may hold: more than a person will read before starting is not a plan.
pub const PLAN_MAX: usize = 12;

/// The tag a planning request starts with; finding it in a conversation shows the request reached it.
pub fn plan_tag(id: &str) -> String {
    format!("[Pado 계획 {id}]")
}

/// A file of the code map, as the brief shows it: path, lines, names it defines, files it takes
/// from, how many files take from it.
pub type MapFile = (String, usize, Vec<String>, Vec<String>, usize);

/// The code map as text, within a budget. The files most others lean on come first to stay in;
/// what doesn't fit is counted, so the planner knows the map is partial.
pub fn map_text(files: &[MapFile], budget: usize) -> String {
    let mut order: Vec<usize> = (0..files.len()).collect();
    order.sort_by(|a, b| files[*b].4.cmp(&files[*a].4).then(files[*a].0.cmp(&files[*b].0)));
    let mut kept = vec![];
    let mut left = budget;
    let mut dropped = 0;
    for i in order {
        let (path, lines, names, takes, _) = &files[i];
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let takes: Vec<&str> = takes.iter().map(String::as_str).collect();
        let line = format!("- {path} ({lines}줄): {}{}", some(&names, 8), if takes.is_empty() { String::new() } else { format!(" ← {}", some(&takes, 4)) });
        if line.len() <= left {
            left -= line.len();
            kept.push((path, line));
        } else {
            dropped += 1;
        }
    }
    kept.sort();
    let mut out: Vec<String> = kept.into_iter().map(|(_, line)| line).collect();
    if dropped > 0 {
        out.push(format!("(자리가 모자라 파일 {dropped}개는 넣지 못했어요. 다른 파일이 덜 기대는 것부터 뺐어요.)"));
    }
    out.join("\n")
}

/// What a session is asked when the user wants a goal split into items. It plans and changes
/// nothing; what it answers is checked by [`parse_plan`] and [`check`], and the user starts it.
pub fn plan_brief(id: &str, goal: &str, map: &str) -> String {
    let head = format!("{} 목표를 작업판의 할 일로 쪼개 주세요", plan_tag(id));
    let limit = format!("- 할 일은 {PLAN_MAX}개까지예요.");
    [
        head.as_str(),
        "",
        "이번에는 계획만 세워요. 파일을 고치거나 명령을 실행하지 마세요. 아래 지도로 모자라면 필요한 파일만 읽어 보세요.",
        "",
        "## 목표",
        goal.trim(),
        "",
        "## 해도 (Pado가 읽어 둔 코드 지도예요: 파일, 줄 수, 정의하는 것, ← 가져다 쓰는 파일)",
        if map.is_empty() { "(읽을 수 있는 코드가 없어요.)" } else { map },
        "",
        "## 쪼개는 규칙",
        "- 할 일 하나는 작업자 한 명이 다른 일의 내용을 모르고도 끝낼 수 있어야 해요.",
        "- 같이 돌 수 있는 일끼리는 건드릴 파일이 겹치면 안 돼요. 겹쳐야 하면 after로 순서를 정해요.",
        "- 여러 일이 함께 쓰는 타입이나 함수의 모양을 바꾸거나 새로 정해야 하면, 그 선언만 먼저 정하는 작은 일을 맨 앞에 두고 나머지가 그 뒤에 서게 해요.",
        "- 일 하나가 건드리는 파일은 적을수록 좋아요. 20개를 넘기지 마세요.",
        "- 쪼개도 빨라지지 않는 목표라면 할 일 하나로 답해도 돼요. 억지로 나누지 마세요.",
        limit.as_str(),
        "",
        "## 답하는 형식",
        "답의 마지막에 아래 모양의 JSON 하나만 ```json 블록으로 적어 주세요. after에는 먼저 끝나야 하는 일의 번호(1부터, 자기보다 앞의 것만)를 적어요.",
        "```json",
        r#"[{"title": "짧은 제목", "goal": "무엇을 왜 하는지", "files": ["건드릴 파일이나 폴더"], "after": [], "tests": true, "output": "돌려줄 결과의 형식"}]"#,
        "```",
    ]
    .join("\n")
}

/// One item of a plan, as the planner wrote it.
#[derive(Clone, Serialize, Deserialize, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Draft {
    pub title: String,
    pub goal: String,
    pub files: Vec<String>,
    /// The numbers (from 1) of the items that must be done first; only earlier ones.
    pub after: Vec<usize>,
    pub tests: bool,
    pub output: String,
}

fn cut(text: &str, n: usize) -> String {
    text.trim().chars().take(n).collect()
}

/// The plan in a planner's answer: the last JSON list in it, held to the board's limits. What a
/// model wrote is never taken as is: an order that can't be, a path out of the folder or too
/// many items is an error the user sees, not something quietly mended.
pub fn parse_plan(text: &str) -> Result<Vec<Draft>, String> {
    // The last fenced block if there is one, else the last thing that looks like a list.
    let fenced = text.rsplit("```").nth(1).map(|b| b.trim_start_matches("json").trim());
    let body = match fenced.filter(|b| b.starts_with('[')) {
        Some(b) => b,
        None => {
            let (start, end) = (text.rfind("[{").or_else(|| text.rfind("[\n")), text.rfind(']'));
            match (start, end) {
                (Some(s), Some(e)) if s < e => &text[s..=e],
                _ => return Err("답에서 계획(JSON 목록)을 찾지 못했어요.".into()),
            }
        }
    };
    #[derive(Deserialize)]
    #[serde(default)]
    struct Raw {
        title: String,
        goal: String,
        files: Vec<String>,
        after: Vec<usize>,
        tests: bool,
        output: String,
    }
    impl Default for Raw {
        fn default() -> Self {
            Raw { title: String::new(), goal: String::new(), files: vec![], after: vec![], tests: true, output: String::new() }
        }
    }
    let raw: Vec<Raw> = serde_json::from_str(body).map_err(|e| format!("계획을 읽지 못했어요: {e}"))?;
    if raw.is_empty() {
        return Err("계획에 할 일이 없어요.".into());
    }
    if raw.len() > PLAN_MAX {
        return Err(format!("계획의 할 일이 {}개예요. {PLAN_MAX}개까지 받아요.", raw.len()));
    }
    let mut out = vec![];
    for (n, r) in raw.into_iter().enumerate() {
        let title = cut(&r.title, 120);
        if title.is_empty() {
            return Err(format!("{}번째 할 일에 제목이 없어요.", n + 1));
        }
        if let Some(bad) = r.after.iter().find(|a| **a == 0 || **a > n) {
            return Err(format!("'{title}'이(가) 자기보다 앞에 있지 않은 일({bad}번)을 기다려요."));
        }
        let mut files = vec![];
        for f in r.files.iter().map(|f| f.trim().replace('\\', "/")).filter(|f| !f.is_empty()) {
            if f.starts_with('/') || f.contains(':') || f.split('/').any(|seg| seg == "..") {
                return Err(format!("'{title}'의 범위가 폴더 밖을 가리켜요: {f}"));
            }
            if !files.contains(&f) {
                files.push(f);
            }
        }
        if files.len() > 50 {
            return Err(format!("'{title}'의 범위에 항목이 너무 많아요."));
        }
        let mut after = r.after;
        after.sort_unstable();
        after.dedup();
        out.push(Draft { title, goal: cut(&r.goal, 2000), files, after, tests: r.tests, output: cut(&r.output, 300) });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plan_is_read_from_the_end_of_an_answer_and_held_to_the_rules() {
        let answer = "지도를 보니 두 갈래로 나눌 수 있어요.\n\n```json\n[{\"title\": \"모양 정하기\", \"goal\": \"Item에 칸 추가\", \"files\": [\"src\\\\store.ts\", \"src/store.ts\"], \"after\": []},\n {\"title\": \"화면\", \"files\": [\"src/ui\"], \"after\": [1, 1], \"tests\": false, \"output\": \"바뀐 화면\"}]\n```\n";
        let plan = parse_plan(answer).unwrap();
        assert_eq!(plan.len(), 2);
        assert_eq!((plan[0].title.as_str(), &plan[0].files[..], plan[0].tests), ("모양 정하기", &["src/store.ts".to_string()][..], true));
        assert_eq!((&plan[1].after[..], plan[1].tests, plan[1].output.as_str()), (&[1][..], false, "바뀐 화면"));
        // Without a fence the last list is taken.
        assert_eq!(parse_plan("계획이에요: [{\"title\": \"하나로\"}] 끝.").unwrap()[0].title, "하나로");
        let bad = |text: &str| parse_plan(text).unwrap_err();
        assert!(bad("아직 물어볼 게 있어요.").contains("찾지 못했어요"));
        assert!(bad("[{\"title\": \"a\", \"after\": [2]}, {\"title\": \"b\"}]").contains("앞에 있지 않은"));
        assert!(bad("[{\"title\": \"a\", \"after\": [1]}]").contains("앞에 있지 않은"));
        assert!(bad("[{\"title\": \"a\", \"files\": [\"../other\"]}]").contains("폴더 밖"));
        assert!(bad("[{\"title\": \"a\", \"files\": [\"C:/x\"]}]").contains("폴더 밖"));
        assert!(bad("[{\"goal\": \"제목 없음\"}]").contains("제목이 없어요"));
        assert!(bad("```json\n[]\n```").contains("할 일이 없어요"));
        let many = format!("[{}]", vec!["{\"title\": \"x\"}"; PLAN_MAX + 1].join(","));
        assert!(bad(&many).contains("개까지"));
    }

    #[test]
    fn the_planning_brief_carries_the_goal_the_map_and_the_rules() {
        let files: Vec<MapFile> = vec![
            ("src/ui/panel.ts".into(), 6, vec!["Panel".into()], vec!["src/store.ts".into()], 0),
            ("src/store.ts".into(), 5, vec!["Item".into(), "load".into()], vec![], 2),
            ("src/reset.ts".into(), 4, vec!["reset".into()], vec!["src/store.ts".into()], 0),
        ];
        let map = map_text(&files, 4000);
        assert_eq!(map.lines().collect::<Vec<_>>(), ["- src/reset.ts (4줄): reset ← src/store.ts", "- src/store.ts (5줄): Item, load", "- src/ui/panel.ts (6줄): Panel ← src/store.ts"]);
        // Short of room, the file the others lean on is the one that stays.
        let small = map_text(&files, 40);
        assert!(small.starts_with("- src/store.ts") && small.contains("파일 2개는 넣지 못했어요"), "{small}");
        let brief = plan_brief("p1", "  로그인에 재시도 넣기 ", &map);
        assert!(brief.starts_with("[Pado 계획 p1] "));
        assert!(brief.contains("## 목표\n로그인에 재시도 넣기\n") && brief.contains("- src/store.ts (5줄): Item, load") && brief.contains("```json"));
        assert!(brief.contains("파일을 고치거나 명령을 실행하지 마세요") && brief.contains("12개까지"));
    }

    fn item(id: &str, files: &[&str], after: &[&str]) -> Item {
        Item { id: id.into(), title: format!("일 {id}"), files: files.iter().map(|s| s.to_string()).collect(), after: after.iter().map(|s| s.to_string()).collect(), ..Default::default() }
    }
    fn board(items: Vec<Item>) -> Board {
        Board { items, ..Default::default() }
    }
    fn kinds(board: &Board, facts: &Facts) -> Vec<(Kind, String)> {
        check(board, facts).into_iter().map(|p| (p.kind, p.items.join("+"))).collect()
    }
    fn uses(from: &str, on: &str, names: &[&str], files: &[&str]) -> Uses {
        Uses { from: from.into(), on: on.into(), names: names.iter().map(|s| s.to_string()).collect(), files: files.iter().map(|s| s.to_string()).collect() }
    }

    #[test]
    fn items_that_could_run_together_must_not_touch_the_same_files() {
        let b = board(vec![item("a", &["src/store.ts"], &[]), item("b", &["src"], &[]), item("c", &["src/store.ts"], &["a"]), item("d", &["docs"], &[])]);
        // a and b overlap and nothing orders them; c waits for a, so sharing a file with it is fine.
        assert_eq!(kinds(&b, &Facts::default()), [(Kind::Overlap, "a+b".to_string()), (Kind::Overlap, "b+c".to_string())]);
        // An order between them, even an indirect one, settles it.
        let ordered = board(vec![item("a", &["src/store.ts"], &[]), item("m", &["x"], &["a"]), item("b", &["src"], &["m"])]);
        assert!(check(&ordered, &Facts::default()).is_empty());
        // Finished work is not in anyone's way; work in progress is, for an item about to start.
        let mut running = board(vec![item("a", &["src"], &[]), item("b", &["src"], &[])]);
        running.items[0].status = Status::Done;
        assert!(check(&running, &Facts::default()).is_empty());
        running.items[0].status = Status::Doing;
        assert_eq!(kinds(&running, &Facts::default()), [(Kind::Overlap, "a+b".to_string())]);
        running.items[1].status = Status::Doing;
        assert!(check(&running, &Facts::default()).is_empty());
    }

    #[test]
    fn building_on_anothers_declarations_needs_an_order_or_a_contract_first() {
        let facts = Facts { uses: vec![uses("ui", "store", &["load", "Item"], &["src/store.ts"])], ..Default::default() };
        let b = board(vec![item("store", &["src/store.ts"], &[]), item("ui", &["src/ui"], &[])]);
        let found = check(&b, &facts);
        assert_eq!((found[0].kind, found[0].items.join("+")), (Kind::Order, "ui+store".to_string()));
        assert!(found[0].text.contains("load, Item"), "{}", found[0].text);
        // Either order settles it.
        assert!(check(&board(vec![item("store", &["src/store.ts"], &[]), item("ui", &["src/ui"], &["store"])]), &facts).is_empty());
        assert!(check(&board(vec![item("store", &["src/store.ts"], &["ui"]), item("ui", &["src/ui"], &[])]), &facts).is_empty());
        // So does a contract: an item both wait for that owns the file the declarations are in.
        let contract = board(vec![item("shape", &["src/store.ts"], &[]), item("store", &["src/store.ts"], &["shape"]), item("ui", &["src/ui"], &["shape"])]);
        assert!(check(&contract, &facts).is_empty());
        // The problem itself says what that item would be; making it and having both wait settles it.
        assert!(!found[0].blocks_start);
        let c = found[0].contract.clone().unwrap();
        assert!(c.title.starts_with("선언 먼저 정하기: load, Item") && c.goal.contains("'일 ui'") && c.goal.contains("src/store.ts"), "{c:?}");
        assert_eq!(c.files, ["src/store.ts"]);
        let mut made = b.clone();
        made.items.push(Item { id: "c".into(), title: c.title, goal: c.goal, files: c.files, ..Default::default() });
        made.items.iter_mut().filter(|i| i.id != "c").for_each(|i| i.after.push("c".into()));
        assert!(check(&made, &facts).is_empty());
        // An item already in progress can't be made to wait, so none is offered.
        let mut started = b.clone();
        started.items[0].status = Status::Doing;
        assert_eq!(check(&started, &facts)[0].contract, None);
        assert!(check(&started, &facts)[0].blocks_start);
        started.items[0].status = Status::Review;
        assert!(check(&started, &facts)[0].blocks_start);
        // One that owns something else doesn't.
        let other = board(vec![item("shape", &["docs"], &[]), item("store", &["src/store.ts"], &["shape"]), item("ui", &["src/ui"], &["shape"])]);
        assert_eq!(kinds(&other, &facts), [(Kind::Order, "ui+store".to_string())]);
    }

    #[test]
    fn what_cannot_be_judged_is_said_rather_than_passed() {
        let b = board(vec![item("a", &[], &[]), item("b", &["src"], &[]), item("c", &["tools"], &[])]);
        let facts = Facts { sizes: vec![("b".into(), 21), ("c".into(), 20)], unread: vec![("c".into(), vec!["tools/gen.go".into()])], ..Default::default() };
        assert_eq!(kinds(&b, &facts), [(Kind::NoRange, "a".to_string()), (Kind::Big, "b".to_string()), (Kind::Unread, "c".to_string())]);
        // Alone on the board, an item with no range overlaps nothing.
        assert!(check(&board(vec![item("a", &[], &[])]), &Facts::default()).is_empty());
    }

    #[test]
    fn a_reshaped_declaration_others_use_is_said_before_the_item_closes() {
        let b = board(vec![item("store", &["src/store.ts"], &[]), item("ui", &["src/ui"], &[]), Item { status: Status::Done, ..item("old", &["src/reset.ts"], &[]) }]);
        let reshaped = [
            Reshaped { path: "src/store.ts".into(), name: "save".into(), removed: true, users: vec!["src/reset.ts".into()] },
            Reshaped { path: "src/store.ts".into(), name: "load".into(), removed: false, users: vec!["src/ui/panel.ts".into(), "src/store.ts".into()] },
            Reshaped { path: "src/store.ts".into(), name: "inner".into(), removed: false, users: vec!["src/store.ts".into()] },
        ];
        let got = breaches(&b.items[0], &b, &reshaped);
        // Used only inside the item's own range: its own business. The one another open item stands on comes first.
        assert_eq!(got.iter().map(|x| x.conflict).collect::<Vec<_>>(), [true, false]);
        assert!(got[0].text.contains("load") && got[0].text.contains("'일 ui'") && got[0].text.contains("모양을 바꿨어요"), "{}", got[0].text);
        assert!(got[1].text.contains("save") && got[1].text.contains("없앴어요") && !got[1].text.contains("다른 일"), "{}", got[1].text);
    }

    #[test]
    fn the_packet_reads_as_part_of_a_brief() {
        let text = packet_text(
            &["src/store.ts:2 function load(root: string): Item[]".to_string()],
            &[("src/ui/panel.ts".to_string(), 6, vec!["class Panel".to_string(), "  render(): void".to_string()])],
            3,
            &["tools/gen.go".to_string()],
        );
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines[0].starts_with("## 코드"));
        assert_eq!(&lines[2..3], ["- src/store.ts:2 function load(root: string): Item[]"]);
        assert_eq!(&lines[4..7], ["- src/ui/panel.ts (6줄)", "  - class Panel", "    - render(): void"]);
        assert!(lines[7].contains("선언 3개") && lines[8].contains("tools/gen.go"));
        assert_eq!(packet_text(&[], &[], 0, &[]), "");
    }
}
