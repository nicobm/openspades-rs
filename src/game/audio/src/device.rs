//! Pure-Rust PulseAudio/PipeWire output backend via `oxisound-pulse`.
//!
//! Talks the native PulseAudio IPC protocol directly over the Unix socket
//! (`$XDG_RUNTIME_DIR/pulse/native`), which works with both PulseAudio and
//! PipeWire (`pipewire-pulse`) and fits Flatpak's `--socket=pulseaudio`
//! sandbox grant. No C libraries (`libpulse`, `alsa-lib`, `*-sys`) are
//! compiled or linked.
//!
//! The backend is behind the `playback` feature so headless/CI builds can
//! disable it when needed.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use oxisound_core::{OutputStream, OxiSoundError, StreamConfig};
use oxisound_pulse::{PulseDevice, PulseDeviceRole, PulseOutputStream};

use crate::mixer::Mixer;
use crate::synth::{SampleBuffer, Sfx, generate};

/// Stereo frames rendered and pushed per audio pump tick (~10.7 ms at 48 kHz).
const CHUNK_FRAMES: usize = 512;

/// Back-off used when the PulseAudio ring buffer is temporarily full.
const OVERRUN_SLEEP: Duration = Duration::from_millis(2);

pub struct AudioEngine {
    stop: Arc<AtomicBool>,
    pump: Option<JoinHandle<()>>,
    mixer: Arc<Mutex<Mixer>>,
    sample_rate: u32,
    bank: HashMap<Sfx, Arc<SampleBuffer>>,
}

impl AudioEngine {
    pub fn new() -> Result<Self, String> {
        let device = PulseDevice::open_default(PulseDeviceRole::Sink, "openspades")
            .map_err(|e| format!("could not connect to PulseAudio/PipeWire: {e}"))?;
        let config = StreamConfig::stereo_48k();
        let sample_rate = config.sample_rate;
        let stream = device
            .open_output_concrete(config)
            .map_err(|e| format!("could not open PulseAudio output stream: {e}"))?;

        let mixer = Arc::new(Mutex::new(Mixer::new(sample_rate)));
        let stop = Arc::new(AtomicBool::new(false));
        let pump_mixer = mixer.clone();
        let pump_stop = stop.clone();

        let pump = std::thread::Builder::new()
            .name("openspades-audio".to_owned())
            .spawn(move || run_pump(stream, pump_mixer, pump_stop, sample_rate))
            .map_err(|e| format!("could not spawn audio thread: {e}"))?;

        Ok(Self {
            stop,
            pump: Some(pump),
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

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(pump) = self.pump.take() {
            let _ = pump.join();
        }
    }
}

fn run_pump(
    mut stream: PulseOutputStream,
    mixer: Arc<Mutex<Mixer>>,
    stop: Arc<AtomicBool>,
    sample_rate: u32,
) {
    let chunk_duration = Duration::from_secs_f64(CHUNK_FRAMES as f64 / sample_rate.max(1) as f64);
    let mut left = vec![0.0f32; CHUNK_FRAMES];
    let mut right = vec![0.0f32; CHUNK_FRAMES];
    let mut interleaved = vec![0.0f32; CHUNK_FRAMES * 2];
    let mut next_tick = Instant::now();

    while !stop.load(Ordering::Relaxed) {
        mixer.lock().unwrap().render(&mut left, &mut right);
        for i in 0..CHUNK_FRAMES {
            interleaved[i * 2] = left[i];
            interleaved[i * 2 + 1] = right[i];
        }

        let mut written = false;
        while !stop.load(Ordering::Relaxed) {
            match stream.write(&interleaved) {
                Ok(()) => {
                    written = true;
                    break;
                }
                Err(OxiSoundError::Overrun(_)) => {
                    std::thread::sleep(OVERRUN_SLEEP);
                }
                Err(err) => {
                    eprintln!("audio stream error: {err}");
                    return;
                }
            }
        }
        if !written {
            break;
        }

        next_tick += chunk_duration;
        let now = Instant::now();
        if next_tick > now {
            std::thread::sleep(next_tick - now);
        } else {
            next_tick = now;
        }
    }
}
