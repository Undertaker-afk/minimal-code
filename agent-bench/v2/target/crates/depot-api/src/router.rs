//! Path-parameter router with method matching and 404/405 handling.
//!
//! Routes are registered as patterns like `/notes/:id/items/:item_id`. Path
//! segments beginning with `:` capture a single decoded segment. Matching is
//! deterministic: routes are tried in registration order, and the first path
//! match wins for method dispatch.

use crate::method::Method;
use crate::problem;
use crate::request::Request;
use crate::response::Response;
use crate::status::StatusCode;
use crate::url;
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

/// Shared handler trait-object type.
pub type HandlerFn = Arc<dyn Fn(Request, RouteMatch) -> Response + Send + Sync>;

/// A handler that can be constructed from function pointers or closures.
#[derive(Clone)]
pub struct Handler {
    inner: HandlerFn,
}

impl Handler {
    /// Wraps a shared handler function.
    pub fn new<F>(f: F) -> Self
    where
        F: Fn(Request, RouteMatch) -> Response + Send + Sync + 'static,
    {
        Handler { inner: Arc::new(f) }
    }

    /// Wraps a plain function pointer.
    pub fn from_fn(f: fn(Request, RouteMatch) -> Response) -> Self {
        Handler { inner: Arc::new(f) }
    }

    /// Invokes the handler.
    pub fn call(&self, req: Request, m: RouteMatch) -> Response {
        (self.inner)(req, m)
    }
}

impl fmt::Debug for Handler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Handler(..)")
    }
}

impl From<fn(Request, RouteMatch) -> Response> for Handler {
    fn from(value: fn(Request, RouteMatch) -> Response) -> Self {
        Handler::from_fn(value)
    }
}

/// A matched route with extracted path parameters.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RouteMatch {
    /// Matched route pattern.
    pub pattern: String,
    /// Extracted path params by name (without `:`).
    pub params: BTreeMap<String, String>,
}

impl RouteMatch {
    /// Creates an empty route match.
    pub fn new(pattern: impl Into<String>) -> Self {
        RouteMatch {
            pattern: pattern.into(),
            params: BTreeMap::new(),
        }
    }

    /// Returns a path parameter.
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params.get(name).map(|s| s.as_str())
    }

    /// Returns a path parameter or a 400 response.
    pub fn require_param(&self, name: &str) -> Result<&str, Response> {
        self.param(name).ok_or_else(|| {
            problem::protocol_problem(
                StatusCode::BAD_REQUEST,
                "missing_path_param",
                format!("missing required path parameter {name:?}"),
            )
        })
    }

    /// Inserts a parameter.
    pub fn insert(&mut self, name: impl Into<String>, value: impl Into<String>) {
        self.params.insert(name.into(), value.into());
    }
}

#[derive(Clone)]
struct Route {
    method: Method,
    pattern: String,
    segments: Vec<PatternSegment>,
    handler: Handler,
}

impl fmt::Debug for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Route")
            .field("method", &self.method)
            .field("pattern", &self.pattern)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PatternSegment {
    Literal(String),
    Param(String),
}

/// HTTP router.
#[derive(Default, Clone)]
pub struct Router {
    routes: Vec<Route>,
}

impl fmt::Debug for Router {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Router")
            .field("routes", &self.routes)
            .finish()
    }
}

impl Router {
    /// Creates an empty router.
    pub fn new() -> Self {
        Router { routes: Vec::new() }
    }

    /// Registers a route with a handler.
    pub fn route(mut self, method: Method, pattern: impl Into<String>, handler: Handler) -> Self {
        self.add_route(method, pattern, handler);
        self
    }

    /// Registers a route mutably.
    pub fn add_route(&mut self, method: Method, pattern: impl Into<String>, handler: Handler) {
        let pattern = pattern.into();
        let segments = parse_pattern(&pattern);
        self.routes.push(Route {
            method,
            pattern,
            segments,
            handler,
        });
    }

    /// Registers a route with a plain function pointer.
    pub fn route_fn(
        self,
        method: Method,
        pattern: impl Into<String>,
        handler: fn(Request, RouteMatch) -> Response,
    ) -> Self {
        self.route(method, pattern, Handler::from_fn(handler))
    }

    /// Convenience registration helpers.
    pub fn get(self, pattern: impl Into<String>, handler: Handler) -> Self {
        self.route(Method::Get, pattern, handler)
    }
    pub fn post(self, pattern: impl Into<String>, handler: Handler) -> Self {
        self.route(Method::Post, pattern, handler)
    }
    pub fn put(self, pattern: impl Into<String>, handler: Handler) -> Self {
        self.route(Method::Put, pattern, handler)
    }
    pub fn patch(self, pattern: impl Into<String>, handler: Handler) -> Self {
        self.route(Method::Patch, pattern, handler)
    }
    pub fn delete(self, pattern: impl Into<String>, handler: Handler) -> Self {
        self.route(Method::Delete, pattern, handler)
    }

    /// Convenience registration helpers for function pointers.
    pub fn get_fn(self, pattern: impl Into<String>, handler: fn(Request, RouteMatch) -> Response) -> Self {
        self.route_fn(Method::Get, pattern, handler)
    }
    pub fn post_fn(self, pattern: impl Into<String>, handler: fn(Request, RouteMatch) -> Response) -> Self {
        self.route_fn(Method::Post, pattern, handler)
    }
    pub fn put_fn(self, pattern: impl Into<String>, handler: fn(Request, RouteMatch) -> Response) -> Self {
        self.route_fn(Method::Put, pattern, handler)
    }
    pub fn delete_fn(self, pattern: impl Into<String>, handler: fn(Request, RouteMatch) -> Response) -> Self {
        self.route_fn(Method::Delete, pattern, handler)
    }

