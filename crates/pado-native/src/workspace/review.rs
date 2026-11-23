//! Looking at a task's last turn: another agent's read, its tests again, and putting files back.
use crate::i18n;
use super::*;
use pado_editor::{Buffer, MultiBuffer, Source, buffer::Done, hunk, multibuffer::{self, Row}};

/// What the user first asked a task, cut to what a reviewer is given: what its turns are read
/// against when no board item says more.
pub(super) fn asked(task: &Value) -> Option<String> {
    let text = task["state"]["items"].as_array()?.iter().find(|i| i["kind"] == "user")?["text"].as_str()?;
    Some(text.chars().take(pado_core::crossreview::REQUIREMENT_LIMIT).collect())
}

impl Workspace {
    /// What a task's work was for, as its cross reviewer reads it: the board item it has, or else
    /// what the user first asked it.
    pub(super) fn requirement_of(&self, id: &str) -> Option<String> {
        let item = self.board.items.iter().filter(|i| i.session == id).max_by_key(|i| i.updated).and_then(|i| recast::<_, pado_board::Item>(i).ok());
        item.map(|i| pado_board::rules::requirement(&i)).or_else(|| self.tasks.iter().find(|t| t["id"] == id).and_then(asked))
    }
    /// Who may read the last turn check of a task: the other vendors' agents that are installed,
    /// when the task isn't working, that check has no review yet (or it failed) and none is being
    /// asked for. The check's id comes with them.
    pub fn reviewers_for(&self, id: &str) -> Option<(String, Vec<&'static str>)> {
        if self.busy.contains_key(id) || self.reviewing.is_some() {
            return None;
        }
        let task = self.tasks.iter().find(|t| t["id"] == id)?;
        // A task whose copy is gone has nothing left to read.
        if task["worktree"]["state"] == "removed" {
            return None;
        }
        let check = task["state"]["items"].as_array()?.iter().rev().find(|i| i["kind"] == "check")?;
        if check["tree"].as_str().is_none() || matches!(check["review"]["state"].as_str(), Some("done" | "running")) {
            return None;
        }
        let kind = task["agent"]["kind"].as_str().unwrap_or("");
        let who: Vec<&'static str> = ["claude", "codex"].into_iter().filter(|r| *r != kind && self.installed.iter().any(|(id, ready)| id == r && *ready)).collect();
        (!who.is_empty()).then(|| (check["id"].as_str().unwrap_or("").to_string(), who))
    }
    /// The task's last turn check, when its tests can be run again: the task isn't working, its
    /// place is still there, and no run is going on.
    pub fn can_retest(&self, id: &str) -> Option<String> {
        if self.busy.contains_key(id) || self.retesting.is_some() {
            return None;
        }
        let task = self.tasks.iter().find(|t| t["id"] == id)?;
        if task["worktree"]["state"] == "removed" {
            return None;
        }
        task["state"]["items"].as_array()?.iter().rev().find(|i| i["kind"] == "check").and_then(|check| check["id"].as_str()).map(String::from)
    }
    /// Runs the project's confirmed test command again where the task worked, and puts the
    /// result into the task's last turn check. For after the user fixed something by hand, or
    /// confirmed a test command later. One run at a time.
    pub fn retest_turn(&mut self, id: &str) -> Result<(), String> {
        let check_id = self.can_retest(id).ok_or(i18n::t("work.review.retest.unavailable"))?;
        let root = self.root.as_ref().ok_or(i18n::t("editor.folder.open_first"))?.to_string_lossy().to_string();
        places::check_place(&*self.host, &self.places, &root)?;
        let task = self.tasks.iter().find(|t| t["id"] == id).ok_or(i18n::t("work.tasks.not_found"))?;
        let place = task_place(&*self.host, task, &root)?;
        if pado_core::testrun::info(&*self.host, &place).command.is_none() {
            return Err(i18n::t("work.review.retest.no_command").into());
        }
        self.retesting = Some(id.to_string());
        let (host, task_id) = (self.host.clone(), id.to_string());
        std::thread::spawn(move || {
            let test = match pado_core::testrun::run(&*host, &place) {
                Ok(run) => json!({"state": "done", "command": run.command, "success": run.success, "seconds": run.seconds, "output": tail(&run.output, CHECK_OUTPUT), "timedOut": run.timed_out}),
                Err(error) => json!({"state": "error", "message": error.chars().take(300).collect::<String>()}),
            };
            host.emit("native-turn-tests", json!({"task": task_id, "check": check_id, "test": test}));
        });
        Ok(())
    }
    /// Has another vendor's agent read what the task's last checked turn changed, read-only, and
    /// adds what it says to that check. Uses that agent's account, once. One review at a time.
    pub fn review_turn(&mut self, id: &str, reviewer: &str) -> Result<(), String> {
        let (check_id, who) = self.reviewers_for(id).ok_or(i18n::t("work.review.review.unavailable"))?;
        if !who.contains(&reviewer) {
            return Err(i18n::t("work.review.review.other_company").into());
        }
        let root = self.root.as_ref().ok_or(i18n::t("editor.folder.open_first"))?.to_string_lossy().to_string();
        places::check_place(&*self.host, &self.places, &root)?;
        let task = self.tasks.iter_mut().find(|t| t["id"] == id).ok_or(i18n::t("work.tasks.not_found"))?;
        let place = task_place(&*self.host, task, &root)?;
        let check = task["state"]["items"].as_array_mut().and_then(|items| items.iter_mut().find(|i| i["id"] == check_id.as_str())).ok_or(i18n::t("work.review.turn_check.not_found"))?;
        let tree = check["tree"].as_str().unwrap_or("").to_string();
        check["review"] = json!({"state": "running", "reviewer": reviewer});
        let requirement = self.requirement_of(id);
        self.reviewing = Some(id.to_string());
        let (host, task_id, reviewer) = (self.host.clone(), id.to_string(), reviewer.to_string());
        std::thread::spawn(move || {
            let answer = (|| -> Result<String, String> {
                let changed = pado_core::checkpoint::diff(&*host, &place, &tree)?;
                if changed.is_empty() {
                    return Err(i18n::t("work.review.turn.gone").into());
                }
                let diff = pado_board::check::diff_text(&changed_texts(&*host, &place, &tree, &changed), pado_core::crossreview::DIFF_LIMIT);
                pado_core::crossreview::run(&place, &reviewer, requirement.as_deref(), &diff)
            })();
            let found: Option<Vec<Value>> = answer.as_ref().ok().map(|said| pado_board::check::review_findings(&reviewer, said).into_iter().map(|f| json!({"level": match f.level { pado_board::scoring::Level::Danger => "danger", pado_board::scoring::Level::Warn => "warn", pado_board::scoring::Level::Info => "info", pado_board::scoring::Level::Ok => "ok" }, "rule": f.rule, "text": f.text})).collect());
            host.emit("native-turn-review", json!({"task": task_id, "check": check_id, "reviewer": reviewer, "findings": found, "error": answer.err().map(|e| e.chars().take(300).collect::<String>())}));
        });
        Ok(())
    }
    pub fn request_review(&mut self) {
        // Said plainly that it is about the task's last turn: the folder may well have other changes.
        let no_turn_changes: &str = i18n::t("work.review.turn.no_changes");
        let Some(open) = self.root.clone() else {
            return;
        };
        let open_text = open.to_string_lossy().into_owned();
        // A task in a copy of its own is reviewed there: that is where its changes are. With no
        // task chosen there is no turn to show, only what the folder has not committed.
        let picked = self.active().map(|task| task_place(&*self.host, task, &open_text).map(|place| (task["id"].clone(), task["state"]["nativeSnapshot"].as_str().map(str::to_string), task["state"]["nativeSnapshotEnd"].as_str().map(str::to_string), PathBuf::from(place))));
        let (task_id, snapshot, ended, root) = match picked {
            Some(Ok(found)) => found,
            Some(Err(error)) => {
                self.error = error;
                return;
            }
            None => (Value::Null, None, None, open),
        };
        let host = self.host.clone();
        self.view = View::Review;
        std::thread::spawn(move || {
            let root_text = root.to_string_lossy().into_owned();
            // The files of the turn, so the folder's list below doesn't show them a second time.
            let mut turn: Vec<String> = vec![];
            let result = (|| -> Result<String, String> {
                if task_id.is_null() {
                    return Ok(String::new());
                }
                let snapshot=snapshot.ok_or(i18n::t("work.review.no_checkpoint"))?;
                let changes = pado_core::checkpoint::diff(&*host, &root_text, &snapshot)?;
                // With the folder on record as the turn left it, the turn's files are the ones it
                // changed. What changed only afterwards is not its, and what changed again
                // afterwards is marked.
                let (changes, later) = match &ended {
                    Some(ended) => {
                        let own: Vec<String> = pado_core::checkpoint::between(&*host, &root_text, &snapshot, ended)?.into_iter().map(|change| change.path).collect();
                        let later: Vec<String> = pado_core::checkpoint::diff(&*host, &root_text, ended)?.into_iter().map(|change| change.path).collect();
                        (changes.into_iter().filter(|change| own.contains(&change.path)).collect::<Vec<_>>(), later)
                    }
                    None => (changes, vec![]),
                };
                if changes.is_empty() {
                    return Ok(no_turn_changes.into());
                }
                // Each changed file with its diff: the changed blocks with a few lines around them.
                let files: Vec<Value> = changes.iter().take(REVIEW_FILES).filter(|change| pado_core::places::inside(&root, &root.join(&change.path))).map(|change| {
                    let one = changed_texts(&*host, &root_text, &snapshot, std::slice::from_ref(change));
                    let diff = pado_board::check::diff_text(&one, REVIEW_DIFF);
                    json!({"path": change.path, "status": change.status, "later": later.contains(&change.path), "diff": diff.lines().filter(|l| !l.starts_with("--- ") && !l.starts_with("+++ ")).collect::<Vec<_>>().join("\n")})
                }).collect();
                turn = changes.iter().map(|change| change.path.clone()).collect();
                host.emit("native-review-files", json!({"id": task_id, "files": files}));
                Ok(i18n::tr!("work.review.turn.files", n = changes.len(), v = if changes.len() > REVIEW_FILES { i18n::tr!("work.review.turn.first_only", REVIEW_FILES = REVIEW_FILES) } else { String::new() }))
            })();
            if result.is_err() || result.as_deref() == Ok(no_turn_changes) || task_id.is_null() {
                host.emit("native-review-files", json!({"id": task_id, "files": []}));
            }
            // What the folder has not committed, apart from the turn's files. A folder that is
            // not a repository has nothing to say here.
            let (folder, others) = match pado_core::worktree::uncommitted(&root_text, REVIEW_FILES + turn.len()) {
                Ok((found, total)) => {
                    let files: Vec<Value> = found.iter().filter(|f| !turn.contains(&f.path) && pado_core::places::inside(&root, &root.join(&f.path))).take(REVIEW_FILES).map(|f| {
                        let after = if f.status == "D" { None } else { std::fs::read_to_string(root.join(&f.path)).ok().map(|t| t.chars().take(400_000).collect()) };
                        let one = [pado_board::check::Changed { path: f.path.clone(), before: f.before.clone(), after }];
                        let diff = pado_board::check::diff_text(&one, REVIEW_DIFF);
                        json!({"path": f.path, "status": f.status, "diff": diff.lines().filter(|l| !l.starts_with("--- ") && !l.starts_with("+++ ")).collect::<Vec<_>>().join("\n")})
                    }).collect();
                    (files, total.saturating_sub(found.iter().filter(|f| turn.contains(&f.path)).count()))
                }
                Err(_) => (vec![], 0),
            };
            host.emit("native-folder-changes", json!({"files": folder, "total": others}));
            host.emit(
                "native-review",
                json!({"id":task_id,"text":result.unwrap_or_else(|e|e)}),
            );
        });
    }
    /// What to mark the open file's changed lines against (`line_changes`), read off the UI
    /// thread: the start of the last turn of the task on screen when that turn changed the file,
    /// else the repository's last commit (all of it for a new file). Nothing when neither has
    /// anything to say. `change` is what git says of the file.
    pub fn change_base(&self, path: &Path, change: Option<pado_editor::workspace::Change>) -> std::sync::mpsc::Receiver<Option<(String, crate::line_changes::Base)>> {
        use crate::line_changes::Base;
        use pado_editor::workspace::Change;
        let (send, receive) = std::sync::mpsc::channel();
        let turn = self.active().and_then(|task| {
            let (start, end) = (task["state"]["nativeSnapshot"].as_str()?, task["state"]["nativeSnapshotEnd"].as_str()?);
            let root = self.root.as_ref()?.to_string_lossy().to_string();
            let place = task_place(&*self.host, task, &root).ok()?;
            Some((place, start.to_string(), end.to_string(), task["title"].as_str().unwrap_or("").to_string()))
        });
        let (host, path) = (self.host.clone(), path.to_path_buf());
        std::thread::spawn(move || {
            let from_turn = turn.and_then(|(place, start, end, title)| {
                let rel = path.strip_prefix(&place).ok()?.to_string_lossy().replace('\\', "/");
                // Not in a snapshot (new, or removed) reads as nothing there.
                let before = pado_core::checkpoint::read(&*host, &place, &start, &rel).ok().flatten();
                let after = pado_core::checkpoint::read(&*host, &place, &end, &rel).ok().flatten();
                (before != after).then(|| (before.unwrap_or_default(), Base::Turn(title)))
            });
            let found = from_turn.or_else(|| match change {
                Some(Change::Added) => Some((String::new(), Base::Commit)),
                Some(Change::Modified) => pado_editor::workspace::head_text(&path).map(|text| (text, Base::Commit)),
                _ => None,
            });
            let _ = send.send(found);
        });
        receive
    }
    /// Commits the files the task's last turn changed, and only those, with the task's title as
    /// the message: what "commit" offers once every part is looked at. On another thread (a
    /// repository's hooks can take a while); the answer comes back as `native-turn-committed`.
    pub fn commit_turn(&mut self) -> Result<(), String> {
        if self.committing {
            return Ok(());
        }
        let task = self.active().ok_or(i18n::t("work.review.choose_task"))?;
        let id = task["id"].as_str().unwrap_or("").to_string();
        if self.busy.contains_key(&id) {
            return Err(i18n::t("work.review.revert.busy").into());
        }
        let files: Vec<String> = self.review_files.iter().map(|f| f.path.clone()).collect();
        if files.is_empty() {
            return Err(i18n::t("review.next.commit.nothing").into());
        }
        let open = self.root.as_ref().ok_or(i18n::t("editor.folder.open_first"))?.to_string_lossy().to_string();
        places::check_place(&*self.host, &self.places, &open)?;
        let place = task_place(&*self.host, task, &open)?;
        let message = task["title"].as_str().filter(|t| !t.trim().is_empty()).map(str::to_string).unwrap_or_else(|| i18n::t("review.next.commit.message").to_string());
        self.committing = true;
        self.turn_note.clear();
        let (host, places) = (self.host.clone(), self.places.clone());
        std::thread::spawn(move || {
            let done = board::board_commit(&*host, &places, place, files, message);
            host.emit("native-turn-committed", match done {
                Ok(commit) => json!({"task": id, "commit": commit}),
                Err(error) => json!({"task": id, "error": error.chars().take(300).collect::<String>()}),
            });
        });
        Ok(())
    }
    /// Puts one file of the task's last turn back to how it was before the turn. **Two presses**:
    /// the first says so, the second does it. The folder as it was just before is kept, so the
    /// last one can be taken back (`undo_revert`). Not while the task is working.
    pub fn revert_file(&mut self, path: &str) -> Result<(), String> {
        let task = self.active().ok_or(i18n::t("work.review.choose_task"))?;
        let id = task["id"].as_str().unwrap_or("").to_string();
        if self.busy.contains_key(&id) {
            return Err(i18n::t("work.review.revert.busy_files").into());
        }
        if self.revert_armed.as_deref() != Some(path) {
            self.revert_armed = Some(path.to_string());
            return Ok(());
        }
        let snapshot = task["state"]["nativeSnapshot"].as_str().ok_or(i18n::t("work.tasks.no_start_record"))?.to_string();
        let open = self.root.as_ref().ok_or(i18n::t("editor.folder.open_first"))?.to_string_lossy().to_string();
        places::check_place(&*self.host, &self.places, &open)?;
        let place = task_place(&*self.host, task, &open)?;
        self.revert_armed = None;
        let undo = pado_core::checkpoint::restore_file(&*self.host, &place, &snapshot, path)?;
        self.revert_undo = Some((id, path.to_string(), undo));
        self.candidates_stale = true;
        self.request_review();
        Ok(())
    }
    /// Puts everything the task's last turn changed back to how it was before the turn: changed
    /// files get their old bytes, new ones go, deleted ones return. **Two presses**, like one
    /// file; the folder as it was just before is kept, so it can be taken back (`undo_revert`).
    /// Not while the task is working.
    pub fn revert_turn(&mut self) -> Result<(), String> {
        let task = self.active().ok_or(i18n::t("work.review.choose_task"))?;
        let id = task["id"].as_str().unwrap_or("").to_string();
        if self.busy.contains_key(&id) {
            return Err(i18n::t("work.review.revert.busy").into());
        }
        if self.revert_armed.as_deref() != Some("") {
            self.revert_armed = Some(String::new());
            return Ok(());
        }
        let snapshot = task["state"]["nativeSnapshot"].as_str().ok_or(i18n::t("work.tasks.no_start_record"))?.to_string();
        let ended = task["state"]["nativeSnapshotEnd"].as_str().map(str::to_string);
        let open = self.root.as_ref().ok_or(i18n::t("editor.folder.open_first"))?.to_string_lossy().to_string();
        places::check_place(&*self.host, &self.places, &open)?;
        let place = task_place(&*self.host, task, &open)?;
        self.revert_armed = None;
        // With the turn's end on record only its own files go back: what the user changed
        // elsewhere afterwards stays.
        let back = match ended.as_deref() {
            Some(ended) => {
                let own: Vec<String> = pado_core::checkpoint::between(&*self.host, &place, &snapshot, ended)?.into_iter().map(|change| change.path).collect();
                pado_core::checkpoint::restore_files(&*self.host, &place, &snapshot, &own)?
            }
            None => pado_core::checkpoint::restore(&*self.host, &place, &snapshot)?,
        };
        if !back.files.is_empty() {
            self.note_direct(&id, false, "reverted");
        }
        self.revert_undo = Some((id, String::new(), back.undo));
        self.candidates_stale = true;
        self.request_review();
        Ok(())
    }
    /// Takes the last file put back to how it was before that.
    pub fn undo_revert(&mut self) -> Result<(), String> {
        let (id, path, tree) = self.revert_undo.clone().ok_or(i18n::t("work.review.undo.nothing"))?;
        if self.selected.as_deref() != Some(id.as_str()) {
            return Err(i18n::t("work.review.undo.choose").into());
        }
        if self.busy.contains_key(&id) {
            return Err(i18n::t("work.review.undo.busy").into());
        }
        let open = self.root.as_ref().ok_or(i18n::t("editor.folder.open_first"))?.to_string_lossy().to_string();
        let task = self.active().ok_or(i18n::t("work.tasks.not_found"))?;
        let place = task_place(&*self.host, task, &open)?;
        if path.is_empty() {
            pado_core::checkpoint::restore(&*self.host, &place, &tree)?;
        } else {
            pado_core::checkpoint::restore_file(&*self.host, &place, &tree, &path)?;
        }
        self.revert_undo = None;
        self.candidates_stale = true;
        self.request_review();
        Ok(())
    }
}

