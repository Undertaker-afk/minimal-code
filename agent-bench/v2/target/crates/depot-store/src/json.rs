//! Small JSON value model with hand-written parser and serializer.
//!
//! The parser accepts standard JSON: objects, arrays, strings with escape
//! sequences including `\uXXXX`, numbers, booleans, and null. The serializer
//! provides both compact and pretty output.

use depot_core::{DomainError, DomainResult};
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

/// A JSON number represented as either an integer or a float.
///
/// Integer values preserve exact `i64` semantics. Float values preserve the
/// parsed `f64` representation and are serialized using Rust's default display.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JsonNumber {
    /// An integer number.
    Int(i64),
    /// A floating-point number.
    Float(f64),
}

impl JsonNumber {
    /// Returns the number as `i64` when it is an integer or an exact float.
    pub fn as_i64(self) -> Option<i64> {
        match self {
            JsonNumber::Int(v) => Some(v),
            JsonNumber::Float(v) => {
                if v.is_finite() && v.fract() == 0.0 && v >= i64::MIN as f64 && v <= i64::MAX as f64 {
                    Some(v as i64)
                } else {
                    None
                }
            }
        }
    }

    /// Returns the number as `f64`.
    pub fn as_f64(self) -> f64 {
        match self {
            JsonNumber::Int(v) => v as f64,
            JsonNumber::Float(v) => v,
        }
    }
}

impl fmt::Display for JsonNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JsonNumber::Int(v) => write!(f, "{v}"),
            JsonNumber::Float(v) => {
                if v.is_finite() && v.fract() == 0.0 {
                    write!(f, "{v:.1}")
                } else {
                    write!(f, "{v}")
                }
            }
        }
    }
}

/// A JSON value.
#[derive(Debug, Clone, PartialEq)]
pub enum JsonValue {
    /// JSON null.
    Null,
    /// JSON boolean.
    Bool(bool),
    /// JSON number.
    Number(JsonNumber),
    /// JSON string.
    String(String),
    /// JSON array.
    Array(Vec<JsonValue>),
    /// JSON object with deterministic key ordering.
    Object(BTreeMap<String, JsonValue>),
}

impl JsonValue {
    /// Parses a JSON value from a string.
    pub fn parse(input: &str) -> DomainResult<Self> {
        let mut parser = Parser::new(input);
        let value = parser.parse_value()?;
        parser.skip_ws();
        if !parser.is_eof() {
            return Err(parser.err(format!("trailing characters: {:?}", parser.peek_char())));
        }
        Ok(value)
    }

    /// Serializes the value as compact JSON.
    pub fn to_json_string(&self) -> String {
        let mut out = String::new();
        self.write_compact(&mut out);
        out
    }

    /// Serializes the value as pretty-printed JSON with two-space indentation.
    pub fn to_pretty_string(&self) -> String {
        let mut out = String::new();
        self.write_pretty(&mut out, 0);
        out
    }

    /// Returns the value as a string slice.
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

