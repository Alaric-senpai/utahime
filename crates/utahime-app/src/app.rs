//! The CPUI interface: browsing, queue control, and the playback bar.
//!
//! The UI thread only reads the SQLite index and talks to background threads through channels.
//! Scanning and cover decoding happen elsewhere; playback runs on the audio thread.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use cpui::{Align, App, AppControl, Color, FileDialog, IconName, Options, Theme, Ui, Waker};
use cpui_notify::{Notification, Notifications};
use utahime_audio::{
    BANDS, DspSettings, EqualizerPreset, MAX_GAIN_DB, MAX_SPEED, MIN_SPEED, Player, PlayerEvent,
    PlayerState,
};
use utahime_core::{Queue, Repeat, Track, TrackId, UNKNOWN_ALBUM, format_duration};
use utahime_library::theme::{Palette, theme_colors};
use utahime_library::{
    LIKED_SONGS_ID, LIKED_SONGS_NAME, LastPlayed, Library, LibraryEvent, LibraryHandle, Playlist,
    Wake,
};

use crate::covers::CoverLoader;
use crate::lyrics::LyricsLoader;
use crate::media::{MediaCommand, MediaSession};

/// A sidebar destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Songs,
    Favourites,
    Artists,
    Albums,
    Genres,
    Playlists,
    Folders,
}

/// A group opened from one of the browse pages.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Group {
    Artist(String),
    Album(String),
    Genre(String),
    Playlist {
        /// Index identity of the playlist.
        id: i64,
        /// Display name when the playlist was opened.
        name: String,
    },
    Folder(PathBuf),
}

/// The height of one lyric row, used to compute the scroll target.
const LYRIC_ROW_HEIGHT: f32 = 30.0;

/// Short labels for the equalizer bands, in the same order as `utahime_audio::BAND_FREQUENCIES`.
const BAND_LABELS: [&str; BANDS] = [
    "32", "64", "125", "250", "500", "1k", "2k", "4k", "8k", "16k",
];

/// The sleep timer choices, in minutes; `None` turns it off.
const SLEEP_OPTIONS: [(Option<u16>, &str); 6] = [
    (None, "Off"),
    (Some(15), "15 minutes"),
    (Some(30), "30 minutes"),
    (Some(45), "45 minutes"),
    (Some(60), "60 minutes"),
    (Some(90), "90 minutes"),
];

/// An in-flight eased scroll of the lyrics list.
#[derive(Debug, Clone, Copy)]
struct LyricScroll {
    from: f32,
    to: f32,
    started: Instant,
}

/// Wakes the CPUI event loop from the library thread.
#[derive(Default)]
pub(crate) struct WakeHandle {
    waker: Mutex<Option<Waker>>,
}

impl WakeHandle {
    pub(crate) fn set(&self, waker: Waker) {
        let mut slot = self.waker.lock().unwrap_or_else(|error| error.into_inner());
        *slot = Some(waker);
    }
}

impl Wake for WakeHandle {
    fn wake(&self) {
        let slot = self.waker.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(waker) = slot.as_ref() {
            waker.wake();
        }
    }
}

/// The application state.
pub struct Utahime {
    player: Player,
    library: LibraryHandle,
    index: Library,
    wake: Arc<WakeHandle>,
    covers: CoverLoader,

    view: View,
    drill: Option<Group>,
    songs: Vec<Track>,
    favourites: Vec<Track>,
    favourite_ids: HashSet<i64>,
    drill_tracks: Vec<Track>,
    artists: Vec<String>,
    albums: Vec<String>,
    genres: Vec<String>,
    playlists: Vec<Playlist>,
    playlist_choice: i64,
    new_playlist: String,
    folders: Vec<PathBuf>,
    search: String,
    /// Indices into the active list that match the search.
    visible: Vec<usize>,
    selected: Option<usize>,

    queue: Queue,
    now_playing: Option<Track>,
    state: PlayerState,
    position_ms: u64,
    duration_ms: u64,
    seek_ms: f64,
    volume: f32,
    last_seek: Instant,
    /// Last time the playback position was written to the index.
    last_saved: Instant,
    /// The tone, stereo, and speed settings sent to the player.
    dsp: DspSettings,
    /// The preset the curve came from, or `None` once a band was moved by hand.
    equalizer_preset: Option<EqualizerPreset>,
    /// The preset choices shown in the sound sheet.
    preset_options: Vec<(Option<EqualizerPreset>, &'static str)>,
    /// When the sleep timer pauses playback, if it is set.
    sleep_deadline: Option<Instant>,
    /// The sleep timer choice shown in the sound sheet.
    sleep_minutes: Option<u16>,

    lyrics: LyricsLoader,
    show_lyrics: bool,
    /// The line that was highlighted last frame, used to scroll only on a change.
    lyric_line: Option<usize>,
    /// The eased scroll in progress, if any.
    lyric_scroll: Option<LyricScroll>,
    palette: Palette,
    /// The album the palette belongs to, so late cover results can be matched.
    palette_album: Option<String>,
    applied_theme: Option<(u32, u32)>,
    notifications: Option<Notifications>,
    /// Set once the session has no notification service, so it is not retried.
    notifications_off: bool,
    /// The track whose notification has not been sent yet.
    pending_notification: Option<Track>,
    /// The OS media controls, once connected.
    media: Option<MediaSession>,
    /// Set once connecting failed, so it is not retried every frame.
    media_off: bool,

    scan_status: Option<String>,
    message: Option<String>,
    notice: Option<String>,
    confirm_delete: Option<i64>,
    confirm_remove_folder: Option<PathBuf>,
}

impl Utahime {
    /// Opens the index and starts the background workers.
    pub fn new() -> anyhow::Result<Self> {
        let db_path = database_path()?;
        let index = Library::open(&db_path)
            .with_context(|| format!("could not open the library at {}", db_path.display()))?;
        let wake = Arc::new(WakeHandle::default());
        let library = LibraryHandle::spawn(db_path, wake.clone())
            .context("could not start the library worker")?;
        let mut app = Self {
            player: Player::spawn(),
            library,
            index,
            wake,
            covers: CoverLoader::new(),
            view: View::Songs,
            drill: None,
            songs: Vec::new(),
            favourites: Vec::new(),
            favourite_ids: HashSet::new(),
            drill_tracks: Vec::new(),
            artists: Vec::new(),
            albums: Vec::new(),
            genres: Vec::new(),
            playlists: Vec::new(),
            playlist_choice: 0,
            new_playlist: String::new(),
            folders: Vec::new(),
            search: String::new(),
            visible: Vec::new(),
            selected: None,
            queue: Queue::empty(),
            now_playing: None,
            state: PlayerState::Stopped,
            position_ms: 0,
            duration_ms: 0,
            seek_ms: 0.0,
            volume: 1.0,
            last_seek: Instant::now() - Duration::from_secs(1),
            last_saved: Instant::now(),
            dsp: DspSettings::default(),
            equalizer_preset: Some(EqualizerPreset::Flat),
            preset_options: preset_options(),
            sleep_deadline: None,
            sleep_minutes: None,
            lyrics: LyricsLoader::new(),
            show_lyrics: false,
            lyric_line: None,
            lyric_scroll: None,
            palette: Palette::fallback(),
            palette_album: None,
            applied_theme: None,
            notifications: None,
            notifications_off: false,
            pending_notification: None,
            media: None,
            media_off: false,
            scan_status: None,
            message: None,
            notice: None,
            confirm_delete: None,
            confirm_remove_folder: None,
        };
        app.refresh();
        app.restore_last_played();
        Ok(app)
    }

    /// Restores the track and position saved by the previous session.
    fn restore_last_played(&mut self) {
        let Ok(Some(saved)) = self.index.last_played() else {
            return;
        };
        let Some((index, position_ms)) = resume_candidate(&saved, &self.songs) else {
            return;
        };
        let track = self.songs[index].clone();
        self.queue.reset(self.songs.clone(), index);
        self.adopt_track(&track);
        self.player.set_volume(self.volume);
        self.player.set_dsp(self.dsp);
        self.player.play(track.path.clone());
        self.player.seek(position_ms);
        self.position_ms = position_ms;
        self.seek_ms = position_ms as f64;
        self.refresh_next();
        self.last_saved = Instant::now();
    }

    /// Persists the position while playing, throttled to a few writes a minute.
    fn save_last_played(&mut self, force: bool) {
        if self.state != PlayerState::Playing && !force {
            return;
        }
        if !force && self.last_saved.elapsed() < Duration::from_secs(3) {
            return;
        }
        let Some(track) = self.now_playing.as_ref() else {
            return;
        };
        self.last_saved = Instant::now();
        self.library.save_last_played(&track.path, self.position_ms);
    }