/// The review's multibuffer: the turn's changed files as one text (`pado_editor::multibuffer`),
/// with what each file's lines are now. A file open in a tab is changed in that tab's buffer (the
/// shell passes it in) and saved by the tab; the others get a buffer here, and what changes in it
/// is written to disk at once. Made when asked for, dropped when closed.
pub struct Multi {
    /// The task it was made for, and the folder its paths are in.
    pub task: String,
    pub root: PathBuf,
    pub view: MultiBuffer,
    /// Each file's lines as they are now, without their endings: what the rows show.
    lines: Vec<Vec<String>>,
    /// The buffers of files not open in a tab, made when first changed here.
    own: HashMap<PathBuf, Buffer>,
    /// The revision of each file's tab buffer when its rows were last laid out from it.
    seen: HashMap<usize, u64>,
    /// The first row drawn.
    pub top: usize,
    /// The row a jump went to, marked.
    pub target: Option<usize>,
    /// The row whose line is in the input box.
    pub editing: Option<usize>,
    /// The file whose hunk was last put back, and its buffer's revision just after: to take it back.
    pub reverted: Option<(usize, u64)>,
}

fn shown_lines(text: &str) -> Vec<String> {
    hunk::lines(text).into_iter().map(|l| hunk::bare(l).to_string()).collect()
}

