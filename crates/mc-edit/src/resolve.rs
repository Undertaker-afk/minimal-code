//! Tag resolution, remapping and the §8.4 safety checks, then the seen-line check.
//!
//! Output ops are in the *current* version's coordinates. Every check is a function of the tagged snapshot, the
//! current snapshot, the composed line map and the ops.

use std::collections::{BTreeSet, HashSet};

use mc_core::{ErrorKind, Tag, VersionId};
use mc_patch::{Loc, Op, Reg, Section, TagRef};
use mc_store::{AnchorLoc, LineMap, Store};
use mc_syntax::Lang;
use mc_text::{DEFAULT_MAX_COLS, LineRange, format_read_row, merge_ranges};

use crate::files::{Cur, FileSlot, Load};
use crate::{EditError, EditOptions, FailKind, messages};

/// Where a body comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// Rows the model wrote.
    Model,
    /// A register paste (`None` = the anonymous register); rows are filled later.
    Register(Option<String>),
}

#[derive(Clone, Debug)]
pub(crate) struct Body {
    pub rows: Vec<String>,
    pub source: Source,
}

/// A resolved op, in current coordinates.
#[derive(Clone, Debug)]
pub(crate) enum RKind {
    Replace {
        a: u32,
        b: u32,
        body: Body,
    },
    /// `reg`: `None` = anonymous register.
    Delete {
        a: u32,
        b: u32,
        reg: Option<String>,
    },
    /// Insert into the gap after current line `gap` (`0` = file head).
    Insert {
        gap: u32,
        body: Body,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct ROp {
    /// Global authored order across the whole call.
    pub order: usize,
    /// Canonical op line as authored (`PUT 3.=5:`), for messages.
    pub label: String,
    /// Authored span in the tagged version (a gap after `g` is `(g, g + 1)`).
    pub auth: (u32, u32),
    pub kind: RKind,
    /// `Some(tag)` when this op was remapped from an older version.
    pub remapped_from: Option<Tag>,
}

/// `REM` / `MV DEST`.
#[derive(Clone, Debug)]
pub(crate) enum Whole {
    Rem { label: String },
    Mv { dest: String, label: String },
}

#[derive(Clone, Debug)]
pub(crate) struct RemapInfo {
    pub from: Tag,
    pub from_id: VersionId,
    pub offsets: Vec<i64>,
    pub map: LineMap,
}

#[derive(Debug, Default)]
pub(crate) struct SectionOut {
    pub ops: Vec<ROp>,
    pub whole: Vec<Whole>,
    pub errors: Vec<EditError>,
    /// Lines shown in error evidence: `(version, ranges)` to mark seen.
    pub reveals: Vec<(VersionId, Vec<(u32, u32)>)>,
    pub remap: Option<RemapInfo>,
    pub create: bool,
}

/// Inputs shared by every section of a call.
pub(crate) struct Env<'a> {
    pub store: &'a Store,
    pub opts: &'a EditOptions,
}

impl Env<'_> {
    fn max_cols(&self) -> usize {
        if self.opts.max_cols == 0 {
            DEFAULT_MAX_COLS
        } else {
            self.opts.max_cols
        }
    }
}

/// An anchor in the tagged version.
#[derive(Copy, Clone, Debug)]
enum Anch {
    Range { a: u32, b: u32, block: bool },
    Gap(u32),
}

enum AnchErr {
    OutOfRange,
    NoBlock(u32),
}

pub(crate) fn resolve_section(env: &Env<'_>, slot: &FileSlot, section: &Section, first_order: usize) -> SectionOut {
    let path = slot.display.as_str();
    let mut out = SectionOut::default();
    match (&section.tag, &slot.load) {
        (_, Load::Failed(e)) => out.errors.push(e.clone()),
        (TagRef::New, Load::Existing(cur)) => out.errors.push(EditError::new(
            FailKind::Exists,
            Some(path),
            messages::exists(path, cur.tag),
        )),
        (TagRef::New, Load::Missing { .. }) => resolve_create(slot, section, first_order, &mut out),
        (_, Load::Missing { suggestion }) => out.errors.push(EditError::new(
            ErrorKind::FileNotFound,
            Some(path),
            messages::file_not_found(path, suggestion),
        )),
        (TagRef::Missing | TagRef::Placeholder(_), Load::Existing(cur)) => out.errors.push(EditError::new(
            ErrorKind::MissingTag,
            Some(path),
            messages::missing_tag(path, cur.tag),
        )),
        (TagRef::Hex(tag), Load::Existing(cur)) => resolve_hex(env, slot, cur, *tag, section, first_order, &mut out),
    }
    out
}

