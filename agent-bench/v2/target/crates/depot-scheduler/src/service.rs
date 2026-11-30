//! Scheduler service facade.
//!
//! `SchedulerService` composes cron schedules, the priority queue/worker,
//! dead-letter retention, and workflow runs behind one deterministic,
//! clock-injected API. All time advances through explicit `Timestamp`
//! parameters; the service never reads wall-clock time.

use std::collections::BTreeMap;

use depot_core::{DomainError, DomainResult, Timestamp};

use crate::calendar::CalendarWindow;
use crate::cron::CronExpr;
use crate::dead_letter::{DeadLetterEntry, DeadLetterQueue};
use crate::job::{Job, JobId, JobRecord, JobState};
use crate::retry::RetryPolicy;
use crate::worker::{Handler, Worker, WorkerConfig, WorkerTickReport};
use crate::workflow::{WorkflowDefinition, WorkflowRun};

/// A registered cron schedule that enqueues job instances.
#[derive(Debug, Clone)]
pub struct ScheduleRequest {
    /// Stable schedule name; used as dedupe key.
    pub name: String,
    /// Cron expression (5 fields).
    pub cron: String,
    /// Payload attached to each enqueued instance.
    pub payload: String,
    /// Job priority for instances.
    pub priority: i32,
    /// Max attempts for instances.
    pub max_attempts: u32,
    /// Optional calendar gate: fire only when allowed.
    pub calendar: Option<CalendarWindow>,
    /// Retry policy applied on handler-reported retry.
    pub retry: RetryPolicy,
}

impl ScheduleRequest {
    /// Creates a schedule with defaults: empty payload, priority 0, 1 attempt,
    /// no calendar, no retry.
    pub fn new(name: impl Into<String>, cron: impl Into<String>) -> DomainResult<Self> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(DomainError::invalid("schedule.name", "must not be empty"));
        }
        let cron = cron.into();
        CronExpr::parse(&cron)?; // validate eagerly
        Ok(Self {
            name,
            cron,
            payload: String::new(),
            priority: 0,
            max_attempts: 1,
            calendar: None,
            retry: RetryPolicy::None,
        })
    }

    /// Sets payload.
    pub fn with_payload(mut self, payload: impl Into<String>) -> Self {
        self.payload = payload.into();
        self
    }

    /// Sets priority.
    pub fn with_priority(mut self, priority: i32) -> Self {
        self.priority = priority;
        self
    }

    /// Sets max attempts (>= 1).
    pub fn with_max_attempts(mut self, max_attempts: u32) -> DomainResult<Self> {
        if max_attempts < 1 {
            return Err(DomainError::invalid(
                "schedule.max_attempts",
                "must be at least 1",
            ));
        }
        self.max_attempts = max_attempts;
        Ok(self)
    }

    /// Sets calendar gate.
    pub fn with_calendar(mut self, calendar: CalendarWindow) -> Self {
        self.calendar = Some(calendar);
        self
    }

    /// Sets retry policy.
    pub fn with_retry(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    /// Validates and returns the parsed cron expression.
    pub fn validate(&self) -> DomainResult<CronExpr> {
        if self.name.trim().is_empty() {
            return Err(DomainError::invalid("schedule.name", "must not be empty"));
        }
        if self.max_attempts < 1 {
            return Err(DomainError::invalid(
                "schedule.max_attempts",
                "must be at least 1",
            ));
        }
        Ok(CronExpr::parse(&self.cron)?)
    }
}

/// Internal registered schedule state.
#[derive(Debug, Clone)]
struct RegisteredSchedule {
    request: ScheduleRequest,
    cron: CronExpr,
    next_fire: Option<Timestamp>,
    last_enqueued_fire: Option<Timestamp>,
    paused: bool,
    instances_enqueued: u64,
}

/// Aggregated scheduler snapshot for observability.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SchedulerSnapshot {
    pub total_jobs: usize,
    pub pending_jobs: usize,
    pub running_jobs: usize,
    pub succeeded_jobs: usize,
    pub dead_lettered_jobs: usize,
    pub cancelled_jobs: usize,
    pub dead_letter_entries: usize,
    pub active_workflows: usize,
    pub terminal_workflows: usize,
}

impl SchedulerSnapshot {
    /// True when there is no active/pending work tracked by the service.
    pub fn is_quiescent(&self) -> bool {
        self.pending_jobs == 0 && self.running_jobs == 0 && self.active_workflows == 0
    }
}

