use std::fmt;

/// The shared error type for all depot crates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomainError {
    NotFound { kind: &'static str, id: String },
    Invalid { field: String, reason: String },
    Conflict(String),
    InsufficientStock { sku: String, requested: i64, available: i64 },
    InvalidTransition { from: String, to: String },
    CurrencyMismatch { left: String, right: String },
    Parse { line: usize, reason: String },
}

pub type DomainResult<T> = Result<T, DomainError>;

impl DomainError {
    pub fn not_found(kind: &'static str, id: impl Into<String>) -> Self {
        DomainError::NotFound { kind, id: id.into() }
    }
    pub fn invalid(field: impl Into<String>, reason: impl Into<String>) -> Self {
        DomainError::Invalid { field: field.into(), reason: reason.into() }
    }
    /// Stable machine-readable code, e.g. for API responses.
    pub fn code(&self) -> &'static str {
        match self {
            DomainError::NotFound { .. } => "not_found",
            DomainError::Invalid { .. } => "invalid",
            DomainError::Conflict(_) => "conflict",
            DomainError::InsufficientStock { .. } => "insufficient_stock",
            DomainError::InvalidTransition { .. } => "invalid_transition",
            DomainError::CurrencyMismatch { .. } => "currency_mismatch",
            DomainError::Parse { .. } => "parse_error",
        }
    }
}

impl fmt::Display for DomainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DomainError::NotFound { kind, id } => write!(f, "{kind} {id} not found"),
            DomainError::Invalid { field, reason } => write!(f, "invalid {field}: {reason}"),
            DomainError::Conflict(m) => write!(f, "conflict: {m}"),
            DomainError::InsufficientStock { sku, requested, available } => {
                write!(f, "insufficient stock for {sku}: requested {requested}, available {available}")
            }
            DomainError::InvalidTransition { from, to } => write!(f, "invalid transition {from} -> {to}"),
            DomainError::CurrencyMismatch { left, right } => write!(f, "currency mismatch {left} vs {right}"),
            DomainError::Parse { line, reason } => write!(f, "parse error at line {line}: {reason}"),
        }
    }
}

impl std::error::Error for DomainError {}
