//! Bottom controls bar. Text labels on purpose: egui's built-in fonts lack the media glyphs (shown as boxes).
//! Shows the player's real state; buttons stay disabled until milestone 1
//! (open dialog, drag-and-drop) lets a file be loaded.
use eframe::egui;
use rust_vp_player::PlaybackState;

pub struct ControlsState {
    pub seek: f32,   // 0..=1, fraction of the file; placeholder until seeking is wired
    pub volume: f32, // 0..=150 percent
}

impl Default for ControlsState {
    fn default() -> Self {
        Self { seek: 0.0, volume: 100.0 }
    }
}

/// `m:ss`, or `h:mm:ss` from one hour up. Unknown/negative/NaN counts as zero.
pub fn format_time(seconds: f64) -> String {
    let total = if seconds.is_finite() && seconds > 0.0 { seconds as u64 } else { 0 };
    let (h, m, s) = (total / 3600, (total / 60) % 60, total % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

pub fn show(ui: &mut egui::Ui, s: &mut ControlsState, state: Option<&PlaybackState>) {
    let (position, duration) = state.map_or((0.0, 0.0), |p| (p.position, p.duration));
    // duration == 0.0 means "unknown / nothing loaded" (player contract).
    s.seek = if duration > 0.0 { (position / duration).clamp(0.0, 1.0) as f32 } else { 0.0 };
    if let Some(p) = state {
        s.volume = p.volume as f32;
    }

    ui.add_space(6.0);
    ui.spacing_mut().slider_width = ui.available_width() - 110.0;
    ui.horizontal(|ui| {
        ui.label(format_time(position));
        ui.add_enabled(false, egui::Slider::new(&mut s.seek, 0.0..=1.0).show_value(false)); // TODO: enable when open/seek are wired (M1)
        ui.label(format_time(duration));
    });
    ui.horizontal(|ui| {
        ui.add_enabled(false, egui::Button::new("Prev"));
        ui.add_enabled(false, egui::Button::new(if state.is_some_and(|p| !p.paused) { "Pause" } else { "Play" }));
        ui.add_enabled(false, egui::Button::new("Next"));
        ui.add_space(12.0);
        ui.label("Vol");
        ui.spacing_mut().slider_width = 110.0;
        ui.add_enabled(false, egui::Slider::new(&mut s.volume, 0.0..=150.0).show_value(false));
    });
}

#[cfg(test)]
mod tests {
    use super::format_time;

    #[test]
    fn formats_minutes_and_hours() {
        assert_eq!(format_time(0.0), "0:00");
        assert_eq!(format_time(65.9), "1:05");
        assert_eq!(format_time(3600.0), "1:00:00");
        assert_eq!(format_time(7384.0), "2:03:04");
    }

    #[test]
    fn nonsense_counts_as_zero() {
        assert_eq!(format_time(-5.0), "0:00");
        assert_eq!(format_time(f64::NAN), "0:00");
        assert_eq!(format_time(f64::INFINITY), "0:00");
    }
}
