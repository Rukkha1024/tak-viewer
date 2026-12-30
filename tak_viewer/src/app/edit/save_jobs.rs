//! Save and Save As: destination checks, worker thread and rebinding the saved file.
use super::*;
use tak_core::edit::rescue::SourceState;
use tak_core::edit::save::{self, Records};

#[cfg(test)]
mod live_tests;
mod comment_conflict;
use crate::app::history::action_log::Request;
#[cfg(test)]
use tak_core::test_support::{reach_save_point, SavePoint};

type CheckedC3d = (PathBuf, Result<tak_core::c3d::SaveChoice, tak_core::tak::TakError>);

fn pick_c3d(ctx: &egui::Context, choose: impl FnOnce() -> Option<PathBuf> + Send + 'static)
    -> mpsc::Receiver<Option<CheckedC3d>> {
    let (tx, rx) = mpsc::channel();
    let wake = ctx.clone();
    std::thread::spawn(move || {
        let selected = choose().map(|path| {
            let check = tak_core::c3d::SaveChoice::capture(&path);
            (path, check)
        });
        let _ = tx.send(selected);
        wake.request_repaint();
    });
    rx
}

pub(super) enum C3dChoice {
    Dialog(mpsc::Receiver<Option<CheckedC3d>>, Option<Box<SaveIntent>>),
    Confirmed(Result<tak_core::c3d::SaveChoice, tak_core::tak::TakError>),
}

pub(super) struct SaveIntent {
    pub(super) snapshot: DocumentSnapshot,
    pub(super) target_check: Option<mpsc::Receiver<Result<save::DestinationCheck, EditError>>>,
    pub(super) request: Request,
    pub(super) destination: Option<PathBuf>,
    pub(super) choice: Option<C3dChoice>,
    pub(super) close_after: bool,
}
impl SaveIntent {
    fn new(request: Request, snapshot: DocumentSnapshot, destination: Option<PathBuf>, close_after: bool) -> Self {
        let target_check = destination.as_ref().filter(|path| tak_core::takm::is_takm_path(path)).map(|path| {
            let path = path.clone();
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let _ = tx.send(save::DestinationCheck::capture(&path));
            });
            rx
        });
        Self { request, snapshot, destination, choice: None, close_after, target_check }
    }

    pub(super) fn explicit(&self) -> bool {
        self.destination.is_some() || self.choice.is_some()
    }

    pub(super) fn log_discard(&self, log: &history::action_log::ActionLog) {
        let mut intent = self;
        loop {
            log_discarded(log, &intent.request);
            let Some(C3dChoice::Dialog(_, Some(prior))) = &intent.choice else { break };
            intent = prior;
        }
    }
}

// A running write can still finish. This records only that the window stopped waiting.
fn log_discarded(log: &history::action_log::ActionLog, request: &Request) {
    log.result(request, "save_discarded", "Stopped waiting for marker save", || serde_json::Value::Null);
}
pub(super) struct Saved {
    pub(super) destination: PathBuf,
    pub(super) version: Option<FileVersion>,
    pub(super) fixed_len: u64,
    pub(super) snapshot: DocumentSnapshot,
    pub(super) view: tak_core::view_data::ViewData,
    pub(super) comments: views::CommentsLoad,
    pub(super) source_stamp: (PathBuf, u64, Option<SystemTime>),
    /// Prepared on the save worker against the rewritten stream table; no EMG samples read.
    pub(super) deferred_emg: Result<Option<tak_core::tak::fast_read::AnalogJob>, String>,
    pub(super) rescue: Option<Arc<Rescue>>,
    /// The file on disk had a newer Progress, which the saved file took over.
    pub(super) progress: Option<crate::storage::take_progress::State>,
}
pub(super) enum SaveFailure {
    ChoosePath(DocumentSnapshot),
    Other(String),
}
pub(super) enum SaveJob {
    Waiting(SaveIntent),
    Running {
        request: Request,
        document: DocumentId,
        close_after: bool,
        rx: mpsc::Receiver<SaveMessage>,
        reserved: Option<PathBuf>,
        cancelled: Arc<std::sync::atomic::AtomicBool>,
    },
}
impl SaveJob {
    pub(super) fn log_discard(&self, log: &history::action_log::ActionLog) {
        match self {
            Self::Waiting(intent) => intent.log_discard(log),
            Self::Running { request, .. } => log_discarded(log, request),
        }
    }
}

pub(super) enum SaveMessage {
    Reserve(PathBuf, mpsc::Sender<bool>),
    LiveFailure,
    Done(Result<Saved, SaveFailure>),
}

impl TakViewerApp {
    pub(in crate::app) fn live_save_conflicts(&self, slot: usize) -> Vec<PathBuf> {
        let others = std::cell::RefCell::new(Vec::new());
        let collect = |p: &Path| { others.borrow_mut().push(p.to_owned()); false };
        self.any_other_destination(slot, collect);
        others.borrow_mut().extend(self.reserved_save_paths().map(Path::to_owned));
        others.into_inner()
    }

    pub(in crate::app) fn same_local_path(a: &Path, b: &Path) -> bool {
        tak_core::take_paths::same_target(a, b)
    }

    /// SaveMessage::Reserve already carries the worker's canonical destination.
    pub(in crate::app) fn reserved_save_paths(&self) -> impl Iterator<Item = &Path> {
        let hidden = self.layout_tabs.tabs().iter().filter_map(|tab| tab.layout.as_ref()).flat_map(|runtime| runtime.marker_ui.iter());
        self.marker_ui.iter().chain(hidden).chain(self.overlay_marker_ui.values()).filter_map(|ui| match &ui.save {
            Some(SaveJob::Running { reserved, .. }) => reserved.as_deref(),
            _ => None,
        })
    }

