// Hide the console window on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod ops;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("BRArchive GUI")
            .with_inner_size([860.0, 680.0])
            .with_min_inner_size([640.0, 480.0]),
        ..Default::default()
    };

    eframe::run_native(
        "BRArchive GUI",
        options,
        Box::new(|_cc| Ok(Box::new(app::BrArchiveApp::default()))),
    )
}
