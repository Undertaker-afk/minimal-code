//! Blocking TCP server for the demo API.
//!
//! The server is intentionally small and synchronous. It is suitable for local
//! demos and integration smoke tests that choose to bind an ephemeral port.
//! Most crate tests should exercise [`crate::request::Request`] parsing and
//! [`crate::router::Router`] dispatch directly without opening sockets.

use crate::request::{ParseError, ParseLimits, Request};
use crate::response::Response;
use crate::status::StatusCode;
use std::io::{self, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Server configuration.
#[derive(Debug, Clone)]
pub struct ServerConfig {
    /// Address to bind, e.g. `127.0.0.1:8080`.
    pub bind_addr: String,
    /// Parser limits for incoming requests.
    pub limits: ParseLimits,
    /// Read timeout applied to accepted connections.
    pub read_timeout: Option<Duration>,
    /// Write timeout applied to accepted connections.
    pub write_timeout: Option<Duration>,
}

impl Default for ServerConfig {
    fn default() -> Self {
        ServerConfig {
            bind_addr: "127.0.0.1:0".to_string(),
            limits: ParseLimits::default(),
            read_timeout: Some(Duration::from_secs(5)),
            write_timeout: Some(Duration::from_secs(5)),
        }
    }
}

impl ServerConfig {
    /// Creates a config bound to the given address.
    pub fn new(bind_addr: impl Into<String>) -> Self {
        ServerConfig {
            bind_addr: bind_addr.into(),
            ..ServerConfig::default()
        }
    }
}

/// A handle that can request server shutdown.
///
/// The server loop checks this flag between accepted connections; it is a
/// cooperative shutdown signal.
#[derive(Clone, Debug, Default)]
pub struct ShutdownSignal {
    flag: Arc<AtomicBool>,
}

impl ShutdownSignal {
    /// Creates a new unset shutdown signal.
    pub fn new() -> Self {
        ShutdownSignal {
            flag: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Requests shutdown.
    pub fn shutdown(&self) {
        self.flag.store(true, Ordering::Relaxed);
    }

    /// Returns whether shutdown has been requested.
    pub fn is_shutdown(&self) -> bool {
        self.flag.load(Ordering::Relaxed)
    }
}

/// Runs a blocking HTTP/1.1 server.
///
/// The `handler` receives each parsed request and returns a response. Parse
/// errors are converted to 400/413/etc problem responses when possible. I/O
/// failures on an individual connection are reported through the returned error
/// only when accepting fails; per-connection handler/parse errors are converted
/// to responses where possible.
pub fn serve<H>(config: ServerConfig, shutdown: ShutdownSignal, handler: H) -> io::Result<()>
where
    H: Fn(Request) -> Response + Send + Sync + 'static,
{
    let listener = TcpListener::bind(&config.bind_addr)?;
    listener.set_nonblocking(true)?;
    let handler = Arc::new(handler);

    while !shutdown.is_shutdown() {
        match listener.accept() {
            Ok((stream, _addr)) => {
                if shutdown.is_shutdown() {
                    break;
                }
                let handler = Arc::clone(&handler);
                let limits = config.limits;
                let read_timeout = config.read_timeout;
                let write_timeout = config.write_timeout;
                // Single-threaded handling keeps the crate deterministic and
                // avoids spawning threads in tests/demos unless explicitly wanted.
                let _ = handle_connection(stream, &limits, read_timeout, write_timeout, &*handler);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }

    Ok(())
}

/// Handles one connection by reading one request and writing one response.
///
/// This is intentionally simple (no keep-alive loop) because the crate is a
/// std-only demo API layer.
pub fn handle_connection<H>(
    mut stream: TcpStream,
    limits: &ParseLimits,
    read_timeout: Option<Duration>,
    write_timeout: Option<Duration>,
    handler: &H,
) -> io::Result<()>
where
    H: Fn(Request) -> Response,
{
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(read_timeout)?;
    stream.set_write_timeout(write_timeout)?;

    let response = match read_request_from_stream(&mut stream, limits) {
        Ok(req) => handler(req),
        Err(err) => parse_error_response(&err),
    };

    let bytes = response.to_bytes();
    stream.write_all(&bytes)?;
    stream.flush()?;
    Ok(())
}

fn read_request_from_stream(stream: &mut TcpStream, limits: &ParseLimits) -> Result<Request, ParseError> {
    // Request::read_from_with_limits reads from any Read. TcpStream is Read.
    Request::read_from_with_limits(stream, limits)
}

/// Maps parser errors to HTTP responses.
pub fn parse_error_response(err: &ParseError) -> Response {
    match err {
        ParseError::Incomplete => crate::problem::protocol_problem(
            StatusCode::BAD_REQUEST,
            "incomplete_request",
            "incomplete HTTP request",
        ),
        ParseError::BadRequestLine(msg)
        | ParseError::BadHeader(msg)
        | ParseError::BadContentLength(msg)
        | ParseError::BadTransferEncoding(msg)
        | ParseError::BadChunkedBody(msg)
        | ParseError::BadTarget(msg) => {
            crate::problem::protocol_problem(StatusCode::BAD_REQUEST, "bad_request", msg.clone())
        }
        ParseError::UnsupportedVersion(v) => crate::problem::protocol_problem(
            StatusCode::BAD_REQUEST,
            "unsupported_version",
            format!("unsupported HTTP version: {v}"),
        ),
        ParseError::InvalidMethod(e) => crate::problem::protocol_problem(
            StatusCode::BAD_REQUEST,
            "invalid_method",
            e.to_string(),
        ),
        ParseError::LimitExceeded(what) => {
            let status = if *what == "body too large" {
                StatusCode::PAYLOAD_TOO_LARGE
            } else {
                StatusCode::BAD_REQUEST
            };
            crate::problem::protocol_problem(status, "limit_exceeded", format!("limit exceeded: {what}"))
        }
        ParseError::Url(e) => crate::problem::protocol_problem(
            StatusCode::BAD_REQUEST,
            "invalid_url",
            e.to_string(),
        ),
        ParseError::InvalidUtf8(what) => crate::problem::protocol_problem(
            StatusCode::BAD_REQUEST,
            "invalid_utf8",
            format!("invalid UTF-8 in {what}"),
        ),
        ParseError::Io(e) => crate::problem::protocol_problem(
            StatusCode::BAD_REQUEST,
            "io_error",
            format!("I/O error: {e}"),
        ),
    }
}

/// Convenience helper for tests: parse raw bytes and dispatch through handler.
pub fn dispatch_raw<H>(input: &[u8], handler: &H) -> Response
where
    H: Fn(Request) -> Response,
{
    match Request::parse(input) {
        Ok(req) => handler(req),
        Err(err) => parse_error_response(&err),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatch_raw_parses_and_handles() {
        let raw = b"GET /ok HTTP/1.1\r\nHost: localhost\r\n\r\n";
        let handler = |_req: Request| Response::text(StatusCode::OK, "ok");
        let resp = dispatch_raw(raw, &handler);
        assert_eq!(resp.status, StatusCode::OK);
    }

    #[test]
    fn parse_error_maps_to_400() {
        let resp = parse_error_response(&ParseError::BadRequestLine("x".into()));
        assert_eq!(resp.status, StatusCode::BAD_REQUEST);
    }

    #[test]
    fn payload_too_large_maps_to_413() {
        let resp = parse_error_response(&ParseError::LimitExceeded("body too large"));
        assert_eq!(resp.status, StatusCode::PAYLOAD_TOO_LARGE);
    }
}
