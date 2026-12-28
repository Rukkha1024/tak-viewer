//! Recordings of the open files. One worker for the loaded view, dropped when its file changes. Rows
//! already read stay with their path, so a view change shows them at once.
use super::*;
use std::collections::VecDeque;
use std::sync::mpsc::{sync_channel, Sender, RecvTimeoutError};
use std::sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}};
use tak_core::{file_stamp, takm};

/// Files whose rows stay in memory.
const KEPT: usize = 32;

/// Waits after a failed read of a file that this window has just written. Then each second.
const SOON_MS: [u64; 3] = [50, 100, 200];

/// Why there are no rows.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub(in crate::app) enum Trouble { Denied, Unreadable }

impl Trouble {
    pub(super) fn text(self) -> &'static str {
        match self {
            Trouble::Denied => "이 파일을 읽을 권한이 없어요.",
            Trouble::Unreadable => "파일이 손상됐거나 다른 프로그램이 쓰고 있어요.",
        }
    }
    fn of(e: &std::io::Error) -> Self {
        if e.kind() == std::io::ErrorKind::PermissionDenied { Trouble::Denied } else { Trouble::Unreadable }
    }
}

type Rows = Result<Vec<RecordingInfo>, Trouble>;

pub(super) fn read(path: &Path) -> Rows {
    let list = takm::actions::list(path).map_err(|_|
        std::fs::File::open(path).err().map_or(Trouble::Unreadable, |e| Trouble::of(&e)))?;
    Ok(list.into_iter().map(|r| RecordingInfo {
        number: r.number, id: r.id, start_ms: r.start_ms, start: start_stamp(r.start_ms),
        elapsed_ms: r.elapsed_ms, complete: r.complete,
    }).collect())
}

/// The TAK and TAKM that were compared, and whether the TAKM was made from the TAK. Rows are only
/// ever added inside the same file, a save makes a new one.
type Proof = (file_stamp::FileStamp, (u64, u64), bool);

/// The same check as before a recording. It reads the whole TAK, so only a TAKM with recordings asks,
/// and only while the view is there.
fn made_from(takm: &Path, source: &Path, proof: &mut Option<Proof>, stop: &dyn Fn() -> bool) -> Result<bool, Trouble> {
    let key = || Ok::<_, std::io::Error>((file_stamp::at(source)?, file_stamp::number(&std::fs::File::open(takm)?)?));
    let (tak, number) = key().map_err(|e| Trouble::of(&e))?;
    if let Some((_, _, fits)) = proof.filter(|p| (p.0, p.1) == (tak, number)) { return Ok(fits); }
    let fits = takm::made_from(takm, source, stop).ok().flatten().ok_or(Trouble::Unreadable)?;
    *proof = Some((tak, number, fits));
    Ok(fits)
}

/// `turn`: the last `refresh` before this read began.
struct Update { turn: u64, real: Option<PathBuf>, rows: Rows, proof: Option<Proof> }

struct Known { path: PathBuf, rows: Arc<Rows>, proof: Option<Proof> }

#[derive(Default)]
pub(in crate::app) struct Catalog { worker: Option<Worker>, known: VecDeque<Known> }

struct Worker {
    owner: PathBuf,
    /// The same file as a save names it.
    real: Option<PathBuf>,
    file_id: usize,
    wake: Sender<u64>,
    /// How often `refresh` asked.
    turn: u64,
    updates: Receiver<Update>,
    stop: Arc<Stop>,
}

