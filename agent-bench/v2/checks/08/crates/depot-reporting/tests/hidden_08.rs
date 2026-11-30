use depot_core::Timestamp;
use depot_reporting::buckets::{
    days_from_civil, group_by_bucket, Bucket, BucketGranularity, BucketRange,
};

fn ts(y: i32, m: u32, d: u32) -> Timestamp {
    Timestamp::from_millis(days_from_civil(y, m, d) * 86_400_000)
}

#[test]
fn iso_week_year_boundary_bucketing() {
    let cases = [
        (2026, 12, 31, "2026-W53"),
        (2027, 1, 1, "2026-W53"),
        (2027, 1, 3, "2026-W53"),
        (2021, 1, 1, "2020-W53"),
        (2021, 1, 3, "2020-W53"),
        (2019, 12, 31, "2020-W01"),
        (2024, 12, 30, "2025-W01"),
        (2024, 12, 31, "2025-W01"),
        (2025, 1, 1, "2025-W01"),
    ];

    for (y, m, d, expected_key) in cases {
        let bucket = Bucket::for_timestamp(ts(y, m, d), BucketGranularity::Week);
        assert_eq!(
            bucket.key(),
            expected_key,
            "date {y:04}-{m:02}-{d:02} should bucket to {expected_key}"
        );
    }
}

#[test]
fn iso_week_grouping_across_year_boundary() {
    #[derive(Clone)]
    struct Event {
        ts: Timestamp,
        id: &'static str,
    }

    let events = vec![
        Event { ts: ts(2026, 12, 31), id: "a" },
        Event { ts: ts(2027, 1, 1), id: "b" },
        Event { ts: ts(2027, 1, 3), id: "c" },
        Event { ts: ts(2027, 1, 4), id: "d" },
    ];

    let grouped = group_by_bucket(BucketGranularity::Week, events, |e| e.ts).unwrap();

    let w53 = Bucket::Week {
        iso_year: 2026,
        iso_week: 53,
    };
    let w01 = Bucket::Week {
        iso_year: 2027,
        iso_week: 1,
    };

    let ids_53: Vec<&str> = grouped
        .get(&w53)
        .unwrap_or(&vec![])
        .iter()
        .map(|e| e.id)
        .collect();
    let ids_01: Vec<&str> = grouped
        .get(&w01)
        .unwrap_or(&vec![])
        .iter()
        .map(|e| e.id)
        .collect();

    assert_eq!(ids_53, vec!["a", "b", "c"]);
    assert_eq!(ids_01, vec!["d"]);
}

#[test]
fn iso_week_range_crosses_year_boundary() {
    let start = Bucket::for_timestamp(ts(2026, 12, 28), BucketGranularity::Week);
    let end = Bucket::for_timestamp(ts(2027, 1, 5), BucketGranularity::Week);
    let range = BucketRange::new(start, end).unwrap();
    let keys: Vec<String> = range.buckets().into_iter().map(|b| b.key()).collect();
    assert_eq!(keys, vec!["2026-W53", "2027-W01"]);
}
