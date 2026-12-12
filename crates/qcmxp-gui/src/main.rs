//! QC:MXP desktop application for repeat-injection metabolomics quality control.

mod analysis;
mod app;
mod capture;
mod charts;
mod components;
mod controls;
mod diagnostics;
mod explorer;
mod forest_view;
mod launch;
mod project;
mod worker;

use std::cell::Cell;
use std::process::ExitCode;
use std::rc::Rc;

use clap::Parser;
use eframe::egui;

fn main() -> ExitCode {
    let launch = launch::Launch::parse();
    if let Err(error) = launch.validate() {
        error.exit();
    }
    let failed = Rc::new(Cell::new(false));
    let app_failed = Rc::clone(&failed);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1500.0, 920.0])
            .with_min_inner_size([1040.0, 690.0]),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    if let Err(error) = eframe::run_native(
        "QC:MXP",
        options,
        Box::new(move |creation| {
            Ok(Box::new(app::Desktop::new(
                &creation.egui_ctx,
                launch,
                app_failed,
            )))
        }),
    ) {
        eprintln!("qcmxp-gui: {error}");
        return ExitCode::FAILURE;
    }
    if failed.get() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
