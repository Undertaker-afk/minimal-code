//! Pick-list generation.
//!
//! A [`PickList`] is a set of [`PickLine`]s grouped for a picker. Lines are
//! sorted by zone and then by full location code to provide a deterministic
//! walk order through the warehouse.

use crate::location::LocationCode;
use depot_core::{DomainError, DomainResult, Sku, Timestamp};
use std::collections::BTreeMap;
use std::fmt;

/// Unique pick list identifier.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PickListId(String);

impl PickListId {
    /// Creates a new pick list id.
    pub fn new(raw: impl Into<String>) -> Self {
        Self(raw.into())
    }

    /// Returns the raw string.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PickListId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Status of a pick line or pick list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickStatus {
    /// Not yet picked.
    Pending,
    /// Partially picked.
    Partial,
    /// Fully picked.
    Picked,
    /// Cancelled/short.
    Short,
}

impl PickStatus {
    /// Returns true if terminal for the line.
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Picked | Self::Short)
    }
}

impl fmt::Display for PickStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Pending => "pending",
            Self::Partial => "partial",
            Self::Picked => "picked",
            Self::Short => "short",
        };
        f.write_str(s)
    }
}

/// A single line on a pick list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickLine {
    /// Line sequence number (1-based, stable within list).
    pub seq: u32,
    /// SKU to pick.
    pub sku: Sku,
    /// Location to pick from.
    pub location: LocationCode,
    /// Requested quantity.
    pub requested: i64,
    /// Actually picked quantity.
    pub picked: i64,
    /// Line status.
    pub status: PickStatus,
    /// Optional lot id constraint.
    pub lot_id: Option<String>,
    /// Optional note (e.g. reservation id, order ref).
    pub reference: Option<String>,
}

impl PickLine {
    /// Creates a new pending pick line.
    pub fn new(
        seq: u32,
        sku: Sku,
        location: LocationCode,
        requested: i64,
        lot_id: Option<String>,
        reference: Option<String>,
    ) -> DomainResult<Self> {
        if seq == 0 {
            return Err(DomainError::invalid("seq", "must be >= 1"));
        }
        depot_core::validate::positive("requested", requested)?;
        Ok(Self {
            seq,
            sku,
            location,
            requested,
            picked: 0,
            status: PickStatus::Pending,
            lot_id,
            reference,
        })
    }

    /// Records a pick of `qty`. Updates status accordingly.
    pub fn pick(&mut self, qty: i64) -> DomainResult<()> {
        depot_core::validate::positive("qty", qty)?;
        if self.status.is_terminal() {
            return Err(DomainError::InvalidTransition {
                from: self.status.to_string(),
                to: "pick".to_owned(),
            });
        }
        let new_picked = self.picked + qty;
        if new_picked > self.requested {
            return Err(DomainError::invalid(
                "qty",
                format!(
                    "pick would exceed requested ({} + {} > {})",
                    self.picked, qty, self.requested
                ),
            ));
        }
        self.picked = new_picked;
        self.status = if self.picked == self.requested {
            PickStatus::Picked
        } else {
            PickStatus::Partial
        };
        Ok(())
    }

    /// Marks the line short (cannot fulfill remaining).
    pub fn mark_short(&mut self) -> DomainResult<()> {
        if self.status.is_terminal() {
            return Err(DomainError::InvalidTransition {
                from: self.status.to_string(),
                to: "short".to_owned(),
            });
        }
        self.status = PickStatus::Short;
        Ok(())
    }

    /// Remaining quantity to pick.
    pub fn remaining(&self) -> i64 {
        (self.requested - self.picked).max(0)
    }
}

/// A pick list grouping lines for a single picking run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickList {
    /// Unique pick list id.
    pub id: PickListId,
    /// When the list was created.
    pub created_at: Timestamp,
    /// Picker/assignee identifier.
    pub assignee: Option<String>,
    /// Lines in walk order.
    pub lines: Vec<PickLine>,
}

impl PickList {
    /// Creates a new pick list with the given lines. Lines are re-sequenced in walk order.
    pub fn new(
        id: impl Into<PickListId>,
        created_at: Timestamp,
        mut lines: Vec<PickLine>,
        assignee: Option<String>,
    ) -> DomainResult<Self> {
        // Sort by zone then full location string for deterministic walk order
        lines.sort_by(|a, b| {
            let za = a.location.zone().as_str();
            let zb = b.location.zone().as_str();
            za.cmp(zb)
                .then_with(|| a.location.to_string().cmp(&b.location.to_string()))
        });
        // Re-sequence
        for (i, line) in lines.iter_mut().enumerate() {
            line.seq = (i as u32) + 1;
        }
        Ok(Self {
            id: id.into(),
            created_at,
            assignee,
            lines,
        })
    }

    /// Returns the overall status of the pick list.
    pub fn status(&self) -> PickStatus {
        if self.lines.is_empty() {
            return PickStatus::Picked;
        }
        let all_terminal = self.lines.iter().all(|l| l.status.is_terminal());
        let any_picked = self.lines.iter().any(|l| l.picked > 0);
        let all_picked = self.lines.iter().all(|l| l.status == PickStatus::Picked);
        if all_picked {
            PickStatus::Picked
        } else if all_terminal {
            PickStatus::Short
        } else if any_picked {
            PickStatus::Partial
        } else {
            PickStatus::Pending
        }
    }

