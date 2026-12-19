//! rust-vp-player: the playback engine behind rust-vp.
//!
//! This is the public contract from `CONTEXT.md` section 4. Claude B's UI talks to the player
//! only through [`Player`]. **Milestone 0: playback is still a stub.** [`Player::new`] now loads
//! `libmpv-2.dll` (from the program's own folder) and starts libmpv, so a missing or wrong DLL is
//! reported as an error. Beyond that the player keeps the cached values (volume, speed, mute,
//! pause) so the UI can be built against it, but it plays nothing yet: [`Player::open`] fails
//! with a clear message until milestone 1.
//!
//! Conventions:
//! - [`PlaybackState::duration`] of `0.0` means "unknown / nothing loaded".
//! - [`Player::set_volume`] and [`Player::set_speed`] clamp to their documented ranges.
//! - Call [`Player::poll_events`] once per frame, **before** reading [`Player::state`].

#![warn(missing_docs)]

mod mpv;

use std::fmt;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};

/// Lowest accepted volume, in percent.
pub const VOLUME_MIN: f64 = 0.0;
/// Highest accepted volume, in percent (mpv is told `volume-max=150`).
pub const VOLUME_MAX: f64 = 150.0;
/// Slowest accepted playback speed.
pub const SPEED_MIN: f64 = 0.25;
/// Fastest accepted playback speed.
pub const SPEED_MAX: f64 = 4.0;

/// One audio or subtitle track of the loaded file.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    /// The id to pass to [`Player::select_audio`] / [`Player::select_subtitle`].
    pub id: i64,
    /// The track's title, if the file has one.
    pub title: Option<String>,
    /// The track's language code (for example `eng`), if known.
    pub lang: Option<String>,
    /// The track's codec, if known.
    pub codec: Option<String>,
}

/// A cheap snapshot of the player's cached values.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaybackState {
    /// The loaded file, if any.
    pub file: Option<PathBuf>,
    /// Current position in seconds.
    pub position: f64,
    /// Length in seconds; `0.0` means unknown or nothing loaded.
    pub duration: f64,
    /// Whether playback is paused.
    pub paused: bool,
    /// Volume in percent, `0.0..=150.0`.
    pub volume: f64,
    /// Whether sound is muted.
    pub muted: bool,
    /// Playback speed, `0.25..=4.0`.
    pub speed: f64,
    /// Width and height of the video picture, once known.
    pub video_size: Option<(u32, u32)>,
}

impl Default for PlaybackState {
    fn default() -> Self {
        Self {
            file: None,
            position: 0.0,
            duration: 0.0,
            paused: true,
            volume: 100.0,
            muted: false,
            speed: 1.0,
            video_size: None,
        }
    }
}

/// Something that happened in the player; drain with [`Player::poll_events`].
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerEvent {
    /// A file finished loading; duration and tracks are now known.
    FileLoaded,
    /// The file played to its end.
    EndOfFile,
    /// Something went wrong; the text is meant to be shown to the user.
    Error(String),
    /// The list of audio or subtitle tracks changed.
    TracksChanged,
}

/// Why a player call failed.
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerError {
    /// `libmpv-2.dll` was not found next to the program.
    LibMpvMissing,
    /// eframe is not running its OpenGL (`glow`) renderer, so video cannot be drawn.
    NoGlContext,
    /// The file could not be opened.
    OpenFailed(String),
    /// libmpv reported an error.
    Mpv(String),
}

impl fmt::Display for PlayerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LibMpvMissing => f.write_str("libmpv-2.dll was not found next to the program"),
            Self::NoGlContext => {
                f.write_str("the window is not using the OpenGL renderer, so video cannot be shown")
            }
            Self::OpenFailed(why) => write!(f, "could not open the file: {why}"),
            Self::Mpv(why) => write!(f, "player error: {why}"),
        }
    }
}

impl std::error::Error for PlayerError {}

/// The video player. Lives on the UI thread only: it is not `Send`.
pub struct Player {
    state: PlaybackState,
    // The running libmpv. Not used yet: playback is wired up in milestone 1. `None` only in unit
    // tests, which have no DLL.
    _mpv: Option<mpv::Mpv>,
    // Raw pointers are neither `Send` nor `Sync`, which pins the player to the UI thread.
    _ui_thread_only: PhantomData<*const ()>,
}

