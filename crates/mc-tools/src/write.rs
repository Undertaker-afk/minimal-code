//! `write`: create a file, or overwrite one that was read in this session (PLAN.md §7.4).
//!
//! The result is one line — `[path#TAG] created · N lines` or `overwritten · N lines (was M)`.
//! Content is never echoed. Overwrite keeps the file's BOM and end-of-line style.

use std::fs;
use std::io;

use mc_core::PathKey;
use mc_fs::{AccessPolicy, FsError, GeneratedDetector, GeneratedReason, WorkspaceFs};
use mc_store::{Origin, Store};
use mc_text::Normalized;

use crate::messages::{created, overwritten, parse, protected, unread, write_failed};
use crate::read::record;
use crate::resolve::map_fs;
use crate::{ToolContext, ToolOutput};

pub fn write(ctx: &mut ToolContext, args_json: &str) -> ToolOutput {
    let (path, content) = match parse_write(args_json) {
        Ok(pair) => pair,
        Err(text) => return ToolOutput::error(text),
    };
    if path.is_empty() {
        return ToolOutput::error(parse("missing \"path\"", "{\"path\",\"content\"}"));
    }
    let key = match ctx.fs.resolve_path(&path, AccessPolicy::WorkspaceOnly) {
        Ok(resolved) => resolved.key,
        Err(err) => return ToolOutput::error(write_failed(&path, &compact_fs(&err))),
    };
    if let Err(text) = reject_protected(&ctx.fs, &key) {
        return ToolOutput::error(text);
    }
    if let Err(text) = reject_generated_path(&ctx.fs, &key) {
        return ToolOutput::error(text);
    }

    let existing = match existing_file(&ctx.fs, &key) {
        Ok(state) => state,
        Err(err) => return ToolOutput::error(write_failed(&key.0, &compact_fs(&err))),
    };
    let mut norm = Normalized::from_text(&content);
    let old_lines = match existing {
        Existing::Missing => None,
        Existing::Directory => {
            return ToolOutput::error(write_failed(&key.0, "not a regular file"));
        }
        Existing::File => {
            if let Err(text) = reject_generated_content(&ctx.fs, &key) {
                return ToolOutput::error(text);
            }
            if !was_read(&ctx.store, &key) {
                return ToolOutput::error(unread(&key.0));
            }
            if let Ok(previous) = ctx.fs.read_file(&key.0) {
                let mut old = Normalized::from_text(&previous.text);
                old.bom = previous.bom || old.bom;
                norm.eol = old.eol;
                norm.bom = old.bom;
                Some(old.line_count())
            } else {
                norm.eol = ctx
                    .store
                    .current(&key)
                    .map(|version| version.snap.eol)
                    .unwrap_or(norm.eol);
                norm.bom = ctx.store.current(&key).is_some_and(|version| version.snap.bom);
                Some(
                    ctx.store
                        .current(&key)
                        .map(|version| version.snap.line_count)
                        .unwrap_or(0),
                )
            }
        }
    };

    let bytes = norm.restore();
    let line_count = norm.line_count();
    if let Err(err) = ctx.fs.write_file(&key.0, &bytes) {
        return ToolOutput::error(write_failed(&key.0, &compact_fs(&err)));
    }
    let call = ctx.call_id();
    let Some((_, tag)) = record(
        &mut ctx.store,
        &key,
        &norm,
        bytes.len() as u64,
        Origin::OwnEdit { call },
    ) else {
        return ToolOutput::error(write_failed(&key.0, "file exceeds the tag budget"));
    };
    let text = match old_lines {
        None => created(&key.0, tag, line_count),
        Some(was) => overwritten(&key.0, tag, line_count, was),
    };
    ToolOutput::ok(text, Vec::new())
}

enum Existing {
    Missing,
    File,
    Directory,
}

