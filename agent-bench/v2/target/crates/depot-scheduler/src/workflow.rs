//! Workflow DAGs: tasks with dependencies, topological ordering, cycle detection,
//! and stepwise execution with failure propagation and downstream skipping.

use std::collections::{BTreeMap, VecDeque};
use std::fmt;

use depot_core::{DomainError, DomainResult, Id, Timestamp};

/// Marker type for workflow task identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum WorkflowTag {}

/// Unique task identifier within a workflow.
pub type TaskId = Id<WorkflowTag>;

/// Lifecycle state of a workflow task.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TaskState {
    Pending,
    Ready,
    Running,
    Succeeded,
    Failed,
    Skipped,
    Cancelled,
}

impl TaskState {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            TaskState::Succeeded | TaskState::Failed | TaskState::Skipped | TaskState::Cancelled
        )
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TaskState::Pending => "pending",
            TaskState::Ready => "ready",
            TaskState::Running => "running",
            TaskState::Succeeded => "succeeded",
            TaskState::Failed => "failed",
            TaskState::Skipped => "skipped",
            TaskState::Cancelled => "cancelled",
        }
    }
}

impl fmt::Display for TaskState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A task in a workflow definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowTask {
    pub id: TaskId,
    pub name: String,
    pub input: String,
    pub dependencies: Vec<TaskId>,
}

impl WorkflowTask {
    pub fn new(id: impl Into<TaskId>, name: impl Into<String>, input: impl Into<String>) -> DomainResult<Self> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(DomainError::invalid("task.name", "must not be empty"));
        }
        Ok(Self {
            id: id.into(),
            name,
            input: input.into(),
            dependencies: Vec::new(),
        })
    }

    pub fn depends_on(mut self, dep: impl Into<TaskId>) -> Self {
        self.dependencies.push(dep.into());
        self
    }
}

/// Immutable workflow definition (DAG).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkflowDefinition {
    name: String,
    tasks: BTreeMap<String, WorkflowTask>,
    order: Vec<String>,
}

impl WorkflowDefinition {
    pub fn new(name: impl Into<String>) -> DomainResult<Self> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(DomainError::invalid("workflow.name", "must not be empty"));
        }
        Ok(Self {
            name,
            tasks: BTreeMap::new(),
            order: Vec::new(),
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn add_task(&mut self, task: WorkflowTask) -> DomainResult<()> {
        let id = task.id.as_str().to_string();
        if self.tasks.contains_key(&id) {
            return Err(DomainError::Conflict(format!(
                "workflow task {id} already exists"
            )));
        }
        self.order.push(id.clone());
        self.tasks.insert(id, task);
        Ok(())
    }

    pub fn task(&self, id: &TaskId) -> Option<&WorkflowTask> {
        self.tasks.get(id.as_str())
    }

    pub fn tasks(&self) -> impl Iterator<Item = &WorkflowTask> {
        self.order.iter().filter_map(|id| self.tasks.get(id))
    }

    pub fn len(&self) -> usize {
        self.tasks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty()
    }

    /// Validates dependencies exist and graph is acyclic. Returns topological order.
    pub fn validate(&self) -> DomainResult<Vec<TaskId>> {
        for task in self.tasks.values() {
            for dep in &task.dependencies {
                if !self.tasks.contains_key(dep.as_str()) {
                    return Err(DomainError::not_found("workflow_task", dep.as_str()));
                }
            }
        }
        self.topological_order()
    }

    /// Computes topological order or rejects cycles.
    pub fn topological_order(&self) -> DomainResult<Vec<TaskId>> {
        let mut indegree: BTreeMap<String, usize> = BTreeMap::new();
        let mut edges: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for id in self.tasks.keys() {
            indegree.insert(id.clone(), 0);
            edges.insert(id.clone(), Vec::new());
        }
        for task in self.tasks.values() {
            let to = task.id.as_str().to_string();
            for dep in &task.dependencies {
                let from = dep.as_str().to_string();
                edges.entry(from.clone()).or_default().push(to.clone());
                *indegree.entry(to.clone()).or_insert(0) += 1;
            }
        }

        let mut queue: VecDeque<String> = indegree
            .iter()
            .filter(|(_, d)| **d == 0)
            .map(|(id, _)| id.clone())
            .collect();
        // deterministic: BTreeMap iteration gave sorted keys, VecDeque preserves it
        let mut out = Vec::new();
        while let Some(id) = queue.pop_front() {
            out.push(TaskId::new(id.clone()));
            if let Some(nexts) = edges.get(&id) {
                let mut nexts_sorted = nexts.clone();
                nexts_sorted.sort();
                for next in nexts_sorted {
                    if let Some(d) = indegree.get_mut(&next) {
                        *d -= 1;
                        if *d == 0 {
                            queue.push_back(next);
                        }
                    }
                }
            }
        }

        if out.len() != self.tasks.len() {
            return Err(DomainError::Conflict(format!(
                "workflow {} contains a cycle",
                self.name
            )));
        }
        Ok(out)
    }
}

/// State of one workflow run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkflowRunState {
    Pending,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

impl WorkflowRunState {
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            WorkflowRunState::Succeeded | WorkflowRunState::Failed | WorkflowRunState::Cancelled
        )
    }
}

