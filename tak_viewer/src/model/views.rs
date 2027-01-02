//! The 3D views: up to `MAX_VIEWS` files side by side (like VS Code editor groups). A `View`
//! holds one file's camera, frame, selection and its load. Repeated local-file views share
//! marker data, the editable document and Comments; each keeps its own frame and camera.
//! A view may carry a second file laid over its 3D (`Overlay`, plan step 7): not a view of its
//! own, it follows that view's frame and camera and is drawn as white rings only.
//! `Spot` = where a file was being viewed (frame, camera, selected markers, chosen force
//! plate). The app keeps the latest `MAX_SPOTS` in the settings and puts a file back there when
//! it is opened again.
//! Layout of the views (which slots are on screen, where) is in `ui/dock.rs`.

mod follow;
mod load;
mod local_first;
mod overlay;
mod selection;

pub use self::load::{CommentState, CommentsLoad, FirstPaint, LoadMsg, C3D_NO_COMMENTS, TAK_NO_COMMENTS};
#[cfg(test)]
pub use self::load::HeldMarkers;
pub use self::overlay::{overlay_mismatch, Overlay, OverlayLoad, FILE_SLOTS, OVERLAY_LIMIT};
pub use self::selection::{recall, remember, FitTo, MarkerIdentity, Range, Restore, Selection, Spot, UNCERTAIN_PICK};

// Shared by the parts through `use super::*`. A name with one user is imported there.
use crate::model::camera::{Camera, Preset};
use crate::platform::work_queue::drop_later;
use crate::ui::graph::lanes::{LaneCache, PlateCache};
use crate::ui::panels::{self, LabelsState};
use crate::ui::playback::HeatCache;
use eframe::egui;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use tak_core::comments::{self, Comments};
use tak_core::frame_ranges::ordered_range;
use tak_core::geom::{v3, Vec3};
use tak_core::playback::{valid_rate, Playback, PlaybackControls};
use tak_core::view_data::{AnalogPart, ViewData};
use tak_core::edit::{DocumentId, DocumentSnapshot, EditDocument, EditError, EditPatch, EditSelection, LabelKey, Revision};

/// One editable document per local file, shared by its views and layout history.
pub type EditSession = Arc<Mutex<EditDocument>>;
/// Captured by the initial marker reader before it opens the file.
pub type SourceStamp = Arc<Mutex<Option<(PathBuf, u64, Option<SystemTime>)>>>;

/// A closed document may keep its undo identity, but never supplies fresh-open display data.
/// Copy the old stamp before starting the new reader, which captures an independent stamp.
pub struct RetainedDocument {
    document: EditSession,
    stamp: Option<(PathBuf, u64, Option<SystemTime>)>,
    source_stamp: Option<SourceStamp>,
}

impl RetainedDocument {
    pub fn new(document: EditSession, source_stamp: Option<SourceStamp>) -> Self {
        let stamp = source_stamp.as_ref().and_then(|stamp| stamp.lock().ok().and_then(|stamp| stamp.clone()));
        Self { document, stamp, source_stamp }
    }
}

/// Live file state shared by repeated views. Cloning the handle never copies marker samples.
/// A hidden tab consumes its latest generation only when activated or explicitly notified.
#[derive(Clone)]
pub struct SharedFile(Arc<Mutex<SharedFileState>>, Option<Arc<FirstPaint>>);

struct SharedFileState {
    progress: Option<crate::storage::take_progress::State>,
    filters: crate::model::device_filter::SharedFilters,
    generation: u64,
    data: Arc<ViewData>,
    document: EditSession,
    source_stamp: Option<SourceStamp>,
    remote: Option<crate::storage::ssh::RemoteLocation>,
    comments: SharedComments,
    emg_demand: bool,
    emg_wake: Option<(DocumentId, Sender<DocumentId>)>,
    editor_wake: Option<(DocumentId, Sender<DocumentId>)>,
}

/// File contents and write status only. Drawing caches, picked rows and reserved ID pools
/// belong to each view; copying a reserved pool would issue the same Comment ID twice.
#[derive(Clone, PartialEq)]
struct SharedComments {
    list: Comments,
    target: Option<Result<PathBuf, String>>,
    skipped: usize,
    label: Option<String>,
    pending: usize,
    pending_since: Option<Instant>,
    failed: Option<String>,
    saved_at: Option<f64>,
}

impl SharedComments {
    fn capture(state: &CommentState) -> Self {
        Self {
            list: state.list.clone(), target: state.target.clone(), skipped: state.skipped,
            label: state.label.clone(), pending: state.pending, pending_since: state.pending_since,
            failed: state.failed.clone(), saved_at: state.saved_at,
        }
    }

    fn matches(&self, state: &CommentState) -> bool {
        self.list == state.list && self.target == state.target && self.skipped == state.skipped
            && self.label == state.label && self.pending == state.pending
            && self.pending_since == state.pending_since && self.failed == state.failed
            && self.saved_at == state.saved_at
    }

    fn install(self, state: &mut CommentState) {
        if state.target != self.target {
            state.id_pool = None;
            drop_later(state.id_rx.take());
            state.id_error = None;
        }
        state.list = self.list;
        state.target = self.target;
        state.skipped = self.skipped;
        state.label = self.label;
        state.pending = self.pending;
        state.pending_since = self.pending_since;
        state.failed = self.failed;
        state.saved_at = self.saved_at;
        state.blocks = Default::default();
        state.spans = Default::default();
    }
}

/// At most this many 3D views on one screen.
pub const MAX_VIEWS: usize = 4;
/// Different files open at once in all layout tabs together.
pub const MAX_OPEN_FILES: usize = 30;

/// One change of the saved comments, as kept for Ctrl+Z / Ctrl+Y (v0.15.0): the comment as it
/// was added or as it was before it was deleted, or before and after its note was edited
/// (v0.17.0).
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Added(comments::Comment),
    Deleted(comments::Comment),
    DeletedMany(Arc<Vec<comments::Comment>>),
    Edited { before: comments::Comment, after: comments::Comment },
}

