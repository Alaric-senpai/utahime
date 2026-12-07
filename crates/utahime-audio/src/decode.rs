//! Decoding local files to interleaved `f32` samples with symphonia.
//!
//! A [`AudioSource`] is a pull-based decoder. The playback thread asks for one chunk at a
//! time, writes it to the output, then checks for commands. Nothing here touches the UI or
//! the audio device.

use std::fs::File;
use std::path::Path;

use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::Time;

use crate::AudioError;

/// Sample rate and channel count of the audio being decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceFormat {
    /// Samples per second.
    pub sample_rate: u32,
    /// Interleaved channels.
    pub channels: u16,
}

/// A track opened for decoding.
pub struct AudioSource {
    reader: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    format: SourceFormat,
    duration_ms: u64,
    finished: bool,
}

impl std::fmt::Debug for AudioSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AudioSource")
            .field("format", &self.format)
            .field("duration_ms", &self.duration_ms)
            .field("finished", &self.finished)
            .finish_non_exhaustive()
    }
}

impl AudioSource {
    /// Opens `path` and prepares its first audio track for decoding.
    pub fn open(path: &Path) -> Result<Self, AudioError> {
        let file = File::open(path)?;
        let stream = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(extension) = path.extension().and_then(|ext| ext.to_str()) {
            hint.with_extension(extension);
        }

        let format = symphonia::default::get_probe()
            .probe(
                &hint,
                stream,
                FormatOptions::default(),
                MetadataOptions::default(),
            )
            .map_err(|error| AudioError::UnsupportedFormat(error.to_string()))?;

        let (track_id, sample_rate, channels, duration_ms, decoder) = {
            let track = format.first_track_known_codec(TrackType::Audio).ok_or(
                AudioError::UnsupportedFormat("no decodable audio track".to_owned()),
            )?;
            let params = track
                .codec_params
                .as_ref()
                .and_then(|params| params.audio())
                .ok_or(AudioError::UnsupportedFormat(
                    "missing audio codec parameters".to_owned(),
                ))?;
            let sample_rate = params.sample_rate.unwrap_or(44_100).max(1);
            let channels = params
                .channels
                .as_ref()
                .map(|channels| channels.count())
                .filter(|count| *count > 0)
                .unwrap_or(2)
                .min(32) as u16;
            let duration_ms = track
                .num_frames
                .map(|frames| frames.saturating_mul(1_000) / u64::from(sample_rate))
                .unwrap_or(0);
            let decoder = symphonia::default::get_codecs()
                .make_audio_decoder(params, &AudioDecoderOptions::default())
                .map_err(|error| AudioError::UnsupportedFormat(error.to_string()))?;
            (track.id, sample_rate, channels, duration_ms, decoder)
        };

        Ok(Self {
            reader: format,
            decoder,
            track_id,
            format: SourceFormat {
                sample_rate,
                channels,
            },
            duration_ms,
            finished: false,
        })
    }

    /// The current sample rate and channel count. This can change after the first decode if
    /// the container did not describe the stream precisely.
    #[must_use]
    pub fn format(&self) -> SourceFormat {
        self.format
    }

    /// Duration in milliseconds, or zero when the container does not report it.
    #[must_use]
    pub fn duration_ms(&self) -> u64 {
        self.duration_ms
    }

    /// Whether the source has no more audio.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.finished
    }

    /// Decodes the next chunk into `out`, replacing its contents.
    ///
    /// Returns `false` at the end of the stream. Decode errors on individual packets are
    /// skipped, because one bad frame should not stop a track.
    pub fn next_chunk(&mut self, out: &mut Vec<f32>) -> Result<bool, AudioError> {
        loop {
            let packet = match self.reader.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => {
                    self.finished = true;
                    return Ok(false);
                }
                Err(Error::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(Error::IoError(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                    self.finished = true;
                    return Ok(false);
                }
                Err(error) => return Err(AudioError::Decode(error.to_string())),
            };

            if packet.track_id != self.track_id {
                continue;
            }

            match self.decoder.decode(&packet) {
                Ok(buffer) => {
                    let spec = buffer.spec();
                    self.format = SourceFormat {
                        sample_rate: spec.rate().max(1),
                        channels: spec.channels().count().clamp(1, 32) as u16,
                    };
                    let samples = buffer.samples_interleaved();
                    if samples == 0 {
                        continue;
                    }
                    out.resize(samples, 0.0);
                    buffer.copy_to_slice_interleaved(&mut out[..]);
                    return Ok(true);
                }
                Err(Error::DecodeError(_) | Error::IoError(_)) => continue,
                Err(Error::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(error) => return Err(AudioError::Decode(error.to_string())),
            }
        }
    }

    /// Seeks to `position_ms`. The next chunk starts at or just before that position.
    pub fn seek(&mut self, position_ms: u64) -> Result<(), AudioError> {
        let time = Time::from_millis_u64(position_ms);
        self.reader
            .seek(
                SeekMode::Accurate,
                SeekTo::Time {
                    time,
                    track_id: Some(self.track_id),
                },
            )
            .map_err(|error| AudioError::Decode(error.to_string()))?;
        self.decoder.reset();
        self.finished = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::{Path, PathBuf};

    /// Writes an original 16-bit mono PCM sine WAV. The fixture is generated here rather than
    /// bundled, so the repository ships no third-party audio.
    fn write_wav(path: &Path, seconds: f32) {
        let rate = 8_000u32;
        let samples = (rate as f32 * seconds) as u32;
        let mut pcm = Vec::with_capacity(samples as usize * 2);
        for n in 0..samples {
            let phase = (n as f32) * 440.0 * std::f32::consts::TAU / rate as f32;
            let value = (phase.sin() * 8_000.0) as i16;
            pcm.extend_from_slice(&value.to_le_bytes());
        }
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
        let mut handle = File::create(path).expect("create wav");
        handle.write_all(&file).expect("write wav");
    }

    fn fixture(seconds: f32) -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("fixture.wav");
        write_wav(&path, seconds);
        (dir, path)
    }

    #[test]
    fn opens_a_wav_and_reports_its_format() {
        let (_dir, path) = fixture(0.5);
        let source = AudioSource::open(&path).expect("open");
        assert_eq!(
            source.format(),
            SourceFormat {
                sample_rate: 8_000,
                channels: 1
            }
        );
        assert_eq!(source.duration_ms(), 500);
    }

    #[test]
    fn decodes_audio_chunks_until_the_end() {
        let (_dir, path) = fixture(0.2);
        let mut source = AudioSource::open(&path).expect("open");
        let mut samples = Vec::new();
        let mut chunks = 0;
        while source.next_chunk(&mut samples).expect("decode") {
            assert!(!samples.is_empty());
            chunks += 1;
        }
        assert!(chunks > 0);
        assert!(source.is_finished());
    }

    #[test]
    fn seek_restarts_decoding() {
        let (_dir, path) = fixture(1.0);
        let mut source = AudioSource::open(&path).expect("open");
        let mut samples = Vec::new();
        source.next_chunk(&mut samples).expect("first chunk");
        source.seek(750).expect("seek");
        assert!(!source.is_finished());
        assert!(source.next_chunk(&mut samples).expect("decode after seek"));
    }

    #[test]
    fn unsupported_bytes_fail_instead_of_panicking() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("broken.mp3");
        std::fs::write(&path, b"this is not audio").expect("write");
        assert!(AudioSource::open(&path).is_err());
    }
}
