//! Per-feature quality statistics, ports of `calcStats.m` and `CVconfidenceInterval.m`.

use statrs::distribution::{ChiSquared, ContinuousCDF};

use crate::config::BlankRatioMethod;
use crate::numeric;

/// Coefficient of variation with its 95 % (or `1 - alpha`) confidence bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CvInterval {
    /// Coefficient of variation.
    pub cv: f64,
    /// Lower bound.
    pub lower: f64,
    /// Upper bound.
    pub upper: f64,
}

impl CvInterval {
    const MISSING: Self = Self {
        cv: f64::NAN,
        lower: f64::NAN,
        upper: f64::NAN,
    };
}

fn chi2_inverse(probability: f64, degrees_of_freedom: usize) -> f64 {
    ChiSquared::new(numeric::count(degrees_of_freedom)).map_or(f64::NAN, |distribution| {
        distribution.inverse_cdf(probability)
    })
}

/// `CVconfidenceInterval(x, alpha, islog)`: McKay's interval with Vangel's modification, or the
/// log-normal interval when `log_normal` is set.
#[must_use]
pub fn cv_interval(values: &[f64], alpha: f64, log_normal: bool) -> CvInterval {
    let kept: Vec<f64> = numeric::present(values).collect();
    let sample_count = kept.len();
    if sample_count == 0 {
        return CvInterval::MISSING;
    }
    let upper_quantile = chi2_inverse(1.0 - alpha / 2.0, sample_count.saturating_sub(1));
    let lower_quantile = chi2_inverse(alpha / 2.0, sample_count.saturating_sub(1));
    let degrees = numeric::count(sample_count.saturating_sub(1));
    if log_normal {
        let logs: Vec<f64> = kept.iter().map(|value| value.ln()).collect();
        let spread = numeric::variance(&logs);
        let low = degrees * spread / upper_quantile;
        let high = degrees * spread / lower_quantile;
        CvInterval {
            cv: (spread.exp() - 1.0).sqrt(),
            lower: (low.exp() - 1.0).sqrt(),
            upper: (high.exp() - 1.0).sqrt(),
        }
    } else {
        let cv = numeric::std_dev(&kept) / numeric::mean(&kept);
        let count = numeric::count(sample_count);
        let bound = |quantile: f64| {
            cv / ((((quantile + 2.0) / count) - 1.0) * cv * cv + quantile / degrees).sqrt()
        };
        CvInterval {
            cv,
            lower: bound(upper_quantile),
            upper: bound(lower_quantile),
        }
    }
}

/// The statistics QC:MXP reports for one feature over a set of rows.
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(missing_docs, reason = "names follow the QC:MXP feature table columns")]
pub struct FeatureStats {
    pub qc_rsd: f64,
    pub qc_rsd_lower: f64,
    pub qc_rsd_upper: f64,
    pub sample_rsd: f64,
    pub sample_rsd_lower: f64,
    pub sample_rsd_upper: f64,
    pub ref_rsd: f64,
    pub ref_rsd_lower: f64,
    pub ref_rsd_upper: f64,
    pub d_ratio: f64,
    pub blank_ratio: f64,
    pub sample_missing_percent: f64,
    pub qc_missing_percent: f64,
}

/// Row masks used by [`calc_stats`].
#[derive(Debug, Clone, Copy)]
pub struct StatsRoles<'mask> {
    /// QC rows.
    pub qc: &'mask [bool],
    /// Study sample rows, `Ignore` rows excluded.
    pub sample: &'mask [bool],
    /// Blank rows.
    pub blank: &'mask [bool],
    /// Reference rows.
    pub reference: &'mask [bool],
}

fn pick(values: &[f64], mask: &[bool]) -> Vec<f64> {
    values
        .iter()
        .zip(mask)
        .filter(|(_, keep)| **keep)
        .map(|(value, _)| *value)
        .collect()
}

fn percent_missing(values: &[f64]) -> f64 {
    let missing = values.iter().filter(|value| value.is_nan()).count();
    100.0 * numeric::count(missing) / numeric::count(values.len())
}

