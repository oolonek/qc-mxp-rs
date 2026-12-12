use std::path::{Path, PathBuf};

use clap::{Parser, ValueEnum};

#[derive(Clone, Copy, Default, PartialEq, Eq, ValueEnum)]
pub(crate) enum Tab {
    #[default]
    #[value(alias = "overview", alias = "data")]
    Main,
    #[value(alias = "feature-explorer", alias = "explorer")]
    Feature,
    #[value(alias = "config-explorer", alias = "qcrsc-config-explorer")]
    Config,
    #[value(alias = "clean", alias = "cleaning-plots", alias = "cleaning+plots")]
    Cleaning,
    Plots,
    Pca,
    #[value(alias = "forest-plot")]
    Forest,
    Export,
}

impl Tab {
    pub(crate) const ALL: [Self; 8] = [
        Self::Main,
        Self::Feature,
        Self::Config,
        Self::Cleaning,
        Self::Plots,
        Self::Pca,
        Self::Forest,
        Self::Export,
    ];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Main => "Overview",
            Self::Feature => "Feature explorer",
            Self::Config => "Config explorer",
            Self::Cleaning => "Cleaning",
            Self::Plots => "Plots",
            Self::Pca => "PCA",
            Self::Forest => "Forest plot",
            Self::Export => "Export",
        }
    }
}

#[derive(Parser)]
#[command(
    version,
    about = "QC:MXP desktop workflow for repeat-injection metabolomics"
)]
pub(crate) struct Launch {
    /// Data workbook or Data CSV
    #[arg(long)]
    pub(crate) data: Option<PathBuf>,
    /// Feature CSV paired with the Data CSV
    #[arg(long, requires = "data")]
    pub(crate) features: Option<PathBuf>,
    /// QC:MXP configuration JSON
    #[arg(long)]
    pub(crate) config: Option<PathBuf>,
    /// Start correction after loading the data
    #[arg(long, requires = "data")]
    pub(crate) run: bool,
    /// Tab to open
    #[arg(long, value_enum, default_value = "main", ignore_case = true)]
    pub(crate) tab: Tab,
    /// UID of the feature to select after correction
    #[arg(long, requires = "run")]
    pub(crate) feature: Option<String>,
    /// Save the settled window as a PNG
    #[arg(long)]
    pub(crate) screenshot: Option<PathBuf>,
    /// Close after this many settled frames and any requested screenshot
    #[arg(long)]
    pub(crate) exit_after_frames: Option<u32>,
}

impl Launch {
    pub(crate) fn validate(&self) -> Result<(), clap::Error> {
        if let Some(path) = &self.data {
            match (is_csv(path), self.features.is_some()) {
                (true, false) => {
                    return Err(clap::Error::raw(
                        clap::error::ErrorKind::MissingRequiredArgument,
                        "CSV data requires --features <csv>",
                    ));
                }
                (false, true) => {
                    return Err(clap::Error::raw(
                        clap::error::ErrorKind::ArgumentConflict,
                        "--features is only used with CSV data",
                    ));
                }
                _ => {}
            }
        }
        Ok(())
    }
}

pub(crate) fn is_csv(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("csv"))
}
