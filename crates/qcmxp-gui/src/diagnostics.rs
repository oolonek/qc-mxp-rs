use eframe::egui::{self, RichText, Ui};
use egui_plot::{HLine, Line, LineStyle, MarkerShape, Plot, VLine};
use qcrsc::pipeline::{CleanSettings, FeatureReport, PreFilter};

use crate::charts::{self, AMBER, BLUE, Bins, GREY, PALETTE, RED, TEAL};
use crate::worker::Run;

pub(crate) fn missing_qc(
    ui: &mut Ui,
    filter: &PreFilter,
    threshold: f64,
    batch: &mut Option<usize>,
    height: f32,
) {
    ui.horizontal_wrapped(|ui| {
        ui.strong("Missing QC by batch");
        ui.selectable_value(batch, None, "All QCs");
        for (index, label) in filter.batches.iter().enumerate() {
            ui.selectable_value(batch, Some(index), format!("Batch {label}"));
        }
    });
    let values = || {
        filter
            .total_percent_missing
            .iter()
            .enumerate()
            .map(|(feature, &overall)| {
                batch.map_or(overall, |index| filter.percent_missing[feature][index])
            })
    };
    if !values().any(f64::is_finite) {
        charts::empty(
            ui,
            "No QC observations",
            "Select another batch or load data with QC injections.",
        );
        return;
    }
    let bins = Bins::new(0.0, 105.0, 21);
    let before = bins.counts(values());
    let after = bins.counts(
        values()
            .zip(&filter.keep)
            .filter_map(|(value, keep)| keep.then_some(value)),
    );
    ui.horizontal_wrapped(|ui| {
        charts::key(ui, BLUE, "Before filter (outline)");
        charts::key(ui, TEAL, "Retained");
        charts::key(ui, AMBER, "Missing QC threshold");
    });
    charts::canvas(ui, ("missing QC distribution", *batch))
        .height(height)
        .allow_scroll(false)
        .include_x(0.0)
        .include_x(105.0)
        .include_y(0.0)
        .x_axis_label("Missing QC (%)")
        .y_axis_label("Features")
        .show(ui, |plot| {
            plot.bar_chart(bins.bars("Before filter", &before, BLUE, true));
            plot.bar_chart(bins.bars("Retained", &after, TEAL, false));
            plot.vline(
                VLine::new("Missing QC threshold", threshold)
                    .color(AMBER)
                    .style(LineStyle::dashed_dense()),
            );
        });
}

#[derive(Default)]
pub(crate) struct Diagnostics {
    log_rsd: bool,
    gamma_batch: usize,
}

