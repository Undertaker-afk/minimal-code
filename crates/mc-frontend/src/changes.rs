//! UI-only file changes. Paths and before/after hunks can later come from
//! edit results and retained store snapshots; no backend is connected here.

use gpui_kit::component::diff::{DiffFile, DiffLinePosition, DiffParseOptions, DiffSide};

const MAX_PATCH_LINES: usize = 400;
const MAX_PATCH_BYTES: usize = 48_000;

pub struct ChangedFile {
    pub preview: DiffFile,
    pub changed_lines: Vec<DiffLinePosition>,
    /// Totals cover the complete patch, including rows omitted from the preview.
    pub added: usize,
    pub removed: usize,
    pub truncated: bool,
}

impl ChangedFile {
    /// One file's unified patch, with the original and modified paths and hunks.
    /// This keeps the existing component's file status vocabulary (including
    /// creation, removal and rename) rather than inventing edit-engine events.
    pub fn from_patch(patch: &str) -> Result<Self, String> {
        let mut added = 0;
        let mut removed = 0;
        for row in patch.lines().skip_while(|row| !row.starts_with("@@")) {
            added += usize::from(row.starts_with('+'));
            removed += usize::from(row.starts_with('-'));
        }
        let shown = bounded_patch(patch);
        let truncated = shown.len() < patch.len();
        let mut files = DiffFile::parse_with(shown, DiffParseOptions::new().truncated_hunks(truncated))
            .map_err(|error| error.to_string())?;
        if files.len() != 1 {
            return Err("Expected one file per change preview.".into());
        }
        // Callers supply one file, so its header is retained even when every
        // source row is too large to display.
        let preview = files.remove(0);
        let changed_lines = changed_lines(shown, &preview);
        Ok(Self {
            preview,
            changed_lines,
            added,
            removed,
            truncated,
        })
    }
}

/// Read the line positions from the same bounded, validated patch as the preview.
fn changed_lines(patch: &str, preview: &DiffFile) -> Vec<DiffLinePosition> {
    let mut positions = Vec::new();
    let mut source_lines = None;
    for row in patch.lines() {
        if let Some(header) = row.strip_prefix("@@ ") {
            let mut ranges = header.split_whitespace();
            let start = |range: &str| range.get(1..)?.split(',').next()?.parse::<usize>().ok();
            source_lines = ranges.next().and_then(start).zip(ranges.next().and_then(start));
            continue;
        }
        let Some((original, modified)) = &mut source_lines else {
            continue;
        };
        let (side, line) = match row.as_bytes().first() {
            Some(b'-') => (DiffSide::Original, original),
            Some(b'+') => (DiffSide::Modified, modified),
            Some(b' ') | None => {
                *original += 1;
                *modified += 1;
                continue;
            }
            _ => continue,
        };
        positions.push(DiffLinePosition::new(preview.path().clone(), side, *line));
        *line += 1;
    }
    positions
}

/// Stop at complete lines, so the component never receives a partial UTF-8
/// character, hunk header or source row. Even one enormous row is bounded.
fn bounded_patch(patch: &str) -> &str {
    let mut end = 0;
    for row in patch.split_inclusive('\n').take(MAX_PATCH_LINES) {
        if end + row.len() > MAX_PATCH_BYTES {
            break;
        }
        end += row.len();
    }
    &patch[..end]
}

#[cfg(test)]
mod tests {
    use super::{ChangedFile, DiffSide, MAX_PATCH_BYTES, MAX_PATCH_LINES, bounded_patch};

    #[test]
    fn highlight_positions_follow_hunk_line_numbers_and_skip_context() {
        let patch =
            "--- a/file.rs\n+++ b/file.rs\n@@ -5,2 +7,2 @@\n context\n-old\n+new\n@@ -20 +30 @@\n-prev\n+next\n";
        let file = ChangedFile::from_patch(patch).unwrap();
        assert_eq!(
            file.changed_lines
                .iter()
                .map(|line| (line.side(), line.line()))
                .collect::<Vec<_>>(),
            [
                (DiffSide::Original, 6),
                (DiffSide::Modified, 8),
                (DiffSide::Original, 20),
                (DiffSide::Modified, 30)
            ],
        );
    }

    #[test]
    fn bounds_valid_hunks_without_changing_full_counts_or_cutting_unicode() {
        let small = "--- a/src/parser.rs\n+++ b/src/parser.rs\n@@ -1,2 +1,2 @@\n-old\n+new\n context\n";
        let file = ChangedFile::from_patch(small).unwrap();
        assert_eq!(file.preview.path().as_ref(), "src/parser.rs");
        assert_eq!((file.added, file.removed), (1, 1));
        assert!(!file.truncated);
        assert_eq!(bounded_patch(small), small);

        let rows = MAX_PATCH_LINES * 2;
        let large = format!(
            "--- /dev/null\n+++ b/tests/commands.rs\n@@ -0,0 +1,{rows} @@\n{}",
            "+test\n".repeat(rows)
        );
        let file = ChangedFile::from_patch(&large).unwrap();
        assert_eq!((file.added, file.removed), (rows, 0));
        assert!(file.truncated);
        assert!(file.preview.is_truncated());
        assert!(bounded_patch(&large).lines().count() <= MAX_PATCH_LINES);

        let huge_row = format!("{small}@@ -9,0 +9,1 @@\n+{}\n", "é".repeat(MAX_PATCH_BYTES));
        let shown = bounded_patch(&huge_row);
        assert!(shown.len() <= MAX_PATCH_BYTES);
        assert!(shown.ends_with("@@ -9,0 +9,1 @@\n"));
        let file = ChangedFile::from_patch(&huge_row).unwrap();
        assert_eq!(file.added, 2);
        assert!(file.truncated);

        assert!(ChangedFile::from_patch("").is_err());
        // Loading the mock data must remain valid, and complete previews must
        // agree with the library's counts rather than counting file headers.
        let chats = crate::mock::chats();
        let files = &chats.active().unwrap().changes;
        assert_eq!(files.len(), 2);
        for file in files {
            assert!(!file.truncated);
            assert_eq!(file.changed_lines.len(), file.added + file.removed);
            assert_eq!(
                (file.added, file.removed),
                (file.preview.additions(), file.preview.deletions())
            );
        }
    }
}
