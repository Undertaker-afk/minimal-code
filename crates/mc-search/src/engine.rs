use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io;
use std::path::Path;

use grep_matcher::{LineTerminator, Matcher};
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{
    BinaryDetection, Searcher, SearcherBuilder, Sink, SinkContext, SinkFinish, SinkMatch,
};
use mc_core::{LineNo, PathKey, Tag};

use crate::opts::SearchOpts;
use crate::path_spec::{CandidateFile, PathPlan};
use crate::tree::{format_files_tree, format_search_tree};
use crate::{DisplayedLine, FileHits, SearchError, SearchRequest, SearchResult, TagProvider};

pub(crate) const DEFAULT_FILES_PER_PAGE: usize = 20;
pub(crate) const DEFAULT_MATCHES_PER_PAGE: usize = 50;
pub(crate) const DEFAULT_MATCHES_PER_FILE: usize = 5;
pub(crate) const MAX_LINE_BYTES: usize = 300;

#[derive(Clone, Debug)]
pub(crate) struct RenderedRow {
    pub line: LineNo,
    pub is_match: bool,
    pub text: String,
    pub truncated: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct RenderedFile {
    pub path: PathKey,
    pub tag: Tag,
    pub rows: Vec<RenderedRow>,
    pub remaining_in_file: usize,
}

pub(crate) fn execute_search<T: TagProvider + ?Sized>(
    workspace_root: &Path,
    req: &SearchRequest,
    tags: &mut T,
) -> Result<SearchResult, SearchError> {
    let opts = SearchOpts::parse(&req.opts)?;
    let plan = PathPlan::build(workspace_root, req.path.as_deref())?;
    let candidates = plan.walk_files(workspace_root);

    if opts.files {
        return run_files_mode(&candidates, req, &opts);
    }

    let matcher = build_matcher(&req.pattern, &opts)?;
    let mut searcher = build_searcher(&opts);

    let file_page_limit = DEFAULT_FILES_PER_PAGE;
    let total_match_limit = opts.max.unwrap_or(DEFAULT_MATCHES_PER_PAGE);
    let per_file_limit = if plan.is_single_file {
        opts.max.unwrap_or(DEFAULT_MATCHES_PER_FILE)
    } else {
        opts.max.map_or(DEFAULT_MATCHES_PER_FILE, |m| {
            DEFAULT_MATCHES_PER_FILE.min(m)
        })
    };

    let mut remaining_skip = opts.skip;
    let mut matches_consumed_since_skip = 0usize;
    let mut displayed_matches = 0usize;
    let mut searched_files = 0usize;
    let mut skipped_binary = 0usize;
    let mut next_skip: Option<usize> = None;
    let mut rendered_files = Vec::new();

    for cand in &candidates {
        let remaining_page_budget = total_match_limit.saturating_sub(displayed_matches);
        let can_display_new_file =
            rendered_files.len() < file_page_limit && remaining_page_budget > 0;
        let max_keep = if can_display_new_file {
            per_file_limit.min(remaining_page_budget)
        } else {
            0
        };

        let mut sink = FileMatchSink::new(&matcher, opts.ctx, remaining_skip, max_keep);
        if searcher
            .search_path(&matcher, &cand.abs_path, &mut sink)
            .is_err()
        {
            // Skip unreadable paths gracefully; binary files quit cleanly via SinkFinish.
            continue;
        }

        if sink.is_binary {
            skipped_binary += 1;
            continue;
        }

        // If this file produced matches we plan to display, validate UTF-8 and compute Tag.
        if !sink.kept.is_empty() {
            let Ok(normalized_text) = read_normalized_utf8(&cand.abs_path) else {
                skipped_binary += 1;
                continue;
            };

            searched_files += 1;

            // Now commit skip consumption and check if we hit a page cap before/inside this file.
            if !can_display_new_file {
                next_skip = Some(opts.skip + matches_consumed_since_skip);
                break;
            }

            let file_kept_count = sink.kept.len();
            let file_total_after_skip = file_kept_count + sink.extra_after_kept;

            let tag = tags.tag_for(&cand.rel_key, &normalized_text);
            let rows = build_rendered_rows(&sink, opts.ctx);
            rendered_files.push(RenderedFile {
                path: cand.rel_key.clone(),
                tag,
                rows,
                remaining_in_file: sink.extra_after_kept,
            });

            displayed_matches += file_kept_count;

            let hit_page_match_cap = displayed_matches >= total_match_limit
                && sink.extra_after_kept > 0
                && file_kept_count < per_file_limit;
            if hit_page_match_cap {
                matches_consumed_since_skip += file_kept_count;
                // There are already remaining matches in this same file at the page cap.
                next_skip = Some(opts.skip + matches_consumed_since_skip);
                break;
            }

            matches_consumed_since_skip += file_total_after_skip;
            remaining_skip = 0;
        } else {
            // Check whether any matches in this file were skipped by `skip=N` or caused a page-cap stop.
            if sink.saw_match_when_budget_zero {
                // Verify UTF-8 before counting it as a non-binary match that triggers `next_skip`.
                if read_normalized_utf8(&cand.abs_path).is_err() {
                    skipped_binary += 1;
                    continue;
                }
                searched_files += 1;
                next_skip = Some(opts.skip + matches_consumed_since_skip);
                break;
            }

            searched_files += 1;
            remaining_skip = sink.remaining_skip;
        }
    }

    if rendered_files.is_empty() {
        return Ok(SearchResult {
            output: format!(
                "No matches (searched {} {}; {skipped_binary} skipped binary)",
                searched_files,
                plural(searched_files, "file", "files")
            ),
            files: Vec::new(),
            displayed_matches: 0,
            searched_files,
            skipped_binary,
            next_skip: None,
        });
    }

    let output = format_search_tree(&rendered_files, displayed_matches, next_skip);
    let files = rendered_files
        .into_iter()
        .map(|rf| FileHits {
            path: rf.path,
            tag: Some(rf.tag),
            lines: rf
                .rows
                .into_iter()
                .map(|r| DisplayedLine {
                    line: r.line,
                    is_match: r.is_match,
                    truncated: r.truncated,
                })
                .collect(),
            remaining_in_file: rf.remaining_in_file,
        })
        .collect();

    Ok(SearchResult {
        output,
        files,
        displayed_matches,
        searched_files,
        skipped_binary,
        next_skip,
    })
}

fn run_files_mode(
    candidates: &[CandidateFile],
    req: &SearchRequest,
    opts: &SearchOpts,
) -> Result<SearchResult, SearchError> {
    let file_limit = opts.max.unwrap_or(DEFAULT_FILES_PER_PAGE);
    let mut searched_files = 0usize;
    let mut skipped_binary = 0usize;
    let mut matched_paths: Vec<PathKey> = Vec::new();
    let mut skipped_so_far = 0usize;
    let mut next_skip = None;

    if req.pattern.is_empty() {
        for cand in candidates {
            searched_files += 1;
            if skipped_so_far < opts.skip {
                skipped_so_far += 1;
                continue;
            }
            if matched_paths.len() < file_limit {
                matched_paths.push(cand.rel_key.clone());
            } else {
                next_skip = Some(opts.skip + matched_paths.len());
                break;
            }
        }
    } else {
        let matcher = build_matcher(&req.pattern, opts)?;
        let mut searcher = SearcherBuilder::new()
            .binary_detection(BinaryDetection::quit(b'\x00'))
            .line_number(false)
            .multi_line(opts.multiline)
            .max_matches(Some(1))
            .line_terminator(if opts.multiline {
                LineTerminator::byte(b'\n')
            } else {
                LineTerminator::crlf()
            })
            .build();

        for cand in candidates {
            let mut sink = AnyMatchSink::default();
            if searcher
                .search_path(&matcher, &cand.abs_path, &mut sink)
                .is_err()
            {
                continue;
            }
            if sink.is_binary {
                skipped_binary += 1;
                continue;
            }
            if sink.matched {
                // Guard against non-UTF8 files without NUL bytes.
                if read_normalized_utf8(&cand.abs_path).is_err() {
                    skipped_binary += 1;
                    continue;
                }
                searched_files += 1;
                if skipped_so_far < opts.skip {
                    skipped_so_far += 1;
                    continue;
                }
                if matched_paths.len() < file_limit {
                    matched_paths.push(cand.rel_key.clone());
                } else {
                    next_skip = Some(opts.skip + matched_paths.len());
                    break;
                }
            } else {
                searched_files += 1;
            }
        }
    }

    if matched_paths.is_empty() {
        return Ok(SearchResult {
            output: format!(
                "No matches (searched {} {}; {skipped_binary} skipped binary)",
                searched_files,
                plural(searched_files, "file", "files")
            ),
            files: Vec::new(),
            displayed_matches: 0,
            searched_files,
            skipped_binary,
            next_skip: None,
        });
    }

    let output = format_files_tree(&matched_paths, next_skip);
    let files = matched_paths
        .into_iter()
        .map(|path| FileHits {
            path,
            tag: None,
            lines: Vec::new(),
            remaining_in_file: 0,
        })
        .collect();

    Ok(SearchResult {
        output,
        files,
        displayed_matches: 0,
        searched_files,
        skipped_binary,
        next_skip,
    })
}

fn build_matcher(pattern: &str, opts: &SearchOpts) -> Result<RegexMatcher, SearchError> {
    let mut builder = RegexMatcherBuilder::new();
    builder
        .case_insensitive(opts.ignore_case)
        .fixed_strings(opts.fixed_strings)
        .word(opts.word)
        .ban_byte(Some(b'\x00'));

    if opts.multiline {
        builder.multi_line(true).crlf(true).line_terminator(None);
    } else {
        builder.crlf(true);
    }

    builder
        .build(pattern)
        .map_err(|e| SearchError::InvalidPattern(e.to_string()))
}

fn build_searcher(opts: &SearchOpts) -> Searcher {
    let mut builder = SearcherBuilder::new();
    builder
        .binary_detection(BinaryDetection::quit(b'\x00'))
        .line_number(true)
        .before_context(opts.ctx)
        .after_context(opts.ctx)
        .multi_line(opts.multiline);

    if opts.multiline {
        builder.line_terminator(LineTerminator::byte(b'\n'));
    } else {
        builder.line_terminator(LineTerminator::crlf());
    }

    builder.build()
}

pub(crate) fn read_normalized_utf8(path: &Path) -> io::Result<String> {
    let raw = fs::read_to_string(path)?;
    let no_bom = raw.strip_prefix('\u{FEFF}').unwrap_or(&raw);
    if no_bom.contains('\r') {
        Ok(no_bom.replace("\r\n", "\n"))
    } else {
        Ok(no_bom.to_string())
    }
}

#[derive(Default)]
struct AnyMatchSink {
    matched: bool,
    is_binary: bool,
}

impl Sink for AnyMatchSink {
    type Error = io::Error;

