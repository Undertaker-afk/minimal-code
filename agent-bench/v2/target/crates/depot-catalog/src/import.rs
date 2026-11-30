//! Row-oriented catalog import validation producing per-row errors alongside accepted products.
//!
//! The importer validates rows independently, collects per-row field errors, detects
//! duplicate SKUs within the batch, and can parse a simple CSV format (header row,
//! comma-separated, double-quote escaping). It never panics on bad input; all issues
//! are reported as [`ImportError`] values.

use crate::{AttributeValue, Dimensions, Id, Product, ProductId, ProductStatus, Sku, Timestamp};
use std::collections::HashSet;

/// A single row to import.
#[derive(Debug, Clone)]
pub struct ImportRow {
    pub sku: String,
    pub name: String,
    pub description: Option<String>,
    pub status: String,
    pub weight_grams: u16,
    pub length_mm: u16,
    pub width_mm: u16,
    pub height_mm: u16,
    /// Optional `key=value` attribute pairs (e.g. "color=red").
    pub attributes: Vec<String>,
}

impl ImportRow {
    /// Convenience constructor with no attributes.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        sku: impl Into<String>,
        name: impl Into<String>,
        description: Option<String>,
        status: impl Into<String>,
        weight_grams: u16,
        length_mm: u16,
        width_mm: u16,
        height_mm: u16,
    ) -> Self {
        ImportRow {
            sku: sku.into(),
            name: name.into(),
            description,
            status: status.into(),
            weight_grams,
            length_mm,
            width_mm,
            height_mm,
            attributes: Vec::new(),
        }
    }

    /// Attach raw `key=value` attribute strings.
    pub fn with_attributes(mut self, attrs: Vec<String>) -> Self {
        self.attributes = attrs;
        self
    }
}

/// A field-level validation error for a specific import row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportError {
    pub row: usize,
    pub field: String,
    pub reason: String,
}

impl ImportError {
    pub fn new(row: usize, field: impl Into<String>, reason: impl Into<String>) -> Self {
        ImportError {
            row,
            field: field.into(),
            reason: reason.into(),
        }
    }
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "row {}: {}: {}", self.row, self.field, self.reason)
    }
}

/// Summary of an import operation.
#[derive(Debug, Clone)]
pub struct ImportReport {
    pub accepted: Vec<Product>,
    pub errors: Vec<ImportError>,
}

impl ImportReport {
    /// True when no errors were recorded.
    pub fn is_clean(&self) -> bool {
        self.errors.is_empty()
    }
    /// Number of accepted products.
    pub fn accepted_count(&self) -> usize {
        self.accepted.len()
    }
    /// Number of errors recorded.
    pub fn error_count(&self) -> usize {
        self.errors.len()
    }
    /// Rows that had at least one error (1-based row numbers).
    pub fn failed_rows(&self) -> Vec<usize> {
        let mut rows: Vec<usize> = self.errors.iter().map(|e| e.row).collect();
        rows.sort_unstable();
        rows.dedup();
        rows
    }
}

/// Import a batch of rows, validating each independently.
///
/// Duplicate SKUs within the batch are rejected (the first occurrence is kept,
/// subsequent duplicates produce an error). Row numbers are 1-based in report order.
pub fn import_rows(rows: &[ImportRow], base_timestamp: Timestamp) -> ImportReport {
    let mut accepted = Vec::new();
    let mut errors = Vec::new();
    let mut seen_skus: HashSet<String> = HashSet::new();

    for (i, row) in rows.iter().enumerate() {
        let row_num = i + 1;
        match validate_and_build(row, row_num, base_timestamp, &mut seen_skus) {
            Ok(product) => accepted.push(product),
            Err(row_errors) => errors.extend(row_errors),
        }
    }

    ImportReport { accepted, errors }
}

/// Parse a simple CSV string into [`ImportRow`]s.
///
/// Expected header (case-insensitive, order-insensitive):
/// `sku,name,description,status,weight_grams,length_mm,width_mm,height_mm[,attributes]`
///
/// The `attributes` column, if present, contains semicolon-separated `key=value` pairs.
/// Returns a list of row parse errors for malformed lines; valid lines become rows.
/// Row numbers in errors are 1-based data rows (header excluded).
pub fn parse_csv(input: &str) -> Result<Vec<ImportRow>, Vec<ImportError>> {
    let mut lines = input.lines();
    let header_line = loop {
        match lines.next() {
            Some(l) => {
                let trimmed = l.trim();
                if trimmed.is_empty() || trimmed.starts_with('#') {
                    continue;
                }
                break trimmed;
            }
            None => return Ok(Vec::new()),
        }
    };

    let headers = split_csv_line(header_line);
    let header_map = build_header_map(&headers);
    let required = [
        "sku",
        "name",
        "description",
        "status",
        "weight_grams",
        "length_mm",
        "width_mm",
        "height_mm",
    ];
    let mut header_errors = Vec::new();
    for r in &required {
        if !header_map.contains_key(*r) {
            header_errors.push(ImportError::new(0, "header", format!("missing column '{r}'")));
        }
    }
    if !header_errors.is_empty() {
        return Err(header_errors);
    }

    let mut rows = Vec::new();
    let mut errors = Vec::new();
    let mut data_row = 0usize;
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        data_row += 1;
        let cols = split_csv_line(trimmed);
        match parse_csv_row(data_row, &cols, &header_map) {
            Ok(row) => rows.push(row),
            Err(mut e) => errors.append(&mut e),
        }
    }

    if errors.is_empty() {
        Ok(rows)
    } else {
        Err(errors)
    }
}

