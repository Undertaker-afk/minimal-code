use depot_core::{Currency, Money, Timestamp};
use depot_reporting::buckets::{
    bucket_counts, civil_from_days, days_from_civil, group_by_bucket, iso_week_from_day_index,
    Bucket, BucketGranularity, BucketRange, BucketSeries,
};
use depot_reporting::classification::{
    abc_xyz_matrix, classify_abc, classify_abc_xyz, classify_xyz, AbcClass, AbcItem, AbcThresholds,
    XyzClass, XyzItem, XyzThresholds,
};
use depot_reporting::cohort::{
    build_cohort_retention, build_cohort_retention_in_range, CohortAcquisition, CohortActivity,
    CohortPeriod,
};
use depot_reporting::forecast::{
    double_exponential_smoothing, double_exponential_smoothing_horizon, mae, mape, rmse,
    simple_moving_average, single_exponential_smoothing, weighted_moving_average,
};
use depot_reporting::metrics::{Counter, Gauge, Histogram, Percentiles};
use depot_reporting::report::{parse_report_format, ReportFormat, ReportService};
use depot_reporting::sales::{aggregate_sales, aggregate_sales_auto, SalesInput};
use depot_reporting::table::{format_f64, format_i64, Column, Table, TableCell, TableFormat};
use depot_reporting::topn::{rank_desc, top_n_safe, TiePolicy, TopN};

fn ts_day(day: i64) -> Timestamp {
    Timestamp::from_millis(day * 86_400_000)
}

#[test]
fn bucket_day_week_month_and_range() {
    let day = Bucket::for_timestamp(ts_day(0), BucketGranularity::Day);
    assert_eq!(day.key(), "1970-01-01");
    assert_eq!(day.next().key(), "1970-01-02");

    let week = Bucket::for_timestamp(ts_day(0), BucketGranularity::Week);
    assert_eq!(week.granularity(), BucketGranularity::Week);
    assert!(week.key().contains("-W"));

    let month = Bucket::for_timestamp(ts_day(0), BucketGranularity::Month);
    assert_eq!(month.key(), "1970-01");

    let range = BucketRange::new(
        Bucket::Day { day_index: 0 },
        Bucket::Day { day_index: 2 },
    )
    .unwrap();
    assert_eq!(range.len(), 3);
    assert_eq!(range.buckets().len(), 3);
}

#[test]
fn bucket_gap_fill_and_grouping() {
    let mut series: BucketSeries<i64> = BucketSeries::new(BucketGranularity::Day);
    series.insert(Bucket::Day { day_index: 0 }, 5).unwrap();
    series.insert(Bucket::Day { day_index: 2 }, 7).unwrap();
    let range = BucketRange::new(Bucket::Day { day_index: 0 }, Bucket::Day { day_index: 2 }).unwrap();
    let filled = series.fill_gaps(range, 0).unwrap();
    assert_eq!(filled, vec![
        (Bucket::Day { day_index: 0 }, 5),
        (Bucket::Day { day_index: 1 }, 0),
        (Bucket::Day { day_index: 2 }, 7),
    ]);

    #[derive(Clone)]
    struct E {
        ts: Timestamp,
    }
    let events = vec![E { ts: ts_day(0) }, E { ts: ts_day(0) }, E { ts: ts_day(1) }];
    let grouped = group_by_bucket(BucketGranularity::Day, events, |e| e.ts).unwrap();
    assert_eq!(grouped.get(&Bucket::Day { day_index: 0 }).unwrap().len(), 2);

    let counts = bucket_counts(
        BucketGranularity::Day,
        vec![ts_day(0), ts_day(2)],
        |t| *t,
        range,
    )
    .unwrap();
    assert_eq!(counts[1].1, 0);
    assert_eq!(counts[2].1, 1);
}

#[test]
fn civil_and_iso_helpers() {
    assert_eq!(days_from_civil(1970, 1, 1), 0);
    assert_eq!(civil_from_days(0), (1970, 1, 1));
    let (y, w) = iso_week_from_day_index(days_from_civil(2020, 12, 31));
    assert_eq!((y, w), (2020, 53));
    assert_eq!(BucketGranularity::parse("month").unwrap(), BucketGranularity::Month);
}

