//! OS media controls: MPRIS on Linux, Now Playing on macOS.
//!
//! `souvlaki` runs the platform integration on its own thread and calls the attached handler for
//! play, pause, next, previous, seek, and volume requests. The handler queues the event and wakes
//! the CPUI loop, so all player state still changes on the UI thread.
//!
//! Windows is not wired up: `souvlaki` needs the window's `HWND`, and CPUI does not expose a raw
//! window handle to the app yet. The controls stay off there instead of guessing a handle.

use souvlaki::{
    MediaControlEvent, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
    SeekDirection,
};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use utahime_audio::PlayerState;
use utahime_core::Track;
use utahime_library::Wake as _;

use crate::app::WakeHandle;

/// Why the OS media controls could not be started.
#[derive(Debug, thiserror::Error)]
#[allow(dead_code)]
pub enum MediaError {
    /// The platform cannot provide controls in this build or session.
    #[error("OS media controls are unavailable: {0}")]
    Unavailable(&'static str),
    /// The platform reported an error.
    #[error("OS media controls failed: {0}")]
    Platform(#[from] souvlaki::Error),
}

/// A request that arrived from the OS media controls.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MediaCommand {
    /// Start or resume playback.
    Play,
    /// Pause playback.
    Pause,
    /// Switch between playing and paused.
    Toggle,
    /// Advance to the next track in the queue.
    Next,
    /// Go back a track, or to the start of this one.
    Previous,
    /// Stop playback but keep the track loaded.
    Stop,
    /// Move `milliseconds` in `forward`'s direction.
    SeekBy {
        /// Whether the request moves towards the end.
        forward: bool,
        /// How far to move.
        milliseconds: u64,
    },
    /// Jump to an absolute position.
    SeekTo(u64),
    /// Set the output volume, from 0 to 1.
    Volume(f32),
    /// Bring the player window forward.
    Raise,
    /// Quit the player.
    Quit,
}

/// The last state published to the OS, used to avoid resending what it already knows.
#[derive(Debug, Clone, Copy)]
struct Published {
    track: Option<i64>,
    state: PlayerState,
    position_ms: u64,
    at: Instant,
}

/// A live connection to the OS media controls.
pub struct MediaSession {
    controls: MediaControls,
    events: Arc<Mutex<Vec<MediaControlEvent>>>,
    published: Option<Published>,
    /// Only the MPRIS backend reports the player's volume.
    #[cfg(all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ))]
    published_volume: Option<f32>,
}

impl MediaSession {
    /// Starts the platform service. Fails cleanly when there is no bus or no window handle.
    pub fn connect(wake: Arc<WakeHandle>) -> Result<Self, MediaError> {
        let mut controls = MediaControls::new(platform_config()?)?;
        let events = Arc::new(Mutex::new(Vec::new()));
        let queue = Arc::clone(&events);
        controls.attach(move |event| {
            queue
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .push(event);
            wake.wake();
        })?;
        Ok(Self {
            controls,
            events,
            published: None,
            #[cfg(all(
                unix,
                not(any(target_os = "macos", target_os = "ios", target_os = "android"))
            ))]
            published_volume: None,
        })
    }

    /// Takes the requests the OS sent since the last call.
    pub fn events(&self) -> Vec<MediaCommand> {
        let mut queue = self
            .events
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        std::mem::take(&mut *queue)
            .into_iter()
            .filter_map(command)
            .collect()
    }

    /// Publishes the current track, playback state, and volume when they changed.
    ///
    /// Metadata goes out on a track change, playback on a track or state change and when the
    /// reported position drifts more than 1.5 s from what a client would interpolate, because
    /// seeking is the only way the progress jumps while playing.
    pub fn publish(
        &mut self,
        track: Option<&Track>,
        state: PlayerState,
        position_ms: u64,
        volume: f32,
    ) -> Result<(), MediaError> {
        let track_id = track.map(|track| track.id.0);
        let metadata_changed = self.published.is_none_or(|last| last.track != track_id);
        let playback_changed = self.published.is_none_or(|last| last.state != state);
        let drifted = self.published.is_some_and(|last| {
            state == PlayerState::Playing
                && last.state == PlayerState::Playing
                && (last.position_ms as i64 + last.at.elapsed().as_millis() as i64
                    - position_ms as i64)
                    .abs()
                    > 1_500
        });

        if metadata_changed {
            self.controls.set_metadata(metadata(track))?;
        }
        if metadata_changed || playback_changed || drifted {
            self.controls.set_playback(playback(state, position_ms))?;
            self.published = Some(Published {
                track: track_id,
                state,
                position_ms,
                at: Instant::now(),
            });
        }
        self.publish_volume(volume)?;
        Ok(())
    }

    /// Sends the volume, which only the MPRIS backend reports.
    #[cfg(all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ))]
    fn publish_volume(&mut self, volume: f32) -> Result<(), MediaError> {
        if self.published_volume != Some(volume) {
            self.controls.set_volume(f64::from(volume))?;
            self.published_volume = Some(volume);
        }
        Ok(())
    }

    /// Other backends have no volume property, so there is nothing to send.
    #[cfg(not(all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    )))]
    fn publish_volume(&mut self, _volume: f32) -> Result<(), MediaError> {
        Ok(())
    }
}