impl Player {
    /// Creates the player. Call once from eframe's app-creation closure.
    ///
    /// Fails with [`PlayerError::NoGlContext`] if eframe is not using its `glow` renderer, and
    /// with [`PlayerError::LibMpvMissing`] if `libmpv-2.dll` is not next to the program.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, PlayerError> {
        if cc.gl.is_none() {
            return Err(PlayerError::NoGlContext);
        }
        let mpv = mpv::Mpv::new(&mpv::dll_next_to_exe()?)?;
        Ok(Self {
            _mpv: Some(mpv),
            ..Self::with_defaults()
        })
    }

    fn with_defaults() -> Self {
        Self {
            state: PlaybackState::default(),
            _mpv: None,
            _ui_thread_only: PhantomData,
        }
    }

    /// Opens a file. **Stub:** always fails until milestone 1.
    pub fn open(&mut self, path: &Path) -> Result<(), PlayerError> {
        Err(PlayerError::OpenFailed(format!(
            "playback is not built yet (milestone 1): {}",
            path.display()
        )))
    }

    /// Starts or resumes playback.
    pub fn play(&mut self) {
        self.state.paused = false;
    }

    /// Pauses playback.
    pub fn pause(&mut self) {
        self.state.paused = true;
    }

    /// Switches between playing and paused.
    pub fn toggle_pause(&mut self) {
        self.state.paused = !self.state.paused;
    }

    /// Stops playback and unloads the file.
    pub fn stop(&mut self) {
        self.state.file = None;
        self.state.position = 0.0;
        self.state.duration = 0.0;
        self.state.video_size = None;
        self.state.paused = true;
    }

    /// Jumps to an absolute position, in seconds.
    pub fn seek_to(&mut self, seconds: f64) {
        if seconds.is_finite() {
            self.state.position = seconds.clamp(0.0, self.state.duration);
        }
    }

    /// Jumps forward (positive) or back (negative) by some seconds.
    pub fn seek_by(&mut self, delta_seconds: f64) {
        if delta_seconds.is_finite() {
            self.seek_to(self.state.position + delta_seconds);
        }
    }

    /// Sets the volume in percent; clamped to `0.0..=150.0`.
    pub fn set_volume(&mut self, percent: f64) {
        if percent.is_finite() {
            self.state.volume = percent.clamp(VOLUME_MIN, VOLUME_MAX);
        }
    }

    /// Mutes or unmutes the sound.
    pub fn set_muted(&mut self, muted: bool) {
        self.state.muted = muted;
    }

    /// Sets the playback speed; clamped to `0.25..=4.0`.
    pub fn set_speed(&mut self, speed: f64) {
        if speed.is_finite() {
            self.state.speed = speed.clamp(SPEED_MIN, SPEED_MAX);
        }
    }

    /// The loaded file's audio tracks. **Stub:** empty.
    pub fn audio_tracks(&self) -> Vec<Track> {
        Vec::new()
    }

    /// The loaded file's subtitle tracks. **Stub:** empty.
    pub fn subtitle_tracks(&self) -> Vec<Track> {
        Vec::new()
    }

    /// Picks an audio track by id; `None` lets the player choose. **Stub:** does nothing.
    pub fn select_audio(&mut self, _id: Option<i64>) {}

    /// Picks a subtitle track by id; `None` turns subtitles off. **Stub:** does nothing.
    pub fn select_subtitle(&mut self, _id: Option<i64>) {}

    /// Loads an external subtitle file. **Stub:** always fails until milestone 2.
    pub fn add_subtitle_file(&mut self, path: &Path) -> Result<(), PlayerError> {
        Err(PlayerError::OpenFailed(format!(
            "subtitles are not built yet (milestone 2): {}",
            path.display()
        )))
    }

    /// A cheap snapshot of the cached values; safe to call every frame.
    ///
    /// It never asks libmpv anything. [`Player::poll_events`] is what refreshes the cache, so
    /// call that first.
    pub fn state(&self) -> PlaybackState {
        self.state.clone()
    }

    /// Drains what happened since the last call. Call once per frame, before [`Player::state`].
    pub fn poll_events(&mut self) -> Vec<PlayerEvent> {
        Vec::new()
    }

    /// Draws the current video frame into `rect`. **Stub:** draws a grey placeholder.
    pub fn paint(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, 0.0, egui::Color32::BLACK);
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "rust-vp player (stub): no video yet",
            egui::FontId::proportional(16.0),
            egui::Color32::GRAY,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_mean_nothing_loaded() {
        let s = Player::with_defaults().state();
        assert_eq!(s.file, None);
        assert_eq!(s.duration, 0.0);
        assert!(s.paused);
        assert_eq!((s.volume, s.speed, s.muted), (100.0, 1.0, false));
    }

    #[test]
    fn volume_and_speed_clamp_and_ignore_nonsense() {
        let mut p = Player::with_defaults();
        p.set_volume(500.0);
        assert_eq!(p.state().volume, VOLUME_MAX);
        p.set_volume(-3.0);
        assert_eq!(p.state().volume, VOLUME_MIN);
        p.set_volume(f64::NAN);
        assert_eq!(p.state().volume, VOLUME_MIN);
        p.set_speed(100.0);
        assert_eq!(p.state().speed, SPEED_MAX);
        p.set_speed(0.0);
        assert_eq!(p.state().speed, SPEED_MIN);
        p.set_speed(f64::INFINITY);
        assert_eq!(p.state().speed, SPEED_MIN);
    }

    #[test]
    fn pause_mute_and_toggle_update_the_cache() {
        let mut p = Player::with_defaults();
        p.play();
        assert!(!p.state().paused);
        p.toggle_pause();
        assert!(p.state().paused);
        p.set_muted(true);
        assert!(p.state().muted);
    }

    #[test]
    fn seeking_with_nothing_loaded_stays_at_zero() {
        let mut p = Player::with_defaults();
        p.seek_to(30.0);
        p.seek_by(-5.0);
        p.seek_by(f64::NAN);
        assert_eq!(p.state().position, 0.0);
    }

    #[test]
    fn stubs_fail_with_readable_errors() {
        let mut p = Player::with_defaults();
        let err = p.open(Path::new("movie.mkv")).unwrap_err();
        assert!(matches!(err, PlayerError::OpenFailed(_)));
        assert!(err.to_string().contains("movie.mkv"));
        assert!(p.add_subtitle_file(Path::new("movie.srt")).is_err());
        assert!(p.poll_events().is_empty());
        assert!(p.audio_tracks().is_empty() && p.subtitle_tracks().is_empty());
    }
}
