//! Middleware chain with request-id injection, auth extraction, and CORS.
//!
//! The middleware model is intentionally simple and synchronous: middleware
//! transforms a [`Request`] before handler dispatch, or returns an early
//! [`Response`] (for example, a CORS preflight or auth rejection).

use crate::method::Method;
use crate::request::Request;
use crate::response::Response;
use crate::status::StatusCode;
use depot_core::DomainError;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

/// A unique request identifier attached to a request.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct RequestId(pub u64);

impl RequestId {
    /// Returns the canonical string form used in headers/logs.
    pub fn as_str_value(&self) -> String {
        self.to_string()
    }
}

impl fmt::Display for RequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "req-{}", self.0)
    }
}

/// A monotonically increasing request-id source.
///
/// The generator is deterministic for a given construction and call order,
/// which keeps tests stable.
#[derive(Debug)]
pub struct RequestIdGenerator {
    counter: AtomicU64,
}

impl Default for RequestIdGenerator {
    fn default() -> Self {
        Self::new_starting_at(1)
    }
}

impl RequestIdGenerator {
    /// Creates a generator whose first id is `start`.
    pub fn new_starting_at(start: u64) -> Self {
        RequestIdGenerator {
            counter: AtomicU64::new(start),
        }
    }

    /// Returns the next request id.
    pub fn next_id(&self) -> RequestId {
        RequestId(self.counter.fetch_add(1, Ordering::Relaxed))
    }
}

/// Per-request context produced by middleware.
///
/// Handlers may inspect this context after middleware has populated it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RequestContext {
    /// Request id from `x-request-id` or injected by middleware.
    pub request_id: Option<String>,
    /// Auth identity extracted from `authorization`, if any.
    pub identity: Option<String>,
    /// Origin header, if present.
    pub origin: Option<String>,
}

impl RequestContext {
    /// Builds context from request headers.
    pub fn from_request(req: &Request) -> Self {
        RequestContext {
            request_id: req.headers.get("x-request-id").map(|s| s.to_string()),
            identity: req
                .headers
                .get("x-extracted-identity")
                .map(|s| s.to_string()),
            origin: req.headers.get("origin").map(|s| s.to_string()),
        }
    }

    /// Returns the request id or a fallback marker.
    pub fn request_id_or_unknown(&self) -> &str {
        self.request_id.as_deref().unwrap_or("req-unknown")
    }
}

/// Trait for extracting an auth identity from a request.
pub trait AuthExtractor: Send + Sync {
    /// Returns the identity on success, or a domain error.
    fn extract(&self, req: &Request) -> Result<String, DomainError>;

    /// Human-readable extractor name for diagnostics/tests.
    fn name(&self) -> &str {
        "auth-extractor"
    }
}

/// Default extractor: uses the raw `Authorization` header value.
#[derive(Debug, Default, Clone, Copy)]
pub struct HeaderAuthExtractor;

impl AuthExtractor for HeaderAuthExtractor {
    fn extract(&self, req: &Request) -> Result<String, DomainError> {
        req.headers
            .get("authorization")
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| DomainError::invalid("authorization", "header is missing"))
    }

    fn name(&self) -> &str {
        "header-auth"
    }
}

/// Middleware outcome.
#[derive(Debug)]
pub enum MiddlewareOutcome {
    /// Continue with the (possibly modified) request.
    Continue(Request),
    /// Stop processing and return this response immediately.
    Respond(Response),
}

impl MiddlewareOutcome {
    /// Returns true when the outcome is a response.
    pub fn is_response(&self) -> bool {
        matches!(self, MiddlewareOutcome::Respond(_))
    }
}

/// A synchronous request middleware.
pub trait Middleware: Send + Sync {
    /// Runs middleware logic.
    fn handle(&self, req: Request) -> MiddlewareOutcome;

    /// Name used in logs/diagnostics.
    fn name(&self) -> &str;
}

