//! Generic key-value repository abstractions.
//!
//! The module defines a [`Repository`] trait, an [`InMemoryRepository`], and a
//! [`FileBackedRepository`] with an append-only write-ahead log, snapshot file,
//! compaction, and recovery on open.
//!
//! Filesystem access is intentionally confined to this module.

use crate::json::JsonValue;
use depot_core::{DomainError, DomainResult};
use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// Codec for serializing repository keys as stable strings.
pub trait KeyCodec<K>: fmt::Debug {
    /// Encodes a key as a string.
    fn encode_key(&self, key: &K) -> DomainResult<String>;
    /// Decodes a key from a string.
    fn decode_key(&self, raw: &str) -> DomainResult<K>;
}

/// Codec for serializing repository values as JSON.
pub trait StoreCodec<V>: fmt::Debug {
    /// Encodes a value to JSON.
    fn encode_value(&self, value: &V) -> DomainResult<JsonValue>;
    /// Decodes a value from JSON.
    fn decode_value(&self, value: &JsonValue) -> DomainResult<V>;
}

/// String codec for keys and values that are plain strings.
#[derive(Debug, Clone, Copy, Default)]
pub struct StringCodec;

impl KeyCodec<String> for StringCodec {
    fn encode_key(&self, key: &String) -> DomainResult<String> {
        Ok(key.clone())
    }

    fn decode_key(&self, raw: &str) -> DomainResult<String> {
        Ok(raw.to_string())
    }
}

impl StoreCodec<String> for StringCodec {
    fn encode_value(&self, value: &String) -> DomainResult<JsonValue> {
        Ok(JsonValue::String(value.clone()))
    }

    fn decode_value(&self, value: &JsonValue) -> DomainResult<String> {
        match value {
            JsonValue::String(s) => Ok(s.clone()),
            other => Err(DomainError::invalid(
                "repository.value",
                format!("expected string, got {}", other.type_name()),
            )),
        }
    }
}

/// Identity codec for JSON values.
#[derive(Debug, Clone, Copy, Default)]
pub struct JsonValueCodec;

impl StoreCodec<JsonValue> for JsonValueCodec {
    fn encode_value(&self, value: &JsonValue) -> DomainResult<JsonValue> {
        Ok(value.clone())
    }

    fn decode_value(&self, value: &JsonValue) -> DomainResult<JsonValue> {
        Ok(value.clone())
    }
}

/// Codec for `i64` values stored as JSON numbers.
#[derive(Debug, Clone, Copy, Default)]
pub struct I64Codec;

impl StoreCodec<i64> for I64Codec {
    fn encode_value(&self, value: &i64) -> DomainResult<JsonValue> {
        Ok(JsonValue::from(*value))
    }

    fn decode_value(&self, value: &JsonValue) -> DomainResult<i64> {
        value.as_i64().ok_or_else(|| {
            DomainError::invalid("repository.value", format!("expected integer, got {}", value.type_name()))
        })
    }
}

/// Generic key codec for types implementing `Display` and `FromStr`.
#[derive(Debug, Clone, Copy, Default)]
pub struct DisplayFromStrKeyCodec<T> {
    _marker: std::marker::PhantomData<T>,
}

impl<T> DisplayFromStrKeyCodec<T> {
    /// Creates a new codec.
    pub fn new() -> Self {
        Self {
            _marker: std::marker::PhantomData,
        }
    }
}

impl<T> KeyCodec<T> for DisplayFromStrKeyCodec<T>
where
    T: fmt::Display + FromStr + fmt::Debug,
    <T as FromStr>::Err: fmt::Display,
{
    fn encode_key(&self, key: &T) -> DomainResult<String> {
        Ok(key.to_string())
    }

    fn decode_key(&self, raw: &str) -> DomainResult<T> {
        raw.parse::<T>().map_err(|e| {
            DomainError::invalid("repository.key", format!("failed to parse key '{raw}': {e}"))
        })
    }
}

/// Generic key-value repository interface.
pub trait Repository<K, V> {
    /// Returns the value for `key`, if present.
    fn get(&self, key: &K) -> DomainResult<Option<V>>;

    /// Inserts or replaces a value for `key`.
    fn put(&mut self, key: K, value: V) -> DomainResult<()>;

    /// Deletes `key`, returning whether it existed.
    fn delete(&mut self, key: &K) -> DomainResult<bool>;

    /// Returns whether `key` exists.
    fn contains(&self, key: &K) -> DomainResult<bool> {
        Ok(self.get(key)?.is_some())
    }

    /// Returns all keys in deterministic order.
    fn keys(&self) -> DomainResult<Vec<K>>;

