//! The background library worker.
//!
//! Scanning runs on its own thread with its own SQLite connection. The UI keeps a separate
//! read connection, so browsing never waits for a scan. When the worker changes the index it
//! calls [`Wake`], which the app uses to request a repaint.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::db::{Library, LibraryError};
use crate::scan::ScanReport;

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

    #[test]
    fn scan_reports_progress_and_changes() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("Alpha.mp3"), b"one").expect("write");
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
        assert!(wake.0.load(Ordering::SeqCst) > 0);
    }

    #[test]
    fn removing_a_folder_reports_the_count() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("Alpha.mp3"), b"one").expect("write");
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
