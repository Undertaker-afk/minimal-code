//! Run-length maps of lines a diff left unchanged, plus the §8.4 remap checks.
//!
//! Line numbers are 1-based. A mapped line is a line the histogram diff aligned as equal, so
//! its text matches on both sides. Slider post-processing is not applied: an equal line inside
//! an ambiguous hunk may stay unmapped, which rejects a remap instead of aiming it at new text.

use imara_diff::{Algorithm, Diff, InternedInput};

/// `(old_start, new_start, len)`, 1-based, of lines whose text did not change.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineMap {
    runs: Vec<(u32, u32, u32)>,
}

/// Where an edit anchor sits in the tagged file.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AnchorLoc {
    /// Inclusive range. Every line must map, and the images must be contiguous.
    Range { start: u32, end: u32 },
    /// Gap after `after`. Zero is the gap before the first line.
    Gap { after: u32 },
    /// Block opener. Only the opener line is checked here.
    ///
    /// Whether the tree-sitter node in the current file still starts on the image is the edit
    /// engine's job.
    Block { line: u32 },
}

/// Anchor after a successful remap, in the current file's numbering.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct MappedLoc {
    /// First mapped line, or `0` when a gap is at the start of the file.
    pub line: u32,
    /// Inclusive end. For a gap this equals `line` (the line before the gap).
    pub end: u32,
    pub kind: MappedKind,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum MappedKind {
    Range,
    Gap,
    Block,
}

/// Why an anchor could not be moved onto the current file.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RemapFail {
    OutOfRange {
        line: u32,
        len: u32,
    },
    Inverted,
    /// `line` is inside the file but the diff did not keep it.
    Unmapped {
        line: u32,
    },
    NotContiguous {
        start: u32,
        end: u32,
    },
    /// Something was inserted into the gap, or the neighbour across it changed.
    GapMoved {
        after: u32,
    },
}

impl LineMap {
    /// Build an exact old-to-new map. `0` marks a removed or replaced old line.
    pub fn from_line_mapping(mapping: &[u32]) -> Self {
        let mut runs = Vec::new();
        let mut index = 0usize;
        while index < mapping.len() {
            if mapping[index] == 0 {
                index += 1;
                continue;
            }
            let start = index;
            let new_start = mapping[index];
            index += 1;
            while index < mapping.len() && mapping[index] == new_start.saturating_add((index - start) as u32) {
                index += 1;
            }
            push_run(&mut runs, start as u32 + 1, new_start, (index - start) as u32);
        }
        Self { runs }
    }

    pub fn identity(line_count: u32) -> Self {
        let mut runs = Vec::new();
        push_run(&mut runs, 1, 1, line_count);
        Self { runs }
    }

    /// Unchanged-line map from a histogram line diff.
    ///
    /// Tokens are whole lines without their newline, so a trailing-whitespace change unmaps
    /// that line even when the file tag (which strips it) stays the same.
    pub fn from_lines<A: AsRef<str>, B: AsRef<str>>(old: &[A], new: &[B]) -> Self {
        let mut input: InternedInput<&str> = InternedInput::default();
        input.update_before(old.iter().map(|line| line.as_ref()));
        input.update_after(new.iter().map(|line| line.as_ref()));
        // No slider post-process: unchanged tokens are exactly the equal lines the algorithm kept.
        let diff = Diff::compute(Algorithm::Histogram, &input);
        runs_from_hunks(&diff, old.len() as u32, new.len() as u32)
    }

    pub fn runs(&self) -> &[(u32, u32, u32)] {
        &self.runs
    }

    pub fn map_line(&self, old_line: u32) -> Option<u32> {
        if old_line == 0 {
            return None;
        }
        let idx = self.runs.partition_point(|run| run.0.saturating_add(run.2) <= old_line);
        let (start, new_start, len) = self.runs.get(idx).copied()?;
        if old_line >= start && old_line < start.saturating_add(len) {
            Some(new_start + (old_line - start))
        } else {
            None
        }
    }