    /// Returns the number of entries.
    fn len(&self) -> DomainResult<usize>;

    /// Returns true when the repository is empty.
    fn is_empty(&self) -> DomainResult<bool> {
        Ok(self.len()? == 0)
    }

    /// Removes all entries.
    fn clear(&mut self) -> DomainResult<()>;
}

/// In-memory repository backed by a [`BTreeMap`].
#[derive(Debug, Clone)]
pub struct InMemoryRepository<K, V>
where
    K: Ord + Clone,
    V: Clone,
{
    entries: BTreeMap<K, V>,
}

impl<K, V> Default for InMemoryRepository<K, V>
where
    K: Ord + Clone,
    V: Clone,
{
    fn default() -> Self {
        Self::new()
    }
}

impl<K, V> InMemoryRepository<K, V>
where
    K: Ord + Clone,
    V: Clone,
{
    /// Creates an empty repository.
    pub fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }

    /// Returns a reference to the underlying map.
    pub fn entries(&self) -> &BTreeMap<K, V> {
        &self.entries
    }

    /// Returns values in key order.
    pub fn values(&self) -> Vec<V> {
        self.entries.values().cloned().collect()
    }
}

impl<K, V> Repository<K, V> for InMemoryRepository<K, V>
where
    K: Ord + Clone,
    V: Clone,
{
    fn get(&self, key: &K) -> DomainResult<Option<V>> {
        Ok(self.entries.get(key).cloned())
    }

    fn put(&mut self, key: K, value: V) -> DomainResult<()> {
        self.entries.insert(key, value);
        Ok(())
    }

    fn delete(&mut self, key: &K) -> DomainResult<bool> {
        Ok(self.entries.remove(key).is_some())
    }

    fn keys(&self) -> DomainResult<Vec<K>> {
        Ok(self.entries.keys().cloned().collect())
    }

    fn len(&self) -> DomainResult<usize> {
        Ok(self.entries.len())
    }

    fn clear(&mut self) -> DomainResult<()> {
        self.entries.clear();
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LogOp {
    Put,
    Delete,
}

impl LogOp {
    fn as_str(self) -> &'static str {
        match self {
            LogOp::Put => "put",
            LogOp::Delete => "del",
        }
    }

    fn parse(s: &str) -> DomainResult<Self> {
        match s {
            "put" => Ok(LogOp::Put),
            "del" => Ok(LogOp::Delete),
            other => Err(DomainError::invalid(
                "repository.log",
                format!("unknown log op '{other}'"),
            )),
        }
    }
}

#[derive(Debug, Clone)]
struct LogRecord {
    op: LogOp,
    key: String,
    value: Option<JsonValue>,
}

impl LogRecord {
    fn to_json(&self) -> JsonValue {
        let mut map = BTreeMap::new();
        map.insert("op".to_string(), JsonValue::String(self.op.as_str().to_string()));
        map.insert("key".to_string(), JsonValue::String(self.key.clone()));
        match &self.value {
            Some(v) => {
                map.insert("value".to_string(), v.clone());
            }
            None => {
                map.insert("value".to_string(), JsonValue::Null);
            }
        }
        JsonValue::Object(map)
    }

    fn from_json(value: &JsonValue) -> DomainResult<Self> {
        let obj = value.as_object().ok_or_else(|| {
            DomainError::invalid("repository.log", "log record must be an object")
        })?;
        let op = obj
            .get("op")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| DomainError::invalid("repository.log", "missing op"))?;
        let key = obj
            .get("key")
            .and_then(JsonValue::as_str)
            .ok_or_else(|| DomainError::invalid("repository.log", "missing key"))?;
        let op = LogOp::parse(op)?;
        let value = match op {
            LogOp::Put => Some(
                obj.get("value")
                    .cloned()
                    .ok_or_else(|| DomainError::invalid("repository.log", "missing value"))?,
            ),
            LogOp::Delete => None,
        };
        Ok(LogRecord {
            op,
            key: key.to_string(),
            value,
        })
    }
}

/// File-backed repository using append log + snapshot + compaction.
///
/// The repository keeps an in-memory `BTreeMap<String, JsonValue>` as the source
/// of truth after open. Mutations append to `wal.log`. `compact()` rewrites
/// `snapshot.json` and truncates the log. `open()` replays snapshot then log.
#[derive(Debug)]
pub struct FileBackedRepository<K, V, KC, VC>
where
    KC: KeyCodec<K>,
    VC: StoreCodec<V>,
{
    dir: PathBuf,
    entries: BTreeMap<String, JsonValue>,
    key_codec: KC,
    value_codec: VC,
    log_len: usize,
    compaction_threshold: usize,
    _marker: std::marker::PhantomData<(K, V)>,
}

