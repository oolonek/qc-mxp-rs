//! The whole-data-set workflow of the QC:MXP main window: missing-QC pre-filter, the correction
//! engine over every feature, the statistics tables and the cleaning filters.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use rayon::prelude::*;

use crate::config::{CleanMissingMode, Config, FilterBankMode, OutlierReplacement, PreFilterMode};
use crate::correct::{self, Roles};
use crate::numeric;
use crate::stats::{self, FeatureStats, StatsRoles};
use crate::tidy::{Dataset, SampleType, TidyError, format_number};

/// Values at or below zero become missing (`RemoveZeros`), then log10 when the correction is logged.
#[must_use]
pub fn transform(values: &[f64], config: &Config) -> Vec<f64> {
    values
        .iter()
        .map(|&value| {
            let value =
                if (config.remove_zeros || config.log_transformed_correction) && value <= 0.0 {
                    f64::NAN
                } else {
                    value
                };
            if config.log_transformed_correction {
                value.log10()
            } else {
                value
            }
        })
        .collect()
}

/// `LowerThanBlankAsNaN`: values below `threshold ×` the largest blank of their column become missing.
pub fn lower_than_blank_as_nan(values: &mut [f64], blanks: &[f64], threshold: f64) {
    if blanks.is_empty() {
        return;
    }
    let limit = threshold * numeric::max_omitnan(blanks);
    for value in values {
        if *value < limit {
            *value = f64::NAN;
        }
    }
}

/// The missing-QC pre-filter (`preQCRSCclean`).
#[derive(Debug, Clone, PartialEq)]
pub struct PreFilter {
    /// Batch numbers, the columns of `percent_missing`.
    pub batches: Vec<i64>,
    /// Percentage of missing QCs, one vector of batch values per feature.
    pub percent_missing: Vec<Vec<f64>>,
    /// Percentage of missing QCs over the whole data set per feature.
    pub total_percent_missing: Vec<f64>,
    /// Features that pass.
    pub keep: Vec<bool>,
    /// Batch count used by the `NBatch` mode after clamping.
    pub batch_n: i64,
}

