//! Demand forecasting utilities.
//!
//! These functions operate on non-money numeric series (demand units, counts,
//! rates). They are deterministic and use `f64` math as allowed for non-money
//! values.
//!
//! The module includes:
//! - simple moving average (SMA)
//! - weighted moving average (WMA)
//! - single exponential smoothing (SES)
//! - double exponential smoothing (Holt's linear trend, level + trend)
//! - MAPE error for forecast evaluation

use depot_core::{DomainError, DomainResult};
use std::fmt;

/// Errors specific to forecast configuration.
///
/// Most callers can convert these through [`DomainError::invalid`] via the provided
/// helpers; the type is also exposed for typed matching in tests.
#[derive(Debug, Clone, PartialEq)]
pub enum ForecastError {
    /// Input series is empty.
    EmptySeries,
    /// A parameter is outside the allowed range.
    InvalidParameter { name: String, reason: String },
    /// Series length is insufficient for the requested operation.
    InsufficientData { needed: usize, actual: usize },
}

impl ForecastError {
    fn invalid(name: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::InvalidParameter {
            name: name.into(),
            reason: reason.into(),
        }
    }
}

impl fmt::Display for ForecastError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptySeries => write!(f, "forecast series must not be empty"),
            Self::InvalidParameter { name, reason } => {
                write!(f, "invalid forecast parameter {name}: {reason}")
            }
            Self::InsufficientData { needed, actual } => {
                write!(f, "insufficient forecast data: needed {needed}, got {actual}")
            }
        }
    }
}

impl std::error::Error for ForecastError {}

impl From<ForecastError> for DomainError {
    fn from(err: ForecastError) -> Self {
        match &err {
            ForecastError::EmptySeries => DomainError::invalid("forecast", err.to_string()),
            ForecastError::InvalidParameter { name, .. } => {
                DomainError::invalid(name.clone(), err.to_string())
            }
            ForecastError::InsufficientData { .. } => {
                DomainError::invalid("forecast", err.to_string())
            }
        }
    }
}

/// Convenience result type for forecast operations.
pub type ForecastResult<T> = Result<T, ForecastError>;

/// A forecast output series.
///
/// `fitted` contains one value per input observation (with `NaN`-free values only
/// where a method can produce them). `next` is the one-step-ahead forecast.
#[derive(Debug, Clone, PartialEq)]
pub struct ForecastSeries {
    /// Fitted values aligned to the input series.
    ///
    /// Entries are `None` where the method does not produce a fitted value (for
    /// example, before the first full SMA window).
    pub fitted: Vec<Option<f64>>,
    /// One-step-ahead forecast after the last observation.
    pub next: f64,
}

impl ForecastSeries {
    /// Returns fitted values with missing leading entries removed.
    pub fn fitted_compact(&self) -> Vec<f64> {
        self.fitted.iter().filter_map(|v| *v).collect()
    }

    /// Returns the number of fitted (non-None) points.
    pub fn fitted_count(&self) -> usize {
        self.fitted.iter().filter(|v| v.is_some()).count()
    }
}

/// Simple moving average forecast.
///
/// `window` must be >= 1 and <= series length. The fitted value at index `i` is the
/// average of the previous `window` observations ending at `i` (inclusive), so it is
/// available starting at `window - 1`. `next` is the average of the last `window`
/// observations.
pub fn simple_moving_average(series: &[f64], window: usize) -> ForecastResult<ForecastSeries> {
    validate_series(series)?;
    if window == 0 {
        return Err(ForecastError::invalid("sma_window", "window must be >= 1"));
    }
    if window > series.len() {
        return Err(ForecastError::InsufficientData {
            needed: window,
            actual: series.len(),
        });
    }

    let mut fitted = vec![None; series.len()];
    let mut sum = 0.0;
    for i in 0..series.len() {
        sum += series[i];
        if i >= window {
            sum -= series[i - window];
        }
        if i + 1 >= window {
            fitted[i] = Some(sum / window as f64);
        }
    }
    let next = fitted
        .last()
        .and_then(|v| *v)
        .ok_or(ForecastError::EmptySeries)?;
    Ok(ForecastSeries { fitted, next })
}

