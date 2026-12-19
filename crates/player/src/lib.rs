//! rust-vp-player: the playback engine behind rust-vp.
//!
//! This is the public contract from `CONTEXT.md` section 4. Claude B's UI talks to the player
//! only through [`Player`].
//!
//! **Milestone 1:** [`Player::new`] loads `libmpv-2.dll` (from the program's own folder), starts
//! libmpv and gives it an OpenGL render context, so [`Player::open`], play/pause, seeking, volume,
//! mute, speed and [`Player::paint`] really work. Audio and subtitle tracks (milestone 2) are
//! still stubs.
//!
//! Conventions:
//! - Nothing here waits for libmpv. Commands are queued; what happened comes back through
//!   [`Player::poll_events`] and the cached values of [`Player::state`].
//! - [`Player::open`] returning `Ok` only means "queued". The outcome arrives as
//!   [`PlayerEvent::FileLoaded`] or [`PlayerEvent::Error`].
//! - [`PlaybackState::duration`] of `0.0` means "unknown / nothing loaded".
//! - [`Player::set_volume`] and [`Player::set_speed`] clamp to their documented ranges.
//! - Call [`Player::poll_events`] once per frame, **before** reading [`Player::state`].

#![warn(missing_docs)]

mod mpv;
mod video;

use std::ffi::c_int;
use std::fmt;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// After a seek, how long older position reports from libmpv are ignored (unless libmpv says
/// earlier that the seek is done), so the position does not jump back before it moves on.
const SEEK_HOLD: Duration = Duration::from_millis(400);

/// Lowest accepted volume, in percent.
pub const VOLUME_MIN: f64 = 0.0;
/// Highest accepted volume, in percent (mpv is told `volume-max=150`).
pub const VOLUME_MAX: f64 = 150.0;
/// Slowest accepted playback speed.
pub const SPEED_MIN: f64 = 0.25;
/// Fastest accepted playback speed.
pub const SPEED_MAX: f64 = 4.0;

/// The request id of the `loadfile` command, so that its answer can be told apart from the
/// answers to seeks and the like.
const OPEN_REQUEST: u64 = 1;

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
    /// Whether playback is paused. Reads `true` while no file is loaded.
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

/// What the player knows, kept up to date from libmpv's property-change events.
struct Cache {
    state: PlaybackState,
    display_width: i64,
    display_height: i64,
    /// Whether the end of the current file has already been reported.
    eof_reported: bool,
    /// While set and in the future, position reports from libmpv are ignored: a seek was just
    /// requested, and they still describe the place we are leaving.
    seek_hold_until: Option<Instant>,
}

impl Cache {
    fn new() -> Self {
        Self {
            state: PlaybackState::default(),
            display_width: 0,
            display_height: 0,
            eof_reported: false,
            seek_hold_until: None,
        }
    }

    fn seek_holding(&self) -> bool {
        self.seek_hold_until.is_some_and(|until| Instant::now() < until)
    }

    /// Shows the new position at once after a seek request, instead of waiting for libmpv.
    fn note_seek(&mut self, position: f64) {
        self.state.position = position;
        self.seek_hold_until = Some(Instant::now() + SEEK_HOLD);
    }

    /// Stores a changed property. Events worth telling the UI about are added to `out`.
    fn apply_property(&mut self, name: &str, value: mpv::Value, out: &mut Vec<PlayerEvent>) {
        use mpv::Value;
        match (name, value) {
            ("time-pos", Value::Double(v)) => {
                if !self.seek_holding() {
                    self.state.position = v.max(0.0);
                }
            }
            ("time-pos", _) => {
                self.state.position = 0.0;
                self.seek_hold_until = None;
            }
            ("duration", Value::Double(v)) => self.state.duration = v.max(0.0),
            ("duration", _) => self.state.duration = 0.0,
            ("pause", Value::Flag(paused)) => self.state.paused = paused,
            ("volume", Value::Double(v)) => self.state.volume = v.clamp(VOLUME_MIN, VOLUME_MAX),
            ("mute", Value::Flag(muted)) => self.state.muted = muted,
            ("speed", Value::Double(v)) => self.state.speed = v.clamp(SPEED_MIN, SPEED_MAX),
            ("path", Value::Text(path)) => self.state.file = Some(PathBuf::from(path)),
            ("path", _) => self.state.file = None,
            ("dwidth", Value::Int(v)) => self.set_display_size(Some(v), None),
            ("dwidth", _) => self.set_display_size(Some(0), None),
            ("dheight", Value::Int(v)) => self.set_display_size(None, Some(v)),
            ("dheight", _) => self.set_display_size(None, Some(0)),
            ("eof-reached", Value::Flag(true)) => self.report_end_of_file(out),
            // Seeking back from the end clears the flag: the next end of file is news again.
            ("eof-reached", Value::Flag(false)) => self.eof_reported = false,
            _ => {}
        }
    }

