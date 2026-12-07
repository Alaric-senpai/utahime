//! The SQLite library index.
//!
//! The schema stores one row per audio file plus the folders the user added. Scans are
//! incremental: a file is re-read only when its modification time or size changed.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use rusqlite::{Connection, OptionalExtension, params};
use utahime_core::{Track, TrackId};

use crate::meta::read_metadata;
use crate::scan::{ScanReport, walk_audio_files};

/// Errors from the library index.
#[derive(Debug, thiserror::Error)]
pub enum LibraryError {
    /// SQLite rejected a statement or the database could not be opened.
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    /// A folder or file could not be read.
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

/// A connection to the library index.
pub struct Library {
    conn: Connection,
}

impl Library {
    /// Opens (creating if needed) the index at `path`.
    ///
    /// Missing parent directories are created. WAL mode keeps the UI's read connection from
    /// blocking the scanner's write connection.
    pub fn open(path: &Path) -> Result<Self, LibraryError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        Self::from_connection(conn)
    }

    /// Opens an empty in-memory index, used by tests.
    pub fn open_in_memory() -> Result<Self, LibraryError> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    fn from_connection(conn: Connection) -> Result<Self, LibraryError> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;
             CREATE TABLE IF NOT EXISTS tracks (
                 id          INTEGER PRIMARY KEY,
                 path        TEXT NOT NULL UNIQUE,
                 title       TEXT NOT NULL,
                 artist      TEXT NOT NULL,
                 album       TEXT NOT NULL,
                 genre       TEXT,
                 duration_ms INTEGER NOT NULL,
                 track_no    INTEGER,
                 disc_no     INTEGER,
                 year        INTEGER,
                 mtime       INTEGER NOT NULL,
                 size        INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS tracks_artist ON tracks(artist);
             CREATE INDEX IF NOT EXISTS tracks_album ON tracks(album);
             CREATE INDEX IF NOT EXISTS tracks_genre ON tracks(genre);
             CREATE TABLE IF NOT EXISTS folders (
                 path TEXT PRIMARY KEY
             );",
        )?;
        Ok(Self { conn })
    }

    /// Scans `root`, adding, updating, and removing rows as needed.
    ///
    /// The whole scan runs in one transaction, so readers see either the old or the new
    /// library, never a half-written one.
    pub fn scan_folder(&mut self, root: &Path) -> Result<ScanReport, LibraryError> {
        let root = root.canonicalize()?;
        let files = walk_audio_files(&root);
        let mut report = ScanReport {
            root: root.clone(),
            files: files.len(),
            ..ScanReport::default()
        };

        let tx = self.conn.transaction()?;
        let existing = load_existing_under(&tx, &root)?;
        let discovered: HashSet<&PathBuf> = files.iter().collect();

        for path in &files {
            let metadata = match std::fs::metadata(path) {
                Ok(metadata) => metadata,
                Err(error) => {
                    tracing::warn!(path = %path.display(), %error, "could not inspect audio file");
                    report.failed += 1;
                    continue;
                }
            };
            let mtime = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                .map_or(0, |duration| duration.as_secs() as i64);
            let size = metadata.len() as i64;
            let known = existing.get(path);

            if known == Some(&(mtime, size)) {
                report.unchanged += 1;
                continue;
            }

            let tags = read_metadata(path);
            let is_new = known.is_none();
            upsert_track(&tx, path, &tags, mtime, size)?;
            if is_new {
                report.added += 1;
            } else {
                report.updated += 1;
            }
        }

        for path in existing.keys() {
            if !discovered.contains(path) {
                tx.execute(
                    "DELETE FROM tracks WHERE path = ?1",
                    params![path.to_string_lossy()],
                )?;
                report.removed += 1;
            }
        }

        tx.execute(
            "INSERT OR IGNORE INTO folders(path) VALUES (?1)",
            params![root.to_string_lossy()],
        )?;
        tx.commit()?;
        Ok(report)
    }

    /// Removes a folder and every track under it from the index.
    pub fn remove_folder(&mut self, folder: &Path) -> Result<usize, LibraryError> {
        let folder = folder
            .canonicalize()
            .unwrap_or_else(|_| folder.to_path_buf());
        let tx = self.conn.transaction()?;
        let paths = load_existing_under(&tx, &folder)?
            .into_keys()
            .collect::<Vec<_>>();
        let mut removed = 0;
        for path in paths {
            removed += tx.execute(
                "DELETE FROM tracks WHERE path = ?1",
                params![path.to_string_lossy()],
            )?;
        }
        tx.execute(
            "DELETE FROM folders WHERE path = ?1",
            params![folder.to_string_lossy()],
        )?;
        tx.commit()?;
        Ok(removed)
    }

    /// Every track, ordered for the Songs view.
    pub fn all_tracks(&self) -> Result<Vec<Track>, LibraryError> {
        let mut statement = self.conn.prepare(&format!(
            "SELECT {TRACK_COLUMNS} FROM tracks ORDER BY artist COLLATE NOCASE, \
             album COLLATE NOCASE, disc_no, track_no, title COLLATE NOCASE"
        ))?;
        let rows = statement.query_map([], row_to_track)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Tracks whose artist matches exactly, in album order.
    pub fn tracks_by_artist(&self, artist: &str) -> Result<Vec<Track>, LibraryError> {
        self.tracks_where("artist", artist)
    }

    /// Tracks whose album matches exactly, in disc and track order.
    pub fn tracks_by_album(&self, album: &str) -> Result<Vec<Track>, LibraryError> {
        self.tracks_where("album", album)
    }

    /// Tracks whose first genre matches exactly.
    pub fn tracks_by_genre(&self, genre: &str) -> Result<Vec<Track>, LibraryError> {
        self.tracks_where("genre", genre)
    }

    /// Tracks stored under `folder`.
    pub fn tracks_in_folder(&self, folder: &Path) -> Result<Vec<Track>, LibraryError> {
        let prefix = folder_prefix(folder);
        let mut statement = self.conn.prepare(&format!(
            "SELECT {TRACK_COLUMNS} FROM tracks WHERE path LIKE ?1 ESCAPE '\\' \
             ORDER BY path COLLATE NOCASE"
        ))?;
        let rows = statement.query_map(params![format!("{prefix}%")], row_to_track)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    fn tracks_where(&self, column: &str, value: &str) -> Result<Vec<Track>, LibraryError> {
        // `column` is a private constant call site, never user input.
        let sql = format!(
            "SELECT {TRACK_COLUMNS} FROM tracks WHERE {column} = ?1 \
             ORDER BY album COLLATE NOCASE, disc_no, track_no, title COLLATE NOCASE"
        );
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map(params![value], row_to_track)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Distinct artist names, sorted case-insensitively.
    pub fn artists(&self) -> Result<Vec<String>, LibraryError> {
        self.distinct("artist")
    }

    /// Distinct album names, sorted case-insensitively.
    pub fn albums(&self) -> Result<Vec<String>, LibraryError> {
        self.distinct("album")
    }

    /// Distinct genres, ignoring rows with no genre.
    pub fn genres(&self) -> Result<Vec<String>, LibraryError> {
        self.distinct("genre")
    }

    fn distinct(&self, column: &str) -> Result<Vec<String>, LibraryError> {
        let sql = format!(
            "SELECT DISTINCT {column} FROM tracks WHERE {column} IS NOT NULL \
             ORDER BY {column} COLLATE NOCASE"
        );
        let mut statement = self.conn.prepare(&sql)?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Folders the user added.
    pub fn folders(&self) -> Result<Vec<PathBuf>, LibraryError> {
        let mut statement = self
            .conn
            .prepare("SELECT path FROM folders ORDER BY path COLLATE NOCASE")?;
        let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
        Ok(rows
            .map(|row| row.map(PathBuf::from))
            .collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Number of indexed tracks.
    pub fn track_count(&self) -> Result<usize, LibraryError> {
        let count: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM tracks", [], |row| row.get(0))?;
        Ok(count.max(0) as usize)
    }

    /// Looks up one track by its index identity.
    pub fn track(&self, id: TrackId) -> Result<Option<Track>, LibraryError> {
        let mut statement = self
            .conn
            .prepare(&format!("SELECT {TRACK_COLUMNS} FROM tracks WHERE id = ?1"))?;
        let track = statement
            .query_row(params![id.0], row_to_track)
            .optional()?;
        Ok(track)
    }
}

const TRACK_COLUMNS: &str = "id, path, title, artist, album, genre, duration_ms, \
                             track_no, disc_no, year";

fn row_to_track(row: &rusqlite::Row<'_>) -> rusqlite::Result<Track> {
    Ok(Track {
        id: TrackId(row.get(0)?),
        path: PathBuf::from(row.get::<_, String>(1)?),
        title: row.get(2)?,
        artist: row.get(3)?,
        album: row.get(4)?,
        genre: row.get(5)?,
        duration_ms: row.get::<_, i64>(6)?.max(0) as u64,
        track_no: row.get::<_, Option<i64>>(7)?.map(|n| n.max(0) as u32),
        disc_no: row.get::<_, Option<i64>>(8)?.map(|n| n.max(0) as u32),
        year: row.get::<_, Option<i64>>(9)?.map(|n| n.max(0) as u32),
    })
}

/// Rows under `root`, keyed by path, with their stored `(mtime, size)`.
fn load_existing_under(
    tx: &rusqlite::Transaction<'_>,
    root: &Path,
) -> Result<HashMap<PathBuf, (i64, i64)>, LibraryError> {
    let mut statement = tx.prepare("SELECT path, mtime, size FROM tracks")?;
    let rows = statement.query_map([], |row| {
        Ok((
            PathBuf::from(row.get::<_, String>(0)?),
            row.get::<_, i64>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    let mut existing = HashMap::new();
    for row in rows {
        let (path, mtime, size) = row?;
        if path.starts_with(root) {
            existing.insert(path, (mtime, size));
        }
    }
    Ok(existing)
}

fn upsert_track(
    tx: &rusqlite::Transaction<'_>,
    path: &Path,
    tags: &crate::meta::TrackMetadata,
    mtime: i64,
    size: i64,
) -> Result<(), LibraryError> {
    tx.execute(
        "INSERT INTO tracks
             (path, title, artist, album, genre, duration_ms, track_no, disc_no, year, mtime, size)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
         ON CONFLICT(path) DO UPDATE SET
             title = excluded.title,
             artist = excluded.artist,
             album = excluded.album,
             genre = excluded.genre,
             duration_ms = excluded.duration_ms,
             track_no = excluded.track_no,
             disc_no = excluded.disc_no,
             year = excluded.year,
             mtime = excluded.mtime,
             size = excluded.size",
        params![
            path.to_string_lossy(),
            tags.title,
            tags.artist,
            tags.album,
            tags.genre,
            tags.duration_ms as i64,
            tags.track_no.map(i64::from),
            tags.disc_no.map(i64::from),
            tags.year.map(i64::from),
            mtime,
            size,
        ],
    )?;
    Ok(())
}

/// A `LIKE` prefix for `folder`, escaping the wildcards.
fn folder_prefix(folder: &Path) -> String {
    let mut prefix = folder.to_string_lossy().replace('\\', "\\\\");
    prefix = prefix.replace('%', "\\%").replace('_', "\\_");
    if !prefix.ends_with(std::path::MAIN_SEPARATOR) {
        prefix.push(std::path::MAIN_SEPARATOR);
    }
    prefix
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn write_song(dir: &Path, name: &str, contents: &[u8]) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, contents).expect("write fixture");
        path
    }

    #[test]
    fn scan_indexes_audio_files_and_ignores_others() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_song(dir.path(), "Alpha.mp3", b"one");
        write_song(dir.path(), "Beta.flac", b"two");
        fs::write(dir.path().join("cover.jpg"), b"not audio").expect("write");

        let mut library = Library::open_in_memory().expect("open");
        let report = library.scan_folder(dir.path()).expect("scan");
        assert_eq!(report.files, 2);
        assert_eq!(report.added, 2);
        assert_eq!(report.removed, 0);
        assert_eq!(library.track_count().expect("count"), 2);

        let tracks = library.all_tracks().expect("tracks");
        assert!(tracks.iter().any(|track| track.title == "Alpha"));
        assert!(tracks.iter().any(|track| track.title == "Beta"));
    }

    #[test]
    fn rescan_skips_unchanged_and_updates_changed_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let alpha = write_song(dir.path(), "Alpha.mp3", b"one");
        write_song(dir.path(), "Beta.flac", b"two");
        let mut library = Library::open_in_memory().expect("open");
        library.scan_folder(dir.path()).expect("first scan");

        let report = library.scan_folder(dir.path()).expect("second scan");
        assert_eq!(report.unchanged, 2);
        assert_eq!(report.added, 0);
        assert_eq!(report.updated, 0);

        fs::write(&alpha, b"one plus more bytes").expect("grow");
        let report = library.scan_folder(dir.path()).expect("third scan");
        assert_eq!(report.updated, 1, "size change must force a re-read");
        assert_eq!(report.unchanged, 1);
    }

    #[test]
    fn rescan_removes_deleted_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let alpha = write_song(dir.path(), "Alpha.mp3", b"one");
        write_song(dir.path(), "Beta.flac", b"two");
        let mut library = Library::open_in_memory().expect("open");
        library.scan_folder(dir.path()).expect("first scan");

        fs::remove_file(&alpha).expect("remove");
        let report = library.scan_folder(dir.path()).expect("second scan");
        assert_eq!(report.removed, 1);
        assert_eq!(library.track_count().expect("count"), 1);
    }

    #[test]
    fn removed_folder_drops_its_tracks() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_song(dir.path(), "Alpha.mp3", b"one");
        let mut library = Library::open_in_memory().expect("open");
        library.scan_folder(dir.path()).expect("scan");
        assert_eq!(library.folders().expect("folders").len(), 1);

        let removed = library.remove_folder(dir.path()).expect("remove folder");
        assert_eq!(removed, 1);
        assert_eq!(library.track_count().expect("count"), 0);
        assert!(library.folders().expect("folders").is_empty());
    }

    #[test]
    fn browse_queries_group_by_each_field() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_song(dir.path(), "Alpha.mp3", b"one");
        write_song(dir.path(), "Beta.flac", b"two");
        let mut library = Library::open_in_memory().expect("open");
        library.scan_folder(dir.path()).expect("scan");

        assert_eq!(
            library.artists().expect("artists"),
            vec!["Unknown Artist".to_owned()]
        );
        assert_eq!(
            library.albums().expect("albums"),
            vec!["Unknown Album".to_owned()]
        );
        assert!(library.genres().expect("genres").is_empty());
        assert_eq!(
            library
                .tracks_in_folder(dir.path())
                .expect("folder tracks")
                .len(),
            2
        );
        assert_eq!(
            library
                .tracks_by_artist("Unknown Artist")
                .expect("artist tracks")
                .len(),
            2
        );
        assert_eq!(
            library
                .tracks_by_album("Unknown Album")
                .expect("album tracks")
                .len(),
            2
        );
    }

    #[test]
    fn track_lookup_by_id_round_trips() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_song(dir.path(), "Alpha.mp3", b"one");
        let mut library = Library::open_in_memory().expect("open");
        library.scan_folder(dir.path()).expect("scan");
        let track = library.all_tracks().expect("tracks").remove(0);
        let found = library.track(track.id).expect("lookup").expect("found");
        assert_eq!(found, track);
    }
}
