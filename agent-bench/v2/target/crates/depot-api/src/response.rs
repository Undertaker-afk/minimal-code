//! HTTP response representation and wire serializer.

use crate::headers::Headers;
use crate::status::StatusCode;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: StatusCode,
    pub headers: Headers,
    pub body: Vec<u8>,
    pub version: String,
}

impl Response {
    pub fn new(status: StatusCode) -> Self {
        let mut headers = Headers::new();
        headers.set("Content-Length", "0");
        Response { status, headers, body: Vec::new(), version: "HTTP/1.1".to_string() }
    }

    pub fn text(status: StatusCode, body: impl Into<String>) -> Self {
        let body = body.into().into_bytes();
        let mut resp = Response::new(status);
        resp.headers.set("Content-Type", "text/plain; charset=utf-8");
        resp.set_body(body);
        resp
    }

    pub fn html(status: StatusCode, body: impl Into<String>) -> Self {
        let body = body.into().into_bytes();
        let mut resp = Response::new(status);
        resp.headers.set("Content-Type", "text/html; charset=utf-8");
        resp.set_body(body);
        resp
    }

    pub fn json_bytes(status: StatusCode, body: Vec<u8>) -> Self {
        let mut resp = Response::new(status);
        resp.headers.set("Content-Type", "application/json; charset=utf-8");
        resp.set_body(body);
        resp
    }

    pub fn no_content() -> Self {
        let mut resp = Response::new(StatusCode::NO_CONTENT);
        resp.headers.remove("Content-Length");
        resp.body.clear();
        resp
    }

    pub fn set_body(&mut self, body: Vec<u8>) {
        self.headers.set("Content-Length", body.len().to_string());
        self.body = body;
    }

    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.set(name, value);
        self
    }

    /// Returns a mutable reference to response headers.
    pub fn headers_mut(&mut self) -> &mut Headers {
        &mut self.headers
    }

    /// Returns a shared reference to response headers.
    pub fn headers_ref(&self) -> &Headers {
        &self.headers
    }

    pub fn with_appended_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.append(name, value);
        self
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::with_capacity(128 + self.body.len());
        push_status_line(&mut out, &self.version, self.status);
        for field in self.headers.iter() {
            push_header(&mut out, &field.name, &field.value);
        }
        out.extend_from_slice(b"\r\n");
        out.extend_from_slice(&self.body);
        out
    }

    pub fn to_string_lossy(&self) -> String {
        String::from_utf8_lossy(&self.to_bytes()).into_owned()
    }

    pub fn body_text(&self) -> Result<&str, std::str::Utf8Error> {
        std::str::from_utf8(&self.body)
    }
}

impl fmt::Display for Response {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_string_lossy())
    }
}

fn push_status_line(out: &mut Vec<u8>, version: &str, status: StatusCode) {
    out.extend_from_slice(version.as_bytes());
    out.extend_from_slice(b" ");
    push_u16(out, status.as_u16());
    out.extend_from_slice(b" ");
    out.extend_from_slice(status.reason_phrase().as_bytes());
    out.extend_from_slice(b"\r\n");
}

fn push_header(out: &mut Vec<u8>, name: &str, value: &str) {
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(b": ");
    out.extend_from_slice(value.as_bytes());
    out.extend_from_slice(b"\r\n");
}

fn push_u16(out: &mut Vec<u8>, mut n: u16) {
    if n == 0 { out.push(b'0'); return; }
    let mut buf = [0u8; 5];
    let mut i = buf.len();
    while n > 0 { i -= 1; buf[i] = b'0' + (n % 10) as u8; n /= 10; }
    out.extend_from_slice(&buf[i..]);
}
