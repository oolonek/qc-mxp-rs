use std::sync::{Arc, atomic::Ordering};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use qcrsc::Config;
use qcrsc::correct::{self, Roles};
use qcrsc::forest::{self, DeltaCv, Pooled};
use qcrsc::pipeline::{self, Correction, FeatureReport, Progress};
use qcrsc::tidy::{Dataset, SampleType};

#[derive(Debug, thiserror::Error)]
#[error("{0} worker panicked")]
pub(crate) struct WorkerPanic(&'static str);

pub(crate) struct Job<Output> {
    pub(crate) progress: Arc<Progress>,
    pub(crate) started: Instant,
    pub(crate) total: usize,
    name: &'static str,
    handle: Option<JoinHandle<Output>>,
}

impl<Output: Send + 'static> Job<Output> {
    pub(crate) fn spawn(
        name: &'static str,
        total: usize,
        work: impl FnOnce(&Progress) -> Output + Send + 'static,
    ) -> Self {
        let started = Instant::now();
        let progress = Arc::new(Progress::default());
        let worker_progress = Arc::clone(&progress);
        let handle = thread::spawn(move || work(&worker_progress));
        Self {
            progress,
            started,
            total,
            name,
            handle: Some(handle),
        }
    }

    pub(crate) fn take_result(&mut self) -> Option<Result<Output, WorkerPanic>> {
        if !self.handle.as_ref()?.is_finished() {
            return None;
        }
        self.handle
            .take()
            .map(|handle| handle.join().map_err(|_| WorkerPanic(self.name)))
    }

    pub(crate) fn abort(&self) {
        self.progress.cancel.store(true, Ordering::Relaxed);
    }
}

impl<Output> Drop for Job<Output> {
    fn drop(&mut self) {
        self.progress.cancel.store(true, Ordering::Relaxed);
    }
}

pub(crate) struct Run {
    pub(crate) raw: Arc<Dataset>,
    pub(crate) before: Dataset,
    pub(crate) correction: Correction,
    pub(crate) before_reports: Vec<FeatureReport>,
    pub(crate) after_reports: Vec<FeatureReport>,
    pub(crate) config: Config,
}

pub(crate) fn correct_project(
    raw: Arc<Dataset>,
    keep: Arc<pipeline::PreFilter>,
    config: Config,
    bypass: bool,
    progress: &Progress,
) -> Option<Run> {
    let correction = pipeline::run_correction(&raw, &keep.keep, &config, bypass, progress)?;
    if progress.cancel.load(Ordering::Relaxed) {
        return None;
    }
    let before = pipeline::before_data(&raw, &correction, config.outlier_replacement_strategy);
    let before_reports = pipeline::feature_reports(&before, &config);
    let after_reports = pipeline::feature_reports(&correction.corrected, &config);
    (!progress.cancel.load(Ordering::Relaxed)).then_some(Run {
        raw,
        before,
        correction,
        before_reports,
        after_reports,
        config,
    })
}

pub(crate) struct Preview {
    pub(crate) values: Vec<f64>,
    pub(crate) curve: Vec<f64>,
    pub(crate) outliers: Vec<bool>,
    pub(crate) gamma: Vec<f64>,
    pub(crate) epsilon: Vec<f64>,
    pub(crate) cv_mse: Vec<Vec<f64>>,
    pub(crate) before_report: FeatureReport,
    pub(crate) after_report: FeatureReport,
}

