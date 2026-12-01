use depot_core::Timestamp;
use depot_scheduler::cron::CronExpr;

const MIN: i64 = 60_000;
// 2026-01-05T00:00:00Z (a Monday)
const BASE: i64 = 1_767_571_200_000;

#[test]
fn stepped_range_starts_at_range_start() {
    let e = CronExpr::parse("10-50/15 * * * *").unwrap();
    assert_eq!(e.minute().values(), &[10, 25, 40]);
    let e = CronExpr::parse("0 1-23/6 * * *").unwrap();
    assert_eq!(e.hour().values(), &[1, 7, 13, 19]);
    let e = CronExpr::parse("0 0 * * MON-FRI/2").unwrap();
    assert!(e.dow().matches(1) && e.dow().matches(3) && e.dow().matches(5));
    assert!(!e.dow().matches(2) && !e.dow().matches(4) && !e.dow().matches(0));
}

#[test]
fn single_value_with_step_runs_to_field_max() {
    let e = CronExpr::parse("5/20 * * * *").unwrap();
    assert_eq!(e.minute().values(), &[5, 25, 45]);
    let e = CronExpr::parse("0 3/8 * * *").unwrap();
    assert_eq!(e.hour().values(), &[3, 11, 19]);
    let e = CronExpr::parse("0 0 2/10 * *").unwrap();
    assert_eq!(e.dom().values(), &[2, 12, 22]);
}

#[test]
fn next_fire_uses_stepped_values() {
    let e = CronExpr::parse("10-50/15 * * * *").unwrap();
    let n = e.next_after(Timestamp::from_millis(BASE)).unwrap();
    assert_eq!(n.millis(), BASE + 10 * MIN);
    let n = e.next_after(n).unwrap();
    assert_eq!(n.millis(), BASE + 25 * MIN);
    let n = e.next_after(Timestamp::from_millis(BASE + 41 * MIN)).unwrap();
    assert_eq!(n.millis(), BASE + 70 * MIN);

    let e = CronExpr::parse("5/20 * * * *").unwrap();
    let n = e.next_after(Timestamp::from_millis(BASE + 30 * MIN)).unwrap();
    assert_eq!(n.millis(), BASE + 45 * MIN);
}

#[test]
fn plain_steps_and_lists_unchanged() {
    let e = CronExpr::parse("*/15 * * * *").unwrap();
    assert_eq!(e.minute().values(), &[0, 15, 30, 45]);
    let e = CronExpr::parse("1,2,30 * * * *").unwrap();
    assert_eq!(e.minute().values(), &[1, 2, 30]);
    let e = CronExpr::parse("7 * * * *").unwrap();
    assert_eq!(e.minute().values(), &[7]);
}