impl Diagnostics {
    pub(crate) fn plots(
        &mut self,
        ui: &mut Ui,
        run: &Run,
        clean: &[bool],
        settings: CleanSettings,
    ) -> Option<usize> {
        ui.horizontal_wrapped(|ui| {
            ui.heading("Correction diagnostics");
            ui.checkbox(&mut self.log_rsd, "Log RSD axes");
            ui.small("Click a point to open the feature explorer.");
        });
        let height = ((ui.available_height() - 110.0) / 3.0).clamp(175.0, 310.0);
        let mut chosen = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.columns(2, |columns| {
                    let [left, right] = columns else {
                        unreachable!()
                    };
                    for (title, accessor, column) in [
                        (
                            "QC RSD distribution",
                            qc_rsd as fn(&FeatureReport) -> f64,
                            &mut *left,
                        ),
                        ("Sample RSD distribution", sample_rsd, &mut *right),
                    ] {
                        column.strong(title);
                        let reports = |reports: &[FeatureReport]| {
                            reports
                                .iter()
                                .map(|report| charts::scale_value(accessor(report), self.log_rsd))
                                .collect::<Vec<_>>()
                        };
                        let before = reports(&run.before_reports);
                        let after = reports(&run.after_reports);
                        distribution(
                            column,
                            title,
                            if self.log_rsd {
                                "RSD (log10 %)"
                            } else {
                                "RSD (%)"
                            },
                            Some(&before),
                            &after,
                            clean,
                            height,
                        );
                        column.add_space(10.0);
                    }
                    chosen = self.comparison(left, run, clean, height);
                    chosen = self
                        .precision(right, run, clean, settings, height)
                        .or(chosen);
                    left.add_space(10.0);
                    right.add_space(10.0);
                    left.strong("Blank ratio after correction");
                    let blank = run
                        .after_reports
                        .iter()
                        .map(|report| report.complete.blank_ratio)
                        .collect::<Vec<_>>();
                    distribution(
                        left,
                        "blank ratio",
                        "Blank ratio (%)",
                        None,
                        &blank,
                        clean,
                        height,
                    );
                    self.gamma(right, run, clean, height);
                });
            });
        chosen
    }

    fn comparison(&self, ui: &mut Ui, run: &Run, clean: &[bool], height: f32) -> Option<usize> {
        ui.horizontal_wrapped(|ui| {
            ui.strong("QC RSD comparison");
            scatter_key(ui);
            ui.weak("Dashed line shows equal RSD");
        });
        let values = run
            .before_reports
            .iter()
            .zip(&run.after_reports)
            .map(|(before, after)| {
                [
                    charts::scale_value(qc_rsd(before), self.log_rsd),
                    charts::scale_value(qc_rsd(after), self.log_rsd),
                ]
            })
            .collect::<Vec<_>>();
        let unit = if self.log_rsd { "log10 %" } else { "%" };
        let plot = charts::canvas(ui, ("qc rsd comparison", self.log_rsd))
            .height(height)
            .x_axis_label(format!("Before ({unit})"))
            .y_axis_label(format!("After ({unit})"));
        draw_scatter(ui, run, clean, plot, &values, |plot| {
            if let Some((low, high)) = charts::range(
                values
                    .iter()
                    .filter(|point| point.iter().all(|v| v.is_finite()))
                    .flatten()
                    .copied(),
            ) {
                plot.line(
                    Line::new("Equal RSD", vec![[low, low], [high, high]])
                        .color(GREY)
                        .style(LineStyle::dashed_dense()),
                );
            }
        })
    }

    pub(crate) fn precision(
        &self,
        ui: &mut Ui,
        run: &Run,
        clean: &[bool],
        settings: CleanSettings,
        height: f32,
    ) -> Option<usize> {
        let label = if settings.filter_on_qc {
            "QC RSD"
        } else {
            "Reference RSD"
        };
        let limit_rsd = settings.enabled && settings.qc_rsd < 100.0;
        let limit_d_ratio = settings.enabled && settings.d_ratio < 100.0;
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("D-ratio vs {label} after correction"));
            scatter_key(ui);
            if limit_rsd {
                charts::key(ui, RED, "RSD maximum");
            }
            if limit_d_ratio {
                charts::key(ui, AMBER, "D-ratio maximum");
            }
        });
        let values = run
            .after_reports
            .iter()
            .map(|report| {
                [
                    if settings.filter_on_qc {
                        qc_rsd(report)
                    } else {
                        report.complete.ref_rsd
                    },
                    report.complete.d_ratio,
                ]
            })
            .collect::<Vec<_>>();
        let plot = charts::canvas(ui, ("d ratio vs precision", settings.filter_on_qc))
            .height(height)
            .x_axis_label(format!("{label} (%)"))
            .y_axis_label("D-ratio (%)");
        draw_scatter(ui, run, clean, plot, &values, |plot| {
            if limit_rsd {
                plot.vline(
                    VLine::new("RSD maximum", settings.qc_rsd)
                        .color(RED)
                        .style(LineStyle::dashed_dense()),
                );
            }
            if limit_d_ratio {
                plot.hline(
                    HLine::new("D-ratio maximum", settings.d_ratio)
                        .color(AMBER)
                        .style(LineStyle::dashed_dense()),
                );
            }
        })
    }

    fn gamma(&mut self, ui: &mut Ui, run: &Run, clean: &[bool], height: f32) {
        let correction = &run.correction;
        ui.horizontal(|ui| {
            ui.strong("Smoothing γ distribution");
            if !correction.batches.is_empty() {
                self.gamma_batch = self.gamma_batch.min(correction.batches.len() - 1);
                egui::ComboBox::from_id_salt("gamma batch")
                    .selected_text(format!("Batch {}", correction.batches[self.gamma_batch]))
                    .show_ui(ui, |ui| {
                        for (position, batch) in correction.batches.iter().enumerate() {
                            ui.selectable_value(
                                &mut self.gamma_batch,
                                position,
                                format!("Batch {batch}"),
                            );
                        }
                    });
            }
        });
        let gamma = correction
            .gamma
            .iter()
            .map(|values| {
                let value = values[self.gamma_batch];
                if (0.0..=15.0).contains(&value) {
                    value
                } else {
                    f64::NAN
                }
            })
            .collect::<Vec<_>>();
        distribution(
            ui,
            ("gamma", self.gamma_batch),
            "γ",
            None,
            &gamma,
            clean,
            height,
        );
    }
}

