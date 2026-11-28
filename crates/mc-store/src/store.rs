//! Per-path version chain, budgets, registers, and the no-op guard.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use mc_core::{PathKey, Tag, VersionId};
use mc_text::{DecodeError, Eol, Normalized};
use xxhash_rust::xxh3::xxh3_64;

use crate::linemap::{AnchorLoc, LineMap, MappedLoc, RemapFail};
use crate::seen::SeenSet;
use crate::tag::{Minted, canonical_bytes, is_register_name, mint_tag};

pub const DEFAULT_MAX_VERSIONS: usize = 4;
pub const DEFAULT_MAX_PATHS: usize = 256;
pub const DEFAULT_BUDGET_BYTES: u64 = 64 * 1024 * 1024;
pub const DEFAULT_RETAIN_TEXT_MAX: u64 = 4 * 1024 * 1024;
pub const DEFAULT_TAG_MAX: u64 = 64 * 1024 * 1024;
/// The third consecutive identical no-op is a hard error (PLAN.md §3.4).
pub const NOOP_HARD_LIMIT: u8 = 3;

/// Limits copied from oh-my-pi's edit store. Zero disables that cap (except the byte budget,
/// where zero retains no text).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Budget {
    pub max_versions: usize,
    pub max_paths: usize,
    pub max_bytes: u64,
    /// Files larger than this keep a tag and a line count, not the text.
    pub retain_text_max: u64,
    /// Files larger than this are not tagged or stored.
    pub tag_max: u64,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            max_versions: DEFAULT_MAX_VERSIONS,
            max_paths: DEFAULT_MAX_PATHS,
            max_bytes: DEFAULT_BUDGET_BYTES,
            retain_text_max: DEFAULT_RETAIN_TEXT_MAX,
            tag_max: DEFAULT_TAG_MAX,
        }
    }
}

/// Id of one tool call, owned by the agent loop. Defined here so `mc-core` stays data-only.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct CallId(pub u64);

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum Origin {
    Read { turn: u32 },
    Search { turn: u32 },
    OwnEdit { call: CallId },
    External,
    Lsp { call: CallId },
}

/// LF-normalised, BOM-stripped snapshot. `text` is empty when [`Self::text_retained`] is false.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub path: PathKey,
    pub text: Arc<str>,
    pub line_starts: Arc<[u32]>,
    pub tag: Tag,
    pub hash64: u64,
    pub eol: Eol,
    pub bom: bool,
    pub final_newline: bool,
    pub line_count: u32,
    pub text_retained: bool,
}

impl Snapshot {
    /// 1-based line without its newline, or `None` when the text was not retained.
    pub fn line(&self, n: u32) -> Option<&str> {
        if !self.text_retained || n == 0 {
            return None;
        }
        let index = (n as usize).checked_sub(1)?;
        let start = *self.line_starts.get(index)? as usize;
        let end = if index + 1 < self.line_starts.len() {
            self.line_starts[index + 1] as usize - 1
        } else if self.final_newline {
            self.text.len().checked_sub(1)?
        } else {
            self.text.len()
        };
        self.text.get(start..end)
    }

    pub fn lines(&self) -> Vec<&str> {
        (1..=self.line_count).filter_map(|n| self.line(n)).collect()
    }
}

#[derive(Clone, Debug)]
pub struct Version {
    pub id: VersionId,
    pub snap: Arc<Snapshot>,
    pub seen: SeenSet,
    /// Lines displayed through a column window in this context.
    pub truncated: SeenSet,
    pub forgotten: bool,
    pub parent: Option<VersionId>,
    pub from_parent: Option<LineMap>,
    pub origin: Origin,
    pub salt: u64,
}

impl Version {
    /// A forgotten version's recorded lines are not in the model's context (PLAN.md §11.3).
    pub fn line_visible(&self, line: u32) -> bool {
        !self.forgotten && self.seen.contains(line)
    }
}

