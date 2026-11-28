//! Inclusive interval set of 1-based line numbers that were shown to the model.

/// Non-overlapping, sorted, coalesced inclusive ranges.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeenSet {
    runs: Vec<(u32, u32)>,
}

impl SeenSet {
    pub fn new() -> Self {
        Self { runs: Vec::new() }
    }

    pub fn clear(&mut self) {
        self.runs.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }

    pub fn ranges(&self) -> &[(u32, u32)] {
        &self.runs
    }

    /// Insert an inclusive 1-based range. Zero or an empty span is ignored. Adjacent ranges merge.
    pub fn insert_range(&mut self, start: u32, end: u32) {
        if start == 0 || end == 0 {
            return;
        }
        let (mut start, mut end) = if start <= end { (start, end) } else { (end, start) };
        let i = self.runs.partition_point(|run| run.1.saturating_add(1) < start);
        let mut j = i;
        while j < self.runs.len() && self.runs[j].0 <= end.saturating_add(1) {
            start = start.min(self.runs[j].0);
            end = end.max(self.runs[j].1);
            j += 1;
        }
        self.runs.splice(i..j, std::iter::once((start, end)));
    }

    pub fn insert_line(&mut self, line: u32) {
        self.insert_range(line, line);
    }

    pub fn contains(&self, line: u32) -> bool {
        if line == 0 {
            return false;
        }
        let i = self.runs.partition_point(|run| run.1 < line);
        self.runs.get(i).is_some_and(|run| run.0 <= line)
    }

    pub fn contains_range(&self, start: u32, end: u32) -> bool {
        start > 0 && end >= start && self.missing_within(start, end).is_empty()
    }

    /// Inclusive sub-ranges of `start..=end` that are not in the set.
    pub fn missing_within(&self, start: u32, end: u32) -> Vec<(u32, u32)> {
        if start == 0 || end < start {
            return Vec::new();
        }
        let mut missing = Vec::new();
        let mut cursor = start;
        for &(run_start, run_end) in &self.runs {
            if run_end < cursor {
                continue;
            }
            if run_start > end {
                break;
            }
            if run_start > cursor {
                missing.push((cursor, run_start - 1));
            }
            cursor = run_end.saturating_add(1);
            if cursor > end {
                return missing;
            }
        }
        if cursor <= end {
            missing.push((cursor, end));
        }
        missing
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_overlaps_and_adjacent_runs() {
        let mut seen = SeenSet::new();
        seen.insert_range(5, 7);
        seen.insert_range(1, 3);
        seen.insert_range(4, 4);
        seen.insert_range(10, 10);
        seen.insert_range(9, 11);
        assert_eq!(seen.ranges(), &[(1, 7), (9, 11)]);
        assert!(seen.contains(1));
        assert!(seen.contains(7));
        assert!(!seen.contains(8));
        assert!(seen.contains_range(2, 6));
        assert!(!seen.contains_range(7, 9));
        assert_eq!(seen.missing_within(6, 10), vec![(8, 8)]);
    }

    #[test]
    fn ignores_zero_and_swaps_inverted_ends() {
        let mut seen = SeenSet::new();
        seen.insert_range(0, 4);
        seen.insert_range(6, 2);
        assert_eq!(seen.ranges(), &[(2, 6)]);
        assert!(!seen.contains(0));
    }
}