    fn set_display_size(&mut self, width: Option<i64>, height: Option<i64>) {
        if let Some(width) = width {
            self.display_width = width;
        }
        if let Some(height) = height {
            self.display_height = height;
        }
        let size = u32::try_from(self.display_width)
            .ok()
            .zip(u32::try_from(self.display_height).ok());
        self.state.video_size = size.filter(|&(w, h)| w > 0 && h > 0);
    }

    /// Reports the end of the file once, however many ways libmpv has of telling us.
    fn report_end_of_file(&mut self, out: &mut Vec<PlayerEvent>) {
        if !self.eof_reported {
            self.eof_reported = true;
            out.push(PlayerEvent::EndOfFile);
        }
    }

    /// Forgets the loaded file.
    fn clear_file(&mut self) {
        self.state.file = None;
        self.state.position = 0.0;
        self.state.duration = 0.0;
        self.state.video_size = None;
        self.display_width = 0;
        self.display_height = 0;
        self.seek_hold_until = None;
    }
}

/// The video player. Lives on the UI thread only: it is not `Send`.
pub struct Player {
    // Field order matters: the video, and with it libmpv's render context, must be dropped
    // before libmpv itself.
    video: Option<video::Video>,
    mpv: Option<mpv::Mpv>,
    cache: Cache,
    /// Events produced by calls (such as a command that could not be queued), handed out by the
    /// next `poll_events`.
    pending: Vec<PlayerEvent>,
    // Raw pointers are neither `Send` nor `Sync`, which pins the player to the UI thread.
    _ui_thread_only: PhantomData<*const ()>,
}

impl Player {
    /// Creates the player. Call once from eframe's app-creation closure, where the GL context
    /// is current.
    ///
    /// Fails with [`PlayerError::NoGlContext`] if eframe is not using its `glow` renderer, and
    /// with [`PlayerError::LibMpvMissing`] if `libmpv-2.dll` is not next to the program.
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, PlayerError> {
        if cc.gl.is_none() {
            return Err(PlayerError::NoGlContext);
        }
        let Some(gl_loader) = cc.get_proc_address.clone() else {
            return Err(PlayerError::NoGlContext);
        };
        let mpv = mpv::Mpv::new(&mpv::dll_next_to_exe()?, &cc.egui_ctx)?;
        let render = mpv.create_render_context(gl_loader, cc.egui_ctx.clone())?;
        Ok(Self {
            video: Some(video::Video::new(render)),
            mpv: Some(mpv),
            ..Self::with_defaults()
        })
    }

    /// A player with no engine behind it, for unit tests.
    fn with_defaults() -> Self {
        Self {
            video: None,
            mpv: None,
            cache: Cache::new(),
            pending: Vec::new(),
            _ui_thread_only: PhantomData,
        }
    }

    /// Runs a libmpv call, if there is an engine. A failure is not lost: it is reported as a
    /// [`PlayerEvent::Error`] by the next `poll_events`.
    fn send(&mut self, call: impl FnOnce(&mpv::Mpv) -> Result<(), PlayerError>) {
        let result = self.mpv.as_ref().map(call);
        if let Some(Err(error)) = result {
            self.pending.push(PlayerEvent::Error(error.to_string()));
        }
    }

    /// mpv's description of an error code, prefixed with what was being done.
    fn describe(&self, code: c_int, what: &str) -> String {
        let reason = match &self.mpv {
            Some(mpv) => mpv.error_text(code),
            None => format!("libmpv error {code}"),
        };
        format!("{what}: {reason}")
    }