/// Maps a platform event to a player command, dropping what the player cannot do yet.
fn command(event: MediaControlEvent) -> Option<MediaCommand> {
    Some(match event {
        MediaControlEvent::Play => MediaCommand::Play,
        MediaControlEvent::Pause => MediaCommand::Pause,
        MediaControlEvent::Toggle => MediaCommand::Toggle,
        MediaControlEvent::Next => MediaCommand::Next,
        MediaControlEvent::Previous => MediaCommand::Previous,
        MediaControlEvent::Stop => MediaCommand::Stop,
        MediaControlEvent::Seek(direction) => MediaCommand::SeekBy {
            forward: direction == SeekDirection::Forward,
            milliseconds: 10_000,
        },
        MediaControlEvent::SeekBy(direction, amount) => MediaCommand::SeekBy {
            forward: direction == SeekDirection::Forward,
            milliseconds: amount.as_millis().min(u128::from(u64::MAX)) as u64,
        },
        MediaControlEvent::SetPosition(MediaPosition(position)) => {
            MediaCommand::SeekTo(position.as_millis().min(u128::from(u64::MAX)) as u64)
        }
        MediaControlEvent::SetVolume(volume) => MediaCommand::Volume(volume as f32),
        MediaControlEvent::Raise => MediaCommand::Raise,
        MediaControlEvent::Quit => MediaCommand::Quit,
        _ => return None,
    })
}

/// Builds the metadata the OS shows for a track.
fn metadata(track: Option<&Track>) -> MediaMetadata<'_> {
    let Some(track) = track else {
        return MediaMetadata::default();
    };
    MediaMetadata {
        title: Some(track.title.as_str()),
        album: Some(track.album.as_str()),
        artist: Some(track.artist.as_str()),
        cover_url: None,
        duration: (track.duration_ms > 0).then(|| Duration::from_millis(track.duration_ms)),
    }
}

/// Maps the player state to what the OS expects.
fn playback(state: PlayerState, position_ms: u64) -> MediaPlayback {
    let progress = Some(MediaPosition(Duration::from_millis(position_ms)));
    match state {
        PlayerState::Stopped => MediaPlayback::Stopped,
        PlayerState::Playing => MediaPlayback::Playing { progress },
        PlayerState::Paused => MediaPlayback::Paused { progress },
    }
}

/// Builds the platform configuration, or explains why this platform or session cannot.
#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
fn platform_config() -> Result<PlatformConfig<'static>, MediaError> {
    if !find_session_bus(
        std::env::var_os("DBUS_SESSION_BUS_ADDRESS").as_deref(),
        std::env::var_os("XDG_RUNTIME_DIR").as_deref(),
    ) {
        return Err(MediaError::Unavailable("no D-Bus session bus was found"));
    }
    Ok(PlatformConfig {
        display_name: "Utahime",
        dbus_name: "utahime",
        hwnd: None,
    })
}

