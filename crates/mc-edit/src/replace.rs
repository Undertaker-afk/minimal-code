//! `replace` fallback mode (§7.3.6, §8.7): `{path, old_string, new_string, replace_all?}` with a matching cascade
//! exact → trailing-whitespace → indentation-flexible → `N:`-prefix stripped → unicode punctuation. Every stage
//! must find a unique match (unless `replace_all`); the first stage that finds several fails the call with all
//! candidate line numbers. Results share the LinePatch shapes.

use mc_core::ErrorKind;
use mc_store::{LineMap, NoopVerdict, Normalized, payload_hash};
use mc_text::PreviewEdit;

use crate::engine::{self, SlotWork, Staged};
use crate::files::{self, Done, Load};
use crate::plan::Plan;
use crate::resolve::runs;
use crate::{EditCtx, EditError, EditOutcome, FailKind, FileReport, Ledger, Recovery, Status, messages};

/// One `replace` call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplaceRequest<'a> {
    pub path: &'a str,
    pub old_string: &'a str,
    pub new_string: &'a str,
    pub replace_all: bool,
}

enum Miss {
    None,
    Ambiguous(Vec<u32>),
}

struct Hit {
    lines: Vec<String>,
    final_newline: bool,
    stage: Option<(&'static str, &'static str)>,
}

pub fn replace(ctx: &mut EditCtx<'_>, req: &ReplaceRequest<'_>) -> EditOutcome {
    let mut ledger = Ledger {
        sections: 1,
        ops: 1,
        ..Ledger::default()
    };
    let slot = files::load(ctx.fs, ctx.store, req.path, &ctx.options);
    let path = slot.display.clone();
    let cur = match &slot.load {
        Load::Existing(c) => c.clone(),
        Load::Missing { suggestion } => {
            let e = EditError::new(
                ErrorKind::FileNotFound,
                Some(&path),
                messages::file_not_found(&path, suggestion),
            );
            return EditOutcome::failed(vec![e], ledger);
        }
        Load::Failed(e) => return EditOutcome::failed(vec![e.clone()], ledger),
    };
    let old = req.old_string.replace("\r\n", "\n");
    let new = req.new_string.replace("\r\n", "\n");
    if old.is_empty() {
        let e = EditError::new(FailKind::NoMatch, Some(&path), messages::empty_old(&path));
        return EditOutcome::failed(vec![e], ledger);
    }
    let hit = match cascade(&cur.lines, &cur.lf, cur.final_newline, &old, &new, req.replace_all) {
        Ok(h) => h,
        Err(Miss::None) => {
            let e = EditError::new(FailKind::NoMatch, Some(&path), messages::no_match(&path));
            return EditOutcome::failed(vec![e], ledger);
        }
        Err(Miss::Ambiguous(lines)) => {
            let e = EditError::new(FailKind::Ambiguous, Some(&path), messages::ambiguous(&path, &lines));
            return EditOutcome::failed(vec![e], ledger);
        }
    };
    if hit.lines == cur.lines && hit.final_newline == cur.final_newline {
        let payload = payload_hash(format!("{}\0{}\0{}\0{}", req.path, old, new, req.replace_all).as_bytes());
        return match ctx.store.note_noop(&slot.key, payload) {
            NoopVerdict::Diagnostic { .. } => {
                let text = messages::no_change(&path);
                EditOutcome {
                    status: Status::NoChange,
                    text: text.clone(),
                    files: vec![FileReport {
                        path: path.clone(),
                        text,
                        warnings: Vec::new(),
                    }],
                    errors: Vec::new(),
                    warnings: Vec::new(),
                    ledger,
                    written: Vec::new(),
                }
            }
            NoopVerdict::Reject { .. } => {
                let e = EditError::new(ErrorKind::NoChange, Some(&path), messages::no_change_hard(&path));
                EditOutcome::failed(vec![e], ledger)
            }
        };
    }

    let mut plan = plan_from_diff(&cur.lines, hit.lines, hit.final_newline);
    if let Some((id, stage)) = hit.stage {
        plan.warnings.push(messages::fuzzy(stage));
        plan.recoveries.push(Recovery::Fuzzy(id));
        ledger.recoveries.push(Recovery::Fuzzy(id));
    }
    let staged = Staged {
        slot: 0,
        plan: Some(plan),
        rem: false,
        mv: None,
        noop: false,
    };
    let mut done: Vec<Done> = Vec::new();
    if let Err(os) = engine::write_one(ctx, &slot, &staged, &mut done) {
        files::rollback(ctx.fs, done);
        let e = EditError::new(ErrorKind::WriteFailed, Some(&path), messages::write_failed(&path, &os));
        return EditOutcome::failed(vec![e], ledger);
    }
    let mut written = Vec::new();
    let Some(plan) = staged.plan.as_ref() else {
        return EditOutcome::failed(Vec::new(), ledger);
    };
    let mut text = engine::record_and_render(ctx, &slot, &staged, plan, &SlotWork::default(), &mut written);
    if !plan.warnings.is_empty() {
        text.push_str("Warnings:\n");
        for w in &plan.warnings {
            text.push_str(w);
            text.push('\n');
        }
    }
    let text_out = text.trim_end_matches('\n').to_owned();
    EditOutcome {
        status: Status::Ok,
        text: text_out,
        files: vec![FileReport {
            path,
            text,
            warnings: plan.warnings.clone(),
        }],
        errors: Vec::new(),
        warnings: plan.warnings.clone(),
        ledger,
        written,
    }
}

