//! Recordings of the open files. One worker for the loaded view, dropped when its file changes. Rows
//! already read stay with their path, so a view change shows them at once.
use super::*;
use std::collections::VecDeque;
use std::sync::mpsc::{sync_channel, Sender, RecvTimeoutError};
use std::sync::Arc;
use tak_core::{file_stamp, takm};

/// Files whose rows stay in memory.
const KEPT: usize = 32;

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

/// The same check as before a recording. It reads the whole TAK, so only a TAKM with recordings asks.
fn made_from(takm: &Path, source: &Path, proof: &mut Option<Proof>) -> Result<bool, Trouble> {
    let key = || Ok::<_, std::io::Error>((file_stamp::at(source)?, file_stamp::number(&std::fs::File::open(takm)?)?));
    let (tak, number) = key().map_err(|e| Trouble::of(&e))?;
    if let Some((_, _, fits)) = proof.filter(|p| (p.0, p.1) == (tak, number)) { return Ok(fits); }
    let fits = takm::matches_source(takm, source).map_err(|_| Trouble::Unreadable)?;
    *proof = Some((tak, number, fits));
    Ok(fits)
}

struct Update { real: Option<PathBuf>, rows: Rows, proof: Option<Proof> }

struct Known { path: PathBuf, rows: Arc<Rows>, proof: Option<Proof> }

#[derive(Default)]
pub(in crate::app) struct Catalog { worker: Option<Worker>, known: VecDeque<Known> }

struct Worker {
    owner: PathBuf,
    /// The same file as a save names it.
    real: Option<PathBuf>,
    file_id: usize,
    wake: Sender<()>,
    updates: Receiver<Update>,
}

impl Worker {
    fn start(owner: &Path, file_id: usize, mut proof: Option<Proof>, ctx: egui::Context) -> Self {
        let (wake, asked) = channel();
        let (tx, updates) = sync_channel(1);
        let source = owner.to_owned();
        std::thread::spawn(move || {
            let Some(path) = recording_file(source.clone()) else { return };
            let mut last = None;
            let mut failed = 0u32;
            loop {
                let stamp = file_stamp::at(&path).map_err(|e| e.kind());
                if last != Some(stamp) {
                    let rows = match stamp {
                        Ok(_) => read(&path).and_then(|rows| {
                            let own = rows.is_empty() || source == path || made_from(&path, &source, &mut proof)?;
                            Ok(if own { rows } else { Vec::new() })
                        }),
                        Err(std::io::ErrorKind::NotFound) => Ok(Vec::new()),
                        Err(kind) => Err(Trouble::of(&kind.into())),
                    };
                    // A failed read is tried again each second. The first one can be a save of
                    // another window, so tell the second.
                    last = rows.is_ok().then_some(stamp);
                    failed = if rows.is_ok() { 0 } else { failed.saturating_add(1) };
                    if matches!(failed, 0 | 2) {
                        let real = std::fs::canonicalize(&source).ok();
                        if tx.send(Update { real, rows, proof }).is_err() { break; }
                        ctx.request_repaint();
                    }
                }
                match asked.recv_timeout(std::time::Duration::from_secs(1)) {
                    Ok(()) => last = None,
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        });
        Self { owner: owner.to_owned(), real: None, file_id, wake, updates }
    }

    fn matches(&self, view: &View) -> bool {
        self.file_id == view.file_id && view.path().is_some_and(|p| p == self.owner || Some(p) == self.real.as_deref())
    }
}

impl Catalog {
    /// Read again now. The old rows stay until the new ones are here.
    pub(in crate::app) fn refresh(&self) { if let Some(w) = &self.worker { let _ = w.wake.send(()); } }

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
            self.worker = view.path().map(|path|
                Worker::start(path, view.file_id, self.known(path).and_then(|k| k.proof), ctx.clone()));
        }
        let Some(w) = &mut self.worker else { return };
        let Ok(new) = w.updates.try_recv() else { return };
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
