//! The playlist: an ordered list of files with a current item, next/previous, shuffle and repeat.
//! Pure logic (no UI, no player), so it is unit-tested here. `App` turns its answers into
//! `Player::open` calls.
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// What happens at the end of the list (and at the end of a file).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Repeat {
    /// Stop after the last item.
    Off,
    /// Start again from the first item.
    All,
    /// Play the same item again.
    One,
}

impl Repeat {
    pub fn cycle(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Repeat: off",
            Self::All => "Repeat: all",
            Self::One => "Repeat: one",
        }
    }
}

/// Small xorshift generator: shuffling needs no quality, and this avoids a dependency.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// Fisher-Yates.
    fn shuffle(&mut self, values: &mut [usize]) {
        for i in (1..values.len()).rev() {
            let j = (self.next() % (i as u64 + 1)) as usize;
            values.swap(i, j);
        }
    }
}

pub struct Playlist {
    items: Vec<PathBuf>,
    /// The order items are played in: `0..n` normally, a permutation while shuffling.
    order: Vec<usize>,
    /// Position of the current item within `order`.
    pos: Option<usize>,
    shuffle: bool,
    repeat: Repeat,
    rng: Rng,
}

impl Playlist {
    pub fn new(seed: u64) -> Self {
        Self { items: Vec::new(), order: Vec::new(), pos: None, shuffle: false, repeat: Repeat::Off, rng: Rng::new(seed) }
    }

