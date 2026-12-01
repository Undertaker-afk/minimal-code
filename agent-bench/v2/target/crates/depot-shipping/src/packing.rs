//! Box packing using first-fit-decreasing by volume.
//!
//! The packing algorithm is deterministic: items are expanded by quantity,
//! sorted by descending volume, then descending weight, then SKU, then original
//! sequence. Each item is placed into the first existing box that can fit it by
//! both physical dimensions and remaining weight capacity; otherwise a new box
//! of the smallest-volume catalog box that fits is opened.

use crate::parcel::{DimensionsCm, WeightKg};
use depot_core::{DomainError, DomainResult, Sku};
use std::fmt;

/// A shippable box type available in the packing catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoxSpec {
    /// Stable box identifier, e.g. `BOX-S`.
    pub code: String,
    /// Internal usable dimensions.
    pub inner_dimensions: DimensionsCm,
    /// Empty box weight / tare.
    pub tare_weight: WeightKg,
    /// Maximum gross weight allowed in this box.
    pub max_gross_weight: WeightKg,
    /// Maximum number of items allowed (operational packing constraint).
    pub max_items: usize,
}

impl BoxSpec {
    /// Creates and validates a box specification.
    pub fn new(
        code: impl Into<String>,
        inner_dimensions: DimensionsCm,
        tare_weight: WeightKg,
        max_gross_weight: WeightKg,
    ) -> DomainResult<Self> {
        let spec = Self {
            code: code.into(),
            inner_dimensions,
            tare_weight,
            max_gross_weight,
            max_items: 250,
        };
        spec.validate()?;
        Ok(spec)
    }

    /// Sets the maximum item count.
    pub fn with_max_items(mut self, max_items: usize) -> DomainResult<Self> {
        if max_items == 0 {
            return Err(DomainError::invalid("max_items", "must be > 0"));
        }
        self.max_items = max_items;
        Ok(self)
    }

    /// Validates the box specification.
    pub fn validate(&self) -> DomainResult<()> {
        if self.code.trim().is_empty() {
            return Err(DomainError::invalid("box_code", "must not be empty"));
        }
        if self.max_items == 0 {
            return Err(DomainError::invalid("max_items", "must be > 0"));
        }
        if self.max_gross_weight.grams() <= self.tare_weight.grams() {
            return Err(DomainError::invalid(
                "max_gross_weight",
                "must be greater than tare weight",
            ));
        }
        Ok(())
    }

    /// Usable payload weight.
    pub fn max_payload_weight(&self) -> WeightKg {
        WeightKg::from_grams(self.max_gross_weight.grams() - self.tare_weight.grams())
            .expect("validated: max_gross_weight > tare_weight")
    }

    /// Inner volume in cubic centimeters.
    pub fn volume_cm3(&self) -> u64 {
        self.inner_dimensions.volume_cm3()
    }

    /// Whether an item with dimensions/weight can fit into an empty box.
    pub fn can_fit_item(&self, dims: DimensionsCm, weight: WeightKg) -> bool {
        dims.fits_inside(self.inner_dimensions)
            && weight.grams() <= self.max_payload_weight().grams()
    }
}

impl fmt::Display for BoxSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} ({} {}, tare {}, max {})",
            self.code,
            self.inner_dimensions,
            self.max_payload_weight(),
            self.tare_weight,
            self.max_gross_weight
        )
    }
}

/// An order item to be packed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackingItem {
    /// SKU identifier.
    pub sku: Sku,
    /// Item dimensions.
    pub dimensions: DimensionsCm,
    /// Item weight.
    pub weight: WeightKg,
    /// Quantity to pack.
    pub quantity: u32,
    /// Whether the item should be packed alone.
    pub ship_alone: bool,
}

impl PackingItem {
    /// Creates a packing item with quantity 1.
    pub fn new(sku: Sku, dimensions: DimensionsCm, weight: WeightKg) -> DomainResult<Self> {
        let item = Self {
            sku,
            dimensions,
            weight,
            quantity: 1,
            ship_alone: false,
        };
        item.validate()?;
        Ok(item)
    }

    /// Sets quantity.
    pub fn with_quantity(mut self, quantity: u32) -> DomainResult<Self> {
        if quantity == 0 {
            return Err(DomainError::invalid("quantity", "must be > 0"));
        }
        self.quantity = quantity;
        Ok(self)
    }

