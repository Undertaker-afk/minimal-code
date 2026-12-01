//! Append-only outbox/event log with offsets and consumer cursors.
//!
//! The outbox is designed for deterministic in-process publication workflows:
//! producers append events, consumers poll from a cursor, and consumer progress is
//! tracked by named cursors.

use depot_core::{DomainError, DomainResult, Timestamp};
use std::collections::BTreeMap;

/// An event stored in the outbox log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxEvent {
    /// Monotonic offset assigned by the log.
    pub offset: u64,
    /// Logical event kind, e.g. `order.created`.
    pub kind: String,
    /// Event payload, typically serialized JSON.
    pub payload: String,
    /// Event timestamp.
    pub created_at: Timestamp,
}

/// Consumer cursor state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConsumerCursor {
    /// Consumer name.
    pub consumer: String,
    /// Next offset to read.
    pub next_offset: u64,
    /// Last acknowledged offset, if any.
    pub last_acked_offset: Option<u64>,
    /// Last update timestamp.
    pub updated_at: Timestamp,
}

impl ConsumerCursor {
    /// Returns the number of events acked by this cursor.
    pub fn acked_count(&self) -> u64 {
        self.last_acked_offset.map(|o| o + 1).unwrap_or(0)
    }
}

/// Append-only outbox log.
#[derive(Debug, Clone, Default)]
pub struct OutboxLog {
    events: Vec<OutboxEvent>,
    next_offset: u64,
    cursors: BTreeMap<String, ConsumerCursor>,
}

impl OutboxLog {
    /// Creates an empty log.
    pub fn new() -> Self {
        Self {
            events: Vec::new(),
            next_offset: 0,
            cursors: BTreeMap::new(),
        }
    }

    /// Returns number of events in the log.
    pub fn len(&self) -> usize {
        self.events.len()
    }

    /// Returns true when no events exist.
    pub fn is_empty(&self) -> bool {
        self.events.is_empty()
    }

    /// Returns the next offset to be assigned.
    pub fn next_offset(&self) -> u64 {
        self.next_offset
    }

    /// Appends an event and returns its assigned offset.
    pub fn append(
        &mut self,
        kind: impl Into<String>,
        payload: impl Into<String>,
        created_at: Timestamp,
    ) -> DomainResult<u64> {
        let kind = kind.into();
        if kind.trim().is_empty() {
            return Err(DomainError::invalid("outbox.kind", "must not be empty"));
        }
        let event = OutboxEvent {
            offset: self.next_offset,
            kind,
            payload: payload.into(),
            created_at,
        };
        self.next_offset += 1;
        let offset = event.offset;
        self.events.push(event);
        Ok(offset)
    }

    /// Returns an event by offset.
    pub fn get(&self, offset: u64) -> Option<&OutboxEvent> {
        if offset < self.first_offset() {
            return None;
        }
        let idx = usize::try_from(offset - self.first_offset()).ok()?;
        self.events.get(idx).filter(|e| e.offset == offset)
    }

    /// Returns the first retained offset, or `next_offset` when empty.
    pub fn first_offset(&self) -> u64 {
        self.events.first().map(|e| e.offset).unwrap_or(self.next_offset)
    }

    /// Returns all events.
    pub fn events(&self) -> &[OutboxEvent] {
        &self.events
    }

    /// Returns events in `[from_offset, to_offset_exclusive)`.
    pub fn range(&self, from_offset: u64, to_offset_exclusive: u64) -> Vec<&OutboxEvent> {
        if to_offset_exclusive <= from_offset {
            return Vec::new();
        }
        self.events
            .iter()
            .filter(|e| e.offset >= from_offset && e.offset < to_offset_exclusive)
            .collect()
    }

    /// Polls up to `limit` events starting at `from_offset`.
    pub fn poll(&self, from_offset: u64, limit: usize) -> Vec<&OutboxEvent> {
        if limit == 0 {
            return Vec::new();
        }
        self.events
            .iter()
            .filter(|e| e.offset >= from_offset)
            .take(limit)
            .collect()
    }

    /// Registers a consumer cursor at `next_offset` if missing.
    pub fn register_consumer(
        &mut self,
        consumer: impl Into<String>,
        next_offset: u64,
        now: Timestamp,
    ) -> DomainResult<&ConsumerCursor> {
        let consumer = consumer.into();
        validate_consumer(&consumer)?;
        if next_offset > self.next_offset {
            return Err(DomainError::invalid(
                "outbox.next_offset",
                format!(
                    "next_offset {next_offset} is beyond log end {}",
                    self.next_offset
                ),
            ));
        }
        let cursor = self.cursors.entry(consumer.clone()).or_insert(ConsumerCursor {
            consumer: consumer.clone(),
            next_offset,
            last_acked_offset: None,
            updated_at: now,
        });
        Ok(cursor)
    }

