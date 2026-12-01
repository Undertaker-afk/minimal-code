//! In-memory warehouse notes demo application.
//!
//! This module provides a small but complete CRUD resource used by tests and
//! examples. Notes represent short operational annotations attached to a
//! warehouse workflow (receiving, picking, audit, damage, etc.).
//!
//! The store is intentionally in-memory and deterministic: callers supply ids and
//! timestamps. No global clock or randomness is used.

use crate::json::{self, JsonValue};
use crate::request::Request;
use crate::validate::{require_identifier, require_non_empty};
use depot_core::{DomainError, DomainResult, Page, Timestamp};
use std::collections::BTreeMap;

/// Maximum accepted request body for note endpoints.
pub const MAX_NOTE_BODY_BYTES: usize = 16 * 1024;
/// Maximum note title length.
pub const MAX_TITLE_LEN: usize = 120;
/// Maximum note body length.
pub const MAX_TEXT_LEN: usize = 4000;
/// Maximum tag count.
pub const MAX_TAGS: usize = 16;
/// Maximum tag length.
pub const MAX_TAG_LEN: usize = 32;

/// A warehouse note record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// Stable note identifier.
    pub id: String,
    /// Short title.
    pub title: String,
    /// Free-form note text.
    pub text: String,
    /// Operational category (e.g. `receiving`, `audit`).
    pub category: String,
    /// Optional warehouse/location label.
    pub location: Option<String>,
    /// Tags for filtering.
    pub tags: Vec<String>,
    /// Creation timestamp.
    pub created_at: Timestamp,
    /// Last update timestamp.
    pub updated_at: Timestamp,
    /// Revision number, incremented on update.
    pub revision: u64,
    /// Soft archive flag.
    pub archived: bool,
}

impl Note {
    /// Creates a new note from validated input.
    pub fn new(id: impl Into<String>, input: NoteInput, now: Timestamp) -> Self {
        Note {
            id: id.into(),
            title: input.title,
            text: input.text,
            category: input.category,
            location: input.location,
            tags: input.tags,
            created_at: now,
            updated_at: now,
            revision: 1,
            archived: input.archived,
        }
    }

    /// Converts the note to a JSON value.
    pub fn to_json(&self) -> JsonValue {
        let tags = JsonValue::Array(self.tags.iter().cloned().map(JsonValue::String).collect());
        let mut obj = json::object()
            .field("id", self.id.clone())
            .field("title", self.title.clone())
            .field("text", self.text.clone())
            .field("category", self.category.clone())
            .field("tags", tags)
            .field("created_at_ms", self.created_at.millis())
            .field("updated_at_ms", self.updated_at.millis())
            .field("revision", self.revision)
            .field("archived", self.archived)
            .build();
        if let JsonValue::Object(ref mut map) = obj {
            match &self.location {
                Some(loc) => {
                    map.insert("location".to_string(), JsonValue::String(loc.clone()));
                }
                None => {
                    map.insert("location".to_string(), JsonValue::Null);
                }
            }
        }
        obj
    }
}

/// Input payload for creating or replacing a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteInput {
    /// Short title.
    pub title: String,
    /// Free-form text.
    pub text: String,
    /// Category label.
    pub category: String,
    /// Optional location.
    pub location: Option<String>,
    /// Tags.
    pub tags: Vec<String>,
    /// Archive flag.
    pub archived: bool,
}

