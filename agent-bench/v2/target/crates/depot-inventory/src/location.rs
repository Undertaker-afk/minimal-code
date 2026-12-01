//! Warehouse and location model: zone/aisle/rack/bin codes with deterministic
//! parse/format and validation.
//!
//! Location codes are represented as `warehouse/zone/aisle/rack/bin` where each
//! component is a short alphanumeric token. The format is stable and round-trips
//! through [`LocationCode::parse`] and [`LocationCode::to_string`].

use depot_core::{DomainError, DomainResult, LocationId, WarehouseId};
use std::fmt;
use std::str::FromStr;

/// A warehouse record used by inventory operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warehouse {
    id: WarehouseId,
    name: String,
    active: bool,
}

impl Warehouse {
    /// Creates a new warehouse. `id` and `name` must be non-empty.
    pub fn new(id: impl Into<WarehouseId>, name: impl Into<String>) -> DomainResult<Self> {
        let id = id.into();
        let name = name.into();
        depot_core::validate::non_empty("warehouse_id", id.as_str())?;
        depot_core::validate::non_empty("warehouse_name", &name)?;
        depot_core::validate::max_len("warehouse_name", &name, 120)?;
        Ok(Self {
            id,
            name,
            active: true,
        })
    }

    /// Returns the warehouse id.
    pub fn id(&self) -> &WarehouseId {
        &self.id
    }

    /// Returns the human-readable warehouse name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether the warehouse is active for receiving and picking.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Marks the warehouse active or inactive.
    pub fn set_active(&mut self, active: bool) {
        self.active = active;
    }

    /// Renames the warehouse.
    pub fn rename(&mut self, name: impl Into<String>) -> DomainResult<()> {
        let name = name.into();
        depot_core::validate::non_empty("warehouse_name", &name)?;
        depot_core::validate::max_len("warehouse_name", &name, 120)?;
        self.name = name;
        Ok(())
    }
}

fn validate_code_component(field: &str, raw: &str, max_len: usize) -> DomainResult<()> {
    depot_core::validate::non_empty(field, raw)?;
    depot_core::validate::max_len(field, raw, max_len)?;
    let ok = raw
        .chars()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-');
    if !ok {
        return Err(DomainError::invalid(
            field,
            format!("must contain only A-Z, 0-9, '-': {raw:?}"),
        ));
    }
    if raw.starts_with('-') || raw.ends_with('-') {
        return Err(DomainError::invalid(
            field,
            format!("must not start or end with '-': {raw:?}"),
        ));
    }
    Ok(())
}

macro_rules! code_type {
    ($(#[$meta:meta])* $name:ident, $field:literal, $max:expr) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            /// Parses and validates the code component.
            pub fn parse(raw: &str) -> DomainResult<Self> {
                let raw = raw.trim();
                validate_code_component($field, raw, $max)?;
                Ok(Self(raw.to_owned()))
            }

            /// Returns the raw code string.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl FromStr for $name {
            type Err = DomainError;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Self::parse(s)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
    };
}

code_type!(
    /// Warehouse zone identifier, e.g. `A`, `COLD`, `HAZ-1`.
    ZoneCode,
    "zone_code",
    16
);
code_type!(
    /// Aisle identifier within a zone, e.g. `01`, `A12`.
    AisleCode,
    "aisle_code",
    16
);
code_type!(
    /// Rack identifier within an aisle, e.g. `R01`.
    RackCode,
    "rack_code",
    16
);
code_type!(
    /// Bin identifier within a rack, e.g. `B01`, `TOP`.
    BinCode,
    "bin_code",
    16
);

/// A fully qualified warehouse location code.
///
/// Canonical string format: `<warehouse>/<zone>/<aisle>/<rack>/<bin>`.
/// Example: `WH-001/A/01/R03/B07`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LocationCode {
    warehouse: WarehouseId,
    zone: ZoneCode,
    aisle: AisleCode,
    rack: RackCode,
    bin: BinCode,
}

impl LocationCode {
    /// Builds a location code from validated components.
    pub fn new(
        warehouse: impl Into<WarehouseId>,
        zone: ZoneCode,
        aisle: AisleCode,
        rack: RackCode,
        bin: BinCode,
    ) -> DomainResult<Self> {
        let warehouse = warehouse.into();
        depot_core::validate::non_empty("warehouse_id", warehouse.as_str())?;
        depot_core::validate::max_len("warehouse_id", warehouse.as_str(), 32)?;
        Ok(Self {
            warehouse,
            zone,
            aisle,
            rack,
            bin,
        })
    }

    /// Parses `<warehouse>/<zone>/<aisle>/<rack>/<bin>`.
    pub fn parse(raw: &str) -> DomainResult<Self> {
        let raw = raw.trim();
        let parts: Vec<&str> = raw.split('/').collect();
        if parts.len() != 5 {
            return Err(DomainError::invalid(
                "location_code",
                format!("expected warehouse/zone/aisle/rack/bin, got {raw:?}"),
            ));
        }
        let warehouse = WarehouseId::new(parts[0].trim());
        let zone = ZoneCode::parse(parts[1])?;
        let aisle = AisleCode::parse(parts[2])?;
        let rack = RackCode::parse(parts[3])?;
        let bin = BinCode::parse(parts[4])?;
        Self::new(warehouse, zone, aisle, rack, bin)
    }

    /// Returns the warehouse id component.
    pub fn warehouse(&self) -> &WarehouseId {
        &self.warehouse
    }

