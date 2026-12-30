//! Edit commands: check, worker thread and publishing the result.
use super::*;
use super::pattern::{
    check_local_edit_stamp, validate_prepared_marker_source, NativeEditStamp, PatternKey, PatternState, PreparedSolve,
    WarmPattern, PATTERN_REFRESH,
};
#[cfg(windows)]
use super::pattern::{is_wsl_share, open_pattern_source, PatternReadGuard};
use tak_core::edit::fill::{FillRequest, NumericalFill};
use tak_core::edit::label::LabelEditor;
use tak_core::edit::smooth::{NumericalSmooth, SmoothRequest};
use tak_core::edit::{edit_reason, EditPatch, EditSelection, ReconstructInput, ReconstructRefusal};
pub(in crate::app) use tak_core::edit::SOURCE_CHANGED;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone)]
pub(in crate::app) struct PreparedSession {
    pub(in crate::app) current_version: Option<FileVersion>,
    pub(super) creation: Arc<CreationStreams>,
    /// Everything a full Save As needs when the source is gone or rewritten.
    pub(in crate::app) rescue: Option<Arc<Rescue>>,
}

#[derive(Clone)]
pub(super) enum MarkerCommand {
    Definition { key: LabelKey, action: DefinitionEdit, selection: EditSelection },
    Merge { up: bool, upper: Uid, range: Option<(u32, u32)>, selection: EditSelection },
    Label { request: LabelRequest, keep_armed: bool },
    Additional { request: LabelRequest, name: String, new_set: Option<String> },
    Unlabel(UnlabelRequest),
    Delete(DeleteRequest),
    Fill {
        method: FillMethod,
        scope: CoreFillScope,
        range: Option<(u32, u32)>,
        max_gap: u32,
        selection: EditSelection,
    },
    Smooth {
        scope: CoreSmoothScope,
        range: Option<(u32, u32)>,
        cutoff: f64,
        rate: f64,
        selection: EditSelection,
    },
}

// Adding an action also needs a source in cli-coverage.csv.
#[cfg(test)]
const _: fn(MarkerCommand) = |action| match action {
    MarkerCommand::Definition { .. } | MarkerCommand::Merge { .. } | MarkerCommand::Label { .. }
    | MarkerCommand::Additional { .. }
    | MarkerCommand::Unlabel { .. } | MarkerCommand::Delete { .. } | MarkerCommand::Fill { .. }
    | MarkerCommand::Smooth { .. } => (),
};
impl MarkerCommand {
    pub(super) fn selection(&self) -> &EditSelection {
        match self {
            Self::Label { request, .. } | Self::Additional { request, .. } => &request.selection,
            Self::Unlabel(r) => &r.selection,
            Self::Delete(r) => &r.selection,
            Self::Definition { selection, .. } => selection,
            Self::Merge { selection, .. } | Self::Fill { selection, .. } | Self::Smooth { selection, .. } => selection,
        }
    }

    fn is_pattern_fill(&self) -> bool {
        matches!(self, Self::Fill { method: FillMethod::PatternBased, .. })
    }
}

pub(super) struct Prepared {
    pub(super) input: PreparedInput,
    pub(super) session: PreparedSession,
    pub(super) content: Option<NativeContentCheck>,
}

pub(super) type SampleHide = (Uid, u32, u32);

pub(super) struct EditDone {
    pub(super) live: Option<(crate::platform::control::Ticket, Result<serde_json::Value, String>)>,
    pub(super) patch: Option<EditPatch>,
    pub(super) view: Option<tak_core::view_data::ViewData>,
    pub(super) message: String,
    pub(super) detail: String,
    pub(super) prepared: Option<(tak_core::edit::EditDocument, PreparedSession)>,
    pub(super) reuse_pattern: Option<(PatternKey, PreparedSolve)>,
    // For a first local edit on Windows, keep writers and replacements out
    // from the worker's verification until the UI publishes or rejects it.
    #[cfg(windows)]
    pub(super) source_guard: Option<PatternReadGuard>,
}
pub(super) enum MarkerJob {
    Prepare {
        document: DocumentId,
        revision: Revision,
        command: Dispatch,
        rx: mpsc::Receiver<Result<Prepared, String>>,
    },
    Edit {
        document: DocumentId,
        selection: EditSelection,
        rx: mpsc::Receiver<Result<EditDone, String>>,
    },
    Refresh {
        document: DocumentId,
        revision: Revision,
        rx: mpsc::Receiver<Result<tak_core::view_data::ViewData, String>>,
    },
}

/// Replacement marker points, or a worker closure that makes them from its source.
pub(super) enum ReconstructSource {
    Input(ReconstructInput),
    Worker(Box<dyn FnOnce(&AtomicBool) -> Result<ReconstructInput, ReconstructRefusal> + Send>),
}

impl ReconstructSource {
    pub(super) fn worker(
        make: impl FnOnce(&AtomicBool) -> Result<ReconstructInput, ReconstructRefusal> + Send + 'static,
    ) -> Self {
        Self::Worker(Box::new(make))
    }
}

impl From<ReconstructInput> for ReconstructSource {
    fn from(input: ReconstructInput) -> Self { Self::Input(input) }
}

impl From<PathBuf> for ReconstructSource {
    fn from(path: PathBuf) -> Self {
        Self::worker(move |cancelled| tak_core::edit::read_reconstruct_input(&path, cancelled))
    }
}

