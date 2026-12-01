//! Plain-text and Markdown table rendering.
//!
//! The renderer is intentionally small and deterministic. It supports:
//! - left/right/center alignment
//! - plain-text and Markdown output
//! - thousand separators for integer and decimal number formatting
//! - optional footer rows

use depot_core::{DomainError, DomainResult};
use std::fmt::Write as FmtWrite;

/// Column alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Alignment {
    /// Left-aligned content.
    Left,
    /// Right-aligned content.
    Right,
    /// Center-aligned content.
    Center,
}

/// Output format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableFormat {
    /// Plain-text table with ASCII borders.
    Plain,
    /// GitHub-flavored Markdown table.
    Markdown,
}

/// Column definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    /// Header label.
    pub header: String,
    /// Alignment.
    pub alignment: Alignment,
}

impl Column {
    /// Creates a left-aligned column.
    pub fn left(header: impl Into<String>) -> Self {
        Self {
            header: header.into(),
            alignment: Alignment::Left,
        }
    }

    /// Creates a right-aligned column.
    pub fn right(header: impl Into<String>) -> Self {
        Self {
            header: header.into(),
            alignment: Alignment::Right,
        }
    }

    /// Creates a center-aligned column.
    pub fn center(header: impl Into<String>) -> Self {
        Self {
            header: header.into(),
            alignment: Alignment::Center,
        }
    }

    /// Sets alignment.
    pub fn with_alignment(mut self, alignment: Alignment) -> Self {
        self.alignment = alignment;
        self
    }
}

/// A table cell value.
#[derive(Debug, Clone, PartialEq)]
pub enum TableCell {
    /// Empty cell.
    Empty,
    /// Text cell.
    Text(String),
    /// Signed integer cell; formatted with thousand separators.
    Int(i64),
    /// Unsigned integer cell; formatted with thousand separators.
    UInt(u64),
    /// Floating point cell; formatted with fixed decimal places and thousand separators.
    Float { value: f64, decimals: usize },
    /// Percentage cell stored as ratio 0.0..=1.0 by default in callers; formatted as percent.
    Percent { value: f64, decimals: usize },
    /// Raw preformatted text (no numeric formatting).
    Raw(String),
}

impl TableCell {
    /// Creates a text cell.
    pub fn text(value: impl Into<String>) -> Self {
        Self::Text(value.into())
    }

    /// Creates an integer cell.
    pub fn int(value: i64) -> Self {
        Self::Int(value)
    }

    /// Creates an unsigned integer cell.
    pub fn uint(value: u64) -> Self {
        Self::UInt(value)
    }

    /// Creates a float cell.
    pub fn float(value: f64, decimals: usize) -> Self {
        Self::Float { value, decimals }
    }

    /// Creates a percent cell from a percentage value (e.g. 12.3 for 12.3%).
    pub fn percent(value: f64, decimals: usize) -> Self {
        Self::Percent { value, decimals }
    }

    /// Formats the cell into display text.
    pub fn render(&self) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Text(s) => s.clone(),
            Self::Int(v) => format_i64(*v),
            Self::UInt(v) => format_u64(*v),
            Self::Float { value, decimals } => format_f64(*value, *decimals),
            Self::Percent { value, decimals } => format!("{}%", format_f64(*value, *decimals)),
            Self::Raw(s) => s.clone(),
        }
    }
}

impl From<&str> for TableCell {
    fn from(value: &str) -> Self {
        Self::Text(value.to_string())
    }
}

impl From<String> for TableCell {
    fn from(value: String) -> Self {
        Self::Text(value)
    }
}

impl From<i64> for TableCell {
    fn from(value: i64) -> Self {
        Self::Int(value)
    }
}

impl From<u64> for TableCell {
    fn from(value: u64) -> Self {
        Self::UInt(value)
    }
}

/// Table model.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    columns: Vec<Column>,
    rows: Vec<Vec<TableCell>>,
    footer: Vec<Vec<TableCell>>,
}

impl Table {
    /// Creates a table with columns.
    pub fn new(columns: Vec<Column>) -> DomainResult<Self> {
        if columns.is_empty() {
            return Err(DomainError::invalid("table.columns", "at least one column is required"));
        }
        Ok(Self {
            columns,
            rows: Vec::new(),
            footer: Vec::new(),
        })
    }

