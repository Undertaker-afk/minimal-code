use crate::ledger::{Movement, MovementId, StockLedger};
use crate::location::LocationCode;
use depot_core::{DomainError, DomainResult, Sku, Timestamp};
use std::collections::BTreeMap;
use std::fmt;

/// Identifier for a count session.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CountSessionId(String);

impl CountSessionId {
    pub fn new(raw: impl Into<String>) -> Self {
        Self(raw.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CountSessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Status of a count session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CountStatus {
    Draft,
    Submitted,
    Approved,
    Rejected,
}

impl CountStatus {
    pub fn can_edit(self) -> bool {
        matches!(self, CountStatus::Draft)
    }

    pub fn can_submit(self) -> bool {
        matches!(self, CountStatus::Draft)
    }

    pub fn can_approve(self) -> bool {
        matches!(self, CountStatus::Submitted)
    }

    pub fn can_reject(self) -> bool {
        matches!(self, CountStatus::Submitted)
    }
}

impl fmt::Display for CountStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CountStatus::Draft => write!(f, "Draft"),
            CountStatus::Submitted => write!(f, "Submitted"),
            CountStatus::Approved => write!(f, "Approved"),
            CountStatus::Rejected => write!(f, "Rejected"),
        }
    }
}

/// A count session status; re-exported as `CountSessionStatus`.
pub type CountSessionStatus = CountStatus;

/// Variance between expected and counted quantities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Variance {
    pub expected: i64,
    pub counted: i64,
    pub delta: i64,
}

impl Variance {
    pub fn new(expected: i64, counted: i64) -> Self {
        Self {
            expected,
            counted,
            delta: counted - expected,
        }
    }

    pub fn is_zero(&self) -> bool {
        self.delta == 0
    }
}

/// A count variance; re-exported as `CountVariance`.
pub type CountVariance = Variance;

/// A single line in a count session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleCountLine {
    pub sku: Sku,
    pub location: LocationCode,
    pub expected: i64,
    pub counted: Option<i64>,
}

impl CycleCountLine {
    pub fn new(sku: Sku, location: LocationCode, expected: i64) -> DomainResult<Self> {
        if expected < 0 {
            return Err(DomainError::invalid("expected", "must not be negative"));
        }
        Ok(Self {
            sku,
            location,
            expected,
            counted: None,
        })
    }

    pub fn record_count(&mut self, counted: i64) -> DomainResult<()> {
        if counted < 0 {
            return Err(DomainError::invalid("counted", "must not be negative"));
        }
        self.counted = Some(counted);
        Ok(())
    }

    pub fn clear_count(&mut self) {
        self.counted = None;
    }

    pub fn variance(&self) -> Option<Variance> {
        self.counted.map(|c| Variance::new(self.expected, c))
    }

    pub fn is_counted(&self) -> bool {
        self.counted.is_some()
    }
}

/// A line item in a count session; re-exported as `CountLine`.
pub type CountLine = CycleCountLine;

/// A cycle count session grouping multiple lines.
#[derive(Debug, Clone)]
pub struct CountSession {
    id: CountSessionId,
    warehouse_code: String,
    created_at: Timestamp,
    status: CountStatus,
    lines: Vec<CycleCountLine>,
    submitted_at: Option<Timestamp>,
    approved_at: Option<Timestamp>,
    rejected_at: Option<Timestamp>,
    approved_by: Option<String>,
    rejected_by: Option<String>,
    rejection_reason: Option<String>,
}

impl CountSession {
    pub fn new(
        id: CountSessionId,
        warehouse_code: impl Into<String>,
        created_at: Timestamp,
    ) -> DomainResult<Self> {
        let warehouse_code = warehouse_code.into();
        if warehouse_code.trim().is_empty() {
            return Err(DomainError::invalid("warehouse_code", "must not be empty"));
        }
        Ok(Self {
            id,
            warehouse_code,
            created_at,
            status: CountStatus::Draft,
            lines: Vec::new(),
            submitted_at: None,
            approved_at: None,
            rejected_at: None,
            approved_by: None,
            rejected_by: None,
            rejection_reason: None,
        })
    }

    pub fn id(&self) -> &CountSessionId {
        &self.id
    }

    pub fn warehouse_code(&self) -> &str {
        &self.warehouse_code
    }

    pub fn created_at(&self) -> Timestamp {
        self.created_at
    }

    pub fn status(&self) -> CountStatus {
        self.status
    }

    pub fn lines(&self) -> &[CycleCountLine] {
        &self.lines
    }