impl NoteInput {
    /// Validates the input and returns a normalized copy.
    pub fn validate(&self) -> DomainResult<NoteInput> {
        let title = require_non_empty("title", Some(self.title.as_str()))?;
        if title.chars().count() > MAX_TITLE_LEN {
            return Err(DomainError::invalid(
                "title",
                format!("must be <= {MAX_TITLE_LEN} characters"),
            ));
        }
        let text = require_non_empty("text", Some(self.text.as_str()))?;
        if text.chars().count() > MAX_TEXT_LEN {
            return Err(DomainError::invalid(
                "text",
                format!("must be <= {MAX_TEXT_LEN} characters"),
            ));
        }
        let category = require_identifier("category", Some(self.category.as_str()))?;
        if category.chars().count() > 64 {
            return Err(DomainError::invalid(
                "category",
                "must be <= 64 characters",
            ));
        }
        let location = match &self.location {
            Some(loc) => {
                let trimmed = loc.trim();
                if trimmed.is_empty() {
                    None
                } else {
                    if trimmed.chars().count() > 64 {
                        return Err(DomainError::invalid(
                            "location",
                            "must be <= 64 characters",
                        ));
                    }
                    Some(trimmed.to_string())
                }
            }
            None => None,
        };
        if self.tags.len() > MAX_TAGS {
            return Err(DomainError::invalid(
                "tags",
                format!("must have <= {MAX_TAGS} items"),
            ));
        }
        let mut tags = Vec::with_capacity(self.tags.len());
        for (i, tag) in self.tags.iter().enumerate() {
            let field = format!("tags[{i}]");
            let t = require_identifier(&field, Some(tag.as_str()))?;
            if t.chars().count() > MAX_TAG_LEN {
                return Err(DomainError::invalid(
                    field,
                    format!("must be <= {MAX_TAG_LEN} characters"),
                ));
            }
            if !tags.iter().any(|existing: &String| existing == &t) {
                tags.push(t);
            }
        }
        Ok(NoteInput {
            title,
            text,
            category,
            location,
            tags,
            archived: self.archived,
        })
    }
}

/// Patch payload for partial updates.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NotePatch {
    pub title: Option<String>,
    pub text: Option<String>,
    pub category: Option<String>,
    pub location: Option<Option<String>>,
    pub tags: Option<Vec<String>>,
    pub archived: Option<bool>,
}

impl NotePatch {
    /// Applies the patch to an existing note, returning the updated note.
    pub fn apply(&self, existing: &Note, updated_at: Timestamp) -> DomainResult<Note> {
        let mut next = existing.clone();
        if let Some(title) = &self.title {
            let title = require_non_empty("title", Some(title.as_str()))?;
            if title.chars().count() > MAX_TITLE_LEN {
                return Err(DomainError::invalid(
                    "title",
                    format!("must be <= {MAX_TITLE_LEN} characters"),
                ));
            }
            next.title = title;
        }
        if let Some(text) = &self.text {
            let text = require_non_empty("text", Some(text.as_str()))?;
            if text.chars().count() > MAX_TEXT_LEN {
                return Err(DomainError::invalid(
                    "text",
                    format!("must be <= {MAX_TEXT_LEN} characters"),
                ));
            }
            next.text = text;
        }
        if let Some(category) = &self.category {
            let category = require_identifier("category", Some(category.as_str()))?;
            if category.chars().count() > 64 {
                return Err(DomainError::invalid(
                    "category",
                    "must be <= 64 characters",
                ));
            }
            next.category = category;
        }
        if let Some(location) = &self.location {
            next.location = match location {
                Some(loc) => {
                    let trimmed = loc.trim();
                    if trimmed.is_empty() {
                        None
                    } else {
                        if trimmed.chars().count() > 64 {
                            return Err(DomainError::invalid(
                                "location",
                                "must be <= 64 characters",
                            ));
                        }
                        Some(trimmed.to_string())
                    }
                }
                None => None,
            };
        }
        if let Some(tags) = &self.tags {
            let input = NoteInput {
                title: next.title.clone(),
                text: next.text.clone(),
                category: next.category.clone(),
                location: next.location.clone(),
                tags: tags.clone(),
                archived: next.archived,
            };
            let validated = input.validate()?;
            next.tags = validated.tags;
        }
        if let Some(archived) = self.archived {
            next.archived = archived;
        }
        if next == *existing {
            // No-op patch is allowed but should still be a valid representation.
            next.updated_at = existing.updated_at;
            return Ok(next);
        }
        next.updated_at = updated_at;
        next.revision = existing.revision.saturating_add(1);
        Ok(next)
    }
}

/// In-memory note store.
#[derive(Debug, Default)]
pub struct NoteStore {
    notes: BTreeMap<String, Note>,
}

impl NoteStore {
    /// Creates an empty store.
    pub fn new() -> Self {
        NoteStore {
            notes: BTreeMap::new(),
        }
    }

    /// Returns the number of notes.
    pub fn len(&self) -> usize {
        self.notes.len()
    }

    /// Returns true when there are no notes.
    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    /// Inserts or replaces a note.
    pub fn insert(&mut self, note: Note) -> Option<Note> {
        self.notes.insert(note.id.clone(), note)
    }

