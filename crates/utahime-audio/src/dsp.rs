//! Tone and time controls applied to decoded audio.
//!
//! The chain is plain `f32` math with no device or UI dependency: a ten-band peaking equalizer,
//! a low-shelf bass boost, a small feedback reverb, a stereo width control, and a linear
//! resampler for playback speed. The playback thread owns one [`DspChain`] and feeds it every
//! decoded chunk.

use crate::decode::SourceFormat;

/// Number of equalizer bands.
pub const BANDS: usize = 10;

/// Centre frequency of each equalizer band, in hertz.
pub const BAND_FREQUENCIES: [f32; BANDS] = [
    32.0, 64.0, 125.0, 250.0, 500.0, 1_000.0, 2_000.0, 4_000.0, 8_000.0, 16_000.0,
];

/// The largest boost or cut one band accepts, in decibels.
pub const MAX_GAIN_DB: f32 = 12.0;

/// The fastest and slowest playback speeds the resampler supports.
pub const MIN_SPEED: f32 = 0.5;
/// The fastest playback speed the resampler supports.
pub const MAX_SPEED: f32 = 2.0;

/// Everything the DSP chain applies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DspSettings {
    /// Per-band gain in decibels, from `-MAX_GAIN_DB` to `+MAX_GAIN_DB`.
    pub equalizer: [f32; BANDS],
    /// Bass boost, 0 for off and 1 for the full shelf.
    pub bass_boost: f32,
    /// Reverb send, 0 for dry and 1 for the wettest mix.
    pub reverb: f32,
    /// Stereo width: 0 is mono, 1 leaves the mix alone, 2 doubles the side signal.
    pub sound_field: f32,
    /// Playback speed, from [`MIN_SPEED`] to [`MAX_SPEED`].
    pub speed: f32,
    /// Preamp gain in decibels, applied before the equalizer, from -12 to +12.
    pub preamp: f32,
}

impl Default for DspSettings {
    fn default() -> Self {
        Self {
            equalizer: [0.0; BANDS],
            bass_boost: 0.0,
            reverb: 0.0,
            sound_field: 1.0,
            speed: 1.0,
            preamp: 0.0,
        }
    }
}

impl DspSettings {
    /// Clamps every value into its supported range.
    #[must_use]
    pub fn clamped(self) -> Self {
        let mut equalizer = self.equalizer;
        for gain in &mut equalizer {
            *gain = gain.clamp(-MAX_GAIN_DB, MAX_GAIN_DB);
        }
        Self {
            equalizer,
            bass_boost: self.bass_boost.clamp(0.0, 1.0),
            reverb: self.reverb.clamp(0.0, 1.0),
            sound_field: self.sound_field.clamp(0.0, 2.0),
            speed: self.speed.clamp(MIN_SPEED, MAX_SPEED),
            preamp: self.preamp.clamp(-12.0, 12.0),
        }
    }

    /// Whether the chain would leave audio untouched.
    #[must_use]
    pub fn is_flat(&self) -> bool {
        self.equalizer.iter().all(|gain| gain.abs() < 0.01)
            && self.bass_boost <= 0.0
            && self.reverb <= 0.0
            && (self.sound_field - 1.0).abs() < 0.01
            && (self.speed - 1.0).abs() < 0.000_1
            && self.preamp.abs() < 0.01
    }
}

/// A named equalizer curve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EqualizerPreset {
    /// A gentle loudness curve.
    Normal,
    /// Lifted lows and air, soft mids.
    Classical,
    /// Strong lows with a light top.
    Dance,
    /// No change at all.
    Flat,
    /// A warm, even curve.
    Folk,
    /// Scooped mids with hard lows and highs.
    HeavyMetal,
    /// Deep lows and a crisp top.
    HipHop,
    /// Warm lows, restrained midrange, open top.
    Jazz,
    /// A smile curve for vocals and synths.
    Pop,
    /// Pushed lows and highs with a flat middle.
    Rock,
}

impl EqualizerPreset {
    /// Every preset, in display order.
    pub const ALL: [EqualizerPreset; 10] = [
        EqualizerPreset::Normal,
        EqualizerPreset::Classical,
        EqualizerPreset::Dance,
        EqualizerPreset::Flat,
        EqualizerPreset::Folk,
        EqualizerPreset::HeavyMetal,
        EqualizerPreset::HipHop,
        EqualizerPreset::Jazz,
        EqualizerPreset::Pop,
        EqualizerPreset::Rock,
    ];

