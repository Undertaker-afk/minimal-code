use depot_store::{
    json::JsonValue,
    query::{FilterExpr, FilterValue},
    migration::{Migration, MigrationRegistry, VersionedRecord},
    store::{Store, StoreConfig},
    repository::InMemoryRepository,
    idempotency::PayloadHash,
};
use depot_core::{DomainError, Timestamp};
use std::collections::BTreeMap;

fn sample_order() -> JsonValue {
    JsonValue::parse(
        r#"{"id":"ord-1","status":"paid","total":1200,"customer":{"tier":"gold","active":true},"tags":["priority","eu"]}"#,
    )
    .unwrap()
}

#[test]
fn query_simple_comparisons() {
    let v = sample_order();
    assert!(FilterExpr::parse("status = 'paid'").unwrap().matches(&v));
    assert!(FilterExpr::parse("status != 'new'").unwrap().matches(&v));
    assert!(FilterExpr::parse("total > 1000").unwrap().matches(&v));
    assert!(FilterExpr::parse("total >= 1200").unwrap().matches(&v));
    assert!(FilterExpr::parse("total < 2000").unwrap().matches(&v));
    assert!(FilterExpr::parse("total <= 1200").unwrap().matches(&v));
    assert!(!FilterExpr::parse("total < 1000").unwrap().matches(&v));
}

#[test]
fn query_boolean_logic_and_precedence() {
    let v = sample_order();
    let expr = FilterExpr::parse("status = 'paid' AND total >= 1000").unwrap();
    assert!(expr.matches(&v));
    let expr = FilterExpr::parse("status = 'new' OR total >= 1000").unwrap();
    assert!(expr.matches(&v));
    let expr = FilterExpr::parse("NOT status = 'new'").unwrap();
    assert!(expr.matches(&v));
    let expr = FilterExpr::parse("(status = 'new' OR status = 'paid') AND total > 500").unwrap();
    assert!(expr.matches(&v));
}

#[test]
fn query_nested_fields_and_exists() {
    let v = sample_order();
    assert!(FilterExpr::parse("customer.tier = 'gold'").unwrap().matches(&v));
    assert!(FilterExpr::parse("customer.active = true").unwrap().matches(&v));
    assert!(FilterExpr::parse("customer.tier EXISTS").unwrap().matches(&v));
    assert!(!FilterExpr::parse("customer.missing EXISTS").unwrap().matches(&v));
}

