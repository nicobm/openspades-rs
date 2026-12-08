//! Ogg Opus decoder.
//!
//! Replaces `Sources/Core/OpusAudioStream.cpp`, which linked `libopusfile`.
//! Decoding is done by the pure-Rust `opus-pure` crate (RFC 6716 / RFC 7845):
//! it has no C dependency, no FFI and no `build.rs`. It also demuxes the Ogg
//! container and exposes the `OpusHead`/`OpusTags` metadata.
//!
//! As in the C++ implementation, the decoded stream is always float32 PCM at
//! 48 kHz with the original channel count, which is what OpenAL consumes.

use std::io::Cursor;

use opus_pure::{OggOpusReader, Trim, MAX_PACKET_SAMPLES};
use osp_core::{CoreError, CoreResult};

use crate::audio::{AudioStream, SampleFormat};

/// Opus always decodes at 48 kHz in this port, matching the C++
/// `OpusAudioStream::GetSamplingFrequency`.
pub const OPUS_SAMPLE_RATE: u32 = 48_000;

fn err(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

/// Decodes an Ogg Opus file into float32 PCM.
pub fn decode_opus(data: &[u8]) -> CoreResult<AudioStream> {
    let mut reader = OggOpusReader::new(Cursor::new(data))
        .map_err(|e| err(format!("Opus decoder: failed to open Ogg stream: {e}")))?;

    let head = reader.head().clone();
    let channels = head.channel_count as usize;
    let mut decoder = head
        .decoder(OPUS_SAMPLE_RATE as i32)
        .map_err(|e| err(format!("Opus decoder: failed to create decoder: {e}")))?;
    let mut trim = Trim::new(&head, OPUS_SAMPLE_RATE as i32, channels)
        .map_err(|e| err(format!("Opus decoder: invalid OpusHead: {e}")))?;

    // Sized for the longest packet Opus allows, so this does not depend on
    // the frame size the file was encoded with.
    let mut block = vec![0.0f32; MAX_PACKET_SAMPLES * channels];
    let mut pcm: Vec<f32> = Vec::new();

    for packet in reader.packets() {
        let packet =
            packet.map_err(|e| err(format!("Opus decoder: failed to read Ogg packet: {e}")))?;
        let frames = decoder
            .decode(&packet.data, MAX_PACKET_SAMPLES, &mut block)
            .map_err(|e| err(format!("Opus decoder: failed to decode packet: {e}")))?;
        // `Trim` removes the encoder's pre-skip at the front and the final
        // granule's end-trim at the back (RFC 7845 sections 4.2 and 4.4).
        pcm.extend_from_slice(trim.keep(&packet, &block[..frames * channels]));
    }

    let mut bytes = Vec::with_capacity(pcm.len() * 4);
    for sample in pcm {
        bytes.extend_from_slice(&sample.to_le_bytes());
    }

    AudioStream::new(
        OPUS_SAMPLE_RATE,
        channels as u16,
        SampleFormat::SingleFloat,
        bytes,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use opus_pure::{Application, OggOpusWriter, OpusEncoder, OpusHead, MAX_PACKET_BYTES};

    fn encode_test_stream() -> Vec<u8> {
        let channels = 2usize;
        let frames_per_packet = 960usize; // 20 ms at 48 kHz
        let packet_count = 5;
        let mut encoder =
            OpusEncoder::new(OPUS_SAMPLE_RATE as i32, channels, Application::Audio).unwrap();
        let head = OpusHead::for_encoder(&encoder, OPUS_SAMPLE_RATE);
        let mut writer = OggOpusWriter::new(Vec::new(), head).unwrap();
        let mut packet = vec![0u8; MAX_PACKET_BYTES];

        for packet_index in 0..packet_count {
            let mut pcm = vec![0.0f32; frames_per_packet * channels];
            for frame in 0..frames_per_packet {
                let t = (packet_index * frames_per_packet + frame) as f32 / OPUS_SAMPLE_RATE as f32;
                let value = (t * 440.0 * std::f32::consts::TAU).sin() * 0.25;
                pcm[frame * channels] = value;
                pcm[frame * channels + 1] = value;
            }
            let len = encoder
                .encode(&pcm, frames_per_packet, &mut packet)
                .unwrap();
            writer.write_packet(&packet[..len]).unwrap();
        }

        writer.finish().unwrap()
    }

    #[test]
    fn decodes_ogg_opus_to_float_pcm() {
        let file = encode_test_stream();
        assert_eq!(&file[..4], b"OggS");

        let stream = decode_opus(&file).unwrap();
        assert_eq!(stream.sample_rate(), OPUS_SAMPLE_RATE);
        assert_eq!(stream.channels(), 2);
        assert_eq!(stream.sample_format(), SampleFormat::SingleFloat);
        assert_eq!(stream.stride(), 8);
        // The five 20 ms packets decode to at most 4800 frames; the pre-skip
        // removes a few hundred samples from the front.
        assert!(
            stream.frame_count() > 4_000 && stream.frame_count() <= 4_800,
            "unexpected frame count: {}",
            stream.frame_count()
        );
        assert!(stream.data().iter().any(|&byte| byte != 0));
    }

    #[test]
    fn decode_is_seekable() {
        let stream = decode_opus(&encode_test_stream()).unwrap();
        let mut stream = stream;
        let first = stream.read_byte().unwrap();
        assert_eq!(stream.position(), 1);
        stream.set_position(stream.stride());
        assert_eq!(stream.position(), 8);
        let mut sample = [0u8; 8];
        assert_eq!(stream.read(&mut sample), 8);
        assert_eq!(stream.position(), 16);
        stream.set_position(usize::MAX);
        assert_eq!(stream.position(), stream.len());
        assert_eq!(stream.read_byte(), None);
        // Read the first byte again after rewinding.
        stream.set_position(0);
        assert_eq!(stream.read_byte(), Some(first));
    }

    #[test]
    fn rejects_non_ogg_data() {
        assert!(decode_opus(b"this is not an Ogg Opus file").is_err());
    }
}
