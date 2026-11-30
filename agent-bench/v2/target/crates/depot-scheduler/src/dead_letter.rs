//! Dead-letter queue for jobs that cannot be completed successfully.
//!
//! Entries capture failure context so operators or automated processes can inspect,
//! replay, or discard them.

use depot_core::{DomainError, DomainResult, Timestamp};

use crate::job::{Job, JobId, JobRecord, JobState};

/// Why a job was moved to the dead-letter queue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeadLetterReason {
    /// The job exceeded its configured maximum attempts.
    RetriesExhausted,
    /// The handler explicitly rejected the job as non-retryable.
    Rejected { reason: String },
    /// The job was cancelled while being handled.
    Cancelled,
    /// Lease expired too many times / execution could not be guaranteed.
    LeaseExpired { count: u32 },
    /// A workflow dependency failed and downstream execution was skipped.
    WorkflowDependencyFailed { workflow: String, task: String },
    /// Caller-provided reason.
    Other(String),
}

impl DeadLetterReason {
    /// Stable label for reporting.
    pub fn code(&self) -> &'static str {
        match self {
            DeadLetterReason::RetriesExhausted => "retries_exhausted",
            DeadLetterReason::Rejected { .. } => "rejected",
            DeadLetterReason::Cancelled => "cancelled",
            DeadLetterReason::LeaseExpired { .. } => "lease_expired",
            DeadLetterReason::WorkflowDependencyFailed { .. } => "workflow_dependency_failed",
            DeadLetterReason::Other(_) => "other",
        }
    }
}

impl std::fmt::Display for DeadLetterReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeadLetterReason::RetriesExhausted => write!(f, "retries exhausted"),
            DeadLetterReason::Rejected { reason } => write!(f, "rejected: {reason}"),
            DeadLetterReason::Cancelled => write!(f, "cancelled"),
            DeadLetterReason::LeaseExpired { count } => {
                write!(f, "lease expired {count} times")
            }
            DeadLetterReason::WorkflowDependencyFailed { workflow, task } => {
                write!(f, "workflow {workflow} dependency failed at {task}")
            }
            DeadLetterReason::Other(msg) => write!(f, "{msg}"),
        }
    }
}

/// A dead-lettered job with failure context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeadLetterEntry {
    job: Job,
    reason: DeadLetterReason,
    error: String,
    dead_lettered_at: Timestamp,
    attempts: u32,
    last_state: JobState,
}

impl DeadLetterEntry {
    /// Creates a dead-letter entry from a job record.
    pub fn from_record(
        record: &JobRecord,
        reason: DeadLetterReason,
        error: impl Into<String>,
        dead_lettered_at: Timestamp,
    ) -> Self {
        Self {
            job: record.job().clone(),
            reason,
            error: error.into(),
            dead_lettered_at,
            attempts: record.job().attempt(),
            last_state: record.state(),
        }
    }

    /// Creates an entry directly from a job snapshot.
    pub fn new(
        job: Job,
        reason: DeadLetterReason,
        error: impl Into<String>,
        dead_lettered_at: Timestamp,
        attempts: u32,
        last_state: JobState,
    ) -> Self {
        Self {
            job,
            reason,
            error: error.into(),
            dead_lettered_at,
            attempts,
            last_state,
        }
    }

    pub fn job(&self) -> &Job {
        &self.job
    }

    pub fn job_id(&self) -> &JobId {
        self.job.id()
    }

    pub fn reason(&self) -> &DeadLetterReason {
        &self.reason
    }

    pub fn error(&self) -> &str {
        &self.error
    }

    pub fn dead_lettered_at(&self) -> Timestamp {
        self.dead_lettered_at
    }

    pub fn attempts(&self) -> u32 {
        self.attempts
    }

    pub fn last_state(&self) -> JobState {
        self.last_state
    }
}

/// In-memory dead-letter queue.
///
/// The queue preserves insertion order and supports lookup/removal by job id.
#[derive(Debug, Clone, Default)]
pub struct DeadLetterQueue {
    entries: Vec<DeadLetterEntry>,
}

impl DeadLetterQueue {
    /// Creates an empty dead-letter queue.
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Number of dead-lettered entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns true when there are no entries.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Pushes an entry. Duplicate job ids are rejected to keep replay explicit.
    pub fn push(&mut self, entry: DeadLetterEntry) -> DomainResult<()> {
        if self
            .entries
            .iter()
            .any(|e| e.job_id().as_str() == entry.job_id().as_str())
        {
            return Err(DomainError::Conflict(format!(
                "dead-letter entry for job {} already exists",
                entry.job_id()
            )));
        }
        self.entries.push(entry);
        Ok(())
    }

    /// Returns all entries in insertion order.
    pub fn entries(&self) -> &[DeadLetterEntry] {
        &self.entries
    }

    /// Finds an entry by job id.
    pub fn get(&self, job_id: &JobId) -> Option<&DeadLetterEntry> {
        self.entries
            .iter()
            .find(|e| e.job_id().as_str() == job_id.as_str())
    }

    /// Removes and returns an entry by job id.
    pub fn remove(&mut self, job_id: &JobId) -> Option<DeadLetterEntry> {
        let idx = self
            .entries
            .iter()
            .position(|e| e.job_id().as_str() == job_id.as_str());
        idx.map(|i| self.entries.remove(i))
    }

    /// Drains all entries.
    pub fn drain(&mut self) -> Vec<DeadLetterEntry> {
        std::mem::take(&mut self.entries)
    }

    /// Retains only entries matching the predicate.
    pub fn retain<F: FnMut(&DeadLetterEntry) -> bool>(&mut self, f: F) {
        self.entries.retain(f);
    }

    /// Returns entries matching a reason code.
    pub fn by_reason_code(&self, code: &str) -> Vec<&DeadLetterEntry> {
        self.entries
            .iter()
            .filter(|e| e.reason().code() == code)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::{Job, JobRecord};

    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    #[test]
    fn push_get_remove() {
        let mut dlq = DeadLetterQueue::new();
        let job = Job::new("j1", "sync", "{}", ts(0), ts(0)).unwrap();
        let rec = JobRecord::pending(job);
        let entry = DeadLetterEntry::from_record(
            &rec,
            DeadLetterReason::RetriesExhausted,
            "boom",
            ts(10),
        );
        dlq.push(entry.clone()).unwrap();
        assert_eq!(dlq.len(), 1);
        assert_eq!(dlq.get(&JobId::new("j1")).unwrap().error(), "boom");
        let removed = dlq.remove(&JobId::new("j1")).unwrap();
        assert_eq!(removed.job_id().as_str(), "j1");
        assert!(dlq.is_empty());
    }

    #[test]
    fn duplicate_rejected() {
        let mut dlq = DeadLetterQueue::new();
        let job = Job::new("j1", "sync", "{}", ts(0), ts(0)).unwrap();
        let rec = JobRecord::pending(job);
        let entry = DeadLetterEntry::from_record(&rec, DeadLetterReason::RetriesExhausted, "e", ts(1));
        dlq.push(entry.clone()).unwrap();
        assert!(dlq.push(entry).is_err());
    }

    #[test]
    fn reason_codes() {
        assert_eq!(DeadLetterReason::RetriesExhausted.code(), "retries_exhausted");
        assert_eq!(
            DeadLetterReason::Rejected {
                reason: "bad".to_string()
            }
            .code(),
            "rejected"
        );
    }
}
