//! Problem-body construction and DomainError-to-HTTP mapping.

use crate::json::{self, JsonValue};
use crate::response::Response;
use crate::status::StatusCode;
use depot_core::DomainError;
use std::fmt;

/// A structured problem body for HTTP error responses.
///
/// The body shape follows a small RFC 7807-inspired structure: type, title,
/// status, detail, and optional extension fields.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    /// A machine-readable problem type URI or code.
    pub problem_type: String,
    /// Short human-readable summary.
    pub title: String,
    /// HTTP status code.
    pub status: StatusCode,
    /// Human-readable detail specific to this occurrence.
    pub detail: String,
    /// Stable depot error code.
    pub code: String,
    /// Optional extension fields.
    pub extensions: Vec<(String, JsonValue)>,
}

impl Problem {
    /// Creates a new problem.
    pub fn new(
        status: StatusCode,
        problem_type: impl Into<String>,
        title: impl Into<String>,
        detail: impl Into<String>,
        code: impl Into<String>,
    ) -> Self {
        Problem {
            problem_type: problem_type.into(),
            title: title.into(),
            status,
            detail: detail.into(),
            code: code.into(),
            extensions: Vec::new(),
        }
    }

    /// Adds an extension field.
    pub fn with_extension(mut self, key: impl Into<String>, value: impl Into<JsonValue>) -> Self {
        self.extensions.push((key.into(), value.into()));
        self
    }

    /// Builds a JSON value for the problem body.
    pub fn to_json(&self) -> JsonValue {
        let mut obj = json::object()
            .field("type", self.problem_type.as_str())
            .field("title", self.title.as_str())
            .field("status", i64::from(self.status.as_u16()))
            .field("detail", self.detail.as_str())
            .field("code", self.code.as_str())
            .build();
        if let JsonValue::Object(ref mut map) = obj {
            for (k, v) in &self.extensions {
                map.insert(k.clone(), v.clone());
            }
        }
        obj
    }

    /// Serializes the problem body as compact JSON bytes.
    pub fn to_json_bytes(&self) -> Vec<u8> {
        self.to_json().to_json_bytes()
    }

    /// Converts this problem into an HTTP response.
    pub fn to_response(&self) -> Response {
        Response::json_bytes(self.status, self.to_json_bytes())
            .with_header("Content-Type", "application/problem+json; charset=utf-8")
    }

    /// Maps a `DomainError` to an HTTP status and problem body.
    pub fn from_domain_error(err: &DomainError) -> Self {
        let status = status_for_domain_error(err);
        let mut problem = Problem::new(
            status,
            format!("depot:error:{}", err.code()),
            status.reason_phrase(),
            err.to_string(),
            err.code(),
        );
        match err {
            DomainError::NotFound { kind, id } => {
                problem = problem
                    .with_extension("resource", *kind)
                    .with_extension("resource_id", id.as_str());
            }
            DomainError::Invalid { field, reason } => {
                problem = problem
                    .with_extension("field", field.as_str())
                    .with_extension("reason", reason.as_str());
            }
            DomainError::Conflict(msg) => {
                problem = problem.with_extension("conflict", msg.as_str());
            }
            DomainError::InsufficientStock {
                sku,
                requested,
                available,
            } => {
                problem = problem
                    .with_extension("sku", sku.as_str())
                    .with_extension("requested", *requested)
                    .with_extension("available", *available);
            }
            DomainError::InvalidTransition { from, to } => {
                problem = problem
                    .with_extension("from", from.as_str())
                    .with_extension("to", to.as_str());
            }
            DomainError::CurrencyMismatch { left, right } => {
                problem = problem
                    .with_extension("left", left.as_str())
                    .with_extension("right", right.as_str());
            }
            DomainError::Parse { line, reason } => {
                problem = problem
                    .with_extension("line", *line as i64)
                    .with_extension("reason", reason.as_str());
            }
        }
        problem
    }
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {} [{}]: {}",
            self.status.as_u16(),
            self.title,
            self.code,
            self.detail
        )
    }
}

/// Maps a domain error to an HTTP status code.
pub fn status_for_domain_error(err: &DomainError) -> StatusCode {
    match err {
        DomainError::NotFound { .. } => StatusCode::NOT_FOUND,
        DomainError::Invalid { .. } => StatusCode::BAD_REQUEST,
        DomainError::Conflict(_) => StatusCode::CONFLICT,
        DomainError::InsufficientStock { .. } => StatusCode::CONFLICT,
        DomainError::InvalidTransition { .. } => StatusCode::CONFLICT,
        DomainError::CurrencyMismatch { .. } => StatusCode::BAD_REQUEST,
        DomainError::Parse { .. } => StatusCode::BAD_REQUEST,
    }
}

/// Converts a domain error into a problem+json response.
pub fn domain_error_response(err: &DomainError) -> Response {
    Problem::from_domain_error(err).to_response()
}

/// Builds a plain problem response for protocol/request errors that are not
/// represented as `DomainError`.
pub fn protocol_problem(status: StatusCode, code: &str, detail: impl Into<String>) -> Response {
    let problem = Problem::new(
        status,
        format!("depot:protocol:{code}"),
        status.reason_phrase(),
        detail,
        code,
    );
    problem.to_response()
}

/// Builds a method-not-allowed problem response including the Allow header.
pub fn method_not_allowed(allow: &[crate::method::Method]) -> Response {
    let allow_str = allow
        .iter()
        .map(|m| m.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let detail = if allow_str.is_empty() {
        "method not allowed".to_string()
    } else {
        format!("method not allowed; allowed: {allow_str}")
    };
    let mut resp = Problem::new(
        StatusCode::METHOD_NOT_ALLOWED,
        "depot:protocol:method_not_allowed",
        "Method Not Allowed",
        detail,
        "method_not_allowed",
    )
    .to_response();
    if !allow_str.is_empty() {
        resp.headers.set("Allow", allow_str);
    }
    resp
}

/// Builds a not-found problem response.
pub fn not_found(path: &str) -> Response {
    Problem::new(
        StatusCode::NOT_FOUND,
        "depot:protocol:not_found",
        "Not Found",
        format!("no route matched path {path:?}"),
        "not_found",
    )
    .with_extension("path", path)
    .to_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_not_found_maps_to_404() {
        let err = DomainError::not_found("note", "NOTE-1");
        let problem = Problem::from_domain_error(&err);
        assert_eq!(problem.status, StatusCode::NOT_FOUND);
        assert_eq!(problem.code, "not_found");
        let json = problem.to_json().to_json_string();
        assert!(json.contains("\"status\":404"));
        assert!(json.contains("\"resource\":\"note\""));
    }

    #[test]
    fn domain_invalid_maps_to_400() {
        let err = DomainError::invalid("title", "must not be empty");
        let problem = Problem::from_domain_error(&err);
        assert_eq!(problem.status, StatusCode::BAD_REQUEST);
        assert_eq!(problem.code, "invalid");
    }

    #[test]
    fn domain_conflict_maps_to_409() {
        let err = DomainError::Conflict("duplicate".to_string());
        let problem = Problem::from_domain_error(&err);
        assert_eq!(problem.status, StatusCode::CONFLICT);
    }

    #[test]
    fn method_not_allowed_sets_allow() {
        let resp = method_not_allowed(&[crate::method::Method::Get, crate::method::Method::Post]);
        assert_eq!(resp.status, StatusCode::METHOD_NOT_ALLOWED);
        assert_eq!(resp.headers.get("Allow"), Some("GET, POST"));
    }
}
