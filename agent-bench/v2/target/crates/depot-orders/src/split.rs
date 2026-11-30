//! Split fulfillment: split an order into shipment groups by warehouse availability.
//!
//! The caller provides an availability map `(sku -> warehouse -> available_qty)`.
//! The splitter allocates each order line across warehouses, preferring the
//! line's `preferred_warehouse` when it has stock, then filling by deterministic
//! warehouse-id order. Unfulfillable remainder is reported explicitly.

use std::collections::BTreeMap;

use depot_core::{DomainError, DomainResult, Sku, WarehouseId};

use crate::model::Order;

/// Availability map: for each SKU, how many units are available at each warehouse.
pub type AvailabilityMap = BTreeMap<Sku, BTreeMap<WarehouseId, i64>>;

/// A single allocation of a quantity of an order line to a warehouse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitAllocation {
    pub line_id: String,
    pub sku: Sku,
    pub warehouse_id: WarehouseId,
    pub quantity: i64,
}

/// A shipment group: all allocations assigned to one warehouse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShipmentGroup {
    pub warehouse_id: WarehouseId,
    pub allocations: Vec<SplitAllocation>,
}

impl ShipmentGroup {
    /// Total quantity in this shipment group.
    pub fn total_quantity(&self) -> i64 {
        self.allocations.iter().map(|a| a.quantity).sum()
    }

    /// Distinct line count.
    pub fn line_count(&self) -> usize {
        let mut ids: Vec<&str> = self.allocations.iter().map(|a| a.line_id.as_str()).collect();
        ids.sort();
        ids.dedup();
        ids.len()
    }
}

/// Unallocated remainder for a line when availability is insufficient.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnallocatedLine {
    pub line_id: String,
    pub sku: Sku,
    pub requested: i64,
    pub allocated: i64,
    pub unallocated: i64,
}

/// Result of splitting an order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitResult {
    /// Shipment groups keyed by warehouse, in deterministic warehouse-id order.
    pub shipments: Vec<ShipmentGroup>,
    /// Lines (or partial lines) that could not be allocated.
    pub unallocated: Vec<UnallocatedLine>,
}

impl SplitResult {
    /// Whether every line was fully allocated.
    pub fn is_fully_allocated(&self) -> bool {
        self.unallocated.is_empty()
    }

    /// Total allocated quantity across all shipments.
    pub fn allocated_quantity(&self) -> i64 {
        self.shipments.iter().map(|s| s.total_quantity()).sum()
    }

    /// Total unallocated quantity.
    pub fn unallocated_quantity(&self) -> i64 {
        self.unallocated.iter().map(|u| u.unallocated).sum()
    }

    /// Number of warehouses involved.
    pub fn warehouse_count(&self) -> usize {
        self.shipments.len()
    }
}

