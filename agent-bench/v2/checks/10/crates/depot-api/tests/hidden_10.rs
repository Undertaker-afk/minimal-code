use depot_api::request::{ParseError, ParseLimits, Request};

fn limits(max_body: usize) -> ParseLimits {
    ParseLimits { max_body_bytes: max_body, ..ParseLimits::default() }
}

#[test]
fn trailers_are_exposed_on_the_request() {
    let raw = b"POST /upload HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\nTrailer: X-Checksum, X-Rows\r\n\r\n\
5\r\nhello\r\n6;ext=1\r\n world\r\n0\r\nX-Checksum: abc123\r\nX-Rows: 2\r\n\r\n";
    let r = Request::parse(raw).unwrap();
    assert_eq!(r.body, b"hello world");
    assert_eq!(r.trailers.get("x-checksum"), Some("abc123"));
    assert_eq!(r.trailers.get("X-ROWS"), Some("2"));
    assert_eq!(r.trailers.len(), 2);
    // trailers are kept separate from the header section
    assert!(r.headers.get("x-checksum").is_none());
}

#[test]
fn no_trailers_means_empty() {
    let raw = b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n";
    let r = Request::parse(raw).unwrap();
    assert!(r.trailers.is_empty());
    let raw = b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\n\r\nabc";
    assert!(Request::parse(raw).unwrap().trailers.is_empty());
}

#[test]
fn framing_and_routing_fields_are_rejected_in_trailers() {
    for field in ["Content-Length: 5", "transfer-encoding: chunked", "Host: evil", "Content-Type: text/plain", "Authorization: Bearer x"] {
        let raw = format!(
            "POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n{field}\r\n\r\n"
        );
        let err = Request::parse(raw.as_bytes()).unwrap_err();
        assert!(matches!(err, ParseError::BadChunkedBody(_)), "{field}: {err:?}");
    }
}

#[test]
fn body_limit_applies_to_the_sum_of_all_chunks() {
    let raw = b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n6\r\naaaaaa\r\n6\r\nbbbbbb\r\n0\r\n\r\n";
    let err = Request::parse_with_limits(raw, limits(10)).unwrap_err();
    assert!(matches!(err, ParseError::LimitExceeded(_)), "{err:?}");
    let ok = Request::parse_with_limits(raw, limits(12)).unwrap();
    assert_eq!(ok.body.len(), 12);
    let err = Request::parse_with_limits(raw, limits(11)).unwrap_err();
    assert!(matches!(err, ParseError::LimitExceeded(_)));
}

#[test]
fn content_length_limit_unchanged() {
    let raw = b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: 11\r\n\r\nhello world";
    assert!(matches!(Request::parse_with_limits(raw, limits(10)).unwrap_err(), ParseError::LimitExceeded(_)));
    assert_eq!(Request::parse_with_limits(raw, limits(11)).unwrap().body, b"hello world");
}
