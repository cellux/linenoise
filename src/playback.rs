//! Playback of a rendered score through the system default output device.
//!
//! The device must offer an output configuration whose channel count and
//! sample rate exactly match the score's `ch` and `sr`. Rather than resample
//! or change the channel count, playback fails when no exact match exists.
//! The score's `bits` setting only affects WAV output; playback uses the
//! device's own native sample format.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::SampleFormat as CpalSampleFormat;

use crate::error::{Error, Result};
use crate::eval::Render;

/// The native sample formats linenoise is willing to play.
///
/// Preference order is `F32`, then signed integer (`I16`), then unsigned
/// integer (`U16`), matching the playback specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeFormat {
    F32,
    I16,
    U16,
}

impl NativeFormat {
    /// Lower is more preferred.
    fn preference(self) -> u8 {
        match self {
            NativeFormat::F32 => 0,
            NativeFormat::I16 => 1,
            NativeFormat::U16 => 2,
        }
    }
}

/// A concrete device output configuration in our own terms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceConfig {
    pub channels: u16,
    pub sample_rate: u32,
    pub format: NativeFormat,
}

/// Playback backend boundary, injectable so dispatch can be tested without
/// audio hardware.
pub trait Player {
    /// Play the complete render through the default output device.
    fn play(&self, render: Render) -> Result<()>;
}

/// The real CPAL-backed player.
#[derive(Debug, Default, Clone, Copy)]
pub struct CpalPlayer;

impl Player for CpalPlayer {
    fn play(&self, render: Render) -> Result<()> {
        play(render)
    }
}

/// Map a CPAL sample format to a supported native format, if any.
pub fn native_format(format: CpalSampleFormat) -> Option<NativeFormat> {
    match format {
        CpalSampleFormat::F32 => Some(NativeFormat::F32),
        CpalSampleFormat::I16 => Some(NativeFormat::I16),
        CpalSampleFormat::U16 => Some(NativeFormat::U16),
        _ => None,
    }
}

/// Select the preferred exact `channels`/`sample_rate` match from `candidates`.
///
/// Near matches (a different channel count or sample rate) are ignored, and
/// among exact matches the sample-format preference order decides.
pub fn select_config(
    candidates: &[DeviceConfig],
    channels: u16,
    sample_rate: u32,
) -> Option<DeviceConfig> {
    candidates
        .iter()
        .copied()
        .filter(|candidate| candidate.channels == channels && candidate.sample_rate == sample_rate)
        .min_by_key(|candidate| candidate.format.preference())
}

/// Convert a validated float sample to `f32` without scaling.
pub fn to_f32(sample: f64) -> f32 {
    sample as f32
}

/// Convert a validated float sample to signed 16-bit PCM.
pub fn to_i16(sample: f64) -> i16 {
    crate::wav::to_i16(sample)
}

/// Convert a validated float sample to unsigned 16-bit PCM.
///
/// `-1.0` maps to `0`, `0.0` to `32768`, and `+1.0` to `65535`.
pub fn to_u16(sample: f64) -> u16 {
    let scaled = (sample * 32768.0).round() + 32768.0;
    scaled.clamp(0.0, 65535.0) as u16
}

/// Shared state between the audio callback, the error callback, and the waiter.
struct PlaybackState {
    /// Mono float samples in `[-1.0, 1.0]`.
    samples: Vec<f64>,
    /// Output channel count; one mono sample becomes one frame.
    channels: usize,
    /// Index of the next mono sample to submit.
    position: usize,
    /// Set once a callback has begun entirely after the samples were drained.
    finished: bool,
    /// First runtime stream error, if any.
    error: Option<String>,
}

type Shared = Arc<(Mutex<PlaybackState>, Condvar)>;

