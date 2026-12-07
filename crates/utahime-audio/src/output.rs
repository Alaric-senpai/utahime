//! Audio output abstraction and the real-time silent fallback.

use std::time::Duration;

use crate::AudioError;

/// A sink that accepts interleaved `f32` samples.
///
/// Implementations block until the device can accept the samples, so the playback thread is
/// paced by the device instead of spinning.
pub trait Output: Send {
    /// Samples per second the sink was opened with.
    fn sample_rate(&self) -> u32;
    /// Interleaved channels the sink was opened with.
    fn channels(&self) -> u16;
    /// Writes interleaved samples, blocking while the device buffer is full.
    fn write(&mut self, samples: &[f32]) -> Result<(), AudioError>;
    /// Stops consuming audio without closing the device.
    fn pause(&mut self) -> Result<(), AudioError>;
    /// Resumes after [`Output::pause`].
    fn resume(&mut self) -> Result<(), AudioError>;
    /// Discards buffered audio, used before a seek or stop.
    fn flush(&mut self) -> Result<(), AudioError>;
    /// Milliseconds of audio still queued in the device.
    fn queued_ms(&self) -> u64;
    /// Releases the device. Further writes must not be attempted.
    fn close(&mut self);
}

/// A sink used when no audio device is available.
///
/// It sleeps for the duration of each write, so the player still advances, emits positions,
/// and reaches the end of a track at the right time. Playback is simply silent.
#[derive(Debug)]
pub struct NullOutput {
    sample_rate: u32,
    channels: u16,
    paused: bool,
}

impl NullOutput {
    /// Creates a silent sink matching `sample_rate` and `channels`.
    #[must_use]
    pub fn new(sample_rate: u32, channels: u16) -> Self {
        Self {
            sample_rate: sample_rate.max(1),
            channels: channels.max(1),
            paused: false,
        }
    }
}

impl Output for NullOutput {
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn channels(&self) -> u16 {
        self.channels
    }

    fn write(&mut self, samples: &[f32]) -> Result<(), AudioError> {
        if self.paused {
            return Ok(());
        }
        let frames = samples.len() / usize::from(self.channels);
        let micros = frames as u64 * 1_000_000 / u64::from(self.sample_rate);
        std::thread::sleep(Duration::from_micros(micros));
        Ok(())
    }

    fn pause(&mut self) -> Result<(), AudioError> {
        self.paused = true;
        Ok(())
    }

    fn resume(&mut self) -> Result<(), AudioError> {
        self.paused = false;
        Ok(())
    }

    fn flush(&mut self) -> Result<(), AudioError> {
        Ok(())
    }

    fn queued_ms(&self) -> u64 {
        0
    }

    fn close(&mut self) {}
}

/// Opens the platform's default output.
///
/// Linux uses ALSA through a runtime-loaded `libasound`, so no development headers are needed
/// at build time. Other platforms report that they have no backend yet.
pub fn system_output(sample_rate: u32, channels: u16) -> Result<Box<dyn Output>, AudioError> {
    #[cfg(target_os = "linux")]
    {
        Ok(Box::new(crate::alsa::AlsaOutput::open(
            sample_rate,
            channels,
        )?))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (sample_rate, channels);
        Err(AudioError::NoDevice(
            "no audio output backend for this platform yet".to_owned(),
        ))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A sink that records writes without using a device.
    #[derive(Default)]
    pub struct FakeOutput {
        pub written_frames: u64,
        pub paused: bool,
        pub flushed: bool,
        pub rate: u32,
        pub channels: u16,
    }

    impl FakeOutput {
        pub fn new(rate: u32, channels: u16) -> Self {
            Self {
                rate,
                channels,
                ..Self::default()
            }
        }
    }

    impl Output for FakeOutput {
        fn sample_rate(&self) -> u32 {
            self.rate
        }

        fn channels(&self) -> u16 {
            self.channels
        }

        fn write(&mut self, samples: &[f32]) -> Result<(), AudioError> {
            self.written_frames += (samples.len() / usize::from(self.channels.max(1))) as u64;
            Ok(())
        }

        fn pause(&mut self) -> Result<(), AudioError> {
            self.paused = true;
            Ok(())
        }

        fn resume(&mut self) -> Result<(), AudioError> {
            self.paused = false;
            Ok(())
        }

        fn flush(&mut self) -> Result<(), AudioError> {
            self.flushed = true;
            Ok(())
        }

        fn queued_ms(&self) -> u64 {
            0
        }

        fn close(&mut self) {}
    }

    #[test]
    fn null_output_paces_in_real_time() {
        let mut output = NullOutput::new(8_000, 1);
        let samples = vec![0.0; 800];
        let started = std::time::Instant::now();
        output.write(&samples).expect("write");
        assert!(started.elapsed() >= Duration::from_millis(90));
    }

    #[test]
    fn null_output_does_not_wait_while_paused() {
        let mut output = NullOutput::new(8_000, 1);
        output.pause().expect("pause");
        let samples = vec![0.0; 800];
        let started = std::time::Instant::now();
        output.write(&samples).expect("write");
        assert!(started.elapsed() < Duration::from_millis(50));
    }
}
