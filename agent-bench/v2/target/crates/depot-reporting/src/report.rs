//! Report service facade.
//!
//! [`ReportService`] composes the crate modules into named reports that can be
//! rendered as plain text or Markdown tables. The service is stateless; callers
//! provide input data and receive a [`NamedReport`].

use crate::buckets::{Bucket, BucketGranularity, BucketRange};
use crate::classification::{
    abc_xyz_matrix, classify_abc, classify_abc_xyz, classify_xyz, AbcItem, AbcThresholds, XyzItem,
    XyzThresholds,
};
use crate::cohort::{
    build_cohort_retention, build_cohort_retention_in_range, CohortAcquisition, CohortActivity,
    CohortPeriod, CohortRetentionTable,
};
use crate::forecast::{
    double_exponential_smoothing, mape, simple_moving_average, single_exponential_smoothing,
    weighted_moving_average,
};
use crate::sales::{aggregate_sales, aggregate_sales_auto, SalesInput, SalesKpiReport};
use crate::table::{format_i64, format_ratio_pct, Column, Table, TableCell, TableFormat};
use crate::topn::{top_n_safe, TopN};
use depot_core::{Currency, DomainError, DomainResult, Money, Timestamp};

/// Output format for named reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportFormat {
    /// Plain-text bordered table.
    Plain,
    /// Markdown table.
    Markdown,
}

impl ReportFormat {
    /// Converts to table format.
    pub fn table_format(self) -> TableFormat {
        match self {
            Self::Plain => TableFormat::Plain,
            Self::Markdown => TableFormat::Markdown,
        }
    }
}

/// A rendered named report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedReport {
    /// Stable report name.
    pub name: String,
    /// Human-readable title.
    pub title: String,
    /// Rendered body.
    pub body: String,
}

impl NamedReport {
    /// Creates a named report.
    pub fn new(name: impl Into<String>, title: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            title: title.into(),
            body: body.into(),
        }
    }

    /// Renders as `# title\n\nbody`.
    pub fn render(&self) -> String {
        format!("# {}\n\n{}", self.title, self.body)
    }
}

/// Stateless report composition service.
#[derive(Debug, Default, Clone)]
pub struct ReportService;

impl ReportService {
    /// Creates a report service.
    pub fn new() -> Self {
        Self
    }

    /// Sales KPI report over an explicit bucket range.
    pub fn sales_kpi_report(
        &self,
        inputs: &[SalesInput],
        granularity: BucketGranularity,
        range: BucketRange,
        currency: Currency,
        format: ReportFormat,
    ) -> DomainResult<NamedReport> {
        let report = aggregate_sales(inputs, granularity, range, currency)?;
        Ok(self.render_sales_kpi("sales-kpi", "Sales KPI Report", &report, format)?)
    }

    /// Sales KPI report using the input min/max timestamp range.
    pub fn sales_kpi_auto_report(
        &self,
        inputs: &[SalesInput],
        granularity: BucketGranularity,
        currency: Currency,
        format: ReportFormat,
    ) -> DomainResult<NamedReport> {
        let report = aggregate_sales_auto(inputs, granularity, currency)?;
        Ok(self.render_sales_kpi("sales-kpi-auto", "Sales KPI Report (Auto Range)", &report, format)?)
    }

    /// ABC inventory classification report.
    pub fn abc_report(
        &self,
        items: &[AbcItem],
        thresholds: AbcThresholds,
        format: ReportFormat,
    ) -> DomainResult<NamedReport> {
        let rows = classify_abc(items, thresholds)?;
        let mut table = Table::new(vec![
            Column::right("Rank"),
            Column::left("Key"),
            Column::right("Value"),
            Column::right("Share"),
            Column::right("Cumulative"),
            Column::center("Class"),
        ])?;
        for row in &rows {
            table.push_row(vec![
                TableCell::UInt(row.rank as u64),
                TableCell::text(&row.key),
                TableCell::Float {
                    value: row.value,
                    decimals: 2,
                },
                TableCell::Percent {
                    value: row.share * 100.0,
                    decimals: 2,
                },
                TableCell::Percent {
                    value: row.cumulative_share * 100.0,
                    decimals: 2,
                },
                TableCell::text(row.class.as_str()),
            ])?;
        }
        Ok(NamedReport::new(
            "abc-classification",
            "ABC Classification",
            table.render(format.table_format()),
        ))
    }

