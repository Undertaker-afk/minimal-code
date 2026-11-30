//! Simple filter expression parser and evaluator for [`JsonValue`].
//!
//! Supported syntax:
//! - comparisons: `=`, `!=`, `>`, `>=`, `<`, `<=`
//! - boolean operators: `AND`, `OR`, `NOT` (case-insensitive)
//! - parentheses for precedence
//! - dotted field paths on the left (e.g. `order.total`)
//! - literals: strings (`'paid'` or `"paid"`), integers, floats, `true`, `false`, `null`
//!
//! Example: `status = 'paid' AND total >= 1000`

use crate::json::{JsonNumber, JsonValue};
use depot_core::{DomainError, DomainResult};
use std::cmp::Ordering;
use std::fmt;

/// A parsed filter expression.
#[derive(Debug, Clone, PartialEq)]
pub enum FilterExpr {
    /// Logical AND.
    And(Box<FilterExpr>, Box<FilterExpr>),
    /// Logical OR.
    Or(Box<FilterExpr>, Box<FilterExpr>),
    /// Logical NOT.
    Not(Box<FilterExpr>),
    /// Comparison predicate.
    Compare {
        /// Dotted path into the JSON value.
        field: String,
        /// Comparison operator.
        op: CompareOp,
        /// Right-hand literal.
        value: FilterValue,
    },
    /// Field existence check: `field EXISTS`.
    Exists {
        /// Dotted field path.
        field: String,
    },
}

/// Comparison operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompareOp {
    /// Equal.
    Eq,
    /// Not equal.
    Ne,
    /// Greater than.
    Gt,
    /// Greater than or equal.
    Gte,
    /// Less than.
    Lt,
    /// Less than or equal.
    Lte,
}

impl CompareOp {
    fn as_str(self) -> &'static str {
        match self {
            CompareOp::Eq => "=",
            CompareOp::Ne => "!=",
            CompareOp::Gt => ">",
            CompareOp::Gte => ">=",
            CompareOp::Lt => "<",
            CompareOp::Lte => "<=",
        }
    }
}

/// Literal value in a filter expression.
#[derive(Debug, Clone, PartialEq)]
pub enum FilterValue {
    /// String literal.
    String(String),
    /// Integer literal.
    Int(i64),
    /// Float literal.
    Float(f64),
    /// Boolean literal.
    Bool(bool),
    /// Null literal.
    Null,
}

impl FilterValue {
    fn to_json(&self) -> JsonValue {
        match self {
            FilterValue::String(s) => JsonValue::String(s.clone()),
            FilterValue::Int(v) => JsonValue::Number(JsonNumber::Int(*v)),
            FilterValue::Float(v) => JsonValue::Number(JsonNumber::Float(*v)),
            FilterValue::Bool(v) => JsonValue::Bool(*v),
            FilterValue::Null => JsonValue::Null,
        }
    }
}

impl fmt::Display for FilterValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FilterValue::String(s) => write!(f, "'{}'", s.replace('\'', "''")),
            FilterValue::Int(v) => write!(f, "{v}"),
            FilterValue::Float(v) => write!(f, "{v}"),
            FilterValue::Bool(v) => write!(f, "{v}"),
            FilterValue::Null => write!(f, "null"),
        }
    }
}

impl FilterExpr {
    /// Parses a filter expression.
    pub fn parse(input: &str) -> DomainResult<Self> {
        let mut lexer = Lexer::new(input);
        let tokens = lexer.tokenize()?;
        let mut parser = ExprParser::new(&tokens);
        let expr = parser.parse_or()?;
        if !parser.is_eof() {
            return Err(DomainError::Parse {
                line: 1,
                reason: format!("unexpected token '{}'", parser.peek().describe()),
            });
        }
        Ok(expr)
    }

    /// Evaluates the expression against a JSON value.
    pub fn matches(&self, value: &JsonValue) -> bool {
        match self {
            FilterExpr::And(left, right) => left.matches(value) && right.matches(value),
            FilterExpr::Or(left, right) => left.matches(value) || right.matches(value),
            FilterExpr::Not(inner) => !inner.matches(value),
            FilterExpr::Exists { field } => resolve_field(value, field).is_some(),
            FilterExpr::Compare { field, op, value: rhs } => {
                let Some(lhs) = resolve_field(value, field) else {
                    return false;
                };
                compare_json(lhs, *op, &rhs.to_json())
            }
        }
    }