    /// The name shown in the interface.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            EqualizerPreset::Normal => "Normal",
            EqualizerPreset::Classical => "Classical",
            EqualizerPreset::Dance => "Dance",
            EqualizerPreset::Flat => "Flat",
            EqualizerPreset::Folk => "Folk",
            EqualizerPreset::HeavyMetal => "Heavy Metal",
            EqualizerPreset::HipHop => "Hip-hop",
            EqualizerPreset::Jazz => "Jazz",
            EqualizerPreset::Pop => "Pop",
            EqualizerPreset::Rock => "Rock",
        }
    }

    /// The per-band gains in decibels.
    #[must_use]
    pub fn gains(self) -> [f32; BANDS] {
        match self {
            EqualizerPreset::Normal => [2.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 1.5, 2.0],
            EqualizerPreset::Classical => [4.0, 3.0, 2.0, 1.0, 0.0, 0.0, 0.0, 1.0, 2.5, 3.5],
            EqualizerPreset::Dance => [6.0, 5.0, 2.5, 0.0, 0.0, -1.0, -1.5, 0.0, 1.5, 2.5],
            EqualizerPreset::Flat => [0.0; BANDS],
            EqualizerPreset::Folk => [2.5, 1.5, 0.5, 1.0, 1.5, 1.5, 0.5, 0.5, 0.0, 0.0],
            EqualizerPreset::HeavyMetal => [6.0, 5.0, 1.0, -2.0, -3.0, -0.5, 2.0, 4.5, 5.5, 4.5],
            EqualizerPreset::HipHop => [6.5, 5.5, 3.0, 1.0, 0.0, -1.0, 0.5, 1.0, 2.0, 2.5],
            EqualizerPreset::Jazz => [3.5, 2.5, 1.5, 2.0, 0.0, -0.5, 0.0, 1.0, 2.0, 3.0],
            EqualizerPreset::Pop => [-1.0, 0.0, 2.0, 4.0, 4.0, 2.0, 0.0, -0.5, -1.0, -1.0],
            EqualizerPreset::Rock => [5.0, 4.0, 2.0, 0.0, -1.0, 0.0, 1.0, 2.5, 3.5, 4.0],
        }
    }

    /// Whether `gains` matches this preset, within knob precision.
    #[must_use]
    pub fn matches(self, gains: &[f32; BANDS]) -> bool {
        self.gains()
            .iter()
            .zip(gains)
            .all(|(preset, gain)| (preset - gain).abs() < 0.25)
    }
}

/// A second-order section in transposed direct form II.
#[derive(Debug, Clone, Copy, Default)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Biquad {
    /// The pass-through coefficients, so an idle filter leaves audio alone.
    const fn identity() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    /// A peaking filter centred on `frequency` with quality factor `q`.
    fn peaking(rate: f32, frequency: f32, q: f32, gain_db: f32) -> Self {
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = angular(rate, frequency);
        let alpha = w0.sin() / (2.0 * q);
        let cos = w0.cos();
        Self::normalized(
            1.0 + alpha * a,
            -2.0 * cos,
            1.0 - alpha * a,
            1.0 + alpha / a,
            -2.0 * cos,
            1.0 - alpha / a,
        )
    }

    /// A low shelf that lifts everything below `frequency`.
    fn low_shelf(rate: f32, frequency: f32, gain_db: f32) -> Self {
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = angular(rate, frequency);
        let alpha = w0.sin() / 2.0 * 2.0f32.sqrt();
        let cos = w0.cos();
        let root = 2.0 * a.sqrt() * alpha;
        Self::normalized(
            a * ((a + 1.0) - (a - 1.0) * cos + root),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
            a * ((a + 1.0) - (a - 1.0) * cos - root),
            (a + 1.0) + (a - 1.0) * cos + root,
            -2.0 * ((a - 1.0) + (a + 1.0) * cos),
            (a + 1.0) + (a - 1.0) * cos - root,
        )
    }

    fn normalized(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> Self {
        let a0 = if a0.abs() > f32::EPSILON { a0 } else { 1.0 };
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    fn process(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }

    fn clear(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }
}

/// Angular frequency, kept below Nyquist so the coefficients stay finite.
fn angular(rate: f32, frequency: f32) -> f32 {
    let rate = rate.max(8_000.0);
    let frequency = frequency.clamp(20.0, rate * 0.45);
    std::f32::consts::TAU * frequency / rate
}

/// One delay line with a damping low-pass, as in a Schroeder reverb.
#[derive(Debug, Default)]
struct Comb {
    buffer: Vec<f32>,
    index: usize,
    store: f32,
}

impl Comb {
    fn new(length: usize) -> Self {
        Self {
            buffer: vec![0.0; length.max(1)],
            index: 0,
            store: 0.0,
        }
    }

    fn process(&mut self, input: f32, feedback: f32, damping: f32) -> f32 {
        let output = self.buffer[self.index];
        self.store = output * (1.0 - damping) + self.store * damping;
        self.buffer[self.index] = input + self.store * feedback;
        self.index = (self.index + 1) % self.buffer.len();
        output
    }

    fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.index = 0;
        self.store = 0.0;
    }
}

