//! Parcel dimensions, weight, and volumetric-weight calculation.
//!
//! Carriers bill by the greater of actual weight and volumetric weight.
//! Volumetric weight is computed as `L * W * H / divisor` in centimeters and
//! kilograms, rounded up to the nearest gram-equivalent step used by the
//! carrier divisor (we keep grams internally for precision).

use depot_core::{DomainError, DomainResult};
use std::fmt;

/// Dimensions in centimeters.
///
/// The internal representation is millimeters to avoid floating point while
/// still accepting centimeter precision from callers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DimensionsCm {
    length_mm: u32,
    width_mm: u32,
    height_mm: u32,
}

impl DimensionsCm {
    /// Creates dimensions from centimeter values.
    ///
    /// Values must be positive and <= 500 cm to guard against absurd inputs.
    pub fn new(length_cm: u32, width_cm: u32, height_cm: u32) -> DomainResult<Self> {
        Self::from_mm(length_cm.saturating_mul(10), width_cm.saturating_mul(10), height_cm.saturating_mul(10))
    }

    /// Creates dimensions from millimeter values.
    pub fn from_mm(length_mm: u32, width_mm: u32, height_mm: u32) -> DomainResult<Self> {
        for (name, value) in [("length_mm", length_mm), ("width_mm", width_mm), ("height_mm", height_mm)] {
            if value == 0 {
                return Err(DomainError::invalid(name, "must be > 0"));
            }
            if value > 5_000 {
                return Err(DomainError::invalid(name, "must be <= 5000 mm"));
            }
        }
        Ok(Self {
            length_mm,
            width_mm,
            height_mm,
        })
    }

    /// Length in centimeters (rounded down from mm representation).
    pub fn length_cm(self) -> u32 {
        self.length_mm / 10
    }

    /// Width in centimeters.
    pub fn width_cm(self) -> u32 {
        self.width_mm / 10
    }

    /// Height in centimeters.
    pub fn height_cm(self) -> u32 {
        self.height_mm / 10
    }

    /// Length in millimeters.
    pub fn length_mm(self) -> u32 {
        self.length_mm
    }

    /// Width in millimeters.
    pub fn width_mm(self) -> u32 {
        self.width_mm
    }

    /// Height in millimeters.
    pub fn height_mm(self) -> u32 {
        self.height_mm
    }

    /// Volume in cubic centimeters, rounded up from mm precision.
    pub fn volume_cm3(self) -> u64 {
        let mm3 = self.length_mm as u64 * self.width_mm as u64 * self.height_mm as u64;
        mm3.div_ceil(1_000)
    }

    /// Volume in cubic millimeters.
    pub fn volume_mm3(self) -> u64 {
        self.length_mm as u64 * self.width_mm as u64 * self.height_mm as u64
    }

    /// Girth: longest side + 2*(sum of other two sides), in cm.
    pub fn girth_cm(self) -> u32 {
        let mut sides = [self.length_mm, self.width_mm, self.height_mm];
        sides.sort_unstable();
        let small1 = sides[0];
        let small2 = sides[1];
        let long = sides[2];
        (long + 2 * (small1 + small2)).div_ceil(10)
    }

    /// Longest side in cm, rounded up.
    pub fn longest_side_cm(self) -> u32 {
        self.length_mm.max(self.width_mm).max(self.height_mm).div_ceil(10)
    }

    /// Returns dimensions sorted descending.
    pub fn sorted_desc(self) -> [u32; 3] {
        let mut s = [self.length_mm, self.width_mm, self.height_mm];
        s.sort_unstable_by(|a, b| b.cmp(a));
        s
    }

    /// Whether this parcel can fit inside `container` by axis-aligned rotation.
    pub fn fits_inside(self, container: DimensionsCm) -> bool {
        let a = self.sorted_desc();
        let b = container.sorted_desc();
        a[0] <= b[0] && a[1] <= b[1] && a[2] <= b[2]
    }
}

impl fmt::Display for DimensionsCm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}x{}x{}cm",
            self.length_cm(),
            self.width_cm(),
            self.height_cm()
        )
    }
}

/// Weight in grams.
///
/// Gram precision avoids float rounding issues in shipping calculations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WeightKg {
    grams: u32,
}

impl WeightKg {
    /// Creates a weight from grams.
    pub fn from_grams(grams: u32) -> DomainResult<Self> {
        if grams == 0 {
            return Err(DomainError::invalid("weight_grams", "must be > 0"));
        }
        if grams > 2_000_000 {
            return Err(DomainError::invalid("weight_grams", "must be <= 2,000,000 g"));
        }
        Ok(Self { grams })
    }

    /// Creates a weight from kilograms, rounded to nearest gram.
    pub fn from_kg(kg: f64) -> DomainResult<Self> {
        if !kg.is_finite() || kg <= 0.0 {
            return Err(DomainError::invalid("weight_kg", "must be finite and > 0"));
        }
        let grams = (kg * 1000.0).round();
        if grams < 1.0 || grams > 2_000_000.0 {
            return Err(DomainError::invalid("weight_kg", "out of supported range"));
        }
        Ok(Self { grams: grams as u32 })
    }

    /// Weight in grams.
    pub fn grams(self) -> u32 {
        self.grams
    }

    /// Weight in kilograms as f64 for display/calculation boundaries.
    pub fn kg(self) -> f64 {
        self.grams as f64 / 1000.0
    }

