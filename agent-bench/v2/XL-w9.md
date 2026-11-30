# Worker w9 — crate `depot-scheduler`

Your crate: `target/crates/depot-scheduler/` (currently a stub lib.rs). You own it completely; write nothing else.

## Scope
Job scheduling & workflows. Modules: cron expressions (5-field parser with ranges, steps, lists, names like MON/JAN; next-fire-time computation from a Timestamp in UTC; describe()), job model (Job, payload as String, priority, attempts), priority job queue (BinaryHeap with FIFO tie-break, delayed jobs visible at run_at), retry policies (fixed, exponential with cap and deterministic jitter derived from job id), a worker loop that is driven step-by-step by the caller (tick(now) processes due jobs via a Handler trait; no real threads required), dead-letter queue, workflow DAGs (tasks with dependencies, topological order, cycle detection, run with failure propagation and skip-downstream), leases/heartbeats for at-most-one execution, calendar/business-hours windows, and a SchedulerService facade.

Design the module structure first (write it as the crate-level doc comment in lib.rs), then
implement module by module with tests in `tests/`. Aim for ~2,400-3,000 lines total.
