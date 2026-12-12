//! TidyMet_qc data: a Data table of samples × (metadata + features) and a Feature table.
//! Port of `readDataXLapp.m`, `readDataCSVapp.m` and `validatingDataFeatureTables.m`.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use calamine::{Data, Reader, open_workbook_auto};

/// Role of a row in the Data table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SampleType {
    /// Study sample.
    Sample,
    /// Pooled QC.
    Qc,
    /// Blank.
    Blank,
    /// Long-term reference QC.
    Reference,
    /// Kept in the data, excluded from statistics.
    Ignore,
}

impl SampleType {
    /// The label used in the `SampleType` column.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Sample => "Sample",
            Self::Qc => "QC",
            Self::Blank => "Blank",
            Self::Reference => "Reference",
            Self::Ignore => "Ignore",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "Sample" => Some(Self::Sample),
            "QC" => Some(Self::Qc),
            "Blank" => Some(Self::Blank),
            "Reference" => Some(Self::Reference),
            "Ignore" => Some(Self::Ignore),
            _ => None,
        }
    }
}

/// A text table as read from a sheet or a CSV file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextTable {
    /// Column names.
    pub headers: Vec<String>,
    /// Rows of cells, as long as `headers`.
    pub rows: Vec<Vec<String>>,
}

impl TextTable {
    fn column(&self, name: &str) -> Option<usize> {
        self.headers.iter().position(|header| header == name)
    }

    fn drop_unnamed_columns(&mut self) {
        let keep: Vec<bool> = self
            .headers
            .iter()
            .map(|header| !header.trim().is_empty())
            .collect();
        let filter = |cells: &mut Vec<String>| {
            let mut index = 0;
            cells.retain(|_| {
                let kept = keep.get(index).copied().unwrap_or(false);
                index += 1;
                kept
            });
        };
        filter(&mut self.headers);
        for row in &mut self.rows {
            filter(row);
        }
        self.rows
            .retain(|row| row.iter().any(|cell| !cell.trim().is_empty()));
    }
}

/// The Feature table: unique `UID`s, a `Name` and any other annotation columns.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FeatureTable {
    /// Feature identifiers, the Data table column names.
    pub uid: Vec<String>,
    /// Feature names.
    pub name: Vec<String>,
    /// Remaining annotation columns, name and values.
    pub extra: Vec<(String, Vec<String>)>,
}

impl FeatureTable {
    /// Number of features.
    #[must_use]
    pub fn len(&self) -> usize {
        self.uid.len()
    }

    /// Whether the table is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.uid.is_empty()
    }

    /// The table restricted to the features at `keep`.
    #[must_use]
    pub fn subset(&self, keep: &[usize]) -> Self {
        let take = |values: &[String]| {
            keep.iter()
                .map(|&position| values[position].clone())
                .collect()
        };
        Self {
            uid: take(&self.uid),
            name: take(&self.name),
            extra: self
                .extra
                .iter()
                .map(|(header, values)| (header.clone(), take(values)))
                .collect(),
        }
    }
}

/// A validated TidyMet_qc data set, rows sorted by batch then injection order.
#[derive(Debug, Clone, PartialEq)]
pub struct Dataset {
    /// Sample identifiers.
    pub sample_id: Vec<String>,
    /// Sample roles.
    pub sample_type: Vec<SampleType>,
    /// Injection order.
    pub order: Vec<f64>,
    /// Batch number.
    pub batch: Vec<i64>,
    /// Other Data table columns, kept as text.
    pub metadata: Vec<(String, Vec<String>)>,
    /// Feature annotations.
    pub features: FeatureTable,
    /// Intensities, one vector per feature, one value per row.
    pub values: Vec<Vec<f64>>,
}

/// Reasons a data set is rejected.
#[derive(Debug, thiserror::Error)]
pub enum TidyError {
    /// The file could not be read.
    #[error("cannot read {path}: {message}")]
    Read {
        /// File path.
        path: String,
        /// Underlying error.
        message: String,
    },
    /// The content breaks a TidyMet_qc rule.
    #[error("{0}")]
    Invalid(String),
}

fn invalid(message: impl Into<String>) -> TidyError {
    TidyError::Invalid(message.into())
}

