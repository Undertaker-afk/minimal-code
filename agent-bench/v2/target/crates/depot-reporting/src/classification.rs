//! Inventory ABC/XYZ classification.
//!
//! - **ABC** classifies items by contribution (Pareto): cumulative share of total
//!   value/volume determines A, B, or C.
//! - **XYZ** classifies items by demand variability: coefficient of variation (CV)
//!   determines X, Y, or Z.
//!
//! The combined ABC/XYZ matrix is commonly used for inventory policy selection.

use depot_core::{DomainError, DomainResult};
use std::cmp::Ordering;
use std::collections::BTreeMap;

/// ABC class based on cumulative contribution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum AbcClass {
    /// High contribution.
    A,
    /// Medium contribution.
    B,
    /// Low contribution.
    C,
}

impl AbcClass {
    /// Parses `A`, `B`, or `C`.
    pub fn parse(s: &str) -> DomainResult<Self> {
        match s.trim().to_ascii_uppercase().as_str() {
            "A" => Ok(Self::A),
            "B" => Ok(Self::B),
            "C" => Ok(Self::C),
            other => Err(DomainError::invalid(
                "abc_class",
                format!("expected A/B/C, got {other:?}"),
            )),
        }
    }

    /// Returns class label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
        }
    }
}

/// XYZ class based on demand coefficient of variation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum XyzClass {
    /// Stable demand.
    X,
    /// Moderately variable demand.
    Y,
    /// Highly variable / sporadic demand.
    Z,
}

impl XyzClass {
    /// Parses `X`, `Y`, or `Z`.
    pub fn parse(s: &str) -> DomainResult<Self> {
        match s.trim().to_ascii_uppercase().as_str() {
            "X" => Ok(Self::X),
            "Y" => Ok(Self::Y),
            "Z" => Ok(Self::Z),
            other => Err(DomainError::invalid(
                "xyz_class",
                format!("expected X/Y/Z, got {other:?}"),
            )),
        }
    }

    /// Returns class label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::X => "X",
            Self::Y => "Y",
            Self::Z => "Z",
        }
    }
}

/// Combined ABC/XYZ class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AbcXyzClass {
    /// ABC component.
    pub abc: AbcClass,
    /// XYZ component.
    pub xyz: XyzClass,
}

impl AbcXyzClass {
    /// Creates a combined class.
    pub fn new(abc: AbcClass, xyz: XyzClass) -> Self {
        Self { abc, xyz }
    }

    /// Returns a compact label like `AX`.
    pub fn code(self) -> String {
        format!("{}{}", self.abc.as_str(), self.xyz.as_str())
    }
}

/// Input for ABC classification.
#[derive(Debug, Clone, PartialEq)]
pub struct AbcItem {
    /// Stable item identifier (SKU, product id, etc.).
    pub key: String,
    /// Contribution value (annual consumption value, units, revenue minor units).
    ///
    /// Must be non-negative. Values are treated as unitless weights.
    pub value: f64,
}

impl AbcItem {
    /// Creates an ABC input item.
    pub fn new(key: impl Into<String>, value: f64) -> DomainResult<Self> {
        let item = Self {
            key: key.into(),
            value,
        };
        item.validate()?;
        Ok(item)
    }

    fn validate(&self) -> DomainResult<()> {
        if self.key.trim().is_empty() {
            return Err(DomainError::invalid("abc.key", "key must not be empty"));
        }
        if !self.value.is_finite() || self.value < 0.0 {
            return Err(DomainError::invalid(
                "abc.value",
                format!("value must be finite and >= 0, got {}", self.value),
            ));
        }
        Ok(())
    }
}

/// Thresholds for ABC classification.
///
/// `a_share` is the cumulative share cutoff for class A, `b_share` for A+B.
/// Defaults are 0.80 / 0.95.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AbcThresholds {
    /// Cumulative share upper bound for class A.
    pub a_share: f64,
    /// Cumulative share upper bound for class B (A+B).
    pub b_share: f64,
}

impl Default for AbcThresholds {
    fn default() -> Self {
        Self {
            a_share: 0.80,
            b_share: 0.95,
        }
    }
}

impl AbcThresholds {
    /// Creates validated thresholds.
    pub fn new(a_share: f64, b_share: f64) -> DomainResult<Self> {
        let t = Self { a_share, b_share };
        t.validate()?;
        Ok(t)
    }

    fn validate(&self) -> DomainResult<()> {
        if !self.a_share.is_finite() || !self.b_share.is_finite() {
            return Err(DomainError::invalid(
                "abc_thresholds",
                "thresholds must be finite",
            ));
        }
        if !(0.0 < self.a_share && self.a_share < self.b_share && self.b_share <= 1.0) {
            return Err(DomainError::invalid(
                "abc_thresholds",
                format!(
                    "expected 0 < a_share < b_share <= 1, got a={}, b={}",
                    self.a_share, self.b_share
                ),
            ));
        }
        Ok(())
    }

