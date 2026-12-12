use eframe::egui::{self, RichText, Stroke, Ui};
use egui_plot::{HLine, Line, LineStyle, MarkerShape, VLine};
use qcrsc::config::{OutlierMethod, WithinBatchMode};
use qcrsc::pipeline::FeatureReport;
use qcrsc::tidy::{Dataset, FeatureTable, SampleType};
use rand::Rng;

use crate::charts::{self, GRID, PALETTE, TEAL, VIOLET};
use crate::controls::PreviewSettings;
use crate::project::ROLES;
use crate::worker::{Preview, Run};

pub(crate) struct Explorer {
    pub(crate) selected: usize,
    pub(crate) log_y: bool,
    pub(crate) settings: PreviewSettings,
    pub(crate) manual: Vec<bool>,
    pub(crate) manual_revision: u64,
    search: String,
}

impl Explorer {
    pub(crate) fn new(settings: PreviewSettings) -> Self {
        Self {
            selected: 0,
            log_y: true,
            settings,
            manual: Vec::new(),
            manual_revision: 0,
            search: String::new(),
        }
    }

    pub(crate) fn select(&mut self, feature: usize, run: &Run) {
        self.selected = feature;
        self.manual_revision += 1;
        self.manual = run.correction.outliers[feature].clone();
    }

    pub(crate) fn picker(&mut self, ui: &mut Ui, run: &Run, clean: &[bool]) {
        let features = &run.correction.corrected.features;
        ui.heading("Features");
        ui.add(
            egui::TextEdit::singleline(&mut self.search)
                .hint_text("Search UID or name")
                .desired_width(f32::INFINITY),
        );
        let query = self.search.trim().to_lowercase();
        let filtered = (!query.is_empty()).then(|| {
            features
                .uid
                .iter()
                .zip(&features.name)
                .enumerate()
                .filter_map(|(index, (uid, name))| {
                    (uid.to_lowercase().contains(&query) || name.to_lowercase().contains(&query))
                        .then_some(index)
                })
                .collect::<Vec<_>>()
        });
        let length = filtered.as_ref().map_or(features.uid.len(), Vec::len);
        let index_at = |row| filtered.as_ref().map_or(row, |list| list[row]);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(length > 0, egui::Button::new("Random feature"))
                .clicked()
            {
                let current = (0..length).find(|row| index_at(*row) == self.selected);
                let row = if let Some(current) = current.filter(|_| length > 1) {
                    let random = rand::rng().random_range(0..length - 1);
                    random + usize::from(random >= current)
                } else {
                    rand::rng().random_range(0..length)
                };
                self.select(index_at(row), run);
            }
            ui.weak(length.to_string());
        });
        ui.separator();
        let row_height = ui.spacing().interact_size.y;
        egui::ScrollArea::vertical()
            .auto_shrink([false; 2])
            .show_rows(ui, row_height, length, |ui, rows| {
                for row in rows {
                    let index = index_at(row);
                    let uid = &features.uid[index];
                    let name = &features.name[index];
                    let label = if uid == name || name.is_empty() {
                        uid.clone()
                    } else {
                        format!("{uid}  {name}")
                    };
                    let text = if clean[index] {
                        RichText::new(&label).color(TEAL)
                    } else {
                        RichText::new(&label)
                    };
                    if ui
                        .add(egui::Button::selectable(self.selected == index, text).truncate())
                        .on_hover_text(&label)
                        .clicked()
                    {
                        self.select(index, run);
                    }
                }
            });
    }

    pub(crate) fn heading(&mut self, ui: &mut Ui, features: &FeatureTable, clean: &[bool]) {
        let uid = &features.uid[self.selected];
        let name = &features.name[self.selected];
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(RichText::new(uid).size(21.0).strong()).truncate());
            ui.checkbox(&mut self.log_y, "Log intensity");
            charts::key(
                ui,
                if clean[self.selected] {
                    TEAL
                } else {
                    charts::GREY
                },
                if clean[self.selected] {
                    "Clean"
                } else {
                    "Excluded"
                },
            );
        });
        if name != uid && !name.is_empty() {
            ui.add(egui::Label::new(RichText::new(name).weak()).truncate())
                .on_hover_text(name);
        }
    }
}

