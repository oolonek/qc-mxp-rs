//! QCRSC for one feature: QC outlier filtering, smoothing choice, within-batch drift removal and
//! between-batch alignment. Ports `OutlierFilter.m`, `optimiseCSAPS.m`, `QCRSC3.m`,
//! `OptimiseAndCorrectFeature.m`, `OptimiseAndCorrectFeatureX.m` and `REFoutlierX.m`.
//!
//! The ports keep the original behaviour, including two quirks listed in the comparison report:
//! with three or four QCs the chosen γ is returned on the internal scale and rescaled a second time,
//! and the Reference median is taken without omitting missing values.

use rand::seq::SliceRandom;
use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;

use crate::config::{BetweenBatchMode, Config, OutlierMethod, OutlierReplacement, WithinBatchMode};
use crate::numeric;
use crate::robust::RobustPolynomial;
use crate::{csaps, smooth};

/// γ marking a robust line through the QCs.
pub const GAMMA_LINEAR: f64 = 1000.0;
/// γ marking a robust line through the study samples.
pub const GAMMA_SAMPLE: f64 = 10000.0;

/// Sample roles of the rows of one feature, all of the same length.
#[derive(Debug, Clone, Copy)]
pub struct Roles<'data> {
    /// Injection order.
    pub order: &'data [f64],
    /// Batch number.
    pub batch: &'data [i64],
    /// Pooled QC rows.
    pub qc: &'data [bool],
    /// Study sample rows (including `Ignore` rows, as in QC:MXP).
    pub sample: &'data [bool],
    /// Blank rows.
    pub blank: &'data [bool],
    /// Long-term reference rows.
    pub reference: &'data [bool],
}

/// QC outliers found by [`outlier_filter`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filtered {
    /// Orders kept.
    pub order: Vec<f64>,
    /// Values kept.
    pub value: Vec<f64>,
    /// Orders flagged as outliers.
    pub outliers: Vec<f64>,
}

/// `OutlierFilter(t, y, method, ci)`: drops missing values then flags outliers.
#[must_use]
pub fn outlier_filter(
    order: &[f64],
    value: &[f64],
    method: OutlierMethod,
    confidence_level: f64,
) -> Filtered {
    let (order, value): (Vec<f64>, Vec<f64>) = order
        .iter()
        .zip(value)
        .filter(|(_, intensity)| !intensity.is_nan())
        .map(|(injection_order, intensity)| (*injection_order, *intensity))
        .unzip();
    let flagged: Vec<bool> = match method {
        OutlierMethod::None | OutlierMethod::Manual => vec![false; value.len()],
        OutlierMethod::Percentile => {
            let lower_quartile = numeric::prctile(&value, 25.0);
            let upper_quartile = numeric::prctile(&value, 75.0);
            let spread = upper_quartile - lower_quartile;
            let (low, high) = (lower_quartile - 1.5 * spread, upper_quartile + 1.5 * spread);
            value
                .iter()
                .map(|intensity| *intensity > high || *intensity < low)
                .collect()
        }
        OutlierMethod::Linear | OutlierMethod::Quadratic | OutlierMethod::Cubic => {
            let degree = match method {
                OutlierMethod::Quadratic => 2,
                OutlierMethod::Cubic => 3,
                _ => 1,
            };
            let model = RobustPolynomial::fit(&order, &value, degree)
                .or_else(|_| RobustPolynomial::fit(&order, &value, 1));
            match model {
                Ok(model) => order
                    .iter()
                    .zip(&value)
                    .map(|(injection_order, intensity)| {
                        let (low, high) =
                            model.observation_interval(*injection_order, confidence_level);
                        *intensity > high || *intensity < low
                    })
                    .collect(),
                Err(_) => vec![false; value.len()],
            }
        }
    };
    let mut filtered = Filtered::default();
    for ((injection_order, intensity), outlier) in order.into_iter().zip(value).zip(flagged) {
        if outlier {
            filtered.outliers.push(injection_order);
        } else {
            filtered.order.push(injection_order);
            filtered.value.push(intensity);
        }
    }
    filtered
}

/// Outcome of the smoothing search for one batch.
#[derive(Debug, Clone, PartialEq)]
pub struct Smoothing {
    /// γ on the 0–15 scale, or [`GAMMA_LINEAR`], [`GAMMA_SAMPLE`], or `NaN` for median correction.
    pub gamma: f64,
    /// ε = (median QC spacing)³ / 16.
    pub epsilon: f64,
    /// Smoothed cross-validated error per candidate γ.
    pub cv_mse: Vec<f64>,
    /// Smallest smoothed error.
    pub min_value: f64,
}