    /// Reloads browse data from the index. Runs after a scan or a removal.
    fn refresh(&mut self) {
        match self.index.all_tracks() {
            Ok(tracks) => self.songs = tracks,
            Err(error) => self.report(error.to_string()),
        }
        self.favourites = self.index.favourites().unwrap_or_default();
        self.favourite_ids = self.index.favourite_ids().unwrap_or_default();
        self.artists = self.index.artists().unwrap_or_default();
        self.albums = self.index.albums().unwrap_or_default();
        self.genres = self.index.genres().unwrap_or_default();
        self.playlists = self.index.playlists().unwrap_or_default();
        if !self
            .playlists
            .iter()
            .any(|playlist| playlist.id == self.playlist_choice)
        {
            self.playlist_choice = self.playlists.first().map_or(0, |playlist| playlist.id);
        }
        self.folders = self.index.folders().unwrap_or_default();
        self.reload_drill();
        self.rebuild_visible();
    }

    fn reload_drill(&mut self) {
        self.drill_tracks.clear();
        let Some(group) = self.drill.clone() else {
            return;
        };
        let result = match group {
            Group::Artist(name) => self.index.tracks_by_artist(&name),
            Group::Album(name) => self.index.tracks_by_album(&name),
            Group::Genre(name) => self.index.tracks_by_genre(&name),
            Group::Playlist { id, .. } => self.index.playlist_tracks(id),
            Group::Folder(path) => self.index.tracks_in_folder(&path),
        };
        match result {
            Ok(tracks) => self.drill_tracks = tracks,
            Err(error) => self.report(error.to_string()),
        }
    }

    fn base_tracks(&self) -> &[Track] {
        if self.drill.is_some() {
            &self.drill_tracks
        } else if self.view == View::Favourites {
            &self.favourites
        } else {
            &self.songs
        }
    }

    /// Recomputes which rows match the search box.
    fn rebuild_visible(&mut self) {
        let needle = self.search.trim().to_lowercase();
        let mut visible = Vec::new();
        for (index, track) in self.base_tracks().iter().enumerate() {
            let matches = needle.is_empty()
                || track.title.to_lowercase().contains(&needle)
                || track.artist.to_lowercase().contains(&needle)
                || track.album.to_lowercase().contains(&needle);
            if matches {
                visible.push(index);
            }
        }
        self.visible = visible;
        self.selected = None;
    }

    fn open_group(&mut self, group: Group) {
        self.drill = Some(group);
        self.search.clear();
        self.reload_drill();
        self.rebuild_visible();
    }

    fn close_group(&mut self) {
        self.drill = None;
        self.confirm_delete = None;
        self.search.clear();
        self.drill_tracks.clear();
        self.rebuild_visible();
    }

    /// Plays the row at `base_index` from the currently visible list.
    fn play_base_index(&mut self, base_index: usize) {
        let Some(position) = self.visible.iter().position(|&index| index == base_index) else {
            return;
        };
        let tracks: Vec<Track> = self
            .visible
            .iter()
            .filter_map(|&index| self.base_tracks().get(index).cloned())
            .collect();
        if tracks.is_empty() {
            return;
        }
        self.queue.reset(tracks, position);
        self.start_current();
    }

    fn start_current(&mut self) {
        if let Some(track) = self.queue.current().cloned() {
            self.start(track);
        }
    }

    fn start(&mut self, track: Track) {
        self.save_last_played(true);
        self.adopt_track(&track);
        self.player.set_volume(self.volume);
        self.player.set_dsp(self.dsp);
        self.player.play(track.path);
        self.refresh_next();
    }

    /// Updates the interface for `track` without asking the player to start it.
    ///
    /// The engine calls this path when it crosses into the preloaded next file on its own.
    fn adopt_track(&mut self, track: &Track) {
        self.covers.request(&track.path);
        self.lyrics.show(&track.path);
        self.lyric_line = None;
        self.lyric_scroll = None;
        self.select_palette(&track.album);
        self.now_playing = Some(track.clone());
        self.pending_notification = Some(track.clone());
        self.position_ms = 0;
        self.duration_ms = track.duration_ms;
        self.seek_ms = 0.0;
        self.last_seek = Instant::now() - Duration::from_secs(1);
        self.state = PlayerState::Playing;
    }

    /// Tells the engine which file follows, so it can start it without a gap.
    fn refresh_next(&self) {
        self.player
            .set_next(self.queue.peek_next(true).map(|track| track.path.clone()));
    }

    /// Sends the current sound settings to the playback thread.
    fn apply_dsp(&mut self) {
        self.player.set_dsp(self.dsp);
    }

    /// Uses the cached palette for `album`, or the fallback until its cover is read.
    fn select_palette(&mut self, album: &str) {
        self.palette_album = Some(album.to_owned());
        self.palette = self
            .index
            .palette(album)
            .ok()
            .flatten()
            .unwrap_or_else(Palette::fallback);
    }

    fn advance(&mut self, auto: bool) {
        if let Some(track) = self.queue.next(auto).cloned() {
            self.start(track);
        } else {
            self.now_playing = None;
            self.state = PlayerState::Stopped;
            self.position_ms = 0;
            self.duration_ms = 0;
            self.seek_ms = 0.0;
            self.lyrics.clear();
            self.lyric_line = None;
            self.lyric_scroll = None;
            self.palette = Palette::fallback();
            self.palette_album = None;
            self.pending_notification = None;
        }
    }

    fn go_back(&mut self) {
        // A media key's previous starts the current song over before moving on.
        if self.position_ms > 3_000 {
            self.seek_to(0);
        } else if let Some(track) = self.queue.prev().cloned() {
            self.start(track);
        }
    }

    fn toggle(&mut self) {
        match self.state {
            PlayerState::Playing => {
                self.player.pause();
                self.state = PlayerState::Paused;
            }
            PlayerState::Paused => {
                self.player.resume();
                self.state = PlayerState::Playing;
            }
            PlayerState::Stopped => {
                if self.now_playing.is_some() {
                    self.start_current();
                } else if let Some(track) = self.queue.current().cloned() {
                    self.start(track);
                }
            }
        }
    }

    fn pause(&mut self) {
        if self.state == PlayerState::Playing {
            self.save_last_played(true);
            self.player.pause();
            self.state = PlayerState::Paused;
        }
    }

    fn resume(&mut self) {
        match self.state {
            PlayerState::Paused => {
                self.player.resume();
                self.state = PlayerState::Playing;
            }
            PlayerState::Stopped => self.toggle(),
            PlayerState::Playing => {}
        }
    }

    /// Stops playback but keeps the current track loaded, so play resumes it.
    fn stop(&mut self) {
        if self.state != PlayerState::Stopped {
            self.save_last_played(true);
            self.player.pause();
            self.player.seek(0);
            self.position_ms = 0;
            self.seek_ms = 0.0;
            self.state = PlayerState::Paused;
        }
    }

    /// Moves the play position by an offset, clamped to the track.
    fn seek_by(&mut self, forward: bool, milliseconds: u64) {
        let duration = self.duration_ms;
        let target = if forward {
            self.position_ms.saturating_add(milliseconds)
        } else {
            self.position_ms.saturating_sub(milliseconds)
        };
        let target = if duration > 0 {
            target.min(duration)
        } else {
            target
        };
        self.seek_to(target);
    }

    fn seek_to(&mut self, position_ms: u64) {
        self.last_seek = Instant::now();
        self.position_ms = position_ms;
        self.seek_ms = position_ms as f64;
        self.player.seek(position_ms);
    }

    fn report(&mut self, message: impl Into<String>) {
        self.message = Some(message.into());
        self.notice = None;
    }

    fn notify(&mut self, message: impl Into<String>) {
        self.notice = Some(message.into());
        self.message = None;
    }

    /// Flips the favourite mark, updating the icon before the worker confirms.
    fn toggle_favourite(&mut self, track: TrackId, title: &str) {
        let favourite = !self.favourite_ids.contains(&track.0);
        if favourite {
            self.favourite_ids.insert(track.0);
            self.notify(format!("Added “{title}” to Liked Songs"));
        } else {
            self.favourite_ids.remove(&track.0);
            self.notify(format!("Removed “{title}” from Liked Songs"));
        }
        self.library.set_favourite(track, favourite);
    }