/// Tells the thread that nobody waits for it any more.
#[derive(Default)]
struct Stop { set: AtomicBool, #[cfg(test)] asked: std::sync::atomic::AtomicUsize }

impl Drop for Worker { fn drop(&mut self) { self.stop.set.store(true, Relaxed); } }

impl Worker {
    /// `seen`: number and ID of the recordings at the last read.
    fn start(owner: &Path, file_id: usize, mut proof: Option<Proof>, mut seen: Vec<(usize, String)>, ctx: egui::Context) -> Self {
        let (wake, asked) = channel();
        let (tx, updates) = sync_channel(1);
        #[cfg(test)]
        let slow_catalog = crate::platform::work_queue::late::delay(2);
        let source = owner.to_owned();
        let stop = Arc::new(Stop::default());
        let stopped = stop.clone();
        std::thread::spawn(move || {
            let Some(path) = recording_file(source.clone()) else { return };
            let mut last = None;
            let mut failed = 0u32;
            let mut turn = 0;
            let mut soon = SOON_MS.iter();
            let stop = || {
                #[cfg(test)]
                stopped.asked.fetch_add(1, Relaxed);
                stopped.set.load(Relaxed)
            };
            loop {
                #[cfg(test)]
                if slow_catalog { crate::platform::work_queue::late::pause(); }
                let stamp = file_stamp::at(&path).map_err(|e| e.kind());
                let mut pause = 1000;
                if last != Some(stamp) {
                    let mut now = None;
                    let rows = match stamp {
                        Ok(_) => read_here(&path).and_then(|rows| {
                            now = Some(rows.iter().map(|r| (r.number, r.id.clone())).collect::<Vec<_>>());
                            let own = rows.is_empty() || source == path || made_from(&path, &source, &mut proof, &stop)?;
                            Ok(if own { rows } else { Vec::new() })
                        }),
                        Err(std::io::ErrorKind::NotFound) => Ok(Vec::new()),
                        Err(kind) => Err(Trouble::of(&kind.into())),
                    };
                    if stop() { break; }
                    // A failed read is tried again each second. The first one can be a save of
                    // another window, so tell the second.
                    last = rows.is_ok().then_some(stamp);
                    let again = if rows.is_err() { soon.next() } else { soon = [].iter(); None };
                    if let Some(ms) = again { pause = *ms; }
                    else { failed = if rows.is_ok() { 0 } else { failed.saturating_add(1) }; }
                    if again.is_none() && matches!(failed, 0 | 2) {
                        let real = tak_core::take_paths::live_address(&source).ok();
                        if tx.send(Update { turn, real, rows, proof }).is_err() { break; }
                        ctx.request_repaint();
                    }
                    // Another window can remove one, and the file can be lost before a save from
                    // memory. The rows are on the screen by now: this can read the whole file.
                    if let Some(now) = now.filter(|_| !stop()) {
                        if takm::actions::notice_removed(&path, &seen, &now).is_ok() { seen = now; }
                    }
                }
                #[cfg(test)]
                plan::waits(&path, pause);
                match asked.recv_timeout(Duration::from_millis(pause)) {
                    Ok(n) => {
                        turn = asked.try_iter().last().unwrap_or(n);
                        (last, failed, soon) = (None, 0, SOON_MS.iter());
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        Self { owner: owner.to_owned(), real: None, file_id, wake, turn: 0, updates, stop }
    }

    fn matches(&self, view: &View) -> bool {
        self.file_id == view.file_id && view.path().is_some_and(|p| p == self.owner || Some(p) == self.real.as_deref())
    }
}

impl Catalog {
    /// This window wrote the file: read again now. The old rows stay until the new ones are here, and a
    /// read that began before no longer counts.
    pub(in crate::app) fn refresh(&mut self) {
        let Some(w) = &mut self.worker else { return };
        w.turn += 1;
        let _ = w.wake.send(w.turn);
    }

    fn known(&self, path: &Path) -> Option<&Known> { self.known.iter().find(|k| k.path == path) }

    fn keep(&mut self, path: PathBuf, rows: Arc<Rows>, proof: Option<Proof>) {
        if let Some(at) = self.known.iter().position(|k| k.path == path) { drop_later(self.known.remove(at)); }
        self.known.push_back(Known { path, rows, proof });
        if self.known.len() > KEPT { drop_later(self.known.pop_front()); }
    }

    /// A row that is in the file again, until the next read.
    pub(super) fn came_back(&mut self, path: &Path, row: &RecordingInfo) {
        let Some(known) = self.known.iter_mut().find(|k| k.path == path) else { return };
        let Ok(rows) = known.rows.as_ref() else { return };
        if rows.iter().any(|r| r.id == row.id) { return; }
        let mut rows = rows.clone();
        rows.push(row.clone());
        rows.sort_by_key(|r| std::cmp::Reverse(r.number));
        known.rows = Arc::new(Ok(rows));
    }

    fn poll(&mut self, view: &View, ctx: &egui::Context) {
        if !layout::live_view::ready(view) || view.remote.is_some() {
            drop_later(self.worker.take());
            return;
        }
        if !self.worker.as_ref().is_some_and(|w| w.matches(view)) {
            drop_later(self.worker.take());
            self.worker = view.path().map(|path| {
                let known = self.known(path);
                let seen = known.and_then(|k| k.rows.as_ref().as_ref().ok()).into_iter().flatten().map(|r| (r.number, r.id.clone())).collect();
                Worker::start(path, view.file_id, known.and_then(|k| k.proof), seen, ctx.clone())
            });
        }
        #[cfg(test)]
        if crate::platform::work_queue::late::seed() == 6 { return; }
        let Some(w) = &mut self.worker else { return };
        let Some(new) = std::iter::from_fn(|| w.updates.try_recv().ok()).find(|new| new.turn == w.turn) else { return };
        // The status bar of this frame is drawn already.
        ctx.request_repaint();
        let rows = Arc::new(new.rows);
        w.real = new.real.filter(|p| *p != w.owner);
        let names = [Some(w.owner.clone()), w.real.clone()];
        for path in names.into_iter().flatten() { self.keep(path, rows.clone(), new.proof); }
    }
}

impl TakViewerApp {
    pub(in crate::app) fn poll_recordings(&mut self, ctx: &egui::Context) {
        // The replay draws what was recorded.
        if self.action_log.recordings.replay.is_some() { return; }
        let view = &self.views[self.active];
        self.action_log.recordings.catalog.poll(view, ctx);
        self.settle_saved(ctx);
    }

    /// Hold back what a stop changes in the bar until the row is read. Not while another file is
    /// shown, and not for long when the file cannot be read.
    fn settle_saved(&mut self, ctx: &egui::Context) {
        const LONGEST_S: f64 = 2.;
        let recordings = &self.action_log.recordings;
        let (Some(id), Some(saved)) = (&recordings.settling, &recordings.saved) else { return };
        let here = self.view().path().is_some_and(|p| recordings.matches(&saved.path, p));
        let read = self.active_recordings().is_some_and(|rows| rows.iter().any(|r| r.id == *id && r.complete));
        let left = saved.at + LONGEST_S - ctx.input(|i| i.time);
        if here && !read && left > 0. {
            ctx.request_repaint_after(Duration::from_secs_f64(left + 0.05));
        } else {
            self.action_log.recordings.settling = None;
            ctx.request_repaint();
        }
    }

    /// None until the first read of this file.
    pub(super) fn active_rows(&self) -> Option<Result<&[RecordingInfo], Trouble>> {
        let view = self.view();
        if view.remote.is_some() || !layout::live_view::ready(view) { return None; }
        let known = self.action_log.recordings.catalog.known(view.path()?)?;
        Some(known.rows.as_ref().as_ref().map(Vec::as_slice).map_err(|e| *e))
    }

    pub(in crate::app) fn active_recordings(&self) -> Option<&[RecordingInfo]> { self.active_rows()?.ok() }
}

#[cfg(not(test))]
use read as read_here;
#[cfg(test)]
use plan::read as read_here;

/// Tests say how the next reads of a file go.
#[cfg(test)]
pub(super) mod plan {
    use super::*;
    use std::sync::Mutex;

    pub(in crate::app::history::watch) enum Step {
        /// The read is done. Its answer waits for this.
        Hold(Receiver<()>),
        Fail,
    }
    #[derive(Default)]
    struct Plan { path: PathBuf, steps: VecDeque<Step>, log: Vec<String> }
    static PLANS: Mutex<Vec<Plan>> = Mutex::new(Vec::new());

    fn with<T>(path: &Path, f: impl FnOnce(&mut Plan) -> T) -> Option<T> {
        PLANS.lock().unwrap().iter_mut().find(|p| p.path == path).map(f)
    }
    pub(in crate::app::history::watch) fn set(path: &Path, steps: impl IntoIterator<Item = Step>) {
        PLANS.lock().unwrap().push(Plan { path: path.to_owned(), steps: steps.into_iter().collect(), ..Default::default() });
    }
    /// What the worker did since `set`.
    pub(in crate::app::history::watch) fn log(path: &Path) -> Vec<String> { with(path, |p| p.log.clone()).unwrap() }
    pub(super) fn waits(path: &Path, ms: u64) { with(path, |p| p.log.push(format!("wait {ms}"))); }

    pub(super) fn read(path: &Path) -> Rows {
        let step = with(path, |p| p.steps.pop_front()).flatten();
        if matches!(step, Some(Step::Fail)) { with(path, |p| p.log.push("failed".into())); return Err(Trouble::Unreadable); }
        let rows = super::read(path);
        with(path, |p| p.log.push(format!("read {}", rows.as_ref().map_or(0, Vec::len))));
        if let Some(Step::Hold(go)) = step { let _ = go.recv(); }
        rows
    }
}

/// Paging on through large TAK files leaves no work behind.
#[test]
fn leaving_a_file_stops_its_check() {
    let dir = tak_core::test_support::TempDir::new("catalog_stop");
    let mut raw = tak_core::sample_tak::sample_tak_for_label_walk();
    raw.resize(400 << 20, 3);
    let (tak, takm) = (dir.join("walk.tak"), dir.join("walk.takm"));
    std::fs::write(&tak, &raw).unwrap();
    takm::write(&mut std::fs::File::create(&takm).unwrap(), &raw, "walk.tak", "").unwrap();
    drop(raw);
    takm::actions::Recording::open(&takm).unwrap().finish(0, 5, b"{}\n").unwrap();
    let worker = Worker::start(&tak, 1, None, Vec::new(), egui::Context::default());
    let stop = worker.stop.clone();
    let begun = std::time::Instant::now();
    while stop.asked.load(Relaxed) < 3 { assert!(begun.elapsed().as_secs() < 60); std::thread::yield_now(); }
    drop(worker);
    // The thread ends and lets go of its half.
    while Arc::strong_count(&stop) > 1 { assert!(begun.elapsed().as_secs() < 60); std::thread::yield_now(); }
    let asked = stop.asked.load(Relaxed);
    assert!(asked < 100, "{asked} of about 200 blocks");
}