fn resolve_create(slot: &FileSlot, section: &Section, first_order: usize, out: &mut SectionOut) {
    out.create = true;
    for (i, op) in section.ops.iter().enumerate() {
        let label = op.node.to_string();
        let order = first_order + i;
        let gap_ok = |loc: &Loc| matches!(loc, Loc::Eof | Loc::Before(0 | 1) | Loc::After(0));
        let body = match &op.node {
            Op::Put { loc, body } if gap_ok(loc) => Body {
                rows: body.clone(),
                source: Source::Model,
            },
            Op::Paste { loc, reg } if gap_ok(loc) => Body {
                rows: Vec::new(),
                source: Source::Register(reg_name(Some(reg))),
            },
            _ => {
                out.errors.push(EditError::new(
                    ErrorKind::OutOfRange,
                    Some(&slot.display),
                    messages::out_of_range(&slot.display, "NEW", 0, &label),
                ));
                continue;
            }
        };
        out.ops.push(ROp {
            order,
            label,
            auth: (0, 1),
            kind: RKind::Insert { gap: 0, body },
            remapped_from: None,
        });
    }
}

fn reg_name(reg: Option<&Reg>) -> Option<String> {
    match reg {
        Some(Reg::Named(n)) => Some(n.clone()),
        Some(Reg::Anon) | None => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn resolve_hex(
    env: &Env<'_>,
    slot: &FileSlot,
    cur: &Cur,
    tag: Tag,
    section: &Section,
    first_order: usize,
    out: &mut SectionOut,
) {
    let path = slot.display.as_str();
    let store = env.store;
    let Some(cur_version) = store.version(&slot.key, cur.id) else {
        return;
    };
    let Some(v_tag) = store.version_by_tag(&slot.key, tag) else {
        unknown_tag(env, slot, cur, tag, section, out);
        return;
    };
    let direct = v_tag.id == cur.id;
    let n_cur = cur.lines.len() as u32;
    let tag_owned;
    let (tag_lines, tag_text): (Vec<&str>, &str) = if direct {
        (cur.lines.iter().map(String::as_str).collect(), cur.lf.as_str())
    } else if v_tag.snap.text_retained {
        tag_owned = v_tag.snap.clone();
        (tag_owned.lines(), &tag_owned.text)
    } else {
        stale_error(env, slot, cur, tag, &[(1, n_cur.max(1))], None, out);
        return;
    };
    let n_tag = tag_lines.len() as u32;
    let map = if direct {
        None
    } else {
        match store.line_map_between(&slot.key, v_tag.id, cur.id) {
            Ok(m) => Some(m),
            Err(_) => {
                stale_error(env, slot, cur, tag, &[(1, n_tag.max(1))], None, out);
                return;
            }
        }
    };
    let syntax = env.opts.syntax_checks;
    let lang = slot.lang;

    let mut resolved: Vec<(ROp, Vec<(u32, u32)>)> = Vec::new();
    let mut stale: Vec<(u32, u32)> = Vec::new();
    let mut offsets: BTreeSet<i64> = BTreeSet::new();
    for (i, op) in section.ops.iter().enumerate() {
        let order = first_order + i;
        let label = op.node.to_string();
        let loc = match &op.node {
            Op::Rem => {
                if !direct {
                    stale.push(changed_span(map.as_ref(), n_tag, n_cur));
                }
                out.whole.push(Whole::Rem { label });
                continue;
            }
            Op::Mv { dest } => {
                out.whole.push(Whole::Mv {
                    dest: dest.clone(),
                    label,
                });
                continue;
            }
            Op::Put { loc, .. } | Op::Cut { loc, .. } | Op::Paste { loc, .. } => *loc,
        };
        let (anch, touched) = match authored_anchor(loc, n_tag, tag_text, lang) {
            Ok(x) => x,
            Err(AnchErr::OutOfRange) => {
                out.errors.push(EditError::new(
                    ErrorKind::OutOfRange,
                    Some(path),
                    messages::out_of_range(path, &tag.to_string(), n_tag, &label),
                ));
                continue;
            }
            Err(AnchErr::NoBlock(n)) => {
                out.errors.push(EditError::new(
                    FailKind::NoBlock,
                    Some(path),
                    messages::no_block(path, tag, n),
                ));
                continue;
            }
        };
        if matches!(op.node, Op::Cut { .. }) && matches!(anch, Anch::Gap(_)) {
            out.errors.push(EditError::new(
                ErrorKind::OutOfRange,
                Some(path),
                messages::out_of_range(path, &tag.to_string(), n_tag, &label),
            ));
            continue;
        }
        let auth = match anch {
            Anch::Range { a, b, .. } => (a, b),
            Anch::Gap(g) => (g, g + 1),
        };
        // Map to current coordinates.
        let cur_anch = match &map {
            None => anch,
            Some(map) => {
                let body = match &op.node {
                    Op::Put { body, .. } => Some(body.as_slice()),
                    _ => None,
                };
                match remap_anchor(map, anch, n_tag, cur, lang, syntax, tag_text, body) {
                    Some(c) => c,
                    None => {
                        stale.push((auth.0.max(1), auth.1.min(n_tag).max(auth.0.max(1))));
                        continue;
                    }
                }
            }
        };
        if map.is_some() {
            let (from, to) = match (anch, cur_anch) {
                (Anch::Range { a, .. }, Anch::Range { a: a2, .. }) => (a, a2),
                (Anch::Gap(g), Anch::Gap(g2)) => (g, g2),
                _ => (0, 0),
            };
            offsets.insert(i64::from(to) - i64::from(from));
        }
        let kind = build_kind(&op.node, cur_anch);
        resolved.push((
            ROp {
                order,
                label,
                auth,
                kind,
                remapped_from: map.as_ref().map(|_| tag),
            },
            touched,
        ));
    }

    if !stale.is_empty() {
        stale_error(env, slot, cur, tag, &stale, map.as_ref(), out);
        return;
    }
    if !out.errors.is_empty() {
        return;
    }

    if env.opts.enforce_seen {
        let visible = |l: u32| {
            v_tag.line_visible(l)
                || map
                    .as_ref()
                    .and_then(|m| m.map_line(l))
                    .is_some_and(|l2| cur_version.line_visible(l2))
        };
        let mut unseen: BTreeSet<u32> = BTreeSet::new();
        for (_, touched) in &resolved {
            for &(s, e) in touched {
                for l in s..=e {
                    if l >= 1 && l <= n_tag && !visible(l) {
                        unseen.insert(l);
                    }
                }
            }
        }
        if !unseen.is_empty() {
            let ranges = runs(unseen.iter().copied());
            let (rows, shown) = render_rows(&tag_lines, &ranges, env.max_cols());
            let mut message = messages::unseen(path, tag, &ranges);
            message.push('\n');
            message.push_str(&rows);
            message.push_str(messages::UNSEEN_TAIL);
            out.errors.push(EditError::new(ErrorKind::Unseen, Some(path), message));
            out.reveals.push((v_tag.id, shown));
            return;
        }
    }

    if let Some(map) = map {
        out.remap = Some(RemapInfo {
            from: tag,
            from_id: v_tag.id,
            offsets: offsets.into_iter().collect(),
            map,
        });
    }
    out.ops.extend(resolved.into_iter().map(|(op, _)| op));
}

fn build_kind(op: &Op, anch: Anch) -> RKind {
    let model = |rows: &Vec<String>| Body {
        rows: rows.clone(),
        source: Source::Model,
    };
    let paste = |reg: &Reg| Body {
        rows: Vec::new(),
        source: Source::Register(reg_name(Some(reg))),
    };
    match (op, anch) {
        (Op::Put { body, .. }, Anch::Range { a, b, .. }) => RKind::Replace {
            a,
            b,
            body: model(body),
        },
        (Op::Put { body, .. }, Anch::Gap(gap)) => RKind::Insert { gap, body: model(body) },
        (Op::Paste { reg, .. }, Anch::Range { a, b, .. }) => RKind::Replace { a, b, body: paste(reg) },
        (Op::Paste { reg, .. }, Anch::Gap(gap)) => RKind::Insert { gap, body: paste(reg) },
        (Op::Cut { reg, .. }, Anch::Range { a, b, .. }) => RKind::Delete {
            a,
            b,
            reg: reg_name(reg.as_ref()),
        },
        // Rejected before this point (cut of a gap, whole-file ops).
        (_, Anch::Range { a, b, .. }) => RKind::Delete { a, b, reg: None },
        (_, Anch::Gap(gap)) => RKind::Insert {
            gap,
            body: Body {
                rows: Vec::new(),
                source: Source::Model,
            },
        },
    }
}

/// Why a block opener did not resolve to an extent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockFailure {
    /// The opener line is `0` or past the end of the file.
    OutOfRange,
    /// No syntax support for the file, a parse failure, or no block opens on that line.
    NoBlock,
}

/// Last line of the block opened on line `opener` of `text` (`n` lines). `path` picks the language.
/// The edit engine and the streaming preview both resolve `Block`/`AfterBlock` through this function.
pub fn block_extent(path: &str, text: &str, n: u32, opener: u32) -> Result<u32, BlockFailure> {
    block_end_for(Lang::from_path(path), text, n, opener)
}

fn block_end_for(lang: Option<Lang>, text: &str, n: u32, o: u32) -> Result<u32, BlockFailure> {
    if o == 0 || o > n {
        return Err(BlockFailure::OutOfRange);
    }
    lang.and_then(|l| mc_syntax::block_end(text, l, o))
        .filter(|&e| e >= o && e <= n)
        .ok_or(BlockFailure::NoBlock)
}

/// Resolve a location in the tagged version: its anchor and the lines that must have been seen.
fn authored_anchor(loc: Loc, n: u32, text: &str, lang: Option<Lang>) -> Result<(Anch, Vec<(u32, u32)>), AnchErr> {
    let block_end = |o: u32| -> Result<u32, AnchErr> {
        block_end_for(lang, text, n, o).map_err(|e| match e {
            BlockFailure::OutOfRange => AnchErr::OutOfRange,
            BlockFailure::NoBlock => AnchErr::NoBlock(o),
        })
    };
    match loc {
        Loc::Range(a, b) => {
            if a == 0 || a > b || b > n {
                return Err(AnchErr::OutOfRange);
            }
            Ok((Anch::Range { a, b, block: false }, vec![(a, b)]))
        }
        Loc::Block(o) => {
            let e = block_end(o)?;
            Ok((
                Anch::Range {
                    a: o,
                    b: e,
                    block: true,
                },
                vec![(o, e)],
            ))
        }
        Loc::AfterBlock(o) => {
            let e = block_end(o)?;
            Ok((Anch::Gap(e), vec![(o, o), (e, e)]))
        }
        Loc::Before(k) => {
            let k = k.max(1);
            if k > n.max(1) {
                return Err(AnchErr::OutOfRange);
            }
            let touched = if k <= n { vec![(k, k)] } else { Vec::new() };
            Ok((Anch::Gap(k - 1), touched))
        }
        Loc::After(k) => {
            if k > n {
                return Err(AnchErr::OutOfRange);
            }
            let touched = if k >= 1 { vec![(k, k)] } else { Vec::new() };
            Ok((Anch::Gap(k), touched))
        }
        Loc::Eof => {
            let touched = if n >= 1 { vec![(n, n)] } else { Vec::new() };
            Ok((Anch::Gap(n), touched))
        }
    }
}

/// Map an anchor through `map` and run the safety checks. `None` = not provably safe.
#[allow(clippy::too_many_arguments)]
fn remap_anchor(
    map: &LineMap,
    anch: Anch,
    n_tag: u32,
    cur: &Cur,
    lang: Option<Lang>,
    syntax: bool,
    tag_text: &str,
    body: Option<&[String]>,
) -> Option<Anch> {
    let n_cur = cur.lines.len() as u32;
    let mapped = match anch {
        Anch::Range { a, b, block } => {
            let m = map
                .check_anchor(AnchorLoc::Range { start: a, end: b }, n_tag, n_cur)
                .ok()?;
            if block {
                // The block must still end where the remapped range ends.
                let l = lang?;
                if mc_syntax::block_end(&cur.lf, l, m.line) != Some(m.end) {
                    return None;
                }
            }
            Anch::Range {
                a: m.line,
                b: m.end,
                block,
            }
        }
        Anch::Gap(g) => {
            let m = map.check_anchor(AnchorLoc::Gap { after: g }, n_tag, n_cur).ok()?;
            Anch::Gap(m.line)
        }
    };
    // Construct identity: the enclosing chain at the anchor line is the same in both versions.
    if syntax && let Some(l) = lang {
        let probe = match anch {
            Anch::Range { a, .. } => a,
            Anch::Gap(g) => g.max(1),
        };
        if probe >= 1 && probe <= n_tag {
            let probe2 = map.map_line(probe)?;
            if mc_syntax::enclosing_chain(tag_text, l, probe) != mc_syntax::enclosing_chain(&cur.lf, l, probe2) {
                return None;
            }
        }
    }
    // Authored-lines heuristic: a body aimed at the current lines at the authored numbers.
    if let (Some(body), Anch::Range { a, b, .. }, Anch::Range { a: a2, b: b2, .. }) = (body, anch, mapped)
        && a != a2
        && aimed_at_authored(body, &cur.lines, (a, b), (a2, b2))
    {
        return None;
    }
    Some(mapped)
}

/// omp's constants: kept-share ≥ 0.5 at the authored numbers and a margin ≥ 0.3 over the remap target.
pub(crate) fn aimed_at_authored(body: &[String], cur: &[String], authored: (u32, u32), target: (u32, u32)) -> bool {
    let rows: Vec<&str> = body.iter().map(|r| r.trim()).filter(|r| !r.is_empty()).collect();
    if rows.is_empty() {
        return false;
    }
    let window = |(s, e): (u32, u32)| -> HashSet<&str> {
        (s..=e)
            .filter_map(|l| cur.get((l as usize).wrapping_sub(1)))
            .map(|t| t.trim())
            .filter(|t| !t.is_empty())
            .collect()
    };
    let share = |set: &HashSet<&str>| rows.iter().filter(|r| set.contains(**r)).count() as f64 / rows.len() as f64;
    let at_authored = share(&window(authored));
    let at_target = share(&window(target));
    at_authored >= 0.5 && at_authored - at_target >= 0.3
}

/// The span of current lines a `REM` with an old tag would lose (lines not mapped from the tagged version).
fn changed_span(map: Option<&LineMap>, n_tag: u32, n_cur: u32) -> (u32, u32) {
    let Some(map) = map else {
        return (1, n_tag.max(1));
    };
    let mut image = vec![false; n_cur as usize + 1];
    for l in 1..=n_tag {
        if let Some(l2) = map.map_line(l)
            && l2 <= n_cur
        {
            image[l2 as usize] = true;
        }
    }
    let changed: Vec<u32> = (1..=n_cur).filter(|&l| !image[l as usize]).collect();
    match (changed.first(), changed.last()) {
        (Some(&a), Some(&b)) => (a, b),
        _ => (1, n_tag.max(1)),
    }
}

/// `Error[stale]` with a ±3-line window of current lines around each failing anchor (marked seen).
pub(crate) fn stale_error(
    env: &Env<'_>,
    slot: &FileSlot,
    cur: &Cur,
    tag: Tag,
    ranges: &[(u32, u32)],
    map: Option<&LineMap>,
    out: &mut SectionOut,
) {
    let n_cur = cur.lines.len() as u32;
    let windows: Vec<(u32, u32)> = ranges
        .iter()
        .flat_map(|&(a, b)| cap_window(current_window(map, a, b, n_cur)))
        .collect();
    let lines: Vec<&str> = cur.lines.iter().map(String::as_str).collect();
    let (rows, shown) = render_rows(&lines, &windows, env.max_cols());
    let mut ranges: Vec<(u32, u32)> = ranges.to_vec();
    ranges.sort_unstable();
    ranges.dedup();
    let mut message = messages::stale(&slot.display, &ranges, tag, cur.tag);
    message.push('\n');
    message.push_str(&rows);
    message.push_str(&messages::stale_tail(cur.tag));
    out.errors
        .push(EditError::new(ErrorKind::Stale, Some(&slot.display), message));
    out.reveals.push((cur.id, shown));
}

/// The current region corresponding to tagged lines `a..=b`, plus 3 lines of context each side.
fn current_window(map: Option<&LineMap>, a: u32, b: u32, n_cur: u32) -> Option<(u32, u32)> {
    if n_cur == 0 {
        return None;
    }
    let (lo, hi) = match map {
        Some(map) => {
            let lo = (1..a).rev().find_map(|l| map.map_line(l)).unwrap_or(0);
            let hi = (b + 1..b + 1 + 10_000)
                .find_map(|l| map.map_line(l))
                .unwrap_or(n_cur + 1);
            (lo + 1, hi.saturating_sub(1).max(lo + 1))
        }
        None => (a, b),
    };
    let start = lo.saturating_sub(3).max(1).min(n_cur);
    let end = hi.saturating_add(3).min(n_cur).max(start);
    Some((start, end))
}

/// Long windows show their first and last 12 lines.
fn cap_window(w: Option<(u32, u32)>) -> Vec<(u32, u32)> {
    match w {
        None => Vec::new(),
        Some((s, e)) if e - s + 1 > 24 => vec![(s, s + 11), (e - 11, e)],
        Some(w) => vec![w],
    }
}

fn unknown_tag(env: &Env<'_>, slot: &FileSlot, cur: &Cur, tag: Tag, section: &Section, out: &mut SectionOut) {
    let path = slot.display.as_str();
    if let Some(entry) = env.store.provenance_by_tag(&slot.key, tag) {
        stale_error(env, slot, cur, tag, &[(1, entry.line_count.max(1))], None, out);
        return;
    }
    if let Some(other) = env.store.paths_for_tag(tag).first() {
        out.errors.push(EditError::new(
            ErrorKind::OtherFileTag,
            Some(path),
            messages::other_file_tag(tag, &other.0, path, cur.tag),
        ));
        return;
    }
    // Anchored context: the authored numbers read against the current file.
    let n_cur = cur.lines.len() as u32;
    let windows: Vec<(u32, u32)> = section
        .ops
        .iter()
        .filter_map(|op| op.node.loc())
        .filter_map(|loc| {
            let (a, b) = match loc {
                Loc::Range(a, b) => (a, b),
                Loc::Block(n) | Loc::AfterBlock(n) | Loc::Before(n) | Loc::After(n) => (n, n),
                Loc::Eof => (n_cur, n_cur),
            };
            current_window(None, a.max(1), b.max(1), n_cur)
        })
        .flat_map(|w| cap_window(Some(w)))
        .collect();
    let lines: Vec<&str> = cur.lines.iter().map(String::as_str).collect();
    let (rows, shown) = render_rows(&lines, &windows, env.max_cols());
    let mut message = messages::unknown_tag(&tag.to_string(), path, cur.tag);
    if !rows.is_empty() {
        message.push('\n');
        message.push_str(rows.trim_end_matches('\n'));
    }
    out.errors
        .push(EditError::new(ErrorKind::UnknownTag, Some(path), message));
    out.reveals.push((cur.id, shown));
}

/// Sorted line numbers → inclusive runs.
pub(crate) fn runs(lines: impl IntoIterator<Item = u32>) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for l in lines {
        match out.last_mut() {
            Some(last) if last.1 + 1 == l => last.1 = l,
            Some(last) if last.1 >= l => {}
            _ => out.push((l, l)),
        }
    }
    out
}

/// `N:TEXT` rows for `windows` (merged, `…` between gaps). Returns the text (each row ends with `\n`) and the
/// ranges whose rows were shown in full.
pub(crate) fn render_rows(lines: &[&str], windows: &[(u32, u32)], max_cols: usize) -> (String, Vec<(u32, u32)>) {
    let n = lines.len() as u32;
    if windows.is_empty() || n == 0 {
        return (String::new(), Vec::new());
    }
    let ranges: Vec<LineRange> = windows.iter().map(|&(s, e)| LineRange::new(s, e)).collect();
    let merged = merge_ranges(&ranges, n);
    let mut text = String::new();
    let mut shown = Vec::new();
    for (i, r) in merged.iter().enumerate() {
        if i > 0 {
            text.push_str("…\n");
        }
        for l in r.start..=r.end.min(n) {
            let (row, cut) = format_read_row(l, lines[l as usize - 1], max_cols);
            text.push_str(&row);
            text.push('\n');
            if !cut {
                shown.push(l);
            }
        }
    }
    (text, runs(shown))
}