    /// Returns all field paths referenced by the expression.
    pub fn referenced_fields(&self) -> Vec<String> {
        let mut out = Vec::new();
        self.collect_fields(&mut out);
        out.sort();
        out.dedup();
        out
    }

    fn collect_fields(&self, out: &mut Vec<String>) {
        match self {
            FilterExpr::And(a, b) | FilterExpr::Or(a, b) => {
                a.collect_fields(out);
                b.collect_fields(out);
            }
            FilterExpr::Not(inner) => inner.collect_fields(out),
            FilterExpr::Compare { field, .. } | FilterExpr::Exists { field } => out.push(field.clone()),
        }
    }
}

impl fmt::Display for FilterExpr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FilterExpr::And(a, b) => write!(f, "({a} AND {b})"),
            FilterExpr::Or(a, b) => write!(f, "({a} OR {b})"),
            FilterExpr::Not(inner) => write!(f, "(NOT {inner})"),
            FilterExpr::Compare { field, op, value } => {
                write!(f, "{field} {} {value}", op.as_str())
            }
            FilterExpr::Exists { field } => write!(f, "{field} EXISTS"),
        }
    }
}

fn resolve_field<'a>(value: &'a JsonValue, field: &str) -> Option<&'a JsonValue> {
    if field.is_empty() {
        return Some(value);
    }
    let mut current = value;
    for segment in field.split('.') {
        if segment.is_empty() {
            return None;
        }
        current = current.get(segment)?;
    }
    Some(current)
}

fn compare_json(lhs: &JsonValue, op: CompareOp, rhs: &JsonValue) -> bool {
    match op {
        CompareOp::Eq => json_eq(lhs, rhs),
        CompareOp::Ne => !json_eq(lhs, rhs),
        CompareOp::Gt => json_cmp(lhs, rhs).map(|o| o.is_gt()).unwrap_or(false),
        CompareOp::Gte => json_cmp(lhs, rhs).map(|o| o.is_ge()).unwrap_or(false),
        CompareOp::Lt => json_cmp(lhs, rhs).map(|o| o.is_lt()).unwrap_or(false),
        CompareOp::Lte => json_cmp(lhs, rhs).map(|o| o.is_le()).unwrap_or(false),
    }
}

fn json_eq(lhs: &JsonValue, rhs: &JsonValue) -> bool {
    match (lhs, rhs) {
        (JsonValue::Number(a), JsonValue::Number(b)) => a.as_f64() == b.as_f64(),
        _ => lhs == rhs,
    }
}

