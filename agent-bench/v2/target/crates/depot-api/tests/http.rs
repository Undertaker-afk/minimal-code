use depot_api::headers::Headers;
use depot_api::json::{self, JsonValue};
use depot_api::method::{Method, MethodParseError};
use depot_api::middleware::{
    CorsConfig, CorsMiddleware, LoggingMiddleware, Middleware, MiddlewareOutcome,
    MiddlewareStack, RequestIdGenerator, RequestIdMiddleware,
};
use depot_api::pagination::{apply_pagination_headers, PaginationQuery};
use depot_api::problem;
use depot_api::request::{ParseError, ParseLimits, Request};
use depot_api::response::Response;
use depot_api::router::{Handler, Router};
use depot_api::server::{dispatch_raw, parse_error_response, ServerConfig, ShutdownSignal};
use depot_api::status::StatusCode;
use depot_api::url::{self, QueryMap, UrlError};
use depot_api::validate;
use depot_core::{DomainError, Page, PageRequest};

fn req(method: Method, target: &str) -> Request {
    Request::new(method, target).expect("request")
}

#[test]
fn status_code_basics() {
    assert_eq!(StatusCode::OK.as_u16(), 200);
    assert_eq!(StatusCode::NOT_FOUND.reason_phrase(), "Not Found");
    assert!(StatusCode::OK.is_success());
    assert!(StatusCode::NOT_FOUND.is_client_error());
    assert_eq!(StatusCode::from(418u16).reason_phrase(), "Client Error");
}

#[test]
fn method_parse_roundtrip() {
    assert_eq!("GET".parse::<Method>().unwrap(), Method::Get);
    assert_eq!("post".parse::<Method>().unwrap(), Method::Other("post".to_string()));
    assert_eq!(Method::Delete.as_str(), "DELETE");
    let err = "\0".parse::<Method>().unwrap_err();
    assert!(matches!(err, MethodParseError::InvalidToken(_)));
}

#[test]
fn headers_case_insensitive_and_repeated() {
    let mut h = Headers::new();
    h.set("Content-Type", "text/plain");
    h.append("X-Thing", "a");
    h.append("x-thing", "b");
    assert_eq!(h.get("content-type"), Some("text/plain"));
    assert_eq!(h.get_all("X-THING"), vec!["a", "b"]);
    h.remove("Content-Type");
    assert!(h.get("content-type").is_none());
}

#[test]
fn url_percent_decode_and_query() {
    assert_eq!(url::percent_decode("a%20b+c").unwrap(), "a b+c");
    assert_eq!(url::decode_query_component("a%20b+c").unwrap(), "a b c");
    assert_eq!(url::percent_decode("%2F").unwrap(), "/");
    assert!(matches!(
        url::percent_decode("%ZZ"),
        Err(UrlError::InvalidHexDigit)
    ));

    let qm = QueryMap::parse("a=1&a=2&b=hello%20world&empty=").unwrap();
    assert_eq!(qm.get_all("a"), vec!["1", "2"]);
    assert_eq!(qm.get("b"), Some("hello world"));
    assert_eq!(qm.get("empty"), Some(""));
}

#[test]
fn url_path_and_query_split() {
    let (path, q) = url::split_path_and_query("/a/b/../c?x=1#frag");
    assert_eq!(path, "/a/b/../c");
    assert_eq!(q, Some("x=1"));
    let norm = url::normalize_path("/a/b//c/");
    assert_eq!(norm, "/a/b/c");
    assert_eq!(
        url::path_segments("/foo/%20bar/baz").unwrap(),
        vec!["foo", " bar", "baz"]
    );
}

#[test]
fn request_parse_content_length() {
    let raw = b"POST /submit?x=1 HTTP/1.1\r\nHost: example.com\r\nContent-Length: 11\r\nContent-Type: text/plain\r\n\r\nhello world";
    let r = Request::parse(raw).unwrap();
    assert_eq!(r.method, Method::Post);
    assert_eq!(r.path, "/submit");
    assert_eq!(r.query.get("x"), Some("1"));
    assert_eq!(r.header("host"), Some("example.com"));
    assert_eq!(r.body_text().unwrap(), "hello world");
}

