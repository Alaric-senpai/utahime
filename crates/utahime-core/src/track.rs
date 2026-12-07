//! Track metadata shared by the library, player, and UI.

use std::path::PathBuf;

/// Fallback title for a file with no usable tag.
pub const UNKNOWN_TITLE: &str = "Unknown Title";
/// Fallback artist for a file with no usable tag.
pub const UNKNOWN_ARTIST: &str = "Unknown Artist";
/// Fallback album for a file with no usable tag.
pub const UNKNOWN_ALBUM: &str = "Unknown Album";

/// The database identity of a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TrackId(pub i64);

/// One local audio file and the metadata used to browse and display it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    /// Stable identity in the library index.
    pub id: TrackId,
    /// Absolute path to the audio file.
    pub path: PathBuf,
    /// Display title. Never empty.
    pub title: String,
    /// Display artist. Never empty.
    pub artist: String,
    /// Display album. Never empty.
    pub album: String,
    /// First genre tag, when present.
    pub genre: Option<String>,
    /// Duration in milliseconds; zero when unknown.
    pub duration_ms: u64,
    /// Track number within its disc, when present.
    pub track_no: Option<u32>,
    /// Disc number, when present.
    pub disc_no: Option<u32>,
    /// Release year, when present.
    pub year: Option<u32>,
}

impl Track {
    /// Builds a track, replacing empty required strings with their fallbacks.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: TrackId,
        path: impl Into<PathBuf>,
        title: impl Into<String>,
        artist: impl Into<String>,
        album: impl Into<String>,
        genre: Option<String>,
        duration_ms: u64,
    ) -> Self {
        let title = non_empty(title.into()).unwrap_or_else(|| UNKNOWN_TITLE.to_owned());
        let artist = non_empty(artist.into()).unwrap_or_else(|| UNKNOWN_ARTIST.to_owned());
        let album = non_empty(album.into()).unwrap_or_else(|| UNKNOWN_ALBUM.to_owned());
        Self {
            id,
            path: path.into(),
            title,
            artist,
            album,
            genre: genre.and_then(non_empty),
            duration_ms,
            track_no: None,
            disc_no: None,
            year: None,
        }
    }

    /// Shows the start of `path` in the UI when there is no useful metadata.
    pub fn path_label(&self) -> String {
        self.path.display().to_string()
    }
}

fn non_empty(value: String) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_required_fields_fall_back() {
        let track = Track::new(
            TrackId(1),
            "/music/song.flac",
            "  ",
            "",
            " ",
            Some("  ".into()),
            1_000,
        );
        assert_eq!(track.title, UNKNOWN_TITLE);
        assert_eq!(track.artist, UNKNOWN_ARTIST);
        assert_eq!(track.album, UNKNOWN_ALBUM);
        assert_eq!(track.genre, None);
    }

    #[test]
    fn trims_required_fields() {
        let track = Track::new(
            TrackId(1),
            "/music/song.flac",
            " Song ",
            " Artist ",
            " Album ",
            Some(" Rock ".into()),
            1_000,
        );
        assert_eq!(track.title, "Song");
        assert_eq!(track.artist, "Artist");
        assert_eq!(track.album, "Album");
        assert_eq!(track.genre.as_deref(), Some("Rock"));
    }
}
