//! RFC 4180 CSV reader and writer.
//!
//! The implementation supports quoted fields, escaped quotes, embedded commas,
//! embedded newlines, and optional header-mapped record access.

use depot_core::{DomainError, DomainResult};
use std::collections::BTreeMap;
use std::fmt;

/// A single CSV record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CsvRecord {
    fields: Vec<String>,
}

impl CsvRecord {
    /// Creates a record from field values.
    pub fn new(fields: Vec<String>) -> Self {
        Self { fields }
    }

    /// Returns record fields.
    pub fn fields(&self) -> &[String] {
        &self.fields
    }

    /// Returns a field by index.
    pub fn get(&self, index: usize) -> Option<&str> {
        self.fields.get(index).map(String::as_str)
    }

    /// Returns the number of fields.
    pub fn len(&self) -> usize {
        self.fields.len()
    }

    /// Returns true when the record has no fields.
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }
}

impl From<Vec<String>> for CsvRecord {
    fn from(value: Vec<String>) -> Self {
        CsvRecord::new(value)
    }
}

/// CSV parser for in-memory input.
#[derive(Debug, Clone)]
pub struct CsvReader {
    delimiter: u8,
    trim_fields: bool,
}

impl Default for CsvReader {
    fn default() -> Self {
        Self::new()
    }
}

impl CsvReader {
    /// Creates a reader with default comma delimiter.
    pub fn new() -> Self {
        Self {
            delimiter: b',',
            trim_fields: false,
        }
    }

    /// Sets the field delimiter. Only single-byte ASCII delimiters are supported.
    pub fn delimiter(mut self, delimiter: u8) -> DomainResult<Self> {
        if delimiter == b'"' || delimiter == b'\n' || delimiter == b'\r' {
            return Err(DomainError::invalid(
                "csv.delimiter",
                "delimiter cannot be quote or line break",
            ));
        }
        self.delimiter = delimiter;
        Ok(self)
    }

    /// Enables or disables trimming of unquoted fields.
    pub fn trim_fields(mut self, trim: bool) -> Self {
        self.trim_fields = trim;
        self
    }

    /// Parses CSV input into records.
    pub fn parse(&self, input: &str) -> DomainResult<Vec<CsvRecord>> {
        let bytes = input.as_bytes();
        let mut pos = 0usize;
        let mut records = Vec::new();
        let mut field = String::new();
        let mut fields: Vec<String> = Vec::new();
        let mut in_quotes = false;
        let mut field_started = false;
        let mut line = 1usize;

        while pos < bytes.len() {
            let b = bytes[pos];
            if in_quotes {
                if b == b'"' {
                    if pos + 1 < bytes.len() && bytes[pos + 1] == b'"' {
                        field.push('"');
                        pos += 2;
                        continue;
                    }
                    in_quotes = false;
                    pos += 1;
                    continue;
                }
                if b == b'\n' {
                    line += 1;
                }
                let ch = decode_utf8(bytes, &mut pos).map_err(|reason| DomainError::Parse {
                    line,
                    reason,
                })?;
                field.push(ch);
                continue;
            }

            if b == b'"' {
                if field_started && !field.is_empty() {
                    return Err(DomainError::Parse {
                        line,
                        reason: "unexpected quote in unquoted field".to_string(),
                    });
                }
                in_quotes = true;
                field_started = true;
                pos += 1;
                continue;
            }

            if b == self.delimiter {
                fields.push(self.finish_field(&field));
                field.clear();
                field_started = false;
                pos += 1;
                continue;
            }

            if b == b'\n' || b == b'\r' {
                if b == b'\r' && pos + 1 < bytes.len() && bytes[pos + 1] == b'\n' {
                    pos += 2;
                } else {
                    pos += 1;
                }
                fields.push(self.finish_field(&field));
                field.clear();
                field_started = false;
                if !(fields.len() == 1 && fields[0].is_empty() && records.is_empty() && pos >= bytes.len())
                {
                    records.push(CsvRecord::new(fields));
                }
                fields = Vec::new();
                line += 1;
                continue;
            }

            let ch = decode_utf8(bytes, &mut pos).map_err(|reason| DomainError::Parse {
                line,
                reason,
            })?;
            field.push(ch);
            field_started = true;
        }

        if in_quotes {
            return Err(DomainError::Parse {
                line,
                reason: "unterminated quoted field".to_string(),
            });
        }

        if field_started || !fields.is_empty() || !records.is_empty() {
            // Handle final record with no trailing newline.
            if field_started || !fields.is_empty() {
                fields.push(self.finish_field(&field));
                // Avoid adding a phantom empty record for an empty input.
                if !(records.is_empty() && fields.len() == 1 && fields[0].is_empty() && input.is_empty()) {
                    records.push(CsvRecord::new(fields));
                }
            }
        }

        Ok(records)
    }

    /// Parses CSV input and maps rows by header names from the first row.
    pub fn parse_with_headers(&self, input: &str) -> DomainResult<Vec<BTreeMap<String, String>>> {
        let mut records = self.parse(input)?;
        if records.is_empty() {
            return Ok(Vec::new());
        }
        let header = records.remove(0);
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        for (idx, name) in header.fields().iter().enumerate() {
            if name.trim().is_empty() {
                return Err(DomainError::invalid(
                    "csv.header",
                    format!("header column {} is empty", idx + 1),
                ));
            }
            if seen.insert(name.clone(), idx).is_some() {
                return Err(DomainError::invalid(
                    "csv.header",
                    format!("duplicate header '{name}'"),
                ));
            }
        }
        let mut rows = Vec::with_capacity(records.len());
        for (row_idx, record) in records.into_iter().enumerate() {
            if record.len() != header.len() {
                return Err(DomainError::Parse {
                    line: row_idx + 2,
                    reason: format!(
                        "row has {} columns, expected {}",
                        record.len(),
                        header.len()
                    ),
                });
            }
            let mut map = BTreeMap::new();
            for (name, value) in header.fields().iter().zip(record.fields().iter()) {
                map.insert(name.clone(), value.clone());
            }
            rows.push(map);
        }
        Ok(rows)
    }