#[test]
fn request_parse_chunked() {
    let raw = b"POST / HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
    let r = Request::parse(raw).unwrap();
    assert_eq!(r.body_text().unwrap(), "hello world");
}

#[test]
fn request_rejects_bad_content_length() {
    let raw = b"POST / HTTP/1.1\r\nHost: x\r\nContent-Length: nope\r\n\r\n";
    let err = Request::parse(raw).unwrap_err();
    assert!(matches!(err, ParseError::BadContentLength(_)));
}

#[test]
fn request_limit_exceeded() {
    let raw = b"GET / HTTP/1.1\r\nHost: x\r\nX-Big: yyyyyyyyyy\r\n\r\n";
    let limits = ParseLimits {
        max_header_bytes: 32,
        ..ParseLimits::default()
    };
    let err = Request::parse_with_limits(raw, limits).unwrap_err();
    assert!(matches!(err, ParseError::LimitExceeded(_)));
}

#[test]
fn response_serialization() {
    let resp = Response::text(StatusCode::OK, "ok").with_header("X-Test", "1");
    let bytes = resp.to_bytes();
    let s = String::from_utf8(bytes).unwrap();
    assert!(s.starts_with("HTTP/1.1 200 OK\r\n"));
    assert!(s.to_lowercase().contains("x-test: 1\r\n"));
    assert!(s.ends_with("\r\n\r\nok"));
}

#[test]
fn json_roundtrip_and_parse() {
    let value = json::object()
        .field("name", "dock")
        .field("count", 3i64)
        .field("ok", true)
        .field("tags", JsonValue::Array(vec![JsonValue::String("a".into())]))
        .field("meta", json::object().field("k", "v").build())
        .build();
    let s = value.to_json_string();
    let parsed = json::parse_json(&s).unwrap();
    assert_eq!(parsed, value);
    assert_eq!(parsed.get("name").and_then(JsonValue::as_str), Some("dock"));
}

#[test]
fn json_parse_errors() {
    assert!(json::parse_json("{").is_err());
    assert!(json::parse_json("[1,]").is_err());
    assert!(json::parse_json_bytes(b"not json").is_err());
}

#[test]
fn problem_from_domain_error() {
    let err = DomainError::not_found("note", "note-1");
    let resp = problem::domain_error_response(&err);
    assert_eq!(resp.status, StatusCode::NOT_FOUND);
    let body: JsonValue = json::parse_json_bytes(&resp.body).unwrap();
    assert_eq!(
        body.get("status").and_then(JsonValue::as_i64),
        Some(404)
    );
    assert_eq!(
        body.get("code").and_then(JsonValue::as_str),
        Some("not_found")
    );
}

#[test]
fn problem_direct_helpers() {
    let resp = problem::protocol_problem(StatusCode::BAD_REQUEST, "bad", "nope");
    assert_eq!(resp.status, StatusCode::BAD_REQUEST);
    let resp = problem::not_found("/missing");
    assert_eq!(resp.status, StatusCode::NOT_FOUND);
}

#[test]
fn router_path_params_and_404_405() {
    let router = Router::new()
        .get(
            "/items/:id",
            Handler::new(|_req, m| {
                let id = m.param("id").unwrap_or("?");
                Response::text(StatusCode::OK, id)
            }),
        )
        .post(
            "/items",
            Handler::new(|_req, _m| Response::no_content()),
        );

    let ok = router.dispatch(req(Method::Get, "/items/abc"));
    assert_eq!(ok.status, StatusCode::OK);
    assert_eq!(ok.body_text().unwrap(), "abc");

    let nf = router.dispatch(req(Method::Get, "/nope"));
    assert_eq!(nf.status, StatusCode::NOT_FOUND);

    let nm = router.dispatch(req(Method::Delete, "/items"));
    assert_eq!(nm.status, StatusCode::METHOD_NOT_ALLOWED);
    let allow = nm.headers.get("allow").unwrap_or("");
    assert!(allow.contains("POST"));
}

