//! `read`: files, ranges, directories, and batched targets (PLAN.md §7.1, §18.5).

use std::fs;
use std::path::Path;

use mc_core::{PathKey, Tag, VersionId};
use mc_fs::{AccessPolicy, FsError, WorkspaceFs};
use mc_store::{Origin, RecordOutcome, Store};
use mc_text::{
    Continuation, DEFAULT_MAX_COLS, LineRange, Normalized, ReadHeader, ReadOpts, next_page_selector, render_read,
};

use crate::dirlist::{ListMode, list_directory};
use crate::messages::{binary_notice, out_of_range, parse};
use crate::resolve::{self, Node, Target};
use crate::selector::{Exact, RangeSpec, Selector};
use crate::{OUTLINE_MIN_LINES, OutlineRendered, OutlineRequest, READ_WINDOW, SeenRecord, ToolContext, ToolOutput};

const CODE_EXTS: &[&str] = &[
    "rs", "ts", "tsx", "js", "jsx", "mjs", "cjs", "py", "go", "c", "h", "hh", "hpp", "hxx", "cpp", "cc", "cxx", "java",
    "kt", "kts", "cs", "rb", "php", "swift", "lua", "sh", "bash", "toml", "yaml", "yml", "json",
];

struct Piece {
    text: String,
    is_error: bool,
    seen: Vec<SeenRecord>,
}

pub fn read(ctx: &mut ToolContext, args_json: &str) -> ToolOutput {
    let path = match json_path(args_json) {
        Ok(path) => path,
        Err(text) => return ToolOutput::error(text),
    };
    let targets: Vec<&str> = path.split(';').map(str::trim).filter(|part| !part.is_empty()).collect();
    if targets.is_empty() {
        return ToolOutput::error(parse("missing \"path\"", "{\"path\":\"...\"}"));
    }
    let mut pieces = Vec::with_capacity(targets.len());
    for target in targets {
        pieces.push(read_one(ctx, target));
    }
    join_pieces(pieces)
}

fn read_one(ctx: &mut ToolContext, target: &str) -> Piece {
    let resolved = match resolve::resolve_target(&ctx.fs, target) {
        Ok(resolved) => resolved,
        Err(text) => return Piece::error(text),
    };
    match &resolved.node {
        Node::Dir { key, abs } => read_dir(&ctx.fs, key, abs, &resolved),
        Node::File { key } => read_file(ctx, key, &resolved),
    }
}

fn read_dir(fs: &WorkspaceFs, key: &PathKey, abs: &Path, target: &Target) -> Piece {
    let label = if key.0.is_empty() { "." } else { key.0.as_str() };
    let mode = match &target.selector {
        Selector::Plain => ListMode::Tree,
        Selector::DirAll { start, end } => ListMode::All {
            start: *start,
            end: *end,
        },
        other => {
            return Piece::error(parse(
                &format!("\"{}\" applies to files", other.suffix()),
                "a directory path or :all",
            ));
        }
    };
    match list_directory(fs, abs, label, mode) {
        Ok(text) => Piece::ok(with_notice(target.notice.as_deref(), text), Vec::new()),
        Err(text) => Piece::error(with_notice(target.notice.as_deref(), text)),
    }
}

fn read_file(ctx: &mut ToolContext, key: &PathKey, target: &Target) -> Piece {
    if matches!(target.selector, Selector::DirAll { .. }) {
        return Piece::error(with_notice(
            target.notice.as_deref(),
            parse("\":all\" applies to directories", "a file selector"),
        ));
    }
    let raw = matches!(target.selector, Selector::File { raw: true, .. });
    let loaded = match load_text(&ctx.fs, key, raw) {
        Ok(loaded) => loaded,
        Err(text) => return Piece::error(with_notice(target.notice.as_deref(), text)),
    };
    let Some((id, tag)) = record_read(&mut ctx.store, key, &loaded.norm, loaded.byte_len, ctx.turn) else {
        return Piece::error(with_notice(
            target.notice.as_deref(),
            format!(
                "Error[write_failed] {}: file exceeds the tag budget; nothing recorded.",
                key.0
            ),
        ));
    };
    let piece = dispatch(ctx, key, id, tag, &loaded.norm, &target.selector, raw);
    finish_notice(target, piece)
}

