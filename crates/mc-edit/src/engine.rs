//! The LinePatch pipeline: parse → load → resolve → registers → plan → stage → write → record → render.

use std::collections::{BTreeSet, HashSet};

use mc_core::{ErrorKind, PathKey, Tag, VersionId};
use mc_fs::ResolvedPath;
use mc_patch::Patch;
use mc_store::{Eol, NoopVerdict, Normalized, Origin, RecordOutcome, Store, payload_hash};
use mc_text::{ReadHeader, format_header, render_preview};

use crate::files::{self, Done, FileSlot, Load};
use crate::plan::{self, Plan};
use crate::resolve::{self, Env, RKind, ROp, RemapInfo, SectionOut, Source, Whole};
use crate::{
    EditCtx, EditError, EditOutcome, FailKind, FileChange, FileReport, Ledger, PatchInput, Recovery, Status,
    WrittenFile, messages, syntaxck,
};

#[derive(Default)]
pub(crate) struct SlotWork {
    ops: Vec<ROp>,
    whole: Vec<Whole>,
    remaps: Vec<RemapInfo>,
    create: bool,
    sections: usize,
}

pub(crate) struct Staged {
    pub slot: usize,
    pub plan: Option<Plan>,
    pub rem: bool,
    pub mv: Option<ResolvedPath>,
    pub noop: bool,
}

/// Run one LinePatch call. Nothing is written unless every section resolves, validates and stages.
pub fn apply(ctx: &mut EditCtx<'_>, input: PatchInput<'_>) -> EditOutcome {
    let mut ledger = Ledger::default();
    let (patch, payload) = match input {
        PatchInput::Text(t) => (mc_patch::parse(t), payload_hash(t.as_bytes())),
        PatchInput::Json(j) => match mc_patch::parse_json(j) {
            Ok(p) => (p, payload_hash(j.as_bytes())),
            Err(e) => {
                let msg = format!("Error[parse] tool arguments: {e}; send {{\"input\": \"<patch>\"}}.");
                return EditOutcome::failed(vec![EditError::new(ErrorKind::Parse, None, msg)], ledger);
            }
        },
        PatchInput::Parsed(p) => {
            let h = payload_hash(format!("{:?}", p.sections).as_bytes());
            (p, h)
        }
    };
    run(ctx, patch, payload, &mut ledger)
}