    /// Returns the value as `i64`.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            JsonValue::Number(n) => n.as_i64(),
            _ => None,
        }
    }

    /// Returns the value as `f64`.
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            JsonValue::Number(n) => Some(n.as_f64()),
            _ => None,
        }
    }

    /// Returns the value as an array.
    pub fn as_array(&self) -> Option<&[JsonValue]> {
        match self {
            JsonValue::Array(items) => Some(items),
            _ => None,
        }
    }

    /// Returns the value as an object.
    pub fn as_object(&self) -> Option<&BTreeMap<String, JsonValue>> {
        match self {
            JsonValue::Object(map) => Some(map),
            _ => None,
        }
    }

    /// Returns a nested field by object key.
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        self.as_object().and_then(|m| m.get(key))
    }

    /// Returns a nested field by array index.
    pub fn get_index(&self, index: usize) -> Option<&JsonValue> {
        self.as_array().and_then(|items| items.get(index))
    }

    /// Walks a dotted path where each segment is an object key or array index.
    pub fn pointer_path(&self, path: &str) -> Option<&JsonValue> {
        if path.is_empty() {
            return Some(self);
        }
        let mut current = self;
        for segment in path.split('.') {
            if segment.is_empty() {
                return None;
            }
            current = match current {
                JsonValue::Object(_) => current.get(segment)?,
                JsonValue::Array(_) => {
                    let idx: usize = segment.parse().ok()?;
                    current.get_index(idx)?
                }
                _ => return None,
            };
        }
        Some(current)
    }

    /// Returns a human-readable type name used in error messages.
    pub fn type_name(&self) -> &'static str {
        match self {
            JsonValue::Null => "null",
            JsonValue::Bool(_) => "bool",
            JsonValue::Number(_) => "number",
            JsonValue::String(_) => "string",
            JsonValue::Array(_) => "array",
            JsonValue::Object(_) => "object",
        }
    }

    fn write_compact(&self, out: &mut String) {
        match self {
            JsonValue::Null => out.push_str("null"),
            JsonValue::Bool(true) => out.push_str("true"),
            JsonValue::Bool(false) => out.push_str("false"),
            JsonValue::Number(n) => out.push_str(&n.to_string()),
            JsonValue::String(s) => write_json_string(s, out),
            JsonValue::Array(items) => {
                out.push('[');
                for (idx, item) in items.iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    item.write_compact(out);
                }
                out.push(']');
            }
            JsonValue::Object(map) => {
                out.push('{');
                for (idx, (k, v)) in map.iter().enumerate() {
                    if idx > 0 {
                        out.push(',');
                    }
                    write_json_string(k, out);
                    out.push(':');
                    v.write_compact(out);
                }
                out.push('}');
            }
        }
    }

    fn write_pretty(&self, out: &mut String, indent: usize) {
        match self {
            JsonValue::Array(items) if !items.is_empty() => {
                out.push_str("[\n");
                for (idx, item) in items.iter().enumerate() {
                    push_indent(out, indent + 2);
                    item.write_pretty(out, indent + 2);
                    if idx + 1 < items.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                push_indent(out, indent);
                out.push(']');
            }
            JsonValue::Object(map) if !map.is_empty() => {
                out.push_str("{\n");
                for (idx, (k, v)) in map.iter().enumerate() {
                    push_indent(out, indent + 2);
                    write_json_string(k, out);
                    out.push_str(": ");
                    v.write_pretty(out, indent + 2);
                    if idx + 1 < map.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                push_indent(out, indent);
                out.push('}');
            }
            _ => self.write_compact(out),
        }
    }
}

impl FromStr for JsonValue {
    type Err = DomainError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        JsonValue::parse(s)
    }
}

impl fmt::Display for JsonValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_json_string())
    }
}

impl From<bool> for JsonValue {
    fn from(value: bool) -> Self {
        JsonValue::Bool(value)
    }
}

impl From<i64> for JsonValue {
    fn from(value: i64) -> Self {
        JsonValue::Number(JsonNumber::Int(value))
    }
}

impl From<i32> for JsonValue {
    fn from(value: i32) -> Self {
        JsonValue::Number(JsonNumber::Int(value as i64))
    }
}

impl From<String> for JsonValue {
    fn from(value: String) -> Self {
        JsonValue::String(value)
    }
}

impl From<&str> for JsonValue {
    fn from(value: &str) -> Self {
        JsonValue::String(value.to_string())
    }
}

impl<T: Into<JsonValue>> From<Vec<T>> for JsonValue {
    fn from(value: Vec<T>) -> Self {
        JsonValue::Array(value.into_iter().map(Into::into).collect())
    }
}

fn push_indent(out: &mut String, spaces: usize) {
    for _ in 0..spaces {
        out.push(' ');
    }
}