fn dispatch(
    ctx: &mut ToolContext,
    key: &PathKey,
    id: VersionId,
    tag: Tag,
    norm: &Normalized,
    selector: &Selector,
    raw: bool,
) -> Piece {
    match selector {
        Selector::DirAll { .. } => Piece::error(parse("\":all\" applies to directories", "a file selector")),
        Selector::Sym(name) => read_symbol(ctx, key, id, tag, norm, name),
        Selector::Outline => {
            if let Some(piece) = take_outline(ctx, key, id, tag, norm, true) {
                piece
            } else {
                render_window(ctx, key, id, tag, norm, &RangeSpec::All, false)
            }
        }
        Selector::Plain => render_plain(ctx, key, id, tag, norm),
        Selector::File { spec, .. } => {
            if !raw && matches!(spec, RangeSpec::All) {
                render_plain(ctx, key, id, tag, norm)
            } else {
                render_window(ctx, key, id, tag, norm, spec, raw)
            }
        }
    }
}

fn render_plain(ctx: &mut ToolContext, key: &PathKey, id: VersionId, tag: Tag, norm: &Normalized) -> Piece {
    if is_code_path(&key.0)
        && norm.lines.len() >= OUTLINE_MIN_LINES
        && let Some(piece) = take_outline(ctx, key, id, tag, norm, false)
    {
        return piece;
    }
    render_window(ctx, key, id, tag, norm, &RangeSpec::All, false)
}

fn finish_notice(target: &Target, mut piece: Piece) -> Piece {
    piece.text = with_notice(target.notice.as_deref(), piece.text);
    piece
}

fn read_symbol(ctx: &mut ToolContext, key: &PathKey, id: VersionId, tag: Tag, norm: &Normalized, name: &str) -> Piece {
    let req = outline_request(key, tag, norm, true);
    let rendered = ctx.outlines.as_mut().and_then(|source| source.symbol(&req, name));
    if let Some(rendered) = rendered {
        return accept_rendered(&mut ctx.store, key, id, tag, rendered);
    }
    Piece::error(parse(
        &format!("\":sym:{name}\" — no outline provider"),
        "a line range · :raw · :outline",
    ))
}

fn take_outline(
    ctx: &mut ToolContext,
    key: &PathKey,
    id: VersionId,
    tag: Tag,
    norm: &Normalized,
    forced: bool,
) -> Option<Piece> {
    let req = outline_request(key, tag, norm, forced);
    let rendered = {
        let source = ctx.outlines.as_mut()?;
        source.outline(&req)
    };
    Some(accept_rendered(&mut ctx.store, key, id, tag, rendered?))
}

fn outline_request<'a>(key: &'a PathKey, tag: Tag, norm: &'a Normalized, forced: bool) -> OutlineRequest<'a> {
    OutlineRequest {
        path: &key.0,
        tag,
        eol: norm.eol,
        lines: &norm.lines,
        forced,
    }
}

fn accept_rendered(store: &mut Store, key: &PathKey, id: VersionId, tag: Tag, rendered: OutlineRendered) -> Piece {
    let _ = store.mark_seen(key, id, &rendered.seen);
    Piece::ok(rendered.text, vec![(key.clone(), tag, rendered.seen)])
}