    pub(in crate::app) fn save_destination_reserved(&self, path: &Path) -> bool {
        if let Some(id) = self.checked_identity(path) {
            return self.reserved_save_paths().any(|dest| dest == id);
        }
        self.reserved_save_paths().any(|dest| Self::same_local_path(path, dest))
    }

    #[cfg(test)]
    pub(super) fn save_destination_open_elsewhere(&self, slot: usize, path: &Path) -> bool {
        self.any_other_destination(slot, |p| Self::same_local_path(p, path))
    }

    fn any_other_destination(&self, slot: usize, matches: impl Fn(&Path) -> bool) -> bool {
        let source = &self.views[slot];
        let overlay_has_path = |view: &View| {
            view.overlay_owners().any(|owner| !source.shares_document(owner)
                && owner.shared_target().is_some_and(|p| matches(&p)))
                || view.overlay_loads.iter().flatten().any(|load| matches(&load.path))
        };
        self.open_views().into_iter().any(|k| {
            let view = &self.views[k];
            (k != slot && !source.shares_document(view) && view.target().is_some_and(&matches))
                || overlay_has_path(view)
        }) || self.layout_tabs.tabs().iter().filter_map(|tab| tab.layout.as_ref()).flat_map(|runtime| runtime.views.iter()).any(|view| {
            (!source.shares_document(view) && view.shared_target().is_some_and(|p| matches(&p)))
                || overlay_has_path(view)
        })
    }

    pub(in crate::app) fn marker_saving(&self, slot: usize) -> bool {
        if self.remote_saving(slot) { return true; }
        if self.views.get(slot).and_then(View::document_id).and_then(|id| self.overlay_marker_ui.get(&id)).is_some_and(MarkerUi::has_save) { return true; }
        self.marker_ui.iter().enumerate().any(|(index, ui)| ui.has_save()
            && (index == slot || self.views.get(slot).is_some_and(|view| view.shares_document(&self.views[index]))))
            || self.views.get(slot).and_then(View::document_id)
                .is_some_and(|document| self.hidden_document_work(document, hidden_work::DocumentWork::Save))
    }

    pub(in crate::app) fn marker_job_running(&self, slot: usize) -> bool {
        if self.views.get(slot).and_then(View::document_id).and_then(|id| self.overlay_marker_ui.get(&id)).is_some_and(MarkerUi::has_marker_job) { return true; }
        self.marker_ui.iter().enumerate().any(|(index, ui)| ui.has_marker_job()
            && (index == slot || self.views.get(slot).is_some_and(|view| view.shares_document(&self.views[index]))))
            || self.views.get(slot).and_then(View::document_id)
                .is_some_and(|document| self.hidden_document_work(document, hidden_work::DocumentWork::Marker))
    }

    /// A save uses one canonical analog generation. Wait for workers owned by any alias,
    /// including hidden primaries and overlay owners, before capturing its view snapshot.
    pub(super) fn document_analog_work_pending(&self, slot: usize) -> bool {
        let Some(document) = self.views.get(slot).and_then(View::document_id) else { return false };
        // Hidden followers may retain an old analog_pending flag until activation. Only the
        // owner has live work, so old display snapshots cannot keep a save waiting forever.
        let pending = |view: &View| view.document_id() == Some(document) && view.analog_work_pending();
        let owns = |view: &View| pending(view) || view.overlay_owners().any(&pending);
        self.views.iter().any(&owns) || self.hidden_document_work(document, hidden_work::DocumentWork::Analog)
    }

    /// Every view of the saved document drops its old EMG reader, and `slot`, which saved, gets the
    /// new one. No new reader: all of them show the reason, which is returned for the status bar.
    pub(super) fn install_saved_deferred_emg(&mut self, slot: usize, document: DocumentId,
                                  refreshed: Result<Option<tak_core::tak::fast_read::AnalogJob>, String>) -> Option<String> {
        let (job, failure) = match refreshed { Ok(job) => (job, None), Err(reason) => (None, Some(reason)) };
        view_walk::visit_every(&mut self.views, &mut self.layout_tabs, |view| {
            if view.document_id() == Some(document) { view.refresh_emg(None, failure.as_deref()); }
        });
        if let Some(job) = job { self.views[slot].install_deferred_emg_reader(job); }
        failure
    }

    /// After an edit: read once what only the source holds (device samples, a TAK's hashes), so
    /// that a source changed later cannot trap the edits. Nothing is read before the first edit.
    pub(super) fn keep_rest_of_source(&self, document: DocumentId) {
        #[cfg(test)]
        if self.keep_source_paused { return; }
        if self.no_persist { return; }
        let Some(rescue) = self.marker_sessions.get(&document).and_then(|s| s.rescue.clone()) else { return };
        if rescue.start_fill() {
            let _ = std::thread::Builder::new().name("keep-source".into()).spawn(move || { let _ = rescue.fill(); });
        }
    }