/// Runs the missing-QC pre-filter. QCs at or below zero count as missing, and with `LOQfilter`
/// QCs below `RelativeLOQ ×` the batch's largest blank count as missing too.
#[must_use]
pub fn prefilter(dataset: &Dataset, config: &Config) -> PreFilter {
    let batches = dataset.batches();
    let has_qc = dataset.sample_type.contains(&SampleType::Qc);
    let has_blank = dataset.sample_type.contains(&SampleType::Blank);
    let qc_rows_of = |batch: i64| -> Vec<usize> {
        (0..dataset.rows())
            .filter(|&row| {
                dataset.sample_type[row] == SampleType::Qc && dataset.batch[row] == batch
            })
            .collect()
    };
    let blank_rows_of = |batch: i64| -> Vec<usize> {
        (0..dataset.rows())
            .filter(|&row| {
                dataset.sample_type[row] == SampleType::Blank && dataset.batch[row] == batch
            })
            .collect()
    };
    let total_qc = dataset
        .sample_type
        .iter()
        .filter(|kind| **kind == SampleType::Qc)
        .count();
    let mut percent_missing = Vec::with_capacity(dataset.values.len());
    let mut total_percent_missing = Vec::with_capacity(dataset.values.len());
    for column in &dataset.values {
        let mut per_batch = Vec::with_capacity(batches.len());
        let mut missing_total = 0usize;
        for &batch in &batches {
            let qc_rows = qc_rows_of(batch);
            let mut qc: Vec<f64> = qc_rows
                .iter()
                .map(|&row| {
                    if column[row] <= 0.0 {
                        f64::NAN
                    } else {
                        column[row]
                    }
                })
                .collect();
            if has_blank && config.loq_filter {
                let blanks: Vec<f64> = blank_rows_of(batch)
                    .iter()
                    .map(|&row| {
                        if column[row] <= 0.0 {
                            f64::NAN
                        } else {
                            column[row]
                        }
                    })
                    .collect();
                lower_than_blank_as_nan(&mut qc, &blanks, config.relative_loq);
            }
            let missing = qc.iter().filter(|value| value.is_nan()).count();
            missing_total += missing;
            per_batch.push(100.0 * numeric::count(missing) / numeric::count(qc.len()));
        }
        percent_missing.push(per_batch);
        total_percent_missing
            .push(100.0 * numeric::count(missing_total) / numeric::count(total_qc));
    }
    let threshold = config.missing_qc_pre_filter_percentage;
    let batch_count = i64::try_from(batches.len()).unwrap_or(i64::MAX);
    let mut required_batches = config.missing_qc_pre_filter_batch_n;
    let all_present = percent_missing.iter().flatten().all(|value| *value == 0.0);
    let keep: Vec<bool> = if !has_qc || all_present {
        vec![true; dataset.values.len()]
    } else {
        percent_missing
            .iter()
            .zip(&total_percent_missing)
            .map(|(per_batch, total)| {
                let passing = per_batch
                    .iter()
                    .filter(|value| **value <= threshold)
                    .count();
                match config.missing_qc_pre_filter_mode {
                    PreFilterMode::EveryBatch => passing == per_batch.len(),
                    PreFilterMode::AnyBatch => passing > 0,
                    PreFilterMode::Complete => *total <= threshold,
                    PreFilterMode::NBatch => {
                        i64::try_from(passing).unwrap_or(i64::MAX)
                            >= config.missing_qc_pre_filter_batch_n.min(batch_count)
                    }
                    PreFilterMode::Disable => true,
                }
            })
            .collect()
    };
    if has_qc && !all_present {
        required_batches = match config.missing_qc_pre_filter_mode {
            PreFilterMode::EveryBatch => batch_count,
            PreFilterMode::AnyBatch => 1,
            PreFilterMode::Complete => 0,
            PreFilterMode::NBatch => required_batches.min(batch_count),
            PreFilterMode::Disable => -1,
        };
    }
    PreFilter {
        batches,
        percent_missing,
        total_percent_missing,
        keep,
        batch_n: required_batches,
    }
}

/// The optional "drink me" step: non-blank values below `RelativeLOQ ×` their batch's largest blank
/// become missing, and features missing in every sample are dropped. Returns the dropped UIDs.
pub fn apply_blank_loq(dataset: &mut Dataset, relative_loq: f64) -> Vec<String> {
    for &batch in &dataset.batches() {
        let blank_rows: Vec<usize> = (0..dataset.rows())
            .filter(|&row| {
                dataset.batch[row] == batch && dataset.sample_type[row] == SampleType::Blank
            })
            .collect();
        let other_rows: Vec<usize> = (0..dataset.rows())
            .filter(|&row| {
                dataset.batch[row] == batch && dataset.sample_type[row] != SampleType::Blank
            })
            .collect();
        for column in &mut dataset.values {
            let blanks: Vec<f64> = blank_rows.iter().map(|&row| column[row]).collect();
            let mut others: Vec<f64> = other_rows.iter().map(|&row| column[row]).collect();
            lower_than_blank_as_nan(&mut others, &blanks, relative_loq);
            for (row, value) in other_rows.iter().zip(others) {
                column[*row] = value;
            }
        }
    }
    let sample = dataset.sample_flag();
    let keep: Vec<usize> = (0..dataset.values.len())
        .filter(|&feature| {
            dataset.values[feature]
                .iter()
                .zip(&sample)
                .any(|(value, is_sample)| *is_sample && !value.is_nan())
        })
        .collect();
    let dropped = (0..dataset.values.len())
        .filter(|feature| !keep.contains(feature))
        .map(|feature| dataset.features.uid[feature].clone())
        .collect();
    *dataset = dataset.with_features(&keep);
    dropped
}

