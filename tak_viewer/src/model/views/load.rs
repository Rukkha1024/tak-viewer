//! Reading a file into a view: markers first, then its Comments, force plates and EMG.
use super::*;
use crate::ui::graph::lanes::SpanCache;
use crate::ui::playback::BlockCache;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Messages from a background open. Initial forceplate samples wait for a 3D paint
/// of the installed markers and for all current local marker reads to finish.
pub enum LoadMsg {
    /// View data (analog still missing when `analog_pending`) and step times in ms.
    Markers(Result<(ViewData, Vec<(&'static str, f64)>), String>),
    /// Force plates / EMG, already prepared for drawing on the loading thread, and the time
    /// it took in ms.
    Analog(Result<AnalogPart, String>, f64),
}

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

/// One gate per fresh marker read, shared by all views and overlays of that publication.
#[derive(Default)]
pub struct FirstPaint {
    complete: AtomicBool,
    remote_request: Option<u64>,
    local_analog: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

impl FirstPaint {
    pub fn pending(&self) -> bool {
        !self.complete.load(Ordering::Acquire)
    }

    /// Return the SSH request to wake, once. The local reader observes the same flag.
    pub fn finish(&self) -> Option<u64> {
        if self.complete.swap(true, Ordering::AcqRel) { return None; }
        let start = self.local_analog.lock().unwrap().take();
        if let Some(start) = start { std::thread::spawn(start); }
        self.remote_request
    }

    /// The marker worker can exit while a hidden or closed tab waits for a scene.
    fn defer_local_analog(&self, start: impl FnOnce() + Send + 'static) {
        let mut pending = self.local_analog.lock().unwrap();
        if self.pending() {
            *pending = Some(Box::new(start));
        } else {
            drop(pending);
            std::thread::spawn(start);
        }
    }
}

impl Drop for FirstPaint {
    fn drop(&mut self) {
        drop_later(self.local_analog.get_mut().unwrap().take());
    }
}

pub fn ms_since(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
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
    pub fn start_load(&mut self, ctx: &egui::Context, path: PathBuf, restore: Option<Spot>) {
        self.start_local_load(ctx, path, restore, false);
    }

    pub fn start_primary_load(&mut self, ctx: &egui::Context, path: PathBuf, restore: Option<Spot>) {
        self.start_local_load(ctx, path, restore, true);
    }

    fn start_local_load(&mut self, ctx: &egui::Context, path: PathBuf, restore: Option<Spot>, allow_stages: bool) {
        self.stop_local_stages();
        if self.data.is_some() && self.loading.is_none() && self.waiting_shared.is_none() {
            self.shown_identity = Self::stamp_identity(self.source_stamp.as_ref()).or(self.shown_identity.take());
        }
        self.waiting_shared = None;
        self.set_fresh_open_candidate(None);
        drop_later(self.restore_edit_document.take());
        self.restore_edit_selection = None;
        self.restore_picked = None;
        self.restore_comment_selection = None;
        self.restore_list_anchors = None;
        self.restore_linked_pick = None;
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
        let stamp: SourceStamp = Arc::new(Mutex::new(None));
        self.source_stamp = Some(stamp.clone());
        self.load_cancel.store(true, Ordering::SeqCst);
        let cancel = Arc::new(AtomicBool::new(false));
        self.load_cancel = cancel.clone();
        let paint = Arc::new(FirstPaint::default());
        self.pending_first_paint = Some(paint.clone());
        let paint = Arc::downgrade(&paint);
        let started = Instant::now();
        MARKER_LOADS.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(move || {
            let panic_msg = || "읽는 중 내부 오류(panic)가 났어요.".to_owned();
            let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if let Ok(identity) = tak_core::takm::canonical_target(&p) {
                    if let Ok(meta) = std::fs::metadata(&identity) {
                        if let Ok(mut initial) = stamp.lock() {
                            *initial = Some((identity, meta.len(), meta.modified().ok()));
                        }
                    }
                }
                if tak_core::c3d::command::is_c3d(&p) {
                    let opened = tak_core::c3d::open(&p).map_err(|e| e.to_string())?;
                    let read = ms_since(started);
                    let t = Instant::now();
                    let mut data = ViewData::build(opened.take().clone());
                    data.c3d = Some(Arc::new(Mutex::new(opened)));
                    let _ = lazy_tx.send((None, None));
                    return Ok((data, vec![("C3D", read), ("view", ms_since(t))], None));
                }
                let fast = if let Some(tx) = early {
                    local_first::read(&p, &ctx2, &cancel, tx)
                } else {
                    tak_core::tak::fast_read::read_take_fast(&p, false)
                }.map_err(|e| e.to_string())?;
                let t = Instant::now();
                let mapping = fast.analog.as_ref().and_then(|j| j.plate_devices()).map(<[usize]>::to_vec);
                let fallback = fast.analog.as_ref().and_then(|j| j.fallback_reason()).map(str::to_owned)
                    .or_else(|| fast.times.iter().any(|(stage, _)| *stage == "full read (fallback)")
                        .then(|| "파일 구조를 안전하게 나누어 읽을 수 없어요".to_owned()));
                let (initial, lazy) = fast.analog.map(|job| { let (first, lazy) = job.split(); (Some(first), lazy) }).unwrap_or((None, None));
                let mut data = ViewData::build_with_plate_devices(fast.take, mapping);
                data.analog_pending = initial.is_some();
                data.emg_pending = lazy.is_some();
                if let Some(reason) = &fallback { data.take.warnings.push(format!("장치를 확실히 나누지 못해 아날로그를 모두 읽어요: {reason}")); }
                let _ = lazy_tx.send((lazy, fallback));
                let mut steps = fast.times;
                steps.push(("view", ms_since(t)));
                Ok((data, steps, initial))
            }))
            .unwrap_or_else(|_| Err(panic_msg()));
            MARKER_LOADS.fetch_sub(1, Ordering::SeqCst);
            let (msg, job) = match read {
                Ok((data, steps, job)) => {
                    let job = job.map(|j| (j, data.analog_target()));
                    (LoadMsg::Markers(Ok((data, steps))), job)
                }
                Err(e) => (LoadMsg::Markers(Err(e)), None),
            };
            let markers_ok = matches!(msg, LoadMsg::Markers(Ok(_)));
            let sent = tx.send(msg).is_ok();
            ctx2.request_repaint();
            if !sent || !markers_ok {
                return;
            }
            // The markers are on their way to the screen; now the comment file (none = nothing
            // to read). It waits for nothing else, so `--screenshot` shows the blocks too.
            let load = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| CommentsLoad::read(&p)))
                .unwrap_or_else(|_| CommentsLoad { target: Err(panic_msg()), parsed: None, label: None });
            let _ = comments_tx.send(load);
            ctx2.request_repaint();
            let Some((job, target)) = job else { return };
            let Some(paint) = paint.upgrade() else { return; };
            paint.defer_local_analog(move || {
                while MARKER_LOADS.load(Ordering::SeqCst) > 0 && !cancel.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                if cancel.load(Ordering::SeqCst) { return; }
                let t = Instant::now();
                let analog = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let indices = job.device_indices().to_vec();
                    let selective = job.plate_devices().is_some();
                    job.run().map(|(analog, warning)| if selective { AnalogPart::prepare_selected(analog, warning, &target, indices, true) } else { AnalogPart::prepare(analog, warning, &target) }).map_err(|e| e.to_string())
                }))
                .unwrap_or_else(|_| Err(panic_msg()));
                let _ = tx.send(LoadMsg::Analog(analog, ms_since(t)));
                ctx2.request_repaint();
            });
        });
        self.loading = Some((path, rx));
        self.comments_rx = Some(comments_rx);
        self.restore = restore;
        self.restore_range = None;
        self.restore_playback_controls = None;
        self.open_started = Some(started);
        self.markers_ms = None;
        self.analog_ms = None;
    }

    /// Tests: like `start_load`, but no thread reads the file: the test sends the markers
    /// through `held` when it wants them to arrive.
    #[cfg(test)]
    pub fn hold_load(&mut self, path: PathBuf, restore: Option<Spot>) {
        self.cancel_load();
        let (tx, rx) = channel();
        self.held = Some(tx);
        self.loading = Some((path, rx));
        self.restore = restore;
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
        self.set_fresh_open_candidate(None);
        self.pending_first_paint = None;
        self.load_cancel.store(true, Ordering::SeqCst);
        drop_later(self.restore_edit_document.take());
        self.restore_edit_selection = None;
        self.restore_picked = None;
        self.restore_comment_selection = None;
        self.restore_list_anchors = None;
        self.restore_linked_pick = None;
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
        self.restore = None;
        self.restore_range = None;
        self.restore_playback_controls = None;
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
            self.pending_first_paint = None;
            self.set_fresh_open_candidate(None);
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
        let wait = self.open_started.map(local_first::pose_wait).unwrap_or_default();
        if !wait.is_zero() {
            ctx.request_repaint_after(wait);
            return None;
        }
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
        self.shown_identity = Self::stamp_identity(self.source_stamp.as_ref()).or(self.pending_identity.take());
        self.pending_identity = None;
        let mut verified_restore = false;
        if let Some(candidate) = self.fresh_open_candidate.take() {
            let current = self.source_stamp.as_ref().and_then(|stamp| stamp.lock().ok().and_then(|stamp| stamp.clone()));
            // Unknown timestamps cannot prove freshness. Comparing captured values performs
            // no filesystem work on the drawing thread, including for hidden/overlay loads.
            let unchanged = candidate.stamp.as_ref().zip(current.as_ref()).is_some_and(|(old, new)| {
                old.2.is_some() && new.2.is_some() && old == new
            });
            if unchanged {
                verified_restore = true;
                self.restore_edit_document = Some(candidate.document);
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
        if let Some(controls) = self.restore_playback_controls.take() {
            pb.restore_controls(controls, now);
        }
        self.pb = pb;
        self.cam.preset = Preset::Perspective;
        self.cam.follow = false;
        self.follow_target = None;
        self.selected.clear();
        self.selection_order.clear();
        self.primary = None;
        self.picked = self.restore_picked.take().flatten();
        self.comment_selection = self.restore_comment_selection.take().unwrap_or_default();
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
        let restored = self.restore_edit_document.take().filter(|session| {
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
        let restored_selection = if restored.is_some() { self.restore_edit_selection.take() } else { self.restore_edit_selection = None; None };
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
        self.labels.reset(&data, file_id);
        if let Some(anchors) = self.restore_list_anchors.take() { self.labels.list_selection = anchors; }
        if let Some(pick) = self.restore_linked_pick.take() { self.labels.linked_pick = pick; }
        let still = data.is_first_pose().then(|| data.preview_initial_frame()).flatten();
        let old = self.data.replace(data);
        self.preview_fit = None;
        match self.restore.take() {
            Some(spot) => self.apply_spot(&spot, now),
            None => self.fit_pending = true,
        }
        if let Some(selection) = self.edit_selection.clone() {
            self.apply_uid_selection(&selection);
            if self.edit_refresh.is_none() { self.edit_selection = None; }
        }
        if let Some(range) = self.restore_range.take() {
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
                let cloned=start.map_or(0.0,|s|s.elapsed().as_secs_f64()*1000.0);
                let merge=trace.then(Instant::now);
                drop(updated.swap_prepared(part.clone()));
                let merged=merge.map_or(0.0,|s|s.elapsed().as_secs_f64()*1000.0);
                let _ = tx.send((source, updated, part, [cloned,merged]));
            });
        }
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
        std::thread::spawn(move || {
            while MARKER_LOADS.load(Ordering::SeqCst) > 0 && !cancel.load(Ordering::SeqCst) { std::thread::sleep(Duration::from_millis(5)); }
            if cancel.load(Ordering::SeqCst) { return; }
            let t = Instant::now();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                job.run().map(|(analog, warning)| AnalogPart::prepare_selected(analog, warning, &target, indices, false)).map_err(|e| e.to_string())
            })).unwrap_or_else(|_| Err("EMG 읽는 중 내부 오류가 났어요.".into()));
            let _ = tx.send(LoadMsg::Analog(result, ms_since(t)));
            wake.request_repaint();
        });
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
