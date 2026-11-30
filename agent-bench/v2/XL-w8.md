# Worker w8 — crate `depot-reporting`

Your crate: `target/crates/depot-reporting/` (currently a stub lib.rs). You own it completely; write nothing else.

## Scope
Analytics & reporting. Modules: time buckets (day/week ISO/month bucketing of Timestamps, gap filling), metrics (counter/gauge/histogram with fixed bucket boundaries, percentiles p50/p90/p99 from sorted samples), sales KPIs from plain input structs (revenue, AOV, units, conversion, return rate) per bucket, ABC/XYZ inventory classification (Pareto cumulative share, coefficient of variation), demand forecasting (simple/weighted moving average, single and double exponential smoothing with integer-scaled or f64 math for non-money values, MAPE error), cohort retention tables, top-N with ties, a table renderer (aligned plain-text and Markdown tables, column alignment, number formatting with thousand separators), and a ReportService facade producing named reports.

Design the module structure first (write it as the crate-level doc comment in lib.rs), then
implement module by module with tests in `tests/`. Aim for ~2,400-3,000 lines total.
