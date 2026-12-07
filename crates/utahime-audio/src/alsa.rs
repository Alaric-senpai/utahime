//! ALSA output loaded at runtime.
//!
//! Loading `libasound.so.2` with `libloading` avoids a build-time dependency on ALSA headers
//! and linker flags, which this project cannot assume. The introspection calls used here have
//! been stable in the ALSA C API for decades.

use std::ffi::CStr;
use std::os::raw::{c_char, c_int, c_uint, c_ulong, c_void};

use crate::AudioError;
use crate::output::Output;

const SND_PCM_STREAM_PLAYBACK: c_int = 0;
const SND_PCM_ACCESS_RW_INTERLEAVED: c_int = 3;
const SND_PCM_FORMAT_FLOAT_LE: c_int = 14;

type Pcm = c_void;
type PcmUframes = c_ulong;
type PcmSframes = std::os::raw::c_long;

/// The subset of ALSA functions this backend calls.
struct AlsaApi {
    _library: libloading::Library,
    open: unsafe extern "C" fn(*mut *mut Pcm, *const c_char, c_int, c_int) -> c_int,
    close: unsafe extern "C" fn(*mut Pcm) -> c_int,
    set_params:
        unsafe extern "C" fn(*mut Pcm, c_int, c_int, c_uint, c_uint, c_int, c_uint) -> c_int,
    writei: unsafe extern "C" fn(*mut Pcm, *const c_void, PcmUframes) -> PcmSframes,
    recover: unsafe extern "C" fn(*mut Pcm, c_int, c_int) -> c_int,
    pause: unsafe extern "C" fn(*mut Pcm, c_int) -> c_int,
    drop: unsafe extern "C" fn(*mut Pcm) -> c_int,
    prepare: unsafe extern "C" fn(*mut Pcm) -> c_int,
    delay: unsafe extern "C" fn(*mut Pcm, *mut PcmSframes) -> c_int,
    strerror: unsafe extern "C" fn(c_int) -> *const c_char,
}

impl AlsaApi {
    fn load() -> Option<Self> {
        // Fedora and most distributions install only the versioned soname.
        let library = unsafe { libloading::Library::new("libasound.so.2") }
            .or_else(|_| unsafe { libloading::Library::new("libasound.so") })
            .ok()?;

        macro_rules! symbol {
            ($name:literal, $ty:ty) => {{
                let symbol = unsafe { library.get::<$ty>(concat!($name, "\0").as_bytes()) }.ok()?;
                *symbol
            }};
        }

        Some(Self {
            open: symbol!(
                "snd_pcm_open",
                unsafe extern "C" fn(*mut *mut Pcm, *const c_char, c_int, c_int) -> c_int
            ),
            close: symbol!("snd_pcm_close", unsafe extern "C" fn(*mut Pcm) -> c_int),
            set_params: symbol!(
                "snd_pcm_set_params",
                unsafe extern "C" fn(
                    *mut Pcm,
                    c_int,
                    c_int,
                    c_uint,
                    c_uint,
                    c_int,
                    c_uint,
                ) -> c_int
            ),
            writei: symbol!(
                "snd_pcm_writei",
                unsafe extern "C" fn(*mut Pcm, *const c_void, PcmUframes) -> PcmSframes
            ),
            recover: symbol!(
                "snd_pcm_recover",
                unsafe extern "C" fn(*mut Pcm, c_int, c_int) -> c_int
            ),
            pause: symbol!(
                "snd_pcm_pause",
                unsafe extern "C" fn(*mut Pcm, c_int) -> c_int
            ),
            drop: symbol!("snd_pcm_drop", unsafe extern "C" fn(*mut Pcm) -> c_int),
            prepare: symbol!("snd_pcm_prepare", unsafe extern "C" fn(*mut Pcm) -> c_int),
            delay: symbol!(
                "snd_pcm_delay",
                unsafe extern "C" fn(*mut Pcm, *mut PcmSframes) -> c_int
            ),
            strerror: symbol!("snd_strerror", unsafe extern "C" fn(c_int) -> *const c_char),
            _library: library,
        })
    }

    fn describe(&self, code: c_int) -> String {
        let pointer = unsafe { (self.strerror)(code) };
        if pointer.is_null() {
            return format!("ALSA error {code}");
        }
        unsafe { CStr::from_ptr(pointer) }
            .to_string_lossy()
            .into_owned()
    }
}

/// An ALSA playback device opened for interleaved `f32` samples.
pub struct AlsaOutput {
    api: AlsaApi,
    pcm: *mut Pcm,
    sample_rate: u32,
    channels: u16,
    paused: bool,
}

// The raw PCM handle is only touched by the playback thread that owns this value.
unsafe impl Send for AlsaOutput {}

