//! Job model: identity, payload, priority, attempts, and lifecycle state.

use std::fmt;

use depot_core::{DomainError, DomainResult, Id, Timestamp};

/// Marker type for scheduler job identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum JobTag {}

/// Strongly typed job identifier.
pub type JobId = Id<JobTag>;

/// Lifecycle state of a job in the scheduler.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JobState {
    /// Waiting to become due or waiting in queue.
    Pending,
    /// Currently leased to a worker execution.
    Running,
    /// Completed successfully.
    Succeeded,
    /// Failed but may be retried.
    Failed,
    /// Exhausted retries or explicitly dead-lettered.
    DeadLettered,
    /// Cancelled before terminal execution.
    Cancelled,
}

impl JobState {
    /// Returns true when the state is terminal for normal execution.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            JobState::Succeeded | JobState::DeadLettered | JobState::Cancelled
        )
    }

    /// Stable machine-readable label.
    pub fn as_str(self) -> &'static str {
        match self {
            JobState::Pending => "pending",
            JobState::Running => "running",
            JobState::Succeeded => "succeeded",
            JobState::Failed => "failed",
            JobState::DeadLettered => "dead_lettered",
            JobState::Cancelled => "cancelled",
        }
    }
}

impl fmt::Display for JobState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A schedulable unit of work.
///
/// `payload` is an opaque string interpreted by the handler. Priority is
/// higher-is-more-important; FIFO order breaks ties for jobs with equal
/// priority and equal due time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    id: JobId,
    name: String,
    payload: String,
    priority: i32,
    max_attempts: u32,
    attempt: u32,
    run_at: Timestamp,
    created_at: Timestamp,
    cron: Option<String>,
}

impl Job {
    /// Creates a new job. `max_attempts` must be at least 1.
    pub fn new(
        id: impl Into<JobId>,
        name: impl Into<String>,
        payload: impl Into<String>,
        run_at: Timestamp,
        created_at: Timestamp,
    ) -> DomainResult<Self> {
        let name = name.into();
        let payload = payload.into();
        validate_job_fields(&name, &payload, 1)?;
        Ok(Self {
            id: id.into(),
            name,
            payload,
            priority: 0,
            max_attempts: 1,
            attempt: 0,
            run_at,
            created_at,
            cron: None,
        })
    }

    /// Builder: set priority (higher runs first among due jobs).
    pub fn with_priority(mut self, priority: i32) -> Self {
        self.priority = priority;
        self
    }

    /// Builder: set maximum attempts. Must be >= 1.
    pub fn with_max_attempts(mut self, max_attempts: u32) -> DomainResult<Self> {
        if max_attempts < 1 {
            return Err(DomainError::invalid(
                "max_attempts",
                "must be at least 1",
            ));
        }
        self.max_attempts = max_attempts;
        Ok(self)
    }

    /// Builder: attach the cron expression that generated this job instance.
    pub fn with_cron(mut self, cron: impl Into<String>) -> Self {
        let cron = cron.into();
        self.cron = if cron.trim().is_empty() {
            None
        } else {
            Some(cron)
        };
        self
    }

    /// Job identifier.
    pub fn id(&self) -> &JobId {
        &self.id
    }

    /// Human-readable job name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Opaque payload passed to handlers.
    pub fn payload(&self) -> &str {
        &self.payload
    }

    /// Scheduling priority; larger values are more important.
    pub fn priority(&self) -> i32 {
        self.priority
    }

    /// Maximum number of execution attempts.
    pub fn max_attempts(&self) -> u32 {
        self.max_attempts
    }

    /// Number of attempts already started.
    pub fn attempt(&self) -> u32 {
        self.attempt
    }

    /// Timestamp when the job becomes eligible to run.
    pub fn run_at(&self) -> Timestamp {
        self.run_at
    }

    /// Creation timestamp.
    pub fn created_at(&self) -> Timestamp {
        self.created_at
    }

    /// Optional cron expression source.
    pub fn cron(&self) -> Option<&str> {
        self.cron.as_deref()
    }

    /// Returns true when another attempt is permitted after a failure.
    pub fn has_remaining_attempts(&self) -> bool {
        self.attempt < self.max_attempts
    }

    /// Remaining attempts including none when exhausted.
    pub fn remaining_attempts(&self) -> u32 {
        self.max_attempts.saturating_sub(self.attempt)
    }

    /// Marks an attempt as started.
    pub fn begin_attempt(&mut self) -> DomainResult<u32> {
        if self.attempt >= self.max_attempts {
            return Err(DomainError::Conflict(format!(
                "job {} has exhausted attempts ({}/{})",
                self.id, self.attempt, self.max_attempts
            )));
        }
        self.attempt += 1;
        Ok(self.attempt)
    }

    /// Reschedules the job for a future attempt.
    pub fn reschedule(&mut self, run_at: Timestamp) {
        self.run_at = run_at;
    }

