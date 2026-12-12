//! `qcmxp`: run the QC:MXP workflow without the GUI, and convert MZmine exports to TidyMet_qc.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use clap::{Parser, Subcommand};
use qcrsc::pipeline::{self, CleanSettings, Progress};
use qcrsc::tidy::{self, FeatureTable, TextTable};
use qcrsc::{Config, Dataset};

#[derive(Parser)]
#[command(
    version,
    about = "QC:MXP repeat-injection quality control and batch correction"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Pre-filter, correct, compute statistics and clean a TidyMet_qc data set.
    Run {
        /// Data table: an .xlsx workbook or the Data CSV.
        #[arg(long)]
        data: PathBuf,
        /// Feature CSV, required when `--data` is a CSV.
        #[arg(long)]
        features: Option<PathBuf>,
        /// Data sheet of the workbook.
        #[arg(long, default_value = "Data")]
        data_sheet: String,
        /// Feature sheet of the workbook.
        #[arg(long, default_value = "Peak")]
        feature_sheet: String,
        /// QC:MXP JSON configuration, defaults otherwise.
        #[arg(long)]
        config: Option<PathBuf>,
        /// Output directory.
        #[arg(long)]
        out: PathBuf,
        /// Skip the correction and only compute statistics.
        #[arg(long)]
        bypass: bool,
        /// Seed of the Monte-Carlo cross-validation.
        #[arg(long)]
        seed: Option<u64>,
    },
    /// Write the validated data set as plain numeric CSV for the Octave reference run.
    ExportMatrix {
        /// Data table: an .xlsx workbook or the Data CSV.
        #[arg(long)]
        data: PathBuf,
        /// Feature CSV, required when `--data` is a CSV.
        #[arg(long)]
        features: Option<PathBuf>,
        /// Data sheet of the workbook.
        #[arg(long, default_value = "Data")]
        data_sheet: String,
        /// Feature sheet of the workbook.
        #[arg(long, default_value = "Peak")]
        feature_sheet: String,
        /// Output directory for `meta.csv`, `X.csv` and `uid.txt`.
        #[arg(long)]
        out: PathBuf,
    },
    /// Convert an MZmine quantification table and MAPP metadata to TidyMet_qc CSV files.
    ImportMzmine {
        /// MZmine `_quant.csv`.
        #[arg(long)]
        quant: PathBuf,
        /// Metadata TSV with `filename`, `sample_id` and `sample_type` columns.
        #[arg(long)]
        metadata: PathBuf,
        /// TSV of `filename` and ISO 8601 `start_time` per injection, from `injection-times`.
        #[arg(long)]
        injection_times: PathBuf,
        /// Output Data CSV.
        #[arg(long)]
        out_data: PathBuf,
        /// Output Feature CSV.
        #[arg(long)]
        out_features: PathBuf,
    },
    /// List the acquisition start time of every mzML file of a directory as a TSV.
    InjectionTimes {
        /// Directory of the mzML files.
        #[arg(long)]
        mzml_dir: PathBuf,
        /// Output TSV.
        #[arg(long)]
        out: PathBuf,
    },
}

