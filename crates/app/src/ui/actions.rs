//! What the user can ask for. The controls bar, keyboard shortcuts, drag-and-drop and the file
//! dialog all produce `Action`s; `App` is the only place that turns them into `Player` calls.
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    OpenDialog,
    Open(PathBuf),
    TogglePause,
    Stop,
    SeekTo(f64),
    SeekBy(f64),
    SetVolume(f64),
    VolumeBy(f64),
    ToggleMute,
    ToggleFullscreen,
    ExitFullscreen,
}

/// File extensions offered first in the open dialog ("All files" is always available too).
pub const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "avi", "mov", "webm", "wmv", "flv", "m4v", "mpg", "mpeg", "ts", "m2ts", "ogv",
    "3gp", "mp3", "flac", "ogg", "wav", "m4a", "opus",
];

/// Where a position fraction (0..=1) lands in a file of `duration` seconds.
/// `duration == 0.0` means unknown (player contract), which gives 0.
pub fn fraction_to_seconds(fraction: f32, duration: f64) -> f64 {
    if duration > 0.0 && duration.is_finite() { f64::from(fraction).clamp(0.0, 1.0) * duration } else { 0.0 }
}

/// Seek-bar dragging: while the pointer is down we only *preview* the position; one seek is sent when
/// it is released (dozens of seeks per second would make the picture stutter).
/// Returns `(new preview, seek to send in seconds)`.
pub fn seek_commit(preview: Option<f32>, pointer_down: bool, duration: f64) -> (Option<f32>, Option<f64>) {
    match preview {
        Some(fraction) if !pointer_down => (None, Some(fraction_to_seconds(fraction, duration))),
        other => (other, None),
    }
}

#[cfg(test)]
mod tests {
    use super::{fraction_to_seconds, seek_commit};

    #[test]
    fn dragging_previews_without_seeking() {
        assert_eq!(seek_commit(Some(0.25), true, 100.0), (Some(0.25), None));
    }

    #[test]
    fn releasing_sends_exactly_one_seek() {
        assert_eq!(seek_commit(Some(0.25), false, 100.0), (None, Some(25.0)));
        assert_eq!(seek_commit(None, false, 100.0), (None, None));
    }

    #[test]
    fn fraction_maps_onto_duration() {
        assert_eq!(fraction_to_seconds(0.5, 200.0), 100.0);
        assert_eq!(fraction_to_seconds(1.5, 200.0), 200.0);
        assert_eq!(fraction_to_seconds(-1.0, 200.0), 0.0);
    }

    #[test]
    fn unknown_duration_gives_zero() {
        assert_eq!(fraction_to_seconds(0.5, 0.0), 0.0);
        assert_eq!(fraction_to_seconds(0.5, f64::NAN), 0.0);
    }
}