    /// Applies palettes that finished loading with their covers.
    fn accept_palettes(&mut self) {
        for (path, palette) in self.covers.take_palettes() {
            let Some(track) = self.now_playing.as_ref() else {
                continue;
            };
            if track.path != path || self.palette_album.as_deref() != Some(&track.album) {
                continue;
            }
            self.palette = palette;
            if track.album != UNKNOWN_ALBUM {
                self.library.save_palette(track.album.clone(), palette);
            }
        }
    }

    /// Drains player and library events. Never blocks.
    fn poll(&mut self) {
        for event in self.player.drain() {
            match event {
                PlayerEvent::TrackStarted { duration_ms, .. } => {
                    if duration_ms > 0 {
                        self.duration_ms = duration_ms;
                    }
                }
                PlayerEvent::TrackEnded { .. } => self.advance(true),
                PlayerEvent::TrackAdvanced { duration_ms, .. } => {
                    if let Some(track) = self.queue.next(true).cloned() {
                        self.adopt_track(&track);
                        if duration_ms > 0 {
                            self.duration_ms = duration_ms;
                        }
                        self.refresh_next();
                    }
                }
                PlayerEvent::PositionChanged {
                    position_ms,
                    duration_ms,
                } => {
                    self.position_ms = position_ms;
                    if duration_ms > 0 {
                        self.duration_ms = duration_ms;
                    }
                    if self.last_seek.elapsed() > Duration::from_millis(250) {
                        self.seek_ms = position_ms as f64;
                    }
                }
                PlayerEvent::StateChanged(state) => self.state = state,
                PlayerEvent::VolumeChanged(value) => {
                    self.volume = f32::from(value) / 1_000.0;
                }
                PlayerEvent::Error(error) => self.report(error),
            }
        }
        self.save_last_played(false);

        for event in self.library.drain() {
            match event {
                LibraryEvent::ScanStarted(root) => {
                    self.message = None;
                    self.notice = None;
                    self.scan_status = Some(format!("Scanning {}…", display_name(&root)));
                }
                LibraryEvent::ScanFinished { report, error } => {
                    if let Some(error) = error {
                        self.scan_status = None;
                        self.report(error);
                    } else {
                        self.scan_status = Some(format!(
                            "{} files · {} new · {} updated · {} removed",
                            report.files, report.added, report.updated, report.removed
                        ));
                    }
                }
                LibraryEvent::LibraryChanged
                | LibraryEvent::PlaylistsChanged
                | LibraryEvent::FavouritesChanged => self.refresh(),
                LibraryEvent::FolderRemoved { path, removed } => {
                    self.scan_status = Some(format!(
                        "Removed {} ({} tracks)",
                        display_name(&path),
                        removed
                    ));
                }
                LibraryEvent::Error(error) => self.report(error),
            }
        }

        self.covers.poll();
        self.accept_palettes();
        self.lyrics.poll();
    }

    /// Applies day and night themes tinted by the current palette when it changes.
    fn apply_theme(&mut self, ui: &mut Ui<'_>) {
        let key = (self.palette.dominant.to_hex(), self.palette.accent.to_hex());
        if self.applied_theme == Some(key) {
            return;
        }
        ui.set_themes(
            palette_theme(&self.palette, false),
            palette_theme(&self.palette, true),
        );
        self.applied_theme = Some(key);
    }

    /// Shows a track-change notification when the window is in the background.
    fn service_notifications(&mut self, ui: &mut Ui<'_>) {
        let pending = self.pending_notification.take();
        if self.notifications.is_none() && !self.notifications_off && pending.is_some() {
            match Notifications::new("Utahime", ui.waker()) {
                Ok(notifications) => self.notifications = Some(notifications),
                Err(error) => {
                    tracing::info!(%error, "system notifications are unavailable");
                    self.notifications_off = true;
                }
            }
        }
        let Some(notifications) = self.notifications.as_ref() else {
            return;
        };
        for key in notifications.clicked() {
            if key == "now-playing" {
                ui.focus_window();
            }
        }
        let Some(track) = pending else {
            return;
        };
        if ui.window_focused() {
            return;
        }
        let sent = notifications.send("now-playing", track_notification(&track));
        if let Err(error) = sent {
            tracing::warn!(%error, "could not show a track notification");
            self.notifications = None;
            self.notifications_off = true;
        }
    }

    /// Connects the OS media controls once, applies their requests, and publishes the state.
    fn service_media(&mut self, ui: &mut Ui<'_>) {
        if self.media.is_none() && !self.media_off {
            match MediaSession::connect(Arc::clone(&self.wake)) {
                Ok(media) => self.media = Some(media),
                Err(error) => {
                    tracing::info!(%error, "OS media controls are unavailable");
                    self.media_off = true;
                }
            }
        }
        let commands = match self.media.as_ref() {
            Some(media) => media.events(),
            None => return,
        };
        for command in commands {
            match command {
                MediaCommand::Play => self.resume(),
                MediaCommand::Pause => self.pause(),
                MediaCommand::Toggle => self.toggle(),
                MediaCommand::Next => self.advance(false),
                MediaCommand::Previous => self.go_back(),
                MediaCommand::Stop => self.stop(),
                MediaCommand::SeekBy {
                    forward,
                    milliseconds,
                } => self.seek_by(forward, milliseconds),
                MediaCommand::SeekTo(position) => self.seek_to(position),
                MediaCommand::Volume(volume) => {
                    self.volume = volume.clamp(0.0, 1.0);
                    self.player.set_volume(self.volume);
                }
                MediaCommand::Raise => ui.focus_window(),
                MediaCommand::Quit => ui.quit(),
            }
        }
        let Some(media) = self.media.as_mut() else {
            return;
        };
        let published = media.publish(
            self.now_playing.as_ref(),
            self.state,
            self.position_ms,
            self.volume,
        );
        if let Err(error) = published {
            tracing::warn!(%error, "could not update the OS media controls");
            self.media = None;
            self.media_off = true;
        }
    }

    /// Pauses playback when the sleep timer runs out.
    fn service_sleep_timer(&mut self) {
        let Some(deadline) = self.sleep_deadline else {
            return;
        };
        if Instant::now() < deadline {
            return;
        }
        self.sleep_deadline = None;
        self.sleep_minutes = None;
        if self.state == PlayerState::Playing {
            self.pause();
            self.notify("Sleep timer paused playback");
        }
    }

    fn sidebar(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        ui.column()
            .w(188)
            .h_fill()
            .p(8)
            .gap(2)
            .bg(theme.muted)
            .children(|ui| {
                ui.sidebar_label("Library");
                if ui
                    .sidebar_item(&mut self.view, View::Songs, "Songs")
                    .icon(IconName::Music)
                    .clicked()
                {
                    self.close_group();
                }
                if ui
                    .sidebar_item(&mut self.view, View::Favourites, LIKED_SONGS_NAME)
                    .icon(IconName::Heart)
                    .clicked()
                {
                    self.close_group();
                }
                if ui
                    .sidebar_item(&mut self.view, View::Artists, "Artists")
                    .icon(IconName::User)
                    .clicked()
                {
                    self.close_group();
                }
                if ui
                    .sidebar_item(&mut self.view, View::Albums, "Albums")
                    .icon(IconName::Headphones)
                    .clicked()
                {
                    self.close_group();
                }
                if ui
                    .sidebar_item(&mut self.view, View::Genres, "Genres")
                    .icon(IconName::Tag)
                    .clicked()
                {
                    self.close_group();
                }
                if ui
                    .sidebar_item(&mut self.view, View::Playlists, "Playlists")
                    .icon(IconName::List)
                    .clicked()
                {
                    self.close_group();
                }
                if ui
                    .sidebar_item(&mut self.view, View::Folders, "Folders")
                    .icon(IconName::Folder)
                    .clicked()
                {
                    self.close_group();
                }
                ui.spacer();
                ui.text("Local files only").text_sm().muted();
            });
    }

