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
    #[cfg(test)]
    let slow = late::delay(4);
    #[cfg(test)]
    let work = move || {
        let value = work();
        if slow { late::pause(); }
        value
    };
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

#[cfg(test)]
pub(crate) mod late {
    use std::cell::Cell;
    use std::process::Command;
    use std::sync::atomic::{AtomicU8, Ordering};

    thread_local! {
        static SEED: Cell<u8> = Cell::new(match std::env::var("TAK_LATE_WORKERS") {
            Ok(s) => s.parse::<u8>().ok().filter(|n| *n <= 7).expect("TAK_LATE_WORKERS needs 0..7"),
            Err(_) => 0,
        });
        static FRAME: Cell<u64> = const { Cell::new(0) };
        static FIRST: Cell<Option<u64>> = const { Cell::new(None) };
        static HOLD: Cell<bool> = const { Cell::new(false) };
    }

    pub(crate) fn seed() -> u8 { SEED.with(Cell::get) }

    // The undelayed child reports the paths it actually used, including indirect calls.
    pub(crate) fn delay(n: u8) -> bool {
        static SEEN: AtomicU8 = AtomicU8::new(0);
        if seed() == 0 && SEEN.fetch_or(1 << n, Ordering::Relaxed) & (1 << n) == 0
            && std::env::var_os("TAK_LATE_WORKERS").is_some() {
            eprintln!("late-path={n}");
        }
        seed() == n
    }

    pub(crate) fn release() { SEED.with(|v| v.set(0)); }

    pub(crate) fn frame(ctx: &eframe::egui::Context, rows: impl FnOnce() -> bool) {
        if !matches!(seed(), 0 | 1 | 7) || !ctx.output(|o| o.num_completed_passes == 0) { return; }
        if seed() == 7 {
            // Release on the frame after the first visible list, even if the pointer moved.
            // Bound the hold for windows that never display recordings.
            let ready = rows();
            let hold = ctx.data_mut(|d| {
                let id = eframe::egui::Id::new("late-rows");
                let left = d.get_temp::<u8>(id).unwrap_or(24);
                d.insert_temp(id, if ready { 0 } else { left.saturating_sub(1) });
                left > 0
            });
            HOLD.with(|v| v.set(hold));
            if hold { ctx.request_repaint(); }
        } else {
            FRAME.with(|v| v.set(v.get() + 1));
            if seed() == 1 && FIRST.with(|v| v.get().is_none()) { ctx.request_repaint(); }
        }
    }

    pub(crate) fn hold_comments() -> bool {
        if FRAME.with(Cell::get) != 0 { delay(1); }
        match seed() {
            5 => true, // Until the pointer is over Recordings.
            7 => HOLD.with(Cell::get),
            1 => {
                let now = FRAME.with(Cell::get);
                now != 0 && FIRST.with(|v| {
                    if v.get().is_none() { v.set(Some(now)); }
                    v.get() == Some(now)
                })
            }
            _ => false,
        }
    }

    pub(crate) fn pause() { std::thread::sleep(std::time::Duration::from_millis(150)); }

    // Pass the plan as nonmatching --skip values. No rewriting the checkout, no rebuild
    // per plan. Run the real libtest function in a clean process for every schedule.
    #[test]
    #[ignore = "checks/late_tests.py supplies exact test names"]
    fn run_late_plan() {
        assert!(cfg!(target_os = "linux"), "late tests require Linux");
        let exe = std::env::current_exe().unwrap();
        let list = |ignored| {
            let mut command = Command::new(&exe);
            command.arg("--list");
            if ignored { command.arg("--ignored"); }
            let out = command.output().unwrap();
            assert!(out.status.success());
            String::from_utf8(out.stdout).unwrap().lines()
                .filter_map(|line| line.strip_suffix(": test").map(str::to_owned))
                .collect::<std::collections::BTreeSet<_>>()
        };
        let tests = list(false);
        let ignored = list(true);
        let args: Vec<_> = std::env::args().collect();
        let mut jobs: Vec<_> = args.iter().filter_map(|arg| {
            let request = arg.strip_prefix("late:")?;
            let (kind, name) = request.split_once(':').unwrap();
            if !tests.contains(name) || ignored.contains(name) != (kind != "auto") { return None; }
            Some((kind, name, 0u8))
        }).collect();
        let names: Vec<_> = jobs.iter().map(|job| job.1).collect();
        println!("LATE_SELECTED {}", serde_json::to_string(&names).unwrap());
        let mut results = vec![];
        let lanes = std::thread::available_parallelism().map_or(1, usize::from).min(8);
        // Two bounded batches. A long-running case never serializes unrelated tests.
        while !jobs.is_empty() {
            let count = jobs.len().min(lanes);
            let pending = std::sync::Mutex::new(std::mem::take(&mut jobs).into_iter());
            let batch = tak_core::test_support::lanes(count, |_| {
                let mut done = vec![];
                loop {
                    let job = pending.lock().unwrap().next();
                    let Some((kind, name, n)) = job else { break };
                    let mut cmd = Command::new(&exe);
                    cmd.args(["--exact", name, "--nocapture", "--color=never"]);
                    if matches!(kind, "flow" | "click") { cmd.arg("--ignored"); }
                    let out = cmd.env("TAK_LATE_WORKERS", n.to_string()).output().unwrap();
                    let stdout = String::from_utf8_lossy(&out.stdout);
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    // An exact child can return Err without panicking. No verdict is distinct from FAILED.
                    let failed = format!("test {name} ... FAILED");
                    let passed = if stdout.lines().any(|s| s == failed || s.starts_with("test result: FAILED.")) {
                        Some(false)
                    } else if stdout.lines().any(|s| s.starts_with("test result: ok. 1 passed;")) {
                        Some(out.status.success())
                    } else {
                        None
                    };
                    let error = (passed == Some(false)).then(|| {
                        let mut lines = stderr.lines().filter(|s| !s.trim().is_empty() && !s.starts_with("late-path="));
                        let first = lines.clone().find(|s| s.contains("panicked at") || s.starts_with("Error:"))
                            .or_else(|| lines.next());
                        first.map(str::to_owned).unwrap_or_else(|| format!("{failed} ({})", out.status))
                    });
                    let paths: Vec<u8> = stderr.lines().filter_map(|s| s.strip_prefix("late-path=")?.parse().ok()).collect();
                    done.push((kind, name, n, passed, error, paths));
                }
                done
            });
            for (kind, name, n, passed, error, paths) in batch.into_iter().flatten() {
                results.push((name, n, passed, error));
                if n != 0 || passed != Some(true) { continue; }
                let schedules = match kind {
                    "flow" => vec![1, 2],
                    "click" => vec![5, 6],
                    "auto" => {
                        let mut list: Vec<_> = (1..=4).filter(|k| paths.contains(k)).collect();
                        if (1..=3).all(|k| paths.contains(&k)) { list.push(7); }
                        list
                    }
                    _ => panic!("unknown schedule"),
                };
                jobs.extend(schedules.into_iter().map(|delay| (kind, name, delay)));
            }
        }
        results.sort();
        println!("LATE_RESULTS {}", serde_json::to_string(&results).unwrap());
        assert!(!results.is_empty() && results.iter().all(|r| r.2 == Some(true)), "check LATE_RESULTS");
    }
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
