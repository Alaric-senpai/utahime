//! Sidecar lyrics: LRC parsing, encoding fallback, and position lookup.
//!
//! A track's lyrics come from a file next to the audio named after it: `.lrc` for timed lyrics
//! and `.txt` for unsynced text. Parsing never fails on malformed input; unusable lines are
//! skipped. The module has no UI or audio dependency, so timing is unit-tested on its own.

use std::path::{Path, PathBuf};

mod parse;

pub use parse::{Line, Lyrics, Word, parse, parse_bytes, parse_plain, parse_plain_bytes};

/// Finds the sidecar for `audio`, preferring timed lyrics over plain text.
///
/// The sidecar keeps the audio file's base name, either exactly (`Song.lrc`) or with the
/// `_private` suffix SnapTube writes (`Song_private.lrc`). Both lower-case and upper-case
/// extensions are accepted because libraries built on case-sensitive systems are often written
/// elsewhere.
#[must_use]
pub fn find_sidecar(audio: &Path) -> Option<PathBuf> {
    let stem = audio.file_stem()?;
    let directory = audio.parent()?;
    for suffix in [".lrc", "_private.lrc", ".LRC", "_private.LRC"] {
        let mut name = stem.to_os_string();
        name.push(suffix);
        let candidate = directory.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    for suffix in [".txt", "_private.txt", ".TXT", "_private.TXT"] {
        let mut name = stem.to_os_string();
        name.push(suffix);
        let candidate = directory.join(name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Loads and parses the sidecar for `audio`, telling timed from plain lyrics by extension.
///
/// Returns `None` when there is no sidecar or it cannot be read. A `.lrc` without timestamps is
/// still treated as unsynced text rather than being discarded.
#[must_use]
pub fn load_sidecar(audio: &Path) -> Option<Lyrics> {
    let path = find_sidecar(audio)?;
    let bytes = std::fs::read(&path).ok()?;
    if path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("lrc"))
    {
        Some(parse_bytes(&bytes))
    } else {
        Some(parse_plain_bytes(&bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_sidecar(dir: &Path, name: &str, contents: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, contents).expect("write sidecar");
        path
    }

    #[test]
    fn sidecar_prefers_lrc_over_txt() {
        let dir = tempfile::tempdir().expect("tempdir");
        let audio = dir.path().join("Song.mp3");
        std::fs::write(&audio, b"audio").expect("audio");
        write_sidecar(dir.path(), "Song.txt", "plain");
        assert_eq!(
            find_sidecar(&audio),
            Some(dir.path().join("Song.txt")),
            "txt is used when there is no lrc"
        );
        write_sidecar(dir.path(), "Song.lrc", "[00:01.00]timed");
        assert_eq!(find_sidecar(&audio), Some(dir.path().join("Song.lrc")));
    }

    #[test]
    fn snaptube_private_lrc_is_found_and_prefers_timed_lyrics() {
        let dir = tempfile::tempdir().expect("tempdir");
        let audio = dir.path().join("Song (Official Video)(MP3_70K).mp3");
        std::fs::write(&audio, b"audio").expect("audio");

        write_sidecar(
            dir.path(),
            "Song (Official Video)(MP3_70K)_private.lrc",
            "plain",
        );
        let path = find_sidecar(&audio).expect("private lrc");
        assert_eq!(
            path,
            dir.path()
                .join("Song (Official Video)(MP3_70K)_private.lrc")
        );
        let lyrics = load_sidecar(&audio).expect("private lyrics");
        assert!(!lyrics.synced, "an untimed lrc is shown as unsynced text");

        // An exact sidecar name wins over the SnapTube suffix.
        write_sidecar(
            dir.path(),
            "Song (Official Video)(MP3_70K).lrc",
            "[00:01.00]timed",
        );
        let lyrics = load_sidecar(&audio).expect("exact lyrics");
        assert!(lyrics.synced);
        assert_eq!(lyrics.lines[0].text, "timed");

        // A private timed file still beats a plain text file.
        std::fs::remove_file(dir.path().join("Song (Official Video)(MP3_70K).lrc"))
            .expect("remove exact lrc");
        write_sidecar(dir.path(), "Song (Official Video)(MP3_70K).txt", "plain");
        write_sidecar(
            dir.path(),
            "Song (Official Video)(MP3_70K)_private.lrc",
            "[00:02.00]private timed",
        );
        let lyrics = load_sidecar(&audio).expect("private timed");
        assert!(lyrics.synced);
        assert_eq!(lyrics.lines[0].text, "private timed");
    }

    #[test]
    fn load_sidecar_reads_timed_and_plain_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let audio = dir.path().join("Song.flac");
        std::fs::write(&audio, b"audio").expect("audio");
        write_sidecar(dir.path(), "Song.txt", "first\nsecond\n");
        let lyrics = load_sidecar(&audio).expect("plain lyrics");
        assert!(!lyrics.synced);
        assert_eq!(lyrics.lines.len(), 2);

        write_sidecar(dir.path(), "Song.lrc", "[00:02.50]timed\n");
        let lyrics = load_sidecar(&audio).expect("timed lyrics");
        assert!(lyrics.synced);
        assert_eq!(lyrics.lines[0].at_ms, 2_500);

        std::fs::remove_file(dir.path().join("Song.lrc")).expect("remove lrc");
        std::fs::remove_file(dir.path().join("Song.txt")).expect("remove txt");
        assert!(load_sidecar(&audio).is_none());
    }

    #[test]
    fn upper_case_extension_is_found() {
        let dir = tempfile::tempdir().expect("tempdir");
        let audio = dir.path().join("Song.mp3");
        std::fs::write(&audio, b"audio").expect("audio");
        write_sidecar(dir.path(), "Song.LRC", "[00:01.00]Upper\n");
        let lyrics = load_sidecar(&audio).expect("upper-case lrc");
        assert!(lyrics.synced);
        assert_eq!(lyrics.lines[0].text, "Upper");
    }

    #[test]
    fn windows1252_fallback_decodes_smart_quotes() {
        // 0x92 is a right single quote in Windows-1252 and invalid UTF-8.
        let lyrics = parse_bytes(b"[00:01.00]It\x92s fine");
        assert_eq!(lyrics.lines[0].text, "It\u{2019}s fine");
    }

    #[test]
    fn utf8_bom_is_stripped() {
        let lyrics = parse_bytes(b"\xEF\xBB\xBF[00:01.00]Hello");
        assert_eq!(lyrics.lines[0].text, "Hello");
    }
}