/// An all-pass section that thickens the reverb tail.
#[derive(Debug, Default)]
struct Allpass {
    buffer: Vec<f32>,
    index: usize,
}

impl Allpass {
    fn new(length: usize) -> Self {
        Self {
            buffer: vec![0.0; length.max(1)],
            index: 0,
        }
    }

    fn process(&mut self, input: f32) -> f32 {
        let buffered = self.buffer[self.index];
        self.buffer[self.index] = input + buffered * 0.5;
        self.index = (self.index + 1) % self.buffer.len();
        buffered - input
    }

    fn clear(&mut self) {
        self.buffer.fill(0.0);
        self.index = 0;
    }
}

/// Freeverb-style comb and all-pass delays, one set per channel.
#[derive(Debug)]
struct Reverb {
    combs: Vec<Comb>,
    allpasses: Vec<Allpass>,
}

impl Reverb {
    /// Delay lengths in samples at 44.1 kHz; scaled for the real rate.
    const COMB_LENGTHS: [usize; 4] = [1_116, 1_188, 1_277, 1_356];
    const ALLPASS_LENGTHS: [usize; 2] = [556, 441];
    /// Offset applied to the right channel's delays for a wider tail.
    const STEREO_SPREAD: usize = 23;
    const FEEDBACK: f32 = 0.78;
    const DAMPING: f32 = 0.2;
    const INPUT_GAIN: f32 = 0.08;

    fn new(rate: u32, channels: usize) -> Self {
        let scale = rate.max(1) as f32 / 44_100.0;
        let scale = scale.clamp(0.5, 4.0);
        let scaled = |length: usize| ((length as f32 * scale).round() as usize).max(1);
        let mut combs = Vec::with_capacity(4 * channels);
        let mut allpasses = Vec::with_capacity(2 * channels);
        for channel in 0..channels {
            let spread = if channel % 2 == 0 {
                0
            } else {
                Self::STEREO_SPREAD
            };
            for length in Self::COMB_LENGTHS {
                combs.push(Comb::new(scaled(length + spread)));
            }
            for length in Self::ALLPASS_LENGTHS {
                allpasses.push(Allpass::new(scaled(length + spread)));
            }
        }
        Self { combs, allpasses }
    }

    /// Adds the reverb tail to `frame` in place.
    fn process(&mut self, frame: &mut [f32], wet: f32) {
        if wet <= 0.0 {
            return;
        }
        for (channel, sample) in frame.iter_mut().enumerate() {
            let input = *sample * Self::INPUT_GAIN;
            let base = channel * 4;
            let mut tail = 0.0;
            for comb in 0..4 {
                tail += self.combs[base + comb].process(input, Self::FEEDBACK, Self::DAMPING);
            }
            tail *= 0.25;
            let base = channel * 2;
            for allpass in 0..2 {
                tail = self.allpasses[base + allpass].process(tail);
            }
            *sample = *sample * (1.0 - 0.5 * wet) + tail * (1.5 * wet);
        }
    }

    fn clear(&mut self) {
        for comb in &mut self.combs {
            comb.clear();
        }
        for allpass in &mut self.allpasses {
            allpass.clear();
        }
    }
}

