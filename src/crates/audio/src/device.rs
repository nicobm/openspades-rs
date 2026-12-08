//! cpal output backend.
//!
//! Opens the default output device and pulls stereo frames from the software
//! [`Mixer`]. The backend is behind the `playback` feature so headless/CI
//! builds can disable it; on Linux it needs ALSA headers at build time (the
//! GNOME Flatpak SDK provides them).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};

use crate::mixer::Mixer;
use crate::synth::{generate, SampleBuffer, Sfx};

pub struct AudioEngine {
    /// Kept alive for as long as the engine exists; dropping it stops audio.
    _stream: cpal::Stream,
    mixer: Arc<Mutex<Mixer>>,
    sample_rate: u32,
    bank: HashMap<Sfx, Arc<SampleBuffer>>,
}

impl AudioEngine {
    pub fn new() -> Result<Self, String> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| "no default audio output device".to_owned())?;
        let supported = device
            .default_output_config()
            .map_err(|e| format!("no default output config: {e}"))?;

        let sample_rate = supported.sample_rate();
        let format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let mixer = Arc::new(Mutex::new(Mixer::new(sample_rate)));

        let stream = match format {
            SampleFormat::F32 => build_stream::<f32>(&device, config, mixer.clone())?,
            SampleFormat::I16 => build_stream::<i16>(&device, config, mixer.clone())?,
            other => {
                return Err(format!("unsupported audio sample format: {other:?}"));
            }
        };
        stream
            .play()
            .map_err(|e| format!("could not start audio stream: {e}"))?;

        Ok(Self {
            _stream: stream,
            mixer,
            sample_rate,
            bank: HashMap::new(),
        })
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn active_voices(&self) -> usize {
        self.mixer.lock().unwrap().active_voices()
    }

    /// Plays a synthesized sound. `pan` is `-1` (left) to `1` (right).
    pub fn play(&mut self, sfx: Sfx, gain: f32, pan: f32) {
        let sample_rate = self.sample_rate;
        let buffer = self
            .bank
            .entry(sfx)
            .or_insert_with(|| Arc::new(generate(sfx, sample_rate)))
            .clone();
        self.mixer.lock().unwrap().play(buffer, gain, pan);
    }
}

fn build_stream<T>(
    device: &cpal::Device,
    config: StreamConfig,
    mixer: Arc<Mutex<Mixer>>,
) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32> + Send + 'static,
{
    let channels = config.channels as usize;
    let mut left = vec![0.0f32; 1024];
    let mut right = vec![0.0f32; 1024];

    device
        .build_output_stream(
            config,
            move |data: &mut [T], _info: &cpal::OutputCallbackInfo| {
                if channels == 0 {
                    return;
                }
                let frames = data.len() / channels;
                if left.len() < frames {
                    left.resize(frames, 0.0);
                    right.resize(frames, 0.0);
                }
                mixer
                    .lock()
                    .unwrap()
                    .render(&mut left[..frames], &mut right[..frames]);

                for (frame, chunk) in data.chunks_mut(channels).enumerate() {
                    let l = left[frame];
                    let r = right[frame];
                    for (channel, sample) in chunk.iter_mut().enumerate() {
                        let value = match channel {
                            0 => l,
                            1 => r,
                            _ => (l + r) * 0.5,
                        };
                        *sample = T::from_sample(value);
                    }
                }
            },
            |err| eprintln!("audio stream error: {err}"),
            None,
        )
        .map_err(|e| format!("could not build the audio stream: {e}"))
}
