//! Port of `Sources/Client/GameMapLoader.*`.
//!
//! The original feeds compressed map bytes from the network thread into a
//! blocking pipe; a decoder thread inflates them and parses the voxel map,
//! reporting progress as columns are decoded. The Rust port keeps that shape
//! with `std::thread`, a blocking pipe (`osp_core::stream::create_pipe`) and
//! `flate2`'s pure-Rust zlib backend.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use flate2::read::ZlibDecoder;
use osp_core::error::{CoreError, CoreResult};
use osp_core::stream::{PipeWriter, ReadStream, Stream, create_pipe};

use crate::game_map::{DEFAULT_HEIGHT, DEFAULT_WIDTH, GameMap};

fn raise(message: impl Into<String>) -> CoreError {
    CoreError::new("RuntimeError", message)
}

pub struct GameMapLoader {
    writer: Option<PipeWriter>,
    thread: Option<JoinHandle<()>>,
    progress: Arc<AtomicUsize>,
    result: Arc<Mutex<Option<CoreResult<GameMap>>>>,
}

impl GameMapLoader {
    pub fn new() -> Self {
        let (writer, reader) = create_pipe();
        let progress = Arc::new(AtomicUsize::new(0));
        let result: Arc<Mutex<Option<CoreResult<GameMap>>>> = Arc::new(Mutex::new(None));

        let thread_progress = progress.clone();
        let thread_result = result.clone();
        let thread = std::thread::spawn(move || {
            let decoder = ZlibDecoder::new(reader);
            let mut stream = ReadStream::new(decoder);
            let loaded = GameMap::load(
                &mut stream,
                Some(&mut |columns| {
                    thread_progress.store(columns, Ordering::Relaxed);
                }),
            );
            *thread_result.lock().unwrap() = Some(loaded);
        });

        Self {
            writer: Some(writer),
            thread: Some(thread),
            progress,
            result,
        }
    }

    /// Adds undecoded data to the internal buffer for decoding.
    pub fn add_raw_chunk(&mut self, bytes: &[u8]) -> CoreResult<()> {
        match self.writer.as_mut() {
            Some(writer) => Stream::write(writer, bytes),
            None => Err(raise("The raw data channel is already closed.")),
        }
    }

    /// Notifies the decoder that there is no more undecoded data.
    pub fn mark_eof(&mut self) {
        if let Some(mut writer) = self.writer.take() {
            writer.close();
        }
    }

    /// Returns true when decoding finished, successful or not.
    pub fn is_complete(&self) -> bool {
        self.result.lock().unwrap().is_some()
    }

    /// Blocks until decoding is complete. Call `mark_eof` first.
    pub fn wait_complete(&mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    /// Gets how much of the map has been loaded, in `[0, 1]`.
    pub fn get_progress(&self) -> f32 {
        self.progress.load(Ordering::Relaxed) as f32 / (DEFAULT_WIDTH * DEFAULT_HEIGHT) as f32
    }

    /// Takes the loaded map. Decoding must be complete.
    pub fn take_game_map(&mut self) -> CoreResult<GameMap> {
        if !self.is_complete() {
            return Err(raise("The game map has not been loaded yet."));
        }
        match self.result.lock().unwrap().take() {
            Some(result) => result,
            None => Err(raise("The game map was already taken.")),
        }
    }
}

impl Default for GameMapLoader {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for GameMapLoader {
    fn drop(&mut self) {
        // Hang up the writer so the decoder thread can exit, then join it.
        self.mark_eof();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::Compression;
    use flate2::write::ZlibEncoder;
    use std::io::Write;

    fn compressed_map() -> Vec<u8> {
        let mut map = GameMap::new();
        map.set(7, 9, 4, true, 0x64_00ff00, true);
        let mut raw = Vec::new();
        map.save(&mut raw).unwrap();
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&raw).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn preserves_z_up_terrain_through_vxl() {
        let mut map = GameMap::new();
        // A column raised above the base ground layer, like procedural hills.
        for z in 0..=6 {
            map.set(10, 10, z, true, 0x64_00ff00, true);
        }
        let mut raw = Vec::new();
        map.save(&mut raw).unwrap();
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(&raw).unwrap();
        let compressed = encoder.finish().unwrap();

        let mut loader = GameMapLoader::new();
        for chunk in compressed.chunks(97) {
            loader.add_raw_chunk(chunk).unwrap();
        }
        loader.mark_eof();
        loader.wait_complete();
        let loaded = loader.take_game_map().unwrap();

        for z in 0..=6 {
            assert!(loaded.is_solid(10, 10, z), "lost terrain at z={z}");
        }
        assert!(!loaded.is_solid(10, 10, 7));
    }

    #[test]
    fn decodes_in_chunks() {
        let data = compressed_map();
        let mut loader = GameMapLoader::new();
        for chunk in data.chunks(97) {
            loader.add_raw_chunk(chunk).unwrap();
        }
        loader.mark_eof();
        loader.wait_complete();
        assert!(loader.is_complete());
        let map = loader.take_game_map().unwrap();
        assert!(map.is_solid(7, 9, 4));
        assert!(map.is_solid(0, 0, 0));
    }

    #[test]
    fn rejects_chunks_after_eof() {
        let mut loader = GameMapLoader::new();
        loader.mark_eof();
        assert!(loader.add_raw_chunk(b"x").is_err());
        // Dropping the loader must not hang.
    }

    #[test]
    fn progress_is_normalized() {
        let loader = GameMapLoader::new();
        assert!((0.0..=1.0).contains(&loader.get_progress()));
    }
}
