//! Main window: video area + controls bar, driven by Claude A's `Player`.
//!
//! Per frame: `poll_events()` first, then `state()` (CONTEXT.md §4). If the player cannot start
//! (e.g. `libmpv-2.dll` missing), the reason is shown on screen and the window still opens.

mod controls;
mod theme;

use eframe::egui;
use rust_vp_player::{Player, PlayerError, PlayerEvent};

pub struct App {
    player: Result<Player, PlayerError>,
    /// Last error to show the user (from `PlayerEvent::Error`).
    notice: Option<String>,
    controls: controls::ControlsState,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply(&cc.egui_ctx);
        Self {
            player: Player::new(cc),
            notice: None,
            controls: controls::ControlsState::default(),
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // Drain events first, so `state()` below is fresh.
        if let Ok(player) = &mut self.player {
            for event in player.poll_events() {
                if let PlayerEvent::Error(text) = event {
                    self.notice = Some(text);
                }
            }
        }
        let state = self.player.as_ref().ok().map(Player::state);

        egui::Panel::bottom("controls")
            .exact_size(64.0)
            .show(ui, |ui| controls::show(ui, &mut self.controls, state.as_ref()));

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(egui::Color32::BLACK))
            .show(ui, |ui| {
                let rect = ui.available_rect_before_wrap();
                match &mut self.player {
                    Ok(player) => {
                        player.paint(ui, rect);
                        if let Some(text) = &self.notice {
                            ui.put(rect, egui::Label::new(error_text(text)));
                        }
                    }
                    Err(error) => {
                        ui.put(rect, egui::Label::new(error_text(&error.to_string())));
                    }
                }
            });
    }
}

fn error_text(text: &str) -> egui::RichText {
    egui::RichText::new(text).color(egui::Color32::from_rgb(235, 110, 110)).size(16.0)
}
