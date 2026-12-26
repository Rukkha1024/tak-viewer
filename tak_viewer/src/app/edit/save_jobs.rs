//! Save and Save As: destination checks, worker thread and rebinding the saved file.
use super::*;
use tak_core::edit::rescue::SourceState;
use tak_core::edit::save::{self, Records};

pub(super) struct SaveIntent {
    pub(super) destination: Option<PathBuf>,
    pub(super) choice: Option<Result<tak_core::c3d::SaveChoice, tak_core::tak::TakError>>,
    pub(super) close_after: bool,
}
impl SaveIntent {
    fn new(destination: Option<PathBuf>, close_after: bool) -> Self {
        let choice = destination.as_deref().filter(|path| tak_core::c3d::command::is_c3d(path))
            .map(tak_core::c3d::SaveChoice::capture);
        Self { destination, choice, close_after }
    }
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
    ChoosePath,
    Other(String),
}
pub(super) enum SaveJob {
    Waiting(SaveIntent),
    Running {
        document: DocumentId,
        close_after: bool,
        rx: mpsc::Receiver<SaveMessage>,
        reserved: Option<PathBuf>,
        cancelled: Arc<std::sync::atomic::AtomicBool>,
    },
}
pub(super) enum SaveMessage {
    Reserve(PathBuf, mpsc::Sender<bool>),
    Done(Result<Saved, SaveFailure>),
}

impl TakViewerApp {
    pub(in crate::app) fn same_local_path(a: &Path, b: &Path) -> bool {
        match (
            tak_core::takm::canonical_target(a),
            tak_core::takm::canonical_target(b),
        ) {
            (Ok(a), Ok(b)) => a == b,
            _ => a == b,
        }
    }

    pub(in crate::app) fn save_destination_reserved(&self, path: &Path) -> bool {
        let hidden = self.layout_tabs.tabs().iter().filter_map(|tab| tab.layout.as_ref()).flat_map(|runtime| runtime.marker_ui.iter());
        self.marker_ui.iter().chain(hidden).chain(self.overlay_marker_ui.values()).any(|ui| matches!(&ui.save,
            Some(SaveJob::Running { reserved: Some(dest), .. }) if Self::same_local_path(path, dest)))
    }

