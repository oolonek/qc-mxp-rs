//! The QC:MXP project configuration, read and written in the original JSON layout.

use serde::{Deserialize, Serialize};

/// A configuration value outside the options QC:MXP accepts.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("'{value}' is not a valid {option}")]
pub struct UnknownOption {
    /// The setting being parsed.
    pub option: &'static str,
    /// The rejected text.
    pub value: String,
}

macro_rules! string_enum {
    ($(#[$attribute:meta])* $name:ident { $($(#[$variant_attribute:meta])* $variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$attribute])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name {
            $($(#[$variant_attribute])* #[serde(rename = $text)] $variant),+
        }

        impl $name {
            /// Every variant in display order.
            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// The label QC:MXP writes in its configuration file.
            #[must_use]
            pub const fn label(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str(self.label())
            }
        }

        impl std::str::FromStr for $name {
            type Err = UnknownOption;

            fn from_str(text: &str) -> Result<Self, Self::Err> {
                match text {
                    $($text => Ok(Self::$variant),)+
                    other => Err(UnknownOption { option: stringify!($name), value: other.to_owned() }),
                }
            }
        }
    };
}

string_enum! {
    /// How the missing-QC pre-filter combines batches.
    PreFilterMode {
        /// Percentage over all QCs of the data set.
        Complete => "Complete",
        /// Every batch must pass.
        EveryBatch => "EveryBatch",
        /// At least one batch must pass.
        AnyBatch => "AnyBatch",
        /// At least `MissingQCPreFilterBatchN` batches must pass.
        NBatch => "NBatch",
        /// Keep every feature.
        Disable => "Disable",
    }
}

string_enum! {
    /// QC outlier detection before the within-batch fit.
    OutlierMethod {
        /// No outlier detection.
        None => "None",
        /// Tukey fences at 1.5 IQR.
        Percentile => "Percentile",
        /// Robust line prediction interval.
        Linear => "Linear",
        /// Robust quadratic prediction interval.
        Quadratic => "Quadratic",
        /// Robust cubic prediction interval.
        Cubic => "Cubic",
        /// Outliers flagged by hand in the explorer.
        Manual => "Manual",
    }
}

string_enum! {
    /// What replaces a QC outlier in the corrected data.
    OutlierReplacement {
        /// Keep the corrected value.
        Ignore => "Ignore",
        /// The QC median.
        Median => "Median",
        /// A missing value.
        NaN => "NaN",
    }
}

string_enum! {
    /// The within-batch drift model.
    WithinBatchMode {
        /// Robust line through the study samples.
        Sample => "Sample",
        /// Batch QC median only, no drift.
        Median => "Median",
        /// Robust line through the QCs.
        Linear => "Linear",
        /// Cross-validated smoothing spline, γ in 0–15.
        Spline => "Spline",
        /// Smoothing spline constrained to γ ≥ 2.
        SplineC2 => "Spline-C2",
        /// Smoothing spline constrained to γ ≥ 4.
        SplineC4 => "Spline-C4",
        /// Smoothing spline constrained to γ ≥ 6.
        SplineC6 => "Spline-C6",
        /// Smoothing set by hand in the explorer.
        Manual => "Manual",
    }
}

string_enum! {
    /// The samples whose median aligns the batches.
    BetweenBatchMode {
        /// Pooled QCs.
        Qc => "QC",
        /// Long-term reference QCs.
        Reference => "Reference",
        /// Study samples.
        Sample => "Sample",
    }
}

string_enum! {
    /// Cross-validation used to choose the spline smoothing.
    CrossValidation {
        /// Three folds.
        ThreeFold => "3-Fold",
        /// Five folds.
        FiveFold => "5-Fold",
        /// Seven folds.
        SevenFold => "7-Fold",
        /// Leave one out.
        LeaveOut => "Leaveout",
    }
}

string_enum! {
    /// How the blank ratio is computed.
    BlankRatioMethod {
        /// Maximum blank over mean QC.
        Qc => "QC",
        /// Maximum blank over median sample.
        Median => "Median",
        /// Percentage of samples below the blank limit of quantification.
        Percentile => "Percentile",
    }
}

string_enum! {
    /// How the missing-sample cleaning filter combines batches.
    CleanMissingMode {
        /// Percentage over all samples.
        Complete => "Complete",
        /// Every batch must pass.
        EveryBatch => "EveryBatch",
        /// At least one batch must pass.
        AnyBatch => "AnyBatch",
    }
}

string_enum! {
    /// Which statistic the cleaning thresholds test.
    FilterBankMode {
        /// Statistics over the whole data set.
        Complete => "Complete",
        /// Median of the batch statistics.
        Median => "Median",
        /// Maximum of the batch statistics.
        Max => "Max",
        /// Minimum of the batch statistics.
        Min => "Min",
    }
}

string_enum! {
    /// Column scaling before PCA.
    ScaleMethod {
        /// Mean centring only.
        MeanCenter => "MeanCenter",
        /// Centring and unit variance.
        Autoscale => "Autoscale",
        /// Centring and division by the square root of the standard deviation.
        Paretoscale => "Paretoscale",
    }
}

string_enum! {
    /// Missing value imputation before PCA.
    ImputationMethod {
        /// k nearest feature columns.
        KnnColumn => "KNNcolumn",
        /// k nearest sample rows.
        KnnRow => "KNNrow",
        /// A fifth of the smallest value.
        Blank20 => "blank20",
    }
}

/// Every QC:MXP setting, field names as in the JSON configuration file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
#[allow(
    missing_docs,
    reason = "the field names are QC:MXP's own and documented by its cheat sheet"
)]
pub struct Config {
    pub working_directory: String,
    pub file_type: String,
    pub project_name: String,
    pub data_table: String,
    pub feature_table: String,
    #[serde(rename = "MissingQCPreFilterMode")]
    pub missing_qc_pre_filter_mode: PreFilterMode,
    #[serde(rename = "MissingQCPreFilterBatchN")]
    pub missing_qc_pre_filter_batch_n: i64,
    #[serde(rename = "MissingQCPreFilterPercentage")]
    pub missing_qc_pre_filter_percentage: f64,
    #[serde(rename = "LOQfilter")]
    pub loq_filter: bool,
    #[serde(rename = "RelativeLOQ")]
    pub relative_loq: f64,
    pub log_transformed_correction: bool,
    pub remove_zeros: bool,
    pub outlier_detection_method: OutlierMethod,
    #[serde(rename = "OutlierDetectionCI")]
    pub outlier_detection_ci: f64,
    pub outlier_replacement_strategy: OutlierReplacement,
    pub within_batch_correction_mode: WithinBatchMode,
    pub between_batch_correction_mode: BetweenBatchMode,
    #[serde(rename = "QCRSCcvMethod")]
    pub qcrsc_cv_method: CrossValidation,
    #[serde(rename = "QCRSCmcReps")]
    pub qcrsc_mc_reps: usize,
    pub blank_ratio_method: BlankRatioMethod,
    pub parallel_process: bool,
    pub corrected_file_suffix: String,
    pub clean_missing_sample_filter_mode: CleanMissingMode,
    pub clean_missing_sample_filter_percentage: f64,
    pub clean_filter_bank_mode: FilterBankMode,
    #[serde(rename = "CleanFilterOnQC")]
    pub clean_filter_on_qc: bool,
    #[serde(rename = "CleanFilterQCRSD")]
    pub clean_filter_qc_rsd: f64,
    #[serde(rename = "CleanFilterSampleRSD")]
    pub clean_filter_sample_rsd: f64,
    pub clean_filter_d_ratio: f64,
    pub clean_filter_blank_ratio: f64,
    pub clean_file_suffix: String,
    pub clean_log_transform: bool,
    pub clean_scale_method: ScaleMethod,
    pub clean_batch_norm: bool,
    pub clean_imputation_method: ImputationMethod,
    #[serde(rename = "CleanImputationK")]
    pub clean_imputation_k: usize,
    /// Seed for the Monte-Carlo cross-validation partitions, absent from QC:MXP files.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub random_seed: Option<u64>,
}

