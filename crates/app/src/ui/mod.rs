//! Main window: video area + controls bar, driven by Claude A's `Player`.
//!
//! Per frame: `poll_events()` first, then `state()` (CONTEXT.md §4). Everything the user can do
//! becomes an [`Action`]; [`App::apply`] is the single place that calls the `Player`. If the
//! player cannot start (e.g. `libmpv-2.dll` missing), the reason is shown on screen and the window
//! still opens. The open dialog runs on its own thread, so the window never freezes.

mod actions;
mod controls;
mod theme;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};

use eframe::egui;
use rust_vp_player::{Player, PlayerError, PlayerEvent, VOLUME_MAX, VOLUME_MIN};

use actions::{Action, VIDEO_EXTENSIONS};

/// Seconds a plain arrow key seeks; with Shift it is the long jump.
const SEEK_STEP: f64 = 5.0;
const SEEK_STEP_LONG: f64 = 30.0;
/// Percent per volume key press.
const VOLUME_STEP: f64 = 5.0;

pub struct App {
    player: Result<Player, PlayerError>,
    /// Last error to show the user (open failure or `PlayerEvent::Error`).
    notice: Option<String>,
    /// Receives the file chosen in the open dialog (`None` = cancelled).
    dialog: Option<Receiver<Option<PathBuf>>>,
    controls: controls::ControlsState,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply(&cc.egui_ctx);
        Self { player: Player::new(cc), notice: None, dialog: None, controls: controls::ControlsState::default() }
    }

    /// Opens the system file dialog on a worker thread (a dialog on the UI thread would freeze the window).
    fn start_dialog(&mut self, ctx: &egui::Context) {
        if self.dialog.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .add_filter("Video and audio", VIDEO_EXTENSIONS)
                .add_filter("All files", &["*"])
                .pick_file();
            // The receiver may be gone if the app is closing; nothing to do then.
            let _ = tx.send(picked);
            ctx.request_repaint();
        });
        self.dialog = Some(rx);
    }

    fn poll_dialog(&mut self) -> Option<Action> {
        let rx = self.dialog.as_ref()?;
        match rx.try_recv() {
            Ok(picked) => {
                self.dialog = None;
                picked.map(Action::Open)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.dialog = None;
                None
            }
        }
    }

    /// Keyboard shortcuts (VLC-like) and dropped files.
    fn input_actions(ctx: &egui::Context) -> Vec<Action> {
        let mut out = Vec::new();
        ctx.input(|i| {
            // Several files at once: open the first only (a playlist comes in milestone 2).
            if let Some(file) = i.raw.dropped_files.first() {
                out.push(Action::Open(file.path().to_path_buf()));
            }
        });
        if ctx.egui_wants_keyboard_input() {
            return out;
        }
        ctx.input(|i| {
            let seek = if i.modifiers.shift { SEEK_STEP_LONG } else { SEEK_STEP };
            if i.key_pressed(egui::Key::Space) { out.push(Action::TogglePause); }
            if i.key_pressed(egui::Key::ArrowLeft) { out.push(Action::SeekBy(-seek)); }
            if i.key_pressed(egui::Key::ArrowRight) { out.push(Action::SeekBy(seek)); }
            if i.key_pressed(egui::Key::ArrowUp) { out.push(Action::VolumeBy(VOLUME_STEP)); }
            if i.key_pressed(egui::Key::ArrowDown) { out.push(Action::VolumeBy(-VOLUME_STEP)); }
            if i.key_pressed(egui::Key::M) { out.push(Action::ToggleMute); }
            if i.key_pressed(egui::Key::F) { out.push(Action::ToggleFullscreen); }
            if i.key_pressed(egui::Key::Escape) { out.push(Action::ExitFullscreen); }
            if i.modifiers.command && i.key_pressed(egui::Key::O) { out.push(Action::OpenDialog); }
        });
        out
    }

    /// Read from the window itself: the OS can change it (maximise, window-manager shortcuts).
    fn is_fullscreen(ctx: &egui::Context) -> bool {
        ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
    }

    fn set_fullscreen(ctx: &egui::Context, on: bool) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
    }

    fn apply(&mut self, ctx: &egui::Context, action: Action) {
        // Window-level actions work even when the player failed to start.
        match action {
            Action::ToggleFullscreen => return Self::set_fullscreen(ctx, !Self::is_fullscreen(ctx)),
            Action::ExitFullscreen => {
                if Self::is_fullscreen(ctx) {
                    Self::set_fullscreen(ctx, false);
                }
                return;
            }
            Action::OpenDialog => return self.start_dialog(ctx),
            _ => {}
        }
        let Ok(player) = &mut self.player else { return };
        // Keys must not poke the player when nothing is loaded (the buttons are greyed out then).
        let loaded = player.state().file.is_some();
        match action {
            Action::Open(path) => {
                self.notice = None;
                if let Err(e) = player.open(&path) {
                    self.notice = Some(e.to_string());
                }
            }
            Action::TogglePause if loaded => player.toggle_pause(),
            Action::Stop if loaded => player.stop(),
            Action::SeekTo(seconds) if loaded => player.seek_to(seconds),
            Action::SeekBy(delta) if loaded => player.seek_by(delta),
            Action::TogglePause | Action::Stop | Action::SeekTo(_) | Action::SeekBy(_) => {}
            Action::SetVolume(percent) => player.set_volume(percent.clamp(VOLUME_MIN, VOLUME_MAX)),
            Action::VolumeBy(delta) => {
                let volume = player.state().volume;
                player.set_volume((volume + delta).clamp(VOLUME_MIN, VOLUME_MAX));
            }
            Action::ToggleMute => {
                let muted = player.state().muted;
                player.set_muted(!muted);
            }
            Action::OpenDialog | Action::ToggleFullscreen | Action::ExitFullscreen => {}
        }
    }
}

