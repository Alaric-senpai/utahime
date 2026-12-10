//! The SQLite library index.
//!
//! The schema stores one row per audio file plus the folders the user added. Scans are
//! incremental: a file is re-read only when its modification time or size changed.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use rusqlite::{Connection, OptionalExtension, params};
use utahime_core::{Track, TrackId};
use utahime_theme::Palette;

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
    /// The request was malformed, such as an empty playlist name.
    #[error("invalid request: {0}")]
    Invalid(String),
}

/// What one pass of dead-track cleanup changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CleanupReport {
    /// Rows dropped because the file is gone.
    pub missing: usize,
    /// Rows dropped because the file holds no playable audio.
    pub blank: usize,
}

impl CleanupReport {
    /// Every row the pass dropped.
    #[must_use]
    pub fn removed(&self) -> usize {
        self.missing + self.blank
    }

    /// Whether nothing was dropped.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.removed() == 0
    }
}

/// The reserved identity of the Liked Songs playlist.
///
/// It is backed by the favourites table instead of a row in `playlists`, so a like is always
/// reflected in the playlist and the playlist cannot be deleted.
pub const LIKED_SONGS_ID: i64 = -1;

/// The displayed name of the reserved Liked Songs playlist.
pub const LIKED_SONGS_NAME: &str = "Liked Songs";

/// A user-created playlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Playlist {
    /// Database identity, stable across renames.
    pub id: i64,
    /// Display name, unique among playlists.
    pub name: String,
    /// Number of tracks in the playlist.
    pub track_count: usize,
}

