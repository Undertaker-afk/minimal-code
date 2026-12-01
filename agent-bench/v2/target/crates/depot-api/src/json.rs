//! Small internal JSON value/writer.
//!
//! This module provides a minimal JSON representation used for HTTP response
//! bodies. It intentionally does not implement a full JSON parser; the crate
//! only needs to emit structured JSON for problem bodies and demo handlers.

use std::collections::BTreeMap;
use std::fmt;
use std::fmt::Write as FmtWrite;

/// A JSON value.
///
/// Objects use `BTreeMap` for deterministic key ordering in serialized output.
#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Number(Number),
    String(String),
    Array(Vec<JsonValue>),
    Object(BTreeMap<String, JsonValue>),
}

/// A JSON number.
///
/// For the depot API we need integers and decimal-looking values derived from
/// minor currency units; `Number` stores the original lexical form to avoid
/// floating-point representation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Number {
    repr: String,
}

impl Number {
    /// Creates a number from a signed 64-bit integer.
    pub fn from_i64(value: i64) -> Self {
        Number {
            repr: value.to_string(),
        }
    }

    /// Creates a number from an unsigned 64-bit integer.
    pub fn from_u64(value: u64) -> Self {
        Number {
            repr: value.to_string(),
        }
    }

    /// Creates a number from a usize.
    pub fn from_usize(value: usize) -> Self {
        Number {
            repr: value.to_string(),
        }
    }

    /// Creates a number from a validated lexical representation.
    ///
    /// The representation must be a JSON number token (integer or decimal,
    /// optional leading minus, optional exponent). Invalid forms return `None`.
    pub fn from_lexical(repr: impl Into<String>) -> Option<Self> {
        let repr = repr.into();
        if is_valid_json_number(&repr) {
            Some(Number { repr })
        } else {
            None
        }
    }

    /// Returns the lexical representation.
    pub fn as_str(&self) -> &str {
        &self.repr
    }
}

impl From<i64> for Number {
    fn from(value: i64) -> Self {
        Number::from_i64(value)
    }
}

impl From<i32> for Number {
    fn from(value: i32) -> Self {
        Number::from_i64(i64::from(value))
    }
}

impl From<u64> for Number {
    fn from(value: u64) -> Self {
        Number::from_u64(value)
    }
}

impl From<usize> for Number {
    fn from(value: usize) -> Self {
        Number::from_usize(value)
    }
}

fn is_valid_json_number(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let mut i = 0;
    if bytes[i] == b'-' {
        i += 1;
        if i == bytes.len() {
            return false;
        }
    }
    if bytes[i] == b'0' {
        i += 1;
    } else if bytes[i].is_ascii_digit() {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    } else {
        return false;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        if i == bytes.len() || !bytes[i].is_ascii_digit() {
            return false;
        }
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        if i == bytes.len() || !bytes[i].is_ascii_digit() {
            return false;
        }
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    }
    i == bytes.len()
}

impl JsonValue {
    /// Returns the value as an object reference.
    pub fn as_object(&self) -> Option<&BTreeMap<String, JsonValue>> {
        match self {
            JsonValue::Object(map) => Some(map),
            _ => None,
        }
    }

    /// Returns the value as a mutable object reference.
    pub fn as_object_mut(&mut self) -> Option<&mut BTreeMap<String, JsonValue>> {
        match self {
            JsonValue::Object(map) => Some(map),
            _ => None,
        }
    }