pub struct View {
    pub(crate) open_request: Option<crate::model::action_source::Request>,
    pub editor_revision: u64,
    #[cfg(test)]
    pub background_work_checks: std::cell::Cell<usize>,
    pub data: Option<Arc<ViewData>>,
    /// Optional, display-only anatomy supplied by the calibration/pose owner.
    pub anatomy: Option<crate::anatomy::SceneFrame>,
    pub skeleton_choice: Option<(usize, String)>,
    shared_file: Option<SharedFile>,
    shared_generation: u64,
    /// Lazy, per-file marker document; preparing raw records never delays markers-first open.
    pub edit_document: Option<EditSession>,
    /// Latest desired marker revision; older worker results must not be published.
    pub edit_refresh: Option<Revision>,
    pub edit_selection: Option<EditSelection>,
    pub armed_label: Option<LabelKey>,
    pub source_stamp: Option<SourceStamp>,
    /// Canonical identity of the data still displayed while another file is loading.
    shown_identity: Option<PathBuf>,
    /// Identity bound to an admitted primary read or shared-reader wait.
    pending_identity: Option<PathBuf>,
    /// The incoming reader must not replace the displayed document's stamp on failure.
    pending_source_stamp: Option<SourceStamp>,
    fresh_open_candidate: Option<RetainedDocument>,
    /// Typed remote address. The path inside ViewData is an opaque memory identity only.
    pub remote: Option<crate::storage::ssh::RemoteLocation>,
    pub remote_warning: Option<String>,
    pub remote_loading: Option<(u64, crate::storage::ssh::RemoteLocation, PathBuf)>,
    /// Unique for each file shown in this app (egui ids, Labels reset, graph cache).
    pub file_id: usize,
    // Save As rotates the public guard without changing the ID used by Comment queues.
    pub live_binding: Option<(usize, usize)>,
    pub cam: Camera,
    pub(crate) watch_aspect: Option<f32>,
    pub follow_target: Option<Vec3>,
    pub pb: Playback,
    pub selected: BTreeSet<usize>,
    /// Selection order, oldest first. Kept separate from the set used for drawing.
    pub selection_order: Vec<usize>,
    pub primary: Option<usize>,
    /// The selected comment (v0.17.1, one per view or none; not saved): a click on its row in
    /// the COMMENTS pane or on its band block, or the comment just made. While it is selected, a
    /// change of the marker selection by hand becomes its markers (`app/history/undo.rs` `observe`), and
    /// its row has boxes for its frames and note. Cleared when it is deleted, with Esc, when the
    /// marker selection becomes empty, or when another file is shown here.
    pub picked: Option<u64>,
    pub comment_selection: crate::model::comment_selection::CommentSelection,
    pub comment_marker_draft: bool,
    /// The chosen force plate (at most one per view): its graph (Fx … Mz, the lanes chosen for
    /// this view slot) floats over this 3D. Chosen by a click on the plate in the 3D or
    /// "3D 위로" in the devices pane; markers stay selected.
    pub plate: Option<usize>,
    /// Frame range picked in the band strip of this view's playback bar (or with `[` / `]`):
    /// (start, end), start <= end, inside the file's frames. Cleared when another file is shown
    /// here; not saved in the settings (v0.13.0).
    pub range: Option<(i64, i64)>,
    /// Comments of this file (blocks in the band strip, `M` / `Comment` button). Emptied when
    /// another file is shown here; filled when its comment file has been read.
    pub comments: CommentState,
    /// Just shown (its spot, framing and Labels set by the app, not by a person): the undo
    /// history (`app/history/undo.rs`) takes it as it is once the framing is done (v0.16.0).
    pub fresh: bool,
    pub pick_warning: bool,
    pub restore_link: bool,
    /// The comment file of the file being opened, still coming (read after the markers).
    pub comments_rx: Option<Receiver<CommentsLoad>>,
    pub labels: LabelsState,
    pub filters: crate::model::device_filter::SharedFilters,
    /// Lanes of the selected marker's graph and of the chosen plate's graph.
    pub lanes: LaneCache,
    pub(crate) tracks: crate::ui::graph::tracks::State,
    pub(crate) graph_view: crate::ui::graph::conveniences::State,
    /// Cells of the GRAPH pane.
    pub(crate) graph: crate::ui::graph::cells::State,
    pub plate_lanes: PlateCache,
    /// Red marks of this view's timeline (playback bar).
    pub heat: HeatCache,
    /// File being read; its markers are not here yet.
    pub loading: Option<(PathBuf, Receiver<LoadMsg>)>,
    /// Another view owns the first read of this target. The coordinator attaches its live
    /// shared handle when markers arrive; no reader or poll receiver is allocated here.
    waiting_shared: Option<PathBuf>,
    /// Force plates / EMG of the shown file still coming: (file_id, messages).
    pub analog_rx: Option<(usize, Receiver<LoadMsg>)>,
    /// Deferred local job: owning it performs no file read.
    lazy_job_rx: Option<Receiver<(Option<tak_core::tak::fast_read::AnalogJob>, Option<String>)>>,
    lazy_job: Option<tak_core::tak::fast_read::AnalogJob>,
    pub emg_rx: Option<(usize, Receiver<LoadMsg>)>,
    pub emg_requested: bool,
    pub emg_failure: Option<String>,
    pub analog_fallback: Option<String>,
    analog_queue: Vec<AnalogPart>,
    analog_merge: Option<Receiver<(Arc<ViewData>, ViewData, AnalogPart, [f64;2])>>,
    /// Set when the file being read is no longer wanted.
    load_cancel: Arc<AtomicBool>,
    pending_first_paint: Option<Arc<FirstPaint>>,
    first_paint: Option<Arc<FirstPaint>>,
    local_stages: Option<Receiver<local_first::Stage>>,
    local_stage_shown: bool,
    local_stage_incomplete: bool,
    /// For the file being read or waited for. Empty while no file is on its way.
    pub restore: Restore,
    /// Latest open: start, step times in ms, ms until markers / force plates (`--bench`).
    pub open_started: Option<Instant>,
    pub load_steps: Vec<(&'static str, f64)>,
    pub markers_ms: Option<f64>,
    pub analog_ms: Option<f64>,
    /// Frame the whole take once the 3D size is known (new file without a remembered spot).
    pub fit_pending: bool,
    /// What the pending fit frames. Back to the whole take with every file shown.
    pub fit_to: FitTo,
    /// User fit survives hidden tabs and the preview → full-data handoff.
    pub(crate) fit_source: Option<crate::model::action_source::Request>,
    /// The camera that framed the local preview on screen, or that was left on a file with nothing
    /// to frame. Unmoved when the full motion arrives → framed once more. Unmoved when the file
    /// is left → not remembered.
    pub preview_fit: Option<Camera>,
    /// 3D rectangle of the last frame (points), its playback bar not included: crop of
    /// captures, drop target.
    pub scene_rect: egui::Rect,
    /// The open graph floating over this view's 3D in the last frame (`ui/graph/float.rs`);
    /// None while it is folded, in the GRAPH pane, or no marker is selected.
    pub graph_rect: Option<egui::Rect>,
    /// The chosen plate's open graph over the 3D in the last frame; None while it is
    /// folded, no plate is chosen or the forces are still loading.
    pub plate_rect: Option<egui::Rect>,
    /// Fixed slots keep file numbers stable when an overlay is removed.
    pub overlays: [Option<Overlay>; OVERLAY_LIMIT],
    pub overlay_loads: [Option<OverlayLoad>; OVERLAY_LIMIT],
    pub shown: [bool; FILE_SLOTS],
    pub overlay_ms: [Option<f64>; OVERLAY_LIMIT],
    /// Tests: the sending end of a load started with `hold_load` (no reading thread).
    #[cfg(test)]
    pub held: Option<std::sync::mpsc::Sender<LoadMsg>>,
}

impl Default for View {
    fn default() -> Self {
        View {
            open_request: None,
            editor_revision: 0,
            #[cfg(test)]
            background_work_checks: std::cell::Cell::new(0),
            data: None,
            anatomy: None,
            skeleton_choice: None,
            shared_file: None,
            shared_generation: 0,
            edit_document: None,
            edit_refresh: None,
            edit_selection: None,
            armed_label: None,
            source_stamp: None,
            shown_identity: None,
            pending_identity: None,
            pending_source_stamp: None,
            fresh_open_candidate: None,
            remote: None,
            remote_warning: None,
            local_stages: None,
            local_stage_shown: false,
            local_stage_incomplete: false,
            remote_loading: None,
            file_id: 0,
            live_binding: None,
            cam: Camera::default(),
            watch_aspect: None,
            follow_target: None,
            pb: Playback::new(0, 0, 100.0),
            selected: BTreeSet::new(),
            selection_order: Vec::new(),
            primary: None,
            picked: None,
            comment_selection: Default::default(),
            comment_marker_draft: false,
            plate: None,
            range: None,
            comments: CommentState::default(),
            fresh: false,
            pick_warning: false,
            restore_link: false,
            comments_rx: None,
            labels: LabelsState::default(),
            tracks: Default::default(),
            graph_view: Default::default(),
            graph: Default::default(),
            filters: Arc::default(),
            lanes: LaneCache::default(),
            plate_lanes: PlateCache::default(),
            heat: HeatCache::default(),
            loading: None,
            waiting_shared: None,
            analog_rx: None,
            lazy_job_rx: None,
            lazy_job: None,
            emg_rx: None,
            emg_requested: false,
            emg_failure: None,
            analog_fallback: None,
            analog_queue: Vec::new(),
            analog_merge: None,
            load_cancel: Arc::new(AtomicBool::new(false)),
            pending_first_paint: None,
            first_paint: None,
            restore: Restore::default(),
            open_started: None,
            load_steps: Vec::new(),
            markers_ms: None,
            analog_ms: None,
            fit_pending: false,
            fit_to: FitTo::default(),
            fit_source: None,
            preview_fit: None,
            scene_rect: egui::Rect::NOTHING,
            graph_rect: None,
            plate_rect: None,
            overlays: Default::default(),
            overlay_loads: Default::default(),
            shown: [true; FILE_SLOTS],
            overlay_ms: Default::default(),
            #[cfg(test)]
            held: None,
        }
    }
}

impl View {
    fn stamp_identity(stamp: Option<&SourceStamp>) -> Option<PathBuf> {
        stamp?.lock().ok()?.as_ref().map(|(path, _, _)| path.clone())
    }

