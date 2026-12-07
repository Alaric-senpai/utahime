//! Tag reading with graceful fallbacks.
//!
//! Every function here returns usable metadata even when a file is untagged or cannot be
//! parsed: the title falls back to the file name and the artist and album to "Unknown".

use std::borrow::Cow;
use std::path::Path;

use lofty::file::{AudioFile, TaggedFileExt};
use lofty::tag::Accessor;
use utahime_core::{UNKNOWN_ALBUM, UNKNOWN_ARTIST, UNKNOWN_TITLE};

/// Metadata read from one audio file, before it is stored in the index.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrackMetadata {
    /// Display title, never empty.
    pub title: String,
    /// Display artist, never empty.
    pub artist: String,
    /// Display album, never empty.
    pub album: String,
    /// First genre tag, when present.
    pub genre: Option<String>,
    /// Duration in milliseconds, or zero when the format does not report one.
    pub duration_ms: u64,
    /// Track number within its disc.
    pub track_no: Option<u32>,
    /// Disc number.
    pub disc_no: Option<u32>,
    /// Release year.
    pub year: Option<u32>,
}

/// Reads tags and properties from `path`. Never fails: unreadable or untagged files still get
/// a title from the file name and "Unknown" artist and album.
#[must_use]
pub fn read_metadata(path: &Path) -> TrackMetadata {
    let tagged = lofty::read_from_path(path).ok();
    let tag = tagged
        .as_ref()
        .and_then(|file| file.primary_tag().or_else(|| file.tags().first()));

    let title = tag
        .and_then(|tag| tag.title())
        .and_then(clean)
        .or_else(|| {
            path.file_stem()
                .and_then(|stem| clean(stem.to_string_lossy()))
        })
        .unwrap_or_else(|| UNKNOWN_TITLE.to_owned());
    let artist = tag
        .and_then(|tag| tag.artist())
        .and_then(clean)
        .unwrap_or_else(|| UNKNOWN_ARTIST.to_owned());
    let album = tag
        .and_then(|tag| tag.album())
        .and_then(clean)
        .unwrap_or_else(|| UNKNOWN_ALBUM.to_owned());
    let genre = tag.and_then(|tag| tag.genre()).and_then(clean);
    let duration_ms = tagged
        .as_ref()
        .map(|file| file.properties().duration().as_millis() as u64)
        .unwrap_or(0);
    let track_no = tag.and_then(|tag| tag.track());
    let disc_no = tag.and_then(|tag| tag.disk());
    let year = tag
        .and_then(|tag| tag.date())
        .map(|date| u32::from(date.year));

    TrackMetadata {
        title,
        artist,
        album,
        genre,
        duration_ms,
        track_no,
        disc_no,
        year,
    }
}

fn clean(value: Cow<'_, str>) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Builds a tiny valid PCM WAV with a RIFF `INFO` list. The audio is an original silent
    /// signal written by this test, not a bundled recording.
    fn wav_with_info(path: &Path, fields: &[(&str, &str)]) {
        let mut fact = Vec::new();
        for (id, value) in fields {
            let mut text = value.as_bytes().to_vec();
            if text.len() % 2 == 1 {
                text.push(0);
            }
            fact.extend_from_slice(id.as_bytes());
            fact.extend_from_slice(&(text.len() as u32).to_le_bytes());
            fact.extend_from_slice(&text);
        }
        let mut list = b"INFO".to_vec();
        list.extend_from_slice(&fact);
        let list_len = list.len() as u32;

        // 8-bit mono PCM, 8000 Hz, 800 samples (100 ms) of silence.
        let data: Vec<u8> = vec![128; 800];
        let mut file = Vec::new();
        file.extend_from_slice(b"RIFF");
        let riff_len = 4 + (8 + 16) + (8 + data.len()) + (8 + list.len());
        file.extend_from_slice(&(riff_len as u32).to_le_bytes());
        file.extend_from_slice(b"WAVE");
        file.extend_from_slice(b"fmt ");
        file.extend_from_slice(&16u32.to_le_bytes());
        file.extend_from_slice(&1u16.to_le_bytes()); // PCM
        file.extend_from_slice(&1u16.to_le_bytes()); // mono
        file.extend_from_slice(&8000u32.to_le_bytes());
        file.extend_from_slice(&8000u32.to_le_bytes()); // byte rate
        file.extend_from_slice(&1u16.to_le_bytes()); // block align
        file.extend_from_slice(&8u16.to_le_bytes()); // bits per sample
        file.extend_from_slice(b"data");
        file.extend_from_slice(&(data.len() as u32).to_le_bytes());
        file.extend_from_slice(&data);
        file.extend_from_slice(b"LIST");
        file.extend_from_slice(&list_len.to_le_bytes());
        file.extend_from_slice(&list);

        let mut handle = std::fs::File::create(path).expect("create wav");
        handle.write_all(&file).expect("write wav");
    }

    #[test]
    fn reads_riff_info_tags() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("tagged.wav");
        wav_with_info(
            &path,
            &[
                ("INAM", "A Test Song"),
                ("IART", "Test Artist"),
                ("IPRD", "Test Album"),
                ("IGNR", "Test Genre"),
                ("ICRD", "2024"),
            ],
        );

        let meta = read_metadata(&path);
        assert_eq!(meta.title, "A Test Song");
        assert_eq!(meta.artist, "Test Artist");
        assert_eq!(meta.album, "Test Album");
        assert_eq!(meta.genre.as_deref(), Some("Test Genre"));
        assert!(meta.duration_ms >= 90, "duration was {}", meta.duration_ms);
        assert_eq!(meta.year, Some(2024));
    }

    #[test]
    fn falls_back_for_untagged_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("My Song.mp3");
        std::fs::write(&path, b"not really audio").expect("write");

        let meta = read_metadata(&path);
        assert_eq!(meta.title, "My Song");
        assert_eq!(meta.artist, UNKNOWN_ARTIST);
        assert_eq!(meta.album, UNKNOWN_ALBUM);
        assert_eq!(meta.duration_ms, 0);
    }

    #[test]
    fn missing_file_still_yields_a_title() {
        let meta = read_metadata(Path::new("/nonexistent/Still Here.flac"));
        assert_eq!(meta.title, "Still Here");
        assert_eq!(meta.artist, UNKNOWN_ARTIST);
    }
}