fn run(ctx: &mut EditCtx<'_>, patch: Patch, payload: u64, ledger: &mut Ledger) -> EditOutcome {
    ledger
        .recoveries
        .extend(patch.all_warnings().map(|w| Recovery::Parse(w.kind)));
    if !patch.is_ok() {
        let errors = patch
            .errors
            .iter()
            .map(|e| EditError::new(ErrorKind::Parse, None, e.message.clone()))
            .collect();
        return EditOutcome::failed(errors, std::mem::take(ledger));
    }
    if patch.sections.is_empty() {
        let e = EditError::new(ErrorKind::Parse, None, mc_patch::messages::parse(1, ""));
        return EditOutcome::failed(vec![e], std::mem::take(ledger));
    }
    ledger.sections = patch.sections.len() as u32;
    ledger.ops = patch.sections.iter().map(|s| s.ops.len() as u32).sum();

    // Load every path once (same-path sections share one slot).
    let mut slots: Vec<FileSlot> = Vec::new();
    let mut sec_slot = Vec::with_capacity(patch.sections.len());
    for s in &patch.sections {
        let key = files::resolve(ctx.fs, &s.path, ctx.options.policy)
            .map(|r| r.key)
            .unwrap_or_else(|_| PathKey(s.path.clone()));
        let idx = match slots.iter().position(|sl| sl.key == key) {
            Some(i) => i,
            None => {
                slots.push(files::load(ctx.fs, ctx.store, &s.path, &ctx.options));
                slots.len() - 1
            }
        };
        sec_slot.push(idx);
    }

    // Resolve sections into current coordinates.
    let mut work: Vec<SlotWork> = slots.iter().map(|_| SlotWork::default()).collect();
    let mut errors: Vec<EditError> = Vec::new();
    let mut reveals: Revealed = Vec::new();
    {
        let env = Env {
            store: &*ctx.store,
            opts: &ctx.options,
        };
        let mut failed_reported: HashSet<usize> = HashSet::new();
        let mut order = 0;
        for (si, s) in patch.sections.iter().enumerate() {
            let slot_i = sec_slot[si];
            let slot = &slots[slot_i];
            let first = order;
            order += s.ops.len();
            if matches!(slot.load, Load::Failed(_)) && !failed_reported.insert(slot_i) {
                continue;
            }
            let out = resolve::resolve_section(&env, slot, s, first);
            errors.extend(out.errors);
            reveals.extend(out.reveals.into_iter().map(|(v, r)| (slot.key.clone(), v, r)));
            let w = &mut work[slot_i];
            ledger.remapped_ops += out.ops.iter().filter(|o| o.remapped_from.is_some()).count() as u32;
            w.ops.extend(out.ops);
            w.whole.extend(out.whole);
            w.remaps.extend(out.remap);
            w.create |= out.create;
            w.sections += 1;
        }
    }

    let mut named_registers: Vec<(String, Vec<String>)> = Vec::new();
    if errors.is_empty() {
        let (errs, named) = fill_registers(&slots, &mut work, &*ctx.store);
        errors.extend(errs);
        named_registers = named;
    }

    // Plan every file.
    let mut staged: Vec<Staged> = Vec::new();
    if errors.is_empty() {
        for (i, slot) in slots.iter().enumerate() {
            let w = &mut work[i];
            if w.sections == 0 {
                continue;
            }
            match stage_slot(ctx, slot, i, w, &slots) {
                Ok((st, revealed)) => {
                    reveals.extend(revealed);
                    staged.push(st);
                }
                Err((errs, revealed)) => {
                    errors.extend(errs);
                    reveals.extend(revealed);
                }
            }
        }
    }

    // No-ops (§7.3.3 rule 7).
    if errors.is_empty() && staged.iter().any(|s| s.noop) {
        if staged.len() == 1 {
            let slot = &slots[staged[0].slot];
            match ctx.store.note_noop(&slot.key, payload) {
                NoopVerdict::Diagnostic { .. } => {
                    let text = messages::no_change(&slot.display);
                    return EditOutcome {
                        status: Status::NoChange,
                        text: text.clone(),
                        files: vec![FileReport {
                            path: slot.display.clone(),
                            text,
                            warnings: Vec::new(),
                        }],
                        errors: Vec::new(),
                        warnings: Vec::new(),
                        ledger: std::mem::take(ledger),
                        written: Vec::new(),
                    };
                }
                NoopVerdict::Reject { .. } => errors.push(EditError::new(
                    ErrorKind::NoChange,
                    Some(&slot.display),
                    messages::no_change_hard(&slot.display),
                )),
            }
        } else {
            for s in staged.iter().filter(|s| s.noop) {
                let slot = &slots[s.slot];
                errors.push(EditError::new(
                    ErrorKind::NoChange,
                    Some(&slot.display),
                    messages::no_change(&slot.display),
                ));
            }
        }
    }

    if !errors.is_empty() {
        for (key, v, ranges) in &reveals {
            ledger.revealed_lines += ranges.iter().map(|(a, b)| b - a + 1).sum::<u32>();
            let _ = ctx.store.mark_seen(key, *v, ranges);
        }
        let mut seen = HashSet::new();
        errors.retain(|e| seen.insert(e.message.clone()));
        return EditOutcome::failed(errors, std::mem::take(ledger));
    }

    // Write everything; undo on the first failure.
    let mut done: Vec<Done> = Vec::new();
    for s in &staged {
        let slot = &slots[s.slot];
        if let Err(os) = write_one(ctx, slot, s, &mut done) {
            files::rollback(ctx.fs, done);
            let e = EditError::new(
                ErrorKind::WriteFailed,
                Some(&slot.display),
                messages::write_failed(&slot.display, &os),
            );
            return EditOutcome::failed(vec![e], std::mem::take(ledger));
        }
    }

    // Record versions and seen lines, render results.
    let mut reports: Vec<FileReport> = Vec::new();
    let mut written: Vec<WrittenFile> = Vec::new();
    let mut all_warnings: Vec<String> = Vec::new();
    for (k, s) in staged.iter().enumerate() {
        let slot = &slots[s.slot];
        let mut warnings: Vec<String> = Vec::new();
        if k == 0 {
            warnings.extend(patch.warnings.iter().map(|w| w.text.clone()));
        }
        for (si, sec) in patch.sections.iter().enumerate() {
            if sec_slot[si] == s.slot {
                warnings.extend(sec.warnings.iter().map(|w| w.text.clone()));
            }
        }
        for r in &work[s.slot].remaps {
            warnings.push(messages::remapped(r.from, &r.offsets));
            ledger.recoveries.push(Recovery::Remapped);
        }
        let mut text = if s.rem {
            ctx.store.remove_path(&slot.key);
            let (before_bytes, before_tag, before_version) = match slot.cur() {
                Some(current) => (Some(current.original.clone()), Some(current.tag), Some(current.id)),
                None => (None, None, None),
            };
            written.push(WrittenFile {
                path: slot.key.clone(),
                change: FileChange::Removed,
                tag: None,
                version: None,
                lines: 0,
                before_bytes,
                after_bytes: None,
                before_tag,
                before_version,
            });
            format!("{}\n", messages::removed(&slot.display))
        } else {
            let Some(p) = s.plan.as_ref() else { continue };
            warnings.extend(p.warnings.iter().cloned());
            ledger.recoveries.extend(p.recoveries.iter().cloned());
            record_and_render(ctx, slot, s, p, &work[s.slot], &mut written)
        };
        if !warnings.is_empty() {
            text.push_str("Warnings:\n");
            for w in &warnings {
                text.push_str(w);
                text.push('\n');
            }
        }
        all_warnings.extend(warnings.iter().cloned());
        reports.push(FileReport {
            path: slot.display.clone(),
            text,
            warnings,
        });
    }
    for (name, rows) in named_registers {
        let _ = ctx.store.set_register(&name, rows);
    }
    let text = reports
        .iter()
        .map(|r| r.text.as_str())
        .collect::<String>()
        .trim_end_matches('\n')
        .to_owned();
    EditOutcome {
        status: Status::Ok,
        text,
        files: reports,
        errors: Vec::new(),
        warnings: all_warnings,
        ledger: std::mem::take(ledger),
        written,
    }
}