fn json_cmp(lhs: &JsonValue, rhs: &JsonValue) -> Option<Ordering> {
    match (lhs, rhs) {
        (JsonValue::Number(a), JsonValue::Number(b)) => a.as_f64().partial_cmp(&b.as_f64()),
        (JsonValue::String(a), JsonValue::String(b)) => Some(a.cmp(b)),
        (JsonValue::Bool(a), JsonValue::Bool(b)) => Some(a.cmp(b)),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Ident(String),
    String(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    Null,
    Op(CompareOp),
    And,
    Or,
    Not,
    Exists,
    LParen,
    RParen,
    Eof,
}

impl Token {
    fn describe(&self) -> String {
        match self {
            Token::Ident(s) => s.clone(),
            Token::String(s) => format!("'{s}'"),
            Token::Int(v) => v.to_string(),
            Token::Float(v) => v.to_string(),
            Token::Bool(v) => v.to_string(),
            Token::Null => "null".to_string(),
            Token::Op(op) => op.as_str().to_string(),
            Token::And => "AND".to_string(),
            Token::Or => "OR".to_string(),
            Token::Not => "NOT".to_string(),
            Token::Exists => "EXISTS".to_string(),
            Token::LParen => "(".to_string(),
            Token::RParen => ")".to_string(),
            Token::Eof => "<eof>".to_string(),
        }
    }
}

struct Lexer<'a> {
    input: &'a [u8],
    pos: usize,
}

impl<'a> Lexer<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            input: input.as_bytes(),
            pos: 0,
        }
    }

    fn tokenize(&mut self) -> DomainResult<Vec<Token>> {
        let mut tokens = Vec::new();
        loop {
            let token = self.next_token()?;
            let eof = token == Token::Eof;
            tokens.push(token);
            if eof {
                break;
            }
        }
        Ok(tokens)
    }

    fn peek(&self) -> Option<u8> {
        self.input.get(self.pos).copied()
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

    fn next_token(&mut self) -> DomainResult<Token> {
        self.skip_ws();
        let Some(b) = self.peek() else {
            return Ok(Token::Eof);
        };
        match b {
            b'(' => {
                self.pos += 1;
                Ok(Token::LParen)
            }
            b')' => {
                self.pos += 1;
                Ok(Token::RParen)
            }
            b'=' => {
                self.pos += 1;
                if self.peek() == Some(b'=') {
                    self.pos += 1;
                }
                Ok(Token::Op(CompareOp::Eq))
            }
            b'!' => {
                self.pos += 1;
                if self.peek() == Some(b'=') {
                    self.pos += 1;
                    Ok(Token::Op(CompareOp::Ne))
                } else {
                    Err(DomainError::Parse {
                        line: 1,
                        reason: "expected '=' after '!'".to_string(),
                    })
                }
            }
            b'>' => {
                self.pos += 1;
                if self.peek() == Some(b'=') {
                    self.pos += 1;
                    Ok(Token::Op(CompareOp::Gte))
                } else {
                    Ok(Token::Op(CompareOp::Gt))
                }
            }
            b'<' => {
                self.pos += 1;
                if self.peek() == Some(b'=') {
                    self.pos += 1;
                    Ok(Token::Op(CompareOp::Lte))
                } else {
                    Ok(Token::Op(CompareOp::Lt))
                }
            }
            b'\'' | b'"' => self.parse_string(b),
            b'-' | b'0'..=b'9' => self.parse_number(),
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => self.parse_ident(),
            other => Err(DomainError::Parse {
                line: 1,
                reason: format!("unexpected character '{}'", char::from(other)),
            }),
        }
    }

    fn parse_string(&mut self, quote: u8) -> DomainResult<Token> {
        self.pos += 1; // consume quote
        let mut out = String::new();
        while let Some(b) = self.next() {
            if b == quote {
                if self.peek() == Some(quote) {
                    // doubled quote escape
                    self.pos += 1;
                    out.push(char::from(quote));
                    continue;
                }
                return Ok(Token::String(out));
            }
            if b == b'\\' {
                let esc = self.next().ok_or_else(|| DomainError::Parse {
                    line: 1,
                    reason: "unterminated string escape".to_string(),
                })?;
                let ch = match esc {
                    b'n' => '\n',
                    b'r' => '\r',
                    b't' => '\t',
                    b'\\' => '\\',
                    b'\'' => '\'',
                    b'"' => '"',
                    other => {
                        return Err(DomainError::Parse {
                            line: 1,
                            reason: format!("invalid string escape '\\{}'", char::from(other)),
                        })
                    }
                };
                out.push(ch);
                continue;
            }
            if b < 0x80 {
                out.push(char::from(b));
            } else {
                // decode utf-8
                let width = if b & 0xE0 == 0xC0 {
                    2
                } else if b & 0xF0 == 0xE0 {
                    3
                } else if b & 0xF8 == 0xF0 {
                    4
                } else {
                    return Err(DomainError::Parse {
                        line: 1,
                        reason: "invalid utf-8 in string".to_string(),
                    });
                };
                let mut buf = vec![b];
                for _ in 1..width {
                    let nb = self.next().ok_or_else(|| DomainError::Parse {
                        line: 1,
                        reason: "invalid utf-8 in string".to_string(),
                    })?;
                    buf.push(nb);
                }
                let s = std::str::from_utf8(&buf).map_err(|_| DomainError::Parse {
                    line: 1,
                    reason: "invalid utf-8 in string".to_string(),
                })?;
                out.push_str(s);
            }
        }
        Err(DomainError::Parse {
            line: 1,
            reason: "unterminated string literal".to_string(),
        })
    }

    fn parse_number(&mut self) -> DomainResult<Token> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        let mut is_float = false;
        if self.peek() == Some(b'.') {
            is_float = true;
            self.pos += 1;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let text = std::str::from_utf8(&self.input[start..self.pos]).map_err(|_| DomainError::Parse {
            line: 1,
            reason: "invalid number".to_string(),
        })?;
        if is_float {
            let v = text.parse::<f64>().map_err(|_| DomainError::Parse {
                line: 1,
                reason: format!("invalid float '{text}'"),
            })?;
            Ok(Token::Float(v))
        } else {
            match text.parse::<i64>() {
                Ok(v) => Ok(Token::Int(v)),
                Err(_) => {
                    let v = text.parse::<f64>().map_err(|_| DomainError::Parse {
                        line: 1,
                        reason: format!("invalid number '{text}'"),
                    })?;
                    Ok(Token::Float(v))
                }
            }
        }
    }

    fn parse_ident(&mut self) -> DomainResult<Token> {
        let start = self.pos;
        while matches!(self.peek(), Some(b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'.' | b'-')) {
            self.pos += 1;
        }
        let text = std::str::from_utf8(&self.input[start..self.pos]).map_err(|_| DomainError::Parse {
            line: 1,
            reason: "invalid identifier".to_string(),
        })?;
        let upper = text.to_ascii_uppercase();
        match upper.as_str() {
            "AND" => Ok(Token::And),
            "OR" => Ok(Token::Or),
            "NOT" => Ok(Token::Not),
            "TRUE" => Ok(Token::Bool(true)),
            "FALSE" => Ok(Token::Bool(false)),
            "NULL" => Ok(Token::Null),
            "EXISTS" => Ok(Token::Exists),
            _ => Ok(Token::Ident(text.to_string())),
        }
    }
}