/// Output of the correction engine for the features that passed the pre-filter.
#[derive(Debug, Clone)]
pub struct Correction {
    /// Corrected data, intensities back on their original scale.
    pub corrected: Dataset,
    /// Positions of the corrected features in the input data set.
    pub source_features: Vec<usize>,
    /// Batch numbers, the columns of `gamma` and `epsilon`.
    pub batches: Vec<i64>,
    /// γ per feature and batch.
    pub gamma: Vec<Vec<f64>>,
    /// ε per feature and batch.
    pub epsilon: Vec<Vec<f64>>,
    /// Smoothed cross-validation errors per feature and batch.
    pub cv_mse: Vec<Vec<Vec<f64>>>,
    /// QC outlier rows per feature.
    pub outliers: Vec<Vec<bool>>,
    /// Reference outlier rows per feature.
    pub reference_outliers: Vec<Vec<bool>>,
    /// Number of QC plus reference outliers per feature (`NaN` when bypassed).
    pub outlier_count: Vec<f64>,
    /// QC median per feature, original scale.
    pub mpv: Vec<f64>,
    /// Reference median per feature, original scale.
    pub mpv_reference: Vec<f64>,
    /// Drift curve per feature, original scale.
    pub curves: Vec<Vec<f64>>,
    /// Whether the engine was bypassed.
    pub bypassed: bool,
}

/// Progress and cancellation shared with a caller on another thread.
#[derive(Debug, Default)]
pub struct Progress {
    /// Features finished.
    pub done: AtomicUsize,
    /// Set to abort the run.
    pub cancel: AtomicBool,
}

/// Seed used when the configuration does not set one.
pub const DEFAULT_SEED: u64 = 0x5143_5253_4321;

/// Runs QCRSC on every feature of `dataset` that passed `keep`. Returns `None` when cancelled.
#[must_use]
pub fn run_correction(
    dataset: &Dataset,
    keep: &[bool],
    config: &Config,
    bypass: bool,
    progress: &Progress,
) -> Option<Correction> {
    let source_features: Vec<usize> = (0..dataset.values.len())
        .filter(|&feature| keep[feature])
        .collect();
    let mut corrected = dataset.with_features(&source_features);
    let batches = dataset.batches();
    let qc = dataset.mask(SampleType::Qc);
    let sample = dataset.sample_flag();
    let blank = dataset.mask(SampleType::Blank);
    let reference = dataset.mask(SampleType::Reference);
    let roles = Roles {
        order: &dataset.order,
        batch: &dataset.batch,
        qc: &qc,
        sample: &sample,
        blank: &blank,
        reference: &reference,
    };
    let seed = config.random_seed.unwrap_or(DEFAULT_SEED);
    let rows = dataset.rows();
    let back = |value: f64| {
        if config.log_transformed_correction {
            10f64.powf(value)
        } else {
            value
        }
    };
    let work = |(position, &feature): (usize, &usize)| -> Option<correct::FeatureCorrection> {
        if progress.cancel.load(Ordering::Relaxed) {
            return None;
        }
        let transformed = transform(&dataset.values[feature], config);
        let result = if bypass {
            let raw: Vec<f64> = if config.log_transformed_correction {
                dataset.values[feature]
                    .iter()
                    .map(|value| value.log10())
                    .collect()
            } else {
                dataset.values[feature].clone()
            };
            let pick = |mask: &[bool]| {
                raw.iter()
                    .zip(mask)
                    .filter(|(_, selected)| **selected)
                    .map(|(value, _)| *value)
                    .collect::<Vec<f64>>()
            };
            let (target_median, reference_median) = (
                numeric::median_includenan(&pick(&qc)),
                numeric::median_includenan(&pick(&reference)),
            );
            correct::FeatureCorrection {
                corrected: raw,
                curve: vec![f64::NAN; rows],
                gamma: vec![f64::NAN; batches.len()],
                epsilon: vec![f64::NAN; batches.len()],
                cv_mse: vec![Vec::new(); batches.len()],
                outliers: Vec::new(),
                mpv: target_median,
                mpv_reference: reference_median,
                reference_outliers: Vec::new(),
            }
        } else {
            let mut random = correct::feature_rng(seed, position);
            correct::optimise_and_correct_feature_x(config, roles, &transformed, None, &mut random)
        };
        progress.done.fetch_add(1, Ordering::Relaxed);
        Some(result)
    };
    let results: Vec<Option<correct::FeatureCorrection>> = if config.parallel_process {
        source_features.par_iter().enumerate().map(work).collect()
    } else {
        source_features.iter().enumerate().map(work).collect()
    };
    let results: Vec<correct::FeatureCorrection> = results.into_iter().collect::<Option<_>>()?;
    let flags = |orders: &[f64]| {
        dataset
            .order
            .iter()
            .map(|injection_order| orders.contains(injection_order))
            .collect::<Vec<bool>>()
    };
    let features = results.len();
    let mut values = Vec::with_capacity(features);
    let (mut gamma, mut epsilon, mut cv_mse) = (
        Vec::with_capacity(features),
        Vec::with_capacity(features),
        Vec::with_capacity(features),
    );
    let (mut outliers, mut reference_outliers, mut outlier_count) = (
        Vec::with_capacity(features),
        Vec::with_capacity(features),
        Vec::with_capacity(features),
    );
    let (mut target_medians, mut reference_medians, mut curves) = (
        Vec::with_capacity(features),
        Vec::with_capacity(features),
        Vec::with_capacity(features),
    );
    for result in results {
        values.push(result.corrected.iter().map(|&value| back(value)).collect());
        outlier_count.push(if bypass {
            f64::NAN
        } else {
            numeric::count(result.outliers.len() + result.reference_outliers.len())
        });
        outliers.push(flags(&result.outliers));
        reference_outliers.push(flags(&result.reference_outliers));
        target_medians.push(back(result.mpv));
        reference_medians.push(back(result.mpv_reference));
        curves.push(result.curve.iter().map(|&value| back(value)).collect());
        gamma.push(result.gamma);
        epsilon.push(result.epsilon);
        cv_mse.push(result.cv_mse);
    }
    corrected.values = values;
    Some(Correction {
        corrected,
        source_features,
        batches,
        gamma,
        epsilon,
        cv_mse,
        outliers,
        reference_outliers,
        outlier_count,
        mpv: target_medians,
        mpv_reference: reference_medians,
        curves,
        bypassed: bypass,
    })
}