/// Streaming linear-interpolation resampler.
///
/// It keeps the previous chunk's last frame and a fractional read position so speed changes do
/// not introduce a seam at chunk boundaries. Linear interpolation is enough for the modest
/// speed range; it shifts pitch along with tempo, which is documented in the decision record.
#[derive(Debug, Default)]
struct Resampler {
    position: f64,
    last: Vec<f32>,
    started: bool,
}

impl Resampler {
    fn process(&mut self, input: &[f32], channels: usize, speed: f32) -> Vec<f32> {
        let channels = channels.max(1);
        let frames = input.len() / channels;
        if frames == 0 {
            return Vec::new();
        }
        if self.last.len() != channels {
            self.last = vec![0.0; channels];
            self.started = false;
        }
        if !self.started {
            self.position = 0.0;
            self.started = true;
        }

        let mut padded = Vec::with_capacity((frames + 1) * channels);
        padded.extend_from_slice(&self.last);
        padded.extend_from_slice(input);

        let step = f64::from(speed.clamp(MIN_SPEED, MAX_SPEED));
        let limit = frames as f64 - 1.0;
        let mut position = self.position;
        let mut out = Vec::with_capacity(((frames as f64 / step) as usize + 2) * channels);
        while position < limit {
            // `padded` holds the previous chunk's last frame before the input, so position `p`
            // is padded index `p + 1`. Negative positions interpolate across the seam.
            let index = position.floor() as isize;
            let fraction = (position - index as f64) as f32;
            let first = ((index + 1) as usize) * channels;
            let second = first + channels;
            for channel in 0..channels {
                let a = padded[first + channel];
                let b = padded[second + channel];
                out.push(a + (b - a) * fraction);
            }
            position += step;
        }
        self.position = position - frames as f64;
        self.last.copy_from_slice(&input[(frames - 1) * channels..]);
        out
    }

    fn clear(&mut self) {
        self.position = 0.0;
        self.last.clear();
        self.started = false;
    }
}

/// The whole chain for one output format.
#[derive(Debug)]
pub struct DspChain {
    format: SourceFormat,
    settings: DspSettings,
    equalizer: Vec<Biquad>,
    bass: Vec<Biquad>,
    reverb: Reverb,
    resampler: Resampler,
}

impl DspChain {
    /// Builds a chain for `format` with flat settings.
    #[must_use]
    pub fn new(format: SourceFormat) -> Self {
        let settings = DspSettings::default();
        let channels = usize::from(format.channels.max(1));
        Self {
            format,
            settings,
            equalizer: vec![Biquad::identity(); BANDS * channels],
            bass: vec![Biquad::identity(); channels],
            reverb: Reverb::new(format.sample_rate, channels),
            resampler: Resampler::default(),
        }
    }

    /// The format the chain was built for.
    #[must_use]
    pub fn format(&self) -> SourceFormat {
        self.format
    }

    /// Replaces the settings, recomputing coefficients only when something changed.
    pub fn update(&mut self, settings: DspSettings) {
        let settings = settings.clamped();
        if settings == self.settings {
            return;
        }
        if settings.equalizer != self.settings.equalizer {
            let channels = usize::from(self.format.channels.max(1));
            for (index, gain) in settings.equalizer.iter().enumerate() {
                for channel in 0..channels {
                    self.equalizer[index * channels + channel] = Biquad::peaking(
                        self.format.sample_rate as f32,
                        BAND_FREQUENCIES[index],
                        1.41,
                        *gain,
                    );
                }
            }
        }
        if settings.bass_boost != self.settings.bass_boost {
            // Full boost is a strong but polite 9 dB shelf, not a subsonic blast.
            let gain = settings.bass_boost * 9.0;
            for filter in &mut self.bass {
                *filter = Biquad::low_shelf(self.format.sample_rate as f32, 110.0, gain);
            }
        }
        self.settings = settings;
    }

    /// Clears filter state and reverb tails, for a seek or a new track.
    pub fn reset(&mut self) {
        for filter in &mut self.equalizer {
            filter.clear();
        }
        for filter in &mut self.bass {
            filter.clear();
        }
        self.reverb.clear();
        self.resampler.clear();
    }

