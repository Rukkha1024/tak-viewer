//! Recordings that leave their file and come back. The list shows at once what the person wants, a
//! worker writes the file again. Jobs run one after the other. The Undo step holds what was taken
//! out until the step itself goes.
use super::*;
use crate::app::history::action_log::Request;
use crate::app::history::undo::Part;
use crate::model::action_source::ActionSource;
use crate::storage::take_progress::{Pick, Target};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use tak_core::edit::rescue::Rescue;
use tak_core::edit::save::{remove_recordings, restore_recordings, Refused, Removed, Swapped};
use tak_core::takm::CommentWriteStamp;
use tak_core::takm::actions::{self, Use};
use tak_core::tak::fast_read::AnalogJob;

pub(in crate::app) const BUSY: &str = "녹화 목록을 저장 중이에요. 저장이 끝난 뒤 다시 해 주세요.";
const LATER: &str = "진행 중인 작업이 끝난 뒤 다시 해 주세요.";
/// Longest wait for other work on the file (seconds).
const WAIT: f64 = 20.;

/// One deleted recording.
pub(in crate::app) struct Deletion {
    row: RecordingInfo,
    /// What the person wants. The file follows.
    gone: AtomicBool,
    /// The last Undo or Redo was refused and the person knows why. The keys go on to other steps, the
    /// row keeps its `Undo`.
    refused: AtomicBool,
    removed: Mutex<Option<Removed>>,
}

impl Deletion {
    pub(in crate::app) fn number(&self) -> usize { self.row.number }
    pub(in crate::app) fn passed_over(&self) -> bool { self.refused.load(Relaxed) }
    pub(in crate::app) fn try_again(&self) { self.refused.store(false, Relaxed); }
    pub(in crate::app) fn name(&self) -> String { format!("Recording {}", self.row.number) }
}

type Answer = Result<(Swapped, Result<Option<AnalogJob>, String>, Option<Arc<Rescue>>), Refused>;

pub(in crate::app) struct Task {
    /// The TAKM with the recording, and its address on the disk. Both follow a Save As that was
    /// running at the click, so the job changes the file that the window shows then.
    file: PathBuf,
    real: PathBuf,
    deletion: Arc<Deletion>,
    restore: bool,
    /// None: the click on ×. Else Undo (false) or Redo.
    replay: Option<bool>,
    request: Request,
    /// Redo steps from before the click and the number of steps then, for a refusal.
    before: Option<(Vec<Vec<Part>>, u64)>,
    since: f64,
    run: Option<Receiver<Answer>>,
    done: Option<Answer>,
    /// Comments that reached the file meanwhile.
    comments: Vec<CommentWriteStamp>,
}

/// The TAKM whose recordings this view lists: its own file, or the one beside a TAK or C3D. First as
/// the view names it, then its address on the disk.
fn recordings_of(view: &View) -> Option<(PathBuf, PathBuf)> {
    let path = view.shared_target()?;
    let real = view.bound_identity(&path).and_then(recording_file);
    let file = recording_file(path)?;
    Some((file.clone(), real.unwrap_or(file)))
}

pub(in crate::app) fn shows_recordings(view: &View, file: &Path, real: &Path) -> bool {
    recordings_of(view).is_some_and(|(f, r)| f == file || r == real)
}

/// Which recordings are being made or watched. Asked on a worker, only for the open list.
#[derive(Default)]
pub(in crate::app) struct Held {
    path: PathBuf,
    rows: Vec<(String, Use)>,
    asked: Option<(f64, Option<Receiver<Vec<(String, Use)>>>)>,
}

impl Recordings {
    /// The size and time after a Comment, for the view that takes the new file over later.
    pub(in crate::app) fn comment_written(&mut self, change: &CommentWriteStamp) {
        for task in &mut self.deleting { if task.run.is_some() { task.comments.push(change.clone()); } }
    }

    /// Save As: the window shows `new` in place of `old`. No job runs during a save.
    pub(in crate::app) fn saved_as(&mut self, old: &Path, new: &Path) {
        for task in &mut self.deleting {
            if task.run.is_none() && (task.file == old || task.real == old) { (task.file, task.real) = (new.to_owned(), new.to_owned()); }
        }
    }
}