impl Smoothing {
    fn failed() -> Self {
        Self {
            gamma: f64::NAN,
            epsilon: f64::NAN,
            cv_mse: Vec::new(),
            min_value: f64::NAN,
        }
    }
}

/// Smoothing parameter `p` of `csaps` for γ on the internal scale.
#[must_use]
pub fn smoothing_parameter(epsilon: f64, internal_gamma: f64) -> f64 {
    1.0 / (1.0 + epsilon * 10f64.powf(internal_gamma))
}

fn median_spacing(order: &[f64]) -> f64 {
    let gaps: Vec<f64> = order.windows(2).map(|pair| pair[1] - pair[0]).collect();
    numeric::median_omitnan(&gaps)
}

/// `optimiseCSAPS(t, y, gammaRange, nfold, mcreps)`.
///
/// `folds` is `None` for leave-one-out. With one repetition the folds are the deterministic
/// interleaved groups of the original, otherwise random partitions drawn from `rng`.
pub fn optimise_csaps<Random: Rng>(
    order: &[f64],
    value: &[f64],
    gamma_range: &[f64],
    folds: Option<usize>,
    repetitions: usize,
    random: &mut Random,
) -> Smoothing {
    let internal: Vec<f64> = gamma_range
        .iter()
        .map(|gamma| (gamma - 2.0) / 2.0)
        .collect();
    let epsilon = median_spacing(order).powi(3) / 16.0;
    let (order, value): (Vec<f64>, Vec<f64>) = order
        .iter()
        .zip(value)
        .filter(|(_, intensity)| !intensity.is_nan())
        .map(|(injection_order, intensity)| (*injection_order, *intensity))
        .unzip();
    let sample_count = order.len();
    let (folds, repetitions) = match folds {
        None => (sample_count, 1),
        Some(folds) => (folds, repetitions),
    };
    if sample_count < 3 {
        return Smoothing::failed();
    }
    if sample_count < 5 {
        // The original returns the largest γ already on the internal scale.
        let gamma = internal.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        return Smoothing {
            gamma,
            epsilon,
            cv_mse: vec![0.0],
            min_value: 0.0,
        };
    }
    let mut cv_mse = Vec::with_capacity(internal.len());
    if repetitions == 1 {
        let groups: Vec<usize> = (0..sample_count).map(|position| position % folds).collect();
        for gamma in &internal {
            let smoothing = smoothing_parameter(epsilon, *gamma);
            match fold_error(&order, &value, &groups, folds, smoothing) {
                Some(error) => cv_mse.push(error / numeric::count(sample_count)),
                None => return Smoothing::failed(),
            }
        }
    } else {
        if folds > sample_count {
            return Smoothing::failed();
        }
        // The original calls `crossval` once per γ, so every γ gets its own random partitions.
        for gamma in &internal {
            let smoothing = smoothing_parameter(epsilon, *gamma);
            let mut total = 0.0;
            for _ in 0..repetitions {
                let groups = random_partition(sample_count, folds, random);
                match fold_error(&order, &value, &groups, folds, smoothing) {
                    Some(error) => total += error / numeric::count(sample_count),
                    None => return Smoothing::failed(),
                }
            }
            cv_mse.push(total / numeric::count(repetitions));
        }
    }
    let smoothed = smooth::gaussian(&cv_mse, 7);
    let Some(best) = numeric::argmin_omitnan(&smoothed) else {
        return Smoothing::failed();
    };
    Smoothing {
        gamma: internal[best] * 2.0 + 2.0,
        epsilon,
        min_value: smoothed[best],
        cv_mse: smoothed,
    }
}