    /// Returns a consumer cursor.
    pub fn cursor(&self, consumer: &str) -> Option<&ConsumerCursor> {
        self.cursors.get(consumer)
    }

    /// Returns all consumer cursors in name order.
    pub fn cursors(&self) -> Vec<&ConsumerCursor> {
        self.cursors.values().collect()
    }

    /// Polls events for a consumer and advances its `next_offset` to the end of
    /// the returned batch. Acknowledgement remains explicit via [`Self::ack`].
    pub fn poll_consumer(
        &mut self,
        consumer: &str,
        limit: usize,
        now: Timestamp,
    ) -> DomainResult<Vec<&OutboxEvent>> {
        let cursor = self
            .cursors
            .get(consumer)
            .cloned()
            .ok_or_else(|| DomainError::not_found("consumer", consumer))?;
        let events = self.poll(cursor.next_offset, limit);
        let next_offset = events
            .last()
            .map(|e| e.offset + 1)
            .unwrap_or(cursor.next_offset);
        if let Some(c) = self.cursors.get_mut(consumer) {
            c.next_offset = next_offset;
            c.updated_at = now;
        }
        Ok(self.poll(cursor.next_offset, limit))
    }

    /// Reads events for a consumer without mutating its cursor.
    pub fn peek_consumer(&self, consumer: &str, limit: usize) -> DomainResult<Vec<&OutboxEvent>> {
        let cursor = self
            .cursors
            .get(consumer)
            .ok_or_else(|| DomainError::not_found("consumer", consumer))?;
        Ok(self.poll(cursor.next_offset, limit))
    }

    /// Acknowledges events up to `offset` for `consumer`.
    ///
    /// Ack is monotonic: acknowledging an older offset is a no-op.
    pub fn ack(&mut self, consumer: &str, offset: u64, now: Timestamp) -> DomainResult<()> {
        if offset >= self.next_offset {
            return Err(DomainError::invalid(
                "outbox.offset",
                format!("cannot ack offset {offset}; log end is {}", self.next_offset),
            ));
        }
        let cursor = self
            .cursors
            .get_mut(consumer)
            .ok_or_else(|| DomainError::not_found("consumer", consumer))?;
        let should_update = cursor.last_acked_offset.map(|o| offset >= o).unwrap_or(true);
        if should_update {
            cursor.last_acked_offset = Some(offset);
            if cursor.next_offset <= offset {
                cursor.next_offset = offset + 1;
            }
            cursor.updated_at = now;
        }
        Ok(())
    }

    /// Returns lag (number of unacked/unseen events from cursor next offset to end).
    pub fn lag(&self, consumer: &str) -> DomainResult<u64> {
        let cursor = self
            .cursors
            .get(consumer)
            .ok_or_else(|| DomainError::not_found("consumer", consumer))?;
        Ok(self.next_offset.saturating_sub(cursor.next_offset))
    }

    /// Removes events with offsets less than `min_offset_to_keep`.
    ///
    /// This is a log-truncation primitive. Consumer cursors before the new start
    /// are advanced to the new start.
    pub fn truncate_before(&mut self, min_offset_to_keep: u64, now: Timestamp) -> usize {
        let before = self.events.len();
        self.events.retain(|e| e.offset >= min_offset_to_keep);
        let removed = before - self.events.len();
        for cursor in self.cursors.values_mut() {
            if cursor.next_offset < min_offset_to_keep {
                cursor.next_offset = min_offset_to_keep;
                cursor.updated_at = now;
            }
            if let Some(acked) = cursor.last_acked_offset {
                if acked < min_offset_to_keep {
                    cursor.last_acked_offset = min_offset_to_keep.checked_sub(1);
                    cursor.updated_at = now;
                }
            }
        }
        removed
    }
}

fn validate_consumer(consumer: &str) -> DomainResult<()> {
    if consumer.trim().is_empty() {
        return Err(DomainError::invalid(
            "outbox.consumer",
            "must not be empty",
        ));
    }
    if consumer.len() > 128 {
        return Err(DomainError::invalid(
            "outbox.consumer",
            "longer than 128 characters",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_and_ack() {
        let now = Timestamp::from_millis(0);
        let mut log = OutboxLog::new();
        let o0 = log.append("a", "{}", now).expect("append");
        let _o1 = log.append("b", "{}", now).expect("append");
        log.register_consumer("c1", 0, now).expect("reg");
        let batch = log.peek_consumer("c1", 10).expect("peek");
        assert_eq!(batch.len(), 2);
        log.ack("c1", o0, now).expect("ack");
        assert_eq!(log.lag("c1").expect("lag"), 1);
    }
}
