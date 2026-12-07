//! Cover art lookup and thumbnails.
//!
//! The library returns plain RGBA pixels so it can build and test without CPUI. The app
//! turns these into its own bitmap type.

use std::path::{Path, PathBuf};

use image::imageops::FilterType;
use lofty::file::TaggedFileExt;

/// A decoded, downscaled cover ready to hand to the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoverImage {
    /// Pixel width after downscaling.
    pub width: u32,
    /// Pixel height after downscaling.
    pub height: u32,
    /// Tightly packed RGBA8 pixels, `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

/// Common image files that sit next to an album's audio files.
const SIDECAR_NAMES: &[&str] = &[
    "cover.jpg",
    "cover.jpeg",
    "cover.png",
    "cover.webp",
    "folder.jpg",
    "folder.jpeg",
    "folder.png",
    "folder.webp",
    "front.jpg",
    "front.jpeg",
    "front.png",
    "album.jpg",
    "album.jpeg",
    "album.png",
];

/// Returns the first embedded picture's bytes, when the file has one.
#[must_use]
pub fn embedded_cover(path: &Path) -> Option<Vec<u8>> {
    let tagged = lofty::read_from_path(path).ok()?;
    let tag = tagged.primary_tag().or_else(|| tagged.tags().first())?;
    let picture = tag.pictures().first()?;
    Some(picture.data().to_vec())
}

/// Finds a cover image beside `audio_path`, either a conventional name or a file sharing the
/// audio file's stem.
#[must_use]
pub fn sidecar_cover(audio_path: &Path) -> Option<PathBuf> {
    let dir = audio_path.parent()?;
    for name in SIDECAR_NAMES {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    let stem = audio_path.file_stem()?.to_string_lossy();
    for extension in ["jpg", "jpeg", "png", "webp"] {
        let candidate = dir.join(format!("{stem}.{extension}"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Decodes a cover for `path` and scales it to fit inside `max_size` square.
///
/// Embedded art wins over a sidecar file. Returns `None` when there is no cover or it cannot
/// be decoded, so callers fall back to their placeholder art.
#[must_use]
pub fn load_cover_thumbnail(path: &Path, max_size: u32) -> Option<CoverImage> {
    let bytes = match embedded_cover(path) {
        Some(bytes) => bytes,
        None => std::fs::read(sidecar_cover(path)?).ok()?,
    };
    thumbnail_from_bytes(&bytes, max_size)
}

/// Decodes image bytes and scales them to fit inside `max_size` square.
#[must_use]
pub fn thumbnail_from_bytes(bytes: &[u8], max_size: u32) -> Option<CoverImage> {
    let image = image::load_from_memory(bytes).ok()?;
    let max_size = max_size.max(1);
    let scaled = if image.width() > max_size || image.height() > max_size {
        image.resize(max_size, max_size, FilterType::Triangle)
    } else {
        image
    };
    let rgba = scaled.to_rgba8();
    Some(CoverImage {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;

    fn png_bytes(width: u32, height: u32) -> Vec<u8> {
        let image = RgbaImage::from_pixel(width, height, Rgba([30, 120, 220, 255]));
        let mut bytes = Cursor::new(Vec::new());
        image
            .write_to(&mut bytes, ImageFormat::Png)
            .expect("encode png");
        bytes.into_inner()
    }

    #[test]
    fn thumbnail_scales_down_and_keeps_aspect() {
        let thumb = thumbnail_from_bytes(&png_bytes(200, 100), 64).expect("thumbnail");
        assert_eq!(thumb.width, 64);
        assert_eq!(thumb.height, 32);
        assert_eq!(thumb.rgba.len(), 64 * 32 * 4);
    }

    #[test]
    fn thumbnail_does_not_upscale() {
        let thumb = thumbnail_from_bytes(&png_bytes(40, 20), 64).expect("thumbnail");
        assert_eq!(thumb.width, 40);
        assert_eq!(thumb.height, 20);
    }

    #[test]
    fn invalid_bytes_are_rejected() {
        assert!(thumbnail_from_bytes(b"not an image", 64).is_none());
    }

    #[test]
    fn sidecar_cover_prefers_conventional_names() {
        let dir = tempfile::tempdir().expect("tempdir");
        let audio = dir.path().join("song.mp3");
        std::fs::write(&audio, b"audio").expect("audio");
        assert!(sidecar_cover(&audio).is_none());

        std::fs::write(dir.path().join("cover.png"), png_bytes(8, 8)).expect("cover");
        let cover = sidecar_cover(&audio).expect("sidecar");
        assert!(cover.ends_with("cover.png"));
    }

    #[test]
    fn load_thumbnail_reads_a_sidecar() {
        let dir = tempfile::tempdir().expect("tempdir");
        let audio = dir.path().join("song.mp3");
        std::fs::write(&audio, b"audio").expect("audio");
        std::fs::write(dir.path().join("folder.jpg"), png_bytes(16, 16)).expect("cover");

        let thumb = load_cover_thumbnail(&audio, 8).expect("thumbnail");
        assert_eq!(thumb.width, 8);
        assert_eq!(thumb.height, 8);
    }

    #[test]
    fn missing_cover_returns_none() {
        let dir = tempfile::tempdir().expect("tempdir");
        let audio = dir.path().join("song.mp3");
        std::fs::write(&audio, b"audio").expect("audio");
        assert!(load_cover_thumbnail(&audio, 64).is_none());
    }
}
