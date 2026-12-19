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
    fn shuffle<T>(&mut self, values: &mut [T]) {
        for i in (1..values.len()).rev() {
            let j = (self.next() % (i as u64 + 1)) as usize;
            values.swap(i, j);
        }
    }
}

/// Entries are tracked by an id that never changes, so adding, removing and moving entries cannot
/// confuse the play order (which is a list of ids).
pub struct Playlist {
    items: Vec<PathBuf>,
    /// `ids[i]` identifies `items[i]`.
    ids: Vec<u64>,
    next_id: u64,
    /// The order entries are played in, by id: list order normally, a permutation while shuffling.
    /// While shuffling, everything up to the current position has been played and stays put;
    /// only the part after it is ever reshuffled.
    order: Vec<u64>,
    /// Position of the current entry within `order`.
    pos: Option<usize>,
    /// The current entry was removed: where in `order` the entry that followed it now sits.
    after_removed: Option<usize>,
    shuffle: bool,
    repeat: Repeat,
    rng: Rng,
}

impl Playlist {
    pub fn new(seed: u64) -> Self {
        Self {
            items: Vec::new(),
            ids: Vec::new(),
            next_id: 0,
            order: Vec::new(),
            pos: None,
            after_removed: None,
            shuffle: false,
            repeat: Repeat::Off,
            rng: Rng::new(seed),
        }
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

    fn current_id(&self) -> Option<u64> {
        self.pos.and_then(|p| self.order.get(p).copied())
    }

    fn index_of(&self, id: u64) -> Option<usize> {
        self.ids.iter().position(|&x| x == id)
    }

    /// Index (into `items`) of the current entry.
    pub fn current_index(&self) -> Option<usize> {
        self.current_id().and_then(|id| self.index_of(id))
    }

    pub fn current(&self) -> Option<&Path> {
        self.current_index().and_then(|i| self.items.get(i)).map(PathBuf::as_path)
    }

    fn new_ids(&mut self, count: usize) -> Vec<u64> {
        let first = self.next_id;
        self.next_id += count as u64;
        (first..self.next_id).collect()
    }

    /// Plays in list order, keeping `current`.
    fn order_by_list(&mut self, current: Option<u64>) {
        self.order = self.ids.clone();
        self.pos = current.and_then(|id| self.order.iter().position(|&x| x == id));
    }

    /// A completely new random order. `first` (if given) is played first.
    fn order_shuffled(&mut self, first: Option<u64>) {
        let mut rest: Vec<u64> = self.ids.iter().copied().filter(|&id| Some(id) != first).collect();
        self.rng.shuffle(&mut rest);
        self.order = first.into_iter().chain(rest).collect();
        self.pos = first.map(|_| 0);
    }

    /// Where the part of the play order that has not been played yet begins: after the current
    /// entry, or (the current one was removed) where its follower now sits.
    fn boundary(&self) -> usize {
        self.pos.map(|current| current + 1).or(self.after_removed).unwrap_or(0).min(self.order.len())
    }

    /// Appends files. Returns the index of the first one added.
    pub fn add(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> Option<usize> {
        let first = self.items.len();
        let paths: Vec<PathBuf> = paths.into_iter().collect();
        let fresh = self.new_ids(paths.len());
        let current = self.current_id();
        self.items.extend(paths);
        self.ids.extend(&fresh);
        if self.shuffle {
            // Already played entries stay played: the new ones are mixed into what is still to come.
            let tail_start = self.boundary();
            self.order.extend(&fresh);
            self.rng.shuffle(&mut self.order[tail_start..]);
        } else {
            self.order_by_list(current);
        }
        (self.items.len() > first).then_some(first)
    }

    /// Replaces the whole list. The first item becomes current.
    pub fn replace(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        self.items = paths.into_iter().collect();
        self.ids = self.new_ids(self.items.len());
        self.after_removed = None;
        let first = self.ids.first().copied();
        if self.shuffle {
            self.order_shuffled(first);
        } else {
            self.order_by_list(first);
        }
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.ids.clear();
        self.order.clear();
        self.pos = None;
        self.after_removed = None;
    }

    /// Removes an entry. If it was the current one, nothing is current afterwards (what is playing
    /// keeps playing), but "next" and the end of the file go on with the entry that followed it.
    pub fn remove(&mut self, index: usize) {
        if index >= self.items.len() {
            return;
        }
        let id = self.ids.remove(index);
        self.items.remove(index);
        let Some(slot) = self.order.iter().position(|&x| x == id) else { return };
        self.order.remove(slot);
        match self.pos {
            Some(current) if slot == current => {
                self.pos = None;
                self.after_removed = Some(current);
            }
            Some(current) if slot < current => self.pos = Some(current - 1),
            _ => {}
        }
        if let Some(waiting) = self.after_removed.as_mut()
            && slot < *waiting
        {
            *waiting -= 1;
        }
    }

    /// Moves the entry at `from` so that it ends up at index `to`.
    pub fn move_item(&mut self, from: usize, to: usize) {
        let n = self.items.len();
        if from >= n || to >= n || from == to {
            return;
        }
        let item = self.items.remove(from);
        let id = self.ids.remove(from);
        self.items.insert(to, item);
        self.ids.insert(to, id);
        if !self.shuffle {
            let current = self.current_id();
            let follower = self.after_removed.and_then(|slot| self.order.get(slot).copied());
            self.order_by_list(current);
            self.after_removed = follower.and_then(|id| self.order.iter().position(|&x| x == id));
        }
    }

    /// Makes `index` the current entry and returns its path.
    pub fn select(&mut self, index: usize) -> Option<PathBuf> {
        let id = *self.ids.get(index)?;
        let slot = self.order.iter().position(|&x| x == id)?;
        let boundary = self.boundary();
        self.after_removed = None;
        if self.shuffle && slot >= boundary {
            // Not played yet: play it now, and the rest of the round carries on after it.
            self.order.remove(slot);
            self.order.insert(boundary, id);
            self.pos = Some(boundary);
        } else {
            self.pos = Some(slot);
        }
        self.current().map(Path::to_path_buf)
    }

    /// The user pressed "next". At the end: wraps with `Repeat::All`, otherwise `None`.
    pub fn next(&mut self) -> Option<PathBuf> {
        let n = self.order.len();
        if n == 0 {
            return None;
        }
        let target = match self.pos {
            Some(current) => current + 1,
            None => self.after_removed.unwrap_or(0),
        };
        if target < n {
            self.pos = Some(target);
        } else if self.repeat == Repeat::All {
            let last = self.current_id();
            if self.shuffle {
                self.order_shuffled(None);
                // Do not start the new round with the entry that just played.
                if n > 1 && self.order.first().copied() == last {
                    self.order.swap(0, 1);
                }
            } else {
                self.order = self.ids.clone();
            }
            self.pos = Some(0);
        } else {
            return None;
        }
        self.after_removed = None;
        self.current().map(Path::to_path_buf)
    }

    /// The user pressed "previous". While shuffling it walks back through what was really played.
    /// At the start it restarts the current entry (wrapping to the last one with `Repeat::All`).
    pub fn prev(&mut self) -> Option<PathBuf> {
        let n = self.order.len();
        if n == 0 {
            return None;
        }
        match (self.pos, self.after_removed) {
            (Some(current), _) if current > 0 => self.pos = Some(current - 1),
            (Some(_), _) if self.repeat == Repeat::All => self.pos = Some(n - 1),
            (Some(_), _) => {}
            // The current entry was removed: back to the one before its place.
            (None, Some(slot)) if slot > 0 => self.pos = Some((slot - 1).min(n - 1)),
            (None, Some(_)) if self.repeat == Repeat::All => self.pos = Some(n - 1),
            (None, Some(_)) => self.pos = Some(0),
            (None, None) => self.pos = Some(n - 1),
        }
        self.after_removed = None;
        self.current().map(Path::to_path_buf)
    }

    /// The current file ended by itself: what plays next (`None` = stop).
    pub fn on_end_of_file(&mut self) -> Option<PathBuf> {
        if self.repeat == Repeat::One
            && let Some(path) = self.current()
        {
            return Some(path.to_path_buf());
        }
        self.next()
    }

    pub fn set_shuffle(&mut self, on: bool) {
        if self.shuffle == on {
            return;
        }
        self.shuffle = on;
        // A new order: the "where the removed entry's follower is" marker is meaningless now.
        self.after_removed = None;
        let current = self.current_id();
        if on {
            self.order_shuffled(current);
        } else {
            self.order_by_list(current);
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
        assert_eq!(name(p.next()), Some("c".into()), "carries on with the entry that followed");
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

    #[test]
    fn removing_the_current_entry_then_next_goes_to_the_one_that_followed() {
        let mut p = list(&["a", "b", "c", "d"]);
        p.select(1);
        p.remove(1);
        assert_eq!(p.current(), None);
        assert_eq!(name(p.next()), Some("c".into()), "not back to the top of the list");
        assert_eq!(name(p.next()), Some("d".into()));
    }

    #[test]
    fn removing_the_current_last_entry_ends_the_list_or_wraps_with_repeat_all() {
        let mut p = list(&["a", "b"]);
        p.select(1);
        p.remove(1);
        assert_eq!(p.next(), None);
        let mut p = list(&["a", "b"]);
        p.set_repeat(Repeat::All);
        p.select(1);
        p.remove(1);
        assert_eq!(name(p.next()), Some("a".into()));
    }

    #[test]
    fn repeat_one_after_removing_the_current_entry_moves_on_instead_of_stopping() {
        let mut p = list(&["a", "b", "c"]);
        p.set_repeat(Repeat::One);
        p.select(1);
        p.remove(1);
        assert_eq!(name(p.on_end_of_file()), Some("c".into()));
        assert_eq!(name(p.on_end_of_file()), Some("c".into()), "and repeat-one works on the new one");
    }

    #[test]
    fn removing_an_entry_before_the_waiting_slot_keeps_the_follower() {
        let mut p = list(&["a", "b", "c", "d"]);
        p.select(2);
        p.remove(2); // follower is d
        p.remove(0); // a goes: d must still follow
        assert_eq!(name(p.next()), Some("d".into()));
    }

    #[test]
    fn adding_files_mid_round_does_not_make_played_entries_playable_again() {
        let mut p = list(&["a", "b", "c", "d"]);
        p.set_shuffle(true);
        let mut played = vec![p.current().map(Path::to_path_buf)];
        played.push(p.next());
        played.push(p.next());
        p.add(files(&["e", "f"]));
        while let Some(path) = p.next() {
            played.push(Some(path));
        }
        let mut names: Vec<String> = played.into_iter().flatten().map(|f| f.to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["a", "b", "c", "d", "e", "f"], "each entry exactly once in the round");
    }

    #[test]
    fn previous_while_shuffling_walks_back_through_what_was_really_played() {
        let mut p = list(&["a", "b", "c", "d", "e"]);
        p.set_shuffle(true);
        let first = name(p.current().map(Path::to_path_buf));
        let second = name(p.next());
        let third = name(p.next());
        assert_eq!(name(p.prev()), second);
        assert_eq!(name(p.prev()), first);
        assert_eq!(name(p.next()), second, "and forward again along the same order");
        assert!(third.is_some());
    }

    #[test]
    fn choosing_an_unplayed_entry_while_shuffling_plays_it_and_the_round_carries_on() {
        let mut p = list(&["a", "b", "c", "d"]);
        p.set_shuffle(true);
        p.select(3);
        assert_eq!(p.current(), Some(Path::new("d")));
        let mut seen = vec!["d".to_owned()];
        while let Some(path) = p.next() {
            seen.push(path.to_string_lossy().into_owned());
        }
        seen.sort();
        // `a` was the current entry when shuffling began, so it already counts as played.
        assert_eq!(seen, ["b", "c", "d"], "nothing skipped, nothing repeated");
    }

    #[test]
    fn the_same_file_twice_is_two_entries() {
        let mut p = list(&["a", "a", "b"]);
        p.select(1);
        p.remove(0);
        assert_eq!(p.current_index(), Some(0), "the second `a` is still current");
        assert_eq!(p.items(), files(&["a", "b"]).as_slice());
    }

    #[test]
    fn a_single_entry_with_repeat_all_replays_itself_even_when_shuffled() {
        let mut p = list(&["a"]);
        p.set_repeat(Repeat::All);
        p.set_shuffle(true);
        assert_eq!(name(p.next()), Some("a".into()));
        assert_eq!(name(p.on_end_of_file()), Some("a".into()));
    }

    #[test]
    fn clearing_while_playing_leaves_an_empty_playlist_that_still_works() {
        let mut p = list(&["a", "b"]);
        p.clear();
        assert!(p.is_empty());
        assert_eq!(p.current(), None);
        assert_eq!((p.next(), p.prev()), (None, None));
        assert_eq!(p.add(files(&["x"])), Some(0));
        assert_eq!(name(p.next()), Some("x".into()));
    }

    #[test]
    fn moving_entries_while_shuffling_keeps_the_current_entry_and_the_order() {
        let mut p = list(&["a", "b", "c", "d"]);
        p.set_shuffle(true);
        p.next();
        let current = p.current().map(Path::to_path_buf);
        p.move_item(0, 3);
        p.move_item(2, 1);
        assert_eq!(p.current().map(Path::to_path_buf), current);
    }

    #[test]
    fn after_removing_the_current_entry_while_shuffling_a_pick_does_not_replay_played_entries() {
        let mut p = list(&["a", "b", "c", "d", "e"]);
        p.set_shuffle(true);
        p.next();
        p.next();
        let played: Vec<String> = (0..3).filter_map(|_| p.prev()).map(|f| f.to_string_lossy().into_owned()).collect();
        assert_eq!(played.len(), 3);
        // Go forward again to the third entry, then remove it while it is "playing".
        p.next();
        p.next();
        let current = p.current_index().expect("something is current");
        p.remove(current);
        // Pick something that has not played yet (whatever is left in the tail).
        let unplayed = (0..p.items().len()).find(|&i| !played.contains(&p.items()[i].to_string_lossy().into_owned()));
        if let Some(i) = unplayed {
            p.select(i);
        }
        let mut seen = std::collections::HashSet::new();
        seen.extend(played.iter().cloned());
        while let Some(path) = p.next() {
            assert!(seen.insert(path.to_string_lossy().into_owned()), "{path:?} played twice in one round");
        }
    }

    #[test]
    fn adding_after_removing_the_current_entry_keeps_played_entries_played() {
        let mut p = list(&["a", "b", "c", "d"]);
        p.set_shuffle(true);
        let first = name(p.current().map(Path::to_path_buf)).expect("current");
        p.next();
        let current = p.current_index().expect("current");
        p.remove(current);
        p.add(files(&["x", "y"]));
        let mut seen = vec![first.clone()];
        while let Some(path) = p.next() {
            seen.push(path.to_string_lossy().into_owned());
        }
        assert_eq!(seen.iter().filter(|n| **n == first).count(), 1, "the entry played first is not replayed");
        assert!(seen.contains(&"x".to_owned()) && seen.contains(&"y".to_owned()));
    }

    #[test]
    fn moving_entries_after_removing_the_current_one_keeps_the_follower() {
        let mut p = list(&["a", "b", "c", "d"]);
        p.select(1);
        p.remove(1); // c follows
        p.move_item(2, 0); // d to the front: [d, a, c]
        assert_eq!(name(p.next()), Some("c".into()));
    }

    #[test]
    fn previous_after_removing_the_current_entry_goes_to_the_one_before_its_place() {
        let mut p = list(&["a", "b", "c", "d"]);
        p.select(2);
        p.remove(2); // [a, b, d], d follows
        assert_eq!(name(p.prev()), Some("b".into()));
        let mut p = list(&["a", "b"]);
        p.select(0);
        p.remove(0); // [b]
        assert_eq!(name(p.prev()), Some("b".into()), "nothing before it: the first entry");
    }

    #[test]
    fn toggling_shuffle_after_removing_the_current_entry_starts_cleanly() {
        let mut p = list(&["a", "b", "c"]);
        p.select(0);
        p.remove(0);
        p.set_shuffle(true);
        assert!(p.next().is_some());
        p.set_shuffle(false);
        assert!(p.next().is_some());
    }

    #[test]
    fn removing_the_waiting_follower_itself_moves_the_wait_on() {
        let mut p = list(&["a", "b", "c", "d"]);
        p.select(1);
        p.remove(1); // [a, c, d], c follows
        p.remove(1); // c itself goes: d follows now
        assert_eq!(name(p.next()), Some("d".into()));
    }

    #[test]
    fn removing_from_an_empty_or_out_of_range_position_is_harmless() {
        let mut p = Playlist::new(3);
        p.remove(0);
        let mut p = list(&["a"]);
        p.remove(5);
        assert_eq!(p.items().len(), 1);
    }

    #[test]
    fn the_shuffle_history_is_exactly_what_was_played() {
        let mut p = list(&["a", "b", "c", "d", "e"]);
        p.set_shuffle(true);
        let first = name(p.current().map(Path::to_path_buf));
        let second = name(p.next());
        let third = name(p.next());
        assert_eq!(name(p.prev()), second);
        assert_eq!(name(p.prev()), first);
        assert_eq!(name(p.next()), second);
        assert_eq!(name(p.next()), third);
    }
}