pub(crate) struct FeatureView<'data> {
    raw: &'data Dataset,
    feature: usize,
    before: &'data [f64],
    after: &'data [f64],
    drift: &'data [f64],
    flags: Outliers<'data>,
    gamma: &'data [f64],
    epsilon: &'data [f64],
    cv_mse: &'data [Vec<f64>],
    batches: &'data [i64],
    before_report: &'data FeatureReport,
    after_report: &'data FeatureReport,
    mode: WithinBatchMode,
}

#[derive(Clone, Copy)]
enum Outliers<'data> {
    QcAndReference(&'data [bool], &'data [bool]),
    Combined(&'data [bool]),
}

impl Outliers<'_> {
    fn has(self, row: usize) -> bool {
        match self {
            Self::QcAndReference(qc, reference) => qc[row] || reference[row],
            Self::Combined(flags) => flags[row],
        }
    }
}

impl<'data> FeatureView<'data> {
    pub(crate) fn completed(run: &'data Run, feature: usize) -> Self {
        let corrected = &run.correction;
        Self {
            raw: &run.raw,
            feature,
            before: &run.raw.values[corrected.source_features[feature]],
            after: &corrected.corrected.values[feature],
            drift: &corrected.curves[feature],
            flags: Outliers::QcAndReference(
                &corrected.outliers[feature],
                &corrected.reference_outliers[feature],
            ),
            gamma: &corrected.gamma[feature],
            epsilon: &corrected.epsilon[feature],
            cv_mse: &corrected.cv_mse[feature],
            batches: &corrected.batches,
            before_report: &run.before_reports[feature],
            after_report: &run.after_reports[feature],
            mode: run.config.within_batch_correction_mode,
        }
    }

    pub(crate) fn preview(
        run: &'data Run,
        feature: usize,
        preview: &'data Preview,
        within: WithinBatchMode,
    ) -> Self {
        Self {
            after: &preview.values,
            drift: &preview.curve,
            flags: Outliers::Combined(&preview.outliers),
            gamma: &preview.gamma,
            epsilon: &preview.epsilon,
            cv_mse: &preview.cv_mse,
            before_report: &preview.before_report,
            after_report: &preview.after_report,
            mode: within,
            ..Self::completed(run, feature)
        }
    }

    pub(crate) fn show(&self, ui: &mut Ui, log: bool, manual: Option<&mut [bool]>) -> bool {
        let manual_mode = manual.is_some();
        ui.horizontal_wrapped(|ui| {
            for role in ROLES
                .into_iter()
                .filter(|role| self.raw.sample_type.contains(role))
            {
                charts::key(ui, charts::role_style(role).0, role.label());
            }
            charts::key(ui, TEAL, "Drift fit");
            charts::key(ui, VIOLET, "Outlier");
        });
        if manual_mode {
            ui.small("Click a QC in the raw chart to toggle its outlier flag.");
        }
        let bounds = charts::range(
            self.before
                .iter()
                .chain(self.after)
                .chain(self.drift)
                .map(|value| charts::scale_value(*value, log)),
        );
        let height = ((ui.available_height() - 295.0) / 2.0).clamp(130.0, 310.0);
        let selected = self.control(ui, true, log, height, bounds, manual.as_deref());
        self.control(ui, false, log, height, bounds, None);
        let mut changed = false;
        if let (Some(row), Some(flags)) = (selected, manual) {
            flags[row] = !flags[row];
            changed = true;
        }
        ui.add_space(5.0);
        ui.columns(2, |columns| {
            self.summary(&mut columns[0]);
            self.cv(&mut columns[1]);
        });
        changed
    }