    fn classify(&self, cumulative_share: f64) -> AbcClass {
        if cumulative_share <= self.a_share + f64::EPSILON {
            AbcClass::A
        } else if cumulative_share <= self.b_share + f64::EPSILON {
            AbcClass::B
        } else {
            AbcClass::C
        }
    }
}

/// Result row for ABC classification.
#[derive(Debug, Clone, PartialEq)]
pub struct AbcClassification {
    /// Item key.
    pub key: String,
    /// Original contribution value.
    pub value: f64,
    /// Share of total contribution (`value / total`).
    pub share: f64,
    /// Cumulative share after sorting by descending value.
    pub cumulative_share: f64,
    /// Assigned class.
    pub class: AbcClass,
    /// 1-based rank by descending value.
    pub rank: usize,
}

/// Classifies items by Pareto cumulative share.
///
/// Items are sorted by descending `value`, then by key for deterministic ties.
/// Zero-total inputs classify every item as `C` with zero shares.
pub fn classify_abc(
    items: &[AbcItem],
    thresholds: AbcThresholds,
) -> DomainResult<Vec<AbcClassification>> {
    thresholds.validate()?;
    for item in items {
        item.validate()?;
    }

    let mut indexed: Vec<&AbcItem> = items.iter().collect();
    indexed.sort_by(|a, b| match b.value.partial_cmp(&a.value).unwrap_or(Ordering::Equal) {
        Ordering::Equal => a.key.cmp(&b.key),
        other => other,
    });

    let total: f64 = indexed.iter().map(|i| i.value).sum();
    let mut cumulative = 0.0;
    let mut out = Vec::with_capacity(indexed.len());
    for (idx, item) in indexed.into_iter().enumerate() {
        let share = if total <= 0.0 { 0.0 } else { item.value / total };
        cumulative += share;
        let cumulative_share = if total <= 0.0 { 0.0 } else { cumulative.min(1.0) };
        let class = if total <= 0.0 {
            AbcClass::C
        } else {
            thresholds.classify(cumulative_share)
        };
        out.push(AbcClassification {
            key: item.key.clone(),
            value: item.value,
            share,
            cumulative_share,
            class,
            rank: idx + 1,
        });
    }
    Ok(out)
}

/// Input for XYZ classification.
#[derive(Debug, Clone, PartialEq)]
pub struct XyzItem {
    /// Stable item identifier.
    pub key: String,
    /// Demand series over comparable periods (e.g. weekly units).
    pub demand: Vec<f64>,
}

impl XyzItem {
    /// Creates an XYZ input item.
    pub fn new(key: impl Into<String>, demand: Vec<f64>) -> DomainResult<Self> {
        let item = Self {
            key: key.into(),
            demand,
        };
        item.validate()?;
        Ok(item)
    }

    fn validate(&self) -> DomainResult<()> {
        if self.key.trim().is_empty() {
            return Err(DomainError::invalid("xyz.key", "key must not be empty"));
        }
        if self.demand.is_empty() {
            return Err(DomainError::invalid(
                "xyz.demand",
                "demand series must not be empty",
            ));
        }
        for (idx, value) in self.demand.iter().enumerate() {
            if !value.is_finite() || *value < 0.0 {
                return Err(DomainError::invalid(
                    "xyz.demand",
                    format!("demand[{idx}] must be finite and >= 0, got {value}"),
                ));
            }
        }
        Ok(())
    }
}

/// Thresholds for XYZ classification by coefficient of variation.
///
/// Defaults are 0.10 / 0.25.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct XyzThresholds {
    /// CV upper bound for class X.
    pub x_cv: f64,
    /// CV upper bound for class Y.
    pub y_cv: f64,
}

impl Default for XyzThresholds {
    fn default() -> Self {
        Self { x_cv: 0.10, y_cv: 0.25 }
    }
}

impl XyzThresholds {
    /// Creates validated thresholds.
    pub fn new(x_cv: f64, y_cv: f64) -> DomainResult<Self> {
        let t = Self { x_cv, y_cv };
        t.validate()?;
        Ok(t)
    }

    fn validate(&self) -> DomainResult<()> {
        if !self.x_cv.is_finite() || !self.y_cv.is_finite() {
            return Err(DomainError::invalid("xyz_thresholds", "thresholds must be finite"));
        }
        if !(0.0 <= self.x_cv && self.x_cv < self.y_cv) {
            return Err(DomainError::invalid(
                "xyz_thresholds",
                format!("expected 0 <= x_cv < y_cv, got x={}, y={}", self.x_cv, self.y_cv),
            ));
        }
        Ok(())
    }

    fn classify(&self, cv: f64) -> XyzClass {
        if cv <= self.x_cv + f64::EPSILON {
            XyzClass::X
        } else if cv <= self.y_cv + f64::EPSILON {
            XyzClass::Y
        } else {
            XyzClass::Z
        }
    }
}

/// Result row for XYZ classification.
#[derive(Debug, Clone, PartialEq)]
pub struct XyzClassification {
    /// Item key.
    pub key: String,
    /// Demand mean.
    pub mean: f64,
    /// Population standard deviation.
    pub std_dev: f64,
    /// Coefficient of variation (`std_dev / mean`); zero when mean is zero.
    pub cv: f64,
    /// Assigned class.
    pub class: XyzClass,
}