    /// The identity of this view's already admitted source. This lookup never touches disk.
    /// A replacement keeps the old displayed identity separate from the incoming one.
    pub fn bound_identity(&self, path: &Path) -> Option<PathBuf> {
        if self.loading.as_ref().is_some_and(|(target, _)| target == path)
            || self.waiting_shared.as_deref() == Some(path) {
            let stamp = if self.local_stage_shown { &self.source_stamp } else { &self.pending_source_stamp };
            return self.pending_identity.clone().or_else(|| Self::stamp_identity(stamp.as_ref()));
        }
        if self.path() == Some(path) {
            return if self.loading.is_some() || self.waiting_shared.is_some() {
                self.shown_identity.clone()
            } else {
                Self::stamp_identity(self.source_stamp.as_ref()).or_else(|| self.shown_identity.clone())
            };
        }
        if let Some(shared) = &self.shared_file {
            if let Ok(state) = shared.0.lock() {
                if state.data.take.path == path {
                    return Self::stamp_identity(state.source_stamp.as_ref());
                }
            }
        }
        None
    }

    pub fn set_pending_identity(&mut self, identity: PathBuf) { self.pending_identity = Some(identity); }

    /// Candidate for an ordinary disk open after its final live reference was closed.
    /// The controller separately excludes app-owned pending edits/saves.
    pub fn retained_document(&self) -> Option<RetainedDocument> {
        if self.remote.is_some() || self.remote_loading.is_some() || self.loading.is_some()
            || self.waiting_shared.is_some() || self.edit_refresh.is_some() || self.marker_dirty() {
            return None;
        }
        Some(RetainedDocument::new(self.edit_document.clone()?, self.source_stamp.clone()))
    }

    pub fn fresh_open_document(&self) -> Option<EditSession> {
        self.fresh_open_candidate.as_ref().map(|candidate| candidate.document.clone())
    }

    pub fn fresh_open_source_stamp(&self) -> Option<SourceStamp> {
        self.fresh_open_candidate.as_ref().and_then(|candidate| candidate.source_stamp.clone())
            .or_else(|| self.pending_source_stamp.clone())
    }

    /// Set only after starting the new load: every new load/cancellation clears an old candidate.
    pub fn set_fresh_open_candidate(&mut self, candidate: Option<RetainedDocument>) {
        drop_later(std::mem::replace(&mut self.fresh_open_candidate, candidate));
    }

    /// Return the canonical file handle when another view needs this file. Ordinary one-view
    /// opens keep the zero-copy analog path and allocate no shared-state wrapper.
    pub fn shared_file(&mut self) -> Option<SharedFile> {
        if self.loading.is_some() || self.remote_loading.is_some()
            || self.waiting_shared.is_some() || self.local_stage_incomplete { return None; }
        if self.shared_file.is_none() {
            self.shared_file = Some(SharedFile(Arc::new(Mutex::new(SharedFileState {
                generation: 0,
                progress: None,
                filters: self.filters.clone(),
                data: self.data.clone()?,
                document: self.edit_document.clone()?,
                source_stamp: self.source_stamp.clone(),
                remote: self.remote.clone(),
                comments: SharedComments::capture(&self.comments),
                emg_demand: false,
                emg_wake: None,
                editor_wake: None,
            })), self.first_paint.clone()));
            self.shared_generation = 0;
        }
        self.sync_shared();
        self.shared_file.clone()
    }

    pub fn take_progress(&self) -> Option<crate::storage::take_progress::State> {
        self.shared_file.as_ref().and_then(|shared| shared.0.lock().ok()?.progress)
            .or_else(|| self.data.as_ref().and_then(|data| crate::storage::take_progress::saved(&data.take)))
    }

    pub fn set_progress_stamp(&mut self, path: PathBuf, stamp: (u64, Option<std::time::SystemTime>)) {
        let current = (path, stamp.0, stamp.1);
        if let Some(stamp) = &self.source_stamp {
            if let Ok(mut stamp) = stamp.lock() { *stamp = Some(current); }
        }
        self.shown_identity = Self::stamp_identity(self.source_stamp.as_ref());
    }

    pub fn set_take_progress(&mut self, progress: crate::storage::take_progress::State, fixed_len: u64) {
        let label = self.path().map(|path| comments::file_label(path, fixed_len));
        if let Some(shared) = self.shared_file.clone() {
            if let Ok(mut state) = shared.0.lock() {
                state.progress = Some(progress);
                state.comments.label = label.clone();
            }
        }
        self.comments.label = label;
        self.editor_revision = self.editor_revision.wrapping_add(1);
    }

    pub fn shares_document(&self, other: &View) -> bool {
        self.edit_document.as_ref().zip(other.edit_document.as_ref())
            .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
    }

