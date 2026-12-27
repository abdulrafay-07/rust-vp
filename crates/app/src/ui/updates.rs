//! The state behind the Updates page and its strip. The request itself is in `update.rs`.
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::settings::Settings;
use crate::update;

#[derive(Default)]
pub struct Updates {
    /// The check that is running.
    rx: Option<Receiver<Option<String>>>,
    /// "Check now" was pressed: say what came of it, also when that is nothing new or a failure.
    asked: bool,
    /// What the strip says.
    message: Option<String>,
    /// The newer version the strip offers.
    newer: Option<String>,
}

/// What the strip above the picture shows.
pub struct Note<'a> {
    /// The news, in the heavier weight ("Version 0.3.0 is out."); empty when there is none.
    pub strong: String,
    pub text: &'a str,
    /// A newer version can be looked at.
    pub offer: bool,
}

impl Updates {
    /// At start and when the setting is switched on: shows a newer version already known and, if
    /// a day has passed, looks again. Returns whether `settings` changed.
    pub fn automatic(&mut self, ctx: &egui::Context, settings: &mut Settings) -> bool {
        if !settings.update_check {
            return false;
        }
        if update::is_newer(&settings.update_latest) {
            self.offer(settings.update_latest.clone());
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        if !update::is_due(settings.update_checked, now) {
            return false;
        }
        // Noted before asking, so that a failure also waits until tomorrow.
        settings.update_checked = now;
        self.start(ctx);
        true
    }

    pub fn check_now(&mut self, ctx: &egui::Context) {
        self.asked = true;
        self.newer = None;
        self.message = Some("Checking for a new version\u{2026}".to_owned());
        self.start(ctx);
    }

    fn start(&mut self, ctx: &egui::Context) {
        if self.rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(update::latest());
            ctx.request_repaint();
        });
        self.rx = Some(rx);
    }

    fn offer(&mut self, tag: String) {
        self.message = Some(format!("You have {}.", update::CURRENT));
        self.newer = Some(tag);
    }

    /// Picks up the answer, if it has come. Returns whether `settings` changed.
    pub fn poll(&mut self, settings: &mut Settings) -> bool {
        let Some(rx) = &self.rx else { return false };
        let answer = match rx.try_recv() {
            Ok(answer) => answer,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => None,
        };
        self.rx = None;
        let asked = std::mem::take(&mut self.asked);
        match answer {
            Some(tag) => {
                let changed = settings.update_latest != tag;
                settings.update_latest.clone_from(&tag);
                if update::is_newer(&tag) {
                    self.offer(tag);
                } else if asked {
                    self.message = Some(format!("You have the newest version ({}).", update::CURRENT));
                }
                changed
            }
            None => {
                // Only the button reports a failure; the automatic check stays quiet.
                if asked {
                    self.message = Some("Could not check for a new version. Is the internet connection working?".to_owned());
                }
                false
            }
        }
    }

    pub fn open_page(&mut self) {
        if let Some(tag) = &self.newer
            && let Err(error) = update::open_release_page(tag)
        {
            self.message = Some(format!("Could not open the browser ({error})."));
        }
    }

    pub fn dismiss(&mut self) {
        self.message = None;
        self.newer = None;
    }

    /// What the strip above the picture says (nothing when there is nothing to say).
    pub fn note(&self) -> Option<Note<'_>> {
        let text = self.message.as_deref()?;
        let strong = self.newer.as_deref().map(|tag| format!("Version {} is out.", tag.trim_start_matches('v'))).unwrap_or_default();
        Some(Note { strong, text, offer: self.newer.is_some() })
    }
}