/// Weighted moving average forecast.
///
/// Weights are applied to the most recent `weights.len()` observations, where the
/// last weight corresponds to the most recent observation. Weights must be
/// non-negative, finite, and sum to a positive value. They are normalized
/// internally.
pub fn weighted_moving_average(series: &[f64], weights: &[f64]) -> ForecastResult<ForecastSeries> {
    validate_series(series)?;
    validate_weights(weights)?;
    let window = weights.len();
    if window > series.len() {
        return Err(ForecastError::InsufficientData {
            needed: window,
            actual: series.len(),
        });
    }
    let normalized = normalize_weights(weights);

    let mut fitted = vec![None; series.len()];
    for i in (window - 1)..series.len() {
        let mut acc = 0.0;
        for (w_idx, w) in normalized.iter().enumerate() {
            let series_idx = i + 1 - window + w_idx;
            acc += series[series_idx] * *w;
        }
        fitted[i] = Some(acc);
    }
    let next = fitted
        .last()
        .and_then(|v| *v)
        .ok_or(ForecastError::EmptySeries)?;
    Ok(ForecastSeries { fitted, next })
}

/// Single exponential smoothing (SES).
///
/// `alpha` is the smoothing factor in `(0, 1]`. The initial level is `series[0]`.
/// Fitted values are one-step-ahead predictions made before observing the current
/// point: `fitted[0] = None`, `fitted[1] = level_0`, etc. `next` is the forecast
/// after the last observation.
pub fn single_exponential_smoothing(series: &[f64], alpha: f64) -> ForecastResult<ForecastSeries> {
    validate_series(series)?;
    validate_alpha(alpha, "ses_alpha")?;

    let mut fitted = vec![None; series.len()];
    let mut level = series[0];
    for i in 1..series.len() {
        fitted[i] = Some(level);
        level = alpha * series[i] + (1.0 - alpha) * level;
    }
    // After consuming the last observation, level is the next forecast.
    Ok(ForecastSeries { fitted, next: level })
}

/// Single exponential smoothing with an explicit initial level.
pub fn single_exponential_smoothing_with_init(
    series: &[f64],
    alpha: f64,
    initial_level: f64,
) -> ForecastResult<ForecastSeries> {
    validate_series(series)?;
    validate_alpha(alpha, "ses_alpha")?;
    validate_finite(initial_level, "ses_initial_level")?;

    let mut fitted = vec![None; series.len()];
    let mut level = initial_level;
    for i in 0..series.len() {
        fitted[i] = Some(level);
        level = alpha * series[i] + (1.0 - alpha) * level;
    }
    Ok(ForecastSeries { fitted, next: level })
}

/// Double exponential smoothing (Holt's linear trend, additive).
///
/// - `alpha`: level smoothing factor in `(0, 1]`.
/// - `beta`: trend smoothing factor in `(0, 1]`.
///
/// Initialization: `level = series[0]`, `trend = series[1] - series[0]` when at
/// least two points are available, otherwise trend is zero. Fitted values are
/// one-step-ahead forecasts made before observing the current point.
pub fn double_exponential_smoothing(
    series: &[f64],
    alpha: f64,
    beta: f64,
) -> ForecastResult<ForecastSeries> {
    validate_series(series)?;
    validate_alpha(alpha, "des_alpha")?;
    validate_alpha(beta, "des_beta")?;

    let initial_trend = if series.len() >= 2 {
        series[1] - series[0]
    } else {
        0.0
    };
    double_exponential_smoothing_with_init(series, alpha, beta, series[0], initial_trend)
}