/// Seen-line record kept after a version's text is dropped. Keyed by [`Snapshot::hash64`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provenance {
    pub hash64: u64,
    pub tag: Tag,
    pub salt: u64,
    pub seen: SeenSet,
    /// Lines displayed through a column window in this context.
    pub truncated: SeenSet,
    pub forgotten: bool,
    pub line_count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordOutcome {
    Stored {
        id: VersionId,
        tag: Tag,
    },
    /// Hash, line text, EOL, and BOM all match the current version. No new version was pushed.
    Unchanged {
        id: VersionId,
        tag: Tag,
    },
    /// Over [`Budget::retain_text_max`]. The tag resolves, but there is no text to diff.
    TagOnly {
        id: VersionId,
        tag: Tag,
        line_count: u32,
    },
    /// Over [`Budget::tag_max`]. Nothing was stored.
    Untagged,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreError {
    UnknownPath,
    UnknownVersion,
    UnknownTag,
    /// A step on the chain has no line map because a parent kept no text.
    NotRetained,
    /// `from` is not an ancestor of `to` on this path's single chain.
    NotAncestor,
    BadRegisterName,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResolveError {
    Store(StoreError),
    Remap(RemapFail),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NoopVerdict {
    /// First or second identical no-op. The caller surfaces a diagnostic, not `Error[no_change]`.
    Diagnostic { count: u8 },
    /// Third or later. The caller surfaces `Error[no_change]`.
    Reject { count: u8 },
}

#[derive(Clone, Debug)]
struct PathHistory {
    versions: VecDeque<Version>,
    by_tag: HashMap<Tag, VersionId>,
    provenance: HashMap<u64, Provenance>,
    touched: u64,
}

impl PathHistory {
    fn new(touched: u64) -> Self {
        Self {
            versions: VecDeque::new(),
            by_tag: HashMap::new(),
            provenance: HashMap::new(),
            touched,
        }
    }

    fn version(&self, id: VersionId) -> Option<&Version> {
        self.versions.iter().find(|version| version.id == id)
    }
}

/// Session snapshot store. Not internally synchronised.
#[derive(Clone, Debug)]
pub struct Store {
    paths: HashMap<PathKey, PathHistory>,
    registers: HashMap<String, Arc<[String]>>,
    noop: HashMap<PathKey, (u64, u8)>,
    budget: Budget,
    bytes: u64,
    clock: u64,
    next_id: u32,
}

impl Default for Store {
    fn default() -> Self {
        Self::new(Budget::default())
    }
}

impl Store {
    pub fn new(budget: Budget) -> Self {
        Self {
            paths: HashMap::new(),
            registers: HashMap::new(),
            noop: HashMap::new(),
            budget,
            bytes: 0,
            clock: 0,
            next_id: 1,
        }
    }

    pub fn budget(&self) -> &Budget {
        &self.budget
    }

    pub fn bytes_used(&self) -> u64 {
        self.bytes
    }

    pub fn path_count(&self) -> usize {
        self.paths.len()
    }

    pub fn version_count(&self, path: &PathKey) -> usize {
        self.paths.get(path).map(|hist| hist.versions.len()).unwrap_or(0)
    }

    /// Oldest version first.
    pub fn versions(&self, path: &PathKey) -> impl Iterator<Item = &Version> {
        self.paths.get(path).into_iter().flat_map(|hist| hist.versions.iter())
    }

    pub fn current(&self, path: &PathKey) -> Option<&Version> {
        self.paths.get(path).and_then(|hist| hist.versions.back())
    }

    pub fn version(&self, path: &PathKey, id: VersionId) -> Option<&Version> {
        self.paths.get(path).and_then(|hist| hist.version(id))
    }

    pub fn version_by_tag(&self, path: &PathKey, tag: Tag) -> Option<&Version> {
        let hist = self.paths.get(path)?;
        let id = *hist.by_tag.get(&tag)?;
        hist.version(id)
    }

    pub fn provenance(&self, path: &PathKey, hash64: u64) -> Option<&Provenance> {
        self.paths.get(path).and_then(|hist| hist.provenance.get(&hash64))
    }

    pub fn provenance_by_tag(&self, path: &PathKey, tag: Tag) -> Option<&Provenance> {
        self.paths.get(path)?.provenance.values().find(|entry| entry.tag == tag)
    }

    /// Tags are path-local. Return all matching paths in display order.
    pub fn paths_for_tag(&self, tag: Tag) -> Vec<&PathKey> {
        let mut paths: Vec<_> = self
            .paths
            .iter()
            .filter_map(|(path, history)| {
                (history.by_tag.contains_key(&tag) || self.provenance_by_tag(path, tag).is_some()).then_some(path)
            })
            .collect();
        paths.sort_by(|a, b| a.0.cmp(&b.0));
        paths
    }

    pub fn remove_path(&mut self, path: &PathKey) {
        self.evict_path(path);
        self.noop.remove(path);
    }

    pub fn rename_path(&mut self, source: &PathKey, target: PathKey) {
        if *source == target {
            return;
        }
        self.remove_path(&target);
        self.noop.remove(source);
        if let Some(mut history) = self.paths.remove(source) {
            for version in &mut history.versions {
                Arc::make_mut(&mut version.snap).path = target.clone();
            }
            self.paths.insert(target.clone(), history);
            self.touch(&target);
        }
    }

    pub fn record_bytes(&mut self, path: PathKey, bytes: &[u8], origin: Origin) -> Result<RecordOutcome, DecodeError> {
        if bytes.len() as u64 > self.budget.tag_max {
            return Ok(RecordOutcome::Untagged);
        }
        let norm = Normalized::from_bytes(bytes)?;
        Ok(self.record_normalized(path, &norm, origin, bytes.len() as u64))
    }

    /// `byte_len` is the on-disk size used for the 4 MiB / 64 MiB gates, not the normalised length.
    pub fn record_normalized(
        &mut self,
        path: PathKey,
        norm: &Normalized,
        origin: Origin,
        byte_len: u64,
    ) -> RecordOutcome {
        self.record_normalized_with_map(path, norm, origin, byte_len, None)
    }

    /// Use an operation-derived map only when its base is still the current version.
    pub fn record_normalized_with_map(
        &mut self,
        path: PathKey,
        norm: &Normalized,
        origin: Origin,
        byte_len: u64,
        exact: Option<(VersionId, LineMap)>,
    ) -> RecordOutcome {
        if byte_len > self.budget.tag_max {
            return RecordOutcome::Untagged;
        }
        let canon = canonical_bytes(&norm.lines, norm.final_newline);
        let minted = self.mint(&path, &canon);
        if let Some((id, tag)) = self.refresh_if_unchanged(&path, norm, minted.hash64) {
            self.enforce_limits();
            return RecordOutcome::Unchanged { id, tag };
        }
        let (parent, from_parent) = match exact {
            Some((base, map)) if self.current(&path).is_some_and(|v| v.id == base) => (Some(base), Some(map)),
            _ => self.parent_map(&path, norm),
        };
        let retain = byte_len <= self.budget.retain_text_max;
        let snap = build_snapshot(path.clone(), norm, &minted, retain);
        let id = self.allocate_id();
        self.insert_version(
            path.clone(),
            Version {
                id,
                snap,
                seen: SeenSet::new(),
                truncated: SeenSet::new(),
                forgotten: false,
                parent,
                from_parent,
                origin,
                salt: minted.salt,
            },
        );
        self.enforce_limits();
        self.outcome_after_insert(&path, id, minted.tag)
    }

    /// Record lines as seen. The first call after [`Self::forget`] replaces the set, so lines
    /// that left the context do not become editable again.
    pub fn mark_seen(&mut self, path: &PathKey, id: VersionId, ranges: &[(u32, u32)]) -> Result<(), StoreError> {
        self.mark_displayed(path, id, ranges, &[])
    }

    /// A partial display never grants full-line visibility or revokes an earlier full read.
    pub fn mark_displayed(
        &mut self,
        path: &PathKey,
        id: VersionId,
        ranges: &[(u32, u32)],
        truncated: &[u32],
    ) -> Result<(), StoreError> {
        self.touch(path);
        let version = self.version_mut(path, id)?;
        if version.forgotten {
            version.seen.clear();
            version.truncated.clear();
            version.forgotten = false;
        }
        for &line in truncated {
            version.truncated.insert_line(line);
        }
        for &(start, end) in ranges {
            version.seen.insert_range(start, end);
        }
        Ok(())
    }

    pub fn forget(&mut self, path: &PathKey, id: VersionId) -> Result<(), StoreError> {
        self.touch(path);
        let version = self.version_mut(path, id)?;
        version.forgotten = true;
        Ok(())
    }

    pub fn line_map_between(&self, path: &PathKey, from: VersionId, to: VersionId) -> Result<LineMap, StoreError> {
        let hist = self.paths.get(path).ok_or(StoreError::UnknownPath)?;
        if from == to {
            let version = hist.version(from).ok_or(StoreError::UnknownVersion)?;
            return Ok(LineMap::identity(version.snap.line_count));
        }
        let mut chain = vec![to];
        let mut cursor = to;
        loop {
            if chain.len() > hist.versions.len() + 1 {
                return Err(StoreError::NotAncestor);
            }
            let version = hist.version(cursor).ok_or(StoreError::UnknownVersion)?;
            let Some(parent) = version.parent else {
                return Err(StoreError::NotAncestor);
            };
            chain.push(parent);
            if parent == from {
                break;
            }
            cursor = parent;
        }
        chain.reverse();
        let start = hist.version(from).ok_or(StoreError::UnknownVersion)?;
        let mut composed = LineMap::identity(start.snap.line_count);
        for id in chain.iter().skip(1) {
            let child = hist.version(*id).ok_or(StoreError::UnknownVersion)?;
            let step = child.from_parent.as_ref().ok_or(StoreError::NotRetained)?;
            composed = composed.compose(step);
        }
        Ok(composed)
    }

    /// Compose the chain from `tag` to the current version and run the §8.4 anchor check.
    pub fn resolve_anchor(&mut self, path: &PathKey, tag: Tag, loc: AnchorLoc) -> Result<MappedLoc, ResolveError> {
        self.touch(path);
        let (from, to, old_len, new_len) = {
            let hist = self
                .paths
                .get(path)
                .ok_or(ResolveError::Store(StoreError::UnknownPath))?;
            let from = hist.by_tag.get(&tag).copied().ok_or_else(|| {
                ResolveError::Store(if self.provenance_by_tag(path, tag).is_some() {
                    StoreError::NotRetained
                } else {
                    StoreError::UnknownTag
                })
            })?;
            let to = hist
                .versions
                .back()
                .map(|version| version.id)
                .ok_or(ResolveError::Store(StoreError::UnknownVersion))?;
            let old_len = hist
                .version(from)
                .ok_or(ResolveError::Store(StoreError::UnknownVersion))?
                .snap
                .line_count;
            let new_len = hist
                .version(to)
                .ok_or(ResolveError::Store(StoreError::UnknownVersion))?
                .snap
                .line_count;
            (from, to, old_len, new_len)
        };
        let map = self.line_map_between(path, from, to).map_err(ResolveError::Store)?;
        map.check_anchor(loc, old_len, new_len).map_err(ResolveError::Remap)
    }

    pub fn set_register(&mut self, name: &str, lines: Vec<String>) -> Result<(), StoreError> {
        if !is_register_name(name) {
            return Err(StoreError::BadRegisterName);
        }
        self.registers.insert(name.to_owned(), Arc::from(lines));
        Ok(())
    }

    pub fn register(&self, name: &str) -> Option<&[String]> {
        self.registers.get(name).map(Arc::as_ref)
    }

    pub fn remove_register(&mut self, name: &str) -> Option<Arc<[String]>> {
        self.registers.remove(name)
    }

    /// Count a byte-identical edit that changed nothing. A different payload starts over.
    /// [`Self::note_edit`] clears the streak after a real change.
    pub fn note_noop(&mut self, path: &PathKey, payload: u64) -> NoopVerdict {
        self.touch(path);
        let entry = self.noop.entry(path.clone()).or_insert((payload, 0));
        if entry.0 != payload {
            *entry = (payload, 1);
            return NoopVerdict::Diagnostic { count: 1 };
        }
        entry.1 = entry.1.saturating_add(1);
        if entry.1 >= NOOP_HARD_LIMIT {
            NoopVerdict::Reject { count: entry.1 }
        } else {
            NoopVerdict::Diagnostic { count: entry.1 }
        }
    }

    pub fn note_edit(&mut self, path: &PathKey) {
        self.noop.remove(path);
        self.touch(path);
    }

    fn mint(&self, path: &PathKey, canon: &[u8]) -> Minted {
        let Some(hist) = self.paths.get(path) else {
            return mint_tag(canon, |_| None);
        };
        let hash64 = xxh3_64(canon);
        if let Some(version) = hist.versions.iter().find(|version| version.snap.hash64 == hash64) {
            return Minted {
                tag: version.snap.tag,
                hash64,
                salt: version.salt,
            };
        }
        if let Some(prov) = hist.provenance.get(&hash64) {
            let blocked = hist
                .by_tag
                .get(&prov.tag)
                .is_some_and(|id| hist.version(*id).is_some_and(|version| version.snap.hash64 != hash64));
            if !blocked {
                return Minted {
                    tag: prov.tag,
                    hash64,
                    salt: prov.salt,
                };
            }
        }
        mint_tag(canon, |tag| {
            hist.by_tag
                .get(&tag)
                .and_then(|id| hist.version(*id))
                .map(|v| v.snap.hash64)
                .or_else(|| self.provenance_by_tag(path, tag).map(|entry| entry.hash64))
        })
    }

    fn refresh_if_unchanged(&mut self, path: &PathKey, norm: &Normalized, hash: u64) -> Option<(VersionId, Tag)> {
        self.touch(path);
        let hist = self.paths.get_mut(path)?;
        let current = hist.versions.back_mut()?;
        if current.snap.hash64 != hash || !lines_match(&current.snap, norm) {
            return None;
        }
        if current.snap.eol != norm.eol || current.snap.bom != norm.bom {
            let snap = Arc::make_mut(&mut current.snap);
            snap.eol = norm.eol;
            snap.bom = norm.bom;
        }
        Some((current.id, current.snap.tag))
    }

    fn parent_map(&self, path: &PathKey, norm: &Normalized) -> (Option<VersionId>, Option<LineMap>) {
        let Some(parent) = self.current(path) else {
            return (None, None);
        };
        let id = parent.id;
        if !parent.snap.text_retained {
            return (Some(id), None);
        }
        let old = parent.snap.lines();
        (Some(id), Some(LineMap::from_lines(&old, &norm.lines)))
    }

    fn allocate_id(&mut self) -> VersionId {
        let id = VersionId(self.next_id);
        self.next_id = self.next_id.wrapping_add(1).max(1);
        id
    }

    fn insert_version(&mut self, path: PathKey, version: Version) {
        self.clock = self.clock.saturating_add(1);
        let clock = self.clock;
        let added = if version.snap.text_retained {
            version.snap.text.len() as u64
        } else {
            0
        };
        let tag = version.snap.tag;
        let id = version.id;
        {
            let hist = self.paths.entry(path).or_insert_with(|| PathHistory::new(clock));
            hist.touched = clock;
            hist.by_tag.insert(tag, id);
            hist.versions.push_back(version);
        }
        self.bytes = self.bytes.saturating_add(added);
    }

    fn outcome_after_insert(&self, path: &PathKey, id: VersionId, tag: Tag) -> RecordOutcome {
        match self.version(path, id) {
            Some(version) if version.snap.text_retained => RecordOutcome::Stored { id, tag },
            Some(version) => RecordOutcome::TagOnly {
                id,
                tag,
                line_count: version.snap.line_count,
            },
            None => RecordOutcome::Untagged,
        }
    }

    fn version_mut(&mut self, path: &PathKey, id: VersionId) -> Result<&mut Version, StoreError> {
        let hist = self.paths.get_mut(path).ok_or(StoreError::UnknownPath)?;
        hist.versions
            .iter_mut()
            .find(|version| version.id == id)
            .ok_or(StoreError::UnknownVersion)
    }

    fn touch(&mut self, path: &PathKey) {
        if !self.paths.contains_key(path) {
            return;
        }
        self.clock = self.clock.saturating_add(1);
        let clock = self.clock;
        if let Some(hist) = self.paths.get_mut(path) {
            hist.touched = clock;
        }
    }

    fn enforce_limits(&mut self) {
        if self.budget.max_paths > 0 {
            while self.paths.len() > self.budget.max_paths {
                let Some(victim) = self.lru(|_| true) else { break };
                self.evict_path(&victim);
            }
        }
        if self.budget.max_versions > 0 {
            let paths: Vec<PathKey> = self.paths.keys().cloned().collect();
            for path in paths {
                while self.version_count(&path) > self.budget.max_versions {
                    self.evict_oldest(&path);
                }
            }
        }
        let mut guard = 0u32;
        while self.bytes > self.budget.max_bytes && guard < 10_000 {
            guard += 1;
            if !self.shed_one() {
                break;
            }
        }
    }

    fn lru(&self, pred: impl Fn(&PathHistory) -> bool) -> Option<PathKey> {
        self.paths
            .iter()
            .filter(|(_, hist)| pred(hist))
            .min_by_key(|(_, hist)| hist.touched)
            .map(|(path, _)| path.clone())
    }

    fn evict_path(&mut self, path: &PathKey) {
        let Some(hist) = self.paths.remove(path) else { return };
        let freed: u64 = hist.versions.iter().map(retained_bytes).sum();
        self.bytes = self.bytes.saturating_sub(freed);
        self.noop.remove(path);
    }

    fn evict_oldest(&mut self, path: &PathKey) {
        let freed = {
            let Some(hist) = self.paths.get_mut(path) else { return };
            let Some(version) = hist.versions.pop_front() else {
                return;
            };
            if hist.by_tag.get(&version.snap.tag) == Some(&version.id) {
                hist.by_tag.remove(&version.snap.tag);
            }
            hist.provenance.insert(
                version.snap.hash64,
                Provenance {
                    hash64: version.snap.hash64,
                    tag: version.snap.tag,
                    salt: version.salt,
                    seen: version.seen.clone(),
                    truncated: version.truncated.clone(),
                    forgotten: version.forgotten,
                    line_count: version.snap.line_count,
                },
            );
            retained_bytes(&version)
        };
        self.bytes = self.bytes.saturating_sub(freed);
    }

    fn shed_one(&mut self) -> bool {
        if let Some(path) = self.lru(|hist| hist.versions.len() > 1) {
            self.evict_oldest(&path);
            return true;
        }
        let Some(path) = self.lru(|hist| {
            hist.versions
                .back()
                .is_some_and(|version| version.snap.text_retained && !version.snap.text.is_empty())
        }) else {
            return false;
        };
        let freed = self.demote_tip(&path);
        freed > 0
    }

    fn demote_tip(&mut self, path: &PathKey) -> u64 {
        let freed = {
            let Some(hist) = self.paths.get_mut(path) else { return 0 };
            let Some(version) = hist.versions.back_mut() else {
                return 0;
            };
            if !version.snap.text_retained || version.snap.text.is_empty() {
                return 0;
            }
            let freed = version.snap.text.len() as u64;
            let snap = Arc::make_mut(&mut version.snap);
            snap.text = Arc::from("");
            snap.line_starts = Arc::from([]);
            snap.text_retained = false;
            freed
        };
        self.bytes = self.bytes.saturating_sub(freed);
        freed
    }
}

fn retained_bytes(version: &Version) -> u64 {
    if version.snap.text_retained {
        version.snap.text.len() as u64
    } else {
        0
    }
}

fn lines_match(snap: &Snapshot, norm: &Normalized) -> bool {
    if !snap.text_retained {
        return true;
    }
    snap.final_newline == norm.final_newline
        && snap.line_count == norm.line_count()
        && (0..snap.line_count).all(|index| snap.line(index + 1) == Some(norm.lines[index as usize].as_str()))
}

fn build_snapshot(path: PathKey, norm: &Normalized, minted: &Minted, retain: bool) -> Arc<Snapshot> {
    let (text, line_starts, text_retained) = if retain {
        let (joined, starts) = join_lf(norm);
        (Arc::<str>::from(joined), Arc::<[u32]>::from(starts), true)
    } else {
        (Arc::from(""), Arc::from([]), false)
    };
    Arc::new(Snapshot {
        path,
        text,
        line_starts,
        tag: minted.tag,
        hash64: minted.hash64,
        eol: norm.eol,
        bom: norm.bom,
        final_newline: norm.final_newline,
        line_count: norm.line_count(),
        text_retained,
    })
}

fn join_lf(norm: &Normalized) -> (String, Vec<u32>) {
    let mut text = String::new();
    let mut starts = Vec::with_capacity(norm.lines.len());
    for (index, line) in norm.lines.iter().enumerate() {
        if index > 0 {
            text.push('\n');
        }
        starts.push(u32::try_from(text.len()).unwrap_or(u32::MAX));
        text.push_str(line);
    }
    if norm.final_newline && !norm.lines.is_empty() {
        text.push('\n');
    }
    (text, starts)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AnchorLoc, RemapFail, ResolveError};

    fn path(name: &str) -> PathKey {
        PathKey(name.to_owned())
    }

    fn rec(store: &mut Store, name: &str, text: &str) -> RecordOutcome {
        store
            .record_bytes(path(name), text.as_bytes(), Origin::External)
            .unwrap()
    }

    fn tag_of(outcome: &RecordOutcome) -> Tag {
        match outcome {
            RecordOutcome::Stored { tag, .. }
            | RecordOutcome::Unchanged { tag, .. }
            | RecordOutcome::TagOnly { tag, .. } => *tag,
            RecordOutcome::Untagged => panic!("untagged"),
        }
    }

    #[test]
    fn same_text_keeps_the_tag_and_trailing_space_does_not_change_it() {
        let mut store = Store::default();
        let first = rec(&mut store, "a.rs", "fn a() {\n}\n");
        let again = rec(&mut store, "a.rs", "fn a() {\n}\n");
        assert!(matches!(again, RecordOutcome::Unchanged { .. }));
        assert_eq!(tag_of(&first), tag_of(&again));
        assert_eq!(store.version_count(&path("a.rs")), 1);

        let spaced = rec(&mut store, "a.rs", "fn a() {\n} \n");
        assert!(matches!(spaced, RecordOutcome::Stored { .. }));
        assert_eq!(tag_of(&first), tag_of(&spaced));
        assert_eq!(store.version_count(&path("a.rs")), 2);
        let current = store.current(&path("a.rs")).unwrap();
        assert_eq!(current.snap.line(2), Some("} "));
        assert_eq!(current.salt, 0);
    }

    #[test]
    fn crlf_and_bom_refresh_metadata_without_a_new_version() {
        let mut store = Store::default();
        rec(&mut store, "a.rs", "a\nb\n");
        let again = store
            .record_bytes(path("a.rs"), b"\xEF\xBB\xBFa\r\nb\r\n", Origin::Read { turn: 3 })
            .unwrap();
        assert!(matches!(again, RecordOutcome::Unchanged { .. }));
        let snap = &store.current(&path("a.rs")).unwrap().snap;
        assert!(snap.bom);
        assert_eq!(snap.eol, Eol::Crlf);
        assert_eq!(snap.lines(), vec!["a", "b"]);
    }

    #[test]
    fn chain_remaps_only_unchanged_lines() {
        let mut store = Store::default();
        let v1 = rec(&mut store, "a.rs", "a\nb\nc\n");
        rec(&mut store, "a.rs", "a\nX\nc\n");
        rec(&mut store, "a.rs", "a\nX\nc\nz\n");
        let tag = tag_of(&v1);
        let map_line = store
            .resolve_anchor(&path("a.rs"), tag, AnchorLoc::Range { start: 3, end: 3 })
            .unwrap();
        assert_eq!(map_line.line, 3);
        let err = store
            .resolve_anchor(&path("a.rs"), tag, AnchorLoc::Range { start: 2, end: 2 })
            .unwrap_err();
        assert_eq!(err, ResolveError::Remap(RemapFail::Unmapped { line: 2 }));
        let gap = store
            .resolve_anchor(&path("a.rs"), tag, AnchorLoc::Gap { after: 3 })
            .unwrap_err();
        assert_eq!(gap, ResolveError::Remap(RemapFail::GapMoved { after: 3 }));
        let between = store.line_map_between(
            &path("a.rs"),
            store.versions(&path("a.rs")).next().unwrap().id,
            store.current(&path("a.rs")).unwrap().id,
        );
        let between = between.unwrap();
        assert!(between.maps_equal_lines(&["a", "b", "c"], &["a", "X", "c", "z"]));
    }

    #[test]
    fn version_cap_keeps_provenance_for_the_evicted_hash() {
        let mut store = Store::new(Budget {
            max_versions: 4,
            ..Budget::default()
        });
        let mut first_hash = 0;
        let mut first_tag = Tag(0);
        for i in 0..6 {
            let outcome = rec(&mut store, "a.rs", &format!("v{i}\n"));
            if i == 0 {
                first_tag = tag_of(&outcome);
                first_hash = store.current(&path("a.rs")).unwrap().snap.hash64;
            }
        }
        assert_eq!(store.version_count(&path("a.rs")), 4);
        assert!(store.version_by_tag(&path("a.rs"), first_tag).is_none());
        let prov = store.provenance(&path("a.rs"), first_hash).unwrap();
        assert_eq!(prov.tag, first_tag);
        assert_eq!(prov.line_count, 1);
        assert_eq!(store.paths_for_tag(first_tag), vec![&path("a.rs")]);
        assert_eq!(
            store.resolve_anchor(&path("a.rs"), first_tag, AnchorLoc::Gap { after: 0 }),
            Err(ResolveError::Store(StoreError::NotRetained))
        );
    }

    #[test]
    fn exact_map_and_visibility_follow_a_rename() {
        let mut store = Store::default();
        let a = path("a");
        let b = path("b");
        rec(&mut store, "a", "same\nsame\n");
        let base = store.current(&a).unwrap().id;
        store.mark_displayed(&a, base, &[(2, 2)], &[1]).unwrap();
        assert!(!store.current(&a).unwrap().line_visible(1));
        let tag = store.current(&a).unwrap().snap.tag;
        let norm = Normalized::from_text("same\n");
        store.record_normalized_with_map(
            a.clone(),
            &norm,
            Origin::External,
            5,
            Some((base, LineMap::from_line_mapping(&[0, 1]))),
        );
        store.rename_path(&a, b.clone());
        let tip = store.current(&b).unwrap();
        assert_eq!(tip.snap.path, b);
        assert_eq!(
            store.line_map_between(&b, base, tip.id).unwrap(),
            LineMap::from_line_mapping(&[0, 1])
        );
        assert_eq!(store.paths_for_tag(tag), vec![&b]);
        assert!(store.version(&b, base).unwrap().line_visible(2));
        store.remove_path(&b);
        assert!(store.paths_for_tag(tag).is_empty());
        assert_eq!(store.bytes_used(), 0);
    }

    #[test]
    fn lru_drops_the_cold_path() {
        let mut store = Store::new(Budget {
            max_paths: 2,
            ..Budget::default()
        });
        rec(&mut store, "a", "a\n");
        rec(&mut store, "b", "b\n");
        rec(&mut store, "a", "a\n");
        rec(&mut store, "c", "c\n");
        assert!(store.current(&path("a")).is_some());
        assert!(store.current(&path("b")).is_none());
        assert!(store.current(&path("c")).is_some());
        assert_eq!(store.path_count(), 2);
    }

    #[test]
    fn byte_budget_drops_old_text_before_the_tip() {
        // "ab\n" and "cd\n" are 3 bytes each. The second insert exceeds the budget, so the
        // older snapshot is evicted and the tip, which fits on its own, stays retained.
        let mut store = Store::new(Budget {
            max_bytes: 3,
            ..Budget::default()
        });
        rec(&mut store, "a.rs", "ab\n");
        rec(&mut store, "a.rs", "cd\n");
        assert!(store.bytes_used() <= 3);
        assert_eq!(store.version_count(&path("a.rs")), 1);
        assert!(store.current(&path("a.rs")).unwrap().snap.text_retained);
        assert_eq!(store.current(&path("a.rs")).unwrap().snap.line(1), Some("cd"));
    }

    #[test]
    fn oversized_files_skip_text_or_the_tag() {
        let mut store = Store::new(Budget {
            retain_text_max: 4,
            tag_max: 8,
            ..Budget::default()
        });
        let tag_only = rec(&mut store, "a.rs", "hello\n");
        assert!(matches!(tag_only, RecordOutcome::TagOnly { line_count: 1, .. }));
        assert!(!store.current(&path("a.rs")).unwrap().snap.text_retained);
        let none = rec(&mut store, "b.rs", "0123456789");
        assert_eq!(none, RecordOutcome::Untagged);
        assert!(store.current(&path("b.rs")).is_none());
    }

    #[test]
    fn seen_lines_go_dark_when_forgotten_and_the_next_mark_replaces_them() {
        let mut store = Store::default();
        let outcome = rec(&mut store, "a.rs", "a\nb\nc\n");
        let RecordOutcome::Stored { id, .. } = outcome else {
            panic!("stored")
        };
        store.mark_seen(&path("a.rs"), id, &[(1, 3)]).unwrap();
        assert!(store.version(&path("a.rs"), id).unwrap().line_visible(2));
        store.forget(&path("a.rs"), id).unwrap();
        assert!(!store.version(&path("a.rs"), id).unwrap().line_visible(2));
        assert!(store.version(&path("a.rs"), id).unwrap().seen.contains(2));
        store.mark_seen(&path("a.rs"), id, &[(3, 3)]).unwrap();
        let version = store.version(&path("a.rs"), id).unwrap();
        assert!(!version.forgotten);
        assert!(!version.line_visible(2));
        assert!(version.line_visible(3));
    }

    #[test]
    fn noop_guard_rejects_the_third_identical_payload() {
        let mut store = Store::default();
        let key = path("a.rs");
        rec(&mut store, "a.rs", "a\n");
        assert_eq!(store.note_noop(&key, 7), NoopVerdict::Diagnostic { count: 1 });
        assert_eq!(store.note_noop(&key, 7), NoopVerdict::Diagnostic { count: 2 });
        assert_eq!(store.note_noop(&key, 7), NoopVerdict::Reject { count: 3 });
        assert_eq!(store.note_noop(&key, 8), NoopVerdict::Diagnostic { count: 1 });
        store.note_noop(&key, 8);
        store.note_edit(&key);
        assert_eq!(store.note_noop(&key, 8), NoopVerdict::Diagnostic { count: 1 });
    }

    #[test]
    fn named_registers_roundtrip_and_reject_bad_names() {
        let mut store = Store::default();
        store.set_register("fn", vec!["pub fn a() {}".into()]).unwrap();
        assert_eq!(store.register("fn"), Some(["pub fn a() {}".to_owned()].as_slice()));
        assert!(store.set_register("a/b", vec![]).is_err());
        assert!(store.remove_register("fn").is_some());
        assert!(store.register("fn").is_none());
    }

    #[test]
    fn invalid_utf8_is_binary() {
        let mut store = Store::default();
        let err = store
            .record_bytes(path("a.bin"), b"a\xff", Origin::External)
            .unwrap_err();
        assert_eq!(err.valid_up_to, 1);
    }

    #[test]
    fn unknown_tag_and_call_origins_are_distinct() {
        let mut store = Store::default();
        rec(&mut store, "a.rs", "a\n");
        let err = store
            .resolve_anchor(&path("a.rs"), Tag(0xFFFF), AnchorLoc::Block { line: 1 })
            .unwrap_err();
        assert_eq!(err, ResolveError::Store(StoreError::UnknownTag));
        let _ = Origin::OwnEdit { call: CallId(1) };
        let _ = Origin::Lsp { call: CallId(2) };
    }
}
