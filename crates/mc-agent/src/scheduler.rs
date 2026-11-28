//! Tool-call scheduler (PLAN.md §9.2).
//!
//! Rules, as if the calls ran one after another in message order:
//! * reads run concurrently with each other;
//! * a read waits for every earlier write/exclusive call (so the model sees the post-write file);
//! * a write waits for earlier writes to an overlapping path, every earlier exclusive call, and every earlier read
//!   (reads declare no paths, so the scheduler cannot tell which file they touch);
//! * an exclusive call (shell `run`) waits for everything before it, and everything after waits for it.

use std::{
    collections::BTreeSet,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use futures_util::{FutureExt, StreamExt, stream::FuturesUnordered};
use mc_core::PathKey;
use serde_json::Value;
use tokio::{sync::watch, task::JoinHandle};
use tokio_util::sync::CancellationToken;

use crate::{
    event::{AgentEvent, EventSink},
    tool::{Effect, Tool, ToolCtx, ToolResult},
};

/// One call to dispatch.
pub struct Job {
    pub id: String,
    pub name: String,
    pub tool: Arc<dyn Tool>,
    pub args: Value,
    pub effect: Effect,
}

/// How a job ended.
#[derive(Debug)]
pub enum Outcome {
    // Boxed: a tool result now carries optional command metadata, which makes
    // this variant much larger than `Interrupted`.
    Done(Box<ToolResult>),
    /// Dropped by an interrupt. `started` tells whether execution had begun.
    Interrupted {
        started: bool,
    },
}

/// For each call, the earlier calls it must wait for.
pub fn dependencies(effects: &[Effect]) -> Vec<Vec<usize>> {
    (0..effects.len())
        .map(|i| {
            (0..i)
                .filter(|&j| conflicts(&effects[j], &effects[i]))
                .collect::<Vec<_>>()
        })
        .collect()
}

fn conflicts(earlier: &Effect, later: &Effect) -> bool {
    match (earlier, later) {
        (Effect::Read, Effect::Read) => false,
        (Effect::Exclusive, _) | (_, Effect::Exclusive) => true,
        (Effect::Write(_), Effect::Read) | (Effect::Read, Effect::Write(_)) => true,
        (Effect::Write(a), Effect::Write(b)) => overlaps(a, b),
    }
}

fn overlaps(a: &[PathKey], b: &[PathKey]) -> bool {
    let set: BTreeSet<&PathKey> = a.iter().collect();
    b.iter().any(|p| set.contains(p))
}

/// Signals completion (also when the task is aborted or panics) by dropping the sender.
struct DoneOnDrop(watch::Sender<bool>);

impl Drop for DoneOnDrop {
    fn drop(&mut self) {
        self.0.send_replace(true);
    }
}

/// Runs `jobs` under the scheduling rules. `on_done` sees each result as soon as it exists (in completion order)
/// and may rewrite it; its return value is what is stored and what the UI sees.
///
/// When `cancel` fires, finished jobs keep their results, everything else is aborted and reported as
/// [`Outcome::Interrupted`].
pub async fn run_jobs(
    jobs: Vec<Job>,
    turn: u32,
    cancel: &CancellationToken,
    events: &EventSink,
    mut on_done: impl FnMut(&Job, ToolResult) -> ToolResult,
) -> Vec<Outcome> {
    let n = jobs.len();
    let effects: Vec<Effect> = jobs.iter().map(|j| j.effect.clone()).collect();
    let deps = dependencies(&effects);

    let mut done_tx = Vec::with_capacity(n);
    let mut done_rx = Vec::with_capacity(n);
    for _ in 0..n {
        let (tx, rx) = watch::channel(false);
        done_tx.push(Some(tx));
        done_rx.push(rx);
    }

    let started: Vec<Arc<AtomicBool>> = (0..n).map(|_| Arc::new(AtomicBool::new(false))).collect();
    let mut handles: Vec<Option<JoinHandle<ToolResult>>> = Vec::with_capacity(n);
    for (i, job) in jobs.iter().enumerate() {
        let waits: Vec<watch::Receiver<bool>> = deps[i].iter().map(|&j| done_rx[j].clone()).collect();
        let guard = DoneOnDrop(done_tx[i].take().expect("sender taken once"));
        let tool = Arc::clone(&job.tool);
        let args = job.args.clone();
        let ctx = ToolCtx::new(job.id.clone(), turn, cancel.child_token(), Some(events.clone()));
        let id = job.id.clone();
        let name = job.name.clone();
        let flag = Arc::clone(&started[i]);
        let events = events.clone();
        handles.push(Some(tokio::spawn(async move {
            let _guard = guard;
            for mut rx in waits {
                // An error means the dependency's sender dropped, i.e. it finished (or was aborted).
                let _ = rx.wait_for(|done| *done).await;
            }
            flag.store(true, Ordering::SeqCst);
            let _ = events.send(AgentEvent::ToolRunning { id, name });
            tool.execute(args, ctx).await
        })));
    }

    let aborts: Vec<_> = handles.iter().flatten().map(JoinHandle::abort_handle).collect();
    let mut outcomes: Vec<Option<Outcome>> = (0..n).map(|_| None).collect();
    let mut pending: FuturesUnordered<_> = FuturesUnordered::new();
    for (i, slot) in handles.iter_mut().enumerate() {
        let handle = slot.take().expect("handle present");
        pending.push(async move { (i, handle.await) });
    }

    let mut harvest =
        |outcomes: &mut Vec<Option<Outcome>>, i: usize, joined: Result<ToolResult, tokio::task::JoinError>| {
            let result = match joined {
                Ok(r) => r,
                Err(e) if e.is_panic() => ToolResult::error(format!("tool `{}` panicked", jobs[i].name)),
                // Aborted by us: reported as interrupted below.
                Err(_) => return,
            };
            outcomes[i] = Some(Outcome::Done(Box::new(on_done(&jobs[i], result))));
        };

    while !pending.is_empty() {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                // Keep what already finished, abort the rest and wait until their futures are dropped.
                while let Some(Some((i, joined))) = pending.next().now_or_never() {
                    harvest(&mut outcomes, i, joined);
                }
                for a in &aborts {
                    a.abort();
                }
                while let Some((i, joined)) = pending.next().await {
                    harvest(&mut outcomes, i, joined);
                }
                break;
            }
            Some((i, joined)) = pending.next() => harvest(&mut outcomes, i, joined),
        }
    }

    outcomes
        .into_iter()
        .enumerate()
        .map(|(i, o)| {
            o.unwrap_or(Outcome::Interrupted {
                started: started[i].load(Ordering::SeqCst),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PathKey {
        PathKey(s.to_owned())
    }

    #[test]
    fn reads_do_not_wait_for_reads() {
        let d = dependencies(&[Effect::Read, Effect::Read, Effect::Read]);
        assert!(d.iter().all(Vec::is_empty));
    }

    #[test]
    fn read_after_write_waits() {
        let d = dependencies(&[Effect::Write(vec![p("a")]), Effect::Read]);
        assert_eq!(d[1], vec![0]);
    }

    #[test]
    fn writes_serialize_per_path_only() {
        let d = dependencies(&[
            Effect::Write(vec![p("a")]),
            Effect::Write(vec![p("b")]),
            Effect::Write(vec![p("a"), p("c")]),
        ]);
        assert!(d[1].is_empty());
        assert_eq!(d[2], vec![0]);
    }

    #[test]
    fn exclusive_orders_against_everything() {
        let d = dependencies(&[
            Effect::Read,
            Effect::Exclusive,
            Effect::Write(vec![p("a")]),
            Effect::Read,
        ]);
        assert_eq!(d[1], vec![0]);
        assert_eq!(d[2], vec![0, 1]);
        assert_eq!(d[3], vec![1, 2]);
    }
}
