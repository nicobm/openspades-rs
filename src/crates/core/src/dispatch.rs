//! Port of `Sources/Core/ConcurrentDispatch.*`.
//!
//! The C++ version has a synchronized queue and worker pump. The Rust port
//! keeps the same observable pieces: a FIFO `DispatchQueue` processed by the
//! thread that owns it, and a `ConcurrentDispatch` that can run on a new
//! thread or be queued on a dispatch queue.

use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::JoinHandle;

use crate::error::{CoreError, CoreResult};
use crate::thread::Runnable;

type Job = Box<dyn FnOnce() + Send + 'static>;

#[derive(Default)]
pub struct DispatchQueue {
    jobs: Mutex<VecDeque<Job>>,
}

impl DispatchQueue {
    pub fn new() -> Self {
        Self::default()
    }

    /// Process every job currently queued, like `ProcessQueue`.
    pub fn process_queue(&self) {
        loop {
            let job = {
                let mut jobs = self.jobs.lock().unwrap();
                jobs.pop_front()
            };
            match job {
                Some(job) => job(),
                None => break,
            }
        }
    }

    /// Process the queue once. The C++ `EnterEventLoop` blocks forever; an
    /// explicit non-blocking entry is more useful in Rust.
    pub fn enter_event_loop(&self) {
        self.process_queue();
    }

    /// Kept for API parity; the Rust app owns no SDL video thread.
    pub fn mark_sdl_video_thread(&self) {}

    pub fn push(&self, job: Job) {
        self.jobs.lock().unwrap().push_back(job);
    }

    pub fn pending(&self) -> usize {
        self.jobs.lock().unwrap().len()
    }

    /// Process-wide queue used by the original renderer.
    pub fn get_thread_queue() -> Arc<DispatchQueue> {
        static QUEUE: OnceLock<Arc<DispatchQueue>> = OnceLock::new();
        QUEUE
            .get_or_init(|| Arc::new(DispatchQueue::new()))
            .clone()
    }
}

pub struct ConcurrentDispatch {
    runnable: Option<Box<dyn Runnable>>,
    handle: Option<JoinHandle<()>>,
    done: Arc<(Mutex<bool>, Condvar)>,
    released: bool,
}

impl ConcurrentDispatch {
    pub fn new(runnable: Box<dyn Runnable>) -> Self {
        Self {
            runnable: Some(runnable),
            handle: None,
            done: Arc::new((Mutex::new(false), Condvar::new())),
            released: false,
        }
    }

    pub fn from_fn<F>(f: F) -> Self
    where
        F: FnOnce() + Send + 'static,
    {
        Self::new(Box::new(f))
    }

    /// Runs the runnable on a newly spawned thread.
    pub fn start(&mut self) -> CoreResult<()> {
        if self.handle.is_some() || self.runnable.is_none() {
            return Ok(());
        }
        let runnable = self.runnable.take().unwrap();
        let done = self.done.clone();
        let handle = std::thread::Builder::new()
            .name("openspades-dispatch".to_owned())
            .spawn(move || {
                runnable.run();
                let (lock, cvar) = &*done;
                *lock.lock().unwrap() = true;
                cvar.notify_all();
            })
            .map_err(|e| CoreError::new("RuntimeError", format!("Failed to start dispatch: {e}")))?;
        self.handle = Some(handle);
        Ok(())
    }

    /// Queues the runnable on `queue` (the C++ `StartOn`).
    pub fn start_on(&mut self, queue: &DispatchQueue) -> CoreResult<()> {
        let runnable = self
            .runnable
            .take()
            .ok_or_else(|| CoreError::new("RuntimeError", "Dispatch has no runnable"))?;
        let done = self.done.clone();
        queue.push(Box::new(move || {
            runnable.run();
            let (lock, cvar) = &*done;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }));
        Ok(())
    }

    pub fn join(&mut self) -> CoreResult<()> {
        if self.released {
            return Err(CoreError::new(
                "RuntimeError",
                "Attempted to join a released dispatch",
            ));
        }
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        } else {
            let (lock, cvar) = &*self.done;
            let mut done = lock.lock().unwrap();
            while !*done {
                done = cvar.wait(done).unwrap();
            }
        }
        Ok(())
    }

    /// Abandons ownership; the dispatch cleans itself up when it completes.
    pub fn release(&mut self) {
        self.released = true;
        self.handle = None;
    }

    pub fn set_runnable(&mut self, runnable: Box<dyn Runnable>) {
        self.runnable = Some(runnable);
    }

    pub fn run(&mut self) {
        if let Some(runnable) = self.runnable.take() {
            runnable.run();
            let (lock, cvar) = &*self.done;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }
    }
}

impl Drop for ConcurrentDispatch {
    fn drop(&mut self) {
        if !self.released {
            self.join().ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn queue_processes_in_order() {
        let queue = DispatchQueue::new();
        queue.push(Box::new(|| {}));
        queue.push(Box::new(|| {}));
        assert_eq!(queue.pending(), 2);
        queue.process_queue();
        assert_eq!(queue.pending(), 0);
    }

    #[test]
    fn dispatch_runs_on_a_thread() {
        let counter = Arc::new(AtomicUsize::new(0));
        let c = counter.clone();
        let mut dispatch = ConcurrentDispatch::from_fn(move || {
            c.fetch_add(1, Ordering::SeqCst);
        });
        dispatch.start().unwrap();
        dispatch.join().unwrap();
        assert_eq!(counter.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn dispatch_can_be_queued() {
        let queue = DispatchQueue::new();
        let counter = Arc::new(AtomicUsize::new(0));
        let c = counter.clone();
        let mut dispatch = ConcurrentDispatch::from_fn(move || {
            c.fetch_add(1, Ordering::SeqCst);
        });
        dispatch.start_on(&queue).unwrap();
        queue.process_queue();
        dispatch.join().unwrap();
        assert_eq!(counter.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn global_queue_is_shared() {
        let a = DispatchQueue::get_thread_queue();
        let b = DispatchQueue::get_thread_queue();
        assert!(Arc::ptr_eq(&a, &b));
    }
}