    fn top_bar(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        ui.row()
            .w_fill()
            .px(16)
            .py(10)
            .gap(12)
            .items_center()
            .children(|ui| {
                ui.heading("Utahime");
                if let Some(status) = &self.scan_status {
                    ui.text(status).text_sm().muted().truncate();
                }
                ui.spacer();
                if let Some(message) = &self.message {
                    ui.text(message)
                        .text_sm()
                        .text_color(theme.danger)
                        .truncate();
                }
                if let Some(notice) = &self.notice {
                    ui.text(notice)
                        .text_sm()
                        .text_color(theme.accent)
                        .truncate();
                }
                if ui
                    .button("Sound")
                    .icon(IconName::Settings)
                    .small()
                    .ghost()
                    .icon_only()
                    .tooltip("Equalizer, tone, speed, and sleep timer")
                    .clicked()
                {
                    ui.open_dialog("sound");
                }
                let lyrics = ui
                    .button("Lyrics")
                    .icon(IconName::Highlight)
                    .small()
                    .ghost()
                    .tooltip(if self.show_lyrics {
                        "Hide the lyrics panel"
                    } else {
                        "Show the lyrics panel"
                    });
                let lyrics = if self.show_lyrics {
                    lyrics.primary()
                } else {
                    lyrics
                };
                if lyrics.clicked() {
                    self.show_lyrics = !self.show_lyrics;
                    if self.show_lyrics {
                        self.lyric_line = None;
                        self.lyric_scroll = None;
                    }
                }
                if ui
                    .button("Add folder")
                    .icon(IconName::Plus)
                    .primary()
                    .clicked()
                {
                    ui.show_file_dialog(
                        "add-folder",
                        FileDialog::open_folder().title("Add a music folder"),
                    );
                }
            });
        if let Some(paths) = ui.file_dialog_result("add-folder") {
            for path in paths {
                self.library.scan(path.clone());
            }
            self.message = None;
        }
    }

    fn content(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        ui.column()
            .fill()
            .p(16)
            .gap(12)
            .children(|ui| match self.view {
                View::Songs => {
                    if self.drill.is_some() {
                        self.drill_header(ui, "Songs");
                    } else {
                        let count = self.songs.len();
                        self.header(ui, "Songs", count, "Search songs");
                    }
                    self.track_list(ui);
                }
                View::Favourites => {
                    let count = self.favourites.len();
                    self.header(ui, LIKED_SONGS_NAME, count, "Search Liked Songs");
                    self.track_list(ui);
                }
                View::Artists => {
                    if self.drill.is_some() {
                        self.drill_header(ui, "Artists");
                        self.track_list(ui);
                    } else {
                        let count = self.artists.len();
                        self.header(ui, "Artists", count, "");
                        let names = self.artists.clone();
                        let mut open = None;
                        ui.list(names.len()).row_height(38).fill().show(|ui, row| {
                            let name = &names[row];
                            if group_row(ui, &theme, IconName::User, name, "") {
                                open = Some(Group::Artist(name.clone()));
                            }
                        });
                        if let Some(group) = open {
                            self.open_group(group);
                        }
                    }
                }
                View::Albums => {
                    if self.drill.is_some() {
                        self.drill_header(ui, "Albums");
                        self.track_list(ui);
                    } else {
                        let count = self.albums.len();
                        self.header(ui, "Albums", count, "");
                        let names = self.albums.clone();
                        let mut open = None;
                        ui.list(names.len()).row_height(38).fill().show(|ui, row| {
                            let name = &names[row];
                            if group_row(ui, &theme, IconName::Headphones, name, "") {
                                open = Some(Group::Album(name.clone()));
                            }
                        });
                        if let Some(group) = open {
                            self.open_group(group);
                        }
                    }
                }
                View::Genres => {
                    if self.drill.is_some() {
                        self.drill_header(ui, "Genres");
                        self.track_list(ui);
                    } else {
                        let count = self.genres.len();
                        self.header(ui, "Genres", count, "");
                        let names = self.genres.clone();
                        let mut open = None;
                        ui.list(names.len()).row_height(38).fill().show(|ui, row| {
                            let name = &names[row];
                            if group_row(ui, &theme, IconName::Tag, name, "") {
                                open = Some(Group::Genre(name.clone()));
                            }
                        });
                        if let Some(group) = open {
                            self.open_group(group);
                        }
                    }
                }
                View::Playlists => {
                    if self.drill.is_some() {
                        self.drill_header(ui, "Playlists");
                        self.track_list(ui);
                    } else {
                        self.playlists_page(ui);
                    }
                }
                View::Folders => {
                    if self.drill.is_some() {
                        self.drill_header(ui, "Folders");
                        self.track_list(ui);
                    } else {
                        let count = self.folders.len();
                        self.header(ui, "Folders", count, "");
                        let folders = self.folders.clone();
                        let confirming = self.confirm_remove_folder.clone();
                        let mut open = None;
                        let mut remove = None;
                        ui.list(folders.len())
                            .row_height(46)
                            .fill()
                            .show(|ui, row| {
                                let path = &folders[row];
                                let name = display_name(path);
                                let parent = path
                                    .parent()
                                    .map(|parent| parent.display().to_string())
                                    .unwrap_or_default();
                                let confirming_this = confirming.as_ref() == Some(path);
                                let (remove_clicked, response) = ui
                                    .row()
                                    .fill()
                                    .px(10)
                                    .gap(10)
                                    .items_center()
                                    .rounded(6)
                                    .hover(|style| {
                                        style.bg(theme.background.mix(theme.foreground, 0.05))
                                    })
                                    .children_with_response(|ui| {
                                        ui.icon(IconName::Folder)
                                            .size(18)
                                            .text_color(theme.muted_foreground);
                                        ui.column().w_fill().gap(1).children(|ui| {
                                            ui.text(&name).w_fill().truncate().font_medium();
                                            ui.text(&parent).text_sm().muted().w_fill().truncate();
                                        });
                                        ui.button("Remove folder")
                                            .icon(IconName::Trash)
                                            .small()
                                            .ghost()
                                            .icon_only()
                                            .tooltip(if confirming_this {
                                                "Press again to remove it from the library"
                                            } else {
                                                "Remove this folder from the library"
                                            })
                                            .clicked()
                                    });
                                if remove_clicked {
                                    remove = Some(path.clone());
                                } else if response.clicked() || response.double_clicked() {
                                    open = Some(Group::Folder(path.clone()));
                                }
                            });
                        if let Some(group) = open {
                            self.open_group(group);
                        }
                        if let Some(path) = remove {
                            if self.confirm_remove_folder.as_ref() == Some(&path) {
                                self.library.remove_folder(path);
                                self.confirm_remove_folder = None;
                                self.notify("Removing the folder from the library…");
                            } else {
                                self.confirm_remove_folder = Some(path);
                                self.notify(
                                    "Press the bin again to remove the folder from the library. \
                                     Files stay on disk.",
                                );
                            }
                        }
                    }
                }
            });
    }

    fn header(&mut self, ui: &mut Ui<'_>, title: &str, count: usize, search_hint: &str) {
        ui.row().w_fill().gap(12).items_center().children(|ui| {
            ui.heading(title);
            ui.text(count_label(count)).text_sm().muted();
            ui.spacer();
            if !search_hint.is_empty()
                && ui
                    .text_input(&mut self.search)
                    .placeholder(search_hint)
                    .w(240)
                    .changed()
            {
                self.rebuild_visible();
            }
        });
        if self.visible.is_empty() && !self.songs.is_empty() && !self.search.trim().is_empty() {
            ui.text("No tracks match the search.").muted();
        }
    }

    fn drill_header(&mut self, ui: &mut Ui<'_>, fallback: &str) {
        let title = match &self.drill {
            Some(Group::Artist(name)) | Some(Group::Album(name)) | Some(Group::Genre(name)) => {
                name.clone()
            }
            Some(Group::Playlist { name, .. }) => name.clone(),
            Some(Group::Folder(path)) => display_name(path),
            None => fallback.to_owned(),
        };
        let section = match &self.drill {
            Some(Group::Artist(_)) => "Artists",
            Some(Group::Album(_)) => "Albums",
            Some(Group::Genre(_)) => "Genres",
            Some(Group::Playlist { .. }) => "Playlists",
            Some(Group::Folder(_)) => "Folders",
            None => fallback,
        };
        let playlist = match &self.drill {
            Some(Group::Playlist { id, name }) => Some((*id, name.clone())),
            _ => None,
        };
        ui.row().w_fill().gap(12).items_center().children(|ui| {
            if ui
                .button(section)
                .icon(IconName::ChevronLeft)
                .ghost()
                .clicked()
            {
                self.close_group();
            }
            ui.heading(&title);
            let count = self.drill_tracks.len();
            ui.text(count_label(count)).text_sm().muted();
            ui.spacer();
            if ui
                .button("Play all")
                .icon(IconName::Play)
                .primary()
                .clicked()
            {
                self.close_search_and_play_all();
            }
            if let Some((id, name)) = &playlist {
                let label = if self.confirm_delete == Some(*id) {
                    "Confirm delete"
                } else {
                    "Delete"
                };
                if ui
                    .button(label)
                    .icon(IconName::Trash)
                    .small()
                    .ghost()
                    .clicked()
                {
                    if self.confirm_delete == Some(*id) {
                        self.library.remove_playlist(*id);
                        self.notify(format!("Deleted “{name}”"));
                        self.close_group();
                    } else {
                        self.confirm_delete = Some(*id);
                    }
                }
            }
        });
    }

