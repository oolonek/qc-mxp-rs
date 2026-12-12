//! Preprocessing and principal component analysis of the cleaned data, ports of
//! `PCApreprocessing.m`, `batchScale.m`, `incrementalKNNimpute.m` and `qcrscPCA.m`.

use nalgebra::DMatrix;

use crate::config::{ImputationMethod, ScaleMethod};
use crate::numeric;
use crate::tidy::{Dataset, SampleType};

/// Columns of a matrix, one vector of row values per column.
pub type Columns = Vec<Vec<f64>>;

/// Reasons the PCA cannot be computed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PcaError {
    /// No feature survived cleaning.
    #[error("no clean feature to analyse")]
    NoFeatures,
    /// Fewer than two study samples.
    #[error("the PCA needs at least two study samples")]
    TooFewSamples,
    /// Missing values remain after imputation.
    #[error("{0} missing values could not be imputed")]
    Unimputed(usize),
}

/// Options of the PCA preprocessing.
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(missing_docs, reason = "named after the QC:MXP options")]
pub struct PcaOptions {
    pub remove_zeros: bool,
    pub imputation: ImputationMethod,
    pub log_transform: bool,
    pub scale: ScaleMethod,
    pub k: usize,
    pub batch_scale: bool,
}

/// `knnimpute(data, k)` with observations as columns: a missing value takes the inverse-distance
/// weighted mean of the `k` nearest columns that have a value in that row. Distances are Euclidean
/// over the rows both columns share, scaled up to the full row count.
#[must_use]
pub fn knn_impute(columns: &Columns, neighbour_count: usize) -> Columns {
    let rows = columns.first().map_or(0, Vec::len);
    let mut imputed = columns.clone();
    let distance = |left: &[f64], right: &[f64]| -> f64 {
        let (mut sum, mut shared) = (0.0, 0usize);
        for (left_value, right_value) in left.iter().zip(right) {
            if !left_value.is_nan() && !right_value.is_nan() {
                sum += (left_value - right_value).powi(2);
                shared += 1;
            }
        }
        if shared == 0 {
            f64::INFINITY
        } else {
            (sum * numeric::count(rows) / numeric::count(shared)).sqrt()
        }
    };
    for (target, column) in columns.iter().enumerate() {
        if !column.iter().any(|value| value.is_nan()) {
            continue;
        }
        let mut neighbours: Vec<(f64, usize)> = columns
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != target)
            .map(|(other, values)| (distance(column, values), other))
            .filter(|(distance, _)| distance.is_finite())
            .collect();
        neighbours.sort_by(|left, right| left.0.total_cmp(&right.0));
        for row in 0..rows {
            if !column[row].is_nan() {
                continue;
            }
            let donors: Vec<(f64, f64)> = neighbours
                .iter()
                .filter_map(|&(distance, other)| {
                    let value = columns[other][row];
                    (!value.is_nan()).then_some((distance, value))
                })
                .take(neighbour_count)
                .collect();
            if donors.is_empty() {
                continue;
            }
            let exact: Vec<f64> = donors
                .iter()
                .filter(|(distance, _)| *distance == 0.0)
                .map(|(_, value)| *value)
                .collect();
            imputed[target][row] = if exact.is_empty() {
                let total: f64 = donors.iter().map(|(distance, _)| 1.0 / distance).sum();
                donors
                    .iter()
                    .map(|(distance, value)| value / distance)
                    .sum::<f64>()
                    / total
            } else {
                numeric::mean(&exact)
            };
        }
    }
    imputed
}

fn transpose(columns: &Columns) -> Columns {
    let rows = columns.first().map_or(0, Vec::len);
    (0..rows)
        .map(|row| columns.iter().map(|column| column[row]).collect())
        .collect()
}

fn fill_with_mean(columns: &mut Columns, mask: &[bool]) {
    for column in columns {
        let mean = numeric::mean_omitnan(
            &column
                .iter()
                .zip(mask)
                .filter(|(_, selected)| **selected)
                .map(|(value, _)| *value)
                .collect::<Vec<_>>(),
        );
        for (value, selected) in column.iter_mut().zip(mask) {
            if *selected && value.is_nan() {
                *value = mean;
            }
        }
    }
}

fn scale(
    columns: &mut Columns,
    sample: &[bool],
    batch: &[i64],
    method: ScaleMethod,
    per_batch: bool,
) {
    let groups: Vec<Vec<usize>> = if per_batch {
        let mut batches = batch.to_vec();
        batches.sort_unstable();
        batches.dedup();
        batches
            .iter()
            .map(|&batch_label| {
                (0..batch.len())
                    .filter(|&row| batch[row] == batch_label)
                    .collect()
            })
            .collect()
    } else {
        vec![(0..batch.len()).collect()]
    };
    for column in columns {
        for rows in &groups {
            let reference: Vec<f64> = rows
                .iter()
                .filter(|&&row| sample[row])
                .map(|&row| column[row])
                .collect();
            let present: Vec<f64> = numeric::present(&reference).collect();
            let centre = numeric::mean(&present);
            let spread = numeric::std_dev(&present);
            let divisor = match method {
                ScaleMethod::Autoscale => spread,
                ScaleMethod::Paretoscale => spread.sqrt(),
                ScaleMethod::MeanCenter => 1.0,
            };
            for &row in rows {
                column[row] = (column[row] - centre) / divisor;
            }
        }
    }
}

