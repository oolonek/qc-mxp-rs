//! Small numeric helpers that follow Matlab semantics for missing values.

/// Converts a count to `f64`.
#[must_use]
pub fn count(sample_count: usize) -> f64 {
    debug_assert!(
        sample_count < (1usize << 52),
        "count exceeds the exactly representable f64 range"
    );
    // Lossless below 2^53, which the assertion guards.
    sample_count as f64
}

/// Converts a non-negative, finite, integral `f64` to an index.
#[must_use]
pub fn index(value: f64) -> usize {
    debug_assert!(
        value.is_finite() && value >= 0.0 && value.fract() == 0.0 && value < 4.5e15,
        "index {value} is not a small non-negative integer"
    );
    // Exact for the integral values the assertion admits.
    value as usize
}

/// Values that are not `NaN`.
pub fn present(values: &[f64]) -> impl Iterator<Item = f64> + '_ {
    values.iter().copied().filter(|value| !value.is_nan())
}

/// Median ignoring `NaN`, `NaN` when nothing is left (Matlab `median(x,'omitnan')`).
#[must_use]
pub fn median_omitnan(values: &[f64]) -> f64 {
    let mut kept: Vec<f64> = present(values).collect();
    median_in_place(&mut kept)
}

/// Median that returns `NaN` as soon as one value is `NaN` (Matlab `median(x)`).
#[must_use]
pub fn median_includenan(values: &[f64]) -> f64 {
    if values.iter().any(|value| value.is_nan()) {
        return f64::NAN;
    }
    let mut kept = values.to_vec();
    median_in_place(&mut kept)
}

fn median_in_place(values: &mut [f64]) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    if values.len() % 2 == 1 {
        values[middle]
    } else {
        f64::midpoint(values[middle - 1], values[middle])
    }
}

/// Mean ignoring `NaN`, `NaN` when nothing is left.
#[must_use]
pub fn mean_omitnan(values: &[f64]) -> f64 {
    let (sum, sample_count) = present(values).fold((0.0, 0usize), |(sum, sample_count), value| {
        (sum + value, sample_count + 1)
    });
    if sample_count == 0 {
        f64::NAN
    } else {
        sum / count(sample_count)
    }
}

/// Plain mean, `NaN` when a value is `NaN` or the slice is empty.
#[must_use]
pub fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    values.iter().sum::<f64>() / count(values.len())
}

/// Sample variance with `n - 1` denominator, `NaN` below two values and `0` for one value as in Matlab.
#[must_use]
pub fn variance(values: &[f64]) -> f64 {
    match values.len() {
        0 => f64::NAN,
        1 => 0.0,
        sample_count => {
            let average = mean(values);
            values
                .iter()
                .map(|value| (value - average).powi(2))
                .sum::<f64>()
                / count(sample_count - 1)
        }
    }
}

/// Sample standard deviation with `n - 1` denominator.
#[must_use]
pub fn std_dev(values: &[f64]) -> f64 {
    variance(values).sqrt()
}

/// Maximum ignoring `NaN`, `NaN` when nothing is left (Matlab `max(x,[],'omitnan')`).
#[must_use]
pub fn max_omitnan(values: &[f64]) -> f64 {
    present(values).fold(f64::NAN, f64::max)
}

/// Minimum ignoring `NaN`, `NaN` when nothing is left.
#[must_use]
pub fn min_omitnan(values: &[f64]) -> f64 {
    present(values).fold(f64::NAN, f64::min)
}

/// Matlab `prctile` on the values that are not `NaN`.
///
/// Sorted values sit at percentages `100 (i - 0.5) / n`, intermediate percentages are linearly
/// interpolated and percentages outside the first and last positions take the extreme values.
#[must_use]
pub fn prctile(values: &[f64], percent: f64) -> f64 {
    let mut kept: Vec<f64> = present(values).collect();
    if kept.is_empty() {
        return f64::NAN;
    }
    kept.sort_by(f64::total_cmp);
    let sample_count = count(kept.len());
    let position = percent / 100.0 * sample_count + 0.5;
    if position <= 1.0 {
        return kept[0];
    }
    if position >= sample_count {
        return kept[kept.len() - 1];
    }
    let lower = position.floor();
    let fraction = position - lower;
    let lower_index = index(lower) - 1;
    kept[lower_index] + fraction * (kept[lower_index + 1] - kept[lower_index])
}

/// Index of the smallest value ignoring `NaN`, first one on ties (Matlab `min`).
#[must_use]
pub fn argmin_omitnan(values: &[f64]) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (position, &value) in values.iter().enumerate() {
        if value.is_nan() {
            continue;
        }
        if best.is_none_or(|(_, smallest)| value < smallest) {
            best = Some((position, value));
        }
    }
    best.map(|(position, _)| position)
}

/// Sorted unique values.
#[must_use]
pub fn unique_sorted(values: &[f64]) -> Vec<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    sorted.dedup();
    sorted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prctile_matches_matlab_examples() {
        let data: Vec<f64> = (1..=10).map(count).collect();
        assert_eq!(prctile(&data, 25.0), 3.0);
        assert_eq!(prctile(&data, 75.0), 8.0);
        assert_eq!(prctile(&data, 50.0), 5.5);
        assert_eq!(prctile(&[2.0, 4.0, 6.0, 8.0], 25.0), 3.0);
        assert_eq!(prctile(&[5.0], 75.0), 5.0);
    }

    #[test]
    fn medians_follow_nan_flags() {
        assert_eq!(median_omitnan(&[1.0, f64::NAN, 3.0]), 2.0);
        assert!(median_includenan(&[1.0, f64::NAN, 3.0]).is_nan());
        assert!(median_omitnan(&[f64::NAN]).is_nan());
    }
}
