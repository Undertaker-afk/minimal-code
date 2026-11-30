//! `depot-api` — a minimal, std-only HTTP/1.1 API layer for the depot workspace.
//!
//! This crate provides the HTTP edge for depot services. It intentionally depends
//! only on `std` and `depot-core` (no crates.io dependencies, no async runtime).
//!
//! # Module structure
//!
//! - [`method`] — HTTP method enum with parsing and display.
//! - [`status`] — HTTP status codes and reason phrases.
//! - [`headers`] — Case-insensitive HTTP header map with repeated-field support.
//! - [`request`] — HTTP/1.1 request representation and wire parser, including
//!   `Content-Length` bodies, chunked transfer decoding, and size/format limits.
//! - [`response`] — HTTP response representation and wire serializer.
//! - [`url`] — Percent-decoding, query-string parsing with repeated keys, and
//!   small path utilities.
//! - [`json`] — A small internal JSON value/writer used for response bodies;
//!   no external JSON dependency.
//! - [`problem`] — Problem-body construction and mapping from [`depot_core::DomainError`]
//!   to HTTP status codes.
//! - [`router`] — Path-parameter router with method matching, 404/405 handling,
//!   and handler dispatch.
//! - [`middleware`] — Middleware chain with logging into a `Vec`, request-id
//!   injection, auth-header extraction via a trait, and CORS.
//! - [`validate`] — Request validation helpers that produce domain/HTTP-friendly
//!   errors.
//! - [`pagination`] — `Link` header generation from [`depot_core::Page`] and
//!   pagination query parsing helpers.
//! - [`notes`] — In-memory "warehouse notes" demo app (CRUD handlers) exercising
//!   the parser, router, middleware, JSON, validation, and error mapping.
//! - [`server`] — Blocking [`std::net::TcpListener`] server function for the demo
//!   binary. Tests exercise parser/router directly and do not open sockets.
//!
//! # Design notes
//!
//! - **No unsafe**, no `todo!()`, no external crates.
//! - Money is never represented as `f64`; monetary values come from `depot-core`.
//! - Errors use [`depot_core::DomainError`] / [`depot_core::DomainResult`] where
//!   domain semantics apply; protocol parsing uses [`request::ParseError`].
//! - Deterministic behavior: no randomness, no real-time clocks in logic. The
//!   request-id middleware accepts an injected id/source.

pub mod headers;
pub mod json;
pub mod method;
pub mod middleware;
pub mod notes;
pub mod pagination;
pub mod problem;
pub mod request;
pub mod response;
pub mod router;
pub mod server;
pub mod status;
pub mod url;
pub mod validate;

pub use headers::Headers;
pub use method::Method;
pub use middleware::{AuthExtractor, CorsConfig, Middleware, MiddlewareStack, RequestContext};
pub use problem::Problem;
pub use request::{ParseError, Request};
pub use response::Response;
pub use router::{Handler, RouteMatch, Router};
pub use status::StatusCode;