    fn close_search_and_play_all(&mut self) {
        self.search.clear();
        self.rebuild_visible();
        if let Some(&first) = self.visible.first() {
            self.play_base_index(first);
        }
    }

    /// The playlist tracks are appended to, when the choice still exists.
    fn playlist_target(&self) -> Option<i64> {
        self.playlists
            .iter()
            .any(|playlist| playlist.id == self.playlist_choice)
            .then_some(self.playlist_choice)
    }

    /// A compact playlist chooser shown above any track list.
    fn playlist_bar(&mut self, ui: &mut Ui<'_>) {
        if self.playlists.is_empty() {
            return;
        }
        let options: Vec<(i64, String)> = self
            .playlists
            .iter()
            .map(|playlist| (playlist.id, playlist.name.clone()))
            .collect();
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            ui.text("Add tracks to").text_sm().muted();
            ui.select(&mut self.playlist_choice, &options)
                .small()
                .w(180);
            ui.text("then press + on a row.").text_sm().muted();
        });
    }

    /// The list of playlists, with creation and a play shortcut.
    fn playlists_page(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        ui.row().w_fill().gap(12).items_center().children(|ui| {
            ui.heading("Playlists");
            let count = self.playlists.len();
            ui.text(playlist_count_label(count)).text_sm().muted();
            ui.spacer();
            ui.text_input(&mut self.new_playlist)
                .placeholder("New playlist name")
                .w(220);
        });

        let mut create = false;
        ui.row().w_fill().gap(8).items_center().children(|ui| {
            if ui
                .button("Create playlist")
                .icon(IconName::Plus)
                .primary()
                .clicked()
            {
                create = true;
            }
            ui.text("Choose a playlist above a track list to add songs to it.")
                .text_sm()
                .muted();
        });
        if create {
            let name = self.new_playlist.trim().to_owned();
            if name.is_empty() {
                self.report("A playlist needs a name.");
            } else {
                self.library.create_playlist(name.clone());
                self.new_playlist.clear();
                self.notify(format!("Created “{name}”"));
            }
        }

        if self.playlists.is_empty() {
            ui.text("No playlists yet.")
                .muted()
                .w_fill()
                .text_align(Align::Start);
            return;
        }

        let playlists = self.playlists.clone();
        let mut open = None;
        let mut play = None;
        ui.list(playlists.len())
            .row_height(46)
            .fill()
            .show(|ui, row| {
                let playlist = &playlists[row];
                let (start, response) = ui
                    .row()
                    .fill()
                    .px(10)
                    .gap(10)
                    .items_center()
                    .rounded(6)
                    .hover(|style| style.bg(theme.background.mix(theme.foreground, 0.05)))
                    .children_with_response(|ui| {
                        ui.icon(IconName::List)
                            .size(18)
                            .text_color(theme.muted_foreground);
                        ui.column().w_fill().gap(1).children(|ui| {
                            ui.text(&playlist.name).w_fill().truncate().font_medium();
                            ui.text(count_label(playlist.track_count)).text_sm().muted();
                        });
                        ui.button("Play")
                            .icon(IconName::Play)
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip("Play this playlist")
                            .clicked()
                    });
                if start {
                    play = Some(playlist.id);
                } else if response.clicked() || response.double_clicked() {
                    open = Some((playlist.id, playlist.name.clone()));
                }
            });

        if let Some(id) = play {
            match self.index.playlist_tracks(id) {
                Ok(tracks) if !tracks.is_empty() => {
                    self.queue.reset(tracks, 0);
                    self.start_current();
                }
                Ok(_) => self.report("This playlist has no tracks yet."),
                Err(error) => self.report(error.to_string()),
            }
        }
        if let Some((id, name)) = open {
            self.open_group(Group::Playlist { id, name });
        }
    }

    /// Draws the active track list and applies clicks after the rows are declared.
    fn track_list(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        if self.visible.is_empty() {
            let no_music = self.songs.is_empty();
            let favourites = self.view == View::Favourites && self.drill.is_none();
            ui.column()
                .fill()
                .items_center()
                .justify_center()
                .gap(8)
                .children(|ui| {
                    ui.icon(if favourites {
                        IconName::Heart
                    } else {
                        IconName::Music
                    })
                    .size(44)
                    .text_color(theme.muted_foreground);
                    ui.heading(if no_music {
                        "No music yet"
                    } else if self.search.trim().is_empty() && favourites {
                        "No favourites yet"
                    } else if self.search.trim().is_empty() {
                        "Nothing here"
                    } else {
                        "No matches"
                    });
                    if no_music {
                        ui.text("Add a folder to start building your library.")
                            .muted();
                        if ui
                            .button("Add folder")
                            .icon(IconName::Plus)
                            .primary()
                            .clicked()
                        {
                            ui.show_file_dialog(
                                "add-folder",
                                FileDialog::open_folder().title("Add a music folder"),
                            );
                        }
                    } else if favourites && self.search.trim().is_empty() {
                        ui.text("Press the heart on a song to keep it here.")
                            .muted();
                    }
                });
            return;
        }

        self.playlist_bar(ui);

        let target = self.playlist_target();
        let target_name = target.and_then(|id| {
            self.playlists
                .iter()
                .find(|playlist| playlist.id == id)
                .map(|playlist| playlist.name.clone())
        });
        let remove_from = match &self.drill {
            Some(Group::Playlist { id, .. }) => Some(*id),
            _ => None,
        };
        let current_id = self.now_playing.as_ref().map(|track| track.id);
        let favourite_ids = &self.favourite_ids;
        let selected = self.selected;
        let base = self.base_tracks();
        let visible = &self.visible;
        let mut hit: Option<(usize, bool)> = None;
        let mut favourite: Option<(TrackId, String)> = None;
        let mut add: Option<(TrackId, String)> = None;
        let mut remove: Option<(TrackId, String)> = None;
        ui.list(visible.len())
            .row_height(44)
            .fill()
            .show(|ui, row| {
                let base_index = visible[row];
                let track = &base[base_index];
                let is_current = current_id == Some(track.id);
                let is_favourite = favourite_ids.contains(&track.id.0);
                let is_selected = selected == Some(base_index);
                let background = if is_current {
                    theme.background.mix(theme.accent, 0.16)
                } else if is_selected {
                    theme.background.mix(theme.accent, 0.09)
                } else {
                    theme.background
                };
                let ((play, favourite_clicked, add_clicked, remove_clicked), response) = ui
                    .row()
                    .fill()
                    .px(10)
                    .gap(10)
                    .items_center()
                    .rounded(6)
                    .bg(background)
                    .hover(|style| style.bg(theme.background.mix(theme.foreground, 0.05)))
                    .children_with_response(|ui| {
                        ui.icon(if is_current {
                            IconName::Volume
                        } else {
                            IconName::Music
                        })
                        .size(18)
                        .text_color(if is_current {
                            theme.accent
                        } else {
                            theme.muted_foreground
                        });
                        ui.column().w_fill().gap(1).children(|ui| {
                            ui.text(&track.title)
                                .w_fill()
                                .truncate()
                                .font_medium()
                                .text_color(if is_current {
                                    theme.accent
                                } else {
                                    theme.foreground
                                });
                            ui.text(format_args!("{} · {}", track.artist, track.album))
                                .text_sm()
                                .muted()
                                .w_fill()
                                .truncate();
                        });
                        ui.text(format_duration(track.duration_ms))
                            .text_sm()
                            .muted()
                            .w(56)
                            .text_align(Align::End);
                        let heart = ui
                            .button(if is_favourite {
                                "Remove from favourites"
                            } else {
                                "Add to favourites"
                            })
                            .icon(IconName::Heart)
                            .small()
                            .icon_only()
                            .tooltip(if is_favourite {
                                "Remove from favourites"
                            } else {
                                "Add to favourites"
                            });
                        let heart = if is_favourite {
                            heart.primary()
                        } else {
                            heart.ghost()
                        };
                        let favourite_clicked = heart.clicked();
                        let play_clicked = ui
                            .button("Play")
                            .icon(IconName::Play)
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip("Play from here")
                            .clicked();
                        let add_clicked = ui
                            .button("Add to playlist")
                            .icon(IconName::Plus)
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip("Add to the selected playlist")
                            .disabled(target.is_none())
                            .clicked();
                        let remove_clicked = if remove_from.is_some() {
                            ui.button("Remove from playlist")
                                .icon(IconName::Trash)
                                .small()
                                .ghost()
                                .icon_only()
                                .tooltip("Remove from this playlist")
                                .clicked()
                        } else {
                            false
                        };
                        (play_clicked, favourite_clicked, add_clicked, remove_clicked)
                    });
                if favourite_clicked {
                    favourite = Some((track.id, track.title.clone()));
                }
                if add_clicked {
                    add = Some((track.id, track.title.clone()));
                }
                if remove_clicked {
                    remove = Some((track.id, track.title.clone()));
                }
                if play || response.double_clicked() {
                    hit = Some((base_index, true));
                } else if response.clicked() {
                    hit = Some((base_index, false));
                }
            });

        if let Some((track, title)) = favourite {
            self.toggle_favourite(track, &title);
        }
        if let Some((track, title)) = add {
            match (target, target_name.as_deref()) {
                (Some(LIKED_SONGS_ID), _) => {
                    self.library.set_favourite(track, true);
                    self.favourite_ids.insert(track.0);
                    self.notify(format!("Added “{title}” to Liked Songs"));
                }
                (Some(playlist), Some(name)) => {
                    self.library.add_to_playlist(playlist, track);
                    self.notify(format!("Added “{title}” to “{name}”"));
                }
                _ => self.report("Choose a playlist first."),
            }
        }
        if let Some((track, title)) = remove
            && let Some(playlist) = remove_from
        {
            if playlist == LIKED_SONGS_ID {
                self.library.set_favourite(track, false);
                self.favourite_ids.remove(&track.0);
            } else {
                self.library.remove_from_playlist(playlist, track);
            }
            self.notify(format!("Removed “{title}” from the playlist"));
        }

        if let Some((base_index, play)) = hit {
            if play {
                self.play_base_index(base_index);
            } else {
                self.selected = Some(base_index);
            }
        }
    }

    /// The sidecar lyrics for the current track, with the active line highlighted.
    fn lyrics_panel(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        let track = self.now_playing.as_ref();
        let title = track.map(|track| track.title.clone());
        let artist = track.map(|track| track.artist.clone());
        let loading = self.lyrics.loading();
        let lyrics = self.lyrics.current();
        let position_ms = self.position_ms;
        let previous_line = self.lyric_line;
        let mut hide = false;
        let mut seek_to = None;
        let mut active_line = None;

        ui.column()
            .w(310)
            .h_fill()
            .p(14)
            .gap(10)
            .bg(theme.muted)
            .children(|ui| {
                ui.row().w_fill().items_center().children(|ui| {
                    ui.heading("Lyrics");
                    ui.spacer();
                    if ui
                        .button("Hide lyrics")
                        .icon(IconName::ChevronRight)
                        .small()
                        .ghost()
                        .icon_only()
                        .tooltip("Hide the lyrics panel")
                        .clicked()
                    {
                        hide = true;
                    }
                });

                let (Some(title), Some(artist)) = (title.as_ref(), artist.as_ref()) else {
                    ui.text("Nothing playing")
                        .muted()
                        .w_fill()
                        .text_align(Align::Start);
                    ui.text("Pick a song to see its lyrics.")
                        .text_sm()
                        .muted()
                        .w_fill()
                        .text_align(Align::Start);
                    return;
                };
                ui.column().w_fill().gap(1).children(|ui| {
                    ui.text(title).font_medium().w_fill().truncate();
                    ui.text(artist).text_sm().muted().w_fill().truncate();
                });

                let Some(lyrics) = lyrics else {
                    if loading {
                        ui.text("Loading lyrics…").muted();
                    } else {
                        ui.text("No lyrics file next to this track.")
                            .muted()
                            .w_fill()
                            .text_align(Align::Start);
                        ui.text("Add a .lrc or .txt file with the same name as the song.")
                            .text_sm()
                            .muted()
                            .w_fill()
                            .text_align(Align::Start);
                    }
                    return;
                };

                if !lyrics.synced {
                    ui.text("Unsynced lyrics")
                        .text_sm()
                        .muted()
                        .w_fill()
                        .text_align(Align::Start);
                }
                active_line = lyrics.line_at(position_ms);
                let list = ui
                    .list(lyrics.lines.len())
                    .row_height(LYRIC_ROW_HEIGHT)
                    .fill()
                    .show(|ui, row| {
                        let line = &lyrics.lines[row];
                        let is_active = active_line == Some(row);
                        let emphasis = if lyrics.synced {
                            ui.animate(("lyric", row), lyric_emphasis(active_line, row))
                        } else {
                            0.0
                        };
                        let color = theme.muted_foreground.mix(theme.foreground, emphasis);
                        let size = theme.font_size_sm + emphasis * 2.0;
                        let (_, response) = ui
                            .row()
                            .fill()
                            .px(6)
                            .items_center()
                            .rounded(4)
                            .hover(|style| style.bg(theme.background.mix(theme.foreground, 0.05)))
                            .children_with_response(|ui| {
                                if is_active && lyrics.synced && !line.words.is_empty() {
                                    let current = lyrics.word_at(row, position_ms);
                                    ui.rich_text::<()>(|text| {
                                        for (index, word) in line.words.iter().enumerate() {
                                            let sung =
                                                current.is_some_and(|current| index <= current);
                                            let run = text.text(word.text.as_str());
                                            if sung {
                                                run.text_color(theme.foreground)
                                                    .font_bold()
                                                    .bg(theme.accent.alpha(0.16));
                                            } else {
                                                run.text_color(theme.muted_foreground);
                                            }
                                        }
                                    })
                                    .w_fill()
                                    .truncate()
                                    .text_size(size)
                                    .text_color(color);
                                } else {
                                    let text = ui
                                        .text(if line.text.is_empty() {
                                            " "
                                        } else {
                                            line.text.as_str()
                                        })
                                        .w_fill()
                                        .truncate()
                                        .text_size(size)
                                        .text_color(color);
                                    if is_active {
                                        text.font_medium();
                                    }
                                }
                            });
                        if response.clicked() && lyrics.synced {
                            seek_to = Some(line.at_ms);
                        }
                    });

                if lyrics.synced
                    && active_line != previous_line
                    && let Some(active) = active_line
                {
                    if theme.motion <= 0.0 {
                        ui.scroll_to_row(&list, active);
                        self.lyric_scroll = None;
                    } else {
                        self.lyric_scroll = Some(LyricScroll {
                            from: ui.scroll_offset(&list),
                            to: lyric_scroll_target(active),
                            started: Instant::now(),
                        });
                    }
                }
                if let Some(scroll) = self.lyric_scroll {
                    let progress = (scroll.started.elapsed().as_secs_f32() / 0.22).clamp(0.0, 1.0);
                    let eased = 1.0 - (1.0 - progress).powi(3);
                    ui.set_scroll_offset(&list, scroll.from + (scroll.to - scroll.from) * eased);
                    if progress >= 1.0 {
                        self.lyric_scroll = None;
                    } else {
                        ui.request_repaint_after(Duration::from_millis(16));
                    }
                }
            });

        if hide {
            self.show_lyrics = false;
            self.lyric_line = None;
            self.lyric_scroll = None;
        } else if lyrics.is_some() {
            self.lyric_line = active_line;
        }
        if let Some(position) = seek_to {
            self.last_seek = Instant::now();
            self.position_ms = position;
            self.seek_ms = position as f64;
            self.player.seek(position);
        }
    }

    /// The equalizer, tone, speed, and sleep timer sheet.
    fn sound_sheet(&mut self, ui: &mut Ui<'_>) {
        ui.sheet("sound").title("Sound").size(420).children(|ui| {
            ui.scroll().fill().children(|ui| {
                ui.text("Equalizer").font_medium();
                let mut preset = self.equalizer_preset;
                if ui
                    .select(&mut preset, &self.preset_options)
                    .w_fill()
                    .changed()
                {
                    self.equalizer_preset = preset;
                    if let Some(preset) = preset {
                        self.dsp.equalizer = preset.gains();
                    }
                    self.apply_dsp();
                }

                let mut equalizer_changed = false;
                for (index, label) in BAND_LABELS.iter().enumerate() {
                    ui.row().w_fill().items_center().gap(10).children(|ui| {
                        ui.text(*label).text_sm().muted().w(36);
                        if ui
                            .slider(&mut self.dsp.equalizer[index], -MAX_GAIN_DB..=MAX_GAIN_DB)
                            .changed()
                        {
                            equalizer_changed = true;
                        }
                        ui.text(format!("{:+.0} dB", self.dsp.equalizer[index]))
                            .text_sm()
                            .w(52)
                            .text_align(Align::End);
                    });
                }
                if equalizer_changed {
                    self.equalizer_preset = None;
                    self.apply_dsp();
                }

                ui.separator();
                ui.text("Tone and space").font_medium();
                let mut tone_changed = false;
                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    ui.text("Bass boost").text_sm().muted().w(90);
                    if ui.slider(&mut self.dsp.bass_boost, 0.0..=1.0).changed() {
                        tone_changed = true;
                    }
                    ui.text(format!("{:.0}%", self.dsp.bass_boost * 100.0))
                        .text_sm()
                        .w(44)
                        .text_align(Align::End);
                });
                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    ui.text("Reverb").text_sm().muted().w(90);
                    if ui.slider(&mut self.dsp.reverb, 0.0..=1.0).changed() {
                        tone_changed = true;
                    }
                    ui.text(format!("{:.0}%", self.dsp.reverb * 100.0))
                        .text_sm()
                        .w(44)
                        .text_align(Align::End);
                });
                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    ui.text("Sound field").text_sm().muted().w(90);
                    if ui.slider(&mut self.dsp.sound_field, 0.0..=2.0).changed() {
                        tone_changed = true;
                    }
                    ui.text(format!("{:.2}", self.dsp.sound_field))
                        .text_sm()
                        .w(44)
                        .text_align(Align::End);
                });
                if tone_changed {
                    self.apply_dsp();
                }

                ui.separator();
                ui.text("Playback speed").font_medium();
                let mut speed_changed = false;
                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    ui.text("Speed").text_sm().muted().w(90);
                    if ui
                        .slider(&mut self.dsp.speed, MIN_SPEED..=MAX_SPEED)
                        .step(0.05)
                        .changed()
                    {
                        speed_changed = true;
                    }
                    ui.text(format!("{:.2}×", self.dsp.speed))
                        .text_sm()
                        .w(44)
                        .text_align(Align::End);
                });
                if speed_changed {
                    self.apply_dsp();
                }
                ui.text("Speed shifts pitch, like a record player.")
                    .text_sm()
                    .muted();

                ui.separator();
                ui.text("Sleep timer").font_medium();
                let mut sleep = self.sleep_minutes;
                if ui.select(&mut sleep, &SLEEP_OPTIONS).w_fill().changed() {
                    self.sleep_minutes = sleep;
                    self.sleep_deadline = sleep.map(|minutes| {
                        Instant::now() + Duration::from_secs(u64::from(minutes) * 60)
                    });
                }
                if let Some(deadline) = self.sleep_deadline {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    let minutes = remaining.as_secs().div_ceil(60);
                    ui.text(format!("Pauses playback in about {minutes} min"))
                        .text_sm()
                        .muted();
                }
            });
        });
    }

    fn transport(&mut self, ui: &mut Ui<'_>) {
        let theme = ui.theme();
        ui.row()
            .w_fill()
            .px(16)
            .py(10)
            .gap(14)
            .items_center()
            .bg(theme.surface)
            .children(|ui| {
                let cover = self
                    .now_playing
                    .as_ref()
                    .and_then(|track| self.covers.get(&track.path));
                if let Some(bitmap) = cover {
                    ui.image(bitmap).size(56, 56);
                } else {
                    ui.column()
                        .size(56, 56)
                        .bg(theme.muted)
                        .rounded(8)
                        .items_center()
                        .justify_center()
                        .children(|ui| {
                            ui.icon(IconName::Music)
                                .size(24)
                                .text_color(theme.muted_foreground);
                        });
                }

                ui.column().w(200).gap(2).children(|ui| {
                    match &self.now_playing {
                        Some(track) => {
                            ui.text(&track.title).font_medium().truncate();
                            ui.text(&track.artist).text_sm().muted().truncate();
                        }
                        None => {
                            ui.text("Nothing playing").font_medium();
                            ui.text("Pick a song to begin").text_sm().muted();
                        }
                    };
                });

                ui.row().gap(4).items_center().children(|ui| {
                    let shuffle = ui
                        .button("Shuffle")
                        .icon(IconName::Shuffle)
                        .small()
                        .ghost()
                        .icon_only()
                        .tooltip(if self.queue.shuffle() {
                            "Shuffle on"
                        } else {
                            "Shuffle off"
                        });
                    let shuffle = if self.queue.shuffle() {
                        shuffle.primary()
                    } else {
                        shuffle
                    };
                    if shuffle.clicked() {
                        self.queue.toggle_shuffle();
                        self.refresh_next();
                    }

                    if ui
                        .button("Previous")
                        .icon(IconName::SkipBack)
                        .small()
                        .ghost()
                        .icon_only()
                        .tooltip("Previous")
                        .clicked()
                    {
                        self.go_back();
                    }

                    let play_icon = if self.state == PlayerState::Playing {
                        IconName::Pause
                    } else {
                        IconName::Play
                    };
                    let play_label = if self.state == PlayerState::Playing {
                        "Pause"
                    } else {
                        "Play"
                    };
                    if ui
                        .button(play_label)
                        .icon(play_icon)
                        .primary()
                        .icon_only()
                        .tooltip(play_label)
                        .clicked()
                    {
                        self.toggle();
                    }

                    if ui
                        .button("Next")
                        .icon(IconName::SkipForward)
                        .small()
                        .ghost()
                        .icon_only()
                        .tooltip("Next")
                        .clicked()
                    {
                        self.advance(false);
                    }

                    let repeat = ui
                        .button(self.queue.repeat().label())
                        .icon(IconName::Repeat)
                        .small()
                        .ghost();
                    let repeat = if self.queue.repeat() == Repeat::Off {
                        repeat
                    } else {
                        repeat.primary()
                    };
                    if repeat.clicked() {
                        self.queue.cycle_repeat();
                        self.refresh_next();
                    }
                });

                let duration = self.duration_ms;
                ui.column().fill().gap(2).children(|ui| {
                    ui.row().w_fill().gap(8).items_center().children(|ui| {
                        ui.text(format_duration(self.position_ms))
                            .text_sm()
                            .muted()
                            .w(40)
                            .text_align(Align::End);
                        if ui
                            .slider(&mut self.seek_ms, 0.0..=duration.max(1) as f64)
                            .changed()
                            && duration > 0
                        {
                            self.last_seek = Instant::now();
                            self.position_ms = self.seek_ms.max(0.0).round() as u64;
                            self.player.seek(self.position_ms);
                        }
                        ui.text(format_duration(duration)).text_sm().muted().w(40);
                    });
                });

                ui.row().gap(6).items_center().children(|ui| {
                    ui.icon(IconName::Volume)
                        .size(16)
                        .text_color(theme.muted_foreground);
                    if ui.slider(&mut self.volume, 0.0..=1.0).w(90).changed() {
                        self.player.set_volume(self.volume);
                    }
                });
            });
    }
}

