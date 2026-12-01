//! Caller-driven worker loop.
//!
//! [`Worker::tick`] processes due jobs through a [`Handler`] trait. There are no
//! background threads; the caller controls time by passing `now`.

use std::collections::BTreeMap;

use depot_core::{DomainError, DomainResult, Timestamp};

use crate::dead_letter::{DeadLetterEntry, DeadLetterQueue, DeadLetterReason};
use crate::job::{Job, JobId, JobRecord, JobState};
use crate::queue::PriorityJobQueue;
use crate::retry::{RetryDecision, RetryPolicy};

/// Result returned by a job handler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandlerResult {
    /// Job completed successfully.
    Success,
    /// Job failed; policy may retry.
    Retry { error: String },
    /// Job failed permanently; do not retry.
    Reject { reason: String },
}

impl HandlerResult {
    pub fn retry(error: impl Into<String>) -> Self {
        Self::Retry {
            error: error.into(),
        }
    }

    pub fn reject(reason: impl Into<String>) -> Self {
        Self::Reject {
            reason: reason.into(),
        }
    }
}

/// Handler invoked by the worker for due jobs.
pub trait Handler {
    fn handle(&mut self, job: &Job, now: Timestamp) -> HandlerResult;
}

impl<F> Handler for F
where
    F: FnMut(&Job, Timestamp) -> HandlerResult,
{
    fn handle(&mut self, job: &Job, now: Timestamp) -> HandlerResult {
        self(job, now)
    }
}

/// Lease metadata for at-most-one execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobLease {
    pub job_id: JobId,
    pub owner: String,
    pub acquired_at: Timestamp,
    pub until: Timestamp,
    pub heartbeat_at: Timestamp,
}

impl JobLease {
    pub fn is_active(&self, now: Timestamp) -> bool {
        self.until.millis() > now.millis()
    }
}

/// Worker configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerConfig {
    /// Worker identity used for leases.
    pub owner: String,
    /// Maximum jobs processed per `tick`.
    pub max_jobs_per_tick: usize,
    /// Lease duration in milliseconds.
    pub lease_ms: i64,
    /// Maximum lease expirations before dead-lettering.
    pub max_lease_expirations: u32,
    /// Default retry policy when none is supplied per job.
    pub default_retry: RetryPolicy,
}

impl Default for WorkerConfig {
    fn default() -> Self {
        Self {
            owner: "worker-1".to_string(),
            max_jobs_per_tick: 32,
            lease_ms: 30_000,
            max_lease_expirations: 3,
            default_retry: RetryPolicy::None,
        }
    }
}

impl WorkerConfig {
    pub fn validate(&self) -> DomainResult<()> {
        if self.owner.trim().is_empty() {
            return Err(DomainError::invalid("owner", "must not be empty"));
        }
        if self.max_jobs_per_tick == 0 {
            return Err(DomainError::invalid(
                "max_jobs_per_tick",
                "must be > 0",
            ));
        }
        if self.lease_ms <= 0 {
            return Err(DomainError::invalid("lease_ms", "must be > 0"));
        }
        self.default_retry.validate()
    }
}

/// Report returned by [`Worker::tick`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkerTickReport {
    pub now: i64,
    pub due_seen: usize,
    pub processed: usize,
    pub succeeded: usize,
    pub retried: usize,
    pub dead_lettered: usize,
    pub recovered_leases: usize,
    pub skipped_active_lease: usize,
    pub errors: Vec<String>,
}

impl WorkerTickReport {
    pub fn has_errors(&self) -> bool {
        !self.errors.is_empty()
    }
}

/// Caller-driven worker that owns queue, records, and dead-letter queue.
#[derive(Debug)]
pub struct Worker {
    config: WorkerConfig,
    queue: PriorityJobQueue,
    records: BTreeMap<String, JobRecord>,
    dead_letters: DeadLetterQueue,
    lease_expirations: BTreeMap<String, u32>,
}

impl Worker {
    /// Creates a worker with validated config.
    pub fn new(config: WorkerConfig) -> DomainResult<Self> {
        config.validate()?;
        Ok(Self {
            config,
            queue: PriorityJobQueue::new(),
            records: BTreeMap::new(),
            dead_letters: DeadLetterQueue::new(),
            lease_expirations: BTreeMap::new(),
        })
    }

    /// Returns worker config.
    pub fn config(&self) -> &WorkerConfig {
        &self.config
    }

    /// Returns the dead-letter queue.
    pub fn dead_letters(&self) -> &DeadLetterQueue {
        &self.dead_letters
    }

    /// Mutable dead-letter queue access.
    pub fn dead_letters_mut(&mut self) -> &mut DeadLetterQueue {
        &mut self.dead_letters
    }

