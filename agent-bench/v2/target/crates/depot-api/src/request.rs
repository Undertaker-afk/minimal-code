//! HTTP/1.1 request representation and wire parser.

use crate::headers::Headers;
use crate::method::{Method, MethodParseError};
use crate::url::{self, QueryMap, UrlError};
use std::fmt;
use std::io::{self, Read};

/// Limits applied by the request parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseLimits {
    /// Maximum request line length in bytes.
    pub max_request_line: usize,
    /// Maximum size of a single header line in bytes.
    pub max_header_line: usize,
    /// Maximum number of header fields.
    pub max_headers: usize,
    /// Maximum total header bytes (all header lines including CRLF).
    pub max_header_bytes: usize,
    /// Maximum body size in bytes.
    pub max_body_bytes: usize,
    /// Maximum chunk-size line length in bytes.
    pub max_chunk_line: usize,
}

impl Default for ParseLimits {
    fn default() -> Self {
        ParseLimits {
            max_request_line: 8 * 1024,
            max_header_line: 8 * 1024,
            max_headers: 100,
            max_header_bytes: 64 * 1024,
            max_body_bytes: 1024 * 1024,
            max_chunk_line: 256,
        }
    }
}

/// Errors produced while parsing an HTTP request.
#[derive(Debug)]
pub enum ParseError {
    /// Unexpected end of input while reading request line, headers, or body.
    Incomplete,
    /// I/O error from the underlying reader.
    Io(io::Error),
    /// The request line is malformed.
    BadRequestLine(String),
    /// Unsupported or malformed HTTP version.
    UnsupportedVersion(String),
    /// Invalid method token.
    InvalidMethod(MethodParseError),
    /// Header line is malformed.
    BadHeader(String),
    /// A limit was exceeded.
    LimitExceeded(&'static str),
    /// Content-Length is malformed or conflicting.
    BadContentLength(String),
    /// Transfer-Encoding is malformed or unsupported.
    BadTransferEncoding(String),
    /// Chunked body framing is malformed.
    BadChunkedBody(String),
    /// Request target/path is malformed.
    BadTarget(String),
    /// URL decoding failed.
    Url(UrlError),
    /// UTF-8 decoding failed for a protocol element that must be text.
    InvalidUtf8(&'static str),
}

impl PartialEq for ParseError {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (ParseError::Incomplete, ParseError::Incomplete) => true,
            (ParseError::Io(a), ParseError::Io(b)) => {
                a.kind() == b.kind() && a.to_string() == b.to_string()
            }
            (ParseError::BadRequestLine(a), ParseError::BadRequestLine(b)) => a == b,
            (ParseError::UnsupportedVersion(a), ParseError::UnsupportedVersion(b)) => a == b,
            (ParseError::InvalidMethod(a), ParseError::InvalidMethod(b)) => a == b,
            (ParseError::BadHeader(a), ParseError::BadHeader(b)) => a == b,
            (ParseError::LimitExceeded(a), ParseError::LimitExceeded(b)) => a == b,
            (ParseError::BadContentLength(a), ParseError::BadContentLength(b)) => a == b,
            (ParseError::BadTransferEncoding(a), ParseError::BadTransferEncoding(b)) => a == b,
            (ParseError::BadChunkedBody(a), ParseError::BadChunkedBody(b)) => a == b,
            (ParseError::BadTarget(a), ParseError::BadTarget(b)) => a == b,
            (ParseError::Url(a), ParseError::Url(b)) => a == b,
            (ParseError::InvalidUtf8(a), ParseError::InvalidUtf8(b)) => a == b,
            _ => false,
        }
    }
}