    /// XYZ inventory classification report.
    pub fn xyz_report(
        &self,
        items: &[XyzItem],
        thresholds: XyzThresholds,
        format: ReportFormat,
    ) -> DomainResult<NamedReport> {
        let rows = classify_xyz(items, thresholds)?;
        let mut table = Table::new(vec![
            Column::left("Key"),
            Column::right("Mean"),
            Column::right("Std Dev"),
            Column::right("CV"),
            Column::center("Class"),
        ])?;
        for row in &rows {
            table.push_row(vec![
                TableCell::text(&row.key),
                TableCell::Float {
                    value: row.mean,
                    decimals: 2,
                },
                TableCell::Float {
                    value: row.std_dev,
                    decimals: 2,
                },
                TableCell::Percent {
                    value: row.cv * 100.0,
                    decimals: 2,
                },
                TableCell::text(row.class.as_str()),
            ])?;
        }
        Ok(NamedReport::new(
            "xyz-classification",
            "XYZ Classification",
            table.render(format.table_format()),
        ))
    }

    /// Combined ABC/XYZ matrix report.
    pub fn abc_xyz_report(
        &self,
        abc_items: &[AbcItem],
        abc_thresholds: AbcThresholds,
        xyz_items: &[XyzItem],
        xyz_thresholds: XyzThresholds,
        format: ReportFormat,
    ) -> DomainResult<NamedReport> {
        let rows = classify_abc_xyz(abc_items, abc_thresholds, xyz_items, xyz_thresholds)?;
        let matrix = abc_xyz_matrix(&rows);

        let mut detail = Table::new(vec![
            Column::left("Key"),
            Column::center("ABC"),
            Column::center("XYZ"),
            Column::center("Matrix"),
        ])?;
        for row in &rows {
            detail.push_row(vec![
                TableCell::text(&row.key),
                TableCell::text(row.abc.as_ref().map(|r| r.class.as_str()).unwrap_or("-")),
                TableCell::text(row.xyz.as_ref().map(|r| r.class.as_str()).unwrap_or("-")),
                TableCell::text(row.combined.map(|c| c.code()).unwrap_or_else(|| "-".into())),
            ])?;
        }

        let mut matrix_table = Table::new(vec![
            Column::center("Class"),
            Column::right("Count"),
        ])?;
        for (class, count) in &matrix {
            matrix_table.push_row(vec![TableCell::text(class), TableCell::UInt(*count as u64)])?;
        }

        let body = format!(
            "{}\n\n## Matrix Counts\n\n{}",
            detail.render(format.table_format()),
            matrix_table.render(format.table_format())
        );
        Ok(NamedReport::new("abc-xyz", "ABC/XYZ Classification", body))
    }

    /// Cohort retention report.
    pub fn cohort_retention_report(
        &self,
        acquisitions: &[CohortAcquisition],
        activities: &[CohortActivity],
        period: CohortPeriod,
        max_periods: usize,
        format: ReportFormat,
    ) -> DomainResult<NamedReport> {
        let table_data = build_cohort_retention(acquisitions, activities, period, max_periods)?;
        self.render_cohort_retention("cohort-retention", "Cohort Retention", &table_data, format)
    }

    /// Cohort retention report constrained to an acquisition range.
    pub fn cohort_retention_range_report(
        &self,
        acquisitions: &[CohortAcquisition],
        activities: &[CohortActivity],
        period: CohortPeriod,
        range: BucketRange,
        max_periods: usize,
        format: ReportFormat,
    ) -> DomainResult<NamedReport> {
        let table_data = build_cohort_retention_in_range(
            acquisitions,
            activities,
            period,
            range,
            max_periods,
        )?;
        self.render_cohort_retention(
            "cohort-retention-range",
            "Cohort Retention (Range)",
            &table_data,
            format,
        )
    }