type Revealed = Vec<(PathKey, VersionId, Vec<(u32, u32)>)>;

/// Whole-file op checks, the plan, and the parse-regression check for one file.
fn stage_slot(
    ctx: &EditCtx<'_>,
    slot: &FileSlot,
    index: usize,
    w: &mut SlotWork,
    slots: &[FileSlot],
) -> Result<(Staged, Revealed), (Vec<EditError>, Revealed)> {
    let path = slot.display.as_str();
    if w.whole.len() > 1 {
        let label = |x: &Whole| match x {
            Whole::Rem { label } | Whole::Mv { label, .. } => label.clone(),
        };
        let e = EditError::new(
            ErrorKind::Overlap,
            Some(path),
            messages::overlap(&label(&w.whole[0]), &label(&w.whole[1])),
        );
        return Err((vec![e], Vec::new()));
    }
    let rem = matches!(w.whole.first(), Some(Whole::Rem { .. }));
    if rem {
        return Ok((
            Staged {
                slot: index,
                plan: None,
                rem: true,
                mv: None,
                noop: false,
            },
            Vec::new(),
        ));
    }
    let mv = match w.whole.first() {
        Some(Whole::Mv { dest, .. }) => Some(resolve_dest(ctx, dest, slots).map_err(|e| (vec![e], Vec::new()))?),
        _ => None,
    };
    let (lines, fnl) = match slot.cur() {
        Some(c) => (c.lines.as_slice(), c.final_newline),
        None => (&[][..], false),
    };
    let remapped: Vec<(Tag, (u32, u32))> = w
        .ops
        .iter()
        .filter_map(|o| o.remapped_from.map(|t| (t, o.auth)))
        .collect();
    let ops = std::mem::take(&mut w.ops);
    let mut p =
        plan::plan(path, lines, fnl, w.create, ops, ctx.options.max_expanded_lines).map_err(|e| (e, Vec::new()))?;

    if ctx.options.syntax_checks
        && p.changed
        && let Some(lang) = slot.lang
    {
        let old_text = slot.cur().map(|c| c.lf.as_str()).unwrap_or("");
        let new_text = join_lf(&p.lines, p.final_newline);
        if let Some((line, col)) = syntaxck::introduced_error(old_text, &new_text, lang) {
            if let (Some(&(tag, _)), Some(cur), Some(remap)) = (remapped.first(), slot.cur(), w.remaps.first()) {
                // Remapped edits must not break a file that parsed: refuse instead of warning.
                let ranges: Vec<(u32, u32)> = remapped
                    .iter()
                    .filter(|(t, _)| *t == tag)
                    .map(|&(_, (a, b))| (a.max(1), b.max(a.max(1))))
                    .collect();
                let env = Env {
                    store: &*ctx.store,
                    opts: &ctx.options,
                };
                let mut out = SectionOut::default();
                resolve::stale_error(&env, slot, cur, tag, &ranges, Some(&remap.map), &mut out);
                let revealed = out.reveals.into_iter().map(|(v, r)| (slot.key.clone(), v, r)).collect();
                return Err((out.errors, revealed));
            }
            p.warnings.push(messages::parse_introduced(line, col));
            p.recoveries.push(Recovery::ParseRegression);
        }
    }
    let noop = !p.changed && mv.is_none() && !w.create;
    Ok((
        Staged {
            slot: index,
            plan: Some(p),
            rem: false,
            mv,
            noop,
        },
        Vec::new(),
    ))
}

