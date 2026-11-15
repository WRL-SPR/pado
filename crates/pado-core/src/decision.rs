//! State-conditioned judgments are advice. This module owns constraints and reservations.
//! No judgment can grant a permission, invent a worker, or mark work verified.
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pending,
    Reserved,
    Running,
    Stalled,
    Review,
    Failed,
    Done,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub id: String,
    pub request: String,
    pub context: String,
    pub capabilities: Vec<String>,
    pub permissions: Vec<String>,
    /// Relative paths; an empty range is treated as the whole project.
    pub files: Vec<String>,
    pub writes: bool,
    pub after: Vec<String>,
    pub status: Status,
    pub attempts: u32,
    pub failed_candidates: Vec<String>,
    pub candidate: Option<String>,
    pub run_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    /// One configured agent/model combination, supplied by the host.
    pub id: String,
    pub agent: String,
    pub model: String,
    pub description: String,
    pub capabilities: Vec<String>,
    pub permissions: Vec<String>,
    pub available: bool,
    pub capacity: usize,
    /// Conservative reservation in host-defined integer budget units.
    pub cost: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub revision: u64,
    pub context: String,
    pub budget: u64,
    pub max_parallel: usize,
    pub max_attempts: u32,
    pub granted: Vec<String>,
    pub tasks: Vec<Task>,
    pub candidates: Vec<Candidate>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Score {
    pub task: String,
    pub candidate: String,
    pub suitability: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Sufficiency {
    pub task: String,
    pub sufficient: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Judgments {
    /// The exact state being judged prevents scores being reused on a different candidate list.
    pub basis: State,
    pub scorer: String,
    pub sufficiency: Vec<Sufficiency>,
    pub scores: Vec<Score>,
}

pub trait Judge {
    fn judge(&self, state: &State) -> Result<Judgments, String>;
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub min_suitability: f64,
    pub min_sufficiency: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Assignment {
    pub task: String,
    pub candidate: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Hold {
    pub task: String,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Plan {
    pub assignments: Vec<Assignment>,
    pub held: Vec<Hold>,
    pub reserved_cost: u64,
    pub all_done: bool,
}

fn active(status: &Status) -> bool {
    matches!(
        status,
        Status::Reserved | Status::Running | Status::Stalled | Status::Review
    )
}

fn probability(p: f64) -> bool {
    p.is_finite() && (0.0..=1.0).contains(&p)
}

fn valid_path(path: &str) -> bool {
    let p = path.replace('\\', "/");
    !p.trim().is_empty()
        && !p.starts_with('/')
        && !p.contains(':')
        && !p.split('/').any(|s| s.is_empty() || s == "." || s == "..")
}

fn conflicts(a: &Task, b: &Task) -> bool {
    (a.writes || b.writes)
        && (a.files.is_empty()
            || b.files.is_empty()
            || !pado_board::rules::overlaps(&a.files, &b.files).is_empty())
}

fn validate(s: &State, j: &Judgments, p: &Policy) -> Result<(), String> {
    if s.tasks.len() > 16
        || s.candidates.len() > 16
        || s.max_parallel > 16
        || s.max_attempts == 0
        || s.revision == u64::MAX
        || !probability(p.min_suitability)
        || !probability(p.min_sufficiency)
    {
        return Err("invalid_limits".into());
    }
    if &j.basis != s || j.scorer.trim().is_empty() {
        return Err("stale_judgments".into());
    }
    let task_ids: BTreeSet<_> = s.tasks.iter().map(|t| t.id.as_str()).collect();
    let candidate_ids: BTreeSet<_> = s.candidates.iter().map(|c| c.id.as_str()).collect();
    if task_ids.len() != s.tasks.len()
        || candidate_ids.len() != s.candidates.len()
        || task_ids.contains("")
        || candidate_ids.contains("")
    {
        return Err("duplicate_or_empty_id".into());
    }
    for c in &s.candidates {
        if c.agent.trim().is_empty() || c.model.trim().is_empty() || c.capacity > 16 {
            return Err("invalid_candidate".into());
        }
    }
    for t in &s.tasks {
        if t.request.trim().is_empty()
            || t.files.iter().any(|p| !valid_path(p))
            || t.after.iter().any(|id| !task_ids.contains(id.as_str()))
            || t.failed_candidates
                .iter()
                .any(|id| !candidate_ids.contains(id.as_str()))
            || (active(&t.status)
                && (t
                    .candidate
                    .as_ref()
                    .is_none_or(|id| !candidate_ids.contains(id.as_str()))
                    || t.run_id.as_ref().is_none_or(|id| id.is_empty())))
        {
            return Err("invalid_task_state".into());
        }
        fn cycle<'a>(s: &'a State, id: &'a str, path: &mut Vec<&'a str>) -> bool {
            if path.contains(&id) {
                return true;
            }
            path.push(id);
            let result = s
                .tasks
                .iter()
                .find(|t| t.id == id)
                .is_some_and(|t| t.after.iter().any(|a| cycle(s, a, path)));
            path.pop();
            result
        }
        if cycle(s, &t.id, &mut vec![]) {
            return Err("dependency_cycle".into());
        }
    }
    let mut seen = BTreeSet::new();
    for score in &j.scores {
        if !task_ids.contains(score.task.as_str())
            || !candidate_ids.contains(score.candidate.as_str())
            || !probability(score.suitability)
            || !seen.insert((&score.task, &score.candidate))
        {
            return Err("invalid_score".into());
        }
    }
    let mut seen = BTreeSet::new();
    for v in &j.sufficiency {
        if !task_ids.contains(v.task.as_str())
            || !probability(v.sufficient)
            || !seen.insert(&v.task)
        {
            return Err("invalid_sufficiency".into());
        }
    }
    Ok(())
}

fn eligible(s: &State, t: &Task, c: &Candidate) -> bool {
    c.available
        && c.capacity > 0
        && !t.failed_candidates.contains(&c.id)
        && t.capabilities.iter().all(|v| c.capabilities.contains(v))
        && t.permissions
            .iter()
            .all(|v| c.permissions.contains(v) && s.granted.contains(v))
}

/// Maximize the number of ready tasks, then total suitability, then minimize cost.
/// Bounded exhaustive search; on exhaustion return no plan instead of calling a partial plan optimal.
pub fn plan(s: &State, j: &Judgments, policy: &Policy) -> Result<Plan, String> {
    validate(s, j, policy)?;
    let mut held = vec![];
    let mut ready = vec![];
    for (i, task) in s.tasks.iter().enumerate() {
        let reason = if task.status == Status::Done {
            continue;
        } else if active(&task.status) {
            Some(
                if matches!(task.status, Status::Stalled | Status::Reserved) {
                    "reconcile_existing_run"
                } else {
                    "existing_run"
                },
            )
        } else if task.attempts >= s.max_attempts {
            Some("attempt_limit")
        } else if task.after.iter().any(|id| {
            !s.tasks
                .iter()
                .any(|t| t.id == *id && t.status == Status::Done)
        }) {
            Some("dependency")
        } else if !j
            .sufficiency
            .iter()
            .any(|v| v.task == task.id && v.sufficient >= policy.min_sufficiency)
        {
            Some("insufficient_information")
        } else {
            None
        };
        if let Some(reason) = reason {
            held.push(Hold {
                task: task.id.clone(),
                reason: reason.into(),
            });
        } else {
            ready.push(i);
        }
    }
    struct Search<'a> {
        s: &'a State,
        j: &'a Judgments,
        p: &'a Policy,
        ready: Vec<usize>,
        best: Vec<(usize, usize)>,
        best_quality: f64,
        best_cost: u64,
        nodes: usize,
    }
    impl Search<'_> {
        fn walk(
            &mut self,
            at: usize,
            chosen: &mut Vec<(usize, usize)>,
            cost: u64,
            quality: f64,
        ) -> Result<(), String> {
            self.nodes += 1;
            if self.nodes > 100_000 {
                return Err("search_limit".into());
            }
            if at == self.ready.len() {
                if chosen.len() > self.best.len()
                    || (chosen.len() == self.best.len()
                        && (quality > self.best_quality
                            || (quality == self.best_quality && cost < self.best_cost)))
                {
                    self.best = chosen.clone();
                    self.best_quality = quality;
                    self.best_cost = cost;
                }
                return Ok(());
            }
            let ti = self.ready[at];
            let t = &self.s.tasks[ti];
            let existing = self.s.tasks.iter().filter(|t| active(&t.status)).count();
            if existing + chosen.len() < self.s.max_parallel {
                for (ci, c) in self.s.candidates.iter().enumerate() {
                    if !eligible(self.s, t, c) {
                        continue;
                    }
                    let Some(q) = self
                        .j
                        .scores
                        .iter()
                        .find(|v| v.task == t.id && v.candidate == c.id)
                        .map(|v| v.suitability)
                        .filter(|q| *q >= self.p.min_suitability)
                    else {
                        continue;
                    };
                    let Some(next_cost) = cost.checked_add(c.cost).filter(|v| *v <= self.s.budget)
                    else {
                        continue;
                    };
                    let busy = self
                        .s
                        .tasks
                        .iter()
                        .filter(|t| active(&t.status) && t.candidate.as_ref() == Some(&c.id))
                        .count()
                        + chosen.iter().filter(|(_, other)| *other == ci).count();
                    if busy >= c.capacity
                        || self
                            .s
                            .tasks
                            .iter()
                            .any(|other| active(&other.status) && conflicts(t, other))
                        || chosen
                            .iter()
                            .any(|(other, _)| conflicts(t, &self.s.tasks[*other]))
                    {
                        continue;
                    }
                    chosen.push((ti, ci));
                    self.walk(at + 1, chosen, next_cost, quality + q)?;
                    chosen.pop();
                }
            }
            self.walk(at + 1, chosen, cost, quality)
        }
    }
    let mut search = Search {
        s,
        j,
        p: policy,
        ready,
        best: vec![],
        best_quality: -1.,
        best_cost: 0,
        nodes: 0,
    };
    search.walk(0, &mut vec![], 0, 0.)?;
    for &i in &search.ready {
        if !search.best.iter().any(|(ti, _)| *ti == i) {
            held.push(Hold {
                task: s.tasks[i].id.clone(),
                reason: "constraints_or_low_suitability".into(),
            });
        }
    }
    Ok(Plan {
        assignments: search
            .best
            .iter()
            .map(|(t, c)| Assignment {
                task: s.tasks[*t].id.clone(),
                candidate: s.candidates[*c].id.clone(),
            })
            .collect(),
        held,
        reserved_cost: search.best_cost,
        all_done: s.tasks.iter().all(|t| t.status == Status::Done),
    })
}

/// Host must persist this reservation before starting a worker. Stale/edited plans are rejected.
/// A reservation is not an executed command; restart requires reconciliation with the host.
pub fn reserve(
    current: &State,
    j: &Judgments,
    policy: &Policy,
    proposed: &Plan,
) -> Result<State, String> {
    if plan(current, j, policy)? != *proposed {
        return Err("plan_changed".into());
    }
    let mut next = current.clone();
    for assignment in &proposed.assignments {
        let task = next
            .tasks
            .iter_mut()
            .find(|t| t.id == assignment.task)
            .ok_or("missing_task")?;
        task.attempts = task.attempts.checked_add(1).ok_or("attempt_overflow")?;
        task.candidate = Some(assignment.candidate.clone());
        task.run_id = Some(format!(
            "{}:{}:{}",
            current.revision, task.id, task.attempts
        ));
        task.status = Status::Reserved;
    }
    next.budget -= proposed.reserved_cost;
    next.revision += 1;
    Ok(next)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    Started,
    Stalled,
    Failed,
    Unverified,
    Verified,
}

/// Only the trusted host may report events; model output never calls this function.
/// Duplicate events are idempotent. Results for an old run cannot finish a new attempt.
pub fn transition(s: &State, id: &str, run: &str, event: Event) -> Result<State, String> {
    validate(
        s,
        &Judgments {
            basis: s.clone(),
            scorer: "host-event".into(),
            sufficiency: vec![],
            scores: vec![],
        },
        &Policy {
            min_suitability: 0.0,
            min_sufficiency: 0.0,
        },
    )?;
    let mut next = s.clone();
    let task = next
        .tasks
        .iter_mut()
        .find(|t| t.id == id)
        .ok_or("missing_task")?;
    if task.run_id.as_deref() != Some(run) {
        return Err("stale_run".into());
    }
    let target = match event {
        Event::Started
            if matches!(
                task.status,
                Status::Reserved | Status::Running | Status::Stalled
            ) =>
        {
            Status::Running
        }
        Event::Stalled if matches!(task.status, Status::Running | Status::Stalled) => {
            Status::Stalled
        }
        Event::Failed if active(&task.status) || task.status == Status::Failed => Status::Failed,
        Event::Unverified if matches!(task.status, Status::Running | Status::Review) => {
            Status::Review
        }
        Event::Verified if matches!(task.status, Status::Review | Status::Done) => Status::Done,
        _ => return Err("invalid_transition".into()),
    };
    if task.status == target {
        return Ok(next);
    }
    if target == Status::Failed {
        if let Some(candidate) = &task.candidate {
            if !task.failed_candidates.contains(candidate) {
                task.failed_candidates.push(candidate.clone());
            }
        }
    }
    task.status = target;
    next.revision = next.revision.checked_add(1).ok_or("revision_overflow")?;
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: &str) -> Task {
        Task {
            id: id.into(),
            request: "implement".into(),
            context: String::new(),
            capabilities: vec!["code".into()],
            permissions: vec!["write".into()],
            files: vec![format!("src/{id}.rs")],
            writes: true,
            after: vec![],
            status: Status::Pending,
            attempts: 0,
            failed_candidates: vec![],
            candidate: None,
            run_id: None,
        }
    }
    fn candidate(id: &str) -> Candidate {
        Candidate {
            id: id.into(),
            agent: "agent".into(),
            model: id.into(),
            description: "code worker".into(),
            capabilities: vec!["code".into()],
            permissions: vec!["write".into()],
            available: true,
            capacity: 1,
            cost: 2,
        }
    }
    fn state() -> State {
        State {
            revision: 1,
            context: "project".into(),
            budget: 4,
            max_parallel: 2,
            max_attempts: 2,
            granted: vec!["write".into()],
            tasks: vec![task("a"), task("b")],
            candidates: vec![candidate("x"), candidate("y")],
        }
    }
    fn judgments(s: &State) -> Judgments {
        Judgments {
            basis: s.clone(),
            scorer: "test".into(),
            sufficiency: s
                .tasks
                .iter()
                .map(|t| Sufficiency {
                    task: t.id.clone(),
                    sufficient: 0.99,
                })
                .collect(),
            scores: s
                .tasks
                .iter()
                .flat_map(|t| {
                    s.candidates.iter().map(move |c| Score {
                        task: t.id.clone(),
                        candidate: c.id.clone(),
                        suitability: 0.9,
                    })
                })
                .collect(),
        }
    }
    fn policy() -> Policy {
        Policy {
            min_suitability: 0.8,
            min_sufficiency: 0.8,
        }
    }

    #[test]
    fn optimizes_the_batch_instead_of_greedily_taking_each_favourite() {
        let s = state();
        let mut j = judgments(&s);
        for v in &mut j.scores {
            v.suitability = match (v.task.as_str(), v.candidate.as_str()) {
                ("a", "x") => 0.99,
                ("a", "y") => 0.9,
                ("b", "x") => 0.95,
                _ => 0.1,
            };
        }
        let p = plan(&s, &j, &policy()).unwrap();
        assert_eq!(
            p.assignments,
            vec![
                Assignment {
                    task: "a".into(),
                    candidate: "y".into()
                },
                Assignment {
                    task: "b".into(),
                    candidate: "x".into()
                }
            ]
        );
        assert_eq!(p.reserved_cost, 4);
    }

    #[test]
    fn score_cannot_override_permissions_budget_capacity_or_files() {
        let mut s = state();
        s.granted.clear();
        assert!(
            plan(&s, &judgments(&s), &policy())
                .unwrap()
                .assignments
                .is_empty()
        );
        s.granted.push("write".into());
        s.budget = 1;
        assert!(
            plan(&s, &judgments(&s), &policy())
                .unwrap()
                .assignments
                .is_empty()
        );
        s.budget = 4;
        s.tasks[1].files = vec!["SRC\\a.rs".into()];
        assert_eq!(
            plan(&s, &judgments(&s), &policy())
                .unwrap()
                .assignments
                .len(),
            1
        );
        s.tasks[1].files.clear();
        assert_eq!(
            plan(&s, &judgments(&s), &policy())
                .unwrap()
                .assignments
                .len(),
            1
        );
        s.tasks[1].files = vec!["other.rs".into()];
        s.candidates[1].available = false;
        assert_eq!(
            plan(&s, &judgments(&s), &policy())
                .unwrap()
                .assignments
                .len(),
            1
        );
    }

    #[test]
    fn checks_dependencies_ambiguity_retry_limit_and_cycles() {
        let mut s = state();
        s.tasks[1].after.push("a".into());
        let mut j = judgments(&s);
        j.sufficiency[0].sufficient = 0.1;
        let p = plan(&s, &j, &policy()).unwrap();
        assert!(p.assignments.is_empty());
        assert!(p.held.iter().any(|h| h.reason == "dependency"));
        s.tasks[0].status = Status::Done;
        s.tasks[1].attempts = 2;
        assert!(
            plan(&s, &judgments(&s), &policy())
                .unwrap()
                .held
                .iter()
                .any(|h| h.reason == "attempt_limit")
        );
        s.tasks[0].after.push("b".into());
        assert_eq!(
            plan(&s, &judgments(&s), &policy()).unwrap_err(),
            "dependency_cycle"
        );
    }

    #[test]
    fn rejects_stale_missing_duplicate_unknown_and_nan_judgments() {
        let s = state();
        let mut j = judgments(&s);
        j.basis.budget = 999;
        assert_eq!(plan(&s, &j, &policy()).unwrap_err(), "stale_judgments");
        let mut j = judgments(&s);
        j.scores.push(j.scores[0].clone());
        assert_eq!(plan(&s, &j, &policy()).unwrap_err(), "invalid_score");
        j.scores.pop();
        j.scores[0].candidate = "invented".into();
        assert!(plan(&s, &j, &policy()).is_err());
        j = judgments(&s);
        j.scores[0].suitability = f64::NAN;
        assert!(plan(&s, &j, &policy()).is_err());
        j = judgments(&s);
        j.scores.clear();
        assert!(plan(&s, &j, &policy()).unwrap().assignments.is_empty());
        let mut invalid = s.clone();
        invalid.tasks[0].files = vec!["src/../other.rs".into()];
        assert!(plan(&invalid, &judgments(&invalid), &policy()).is_err());
    }

    #[test]
    fn reservations_survive_serialization_and_cannot_be_replayed() {
        let s = state();
        let j = judgments(&s);
        let p = plan(&s, &j, &policy()).unwrap();
        let next = reserve(&s, &j, &policy(), &p).unwrap();
        assert_eq!(next.budget, 0);
        let restored: State = serde_json::from_str(&serde_json::to_string(&next).unwrap()).unwrap();
        assert!(reserve(&restored, &j, &policy(), &p).is_err());
        assert!(
            plan(&restored, &judgments(&restored), &policy())
                .unwrap()
                .assignments
                .is_empty()
        );
        assert!(
            restored
                .tasks
                .iter()
                .all(|t| t.status == Status::Reserved && t.run_id.is_some())
        );
    }

    #[test]
    fn bounded_search_never_returns_a_partial_optimum() {
        let mut s = state();
        s.tasks = (0..8).map(|i| task(&format!("t{i}"))).collect();
        s.candidates = (0..4)
            .map(|i| {
                let mut c = candidate(&format!("c{i}"));
                c.capacity = 8;
                c
            })
            .collect();
        s.max_parallel = 8;
        s.budget = 100;
        assert_eq!(
            plan(&s, &judgments(&s), &policy()).unwrap_err(),
            "search_limit"
        );
    }

    #[test]
    fn failed_run_reassigns_and_model_cannot_claim_completion() {
        let mut s = state();
        s.tasks.truncate(1);
        s.budget = 10;
        let j = judgments(&s);
        let s = reserve(&s, &j, &policy(), &plan(&s, &j, &policy()).unwrap()).unwrap();
        let old_run = s.tasks[0].run_id.clone().unwrap();
        assert!(transition(&s, "a", &old_run, Event::Verified).is_err());
        let s = transition(&s, "a", &old_run, Event::Started).unwrap();
        assert_eq!(transition(&s, "a", &old_run, Event::Started).unwrap(), s);
        let s = transition(&s, "a", &old_run, Event::Stalled).unwrap();
        assert!(
            plan(&s, &judgments(&s), &policy())
                .unwrap()
                .assignments
                .is_empty()
        );
        let resumed = transition(&s, "a", &old_run, Event::Started).unwrap();
        assert_eq!(resumed.tasks[0].attempts, s.tasks[0].attempts);
        assert_eq!(resumed.tasks[0].status, Status::Running);
        let s = transition(&s, "a", &old_run, Event::Failed).unwrap();
        let j = judgments(&s);
        let p = plan(&s, &j, &policy()).unwrap();
        assert_ne!(
            Some(&p.assignments[0].candidate),
            s.tasks[0].candidate.as_ref()
        );
        let s = reserve(&s, &j, &policy(), &p).unwrap();
        assert!(transition(&s, "a", &old_run, Event::Unverified).is_err());
        let run = s.tasks[0].run_id.clone().unwrap();
        let s = transition(&s, "a", &run, Event::Started).unwrap();
        let s = transition(&s, "a", &run, Event::Unverified).unwrap();
        assert!(!plan(&s, &judgments(&s), &policy()).unwrap().all_done);
        let s = transition(&s, "a", &run, Event::Verified).unwrap();
        assert!(plan(&s, &judgments(&s), &policy()).unwrap().all_done);
    }
}
