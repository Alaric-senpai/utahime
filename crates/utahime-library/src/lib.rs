//! Folder scanning, tag reading, cover thumbnails, and the SQLite library index.
//!
//! Nothing in this crate knows about a window, a sound device, or the network.

mod cover;
mod db;
mod meta;
mod scan;
mod service;

pub use cover::{
    CoverImage, embedded_cover, load_cover_thumbnail, sidecar_cover, thumbnail_from_bytes,
};
pub use db::{LIKED_SONGS_ID, LIKED_SONGS_NAME, LastPlayed, Library, LibraryError, Playlist};
pub use meta::{TrackMetadata, read_metadata};
pub use scan::{AUDIO_EXTENSIONS, ScanReport, is_audio_path, walk_audio_files};
pub use service::{LibraryCommand, LibraryEvent, LibraryHandle, Wake};
pub use utahime_theme as theme;
