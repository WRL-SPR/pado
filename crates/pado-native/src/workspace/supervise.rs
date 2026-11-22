//! The window as a client of the board's supervisor (`pado_core::supervise`): its sessions are
//! what the supervisor drives, and what it found is shown on the board with the switches a
//! person has over it (pause, halt, approve).
use crate::i18n;
use super::*;
use pado_core::supervise::{self, Control, Driver, Policy, Report, Running, Supervisor};

/// How often the window beats the supervisor while a folder is open.
const BEAT: std::time::Duration = std::time::Duration::from_secs(2);

/// When the turn a task is in began: the time of its newest request (ms since 1970).
fn turn_began(task: &Value) -> Option<u64> {
    task["state"]["items"].as_array()?.iter().rev().filter(|i| i["kind"] == "user").find_map(|i| i["id"].as_str()?.strip_prefix("n-")?.parse().ok())
}

/// The window's sessions as the supervisor sees them.
struct Window<'a>(&'a mut Workspace);

impl Driver for Window<'_> {
    fn board(&self) -> Result<(pado_board::Board, pado_board::Flow), String> {
        Ok((recast(&self.0.board)?, recast(&self.0.flow)?))
    }
    fn running(&self) -> Vec<Running> {
        let w = &*self.0;
        w.board.items.iter().filter(|i| i.status == "doing" && w.busy.contains_key(&i.session)).filter_map(|i| {
            let task = w.tasks.iter().find(|t| t["id"] == i.session.as_str())?;
            Some(Running { item: i.id.clone(), session: i.session.clone(), agent: task["agent"]["kind"].as_str().unwrap_or("").to_string(), files: i.files.clone(), since: turn_began(task).unwrap_or_else(now) })
        }).collect()
    }
    fn agents(&self) -> Vec<String> {
        let mut agents: Vec<String> = self.0.installed.iter().filter(|(_, ready)| *ready).map(|(id, _)| id.clone()).collect();
        agents.sort_by_key(|id| *id != self.0.agent);
        agents
    }
    fn record(&self) -> Vec<pado_core::dispatch::Outcome> {
        self.0.dispatch.clone()
    }
    fn failed(&self) -> Vec<(String, String)> {
        self.0.stopped_on()
    }
    fn can_start(&self) -> bool {
        !self.0.share_pending && !self.0.plan_pending && !self.0.loading
    }
    fn start(&mut self, item: &str, agent: &str) -> Result<(), String> {
        self.0.start_given(item, "", agent)
    }
    fn stop(&mut self, run: &Running, timed_out: bool) -> Result<(), String> {
        if timed_out {
            self.0.timed_out.insert(run.session.clone());
        }
        self.0.stop_task(&run.session);
        Ok(())
    }
}