impl Eq for ParseError {}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::Incomplete => write!(f, "incomplete HTTP request"),
            ParseError::Io(e) => write!(f, "I/O error: {e}"),
            ParseError::BadRequestLine(msg) => write!(f, "bad request line: {msg}"),
            ParseError::UnsupportedVersion(v) => write!(f, "unsupported HTTP version: {v}"),
            ParseError::InvalidMethod(e) => write!(f, "invalid method: {e}"),
            ParseError::BadHeader(msg) => write!(f, "bad header: {msg}"),
            ParseError::LimitExceeded(what) => write!(f, "limit exceeded: {what}"),
            ParseError::BadContentLength(msg) => write!(f, "bad Content-Length: {msg}"),
            ParseError::BadTransferEncoding(msg) => write!(f, "bad Transfer-Encoding: {msg}"),
            ParseError::BadChunkedBody(msg) => write!(f, "bad chunked body: {msg}"),
            ParseError::BadTarget(msg) => write!(f, "bad request target: {msg}"),
            ParseError::Url(e) => write!(f, "URL error: {e}"),
            ParseError::InvalidUtf8(what) => write!(f, "invalid UTF-8 in {what}"),
        }
    }
}

impl std::error::Error for ParseError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ParseError::Io(e) => Some(e),
            ParseError::InvalidMethod(e) => Some(e),
            ParseError::Url(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for ParseError {
    fn from(value: io::Error) -> Self {
        if value.kind() == io::ErrorKind::UnexpectedEof {
            ParseError::Incomplete
        } else {
            ParseError::Io(value)
        }
    }
}

impl From<UrlError> for ParseError {
    fn from(value: UrlError) -> Self {
        ParseError::Url(value)
    }
}

/// A parsed HTTP request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// HTTP method.
    pub method: Method,
    /// Raw request target as received (path and optional query).
    pub target: String,
    /// Path component, not percent-decoded.
    pub path: String,
    /// Parsed query parameters.
    pub query: QueryMap,
    /// HTTP version, e.g. `HTTP/1.1`.
    pub version: String,
    /// Header fields.
    pub headers: Headers,
    /// Request body bytes.
    pub body: Vec<u8>,
}

impl Request {
    /// Creates a new request with an empty body and no headers.
    pub fn new(method: Method, target: impl Into<String>) -> Result<Self, ParseError> {
        let target = target.into();
        let (path_str, raw_query) = {
            let (p, q) = url::split_path_and_query(&target);
            let p = if p.is_empty() { "/" } else { p };
            (p.to_string(), q.map(|s| s.to_string()))
        };
        let query = match raw_query.as_deref() {
            Some(q) => QueryMap::parse(q)?,
            None => QueryMap::new(),
        };
        Ok(Request {
            method,
            target,
            path: path_str,
            query,
            version: "HTTP/1.1".to_string(),
            headers: Headers::new(),
            body: Vec::new(),
        })
    }

    /// Parses a request from a byte slice using default limits.
    pub fn parse(input: &[u8]) -> Result<Self, ParseError> {
        Self::parse_with_limits(input, ParseLimits::default())
    }

    /// Parses a request from a byte slice using explicit limits.
    pub fn parse_with_limits(input: &[u8], limits: ParseLimits) -> Result<Self, ParseError> {
        let mut cursor = io::Cursor::new(input);
        Self::read_from_with_limits(&mut cursor, &limits)
    }

    /// Reads and parses a request from a reader using default limits.
    pub fn read_from<R: Read>(reader: &mut R) -> Result<Self, ParseError> {
        Self::read_from_with_limits(reader, &ParseLimits::default())
    }

    /// Reads and parses a request from a reader using explicit limits.
    pub fn read_from_with_limits<R: Read>(
        reader: &mut R,
        limits: &ParseLimits,
    ) -> Result<Self, ParseError> {
        let mut total_header_bytes = 0usize;
        let request_line =
            read_crlf_line(reader, limits.max_request_line, &mut total_header_bytes)?;
        let (method, target, version) = parse_request_line(&request_line)?;

        let mut headers = Headers::new();
        loop {
            if headers.len() >= limits.max_headers {
                return Err(ParseError::LimitExceeded("too many headers"));
            }
            let line = read_crlf_line(reader, limits.max_header_line, &mut total_header_bytes)?;
            if total_header_bytes > limits.max_header_bytes {
                return Err(ParseError::LimitExceeded("header section too large"));
            }
            if line.is_empty() {
                break;
            }
            let (name, value) = parse_header_line(&line)?;
            headers.append(name, value);
        }

        let body = read_body(reader, &headers, limits)?;
        let (path_str, raw_query) = {
            let (p, q) = url::split_path_and_query(&target);
            let p = if p.is_empty() { "/" } else { p };
            (p.to_string(), q.map(|s| s.to_string()))
        };
        let query = match raw_query.as_deref() {
            Some(q) => QueryMap::parse(q)?,
            None => QueryMap::new(),
        };

        Ok(Request {
            method,
            target,
            path: path_str,
            query,
            version,
            headers,
            body,
        })
    }

