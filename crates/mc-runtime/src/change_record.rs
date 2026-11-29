//! Serializable form of the uncommitted-change log, so pending changes survive resume (frontend request 5).
//!
//! `mc-changes` has no serde, so [`ChangeRecord`] mirrors [`UncommittedChange`]. File bytes are stored as lower-case
//! hex: the snapshot stays text-safe in JSON and in the SQLite chat store. `size` and `hash64` are derived again on
//! load, so a record whose bytes were edited by hand can not carry a stale hash that undo would then trust.

use mc_changes::{ChangeKind, FileSnapshot, PatchTruncationReason, UncommittedChange};
use mc_core::{Tag, VersionId};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Why a stored change record could not be turned back into an [`UncommittedChange`].
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum ChangeRecordError {
    #[error("change record for call `{call_id}`: {reason}")]
    Invalid { call_id: String, reason: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKindRecord {
    Added,
    Modified,
    Deleted,
    Renamed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TruncationRecord {
    MaxLinesPerFile,
    MaxBytesPerFile,
    NotUtf8,
}

/// One side of a change: exact bytes (hex) plus the tag and version the edit engine knew.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSnapshotRecord {
    pub hex: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<u32>,
}

/// Persisted [`UncommittedChange`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeRecord {
    pub call_id: String,
    pub tool: String,
    pub kind: ChangeKindRecord,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<FileSnapshotRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<FileSnapshotRecord>,
    #[serde(default)]
    pub patch: String,
    #[serde(default)]
    pub patch_bytes: u64,
    #[serde(default)]
    pub patch_lines: u64,
    #[serde(default)]
    pub added_lines: u64,
    #[serde(default)]
    pub removed_lines: u64,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub truncation_reason: Option<TruncationRecord>,
}

impl From<&UncommittedChange> for ChangeRecord {
    fn from(change: &UncommittedChange) -> Self {
        Self {
            call_id: change.call_id.clone(),
            tool: change.tool.clone(),
            kind: match change.kind {
                ChangeKind::Added => ChangeKindRecord::Added,
                ChangeKind::Modified => ChangeKindRecord::Modified,
                ChangeKind::Deleted => ChangeKindRecord::Deleted,
                ChangeKind::Renamed => ChangeKindRecord::Renamed,
            },
            old_path: change.old_path.clone(),
            new_path: change.new_path.clone(),
            before: change.before.as_ref().map(encode_snapshot),
            after: change.after.as_ref().map(encode_snapshot),
            patch: change.patch.clone(),
            patch_bytes: change.patch_bytes as u64,
            patch_lines: change.patch_lines as u64,
            added_lines: change.added_lines as u64,
            removed_lines: change.removed_lines as u64,
            truncated: change.truncated,
            truncation_reason: change.truncation_reason.map(|reason| match reason {
                PatchTruncationReason::MaxLinesPerFile => TruncationRecord::MaxLinesPerFile,
                PatchTruncationReason::MaxBytesPerFile => TruncationRecord::MaxBytesPerFile,
                PatchTruncationReason::NotUtf8 => TruncationRecord::NotUtf8,
            }),
        }
    }
}

impl ChangeRecord {
    /// Rebuilds the live change. Fails on malformed hex or counts that do not fit this platform.
    pub fn decode(&self) -> Result<UncommittedChange, ChangeRecordError> {
        let invalid = |reason: &str| ChangeRecordError::Invalid {
            call_id: self.call_id.clone(),
            reason: reason.to_owned(),
        };
        let count = |value: u64| usize::try_from(value).map_err(|_| invalid("count does not fit in usize"));
        let side = |record: &Option<FileSnapshotRecord>| match record {
            None => Ok(None),
            Some(record) => decode_snapshot(record)
                .map(Some)
                .ok_or_else(|| invalid("file bytes are not valid hex")),
        };
        Ok(UncommittedChange {
            call_id: self.call_id.clone(),
            tool: self.tool.clone(),
            kind: match self.kind {
                ChangeKindRecord::Added => ChangeKind::Added,
                ChangeKindRecord::Modified => ChangeKind::Modified,
                ChangeKindRecord::Deleted => ChangeKind::Deleted,
                ChangeKindRecord::Renamed => ChangeKind::Renamed,
            },
            old_path: self.old_path.clone(),
            new_path: self.new_path.clone(),
            before: side(&self.before)?,
            after: side(&self.after)?,
            patch: self.patch.clone(),
            patch_bytes: count(self.patch_bytes)?,
            patch_lines: count(self.patch_lines)?,
            added_lines: count(self.added_lines)?,
            removed_lines: count(self.removed_lines)?,
            truncated: self.truncated,
            truncation_reason: self.truncation_reason.map(|reason| match reason {
                TruncationRecord::MaxLinesPerFile => PatchTruncationReason::MaxLinesPerFile,
                TruncationRecord::MaxBytesPerFile => PatchTruncationReason::MaxBytesPerFile,
                TruncationRecord::NotUtf8 => PatchTruncationReason::NotUtf8,
            }),
        })
    }
}

fn encode_snapshot(snapshot: &FileSnapshot) -> FileSnapshotRecord {
    FileSnapshotRecord {
        hex: to_hex(&snapshot.bytes),
        tag: snapshot.tag.map(|tag| tag.0),
        version: snapshot.version.map(|version| version.0),
    }
}

fn decode_snapshot(record: &FileSnapshotRecord) -> Option<FileSnapshot> {
    Some(FileSnapshot::from_bytes(
        from_hex(&record.hex)?,
        record.tag.map(Tag),
        record.version.map(VersionId),
    ))
}

fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

fn from_hex(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let digit = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    };
    (0..bytes.len())
        .step_by(2)
        .map(|index| Some(digit(bytes[index])? << 4 | digit(bytes[index + 1])?))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change() -> UncommittedChange {
        UncommittedChange {
            call_id: "c1".into(),
            tool: "edit".into(),
            kind: ChangeKind::Modified,
            old_path: Some("a.txt".into()),
            new_path: Some("a.txt".into()),
            before: Some(FileSnapshot::from_bytes(
                b"one\n".to_vec(),
                Some(Tag(0xAB12)),
                Some(VersionId(3)),
            )),
            after: Some(FileSnapshot::from_bytes(vec![0, 255, 7], None, None)),
            patch: "@@\n".into(),
            patch_bytes: 3,
            patch_lines: 1,
            added_lines: 2,
            removed_lines: 1,
            truncated: true,
            truncation_reason: Some(PatchTruncationReason::NotUtf8),
        }
    }

    #[test]
    fn round_trips_through_json() {
        let original = change();
        let json = serde_json::to_string(&ChangeRecord::from(&original)).unwrap();
        let back: ChangeRecord = serde_json::from_str(&json).unwrap();
        assert_eq!(back.decode().unwrap(), original);
    }

    #[test]
    fn bad_hex_is_a_typed_error() {
        let mut record = ChangeRecord::from(&change());
        record.after = Some(FileSnapshotRecord {
            hex: "zz".into(),
            tag: None,
            version: None,
        });
        assert!(matches!(record.decode(), Err(ChangeRecordError::Invalid { call_id, .. }) if call_id == "c1"));
        record.after = Some(FileSnapshotRecord {
            hex: "abc".into(),
            tag: None,
            version: None,
        });
        assert!(record.decode().is_err());
    }
}