pub(crate) fn preview(
    run: &Run,
    feature: usize,
    config: &Config,
    manual: Option<&[bool]>,
) -> Preview {
    let raw = &run.raw;
    let source = run.correction.source_features[feature];
    let column = &raw.values[source];
    let qc = raw.mask(SampleType::Qc);
    let sample = raw.sample_flag();
    let blank = raw.mask(SampleType::Blank);
    let reference = raw.mask(SampleType::Reference);
    let roles = Roles {
        order: &raw.order,
        batch: &raw.batch,
        qc: &qc,
        sample: &sample,
        blank: &blank,
        reference: &reference,
    };
    let mut rng = correct::feature_rng(
        config.random_seed.unwrap_or(pipeline::DEFAULT_SEED),
        feature,
    );
    let result = correct::optimise_and_correct_feature_x(
        config,
        roles,
        &pipeline::transform(column, config),
        manual,
        &mut rng,
    );
    let back = |value: f64| {
        if config.log_transformed_correction {
            10f64.powf(value)
        } else {
            value
        }
    };
    let outliers: Vec<_> = raw
        .order
        .iter()
        .map(|order| result.outliers.contains(order) || result.reference_outliers.contains(order))
        .collect();
    let mut one_feature = raw.with_features(&[source]);
    for (row, value) in one_feature.values[0]
        .iter_mut()
        .enumerate()
        .filter(|(row, _)| outliers[*row])
    {
        match config.outlier_replacement_strategy {
            qcrsc::config::OutlierReplacement::Ignore => {}
            qcrsc::config::OutlierReplacement::Median => {
                *value = back(if reference[row] {
                    result.mpv_reference
                } else {
                    result.mpv
                })
            }
            qcrsc::config::OutlierReplacement::NaN => *value = f64::NAN,
        }
    }
    let before_report = pipeline::feature_reports(&one_feature, config).remove(0);
    one_feature.values[0] = result.corrected.into_iter().map(back).collect();
    let after_report = pipeline::feature_reports(&one_feature, config).remove(0);
    let values = one_feature.values.pop().expect("one feature was selected");
    Preview {
        values,
        curve: result.curve.into_iter().map(back).collect(),
        outliers,
        gamma: result.gamma,
        epsilon: result.epsilon,
        cv_mse: result.cv_mse,
        before_report,
        after_report,
    }
}

pub(crate) struct Forest {
    pub(crate) rows: Vec<(usize, DeltaCv)>,
    pub(crate) pooled: Pooled,
}

pub(crate) fn forest(
    run: &Run,
    clean: &[bool],
    resamples: usize,
    progress: &Progress,
) -> Option<Forest> {
    let qc_rows: Vec<_> = run
        .before
        .sample_type
        .iter()
        .enumerate()
        .filter_map(|(row, role)| (*role == SampleType::Qc).then_some(row))
        .collect();
    let log_normal = run.config.log_transformed_correction;
    let mut rows = Vec::new();
    let mut before = vec![f64::NAN; qc_rows.len()];
    let mut after = vec![f64::NAN; qc_rows.len()];
    for (feature, _) in clean.iter().enumerate().filter(|(_, keep)| **keep) {
        if progress.cancel.load(Ordering::Relaxed) {
            return None;
        }
        for (position, &row) in qc_rows.iter().enumerate() {
            before[position] = run.before.values[feature][row];
            after[position] = run.correction.corrected.values[feature][row];
            if log_normal && (before[position] <= 0.0 || after[position] <= 0.0) {
                before[position] = f64::NAN;
            }
        }
        let mut rng = correct::feature_rng(
            run.config.random_seed.unwrap_or(pipeline::DEFAULT_SEED),
            feature,
        );
        let effect =
            forest::bootstrap_delta_cv(&before, &after, 0.05, log_normal, resamples, &mut rng);
        rows.push((feature, effect));
        progress.done.fetch_add(1, Ordering::Relaxed);
    }
    let pooled = forest::pooled(
        &rows
            .iter()
            .map(|(_, effect)| effect.mean_delta)
            .collect::<Vec<_>>(),
        0.05,
    );
    rows.sort_by(|(_, left), (_, right)| {
        right
            .mean_delta
            .is_finite()
            .cmp(&left.mean_delta.is_finite())
            .then_with(|| right.mean_delta.total_cmp(&left.mean_delta))
    });
    Some(Forest { rows, pooled })
}