/// Reads a CSV file into a text table, tolerating a byte order mark.
///
/// # Errors
/// Fails when the file cannot be opened or parsed.
pub fn read_csv_table(path: &Path) -> Result<TextTable, TidyError> {
    let read_error = |message: String| TidyError::Read {
        path: path.display().to_string(),
        message,
    };
    let mut reader = csv::ReaderBuilder::new()
        .flexible(true)
        .from_path(path)
        .map_err(|error| read_error(error.to_string()))?;
    let headers: Vec<String> = reader
        .headers()
        .map_err(|error| read_error(error.to_string()))?
        .iter()
        .map(|header| header.trim_start_matches('\u{feff}').trim().to_owned())
        .collect();
    let mut rows = Vec::new();
    for record in reader.records() {
        let record = record.map_err(|error| read_error(error.to_string()))?;
        let mut row: Vec<String> = record.iter().map(str::to_owned).collect();
        row.resize(headers.len(), String::new());
        rows.push(row);
    }
    Ok(TextTable { headers, rows })
}

/// Lists the sheet names of a workbook.
///
/// # Errors
/// Fails when the workbook cannot be opened.
pub fn sheet_names(path: &Path) -> Result<Vec<String>, TidyError> {
    let workbook = open_workbook_auto(path).map_err(|error| TidyError::Read {
        path: path.display().to_string(),
        message: error.to_string(),
    })?;
    Ok(workbook.sheet_names())
}

/// Reads one worksheet into a text table, first row as headers.
///
/// # Errors
/// Fails when the workbook or sheet cannot be read.
pub fn read_sheet_table(path: &Path, sheet: &str) -> Result<TextTable, TidyError> {
    let read_error = |message: String| TidyError::Read {
        path: path.display().to_string(),
        message,
    };
    let mut workbook = open_workbook_auto(path).map_err(|error| read_error(error.to_string()))?;
    let range = workbook
        .worksheet_range(sheet)
        .map_err(|error| read_error(error.to_string()))?;
    let mut rows = range
        .rows()
        .map(|row| row.iter().map(cell_text).collect::<Vec<String>>());
    let headers: Vec<String> = rows
        .next()
        .unwrap_or_default()
        .into_iter()
        .map(|header| header.trim().to_owned())
        .collect();
    let rows = rows
        .map(|mut row| {
            row.resize(headers.len(), String::new());
            row
        })
        .collect();
    Ok(TextTable { headers, rows })
}

fn cell_text(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(text) => text.clone(),
        Data::Float(value) => format!("{value}"),
        Data::Int(value) => value.to_string(),
        Data::Bool(value) => value.to_string(),
        Data::DateTime(value) => value.as_f64().to_string(),
        Data::DateTimeIso(text) | Data::DurationIso(text) => text.clone(),
        Data::Error(_) => "NaN".to_owned(),
    }
}

fn parse_number(text: &str) -> f64 {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return f64::NAN;
    }
    trimmed.parse::<f64>().unwrap_or(f64::NAN)
}

impl Dataset {
    /// Loads the Data and Feature sheets of an Excel workbook.
    ///
    /// # Errors
    /// Fails when the workbook cannot be read or the tables break the TidyMet_qc rules.
    pub fn from_xlsx(
        path: &Path,
        data_sheet: &str,
        feature_sheet: &str,
    ) -> Result<Self, TidyError> {
        Self::from_tables(
            read_sheet_table(path, data_sheet)?,
            read_sheet_table(path, feature_sheet)?,
        )
    }

    /// Loads a Data CSV and a Feature CSV.
    ///
    /// # Errors
    /// Fails when the files cannot be read or the tables break the TidyMet_qc rules.
    pub fn from_csv(data: &Path, features: &Path) -> Result<Self, TidyError> {
        Self::from_tables(read_csv_table(data)?, read_csv_table(features)?)
    }

