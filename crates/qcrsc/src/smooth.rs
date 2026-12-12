//! Matlab `smoothdata(x, 'gaussian', window)` with its default `'omitnan'` and shrinking edges.
//!
//! The kernel's standard deviation is a fifth of the window, the window is centred, truncated at
//! the ends of the data and its weights renormalised over the values that are present.

use crate::numeric;

/// Gaussian-weighted moving average over a centred window of `window` points.
#[must_use]
pub fn gaussian(values: &[f64], window: usize) -> Vec<f64> {
    let sigma = numeric::count(window) / 5.0;
    // An odd window spans (window-1)/2 on each side, an even one is one shorter ahead.
    let behind = window / 2;
    let ahead = (window - 1) / 2;
    (0..values.len())
        .map(|centre| {
            let first = centre.saturating_sub(behind);
            let last = (centre + ahead).min(values.len() - 1);
            let (mut weighted, mut total) = (0.0, 0.0);
            for (position, &value) in values.iter().enumerate().take(last + 1).skip(first) {
                if value.is_nan() {
                    continue;
                }
                let offset = numeric::count(position.abs_diff(centre));
                let weight = (-0.5 * (offset / sigma).powi(2)).exp();
                weighted += weight * value;
                total += weight;
            }
            if total > 0.0 {
                weighted / total
            } else {
                f64::NAN
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constant_stays_constant() {
        assert!(
            gaussian(&[2.0; 9], 7)
                .iter()
                .all(|value| (value - 2.0).abs() < 1e-15)
        );
    }

    #[test]
    fn omits_missing_values() {
        let smoothed = gaussian(&[1.0, f64::NAN, 1.0], 7);
        assert!(smoothed.iter().all(|value| (value - 1.0).abs() < 1e-15));
    }
}