impl App for Utahime {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.wake.set(ui.waker());
        self.poll();
        self.apply_theme(ui);
        self.service_notifications(ui);
        self.service_media(ui);
        self.service_sleep_timer();

        if self.state == PlayerState::Playing {
            ui.request_repaint_after(Duration::from_millis(50));
        }

        let theme = ui.theme();
        ui.column().fill().bg(theme.background).children(|ui| {
            self.top_bar(ui);
            ui.separator();
            ui.row().fill().children(|ui| {
                self.sidebar(ui);
                self.content(ui);
                if self.show_lyrics {
                    self.lyrics_panel(ui);
                }
            });
            ui.separator();
            self.transport(ui);
        });
        self.sound_sheet(ui);
    }

    fn update(&mut self, app: &mut AppControl<'_>) {
        self.wake.set(app.waker());
    }
}

/// The equalizer presets offered in the sound sheet, with a hand-tuned option.
/// Finds the saved track in `tracks` and clamps its position to the track duration.
fn resume_candidate(saved: &LastPlayed, tracks: &[Track]) -> Option<(usize, u64)> {
    let index = tracks.iter().position(|track| track.path == saved.path)?;
    let position_ms = saved.position_ms.min(tracks[index].duration_ms);
    Some((index, position_ms))
}

fn preset_options() -> Vec<(Option<EqualizerPreset>, &'static str)> {
    let mut options = vec![(None, "Custom")];
    options.extend(EqualizerPreset::ALL.map(|preset| (Some(preset), preset.name())));
    options
}

