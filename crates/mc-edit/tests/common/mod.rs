#![allow(dead_code)]

use std::path::PathBuf;

use mc_core::{PathKey, Tag};
use mc_edit::{EditCtx, EditOptions, EditOutcome, PatchInput, ReplaceRequest};
use mc_fs::WorkspaceFs;
use mc_store::{CallId, Origin, RecordOutcome, Store};

/// A temp workspace plus a session store.
pub struct Ws {
    pub dir: tempfile::TempDir,
    pub fs: WorkspaceFs,
    pub store: Store,
    pub call: u64,
    pub options: EditOptions,
}

impl Ws {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let fs = WorkspaceFs::new(dir.path()).unwrap();
        Self {
            dir,
            fs,
            store: Store::default(),
            call: 0,
            options: EditOptions::default(),
        }
    }

    pub fn abs(&self, rel: &str) -> PathBuf {
        self.dir.path().join(rel)
    }

    pub fn put(&self, rel: &str, content: &str) {
        self.put_bytes(rel, content.as_bytes());
    }

    pub fn put_bytes(&self, rel: &str, bytes: &[u8]) {
        let p = self.abs(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(p, bytes).unwrap();
    }

    pub fn get(&self, rel: &str) -> String {
        String::from_utf8(self.get_bytes(rel)).unwrap()
    }

    pub fn get_bytes(&self, rel: &str) -> Vec<u8> {
        std::fs::read(self.abs(rel)).unwrap()
    }

    pub fn exists(&self, rel: &str) -> bool {
        self.abs(rel).exists()
    }

    /// Simulate the read tool: record the file and mark `ranges` (all lines when empty) as seen. Returns the tag.
    pub fn read_ranges(&mut self, rel: &str, ranges: &[(u32, u32)]) -> Tag {
        let bytes = self.get_bytes(rel);
        let key = PathKey(rel.to_owned());
        let outcome = self
            .store
            .record_bytes(key.clone(), &bytes, Origin::Read { turn: 1 })
            .unwrap();
        let (id, tag) = match outcome {
            RecordOutcome::Stored { id, tag } | RecordOutcome::Unchanged { id, tag } => (id, tag),
            other => panic!("not stored: {other:?}"),
        };
        let n = self.store.current(&key).unwrap().snap.line_count;
        let ranges = if ranges.is_empty() {
            vec![(1, n.max(1))]
        } else {
            ranges.to_vec()
        };
        self.store.mark_seen(&key, id, &ranges).unwrap();
        tag
    }

    pub fn read(&mut self, rel: &str) -> Tag {
        self.read_ranges(rel, &[])
    }

    pub fn current_tag(&self, rel: &str) -> Tag {
        self.store.current(&PathKey(rel.to_owned())).unwrap().snap.tag
    }

    fn ctx(&mut self) -> EditCtx<'_> {
        self.call += 1;
        let mut ctx = EditCtx::new(&self.fs, &mut self.store, CallId(self.call));
        ctx.options = self.options.clone();
        ctx
    }

    pub fn edit(&mut self, patch: &str) -> EditOutcome {
        let mut ctx = self.ctx();
        mc_edit::apply(&mut ctx, PatchInput::Text(patch))
    }

    pub fn edit_known(&mut self, patch: &str, known: &[&str]) -> EditOutcome {
        let known: Vec<PathKey> = known.iter().map(|k| PathKey((*k).to_owned())).collect();
        let mut ctx = self.ctx();
        ctx.known_paths = known;
        mc_edit::apply(&mut ctx, PatchInput::Text(patch))
    }

    pub fn edit_json(&mut self, args: &str) -> EditOutcome {
        let mut ctx = self.ctx();
        mc_edit::apply(&mut ctx, PatchInput::Json(args))
    }

    pub fn replace(&mut self, path: &str, old: &str, new: &str, all: bool) -> EditOutcome {
        let mut ctx = self.ctx();
        mc_edit::replace(
            &mut ctx,
            &ReplaceRequest {
                path,
                old_string: old,
                new_string: new,
                replace_all: all,
            },
        )
    }
}

/// `n` numbered lines `l1`..`ln`, LF, final newline.
pub fn numbered(n: u32) -> String {
    (1..=n).map(|i| format!("l{i}\n")).collect()
}

#[track_caller]
pub fn assert_ok(out: &EditOutcome) {
    assert!(out.is_ok(), "expected ok, got {:?}:\n{}", out.status, out.text);
}

#[track_caller]
pub fn assert_err(out: &EditOutcome, kind: &str) {
    assert!(!out.is_ok(), "expected {kind} error, got ok:\n{}", out.text);
    assert!(
        out.errors.iter().any(|e| e.kind.as_str() == kind),
        "expected {kind}, got {:?}:\n{}",
        out.errors.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(),
        out.text
    );
}
