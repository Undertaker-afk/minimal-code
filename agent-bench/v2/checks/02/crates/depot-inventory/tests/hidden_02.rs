use depot_core::{DomainError, Sku, Timestamp};
use depot_inventory::{InventoryService, LocationCode};
use std::sync::{Arc, Barrier};
use std::thread;

fn ts(ms: i64) -> Timestamp {
    Timestamp::from_millis(ms)
}

fn run_round(stock: i64, threads: usize, attempts: usize, qty: i64) -> (i64, i64, i64) {
    let svc = InventoryService::shared();
    let sku = Sku::new("SKU-RACE");
    let loc = LocationCode::parse("WH-1/A/01/R1/B1").unwrap();
    svc.receive(sku.clone(), loc.clone(), stock, "PO-1", ts(1_000), None).unwrap();
    let barrier = Arc::new(Barrier::new(threads));
    let handles: Vec<_> = (0..threads)
        .map(|t| {
            let svc = Arc::clone(&svc);
            let (sku, loc, barrier) = (sku.clone(), loc.clone(), Arc::clone(&barrier));
            thread::spawn(move || {
                barrier.wait();
                let mut ok = 0i64;
                for i in 0..attempts {
                    match svc.reserve(format!("ORD-{t}-{i}"), sku.clone(), loc.clone(), qty, ts(900_000), ts(2_000)) {
                        Ok(_) => ok += qty,
                        Err(DomainError::InsufficientStock { .. }) => {}
                        Err(e) => panic!("unexpected error: {e:?}"),
                    }
                }
                ok
            })
        })
        .collect();
    let reserved: i64 = handles.into_iter().map(|h| h.join().unwrap()).sum();
    (reserved, svc.available(&sku, &loc, ts(3_000)), svc.on_hand(&sku, &loc))
}

#[test]
fn concurrent_reservations_never_oversell() {
    for round in 0..40 {
        let (reserved, available, on_hand) = run_round(200, 8, 60, 1);
        assert_eq!(on_hand, 200);
        assert!(reserved <= 200, "round {round}: reserved {reserved} of 200 units");
        assert!(available >= 0, "round {round}: available went negative: {available}");
        assert_eq!(reserved + available, 200, "round {round}");
        assert_eq!(reserved, 200, "round {round}: all stock should be reservable");
    }
}

#[test]
fn concurrent_multi_unit_reservations_never_oversell() {
    for round in 0..40 {
        let (reserved, available, _) = run_round(97, 8, 20, 3);
        assert!(reserved <= 97, "round {round}: reserved {reserved} of 97 units");
        assert!(available >= 0 && available < 3, "round {round}: available {available}");
        assert_eq!(reserved + available, 97);
    }
}