/// Sum of squared prediction errors over the test folds.
fn fold_error(
    order: &[f64],
    value: &[f64],
    groups: &[usize],
    folds: usize,
    smoothing: f64,
) -> Option<f64> {
    let mut total = 0.0;
    for fold in 0..folds {
        let (mut train_order, mut train_value, mut test_order, mut test_value) =
            (vec![], vec![], vec![], vec![]);
        for (position, &group) in groups.iter().enumerate() {
            if group == fold {
                test_order.push(order[position]);
                test_value.push(value[position]);
            } else {
                train_order.push(order[position]);
                train_value.push(value[position]);
            }
        }
        if test_order.is_empty() {
            continue;
        }
        let predicted = csaps::csaps(&train_order, &train_value, smoothing, &test_order).ok()?;
        total += predicted
            .iter()
            .zip(&test_value)
            .map(|(estimate, observed)| (estimate - observed).powi(2))
            .sum::<f64>();
    }
    Some(total)
}

/// Stratum labels of a random k-fold partition with fold sizes differing by at most one.
fn random_partition<Random: Rng>(
    sample_count: usize,
    folds: usize,
    random: &mut Random,
) -> Vec<usize> {
    let mut labels: Vec<usize> = (0..sample_count).map(|position| position % folds).collect();
    labels.shuffle(random);
    labels
}

/// How the correction is applied to the drift curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operator {
    /// `y - curve + mpv`, used on log-transformed data.
    Subtract,
    /// `y / curve * mpv`, used on raw intensities.
    Divide,
}

/// `QCRSC3` for the rows of one batch, returning the corrected values and the drift curve.
#[allow(
    clippy::too_many_arguments,
    reason = "mirrors the arguments of QCRSC3.m"
)]
#[must_use]
pub fn qcrsc3(
    order: &[f64],
    value: &[f64],
    qc: &[bool],
    sample: &[bool],
    target_median: f64,
    epsilon: f64,
    gamma: f64,
    outliers: &[f64],
    operator: Operator,
    replacement: OutlierReplacement,
) -> (Vec<f64>, Vec<f64>) {
    let is_outlier = |injection_order: f64| outliers.contains(&injection_order);
    let (qc_order, qc_value): (Vec<f64>, Vec<f64>) = (0..order.len())
        .filter(|&row| qc[row] && !is_outlier(order[row]) && !value[row].is_nan())
        .map(|row| (order[row], value[row]))
        .unzip();
    let (sample_order, sample_value): (Vec<f64>, Vec<f64>) = (0..order.len())
        .filter(|&row| sample[row] && !value[row].is_nan())
        .map(|row| (order[row], value[row]))
        .unzip();
    let internal = if gamma < GAMMA_LINEAR {
        (gamma - 2.0) / 2.0
    } else {
        gamma
    };
    let constant = |level: f64| vec![level; order.len()];
    let curve: Option<Vec<f64>> = if internal.is_nan() {
        let level = numeric::median_omitnan(&qc_value);
        Some(constant(if level.is_nan() { target_median } else { level }))
    } else if internal == GAMMA_LINEAR || internal == GAMMA_SAMPLE {
        let (fit_order, fit_value) = if internal == GAMMA_LINEAR {
            (&qc_order, &qc_value)
        } else {
            (&sample_order, &sample_value)
        };
        RobustPolynomial::fit(fit_order, fit_value, 1)
            .ok()
            .map(|model| {
                order
                    .iter()
                    .map(|&injection_order| model.predict(injection_order))
                    .collect()
            })
    } else {
        csaps::csaps(
            &qc_order,
            &qc_value,
            smoothing_parameter(epsilon, internal),
            order,
        )
        .ok()
    };
    let curve = curve.unwrap_or_else(|| constant(target_median));
    let mut corrected: Vec<f64> = value
        .iter()
        .zip(&curve)
        .map(|(intensity, drift)| match operator {
            Operator::Subtract => intensity - drift + target_median,
            Operator::Divide => intensity / drift * target_median,
        })
        .collect();
    for (row, corrected_value) in corrected.iter_mut().enumerate() {
        if is_outlier(order[row]) {
            match replacement {
                OutlierReplacement::Ignore => {}
                OutlierReplacement::Median => *corrected_value = target_median,
                OutlierReplacement::NaN => *corrected_value = f64::NAN,
            }
        }
    }
    (corrected, curve)
}

/// Per-feature correction result.
#[derive(Debug, Clone, PartialEq)]
pub struct FeatureCorrection {
    /// Corrected values in the transformed scale (log10 when the correction is logged).
    pub corrected: Vec<f64>,
    /// Drift curve of the within-batch step.
    pub curve: Vec<f64>,
    /// γ per batch, in the order of the sorted unique batch numbers.
    pub gamma: Vec<f64>,
    /// ε per batch.
    pub epsilon: Vec<f64>,
    /// Smoothed cross-validation error curves per batch.
    pub cv_mse: Vec<Vec<f64>>,
    /// Orders of the QC outliers.
    pub outliers: Vec<f64>,
    /// Median of the QCs (or samples) the correction aligns to.
    pub mpv: f64,
    /// Median of the reference samples.
    pub mpv_reference: f64,
    /// Orders of the reference outliers.
    pub reference_outliers: Vec<f64>,
}