    fn control(
        &self,
        ui: &mut Ui,
        before: bool,
        log: bool,
        height: f32,
        bounds: Option<(f64, f64)>,
        manual: Option<&[bool]>,
    ) -> Option<usize> {
        let values = if before { self.before } else { self.after };
        let position = |row: usize| [self.raw.order[row], charts::scale_value(values[row], log)];
        let flag = |row| {
            if self.raw.sample_type[row] == SampleType::Qc {
                manual.map_or_else(|| self.flags.has(row), |manual| manual[row])
            } else {
                self.flags.has(row)
            }
        };
        ui.strong(if before {
            "Raw intensity"
        } else {
            "Corrected intensity"
        });
        let mut plot = charts::canvas(ui, ("control", self.feature, before, log))
            .height(height)
            .link_axis(
                ui.scope_id().with(("injection", self.feature)),
                [true, false],
            )
            .y_axis_label(if log {
                "Intensity (log10)"
            } else {
                "Intensity"
            })
            .y_axis_formatter(|tick, _| charts::axis_value(tick.value))
            .y_axis_min_width(58.0)
            .allow_scroll(false)
            .sense(egui::Sense::click_and_drag());
        if !before {
            plot = plot.x_axis_label("Injection order");
        }
        if let Some((&first, &last)) = self.raw.order.first().zip(self.raw.order.last()) {
            plot = plot.include_x(first).include_x(last);
        }
        if let Some((low, high)) = bounds {
            plot = plot.include_y(low).include_y(high);
        }
        let response = plot.show(ui, |plot| {
            let mut first = 0;
            for last in (1..self.raw.rows())
                .filter(|&row| self.raw.batch[row] != self.raw.batch[row - 1])
                .chain(std::iter::once(self.raw.rows()))
            {
                if first > 0 {
                    let boundary = f64::midpoint(self.raw.order[first - 1], self.raw.order[first]);
                    plot.vline(
                        VLine::new("Batch boundary", boundary)
                            .color(GRID)
                            .style(LineStyle::dashed_dense())
                            .allow_hover(false),
                    );
                }
                if before {
                    let mut segment = Vec::new();
                    for row in first..last {
                        let value = charts::scale_value(self.drift[row], log);
                        if value.is_finite() {
                            segment.push([self.raw.order[row], value]);
                        } else if !segment.is_empty() {
                            plot.line(
                                Line::new("Drift fit", std::mem::take(&mut segment))
                                    .color(TEAL)
                                    .width(2.0),
                            );
                        }
                    }
                    if !segment.is_empty() {
                        plot.line(Line::new("Drift fit", segment).color(TEAL).width(2.0));
                    }
                }
                first = last;
            }
            for role in ROLES {
                let (color, shape) = charts::role_style(role);
                plot.points(charts::points(
                    role.label(),
                    (0..self.raw.rows())
                        .filter(|&row| self.raw.sample_type[row] == role)
                        .map(position),
                    color,
                    shape,
                    if role == SampleType::Sample { 3.0 } else { 4.0 },
                ));
            }
            plot.points(
                charts::points(
                    "Outlier",
                    (0..self.raw.rows()).filter(|&row| flag(row)).map(position),
                    VIOLET,
                    MarkerShape::Circle,
                    7.0,
                )
                .filled(false),
            );
        });
        if let Some(pointer) = response.response.hover_pos()
            && let Some(row) = charts::closest(
                &response,
                pointer,
                (0..self.raw.rows()).map(|row| (row, position(row))),
            )
        {
            response.response.clone().on_hover_text(format!(
                "{} · {} · Batch {}\nOrder {} · Intensity {}",
                self.raw.sample_id[row],
                self.raw.sample_type[row].label(),
                self.raw.batch[row],
                self.raw.order[row],
                charts::number(values[row])
            ));
        }
        manual.and_then(|_| {
            charts::clicked(
                &response,
                (0..self.raw.rows())
                    .filter(|&row| self.raw.sample_type[row] == SampleType::Qc)
                    .map(|row| (row, position(row))),
            )
        })
    }