    /// Validates and assembles the two tables (`validatingDataFeatureTables.m`).
    ///
    /// # Errors
    /// Fails when the tables break the TidyMet_qc rules.
    pub fn from_tables(mut data: TextTable, mut feature: TextTable) -> Result<Self, TidyError> {
        feature.drop_unnamed_columns();
        data.drop_unnamed_columns();
        let uid_column = feature.column("UID");
        let name_column = feature.column("Name");
        let (Some(uid_column), Some(name_column)) = (uid_column, name_column) else {
            return Err(invalid("FeatureTable must contain columns 'UID' & 'Name'"));
        };
        let feature_ids: Vec<String> = feature
            .rows
            .iter()
            .map(|row| row[uid_column].trim().to_owned())
            .collect();
        if feature_ids.iter().collect::<HashSet<_>>().len() != feature_ids.len() {
            return Err(invalid("All UIDs in the FeatureTable must be unique."));
        }
        let data_index: HashMap<&str, usize> = data
            .headers
            .iter()
            .enumerate()
            .map(|(position, header)| (header.as_str(), position))
            .collect();
        let feature_columns: Vec<usize> = feature_ids
            .iter()
            .map(|name| data_index.get(name.as_str()).copied())
            .collect::<Option<_>>()
            .ok_or_else(|| invalid("The UID (column name) of each feature in the DataTable must exactly match a UID in the FeatureTable."))?;
        let required = ["SampleID", "SampleType", "Order", "Batch"];
        let [id_column, type_column, order_column, batch_column] =
            required.map(|name| data.column(name));
        let (Some(id_column), Some(type_column), Some(order_column), Some(batch_column)) =
            (id_column, type_column, order_column, batch_column)
        else {
            return Err(invalid(
                "DataTable must contain columns 'SampleID', 'SampleType', 'Order', & 'Batch'",
            ));
        };
        let mut rows: Vec<usize> = (0..data.rows.len()).collect();
        let batch_of = |row: &[String]| -> Result<i64, TidyError> {
            let value = parse_number(&row[batch_column]);
            if value.is_finite() && value.fract() == 0.0 && value.abs() < 1e15 {
                // Integral and far inside the i64 range, both checked above.
                Ok(value as i64)
            } else {
                Err(invalid(
                    "DataTable 'Batch' column must contain integer values and no missing values",
                ))
            }
        };
        let batches: Vec<i64> = data
            .rows
            .iter()
            .map(|row| batch_of(row))
            .collect::<Result<_, _>>()?;
        let orders: Vec<f64> = data
            .rows
            .iter()
            .map(|row| parse_number(&row[order_column]))
            .collect();
        rows.sort_by(|&left, &right| {
            batches[left]
                .cmp(&batches[right])
                .then(orders[left].total_cmp(&orders[right]))
        });
        let sorted_orders: Vec<f64> = rows.iter().map(|&row| orders[row]).collect();
        if sorted_orders
            .iter()
            .any(|value| !value.is_finite() || value.fract() != 0.0)
            || sorted_orders.windows(2).any(|pair| pair[1] <= pair[0])
        {
            return Err(invalid(
                "DataTable 'Order' column must contain unique increasing integer values matching to increasing batch number.",
            ));
        }
        let sample_type: Vec<SampleType> = rows
            .iter()
            .map(|&row| SampleType::parse(&data.rows[row][type_column]))
            .collect::<Option<_>>()
            .ok_or_else(|| invalid("DataTable 'SampleType' column values must be one of 'Sample', 'QC', 'Blank', 'Reference', or 'Ignore'"))?;
        let reserved: HashSet<usize> = [id_column, type_column, order_column, batch_column]
            .into_iter()
            .chain(feature_columns.iter().copied())
            .collect();
        let role_columns = ["QC", "Blank", "Reference", "Sample", "Ignore"];
        let metadata = (0..data.headers.len())
            .filter(|column| {
                !reserved.contains(column)
                    && !role_columns.contains(&data.headers[*column].as_str())
            })
            .map(|column| {
                (
                    data.headers[column].clone(),
                    rows.iter()
                        .map(|&row| data.rows[row][column].clone())
                        .collect(),
                )
            })
            .collect();
        let values = feature_columns
            .iter()
            .map(|&column| {
                rows.iter()
                    .map(|&row| parse_number(&data.rows[row][column]))
                    .collect()
            })
            .collect();
        let extra = (0..feature.headers.len())
            .filter(|column| *column != uid_column && *column != name_column)
            .map(|column| {
                (
                    feature.headers[column].clone(),
                    feature.rows.iter().map(|row| row[column].clone()).collect(),
                )
            })
            .collect();
        Ok(Self {
            sample_id: rows
                .iter()
                .map(|&row| data.rows[row][id_column].clone())
                .collect(),
            sample_type,
            order: sorted_orders,
            batch: rows.iter().map(|&row| batches[row]).collect(),
            metadata,
            features: FeatureTable {
                uid: feature_ids,
                name: feature
                    .rows
                    .iter()
                    .map(|row| row[name_column].clone())
                    .collect(),
                extra,
            },
            values,
        })
    }