/// `calcStats(y, …, Logged, BlankRatioMethod, RelativeLOQ)`. With `logged` set, `values` hold
/// log10 intensities and are exponentiated first.
#[must_use]
pub fn calc_stats(
    values: &[f64],
    roles: StatsRoles<'_>,
    logged: bool,
    blank_method: BlankRatioMethod,
    relative_loq: f64,
) -> FeatureStats {
    let intensities: Vec<f64> = if logged {
        values.iter().map(|value| 10f64.powf(*value)).collect()
    } else {
        values.to_vec()
    };
    let qc = pick(&intensities, roles.qc);
    let sample = pick(&intensities, roles.sample);
    let reference = pick(&intensities, roles.reference);
    let blank = pick(&intensities, roles.blank);
    let qc_interval = cv_interval(&qc, 0.05, logged);
    let reference_interval = cv_interval(&reference, 0.05, logged);
    let sample_interval = cv_interval(&sample, 0.05, logged);
    let mut stats = FeatureStats {
        qc_rsd: 100.0 * qc_interval.cv,
        qc_rsd_lower: 100.0 * qc_interval.lower,
        qc_rsd_upper: 100.0 * qc_interval.upper,
        sample_rsd: 100.0 * sample_interval.cv,
        sample_rsd_lower: 100.0 * sample_interval.lower,
        sample_rsd_upper: 100.0 * sample_interval.upper,
        ref_rsd: 100.0 * reference_interval.cv,
        ref_rsd_lower: 100.0 * reference_interval.lower,
        ref_rsd_upper: 100.0 * reference_interval.upper,
        d_ratio: 100.0 * qc_interval.cv / sample_interval.cv,
        blank_ratio: blank_ratio(&blank, &qc, &sample, blank_method, relative_loq),
        sample_missing_percent: percent_missing(&sample),
        qc_missing_percent: percent_missing(&qc),
    };
    let present = |values: &[f64]| numeric::present(values).count();
    if present(&reference) < 3 {
        (stats.ref_rsd, stats.ref_rsd_lower, stats.ref_rsd_upper) = (f64::NAN, f64::NAN, f64::NAN);
    }
    if present(&qc) < 3 {
        (
            stats.qc_rsd,
            stats.qc_rsd_lower,
            stats.qc_rsd_upper,
            stats.d_ratio,
        ) = (f64::NAN, f64::NAN, f64::NAN, f64::NAN);
    }
    if present(&sample) < 3 {
        (
            stats.sample_rsd,
            stats.sample_rsd_lower,
            stats.sample_rsd_upper,
        ) = (f64::NAN, f64::NAN, f64::NAN);
    }
    stats
}

fn blank_ratio(
    blank: &[f64],
    qc: &[f64],
    sample: &[f64],
    method: BlankRatioMethod,
    relative_loq: f64,
) -> f64 {
    if blank.is_empty() {
        return f64::NAN;
    }
    let largest_blank = numeric::max_omitnan(blank);
    match method {
        BlankRatioMethod::Qc => 100.0 * largest_blank / numeric::mean_omitnan(qc),
        BlankRatioMethod::Median => 100.0 * largest_blank / numeric::median_omitnan(sample),
        BlankRatioMethod::Percentile => {
            let limit = largest_blank * relative_loq;
            if limit.is_nan() {
                return f64::NAN;
            }
            let above = numeric::present(sample)
                .filter(|value| *value > limit)
                .count();
            100.0 * (1.0 - numeric::count(above) / numeric::count(sample.len()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_cv_interval_brackets_the_estimate() {
        let interval = cv_interval(&[10.0, 11.0, 9.0, 10.5, 9.5, 10.2], 0.05, false);
        assert!(interval.lower < interval.cv && interval.cv < interval.upper);
    }

    #[test]
    fn log_normal_cv_matches_definition() {
        let values = [100.0, 120.0, 90.0, 110.0];
        let logs: Vec<f64> = values.iter().map(|value: &f64| value.ln()).collect();
        let expected = (numeric::variance(&logs).exp() - 1.0).sqrt();
        assert!((cv_interval(&values, 0.05, true).cv - expected).abs() < 1e-15);
    }
}