    /// Groups line indices by zone code for zone-pick batching.
    pub fn lines_by_zone(&self) -> BTreeMap<String, Vec<&PickLine>> {
        let mut map: BTreeMap<String, Vec<&PickLine>> = BTreeMap::new();
        for line in &self.lines {
            map.entry(line.location.zone().as_str().to_owned())
                .or_default()
                .push(line);
        }
        map
    }

    /// Returns a mutable line by seq number.
    pub fn line_mut(&mut self, seq: u32) -> Option<&mut PickLine> {
        self.lines.iter_mut().find(|l| l.seq == seq)
    }

    /// Total requested units.
    pub fn total_requested(&self) -> i64 {
        self.lines.iter().map(|l| l.requested).sum()
    }

    /// Total picked units.
    pub fn total_picked(&self) -> i64 {
        self.lines.iter().map(|l| l.picked).sum()
    }
}

/// Pick list generator/builder.
#[derive(Debug, Clone, Default)]
pub struct Picker {
    next_id: u64,
}

impl Picker {
    /// Creates a new picker.
    pub fn new() -> Self {
        Self::default()
    }

    /// Generates a pick list id.
    pub fn next_id(&mut self) -> PickListId {
        self.next_id += 1;
        PickListId::new(format!("PL-{:06}", self.next_id))
    }

    /// Builds a pick list from raw line specs. Each spec is
    /// (sku, location, qty, lot_id, reference).
    pub fn build_pick_list(
        &mut self,
        created_at: Timestamp,
        specs: Vec<(Sku, LocationCode, i64, Option<String>, Option<String>)>,
        assignee: Option<String>,
    ) -> DomainResult<PickList> {
        let id = self.next_id();
        let mut lines = Vec::with_capacity(specs.len());
        for (i, (sku, location, qty, lot_id, reference)) in specs.into_iter().enumerate() {
            let line = PickLine::new((i as u32) + 1, sku, location, qty, lot_id, reference)?;
            lines.push(line);
        }
        PickList::new(id, created_at, lines, assignee)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::location::LocationCode;
    use depot_core::Sku;

    fn loc(code: &str) -> LocationCode {
        LocationCode::parse(code).unwrap()
    }
    fn sku(s: &str) -> Sku {
        Sku::new(s)
    }
    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    #[test]
    fn pick_list_sorts_by_zone_then_location() {
        let mut picker = Picker::new();
        let pl = picker
            .build_pick_list(
                ts(1000),
                vec![
                    (sku("SKU-1"), loc("WH-1/B/01/R1/B1"), 2, None, None),
                    (sku("SKU-2"), loc("WH-1/A/02/R1/B1"), 1, None, None),
                    (sku("SKU-3"), loc("WH-1/A/01/R1/B1"), 3, None, None),
                ],
                Some("picker-1".to_owned()),
            )
            .unwrap();
        assert_eq!(pl.lines[0].location.as_str(), "WH-1/A/01/R1/B1");
        assert_eq!(pl.lines[1].location.as_str(), "WH-1/A/02/R1/B1");
        assert_eq!(pl.lines[2].location.as_str(), "WH-1/B/01/R1/B1");
        assert_eq!(pl.lines[0].seq, 1);
        assert_eq!(pl.lines[2].seq, 3);
    }

    #[test]
    fn pick_line_progress() {
        let mut line = PickLine::new(
            1,
            sku("SKU-1"),
            loc("WH-1/A/01/R1/B1"),
            5,
            None,
            None,
        )
        .unwrap();
        line.pick(2).unwrap();
        assert_eq!(line.status, PickStatus::Partial);
        assert_eq!(line.remaining(), 3);
        line.pick(3).unwrap();
        assert_eq!(line.status, PickStatus::Picked);
        assert_eq!(line.remaining(), 0);
    }

    #[test]
    fn group_by_zone() {
        let mut picker = Picker::new();
        let pl = picker
            .build_pick_list(
                ts(1000),
                vec![
                    (sku("SKU-1"), loc("WH-1/A/01/R1/B1"), 1, None, None),
                    (sku("SKU-2"), loc("WH-1/B/01/R1/B1"), 1, None, None),
                    (sku("SKU-3"), loc("WH-1/A/02/R1/B1"), 1, None, None),
                ],
                None,
            )
            .unwrap();
        let by_zone = pl.lines_by_zone();
        assert_eq!(by_zone.get("A").unwrap().len(), 2);
        assert_eq!(by_zone.get("B").unwrap().len(), 1);
    }

    #[test]
    fn pick_list_status_aggregate() {
        let mut picker = Picker::new();
        let mut pl = picker
            .build_pick_list(
                ts(1000),
                vec![
                    (sku("SKU-1"), loc("WH-1/A/01/R1/B1"), 2, None, None),
                    (sku("SKU-2"), loc("WH-1/A/01/R1/B2"), 2, None, None),
                ],
                None,
            )
            .unwrap();
        assert_eq!(pl.status(), PickStatus::Pending);
        pl.lines[0].pick(2).unwrap();
        assert_eq!(pl.status(), PickStatus::Partial);
        pl.lines[1].pick(2).unwrap();
        assert_eq!(pl.status(), PickStatus::Picked);
    }
}