/// `OptimiseAndCorrectFeature`, `manual_outliers` holds the hand-flagged rows of the Manual method.
#[must_use]
pub fn optimise_and_correct_feature<Random: Rng>(
    config: &Config,
    roles: Roles<'_>,
    value: &[f64],
    manual_outliers: Option<&[bool]>,
    random: &mut Random,
) -> FeatureCorrection {
    let rows = value.len();
    let target_median = match config.within_batch_correction_mode {
        WithinBatchMode::Sample => numeric::median_omitnan(&select(value, roles.sample)),
        _ => numeric::median_omitnan(&select(value, roles.qc)),
    };
    let operator = if config.log_transformed_correction {
        Operator::Subtract
    } else {
        Operator::Divide
    };
    let qc: Vec<bool> = (0..rows)
        .map(|row| roles.qc[row] && !value[row].is_nan())
        .collect();
    let mut batches: Vec<i64> = roles.batch.to_vec();
    batches.sort_unstable();
    batches.dedup();
    let mut gamma = vec![f64::NAN; batches.len()];
    let mut epsilon = vec![f64::NAN; batches.len()];
    let mut cv_mse = vec![Vec::new(); batches.len()];
    let mut outliers: Vec<f64> = Vec::new();
    for (position, &batch) in batches.iter().enumerate() {
        let rows_in_batch: Vec<usize> = (0..rows)
            .filter(|&row| qc[row] && roles.batch[row] == batch)
            .collect();
        let order_in_batch: Vec<f64> = rows_in_batch.iter().map(|&row| roles.order[row]).collect();
        let value_in_batch: Vec<f64> = rows_in_batch.iter().map(|&row| value[row]).collect();
        let filtered = if config.outlier_detection_method == OutlierMethod::Manual {
            let mut filtered = Filtered::default();
            for (index, &row) in rows_in_batch.iter().enumerate() {
                if manual_outliers.is_some_and(|flags| flags[row]) {
                    filtered.outliers.push(order_in_batch[index]);
                } else {
                    filtered.order.push(order_in_batch[index]);
                    filtered.value.push(value_in_batch[index]);
                }
            }
            filtered
        } else {
            outlier_filter(
                &order_in_batch,
                &value_in_batch,
                config.outlier_detection_method,
                config.outlier_detection_ci,
            )
        };
        let default_epsilon = median_spacing(&filtered.order).powi(3) / 16.0;
        let smoothing = match config.within_batch_correction_mode {
            WithinBatchMode::Sample => Smoothing {
                gamma: GAMMA_SAMPLE,
                epsilon: default_epsilon,
                cv_mse: vec![],
                min_value: 0.0,
            },
            WithinBatchMode::Median => Smoothing {
                gamma: f64::NAN,
                epsilon: default_epsilon,
                cv_mse: vec![],
                min_value: 0.0,
            },
            WithinBatchMode::Linear => Smoothing {
                gamma: GAMMA_LINEAR,
                epsilon: default_epsilon,
                cv_mse: vec![],
                min_value: 0.0,
            },
            mode => {
                let lowest = match mode {
                    WithinBatchMode::SplineC2 => 2,
                    WithinBatchMode::SplineC4 => 4,
                    WithinBatchMode::SplineC6 => 6,
                    _ => 0,
                };
                let range: Vec<f64> = (lowest..=15).map(numeric::count).collect();
                optimise_csaps(
                    &filtered.order,
                    &filtered.value,
                    &range,
                    config.folds(),
                    config.qcrsc_mc_reps.max(1),
                    random,
                )
            }
        };
        gamma[position] = smoothing.gamma;
        epsilon[position] = smoothing.epsilon;
        cv_mse[position] = smoothing.cv_mse;
        outliers.extend(filtered.outliers);
    }
    let mut corrected = vec![f64::NAN; rows];
    let mut curve = vec![f64::NAN; rows];
    for (position, &batch) in batches.iter().enumerate() {
        let rows_in_batch: Vec<usize> =
            (0..rows).filter(|&row| roles.batch[row] == batch).collect();
        let pick = |source: &[f64]| {
            rows_in_batch
                .iter()
                .map(|&row| source[row])
                .collect::<Vec<f64>>()
        };
        let pick_flag = |source: &[bool]| {
            rows_in_batch
                .iter()
                .map(|&row| source[row])
                .collect::<Vec<bool>>()
        };
        let (batch_corrected, drift) = qcrsc3(
            &pick(roles.order),
            &pick(value),
            &pick_flag(&qc),
            &pick_flag(roles.sample),
            target_median,
            epsilon[position],
            gamma[position],
            &outliers,
            operator,
            config.outlier_replacement_strategy,
        );
        for ((row, batch_corrected), drift) in rows_in_batch.iter().zip(batch_corrected).zip(drift)
        {
            corrected[*row] = batch_corrected;
            curve[*row] = drift;
        }
    }
    for row in 0..rows {
        if roles.blank[row] {
            corrected[row] = value[row];
        }
    }
    FeatureCorrection {
        corrected,
        curve,
        gamma,
        epsilon,
        cv_mse,
        outliers,
        mpv: target_median,
        mpv_reference: f64::NAN,
        reference_outliers: Vec::new(),
    }
}

