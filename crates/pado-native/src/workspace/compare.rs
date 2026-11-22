//! A comparison checks its candidates by itself: when a candidate's turn has ended, the project's
//! confirmed tests run where it worked (when its turn check has no run yet), and another vendor's
//! agent reads what it changed, read-only (when its check has no review yet). What they find goes
//! into the turn check, as the user's own "test again" and "have it read" do, so the scorecard
//! and the one ahead are filled without anyone asking.
//!
//! A cross review uses that agent's account, so at most [`AT_ONCE`] candidates are checked at a
//! time, each turn check once, and the number started is kept for the screen. The setting
//! [`AUTO_CHECK_KEY`] turns it off.
use std::collections::HashSet;

use super::*;
use pado_board::scoring;

/// `settings.json`: whether a comparison checks its candidates by itself (on unless set false).
pub const AUTO_CHECK_KEY: &str = "pado.compare.autoCheck";
/// How many candidates are checked at the same time.
pub const AT_ONCE: usize = 2;

/// Whether comparisons check their candidates by themselves.
pub fn auto_check_on(data: &Path) -> bool {
    crate::theme::setting(data, AUTO_CHECK_KEY).and_then(|v| v.as_bool()).unwrap_or(true)
}

/// The checks this window started by itself.
#[derive(Default, Debug)]
pub struct AutoChecks {
    /// The tasks being checked now.
    pub running: Vec<String>,
    /// Turn checks already taken up, (task, check): one that failed is not tried again and again.
    tried: HashSet<(String, String)>,
    /// How many test runs and cross reviews were started; the reviews used the other agent's account.
    pub tests: u32,
    pub reviews: u32,
}

/// One candidate's check to do: where it worked, the folder as its turn found it, and what to run.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub task: String,
    pub check: String,
    pub place: String,
    pub tree: String,
    pub test: bool,
    pub reviewer: Option<&'static str>,
    /// What the user asked the candidate, for the reviewer to read its diff against.
    pub asked: Option<String>,
}

/// The checks to start now, within [`AT_ONCE`]: for each idle candidate of an undecided
/// comparison, its last turn check, when it has no test run (and `has_tests` says the place has a
/// confirmed command) or no cross review (and another vendor's agent is `ready`).
pub(super) fn plan(tasks: &[Value], auto: &AutoChecks, busy: &dyn Fn(&str) -> bool, ready: &dyn Fn(&str) -> bool, place_of: &dyn Fn(&Value) -> Option<String>, has_tests: &dyn Fn(&str) -> bool) -> Vec<Job> {
    let mut jobs = vec![];
    for task in tasks.iter().filter(|t| t["compare"]["group"].is_string() && t["compare"]["chosen"].is_null() && t["worktree"]["state"] != "removed") {
        if auto.running.len() + jobs.len() >= AT_ONCE {
            break;
        }
        let Some(id) = task["id"].as_str() else { continue };
        if busy(id) || auto.running.iter().any(|r| r == id) || matches!(task["state"]["status"].as_str(), Some("running" | "starting" | "waiting")) {
            continue;
        }
        let Some(check) = task["state"]["items"].as_array().and_then(|items| items.iter().rev().find(|i| i["kind"] == "check")) else { continue };
        let (Some(check_id), Some(tree)) = (check["id"].as_str(), check["tree"].as_str()) else { continue };
        if auto.tried.contains(&(id.to_string(), check_id.to_string())) {
            continue;
        }
        let Some(place) = place_of(task) else { continue };
        let kind = task["agent"]["kind"].as_str().unwrap_or("");
        let reviewer = if check["review"]["state"].is_null() { ["claude", "codex"].into_iter().find(|r| *r != kind && ready(r)) } else { None };
        let test = check["test"].is_null() && has_tests(&place);
        if test || reviewer.is_some() {
            jobs.push(Job { task: id.into(), check: check_id.into(), place, tree: tree.into(), test, reviewer, asked: super::review::asked(task) });
        }
    }
    jobs
}