fn build_header_map(headers: &[String]) -> std::collections::HashMap<String, usize> {
    let mut map = std::collections::HashMap::new();
    for (i, h) in headers.iter().enumerate() {
        let key = h.trim().to_ascii_lowercase();
        map.insert(key, i);
    }
    map
}

fn col<'a>(cols: &'a [String], header_map: &std::collections::HashMap<String, usize>, name: &str) -> &'a str {
    header_map
        .get(name)
        .and_then(|&i| cols.get(i))
        .map(|s| s.trim())
        .unwrap_or("")
}

fn parse_csv_row(
    row_num: usize,
    cols: &[String],
    header_map: &std::collections::HashMap<String, usize>,
) -> Result<ImportRow, Vec<ImportError>> {
    let mut errs = Vec::new();

    let sku = col(cols, header_map, "sku").to_string();
    let name = col(cols, header_map, "name").to_string();
    let desc_raw = col(cols, header_map, "description");
    let description = if desc_raw.is_empty() {
        None
    } else {
        Some(desc_raw.to_string())
    };
    let status = col(cols, header_map, "status").to_string();

    let weight_grams = parse_u16_field(row_num, "weight_grams", col(cols, header_map, "weight_grams"), &mut errs);
    let length_mm = parse_u16_field(row_num, "length_mm", col(cols, header_map, "length_mm"), &mut errs);
    let width_mm = parse_u16_field(row_num, "width_mm", col(cols, header_map, "width_mm"), &mut errs);
    let height_mm = parse_u16_field(row_num, "height_mm", col(cols, header_map, "height_mm"), &mut errs);

    let attributes = if let Some(&i) = header_map.get("attributes") {
        cols.get(i)
            .map(|s| {
                s.split(';')
                    .map(|p| p.trim().to_string())
                    .filter(|p| !p.is_empty())
                    .collect()
            })
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    if !errs.is_empty() {
        return Err(errs);
    }

    Ok(ImportRow {
        sku,
        name,
        description,
        status,
        weight_grams,
        length_mm,
        width_mm,
        height_mm,
        attributes,
    })
}

fn parse_u16_field(row: usize, field: &str, raw: &str, errs: &mut Vec<ImportError>) -> u16 {
    if raw.is_empty() {
        errs.push(ImportError::new(row, field, "missing value"));
        return 0;
    }
    match raw.parse::<u16>() {
        Ok(v) => v,
        Err(_) => {
            errs.push(ImportError::new(row, field, format!("invalid u16: {raw:?}")));
            0
        }
    }
}

/// Split a CSV line respecting double quotes. Quotes are stripped; doubled quotes inside
/// a quoted field become a single quote.
fn split_csv_line(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '"' if in_quotes => {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    current.push('"');
                } else {
                    in_quotes = false;
                }
            }
            '"' => {
                in_quotes = true;
            }
            ',' if !in_quotes => {
                out.push(current.clone());
                current.clear();
            }
            _ => current.push(ch),
        }
    }
    out.push(current);
    out
}

