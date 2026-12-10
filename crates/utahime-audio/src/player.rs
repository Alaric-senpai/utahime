//! The playback engine: commands in, events out.
//!
//! One thread owns the decoder and the audio device. The UI sends [`PlayerCommand`]s and polls
//! [`PlayerEvent`]s, so decoding and device I/O never run on the UI thread.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use lofty::file::TaggedFileExt;
use lofty::tag::ItemKey;

use crate::AudioError;
use crate::decode::{AudioSource, SourceFormat};
use crate::dsp::{DspChain, DspSettings};
use crate::output::{NullOutput, Output, system_output};

/// Opens an output for a sample rate and channel count.
pub type OutputFactory =
    Box<dyn Fn(u32, u16) -> Result<Box<dyn Output>, AudioError> + Send + 'static>;

/// Whether the player is stopped, playing, or paused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayerState {
    /// Nothing is loaded.
    Stopped,
    /// Audio is being decoded and written.
    Playing,
    /// A track is loaded but the device is paused.
    Paused,
}

/// How ReplayGain tags adjust the playback level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReplayGain {
    /// Leave the level alone.
    #[default]
    Off,
    /// Normalize each track on its own.
    Track,
    /// Normalize by album, keeping the relative levels within it.
    Album,
}

/// Work sent to the playback thread.
#[derive(Debug, Clone, PartialEq)]
pub enum PlayerCommand {
    /// Load and start a file.
    Play(PathBuf),
    /// Pause the current track.
    Pause,
    /// Resume a paused track.
    Resume,
    /// Pause if playing, resume if paused.
    Toggle,
    /// Stop and unload the current track.
    Stop,
    /// Seek to a position in milliseconds.
    Seek(u64),
    /// Set the volume in `0.0..=1.0`.
    SetVolume(u16),
    /// Replace the equalizer, tone, stereo, and speed settings.
    SetDsp(DspSettings),
    /// Replace the files that may play when the current one ends, in order, or clear them.
    SetUpcoming(Vec<PathBuf>),
    /// Set the crossfade length in seconds; 0 turns it off.
    SetCrossfade(f32),
    /// Choose how ReplayGain tags adjust the level.
    SetReplayGain(ReplayGain),
    /// End the playback thread.
    Shutdown,
}

/// Results emitted by the playback thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlayerEvent {
    /// A track started. `duration_ms` is zero when unknown.
    TrackStarted {
        /// The file that started.
        path: PathBuf,
        /// Duration reported by the decoder.
        duration_ms: u64,
    },
    /// A track ended on its own. The app selects the next track.
    TrackEnded {
        /// The file that ended.
        path: PathBuf,
    },
    /// Playback crossed into the preloaded next track without stopping.
    TrackAdvanced {
        /// The file that started.
        path: PathBuf,
        /// Duration reported by the decoder.
        duration_ms: u64,
    },
    /// Playback position advanced, or was reset by a seek.
    PositionChanged {
        /// Position in milliseconds.
        position_ms: u64,
        /// Track duration in milliseconds, or zero.
        duration_ms: u64,
    },
    /// Play/pause state changed.
    StateChanged(PlayerState),
    /// Volume changed, in `0.0..=1.0`.
    VolumeChanged(u16),
    /// A failure worth showing to the user.
    Error(String),
}

/// A handle to the playback thread.
pub struct Player {
    commands: Sender<PlayerCommand>,
    events: Receiver<PlayerEvent>,
    join: Option<JoinHandle<()>>,
}

impl Player {
    /// Starts the player with the platform's default output.
    #[must_use]
    pub fn spawn() -> Self {
        Self::spawn_with(Box::new(system_output))
    }