/// Statistics for one feature: per batch and over the whole data set.
#[derive(Debug, Clone, PartialEq)]
pub struct FeatureReport {
    /// Statistics per batch, in batch order.
    pub per_batch: Vec<FeatureStats>,
    /// Statistics over every row, with `blank_ratio` replaced by the largest batch blank ratio.
    pub complete: FeatureStats,
    /// Mean of the batch blank ratios.
    pub blank_ratio_mean: f64,
    /// Median of the batch blank ratios.
    pub blank_ratio_median: f64,
}

/// `calcStats` of the main window for every feature of `data` (the corrected data, or the raw data
/// for the "before" view).
#[must_use]
pub fn feature_reports(data: &Dataset, config: &Config) -> Vec<FeatureReport> {
    let batches = data.batches();
    let qc = data.mask(SampleType::Qc);
    let sample = data.mask(SampleType::Sample);
    let blank = data.mask(SampleType::Blank);
    let reference = data.mask(SampleType::Reference);
    let in_batch: Vec<Vec<bool>> = batches
        .iter()
        .map(|&batch| {
            data.batch
                .iter()
                .map(|batch_label| *batch_label == batch)
                .collect()
        })
        .collect();
    let intersect = |left: &[bool], right: &[bool]| {
        left.iter()
            .zip(right)
            .map(|(left_flag, right_flag)| *left_flag && *right_flag)
            .collect::<Vec<bool>>()
    };
    let batch_roles: Vec<[Vec<bool>; 4]> = in_batch
        .iter()
        .map(|mask| {
            [
                intersect(&qc, mask),
                intersect(&sample, mask),
                intersect(&blank, mask),
                intersect(&reference, mask),
            ]
        })
        .collect();
    data.values
        .par_iter()
        .map(|column| {
            let transformed = transform(column, config);
            let compute = |roles: StatsRoles<'_>| {
                stats::calc_stats(
                    &transformed,
                    roles,
                    config.log_transformed_correction,
                    config.blank_ratio_method,
                    config.relative_loq,
                )
            };
            let per_batch: Vec<FeatureStats> = batch_roles
                .iter()
                .map(|[qc, sample, blank, reference]| {
                    compute(StatsRoles {
                        qc,
                        sample,
                        blank,
                        reference,
                    })
                })
                .collect();
            let mut complete = compute(StatsRoles {
                qc: &qc,
                sample: &sample,
                blank: &blank,
                reference: &reference,
            });
            let ratios: Vec<f64> = per_batch.iter().map(|batch| batch.blank_ratio).collect();
            complete.blank_ratio = ratios.iter().copied().fold(f64::NAN, matlab_max);
            FeatureReport {
                per_batch,
                complete,
                blank_ratio_mean: numeric::mean_omitnan(&ratios),
                blank_ratio_median: numeric::median_omitnan(&ratios),
            }
        })
        .collect()
}

