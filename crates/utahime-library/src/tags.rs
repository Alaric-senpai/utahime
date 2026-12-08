//! Reading and writing local audio tags, including embedded lyrics and cover art.
//!
//! All work happens on the library worker: writing a tag rewrites a few kilobytes at the start
//! of the file, never the audio frames.

use std::path::Path;

use lofty::config::WriteOptions;
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::tag::{Accessor, ItemKey, Tag};

use crate::db::LibraryError;

/// Editable fields shared by the single-track and batch tag forms.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TagEdit {
    /// Song title.
    pub title: Option<String>,
    /// Artist.
    pub artist: Option<String>,
    /// Album.
    pub album: Option<String>,
    /// Genre.
    pub genre: Option<String>,
    /// Embedded lyrics, or `None` to leave them alone.
    pub lyrics: Option<String>,
}

impl TagEdit {
    /// True when no field was filled in.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.artist.is_none()
            && self.album.is_none()
            && self.genre.is_none()
            && self.lyrics.is_none()
    }
}

/// Reads the editable fields from a track's tags.
///
/// # Errors
///
/// Returns an error when the file cannot be read as a tagged audio file.
pub fn read_tags(path: &Path) -> Result<TagEdit, LibraryError> {
    let tagged =
        lofty::read_from_path(path).map_err(|error| LibraryError::Invalid(error.to_string()))?;
    let Some(tag) = tagged.primary_tag().or_else(|| tagged.tags().first()) else {
        return Ok(TagEdit::default());
    };
    let text = |key: ItemKey| {
        tag.get_string(key)
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    };
    Ok(TagEdit {
        title: text(ItemKey::TrackTitle),
        artist: text(ItemKey::TrackArtist),
        album: text(ItemKey::AlbumTitle),
        genre: text(ItemKey::Genre),
        lyrics: tag
            .get_string(ItemKey::UnsyncLyrics)
            .or_else(|| tag.get_string(ItemKey::Lyrics))
            .map(str::to_owned),
    })
}

/// Applies the filled-in fields of `edit` to `path`, leaving other tags untouched.
///
/// # Errors
///
/// Returns an error when the file cannot be read or its tag format is not writable.
pub fn write_tags(path: &Path, edit: &TagEdit) -> Result<(), LibraryError> {
    if edit.is_empty() {
        return Ok(());
    }
    let mut tagged =
        lofty::read_from_path(path).map_err(|error| LibraryError::Invalid(error.to_string()))?;
    if tagged.primary_tag_mut().is_none() {
        tagged.insert_tag(Tag::new(tagged.primary_tag_type()));
    }
    let tag = tagged
        .primary_tag_mut()
        .ok_or_else(|| LibraryError::Invalid("this format has no writable tag".to_owned()))?;
    if let Some(title) = &edit.title {
        tag.set_title(title.clone());
    }
    if let Some(artist) = &edit.artist {
        tag.set_artist(artist.clone());
    }
    if let Some(album) = &edit.album {
        tag.set_album(album.clone());
    }
    if let Some(genre) = &edit.genre {
        tag.set_genre(genre.clone());
    }
    if let Some(lyrics) = &edit.lyrics {
        tag.remove_key(ItemKey::Lyrics);
        tag.remove_key(ItemKey::UnsyncLyrics);
        tag.insert_text(ItemKey::UnsyncLyrics, lyrics.clone());
    }
    tagged
        .save_to_path(path, WriteOptions::default())
        .map_err(|error| LibraryError::Invalid(error.to_string()))
}

/// Replaces the front cover of `path` with the bytes of an image file.
///
/// # Errors
///
/// Returns an error when the audio or image file cannot be read, or the tag is not writable.
pub fn write_cover(path: &Path, image: &Path) -> Result<(), LibraryError> {
    let mime = match image
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("jpg") | Some("jpeg") => MimeType::Jpeg,
        Some("png") => MimeType::Png,
        _ => {
            return Err(LibraryError::Invalid(
                "the cover must be a JPEG or PNG image".to_owned(),
            ));
        }
    };
    let data = std::fs::read(image)?;
    let mut tagged =
        lofty::read_from_path(path).map_err(|error| LibraryError::Invalid(error.to_string()))?;
    if tagged.primary_tag_mut().is_none() {
        tagged.insert_tag(Tag::new(tagged.primary_tag_type()));
    }
    let tag = tagged
        .primary_tag_mut()
        .ok_or_else(|| LibraryError::Invalid("this format has no writable tag".to_owned()))?;
    tag.remove_picture_type(PictureType::CoverFront);
    let picture = Picture::unchecked(data)
        .pic_type(PictureType::CoverFront)
        .mime_type(mime)
        .description("")
        .build();
    tag.push_picture(picture);
    tagged
        .save_to_path(path, WriteOptions::default())
        .map_err(|error| LibraryError::Invalid(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A tiny valid WAV file: a 16-bit mono 8 kHz silent frame.
    fn wav_fixture(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36_u32 + 16).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&8_000_u32.to_le_bytes());
        bytes.extend_from_slice(&16_000_u32.to_le_bytes());
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&[0_u8; 16]);
        std::fs::write(&path, bytes).expect("write wav");
        path
    }

    #[test]
    fn tags_round_trip_text_and_embedded_lyrics() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = wav_fixture(dir.path(), "Song.wav");
        let edit = TagEdit {
            title: Some("A New Title".to_owned()),
            artist: Some("A New Artist".to_owned()),
            album: Some("A New Album".to_owned()),
            genre: Some("Jazz".to_owned()),
            lyrics: Some("[00:01.00]Hello\n".to_owned()),
        };
        write_tags(&path, &edit).expect("write tags");

        let read = read_tags(&path).expect("read tags");
        assert_eq!(read, edit);
    }

    #[test]
    fn an_empty_edit_does_not_touch_the_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = wav_fixture(dir.path(), "Song.wav");
        let before = std::fs::read(&path).expect("read");
        write_tags(&path, &TagEdit::default()).expect("no-op");
        assert_eq!(std::fs::read(&path).expect("read"), before);
    }

    #[test]
    fn a_bad_file_reports_an_error_instead_of_panicking() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("broken.wav");
        std::fs::write(&path, b"not audio").expect("write");
        assert!(
            write_tags(
                &path,
                &TagEdit {
                    title: Some("X".to_owned()),
                    ..TagEdit::default()
                }
            )
            .is_err()
        );
    }
}
