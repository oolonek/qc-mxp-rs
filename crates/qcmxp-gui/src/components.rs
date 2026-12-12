use eframe::egui::{self, Ui};
use egui_plot::{HLine, MarkerShape, VLine};
use qcrsc::Config;
use qcrsc::config::{ImputationMethod, ScaleMethod};
use qcrsc::pca::{PcaModel, PcaOptions};
use qcrsc::tidy::Dataset;

use crate::charts::{self, GRID, PALETTE};
use crate::controls;
use crate::project::ROLES;

pub(crate) struct Components {
    horizontal: usize,
    vertical: usize,
    color_by_batch: bool,
}

impl Default for Components {
    fn default() -> Self {
        Self {
            horizontal: 0,
            vertical: 1,
            color_by_batch: false,
        }
    }
}

pub(crate) const fn options(config: &Config, remove_zeros: bool) -> PcaOptions {
    PcaOptions {
        remove_zeros,
        imputation: config.clean_imputation_method,
        log_transform: config.clean_log_transform,
        scale: config.clean_scale_method,
        k: config.clean_imputation_k,
        batch_scale: config.clean_batch_norm,
    }
}

pub(crate) fn controls(ui: &mut Ui, config: &mut Config) {
    ui.heading("Principal component analysis");
    ui.label("Scores from the corrected data and the current clean feature set. The PCA fit uses study samples.");
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut config.clean_log_transform, "Log transform");
        ui.checkbox(&mut config.clean_batch_norm, "Scale within batches");
    });
    egui::Grid::new("pca preprocessing")
        .num_columns(2)
        .spacing([12.0, 4.0])
        .show(ui, |ui| {
            controls::choices(
                ui,
                "Scaling",
                &mut config.clean_scale_method,
                ScaleMethod::ALL,
                ScaleMethod::label,
            );
            controls::choices(
                ui,
                "Imputation",
                &mut config.clean_imputation_method,
                ImputationMethod::ALL,
                ImputationMethod::label,
            );
            ui.add_enabled_ui(
                config.clean_imputation_method != ImputationMethod::Blank20,
                |ui| {
                    ui.label("Nearest neighbours (k)");
                },
            );
            ui.add_enabled(
                config.clean_imputation_method != ImputationMethod::Blank20,
                egui::DragValue::new(&mut config.clean_imputation_k)
                    .range(1..=usize::MAX)
                    .clamp_existing_to_range(false),
            );
            ui.end_row();
        });
    ui.separator();
}

impl Components {
    pub(crate) fn scores(
        &mut self,
        ui: &mut Ui,
        data: &Dataset,
        batches: &[i64],
        model: &PcaModel,
    ) {
        let count = model.scores.len();
        if count == 0 {
            charts::empty(ui, "No components", "The PCA produced no score vectors.");
            return;
        }
        self.horizontal = self.horizontal.min(count - 1);
        self.vertical = self.vertical.min(count - 1);
        ui.horizontal_wrapped(|ui| {
            component_picker(ui, "Horizontal", "pca x", &mut self.horizontal, count);
            component_picker(ui, "Vertical", "pca y", &mut self.vertical, count);
            ui.label("Colour by");
            ui.selectable_value(&mut self.color_by_batch, false, "Sample type");
            ui.selectable_value(&mut self.color_by_batch, true, "Batch");
        });
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("MPQ  {}", charts::number(model.mpq)));
            ui.strong(format!("MPQ95  {}", charts::number(model.mpq95)));
            ui.weak(format!("{} components", count));
        });
        ui.horizontal_wrapped(|ui| {
            if self.color_by_batch {
                for (index, batch) in batches.iter().enumerate() {
                    charts::key(
                        ui,
                        PALETTE[index % PALETTE.len()],
                        &format!("Batch {batch}"),
                    );
                }
            } else {
                for role in ROLES
                    .into_iter()
                    .filter(|role| data.sample_type.contains(role))
                {
                    charts::key(ui, charts::role_style(role).0, role.label());
                }
            }
        });
        let axis = |index: usize| {
            format!(
                "PC{}  ({:.1}% explained)",
                index + 1,
                model.explained[index]
            )
        };
        let position = |row: usize| {
            [
                model.scores[self.horizontal][row],
                model.scores[self.vertical][row],
            ]
        };
        let response = charts::canvas(ui, ("pca scores", self.horizontal, self.vertical))
            .height((ui.available_height() - 12.0).max(200.0))
            .x_axis_label(axis(self.horizontal))
            .y_axis_label(axis(self.vertical))
            .show(ui, |plot| {
                plot.hline(HLine::new("", 0.0).color(GRID).allow_hover(false));
                plot.vline(VLine::new("", 0.0).color(GRID).allow_hover(false));
                if self.color_by_batch {
                    for (index, &batch) in batches.iter().enumerate() {
                        let points = (0..data.rows())
                            .filter(|&row| data.batch[row] == batch)
                            .map(position);
                        plot.points(charts::points(
                            &format!("Batch {batch}"),
                            points,
                            PALETTE[index % PALETTE.len()],
                            MarkerShape::Circle,
                            4.0,
                        ));
                    }
                } else {
                    for role in ROLES {
                        let (color, shape) = charts::role_style(role);
                        let points = (0..data.rows())
                            .filter(|&row| data.sample_type[row] == role)
                            .map(position);
                        plot.points(charts::points(role.label(), points, color, shape, 4.0));
                    }
                }
            });
        if let Some(pointer) = response.response.hover_pos()
            && let Some(row) = charts::closest(
                &response,
                pointer,
                (0..data.rows()).map(|row| (row, position(row))),
            )
        {
            response.response.clone().on_hover_text(format!(
                "{} · {} · Batch {}",
                data.sample_id[row],
                data.sample_type[row].label(),
                data.batch[row]
            ));
        }
    }
}

fn component_picker(ui: &mut Ui, label: &str, id: &str, selected: &mut usize, count: usize) {
    ui.label(label);
    egui::ComboBox::from_id_salt(id)
        .selected_text(format!("PC{}", *selected + 1))
        .width(70.0)
        .show_ui(ui, |ui| {
            for index in 0..count {
                ui.selectable_value(selected, index, format!("PC{}", index + 1));
            }
        });
}