impl Multi {
    /// The first row of each changed part, top to bottom.
    pub fn hunk_rows(&self) -> Vec<usize> {
        let mut rows: Vec<usize> = self.view.files().iter().enumerate().flat_map(|(f, file)| (0..file.review().hunks().len()).filter_map(move |h| self.view.hunk_row(f, h))).collect();
        rows.sort_unstable();
        rows
    }
    /// Goes to the next changed part after the one marked (or the one before it), round the end:
    /// it is marked and drawn near the top. Its row.
    pub fn step_hunk(&mut self, forward: bool) -> Option<usize> {
        let rows = self.hunk_rows();
        let at = self.target;
        let next = if forward {
            rows.iter().copied().find(|r| at.is_none_or(|t| *r > t)).or_else(|| rows.first().copied())
        } else {
            rows.iter().rev().copied().find(|r| at.is_some_and(|t| *r < t)).or_else(|| rows.last().copied())
        }?;
        self.target = Some(next);
        // A line or two above it stays in sight.
        self.top = next.saturating_sub(2);
        Some(next)
    }
    pub fn new(task: &str, root: &Path, sources: Vec<Source>) -> Multi {
        let lines = sources.iter().take(multibuffer::MAX_FILES).map(|s| if s.base.len().max(s.current.len()) > multibuffer::MAX_FILE_BYTES { vec![] } else { shown_lines(&s.current) }).collect();
        Multi { task: task.into(), root: root.into(), view: MultiBuffer::new(sources), lines, own: HashMap::new(), seen: HashMap::new(), top: 0, target: None, editing: None, reverted: None }
    }
    /// The path of file `file` as the folder names it.
    pub fn name(&self, file: usize) -> String {
        let path = self.view.files()[file].path();
        path.strip_prefix(&self.root).unwrap_or(path).to_string_lossy().replace('\\', "/")
    }
    /// What a row shows: a line now, or a line the change took out.
    pub fn row_text(&self, row: usize) -> Option<&str> {
        match *self.view.rows().get(row)? {
            Row::Line { file, line } => self.lines.get(file)?.get(line).map(String::as_str),
            Row::Removed { file, hunk: h, index } => self.view.files()[file].review().hunks().get(h)?.old_lines.get(index).map(|l| hunk::bare(l)),
            _ => None,
        }
    }
    /// The file a row belongs to, and where it is on disk.
    pub fn file_at(&self, row: usize) -> Option<(usize, PathBuf)> {
        let file = self.view.rows().get(row)?.file();
        Some((file, self.view.files()[file].path().to_path_buf()))
    }
    /// Shows the place a report line points at: `path` as the folder names it, line `line`
    /// counted from 1. A line not shown goes to the file's nearest hunk, else to its name. False
    /// when the file has no part here.
    pub fn jump(&mut self, path: &str, line: u32) -> bool {
        let want = path.replace('\\', "/");
        let want = want.trim_start_matches("./");
        let Some(file) = (0..self.view.files().len()).find(|&f| self.name(f) == want) else { return false };
        let line = (line as usize).saturating_sub(1);
        let hunks = self.view.files()[file].review().hunks();
        let nearest = (0..hunks.len()).min_by_key(|&h| hunks[h].new_range.start.abs_diff(line)).and_then(|h| self.view.hunk_row(file, h));
        let header = self.view.rows().iter().position(|r| *r == Row::Header { file });
        let Some(row) = self.view.row_of(file, line).or(nearest).or(header) else { return false };
        self.target = Some(row);
        self.top = row.saturating_sub(5);
        true
    }
    /// File `file` is open in a tab whose buffer is `tab`: when it changed since its rows were
    /// laid out, they are laid out again from it, and true comes back (rows may have moved).
    pub fn sync(&mut self, file: usize, tab: &Buffer) -> bool {
        if file >= self.lines.len() || self.seen.get(&file) == Some(&tab.revision()) {
            return false;
        }
        let before = self.view.rows().to_vec();
        self.view.refresh(file, tab);
        self.took(file, true, tab.text().to_string(), tab.revision()).ok();
        before != self.view.rows()
    }
    /// The buffer file `file` is changed in: its tab's, else one of its own, made from the file
    /// on disk.
    fn buffer<'a>(own: &'a mut HashMap<PathBuf, Buffer>, path: &Path, tab: Option<&'a mut Buffer>) -> &'a mut Buffer {
        match tab {
            Some(tab) => tab,
            None => own.entry(path.to_path_buf()).or_insert_with(|| Buffer::from_text(&std::fs::read_to_string(path).unwrap_or_default())),
        }
    }
    /// File `file`'s buffer now holds `text`: the rows show it, and a buffer of its own is
    /// written to disk (a tab's is saved by the tab).
    fn took(&mut self, file: usize, in_tab: bool, text: String, revision: u64) -> Result<(), String> {
        if in_tab {
            self.seen.insert(file, revision);
        } else {
            std::fs::write(self.view.files()[file].path(), &text).map_err(|e| i18n::tr!("work.review.write_failed", v = self.name(file), e = e))?;
        }
        self.lines[file] = shown_lines(&text);
        Ok(())
    }
    /// Gives up changing the line in the input box. True when one was being changed.
    pub fn leave_row(&mut self) -> bool {
        self.editing.take().is_some()
    }
    /// Accepts hunk `hunk` of file `file`: the text before takes it, so it no longer shows as a
    /// change. Nothing on disk changes, so there is nothing to undo.
    pub fn accept(&mut self, file: usize, hunk: usize) -> bool {
        self.view.accept(file, hunk)
    }
    /// Puts hunk `hunk` of file `file` back as it was, as one edit its buffer's undo takes back.
    /// When that was a tab's buffer, what its parser needs to hear comes back.
    pub fn revert(&mut self, file: usize, hunk: usize, tab: Option<&mut Buffer>) -> Result<Option<Done>, String> {
        let in_tab = tab.is_some();
        let path = self.view.files().get(file).ok_or(i18n::t("work.review.no_file"))?.path().to_path_buf();
        let buffer = Self::buffer(&mut self.own, &path, tab);
        let done = self.view.revert(file, hunk, buffer).ok_or(i18n::t("work.review.hunk_changed"))?;
        let (text, revision) = (buffer.text().to_string(), buffer.revision());
        self.reverted = Some((file, revision));
        self.took(file, in_tab, text, revision)?;
        Ok(in_tab.then_some(done))
    }
    /// Takes back the hunk put back last, when its file hasn't changed since.
    pub fn undo(&mut self, tab: Option<&mut Buffer>) -> Result<Option<Done>, String> {
        let (file, after) = self.reverted.take().ok_or(i18n::t("work.review.undo.no_hunk"))?;
        let in_tab = tab.is_some();
        let path = self.view.files()[file].path().to_path_buf();
        let buffer = Self::buffer(&mut self.own, &path, tab);
        if buffer.revision() != after {
            return Err(i18n::t("work.review.undo.changed_since").into());
        }
        let done = buffer.undo().ok_or(i18n::t("work.review.undo.no_hunk"))?;
        self.view.refresh(file, buffer);
        let (text, revision) = (buffer.text().to_string(), buffer.revision());
        self.took(file, in_tab, text, revision)?;
        Ok(in_tab.then_some(done))
    }
    /// Puts `text` in place of the line row `row` shows, in its file's buffer.
    pub fn edit_row(&mut self, row: usize, text: &str, tab: Option<&mut Buffer>) -> Result<Option<Done>, String> {
        if text.contains('\n') {
            return Err(i18n::t("work.review.edit.one_line").into());
        }
        let (file, path) = self.file_at(row).ok_or(i18n::t("work.review.edit.no_line"))?;
        let in_tab = tab.is_some();
        let buffer = Self::buffer(&mut self.own, &path, tab);
        let range = multibuffer::Pos { row, col: 0 }..multibuffer::Pos { row, col: usize::MAX };
        let done = self.view.edit(range, text, |_| Some(&mut *buffer)).map_err(|refused| match refused {
            multibuffer::Refused::ReadOnly => i18n::t("work.review.edit.read_only").to_string(),
            multibuffer::Refused::AcrossParts => i18n::t("work.review.edit.across").to_string(),
            multibuffer::Refused::NoBuffer => i18n::t("work.review.edit.no_buffer").to_string(),
        })?;
        let (text, revision) = (buffer.text().to_string(), buffer.revision());
        self.editing = None;
        self.took(file, in_tab, text, revision)?;
        Ok(in_tab.then_some(done))
    }
}