/// Top-level scheduler service.
#[derive(Debug)]
pub struct SchedulerService {
    worker: Worker,
    schedules: BTreeMap<String, RegisteredSchedule>,
    workflows: BTreeMap<String, WorkflowRun>,
    workflow_counter: u64,
}

impl SchedulerService {
    /// Creates a service with the given worker configuration.
    pub fn new(config: WorkerConfig) -> DomainResult<Self> {
        config.validate()?;
        Ok(Self {
            worker: Worker::new(config)?,
            schedules: BTreeMap::new(),
            workflows: BTreeMap::new(),
            workflow_counter: 1,
        })
    }

    /// Creates a service with default worker configuration.
    pub fn with_defaults() -> Self {
        Self::new(WorkerConfig::default()).expect("default worker config is valid")
    }

    /// Returns the worker configuration.
    pub fn worker_config(&self) -> &WorkerConfig {
        self.worker.config()
    }

    /// Returns the dead-letter queue.
    pub fn dead_letters(&self) -> &DeadLetterQueue {
        self.worker.dead_letters()
    }

    /// Returns mutable dead-letter queue access.
    pub fn dead_letters_mut(&mut self) -> &mut DeadLetterQueue {
        self.worker.dead_letters_mut()
    }

    /// Registers or replaces a cron schedule. Next fire is computed strictly
    /// after `now`.
    pub fn register_schedule(
        &mut self,
        request: ScheduleRequest,
        now: Timestamp,
    ) -> DomainResult<()> {
        let cron = request.validate()?;
        let next_fire = cron.next_after(now);
        let schedule = RegisteredSchedule {
            request,
            cron,
            next_fire,
            last_enqueued_fire: None,
            paused: false,
            instances_enqueued: 0,
        };
        self.schedules
            .insert(schedule.request.name.clone(), schedule);
        Ok(())
    }

    /// Removes a schedule. Already-enqueued jobs are unaffected.
    pub fn remove_schedule(&mut self, name: &str) -> bool {
        self.schedules.remove(name).is_some()
    }

    /// Pauses a schedule.
    pub fn pause_schedule(&mut self, name: &str) -> DomainResult<()> {
        let schedule = self
            .schedules
            .get_mut(name)
            .ok_or_else(|| DomainError::not_found("schedule", name))?;
        schedule.paused = true;
        Ok(())
    }

    /// Resumes a paused schedule, recomputing next fire from `now`.
    pub fn resume_schedule(&mut self, name: &str, now: Timestamp) -> DomainResult<()> {
        let schedule = self
            .schedules
            .get_mut(name)
            .ok_or_else(|| DomainError::not_found("schedule", name))?;
        schedule.paused = false;
        schedule.next_fire = schedule.cron.next_after(now);
        Ok(())
    }

    /// Returns registered schedule names in sorted order.
    pub fn schedule_names(&self) -> Vec<String> {
        self.schedules.keys().cloned().collect()
    }

    /// Returns next fire time for a schedule.
    pub fn next_fire(&self, name: &str) -> Option<Timestamp> {
        self.schedules.get(name).and_then(|s| s.next_fire)
    }

    /// Enqueues a one-off job directly.
    pub fn enqueue(&mut self, job: Job) -> DomainResult<()> {
        self.worker.enqueue(job)
    }

    /// Enqueues an existing record (e.g. replayed dead-letter).
    pub fn enqueue_record(&mut self, record: JobRecord) -> DomainResult<()> {
        self.worker.enqueue_record(record)
    }

    /// Cancels a queued job by id. Returns true when the worker accepted the
    /// cancel request.
    pub fn cancel_job(&mut self, job_id: &JobId, now: Timestamp) -> bool {
        self.worker.cancel(job_id, now).is_ok()
    }

    /// Records a heartbeat for a running leased job.
    pub fn heartbeat(
        &mut self,
        job_id: &JobId,
        now: Timestamp,
    ) -> DomainResult<crate::worker::JobLease> {
        self.worker.heartbeat(job_id, now)
    }

    /// Returns a job record by id.
    pub fn job_record(&self, job_id: &JobId) -> Option<&JobRecord> {
        self.worker.record(job_id)
    }

    /// Returns all job records.
    pub fn job_records(&self) -> impl Iterator<Item = &JobRecord> {
        self.worker.records()
    }

