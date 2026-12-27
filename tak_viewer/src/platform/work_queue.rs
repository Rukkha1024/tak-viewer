//! Where work off the drawing thread runs. Small persistent queues prepare geometry and free big
//! values, so that no frame starts a thread. Everything else, above all disk work, gets a thread of
//! its own per job (`spawn`) and never waits in, or holds up, the drawing queue.
use eframe::egui;
use std::sync::{mpsc, Arc, Mutex, OnceLock};
type Job = Box<dyn FnOnce() + Send + 'static>;
fn queue(threads: usize) -> mpsc::Sender<Job> {
    let (tx, rx) = mpsc::channel::<Job>();
    let rx = Arc::new(Mutex::new(rx));
    for _ in 0..threads {
        let rx = rx.clone();
        std::thread::spawn(move || loop {
            let job = rx.lock().unwrap().recv();
            match job {
                Ok(job) => job(),
                Err(_) => break,
            }
        });
    }
    tx
}
pub fn geometry(job: impl FnOnce() + Send + 'static) {
    static QUEUE: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
    let _ = QUEUE.get_or_init(|| queue(4)).send(Box::new(job));
}
pub fn retire<T: Send + 'static>(value: T) {
    static QUEUE: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
    let _ = QUEUE
        .get_or_init(|| queue(1))
        .send(Box::new(move || drop(value)));
}

/// Free a file's view data on another thread (big files take a moment).
pub fn drop_later<T: Send + 'static>(old: Option<T>) {
    let _span = crate::platform::bench_timing::span("retire.enqueue");
    if let Some(old) = old {
        retire(old);
    }
}

/// Send an answer, then wake the window: the frame that follows finds it. Without a reader the
/// answer is dropped and the window still wakes. False then.
pub fn answer<T>(sender: &mpsc::Sender<T>, ctx: &egui::Context, value: T) -> bool {
    let sent = sender.send(value).is_ok();
    ctx.request_repaint();
    sent
}

fn start<T: Send + 'static>(
    thread: std::thread::Builder,
    sender: mpsc::Sender<T>,
    ctx: &egui::Context,
    work: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<()> {
    let ctx = ctx.clone();
    thread.spawn(move || { answer(&sender, &ctx, work()); }).map(drop)
}

/// Run one job on a new thread and get its answer. A crash of `work` closes the channel and wakes
/// nothing. When the system gives no thread, this panics like `std::thread::spawn`.
pub fn spawn<T: Send + 'static>(
    ctx: &egui::Context,
    work: impl FnOnce() -> T + Send + 'static,
) -> mpsc::Receiver<T> {
    let (sender, receiver) = mpsc::channel();
    spawn_into(sender, ctx, work);
    receiver
}

/// `spawn` for many jobs with one reader. Answers come in the order the jobs finish.
pub fn spawn_into<T: Send + 'static>(
    sender: mpsc::Sender<T>,
    ctx: &egui::Context,
    work: impl FnOnce() -> T + Send + 'static,
) {
    start(std::thread::Builder::new(), sender, ctx, work).expect("failed to spawn thread");
}

/// `spawn` on a named thread, for a caller that tells the user when the system gives no thread.
pub fn try_spawn<T: Send + 'static>(
    name: &str,
    ctx: &egui::Context,
    work: impl FnOnce() -> T + Send + 'static,
) -> std::io::Result<mpsc::Receiver<T>> {
    let (sender, receiver) = mpsc::channel();
    start(std::thread::Builder::new().name(name.into()), sender, ctx, work)?;
    Ok(receiver)
}

/// Run `work` here. A crash in it gives `crashed()`, for a reader that shows its own words then.
pub fn or_on_crash<T>(work: impl FnOnce() -> T, crashed: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| crashed())
}

/// Bounds a test's wait for a specific worker result. Report the last state on timeout.
#[cfg(test)]
pub(crate) struct TestWatchdog(std::time::Instant);