    /// Returns the body as UTF-8 text.
    pub fn body_text(&self) -> Result<&str, std::str::Utf8Error> {
        std::str::from_utf8(&self.body)
    }

    /// Returns the request body bytes.
    pub fn body_bytes(&self) -> &[u8] {
        &self.body
    }

    /// Returns the first header value with the given case-insensitive name.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)
    }

    /// Returns a path parameter-like convenience: decoded path segments.
    pub fn decoded_path_segments(&self) -> Result<Vec<String>, ParseError> {
        Ok(url::path_segments(&self.path)?)
    }

    /// Returns whether the request asks to keep the connection alive.
    pub fn keep_alive(&self) -> bool {
        let conn = self
            .headers
            .get_all("connection")
            .iter()
            .flat_map(|v| v.split(','))
            .map(|t| t.trim().to_ascii_lowercase())
            .collect::<Vec<_>>();
        if conn.iter().any(|t| t == "close") {
            return false;
        }
        if self.version == "HTTP/1.1" {
            return true;
        }
        conn.iter().any(|t| t == "keep-alive")
    }

    /// Returns the Content-Type header value.
    pub fn content_type(&self) -> Option<&str> {
        self.headers.content_type()
    }

    /// Returns true when the request body is empty.
    pub fn body_is_empty(&self) -> bool {
        self.body.is_empty()
    }
}

fn read_crlf_line<R: Read>(
    reader: &mut R,
    max_len: usize,
    total_header_bytes: &mut usize,
) -> Result<String, ParseError> {
    let mut buf: Vec<u8> = Vec::new();
    let mut prev_cr = false;
    loop {
        let mut byte = [0u8; 1];
        let n = reader.read(&mut byte)?;
        if n == 0 {
            return Err(ParseError::Incomplete);
        }
        let b = byte[0];
        *total_header_bytes += 1;
        buf.push(b);
        if buf.len() > max_len + 2 {
            return Err(ParseError::LimitExceeded("line too long"));
        }
        if prev_cr && b == b'\n' {
            let len = buf.len();
            buf.truncate(len - 2);
            let line = String::from_utf8(buf)
                .map_err(|_| ParseError::InvalidUtf8("request line/header"))?;
            return Ok(line);
        }
        prev_cr = b == b'\r';
    }
}

fn parse_request_line(line: &str) -> Result<(Method, String, String), ParseError> {
    if line.is_empty() {
        return Err(ParseError::BadRequestLine("empty request line".to_string()));
    }
    let mut parts = line.split_whitespace();
    let method_str = parts
        .next()
        .ok_or_else(|| ParseError::BadRequestLine("missing method".to_string()))?;
    let target = parts
        .next()
        .ok_or_else(|| ParseError::BadRequestLine("missing target".to_string()))?;
    let version = parts
        .next()
        .ok_or_else(|| ParseError::BadRequestLine("missing version".to_string()))?;
    if parts.next().is_some() {
        return Err(ParseError::BadRequestLine(
            "too many request-line components".to_string(),
        ));
    }
    let method = method_str
        .parse::<Method>()
        .map_err(ParseError::InvalidMethod)?;
    if !target.starts_with('/') && target != "*" {
        return Err(ParseError::BadTarget(
            "request target must be origin-form starting with '/'".to_string(),
        ));
    }
    if version != "HTTP/1.1" && version != "HTTP/1.0" {
        return Err(ParseError::UnsupportedVersion(version.to_string()));
    }
    Ok((method, target.to_string(), version.to_string()))
}