fn resolve_dest(ctx: &EditCtx<'_>, dest: &str, slots: &[FileSlot]) -> Result<ResolvedPath, EditError> {
    let r = files::resolve(ctx.fs, dest, ctx.options.policy)?;
    if let Some(reason) = ctx.fs.is_protected(&r.key) {
        return Err(EditError::new(
            ErrorKind::Protected,
            Some(&r.key.0),
            messages::protected(&r.key.0, reason),
        ));
    }
    if r.abs_path.exists() || slots.iter().any(|s| s.key == r.key) {
        return Err(EditError::new(
            FailKind::Exists,
            Some(&r.key.0),
            messages::mv_exists(&r.key.0),
        ));
    }
    Ok(r)
}

/// Fill register pastes: the latest cut into that register before the paste in authored order, else the first one
/// after it, else (named only) the session register.
fn fill_registers(
    slots: &[FileSlot],
    work: &mut [SlotWork],
    store: &Store,
) -> (Vec<EditError>, Vec<(String, Vec<String>)>) {
    let mut cuts: Vec<(usize, Option<String>, Vec<String>)> = Vec::new();
    for (i, w) in work.iter().enumerate() {
        let lines = slots[i].cur().map(|c| c.lines.as_slice()).unwrap_or(&[]);
        for op in &w.ops {
            if let RKind::Delete { a, b, reg } = &op.kind {
                let s = (*a as usize).saturating_sub(1).min(lines.len());
                let e = (*b as usize).min(lines.len()).max(s);
                cuts.push((op.order, reg.clone(), lines[s..e].to_vec()));
            }
        }
    }
    cuts.sort_by_key(|c| c.0);
    let mut errors = Vec::new();
    for (i, w) in work.iter_mut().enumerate() {
        for op in &mut w.ops {
            let (RKind::Replace { body, .. } | RKind::Insert { body, .. }) = &mut op.kind else {
                continue;
            };
            let Source::Register(reg) = &body.source else {
                continue;
            };
            let found = cuts
                .iter()
                .rev()
                .find(|c| c.1 == *reg && c.0 < op.order)
                .or_else(|| cuts.iter().find(|c| c.1 == *reg && c.0 > op.order))
                .map(|c| c.2.clone())
                .or_else(|| reg.as_deref().and_then(|n| store.register(n)).map(<[String]>::to_vec));
            match found {
                Some(rows) => body.rows = rows,
                None => {
                    let name = reg
                        .as_ref()
                        .map(|n| format!("@{n}"))
                        .unwrap_or_else(|| "the anonymous register".to_owned());
                    errors.push(EditError::new(
                        FailKind::Register,
                        Some(&slots[i].display),
                        messages::register(&name),
                    ));
                }
            }
        }
    }
    let mut named: Vec<(String, Vec<String>)> = Vec::new();
    for (_, reg, rows) in &cuts {
        if let Some(n) = reg {
            named.retain(|(m, _)| m != n);
            named.push((n.clone(), rows.clone()));
        }
    }
    (errors, named)
}

