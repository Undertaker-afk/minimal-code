use depot_core::{Sku, Timestamp};
use depot_inventory::cycle_count::{CountSession, CountSessionId, CountStatus, CycleCountLine, CycleCountService};
use depot_inventory::ledger::{MovementId, StockLedger};
use depot_inventory::location::LocationCode;

fn ts(ms: i64) -> Timestamp {
    Timestamp::from_millis(ms)
}
fn sku(s: &str) -> Sku {
    Sku::new(s)
}
fn loc(s: &str) -> LocationCode {
    LocationCode::parse(s).unwrap()
}

#[test]
fn cycle_count_variance_and_approval() {
    let mut svc = CycleCountService::new();
    let id = CountSessionId::new("CC-1");
    svc.create_session(id.clone(), "WH-1", ts(0)).unwrap();

    {
        let session = svc.get_mut(&id).unwrap();
        session
            .add_line(CycleCountLine::new(sku("SKU-1"), loc("WH-1/A/01/R1/B1"), 10).unwrap())
            .unwrap();
        session
            .add_line(CycleCountLine::new(sku("SKU-2"), loc("WH-1/A/01/R1/B2"), 5).unwrap())
            .unwrap();
        session
            .record_count(&sku("SKU-1"), &loc("WH-1/A/01/R1/B1"), 8)
            .unwrap();
        session
            .record_count(&sku("SKU-2"), &loc("WH-1/A/01/R1/B2"), 5)
            .unwrap();
        session.submit(ts(1000)).unwrap();
        assert_eq!(session.status(), CountStatus::Submitted);
        let vars = session.variances();
        let v1 = vars
            .iter()
            .find(|(s, _, _)| s.as_str() == "SKU-1")
            .unwrap()
            .2;
        assert_eq!(v1.delta, -2);
    }

    let mut ledger = StockLedger::new();
    ledger
        .record_receipt(
            MovementId::new("r1"),
            sku("SKU-1"),
            loc("WH-1/A/01/R1/B1"),
            10,
            "PO",
            ts(0),
        )
        .unwrap();
    ledger
        .record_receipt(
            MovementId::new("r2"),
            sku("SKU-2"),
            loc("WH-1/A/01/R1/B2"),
            5,
            "PO",
            ts(0),
        )
        .unwrap();

    let movements = svc
        .approve_and_apply(&id, "auditor", ts(2000), &mut ledger)
        .unwrap();
    // only SKU-1 had variance
    assert_eq!(movements.len(), 1);
    assert_eq!(ledger.on_hand(&sku("SKU-1"), &loc("WH-1/A/01/R1/B1")), 8);
    assert_eq!(ledger.on_hand(&sku("SKU-2"), &loc("WH-1/A/01/R1/B2")), 5);

    let session = svc.get(&id).unwrap();
    assert_eq!(session.status(), CountStatus::Approved);
}

#[test]
fn cycle_count_submit_requires_all_counted() {
    let mut session = CountSession::new(CountSessionId::new("CC-2"), "WH-1", ts(0)).unwrap();
    session
        .add_line(CycleCountLine::new(sku("SKU-1"), loc("WH-1/A/01/R1/B1"), 1).unwrap())
        .unwrap();
    let err = session.submit(ts(1)).unwrap_err();
    let msg = format!("{:?}", err);
    assert!(!msg.is_empty());
}