/// `PCApreprocessing` on the clean features of `data`, returns the processed columns.
#[must_use]
pub fn preprocess(data: &Dataset, clean: &[bool], options: &PcaOptions) -> Columns {
    let qc = data.mask(SampleType::Qc);
    let sample = data.sample_flag();
    let blank = data.mask(SampleType::Blank);
    let reference = data.mask(SampleType::Reference);
    let mut columns: Columns = data
        .values
        .iter()
        .zip(clean)
        .filter(|(_, keep)| **keep)
        .map(|(column, _)| column.clone())
        .collect();
    if options.remove_zeros {
        for value in columns.iter_mut().flatten() {
            if *value == 0.0 {
                *value = f64::NAN;
            }
        }
    }
    for column in &mut columns {
        let blank_values: Vec<f64> = column
            .iter()
            .zip(&blank)
            .filter(|(_, is_blank)| **is_blank)
            .map(|(value, _)| *value)
            .collect();
        let blank_mean = numeric::mean_omitnan(&blank_values);
        let tenth_of_min = numeric::min_omitnan(column) * 0.1;
        for (value, is_blank) in column.iter_mut().zip(&blank) {
            if *is_blank && value.is_nan() {
                *value = if blank_mean.is_nan() {
                    tenth_of_min
                } else {
                    blank_mean
                };
            }
        }
    }
    let log_transform = |columns: &mut Columns| {
        for value in columns.iter_mut().flatten() {
            *value = if *value == 0.0 {
                f64::NAN
            } else {
                value.log10()
            };
        }
    };
    match options.imputation {
        ImputationMethod::KnnColumn => {
            if options.log_transform {
                log_transform(&mut columns);
            }
            scale(
                &mut columns,
                &sample,
                &data.batch,
                options.scale,
                options.batch_scale,
            );
            fill_with_mean(&mut columns, &qc);
            fill_with_mean(&mut columns, &reference);
            columns = knn_impute(&columns, options.k);
        }
        ImputationMethod::KnnRow => {
            if options.log_transform {
                log_transform(&mut columns);
            }
            scale(
                &mut columns,
                &sample,
                &data.batch,
                options.scale,
                options.batch_scale,
            );
            for mask in [&qc, &reference] {
                let selected: Vec<usize> = (0..data.rows()).filter(|&row| mask[row]).collect();
                let subset: Columns = columns
                    .iter()
                    .map(|column| selected.iter().map(|&row| column[row]).collect())
                    .collect();
                let filled = knn_impute(&transpose(&subset), options.k);
                for (position, &row) in selected.iter().enumerate() {
                    for (feature, column) in columns.iter_mut().enumerate() {
                        column[row] = filled[position][feature];
                    }
                }
            }
            fill_with_mean(&mut columns, &qc);
            fill_with_mean(&mut columns, &reference);
            columns = transpose(&knn_impute(&transpose(&columns), options.k));
        }
        ImputationMethod::Blank20 => {
            fill_with_mean(&mut columns, &qc);
            fill_with_mean(&mut columns, &reference);
            for column in &mut columns {
                let tenth_of_min = numeric::min_omitnan(column) * 0.1;
                for value in column.iter_mut() {
                    if value.is_nan() {
                        *value = tenth_of_min;
                    }
                }
            }
            if options.log_transform {
                log_transform(&mut columns);
            }
            scale(
                &mut columns,
                &sample,
                &data.batch,
                options.scale,
                options.batch_scale,
            );
        }
    }
    columns
}

/// Result of `qcrscPCA`.
#[derive(Debug, Clone, PartialEq)]
pub struct PcaModel {
    /// Scores of every row, one vector per component.
    pub scores: Columns,
    /// Loadings, one vector of feature weights per component.
    pub loadings: Columns,
    /// Variance of each component over the study samples.
    pub latent: Vec<f64>,
    /// Percentage of variance explained per component.
    pub explained: Vec<f64>,
    /// Variance of the QC scores per component.
    pub qc_variance: Vec<f64>,
    /// `100 √(QC variance / latent)` per component.
    pub d_ratio: Vec<f64>,
    /// Cumulative explained variance.
    pub cumulative_explained: Vec<f64>,
    /// Measurement precision quotient over all components.
    pub mpq: f64,
    /// Measurement precision quotient over the components explaining 95 % of the variance.
    pub mpq95: f64,
}

