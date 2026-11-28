//! Streaming decoder for the JSON tool wire `{"input": "<patch>"}` (§7.3.1, §8.6).
//!
//! Yields the unescaped `input` string incrementally while the arguments stream in, handling escapes split
//! across chunks (`\` at a chunk end, `\uD83D` + `\uDE00` surrogate pairs). Other top-level keys are skipped.
//! Lone surrogates decode to U+FFFD.

use std::fmt;

use crate::ast::PatchEvent;
use crate::parser::Parser;

/// Malformed tool arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JsonError {
    /// Invalid JSON at this byte offset of the arguments.
    Syntax { offset: usize, expected: &'static str },
    /// `input` is present but not a string.
    InputNotString,
    /// `input` appears twice.
    DuplicateInput,
    /// The object ended without an `input` key.
    MissingInput,
    /// The arguments ended before the object closed.
    Incomplete,
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JsonError::Syntax { offset, expected } => write!(f, "invalid JSON at byte {offset}: expected {expected}"),
            JsonError::InputNotString => f.write_str("\"input\" must be a string"),
            JsonError::DuplicateInput => f.write_str("\"input\" given twice"),
            JsonError::MissingInput => f.write_str("missing \"input\""),
            JsonError::Incomplete => f.write_str("arguments ended early"),
        }
    }
}

impl std::error::Error for JsonError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Esc {
    None,
    Backslash,
    Unicode { acc: u32, n: u8 },
}

/// Incremental JSON string-body decoder (after the opening quote).
#[derive(Clone, Debug)]
struct StrDecoder {
    esc: Esc,
    high: Option<u32>,
}

impl StrDecoder {
    fn new() -> Self {
        Self {
            esc: Esc::None,
            high: None,
        }
    }

    fn flush_high(&mut self, out: &mut String) {
        if self.high.take().is_some() {
            out.push(char::REPLACEMENT_CHARACTER);
        }
    }

    /// `Ok(true)` when `c` was the closing quote.
    fn step(&mut self, c: char, out: &mut String) -> Result<bool, &'static str> {
        match self.esc {
            Esc::None => match c {
                '"' => {
                    self.flush_high(out);
                    return Ok(true);
                }
                '\\' => self.esc = Esc::Backslash,
                _ => {
                    self.flush_high(out);
                    out.push(c);
                }
            },
            Esc::Backslash => {
                let lit = match c {
                    '"' => '"',
                    '\\' => '\\',
                    '/' => '/',
                    'b' => '\u{8}',
                    'f' => '\u{c}',
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    'u' => {
                        self.esc = Esc::Unicode { acc: 0, n: 0 };
                        return Ok(false);
                    }
                    _ => return Err("escape"),
                };
                self.esc = Esc::None;
                self.flush_high(out);
                out.push(lit);
            }
            Esc::Unicode { acc, n } => {
                let d = c.to_digit(16).ok_or("4 hex digits")?;
                let acc = acc * 16 + d;
                if n < 3 {
                    self.esc = Esc::Unicode { acc, n: n + 1 };
                    return Ok(false);
                }
                self.esc = Esc::None;
                match acc {
                    0xD800..=0xDBFF => {
                        self.flush_high(out);
                        self.high = Some(acc);
                    }
                    0xDC00..=0xDFFF => match self.high.take() {
                        Some(h) => {
                            let cp = 0x10000 + ((h - 0xD800) << 10) + (acc - 0xDC00);
                            out.push(char::from_u32(cp).unwrap_or(char::REPLACEMENT_CHARACTER));
                        }
                        None => out.push(char::REPLACEMENT_CHARACTER),
                    },
                    _ => {
                        self.flush_high(out);
                        out.push(char::from_u32(acc).unwrap_or(char::REPLACEMENT_CHARACTER));
                    }
                }
            }
        }
        Ok(false)
    }
}

#[derive(Clone, Debug)]
enum JState {
    Start,
    KeyOrEnd { first: bool },
    Key,
    Colon,
    Value,
    Input,
    SkipString,
    SkipNested { depth: u32, in_str: bool, esc: bool },
    SkipScalar,
    After,
    Done,
}

/// Streaming decoder for `{"input": "..."}`.
#[derive(Clone, Debug)]
pub struct JsonInputDecoder {
    st: JState,
    key: String,
    s: StrDecoder,
    seen_input: bool,
    offset: usize,
    err: Option<JsonError>,
}

impl Default for JsonInputDecoder {
    fn default() -> Self {
        Self::new()
    }
}

impl JsonInputDecoder {
    pub fn new() -> Self {
        Self {
            st: JState::Start,
            key: String::new(),
            s: StrDecoder::new(),
            seen_input: false,
            offset: 0,
            err: None,
        }
    }

    /// Decode the next chunk, appending the newly decoded `input` text to `out`. Errors are sticky; text decoded
    /// before the error is still appended.
    pub fn feed_into(&mut self, chunk: &str, out: &mut String) -> Result<(), JsonError> {
        if let Some(e) = &self.err {
            return Err(e.clone());
        }
        for c in chunk.chars() {
            if let Err(e) = self.step(c, out) {
                self.err = Some(e.clone());
                return Err(e);
            }
            self.offset += c.len_utf8();
        }
        Ok(())
    }