    /// Number of rows.
    #[must_use]
    pub fn rows(&self) -> usize {
        self.sample_id.len()
    }

    /// Mask of the rows of one role.
    #[must_use]
    pub fn mask(&self, role: SampleType) -> Vec<bool> {
        self.sample_type.iter().map(|kind| *kind == role).collect()
    }

    /// QC:MXP's `Sample` flag: every row that is not QC, Blank or Reference (so `Ignore` rows too).
    #[must_use]
    pub fn sample_flag(&self) -> Vec<bool> {
        self.sample_type
            .iter()
            .map(|kind| matches!(kind, SampleType::Sample | SampleType::Ignore))
            .collect()
    }

    /// Sorted unique batch numbers.
    #[must_use]
    pub fn batches(&self) -> Vec<i64> {
        let mut batches = self.batch.clone();
        batches.sort_unstable();
        batches.dedup();
        batches
    }

    /// The data set restricted to the features at `keep`.
    #[must_use]
    pub fn with_features(&self, keep: &[usize]) -> Self {
        Self {
            features: self.features.subset(keep),
            values: keep
                .iter()
                .map(|&position| self.values[position].clone())
                .collect(),
            ..self.clone_without_values()
        }
    }

    /// The data set restricted to the rows at `keep`.
    #[must_use]
    pub fn with_rows(&self, keep: &[usize]) -> Self {
        let take = |values: &[String]| {
            keep.iter()
                .map(|&row| values[row].clone())
                .collect::<Vec<_>>()
        };
        Self {
            sample_id: take(&self.sample_id),
            sample_type: keep.iter().map(|&row| self.sample_type[row]).collect(),
            order: keep.iter().map(|&row| self.order[row]).collect(),
            batch: keep.iter().map(|&row| self.batch[row]).collect(),
            metadata: self
                .metadata
                .iter()
                .map(|(name, values)| (name.clone(), take(values)))
                .collect(),
            features: self.features.clone(),
            values: self
                .values
                .iter()
                .map(|column| keep.iter().map(|&row| column[row]).collect())
                .collect(),
        }
    }

    fn clone_without_values(&self) -> Self {
        Self {
            sample_id: self.sample_id.clone(),
            sample_type: self.sample_type.clone(),
            order: self.order.clone(),
            batch: self.batch.clone(),
            metadata: self.metadata.clone(),
            features: FeatureTable::default(),
            values: Vec::new(),
        }
    }

    /// Writes the Data table as CSV, features in their table order.
    ///
    /// # Errors
    /// Fails when the file cannot be written.
    pub fn write_data_csv(&self, path: &Path) -> Result<(), TidyError> {
        let write_error = |message: String| TidyError::Read {
            path: path.display().to_string(),
            message,
        };
        let mut writer =
            csv::Writer::from_path(path).map_err(|error| write_error(error.to_string()))?;
        let mut header = vec![
            "SampleID".to_owned(),
            "SampleType".to_owned(),
            "Order".to_owned(),
            "Batch".to_owned(),
        ];
        header.extend(self.metadata.iter().map(|(name, _)| name.clone()));
        header.extend(self.features.uid.iter().cloned());
        writer
            .write_record(&header)
            .map_err(|error| write_error(error.to_string()))?;
        for row in 0..self.rows() {
            let mut record = vec![
                self.sample_id[row].clone(),
                self.sample_type[row].label().to_owned(),
                format_number(self.order[row]),
                self.batch[row].to_string(),
            ];
            record.extend(self.metadata.iter().map(|(_, values)| values[row].clone()));
            record.extend(self.values.iter().map(|column| format_number(column[row])));
            writer
                .write_record(&record)
                .map_err(|error| write_error(error.to_string()))?;
        }
        writer
            .flush()
            .map_err(|error| write_error(error.to_string()))
    }
}

/// Formats a number the way the CSV exports do, `NaN` for missing.
#[must_use]
pub fn format_number(value: f64) -> String {
    if value.is_nan() {
        "NaN".to_owned()
    } else {
        format!("{value}")
    }
}