    /// Returns registered route patterns and methods.
    pub fn routes(&self) -> Vec<(Method, String)> {
        self.routes
            .iter()
            .map(|r| (r.method.clone(), r.pattern.clone()))
            .collect()
    }

    /// Dispatches a request.
    ///
    /// - If a path+method matches, the handler runs.
    /// - If the path matches but method does not, returns 405 with `Allow`.
    /// - If no path matches, returns 404.
    pub fn dispatch(&self, req: Request) -> Response {
        let path_segments = match url::path_segments(&req.path) {
            Ok(s) => s,
            Err(e) => {
                return problem::protocol_problem(
                    StatusCode::BAD_REQUEST,
                    "invalid_path",
                    format!("invalid request path: {e}"),
                )
            }
        };

        let mut path_matched = false;
        let mut allowed: Vec<Method> = Vec::new();

        for route in &self.routes {
            if let Some(params) = match_segments(&route.segments, &path_segments) {
                path_matched = true;
                if !allowed.iter().any(|m| m == &route.method) {
                    allowed.push(route.method.clone());
                }
                if route.method == req.method {
                    let mut m = RouteMatch::new(&route.pattern);
                    m.params = params;
                    return route.handler.call(req, m);
                }
            }
        }

        if path_matched {
            if req.method == Method::Options {
                let mut resp = Response::new(StatusCode::NO_CONTENT);
                let allow = allowed
                    .iter()
                    .map(|m| m.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                if !allow.is_empty() {
                    resp.headers.set("Allow", allow);
                }
                return resp;
            }
            return problem::method_not_allowed(&allowed);
        }

        problem::not_found(&req.path)
    }
}

/// Builds a router and returns it. Convenience for tests.
pub fn router() -> Router {
    Router::new()
}

fn parse_pattern(pattern: &str) -> Vec<PatternSegment> {
    let normalized = if pattern.is_empty() { "/" } else { pattern };
    normalized
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|seg| {
            if let Some(name) = seg.strip_prefix(':') {
                PatternSegment::Param(name.to_string())
            } else {
                PatternSegment::Literal(seg.to_string())
            }
        })
        .collect()
}

fn match_segments(pattern: &[PatternSegment], path: &[String]) -> Option<BTreeMap<String, String>> {
    if pattern.len() != path.len() {
        return None;
    }
    let mut params = BTreeMap::new();
    for (p, value) in pattern.iter().zip(path.iter()) {
        match p {
            PatternSegment::Literal(lit) => {
                let decoded_lit = url::percent_decode(lit).ok()?;
                if &decoded_lit != value {
                    return None;
                }
            }
            PatternSegment::Param(name) => {
                if name.is_empty() {
                    return None;
                }
                params.insert(name.clone(), value.clone());
            }
        }
    }
    Some(params)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::method::Method;

    fn ok_handler(_req: Request, m: RouteMatch) -> Response {
        let id = m.param("id").unwrap_or("none");
        Response::text(StatusCode::OK, id)
    }

    fn list_handler(_req: Request, _m: RouteMatch) -> Response {
        Response::text(StatusCode::OK, "list")
    }

    #[test]
    fn routes_path_param() {
        let router = Router::new().get("/orders/:id", Handler::from_fn(ok_handler));
        let req = Request::new(Method::Get, "/orders/42").unwrap();
        let resp = router.dispatch(req);
        assert_eq!(resp.status, StatusCode::OK);
        assert_eq!(resp.body_text().unwrap(), "42");
    }

    #[test]
    fn returns_404_for_unknown_path() {
        let router = Router::new().get("/orders/:id", Handler::from_fn(ok_handler));
        let req = Request::new(Method::Get, "/missing").unwrap();
        let resp = router.dispatch(req);
        assert_eq!(resp.status, StatusCode::NOT_FOUND);
    }

    #[test]
    fn returns_405_with_allow() {
        let router = Router::new()
            .get("/orders/:id", Handler::from_fn(ok_handler))
            .delete("/orders/:id", Handler::from_fn(ok_handler));
        let req = Request::new(Method::Post, "/orders/1").unwrap();
        let resp = router.dispatch(req);
        assert_eq!(resp.status, StatusCode::METHOD_NOT_ALLOWED);
        let allow = resp.headers.get("Allow").unwrap();
        assert!(allow.contains("GET"));
        assert!(allow.contains("DELETE"));
    }

    #[test]
    fn options_on_matched_path_returns_allow() {
        let router = Router::new()
            .get("/items", Handler::from_fn(list_handler))
            .post("/items", Handler::from_fn(list_handler));
        let req = Request::new(Method::Options, "/items").unwrap();
        let resp = router.dispatch(req);
        assert_eq!(resp.status, StatusCode::NO_CONTENT);
        assert!(resp.headers.get("Allow").is_some());
    }

    #[test]
    fn decoded_param() {
        let router = Router::new().get("/notes/:id", Handler::from_fn(ok_handler));
        let req = Request::new(Method::Get, "/notes/hello%20world").unwrap();
        let resp = router.dispatch(req);
        assert_eq!(resp.status, StatusCode::OK);
        assert_eq!(resp.body_text().unwrap(), "hello world");
    }

    #[test]
    fn closure_handler_captures_state() {
        let prefix = "note:".to_string();
        let router = Router::new().get(
            "/notes/:id",
            Handler::new(move |_req, m| {
                let id = m.param("id").unwrap_or("?");
                Response::text(StatusCode::OK, format!("{prefix}{id}"))
            }),
        );
        let req = Request::new(Method::Get, "/notes/7").unwrap();
        let resp = router.dispatch(req);
        assert_eq!(resp.body_text().unwrap(), "note:7");
    }
}