impl<K, V, KC, VC> FileBackedRepository<K, V, KC, VC>
where
    K: Clone + Ord + fmt::Debug,
    KC: KeyCodec<K>,
    VC: StoreCodec<V>,
{
    /// Opens or creates a file-backed repository in `dir`.
    pub fn open(dir: impl AsRef<Path>, key_codec: KC, value_codec: VC) -> DomainResult<Self> {
        let dir = dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir).map_err(|e| {
            DomainError::invalid("repository.dir", format!("failed to create {}: {e}", dir.display()))
        })?;
        let mut repo = Self {
            dir,
            entries: BTreeMap::new(),
            key_codec,
            value_codec,
            log_len: 0,
            compaction_threshold: 128,
            _marker: std::marker::PhantomData,
        };
        repo.recover()?;
        Ok(repo)
    }

    /// Sets the number of log records that triggers compaction recommendation.
    pub fn set_compaction_threshold(&mut self, threshold: usize) {
        self.compaction_threshold = threshold.max(1);
    }

    /// Returns the configured compaction threshold.
    pub fn compaction_threshold(&self) -> usize {
        self.compaction_threshold
    }

    /// Returns the current number of WAL records since last snapshot.
    pub fn log_len(&self) -> usize {
        self.log_len
    }

    /// Returns whether compaction should be performed.
    pub fn should_compact(&self) -> bool {
        self.log_len >= self.compaction_threshold
    }

    /// Compacts snapshot and truncates WAL.
    pub fn compact(&mut self) -> DomainResult<()> {
        self.write_snapshot()?;
        self.truncate_log()?;
        self.log_len = 0;
        Ok(())
    }

    /// Returns repository directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn snapshot_path(&self) -> PathBuf {
        self.dir.join("snapshot.json")
    }

    fn log_path(&self) -> PathBuf {
        self.dir.join("wal.log")
    }

    fn recover(&mut self) -> DomainResult<()> {
        self.entries.clear();
        self.log_len = 0;
        self.load_snapshot()?;
        self.replay_log()?;
        Ok(())
    }

    fn load_snapshot(&mut self) -> DomainResult<()> {
        let path = self.snapshot_path();
        if !path.exists() {
            return Ok(());
        }
        let content = fs::read_to_string(&path).map_err(|e| {
            DomainError::invalid("repository.snapshot", format!("read {}: {e}", path.display()))
        })?;
        if content.trim().is_empty() {
            return Ok(());
        }
        let value = JsonValue::parse(&content).map_err(|e| {
            DomainError::invalid("repository.snapshot", format!("parse {}: {e}", path.display()))
        })?;
        let obj = value.as_object().ok_or_else(|| {
            DomainError::invalid("repository.snapshot", "snapshot must be a JSON object")
        })?;
        let entries = obj.get("entries").ok_or_else(|| {
            DomainError::invalid("repository.snapshot", "snapshot missing entries")
        })?;
        let entries_obj = entries.as_object().ok_or_else(|| {
            DomainError::invalid("repository.snapshot", "snapshot entries must be an object")
        })?;
        for (k, v) in entries_obj {
            self.entries.insert(k.clone(), v.clone());
        }
        Ok(())
    }

    fn replay_log(&mut self) -> DomainResult<()> {
        let path = self.log_path();
        if !path.exists() {
            return Ok(());
        }
        let content = fs::read_to_string(&path).map_err(|e| {
            DomainError::invalid("repository.log", format!("read {}: {e}", path.display()))
        })?;
        for (idx, line) in content.lines().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            let value = JsonValue::parse(line).map_err(|e| {
                DomainError::Parse {
                    line: idx + 1,
                    reason: format!("invalid WAL record: {e}"),
                }
            })?;
            let record = LogRecord::from_json(&value)?;
            match record.op {
                LogOp::Put => {
                    let v = record.value.ok_or_else(|| {
                        DomainError::invalid("repository.log", "put record missing value")
                    })?;
                    self.entries.insert(record.key, v);
                }
                LogOp::Delete => {
                    self.entries.remove(&record.key);
                }
            }
            self.log_len += 1;
        }
        Ok(())
    }

    fn append_log(&mut self, record: &LogRecord) -> DomainResult<()> {
        let path = self.log_path();
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| {
                DomainError::invalid("repository.log", format!("open {}: {e}", path.display()))
            })?;
        let mut line = record.to_json().to_json_string();
        line.push('\n');
        file.write_all(line.as_bytes()).map_err(|e| {
            DomainError::invalid("repository.log", format!("write {}: {e}", path.display()))
        })?;
        file.flush().map_err(|e| {
            DomainError::invalid("repository.log", format!("flush {}: {e}", path.display()))
        })?;
        self.log_len += 1;
        if self.should_compact() {
            self.compact()?;
        }
        Ok(())
    }

    fn write_snapshot(&self) -> DomainResult<()> {
        let mut root = BTreeMap::new();
        let mut entries = BTreeMap::new();
        for (k, v) in &self.entries {
            entries.insert(k.clone(), v.clone());
        }
        root.insert("version".to_string(), JsonValue::from(1i64));
        root.insert("entries".to_string(), JsonValue::Object(entries));
        let snapshot = JsonValue::Object(root).to_pretty_string();
        let path = self.snapshot_path();
        let tmp = self.dir.join("snapshot.json.tmp");
        fs::write(&tmp, snapshot.as_bytes()).map_err(|e| {
            DomainError::invalid("repository.snapshot", format!("write {}: {e}", tmp.display()))
        })?;
        fs::rename(&tmp, &path).map_err(|e| {
            DomainError::invalid("repository.snapshot", format!("rename {}: {e}", path.display()))
        })?;
        Ok(())
    }

    fn truncate_log(&self) -> DomainResult<()> {
        let path = self.log_path();
        fs::write(&path, b"").map_err(|e| {
            DomainError::invalid("repository.log", format!("truncate {}: {e}", path.display()))
        })?;
        Ok(())
    }

    fn decode_entry(&self, key: &str, value: &JsonValue) -> DomainResult<(K, V)> {
        let k = self.key_codec.decode_key(key)?;
        let v = self.value_codec.decode_value(value)?;
        Ok((k, v))
    }
}