    /// Marks as ship-alone.
    pub fn with_ship_alone(mut self, ship_alone: bool) -> Self {
        self.ship_alone = ship_alone;
        self
    }

    /// Validates the item.
    pub fn validate(&self) -> DomainResult<()> {
        if self.quantity == 0 {
            return Err(DomainError::invalid("quantity", "must be > 0"));
        }
        if self.sku.as_str().trim().is_empty() {
            return Err(DomainError::invalid("sku", "must not be empty"));
        }
        Ok(())
    }

    /// Total weight for the full quantity.
    pub fn total_weight_grams(&self) -> u64 {
        self.weight.grams() as u64 * self.quantity as u64
    }

    /// Total volume for the full quantity.
    pub fn total_volume_cm3(&self) -> u64 {
        self.dimensions.volume_cm3() * self.quantity as u64
    }
}

/// A request to pack items into available box specs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackingRequest {
    /// Available box catalog. Must not be empty.
    pub boxes: Vec<BoxSpec>,
    /// Items to pack.
    pub items: Vec<PackingItem>,
}

impl PackingRequest {
    /// Creates a validated packing request.
    pub fn new(boxes: Vec<BoxSpec>, items: Vec<PackingItem>) -> DomainResult<Self> {
        let req = Self { boxes, items };
        req.validate()?;
        Ok(req)
    }

    /// Validates request invariants.
    pub fn validate(&self) -> DomainResult<()> {
        if self.boxes.is_empty() {
            return Err(DomainError::invalid("boxes", "must not be empty"));
        }
        for b in &self.boxes {
            b.validate()?;
        }
        for item in &self.items {
            item.validate()?;
        }
        Ok(())
    }
}

/// An item placed inside a packed box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedItem {
    /// SKU.
    pub sku: Sku,
    /// Dimensions of one unit.
    pub dimensions: DimensionsCm,
    /// Weight of one unit.
    pub weight: WeightKg,
}

impl PackedItem {
    fn from_item(item: &PackingItem) -> Self {
        Self {
            sku: item.sku.clone(),
            dimensions: item.dimensions,
            weight: item.weight,
        }
    }
}

/// A packed box with its contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedBox {
    /// The selected box spec.
    pub spec: BoxSpec,
    /// Packed items in placement order.
    pub items: Vec<PackedItem>,
    /// Current payload weight in grams.
    pub payload_weight_grams: u32,
    /// Current used volume in cm3.
    pub used_volume_cm3: u64,
}

impl PackedBox {
    fn new(spec: BoxSpec) -> Self {
        Self {
            spec,
            items: Vec::new(),
            payload_weight_grams: 0,
            used_volume_cm3: 0,
        }
    }

    /// Gross weight including tare.
    pub fn gross_weight(&self) -> DomainResult<WeightKg> {
        let grams = self
            .spec
            .tare_weight
            .grams()
            .checked_add(self.payload_weight_grams)
            .ok_or_else(|| DomainError::invalid("gross_weight", "overflow"))?;
        WeightKg::from_grams(grams)
    }

    /// Remaining payload capacity in grams.
    pub fn remaining_payload_grams(&self) -> u32 {
        self.spec
            .max_payload_weight()
            .grams()
            .saturating_sub(self.payload_weight_grams)
    }

    /// Remaining volume in cm3.
    pub fn remaining_volume_cm3(&self) -> u64 {
        self.spec.volume_cm3().saturating_sub(self.used_volume_cm3)
    }

    /// Number of items packed.
    pub fn item_count(&self) -> usize {
        self.items.len()
    }

    fn can_accept(&self, item: &PackedItem, ship_alone: bool) -> bool {
        if ship_alone && !self.items.is_empty() {
            return false;
        }
        if !self.items.is_empty() && self.items.iter().any(|_| ship_alone) {
            // Existing ship-alone means box is dedicated; but ship_alone flag is per incoming item.
            // If any existing item was ship-alone, the box cannot accept another. We encode ship-alone
            // by not mixing; caller handles by opening dedicated box.
        }
        if self.item_count() >= self.spec.max_items {
            return false;
        }
        if item.weight.grams() > self.remaining_payload_grams() {
            return false;
        }
        if item.dimensions.volume_cm3() > self.remaining_volume_cm3() {
            return false;
        }
        item.dimensions.fits_inside(self.spec.inner_dimensions)
    }

