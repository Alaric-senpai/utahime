//! The background library worker.
//!
//! Scanning runs on its own thread with its own SQLite connection. The UI keeps a separate
//! read connection, so browsing never waits for a scan. When the worker changes the index it
//! calls [`Wake`], which the app uses to request a repaint.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use utahime_core::TrackId;
use utahime_theme::Palette;

use crate::db::{CleanupReport, Library, LibraryError};
use crate::scan::ScanReport;
use crate::tags::{TagEdit, write_cover, write_tags};

/// Something that can ask the UI to repaint.
pub trait Wake: Send + Sync + 'static {
    /// Called once per batch of library events.
    fn wake(&self);
}

/// Work sent to the library thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryCommand {
    /// Scan one root folder.
    Scan(PathBuf),
    /// Remove a root folder and its tracks.
    RemoveFolder(PathBuf),
    /// Create a playlist with this name.
    CreatePlaylist(String),
    /// Append a track to a playlist.
    AddToPlaylist {
        /// The playlist identity.
        playlist: i64,
        /// The track to append.
        track: TrackId,
    },
    /// Remove a track from a playlist.
    RemoveFromPlaylist {
        /// The playlist identity.
        playlist: i64,
        /// The track to remove.
        track: TrackId,
    },
    /// Delete a playlist.
    RemovePlaylist(i64),
    /// Mark a track as a favourite, or clear the mark.
    SetFavourite {
        /// The track.
        track: TrackId,
        /// The new state.
        favourite: bool,
    },
    /// Drop tracks whose files are gone, empty, or hold no audio.
    Cleanup,
    /// Save a preference on the worker thread.
    SetSetting {
        /// The preference name.
        key: String,
        /// The new value.
        value: String,
    },
    /// Record that a track started playing, for the Recently Played view.
    RecordPlay {
        /// The track that started.
        track: TrackId,
    },
    /// Save the track and position to restore at the next launch.
    SaveLastPlayed {
        /// The track that was playing.
        path: PathBuf,
        /// Its position in milliseconds.
        position_ms: u64,
    },
    /// Apply tag edits to one audio file, then refresh its index row.
    WriteTags {
        /// The audio file.
        path: PathBuf,
        /// The filled-in fields.
        edit: TagEdit,
    },
    /// Replace the embedded cover of one audio file.
    WriteCover {
        /// The audio file.
        path: PathBuf,
        /// The image file to embed.
        image: PathBuf,
    },
    /// Cache the palette extracted from an album cover.
    SavePalette {
        /// The album the palette belongs to.
        album: String,
        /// The extracted palette.
        palette: Palette,
    },
    /// Stop the worker.
    Shutdown,
}

/// Results reported by the library thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryEvent {
    /// A scan of this root started.
    ScanStarted(PathBuf),
    /// A scan finished. `error` is set when it failed partway.
    ScanFinished {
        /// What the scan changed.
        report: ScanReport,
        /// A human-readable failure, when the scan could not complete.
        error: Option<String>,
    },
    /// The index changed and browse queries should be re-run.
    LibraryChanged,
    /// A folder was removed, with the number of tracks dropped.
    FolderRemoved {
        /// The removed root.
        path: PathBuf,
        /// Tracks deleted from the index.
        removed: usize,
    },
    /// Playlists were created, changed, or deleted.
    PlaylistsChanged,
    /// The set of favourite tracks changed.
    FavouritesChanged,
    /// Dead-track cleanup finished.
    CleanupFinished {
        /// How many rows were dropped and why.
        report: CleanupReport,
    },
    /// A failure worth showing to the user.
    Error(String),
}

/// A handle to the library worker thread.
pub struct LibraryHandle {
    commands: Sender<LibraryCommand>,
    events: Receiver<LibraryEvent>,
    join: Option<JoinHandle<()>>,
}

