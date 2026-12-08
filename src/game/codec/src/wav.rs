//! WAV (RIFF) decoder.
//!
//! Replaces `Sources/Core/WavAudioStream.cpp`. Unlike the C++ version, this
//! parser validates chunk bounds and skips RIFF padding bytes, so it also
//! accepts files with odd-sized ancillary chunks.

use osp_core::{CoreError, CoreResult};

use crate::audio::{AudioStream, SampleFormat};

const WAVE_FORMAT_PCM: u16 = 0x0001;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 0x0003;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

fn err(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

fn read_u16(data: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([data[offset], data[offset + 1]])
}

fn read_u32(data: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        data[offset],
        data[offset + 1],
        data[offset + 2],
        data[offset + 3],
    ])
}

/// Decodes an in-memory RIFF/WAVE file into an [`AudioStream`].
pub fn decode_wav(data: &[u8]) -> CoreResult<AudioStream> {
    if data.len() < 12 || &data[0..4] != b"RIFF" || &data[8..12] != b"WAVE" {
        return Err(err("WAV: not a RIFF/WAVE file"));
    }

    let mut format_chunk: Option<&[u8]> = None;
    let mut data_chunk: Option<&[u8]> = None;

    let mut position = 12usize;
    while position + 8 <= data.len() {
        let chunk_id = &data[position..position + 4];
        let chunk_size = read_u32(data, position + 4) as usize;
        let body_start = position + 8;
        let body_end = body_start
            .checked_add(chunk_size)
            .ok_or_else(|| err("WAV: chunk size overflow"))?;

        if chunk_id == b"fmt " {
            if body_end > data.len() {
                return Err(err("WAV: truncated 'fmt ' chunk"));
            }
            format_chunk = Some(&data[body_start..body_end]);
        } else if chunk_id == b"data" {
            // Streaming writers sometimes leave a placeholder size that runs
            // past the end; clamp instead of rejecting the whole file.
            let end = body_end.min(data.len());
            data_chunk.get_or_insert(&data[body_start..end]);
        }

        if body_end > data.len() {
            break;
        }
        // RIFF chunks are word-aligned.
        position = body_end + (chunk_size & 1);
    }

    let format_chunk = format_chunk.ok_or_else(|| err("Failed to find RIFF chunk: 'fmt '"))?;
    let data_chunk = data_chunk.ok_or_else(|| err("Failed to find RIFF chunk: 'data'"))?;

    if format_chunk.len() < 16 {
        return Err(err("WAV: 'fmt ' chunk is too short"));
    }

    let mut format_tag = read_u16(format_chunk, 0);
    let channels = read_u16(format_chunk, 2);
    let sample_rate = read_u32(format_chunk, 4);
    let bits_per_sample = read_u16(format_chunk, 14);

    if format_tag == WAVE_FORMAT_EXTENSIBLE {
        if format_chunk.len() < 26 {
            return Err(err("WAV: extensible 'fmt ' chunk is too short"));
        }
        // The SubFormat GUID starts with the format tag in little-endian.
        format_tag = read_u16(format_chunk, 24);
    }

    if channels == 0 {
        return Err(err("WAV: invalid channel count: 0"));
    }
    if sample_rate == 0 {
        return Err(err("WAV: invalid sampling frequency: 0"));
    }

    let sample_format = match (format_tag, bits_per_sample) {
        (WAVE_FORMAT_PCM, 8) => SampleFormat::UnsignedByte,
        (WAVE_FORMAT_PCM, 16) => SampleFormat::SignedShort,
        (WAVE_FORMAT_PCM, 24) => SampleFormat::SignedInt24,
        (WAVE_FORMAT_PCM, 32) => SampleFormat::SignedInt32,
        (WAVE_FORMAT_IEEE_FLOAT, 32) => SampleFormat::SingleFloat,
        (WAVE_FORMAT_PCM, bits) => return Err(err(format!("WAV: unsupported bit count: {bits}"))),
        (WAVE_FORMAT_IEEE_FLOAT, bits) => {
            return Err(err(format!("WAV: unsupported bit count: {bits}")))
        }
        (tag, _) => return Err(err(format!("WAV: unsupported format tag: {tag:#06x}"))),
    };

    AudioStream::new(sample_rate, channels, sample_format, data_chunk.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push_chunk(out: &mut Vec<u8>, id: &[u8; 4], body: &[u8]) {
        out.extend_from_slice(id);
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
        if body.len() % 2 == 1 {
            out.push(0);
        }
    }

    fn make_wav(
        format_tag: u16,
        channels: u16,
        sample_rate: u32,
        bits_per_sample: u16,
        samples: &[u8],
    ) -> Vec<u8> {
        let block_align = channels * bits_per_sample / 8;
        let byte_rate = sample_rate * block_align as u32;

        let mut format = Vec::new();
        format.extend_from_slice(&format_tag.to_le_bytes());
        format.extend_from_slice(&channels.to_le_bytes());
        format.extend_from_slice(&sample_rate.to_le_bytes());
        format.extend_from_slice(&byte_rate.to_le_bytes());
        format.extend_from_slice(&block_align.to_le_bytes());
        format.extend_from_slice(&bits_per_sample.to_le_bytes());

        let mut out = Vec::new();
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&0u32.to_le_bytes()); // filled in below
        out.extend_from_slice(b"WAVE");
        // Odd-sized chunk before the audio, to exercise padding handling.
        push_chunk(&mut out, b"LIST", b"INFOabc");
        push_chunk(&mut out, b"fmt ", &format);
        push_chunk(&mut out, b"data", samples);

        let riff_size = (out.len() - 8) as u32;
        out[4..8].copy_from_slice(&riff_size.to_le_bytes());
        out
    }

    #[test]
    fn parses_16_bit_stereo() {
        let samples: Vec<u8> = (0..16i16).flat_map(|value| value.to_le_bytes()).collect();
        let wav = make_wav(WAVE_FORMAT_PCM, 2, 44_100, 16, &samples);

        let stream = decode_wav(&wav).unwrap();
        assert_eq!(stream.sample_rate(), 44_100);
        assert_eq!(stream.channels(), 2);
        assert_eq!(stream.sample_format(), SampleFormat::SignedShort);
        assert_eq!(stream.data(), samples.as_slice());
        assert_eq!(stream.stride(), 4);
        assert_eq!(stream.frame_count(), 8);
        assert!((stream.duration_seconds() - 8.0 / 44_100.0).abs() < 1e-12);
    }

    #[test]
    fn parses_8_bit_mono() {
        let wav = make_wav(WAVE_FORMAT_PCM, 1, 22_050, 8, &[0, 64, 128, 255]);
        let stream = decode_wav(&wav).unwrap();
        assert_eq!(stream.sample_rate(), 22_050);
        assert_eq!(stream.channels(), 1);
        assert_eq!(stream.sample_format(), SampleFormat::UnsignedByte);
        assert_eq!(stream.len(), 4);
        assert_eq!(stream.frame_count(), 4);
    }

    #[test]
    fn parses_float_and_extensible() {
        let float_bytes: Vec<u8> = [0.0f32, 0.5, -0.5]
            .iter()
            .flat_map(|value| value.to_le_bytes())
            .collect();
        let wav = make_wav(WAVE_FORMAT_IEEE_FLOAT, 1, 48_000, 32, &float_bytes);
        let stream = decode_wav(&wav).unwrap();
        assert_eq!(stream.sample_format(), SampleFormat::SingleFloat);
        assert_eq!(stream.data(), float_bytes.as_slice());

        // Same audio, tagged WAVE_FORMAT_EXTENSIBLE with a PCM SubFormat GUID.
        let mut format = Vec::new();
        format.extend_from_slice(&WAVE_FORMAT_EXTENSIBLE.to_le_bytes());
        format.extend_from_slice(&1u16.to_le_bytes()); // channels
        format.extend_from_slice(&48_000u32.to_le_bytes());
        format.extend_from_slice(&96_000u32.to_le_bytes());
        format.extend_from_slice(&2u16.to_le_bytes());
        format.extend_from_slice(&16u16.to_le_bytes());
        format.extend_from_slice(&22u16.to_le_bytes()); // cbSize
        format.extend_from_slice(&16u16.to_le_bytes()); // valid bits
        format.extend_from_slice(&0u32.to_le_bytes()); // channel mask
        format.extend_from_slice(&WAVE_FORMAT_PCM.to_le_bytes());
        format.extend_from_slice(&[
            0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
        ]);

        let mut rebuilt = Vec::new();
        rebuilt.extend_from_slice(b"RIFF");
        rebuilt.extend_from_slice(&0u32.to_le_bytes());
        rebuilt.extend_from_slice(b"WAVE");
        push_chunk(&mut rebuilt, b"fmt ", &format);
        push_chunk(&mut rebuilt, b"data", &[1, 0, 2, 0]);
        let riff_size = (rebuilt.len() - 8) as u32;
        rebuilt[4..8].copy_from_slice(&riff_size.to_le_bytes());

        let stream = decode_wav(&rebuilt).unwrap();
        assert_eq!(stream.sample_format(), SampleFormat::SignedShort);
        assert_eq!(stream.data(), &[1, 0, 2, 0]);
    }

    #[test]
    fn rejects_non_wav() {
        assert!(decode_wav(b"not a wav file").is_err());
        assert!(decode_wav(&make_wav(WAVE_FORMAT_PCM, 1, 44_100, 12, &[0, 0])).is_err());
    }
}
