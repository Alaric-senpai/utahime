//! Play queue, shuffle, and repeat rules.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::Track;

/// What happens when the current track ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Repeat {
    /// Stop after the last track.
    #[default]
    Off,
    /// Wrap to the first track after the last.
    All,
    /// Replay the current track when it ends on its own.
    One,
}

impl Repeat {
    /// The next mode in the off → all → one cycle.
    #[must_use]
    pub fn cycled(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }

    /// A short label for tooltips and menus.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "Repeat off",
            Self::All => "Repeat all",
            Self::One => "Repeat one",
        }
    }
}

/// An ordered play queue with shuffle and repeat.
///
/// The queue owns cloned [`Track`] values so metadata never changes underneath playback.
/// Track identity is the original index in the queue, which is what the UI sends when a row
/// is activated.
#[derive(Debug, Clone)]
pub struct Queue {
    tracks: Vec<Track>,
    /// Play order: each entry is an index into `tracks`.
    order: Vec<usize>,
    /// Position in `order`.
    pos: usize,
    shuffle: bool,
    repeat: Repeat,
    rng: u64,
}

impl Queue {
    /// Creates a queue and starts at `start` (clamped to the last track).
    #[must_use]
    pub fn new(tracks: Vec<Track>, start: usize) -> Self {
        let len = tracks.len();
        Self {
            tracks,
            order: (0..len).collect(),
            pos: start.min(len.saturating_sub(1)),
            shuffle: false,
            repeat: Repeat::Off,
            rng: seed(),
        }
    }

    /// An empty queue.
    #[must_use]
    pub fn empty() -> Self {
        Self::new(Vec::new(), 0)
    }

    /// Replaces the tracks and starts over at `start`.
    pub fn reset(&mut self, tracks: Vec<Track>, start: usize) {
        let len = tracks.len();
        self.tracks = tracks;
        self.order = (0..len).collect();
        self.pos = start.min(len.saturating_sub(1));
        if self.shuffle {
            self.apply_shuffle();
        }
    }

    /// Every track in queue order.
    #[must_use]
    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    /// Number of tracks.
    #[must_use]
    pub fn len(&self) -> usize {
        self.tracks.len()
    }