    /// Applies the chain to interleaved samples in place.
    pub fn process(&mut self, samples: &mut Vec<f32>) {
        let channels = usize::from(self.format.channels.max(1));
        if samples.len() < channels {
            return;
        }
        let settings = self.settings;
        if settings.is_flat() {
            return;
        }
        for frame in samples.chunks_exact_mut(channels) {
            for (channel, sample) in frame.iter_mut().enumerate() {
                let mut value = *sample;
                for band in 0..BANDS {
                    value = self.equalizer[band * channels + channel].process(value);
                }
                value = self.bass[channel].process(value);
                *sample = value;
            }
            self.reverb.process(frame, settings.reverb);
            if channels >= 2 {
                let (left, right) = frame.split_at_mut(1);
                let mid = (left[0] + right[0]) * 0.5;
                let side = (left[0] - right[0]) * 0.5 * settings.sound_field;
                left[0] = mid + side;
                right[0] = mid - side;
            }
            if settings.preamp.abs() > 0.01 {
                let boost = 10f32.powf(settings.preamp / 20.0);
                for sample in frame.iter_mut() {
                    *sample *= boost;
                }
            }
        }

        if (settings.speed - 1.0).abs() > 0.000_1 {
            let resampled = self.resampler.process(samples, channels, settings.speed);
            samples.clear();
            samples.extend_from_slice(&resampled);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format() -> SourceFormat {
        SourceFormat {
            sample_rate: 8_000,
            channels: 2,
        }
    }

    fn tone(frequency: f32, frames: usize, amplitude: f32) -> Vec<f32> {
        let rate = format().sample_rate as f32;
        let mut samples = Vec::with_capacity(frames * 2);
        for frame in 0..frames {
            let phase = frame as f32 * frequency * std::f32::consts::TAU / rate;
            let value = phase.sin() * amplitude;
            samples.push(value);
            samples.push(value);
        }
        samples
    }

    /// Peak level of the first channel, ignoring the start-up transient.
    fn peak(samples: &[f32]) -> f32 {
        samples
            .iter()
            .skip(64)
            .step_by(2)
            .fold(0.0f32, |peak, sample| peak.max(sample.abs()))
    }

    fn frame_count(samples: &[f32]) -> usize {
        samples.len() / 2
    }

    #[test]
    fn flat_settings_leave_audio_untouched() {
        let mut chain = DspChain::new(format());
        let original = tone(440.0, 1_000, 0.5);
        let mut samples = original.clone();
        chain.process(&mut samples);
        assert_eq!(samples, original);
    }

    #[test]
    fn a_band_boost_raises_its_frequency_and_cut_lowers_it() {
        let mut chain = DspChain::new(format());
        let mut equalizer = [0.0; BANDS];
        equalizer[5] = MAX_GAIN_DB; // 1 kHz
        chain.update(DspSettings {
            equalizer,
            ..DspSettings::default()
        });
        let mut boosted = tone(1_000.0, 4_000, 0.2);
        chain.process(&mut boosted);
        assert!(peak(&boosted) > 0.2 * 2.5, "peak was {}", peak(&boosted));

        equalizer[5] = -MAX_GAIN_DB;
        chain.update(DspSettings {
            equalizer,
            ..DspSettings::default()
        });
        chain.reset();
        let mut cut = tone(1_000.0, 4_000, 0.2);
        chain.process(&mut cut);
        assert!(peak(&cut) < 0.2 * 0.5, "peak was {}", peak(&cut));
    }

    #[test]
    fn bass_boost_lifts_lows_more_than_highs() {
        let mut chain = DspChain::new(format());
        chain.update(DspSettings {
            bass_boost: 1.0,
            ..DspSettings::default()
        });
        let mut low = tone(60.0, 4_000, 0.2);
        chain.process(&mut low);
        chain.reset();
        let mut high = tone(6_000.0, 4_000, 0.2);
        chain.process(&mut high);
        assert!(
            peak(&low) > peak(&high) * 1.5,
            "low {} high {}",
            peak(&low),
            peak(&high)
        );
    }

    #[test]
    fn a_narrow_sound_field_makes_stereo_mono() {
        let mut chain = DspChain::new(format());
        chain.update(DspSettings {
            sound_field: 0.0,
            ..DspSettings::default()
        });
        let mut samples = Vec::new();
        for _ in 0..100 {
            samples.push(0.5);
            samples.push(-0.25);
        }
        chain.process(&mut samples);
        for frame in samples.as_chunks::<2>().0 {
            assert!((frame[0] - frame[1]).abs() < 1e-6);
        }
    }

    #[test]
    fn a_wide_sound_field_separates_the_channels() {
        let mut chain = DspChain::new(format());
        chain.update(DspSettings {
            sound_field: 2.0,
            ..DspSettings::default()
        });
        let mut samples = Vec::new();
        for _ in 0..100 {
            samples.push(0.5);
            samples.push(-0.25);
        }
        chain.process(&mut samples);
        let frame = &samples[samples.len() - 2..];
        assert!((frame[0] - frame[1]).abs() > 0.7);
    }

    #[test]
    fn reverb_adds_a_tail_after_the_input_stops() {
        let mut chain = DspChain::new(format());
        chain.update(DspSettings {
            reverb: 1.0,
            ..DspSettings::default()
        });
        let mut burst = vec![0.0; 8_000 * 2];
        burst[0] = 0.5;
        burst[1] = 0.5;
        chain.process(&mut burst);
        let tail: f32 = burst[3_000 * 2..].iter().map(|value| value.abs()).sum();
        assert!(tail > 0.0, "reverb left no tail");
    }

    #[test]
    fn speed_changes_the_frame_count_without_dropping_the_boundary() {
        let mut chain = DspChain::new(format());
        let mut settings = DspSettings {
            speed: 0.5,
            ..DspSettings::default()
        };
        chain.update(settings);
        let mut samples = tone(440.0, 1_000, 0.3);
        chain.process(&mut samples);
        // The first chunk emits roughly twice as many frames.
        assert!(frame_count(&samples) > 1_900, "{}", frame_count(&samples));

        settings.speed = 2.0;
        chain.update(settings);
        chain.reset();
        let mut fast = tone(440.0, 1_000, 0.3);
        chain.process(&mut fast);
        assert!(frame_count(&fast) < 600, "{}", frame_count(&fast));
    }

    #[test]
    fn consecutive_chunks_keep_the_resampler_in_step() {
        let mut chain = DspChain::new(format());
        // Speed 1 takes the untouched path, so use a faster rate.
        let settings = DspSettings {
            speed: 1.5,
            ..DspSettings::default()
        };
        chain.update(settings);
        let first = tone(440.0, 480, 0.3);
        let second = tone(440.0, 480, 0.3);
        let mut a = first.clone();
        let mut b = second.clone();
        chain.process(&mut a);
        chain.process(&mut b);
        let total = frame_count(&a) + frame_count(&b);
        assert!((640..=660).contains(&total), "got {total} frames");
    }

    #[test]
    fn presets_are_named_and_distinct() {
        assert_eq!(EqualizerPreset::ALL.len(), 10);
        assert_eq!(EqualizerPreset::HeavyMetal.name(), "Heavy Metal");
        assert!(EqualizerPreset::Flat.matches(&[0.0; BANDS]));
        assert!(!EqualizerPreset::Rock.matches(&[0.0; BANDS]));
        let mut unique = Vec::new();
        for preset in EqualizerPreset::ALL {
            assert!(!unique.contains(&preset.gains()));
            unique.push(preset.gains());
        }
    }

    #[test]
    fn settings_are_clamped_to_supported_ranges() {
        let settings = DspSettings {
            equalizer: [40.0; BANDS],
            bass_boost: 3.0,
            reverb: -1.0,
            sound_field: 9.0,
            speed: 0.1,
            preamp: 40.0,
        }
        .clamped();
        assert!(settings.equalizer.iter().all(|gain| *gain == MAX_GAIN_DB));
        assert_eq!(settings.bass_boost, 1.0);
        assert_eq!(settings.reverb, 0.0);
        assert_eq!(settings.sound_field, 2.0);
        assert_eq!(settings.speed, MIN_SPEED);
        assert_eq!(settings.preamp, 12.0);
    }

    #[test]
    fn the_preamp_scales_the_output() {
        let mut chain = DspChain::new(format());
        chain.update(DspSettings {
            preamp: 6.0,
            ..DspSettings::default()
        });
        let original = tone(1_000.0, 1_000, 0.1);
        let mut samples = original.clone();
        chain.process(&mut samples);
        let ratio = peak(&samples) / peak(&original);
        assert!((ratio - 1.995).abs() < 0.05, "ratio was {ratio}");
    }
}