    /// Column definitions.
    pub fn columns(&self) -> &[Column] {
        &self.columns
    }

    /// Rows.
    pub fn rows(&self) -> &[Vec<TableCell>] {
        &self.rows
    }

    /// Footer rows.
    pub fn footer(&self) -> &[Vec<TableCell>] {
        &self.footer
    }

    /// Adds a row, validating column count.
    pub fn push_row(&mut self, row: Vec<TableCell>) -> DomainResult<()> {
        self.validate_row_len(&row, "table.row")?;
        self.rows.push(row);
        Ok(())
    }

    /// Adds a footer row.
    pub fn push_footer(&mut self, row: Vec<TableCell>) -> DomainResult<()> {
        self.validate_row_len(&row, "table.footer")?;
        self.footer.push(row);
        Ok(())
    }

    /// Renders the table.
    pub fn render(&self, format: TableFormat) -> String {
        match format {
            TableFormat::Plain => self.render_plain(),
            TableFormat::Markdown => self.render_markdown(),
        }
    }

    fn validate_row_len(&self, row: &[TableCell], field: &str) -> DomainResult<()> {
        if row.len() != self.columns.len() {
            return Err(DomainError::invalid(
                field,
                format!(
                    "expected {} columns, got {}",
                    self.columns.len(),
                    row.len()
                ),
            ));
        }
        Ok(())
    }

    fn render_plain(&self) -> String {
        let matrix = self.render_matrix();
        let widths = self.column_widths(&matrix);
        let border = plain_border(&widths);
        let mut out = String::new();
        let _ = writeln!(out, "{border}");
        let _ = writeln!(out, "{}", plain_row(&matrix[0], &self.columns, &widths));
        let _ = writeln!(out, "{border}");
        for row in matrix.iter().skip(1).take(self.rows.len()) {
            let _ = writeln!(out, "{}", plain_row(row, &self.columns, &widths));
        }
        if !self.footer.is_empty() {
            let _ = writeln!(out, "{border}");
            for row in matrix.iter().skip(1 + self.rows.len()) {
                let _ = writeln!(out, "{}", plain_row(row, &self.columns, &widths));
            }
        }
        let _ = write!(out, "{border}");
        out
    }

    fn render_markdown(&self) -> String {
        let matrix = self.render_matrix();
        let widths = self.column_widths(&matrix);
        let mut out = String::new();
        let _ = writeln!(
            out,
            "{}",
            markdown_row(&matrix[0], &self.columns, &widths)
        );
        let _ = writeln!(out, "{}", markdown_separator(&self.columns, &widths));
        for row in matrix.iter().skip(1) {
            let _ = writeln!(out, "{}", markdown_row(row, &self.columns, &widths));
        }
        // remove trailing newline for stable embedding
        if out.ends_with('\n') {
            out.pop();
        }
        out
    }

    fn render_matrix(&self) -> Vec<Vec<String>> {
        let mut matrix = Vec::with_capacity(1 + self.rows.len() + self.footer.len());
        matrix.push(self.columns.iter().map(|c| c.header.clone()).collect());
        for row in &self.rows {
            matrix.push(row.iter().map(|c| c.render()).collect());
        }
        for row in &self.footer {
            matrix.push(row.iter().map(|c| c.render()).collect());
        }
        matrix
    }

    fn column_widths(&self, matrix: &[Vec<String>]) -> Vec<usize> {
        let mut widths = vec![0usize; self.columns.len()];
        for row in matrix {
            for (idx, cell) in row.iter().enumerate() {
                let w = display_width(cell);
                if w > widths[idx] {
                    widths[idx] = w;
                }
            }
        }
        for w in &mut widths {
            if *w == 0 {
                *w = 1;
            }
        }
        widths
    }
}

/// Formats a signed integer with thousand separators.
pub fn format_i64(value: i64) -> String {
    let sign = if value < 0 { "-" } else { "" };
    let digits = value.unsigned_abs().to_string();
    format!("{}{}", sign, group_digits(&digits))
}

