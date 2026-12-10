//! Decoding, audio output, and the playback engine for Utahime.
//!
//! The crate is UI-agnostic. It opens files with symphonia, writes interleaved `f32` samples
//! to an [`Output`], and exposes a command/event [`Player`] handle.

#[cfg(target_os = "linux")]
mod alsa;
mod decode;
mod dsp;
mod output;
mod player;

pub use decode::{AudioSource, SourceFormat};
pub use dsp::{
    BAND_FREQUENCIES, BANDS, DspChain, DspSettings, EqualizerPreset, MAX_GAIN_DB, MAX_SPEED,
    MIN_SPEED,
};
pub use output::{NullOutput, Output, system_output};
pub use player::{OutputFactory, Player, PlayerCommand, PlayerEvent, PlayerState, ReplayGain};

/// Errors from decoding or audio output.
#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    /// A file could not be read.
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    /// The container or codec is not supported by this build.
    #[error("unsupported audio format: {0}")]
    UnsupportedFormat(String),
    /// A packet could not be decoded.
    #[error("decoding failed: {0}")]
    Decode(String),
    /// The audio device rejected a write or control call.
    #[error("audio output error: {0}")]
    Output(String),
    /// No usable audio device or backend exists.
    #[error("no audio output device: {0}")]
    NoDevice(String),
}