fn write_json_string(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            c if c < '\u{20}' => {
                let code = c as u32;
                out.push_str(&format!("\\u{code:04x}"));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

struct Parser<'a> {
    input: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            input: input.as_bytes(),
            pos: 0,
        }
    }

    fn err(&self, reason: impl Into<String>) -> DomainError {
        DomainError::Parse {
            line: self.line_number(),
            reason: reason.into(),
        }
    }

    fn line_number(&self) -> usize {
        let mut line = 1usize;
        for b in &self.input[..self.pos.min(self.input.len())] {
            if *b == b'\n' {
                line += 1;
            }
        }
        line
    }

    fn is_eof(&self) -> bool {
        self.pos >= self.input.len()
    }

    fn peek(&self) -> Option<u8> {
        self.input.get(self.pos).copied()
    }

    fn peek_char(&self) -> char {
        self.peek().map(char::from).unwrap_or('\0')
    }

    fn next(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.pos += 1;
        Some(b)
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.pos += 1;
        }
    }

    fn parse_value(&mut self) -> DomainResult<JsonValue> {
        self.skip_ws();
        match self.peek() {
            Some(b'n') => self.parse_null(),
            Some(b't') => self.parse_bool_true(),
            Some(b'f') => self.parse_bool_false(),
            Some(b'"') => self.parse_string().map(JsonValue::String),
            Some(b'[') => self.parse_array(),
            Some(b'{') => self.parse_object(),
            Some(b'-' | b'0'..=b'9') => self.parse_number(),
            Some(other) => Err(self.err(format!("unexpected character '{}'", char::from(other)))),
            None => Err(self.err("unexpected end of input")),
        }
    }

    fn consume_literal(&mut self, literal: &[u8]) -> DomainResult<()> {
        if self.input.get(self.pos..self.pos + literal.len()) == Some(literal) {
            self.pos += literal.len();
            Ok(())
        } else {
            Err(self.err(format!(
                "expected '{}'",
                String::from_utf8_lossy(literal)
            )))
        }
    }

    fn parse_null(&mut self) -> DomainResult<JsonValue> {
        self.consume_literal(b"null")?;
        Ok(JsonValue::Null)
    }

    fn parse_bool_true(&mut self) -> DomainResult<JsonValue> {
        self.consume_literal(b"true")?;
        Ok(JsonValue::Bool(true))
    }

    fn parse_bool_false(&mut self) -> DomainResult<JsonValue> {
        self.consume_literal(b"false")?;
        Ok(JsonValue::Bool(false))
    }

    fn parse_array(&mut self) -> DomainResult<JsonValue> {
        self.expect_byte(b'[')?;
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
                }
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                Some(other) => {
                    return Err(self.err(format!("expected ',' or ']', found '{}'", char::from(other))))
                }
                None => return Err(self.err("unterminated array")),
            }
        }
        Ok(JsonValue::Array(items))
    }

    fn parse_object(&mut self) -> DomainResult<JsonValue> {
        self.expect_byte(b'{')?;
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
            self.expect_byte(b':')?;
            let value = self.parse_value()?;
            if map.insert(key.clone(), value).is_some() {
                return Err(self.err(format!("duplicate object key '{key}'")));
            }
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                Some(other) => {
                    return Err(self.err(format!("expected ',' or '}}', found '{}'", char::from(other))))
                }
                None => return Err(self.err("unterminated object")),
            }
        }
        Ok(JsonValue::Object(map))
    }

    fn expect_byte(&mut self, expected: u8) -> DomainResult<()> {
        match self.next() {
            Some(b) if b == expected => Ok(()),
            Some(b) => Err(self.err(format!(
                "expected '{}', found '{}'",
                char::from(expected),
                char::from(b)
            ))),
            None => Err(self.err(format!("expected '{}', found end of input", char::from(expected)))),
        }
    }

    fn parse_string(&mut self) -> DomainResult<String> {
        self.expect_byte(b'"')?;
        let mut out = String::new();
        while let Some(b) = self.next() {
            match b {
                b'"' => return Ok(out),
                b'\\' => {
                    let esc = self.next().ok_or_else(|| self.err("unterminated escape sequence"))?;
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
                        other => {
                            return Err(self.err(format!("invalid escape '\\{}'", char::from(other))))
                        }
                    }
                }
                b if b < 0x20 => {
                    return Err(self.err(format!("control character U+{:04X} in string", b)));
                }
                b => {
                    // UTF-8 decoding: collect bytes for current char.
                    let ch = self.decode_utf8_char(b)?;
                    out.push(ch);
                }
            }
        }
        Err(self.err("unterminated string"))
    }

    fn decode_utf8_char(&mut self, first: u8) -> DomainResult<char> {
        let width = if first < 0x80 {
            1
        } else if first & 0xE0 == 0xC0 {
            2
        } else if first & 0xF0 == 0xE0 {
            3
        } else if first & 0xF8 == 0xF0 {
            4
        } else {
            return Err(self.err("invalid utf-8 sequence"));
        };
        if width == 1 {
            return Ok(char::from(first));
        }
        let mut buf = [0u8; 4];
        buf[0] = first;
        for i in 1..width {
            let b = self.next().ok_or_else(|| self.err("invalid utf-8 sequence"))?;
            if b & 0xC0 != 0x80 {
                return Err(self.err("invalid utf-8 sequence"));
            }
            buf[i] = b;
        }
        let s = std::str::from_utf8(&buf[..width]).map_err(|_| self.err("invalid utf-8 sequence"))?;
        s.chars()
            .next()
            .ok_or_else(|| self.err("invalid utf-8 sequence"))
    }

    fn parse_unicode_escape(&mut self) -> DomainResult<char> {
        let code = self.parse_hex4()?;
        if (0xD800..=0xDBFF).contains(&code) {
            // High surrogate; expect \uXXXX low surrogate.
            if self.next() != Some(b'\\') || self.next() != Some(b'u') {
                return Err(self.err("expected low surrogate after high surrogate"));
            }
            let low = self.parse_hex4()?;
            if !(0xDC00..=0xDFFF).contains(&low) {
                return Err(self.err("invalid low surrogate"));
            }
            let combined = 0x10000 + (((code - 0xD800) as u32) << 10) + ((low - 0xDC00) as u32);
            char::from_u32(combined).ok_or_else(|| self.err("invalid unicode scalar value"))
        } else if (0xDC00..=0xDFFF).contains(&code) {
            Err(self.err("unexpected low surrogate"))
        } else {
            char::from_u32(code as u32).ok_or_else(|| self.err("invalid unicode scalar value"))
        }
    }

    fn parse_hex4(&mut self) -> DomainResult<u16> {
        let mut value: u16 = 0;
        for _ in 0..4 {
            let b = self.next().ok_or_else(|| self.err("incomplete unicode escape"))?;
            let digit = match b {
                b'0'..=b'9' => (b - b'0') as u16,
                b'a'..=b'f' => (b - b'a' + 10) as u16,
                b'A'..=b'F' => (b - b'A' + 10) as u16,
                _ => return Err(self.err("invalid hex digit in unicode escape")),
            };
            value = (value << 4) | digit;
        }
        Ok(value)
    }

    fn parse_number(&mut self) -> DomainResult<JsonValue> {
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
            _ => return Err(self.err("invalid number")),
        }
        let mut is_float = false;
        if self.peek() == Some(b'.') {
            is_float = true;
            self.pos += 1;
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.err("invalid number: expected digit after decimal point"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.peek(), Some(b'0'..=b'9')) {
                return Err(self.err("invalid number: expected digit in exponent"));
            }
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let text = std::str::from_utf8(&self.input[start..self.pos])
            .map_err(|_| self.err("invalid number encoding"))?;
        if is_float {
            let v: f64 = text
                .parse()
                .map_err(|_| self.err(format!("invalid float number '{text}'")))?;
            if !v.is_finite() {
                return Err(self.err("non-finite number"));
            }
            Ok(JsonValue::Number(JsonNumber::Float(v)))
        } else {
            match text.parse::<i64>() {
                Ok(v) => Ok(JsonValue::Number(JsonNumber::Int(v))),
                Err(_) => {
                    let v: f64 = text
                        .parse()
                        .map_err(|_| self.err(format!("invalid integer number '{text}'")))?;
                    if !v.is_finite() {
                        return Err(self.err("non-finite number"));
                    }
                    Ok(JsonValue::Number(JsonNumber::Float(v)))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_roundtrip_object() {
        let input = r#"{"a":1,"b":[true,null,"x"]}"#;
        let value = JsonValue::parse(input).expect("parse");
        assert_eq!(value.to_json_string(), input);
    }

    #[test]
    fn parse_unicode_escape() {
        let value = JsonValue::parse(r#""A\u0042""#).expect("parse");
        assert_eq!(value.as_str(), Some("AB"));
    }
}