/// Errors reported by the command line.
#[derive(Debug, thiserror::Error)]
enum CliError {
    #[error(transparent)]
    Tidy(#[from] tidy::TidyError),
    #[error("cannot read or write {path}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
    #[error("invalid configuration: {0}")]
    Config(#[from] serde_json::Error),
    #[error("{0}")]
    Input(String),
}

fn io_error(path: &Path) -> impl FnOnce(std::io::Error) -> CliError + '_ {
    move |source| CliError::Io {
        path: path.display().to_string(),
        source,
    }
}

fn main() -> std::process::ExitCode {
    let arguments = Cli::parse();
    let outcome = match arguments.command {
        Command::Run {
            data,
            features,
            data_sheet,
            feature_sheet,
            config,
            out: output_directory,
            bypass,
            seed,
        } => run(
            &data,
            features.as_deref(),
            &data_sheet,
            &feature_sheet,
            config.as_deref(),
            &output_directory,
            bypass,
            seed,
        ),
        Command::ImportMzmine {
            quant: quantification,
            metadata,
            injection_times,
            out_data: output_data,
            out_features: output_features,
        } => import_mzmine(
            &quantification,
            &metadata,
            &injection_times,
            &output_data,
            &output_features,
        ),
        Command::InjectionTimes {
            mzml_dir: mzml_directory,
            out: output,
        } => injection_times(&mzml_directory, &output),
        Command::ExportMatrix {
            data,
            features,
            data_sheet,
            feature_sheet,
            out: output_directory,
        } => export_matrix(
            &data,
            features.as_deref(),
            &data_sheet,
            &feature_sheet,
            &output_directory,
        ),
    };
    match outcome {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "one argument per command line option"
)]
fn run(
    data: &Path,
    features: Option<&Path>,
    data_sheet: &str,
    feature_sheet: &str,
    config: Option<&Path>,
    output_directory: &Path,
    bypass: bool,
    seed: Option<u64>,
) -> Result<(), CliError> {
    let mut config = match config {
        Some(path) => Config::from_json(&fs::read_to_string(path).map_err(io_error(path))?)?,
        None => Config::default(),
    };
    if seed.is_some() {
        config.random_seed = seed;
    }
    let dataset = match features {
        Some(features) => Dataset::from_csv(data, features)?,
        None => Dataset::from_xlsx(data, data_sheet, feature_sheet)?,
    };
    fs::create_dir_all(output_directory).map_err(io_error(output_directory))?;
    println!(
        "loaded {} rows × {} features, batches {:?}",
        dataset.rows(),
        dataset.values.len(),
        dataset.batches()
    );
    let prefilter = pipeline::prefilter(&dataset, &config);
    let kept = prefilter.keep.iter().filter(|keep| **keep).count();
    println!(
        "pre-filter ({}) keeps {kept} features",
        config.missing_qc_pre_filter_mode
    );
    write_prefilter(
        &output_directory.join("prefilter.csv"),
        &dataset.features,
        &prefilter,
    )?;
    let started = Instant::now();
    let progress = Progress::default();
    let correction =
        pipeline::run_correction(&dataset, &prefilter.keep, &config, bypass, &progress)
            .ok_or_else(|| CliError::Input("cancelled".to_owned()))?;
    println!(
        "correction of {} features in {:.2} s",
        correction.corrected.values.len(),
        started.elapsed().as_secs_f64()
    );
    let reports = pipeline::feature_reports(&correction.corrected, &config);
    let before = pipeline::before_data(&dataset, &correction, config.outlier_replacement_strategy);
    let before_reports = pipeline::feature_reports(&before, &config);
    let clean = pipeline::select_clean(
        &correction.corrected,
        &reports,
        &CleanSettings::from_config(&config),
    );
    println!(
        "{} clean features",
        clean.clean.iter().filter(|selected| **selected).count()
    );
    correction.corrected.write_data_csv(
        &output_directory.join(format!("Data{}.csv", config.corrected_file_suffix)),
    )?;
    pipeline::write_feature_report(
        &output_directory.join(format!("Feature{}.csv", config.corrected_file_suffix)),
        &correction,
        &reports,
        Some(&clean.clean),
    )?;
    pipeline::write_feature_report(
        &output_directory.join("Feature_before.csv"),
        &correction,
        &before_reports,
        None,
    )?;
    let config_path = output_directory.join("config.json");
    fs::write(&config_path, config.to_json()?).map_err(io_error(&config_path))?;
    Ok(())
}

fn load(
    data: &Path,
    features: Option<&Path>,
    data_sheet: &str,
    feature_sheet: &str,
) -> Result<Dataset, CliError> {
    Ok(match features {
        Some(features) => Dataset::from_csv(data, features)?,
        None => Dataset::from_xlsx(data, data_sheet, feature_sheet)?,
    })
}

fn export_matrix(
    data: &Path,
    features: Option<&Path>,
    data_sheet: &str,
    feature_sheet: &str,
    output_directory: &Path,
) -> Result<(), CliError> {
    let dataset = load(data, features, data_sheet, feature_sheet)?;
    fs::create_dir_all(output_directory).map_err(io_error(output_directory))?;
    let mut metadata = String::from("Order,Batch,QC,Sample,Blank,Reference,Ignore\n");
    for row in 0..dataset.rows() {
        let kind = dataset.sample_type[row];
        let flag = |role: qcrsc::SampleType| u8::from(kind == role);
        let sample = u8::from(matches!(
            kind,
            qcrsc::SampleType::Sample | qcrsc::SampleType::Ignore
        ));
        metadata.push_str(&format!(
            "{},{},{},{},{},{},{}\n",
            tidy::format_number(dataset.order[row]),
            dataset.batch[row],
            flag(qcrsc::SampleType::Qc),
            sample,
            flag(qcrsc::SampleType::Blank),
            flag(qcrsc::SampleType::Reference),
            flag(qcrsc::SampleType::Ignore)
        ));
    }
    let mut matrix = String::new();
    for row in 0..dataset.rows() {
        let cells: Vec<String> = dataset
            .values
            .iter()
            .map(|column| format!("{:e}", column[row]))
            .collect();
        matrix.push_str(&cells.join(","));
        matrix.push('\n');
    }
    for (name, text) in [
        ("meta.csv", metadata),
        ("X.csv", matrix),
        ("uid.txt", dataset.features.uid.join("\n") + "\n"),
    ] {
        let path = output_directory.join(name);
        fs::write(&path, text).map_err(io_error(&path))?;
    }
    println!(
        "exported {} rows × {} features",
        dataset.rows(),
        dataset.values.len()
    );
    Ok(())
}

fn write_prefilter(
    path: &Path,
    features: &FeatureTable,
    prefilter: &pipeline::PreFilter,
) -> Result<(), CliError> {
    let mut lines = vec![format!(
        "UID,{},totalPercentMissing,keep",
        prefilter
            .batches
            .iter()
            .map(|batch| format!("qcPercentMissingB{batch}"))
            .collect::<Vec<_>>()
            .join(",")
    )];
    for (feature, feature_id) in features.uid.iter().enumerate() {
        let per_batch: Vec<String> = prefilter.percent_missing[feature]
            .iter()
            .map(|value| tidy::format_number(*value))
            .collect();
        lines.push(format!(
            "{feature_id},{},{},{}",
            per_batch.join(","),
            tidy::format_number(prefilter.total_percent_missing[feature]),
            u8::from(prefilter.keep[feature])
        ));
    }
    fs::write(path, lines.join("\n") + "\n").map_err(io_error(path))
}

/// Seconds since the Unix epoch of an ISO 8601 UTC timestamp `YYYY-MM-DDTHH:MM:SSZ`.
fn parse_timestamp(text: &str) -> Option<i64> {
    let digits = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (digits(0..4)?, digits(5..7)?, digits(8..10)?);
    let (hour, minute, second) = (digits(11..13)?, digits(14..16)?, digits(17..19)?);
    // Days from civil date, Howard Hinnant's algorithm.
    let shifted_year = if month <= 2 { year - 1 } else { year };
    let era = shifted_year.div_euclid(400);
    let year_of_era = shifted_year - era * 400;
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

/// The `startTimeStamp` attribute of an mzML file, read from its first 64 KiB.
fn mzml_start_time(path: &Path) -> Result<String, CliError> {
    let mut head = vec![0u8; 64 * 1024];
    let mut file = fs::File::open(path).map_err(io_error(path))?;
    let read = file.read(&mut head).map_err(io_error(path))?;
    let text = String::from_utf8_lossy(&head[..read]);
    let marker = "startTimeStamp=\"";
    let start = text
        .find(marker)
        .ok_or_else(|| CliError::Input(format!("{} has no startTimeStamp", path.display())))?
        + marker.len();
    let end = text[start..]
        .find('"')
        .map(|offset| start + offset)
        .ok_or_else(|| {
            CliError::Input(format!("{} has a truncated startTimeStamp", path.display()))
        })?;
    Ok(text[start..end].to_owned())
}

fn injection_times(mzml_directory: &Path, output: &Path) -> Result<(), CliError> {
    let mut rows = Vec::new();
    for entry in fs::read_dir(mzml_directory).map_err(io_error(mzml_directory))? {
        let path = entry.map_err(io_error(mzml_directory))?.path();
        if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("mzml"))
        {
            let stamp = mzml_start_time(&path)?;
            let seconds = parse_timestamp(&stamp).ok_or_else(|| {
                CliError::Input(format!(
                    "{} has an unreadable startTimeStamp",
                    path.display()
                ))
            })?;
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            rows.push((seconds, name, stamp));
        }
    }
    rows.sort();
    let mut text = String::from("filename\tstart_time\n");
    for (_, name, stamp) in &rows {
        text.push_str(&format!("{name}\t{stamp}\n"));
    }
    fs::write(output, text).map_err(io_error(output))?;
    println!("wrote {} injection times", rows.len());
    Ok(())
}

/// Seconds since the Unix epoch per file name, from an `injection-times` TSV.
fn read_injection_times(path: &Path) -> Result<HashMap<String, i64>, CliError> {
    let text = fs::read_to_string(path).map_err(io_error(path))?;
    text.lines()
        .skip(1)
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let (name, stamp) = line.split_once('\t').ok_or_else(|| {
                CliError::Input(format!(
                    "{}: '{line}' is not 'filename<TAB>start_time'",
                    path.display()
                ))
            })?;
            let seconds = parse_timestamp(stamp.trim()).ok_or_else(|| {
                CliError::Input(format!("{}: unreadable time '{stamp}'", path.display()))
            })?;
            Ok((name.trim().to_owned(), seconds))
        })
        .collect()
}