    /// Opens a file and starts playing it. Returns as soon as the request is queued; the outcome
    /// arrives as [`PlayerEvent::FileLoaded`] or [`PlayerEvent::Error`].
    pub fn open(&mut self, path: &Path) -> Result<(), PlayerError> {
        let Some(mpv) = &self.mpv else {
            return Err(PlayerError::OpenFailed(format!(
                "no player engine is running: {}",
                path.display()
            )));
        };
        // libmpv takes UTF-8 (on Windows it converts to UTF-16 itself).
        let Some(text) = path.to_str() else {
            return Err(PlayerError::OpenFailed(format!(
                "the file name cannot be passed to the player: {}",
                path.display()
            )));
        };
        mpv.command_async(OPEN_REQUEST, &["loadfile", text, "replace"])
            .map_err(|error| PlayerError::OpenFailed(error.to_string()))
    }

    /// Starts or resumes playback.
    pub fn play(&mut self) {
        self.set_paused(false);
    }

    /// Pauses playback.
    pub fn pause(&mut self) {
        self.set_paused(true);
    }

    /// Switches between playing and paused.
    pub fn toggle_pause(&mut self) {
        let paused = self.state().paused;
        self.set_paused(!paused);
    }

    fn set_paused(&mut self, paused: bool) {
        self.cache.state.paused = paused;
        self.send(|mpv| mpv.set_flag("pause", paused));
    }

    /// Stops playback and unloads the file.
    pub fn stop(&mut self) {
        // `paused` is left alone on purpose: libmpv's `pause` property does not change on `stop`,
        // and `state()` already reads `true` while no file is loaded.
        self.cache.clear_file();
        self.send(|mpv| mpv.command_async(0, &["stop"]));
    }

    /// Jumps to an absolute position, in seconds.
    pub fn seek_to(&mut self, seconds: f64) {
        if !seconds.is_finite() {
            return;
        }
        let target = self.clamp_position(seconds);
        if self.cache.state.file.is_some() {
            self.cache.note_seek(target);
        }
        let text = target.to_string();
        self.send(|mpv| mpv.command_async(0, &["seek", text.as_str(), "absolute"]));
    }

    /// Jumps forward (positive) or back (negative) by some seconds.
    pub fn seek_by(&mut self, delta_seconds: f64) {
        if !delta_seconds.is_finite() {
            return;
        }
        if self.cache.state.file.is_some() {
            let target = self.clamp_position(self.cache.state.position + delta_seconds);
            self.cache.note_seek(target);
        }
        let text = delta_seconds.to_string();
        self.send(|mpv| mpv.command_async(0, &["seek", text.as_str(), "relative"]));
    }

    /// Keeps a position between 0 and the length of the file (when the length is known).
    fn clamp_position(&self, seconds: f64) -> f64 {
        let duration = self.cache.state.duration;
        if duration > 0.0 {
            seconds.clamp(0.0, duration)
        } else {
            seconds.max(0.0)
        }
    }

    /// Sets the volume in percent; clamped to `0.0..=150.0`.
    pub fn set_volume(&mut self, percent: f64) {
        if percent.is_finite() {
            let volume = percent.clamp(VOLUME_MIN, VOLUME_MAX);
            self.cache.state.volume = volume;
            self.send(|mpv| mpv.set_double("volume", volume));
        }
    }

    /// Mutes or unmutes the sound.
    pub fn set_muted(&mut self, muted: bool) {
        self.cache.state.muted = muted;
        self.send(|mpv| mpv.set_flag("mute", muted));
    }

    /// Sets the playback speed; clamped to `0.25..=4.0`.
    pub fn set_speed(&mut self, speed: f64) {
        if speed.is_finite() {
            let speed = speed.clamp(SPEED_MIN, SPEED_MAX);
            self.cache.state.speed = speed;
            self.send(|mpv| mpv.set_double("speed", speed));
        }
    }

    /// The loaded file's audio tracks. **Stub** until milestone 2: empty.
    pub fn audio_tracks(&self) -> Vec<Track> {
        Vec::new()
    }

    /// The loaded file's subtitle tracks. **Stub** until milestone 2: empty.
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
    /// call that first. `paused` reads `true` while no file is loaded.
    pub fn state(&self) -> PlaybackState {
        let mut state = self.cache.state.clone();
        if state.file.is_none() {
            state.paused = true;
        }
        state
    }

