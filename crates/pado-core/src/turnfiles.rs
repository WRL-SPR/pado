//! Which turn changed which file when tasks work in the same folder at once (docs/native-editor.md,
//! 이슈 3). A turn's check reads the folder as the turn found it and as it left it; with another
//! task working there meanwhile, that difference holds the other's changes too. Each turn keeps the
//! files its agent said it wrote (Claude's Edit and Write, Codex's file changes, an ACP agent's
//! edit calls), and at its end the folder's changes are split three ways: its own, another turn's,
//! and the ones nobody named (a shell command's, say), which may be either.
//!
//! A turn that had the folder to itself is not split at all: everything that changed is its own,
//! shell commands included. Memory only; only paths are kept.
use std::collections::{BTreeSet, HashMap};

/// Files a turn remembers writing; past this it is treated as not knowing (nothing is split).
pub const MAX_FILES: usize = 500;

/// The key a path is compared by: forward slashes, no `./`, case ignored (Windows paths).
fn key(path: &str) -> String {
    let p = path.trim().replace('\\', "/");
    p.strip_prefix("./").unwrap_or(&p).trim_end_matches('/').to_lowercase()
}

struct Turn {
    task: String,
    wrote: BTreeSet<String>,
    /// Files other tasks' turns that ended during this one said they wrote.
    others: BTreeSet<String>,
    /// Another task worked in the folder at some time during this turn.
    alongside: bool,
    /// Wrote more than [`MAX_FILES`]: what it wrote is no longer known in full.
    overflow: bool,
}

/// The turns working in the open folder now, by run.
#[derive(Default)]
pub struct SharedTurns {
    turns: HashMap<String, Turn>,
}

/// How a turn that shared the folder sees the folder's changes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Scope {
    /// What its agent said it wrote.
    pub own: BTreeSet<String>,
    /// What other tasks' agents said they wrote meanwhile, and it did not.
    pub others: BTreeSet<String>,
}

/// The changed paths a turn's check is about, as `split` gives them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Split {
    /// Its own changes.
    pub own: Vec<String>,
    /// Changes nobody named: maybe its own (a shell command), maybe another task's.
    pub unsure: Vec<String>,
    /// How many were another task's, left out.
    pub others: usize,
}

impl SharedTurns {
    /// Run `run` of task `task` starts in the open folder. Any other task's turn there now and
    /// this one each learn that they share it.
    pub fn start(&mut self, run: &str, task: &str) {
        let mut alongside = false;
        for other in self.turns.values_mut().filter(|t| t.task != task) {
            other.alongside = true;
            alongside = true;
        }
        self.turns.insert(run.to_string(), Turn { task: task.to_string(), wrote: BTreeSet::new(), others: BTreeSet::new(), alongside, overflow: false });
    }

    /// Run `run`'s agent said it wrote these files (relative to the folder). Ignored for a run
    /// that isn't in the open folder.
    pub fn wrote(&mut self, run: &str, paths: &[String]) {
        let Some(turn) = self.turns.get_mut(run) else { return };
        for path in paths {
            let k = key(path);
            if !k.is_empty() && !turn.wrote.contains(&k) {
                if turn.wrote.len() >= MAX_FILES {
                    turn.overflow = true;
                    return;
                }
                turn.wrote.insert(k);
            }
        }
    }

    /// Run `run` ended. `None` when no other task worked in the folder during it (or it wrote too
    /// much to say): every change is its own. Its writes are kept for the turns still going.
    pub fn end(&mut self, run: &str) -> Option<Scope> {
        let turn = self.turns.remove(run)?;
        for other in self.turns.values_mut().filter(|t| t.task != turn.task) {
            other.others.extend(turn.wrote.iter().cloned());
        }
        if !turn.alongside || turn.overflow {
            return None;
        }
        let mut others = turn.others;
        for other in self.turns.values().filter(|t| t.task != turn.task) {
            others.extend(other.wrote.iter().cloned());
        }
        // A file both wrote is its own as well: its check looks at it.
        others.retain(|f| !turn.wrote.contains(f));
        Some(Scope { own: turn.wrote, others })
    }
}

impl Scope {
    /// Another task's agent said it wrote `path`, and this turn's did not.
    pub fn is_other(&self, path: &str) -> bool {
        let k = key(path);
        !self.own.contains(&k) && self.others.contains(&k)
    }
}

/// The folder's changed paths as a turn's check takes them: with no scope, all its own.
pub fn split<'a>(changed: impl IntoIterator<Item = &'a str>, scope: Option<&Scope>) -> Split {
    let mut out = Split::default();
    for path in changed {
        match scope {
            None => out.own.push(path.to_string()),
            Some(scope) if scope.own.contains(&key(path)) => out.own.push(path.to_string()),
            Some(scope) if scope.is_other(path) => out.others += 1,
            Some(_) => out.unsure.push(path.to_string()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(list: &[&str]) -> Vec<String> {
        list.iter().map(|p| p.to_string()).collect()
    }

    #[test]
    fn two_tasks_in_one_folder_each_see_only_their_own_files() {
        let mut t = SharedTurns::default();
        t.start("a-1", "a");
        t.start("b-1", "b");
        t.wrote("a-1", &paths(&["README.md"]));
        t.wrote("b-1", &paths(&["src\\calc.py"]));
        // The folder as each sees it at its end: both files changed, and one a shell command made.
        let folder = ["README.md", "src/calc.py", "build/out.txt"];
        let b = t.end("b-1").unwrap();
        assert_eq!(split(folder, Some(&b)), Split { own: paths(&["src/calc.py"]), unsure: paths(&["build/out.txt"]), others: 1 });
        // b ended first; what it wrote is still known to a.
        let a = t.end("a-1").unwrap();
        assert_eq!(split(folder, Some(&a)), Split { own: paths(&["README.md"]), unsure: paths(&["build/out.txt"]), others: 1 });
        assert!(t.end("a-1").is_none());
    }

    #[test]
    fn a_turn_alone_in_the_folder_is_not_split() {
        let mut t = SharedTurns::default();
        t.start("a-1", "a");
        t.wrote("a-1", &paths(&["x.rs"]));
        assert_eq!(t.end("a-1"), None);
        assert_eq!(split(["x.rs", "y.rs"], None).own, paths(&["x.rs", "y.rs"]));
        // One after the other is not together either.
        t.start("b-1", "b");
        assert_eq!(t.end("b-1"), None);
        // A task's next turn is not another task.
        t.start("a-2", "a");
        t.start("a-3", "a");
        assert_eq!(t.end("a-2"), None);
    }

    #[test]
    fn a_task_that_started_later_still_shares_the_turn_and_a_shared_file_stays_own() {
        let mut t = SharedTurns::default();
        t.start("a-1", "a");
        t.wrote("a-1", &paths(&["Same.rs", "a.rs"]));
        t.start("b-1", "b");
        t.wrote("b-1", &paths(&["same.rs", "b.rs"]));
        let a = t.end("a-1").unwrap();
        assert_eq!(split(["Same.rs", "a.rs", "b.rs"], Some(&a)), Split { own: paths(&["Same.rs", "a.rs"]), unsure: vec![], others: 1 });
        // A turn that wrote too much to remember is not split.
        t.start("c-1", "c");
        t.wrote("c-1", &(0..=MAX_FILES).map(|n| format!("f{n}")).collect::<Vec<_>>());
        assert!(t.end("c-1").is_none());
        assert!(t.end("b-1").is_some());
        // A run never started (a task in a copy) is ignored.
        t.wrote("z-1", &paths(&["z"]));
        assert!(t.end("z-1").is_none());
    }
}