/// Double exponential smoothing with explicit initial level and trend.
pub fn double_exponential_smoothing_with_init(
    series: &[f64],
    alpha: f64,
    beta: f64,
    initial_level: f64,
    initial_trend: f64,
) -> ForecastResult<ForecastSeries> {
    validate_series(series)?;
    validate_alpha(alpha, "des_alpha")?;
    validate_alpha(beta, "des_beta")?;
    validate_finite(initial_level, "des_initial_level")?;
    validate_finite(initial_trend, "des_initial_trend")?;

    let mut fitted = vec![None; series.len()];
    let mut level = initial_level;
    let mut trend = initial_trend;
    for i in 0..series.len() {
        let forecast = level + trend;
        fitted[i] = Some(forecast);
        let value = series[i];
        let prev_level = level;
        level = alpha * value + (1.0 - alpha) * (level + trend);
        trend = beta * (level - prev_level) + (1.0 - beta) * trend;
    }
    Ok(ForecastSeries {
        fitted,
        next: level + trend,
    })
}

/// Forecasts `horizon` steps ahead using Holt's linear trend.
///
/// Returns the future forecasts in order. Horizon 0 returns an empty vector.
pub fn double_exponential_smoothing_horizon(
    series: &[f64],
    alpha: f64,
    beta: f64,
    horizon: usize,
) -> ForecastResult<Vec<f64>> {
    let fitted = double_exponential_smoothing(series, alpha, beta)?;
    if horizon == 0 {
        return Ok(Vec::new());
    }
    // Recompute final level/trend to project horizon with trend.
    let mut level = if series.is_empty() { 0.0 } else { series[0] };
    let mut trend = if series.len() >= 2 {
        series[1] - series[0]
    } else {
        0.0
    };
    for &value in series {
        let prev_level = level;
        level = alpha * value + (1.0 - alpha) * (level + trend);
        trend = beta * (level - prev_level) + (1.0 - beta) * trend;
    }
    let mut out = Vec::with_capacity(horizon);
    for step in 1..=horizon {
        out.push(level + step as f64 * trend);
    }
    let _ = fitted; // fitted computed for validation symmetry / future extension
    Ok(out)
}

/// Mean absolute percentage error (MAPE), returned as a percentage.
///
/// Observations with actual value 0 are skipped because MAPE is undefined there.
/// Returns an error when no non-zero actuals exist.
pub fn mape(actual: &[f64], forecast: &[f64]) -> ForecastResult<f64> {
    if actual.is_empty() || forecast.is_empty() {
        return Err(ForecastError::EmptySeries);
    }
    if actual.len() != forecast.len() {
        return Err(ForecastError::invalid(
            "mape",
            format!(
                "actual and forecast length mismatch: {} vs {}",
                actual.len(),
                forecast.len()
            ),
        ));
    }
    let mut sum = 0.0;
    let mut count = 0usize;
    for (a, f) in actual.iter().zip(forecast.iter()) {
        validate_finite(*a, "mape_actual")?;
        validate_finite(*f, "mape_forecast")?;
        if *a == 0.0 {
            continue;
        }
        sum += ((*a - *f) / *a).abs();
        count += 1;
    }
    if count == 0 {
        return Err(ForecastError::invalid(
            "mape",
            "no non-zero actual values to compute MAPE",
        ));
    }
    Ok((sum / count as f64) * 100.0)
}

/// Mean absolute error.
pub fn mae(actual: &[f64], forecast: &[f64]) -> ForecastResult<f64> {
    validate_pair(actual, forecast, "mae")?;
    let sum = actual
        .iter()
        .zip(forecast.iter())
        .map(|(a, f)| (*a - *f).abs())
        .sum::<f64>();
    Ok(sum / actual.len() as f64)
}

/// Root mean squared error.
pub fn rmse(actual: &[f64], forecast: &[f64]) -> ForecastResult<f64> {
    validate_pair(actual, forecast, "rmse")?;
    let mse = actual
        .iter()
        .zip(forecast.iter())
        .map(|(a, f)| {
            let d = *a - *f;
            d * d
        })
        .sum::<f64>()
        / actual.len() as f64;
    Ok(mse.sqrt())
}

/// Converts a `ForecastResult` into a `DomainResult`.
pub fn to_domain<T>(result: ForecastResult<T>) -> DomainResult<T> {
    result.map_err(DomainError::from)
}

