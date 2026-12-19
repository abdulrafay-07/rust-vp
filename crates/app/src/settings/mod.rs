//! Settings that survive a restart: volume, mute, shuffle/repeat, recent files and where each
//! file was left off (resume). Stored as JSON in `%APPDATA%\rust-vp\settings.json` (on other
//! systems `$XDG_CONFIG_HOME` or `~/.config`).
//!
//! Reading never fails the app: a missing or damaged file just gives the defaults. Writing runs
//! on its own thread ([`Saver`]), so the window never waits for the disk.
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;

use serde::{Deserialize, Serialize};

use crate::playlist::Repeat;

/// How many recently opened files are remembered.
pub const MAX_RECENT: usize = 10;
/// How many files remember where they were left off.
pub const MAX_RESUME: usize = 100;
/// Before this many seconds a file is not worth resuming.
const RESUME_MIN: f64 = 10.0;
/// Within this many seconds of the end a file counts as finished.
const RESUME_END_MARGIN: f64 = 10.0;

/// Where one file was left off.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResumeEntry {
    pub path: String,
    pub seconds: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub volume: f64,
    pub muted: bool,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// Most recent first.
    pub recent: Vec<String>,
    /// Most recently updated first.
    pub resume: Vec<ResumeEntry>,
}

impl Default for Settings {
    fn default() -> Self {
        Self { volume: 100.0, muted: false, shuffle: false, repeat: Repeat::Off, recent: Vec::new(), resume: Vec::new() }
    }
}

impl Settings {
    /// Puts a file at the top of the recent list.
    pub fn add_recent(&mut self, path: &str) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.to_owned());
        self.recent.truncate(MAX_RECENT);
    }

    /// Where `path` was left off, if it was.
    pub fn resume_for(&self, path: &str) -> Option<f64> {
        self.resume.iter().find(|e| e.path == path).map(|e| e.seconds)
    }

    /// Notes the current position of `path`. Near the start or the end it forgets the file
    /// instead (nothing to resume). Returns whether anything changed.
    pub fn record_position(&mut self, path: &str, position: f64, duration: f64) -> bool {
        if !(duration.is_finite() && duration > 0.0 && position.is_finite()) {
            return false;
        }
        if position < RESUME_MIN || position > duration - RESUME_END_MARGIN {
            return self.forget_position(path);
        }
        if let Some(index) = self.resume.iter().position(|e| e.path == path) {
            if (self.resume[index].seconds - position).abs() < 1.0 {
                return false;
            }
            self.resume.remove(index);
        }
        self.resume.insert(0, ResumeEntry { path: path.to_owned(), seconds: position });
        self.resume.truncate(MAX_RESUME);
        true
    }

    /// Forgets where `path` was left off. Returns whether it was known.
    pub fn forget_position(&mut self, path: &str) -> bool {
        let before = self.resume.len();
        self.resume.retain(|e| e.path != path);
        self.resume.len() != before
    }

    /// Repairs values a hand-edited or damaged file could contain.
    fn sanitize(&mut self) {
        self.volume = if self.volume.is_finite() { self.volume.clamp(0.0, 150.0) } else { 100.0 };
        self.recent.truncate(MAX_RECENT);
        self.resume.retain(|e| e.seconds.is_finite() && e.seconds >= 0.0);
        self.resume.truncate(MAX_RESUME);
    }
}

/// The settings file: `<config dir>/rust-vp/settings.json`.
pub fn config_file() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("rust-vp").join("settings.json"))
}

/// Reads the settings; anything wrong gives the defaults.
pub fn load(path: &Path) -> Settings {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Settings::default();
    };
    let mut settings: Settings = serde_json::from_str(&text).unwrap_or_default();
    settings.sanitize();
    settings
}

/// Writes the settings through a temporary file, so a crash cannot leave half a file behind.
pub fn save(path: &Path, settings: &Settings) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_string_pretty(settings).map_err(io::Error::other)?;
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, text)?;
    std::fs::rename(&temp, path)
}

/// Writes settings on a background thread. Several quick changes are merged: only the newest
/// version is written.
pub struct Saver {
    sender: Option<Sender<Settings>>,
    thread: Option<JoinHandle<()>>,
}

impl Saver {
    pub fn start(path: PathBuf) -> Self {
        let (sender, receiver) = mpsc::channel::<Settings>();
        let thread = std::thread::spawn(move || {
            while let Ok(mut latest) = receiver.recv() {
                while let Ok(newer) = receiver.try_recv() {
                    latest = newer;
                }
                // A failed write (read-only disk, ...) must not disturb playback: settings are
                // a convenience.
                let _ = save(&path, &latest);
            }
        });
        Self { sender: Some(sender), thread: Some(thread) }
    }

