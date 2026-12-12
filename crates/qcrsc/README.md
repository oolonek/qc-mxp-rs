# qcrsc

Quality Control Regularised Spline Correction (QCRSC) and the QC:MXP workflow in Rust, a port of David Broadhurst's [QC:MXP](https://broadhurstdavid.github.io/QC-MXP/). It covers repeat-injection quality control, within-batch drift correction with cross-validated smoothing splines, between-batch alignment, quality statistics, data cleaning, PCA and the forest plot statistics.

Data come as TidyMet_qc tables (an `.xlsx` workbook or a Data and a Feature CSV), settings as the QC:MXP JSON configuration.

```rust
use qcrsc::pipeline::{self, CleanSettings, Progress};
use qcrsc::{Config, Dataset};

let dataset = Dataset::from_xlsx("tests/fixtures/QuickDemoMetabolomicsData.xlsx".as_ref(), "Data", "Peak")?;
let config = Config::from_json(&std::fs::read_to_string("tests/fixtures/QuickDemoMetabolomicsData_Config.json")?)?;

let prefilter = pipeline::prefilter(&dataset, &config);
let correction = pipeline::run_correction(&dataset, &prefilter.keep, &config, false, &Progress::default())
    .ok_or("cancelled")?;
let reports = pipeline::feature_reports(&correction.corrected, &config);
let clean = pipeline::select_clean(&correction.corrected, &reports, &CleanSettings::from_config(&config));

assert_eq!(correction.corrected.values.len(), 60);
assert_eq!(clean.clean.iter().filter(|kept| **kept).count(), 57);
# Ok::<(), Box<dyn std::error::Error>>(())
```