/// Split an order into shipment groups based on warehouse availability.
///
/// # Rules
/// - Each order line's `quantity` is allocated across warehouses that have stock
///   for the line SKU.
/// - If `preferred_warehouse` is set and has availability, it is filled first.
/// - Remaining allocation proceeds in deterministic ascending `WarehouseId` order.
/// - Availability is treated as a snapshot; the function does not mutate it.
/// - A line with zero allocatable stock appears in `unallocated`.
/// - Returns `Invalid` if the order has no lines or contains invalid quantities.
///
/// The result is deterministic for the same order and availability map.
pub fn split_order(order: &Order, availability: &AvailabilityMap) -> DomainResult<SplitResult> {
    if order.lines.is_empty() {
        return Err(DomainError::invalid(
            "order.lines",
            "cannot split an order with no lines",
        ));
    }

    // Mutable working copy of availability so we don't double-allocate across lines.
    let mut avail: BTreeMap<String, BTreeMap<String, i64>> = BTreeMap::new();
    for (sku, wh_map) in availability {
        let inner = avail.entry(sku.to_string()).or_default();
        for (wh, qty) in wh_map {
            if *qty < 0 {
                return Err(DomainError::invalid(
                    "availability",
                    format!("negative availability for {} at {}", sku, wh),
                ));
            }
            inner.insert(wh.to_string(), *qty);
        }
    }

    // warehouse_id -> allocations
    let mut groups: BTreeMap<String, Vec<SplitAllocation>> = BTreeMap::new();
    let mut unallocated: Vec<UnallocatedLine> = Vec::new();

    for line in &order.lines {
        if line.quantity <= 0 {
            return Err(DomainError::invalid(
                "line.quantity",
                format!("line {} has invalid quantity {}", line.line_id, line.quantity),
            ));
        }
        let mut remaining = line.quantity;
        let sku_key = line.sku.to_string();
        let sku_avail = avail.get_mut(&sku_key);

        // Build candidate warehouse order: preferred first, then others by id.
        let mut candidates: Vec<String> = Vec::new();
        if let Some(wh_map) = sku_avail.as_ref() {
            if let Some(pref) = &line.preferred_warehouse {
                let pref_key = pref.to_string();
                if wh_map.contains_key(&pref_key) {
                    candidates.push(pref_key);
                }
            }
            let mut rest: Vec<String> = wh_map.keys().cloned().collect();
            rest.sort();
            for w in rest {
                if !candidates.iter().any(|c| c == &w) {
                    candidates.push(w);
                }
            }
        }

        if let Some(wh_map) = sku_avail {
            for wh_key in &candidates {
                if remaining <= 0 {
                    break;
                }
                let Some(stock) = wh_map.get_mut(wh_key) else { continue };
                if *stock <= 0 {
                    continue;
                }
                let take = (*stock).min(remaining);
                *stock -= take;
                remaining -= take;
                groups
                    .entry(wh_key.clone())
                    .or_default()
                    .push(SplitAllocation {
                        line_id: line.line_id.clone(),
                        sku: line.sku.clone(),
                        warehouse_id: WarehouseId::new(wh_key.clone()),
                        quantity: take,
                    });
            }
        }

        let allocated = line.quantity - remaining;
        if remaining > 0 {
            unallocated.push(UnallocatedLine {
                line_id: line.line_id.clone(),
                sku: line.sku.clone(),
                requested: line.quantity,
                allocated,
                unallocated: remaining,
            });
        }
    }

    let mut shipments: Vec<ShipmentGroup> = groups
        .into_iter()
        .map(|(wh, allocations)| ShipmentGroup {
            warehouse_id: WarehouseId::new(wh),
            allocations,
        })
        .collect();
    shipments.sort_by(|a, b| a.warehouse_id.cmp(&b.warehouse_id));

    Ok(SplitResult {
        shipments,
        unallocated,
    })
}

/// Build an availability map from a flat list of (sku, warehouse, qty) triples.
/// Later entries for the same (sku, warehouse) overwrite earlier ones.
pub fn availability_from_triples(triples: &[(Sku, WarehouseId, i64)]) -> AvailabilityMap {
    let mut map: AvailabilityMap = BTreeMap::new();
    for (sku, wh, qty) in triples {
        map.entry(sku.clone())
            .or_default()
            .insert(wh.clone(), *qty);
    }
    map
}

/// Summarize availability for a specific SKU across warehouses, sorted by warehouse id.
pub fn availability_for_sku<'a>(
    availability: &'a AvailabilityMap,
    sku: &Sku,
) -> Vec<(&'a WarehouseId, i64)> {
    let Some(wh_map) = availability.get(sku) else {
        return Vec::new();
    };
    wh_map.iter().map(|(w, q)| (w, *q)).collect()
}

/// Total available quantity for a SKU across all warehouses.
pub fn total_available(availability: &AvailabilityMap, sku: &Sku) -> i64 {
    availability
        .get(sku)
        .map(|m| m.values().copied().sum())
        .unwrap_or(0)
}