    fn summary(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.strong("Feature statistics (%)");
            ui.weak(format!(
                "{} outliers",
                (0..self.raw.rows())
                    .filter(|&row| self.flags.has(row))
                    .count()
            ));
        });
        let before = &self.before_report.complete;
        let after = &self.after_report.complete;
        egui::Grid::new("feature stats")
            .striped(true)
            .min_col_width(58.0)
            .show(ui, |ui| {
                for title in ["", "Before", "After"] {
                    ui.strong(title);
                }
                ui.end_row();
                for (label, before, after) in [
                    ("QC RSD", before.qc_rsd, after.qc_rsd),
                    ("Sample RSD", before.sample_rsd, after.sample_rsd),
                    ("D-ratio", before.d_ratio, after.d_ratio),
                    ("Blank ratio", before.blank_ratio, after.blank_ratio),
                ] {
                    ui.label(label);
                    ui.monospace(charts::number(before));
                    ui.monospace(charts::number(after));
                    ui.end_row();
                }
            });
        ui.add_space(6.0);
        egui::ScrollArea::vertical()
            .id_salt("feature batch scroll")
            .max_height(95.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                egui::Grid::new("feature batches")
                    .striped(true)
                    .min_col_width(58.0)
                    .show(ui, |ui| {
                        for title in ["Batch", "γ", "ε", "Outliers"] {
                            ui.strong(title);
                        }
                        ui.end_row();
                        for (position, batch) in self.batches.iter().enumerate() {
                            ui.label(batch.to_string());
                            ui.monospace(charts::number(self.gamma[position]));
                            ui.monospace(charts::number(self.epsilon[position]));
                            ui.monospace(
                                (0..self.raw.rows())
                                    .filter(|&row| {
                                        self.raw.batch[row] == *batch && self.flags.has(row)
                                    })
                                    .count()
                                    .to_string(),
                            );
                            ui.end_row();
                        }
                    });
            });
    }

    fn cv(&self, ui: &mut Ui) {
        ui.strong("Cross-validation error");
        if !self.cv_mse.iter().flatten().any(|value| value.is_finite()) {
            ui.weak("No spline CV curve for this feature and fit.");
            return;
        }
        let start = match self.mode {
            WithinBatchMode::SplineC2 => 2.0,
            WithinBatchMode::SplineC4 => 4.0,
            WithinBatchMode::SplineC6 => 6.0,
            _ => 0.0,
        };
        charts::canvas(ui, ("cv", self.feature))
            .height(200.0)
            .allow_scroll(false)
            .x_axis_label("γ")
            .y_axis_label("Smoothed CV MSE")
            .y_axis_formatter(|tick, _| charts::axis_value(tick.value))
            .y_axis_min_width(55.0)
            .legend(charts::legend())
            .show(ui, |plot| {
                let mut any = false;
                for (index, values) in self
                    .cv_mse
                    .iter()
                    .enumerate()
                    .filter(|(_, values)| values.iter().any(|value| value.is_finite()))
                {
                    let color = PALETTE[index % PALETTE.len()];
                    let label = format!("Batch {}", self.batches[index]);
                    let line = values
                        .iter()
                        .enumerate()
                        .filter(|(_, value)| value.is_finite())
                        .map(|(position, value)| {
                            [
                                if values.len() == 1 {
                                    self.gamma[index]
                                } else {
                                    start + charts::count(position)
                                },
                                *value,
                            ]
                        });
                    if values.len() > 1 {
                        plot.line(
                            Line::new(&label, line.clone().collect::<Vec<_>>())
                                .color(color)
                                .width(2.0),
                        );
                    }
                    if let Some(best) = line.min_by(|left, right| left[1].total_cmp(&right[1])) {
                        plot.points(charts::points(
                            &label,
                            std::iter::once(best),
                            color,
                            MarkerShape::Diamond,
                            4.0,
                        ));
                        any = true;
                    }
                }
                if any {
                    plot.hline(
                        HLine::new("", 0.0)
                            .stroke(Stroke::new(0.5, GRID))
                            .allow_hover(false),
                    );
                }
            });
    }
}

pub(crate) fn is_manual(settings: PreviewSettings) -> bool {
    settings.method == OutlierMethod::Manual
}