    /// Gets a note by id.
    pub fn get(&self, id: &str) -> Option<&Note> {
        self.notes.get(id)
    }

    /// Removes a note by id.
    pub fn remove(&mut self, id: &str) -> Option<Note> {
        self.notes.remove(id)
    }

    /// Lists notes after applying filters, returning a page.
    pub fn list(&self, filter: &NoteFilter, req: depot_core::PageRequest) -> Page<Note> {
        let mut items: Vec<Note> = self
            .notes
            .values()
            .filter(|n| filter.matches(n))
            .cloned()
            .collect();
        items.sort_by(|a, b| a.id.cmp(&b.id));
        Page::from_vec(items, req)
    }

    /// Returns all notes in id order.
    pub fn all(&self) -> Vec<Note> {
        self.notes.values().cloned().collect()
    }
}

/// Filter for note listing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NoteFilter {
    pub category: Option<String>,
    pub tag: Option<String>,
    pub archived: Option<bool>,
    pub q: Option<String>,
}

impl NoteFilter {
    /// Parses filters from request query parameters.
    pub fn from_request(req: &Request) -> DomainResult<Self> {
        let category = req
            .query
            .get("category")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let tag = req
            .query
            .get("tag")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let archived = match req.query.get("archived") {
            Some(raw) => Some(parse_bool_param("archived", raw)?),
            None => None,
        };
        let q = req
            .query
            .get("q")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        Ok(NoteFilter {
            category,
            tag,
            archived,
            q,
        })
    }

    fn matches(&self, note: &Note) -> bool {
        if let Some(cat) = &self.category {
            if &note.category != cat {
                return false;
            }
        }
        if let Some(tag) = &self.tag {
            if !note.tags.iter().any(|t| t == tag) {
                return false;
            }
        }
        if let Some(archived) = self.archived {
            if note.archived != archived {
                return false;
            }
        }
        if let Some(q) = &self.q {
            let q_lower = q.to_ascii_lowercase();
            let haystack = format!("{} {} {}", note.title, note.text, note.category).to_ascii_lowercase();
            if !haystack.contains(&q_lower) {
                return false;
            }
        }
        true
    }

    /// Returns query pairs for pagination link generation.
    pub fn extra_query(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        if let Some(cat) = &self.category {
            out.push(("category".to_string(), cat.clone()));
        }
        if let Some(tag) = &self.tag {
            out.push(("tag".to_string(), tag.clone()));
        }
        if let Some(archived) = self.archived {
            out.push(("archived".to_string(), archived.to_string()));
        }
        if let Some(q) = &self.q {
            out.push(("q".to_string(), q.clone()));
        }
        out
    }
}

fn parse_bool_param(name: &str, raw: &str) -> DomainResult<bool> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        _ => Err(DomainError::invalid(
            name,
            format!("expected bool, got {raw:?}"),
        )),
    }
}

// ---------------------------------------------------------------------------
// HTTP handlers
// ---------------------------------------------------------------------------

use crate::problem;
use crate::response::Response;
use crate::router::{Handler, RouteMatch, Router};
use crate::status::StatusCode;
use std::sync::{Arc, Mutex};

/// Shared in-memory notes application state.
#[derive(Clone, Debug, Default)]
pub struct NotesApp {
    store: Arc<Mutex<NoteStore>>,
    next_id: Arc<Mutex<u64>>,
}

impl NotesApp {
    /// Creates an empty notes app.
    pub fn new() -> Self {
        NotesApp {
            store: Arc::new(Mutex::new(NoteStore::new())),
            next_id: Arc::new(Mutex::new(1)),
        }
    }

    /// Allocates a deterministic note id.
    fn alloc_id(&self) -> String {
        let mut guard = match self.next_id.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        let id = *guard;
        *guard = guard.saturating_add(1);
        format!("note-{id:04}")
    }

    fn with_store<R>(&self, f: impl FnOnce(&NoteStore) -> R) -> R {
        let guard = match self.store.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        f(&guard)
    }

    fn with_store_mut<R>(&self, f: impl FnOnce(&mut NoteStore) -> R) -> R {
        let mut guard = match self.store.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        f(&mut guard)
    }

