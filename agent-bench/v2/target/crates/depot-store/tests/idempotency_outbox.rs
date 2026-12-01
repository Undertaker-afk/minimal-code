use depot_store::{
    idempotency::{IdempotencyRecord, IdempotencyStore, PayloadHash, IdempotencyOutcome},
    outbox::{OutboxEvent, OutboxLog},
};
use depot_core::{DomainError, Timestamp};
use std::time::Instant;

#[test]
fn idempotency_basic_remember_and_replay() {
    let mut store = IdempotencyStore::new();
    let now = Timestamp::from_millis(1000);
    let outcome = store.remember("key-1", PayloadHash::from_str("p1"), "r1", 5000, now).unwrap();
    assert_eq!(outcome, IdempotencyOutcome::Stored(IdempotencyRecord {
        key: "key-1".into(),
        payload_hash: PayloadHash::from_str("p1"),
        response: "r1".into(),
        created_at: now,
        expires_at: now.plus_millis(5000),
    }));
    let outcome = store.remember("key-1", PayloadHash::from_str("p1"), "r2", 5000, now).unwrap();
    assert_eq!(outcome, IdempotencyOutcome::Replayed(IdempotencyRecord {
        key: "key-1".into(),
        payload_hash: PayloadHash::from_str("p1"),
        response: "r1".into(),
        created_at: now,
        expires_at: now.plus_millis(5000),
    }));
}

#[test]
fn idempotency_conflict_different_payload() {
    let mut store = IdempotencyStore::new();
    let now = Timestamp::from_millis(0);
    store.remember("k", PayloadHash::from_str("a"), "r1", 1000, now).unwrap();
    let err = store.remember("k", PayloadHash::from_str("b"), "r2", 1000, now).unwrap_err();
    assert_eq!(err.code(), "conflict");
    assert!(err.to_string().contains("idempotency key"));
}

#[test]
fn idempotency_expiry() {
    let mut store = IdempotencyStore::new();
    let now = Timestamp::from_millis(0);
    store.remember("k", PayloadHash::from_str("a"), "r1", 100, now).unwrap();
    assert!(store.get("k", now).is_some());
    let later = Timestamp::from_millis(100);
    assert!(store.get("k", later).is_none());
    // Re-remember after expiry should store fresh
    let outcome = store.remember("k", PayloadHash::from_str("b"), "r2", 100, later).unwrap();
    assert!(matches!(outcome, IdempotencyOutcome::Stored(_)));
}

#[test]
fn idempotency_purge_and_remove() {
    let mut store = IdempotencyStore::new();
    let now = Timestamp::from_millis(0);
    store.remember("a", PayloadHash::from_str("1"), "r1", 100, now).unwrap();
    store.remember("b", PayloadHash::from_str("2"), "r2", 200, now).unwrap();
    assert_eq!(store.len(now), 2);
    let removed = store.purge_expired(Timestamp::from_millis(150));
    assert_eq!(removed, 1);
    assert_eq!(store.len(Timestamp::from_millis(150)), 1);
    assert!(store.remove("b"));
    assert_eq!(store.len(Timestamp::from_millis(150)), 0);
}

#[test]
fn idempotency_validation() {
    let mut store = IdempotencyStore::new();
    let now = Timestamp::from_millis(0);
    let err = store.remember("", PayloadHash::from_str("p"), "r", 100, now).unwrap_err();
    assert_eq!(err.code(), "invalid");
    let err = store.remember("k", PayloadHash::from_str("p"), "r", -1, now).unwrap_err();
    assert_eq!(err.code(), "invalid");
}

#[test]
fn payload_hash_deterministic() {
    let h1 = PayloadHash::from_str("hello");
    let h2 = PayloadHash::from_bytes(b"hello");
    assert_eq!(h1, h2);
    let h3 = PayloadHash::from_str("hello!");
    assert_ne!(h1, h3);
    assert_eq!(h1.as_str().len(), 16);
}

