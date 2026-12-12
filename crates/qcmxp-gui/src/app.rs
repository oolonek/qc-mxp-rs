use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, atomic::Ordering};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Context, RichText, Ui, emath::Numeric};
use egui_file_dialog::FileDialog;
use qcrsc::Config;
use qcrsc::tidy::Dataset;

use crate::analysis::Analyses;
use crate::capture::Capture;
use crate::charts::{self, BLUE, RED, TEAL};
use crate::components::{self, Components};
use crate::controls::{self, FilterSettings, PreviewSettings};
use crate::diagnostics::{self, Diagnostics};
use crate::explorer::{self, Explorer, FeatureView};
use crate::forest_view;
use crate::launch::{Launch, Tab, is_csv};
use crate::project::{self, Export, Project, ProjectError, ROLES, Workbook};
use crate::worker::{self, Job, Run};

pub(crate) struct Desktop {
    config: Config,
    project: Option<Project>,
    workbook: Option<Workbook>,
    csv_data: Option<PathBuf>,
    csv_features: Option<PathBuf>,
    drink_me: bool,
    filter_batch: Option<usize>,
    bank_enabled: bool,
    tab: Tab,
    run: Option<Arc<Run>>,
    engine: Option<Job<Option<Run>>>,
    elapsed: Option<Duration>,
    stale: bool,
    status: Option<(bool, String)>,
    picker: Option<(Pick, FileDialog)>,
    last_directory: Option<PathBuf>,
    explorer: Explorer,
    analyses: Analyses,
    diagnostics: Diagnostics,
    components: Components,
    launch_feature: Option<String>,
    capture: Option<Capture>,
    failed: Rc<Cell<bool>>,
}

#[derive(Clone, Copy)]
enum Pick {
    Workbook,
    CsvData,
    CsvFeatures,
    ReadConfig,
    Export(Export),
}

impl Desktop {
    pub(crate) fn new(context: &Context, launch: Launch, failed: Rc<Cell<bool>>) -> Self {
        context.set_theme(egui::Theme::Light);
        context.style_mut_of(egui::Theme::Light, |style| {
            style.spacing.item_spacing = egui::vec2(8.0, 4.0);
            style.spacing.button_padding = egui::vec2(8.0, 3.0);
            style.visuals.selection.bg_fill = Color32::from_rgb(205, 228, 242);
            style.visuals.selection.stroke = egui::Stroke::new(1.0, BLUE);
        });
        let config = Config::default();
        let capture = Capture::new(launch.screenshot, launch.exit_after_frames);
        let mut desktop = Self {
            explorer: Explorer::new(PreviewSettings::from_config(&config)),
            config,
            project: None,
            workbook: None,
            csv_data: None,
            csv_features: None,
            drink_me: false,
            filter_batch: None,
            bank_enabled: true,
            tab: launch.tab,
            run: None,
            engine: None,
            elapsed: None,
            stale: false,
            status: None,
            picker: None,
            last_directory: None,
            analyses: Analyses::default(),
            diagnostics: Diagnostics::default(),
            components: Components::default(),
            launch_feature: launch.feature,
            capture,
            failed,
        };
        let result = desktop.load_initial(launch.data, launch.features, launch.config);
        if let Err(error) = result {
            desktop.launch_error(error.to_string());
        } else if launch.run && !desktop.start(false) {
            desktop.launch_error(
                "No features pass the pre-filter. Adjust the filter to run correction.".to_owned(),
            );
        }
        desktop
    }

    fn load_initial(
        &mut self,
        data: Option<PathBuf>,
        features: Option<PathBuf>,
        configuration: Option<PathBuf>,
    ) -> Result<(), ProjectError> {
        if let Some(path) = configuration {
            self.config = project::read_config(&path)?;
            self.remember_directory(&path);
        }
        if let Some(data) = data {
            self.remember_directory(&data);
            if is_csv(&data) {
                if let Some(features) = features {
                    self.csv_data = Some(data);
                    self.csv_features = Some(features);
                    self.load_csv()?;
                }
            } else {
                self.workbook = Some(Workbook::new(data, &self.config)?);
                self.load_workbook()?;
            }
        }
        Ok(())
    }

