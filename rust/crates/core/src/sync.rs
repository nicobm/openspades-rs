//! Port of `Sources/Core/ILockable.h` and `Semaphore.*`.
//!
//! The C++ semaphore is SDL's counting semaphore; the Rust version uses a
//! `Mutex<usize>` plus a `Condvar`.

use std::sync::{Condvar, Mutex};

/// Port of `ILockable`.
pub trait Lockable {
    fn lock(&self);
    fn unlock(&self);
}

#[derive(Debug)]
pub struct Semaphore {
    count: Mutex<usize>,
    condvar: Condvar,
}

impl Semaphore {
    pub fn new(initial: usize) -> Self {
        Self {
            count: Mutex::new(initial),
            condvar: Condvar::new(),
        }
    }

    /// `Semaphore::Post`.
    pub fn post(&self) {
        let mut count = self.count.lock().unwrap();
        *count += 1;
        self.condvar.notify_one();
    }

    /// `Semaphore::Wait`.
    pub fn wait(&self) {
        let mut count = self.count.lock().unwrap();
        while *count == 0 {
            count = self.condvar.wait(count).unwrap();
        }
        *count -= 1;
    }

    /// Non-blocking variant used by tests and polling code.
    pub fn try_wait(&self) -> bool {
        let mut count = self.count.lock().unwrap();
        if *count == 0 {
            false
        } else {
            *count -= 1;
            true
        }
    }

    pub fn value(&self) -> usize {
        *self.count.lock().unwrap()
    }
}

impl Lockable for Semaphore {
    fn lock(&self) {
        self.wait();
    }

    fn unlock(&self) {
        self.post();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    fn counts_posts_and_waits() {
        let sem = Semaphore::new(0);
        sem.post();
        sem.post();
        assert_eq!(sem.value(), 2);
        assert!(sem.try_wait());
        assert!(sem.try_wait());
        assert!(!sem.try_wait());
    }

    #[test]
    fn wait_blocks_until_posted() {
        let sem = Arc::new(Semaphore::new(0));
        let producer = {
            let sem = sem.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(10));
                sem.post();
            })
        };
        sem.wait();
        producer.join().unwrap();
        assert_eq!(sem.value(), 0);
    }

    #[test]
    fn lockable_uses_the_same_count() {
        let sem = Semaphore::new(1);
        sem.lock();
        assert_eq!(sem.value(), 0);
        sem.unlock();
        assert_eq!(sem.value(), 1);
    }
}