/// Matlab `max` pairwise semantics: `NaN` only loses to numbers.
fn matlab_max(left: f64, right: f64) -> f64 {
    if left.is_nan() {
        right
    } else if right.is_nan() {
        left
    } else {
        left.max(right)
    }
}

/// The raw data with outliers treated as the correction did (`selectBatches`).
#[must_use]
pub fn before_data(
    raw: &Dataset,
    correction: &Correction,
    replacement: OutlierReplacement,
) -> Dataset {
    let mut before = raw.with_features(&correction.source_features);
    for (feature, column) in before.values.iter_mut().enumerate() {
        for (row, value) in column.iter_mut().enumerate() {
            let qc_outlier = correction.outliers[feature][row];
            let reference_outlier = correction.reference_outliers[feature][row];
            match replacement {
                OutlierReplacement::Ignore => {}
                OutlierReplacement::Median => {
                    if qc_outlier {
                        *value = correction.mpv[feature];
                    }
                    if reference_outlier {
                        *value = correction.mpv_reference[feature];
                    }
                }
                OutlierReplacement::NaN => {
                    if qc_outlier || reference_outlier {
                        *value = f64::NAN;
                    }
                }
            }
        }
    }
    before
}

/// Cleaning thresholds of the filter bank. A threshold of 100 disables the QC-RSD, D-ratio and blank
/// ratio filters, as on the QC:MXP knobs.
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(missing_docs, reason = "mirrors the QC:MXP knobs")]
pub struct CleanSettings {
    pub enabled: bool,
    pub qc_rsd: f64,
    pub sample_rsd: f64,
    pub d_ratio: f64,
    pub blank_ratio: f64,
    pub bank_mode: FilterBankMode,
    pub filter_on_qc: bool,
    pub missing_mode: CleanMissingMode,
    pub missing_percent: f64,
}

impl CleanSettings {
    /// Settings from a configuration.
    #[must_use]
    pub const fn from_config(config: &Config) -> Self {
        Self {
            enabled: true,
            qc_rsd: config.clean_filter_qc_rsd,
            sample_rsd: config.clean_filter_sample_rsd,
            d_ratio: config.clean_filter_d_ratio,
            blank_ratio: config.clean_filter_blank_ratio,
            bank_mode: config.clean_filter_bank_mode,
            filter_on_qc: config.clean_filter_on_qc,
            missing_mode: config.clean_missing_sample_filter_mode,
            missing_percent: config.clean_missing_sample_filter_percentage,
        }
    }
}

/// Which features survive cleaning (`selectcleanPeaks`).
#[derive(Debug, Clone, PartialEq)]
pub struct CleanSelection {
    /// Features passing the missing-sample filter.
    pub enough_samples: Vec<bool>,
    /// Features passing every filter.
    pub clean: Vec<bool>,
}

