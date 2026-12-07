//! Folder scanning, tag reading, cover thumbnails, and the SQLite library index.
//!
//! Nothing in this crate knows about a window, a sound device, or the network.

mod cover;
mod db;
mod meta;
mod scan;
mod service;

pub use cover::{embedded_cover, load_cover_thumbnail, sidecar_cover};
pub use db::{Library, LibraryError};
pub use meta::{read_metadata, TrackMetadata};
pub use scan::{AUDIO_EXTENSIONS, ScanReport, is_audio_path, scan_folder};
pub use service::{LibraryCommand, LibraryEvent, LibraryHandle, Wake};
