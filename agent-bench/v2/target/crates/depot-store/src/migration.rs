//! Versioned record migration helpers.
//!
//! Stored records can carry an explicit schema version. The [`MigrationRegistry`]
//! applies registered migration steps sequentially until a target version is
//! reached.

use crate::json::JsonValue;
use depot_core::{DomainError, DomainResult};
use std::collections::BTreeMap;

/// A versioned stored record.
#[derive(Debug, Clone, PartialEq)]
pub struct VersionedRecord {
    /// Schema version of the payload.
    pub version: u32,
    /// Record payload.
    pub payload: JsonValue,
}

impl VersionedRecord {
    /// Creates a versioned record.
    pub fn new(version: u32, payload: JsonValue) -> Self {
        Self { version, payload }
    }

    /// Encodes the record as a JSON envelope: `{ "version": N, "payload": ... }`.
    pub fn to_envelope(&self) -> JsonValue {
        let mut map = BTreeMap::new();
        map.insert("version".to_string(), JsonValue::from(self.version as i64));
        map.insert("payload".to_string(), self.payload.clone());
        JsonValue::Object(map)
    }

    /// Decodes a record from an envelope produced by [`Self::to_envelope`].
    pub fn from_envelope(value: &JsonValue) -> DomainResult<Self> {
        let obj = value.as_object().ok_or_else(|| {
            DomainError::invalid("migration.envelope", "expected object envelope")
        })?;
        let version = obj
            .get("version")
            .and_then(JsonValue::as_i64)
            .ok_or_else(|| DomainError::invalid("migration.version", "missing integer version"))?;
        if version < 0 {
            return Err(DomainError::invalid(
                "migration.version",
                "version must be non-negative",
            ));
        }
        let payload = obj
            .get("payload")
            .cloned()
            .ok_or_else(|| DomainError::invalid("migration.payload", "missing payload"))?;
        Ok(Self {
            version: version as u32,
            payload,
        })
    }
}

/// A single migration step from `from_version` to `to_version`.
pub struct Migration {
    /// Source version.
    pub from_version: u32,
    /// Target version.
    pub to_version: u32,
    /// Human-readable description.
    pub description: String,
    transform: Box<dyn Fn(JsonValue) -> DomainResult<JsonValue> + Send + Sync>,
}

impl std::fmt::Debug for Migration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Migration")
            .field("from_version", &self.from_version)
            .field("to_version", &self.to_version)
            .field("description", &self.description)
            .finish()
    }
}

impl Migration {
    /// Creates a migration step.
    pub fn new<F>(
        from_version: u32,
        to_version: u32,
        description: impl Into<String>,
        transform: F,
    ) -> DomainResult<Self>
    where
        F: Fn(JsonValue) -> DomainResult<JsonValue> + Send + Sync + 'static,
    {
        if to_version != from_version + 1 {
            return Err(DomainError::invalid(
                "migration.step",
                format!(
                    "migration must advance exactly one version: {from_version} -> {to_version}"
                ),
            ));
        }
        let description = description.into();
        if description.trim().is_empty() {
            return Err(DomainError::invalid(
                "migration.description",
                "must not be empty",
            ));
        }
        Ok(Self {
            from_version,
            to_version,
            description,
            transform: Box::new(transform),
        })
    }

    /// Applies the migration step.
    pub fn apply(&self, payload: JsonValue) -> DomainResult<JsonValue> {
        (self.transform)(payload)
    }
}

/// Registry of sequential migrations.
#[derive(Debug, Default)]
pub struct MigrationRegistry {
    migrations: BTreeMap<u32, Migration>,
    latest_version: u32,
}

impl MigrationRegistry {
    /// Creates an empty registry with latest version 0.
    pub fn new(latest_version: u32) -> Self {
        Self {
            migrations: BTreeMap::new(),
            latest_version,
        }
    }

    /// Returns the configured latest version.
    pub fn latest_version(&self) -> u32 {
        self.latest_version
    }

    /// Sets the latest target version.
    pub fn set_latest_version(&mut self, version: u32) {
        self.latest_version = version;
    }

    /// Registers a migration step.
    pub fn register(&mut self, migration: Migration) -> DomainResult<()> {
        if migration.to_version > self.latest_version {
            return Err(DomainError::invalid(
                "migration.latest_version",
                format!(
                    "migration target {} exceeds latest version {}",
                    migration.to_version, self.latest_version
                ),
            ));
        }
        if self.migrations.contains_key(&migration.from_version) {
            return Err(DomainError::Conflict(format!(
                "migration from version {} already registered",
                migration.from_version
            )));
        }
        self.migrations.insert(migration.from_version, migration);
        Ok(())
    }