    /// Demand forecast report comparing SMA, WMA, SES, and DES.
    pub fn forecast_report(
        &self,
        series_name: &str,
        series: &[f64],
        sma_window: usize,
        wma_weights: &[f64],
        ses_alpha: f64,
        des_alpha: f64,
        des_beta: f64,
        format: ReportFormat,
    ) -> DomainResult<NamedReport> {
        if series_name.trim().is_empty() {
            return Err(DomainError::invalid("forecast.series_name", "series_name must not be empty"));
        }
        let sma = simple_moving_average(series, sma_window).map_err(DomainError::from)?;
        let wma = weighted_moving_average(series, wma_weights).map_err(DomainError::from)?;
        let ses = single_exponential_smoothing(series, ses_alpha).map_err(DomainError::from)?;
        let des = double_exponential_smoothing(series, des_alpha, des_beta).map_err(DomainError::from)?;

        let mut table = Table::new(vec![
            Column::left("Method"),
            Column::right("Next"),
            Column::right("MAPE %"),
            Column::right("Fitted Points"),
        ])?;

        for (name, forecast) in [
            ("SMA", &sma),
            ("WMA", &wma),
            ("SES", &ses),
            ("DES", &des),
        ] {
            let fitted = forecast.fitted_compact();
            let actual_tail: Vec<f64> = series
                .iter()
                .rev()
                .take(fitted.len())
                .copied()
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            let mape_pct = if fitted.is_empty() || fitted.len() != actual_tail.len() {
                None
            } else {
                mape(&actual_tail, &fitted).ok()
            };
            table.push_row(vec![
                TableCell::text(name),
                TableCell::Float {
                    value: forecast.next,
                    decimals: 2,
                },
                match mape_pct {
                    Some(v) => TableCell::Percent { value: v, decimals: 2 },
                    None => TableCell::text("-"),
                },
                TableCell::UInt(forecast.fitted_count() as u64),
            ])?;
        }

        let mut detail = Table::new(vec![
            Column::right("Index"),
            Column::right(series_name),
            Column::right("SMA"),
            Column::right("WMA"),
            Column::right("SES"),
            Column::right("DES"),
        ])?;
        for i in 0..series.len() {
            detail.push_row(vec![
                TableCell::UInt(i as u64),
                TableCell::Float {
                    value: series[i],
                    decimals: 2,
                },
                opt_float(sma.fitted.get(i).copied().flatten()),
                opt_float(wma.fitted.get(i).copied().flatten()),
                opt_float(ses.fitted.get(i).copied().flatten()),
                opt_float(des.fitted.get(i).copied().flatten()),
            ])?;
        }

        let body = format!(
            "{}\n\n## Fitted Series\n\n{}",
            table.render(format.table_format()),
            detail.render(format.table_format())
        );
        Ok(NamedReport::new("demand-forecast", "Demand Forecast", body))
    }

    /// Top-N report for numeric scored items.
    pub fn top_n_report<T, K, S>(
        &self,
        title: &str,
        items: Vec<T>,
        key_fn: K,
        score_fn: S,
        config: TopN,
        format: ReportFormat,
    ) -> DomainResult<NamedReport>
    where
        K: FnMut(&T) -> String,
        S: FnMut(&T) -> f64,
    {
        if title.trim().is_empty() {
            return Err(DomainError::invalid("report.title", "title must not be empty"));
        }
        let rows = top_n_safe(items, key_fn, score_fn, config)?;
        let mut table = Table::new(vec![
            Column::right("Rank"),
            Column::left("Key"),
            Column::right("Score"),
            Column::right("Dense Rank"),
        ])?;
        for row in &rows {
            table.push_row(vec![
                TableCell::UInt(row.rank as u64),
                TableCell::text(&row.key),
                TableCell::Float {
                    value: row.score,
                    decimals: 2,
                },
                TableCell::UInt(row.dense_rank as u64),
            ])?;
        }
        let name = slugify(title);
        Ok(NamedReport::new(name, title, table.render(format.table_format())))
    }