/// Does one job: the tests, then the cross review, `review` being the reviewer
/// (`crossreview::run` in the app). What came of it, as the event the window takes it in by.
/// Runs programs: off the UI thread.
pub(super) fn run_job(host: &dyn pado_core::Host, job: &Job, review: &dyn Fn(&str, &str, Option<&str>, &str) -> Result<String, String>) -> Value {
    let test = job.test.then(|| match pado_core::testrun::run(host, &job.place) {
        Ok(run) => json!({"state": "done", "command": run.command, "success": run.success, "seconds": run.seconds, "output": tail(&run.output, CHECK_OUTPUT), "timedOut": run.timed_out}),
        Err(error) => json!({"state": "error", "message": error.chars().take(300).collect::<String>()}),
    });
    let mut done = json!({"task": job.task, "check": job.check, "test": test});
    if let Some(reviewer) = job.reviewer {
        let answer = (|| -> Result<String, String> {
            let changed = pado_core::checkpoint::diff(host, &job.place, &job.tree)?;
            if changed.is_empty() {
                return Err(i18n::t("work.review.turn.gone").into());
            }
            let diff = pado_board::check::diff_text(&changed_texts(host, &job.place, &job.tree, &changed), pado_core::crossreview::DIFF_LIMIT);
            review(&job.place, reviewer, job.asked.as_deref(), &diff)
        })();
        let found: Option<Vec<Value>> = answer.as_ref().ok().map(|said| pado_board::check::review_findings(reviewer, said).into_iter().map(|f| json!({"level": level_name(f.level), "rule": f.rule, "text": f.text})).collect());
        done["reviewer"] = json!(reviewer);
        done["findings"] = json!(found);
        done["error"] = json!(answer.err().map(|e| e.chars().take(300).collect::<String>()));
    }
    done
}

fn level_name(level: scoring::Level) -> &'static str {
    match level {
        scoring::Level::Danger => "danger",
        scoring::Level::Warn => "warn",
        scoring::Level::Info => "info",
        scoring::Level::Ok => "ok",
    }
}

/// Puts what [`run_job`] found into the task's turn check, as a test run and a cross review asked
/// for by hand are put there.
pub(super) fn apply(task: &mut Value, done: &Value) {
    let Some(check) = task["state"]["items"].as_array_mut().and_then(|items| items.iter_mut().find(|i| i["kind"] == "check" && i["id"] == done["check"])) else { return };
    if done["test"].is_object() {
        check["test"] = done["test"].clone();
    }
    let Some(reviewer) = done["reviewer"].as_str() else { return };
    match done["findings"].as_array() {
        Some(found) => {
            let rule = format!("review-{reviewer}");
            let mut all: Vec<Value> = check["findings"].as_array().cloned().unwrap_or_default().into_iter().filter(|f| f["rule"] != rule.as_str()).collect();
            all.extend(found.iter().cloned());
            check["findings"] = json!(all);
            check["review"] = json!({"state": "done", "reviewer": reviewer, "auto": true});
        }
        None => check["review"] = json!({"state": "error", "reviewer": reviewer, "message": done["error"], "auto": true}),
    }
}

/// A candidate's turn checks, oldest first, as the scorecard counts them: their signals and how
/// the tests went after each.
pub(super) fn turn_checks(task: Option<&Value>) -> Vec<scoring::Check> {
    task.and_then(|t| t["state"]["items"].as_array()).into_iter().flatten().filter(|i| i["kind"] == "check").map(|i| scoring::Check {
        findings: i["findings"].as_array().into_iter().flatten().map(|f| scoring::Finding { level: match f["level"].as_str() { Some("danger") => scoring::Level::Danger, Some("warn") => scoring::Level::Warn, Some("ok") => scoring::Level::Ok, _ => scoring::Level::Info }, rule: f["rule"].as_str().unwrap_or("").into(), text: f["text"].as_str().unwrap_or("").into() }).collect(),
        tests: (i["test"]["state"] == "done").then(|| scoring::TestRun { success: i["test"]["success"] == true, timed_out: i["test"]["timedOut"] == true }),
        reviewed: i["review"]["state"] == "done",
    }).collect()
}