fn render_window(
    ctx: &mut ToolContext,
    key: &PathKey,
    id: VersionId,
    tag: Tag,
    norm: &Normalized,
    spec: &RangeSpec,
    raw: bool,
) -> Piece {
    let line_count = norm.line_count();
    let view = match materialize(spec, line_count) {
        Ok(view) => view,
        Err(()) => {
            let op = spec_suffix(spec, raw);
            return Piece::error(out_of_range(&key.0, tag, line_count, &op));
        }
    };
    let next = if !raw && view.footer {
        view.last
            .and_then(|last| next_page_selector(last, line_count, READ_WINDOW))
    } else {
        None
    };
    let continuation = next.as_deref().map(|next| Continuation {
        total_lines: line_count,
        next,
    });
    let mut opts = ReadOpts::numbered(DEFAULT_MAX_COLS);
    opts.raw = raw;
    opts.final_newline = norm.final_newline;
    opts.continuation = continuation;
    let header = ReadHeader {
        path: &key.0,
        tag,
        eol: norm.eol,
    };
    let rendered = render_read(&header, &norm.lines, &view.ranges, &opts);
    let seen = rendered
        .seen
        .iter()
        .map(|range| (range.start, range.end))
        .collect::<Vec<_>>();
    let _ = ctx.store.mark_displayed(key, id, &seen, &rendered.truncated);
    Piece::ok(rendered.text, vec![(key.clone(), tag, seen)])
}

struct View {
    ranges: Vec<LineRange>,
    /// Last displayed line, when any line was shown.
    last: Option<u32>,
    footer: bool,
}

fn materialize(spec: &RangeSpec, line_count: u32) -> Result<View, ()> {
    if matches!(spec, RangeSpec::All) {
        if line_count == 0 {
            return Ok(View {
                ranges: Vec::new(),
                last: None,
                footer: false,
            });
        }
        let end = line_count.min(READ_WINDOW);
        return Ok(view_of(vec![LineRange::new(1, end)], end < line_count));
    }
    if line_count == 0 {
        return Err(());
    }
    match spec {
        RangeSpec::All => unreachable!("handled above"),
        RangeSpec::Window { start } => {
            if *start > line_count {
                return Err(());
            }
            let end = start.saturating_add(READ_WINDOW - 1).min(line_count);
            Ok(view_of(vec![LineRange::new(*start, end)], end < line_count))
        }
        RangeSpec::Span { start, end } => {
            if *start > line_count {
                return Err(());
            }
            let from = start.saturating_sub(1).max(1);
            let to = end.saturating_add(3).min(line_count);
            Ok(view_of(vec![LineRange::new(from, to)], to < line_count))
        }
        RangeSpec::Count { start, count } => {
            if *start > line_count {
                return Err(());
            }
            let end = start.saturating_add(count.saturating_sub(1)).min(line_count);
            Ok(view_of(vec![LineRange::new(*start, end)], false))
        }
        RangeSpec::Tail(k) => {
            let start = line_count.saturating_sub(k.saturating_sub(1)).max(1);
            Ok(view_of(vec![LineRange::new(start, line_count)], false))
        }
        RangeSpec::Multi(parts) => {
            let mut ranges = Vec::new();
            for part in parts {
                if let Some(range) = exact_range(part, line_count) {
                    ranges.push(range);
                }
            }
            if ranges.is_empty() {
                return Err(());
            }
            Ok(view_of(ranges, false))
        }
    }
}

fn exact_range(part: &Exact, line_count: u32) -> Option<LineRange> {
    match part {
        Exact::Line(n) if *n <= line_count => Some(LineRange::new(*n, *n)),
        Exact::Range(start, end) if *start <= line_count => Some(LineRange::new(*start, (*end).min(line_count))),
        Exact::Count { start, count } if *start <= line_count => {
            let end = start.saturating_add(count.saturating_sub(1)).min(line_count);
            Some(LineRange::new(*start, end))
        }
        Exact::Tail(k) => {
            let start = line_count.saturating_sub(k.saturating_sub(1)).max(1);
            Some(LineRange::new(start, line_count))
        }
        _ => None,
    }
}

fn view_of(ranges: Vec<LineRange>, footer: bool) -> View {
    let last = ranges.iter().map(|range| range.end).max();
    View { ranges, last, footer }
}

fn spec_suffix(spec: &RangeSpec, raw: bool) -> String {
    let mut out = match spec {
        RangeSpec::All => String::new(),
        other => format!(":{other}"),
    };
    if raw {
        out.push_str(":raw");
    }
    if out.is_empty() {
        out.push_str(":1");
    }
    out
}

struct Loaded {
    norm: Normalized,
    byte_len: u64,
}

