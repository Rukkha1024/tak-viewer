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
use tak_core::edit::{EditPatch, EditSelection};

#[derive(Clone)]
pub(in crate::app) struct PreparedSession {
    pub(super) _original_version: Option<FileVersion>,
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
impl MarkerCommand {
    fn selection(&self) -> &EditSelection {
        match self {
            Self::Label { request, .. } => &request.selection,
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
    session: PreparedSession,
    pub(super) content: Option<NativeContentCheck>,
}

pub(super) type SampleHide = (Uid, u32, u32);

pub(super) struct EditDone {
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
        command: MarkerCommand,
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

fn edit_reason(message: &str) -> &str {
    match message {
        "non-finite input" => "점 좌표에 쓸 수 없는 값이 있어요.",
        "non-finite result" => "계산한 좌표를 쓸 수 없어요.",
        "non-finite filtering result" => "계산한 좌표를 쓸 수 없어요.",
        "result exceeds float32 range" => "계산한 좌표가 너무 커요.",
        "gap not wholly inside selection" => "빈 구간 전체가 선택 범위에 들어와야 해요.",
        "gap exceeds Max. Gap Size" => "빈 구간이 Max. Gap Size보다 길어요.",
        "boundary gap has no two-sided anchors" => "빈 구간 앞과 뒤에 점이 있어야 해요.",
        "marker layout is not verified for editing" => "이 마커 기록의 형식은 편집할 수 없어요.",
        "missing spline anchors" => "빈 구간 앞과 뒤에 점이 있어야 해요.",
        "no measured marker relation for some frames" => "다른 마커로 위치를 계산할 수 없는 프레임이 있어요.",
        "fewer than three contiguous samples" => "이어진 점이 세 개 이상 있어야 해요.",
        "Selected marker is not in the active document" => "선택한 마커가 이 파일에 없어요.",
        "Select at least one marker" => "마커를 하나 이상 선택해 주세요.",
        "Target is not in the active document" => "바꿀 마커가 이 파일에 없어요.",
        "Fill Selected requires a range" => "채울 프레임 범위를 선택해 주세요.",
        "Pattern Based requires a valid frame rate" => "파일의 프레임 속도를 확인할 수 없어요.",
        "Pattern Based could not allocate observations" => "기록이 커서 채우기에 필요한 메모리를 확보할 수 없어요.",
        "Pattern Fill Everything is disabled" => "Pattern Based에서는 Fill Everything을 쓸 수 없어요.",
        "Max. Gap Size must be positive" => "Max. Gap Size에 1 이상의 정수를 써 주세요.",
        "No marker tracks selected" => "마커 줄을 선택해 주세요.",
        "Smoothing this scope requires a range" => "프레임 범위를 선택해 주세요.",
        "Require finite 0 < cutoff < sampling rate / 2" =>
            "Max. Freq는 0보다 크고 프레임 속도의 절반보다 작아야 해요.",
        "Save cancelled" => "저장을 취소했어요.",
        other => other,
    }
}

/// Also true before any edit, when only opening again helps.
pub(in crate::app) const SOURCE_CHANGED: &str = "파일을 연 뒤 원본이 바뀌었거나 옮겨졌어요. File → Save As…로 새 이름에 저장하면 편집한 내용을 모두 남길 수 있어요. 편집한 것이 없으면 다시 열어 주세요.";

pub(super) fn edit_error(error: EditError) -> String {
    match error {
        EditError::FileChangedOnDisk => SOURCE_CHANGED.into(),
        EditError::UnverifiedMarkers(count) => format!("마커 기록 {count}개를 확인할 수 없어 바꿀 수 없어요."),
        EditError::Other(message) => edit_reason(&message).to_owned(),
        EditError::NotLoaded => "파일을 먼저 열어 주세요.".into(),
        EditError::AlreadyLoaded => "이 파일은 이미 열려 있어요.".into(),
        EditError::StaleRevision | EditError::BeforeMismatch =>
            "파일이나 편집 내용이 바뀌었어요. 다시 시도해 주세요.".into(),
        EditError::WrongDocument => "이 파일에 적용할 수 없어요.".into(),
        EditError::DuplicateUid => "마커 번호가 겹쳐요.".into(),
        EditError::DuplicateLabel | EditError::AmbiguousLabel =>
            "같은 라벨이 여러 개 있어요.".into(),
        EditError::MissingDeclaration => "붙일 라벨을 찾을 수 없어요.".into(),
        EditError::InvalidRange | EditError::InvalidFrameOrder =>
            "선택한 프레임 범위를 확인해 주세요.".into(),
        EditError::UnsupportedLayout => "이 마커 기록의 형식은 편집할 수 없어요.".into(),
        EditError::NoChange => "바꿀 내용이 없어요.".into(),
    }
}

pub(in crate::app) fn trace_timing(label: &str, start: Instant) {
    if std::env::var_os("TAK_EDIT_TIMING").is_some() {
        eprintln!(
            "marker timing · {label} · {:.2} ms",
            start.elapsed().as_secs_f64() * 1000.0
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
        MarkerCommand::Label { request, keep_armed } => {
            let mut outcome = LabelEditor::with_creation_streams(&session.creation)
                .label_with_outcome(snapshot, &request)
                .map_err(|error| match error {
                    EditError::AmbiguousLabel => "마커가 여러 개여서 라벨을 붙일 수 없어요.".into(),
                    EditError::MissingDeclaration => "붙일 라벨을 찾을 수 없어요.".into(),
                    EditError::UnsupportedLayout => "이 마커 기록의 형식은 편집할 수 없어요.".into(),
                    EditError::InvalidRange => "선택한 프레임 범위를 확인해 주세요.".into(),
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
    Ok(EditDone { patch, view, message, detail, prepared: None, reuse_pattern: None, #[cfg(windows)] source_guard: None })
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
            session: PreparedSession { _original_version: None, current_version: None, creation, rescue: None },
            content: None,
        });
    }
    if let Some(handle) = &data.c3d {
        let opened = handle.lock().map_err(|e| e.to_string())?;
        let (input, streams) = opened.prepare().map_err(|e| e.to_string())?;
        return Ok(Prepared {
            input, content: None,
            session: PreparedSession { _original_version: None, current_version: None,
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
            _original_version: Some(before.clone()),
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
    pub(super) fn marker_command_block(&self, slot: usize, allow_capture: bool, legacy_notice: bool) -> Option<&'static str> {
        if self.views[slot].path().is_some_and(|path| self.progress_writing(path)) {
            return Some("진행 상태 저장이 끝난 뒤 편집해 주세요.");
        }
        let view = &self.views[slot];
        if view.is_ssh_preview() { return Some("전체 마커를 읽은 뒤 편집해 주세요."); }
        if view.edit_document.is_none() || view.data.is_none() {
            return Some("이 파일은 편집할 수 없어요.");
        }
        if view.edit_refresh.is_some() { return Some(PATTERN_REFRESH); }
        if (self.no_persist && !(self.remote_write_probe && view.remote.is_some()) && !allow_capture)
            || self.dirty_prompt.is_some()
            || self.hold.is_some()
            || self.comment_edit.is_some()
            || view.remote_loading.is_some()
            || view.loading.is_some()
            || view.waiting_shared_path().is_some()
            || self.marker_job_running(slot)
            || self.marker_saving(slot)
        {
            return Some(if legacy_notice {
                "지금은 마커를 편집할 수 없어요."
            } else {
                "지금은 마커를 편집할 수 없어요."
            });
        }
        if view.analog_rx.is_some() || view.data.as_ref().is_some_and(|data| data.analog_pending) {
            return Some(if legacy_notice {
                "파일을 읽는 중이에요. 잠시 뒤 다시 해 주세요."
            } else {
                "파일을 읽는 중이에요. 잠시 뒤 다시 해 주세요."
            });
        }
        None
    }

    pub(super) fn start_marker_command(&mut self, ctx: &egui::Context, slot: usize, command: MarkerCommand) {
        self.log_action("edit_request", match command {
            MarkerCommand::Merge { up, .. } => if up { "Merge Up" } else { "Merge Down" },
            MarkerCommand::Label { .. } => "Assign label",
            MarkerCommand::Unlabel(_) => "Unlabel",
            MarkerCommand::Delete(_) => "Remove Marker",
            MarkerCommand::Definition { .. } => "Edit Markerset",
            MarkerCommand::Fill { .. } => "Fill gaps",
            MarkerCommand::Smooth { .. } => "Smooth",
        }, || serde_json::json!({"view": slot + 1, "selection":
            crate::app::history::action_log::selection_json(&self.views[slot], &self.views[slot].selection())}));
        self.views[slot].sync_shared();
        // A shared tab can become editable before the first panel paint. Bind
        // its UI now so the next poll cannot retire the newly queued command.
        if self.marker_ui[slot].file_id != self.views[slot].file_id
            && self.views[slot].data.as_ref().is_some_and(|data| data.c3d.is_some()) {
            self.refresh_marker_ui(slot);
        }
        let now = ctx.input(|i| i.time);
        let is_label = matches!(command, MarkerCommand::Label { .. });
        let benchmark = self.edit_benchmark.as_ref().filter(|_| {
            matches!(command, MarkerCommand::Fill { .. }) && self.edit_benchmark_view(slot)
        });
        let allow_capture = (is_label && self.label_shot_in_progress(slot)) || benchmark.is_some();
        let legacy_notice = !is_label;
        if let Some(reason) = self.marker_command_block(slot, allow_capture, legacy_notice) {
            self.takm_note = Some((reason.into(), now));
            return;
        }
        let view = &self.views[slot];
        let Some(document) = view.edit_document.clone() else {
            return;
        };
        self.marker_ui[slot].detached_job_selection = false;
        let Some(data) = view.data.clone() else {
            return;
        };
        let Ok(doc) = document.lock() else { return };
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
        let remote = view.remote.as_ref().and_then(|location| self.ssh.documents.get(location)).cloned();
        if view.remote.is_some() && remote.is_none() {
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
                            &document.snapshot(), &raw.session, &data, command, timing,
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

    fn start_prepared_command(
        &mut self,
        ctx: &egui::Context,
        slot: usize,
        id: DocumentId,
        command: MarkerCommand,
        prepared_pattern: Option<(PatternKey, PreparedSolve)>,
    ) {
        let Some(session) = self.marker_sessions.get(&id).cloned() else {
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
            drop_later(prepared_pattern);
            return;
        };
        let Some(data) = view.data.clone() else {
            drop_later(prepared_pattern);
            return;
        };
        let selection = command.selection().clone();
        let timing = self.edit_benchmark.as_ref().filter(|_| {
            matches!(command, MarkerCommand::Fill { .. }) && self.edit_benchmark_view(slot)
        }).map(|bench| bench.timing.clone());
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        std::thread::spawn(move || {
            let result = calculate_marker_edit(
                &snapshot, &session, &data, command, timing.as_ref(),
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
                let old = std::mem::take(&mut self.marker_ui[slot]);
                self.marker_ui[slot].file_id = self.views[slot].file_id;
                drop_later(Some(old));
            }
            let Some(job) = self.marker_ui[slot].job.take() else {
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
                    Ok(Err(reason)) => self.takm_note = Some((reason, ctx.input(|i| i.time))),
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
                    Ok(Err(reason)) => self.takm_note = Some((reason, ctx.input(|i| i.time))),
                    Ok(Ok(mut done)) => {
                        let same = self.views[slot]
                            .edit_document
                            .as_ref()
                            .is_some_and(|s| s.lock().ok().is_some_and(|d| d.id() == document));
                        if !same || (!self.marker_ui[slot].detached_job_selection
                            && self.views[slot].edit_selection_state() != selection) {
                            drop_later(Some(done));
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
                                continue;
                            }
                            **current.as_mut().expect("matching document is locked") = prepared;
                            drop(current);
                            self.marker_sessions.insert(document, session);
                        }
                        let retained_selection = self.marker_ui[slot].detached_job_selection
                            .then(|| self.views[slot].edit_selection_state());
                        if let Some(patch) = done.patch {
                            mark(self.edit_bench_timing(slot), Stamp::CommitStart);
                            match self.commit_marker_edit(slot, Arc::new(patch)) {
                                Ok(()) => {
                                    mark(self.edit_bench_timing(slot), Stamp::CommitEnd);
                                    self.keep_rest_of_source(document);
                                    if let Some(selection) = retained_selection {
                                        self.views[slot].edit_selection = Some(selection);
                                    }
                                    if let Some(view) = done.view {
                                        if let Err(error) = self.publish_marker_view(slot, view) {
                                            drop_later(done.reuse_pattern);
                                            self.takm_note =
                                                Some((edit_error(error), ctx.input(|i| i.time)));
                                            continue;
                                        }
                                        mark(self.edit_bench_timing(slot), Stamp::PublishEnd);
                                    }
                                }
                                Err(error) => {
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
        }
    }

    fn start_marker_refresh(&mut self, ctx: &egui::Context, slot: usize) {
        self.views[slot].sync_shared();
        if self.marker_job_running(slot) || self.marker_saving(slot) { return; }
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
