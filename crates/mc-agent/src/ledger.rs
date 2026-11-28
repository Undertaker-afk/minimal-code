//! Where the loop writes ledger rows (PLAN.md §13.1). Backed by `mc_tokens::Ledger` in production.

use std::{path::Path, sync::Mutex};

use mc_tokens::{Ledger, LedgerEvent, LedgerIndex};

/// Receives one row per request, call, result, guard intervention and finished task.
pub trait LedgerSink: Send + Sync {
    fn record(&self, event: LedgerEvent);
}

/// Discards everything.
#[derive(Clone, Copy, Debug, Default)]
pub struct NullLedger;

impl LedgerSink for NullLedger {
    fn record(&self, _: LedgerEvent) {}
}

/// Keeps rows in memory (tests, the UI's live cost meter).
#[derive(Debug, Default)]
pub struct MemoryLedger {
    events: Mutex<Vec<LedgerEvent>>,
}

impl MemoryLedger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn events(&self) -> Vec<LedgerEvent> {
        self.events.lock().map(|e| e.clone()).unwrap_or_default()
    }

    pub fn index(&self) -> LedgerIndex {
        LedgerIndex::from_events(self.events().iter())
    }
}

impl LedgerSink for MemoryLedger {
    fn record(&self, event: LedgerEvent) {
        if let Ok(mut events) = self.events.lock() {
            events.push(event);
        }
    }
}

/// Appends JSONL to a file and keeps a live [`LedgerIndex`].
pub struct FileLedger {
    inner: Mutex<(Ledger, LedgerIndex)>,
    last_error: Mutex<Option<String>>,
}

impl FileLedger {
    pub fn open(path: impl AsRef<Path>) -> mc_tokens::Result<Self> {
        Ok(Self {
            inner: Mutex::new((Ledger::open(path)?, LedgerIndex::new())),
            last_error: Mutex::new(None),
        })
    }

    pub fn index(&self) -> LedgerIndex {
        self.inner.lock().map(|g| g.1.clone()).unwrap_or_default()
    }

    /// The most recent write failure, if any (a failing ledger never stops the agent).
    pub fn take_error(&self) -> Option<String> {
        self.last_error.lock().ok().and_then(|mut e| e.take())
    }
}

impl LedgerSink for FileLedger {
    fn record(&self, event: LedgerEvent) {
        let Ok(mut guard) = self.inner.lock() else { return };
        let (ledger, index) = &mut *guard;
        if let Err(e) = ledger.append_indexed(&event, index)
            && let Ok(mut last) = self.last_error.lock()
        {
            *last = Some(e.to_string());
        }
    }
}