    pub fn live_file_id(&self) -> usize {
        self.live_binding.filter(|(owner, _)| *owner == self.file_id)
            .map_or(self.file_id, |(_, guard)| guard)
    }

    pub fn document_id(&self) -> Option<DocumentId> {
        self.edit_document.as_ref()?.lock().ok().map(|doc| doc.id())
    }

    /// Current canonical local target, including a save/rename not yet consumed by a hidden
    /// view. Loading and remote addresses retain the same precedence as `target()`.
    fn target_owner(&self) -> Option<&SharedFile> {
        if self.loading.is_some() || self.remote_loading.is_some() || self.remote.is_some()
            || self.waiting_shared.is_some() { return None; }
        self.shared_file.as_ref()
    }

    pub fn try_shared_target(&self) -> Result<Option<PathBuf>, String> {
        let Some(shared) = self.target_owner() else { return Ok(self.target().map(Path::to_path_buf)) };
        let state = shared.0.try_lock().map_err(|_| "파일을 사용 중이에요.")?;
        Ok(Some(state.data.take.path.clone()))
    }

    pub fn shared_target(&self) -> Option<PathBuf> {
        self.target_owner().and_then(|shared| shared.0.lock().ok()
            .map(|state| state.data.take.path.clone()))
            .or_else(|| self.target().map(Path::to_path_buf))
    }

    /// Open an already loaded file without disk work. Playback, camera, selection, ID pools
    /// and controls stay independent. Pending reads remain owned by the original view.
    pub fn show_shared_file(&mut self, shared: SharedFile, file_id: usize, speed: f64, now: f64) -> Option<Arc<ViewData>> {
        let (data, document, stamp, comments, remote, generation) = {
            let state = shared.0.lock().ok()?;
            (state.data.clone(), state.document.clone(), state.source_stamp.clone(), state.comments.clone(), state.remote.clone(), state.generation)
        };
        let mut restore = std::mem::take(&mut self.restore);
        self.cancel_load();
        // A waiter can join a fresh reader of the same path. Only the original
        // live document knows its editor UIDs. Otherwise use the saved Spot.
        if !restore.edit_document.as_ref().is_some_and(|old| Arc::ptr_eq(old, &document)) {
            restore.edit_selection = None;
        }
        drop_later(restore.edit_document.replace(document));
        if restore.edit_selection.as_ref().is_some_and(|kept| kept.selected.iter().any(|uid| !data.markers.iter().any(|m| m.uid == *uid))) {
            restore.edit_selection = None;
            restore.linked_pick = None;
        }
        self.restore = restore;
        self.source_stamp = stamp;
        self.shown_identity = Self::stamp_identity(self.source_stamp.as_ref());
        let (_tx, rx) = channel();
        let old = self.show_shared(data, rx, file_id, speed, now);
        self.filters = shared.0.lock().unwrap().filters.clone();
        // A follower never invents an analog receiver or reloads the Comment tail.
        self.analog_rx = None;
        self.comments_rx = None;
        comments.install(&mut self.comments);
        // Comments can still be on their way, a server TAK shows its first pose without them. The
        // publication that brings them looks again.
        if self.comments.target.is_some() && !self.is_first_pose() { self.drop_lost_comments(); }
        if remote.is_some() {self.remote=remote;}
        self.first_paint = shared.1.clone();
        self.shared_file = Some(shared);
        self.shared_generation = generation;
        // The canonical data already represents this document's current revision.
        if self.data.as_ref().is_some_and(|data| data.edit_revision == self.edit_refresh) {
            self.edit_refresh = None;
        }
        old
    }

    /// Reopening a retained view must join the file already open now, while keeping its own
    /// camera, frame, selected UIDs, range, picked Comment, overlays and read-only metadata.
    /// False leaves the view untouched: an independent unsaved document or unfinished open
    /// cannot be discarded by a layout restore. App-owned marker/save jobs are guarded by
    /// the controller before calling this method.
    /// The same readiness test used by adoption, without changing this retained view.
    pub fn can_adopt_shared_preserving_state(&self, shared: &SharedFile) -> bool {
        let (document, path) = {
            let Ok(state) = shared.0.lock() else { return false };
            (state.document.clone(), state.data.take.path.clone())
        };
        self.can_adopt_document(&document, &path)
    }

    /// Read-only counterpart of `source.shared_file()` followed by the adoption check.
    /// A single-view source need not allocate or install a shared wrapper for preflight.
    pub fn can_adopt_from_view(&self, source: &View) -> Option<bool> {
        if source.loading.is_some() || source.remote_loading.is_some() || source.waiting_shared.is_some()
            || source.local_stage_incomplete { return None; }
        if let Some(shared) = &source.shared_file { return Some(self.can_adopt_shared_preserving_state(shared)); }
        Some(self.can_adopt_document(source.edit_document.as_ref()?, &source.data.as_ref()?.take.path))
    }

    fn can_adopt_document(&self, document: &EditSession, path: &Path) -> bool {
        if self.edit_document.as_ref().is_some_and(|own| Arc::ptr_eq(own, document)) { return true; }
        self.loading.is_none() && self.remote_loading.is_none() && self.waiting_shared.is_none()
            && !self.marker_dirty() && self.comments.pending == 0 && self.comments.failed.is_none()
            && self.path().is_some_and(|own| tak_core::take_paths::same_target(own, path))
    }

    pub fn adopt_shared_preserving_state(&mut self, shared: SharedFile, now: f64) -> bool {
        let (data, document, stamp, comments, remote, generation) = {
            let Ok(state) = shared.0.lock() else { return false };
            (state.data.clone(), state.document.clone(), state.source_stamp.clone(), state.comments.clone(), state.remote.clone(), state.generation)
        };
        if !self.can_adopt_document(&document, &data.take.path) { return false; }
        if self.edit_document.as_ref().is_some_and(|own| Arc::ptr_eq(own, &document)) {
            self.sync_shared_file(&shared);
            return true;
        }
        let spot = self.spot();
        let mut lost_lock = false;
        if let Some(old) = self.data.as_ref() {
            if let Some(layout) = &mut self.graph.layout {
                *layout = layout.remembered(old, self.graph.front);
                layout.canonicalize(&data);
            }
            if let Some(lock) = self.graph_view.lock.take() {
                self.graph_view.lock = lock.rebound(old, &data);
                lost_lock = self.graph_view.lock.is_none();
            }
        }
        let frame = self.pb.frame;
        let plate_name = self.plate.and_then(|index| self.data.as_ref()?.plates.get(index).map(|plate| plate.name.clone()));
        self.cancel_load();
        let filters=shared.0.lock().unwrap().filters.clone();
        drop_later(Some(std::mem::replace(&mut self.filters,filters)));
        drop_later(self.edit_document.replace(document));
        self.edit_refresh = None;
        self.edit_selection = None;
        self.install_shared_data(data);
        if let Some(spot) = spot { self.apply_spot_markers(&spot); }
        if self.pick_warning {
            self.armed_label = None;
            self.labels.list_selection = Default::default();
        }
        self.pick_warning |= lost_lock;
        self.source_stamp = stamp;
        self.shown_identity = Self::stamp_identity(self.source_stamp.as_ref());
        comments.install(&mut self.comments);
        if remote.is_some() {self.remote=remote;}
        if let Some(data) = self.data.as_ref() {
            self.pb.first = data.start_frame;
            self.pb.last = data.end_frame.max(data.start_frame);
            self.pb.rate = valid_rate(data.take.frame_rate);
            self.plate = plate_name.and_then(|name| data.plates.iter().position(|plate| plate.name == name));
        }
        self.pb.set_frame(frame, now);
        if let Some((a, b)) = self.range {
            self.range = Some(ordered_range(a, b, self.pb.first, self.pb.last));
        }
        self.first_paint = shared.1.clone();
        drop_later(self.shared_file.replace(shared));
        self.shared_generation = generation;
        true
    }

