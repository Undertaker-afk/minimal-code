//! The backend's uncommitted changes as diff previews: one per file, with
//! bounded hunks, full line counts and the changed words of paired lines.

use std::ops::Range;

use gpui_kit::component::diff::{DiffFile, DiffLinePosition, DiffParseOptions, DiffSide};
use mc_runtime::{FileSnapshot, UncommittedChange};
use similar::{ChangeTag, TextDiff};

const MAX_PATCH_LINES: usize = 400;
const MAX_PATCH_BYTES: usize = 48_000;
/// Longer lines, in bytes, and pairs sharing less than this are not compared
/// word by word: marking nearly everything says nothing.
const MAX_WORD_DIFF_BYTES: usize = 1000;
const MIN_WORD_SIMILARITY: f32 = 0.3;

pub struct ChangedFile {
    pub preview: DiffFile,
    pub changed_lines: Vec<DiffLinePosition>,
    /// Changed words within paired lines, as byte ranges of the line.
    pub changed_words: Vec<(DiffLinePosition, Range<usize>)>,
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
        let (changed_lines, changed_words) = changed_lines(shown, &preview);
        Ok(Self {
            preview,
            changed_lines,
            changed_words,
            added,
            removed,
            truncated,
        })
    }
}

/// The backend's change list, one entry per call, as one preview per file.
/// Several edits of a file show as one diff from before the first to after
/// the last. A file whose diff cannot be shown is left out.
pub fn from_backend(changes: &[UncommittedChange]) -> Vec<ChangedFile> {
    let mut paths: Vec<&str> = Vec::new();
    for change in changes {
        if !paths.contains(&path_of(change)) {
            paths.push(path_of(change));
        }
    }
    paths
        .into_iter()
        .filter_map(|path| {
            let edits: Vec<_> = changes.iter().filter(|change| path_of(change) == path).collect();
            match edits.as_slice() {
                [first, .., last] => merged(first, last),
                [one] => single(one),
                [] => None,
            }
        })
        .collect()
}

// shortcut: a renamed file and its later edits group under different paths;
// chain them by `old_path` once renames happen in practice.
fn path_of(change: &UncommittedChange) -> &str {
    change
        .new_path
        .as_deref()
        .or(change.old_path.as_deref())
        .unwrap_or_default()
}

/// A path as a unified diff header names it.
fn side(path: Option<&str>, prefix: &str) -> String {
    path.map_or_else(|| "/dev/null".to_owned(), |path| format!("{prefix}{path}"))
}

/// The counts come from the backend: they include lines its bounded patch leaves out.
fn single(change: &UncommittedChange) -> Option<ChangedFile> {
    // The backend sends no patch for bytes that are not UTF-8: show the file without hunks.
    let header = format!(
        "--- {}\n+++ {}\n",
        side(change.old_path.as_deref(), "a/"),
        side(change.new_path.as_deref(), "b/")
    );
    let patch = if change.patch.is_empty() {
        &header
    } else {
        &change.patch
    };
    let mut file = ChangedFile::from_patch(patch).ok()?;
    file.added = change.added_lines;
    file.removed = change.removed_lines;
    file.truncated |= change.truncated;
    Some(file)
}

fn merged(first: &UncommittedChange, last: &UncommittedChange) -> Option<ChangedFile> {
    fn text(snapshot: Option<&FileSnapshot>) -> Option<&str> {
        snapshot.map_or(Some(""), |file| std::str::from_utf8(&file.bytes).ok())
    }
    let (Some(before), Some(after)) = (text(first.before.as_ref()), text(last.after.as_ref())) else {
        return single(last);
    };
    let patch = TextDiff::from_lines(before, after)
        .unified_diff()
        .header(
            &side(first.old_path.as_deref(), "a/"),
            &side(last.new_path.as_deref(), "b/"),
        )
        .to_string();
    ChangedFile::from_patch(&patch).ok()
}

type ChangedLines = (Vec<DiffLinePosition>, Vec<(DiffLinePosition, Range<usize>)>);

/// Read the line positions from the same bounded, validated patch as the preview.
/// Within a run of changes, the n-th removed line is compared with the n-th
/// added one. The library's own word emphasis would follow the theme's danger
/// color, neutral here, so the view paints these in green and red itself.
fn changed_lines(patch: &str, preview: &DiffFile) -> ChangedLines {
    let (mut positions, mut words) = (Vec::new(), Vec::new());
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    let mut source_lines = None;
    for row in patch.lines() {
        if let Some(header) = row.strip_prefix("@@ ") {
            pair_words(&mut removed, &mut added, &mut words);
            let mut ranges = header.split_whitespace();
            let start = |range: &str| range.get(1..)?.split(',').next()?.parse::<usize>().ok();
            source_lines = ranges.next().and_then(start).zip(ranges.next().and_then(start));
            continue;
        }
        let Some((original, modified)) = &mut source_lines else {
            continue;
        };
        let (side, line, run) = match row.as_bytes().first() {
            Some(b'-') => (DiffSide::Original, original, &mut removed),
            Some(b'+') => (DiffSide::Modified, modified, &mut added),
            Some(b' ') | None => {
                *original += 1;
                *modified += 1;
                pair_words(&mut removed, &mut added, &mut words);
                continue;
            }
            _ => continue,
        };
        let position = DiffLinePosition::new(preview.path().clone(), side, *line);
        run.push((position.clone(), &row[1..]));
        positions.push(position);
        *line += 1;
    }
    pair_words(&mut removed, &mut added, &mut words);
    (positions, words)
}

