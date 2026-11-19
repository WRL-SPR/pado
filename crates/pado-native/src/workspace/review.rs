//! Looking at a task's last turn: another agent's read, its tests again, and putting files back.
use super::*;

impl Workspace {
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
        let check_id = self.can_retest(id).ok_or("지금은 테스트를 다시 돌릴 수 없어요")?;
        let root = self.root.as_ref().ok_or("폴더를 먼저 열어 주세요")?.to_string_lossy().to_string();
        places::check_place(&*self.host, &self.places, &root)?;
        let task = self.tasks.iter().find(|t| t["id"] == id).ok_or("작업을 찾지 못했어요")?;
        let place = task_place(&*self.host, task, &root)?;
        if pado_core::testrun::info(&*self.host, &place).command.is_none() {
            return Err("확인해 둔 테스트 명령이 없어요. 설정에서 테스트 명령을 먼저 확인해 주세요".into());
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
        let (check_id, who) = self.reviewers_for(id).ok_or("지금은 교차 검토를 받을 수 없어요")?;
        if !who.contains(&reviewer) {
            return Err("이 작업을 한 에이전트와 다른 회사의 에이전트만 검토할 수 있어요".into());
        }
        let root = self.root.as_ref().ok_or("폴더를 먼저 열어 주세요")?.to_string_lossy().to_string();
        places::check_place(&*self.host, &self.places, &root)?;
        let task = self.tasks.iter_mut().find(|t| t["id"] == id).ok_or("작업을 찾지 못했어요")?;
        let place = task_place(&*self.host, task, &root)?;
        let check = task["state"]["items"].as_array_mut().and_then(|items| items.iter_mut().find(|i| i["id"] == check_id.as_str())).ok_or("차례 검사를 찾지 못했어요")?;
        let tree = check["tree"].as_str().unwrap_or("").to_string();
        check["review"] = json!({"state": "running", "reviewer": reviewer});
        self.reviewing = Some(id.to_string());
        let (host, task_id, reviewer) = (self.host.clone(), id.to_string(), reviewer.to_string());
        std::thread::spawn(move || {
            let answer = (|| -> Result<String, String> {
                let changed = pado_core::checkpoint::diff(&*host, &place, &tree)?;
                if changed.is_empty() {
                    return Err("그 차례의 변경이 지금은 남아 있지 않아요".into());
                }
                let diff = pado_board::check::diff_text(&changed_texts(&*host, &place, &tree, &changed), pado_core::crossreview::DIFF_LIMIT);
                pado_core::crossreview::run(&place, &reviewer, &diff)
            })();
            let found: Option<Vec<Value>> = answer.as_ref().ok().map(|said| pado_board::check::review_findings(&reviewer, said).into_iter().map(|f| json!({"level": match f.level { pado_board::scoring::Level::Danger => "danger", pado_board::scoring::Level::Warn => "warn", pado_board::scoring::Level::Info => "info", pado_board::scoring::Level::Ok => "ok" }, "rule": f.rule, "text": f.text})).collect());
            host.emit("native-turn-review", json!({"task": task_id, "check": check_id, "reviewer": reviewer, "findings": found, "error": answer.err().map(|e| e.chars().take(300).collect::<String>())}));
        });
        Ok(())
    }
    pub fn request_review(&mut self) {
        // Said plainly that it is about the task's last turn: the folder may well have other changes.
        const NO_TURN_CHANGES: &str = "이 작업의 마지막 차례에 바뀐 파일이 없어요";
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
                let snapshot=snapshot.ok_or("이 작업에는 네이티브 체크포인트가 없어요. 기존 기록은 원본 앱에서 검토해 주세요")?;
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
                    return Ok(NO_TURN_CHANGES.into());
                }
                // Each changed file with its diff: the changed blocks with a few lines around them.
                let files: Vec<Value> = changes.iter().take(REVIEW_FILES).filter(|change| pado_core::places::inside(&root, &root.join(&change.path))).map(|change| {
                    let one = changed_texts(&*host, &root_text, &snapshot, std::slice::from_ref(change));
                    let diff = pado_board::check::diff_text(&one, REVIEW_DIFF);
                    json!({"path": change.path, "status": change.status, "later": later.contains(&change.path), "diff": diff.lines().filter(|l| !l.starts_with("--- ") && !l.starts_with("+++ ")).collect::<Vec<_>>().join("\n")})
                }).collect();
                turn = changes.iter().map(|change| change.path.clone()).collect();
                host.emit("native-review-files", json!({"id": task_id, "files": files}));
                Ok(format!("이 차례에 바뀐 파일 {}개{}", changes.len(), if changes.len() > REVIEW_FILES { format!(" · 앞의 {REVIEW_FILES}개만 보여요") } else { String::new() }))
            })();
            if result.is_err() || result.as_deref() == Ok(NO_TURN_CHANGES) || task_id.is_null() {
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
    /// Puts one file of the task's last turn back to how it was before the turn. **Two presses**:
    /// the first says so, the second does it. The folder as it was just before is kept, so the
    /// last one can be taken back (`undo_revert`). Not while the task is working.
    pub fn revert_file(&mut self, path: &str) -> Result<(), String> {
        let task = self.active().ok_or("작업을 먼저 골라 주세요")?;
        let id = task["id"].as_str().unwrap_or("").to_string();
        if self.busy.contains_key(&id) {
            return Err("일하는 중인 작업의 파일은 되돌릴 수 없어요. 먼저 멈춰 주세요".into());
        }
        if self.revert_armed.as_deref() != Some(path) {
            self.revert_armed = Some(path.to_string());
            return Ok(());
        }
        let snapshot = task["state"]["nativeSnapshot"].as_str().ok_or("이 작업에는 시작할 때의 기록이 없어요")?.to_string();
        let open = self.root.as_ref().ok_or("폴더를 먼저 열어 주세요")?.to_string_lossy().to_string();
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
        let task = self.active().ok_or("작업을 먼저 골라 주세요")?;
        let id = task["id"].as_str().unwrap_or("").to_string();
        if self.busy.contains_key(&id) {
            return Err("일하는 중인 작업은 되돌릴 수 없어요. 먼저 멈춰 주세요".into());
        }
        if self.revert_armed.as_deref() != Some("") {
            self.revert_armed = Some(String::new());
            return Ok(());
        }
        let snapshot = task["state"]["nativeSnapshot"].as_str().ok_or("이 작업에는 시작할 때의 기록이 없어요")?.to_string();
        let ended = task["state"]["nativeSnapshotEnd"].as_str().map(str::to_string);
        let open = self.root.as_ref().ok_or("폴더를 먼저 열어 주세요")?.to_string_lossy().to_string();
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
        let (id, path, tree) = self.revert_undo.clone().ok_or("되돌린 것이 없어요")?;
        if self.selected.as_deref() != Some(id.as_str()) {
            return Err("되돌린 작업을 골라 주세요".into());
        }
        if self.busy.contains_key(&id) {
            return Err("일하는 중인 작업의 파일은 건드릴 수 없어요. 먼저 멈춰 주세요".into());
        }
        let open = self.root.as_ref().ok_or("폴더를 먼저 열어 주세요")?.to_string_lossy().to_string();
        let task = self.active().ok_or("작업을 찾지 못했어요")?;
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