    /// Starts the player with a custom output factory, used by tests.
    #[must_use]
    pub fn spawn_with(factory: OutputFactory) -> Self {
        let (command_tx, command_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let mut engine = Engine::new(factory, event_tx);
        let join = thread::Builder::new()
            .name("utahime-player".to_owned())
            .spawn(move || engine.run(command_rx))
            .expect("failed to spawn the playback thread");
        Self {
            commands: command_tx,
            events: event_rx,
            join: Some(join),
        }
    }

    /// Loads and plays `path`.
    pub fn play(&self, path: impl Into<PathBuf>) {
        let _ = self.commands.send(PlayerCommand::Play(path.into()));
    }

    /// Pauses the current track.
    pub fn pause(&self) {
        let _ = self.commands.send(PlayerCommand::Pause);
    }

    /// Resumes a paused track.
    pub fn resume(&self) {
        let _ = self.commands.send(PlayerCommand::Resume);
    }

    /// Pauses if playing, resumes if paused.
    pub fn toggle(&self) {
        let _ = self.commands.send(PlayerCommand::Toggle);
    }

    /// Stops and unloads the current track.
    pub fn stop(&self) {
        let _ = self.commands.send(PlayerCommand::Stop);
    }

    /// Seeks to `position_ms`.
    pub fn seek(&self, position_ms: u64) {
        let _ = self.commands.send(PlayerCommand::Seek(position_ms));
    }

    /// Sets the volume as a fraction of 1.0.
    pub fn set_volume(&self, volume: f32) {
        let clamped = volume.clamp(0.0, 1.0);
        let encoded = (clamped * 1_000.0).round() as u16;
        let _ = self.commands.send(PlayerCommand::SetVolume(encoded));
    }

    /// Replaces the tone, stereo, and speed settings.
    pub fn set_dsp(&self, settings: DspSettings) {
        let _ = self.commands.send(PlayerCommand::SetDsp(settings));
    }

    /// Replaces the files that may play when the current one ends, in order.
    ///
    /// The playback thread opens the first one ahead of the boundary and skips any file that
    /// no longer decodes, so playback continues even when the interface is not drawing.
    pub fn set_upcoming(&self, upcoming: Vec<PathBuf>) {
        let _ = self.commands.send(PlayerCommand::SetUpcoming(upcoming));
    }

    /// Sets the crossfade length in seconds; 0 turns it off.
    pub fn set_crossfade(&self, seconds: f32) {
        let _ = self
            .commands
            .send(PlayerCommand::SetCrossfade(seconds.clamp(0.0, 12.0)));
    }

    /// Chooses how ReplayGain tags adjust the level.
    pub fn set_replay_gain(&self, mode: ReplayGain) {
        let _ = self.commands.send(PlayerCommand::SetReplayGain(mode));
    }

    /// Takes the next event without blocking.
    #[must_use]
    pub fn try_recv(&self) -> Option<PlayerEvent> {
        self.events.try_recv().ok()
    }

    /// Waits up to `timeout` for the next event.
    #[must_use]
    pub fn recv_timeout(&self, timeout: Duration) -> Option<PlayerEvent> {
        self.events.recv_timeout(timeout).ok()
    }

    /// Takes every event that is ready.
    #[must_use]
    pub fn drain(&self) -> Vec<PlayerEvent> {
        self.events.try_iter().collect()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.commands.send(PlayerCommand::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

/// A file opened ahead of time so the next track starts without a gap.
struct PreparedNext {
    path: PathBuf,
    source: Option<AudioSource>,
}

struct Engine {
    factory: OutputFactory,
    events: Sender<PlayerEvent>,
    source: Option<AudioSource>,
    upcoming: VecDeque<PreparedNext>,
    output: Option<Box<dyn Output>>,
    state: PlayerState,
    volume: f32,
    dsp: Option<DspChain>,
    dsp_settings: DspSettings,
    position_frames: u64,
    duration_ms: u64,
    current_path: Option<PathBuf>,
    last_position_ms: u64,
    /// Crossfade length in seconds; 0 turns the fade off.
    crossfade_secs: f32,
    /// How ReplayGain tags adjust the level.
    replay_gain: ReplayGain,
    /// The ReplayGain correction for the current track, in decibels.
    gain_db: f32,
}

impl Engine {
    fn new(factory: OutputFactory, events: Sender<PlayerEvent>) -> Self {
        Self {
            factory,
            events,
            source: None,
            upcoming: VecDeque::new(),
            output: None,
            state: PlayerState::Stopped,
            volume: 1.0,
            dsp: None,
            dsp_settings: DspSettings::default(),
            position_frames: 0,
            duration_ms: 0,
            current_path: None,
            last_position_ms: 0,
            crossfade_secs: 0.0,
            replay_gain: ReplayGain::Off,
            gain_db: 0.0,
        }
    }

    fn run(&mut self, commands: Receiver<PlayerCommand>) {
        loop {
            let mut shutdown = false;
            while let Ok(command) = commands.try_recv() {
                if !self.handle(command) {
                    shutdown = true;
                    break;
                }
            }
            if shutdown {
                break;
            }
            if self.state == PlayerState::Playing {
                self.pump();
            } else {
                // Idle or paused: no frame work until a command arrives.
                match commands.recv() {
                    Ok(command) => {
                        if !self.handle(command) {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        self.stop();
    }

    fn handle(&mut self, command: PlayerCommand) -> bool {
        match command {
            PlayerCommand::Play(path) => self.start(path),
            PlayerCommand::Pause => self.pause(),
            PlayerCommand::Resume => self.resume(),
            PlayerCommand::Toggle => {
                if self.state == PlayerState::Playing {
                    self.pause();
                } else if self.state == PlayerState::Paused {
                    self.resume();
                }
            }
            PlayerCommand::Stop => self.stop(),
            PlayerCommand::Seek(position_ms) => self.seek(position_ms),
            PlayerCommand::SetVolume(encoded) => {
                self.volume = f32::from(encoded) / 1_000.0;
                self.emit(PlayerEvent::VolumeChanged(encoded));
            }
            PlayerCommand::SetDsp(settings) => {
                self.dsp_settings = settings.clamped();
                if let Some(dsp) = self.dsp.as_mut() {
                    dsp.update(self.dsp_settings);
                }
            }
            PlayerCommand::SetUpcoming(next) => self.prepare_upcoming(next),
            PlayerCommand::SetCrossfade(seconds) => self.crossfade_secs = seconds.clamp(0.0, 12.0),
            PlayerCommand::SetReplayGain(mode) => {
                self.replay_gain = mode;
                self.gain_db = self
                    .current_path
                    .as_deref()
                    .map(|path| replay_gain_db(path, mode))
                    .unwrap_or(0.0);
            }
            PlayerCommand::Shutdown => {
                self.stop();
                return false;
            }
        }
        true
    }

    fn start(&mut self, path: PathBuf) {
        self.stop();
        self.upcoming.clear();
        let source = match AudioSource::open(&path) {
            Ok(source) => source,
            Err(error) => {
                self.emit(PlayerEvent::Error(format!(
                    "Could not play {}: {error}",
                    path.display()
                )));
                self.current_path = Some(path.clone());
                self.finish_track();
                return;
            }
        };
        let format = source.format();
        let duration_ms = source.duration_ms();
        self.source = Some(source);
        self.duration_ms = duration_ms;
        self.position_frames = 0;
        self.last_position_ms = 0;
        self.current_path = Some(path.clone());
        self.gain_db = replay_gain_db(&path, self.replay_gain);
        self.open_output(format);
        if let Some(dsp) = self.dsp.as_mut() {
            dsp.reset();
        }
        self.state = PlayerState::Playing;
        self.emit(PlayerEvent::TrackStarted { path, duration_ms });
        self.emit(PlayerEvent::StateChanged(PlayerState::Playing));
        self.emit(PlayerEvent::PositionChanged {
            position_ms: 0,
            duration_ms,
        });
    }

    fn pause(&mut self) {
        if self.state != PlayerState::Playing {
            return;
        }
        if let Some(output) = self.output.as_mut()
            && let Err(error) = output.pause()
        {
            self.emit(PlayerEvent::Error(error.to_string()));
        }
        self.state = PlayerState::Paused;
        self.emit(PlayerEvent::StateChanged(PlayerState::Paused));
    }

    fn resume(&mut self) {
        if self.state != PlayerState::Paused {
            return;
        }
        if let Some(output) = self.output.as_mut()
            && let Err(error) = output.resume()
        {
            self.emit(PlayerEvent::Error(error.to_string()));
        }
        self.state = PlayerState::Playing;
        self.emit(PlayerEvent::StateChanged(PlayerState::Playing));
    }

    fn stop(&mut self) {
        let had_session =
            self.source.is_some() || self.output.is_some() || self.state != PlayerState::Stopped;
        if let Some(output) = self.output.as_mut() {
            let _ = output.flush();
        }
        if let Some(mut output) = self.output.take() {
            output.close();
        }
        self.source = None;
        self.upcoming.clear();
        self.current_path = None;
        self.position_frames = 0;
        self.last_position_ms = 0;
        self.duration_ms = 0;
        if had_session {
            self.state = PlayerState::Stopped;
            self.emit(PlayerEvent::StateChanged(PlayerState::Stopped));
        }
    }

    fn seek(&mut self, position_ms: u64) {
        let Some(format) = self.source.as_ref().map(|source| source.format()) else {
            return;
        };
        let target = if self.duration_ms > 0 {
            position_ms.min(self.duration_ms)
        } else {
            position_ms
        };
        if let Some(source) = self.source.as_mut()
            && let Err(error) = source.seek(target)
        {
            self.emit(PlayerEvent::Error(error.to_string()));
            return;
        }
        if let Some(output) = self.output.as_mut() {
            let _ = output.flush();
        }
        if let Some(dsp) = self.dsp.as_mut() {
            dsp.reset();
        }
        self.position_frames = target.saturating_mul(u64::from(format.sample_rate)) / 1_000;
        self.last_position_ms = target;
        self.emit(PlayerEvent::PositionChanged {
            position_ms: target,
            duration_ms: self.duration_ms,
        });
    }

    fn pump(&mut self) {
        let Some(source) = self.source.as_mut() else {
            self.finish_track();
            return;
        };
        let mut chunk = Vec::new();
        let decoded = source
            .next_chunk(&mut chunk)
            .map(|more| (more, source.format(), source.duration_ms()));
        let (more, format, duration_ms) = match decoded {
            Ok(value) => value,
            Err(error) => {
                self.emit(PlayerEvent::Error(error.to_string()));
                // A damaged file must not end the session: drop to the next track instead.
                if self.start_next() {
                    return;
                }
                self.finish_track();
                return;
            }
        };
        self.duration_ms = duration_ms;
        if !more {
            if self.start_next() {
                return;
            }
            let position = self.position_ms(format.sample_rate);
            self.emit(PlayerEvent::PositionChanged {
                position_ms: duration_ms.max(position),
                duration_ms,
            });
            self.finish_track();
            return;
        }

        self.open_output(format);
        if let Some(dsp) = self.dsp.as_mut() {
            dsp.process(&mut chunk);
        }
        self.apply_crossfade(&mut chunk, format);
        let gain = self.volume * 10f32.powf(self.gain_db / 20.0);
        if (gain - 1.0).abs() > 0.000_1 {
            for sample in &mut chunk {
                *sample *= gain;
            }
        }
        let Some(output) = self.output.as_mut() else {
            self.finish_track();
            return;
        };
        if let Err(error) = output.write(&chunk) {
            self.emit(PlayerEvent::Error(error.to_string()));
            self.finish_track();
            return;
        }
        let channels = usize::from(format.channels.max(1));
        let frames = (chunk.len() / channels) as u64;
        self.position_frames = self.position_frames.saturating_add(frames);
        let position = self.position_ms(format.sample_rate);
        if position >= self.last_position_ms.saturating_add(100) {
            self.last_position_ms = position;
            self.emit(PlayerEvent::PositionChanged {
                position_ms: position,
                duration_ms: self.duration_ms,
            });
        }
    }

    /// Opens the next file for reading, so the transition skips probing at the boundary.
    /// Replaces the list of files that may follow the current track.
    ///
    /// Only the first one is opened ahead of time: opening every file in a large queue would
    /// repeat the scan's work on the playback thread.
    fn prepare_upcoming(&mut self, paths: Vec<PathBuf>) {
        self.upcoming.clear();
        let mut paths = paths.into_iter();
        if let Some(path) = paths.next() {
            let source = AudioSource::open(&path).ok();
            self.upcoming.push_back(PreparedNext { path, source });
        }
        self.upcoming
            .extend(paths.map(|path| PreparedNext { path, source: None }));
    }

    /// Crosses into the next playable file, skipping any that no longer decode.
    ///
    /// Returns `false` when the queue is exhausted so the caller can report the end of the
    /// playlist. Because the list lives on the playback thread, an unfocused or minimized
    /// window no longer stalls the transition between tracks.
    fn start_next(&mut self) -> bool {
        while let Some(mut prepared) = self.upcoming.pop_front() {
            let source = match prepared.source.take() {
                Some(source) => source,
                None => match AudioSource::open(&prepared.path) {
                    Ok(source) => source,
                    Err(error) => {
                        self.emit(PlayerEvent::Error(format!(
                            "Skipped unplayable file {}: {error}",
                            prepared.path.display()
                        )));
                        continue;
                    }
                },
            };
            let format = source.format();
            let duration_ms = source.duration_ms();
            self.source = Some(source);
            self.duration_ms = duration_ms;
            self.position_frames = 0;
            self.last_position_ms = 0;
            self.current_path = Some(prepared.path.clone());
            self.gain_db = replay_gain_db(&prepared.path, self.replay_gain);
            self.open_output(format);
            if let Some(dsp) = self.dsp.as_mut() {
                dsp.reset();
            }
            // Open the new head ahead of time, so the following boundary stays gapless.
            if let Some(head) = self.upcoming.front_mut() {
                head.source = AudioSource::open(&head.path).ok();
            }
            self.emit(PlayerEvent::TrackAdvanced {
                path: prepared.path,
                duration_ms,
            });
            return true;
        }
        false
    }

    fn finish_track(&mut self) {
        if let Some(output) = self.output.as_mut() {
            let _ = output.flush();
        }
        if let Some(mut output) = self.output.take() {
            output.close();
        }
        self.source = None;
        let path = self.current_path.take();
        self.position_frames = 0;
        self.last_position_ms = 0;
        self.duration_ms = 0;
        self.state = PlayerState::Stopped;
        self.emit(PlayerEvent::StateChanged(PlayerState::Stopped));
        if let Some(path) = path {
            self.emit(PlayerEvent::TrackEnded { path });
        }
    }

    /// Builds or retunes the DSP chain when the decoded format changes.
    fn ensure_dsp(&mut self, format: SourceFormat) {
        if self
            .dsp
            .as_ref()
            .is_some_and(|chain| chain.format() == format)
        {
            return;
        }
        let mut chain = DspChain::new(format);
        chain.update(self.dsp_settings);
        self.dsp = Some(chain);
    }

    fn open_output(&mut self, format: SourceFormat) {
        self.ensure_dsp(format);
        if let Some(output) = self.output.as_ref()
            && output.sample_rate() == format.sample_rate
            && output.channels() == format.channels
        {
            return;
        }
        if let Some(mut old) = self.output.take() {
            let _ = old.flush();
            old.close();
        }
        match (self.factory)(format.sample_rate, format.channels) {
            Ok(output) => self.output = Some(output),
            Err(error) => {
                self.emit(PlayerEvent::Error(format!(
                    "Audio output unavailable ({error}); continuing silently"
                )));
                self.output = Some(Box::new(NullOutput::new(
                    format.sample_rate,
                    format.channels,
                )));
            }
        }
    }

    fn position_ms(&self, sample_rate: u32) -> u64 {
        self.position_frames
            .saturating_mul(1_000)
            .checked_div(u64::from(sample_rate.max(1)))
            .unwrap_or(0)
    }

    /// Ramps a track in and out so track changes fade instead of cutting.
    fn apply_crossfade(&self, chunk: &mut [f32], format: SourceFormat) {
        if self.crossfade_secs <= 0.0 || self.duration_ms == 0 {
            return;
        }
        let channels = usize::from(format.channels.max(1));
        let rate = u64::from(format.sample_rate.max(1));
        let total = self.duration_ms.saturating_mul(rate) / 1_000;
        let fade = ((self.crossfade_secs * format.sample_rate as f32) as u64).min(total / 2);
        if fade == 0 {
            return;
        }
        for (offset, frame) in chunk.chunks_exact_mut(channels).enumerate() {
            let position = self.position_frames + offset as u64;
            let rising = position as f32 / fade as f32;
            let falling = total.saturating_sub(position) as f32 / fade as f32;
            let gain = rising.min(falling).min(1.0);
            if gain < 1.0 {
                for sample in frame {
                    *sample *= gain;
                }
            }
        }
    }

    fn emit(&self, event: PlayerEvent) {
        let _ = self.events.send(event);
    }
}

/// Reads the ReplayGain correction for `path`, in decibels, for the chosen mode.
fn replay_gain_db(path: &Path, mode: ReplayGain) -> f32 {
    let key = match mode {
        ReplayGain::Off => return 0.0,
        ReplayGain::Track => ItemKey::ReplayGainTrackGain,
        ReplayGain::Album => ItemKey::ReplayGainAlbumGain,
    };
    let Ok(tagged) = lofty::read_from_path(path) else {
        return 0.0;
    };
    let Some(tag) = tagged.primary_tag().or_else(|| tagged.tags().first()) else {
        return 0.0;
    };
    tag.get_string(key)
        .and_then(|value| value.split_whitespace().next())
        .and_then(|value| value.parse::<f32>().ok())
        .map(|gain| gain.clamp(-24.0, 24.0))
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::tests::FakeOutput;
    use std::io::Write;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::time::Instant;

    /// A sink that counts frames through a handle the test keeps.
    struct CountingSink {
        rate: u32,
        channels: u16,
        frames: Arc<AtomicU64>,
        closes: Arc<AtomicU64>,
        /// Frames written before the sink starts waiting for `gate`.
        gate_after: u64,
        gate: Arc<AtomicBool>,
        engaged: bool,
    }

    impl Output for CountingSink {
        fn sample_rate(&self) -> u32 {
            self.rate
        }

        fn channels(&self) -> u16 {
            self.channels
        }

        fn write(&mut self, samples: &[f32]) -> Result<(), AudioError> {
            let frames = samples.len() / usize::from(self.channels.max(1));
            let total = self.frames.fetch_add(frames as u64, Ordering::SeqCst) + frames as u64;
            if total >= self.gate_after && !self.gate.load(Ordering::SeqCst) {
                if self.engaged {
                    while !self.gate.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(1));
                    }
                } else {
                    // Let the first track end and publish TrackAdvanced before blocking.
                    self.engaged = true;
                }
            }
            Ok(())
        }

        fn pause(&mut self) -> Result<(), AudioError> {
            Ok(())
        }

        fn resume(&mut self) -> Result<(), AudioError> {
            Ok(())
        }

        fn flush(&mut self) -> Result<(), AudioError> {
            Ok(())
        }

        fn queued_ms(&self) -> u64 {
            0
        }

        fn close(&mut self) {
            self.closes.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Writes an original silent 16-bit mono PCM WAV for tests.
    fn write_wav(path: &Path, milliseconds: u32) {
        let rate = 8_000u32;
        let samples = rate * milliseconds / 1_000;
        let pcm = vec![0u8; samples as usize * 2];
        let mut file = Vec::new();
        file.extend_from_slice(b"RIFF");
        file.extend_from_slice(&(36 + pcm.len() as u32).to_le_bytes());
        file.extend_from_slice(b"WAVEfmt ");
        file.extend_from_slice(&16u32.to_le_bytes());
        file.extend_from_slice(&1u16.to_le_bytes());
        file.extend_from_slice(&1u16.to_le_bytes());
        file.extend_from_slice(&rate.to_le_bytes());
        file.extend_from_slice(&(rate * 2).to_le_bytes());
        file.extend_from_slice(&2u16.to_le_bytes());
        file.extend_from_slice(&16u16.to_le_bytes());
        file.extend_from_slice(b"data");
        file.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
        file.extend_from_slice(&pcm);
        let mut handle = std::fs::File::create(path).expect("create wav");
        handle.write_all(&file).expect("write wav");
    }

    fn fake_player() -> Player {
        Player::spawn_with(Box::new(|rate, channels| {
            Ok(Box::new(FakeOutput::new(rate, channels)) as Box<dyn Output>)
        }))
    }

    #[test]
    fn plays_a_file_and_reports_the_end() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("tone.wav");
        write_wav(&path, 100);
        let player = fake_player();
        player.play(&path);

        let mut events = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Some(event) = player.recv_timeout(Duration::from_millis(50)) {
                let ended = matches!(event, PlayerEvent::TrackEnded { .. });
                events.push(event);
                if ended {
                    break;
                }
            }
        }

        assert!(events.iter().any(|event| matches!(
            event,
            PlayerEvent::TrackStarted { path: started, .. } if started == &path
        )));
        assert!(
            events
                .iter()
                .any(|event| matches!(event, PlayerEvent::StateChanged(PlayerState::Playing)))
        );
        assert!(
            events
                .iter()
                .any(|event| matches!(event, PlayerEvent::StateChanged(PlayerState::Stopped)))
        );
        assert!(events.iter().any(|event| matches!(
            event,
            PlayerEvent::TrackEnded { path: ended } if ended == &path
        )));
    }

    #[test]
    fn volume_is_clamped_and_reported() {
        let player = fake_player();
        player.set_volume(1.5);
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut reported = None;
        while Instant::now() < deadline {
            if let Some(PlayerEvent::VolumeChanged(value)) =
                player.recv_timeout(Duration::from_millis(50))
            {
                reported = Some(value);
                break;
            }
        }
        assert_eq!(reported, Some(1_000));
    }

    #[test]
    fn a_faster_speed_writes_fewer_frames() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("tone.wav");
        write_wav(&path, 200);
        let frames = Arc::new(AtomicU64::new(0));
        let closes = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&frames);
        let close_counter = Arc::clone(&closes);
        let player = Player::spawn_with(Box::new(move |rate, channels| {
            Ok(Box::new(CountingSink {
                rate,
                channels,
                frames: Arc::clone(&counter),
                closes: Arc::clone(&close_counter),
                gate_after: u64::MAX,
                gate: Arc::new(AtomicBool::new(true)),
                engaged: false,
            }) as Box<dyn Output>)
        }));
        player.set_dsp(DspSettings {
            speed: 2.0,
            ..DspSettings::default()
        });
        player.play(&path);

        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Some(event) = player.recv_timeout(Duration::from_millis(50))
                && matches!(event, PlayerEvent::TrackEnded { .. })
            {
                break;
            }
        }
        let written = frames.load(Ordering::SeqCst);
        // 1 600 decoded frames at double speed should reach the sink as about 800.
        assert!((600..=1_000).contains(&written), "wrote {written} frames");
    }

    #[test]
    fn the_preloaded_track_starts_without_closing_the_output() {
        let dir = tempfile::tempdir().expect("tempdir");
        let first = dir.path().join("first.wav");
        let second = dir.path().join("second.wav");
        write_wav(&first, 100);
        write_wav(&second, 100);
        let frames = Arc::new(AtomicU64::new(0));
        let closes = Arc::new(AtomicU64::new(0));
        let gate = Arc::new(AtomicBool::new(false));
        let counter = Arc::clone(&frames);
        let close_counter = Arc::clone(&closes);
        let gate_for_sink = Arc::clone(&gate);
        let player = Player::spawn_with(Box::new(move |rate, channels| {
            Ok(Box::new(CountingSink {
                rate,
                channels,
                frames: Arc::clone(&counter),
                closes: Arc::clone(&close_counter),
                gate_after: 800,
                gate: Arc::clone(&gate_for_sink),
                engaged: false,
            }) as Box<dyn Output>)
        }));
        player.play(&first);
        player.set_upcoming(vec![second.clone()]);

        let mut advanced = false;
        let mut ended = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            if let Some(event) = player.recv_timeout(Duration::from_millis(50)) {
                match event {
                    PlayerEvent::TrackAdvanced { path, .. } => {
                        assert_eq!(path, second);
                        advanced = true;
                        assert_eq!(
                            closes.load(Ordering::SeqCst),
                            0,
                            "the output closed at the track boundary"
                        );
                        gate.store(true, Ordering::SeqCst);
                    }
                    PlayerEvent::TrackEnded { path } => {
                        assert_eq!(path, second);
                        ended = true;
                        break;
                    }
                    _ => {}
                }
            }
        }
        assert!(advanced, "the preloaded track never started");
        assert!(ended, "the second track did not end");
        let written = frames.load(Ordering::SeqCst);
        assert!(written >= 1_500, "wrote {written} of 1 600 frames");
    }

    #[test]
    fn a_missing_file_reports_an_error() {
        let player = fake_player();
        player.play("/nonexistent/utahime-test.flac");
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut error = None;
        while Instant::now() < deadline {
            if let Some(PlayerEvent::Error(message)) =
                player.recv_timeout(Duration::from_millis(50))
            {
                error = Some(message);
                break;
            }
        }
        assert!(error.is_some_and(|message| message.contains("Could not play")));
    }
}
