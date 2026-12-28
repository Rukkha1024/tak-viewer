//! EXPLORER progress reads: one lazy worker, one visible batch outstanding, no UI-thread I/O.

use eframe::egui;
use tak_core::edit::save::ProgressSource;
use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

/// A row without a time is never read or remembered.
pub use tak_core::file_stamp::TimedStamp as Stamp;

const BATCH: usize = 16;
const CACHE: usize = 1024;

pub(crate) const WORDS: [&str; 6] = [
    "Empty", "Recorded", "Reviewed", "Cleaned", "Labeled", "Exported",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State(pub Option<i64>);

impl State {
    /// Its place in `WORDS`.
    pub(crate) fn choice(self) -> Option<usize> {
        usize::try_from(self.0.unwrap_or(0))
            .ok()
            .filter(|&n| n < WORDS.len())
    }

    pub fn label(self) -> Cow<'static, str> {
        self.choice().map_or_else(
            || format!("Progress {}", self.0.unwrap()).into(),
            |i| WORDS[i].into(),
        )
    }
}

pub fn saved(take: &tak_core::tak::Take) -> Option<State> {
    if tak_core::c3d::command::is_c3d(&take.path) { return None; }
    match take.meta("Progress") {
        Some(value) => tak_core::tak::progress::number(value).map(|n| State(Some(n))),
        None => Some(State(None)),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Local(PathBuf),
    /// WORKSPACE spelling and the recording from which the badge or batch was read.
    Row(PathBuf, ProgressSource),
    Remote(crate::storage::ssh::RemoteLocation),
}

impl Target {
    pub fn path(&self) -> &Path {
        match self {
            Self::Local(path) | Self::Row(path, _) => path,
            Self::Remote(location) => Path::new(&location.path),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pick {
    pub target: Target,
    pub before: State,
    pub after: State,
    pub stamp: Option<Stamp>,
}

type Request = (PathBuf, Stamp);
type Answer = (Request, Option<(State, ProgressSource)>);

struct Worker {
    send: mpsc::SyncSender<Vec<Request>>,
    receive: mpsc::Receiver<Vec<Answer>>,
}

#[derive(Default)]
pub struct Cache {
    entries: HashMap<PathBuf, (Stamp, Option<State>, Option<Stamp>)>,
    sources: HashMap<PathBuf, ProgressSource>,
    insertion_order: VecDeque<PathBuf>,
    visible: bool,
    running: bool,
    pending: Vec<Request>,
    worker: Option<Worker>,
    paused: Option<Arc<AtomicBool>>,
}

impl Cache {
    pub fn begin_frame(&mut self) {
        self.visible = false;
        self.pending.clear();
        let Some(worker) = &self.worker else { return };
        match worker.receive.try_recv() {
            Ok(answers) => {
                self.running = false;
                for ((path, stamp), value) in answers {
                    if !self
                        .entries
                        .get(&path)
                        .is_some_and(|(_, _, old)| *old == Some(stamp))
                    {
                        self.remember(path.clone(), stamp, value.as_ref().map(|(state, _)| *state));
                        if let Some((_, source)) = value {
                            self.sources.insert(path, source);
                        }
                    }
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.running = false;
                self.worker = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    pub fn show(&mut self) {
        self.visible = true;
    }

    pub fn visible_row(&mut self, path: &Path, stamp: Stamp) -> Option<(Stamp, State)> {
        if tak_core::c3d::command::is_c3d(path) { return None; }
        if let Some(&(cached_stamp, value, previous)) = self.entries.get(path) {
            if cached_stamp == stamp || previous == Some(stamp) {
                return value.map(|value| (cached_stamp, value));
            }
        }
        if self.visible
            && !self.running
            && self.pending.len() < BATCH
            && !self.pending.iter().any(|(queued, _)| queued == path)
        {
            self.pending.push((path.to_owned(), stamp));
        }
        None
    }

    /// Opening never waits for a badge. A started positional read may finish.
    pub fn pause(&self) {
        if let Some(paused) = &self.paused {
            paused.store(true, Ordering::Relaxed);
        }
    }

    pub fn finish_frame(&mut self, ctx: &egui::Context, opening: bool) {
        if opening || !self.visible {
            self.pause();
            return;
        }
        if self.running || self.pending.is_empty() {
            return;
        }
        if self.worker.is_none() {
            let paused = self
                .paused
                .get_or_insert_with(|| Arc::new(AtomicBool::new(false)))
                .clone();
            self.worker = start_worker(ctx.clone(), paused);
        }
        if let Some(worker) = &self.worker {
            self.paused
                .as_ref()
                .unwrap()
                .store(false, Ordering::Relaxed);
            self.running = worker
                .send
                .try_send(std::mem::take(&mut self.pending))
                .is_ok();
        }
    }

    pub fn has_work(&self) -> bool {
        self.running || !self.pending.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn worker_started(&self) -> bool {
        self.worker.is_some()
    }

    pub fn target(&self, path: &Path) -> Target {
        match self.sources.get(path) {
            Some(source) => Target::Row(path.to_owned(), source.clone()),
            None => Target::Local(path.to_owned()),
        }
    }

    pub fn written(&mut self, path: PathBuf, stamp: Stamp, state: State, previous: Option<Stamp>, source: ProgressSource) {
        let previous = self
            .entries
            .get(&path)
            .and_then(|(current, _, old)| previous.or(*old).or(Some(*current)))
            .or(previous);
        self.remember(path.clone(), stamp, Some(state));
        self.sources.insert(path.clone(), source);
        if let Some(entry) = self.entries.get_mut(&path) {
            entry.2 = previous;
        }
    }

    fn remember(&mut self, path: PathBuf, stamp: Stamp, value: Option<State>) {
        self.sources.remove(&path);
        if !self.entries.contains_key(&path) {
            if self.entries.len() == CACHE {
                let oldest = self.insertion_order.pop_front().unwrap();
                self.entries.remove(&oldest);
                self.sources.remove(&oldest);
            }
            self.insertion_order.push_back(path.clone());
        }
        self.entries.insert(path, (stamp, value, None));
    }
}

impl Drop for Cache {
    fn drop(&mut self) {
        self.pause();
    }
}

fn start_worker(ctx: egui::Context, paused: Arc<AtomicBool>) -> Option<Worker> {
    let (send, jobs) = mpsc::sync_channel::<Vec<Request>>(1);
    let (results, receive) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("take-progress".into())
        .spawn(move || {
            while let Ok(batch) = jobs.recv() {
                let answers = read_batch(batch, &paused, read_row);
                if results.send(answers).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        })
        .ok()?;
    Some(Worker { send, receive })
}

fn read_batch<T>(
    batch: Vec<Request>,
    paused: &AtomicBool,
    mut read: impl FnMut(&Path, Stamp, &dyn Fn() -> bool) -> Option<T>,
) -> Vec<(Request, Option<T>)> {
    let mut answers = Vec::new();
    for (path, stamp) in batch {
        let interrupted = Cell::new(false);
        let can_read = || {
            interrupted.set(interrupted.get() || paused.load(Ordering::Relaxed));
            !interrupted.get()
        };
        if !can_read() {
            break;
        }
        let value = read(&path, stamp, &can_read);
        if !can_read() {
            break;
        }
        answers.push(((path, stamp), value));
    }
    answers
}

fn read_row(path: &Path, expected: Stamp, can_read: &dyn Fn() -> bool) -> Option<(State, ProgressSource)> {
    if tak_core::c3d::command::is_c3d(path) { return None; }
    let (source, file) = ProgressSource::open(path).ok()?;
    if !can_read() || Stamp::of(&file.metadata().ok()?)? != expected {
        return None;
    }
    let (value, _) = tak_core::tak::progress::read(&file, expected.size, can_read).ok()?;
    // A concurrent replacement must not publish progress against the old listing.
    if !can_read() || Stamp::at(path)? != expected {
        return None;
    }
    Some((State(value), source))
}

/// Read the starting value for an explicit batch pick, including rows off screen.
pub fn read_pick(path: PathBuf, after: State) -> Option<Pick> {
    let stamp = Stamp::at(&path)?;
    let (before, source) = read_row(&path, stamp, &|| true)?;
    Some(Pick { target: Target::Row(path, source), before, after, stamp: Some(stamp) })
}

pub(crate) fn valid_bench(paths: &[String]) -> bool { !paths.is_empty() }

pub fn bench(paths: &[String]) -> i32 {
    use std::time::Instant;
    if !valid_bench(paths) {
        eprintln!("--bench-progress 뒤에 TAK 또는 TAKM 파일 경로를 넣으세요.");
        return 2;
    }
    let mut failed = false;
    for path in paths {
        let path = crate::storage::workspace::resolve_path(path);
        if tak_core::c3d::command::is_c3d(&path) {
            eprintln!("C3D에는 진행 상태가 없어요.");
            failed = true;
            continue;
        }
        let start = Instant::now();
        let result = (|| {
            let file = File::open(&path)?;
            let size = file.metadata()?.len();
            let (number, bytes) = tak_core::tak::progress::read(&file, size, || true)?;
            Ok::<_, tak_core::tak::TakError>((size, number, bytes))
        })();
        match result {
            Ok((size, number, bytes)) => println!(
                "{} | {size} file bytes | {} | {bytes} read bytes | {:.3} ms",
                path.display(),
                State(number).label(),
                crate::platform::bench_timing::ms_since(start),
            ),
            Err(error) => {
                eprintln!("{} | {error}", path.display());
                failed = true;
            }
        }
    }
    i32::from(failed)
}

#[cfg(test)]
mod tests;
