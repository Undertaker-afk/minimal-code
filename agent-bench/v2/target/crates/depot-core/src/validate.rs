use crate::error::{DomainError, DomainResult};

pub fn non_empty(field: &str, v: &str) -> DomainResult<()> {
    if v.trim().is_empty() {
        return Err(DomainError::invalid(field, "must not be empty"));
    }
    Ok(())
}

pub fn positive(field: &str, v: i64) -> DomainResult<()> {
    if v <= 0 {
        return Err(DomainError::invalid(field, format!("must be > 0, got {v}")));
    }
    Ok(())
}

pub fn max_len(field: &str, v: &str, max: usize) -> DomainResult<()> {
    if v.chars().count() > max {
        return Err(DomainError::invalid(field, format!("longer than {max} characters")));
    }
    Ok(())
}

/// SKU format: 3-32 chars of A-Z, 0-9 and '-', not starting or ending with '-'.
pub fn sku_format(v: &str) -> DomainResult<()> {
    let ok = (3..=32).contains(&v.len())
        && v.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'-')
        && !v.starts_with('-')
        && !v.ends_with('-');
    if !ok {
        return Err(DomainError::invalid("sku", format!("bad sku format: {v:?}")));
    }
    Ok(())
}