    /// Returns the value as an array reference.
    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Array(items) => Some(items),
            _ => None,
        }
    }

    /// Returns the value as a string reference.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            JsonValue::String(s) => Some(s),
            _ => None,
        }
    }

    /// Returns the value as a bool.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Returns the value as an i64 if it is an integer number in range.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            JsonValue::Number(n) => n.as_str().parse().ok(),
            _ => None,
        }
    }

    /// Returns an object field by key.
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        self.as_object().and_then(|m| m.get(key))
    }

    /// Serializes the value as compact JSON.
    pub fn to_json_string(&self) -> String {
        let mut out = String::new();
        write_json_value(&mut out, self);
        out
    }

    /// Serializes the value as pretty JSON with two-space indentation.
    pub fn to_pretty_json_string(&self) -> String {
        let mut out = String::new();
        write_json_value_pretty(&mut out, self, 0);
        out
    }

    /// Serializes the value into UTF-8 bytes.
    pub fn to_json_bytes(&self) -> Vec<u8> {
        self.to_json_string().into_bytes()
    }
}

impl fmt::Display for JsonValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = String::new();
        write_json_value(&mut s, self);
        f.write_str(&s)
    }
}

impl From<&str> for JsonValue {
    fn from(value: &str) -> Self {
        JsonValue::String(value.to_string())
    }
}

impl From<String> for JsonValue {
    fn from(value: String) -> Self {
        JsonValue::String(value)
    }
}

impl From<bool> for JsonValue {
    fn from(value: bool) -> Self {
        JsonValue::Bool(value)
    }
}

impl From<i64> for JsonValue {
    fn from(value: i64) -> Self {
        JsonValue::Number(Number::from_i64(value))
    }
}

impl From<i32> for JsonValue {
    fn from(value: i32) -> Self {
        JsonValue::Number(Number::from_i64(i64::from(value)))
    }
}

impl From<u64> for JsonValue {
    fn from(value: u64) -> Self {
        JsonValue::Number(Number::from_u64(value))
    }
}

impl From<usize> for JsonValue {
    fn from(value: usize) -> Self {
        JsonValue::Number(Number::from_usize(value))
    }
}

impl<T: Into<JsonValue>> From<Vec<T>> for JsonValue {
    fn from(value: Vec<T>) -> Self {
        JsonValue::Array(value.into_iter().map(Into::into).collect())
    }
}

impl<T: Into<JsonValue>> From<Option<T>> for JsonValue {
    fn from(value: Option<T>) -> Self {
        match value {
            Some(v) => v.into(),
            None => JsonValue::Null,
        }
    }
}

/// Builder for JSON objects.
///
/// The builder preserves insertion order in the resulting `BTreeMap` by key
/// sort (deterministic output), matching `JsonValue::Object`.
#[derive(Debug, Clone, Default)]
pub struct ObjectBuilder {
    map: BTreeMap<String, JsonValue>,
}

impl ObjectBuilder {
    /// Creates an empty object builder.
    pub fn new() -> Self {
        ObjectBuilder {
            map: BTreeMap::new(),
        }
    }

    /// Inserts a field.
    pub fn field(mut self, key: impl Into<String>, value: impl Into<JsonValue>) -> Self {
        self.map.insert(key.into(), value.into());
        self
    }

    /// Inserts a field if the option is `Some`.
    pub fn field_opt<T: Into<JsonValue>>(
        mut self,
        key: impl Into<String>,
        value: Option<T>,
    ) -> Self {
        if let Some(v) = value {
            self.map.insert(key.into(), v.into());
        }
        self
    }

    /// Inserts a raw pre-built JSON value.
    pub fn field_value(mut self, key: impl Into<String>, value: JsonValue) -> Self {
        self.map.insert(key.into(), value);
        self
    }

    /// Builds the object value.
    pub fn build(self) -> JsonValue {
        JsonValue::Object(self.map)
    }

    /// Builds the underlying map.
    pub fn build_map(self) -> BTreeMap<String, JsonValue> {
        self.map
    }
}

/// Convenience constructor for a JSON object.
pub fn object() -> ObjectBuilder {
    ObjectBuilder::new()
}

/// Convenience constructor for a JSON array.
pub fn array<T: Into<JsonValue>>(items: impl IntoIterator<Item = T>) -> JsonValue {
    JsonValue::Array(items.into_iter().map(Into::into).collect())
}