/// Request-id middleware.
///
/// If `x-request-id` is present, it is preserved. Otherwise a deterministic id
/// from the configured generator is injected.
pub struct RequestIdMiddleware {
    generator: RequestIdGenerator,
}

impl fmt::Debug for RequestIdMiddleware {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RequestIdMiddleware").finish_non_exhaustive()
    }
}

impl Default for RequestIdMiddleware {
    fn default() -> Self {
        Self::new()
    }
}

impl RequestIdMiddleware {
    /// Creates middleware with a default generator starting at 1.
    pub fn new() -> Self {
        RequestIdMiddleware {
            generator: RequestIdGenerator::default(),
        }
    }

    /// Creates middleware with a custom generator.
    pub fn with_generator(generator: RequestIdGenerator) -> Self {
        RequestIdMiddleware { generator }
    }

    /// Returns the next id that would be injected for a missing header.
    pub fn next_id(&self) -> RequestId {
        self.generator.next_id()
    }
}

impl Middleware for RequestIdMiddleware {
    fn handle(&self, mut req: Request) -> MiddlewareOutcome {
        if !req.headers.contains("x-request-id") {
            let id = self.generator.next_id().to_string();
            req.headers.set("x-request-id", id);
        }
        MiddlewareOutcome::Continue(req)
    }

    fn name(&self) -> &str {
        "request-id"
    }
}

/// Simple in-memory request logger.
///
/// The logger stores formatted request summaries. It uses interior mutability
/// through a mutex-like pattern is not available in std without sync overhead;
/// instead, `LoggingMiddleware` records into an owned `Vec` via `&mut self` in
/// tests through [`LoggingRecorder`], and provides a middleware wrapper that
/// pushes to a shared buffer behind `std::sync::Mutex`.
pub struct LoggingMiddleware {
    records: std::sync::Mutex<Vec<String>>,
}

impl fmt::Debug for LoggingMiddleware {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let count = self.records.lock().map(|r| r.len()).unwrap_or(0);
        f.debug_struct("LoggingMiddleware")
            .field("records", &count)
            .finish()
    }
}

impl Default for LoggingMiddleware {
    fn default() -> Self {
        Self::new()
    }
}

impl LoggingMiddleware {
    /// Creates an empty logging middleware.
    pub fn new() -> Self {
        LoggingMiddleware {
            records: std::sync::Mutex::new(Vec::new()),
        }
    }

    /// Returns a snapshot of recorded log lines.
    pub fn records(&self) -> Vec<String> {
        self.records
            .lock()
            .map(|r| r.clone())
            .unwrap_or_else(|_| Vec::new())
    }

    /// Clears recorded log lines.
    pub fn clear(&self) {
        if let Ok(mut r) = self.records.lock() {
            r.clear();
        }
    }

    /// Records one request summary line.
    pub fn record_request(&self, req: &Request) {
        let rid = req
            .headers
            .get("x-request-id")
            .unwrap_or("req-unknown")
            .to_string();
        let line = format!("{} {} {}", rid, req.method.as_str(), req.path);
        if let Ok(mut records) = self.records.lock() {
            records.push(line);
        }
    }
}

impl Middleware for LoggingMiddleware {
    fn handle(&self, req: Request) -> MiddlewareOutcome {
        self.record_request(&req);
        MiddlewareOutcome::Continue(req)
    }

    fn name(&self) -> &str {
        "logging"
    }
}

/// CORS configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorsConfig {
    /// Allowed origin value, or `*`.
    pub allow_origin: String,
    /// Allowed methods for preflight responses.
    pub allow_methods: Vec<Method>,
    /// Allowed request headers for preflight responses.
    pub allow_headers: Vec<String>,
    /// Whether to include `Access-Control-Allow-Credentials: true`.
    pub allow_credentials: bool,
    /// Preflight cache max age in seconds.
    pub max_age: u64,
}