    /// Publish after a file mutation (Comment change/ack, analog arrival, marker rebuild or
    /// save). A stale view cannot replace a newer publication: it consumes that publication
    /// instead and returns false. The app must sync before accepting input on an old tab.
    pub fn publish_shared_file(&mut self) -> bool {
        let _span=crate::platform::bench_timing::span("shared.publish");
        self.editor_revision = self.editor_revision.wrapping_add(1);
        let Some(shared) = self.shared_file.clone() else { return true };
        let Some(data) = self.data.as_ref() else { return false };
        let Some(document) = self.edit_document.as_ref() else { return false };
        let Ok(mut state) = shared.0.lock() else { return false };
        if !Arc::ptr_eq(document, &state.document) { return false; }
        if self.shared_generation != state.generation {
            drop(state);
            self.sync_shared_file(&shared);
            return false;
        }
        let data_changed = !Arc::ptr_eq(data, &state.data);
        let comments_changed = !state.comments.matches(&self.comments);
        if data_changed || comments_changed || state.remote!=self.remote {
            if data_changed { drop_later(Some(std::mem::replace(&mut state.data, data.clone()))); }
            if !data.emg_pending { state.emg_demand = false; }
            if comments_changed { state.comments = SharedComments::capture(&self.comments); }
            state.source_stamp = self.source_stamp.clone();
            state.remote=self.remote.clone();
            state.generation = state.generation.wrapping_add(1);
        }
        if let Some((document, wake)) = &state.editor_wake { let _ = wake.send(*document); }
        self.shared_generation = state.generation;
        true
    }

    /// Consume the latest shared publication, preserving this view's frame/camera and marker
    /// selection by UID. The handle always reads live state, so an old handle cannot roll back
    /// a save, rename, Comment write, or marker edit.
    pub fn sync_shared_file(&mut self, shared: &SharedFile) -> bool {
        let _span=crate::platform::bench_timing::span("shared.sync");
        let (data, stamp, comments, remote, generation) = {
            let Ok(state) = shared.0.lock() else { return false };
            if !self.edit_document.as_ref().is_some_and(|doc| Arc::ptr_eq(doc, &state.document)) { return false; }
            if !Arc::ptr_eq(&self.filters,&state.filters) {drop_later(Some(std::mem::replace(&mut self.filters,state.filters.clone())));}
            if self.shared_file.as_ref().is_some_and(|own| Arc::ptr_eq(&own.0, &shared.0))
                && self.shared_generation == state.generation { return false; }
            (state.data.clone(), state.source_stamp.clone(), state.comments.clone(), state.remote.clone(), state.generation)
        };
        if !self.data.as_ref().is_some_and(|current| Arc::ptr_eq(current, &data)) {
            self.install_shared_data(data);
        }
        comments.install(&mut self.comments);
        if remote.is_some() {self.remote=remote;}
        self.drop_lost_comments();
        self.source_stamp = stamp;
        self.shown_identity = Self::stamp_identity(self.source_stamp.as_ref());
        drop_later(self.shared_file.replace(shared.clone()));
        self.shared_generation = generation;
        true
    }

    /// The selected Comments are among those of the file.
    fn drop_lost_comments(&mut self) {
        let ids: Vec<_> = self.comments.list.list().iter().map(|comment| comment.id).collect();
        self.comment_selection.prune(&ids);
        if self.picked.is_some_and(|id| !ids.contains(&id)) {
            let selection = self.comment_selection.clone();
            self.picked = selection.representative;
            if let Some(id) = self.picked { self.select_comment(id); }
            self.comment_selection = selection;
        }
    }

    /// Hidden mirrors may still display an older failure after the writer has recovered.
    pub fn comment_write_state(&self) -> (usize, Option<Instant>, Option<String>, u64) {
        if let Some(shared) = &self.shared_file {
            if let Ok(state) = shared.0.try_lock() {
                if self.shared_generation != state.generation {
                    let c = &state.comments;
                    return (c.pending, c.pending_since, c.failed.clone(), c.list.revision());
                }
            }
        }
        let c = &self.comments;
        (c.pending, c.pending_since, c.failed.clone(), c.list.revision())
    }

    pub fn sync_shared(&mut self) -> bool {
        let primary = self.shared_file.clone().is_some_and(|shared| self.sync_shared_file(&shared));
        let mut overlay = false;
        for source in self.overlays.iter_mut().flatten() { overlay |= source.sync_shared(); }
        if overlay { drop_later(Some(std::mem::take(&mut self.lanes))); }
        primary || overlay
    }

    /// File workers only, independent of whether this view is drawn. An idle hidden view needs
    /// no polling; a lazy EMG owner wakes when any sibling explicitly requests its channels.
    pub fn file_work_pending(&self) -> bool {
        #[cfg(test)] self.background_work_checks.set(self.background_work_checks.get() + 1);
        self.remote_loading.is_some() || self.loading.is_some() || self.analog_work_pending()
            || self.comments_rx.is_some() || self.comments.id_rx.is_some() || self.lazy_job_rx.is_some()
            || self.overlays.iter().flatten().any(|overlay| overlay.owner.file_work_pending())
            || (self.lazy_job.is_some() && self.shared_file.as_ref()
                .is_some_and(|shared| shared.0.lock().ok().is_some_and(|state| state.emg_demand)))
    }

    /// Finish an ID reservation that began while visible without launching another one.
    pub fn poll_started_comment_ids(&mut self) {
        let Some(rx) = self.comments.id_rx.as_ref() else { return };
        match rx.try_recv() {
            Ok(Ok(ids)) => { self.comments.id_pool = Some(ids); self.comments.id_error = None; self.comments.id_rx = None; }
            Ok(Err(reason)) => { self.comments.id_error = Some(reason); self.comments.id_rx = None; }
            Err(TryRecvError::Disconnected) => {
                self.comments.id_error = Some("Comment ID preparation stopped.".into()); self.comments.id_rx = None;
            }
            Err(TryRecvError::Empty) => {}
        }
    }