/// `qcrscPCA`: preprocessing then PCA fitted on the study samples and applied to every row.
///
/// # Errors
/// Fails when no feature is clean, fewer than two samples exist or imputation leaves gaps.
pub fn pca(data: &Dataset, clean: &[bool], options: &PcaOptions) -> Result<PcaModel, PcaError> {
    let columns = preprocess(data, clean, options);
    if columns.is_empty() {
        return Err(PcaError::NoFeatures);
    }
    let sample = data.sample_flag();
    let qc = data.mask(SampleType::Qc);
    let sample_rows: Vec<usize> = (0..data.rows()).filter(|&row| sample[row]).collect();
    if sample_rows.len() < 2 {
        return Err(PcaError::TooFewSamples);
    }
    let missing = sample_rows
        .iter()
        .flat_map(|&row| columns.iter().map(move |column| column[row]))
        .filter(|value| value.is_nan())
        .count();
    if missing > 0 {
        return Err(PcaError::Unimputed(missing));
    }
    let features = columns.len();
    let means: Vec<f64> = columns
        .iter()
        .map(|column| {
            numeric::mean(
                &sample_rows
                    .iter()
                    .map(|&row| column[row])
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    let centred = DMatrix::from_fn(sample_rows.len(), features, |row, feature| {
        columns[feature][sample_rows[row]] - means[feature]
    });
    let svd = centred.svd(false, true);
    let Some(right_vectors_transposed) = svd.v_t else {
        return Err(PcaError::NoFeatures);
    };
    let components = (sample_rows.len() - 1)
        .min(features)
        .min(right_vectors_transposed.nrows());
    let degrees = numeric::count(sample_rows.len() - 1);
    let mut order: Vec<usize> = (0..svd.singular_values.len()).collect();
    order.sort_by(|&left, &right| svd.singular_values[right].total_cmp(&svd.singular_values[left]));
    let mut loadings: Columns = Vec::with_capacity(components);
    let mut latent = Vec::with_capacity(components);
    for &component in order.iter().take(components) {
        let mut weights: Vec<f64> = right_vectors_transposed
            .row(component)
            .iter()
            .copied()
            .collect();
        let largest = weights.iter().copied().fold(0.0_f64, |best, weight| {
            if weight.abs() > best.abs() {
                weight
            } else {
                best
            }
        });
        if largest < 0.0 {
            for weight in &mut weights {
                *weight = -*weight;
            }
        }
        loadings.push(weights);
        latent.push(svd.singular_values[component].powi(2) / degrees);
    }
    let total: f64 = latent.iter().sum();
    let explained: Vec<f64> = latent.iter().map(|value| 100.0 * value / total).collect();
    let scores: Columns = loadings
        .iter()
        .map(|weights| {
            (0..data.rows())
                .map(|row| {
                    columns
                        .iter()
                        .zip(weights)
                        .map(|(column, weight)| column[row] * weight)
                        .sum()
                })
                .collect()
        })
        .collect();
    let qc_variance: Vec<f64> = scores
        .iter()
        .map(|score| {
            numeric::variance(
                &numeric::present(
                    &score
                        .iter()
                        .zip(&qc)
                        .filter(|(_, is_qc)| **is_qc)
                        .map(|(value, _)| *value)
                        .collect::<Vec<_>>(),
                )
                .collect::<Vec<_>>(),
            )
        })
        .collect();
    let d_ratio = qc_variance
        .iter()
        .zip(&latent)
        .map(|(qc_spread, sample_spread)| 100.0 * (qc_spread / sample_spread).sqrt())
        .collect();
    let cumulative_explained: Vec<f64> = explained
        .iter()
        .scan(0.0, |sum, value| {
            *sum += value;
            Some(*sum)
        })
        .collect();
    let cumulative_qc: Vec<f64> = qc_variance
        .iter()
        .scan(0.0, |sum, value| {
            *sum += value;
            Some(*sum)
        })
        .collect();
    let cumulative_latent: Vec<f64> = latent
        .iter()
        .scan(0.0, |sum, value| {
            *sum += value;
            Some(*sum)
        })
        .collect();
    let cumulative_precision_quotient: Vec<f64> = cumulative_qc
        .iter()
        .zip(&cumulative_latent)
        .map(|(qc_spread, sample_spread)| 100.0 * (qc_spread / sample_spread).sqrt())
        .collect();
    let precision_quotient = 100.0 * (qc_variance.iter().sum::<f64>() / total).sqrt();
    let first_above = cumulative_explained.iter().position(|value| *value > 95.0);
    let precision_quotient_at_threshold = match first_above {
        Some(0) | None => precision_quotient,
        Some(position) => cumulative_precision_quotient[position - 1],
    };
    Ok(PcaModel {
        scores,
        loadings,
        latent,
        explained,
        qc_variance,
        d_ratio,
        cumulative_explained,
        mpq: precision_quotient,
        mpq95: precision_quotient_at_threshold,
    })
}
