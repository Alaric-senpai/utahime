//! Cover thumbnails loaded off the UI thread.
//!
//! Decoding a cover reads the file and an embedded picture, which must not happen on the UI
//! thread. A [`CoverLoader`] owns one worker thread and a small bounded cache of finished
//! bitmaps. The worker also extracts a palette from each cover so the window can be tinted
//! without decoding the image a second time.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use cpui::Bitmap;
use utahime_library::load_cover_thumbnail;
use utahime_library::theme::Palette;

/// Covers kept in memory. Enough for the current album and the ones just played.
const CACHE_LIMIT: usize = 256;
/// Longest side of a decoded thumbnail, in pixels.
const THUMBNAIL_SIZE: u32 = 128;

type CoverResult = (PathBuf, Option<Bitmap>, Option<Palette>);

/// Loads covers on a worker thread and hands the UI finished bitmaps and palettes.
pub struct CoverLoader {
    requests: Sender<PathBuf>,
    results: Receiver<CoverResult>,
    cache: HashMap<PathBuf, Option<Bitmap>>,
    order: VecDeque<PathBuf>,
    pending: HashSet<PathBuf>,
    palettes: Vec<(PathBuf, Palette)>,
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
                    let cover = load_cover_thumbnail(&path, THUMBNAIL_SIZE);
                    let palette = cover.as_ref().and_then(|cover| {
                        Palette::from_rgba(&cover.rgba, cover.width, cover.height)
                    });
                    let bitmap = cover
                        .and_then(|cover| Bitmap::from_rgba(cover.width, cover.height, cover.rgba));
                    if result_tx.send((path, bitmap, palette)).is_err() {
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
            palettes: Vec::new(),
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
        while let Ok((path, bitmap, palette)) = self.results.try_recv() {
            self.pending.remove(&path);
            if self.order.len() >= CACHE_LIMIT
                && let Some(oldest) = self.order.pop_front()
            {
                self.cache.remove(&oldest);
            }
            self.order.push_back(path.clone());
            self.cache.insert(path.clone(), bitmap);
            if let Some(palette) = palette {
                self.palettes.push((path, palette));
            }
        }
    }

    /// Takes the palettes extracted since the last call.
    pub fn take_palettes(&mut self) -> Vec<(PathBuf, Palette)> {
        std::mem::take(&mut self.palettes)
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