    pub fn save(&self, settings: &Settings) {
        if let Some(sender) = &self.sender {
            let _ = sender.send(settings.clone());
        }
    }
}

impl Drop for Saver {
    /// Waits for the last write, so nothing is lost when the app closes.
    fn drop(&mut self) {
        self.sender.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rust-vp-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn recent_files_are_unique_newest_first_and_capped() {
        let mut s = Settings::default();
        for i in 0..15 {
            s.add_recent(&format!("f{i}"));
        }
        s.add_recent("f10");
        assert_eq!(s.recent.len(), MAX_RECENT);
        assert_eq!(s.recent[0], "f10");
        assert_eq!(s.recent.iter().filter(|p| *p == "f10").count(), 1);
    }

    #[test]
    fn a_position_in_the_middle_is_remembered() {
        let mut s = Settings::default();
        assert!(s.record_position("a.mkv", 120.0, 3600.0));
        assert_eq!(s.resume_for("a.mkv"), Some(120.0));
        assert!(!s.record_position("a.mkv", 120.4, 3600.0), "less than a second apart is no change");
        assert!(s.record_position("a.mkv", 300.0, 3600.0));
        assert_eq!(s.resume.len(), 1);
    }

    #[test]
    fn the_start_and_the_end_are_not_worth_resuming() {
        let mut s = Settings::default();
        s.record_position("a.mkv", 600.0, 3600.0);
        assert!(s.record_position("a.mkv", 5.0, 3600.0), "back at the start: forget it");
        assert_eq!(s.resume_for("a.mkv"), None);
        s.record_position("a.mkv", 600.0, 3600.0);
        assert!(s.record_position("a.mkv", 3595.0, 3600.0), "nearly finished: forget it");
        assert_eq!(s.resume_for("a.mkv"), None);
    }

    #[test]
    fn unknown_length_or_nonsense_changes_nothing() {
        let mut s = Settings::default();
        assert!(!s.record_position("a.mkv", 120.0, 0.0));
        assert!(!s.record_position("a.mkv", f64::NAN, 3600.0));
        assert!(s.resume.is_empty());
    }

    #[test]
    fn the_most_recently_updated_file_comes_first_and_the_list_is_capped() {
        let mut s = Settings::default();
        for i in 0..(MAX_RESUME + 5) {
            s.record_position(&format!("f{i}"), 100.0, 3600.0);
        }
        assert_eq!(s.resume.len(), MAX_RESUME);
        assert_eq!(s.resume[0].path, format!("f{}", MAX_RESUME + 4));
    }

    #[test]
    fn settings_survive_a_save_and_load() {
        let dir = temp_dir("roundtrip");
        let file = dir.join("settings.json");
        let mut s = Settings { volume: 80.0, muted: true, shuffle: true, repeat: Repeat::All, ..Settings::default() };
        s.add_recent("C:\\Videos\\a b.mkv");
        s.record_position("C:\\Videos\\a b.mkv", 99.5, 1000.0);
        save(&file, &s).expect("save works");
        assert_eq!(load(&file), s);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_or_damaged_file_gives_the_defaults() {
        let dir = temp_dir("damaged");
        std::fs::create_dir_all(&dir).expect("create the temp dir");
        assert_eq!(load(&dir.join("nope.json")), Settings::default());
        let bad = dir.join("bad.json");
        std::fs::write(&bad, "{ this is not json").expect("write the bad file");
        assert_eq!(load(&bad), Settings::default());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_hand_edited_file_with_silly_values_is_repaired() {
        let dir = temp_dir("silly");
        std::fs::create_dir_all(&dir).expect("create the temp dir");
        let file = dir.join("settings.json");
        std::fs::write(&file, r#"{"volume": 9000, "resume": [{"path": "a", "seconds": -5.0}], "future_key": 1}"#)
            .expect("write the file");
        let s = load(&file);
        assert_eq!(s.volume, 150.0);
        assert!(s.resume.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_saver_writes_the_newest_version_before_it_is_dropped() {
        let dir = temp_dir("saver");
        let file = dir.join("settings.json");
        let saver = Saver::start(file.clone());
        for volume in [10.0, 20.0, 30.0] {
            saver.save(&Settings { volume, ..Settings::default() });
        }
        drop(saver);
        assert_eq!(load(&file).volume, 30.0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