/// A running/finished workflow instance.
#[derive(Debug, Clone)]
pub struct WorkflowRun {
    definition: WorkflowDefinition,
    state: WorkflowRunState,
    task_states: BTreeMap<String, TaskState>,
    task_errors: BTreeMap<String, String>,
    started_at: Option<Timestamp>,
    completed_at: Option<Timestamp>,
}

impl WorkflowRun {
    /// Creates a run from a validated definition. All tasks start pending.
    pub fn new(definition: WorkflowDefinition) -> DomainResult<Self> {
        definition.validate()?;
        let mut task_states = BTreeMap::new();
        for task in definition.tasks() {
            task_states.insert(task.id.as_str().to_string(), TaskState::Pending);
        }
        Ok(Self {
            definition,
            state: WorkflowRunState::Pending,
            task_states,
            task_errors: BTreeMap::new(),
            started_at: None,
            completed_at: None,
        })
    }

    pub fn definition(&self) -> &WorkflowDefinition {
        &self.definition
    }

    pub fn state(&self) -> WorkflowRunState {
        self.state
    }

    pub fn task_state(&self, id: &TaskId) -> Option<TaskState> {
        self.task_states.get(id.as_str()).copied()
    }

    pub fn task_error(&self, id: &TaskId) -> Option<&str> {
        self.task_errors.get(id.as_str()).map(|s| s.as_str())
    }

    pub fn started_at(&self) -> Option<Timestamp> {
        self.started_at
    }

    pub fn completed_at(&self) -> Option<Timestamp> {
        self.completed_at
    }

    /// Returns tasks ready to execute: pending with all deps succeeded.
    pub fn ready_tasks(&self) -> Vec<TaskId> {
        let mut ready = Vec::new();
        for task in self.definition.tasks() {
            let id = task.id.as_str();
            if self.task_states.get(id).copied() != Some(TaskState::Pending) {
                continue;
            }
            let deps_ok = task.dependencies.iter().all(|dep| {
                self.task_states.get(dep.as_str()).copied() == Some(TaskState::Succeeded)
            });
            let deps_failed_or_skipped = task.dependencies.iter().any(|dep| {
                matches!(
                    self.task_states.get(dep.as_str()).copied(),
                    Some(TaskState::Failed) | Some(TaskState::Skipped) | Some(TaskState::Cancelled)
                )
            });
            if deps_ok && !deps_failed_or_skipped {
                ready.push(task.id.clone());
            }
        }
        ready
    }