impl AlsaOutput {
    /// Opens the default ALSA device with `sample_rate` and `channels`.
    pub fn open(sample_rate: u32, channels: u16) -> Result<Self, AudioError> {
        let api = AlsaApi::load()
            .ok_or_else(|| AudioError::NoDevice("libasound.so.2 is not installed".to_owned()))?;
        let mut pcm: *mut Pcm = std::ptr::null_mut();
        let name = b"default\0";
        let result =
            unsafe { (api.open)(&mut pcm, name.as_ptr().cast(), SND_PCM_STREAM_PLAYBACK, 0) };
        if result < 0 || pcm.is_null() {
            return Err(AudioError::NoDevice(format!(
                "could not open the default ALSA device: {}",
                api.describe(result)
            )));
        }

        // 60 ms of latency is short enough for responsive seeking and long enough to avoid
        // underruns on a busy machine.
        let result = unsafe {
            (api.set_params)(
                pcm,
                SND_PCM_FORMAT_FLOAT_LE,
                SND_PCM_ACCESS_RW_INTERLEAVED,
                channels as c_uint,
                sample_rate as c_uint,
                1,
                60_000,
            )
        };
        if result < 0 {
            let message = api.describe(result);
            unsafe {
                (api.close)(pcm);
            }
            return Err(AudioError::NoDevice(format!(
                "could not configure the ALSA device: {message}"
            )));
        }

        Ok(Self {
            api,
            pcm,
            sample_rate: sample_rate.max(1),
            channels: channels.max(1),
            paused: false,
        })
    }
}

impl Output for AlsaOutput {
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn channels(&self) -> u16 {
        self.channels
    }

    fn write(&mut self, samples: &[f32]) -> Result<(), AudioError> {
        if self.pcm.is_null() {
            return Err(AudioError::Output("ALSA device is closed".to_owned()));
        }
        let channels = usize::from(self.channels);
        let total_frames = samples.len() / channels;
        let mut offset = 0;
        while offset < total_frames {
            let frames = total_frames - offset;
            // SAFETY: the pointer starts inside `samples` and covers exactly `frames * channels`
            // samples, which is within the slice.
            let pointer = unsafe { samples.as_ptr().add(offset * channels) }.cast();
            let written = unsafe { (self.api.writei)(self.pcm, pointer, frames as PcmUframes) };
            if written < 0 {
                let code = written as c_int;
                let recovered = unsafe { (self.api.recover)(self.pcm, code, 1) };
                if recovered < 0 {
                    return Err(AudioError::Output(format!(
                        "ALSA write failed: {}",
                        self.api.describe(recovered)
                    )));
                }
                continue;
            }
            if written == 0 {
                break;
            }
            offset += written as usize;
        }
        Ok(())
    }

    fn pause(&mut self) -> Result<(), AudioError> {
        if self.pcm.is_null() {
            return Ok(());
        }
        self.paused = true;
        if unsafe { (self.api.pause)(self.pcm, 1) } < 0 {
            // Some plugins do not implement pause; drop buffered audio instead.
            unsafe {
                (self.api.drop)(self.pcm);
                (self.api.prepare)(self.pcm);
            }
        }
        Ok(())
    }

    fn resume(&mut self) -> Result<(), AudioError> {
        if self.pcm.is_null() {
            return Ok(());
        }
        self.paused = false;
        if unsafe { (self.api.pause)(self.pcm, 0) } < 0 {
            unsafe {
                (self.api.prepare)(self.pcm);
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), AudioError> {
        if self.pcm.is_null() {
            return Ok(());
        }
        unsafe {
            (self.api.drop)(self.pcm);
            (self.api.prepare)(self.pcm);
        }
        Ok(())
    }

    fn queued_ms(&self) -> u64 {
        if self.pcm.is_null() {
            return 0;
        }
        let mut frames: PcmSframes = 0;
        let result = unsafe { (self.api.delay)(self.pcm, &mut frames) };
        if result < 0 || frames <= 0 {
            return 0;
        }
        frames as u64 * 1_000 / u64::from(self.sample_rate)
    }

    fn close(&mut self) {
        if !self.pcm.is_null() {
            unsafe {
                (self.api.close)(self.pcm);
            }
            self.pcm = std::ptr::null_mut();
        }
    }
}

impl Drop for AlsaOutput {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_the_default_device_never_panics() {
        // A CI machine may have no sound card. Either outcome is acceptable; this test only
        // proves that loading and failure reporting are safe.
        match AlsaOutput::open(44_100, 2) {
            Ok(output) => {
                assert_eq!(output.sample_rate(), 44_100);
                assert_eq!(output.channels(), 2);
            }
            Err(error) => {
                assert!(!error.to_string().is_empty());
            }
        }
    }
}
