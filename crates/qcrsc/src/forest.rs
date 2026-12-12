//! Forest plot statistics: bootstrap confidence intervals of the change in coefficient of variation
//! per feature and their pooled effect. Ports `bootstrapDeltaCVconfidenceInterval.m` and
//! `calcForestStats.m`.

use rand::Rng;
use statrs::distribution::{ContinuousCDF, StudentsT};

use crate::numeric;

/// Bootstrap result for one feature, all values in percent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeltaCv {
    /// Mean of the bootstrapped `CV(before) - CV(after)`.
    pub mean_delta: f64,
    /// Lower percentile bound.
    pub lower: f64,
    /// Upper percentile bound.
    pub upper: f64,
    /// CV before correction.
    pub cv_before: f64,
    /// CV after correction.
    pub cv_after: f64,
    /// Whether the lower bound is above zero.
    pub significant: bool,
}

impl DeltaCv {
    const MISSING: Self = Self {
        mean_delta: f64::NAN,
        lower: f64::NAN,
        upper: f64::NAN,
        cv_before: f64::NAN,
        cv_after: f64::NAN,
        significant: false,
    };
}

fn cv(values: &[f64], log_normal: bool) -> f64 {
    if log_normal {
        let logs: Vec<f64> = values.iter().map(|value| value.ln()).collect();
        (numeric::variance(&logs).exp() - 1.0).sqrt()
    } else {
        numeric::std_dev(values) / numeric::mean(values)
    }
}

/// `bootstrapDeltaCVconfidenceInterval(before, after, alpha, islog, bootNum)`; rows with a missing
/// value on either side are dropped first.
pub fn bootstrap_delta_cv<Random: Rng>(
    before: &[f64],
    after: &[f64],
    alpha: f64,
    log_normal: bool,
    resamples: usize,
    random: &mut Random,
) -> DeltaCv {
    let pairs: Vec<(f64, f64)> = before
        .iter()
        .zip(after)
        .filter(|(before_value, after_value)| !before_value.is_nan() && !after_value.is_nan())
        .map(|(before_value, after_value)| (*before_value, *after_value))
        .collect();
    if pairs.len() < 2 || resamples == 0 {
        return DeltaCv::MISSING;
    }
    let (kept_before, kept_after): (Vec<f64>, Vec<f64>) = pairs.iter().copied().unzip();
    let cv_before = cv(&kept_before, log_normal);
    let cv_after = cv(&kept_after, log_normal);
    let mut statistics = Vec::with_capacity(resamples);
    let (mut sample_before, mut sample_after) = (vec![0.0; pairs.len()], vec![0.0; pairs.len()]);
    for _ in 0..resamples {
        for slot in 0..pairs.len() {
            let (before_value, after_value) = pairs[random.random_range(0..pairs.len())];
            sample_before[slot] = before_value;
            sample_after[slot] = after_value;
        }
        statistics.push(cv(&sample_before, log_normal) - cv(&sample_after, log_normal));
    }
    let lower = numeric::prctile(&statistics, 100.0 * alpha / 2.0);
    let upper = numeric::prctile(&statistics, 100.0 * (1.0 - alpha / 2.0));
    DeltaCv {
        mean_delta: 100.0 * numeric::mean_omitnan(&statistics),
        lower: 100.0 * lower,
        upper: 100.0 * upper,
        cv_before: 100.0 * cv_before,
        cv_after: 100.0 * cv_after,
        significant: lower > 0.0,
    }
}

/// Pooled effect over features, the diamond of the forest plot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pooled {
    /// Mean change in CV, percent.
    pub estimate: f64,
    /// Lower t-interval bound.
    pub lower: f64,
    /// Upper t-interval bound.
    pub upper: f64,
    /// Whether the lower bound is above zero.
    pub significant: bool,
}

/// Unweighted pooled mean of the per-feature changes with a t interval. As in the original, the
/// standard error divides by the number of features including those without an estimate.
#[must_use]
pub fn pooled(deltas: &[f64], alpha: f64) -> Pooled {
    let feature_count = deltas.len();
    let estimate = numeric::mean_omitnan(deltas);
    let present: Vec<f64> = numeric::present(deltas).collect();
    let standard_error = numeric::std_dev(&present) / numeric::count(feature_count).sqrt();
    let critical = StudentsT::new(0.0, 1.0, numeric::count(feature_count.saturating_sub(1)))
        .map_or(f64::NAN, |distribution| {
            distribution.inverse_cdf(1.0 - alpha / 2.0)
        });
    let lower = estimate - critical * standard_error;
    Pooled {
        estimate,
        lower,
        upper: estimate + critical * standard_error,
        significant: lower > 0.0,
    }
}
