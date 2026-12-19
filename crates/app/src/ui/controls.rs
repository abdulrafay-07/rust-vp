//! Bottom controls bar (layout only; not wired to the player yet).
use eframe::egui;

pub struct ControlsState {
    pub seek: f32,   // 0..=1, placeholder until `Player::state()` exists
    pub volume: f32, // 0..=150 percent
}

impl Default for ControlsState {
    fn default() -> Self {
        Self { seek: 0.0, volume: 100.0 }
    }
}

pub fn show(ui: &mut egui::Ui, s: &mut ControlsState) {
    ui.add_space(6.0);
    ui.spacing_mut().slider_width = ui.available_width() - 90.0;
    ui.horizontal(|ui| {
        ui.label("0:00");
        ui.add_enabled(false, egui::Slider::new(&mut s.seek, 0.0..=1.0).show_value(false)); // TODO: enable when wired to the Player
        ui.label("0:00");
    });
    ui.horizontal(|ui| {
        ui.add_enabled(false, egui::Button::new("⏮"));
        ui.add_enabled(false, egui::Button::new("▶"));
        ui.add_enabled(false, egui::Button::new("⏭"));
        ui.add_space(12.0);
        ui.label("🔊");
        ui.spacing_mut().slider_width = 110.0;
        ui.add_enabled(false, egui::Slider::new(&mut s.volume, 0.0..=150.0).show_value(false));
    });
}
