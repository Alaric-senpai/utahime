//! Cover thumbnails loaded off the UI thread.
//!
//! Decoding a cover reads the file and an embedded picture, which must not happen on the UI
//! thread. A [`CoverLoader`] owns one worker thread and a small bounded cache of finished
//! bitmaps.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use cpui::Bitmap;
use utahime_library::load_cover_thumbnail;

/// Covers kept in memory. Enough for the current album and the ones just played.
const CACHE_LIMIT: usize = 24;
/// Longest side of a decoded thumbnail, in pixels.
const THUMBNAIL_SIZE: u32 = 128;

/// Loads covers on a worker thread and hands the UI finished bitmaps.
pub struct CoverLoader {
    requests: Sender<PathBuf>,
    results: Receiver<(PathBuf, Option<Bitmap>)>,
    cache: HashMap<PathBuf, Option<Bitmap>>,
    order: VecDeque<PathBuf>,
    pending: HashSet<PathBuf>,
    join: Option<JoinHandle<()>>,
}

impl CoverLoader {
    /// Starts the cover worker.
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
            .name("utahime-covers".to_owned())
            .spawn(move || {
                for path in request_rx {
                    let bitmap = load_cover_thumbnail(&path, THUMBNAIL_SIZE)
                        .and_then(|cover| Bitmap::from_rgba(cover.width, cover.height, cover.rgba));
                    if result_tx.send((path, bitmap)).is_err() {
                        break;
                    }
                }
            })
            .expect("failed to spawn the cover thread");
        Self {
            requests,
            results,
            cache: HashMap::new(),
            order: VecDeque::new(),
            pending: HashSet::new(),
            join: Some(join),
        }
    }

    /// Asks for the cover of `path` unless it is cached or already loading.
    pub fn request(&mut self, path: &Path) {
        if self.cache.contains_key(path) || self.pending.contains(path) {
            return;
        }
        if self.requests.send(path.to_path_buf()).is_ok() {
            self.pending.insert(path.to_path_buf());
        }
    }

    /// Stores every finished cover that is ready, without blocking.
    pub fn poll(&mut self) {
        while let Ok((path, bitmap)) = self.results.try_recv() {
            self.pending.remove(&path);
            if self.order.len() >= CACHE_LIMIT
                && let Some(oldest) = self.order.pop_front()
            {
                self.cache.remove(&oldest);
            }
            self.order.push_back(path.clone());
            self.cache.insert(path, bitmap);
        }
    }

    /// The cover for `path`, or `None` while it loads or when the track has no art.
    #[must_use]
    pub fn get(&self, path: &Path) -> Option<&Bitmap> {
        self.cache.get(path).and_then(Option::as_ref)
    }
}

impl Drop for CoverLoader {
    fn drop(&mut self) {
        // Dropping the sender ends the worker's loop, then the join waits for it.
        let (dead, _) = mpsc::channel();
        let _ = std::mem::replace(&mut self.requests, dead);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