    fn refresh_skips(&mut self) {
        // Propagate skips: any pending task whose dependency failed/skipped/cancelled is skipped.
        let ids: Vec<String> = self.definition.order.clone();
        let mut changed = true;
        while changed {
            changed = false;
            for id in &ids {
                if self.task_states.get(id).copied() != Some(TaskState::Pending) {
                    continue;
                }
                let Some(task) = self.definition.tasks.get(id) else { continue };
                let blocked = task.dependencies.iter().any(|dep| {
                    matches!(
                        self.task_states.get(dep.as_str()).copied(),
                        Some(TaskState::Failed) | Some(TaskState::Skipped) | Some(TaskState::Cancelled)
                    )
                });
                if blocked {
                    self.task_states.insert(id.clone(), TaskState::Skipped);
                    changed = true;
                }
            }
        }
    }

    fn refresh_terminal(&mut self, now: Timestamp) {
        if self.state.is_terminal() {
            return;
        }
        let all_terminal = self
            .task_states
            .values()
            .all(|s| s.is_terminal());
        if !all_terminal {
            return;
        }
        let any_failed = self
            .task_states
            .values()
            .any(|s| matches!(s, TaskState::Failed | TaskState::Cancelled));
        self.state = if any_failed {
            WorkflowRunState::Failed
        } else {
            WorkflowRunState::Succeeded
        };
        self.completed_at = Some(now);
    }

    /// Marks a task running.
    pub fn mark_running(&mut self, id: &TaskId, now: Timestamp) -> DomainResult<()> {
        self.ensure_not_terminal()?;
        let key = id.as_str().to_string();
        match self.task_states.get(&key).copied() {
            Some(TaskState::Pending) | Some(TaskState::Ready) => {}
            Some(other) => {
                return Err(DomainError::InvalidTransition {
                    from: other.as_str().to_string(),
                    to: TaskState::Running.as_str().to_string(),
                });
            }
            None => return Err(DomainError::not_found("workflow_task", id.as_str())),
        }
        if self.started_at.is_none() {
            self.started_at = Some(now);
            self.state = WorkflowRunState::Running;
        }
        self.task_states.insert(key, TaskState::Running);
        Ok(())
    }

    /// Marks a task succeeded and propagates readiness/skips.
    pub fn mark_succeeded(&mut self, id: &TaskId, now: Timestamp) -> DomainResult<()> {
        self.ensure_not_terminal()?;
        let key = id.as_str().to_string();
        match self.task_states.get(&key).copied() {
            Some(TaskState::Running) => {}
            Some(other) => {
                return Err(DomainError::InvalidTransition {
                    from: other.as_str().to_string(),
                    to: TaskState::Succeeded.as_str().to_string(),
                });
            }
            None => return Err(DomainError::not_found("workflow_task", id.as_str())),
        }
        self.task_states.insert(key, TaskState::Succeeded);
        self.refresh_skips();
        self.refresh_terminal(now);
        Ok(())
    }

    /// Marks a task failed and skips downstream dependents.
    pub fn mark_failed(&mut self, id: &TaskId, error: impl Into<String>, now: Timestamp) -> DomainResult<()> {
        self.ensure_not_terminal()?;
        let key = id.as_str().to_string();
        match self.task_states.get(&key).copied() {
            Some(TaskState::Running) | Some(TaskState::Pending) | Some(TaskState::Ready) => {}
            Some(other) => {
                return Err(DomainError::InvalidTransition {
                    from: other.as_str().to_string(),
                    to: TaskState::Failed.as_str().to_string(),
                });
            }
            None => return Err(DomainError::not_found("workflow_task", id.as_str())),
        }
        self.task_states.insert(key.clone(), TaskState::Failed);
        self.task_errors.insert(key, error.into());
        self.refresh_skips();
        self.refresh_terminal(now);
        Ok(())
    }