    /// Returns the zone component.
    pub fn zone(&self) -> &ZoneCode {
        &self.zone
    }

    /// Returns the aisle component.
    pub fn aisle(&self) -> &AisleCode {
        &self.aisle
    }

    /// Returns the rack component.
    pub fn rack(&self) -> &RackCode {
        &self.rack
    }

    /// Returns the bin component.
    pub fn bin(&self) -> &BinCode {
        &self.bin
    }

    /// Returns the canonical string form, same as `Display`.
    pub fn as_str(&self) -> String {
        self.to_string()
    }

    /// A stable sort key for warehouse walk order: zone, aisle, rack, bin.
    pub fn walk_key(&self) -> (&str, &str, &str, &str) {
        (
            self.zone.as_str(),
            self.aisle.as_str(),
            self.rack.as_str(),
            self.bin.as_str(),
        )
    }

    /// Returns a compact location id suitable for `depot_core::LocationId`.
    pub fn to_location_id(&self) -> LocationId {
        LocationId::new(self.to_string())
    }
}

impl fmt::Display for LocationCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}/{}/{}/{}/{}",
            self.warehouse, self.zone, self.aisle, self.rack, self.bin
        )
    }
}

impl FromStr for LocationCode {
    type Err = DomainError;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

/// A physical location with metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    code: LocationCode,
    active: bool,
    pickable: bool,
    capacity_units: Option<i64>,
}

impl Location {
    /// Creates an active, pickable location with no explicit capacity limit.
    pub fn new(code: LocationCode) -> Self {
        Self {
            code,
            active: true,
            pickable: true,
            capacity_units: None,
        }
    }

    /// Sets an optional unit capacity limit (must be > 0 when present).
    pub fn with_capacity(mut self, capacity_units: i64) -> DomainResult<Self> {
        depot_core::validate::positive("capacity_units", capacity_units)?;
        self.capacity_units = Some(capacity_units);
        Ok(self)
    }

    /// Returns the location code.
    pub fn code(&self) -> &LocationCode {
        &self.code
    }

    /// Returns the warehouse id.
    pub fn warehouse_id(&self) -> &WarehouseId {
        self.code.warehouse()
    }

    /// Whether stock can be stored here.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Whether stock can be picked from here.
    pub fn is_pickable(&self) -> bool {
        self.pickable
    }

    /// Optional maximum unit capacity.
    pub fn capacity_units(&self) -> Option<i64> {
        self.capacity_units
    }

    /// Marks location active/inactive.
    pub fn set_active(&mut self, active: bool) {
        self.active = active;
        if !active {
            self.pickable = false;
        }
    }

    /// Marks location pickable/unpickable. Inactive locations cannot be pickable.
    pub fn set_pickable(&mut self, pickable: bool) -> DomainResult<()> {
        if pickable && !self.active {
            return Err(DomainError::invalid(
                "pickable",
                "inactive location cannot be pickable",
            ));
        }
        self.pickable = pickable;
        Ok(())
    }

    /// Updates capacity. `None` clears limit; `Some` must be > 0.
    pub fn set_capacity_units(&mut self, capacity_units: Option<i64>) -> DomainResult<()> {
        if let Some(c) = capacity_units {
            depot_core::validate::positive("capacity_units", c)?;
        }
        self.capacity_units = capacity_units;
        Ok(())
    }

    /// Checks whether `qty` additional units fit in the location.
    pub fn can_accept(&self, current_units: i64, qty: i64) -> bool {
        if !self.active || qty < 0 {
            return false;
        }
        match self.capacity_units {
            Some(cap) => current_units.saturating_add(qty) <= cap,
            None => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warehouse_requires_name() {
        let err = Warehouse::new("WH-1", " ").unwrap_err();
        assert!(matches!(err, DomainError::Invalid { .. }));
    }

    #[test]
    fn code_component_rejects_bad_chars() {
        assert!(ZoneCode::parse("a").is_err());
        assert!(ZoneCode::parse("A B").is_err());
        assert!(ZoneCode::parse("-A").is_err());
        assert!(ZoneCode::parse("A-").is_err());
        assert!(ZoneCode::parse("A_B").is_err());
    }

    #[test]
    fn location_code_round_trips() {
        let code = LocationCode::parse("WH-001/A/01/R03/B07").unwrap();
        assert_eq!(code.to_string(), "WH-001/A/01/R03/B07");
        assert_eq!(code.warehouse().as_str(), "WH-001");
        assert_eq!(code.zone().as_str(), "A");
        assert_eq!(code.aisle().as_str(), "01");
        assert_eq!(code.rack().as_str(), "R03");
        assert_eq!(code.bin().as_str(), "B07");
    }

    #[test]
    fn location_code_rejects_wrong_shape() {
        let err = LocationCode::parse("WH-001/A/01/R03").unwrap_err();
        assert!(matches!(err, DomainError::Invalid { .. }));
    }

    #[test]
    fn location_capacity_and_pickable_rules() {
        let code = LocationCode::parse("WH-1/A/01/R1/B1").unwrap();
        let mut loc = Location::new(code).with_capacity(10).unwrap();
        assert!(loc.can_accept(7, 3));
        assert!(!loc.can_accept(8, 3));
        loc.set_active(false);
        assert!(!loc.is_pickable());
        let err = loc.set_pickable(true).unwrap_err();
        assert!(matches!(err, DomainError::Invalid { .. }));
    }
}
