use eframe::egui::{
    self, Align2, FontId, Rect, Sense, Shape, Stroke, Ui, emath::Numeric, pos2, vec2,
};
use qcrsc::tidy::FeatureTable;

use crate::charts::{self, BLUE, GRID, RED, TEAL};
use crate::worker::Forest;

pub(crate) fn plot(ui: &mut Ui, forest: &Forest, features: &FeatureTable) -> Option<usize> {
    let effects = forest
        .rows
        .iter()
        .flat_map(|(_, effect)| [effect.lower, effect.upper, effect.mean_delta]);
    let Some((low, high)) = charts::range(effects) else {
        charts::empty(
            ui,
            "No paired QC estimates",
            "Each clean feature needs at least two usable QC pairs to estimate an interval.",
        );
        return None;
    };
    let pooled = forest.pooled;
    let low = low.min(pooled.lower).min(0.0);
    let high = high.max(pooled.upper).max(0.0);
    let pad = ((high - low) * 0.04).max(0.1);
    let axes = ForestAxes {
        low: low - pad,
        high: high + pad,
    };
    let significant = forest
        .rows
        .iter()
        .filter(|(_, effect)| effect.significant)
        .count();
    let available = forest
        .rows
        .iter()
        .filter(|(_, effect)| effect.mean_delta.is_finite())
        .count();
    ui.horizontal_wrapped(|ui| {
        charts::key(ui, RED, "Improvement at 95% confidence");
        charts::key(ui, BLUE, "Other estimate");
        ui.weak(format!(
            "{significant} significant · {available}/{} intervals",
            forest.rows.len()
        ));
    });
    ui.small("Marker size represents corrected QC CV. Click a feature to explore it.");
    let layout = ForestLayout::new(ui);
    let (header, _) = ui.allocate_exact_size(vec2(layout.width, 65.0), Sense::hover());
    let font = FontId::proportional(13.0);
    let text = ui.visuals().text_color();
    let zero = |rect: Rect| layout.x(rect, axes.relative(0.0));
    let paint = ui.painter();
    paint.text(
        pos2(header.left() + 5.0, header.top() + 15.0),
        Align2::LEFT_CENTER,
        "Pooled effect",
        font.clone(),
        text,
    );
    paint.vline(
        zero(header),
        header.top()..=header.bottom() - 20.0,
        Stroke::new(1.0, GRID),
    );
    if [pooled.estimate, pooled.lower, pooled.upper]
        .into_iter()
        .all(f64::is_finite)
    {
        let middle = header.top() + 15.0;
        let position = |value| layout.x(header, axes.relative(value));
        let center = position(pooled.estimate);
        let color = if pooled.significant { RED } else { TEAL };
        paint.add(Shape::convex_polygon(
            vec![
                pos2(position(pooled.lower), middle),
                pos2(center, middle - 8.0),
                pos2(position(pooled.upper), middle),
                pos2(center, middle + 8.0),
            ],
            color.gamma_multiply(0.75),
            Stroke::new(1.3, color),
        ));
        paint.text(
            pos2(header.right() - 5.0, middle),
            Align2::RIGHT_CENTER,
            format!(
                "{} [{} to {}]",
                charts::number(pooled.estimate),
                charts::number(pooled.lower),
                charts::number(pooled.upper)
            ),
            font.clone(),
            text,
        );
    } else {
        paint.text(
            pos2(header.right() - 5.0, header.top() + 15.0),
            Align2::RIGHT_CENTER,
            "No pooled interval",
            font.clone(),
            text,
        );
    }
    let axis_y = header.top() + 32.0;
    let left = layout.x(header, 0.0);
    let right = layout.x(header, 1.0);
    paint.hline(left..=right, axis_y, Stroke::new(1.0, GRID));
    for value in axes.ticks() {
        let xpos = layout.x(header, axes.relative(value));
        paint.vline(xpos, axis_y..=axis_y + 3.0, Stroke::new(1.0, GRID));
        paint.text(
            pos2(xpos, axis_y + 4.0),
            Align2::CENTER_TOP,
            charts::axis_value(value),
            font.clone(),
            text,
        );
    }
    paint.text(
        pos2(f32::midpoint(left, right), header.bottom() - 1.0),
        Align2::CENTER_BOTTOM,
        "Δ QC CV (before minus after, percentage points)",
        font.clone(),
        text,
    );
    let mut selected = None;
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show_rows(ui, 23.0, forest.rows.len(), |ui, rows| {
            for row in rows {
                let (feature, effect) = forest.rows[row];
                let (rect, response) =
                    ui.allocate_exact_size(vec2(layout.width, 23.0), Sense::click());
                let paint = ui.painter();
                if response.hovered() || row % 2 == 0 {
                    paint.rect_filled(
                        rect,
                        0.0,
                        if response.hovered() {
                            ui.visuals().widgets.hovered.weak_bg_fill
                        } else {
                            ui.visuals().faint_bg_color
                        },
                    );
                }
                let middle = rect.center().y;
                paint.vline(
                    zero(rect),
                    rect.top()..=rect.bottom(),
                    Stroke::new(1.0, GRID),
                );
                let label_clip = Rect::from_min_max(
                    rect.min,
                    pos2(rect.left() + layout.label - 5.0, rect.bottom()),
                );
                paint.with_clip_rect(label_clip).text(
                    pos2(rect.left() + 5.0, middle),
                    Align2::LEFT_CENTER,
                    &features.uid[feature],
                    font.clone(),
                    text,
                );
                let color = if effect.significant { RED } else { BLUE };
                if [effect.mean_delta, effect.lower, effect.upper]
                    .into_iter()
                    .all(f64::is_finite)
                {
                    let position = |value| layout.x(rect, axes.relative(value));
                    let lower = position(effect.lower);
                    let upper = position(effect.upper);
                    let stroke = Stroke::new(1.5, color);
                    paint.hline(lower..=upper, middle, stroke);
                    for xpos in [lower, upper] {
                        paint.vline(xpos, middle - 3.0..=middle + 3.0, stroke);
                    }
                    let size = if effect.cv_after.is_finite() {
                        4.0 + f32::from_f64(effect.cv_after.clamp(0.0, 100.0)) * 0.09
                    } else {
                        4.0
                    };
                    paint.rect_filled(
                        Rect::from_center_size(
                            pos2(position(effect.mean_delta), middle),
                            vec2(size, size),
                        ),
                        0.0,
                        color,
                    );
                }
                let summary = if effect.mean_delta.is_finite() {
                    format!(
                        "{:.2}  [{:.2} to {:.2}]",
                        effect.mean_delta, effect.lower, effect.upper
                    )
                } else {
                    "No estimate".to_owned()
                };
                paint.text(
                    pos2(rect.right() - 5.0, middle),
                    Align2::RIGHT_CENTER,
                    summary,
                    font.clone(),
                    color,
                );
                if response.clicked() {
                    selected = Some(feature);
                }
                response.on_hover_text(format!(
                    "{}  {}\nBefore CV {}% · After CV {}%",
                    features.uid[feature],
                    features.name[feature],
                    charts::number(effect.cv_before),
                    charts::number(effect.cv_after)
                ));
            }
        });
    selected
}