    /// Whether the queue has no tracks.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tracks.is_empty()
    }

    /// The track that is playing or would play next.
    #[must_use]
    pub fn current(&self) -> Option<&Track> {
        self.order.get(self.pos).and_then(|&i| self.tracks.get(i))
    }

    /// The current track's original index in the queue.
    #[must_use]
    pub fn current_index(&self) -> Option<usize> {
        self.order.get(self.pos).copied()
    }

    /// The play order as original track indices.
    #[must_use]
    pub fn order(&self) -> &[usize] {
        &self.order
    }

    /// Whether shuffle is on.
    #[must_use]
    pub fn shuffle(&self) -> bool {
        self.shuffle
    }

    /// The current repeat mode.
    #[must_use]
    pub fn repeat(&self) -> Repeat {
        self.repeat
    }

    /// Turns shuffle on or off. The current track keeps playing.
    pub fn set_shuffle(&mut self, on: bool) {
        if self.shuffle == on {
            return;
        }
        self.shuffle = on;
        if on {
            self.apply_shuffle();
        } else {
            let current = self.current_index();
            self.order = (0..self.tracks.len()).collect();
            if let Some(index) = current {
                self.pos = index;
            }
        }
    }

    /// Toggles shuffle and returns its new state.
    pub fn toggle_shuffle(&mut self) -> bool {
        self.set_shuffle(!self.shuffle);
        self.shuffle
    }

    /// Advances to the next repeat mode and returns it.
    pub fn cycle_repeat(&mut self) -> Repeat {
        self.repeat = self.repeat.cycled();
        self.repeat
    }

    /// Sets the repeat mode.
    pub fn set_repeat(&mut self, repeat: Repeat) {
        self.repeat = repeat;
    }

    /// Starts the track at its original queue index. Returns the new current track.
    pub fn play_at(&mut self, track_index: usize) -> Option<&Track> {
        if track_index >= self.tracks.len() {
            return None;
        }
        let position = self.order.iter().position(|&i| i == track_index)?;
        self.pos = position;
        self.current()
    }

    /// Moves to the next track. With `auto`, repeat-one replays the current track.
    ///
    /// Returns `None` at the end of a non-repeating queue, without moving.
    pub fn next(&mut self, auto: bool) -> Option<&Track> {
        if self.tracks.is_empty() {
            return None;
        }
        if auto && self.repeat == Repeat::One {
            return self.current();
        }
        if self.pos + 1 < self.order.len() {
            self.pos += 1;
        } else if self.repeat == Repeat::All {
            self.pos = 0;
        } else {
            return None;
        }
        self.current()
    }

    /// The track [`next`](Self::next) would move to, without moving.
    #[must_use]
    pub fn peek_next(&self, auto: bool) -> Option<&Track> {
        if self.tracks.is_empty() {
            return None;
        }
        if auto && self.repeat == Repeat::One {
            return self.current();
        }
        if self.pos + 1 < self.order.len() {
            self.order
                .get(self.pos + 1)
                .and_then(|&i| self.tracks.get(i))
        } else if self.repeat == Repeat::All {
            self.order.first().and_then(|&i| self.tracks.get(i))
        } else {
            None
        }
    }

    /// The tracks that could follow the current one, in order, never repeating a position
    /// more than once.
    ///
    /// The playback engine receives this list so it can keep playing without asking the
    /// interface for a decision, and can skip files that no longer decode.
    #[must_use]
    pub fn upcoming(&self, auto: bool, limit: usize) -> Vec<Track> {
        if self.tracks.is_empty() || self.order.is_empty() || limit == 0 {
            return Vec::new();
        }
        if auto && self.repeat == Repeat::One {
            return self.current().cloned().into_iter().collect();
        }
        let len = self.order.len();
        let mut upcoming = Vec::new();
        let mut step = 1;
        while step <= len && upcoming.len() < limit {
            let index = self.pos + step;
            let wrapped = if index < len {
                index
            } else if self.repeat == Repeat::All {
                index % len
            } else {
                break;
            };
            if let Some(&track_index) = self.order.get(wrapped)
                && let Some(track) = self.tracks.get(track_index)
            {
                upcoming.push(track.clone());
            }
            step += 1;
        }
        upcoming
    }

    /// Moves to the track at `path`, wherever it sits in the play order.
    ///
    /// The playback engine reports the file it actually started, which can differ from the
    /// next position when it skipped files that no longer decode.
    pub fn move_to_path(&mut self, path: &Path) -> Option<&Track> {
        let position = (0..self.order.len()).find(|&step| {
            self.order
                .get(step)
                .and_then(|&index| self.tracks.get(index))
                .is_some_and(|track| track.path == path)
        })?;
        self.pos = position;
        self.current()
    }

    /// Moves to the previous track, wrapping with repeat-all.
    ///
    /// Returns `None` at the start of a non-repeating queue, without moving.
    pub fn prev(&mut self) -> Option<&Track> {
        if self.tracks.is_empty() {
            return None;
        }
        if self.pos > 0 {
            self.pos -= 1;
        } else if self.repeat == Repeat::All {
            self.pos = self.order.len() - 1;
        } else {
            return None;
        }
        self.current()
    }

    /// Puts the current track first and shuffles the rest.
    fn apply_shuffle(&mut self) {
        let current = match self.current_index() {
            Some(index) => index,
            None => return,
        };
        let mut order: Vec<usize> = (0..self.tracks.len()).collect();
        // Move the current track to the front, then shuffle only the tail.
        if let Some(at) = order.iter().position(|&i| i == current) {
            order.swap(0, at);
        }
        shuffle_tail(&mut order[1..], &mut self.rng);
        self.order = order;
        self.pos = 0;
    }
}

impl Default for Queue {
    fn default() -> Self {
        Self::empty()
    }
}

fn shuffle_tail(slice: &mut [usize], rng: &mut u64) {
    for i in (1..slice.len()).rev() {
        let j = (next_rand(rng) % (i as u64 + 1)) as usize;
        slice.swap(i, j);
    }
}

fn next_rand(rng: &mut u64) -> u64 {
    *rng = rng
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    *rng >> 11
}

