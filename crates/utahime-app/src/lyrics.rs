//! Sidecar lyrics loaded off the UI thread.
//!
//! Reading a lyric file is small but still file I/O, so it runs on a worker thread. Only the
//! current track keeps its parsed lyrics; switching tracks replaces them.

use std::collections::{HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use utahime_lyrics::{Lyrics, load_sidecar};

/// Lyric files kept after they load: the current track and the ones around it, so stepping
/// back and forth never reloads and never blanks the panel.
const CACHE_LIMIT: usize = 32;

/// Loads sidecar lyrics on a worker thread.
pub struct LyricsLoader {
    requests: Sender<PathBuf>,
    results: Receiver<(PathBuf, Option<Lyrics>)>,
    cache: HashMap<PathBuf, Option<Lyrics>>,
    pending: HashSet<PathBuf>,
    current: Option<PathBuf>,
    join: Option<JoinHandle<()>>,
}

impl LyricsLoader {
    /// Starts the lyrics worker.
    ///
    /// # Panics
    ///
    /// Panics only when the operating system refuses to create a thread, which the application
    /// cannot continue without.
    #[must_use]
    pub fn new() -> Self {
        let (requests, request_rx) = mpsc::channel::<PathBuf>();
        let (result_tx, results) = mpsc::channel();
        let join = thread::Builder::new()
            .name("utahime-lyrics".to_owned())
            .spawn(move || {
                for path in request_rx {
                    // Never let one malformed lyric file take the worker down; treat it as missing.
                    let lyrics = catch_unwind(AssertUnwindSafe(|| load_sidecar(&path)))
                        .ok()
                        .flatten();
                    if result_tx.send((path, lyrics)).is_err() {
                        break;
                    }
                }
            })
            .expect("failed to spawn the lyrics thread");
        Self {
            requests,
            results,
            cache: HashMap::new(),
            pending: HashSet::new(),
            current: None,
            join: Some(join),
        }
    }

    /// Shows the lyrics for `path`, loading them when needed.
    pub fn show(&mut self, path: &Path) {
        let path = path.to_path_buf();
        self.current = Some(path.clone());
        if self.cache.contains_key(&path) || self.pending.contains(&path) {
            return;
        }
        // Make room without dropping the track that is playing right now.
        while self.cache.len() >= CACHE_LIMIT {
            let evict = self
                .cache
                .keys()
                .find(|candidate| **candidate != path)
                .cloned();
            let Some(evict) = evict else {
                break;
            };
            self.cache.remove(&evict);
        }
        self.pending.insert(path.clone());
        if self.requests.send(path.clone()).is_err() {
            // The worker has stopped; fail closed instead of showing "Loading…" forever.
            self.pending.remove(&path);
            self.cache.insert(path, None);
        }
    }

    /// Forgets the current track while an old result may still be in flight.
    pub fn clear(&mut self) {
        self.current = None;
    }

    /// Stores every finished lyric file that is ready, without blocking.
    pub fn poll(&mut self) {
        while let Ok((path, lyrics)) = self.results.try_recv() {
            self.pending.remove(&path);
            self.cache.insert(path, lyrics);
        }
    }

    /// The lyrics for the current track, once loaded.
    #[must_use]
    pub fn current(&self) -> Option<&Lyrics> {
        let path = self.current.as_ref()?;
        self.cache.get(path)?.as_ref()
    }

    /// Whether the current track has a lyric file that is still loading.
    #[must_use]
    pub fn loading(&self) -> bool {
        let Some(path) = self.current.as_ref() else {
            return false;
        };
        self.pending.contains(path)
    }
}

impl Drop for LyricsLoader {
    fn drop(&mut self) {
        let (dead, _) = mpsc::channel();
        let _ = std::mem::replace(&mut self.requests, dead);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
