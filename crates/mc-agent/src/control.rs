//! Steering verbs (PLAN.md §21.5): interrupt, steer, queue.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard},
};

use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct Inner {
    running: bool,
    cancel: CancellationToken,
    steer: VecDeque<String>,
    queue: VecDeque<String>,
    /// Operator notes injected at the start of the next model request.
    system_notes: VecDeque<String>,
}

/// Shared control state between a running [`crate::Agent`] and its [`AgentHandle`]s.
#[derive(Default)]
pub(crate) struct Control {
    inner: Mutex<Inner>,
}

impl Control {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Marks a run as started and returns its fresh cancellation token.
    pub(crate) fn begin(&self) -> CancellationToken {
        let mut g = self.lock();
        g.running = true;
        g.cancel = CancellationToken::new();
        g.cancel.clone()
    }

    /// Marks the run as finished and returns messages that were never delivered.
    pub(crate) fn end(&self) -> Vec<String> {
        let mut g = self.lock();
        g.running = false;
        let mut rest: Vec<String> = g.steer.drain(..).collect();
        rest.extend(g.queue.drain(..));
        rest
    }

    pub(crate) fn take_steer(&self) -> Vec<String> {
        self.lock().steer.drain(..).collect()
    }

    pub(crate) fn pop_queue(&self) -> Option<String> {
        self.lock().queue.pop_front()
    }

    pub(crate) fn queue_system_note(&self, note: String) {
        if !note.is_empty() {
            self.lock().system_notes.push_back(note);
        }
    }

    pub(crate) fn take_system_notes(&self) -> Vec<String> {
        self.lock().system_notes.drain(..).collect()
    }
}

/// Cloneable remote control for a running agent. Safe to use from any thread or task.
#[derive(Clone)]
pub struct AgentHandle {
    pub(crate) control: Arc<Control>,
}

impl AgentHandle {
    /// Interrupts the current run: the stream stops, running tools are dropped and every unfinished call gets
    /// a synthetic `interrupted by user` result so the history stays valid. No-op when idle.
    pub fn cancel(&self) {
        let g = self.control.lock();
        if g.running {
            g.cancel.cancel();
        }
    }

    /// Steer: delivered right after the current tool results (or as a follow-up user message if the model is
    /// about to stop). Returns `false` when no run is active; send it as a normal prompt then.
    pub fn steer(&self, text: impl Into<String>) -> bool {
        let mut g = self.control.lock();
        if g.running {
            g.steer.push_back(text.into());
        }
        g.running
    }

    /// Queue: delivered as a new user message once the current task finishes. Returns `false` when idle.
    pub fn queue(&self, text: impl Into<String>) -> bool {
        let mut g = self.control.lock();
        if g.running {
            g.queue.push_back(text.into());
        }
        g.running
    }

    pub fn is_running(&self) -> bool {
        self.control.lock().running
    }

    /// Queue a system note for the next model request. Kept across the end of the current run.
    pub fn queue_system_note(&self, note: impl Into<String>) {
        self.control.queue_system_note(note.into());
    }
}