    fn set_project(
        &mut self,
        path: &Path,
        data: Dataset,
        file_type: &str,
        data_table: String,
        feature_table: String,
    ) {
        let project = Project::new(path, data, &self.config, self.drink_me);
        self.config.project_name.clone_from(&project.label);
        self.config.file_type = file_type.to_owned();
        self.config.working_directory = path
            .parent()
            .map(|parent| parent.display().to_string())
            .unwrap_or_default();
        self.config.data_table = data_table;
        self.config.feature_table = feature_table;
        self.status = Some((false, format!("Loaded {}", project.label)));
        self.project = Some(project);
        self.run = None;
        self.elapsed = None;
        self.stale = false;
        self.filter_batch = None;
        self.analyses.replace_run();
        self.explorer = Explorer::new(PreviewSettings::from_config(&self.config));
        self.explorer.log_y = self.config.log_transformed_correction;
    }

    fn load_workbook(&mut self) -> Result<(), ProjectError> {
        if let Some(workbook) = &self.workbook {
            let data = workbook.load()?;
            let path = workbook.path.clone();
            let file_type = path
                .extension()
                .and_then(std::ffi::OsStr::to_str)
                .unwrap_or("xlsx");
            let table = workbook.sheets[workbook.data_sheet].clone();
            let features = workbook.sheets[workbook.feature_sheet].clone();
            self.set_project(&path, data, file_type, table, features);
        }
        Ok(())
    }

    fn load_csv(&mut self) -> Result<(), ProjectError> {
        if let (Some(data), Some(features)) = (&self.csv_data, &self.csv_features) {
            let dataset = Dataset::from_csv(data, features)?;
            let path = data.clone();
            let feature_label = project::file_label(features);
            self.set_project(
                &path,
                dataset,
                "csv",
                project::file_label(&path),
                feature_label,
            );
        }
        Ok(())
    }

    fn remember_directory(&mut self, path: &Path) {
        self.last_directory = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(Path::to_path_buf);
    }

    fn launch_error(&mut self, error: String) {
        if self.capture.is_some() {
            self.failed.set(true);
            eprintln!("qcmxp-gui: {error}");
        }
        self.status = Some((true, error));
    }

    fn set_config(&mut self, config: Config) {
        self.config = config;
        if let Some(project) = &mut self.project {
            project.refresh(&self.config, self.drink_me, self.drink_me);
        }
        if let Some(run) = &self.run {
            self.analyses
                .select_clean(run, &self.config, self.bank_enabled);
            self.stale = true;
        }
        self.explorer.settings = PreviewSettings::from_config(&self.config);
    }

    fn start(&mut self, bypass: bool) -> bool {
        let Some(project) = self
            .project
            .as_ref()
            .filter(|project| project.remaining > 0)
        else {
            return false;
        };
        let input = Arc::clone(&project.input);
        let filter = Arc::clone(&project.filter);
        let config = self.config.clone();
        self.engine = Some(Job::spawn(
            "Correction",
            project.remaining,
            move |progress| worker::correct_project(input, filter, config, bypass, progress),
        ));
        self.status = Some((
            false,
            if bypass {
                "Preparing uncorrected results"
            } else {
                "Correcting features"
            }
            .to_owned(),
        ));
        true
    }

    fn poll_engine(&mut self) {
        if let Some(job) = &mut self.engine
            && let Some(outcome) = job.take_result()
        {
            self.elapsed = Some(job.started.elapsed());
            self.engine = None;
            match outcome {
                Ok(Some(run)) => {
                    let features = &run.correction.corrected.features.uid;
                    let index = if let Some(uid) = self.launch_feature.take() {
                        match features.iter().position(|feature| *feature == uid) {
                            Some(index) => index,
                            None => {
                                self.launch_error(format!(
                                    "Feature '{uid}' is absent from the correction results."
                                ));
                                0
                            }
                        }
                    } else if let Some(previous) = &self.run {
                        let uid = previous
                            .correction
                            .corrected
                            .features
                            .uid
                            .get(self.explorer.selected);
                        features
                            .iter()
                            .position(|feature| Some(feature) == uid)
                            .unwrap_or(0)
                    } else {
                        0
                    };
                    if !features.is_empty() {
                        self.explorer.select(index, &run);
                    }
                    self.explorer.settings = PreviewSettings::from_config(&run.config);
                    self.analyses.replace_run();
                    self.analyses
                        .select_clean(&run, &self.config, self.bank_enabled);
                    self.stale = false;
                    if !self.status.as_ref().is_some_and(|(failed, _)| *failed) {
                        self.status = Some((
                            false,
                            format!(
                                "{} · {} features",
                                if run.correction.bypassed {
                                    "Bypass complete"
                                } else {
                                    "Correction complete"
                                },
                                features.len()
                            ),
                        ));
                    }
                    self.run = Some(Arc::new(run));
                }
                Ok(None) => self.status = Some((false, "Correction aborted".to_owned())),
                Err(error) => self.launch_error(error.to_string()),
            }
        }
    }