    fn finish_field(&self, field: &str) -> String {
        if self.trim_fields {
            field.trim().to_string()
        } else {
            field.to_string()
        }
    }
}

/// CSV writer for in-memory output.
#[derive(Debug, Clone)]
pub struct CsvWriter {
    delimiter: u8,
    line_ending: &'static str,
}

impl Default for CsvWriter {
    fn default() -> Self {
        Self::new()
    }
}

impl CsvWriter {
    /// Creates a writer with comma delimiter and `\n` line endings.
    pub fn new() -> Self {
        Self {
            delimiter: b',',
            line_ending: "\n",
        }
    }

    /// Sets the field delimiter.
    pub fn delimiter(mut self, delimiter: u8) -> DomainResult<Self> {
        if delimiter == b'"' || delimiter == b'\n' || delimiter == b'\r' {
            return Err(DomainError::invalid(
                "csv.delimiter",
                "delimiter cannot be quote or line break",
            ));
        }
        self.delimiter = delimiter;
        Ok(self)
    }

    /// Uses CRLF line endings when `true`.
    pub fn crlf(mut self, enabled: bool) -> Self {
        self.line_ending = if enabled { "\r\n" } else { "\n" };
        self
    }

    /// Writes records as CSV.
    pub fn write_records(&self, records: &[CsvRecord]) -> String {
        let mut out = String::new();
        for (idx, record) in records.iter().enumerate() {
            if idx > 0 {
                out.push_str(self.line_ending);
            }
            self.write_record_into(record.fields(), &mut out);
        }
        out
    }

    /// Writes header-mapped rows. Header order is explicit.
    pub fn write_maps(
        &self,
        headers: &[String],
        rows: &[BTreeMap<String, String>],
    ) -> DomainResult<String> {
        let mut header_set: BTreeMap<&str, usize> = BTreeMap::new();
        for (idx, h) in headers.iter().enumerate() {
            if h.trim().is_empty() {
                return Err(DomainError::invalid(
                    "csv.header",
                    format!("header column {} is empty", idx + 1),
                ));
            }
            if header_set.insert(h.as_str(), idx).is_some() {
                return Err(DomainError::invalid(
                    "csv.header",
                    format!("duplicate header '{h}'"),
                ));
            }
        }
        let mut records = Vec::with_capacity(rows.len() + 1);
        records.push(CsvRecord::new(headers.to_vec()));
        for (row_idx, row) in rows.iter().enumerate() {
            for key in row.keys() {
                if !header_set.contains_key(key.as_str()) {
                    return Err(DomainError::invalid(
                        "csv.row",
                        format!("row {row_idx} contains unknown column '{key}'"),
                    ));
                }
            }
            let mut fields = Vec::with_capacity(headers.len());
            for header in headers {
                fields.push(row.get(header).cloned().unwrap_or_default());
            }
            records.push(CsvRecord::new(fields));
        }
        Ok(self.write_records(&records))
    }

    fn write_record_into(&self, fields: &[String], out: &mut String) {
        for (idx, field) in fields.iter().enumerate() {
            if idx > 0 {
                out.push(self.delimiter as char);
            }
            write_csv_field(field, self.delimiter, out);
        }
    }
}

fn write_csv_field(field: &str, delimiter: u8, out: &mut String) {
    let needs_quotes = field.bytes().any(|b| b == delimiter || b == b'"' || b == b'\n' || b == b'\r')
        || field.starts_with(' ')
        || field.ends_with(' ');
    if !needs_quotes {
        out.push_str(field);
        return;
    }
    out.push('"');
    for ch in field.chars() {
        if ch == '"' {
            out.push('"');
            out.push('"');
        } else {
            out.push(ch);
        }
    }
    out.push('"');
}

fn decode_utf8(bytes: &[u8], pos: &mut usize) -> Result<char, String> {
    let first = bytes[*pos];
    let width = if first < 0x80 {
        1
    } else if first & 0xE0 == 0xC0 {
        2
    } else if first & 0xF0 == 0xE0 {
        3
    } else if first & 0xF8 == 0xF0 {
        4
    } else {
        return Err("invalid utf-8 sequence".to_string());
    };
    if *pos + width > bytes.len() {
        return Err("invalid utf-8 sequence".to_string());
    }
    let slice = &bytes[*pos..*pos + width];
    *pos += width;
    let s = std::str::from_utf8(slice).map_err(|_| "invalid utf-8 sequence".to_string())?;
    s.chars()
        .next()
        .ok_or_else(|| "invalid utf-8 sequence".to_string())
}

impl fmt::Display for CsvRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut out = String::new();
        for (idx, field) in self.fields.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            write_csv_field(field, b',', &mut out);
        }
        f.write_str(&out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_quotes_and_newlines() {
        let records = vec![CsvRecord::new(vec![
            "a".to_string(),
            "b,\"c\"\nline".to_string(),
        ])];
        let csv = CsvWriter::new().write_records(&records);
        let parsed = CsvReader::new().parse(&csv).expect("parse");
        assert_eq!(parsed, records);
    }
}