    /// Hidden OPEN EDITORS rows subscribe only after this file is actually shared.
    pub fn subscribe_editor_updates(&self, wake: &Sender<DocumentId>) {
        let Some(document) = self.document_id() else { return };
        let Some(shared) = self.shared_file.as_ref() else { return };
        if let Ok(mut state) = shared.0.lock() { state.editor_wake = Some((document, wake.clone())); };
    }

    pub fn notify_editor_updates(&mut self) {
        self.editor_revision = self.editor_revision.wrapping_add(1);
        if let Some(shared) = &self.shared_file {
            if let Ok(state) = shared.0.lock() {
                if let Some((document, wake)) = &state.editor_wake { let _ = wake.send(*document); }
            }
        }
    }

    /// Subscribe the owning app while this view has a deferred reader. Setting demand and
    /// sending its wake happen under the same shared lock. A late subscription replays an
    /// existing demand, so hiding or handing off the owner cannot lose a channel request.
    pub fn subscribe_emg_work(&mut self, wake: &Sender<DocumentId>) {
        if self.lazy_job.is_none() && self.lazy_job_rx.is_none() { return; }
        let Some(document) = self.document_id() else { return };
        let Some(shared) = self.shared_file() else { return };
        if let Ok(mut state) = shared.0.lock() {
            state.emg_wake = Some((document, wake.clone()));
            if state.emg_demand { let _ = wake.send(document); }
        };
    }

    pub fn owns_shared_file_work(&self) -> bool {
        !self.local_stage_shown && (self.analog_rx.is_some() || self.lazy_job_rx.is_some() || self.lazy_job.is_some()
            || self.emg_rx.is_some() || self.analog_merge.is_some() || !self.analog_queue.is_empty()
            || self.comments_rx.is_some())
    }

    /// Before closing a load owner that has another view of this file, move its outstanding
    /// reads and deferred EMG job there. No file is read again and clearing the old view cannot
    /// cancel the transferred worker. Marker/save jobs live in MarkerUi and move with it.
    pub fn transfer_shared_loads(&mut self, target: &mut View) -> bool {
        if !self.shares_document(target) { return false; }
        self.publish_shared_file();
        if let Some(shared) = self.shared_file.clone() { target.sync_shared_file(&shared); }
        if self.analog_rx.is_none() && self.lazy_job_rx.is_none() && self.lazy_job.is_none()
            && self.emg_rx.is_none() && self.analog_merge.is_none() && self.analog_queue.is_empty()
            && self.comments_rx.is_none() { return false; }
        // The app gives reads one owner; refuse merging independently running workers.
        if target.analog_rx.is_some() || target.lazy_job_rx.is_some() || target.lazy_job.is_some()
            || target.emg_rx.is_some() || target.analog_merge.is_some() || !target.analog_queue.is_empty()
            || target.comments_rx.is_some() { return false; }
        target.analog_rx = self.analog_rx.take().map(|(_, rx)| (target.file_id, rx));
        target.emg_rx = self.emg_rx.take().map(|(_, rx)| (target.file_id, rx));
        target.lazy_job_rx = self.lazy_job_rx.take();
        target.lazy_job = self.lazy_job.take();
        target.analog_merge = self.analog_merge.take();
        target.analog_queue = std::mem::take(&mut self.analog_queue);
        target.comments_rx = self.comments_rx.take();
        target.load_cancel = std::mem::replace(&mut self.load_cancel, Arc::new(AtomicBool::new(false)));
        target.emg_requested = self.emg_requested;
        target.emg_failure = self.emg_failure.clone();
        target.analog_fallback = self.analog_fallback.clone();
        true
    }

    pub fn marker_dirty(&self) -> bool {
        self.edit_document.as_ref().is_some_and(|session| session.lock().map_or(true, |doc| doc.is_dirty()))
    }

    /// Does this file hold work that is not saved? The one rule behind the `*` of a file title and an OPEN
    /// EDITORS row. Comments of a file on this computer are written at once and never mark it, a failed
    /// write is told in the status bar.
    pub fn unsaved(&self) -> bool {
        self.marker_dirty() || self.unsaved_remote_comments()
    }

    fn unsaved_remote_comments(&self) -> bool {
        self.remote.is_some() && (self.comments.pending > 0 || self.comments.failed.is_some())
    }

    /// Same title rule for a recording. Never wait on an editor to draw a frame.
    pub(crate) fn try_unsaved(&self) -> Option<bool> {
        if self.unsaved_remote_comments() { return Some(true); }
        self.edit_document.as_ref().map_or(Some(false), |d| d.try_lock().ok().map(|doc| doc.is_dirty()))
    }

    /// The file on screen.
    pub fn path(&self) -> Option<&Path> {
        self.data.as_ref().map(|d| d.take.path.as_path())
    }

    /// The file being read, else the file on screen.
    pub fn target(&self) -> Option<&Path> {
        self.remote_loading.as_ref().map(|(_, _, p)| p.as_path()).or(self.waiting_shared.as_deref())
            .or_else(|| self.loading.as_ref().map(|(p, _)| p.as_path())).or_else(|| self.path())
    }

    /// Wait for the app's existing reader of `path`; the currently displayed file remains
    /// intact until show_shared_file succeeds. The app resolves or clears waiters by event.
    pub fn wait_for_shared(&mut self, path: PathBuf, restore: impl Into<Restore>) {
        if self.data.is_some() && self.loading.is_none() && self.waiting_shared.is_none() {
            self.shown_identity = Self::stamp_identity(self.source_stamp.as_ref()).or(self.shown_identity.take());
        }
        self.cancel_load();
        self.waiting_shared = Some(path);
        self.restore = restore.into();
        self.open_started = Some(Instant::now());
        self.markers_ms = None;
        self.analog_ms = None;
    }

    pub fn waiting_shared_path(&self) -> Option<&Path> { self.waiting_shared.as_deref() }

    /// The wait ends because the caller opens the file here. What the view gets back goes with it.
    pub fn take_shared_wait(&mut self) -> Option<(PathBuf, Restore)> {
        let path = self.waiting_shared.take()?;
        self.pending_identity = None;
        Some((path, std::mem::take(&mut self.restore)))
    }

    /// The read of a server file is this view's own from now on, `restore` stays for it.
    pub fn own_remote_read(&mut self, request: u64, location: crate::storage::ssh::RemoteLocation, key: PathBuf) {
        self.waiting_shared = None;
        self.pending_identity = None;
        self.remote_loading = Some((request, location, key));
    }

    /// The owner failed or closed before publishing. The previous visible file stays, and nothing
    /// kept for the other one reaches it.
    pub fn clear_shared_wait(&mut self) {
        if let Some((_, mut restore)) = self.take_shared_wait() { restore.discard(); }
    }

    /// Markers, the comment file, force plates or the overlay's markers still coming.
    pub fn busy(&self) -> bool {
        self.remote_loading.is_some() || self.loading.is_some() || self.waiting_shared.is_some() || self.analog_rx.is_some() || self.emg_rx.is_some() || self.analog_merge.is_some() || !self.analog_queue.is_empty() || self.comments_rx.is_some() || self.overlay_loading()
            || self.overlays.iter().flatten().any(|overlay| overlay.owner.busy())
    }

