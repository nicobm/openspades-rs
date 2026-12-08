//! Port of `Sources/Core/Stopwatch.*`.
//!
//! The C++ implementation reads the wall clock; the Rust port uses a monotonic
//! `Instant`, which is strictly better for measuring elapsed time.

use std::time::Instant;

#[derive(Debug, Clone)]
pub struct Stopwatch {
    start: Instant,
}

impl Default for Stopwatch {
    fn default() -> Self {
        Self::new()
    }
}

impl Stopwatch {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
        }
    }

    pub fn reset(&mut self) {
        self.start = Instant::now();
    }

    /// Elapsed time in seconds.
    pub fn get_time(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_elapsed_time() {
        let mut watch = Stopwatch::new();
        std::thread::sleep(std::time::Duration::from_millis(5));
        assert!(watch.get_time() >= 0.004);
        watch.reset();
        assert!(watch.get_time() < 0.05);
    }
}