    /// Returns a job record by id.
    pub fn record(&self, job_id: &JobId) -> Option<&JobRecord> {
        self.records.get(job_id.as_str())
    }

    /// Returns all records.
    pub fn records(&self) -> impl Iterator<Item = &JobRecord> {
        self.records.values()
    }

    /// Enqueues a job as pending.
    pub fn enqueue(&mut self, job: Job) -> DomainResult<()> {
        let id = job.id().as_str().to_string();
        if self.records.contains_key(&id) {
            return Err(DomainError::Conflict(format!("job {id} already exists")));
        }
        let rec = JobRecord::pending(job);
        self.queue.push(rec.clone());
        self.records.insert(id, rec);
        Ok(())
    }

    /// Re-enqueues an existing pending record, used by scheduler/service.
    pub fn enqueue_record(&mut self, record: JobRecord) -> DomainResult<()> {
        let id = record.job().id().as_str().to_string();
        if self.records.contains_key(&id) {
            return Err(DomainError::Conflict(format!("job {id} already exists")));
        }
        self.queue.push(record.clone());
        self.records.insert(id, record);
        Ok(())
    }

    /// Cancels a known job.
    pub fn cancel(&mut self, job_id: &JobId, now: Timestamp) -> DomainResult<()> {
        let id = job_id.as_str().to_string();
        let rec = self.records.get_mut(&id).ok_or_else(|| {
            DomainError::not_found("job", job_id.as_str())
        })?;
        rec.cancel(now)?;
        self.queue.remove_job(job_id);
        Ok(())
    }

    /// Renews a lease heartbeat for a running job.
    pub fn heartbeat(&mut self, job_id: &JobId, now: Timestamp) -> DomainResult<JobLease> {
        let id = job_id.as_str().to_string();
        let rec = self.records.get_mut(&id).ok_or_else(|| {
            DomainError::not_found("job", job_id.as_str())
        })?;
        let until = now.plus_millis(self.config.lease_ms);
        rec.heartbeat(&self.config.owner, now, until)?;
        Ok(JobLease {
            job_id: rec.job().id().clone(),
            owner: self.config.owner.clone(),
            acquired_at: now,
            until,
            heartbeat_at: now,
        })
    }

    /// Processes due jobs once.
    pub fn tick<H: Handler>(
        &mut self,
        now: Timestamp,
        handler: &mut H,
        retry_policy: Option<&RetryPolicy>,
    ) -> WorkerTickReport {
        let mut report = WorkerTickReport {
            now: now.millis(),
            ..WorkerTickReport::default()
        };
        self.recover_expired_leases(now, &mut report);

        let due = self.queue.drain_due(now);
        report.due_seen = due.len();
        for queued in due.into_iter().take(self.config.max_jobs_per_tick) {
            self.process_due(queued.record, now, handler, retry_policy, &mut report);
        }
        report
    }

    fn recover_expired_leases(&mut self, now: Timestamp, report: &mut WorkerTickReport) {
        let ids: Vec<String> = self.records.keys().cloned().collect();
        for id in ids {
            let Some(rec) = self.records.get_mut(&id) else {
                continue;
            };
            if rec.state() != JobState::Running {
                continue;
            }
            if rec.lease_active(now) {
                continue;
            }
            let count = self.lease_expirations.entry(id.clone()).or_insert(0);
            *count += 1;
            let expired_count = *count;
            let job_id = rec.job().id().clone();
            if expired_count >= self.config.max_lease_expirations {
                let err = format!("lease expired {expired_count} times");
                if rec.mark_dead_lettered(now, &err).is_ok() {
                    let entry = DeadLetterEntry::from_record(
                        rec,
                        DeadLetterReason::LeaseExpired {
                            count: expired_count,
                        },
                        err.clone(),
                        now,
                    );
                    let _ = self.dead_letters.push(entry);
                    self.queue.remove_job(&job_id);
                    report.dead_lettered += 1;
                }
            } else if rec.recover_expired_lease(now) {
                report.recovered_leases += 1;
                self.queue.push(rec.clone());
            }
        }
    }