/// Play `render` through the default output device and block until it completes.
pub fn play(render: Render) -> Result<()> {
    let frame_count = render.samples.len();
    let sample_rate = render.sample_rate;

    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| Error::new("no default audio output device"))?;

    let candidates = supported_configs(&device, render.channels, render.sample_rate)?;
    let config =
        select_config(&candidates, render.channels, render.sample_rate).ok_or_else(|| {
            Error::new(format!(
                "default output device has no {} channel(s) at {} Hz configuration",
                render.channels, render.sample_rate
            ))
        })?;

    let stream_config = cpal::StreamConfig {
        channels: config.channels,
        sample_rate: config.sample_rate,
        buffer_size: cpal::BufferSize::Default,
    };

    let shared: Shared = Arc::new((
        Mutex::new(PlaybackState {
            samples: render.samples,
            channels: render.channels as usize,
            position: 0,
            finished: false,
            error: None,
        }),
        Condvar::new(),
    ));

    let stream = match config.format {
        NativeFormat::F32 => {
            build_stream::<f32, _>(&device, &stream_config, shared.clone(), to_f32)?
        }
        NativeFormat::I16 => {
            build_stream::<i16, _>(&device, &stream_config, shared.clone(), to_i16)?
        }
        NativeFormat::U16 => {
            build_stream::<u16, _>(&device, &stream_config, shared.clone(), to_u16)?
        }
    };

    stream
        .play()
        .map_err(|e| Error::new(format!("cannot start audio stream: {}", e)))?;

    wait_for_completion(&shared, frame_count, sample_rate)?;
    drop(stream);
    Ok(())
}

/// Enumerate the device's supported configurations that exactly match the
/// requested channel count and sample rate.
fn supported_configs(
    device: &cpal::Device,
    channels: u16,
    sample_rate: u32,
) -> Result<Vec<DeviceConfig>> {
    let ranges = device
        .supported_output_configs()
        .map_err(|e| Error::new(format!("cannot query output device configurations: {}", e)))?;

    let mut candidates = Vec::new();
    for range in ranges {
        if range.channels() != channels || !range.contains_rate(sample_rate) {
            continue;
        }
        if let Some(format) = native_format(range.sample_format()) {
            candidates.push(DeviceConfig {
                channels,
                sample_rate,
                format,
            });
        }
    }
    Ok(candidates)
}

/// Build a typed output stream whose callback drains the shared samples and
/// then keeps supplying silence.
fn build_stream<T, F>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    shared: Shared,
    convert: F,
) -> Result<cpal::Stream>
where
    T: cpal::SizedSample,
    F: Fn(f64) -> T + Send + 'static,
{
    let data_shared = shared.clone();
    device
        .build_output_stream::<T, _, _>(
            *config,
            move |data: &mut [T], _info| {
                let (lock, condvar) = &*data_shared;
                let mut state = lock.lock().unwrap();
                if fill_frames(data, &mut state, &convert) {
                    state.finished = true;
                    condvar.notify_all();
                }
            },
            move |error| {
                let (lock, condvar) = &*shared;
                let mut state = lock.lock().unwrap();
                if state.error.is_none() {
                    state.error = Some(error.to_string());
                }
                condvar.notify_all();
            },
            None,
        )
        .map_err(|e| Error::new(format!("cannot build audio stream: {}", e)))
}

/// Drain one mono sample per output frame into `data`, duplicating into every
/// channel of a frame. Once the samples run out, remaining frames are silence.
///
/// Returns `true` when the callback began with the samples already exhausted,
/// which is the subsequent silent buffer that completes playback.
fn fill_frames<T, F>(data: &mut [T], state: &mut PlaybackState, convert: &F) -> bool
where
    T: Copy,
    F: Fn(f64) -> T,
{
    let started_exhausted = state.position >= state.samples.len();
    let channels = state.channels;
    for frame in data.chunks_mut(channels) {
        let value = if state.position < state.samples.len() {
            let sample = state.samples[state.position];
            state.position += 1;
            sample
        } else {
            0.0
        };
        let converted = convert(value);
        for slot in frame.iter_mut() {
            *slot = converted;
        }
    }
    started_exhausted
}