fn load_text(fs: &WorkspaceFs, key: &PathKey, raw: bool) -> Result<Loaded, String> {
    match fs.read_file(&key.0) {
        Ok(read) => {
            let mut norm = Normalized::from_text(&read.text);
            norm.bom = read.bom || norm.bom;
            Ok(Loaded {
                norm,
                byte_len: read.meta.size,
            })
        }
        Err(FsError::BinaryFile { path, .. }) if raw => load_lossy(fs, &path),
        Err(FsError::BinaryFile { path, reason }) => Err(binary_notice(&path.0, &reason)),
        Err(err) => Err(resolve::map_fs(&err)),
    }
}

fn load_lossy(fs: &WorkspaceFs, key: &PathKey) -> Result<Loaded, String> {
    let resolved = fs
        .resolve_existing_file(&key.0, AccessPolicy::WorkspaceOnly)
        .map_err(|err| resolve::map_fs(&err))?;
    let bytes = fs::read(&resolved.abs_path).map_err(|err| format!("i/o error on '{}': {err}", key.0))?;
    let max = fs.config().max_file_bytes;
    if bytes.len() as u64 > max {
        return Err(format!(
            "file '{}' is too large ({} bytes; limit is {max} bytes)",
            key.0,
            bytes.len()
        ));
    }
    let text = String::from_utf8_lossy(&bytes);
    Ok(Loaded {
        norm: Normalized::from_text(&text),
        byte_len: bytes.len() as u64,
    })
}

pub(crate) fn record_read(
    store: &mut Store,
    path: &PathKey,
    norm: &Normalized,
    byte_len: u64,
    turn: u32,
) -> Option<(VersionId, Tag)> {
    record(store, path, norm, byte_len, Origin::Read { turn })
}

pub(crate) fn record(
    store: &mut Store,
    path: &PathKey,
    norm: &Normalized,
    byte_len: u64,
    origin: Origin,
) -> Option<(VersionId, Tag)> {
    match store.record_normalized(path.clone(), norm, origin, byte_len) {
        RecordOutcome::Stored { id, tag }
        | RecordOutcome::Unchanged { id, tag }
        | RecordOutcome::TagOnly { id, tag, .. } => Some((id, tag)),
        RecordOutcome::Untagged => None,
    }
}

fn is_code_path(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    let Some((_, ext)) = name.rsplit_once('.') else {
        return false;
    };
    !ext.is_empty() && CODE_EXTS.iter().any(|known| ext.eq_ignore_ascii_case(known))
}

fn json_path(args_json: &str) -> Result<String, String> {
    let value: serde_json::Value =
        serde_json::from_str(args_json).map_err(|_| parse("invalid JSON", "{\"path\":\"...\"}"))?;
    let Some(object) = value.as_object() else {
        return Err(parse("expected a JSON object", "{\"path\":\"...\"}"));
    };
    match object.get("path") {
        Some(serde_json::Value::String(path)) if !path.trim().is_empty() => Ok(path.clone()),
        Some(_) => Err(parse("\"path\" must be a string", "{\"path\":\"...\"}")),
        None => Err(parse("missing \"path\"", "{\"path\":\"...\"}")),
    }
}

fn with_notice(notice: Option<&str>, body: String) -> String {
    match notice {
        Some(notice) => format!("{notice}\n{body}"),
        None => body,
    }
}

fn join_pieces(pieces: Vec<Piece>) -> ToolOutput {
    let mut text = String::new();
    let mut seen = Vec::new();
    let mut is_error = false;
    for (i, piece) in pieces.into_iter().enumerate() {
        if i > 0 && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&piece.text);
        is_error |= piece.is_error;
        seen.extend(piece.seen);
    }
    ToolOutput { text, is_error, seen }
}

impl Piece {
    fn ok(text: String, seen: Vec<SeenRecord>) -> Self {
        Self {
            text,
            is_error: false,
            seen,
        }
    }

    fn error(text: String) -> Self {
        Self {
            text,
            is_error: true,
            seen: Vec::new(),
        }
    }
}