    pub fn lines_mut(&mut self) -> DomainResult<&mut [CycleCountLine]> {
        if !self.status.can_edit() {
            return Err(DomainError::InvalidTransition {
                from: self.status.to_string(),
                to: "edit_lines".to_owned(),
            });
        }
        Ok(&mut self.lines)
    }

    pub fn add_line(&mut self, line: CycleCountLine) -> DomainResult<()> {
        if !self.status.can_edit() {
            return Err(DomainError::InvalidTransition {
                from: self.status.to_string(),
                to: "add_line".to_owned(),
            });
        }
        for existing in &self.lines {
            if existing.sku == line.sku && existing.location == line.location {
                return Err(DomainError::Conflict(format!(
                    "line already exists for {} @ {}",
                    line.sku, line.location
                )));
            }
        }
        self.lines.push(line);
        Ok(())
    }

    pub fn remove_line(&mut self, sku: &Sku, location: &LocationCode) -> DomainResult<()> {
        if !self.status.can_edit() {
            return Err(DomainError::InvalidTransition {
                from: self.status.to_string(),
                to: "remove_line".to_owned(),
            });
        }
        let before = self.lines.len();
        self.lines.retain(|l| &l.sku != sku || &l.location != location);
        if self.lines.len() == before {
            return Err(DomainError::not_found("line", format!("{sku}@{location}")));
        }
        Ok(())
    }

    pub fn record_count(
        &mut self,
        sku: &Sku,
        location: &LocationCode,
        counted: i64,
    ) -> DomainResult<()> {
        if !self.status.can_edit() {
            return Err(DomainError::InvalidTransition {
                from: self.status.to_string(),
                to: "record_count".to_owned(),
            });
        }
        let line = self
            .lines
            .iter_mut()
            .find(|l| &l.sku == sku && &l.location == location)
            .ok_or_else(|| DomainError::not_found("line", format!("{sku}@{location}")))?;
        line.record_count(counted)
    }

    pub fn submit(&mut self, at: Timestamp) -> DomainResult<()> {
        if !self.status.can_submit() {
            return Err(DomainError::InvalidTransition {
                from: self.status.to_string(),
                to: "submit".to_owned(),
            });
        }
        if self.lines.is_empty() {
            return Err(DomainError::invalid("lines", "session has no lines"));
        }
        for line in &self.lines {
            if line.counted.is_none() {
                return Err(DomainError::invalid(
                    "counted",
                    format!("uncounted line for {} @ {}", line.sku, line.location),
                ));
            }
        }
        self.status = CountStatus::Submitted;
        self.submitted_at = Some(at);
        Ok(())
    }

    pub fn approve(&mut self, at: Timestamp, approved_by: impl Into<String>) -> DomainResult<()> {
        if !self.status.can_approve() {
            return Err(DomainError::InvalidTransition {
                from: self.status.to_string(),
                to: "approve".to_owned(),
            });
        }
        self.status = CountStatus::Approved;
        self.approved_at = Some(at);
        self.approved_by = Some(approved_by.into());
        Ok(())
    }

    pub fn reject(
        &mut self,
        at: Timestamp,
        rejected_by: impl Into<String>,
        reason: impl Into<String>,
    ) -> DomainResult<()> {
        if !self.status.can_reject() {
            return Err(DomainError::InvalidTransition {
                from: self.status.to_string(),
                to: "reject".to_owned(),
            });
        }
        self.status = CountStatus::Rejected;
        self.rejected_at = Some(at);
        self.rejected_by = Some(rejected_by.into());
        self.rejection_reason = Some(reason.into());
        Ok(())
    }

    pub fn variances(&self) -> Vec<(Sku, LocationCode, Variance)> {
        self.lines
            .iter()
            .filter_map(|l| {
                l.variance()
                    .map(|v| (l.sku.clone(), l.location.clone(), v))
            })
            .collect()
    }
}

/// Service coordinating cycle count sessions.
#[derive(Debug, Clone, Default)]
pub struct CycleCountService {
    sessions: BTreeMap<String, CountSession>,
    next_adjustment_seq: u64,
}

