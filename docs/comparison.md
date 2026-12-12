# Comparison with the original QC:MXP

The question is whether `qcrsc` gives the same answers as QC:MXP on the same data and configuration. No Matlab licence was available, so the original Matlab functions were run under GNU Octave.

## Setup

| item | version |
|---|---|
| original code | [`broadhurstdavid/QC-MXP@a592f9cd`](https://github.com/broadhurstdavid/QC-MXP/tree/a592f9cd), `mlapp/src/*.m` |
| Octave | GNU Octave 10.3.0 (conda-forge), Octave Forge `splines` 1.3.5 for `csaps` |
| port | this repository, `qcmxp` release build |
| data | QuickDemo (QC:MXP `testdata`, 104 injections, 60 features, 2 batches, 18 QC, 6 Reference, 8 Blank), *Pseudomonas* `mapp_batch_00149` (25 injections, 3296 features, 1 batch, 8 QC, 5 Blank, 12 Sample) |

[`reference/octave/run_reference.m`](../reference/octave/run_reference.m) reproduces what the app does when the engine runs. That covers the pre-filter of `preQCRSCclean`, the serial loop of `optimiseAndCorrectTable` over `OptimiseAndCorrectFeatureX`, and the per-batch and complete `calcStats` with the complete blank ratio forced to the largest batch ratio. The original functions run unmodified, except `OutlierFilter.m` and `calcStats.m`, whose `arguments` blocks Octave cannot parse. Their copies in `reference/octave/adapted` replace the block with name-value parsing and keep the same defaults.

Octave lacks some Matlab toolbox functions. The stand-ins in `reference/octave/shims` follow the MathWorks documentation:

| function | stand-in | effect on the comparison |
|---|---|---|
| `csaps(x,y,p,xx)` | Octave Forge `csaps` for the fit, evaluated on the end cubic pieces | Octave Forge extrapolates linearly beyond the outer QCs. Matlab evaluates the ppform with `fnval`, which extends the end cubic pieces, and the [`csaps` page](https://www.mathworks.com/help/curvefit/csaps.html) says `fnxtr` is needed for anything else. The stand-in drops the linear extension pieces. |
| `smoothdata(x,'gaussian',7)` | Gaussian kernel with standard deviation window/5, truncated at the edges, NaN omitted | fixed formula |
| `chi2inv`, `tinv` | `gammaincinv`, `betaincinv` | checked against tabulated values |
| `crossval('mse',…,'kfold',k,'mcreps',m)` | random balanced k-fold partitions, sum of squared errors over n, averaged over repetitions | the random partitions come from Octave's generator, so Monte-Carlo runs are compared statistically |
| `fit(…,'polyN','Robust','Bisquare')`, `predint` | bisquare IRLS with leverage-adjusted residuals and MAD/0.6745 scale, Student t interval | used only for Reference outliers (`REFoutlierX`, linear at 99 %). The Curve Fitting Toolbox source is not public, so this part compares two implementations of the same documented algorithm |
| `max(…,'omitnan')` | Octave `max`, which already omits NaN | none |

## Deterministic configuration

Leave-one-out cross-validation has no random partitions, so both implementations must give the same numbers. The QC:MXP QuickDemo configuration and the default configuration were used with `QCRSCcvMethod = Leaveout`.

| quantity | QuickDemo | *Pseudomonas* |
|---|---|---|
| pre-filter decisions | 60/60 identical | 3296/3296 identical (656 kept) |
| γ per feature and batch | 120/120 identical | 656/656 identical |
| QC plus Reference outlier counts | 60/60 identical | 656/656 identical |
| corrected intensities, largest relative difference | 6.3 × 10⁻¹⁵ (6100 values) | 4.3 × 10⁻¹⁵ (11752 values) |
| missing-value pattern of the corrected data | identical | identical |
| qcRSD, sampleRSD, refRSD, D-ratio, blank ratio, largest relative difference | 2.8 × 10⁻¹³ | 6.1 × 10⁻¹³ |
| CV confidence bounds, largest relative difference | 1.9 × 10⁻¹¹ | 6.2 × 10⁻¹¹ |

The QuickDemo case is the `cargo test` [`original_reference`](../crates/qcrsc/tests/original_reference.rs), which rereads the Octave output and fails beyond 10⁻¹² for corrected values and 10⁻⁹ for statistics.

## Default configuration (3-fold, 10 Monte-Carlo repetitions)

Here γ depends on random partitions, and the two generators differ, so single runs disagree for about three γ in four, as two seeds of the same implementation do. The comparison uses many seeds per implementation and asks whether both draw from the same distribution. The per-feature test is a Welch z on the mean complete qcRSD, calibrated by splitting the Rust seeds alone into groups of the same sizes.

### QuickDemo, default settings (3-fold, 10 Monte-Carlo repetitions)

60 corrected features, 40 Rust seeds, 10 Octave seeds.

| quantity | Rust (mean ± sd over seeds) | original under Octave (mean ± sd over seeds) |
|---|---|---|
| median qcRSD after correction (%) | 7.88 ± 0.08 | 7.91 ± 0.10 |
| features with qcRSD < 20 % | 51.55 ± 0.55 | 51.70 ± 0.48 |
| features with qcRSD < 10 % | 36.00 ± 0.00 | 36.00 ± 0.00 |
| median γ | 11.0 | 11.0 |
| share of γ = 15 | 0.245 | 0.244 |

Per feature, the mean qcRSD of the Rust seeds and of the Octave seeds differ by a median of 0.017 points (95th percentile 0.269), against a median seed-to-seed standard deviation of 0.075 points within the Rust runs. Spearman correlation of the two per-feature means: 0.9998.
A Welch test per feature flags 6.7 % of the features at |z| > 1.96. Splitting the Rust seeds alone into groups of 30 and 10 flags 8.3 % (5th to 95th percentile over 200 splits 3.3 to 13.3 %), the rate expected from seed noise alone with skewed, discrete qcRSD distributions.

γ distribution (share of feature × batch fits):

| γ | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Rust | 0.02 | 0.00 | 0.01 | 0.01 | 0.05 | 0.07 | 0.06 | 0.04 | 0.04 | 0.06 | 0.10 | 0.10 | 0.09 | 0.07 | 0.05 | 0.25 |
| Octave | 0.01 | 0.00 | 0.01 | 0.02 | 0.06 | 0.07 | 0.06 | 0.04 | 0.03 | 0.06 | 0.10 | 0.12 | 0.08 | 0.07 | 0.05 | 0.24 |

### Pseudomonas mapp_batch_00149, default settings (3-fold, 10 Monte-Carlo repetitions)

656 corrected features, 40 Rust seeds, 10 Octave seeds.

| quantity | Rust (mean ± sd over seeds) | original under Octave (mean ± sd over seeds) |
|---|---|---|
| median qcRSD after correction (%) | 5.84 ± 0.08 | 5.86 ± 0.10 |
| features with qcRSD < 20 % | 632.70 ± 1.60 | 633.20 ± 1.81 |
| features with qcRSD < 10 % | 522.50 ± 2.94 | 521.90 ± 3.14 |
| median γ | 9.0 | 9.0 |
| share of γ = 15 | 0.176 | 0.175 |

Per feature, the mean qcRSD of the Rust seeds and of the Octave seeds differ by a median of 0.047 points (95th percentile 1.020), against a median seed-to-seed standard deviation of 0.265 points within the Rust runs. Spearman correlation of the two per-feature means: 0.9913.
A Welch test per feature flags 10.8 % of the features at |z| > 1.96. Splitting the Rust seeds alone into groups of 30 and 10 flags 8.8 % (5th to 95th percentile over 200 splits 7.0 to 10.5 %), the rate expected from seed noise alone with skewed, discrete qcRSD distributions. The rate lies just above that band, so the check below looks at the most divergent feature in depth.

γ distribution (share of feature × batch fits):

| γ | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 | 11 | 12 | 13 | 14 | 15 |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| Rust | 0.09 | 0.02 | 0.04 | 0.06 | 0.08 | 0.06 | 0.04 | 0.04 | 0.06 | 0.06 | 0.06 | 0.06 | 0.06 | 0.05 | 0.03 | 0.18 |
| Octave | 0.10 | 0.02 | 0.04 | 0.06 | 0.07 | 0.06 | 0.04 | 0.04 | 0.06 | 0.07 | 0.06 | 0.06 | 0.06 | 0.05 | 0.03 | 0.18 |

The original calls `crossval` once per candidate γ, so every γ gets new random partitions, and the port does the same. Reusing one set of partitions for all γ smooths the error curve and changes which γ wins. Measured on QuickDemo with that variant, two Rust seeds chose the same γ in 74 % of the fits and Rust and the original in 31 %.

For the feature that differed most (*Pseudomonas* M1833), 3000 Rust runs and 150 original runs of the γ search alone give the same distribution of the selected γ (γ = 5 for 22 % and 23 %, γ = 15 for 15 % and 14 %). Their mean error curves over 20000 (Rust) and 2000 (original) repetitions agree within Monte-Carlo noise, both with the minimum at γ = 5.

## Speed

Correction step alone, one thread for Rust, Octave is single-threaded.

| run | original under Octave | Rust, 1 thread | Rust, 64 threads |
|---|---|---|---|
| QuickDemo, leave-one-out | 79 s | 0.02 s | |
| QuickDemo, 3-fold × 10 | 265 s | 0.06 s | |
| *Pseudomonas*, leave-one-out | 352 s | 0.07 s | |
| *Pseudomonas*, 3-fold × 10 | 1430 s | 0.28 s | 0.02 s |

Octave usually runs Matlab code slower than Matlab does, so these ratios likely overstate the gain over the Matlab app (not measured).

## Not compared numerically

- PCA: `qcrscPCA.m` needs Matlab tables, `pca` (Statistics Toolbox) and `knnimpute` (Bioinformatics Toolbox), none of which Octave provides. The port follows the `PCApreprocessing.m` steps and the documented `knnimpute` and `pca`.
- Forest plot: `bootstrapDeltaCVconfidenceInterval.m` uses `bootci`, random again. The port computes the same CV formulas and percentile intervals.
- The GUI itself.

## Reproduce

```sh
mamba create -n qcmxp-octave -c conda-forge octave=10.3
mamba run -n qcmxp-octave octave-cli --eval 'pkg install -forge splines'
git clone https://github.com/broadhurstdavid/QC-MXP && git -C QC-MXP checkout a592f9cd
cargo build --release -p qcmxp-cli
export QCMXP_ORIGINAL_SRC=$PWD/QC-MXP/mlapp/src QCMXP_BIN=$PWD/target/release/qcmxp
reference/run_comparison.sh quickdemo-leaveout leaveout-config.json 1 -- --data QC-MXP/testdata/QuickDemoMetabolomicsData.xlsx
python reference/seeds.py <matrix_dir> <label> --rust <rust run dirs> --octave <octave run dirs>
```

`leaveout-config.json` is `QuickDemoMetabolomicsData_Config.json` with `QCRSCcvMethod` set to `Leaveout`, as in `crates/qcrsc/tests/fixtures/QuickDemo_Leaveout_Config.json`. Each Octave seed is one `run_reference(matrix_dir, config, out_dir, seed)` call.
