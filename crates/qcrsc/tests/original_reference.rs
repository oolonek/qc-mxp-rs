//! The port against the original QC:MXP Matlab code, run under GNU Octave by
//! `reference/octave/run_reference.m` on the QuickDemo data with leave-one-out cross-validation,
//! the deterministic configuration.

use std::path::{Path, PathBuf};

use qcrsc::pipeline::{self, Progress};
use qcrsc::{Config, Dataset};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn read_matrix(name: &str) -> Vec<Vec<f64>> {
    std::fs::read_to_string(fixture(name))
        .expect("fixture is readable")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            line.split(',')
                .map(|cell| cell.trim().parse::<f64>().unwrap_or(f64::NAN))
                .collect()
        })
        .collect()
}

fn agrees(ours: f64, theirs: f64, tolerance: f64) -> bool {
    (ours.is_nan() && theirs.is_nan())
        || (ours - theirs).abs() <= tolerance * theirs.abs().max(f64::MIN_POSITIVE)
}

#[test]
fn quick_demo_leave_out_matches_the_original() {
    let config = Config::from_json(
        &std::fs::read_to_string(fixture("QuickDemo_Leaveout_Config.json")).expect("config"),
    )
    .expect("valid configuration");
    let dataset = Dataset::from_xlsx(&fixture("QuickDemoMetabolomicsData.xlsx"), "Data", "Peak")
        .expect("workbook");
    let prefilter = pipeline::prefilter(&dataset, &config);
    let correction = pipeline::run_correction(
        &dataset,
        &prefilter.keep,
        &config,
        false,
        &Progress::default(),
    )
    .expect("not cancelled");
    let reports = pipeline::feature_reports(&correction.corrected, &config);

    let corrected = read_matrix("QuickDemo_Leaveout_Octave_Z.csv");
    let gamma = read_matrix("QuickDemo_Leaveout_Octave_gamma.csv");
    let outliers = read_matrix("QuickDemo_Leaveout_Octave_noutliers.csv");
    let stats = read_matrix("QuickDemo_Leaveout_Octave_stats.csv");
    assert_eq!(correction.corrected.values.len(), gamma.len());
    let complete = 2 * 11;
    for (feature, column) in correction.corrected.values.iter().enumerate() {
        for (row, value) in column.iter().enumerate() {
            assert!(
                agrees(*value, corrected[row][feature], 1e-12),
                "feature {feature} row {row}: {value} vs {}",
                corrected[row][feature]
            );
        }
        assert_eq!(
            correction.gamma[feature], gamma[feature],
            "γ of feature {feature}"
        );
        assert!(
            agrees(correction.outlier_count[feature], outliers[feature][0], 0.0),
            "outliers of feature {feature}"
        );
        let ours = &reports[feature].complete;
        let theirs = &stats[feature][complete..];
        for (name, value, reference) in [
            ("qcRSD", ours.qc_rsd, theirs[0]),
            ("qcRSD lower", ours.qc_rsd_lower, theirs[1]),
            ("qcRSD upper", ours.qc_rsd_upper, theirs[2]),
            ("sampleRSD", ours.sample_rsd, theirs[3]),
            ("refRSD", ours.ref_rsd, theirs[6]),
            ("dRatio", ours.d_ratio, theirs[7]),
            ("blankRatio", ours.blank_ratio, theirs[8]),
        ] {
            assert!(
                agrees(value, reference, 1e-9),
                "{name} of feature {feature}: {value} vs {reference}"
            );
        }
    }
}