impl<K, V, KC, VC> Repository<K, V> for FileBackedRepository<K, V, KC, VC>
where
    K: Clone + Ord + fmt::Debug,
    KC: KeyCodec<K>,
    VC: StoreCodec<V>,
{
    fn get(&self, key: &K) -> DomainResult<Option<V>> {
        let raw_key = self.key_codec.encode_key(key)?;
        match self.entries.get(&raw_key) {
            Some(value) => Ok(Some(self.value_codec.decode_value(value)?)),
            None => Ok(None),
        }
    }

    fn put(&mut self, key: K, value: V) -> DomainResult<()> {
        let raw_key = self.key_codec.encode_key(&key)?;
        let raw_value = self.value_codec.encode_value(&value)?;
        let record = LogRecord {
            op: LogOp::Put,
            key: raw_key.clone(),
            value: Some(raw_value.clone()),
        };
        self.append_log(&record)?;
        self.entries.insert(raw_key, raw_value);
        Ok(())
    }

    fn delete(&mut self, key: &K) -> DomainResult<bool> {
        let raw_key = self.key_codec.encode_key(key)?;
        if !self.entries.contains_key(&raw_key) {
            return Ok(false);
        }
        let record = LogRecord {
            op: LogOp::Delete,
            key: raw_key.clone(),
            value: None,
        };
        self.append_log(&record)?;
        Ok(self.entries.remove(&raw_key).is_some())
    }

    fn keys(&self) -> DomainResult<Vec<K>> {
        let mut keys = Vec::with_capacity(self.entries.len());
        for raw in self.entries.keys() {
            keys.push(self.key_codec.decode_key(raw)?);
        }
        Ok(keys)
    }

    fn len(&self) -> DomainResult<usize> {
        Ok(self.entries.len())
    }

    fn clear(&mut self) -> DomainResult<()> {
        let keys: Vec<String> = self.entries.keys().cloned().collect();
        for key in keys {
            let record = LogRecord {
                op: LogOp::Delete,
                key: key.clone(),
                value: None,
            };
            self.append_log(&record)?;
            self.entries.remove(&key);
        }
        Ok(())
    }
}

impl<K, V, KC, VC> FileBackedRepository<K, V, KC, VC>
where
    K: Clone + Ord + fmt::Debug,
    KC: KeyCodec<K>,
    VC: StoreCodec<V>,
{
    /// Returns all entries in key order.
    pub fn entries(&self) -> DomainResult<Vec<(K, V)>> {
        let mut out = Vec::with_capacity(self.entries.len());
        for (k, v) in &self.entries {
            out.push(self.decode_entry(k, v)?);
        }
        Ok(out)
    }

    /// Returns all values in key order.
    pub fn values(&self) -> DomainResult<Vec<V>> {
        let mut out = Vec::with_capacity(self.entries.len());
        for value in self.entries.values() {
            out.push(self.value_codec.decode_value(value)?);
        }
        Ok(out)
    }
}