fn qc_rsd(report: &FeatureReport) -> f64 {
    report.complete.qc_rsd
}
fn sample_rsd(report: &FeatureReport) -> f64 {
    report.complete.sample_rsd
}

fn distribution(
    ui: &mut Ui,
    id: impl egui::AsIdSalt,
    x_label: &str,
    before: Option<&[f64]>,
    after: &[f64],
    clean: &[bool],
    height: f32,
) {
    let Some((low, high)) = charts::range(
        after
            .iter()
            .copied()
            .chain(before.into_iter().flatten().copied()),
    ) else {
        charts::empty(
            ui,
            "No finite values",
            "This statistic is unavailable for the current run.",
        );
        return;
    };
    let (low, high) = if high > low {
        (low, high)
    } else {
        (low - 0.5, high + 0.5)
    };
    let bins = Bins::new(low, high, 22);
    ui.horizontal_wrapped(|ui| {
        if before.is_some() {
            charts::key(ui, BLUE, "Before (outline)");
        }
        charts::key(ui, GREY, "After");
        charts::key(ui, TEAL, "Clean");
    });
    charts::canvas(ui, id)
        .height(height - 18.0)
        .allow_scroll(false)
        .include_y(0.0)
        .x_axis_label(x_label)
        .y_axis_label("Features")
        .show(ui, |plot| {
            if let Some(before) = before {
                plot.bar_chart(bins.bars(
                    "Before",
                    &bins.counts(before.iter().copied()),
                    PALETTE[0],
                    true,
                ));
            }
            plot.bar_chart(bins.bars("After", &bins.counts(after.iter().copied()), GREY, false));
            plot.bar_chart(
                bins.bars(
                    "Clean",
                    &bins.counts(
                        after
                            .iter()
                            .zip(clean)
                            .filter_map(|(&value, keep)| keep.then_some(value)),
                    ),
                    TEAL,
                    false,
                ),
            );
        });
}

fn scatter_key(ui: &mut Ui) {
    charts::key(ui, TEAL, "Clean");
    charts::key(ui, GREY, "Excluded");
}

fn draw_scatter<'plot>(
    ui: &mut Ui,
    run: &Run,
    clean: &'plot [bool],
    plot: Plot<'plot>,
    values: &'plot [[f64; 2]],
    overlays: impl FnOnce(&mut egui_plot::PlotUi<'plot>) + 'plot,
) -> Option<usize> {
    let response = plot
        .allow_scroll(false)
        .sense(egui::Sense::click_and_drag())
        .show(ui, move |plot| {
            overlays(plot);
            for (label, keep, color) in [("Excluded", false, GREY), ("Clean", true, TEAL)] {
                plot.points(charts::points(
                    label,
                    values
                        .iter()
                        .zip(clean)
                        .filter_map(|(&value, clean)| (*clean == keep).then_some(value)),
                    color,
                    MarkerShape::Circle,
                    3.7,
                ));
            }
        });
    if let Some(pointer) = response.response.hover_pos()
        && let Some(feature) =
            charts::closest(&response, pointer, values.iter().copied().enumerate())
    {
        let table = &run.correction.corrected.features;
        response
            .response
            .clone()
            .on_hover_text(RichText::new(format!(
                "{}  {}",
                table.uid[feature], table.name[feature]
            )));
    }
    charts::clicked(&response, values.iter().copied().enumerate())
}