    /// Advances schedules and processes due jobs using the worker's default
    /// retry behavior.
    pub fn tick<H: Handler>(
        &mut self,
        now: Timestamp,
        handler: &mut H,
    ) -> DomainResult<WorkerTickReport> {
        self.advance_schedules(now)?;
        Ok(self.worker.tick(now, handler, None))
    }

    /// Advances schedules and processes due jobs with an explicit retry policy.
    pub fn tick_with_retry<H: Handler>(
        &mut self,
        now: Timestamp,
        handler: &mut H,
        retry: &RetryPolicy,
    ) -> DomainResult<WorkerTickReport> {
        self.advance_schedules(now)?;
        Ok(self.worker.tick(now, handler, Some(retry)))
    }

    fn advance_schedules(&mut self, now: Timestamp) -> DomainResult<()> {
        let names: Vec<String> = self.schedules.keys().cloned().collect();
        for name in names {
            self.advance_one_schedule(&name, now)?;
        }
        Ok(())
    }

    fn advance_one_schedule(&mut self, name: &str, now: Timestamp) -> DomainResult<()> {
        for _ in 0..1024 {
            let (due, cron, request, last_enqueued_fire, instances) = {
                let Some(schedule) = self.schedules.get(name) else {
                    return Ok(());
                };
                if schedule.paused {
                    return Ok(());
                }
                let Some(next_fire) = schedule.next_fire else {
                    return Ok(());
                };
                if next_fire.millis() > now.millis() {
                    return Ok(());
                }
                (
                    next_fire,
                    schedule.cron.clone(),
                    schedule.request.clone(),
                    schedule.last_enqueued_fire,
                    schedule.instances_enqueued,
                )
            };

            let next_after_due = cron.next_after(due);

            let calendar_allowed = request
                .calendar
                .as_ref()
                .map(|c| c.allows(due))
                .unwrap_or(true);
            let should_enqueue =
                last_enqueued_fire.map(|t| t.millis()) != Some(due.millis()) && calendar_allowed;

            if should_enqueue {
                let job_id = JobId::new(format!(
                    "sched:{}:{}:{}",
                    request.name,
                    due.millis(),
                    instances
                ));
                let mut job = Job::new(job_id, &request.name, &request.payload, now, due)?;
                job = job.with_priority(request.priority);
                job = job.with_max_attempts(request.max_attempts)?;
                job = job.with_cron(request.cron.clone());

                match self.worker.enqueue(job) {
                    Ok(()) => {}
                    Err(DomainError::Conflict(_)) => {}
                    Err(e) => return Err(e),
                }
                if let Some(schedule) = self.schedules.get_mut(name) {
                    schedule.instances_enqueued = schedule.instances_enqueued.saturating_add(1);
                    schedule.last_enqueued_fire = Some(due);
                    schedule.next_fire = next_after_due;
                }
            } else if let Some(schedule) = self.schedules.get_mut(name) {
                schedule.last_enqueued_fire = Some(due);
                schedule.next_fire = next_after_due;
            }

            let Some(next_fire) = self.schedules.get(name).and_then(|s| s.next_fire) else {
                return Ok(());
            };
            if next_fire.millis() > now.millis() {
                return Ok(());
            }
        }
        Ok(())
    }

    /// Registers a workflow definition and starts a run.
    pub fn start_workflow(&mut self, definition: WorkflowDefinition) -> DomainResult<String> {
        let run = WorkflowRun::new(definition)?;
        let id = format!("wf-{}-{}", run.definition().name(), self.workflow_counter);
        self.workflow_counter = self.workflow_counter.saturating_add(1);
        self.workflows.insert(id.clone(), run);
        Ok(id)
    }

    /// Returns a workflow run by service id.
    pub fn workflow_run(&self, run_id: &str) -> Option<&WorkflowRun> {
        self.workflows.get(run_id)
    }

    /// Returns mutable workflow run by service id.
    pub fn workflow_run_mut(&mut self, run_id: &str) -> Option<&mut WorkflowRun> {
        self.workflows.get_mut(run_id)
    }

    /// Lists workflow run ids in sorted order.
    pub fn workflow_ids(&self) -> Vec<String> {
        self.workflows.keys().cloned().collect()
    }

    /// Removes terminal workflow runs, returning the number removed.
    pub fn gc_terminal_workflows(&mut self) -> usize {
        let before = self.workflows.len();
        self.workflows.retain(|_, run| !run.state().is_terminal());
        before - self.workflows.len()
    }

