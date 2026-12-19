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
    /// Pick a subtitle file in the system dialog and show it.
    SubtitleDialog,
    /// Show this subtitle file (loaded from disk).
    LoadSubtitle(PathBuf),
    /// `None` = automatic.
    SelectAudio(Option<i64>),
    /// `None` = subtitles off.
    SelectSubtitle(Option<i64>),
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

/// File extensions of subtitle files (also used to tell a dropped subtitle from a dropped video).
pub const SUBTITLE_EXTENSIONS: &[&str] = &["srt", "ass", "ssa", "sub", "vtt", "sup"];

pub fn is_subtitle_file(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| SUBTITLE_EXTENSIONS.iter().any(|s| s.eq_ignore_ascii_case(e)))
}

/// Menu text for a track: `"eng - Commentary"`, `"eng"`, `"Commentary"`, or `"Track 3"`.
pub fn track_label(track: &rust_vp_player::Track) -> String {
    let lang = track.lang.as_deref().filter(|l| !l.is_empty());
    let title = track.title.as_deref().filter(|t| !t.is_empty());
    let name = match (lang, title) {
        (Some(l), Some(t)) => format!("{l} - {t}"),
        (Some(x), None) | (None, Some(x)) => x.to_owned(),
        (None, None) => format!("Track {}", track.id),
    };
    match track.codec.as_deref().filter(|c| !c.is_empty()) {
        Some(codec) => format!("{}: {name} ({codec})", track.id),
        None => format!("{}: {name}", track.id),
    }
}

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
    use super::{fraction_to_seconds, is_subtitle_file, seek_commit, track_label};
    use rust_vp_player::Track;
    use std::path::Path;

    fn track(id: i64, lang: Option<&str>, title: Option<&str>, codec: Option<&str>) -> Track {
        Track {
            id,
            title: title.map(str::to_owned),
            lang: lang.map(str::to_owned),
            codec: codec.map(str::to_owned),
            selected: false,
        }
    }

    #[test]
    fn track_labels_use_what_the_file_knows() {
        assert_eq!(track_label(&track(2, Some("eng"), Some("Commentary"), Some("aac"))), "2: eng - Commentary (aac)");
        assert_eq!(track_label(&track(1, Some("fra"), None, None)), "1: fra");
        assert_eq!(track_label(&track(3, None, Some("Director"), None)), "3: Director");
        assert_eq!(track_label(&track(4, Some(""), Some(""), Some("")), ), "4: Track 4");
    }

    #[test]
    fn subtitle_files_are_recognised_by_extension_in_any_case() {
        assert!(is_subtitle_file(Path::new("movie.SRT")));
        assert!(is_subtitle_file(Path::new("a b/movie.en.ass")));
        assert!(!is_subtitle_file(Path::new("movie.mkv")));
        assert!(!is_subtitle_file(Path::new("srt")));
    }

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
