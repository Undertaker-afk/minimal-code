//! Priority job queue with FIFO tie-breaking and delayed-job visibility.
//!
//! Due jobs are ordered by: higher priority first, earlier `run_at` first,
//! then lower insertion sequence first (FIFO for equal priority and due time).

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use depot_core::Timestamp;

use crate::job::{JobId, JobRecord};

/// Entry stored in the priority queue.
#[derive(Debug, Clone)]
pub struct QueuedJob {
    pub job_id: JobId,
    pub priority: i32,
    pub run_at: Timestamp,
    pub seq: u64,
    pub record: JobRecord,
}

impl QueuedJob {
    pub fn new(record: JobRecord, seq: u64) -> Self {
        let job_id = record.job().id().clone();
        let priority = record.job().priority();
        let run_at = record.job().run_at();
        Self {
            job_id,
            priority,
            run_at,
            seq,
            record,
        }
    }
}

#[derive(Debug)]
struct HeapEntry {
    priority: i32,
    run_at_ms: i64,
    seq: u64,
    job: QueuedJob,
}

impl PartialEq for HeapEntry {
    fn eq(&self, other: &Self) -> bool {
        self.priority == other.priority
            && self.run_at_ms == other.run_at_ms
            && self.seq == other.seq
            && self.job.job_id.as_str() == other.job.job_id.as_str()
    }
}

impl Eq for HeapEntry {}

impl PartialOrd for HeapEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for HeapEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        // BinaryHeap is a max-heap. We want higher priority first, earlier run_at
        // first, earlier seq first.
        self.priority
            .cmp(&other.priority)
            .then_with(|| other.run_at_ms.cmp(&self.run_at_ms))
            .then_with(|| other.seq.cmp(&self.seq))
    }
}

/// Priority queue for scheduled jobs.
///
/// `poll_due` only returns jobs whose `run_at <= now`. Jobs scheduled in the
/// future remain in the heap until they become visible.
#[derive(Debug, Default)]
pub struct PriorityJobQueue {
    heap: BinaryHeap<HeapEntry>,
    next_seq: u64,
}

impl PriorityJobQueue {
    /// Creates an empty queue.
    pub fn new() -> Self {
        Self {
            heap: BinaryHeap::new(),
            next_seq: 1,
        }
    }

    /// Returns the number of queued jobs, including delayed jobs not yet due.
    pub fn len(&self) -> usize {
        self.heap.len()
    }

    /// Returns true if no jobs are queued.
    pub fn is_empty(&self) -> bool {
        self.heap.is_empty()
    }

    /// Current monotonic insertion sequence.
    pub fn next_seq(&self) -> u64 {
        self.next_seq
    }

    /// Enqueues a job record.
    pub fn push(&mut self, mut record: JobRecord) {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        // Keep record's job run_at as source of truth.
        let priority = record.job().priority();
        let run_at_ms = record.job().run_at().millis();
        let job = QueuedJob::new(record.clone(), seq);
        self.heap.push(HeapEntry {
            priority,
            run_at_ms,
            seq,
            job,
        });
        // record moved into job; silence unused warning by touching it.
        let _ = &mut record;
    }

    /// Peeks at the next due job without removing it.
    pub fn peek_due(&self, now: Timestamp) -> Option<&QueuedJob> {
        self.heap.peek().and_then(|entry| {
            if entry.run_at_ms <= now.millis() {
                Some(&entry.job)
            } else {
                None
            }
        })
    }

    /// Removes and returns the next job due at or before `now`.
    pub fn poll_due(&mut self, now: Timestamp) -> Option<QueuedJob> {
        let due = self
            .heap
            .peek()
            .map(|e| e.run_at_ms <= now.millis())
            .unwrap_or(false);
        if !due {
            return None;
        }
        self.heap.pop().map(|e| e.job)
    }

    /// Drains all jobs due at or before `now` in scheduler order.
    pub fn drain_due(&mut self, now: Timestamp) -> Vec<QueuedJob> {
        let mut out = Vec::new();
        while let Some(job) = self.poll_due(now) {
            out.push(job);
        }
        out
    }

    /// Removes all jobs matching `job_id`, returning removed records.
    pub fn remove_job(&mut self, job_id: &JobId) -> Vec<QueuedJob> {
        let mut kept = BinaryHeap::with_capacity(self.heap.len());
        let mut removed = Vec::new();
        for entry in self.heap.drain() {
            if entry.job.job_id.as_str() == job_id.as_str() {
                removed.push(entry.job);
            } else {
                kept.push(entry);
            }
        }
        self.heap = kept;
        removed
    }

    /// Returns a snapshot of queued jobs in arbitrary heap order.
    pub fn iter(&self) -> impl Iterator<Item = &QueuedJob> {
        self.heap.iter().map(|e| &e.job)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job::Job;

    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    fn rec(id: &str, priority: i32, run_at: i64) -> JobRecord {
        let job = Job::new(id, "job", "{}", ts(run_at), ts(0))
            .unwrap()
            .with_priority(priority);
        JobRecord::pending(job)
    }

    #[test]
    fn priority_and_fifo() {
        let mut q = PriorityJobQueue::new();
        q.push(rec("a", 1, 100));
        q.push(rec("b", 5, 100));
        q.push(rec("c", 5, 100));
        let due = q.drain_due(ts(100));
        let ids: Vec<_> = due.iter().map(|j| j.job_id.as_str()).collect();
        assert_eq!(ids, vec!["b", "c", "a"]);
    }

    #[test]
    fn delayed_not_due() {
        let mut q = PriorityJobQueue::new();
        q.push(rec("a", 1, 200));
        assert!(q.poll_due(ts(199)).is_none());
        assert_eq!(q.poll_due(ts(200)).unwrap().job_id.as_str(), "a");
    }

    #[test]
    fn earlier_run_at_wins_at_same_priority() {
        let mut q = PriorityJobQueue::new();
        q.push(rec("late", 1, 200));
        q.push(rec("early", 1, 100));
        let due = q.drain_due(ts(200));
        let ids: Vec<_> = due.iter().map(|j| j.job_id.as_str()).collect();
        assert_eq!(ids, vec!["early", "late"]);
    }
}
