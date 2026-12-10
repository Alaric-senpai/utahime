//! Cover thumbnails loaded off the UI thread.
//!
//! Decoding a cover reads the file and an embedded picture, which must not happen on the UI
//! thread. A [`CoverLoader`] owns one worker thread and a small bounded cache of finished
//! bitmaps. The worker also extracts a palette from each cover so the window can be tinted
//! without decoding the image a second time.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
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

/// A request for one cover: the file and whether the artist-style circular crop is wanted.
type CoverRequest = (PathBuf, bool);
/// A finished cover, tagged with the variant it was rendered for.
type CoverResult = (PathBuf, bool, Option<Bitmap>, Option<Palette>);

/// One finished cover: the bitmap that is drawn and the palette extracted with it.
///
/// Keeping the palette beside the bitmap means playback can tint from a cover the grid already
/// loaded, and both are evicted together, so memory stays bounded and the theme never falls back
/// just because a cover arrived before the track started playing.
struct CachedCover {
    bitmap: Option<Bitmap>,
    palette: Option<Palette>,
}

/// Loads covers on a worker thread and hands the UI finished bitmaps and palettes.
pub struct CoverLoader {
    requests: Sender<CoverRequest>,
    results: Receiver<CoverResult>,
    cache: HashMap<CoverRequest, CachedCover>,
    /// Most recently shown last, for the least-recently-used eviction and to keep visible
    /// covers from being dropped while the user scrolls.
    order: RefCell<VecDeque<CoverRequest>>,
    pending: HashSet<CoverRequest>,
    palettes: Vec<(PathBuf, Option<Palette>)>,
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
        let (requests, request_rx) = mpsc::channel::<CoverRequest>();
        let (result_tx, results) = mpsc::channel();
        let join = thread::Builder::new()
            .name("utahime-covers".to_owned())
            .spawn(move || {
                for (path, circle) in request_rx {
                    // A single unreadable or malformed file must not kill the worker: catch the
                    // panic, report it as "no cover", and keep serving the rest of the library.
                    let cover = catch_unwind(AssertUnwindSafe(|| {
                        load_cover_thumbnail(&path, THUMBNAIL_SIZE).map(|mut cover| {
                            let side = cover.width.min(cover.height);
                            let radius = if circle {
                                side / 2
                            } else {
                                (f32::from(side as u16) * 0.05).round() as u32
                            };
                            round_corners(&mut cover.rgba, cover.width, cover.height, radius);
                            cover
                        })
                    }))
                    .ok()
                    .flatten();
                    let palette = cover.as_ref().and_then(|cover| {
                        Palette::from_rgba(&cover.rgba, cover.width, cover.height)
                    });
                    let bitmap = cover
                        .and_then(|cover| Bitmap::from_rgba(cover.width, cover.height, cover.rgba));
                    if result_tx.send((path, circle, bitmap, palette)).is_err() {
                        break;
                    }
                }
            })
            .expect("failed to spawn the cover thread");
        Self {
            requests,
            results,
            cache: HashMap::new(),
            order: RefCell::new(VecDeque::new()),
            pending: HashSet::new(),
            palettes: Vec::new(),
            join: Some(join),
        }
    }

    /// Asks for the square cover of `path` unless it is cached or already loading.
    pub fn request(&mut self, path: &Path) {
        self.request_variant(path, false);
    }

    /// Asks for an artist-style circular crop of `path`.
    pub fn request_circle(&mut self, path: &Path) {
        self.request_variant(path, true);
    }

    fn request_variant(&mut self, path: &Path, circle: bool) {
        let key = (path.to_path_buf(), circle);
        if self.cache.contains_key(&key) || self.pending.contains(&key) {
            return;
        }
        if self.requests.send(key.clone()).is_ok() {
            self.pending.insert(key);
        }
    }

    /// Stores every finished cover that is ready, without blocking.
    pub fn poll(&mut self) {
        while let Ok((path, circle, bitmap, palette)) = self.results.try_recv() {
            let key = (path.clone(), circle);
            self.pending.remove(&key);
            let mut order = self.order.borrow_mut();
            // Evict the least recently shown cover, never the one just finished.
            while order.len() >= CACHE_LIMIT {
                let Some(oldest) = order.pop_front() else {
                    break;
                };
                self.cache.remove(&oldest);
            }
            order.push_back(key.clone());
            drop(order);
            self.cache.insert(key, CachedCover { bitmap, palette });
            self.palettes.push((path, palette));
        }
    }

    /// Takes the palettes extracted since the last call.
    pub fn take_palettes(&mut self) -> Vec<(PathBuf, Option<Palette>)> {
        std::mem::take(&mut self.palettes)
    }

    /// The palette already extracted for `path`, even if the cover has not been drawn yet.
    #[must_use]
    pub fn palette(&self, path: &Path) -> Option<Palette> {
        if let Some(cover) = self.cache.get(&(path.to_path_buf(), false)) {
            return cover.palette;
        }
        self.cache.get(&(path.to_path_buf(), true))?.palette
    }

    /// Whether a cover is still being decoded, so the interface keeps repainting.
    #[must_use]
    pub fn is_loading(&self) -> bool {
        !self.pending.is_empty()
    }

    /// The square cover for `path`, or `None` while it loads or when the track has no art.
    #[must_use]
    pub fn get(&self, path: &Path) -> Option<&Bitmap> {
        self.get_variant(path, false)
    }

    /// The circular artist crop for `path`.
    #[must_use]
    pub fn get_circle(&self, path: &Path) -> Option<&Bitmap> {
        self.get_variant(path, true)
    }

    fn get_variant(&self, path: &Path, circle: bool) -> Option<&Bitmap> {
        let key = (path.to_path_buf(), circle);
        let cover = self.cache.get(&key)?;
        // Mark this cover as recently used so scrolling keeps what is on screen.
        let mut order = self.order.borrow_mut();
        if let Some(position) = order.iter().position(|entry| entry == &key) {
            order.remove(position);
        }
        order.push_back(key);
        cover.bitmap.as_ref()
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

/// Fades the alpha of the pixels outside a rounded rectangle of `radius`.
///
/// Bitmaps are drawn as plain rectangles, so covers are rounded here, once, before upload.
pub fn round_corners(rgba: &mut [u8], width: u32, height: u32, radius: u32) {
    if radius == 0 || width == 0 || height == 0 {
        return;
    }
    let radius = radius.min(width / 2).min(height / 2) as f32;
    for y in 0..height {
        for x in 0..width {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let cx = px.clamp(radius, width as f32 - radius);
            let cy = py.clamp(radius, height as f32 - radius);
            let distance = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
            let coverage = (radius + 0.5 - distance).clamp(0.0, 1.0);
            let index = ((y * width + x) * 4) as usize + 3;
            if let Some(alpha) = rgba.get_mut(index) {
                *alpha = (f32::from(*alpha) * coverage).round() as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_clears_the_corners_and_keeps_the_center() {
        let (width, height) = (16_u32, 16_u32);
        let mut rgba = vec![255_u8; (width * height * 4) as usize];
        round_corners(&mut rgba, width, height, 4);
        let alpha = |x: u32, y: u32| rgba[((y * width + x) * 4 + 3) as usize];
        assert_eq!(alpha(0, 0), 0, "the corner is fully transparent");
        assert_eq!(alpha(8, 8), 255, "the center is untouched");
        assert_eq!(alpha(8, 0), 255, "the top edge stays opaque");
    }
}