fn import_mzmine(
    quantification: &Path,
    metadata: &Path,
    injection_times_path: &Path,
    output_data: &Path,
    output_features: &Path,
) -> Result<(), CliError> {
    let quantification_table = tidy::read_csv_table(quantification)?;
    let start_times = read_injection_times(injection_times_path)?;
    let metadata_text = fs::read_to_string(metadata).map_err(io_error(metadata))?;
    let mut metadata_lines = metadata_text.lines();
    let metadata_headers: Vec<&str> = metadata_lines
        .next()
        .unwrap_or_default()
        .split('\t')
        .collect();
    let column = |name: &str| {
        metadata_headers
            .iter()
            .position(|header| *header == name)
            .ok_or_else(|| CliError::Input(format!("metadata lacks a '{name}' column")))
    };
    let (file_column, id_column, type_column) = (
        column("filename")?,
        column("sample_id")?,
        column("sample_type")?,
    );
    let mut samples: Vec<(String, String, String, i64)> = Vec::new();
    for line in metadata_lines.filter(|line| !line.trim().is_empty()) {
        let cells: Vec<&str> = line.split('\t').collect();
        let filename = cells[file_column].to_owned();
        let kind = match cells[type_column].trim().to_lowercase().as_str() {
            "qc" => "QC",
            "blank" => "Blank",
            "reference" => "Reference",
            "ignore" => "Ignore",
            _ => "Sample",
        };
        let started = *start_times
            .get(&filename)
            .ok_or_else(|| CliError::Input(format!("no injection time for {filename}")))?;
        samples.push((
            filename,
            cells[id_column].to_owned(),
            kind.to_owned(),
            started,
        ));
    }
    samples.sort_by_key(|sample| sample.3);
    // Injection slots: elapsed time in units of the shortest gap between consecutive injections
    // (one instrument cycle), so injections outside this data set keep their spacing.
    let cycle = samples
        .windows(2)
        .map(|pair| pair[1].3 - pair[0].3)
        .filter(|gap| *gap > 0)
        .min()
        .unwrap_or(1);
    let first = samples.first().map_or(0, |sample| sample.3);
    let mut previous = 0i64;
    let orders: Vec<i64> = samples
        .iter()
        .map(|sample| {
            let elapsed = sample.3 - first;
            let slot = 1 + (2 * elapsed + cycle) / (2 * cycle);
            previous = slot.max(previous + 1);
            previous
        })
        .collect();
    let identifier_header = quantification_table
        .headers
        .iter()
        .position(|header| header == "row ID")
        .ok_or_else(|| CliError::Input("quant table lacks 'row ID'".to_owned()))?;
    let mass_to_charge_header = quantification_table
        .headers
        .iter()
        .position(|header| header == "row m/z")
        .ok_or_else(|| CliError::Input("quant table lacks 'row m/z'".to_owned()))?;
    let retention_time_header = quantification_table
        .headers
        .iter()
        .position(|header| header == "row retention time")
        .ok_or_else(|| CliError::Input("quant table lacks 'row retention time'".to_owned()))?;
    let intensity_columns: HashMap<&str, usize> = quantification_table
        .headers
        .iter()
        .enumerate()
        .filter_map(|(position, header)| {
            header
                .strip_suffix(" Peak height")
                .map(|file| (file, position))
        })
        .collect();
    let feature_ids: Vec<String> = quantification_table
        .rows
        .iter()
        .map(|row| format!("M{}", row[identifier_header].trim()))
        .collect();
    let mut data = TextTable {
        headers: vec![
            "SampleID".into(),
            "SampleType".into(),
            "Order".into(),
            "Batch".into(),
            "FileName".into(),
            "AcquisitionTime".into(),
        ],
        rows: Vec::new(),
    };
    data.headers.extend(feature_ids.iter().cloned());
    for ((filename, sample_id, kind, started), order) in samples.iter().zip(&orders) {
        let column = *intensity_columns
            .get(filename.as_str())
            .ok_or_else(|| CliError::Input(format!("{filename} has no 'Peak height' column")))?;
        let mut row = vec![
            sample_id.clone(),
            kind.clone(),
            order.to_string(),
            "1".to_owned(),
            filename.clone(),
            started.to_string(),
        ];
        row.extend(quantification_table.rows.iter().map(|quantification_row| {
            let value = quantification_row[column].trim();
            if value.is_empty() {
                "0".to_owned()
            } else {
                value.to_owned()
            }
        }));
        data.rows.push(row);
    }
    let write = |path: &Path, table: &TextTable| -> Result<(), CliError> {
        let mut text = table.headers.join(",") + "\n";
        for row in &table.rows {
            text.push_str(
                &row.iter()
                    .map(|cell| {
                        if cell.contains(',') {
                            format!("\"{cell}\"")
                        } else {
                            cell.clone()
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(","),
            );
            text.push('\n');
        }
        fs::write(path, text).map_err(io_error(path))
    };
    let feature_rows = quantification_table
        .rows
        .iter()
        .zip(&feature_ids)
        .map(|(row, feature_id)| {
            let (mass_to_charge, retention_time) = (
                row[mass_to_charge_header].trim(),
                row[retention_time_header].trim(),
            );
            vec![
                feature_id.clone(),
                format!("m/z {mass_to_charge} @ {retention_time} min"),
                mass_to_charge.to_owned(),
                retention_time.to_owned(),
            ]
        })
        .collect();
    write(output_data, &data)?;
    write(
        output_features,
        &TextTable {
            headers: vec!["UID".into(), "Name".into(), "MZ".into(), "RT".into()],
            rows: feature_rows,
        },
    )?;
    println!(
        "wrote {} samples × {} features, injection slots {:?}",
        samples.len(),
        feature_ids.len(),
        orders
    );
    Ok(())
}