    /// `self` maps old → mid, `next` maps mid → new. Lines that break on either step drop out.
    pub fn compose(&self, next: &LineMap) -> LineMap {
        let mut runs = Vec::new();
        for &(old_start, mid_start, len) in &self.runs {
            let mut offset = 0u32;
            while offset < len {
                let mid_line = mid_start + offset;
                if let Some(dst) = next.map_line(mid_line) {
                    let mut run_len = 1u32;
                    while offset + run_len < len {
                        match next.map_line(mid_line + run_len) {
                            Some(mapped) if mapped == dst + run_len => run_len += 1,
                            _ => break,
                        }
                    }
                    push_run(&mut runs, old_start + offset, dst, run_len);
                    offset += run_len;
                } else {
                    offset += 1;
                }
            }
        }
        LineMap { runs }
    }

    /// §8.4 numeric checks. `old_len` / `new_len` are the line counts of the two files.
    pub fn check_anchor(&self, loc: AnchorLoc, old_len: u32, new_len: u32) -> Result<MappedLoc, RemapFail> {
        match loc {
            AnchorLoc::Range { start, end } => self.check_range(start, end, old_len, new_len),
            AnchorLoc::Gap { after } => self.check_gap(after, old_len, new_len),
            AnchorLoc::Block { line } => {
                self.require_in_file(line, old_len)?;
                let mapped = self.image(line, new_len)?;
                Ok(MappedLoc {
                    line: mapped,
                    end: mapped,
                    kind: MappedKind::Block,
                })
            }
        }
    }

    /// Every mapped line points at the same text. An out-of-range image fails the check.
    pub fn maps_equal_lines<S: AsRef<str>>(&self, old: &[S], new: &[S]) -> bool {
        for &(start, new_start, len) in &self.runs {
            if start == 0 || new_start == 0 || len == 0 {
                return false;
            }
            let old_last = (start as usize) + (len as usize) - 1;
            let new_last = (new_start as usize) + (len as usize) - 1;
            if old_last > old.len() || new_last > new.len() {
                return false;
            }
            for offset in 0..len as usize {
                let old_line = old[(start as usize) - 1 + offset].as_ref();
                let new_line = new[(new_start as usize) - 1 + offset].as_ref();
                if old_line != new_line {
                    return false;
                }
            }
        }
        for (idx, line) in old.iter().enumerate() {
            let Some(mapped) = self.map_line((idx as u32) + 1) else {
                continue;
            };
            let Some(other) = new.get((mapped as usize).wrapping_sub(1)) else {
                return false;
            };
            if line.as_ref() != other.as_ref() {
                return false;
            }
        }
        true
    }

    fn check_range(&self, start: u32, end: u32, old_len: u32, new_len: u32) -> Result<MappedLoc, RemapFail> {
        if start == 0 || end == 0 {
            return Err(RemapFail::OutOfRange {
                line: start.max(end),
                len: old_len,
            });
        }
        if start > end {
            return Err(RemapFail::Inverted);
        }
        if start > old_len {
            return Err(RemapFail::OutOfRange {
                line: start,
                len: old_len,
            });
        }
        if end > old_len {
            return Err(RemapFail::OutOfRange {
                line: end,
                len: old_len,
            });
        }
        let first = self.image(start, new_len)?;
        let mut prev = first;
        let mut line = start + 1;
        while line <= end {
            let img = self.image(line, new_len)?;
            if img != prev + 1 {
                return Err(RemapFail::NotContiguous { start, end });
            }
            prev = img;
            line += 1;
        }
        Ok(MappedLoc {
            line: first,
            end: prev,
            kind: MappedKind::Range,
        })
    }

