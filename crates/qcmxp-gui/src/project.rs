use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use qcrsc::Config;
use qcrsc::pipeline::{self, PreFilter};
use qcrsc::tidy::{self, Dataset, SampleType};

use crate::worker::Run;

pub(crate) const ROLES: [SampleType; 5] = [
    SampleType::Sample,
    SampleType::Qc,
    SampleType::Reference,
    SampleType::Blank,
    SampleType::Ignore,
];

#[derive(Debug, thiserror::Error)]
pub(crate) enum ProjectError {
    #[error("{path}: {source}")]
    File {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{path}: {source}")]
    Config {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error(transparent)]
    Tidy(#[from] tidy::TidyError),
    #[error("{0} has no named worksheets")]
    NoSheets(PathBuf),
    #[error("Choose different Data and Feature worksheets")]
    SameSheet,
}

pub(crate) struct Workbook {
    pub(crate) path: PathBuf,
    pub(crate) sheets: Vec<String>,
    pub(crate) data_sheet: usize,
    pub(crate) feature_sheet: usize,
}

impl Workbook {
    pub(crate) fn new(path: PathBuf, config: &Config) -> Result<Self, ProjectError> {
        let sheets = tidy::sheet_names(&path)?;
        if sheets.is_empty() {
            return Err(ProjectError::NoSheets(path));
        }
        let preferred = |configured: &str, default: &str| {
            sheets
                .iter()
                .position(|sheet| sheet == configured)
                .or_else(|| sheets.iter().position(|sheet| sheet == default))
        };
        let data_sheet = preferred(&config.data_table, "Data").unwrap_or(0);
        let feature_sheet = preferred(&config.feature_table, "Peak")
            .or_else(|| sheets.iter().position(|sheet| sheet == "Feature"))
            .or_else(|| (0..sheets.len()).find(|index| *index != data_sheet))
            .unwrap_or(0);
        Ok(Self {
            path,
            sheets,
            data_sheet,
            feature_sheet,
        })
    }

    pub(crate) fn load(&self) -> Result<Dataset, ProjectError> {
        if self.data_sheet == self.feature_sheet {
            return Err(ProjectError::SameSheet);
        }
        Ok(Dataset::from_xlsx(
            &self.path,
            &self.sheets[self.data_sheet],
            &self.sheets[self.feature_sheet],
        )?)
    }
}

pub(crate) struct Project {
    pub(crate) label: String,
    pub(crate) counts: [usize; 5],
    pub(crate) original: Arc<Dataset>,
    pub(crate) input: Arc<Dataset>,
    pub(crate) filter: Arc<PreFilter>,
    pub(crate) remaining: usize,
    pub(crate) below_loq: usize,
}

impl Project {
    pub(crate) fn new(path: &Path, data: Dataset, config: &Config, drink_me: bool) -> Self {
        let label = file_label(path);
        let counts = ROLES.map(|kind| {
            data.sample_type
                .iter()
                .filter(|role| **role == kind)
                .count()
        });
        let original = Arc::new(data);
        let input = Self::filter_input(&original, config, drink_me);
        let filter = Arc::new(pipeline::prefilter(&input, config));
        let remaining = filter.keep.iter().filter(|keep| **keep).count();
        let below_loq = original.values.len() - input.values.len();
        Self {
            label,
            counts,
            original,
            input,
            filter,
            remaining,
            below_loq,
        }
    }

    pub(crate) fn refresh(&mut self, config: &Config, drink_me: bool, rebuild_input: bool) {
        if rebuild_input {
            self.input = Self::filter_input(&self.original, config, drink_me);
            self.below_loq = self.original.values.len() - self.input.values.len();
        }
        let filter = pipeline::prefilter(&self.input, config);
        self.remaining = filter.keep.iter().filter(|keep| **keep).count();
        self.filter = Arc::new(filter);
    }

    fn filter_input(original: &Arc<Dataset>, config: &Config, drink_me: bool) -> Arc<Dataset> {
        if drink_me {
            let mut filtered = (**original).clone();
            pipeline::apply_blank_loq(&mut filtered, config.relative_loq);
            Arc::new(filtered)
        } else {
            Arc::clone(original)
        }
    }
}

pub(crate) fn file_label(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

pub(crate) fn read_config(path: &Path) -> Result<Config, ProjectError> {
    let text = fs::read_to_string(path).map_err(|source| ProjectError::File {
        path: path.to_owned(),
        source,
    })?;
    Config::from_json(&text).map_err(|source| ProjectError::Config {
        path: path.to_owned(),
        source,
    })
}

#[derive(Clone, Copy)]
pub(crate) enum Export {
    Corrected,
    Report,
    Cleaned,
    Config,
}

impl Export {
    pub(crate) const ALL: [Self; 4] = [Self::Corrected, Self::Report, Self::Cleaned, Self::Config];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Corrected => "Corrected Data CSV",
            Self::Report => "Feature report CSV",
            Self::Cleaned => "Cleaned Data CSV",
            Self::Config => "Configuration JSON",
        }
    }

    pub(crate) const fn file_name(self) -> &'static str {
        match self {
            Self::Corrected => "Data_QCRSC.csv",
            Self::Report => "Feature_report.csv",
            Self::Cleaned => "Data_Clean.csv",
            Self::Config => "Config.json",
        }
    }

    pub(crate) fn save(
        self,
        path: &Path,
        config: &Config,
        run: &Run,
        clean: &[bool],
    ) -> Result<(), ProjectError> {
        match self {
            Self::Corrected => run.correction.corrected.write_data_csv(path)?,
            Self::Report => pipeline::write_feature_report(
                path,
                &run.correction,
                &run.after_reports,
                Some(clean),
            )?,
            Self::Cleaned => {
                let indices = clean
                    .iter()
                    .enumerate()
                    .filter_map(|(index, keep)| keep.then_some(index))
                    .collect::<Vec<_>>();
                run.correction
                    .corrected
                    .with_features(&indices)
                    .write_data_csv(path)?;
            }
            Self::Config => save_config(path, config)?,
        }
        Ok(())
    }
}

pub(crate) fn save_config(path: &Path, config: &Config) -> Result<(), ProjectError> {
    let text = config.to_json().map_err(|source| ProjectError::Config {
        path: path.to_owned(),
        source,
    })?;
    fs::write(path, text).map_err(|source| ProjectError::File {
        path: path.to_owned(),
        source,
    })
}