/// Build a [`Plan`] for a whole-file change from the unchanged-line map.
pub(crate) fn plan_from_diff(old: &[String], new: Vec<String>, final_newline: bool) -> Plan {
    let map = LineMap::from_lines(old, &new);
    let n_new = new.len() as u32;
    let mut image = vec![false; new.len() + 1];
    let mut fwd = vec![0u32; old.len()];
    for l in 1..=old.len() as u32 {
        if let Some(l2) = map.map_line(l).filter(|&x| x >= 1 && x <= n_new) {
            image[l2 as usize] = true;
            fwd[l as usize - 1] = l2;
        }
    }
    let added = runs((1..=n_new).filter(|&l| !image[l as usize]));
    let mut edits: Vec<PreviewEdit> = added
        .iter()
        .map(|&(start, end)| PreviewEdit::Added { start, end })
        .collect();
    let removed = runs((1..=old.len() as u32).filter(|&l| fwd[l as usize - 1] == 0));
    for (_, end) in removed {
        let following = ((end + 1)..=old.len() as u32)
            .find_map(|l| Some(fwd[l as usize - 1]).filter(|&x| x > 0))
            .unwrap_or(n_new + 1);
        edits.push(PreviewEdit::Deleted { following });
    }
    let final_newline = final_newline && !new.is_empty();
    Plan {
        lines: new,
        final_newline,
        edits,
        written: added,
        map: fwd,
        warnings: Vec::new(),
        recoveries: Vec::new(),
        changed: true,
    }
}

fn cascade(lines: &[String], lf: &str, fnl: bool, old: &str, new: &str, all: bool) -> Result<Hit, Miss> {
    match exact(lf, old, new, all) {
        Ok(h) => return Ok(h),
        Err(Miss::Ambiguous(c)) => return Err(Miss::Ambiguous(c)),
        Err(Miss::None) => {}
    }
    match line_stages(lines, fnl, old, new, all) {
        Ok(h) => return Ok(h),
        Err(Miss::Ambiguous(c)) => return Err(Miss::Ambiguous(c)),
        Err(Miss::None) => {}
    }
    if let Some(old2) = strip_line_numbers(old) {
        let new2 = strip_line_numbers(new).unwrap_or_else(|| new.to_owned());
        let hit = match exact(lf, &old2, &new2, all) {
            Err(Miss::None) => line_stages(lines, fnl, &old2, &new2, all),
            other => other,
        };
        match hit {
            Ok(h) => {
                return Ok(Hit {
                    stage: Some(("line_numbers", "N: prefixes stripped")),
                    ..h
                });
            }
            Err(Miss::Ambiguous(c)) => return Err(Miss::Ambiguous(c)),
            Err(Miss::None) => {}
        }
    }
    let old_lines = split(old);
    let new_lines = split(new);
    let norm_old: Vec<String> = old_lines.iter().map(|l| punct(l)).collect();
    let cands = windows(lines, &old_lines, |f, i| punct(f).trim_end() == norm_old[i].trim_end());
    apply_windows(lines, fnl, &cands, old_lines.len(), all, |_| {
        new_lines.iter().map(|l| (*l).to_owned()).collect()
    })
    .map(|(lines, fnl)| Hit {
        lines,
        final_newline: fnl,
        stage: Some(("punctuation", "unicode punctuation normalised")),
    })
}