/// Applies the cleaning filters to the statistics of the corrected data.
#[must_use]
pub fn select_clean(
    data: &Dataset,
    reports: &[FeatureReport],
    settings: &CleanSettings,
) -> CleanSelection {
    let disabled = |threshold: f64| {
        if threshold >= 100.0 {
            20000.0
        } else {
            threshold
        }
    };
    let (qc_limit, sample_limit, d_limit, blank_limit) = if settings.enabled {
        (
            disabled(settings.qc_rsd),
            settings.sample_rsd,
            disabled(settings.d_ratio),
            disabled(settings.blank_ratio),
        )
    } else {
        (20000.0, 0.0, 20000.0, 20000.0)
    };
    let floor_blank = |value: f64| {
        if value.is_nan() || value < 0.1 {
            0.1
        } else {
            value
        }
    };
    let batches = data.batches();
    let sample_rows: Vec<usize> = (0..data.rows())
        .filter(|&row| {
            data.sample_type[row] != SampleType::Qc
                && data.sample_type[row] != SampleType::Blank
                && data.sample_type[row] != SampleType::Reference
        })
        .collect();
    let any_missing = data
        .values
        .iter()
        .any(|column| sample_rows.iter().any(|&row| column[row].is_nan()));
    let batch_rows: Vec<Vec<usize>> = batches
        .iter()
        .map(|&batch| {
            sample_rows
                .iter()
                .copied()
                .filter(|&row| data.batch[row] == batch)
                .collect()
        })
        .collect();
    let enough_samples: Vec<bool> = data
        .values
        .iter()
        .map(|column| {
            if !any_missing {
                return true;
            }
            let missing = |subset: &[usize]| {
                100.0 * numeric::count(subset.iter().filter(|&&row| column[row].is_nan()).count())
                    / numeric::count(subset.len())
            };
            let total = missing(&sample_rows) <= settings.missing_percent;
            if batches.len() == 1 {
                return total;
            }
            let per_batch: Vec<bool> = batch_rows
                .iter()
                .map(|rows| missing(rows) <= settings.missing_percent)
                .collect();
            match settings.missing_mode {
                CleanMissingMode::EveryBatch => per_batch.iter().all(|pass| *pass),
                CleanMissingMode::AnyBatch => per_batch.iter().any(|pass| *pass),
                CleanMissingMode::Complete => total,
            }
        })
        .collect();
    let clean = reports
        .iter()
        .zip(&enough_samples)
        .map(|(report, enough)| {
            let combine = |values: Vec<f64>| -> f64 {
                match settings.bank_mode {
                    FilterBankMode::Complete => f64::NAN,
                    FilterBankMode::Median => numeric::median_omitnan(&values),
                    FilterBankMode::Max => values.iter().copied().fold(f64::NAN, matlab_max),
                    FilterBankMode::Min => {
                        values.iter().copied().fold(f64::NAN, |minimum, value| {
                            if minimum.is_nan() {
                                value
                            } else if value.is_nan() {
                                minimum
                            } else {
                                minimum.min(value)
                            }
                        })
                    }
                }
            };
            let pick = |get: fn(&FeatureStats) -> f64, complete: f64| {
                if settings.bank_mode == FilterBankMode::Complete {
                    complete
                } else {
                    combine(report.per_batch.iter().map(get).collect())
                }
            };
            let (qc_rsd, mut sample_rsd, d_ratio, blank_ratio) = if settings.filter_on_qc {
                (
                    pick(|stats| stats.qc_rsd, report.complete.qc_rsd),
                    pick(|stats| stats.sample_rsd, report.complete.sample_rsd),
                    pick(|stats| stats.d_ratio, report.complete.d_ratio),
                    if settings.bank_mode == FilterBankMode::Complete {
                        floor_blank(report.complete.blank_ratio)
                    } else {
                        combine(
                            report
                                .per_batch
                                .iter()
                                .map(|stats| floor_blank(stats.blank_ratio))
                                .collect(),
                        )
                    },
                )
            } else {
                (
                    report.complete.ref_rsd,
                    report.complete.sample_rsd,
                    report.complete.d_ratio,
                    floor_blank(report.complete.blank_ratio),
                )
            };
            if sample_rsd.is_nan() {
                sample_rsd = 0.0;
            }
            qc_rsd < qc_limit
                && sample_rsd >= sample_limit
                && d_ratio < d_limit
                && blank_ratio < blank_limit
                && *enough
        })
        .collect();
    CleanSelection {
        enough_samples,
        clean,
    }
}

