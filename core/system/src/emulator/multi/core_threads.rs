//! Host threads for cores 0 and 2 that live from frame to frame, as Cemu keeps its core
//! threads. Starting two threads every frame took milliseconds on Windows (each start runs
//! every loaded library's thread hook), time the frame lost on both cores.
//!
//! A frame hands each thread a closure that borrows the frame's state, and waits for all of
//! them before that state goes away ([`Frame`] waits even while unwinding).

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Condvar, Mutex, PoisonError},
    thread::JoinHandle,
};

type Job = Box<dyn FnOnce() + Send + 'static>;

#[derive(Default)]
struct Slot {
    state: Mutex<SlotState>,
    changed: Condvar,
}

#[derive(Default)]
struct SlotState {
    job: Option<Job>,
    busy: bool,
    /// The last job panicked.
    panicked: bool,
    closing: bool,
}

/// One host thread per side core, waiting for the next frame's work.
pub(crate) struct CoreThreads {
    slots: Vec<Arc<Slot>>,
    handles: Vec<JoinHandle<()>>,
}

impl std::fmt::Debug for CoreThreads {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoreThreads").field("threads", &self.handles.len()).finish()
    }
}

impl CoreThreads {
    /// Starts a thread for each name; `None` if one cannot be started.
    pub(crate) fn new(names: &[String]) -> Option<Self> {
        let mut slots = Vec::new();
        let mut handles = Vec::new();
        for name in names {
            let slot = Arc::new(Slot::default());
            let worker = Arc::clone(&slot);
            let handle =
                std::thread::Builder::new().name(name.clone()).spawn(move || serve(&worker));
            match handle {
                Ok(handle) => {
                    slots.push(slot);
                    handles.push(handle);
                }
                Err(error) => {
                    log::error!("cannot start {name}: {error}");
                    let pool = Self { slots, handles };
                    drop(pool);
                    return None;
                }
            }
        }
        Some(Self { slots, handles })
    }

    /// Hands out one frame's work; dropping the [`Frame`] waits for all of it.
    pub(crate) const fn frame(&self) -> Frame<'_> {
        Frame { threads: self, started: 0 }
    }
}

impl Drop for CoreThreads {
    fn drop(&mut self) {
        for slot in &self.slots {
            slot.state.lock().unwrap_or_else(PoisonError::into_inner).closing = true;
            slot.changed.notify_all();
        }
        for handle in self.handles.drain(..) {
            let _ = handle.join();
        }
    }
}

fn serve(slot: &Slot) {
    let mut state = slot.state.lock().unwrap_or_else(PoisonError::into_inner);
    loop {
        if let Some(job) = state.job.take() {
            drop(state);
            let panicked = catch_unwind(AssertUnwindSafe(job)).is_err();
            state = slot.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.busy = false;
            state.panicked = panicked;
            slot.changed.notify_all();
            continue;
        }
        if state.closing {
            return;
        }
        state = slot.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
    }
}

/// The work of one frame on the side cores.
pub(crate) struct Frame<'p> {
    threads: &'p CoreThreads,
    started: usize,
}

impl Frame<'_> {
    /// Runs `job` on the next thread. Returns `false` if there is no thread left.
    ///
    /// # Safety
    /// What `job` borrows must outlive `self`, and `self` must be dropped or joined, not
    /// forgotten: that is when the job is known to be over.
    pub(crate) unsafe fn spawn<'f>(&mut self, job: impl FnOnce() + Send + 'f) -> bool {
        let Some(slot) = self.threads.slots.get(self.started) else { return false };
        let job: Box<dyn FnOnce() + Send + 'f> = Box::new(job);
        // SAFETY: `Frame` waits for every job it started before it is gone (also while
        // unwinding), and the caller keeps what the job borrows alive that long.
        let job: Job = unsafe { std::mem::transmute::<Box<dyn FnOnce() + Send + 'f>, Job>(job) };
        let mut state = slot.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.job = Some(job);
        state.busy = true;
        state.panicked = false;
        drop(state);
        slot.changed.notify_all();
        self.started += 1;
        true
    }

    /// Waits for every job started; returns, per job, whether it panicked.
    pub(crate) fn join(mut self) -> Vec<bool> {
        self.wait()
    }

    fn wait(&mut self) -> Vec<bool> {
        let started = std::mem::take(&mut self.started);
        self.threads.slots[..started]
            .iter()
            .map(|slot| {
                let mut state = slot.state.lock().unwrap_or_else(PoisonError::into_inner);
                while state.busy {
                    state = slot.changed.wait(state).unwrap_or_else(PoisonError::into_inner);
                }
                state.panicked
            })
            .collect()
    }
}

impl Drop for Frame<'_> {
    fn drop(&mut self) {
        self.wait();
    }
}