    /// Returns registered migration descriptions in order.
    pub fn descriptions(&self) -> Vec<(u32, u32, String)> {
        self.migrations
            .values()
            .map(|m| (m.from_version, m.to_version, m.description.clone()))
            .collect()
    }

    /// Migrates a record to `latest_version`.
    pub fn migrate_to_latest(&self, record: VersionedRecord) -> DomainResult<VersionedRecord> {
        self.migrate_to(record, self.latest_version)
    }

    /// Migrates a record to a specific target version.
    pub fn migrate_to(
        &self,
        mut record: VersionedRecord,
        target_version: u32,
    ) -> DomainResult<VersionedRecord> {
        if record.version > target_version {
            return Err(DomainError::invalid(
                "migration.version",
                format!(
                    "record version {} is newer than target version {}",
                    record.version, target_version
                ),
            ));
        }
        while record.version < target_version {
            let step = self.migrations.get(&record.version).ok_or_else(|| {
                DomainError::invalid(
                    "migration.path",
                    format!(
                        "missing migration step from version {} toward {}",
                        record.version, target_version
                    ),
                )
            })?;
            record.payload = step.apply(record.payload)?;
            record.version = step.to_version;
        }
        Ok(record)
    }

    /// Migrates an envelope to latest and returns the migrated envelope.
    pub fn migrate_envelope_to_latest(&self, envelope: &JsonValue) -> DomainResult<JsonValue> {
        let record = VersionedRecord::from_envelope(envelope)?;
        let migrated = self.migrate_to_latest(record)?;
        Ok(migrated.to_envelope())
    }

    /// Validates that a complete migration path exists from version 0..latest.
    pub fn validate_path_from_zero(&self) -> DomainResult<()> {
        for v in 0..self.latest_version {
            if !self.migrations.contains_key(&v) {
                return Err(DomainError::invalid(
                    "migration.path",
                    format!("missing migration step from version {v}"),
                ));
            }
        }
        Ok(())
    }
}

/// Convenience helper for extracting an integer field during migration.
pub fn require_i64(payload: &JsonValue, field: &str) -> DomainResult<i64> {
    payload
        .get(field)
        .and_then(JsonValue::as_i64)
        .ok_or_else(|| DomainError::invalid(field, "missing integer field"))
}

/// Convenience helper for extracting a string field during migration.
pub fn require_string(payload: &JsonValue, field: &str) -> DomainResult<String> {
    payload
        .get(field)
        .and_then(JsonValue::as_str)
        .map(|s| s.to_string())
        .ok_or_else(|| DomainError::invalid(field, "missing string field"))
}

/// Sets a field on an object payload, returning an error for non-objects.
pub fn set_object_field(
    mut payload: JsonValue,
    field: impl Into<String>,
    value: JsonValue,
) -> DomainResult<JsonValue> {
    let obj = payload.as_object_mut().ok_or_else(|| {
        DomainError::invalid("migration.payload", "expected object payload")
    })?;
    obj.insert(field.into(), value);
    Ok(payload)
}

trait JsonObjectMutExt {
    fn as_object_mut(&mut self) -> Option<&mut BTreeMap<String, JsonValue>>;
}

impl JsonObjectMutExt for JsonValue {
    fn as_object_mut(&mut self) -> Option<&mut BTreeMap<String, JsonValue>> {
        match self {
            JsonValue::Object(map) => Some(map),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrate_sequential() {
        let mut reg = MigrationRegistry::new(2);
        reg.register(
            Migration::new(0, 1, "add status", |mut p| {
                p.as_object_mut()
                    .expect("obj")
                    .insert("status".to_string(), JsonValue::from("new"));
                Ok(p)
            })
            .expect("m"),
        )
        .expect("reg");
        reg.register(
            Migration::new(1, 2, "rename status", |mut p| {
                let obj = p.as_object_mut().expect("obj");
                let status = obj.remove("status").unwrap_or(JsonValue::Null);
                obj.insert("state".to_string(), status);
                Ok(p)
            })
            .expect("m"),
        )
        .expect("reg");
        let rec = VersionedRecord::new(0, JsonValue::parse(r#"{"id":"x"}"#).expect("json"));
        let migrated = reg.migrate_to_latest(rec).expect("migrate");
        assert_eq!(migrated.version, 2);
        assert_eq!(migrated.payload.get("state").and_then(JsonValue::as_str), Some("new"));
    }
}