#[test]
fn outbox_append_poll_and_get() {
    let mut log = OutboxLog::new();
    let now = Timestamp::from_millis(10);
    let o0 = log.append("order.created", r#"{"id":1}"#, now).unwrap();
    let o1 = log.append("order.paid", r#"{"id":1}"#, now.plus_millis(1)).unwrap();
    assert_eq!(o0, 0);
    assert_eq!(o1, 1);
    assert_eq!(log.len(), 2);
    assert_eq!(log.next_offset(), 2);
    let e = log.get(0).unwrap();
    assert_eq!(e.kind, "order.created");
    let events = log.poll(0, 10);
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].offset, 0);
    assert_eq!(events[1].offset, 1);
}

#[test]
fn outbox_range_and_consumer_cursors() {
    let mut log = OutboxLog::new();
    let now = Timestamp::from_millis(0);
    for i in 0..5 {
        log.append("evt", format!("{}", i), now.plus_millis(i)).unwrap();
    }
    let range = log.range(1, 4);
    assert_eq!(range.len(), 3);
    assert_eq!(range[0].offset, 1);
    assert_eq!(range[2].offset, 3);

    log.register_consumer("c1", 0, now).unwrap();
    let batch = log.peek_consumer("c1", 2).unwrap();
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[0].offset, 0);
    log.ack("c1", 0, now).unwrap();
    assert_eq!(log.lag("c1").unwrap(), 4);
    let batch = log.peek_consumer("c1", 10).unwrap();
    assert_eq!(batch[0].offset, 1);
}

#[test]
fn outbox_poll_consumer_advances() {
    let mut log = OutboxLog::new();
    let now = Timestamp::from_millis(0);
    for i in 0..3 {
        log.append("evt", format!("{i}"), now).unwrap();
    }
    log.register_consumer("c", 0, now).unwrap();
    let batch = log.poll_consumer("c", 2, now).unwrap();
    assert_eq!(batch.len(), 2);
    assert_eq!(log.cursor("c").unwrap().next_offset, 2);
    let batch = log.poll_consumer("c", 10, now).unwrap();
    assert_eq!(batch.len(), 1);
    assert_eq!(batch[0].offset, 2);
}

#[test]
fn outbox_ack_validation_and_truncate() {
    let mut log = OutboxLog::new();
    let now = Timestamp::from_millis(0);
    log.append("a", "1", now).unwrap();
    log.append("b", "2", now).unwrap();
    log.register_consumer("c1", 0, now).unwrap();
    let err = log.ack("c1", 5, now).unwrap_err();
    assert_eq!(err.code(), "invalid");

    log.ack("c1", 1, now).unwrap();
    assert_eq!(log.cursor("c1").unwrap().last_acked_offset, Some(1));
    // monotonic - acking older is no-op
    log.ack("c1", 0, now).unwrap();
    assert_eq!(log.cursor("c1").unwrap().last_acked_offset, Some(1));

    let removed = log.truncate_before(1, now);
    assert_eq!(removed, 1);
    assert_eq!(log.len(), 1);
    assert_eq!(log.get(0), None);
    assert_eq!(log.get(1).unwrap().kind, "b");
}

#[test]
fn outbox_consumer_errors() {
    let mut log = OutboxLog::new();
    let now = Timestamp::from_millis(0);
    let err = log.register_consumer("", 0, now).unwrap_err();
    assert_eq!(err.code(), "invalid");
    let err = log.peek_consumer("missing", 1).unwrap_err();
    assert_eq!(err.code(), "not_found");
    let err = log.lag("missing").unwrap_err();
    assert_eq!(err.code(), "not_found");
}

#[test]
fn outbox_append_validation() {
    let mut log = OutboxLog::new();
    let now = Timestamp::from_millis(0);
    let err = log.append("", "payload", now).unwrap_err();
    assert_eq!(err.code(), "invalid");
    let err = log.append("  ", "payload", now).unwrap_err();
    assert_eq!(err.code(), "invalid");
}