/// Block until the callback has drained the samples and produced a subsequent
/// silent buffer, surfacing any runtime stream error.
fn wait_for_completion(shared: &Shared, frame_count: usize, sample_rate: u32) -> Result<()> {
    let playback = if sample_rate > 0 {
        Duration::from_secs_f64(frame_count as f64 / sample_rate as f64)
    } else {
        Duration::ZERO
    };
    let deadline = Instant::now() + playback + Duration::from_secs(5);

    let (lock, condvar) = &**shared;
    let mut state = lock.lock().unwrap();
    while !state.finished && state.error.is_none() {
        let now = Instant::now();
        if now >= deadline {
            return Err(Error::new("timed out waiting for playback to complete"));
        }
        let (next, _) = condvar.wait_timeout(state, deadline - now).unwrap();
        state = next;
    }

    match state.error.clone() {
        Some(error) => Err(Error::new(format!("audio stream error: {}", error))),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(channels: u16, sample_rate: u32, format: NativeFormat) -> DeviceConfig {
        DeviceConfig {
            channels,
            sample_rate,
            format,
        }
    }

    #[test]
    fn selects_exact_match() {
        let candidates = vec![config(2, 48000, NativeFormat::I16)];
        assert_eq!(
            select_config(&candidates, 2, 48000),
            Some(config(2, 48000, NativeFormat::I16))
        );
    }

    #[test]
    fn rejects_near_matches() {
        let candidates = vec![
            config(1, 48000, NativeFormat::F32),
            config(2, 44100, NativeFormat::F32),
            config(2, 48001, NativeFormat::F32),
        ];
        assert_eq!(select_config(&candidates, 2, 48000), None);
    }

    #[test]
    fn prefers_native_formats_in_order() {
        let candidates = vec![
            config(2, 48000, NativeFormat::U16),
            config(2, 48000, NativeFormat::I16),
            config(2, 48000, NativeFormat::F32),
        ];
        assert_eq!(
            select_config(&candidates, 2, 48000).unwrap().format,
            NativeFormat::F32
        );

        let candidates = vec![
            config(2, 48000, NativeFormat::U16),
            config(2, 48000, NativeFormat::I16),
        ];
        assert_eq!(
            select_config(&candidates, 2, 48000).unwrap().format,
            NativeFormat::I16
        );

        let candidates = vec![config(2, 48000, NativeFormat::U16)];
        assert_eq!(
            select_config(&candidates, 2, 48000).unwrap().format,
            NativeFormat::U16
        );
    }

    #[test]
    fn maps_supported_cpal_formats() {
        assert_eq!(
            native_format(CpalSampleFormat::F32),
            Some(NativeFormat::F32)
        );
        assert_eq!(
            native_format(CpalSampleFormat::I16),
            Some(NativeFormat::I16)
        );
        assert_eq!(
            native_format(CpalSampleFormat::U16),
            Some(NativeFormat::U16)
        );
        assert_eq!(native_format(CpalSampleFormat::I32), None);
        assert_eq!(native_format(CpalSampleFormat::F64), None);
    }

    #[test]
    fn float_conversion_keeps_values() {
        assert_eq!(to_f32(0.0), 0.0);
        assert_eq!(to_f32(1.0), 1.0);
        assert_eq!(to_f32(-1.0), -1.0);
        assert_eq!(to_f32(0.5), 0.5);
    }

    #[test]
    fn signed_conversion_matches_wav() {
        assert_eq!(to_i16(0.0), 0);
        assert_eq!(to_i16(1.0), 32767);
        assert_eq!(to_i16(-1.0), -32768);
        assert_eq!(to_i16(0.5), 16384);
    }

    #[test]
    fn unsigned_conversion_is_centered() {
        assert_eq!(to_u16(0.0), 32768);
        assert_eq!(to_u16(1.0), 65535);
        assert_eq!(to_u16(-1.0), 0);
        assert_eq!(to_u16(0.5), 49152);
    }

    fn state(samples: Vec<f64>, channels: usize) -> PlaybackState {
        PlaybackState {
            samples,
            channels,
            position: 0,
            finished: false,
            error: None,
        }
    }

    #[test]
    fn drains_frames_in_order_and_duplicates_stereo() {
        let mut state = state(vec![0.25, -0.5, 1.0], 2);
        let mut data = [0i16; 6]; // Three stereo frames.

        let exhausted = fill_frames(&mut data, &mut state, &to_i16);

        assert!(!exhausted);
        assert_eq!(data, [8192, 8192, -16384, -16384, 32767, 32767]);
        assert_eq!(state.position, 3);
    }

    #[test]
    fn mono_frames_are_drained_one_per_sample() {
        let mut state = state(vec![0.25, -0.5], 1);
        let mut data = [0i16; 2];

        assert!(!fill_frames(&mut data, &mut state, &to_i16));
        assert_eq!(data, [8192, -16384]);
        assert_eq!(state.position, 2);
    }

    #[test]
    fn pads_with_silence_and_reports_the_drain_callback() {
        let mut state = state(vec![0.25, -0.5], 1);
        let mut data = [1i16; 4];

        assert!(!fill_frames(&mut data, &mut state, &to_i16));
        assert_eq!(data, [8192, -16384, 0, 0]);

        // The next callback begins exhausted and is pure silence.
        let mut next = [1i16; 2];
        assert!(fill_frames(&mut next, &mut state, &to_i16));
        assert_eq!(next, [0, 0]);
    }
}