impl eframe::App for App {
    /// Frees the player (and libmpv's OpenGL render context) now, while eframe's GL context is still
    /// alive. Dropping it later, after eframe has destroyed its GL objects, could crash on exit.
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.player = Err(PlayerError::NoGlContext); // placeholder: the window is closing
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        // Drain events first, so `state()` below is fresh.
        if let Ok(player) = &mut self.player {
            for event in player.poll_events() {
                match event {
                    PlayerEvent::Error(text) => self.notice = Some(text),
                    PlayerEvent::FileLoaded => self.notice = None,
                    PlayerEvent::EndOfFile | PlayerEvent::TracksChanged => {}
                }
            }
        }
        let state = self.player.as_ref().ok().map(Player::state);

        let mut pending: Vec<Action> = Self::input_actions(&ctx);
        pending.extend(self.poll_dialog());

        // Notice bar above the picture, so errors never cover the video.
        let startup_error = self.player.as_ref().err().map(ToString::to_string);
        if let Some(text) = startup_error.or_else(|| self.notice.clone()) {
            egui::Panel::top("notice").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(egui::Color32::from_rgb(235, 110, 110), &text);
                    if self.player.is_ok() && ui.small_button("Dismiss").clicked() {
                        self.notice = None;
                    }
                });
            });
        }

        if !Self::is_fullscreen(&ctx) {
            egui::Panel::bottom("controls")
                .exact_size(64.0)
                .show(ui, |ui| pending.extend(controls::show(ui, state.as_ref(), &mut self.controls)));
        } else {
            // Controls hidden (fullscreen): a half-finished seek drag must not fire later.
            self.controls.seek_preview = None;
        }

        egui::CentralPanel::default().frame(egui::Frame::new().fill(egui::Color32::BLACK)).show(ui, |ui| {
            let rect = ui.available_rect_before_wrap();
            if let Ok(player) = &mut self.player {
                player.paint(ui, rect);
            }
            if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
                ui.put(rect, egui::Label::new(egui::RichText::new("Drop a file to open it").size(22.0)));
            }
        });

        for action in pending {
            self.apply(&ctx, action);
        }
    }
}