/// Classifies items by coefficient of variation.
///
/// CV is computed as population standard deviation divided by mean. When mean is
/// zero (all-zero demand), CV is treated as 0 and class X is assigned.
pub fn classify_xyz(
    items: &[XyzItem],
    thresholds: XyzThresholds,
) -> DomainResult<Vec<XyzClassification>> {
    thresholds.validate()?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        item.validate()?;
        let mean = arithmetic_mean(&item.demand);
        let std_dev = population_std_dev(&item.demand, mean);
        let cv = if mean <= 0.0 { 0.0 } else { std_dev / mean };
        let class = thresholds.classify(cv);
        out.push(XyzClassification {
            key: item.key.clone(),
            mean,
            std_dev,
            cv,
            class,
        });
    }
    out.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(out)
}

/// Combined ABC/XYZ classification row.
#[derive(Debug, Clone, PartialEq)]
pub struct AbcXyzClassification {
    /// Item key.
    pub key: String,
    /// ABC result, when present.
    pub abc: Option<AbcClassification>,
    /// XYZ result, when present.
    pub xyz: Option<XyzClassification>,
    /// Combined class when both ABC and XYZ are present.
    pub combined: Option<AbcXyzClass>,
}

/// Builds a combined ABC/XYZ matrix by key.
///
/// Items present in only one classification are included with the missing side set
/// to `None`.
pub fn classify_abc_xyz(
    abc_items: &[AbcItem],
    abc_thresholds: AbcThresholds,
    xyz_items: &[XyzItem],
    xyz_thresholds: XyzThresholds,
) -> DomainResult<Vec<AbcXyzClassification>> {
    let abc = classify_abc(abc_items, abc_thresholds)?;
    let xyz = classify_xyz(xyz_items, xyz_thresholds)?;

    let mut map: BTreeMap<String, AbcXyzClassification> = BTreeMap::new();
    for row in abc {
        let key = row.key.clone();
        map.insert(
            key.clone(),
            AbcXyzClassification {
                key,
                abc: Some(row),
                xyz: None,
                combined: None,
            },
        );
    }
    for row in xyz {
        let entry = map.entry(row.key.clone()).or_insert_with(|| AbcXyzClassification {
            key: row.key.clone(),
            abc: None,
            xyz: None,
            combined: None,
        });
        entry.xyz = Some(row);
    }

    let mut out: Vec<AbcXyzClassification> = map.into_values().collect();
    for row in &mut out {
        row.combined = match (&row.abc, &row.xyz) {
            (Some(a), Some(x)) => Some(AbcXyzClass::new(a.class, x.class)),
            _ => None,
        };
    }
    out.sort_by(|a, b| a.key.cmp(&b.key));
    Ok(out)
}

/// Counts ABC/XYZ combinations into a matrix.
///
/// The matrix contains all 9 standard combinations.
pub fn abc_xyz_matrix(rows: &[AbcXyzClassification]) -> BTreeMap<String, usize> {
    let mut matrix = BTreeMap::new();
    for abc in [AbcClass::A, AbcClass::B, AbcClass::C] {
        for xyz in [XyzClass::X, XyzClass::Y, XyzClass::Z] {
            matrix.insert(AbcXyzClass::new(abc, xyz).code(), 0);
        }
    }
    for row in rows {
        if let Some(combined) = row.combined {
            let entry = matrix.entry(combined.code()).or_insert(0);
            *entry += 1;
        }
    }
    matrix
}

fn arithmetic_mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        0.0
    } else {
        values.iter().sum::<f64>() / values.len() as f64
    }
}

fn population_std_dev(values: &[f64], mean: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let variance = values
        .iter()
        .map(|v| {
            let d = *v - mean;
            d * d
        })
        .sum::<f64>()
        / values.len() as f64;
    variance.sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abc_classifies_pareto() {
        let items = vec![
            AbcItem::new("a", 70.0).unwrap(),
            AbcItem::new("b", 20.0).unwrap(),
            AbcItem::new("c", 10.0).unwrap(),
        ];
        let rows = classify_abc(&items, AbcThresholds::default()).unwrap();
        assert_eq!(rows[0].class, AbcClass::A);
        assert_eq!(rows[1].class, AbcClass::B);
        assert_eq!(rows[2].class, AbcClass::C);
    }

    #[test]
    fn xyz_cv_classification() {
        let items = vec![
            XyzItem::new("steady", vec![10.0, 10.0, 10.0]).unwrap(),
            XyzItem::new("volatile", vec![0.0, 10.0, 0.0, 20.0]).unwrap(),
        ];
        let rows = classify_xyz(&items, XyzThresholds::default()).unwrap();
        let steady = rows.iter().find(|r| r.key == "steady").unwrap();
        let volatile = rows.iter().find(|r| r.key == "volatile").unwrap();
        assert_eq!(steady.class, XyzClass::X);
        assert_eq!(volatile.class, XyzClass::Z);
    }
}