fn parse_header_line(line: &str) -> Result<(String, String), ParseError> {
    if line.starts_with(' ') || line.starts_with('\t') {
        return Err(ParseError::BadHeader(
            "obs-fold header continuation is not supported".to_string(),
        ));
    }
    let colon = line
        .find(':')
        .ok_or_else(|| ParseError::BadHeader("missing ':'".to_string()))?;
    if colon == 0 {
        return Err(ParseError::BadHeader("empty header name".to_string()));
    }
    let name = &line[..colon];
    if !is_valid_header_name(name) {
        return Err(ParseError::BadHeader(format!(
            "invalid header name {name:?}"
        )));
    }
    let value = line[colon + 1..].trim_matches(|c| c == ' ' || c == '\t');
    if !is_valid_header_value(value) {
        return Err(ParseError::BadHeader(format!(
            "invalid header value for {name:?}"
        )));
    }
    Ok((name.to_string(), value.to_string()))
}

fn is_valid_header_name(name: &str) -> bool {
    !name.is_empty() && name.bytes().all(is_token_char)
}

fn is_token_char(b: u8) -> bool {
    matches!(
        b,
        b'!' | b'#' | b'$' | b'%' | b'&' | b'\'' | b'*' | b'+' | b'-' | b'.'
            | b'0'..=b'9'
            | b'A'..=b'Z'
            | b'^' | b'_' | b'`'
            | b'a'..=b'z'
            | b'|' | b'~'
    )
}

fn is_valid_header_value(value: &str) -> bool {
    value
        .bytes()
        .all(|b| b == b'\t' || (0x20..=0x7e).contains(&b) || b >= 0x80)
}

fn read_body<R: Read>(
    reader: &mut R,
    headers: &Headers,
    limits: &ParseLimits,
) -> Result<Vec<u8>, ParseError> {
    let chunked = headers.is_chunked();
    let content_lengths = headers.get_all("content-length");

    if chunked {
        for te in headers.get_all("transfer-encoding") {
            let codings: Vec<String> = te
                .split(',')
                .map(|c| c.trim().to_ascii_lowercase())
                .filter(|c| !c.is_empty())
                .collect();
            if codings.is_empty() || codings.iter().any(|c| c != "chunked") {
                return Err(ParseError::BadTransferEncoding(
                    "only 'chunked' transfer coding is supported".to_string(),
                ));
            }
            if codings.len() != 1 {
                return Err(ParseError::BadTransferEncoding(
                    "multiple chunked codings are not supported".to_string(),
                ));
            }
        }
        if !content_lengths.is_empty() {
            return Err(ParseError::BadContentLength(
                "Content-Length with chunked Transfer-Encoding is ambiguous".to_string(),
            ));
        }
        return read_chunked_body(reader, limits);
    }

    if !content_lengths.is_empty() {
        let mut parsed: Option<usize> = None;
        for raw in content_lengths {
            let value = raw.trim();
            if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
                return Err(ParseError::BadContentLength(format!(
                    "invalid integer {raw:?}"
                )));
            }
            let len: usize = value.parse().map_err(|_| {
                ParseError::BadContentLength("Content-Length overflow".to_string())
            })?;
            if let Some(prev) = parsed {
                if prev != len {
                    return Err(ParseError::BadContentLength(
                        "conflicting Content-Length headers".to_string(),
                    ));
                }
            } else {
                parsed = Some(len);
            }
        }
        let len = parsed.unwrap_or(0);
        if len > limits.max_body_bytes {
            return Err(ParseError::LimitExceeded("body too large"));
        }
        let mut body = vec![0u8; len];
        reader.read_exact(&mut body)?;
        return Ok(body);
    }

    if headers
        .get_all("transfer-encoding")
        .iter()
        .any(|v| !v.trim().is_empty())
    {
        return Err(ParseError::BadTransferEncoding(
            "unsupported Transfer-Encoding without chunked".to_string(),
        ));
    }

    Ok(Vec::new())
}