fn exact(lf: &str, old: &str, new: &str, all: bool) -> Result<Hit, Miss> {
    let starts: Vec<usize> = lf.match_indices(old).map(|(i, _)| i).collect();
    match starts.len() {
        0 => Err(Miss::None),
        1 => Ok(from_text(&lf.replacen(old, new, 1))),
        _ if all => Ok(from_text(&lf.replace(old, new))),
        _ => Err(Miss::Ambiguous(
            starts
                .iter()
                .map(|&i| lf[..i].bytes().filter(|&b| b == b'\n').count() as u32 + 1)
                .collect(),
        )),
    }
}

fn from_text(text: &str) -> Hit {
    let n = Normalized::from_text(text);
    Hit {
        lines: n.lines,
        final_newline: n.final_newline,
        stage: None,
    }
}

/// Trailing-whitespace and indentation-flexible stages.
fn line_stages(lines: &[String], fnl: bool, old: &str, new: &str, all: bool) -> Result<Hit, Miss> {
    let old_lines = split(old);
    let new_lines = split(new);
    if old_lines.is_empty() {
        return Err(Miss::None);
    }
    let cands = windows(lines, &old_lines, |f, i| f.trim_end() == old_lines[i].trim_end());
    match apply_windows(lines, fnl, &cands, old_lines.len(), all, |_| {
        new_lines.iter().map(|l| (*l).to_owned()).collect()
    }) {
        Ok((l, f)) => {
            return Ok(Hit {
                lines: l,
                final_newline: f,
                stage: Some(("trailing_ws", "trailing whitespace ignored")),
            });
        }
        Err(Miss::Ambiguous(c)) => return Err(Miss::Ambiguous(c)),
        Err(Miss::None) => {}
    }
    // Indentation-flexible: a uniform leading-whitespace delta, re-applied to `new_string`.
    let mut cands: Vec<(u32, Delta)> = Vec::new();
    let k = old_lines.len();
    if lines.len() >= k {
        for s in 0..=lines.len() - k {
            if let Some(d) = indent_delta(&lines[s..s + k], &old_lines) {
                cands.push((s as u32 + 1, d));
            }
        }
    }
    let starts: Vec<u32> = cands.iter().map(|c| c.0).collect();
    apply_windows(lines, fnl, &starts, k, all, |s| {
        let d = &cands
            .iter()
            .find(|c| c.0 == s)
            .map(|c| c.1.clone())
            .unwrap_or(Delta::None);
        new_lines.iter().map(|l| d.apply(l)).collect()
    })
    .map(|(l, f)| Hit {
        lines: l,
        final_newline: f,
        stage: Some(("indent", "indentation shifted")),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Delta {
    None,
    Add(String),
    Remove(String),
}

impl Delta {
    fn apply(&self, line: &str) -> String {
        if line.trim().is_empty() {
            return line.to_owned();
        }
        match self {
            Delta::None => line.to_owned(),
            Delta::Add(p) => format!("{p}{line}"),
            Delta::Remove(p) => match line.strip_prefix(p.as_str()) {
                Some(rest) => rest.to_owned(),
                None => line.trim_start().to_owned(),
            },
        }
    }
}

fn leading(s: &str) -> &str {
    &s[..s.len() - s.trim_start().len()]
}

/// The uniform delta that turns `old` into `file`, if any (and if it is not empty).
fn indent_delta(file: &[String], old: &[&str]) -> Option<Delta> {
    let (f0, o0) = file
        .iter()
        .zip(old)
        .find(|(f, o)| !f.trim().is_empty() || !o.trim().is_empty())?;
    let (fi, oi) = (leading(f0), leading(o0));
    let delta = if fi.len() > oi.len() && fi.ends_with(oi) {
        Delta::Add(fi[..fi.len() - oi.len()].to_owned())
    } else if oi.len() > fi.len() && oi.ends_with(fi) {
        Delta::Remove(oi[..oi.len() - fi.len()].to_owned())
    } else {
        return None;
    };
    for (f, o) in file.iter().zip(old) {
        if o.trim().is_empty() {
            if !f.trim().is_empty() {
                return None;
            }
            continue;
        }
        if f.trim_end() != delta.apply(o).trim_end() {
            return None;
        }
    }
    Some(delta)
}

/// 1-based start lines of every window of `old.len()` lines where `eq(file_line, i)` holds for all `i`.
fn windows(lines: &[String], old: &[&str], eq: impl Fn(&str, usize) -> bool) -> Vec<u32> {
    let k = old.len();
    if k == 0 || lines.len() < k {
        return Vec::new();
    }
    (0..=lines.len() - k)
        .filter(|&s| (0..k).all(|i| eq(&lines[s + i], i)))
        .map(|s| s as u32 + 1)
        .collect()
}

fn apply_windows(
    lines: &[String],
    fnl: bool,
    starts: &[u32],
    k: usize,
    all: bool,
    body: impl Fn(u32) -> Vec<String>,
) -> Result<(Vec<String>, bool), Miss> {
    let chosen: Vec<u32> = match starts.len() {
        0 => return Err(Miss::None),
        1 => starts.to_vec(),
        _ if all => {
            let mut v: Vec<u32> = Vec::new();
            for &s in starts {
                if v.last().is_none_or(|&p| s >= p + k as u32) {
                    v.push(s);
                }
            }
            v
        }
        _ => return Err(Miss::Ambiguous(starts.to_vec())),
    };
    let mut out = Vec::with_capacity(lines.len());
    let mut i = 0usize;
    for &s in &chosen {
        let s0 = s as usize - 1;
        out.extend(lines[i..s0].iter().cloned());
        out.extend(body(s));
        i = s0 + k;
    }
    out.extend(lines[i..].iter().cloned());
    let fnl = fnl && !out.is_empty();
    Ok((out, fnl))
}

/// Lines of a string; a trailing newline does not start an extra line.
fn split(s: &str) -> Vec<&str> {
    let s = s.strip_suffix('\n').unwrap_or(s);
    if s.is_empty() {
        return Vec::new();
    }
    s.split('\n').collect()
}

/// Strip `N:` read-row prefixes when every non-empty line has one.
fn strip_line_numbers(s: &str) -> Option<String> {
    let lines = split(s);
    let has = |l: &str| {
        let digits = l.bytes().take_while(u8::is_ascii_digit).count();
        digits > 0 && l.as_bytes().get(digits) == Some(&b':')
    };
    if lines.is_empty() || !lines.iter().all(|l| l.is_empty() || has(l)) {
        return None;
    }
    let stripped: Vec<&str> = lines
        .iter()
        .map(|l| match l.find(':') {
            Some(i) if has(l) => &l[i + 1..],
            _ => l,
        })
        .collect();
    let mut out = stripped.join("\n");
    if s.ends_with('\n') {
        out.push('\n');
    }
    Some(out)
}

/// Unicode punctuation → ASCII (quotes, dashes, ellipsis, non-breaking and exotic spaces).
fn punct(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' | '\u{2032}' => out.push('\''),
            '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' | '\u{2033}' => out.push('"'),
            '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2015}' | '\u{2212}' => out.push('-'),
            '\u{2026}' => out.push_str("..."),
            '\u{00A0}' | '\u{2002}' | '\u{2003}' | '\u{2009}' | '\u{202F}' | '\u{3000}' => out.push(' '),
            _ => out.push(c),
        }
    }
    out
}
