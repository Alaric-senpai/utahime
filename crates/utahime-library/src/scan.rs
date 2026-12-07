//! Recursive folder scanning and audio-extension filtering.

use std::fs;
use std::path::{Path, PathBuf};

/// File extensions this build can decode.
///
/// Keep this in step with the format features enabled for `symphonia` in the workspace.
pub const AUDIO_EXTENSIONS: &[&str] = &[
    "mp3", "flac", "ogg", "oga", "wav", "m4a", "m4b", "mp4", "aac",
];

/// What one scan of a folder did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanReport {
    /// The scanned root, absolute.
    pub root: PathBuf,
    /// Audio files found under the root.
    pub files: usize,
    /// Rows inserted for the first time.
    pub added: usize,
    /// Rows whose file changed since the last scan.
    pub updated: usize,
    /// Rows skipped because the file was unchanged.
    pub unchanged: usize,
    /// Rows deleted because the file is gone.
    pub removed: usize,
    /// Files that could not be inspected.
    pub failed: usize,
}

impl ScanReport {
    /// A report for an empty or failed scan of `root`.
    #[must_use]
    pub fn empty(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            ..Self::default()
        }
    }

    /// A one-line summary for the status bar.
    #[must_use]
    pub fn summary(&self) -> String {
        let mut parts = vec![format!("{} files", self.files)];
        if self.added > 0 {
            parts.push(format!("{} new", self.added));
        }
        if self.updated > 0 {
            parts.push(format!("{} updated", self.updated));
        }
        if self.removed > 0 {
            parts.push(format!("{} removed", self.removed));
        }
        if self.failed > 0 {
            parts.push(format!("{} failed", self.failed));
        }
        parts.join(" · ")
    }
}

/// Whether `path` has one of [`AUDIO_EXTENSIONS`], ignoring case.
#[must_use]
pub fn is_audio_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            let lower = ext.to_ascii_lowercase();
            AUDIO_EXTENSIONS.contains(&lower.as_str())
        })
}

/// Every audio file under `root`, sorted, with hidden directories skipped.
///
/// Symlinked directories are not followed, so a link cycle cannot hang the scan.
#[must_use]
pub fn walk_audio_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                let hidden = entry
                    .file_name()
                    .to_str()
                    .is_some_and(|name| name.starts_with('.'));
                if !hidden {
                    stack.push(path);
                }
            } else if file_type.is_file() && is_audio_path(&path) {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_audio_extensions_case_insensitively() {
        assert!(is_audio_path(Path::new("/music/song.flac")));
        assert!(is_audio_path(Path::new("/music/Song.MP3")));
        assert!(is_audio_path(Path::new("/music/song.m4a")));
        assert!(!is_audio_path(Path::new("/music/cover.jpg")));
        assert!(!is_audio_path(Path::new("/music/no-extension")));
    }

    #[test]
    fn walks_nested_folders_and_skips_hidden_ones() {
        let dir = tempfile::tempdir().expect("tempdir");
        let nested = dir.path().join("Album");
        let hidden = dir.path().join(".cache");
        fs::create_dir_all(&nested).expect("nested");
        fs::create_dir_all(&hidden).expect("hidden");
        fs::write(dir.path().join("one.mp3"), b"x").expect("write");
        fs::write(nested.join("two.flac"), b"x").expect("write");
        fs::write(nested.join("cover.jpg"), b"x").expect("write");
        fs::write(hidden.join("three.mp3"), b"x").expect("write");

        let found = walk_audio_files(dir.path());
        assert_eq!(found.len(), 2);
        assert!(found.iter().any(|p| p.ends_with("one.mp3")));
        assert!(found.iter().any(|p| p.ends_with("two.flac")));
    }

    #[test]
    fn report_summary_mentions_changes() {
        let report = ScanReport {
            files: 10,
            added: 2,
            updated: 1,
            removed: 3,
            failed: 1,
            ..ScanReport::empty("/music")
        };
        assert_eq!(
            report.summary(),
            "10 files · 2 new · 1 updated · 3 removed · 1 failed"
        );
    }
}