fn existing_file(fs: &WorkspaceFs, key: &PathKey) -> Result<Existing, FsError> {
    let resolved = fs.resolve_path(&key.0, AccessPolicy::WorkspaceOnly)?;
    match fs::metadata(&resolved.abs_path) {
        Ok(meta) if meta.is_file() => Ok(Existing::File),
        Ok(meta) if meta.is_dir() => Ok(Existing::Directory),
        Ok(_) => Err(FsError::NotRegularFile {
            path: resolved.abs_path,
        }),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Existing::Missing),
        Err(source) => Err(FsError::Io {
            path: resolved.abs_path,
            source,
        }),
    }
}

fn was_read(store: &Store, path: &PathKey) -> bool {
    store
        .versions(path)
        .any(|version| !version.forgotten && matches!(version.origin, Origin::Read { .. } | Origin::Search { .. }))
}

fn reject_protected(fs: &WorkspaceFs, key: &PathKey) -> Result<(), String> {
    match fs.check_writable(key) {
        Ok(()) => Ok(()),
        Err(FsError::Protected { path, reason }) => Err(protected(&path.0, &reason)),
        Err(err) => Err(write_failed(&key.0, &compact_fs(&err))),
    }
}

fn reject_generated_path(fs: &WorkspaceFs, key: &PathKey) -> Result<(), String> {
    let detector =
        GeneratedDetector::new(&fs.config().generated).map_err(|err| write_failed(&key.0, &compact_fs(&err)))?;
    if let Some(reason) = detector.detect_path(key) {
        return Err(protected(&key.0, &generated_reason(&reason)));
    }
    Ok(())
}

fn reject_generated_content(fs: &WorkspaceFs, key: &PathKey) -> Result<(), String> {
    match fs.detect_generated(&key.0) {
        Ok(Some(reason)) => Err(protected(&key.0, &generated_reason(&reason))),
        Ok(None) => Ok(()),
        Err(err) => Err(write_failed(&key.0, &compact_fs(&err))),
    }
}

fn generated_reason(reason: &GeneratedReason) -> String {
    match reason {
        GeneratedReason::Lockfile { filename } => format!("a lockfile ({filename})"),
        GeneratedReason::Glob { pattern } => format!("generated ({pattern})"),
        GeneratedReason::ContentMarker { marker, .. } => format!("generated ({marker})"),
    }
}

fn compact_fs(err: &FsError) -> String {
    match err {
        FsError::Io { source, .. } => source.to_string(),
        other => {
            let text = map_fs(other);
            text.trim_start_matches("Error[file_not_found] ")
                .trim_end_matches(". New files: write.")
                .to_owned()
        }
    }
}

/// The path argument of a `write` call, before the workspace resolves it.
pub fn write_request_path(args: &str) -> Option<String> {
    parse_write(args)
        .ok()
        .map(|(path, _)| path)
        .filter(|path| !path.is_empty())
}

fn parse_write(args: &str) -> Result<(String, String), String> {
    let trimmed = args.trim_start();
    if let Some(rest) = trimmed.strip_prefix("*** Write File:") {
        return Ok(split_freeform(rest));
    }
    let value: serde_json::Value =
        serde_json::from_str(args).map_err(|_| parse("invalid JSON", "{\"path\",\"content\"}"))?;
    let Some(object) = value.as_object() else {
        return Err(parse("expected a JSON object", "{\"path\",\"content\"}"));
    };
    let path = match object.get("path") {
        Some(serde_json::Value::String(path)) => path.trim().to_owned(),
        Some(_) => return Err(parse("\"path\" must be a string", "{\"path\",\"content\"}")),
        None => return Err(parse("missing \"path\"", "{\"path\",\"content\"}")),
    };
    let content = match object.get("content") {
        Some(serde_json::Value::String(content)) => content.clone(),
        Some(_) => return Err(parse("\"content\" must be a string", "{\"path\",\"content\"}")),
        None => return Err(parse("missing \"content\"", "{\"path\",\"content\"}")),
    };
    Ok((path, content))
}

fn split_freeform(rest: &str) -> (String, String) {
    match rest.split_once('\n') {
        Some((path, content)) => (path.trim_end_matches('\r').trim().to_owned(), content.to_owned()),
        None => (rest.trim().to_owned(), String::new()),
    }
}