    fn pick(&mut self, purpose: Pick) {
        let (description, extensions) = match purpose {
            Pick::Workbook => ("Excel workbook", vec!["xlsx", "xls", "xlsm", "xlsb", "ods"]),
            Pick::CsvData
            | Pick::CsvFeatures
            | Pick::Export(Export::Corrected | Export::Report | Export::Cleaned) => {
                ("CSV", vec!["csv"])
            }
            Pick::ReadConfig | Pick::Export(Export::Config) => ("JSON", vec!["json"]),
        };
        let mut dialog = FileDialog::new()
            .as_modal(true)
            .add_file_filter_extensions(description, extensions)
            .default_file_filter(description);
        if let Some(path) = &self.last_directory {
            dialog = dialog.initial_directory(path.clone());
        }
        if let Pick::Export(export) = purpose {
            dialog = dialog.default_file_name(export.file_name());
            dialog.save_file();
        } else {
            dialog.pick_file();
        }
        self.picker = Some((purpose, dialog));
    }

    fn poll_picker(&mut self, context: &Context) {
        if let Some((purpose, dialog)) = &mut self.picker {
            dialog.update(context);
            if let Some(path) = dialog.take_picked() {
                let purpose = *purpose;
                self.picker = None;
                self.remember_directory(&path);
                let outcome = match purpose {
                    Pick::Workbook => Workbook::new(path, &self.config)
                        .map(|workbook| self.workbook = Some(workbook)),
                    Pick::CsvData => {
                        self.csv_data = Some(path);
                        Ok(())
                    }
                    Pick::CsvFeatures => {
                        self.csv_features = Some(path);
                        Ok(())
                    }
                    Pick::ReadConfig => project::read_config(&path).map(|config| {
                        self.set_config(config);
                        self.status =
                            Some((false, format!("Loaded {}", project::file_label(&path))));
                    }),
                    Pick::Export(export) => {
                        let result = if matches!(export, Export::Config) {
                            project::save_config(&path, &self.config)
                        } else if let Some(run) = &self.run {
                            export.save(&path, &self.config, run, &self.analyses.clean)
                        } else {
                            return;
                        };
                        result.map(|()| {
                            self.status = Some((false, format!("Saved {}", path.display())))
                        })
                    }
                };
                self.show_error(outcome);
            }
        }
    }

    fn show_error(&mut self, result: Result<(), ProjectError>) {
        if let Err(error) = result {
            self.status = Some((true, error.to_string()));
        }
    }

    fn automation_ready(&self) -> bool {
        if self.engine.is_some() {
            return false;
        }
        match (self.tab, &self.run) {
            (Tab::Config, Some(run)) if !run.correction.corrected.values.is_empty() => {
                self.analyses.preview_result(&self.explorer).is_some()
            }
            (Tab::Pca, Some(run)) if self.analyses.clean_count > 0 => self
                .analyses
                .pca_result(components::options(&self.config, run.config.remove_zeros))
                .is_some(),
            (Tab::Forest, Some(_)) if self.analyses.clean_count > 0 => {
                self.analyses.forest_result().is_some()
            }
            _ => true,
        }
    }