fn read_chunked_body<R: Read>(reader: &mut R, limits: &ParseLimits) -> Result<Vec<u8>, ParseError> {
    let mut body: Vec<u8> = Vec::new();
    loop {
        let mut total = 0usize;
        let size_line = read_crlf_line(reader, limits.max_chunk_line, &mut total)?;
        let size_str = size_line.split(';').next().unwrap_or("").trim();
        if size_str.is_empty() {
            return Err(ParseError::BadChunkedBody(
                "missing chunk size".to_string(),
            ));
        }
        let chunk_size = usize::from_str_radix(size_str, 16).map_err(|_| {
            ParseError::BadChunkedBody(format!("invalid chunk size {size_str:?}"))
        })?;
        if chunk_size == 0 {
            loop {
                let mut trailer_total = 0usize;
                let trailer =
                    read_crlf_line(reader, limits.max_header_line, &mut trailer_total)?;
                if trailer.is_empty() {
                    break;
                }
                let _ = parse_header_line(&trailer).map_err(|e| {
                    ParseError::BadChunkedBody(format!("invalid trailer: {e}"))
                })?;
            }
            return Ok(body);
        }
        if chunk_size > limits.max_body_bytes {
            return Err(ParseError::LimitExceeded("body too large"));
        }
        let mut chunk = vec![0u8; chunk_size];
        reader.read_exact(&mut chunk)?;
        body.extend_from_slice(&chunk);
        let mut crlf = [0u8; 2];
        reader.read_exact(&mut crlf)?;
        if &crlf != b"\r\n" {
            return Err(ParseError::BadChunkedBody(
                "chunk not terminated by CRLF".to_string(),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::method::Method;

    #[test]
    fn parse_simple_get() {
        let raw = b"GET /hello?x=1&x=2 HTTP/1.1\r\nHost: example.com\r\n\r\n";
        let req = Request::parse(raw).expect("parse");
        assert_eq!(req.method, Method::Get);
        assert_eq!(req.path, "/hello");
        assert_eq!(req.query.get_all("x"), vec!["1", "2"]);
        assert_eq!(req.headers.get("host"), Some("example.com"));
        assert!(req.body.is_empty());
    }

    #[test]
    fn parse_content_length_body() {
        let raw = b"POST /submit HTTP/1.1\r\nHost: ex\r\nContent-Length: 5\r\n\r\nhello";
        let req = Request::parse(raw).expect("parse");
        assert_eq!(req.method, Method::Post);
        assert_eq!(req.body, b"hello");
    }

    #[test]
    fn parse_chunked_body() {
        let raw = b"POST /c HTTP/1.1\r\nHost: ex\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n";
        let req = Request::parse(raw).expect("parse");
        assert_eq!(req.body, b"Wikipedia");
    }

    #[test]
    fn rejects_unsupported_version() {
        let raw = b"GET / HTTP/2.0\r\nHost: ex\r\n\r\n";
        let err = Request::parse(raw).unwrap_err();
        assert!(matches!(err, ParseError::UnsupportedVersion(_)));
    }

    #[test]
    fn rejects_bad_content_length() {
        let raw = b"POST / HTTP/1.1\r\nHost: ex\r\nContent-Length: nope\r\n\r\n";
        let err = Request::parse(raw).unwrap_err();
        assert!(matches!(err, ParseError::BadContentLength(_)));
    }

    #[test]
    fn rejects_conflicting_content_length() {
        let raw = b"POST / HTTP/1.1\r\nHost: ex\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\nx";
        let err = Request::parse(raw).unwrap_err();
        assert!(matches!(err, ParseError::BadContentLength(_)));
    }

    #[test]
    fn enforces_body_limit() {
        let raw = b"POST / HTTP/1.1\r\nHost: ex\r\nContent-Length: 10\r\n\r\n0123456789";
        let limits = ParseLimits {
            max_body_bytes: 5,
            ..ParseLimits::default()
        };
        let err = Request::parse_with_limits(raw, limits).unwrap_err();
        assert!(matches!(err, ParseError::LimitExceeded("body too large")));
    }
}