impl Default for Config {
    /// The defaults QC:MXP writes in `setDefaultConfig`.
    fn default() -> Self {
        Self {
            working_directory: String::new(),
            file_type: String::new(),
            project_name: String::new(),
            data_table: String::new(),
            feature_table: String::new(),
            missing_qc_pre_filter_mode: PreFilterMode::EveryBatch,
            missing_qc_pre_filter_batch_n: 0,
            missing_qc_pre_filter_percentage: 20.0,
            loq_filter: true,
            relative_loq: 1.2,
            log_transformed_correction: true,
            remove_zeros: true,
            outlier_detection_method: OutlierMethod::Percentile,
            outlier_detection_ci: 0.95,
            outlier_replacement_strategy: OutlierReplacement::NaN,
            within_batch_correction_mode: WithinBatchMode::Spline,
            between_batch_correction_mode: BetweenBatchMode::Qc,
            qcrsc_cv_method: CrossValidation::ThreeFold,
            qcrsc_mc_reps: 10,
            blank_ratio_method: BlankRatioMethod::Qc,
            parallel_process: true,
            corrected_file_suffix: "_QCRSC".to_owned(),
            clean_missing_sample_filter_mode: CleanMissingMode::EveryBatch,
            clean_missing_sample_filter_percentage: 20.0,
            clean_filter_bank_mode: FilterBankMode::Complete,
            clean_filter_on_qc: true,
            clean_filter_qc_rsd: 100.0,
            clean_filter_sample_rsd: 0.0,
            clean_filter_d_ratio: 100.0,
            clean_filter_blank_ratio: 100.0,
            clean_file_suffix: "_Clean".to_owned(),
            clean_log_transform: true,
            clean_scale_method: ScaleMethod::Autoscale,
            clean_batch_norm: false,
            clean_imputation_method: ImputationMethod::KnnColumn,
            clean_imputation_k: 3,
            random_seed: None,
        }
    }
}

impl Config {
    /// Reads a QC:MXP JSON configuration, missing keys take their defaults.
    ///
    /// # Errors
    /// Fails on malformed JSON or unknown option values.
    pub fn from_json(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }

    /// Writes the configuration as pretty JSON.
    ///
    /// # Errors
    /// Fails only if serialisation itself fails.
    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    /// Number of folds of the cross-validation, `None` for leave-one-out.
    #[must_use]
    pub const fn folds(&self) -> Option<usize> {
        match self.qcrsc_cv_method {
            CrossValidation::ThreeFold => Some(3),
            CrossValidation::FiveFold => Some(5),
            CrossValidation::SevenFold => Some(7),
            CrossValidation::LeaveOut => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_quick_demo_configuration() {
        let text = include_str!("../tests/fixtures/QuickDemoMetabolomicsData_Config.json");
        let config = Config::from_json(text).unwrap();
        assert_eq!(config.missing_qc_pre_filter_batch_n, 2);
        assert_eq!(config.within_batch_correction_mode, WithinBatchMode::Spline);
        assert_eq!(config.qcrsc_cv_method, CrossValidation::ThreeFold);
        assert_eq!(config.clean_imputation_method, ImputationMethod::KnnColumn);
        let round_trip = Config::from_json(&config.to_json().unwrap()).unwrap();
        assert_eq!(round_trip, config);
    }
}