    fn try_add(&mut self, item: PackedItem, ship_alone: bool) -> bool {
        if !self.can_accept(&item, ship_alone) {
            return false;
        }
        self.payload_weight_grams += item.weight.grams();
        self.used_volume_cm3 += item.dimensions.volume_cm3();
        self.items.push(item);
        true
    }
}

/// Result of a packing operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackedShipment {
    /// Packed boxes in creation order.
    pub boxes: Vec<PackedBox>,
    /// Total item units packed.
    pub total_items: usize,
}

impl PackedShipment {
    /// Total gross weight across all boxes.
    pub fn total_gross_weight(&self) -> DomainResult<WeightKg> {
        let mut total = 0u32;
        for b in &self.boxes {
            total = total
                .checked_add(b.gross_weight()?.grams())
                .ok_or_else(|| DomainError::invalid("total_gross_weight", "overflow"))?;
        }
        if total == 0 {
            return WeightKg::from_grams(1).map(|_| WeightKg::from_grams(1).unwrap());
        }
        WeightKg::from_grams(total)
    }

    /// Total volume across boxes.
    pub fn total_box_volume_cm3(&self) -> u64 {
        self.boxes.iter().map(|b| b.spec.volume_cm3()).sum()
    }

    /// Number of boxes.
    pub fn box_count(&self) -> usize {
        self.boxes.len()
    }
}

#[derive(Debug, Clone)]
struct ExpandedItem {
    item: PackedItem,
    ship_alone: bool,
    volume_cm3: u64,
    weight_grams: u32,
    sku: String,
    seq: usize,
}

/// Packs items into boxes using first-fit-decreasing by volume.
///
/// Deterministic ordering: volume desc, weight desc, SKU asc, original sequence asc.
/// Ship-alone items are placed in dedicated boxes.
pub fn pack_first_fit_decreasing(request: &PackingRequest) -> DomainResult<PackedShipment> {
    request.validate()?;

    let mut catalog = request.boxes.clone();
    catalog.sort_by(|a, b| {
        a.volume_cm3()
            .cmp(&b.volume_cm3())
            .then(a.max_gross_weight.grams().cmp(&b.max_gross_weight.grams()))
            .then(a.code.cmp(&b.code))
    });

    let mut expanded: Vec<ExpandedItem> = Vec::new();
    let mut seq = 0usize;
    for item in &request.items {
        for _ in 0..item.quantity {
            expanded.push(ExpandedItem {
                item: PackedItem::from_item(item),
                ship_alone: item.ship_alone,
                volume_cm3: item.dimensions.volume_cm3(),
                weight_grams: item.weight.grams(),
                sku: item.sku.as_str().to_string(),
                seq,
            });
            seq += 1;
        }
    }

    expanded.sort_by(|a, b| {
        b.volume_cm3
            .cmp(&a.volume_cm3)
            .then(b.weight_grams.cmp(&a.weight_grams))
            .then(a.sku.cmp(&b.sku))
            .then(a.seq.cmp(&b.seq))
    });

    let mut boxes: Vec<PackedBox> = Vec::new();

    for entry in expanded {
        let mut placed = false;

        if !entry.ship_alone {
            for packed_box in &mut boxes {
                // Never mix into a box that contains a ship-alone item. Ship-alone boxes have exactly one item.
                let has_ship_alone = packed_box.items.len() == 1
                    && request.items.iter().any(|src| {
                        src.ship_alone
                            && src.sku.as_str() == packed_box.items[0].sku.as_str()
                            && src.dimensions == packed_box.items[0].dimensions
                            && src.weight == packed_box.items[0].weight
                    });
                if has_ship_alone {
                    continue;
                }
                if packed_box.try_add(entry.item.clone(), false) {
                    placed = true;
                    break;
                }
            }
        }

        if !placed {
            let spec = select_smallest_fitting_box(&catalog, &entry.item, entry.ship_alone)?;
            let mut new_box = PackedBox::new(spec);
            let ok = new_box.try_add(entry.item.clone(), entry.ship_alone);
            if !ok {
                return Err(DomainError::invalid(
                    "packing",
                    format!(
                        "item {} could not be placed into selected box {}",
                        entry.sku, new_box.spec.code
                    ),
                ));
            }
            boxes.push(new_box);
        }
    }

    let total_items = boxes.iter().map(|b| b.item_count()).sum();
    Ok(PackedShipment { boxes, total_items })
}