impl Workspace {
    /// One beat of the folder's supervisor, every two seconds while a folder is open. True when
    /// what is shown changed.
    pub(super) fn supervise(&mut self) -> bool {
        if self.supervise_looked.elapsed() < BEAT || self.loading {
            return false;
        }
        self.supervise_looked = std::time::Instant::now();
        let Some(root) = self.root.as_ref().map(|r| r.to_string_lossy().to_string()) else { return false };
        if self.supervisor.as_ref().is_none_or(|s| s.root != root) {
            self.supervisor = Some(Supervisor::new(&root, "window"));
        }
        let supervisor = self.supervisor.take().unwrap();
        let host = self.host.clone();
        let result = supervisor.tick(&*host, &mut Window(self), now());
        self.supervisor = Some(supervisor);
        self.supervise_policy = supervise::policy(&*self.host, &root).unwrap_or_default();
        match result {
            Ok(report) => {
                let changed = self.supervised.as_ref() != Some(&report);
                self.supervised = Some(report);
                if changed {
                    self.supervise_lines = self.supervisor_log(8);
                }
                changed
            }
            Err(error) => {
                self.error = i18n::tr!("board.supervisor.failed", error = error);
                true
            }
        }
    }
    /// What the supervisor last found, when it has looked.
    pub fn supervisor_report(&self) -> Option<&Report> {
        self.supervised.as_ref()
    }
    /// Whether the supervisor holds back new work: paused or halted. "다음 일 자동" waits then too.
    pub fn supervisor_holds(&self) -> bool {
        self.supervised.as_ref().is_some_and(|r| r.control != Control::Running)
    }
    /// A person's switch over the supervisor: "pause", "resume" or "halt". Takes effect on the
    /// next beat, which is now.
    pub fn supervisor_control(&mut self, what: &str) -> Result<(), String> {
        let root = self.root.as_ref().ok_or(i18n::t("work.tasks.no_folder"))?.to_string_lossy().to_string();
        match what {
            "pause" => supervise::pause(&*self.host, &root, now())?,
            "resume" => supervise::resume(&*self.host, &root, now())?,
            "halt" => supervise::halt(&*self.host, &root, now())?,
            _ => return Err(i18n::t("board.supervisor.unknown").into()),
        }
        self.supervise_looked = std::time::Instant::now() - BEAT;
        self.supervise();
        self.supervise_lines = self.supervisor_log(8);
        Ok(())
    }
    /// A person approves a proposed item: it starts on the supervisor's next beat that can.
    pub fn supervisor_approve(&mut self, id: &str) -> Result<(), String> {
        let root = self.root.as_ref().ok_or(i18n::t("work.tasks.no_folder"))?.to_string_lossy().to_string();
        supervise::approve(&*self.host, &root, &[id.to_string()], now())?;
        self.supervise_looked = std::time::Instant::now() - BEAT;
        self.supervise();
        self.supervise_lines = self.supervisor_log(8);
        Ok(())
    }
    /// The folder's supervisor policy. Doing more unasked: `confirmed` says the user has just
    /// agreed to that in the system's own dialog; without it such a change is refused.
    pub fn set_supervisor_policy(&mut self, policy: Policy, confirmed: bool) -> Result<(), String> {
        let root = self.root.as_ref().ok_or(i18n::t("editor.folder.open_first"))?.to_string_lossy().to_string();
        let saved = if confirmed { supervise::policy_set(&Confirmed(&*self.host), &root, policy, now())? } else { supervise::policy_set(&*self.host, &root, policy, now())? };
        self.supervise_policy = saved.ok_or(i18n::t("work.board.flow_confirm"))?;
        self.supervise_lines = self.supervisor_log(8);
        Ok(())
    }
    /// The newest lines of the supervisor's log, oldest first.
    pub fn supervisor_log(&self, most: usize) -> Vec<supervise::Entry> {
        let Some(root) = self.root.as_ref().map(|r| r.to_string_lossy().to_string()) else { return vec![] };
        supervise::log(&*self.host, &root, most).unwrap_or_default()
    }
    /// Keeps a line of the supervisor's log for what the window decided by the board's rules.
    pub(super) fn supervisor_note(&mut self, entry: supervise::Entry) {
        let Some(root) = self.root.as_ref().map(|r| r.to_string_lossy().to_string()) else { return };
        if let Err(error) = supervise::note(&*self.host, &root, entry) {
            self.error = error;
        }
        self.supervise_lines = self.supervisor_log(8);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_began_at_its_newest_request() {
        let task = json!({"state": {"items": [{"kind": "user", "id": "n-100"}, {"kind": "text", "id": "n-150"}, {"kind": "user", "id": "n-200"}, {"kind": "text", "id": "n-250"}]}});
        assert_eq!(turn_began(&task), Some(200));
        assert_eq!(turn_began(&json!({"state": {"items": []}})), None);
    }

    /// The window drives the supervisor: with the default policy nothing starts, what could
    /// start is proposed, and a pause holds "다음 일 자동" back too.
    #[test]
    fn the_window_is_a_client_of_the_supervisor() {
        let root = std::env::temp_dir().join(format!("pado-supervise-window-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut w = Workspace::new(Some(root.clone())).unwrap();
        for _ in 0..500 {
            w.poll();
            if !w.loading {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        w.board.items = vec![board::Item { id: "a".into(), title: "a".into(), files: vec!["src".into()], status: "todo".into(), ..Default::default() }];
        w.installed = vec![("claude".into(), true)];
        w.supervise_looked = std::time::Instant::now() - BEAT;
        w.supervise();
        let report = w.supervisor_report().cloned().unwrap();
        assert_eq!(report.control, Control::Running);
        assert_eq!(report.proposed, [("a".to_string(), "claude".to_string())]);
        assert_eq!(w.board.items[0].status, "todo", "started without being asked");
        assert!(!w.supervisor_holds());
        w.supervisor_control("pause").unwrap();
        assert!(w.supervisor_holds());
        assert!(w.supervisor_log(20).iter().any(|e| e.kind == "propose" && e.item == "a"));
        // Doing more unasked is refused without the user's yes.
        assert!(w.set_supervisor_policy(Policy { auto_start: true, ..Default::default() }, false).is_err());
        assert!(!w.supervise_policy.auto_start);
        w.supervisor_control("resume").unwrap();
        assert!(!w.supervisor_holds());
        drop(w);
        let _ = std::fs::remove_dir_all(&root);
    }
}
