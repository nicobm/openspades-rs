//! Port of `Sources/Core/IRunnable.h` and `Thread.*`.
//!
//! The C++ class owns an SDL thread and supports subclassing `Run()` plus
//! explicit self-deletion. The Rust version wraps `std::thread`, takes a
//! closure or a [`Runnable`], tracks liveness with an atomic flag and maps
//! "mark for auto deletion" to detaching the join handle.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use crate::error::{CoreError, CoreResult};

/// Port of `IRunnable`.
pub trait Runnable: Send + 'static {
    fn run(self: Box<Self>);
}

impl<F> Runnable for F
where
    F: FnOnce() + Send + 'static,
{
    fn run(self: Box<Self>) {
        self();
    }
}

pub struct Thread {
    job: Option<Box<dyn FnOnce() + Send>>,
    handle: Option<JoinHandle<()>>,
    alive: Arc<AtomicBool>,
    auto_delete: bool,
}

impl Thread {
    pub fn new<F>(job: F) -> Self
    where
        F: FnOnce() + Send + 'static,
    {
        Self {
            job: Some(Box::new(job)),
            handle: None,
            alive: Arc::new(AtomicBool::new(false)),
            auto_delete: false,
        }
    }

    pub fn from_runnable(runnable: Box<dyn Runnable>) -> Self {
        Self::new(move || runnable.run())
    }

    /// The C++ thread system is initialized explicitly; Rust needs no setup.
    pub fn init_thread_system() {}

    /// The C++ cleanup waits for detached threads; Rust's runtime does this.
    pub fn cleanup_exited_threads() {}

    pub fn start(&mut self) -> CoreResult<()> {
        if self.handle.is_some() {
            return Ok(());
        }
        let job = self
            .job
            .take()
            .ok_or_else(|| CoreError::new("RuntimeError", "Thread has no runnable"))?;
        self.alive.store(true, Ordering::SeqCst);
        let alive = self.alive.clone();
        let handle = std::thread::Builder::new()
            .name("openspades".to_owned())
            .spawn(move || {
                job();
                alive.store(false, Ordering::SeqCst);
            })
            .map_err(|e| CoreError::new("RuntimeError", format!("Failed to start thread: {e}")))?;
        self.handle = Some(handle);
        Ok(())
    }

    pub fn join(&mut self) -> CoreResult<()> {
        if self.auto_delete {
            return Err(CoreError::new(
                "RuntimeError",
                "Attempted join a thread that is marked for auto deletion.",
            ));
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
        Ok(())
    }

    pub fn is_alive(&self) -> CoreResult<bool> {
        if self.auto_delete {
            return Err(CoreError::new(
                "RuntimeError",
                "Attempted query the state of a thread that is marked for auto deletion.",
            ));
        }
        Ok(self.alive.load(Ordering::SeqCst))
    }

    /// `MarkForAutoDeletion`: the thread cleans itself up when it finishes.
    pub fn mark_for_auto_deletion(&mut self) {
        self.auto_delete = true;
        self.handle = None;
    }
}

impl Drop for Thread {
    fn drop(&mut self) {
        if !self.auto_delete {
            self.join().ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn start_and_join() {
        let counter = Arc::new(AtomicUsize::new(0));
        let c = counter.clone();
        let mut thread = Thread::new(move || {
            c.fetch_add(1, Ordering::SeqCst);
        });
        thread.start().unwrap();
        thread.join().unwrap();
        assert_eq!(counter.load(Ordering::SeqCst), 1);
        assert!(!thread.is_alive().unwrap());
    }

    #[test]
    fn is_alive_while_blocked() {
        let (tx, rx) = mpsc::channel::<()>();
        let mut thread = Thread::new(move || {
            rx.recv().ok();
        });
        thread.start().unwrap();
        assert!(thread.is_alive().unwrap());
        tx.send(()).unwrap();
        thread.join().unwrap();
        assert!(!thread.is_alive().unwrap());
    }

    #[test]
    fn detach_lets_the_thread_finish_itself() {
        let done = Arc::new(AtomicBool::new(false));
        let d = done.clone();
        let mut thread = Thread::new(move || {
            std::thread::sleep(Duration::from_millis(5));
            d.store(true, Ordering::SeqCst);
        });
        thread.start().unwrap();
        thread.mark_for_auto_deletion();
        assert!(thread.is_alive().is_err());
        for _ in 0..100 {
            if done.load(Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(done.load(Ordering::SeqCst));
    }

    #[test]
    fn runnable_trait_works() {
        struct Job(Arc<AtomicBool>);
        impl Runnable for Job {
            fn run(self: Box<Self>) {
                self.0.store(true, Ordering::SeqCst);
            }
        }
        let flag = Arc::new(AtomicBool::new(false));
        let mut thread = Thread::from_runnable(Box::new(Job(flag.clone())));
        thread.start().unwrap();
        thread.join().unwrap();
        assert!(flag.load(Ordering::SeqCst));
    }
}