    /// Drains what happened since the last call and refreshes the cache. Call once per frame,
    /// before [`Player::state`].
    pub fn poll_events(&mut self) -> Vec<PlayerEvent> {
        let mut out = std::mem::take(&mut self.pending);
        let events: Vec<mpv::Event> = match &self.mpv {
            Some(mpv) => std::iter::from_fn(|| mpv.next_event()).collect(),
            None => Vec::new(),
        };
        for event in events {
            match event {
                mpv::Event::FileLoaded => {
                    self.cache.eof_reported = false;
                    self.cache.seek_hold_until = None;
                    out.push(PlayerEvent::FileLoaded);
                }
                // The seek is done: from now on libmpv's positions are the truth again.
                mpv::Event::PlaybackRestart => self.cache.seek_hold_until = None,
                mpv::Event::EndFile { reason, error } => {
                    if reason == mpv::END_FILE_REASON_ERROR {
                        out.push(PlayerEvent::Error(
                            self.describe(error, "could not play the file"),
                        ));
                    } else if reason == mpv::END_FILE_REASON_EOF {
                        self.cache.report_end_of_file(&mut out);
                    }
                }
                mpv::Event::CommandReply { userdata, error } => {
                    if userdata == OPEN_REQUEST && error < 0 {
                        out.push(PlayerEvent::Error(
                            self.describe(error, "could not open the file"),
                        ));
                    }
                }
                mpv::Event::Property { name, value } => {
                    self.cache.apply_property(&name, value, &mut out);
                }
                mpv::Event::Shutdown => {}
            }
        }
        out
    }