    /// Back to an empty view. Returns the data, to be freed off the drawing thread.
    pub fn clear(&mut self) -> Option<Arc<ViewData>> {
        self.cancel_load();
        // The laid-over file goes with the view (plan step 7).
        drop_later(Some(self.take_overlays()));
        let mut old = std::mem::take(self);
        drop_later(old.edit_document.take());
        old.restore.discard();
        let data = old.data.take();
        drop_later(Some(old));
        data
    }

    /// Commit or undo a prepared patch; the expensive view rebuild is requested separately.
    pub fn apply_marker_patch(&mut self, patch: &EditPatch, redo: bool) -> Result<(), EditError> {
        self.sync_shared();
        if self.is_ssh_preview() { return Err(EditError::NotLoaded); }
        let session = self.edit_document.as_ref().ok_or(EditError::NotLoaded)?;
        let mut document = session.lock().map_err(|_| EditError::Other("편집 문서를 열 수 없어요".into()))?;
        document.apply(patch, redo)?;
        let revision = document.revision();
        drop(document);
        let selection = if redo { patch.selection_after.clone() } else { patch.selection_before.clone() };
        self.apply_uid_selection(&selection);
        self.edit_refresh = Some(revision);
        self.edit_selection = Some(selection);
        self.notify_editor_updates();
        Ok(())
    }

    /// Snapshot for an off-thread rebuild. Wait for analog before sharing or replacing its view.
    pub fn edit_refresh_snapshot(&self) -> Option<DocumentSnapshot> {
        if self.is_ssh_preview() || self.analog_work_pending() || self.data.as_ref().is_some_and(|d| d.analog_pending) { return None; }
        let desired = self.edit_refresh?;
        let document = self.edit_document.as_ref()?.lock().ok()?;
        (document.revision() == desired).then(|| document.snapshot())
    }

    /// Publish a worker-built view only for the latest document revision. Reset all marker
    /// caches together and retire the old buffers off-thread; the view keeps its file identity.
    pub fn publish_edited_view(&mut self, data: ViewData) -> Result<(), EditError> {
        self.sync_shared();
        if self.analog_work_pending() || self.data.as_ref().is_some_and(|d| d.analog_pending) { drop_later(Some(data)); return Err(EditError::Other("아날로그를 읽는 중이에요".into())); }
        let validate = || -> Result<(), EditError> {
            if self.data.as_ref().is_some_and(|current| current.analog_generation() != data.analog_generation()) {
                return Err(EditError::StaleRevision);
            }
            let expected = self.edit_refresh.ok_or(EditError::StaleRevision)?;
            let document = self.edit_document.as_ref().ok_or(EditError::NotLoaded)?.lock().map_err(|_| EditError::Other("편집 문서를 열 수 없어요".into()))?;
            if document.revision() != expected || data.edit_revision != Some(expected) { return Err(EditError::StaleRevision); }
            // A worker-verified reopen may bind this document to another spelling of the
            // same source. Rebuilds retain the currently shown path; unrelated paths still fail.
            if data.take.path != document.source_path() && document.save_path() != Some(data.take.path.as_path())
                && self.data.as_ref().map(|shown| shown.take.path.as_path()) != Some(data.take.path.as_path()) {
                return Err(EditError::WrongDocument);
            }
            Ok(())
        };
        if let Err(error) = validate() { drop_later(Some(data)); return Err(error); }
        self.install_shared_data(Arc::new(data));
        self.edit_refresh = None;
        self.publish_shared_file();
        Ok(())
    }

    /// A server-verified save is built on the SSH worker. Share that one allocation with
    /// every occurrence; never clone all samples on the drawing thread.
    pub fn install_remote_saved(&mut self, data:Arc<ViewData>) {
        self.install_shared_data(data);
        self.edit_refresh=None;
        self.publish_shared_file();
    }