impl Workspace {
    /// Opens the selected task's last turn as one multibuffer: each changed file, compared with
    /// what it was before the turn. Files too large and past the limit are said so, not shown.
    pub fn open_multibuffer(&mut self) -> Result<(), String> {
        let task = self.active().ok_or(i18n::t("work.review.choose_task"))?;
        let id = task["id"].as_str().unwrap_or("").to_string();
        let snapshot = task["state"]["nativeSnapshot"].as_str().ok_or(i18n::t("work.tasks.no_start_record"))?.to_string();
        let ended = task["state"]["nativeSnapshotEnd"].as_str().map(str::to_string);
        let open = self.root.as_ref().ok_or(i18n::t("editor.folder.open_first"))?.to_string_lossy().to_string();
        let place = task_place(&*self.host, task, &open)?;
        let root = PathBuf::from(&place);
        let mut changes = pado_core::checkpoint::diff(&*self.host, &place, &snapshot)?;
        // As in the list above it: with the turn's end on record, only the turn's own files.
        if let Some(ended) = ended {
            let own: Vec<String> = pado_core::checkpoint::between(&*self.host, &place, &snapshot, &ended)?.into_iter().map(|change| change.path).collect();
            changes.retain(|change| own.contains(&change.path));
        }
        let sources = changes.iter().filter(|change| pado_core::places::inside(&root, &root.join(&change.path))).filter_map(|change| {
            let path = root.join(&change.path);
            let base = if change.status == "A" { String::new() } else { pado_core::checkpoint::read(&*self.host, &place, &snapshot, &change.path).ok().flatten()? };
            let current = if change.status == "D" { String::new() } else { std::fs::read_to_string(&path).ok()? };
            Some(Source { path, base, current })
        }).collect();
        self.multibuffer = Some(Multi::new(&id, &root, sources));
        self.view = View::Review;
        Ok(())
    }
    pub fn close_multibuffer(&mut self) {
        self.multibuffer = None;
    }
    /// The multibuffer's task is working: its files are not changed from here.
    pub fn multi_busy(&self) -> bool {
        self.multibuffer.as_ref().is_some_and(|m| self.busy.contains_key(&m.task))
    }
    /// A line of the multibuffer is in the input box, being changed.
    pub fn editing_row(&self) -> bool {
        self.multibuffer.as_ref().is_some_and(|m| m.editing.is_some())
    }
    /// The input box was left: a multibuffer line being changed is given up. True when one was.
    pub fn leave_row(&mut self) -> bool {
        self.multibuffer.as_mut().is_some_and(Multi::leave_row)
    }
}

