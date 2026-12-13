//! The render thread.
use super::*;

/// Runs the renderer on its own thread, so the guest does not wait for recording.
#[derive(Debug)]
pub struct RenderThread {
    sender: Option<std::sync::mpsc::SyncSender<Vec<RenderCommand>>>,
    thread: Option<std::thread::JoinHandle<()>>,
    screens: ScreenImages,
    /// Asks the thread to end: senders the emulator's GPU thread keeps (its render sink)
    /// would keep the channel open after ours is dropped.
    stop: Arc<AtomicBool>,
}

/// Batches of commands the emulator may be ahead of the renderer: about three frames. The
/// GPU thread hands a frame over in runs of a few hundred commands (see `wiiu_gpu`'s worker),
/// so a queue of three batches made the emulation thread wait for the renderer far more
/// often, and while it waits no sound is made (Breath of the Wild crackled).
const RENDER_QUEUE_LENGTH: usize = 48;
/// How often a thread with nothing to do looks whether it should end.
const STOP_CHECK: std::time::Duration = std::time::Duration::from_millis(50);

impl RenderThread {
    /// # Errors
    /// Fails if the thread cannot be spawned.
    pub fn spawn(mut renderer: LatteRenderer) -> std::io::Result<Self> {
        let screens = renderer.screens();
        let (sender, receiver) =
            std::sync::mpsc::sync_channel::<Vec<RenderCommand>>(RENDER_QUEUE_LENGTH);
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let thread =
            std::thread::Builder::new().name("shocora-render".into()).spawn(move || {
                while !stopped.load(Ordering::Acquire) {
                    let commands = match receiver.try_recv() {
                        Ok(commands) => commands,
                        Err(std::sync::mpsc::TryRecvError::Empty) => {
                            // Nothing new: the frame's last parts go to the GPU now.
                            renderer.settle();
                            match receiver.recv_timeout(STOP_CHECK) {
                                Ok(commands) => commands,
                                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                            }
                        }
                        Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                    };
                    renderer.execute(&commands);
                }
            })?;
        Ok(Self { sender: Some(sender), thread: Some(thread), screens, stop })
    }

    #[inline]
    pub fn screens(&self) -> ScreenImages {
        self.screens.clone()
    }

    /// The thread itself (for profilers).
    #[inline]
    pub const fn thread(&self) -> Option<&std::thread::JoinHandle<()>> {
        self.thread.as_ref()
    }

    /// A clonable handle for the emulation thread.
    #[inline]
    pub fn sender(&self) -> Option<std::sync::mpsc::SyncSender<Vec<RenderCommand>>> {
        self.sender.clone()
    }
}

impl Drop for RenderThread {
    fn drop(&mut self) {
        self.sender = None;
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