    fn render_sales_kpi(
        &self,
        name: &str,
        title: &str,
        report: &SalesKpiReport,
        format: ReportFormat,
    ) -> DomainResult<NamedReport> {
        let mut table = Table::new(vec![
            Column::left("Bucket"),
            Column::right("Revenue"),
            Column::right("Orders"),
            Column::right("Units"),
            Column::right("AOV"),
            Column::right("Conversion"),
            Column::right("Return Rate"),
        ])?;

        for row in &report.buckets {
            table.push_row(vec![
                TableCell::text(row.bucket.key()),
                money_cell(row.revenue),
                TableCell::UInt(row.orders),
                TableCell::UInt(row.units),
                money_cell(row.aov()),
                TableCell::Percent {
                    value: row.conversion_rate_pct(),
                    decimals: 2,
                },
                TableCell::Percent {
                    value: row.return_rate_pct(),
                    decimals: 2,
                },
            ])?;
        }

        let totals = report.totals()?;
        table.push_footer(vec![
            TableCell::text("TOTAL"),
            money_cell(totals.revenue),
            TableCell::UInt(totals.orders),
            TableCell::UInt(totals.units),
            money_cell(totals.aov()),
            TableCell::Percent {
                value: totals.conversion_rate_pct(),
                decimals: 2,
            },
            TableCell::Percent {
                value: totals.return_rate_pct(),
                decimals: 2,
            },
        ])?;

        let mut body = table.render(format.table_format());
        if let Some(top) = report.top_revenue_bucket() {
            let _ = std::fmt::Write::write_fmt(
                &mut body,
                format_args!(
                    "\n\nTop revenue bucket: {} ({})",
                    top.bucket.key(),
                    format_money(top.revenue)
                ),
            );
        }
        let _ = std::fmt::Write::write_fmt(
            &mut body,
            format_args!(
                "\nAverage bucket revenue: {}",
                format_money(report.average_bucket_revenue())
            ),
        );

        Ok(NamedReport::new(name, title, body))
    }

    fn render_cohort_retention(
        &self,
        name: &str,
        title: &str,
        report: &CohortRetentionTable,
        format: ReportFormat,
    ) -> DomainResult<NamedReport> {
        let mut columns = vec![Column::left("Cohort"), Column::right("Size")];
        for p in 0..=report.max_periods {
            columns.push(Column::right(format!("P{p}")));
        }
        let mut table = Table::new(columns)?;
        for row in &report.rows {
            let mut cells = vec![
                TableCell::text(row.cohort_bucket.key()),
                TableCell::UInt(row.cohort_size),
            ];
            for p in 0..=report.max_periods {
                if let Some(cell) = row.cell(p) {
                    cells.push(TableCell::Percent {
                        value: cell.retention_pct(),
                        decimals: 2,
                    });
                } else {
                    cells.push(TableCell::text("-"));
                }
            }
            table.push_row(cells)?;
        }

        let mut summary = Table::new(vec![
            Column::left("Period"),
            Column::right("Avg Retention"),
        ])?;
        for p in 0..=report.max_periods {
            let avg = report.average_retention(p);
            summary.push_row(vec![
                TableCell::text(format!("P{p}")),
                match avg {
                    Some(v) => TableCell::Percent {
                        value: v * 100.0,
                        decimals: 2,
                    },
                    None => TableCell::text("-"),
                },
            ])?;
        }

        let body = format!(
            "{}\n\n## Average Retention\n\n{}",
            table.render(format.table_format()),
            summary.render(format.table_format())
        );
        Ok(NamedReport::new(name, title, body))
    }
}

fn opt_float(value: Option<f64>) -> TableCell {
    match value {
        Some(v) => TableCell::Float { value: v, decimals: 2 },
        None => TableCell::text("-"),
    }
}

fn money_cell(money: Money) -> TableCell {
    TableCell::Raw(format_money(money))
}

/// Formats money with thousand separators and currency code.
pub fn format_money(money: Money) -> String {
    let sign = if money.minor < 0 { "-" } else { "" };
    let abs = money.minor.unsigned_abs();
    let whole = format_i64((abs / 100) as i64);
    let frac = format!("{:02}", abs % 100);
    // format_i64 already groups; preserve sign once.
    let whole = whole.trim_start_matches('-');
    format!("{sign}{whole}.{frac} {}", frac_currency_code(&frac, money))
}

fn frac_currency_code(_frac: &str, money: Money) -> &'static str {
    money.currency.code()
}

fn slugify(title: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in title.chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            out.push(c);
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "report".to_string()
    } else {
        trimmed
    }
}

