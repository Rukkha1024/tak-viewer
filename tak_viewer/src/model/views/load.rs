//! Reading a file into a view: markers first, then its Comments, force plates and EMG.
use super::*;
use crate::platform::bench_timing::ms_since;
use crate::platform::work_queue::{answer, or_on_crash};
use crate::ui::graph::lanes::SpanCache;
use crate::ui::playback::BlockCache;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::PoisonError;
use tak_core::file_stamp::{self, TimedStamp};

#[cfg(test)]
fn open_tagged<T>(f: impl FnOnce() -> T) -> T {
    tak_core::tak::fast_read::read_count::scope(tak_core::tak::fast_read::read_count::Tag::Open, f)
}

#[cfg(not(test))]
#[inline(always)]
fn open_tagged<T>(f: impl FnOnce() -> T) -> T {
    f()
}

/// Messages from a background open. Initial forceplate samples wait for a 3D paint
/// of the installed markers and for all current local marker reads to finish.
pub enum LoadMsg {
    /// View data (analog still missing when `analog_pending`) and step times in ms.
    Markers(Result<(ViewData, Vec<(&'static str, f64)>), String>),
    /// Force plates / EMG, already prepared for drawing on the loading thread, and the time
    /// it took in ms.
    Analog(Result<AnalogPart, String>, f64),
}

/// Why a TAK gets no Comments, also not in a CSV: converting it to TAKM in the viewer is the way.
pub const TAK_NO_COMMENTS: &str = "TAK에는 Comment를 달 수 없어요. .takm으로 저장하면 달 수 있어요.";
pub const C3D_NO_COMMENTS: &str = "C3D에는 Comment를 달 수 없어요. 같은 촬영의 TAKM을 열면 달 수 있어요.";

/// The Comments of a file being opened, read on the loading thread right after its markers
/// were sent (so it never delays "markers on screen"): a `.takm`'s Comment tail. A TAK has none
/// (its `<stem>.comments.csv` is neither read nor written; nor is one next to a `.takm`).
pub struct CommentsLoad {
    /// Where comments of this file are saved (the `.takm` itself), or why the app may not write
    /// there (plain Korean: a TAK, `input/`, the tail could not be read).
    pub target: Result<PathBuf, String>,
    /// What the tail held (None: nothing read).
    pub parsed: Option<comments::Parsed>,
    /// `file_a` of the lines written for this file: `<name>.takm|<fixed length>` (stays the
    /// same while the tail grows). None: `name|size` as before.
    pub label: Option<String>,
}

impl CommentsLoad {
    /// Read the Comments of `path` (disk work: loading thread only).
    pub fn read(path: &Path) -> CommentsLoad {
        if !tak_core::takm::is_takm_path(path) {
            return CommentsLoad { target: Err(if tak_core::c3d::command::is_c3d(path) {
                C3D_NO_COMMENTS
            } else { TAK_NO_COMMENTS }.to_owned()), parsed: None, label: None };
        }
        let read = tak_core::takm::fixed_len(path).and_then(|len| Ok((len, tak_core::takm::read_comments(path)?)));
        match read {
            Ok((fixed_len, parsed)) => CommentsLoad {
                target: tak_core::takm::check_tail(path).map(|()| path.to_path_buf()),
                parsed: Some(parsed),
                label: Some(comments::file_label(path, fixed_len)),
            },
            Err(e) => CommentsLoad { target: Err(format!("Comment를 읽지 못해서 새로 쓰지 않아요: {e}")), parsed: None, label: None },
        }
    }
}

/// Comments (주석) of the file on screen (`tak_core::comments`) and how saving them goes.
#[derive(Default)]
pub struct CommentState {
    /// The live comments; empty until the comment file is read.
    pub list: Comments,
    /// The comment file, or why nothing is written (plain Korean). None while the file is being
    /// read: no new comment then (its id could clash with one in the file).
    pub target: Option<Result<PathBuf, String>>,
    /// Lines of the file that could not be read (status bar tip).
    pub skipped: usize,
    /// `file_a` of the lines written (`CommentsLoad::label`).
    pub label: Option<String>,
    /// Writes sent and not confirmed yet.
    pub pending: usize,
    /// Local writes submitted by this view. Unlike pending, never copied into SharedComments.
    pub pending_here: usize,
    pub pending_since: Option<Instant>,
    /// A write failed (message); stays while this file is open.
    pub failed: Option<String>,
    pub id_pool: Option<std::ops::RangeInclusive<u64>>,
    pub id_rx: Option<Receiver<Result<std::ops::RangeInclusive<u64>, String>>>,
    pub id_error: Option<String>,
    /// When the last write was confirmed (`egui` input time): "saved" for a moment.
    pub saved_at: Option<f64>,
    /// Where the comment blocks sit in this view's band strip.
    pub blocks: BlockCache,
    /// The Comment bands of this view's marker graph (floating or GRAPH pane; step 6).
    pub spans: SpanCache,
}

impl CommentState {
    pub fn queued_here(&mut self, count: usize) {
        self.pending_since.get_or_insert_with(Instant::now);
        self.pending += count;
        self.pending_here += count;
    }

    /// This many writes ended, well or not.
    pub fn settle(&mut self, count: usize) {
        self.pending = self.pending.saturating_sub(count);
        self.pending_here = self.pending_here.saturating_sub(count);
        if self.pending == 0 { self.pending_since = None; }
    }

    /// Put in what the loading thread read.
    pub fn take_load(&mut self, load: CommentsLoad) {
        let parsed = load.parsed.unwrap_or_default();
        self.list = parsed.comments();
        self.skipped = parsed.skipped + usize::from(parsed.cut);
        self.label = load.label;
        self.target = Some(load.target);
        self.id_pool = None;
        self.id_rx = None;
        self.id_error = None;
    }
}

/// Marker loads running now (all views). A file's analog part waits until this is 0, so the
/// markers of every file being opened come first.
static MARKER_LOADS: AtomicUsize = AtomicUsize::new(0);

/// Tests: one more file reads its markers until this is dropped.
#[cfg(test)]
pub struct HeldMarkers(());

#[cfg(test)]
impl HeldMarkers {
    pub fn new() -> Self {
        MARKER_LOADS.fetch_add(1, Ordering::SeqCst);
        Self(())
    }
}

#[cfg(test)]
impl Drop for HeldMarkers {
    fn drop(&mut self) { MARKER_LOADS.fetch_sub(1, Ordering::SeqCst); }
}

/// One gate per fresh marker read, shared by all views and overlays of that publication.
#[derive(Default)]
pub struct FirstPaint {
    complete: AtomicBool,
    remote_request: Option<u64>,
    local_analog: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

/// The job is only put in or taken out, so a crash of another holder leaves it whole.
impl FirstPaint {
    pub fn pending(&self) -> bool {
        !self.complete.load(Ordering::Acquire)
    }

    /// Return the SSH request to wake, once. The local reader observes the same flag.
    pub fn finish(&self) -> Option<u64> {
        if self.complete.swap(true, Ordering::AcqRel) { return None; }
        let start = self.local_analog.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(start) = start { std::thread::spawn(start); }
        self.remote_request
    }

    /// The marker worker can exit while a hidden or closed tab waits for a scene.
    fn defer_local_analog(&self, start: impl FnOnce() + Send + 'static) {
        let mut pending = self.local_analog.lock().unwrap_or_else(PoisonError::into_inner);
        if self.pending() {
            *pending = Some(Box::new(start));
        } else {
            drop(pending);
            std::thread::spawn(start);
        }
    }
}

impl Drop for FirstPaint {
    /// Also runs while a crash takes the window down, where a second panic would end the program on the spot.
    fn drop(&mut self) {
        drop_later(self.local_analog.get_mut().unwrap_or_else(PoisonError::into_inner).take());
    }
}

/// The last part of both device workers, force plates after the first paint and EMG on demand.
/// Markers of every file come first. A cancelled load gets no answer and no wake-up. The time sent
/// covers `read` alone.
fn send_devices(
    cancel: &AtomicBool,
    sender: &Sender<LoadMsg>,
    ctx: &egui::Context,
    crashed: &str,
    read: impl FnOnce() -> Result<AnalogPart, String>,
) {
    while MARKER_LOADS.load(Ordering::SeqCst) > 0 && !cancel.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(5));
    }
    if cancel.load(Ordering::SeqCst) { return; }
    let t = Instant::now();
    let result = or_on_crash(read, || Err(crashed.to_owned()));
    answer(sender, ctx, LoadMsg::Analog(result, ms_since(t)));
}

/// A finished marker load, handed to the app (`TakViewerApp::finish_load`).
pub struct Loaded {
    pub path: PathBuf,
    pub result: Result<(ViewData, Vec<(&'static str, f64)>), String>,
    pub rx: Receiver<LoadMsg>,
}

impl View {
    /// Read markers and Comments off the UI thread. Initial forceplates wait for the
    /// marker scene. The other analog job remains deferred until a device requests it.
    pub fn start_load(&mut self, ctx: &egui::Context, path: PathBuf, restore: impl Into<Restore>) {
        self.start_local_load(ctx, path, restore.into(), false, None);
    }

    pub fn start_primary_load(&mut self, ctx: &egui::Context, path: PathBuf, restore: impl Into<Restore>, checked: Option<PathBuf>) {
        self.start_local_load(ctx, path, restore.into(), true, checked);
    }

    pub(super) fn start_local_load(&mut self, ctx: &egui::Context, path: PathBuf, restore: Restore, allow_stages: bool, checked: Option<PathBuf>) {
        self.stop_local_stages();
        if self.data.is_some() && self.loading.is_none() && self.waiting_shared.is_none() {
            self.shown_identity = Self::stamp_identity(self.source_stamp.as_ref()).or(self.shown_identity.take());
        }
        self.waiting_shared = None;
        self.set_fresh_open_candidate(None);
        self.restore.discard();
        let (tx, rx) = channel();
        let (comments_tx, comments_rx) = channel();
        let (lazy_tx, lazy_rx) = channel();
        let early = if allow_stages && tak_core::takm::is_takm_path(&path) {
            let (tx, rx) = channel();
            self.local_stages = Some(rx);
            Some(tx)
        } else { None };
        drop_later(self.lazy_job.take());
        drop_later(self.lazy_job_rx.replace(lazy_rx));
        drop_later(self.emg_rx.take());
        self.emg_requested = false;
        self.emg_failure = None;
        self.analog_fallback = None;
        drop_later(Some(std::mem::take(&mut self.analog_queue)));
        drop_later(self.analog_merge.take());
        let ctx2 = ctx.clone();
        let p = path.clone();
        #[cfg(test)]
        let slow_comments = crate::platform::work_queue::late::delay(3);
        let stamp: SourceStamp = Arc::new(Mutex::new(None));
        self.pending_source_stamp = Some(stamp.clone());
        self.load_cancel.store(true, Ordering::SeqCst);
        let cancel = Arc::new(AtomicBool::new(false));
        self.load_cancel = cancel.clone();
        let paint = Arc::new(FirstPaint::default());
        self.pending_first_paint = Some(paint.clone());
        let paint = Arc::downgrade(&paint);
        let started = Instant::now();
        MARKER_LOADS.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(move || {
            const CRASHED: &str = "읽는 중 내부 오류(panic)가 났어요.";
            let read = or_on_crash(|| {
                let identity = tak_core::takm::canonical_target(&p);
                // A link changed between Explorer admission and this read.
                if checked.as_ref().is_some_and(|before| identity.as_ref().ok() != Some(before)) {
                    return Err("파일 경로 확인이 중단됐어요.".to_owned());
                }
                // Open the packed TAKM once: observation, C3D detection and the staged reader
                // share this handle, parsed directory and first identity.
                let mut packed_file: Option<std::fs::File> = None;
                let mut packed_archive: Option<tak_core::takm::v2::Archive<'_>> = None;
                if let Ok(identity) = &identity {
                    if tak_core::takm::is_takm_path(&p) {
                        if let Ok(file) = open_tagged(|| tak_core::tak::fast_read::open_local(identity)) {
                            if let Ok(len) = file.metadata().map(|meta| meta.len()) {
                                let packed = open_tagged(|| tak_core::takm::is_packed_archive(&file, len))
                                    .map_err(|e| e.to_string())?;
                                if packed {
                                    packed_file = Some(file);
                                    let archive = open_tagged(|| {
                                        tak_core::takm::v2::Archive::open(
                                            packed_file.as_ref().expect("packed file"), len,
                                        )
                                    })
                                    .map_err(|e| e.to_string())?;
                                    packed_archive = Some(archive);
                                }
                            }
                        }
                    }
                }
                if let Ok(identity) = identity {
                    if let Ok(meta) = std::fs::metadata(&identity) {
                        let (size, modified) = file_stamp::of(&meta);
                        match (&packed_file, &packed_archive) {
                            (Some(file), Some(archive)) => tak_core::takm::actions::observe_opened(
                                &identity, (size, modified), file, archive,
                            ),
                            _ => tak_core::takm::actions::observe(&identity, (size, modified)),
                        }
                        if let Ok(mut initial) = stamp.lock() {
                            *initial = Some((identity, size, modified));
                        }
                    }
                }
                let uses_c3d = match &packed_archive {
                    Some(archive) => tak_core::c3d::uses_c3d_opened(&p, Some(archive)),
                    None => tak_core::c3d::uses_c3d(&p),
                };
                if uses_c3d {
                    let opened = tak_core::c3d::open(&p).map_err(|e| e.to_string())?;
                    let read = ms_since(started);
                    let t = Instant::now();
                    let mut data = ViewData::build(opened.take().clone());
                    data.c3d = Some(Arc::new(Mutex::new(opened)));
                    let _ = lazy_tx.send((None, None));
                    return Ok((data, vec![("C3D", read), ("view", ms_since(t))], None));
                }
                let fast = if let Some(tx) = early {
                    match (&packed_file, &packed_archive) {
                        (Some(file), Some(archive)) => {
                            local_first::read_opened(&p, file, archive, &ctx2, &cancel, tx)
                        }
                        _ => local_first::read(&p, &ctx2, &cancel, tx),
                    }
                } else {
                    tak_core::tak::fast_read::read_take_fast(&p, false)
                }.map_err(|e| e.to_string())?;
                let t = Instant::now();
                let mapping = fast.analog.as_ref().and_then(|j| j.plate_devices()).map(<[usize]>::to_vec);
                let fallback = fast.analog.as_ref().and_then(|j| j.fallback_reason()).map(str::to_owned)
                    .or_else(|| fast.fallback.is_some().then(|| "파일 구조를 안전하게 나누어 읽을 수 없어요".to_owned()));
                let (initial, lazy) = fast.analog.map(|job| { let (first, lazy) = job.split(); (Some(first), lazy) }).unwrap_or((None, None));
                let mut data = ViewData::build_with_plate_devices(fast.take, mapping)
                    .with_first_points(fast.first_points);
                data.analog_pending = initial.is_some();
                data.emg_pending = lazy.is_some();
                if let Some(reason) = &fallback { data.take.warnings.push(format!("장치를 확실히 나누지 못해 아날로그를 모두 읽어요: {reason}")); }
                let _ = lazy_tx.send((lazy, fallback));
                let mut steps = fast.times;
                steps.push(("view", ms_since(t)));
                Ok((data, steps, initial))
            }, || Err(CRASHED.to_owned()));
            MARKER_LOADS.fetch_sub(1, Ordering::SeqCst);
            let (msg, job) = match read {
                Ok((data, steps, job)) => {
                    let job = job.map(|j| (j, data.analog_target()));
                    (LoadMsg::Markers(Ok((data, steps))), job)
                }
                Err(e) => (LoadMsg::Markers(Err(e)), None),
            };
            let markers_ok = matches!(msg, LoadMsg::Markers(Ok(_)));
            let sent = answer(&tx, &ctx2, msg);
            if !sent || !markers_ok {
                return;
            }
            // The markers are on their way to the screen; now the comment file (none = nothing
            // to read). It waits for nothing else, so `--screenshot` shows the blocks too.
            let load = or_on_crash(|| CommentsLoad::read(&p), || CommentsLoad { target: Err(CRASHED.to_owned()), parsed: None, label: None });
            #[cfg(test)]
            if slow_comments { crate::platform::work_queue::late::pause(); }
            answer(&comments_tx, &ctx2, load);
            let Some((job, target)) = job else { return };
            let Some(paint) = paint.upgrade() else { return; };
            paint.defer_local_analog(move || send_devices(&cancel, &tx, &ctx2, CRASHED, || {
                let indices = job.device_indices().to_vec();
                let selective = job.plate_devices().is_some();
                job.run().map(|(analog, warning)| if selective { AnalogPart::prepare_selected(analog, warning, &target, indices, true) } else { AnalogPart::prepare(analog, warning, &target) }).map_err(|e| e.to_string())
            }));
        });
        self.loading = Some((path, rx));
        self.comments_rx = Some(comments_rx);
        self.restore = restore;
        self.open_started = Some(started);
        self.markers_ms = None;
        self.analog_ms = None;
    }

    /// Tests: like `start_load`, but no thread reads the file: the test sends the markers
    /// through `held` when it wants them to arrive.
    #[cfg(test)]
    pub fn hold_load(&mut self, path: PathBuf, restore: impl Into<Restore>) {
        self.cancel_load();
        let (tx, rx) = channel();
        self.held = Some(tx);
        self.loading = Some((path, rx));
        self.restore = restore.into();
    }

    /// Tests: the first pose or the sparse preview of a held load is ready.
    #[cfg(test)]
    pub fn hold_stage(&mut self, data: ViewData) {
        let (tx, rx) = channel();
        tx.send(if data.is_first_pose() {
            let comments = CommentsLoad { target: Err("held".into()), parsed: None, label: None };
            local_first::Stage::First(data, comments)
        } else {
            local_first::Stage::Preview(data)
        }).unwrap();
        self.local_stages = Some(rx);
        self.open_started = Some(Instant::now() - Duration::from_secs(1));
    }

    /// Stop reading (the view closes or shows another file).
    pub fn cancel_load(&mut self) {
        self.stop_local_stages();
        self.waiting_shared = None;
        self.pending_identity = None;
        self.pending_source_stamp = None;
        self.set_fresh_open_candidate(None);
        self.pending_first_paint = None;
        self.load_cancel.store(true, Ordering::SeqCst);
        self.restore.discard();
        self.remote_loading = None;
        drop_later(self.loading.take());
        drop_later(self.analog_rx.take());
        drop_later(self.lazy_job_rx.take());
        drop_later(self.lazy_job.take());
        drop_later(self.emg_rx.take());
        drop_later(self.analog_merge.take());
        drop_later(Some(std::mem::take(&mut self.analog_queue)));
        self.emg_requested = false;
        self.emg_failure = None;
        self.analog_fallback = None;
        self.comments_rx = None;
    }

    /// The markers of the file being read, once.
    pub fn poll_markers(&mut self) -> Option<Loaded> {
        let msg = match self.loading.as_ref()?.1.try_recv() {
            Ok(LoadMsg::Markers(r)) => r,
            Ok(LoadMsg::Analog(..)) | Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => Err("읽기가 중간에 끝났어요".to_owned()),
        };
        let (path, rx) = self.loading.take()?;
        if msg.is_err() {
            self.pending_source_stamp = None;
            self.pending_identity = None;
            self.pending_first_paint = None;
            self.set_fresh_open_candidate(None);
            self.restore.discard();
        }
        if !self.local_stage_shown { self.markers_ms = self.open_started.map(ms_since); }
        Some(Loaded { path, result: msg, rx })
    }

    fn stop_local_stages(&mut self) {
        drop_later(self.local_stages.take());
        self.local_stage_incomplete |= std::mem::take(&mut self.local_stage_shown);
    }

    pub fn local_stage_visible(&self) -> bool { self.local_stage_shown }

    pub(super) fn unmoved_preview(&self) -> bool { self.preview_fit == Some(self.cam) }

    pub fn local_stage_incomplete(&self) -> bool { self.local_stage_incomplete }

    /// Exact data wins when both results are ready. Keep the first installed stage
    /// through all sizing passes of its frame.
    pub fn poll_local_open(&mut self, ctx: &egui::Context, speed: f64, next_file_id: &mut usize) -> Option<(PathBuf, Result<(), String>)> {
        self.loading.as_ref()?;
        let sizing_pass = self.local_stages.is_some() && ctx.output(|out| out.num_completed_passes != 0);
        if self.local_stage_shown && sizing_pass {
            return None;
        }
        let now = ctx.input(|i| i.time);
        if let Some(Loaded { path, result, rx }) = self.poll_markers() {
            let was_staged = self.local_stage_shown;
            self.stop_local_stages();
            return Some((path, result.map(|(data, steps)| {
                if was_staged {
                    self.load_steps.extend(steps);
                    self.local_stage_incomplete = false;
                    self.first_paint = self.pending_first_paint.take().filter(|_| data.analog_pending);
                    self.analog_rx = data.analog_pending.then_some((self.file_id, rx));
                    if !data.analog_pending { self.analog_ms = self.markers_ms; }
                    self.install_shared_data(Arc::new(data));
                    self.fit_pending |= self.unmoved_preview();
                } else {
                    self.load_steps = steps;
                    *next_file_id += 1;
                    drop_later(self.show(data, rx, *next_file_id, speed, now));
                }
            })));
        }
        let stages = self.local_stages.as_ref()?;
        if sizing_pass { return None; }
        let stage = stages.try_recv().ok()?;
        match stage {
            local_first::Stage::First(data, comments) => {
                self.markers_ms = self.open_started.map(ms_since);
                self.load_steps = vec![("TAKM2 first pose", self.markers_ms.unwrap_or_default())];
                *next_file_id += 1;
                let (_tx, rx) = channel();
                drop_later(self.show(data, rx, *next_file_id, speed, now));
                self.comments.take_load(comments);
                self.local_stage_shown = true;
            }
            local_first::Stage::Preview(data) => self.install_shared_data(Arc::new(data)),
        }
        ctx.request_repaint();
        None
    }

    /// Show a freshly read file: new playback, no selection, the remembered spot if any (else
    /// framed). Returns the previous data, to be freed off the drawing thread.
    pub fn show(&mut self, data: ViewData, rx: Receiver<LoadMsg>, file_id: usize, speed: f64, now: f64) -> Option<Arc<ViewData>> {
        self.show_shared(Arc::new(data), rx, file_id, speed, now)
    }

    pub fn show_shared(&mut self, mut data: Arc<ViewData>, rx: Receiver<LoadMsg>, file_id: usize, speed: f64, now: f64) -> Option<Arc<ViewData>> {
        self.first_paint = if self.local_stages.is_some() && data.is_first_pose() {
            None
        } else {
            self.pending_first_paint.take().filter(|_| data.analog_pending)
        };
        // First visible data admits the new stamp, including staged and overlay opens.
        if let Some(stamp) = self.pending_source_stamp.take() { self.source_stamp = Some(stamp); }
        self.shown_identity = Self::stamp_identity(self.source_stamp.as_ref()).or(self.pending_identity.take());
        self.pending_identity = None;
        let mut restore = std::mem::take(&mut self.restore);
        let mut verified_restore = false;
        if let Some(candidate) = self.fresh_open_candidate.take() {
            let current = self.source_stamp.as_ref().and_then(|stamp| stamp.lock().ok().and_then(|stamp| stamp.clone()));
            // Unknown timestamps cannot prove freshness. Comparing captured values performs
            // no filesystem work on the drawing thread, including for hidden/overlay loads.
            let unchanged = candidate.stamp.as_ref().zip(current.as_ref()).is_some_and(|(old, new)| {
                let time = |stamp: &(PathBuf, u64, Option<SystemTime>)| TimedStamp::known((stamp.1, stamp.2));
                old.0 == new.0 && time(old).is_some() && time(old) == time(new)
            });
            if unchanged {
                verified_restore = true;
                drop_later(restore.edit_document.replace(candidate.document));
                // Existing undo snapshots keep this handle. Later own saves/Comment appends
                // must advance the same stamp rather than strand those snapshots on an old one.
                self.source_stamp = candidate.source_stamp;
            }
            else { drop_later(Some(candidate)); }
        }
        self.waiting_shared = None;
        self.shared_file = None;
        self.shared_generation = 0;
        self.remote = None;
        self.remote_warning = None;
        self.local_stage_incomplete = false;
        self.remote_loading = None;
        drop_later(self.emg_rx.take());
        drop_later(self.analog_merge.take());
        drop_later(Some(std::mem::take(&mut self.analog_queue)));
        self.emg_requested = false;
        self.emg_failure = None;
        let mut pb = Playback::new(data.start_frame, data.end_frame, data.take.frame_rate);
        pb.speed = speed;
        if let Some(controls) = restore.playback_controls {
            pb.restore_controls(controls, now);
        }
        self.pb = pb;
        self.cam.preset = Preset::Perspective;
        self.cam.follow = false;
        self.follow_target = None;
        self.selected.clear();
        self.selection_order.clear();
        self.primary = None;
        self.picked = restore.picked.flatten();
        self.comment_selection = restore.comment_selection.unwrap_or_default();
        if self.comment_selection.len() == 0 { if let Some(id) = self.picked { self.comment_selection.single(id); } }
        self.comment_marker_draft = false;
        self.plate = None;
        self.range = None;
        // Its own comments come from the loading thread (`poll_comments`).
        self.comments = CommentState::default();
        self.fresh = true;
        drop_later(self.anatomy.take());
        self.file_id = file_id;
        self.graph_view = Default::default();
        let mut rebuild = false;
        let restored = restore.edit_document.filter(|session| {
            let Ok(doc) = session.lock() else { return false };
            let path = &data.take.path;
            if !verified_restore && doc.source_path() != path && doc.save_path() != Some(path.as_path()) {
                return false;
            }
            match (&doc.c3d, &data.c3d) {
                (None, None) => true,
                (Some(old), Some(fresh)) if Arc::ptr_eq(old, fresh) => true,
                (Some(old), Some(fresh)) => {
                    let digest = |handle: &Arc<Mutex<tak_core::c3d::Opened>>|
                        handle.try_lock().ok().map(|o| o.disk_digest());
                    if !digest(old).zip(digest(fresh)).is_some_and(|(a,b)| a == b) { return false; }
                    let Some(view) = Arc::get_mut(&mut data) else { return false };
                    drop_later(view.c3d.replace(old.clone()));
                    // Added columns receive fresh UIDs on disk. Restore the editor's UIDs.
                    rebuild = true;
                    true
                }
                _ => false,
            }
        });
        let path = &data.take.path;
        let restored_selection = restore.edit_selection.filter(|_| restored.is_some());
        let session = restored.unwrap_or_else(|| {
            let mut doc = EditDocument::unloaded(path.clone());
            doc.c3d = data.c3d.clone();
            Arc::new(Mutex::new(doc))
        });
        self.edit_refresh = session.lock().ok().and_then(|doc| {
            // A shared handle can arrive before its overlay owner has restored
            // the editor's IDs for columns added by a split.
            let pending = doc.c3d.is_some() && data.edit_revision != Some(doc.revision());
            (doc.snapshot().is_loaded() && (pending || rebuild || doc.is_dirty() || doc.save_path().is_some_and(|saved| saved != path))).then(|| doc.revision())
        });
        drop_later(self.edit_document.replace(session));
        self.edit_selection = restored_selection;
        self.armed_label = None;
        drop_later(self.analog_rx.take());
        self.analog_rx = data.analog_pending.then_some((file_id, rx));
        if !data.analog_pending { self.analog_ms = self.markers_ms; }
        self.graph.reset();
        drop_later(Some(std::mem::replace(&mut self.filters, Arc::default())));
        drop_later(Some(std::mem::take(&mut self.plate_lanes)));
        self.labels.reset(&data);
        if let Some(anchors) = restore.list_anchors { self.labels.list_selection = anchors; }
        self.pick_warning = false;
        self.restore_link = false;
        let still = data.is_first_pose().then(|| data.preview_initial_frame()).flatten();
        let old = self.data.replace(data);
        self.preview_fit = None;
        self.fit_source = None;
        self.fit_to = FitTo::Take;
        match restore.spot {
            Some(spot) => self.apply_spot(&spot, now),
            None => self.fit_pending = true,
        }
        if let Some(selection) = self.edit_selection.clone() {
            self.apply_uid_selection(&selection);
            self.pick_warning = false;
            if self.edit_refresh.is_none() { self.edit_selection = None; }
        }
        if self.pick_warning { self.labels.list_selection = Default::default(); }
        if let Some(pick) = restore.linked_pick.filter(|pick| !self.pick_warning && pick.track.is_none_or(|uid| {
            self.primary.and_then(|i| self.data.as_ref()?.markers.get(i)).is_some_and(|m| m.uid == uid)
        })) {
            self.labels.linked_pick = pick;
            self.restore_link = false;
        }
        if let Some(range) = restore.range {
            self.range = range.map(|(a, b)| ordered_range(a, b, self.pb.first, self.pb.last));
        }
        // The layout-2 still is fixed in the archive. Keep a restored local cursor
        // for the preview and exact stages even while the still is drawn.
        self.pb.hold(if self.local_stages.is_some() && still.is_some() { Some(self.pb.frame) } else { still }, now);
        old
    }

    pub fn wait_for_remote_first_paint(&mut self, request: u64) {
        self.first_paint = Some(Arc::new(FirstPaint {
            complete: AtomicBool::new(false),
            remote_request: Some(request),
            local_analog: Mutex::new(None),
        }));
    }

    pub fn pending_first_paint(&self) -> Option<Arc<FirstPaint>> {
        if !self.data.as_ref().is_some_and(|data| !data.is_preview() && data.analog_pending) { return None; }
        self.first_paint.as_ref().filter(|paint| paint.pending()).cloned()
    }

    /// The comment file of the shown file arrived (it comes right after the markers).
    pub fn poll_comments(&mut self) {
        self.sync_shared();
        if self.loading.is_some() || self.data.is_none() {
            return;
        }
        let Some(rx) = &self.comments_rx else { return };
        #[cfg(test)]
        if crate::platform::work_queue::late::hold_comments() { return; }
        let load = match rx.try_recv() {
            Ok(load) => load,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => CommentsLoad { target: Err("Comment 읽기가 중간에 끝났어요".to_owned()), parsed: None, label: None },
        };
        self.comments_rx = None;
        self.comments.take_load(load);
        self.publish_shared_file();
    }

    /// Apply a prepared chunk without copying samples or dropping large buffers on the UI.
    /// A shared view is copied on a worker; it is never silently skipped by Arc::get_mut.
    pub fn queue_analog(&mut self, part: AnalogPart) {
        self.sync_shared();
        self.analog_queue.push(part);
        self.attach_queued_analog();
        self.publish_shared_file();
    }

    fn attach_queued_analog(&mut self) {
        let _span=crate::platform::bench_timing::span("analog.attach");
        if self.analog_merge.is_some() { return; }
        let Some(part) = self.analog_queue.pop() else { return };
        let Some(data) = self.data.as_mut() else { drop_later(Some(part)); return };
        if let Some(data) = Arc::get_mut(data) {
            drop_later(Some(data.swap_prepared(part)));
            // There are at most the two stages, never one job per frame or channel.
            self.attach_queued_analog();
        } else {
            let source = data.clone();
            let (tx, rx) = channel();
            self.analog_merge = Some(rx);
            let trace=crate::command::headless::BENCH_TRACE.load(std::sync::atomic::Ordering::Relaxed);
            std::thread::spawn(move || {
                let start=trace.then(Instant::now);
                let mut updated = source.as_ref().clone();
                let cloned=start.map_or(0.0, ms_since);
                let merge=trace.then(Instant::now);
                drop(updated.swap_prepared(part.clone()));
                let merged=merge.map_or(0.0, ms_since);
                let _ = tx.send((source, updated, part, [cloned,merged]));
            });
        }
    }

    pub fn packed_identity(&self) -> Option<(u64, [u8; 32])> {
        self.lazy_job.as_ref()?.packed_identity()
    }

    pub fn analog_work_pending(&self) -> bool {
        self.analog_rx.is_some() || self.emg_rx.is_some() || self.analog_merge.is_some() || !self.analog_queue.is_empty()
    }

    /// A save may move Channels.dat ranges. Retire only the old deferred reader and its
    /// delivery channel; loaded samples, running analog jobs and user demand stay intact.
    pub fn clear_deferred_emg_reader(&mut self) {
        let job = self.lazy_job.take();
        let receiver = self.lazy_job_rx.take();
        if job.is_some() || receiver.is_some() { drop_later(Some((job, receiver))); }
    }

    /// Own the freshly indexed post-save job without reading samples. The controller clears
    /// sibling readers and drains active jobs before installing one owner on the saver.
    /// Already loaded EMG needs no reader and is never rearmed or erased here.
    pub fn install_deferred_emg_reader(&mut self, job: tak_core::tak::fast_read::AnalogJob) {
        self.clear_deferred_emg_reader();
        if !self.data.as_ref().is_some_and(|data| data.emg_pending) {
            drop_later(Some(job));
            return;
        }
        self.lazy_job = Some(job);
        // A still-active receiver keeps its ownership; never launch a second EMG worker.
        self.emg_requested = self.emg_rx.is_some();
        self.emg_failure = None;
        // A restored clean view may have retired an old reader via cancel_load().
        if self.load_cancel.load(Ordering::SeqCst) {
            self.load_cancel = Arc::new(AtomicBool::new(false));
        }
    }

    /// A save rewrote the file, so the places this reader knew are old. The view gets the new
    /// reader, or shows why there is none.
    pub fn refresh_emg(&mut self, job: Option<tak_core::tak::fast_read::AnalogJob>, failure: Option<&str>) {
        self.clear_deferred_emg_reader();
        if let Some(job) = job { self.install_deferred_emg_reader(job); }
        if let Some(reason) = failure {
            self.emg_requested = true;
            self.emg_failure = Some(reason.to_owned());
        }
    }

    /// A visible non-forceplate header/channel/graph requests this once per shown file.
    pub fn request_emg(&mut self, ctx: &egui::Context) {
        self.sync_shared();
        if self.remote.is_some() || self.loading.is_some() { return; }
        if self.graph.request_emg && self.data.as_ref().is_some_and(|data| data.emg_pending) {
            if let Some(shared) = &self.shared_file {
                if let Ok(mut state) = shared.0.lock() {
                    if !state.emg_demand {
                        state.emg_demand = true;
                        if let Some((document, wake)) = &state.emg_wake { let _ = wake.send(*document); }
                    }
                }
            }
        }
        if let Some(rx) = &self.lazy_job_rx {
            match rx.try_recv() {
                Ok((job, fallback)) => {
                    self.lazy_job = job;
                    self.analog_fallback = fallback;
                    self.lazy_job_rx = None;
                }
                Err(TryRecvError::Disconnected) => self.lazy_job_rx = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if !self.data.as_ref().is_some_and(|d| d.emg_pending) {
            self.graph.request_emg = false;
            return;
        }
        let requested = self.graph.request_emg || self.shared_file.as_ref()
            .is_some_and(|shared| shared.0.lock().ok().is_some_and(|state| state.emg_demand));
        if !requested || self.emg_requested { return; }
        let Some(job) = self.lazy_job.take() else { return };
        if let Some(shared) = &self.shared_file {
            if let Ok(mut state) = shared.0.lock() { state.emg_demand = false; }
        }
        self.graph.request_emg = false;
        self.emg_requested = true;
        let target = self.data.as_ref().unwrap().analog_target();
        let indices = job.device_indices().to_vec();
        let (tx, rx) = channel();
        self.emg_rx = Some((self.file_id, rx));
        let wake = ctx.clone();
        let cancel = self.load_cancel.clone();
        std::thread::spawn(move || send_devices(&cancel, &tx, &wake, "EMG 읽는 중 내부 오류가 났어요.", || {
            job.run().map(|(analog, warning)| AnalogPart::prepare_selected(analog, warning, &target, indices, false)).map_err(|e| e.to_string())
        }));
    }

    /// Forceplate startup and explicitly requested EMG arrive independently.
    pub fn poll_analog(&mut self) {
        let _span=crate::platform::bench_timing::span("analog.poll");
        self.sync_shared();
        let previous_data = self.data.as_ref().map(Arc::as_ptr);
        for initial in [true, false] {
            let receiver = if initial { &mut self.analog_rx } else { &mut self.emg_rx };
            let Some((id, rx)) = receiver else { continue };
            let msg = match rx.try_recv() {
                Ok(msg) => Some(msg),
                Err(TryRecvError::Empty) => continue,
                Err(TryRecvError::Disconnected) => None,
            };
            let id = *id;
            drop_later(receiver.take());
            let (result, took) = match msg {
                Some(LoadMsg::Analog(result, took)) => (result, took),
                _ => (Err("읽기가 중간에 끝났어요".into()), 0.0),
            };
            if id != self.file_id { drop_later(Some(result)); continue; }
            self.load_steps.push((if initial { "analog" } else { "emg" }, took));
            if initial { self.analog_ms = self.open_started.map(ms_since); }
            match result {
                Ok(part) => self.queue_analog(part),
                Err(reason) => {
                    if !initial { self.emg_failure = Some(format!("EMG를 읽지 못했어요: {reason}")); }
                    if let Some(data) = &self.data {
                        self.queue_analog(AnalogPart::prepare_selected(Vec::new(), Some(format!("아날로그를 읽지 못했어요: {reason}")), &data.analog_target(), Vec::new(), initial));
                    }
                }
            }
        }
        if let Some(rx) = &self.analog_merge {
            if let Ok((source, updated, retry, timing)) = rx.try_recv() {
                crate::platform::bench_timing::background("analog.clone_worker",timing[0]);
                crate::platform::bench_timing::background("analog.merge_worker",timing[1]);
                self.analog_merge = None;
                if self.data.as_ref().is_some_and(|current| Arc::ptr_eq(current, &source)) {
                    drop_later(self.data.replace(Arc::new(updated)));
                    drop_later(Some(retry));
                } else {
                    // Marker edits/save can finish during a lazy read; merge into the latest data.
                    self.analog_queue.push(retry);
                    drop_later(Some(updated));
                }
                drop_later(Some(source));
            }
        }
        self.attach_queued_analog();
        if previous_data != self.data.as_ref().map(Arc::as_ptr) {
            self.plate = self.plate.filter(|&plate| self.data.as_ref()
                .is_some_and(|data| data.analog_pending || plate < data.plates.len()));
            self.publish_shared_file();
        }
    }

    pub fn is_first_pose(&self) -> bool {
        self.data.as_ref().is_some_and(|d| d.is_first_pose())
    }

    pub fn is_ssh_preview(&self) -> bool {
        self.data.as_ref().is_some_and(|d| d.is_preview())
    }

    pub fn preview_status(&self) -> Option<&'static str> {
        self.is_ssh_preview().then_some(if self.remote_warning.is_some() || self.local_stage_incomplete {
            "Preview · incomplete"
        } else {
            "Preview · loading full motion"
        })
    }

    pub fn preview_graph_status(&self) -> &'static str {
        if self.remote_warning.is_some() || self.local_stage_incomplete { "Full motion incomplete" } else { "Loading full motion…" }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crash_while_the_first_paint_gate_is_held_is_not_followed_by_a_second_one() {
        let gate = |job: Box<dyn FnOnce() + Send>| Arc::new(FirstPaint {
            complete: AtomicBool::new(false), remote_request: None, local_analog: Mutex::new(Some(job)),
        });
        let crash = |paint: Arc<FirstPaint>| std::thread::spawn(move || {
            let _held = paint.local_analog.lock();
            panic!("planted crash");
        }).join().is_err();
        // The last owner goes down with the crash: its waiting job is freed and never starts.
        let (started, starts) = std::sync::mpsc::channel::<()>();
        assert!(crash(gate(Box::new(move || started.send(()).unwrap()))));
        assert!(starts.recv_timeout(Duration::from_secs(60)) == Err(std::sync::mpsc::RecvTimeoutError::Disconnected));
        // Another owner lives on: the gate still opens, for the job that waits and for a later one.
        let (started, starts) = std::sync::mpsc::channel();
        let paint = gate(Box::new({ let started = started.clone(); move || started.send("waiting").unwrap() }));
        assert!(crash(paint.clone()) && paint.local_analog.is_poisoned());
        assert_eq!(paint.finish(), None);
        assert_eq!(starts.recv_timeout(Duration::from_secs(60)), Ok("waiting"));
        paint.defer_local_analog(move || started.send("later").unwrap());
        assert_eq!(starts.recv_timeout(Duration::from_secs(60)), Ok("later"));
    }

    /// One primary local packed open stays within the read budget until the still and until exact.
    #[test]
    fn local_packed_open_read_budget() {
        use tak_core::tak::fast_read::read_count::{self, Mark};
        let dir = tak_core::test_support::TempDir::new("local_read_budget");
        let tak = dir.join("packed.tak");
        std::fs::write(&tak, tak_core::sample_tak::reversed_plate_take(false)).unwrap();
        let path = tak_core::takm::convert(&tak, None).unwrap().out;
        let ctx = egui::Context::default();
        let mut view = View::default();
        let file = std::fs::File::open(&path).unwrap();
        let trace = read_count::start(&file);
        view.start_primary_load(&ctx, path.clone(), None, None);
        let deadline = Instant::now() + Duration::from_secs(60);
        let loaded = loop {
            if let Some(loaded) = view.poll_markers() { break loaded; }
            assert!(Instant::now() < deadline, "marker reader timed out");
            std::thread::sleep(Duration::from_millis(1));
        };
        // Let the Comment refresh after exact finish before stopping the trace.
        if let Some(rx) = view.comments_rx.take() {
            let _ = rx.recv_timeout(Duration::from_secs(60));
        }
        let still = trace.before(Mark::Still);
        let exact = trace.before(Mark::Exact);
        let still_tags = trace.tags_before(Mark::Still);
        let exact_tags = trace.tags_before(Mark::Exact);
        let full_tags = trace.tags();
        read_count::stop(&trace);
        assert!(loaded.result.is_ok(), "local open failed: {:?}", loaded.result.err());
        eprintln!(
            "local packed open reads: still {} {:?}; exact {} {:?}; full {:?}",
            still.reads, still_tags, exact.reads, exact_tags, full_tags
        );
        assert!(
            still.reads <= 25,
            "still reads {} (limit 25): {:?}; exact {} {:?}; full {:?}",
            still.reads, still_tags, exact.reads, exact_tags, full_tags
        );
        assert!(
            exact.reads <= 45,
            "exact reads {} (limit 45): {:?}; still {} {:?}; full {:?}",
            exact.reads, exact_tags, still.reads, still_tags, full_tags
        );
    }

    /// A good Comment appended while the local open runs must reach the view after exact motion.
    #[test]
    fn good_comment_appended_during_opening_is_not_lost() {
        use tak_core::tak::fast_read::read_count::{self, Mark};
        let dir = tak_core::test_support::TempDir::new("local_comment_during_open");
        let tak = dir.join("small.tak");
        std::fs::write(&tak, tak_core::sample_tak::sample_tak_for_label_assignments()).unwrap();
        let path = tak_core::takm::convert(&tak, None).unwrap().out;
        let fixed_len = tak_core::takm::fixed_len(&path).unwrap();
        let label = tak_core::comments::file_label(&path, fixed_len);
        let file = std::fs::File::open(&path).unwrap();
        let hook_path = path.clone();
        read_count::on_mark(&file, Mark::Still, move || {
            let event = tak_core::comments::Event {
                time: "2026-11-14T10:00:00+09:00".into(),
                kind: tak_core::comments::Kind::Add,
                id: 1,
                markers: vec!["LKNE".into()],
                start: 0,
                end: 1,
                comment_type: "Note".into(),
                text: "appended during open".into(),
                shown_a: "1".into(),
                shown_b: String::new(),
                file_a: label.clone(),
                file_b: String::new(),
                shown_c: String::new(),
                file_c: String::new(),
                operation: None,
                expected: None,
            };
            tak_core::takm::append_events(&hook_path, &[event]).unwrap();
        });
        let ctx = egui::Context::default();
        let mut view = View::default();
        view.start_primary_load(&ctx, path.clone(), None, None);
        let deadline = Instant::now() + Duration::from_secs(60);
        let loaded = loop {
            if let Some(loaded) = view.poll_markers() { break loaded; }
            assert!(Instant::now() < deadline, "marker reader timed out");
            std::thread::sleep(Duration::from_millis(1));
        };
        let (data, _) = loaded.result.expect("local open failed");
        drop_later(view.show(data, loaded.rx, 1, 1.0, 0.0));
        while view.comments_rx.is_some() {
            view.poll_comments();
            assert!(Instant::now() < deadline, "comment reader timed out");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(
            view.comments.list.list().iter().any(|comment| comment.text == "appended during open"),
            "the Comment appended after the still stage must reach the view: {:?}",
            view.comments.list.list()
        );
    }
}