    pub(super) fn save_destination_open_elsewhere(&self, slot: usize, path: &Path) -> bool {
        let source = &self.views[slot];
        let overlay_has_path = |view: &View| {
            view.overlay_owners().any(|owner| !source.shares_document(owner)
                && owner.shared_target().is_some_and(|p| Self::same_local_path(&p, path)))
                || view.overlay_loads.iter().flatten().any(|load| Self::same_local_path(&load.path, path))
        };
        self.open_views().into_iter().any(|k| {
            let view = &self.views[k];
            (k != slot && !source.shares_document(view) && view.target().is_some_and(|p| Self::same_local_path(p, path)))
                || overlay_has_path(view)
        }) || self.layout_tabs.tabs().iter().filter_map(|tab| tab.layout.as_ref()).flat_map(|runtime| runtime.views.iter()).any(|view| {
            (!source.shares_document(view) && view.shared_target().is_some_and(|p| Self::same_local_path(&p, path)))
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

    pub(super) fn install_saved_deferred_emg(&mut self, slot: usize, document: DocumentId,
                                  refreshed: Result<Option<tak_core::tak::fast_read::AnalogJob>, String>) -> Option<String> {
        fn clear(view: &mut View, document: DocumentId) {
            if view.document_id() == Some(document) { view.clear_deferred_emg_reader(); }
            if let Some(owner) = view.overlay_owners_mut().find(|owner| owner.document_id() == Some(document)) {
                owner.clear_deferred_emg_reader();
            }
        }
        for view in &mut self.views { clear(view, document); }
        for tab in self.layout_tabs.tabs_mut() {
            if let Some(runtime) = &mut tab.layout { for view in &mut runtime.views { clear(view, document); } }
        }
        for item in self.layout_tabs.closed_items_mut() {
            match item {
                layout_tabs::ClosedItem::Batch { .. } => unreachable!("closed_items_mut exposes leaves"),
                layout_tabs::ClosedItem::View { view, .. } => clear(&mut view.view, document),
                layout_tabs::ClosedItem::Tab(closed) => {
                    if let Some(runtime) = &mut closed.tab.layout { for view in &mut runtime.views { clear(view, document); } }
                }
            }
        }
        match refreshed {
            Ok(Some(job)) => { self.views[slot].install_deferred_emg_reader(job); None }
            Ok(None) => None,
            Err(reason) => {
                let apply = |view: &mut View| {
                    if view.document_id() == Some(document) {
                        view.emg_failure = Some(reason.clone());
                        view.emg_requested = true;
                    }
                };
                for view in &mut self.views { apply(view); for owner in view.overlay_owners_mut() { apply(owner); } }
                for tab in self.layout_tabs.tabs_mut() {
                    if let Some(runtime) = &mut tab.layout {
                        for view in &mut runtime.views { apply(view); for owner in view.overlay_owners_mut() { apply(owner); } }
                    }
                }
                for item in self.layout_tabs.closed_items_mut() {
                    let apply_host = |view: &mut View| { apply(view); for owner in view.overlay_owners_mut() { apply(owner); } };
                    match item {
                        layout_tabs::ClosedItem::Batch { .. } => unreachable!("closed_items_mut exposes leaves"),
                        layout_tabs::ClosedItem::View { view, .. } => apply_host(&mut view.view),
                        layout_tabs::ClosedItem::Tab(closed) => if let Some(runtime) = &mut closed.tab.layout { for view in &mut runtime.views { apply_host(view); } },
                    }
                }
                Some(reason)
            }
        }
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

    fn choose_marker_save_path(&self, slot: usize) -> Option<PathBuf> {
        let path = self.views[slot].path()?;
        if tak_core::c3d::command::is_c3d(path) {
            return rfd::FileDialog::new().set_title("Save As")
                .set_file_name(path.file_name()?.to_string_lossy().into_owned())
                .add_filter("C3D", &["c3d"]).save_file();
        }
        let name = path
            .file_stem()
            .map(|s| format!("{}.takm", s.to_string_lossy()))
            .unwrap_or_else(|| "edited.takm".into());
        rfd::FileDialog::new()
            .set_title("Save As")
            .set_file_name(&name)
            .add_filter("TAKM", &["takm"])
            .save_file()
    }

    pub(in crate::app) fn save_markers(
        &mut self,
        ctx: &egui::Context,
        slot: usize,
        save_as: bool,
        close_after: bool,
    ) {
        self.save_markers_to(ctx, slot, save_as.then_some(Self::choose_marker_save_path), close_after);
    }

    /// `choose` asks for the new name (Save As), only once a save can start.
    pub(in crate::app) fn save_markers_to(
        &mut self,
        ctx: &egui::Context,
        slot: usize,
        choose: Option<impl FnOnce(&Self, usize) -> Option<PathBuf>>,
        close_after: bool,
    ) {
        let save_as = choose.is_some();
        self.log_action("save", if save_as { "Save As" } else { "Save" },
            || serde_json::json!({"view": slot + 1, "close_after": close_after}));
        if !self.overlay_owner_scope {
            if let Some((host, index)) = self.overlay_prompt().filter(|(host, _)| *host == slot) {
                self.with_overlay_owner_at(ctx, host, index, |app| app.save_markers_to(ctx, slot, choose, close_after));
                return;
            }
        }
        self.views[slot].sync_shared();
        if self.marker_ui[slot].file_id != self.views[slot].file_id
            && self.views[slot].data.as_ref().is_some_and(|data| data.c3d.is_some()) {
            self.refresh_marker_ui(slot);
        }
        let view = &self.views[slot];
        if view.remote.is_some() { self.save_remote(ctx, slot, close_after); return; }
        if self.no_persist
            || view.path().is_some_and(|path| self.progress_writing(path))
            || view.data.is_none()
            || view.waiting_shared_path().is_some()
            || view.edit_refresh.is_some()
            || self.marker_job_running(slot)
            || self.marker_saving(slot)
            || self.comment_edit.is_some()
            || self.hold.is_some()
        {
            self.takm_note = Some((
                "지금은 저장할 수 없어요. 진행 중인 작업을 마쳐 주세요.".into(),
                ctx.input(|i| i.time),
            ));
            return;
        }
        // Save As takes the waiting Comments along (`Records`).
        if view.comments.failed.is_some() && !save_as {
            self.takm_note = Some((
                "Comment 저장에 실패해 마커 저장을 중단했어요. File → Save As…로 새 이름에 저장하면 모두 남아요.".into(),
                ctx.input(|i| i.time),
            ));
            return;
        }
        let Some(session) = &view.edit_document else {
            return;
        };
        if view.data.as_ref().is_none_or(|data| data.c3d.is_none()) && !session
            .lock()
            .ok()
            .is_some_and(|doc| doc.snapshot().is_loaded())
        {
            self.takm_note = Some(("저장할 마커 편집이 없어요.".into(), ctx.input(|i| i.time)));
            return;
        }
        let destination = if let Some(choose) = choose {
            let Some(path) = choose(self, slot) else {
                return;
            };
            Some(path)
        } else {
            None
        };
        let intent = SaveIntent::new(destination, close_after);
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
        ctx.request_repaint_after(Duration::from_millis(30));
    }

    pub(in crate::app) fn poll_marker_saves(&mut self, ctx: &egui::Context) {
        for slot in self.open_views() {
            let Some(job) = self.marker_ui[slot].save.take() else {
                continue;
            };
            match job {
                SaveJob::Waiting(intent) => {
                    if self.document_analog_work_pending(slot) {
                        self.marker_ui[slot].save = Some(SaveJob::Waiting(intent));
                        ctx.request_repaint_after(Duration::from_millis(10));
                        continue;
                    }
                    if self.comment_registration.is_some() {
                        self.marker_ui[slot].save = Some(SaveJob::Waiting(intent));
                        ctx.request_repaint_after(Duration::from_millis(30));
                        continue;
                    }
                    if let Some(reason) = &self.comment_registration_error {
                        self.takm_note = Some((format!("Save · {reason}"), ctx.input(|i| i.time)));
                        if let Some(prompt) = self.dirty_prompt.as_mut().filter(|prompt| prompt.slot == slot) {
                            prompt.saving = false;
                        }
                        continue;
                    }
                    if intent.destination.is_some() {
                        // Save As takes the failed Comments along, so they do not block it.
                        let tag = self.views[slot].file_id;
                        for (_, path, _) in self.comment_failed.iter().filter(|(id, _, _)| *id == tag) {
                            if let Some(writer) = &self.comment_writer { writer.retry(path.clone()); }
                        }
                    }
                    let Some(barrier) = self
                        .comment_writer
                        .as_ref()
                        .and_then(|writer| writer.barrier().ok())
                    else {
                        self.takm_note = Some((
                            "Save · Comment 저장 대기 실패".into(),
                            ctx.input(|i| i.time),
                        ));
                        if let Some(prompt) = self.dirty_prompt.as_mut().filter(|prompt| prompt.slot == slot) {
                            prompt.saving = false;
                        }
                        continue;
                    };
                    let view = &self.views[slot];
                    let Some(data) = view.data.clone() else {
                        continue;
                    };
                    let Some((document, snapshot, source)) =
                        view.edit_document.as_ref().and_then(|s| {
                            s.lock().ok().map(|doc| {
                                (
                                    doc.id(),
                                    doc.snapshot(),
                                    doc.save_path().unwrap_or(doc.source_path()).to_path_buf(),
                                )
                            })
                        })
                    else {
                        continue;
                    };
                    let session = self.marker_sessions.get(&document).cloned();
                    if session.is_none() && data.c3d.is_none() {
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
                    let destination = intent.destination;
                    let choice = intent.choice;
                    let comments: Vec<Comment> = view.comments.list.list().to_vec();
                    let unwritten: Vec<Event> = self.comment_failed.iter()
                        .filter(|(tag, _, _)| *tag == view.file_id).map(|(_, _, event)| event.clone()).collect();
                    let stamp = view.source_stamp.as_ref().and_then(|s| s.lock().ok()?.clone()).map(|(_, len, time)| (len, time));
                    let close_after = intent.close_after;
                    let (tx, rx) = mpsc::channel();
                    let wake = ctx.clone();
                    let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
                    let worker_cancelled = cancelled.clone();
                    std::thread::spawn(move || {
                        let started = Instant::now();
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
                                    return Err(SaveFailure::ChoosePath);
                                }
                                let plan = opened.chosen_target(destination.as_deref(), choice.transpose().map_err(fail)?)
                                    .map_err(fail)?;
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
                                let mut view = (*data).clone();
                                view.edit_revision = Some(snapshot.revision());
                                view.take.path = destination.clone();
                                let size = opened.saved_len();
                                let modified = std::fs::metadata(&destination).and_then(|m| m.modified()).ok();
                                view.take.file_size = size;
                                let identity = tak_core::takm::canonical_target(&destination).unwrap_or_else(|_| destination.clone());
                                return Ok(Saved {
                                    source_stamp: (identity, size, modified),
                                    comments: views::CommentsLoad::read(&destination),
                                    destination, version: None, fixed_len: size, snapshot, view,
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
                            let destination = match destination {
                                Some(path) => path,
                                None if tak_core::takm::in_input(&source) => {
                                    return Err(SaveFailure::ChoosePath)
                                }
                                None => save::default_destination(&source, &other_paths)
                                    .map_err(|e| SaveFailure::Other(edit_error(e)))?,
                            };
                            let expected_destination =
                                if std::fs::canonicalize(&destination).ok().as_deref()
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
                                return Err(SaveFailure::Other(
                                    "저장할 파일이 다른 화면에 열려 있어요.".into(),
                                ));
                            }
                            let mut updated = data.rebuild_markers(&snapshot)
                                .map_err(|e| SaveFailure::Other(edit_error(e)))?;
                            updated.take.path = target;
                            let outcome = TakmSave
                                .save_cancellable(SaveRequest {
                                    snapshot: snapshot.clone(),
                                    source,
                                    destination,
                                    expected_source,
                                    expected_destination,
                                }, &memory.map_or(Records::File(&unwritten), |rescue| Records::Memory(rescue, &comments)), &worker_cancelled)
                                .map_err(|e| SaveFailure::Other(edit_error(e)))?;
                            updated.take.path = outcome.destination.clone();
                            let meta = std::fs::metadata(&outcome.destination)
                                .map_err(|error| SaveFailure::Other(error.to_string()))?;
                            updated.take.file_size = meta.len();
                            let source_stamp = (outcome.version.path().to_path_buf(), meta.len(), meta.modified().ok());
                            let comments = views::CommentsLoad::read(&outcome.destination);
                            let deferred_emg = if updated.emg_pending {
                                tak_core::tak::fast_read::deferred_job_after_save(&outcome.destination)
                                    .map_err(|error| format!("저장은 끝났지만 EMG 읽기를 준비하지 못했어요. 파일을 다시 열어 주세요: {error}"))
                                    .and_then(|job| job.map(Some).ok_or_else(|| "저장은 끝났지만 EMG 위치를 찾지 못했어요. 파일을 다시 열어 주세요.".into()))
                            } else { Ok(None) };
                            let progress = newer.then(|| std::fs::File::open(&outcome.destination).ok()
                                .and_then(|file| tak_core::tak::progress::read(&file, meta.len(), || true).ok())
                                .map(|(value, _)| crate::storage::take_progress::State(value))).flatten();
                            let rescue = Rescue::read(&outcome.destination, &outcome.version).ok().map(Arc::new);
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
                        let _ = tx.send(SaveMessage::Done(result));
                        wake.request_repaint();
                    });
                    self.marker_ui[slot].save = Some(SaveJob::Running {
                        document,
                        close_after,
                        rx,
                        reserved: None,
                        cancelled,
                    });
                }
                SaveJob::Running {
                    document,
                    close_after,
                    rx,
                    reserved,
                    cancelled,
                } => match rx.try_recv() {
                    Err(mpsc::TryRecvError::Empty) => {
                        self.marker_ui[slot].save = Some(SaveJob::Running {
                            document,
                            close_after,
                            rx,
                            reserved,
                            cancelled,
                        })
                    }
                    Ok(SaveMessage::Reserve(path, reply)) => {
                        let allowed = !self.save_destination_open_elsewhere(slot, &path)
                            && !self.save_destination_reserved(&path);
                        let _ = reply.send(allowed);
                        self.marker_ui[slot].save = Some(SaveJob::Running {
                            document,
                            close_after,
                            rx,
                            reserved: allowed.then_some(path),
                            cancelled,
                        });
                    }
                    Err(_) => {
                        self.takm_note = Some((
                            "Save · 저장 작업이 중단됐어요.".into(),
                            ctx.input(|i| i.time),
                        ));
                        if let Some(prompt) = self.dirty_prompt.as_mut().filter(|prompt| prompt.slot == slot) {
                            prompt.saving = false;
                        }
                    }
                    Ok(SaveMessage::Done(Err(SaveFailure::Other(reason)))) => {
                        // A failed save must not pass unnoticed in the status bar: also open Notice.
                        if reason != "저장을 취소했어요." {
                            self.notice = Some(format!("저장하지 못했어요. 편집 내용은 아직 남아 있어요.\n{reason}"));
                        }
                        self.takm_note = Some((format!("Save · {reason}"), ctx.input(|i| i.time)));
                        if let Some(prompt) = self.dirty_prompt.as_mut().filter(|prompt| prompt.slot == slot) {
                            prompt.saving = false;
                        }
                    }
                    Ok(SaveMessage::Done(Err(SaveFailure::ChoosePath))) => {
                        if let Some(path) = self.choose_marker_save_path(slot) {
                            self.marker_ui[slot].save = Some(SaveJob::Waiting(SaveIntent::new(Some(path), close_after)));
                        } else if let Some(prompt) = self.dirty_prompt.as_mut().filter(|prompt| prompt.slot == slot) {
                            prompt.saving = false;
                        }
                    }
                    Ok(SaveMessage::Done(Ok(saved))) => {
                        self.angles.saved(&saved.destination);
                        let same = self.views[slot].edit_document.as_ref().is_some_and(|s| {
                            s.lock().ok().is_some_and(|d| {
                                d.id() == document && d.revision() == saved.snapshot.revision()
                            })
                        });
                        if !same {
                            drop_later(Some(saved));
                            self.takm_note = Some((
                                "저장 중 편집 상태가 바뀌어 파일을 닫지 않았어요.".into(),
                                ctx.input(|i| i.time),
                            ));
                            if let Some(prompt) = self.dirty_prompt.as_mut().filter(|prompt| prompt.slot == slot) {
                                prompt.saving = false;
                            }
                            continue;
                        }
                        let old = self.views[slot].path().map(Path::to_path_buf);
                        let destination = saved.destination.clone();
                        if saved.view.c3d.is_some() {
                            push_recent(&mut self.settings.recent, destination.to_string_lossy().into_owned());
                        }
                        if let Some(session) = self.views[slot].edit_document.as_ref() {
                            if let Ok(mut doc) = session.lock() {
                                let _ = doc.mark_saved(&saved.snapshot, destination.clone());
                            }
                        }
                        if let Some(session) = self.marker_sessions.get_mut(&document) {
                            session.current_version = saved.version;
                            session.rescue = saved.rescue;
                        }
                        self.views[slot].edit_refresh = Some(saved.snapshot.revision());
                        if let Err(error) = self.publish_marker_view(slot, saved.view) {
                            self.takm_note = Some((
                                format!("Save · {}", edit_error(error)),
                                ctx.input(|i| i.time),
                            ));
                            if let Some(prompt) = self.dirty_prompt.as_mut().filter(|prompt| prompt.slot == slot) {
                                prompt.saving = false;
                            }
                            continue;
                        }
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
                        self.comment_failed.retain(|(id, _, _)| *id != tag);
                        self.views[slot].comments.failed = None;
                        self.views[slot].comments.take_load(saved.comments);
                        self.views[slot].comments.blocks = Default::default();
                        self.views[slot].comments.spans = Default::default();
                        self.views[slot].publish_shared_file();
                        // Hidden tabs do not poll while idle. Rebind their primary and
                        // overlay data before Explorer can resolve the old file again.
                        if old.as_deref() != Some(destination.as_path()) {
                            let sync = |view: &mut View| {
                                if view.document_id() == Some(document)
                                    || view.overlay_owners().any(|v| v.document_id() == Some(document)) {
                                    view.sync_shared();
                                }
                            };
                            for view in &mut self.views { sync(view); }
                            for tab in self.layout_tabs.tabs_mut() {
                                if let Some(layout) = &mut tab.layout {
                                    for view in &mut layout.views { sync(view); }
                                }
                            }
                        }
                        let emg_warning = self.install_saved_deferred_emg(slot, document, saved.deferred_emg);
                        if let Some(old) = old {
                            self.rebind_saved_history(&old, &destination, document);
                        }
                        self.takm_note = Some((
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
                        self.log_action("save_complete", "Saved marker edits",
                            || serde_json::json!({"destination": action_queue::path_text(&destination), "view": slot + 1}));
                        if close_after && !self.views[slot].marker_dirty() {
                            if self.dirty_prompt.as_ref().is_some_and(|prompt| prompt.slot == slot) {
                                if let Some(prompt) = self.dirty_prompt.take() { self.finish_transition(ctx, prompt.transition); }
                            }
                        } else if let Some(prompt) = self.dirty_prompt.as_mut().filter(|prompt| prompt.slot == slot) {
                            prompt.saving = false;
                        }
                    }
                },
            }
        }
    }
}
