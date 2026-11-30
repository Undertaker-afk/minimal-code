use depot_store::csv::{CsvReader, CsvRecord, CsvWriter};
use depot_store::json::{JsonNumber, JsonValue};
use std::collections::BTreeMap;

#[test]
fn json_parse_primitives_and_roundtrip() {
    let v = JsonValue::parse("null").unwrap();
    assert_eq!(v, JsonValue::Null);
    assert_eq!(v.to_json_string(), "null");

    let v = JsonValue::parse("true").unwrap();
    assert_eq!(v.as_bool(), Some(true));
    let v = JsonValue::parse("false").unwrap();
    assert_eq!(v.as_bool(), Some(false));

    let v = JsonValue::parse("123").unwrap();
    assert_eq!(v.as_i64(), Some(123));
    assert_eq!(v.to_json_string(), "123");

    let v = JsonValue::parse("-42.5e2").unwrap();
    assert_eq!(v.as_f64(), Some(-4250.0));

    let v = JsonValue::parse(r#""hello\nworld""#).unwrap();
    assert_eq!(v.as_str(), Some("hello\nworld"));
}

#[test]
fn json_string_escapes_and_unicode() {
    let v = JsonValue::parse(r#""line\n\r\t\"\\\/\u0041\u20AC""#).unwrap();
    assert_eq!(v.as_str(), Some("line\n\r\t\"\\/\u{0041}\u{20AC}"));
    let encoded = v.to_json_string();
    let roundtrip = JsonValue::parse(&encoded).unwrap();
    assert_eq!(roundtrip, v);

    let surrogate = JsonValue::parse(r#""\uD83D\uDE00""#).unwrap();
    assert_eq!(surrogate.as_str(), Some("😀"));
}

#[test]
fn json_arrays_objects_and_accessors() {
    let v = JsonValue::parse(r#"{"a":1,"b":[true,null,{"c":"x"}]}"#).unwrap();
    assert_eq!(v.get("a").and_then(JsonValue::as_i64), Some(1));
    assert_eq!(v.pointer_path("b.2.c").and_then(JsonValue::as_str), Some("x"));
    assert_eq!(v.get("b").and_then(|b| b.get_index(0)).and_then(JsonValue::as_bool), Some(true));
    assert_eq!(v.get("b").and_then(|b| b.get_index(1)), Some(&JsonValue::Null));
    assert!(v.get("missing").is_none());
    assert!(v.get_index(0).is_none());
}

#[test]
fn json_pretty_print() {
    let mut obj = BTreeMap::new();
    obj.insert("name".to_string(), JsonValue::from("widget"));
    obj.insert("qty".to_string(), JsonValue::from(3i64));
    obj.insert(
        "tags".to_string(),
        JsonValue::Array(vec![JsonValue::from("a"), JsonValue::from("b")]),
    );
    let v = JsonValue::Object(obj);
    let pretty = v.to_pretty_string();
    assert!(pretty.contains("\n  \"name\": \"widget\""));
    assert!(pretty.contains("\n  \"tags\": [\n    \"a\",\n    \"b\"\n  ]"));
    let parsed = JsonValue::parse(&pretty).unwrap();
    assert_eq!(parsed, v);
}

#[test]
fn json_parse_errors() {
    let err = JsonValue::parse("{").unwrap_err();
    assert_eq!(err.code(), "parse_error");
    assert!(JsonValue::parse("{\"a\":1,}").is_err());
    assert!(JsonValue::parse("[1,2,]").is_err());
    assert!(JsonValue::parse("\"\\uD800\"").is_err());
    assert!(JsonValue::parse("01").is_err());
    assert!(JsonValue::parse("-").is_err());
    assert!(JsonValue::parse("1e").is_err());
    assert!(JsonValue::parse("{\"a\":1} trailing").is_err());
}

#[test]
fn json_number_helpers() {
    let n = JsonNumber::Int(7);
    assert_eq!(n.as_i64(), Some(7));
    assert_eq!(n.as_f64(), 7.0);
    let n = JsonNumber::Float(3.5);
    assert_eq!(n.as_i64(), None);
    assert_eq!(n.as_f64(), 3.5);
    let n = JsonNumber::Float(4.0);
    assert_eq!(n.as_i64(), Some(4));
    assert_eq!(n.to_string(), "4.0");
}

#[test]
fn csv_basic_roundtrip() {
    let records = vec![
        CsvRecord::new(vec!["sku".into(), "name".into(), "qty".into()]),
        CsvRecord::new(vec!["A-1".into(), "Widget".into(), "10".into()]),
        CsvRecord::new(vec!["B-2".into(), "Gadget".into(), "0".into()]),
    ];
    let csv = CsvWriter::new().write_records(&records);
    let parsed = CsvReader::new().parse(&csv).unwrap();
    assert_eq!(parsed, records);
}

#[test]
fn csv_quotes_commas_newlines_and_escaped_quotes() {
    let records = vec![
        CsvRecord::new(vec!["id".into(), "note".into()]),
        CsvRecord::new(vec!["1".into(), "hello, \"world\"\nline2".into()]),
        CsvRecord::new(vec!["2".into(), "plain".into()]),
    ];
    let csv = CsvWriter::new().write_records(&records);
    assert!(csv.contains("\"hello, \"\"world\"\"\nline2\""));
    let parsed = CsvReader::new().parse(&csv).unwrap();
    assert_eq!(parsed, records);

    let crlf = CsvWriter::new().crlf(true).write_records(&records);
    assert!(crlf.contains("\r\n"));
    let parsed = CsvReader::new().parse(&crlf).unwrap();
    assert_eq!(parsed, records);
}

#[test]
fn csv_headers_map_roundtrip() {
    let mut row1 = BTreeMap::new();
    row1.insert("sku".to_string(), "A-1".to_string());
    row1.insert("qty".to_string(), "3".to_string());
    let mut row2 = BTreeMap::new();
    row2.insert("sku".to_string(), "B-2".to_string());
    row2.insert("qty".to_string(), "5".to_string());
    let headers = vec!["sku".to_string(), "qty".to_string()];
    let csv = CsvWriter::new().write_maps(&headers, &[row1.clone(), row2.clone()]).unwrap();
    let parsed = CsvReader::new().parse_with_headers(&csv).unwrap();
    assert_eq!(parsed, vec![row1, row2]);
}

#[test]
fn csv_errors_and_validation() {
    let err = CsvReader::new().parse("\"unterminated").unwrap_err();
    assert_eq!(err.code(), "parse_error");

    let err = CsvReader::new().parse_with_headers("a,a\n1,2").unwrap_err();
    assert_eq!(err.code(), "invalid");

    let err = CsvReader::new().parse_with_headers("a,b\n1,2,3").unwrap_err();
    assert_eq!(err.code(), "parse_error");

    let err = CsvWriter::new().delimiter(b'"').unwrap_err();
    assert_eq!(err.code(), "invalid");

    let headers = vec!["a".to_string()];
    let mut row = BTreeMap::new();
    row.insert("b".to_string(), "x".to_string());
    let err = CsvWriter::new().write_maps(&headers, &[row]).unwrap_err();
    assert_eq!(err.code(), "invalid");
}

#[test]
fn csv_trim_and_custom_delimiter() {
    let csv = "a; b; c\n1; 2; 3\n";
    let parsed = CsvReader::new()
        .delimiter(b';')
        .unwrap()
        .trim_fields(true)
        .parse(csv)
        .unwrap();
    assert_eq!(parsed[0].fields(), ["a", "b", "c"]);
    assert_eq!(parsed[1].fields(), ["1", "2", "3"]);

    let writer = CsvWriter::new().delimiter(b';').unwrap();
    let out = writer.write_records(&parsed);
    assert_eq!(out, "a;b;c\n1;2;3");
}