/// Looks for the session bus where libdbus and zbus look for it.
#[cfg(all(
    unix,
    not(any(target_os = "macos", target_os = "ios", target_os = "android"))
))]
fn find_session_bus(
    address: Option<&std::ffi::OsStr>,
    runtime_dir: Option<&std::ffi::OsStr>,
) -> bool {
    if address.is_some_and(|address| !address.is_empty()) {
        return true;
    }
    runtime_dir.is_some_and(|dir| Path::new(dir).join("bus").exists())
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn platform_config() -> Result<PlatformConfig<'static>, MediaError> {
    Ok(PlatformConfig {
        display_name: "Utahime",
        dbus_name: "utahime",
        hwnd: None,
    })
}

#[cfg(target_os = "windows")]
fn platform_config() -> Result<PlatformConfig<'static>, MediaError> {
    Err(MediaError::Unavailable(
        "this build has no window handle for the system transport controls",
    ))
}

#[cfg(not(any(unix, target_os = "windows")))]
fn platform_config() -> Result<PlatformConfig<'static>, MediaError> {
    Err(MediaError::Unavailable(
        "this platform has no media control service",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playback_follows_the_player_state() {
        assert_eq!(playback(PlayerState::Stopped, 500), MediaPlayback::Stopped);
        assert_eq!(
            playback(PlayerState::Playing, 500),
            MediaPlayback::Playing {
                progress: Some(MediaPosition(Duration::from_millis(500)))
            }
        );
        assert_eq!(
            playback(PlayerState::Paused, 1_500),
            MediaPlayback::Paused {
                progress: Some(MediaPosition(Duration::from_millis(1_500)))
            }
        );
    }

    #[test]
    fn metadata_is_empty_without_a_track() {
        assert_eq!(metadata(None), MediaMetadata::default());
    }

    #[test]
    fn metadata_names_the_track_and_keeps_the_duration() {
        let track = Track::new(
            utahime_core::TrackId(3),
            "/music/song.flac",
            "Song",
            "Artist",
            "Album",
            None,
            61_000,
        );
        let metadata = metadata(Some(&track));
        assert_eq!(metadata.title, Some("Song"));
        assert_eq!(metadata.artist, Some("Artist"));
        assert_eq!(metadata.album, Some("Album"));
        assert_eq!(metadata.duration, Some(Duration::from_millis(61_000)));
        assert_eq!(metadata.cover_url, None);
    }

    #[test]
    fn events_map_to_player_commands() {
        assert_eq!(
            command(MediaControlEvent::Toggle),
            Some(MediaCommand::Toggle)
        );
        assert_eq!(command(MediaControlEvent::Next), Some(MediaCommand::Next));
        assert_eq!(
            command(MediaControlEvent::SeekBy(
                SeekDirection::Backward,
                Duration::from_secs(5)
            )),
            Some(MediaCommand::SeekBy {
                forward: false,
                milliseconds: 5_000
            })
        );
        assert_eq!(
            command(MediaControlEvent::Seek(SeekDirection::Forward)),
            Some(MediaCommand::SeekBy {
                forward: true,
                milliseconds: 10_000
            })
        );
        assert_eq!(
            command(MediaControlEvent::SetPosition(MediaPosition(
                Duration::from_millis(42_000)
            ))),
            Some(MediaCommand::SeekTo(42_000))
        );
        assert_eq!(
            command(MediaControlEvent::SetVolume(0.25)),
            Some(MediaCommand::Volume(0.25))
        );
        assert_eq!(command(MediaControlEvent::Raise), Some(MediaCommand::Raise));
        assert_eq!(command(MediaControlEvent::Quit), Some(MediaCommand::Quit));
        assert_eq!(command(MediaControlEvent::OpenUri("song.mp3".into())), None);
    }

    #[cfg(all(
        unix,
        not(any(target_os = "macos", target_os = "ios", target_os = "android"))
    ))]
    #[test]
    fn a_session_bus_is_found_by_address_or_runtime_directory() {
        use std::ffi::OsStr;

        assert!(find_session_bus(
            Some(OsStr::new("unix:path=/run/user/1/bus")),
            None
        ));
        assert!(!find_session_bus(Some(OsStr::new("")), None));
        assert!(!find_session_bus(None, None));

        let dir = tempfile::tempdir().expect("temp dir");
        std::fs::write(dir.path().join("bus"), b"").expect("bus file");
        assert!(find_session_bus(None, Some(dir.path().as_os_str())));

        let empty = tempfile::tempdir().expect("temp dir");
        assert!(!find_session_bus(None, Some(empty.path().as_os_str())));
    }
}