/// Formats a timestamp as `YYYY-MM-DD` for report labels.
pub fn format_timestamp_date(ts: Timestamp) -> String {
    let bucket = Bucket::for_timestamp(ts, BucketGranularity::Day);
    bucket.key()
}

/// Builds a simple money summary row for ad-hoc reports.
pub fn money_summary_cells(label: &str, value: Money) -> Vec<TableCell> {
    vec![TableCell::text(label), money_cell(value)]
}

/// Formats a ratio as "xx.xx%" with thousand-separated whole part when large.
pub fn format_pct(ratio: f64, decimals: usize) -> String {
    format_ratio_pct(ratio, decimals)
}

/// Formats a compact count/value pair for debug output.
pub fn format_count(label: &str, count: u64) -> String {
    format!("{label}: {}", format_i64(count as i64))
}

/// Parses a report format name.
pub fn parse_report_format(s: &str) -> DomainResult<ReportFormat> {
    match s.trim().to_ascii_lowercase().as_str() {
        "plain" | "text" | "txt" => Ok(ReportFormat::Plain),
        "markdown" | "md" => Ok(ReportFormat::Markdown),
        other => Err(DomainError::invalid(
            "report_format",
            format!("unknown report format {other:?}"),
        )),
    }
}

/// Validates a report range against a granularity.
pub fn validate_report_range(range: BucketRange, granularity: BucketGranularity) -> DomainResult<()> {
    if range.start.granularity() != granularity {
        return Err(DomainError::invalid(
            "report_range",
            format!(
                "range granularity {} does not match {}",
                range.start.granularity(),
                granularity
            ),
        ));
    }
    Ok(())
}

/// Helper for building a standard two-column key/value table.
pub fn key_value_table(rows: Vec<(String, String)>) -> DomainResult<Table> {
    let mut table = Table::new(vec![Column::left("Key"), Column::left("Value")])?;
    for (k, v) in rows {
        table.push_row(vec![TableCell::text(k), TableCell::text(v)])?;
    }
    Ok(table)
}

/// Renders a key/value table as a named report.
pub fn key_value_report(
    name: impl Into<String>,
    title: impl Into<String>,
    rows: Vec<(String, String)>,
    format: ReportFormat,
) -> DomainResult<NamedReport> {
    let table = key_value_table(rows)?;
    Ok(NamedReport::new(
        name,
        title,
        table.render(format.table_format()),
    ))
}

/// Simple report that lists bucket keys in a range.
pub fn bucket_range_report(
    range: BucketRange,
    format: ReportFormat,
) -> DomainResult<NamedReport> {
    let mut table = Table::new(vec![
        Column::right("#"),
        Column::left("Bucket"),
        Column::left("Start Day"),
        Column::left("End Day (exclusive)"),
    ])?;
    for (idx, bucket) in range.buckets().into_iter().enumerate() {
        table.push_row(vec![
            TableCell::UInt(idx as u64 + 1),
            TableCell::text(bucket.key()),
            TableCell::Int(bucket.start_day_index()),
            TableCell::Int(bucket.end_day_index_exclusive()),
        ])?;
    }
    Ok(NamedReport::new(
        "bucket-range",
        "Bucket Range",
        table.render(format.table_format()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buckets::BucketGranularity;

    fn ts(day: i64) -> Timestamp {
        Timestamp::from_millis(day * 86_400_000)
    }

    #[test]
    fn sales_report_renders() {
        let svc = ReportService::new();
        let inputs = vec![
            SalesInput::sale(ts(0), Money::eur(1000), 2),
            SalesInput::sale(ts(1), Money::eur(2000), 3),
        ];
        let range = BucketRange::covering(ts(0), ts(1), BucketGranularity::Day).unwrap();
        let report = svc
            .sales_kpi_report(&inputs, BucketGranularity::Day, range, Currency::Eur, ReportFormat::Markdown)
            .unwrap();
        assert_eq!(report.name, "sales-kpi");
        assert!(report.body.contains("TOTAL"));
    }

    #[test]
    fn format_helpers() {
        assert_eq!(slugify("Sales KPI Report"), "sales-kpi-report");
        assert_eq!(parse_report_format("md").unwrap(), ReportFormat::Markdown);
    }
}