#[test]
fn query_types_and_null() {
    let v = JsonValue::parse(r#"{"a":1,"b":1.5,"c":"x","d":true,"e":null}"#).unwrap();
    assert!(FilterExpr::parse("a = 1").unwrap().matches(&v));
    assert!(FilterExpr::parse("b > 1.0").unwrap().matches(&v));
    assert!(FilterExpr::parse("c = 'x'").unwrap().matches(&v));
    assert!(FilterExpr::parse("d = true").unwrap().matches(&v));
    assert!(FilterExpr::parse("e = null").unwrap().matches(&v));
    assert!(!FilterExpr::parse("e != null").unwrap().matches(&v));
}

#[test]
fn query_referenced_fields_and_display() {
    let expr = FilterExpr::parse("a = 1 AND (b.c = 'x' OR NOT d EXISTS)").unwrap();
    let mut fields = expr.referenced_fields();
    fields.sort();
    assert_eq!(fields, vec!["a", "b.c", "d"]);
    let text = expr.to_string();
    assert!(text.contains("AND"));
}

#[test]
fn query_parse_errors() {
    assert!(FilterExpr::parse("").is_err());
    assert!(FilterExpr::parse("status =").is_err());
    assert!(FilterExpr::parse("status = 'unterminated").is_err());
    assert!(FilterExpr::parse("status ?? 1").is_err());
    assert!(FilterExpr::parse("(status = 'a'").is_err());
}

#[test]
fn migration_envelope_roundtrip() {
    let payload = JsonValue::parse(r#"{"name":"widget"}"#).unwrap();
    let rec = VersionedRecord::new(1, payload.clone());
    let env = rec.to_envelope();
    let decoded = VersionedRecord::from_envelope(&env).unwrap();
    assert_eq!(decoded.version, 1);
    assert_eq!(decoded.payload, payload);
}

#[test]
fn migration_sequential_steps() {
    let mut reg = MigrationRegistry::new(2);
    reg.register(
        Migration::new(0, 1, "add status", |mut p| {
            let obj = match &mut p {
                JsonValue::Object(m) => m,
                _ => return Err(DomainError::invalid("payload", "expected object")),
            };
            obj.insert("status".to_string(), JsonValue::from("new"));
            Ok(p)
        })
        .unwrap(),
    )
    .unwrap();
    reg.register(
        Migration::new(1, 2, "rename status to state", |mut p| {
            let obj = match &mut p {
                JsonValue::Object(m) => m,
                _ => return Err(DomainError::invalid("payload", "expected object")),
            };
            let status = obj.remove("status").unwrap_or(JsonValue::Null);
            obj.insert("state".to_string(), status);
            Ok(p)
        })
        .unwrap(),
    )
    .unwrap();

    reg.validate_path_from_zero().unwrap();
    let rec = VersionedRecord::new(0, JsonValue::parse(r#"{"id":"x"}"#).unwrap());
    let migrated = reg.migrate_to_latest(rec).unwrap();
    assert_eq!(migrated.version, 2);
    assert_eq!(migrated.payload.get("state").and_then(JsonValue::as_str), Some("new"));
    assert!(migrated.payload.get("status").is_none());
}

#[test]
fn migration_errors() {
    let reg = MigrationRegistry::new(1);
    let rec = VersionedRecord::new(0, JsonValue::parse("{}").unwrap());
    let err = reg.migrate_to_latest(rec).unwrap_err();
    assert_eq!(err.code(), "invalid");

    let err = Migration::new(0, 2, "bad", |p| Ok(p)).unwrap_err();
    assert_eq!(err.code(), "invalid");

    let mut reg = MigrationRegistry::new(1);
    reg.register(Migration::new(0, 1, "ok", |p| Ok(p)).unwrap()).unwrap();
    let err = reg
        .register(Migration::new(0, 1, "dup", |p| Ok(p)).unwrap())
        .unwrap_err();
    assert_eq!(err.code(), "conflict");

    let rec = VersionedRecord::new(5, JsonValue::parse("{}").unwrap());
    let err = reg.migrate_to(rec, 1).unwrap_err();
    assert_eq!(err.code(), "invalid");
}

#[test]
fn migration_envelope_helper() {
    let mut reg = MigrationRegistry::new(1);
    reg.register(
        Migration::new(0, 1, "add v", |mut p| {
            let obj = match &mut p {
                JsonValue::Object(m) => m,
                _ => return Err(DomainError::invalid("payload", "obj")),
            };
            obj.insert("v".to_string(), JsonValue::from(1i64));
            Ok(p)
        })
        .unwrap(),
    )
    .unwrap();
    let env = JsonValue::parse(r#"{"version":0,"payload":{"name":"a"}}"#).unwrap();
    let migrated = reg.migrate_envelope_to_latest(&env).unwrap();
    let rec = VersionedRecord::from_envelope(&migrated).unwrap();
    assert_eq!(rec.version, 1);
    assert_eq!(rec.payload.get("v").and_then(JsonValue::as_i64), Some(1));
}

#[test]
fn store_cached_get_put_delete() {
    let repo = InMemoryRepository::<String, String>::new();
    let mut store = Store::new(repo, StoreConfig::new(10, 10_000, 10_000));
    let now = Timestamp::from_millis(0);
    store.put("k".to_string(), "v1".to_string(), now).unwrap();
    assert_eq!(store.get(&"k".to_string(), now).unwrap(), Some("v1".to_string()));
    // Cached hit
    assert_eq!(store.get(&"k".to_string(), now).unwrap(), Some("v1".to_string()));
    assert!(store.cache_stats().hits >= 1);

    store.put("k".to_string(), "v2".to_string(), now).unwrap();
    assert_eq!(store.get(&"k".to_string(), now).unwrap(), Some("v2".to_string()));
    assert!(store.delete(&"k".to_string()).unwrap());
    assert_eq!(store.get(&"k".to_string(), now).unwrap(), None);
    assert!(!store.delete(&"k".to_string()).unwrap());
}

#[test]
fn store_put_and_emit_outbox() {
    let repo = InMemoryRepository::<String, String>::new();
    let mut store = Store::new(repo, StoreConfig::default());
    let now = Timestamp::from_millis(5);
    let offset = store
        .put_and_emit(
            "order-1".to_string(),
            "created".to_string(),
            "order.created",
            r#"{"id":"order-1"}"#,
            now,
        )
        .unwrap();
    assert_eq!(offset, 0);
    assert_eq!(store.outbox().len(), 1);
    let ev = store.outbox().get(0).unwrap();
    assert_eq!(ev.kind, "order.created");

    let off = store
        .delete_and_emit(
            &"order-1".to_string(),
            "order.deleted",
            r#"{"id":"order-1"}"#,
            now,
        )
        .unwrap();
    assert_eq!(off, Some(1));
    assert_eq!(store.outbox().len(), 2);
    let none = store
        .delete_and_emit(&"missing".to_string(), "x", "{}", now)
        .unwrap();
    assert_eq!(none, None);
}

#[test]
fn store_idempotent_execution() {
    let repo = InMemoryRepository::<String, String>::new();
    let mut store = Store::new(repo, StoreConfig::new(10, 10_000, 10_000));
    let now = Timestamp::from_millis(0);
    let hash = PayloadHash::from_str("payload-1");
    let mut calls = 0u32;
    let r1 = store
        .execute_idempotent("cmd-1", hash.clone(), now, |_s| {
            calls += 1;
            Ok("response-1".to_string())
        })
        .unwrap();
    assert!(!r1.replayed);
    assert_eq!(r1.response, "response-1");

    let r2 = store
        .execute_idempotent("cmd-1", hash.clone(), now, |_s| {
            calls += 1;
            Ok("response-2".to_string())
        })
        .unwrap();
    assert!(r2.replayed);
    assert_eq!(r2.response, "response-1");
    assert_eq!(calls, 1);

    let err = store
        .execute_idempotent("cmd-1", PayloadHash::from_str("different"), now, |_s| {
            Ok("x".to_string())
        })
        .unwrap_err();
    assert_eq!(err.code(), "conflict");
}

#[test]
fn store_purge_expired_and_clocked() {
    use depot_core::FixedClock;
    use depot_store::ClockedStore;

    let repo = InMemoryRepository::<String, String>::new();
    let clock = FixedClock::new(Timestamp::from_millis(0));
    let mut store = ClockedStore::new(repo, StoreConfig::new(10, 100, 100), &clock);
    store.put("a".to_string(), "1".to_string()).unwrap();
    assert_eq!(store.get(&"a".to_string()).unwrap(), Some("1".to_string()));
    clock.advance_millis(200);
    let now = depot_core::Clock::now(&clock);
    let (c, i) = store.inner_mut().purge_expired(now);
    assert!(c >= 1);
    assert_eq!(i, 0);
    assert_eq!(store.inner().len().unwrap(), 1); // repo still has it
}