impl Workspace {
    /// Starts the checks a comparison's candidates are due, when the setting allows: called when
    /// something about the candidates changed. Each job runs on a thread of its own.
    pub fn auto_check(&mut self) {
        if !self.tasks.iter().any(|t| t["compare"]["group"].is_string()) || !auto_check_on(&self.host.data) {
            return;
        }
        let Some(root) = self.root.as_ref().map(|r| r.to_string_lossy().to_string()) else { return };
        if places::check_place(&*self.host, &self.places, &root).is_err() {
            return;
        }
        let host = self.host.clone();
        let jobs = plan(
            &self.tasks,
            &self.auto_checks,
            &|id| self.busy.contains_key(id),
            &|kind| self.installed.iter().any(|(id, ready)| id == kind && *ready),
            &|task| task_place(&*host, task, &root).ok(),
            &|place| pado_core::testrun::info(&*host, place).command.is_some(),
        );
        for job in jobs {
            self.auto_checks.tried.insert((job.task.clone(), job.check.clone()));
            self.auto_checks.running.push(job.task.clone());
            self.auto_checks.tests += u32::from(job.test);
            if let Some(reviewer) = job.reviewer {
                self.auto_checks.reviews += 1;
                // Asked for: the hand-made review isn't offered for it meanwhile (`reviewers_for`).
                if let Some(check) = self.tasks.iter_mut().find(|t| t["id"] == job.task.as_str()).and_then(|t| t["state"]["items"].as_array_mut()).and_then(|items| items.iter_mut().find(|i| i["id"] == job.check.as_str())) {
                    check["review"] = json!({"state": "running", "reviewer": reviewer, "auto": true});
                }
            }
            let host = self.host.clone();
            std::thread::spawn(move || {
                let done = run_job(&*host, &job, &|place, reviewer, asked, diff| pado_core::crossreview::run(place, reviewer, asked, diff));
                host.emit("native-auto-check", done);
            });
        }
    }
    /// A check started by [`Workspace::auto_check`] has ended: what it found goes into the task's
    /// turn check, and the next one may start.
    pub(super) fn auto_checked(&mut self, done: &Value) {
        self.auto_checks.running.retain(|t| *t != done["task"]);
        self.candidates_stale = true;
        let root = self.root.as_ref().map(|r| r.to_string_lossy().to_string());
        let Some(task) = self.tasks.iter_mut().find(|t| t["id"] == done["task"]) else { return };
        apply(task, done);
        if let Some(root) = root {
            if let Err(error) = save(&*self.host, &root, task) {
                self.error = error;
            }
        }
    }
    /// What the comparison's checks are doing, for the scorecard: (on, being checked now, test
    /// runs started, cross reviews started).
    pub fn auto_check_state(&self) -> (bool, usize, u32, u32) {
        (auto_check_on(&self.host.data), self.auto_checks.running.len(), self.auto_checks.tests, self.auto_checks.reviews)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pado_core::DirHost;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pado-p3-compare-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn candidate(id: &str, kind: &str, tree: &str) -> Value {
        json!({"id": id, "agent": {"kind": kind}, "compare": {"group": "cmp-1"}, "worktree": {"state": "open"}, "state": {"status": "idle", "items": [{"kind": "user", "id": "n-1", "text": format!("{id}: a.txt에 two를 더해요")}, {"kind": "check", "id": format!("c-{id}"), "tree": tree, "findings": []}]}})
    }

    #[test]
    fn at_most_two_are_checked_at_once_each_check_once_by_another_vendor() {
        let tasks = vec![candidate("a", "codex", "t"), candidate("b", "claude", "t"), candidate("c", "codex", "t")];
        let mut auto = AutoChecks::default();
        let both = |_: &str| true;
        let jobs = plan(&tasks, &auto, &|_| false, &both, &|t| t["id"].as_str().map(String::from), &|_| false);
        assert_eq!(jobs.len(), AT_ONCE);
        // Reviewed by the other company's agent, never its own.
        assert_eq!((jobs[0].reviewer, jobs[1].reviewer), (Some("claude"), Some("codex")));
        assert!(!jobs[0].test);
        // Two running: nothing more starts. One done: the third, and not one already taken up.
        auto.running = vec!["a".into(), "b".into()];
        auto.tried.extend(jobs.iter().map(|j| (j.task.clone(), j.check.clone())));
        assert!(plan(&tasks, &auto, &|_| false, &both, &|t| t["id"].as_str().map(String::from), &|_| false).is_empty());
        auto.running.pop();
        let next = plan(&tasks, &auto, &|_| false, &both, &|t| t["id"].as_str().map(String::from), &|_| false);
        assert_eq!(next.iter().map(|j| j.task.as_str()).collect::<Vec<_>>(), ["c"]);
        // Working, decided, no other vendor ready and no tests: nothing to do.
        let none = plan(&tasks, &AutoChecks::default(), &|id| id != "c", &|r| r == "codex", &|t| t["id"].as_str().map(String::from), &|_| false);
        assert!(none.is_empty(), "c is codex's: only claude may read it");
        let mut decided = tasks.clone();
        decided.iter_mut().for_each(|t| t["compare"]["chosen"] = json!("a"));
        assert!(plan(&decided, &AutoChecks::default(), &|_| false, &both, &|t| t["id"].as_str().map(String::from), &|_| true).is_empty());
        // A check with tests already run and a review asked for has nothing left.
        let mut done = candidate("d", "codex", "t");
        done["state"]["items"][1]["test"] = json!({"state": "done", "success": true});
        done["state"]["items"][1]["review"] = json!({"state": "running"});
        assert!(plan(&[done], &AutoChecks::default(), &|_| false, &both, &|t| t["id"].as_str().map(String::from), &|_| true).is_empty());
    }

    #[test]
    fn the_setting_turns_it_off() {
        let data = folder("setting");
        assert!(auto_check_on(&data), "on when never set");
        crate::theme::put_setting(&data, AUTO_CHECK_KEY, json!(false)).unwrap();
        assert!(!auto_check_on(&data));
        crate::theme::put_setting(&data, AUTO_CHECK_KEY, json!(true)).unwrap();
        assert!(auto_check_on(&data));
        let _ = std::fs::remove_dir_all(&data);
    }

    /// A git folder with a file, its checkpoint taken, then changed as an agent would.
    fn worked_in(name: &str, host: &DirHost) -> (String, String) {
        let dir = folder(name);
        let place = dir.to_string_lossy().to_string();
        let git = |args: &[&str]| assert!(pado_core::proc::hidden_command("git").args(["-c", "user.name=t", "-c", "user.email=t@t"]).args(args).current_dir(&dir).output().unwrap().status.success());
        git(&["init", "-q"]);
        std::fs::write(dir.join("a.txt"), "one\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", "a"]);
        let tree = pado_core::checkpoint::take(host, &place).unwrap();
        std::fs::write(dir.join("a.txt"), "one\ntwo\n").unwrap();
        (place, tree)
    }