impl Default for CorsConfig {
    fn default() -> Self {
        CorsConfig {
            allow_origin: "*".to_string(),
            allow_methods: vec![
                Method::Get,
                Method::Post,
                Method::Put,
                Method::Patch,
                Method::Delete,
                Method::Options,
            ],
            allow_headers: vec![
                "content-type".to_string(),
                "authorization".to_string(),
                "x-request-id".to_string(),
            ],
            allow_credentials: false,
            max_age: 300,
        }
    }
}

impl CorsConfig {
    /// Returns the Allow-Methods header value.
    pub fn allow_methods_value(&self) -> String {
        self.allow_methods
            .iter()
            .map(|m| m.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Returns the Allow-Headers header value.
    pub fn allow_headers_value(&self) -> String {
        self.allow_headers.join(", ")
    }
}

/// CORS middleware.
///
/// Handles `OPTIONS` preflight requests by returning `204 No Content` with CORS
/// headers. For non-preflight requests it adds `Vary: Origin` and allows the
/// response layer to add CORS headers via [`CorsMiddleware::apply_to_response`].
pub struct CorsMiddleware {
    config: CorsConfig,
}

impl fmt::Debug for CorsMiddleware {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CorsMiddleware")
            .field("config", &self.config)
            .finish()
    }
}

impl CorsMiddleware {
    /// Creates middleware with an explicit config.
    pub fn new(config: CorsConfig) -> Self {
        CorsMiddleware { config }
    }

    /// Creates middleware with default config.
    pub fn default_cors() -> Self {
        CorsMiddleware::new(CorsConfig::default())
    }

    /// Returns the active config.
    pub fn config(&self) -> &CorsConfig {
        &self.config
    }

    /// Adds CORS headers to a response.
    pub fn apply_to_response(&self, mut resp: Response) -> Response {
        resp.headers
            .set("Access-Control-Allow-Origin", &self.config.allow_origin);
        if self.config.allow_credentials {
            resp.headers
                .set("Access-Control-Allow-Credentials", "true");
        }
        resp.headers.append("Vary", "Origin");
        resp
    }

    fn preflight_response(&self) -> Response {
        let mut resp = Response::new(StatusCode::NO_CONTENT);
        resp.headers
            .set("Access-Control-Allow-Origin", &self.config.allow_origin);
        resp.headers
            .set("Access-Control-Allow-Methods", self.config.allow_methods_value());
        resp.headers
            .set("Access-Control-Allow-Headers", self.config.allow_headers_value());
        resp.headers
            .set("Access-Control-Max-Age", self.config.max_age.to_string());
        if self.config.allow_credentials {
            resp.headers
                .set("Access-Control-Allow-Credentials", "true");
        }
        resp.headers.append("Vary", "Origin");
        resp
    }
}

impl Middleware for CorsMiddleware {
    fn handle(&self, mut req: Request) -> MiddlewareOutcome {
        if req.method == Method::Options {
            return MiddlewareOutcome::Respond(self.preflight_response());
        }
        req.headers.append("Vary", "Origin");
        MiddlewareOutcome::Continue(req)
    }

    fn name(&self) -> &str {
        "cors"
    }
}

/// Auth middleware using a pluggable extractor.
///
/// On success, the extracted identity is stored in the `x-extracted-identity`
/// request header so handlers can read it without coupling to middleware types.
pub struct AuthMiddleware {
    extractor: Box<dyn AuthExtractor>,
    required: bool,
}

impl fmt::Debug for AuthMiddleware {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthMiddleware")
            .field("extractor", &self.extractor.name())
            .field("required", &self.required)
            .finish()
    }
}

impl Default for AuthMiddleware {
    fn default() -> Self {
        Self::required()
    }
}

impl AuthMiddleware {
    /// Creates auth middleware that requires a valid identity.
    pub fn required() -> Self {
        AuthMiddleware {
            extractor: Box::new(HeaderAuthExtractor),
            required: true,
        }
    }

