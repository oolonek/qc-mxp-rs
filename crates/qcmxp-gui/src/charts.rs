use eframe::egui::{AsIdSalt, Color32, Pos2, RichText, Sense, Stroke, TextStyle, Ui, vec2};
use egui_plot::{Bar, BarChart, MarkerShape, Plot, PlotResponse, Points};
use qcrsc::tidy::SampleType;

pub(crate) const BLUE: Color32 = Color32::from_rgb(30, 104, 160);
pub(crate) const TEAL: Color32 = Color32::from_rgb(0, 122, 113);
pub(crate) const RED: Color32 = Color32::from_rgb(184, 51, 53);
pub(crate) const AMBER: Color32 = Color32::from_rgb(150, 90, 10);
pub(crate) const VIOLET: Color32 = Color32::from_rgb(118, 77, 152);
pub(crate) const GREY: Color32 = Color32::from_rgb(112, 125, 143);
pub(crate) const GRID: Color32 = Color32::from_rgb(160, 173, 190);
pub(crate) const PALETTE: [Color32; 8] = [
    BLUE,
    RED,
    TEAL,
    AMBER,
    VIOLET,
    Color32::from_rgb(135, 73, 69),
    Color32::from_rgb(74, 109, 43),
    GREY,
];

pub(crate) const fn role_style(role: SampleType) -> (Color32, MarkerShape) {
    match role {
        SampleType::Sample => (BLUE, MarkerShape::Circle),
        SampleType::Qc => (RED, MarkerShape::Diamond),
        SampleType::Blank => (VIOLET, MarkerShape::Square),
        SampleType::Reference => (AMBER, MarkerShape::Up),
        SampleType::Ignore => (GREY, MarkerShape::Cross),
    }
}

pub(crate) fn key(ui: &mut Ui, color: Color32, text: &str) {
    let (marker, _) = ui.allocate_exact_size(
        vec2(8.0, ui.text_style_height(&TextStyle::Body)),
        Sense::hover(),
    );
    ui.painter().circle_filled(marker.center(), 3.4, color);
    ui.label(text);
}

pub(crate) fn count(value: usize) -> f64 {
    f64::from(u32::try_from(value).unwrap_or(u32::MAX))
}

pub(crate) fn number(value: f64) -> String {
    if !value.is_finite() {
        "—".to_owned()
    } else if value != 0.0 && !(0.001..1_000_000.0).contains(&value.abs()) {
        format!("{value:.2e}")
    } else {
        format!("{value:.3}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    }
}

pub(crate) fn axis_value(value: f64) -> String {
    if value == 0.0 {
        "0".to_owned()
    } else if !(0.001..100_000.0).contains(&value.abs()) {
        format!("{value:.1e}")
    } else {
        number(value)
    }
}

pub(crate) fn scale_value(value: f64, log: bool) -> f64 {
    if log { value.log10() } else { value }
}

pub(crate) fn canvas<'plot>(ui: &Ui, id: impl AsIdSalt) -> Plot<'plot> {
    Plot::new(id)
        .width((ui.available_width() - 8.0).max(100.0))
        .grid_spacing(22.0..=110.0)
        .show_crosshair(false)
}

pub(crate) fn legend() -> egui_plot::Legend {
    egui_plot::Legend::default().position(egui_plot::Corner::RightTop)
}

pub(crate) fn range(values: impl Iterator<Item = f64>) -> Option<(f64, f64)> {
    values
        .filter(|value| value.is_finite())
        .fold(None, |bounds, value| {
            Some(bounds.map_or((value, value), |(low, high): (f64, f64)| {
                (low.min(value), high.max(value))
            }))
        })
}

pub(crate) struct Bins {
    upper_edges: Vec<f64>,
    low: f64,
    width: f64,
}

impl Bins {
    pub(crate) fn new(low: f64, high: f64, bins: u16) -> Self {
        let width = (high - low) / f64::from(bins);
        Self {
            upper_edges: (1..bins)
                .map(|index| low + f64::from(index) * width)
                .collect(),
            low,
            width,
        }
    }

    pub(crate) fn counts(&self, values: impl Iterator<Item = f64>) -> Vec<usize> {
        let mut counts = vec![0; self.upper_edges.len() + 1];
        for value in values.filter(|value| value.is_finite()) {
            counts[self.upper_edges.partition_point(|edge| value >= *edge)] += 1;
        }
        counts
    }

    pub(crate) fn bars(
        &self,
        name: &str,
        counts: &[usize],
        color: Color32,
        outlined: bool,
    ) -> BarChart {
        let bars = counts
            .iter()
            .enumerate()
            .filter(|(_, height)| **height != 0)
            .map(|(index, height)| {
                Bar::new(self.low + (count(index) + 0.5) * self.width, count(*height))
                    .width(self.width * if outlined { 0.93 } else { 0.72 })
                    .fill(if outlined {
                        Color32::TRANSPARENT
                    } else {
                        color.gamma_multiply(0.70)
                    })
                    .stroke(Stroke::new(if outlined { 1.6 } else { 0.6 }, color))
            })
            .collect();
        BarChart::new(name, bars).color(color)
    }
}

pub(crate) fn points(
    name: &str,
    values: impl Iterator<Item = [f64; 2]>,
    color: Color32,
    shape: MarkerShape,
    radius: f32,
) -> Points<'static> {
    Points::new(
        name,
        values
            .filter(|point| point.iter().all(|value| value.is_finite()))
            .collect::<Vec<_>>(),
    )
    .color(color)
    .shape(shape)
    .radius(radius)
}

pub(crate) fn closest<Index: Copy>(
    response: &PlotResponse<()>,
    position: Pos2,
    values: impl Iterator<Item = (Index, [f64; 2])>,
) -> Option<Index> {
    values
        .filter(|(_, point)| point.iter().all(|value| value.is_finite()))
        .filter_map(|(index, point)| {
            let distance = response
                .transform
                .position_from_point(&point.into())
                .distance_sq(position);
            (distance <= 81.0).then_some((index, distance))
        })
        .min_by(|(_, left), (_, right)| left.total_cmp(right))
        .map(|(index, _)| index)
}

pub(crate) fn clicked<Index: Copy>(
    response: &PlotResponse<()>,
    values: impl Iterator<Item = (Index, [f64; 2])>,
) -> Option<Index> {
    if !response.response.clicked() {
        return None;
    }
    closest(response, response.response.interact_pointer_pos()?, values)
}

pub(crate) fn empty(ui: &mut Ui, title: &str, description: &str) {
    ui.add_space(24.0);
    ui.heading(title);
    ui.label(RichText::new(description).weak());
}