#[test]
fn pagination_query_and_headers() {
    let r = req(Method::Get, "/notes?page=2&per_page=5&q=audit");
    let pq = PaginationQuery::from_request(&r).unwrap();
    assert_eq!(pq.page, 2);
    assert_eq!(pq.per_page, 5);
    let pr = pq.to_page_request();
    let page: Page<i32> = Page {
        items: vec![1, 2],
        page: pr.page,
        per_page: pr.per_page,
        total: 12,
    };
    let resp = Response::text(StatusCode::OK, "ok");
    let resp = apply_pagination_headers(resp, &page, "/notes", &[("q".into(), "audit".into())]);
    assert_eq!(resp.headers.get("x-total-count"), Some("12"));
    let link = resp.headers.get("link").unwrap_or("");
    assert!(link.contains("rel=\"next\""));
    assert!(link.contains("page=3"));
}

#[test]
fn validate_helpers() {
    assert!(validate::require_non_empty("title", Some("x")).is_ok());
    assert!(validate::require_non_empty("title", Some("  ")).is_err());
    assert!(validate::require_json_content_type(Some("application/json; charset=utf-8")).is_ok());
    assert!(validate::require_json_content_type(Some("text/plain")).is_err());
}

struct BlockMiddleware;
impl Middleware for BlockMiddleware {
    fn handle(&self, request: Request) -> MiddlewareOutcome {
        if request.path == "/blocked" {
            MiddlewareOutcome::Respond(Response::text(StatusCode::FORBIDDEN, "no"))
        } else {
            MiddlewareOutcome::Continue(request)
        }
    }

    fn name(&self) -> &str {
        "block"
    }
}

#[test]
fn middleware_stack_and_cors() {
    let mut stack = MiddlewareStack::new();
    stack.push(RequestIdMiddleware::with_generator(
        RequestIdGenerator::new_starting_at(1),
    ));
    stack.push(LoggingMiddleware::new());
    stack.push(CorsMiddleware::new(CorsConfig::default()));
    stack.push(BlockMiddleware);

    let blocked = stack.execute(req(Method::Get, "/blocked"));
    match blocked {
        Err(resp) => assert_eq!(resp.status, StatusCode::FORBIDDEN),
        Ok(_) => panic!("expected block"),
    }

    let preflight = {
        let mut r = Request::new(Method::Options, "/anything").unwrap();
        r.headers.set("Origin", "https://example.com");
        r.headers
            .set("Access-Control-Request-Method", "GET");
        r
    };
    let out = MiddlewareStack::new()
        .with(CorsMiddleware::new(CorsConfig::default()))
        .execute(preflight);
    match out {
        Err(resp) => {
            assert_eq!(resp.status, StatusCode::NO_CONTENT);
            assert!(resp.headers.get("access-control-allow-origin").is_some());
        }
        Ok(_) => panic!("expected preflight response"),
    }
}

#[test]
fn server_dispatch_raw_and_parse_errors() {
    let resp = dispatch_raw(b"GET /hello HTTP/1.1\r\nHost: x\r\n\r\n", &|_r| {
        Response::text(StatusCode::OK, "hi")
    });
    assert_eq!(resp.status, StatusCode::OK);

    let bad = parse_error_response(&ParseError::Incomplete);
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);

    let cfg = ServerConfig::default();
    assert_eq!(cfg.bind_addr, "127.0.0.1:0");
    let sig = ShutdownSignal::new();
    assert!(!sig.is_shutdown());
    sig.shutdown();
    assert!(sig.is_shutdown());
}