fn validate_series(series: &[f64]) -> ForecastResult<()> {
    if series.is_empty() {
        return Err(ForecastError::EmptySeries);
    }
    for (idx, value) in series.iter().enumerate() {
        if !value.is_finite() {
            return Err(ForecastError::invalid(
                "forecast_series",
                format!("series[{idx}] must be finite, got {value}"),
            ));
        }
    }
    Ok(())
}

fn validate_pair(actual: &[f64], forecast: &[f64], name: &str) -> ForecastResult<()> {
    if actual.is_empty() || forecast.is_empty() {
        return Err(ForecastError::EmptySeries);
    }
    if actual.len() != forecast.len() {
        return Err(ForecastError::invalid(
            name,
            format!(
                "actual and forecast length mismatch: {} vs {}",
                actual.len(),
                forecast.len()
            ),
        ));
    }
    for (idx, value) in actual.iter().enumerate() {
        if !value.is_finite() {
            return Err(ForecastError::invalid(name, format!("actual[{idx}] not finite")));
        }
    }
    for (idx, value) in forecast.iter().enumerate() {
        if !value.is_finite() {
            return Err(ForecastError::invalid(
                name,
                format!("forecast[{idx}] not finite"),
            ));
        }
    }
    Ok(())
}

fn validate_weights(weights: &[f64]) -> ForecastResult<()> {
    if weights.is_empty() {
        return Err(ForecastError::invalid("wma_weights", "weights must not be empty"));
    }
    let mut sum = 0.0;
    for (idx, w) in weights.iter().enumerate() {
        if !w.is_finite() || *w < 0.0 {
            return Err(ForecastError::invalid(
                "wma_weights",
                format!("weights[{idx}] must be finite and >= 0, got {w}"),
            ));
        }
        sum += *w;
    }
    if sum <= 0.0 {
        return Err(ForecastError::invalid(
            "wma_weights",
            "sum of weights must be > 0",
        ));
    }
    Ok(())
}

fn normalize_weights(weights: &[f64]) -> Vec<f64> {
    let sum: f64 = weights.iter().sum();
    if sum == 0.0 {
        return vec![0.0; weights.len()];
    }
    weights.iter().map(|w| *w / sum).collect()
}

fn validate_alpha(alpha: f64, name: &str) -> ForecastResult<()> {
    if !alpha.is_finite() || alpha <= 0.0 || alpha > 1.0 {
        return Err(ForecastError::invalid(
            name,
            format!("alpha must be in (0, 1], got {alpha}"),
        ));
    }
    Ok(())
}

fn validate_finite(value: f64, name: &str) -> ForecastResult<()> {
    if !value.is_finite() {
        return Err(ForecastError::invalid(
            name,
            format!("value must be finite, got {value}"),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sma_basic() {
        let s = vec![1.0, 2.0, 3.0, 4.0, 5.0];
        let out = simple_moving_average(&s, 3).unwrap();
        assert_eq!(out.fitted[0], None);
        assert_eq!(out.fitted[2], Some(2.0));
        assert_eq!(out.next, 4.0);
    }

    #[test]
    fn wma_normalizes() {
        let s = vec![1.0, 2.0, 3.0];
        let out = weighted_moving_average(&s, &[1.0, 1.0, 2.0]).unwrap();
        // (1*1 + 2*1 + 3*2)/4 = 9/4
        assert!((out.next - 2.25).abs() < 1e-9);
    }

    #[test]
    fn ses_alpha_one_tracks_series() {
        let s = vec![10.0, 20.0, 30.0];
        let out = single_exponential_smoothing(&s, 1.0).unwrap();
        assert_eq!(out.next, 30.0);
        assert_eq!(out.fitted[1], Some(10.0));
    }

    #[test]
    fn des_horizon_projects_trend() {
        let s = vec![1.0, 2.0, 3.0, 4.0];
        let h = double_exponential_smoothing_horizon(&s, 0.9, 0.9, 2).unwrap();
        assert_eq!(h.len(), 2);
        assert!(h[1] > h[0]);
    }

    #[test]
    fn mape_skips_zero_actual() {
        let m = mape(&[0.0, 100.0], &[10.0, 110.0]).unwrap();
        assert!((m - 10.0).abs() < 1e-9);
    }
}