    /// Draws the current video frame into `rect`, on a black background. Shows a short message
    /// while no file is loaded.
    pub fn paint(&mut self, ui: &mut egui::Ui, rect: egui::Rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, 0.0, egui::Color32::BLACK);
        match (&self.video, &self.cache.state.file) {
            (Some(video), Some(_)) => video.paint(painter, rect),
            _ => {
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "No video loaded",
                    egui::FontId::proportional(16.0),
                    egui::Color32::GRAY,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mpv::Value;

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
        p.cache.state.file = Some(PathBuf::from("movie.mkv"));
        p.play();
        assert!(!p.state().paused);
        p.toggle_pause();
        assert!(p.state().paused);
        p.set_muted(true);
        assert!(p.state().muted);
    }

    #[test]
    fn an_idle_player_always_reads_as_paused() {
        let mut p = Player::with_defaults();
        p.play();
        assert!(p.state().paused, "nothing is loaded, so nothing is playing");
    }

    #[test]
    fn seeking_with_no_engine_changes_nothing() {
        let mut p = Player::with_defaults();
        p.seek_to(30.0);
        p.seek_by(-5.0);
        p.seek_by(f64::NAN);
        assert_eq!(p.state().position, 0.0);
        assert!(p.poll_events().is_empty());
    }

    #[test]
    fn a_seek_shows_the_new_position_at_once_and_holds_off_older_reports() {
        let mut p = Player::with_defaults();
        p.cache.state.file = Some(PathBuf::from("movie.mkv"));
        p.cache.state.duration = 100.0;
        let mut out = Vec::new();

        p.seek_to(50.0);
        assert_eq!(p.state().position, 50.0);
        // Make the hold long enough that a slow test machine cannot outlast it.
        p.cache.seek_hold_until = Some(Instant::now() + Duration::from_secs(60));
        // libmpv still reports the place we left: ignored while the seek is in flight.
        p.cache.apply_property("time-pos", Value::Double(10.0), &mut out);
        assert_eq!(p.state().position, 50.0);
        // Once libmpv says the seek is done, its reports count again.
        p.cache.seek_hold_until = None;
        p.cache.apply_property("time-pos", Value::Double(51.0), &mut out);
        assert_eq!(p.state().position, 51.0);
    }

    #[test]
    fn relative_seeks_stay_inside_the_file() {
        let mut p = Player::with_defaults();
        p.cache.state.file = Some(PathBuf::from("movie.mkv"));
        p.cache.state.duration = 100.0;
        p.cache.state.position = 10.0;
        p.seek_by(-20.0);
        assert_eq!(p.state().position, 0.0);
        p.seek_by(500.0);
        assert_eq!(p.state().position, 100.0);
    }

    #[test]
    fn stubs_fail_with_readable_errors() {
        let mut p = Player::with_defaults();
        let err = p.open(Path::new("movie.mkv")).unwrap_err();
        assert!(matches!(err, PlayerError::OpenFailed(_)));
        assert!(err.to_string().contains("movie.mkv"));
        assert!(p.add_subtitle_file(Path::new("movie.srt")).is_err());
        assert!(p.audio_tracks().is_empty() && p.subtitle_tracks().is_empty());
    }

    #[test]
    fn properties_fill_the_cache() {
        let mut cache = Cache::new();
        let mut out = Vec::new();
        cache.apply_property("time-pos", Value::Double(12.5), &mut out);
        cache.apply_property("duration", Value::Double(90.0), &mut out);
        cache.apply_property("pause", Value::Flag(false), &mut out);
        cache.apply_property("volume", Value::Double(250.0), &mut out);
        cache.apply_property("mute", Value::Flag(true), &mut out);
        cache.apply_property("speed", Value::Double(1.5), &mut out);
        cache.apply_property("path", Value::Text("C:\\films\\a.mkv".to_owned()), &mut out);
        let s = &cache.state;
        assert_eq!((s.position, s.duration, s.paused), (12.5, 90.0, false));
        assert_eq!((s.volume, s.muted, s.speed), (VOLUME_MAX, true, 1.5));
        assert_eq!(s.file.as_deref(), Some(Path::new("C:\\films\\a.mkv")));
        assert!(out.is_empty());
    }

    #[test]
    fn unloading_resets_position_duration_and_file() {
        let mut cache = Cache::new();
        let mut out = Vec::new();
        cache.apply_property("path", Value::Text("a.mkv".to_owned()), &mut out);
        cache.apply_property("duration", Value::Double(60.0), &mut out);
        cache.apply_property("time-pos", Value::Double(5.0), &mut out);
        cache.apply_property("path", Value::None, &mut out);
        cache.apply_property("duration", Value::None, &mut out);
        cache.apply_property("time-pos", Value::None, &mut out);
        let s = &cache.state;
        assert_eq!((s.file.clone(), s.position, s.duration), (None, 0.0, 0.0));
    }

    #[test]
    fn video_size_needs_both_sides() {
        let mut cache = Cache::new();
        let mut out = Vec::new();
        cache.apply_property("dwidth", Value::Int(1920), &mut out);
        assert_eq!(cache.state.video_size, None);
        cache.apply_property("dheight", Value::Int(1080), &mut out);
        assert_eq!(cache.state.video_size, Some((1920, 1080)));
        cache.apply_property("dheight", Value::None, &mut out);
        assert_eq!(cache.state.video_size, None);
    }

    #[test]
    fn stopping_keeps_what_libmpv_said_about_pause() {
        // libmpv keeps `pause` as it was across `stop`, and sends no new `pause` event when the
        // next file starts, so the cache must not invent a `paused = true` of its own.
        let mut p = Player::with_defaults();
        let mut out = Vec::new();
        p.cache.apply_property("path", Value::Text("a.mkv".to_owned()), &mut out);
        p.cache.apply_property("pause", Value::Flag(false), &mut out);
        p.stop();
        assert!(p.state().paused, "nothing is loaded, so nothing is playing");
        p.cache.apply_property("path", Value::Text("b.mkv".to_owned()), &mut out);
        assert!(!p.state().paused, "the next file plays, as libmpv last said");
    }

    #[test]
    fn the_end_of_a_file_is_reported_again_after_seeking_back() {
        let mut cache = Cache::new();
        let mut out = Vec::new();
        cache.apply_property("eof-reached", Value::Flag(true), &mut out);
        cache.apply_property("eof-reached", Value::Flag(false), &mut out);
        cache.apply_property("eof-reached", Value::Flag(true), &mut out);
        assert_eq!(out, vec![PlayerEvent::EndOfFile, PlayerEvent::EndOfFile]);
    }

    #[test]
    fn the_end_of_a_file_is_reported_once() {
        let mut cache = Cache::new();
        let mut out = Vec::new();
        cache.apply_property("eof-reached", Value::Flag(false), &mut out);
        assert!(out.is_empty());
        cache.apply_property("eof-reached", Value::Flag(true), &mut out);
        cache.apply_property("eof-reached", Value::Flag(true), &mut out);
        cache.report_end_of_file(&mut out);
        assert_eq!(out, vec![PlayerEvent::EndOfFile]);
    }
}