#[test]
fn metrics_counter_gauge_histogram_percentiles() {
    let mut counter = Counter::new("requests");
    counter.inc();
    counter.add(4);
    assert_eq!(counter.value(), 5);
    assert!(counter.add_checked(-1).is_err());

    let mut gauge = Gauge::with_value("queue", 10);
    gauge.add(2);
    gauge.sub(5);
    assert_eq!(gauge.value(), 7);
    gauge.set(3);
    assert_eq!(gauge.value(), 3);

    let mut hist = Histogram::new("latency", vec![10, 20, 50]).unwrap();
    for v in [1, 2, 3, 4, 5, 6, 7, 8, 9, 10] {
        hist.observe(v);
    }
    let p = hist.percentiles().unwrap();
    assert_eq!(p, Percentiles { p50: 5, p90: 9, p99: 10 });
    let snap = hist.snapshot();
    assert_eq!(snap.count, 10);
    assert_eq!(snap.min, Some(1));
    assert_eq!(snap.max, Some(10));
    assert!(snap.mean().unwrap() > 5.0);
    assert_eq!(hist.percentile(101).unwrap_err().code(), "invalid");
}

#[test]
fn sales_kpi_aggregation_and_rates() {
    let inputs = vec![
        SalesInput::sale(ts_day(0), Money::eur(10_00), 2),
        SalesInput::sale(ts_day(0), Money::eur(20_00), 1).with_returned(true),
        SalesInput::opportunity(ts_day(1), Currency::Eur),
        SalesInput::sale(ts_day(2), Money::eur(5_00), 1),
    ];
    let range = BucketRange::covering(ts_day(0), ts_day(2), BucketGranularity::Day).unwrap();
    let report = aggregate_sales(&inputs, BucketGranularity::Day, range, Currency::Eur).unwrap();
    assert_eq!(report.buckets.len(), 3);
    let b0 = &report.buckets[0];
    assert_eq!(b0.revenue, Money::eur(30_00));
    assert_eq!(b0.orders, 2);
    assert_eq!(b0.units, 3);
    assert_eq!(b0.returns, 1);
    assert_eq!(b0.aov(), Money::eur(15_00));
    assert!(b0.return_rate_pct() > 49.0);

    let totals = report.totals().unwrap();
    assert_eq!(totals.revenue, Money::eur(35_00));
    assert_eq!(totals.orders, 3);

    let auto = aggregate_sales_auto(&inputs, BucketGranularity::Day, Currency::Eur).unwrap();
    assert_eq!(auto.buckets.len(), 3);

    let mismatch = vec![SalesInput::sale(ts_day(0), Money::new(100, Currency::Usd), 1)];
    let err = aggregate_sales(
        &mismatch,
        BucketGranularity::Day,
        BucketRange::new(Bucket::Day { day_index: 0 }, Bucket::Day { day_index: 0 }).unwrap(),
        Currency::Eur,
    )
    .unwrap_err();
    assert_eq!(err.code(), "currency_mismatch");
}

#[test]
fn abc_xyz_classification_and_matrix() {
    let abc_items = vec![
        AbcItem::new("sku-a", 70.0).unwrap(),
        AbcItem::new("sku-b", 20.0).unwrap(),
        AbcItem::new("sku-c", 10.0).unwrap(),
    ];
    let abc = classify_abc(&abc_items, AbcThresholds::default()).unwrap();
    assert_eq!(abc[0].class, AbcClass::A);
    assert_eq!(abc[1].class, AbcClass::B);
    assert_eq!(abc[2].class, AbcClass::C);

    let xyz_items = vec![
        XyzItem::new("sku-a", vec![10.0, 10.0, 10.0]).unwrap(),
        XyzItem::new("sku-b", vec![10.0, 12.0, 8.0, 11.0]).unwrap(),
        XyzItem::new("sku-c", vec![0.0, 20.0, 0.0, 30.0]).unwrap(),
    ];
    let xyz = classify_xyz(&xyz_items, XyzThresholds::default()).unwrap();
    let x = xyz.iter().find(|r| r.key == "sku-a").unwrap();
    let z = xyz.iter().find(|r| r.key == "sku-c").unwrap();
    assert_eq!(x.class, XyzClass::X);
    assert_eq!(z.class, XyzClass::Z);

    let combined = classify_abc_xyz(
        &abc_items,
        AbcThresholds::default(),
        &xyz_items,
        XyzThresholds::default(),
    )
    .unwrap();
    let matrix = abc_xyz_matrix(&combined);
    assert_eq!(matrix.get("AX").copied().unwrap_or(0), 1);
    assert_eq!(matrix.get("CZ").copied().unwrap_or(0), 1);
}

