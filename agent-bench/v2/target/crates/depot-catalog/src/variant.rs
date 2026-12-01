//! Option axes and deterministic variant matrix generation.

use crate::{DomainError, DomainResult, Sku, Timestamp};
use std::collections::HashSet;

/// An option axis for a variant, e.g. "size" with values ["S", "M", "L"].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionAxis {
    pub name: String,
    pub values: Vec<String>,
}

impl OptionAxis {
    pub fn new(name: impl Into<String>, values: Vec<String>) -> DomainResult<Self> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(DomainError::invalid("axis", "name must not be empty"));
        }
        let mut seen = HashSet::new();
        let mut out = Vec::with_capacity(values.len());
        for (i, v) in values.into_iter().enumerate() {
            if v.trim().is_empty() {
                return Err(DomainError::invalid(
                    "axis value",
                    format!("value at index {i} must not be empty"),
                ));
            }
            if !seen.insert(v.clone()) {
                return Err(DomainError::invalid(
                    "axis value",
                    format!("duplicate value {v:?}"),
                ));
            }
            out.push(v);
        }
        if out.is_empty() {
            return Err(DomainError::invalid("axis", "must have at least one value"));
        }
        Ok(OptionAxis { name, values: out })
    }

    pub fn value_index(&self, value: &str) -> Option<usize> {
        self.values.iter().position(|v| v == value)
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

/// A concrete product variant produced by combining option axes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    pub axis_values: Vec<(String, String)>, // (axis_name, chosen_value)
    pub sku: Sku,
    pub generated_at: Timestamp,
}

impl Variant {
    pub fn new(
        axis_values: Vec<(String, String)>,
        base_sku: &str,
        now: Timestamp,
    ) -> DomainResult<Self> {
        let names: HashSet<&str> = axis_values.iter().map(|(n, _)| n.as_str()).collect();
        if names.len() != axis_values.len() {
            return Err(DomainError::invalid("axis", "duplicate axis names not allowed"));
        }
        for (n, v) in &axis_values {
            if n.trim().is_empty() {
                return Err(DomainError::invalid("axis", "axis name must not be empty"));
            }
            if v.trim().is_empty() {
                return Err(DomainError::invalid("axis", "axis value must not be empty"));
            }
        }

        let suffix: String = axis_values.iter().map(|(_, v)| sanitize_token(v)).collect::<Vec<_>>().join("-");
        let sku_str = if suffix.is_empty() {
            base_sku.to_string()
        } else {
            format!("{base_sku}-{suffix}")
        };
        let sku = Sku::new(sku_str)?;
        Ok(Variant {
            axis_values,
            sku,
            generated_at: now,
        })
    }

    pub fn get_value(&self, axis_name: &str) -> Option<&str> {
        self.axis_values
            .iter()
            .find(|(name, _)| name == axis_name)
            .map(|(_, v)| v.as_str())
    }
}

fn sanitize_token(s: &str) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_uppercase());
        } else if ch == '-' || ch == '_' || ch == ' ' {
            if !out.ends_with('-') {
                out.push('-');
            }
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    while out.starts_with('-') {
        out.remove(0);
    }
    if out.is_empty() {
        "X".to_string()
    } else {
        out
    }
}

/// Generate a complete variant matrix from a set of option axes.
pub struct VariantGenerator {
    base_sku: String,
    axes: Vec<OptionAxis>,
    now: Timestamp,
}

impl VariantGenerator {
    pub fn new(base_sku: impl Into<String>, axes: Vec<OptionAxis>, now: Timestamp) -> Self {
        Self {
            base_sku: base_sku.into(),
            axes,
            now,
        }
    }

    pub fn add_axis(&mut self, axis: OptionAxis) {
        self.axes.push(axis);
    }

    pub fn axes(&self) -> &[OptionAxis] {
        &self.axes
    }

    /// Generate all variants. Deterministic order: first axis slowest-varying.
    pub fn generate_all(&self) -> DomainResult<Vec<Variant>> {
        if self.axes.is_empty() {
            let sku = Sku::new(self.base_sku.clone())?;
            return Ok(vec![Variant {
                axis_values: Vec::new(),
                sku,
                generated_at: self.now,
            }]);
        }

        let mut out = Vec::new();
        let mut indices = vec![0usize; self.axes.len()];
        loop {
            let mut choices = Vec::with_capacity(self.axes.len());
            for (i, ax) in self.axes.iter().enumerate() {
                let val = ax.values[indices[i]].clone();
                choices.push((ax.name.clone(), val));
            }
            out.push(Variant::new(choices, &self.base_sku, self.now)?);

            // increment odometer (rightmost fastest)
            let mut pos = self.axes.len();
            while pos > 0 {
                pos -= 1;
                indices[pos] += 1;
                if indices[pos] < self.axes[pos].len() {
                    break;
                }
                indices[pos] = 0;
                if pos == 0 {
                    return Ok(out);
                }
            }
        }
    }
}
