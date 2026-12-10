//! Desktop app for Pellicula: the same jobs as the command line, with
//! drag and drop, a progress bar and a cancel button.

// No console window behind the app on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

mod app;
mod form;
mod texts;

use std::process::ExitCode;

use eframe::egui;
use pellicula::sandbox;

fn main() -> ExitCode {
    // Confining FFmpeg starts this program again as a helper.
    if let Some(code) = sandbox::helper() {
        return code;
    }
    sandbox::hide_windows();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Pellicula")
            .with_inner_size([620.0, 760.0])
            .with_min_inner_size([480.0, 560.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    match eframe::run_native("Pellicula", options, Box::new(|cc| Ok(Box::new(app::App::new(cc))))) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