impl TakViewerApp {
    pub(in crate::app) fn recording_job(&self) -> bool { !self.action_log.recordings.deleting.is_empty() }

    pub(in crate::app) fn recording_replaying(&self) -> bool {
        self.action_log.recordings.deleting.iter().any(|task| task.replay.is_some())
    }

    pub(in crate::app) fn recording_file_busy(&self, path: &Path) -> bool { self.has_recording_task(path, |_| true) }

    /// A worker has the file now.
    pub(in crate::app) fn recording_job_runs(&self, path: &Path) -> bool { self.has_recording_task(path, |t| t.run.is_some()) }

    fn has_recording_task(&self, path: &Path, which: impl Fn(&Task) -> bool) -> bool {
        let mut jobs = self.action_log.recordings.deleting.iter().filter(|t| which(t)).peekable();
        jobs.peek().is_some() && { let real = self.bound_in_views(path); jobs.any(|t| t.file == path || t.real == path || Some(&t.real) == real.as_ref()) }
    }

    /// Recordings of the active file that the person deleted, or that come back right now.
    fn deletions(&self) -> impl Iterator<Item = &Arc<Deletion>> {
        self.history.undo.iter().chain(&self.history.redo).flatten().filter_map(self.deletion_here())
    }

    /// The deletion of a step that belongs to the active file.
    fn deletion_here<'a>(&self) -> impl Fn(&'a Part) -> Option<&'a Arc<Deletion>> {
        let shown = recordings_of(self.view());
        move |part| match (part, &shown) {
            (Part::Recording { file, real, deletion }, Some((f, r))) if file == f || real == r => Some(deletion),
            _ => None,
        }
    }

    pub(super) fn deleted_ids(&self) -> Vec<&str> { self.deletions().filter(|d| d.gone.load(Relaxed)).map(|d| d.row.id.as_str()).collect() }

    /// Rows with `Undo`, and rows that are on their way back into the file.
    pub(in crate::app) fn deleted_rows(&self) -> (Vec<&RecordingInfo>, Vec<&RecordingInfo>) {
        let coming = |d: &Arc<Deletion>| self.action_log.recordings.deleting.iter().any(|t| Arc::ptr_eq(&t.deletion, d));
        let (gone, back): (Vec<_>, Vec<_>) = self.deletions().partition(|d| d.gone.load(Relaxed));
        (gone.into_iter().map(|d| &d.row).collect(), back.into_iter().filter(|d| coming(d)).map(|d| &d.row).collect())
    }

    /// The click on ×. `id` is a row of the active file.
    pub(super) fn delete_recording(&mut self, ctx: &egui::Context, id: &str, source: ActionSource) {
        let now = ctx.input(|i| i.time);
        let row = self.active_recordings().and_then(|rows| rows.iter().find(|r| r.id == id)).cloned();
        let (Some(row), Some((file, real))) = (row, recordings_of(self.view())) else { return };
        if self.deleted_ids().contains(&id) { return; }
        let refused = if self.no_persist { Some("명령 실행은 파일을 바꾸지 않아요.") }
            else if self.dirty_prompt.is_some() || self.recording_replaying() { Some(LATER) } else { None };
        if let Some(why) = refused {
            self.takm_note = Some((refusal(false, why), now));
            return;
        }
        // What was changed just before is an older step.
        self.observe(true);
        let deletion = Arc::new(Deletion { row, gone: AtomicBool::new(true), refused: AtomicBool::new(false), removed: Mutex::new(None) });
        let redo = std::mem::take(&mut self.history.redo);
        let number = deletion.number();
        let request = self.with_source(source, |app| app.action_request("recordings", "Delete a recording", || serde_json::json!({"recordings": number})));
        // One click counts once in the log. The step follows from it.
        self.push_history_from(self.result_source(&request), vec![Part::Recording { file: file.clone(), real: real.clone(), deletion: deletion.clone() }]);
        let before = Some((redo, self.history.pushed));
        self.add_recording_task(ctx, file, real, deletion, request, None, before);
    }

    /// `Undo` in the row: this recording comes back, whatever was done since.
    pub(super) fn undelete_recording(&mut self, ctx: &egui::Context, number: usize, source: ActionSource) {
        let _ = self.request_restore(ctx, number, source);
    }

    pub(in crate::app) fn request_restore(&mut self, ctx: &egui::Context, number: usize, source: ActionSource) -> Result<(), String> {
        let here = self.deletion_here();
        let step = self.history.undo.iter().rev().find(|parts| matches!(parts.as_slice(),
            [part] if here(part).is_some_and(|d| d.number() == number && d.gone.load(Relaxed)))).cloned();
        drop(here);
        let Some([Part::Recording { file, real, deletion }]) = step.as_deref() else {
            return Err(format!("{number}번 녹화를 되살릴 수 없어요. 녹화를 삭제한 창에 기록이 남아 있어야 해요."));
        };
        if self.recording_replaying() {
            self.takm_note = Some((BUSY.into(), ctx.input(|i| i.time)));
            return Err(BUSY.into());
        }
        let (file, real, deletion) = (file.clone(), real.clone(), deletion.clone());
        self.with_source(source, |app| {
            app.log_row_undo(step.as_deref().unwrap_or_default());
            app.replay_recording(ctx, file, real, deletion, false);
        });
        Ok(())
    }

    /// Undo or Redo of the step. It stays on its side until the file is written.
    pub(in crate::app) fn replay_recording(&mut self, ctx: &egui::Context, file: PathBuf, real: PathBuf, deletion: Arc<Deletion>, redo: bool) {
        deletion.gone.store(redo, Relaxed);
        deletion.try_again();
        // The key or click is in the log already.
        let request = Request::detached(self.action_source());
        self.add_recording_task(ctx, file, real, deletion, request, Some(redo), None);
    }

    #[allow(clippy::too_many_arguments)]
    fn add_recording_task(&mut self, ctx: &egui::Context, file: PathBuf, real: PathBuf, deletion: Arc<Deletion>, request: Request, replay: Option<bool>,
        before: Option<(Vec<Vec<Part>>, u64)>) {
        let restore = replay == Some(false);
        let now = ctx.input(|i| i.time);
        self.takm_note = None;
        self.action_log.recordings.deleting.push_back(Task { file, real, deletion, restore, replay, request, before, since: now,
            run: None, done: None, comments: Vec::new() });
        self.poll_recording_jobs(ctx);
    }

    pub(in crate::app) fn poll_recording_jobs(&mut self, ctx: &egui::Context) {
        while let Some(task) = self.action_log.recordings.deleting.front() {
            if task.run.is_none() && task.done.is_none() && !self.start_recording_job(ctx) { return; }
            let Some(task) = self.action_log.recordings.deleting.front_mut() else { return };
            if let Some(run) = &task.run {
                match run.try_recv() {
                    Ok(answer) => { task.done = Some(answer); }
                    Err(TryRecvError::Empty) => return,
                    Err(TryRecvError::Disconnected) => { task.done = Some(Err(Refused::Other("저장 작업이 멈췄어요.".into()))); }
                }
                task.run = None;
            }
            if task.done.is_none() { return; }
            // Comments on their way tell first how they changed the file.
            let path = task.real.clone();
            if self.live_views().any(|v| v.comments.pending > 0 && self.shows_recordings_of(v, &path)) {
                ctx.request_repaint_after(std::time::Duration::from_millis(20));
                return;
            }
            let Some(task) = self.action_log.recordings.deleting.pop_front() else { return };
            self.finish_recording_job(ctx, task);
        }
    }

    fn shows_recordings_of(&self, view: &View, path: &Path) -> bool {
        view.path().is_some_and(|p| p == path || view.bound_identity(p).as_deref() == Some(path))
    }

    /// False: other work on the file comes first.
    fn start_recording_job(&mut self, ctx: &egui::Context) -> bool {
        let now = ctx.input(|i| i.time);
        let Some(task) = self.action_log.recordings.deleting.front() else { return false };
        let open = self.progress_open_file(&Target::Local(task.real.clone()));
        let busy = open.busy || self.progress_job.is_some() || self.progress_batch.is_some() || self.takm_job.is_some()
            || self.file_working() || self.reserved_save_paths().any(|p| p == task.real);
        let Some(task) = self.action_log.recordings.deleting.front_mut() else { return false };
        if busy && now - task.since < WAIT {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
            return false;
        }
        if busy {
            task.done = Some(Err(Refused::Other(LATER.into())));
            return true;
        }
        let (path, deletion, restore) = (task.real.clone(), task.deletion.clone(), task.restore);
        let started = work_queue::try_spawn("save-recordings", ctx, move || {
            let quiet = open.rescue.as_ref().map(|rescue| rescue.pause_fill());
            let mut removed = deletion.removed.lock().unwrap_or_else(|e| e.into_inner());
            let swap = if restore {
                let swap = restore_recordings(&path, removed.as_ref().ok_or(Refused::NoSuchRecording)?, open.stamp)?;
                *removed = None;
                swap
            } else {
                let now = remove_recordings(&path, std::slice::from_ref(&deletion.row.id), open.stamp, false)?;
                let swap = now.swap.clone();
                *removed = Some(now);
                swap
            };
            let emg = if open.emg {
                tak_core::tak::fast_read::deferred_job_after_save(&swap.saved.path)
                    .map_err(|_| "파일을 다시 열어 근전도와 다른 장치 자료를 읽어 주세요.".into())
            } else { Ok(None) };
            drop(quiet);
            let rescue = open.rescue.as_ref().and_then(|_| Rescue::read(&swap.saved.path, swap.saved.version.as_ref()?).ok()).map(Arc::new);
            Ok((swap, emg, rescue))
        });
        match started {
            Ok(run) => task.run = Some(run),
            Err(_) => task.done = Some(Err(Refused::Other("저장 작업을 시작할 수 없어요.".into()))),
        }
        true
    }

    fn finish_recording_job(&mut self, ctx: &egui::Context, mut task: Task) {
        let now = ctx.input(|i| i.time);
        let deletion = task.deletion.clone();
        let failed = match task.done.take() {
            Some(Ok((swap, emg, rescue))) => {
                self.adopt_recording_file(&task, swap, emg, rescue);
                None
            }
            // Another window was faster. The file is as wanted.
            Some(Err(Refused::AlreadyThere)) => None,
            Some(Err(why)) => Some(why),
            None => return,
        };
        self.action_log.recordings.catalog.refresh();
        let outcome = match (task.restore, failed.is_none()) {
            (false, true) => "Recording left the file",
            (true, true) => "Recording is back in the file",
            (false, false) => "Recording not deleted",
            (true, false) => "Recording not put back",
        };
        self.action_log.result(&task.request, "recordings", outcome, || serde_json::json!({"recordings": deletion.number()}));
        let Some(why) = failed else {
            if task.restore {
                let shown = self.view().path().filter(|_| self.deletions().any(|d| Arc::ptr_eq(d, &deletion))).map(Path::to_owned);
                self.action_log.recordings.catalog.came_back(&shown.unwrap_or(task.file.clone()), &deletion.row);
            }
            drop_later(task.before.take());
            match task.replay {
                Some(redo) => self.finish_recording_history(&deletion, redo, now),
                None => self.history.note = Some((format!("{} deleted · {}+Z", deletion.name(), command_key!()), now)),
            }
            return;
        };
        deletion.gone.store(task.restore, Relaxed);
        self.takm_note = Some((refusal(task.restore, &why.to_string()), now));
        let same = |t: &Task| Arc::ptr_eq(&t.deletion, &deletion);
        // A step that never can be done must not stand in the way of the older ones.
        let hopeless = matches!(why, Refused::NoSuchRecording | Refused::OtherTake);
        if task.replay.is_some() && !hopeless {
            deletion.refused.store(true, Relaxed);
            return;
        }
        self.action_log.recordings.deleting.retain(|t| !same(t));
        let is_it = |parts: &Vec<Part>| matches!(parts.as_slice(), [Part::Recording { deletion: d, .. }] if Arc::ptr_eq(d, &deletion));
        self.history.undo.retain(|parts| !is_it(parts));
        self.history.redo.retain(|parts| !is_it(parts));
        if let Some((redo, pushed)) = task.before {
            if self.history.pushed == pushed && self.history.redo.is_empty() { self.history.redo = redo; } else { drop_later(Some(redo)); }
        }
    }

    /// Every view of this file goes on with the new one, so the next save finds the file it knows.
    /// A file that others changed meanwhile stays unknown, as without the deletion.
    fn adopt_recording_file(&mut self, task: &Task, swap: Swapped, emg: Result<Option<AnalogJob>, String>, rescue: Option<Arc<Rescue>>) {
        let path = swap.saved.path.clone();
        // Also a view that was closed meanwhile and can be opened again.
        let mut open = None;
        view_walk::visit_every(&mut self.views, &mut self.layout_tabs, |view| {
            let stamp = view.source_stamp.as_ref().and_then(|s| s.lock().ok()?.clone()).filter(|s| s.0 == path);
            if let Some((stamp, state)) = stamp.zip(view.take_progress()) { open.get_or_insert((state, (stamp.1, stamp.2))); }
        });
        let Some((state, _)) = open.filter(|(_, stamp)| swap.known || *stamp == swap.before) else {
            drop_later(rescue);
            return;
        };
        let mut stamp = (path.clone(), swap.saved.stamp.0, swap.saved.stamp.1);
        let pick = Pick { target: Target::Local(path.clone()), before: state, after: state, stamp: None };
        self.apply_local_progress(swap.saved, &pick, emg, rescue);
        for change in &task.comments { if change.before == stamp { stamp = change.after.clone(); } }
        view_walk::visit_every(&mut self.views, &mut self.layout_tabs, |view| {
            let known = view.source_stamp.as_ref().and_then(|s| s.lock().ok()?.clone());
            if known.is_some_and(|k| k.0 == path) { view.set_progress_stamp(stamp.0.clone(), (stamp.1, stamp.2)); }
        });
    }

    /// Rows of the active file that must stay for now.
    pub(super) fn recordings_in_use(&self) -> Vec<(String, Use)> {
        self.action_log.running_ids().into_iter().chain(self.action_log.recordings.settling.clone()).map(|id| (id, Use::Making)).chain(self.action_log.recordings.held.rows.iter().cloned()).collect()
    }

    /// Ask once a second while the list is open.
    pub(super) fn poll_recordings_in_use(&mut self, ctx: &egui::Context) {
        const EVERY: f64 = 1.;
        let now = ctx.input(|i| i.time);
        let Some(path) = self.recordings_path() else { return };
        let held = &mut self.action_log.recordings.held;
        if held.path != path { *held = Held { path: path.clone(), ..Default::default() }; }
        if let Some((_, answer)) = &mut held.asked {
            match answer.as_ref().map(|rx| rx.try_recv()) {
                Some(Ok(rows)) => { held.rows = rows; *answer = None; }
                Some(Err(TryRecvError::Disconnected)) => *answer = None,
                _ => {}
            }
        }
        let due = held.asked.as_ref().is_none_or(|(at, answer)| answer.is_none() && now - at >= EVERY);
        if let Some(rows) = self.active_recordings().filter(|_| due) {
            let ask: Vec<_> = rows.iter().map(|r| (r.id.clone(), r.start_ms.saturating_add(r.elapsed_ms), r.complete)).collect();
            let rx = work_queue::spawn(ctx, move || ask.into_iter()
                .filter_map(|(id, last, complete)| actions::blocked(&path, &id, last, complete).map(|what| (id, what))).collect());
            self.action_log.recordings.held.asked = Some((now, Some(rx)));
        }
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(EVERY));
    }
}

fn refusal(restore: bool, why: &str) -> String {
    format!("⚠ {} {why}", if restore { "녹화를 되돌릴 수 없어요." } else { "녹화를 지울 수 없어요." })
}