    pub fn items(&self) -> &[PathBuf] {
        &self.items
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    pub fn repeat(&self) -> Repeat {
        self.repeat
    }

    /// Index (into `items`) of the current item.
    pub fn current_index(&self) -> Option<usize> {
        self.pos.and_then(|p| self.order.get(p).copied())
    }

    pub fn current(&self) -> Option<&Path> {
        self.current_index().and_then(|i| self.items.get(i)).map(PathBuf::as_path)
    }

    /// Rebuilds `order` after the list changed, keeping `current` (an index into `items`).
    fn rebuild(&mut self, current: Option<usize>) {
        let n = self.items.len();
        if self.shuffle {
            let mut rest: Vec<usize> = (0..n).filter(|&i| Some(i) != current).collect();
            self.rng.shuffle(&mut rest);
            self.order = current.into_iter().chain(rest).collect();
            self.pos = current.map(|_| 0);
        } else {
            self.order = (0..n).collect();
            self.pos = current;
        }
    }

    /// Appends files. Returns the index of the first one added.
    pub fn add(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> Option<usize> {
        let first = self.items.len();
        self.items.extend(paths);
        let current = self.current_index();
        self.rebuild(current);
        (self.items.len() > first).then_some(first)
    }

    /// Replaces the whole list. The first item becomes current.
    pub fn replace(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        self.items = paths.into_iter().collect();
        let current = (!self.items.is_empty()).then_some(0);
        self.rebuild(current);
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.rebuild(None);
    }

    /// Removes an item. If it was the current one, nothing is current afterwards (what is playing
    /// keeps playing; "next" then starts from the top of the order).
    pub fn remove(&mut self, index: usize) {
        if index >= self.items.len() {
            return;
        }
        let current = match self.current_index() {
            Some(c) if c == index => None,
            Some(c) if c > index => Some(c - 1),
            other => other,
        };
        self.items.remove(index);
        self.rebuild(current);
    }

    /// Moves the item at `from` so that it ends up at index `to`.
    pub fn move_item(&mut self, from: usize, to: usize) {
        let n = self.items.len();
        if from >= n || to >= n || from == to {
            return;
        }
        let current = self.current_index().map(|c| {
            if c == from {
                to
            } else {
                let c = if c > from { c - 1 } else { c };
                if c >= to { c + 1 } else { c }
            }
        });
        let item = self.items.remove(from);
        self.items.insert(to, item);
        self.rebuild(current);
    }

    /// Makes `index` the current item and returns its path.
    pub fn select(&mut self, index: usize) -> Option<PathBuf> {
        if index >= self.items.len() {
            return None;
        }
        self.pos = self.order.iter().position(|&i| i == index);
        self.current().map(Path::to_path_buf)
    }

    /// The user pressed "next". At the end: wraps with `Repeat::All`, otherwise `None`.
    pub fn next(&mut self) -> Option<PathBuf> {
        let n = self.items.len();
        if n == 0 {
            return None;
        }
        match self.pos {
            None => self.pos = Some(0),
            Some(p) if p + 1 < n => self.pos = Some(p + 1),
            Some(_) if self.repeat == Repeat::All => {
                let last = self.current_index();
                if self.shuffle {
                    self.rebuild(None);
                    // Do not start the new round with the item that just played.
                    if n > 1 && self.order.first().copied() == last {
                        self.order.swap(0, 1);
                    }
                }
                self.pos = Some(0);
            }
            Some(_) => return None,
        }
        self.current().map(Path::to_path_buf)
    }

    /// The user pressed "previous". At the start it restarts the current item (wrapping to the
    /// last one with `Repeat::All`).
    pub fn prev(&mut self) -> Option<PathBuf> {
        let n = self.items.len();
        if n == 0 {
            return None;
        }
        match self.pos {
            Some(p) if p > 0 => self.pos = Some(p - 1),
            Some(_) if self.repeat == Repeat::All => self.pos = Some(n - 1),
            Some(_) => {}
            None => self.pos = Some(n - 1),
        }
        self.current().map(Path::to_path_buf)
    }

    /// The current file ended by itself: what plays next (`None` = stop).
    pub fn on_end_of_file(&mut self) -> Option<PathBuf> {
        if self.repeat == Repeat::One {
            return self.current().map(Path::to_path_buf);
        }
        self.next()
    }

    pub fn set_shuffle(&mut self, on: bool) {
        if self.shuffle != on {
            self.shuffle = on;
            let current = self.current_index();
            self.rebuild(current);
        }
    }

    pub fn set_repeat(&mut self, repeat: Repeat) {
        self.repeat = repeat;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    fn list(names: &[&str]) -> Playlist {
        let mut p = Playlist::new(7);
        p.replace(files(names));
        p
    }

    fn name(p: Option<PathBuf>) -> Option<String> {
        p.map(|p| p.to_string_lossy().into_owned())
    }

    #[test]
    fn replace_makes_the_first_item_current() {
        let p = list(&["a", "b", "c"]);
        assert_eq!(p.current_index(), Some(0));
        assert_eq!(p.current(), Some(Path::new("a")));
    }

    #[test]
    fn next_walks_the_list_and_stops_at_the_end() {
        let mut p = list(&["a", "b"]);
        assert_eq!(name(p.next()), Some("b".into()));
        assert_eq!(p.next(), None);
        assert_eq!(p.current(), Some(Path::new("b")), "stays on the last item");
    }

    #[test]
    fn repeat_all_wraps_around() {
        let mut p = list(&["a", "b"]);
        p.set_repeat(Repeat::All);
        p.next();
        assert_eq!(name(p.next()), Some("a".into()));
    }

    #[test]
    fn repeat_one_replays_the_current_item_at_the_end_of_a_file() {
        let mut p = list(&["a", "b"]);
        p.set_repeat(Repeat::One);
        assert_eq!(name(p.on_end_of_file()), Some("a".into()));
        assert_eq!(name(p.on_end_of_file()), Some("a".into()));
    }

    #[test]
    fn end_of_file_moves_on_and_finally_stops() {
        let mut p = list(&["a", "b"]);
        assert_eq!(name(p.on_end_of_file()), Some("b".into()));
        assert_eq!(p.on_end_of_file(), None);
    }

    #[test]
    fn prev_goes_back_and_restarts_at_the_start() {
        let mut p = list(&["a", "b", "c"]);
        p.next();
        p.next();
        assert_eq!(name(p.prev()), Some("b".into()));
        p.prev();
        assert_eq!(name(p.prev()), Some("a".into()), "at the start it restarts the first item");
    }

    #[test]
    fn prev_wraps_to_the_last_item_with_repeat_all() {
        let mut p = list(&["a", "b", "c"]);
        p.set_repeat(Repeat::All);
        assert_eq!(name(p.prev()), Some("c".into()));
    }

    #[test]
    fn shuffle_plays_every_item_once_before_the_round_ends() {
        let mut p = list(&["a", "b", "c", "d", "e", "f"]);
        p.set_shuffle(true);
        let mut seen = vec![p.current_index().unwrap_or(99)];
        while let Some(path) = p.next() {
            seen.push(p.items().iter().position(|i| *i == path).unwrap_or(99));
        }
        seen.sort_unstable();
        assert_eq!(seen, vec![0, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn turning_shuffle_on_or_off_keeps_the_current_item() {
        let mut p = list(&["a", "b", "c", "d"]);
        p.select(2);
        p.set_shuffle(true);
        assert_eq!(p.current(), Some(Path::new("c")));
        p.set_shuffle(false);
        assert_eq!(p.current(), Some(Path::new("c")));
        assert_eq!(name(p.next()), Some("d".into()), "back in list order");
    }

    #[test]
    fn a_shuffled_round_does_not_start_with_the_item_that_just_played() {
        let mut p = list(&["a", "b"]);
        p.set_shuffle(true);
        p.set_repeat(Repeat::All);
        for _ in 0..20 {
            let last = p.next(); // the second (last) item of this round
            let again = p.next(); // wraps into a new round
            assert!(last.is_some());
            assert_ne!(again, last, "a new round must not start with the item that just played");
        }
    }

    #[test]
    fn removing_an_item_before_the_current_one_keeps_the_current_item() {
        let mut p = list(&["a", "b", "c"]);
        p.select(2);
        p.remove(0);
        assert_eq!(p.current(), Some(Path::new("c")));
    }

    #[test]
    fn removing_the_current_item_leaves_nothing_current() {
        let mut p = list(&["a", "b", "c"]);
        p.select(1);
        p.remove(1);
        assert_eq!(p.current(), None);
        assert_eq!(name(p.next()), Some("a".into()));
    }

    #[test]
    fn moving_items_keeps_the_current_item() {
        let mut p = list(&["a", "b", "c", "d"]);
        p.select(1); // b
        p.move_item(3, 0); // d to the front
        assert_eq!(p.current(), Some(Path::new("b")));
        p.move_item(2, 3); // b (now at index 2) to the end
        assert_eq!(p.current(), Some(Path::new("b")));
        assert_eq!(p.items(), files(&["d", "a", "c", "b"]).as_slice());
    }

    #[test]
    fn add_keeps_the_current_item_and_reports_the_first_new_index() {
        let mut p = list(&["a"]);
        assert_eq!(p.add(files(&["b", "c"])), Some(1));
        assert_eq!(p.current(), Some(Path::new("a")));
        assert_eq!(p.add(Vec::new()), None);
    }

    #[test]
    fn an_empty_playlist_never_panics() {
        let mut p = Playlist::new(1);
        assert_eq!((p.next(), p.prev(), p.on_end_of_file()), (None, None, None));
        p.remove(3);
        p.move_item(1, 2);
        assert_eq!(p.select(0), None);
        p.set_shuffle(true);
        p.clear();
        assert!(p.is_empty());
    }
}
