//! Integration tests for depot-scheduler covering the w9 spec scope.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use depot_core::{DomainError, Timestamp};
use depot_scheduler::{
    BusinessHours, CalendarWindow, CronExpr, DeadLetterQueue, DeadLetterReason, Handler,
    HandlerResult, Job, JobId, JobRecord, JobState, PriorityJobQueue, RetryDecision, RetryPolicy,
    ScheduleRequest, SchedulerService, TaskId, TaskState, Weekday, Worker, WorkerConfig,
    WorkflowDefinition, WorkflowRunState, WorkflowTask,
};

fn ts(ms: i64) -> Timestamp {
    Timestamp::from_millis(ms)
}

fn job(id: &str, run_at_ms: i64) -> Job {
    Job::new(JobId::new(id), id, "{}", ts(run_at_ms), ts(0)).unwrap()
}

fn task(id: &str, deps: &[&str]) -> WorkflowTask {
    let mut t = WorkflowTask::new(id, id, "{}").unwrap();
    for dep in deps {
        t = t.depends_on(*dep);
    }
    t
}

#[derive(Debug, Clone)]
struct ScriptedHandler {
    outcomes: BTreeMap<String, HandlerResult>,
    calls: Arc<Mutex<Vec<String>>>,
}

impl ScriptedHandler {
    fn new(outcomes: Vec<(&str, HandlerResult)>) -> Self {
        let mut map = BTreeMap::new();
        for (k, v) in outcomes {
            map.insert(k.to_string(), v);
        }
        Self {
            outcomes: map,
            calls: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl Handler for ScriptedHandler {
    fn handle(&mut self, job: &Job, _now: Timestamp) -> HandlerResult {
        self.calls.lock().unwrap().push(job.id().as_str().to_string());
        self.outcomes
            .get(job.id().as_str())
            .cloned()
            .unwrap_or(HandlerResult::Success)
    }
}

// ---------- cron parsing & next-fire ----------

#[test]
fn cron_parses_ranges_steps_lists_and_names() {
    let expr = CronExpr::parse("*/15 9-17 1,15 JAN-MAR MON-FRI").unwrap();
    assert_eq!(expr.minute().values(), &[0, 15, 30, 45]);
    assert_eq!(expr.hour().values(), &(9u16..=17).collect::<Vec<_>>()[..]);
    assert_eq!(expr.dom().values(), &[1, 15]);
    assert_eq!(expr.month().values(), &[1, 2, 3]);
    assert_eq!(expr.dow().values(), &[1, 2, 3, 4, 5]);
    assert!(expr.matches(ts(1_704_101_400_000))); // 2024-01-01T09:30:00Z Mon
}

#[test]
fn cron_accepts_sunday_7_and_names_case_insensitive() {
    let a = CronExpr::parse("0 0 * * 7").unwrap();
    let b = CronExpr::parse("0 0 * * Sun").unwrap();
    let c = CronExpr::parse("0 0 * jan mon").unwrap();
    assert_eq!(a.dow().values(), &[0]);
    assert_eq!(b.dow().values(), &[0]);
    assert_eq!(c.month().values(), &[1]);
    assert_eq!(c.dow().values(), &[1]);
}

#[test]
fn cron_next_fire_from_utc_timestamp() {
    let expr = CronExpr::parse("30 9 * * MON-FRI").unwrap();
    let next = expr.next_after(ts(1_704_067_200_000)).unwrap();
    assert_eq!(next.millis(), 1_704_101_400_000);
    let next2 = expr.next_after(next).unwrap();
    assert_eq!(next2.millis(), 1_704_187_800_000);
}

#[test]
fn cron_next_fire_handles_dom_dow_or_semantics() {
    let expr = CronExpr::parse("0 0 1 * MON").unwrap();
    let start = ts(1_704_067_200_000); // 2024-01-01T00:00:00Z Mon
    let next = expr.next_after(start).unwrap();
    assert_eq!(next.millis(), 1_704_672_000_000); // 2024-01-08 Mon
}

#[test]
fn cron_describe_is_stable_and_readable() {
    let expr = CronExpr::parse("0 9 * * MON-FRI").unwrap();
    let desc = expr.describe();
    assert!(desc.contains("minute"));
    assert!(desc.contains("hour"));
    assert!(desc.contains("day-of-week"));
}

#[test]
fn cron_invalid_field_is_rejected() {
    let err = CronExpr::parse("60 * * * *").unwrap_err();
    assert!(err.to_string().contains("minute"));
    let err = CronExpr::parse("0 0 32 1 *").unwrap_err();
    assert!(err.to_string().contains("day-of-month") || err.to_string().contains("dom"));
}

// ---------- queue ordering ----------

#[test]
fn queue_orders_by_priority_then_run_at_then_fifo() {
    let mut q = PriorityJobQueue::new();
    q.push(JobRecord::pending(job("low-late", 100).with_priority(1)));
    q.push(JobRecord::pending(job("high-late", 100).with_priority(10)));
    q.push(JobRecord::pending(job("high-early", 50).with_priority(10)));
    q.push(JobRecord::pending(job("high-early-fifo", 50).with_priority(10)));

    let a = q.poll_due(ts(200)).unwrap();
    let b = q.poll_due(ts(200)).unwrap();
    let c = q.poll_due(ts(200)).unwrap();
    let d = q.poll_due(ts(200)).unwrap();
    assert_eq!(a.job_id.as_str(), "high-early");
    assert_eq!(b.job_id.as_str(), "high-early-fifo");
    assert_eq!(c.job_id.as_str(), "high-late");
    assert_eq!(d.job_id.as_str(), "low-late");
}

#[test]
fn queue_delayed_jobs_not_visible_before_run_at() {
    let mut q = PriorityJobQueue::new();
    q.push(JobRecord::pending(job("due", 100)));
    q.push(JobRecord::pending(job("future", 200)));
    let due: Vec<_> = q
        .drain_due(ts(150))
        .iter()
        .map(|j| j.job_id.as_str().to_string())
        .collect();
    assert_eq!(due, vec!["due"]);
    assert_eq!(q.len(), 1);
    let due2 = q.poll_due(ts(200)).unwrap();
    assert_eq!(due2.job_id.as_str(), "future");
}

// ---------- retry policies ----------

#[test]
fn retry_fixed_delay_and_exhaustion() {
    let policy = RetryPolicy::Fixed {
        delay_ms: 1_000,
        max_retries: 2,
    };
    policy.validate().unwrap();
    let id = JobId::new("job-1");
    assert_eq!(policy.decide(1, ts(10_000), &id), RetryDecision::RetryAt(ts(11_000)));
    assert_eq!(policy.decide(2, ts(11_000), &id), RetryDecision::RetryAt(ts(12_000)));
    assert_eq!(policy.decide(3, ts(12_000), &id), RetryDecision::Exhausted);
}

#[test]
fn retry_exponential_backoff_is_capped_and_deterministic() {
    let policy = RetryPolicy::Exponential {
        base_ms: 100,
        cap_ms: 500,
        jitter_ms: 50,
        max_retries: 10,
    };
    policy.validate().unwrap();
    let id = JobId::new("stable-id");
    let d1a = policy.decide(1, ts(0), &id);
    let d1b = policy.decide(1, ts(0), &id);
    assert_eq!(d1a, d1b, "jitter must be deterministic for same inputs");

    let mut prev = 0i64;
    for attempt in 1..=6 {
        match policy.decide(attempt, ts(0), &id) {
            RetryDecision::RetryAt(at) => {
                let delay = at.millis();
                assert!(delay >= 0);
                assert!(delay <= 550, "delay must be capped+jitter bounded");
                prev = prev.max(delay);
            }
            RetryDecision::Exhausted => panic!("should not exhaust"),
        }
    }
    assert!(prev <= 550);
}

#[test]
fn retry_policy_validation_rejects_bad_config() {
    let bad = RetryPolicy::Exponential {
        base_ms: 100,
        cap_ms: 50,
        jitter_ms: 0,
        max_retries: 1,
    };
    let err = bad.validate().unwrap_err();
    assert!(matches!(err, DomainError::Invalid { .. }));
}

// ---------- worker tick ----------

#[test]
fn worker_tick_processes_due_jobs_and_reports() {
    let mut worker = Worker::new(WorkerConfig::default()).unwrap();
    worker.enqueue(job("a", 100)).unwrap();
    worker.enqueue(job("b", 200)).unwrap();
    worker.enqueue(job("c", 300)).unwrap();
    let mut handler = ScriptedHandler::new(vec![]);
    let report = worker.tick(ts(250), &mut handler, None);
    assert_eq!(report.processed, 2);
    assert_eq!(report.succeeded, 2);
    assert_eq!(handler.calls(), vec!["a", "b"]);
    assert_eq!(worker.record(&JobId::new("c")).unwrap().state(), JobState::Pending);
}

#[test]
fn worker_retries_then_dead_letters() {
    let mut worker = Worker::new(WorkerConfig::default()).unwrap();
    worker
        .enqueue(job("flaky", 0).with_max_attempts(2).unwrap())
        .unwrap();
    let mut handler = ScriptedHandler::new(vec![("flaky", HandlerResult::retry("boom"))]);
    let retry = RetryPolicy::Fixed {
        delay_ms: 100,
        max_retries: 1,
    };

    let r1 = worker.tick(ts(0), &mut handler, Some(&retry));
    assert_eq!(r1.retried, 1);
    assert_eq!(worker.record(&JobId::new("flaky")).unwrap().state(), JobState::Pending);
    assert_eq!(worker.dead_letters().len(), 0);

    let r2 = worker.tick(ts(100), &mut handler, Some(&retry));
    assert_eq!(r2.dead_lettered, 1);
    let rec = worker.record(&JobId::new("flaky")).unwrap();
    assert_eq!(rec.state(), JobState::DeadLettered);
    assert_eq!(worker.dead_letters().len(), 1);
    let entry = worker.dead_letters().get(&JobId::new("flaky")).unwrap();
    assert_eq!(entry.job_id().as_str(), "flaky");
}

// ---------- dead letters ----------

#[test]
fn dead_letter_queue_captures_reason_and_supports_replay() {
    let mut dlq = DeadLetterQueue::new();
    let mut rec = JobRecord::pending(job("x", 0));
    rec.acquire_lease("w1", ts(0), ts(100)).unwrap();
    rec.job_mut().begin_attempt().unwrap();
    rec.mark_dead_lettered(ts(10), "nope").unwrap();
    let entry = depot_scheduler::DeadLetterEntry::from_record(
        &rec,
        DeadLetterReason::RetriesExhausted,
        "nope",
        ts(10),
    );
    dlq.push(entry).unwrap();
    assert!(dlq.get(&JobId::new("x")).is_some());
    let err = dlq
        .push(depot_scheduler::DeadLetterEntry::from_record(
            &rec,
            DeadLetterReason::Other("dup".into()),
            "x",
            ts(11),
        ))
        .unwrap_err();
    assert!(matches!(err, DomainError::Conflict(_)));
    let removed = dlq.remove(&JobId::new("x")).unwrap();
    assert_eq!(removed.reason().code(), "retries_exhausted");
    assert!(dlq.is_empty());
}

#[test]
fn dead_letter_reason_codes_are_stable() {
    assert_eq!(DeadLetterReason::RetriesExhausted.code(), "retries_exhausted");
    assert_eq!(
        DeadLetterReason::Rejected { reason: "bad".into() }.code(),
        "rejected"
    );
    assert_eq!(DeadLetterReason::Cancelled.code(), "cancelled");
    assert_eq!(DeadLetterReason::LeaseExpired { count: 2 }.code(), "lease_expired");
    assert_eq!(
        DeadLetterReason::WorkflowDependencyFailed {
            workflow: "wf".into(),
            task: "t".into()
        }
        .code(),
        "workflow_dependency_failed"
    );
}

// ---------- leases / heartbeats ----------

#[test]
fn lease_heartbeat_and_expiry_prevent_double_execution() {
    let mut rec = JobRecord::pending(job("direct", 0));
    rec.acquire_lease("worker-a", ts(0), ts(100)).unwrap();
    assert!(rec.lease_active(ts(50)));

    // Another worker cannot acquire active lease.
    let err = rec.acquire_lease("worker-b", ts(50), ts(150)).unwrap_err();
    assert!(matches!(err, DomainError::Conflict(_)));

    rec.heartbeat("worker-a", ts(50), ts(200)).unwrap();
    assert!(rec.lease_active(ts(150)));
    assert!(!rec.lease_active(ts(200)));

    // Expired lease can be recovered.
    let mut rec2 = JobRecord::pending(job("exp", 0));
    rec2.acquire_lease("worker-a", ts(0), ts(100)).unwrap();
    rec2.job_mut().begin_attempt().unwrap();
    assert!(rec2.recover_expired_lease(ts(100)));
    assert_eq!(rec2.state(), JobState::Pending);
    assert!(rec2.lease_owner().is_none());
}

// ---------- workflow DAG ----------

#[test]
fn workflow_topological_order_cycle_and_failure_propagation() {
    let mut def = WorkflowDefinition::new("wf").unwrap();
    def.add_task(task("a", &[])).unwrap();
    def.add_task(task("b", &["a"])).unwrap();
    def.add_task(task("c", &["a"])).unwrap();
    def.add_task(task("d", &["b", "c"])).unwrap();

    let order = def.topological_order().unwrap();
    let pos: BTreeMap<_, _> = order
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str().to_string(), i))
        .collect();
    assert!(pos["a"] < pos["b"]);
    assert!(pos["b"] < pos["d"]);

    let mut run = depot_scheduler::WorkflowRun::new(def).unwrap();
    run.mark_running(&TaskId::new("a"), ts(1)).unwrap();
    run.mark_succeeded(&TaskId::new("a"), ts(2)).unwrap();
    run.mark_running(&TaskId::new("b"), ts(3)).unwrap();
    run.mark_failed(&TaskId::new("b"), "boom", ts(4)).unwrap();
    assert_eq!(run.task_state(&TaskId::new("d")), Some(TaskState::Skipped));
    assert_eq!(run.state(), WorkflowRunState::Running);
    run.mark_running(&TaskId::new("c"), ts(5)).unwrap();
    run.mark_succeeded(&TaskId::new("c"), ts(6)).unwrap();
    assert_eq!(run.state(), WorkflowRunState::Failed);

    let mut cyc = WorkflowDefinition::new("cyc").unwrap();
    cyc.add_task(task("x", &["y"])).unwrap();
    cyc.add_task(task("y", &["x"])).unwrap();
    let err = cyc.validate().unwrap_err();
    let msg = err.to_string().to_lowercase();
    assert!(msg.contains("cycle"));
}

// ---------- calendar windows ----------

#[test]
fn calendar_business_hours_and_weekdays_gate_execution() {
    let hours = BusinessHours::new(9, 0, 17, 0).unwrap();
    let window = CalendarWindow::weekdays(hours).unwrap();
    // 2024-01-01T09:30:00Z is Monday.
    assert!(window.allows(ts(1_704_101_400_000)));
    // 2024-01-01T08:59:00Z Monday but before hours.
    assert!(!window.allows(ts(1_704_099_540_000)));
    // 2024-01-06T10:00:00Z Saturday.
    assert!(!window.allows(ts(1_704_535_200_000)));

    let always = CalendarWindow::always();
    assert!(always.allows(ts(0)));
    assert_eq!(Weekday::from_timestamp(ts(1_704_067_200_000)), Weekday::Mon);
}

#[test]
fn scheduler_service_respects_calendar_window() {
    let mut svc = SchedulerService::with_defaults();
    let hours = BusinessHours::new(9, 0, 17, 0).unwrap();
    let cal = CalendarWindow::weekdays(hours).unwrap();
    let req = ScheduleRequest::new("weekday-job", "0 10 * * MON-FRI")
        .unwrap()
        .with_payload("p")
        .with_calendar(cal);
    svc.register_schedule(req, ts(1_704_067_200_000)).unwrap(); // Mon 00:00Z

    let mut handler = ScriptedHandler::new(vec![]);
    // 10:00Z Monday should be due and processed.
    let report = svc.tick(ts(1_704_103_200_000), &mut handler).unwrap();
    assert!(report.processed >= 1);
    assert!(handler.calls().iter().any(|c| c.contains("weekday-job")));
}