    /// Drains dead-letter entries.
    pub fn drain_dead_letters(&mut self) -> Vec<DeadLetterEntry> {
        self.worker.dead_letters_mut().drain()
    }

    /// Requeues a dead-lettered/terminal job record as pending at `run_at`.
    pub fn replay_dead_letter(
        &mut self,
        mut record: JobRecord,
        now: Timestamp,
        run_at: Timestamp,
    ) -> DomainResult<()> {
        if !record.state().is_terminal() {
            return Err(DomainError::Conflict(
                "can only replay terminal dead-lettered records".to_string(),
            ));
        }
        record.reset_for_replay(now, run_at)?;
        self.worker.enqueue_record(record)
    }

    /// Returns a snapshot of service state.
    pub fn snapshot(&self) -> SchedulerSnapshot {
        let mut snap = SchedulerSnapshot::default();
        for rec in self.worker.records() {
            snap.total_jobs += 1;
            match rec.state() {
                JobState::Pending => snap.pending_jobs += 1,
                JobState::Running => snap.running_jobs += 1,
                JobState::Succeeded => snap.succeeded_jobs += 1,
                JobState::Failed | JobState::DeadLettered => snap.dead_lettered_jobs += 1,
                JobState::Cancelled => snap.cancelled_jobs += 1,
            }
        }
        snap.dead_letter_entries = self.worker.dead_letters().len();
        for run in self.workflows.values() {
            if run.state().is_terminal() {
                snap.terminal_workflows += 1;
            } else {
                snap.active_workflows += 1;
            }
        }
        snap
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::{BusinessHours, Weekday};
    use crate::worker::HandlerResult;

    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    struct OkHandler;
    impl Handler for OkHandler {
        fn handle(&mut self, _job: &Job, _now: Timestamp) -> HandlerResult {
            HandlerResult::Success
        }
    }

    #[test]
    fn register_and_tick_schedule() {
        let mut svc = SchedulerService::with_defaults();
        let req = ScheduleRequest::new("cleanup", "* * * * *")
            .unwrap()
            .with_payload("p")
            .with_priority(5);
        svc.register_schedule(req, ts(0)).unwrap();
        assert_eq!(svc.schedule_names(), vec!["cleanup".to_string()]);
        let report = svc.tick(ts(60_000), &mut OkHandler).unwrap();
        assert!(report.processed >= 1);
        let snap = svc.snapshot();
        assert!(snap.succeeded_jobs >= 1);
    }

    #[test]
    fn calendar_gates_schedule() {
        let mut svc = SchedulerService::with_defaults();
        let cal = CalendarWindow::new(
            [Weekday::Mon],
            BusinessHours::new(0, 0, 0, 1).unwrap(),
        )
        .unwrap();
        let req = ScheduleRequest::new("mon", "* * * * *")
            .unwrap()
            .with_calendar(cal);
        svc.register_schedule(req, ts(0)).unwrap();
        // 1970-01-01 00:01 UTC is Thursday.
        let report = svc.tick(ts(60_000), &mut OkHandler).unwrap();
        assert_eq!(report.processed, 0);
    }

    #[test]
    fn workflow_run_via_service() {
        let mut svc = SchedulerService::with_defaults();
        let mut def = WorkflowDefinition::new("wf").unwrap();
        def.add_task(crate::workflow::WorkflowTask::new("a", "A", "{}").unwrap())
            .unwrap();
        let id = svc.start_workflow(def).unwrap();
        let run = svc.workflow_run_mut(&id).unwrap();
        let ready: Vec<_> = run
            .ready_tasks()
            .iter()
            .map(|t| t.as_str().to_string())
            .collect();
        assert_eq!(ready, vec!["a"]);
        run.mark_running(&crate::workflow::TaskId::new("a"), ts(1))
            .unwrap();
        run.mark_succeeded(&crate::workflow::TaskId::new("a"), ts(2))
            .unwrap();
        assert_eq!(
            svc.workflow_run(&id).unwrap().state(),
            crate::workflow::WorkflowRunState::Succeeded
        );
        assert_eq!(svc.gc_terminal_workflows(), 1);
    }

    #[test]
    fn snapshot_quiescent() {
        let svc = SchedulerService::with_defaults();
        assert!(svc.snapshot().is_quiescent());
    }
}