#[test]
fn forecast_methods_and_errors() {
    let series = vec![10.0, 12.0, 13.0, 12.0, 15.0, 16.0];
    let sma = simple_moving_average(&series, 3).unwrap();
    assert_eq!(sma.fitted_count(), 4);
    assert!(sma.next > 0.0);

    let wma = weighted_moving_average(&series, &[1.0, 2.0, 3.0]).unwrap();
    assert!(wma.next > 0.0);

    let ses = single_exponential_smoothing(&series, 0.5).unwrap();
    assert_eq!(ses.fitted[0], None);
    assert!(ses.next > 0.0);

    let des = double_exponential_smoothing(&series, 0.6, 0.4).unwrap();
    assert_eq!(des.fitted.len(), series.len());
    let horizon = double_exponential_smoothing_horizon(&series, 0.6, 0.4, 3).unwrap();
    assert_eq!(horizon.len(), 3);

    let m = mape(&[100.0, 200.0], &[110.0, 190.0]).unwrap();
    assert!((m - 7.5).abs() < 1e-9);
    assert!(mae(&[1.0, 2.0], &[2.0, 1.0]).unwrap() - 1.0 < 1e-9);
    assert!(rmse(&[1.0, 2.0], &[1.0, 2.0]).unwrap() < 1e-9);

    assert!(simple_moving_average(&[], 2).is_err());
    assert!(weighted_moving_average(&series, &[]).is_err());
    assert!(single_exponential_smoothing(&series, 0.0).is_err());
    assert!(mape(&[0.0, 0.0], &[1.0, 2.0]).is_err());
}

#[test]
fn cohort_retention_table_and_range() {
    let acq = vec![
        CohortAcquisition::new("u1", ts_day(0)).unwrap(),
        CohortAcquisition::new("u2", ts_day(0)).unwrap(),
        CohortAcquisition::new("u3", ts_day(1)).unwrap(),
    ];
    let act = vec![
        CohortActivity::new("u1", ts_day(0)).unwrap(),
        CohortActivity::new("u1", ts_day(1)).unwrap(),
        CohortActivity::new("u2", ts_day(0)).unwrap(),
        CohortActivity::new("u3", ts_day(1)).unwrap(),
        CohortActivity::new("u3", ts_day(2)).unwrap(),
    ];
    let table = build_cohort_retention(&acq, &act, CohortPeriod::Day, 2).unwrap();
    assert_eq!(table.cohort_count(), 2);
    let row0 = table.row(&Bucket::Day { day_index: 0 }).unwrap();
    assert_eq!(row0.cohort_size, 2);
    assert_eq!(row0.cell(0).unwrap().active_subjects, 2);
    assert_eq!(row0.cell(1).unwrap().active_subjects, 1);
    assert!(table.average_retention(0).unwrap() > 0.99);

    let range = BucketRange::new(Bucket::Day { day_index: 0 }, Bucket::Day { day_index: 2 }).unwrap();
    let ranged = build_cohort_retention_in_range(&acq, &act, CohortPeriod::Day, range, 1).unwrap();
    assert_eq!(ranged.rows.len(), 3); // includes empty day 2 cohort
}

#[test]
fn topn_ranking_and_tie_policies() {
    #[derive(Clone)]
    struct Item {
        key: String,
        score: f64,
    }
    let items = vec![
        Item { key: "b".into(), score: 10.0 },
        Item { key: "a".into(), score: 10.0 },
        Item { key: "c".into(), score: 5.0 },
        Item { key: "d".into(), score: 5.0 },
    ];

    let ranked = rank_desc(items.clone(), |i| i.key.clone(), |i| i.score).unwrap();
    assert_eq!(ranked[0].key, "a");
    assert_eq!(ranked[0].rank, 1);
    assert_eq!(ranked[2].rank, 3);
    assert_eq!(ranked[2].dense_rank, 2);

    let strict = top_n_safe(items.clone(), |i| i.key.clone(), |i| i.score, TopN::strict(3)).unwrap();
    assert_eq!(strict.len(), 3);
    assert_eq!(strict[2].key, "c");

    let include = top_n_safe(
        items.clone(),
        |i| i.key.clone(),
        |i| i.score,
        TopN::include_ties(3),
    )
    .unwrap();
    assert_eq!(include.len(), 4);

    let drop = top_n_safe(items, |i| i.key.clone(), |i| i.score, TopN::drop_ties(3)).unwrap();
    assert_eq!(drop.len(), 2);
}

