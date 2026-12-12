# qc-mxp-rs

[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Rust 1.95+](https://img.shields.io/badge/rust-1.95%2B-orange.svg)](https://www.rust-lang.org)
[![Original: QC:MXP](https://img.shields.io/badge/original-QC%3AMXP-success.svg)](https://github.com/broadhurstdavid/QC-MXP)

A pure Rust port of [QC:MXP](https://broadhurstdavid.github.io/QC-MXP/) by David Broadhurst, the repeat-injection quality control, QC-RSC batch correction, exploration and data cleaning application for metabolomics. It reads the same TidyMet_qc tables and the same JSON configuration files, and it has a desktop GUI and a command line.

![Feature explorer on the QuickDemo data](docs/feature-explorer.png)

## Crates

| crate | role |
|---|---|
| [`qcrsc`](crates/qcrsc) | numerics and workflow: csaps smoothing spline, cross-validated γ, outlier filters, within and between batch correction, statistics with confidence intervals, pre-filter, cleaning, PCA, forest plot bootstrap |
| [`qcmxp-gui`](crates/qcmxp-gui) | desktop application (egui) |
| [`qcmxp-cli`](crates/qcmxp-cli) | headless runs, MZmine import, exports for the reference comparison |

## Use

```sh
cargo build --release
target/release/qcmxp-gui
target/release/qcmxp-gui --data data.xlsx --config config.json --run --tab feature
target/release/qcmxp run --data data.xlsx --config config.json --out results/
target/release/qcmxp run --data Data.csv --features Feature.csv --out results/
```

`qcmxp run` writes the corrected data, the Feature report with per-batch statistics and clean flags, the uncorrected statistics, the pre-filter table and the configuration it used.

## Agreement with the original

The original Matlab functions run under GNU Octave with small stand-ins for the toolbox functions Octave lacks ([`reference/`](reference)). With leave-one-out cross-validation the port reproduces the original's γ, outliers and corrected intensities to within 10⁻¹⁴ relative, and `cargo test` checks it on QuickDemo. With the default Monte-Carlo cross-validation the two agree within seed-to-seed variation. See [docs/comparison.md](docs/comparison.md).

## Data used for testing

- QuickDemo from the QC:MXP `testdata` directory (Apache-2.0), in `crates/qcrsc/tests/fixtures`.
- *Pseudomonas aeruginosa* PA14 and M1 culture extracts, `mapp_batch_00149` of [mapp-toy-dataset](https://github.com/mapp-metabolomics-unit/mapp-toy-dataset) (GPL-3.0, not copied here). The injection order comes from the mzML acquisition times recorded in [`reference/pseudomonas/injection_times.tsv`](reference/pseudomonas/injection_times.tsv):

```sh
qcmxp import-mzmine \
  --quant mapp_batch_00149/results/mzmine/mapp_batch_00149_quant.csv \
  --metadata mapp_batch_00149/metadata/treated/mapp_batch_00149_metadata.tsv \
  --injection-times reference/pseudomonas/injection_times.tsv \
  --out-data data/pseudomonas/Data.csv --out-features data/pseudomonas/Feature.csv
```

## Citation

Cite the original work: Broadhurst, D.I. (2025). *QC:MXP Repeat Injection based Quality Control, Batch Correction, Exploration & Data Cleaning* (Version 3.2). Zenodo. [doi:10.5281/zenodo.11101541](https://doi.org/10.5281/zenodo.11101541)