/// `OptimiseAndCorrectFeatureX`: within-batch correction, optional Reference or Sample alignment
/// and the Reference outlier pass.
#[must_use]
pub fn optimise_and_correct_feature_x<Random: Rng>(
    config: &Config,
    roles: Roles<'_>,
    value: &[f64],
    manual_outliers: Option<&[bool]>,
    random: &mut Random,
) -> FeatureCorrection {
    let mut result = optimise_and_correct_feature(config, roles, value, manual_outliers, random);
    let realign = |anchor: &[bool], random: &mut Random, corrected: &[f64]| {
        let mut second = config.clone();
        second.outlier_detection_method = OutlierMethod::None;
        second.within_batch_correction_mode = WithinBatchMode::Median;
        let anchored = Roles {
            qc: anchor,
            ..roles
        };
        optimise_and_correct_feature(&second, anchored, corrected, None, random).corrected
    };
    match config.between_batch_correction_mode {
        BetweenBatchMode::Qc => {}
        BetweenBatchMode::Reference => {
            result.corrected = realign(roles.reference, random, &result.corrected)
        }
        BetweenBatchMode::Sample => {
            result.corrected = realign(roles.sample, random, &result.corrected)
        }
    }
    let (reference_median, reference_outliers) = reference_outliers(
        &mut result.corrected,
        roles.order,
        roles.reference,
        config.outlier_replacement_strategy,
    );
    result.mpv_reference = reference_median;
    result.reference_outliers = reference_outliers;
    result
}

/// `REFoutlierX`: flags reference outliers with a robust line at 99 % and replaces them.
pub fn reference_outliers(
    corrected: &mut [f64],
    order: &[f64],
    reference: &[bool],
    replacement: OutlierReplacement,
) -> (f64, Vec<f64>) {
    let reference_value = select(corrected, reference);
    let reference_order = select(order, reference);
    let reference_median = numeric::median_includenan(&reference_value);
    let flagged = outlier_filter(
        &reference_order,
        &reference_value,
        OutlierMethod::Linear,
        0.99,
    )
    .outliers;
    for (row, corrected_value) in corrected.iter_mut().enumerate() {
        if flagged.contains(&order[row]) {
            match replacement {
                OutlierReplacement::Median => *corrected_value = reference_median,
                OutlierReplacement::NaN => *corrected_value = f64::NAN,
                OutlierReplacement::Ignore => {}
            }
        }
    }
    (reference_median, flagged)
}

fn select<Value: Copy>(values: &[Value], mask: &[bool]) -> Vec<Value> {
    values
        .iter()
        .zip(mask)
        .filter(|(_, keep)| **keep)
        .map(|(value, _)| *value)
        .collect()
}

/// A reproducible random generator for one feature, derived from a run seed.
#[must_use]
pub fn feature_rng(seed: u64, feature: usize) -> ChaCha8Rng {
    let mut random = ChaCha8Rng::seed_from_u64(seed);
    random.set_stream(u64::try_from(feature).unwrap_or(u64::MAX));
    random
}