/// Replacement marker points from the saved file's first points: whether a source can make them, and how.
#[derive(Clone, Copy)]
pub(in crate::app) struct ReconstructPoints {
    /// Memory only; no file read and no copy of samples.
    pub(in crate::app) available: fn(&ViewData) -> bool,
    /// Run on a worker after the question is answered.
    pub(in crate::app) load: fn(&EditDocument, &AtomicBool) -> Result<ReconstructInput, ReconstructRefusal>,
}

/// Replacement points from the compact first points kept by the open file.
pub(in crate::app) fn reconstruct_points() -> ReconstructPoints {
    ReconstructPoints { available: has_first_points, load: load_first_points }
}

fn has_first_points(data: &ViewData) -> bool { data.first_points.is_some() }

fn load_first_points(document: &EditDocument, cancelled: &AtomicBool) -> Result<ReconstructInput, ReconstructRefusal> {
    let path = document.save_path().unwrap_or(document.source_path());
    match tak_core::takm::first_points(path, cancelled) {
        Ok(Some((input, _))) => Ok(input),
        Ok(None) => Err(ReconstructRefusal::UnsupportedOpen),
        Err(_) if cancelled.load(Ordering::Acquire) => Err(ReconstructRefusal::Cancelled),
        Err(error) => Err(ReconstructRefusal::RawRead(error.to_string())),
    }
}

/// The words are in core, the same for a server file.
pub(super) fn edit_error(error: EditError) -> String { error.to_string() }

pub(in crate::app) fn trace_timing(label: &str, start: Instant) {
    if std::env::var_os("TAK_EDIT_TIMING").is_some() {
        eprintln!(
            "marker timing · {label} · {:.2} ms",
            crate::platform::bench_timing::ms_since(start)
        );
    }
}

/// Frame runs an edit left out: short text for the status line and every line for its hover.
fn left_out<'a>(snapshot: &DocumentSnapshot, skips: impl Iterator<Item = (&'a tak_core::tak::Uid, u32, u32, &'a str)>) -> (String, String) {
    let parts: Vec<_> = skips.map(|(uid, first, last, reason)| tak_core::edit::LeftOut {
        name: snapshot.track(uid).map_or("", |t| t.name.as_str()),
        frames: Some((first, last)),
        reason: edit_reason(reason),
    }).collect();
    tak_core::edit::left_out_text(&parts, "구간")
}

/// The patch, its status line, and the hover text (what was left out, line by line).
pub(super) fn run_marker_command(
    snapshot: &DocumentSnapshot,
    session: &PreparedSession,
    command: MarkerCommand,
    timing: Option<&edit_bench::Timing>,
    prepared_pattern: Option<&PreparedPattern>,
) -> Result<(Option<EditPatch>, String, String), String> {
    match command {
        MarkerCommand::Definition { key, action, selection } => {
            let patch = snapshot.edit_definition(key, action, selection).map_err(edit_error)?;
            let message = patch.result.message.clone();
            Ok((Some(patch), message, String::new()))
        }
        MarkerCommand::Merge { up, upper, range, selection } => {
            let editor = LabelEditor::with_creation_streams(&session.creation);
            let patch = tak_core::edit::label::merge_tracks(&editor, snapshot, selection, upper, range, up).map_err(edit_error)?;
            let message = patch.result.message.clone();
            Ok((Some(patch), message, String::new()))
        }
        MarkerCommand::Delete(request) => {
            let outcome = delete_samples(snapshot, &request).map_err(edit_error)?;
            Ok((outcome.patch, outcome.result.message, String::new()))
        }
        MarkerCommand::Additional { request, name, new_set } => {
            let patch = LabelEditor::with_creation_streams(&session.creation)
                .add_additional_in(snapshot, &request, &name, new_set.as_deref()).map_err(edit_error)?;
            let message = patch.result.message.clone();
            Ok((Some(patch), message, String::new()))
        }
        MarkerCommand::Label { request, keep_armed } => {
            let mut outcome = LabelEditor::with_creation_streams(&session.creation)
                .label_with_outcome(snapshot, &request)
                .map_err(|error| match error {
                    EditError::AmbiguousLabel => "마커가 여러 개여서 라벨을 붙일 수 없어요.".into(),
                    other => edit_error(other),
                })?;
            if let Some(patch) = outcome.patch.as_mut().filter(|_| keep_armed) {
                patch.selection_after.armed_label = patch.selection_before.armed_label;
            }
            let message = outcome
                .patch
                .as_ref()
                .map(|p| p.result.message.clone())
                .unwrap_or_else(|| {
                    if outcome.already_assigned {
                        "Label already set".into()
                    } else {
                        "선택한 범위에 바꿀 점이 없어요.".into()
                    }
                });
            Ok((outcome.patch, message, String::new()))
        }
        MarkerCommand::Unlabel(request) => {
            let proof = session.creation.verify(snapshot).map_err(edit_error)?;
            let outcome = LabelEditor::with_creation(&proof)
                .unlabel_with_outcome(snapshot, &request)
                .map_err(edit_error)?;
            let (short, full) = tak_core::edit::label::skipped_tracks_text(snapshot, &outcome.skipped);
            let message = outcome.patch.as_ref().map(|p| p.result.message.clone())
                .unwrap_or_else(|| format!("Unlabel · 0 tracks · {} skipped{short}", outcome.skipped.len()));
            Ok((outcome.patch, message, full))
        }
        MarkerCommand::Fill {
            method,
            scope,
            range,
            max_gap,
            selection,
        } => {
            let request =
                FillRequest::for_scope(snapshot, method, scope, range, max_gap, selection)
                    .map_err(edit_error)?;
            let mut profile = timing.map(|_| tak_core::edit::fill::pattern::Profile::default());
            let outcome = NumericalFill
                .fill_with_preparation(snapshot, &request, prepared_pattern, profile.as_mut(), |begin| {
                    mark(timing, if begin { Stamp::CalculationEnd } else { Stamp::PatchEnd });
                })
                .map_err(edit_error)?;
            if let Some(timing) = timing {
                let mut timing = timing.lock().unwrap();
                timing.fill_result(&outcome.result);
                timing.pattern_profile = profile;
            }
            let mut message = if outcome.patch.is_none() && method != FillMethod::PatternBased {
                format!(
                    "Fill · 채울 수 있는 빈 구간이 없어요. · {} skipped",
                    outcome.result.skipped
                )
            } else {
                outcome.result.message.clone()
            };
            let (short, full) = left_out(snapshot, outcome.skipped.iter().map(|s| (&s.uid, s.first, s.last, s.reason.as_str())));
            message.push_str(&short);
            Ok((outcome.patch, message, full))
        }
        MarkerCommand::Smooth {
            scope,
            range,
            cutoff,
            rate,
            selection,
        } => {
            let request = SmoothRequest::for_scope(snapshot, scope, range, cutoff, rate, selection)
                .map_err(edit_error)?;
            let outcome = NumericalSmooth
                .smooth_detailed(snapshot, &request)
                .map_err(edit_error)?;
            let mut message = outcome.result.message.clone();
            let (short, full) = left_out(snapshot, outcome.skipped.iter().map(|s| (&s.uid, s.first, s.last, s.reason.as_str())));
            message.push_str(&short);
            Ok((outcome.patch, message, full))
        }
    }
}