    /// Builds a router mounted at the given base path (e.g. `/notes`).
    pub fn router(&self, base: &str) -> Router {
        let base = normalize_base(base);
        let list_app = self.clone();
        let create_app = self.clone();
        let get_app = self.clone();
        let put_app = self.clone();
        let patch_app = self.clone();
        let delete_app = self.clone();
        let item = format!("{base}/:id");

        Router::new()
            .get(&base, Handler::new(move |req, m| list_app.handle_list(req, m)))
            .post(&base, Handler::new(move |req, m| create_app.handle_create(req, m)))
            .get(&item, Handler::new(move |req, m| get_app.handle_get(req, m)))
            .put(&item, Handler::new(move |req, m| put_app.handle_put(req, m)))
            .patch(&item, Handler::new(move |req, m| patch_app.handle_patch(req, m)))
            .delete(&item, Handler::new(move |req, m| delete_app.handle_delete(req, m)))
    }

    /// Lists notes with filter and pagination.
    pub fn handle_list(&self, req: Request, _m: RouteMatch) -> Response {
        let filter = match NoteFilter::from_request(&req) {
            Ok(f) => f,
            Err(e) => return problem::domain_error_response(&e),
        };
        let page_req = match crate::pagination::page_request_from_request(&req) {
            Ok(p) => p,
            Err(e) => return problem::domain_error_response(&e),
        };
        let page = self.with_store(|store| store.list(&filter, page_req));
        let resp = json_response(StatusCode::OK, &note_page_json(&page));
        crate::pagination::apply_pagination_headers(resp, &page, &req.path, &filter.extra_query())
    }

    /// Creates a note from a JSON body.
    pub fn handle_create(&self, req: Request, _m: RouteMatch) -> Response {
        if let Err(e) = crate::validate::require_json_content_type(req.content_type()) {
            return problem::domain_error_response(&e);
        }
        let input = match parse_note_input(req.body_bytes()) {
            Ok(i) => i,
            Err(resp) => return resp,
        };
        let now = request_timestamp(&req);
        let note = match input.validate() {
            Ok(v) => {
                let id = self.alloc_id();
                Note::new(id, v, now)
            }
            Err(e) => return problem::domain_error_response(&e),
        };
        self.with_store_mut(|store| {
            store.insert(note.clone());
        });
        let mut resp = json_response(StatusCode::CREATED, &note_to_json(&note));
        resp.headers.set("Location", format!("/notes/{}", note.id));
        resp
    }

    /// Gets a note by id.
    pub fn handle_get(&self, _req: Request, m: RouteMatch) -> Response {
        let id = match m.require_param("id") {
            Ok(id) => id,
            Err(resp) => return resp,
        };
        match self.with_store(|store| store.get(id).cloned()) {
            Some(note) => json_response(StatusCode::OK, &note_to_json(&note)),
            None => problem::not_found(&format!("/notes/{id}")),
        }
    }

    /// Replaces a note by id.
    pub fn handle_put(&self, req: Request, m: RouteMatch) -> Response {
        let id = match m.require_param("id") {
            Ok(id) => id.to_string(),
            Err(resp) => return resp,
        };
        if let Err(e) = crate::validate::require_json_content_type(req.content_type()) {
            return problem::domain_error_response(&e);
        }
        let input = match parse_note_input(req.body_bytes()) {
            Ok(i) => i,
            Err(resp) => return resp,
        };
        let validated = match input.validate() {
            Ok(v) => v,
            Err(e) => return problem::domain_error_response(&e),
        };
        let now = request_timestamp(&req);
        let result = self.with_store_mut(|store| {
            let Some(existing) = store.get(&id).cloned() else {
                return Err(DomainError::not_found("note", id.clone()));
            };
            let mut updated = Note::new(id.clone(), validated, existing.created_at);
            updated.updated_at = now;
            updated.revision = existing.revision.saturating_add(1);
            store.insert(updated.clone());
            Ok(updated)
        });
        match result {
            Ok(note) => json_response(StatusCode::OK, &note_to_json(&note)),
            Err(e) => problem::domain_error_response(&e),
        }
    }