#[test]
fn table_formatting_and_rendering() {
    assert_eq!(format_i64(1234567), "1,234,567");
    assert_eq!(format_f64(1234.5, 2), "1,234.50");

    let mut table = Table::new(vec![
        Column::left("Name"),
        Column::right("Value"),
        Column::right("Pct"),
    ])
    .unwrap();
    table
        .push_row(vec![
            TableCell::text("alpha"),
            TableCell::Int(12345),
            TableCell::Percent { value: 12.345, decimals: 2 },
        ])
        .unwrap();
    table
        .push_footer(vec![
            TableCell::text("TOTAL"),
            TableCell::Int(12345),
            TableCell::Percent { value: 12.345, decimals: 2 },
        ])
        .unwrap();

    let plain = table.render(TableFormat::Plain);
    let md = table.render(TableFormat::Markdown);
    assert!(plain.contains("12,345"));
    assert!(plain.contains("12.35%"));
    assert!(md.contains("| Name"));
    assert!(md.contains("TOTAL"));
}

#[test]
fn report_service_named_reports() {
    let svc = ReportService::new();
    let inputs = vec![
        SalesInput::sale(ts_day(0), Money::eur(10_00), 1),
        SalesInput::sale(ts_day(1), Money::eur(20_00), 2),
    ];
    let range = BucketRange::covering(ts_day(0), ts_day(1), BucketGranularity::Day).unwrap();
    let sales = svc
        .sales_kpi_report(&inputs, BucketGranularity::Day, range, Currency::Eur, ReportFormat::Markdown)
        .unwrap();
    assert_eq!(sales.name, "sales-kpi");
    assert!(sales.body.contains("TOTAL"));
    assert!(sales.render().contains("# Sales KPI Report"));

    let abc = svc
        .abc_report(
            &[AbcItem::new("a", 80.0).unwrap(), AbcItem::new("b", 20.0).unwrap()],
            AbcThresholds::default(),
            ReportFormat::Plain,
        )
        .unwrap();
    assert_eq!(abc.name, "abc-classification");

    let xyz = svc
        .xyz_report(
            &[XyzItem::new("a", vec![1.0, 1.0, 1.0]).unwrap()],
            XyzThresholds::default(),
            ReportFormat::Markdown,
        )
        .unwrap();
    assert!(xyz.body.contains("Class"));

    let cohort = svc
        .cohort_retention_report(
            &[CohortAcquisition::new("u1", ts_day(0)).unwrap()],
            &[CohortActivity::new("u1", ts_day(0)).unwrap()],
            CohortPeriod::Day,
            1,
            ReportFormat::Markdown,
        )
        .unwrap();
    assert_eq!(cohort.name, "cohort-retention");

    let forecast = svc
        .forecast_report(
            "demand",
            &[10.0, 11.0, 12.0, 13.0, 14.0],
            3,
            &[1.0, 2.0, 3.0],
            0.5,
            0.5,
            0.4,
            ReportFormat::Markdown,
        )
        .unwrap();
    assert!(forecast.body.contains("SMA"));
    assert!(forecast.body.contains("Fitted Series"));

    let top = svc
        .top_n_report(
            "Top Products",
            vec![("a", 10.0f64), ("b", 20.0f64), ("c", 15.0f64)],
            |i| i.0.to_string(),
            |i| i.1,
            TopN { n: 2, tie_policy: TiePolicy::Strict },
            ReportFormat::Plain,
        )
        .unwrap();
    assert_eq!(top.name, "top-products");
    assert!(top.body.contains("b"));

    assert_eq!(parse_report_format("markdown").unwrap(), ReportFormat::Markdown);
}