/// Convenience constructor for a JSON string.
pub fn string(value: impl Into<String>) -> JsonValue {
    JsonValue::String(value.into())
}

/// Convenience constructor for a JSON number from i64.
pub fn number_i64(value: i64) -> JsonValue {
    JsonValue::Number(Number::from_i64(value))
}

/// Convenience constructor for a JSON number from usize.
pub fn number_usize(value: usize) -> JsonValue {
    JsonValue::Number(Number::from_usize(value))
}

fn write_json_value(out: &mut String, value: &JsonValue) {
    match value {
        JsonValue::Null => out.push_str("null"),
        JsonValue::Bool(true) => out.push_str("true"),
        JsonValue::Bool(false) => out.push_str("false"),
        JsonValue::Number(n) => out.push_str(n.as_str()),
        JsonValue::String(s) => write_json_string(out, s),
        JsonValue::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json_value(out, item);
            }
            out.push(']');
        }
        JsonValue::Object(map) => {
            out.push('{');
            for (i, (k, v)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json_string(out, k);
                out.push(':');
                write_json_value(out, v);
            }
            out.push('}');
        }
    }
}

fn write_json_value_pretty(out: &mut String, value: &JsonValue, indent: usize) {
    match value {
        JsonValue::Array(items) if !items.is_empty() => {
            out.push_str("[\n");
            for (i, item) in items.iter().enumerate() {
                push_indent(out, indent + 2);
                write_json_value_pretty(out, item, indent + 2);
                if i + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(out, indent);
            out.push(']');
        }
        JsonValue::Object(map) if !map.is_empty() => {
            out.push_str("{\n");
            for (i, (k, v)) in map.iter().enumerate() {
                push_indent(out, indent + 2);
                write_json_string(out, k);
                out.push_str(": ");
                write_json_value_pretty(out, v, indent + 2);
                if i + 1 < map.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(out, indent);
            out.push('}');
        }
        _ => write_json_value(out, value),
    }
}

fn push_indent(out: &mut String, n: usize) {
    for _ in 0..n {
        out.push(' ');
    }
}

fn write_json_string(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < '\u{20}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Escapes a string as a JSON string literal, including surrounding quotes.
pub fn escape_json_string(s: &str) -> String {
    let mut out = String::new();
    write_json_string(&mut out, s);
    out
}

/// Parses a JSON value from a UTF-8 string.
///
/// This is a small, dependency-free parser for the JSON subset used by the
/// depot demo API (objects, arrays, strings, numbers, booleans, null). It is
/// intentionally strict about malformed input and returns a descriptive error
/// string on failure.
pub fn parse_json(input: &str) -> Result<JsonValue, String> {
    let mut p = Parser::new(input);
    let value = p.parse_value()?;
    p.skip_ws();
    if !p.is_eof() {
        return Err(format!("trailing characters at byte {}", p.pos));
    }
    Ok(value)
}

/// Parses a JSON value from bytes.
pub fn parse_json_bytes(input: &[u8]) -> Result<JsonValue, String> {
    let s = std::str::from_utf8(input).map_err(|e| format!("invalid UTF-8: {e}"))?;
    parse_json(s)
}

struct Parser<'a> {
    input: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self {
        Parser {
            input: input.as_bytes(),
            pos: 0,
        }
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.input.len()
    }

    fn peek(&self) -> Option<u8> {
        self.input.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.pos += 1;
        }
    }

    fn parse_value(&mut self) -> Result<JsonValue, String> {
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_object(),
            Some(b'[') => self.parse_array(),
            Some(b'"') => self.parse_string().map(JsonValue::String),
            Some(b't') => self.parse_literal(b"true", JsonValue::Bool(true)),
            Some(b'f') => self.parse_literal(b"false", JsonValue::Bool(false)),
            Some(b'n') => self.parse_literal(b"null", JsonValue::Null),
            Some(b'-' | b'0'..=b'9') => self.parse_number(),
            Some(b) => Err(format!("unexpected byte 0x{b:02x} at {}", self.pos)),
            None => Err("unexpected end of input".to_string()),
        }
    }

    fn parse_literal(&mut self, lit: &[u8], value: JsonValue) -> Result<JsonValue, String> {
        if self.input.get(self.pos..self.pos + lit.len()) == Some(lit) {
            self.pos += lit.len();
            Ok(value)
        } else {
            Err(format!("invalid literal at {}", self.pos))
        }
    }

    fn parse_object(&mut self) -> Result<JsonValue, String> {
        self.expect(b'{')?;
        self.skip_ws();
        let mut map = BTreeMap::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonValue::Object(map));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.skip_ws();
            self.expect(b':')?;
            let value = self.parse_value()?;
            map.insert(key, value);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(b'}') {
                        return Err(format!("trailing comma in object at {}", self.pos));
                    }
                }
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                Some(b) => return Err(format!("expected ',' or '}}' at {}, got 0x{b:02x}", self.pos)),
                None => return Err("unterminated object".to_string()),
            }
        }
        Ok(JsonValue::Object(map))
    }

    fn parse_array(&mut self) -> Result<JsonValue, String> {
        self.expect(b'[')?;
        self.skip_ws();
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonValue::Array(items));
        }
        loop {
            let value = self.parse_value()?;
            items.push(value);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(b']') {
                        return Err(format!("trailing comma in array at {}", self.pos));
                    }
                }
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                Some(b) => return Err(format!("expected ',' or ']' at {}, got 0x{b:02x}", self.pos)),
                None => return Err("unterminated array".to_string()),
            }
        }
        Ok(JsonValue::Array(items))
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            let b = self.bump().ok_or_else(|| "unterminated string".to_string())?;
            match b {
                b'"' => break,
                b'\\' => {
                    let esc = self
                        .bump()
                        .ok_or_else(|| "unterminated escape sequence".to_string())?;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{08}'),
                        b'f' => out.push('\u{0C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let ch = self.parse_unicode_escape()?;
                            out.push(ch);
                        }
                        _ => return Err(format!("invalid escape \\{} at {}", esc as char, self.pos - 1)),
                    }
                }
                0x00..=0x1F => {
                    return Err(format!("unescaped control character 0x{b:02x} in string"));
                }
                b => {
                    // UTF-8 lead byte; collect full char.
                    let ch = self.decode_utf8_char(b)?;
                    out.push(ch);
                }
            }
        }
        Ok(out)
    }

    fn parse_unicode_escape(&mut self) -> Result<char, String> {
        let code = self.parse_hex4()?;
        if (0xD800..=0xDBFF).contains(&code) {
            // high surrogate: expect \uXXXX low surrogate
            if self.bump() != Some(b'\\') || self.bump() != Some(b'u') {
                return Err("invalid unicode surrogate pair".to_string());
            }
            let low = self.parse_hex4()?;
            if !(0xDC00..=0xDFFF).contains(&low) {
                return Err("invalid unicode surrogate pair".to_string());
            }
            let cp = 0x10000 + (((code - 0xD800) as u32) << 10) + ((low - 0xDC00) as u32);
            char::from_u32(cp).ok_or_else(|| "invalid unicode codepoint".to_string())
        } else if (0xDC00..=0xDFFF).contains(&code) {
            Err("unexpected low surrogate".to_string())
        } else {
            char::from_u32(code as u32).ok_or_else(|| "invalid unicode codepoint".to_string())
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let mut val: u16 = 0;
        for _ in 0..4 {
            let b = self
                .bump()
                .ok_or_else(|| "unterminated unicode escape".to_string())?;
            let digit = match b {
                b'0'..=b'9' => (b - b'0') as u16,
                b'a'..=b'f' => (b - b'a' + 10) as u16,
                b'A'..=b'F' => (b - b'A' + 10) as u16,
                _ => return Err(format!("invalid hex digit in unicode escape: {}", b as char)),
            };
            val = (val << 4) | digit;
        }
        Ok(val)
    }

    fn decode_utf8_char(&mut self, lead: u8) -> Result<char, String> {
        let width = match lead {
            0x00..=0x7F => 1,
            0xC2..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF4 => 4,
            _ => return Err("invalid UTF-8 lead byte in string".to_string()),
        };
        let mut buf = [0u8; 4];
        buf[0] = lead;
        for i in 1..width {
            let b = self
                .bump()
                .ok_or_else(|| "unterminated UTF-8 sequence in string".to_string())?;
            if (b & 0xC0) != 0x80 {
                return Err("invalid UTF-8 continuation byte in string".to_string());
            }
            buf[i] = b;
        }
        let s = std::str::from_utf8(&buf[..width])
            .map_err(|_| "invalid UTF-8 sequence in string".to_string())?;
        s.chars()
            .next()
            .ok_or_else(|| "empty UTF-8 char".to_string())
    }

    fn parse_number(&mut self) -> Result<JsonValue, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
            }
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(format!("invalid number at {start}")),
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            let mut any = false;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
                any = true;
            }
            if !any {
                return Err(format!("invalid number fraction at {start}"));
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let mut any = false;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
                any = true;
            }
            if !any {
                return Err(format!("invalid number exponent at {start}"));
            }
        }
        let text = std::str::from_utf8(&self.input[start..self.pos])
            .map_err(|_| "invalid UTF-8 in number".to_string())?;
        let num = Number::from_lexical(text).ok_or_else(|| format!("invalid number {text:?}"))?;
        Ok(JsonValue::Number(num))
    }

    fn expect(&mut self, expected: u8) -> Result<(), String> {
        match self.bump() {
            Some(b) if b == expected => Ok(()),
            Some(b) => Err(format!(
                "expected '{}' at {}, got '{}'",
                expected as char,
                self.pos - 1,
                b as char
            )),
            None => Err(format!("expected '{}', got end of input", expected as char)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_validation() {
        assert!(Number::from_lexical("0").is_some());
        assert!(Number::from_lexical("-1").is_some());
        assert!(Number::from_lexical("12.34").is_some());
        assert!(Number::from_lexical("1e10").is_some());
        assert!(Number::from_lexical("1E+2").is_some());
        assert!(Number::from_lexical("-0.5e-3").is_some());
        assert!(Number::from_lexical("01").is_none());
        assert!(Number::from_lexical("-").is_none());
        assert!(Number::from_lexical("1.").is_none());
        assert!(Number::from_lexical(".1").is_none());
        assert!(Number::from_lexical("1e").is_none());
    }

    #[test]
    fn string_escaping() {
        let v = JsonValue::String("a\"b\\c\n".to_string());
        assert_eq!(v.to_json_string(), "\"a\\\"b\\\\c\\n\"");
    }

    #[test]
    fn object_serialization_is_deterministic() {
        let v = object().field("b", 2i64).field("a", "x").build();
        assert_eq!(v.to_json_string(), "{\"a\":\"x\",\"b\":2}");
    }

    #[test]
    fn pretty_prints_nested() {
        let v = object()
            .field("items", array([1i64, 2i64]))
            .field("ok", true)
            .build();
        let pretty = v.to_pretty_json_string();
        assert!(pretty.contains("\"items\": [\n"));
        assert!(pretty.contains("\"ok\": true"));
    }

    #[test]
    fn accessors_work() {
        let v = object().field("name", "note").field("n", 3i64).build();
        assert_eq!(v.get("name").and_then(JsonValue::as_str), Some("note"));
        assert_eq!(v.get("n").and_then(JsonValue::as_i64), Some(3));
        assert!(v.get("missing").is_none());
    }
}