    /// Creates auth middleware with a custom extractor.
    pub fn with_extractor(extractor: Box<dyn AuthExtractor>) -> Self {
        AuthMiddleware {
            extractor,
            required: true,
        }
    }

    /// Creates optional auth middleware. Missing/invalid auth is ignored and
    /// request processing continues without identity.
    pub fn optional() -> Self {
        AuthMiddleware {
            extractor: Box::new(HeaderAuthExtractor),
            required: false,
        }
    }

    /// Marks this middleware as required or optional.
    pub fn set_required(mut self, required: bool) -> Self {
        self.required = required;
        self
    }

    /// Returns true when auth is required.
    pub fn is_required(&self) -> bool {
        self.required
    }

    fn unauthorized_response(&self, detail: &str) -> Response {
        let body = crate::json::object()
            .field("type", "depot:auth:unauthorized")
            .field("title", "Unauthorized")
            .field("status", 401_i64)
            .field("detail", detail)
            .field("code", "unauthorized")
            .build()
            .to_json_bytes();
        Response::json_bytes(StatusCode::UNAUTHORIZED, body)
            .with_header("Content-Type", "application/problem+json; charset=utf-8")
            .with_header("WWW-Authenticate", "Bearer")
    }
}

impl Middleware for AuthMiddleware {
    fn handle(&self, mut req: Request) -> MiddlewareOutcome {
        match self.extractor.extract(&req) {
            Ok(identity) => {
                req.headers.set("x-extracted-identity", identity);
                MiddlewareOutcome::Continue(req)
            }
            Err(err) => {
                if self.required {
                    MiddlewareOutcome::Respond(self.unauthorized_response(&err.to_string()))
                } else {
                    MiddlewareOutcome::Continue(req)
                }
            }
        }
    }

    fn name(&self) -> &str {
        "auth"
    }
}

/// Middleware stack executed in insertion order.
pub struct MiddlewareStack {
    middleware: Vec<Box<dyn Middleware>>,
}

impl fmt::Debug for MiddlewareStack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.middleware.iter().map(|m| m.name()).collect();
        f.debug_struct("MiddlewareStack")
            .field("middleware", &names)
            .finish()
    }
}

impl Default for MiddlewareStack {
    fn default() -> Self {
        Self::new()
    }
}

impl MiddlewareStack {
    /// Creates an empty stack.
    pub fn new() -> Self {
        MiddlewareStack {
            middleware: Vec::new(),
        }
    }

