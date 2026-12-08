//! Audio stream types shared by the WAV and Ogg Opus decoders.
//!
//! Mirrors `Sources/Core/IAudioStream.h`. The C++ interface is a seekable byte
//! stream over interleaved PCM; the Rust port keeps the same model (raw sample
//! bytes, not converted floats) so the audio subsystem can feed OpenAL the way
//! it did before.

use std::path::Path;

use osp_core::{CoreError, CoreResult};

/// Sample encoding of an [`AudioStream`]. Matches the C++ `IAudioStream`
/// enum, extended with 24- and 32-bit integer PCM (common in WAV files).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SampleFormat {
    /// 8-bit unsigned PCM.
    UnsignedByte,
    /// 16-bit signed little-endian PCM.
    SignedShort,
    /// 24-bit signed little-endian PCM.
    SignedInt24,
    /// 32-bit signed little-endian PCM.
    SignedInt32,
    /// 32-bit IEEE-754 little-endian PCM.
    SingleFloat,
}

impl SampleFormat {
    pub fn bytes_per_sample(self) -> usize {
        match self {
            Self::UnsignedByte => 1,
            Self::SignedShort => 2,
            Self::SignedInt24 => 3,
            Self::SignedInt32 | Self::SingleFloat => 4,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AudioFormat {
    Wav,
    #[cfg(feature = "opus")]
    Opus,
}

impl AudioFormat {
    /// Detects the format from a file extension, matching
    /// `Sources/Core/AudioStream.cpp` (`.wav` and `.opus`/`.ogg`,
    /// case-insensitive).
    pub fn from_extension(extension: &str) -> Option<Self> {
        let extension = extension
            .strip_prefix('.')
            .unwrap_or(extension)
            .to_ascii_lowercase();
        match extension.as_str() {
            "wav" => Some(Self::Wav),
            #[cfg(feature = "opus")]
            "opus" | "ogg" => Some(Self::Opus),
            _ => None,
        }
    }

    pub fn from_path(path: &Path) -> Option<Self> {
        path.extension()
            .and_then(|extension| extension.to_str())
            .and_then(Self::from_extension)
    }
}

fn err(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

/// Decoded, seekable, interleaved PCM audio.
#[derive(Debug, Clone)]
pub struct AudioStream {
    sample_rate: u32,
    channels: u16,
    sample_format: SampleFormat,
    data: Vec<u8>,
    position: usize,
}

impl AudioStream {
    pub fn new(
        sample_rate: u32,
        channels: u16,
        sample_format: SampleFormat,
        data: Vec<u8>,
    ) -> CoreResult<Self> {
        if sample_rate == 0 {
            return Err(err("Invalid audio sampling frequency: 0"));
        }
        if channels == 0 {
            return Err(err("Invalid audio channel count: 0"));
        }
        Ok(Self {
            sample_rate,
            channels,
            sample_format,
            data,
            position: 0,
        })
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    pub fn sample_format(&self) -> SampleFormat {
        self.sample_format
    }

    /// Raw interleaved PCM bytes, in the format reported by
    /// [`sample_format`](Self::sample_format).
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Byte length of one frame (one sample for every channel).
    pub fn stride(&self) -> usize {
        self.sample_format.bytes_per_sample() * self.channels as usize
    }

    /// Number of interleaved frames (one sample per channel per frame).
    pub fn frame_count(&self) -> usize {
        let stride = self.stride();
        if stride == 0 {
            0
        } else {
            self.data.len() / stride
        }
    }

    pub fn duration_seconds(&self) -> f64 {
        self.frame_count() as f64 / self.sample_rate as f64
    }

    /// Total length in bytes, like `IAudioStream::GetLength`.
    pub fn len(&self) -> usize {
        self.data.len()
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    pub fn position(&self) -> usize {
        self.position
    }

    /// Moves the read cursor; positions past the end clamp to the end.
    pub fn set_position(&mut self, position: usize) {
        self.position = position.min(self.data.len());
    }

    /// Reads up to `out.len()` bytes and advances the cursor, like
    /// `IAudioStream::Read`. Returns the number of bytes copied; 0 means the
    /// end of the stream was reached.
    pub fn read(&mut self, out: &mut [u8]) -> usize {
        let remaining = self.data.len() - self.position;
        let count = out.len().min(remaining);
        out[..count].copy_from_slice(&self.data[self.position..self.position + count]);
        self.position += count;
        count
    }

    /// Reads one byte, like `IAudioStream::ReadByte`.
    pub fn read_byte(&mut self) -> Option<u8> {
        let byte = *self.data.get(self.position)?;
        self.position += 1;
        Some(byte)
    }
}

/// Decodes an in-memory audio file in the given format.
pub fn decode_audio(data: &[u8], format: AudioFormat) -> CoreResult<AudioStream> {
    match format {
        AudioFormat::Wav => crate::wav::decode_wav(data),
        #[cfg(feature = "opus")]
        AudioFormat::Opus => crate::opus::decode_opus(data),
    }
}

/// Loads an audio file, choosing the decoder by file extension.
pub fn load_audio(path: impl AsRef<Path>) -> CoreResult<AudioStream> {
    let path = path.as_ref();
    let format = AudioFormat::from_path(path).ok_or_else(|| {
        err(format!(
            "Audio codec not found for filename: {}",
            path.display()
        ))
    })?;
    let data = std::fs::read(path)?;
    decode_audio(&data, format)
}