struct ForestAxes {
    low: f64,
    high: f64,
}

impl ForestAxes {
    fn relative(&self, value: f64) -> f32 {
        f32::from_f64((value - self.low) / (self.high - self.low))
    }

    fn ticks(&self) -> impl Iterator<Item = f64> {
        let target = (self.high - self.low) / 5.0;
        let decade = 10f64.powf(target.log10().floor());
        let step = [1.0, 2.0, 5.0, 10.0]
            .into_iter()
            .map(|factor| factor * decade)
            .find(|step| *step >= target)
            .unwrap_or(target);
        let first = (self.low / step).ceil();
        (0..=5)
            .map(move |index| (first + f64::from(index)) * step)
            .take_while(|value| *value <= self.high)
    }
}

struct ForestLayout {
    width: f32,
    label: f32,
    stats: f32,
}

impl ForestLayout {
    fn new(ui: &Ui) -> Self {
        let width = (ui.available_width() - 15.0).max(200.0);
        Self {
            width,
            label: (width * 0.17).min(150.0),
            stats: (width * 0.27).min(205.0),
        }
    }

    fn x(&self, rect: Rect, fraction: f32) -> f32 {
        egui::lerp(
            rect.left() + self.label..=rect.right() - self.stats,
            fraction,
        )
    }
}