/// Formats an unsigned integer with thousand separators.
pub fn format_u64(value: u64) -> String {
    group_digits(&value.to_string())
}

/// Formats a float with fixed decimals and thousand separators.
pub fn format_f64(value: f64, decimals: usize) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    let sign = if value.is_sign_negative() { "-" } else { "" };
    let abs = value.abs();
    let factor = pow10(decimals);
    let rounded = (abs * factor).round();
    let int_part = (rounded / factor).trunc() as u64;
    let frac_part = (rounded % factor) as u64;
    let int_str = group_digits(&int_part.to_string());
    if decimals == 0 {
        format!("{sign}{int_str}")
    } else {
        let frac_str = format!("{:0width$}", frac_part, width = decimals);
        format!("{sign}{int_str}.{frac_str}")
    }
}

/// Formats a ratio (0.0..=1.0) as a percentage string with thousand separators.
pub fn format_ratio_pct(ratio: f64, decimals: usize) -> String {
    format!("{}%", format_f64(ratio * 100.0, decimals))
}

fn group_digits(digits: &str) -> String {
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    let len = digits.len();
    for (idx, ch) in digits.chars().enumerate() {
        if idx > 0 && (len - idx) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn pow10(decimals: usize) -> f64 {
    let mut p = 1.0f64;
    for _ in 0..decimals {
        p *= 10.0;
    }
    p
}

fn display_width(s: &str) -> usize {
    s.chars().count()
}

fn pad(s: &str, width: usize, alignment: Alignment) -> String {
    let len = display_width(s);
    if len >= width {
        return s.to_string();
    }
    let pad = width - len;
    match alignment {
        Alignment::Left => {
            let mut out = s.to_string();
            out.push_str(&" ".repeat(pad));
            out
        }
        Alignment::Right => {
            let mut out = " ".repeat(pad);
            out.push_str(s);
            out
        }
        Alignment::Center => {
            let left = pad / 2;
            let right = pad - left;
            let mut out = " ".repeat(left);
            out.push_str(s);
            out.push_str(&" ".repeat(right));
            out
        }
    }
}

fn plain_border(widths: &[usize]) -> String {
    let mut out = String::from("+");
    for w in widths {
        out.push_str(&"-".repeat(*w + 2));
        out.push('+');
    }
    out
}

fn plain_row(cells: &[String], columns: &[Column], widths: &[usize]) -> String {
    let mut out = String::from("|");
    for ((cell, col), width) in cells.iter().zip(columns.iter()).zip(widths.iter()) {
        out.push(' ');
        out.push_str(&pad(cell, *width, col.alignment));
        out.push_str(" |");
    }
    out
}

fn markdown_row(cells: &[String], columns: &[Column], widths: &[usize]) -> String {
    let mut out = String::from("|");
    for ((cell, col), width) in cells.iter().zip(columns.iter()).zip(widths.iter()) {
        out.push(' ');
        out.push_str(&pad(cell, *width, col.alignment));
        out.push_str(" |");
    }
    out
}

fn markdown_separator(columns: &[Column], widths: &[usize]) -> String {
    let mut out = String::from("|");
    for (col, width) in columns.iter().zip(widths.iter()) {
        let w = (*width).max(3);
        let marker = match col.alignment {
            Alignment::Left => format!(":{}-", "-".repeat(w.saturating_sub(2))),
            Alignment::Right => format!("-{}:", "-".repeat(w.saturating_sub(2))),
            Alignment::Center => format!(":{}:", "-".repeat(w.saturating_sub(2))),
        };
        out.push(' ');
        out.push_str(&marker);
        out.push_str(" |");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_numbers_with_thousand_separators() {
        assert_eq!(format_i64(1234567), "1,234,567");
        assert_eq!(format_i64(-1234), "-1,234");
        assert_eq!(format_f64(12345.678, 2), "12,345.68");
    }

    #[test]
    fn renders_markdown() {
        let mut table = Table::new(vec![Column::left("Name"), Column::right("Qty")]).unwrap();
        table
            .push_row(vec![TableCell::text("widget"), TableCell::int(1234)])
            .unwrap();
        let md = table.render(TableFormat::Markdown);
        assert!(md.contains("| Name"));
        assert!(md.contains("1,234"));
    }
}