    fn header(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("QC:MXP").size(23.0).strong().color(BLUE));
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                for tab in Tab::ALL {
                    ui.selectable_value(&mut self.tab, tab, tab.label());
                }
            });
        });
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        egui::Panel::bottom("engine bar")
            .resizable(false)
            .show(ui, |ui| self.engine_controls(ui));
        egui::ScrollArea::vertical()
            .id_salt("sidebar scroll")
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                ui.add_enabled_ui(self.engine.is_none(), |ui| {
                    self.data_controls(ui);
                    ui.separator();
                    ui.heading("Feature inclusion");
                    let previous = FilterSettings::new(&self.config, self.drink_me);
                    let batches = self
                        .project
                        .as_ref()
                        .map_or(1, |project| project.filter.batches.len());
                    controls::prefilter(ui, &mut self.config, &mut self.drink_me, batches);
                    let current = FilterSettings::new(&self.config, self.drink_me);
                    if previous != current
                        && let Some(project) = &mut self.project
                    {
                        let rebuild = previous.drink_me != current.drink_me
                            || (self.drink_me && previous.relative_loq != current.relative_loq);
                        project.refresh(&self.config, self.drink_me, rebuild);
                        self.stale = self.run.is_some();
                    }
                    if let Some(project) = &self.project {
                        ui.label(
                            RichText::new(format!(
                                "{} / {} features remaining",
                                project.remaining,
                                project.original.values.len()
                            ))
                            .strong()
                            .color(TEAL),
                        );
                    }
                    ui.separator();
                    ui.heading("QC-RSC configuration");
                    let previous = self.config.clone();
                    controls::correction(ui, &mut self.config);
                    self.stale |= self.run.is_some() && previous != self.config;
                });
            });
    }

    fn data_controls(&mut self, ui: &mut Ui) {
        ui.heading("Data");
        ui.horizontal_wrapped(|ui| {
            if ui.button("Workbook…").clicked() {
                self.pick(Pick::Workbook);
            }
            if ui.button("Data CSV…").clicked() {
                self.pick(Pick::CsvData);
            }
            if ui.button("Feature CSV…").clicked() {
                self.pick(Pick::CsvFeatures);
            }
        });
        if let Some(workbook) = &mut self.workbook {
            let label = project::file_label(&workbook.path);
            ui.add(egui::Label::new(RichText::new(label).weak()).truncate());
            egui::Grid::new("workbook sheets")
                .num_columns(2)
                .show(ui, |ui| {
                    for (name, selected) in [
                        ("Data sheet", &mut workbook.data_sheet),
                        ("Feature sheet", &mut workbook.feature_sheet),
                    ] {
                        ui.label(name);
                        egui::ComboBox::from_id_salt(name)
                            .selected_text(&workbook.sheets[*selected])
                            .width(112.0)
                            .show_ui(ui, |ui| {
                                for (index, sheet) in workbook.sheets.iter().enumerate() {
                                    ui.selectable_value(selected, index, sheet);
                                }
                            });
                        ui.end_row();
                    }
                });
            if ui.button("Load sheets").clicked() {
                let result = self.load_workbook();
                self.show_error(result);
            }
        }
        if self.csv_data.is_some() || self.csv_features.is_some() {
            for (name, path) in [("Data", &self.csv_data), ("Features", &self.csv_features)] {
                let label = path
                    .as_deref()
                    .map_or_else(|| "Choose a CSV".to_owned(), project::file_label);
                ui.add(
                    egui::Label::new(RichText::new(format!("{name} · {label}")).weak()).truncate(),
                );
            }
            if ui
                .add_enabled(
                    self.csv_data.is_some() && self.csv_features.is_some(),
                    egui::Button::new("Load CSV pair"),
                )
                .clicked()
            {
                let result = self.load_csv();
                self.show_error(result);
            }
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Load config…").clicked() {
                self.pick(Pick::ReadConfig);
            }
            if ui.button("Save config…").clicked() {
                self.pick(Pick::Export(Export::Config));
            }
            if ui.button("Defaults").clicked() {
                let old = &self.config;
                self.set_config(Config {
                    working_directory: old.working_directory.clone(),
                    file_type: old.file_type.clone(),
                    project_name: old.project_name.clone(),
                    data_table: old.data_table.clone(),
                    feature_table: old.feature_table.clone(),
                    ..Config::default()
                });
                self.bank_enabled = true;
                self.status = Some((false, "Configuration defaults restored".to_owned()));
                if let Some(run) = &self.run {
                    self.analyses
                        .select_clean(run, &self.config, self.bank_enabled);
                }
            }
        });
        if let Some(project) = &self.project {
            let counts = project.counts;
            ui.small(format!(
                "{} features · {} batches · {} injections",
                project.original.values.len(),
                project.filter.batches.len(),
                project.original.rows()
            ));
            ui.small(format!(
                "{} QC · {} Reference · {} Blank · {} Sample",
                counts[1], counts[2], counts[3], counts[0]
            ));
        }
    }

    fn engine_controls(&mut self, ui: &mut Ui) {
        ui.heading("Engine");
        let can_run = self.engine.is_none()
            && self
                .project
                .as_ref()
                .is_some_and(|project| project.remaining > 0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    can_run,
                    egui::Button::new("Run").fill(Color32::from_rgb(201, 226, 244)),
                )
                .clicked()
            {
                self.start(false);
            }
            if ui
                .add_enabled(can_run, egui::Button::new("Bypass"))
                .clicked()
            {
                self.start(true);
            }
            let can_abort = self
                .engine
                .as_ref()
                .is_some_and(|job| !job.progress.cancel.load(Ordering::Relaxed));
            if ui
                .add_enabled(can_abort, egui::Button::new("Abort"))
                .clicked()
                && let Some(job) = &self.engine
            {
                job.abort();
                self.status = Some((false, "Aborting correction…".to_owned()));
            }
        });
        if let Some(job) = &self.engine {
            progress_bar(ui, job);
        } else if let Some(elapsed) = self.elapsed {
            ui.small(format!("Elapsed  {:.2} s", elapsed.as_secs_f64()));
        } else {
            ui.small(if self.project.is_some() {
                "Ready for correction"
            } else {
                "Load data to continue"
            });
        }
    }

    fn overview(&mut self, ui: &mut Ui) {
        let Some(project) = &self.project else {
            charts::empty(
                ui,
                "Load a project",
                "Choose a workbook and its Data and Feature sheets, or select the Data and Feature CSV files.",
            );
            return;
        };
        ui.add(egui::Label::new(RichText::new(&project.label).size(23.0).strong()).truncate());
        ui.weak("Repeat-injection quality control and batch correction");
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            metric(ui, project.original.values.len(), "Input features");
            metric(ui, project.filter.batches.len(), "Batches");
            for (index, role) in ROLES.into_iter().enumerate() {
                if project.counts[index] > 0 || index < 4 {
                    metric(ui, project.counts[index], role.label());
                }
            }
        });
        ui.add_space(14.0);
        ui.heading("Feature inclusion preview");
        ui.label(format!(
            "{} features remaining of {} input features",
            project.remaining,
            project.original.values.len()
        ));
        if project.below_loq > 0 {
            ui.small(format!(
                "{} features removed by the blank LOQ step",
                project.below_loq
            ));
        }
        diagnostics::missing_qc(
            ui,
            &project.filter,
            self.config.missing_qc_pre_filter_percentage,
            &mut self.filter_batch,
            (ui.available_height() * 0.63).clamp(235.0, 470.0),
        );
        if let Some(run) = &self.run {
            ui.add_space(10.0);
            ui.heading(if run.correction.bypassed {
                "Bypass results"
            } else {
                "Correction results"
            });
            ui.horizontal_wrapped(|ui| {
                metric(ui, run.after_reports.len(), "Corrected features");
                metric(ui, self.analyses.clean_count, "Clean features");
                metric(ui, self.analyses.enough_count, "Pass missing sample filter");
            });
            ui.horizontal_wrapped(|ui| {
                if ui.button("Explore features").clicked() {
                    self.tab = Tab::Feature;
                }
                if ui.button("Inspect cleaning").clicked() {
                    self.tab = Tab::Cleaning;
                }
                if ui.button("Export results").clicked() {
                    self.tab = Tab::Export;
                }
            });
        }
    }

    fn tab_body(&mut self, ui: &mut Ui) {
        if self.tab == Tab::Main {
            self.overview(ui);
            return;
        }
        let Some(run) = self.run.as_ref() else {
            if self.tab == Tab::Export {
                self.exports(ui);
            } else {
                charts::empty(
                    ui,
                    "Correction results required",
                    "Load a project and choose Run or Bypass to explore the data.",
                );
            }
            return;
        };
        let run = Arc::clone(run);
        if self.stale {
            ui.colored_label(
                BLUE,
                "Results are from the last run. Run again to use the current correction settings.",
            );
        }
        match self.tab {
            Tab::Main => unreachable!(),
            Tab::Feature | Tab::Config => self.explore(ui, &run),
            Tab::Cleaning => self.cleaning(ui, &run),
            Tab::Plots => {
                let settings = controls::clean_settings(&self.config, self.bank_enabled);
                if let Some(feature) =
                    self.diagnostics
                        .plots(ui, &run, &self.analyses.clean, settings)
                {
                    self.show_feature(&run, feature);
                }
            }
            Tab::Pca => self.pca(ui, &run),
            Tab::Forest => self.forest(ui, &run),
            Tab::Export => self.exports(ui),
        }
    }

    fn show_feature(&mut self, run: &Run, feature: usize) {
        self.explorer.select(feature, run);
        self.tab = Tab::Feature;
    }

    fn explore(&mut self, ui: &mut Ui, run: &Run) {
        if run.correction.corrected.values.is_empty() {
            charts::empty(
                ui,
                "No corrected features",
                "Adjust the inclusion pre-filter to keep a feature.",
            );
            return;
        }
        let live = self.tab == Tab::Config;
        egui::Panel::left("feature list")
            .resizable(true)
            .default_size(218.0)
            .size_range(170.0..=310.0)
            .show(ui, |ui| {
                if live {
                    ui.heading("Live correction");
                    self.explorer
                        .settings
                        .controls(ui, "local correction model");
                    if ui
                        .add_enabled(
                            self.engine.is_none(),
                            egui::Button::new("Copy settings to main config"),
                        )
                        .clicked()
                    {
                        self.explorer.settings.apply(&mut self.config);
                        self.stale = true;
                        self.status = Some((
                            false,
                            "Explorer settings copied to the main configuration".to_owned(),
                        ));
                    }
                    if explorer::is_manual(self.explorer.settings) {
                        ui.small("Manual QC flags apply to this preview only.");
                    }
                    ui.separator();
                }
                self.explorer.picker(ui, run, &self.analyses.clean);
            });
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(self.tab.label())
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    self.explorer.heading(
                        ui,
                        &run.correction.corrected.features,
                        &self.analyses.clean,
                    );
                    let feature = self.explorer.selected;
                    if !live {
                        FeatureView::completed(run, feature).show(ui, self.explorer.log_y, None);
                        return;
                    }
                    if let Some(result) = self.analyses.preview_result(&self.explorer) {
                        match result {
                            Ok(preview) => {
                                let manual = explorer::is_manual(self.explorer.settings)
                                    .then_some(self.explorer.manual.as_mut_slice());
                                if FeatureView::preview(
                                    run,
                                    feature,
                                    preview,
                                    self.explorer.settings.within,
                                )
                                .show(
                                    ui,
                                    self.explorer.log_y,
                                    manual,
                                ) {
                                    self.explorer.manual_revision += 1;
                                }
                            }
                            Err(error) => {
                                ui.colored_label(RED, error.to_string());
                            }
                        }
                    } else {
                        ui.spinner();
                        ui.label("Recalculating the selected feature…");
                    }
                });
        });
    }

    fn cleaning(&mut self, ui: &mut Ui, run: &Run) {
        ui.heading("Feature cleaning");
        let old = controls::clean_settings(&self.config, self.bank_enabled);
        ui.columns(2, |columns| {
            let [filters, summary] = columns else {
                unreachable!()
            };
            controls::cleaning(filters, &mut self.config, &mut self.bank_enabled);
            let current = controls::clean_settings(&self.config, self.bank_enabled);
            if old != current {
                self.analyses
                    .select_clean(run, &self.config, self.bank_enabled);
            }
            metric(summary, self.analyses.clean_count, "Clean features");
            metric(
                summary,
                self.analyses.enough_count,
                "Pass missing sample filter",
            );
            metric(summary, run.after_reports.len(), "Available features");
            if summary.button("Open all correction plots").clicked() {
                self.tab = Tab::Plots;
            }
        });
        ui.add_space(13.0);
        ui.separator();
        ui.small("Click a point to open the feature explorer.");
        let current = controls::clean_settings(&self.config, self.bank_enabled);
        if let Some(feature) = self.diagnostics.precision(
            ui,
            run,
            &self.analyses.clean,
            current,
            (ui.available_height() - 28.0).max(220.0),
        ) {
            self.show_feature(run, feature);
        }
    }

    fn pca(&mut self, ui: &mut Ui, run: &Run) {
        components::controls(ui, &mut self.config);
        if self.analyses.clean_count == 0 {
            charts::empty(
                ui,
                "No clean features",
                "Adjust the cleaning filters before running PCA.",
            );
        } else if let Some(result) = self
            .analyses
            .pca_result(components::options(&self.config, run.config.remove_zeros))
        {
            match result {
                Ok(Ok(model)) => self.components.scores(
                    ui,
                    &run.correction.corrected,
                    &run.correction.batches,
                    model,
                ),
                Ok(Err(error)) => charts::empty(ui, "PCA unavailable", &error.to_string()),
                Err(error) => {
                    ui.colored_label(RED, error.to_string());
                }
            }
        } else {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Fitting PCA…");
            });
        }
    }

    fn forest(&mut self, ui: &mut Ui, run: &Run) {
        ui.heading("Forest plot");
        ui.label("Paired QC bootstrap intervals for the change in coefficient of variation.");
        ui.horizontal(|ui| {
            ui.label("Resamples per feature");
            ui.add(egui::DragValue::new(&mut self.analyses.resamples).range(1..=100_000));
            ui.weak("95% confidence intervals");
        });
        ui.separator();
        if self.analyses.clean_count == 0 {
            charts::empty(
                ui,
                "No clean features",
                "Adjust the cleaning filters to include features in the forest plot.",
            );
        } else if let Some(result) = self.analyses.forest_result() {
            match result {
                Ok(Some(forest)) => {
                    if let Some(feature) =
                        forest_view::plot(ui, forest, &run.correction.corrected.features)
                    {
                        self.show_feature(run, feature);
                    }
                }
                Ok(None) => {
                    ui.weak("Bootstrap cancelled");
                }
                Err(error) => {
                    ui.colored_label(RED, error.to_string());
                }
            }
        } else if let Some(job) = self.analyses.forest.job() {
            ui.label("Bootstrapping clean features…");
            progress_bar(ui, job);
        } else {
            ui.spinner();
        }
    }

    fn exports(&mut self, ui: &mut Ui) {
        ui.heading("Export");
        ui.label("Save the current configuration and the last completed run.");
        for export in Export::ALL {
            if ui
                .add_enabled(
                    self.run.is_some() || matches!(export, Export::Config),
                    egui::Button::new(format!("{}…", export.label())),
                )
                .clicked()
            {
                self.pick(Pick::Export(export));
            }
        }
    }
}

