//! Prepared edits reuse sleeping helpers. Other callers keep their existing scoped workers.

use std::cell::Cell;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::{mpsc, Arc, Mutex, OnceLock};

type Job = Box<dyn FnOnce() + Send + 'static>;
type Reply<R> = std::thread::Result<R>;

static POOL: OnceLock<Pool> = OnceLock::new();
thread_local! { static ACTIVE: Cell<bool> = const { Cell::new(false) }; }

pub(super) struct Pool {
    sender: mpsc::Sender<Job>,
    len: usize,
}

pub(crate) fn prepare_workers() {
    POOL.get_or_init(|| {
        let (sender, receiver) = mpsc::channel::<Job>();
        let queue = Arc::new(Mutex::new(receiver));
        let wanted = super::threads().saturating_sub(1);
        let mut len = 0;
        for _ in 0..wanted {
            let queue = queue.clone();
            let worker = std::thread::Builder::new().name("pattern-fill".into()).spawn(move || loop {
                let next = queue.lock().unwrap().recv();
                let Ok(job) = next else { break };
                job();
            });
            if worker.is_err() {
                break;
            }
            len += 1;
        }
        Pool { sender, len }
    });
}

pub(super) fn active_pool() -> Option<&'static Pool> {
    ACTIVE.get().then(|| POOL.get()).flatten()
}

pub(crate) fn with_workers<R>(work: impl FnOnce() -> R) -> R {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) { ACTIVE.set(self.0); }
    }
    let _active = Reset(ACTIVE.replace(true));
    #[cfg(windows)]
    let _priority = windows::Priority::above_normal();
    work()
}

// Drop joins all submitted jobs even if the caller or an earlier helper panics.
struct Pending<R>(Vec<mpsc::Receiver<Reply<R>>>);

impl<R> Drop for Pending<R> {
    fn drop(&mut self) {
        for receiver in self.0.drain(..) {
            let _ = receiver.recv();
        }
    }
}

impl Pool {
    pub(super) fn len(&self) -> usize { self.len }

    /// Callers hold one shared CPU permit per submitted helper, including while joining.
    /// A nested map can therefore submit only to the remaining workers.
    pub(super) fn run<R: Send>(&self, helpers: usize, work: &(impl Fn() -> R + Sync)) -> Vec<R> {
        let mut pending = Pending(Vec::with_capacity(helpers));
        for _ in 0..helpers {
            let (tx, rx) = mpsc::sync_channel(1);
            let job: Box<dyn FnOnce() + Send + '_> = Box::new(move || {
                let outcome = catch_unwind(AssertUnwindSafe(|| with_workers(work)));
                let _ = tx.send(outcome);
            });
            // SAFETY: The receiver is registered before submission, and Pending blocks
            // on every outstanding job before this function can return or unwind.
            // A job's final send takes place after it has stopped using the borrowed work.
            let job: Job = unsafe { std::mem::transmute(job) };
            pending.0.push(rx);
            if let Err(disconnected) = self.sender.send(job) {
                disconnected.0();
            }
        }
        let mut parts = Vec::with_capacity(helpers + 1);
        parts.push(work());
        let mut failure = None;
        while let Some(receiver) = pending.0.pop() {
            match receiver.recv().expect("pattern fill worker disconnected") {
                Ok(part) => parts.push(part),
                Err(error) => { failure.get_or_insert(error); }
            }
        }
        if let Some(error) = failure {
            resume_unwind(error);
        }
        parts
    }
}

#[cfg(windows)]
mod windows {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut c_void;
        fn GetThreadPriority(thread: *mut c_void) -> i32;
        fn SetThreadPriority(thread: *mut c_void, priority: i32) -> i32;
    }

    pub(super) struct Priority(Option<i32>);

    impl Priority {
        pub(super) fn above_normal() -> Self {
            const ABOVE_NORMAL: i32 = 1;
            const PRIORITY_ERROR_RETURN: i32 = i32::MAX;
            // SAFETY: the pseudo-handle always refers to the current thread. The calls take only it and a number.
            unsafe {
                let thread = GetCurrentThread();
                let old = GetThreadPriority(thread);
                let raised = old != PRIORITY_ERROR_RETURN
                    && old < ABOVE_NORMAL
                    && SetThreadPriority(thread, ABOVE_NORMAL) != 0;
                Self(raised.then_some(old))
            }
        }
    }

    impl Drop for Priority {
        fn drop(&mut self) {
            if let Some(old) = self.0 {
                // SAFETY: as above. The guard lives on the thread that created it.
                unsafe { SetThreadPriority(GetCurrentThread(), old); }
            }
        }
    }
}