/// The track and position saved when Utahime last exited or changed tracks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LastPlayed {
    /// Path of the track that was playing.
    pub path: PathBuf,
    /// Position in that track, in milliseconds.
    pub position_ms: u64,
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
             );
             CREATE TABLE IF NOT EXISTS playlists (
                 id   INTEGER PRIMARY KEY,
                 name TEXT NOT NULL UNIQUE
             );
             CREATE TABLE IF NOT EXISTS playlist_tracks (
                 playlist_id INTEGER NOT NULL
                     REFERENCES playlists(id) ON DELETE CASCADE,
                 track_id    INTEGER NOT NULL
                     REFERENCES tracks(id) ON DELETE CASCADE,
                 position    INTEGER NOT NULL,
                 PRIMARY KEY (playlist_id, track_id)
             );
             CREATE INDEX IF NOT EXISTS playlist_tracks_order
                 ON playlist_tracks(playlist_id, position);
             CREATE TABLE IF NOT EXISTS favourites (
                 track_id INTEGER PRIMARY KEY
                     REFERENCES tracks(id) ON DELETE CASCADE,
                 added_at INTEGER NOT NULL DEFAULT (unixepoch())
             );
             CREATE TABLE IF NOT EXISTS cover_palettes (
                 album    TEXT PRIMARY KEY,
                 dominant INTEGER NOT NULL,
                 accent   INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS settings (
                 key   TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS play_history (
                 track_id  INTEGER NOT NULL
                     REFERENCES tracks(id) ON DELETE CASCADE,
                 played_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS play_history_time ON play_history(played_at);",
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
            // A file that cannot be decoded is not indexed, so a rescan never brings back
            // the dead tracks that cleanup removed.
            if size == 0 || tags.duration_ms == 0 {
                tracing::warn!(path = %path.display(), "skipping unreadable audio file");
                report.failed += 1;
                if known.is_some() {
                    tx.execute(
                        "DELETE FROM tracks WHERE path = ?1",
                        params![path.to_string_lossy()],
                    )?;
                    report.removed += 1;
                }
                continue;
            }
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
    /// Drops tracks that can no longer be played: deleted files, empty files, and files
    /// whose audio is shorter than a second.
    ///
    /// The player skips unreadable files on its own, but pruning the index keeps the browse
    /// views and the queue honest about what is still on disk. Rows are removed in one
    /// transaction so a failure partway leaves the index unchanged.
    pub fn clean_blank_audios(&mut self) -> Result<CleanupReport, LibraryError> {
        let tracks = self.all_tracks()?;
        if tracks.is_empty() {
            return Ok(CleanupReport::default());
        }
        let mut report = CleanupReport::default();
        let mut dead = Vec::new();
        for track in &tracks {
            match std::fs::metadata(&track.path) {
                Ok(metadata) if metadata.len() == 0 => {
                    report.blank += 1;
                    dead.push(track.id.0);
                }
                Ok(_) if track.duration_ms < 1_000 => {
                    report.blank += 1;
                    dead.push(track.id.0);
                }
                Ok(_) => {}
                Err(_) => {
                    report.missing += 1;
                    dead.push(track.id.0);
                }
            }
        }
        if dead.is_empty() {
            return Ok(report);
        }
        let tx = self.conn.transaction()?;
        for id in dead {
            tx.execute("DELETE FROM tracks WHERE id = ?1", params![id])?;
        }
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

    /// Identities of every favourite track, for marking rows.
    pub fn favourite_ids(&self) -> Result<HashSet<i64>, LibraryError> {
        let mut statement = self.conn.prepare("SELECT track_id FROM favourites")?;
        let rows = statement.query_map([], |row| row.get::<_, i64>(0))?;
        Ok(rows.collect::<rusqlite::Result<HashSet<_>>>()?)
    }

    /// Favourite tracks, most recently added first.
    pub fn favourites(&self) -> Result<Vec<Track>, LibraryError> {
        let mut statement = self.conn.prepare(&format!(
            "SELECT {TRACK_COLUMNS_T} FROM favourites f
             JOIN tracks t ON t.id = f.track_id
             ORDER BY f.added_at DESC, t.id DESC"
        ))?;
        let rows = statement.query_map([], row_to_track)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Records that a track started playing, for the Recently Played view.
    ///
    /// History is capped so the table cannot grow without bound on a large local library.
    pub fn record_play(&self, track: TrackId, played_at: i64) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO play_history (track_id, played_at) VALUES (?1, ?2)",
            params![track.0, played_at],
        )?;
        self.conn.execute(
            "DELETE FROM play_history WHERE rowid NOT IN (
                 SELECT rowid FROM play_history ORDER BY played_at DESC LIMIT 500
             )",
            [],
        )?;
        Ok(())
    }

    /// The most recently played tracks, newest first, with duplicates collapsed.
    pub fn recent_tracks(&self, limit: usize) -> Result<Vec<Track>, LibraryError> {
        let mut statement = self.conn.prepare(&format!(
            "SELECT {TRACK_COLUMNS_T} FROM (
                 SELECT track_id, MAX(played_at) AS last_played
                 FROM play_history GROUP BY track_id
                 ORDER BY last_played DESC LIMIT ?1
             ) h
             JOIN tracks t ON t.id = h.track_id
             ORDER BY h.last_played DESC"
        ))?;
        let rows = statement.query_map(params![limit as i64], row_to_track)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// How many tracks were started since `since` (a Unix timestamp).
    pub fn plays_since(&self, since: i64) -> Result<usize, LibraryError> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM play_history WHERE played_at >= ?1",
            params![since],
            |row| row.get(0),
        )?;
        Ok(count.max(0) as usize)
    }

    /// Adds or removes a track from the favourites, returning whether anything changed.
    pub fn set_favourite(&mut self, track: TrackId, favourite: bool) -> Result<bool, LibraryError> {
        let changed = if favourite {
            let exists: bool = self.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM tracks WHERE id = ?1)",
                params![track.0],
                |row| row.get(0),
            )?;
            if !exists {
                return Err(LibraryError::Invalid("no such track".to_owned()));
            }
            self.conn.execute(
                "INSERT INTO favourites (track_id) VALUES (?1)
                 ON CONFLICT(track_id) DO NOTHING",
                params![track.0],
            )?
        } else {
            self.conn.execute(
                "DELETE FROM favourites WHERE track_id = ?1",
                params![track.0],
            )?
        };
        Ok(changed > 0)
    }

    /// The cached palette for `album`, when one was computed before.
    pub fn palette(&self, album: &str) -> Result<Option<Palette>, LibraryError> {
        let row = self
            .conn
            .query_row(
                "SELECT dominant, accent FROM cover_palettes WHERE album = ?1",
                params![album],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)),
            )
            .optional()?;
        Ok(row.map(|(dominant, accent)| {
            Palette::from_hex(
                u32::try_from(dominant).unwrap_or(0),
                u32::try_from(accent).unwrap_or(0),
            )
        }))
    }

    /// Stores or replaces the palette computed for `album`.
    pub fn save_palette(&mut self, album: &str, palette: Palette) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO cover_palettes (album, dominant, accent) VALUES (?1, ?2, ?3)
             ON CONFLICT(album) DO UPDATE SET
                 dominant = excluded.dominant,
                 accent = excluded.accent",
            params![
                album,
                i64::from(palette.dominant.to_hex()),
                i64::from(palette.accent.to_hex())
            ],
        )?;
        Ok(())
    }

    /// Creates a playlist and returns its identity.
    ///
    /// Creating a name that already exists returns the existing playlist instead of failing.
    pub fn create_playlist(&mut self, name: &str) -> Result<i64, LibraryError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(LibraryError::Invalid("a playlist needs a name".to_owned()));
        }
        self.conn.execute(
            "INSERT OR IGNORE INTO playlists (name) VALUES (?1)",
            params![name],
        )?;
        let id = self.conn.query_row(
            "SELECT id FROM playlists WHERE name = ?1",
            params![name],
            |row| row.get(0),
        )?;
        Ok(id)
    }

    /// Every playlist with its track count.
    ///
    /// Liked Songs comes first; user playlists follow, sorted by name.
    pub fn playlists(&self) -> Result<Vec<Playlist>, LibraryError> {
        let liked_count: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM favourites", [], |row| row.get(0))?;
        let mut playlists = vec![Playlist {
            id: LIKED_SONGS_ID,
            name: LIKED_SONGS_NAME.to_owned(),
            track_count: liked_count.max(0) as usize,
        }];
        let mut statement = self.conn.prepare(
            "SELECT p.id, p.name, COUNT(pt.track_id)
             FROM playlists p
             LEFT JOIN playlist_tracks pt ON pt.playlist_id = p.id
             GROUP BY p.id, p.name
             ORDER BY p.name COLLATE NOCASE",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(Playlist {
                id: row.get(0)?,
                name: row.get(1)?,
                track_count: row.get::<_, i64>(2)?.max(0) as usize,
            })
        })?;
        playlists.extend(rows.collect::<rusqlite::Result<Vec<_>>>()?);
        Ok(playlists)
    }

    /// Appends `track` to a playlist. A track already in the playlist stays where it is.
    pub fn add_to_playlist(
        &mut self,
        playlist_id: i64,
        track: TrackId,
    ) -> Result<(), LibraryError> {
        let exists: bool = self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM playlists WHERE id = ?1)",
            params![playlist_id],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(LibraryError::Invalid("no such playlist".to_owned()));
        }
        self.conn.execute(
            "INSERT INTO playlist_tracks (playlist_id, track_id, position)
             SELECT ?1, ?2, COALESCE(MAX(position) + 1, 0)
             FROM playlist_tracks WHERE playlist_id = ?1
             ON CONFLICT(playlist_id, track_id) DO NOTHING",
            params![playlist_id, track.0],
        )?;
        Ok(())
    }

    /// Tracks in a playlist, in the order they were added.
    ///
    /// Liked Songs resolves to the favourites table in like order.
    pub fn playlist_tracks(&self, playlist_id: i64) -> Result<Vec<Track>, LibraryError> {
        if playlist_id == LIKED_SONGS_ID {
            return self.favourites();
        }
        let mut statement = self.conn.prepare(&format!(
            "SELECT {TRACK_COLUMNS_T} FROM playlist_tracks pt
             JOIN tracks t ON t.id = pt.track_id
             WHERE pt.playlist_id = ?1
             ORDER BY pt.position, pt.rowid"
        ))?;
        let rows = statement.query_map(params![playlist_id], row_to_track)?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// The most recently added track, used as the playlist's cover.
    pub fn latest_playlist_track(&self, playlist_id: i64) -> Result<Option<Track>, LibraryError> {
        let sql = if playlist_id == LIKED_SONGS_ID {
            format!(
                "SELECT {TRACK_COLUMNS_T} FROM favourites f
                 JOIN tracks t ON t.id = f.track_id
                 ORDER BY f.added_at DESC, t.id DESC LIMIT 1"
            )
        } else {
            format!(
                "SELECT {TRACK_COLUMNS_T} FROM playlist_tracks pt
                 JOIN tracks t ON t.id = pt.track_id
                 WHERE pt.playlist_id = ?1
                 ORDER BY pt.position DESC, pt.rowid DESC LIMIT 1"
            )
        };
        let mut statement = self.conn.prepare(&sql)?;
        let rows = if playlist_id == LIKED_SONGS_ID {
            statement.query_map([], row_to_track)?
        } else {
            statement.query_map(params![playlist_id], row_to_track)?
        };
        Ok(rows
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .next())
    }

    /// Removes one track from a playlist, keeping the order of the rest.
    pub fn remove_from_playlist(
        &mut self,
        playlist_id: i64,
        track: TrackId,
    ) -> Result<bool, LibraryError> {
        if playlist_id == LIKED_SONGS_ID {
            return self.set_favourite(track, false);
        }
        let removed = self.conn.execute(
            "DELETE FROM playlist_tracks WHERE playlist_id = ?1 AND track_id = ?2",
            params![playlist_id, track.0],
        )?;
        Ok(removed > 0)
    }

    /// Deletes a playlist and its membership rows. Liked Songs is permanent.
    pub fn remove_playlist(&mut self, playlist_id: i64) -> Result<bool, LibraryError> {
        if playlist_id == LIKED_SONGS_ID {
            return Ok(false);
        }
        let removed = self
            .conn
            .execute("DELETE FROM playlists WHERE id = ?1", params![playlist_id])?;
        Ok(removed > 0)
    }

    /// Reads a stored preference.
    pub fn setting(&self, key: &str) -> Result<Option<String>, LibraryError> {
        let value = self
            .conn
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                params![key],
                |row| row.get::<_, String>(0),
            )
            .optional()?;
        Ok(value)
    }

    /// Stores or replaces a preference.
    pub fn set_setting(&mut self, key: &str, value: &str) -> Result<(), LibraryError> {
        self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    /// The last track and position, if one was saved.
    pub fn last_played(&self) -> Result<Option<LastPlayed>, LibraryError> {
        let Some(path) = self.setting("last_played_path")? else {
            return Ok(None);
        };
        let position_ms = self
            .setting("last_played_position_ms")?
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0);
        Ok(Some(LastPlayed {
            path: PathBuf::from(path),
            position_ms,
        }))
    }

    /// Saves the track and position to restore on the next launch.
    pub fn set_last_played(&mut self, path: &Path, position_ms: u64) -> Result<(), LibraryError> {
        self.set_setting("last_played_path", &path.to_string_lossy())?;
        self.set_setting("last_played_position_ms", &position_ms.to_string())
    }

    /// Forgets the saved playback position.
    pub fn clear_last_played(&mut self) -> Result<(), LibraryError> {
        self.conn
            .execute("DELETE FROM settings WHERE key LIKE 'last_played_%'", [])?;
        Ok(())
    }
}