#[cfg(test)]
impl TestWatchdog {
    pub(crate) fn new() -> Self { Self(std::time::Instant::now()) }

    pub(crate) fn pause(&self, pending: impl FnOnce() -> String) {
        let elapsed = self.0.elapsed();
        if elapsed >= std::time::Duration::from_secs(60) {
            panic!("still waiting after {elapsed:?}: {}", pending());
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

/// Holds a worker at its wake-up. A test then sees what the window would find at that moment.
/// egui reports one immediate wake-up per context until its next pass: take a new context per job,
/// and read the answer with another one, since the held worker keeps this one locked.
#[cfg(test)]
pub(crate) struct TestWakes(mpsc::Receiver<(Option<String>, mpsc::Sender<()>)>);

#[cfg(test)]
impl TestWakes {
    pub(crate) fn new() -> (egui::Context, Self) {
        let ctx = egui::Context::default();
        let (wakes, held) = mpsc::channel();
        let test = std::thread::current().id();
        ctx.set_request_repaint_callback(move |_| {
            let thread = std::thread::current();
            if thread.id() == test { return; }
            let (go, wait) = mpsc::channel::<()>();
            if wakes.send((thread.name().map(str::to_owned), go)).is_ok() { let _ = wait.recv(); }
        });
        (ctx, Self(held))
    }

    /// Wait for a wake-up, look, then let the worker go on. The name of its thread.
    pub(crate) fn next(&self, look: impl FnOnce()) -> Option<String> {
        let (thread, _go) = self.0.recv_timeout(std::time::Duration::from_secs(60)).expect("a worker wakes the window");
        look();
        thread
    }

    pub(crate) fn none(&self) -> bool { self.0.try_recv().is_err() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_job_answers_then_wakes_while_the_drawing_workers_are_busy() {
        let (hold, held) = mpsc::channel::<()>();
        let held = Arc::new(Mutex::new(held));
        for _ in 0..4 {
            let held = held.clone();
            geometry(move || { let _ = held.lock().unwrap().recv(); });
        }
        let (ctx, wakes) = TestWakes::new();
        let answer = spawn(&ctx, || 7);
        assert_eq!(wakes.next(|| assert_eq!(answer.try_recv(), Ok(7), "the answer comes before the wake-up")), None);
        drop(hold);
    }

    #[test]
    fn a_job_nobody_waits_for_still_wakes_and_a_broken_one_only_closes_the_channel() {
        let (ctx, wakes) = TestWakes::new();
        let (go, gate) = mpsc::channel::<()>();
        drop(spawn(&ctx, move || gate.recv()));
        go.send(()).unwrap();
        wakes.next(|| ());
        let (ctx, wakes) = TestWakes::new();
        let answer = spawn(&ctx, || -> u8 { panic!("made up for this test") });
        assert_eq!(answer.recv_timeout(Duration::from_secs(60)), Err(mpsc::RecvTimeoutError::Disconnected));
        assert!(wakes.none());
        let (ctx, wakes) = TestWakes::new();
        let answer = spawn(&ctx, || or_on_crash(|| panic!("made up for this test"), || "its own words"));
        wakes.next(|| assert_eq!(answer.try_recv(), Ok("its own words")));
    }

    #[test]
    fn a_job_without_a_thread_is_an_error_and_sends_and_wakes_nothing() {
        let (ctx, wakes) = TestWakes::new();
        let (sender, answer) = mpsc::channel();
        // No system has room for a stack of this size.
        assert!(start(std::thread::Builder::new().stack_size(1 << 60), sender, &ctx, || 7).is_err());
        assert_eq!(answer.try_recv(), Err(mpsc::TryRecvError::Disconnected));
        assert!(wakes.none());
        let answer = try_spawn("a name", &ctx, || 7).unwrap();
        assert_eq!(wakes.next(|| assert_eq!(answer.try_recv(), Ok(7))).as_deref(), Some("a name"));
    }
}