fn restore_bytes(p: &Plan, slot: &FileSlot) -> (Normalized, Vec<u8>) {
    let (eol, bom) = slot.cur().map(|c| (c.eol, c.bom)).unwrap_or((Eol::Lf, false));
    let norm = Normalized {
        lines: p.lines.clone(),
        eol,
        bom,
        final_newline: p.final_newline,
    };
    let bytes = norm.restore();
    (norm, bytes)
}

pub(crate) fn write_one(ctx: &EditCtx<'_>, slot: &FileSlot, s: &Staged, done: &mut Vec<Done>) -> Result<(), String> {
    let original = slot.cur().map(|c| c.original.clone());
    if s.rem {
        ctx.fs
            .delete_file_with_policy(&slot.key.0, ctx.options.policy)
            .map_err(|e| e.to_string())?;
        done.push(Done::Removed {
            abs: slot.abs.clone(),
            original: original.unwrap_or_default(),
        });
        return Ok(());
    }
    let Some(p) = s.plan.as_ref() else { return Ok(()) };
    let (_, bytes) = restore_bytes(p, slot);
    match &s.mv {
        Some(dest) => {
            if original.as_deref() == Some(bytes.as_slice()) && dest.abs_path.parent().is_some_and(|p| p.is_dir()) {
                ctx.fs
                    .rename_file_with_policy(&slot.key.0, &dest.key.0, ctx.options.policy)
                    .map_err(|e| e.to_string())?;
                done.push(Done::Wrote {
                    abs: dest.abs_path.clone(),
                    original: None,
                });
                done.push(Done::Removed {
                    abs: slot.abs.clone(),
                    original: original.unwrap_or_default(),
                });
                return Ok(());
            }
            files::write(ctx.fs, &dest.key, &bytes, ctx.options.policy)?;
            done.push(Done::Wrote {
                abs: dest.abs_path.clone(),
                original: None,
            });
            ctx.fs
                .delete_file_with_policy(&slot.key.0, ctx.options.policy)
                .map_err(|e| e.to_string())?;
            done.push(Done::Removed {
                abs: slot.abs.clone(),
                original: original.unwrap_or_default(),
            });
        }
        None => {
            files::write(ctx.fs, &slot.key, &bytes, ctx.options.policy)?;
            done.push(Done::Wrote {
                abs: slot.abs.clone(),
                original,
            });
        }
    }
    Ok(())
}