    /// Adds two weights.
    pub fn checked_add(self, other: WeightKg) -> DomainResult<WeightKg> {
        let grams = self
            .grams
            .checked_add(other.grams)
            .ok_or_else(|| DomainError::invalid("weight_grams", "overflow"))?;
        WeightKg::from_grams(grams)
    }

    /// Returns the heavier of two weights.
    pub fn max(self, other: WeightKg) -> WeightKg {
        if other.grams > self.grams { other } else { self }
    }
}

impl fmt::Display for WeightKg {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kg = self.grams / 1000;
        let rem = self.grams % 1000;
        write!(f, "{kg}.{rem:03}kg")
    }
}

/// A physical parcel to be shipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parcel {
    /// Parcel dimensions.
    pub dimensions: DimensionsCm,
    /// Actual parcel weight.
    pub actual_weight: WeightKg,
    /// Optional declared value in minor units for insurance/surcharge logic.
    pub declared_value_minor: Option<i64>,
    /// Whether the parcel is marked fragile (affects packing/label notes).
    pub fragile: bool,
}

impl Parcel {
    /// Creates and validates a parcel.
    pub fn new(dimensions: DimensionsCm, actual_weight: WeightKg) -> DomainResult<Self> {
        let parcel = Self {
            dimensions,
            actual_weight,
            declared_value_minor: None,
            fragile: false,
        };
        parcel.validate()?;
        Ok(parcel)
    }

    /// Sets declared value in minor currency units.
    pub fn with_declared_value(mut self, minor: i64) -> DomainResult<Self> {
        if minor < 0 {
            return Err(DomainError::invalid("declared_value_minor", "must be >= 0"));
        }
        self.declared_value_minor = Some(minor);
        Ok(self)
    }

    /// Marks the parcel as fragile.
    pub fn with_fragile(mut self, fragile: bool) -> Self {
        self.fragile = fragile;
        self
    }

    /// Validates parcel constraints.
    pub fn validate(&self) -> DomainResult<()> {
        if self.dimensions.longest_side_cm() > 300 {
            return Err(DomainError::invalid("dimensions", "longest side exceeds 300 cm"));
        }
        if self.dimensions.girth_cm() > 400 {
            return Err(DomainError::invalid("dimensions", "girth exceeds 400 cm"));
        }
        if let Some(value) = self.declared_value_minor {
            if value < 0 {
                return Err(DomainError::invalid("declared_value_minor", "must be >= 0"));
            }
        }
        Ok(())
    }

    /// Computes volumetric weight in grams using a carrier divisor.
    ///
    /// Formula: `ceil(length_cm * width_cm * height_cm * 1000 / divisor)`.
    /// Common divisors: 5000 (metric air/express), 6000, 4000.
    pub fn volumetric_weight_grams(&self, divisor: u32) -> DomainResult<u32> {
        if divisor == 0 {
            return Err(DomainError::invalid("divisor", "must be > 0"));
        }
        let cm3 = self.dimensions.volume_cm3() as u128;
        let grams = (cm3 * 1000).div_ceil(divisor as u128);
        u32::try_from(grams).map_err(|_| DomainError::invalid("volumetric_weight", "overflow"))
    }

    /// Returns billable weight: max(actual, volumetric).
    pub fn billable_weight(&self, divisor: u32) -> DomainResult<WeightKg> {
        let volumetric = WeightKg::from_grams(self.volumetric_weight_grams(divisor)?)?;
        Ok(self.actual_weight.max(volumetric))
    }

    /// Whether the parcel is oversize by a simple longest-side threshold.
    pub fn is_oversize(&self, longest_side_cm: u32) -> bool {
        self.dimensions.longest_side_cm() > longest_side_cm
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dimensions_volume_and_girth() {
        let d = DimensionsCm::new(50, 40, 30).unwrap();
        assert_eq!(d.volume_cm3(), 60_000);
        assert_eq!(d.longest_side_cm(), 50);
        assert_eq!(d.girth_cm(), 190); // 50 + 2*(40+30)
    }

    #[test]
    fn dimensions_fit_inside_rotation() {
        let inner = DimensionsCm::new(30, 10, 20).unwrap();
        let outer = DimensionsCm::new(20, 30, 10).unwrap();
        let small = DimensionsCm::new(21, 30, 10).unwrap();
        assert!(inner.fits_inside(outer));
        assert!(!small.fits_inside(outer));
    }

    #[test]
    fn volumetric_weight_uses_divisor() {
        let parcel = Parcel::new(DimensionsCm::new(50, 40, 30).unwrap(), WeightKg::from_grams(2000).unwrap()).unwrap();
        // 60000 / 5000 = 12kg
        assert_eq!(parcel.volumetric_weight_grams(5000).unwrap(), 12_000);
        assert_eq!(parcel.billable_weight(5000).unwrap().grams(), 12_000);
        assert_eq!(parcel.billable_weight(6000).unwrap().grams(), 10_000);
    }

    #[test]
    fn weight_add_and_bounds() {
        let a = WeightKg::from_grams(500).unwrap();
        let b = WeightKg::from_grams(700).unwrap();
        assert_eq!(a.checked_add(b).unwrap().grams(), 1200);
        assert!(WeightKg::from_grams(0).is_err());
    }
}
