# Worker w10 — crate `depot-api`

Your crate: `target/crates/depot-api/` (currently a stub lib.rs). You own it completely; write nothing else.

## Scope
HTTP API layer, std only. Modules: a minimal HTTP/1.1 request parser (request line, headers case-insensitive, Content-Length body, chunked transfer decoding, limits & errors) and response serializer, URL/path utilities (percent-decoding, query string parsing with repeated keys), a router with path params (/orders/:id), method matching, 404/405 handling, middleware chain (logging into a Vec, request-id, auth header extraction via a trait, CORS), JSON-ish response building with a small internal writer (do not depend on depot-store), error mapping from depot-core DomainError to HTTP status codes + problem bodies, request validation helpers, pagination link headers from Page, an in-memory demo app with handlers for a 'warehouse notes' resource (CRUD) to exercise everything, and a blocking TcpListener server function (only used from an example binary in src/bin; tests use the parser/router directly, no sockets).

Design the module structure first (write it as the crate-level doc comment in lib.rs), then
implement module by module with tests in `tests/`. Aim for ~2,400-3,000 lines total.
