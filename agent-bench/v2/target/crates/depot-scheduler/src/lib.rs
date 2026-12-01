//! # depot-scheduler
//!
//! Job scheduling and workflow orchestration for the depot warehouse & fulfillment
//! service. The crate provides deterministic, caller-driven scheduling primitives:
//! no background threads, no wall-clock reads in logic, and no external
//! dependencies beyond `depot-core` and `std`.
//!
//! ## Module structure
//!
//! - [`cron`] — 5-field cron expression parser (minute, hour, day-of-month,
//!   month, day-of-week) supporting ranges, steps, lists, and month/weekday
//!   names (`MON`, `JAN`, ...). Computes next fire times from a UTC
//!   [`depot_core::Timestamp`] and renders human-readable descriptions.
//! - [`job`] — Core job model: [`Job`], [`JobId`], [`JobState`], [`JobRecord`],
//!   priority and attempt tracking, and builder-style construction.
//! - [`retry`] — Retry policies ([`RetryPolicy`]) including fixed delay,
//!   exponential backoff with cap, and deterministic jitter derived from the
//!   job id. Produces the next [`depot_core::Timestamp`] for a retry attempt.
//! - [`dead_letter`] — Dead-letter queue for jobs that exhausted retries or were
//!   explicitly rejected. Stores [`DeadLetterEntry`] records with failure context.
//! - [`queue`] — Priority job queue backed by a [`std::collections::BinaryHeap`]
//!   with FIFO tie-breaking via a monotonic sequence. Supports delayed jobs that
//!   become visible only at their `run_at` timestamp.
//! - [`worker`] — Caller-driven worker loop. [`Worker::tick`] processes due jobs
//!   through a [`Handler`] trait without spawning threads. Integrates retry
//!   policy, dead-letter routing, and lease/heartbeat tracking for at-most-one
//!   execution.
//! - [`workflow`] — Workflow DAGs: tasks with dependencies, topological ordering,
//!   cycle detection, and stepwise execution with failure propagation and
//!   downstream skipping.
//! - [`calendar`] — Business-hours / calendar windows that gate when jobs may run.
//!   Supports weekday windows and explicit holiday exclusions.
//! - [`service`] — [`SchedulerService`] facade that wires cron schedules, the
//!   priority queue, worker execution, workflows, and calendar checks into a
//!   single coherent API.
//!
//! ## Design notes
//!
//! - All time-dependent behavior accepts a [`depot_core::Timestamp`] (or a
//!   `&dyn depot_core::Clock` where convenient) so tests are deterministic.
//! - Money is not used in this crate; domain errors flow through
//!   [`depot_core::DomainError`] / [`depot_core::DomainResult`].
//! - The worker is intentionally synchronous and single-step: callers drive
//!   progress with `tick(now)`, which makes scheduling behavior easy to test and
//!   reason about.

pub mod calendar;
pub mod cron;
pub mod dead_letter;
pub mod job;
pub mod queue;
pub mod retry;
pub mod service;
pub mod worker;
pub mod workflow;

pub use calendar::{BusinessHours, CalendarWindow, Weekday};
pub use cron::{CronExpr, CronField, CronParseError};
pub use dead_letter::{DeadLetterEntry, DeadLetterQueue, DeadLetterReason};
pub use job::{Job, JobId, JobRecord, JobState};
pub use queue::{PriorityJobQueue, QueuedJob};
pub use retry::{RetryDecision, RetryPolicy};
pub use service::{ScheduleRequest, SchedulerService, SchedulerSnapshot};
pub use worker::{Handler, HandlerResult, JobLease, Worker, WorkerConfig, WorkerTickReport};
pub use workflow::{
    TaskId, TaskState, Workflow, WorkflowDefinition, WorkflowRun, WorkflowRunState, WorkflowTask,
};