    /// Adds a middleware to the stack.
    pub fn push<T: Middleware + 'static>(&mut self, mw: T) {
        self.middleware.push(Box::new(mw));
    }

    /// Adds a middleware and returns the stack for chaining.
    pub fn with<T: Middleware + 'static>(mut self, mw: T) -> Self {
        self.push(mw);
        self
    }

    /// Returns middleware names in execution order.
    pub fn names(&self) -> Vec<&str> {
        self.middleware.iter().map(|m| m.name()).collect()
    }

    /// Executes middleware in order. Returns either the final request or an
    /// early response.
    pub fn execute(&self, mut req: Request) -> Result<Request, Response> {
        for mw in &self.middleware {
            match mw.handle(req) {
                MiddlewareOutcome::Continue(next) => req = next,
                MiddlewareOutcome::Respond(resp) => return Err(resp),
            }
        }
        Ok(req)
    }

    /// Executes middleware and then the handler.
    pub fn run<H>(&self, req: Request, handler: H) -> Response
    where
        H: FnOnce(Request) -> Response,
    {
        match self.execute(req) {
            Ok(req) => handler(req),
            Err(resp) => resp,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::method::Method;

    #[test]
    fn request_id_generator_is_monotonic() {
        let gen = RequestIdGenerator::default();
        let a = gen.next_id();
        let b = gen.next_id();
        let c = gen.next_id();
        assert_eq!(a.0 + 1, b.0);
        assert_eq!(b.0 + 1, c.0);
    }

    #[test]
    fn request_id_middleware_injects_header() {
        let mw = RequestIdMiddleware::new();
        let req = Request::new(Method::Get, "/notes").unwrap();
        match mw.handle(req) {
            MiddlewareOutcome::Continue(req) => {
                assert_eq!(req.headers.get("x-request-id"), Some("req-1"));
            }
            MiddlewareOutcome::Respond(_) => panic!("expected continue"),
        }
    }

    #[test]
    fn request_id_middleware_preserves_existing() {
        let mw = RequestIdMiddleware::new();
        let mut req = Request::new(Method::Get, "/notes").unwrap();
        req.headers.set("x-request-id", "req-fixed");
        match mw.handle(req) {
            MiddlewareOutcome::Continue(req) => {
                assert_eq!(req.headers.get("x-request-id"), Some("req-fixed"));
            }
            MiddlewareOutcome::Respond(_) => panic!("expected continue"),
        }
    }

    #[test]
    fn logging_middleware_records() {
        let mw = LoggingMiddleware::new();
        let mut req = Request::new(Method::Get, "/notes").unwrap();
        req.headers.set("x-request-id", "req-1");
        let out = mw.handle(req);
        assert!(matches!(out, MiddlewareOutcome::Continue(_)));
        let records = mw.records();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0], "req-1 GET /notes");
    }

    #[test]
    fn cors_preflight_returns_204() {
        let cors = CorsMiddleware::default_cors();
        let req = Request::new(Method::Options, "/notes").unwrap();
        match cors.handle(req) {
            MiddlewareOutcome::Respond(resp) => {
                assert_eq!(resp.status, StatusCode::NO_CONTENT);
                assert_eq!(resp.headers.get("Access-Control-Allow-Origin"), Some("*"));
            }
            MiddlewareOutcome::Continue(_) => panic!("expected preflight response"),
        }
    }

    #[test]
    fn auth_required_rejects_missing_header() {
        let auth = AuthMiddleware::required();
        let req = Request::new(Method::Get, "/notes").unwrap();
        match auth.handle(req) {
            MiddlewareOutcome::Respond(resp) => {
                assert_eq!(resp.status, StatusCode::UNAUTHORIZED);
                assert_eq!(resp.headers.get("WWW-Authenticate"), Some("Bearer"));
            }
            MiddlewareOutcome::Continue(_) => panic!("expected 401"),
        }
    }

    #[test]
    fn auth_optional_allows_missing_header() {
        let auth = AuthMiddleware::optional();
        let req = Request::new(Method::Get, "/notes").unwrap();
        match auth.handle(req) {
            MiddlewareOutcome::Continue(req) => {
                assert!(req.headers.get("x-extracted-identity").is_none());
            }
            MiddlewareOutcome::Respond(_) => panic!("optional auth should continue"),
        }
    }

    #[test]
    fn stack_runs_in_order() {
        let logger = std::sync::Arc::new(LoggingMiddleware::new());
        let logger_mw = ArcLogging(logger.clone());
        let stack = MiddlewareStack::new()
            .with(RequestIdMiddleware::new())
            .with(logger_mw);
        let req = Request::new(Method::Get, "/ok").unwrap();
        let resp = stack.run(req, |_req| Response::text(StatusCode::OK, "ok"));
        assert_eq!(resp.status, StatusCode::OK);
        let records = logger.records();
        assert_eq!(records.len(), 1);
        assert!(records[0].contains("req-1 GET /ok"));
    }

    struct ArcLogging(std::sync::Arc<LoggingMiddleware>);
    impl Middleware for ArcLogging {
        fn handle(&self, req: Request) -> MiddlewareOutcome {
            self.0.handle(req)
        }
        fn name(&self) -> &str {
            "arc-logging"
        }
    }
}