    /// Decode the next chunk and return the newly decoded `input` text.
    pub fn feed(&mut self, chunk: &str) -> Result<String, JsonError> {
        let mut out = String::new();
        self.feed_into(chunk, &mut out)?;
        Ok(out)
    }

    /// End of the arguments: the object must be closed and contain `input`.
    pub fn finish(&mut self) -> Result<(), JsonError> {
        if let Some(e) = &self.err {
            return Err(e.clone());
        }
        let r = match self.st {
            JState::Done if self.seen_input => Ok(()),
            JState::Done => Err(JsonError::MissingInput),
            _ => Err(JsonError::Incomplete),
        };
        if let Err(e) = &r {
            self.err = Some(e.clone());
        }
        r
    }

    fn syntax(&self, expected: &'static str) -> JsonError {
        JsonError::Syntax {
            offset: self.offset,
            expected,
        }
    }

    fn step(&mut self, c: char, out: &mut String) -> Result<(), JsonError> {
        let ws = matches!(c, ' ' | '\t' | '\n' | '\r');
        match &mut self.st {
            JState::Start => match c {
                _ if ws => {}
                '{' => self.st = JState::KeyOrEnd { first: true },
                _ => return Err(self.syntax("'{'")),
            },
            JState::KeyOrEnd { first } => match c {
                _ if ws => {}
                '"' => {
                    self.key.clear();
                    self.s = StrDecoder::new();
                    self.st = JState::Key;
                }
                '}' if *first => self.st = JState::Done,
                _ => return Err(self.syntax("a key")),
            },
            JState::Key => {
                let mut key = std::mem::take(&mut self.key);
                let end = self.s.step(c, &mut key).map_err(|e| self.syntax(e))?;
                self.key = key;
                if end {
                    self.st = JState::Colon;
                }
            }
            JState::Colon => match c {
                _ if ws => {}
                ':' => self.st = JState::Value,
                _ => return Err(self.syntax("':'")),
            },
            JState::Value => {
                let is_input = self.key == "input";
                match c {
                    _ if ws => {}
                    '"' if is_input => {
                        if std::mem::replace(&mut self.seen_input, true) {
                            return Err(JsonError::DuplicateInput);
                        }
                        self.s = StrDecoder::new();
                        self.st = JState::Input;
                    }
                    _ if is_input => return Err(JsonError::InputNotString),
                    '"' => {
                        self.s = StrDecoder::new();
                        self.st = JState::SkipString;
                    }
                    '{' | '[' => {
                        self.st = JState::SkipNested {
                            depth: 1,
                            in_str: false,
                            esc: false,
                        }
                    }
                    _ if c == '-' || c.is_ascii_alphanumeric() => self.st = JState::SkipScalar,
                    _ => return Err(self.syntax("a value")),
                }
            }
            JState::Input => {
                if self.s.step(c, out).map_err(|e| self.syntax(e))? {
                    self.st = JState::After;
                }
            }
            JState::SkipString => {
                if self.s.step(c, &mut String::new()).map_err(|e| self.syntax(e))? {
                    self.st = JState::After;
                }
            }
            JState::SkipNested { depth, in_str, esc } => {
                if *in_str {
                    if *esc {
                        *esc = false;
                    } else if c == '\\' {
                        *esc = true;
                    } else if c == '"' {
                        *in_str = false;
                    }
                } else {
                    match c {
                        '"' => *in_str = true,
                        '{' | '[' => *depth += 1,
                        '}' | ']' => {
                            *depth -= 1;
                            if *depth == 0 {
                                self.st = JState::After;
                            }
                        }
                        _ => {}
                    }
                }
            }
            JState::SkipScalar => match c {
                ',' => self.st = JState::KeyOrEnd { first: false },
                '}' => self.st = JState::Done,
                _ if ws => self.st = JState::After,
                _ if c == '-' || c == '+' || c == '.' || c.is_ascii_alphanumeric() => {}
                _ => return Err(self.syntax("',' or '}'")),
            },
            JState::After => match c {
                _ if ws => {}
                ',' => self.st = JState::KeyOrEnd { first: false },
                '}' => self.st = JState::Done,
                _ => return Err(self.syntax("',' or '}'")),
            },
            JState::Done => {
                if !ws {
                    return Err(self.syntax("end of input"));
                }
            }
        }
        Ok(())
    }
}

/// JSON arguments in, patch events out: [`JsonInputDecoder`] piped into [`Parser`].
#[derive(Debug, Default)]
pub struct JsonPatchStream {
    decoder: JsonInputDecoder,
    parser: Parser,
    text: String,
}

impl JsonPatchStream {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed a chunk of the tool-call arguments. On a JSON error, events for text decoded before it are lost
    /// from this call's result; the decoded text so far stays available via [`JsonPatchStream::decoded`].
    pub fn feed(&mut self, chunk: &str) -> Result<Vec<PatchEvent>, JsonError> {
        let start = self.text.len();
        let r = self.decoder.feed_into(chunk, &mut self.text);
        let events = self.parser.feed(&self.text[start..]).collect();
        r.map(|()| events)
    }

    /// End of the arguments.
    pub fn finish(&mut self) -> Result<Vec<PatchEvent>, JsonError> {
        self.decoder.finish()?;
        Ok(self.parser.finish().collect())
    }

    /// The patch text decoded so far.
    pub fn decoded(&self) -> &str {
        &self.text
    }
}
