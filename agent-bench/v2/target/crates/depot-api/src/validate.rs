//! Request validation helpers.
//!
//! These helpers bridge protocol-level request parsing and domain validation.
//! They return `DomainError` for validation failures so handlers can map them
//! through the shared problem-body mapper.

use depot_core::{DomainError, DomainResult};

/// Ensures a required string field is present and non-empty after trimming.
pub fn require_non_empty(field: &str, value: Option<&str>) -> DomainResult<String> {
    let value = value.ok_or_else(|| DomainError::invalid(field, "is required"))?;
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(DomainError::invalid(field, "must not be empty"));
    }
    Ok(trimmed.to_string())
}

/// Validates an optional string field: if present, it must be non-empty and
/// within `max_len` characters.
pub fn optional_non_empty_max_len(
    field: &str,
    value: Option<&str>,
    max_len: usize,
) -> DomainResult<Option<String>> {
    match value {
        None => Ok(None),
        Some(v) => {
            let trimmed = v.trim();
            if trimmed.is_empty() {
                return Err(DomainError::invalid(field, "must not be empty when present"));
            }
            let char_count = trimmed.chars().count();
            if char_count > max_len {
                return Err(DomainError::invalid(
                    field,
                    format!("must be at most {max_len} characters, got {char_count}"),
                ));
            }
            Ok(Some(trimmed.to_string()))
        }
    }
}

/// Validates a required string field with a maximum length.
pub fn require_max_len(field: &str, value: Option<&str>, max_len: usize) -> DomainResult<String> {
    let v = require_non_empty(field, value)?;
    let char_count = v.chars().count();
    if char_count > max_len {
        return Err(DomainError::invalid(
            field,
            format!("must be at most {max_len} characters, got {char_count}"),
        ));
    }
    Ok(v)
}

/// Parses a required positive i64 from a string value.
pub fn require_positive_i64(field: &str, value: Option<&str>) -> DomainResult<i64> {
    let raw = require_non_empty(field, value)?;
    let parsed: i64 = raw
        .parse()
        .map_err(|_| DomainError::invalid(field, format!("must be an integer, got {raw:?}")))?;
    if parsed <= 0 {
        return Err(DomainError::invalid(
            field,
            format!("must be > 0, got {parsed}"),
        ));
    }
    Ok(parsed)
}

/// Parses an optional positive i64.
pub fn optional_positive_i64(field: &str, value: Option<&str>) -> DomainResult<Option<i64>> {
    match value {
        None => Ok(None),
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(DomainError::invalid(field, "must not be empty when present"));
            }
            let parsed: i64 = trimmed.parse().map_err(|_| {
                DomainError::invalid(field, format!("must be an integer, got {trimmed:?}"))
            })?;
            if parsed <= 0 {
                return Err(DomainError::invalid(
                    field,
                    format!("must be > 0, got {parsed}"),
                ));
            }
            Ok(Some(parsed))
        }
    }
}

/// Parses a required usize in a range.
pub fn require_usize_range(
    field: &str,
    value: Option<&str>,
    min: usize,
    max: usize,
) -> DomainResult<usize> {
    let raw = require_non_empty(field, value)?;
    let parsed: usize = raw.parse().map_err(|_| {
        DomainError::invalid(field, format!("must be an unsigned integer, got {raw:?}"))
    })?;
    if parsed < min || parsed > max {
        return Err(DomainError::invalid(
            field,
            format!("must be between {min} and {max}, got {parsed}"),
        ));
    }
    Ok(parsed)
}

/// Validates that a string matches a simple identifier format: ASCII letters,
/// digits, hyphen, underscore; 1..=64 chars.
pub fn require_identifier(field: &str, value: Option<&str>) -> DomainResult<String> {
    let v = require_non_empty(field, value)?;
    let ok = (1..=64).contains(&v.len())
        && v.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !ok {
        return Err(DomainError::invalid(
            field,
            "must be 1-64 chars of [A-Za-z0-9_-]",
        ));
    }
    Ok(v)
}

/// Ensures the Content-Type is JSON for requests with bodies.
pub fn require_json_content_type(content_type: Option<&str>) -> DomainResult<()> {
    let ct = content_type.ok_or_else(|| {
        DomainError::invalid("Content-Type", "is required for JSON request bodies")
    })?;
    let media = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if media != "application/json" {
        return Err(DomainError::invalid(
            "Content-Type",
            format!("must be application/json, got {ct:?}"),
        ));
    }
    Ok(())
}

/// Validates that a request body is not empty.
pub fn require_body(body: &[u8]) -> DomainResult<&[u8]> {
    if body.is_empty() {
        return Err(DomainError::invalid("body", "must not be empty"));
    }
    Ok(body)
}

/// Validates that the body is valid UTF-8 and returns it as str.
pub fn require_utf8_body(body: &[u8]) -> DomainResult<&str> {
    let body = require_body(body)?;
    std::str::from_utf8(body).map_err(|_| DomainError::invalid("body", "must be valid UTF-8"))
}

/// Returns a validation error for an unknown/unsupported field.
pub fn unknown_field(field: &str) -> DomainError {
    DomainError::invalid(field, "unknown field")
}

/// Collects multiple validation results into one `DomainResult`.
///
/// Returns the first error encountered. For handlers that want to report a
/// single problem body this is sufficient and deterministic.
pub fn first_error<T>(results: Vec<DomainResult<T>>) -> DomainResult<Vec<T>> {
    let mut out = Vec::with_capacity(results.len());
    for r in results {
        out.push(r?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn require_non_empty_trims() {
        assert_eq!(require_non_empty("x", Some("  hi  ")).unwrap(), "hi");
        assert!(require_non_empty("x", Some("   ")).is_err());
        assert!(require_non_empty("x", None).is_err());
    }

    #[test]
    fn require_max_len_counts_chars() {
        assert!(require_max_len("x", Some("abcd"), 4).is_ok());
        assert!(require_max_len("x", Some("abcde"), 4).is_err());
    }

    #[test]
    fn require_positive_i64_parses() {
        assert_eq!(require_positive_i64("n", Some("42")).unwrap(), 42);
        assert!(require_positive_i64("n", Some("0")).is_err());
        assert!(require_positive_i64("n", Some("-1")).is_err());
        assert!(require_positive_i64("n", Some("nope")).is_err());
    }

    #[test]
    fn json_content_type_accepts_charset() {
        assert!(require_json_content_type(Some("application/json; charset=utf-8")).is_ok());
        assert!(require_json_content_type(Some("text/plain")).is_err());
        assert!(require_json_content_type(None).is_err());
    }

    #[test]
    fn identifier_validation() {
        assert_eq!(require_identifier("id", Some("NOTE-1_ok")).unwrap(), "NOTE-1_ok");
        assert!(require_identifier("id", Some("bad space")).is_err());
        assert!(require_identifier("id", Some("")).is_err());
    }
}
