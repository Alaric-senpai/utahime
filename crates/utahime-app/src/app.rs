//! The CPUI interface: browsing, queue control, and the playback bar.
//!
//! The UI thread only reads the SQLite index and talks to background threads through channels.
//! Scanning and cover decoding happen elsewhere; playback runs on the audio thread.

// use core::todo;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Context as _;
use cpui::{
    Align, App, AppControl, Appearance, FileDialog, IconName, Key, Options, Shortcut, Ui, Waker,
    Window,
};
use cpui_notify::{Notification, Notifications};
use cpui_router::Router;
use utahime_audio::{
    BANDS, DspSettings, EqualizerPreset, MAX_GAIN_DB, MAX_SPEED, MIN_SPEED, Player, PlayerEvent,
    PlayerState, ReplayGain,
};
use utahime_core::{Queue, Track, TrackId, UNKNOWN_ALBUM, format_duration};
use utahime_library::theme::Palette;
use utahime_library::{
    LIKED_SONGS_ID, LIKED_SONGS_NAME, LastPlayed, Library, LibraryEvent, LibraryHandle, Playlist,
    Wake, read_tags,
};
use utahime_theme::Rgb;

use crate::covers::CoverLoader;
use crate::design::stitch_theme;
use crate::lyrics::LyricsLoader;
use crate::media::{MediaCommand, MediaSession};

mod views;

/// The name of the floating mini-player window.
pub(crate) fn mini_window() -> Window {
    Window::named("mini-player")
}

/// A sidebar destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum View {
    Songs,
    Favourites,
    Artists,
    Albums,
    Genres,
    Playlists,
    Folders,
}

/// The crossfade lengths offered in the equalizer page, in seconds.
pub(crate) const CROSSFADE_OPTIONS: [(f32, &str); 5] = [
    (0.0, "Off"),
    (1.0, "1.0s"),
    (3.0, "3.0s"),
    (5.0, "5.0s"),
    (8.0, "8.0s"),
];

/// The ReplayGain choices offered in the equalizer page.
pub(crate) const REPLAY_GAIN_OPTIONS: [(ReplayGain, &str); 3] = [
    (ReplayGain::Off, "Off"),
    (ReplayGain::Track, "Track"),
    (ReplayGain::Album, "Album"),
];