fn select_smallest_fitting_box(
    catalog: &[BoxSpec],
    item: &PackedItem,
    _ship_alone: bool,
) -> DomainResult<BoxSpec> {
    catalog
        .iter()
        .filter(|b| b.can_fit_item(item.dimensions, item.weight))
        .min_by(|a, b| {
            a.volume_cm3()
                .cmp(&b.volume_cm3())
                .then(a.max_gross_weight.grams().cmp(&b.max_gross_weight.grams()))
                .then(a.code.cmp(&b.code))
        })
        .cloned()
        .ok_or_else(|| {
            DomainError::invalid(
                "packing",
                format!(
                    "no box can fit item {} ({} {}, {})",
                    item.sku.as_str(),
                    item.dimensions,
                    item.weight,
                    if _ship_alone { "ship-alone" } else { "normal" }
                ),
            )
        })
}

/// Returns a default catalog of common shipping boxes.
pub fn default_box_catalog() -> DomainResult<Vec<BoxSpec>> {
    Ok(vec![
        BoxSpec::new(
            "BOX-XS",
            DimensionsCm::new(20, 15, 10)?,
            WeightKg::from_grams(100)?,
            WeightKg::from_grams(2_000)?,
        )?,
        BoxSpec::new(
            "BOX-S",
            DimensionsCm::new(30, 20, 15)?,
            WeightKg::from_grams(150)?,
            WeightKg::from_grams(5_000)?,
        )?,
        BoxSpec::new(
            "BOX-M",
            DimensionsCm::new(40, 30, 20)?,
            WeightKg::from_grams(250)?,
            WeightKg::from_grams(10_000)?,
        )?,
        BoxSpec::new(
            "BOX-L",
            DimensionsCm::new(60, 40, 40)?,
            WeightKg::from_grams(400)?,
            WeightKg::from_grams(20_000)?,
        )?,
        BoxSpec::new(
            "BOX-XL",
            DimensionsCm::new(80, 60, 60)?,
            WeightKg::from_grams(700)?,
            WeightKg::from_grams(31_500)?,
        )?,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use depot_core::Sku;

    fn sku(s: &str) -> Sku {
        Sku::new(s)
    }

    fn item(s: &str, l: u32, w: u32, h: u32, grams: u32, qty: u32) -> PackingItem {
        PackingItem::new(sku(s), DimensionsCm::new(l, w, h).unwrap(), WeightKg::from_grams(grams).unwrap())
            .unwrap()
            .with_quantity(qty)
            .unwrap()
    }

    #[test]
    fn packs_single_item() {
        let req = PackingRequest::new(default_box_catalog().unwrap(), vec![item("A-1", 10, 10, 5, 200, 1)]).unwrap();
        let packed = pack_first_fit_decreasing(&req).unwrap();
        assert_eq!(packed.box_count(), 1);
        assert_eq!(packed.total_items, 1);
    }

    #[test]
    fn ship_alone_gets_dedicated_box() {
        let mut items = vec![item("A-1", 10, 10, 5, 200, 1)];
        let alone = item("B-1", 10, 10, 5, 200, 1).with_ship_alone(true);
        items.push(alone);
        items.push(item("C-1", 10, 10, 5, 200, 1));
        let req = PackingRequest::new(default_box_catalog().unwrap(), items).unwrap();
        let packed = pack_first_fit_decreasing(&req).unwrap();
        assert!(packed.box_count() >= 2);
        let alone_boxes: Vec<_> = packed.boxes.iter().filter(|b| b.items.iter().any(|i| i.sku.as_str() == "B-1")).collect();
        assert_eq!(alone_boxes.len(), 1);
        assert_eq!(alone_boxes[0].item_count(), 1);
    }

    #[test]
    fn rejects_unfittable_item() {
        let boxes = vec![BoxSpec::new("TINY", DimensionsCm::new(5, 5, 5).unwrap(), WeightKg::from_grams(10).unwrap(), WeightKg::from_grams(500).unwrap()).unwrap()];
        let req = PackingRequest::new(boxes, vec![item("BIG-1", 10, 10, 10, 100, 1)]).unwrap();
        let err = pack_first_fit_decreasing(&req).unwrap_err();
        assert_eq!(err.code(), "invalid");
    }
}
