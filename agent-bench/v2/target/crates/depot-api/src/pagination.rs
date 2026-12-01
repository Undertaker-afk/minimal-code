//! Pagination helpers and `Link` header generation.
//!
//! This module bridges `depot_core::Page`/`PageRequest` to HTTP conventions:
//! query parameter parsing (`page`, `per_page`) and RFC 5988-style `Link`
//! headers for paginated collection responses.

use crate::request::Request;
use crate::response::Response;
use depot_core::{DomainError, DomainResult, Page, PageRequest};

/// Default page number when the query parameter is absent.
pub const DEFAULT_PAGE: usize = 1;
/// Default per-page value when the query parameter is absent.
pub const DEFAULT_PER_PAGE: usize = 50;

/// Pagination query parameters parsed from a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaginationQuery {
    /// Requested 1-based page.
    pub page: usize,
    /// Requested page size.
    pub per_page: usize,
}

impl Default for PaginationQuery {
    fn default() -> Self {
        PaginationQuery {
            page: DEFAULT_PAGE,
            per_page: DEFAULT_PER_PAGE,
        }
    }
}

impl PaginationQuery {
    /// Creates a pagination query with explicit values.
    pub fn new(page: usize, per_page: usize) -> Self {
        PaginationQuery { page, per_page }
    }

    /// Converts to `depot_core::PageRequest`, clamping via `PageRequest::new`.
    pub fn to_page_request(self) -> PageRequest {
        PageRequest::new(self.page, self.per_page)
    }

    /// Parses pagination from query params `page` and `per_page`.
    ///
    /// Missing values use defaults. Invalid or zero/negative values return a
    /// `DomainError::Invalid`.
    pub fn from_request(req: &Request) -> DomainResult<Self> {
        let page = parse_optional_usize_param(req, "page", DEFAULT_PAGE)?;
        let per_page = parse_optional_usize_param(req, "per_page", DEFAULT_PER_PAGE)?;
        if page == 0 {
            return Err(DomainError::invalid("page", "must be >= 1"));
        }
        if per_page == 0 {
            return Err(DomainError::invalid("per_page", "must be >= 1"));
        }
        Ok(PaginationQuery { page, per_page })
    }
}

fn parse_optional_usize_param(req: &Request, name: &str, default: usize) -> DomainResult<usize> {
    let Some(raw) = req.query.get(name) else {
        return Ok(default);
    };
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(DomainError::invalid(name, "must not be empty"));
    }
    raw.parse::<usize>()
        .map_err(|_| DomainError::invalid(name, format!("invalid integer: {raw:?}")))
}

/// Builds an RFC 5988-style `Link` header value for a paginated resource.
///
/// Links include `first`, `last`, and when applicable `prev` and `next`.
/// The `base_path` should be the resource path without query string; any
/// additional query parameters are preserved.
pub fn link_header<T>(page: &Page<T>, base_path: &str, extra_query: &[(String, String)]) -> String {
    let total_pages = page.total_pages().max(1);
    let mut links: Vec<String> = Vec::new();
    links.push(link_value(
        base_path,
        1,
        page.per_page,
        extra_query,
        "first",
    ));
    if page.page > 1 {
        let prev = page.page.saturating_sub(1).max(1);
        links.push(link_value(base_path, prev, page.per_page, extra_query, "prev"));
    }
    if page.page < total_pages {
        let next = page.page.saturating_add(1).min(total_pages);
        links.push(link_value(base_path, next, page.per_page, extra_query, "next"));
    }
    links.push(link_value(
        base_path,
        total_pages,
        page.per_page,
        extra_query,
        "last",
    ));
    links.join(", ")
}

fn link_value(
    base_path: &str,
    page: usize,
    per_page: usize,
    extra_query: &[(String, String)],
    rel: &str,
) -> String {
    let mut query = String::new();
    for (k, v) in extra_query {
        if !query.is_empty() {
            query.push('&');
        }
        query.push_str(&crate::url::encode_query_component(k));
        query.push('=');
        query.push_str(&crate::url::encode_query_component(v));
    }
    if !query.is_empty() {
        query.push('&');
    }
    query.push_str("page=");
    query.push_str(&page.to_string());
    query.push_str("&per_page=");
    query.push_str(&per_page.to_string());
    format!("<{base_path}?{query}>; rel=\"{rel}\"")
}

/// Adds pagination headers to a response.
///
/// Sets `X-Total-Count`, `X-Page`, `X-Per-Page`, `X-Total-Pages`, and `Link`.
pub fn apply_pagination_headers<T>(
    mut resp: Response,
    page: &Page<T>,
    base_path: &str,
    extra_query: &[(String, String)],
) -> Response {
    resp.headers
        .set("X-Total-Count", page.total.to_string());
    resp.headers.set("X-Page", page.page.to_string());
    resp.headers.set("X-Per-Page", page.per_page.to_string());
    resp.headers
        .set("X-Total-Pages", page.total_pages().to_string());
    resp.headers
        .set("Link", link_header(page, base_path, extra_query));
    resp
}

/// Convenience: parse pagination from request and return a `PageRequest`.
pub fn page_request_from_request(req: &Request) -> DomainResult<PageRequest> {
    Ok(PaginationQuery::from_request(req)?.to_page_request())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::method::Method;
    use crate::request::Request;

    fn req(target: &str) -> Request {
        Request::new(Method::Get, target).unwrap()
    }

    #[test]
    fn defaults_when_missing() {
        let q = PaginationQuery::from_request(&req("/notes")).unwrap();
        assert_eq!(q.page, DEFAULT_PAGE);
        assert_eq!(q.per_page, DEFAULT_PER_PAGE);
    }

    #[test]
    fn parses_explicit_values() {
        let q = PaginationQuery::from_request(&req("/notes?page=2&per_page=10")).unwrap();
        assert_eq!(q.page, 2);
        assert_eq!(q.per_page, 10);
    }

    #[test]
    fn rejects_zero_page() {
        let err = PaginationQuery::from_request(&req("/notes?page=0")).unwrap_err();
        assert!(matches!(err, DomainError::Invalid { .. }));
    }

    #[test]
    fn link_header_has_first_last_next_prev() {
        let page: Page<i32> = Page {
            items: vec![3, 4],
            page: 2,
            per_page: 2,
            total: 6,
        };
        let link = link_header(&page, "/notes", &[]);
        assert!(link.contains("rel=\"first\""));
        assert!(link.contains("rel=\"prev\""));
        assert!(link.contains("rel=\"next\""));
        assert!(link.contains("rel=\"last\""));
        assert!(link.contains("< /notes?page=1&per_page=2 >".replace(' ', "").as_str()) || link.contains("/notes?page=1&per_page=2"));
    }

    #[test]
    fn apply_headers_sets_counts() {
        let page: Page<i32> = Page {
            items: vec![1],
            page: 1,
            per_page: 10,
            total: 1,
        };
        let resp = Response::new(crate::status::StatusCode::OK);
        let resp = apply_pagination_headers(resp, &page, "/items", &[]);
        assert_eq!(resp.headers.get("X-Total-Count"), Some("1"));
        assert_eq!(resp.headers.get("X-Page"), Some("1"));
        assert_eq!(resp.headers.get("X-Per-Page"), Some("10"));
        assert!(resp.headers.get("Link").is_some());
    }
}