    /// Applies a partial patch to a note.
    pub fn handle_patch(&self, req: Request, m: RouteMatch) -> Response {
        let id = match m.require_param("id") {
            Ok(id) => id.to_string(),
            Err(resp) => return resp,
        };
        if let Err(e) = crate::validate::require_json_content_type(req.content_type()) {
            return problem::domain_error_response(&e);
        }
        let patch = match parse_note_patch(req.body_bytes()) {
            Ok(p) => p,
            Err(resp) => return resp,
        };
        let now = request_timestamp(&req);
        let result = self.with_store_mut(|store| {
            let Some(existing) = store.get(&id).cloned() else {
                return Err(DomainError::not_found("note", id.clone()));
            };
            let updated = patch.apply(&existing, now)?;
            store.insert(updated.clone());
            Ok(updated)
        });
        match result {
            Ok(note) => json_response(StatusCode::OK, &note_to_json(&note)),
            Err(e) => problem::domain_error_response(&e),
        }
    }

    /// Deletes a note by id.
    pub fn handle_delete(&self, _req: Request, m: RouteMatch) -> Response {
        let id = match m.require_param("id") {
            Ok(id) => id,
            Err(resp) => return resp,
        };
        let removed = self.with_store_mut(|store| store.remove(id));
        match removed {
            Some(_) => Response::no_content(),
            None => problem::not_found(&format!("/notes/{id}")),
        }
    }
}

fn normalize_base(base: &str) -> String {
    let trimmed = base.trim();
    if trimmed.is_empty() || trimmed == "/" {
        "/notes".to_string()
    } else if trimmed.ends_with('/') {
        trimmed.trim_end_matches('/').to_string()
    } else {
        trimmed.to_string()
    }
}

fn request_timestamp(req: &Request) -> Timestamp {
    req.header("x-request-timestamp")
        .and_then(|v| v.parse::<i64>().ok())
        .map(Timestamp::from_millis)
        .unwrap_or_else(|| Timestamp::from_millis(0))
}

fn json_response(status: StatusCode, value: &JsonValue) -> Response {
    Response::json_bytes(status, value.to_json_string().into_bytes())
}

fn note_to_json(note: &Note) -> JsonValue {
    note.to_json()
}

fn note_page_json(page: &Page<Note>) -> JsonValue {
    json::object()
        .field("items", JsonValue::Array(page.items.iter().map(note_to_json).collect()))
        .field("page", page.page as i64)
        .field("perPage", page.per_page as i64)
        .field("total", page.total as i64)
        .field("totalPages", page.total_pages() as i64)
        .build()
}

fn parse_note_input(body: &[u8]) -> Result<NoteInput, Response> {
    let value = json::parse_json_bytes(body).map_err(|e| {
        problem::protocol_problem(StatusCode::BAD_REQUEST, "invalid_json", e)
    })?;
    let obj = value.as_object().ok_or_else(|| {
        problem::protocol_problem(StatusCode::BAD_REQUEST, "invalid_json", "expected JSON object")
    })?;
    let title = required_string_field(obj, "title")?;
    let text = required_string_field(obj, "text")?;
    let category = required_string_field(obj, "category")?;
    let location = optional_string_field(obj, "location")?;
    let tags = optional_string_array(obj, "tags")?.unwrap_or_default();
    let archived = optional_bool_field(obj, "archived")?.unwrap_or(false);
    Ok(NoteInput {
        title,
        text,
        category,
        location,
        tags,
        archived,
    })
}

