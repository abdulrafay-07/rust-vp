#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // no console window in release builds
//! rust-vp app shell (Claude B). Window + controls bar. Video comes from `rust-vp-player` (Claude A).
mod playlist;
mod settings;
mod ui;

fn main() -> eframe::Result {
    // Files given on the command line (also what "Open with" passes) start playing at once.
    let files: Vec<std::path::PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
    let options = eframe::NativeOptions {
        // The mpv render API draws through OpenGL, so the glow renderer is required.
        renderer: eframe::Renderer::Glow,
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("rust-vp")
            .with_inner_size([1100.0, 650.0])
            .with_min_inner_size([1000.0, 360.0]) // wide enough for the whole controls row,
        ..Default::default()
    };
    eframe::run_native(
        "rust-vp",
        options,
        Box::new(move |cc| Ok(Box::new(ui::App::new(cc, files)))),
    )
}