/// Compares and forgets the removed and added lines of one run of changes.
fn pair_words(
    removed: &mut Vec<(DiffLinePosition, &str)>,
    added: &mut Vec<(DiffLinePosition, &str)>,
    words: &mut Vec<(DiffLinePosition, Range<usize>)>,
) {
    for ((old_position, old), (new_position, new)) in removed.drain(..).zip(added.drain(..)) {
        let (old_words, new_words) = word_changes(old, new);
        words.extend(old_words.into_iter().map(|range| (old_position.clone(), range)));
        words.extend(new_words.into_iter().map(|range| (new_position.clone(), range)));
    }
}

/// The byte ranges that differ between two lines, on each side.
fn word_changes(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (mut old_runs, mut new_runs) = (Vec::new(), Vec::new());
    if old.len() > MAX_WORD_DIFF_BYTES || new.len() > MAX_WORD_DIFF_BYTES {
        return (old_runs, new_runs);
    }
    let diff = TextDiff::from_unicode_words(old, new);
    // Spaces and punctuation are shared by unrelated lines too, so only words
    // say whether two lines belong together.
    let (mut shared, mut total) = (0, 0);
    for change in diff.iter_all_changes() {
        if change.value().chars().any(char::is_alphanumeric) {
            // A shared word counts for both lines.
            let both = change.tag() == ChangeTag::Equal;
            shared += if both { 2 } else { 0 };
            total += if both { 2 } else { 1 };
        }
    }
    if (shared as f32) < MIN_WORD_SIMILARITY * total as f32 || total == 0 {
        return (old_runs, new_runs);
    }
    let (mut old_end, mut new_end) = (0, 0);
    for change in diff.iter_all_changes() {
        let len = change.value().len();
        match change.tag() {
            ChangeTag::Equal => {
                old_end += len;
                new_end += len;
            }
            ChangeTag::Delete => {
                push_run(&mut old_runs, old_end..old_end + len);
                old_end += len;
            }
            ChangeTag::Insert => {
                push_run(&mut new_runs, new_end..new_end + len);
                new_end += len;
            }
        }
    }
    (old_runs, new_runs)
}

fn push_run(runs: &mut Vec<Range<usize>>, range: Range<usize>) {
    match runs.last_mut() {
        Some(last) if last.end == range.start => last.end = range.end,
        _ => runs.push(range),
    }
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
    use super::{ChangedFile, DiffSide, MAX_PATCH_BYTES, MAX_PATCH_LINES, bounded_patch, from_backend, word_changes};
    use mc_runtime::{ChangeKind, FileSnapshot, UncommittedChange};

    fn edit(call: &str, path: &str, before: &str, after: &str, patch: &str) -> UncommittedChange {
        let snapshot = |text: &str| Some(FileSnapshot::from_bytes(text.as_bytes().to_vec(), None, None));
        UncommittedChange {
            call_id: call.into(),
            tool: "edit".into(),
            kind: ChangeKind::Modified,
            old_path: Some(path.into()),
            new_path: Some(path.into()),
            before: snapshot(before),
            after: snapshot(after),
            patch: patch.into(),
            patch_bytes: patch.len(),
            patch_lines: patch.lines().count(),
            // Deliberately not what the patch shows: the backend counts the full diff.
            added_lines: 7,
            removed_lines: 5,
            truncated: true,
            truncation_reason: None,
        }
    }

    #[test]
    fn backend_changes_become_one_preview_per_file() {
        let patch = "--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-one\n+two\n";
        let files = from_backend(&[
            edit("c1", "a.txt", "one\n", "two\n", patch),
            edit("c2", "b.txt", "x\n", "y\n", ""),
            edit("c3", "a.txt", "two\n", "three\nfour\n", ""),
        ]);
        let shown: Vec<_> = files
            .iter()
            .map(|file| {
                (
                    file.preview.path().to_string(),
                    file.added,
                    file.removed,
                    file.truncated,
                )
            })
            .collect();
        // a.txt: one diff over both edits, counted from it. b.txt: no patch
        // (not UTF-8 for the backend), still listed with the backend's counts.
        assert_eq!(shown, [("a.txt".into(), 2, 1, false), ("b.txt".into(), 7, 5, true)]);
        let single = from_backend(&[edit("c1", "a.txt", "one\n", "two\n", patch)]);
        assert_eq!((single[0].added, single[0].removed, single[0].truncated), (7, 5, true));
        // Edited and put back: nothing left to show.
        let undone = from_backend(&[
            edit("c1", "a.txt", "one\n", "two\n", patch),
            edit("c2", "a.txt", "two\n", "one\n", ""),
        ]);
        assert!(undone.is_empty());
    }

    #[test]
    fn word_emphasis_marks_only_what_differs_in_paired_lines() {
        let (old, new) = word_changes("if a && é {", "if b && é {");
        assert!(old.iter().eq([&(3..4)]) && new.iter().eq([&(3..4)]));
        assert_eq!(word_changes("alpha", "zzzzzzzzz"), (vec![], vec![]));
        let unrelated = word_changes("    let mut words = line.split_whitespace();", "pub enum ParseError {");
        assert_eq!(unrelated, (vec![], vec![]));

        let apart = "--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n-total = price\n context\n+total = cost\n";
        assert!(ChangedFile::from_patch(apart).unwrap().changed_words.is_empty());
        let paired = "--- a/a.txt\n+++ b/a.txt\n@@ -4 +4,2 @@\n-total = price\n+total = cost\n+added\n";
        assert_eq!(
            ChangedFile::from_patch(paired)
                .unwrap()
                .changed_words
                .iter()
                .map(|(line, range)| (line.side(), line.line(), range.clone()))
                .collect::<Vec<_>>(),
            [(DiffSide::Original, 4, 8..13), (DiffSide::Modified, 4, 8..12)],
        );
    }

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