fn parse_note_patch(body: &[u8]) -> Result<NotePatch, Response> {
    let value = json::parse_json_bytes(body).map_err(|e| {
        problem::protocol_problem(StatusCode::BAD_REQUEST, "invalid_json", e)
    })?;
    let obj = value.as_object().ok_or_else(|| {
        problem::protocol_problem(StatusCode::BAD_REQUEST, "invalid_json", "expected JSON object")
    })?;
    let mut patch = NotePatch::default();
    if let Some(v) = obj.get("title") {
        patch.title = Some(
            v.as_str()
                .ok_or_else(|| bad_field_type("title", "string"))?
                .to_string(),
        );
    }
    if let Some(v) = obj.get("text") {
        patch.text = Some(
            v.as_str()
                .ok_or_else(|| bad_field_type("text", "string"))?
                .to_string(),
        );
    }
    if let Some(v) = obj.get("category") {
        patch.category = Some(
            v.as_str()
                .ok_or_else(|| bad_field_type("category", "string"))?
                .to_string(),
        );
    }
    if obj.contains_key("location") {
        let v = obj.get("location");
        patch.location = Some(match v {
            Some(JsonValue::Null) => None,
            Some(JsonValue::String(s)) => Some(s.clone()),
            Some(_) => return Err(bad_field_type("location", "string or null")),
            None => None,
        });
    }
    if let Some(v) = obj.get("tags") {
        let arr = v
            .as_array()
            .ok_or_else(|| bad_field_type("tags", "array of strings"))?;
        let mut tags = Vec::new();
        for item in arr {
            let s = item
                .as_str()
                .ok_or_else(|| bad_field_type("tags", "array of strings"))?;
            tags.push(s.to_string());
        }
        patch.tags = Some(tags);
    }
    if let Some(v) = obj.get("archived") {
        patch.archived = Some(
            v.as_bool()
                .ok_or_else(|| bad_field_type("archived", "boolean"))?,
        );
    }
    Ok(patch)
}

fn required_string_field(
    obj: &std::collections::BTreeMap<String, JsonValue>,
    field: &str,
) -> Result<String, Response> {
    let v = obj.get(field).ok_or_else(|| {
        problem::protocol_problem(
            StatusCode::BAD_REQUEST,
            "missing_field",
            format!("missing required field {field:?}"),
        )
    })?;
    v.as_str()
        .map(|s| s.to_string())
        .ok_or_else(|| bad_field_type(field, "string"))
}

fn optional_string_field(
    obj: &std::collections::BTreeMap<String, JsonValue>,
    field: &str,
) -> Result<Option<String>, Response> {
    match obj.get(field) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::String(s)) => Ok(Some(s.clone())),
        Some(_) => Err(bad_field_type(field, "string or null")),
    }
}

fn optional_string_array(
    obj: &std::collections::BTreeMap<String, JsonValue>,
    field: &str,
) -> Result<Option<Vec<String>>, Response> {
    match obj.get(field) {
        None => Ok(None),
        Some(JsonValue::Array(arr)) => {
            let mut out = Vec::new();
            for item in arr {
                let s = item
                    .as_str()
                    .ok_or_else(|| bad_field_type(field, "array of strings"))?;
                out.push(s.to_string());
            }
            Ok(Some(out))
        }
        Some(_) => Err(bad_field_type(field, "array of strings")),
    }
}

fn optional_bool_field(
    obj: &std::collections::BTreeMap<String, JsonValue>,
    field: &str,
) -> Result<Option<bool>, Response> {
    match obj.get(field) {
        None => Ok(None),
        Some(JsonValue::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(bad_field_type(field, "boolean")),
    }
}

fn bad_field_type(field: &str, expected: &str) -> Response {
    problem::protocol_problem(
        StatusCode::BAD_REQUEST,
        "invalid_field_type",
        format!("field {field:?} must be {expected}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::method::Method;
    use crate::request::Request;

    fn make_app() -> NotesApp {
        NotesApp::new()
    }

    fn json_req(method: Method, target: &str, body: &str) -> Request {
        let raw = format!(
            "{} {} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            method.as_str(), target, body.len(), body
        );
        Request::parse(raw.as_bytes()).expect("parse")
    }

    #[test]
    fn create_get_delete_roundtrip() {
        let app = make_app();
        let router = app.router("/notes");
        let create = router.dispatch(json_req(
            Method::Post,
            "/notes",
            r#"{"title":"Dock","text":"Check bay 2","category":"ops"}"#,
        ));
        assert_eq!(create.status, StatusCode::CREATED);
        let body: JsonValue = json::parse_json_bytes(&create.body).unwrap();
        let id = body.get("id").and_then(JsonValue::as_str).unwrap();
        let get = router.dispatch(Request::new(Method::Get, format!("/notes/{id}")).unwrap());
        assert_eq!(get.status, StatusCode::OK);
        let del = router.dispatch(Request::new(Method::Delete, format!("/notes/{id}")).unwrap());
        assert_eq!(del.status, StatusCode::NO_CONTENT);
        let get2 = router.dispatch(Request::new(Method::Get, format!("/notes/{id}")).unwrap());
        assert_eq!(get2.status, StatusCode::NOT_FOUND);
    }
}