    /// Cancels the run and all non-terminal tasks.
    pub fn cancel(&mut self, now: Timestamp) -> DomainResult<()> {
        if self.state.is_terminal() {
            return Err(DomainError::InvalidTransition {
                from: format!("{:?}", self.state),
                to: "cancelled".to_string(),
            });
        }
        for state in self.task_states.values_mut() {
            if !state.is_terminal() {
                *state = TaskState::Cancelled;
            }
        }
        self.state = WorkflowRunState::Cancelled;
        self.completed_at = Some(now);
        Ok(())
    }

    fn ensure_not_terminal(&self) -> DomainResult<()> {
        if self.state.is_terminal() {
            return Err(DomainError::Conflict(format!(
                "workflow {} is terminal",
                self.definition.name()
            )));
        }
        Ok(())
    }

    /// Returns task states map.
    pub fn task_states(&self) -> &BTreeMap<String, TaskState> {
        &self.task_states
    }
}

/// Marker kept for public API compatibility with lib exports.
#[derive(Debug, Clone)]
pub struct Workflow {
    definition: WorkflowDefinition,
}

impl Workflow {
    pub fn new(definition: WorkflowDefinition) -> DomainResult<Self> {
        definition.validate()?;
        Ok(Self { definition })
    }

    pub fn definition(&self) -> &WorkflowDefinition {
        &self.definition
    }

    pub fn start(&self) -> DomainResult<WorkflowRun> {
        WorkflowRun::new(self.definition.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    fn task(id: &str, deps: &[&str]) -> WorkflowTask {
        let mut t = WorkflowTask::new(id, id, "{}").unwrap();
        for d in deps {
            t = t.depends_on(*d);
        }
        t
    }

    #[test]
    fn topological_order_and_run() {
        let mut def = WorkflowDefinition::new("wf").unwrap();
        def.add_task(task("a", &[])).unwrap();
        def.add_task(task("b", &["a"])).unwrap();
        def.add_task(task("c", &["a"])).unwrap();
        def.add_task(task("d", &["b", "c"])).unwrap();
        let order = def.topological_order().unwrap();
        let pos: BTreeMap<_, _> = order.iter().enumerate().map(|(i, id)| (id.as_str(), i)).collect();
        assert!(pos["a"] < pos["b"]);
        assert!(pos["a"] < pos["c"]);
        assert!(pos["b"] < pos["d"]);
        assert!(pos["c"] < pos["d"]);

        let mut run = WorkflowRun::new(def).unwrap();
        assert_eq!(run.ready_tasks().len(), 1);
        run.mark_running(&TaskId::new("a"), ts(1)).unwrap();
        run.mark_succeeded(&TaskId::new("a"), ts(2)).unwrap();
        let mut ready: Vec<_> = run.ready_tasks().iter().map(|t| t.as_str().to_string()).collect();
        ready.sort();
        assert_eq!(ready, vec!["b", "c"]);
        run.mark_running(&TaskId::new("b"), ts(3)).unwrap();
        run.mark_failed(&TaskId::new("b"), "boom", ts(4)).unwrap();
        // d depends on failed b, so it is skipped downstream.
        assert_eq!(run.task_state(&TaskId::new("d")), Some(TaskState::Skipped));
        // c is independent of b and remains runnable; workflow is not terminal yet.
        assert_eq!(run.state(), WorkflowRunState::Running);
        assert_eq!(run.task_state(&TaskId::new("c")), Some(TaskState::Pending));
        run.mark_running(&TaskId::new("c"), ts(5)).unwrap();
        run.mark_succeeded(&TaskId::new("c"), ts(6)).unwrap();
        assert_eq!(run.state(), WorkflowRunState::Failed);
    }

    #[test]
    fn cycle_detected() {
        let mut def = WorkflowDefinition::new("wf").unwrap();
        def.add_task(task("a", &["b"])).unwrap();
        def.add_task(task("b", &["a"])).unwrap();
        let err = def.validate().unwrap_err();
        assert!(err.to_string().contains("cycle"));
    }
}