/// Record the new version (seen = carried ∪ preview rows ∪ body rows) and render its result block.
pub(crate) fn record_and_render(
    ctx: &mut EditCtx<'_>,
    slot: &FileSlot,
    s: &Staged,
    p: &Plan,
    w: &SlotWork,
    written: &mut Vec<WrittenFile>,
) -> String {
    let carried = carried_seen(ctx.store, slot, &w.remaps, p);
    let (before_bytes, before_tag, before_version) = match slot.cur() {
        Some(current) => (Some(current.original.clone()), Some(current.tag), Some(current.id)),
        None => (None, None, None),
    };
    let (norm, bytes) = restore_bytes(p, slot);
    let target = s.mv.as_ref().map(|d| d.key.clone()).unwrap_or_else(|| slot.key.clone());
    if s.mv.is_some() {
        ctx.store.rename_path(&slot.key, target.clone());
    } else if w.create {
        ctx.store.remove_path(&target);
    }
    let exact = slot
        .cur()
        .map(|cur| (cur.id, mc_store::LineMap::from_line_mapping(&p.map)));
    let outcome = ctx.store.record_normalized_with_map(
        target.clone(),
        &norm,
        Origin::OwnEdit { call: ctx.call },
        bytes.len() as u64,
        exact,
    );
    let ids = match outcome {
        RecordOutcome::Stored { id, tag } | RecordOutcome::Unchanged { id, tag } => Some((id, tag)),
        RecordOutcome::TagOnly { id, tag, .. } => Some((id, tag)),
        RecordOutcome::Untagged => None,
    };
    let n = p.lines.len() as u32;
    let change = if w.create {
        FileChange::Created
    } else if s.mv.is_some() {
        FileChange::Moved { from: slot.key.clone() }
    } else {
        FileChange::Modified
    };
    written.push(WrittenFile {
        path: target.clone(),
        change: change.clone(),
        tag: ids.map(|(_, t)| t),
        version: ids.map(|(id, _)| id),
        lines: n,
        before_bytes,
        after_bytes: Some(bytes),
        before_tag,
        before_version,
    });
    let Some((id, tag)) = ids else {
        return format!("[{}] ok\n", target.0);
    };
    let header = ReadHeader {
        path: &target.0,
        tag,
        eol: norm.eol,
    };
    let mut seen: BTreeSet<u32> = carried;
    for &(a, b) in &p.written {
        seen.extend(a..=b);
    }
    let mut truncated = Vec::new();
    let text = if w.create {
        seen.extend(1..=n);
        format!("{}\n", format_header(&header, Some(&messages::created(n))))
    } else {
        let status = match &change {
            FileChange::Moved { from } => messages::moved(&from.0),
            _ => "ok".to_owned(),
        };
        let preview = render_preview(&header, Some(&status), &p.lines, &p.edits, ctx.options.max_cols);
        for r in &preview.shown {
            seen.extend(r.start..=r.end);
        }
        truncated = preview.truncated;
        preview.text
    };
    let ranges = resolve::runs(seen.into_iter().filter(|&l| l >= 1 && l <= n));
    let _ = ctx.store.mark_displayed(&target, id, &ranges, &truncated);
    ctx.store.note_edit(&target);
    text
}

/// Lines visible before the edit (in the current version, or in a remapped-from version) carried to new numbering.
fn carried_seen(store: &Store, slot: &FileSlot, remaps: &[RemapInfo], p: &Plan) -> BTreeSet<u32> {
    let mut out = BTreeSet::new();
    let Some(cur) = slot.cur() else { return out };
    let to_new = |l: u32| p.map.get((l as usize).wrapping_sub(1)).copied().filter(|&n| n > 0);
    if let Some(v) = store.version(&slot.key, cur.id)
        && !v.forgotten
    {
        for &(a, b) in v.seen.ranges() {
            out.extend((a..=b).filter_map(to_new));
        }
    }
    for r in remaps {
        if let Some(v) = store.version(&slot.key, r.from_id)
            && !v.forgotten
        {
            for &(a, b) in v.seen.ranges() {
                out.extend((a..=b).filter_map(|l| r.map.map_line(l)).filter_map(to_new));
            }
        }
    }
    out
}

pub(crate) fn join_lf(lines: &[String], final_newline: bool) -> String {
    let mut s = lines.join("\n");
    if final_newline && !lines.is_empty() {
        s.push('\n');
    }
    s
}