    /// Updates payload; empty payloads are rejected.
    pub fn set_payload(&mut self, payload: impl Into<String>) -> DomainResult<()> {
        let payload = payload.into();
        if payload.trim().is_empty() {
            return Err(DomainError::invalid("payload", "must not be empty"));
        }
        self.payload = payload;
        Ok(())
    }
}

fn validate_job_fields(name: &str, payload: &str, max_attempts: u32) -> DomainResult<()> {
    if name.trim().is_empty() {
        return Err(DomainError::invalid("name", "must not be empty"));
    }
    if payload.trim().is_empty() {
        return Err(DomainError::invalid("payload", "must not be empty"));
    }
    if max_attempts < 1 {
        return Err(DomainError::invalid("max_attempts", "must be at least 1"));
    }
    Ok(())
}

/// Mutable execution record tracked by the scheduler/worker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobRecord {
    job: Job,
    state: JobState,
    updated_at: Timestamp,
    last_error: Option<String>,
    lease_owner: Option<String>,
    lease_until: Option<Timestamp>,
    completed_at: Option<Timestamp>,
}

impl JobRecord {
    /// Creates a pending record for a job.
    pub fn pending(job: Job) -> Self {
        let updated_at = job.created_at();
        Self {
            job,
            state: JobState::Pending,
            updated_at,
            last_error: None,
            lease_owner: None,
            lease_until: None,
            completed_at: None,
        }
    }

    pub fn job(&self) -> &Job {
        &self.job
    }

    pub fn job_mut(&mut self) -> &mut Job {
        &mut self.job
    }

    pub fn state(&self) -> JobState {
        self.state
    }