    fn choose_marker_save_path(&self, ctx: &egui::Context, slot: usize, request: Request, snapshot: DocumentSnapshot,
                               close_after: bool) -> Option<SaveIntent> {
        let path = self.views[slot].path()?;
        #[cfg(test)]
        if let Some(chosen) = ctx.data_mut(|d|d.remove_temp::<PathBuf>(egui::Id::new("test_save_as_choice"))) {
            return Some(SaveIntent::new(request, snapshot, Some(chosen), close_after));
        }
        if tak_core::c3d::command::is_c3d(path) {
            let name = path.file_name()?.to_string_lossy().into_owned();
            let rx = pick_c3d(ctx, move || rfd::FileDialog::new().set_title("Save As")
                .set_file_name(name).add_filter("C3D", &["c3d"]).save_file());
            let mut intent = SaveIntent::new(request, snapshot, None, close_after);
            intent.choice = Some(C3dChoice::Dialog(rx, None));
            return Some(intent);
        }
        let name = path
            .file_stem()
            .map(|s| format!("{}.takm", s.to_string_lossy()))
            .unwrap_or_else(|| "edited.takm".into());
        let chosen = rfd::FileDialog::new()
            .set_title("Save As")
            .set_file_name(&name)
            .add_filter("TAKM", &["takm"])
            .save_file()?;
        Some(SaveIntent::new(request, snapshot, Some(chosen), close_after))
    }

    pub(in crate::app) fn save_markers(
        &mut self,
        ctx: &egui::Context,
        slot: usize,
        save_as: bool,
        close_after: bool,
    ) {
        self.request_marker_save(ctx, slot, save_as.then_some(Self::choose_marker_save_path), close_after, false);
    }

    /// `choose` asks for the new name (Save As), only once a save can start.
    #[cfg(test)]
    pub(in crate::app) fn save_markers_to(
        &mut self,
        ctx: &egui::Context,
        slot: usize,
        choose: Option<impl FnOnce(&Self, usize) -> Option<PathBuf>>,
        close_after: bool,
    ) {
        // Simulate a completed dialog. The fixture may change the chosen
        // file immediately after this call, before the very first poll.
        self.request_marker_save(ctx, slot, choose.map(|pick| move |app: &Self, _: &egui::Context, slot, request, snapshot, close| {
            let path = pick(app, slot)?;
            let choice = tak_core::c3d::command::is_c3d(&path)
                .then(|| C3dChoice::Confirmed(tak_core::c3d::SaveChoice::capture(&path)));
            let mut intent = SaveIntent::new(request, snapshot, Some(path), close);
            intent.choice = choice;
            Some(intent)
        }), close_after, false);
    }

    pub(in crate::app) fn queue_marker_save(
        &mut self, ctx: &egui::Context, slot: usize,
        choose: Option<impl FnOnce(&Self, usize) -> Option<PathBuf>>,
        close_after: bool, live: bool,
    ) {
        self.request_marker_save(ctx, slot, choose.map(|pick| move |app: &Self, _: &egui::Context, slot, request, snapshot, close_after| {
            let destination = Some(pick(app, slot)?);
            Some(SaveIntent { request, snapshot, destination, choice: None, close_after, target_check: None })
        }), close_after, live);
    }

    fn request_marker_save(
        &mut self, ctx: &egui::Context, slot: usize,
        choose: Option<impl FnOnce(&Self, &egui::Context, usize, Request, DocumentSnapshot, bool) -> Option<SaveIntent>>,
        close_after: bool, live: bool,
    ) {
        let save_as = choose.is_some();
        if !self.overlay_owner_scope {
            if let Some((host, index)) = self.overlay_prompt().filter(|(host, _)| *host == slot) {
                self.with_overlay_owner_at(ctx, host, index, |app| app.request_marker_save(ctx, slot, choose, close_after, live));
                return;
            }
        }
        let request = self.action_request("save", if save_as { "Save As" } else { "Save" },
            || serde_json::json!({"view": slot + 1, "close_after": close_after}));
        self.views[slot].sync_shared();
        if self.marker_ui[slot].file_id != self.views[slot].file_id
            && self.views[slot].data.as_ref().is_some_and(|data| data.c3d.is_some()) {
            self.refresh_marker_ui(slot);
        }
        let view = &self.views[slot];
        if view.remote.is_some() {
            self.with_result(&request, |app| app.save_remote(ctx, slot, close_after));
            return;
        }
        let running = self.marker_saving(slot);
        if self.no_persist
            || view.path().is_some_and(|path| self.progress_writing(path))
            || view.data.is_none()
            || view.waiting_shared_path().is_some()
            || (self.marker_job_running(slot) && view.edit_refresh.is_none())
            || (running && live)
            || self.comment_edit.is_some()
            || self.hold.is_some()
        {
            self.takm_note = Some((
                "지금은 저장할 수 없어요. 진행 중인 작업을 마쳐 주세요.".into(),
                ctx.input(|i| i.time),
            ));
            self.save_failed(&request, slot);
            return;
        }
        if let Some(reason) = self.save_comment_conflict(slot, save_as) {
            self.takm_note = Some((reason, ctx.input(|i| i.time)));
            self.save_failed(&request, slot);
            return;
        }
        let Some(session) = &view.edit_document else {
            self.save_failed(&request, slot);
            return;
        };
        let Some(snapshot) = session.lock().ok().map(|doc| doc.snapshot())
            .filter(|s| s.is_loaded() || view.data.as_ref().is_some_and(|data| data.c3d.is_some())) else {
            self.takm_note = Some(("저장할 마커 편집이 없어요.".into(), ctx.input(|i| i.time)));
            self.save_failed(&request, slot);
            return;
        };
        let intent = if let Some(choose) = choose {
            let Some(intent) = choose(self, ctx, slot, request.clone(), snapshot, close_after) else {
                self.save_failed(&request, slot);
                return;
            };
            intent
        } else {
            SaveIntent::new(request.clone(), snapshot, None, close_after)
        };
        if running {
            if !self.queue_local_save(intent) {
                self.save_failed(&request, slot);
                self.takm_note = Some(("저장 중인 파일을 찾지 못했어요. 다시 저장해 주세요.".into(), ctx.input(|i| i.time)));
            }
            return;
        }
        self.ensure_comment_writer(ctx);
        self.marker_ui[slot].save = Some(SaveJob::Waiting(intent));
        self.marker_ui[slot].save_started = Some(Instant::now());
        if close_after {
            if let Some(prompt) = &mut self.dirty_prompt {
                prompt.saving = true;
                prompt.started = Instant::now();
            }
        }
        self.takm_note = Some(("Getting ready to save…".into(), ctx.input(|i| i.time)));
        ctx.request_repaint();
    }