struct ExprParser<'a> {
    tokens: &'a [Token],
    pos: usize,
}

impl<'a> ExprParser<'a> {
    fn new(tokens: &'a [Token]) -> Self {
        Self { tokens, pos: 0 }
    }

    fn peek(&self) -> &'a Token {
        self.tokens.get(self.pos).unwrap_or(&Token::Eof)
    }

    fn next(&mut self) -> &'a Token {
        let tok = self.tokens.get(self.pos).unwrap_or(&Token::Eof);
        if self.pos < self.tokens.len() {
            self.pos += 1;
        }
        tok
    }

    fn is_eof(&self) -> bool {
        matches!(self.peek(), Token::Eof)
    }

    fn parse_or(&mut self) -> DomainResult<FilterExpr> {
        let mut left = self.parse_and()?;
        while matches!(self.peek(), Token::Or) {
            self.next();
            let right = self.parse_and()?;
            left = FilterExpr::Or(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_and(&mut self) -> DomainResult<FilterExpr> {
        let mut left = self.parse_not()?;
        while matches!(self.peek(), Token::And) {
            self.next();
            let right = self.parse_not()?;
            left = FilterExpr::And(Box::new(left), Box::new(right));
        }
        Ok(left)
    }

    fn parse_not(&mut self) -> DomainResult<FilterExpr> {
        if matches!(self.peek(), Token::Not) {
            self.next();
            let inner = self.parse_not()?;
            Ok(FilterExpr::Not(Box::new(inner)))
        } else {
            self.parse_primary()
        }
    }

    fn parse_primary(&mut self) -> DomainResult<FilterExpr> {
        match self.peek().clone() {
            Token::LParen => {
                self.next();
                let expr = self.parse_or()?;
                match self.next() {
                    Token::RParen => Ok(expr),
                    other => Err(DomainError::Parse {
                        line: 1,
                        reason: format!("expected ')', found '{}'", other.describe()),
                    }),
                }
            }
            Token::Ident(field) => {
                self.next();
                if matches!(self.peek(), Token::Exists) {
                    self.next();
                    return Ok(FilterExpr::Exists { field });
                }
                let op = match self.next().clone() {
                    Token::Op(op) => op,
                    other => {
                        return Err(DomainError::Parse {
                            line: 1,
                            reason: format!("expected comparison operator, found '{}'", other.describe()),
                        })
                    }
                };
                let value = self.parse_value()?;
                Ok(FilterExpr::Compare { field, op, value })
            }
            other => Err(DomainError::Parse {
                line: 1,
                reason: format!("expected expression, found '{}'", other.describe()),
            }),
        }
    }

    fn parse_value(&mut self) -> DomainResult<FilterValue> {
        match self.next().clone() {
            Token::String(s) => Ok(FilterValue::String(s)),
            Token::Int(v) => Ok(FilterValue::Int(v)),
            Token::Float(v) => Ok(FilterValue::Float(v)),
            Token::Bool(v) => Ok(FilterValue::Bool(v)),
            Token::Null => Ok(FilterValue::Null),
            other => Err(DomainError::Parse {
                line: 1,
                reason: format!("expected literal value, found '{}'", other.describe()),
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::JsonValue;

    #[test]
    fn parse_and_match() {
        let expr = FilterExpr::parse("status = 'paid' AND total >= 1000").expect("parse");
        let value = JsonValue::parse(r#"{"status":"paid","total":1200}"#).expect("json");
        assert!(expr.matches(&value));
    }
}
