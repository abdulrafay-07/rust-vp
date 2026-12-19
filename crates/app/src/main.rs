#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // no console window in release builds
//! rust-vp app shell (Claude B). Window + controls bar. Video comes from `rust-vp-player` (Claude A).
mod ui;

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        // The mpv render API draws through OpenGL, so the glow renderer is required.
        renderer: eframe::Renderer::Glow,
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("rust-vp")
            .with_inner_size([1100.0, 650.0])
            .with_min_inner_size([480.0, 320.0]),
        ..Default::default()
    };
    eframe::run_native(
        "rust-vp",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc)))),
    )
}