    pub fn updated_at(&self) -> Timestamp {
        self.updated_at
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn lease_owner(&self) -> Option<&str> {
        self.lease_owner.as_deref()
    }

    pub fn lease_until(&self) -> Option<Timestamp> {
        self.lease_until
    }

    pub fn completed_at(&self) -> Option<Timestamp> {
        self.completed_at
    }

    /// Returns true if the record has an active lease at `now`.
    pub fn lease_active(&self, now: Timestamp) -> bool {
        match self.lease_until {
            Some(until) => until.millis() > now.millis(),
            None => false,
        }
    }

    /// Acquires an execution lease. Leases enforce at-most-one active execution.
    pub fn acquire_lease(
        &mut self,
        owner: impl Into<String>,
        now: Timestamp,
        lease_until: Timestamp,
    ) -> DomainResult<()> {
        let owner = owner.into();
        if owner.trim().is_empty() {
            return Err(DomainError::invalid("lease_owner", "must not be empty"));
        }
        if lease_until.millis() <= now.millis() {
            return Err(DomainError::invalid(
                "lease_until",
                "must be after current time",
            ));
        }
        if self.state.is_terminal() {
            return Err(DomainError::InvalidTransition {
                from: self.state.to_string(),
                to: JobState::Running.to_string(),
            });
        }
        if let Some(current_owner) = &self.lease_owner {
            if self.lease_active(now) && current_owner != &owner {
                return Err(DomainError::Conflict(format!(
                    "job {} is leased by {} until {}ms",
                    self.job.id(),
                    current_owner,
                    self.lease_until.map(|t| t.millis()).unwrap_or_default()
                )));
            }
        }
        self.state = JobState::Running;
        self.lease_owner = Some(owner);
        self.lease_until = Some(lease_until);
        self.updated_at = now;
        Ok(())
    }

    /// Extends an active lease (heartbeat).
    pub fn heartbeat(
        &mut self,
        owner: &str,
        now: Timestamp,
        lease_until: Timestamp,
    ) -> DomainResult<()> {
        if lease_until.millis() <= now.millis() {
            return Err(DomainError::invalid(
                "lease_until",
                "must be after current time",
            ));
        }
        match &self.lease_owner {
            Some(current) if current == owner => {
                if !self.lease_active(now) {
                    return Err(DomainError::Conflict(format!(
                        "lease for job {} has expired",
                        self.job.id()
                    )));
                }
                self.lease_until = Some(lease_until);
                self.updated_at = now;
                Ok(())
            }
            Some(current) => Err(DomainError::Conflict(format!(
                "job {} lease owned by {}, not {}",
                self.job.id(),
                current,
                owner
            ))),
            None => Err(DomainError::Conflict(format!(
                "job {} has no active lease",
                self.job.id()
            ))),
        }
    }

    /// Releases lease after completion/failure handling.
    pub fn clear_lease(&mut self, now: Timestamp) {
        self.lease_owner = None;
        self.lease_until = None;
        self.updated_at = now;
    }

    /// Marks the job succeeded.
    pub fn mark_succeeded(&mut self, now: Timestamp) -> DomainResult<()> {
        if self.state.is_terminal() {
            return Err(DomainError::InvalidTransition {
                from: self.state.to_string(),
                to: JobState::Succeeded.to_string(),
            });
        }
        self.state = JobState::Succeeded;
        self.completed_at = Some(now);
        self.last_error = None;
        self.clear_lease(now);
        Ok(())
    }

    /// Marks the job as failed and keeps it pending for retry.
    pub fn mark_retry_pending(
        &mut self,
        now: Timestamp,
        next_run_at: Timestamp,
        error: impl Into<String>,
    ) -> DomainResult<()> {
        if self.state.is_terminal() {
            return Err(DomainError::InvalidTransition {
                from: self.state.to_string(),
                to: JobState::Pending.to_string(),
            });
        }
        self.state = JobState::Pending;
        self.last_error = Some(error.into());
        self.job.reschedule(next_run_at);
        self.clear_lease(now);
        Ok(())
    }

    /// Marks the job as dead-lettered.
    pub fn mark_dead_lettered(&mut self, now: Timestamp, error: impl Into<String>) -> DomainResult<()> {
        if self.state == JobState::Succeeded || self.state == JobState::Cancelled {
            return Err(DomainError::InvalidTransition {
                from: self.state.to_string(),
                to: JobState::DeadLettered.to_string(),
            });
        }
        self.state = JobState::DeadLettered;
        self.last_error = Some(error.into());
        self.completed_at = Some(now);
        self.clear_lease(now);
        Ok(())
    }

    /// Cancels a non-terminal job.
    pub fn cancel(&mut self, now: Timestamp) -> DomainResult<()> {
        if self.state.is_terminal() {
            return Err(DomainError::InvalidTransition {
                from: self.state.to_string(),
                to: JobState::Cancelled.to_string(),
            });
        }
        self.state = JobState::Cancelled;
        self.completed_at = Some(now);
        self.clear_lease(now);
        Ok(())
    }

    /// Returns a job back to pending when its lease expired.
    pub fn recover_expired_lease(&mut self, now: Timestamp) -> bool {
        if self.state == JobState::Running && !self.lease_active(now) {
            self.state = JobState::Pending;
            self.last_error = Some("lease expired".to_string());
            self.clear_lease(now);
            return true;
        }
        false
    }

    /// Resets a terminal dead-lettered/cancelled record for replay.
    /// The job attempt counter is reset and the record becomes Pending.
    pub fn reset_for_replay(&mut self, now: Timestamp, run_at: Timestamp) -> DomainResult<()> {
        if !self.state.is_terminal() {
            return Err(DomainError::Conflict(
                "can only replay a terminal job record".to_string(),
            ));
        }
        self.state = JobState::Pending;
        self.updated_at = now;
        self.completed_at = None;
        self.last_error = None;
        self.lease_owner = None;
        self.lease_until = None;
        self.job.attempt = 0;
        self.job.run_at = run_at;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    #[test]
    fn job_builder_and_attempts() {
        let mut job = Job::new("job-1", "sync", "{}", ts(100), ts(0))
            .unwrap()
            .with_priority(5)
            .with_max_attempts(2)
            .unwrap()
            .with_cron("*/5 * * * *");
        assert_eq!(job.priority(), 5);
        assert_eq!(job.max_attempts(), 2);
        assert_eq!(job.attempt(), 0);
        assert_eq!(job.cron(), Some("*/5 * * * *"));
        assert!(job.has_remaining_attempts());
        assert_eq!(job.begin_attempt().unwrap(), 1);
        assert!(job.has_remaining_attempts());
        assert_eq!(job.begin_attempt().unwrap(), 2);
        assert!(!job.has_remaining_attempts());
        assert!(job.begin_attempt().is_err());
    }

    #[test]
    fn record_lease_and_success() {
        let job = Job::new("job-1", "sync", "{}", ts(100), ts(0)).unwrap();
        let mut rec = JobRecord::pending(job);
        rec.acquire_lease("worker-a", ts(100), ts(200)).unwrap();
        assert_eq!(rec.state(), JobState::Running);
        assert!(rec.lease_active(ts(150)));
        rec.heartbeat("worker-a", ts(150), ts(300)).unwrap();
        assert_eq!(rec.lease_until(), Some(ts(300)));
        rec.mark_succeeded(ts(180)).unwrap();
        assert_eq!(rec.state(), JobState::Succeeded);
        assert_eq!(rec.completed_at(), Some(ts(180)));
        assert!(rec.lease_owner().is_none());
    }

    #[test]
    fn expired_lease_recovers() {
        let job = Job::new("job-1", "sync", "{}", ts(100), ts(0))
            .unwrap()
            .with_max_attempts(2)
            .unwrap();
        let mut rec = JobRecord::pending(job);
        rec.job_mut().begin_attempt().unwrap();
        rec.acquire_lease("worker-a", ts(100), ts(150)).unwrap();
        assert!(rec.recover_expired_lease(ts(150)));
        assert_eq!(rec.state(), JobState::Pending);
        assert_eq!(rec.last_error(), Some("lease expired"));
    }
}