/// A group opened from one of the browse pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Group {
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
    router: Router,

    view: View,
    drill: Option<Group>,
    songs: Vec<Track>,
    favourites: Vec<Track>,
    favourite_ids: HashSet<i64>,
    /// Recently started tracks, newest first, for the Recently Played view.
    recent: Vec<Track>,
    /// How many tracks were started in the last week.
    recent_plays: usize,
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
    applied_theme: Option<(Window, u32, u32, u8, String, bool)>,
    /// Day, night, or follow the system.
    appearance: Appearance,
    /// Whether the current cover tints the accent.
    dynamic_accent: bool,
    /// A hand-entered accent color, when the custom theme is in use.
    custom_accent: String,
    notifications: Option<Notifications>,
    /// Set once the session has no notification service, so it is not retried.
    notifications_off: bool,
    /// The track whose notification has not been sent yet.
    pending_notification: Option<Track>,
    /// The OS media controls, once connected.
    media: Option<MediaSession>,
    /// Set once connecting failed, so it is not retried every frame.
    media_off: bool,

    /// A message the next frame shows as a CPUI toast, with whether it succeeded.
    pending_toast: Option<(String, bool)>,
    confirm_delete: Option<i64>,
    confirm_remove_folder: Option<PathBuf>,
    /// Fields currently shown in the tag editor.
    tag_title: String,
    tag_artist: String,
    tag_album: String,
    tag_genre: String,
    tag_lyrics: String,
    /// Tracks the tag editor will change.
    tag_paths: Vec<PathBuf>,
    /// Apply the edit to every track in the current list.
    tag_batch: bool,
    /// A cover chosen for the edited tracks.
    cover_image: Option<PathBuf>,
    /// Search text inside the playlist's Add songs sheet.
    playlist_picker_search: String,
    /// Cards per row on the artists, albums, and genres pages.
    grid_columns: usize,
    /// Whether the equalizer bands are applied to playback.
    eq_enabled: bool,
    /// Length of the fade between tracks, in seconds; 0 turns it off.
    crossfade_secs: f32,
    /// How ReplayGain tags adjust the playback level.
    replay_gain: ReplayGain,
    /// Whether the main window should be maximized the next time it is drawn.
    ///
    /// Set on launch and when the full player is reopened from the mini player, so the layout
    /// always gets the whole screen instead of the window's minimum size.
    maximize_main: bool,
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
        let appearance = match index.setting("appearance").ok().flatten().as_deref() {
            Some("light") => Appearance::Light,
            Some("dark") => Appearance::Dark,
            _ => Appearance::System,
        };
        let dynamic_accent = index
            .setting("dynamic_accent")
            .ok()
            .flatten()
            .map(|value| value != "off")
            .unwrap_or(true);
        let custom_accent = index
            .setting("custom_accent")
            .ok()
            .flatten()
            .unwrap_or_default();
        let index_columns = index
            .setting("grid_columns")
            .ok()
            .flatten()
            .and_then(|value| value.parse::<usize>().ok())
            .unwrap_or(5)
            .clamp(2, 8);
        // The equalizer and tone settings survive a restart: read them back from the index.
        let (dsp, equalizer_preset) = restore_dsp(|key| index.setting(key).ok().flatten());
        let eq_enabled = index
            .setting("eq_enabled")
            .ok()
            .flatten()
            .map(|value| value != "off")
            .unwrap_or(true);
        let crossfade_secs = index
            .setting("crossfade")
            .ok()
            .flatten()
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap_or(0.0)
            .clamp(0.0, 12.0);
        let replay_gain = index
            .setting("replay_gain")
            .ok()
            .flatten()
            .map(|value| replay_gain_from_key(&value))
            .unwrap_or(ReplayGain::Off);
        let mut app = Self {
            player: Player::spawn(),
            library,
            index,
            wake,
            covers: CoverLoader::new(),
            router: Router::at("/"),
            view: View::Songs,
            drill: None,
            songs: Vec::new(),
            favourites: Vec::new(),
            favourite_ids: HashSet::new(),
            recent: Vec::new(),
            recent_plays: 0,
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
            dsp,
            equalizer_preset,
            preset_options: preset_options(),
            sleep_deadline: None,
            sleep_minutes: None,
            lyrics: LyricsLoader::new(),
            show_lyrics: true,
            lyric_line: None,
            lyric_scroll: None,
            palette: Palette::fallback(),
            palette_album: None,
            applied_theme: None,
            appearance,
            dynamic_accent,
            custom_accent,
            notifications: None,
            notifications_off: false,
            pending_notification: None,
            media: None,
            media_off: false,
            pending_toast: None,
            confirm_delete: None,
            confirm_remove_folder: None,
            tag_title: String::new(),
            tag_artist: String::new(),
            tag_album: String::new(),
            tag_genre: String::new(),
            tag_lyrics: String::new(),
            tag_paths: Vec::new(),
            tag_batch: false,
            cover_image: None,
            playlist_picker_search: String::new(),
            grid_columns: index_columns,
            eq_enabled,
            crossfade_secs,
            replay_gain,
            maximize_main: true,
        };
        app.player.set_crossfade(app.crossfade_secs);
        app.player.set_replay_gain(app.replay_gain);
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
        self.player.set_dsp(self.effective_dsp());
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
        self.refresh_recent();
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

    /// Reloads the Recently Played history from the index.
    fn refresh_recent(&mut self) {
        self.recent = self.index.recent_tracks(60).unwrap_or_default();
        let week_ago = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs() as i64)
            - 7 * 24 * 60 * 60;
        self.recent_plays = self.index.plays_since(week_ago).unwrap_or(0);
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
        self.player.set_dsp(self.effective_dsp());
        self.player.play(track.path);
        self.refresh_next();
    }

    /// Updates the interface for `track` without asking the player to start it.
    ///
    /// The engine calls this path when it crosses into the preloaded next file on its own.
    fn adopt_track(&mut self, track: &Track) {
        self.covers.request(&track.path);
        self.library.record_play(track.id);
        // Mirror the play immediately; the index catches up on the next refresh.
        self.recent.retain(|entry| entry.id != track.id);
        self.recent.insert(0, track.clone());
        self.recent.truncate(60);
        self.recent_plays = self.recent_plays.saturating_add(1);
        self.lyrics.show(&track.path);
        self.lyric_line = None;
        self.lyric_scroll = None;
        self.select_palette(track);
        self.now_playing = Some(track.clone());
        self.pending_notification = Some(track.clone());
        self.position_ms = 0;
        self.duration_ms = track.duration_ms;
        self.seek_ms = 0.0;
        self.last_seek = Instant::now() - Duration::from_secs(1);
        self.state = PlayerState::Playing;
    }

    /// Tells the engine which files follow, so it can keep playing even when the window is
    /// unfocused, and can skip over files that no longer decode.
    fn refresh_next(&self) {
        let upcoming = self
            .queue
            .upcoming(true, 8)
            .into_iter()
            .map(|track| track.path.clone())
            .collect();
        self.player.set_upcoming(upcoming);
    }

    /// Sends the current sound settings to the playback thread and saves them for next launch.
    fn apply_dsp(&mut self) {
        self.player.set_dsp(self.effective_dsp());
        self.save_dsp();
    }

    /// The DSP settings the engine should use, with the bands muted while the EQ is off.
    fn effective_dsp(&self) -> DspSettings {
        let mut settings = self.dsp;
        if !self.eq_enabled {
            settings.equalizer = [0.0; BANDS];
        }
        settings
    }

    /// Persists the equalizer, tone, and speed settings in the library index.
    fn save_dsp(&self) {
        let gains: Vec<String> = self
            .dsp
            .equalizer
            .iter()
            .map(|gain| gain.to_string())
            .collect();
        self.library.set_setting("dsp_equalizer", gains.join(","));
        self.library
            .set_setting("dsp_bass_boost", self.dsp.bass_boost.to_string());
        self.library
            .set_setting("dsp_reverb", self.dsp.reverb.to_string());
        self.library
            .set_setting("dsp_sound_field", self.dsp.sound_field.to_string());
        self.library
            .set_setting("dsp_speed", self.dsp.speed.to_string());
        self.library
            .set_setting("dsp_preamp", self.dsp.preamp.to_string());
        self.library.set_setting(
            "dsp_preset",
            self.equalizer_preset
                .map(|preset| preset.name())
                .unwrap_or("Custom"),
        );
    }

    /// Uses the cached palette for `track`, or the fallback until its cover is read.
    fn select_palette(&mut self, track: &Track) {
        self.palette_album = Some(track.album.clone());
        // Keep the previous palette while the new cover loads: resetting to the fallback and
        // then swapping back to the cover color made the theme flash on every track change.
        if let Ok(Some(palette)) = self.index.palette(&track.album) {
            self.palette = palette;
        } else if let Some(palette) = self.covers.palette(&track.path) {
            // The grid may have already decoded this cover before playback started, in which
            // case no second result arrives to tint from.
            self.palette = palette;
            if track.album != UNKNOWN_ALBUM {
                self.library.save_palette(track.album.clone(), palette);
            }
        }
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

    /// Keyboard transport: Space plays or pauses, arrows seek, Shift+arrows change track.
    ///
    /// `key_pressed` ignores keys a focused text input or button already used, so typing in
    /// the search box never starts playback.
    fn handle_shortcuts(&mut self, ui: &mut Ui<'_>) {
        if ui.key_pressed(Key::Space) {
            self.toggle();
        }
        if ui.shortcut_pressed(Shortcut::new(Key::Right).shift()) {
            self.advance(false);
        } else if ui.key_pressed(Key::Right) {
            self.seek_by(true, 5_000);
        }
        if ui.shortcut_pressed(Shortcut::new(Key::Left).shift()) {
            self.go_back();
        } else if ui.key_pressed(Key::Left) {
            self.seek_by(false, 5_000);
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
        // Errors surface as a toast so they read the same everywhere and never shift the layout.
        self.pending_toast = Some((message.into(), false));
    }

    fn notify(&mut self, message: impl Into<String>) {
        self.pending_toast = Some((message.into(), true));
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
            match palette {
                Some(palette) => {
                    // Only a real change retints the interface, so a repeated result never flickers.
                    if self.palette != palette {
                        self.palette = palette;
                    }
                    if track.album != UNKNOWN_ALBUM {
                        self.library.save_palette(track.album.clone(), palette);
                    }
                }
                None if self.index.palette(&track.album).ok().flatten().is_none() => {
                    self.palette = Palette::fallback();
                }
                None => {}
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
                PlayerEvent::TrackAdvanced { path, duration_ms } => {
                    // The engine may have skipped files that no longer decode, so the track it
                    // started is not always the next queue position.
                    if let Some(track) = self.queue.move_to_path(&path).cloned() {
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
                    self.notify(format!("Scanning {}…", display_name(&root)));
                }
                LibraryEvent::ScanFinished { report, error } => {
                    if let Some(error) = error {
                        self.report(error);
                    } else {
                        self.notify(format!(
                            "Scanned {} files · {} new · {} updated · {} removed",
                            report.files, report.added, report.updated, report.removed
                        ));
                    }
                }
                LibraryEvent::LibraryChanged
                | LibraryEvent::PlaylistsChanged
                | LibraryEvent::FavouritesChanged => self.refresh(),
                LibraryEvent::FolderRemoved { path, removed } => {
                    self.notify(format!(
                        "Removed {} ({} tracks)",
                        display_name(&path),
                        removed
                    ));
                }
                LibraryEvent::CleanupFinished { report } => {
                    if report.is_empty() {
                        self.notify("Library is clean — no dead tracks found");
                    } else {
                        self.notify(format!(
                            "Removed {} dead tracks ({} missing · {} blank)",
                            report.removed(),
                            report.missing,
                            report.blank
                        ));
                    }
                }
                LibraryEvent::Error(error) => self.report(error),
            }
        }

        self.covers.poll();
        self.accept_palettes();
        self.lyrics.poll();
    }

    /// Applies the Stitch surface tokens with a toned cover accent when anything changes.
    fn apply_theme(&mut self, ui: &mut Ui<'_>) {
        let appearance = match self.appearance {
            Appearance::System => 0,
            Appearance::Light => 1,
            Appearance::Dark => 2,
        };
        let key = (
            self.palette.dominant.to_hex(),
            self.palette.accent.to_hex(),
            appearance,
            self.custom_accent.clone(),
            self.dynamic_accent,
        );
        if self.applied_theme.as_ref().is_some_and(|applied| {
            applied.0 == ui.window()
                && applied.1 == key.0
                && applied.2 == key.1
                && applied.3 == key.2
                && applied.4 == key.3
                && applied.5 == key.4
        }) {
            return;
        }
        let mut palette = if self.dynamic_accent {
            self.palette
        } else {
            Palette::fallback()
        };
        if let Some(accent) = parse_hex(&self.custom_accent) {
            palette.accent = accent;
        }
        ui.set_themes(stitch_theme(&palette, false), stitch_theme(&palette, true));
        ui.set_appearance(self.appearance);
        self.applied_theme = Some((ui.window(), key.0, key.1, key.2, key.3, key.4));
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
                // todo!("fix this the ui doesnot enter focus when on another app");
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
    ///
    /// Returns the request that needs the window layer so the caller can carry it out: this runs
    /// from `App::update` as well, where a minimized window has no drawing surface.
    fn drain_media(&mut self) -> Option<MediaCommand> {
        if self.media.is_none() && !self.media_off {
            match MediaSession::connect(Arc::clone(&self.wake)) {
                Ok(media) => self.media = Some(media),
                Err(error) => {
                    tracing::info!(%error, "OS media controls are unavailable");
                    self.media_off = true;
                }
            }
        }
        let commands = self.media.as_ref()?.events();
        let mut window_request = None;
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
                MediaCommand::Raise => window_request = Some(MediaCommand::Raise),
                MediaCommand::Quit => window_request = Some(MediaCommand::Quit),
            }
        }
        let Some(media) = self.media.as_mut() else {
            return window_request;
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
        window_request
    }

    /// Applies OS media requests inside a frame, including the ones that need a window.
    fn service_media(&mut self, ui: &mut Ui<'_>) {
        match self.drain_media() {
            Some(MediaCommand::Raise) => ui.focus_window(),
            Some(MediaCommand::Quit) => ui.quit(),
            _ => {}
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
}

impl App for Utahime {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        self.wake.set(ui.waker());
        // The main window opens maximized, and reopens that way after the mini player, so the
        // layout always has the full screen instead of just the minimum size.
        if ui.window() == Window::MAIN && self.maximize_main {
            ui.set_window_maximized(true);
            self.maximize_main = false;
        }
        self.poll();
        self.apply_theme(ui);
        // The window title names the track while it plays and the app otherwise.
        let title = match (&self.now_playing, self.state) {
            (Some(track), PlayerState::Playing) if !track.artist.trim().is_empty() => {
                format!("{} — {}", track.title, track.artist)
            }
            (Some(track), PlayerState::Playing) => track.title.clone(),
            _ => "Utahime".to_owned(),
        };
        ui.set_title(title);
        self.service_notifications(ui);
        self.service_media(ui);
        self.service_sleep_timer();
        self.handle_shortcuts(ui);

        if let Some((message, success)) = self.pending_toast.take() {
            if success {
                ui.toast(message).success();
            } else {
                ui.toast(message).danger();
            }
        }

        if self.state == PlayerState::Playing {
            ui.request_repaint_after(Duration::from_millis(50));
        }
        // A finished cover or lyric file arrives on a worker thread, which cannot wake the
        // window itself. Keep a short repaint loop alive until the queues are empty so the
        // interface never sits on "Loading…" until the next mouse move.
        if self.covers.is_loading() || self.lyrics.loading() {
            ui.request_repaint_after(Duration::from_millis(50));
        }

        if ui.window() == mini_window() {
            self.mini_window(ui);
            return;
        }
        views::router::show(self, ui);
        self.sound_sheet(ui);
        self.tag_sheet(ui);
        self.playlist_dialog(ui);
        self.add_songs_sheet(ui);
    }

    fn update(&mut self, app: &mut AppControl<'_>) {
        self.wake.set(app.waker());
        if app.windows().is_empty() {
            app.quit();
            return;
        }
        // Runs on every wake, including when the window is minimized and nothing draws: a track
        // that ends or a media key still moves the queue instead of waiting for a focus change.
        self.poll();
        match self.drain_media() {
            Some(MediaCommand::Raise) => app.focus_window(Window::MAIN),
            Some(MediaCommand::Quit) => app.quit(),
            _ => {}
        }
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

/// Reads the persisted sound settings, falling back to the defaults for missing values.
fn restore_dsp(lookup: impl Fn(&str) -> Option<String>) -> (DspSettings, Option<EqualizerPreset>) {
    let mut dsp = DspSettings::default();
    if let Some(value) = lookup("dsp_equalizer") {
        let gains: Vec<f32> = value
            .split(',')
            .filter_map(|gain| gain.trim().parse::<f32>().ok())
            .collect();
        if gains.len() == BANDS {
            dsp.equalizer.copy_from_slice(&gains);
        }
    }
    let number = |key: &str, fallback: f32| {
        lookup(key)
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap_or(fallback)
    };
    dsp.bass_boost = number("dsp_bass_boost", dsp.bass_boost);
    dsp.reverb = number("dsp_reverb", dsp.reverb);
    dsp.sound_field = number("dsp_sound_field", dsp.sound_field);
    dsp.speed = number("dsp_speed", dsp.speed);
    dsp.preamp = number("dsp_preamp", dsp.preamp);
    let preset = match lookup("dsp_preset") {
        Some(name) => EqualizerPreset::ALL
            .into_iter()
            .find(|preset| preset.name() == name),
        None => Some(EqualizerPreset::Flat),
    };
    (dsp.clamped(), preset)
}

/// The value stored for a ReplayGain mode.
fn replay_gain_key(mode: ReplayGain) -> &'static str {
    match mode {
        ReplayGain::Off => "off",
        ReplayGain::Track => "track",
        ReplayGain::Album => "album",
    }
}

/// Reads a stored ReplayGain mode.
fn replay_gain_from_key(value: &str) -> ReplayGain {
    match value {
        "track" => ReplayGain::Track,
        "album" => ReplayGain::Album,
        _ => ReplayGain::Off,
    }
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

/// Parses a `#RRGGBB` custom accent, ignoring anything else.
fn parse_hex(value: &str) -> Option<Rgb> {
    let value = value.trim().trim_start_matches('#');
    if value.len() != 6 {
        return None;
    }
    u32::from_str_radix(value, 16)
        .ok()
        .map(utahime_theme::Rgb::from_hex)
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
    cpui::run(main_options(), Utahime::new()?).map_err(|error| anyhow::anyhow!(error))?;
    Ok(())
}

/// Options for the main window, including the bundled icon.
pub(crate) fn main_options() -> Options {
    // The top bar is the title bar: without system decorations the window controls live in
    // it, dragging its empty space moves the window, and the content size has a floor so a
    // resize cannot squeeze the layout into unreadable slivers.
    let mut options = Options::new("Utahime")
        .size(1100, 720)
        .min_size(960, 600)
        .decorations(false)
        .app_id("com.alaricsenpai.utahime");
    if let Some(icon) = app_icon() {
        options = options.icon(icon);
    }
    options
}

/// Options for the floating mini player.
pub(crate) fn mini_options() -> Options {
    let mut options = Options::new("Utahime")
        .size(400, 136)
        .resizable(false)
        .decorations(false)
        .app_id("com.alaricsenpai.utahime");
    if let Some(icon) = app_icon() {
        options = options.icon(icon);
    }
    options
}

/// Loads the bundled official app icon for the window and dock/taskbar.
///
/// The PNG is embedded at build time so an installed binary does not depend on a loose file.
fn app_icon() -> Option<cpui::Bitmap> {
    use image::imageops::FilterType;

    let image = image::load_from_memory(include_bytes!("../../../app-icon.png")).ok()?;
    let rgba = image.resize(64, 64, FilterType::Lanczos3).to_rgba8();
    cpui::Bitmap::from_rgba(rgba.width(), rgba.height(), rgba.into_raw())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bundled_app_icon_decodes() {
        assert!(app_icon().is_some());
    }

    #[test]
    fn custom_accents_accept_only_six_hex_digits() {
        assert_eq!(parse_hex("#FF7A38"), Some(Rgb::from_hex(0xFF_7A_38)));
        assert_eq!(parse_hex("09f"), None);
        assert_eq!(parse_hex("not-a-color"), None);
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
    fn the_equalizer_state_is_restored_from_saved_settings() {
        let saved = std::collections::HashMap::from([
            ("dsp_equalizer", "6,5,2.5,0,0,-1,-1.5,0,1.5,2.5".to_owned()),
            ("dsp_bass_boost", "0.5".to_owned()),
            ("dsp_reverb", "0.25".to_owned()),
            ("dsp_sound_field", "1.5".to_owned()),
            ("dsp_speed", "1.25".to_owned()),
            ("dsp_preamp", "-3.5".to_owned()),
            ("dsp_preset", "Dance".to_owned()),
        ]);
        let (dsp, preset) = restore_dsp(|key| saved.get(key).cloned());
        assert_eq!(preset, Some(EqualizerPreset::Dance));
        assert_eq!(dsp.equalizer, EqualizerPreset::Dance.gains());
        assert!((dsp.bass_boost - 0.5).abs() < f32::EPSILON);
        assert!((dsp.reverb - 0.25).abs() < f32::EPSILON);
        assert!((dsp.sound_field - 1.5).abs() < f32::EPSILON);
        assert!((dsp.speed - 1.25).abs() < f32::EPSILON);
        assert!((dsp.preamp + 3.5).abs() < f32::EPSILON);
    }

    #[test]
    fn replay_gain_modes_round_trip_through_their_setting() {
        for mode in [ReplayGain::Off, ReplayGain::Track, ReplayGain::Album] {
            assert_eq!(replay_gain_from_key(replay_gain_key(mode)), mode);
        }
    }

    #[test]
    fn sound_settings_default_when_nothing_is_saved() {
        let (dsp, preset) = restore_dsp(|_| None);
        assert_eq!(dsp.equalizer, [0.0; BANDS]);
        assert_eq!(preset, Some(EqualizerPreset::Flat));
        assert!(dsp.is_flat());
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