    #[test]
    fn two_candidates_tests_and_cross_reviews_fill_the_scorecard() {
        let data = folder("data");
        let host = DirHost(data.clone());
        let (good_place, good_tree) = worked_in("good", &host);
        let (bad_place, bad_tree) = worked_in("bad", &host);
        pado_core::testrun::store(&host, &good_place, Some("echo passed")).unwrap();
        pado_core::testrun::store(&host, &bad_place, Some("exit 1")).unwrap();
        let mut tasks = vec![candidate("good", "codex", &good_tree), candidate("bad", "claude", &bad_tree)];
        let places: HashMap<&str, &str> = [("good", good_place.as_str()), ("bad", bad_place.as_str())].into();
        let jobs = plan(&tasks, &AutoChecks::default(), &|_| false, &|_| true, &|t| places.get(t["id"].as_str()?).map(|p| p.to_string()), &|place| pado_core::testrun::info(&host, place).command.is_some());
        assert_eq!(jobs.len(), 2);
        assert!(jobs.iter().all(|j| j.test && j.reviewer.is_some()));
        // A fake reviewer: sees the diff, finds nothing in one and a must-fix in the other.
        let fake = |place: &str, reviewer: &str, asked: Option<&str>, diff: &str| -> Result<String, String> {
            assert!(diff.contains("+two"), "the reviewer reads the turn's change");
            assert!(asked.is_some_and(|a| a.ends_with(": a.txt에 two를 더해요")), "and what the user asked for it: {asked:?}");
            Ok(if place == bad_place { format!("[필수] a.txt:2 — {reviewer}가 본 문제") } else { "[없음]".into() })
        };
        for job in &jobs {
            let done = run_job(&host, job, &fake);
            apply(tasks.iter_mut().find(|t| t["id"] == job.task.as_str()).unwrap(), &done);
        }
        let check = |id: &str| tasks.iter().find(|t| t["id"] == id).unwrap()["state"]["items"][1].clone();
        assert_eq!((check("good")["test"]["success"].clone(), check("bad")["test"]["success"].clone()), (json!(true), json!(false)));
        assert_eq!((check("good")["review"]["reviewer"].clone(), check("bad")["review"]["reviewer"].clone()), (json!("claude"), json!("codex")));
        // Into the scorecard's numbers: the one whose tests pass and the reviewer let by is ahead.
        let scores: Vec<scoring::Score> = tasks.iter().map(|t| scoring::score(&scoring::Candidate { busy: false, checks: turn_checks(Some(t)), files: 1, lines: None, seconds: 0, tokens: None, cached: 0 })).collect();
        assert_eq!((scores[0].tests, scores[1].tests), (scoring::TestOutcome::Pass, scoring::TestOutcome::Fail));
        assert_eq!((scores[0].review, scores[1].review), (Some((0, 0)), Some((1, 0))));
        assert_eq!(scoring::ahead(&scores), Some(0));
        // Done: nothing more to check on these turns.
        assert!(plan(&tasks, &AutoChecks::default(), &|_| false, &|_| true, &|t| places.get(t["id"].as_str()?).map(|p| p.to_string()), &|_| true).is_empty());
        // A reviewer that fails is said in the check, and is not counted as a review.
        let mut again = candidate("x", "codex", &good_tree);
        let job = Job { task: "x".into(), check: "c-x".into(), place: good_place.clone(), tree: good_tree.clone(), test: false, reviewer: Some("claude"), asked: None };
        apply(&mut again, &run_job(&host, &job, &|_, _, _, _| Err("시간 초과".into())));
        assert_eq!(again["state"]["items"][1]["review"]["state"], "error");
        assert!(!turn_checks(Some(&again))[0].reviewed);
        for dir in [data, PathBuf::from(good_place), PathBuf::from(bad_place)] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
