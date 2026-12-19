//! Main window: video area + controls bar. All controls are inert until A's `Player` lands.
// TODO(A): once `crates/player` exists, create `Player::new(cc)` in `App::new`, call
// `poll_events()` then `state()` once per frame, and `paint()` into the video rect.

mod controls;
mod theme;

pub struct App {
    controls: controls::ControlsState,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply(&cc.egui_ctx);
        Self { controls: controls::ControlsState::default() }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut eframe::egui::Ui, _frame: &mut eframe::Frame) {
        use eframe::egui;
        egui::Panel::bottom("controls")
            .exact_size(64.0)
            .show(ui, |ui| controls::show(ui, &mut self.controls));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(egui::Color32::BLACK))
            .show(ui, |ui| {
                ui.centered_and_justified(|ui| {
                    ui.label(
                        egui::RichText::new("Open a video to start\n(open / drag-and-drop coming in milestone 1)")
                            .color(egui::Color32::from_gray(140)),
                    );
                });
            });
    }
}