impl eframe::App for Desktop {
    fn logic(&mut self, context: &Context, _frame: &mut eframe::Frame) {
        self.poll_engine();
        if let Some(run) = &self.run {
            self.analyses
                .advance(self.tab, run, &self.config, &self.explorer);
        }
        if self.engine.is_some()
            || self.analyses.pca.job().is_some()
            || self.analyses.preview.job().is_some()
            || self.analyses.forest.job().is_some()
        {
            context.request_repaint_after(Duration::from_millis(40));
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("app header").show(ui, |ui| self.header(ui));
        if let Some((error, status)) = &self.status {
            egui::Panel::bottom("app status").show(ui, |ui| {
                if *error {
                    ui.colored_label(RED, status);
                } else {
                    ui.small(status);
                }
            });
        }
        egui::Panel::left("main controls")
            .resizable(true)
            .default_size(322.0)
            .size_range(300.0..=430.0)
            .show(ui, |ui| self.sidebar(ui));
        egui::CentralPanel::default().show(ui, |ui| self.tab_body(ui));
        let context = ui.ctx();
        self.poll_picker(context);
        if self.failed.get() {
            context.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let ready = self.automation_ready();
        if let Some(capture) = &mut self.capture {
            match capture.advance(context, ready) {
                Ok(true) => self.capture = None,
                Ok(false) => {}
                Err(error) => {
                    self.launch_error(error.to_string());
                    self.capture = None;
                    context.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }
}

fn progress_bar<Output>(ui: &mut Ui, job: &Job<Output>) {
    let done = job.progress.done.load(Ordering::Relaxed);
    let total = job.total;
    let ratio = if total == 0 {
        0.0
    } else {
        f32::from_f64(charts::count(done) / charts::count(total))
    };
    ui.add(egui::ProgressBar::new(ratio).text(format!("{done} / {total} features")));
    ui.small(format!(
        "Elapsed  {:.2} s",
        Instant::now().duration_since(job.started).as_secs_f64()
    ));
}

fn metric(ui: &mut Ui, value: usize, label: &str) {
    egui::Frame::new()
        .fill(Color32::from_rgb(235, 241, 247))
        .corner_radius(5)
        .inner_margin(egui::Margin::symmetric(12, 7))
        .show(ui, |ui| {
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(value.to_string())
                        .size(20.0)
                        .strong()
                        .color(BLUE),
                );
                ui.small(label);
            });
        });
}