#[cfg(test)]
mod commit_tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git").current_dir(dir).args(args).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// The turn's files are committed with the task's title; another change in the folder is not.
    #[test]
    fn committing_a_turn_takes_its_files_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("pado-commit-turn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        git(&dir, &["init", "-q"]);
        git(&dir, &["config", "user.name", "Pado Test"]);
        git(&dir, &["config", "user.email", "test@example.com"]);
        std::fs::write(dir.join("cart.py"), "a\n").unwrap();
        std::fs::write(dir.join("other.txt"), "x\n").unwrap();
        git(&dir, &["add", "-A"]);
        git(&dir, &["commit", "-q", "-m", "start"]);
        std::fs::write(dir.join("cart.py"), "a\nb\n").unwrap();
        std::fs::write(dir.join("other.txt"), "x\ny\n").unwrap();
        let mut w = Workspace::new(None).unwrap();
        w.set_root(dir.clone()).unwrap();
        let root = w.root.clone().unwrap().to_string_lossy().to_string();
        // Nothing on screen to commit: said so, nothing started.
        w.tasks = vec![json!({"id": "t1", "title": "empty cart", "agent": {"cwd": root}, "state": {}})];
        w.selected = Some("t1".into());
        assert!(w.commit_turn().is_err() && !w.committing);
        w.review_files = vec![ReviewFile { path: "cart.py".into(), status: "M".into(), diff: String::new(), later: false }];
        w.commit_turn().unwrap();
        assert!(w.committing);
        for _ in 0..200 {
            // The folder's own load comes back too, and puts its tasks in: ours stays chosen.
            w.poll();
            if !w.committing {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(!w.committing && w.error.is_empty(), "{}", w.error);
        assert!(!w.turn_note.is_empty());
        assert_eq!(git(&dir, &["log", "-1", "--format=%s"]), "empty cart");
        assert_eq!(git(&dir, &["status", "--porcelain"]), "M other.txt");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod multi_tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pado-w5-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        dir
    }
    fn source(root: &Path, name: &str, base: &str, current: &str) -> Source {
        std::fs::write(root.join(name), current).unwrap();
        Source { path: root.join(name), base: base.into(), current: current.into() }
    }

    #[test]
    fn keys_go_from_one_changed_part_to_the_next_round_the_end() {
        let root = folder("step");
        let a = source(&root, "src/a.rs", "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n", "1\nTWO\n3\n4\n5\n6\n7\n8\nNINE\n10\n");
        let b = source(&root, "b.txt", "x\n", "x\ny\n");
        let mut m = Multi::new("t", &root, vec![a, b]);
        let rows = m.hunk_rows();
        assert_eq!(rows.len(), 3);
        assert_eq!(m.step_hunk(true), Some(rows[0]));
        assert_eq!(m.step_hunk(true), Some(rows[1]));
        assert_eq!((m.target, m.top), (Some(rows[1]), rows[1] - 2));
        assert_eq!(m.step_hunk(true), Some(rows[2]));
        assert_eq!(m.step_hunk(true), Some(rows[0]));
        assert_eq!(m.step_hunk(false), Some(rows[2]));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rows_name_their_files_and_lines_and_a_jump_finds_them() {
        let root = folder("map");
        let a = source(&root, "src/a.rs", "하나\r\n둘\r\n셋\r\n", "하나\r\n둘!\r\n셋\r\n");
        let b = source(&root, "b.txt", "x\n", "x\ny\n");
        let m = Multi::new("t", &root, vec![a, b]);
        assert_eq!((m.name(0), m.name(1)), ("src/a.rs".to_string(), "b.txt".to_string()));
        let rows = m.view.rows().to_vec();
        assert_eq!(rows[0], Row::Header { file: 0 });
        // The changed line is shown as it was (taken out) and as it is, without its CRLF.
        let removed = rows.iter().position(|r| matches!(r, Row::Removed { file: 0, .. })).unwrap();
        assert_eq!(m.row_text(removed), Some("둘"));
        let now = m.view.row_of(0, 1).unwrap();
        assert_eq!(m.row_text(now), Some("둘!"));
        assert_eq!(m.file_at(now).unwrap().0, 0);
        let mut m = m;
        assert!(m.jump("src/a.rs", 2));
        assert_eq!(m.target, Some(now));
        assert!(m.jump(".\\src\\a.rs", 2) && m.target == Some(now));
        assert!(m.jump("b.txt", 2));
        assert_eq!(m.row_text(m.target.unwrap()), Some("y"));
        // A line far from any hunk goes to the nearest one; a file not in the review, nowhere.
        assert!(m.jump("src/a.rs", 900));
        assert_eq!(m.view.hunk_at(m.target.unwrap()).map(|(f, _)| f), Some(0));
        assert!(!m.jump("nope.rs", 1));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn accepting_keeps_the_file_and_reverting_writes_it_back_and_undo_takes_that_back() {
        let root = folder("hunks");
        let a = source(&root, "a.txt", "1\r\n2\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8\r\n9\r\n10\r\n", "1\r\nzwei\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8\r\nneun\r\n10\r\n");
        let mut m = Multi::new("t", &root, vec![a]);
        assert_eq!(m.view.files()[0].review().hunks().len(), 2);
        assert!(m.accept(0, 0));
        assert_eq!(m.view.files()[0].review().hunks().len(), 1);
        assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "1\r\nzwei\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8\r\nneun\r\n10\r\n");
        // Not open in a tab: put back in a buffer of its own and on disk, CRLF kept.
        assert!(m.revert(0, 0, None).unwrap().is_none());
        assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "1\r\nzwei\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8\r\n9\r\n10\r\n");
        assert!(m.view.files()[0].review().hunks().is_empty());
        m.undo(None).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "1\r\nzwei\r\n3\r\n4\r\n5\r\n6\r\n7\r\n8\r\nneun\r\n10\r\n");
        assert_eq!(m.view.files()[0].review().hunks().len(), 1);
        assert!(m.undo(None).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_tab_buffer_is_changed_in_place_and_not_written() {
        let root = folder("tab");
        let a = source(&root, "a.txt", "a\nb\nc\n", "a\nB\nc\n");
        let mut m = Multi::new("t", &root, vec![a]);
        let mut tab = Buffer::from_text("a\nB\nc\n");
        // Typed in the multibuffer: the tab's buffer takes it, the disk waits for the tab's save.
        let row = m.view.row_of(0, 1).unwrap();
        m.editing = Some(row);
        assert!(m.edit_row(row, "한글", Some(&mut tab)).unwrap().is_some());
        assert_eq!(tab.text().to_string(), "a\n한글\nc\n");
        assert_eq!(std::fs::read_to_string(root.join("a.txt")).unwrap(), "a\nB\nc\n");
        assert_eq!((m.editing, m.row_text(m.view.row_of(0, 1).unwrap())), (None, Some("한글")));
        // Typed in the tab: the rows follow it.
        tab.edit(0..1, "A");
        m.sync(0, &tab);
        assert!(!m.sync(0, &tab), "nothing new the second time");
        assert_eq!(m.row_text(m.view.row_of(0, 0).unwrap()), Some("A"));
        // Put back in the tab (the two lines next to each other are one hunk), then undone there
        // by one step.
        assert_eq!(m.view.files()[0].review().hunks().len(), 1);
        m.revert(0, 0, Some(&mut tab)).unwrap();
        assert_eq!(tab.text().to_string(), "a\nb\nc\n");
        assert!(m.view.files()[0].review().hunks().is_empty());
        m.undo(Some(&mut tab)).unwrap();
        assert_eq!(tab.text().to_string(), "A\n한글\nc\n");
        // A removed line, or a file's name, can't be typed in.
        let removed = m.view.rows().iter().position(|r| matches!(r, Row::Removed { .. })).unwrap();
        assert!(m.edit_row(removed, "x", Some(&mut tab)).is_err());
        assert!(m.edit_row(0, "x", Some(&mut tab)).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_change_to_a_tab_moves_its_revision_and_a_refused_one_does_not() {
        // The shell drops a suggestion when the tab's revision moved (`edited_from_multi`): every
        // change from here must move it, and one refused must leave it, or the suggestion stays.
        let root = folder("revision");
        let a = source(&root, "a.txt", "a\nb\nc\n", "a\nB\nc\n");
        let mut m = Multi::new("t", &root, vec![a]);
        let mut tab = Buffer::from_text("a\nB\nc\n");
        let row = m.view.row_of(0, 1).unwrap();
        let before = tab.revision();
        m.edit_row(row, "x", Some(&mut tab)).unwrap();
        assert_ne!(tab.revision(), before, "typed in a row");
        let before = tab.revision();
        m.revert(0, 0, Some(&mut tab)).unwrap();
        assert_ne!(tab.revision(), before, "a hunk put back");
        let before = tab.revision();
        m.undo(Some(&mut tab)).unwrap();
        assert_ne!(tab.revision(), before, "the hunk taken back");
        let before = tab.revision();
        assert!(m.edit_row(0, "x", Some(&mut tab)).is_err());
        assert!(m.edit_row(row, "two\nlines", Some(&mut tab)).is_err());
        assert_eq!(tab.revision(), before, "refused");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn leaving_the_box_gives_up_the_line_being_changed() {
        let root = folder("leave");
        let a = source(&root, "a.txt", "a
", "b
");
        let mut m = Multi::new("t", &root, vec![a]);
        m.editing = m.view.row_of(0, 0);
        assert!(m.leave_row());
        // Nothing is being changed now: Enter in the box goes where it usually goes.
        assert_eq!(m.editing, None);
        assert!(!m.leave_row());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn past_the_limits_files_are_named_not_shown() {
        let root = folder("limits");
        let mut sources: Vec<Source> = (0..multibuffer::MAX_FILES + 2).map(|i| Source { path: root.join(format!("f{i}.txt")), base: "a\n".into(), current: "b\n".into() }).collect();
        sources[0].current = "x".repeat(multibuffer::MAX_FILE_BYTES + 1);
        let m = Multi::new("t", &root, sources);
        assert_eq!((m.view.files().len(), m.view.left_out().len()), (multibuffer::MAX_FILES, 2));
        assert!(matches!(m.view.rows()[1], Row::TooLarge { file: 0, .. }));
        assert_eq!(m.row_text(1), None);
        let _ = std::fs::remove_dir_all(&root);
    }
}