    /// A save is over and its file stays open. The note says why, and the close question takes an answer again.
    fn end_marker_save(&mut self, ctx: &egui::Context, slot: usize, note: Option<String>) {
        self.marker_ui[slot].save_started = None;
        if let Some(next) = &self.marker_ui[slot].next_save { next.log_discard(&self.action_log); }
        drop_later(self.marker_ui[slot].next_save.take());
        if let Some(ticket) = self.marker_ui[slot].save_ticket.take() {
            ticket.finish(Err(note.clone().unwrap_or_else(|| "저장을 취소했어요.".into())));
        }
        if let Some(note) = note { self.takm_note = Some((note, ctx.input(|i| i.time))); }
        if let Some(prompt) = self.dirty_prompt.as_mut().filter(|prompt| prompt.slot == slot) { prompt.saving = false; }
    }

    fn save_failed(&self, request: &Request, slot: usize) {
        self.action_log.result(request, "save_failed", "Marker save failed",
            || serde_json::json!({"view":slot + 1}));
    }

    pub(in crate::app) fn poll_marker_saves(&mut self, ctx: &egui::Context) {
        #[cfg(test)]
        let _section = crate::platform::bench_timing::span("save_poll");
        for slot in self.open_views() {
            let Some(job) = self.marker_ui[slot].save.take() else {
                continue;
            };
            match job {
                SaveJob::Waiting(mut intent) => {
                    if let Some(C3dChoice::Dialog(rx, prior)) = &mut intent.choice {
                        match rx.try_recv() {
                            Ok(Some((path, check))) => {
                                if let Some(earlier) = prior.as_ref() { earlier.log_discard(&self.action_log); }
                                drop_later(prior.take());
                                intent.destination = Some(path);
                                intent.choice = Some(C3dChoice::Confirmed(check));
                            }
                            Err(mpsc::TryRecvError::Empty) => {
                                self.marker_ui[slot].save = Some(SaveJob::Waiting(intent));
                                continue;
                            }
                            result => {
                                if result.is_err() { self.save_failed(&intent.request, slot); }
                                else { log_discarded(&self.action_log, &intent.request); }
                                if let Some(earlier) = prior.take() {
                                    self.marker_ui[slot].save = Some(SaveJob::Waiting(*earlier));
                                    ctx.request_repaint();
                                    continue;
                                }
                                let note = result.is_err().then(|| "파일 이름 선택이 중단됐어요.".into());
                                if !self.continue_local_save(ctx, slot, false) {
                                    self.end_marker_save(ctx, slot, note);
                                }
                                continue;
                            }
                        }
                    }
                    if self.document_analog_work_pending(slot) {
                        self.marker_ui[slot].save = Some(SaveJob::Waiting(intent));
                        ctx.request_repaint_after(Duration::from_millis(10));
                        continue;
                    }
                    if self.comments.writer_start.is_some() || self.views[slot].comments.pending > 0 {
                        self.marker_ui[slot].save = Some(SaveJob::Waiting(intent));
                        continue;
                    }
                    if let Some(reason) = &self.comments.writer_start_error {
                        let note = format!("Save · {reason}");
                        self.save_failed(&intent.request, slot);
                        self.end_marker_save(ctx, slot, Some(note));
                        continue;
                    }
                    if let Some(reason) = self.save_comment_conflict(slot, intent.destination.is_some()) {
                        self.save_failed(&intent.request, slot);
                        // A Comment may fail while Ctrl+S is waiting. A queued
                        // explicit Save As can still carry that event to safety.
                        if let Some(ticket) = self.marker_ui[slot].save_ticket.take() {
                            ticket.finish(Err(reason.clone()));
                        }
                        if self.continue_local_save(ctx, slot, false) { continue; }
                        self.end_marker_save(ctx, slot, Some(reason));
                        continue;
                    }
                    if intent.destination.is_some() {
                        // Save As takes the failed Comments along, so they do not block it.
                        let tag = self.views[slot].file_id;
                        for (_, path, _) in self.comments.failed.iter().filter(|(id, _, _)| *id == tag) {
                            if let Some(writer) = &self.comments.writer { writer.retry(path.clone()); }
                        }
                    }
                    // Only a failed Comment of the files of this save holds it back.
                    let files = self.views[slot].path().map(Path::to_path_buf).into_iter().chain(intent.destination.clone()).collect();
                    let Some(barrier) = self
                        .comments.writer
                        .as_ref()
                        .and_then(|writer| writer.barrier_for(files).ok())
                    else {
                        self.save_failed(&intent.request, slot);
                        self.end_marker_save(ctx, slot, Some("Save · Comment 저장 대기 실패".into()));
                        continue;
                    };
                    let view = &self.views[slot];
                    let Some(data) = view.data.clone() else {
                        self.save_failed(&intent.request, slot);
                        self.end_marker_save(ctx, slot, Some("Save · 저장할 파일이 화면에 없어 저장하지 못했어요.".into()));
                        continue;
                    };
                    let snapshot = intent.snapshot;
                    let Some((document, clean, source)) =
                        view.edit_document.as_ref().and_then(|s| {
                            s.lock().ok().filter(|doc| doc.id() == snapshot.document_id()).map(|doc| {
                                (
                                    doc.id(),
                                    doc.saved_revision() == snapshot.revision(),
                                    doc.save_path().unwrap_or(doc.source_path()).to_path_buf(),
                                )
                            })
                        })
                    else {
                        self.save_failed(&intent.request, slot);
                        self.end_marker_save(ctx, slot, Some("Save · 편집 내용을 읽을 수 없어 저장하지 못했어요.".into()));
                        continue;
                    };
                    let session = self.marker_sessions.get(&document).cloned();
                    if session.is_none() && data.c3d.is_none() {
                        self.save_failed(&intent.request, slot);
                        self.end_marker_save(ctx, slot, Some("Save · 원본 편집 정보를 찾을 수 없어 저장하지 못했어요.".into()));
                        continue;
                    };
                    let other_paths: Vec<_> = self
                        .open_views()
                        .into_iter()
                        .filter(|&k| k != slot)
                        .flat_map(|k| {
                            self.views[k]
                                .target()
                                .into_iter()
                                .chain(self.views[k].overlay_paths())
                                .map(Path::to_path_buf)
                                .collect::<Vec<_>>()
                        })
                        .collect();
                    let request = intent.request;
                    let destination = intent.destination;
                    let choice = match intent.choice {
                        Some(C3dChoice::Confirmed(check)) => Some(check),
                        _ => None,
                    };
                    let target_check = intent.target_check;
                    let comments: Vec<Comment> = if destination.is_some() { view.comments.list.list().to_vec() } else { Vec::new() };
                    let unwritten: Vec<Event> = self.comments.failed.iter()
                        .filter(|(tag, _, _)| *tag == view.file_id).map(|(_, _, event)| event.clone()).collect();
                    let stamp = view.source_stamp.as_ref().and_then(|s| s.lock().ok()?.clone()).map(|(_, len, time)| (len, time));
                    let close_after = intent.close_after;
                    let (tx, rx) = mpsc::channel();
                    let wake = ctx.clone();
                    let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
                    let worker_cancelled = cancelled.clone();
                    // The waiting ticket follows its view until the worker takes ownership.
                    let ticket = self.marker_ui[slot].save_ticket.take();
                    let live_save = ticket.is_some();
                    std::thread::spawn(move || {
                        let started = Instant::now();
                        let mut ticket = ticket;
                        let run = || -> Result<Saved, SaveFailure> {
                            barrier
                                .recv()
                                .map_err(|e| SaveFailure::Other(e.to_string()))?
                                .map_err(SaveFailure::Other)?;
                            if worker_cancelled.load(std::sync::atomic::Ordering::Acquire) {
                                return Err(SaveFailure::Other("저장을 취소했어요.".into()));
                            }
                            if let Some(handle) = &data.c3d {
                                let fail = |e: tak_core::tak::TakError| SaveFailure::Other(e.to_string());
                                let mut opened = handle.lock().map_err(|e| SaveFailure::Other(e.to_string()))?;
                                if destination.is_none() && tak_core::takm::in_input(&source) {
                                    return Err(SaveFailure::ChoosePath(snapshot.clone()));
                                }
                                let plan = if live_save || tak_core::takm::is_takm_path(&source) {
                                    opened.live_target(destination.as_deref())
                                } else {
                                    opened.chosen_target(destination.as_deref(), choice.transpose().map_err(fail)?)
                                }.map_err(fail)?;
                                let target = plan.path().to_owned();
                                let (reply, wait) = mpsc::channel();
                                tx.send(SaveMessage::Reserve(target, reply))
                                    .map_err(|e| SaveFailure::Other(e.to_string()))?;
                                wake.request_repaint();
                                if !wait.recv_timeout(Duration::from_secs(30)).unwrap_or(false) {
                                    return Err(SaveFailure::Other("저장할 파일이 다른 화면에 열려 있어요.".into()));
                                }
                                if worker_cancelled.load(std::sync::atomic::Ordering::Acquire) {
                                    return Err(SaveFailure::Other("저장을 취소했어요.".into()));
                                }
                                let edited = snapshot.is_loaded().then_some(&snapshot);
                                let destination = opened.save_window(edited, plan, &worker_cancelled).map_err(fail)?;
                                if let Some(ticket) = ticket.take() {
                                    ticket.finish(Ok(serde_json::json!({
                                        "dry_run": false, "saved": true, "path": destination.to_str()
                                    })));
                                }
                                let mut view = if snapshot.is_loaded() && data.edit_revision != Some(snapshot.revision()) {
                                    data.rebuild_markers(&snapshot).map_err(|e| SaveFailure::Other(edit_error(e)))?
                                } else { (*data).clone() };
                                view.edit_revision = Some(snapshot.revision());
                                view.take.path = destination.clone();
                                let size = opened.saved_len();
                                let modified = std::fs::metadata(&destination).and_then(|m| m.modified()).ok();
                                view.take.file_size = size;
                                let fixed = if tak_core::takm::is_takm_path(&destination) {
                                    tak_core::takm::fixed_len(&destination).unwrap_or(size)
                                } else { size };
                                let identity = tak_core::take_paths::resolved(&destination);
                                tak_core::takm::actions::observe(&identity, (size, modified));
                                return Ok(Saved {
                                    source_stamp: (identity, size, modified),
                                    comments: views::CommentsLoad::read(&destination),
                                    destination, version: None, fixed_len: fixed, snapshot, view,
                                    rescue: None, progress: None, deferred_emg: Ok(None),
                                });
                            }
                            let session = session.expect("prepared TAK session");
                            let mut source = source;
                            let mut expected_source = session.current_version.clone().expect("local version");
                            let rescue = session.rescue.as_ref().filter(|rescue| *rescue.version() == expected_source);
                            // No reader of the old file while it is replaced.
                            let _quiet = rescue.map(|rescue| rescue.pause_fill());
                            let (mut memory, mut newer) = (None, false);
                            if let Some(rescue) = rescue.filter(|_| destination.is_some()) {
                                match rescue.source_state(stamp).map_err(|e| SaveFailure::Other(edit_error(e)))? {
                                    SourceState::Same => {}
                                    SourceState::Moved(path, version) => { source = path; expected_source = version; }
                                    SourceState::NewerProperties(version) => { expected_source = version; newer = true; }
                                    SourceState::Gone | SourceState::Changed => memory = Some(rescue),
                                }
                            }
                            let new_default =
                                destination.is_none() && tak_core::tak::is_take_path(&source);
                            let replace_own = destination.is_none() && tak_core::takm::is_takm_path(&source);
                            let destination = match destination {
                                Some(path) => path,
                                None if tak_core::takm::in_input(&source) => {
                                    return Err(SaveFailure::ChoosePath(snapshot.clone()))
                                }
                                None => save::default_destination(&source, &other_paths)
                                    .map_err(|e| SaveFailure::Other(edit_error(e)))?,
                            };
                            let target_check = target_check.map(|rx| {
                                rx.recv().map_err(|_| SaveFailure::Other("저장할 파일 확인이 중단됐어요.".into()))?
                                    .map_err(|e| SaveFailure::Other(edit_error(e)))
                            }).transpose()?;
                            let expected_destination =
                                if live_save {
                                    Self::live_destination_version(&destination, replace_own, &expected_source)
                                        .map_err(SaveFailure::Other)?
                                } else if let Some(check) = &target_check {
                                    check.version().clone()
                                } else if std::fs::canonicalize(&destination).ok().as_deref()
                                    == Some(session.current_version.as_ref().expect("local version").path())
                                {
                                    session.current_version.clone().expect("local version")
                                } else {
                                    FileVersion::capture(&destination)
                                        .map_err(|e| SaveFailure::Other(edit_error(e)))?
                                };
                            if new_default && expected_destination.exists() {
                                return Err(SaveFailure::Other(
                                    "저장할 이름이 방금 사용되어 다시 시도해야 해요.".into(),
                                ));
                            }
                            let target = expected_destination.path().to_path_buf();
                            // Ask the UI to check its current views and reserve this path until
                            // the replacement finishes. Opens and overlays honor the reservation.
                            let (reply, wait) = mpsc::channel();
                            tx.send(SaveMessage::Reserve(target.clone(), reply))
                                .map_err(|e| SaveFailure::Other(e.to_string()))?;
                            wake.request_repaint();
                            if !wait.recv_timeout(Duration::from_secs(30)).unwrap_or(false) {
                                let reason = "저장할 파일이 다른 화면에 열려 있어요.";
                                return Err(SaveFailure::Other(if live_save {
                                    format!("{reason} {}", destination.display())
                                } else { reason.into() }));
                            }
                            let mut updated = if data.edit_revision == Some(snapshot.revision()) {
                                (*data).clone()
                            } else {
                                data.rebuild_markers(&snapshot).map_err(|e| SaveFailure::Other(edit_error(e)))?
                            };
                            updated.take.path = target.clone();
                            let fail = |e| SaveFailure::Other(if live_save {
                                format!("{} {}", target.display(), edit_error(e))
                            } else { edit_error(e) });
                            let (outcome, recovery, parsed) = if clean && replace_own && unwritten.is_empty() {
                                let (recovery, parsed) = Rescue::read_checked(&source, &expected_source).map_err(fail)?;
                                (save::SaveOutcome {
                                    destination: target.clone(), version: expected_source,
                                    fixed_len: recovery.fixed_len(), written_revision: snapshot.revision(),
                                }, recovery, parsed)
                            } else {
                                let request = SaveRequest {
                                    snapshot: snapshot.clone(),
                                    source,
                                    destination,
                                    expected_source,
                                    expected_destination,
                                };
                                let records = match (memory, rescue) {
                                    (Some(saved), _) => Records::Memory(saved, &comments),
                                    (_, Some(saved)) => Records::Prepared(saved, &unwritten),
                                    _ => Records::File(&unwritten),
                                };
                                let (outcome, mut recovery) = if let Some(check) = target_check {
                                    TakmSave.save_with_target_check(request, &records, &worker_cancelled, &check)
                                } else {
                                    TakmSave.save_with_recovery(request, &records, &worker_cancelled)
                                }.map_err(fail)?;
                                #[cfg(test)]
                                reach_save_point(&outcome.destination, SavePoint::Unlocked);
                                let parsed = recovery.refresh_after_save().map_err(fail)?;
                                (outcome, recovery, parsed)
                            };
                            // The write is durable. Discard may drop the UI receiver
                            // while we rebuild the remaining metadata for the view.
                            if let Some(ticket) = ticket.take() {
                                #[cfg(test)]
                                reach_save_point(&outcome.destination, SavePoint::BeforeReply);
                                ticket.finish(Ok(serde_json::json!({
                                    "dry_run": false, "saved": true, "path": outcome.destination.to_str()
                                })));
                                #[cfg(test)]
                                reach_save_point(&outcome.destination, SavePoint::Replied);
                            }
                            updated.take.path = outcome.destination.clone();
                            let meta = std::fs::metadata(&outcome.destination)
                                .map_err(|error| SaveFailure::Other(error.to_string()))?;
                            updated.take.file_size = meta.len();
                            updated.first_points = tak_core::view_data::first_points_facts(&outcome.destination);
                            let source_stamp = (outcome.version.path().to_path_buf(), meta.len(), meta.modified().ok());
                            tak_core::takm::actions::observe(&source_stamp.0, (source_stamp.1, source_stamp.2));
                            let comments = views::CommentsLoad {
                                target: tak_core::takm::check_tail(&outcome.destination).map(|()| outcome.destination.clone()),
                                parsed: Some(parsed),
                                label: Some(tak_core::comments::file_label(&outcome.destination, outcome.fixed_len)),
                            };
                            let deferred_emg = if updated.emg_pending {
                                tak_core::tak::fast_read::deferred_job_after_save(&outcome.destination)
                                    .map_err(|error| format!("저장은 끝났지만 EMG 읽기를 준비하지 못했어요. 파일을 다시 열어 주세요: {error}"))
                                    .and_then(|job| job.map(Some).ok_or_else(|| "저장은 끝났지만 EMG 위치를 찾지 못했어요. 파일을 다시 열어 주세요.".into()))
                            } else { Ok(None) };
                            let progress = newer.then(|| std::fs::File::open(&outcome.destination).ok()
                                .and_then(|file| tak_core::tak::progress::read(&file, meta.len(), || true).ok())
                                .map(|(value, _)| crate::storage::take_progress::State(value))).flatten();
                            let rescue = Some(Arc::new(recovery));
                            Ok(Saved {
                                rescue,
                                progress,
                                destination: outcome.destination, version: Some(outcome.version), fixed_len: outcome.fixed_len,
                                snapshot,
                                view: updated,
                                comments,
                                source_stamp,
                                deferred_emg,
                            })
                        };
                        let result = run();
                        trace_timing("save", started);
                        let message = match (ticket, result) {
                            (Some(ticket), Err(failure)) => {
                                let reason = match failure {
                                    SaveFailure::ChoosePath(_) => "input/ 밖의 새 파일 이름을 지정해 주세요.".into(),
                                    SaveFailure::Other(reason) => reason,
                                };
                                ticket.finish(Err(reason));
                                SaveMessage::LiveFailure
                            }
                            (_, result) => SaveMessage::Done(result),
                        };
                        let _ = tx.send(message);
                        wake.request_repaint();
                    });
                    self.marker_ui[slot].save = Some(SaveJob::Running {
                        request,
                        document,
                        close_after,
                        rx,
                        reserved: None,
                        cancelled,
                    });
                }
                SaveJob::Running {
                    request,
                    document,
                    close_after,
                    rx,
                    reserved,
                    cancelled,
                } => match rx.try_recv() {
                    Err(mpsc::TryRecvError::Empty) => {
                        self.marker_ui[slot].save = Some(SaveJob::Running {
                            request,
                            document,
                            close_after,
                            rx,
                            reserved,
                            cancelled,
                        })
                    }
                    Ok(SaveMessage::LiveFailure) => {
                        self.save_failed(&request, slot);
                        // The command already received its failure. A later manual
                        // Save As has its own destination and still needs an answer.
                        if !self.continue_local_save(ctx, slot, false) {
                            self.end_marker_save(ctx, slot, None);
                        }
                    }
                    Ok(SaveMessage::Reserve(path, reply)) => {
                        // Reserve immediately. Resolve aliases on the same worker path as a
                        // command save, so a slow share cannot stall the drawing thread.
                        let allowed = !self.written_by_a_job(&path)
                            && !self.file_working()
                            && Self::check_live_reservation(path.clone(), self.live_save_conflicts(slot), reply);
                        self.marker_ui[slot].save = Some(SaveJob::Running {
                            request,
                            document,
                            close_after,
                            rx,
                            reserved: allowed.then_some(path),
                            cancelled,
                        });
                    }
                    Err(_) => {
                        self.save_failed(&request, slot);
                        if self.continue_local_save(ctx, slot, false) { continue; }
                        self.end_marker_save(ctx, slot, Some("Save · 저장 작업이 중단됐어요.".into()));
                    }
                    Ok(SaveMessage::Done(Err(SaveFailure::Other(reason)))) => {
                        self.save_failed(&request, slot);
                        // A failed save must not pass unnoticed in the status bar: also open Notice.
                        self.notice = Some(format!("저장하지 못했어요. 편집 내용은 아직 남아 있어요.\n{reason}"));
                        if self.continue_local_save(ctx, slot, false) { continue; }
                        self.end_marker_save(ctx, slot, Some(format!("Save · {reason}")));
                    }
                    Ok(SaveMessage::Done(Err(SaveFailure::ChoosePath(snapshot)))) => {
                        if let Some(intent) = self.choose_marker_save_path(ctx, slot, request.clone(), snapshot, close_after) {
                            self.marker_ui[slot].save = Some(SaveJob::Waiting(intent));
                            ctx.request_repaint();
                        } else {
                            self.save_failed(&request, slot);
                            self.end_marker_save(ctx, slot, None);
                        }
                    }
                    Ok(SaveMessage::Done(Ok(mut saved))) => {
                        self.views[slot].sync_shared();
                        if self.views[slot].document_id() != Some(document) {
                            self.save_failed(&request, slot);
                            drop_later(Some(saved));
                            self.end_marker_save(ctx, slot, Some("저장 중 편집 상태가 바뀌어 파일을 닫지 않았어요.".into()));
                            continue;
                        }
                        let old = self.views[slot].path().map(Path::to_path_buf);
                        let destination = saved.destination.clone();
                        // A later edit may already be displayed. Rebind that view on a worker
                        // without reinstalling the saved markers or cloning samples on the UI.
                        let current = self.views[slot].edit_document.as_ref().is_some_and(|s|
                            s.lock().is_ok_and(|doc| doc.revision() == saved.snapshot.revision()));
                        let publish = current && saved.view.edit_revision == Some(saved.snapshot.revision());
                        let rebind = old.as_ref() != Some(&destination);
                        if !publish && rebind {
                            if let Some(shown) = self.views[slot].data.clone().filter(|data| {
                                data.edit_revision != saved.view.edit_revision
                                    || data.analog_generation() != saved.view.analog_generation()
                            }) {
                                let (tx, rx) = mpsc::channel();
                                let wake = ctx.clone();
                                std::thread::spawn(move || {
                                    let mut view = (*shown).clone();
                                    view.take.path = destination;
                                    view.take.file_size = saved.source_stamp.1;
                                    view.first_points = saved.view.first_points;
                                    saved.view = view;
                                    let _ = tx.send(SaveMessage::Done(Ok(saved)));
                                    wake.request_repaint();
                                });
                                self.marker_ui[slot].save = Some(SaveJob::Running {
                                    request, document, close_after, rx, reserved, cancelled,
                                });
                                continue;
                            }
                        }
                        self.angles.saved(&saved.destination);
                        if saved.view.c3d.is_some() {
                            push_recent(&mut self.settings.recent, destination.to_string_lossy().into_owned());
                        }
                        let first_points = saved.view.first_points;
                        let marked = self.views[slot].edit_document.as_ref().is_some_and(|session| {
                            session.lock().is_ok_and(|mut doc| {
                                let prior = doc.saved_snapshot();
                                // Preparing an initially unedited C3D installs its original
                                // tracks at the same revision while Save As copies its bytes.
                                let written = if !saved.snapshot.is_loaded() && prior.revision() == saved.snapshot.revision() {
                                    &prior
                                } else { &saved.snapshot };
                                let ok = doc.mark_saved(written, destination.clone()).is_ok();
                                if ok { doc.set_first_points(first_points); }
                                drop_later(Some(prior));
                                ok
                            })
                        });
                        if !marked {
                            self.save_failed(&request, slot);
                            drop_later(Some(saved));
                            self.end_marker_save(ctx, slot, Some("저장한 편집 내용을 확인할 수 없어요.".into()));
                            continue;
                        }
                        if let Some(session) = self.marker_sessions.get_mut(&document) {
                            session.current_version = saved.version;
                            drop_later(std::mem::replace(&mut session.rescue, saved.rescue));
                        }
                        if publish {
                            self.views[slot].edit_refresh = Some(saved.snapshot.revision());
                            if let Err(error) = self.publish_marker_view(slot, saved.view) {
                                self.save_failed(&request, slot);
                                self.end_marker_save(ctx, slot, Some(format!("Save · {}", edit_error(error))));
                                continue;
                            }
                        } else if rebind {
                            drop_later(self.views[slot].data.replace(Arc::new(saved.view)));
                        } else {
                            drop_later(Some(saved.view));
                        }
                        self.action_log.saved_as(old.as_deref(), &destination);
                        if !current { self.keep_rest_of_source(document); }
                        if let Some(stamp) = &self.views[slot].source_stamp {
                            if let Ok(mut stamp) = stamp.lock() { *stamp = Some(saved.source_stamp); }
                        } else {
                            self.views[slot].source_stamp = Some(Arc::new(std::sync::Mutex::new(Some(saved.source_stamp))));
                        }
                        if let Some(progress) = saved.progress {
                            self.views[slot].set_take_progress(progress, saved.fixed_len);
                        }
                        // Comments that could not be written before are in this file now.
                        let tag = self.views[slot].file_id;
                        self.comments.failed.retain(|(id, _, _)| *id != tag);
                        self.views[slot].comments.failed = None;
                        self.views[slot].comments.take_load(saved.comments);
                        self.views[slot].comments.blocks = Default::default();
                        self.views[slot].comments.spans = Default::default();
                        self.views[slot].publish_shared_file();
                        // Hidden tabs do not poll while idle. Rebind their primary and
                        // overlay data before Explorer can resolve the old file again.
                        if old.as_deref() != Some(destination.as_path()) {
                            self.refresh_live_file_ids(slot);
                            let sync = |view: &mut View| {
                                if view.document_id() == Some(document)
                                    || view.overlay_owners().any(|v| v.document_id() == Some(document)) {
                                    view.sync_shared();
                                }
                            };
                            for (_, view) in view_walk::live_mut(&mut self.views, &mut self.layout_tabs) {
                                sync(view);
                            }
                        }
                        let emg_warning = self.install_saved_deferred_emg(slot, document, saved.deferred_emg);
                        if let Some(old) = old.filter(|_| rebind) {
                            self.rebind_saved_history(&old, &destination, document);
                        }
                        self.with_result(&request, |app| app.log_action("save_complete", "Saved marker edits",
                            || serde_json::json!({"destination": action_queue::path_text(&destination), "view": slot + 1})));
                        if self.continue_local_save(ctx, slot, true) { continue; }
                        self.takm_note = current.then(|| (
                            format!(
                                "Save · {}{}",
                                destination
                                    .file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy(),
                                emg_warning.map(|warning| format!(" · {warning}")).unwrap_or_default()
                            ),
                            ctx.input(|i| i.time),
                        ));
                        if current && !self.marker_job_running(slot) && !self.comments_unsaved(slot)
                            && self.dirty_prompt.as_ref().is_some_and(|prompt|
                                prompt.slot == slot && (prompt.saving || close_after)) {
                            if let Some(prompt) = self.dirty_prompt.take() { self.finish_prompt(ctx, prompt); }
                        } else {
                            self.end_marker_save(ctx, slot, None);
                        }
                    }
                },
            }
        }
    }
}