fn validate_and_build(
    row: &ImportRow,
    row_num: usize,
    now: Timestamp,
    seen_skus: &mut HashSet<String>,
) -> Result<Product, Vec<ImportError>> {
    let mut row_errors = Vec::new();

    let sku_result = Sku::new(&row.sku);
    let sku_ok = sku_result.is_ok();
    let sku = match sku_result {
        Ok(s) => s,
        Err(e) => {
            row_errors.push(ImportError::new(row_num, "sku", e.to_string()));
            // placeholder - will not be used if errors exist
            Sku::new("FALLBACK-001").unwrap()
        }
    };

    if sku_ok {
        let sku_key = sku.as_str().to_string();
        if !seen_skus.insert(sku_key.clone()) {
            row_errors.push(ImportError::new(
                row_num,
                "sku",
                format!("duplicate SKU in batch: {sku_key}"),
            ));
        }
    }

    if row.name.trim().is_empty() {
        row_errors.push(ImportError::new(row_num, "name", "must not be empty"));
    }
    if row.name.chars().count() > 200 {
        row_errors.push(ImportError::new(row_num, "name", "must be <= 200 characters"));
    }

    if let Some(desc) = &row.description {
        if desc.trim().is_empty() {
            row_errors.push(ImportError::new(row_num, "description", "must not be empty if provided"));
        }
        if desc.chars().count() > 5000 {
            row_errors.push(ImportError::new(row_num, "description", "must be <= 5000 characters"));
        }
    }

    let status = match parse_status(&row.status) {
        Ok(s) => s,
        Err(reason) => {
            row_errors.push(ImportError::new(row_num, "status", reason));
            ProductStatus::Draft
        }
    };

    if row.weight_grams == 0 {
        row_errors.push(ImportError::new(row_num, "weight_grams", "must be > 0"));
    }

    if row.length_mm == 0 {
        row_errors.push(ImportError::new(row_num, "length_mm", "must be > 0"));
    }
    if row.width_mm == 0 {
        row_errors.push(ImportError::new(row_num, "width_mm", "must be > 0"));
    }
    if row.height_mm == 0 {
        row_errors.push(ImportError::new(row_num, "height_mm", "must be > 0"));
    }

    let mut attributes: Vec<(String, AttributeValue)> = Vec::new();
    for (ai, raw_attr) in row.attributes.iter().enumerate() {
        match parse_attribute(raw_attr) {
            Ok((k, v)) => {
                if let Some(pos) = attributes.iter().position(|(ek, _)| ek == &k) {
                    attributes[pos].1 = v;
                } else {
                    attributes.push((k, v));
                }
            }
            Err(reason) => {
                row_errors.push(ImportError::new(
                    row_num,
                    format!("attributes[{ai}]"),
                    reason,
                ));
            }
        }
    }

    if !row_errors.is_empty() {
        return Err(row_errors);
    }

    let id = Id::<ProductId>::new(format!("imported-{:03}", row_num));
    let dims = Dimensions::new(row.length_mm, row.width_mm, row.height_mm);
    let product = Product::new(
        id,
        sku,
        row.name.clone(),
        row.description.clone(),
        status,
        attributes,
        dims,
        row.weight_grams,
        now,
    )
    .map_err(|e| vec![ImportError::new(row_num, "product", e.to_string())])?;

    Ok(product)
}

fn parse_status(raw: &str) -> Result<ProductStatus, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "draft" => Ok(ProductStatus::Draft),
        "active" => Ok(ProductStatus::Active),
        "discontinued" => Ok(ProductStatus::Discontinued),
        other => Err(format!("unknown status: {other:?} (expected draft|active|discontinued)")),
    }
}

/// Parse `key=value` attribute. Values are typed heuristically: true/false -> Bool,
/// integer -> I64, otherwise Str.
fn parse_attribute(raw: &str) -> Result<(String, AttributeValue), String> {
    let (k, v) = raw
        .split_once('=')
        .ok_or_else(|| format!("expected key=value, got {raw:?}"))?;
    let key = k.trim();
    let value = v.trim();
    if key.is_empty() {
        return Err("attribute key must not be empty".to_string());
    }
    if value.is_empty() {
        return Err(format!("attribute '{key}' has empty value"));
    }
    let attr_val = if value.eq_ignore_ascii_case("true") {
        AttributeValue::Bool(true)
    } else if value.eq_ignore_ascii_case("false") {
        AttributeValue::Bool(false)
    } else if let Ok(n) = value.parse::<i64>() {
        AttributeValue::I64(n)
    } else {
        AttributeValue::Str(value.to_string())
    };
    Ok((key.to_string(), attr_val))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(ms: i64) -> Timestamp {
        Timestamp(ms)
    }

    #[test]
    fn import_rejects_duplicate_sku_in_batch() {
        let rows = vec![
            ImportRow::new("DUP-001", "A", None, "draft", 1, 1, 1, 1),
            ImportRow::new("DUP-001", "B", None, "draft", 1, 1, 1, 1),
        ];
        let report = import_rows(&rows, ts(0));
        assert_eq!(report.accepted_count(), 1);
        assert_eq!(report.error_count(), 1);
        assert_eq!(report.errors[0].field, "sku");
    }

    #[test]
    fn import_parses_attributes() {
        let row = ImportRow::new("ATT-001", "Thing", None, "active", 10, 1, 2, 3)
            .with_attributes(vec!["color=red".into(), "weight=5".into(), "fragile=true".into()]);
        let report = import_rows(&[row], ts(0));
        assert!(report.is_clean());
        let p = &report.accepted[0];
        assert_eq!(p.get_attribute("color").unwrap().as_str(), Some("red"));
        assert_eq!(p.get_attribute("weight").unwrap().as_i64(), Some(5));
        assert_eq!(p.get_attribute("fragile").unwrap().as_bool(), Some(true));
    }

    #[test]
    fn parse_csv_basic() {
        let csv = "sku,name,description,status,weight_grams,length_mm,width_mm,height_mm\n\
                   ABC-001,Widget,,draft,100,10,20,30\n\
                   ABC-002,Gadget,A thing,active,200,11,21,31\n";
        let rows = parse_csv(csv).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].sku, "ABC-001");
        assert_eq!(rows[1].description.as_deref(), Some("A thing"));
    }

    #[test]
    fn parse_csv_reports_bad_number() {
        let csv = "sku,name,description,status,weight_grams,length_mm,width_mm,height_mm\n\
                   ABC-001,Widget,,draft,notnum,10,20,30\n";
        let err = parse_csv(csv).unwrap_err();
        assert!(err.iter().any(|e| e.field == "weight_grams"));
    }
}