    fn process_due<H: Handler>(
        &mut self,
        mut queued_record: JobRecord,
        now: Timestamp,
        handler: &mut H,
        retry_policy: Option<&RetryPolicy>,
        report: &mut WorkerTickReport,
    ) {
        let id = queued_record.job().id().as_str().to_string();
        let Some(current) = self.records.get(&id).cloned() else {
            report.errors.push(format!("missing record for job {id}"));
            return;
        };

        if current.state().is_terminal() {
            return;
        }
        if current.state() == JobState::Running && current.lease_active(now) {
            report.skipped_active_lease += 1;
            return;
        }

        let lease_until = now.plus_millis(self.config.lease_ms);
        queued_record = current;
        if let Err(e) = queued_record.job_mut().begin_attempt() {
            let err = e.to_string();
            let _ = queued_record.mark_dead_lettered(now, &err);
            let entry = DeadLetterEntry::from_record(
                &queued_record,
                DeadLetterReason::RetriesExhausted,
                err,
                now,
            );
            let _ = self.dead_letters.push(entry);
            self.records.insert(id.clone(), queued_record);
            report.dead_lettered += 1;
            return;
        }
        if let Err(e) = queued_record.acquire_lease(&self.config.owner, now, lease_until) {
            report
                .errors
                .push(format!("lease acquire failed for {id}: {e}"));
            self.records.insert(id, queued_record);
            return;
        }
        self.records.insert(id.clone(), queued_record.clone());
        report.processed += 1;

        let result = handler.handle(queued_record.job(), now);
        let Some(rec) = self.records.get_mut(&id) else {
            report.errors.push(format!("record vanished for job {id}"));
            return;
        };

        match result {
            HandlerResult::Success => {
                if rec.mark_succeeded(now).is_ok() {
                    report.succeeded += 1;
                }
            }
            HandlerResult::Reject { reason } => {
                let err = reason.clone();
                if rec.mark_dead_lettered(now, &err).is_ok() {
                    let entry = DeadLetterEntry::from_record(
                        rec,
                        DeadLetterReason::Rejected { reason },
                        err,
                        now,
                    );
                    let _ = self.dead_letters.push(entry);
                    report.dead_lettered += 1;
                }
            }
            HandlerResult::Retry { error } => {
                let policy = retry_policy.unwrap_or(&self.config.default_retry);
                let attempt = rec.job().attempt();
                let has_remaining = rec.job().has_remaining_attempts();
                let decision = if !has_remaining {
                    RetryDecision::Exhausted
                } else {
                    policy.decide(attempt, now, rec.job().id())
                };
                match decision {
                    RetryDecision::RetryAt(next) => {
                        if rec.mark_retry_pending(now, next, &error).is_ok() {
                            self.queue.push(rec.clone());
                            report.retried += 1;
                        }
                    }
                    RetryDecision::Exhausted => {
                        let err = error;
                        if rec.mark_dead_lettered(now, &err).is_ok() {
                            let entry = DeadLetterEntry::from_record(
                                rec,
                                DeadLetterReason::RetriesExhausted,
                                err,
                                now,
                            );
                            let _ = self.dead_letters.push(entry);
                            report.dead_lettered += 1;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    #[test]
    fn tick_processes_due_job() {
        let mut worker = Worker::new(WorkerConfig::default()).unwrap();
        let job = Job::new("j1", "sync", "{}", ts(0), ts(0)).unwrap();
        worker.enqueue(job).unwrap();
        let mut handler = |_job: &Job, _now: Timestamp| HandlerResult::Success;
        let report = worker.tick(ts(0), &mut handler, None);
        assert_eq!(report.processed, 1);
        assert_eq!(report.succeeded, 1);
        assert_eq!(
            worker.record(&JobId::new("j1")).unwrap().state(),
            JobState::Succeeded
        );
    }

    #[test]
    fn retry_then_dead_letter() {
        let mut worker = Worker::new(WorkerConfig::default()).unwrap();
        let job = Job::new("j1", "sync", "{}", ts(0), ts(0))
            .unwrap()
            .with_max_attempts(2)
            .unwrap();
        worker.enqueue(job).unwrap();
        let policy = RetryPolicy::Fixed {
            delay_ms: 100,
            max_retries: 5,
        };
        let mut handler = |_job: &Job, _now: Timestamp| HandlerResult::retry("boom");
        let r1 = worker.tick(ts(0), &mut handler, Some(&policy));
        assert_eq!(r1.retried, 1);
        let r2 = worker.tick(ts(100), &mut handler, Some(&policy));
        assert_eq!(r2.dead_lettered, 1);
        assert_eq!(worker.dead_letters().len(), 1);
    }

    #[test]
    fn lease_prevents_double_execution() {
        let mut worker = Worker::new(WorkerConfig {
            lease_ms: 1000,
            ..WorkerConfig::default()
        })
        .unwrap();
        let job = Job::new("j1", "sync", "{}", ts(0), ts(0)).unwrap();
        worker.enqueue(job).unwrap();
        let mut handler = |_job: &Job, _now: Timestamp| HandlerResult::Success;
        let r1 = worker.tick(ts(0), &mut handler, None);
        assert_eq!(r1.succeeded, 1);
        // Re-enqueue same id is rejected; but a second tick should not process terminal.
        let r2 = worker.tick(ts(10), &mut handler, None);
        assert_eq!(r2.processed, 0);
    }
}