    fn matched(&mut self, _searcher: &Searcher, _mat: &SinkMatch<'_>) -> Result<bool, Self::Error> {
        self.matched = true;
        Ok(false)
    }

    fn binary_data(
        &mut self,
        _searcher: &Searcher,
        _binary_byte_offset: u64,
    ) -> Result<bool, Self::Error> {
        self.is_binary = true;
        Ok(false)
    }

    fn finish(&mut self, _searcher: &Searcher, finish: &SinkFinish) -> Result<(), Self::Error> {
        if finish.binary_byte_offset().is_some() {
            self.is_binary = true;
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
struct MatchedLine {
    line_no: LineNo,
    text: String,
    span: Option<(usize, usize)>,
}

#[derive(Clone, Debug)]
struct KeptMatch {
    start_line: LineNo,
    end_line: LineNo,
    lines: Vec<MatchedLine>,
}

struct FileMatchSink<'a> {
    matcher: &'a RegexMatcher,
    ctx: usize,
    remaining_skip: usize,
    max_keep: usize,
    kept: Vec<KeptMatch>,
    extra_after_kept: usize,
    saw_match_when_budget_zero: bool,
    /// Line text captured for context rendering (and lines near skipped/capped matches).
    line_texts: BTreeMap<LineNo, String>,
    /// Bounded recent lines seen while skipping, in case the first kept match needs before-context.
    recent_while_skipping: VecDeque<(LineNo, String)>,
    last_kept_end_line: Option<LineNo>,
    is_binary: bool,
}

impl<'a> FileMatchSink<'a> {
    fn new(matcher: &'a RegexMatcher, ctx: usize, remaining_skip: usize, max_keep: usize) -> Self {
        Self {
            matcher,
            ctx,
            remaining_skip,
            max_keep,
            kept: Vec::new(),
            extra_after_kept: 0,
            saw_match_when_budget_zero: false,
            line_texts: BTreeMap::new(),
            recent_while_skipping: VecDeque::new(),
            last_kept_end_line: None,
            is_binary: false,
        }
    }

    fn push_recent_skip_line(&mut self, line_no: LineNo, text: String) {
        if self.ctx == 0 {
            return;
        }
        self.recent_while_skipping.push_back((line_no, text));
        while self.recent_while_skipping.len() > self.ctx + 1 {
            self.recent_while_skipping.pop_front();
        }
    }

    fn flush_recent_to_line_texts(&mut self) {
        while let Some((ln, txt)) = self.recent_while_skipping.pop_front() {
            self.line_texts.entry(ln).or_insert(txt);
        }
    }
}

impl<'a> Sink for FileMatchSink<'a> {
    type Error = io::Error;

    fn matched(&mut self, _searcher: &Searcher, mat: &SinkMatch<'_>) -> Result<bool, Self::Error> {
        let first_line = mat.line_number().unwrap_or(1) as LineNo;

        if self.remaining_skip > 0 {
            self.remaining_skip -= 1;
            if self.ctx > 0 {
                for (idx, raw_line) in mat.lines().enumerate() {
                    let Ok(s) = std::str::from_utf8(raw_line) else {
                        self.is_binary = true;
                        return Ok(false);
                    };
                    let clean = strip_eol(s).to_string();
                    self.push_recent_skip_line(first_line + idx as LineNo, clean);
                }
            }
            return Ok(true);
        }

        if self.max_keep == 0 {
            self.saw_match_when_budget_zero = true;
            return Ok(false);
        }

        if self.kept.len() >= self.max_keep {
            self.extra_after_kept += 1;
            if let Some(last_end) = self.last_kept_end_line
                && first_line <= last_end + self.ctx as LineNo
            {
                for (idx, raw_line) in mat.lines().enumerate() {
                    let ln = first_line + idx as LineNo;
                    if ln > last_end + self.ctx as LineNo {
                        break;
                    }
                    let Ok(s) = std::str::from_utf8(raw_line) else {
                        self.is_binary = true;
                        return Ok(false);
                    };
                    self.line_texts
                        .entry(ln)
                        .or_insert_with(|| strip_eol(s).to_string());
                }
            }
            return Ok(true);
        }

        self.flush_recent_to_line_texts();

        let match_span = self
            .matcher
            .find(mat.bytes())
            .ok()
            .flatten()
            .map(|m| (m.start(), m.end()));

        let mut lines_out = Vec::new();
        let mut offset = 0usize;
        for (idx, raw_line) in mat.lines().enumerate() {
            let Ok(s) = std::str::from_utf8(raw_line) else {
                self.is_binary = true;
                return Ok(false);
            };
            let clean = strip_eol(s);
            let line_no = first_line + idx as LineNo;

            let local_span = match_span.and_then(|(ms, me)| {
                let line_start = offset;
                let line_end = offset + clean.len();
                if me < line_start || ms > line_end {
                    None
                } else {
                    let ls = ms.saturating_sub(line_start).min(clean.len());
                    let le = me.saturating_sub(line_start).min(clean.len());
                    Some((ls, le))
                }
            });

            self.line_texts
                .entry(line_no)
                .or_insert_with(|| clean.to_string());
            lines_out.push(MatchedLine {
                line_no,
                text: clean.to_string(),
                span: local_span,
            });
            offset += raw_line.len();
        }

        let end_line = lines_out.last().map_or(first_line, |x| x.line_no);
        self.last_kept_end_line = Some(end_line);
        self.kept.push(KeptMatch {
            start_line: first_line,
            end_line,
            lines: lines_out,
        });

        Ok(true)
    }

    fn context(
        &mut self,
        _searcher: &Searcher,
        context: &SinkContext<'_>,
    ) -> Result<bool, Self::Error> {
        if self.ctx == 0 {
            return Ok(true);
        }
        let line_no = context.line_number().unwrap_or(1) as LineNo;
        let Ok(s) = std::str::from_utf8(context.bytes()) else {
            self.is_binary = true;
            return Ok(false);
        };
        let clean = strip_eol(s).to_string();

        if self.remaining_skip > 0 {
            self.push_recent_skip_line(line_no, clean);
            return Ok(true);
        }

        if self.max_keep == 0 {
            return Ok(true);
        }

        if let Some(last_end) = self.last_kept_end_line
            && self.kept.len() >= self.max_keep
            && line_no > last_end + self.ctx as LineNo
        {
            return Ok(true);
        }

        self.line_texts.entry(line_no).or_insert(clean);
        Ok(true)
    }

    fn binary_data(
        &mut self,
        _searcher: &Searcher,
        _binary_byte_offset: u64,
    ) -> Result<bool, Self::Error> {
        self.is_binary = true;
        Ok(false)
    }

    fn finish(&mut self, _searcher: &Searcher, finish: &SinkFinish) -> Result<(), Self::Error> {
        if finish.binary_byte_offset().is_some() {
            self.is_binary = true;
        }
        Ok(())
    }
}

fn build_rendered_rows(sink: &FileMatchSink<'_>, ctx: usize) -> Vec<RenderedRow> {
    let mut match_lines: BTreeMap<LineNo, &MatchedLine> = BTreeMap::new();
    let mut wanted_lines: BTreeSet<LineNo> = BTreeSet::new();

    for km in &sink.kept {
        let win_start = km.start_line.saturating_sub(ctx as LineNo).max(1);
        let win_end = km.end_line.saturating_add(ctx as LineNo);
        for ln in win_start..=win_end {
            wanted_lines.insert(ln);
        }
        for ml in &km.lines {
            match_lines.insert(ml.line_no, ml);
        }
    }

    let mut rows = Vec::new();
    for ln in wanted_lines {
        if let Some(ml) = match_lines.get(&ln) {
            let (windowed, truncated) = window_line(&ml.text, ml.span, MAX_LINE_BYTES);
            rows.push(RenderedRow {
                line: ln,
                is_match: true,
                text: windowed,
                truncated,
            });
        } else if ctx > 0
            && let Some(txt) = sink.line_texts.get(&ln)
        {
            let (windowed, truncated) = window_line(txt, None, MAX_LINE_BYTES);
            rows.push(RenderedRow {
                line: ln,
                is_match: false,
                text: windowed,
                truncated,
            });
        }
    }
    rows
}

pub(crate) fn window_line(
    line: &str,
    match_range: Option<(usize, usize)>,
    max_bytes: usize,
) -> (String, bool) {
    if line.len() <= max_bytes {
        return (line.to_string(), false);
    }

    let raw_start = if let Some((ms, me)) = match_range {
        let m_start = ms.min(line.len());
        let m_end = me.clamp(m_start, line.len());
        let m_len = m_end - m_start;

        if m_end + 20 <= max_bytes {
            0
        } else if m_len >= max_bytes {
            m_start
        } else {
            let before = (max_bytes - m_len) / 2;
            m_start
                .saturating_sub(before)
                .min(line.len().saturating_sub(max_bytes))
        }
    } else {
        0
    };

    let win_start = ceil_char_boundary(line, raw_start);
    let win_end = floor_char_boundary(line, (win_start + max_bytes).min(line.len()));

    let mut out = String::new();
    if win_start > 0 {
        let col = line[..win_start].chars().count() + 1;
        out.push_str(&format!("…[col {col}]"));
    }
    out.push_str(&line[win_start..win_end]);
    if win_end < line.len() {
        out.push('…');
    }
    (out, true)
}

fn ceil_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx < s.len() && !s.is_char_boundary(idx) {
        idx += 1;
    }
    idx
}

fn floor_char_boundary(s: &str, mut idx: usize) -> usize {
    idx = idx.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

fn strip_eol(s: &str) -> &str {
    let s = s.strip_suffix('\n').unwrap_or(s);
    s.strip_suffix('\r').unwrap_or(s)
}

pub(crate) fn plural<'a>(n: usize, singular: &'a str, plural: &'a str) -> &'a str {
    if n == 1 { singular } else { plural }
}