    fn install_shared_data(&mut self, data: Arc<ViewData>) {
        let _span=crate::platform::bench_timing::span("shared.install");
        let was_first_pose = self.is_first_pose();
        if was_first_pose && !data.is_first_pose() {
            self.pb.hold(None, 0.0);
            if let Some(old) = &self.data {
                // Preserve the projection if the still did not give the same unit estimate.
                if old.bounds.is_some() && old.unit_scale != data.unit_scale {
                    let ratio = data.unit_scale / old.unit_scale;
                    for cam in std::iter::once(&mut self.cam).chain(&mut self.preview_fit) {
                        cam.pivot = cam.pivot * ratio;
                        cam.distance *= ratio;
                    }
                }
            }
        }
        // The progressive decoder verifies the same channel headers, order and
        // presence runs. Selections and label caches already refer to exact indices.
        if !was_first_pose && self.is_ssh_preview() && !data.is_preview() && self.path() == Some(data.take.path.as_path()) {
            drop_later(self.data.replace(data));
            return;
        }
        // Analog publication preserves all marker buffers and the edit revision. Keep the
        // already prepared graph/labels instead of rebuilding every view at EMG readiness.
        if self.data.as_ref().is_some_and(|old| old.take.path == data.take.path
            && old.edit_revision == data.edit_revision
            && old.take.trajectories.len() == data.take.trajectories.len()
            && old.take.trajectories.iter().zip(&data.take.trajectories).all(|(a,b)|
                a.frames.shares_storage(&b.frames) && a.xyz.shares_storage(&b.xyz))) {
            self.plate = self.plate.filter(|&plate| data.analog_pending || plate < data.plates.len());
            drop_later(self.data.replace(data));
            return;
        }
        let filter = self.labels.filter.clone();
        let linked_pick = self.labels.linked_pick;
        let folds = self.data.as_ref().map(|old| panels::fold_keys(old, &self.labels.collapsed)).unwrap_or_default();
        let old_groups: std::collections::HashSet<_> = self.data.as_ref().map(|old| (0..old.groups.len())
            .map(|i| panels::FoldKey::group(old, i)).collect()).unwrap_or_default();
        let mut anchors = self.labels.list_selection.clone();
        let eligible = data.markers.iter().filter(|marker| marker.n_samples > 0).map(|marker| marker.uid).collect();
        for state in &mut anchors { state.retain(&eligible); }
        self.labels.reset(&data);
        self.labels.list_selection = anchors;
        self.labels.filter = filter;
        self.labels.linked_pick = linked_pick;
        let new_defaults: Vec<_> = self.labels.collapsed.iter().copied()
            .filter(|&i| !old_groups.contains(&panels::FoldKey::group(&data, i))).collect();
        self.labels.collapsed = panels::fold_indices(&data, &folds);
        self.labels.collapsed.extend(new_defaults);
        // Preserve a later user selection if it replaced the patch's pending selection.
        let selection = self.edit_selection.take().unwrap_or_else(|| self.uid_selection());
        drop_later(Some(std::mem::take(&mut self.lanes)));
        drop_later(Some(std::mem::take(&mut self.heat)));
        drop_later(self.data.replace(data));
        let comments = self.comment_selection.clone();
        let picked = self.picked;
        self.apply_uid_selection(&selection);
        // Data publication remaps marker UIDs; it is not a user's new marker pick.
        self.comment_selection = comments;
        self.picked = picked;
        self.plate = self.plate.filter(|&plate| self.data.as_ref()
            .is_some_and(|data| data.analog_pending || plate < data.plates.len()));
        if self.data.as_ref().is_some_and(|data| data.edit_revision == self.edit_refresh) {
            self.edit_refresh = None;
        }
    }
}

/// A small file's view data for tests: one unlabeled marker per name, frames 0..=9.
#[cfg(test)]
pub(crate) fn sample_data(path: &str, names: &[&str]) -> ViewData {
    ViewData::build(sample_take(path, names))
}

/// `sample_data` with two force plates on the floor, "P1" (x -0.6..-0.1) and "P2" (x 0.1..0.6),
/// z -0.25..0.25, forces read. P1's device has six channels (Fx … Mz): channel 2 (Fz) =
/// 100 + 10 × frame, none at frames 4 and 5; channel k ≠ 2 = 1000 × k + frame, none at frame 8
/// for k = 3 (Mx). P2's device has three channels (Fx, Fy, Fz), all 0.
#[cfg(test)]
pub(crate) fn sample_with_plates(path: &str, names: &[&str]) -> ViewData {
    use tak_core::tak::{AnalogChannel, AnalogDevice, ForcePlate};
    let plate = |name: &str, x0: f32, x1: f32| ForcePlate {
        name: name.into(),
        corners: [[x0, 0.0, -0.25], [x1, 0.0, -0.25], [x1, 0.0, 0.25], [x0, 0.0, 0.25]],
        ..Default::default()
    };
    let device = |n: u32, value: &dyn Fn(u32, u32) -> f32| AnalogDevice {
        channels: (0..n)
            .map(|k| AnalogChannel {
                name: format!("AnalogChannel{k}"),
                kind: "Analog".into(),
                dim: 1,
                frames: (0..10).collect(),
                values: (0..10).map(|f| value(k, f)).collect(),
            })
            .collect(),
    };
    let p1 = |k: u32, f: u32| match k {
        2 if f == 4 || f == 5 => f32::NAN,
        2 => 100.0 + 10.0 * f as f32,
        3 if f == 8 => f32::NAN,
        _ => 1000.0 * k as f32 + f as f32,
    };
    let mut take = sample_take(path, names);
    take.plates = vec![plate("P1", -0.6, -0.1), plate("P2", 0.1, 0.6)];
    take.analog = vec![device(6, &p1), device(3, &|_, _| 0.0)];
    ViewData::build(take)
}

/// The editable document of a `sample_take`: its tracks, frames 0–9, no streams and no labels.
#[cfg(test)]
pub(crate) fn sample_document(take: &tak_core::tak::Take) -> tak_core::edit::DocumentInput {
    use tak_core::edit::{DocumentInput, RawSample, RawTrack, RecordBytes};
    let tracks = take.trajectories.iter().map(|track| RawTrack {
        uid: track.uid, name: track.name.clone(), label: None,
        records: RecordBytes { node: Arc::from([1]), translation_header: Arc::from([2]), serialization_verified: true },
        samples: track.frames.iter().zip(&track.xyz).map(|(&frame, &xyz)| RawSample::new(frame, xyz)).collect::<Vec<_>>().into(),
    }).collect();
    DocumentInput {
        streams: Vec::new().into(), nodes_prefix: Arc::from([]), channels_prefix: Arc::from([]),
        tracks, labels: Vec::new(), first_frame: 0, last_frame: 9,
    }
}

#[cfg(test)]
pub(crate) fn sample_take(path: &str, names: &[&str]) -> tak_core::tak::Take {
    use tak_core::tak::{MarkerKind, Take, Trajectory};
    let trajectories = names
        .iter()
        .enumerate()
        .map(|(k, name)| Trajectory {
            uid: [k as u8 + 1; 16],
            name: (*name).into(),
            parent_uid: None,
            slot_raw: None,
            slot: None,
            kind: MarkerKind::Unlabeled,
            asset_uid: None,
            frames: (0..10).collect(),
            xyz: (0..10).map(|f| [k as f32 * 0.1, 1.0, f as f32 * 0.01]).collect(),
            raw16_sha256: String::new(),
            lenient_membership: false,
        })
        .collect();
    Take {
        device_sampling: Vec::new(),
        device_names: Vec::new(),
        path: path.into(),
        file_size: 0,
        metadata: vec![],
        frame_rate: 100.0,
        start_frame: 0,
        end_frame: 9,
        trajectories,
        assets: vec![],
        label_groups: vec![],
        label_groups_unread: false,
        plates: vec![],
        analog: vec![],
        warnings: vec![],
    }
}

/// Every part of a `Restore` set, for a file whose second marker is `marker` (`sample_data`).
#[cfg(test)]
pub(crate) fn sample_restore(path: &str, marker: &str) -> Restore {
    let uid = [2; 16];
    let mut comment_selection = crate::model::comment_selection::CommentSelection::default();
    comment_selection.single(1);
    let mut playback = Playback::new(0, 9, 100.0);
    playback.set_working_range(1, 8, 0.0);
    let mut list_anchors: [panels::ListSelectionState; 2] = Default::default();
    list_anchors[1].anchor = Some(uid);
    Restore {
        spot: Some(Spot {
            path: path.into(), frame: 4, pivot: [0.0; 3], yaw: 0.75, pitch: 0.25, distance: 4.0, fov_y: 0.7,
            camera_mode: (Preset::Perspective, false), selected: vec![marker.into()], primary: Some(marker.into()), plate: None,
            identities: vec![MarkerIdentity::Native { uid, parent: None, slot: None }],
        }),
        range: Some(Some((2, 6))),
        playback_controls: Some(playback.controls()),
        picked: Some(Some(1)),
        comment_selection: Some(comment_selection),
        list_anchors: Some(list_anchors),
        linked_pick: Some(panels::LinkedLabelPick { asset: None, track: Some(uid) }),
        edit_selection: Some(EditSelection { selected: [uid].into(), order: vec![uid], primary: Some(uid), armed_label: None }),
        edit_document: None,
    }
}

/// The view shows its file with all of `sample_restore`. A new field is asked for here.
#[cfg(test)]
#[track_caller]
pub(crate) fn assert_restored(view: &View, marker: &str) {
    let Restore { spot, range, playback_controls, picked, comment_selection, list_anchors, linked_pick, edit_selection, edit_document: _ }
        = sample_restore(view.path().expect("the file is shown").to_str().unwrap(), marker);
    assert_eq!(view.spot(), spot);
    assert_eq!(Some(view.range), range);
    assert_eq!(Some(view.pb.controls()), playback_controls);
    assert_eq!(Some(view.picked), picked);
    assert_eq!(Some(&view.comment_selection), comment_selection.as_ref());
    assert_eq!(Some(&view.labels.list_selection), list_anchors.as_ref());
    assert_eq!(Some(view.labels.linked_pick), linked_pick);
    assert_eq!(Some(view.edit_selection_state()), edit_selection);
}

#[cfg(test)]
mod tests;