const TRACK_COLUMNS: &str = "id, path, title, artist, album, genre, duration_ms, \
                             track_no, disc_no, year";

const TRACK_COLUMNS_T: &str = "t.id, t.path, t.title, t.artist, t.album, t.genre, \
                               t.duration_ms, t.track_no, t.disc_no, t.year";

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

    /// A short, valid WAV file so the scanner sees real decodable audio.
    ///
    /// The scanner now refuses files it cannot decode, so fixtures cannot be
    /// arbitrary bytes anymore.
    fn wav(seconds: u32, fill: u8) -> Vec<u8> {
        let sample_rate = 8_000u32;
        let data_len = sample_rate * seconds;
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
        bytes.extend_from_slice(&vec![fill; data_len as usize]);
        bytes
    }

    #[test]
    fn scan_indexes_audio_files_and_ignores_others() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_song(dir.path(), "Alpha.wav", &wav(2, 1));
        write_song(dir.path(), "Beta.wav", &wav(2, 2));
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
        let alpha = write_song(dir.path(), "Alpha.wav", &wav(2, 1));
        write_song(dir.path(), "Beta.wav", &wav(2, 2));
        let mut library = Library::open_in_memory().expect("open");
        library.scan_folder(dir.path()).expect("first scan");

        let report = library.scan_folder(dir.path()).expect("second scan");
        assert_eq!(report.unchanged, 2);
        assert_eq!(report.added, 0);
        assert_eq!(report.updated, 0);

        fs::write(&alpha, wav(3, 3)).expect("grow");
        let report = library.scan_folder(dir.path()).expect("third scan");
        assert_eq!(report.updated, 1, "size change must force a re-read");
        assert_eq!(report.unchanged, 1);
    }

    #[test]
    fn rescan_removes_deleted_files() {
        let dir = tempfile::tempdir().expect("tempdir");
        let alpha = write_song(dir.path(), "Alpha.wav", &wav(2, 1));
        write_song(dir.path(), "Beta.wav", &wav(2, 2));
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
        write_song(dir.path(), "Alpha.wav", &wav(2, 1));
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
        write_song(dir.path(), "Alpha.wav", &wav(2, 1));
        write_song(dir.path(), "Beta.wav", &wav(2, 2));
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
    fn favourites_toggle_and_cascade() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_song(dir.path(), "Alpha.wav", &wav(2, 1));
        write_song(dir.path(), "Beta.wav", &wav(2, 2));
        let mut library = Library::open_in_memory().expect("open");
        library.scan_folder(dir.path()).expect("scan");
        let tracks = library.all_tracks().expect("tracks");
        let alpha = tracks
            .iter()
            .find(|track| track.title == "Alpha")
            .expect("alpha")
            .id;
        let beta = tracks
            .iter()
            .find(|track| track.title == "Beta")
            .expect("beta")
            .id;

        assert!(library.favourite_ids().expect("ids").is_empty());
        assert!(library.set_favourite(alpha, true).expect("like"));
        assert!(
            !library
                .set_favourite(alpha, true)
                .expect("repeat is a no-op")
        );
        assert!(library.set_favourite(beta, true).expect("like beta"));
        assert_eq!(library.favourite_ids().expect("ids").len(), 2);
        assert_eq!(library.favourites().expect("favourites").len(), 2);
        assert!(library.set_favourite(beta, false).expect("unlike"));
        let favourites = library.favourites().expect("favourites");
        assert_eq!(favourites.len(), 1);
        assert_eq!(favourites[0].id, alpha);
        assert!(library.set_favourite(TrackId(9_999), true).is_err());

        library.remove_folder(dir.path()).expect("remove folder");
        assert!(
            library.favourites().expect("after cascade").is_empty(),
            "deleting tracks clears their favourites"
        );
    }

    #[test]
    fn palette_cache_round_trips() {
        let mut library = Library::open_in_memory().expect("open");
        assert!(library.palette("Album").expect("missing").is_none());
        let palette = utahime_theme::Palette::from_hex(0x12_34_56, 0xab_cd_ef);
        library.save_palette("Album", palette).expect("save");
        assert_eq!(library.palette("Album").expect("read"), Some(palette));
        let replacement = utahime_theme::Palette::from_hex(0x00_00_00, 0xff_ff_ff);
        library.save_palette("Album", replacement).expect("replace");
        assert_eq!(library.palette("Album").expect("read"), Some(replacement));
    }

    #[test]
    fn playlists_keep_tracks_in_added_order_and_cascade() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_song(dir.path(), "Alpha.wav", &wav(2, 1));
        write_song(dir.path(), "Beta.wav", &wav(2, 2));
        let mut library = Library::open_in_memory().expect("open");
        library.scan_folder(dir.path()).expect("scan");

        let tracks = library.all_tracks().expect("tracks");
        let alpha = tracks
            .iter()
            .find(|track| track.title == "Alpha")
            .expect("alpha")
            .clone();
        let beta = tracks
            .iter()
            .find(|track| track.title == "Beta")
            .expect("beta")
            .clone();

        let id = library.create_playlist("Road trip").expect("create");
        assert_eq!(
            library.create_playlist("  Road trip  ").expect("again"),
            id,
            "the same trimmed name returns the existing playlist"
        );
        library.add_to_playlist(id, beta.id).expect("add beta");
        library.add_to_playlist(id, alpha.id).expect("add alpha");
        library
            .add_to_playlist(id, beta.id)
            .expect("duplicate add is a no-op");

        let playlists = library.playlists().expect("playlists");
        let road_trip = playlists
            .iter()
            .find(|playlist| playlist.name == "Road trip")
            .expect("road trip playlist");
        assert_eq!(road_trip.track_count, 2);

        let members = library.playlist_tracks(id).expect("members");
        let titles: Vec<&str> = members.iter().map(|track| track.title.as_str()).collect();
        assert_eq!(titles, ["Beta", "Alpha"], "insertion order is preserved");

        assert!(
            library
                .remove_from_playlist(id, beta.id)
                .expect("remove beta")
        );
        assert!(
            !library
                .remove_from_playlist(id, beta.id)
                .expect("second removal is a no-op")
        );
        let remaining = library.playlist_tracks(id).expect("after removal");
        let titles: Vec<String> = remaining.iter().map(|track| track.title.clone()).collect();
        assert_eq!(titles, ["Alpha"]);

        assert!(library.remove_playlist(id).expect("remove"));
        assert!(library.playlist_tracks(id).expect("empty").is_empty());

        let id = library.create_playlist("Ephemeral").expect("create");
        library
            .add_to_playlist(id, alpha.id)
            .expect("add before folder removal");
        let ephemeral = |library: &Library| {
            library
                .playlists()
                .expect("playlists")
                .into_iter()
                .find(|playlist| playlist.name == "Ephemeral")
                .expect("ephemeral playlist")
                .track_count
        };
        assert_eq!(ephemeral(&library), 1);
        library.remove_folder(dir.path()).expect("remove folder");
        assert_eq!(
            ephemeral(&library),
            0,
            "deleting a track clears its playlist membership"
        );
        assert!(library.create_playlist("   ").is_err());
        assert!(library.add_to_playlist(9_999, alpha.id).is_err());
    }

    #[test]
    fn track_lookup_by_id_round_trips() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_song(dir.path(), "Alpha.wav", &wav(2, 1));
        let mut library = Library::open_in_memory().expect("open");
        library.scan_folder(dir.path()).expect("scan");
        let track = library.all_tracks().expect("tracks").remove(0);
        let found = library.track(track.id).expect("lookup").expect("found");
        assert_eq!(found, track);
    }

    #[test]
    fn settings_round_trip_and_replace() {
        let mut library = Library::open_in_memory().expect("open");
        assert!(library.setting("theme").expect("missing").is_none());
        library
            .set_setting("theme", "night")
            .expect("store setting");
        assert_eq!(
            library.setting("theme").expect("read").as_deref(),
            Some("night")
        );
        library
            .set_setting("theme", "day")
            .expect("replace setting");
        assert_eq!(
            library.setting("theme").expect("read").as_deref(),
            Some("day")
        );
    }

    #[test]
    fn last_played_position_round_trips_and_can_be_cleared() {
        let mut library = Library::open_in_memory().expect("open");
        assert!(library.last_played().expect("missing").is_none());
        library
            .set_last_played(Path::new("/music/song.flac"), 42_000)
            .expect("store");
        let saved = library.last_played().expect("read").expect("present");
        assert_eq!(saved.path, Path::new("/music/song.flac"));
        assert_eq!(saved.position_ms, 42_000);
        library.clear_last_played().expect("clear");
        assert!(library.last_played().expect("after clear").is_none());
    }

    #[test]
    fn liked_songs_is_a_read_only_playlist_backed_by_favourites() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_song(dir.path(), "Alpha.wav", &wav(2, 1));
        write_song(dir.path(), "Beta.wav", &wav(2, 2));
        let mut library = Library::open_in_memory().expect("open");
        library.scan_folder(dir.path()).expect("scan");
        let tracks = library.all_tracks().expect("tracks");
        let alpha = tracks
            .iter()
            .find(|track| track.title == "Alpha")
            .expect("alpha");
        let beta = tracks
            .iter()
            .find(|track| track.title == "Beta")
            .expect("beta");

        let playlists = library.playlists().expect("playlists");
        assert_eq!(playlists[0].id, LIKED_SONGS_ID);
        assert_eq!(playlists[0].name, LIKED_SONGS_NAME);
        assert_eq!(playlists[0].track_count, 0);

        library.set_favourite(alpha.id, true).expect("like alpha");
        library.set_favourite(beta.id, true).expect("like beta");
        let playlists = library.playlists().expect("playlists");
        assert_eq!(playlists[0].track_count, 2);
        assert_eq!(
            library
                .playlist_tracks(LIKED_SONGS_ID)
                .expect("liked tracks")
                .len(),
            2
        );
        assert!(!library.remove_playlist(LIKED_SONGS_ID).expect("protected"));
        library
            .remove_from_playlist(LIKED_SONGS_ID, alpha.id)
            .expect("remove from liked");
        assert!(
            !library.favourite_ids().expect("ids").contains(&alpha.id.0),
            "removing from Liked Songs unlikes the track"
        );
    }

    #[test]
    fn latest_playlist_track_is_the_most_recently_added() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_song(dir.path(), "Alpha.wav", &wav(2, 1));
        write_song(dir.path(), "Beta.wav", &wav(2, 2));
        let mut library = Library::open_in_memory().expect("open");
        library.scan_folder(dir.path()).expect("scan");
        let tracks = library.all_tracks().expect("tracks");
        let alpha = tracks
            .iter()
            .find(|track| track.title == "Alpha")
            .expect("alpha");
        let beta = tracks
            .iter()
            .find(|track| track.title == "Beta")
            .expect("beta");

        let id = library.create_playlist("Road trip").expect("create");
        library.add_to_playlist(id, alpha.id).expect("alpha first");
        library.add_to_playlist(id, beta.id).expect("beta last");
        let latest = library
            .latest_playlist_track(id)
            .expect("latest")
            .expect("a track");
        assert_eq!(latest.id, beta.id);

        library.set_favourite(alpha.id, true).expect("like alpha");
        library.set_favourite(beta.id, true).expect("like beta");
        let latest = library
            .latest_playlist_track(LIKED_SONGS_ID)
            .expect("latest liked")
            .expect("a track");
        assert_eq!(latest.id, beta.id, "favourites use the like order");
    }
}
