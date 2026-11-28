//! `search`: mc-search output with store tags and seen lines (PLAN.md §7.2).
//!
//! [`mc_search::TagProvider`] only receives LF text, not the on-disk bytes. The provider re-reads
//! through [`WorkspaceFs`] so the stored snapshot keeps EOL and BOM. Displayed lines are marked
//! seen; column-windowed lines are not (the model did not see the whole line).

use mc_core::{PathKey, Tag, VersionId};
use mc_fs::WorkspaceFs;
use mc_search::{SearchError, SearchRequest, SearchResult, TagProvider, search_with_tags};
use mc_store::{Origin, SeenSet, Store};
use mc_text::Normalized;

use crate::messages::{file_not_found, parse};
use crate::read::record;
use crate::{ToolContext, ToolOutput};

pub fn search(ctx: &mut ToolContext, args_json: &str) -> ToolOutput {
    let request = match parse_request(args_json) {
        Ok(request) => request,
        Err(text) => return ToolOutput::error(text),
    };
    let root = ctx.fs.root().to_path_buf();
    let (result, recorded) = {
        let mut tags = StoreTags {
            fs: &ctx.fs,
            store: &mut ctx.store,
            turn: ctx.turn,
            recorded: Vec::new(),
        };
        let result = search_with_tags(&root, &request, &mut tags);
        (result, tags.recorded)
    };
    match result {
        Ok(result) => finish(ctx, result, &recorded),
        Err(err) => ToolOutput::error(map_search(err)),
    }
}

fn finish(ctx: &mut ToolContext, result: SearchResult, recorded: &[(PathKey, VersionId)]) -> ToolOutput {
    let mut seen = Vec::new();
    for file in &result.files {
        let Some(tag) = file.tag else {
            continue;
        };
        let Some((_, id)) = recorded.iter().find(|(path, _)| path == &file.path) else {
            continue;
        };
        let mut set = SeenSet::new();
        let mut truncated = Vec::new();
        for line in &file.lines {
            if line.truncated {
                truncated.push(line.line);
            } else {
                set.insert_line(line.line);
            }
        }
        let ranges = set.ranges().to_vec();
        if ctx.store.mark_displayed(&file.path, *id, &ranges, &truncated).is_ok() {
            seen.push((file.path.clone(), tag, ranges));
        }
    }
    ToolOutput::ok(result.output, seen)
}

struct StoreTags<'a> {
    fs: &'a WorkspaceFs,
    store: &'a mut Store,
    turn: u32,
    recorded: Vec<(PathKey, VersionId)>,
}

impl TagProvider for StoreTags<'_> {
    fn tag_for(&mut self, path: &PathKey, text: &str) -> Tag {
        let (norm, byte_len) = snapshot_text(self.fs, path, text);
        match record(self.store, path, &norm, byte_len, Origin::Search { turn: self.turn }) {
            Some((id, tag)) => {
                self.recorded.push((path.clone(), id));
                tag
            }
            None => mc_search::default_tag(text),
        }
    }
}

fn snapshot_text(fs: &WorkspaceFs, path: &PathKey, fallback: &str) -> (Normalized, u64) {
    if let Ok(read) = fs.read_file(&path.0) {
        let mut norm = Normalized::from_text(&read.text);
        norm.bom = read.bom || norm.bom;
        return (norm, read.meta.size);
    }
    (Normalized::from_text(fallback), fallback.len() as u64)
}

fn parse_request(args_json: &str) -> Result<SearchRequest, String> {
    let value: serde_json::Value =
        serde_json::from_str(args_json).map_err(|_| parse("invalid JSON", "{\"pattern\":\"...\"}"))?;
    let Some(object) = value.as_object() else {
        return Err(parse("expected a JSON object", "{\"pattern\":\"...\"}"));
    };
    let pattern = match object.get("pattern") {
        Some(serde_json::Value::String(pattern)) => pattern.clone(),
        Some(_) => return Err(parse("\"pattern\" must be a string", "{\"pattern\":\"...\"}")),
        None => return Err(parse("missing \"pattern\"", "{\"pattern\":\"...\"}")),
    };
    let path = match object.get("path") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(path)) if path.trim().is_empty() => None,
        Some(serde_json::Value::String(path)) => Some(path.clone()),
        Some(_) => return Err(parse("\"path\" must be a string", "{\"pattern\",\"path\",\"opts\"}")),
    };
    let opts = match object.get("opts") {
        None | Some(serde_json::Value::Null) => String::new(),
        Some(serde_json::Value::String(opts)) => opts.clone(),
        Some(_) => {
            return Err(parse(
                "\"opts\" must be a string",
                "i · F · w · ctx=N · files · skip=N · max=N · multiline",
            ));
        }
    };
    Ok(SearchRequest { pattern, path, opts })
}

fn map_search(err: SearchError) -> String {
    match err {
        SearchError::PathNotFound(path) => file_not_found(&path, ""),
        SearchError::InvalidOption(msg) | SearchError::InvalidPattern(msg) | SearchError::InvalidGlob(msg) => {
            parse(&msg, "i · F · w · ctx=N · files · skip=N · max=N · multiline")
        }
    }
}