/// Writes the extended Feature table (QC:MXP's `FeatureXL`) as CSV.
///
/// # Errors
/// Fails when the file cannot be written.
pub fn write_feature_report(
    path: &Path,
    correction: &Correction,
    reports: &[FeatureReport],
    clean: Option<&[bool]>,
) -> Result<(), TidyError> {
    let write_error = |message: String| TidyError::Read {
        path: path.display().to_string(),
        message,
    };
    let features = &correction.corrected.features;
    let mut writer =
        csv::Writer::from_path(path).map_err(|error| write_error(error.to_string()))?;
    let batch_columns = |prefix: &str| {
        correction
            .batches
            .iter()
            .map(|batch| format!("{prefix}B{batch}"))
            .collect::<Vec<_>>()
    };
    let mut header = vec!["UID".to_owned(), "Name".to_owned()];
    header.extend(features.extra.iter().map(|(name, _)| name.clone()));
    header.extend(
        correction
            .batches
            .iter()
            .map(|batch| format!("gammaB{batch}")),
    );
    header.push("NumOfQCoutliers".to_owned());
    for (name, _) in STAT_COLUMNS {
        header.extend(batch_columns(name));
        header.push((*name).to_owned());
    }
    header.extend(["blankRatioMean".to_owned(), "blankRatioMedian".to_owned()]);
    if clean.is_some() {
        header.push("cleanPeaks".to_owned());
    }
    writer
        .write_record(&header)
        .map_err(|error| write_error(error.to_string()))?;
    for (feature, report) in reports.iter().enumerate() {
        let mut record = vec![
            features.uid[feature].clone(),
            features.name[feature].clone(),
        ];
        record.extend(
            features
                .extra
                .iter()
                .map(|(_, values)| values[feature].clone()),
        );
        record.extend(
            correction.gamma[feature]
                .iter()
                .map(|value| format_number(*value)),
        );
        record.push(format_number(correction.outlier_count[feature]));
        for (_, get) in STAT_COLUMNS {
            record.extend(
                report
                    .per_batch
                    .iter()
                    .map(|stats| format_number(get(stats))),
            );
            record.push(format_number(get(&report.complete)));
        }
        record.push(format_number(report.blank_ratio_mean));
        record.push(format_number(report.blank_ratio_median));
        if let Some(clean) = clean {
            record.push(u8::from(clean[feature]).to_string());
        }
        writer
            .write_record(&record)
            .map_err(|error| write_error(error.to_string()))?;
    }
    writer
        .flush()
        .map_err(|error| write_error(error.to_string()))
}

/// Reads one statistic of a [`FeatureStats`].
pub type StatAccessor = fn(&FeatureStats) -> f64;

/// Statistic columns of the Feature report, QC:MXP names and accessors.
pub const STAT_COLUMNS: &[(&str, StatAccessor)] = &[
    ("qcRSD", |stats| stats.qc_rsd),
    ("qcRSDlower95CI", |stats| stats.qc_rsd_lower),
    ("qcRSDupper95CI", |stats| stats.qc_rsd_upper),
    ("sampleRSD", |stats| stats.sample_rsd),
    ("sampleRSDlower95CI", |stats| stats.sample_rsd_lower),
    ("sampleRSDupper95CI", |stats| stats.sample_rsd_upper),
    ("refRSD", |stats| stats.ref_rsd),
    ("refRSDlower95CI", |stats| stats.ref_rsd_lower),
    ("refRSDupper95CI", |stats| stats.ref_rsd_upper),
    ("dRatio", |stats| stats.d_ratio),
    ("blankRatio", |stats| stats.blank_ratio),
    ("sampleMissingPerc", |stats| stats.sample_missing_percent),
    ("qcMissingPerc", |stats| stats.qc_missing_percent),
];
