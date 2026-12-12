use eframe::egui::{self, Ui};
use qcrsc::Config;
use qcrsc::config::{
    BetweenBatchMode, BlankRatioMethod, CleanMissingMode, CrossValidation, FilterBankMode,
    OutlierMethod, OutlierReplacement, PreFilterMode, WithinBatchMode,
};
use qcrsc::pipeline::{CleanSettings, DEFAULT_SEED};

pub(crate) fn choices<Value: Copy + PartialEq>(
    ui: &mut Ui,
    name: &str,
    value: &mut Value,
    options: &[Value],
    label: impl Fn(Value) -> &'static str,
) {
    ui.label(name);
    egui::ComboBox::from_id_salt(name)
        .width(120.0)
        .selected_text(label(*value))
        .show_ui(ui, |ui| {
            for &option in options {
                ui.selectable_value(value, option, label(option));
            }
        });
    ui.end_row();
}

pub(crate) fn field<Value: egui::emath::Numeric>(
    ui: &mut Ui,
    label: &str,
    value: &mut Value,
    range: std::ops::RangeInclusive<Value>,
    speed: f64,
    suffix: &str,
) {
    ui.label(label);
    ui.add(
        egui::DragValue::new(value)
            .range(range)
            .speed(speed)
            .suffix(suffix)
            .clamp_existing_to_range(false),
    );
    ui.end_row();
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct PreviewSettings {
    pub(crate) within: WithinBatchMode,
    pub(crate) method: OutlierMethod,
    ci: f64,
    replacement: OutlierReplacement,
    validation: CrossValidation,
    repetitions: usize,
}

impl PreviewSettings {
    pub(crate) fn from_config(config: &Config) -> Self {
        Self {
            within: config.within_batch_correction_mode,
            method: config.outlier_detection_method,
            ci: config.outlier_detection_ci,
            replacement: config.outlier_replacement_strategy,
            validation: config.qcrsc_cv_method,
            repetitions: config.qcrsc_mc_reps,
        }
    }

    pub(crate) fn apply(self, config: &mut Config) {
        config.within_batch_correction_mode = self.within;
        config.outlier_detection_method = self.method;
        config.outlier_detection_ci = self.ci;
        config.outlier_replacement_strategy = self.replacement;
        config.qcrsc_cv_method = self.validation;
        config.qcrsc_mc_reps = self.repetitions;
    }

    pub(crate) fn controls(&mut self, ui: &mut Ui, id: &'static str) {
        egui::Grid::new(id)
            .num_columns(2)
            .spacing([9.0, 4.0])
            .show(ui, |ui| {
                choices(
                    ui,
                    "Within batch",
                    &mut self.within,
                    WithinBatchMode::ALL,
                    WithinBatchMode::label,
                );
                choices(
                    ui,
                    "Outlier method",
                    &mut self.method,
                    OutlierMethod::ALL,
                    OutlierMethod::label,
                );
                field(ui, "Outlier CI", &mut self.ci, 0.01..=0.999, 0.005, "");
                choices(
                    ui,
                    "Replacement",
                    &mut self.replacement,
                    OutlierReplacement::ALL,
                    OutlierReplacement::label,
                );
                choices(
                    ui,
                    "CV method",
                    &mut self.validation,
                    CrossValidation::ALL,
                    CrossValidation::label,
                );
                field(
                    ui,
                    "Monte Carlo reps",
                    &mut self.repetitions,
                    1..=usize::MAX,
                    1.0,
                    "",
                );
            });
    }
}

#[derive(PartialEq)]
pub(crate) struct FilterSettings {
    mode: PreFilterMode,
    missing: f64,
    batches: i64,
    blank_loq: bool,
    pub(crate) relative_loq: f64,
    pub(crate) drink_me: bool,
}

impl FilterSettings {
    pub(crate) fn new(config: &Config, drink_me: bool) -> Self {
        Self {
            mode: config.missing_qc_pre_filter_mode,
            missing: config.missing_qc_pre_filter_percentage,
            batches: config.missing_qc_pre_filter_batch_n,
            blank_loq: config.loq_filter,
            relative_loq: config.relative_loq,
            drink_me,
        }
    }
}

pub(crate) fn prefilter(ui: &mut Ui, config: &mut Config, drink_me: &mut bool, batches: usize) {
    egui::Grid::new("prefilter controls")
        .num_columns(2)
        .spacing([9.0, 4.0])
        .show(ui, |ui| {
            choices(
                ui,
                "Missing QC mode",
                &mut config.missing_qc_pre_filter_mode,
                PreFilterMode::ALL,
                PreFilterMode::label,
            );
            field(
                ui,
                "Maximum missing QC",
                &mut config.missing_qc_pre_filter_percentage,
                0.0..=100.0,
                1.0,
                " %",
            );
            ui.add_enabled_ui(
                config.missing_qc_pre_filter_mode == PreFilterMode::NBatch,
                |ui| ui.label("Batches to pass"),
            );
            ui.add_enabled(
                config.missing_qc_pre_filter_mode == PreFilterMode::NBatch,
                egui::DragValue::new(&mut config.missing_qc_pre_filter_batch_n)
                    .range(1..=i64::try_from(batches.max(1)).unwrap_or(i64::MAX))
                    .clamp_existing_to_range(false),
            );
            ui.end_row();
            field(
                ui,
                "Relative LOQ",
                &mut config.relative_loq,
                0.0..=f64::MAX,
                0.05,
                " ×",
            );
        });
    ui.checkbox(
        &mut config.loq_filter,
        "Count QCs below blank LOQ as missing",
    );
    ui.checkbox(drink_me, "Apply blank LOQ to data (drink me)").on_hover_text("Values below each batch's blank limit become missing in the correction input. The source file is unchanged.");
}

pub(crate) fn correction(ui: &mut Ui, config: &mut Config) {
    ui.checkbox(
        &mut config.log_transformed_correction,
        "Log-transformed correction",
    );
    ui.checkbox(
        &mut config.remove_zeros,
        "Treat non-positive values as missing",
    );
    let mut settings = PreviewSettings::from_config(config);
    settings.controls(ui, "main correction model");
    settings.apply(config);
    egui::Grid::new("main correction project")
        .num_columns(2)
        .spacing([9.0, 4.0])
        .show(ui, |ui| {
            choices(
                ui,
                "Between batches",
                &mut config.between_batch_correction_mode,
                BetweenBatchMode::ALL,
                BetweenBatchMode::label,
            );
            choices(
                ui,
                "Blank ratio method",
                &mut config.blank_ratio_method,
                BlankRatioMethod::ALL,
                BlankRatioMethod::label,
            );
        });
    ui.checkbox(&mut config.parallel_process, "Parallel processing");
    ui.horizontal(|ui| {
        let mut use_seed = config.random_seed.is_some();
        if ui.checkbox(&mut use_seed, "Custom random seed").changed() {
            config.random_seed = use_seed.then_some(DEFAULT_SEED);
        }
        if let Some(seed) = &mut config.random_seed {
            let mut text = seed.to_string();
            let mut draft = ui.data_mut(|data| {
                data.get_temp::<String>(ui.scope_id().with("seed"))
                    .unwrap_or_else(|| std::mem::take(&mut text))
            });
            let response = ui.add(egui::TextEdit::singleline(&mut draft).desired_width(130.0));
            if response.changed()
                && let Ok(value) = draft.parse()
            {
                *seed = value;
            }
            if response.has_focus() {
                ui.data_mut(|data| data.insert_temp(ui.scope_id().with("seed"), draft));
            } else {
                ui.data_mut(|data| data.remove::<String>(ui.scope_id().with("seed")));
            }
        }
    });
}

pub(crate) fn cleaning(ui: &mut Ui, config: &mut Config, enabled: &mut bool) {
    ui.checkbox(enabled, "Enable filter bank");
    ui.add_enabled_ui(*enabled, |ui| {
        egui::Grid::new("clean thresholds")
            .num_columns(2)
            .spacing([10.0, 5.0])
            .show(ui, |ui| {
                choices(
                    ui,
                    "Filter bank mode",
                    &mut config.clean_filter_bank_mode,
                    FilterBankMode::ALL,
                    FilterBankMode::label,
                );
                ui.label("Filter on");
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut config.clean_filter_on_qc, true, "QC");
                    ui.selectable_value(&mut config.clean_filter_on_qc, false, "Reference");
                });
                ui.end_row();
                let rsd_label = if config.clean_filter_on_qc {
                    "QC RSD maximum"
                } else {
                    "Reference RSD maximum"
                };
                for (label, value) in [
                    (rsd_label, &mut config.clean_filter_qc_rsd),
                    ("Sample RSD minimum", &mut config.clean_filter_sample_rsd),
                    ("D-ratio maximum", &mut config.clean_filter_d_ratio),
                    ("Blank ratio maximum", &mut config.clean_filter_blank_ratio),
                ] {
                    ui.label(label);
                    ui.add(
                        egui::Slider::new(value, 0.0..=100.0)
                            .suffix(" %")
                            .max_decimals(1),
                    );
                    ui.end_row();
                }
            });
    });
    ui.small("A maximum of 100% disables that threshold.");
    ui.separator();
    egui::Grid::new("clean missing")
        .num_columns(2)
        .spacing([10.0, 5.0])
        .show(ui, |ui| {
            choices(
                ui,
                "Missing sample mode",
                &mut config.clean_missing_sample_filter_mode,
                CleanMissingMode::ALL,
                CleanMissingMode::label,
            );
            field(
                ui,
                "Maximum missing samples",
                &mut config.clean_missing_sample_filter_percentage,
                0.0..=100.0,
                1.0,
                " %",
            );
        });
}

pub(crate) const fn clean_settings(config: &Config, enabled: bool) -> CleanSettings {
    CleanSettings {
        enabled,
        ..CleanSettings::from_config(config)
    }
}