/// How strongly one lyric line is emphasised: 1 on the active line, fading with distance.
fn lyric_emphasis(active: Option<usize>, row: usize) -> f32 {
    let Some(active) = active else {
        return 0.0;
    };
    match row.abs_diff(active) {
        0 => 1.0,
        1 => 0.4,
        _ => 0.0,
    }
}

/// The scroll offset that keeps the active lyric line a few rows from the top.
fn lyric_scroll_target(active: usize) -> f32 {
    (active as f32 * LYRIC_ROW_HEIGHT - 3.0 * LYRIC_ROW_HEIGHT).max(0.0)
}

/// Builds the system notification shown when a new track starts.
fn track_notification(track: &Track) -> Notification {
    Notification::new(track.title.clone())
        .body(format!("{} — {}", track.artist, track.album))
        .silent(true)
}

/// Builds a CPUI theme for one appearance from a cover palette.
fn palette_theme(palette: &Palette, dark: bool) -> Theme {
    let colors = theme_colors(palette, dark);
    let color = |hex: u32| Color::hex(hex);
    let accent = color(colors.accent.to_hex());
    let towards_text = color(colors.foreground.to_hex());
    let base = if dark { Theme::dark() } else { Theme::light() };
    Theme {
        background: color(colors.background.to_hex()),
        foreground: color(colors.foreground.to_hex()),
        surface: color(colors.surface.to_hex()),
        muted: color(colors.muted.to_hex()),
        muted_foreground: color(colors.muted_foreground.to_hex()),
        border: color(colors.border.to_hex()),
        border_strong: color(colors.border.to_hex()).mix(towards_text, 0.25),
        accent,
        accent_hover: accent.mix(towards_text, 0.12),
        accent_active: accent.mix(towards_text, 0.22),
        accent_foreground: color(colors.accent_foreground.to_hex()),
        secondary: color(colors.muted.to_hex()),
        secondary_foreground: color(colors.foreground.to_hex()),
        ring: accent.alpha(0.3),
        selection: accent.alpha(0.22),
        ..base
    }
}

