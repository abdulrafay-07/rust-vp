//! What the user can ask for. The controls bar, keyboard shortcuts, drag-and-drop and the file
//! dialog all produce `Action`s; `App` is the only place that turns them into `Player` calls.
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Pick files in the system dialog; they replace the playlist and the first one plays.
    OpenDialog,
    /// Pick files in the system dialog; they are appended to the playlist.
    AddDialog,
    /// Replace the playlist with these files and play the first.
    OpenFiles(Vec<PathBuf>),
    /// Append files to the playlist (plays the first one if nothing is playing).
    AddFiles(Vec<PathBuf>),
    PlayIndex(usize),
    Next,
    Prev,
    RemoveAt(usize),
    MoveItem { from: usize, to: usize },
    ClearPlaylist,
    /// Forget the recent files and every resume position.
    ClearHistory,
    ToggleShuffle,
    CycleRepeat,
    TogglePlaylistPanel,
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
        // Never seek to the very end: that would finish the file at once.
        Some(fraction) if !pointer_down => {
            let latest = (duration - 1.0).max(0.0);
            (None, Some(fraction_to_seconds(fraction, duration).min(latest)))
        }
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
    fn no_preview_means_nothing_happens() {
        assert_eq!(seek_commit(None, true, 100.0), (None, None));
    }

    #[test]
    fn seeking_to_the_end_stops_just_before_it() {
        assert_eq!(seek_commit(Some(1.0), false, 100.0), (None, Some(99.0)));
        assert_eq!(seek_commit(Some(1.0), false, 0.5), (None, Some(0.0)));
    }

    #[test]
    fn unknown_duration_never_restarts_the_file() {
        // duration 0.0 = unknown: a commit must not turn into a seek to 0 (use `can_seek` first).
        assert_eq!(seek_commit(Some(0.7), false, 0.0), (None, Some(0.0)));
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