impl LibraryHandle {
    /// Opens the index at `db_path` and starts the worker.
    pub fn spawn(db_path: PathBuf, wake: Arc<dyn Wake>) -> Result<Self, LibraryError> {
        let library = Library::open(&db_path)?;
        let (command_tx, command_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let join = thread::Builder::new()
            .name("utahime-library".to_owned())
            .spawn(move || run_worker(library, command_rx, event_tx, wake))?;
        Ok(Self {
            commands: command_tx,
            events: event_rx,
            join: Some(join),
        })
    }

    /// Queues a scan of `root`.
    pub fn scan(&self, root: PathBuf) {
        let _ = self.commands.send(LibraryCommand::Scan(root));
    }

    /// Queues removal of `root` and its tracks.
    pub fn remove_folder(&self, root: PathBuf) {
        let _ = self.commands.send(LibraryCommand::RemoveFolder(root));
    }

    /// Queues a pass that drops tracks whose files can no longer be played.
    pub fn cleanup(&self) {
        let _ = self.commands.send(LibraryCommand::Cleanup);
    }

    /// Queues creation of a playlist.
    pub fn create_playlist(&self, name: impl Into<String>) {
        let _ = self
            .commands
            .send(LibraryCommand::CreatePlaylist(name.into()));
    }

    /// Queues appending `track` to `playlist`.
    pub fn add_to_playlist(&self, playlist: i64, track: TrackId) {
        let _ = self
            .commands
            .send(LibraryCommand::AddToPlaylist { playlist, track });
    }

    /// Queues removal of `track` from `playlist`.
    pub fn remove_from_playlist(&self, playlist: i64, track: TrackId) {
        let _ = self
            .commands
            .send(LibraryCommand::RemoveFromPlaylist { playlist, track });
    }

    /// Queues deletion of `playlist`.
    pub fn remove_playlist(&self, playlist: i64) {
        let _ = self.commands.send(LibraryCommand::RemovePlaylist(playlist));
    }

    /// Queues marking `track` as a favourite, or clearing the mark.
    pub fn set_favourite(&self, track: TrackId, favourite: bool) {
        let _ = self
            .commands
            .send(LibraryCommand::SetFavourite { track, favourite });
    }

    /// Queues storing a preference.
    pub fn set_setting(&self, key: impl Into<String>, value: impl Into<String>) {
        let _ = self.commands.send(LibraryCommand::SetSetting {
            key: key.into(),
            value: value.into(),
        });
    }

    /// Queues recording a play for the Recently Played history.
    pub fn record_play(&self, track: TrackId) {
        let _ = self.commands.send(LibraryCommand::RecordPlay { track });
    }

    /// Queues saving the last track and its position.
    pub fn save_last_played(&self, path: &Path, position_ms: u64) {
        let _ = self.commands.send(LibraryCommand::SaveLastPlayed {
            path: path.to_path_buf(),
            position_ms,
        });
    }

    /// Queues writing tags to `path`.
    pub fn write_tags(&self, path: PathBuf, edit: TagEdit) {
        let _ = self.commands.send(LibraryCommand::WriteTags { path, edit });
    }

    /// Queues replacing the cover of `path` with `image`.
    pub fn write_cover(&self, path: PathBuf, image: PathBuf) {
        let _ = self
            .commands
            .send(LibraryCommand::WriteCover { path, image });
    }

    /// Queues caching `palette` for `album`.
    pub fn save_palette(&self, album: impl Into<String>, palette: Palette) {
        let _ = self.commands.send(LibraryCommand::SavePalette {
            album: album.into(),
            palette,
        });
    }

    /// Takes the next event, without blocking.
    #[must_use]
    pub fn try_recv(&self) -> Option<LibraryEvent> {
        self.events.try_recv().ok()
    }

    /// Waits up to `timeout` for the next event.
    #[must_use]
    pub fn recv_timeout(&self, timeout: Duration) -> Option<LibraryEvent> {
        self.events.recv_timeout(timeout).ok()
    }

    /// Takes every event that is ready.
    #[must_use]
    pub fn drain(&self) -> Vec<LibraryEvent> {
        self.events.try_iter().collect()
    }
}

impl Drop for LibraryHandle {
    fn drop(&mut self) {
        let _ = self.commands.send(LibraryCommand::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn run_worker(
    mut library: Library,
    commands: Receiver<LibraryCommand>,
    events: Sender<LibraryEvent>,
    wake: Arc<dyn Wake>,
) {
    while let Ok(command) = commands.recv() {
        match command {
            LibraryCommand::Scan(root) => {
                let _ = events.send(LibraryEvent::ScanStarted(root.clone()));
                match library.scan_folder(&root) {
                    Ok(report) => {
                        let _ = events.send(LibraryEvent::ScanFinished {
                            report,
                            error: None,
                        });
                        let _ = events.send(LibraryEvent::LibraryChanged);
                    }
                    Err(error) => {
                        let message = error.to_string();
                        let _ = events.send(LibraryEvent::ScanFinished {
                            report: ScanReport::empty(root),
                            error: Some(message.clone()),
                        });
                        let _ = events.send(LibraryEvent::Error(message));
                    }
                }
                wake.wake();
            }
            LibraryCommand::RemoveFolder(path) => match library.remove_folder(&path) {
                Ok(removed) => {
                    let _ = events.send(LibraryEvent::FolderRemoved { path, removed });
                    let _ = events.send(LibraryEvent::LibraryChanged);
                }
                Err(error) => {
                    let _ = events.send(LibraryEvent::Error(error.to_string()));
                }
            },
            LibraryCommand::Cleanup => match library.clean_blank_audios() {
                Ok(report) => {
                    let changed = !report.is_empty();
                    let _ = events.send(LibraryEvent::CleanupFinished { report });
                    if changed {
                        let _ = events.send(LibraryEvent::LibraryChanged);
                    }
                }
                Err(error) => {
                    let _ = events.send(LibraryEvent::Error(error.to_string()));
                }
            },
            LibraryCommand::CreatePlaylist(name) => {
                if let Err(error) = library.create_playlist(&name) {
                    let _ = events.send(LibraryEvent::Error(error.to_string()));
                } else {
                    let _ = events.send(LibraryEvent::PlaylistsChanged);
                }
            }
            LibraryCommand::AddToPlaylist { playlist, track } => {
                if let Err(error) = library.add_to_playlist(playlist, track) {
                    let _ = events.send(LibraryEvent::Error(error.to_string()));
                } else {
                    let _ = events.send(LibraryEvent::PlaylistsChanged);
                }
            }
            LibraryCommand::RemoveFromPlaylist { playlist, track } => {
                if let Err(error) = library.remove_from_playlist(playlist, track) {
                    let _ = events.send(LibraryEvent::Error(error.to_string()));
                } else {
                    let _ = events.send(LibraryEvent::PlaylistsChanged);
                }
            }
            LibraryCommand::RemovePlaylist(playlist) => {
                if let Err(error) = library.remove_playlist(playlist) {
                    let _ = events.send(LibraryEvent::Error(error.to_string()));
                } else {
                    let _ = events.send(LibraryEvent::PlaylistsChanged);
                }
            }
            LibraryCommand::SetFavourite { track, favourite } => {
                match library.set_favourite(track, favourite) {
                    Ok(true) => {
                        let _ = events.send(LibraryEvent::FavouritesChanged);
                    }
                    Ok(false) => {}
                    Err(error) => {
                        let _ = events.send(LibraryEvent::Error(error.to_string()));
                    }
                }
            }
            LibraryCommand::SetSetting { key, value } => {
                if let Err(error) = library.set_setting(&key, &value) {
                    let _ = events.send(LibraryEvent::Error(error.to_string()));
                }
            }
            LibraryCommand::RecordPlay { track } => {
                let played_at = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |elapsed| elapsed.as_secs() as i64);
                if let Err(error) = library.record_play(track, played_at) {
                    let _ = events.send(LibraryEvent::Error(error.to_string()));
                }
            }
            LibraryCommand::SaveLastPlayed { path, position_ms } => {
                if let Err(error) = library.set_last_played(&path, position_ms) {
                    let _ = events.send(LibraryEvent::Error(error.to_string()));
                }
            }
            LibraryCommand::WriteTags { path, edit } => match write_tags(&path, &edit) {
                Ok(()) => {
                    if let Some(folder) = path.parent() {
                        let _ = library.scan_folder(folder);
                    }
                    let _ = events.send(LibraryEvent::LibraryChanged);
                }
                Err(error) => {
                    let _ = events.send(LibraryEvent::Error(error.to_string()));
                }
            },
            LibraryCommand::WriteCover { path, image } => match write_cover(&path, &image) {
                Ok(()) => {
                    if let Some(folder) = path.parent() {
                        let _ = library.scan_folder(folder);
                    }
                    let _ = events.send(LibraryEvent::LibraryChanged);
                }
                Err(error) => {
                    let _ = events.send(LibraryEvent::Error(error.to_string()));
                }
            },
            LibraryCommand::SavePalette { album, palette } => {
                if let Err(error) = library.save_palette(&album, palette) {
                    let _ = events.send(LibraryEvent::Error(error.to_string()));
                }
            }
            LibraryCommand::Shutdown => break,
        }
        wake.wake();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct Counter(AtomicUsize);

    impl Wake for Counter {
        fn wake(&self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// A short, valid WAV file: the scanner refuses files it cannot decode.
    fn wav() -> Vec<u8> {
        let sample_rate = 8_000u32;
        let data_len = sample_rate * 2;
        let mut bytes = Vec::with_capacity(44 + data_len as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&sample_rate.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&8u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        bytes.extend_from_slice(&vec![1u8; data_len as usize]);
        bytes
    }

    #[test]
    fn scan_reports_progress_and_changes() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("Alpha.wav"), wav()).expect("write");
        let wake = Arc::new(Counter::default());
        let handle =
            LibraryHandle::spawn(dir.path().join("library.db"), wake.clone()).expect("spawn");
        handle.scan(dir.path().to_path_buf());

        let mut finished = None;
        let mut changed = false;
        for _ in 0..100 {
            match handle.recv_timeout(Duration::from_millis(50)) {
                Some(LibraryEvent::ScanFinished { report, error }) => {
                    assert!(error.is_none());
                    finished = Some(report);
                }
                Some(LibraryEvent::LibraryChanged) => changed = true,
                Some(_) => {}
                None => {
                    if finished.is_some() && changed {
                        break;
                    }
                }
            }
            if finished.is_some() && changed {
                break;
            }
        }

        let report = finished.expect("scan finished");
        assert_eq!(report.files, 1);
        assert_eq!(report.added, 1);
        assert!(changed);
        // The worker wakes the UI after it publishes both events, so allow a moment for that
        // second thread to run before checking the counter.
        for _ in 0..100 {
            if wake.0.load(Ordering::SeqCst) > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(wake.0.load(Ordering::SeqCst) > 0);
    }

    fn wait_for<F>(handle: &LibraryHandle, mut matches: F) -> bool
    where
        F: FnMut(&LibraryEvent) -> bool,
    {
        for _ in 0..100 {
            if let Some(event) = handle.recv_timeout(Duration::from_millis(50))
                && matches(&event)
            {
                return true;
            }
        }
        false
    }

    #[test]
    fn playlist_commands_report_changes() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("Alpha.wav"), wav()).expect("write");
        let wake = Arc::new(Counter::default());
        let db = dir.path().join("library.db");
        let handle = LibraryHandle::spawn(db.clone(), wake).expect("spawn");
        handle.scan(dir.path().to_path_buf());
        assert!(wait_for(&handle, |event| matches!(
            event,
            LibraryEvent::ScanFinished { .. }
        )));

        handle.create_playlist("Mix");
        assert!(wait_for(&handle, |event| matches!(
            event,
            LibraryEvent::PlaylistsChanged
        )));

        let reader = Library::open(&db).expect("reader");
        let track = reader.all_tracks().expect("tracks").remove(0);
        let playlist = reader
            .playlists()
            .expect("playlists")
            .into_iter()
            .find(|playlist| playlist.name == "Mix")
            .expect("created playlist")
            .id;

        handle.add_to_playlist(playlist, track.id);
        assert!(wait_for(&handle, |event| matches!(
            event,
            LibraryEvent::PlaylistsChanged
        )));
        assert_eq!(reader.playlist_tracks(playlist).expect("members").len(), 1);

        handle.remove_from_playlist(playlist, track.id);
        assert!(wait_for(&handle, |event| matches!(
            event,
            LibraryEvent::PlaylistsChanged
        )));
        assert!(
            reader
                .playlist_tracks(playlist)
                .expect("members")
                .is_empty()
        );

        handle.remove_playlist(playlist);
        assert!(wait_for(&handle, |event| matches!(
            event,
            LibraryEvent::PlaylistsChanged
        )));
        assert!(
            !reader
                .playlists()
                .expect("playlists")
                .iter()
                .any(|playlist| playlist.name == "Mix"),
            "Liked Songs stays, user playlists can be deleted"
        );
    }

    #[test]
    fn favourite_commands_report_changes() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("Alpha.wav"), wav()).expect("write");
        let wake = Arc::new(Counter::default());
        let db = dir.path().join("library.db");
        let handle = LibraryHandle::spawn(db.clone(), wake).expect("spawn");
        handle.scan(dir.path().to_path_buf());
        assert!(wait_for(&handle, |event| matches!(
            event,
            LibraryEvent::ScanFinished { .. }
        )));

        let reader = Library::open(&db).expect("reader");
        let track = reader.all_tracks().expect("tracks").remove(0);
        handle.set_favourite(track.id, true);
        assert!(wait_for(&handle, |event| matches!(
            event,
            LibraryEvent::FavouritesChanged
        )));
        assert!(reader.favourite_ids().expect("ids").contains(&track.id.0));

        handle.save_palette("Album", Palette::from_hex(0x11_22_33, 0x44_55_66));
        let palette = loop {
            if let Some(palette) = reader.palette("Album").expect("palette") {
                break palette;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(palette, Palette::from_hex(0x11_22_33, 0x44_55_66));
    }

    #[test]
    fn last_played_is_written_by_the_worker() {
        let dir = tempfile::tempdir().expect("tempdir");
        let wake = Arc::new(Counter::default());
        let db = dir.path().join("library.db");
        let handle = LibraryHandle::spawn(db.clone(), wake).expect("spawn");
        handle.save_last_played(std::path::Path::new("/music/song.flac"), 12_345);
        let reader = Library::open(&db).expect("reader");
        let saved = loop {
            if let Some(saved) = reader.last_played().expect("read") {
                break saved;
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        assert_eq!(saved.path, std::path::Path::new("/music/song.flac"));
        assert_eq!(saved.position_ms, 12_345);
    }

    #[test]
    fn removing_a_folder_reports_the_count() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("Alpha.wav"), wav()).expect("write");
        let wake = Arc::new(Counter::default());
        let handle = LibraryHandle::spawn(dir.path().join("library.db"), wake).expect("spawn");
        handle.scan(dir.path().to_path_buf());
        // Wait for the scan before removing.
        for _ in 0..100 {
            if let Some(LibraryEvent::ScanFinished { .. }) =
                handle.recv_timeout(Duration::from_millis(50))
            {
                break;
            }
        }

        handle.remove_folder(dir.path().to_path_buf());
        let mut removed = None;
        for _ in 0..100 {
            if let Some(LibraryEvent::FolderRemoved { removed: count, .. }) =
                handle.recv_timeout(Duration::from_millis(50))
            {
                removed = Some(count);
                break;
            }
        }
        assert_eq!(removed, Some(1));
    }
}