impl CycleCountService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn create_session(
        &mut self,
        id: CountSessionId,
        warehouse_code: impl Into<String>,
        created_at: Timestamp,
    ) -> DomainResult<&CountSession> {
        let key = id.as_str().to_owned();
        if self.sessions.contains_key(&key) {
            return Err(DomainError::Conflict(format!(
                "count session {} already exists",
                key
            )));
        }
        let session = CountSession::new(id, warehouse_code, created_at)?;
        self.sessions.insert(key.clone(), session);
        Ok(self.sessions.get(&key).unwrap())
    }

    pub fn get(&self, id: &CountSessionId) -> Option<&CountSession> {
        self.sessions.get(id.as_str())
    }

    pub fn get_mut(&mut self, id: &CountSessionId) -> Option<&mut CountSession> {
        self.sessions.get_mut(id.as_str())
    }

    pub fn approve_and_apply(
        &mut self,
        session_id: &CountSessionId,
        approved_by: impl Into<String>,
        at: Timestamp,
        ledger: &mut StockLedger,
    ) -> DomainResult<Vec<MovementId>> {
        let session = self
            .sessions
            .get_mut(session_id.as_str())
            .ok_or_else(|| DomainError::not_found("count_session", session_id.to_string()))?;

        let variances: Vec<(Sku, LocationCode, Variance)> = session.variances();
        let session_ref = session_id.as_str().to_owned();

        session.approve(at, approved_by)?;

        let mut movement_ids = Vec::new();
        for (sku, location, variance) in variances {
            if variance.is_zero() {
                continue;
            }
            self.next_adjustment_seq += 1;
            let mid = MovementId::new(format!("CC-{}-{}", session_ref, self.next_adjustment_seq));
            let reason = format!(
                "cycle count {} variance {} (expected {}, counted {})",
                session_ref, variance.delta, variance.expected, variance.counted
            );
            let movement = Movement::adjustment(mid.clone(), sku, location, variance.delta, reason, at)?
                .with_note(format!("count-session:{session_ref}"));
            ledger.append(movement)?;
            movement_ids.push(mid);
        }

        Ok(movement_ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::StockLedger;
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
    fn session_lifecycle_and_variance() {
        let mut session = CountSession::new(CountSessionId::new("S1"), "WH-1/A", ts(1000)).unwrap();
        session
            .add_line(CycleCountLine::new(sku("SKU-1"), loc("WH-1/A/01/R1/B1"), 10).unwrap())
            .unwrap();
        session
            .add_line(CycleCountLine::new(sku("SKU-2"), loc("WH-1/A/01/R1/B2"), 5).unwrap())
            .unwrap();
        assert_eq!(session.status(), CountStatus::Draft);

        session.record_count(&sku("SKU-1"), &loc("WH-1/A/01/R1/B1"), 8).unwrap();
        session.record_count(&sku("SKU-2"), &loc("WH-1/A/01/R1/B2"), 5).unwrap();

        session.submit(ts(2000)).unwrap();
        assert_eq!(session.status(), CountStatus::Submitted);

        let vars = session.variances();
        assert!(vars.iter().any(|(s, _, v)| s.as_str() == "SKU-1" && v.delta == -2));
        assert!(vars.iter().any(|(s, _, v)| s.as_str() == "SKU-2" && v.delta == 0));
    }

    #[test]
    fn cannot_submit_with_uncounted() {
        let mut session = CountSession::new(CountSessionId::new("S2"), "WH-1", ts(0)).unwrap();
        session
            .add_line(CycleCountLine::new(sku("SKU-1"), loc("WH-1/A/01/R1/B1"), 1).unwrap())
            .unwrap();
        let err = session.submit(ts(1)).unwrap_err();
        assert!(matches!(err, DomainError::Invalid { .. }));
    }

    #[test]
    fn approve_applies_adjustments_to_ledger() {
        let mut svc = CycleCountService::new();
        let id = CountSessionId::new("S3");
        svc.create_session(id.clone(), "WH-1", ts(0)).unwrap();
        {
            let session = svc.get_mut(&id).unwrap();
            session
                .add_line(CycleCountLine::new(sku("SKU-1"), loc("WH-1/A/01/R1/B1"), 10).unwrap())
                .unwrap();
            session.record_count(&sku("SKU-1"), &loc("WH-1/A/01/R1/B1"), 7).unwrap();
            session.submit(ts(1)).unwrap();
        }
        let mut ledger = StockLedger::new();
        ledger
            .record_receipt(MovementId::new("r1"), sku("SKU-1"), loc("WH-1/A/01/R1/B1"), 10, "PO", ts(0))
            .unwrap();
        let moves = svc
            .approve_and_apply(&id, "auditor", ts(2), &mut ledger)
            .unwrap();
        assert_eq!(moves.len(), 1);
        assert_eq!(ledger.on_hand(&sku("SKU-1"), &loc("WH-1/A/01/R1/B1")), 7);
    }
}