    fn check_gap(&self, after: u32, old_len: u32, new_len: u32) -> Result<MappedLoc, RemapFail> {
        if after > old_len {
            return Err(RemapFail::OutOfRange {
                line: after,
                len: old_len,
            });
        }
        if old_len == 0 {
            return if new_len == 0 {
                Ok(MappedLoc {
                    line: 0,
                    end: 0,
                    kind: MappedKind::Gap,
                })
            } else {
                Err(RemapFail::GapMoved { after: 0 })
            };
        }
        if after == 0 {
            let img = self.image(1, new_len)?;
            if img != 1 {
                return Err(RemapFail::GapMoved { after: 0 });
            }
            return Ok(MappedLoc {
                line: 0,
                end: 0,
                kind: MappedKind::Gap,
            });
        }
        let left = self.image(after, new_len)?;
        if after == old_len {
            if left != new_len {
                return Err(RemapFail::GapMoved { after });
            }
            return Ok(MappedLoc {
                line: left,
                end: left,
                kind: MappedKind::Gap,
            });
        }
        let right = self.image(after + 1, new_len)?;
        if right != left + 1 {
            return Err(RemapFail::GapMoved { after });
        }
        Ok(MappedLoc {
            line: left,
            end: left,
            kind: MappedKind::Gap,
        })
    }

    fn require_in_file(&self, line: u32, len: u32) -> Result<(), RemapFail> {
        if line == 0 || line > len {
            Err(RemapFail::OutOfRange { line, len })
        } else {
            Ok(())
        }
    }

    fn image(&self, line: u32, new_len: u32) -> Result<u32, RemapFail> {
        match self.map_line(line) {
            Some(img) if img >= 1 && img <= new_len => Ok(img),
            _ => Err(RemapFail::Unmapped { line }),
        }
    }
}

fn runs_from_hunks(diff: &Diff, old_len: u32, new_len: u32) -> LineMap {
    let mut runs = Vec::new();
    let mut old_i = 0u32;
    let mut new_i = 0u32;
    for hunk in diff.hunks() {
        if hunk.before.start == u32::MAX {
            continue;
        }
        let gap = hunk.before.start.saturating_sub(old_i);
        if gap > 0 && hunk.after.start.saturating_sub(new_i) >= gap {
            push_run(&mut runs, old_i + 1, new_i + 1, gap);
        }
        old_i = hunk.before.end;
        new_i = hunk.after.end;
    }
    if old_i < old_len && new_i < new_len {
        let tail = (old_len - old_i).min(new_len - new_i);
        push_run(&mut runs, old_i + 1, new_i + 1, tail);
    }
    LineMap { runs }
}