/// Draws one row of a group list and reports whether it was activated.
fn group_row(
    ui: &mut Ui<'_>,
    theme: &cpui::Theme,
    icon: IconName,
    name: &str,
    subtitle: &str,
) -> bool {
    let (_, response) = ui
        .row()
        .fill()
        .px(10)
        .gap(10)
        .items_center()
        .rounded(6)
        .hover(|style| style.bg(theme.background.mix(theme.foreground, 0.05)))
        .children_with_response(|ui| {
            ui.icon(icon).size(18).text_color(theme.muted_foreground);
            ui.column().w_fill().gap(1).children(|ui| {
                ui.text(name).w_fill().truncate().font_medium();
                if !subtitle.is_empty() {
                    ui.text(subtitle).text_sm().muted().w_fill().truncate();
                }
            });
            ui.icon(IconName::ChevronRight)
                .size(16)
                .text_color(theme.muted_foreground);
        });
    response.clicked() || response.double_clicked()
}

fn count_label(count: usize) -> String {
    match count {
        1 => "1 track".to_owned(),
        _ => format!("{count} tracks"),
    }
}

fn playlist_count_label(count: usize) -> String {
    match count {
        1 => "1 playlist".to_owned(),
        _ => format!("{count} playlists"),
    }
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// The library lives in the user's data directory.
///
/// The first release targets Linux, where `XDG_DATA_HOME` or `~/.local/share` is the convention.
/// A platform directory API can replace this when other platforms are supported.
fn database_path() -> anyhow::Result<PathBuf> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(std::env::temp_dir);
    let directory = base.join("utahime");
    std::fs::create_dir_all(&directory)
        .with_context(|| format!("could not create {}", directory.display()))?;
    Ok(directory.join("library.db"))
}

/// Builds the window options and runs the app.
pub fn run() -> anyhow::Result<()> {
    let options = Options::new("Utahime").size(1100, 720).min_size(760, 480);
    cpui::run(options, Utahime::new()?).map_err(|error| anyhow::anyhow!(error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_theme_follows_the_requested_appearance() {
        let palette = Palette::fallback();
        assert!(!palette_theme(&palette, false).is_dark());
        assert!(palette_theme(&palette, true).is_dark());
        let accent = theme_colors(&palette, false).accent;
        assert_eq!(
            palette_theme(&palette, false).accent,
            Color::hex(accent.to_hex())
        );
    }

    #[test]
    fn a_track_notification_names_the_song_and_artist() {
        let track = Track::new(
            TrackId(7),
            "/music/song.mp3",
            "Song",
            "Artist",
            "Album",
            None,
            1_000,
        );
        let notification = track_notification(&track);
        assert_eq!(notification.title, "Song");
        assert_eq!(notification.body.as_deref(), Some("Artist — Album"));
        assert!(notification.silent);
    }

    #[test]
    fn the_sound_sheet_offers_every_preset_and_a_custom_choice() {
        let options = preset_options();
        assert_eq!(options.len(), EqualizerPreset::ALL.len() + 1);
        assert_eq!(options[0], (None, "Custom"));
        assert_eq!(options[1].0, Some(EqualizerPreset::Normal));
        assert!(options.contains(&(Some(EqualizerPreset::Jazz), "Jazz")));
        assert_eq!(BAND_LABELS.len(), BANDS);
    }

    #[test]
    fn lyric_emphasis_fades_with_distance_from_the_active_line() {
        assert_eq!(lyric_emphasis(None, 4), 0.0);
        assert_eq!(lyric_emphasis(Some(4), 4), 1.0);
        assert_eq!(lyric_emphasis(Some(4), 5), 0.4);
        assert_eq!(lyric_emphasis(Some(4), 3), 0.4);
        assert_eq!(lyric_emphasis(Some(4), 6), 0.0);
    }

    #[test]
    fn lyric_scroll_keeps_the_active_line_below_the_top() {
        assert_eq!(lyric_scroll_target(0), 0.0);
        assert_eq!(lyric_scroll_target(3), 0.0);
        assert_eq!(lyric_scroll_target(5), 2.0 * LYRIC_ROW_HEIGHT);
    }

    #[test]
    fn resume_finds_the_saved_track_and_clamps_its_position() {
        let first = Track::new(
            TrackId(1),
            "/music/first.mp3",
            "First",
            "Artist",
            "Album",
            None,
            1_000,
        );
        let second = Track::new(
            TrackId(2),
            "/music/second.mp3",
            "Second",
            "Artist",
            "Album",
            None,
            10_000,
        );
        let tracks = [first, second];
        let saved = LastPlayed {
            path: PathBuf::from("/music/second.mp3"),
            position_ms: 4_500,
        };
        assert_eq!(resume_candidate(&saved, &tracks), Some((1, 4_500)));
        let too_far = LastPlayed {
            path: PathBuf::from("/music/second.mp3"),
            position_ms: 99_000,
        };
        assert_eq!(resume_candidate(&too_far, &tracks), Some((1, 10_000)));
        let missing = LastPlayed {
            path: PathBuf::from("/music/gone.mp3"),
            position_ms: 100,
        };
        assert_eq!(resume_candidate(&missing, &tracks), None);
    }

    fn wait_for_lyrics(loader: &mut LyricsLoader) {
        for _ in 0..200 {
            loader.poll();
            if !loader.loading() {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("lyrics did not finish loading");
    }

    #[test]
    fn lyrics_loader_reads_a_sidecar_off_the_ui_thread() {
        let dir = tempfile::tempdir().expect("tempdir");
        let audio = dir.path().join("Song.mp3");
        std::fs::write(&audio, b"audio").expect("audio");
        std::fs::write(dir.path().join("Song.lrc"), "[00:01.00]Hello\n").expect("lyrics");

        let mut loader = LyricsLoader::new();
        loader.show(&audio);
        wait_for_lyrics(&mut loader);

        let lyrics = loader.current().expect("loaded lyrics");
        assert!(lyrics.synced);
        assert_eq!(lyrics.lines[0].text, "Hello");
    }

    #[test]
    fn lyrics_loader_reports_a_track_without_lyrics() {
        let dir = tempfile::tempdir().expect("tempdir");
        let audio = dir.path().join("Song.mp3");
        std::fs::write(&audio, b"audio").expect("audio");

        let mut loader = LyricsLoader::new();
        loader.show(&audio);
        wait_for_lyrics(&mut loader);
        assert!(loader.current().is_none());
        loader.clear();
        assert!(!loader.loading());
    }
}