fn seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9_7F4A_7C15)
        .max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Track, TrackId};

    fn tracks(n: usize) -> Vec<Track> {
        (0..n)
            .map(|i| {
                Track::new(
                    TrackId(i as i64),
                    format!("/music/{i}.flac"),
                    format!("Track {i}"),
                    "Artist",
                    "Album",
                    None,
                    60_000,
                )
            })
            .collect()
    }

    #[test]
    fn next_moves_forward() {
        let mut queue = Queue::new(tracks(3), 0);
        assert_eq!(queue.next(false).map(|t| t.id), Some(TrackId(1)));
        assert_eq!(queue.next(false).map(|t| t.id), Some(TrackId(2)));
    }

    #[test]
    fn end_without_repeat_stays_put() {
        let mut queue = Queue::new(tracks(2), 1);
        assert!(queue.next(false).is_none());
        assert_eq!(queue.current().map(|t| t.id), Some(TrackId(1)));
    }

    #[test]
    fn repeat_all_wraps_both_ways() {
        let mut queue = Queue::new(tracks(3), 2);
        queue.set_repeat(Repeat::All);
        assert_eq!(queue.next(false).map(|t| t.id), Some(TrackId(0)));
        assert_eq!(queue.prev().map(|t| t.id), Some(TrackId(2)));
    }

    #[test]
    fn repeat_one_only_replays_on_auto_advance() {
        let mut queue = Queue::new(tracks(3), 1);
        queue.set_repeat(Repeat::One);
        assert_eq!(queue.next(true).map(|t| t.id), Some(TrackId(1)));
        assert_eq!(queue.next(false).map(|t| t.id), Some(TrackId(2)));
    }

    #[test]
    fn move_to_path_finds_a_track_that_was_skipped_to() {
        let mut queue = Queue::new(tracks(4), 0);
        let found = queue
            .move_to_path(Path::new("/music/2.flac"))
            .map(|track| track.id);
        assert_eq!(found, Some(TrackId(2)));
        assert_eq!(queue.current_index(), Some(2));
        assert!(
            queue
                .move_to_path(Path::new("/music/missing.flac"))
                .is_none()
        );
        assert_eq!(queue.current_index(), Some(2));
    }

    #[test]
    fn upcoming_lists_the_following_tracks_and_respects_repeat() {
        let mut queue = Queue::new(tracks(3), 1);
        let next: Vec<TrackId> = queue.upcoming(true, 10).iter().map(|t| t.id).collect();
        assert_eq!(next, vec![TrackId(2)]);

        queue.set_repeat(Repeat::All);
        let wrapped: Vec<TrackId> = queue.upcoming(true, 10).iter().map(|t| t.id).collect();
        assert_eq!(wrapped, vec![TrackId(2), TrackId(0), TrackId(1)]);

        queue.set_repeat(Repeat::One);
        let one: Vec<TrackId> = queue.upcoming(true, 10).iter().map(|t| t.id).collect();
        assert_eq!(one, vec![TrackId(1)]);
    }

    #[test]
    fn peek_next_matches_what_next_would_return() {
        let mut queue = Queue::new(tracks(3), 0);
        assert_eq!(queue.peek_next(true).map(|t| t.id), Some(TrackId(1)));
        assert_eq!(queue.current().map(|t| t.id), Some(TrackId(0)));

        queue.set_repeat(Repeat::One);
        assert_eq!(queue.peek_next(true).map(|t| t.id), Some(TrackId(0)));
        assert_eq!(queue.next(true).map(|t| t.id), Some(TrackId(0)));

        queue.set_repeat(Repeat::Off);
        queue.play_at(2);
        assert!(queue.peek_next(true).is_none());
    }

    #[test]
    fn prev_at_start_without_repeat_stays_put() {
        let mut queue = Queue::new(tracks(3), 0);
        assert!(queue.prev().is_none());
        assert_eq!(queue.current().map(|t| t.id), Some(TrackId(0)));
    }

    #[test]
    fn shuffle_keeps_current_and_every_track_once() {
        let mut queue = Queue::new(tracks(24), 7);
        queue.set_shuffle(true);
        assert_eq!(queue.current().map(|t| t.id), Some(TrackId(7)));
        let mut order = queue.order().to_vec();
        order.sort_unstable();
        assert_eq!(order, (0..24).collect::<Vec<_>>());
        assert!(queue.shuffle());
    }

    #[test]
    fn disabling_shuffle_restores_identity_order() {
        let mut queue = Queue::new(tracks(12), 4);
        queue.set_shuffle(true);
        queue.set_shuffle(false);
        assert_eq!(queue.current().map(|t| t.id), Some(TrackId(4)));
        assert_eq!(queue.order(), &(0..12).collect::<Vec<_>>());
    }

    #[test]
    fn play_at_selects_by_original_index() {
        let mut queue = Queue::new(tracks(5), 0);
        assert_eq!(queue.play_at(3).map(|t| t.id), Some(TrackId(3)));
        assert_eq!(queue.current_index(), Some(3));
        assert!(queue.play_at(99).is_none());
    }

    #[test]
    fn empty_queue_has_no_current_and_does_not_advance() {
        let mut queue = Queue::empty();
        assert!(queue.current().is_none());
        assert!(queue.next(true).is_none());
        assert!(queue.prev().is_none());
        assert!(queue.is_empty());
    }

    #[test]
    fn repeat_cycles_off_all_one() {
        let mut queue = Queue::empty();
        assert_eq!(queue.cycle_repeat(), Repeat::All);
        assert_eq!(queue.cycle_repeat(), Repeat::One);
        assert_eq!(queue.cycle_repeat(), Repeat::Off);
    }
}