fn push_run(runs: &mut Vec<(u32, u32, u32)>, old_start: u32, new_start: u32, len: u32) {
    if len == 0 || old_start == 0 || new_start == 0 {
        return;
    }
    if let Some(last) = runs.last_mut()
        && last.0.saturating_add(last.2) == old_start
        && last.1.saturating_add(last.2) == new_start
    {
        last.2 = last.2.saturating_add(len);
        return;
    }
    runs.push((old_start, new_start, len));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(src: &str) -> Vec<&str> {
        if src.is_empty() {
            Vec::new()
        } else {
            src.split('\n').collect()
        }
    }

    #[test]
    fn identity_and_edits() {
        let old = lines("a\nb\nc");
        let same = LineMap::from_lines(&old, &old);
        assert_eq!(same.runs(), &[(1, 1, 3)]);
        assert!(same.maps_equal_lines(&old, &old));

        let replaced = lines("a\nX\nc");
        let map = LineMap::from_lines(&old, &replaced);
        assert_eq!(map.map_line(1), Some(1));
        assert_eq!(map.map_line(2), None);
        assert_eq!(map.map_line(3), Some(3));
        assert!(map.maps_equal_lines(&old, &replaced));

        let inserted = lines("a\nX\nb\nc");
        let map = LineMap::from_lines(&old, &inserted);
        assert_eq!(map.map_line(1), Some(1));
        assert_eq!(map.map_line(2), Some(3));
        assert_eq!(map.map_line(3), Some(4));
        let gap = map.check_anchor(AnchorLoc::Gap { after: 1 }, 3, 4).unwrap_err();
        assert_eq!(gap, RemapFail::GapMoved { after: 1 });
        let kept = map.check_anchor(AnchorLoc::Range { start: 2, end: 3 }, 3, 4).unwrap();
        assert_eq!(kept.line, 3);
        assert_eq!(kept.end, 4);
    }

    #[test]
    fn deletion_and_eof_gap() {
        let old = lines("a\nb\nc");
        let new = lines("a\nc");
        let map = LineMap::from_lines(&old, &new);
        assert_eq!(map.map_line(2), None);
        assert_eq!(map.map_line(3), Some(2));
        assert!(map.check_anchor(AnchorLoc::Range { start: 1, end: 3 }, 3, 2).is_err());
        let eof = map.check_anchor(AnchorLoc::Gap { after: 3 }, 3, 2).unwrap();
        assert_eq!(eof.line, 2);
        let grown = lines("a\nc\nz");
        let grown_map = LineMap::from_lines(&old, &grown);
        assert_eq!(
            grown_map.check_anchor(AnchorLoc::Gap { after: 3 }, 3, 3).unwrap_err(),
            RemapFail::GapMoved { after: 3 }
        );
    }

    #[test]
    fn compose_matches_stepwise_mapping() {
        let a = lines("a\nb\nc");
        let b = lines("a\nX\nc");
        let c = lines("a\nX\nc\nz");
        let ab = LineMap::from_lines(&a, &b);
        let bc = LineMap::from_lines(&b, &c);
        let ac = ab.compose(&bc);
        assert_eq!(ac.map_line(1), Some(1));
        assert_eq!(ac.map_line(2), None);
        assert_eq!(ac.map_line(3), Some(3));
        assert!(ac.maps_equal_lines(&a, &c));
        assert_eq!(ac.check_anchor(AnchorLoc::Block { line: 3 }, 3, 4).unwrap().line, 3);
    }

    #[test]
    fn empty_files_and_out_of_range() {
        let map = LineMap::from_lines::<&str, &str>(&[], &[]);
        assert!(map.map_line(1).is_none());
        assert!(map.check_anchor(AnchorLoc::Gap { after: 0 }, 0, 0).is_ok());
        let id = LineMap::identity(2);
        assert_eq!(
            id.check_anchor(AnchorLoc::Range { start: 1, end: 3 }, 2, 2)
                .unwrap_err(),
            RemapFail::OutOfRange { line: 3, len: 2 }
        );
        assert_eq!(
            id.check_anchor(AnchorLoc::Range { start: 2, end: 1 }, 2, 2)
                .unwrap_err(),
            RemapFail::Inverted
        );
    }
}

#[cfg(test)]
mod proptests {
    use super::*;
    use proptest::prelude::*;

    fn line_list() -> impl Strategy<Value = Vec<String>> {
        prop::collection::vec("[a-c]{0,4}", 0..24)
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 80, ..ProptestConfig::default() })]

        #[test]
        fn remapped_line_keeps_its_text(old in line_list(), new in line_list()) {
            let map = LineMap::from_lines(&old, &new);
            prop_assert!(map.maps_equal_lines(&old, &new));
        }

        #[test]
        fn a_passing_range_is_contiguous_equal_text(
            old in line_list(),
            new in line_list(),
            start in 1u32..12,
            len in 0u32..8,
        ) {
            let map = LineMap::from_lines(&old, &new);
            let end = start.saturating_add(len);
            if let Ok(mapped) = map.check_anchor(
                AnchorLoc::Range { start, end },
                old.len() as u32,
                new.len() as u32,
            ) {
                let span = end - start;
                prop_assert_eq!(mapped.end - mapped.line, span);
                for offset in 0..=span {
                    let left = &old[(start + offset - 1) as usize];
                    let right = &new[(mapped.line + offset - 1) as usize];
                    prop_assert_eq!(left, right);
                }
            }
        }

        #[test]
        fn composition_never_joins_different_text(a in line_list(), b in line_list(), c in line_list()) {
            let ab = LineMap::from_lines(&a, &b);
            let bc = LineMap::from_lines(&b, &c);
            let ac = ab.compose(&bc);
            prop_assert!(ac.maps_equal_lines(&a, &c));
            for i in 1..=a.len() as u32 {
                let stepped = ab.map_line(i).and_then(|mid| bc.map_line(mid));
                prop_assert_eq!(ac.map_line(i), stepped);
            }
        }
    }
}