fn calculate_marker_edit(
    snapshot: &DocumentSnapshot,
    session: &PreparedSession,
    data: &ViewData,
    command: MarkerCommand,
    timing: Option<&edit_bench::Timing>,
    prepared: Option<&PreparedPattern>,
    verified_hides: Option<&[SampleHide]>,
) -> Result<EditDone, String> {
    let started = Instant::now();
    mark(timing, Stamp::CalculationStart);
    let prepared = prepared.filter(|ready| ready.matches(snapshot));
    if prepared.is_some() { mark(timing, Stamp::PreparedHit); }
    let (patch, message, detail) = run_marker_command(snapshot, session, command, timing, prepared)?;
    trace_timing("edit calculation", started);
    if patch.is_none() { mark(timing, Stamp::CalculationEnd); }
    let rebuilding = Instant::now();
    let view = if let Some(patch) = &patch {
        mark(timing, Stamp::RebuildStart);
        let view = match verified_hides {
            Some(hides) => data.rebuild_verified_marker_patch(patch, hides),
            None => data.rebuild_marker_patch(patch),
        }.map_err(edit_error)?;
        mark(timing, Stamp::RebuildEnd);
        Some(view)
    } else {
        None
    };
    trace_timing("edit view rebuild", rebuilding);
    Ok(EditDone { patch, view, message, detail, live: None, prepared: None, reuse_pattern: None, #[cfg(windows)] source_guard: None })
}

pub(super) fn read_marker_input(
    path: &Path,
    data: &ViewData,
    remote: Option<crate::storage::ssh::RemoteDocument>,
    stamp: Option<&views::SourceStamp>,
    prepare_content: bool,
) -> Result<Prepared, String> {
    if let Some(remote) = remote {
        let (input, _) = remote.streams.prepare(path, remote.file_size)?;
        let mut shown = data.take.clone();
        shown.path = path.to_path_buf();
        if !input.matches_shown_take(&shown) {
            return Err("화면과 서버의 마커가 달라요. 다시 열어 주세요.".into());
        }
        let creation = Arc::new(CreationStreams::from_streams(
            remote.streams.nodes.to_vec(), remote.streams.channels.to_vec(),
        ));
        return Ok(Prepared {
            input,
            session: PreparedSession { current_version: None, creation, rescue: None },
            content: None,
        });
    }
    let _still = super::pattern::hold_writers(path);
    if let Some(handle) = &data.c3d {
        if tak_core::takm::is_takm_path(path) { check_local_edit_stamp(path, stamp)?; }
        let opened = handle.lock().map_err(|e| e.to_string())?;
        let (input, streams) = opened.prepare().map_err(|e| e.to_string())?;
        return Ok(Prepared {
            input, content: None,
            session: PreparedSession { current_version: None,
                creation: Arc::new(streams), rescue: None },
        });
    }
    let prepared = read_local_marker_input(path, data, stamp, prepare_content)?;
    validate_initial_marker_source(path, stamp, prepared.session.current_version.as_ref())?;
    Ok(prepared)
}

fn read_local_marker_input(
    path: &Path,
    data: &ViewData,
    stamp: Option<&views::SourceStamp>,
    prepare_content: bool,
) -> Result<Prepared, String> {
    let canonical = check_local_edit_stamp(path, stamp)?;
    let (input, before, rescue, content) =
        PreparedInput::read_local_edit_with_check(path, canonical, prepare_content).map_err(edit_error)?;
    if !input.matches_shown_take(&data.take) {
        return Err("화면의 마커와 원본이 달라요. 다시 열어 주세요.".into());
    }
    Ok(Prepared {
        input,
        content,
        session: PreparedSession {
            current_version: Some(before),
            creation: rescue.creation().clone(),
            rescue: Some(Arc::new(rescue)),
        },
    })
}

fn validate_initial_marker_source(
    path: &Path,
    stamp: Option<&views::SourceStamp>,
    before: Option<&FileVersion>,
) -> Result<(), String> {
    let after = FileVersion::capture(path).map_err(edit_error)?;
    if before != Some(&after) || check_local_edit_stamp(path, stamp).is_err() {
        return Err("원본을 읽는 동안 파일이 바뀌었어요. 다시 열어 주세요.".into());
    }
    Ok(())
}

impl TakViewerApp {
    /// Tests and pictures give Reconstruct a synthetic source.
    #[cfg(test)]
    pub(in crate::app) fn set_reconstruct_points(&mut self, points: ReconstructPoints) {
        self.reconstruct_points = points;
        for tab in self.layout_tabs.tabs() { self.editor_cache.borrow_mut().invalidate(tab.id); }
    }

    /// Whether this view's open document has replacement points and exact motion to edit.
    /// Memory only.
    pub(in crate::app) fn reconstruct_available_for_view(&self, view: &View) -> bool {
        if view.remote.is_some() || view.edit_document.is_none() { return false; }
        let Some(data) = view.data.as_ref() else { return false; };
        // A still, stride preview or first pose has no exact motion yet; asking then would
        // only be refused after the question is answered.
        if data.c3d.is_some() || data.is_preview() || data.is_first_pose() { return false; }
        (self.reconstruct_points.available)(data)
    }

    /// Whether the active view of `slot` has replacement points.
    pub(in crate::app) fn reconstruct_available(&self, slot: usize) -> bool {
        self.views.get(slot).is_some_and(|view| self.reconstruct_available_for_view(view))
    }

    pub(super) fn marker_command_block(&self, slot: usize, allow_capture: bool) -> Option<&'static str> {
        if self.views[slot].path().is_some_and(|path| self.recording_file_busy(path)) { return Some(history::watch::delete::BUSY); }
        if self.views[slot].path().is_some_and(|path| self.progress_writing(path)) {
            return Some("진행 상태 저장이 끝난 뒤 편집해 주세요.");
        }
        let view = &self.views[slot];
        if view.is_ssh_preview() { return Some("전체 마커를 읽은 뒤 편집해 주세요."); }
        if view.edit_document.is_none() || view.data.is_none() {
            return Some("이 파일은 편집할 수 없어요.");
        }
        if view.edit_refresh.is_some() { return Some(PATTERN_REFRESH); }
        if (self.no_persist && !(self.remote.write_probe && view.remote.is_some()) && !allow_capture)
            || self.asking()
            || self.hold.is_some()
            || self.comment_edit.is_some()
            || view.remote_loading.is_some()
            || view.loading.is_some()
            || view.waiting_shared_path().is_some()
            || self.marker_job_running(slot)
            || self.remote_saving(slot)
        {
            return Some("지금은 마커를 편집할 수 없어요.");
        }
        if view.analog_rx.is_some() || view.data.as_ref().is_some_and(|data| data.analog_pending) {
            return Some("파일을 읽는 중이에요. 잠시 뒤 다시 해 주세요.");
        }
        None
    }

    pub(super) fn sync_marker_command_view(&mut self, slot: usize) {
        self.views[slot].sync_shared();
        // A shared tab can become editable before the first panel paint. Bind
        // its UI now so the next poll cannot retire the newly queued command.
        if self.marker_ui[slot].file_id != self.views[slot].file_id
            && self.views[slot].data.as_ref().is_some_and(|data| data.c3d.is_some()) {
            self.refresh_marker_ui(slot);
        }
    }

    pub(super) fn start_marker_command(&mut self, ctx: &egui::Context, slot: usize, command: MarkerCommand) {
        let (command, ticket) = Dispatch::new(self, slot, command);
        self.sync_marker_command_view(slot);
        let now = ctx.input(|i| i.time);
        let is_label = matches!(*command, MarkerCommand::Label { .. } | MarkerCommand::Additional { .. });
        let benchmark = self.edit_benchmark.as_ref().filter(|_| {
            matches!(*command, MarkerCommand::Fill { .. }) && self.edit_benchmark_view(slot)
        });
        let allow_capture = (is_label && self.label_shot_in_progress(slot)) || benchmark.is_some();
        if let Some(reason) = self.marker_command_block(slot, allow_capture) {
            self.action_log.edit_result(ticket, "refused", Some(reason));
            self.takm_note = Some((reason.into(), now));
            return;
        }
        let view = &self.views[slot];
        let Some(document) = view.edit_document.clone() else {
            self.action_log.edit_result(ticket, "failed", Some("document unavailable"));
            return;
        };
        self.marker_ui[slot].detached_job_selection = false;
        let Some(data) = view.data.clone() else {
            self.action_log.edit_result(ticket, "failed", Some("missing markers"));
            return;
        };
        let Ok(doc) = document.lock() else {
            self.action_log.edit_result(ticket, "failed", Some("document unavailable"));
            return;
        };
        self.marker_ui[slot].edit_ticket = ticket;
        let (id, revision, loaded) = (doc.id(), doc.revision(), doc.snapshot().is_loaded());
        let path = doc.source_path().to_path_buf();
        let worker_doc = doc.clone();
        drop(doc);
        let key = PatternKey {
            file: view.file_id, document: id, revision,
            hides: benchmark.map_or_else(Vec::new, |bench| bench.hides.to_vec()),
        };
        let ready = if command.is_pattern_fill() {
            self.pattern_cache.take(&key)
        } else {
            self.pattern_cache.clear();
            None
        };
        if loaded {
            let solve = ready.map(|ready| {
                drop_later(ready.raw);
                (key, ready.solve)
            });
            self.start_prepared_command(ctx, slot, id, command, solve);
            return;
        }
        let remote = view.remote.as_ref().and_then(|location| self.remote.manager.documents.get(location)).cloned();
        if view.remote.is_some() && remote.is_none() {
            self.marker_ui[slot].fail_edit(&self.action_log, "remote document unavailable");
            drop_later(ready);
            self.takm_note=Some(("서버 편집 자료가 없어요. SSH 목록에서 파일을 다시 열어 주세요.".into(),now));
            return;
        }
        let stamp = view.source_stamp.clone();
        if command.is_pattern_fill() && remote.is_none() && data.c3d.is_none() {
            let selection = command.selection().clone();
            let benchmark = benchmark.cloned();
            if ready.is_none() {
                self.takm_note = Some(("Getting markers ready…".into(), now));
            }
            let wake = ctx.clone();
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let timing = benchmark.as_ref().map(|bench| &bench.timing);
                let result = (|| {
                    #[cfg(windows)]
                    let wsl_stamp = ready.as_ref()
                        .filter(|ready| is_wsl_share(&path)
                            && ready.raw.as_ref().is_some_and(|raw| raw.content.is_some()))
                        .and_then(|ready| ready.source.as_ref())
                        .filter(|source| source.changed.0 > 0)
                        .cloned();
                    #[cfg(not(windows))]
                    let wsl_stamp: Option<NativeEditStamp> = None;
                    // On Windows the source guard below already keeps writers out.
                    #[cfg(not(windows))]
                    let _still = super::pattern::hold_writers(&path);
                    #[cfg(windows)]
                    let mut source_guard = if wsl_stamp.is_none() {
                        Some(open_pattern_source(&path, timing, false)?)
                    } else {
                        None
                    };
                    let (raw, warmed, verified) = if let Some(WarmPattern {
                        raw: Some(raw), source, verified_view, solve, ..
                    }) = ready {
                        let verified = verified_view.ptr_eq(&Arc::downgrade(&data));
                        (raw, Some((source, solve)), verified)
                    } else {
                        let started = Instant::now();
                        mark(timing, Stamp::PrepareStart);
                        let mut raw = read_local_marker_input(&path, &data, stamp.as_ref(), false)?;
                        trace_timing("prepare read", started);
                        mark(timing, Stamp::PrepareReadEnd);
                        if let Some(bench) = benchmark.as_ref().filter(|bench| !bench.hides.is_empty()) {
                            raw.input = raw.input.with_benchmark_sample_hides(&bench.hides).map_err(edit_error)?;
                        }
                        (raw, None, true)
                    };
                    let mut document = worker_doc;
                    document.install_prepared(revision, raw.input).map_err(edit_error)?;
                    let verified_hides = verified.then(|| benchmark.as_ref().map_or(&[][..], |bench| &bench.hides));
                    let mut done = std::thread::scope(|scope| {
                        #[cfg(windows)]
                        let wsl_open = wsl_stamp.as_ref().map(|expected| {
                            let path = &path;
                            let opening = scope.spawn(move || {
                                let guard = open_pattern_source(path, timing, true)?;
                                mark(timing, Stamp::PrepareStart);
                                expected.check_wsl(NativeEditStamp::from_file(&guard.source))?;
                                mark(timing, Stamp::PrepareReadEnd);
                                mark(timing, Stamp::PrepareEnd);
                                Ok::<_, String>(guard)
                            });
                            (expected, opening)
                        });
                        let validation = wsl_stamp.is_none().then(|| scope.spawn(|| {
                            let started = Instant::now();
                            let expected = raw.session.current_version.as_ref();
                            let checked = if let Some((source, _)) = &warmed {
                                mark(timing, Stamp::PrepareStart);
                                let verified = validate_prepared_marker_source(
                                    &path, stamp.as_ref(), source.as_ref(), expected, raw.content.as_ref(),
                                );
                                mark(timing, Stamp::PrepareReadEnd);
                                verified
                            } else {
                                validate_initial_marker_source(&path, stamp.as_ref(), expected)
                            };
                            trace_timing("prepare source recheck", started);
                            mark(timing, Stamp::PrepareEnd);
                            checked
                        }));
                        let calculated = calculate_marker_edit(
                            &document.snapshot(), &raw.session, &data, command.into_command(), timing,
                            warmed.as_ref().map(|(_, solve)| &solve.input),
                            verified_hides,
                        );
                        if let Some(validation) = validation {
                            validation.join().map_err(|_| "원본 확인이 중단됐어요.".to_owned())??;
                        }
                        #[cfg(windows)]
                        if let Some((source, opening)) = wsl_open {
                            source_guard = Some(opening.join().map_err(|_| "원본 확인이 중단됐어요.".to_owned())??);
                            mark(timing, Stamp::SourceRecheckStart);
                            source.check_wsl(NativeEditStamp::capture_wsl(&path))?;
                            mark(timing, Stamp::SourceRecheckEnd);
                        }
                        calculated
                    })?;
                    done.reuse_pattern = warmed.map(|(_, solve)| (key, solve));
                    #[cfg(windows)]
                    { done.source_guard = source_guard; }
                    done.prepared = Some((document, raw.session));
                    Ok::<_, String>(done)
                })();
                let _ = tx.send(result);
                wake.request_repaint();
            });
            self.marker_ui[slot].job = Some(MarkerJob::Edit { document: id, selection, rx });
            return;
        }
        let benchmark = benchmark.cloned();
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            let timing = benchmark.as_ref().map(|bench| &bench.timing);
            mark(timing, Stamp::PrepareStart);
            let result = read_marker_input(&path, &data, remote, stamp.as_ref(), false);
            trace_timing("prepare", started);
            mark(timing, Stamp::PrepareReadEnd);
            let result = result.and_then(|mut prepared| {
                if let Some(bench) = benchmark.as_ref().filter(|bench| !bench.hides.is_empty()) {
                    prepared.input = prepared.input.with_benchmark_sample_hides(&bench.hides).map_err(edit_error)?;
                }
                Ok(prepared)
            });
            mark(timing, Stamp::PrepareEnd);
            let _ = tx.send(result);
            wake.request_repaint();
        });
        self.marker_ui[slot].job = Some(MarkerJob::Prepare {
            document: id,
            revision,
            command,
            rx,
        });
        self.takm_note = Some(("Getting markers ready…".into(), now));
    }

    /// Start the marker replacement on a worker. No menu or CLI command;
    /// the caller supplies the replacement input or a worker closure that makes it.
    pub(super) fn start_marker_reconstruct(&mut self, ctx: &egui::Context, slot: usize, source: impl Into<ReconstructSource>) {
        let now = ctx.input(|i| i.time);
        self.sync_marker_command_view(slot);
        if let Some(reason) = self.marker_command_block(slot, false) {
            self.takm_note = Some((reason.into(), now));
            return;
        }
        let view = &self.views[slot];
        if view.remote.is_some() || view.data.as_ref().is_some_and(|data| data.c3d.is_some()) {
            self.takm_note = Some(("이 파일의 마커는 원본으로 되돌릴 수 없어요.".into(), now));
            return;
        }
        let Some(document) = view.edit_document.clone() else { return; };
        let Some(data) = view.data.clone() else { return; };
        let stamp = view.source_stamp.clone();
        let Ok(doc) = document.lock() else { return; };
        let (id, loaded) = (doc.id(), doc.snapshot().is_loaded());
        let path = doc.source_path().to_path_buf();
        let worker_doc = doc.clone();
        drop(doc);
        let loaded_creation = if loaded {
            let Some(session) = self.marker_sessions.get(&id) else {
                self.takm_note = Some(("원본 편집 정보를 찾을 수 없어요. 다시 열어 주세요.".into(), now));
                return;
            };
            Some(session.creation.clone())
        } else {
            None
        };
        let source = source.into();
        let selection = self.views[slot].edit_selection_state();
        let worker_selection = selection.clone();
        let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.marker_ui[slot].detached_job_selection = false;
        self.marker_ui[slot].reconstruct_cancel = Some(cancelled.clone());
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<EditDone, String> {
                let (snapshot, creation, prepared) = match loaded_creation {
                    Some(creation) => (worker_doc.snapshot(), creation, None),
                    None => {
                        let prepared = read_marker_input(&path, &data, None, stamp.as_ref(), false)?;
                        let mut temp = worker_doc.clone();
                        let expected = temp.revision();
                        temp.install_prepared(expected, prepared.input).map_err(edit_error)?;
                        let creation = prepared.session.creation.clone();
                        (temp.snapshot(), creation, Some((temp, prepared.session)))
                    }
                };
                let input = match source {
                    ReconstructSource::Input(input) => input,
                    ReconstructSource::Worker(make) => make(cancelled.as_ref()).map_err(|refusal| refusal.to_string())?,
                };
                let outcome = tak_core::edit::reconstruct::reconstruct_with_selection(
                    &snapshot, &input, &creation, worker_selection, &cancelled,
                ).map_err(|refusal| refusal.to_string())?;
                let (patch, view, message) = if let Some(patch) = outcome.patch {
                    let view = data.rebuild_marker_patch(&patch).map_err(edit_error)?;
                    (Some(patch), Some(view), "Reconstructed · Ctrl+Z".to_owned())
                } else {
                    (None, None, outcome.result.message)
                };
                Ok(EditDone { patch, view, message, detail: String::new(),
                    live: None, prepared, reuse_pattern: None, #[cfg(windows)] source_guard: None })
            })();
            let _ = tx.send(result);
            wake.request_repaint();
        });
        self.marker_ui[slot].job = Some(MarkerJob::Edit { document: id, selection, rx });
        self.takm_note = Some(("원본 마커를 읽는 중이에요…".into(), now));
    }

    fn start_prepared_command(
        &mut self,
        ctx: &egui::Context,
        slot: usize,
        id: DocumentId,
        command: Dispatch,
        prepared_pattern: Option<(PatternKey, PreparedSolve)>,
    ) {
        let Some(session) = self.marker_sessions.get(&id).cloned() else {
            self.marker_ui[slot].fail_edit(&self.action_log, "missing edit session");
            drop_later(prepared_pattern);
            self.takm_note = Some((
                "원본 편집 정보를 찾을 수 없어요. 다시 열어 주세요.".into(),
                ctx.input(|i| i.time),
            ));
            return;
        };
        let view = &self.views[slot];
        let Some(snapshot) = view
            .edit_document
            .as_ref()
            .and_then(|d| d.lock().ok().map(|d| d.snapshot()))
        else {
            self.marker_ui[slot].fail_edit(&self.action_log, "snapshot unavailable");
            drop_later(prepared_pattern);
            return;
        };
        let Some(data) = view.data.clone() else {
            self.marker_ui[slot].fail_edit(&self.action_log, "missing markers");
            drop_later(prepared_pattern);
            return;
        };
        let selection = command.selection().clone();
        let timing = self.edit_benchmark.as_ref().filter(|_| {
            matches!(*command, MarkerCommand::Fill { .. }) && self.edit_benchmark_view(slot)
        }).map(|bench| bench.timing.clone());
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let result = calculate_marker_edit(
                &snapshot, &session, &data, command.into_command(), timing.as_ref(),
                prepared_pattern.as_ref().map(|(_, ready)| &ready.input),
                None,
            ).map(|mut done| {
                done.reuse_pattern = prepared_pattern;
                done
            });
            let _ = tx.send(result);
            wake.request_repaint();
        });
        self.marker_ui[slot].job = Some(MarkerJob::Edit {
            document: id,
            selection,
            rx,
        });
    }

    pub(in crate::app) fn poll_marker_jobs(&mut self, ctx: &egui::Context) {
        for slot in self.open_views() {
            if self.marker_ui[slot].file_id != self.views[slot].file_id {
                self.marker_ui[slot].fail_edit(&self.action_log, "file changed");
                self.marker_ui[slot].log_discarded_saves(&self.action_log);
                let old = std::mem::take(&mut self.marker_ui[slot]);
                self.marker_ui[slot].file_id = self.views[slot].file_id;
                drop_later(Some(old));
            }
            let Some(job) = self.marker_ui[slot].job.take() else {
                self.marker_ui[slot].reconstruct_cancel = None;
                self.start_marker_refresh(ctx, slot);
                continue;
            };
            match job {
                MarkerJob::Prepare {
                    document,
                    revision,
                    command,
                    rx,
                } => match rx.try_recv() {
                    Err(mpsc::TryRecvError::Empty) => {
                        self.marker_ui[slot].job = Some(MarkerJob::Prepare {
                            document,
                            revision,
                            command,
                            rx,
                        })
                    }
                    Err(_) => {
                        self.takm_note =
                            Some(("편집 자료 준비가 중단됐어요.".into(), ctx.input(|i| i.time)))
                    }
                    Ok(Err(reason)) => {
                        self.action_log.edit_result(self.marker_ui[slot].edit_ticket.take(), "failed", Some(&reason));
                        self.takm_note = Some((reason, ctx.input(|i| i.time)));
                    }
                    Ok(Ok(prepared)) => {
                        let same = self.views[slot].edit_document.as_ref().is_some_and(|s| {
                            s.lock()
                                .ok()
                                .is_some_and(|d| d.id() == document && d.revision() == revision && !d.snapshot().is_loaded())
                        });
                        if !same || (!self.marker_ui[slot].detached_job_selection
                            && self.views[slot].edit_selection_state() != *command.selection())
                        {
                            drop_later(Some(prepared));
                            self.marker_ui[slot].fail_edit(&self.action_log, "selection or file changed");
                            self.takm_note = Some((
                                "선택이나 파일이 바뀌어 편집을 취소했어요.".into(),
                                ctx.input(|i| i.time),
                            ));
                            continue;
                        }
                        let installed = self.views[slot]
                            .edit_document
                            .as_ref()
                            .unwrap()
                            .lock()
                            .map_err(|_| "편집 문서를 열 수 없어요.".to_owned())
                            .and_then(|mut d| d.install_prepared(revision, prepared.input).map_err(edit_error));
                        if let Err(reason) = installed {
                            self.action_log.edit_result(self.marker_ui[slot].edit_ticket.take(), "failed", Some(&reason));
                            self.takm_note = Some((reason, ctx.input(|i| i.time)));
                            continue;
                        }
                        mark(self.edit_bench_timing(slot), Stamp::PrepareInstalled);
                        self.marker_sessions.insert(document, prepared.session);
                        self.start_prepared_command(ctx, slot, document, command, None);
                    }
                },
                MarkerJob::Edit {
                    document,
                    selection,
                    rx,
                } => match rx.try_recv() {
                    Err(mpsc::TryRecvError::Empty) => {
                        self.marker_ui[slot].job = Some(MarkerJob::Edit {
                            document,
                            selection,
                            rx,
                        })
                    }
                    Err(_) => {
                        self.takm_note =
                            Some(("마커 편집이 중단됐어요.".into(), ctx.input(|i| i.time)))
                    }
                    Ok(Err(reason)) => {
                        self.action_log.edit_result(self.marker_ui[slot].edit_ticket.take(), "refused", Some(&reason));
                        self.takm_note = Some((reason, ctx.input(|i| i.time)));
                    }
                    Ok(Ok(mut done)) => {
                        let same = self.views[slot]
                            .edit_document
                            .as_ref()
                            .is_some_and(|s| s.lock().ok().is_some_and(|d| d.id() == document));
                        if !same || (!self.marker_ui[slot].detached_job_selection
                            && self.views[slot].edit_selection_state() != selection) {
                            drop_later(Some(done));
                            self.marker_ui[slot].fail_edit(&self.action_log, "selection or file changed");
                            self.takm_note = Some((
                                "선택이나 파일이 바뀌어 편집을 취소했어요.".into(),
                                ctx.input(|i| i.time),
                            ));
                            continue;
                        }
                        if let Some((prepared, session)) = done.prepared.take() {
                            let mut current = self.views[slot].edit_document.as_ref()
                                .and_then(|doc| doc.lock().ok());
                            let matches = current.as_ref().is_some_and(|doc| {
                                doc.id() == document && doc.revision() == prepared.revision()
                                    && !doc.snapshot().is_loaded()
                            });
                            if !matches {
                                drop_later(Some((prepared, session, done)));
                                self.marker_ui[slot].fail_edit(&self.action_log, "revision changed");
                                continue;
                            }
                            **current.as_mut().expect("matching document is locked") = prepared;
                            drop(current);
                            self.marker_sessions.insert(document, session);
                        }
                        let retained_selection = self.marker_ui[slot].detached_job_selection
                            .then(|| self.views[slot].edit_selection_state());
                        let changed = done.patch.is_some();
                        let proof = done.patch.as_ref().filter(|_| self.action_log.on()).map(|p| (p.changes.clone(), p.after_snapshot()));
                        if let Some(patch) = done.patch {
                            let added = patch.selection_after.armed_label.filter(|key| {
                                retained_selection.is_none() && patch.before_snapshot().label(key).is_none()
                                    && patch.after_snapshot().label(key).is_some()
                            });
                            mark(self.edit_bench_timing(slot), Stamp::CommitStart);
                            let patch = Arc::new(patch);
                            let committed = if let Some(ticket) = self.marker_ui[slot].edit_ticket.clone() {
                                self.with_result(&ticket, |app| app.commit_marker_edit_from(slot, patch, done.live.is_some()))
                            } else {
                                self.commit_marker_edit_from(slot, patch, done.live.is_some())
                            };
                            match committed {
                                Ok(()) => {
                                    mark(self.edit_bench_timing(slot), Stamp::CommitEnd);
                                    self.keep_rest_of_source(document);
                                    if let Some(selection) = retained_selection {
                                        self.views[slot].edit_selection = Some(selection);
                                    }
                                    if let Some(view) = done.view {
                                        if let Err(error) = self.publish_marker_view(slot, view) {
                                            self.marker_ui[slot].fail_edit(&self.action_log, "publish failed");
                                            drop_later(done.reuse_pattern);
                                            self.takm_note =
                                                Some((edit_error(error), ctx.input(|i| i.time)));
                                            continue;
                                        }
                                        if let Some(target) = added {
                                            self.reveal_additional(slot, target);
                                        }
                                        mark(self.edit_bench_timing(slot), Stamp::PublishEnd);
                                    }
                                }
                                Err(error) => {
                                    self.marker_ui[slot].fail_edit(&self.action_log, "commit failed");
                                    drop_later(done.view);
                                    drop_later(done.reuse_pattern);
                                    self.takm_note =
                                        Some((edit_error(error), ctx.input(|i| i.time)));
                                    continue;
                                }
                            }
                        }
                        if let Some((key, prepared)) = done.reuse_pattern {
                            if slot == self.active && self.views[slot].file_id == key.file {
                                self.pattern_cache.clear();
                                self.pattern_cache.0 = Some((key, PatternState::Previous(prepared)));
                            } else {
                                drop_later(Some(prepared));
                            }
                        }
                        self.marker_ui[slot].detached_job_selection = false;
                        let request = self.marker_ui[slot].edit_ticket.take();
                        if let Some((_, Err(_))) = &done.live {
                            // The reply can quote the submitted rows. The caller already has it.
                            self.action_log.edit_result(request, "refused", Some("batch refused"));
                        } else {
                            self.action_log.edit_outcome(request, "accepted", None, Some(changed), proof);
                        }
                        if let Some((ticket, receipt)) = done.live {
                            ticket.finish(receipt);
                            if done.message.is_empty() { continue; }
                        }
                        self.note_detail = (!done.detail.is_empty()).then(|| (done.message.clone(), done.detail));
                        self.takm_note = Some((done.message, ctx.input(|i| i.time)));
                        mark(self.edit_bench_timing(slot), Stamp::Ready);
                    }
                },
                MarkerJob::Refresh {
                    document,
                    revision,
                    rx,
                } => match rx.try_recv() {
                    Err(mpsc::TryRecvError::Empty) => {
                        self.marker_ui[slot].job = Some(MarkerJob::Refresh {
                            document,
                            revision,
                            rx,
                        })
                    }
                    Err(_) => {
                        self.takm_note =
                            Some(("마커 화면 갱신이 중단됐어요.".into(), ctx.input(|i| i.time)))
                    }
                    Ok(Err(reason)) => self.takm_note = Some((reason, ctx.input(|i| i.time))),
                    Ok(Ok(data)) => {
                        let same = self.views[slot].edit_document.as_ref().is_some_and(|s| {
                            s.lock()
                                .ok()
                                .is_some_and(|d| d.id() == document && d.revision() == revision)
                        });
                        if same {
                            let _ = self.publish_marker_view(slot, data);
                        } else {
                            drop_later(Some(data));
                        }
                    }
                },
            }
            if self.marker_ui[slot].job.is_none() {
                self.marker_ui[slot].reconstruct_cancel = None;
                self.marker_ui[slot].fail_edit(&self.action_log, "preparation or calculation failed");
            }
        }
    }

    fn start_marker_refresh(&mut self, ctx: &egui::Context, slot: usize) {
        self.views[slot].sync_shared();
        if self.marker_job_running(slot) || self.remote_saving(slot) { return; }
        let view = &self.views[slot];
        let Some(snapshot) = view.edit_refresh_snapshot() else {
            return;
        };
        let Some(data) = view.data.clone() else {
            return;
        };
        let (document, revision) = (snapshot.document_id(), snapshot.revision());
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let started = Instant::now();
            let result =
                data.rebuild_markers(&snapshot)
                    .map_err(edit_error);
            trace_timing("undo/redo view rebuild", started);
            let _ = tx.send(result);
            wake.request_repaint();
        });
        self.marker_ui[slot].job = Some(MarkerJob::Refresh {
            document,
            revision,
            rx,
        });
    }
}
