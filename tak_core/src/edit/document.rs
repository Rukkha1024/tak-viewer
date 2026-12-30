use crate::tak::{Take, Uid};
mod definitions;
pub use definitions::{validate_additional_name, validate_additional_set_name, validate_new_marker_name, DefinitionEdit};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

static NEXT_DOCUMENT: AtomicU64 = AtomicU64::new(1);
static NEXT_REVISION: AtomicU64 = AtomicU64::new(1);

/// Identity of one opened document. A reopen gets a new identity unless its session is restored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DocumentId(u64);
/// Identity of an immutable state. Branches and different documents never reuse an ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Revision(u64);
fn next_revision() -> Revision { Revision(NEXT_REVISION.fetch_add(1, Ordering::Relaxed)) }

/// Label identity: a parent asset UID and its signed slot, not a display name.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LabelKey { pub parent: Uid, pub slot: i32 }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeclaredLabel { pub key: LabelKey, pub name: String }

/// Exact on-disk little-endian frame and XYZ bytes. Float bit patterns are never normalized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawSample(pub [u8; 16]);
impl RawSample {
    pub fn frame(self) -> u32 { u32::from_le_bytes(self.0[..4].try_into().expect("four-byte slice")) }
    pub fn xyz(self) -> [f32; 3] {
        std::array::from_fn(|i| f32::from_bits(u32::from_le_bytes(self.0[4 + i * 4..8 + i * 4].try_into().expect("four-byte slice"))))
    }
    pub fn new(frame: u32, xyz: [f32; 3]) -> Self {
        let mut raw = [0; 16];
        raw[..4].copy_from_slice(&frame.to_le_bytes());
        for (i, value) in xyz.iter().enumerate() { raw[4 + i * 4..8 + i * 4].copy_from_slice(&value.to_bits().to_le_bytes()); }
        Self(raw)
    }
}

/// Raw node and Translation header, including opaque bytes. Kept byte-for-byte for writing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordBytes {
    pub node: Arc<[u8]>,
    pub translation_header: Arc<[u8]>,
    /// Set when record boundaries and marker membership are verified.
    pub serialization_verified: bool,
}
/// One trajectory in original stream order. Changes replace only touched tracks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawTrack {
    pub uid: Uid,
    pub name: String,
    pub label: Option<LabelKey>,
    pub records: RecordBytes,
    pub samples: Arc<[RawSample]>,
}
/// Original stream reference, including duplicates, in file order. Contents remain in source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StreamRef { pub index: usize, pub name: String }
/// Strictly parsed source information supplied by a background loader. Opaque stream prefixes,
/// declarations and unknown bytes remain available to a writer via the original source/records.
#[derive(Clone, Debug)]
pub struct DocumentInput {
    pub streams: Arc<[StreamRef]>,
    pub nodes_prefix: Arc<[u8]>,
    pub channels_prefix: Arc<[u8]>,
    pub tracks: Vec<RawTrack>,
    pub labels: Vec<DeclaredLabel>,
    pub first_frame: u32,
    pub last_frame: u32,
}

/// Marker tracks and declaration prefixes that replace the original input's marker base.
/// The original input stays for frame bounds, declarations, source streams and creation proofs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkerBase {
    tracks: Vec<RawTrack>,
    nodes_prefix: Arc<[u8]>,
    channels_prefix: Arc<[u8]>,
}
impl MarkerBase {
    pub fn new(tracks: Vec<RawTrack>, nodes_prefix: Arc<[u8]>, channels_prefix: Arc<[u8]>) -> Self {
        Self { tracks, nodes_prefix, channels_prefix }
    }
    pub fn tracks(&self) -> &[RawTrack] { &self.tracks }
    pub fn nodes_prefix(&self) -> &[u8] { &self.nodes_prefix }
    pub fn channels_prefix(&self) -> &[u8] { &self.channels_prefix }
}

#[derive(Debug)]
pub(super) struct PatternSource {
    pub(super) fps: f64,
    pub(super) skeletons: Vec<Uid>,
    pub(super) conventional_39: Vec<Uid>,
    pub(super) assets: Vec<PatternAsset>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct PatternAsset {
    pub(super) uid: Uid,
    pub(super) declaration: Option<String>,
    pub(super) marker_joints: Vec<(i32, u32)>,
    pub(super) links: Vec<(u32, u32)>,
}

impl PatternSource {
    pub(super) fn from_take(take: &Take) -> Self {
        let conventional_39 = match take.assets.as_slice() {
            [asset] if asset.markerset_name.as_deref() == Some(super::pattern::long::DECLARATION) => vec![asset.uid],
            _ => Vec::new(),
        };
        let assets = take.assets.iter().map(|asset| {
            let mut marker_joints = Vec::new();
            let mut links = Vec::new();
            if let Some(model) = asset.labeling_model() {
                marker_joints.extend(model.constraints.iter().filter(|c| c.primary && c.enabled)
                    .map(|m| (m.slot, m.joint_id)));
                links.extend(model.joints.iter().filter(|j| j.id != j.parent && j.parent != 0)
                    .map(|j| (j.id, j.parent)));
            }
            PatternAsset { uid: asset.uid, declaration: asset.markerset_name.clone(), marker_joints, links }
        }).collect();
        Self { fps: take.frame_rate, skeletons: take.assets.iter().map(|asset| asset.uid).collect(),
            conventional_39, assets }
    }

    fn matches(&self, shown: &Take) -> bool {
        let other = Self::from_take(shown);
        self.fps.to_bits() == other.fps.to_bits() && self.skeletons == other.skeletons
            && self.conventional_39 == other.conventional_39 && self.assets == other.assets
    }
}

/// Validated once off-thread, then installed by swapping small owned handles on the UI thread.
#[derive(Clone)]
pub struct PreparedInput {
    source_path: Option<PathBuf>,
    input: Arc<DocumentInput>,
    tracks: HashMap<Uid, Arc<RawTrack>>,
    labels: HashMap<LabelKey, DeclaredLabel>,
    label_tracks: HashMap<LabelKey, Vec<Uid>>,
    order: Arc<[Uid]>,
    pattern_source: Option<Arc<PatternSource>>,
    first_points: Option<crate::takm::FirstPoints>,
}
impl PreparedInput {
    pub(crate) fn document_input(&self) -> &DocumentInput { &self.input }
    /// Reparse the proposed output before replacing a file or sending a remote patch.
    pub(crate) fn verify_saved_markers(&self, snapshot: &DocumentSnapshot) -> Result<(), EditError> {
        let input = snapshot.input().ok_or(EditError::NotLoaded)?;
        let prefix = snapshot.definition_prefix().unwrap_or(snapshot.base_nodes_prefix());
        if self.input.nodes_prefix.get(5..) != prefix.get(5..) || self.labels != snapshot.state.labels {
            return Err(EditError::UnsupportedLayout);
        }
        let added = if snapshot.definition_prefix().is_some() {
            let count = |bytes: &[u8]| crate::tak::nodes::label_groups(bytes)
                .map(|rows| rows.len() as i64).map_err(|_| EditError::UnsupportedLayout);
            count(prefix)? - count(&input.nodes_prefix)?
        } else { 0 };
        super::save::verify_counts(snapshot.base_nodes_prefix(), snapshot.base_channels_prefix(),
            snapshot.base_tracks().len(), &self.input.nodes_prefix, &self.input.channels_prefix,
            self.tracks.len(), added)?;
        if self.tracks.len() != snapshot.state.tracks.len() {
            return Err(EditError::UnsupportedLayout);
        }
        for t in snapshot.tracks() {
            let other = self.tracks.get(&t.uid).ok_or(EditError::UnsupportedLayout)?;
            if t.name != other.name || t.label != other.label || t.samples != other.samples
                || t.records.node != other.records.node
            {
                return Err(EditError::UnsupportedLayout);
            }
        }
        Ok(())
    }

    pub fn new(input: DocumentInput) -> Result<Self, EditError> {
        if input.first_frame > input.last_frame { return Err(EditError::InvalidRange); }
        let mut tracks = HashMap::new();
        for t in &input.tracks {
            validate_track(t, input.first_frame, input.last_frame)?;
            if tracks.insert(t.uid, Arc::new(t.clone())).is_some() { return Err(EditError::DuplicateUid); }
        }
        let mut labels = HashMap::new();
        for label in &input.labels {
            if labels.insert(label.key, label.clone()).is_some() { return Err(EditError::DuplicateLabel); }
        }
        let label_tracks = index_label_tracks(&tracks);
        let order = input.tracks.iter().map(|t| t.uid).collect::<Vec<_>>().into();
        Ok(Self { source_path: None, input: Arc::new(input), tracks, labels, label_tracks, order, pattern_source: None, first_points: None })
    }
    pub(crate) fn for_source(mut self, path: PathBuf) -> Self { self.source_path = Some(path); self }
    pub(crate) fn with_first_points(mut self, first_points: Option<crate::takm::FirstPoints>) -> Self {
        self.first_points = first_points;
        self
    }
    pub fn first_points(&self) -> Option<crate::takm::FirstPoints> { self.first_points }

    /// Bind the coordinates to their native rate and structural Skeleton parents.
    #[doc(hidden)]
    pub fn with_pattern_source(mut self, fps: f64, skeletons: Vec<Uid>) -> Self {
        self.set_pattern_source(fps, skeletons, Vec::new());
        self
    }

    pub(super) fn set_pattern_source(&mut self, fps: f64, skeletons: Vec<Uid>, conventional_39: Vec<Uid>) {
        self.bind_pattern_source(PatternSource { fps, skeletons, conventional_39, assets: Vec::new() });
    }

    pub(super) fn bind_pattern_source(&mut self, source: PatternSource) {
        self.pattern_source = Some(Arc::new(source));
    }

    /// Hide recorded points in a private benchmark input, after comparing it with the source view.
    /// Each run must be strictly inside the take and have recorded points on both sides.
    #[doc(hidden)]
    pub fn with_benchmark_sample_hides(mut self, runs: &[(Uid, u32, u32)]) -> Result<Self, EditError> {
        let input = Arc::make_mut(&mut self.input);
        let mut seen = HashSet::new();
        for &(uid, first, last) in runs {
            if first <= input.first_frame || last >= input.last_frame || first > last {
                return Err(EditError::InvalidRange);
            }
            if !seen.insert(uid) { return Err(EditError::DuplicateUid); }
            let track = input.tracks.iter_mut().find(|track| track.uid == uid)
                .ok_or(EditError::BeforeMismatch)?;
            let begin = track.samples.partition_point(|sample| sample.frame() < first);
            let end = track.samples.partition_point(|sample| sample.frame() <= last);
            if !track.records.serialization_verified
                || begin == 0 || end == track.samples.len()
                || end - begin != (last - first) as usize + 1
                || track.samples[begin - 1].frame() != first - 1
                || track.samples[end].frame() != last + 1
            {
                return Err(EditError::UnsupportedLayout);
            }
            track.samples = track.samples[..begin].iter().chain(&track.samples[end..]).copied().collect();
            self.tracks.insert(uid, Arc::new(track.clone()));
        }
        Ok(self)
    }

    /// Run on a worker after analog attachment, before installing records for an already shown
    /// file. Detect changes in displayed marker data; this is not a whole-file identity check.
    pub fn matches_shown_take(&self, shown: &Take) -> bool {
        // A fresh view can reuse a closed document under another spelling of the same file.
        if self.source_path.as_ref().is_some_and(|p| {
            p != &shown.path && !crate::take_paths::same_existing(p, &shown.path)
        })
            || shown.start_frame != self.input.first_frame as i64
            || shown.end_frame != self.input.last_frame as i64
            || self.pattern_source.as_ref().is_some_and(|source| !source.matches(shown))
            || shown.trajectories.len() != self.tracks.len() { return false; }
        let mut seen = HashSet::new();
        shown.trajectories.iter().all(|track| {
            if !seen.insert(track.uid) { return false; }
            let Some(raw) = self.tracks.get(&track.uid) else { return false };
            if raw.name != track.name || raw.samples.len() != track.frames.len() || track.xyz.len() != track.frames.len() { return false; }
            let shown_label = match (track.parent_uid, track.slot) {
                (Some(parent), Some(slot)) if parent != [0; 16] => Some(LabelKey { parent, slot }),
                _ => None,
            };
            if raw.records.serialization_verified && shown_label != raw.label { return false; }
            raw.samples.iter().zip(track.frames.iter().zip(&track.xyz)).all(|(sample, (&frame, xyz))| {
                sample.frame() == frame && sample.xyz().map(f32::to_bits) == xyz.map(f32::to_bits)
            })
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditSelection {
    pub selected: BTreeSet<Uid>,
    /// Selected UIDs in selection order, oldest first; the primary UID is last.
    pub order: Vec<Uid>,
    pub primary: Option<Uid>,
    pub armed_label: Option<LabelKey>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AffectedFrames { pub first: u32, pub last: u32 }
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditResult { pub tracks: usize, pub samples: usize, pub gaps: usize, pub skipped: usize, pub message: String }

/// A part an edit left out, for the status line.
pub struct LeftOut<'a> { pub name: &'a str, pub frames: Option<(u32, u32)>, pub reason: &'a str }

/// Marker names and frames first, the same reason said once. The short text ends with a count
/// after three parts. The full text has one line for each part.
pub fn left_out_text(parts: &[LeftOut], unit: &str) -> (String, String) {
    const SHORT: usize = 3;
    const LINES: usize = 30;
    let place = |part: &LeftOut| {
        let name = if part.name.is_empty() { "이름 없는 마커" } else { part.name };
        part.frames.map_or_else(|| name.to_owned(), |(a, b)| if a == b { format!("{name} {a}") } else { format!("{name} {a}–{b}") })
    };
    let mut groups: Vec<(&str, Vec<String>)> = Vec::new();
    for part in parts.iter().take(SHORT) {
        match groups.iter_mut().find(|(reason, _)| *reason == part.reason) {
            Some((_, places)) => places.push(place(part)),
            None => groups.push((part.reason, vec![place(part)])),
        }
    }
    let mut short: String = groups.iter().map(|(reason, places)| format!(" · {}: {reason}", places.join(", "))).collect();
    let mut full: Vec<String> = parts.iter().take(LINES).map(|part| format!("{}: {}", place(part), part.reason)).collect();
    if parts.len() > SHORT { short.push_str(&format!(" · 외 {}{unit}", parts.len() - SHORT)); }
    if parts.len() > LINES { full.push(format!("외 {}{unit}", parts.len() - LINES)); }
    (short, full.join("\n"))
}

/// The marker's name when one marker changed, else how many did.
pub(crate) fn changed_text(changes: &[TrackChange]) -> String {
    match changes {
        [TrackChange { before: Some(track), .. }] if !track.name.is_empty() => track.name.clone(),
        _ => format!("{} tracks", changes.len()),
    }
}

/// `None` before/after means creating/removing a trajectory and its records.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackChange { pub uid: Uid, pub before: Option<Arc<RawTrack>>, pub after: Option<Arc<RawTrack>> }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditError {
    NotLoaded,
    AlreadyLoaded,
    StaleRevision,
    WrongDocument,
    DuplicateUid,
    DuplicateLabel,
    MissingDeclaration,
    AmbiguousLabel,
    InvalidFrameOrder,
    InvalidRange,
    BeforeMismatch,
    UnsupportedLayout,
    UnverifiedMarkers(usize),
    NoChange,
    FileChangedOnDisk,
    Other(String),
}

// Save after undo may need to remove a group absent from the current revision.
type CreatedGroups = Arc<std::sync::Mutex<HashMap<Uid, Arc<[u8]>>>>;
// First points belong to the saved file, not to one edit revision: every snapshot shares them.
type FirstPointsCell = Arc<std::sync::Mutex<Option<crate::takm::FirstPoints>>>;

#[derive(Clone, Debug)]
struct State {
    created_groups: CreatedGroups,
    // Sparse C3D lineage travels with the immutable undo state. No map for TAK/TAKM.
    origins: Option<Arc<HashMap<(Uid, u32), Uid>>>,
    definition_prefix: Option<Arc<[u8]>>,
    first_points: FirstPointsCell,
    revision: Revision,
    input: Option<Arc<DocumentInput>>,
    tracks: HashMap<Uid, Arc<RawTrack>>,
    labels: HashMap<LabelKey, DeclaredLabel>,
    label_tracks: HashMap<LabelKey, Vec<Uid>>,
    order: Arc<[Uid]>,
    pattern_source: Option<Arc<PatternSource>>,
    marker_base: Option<Arc<MarkerBase>>,
    marker_bases: Arc<std::sync::Mutex<Vec<Arc<MarkerBase>>>>,
    created_uids: Arc<std::sync::Mutex<HashSet<Uid>>>,
}
/// Cheap immutable input for an operation; shares unchanged records and sample arrays.
#[derive(Clone, Debug)]
pub struct DocumentSnapshot { id: DocumentId, state: Arc<State> }
impl DocumentSnapshot {
    pub(crate) fn point_origin(&self, uid: Uid, frame: u32) -> Uid {
        self.state.origins.as_ref().and_then(|map| map.get(&(uid, frame))).copied().unwrap_or(uid)
    }
    pub fn document_id(&self) -> DocumentId { self.id }
    pub fn revision(&self) -> Revision { self.state.revision }
    pub fn is_loaded(&self) -> bool { self.state.input.is_some() }
    pub(super) fn same_observations(&self, other: &Self) -> bool {
        self.revision() == other.revision() && self.shares_pattern_input(other)
    }
    pub(super) fn shares_pattern_input(&self, other: &Self) -> bool {
        self.id == other.id
            && self.state.pattern_source.as_ref().zip(other.state.pattern_source.as_ref())
                .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
            && match (&self.state.input, &other.state.input) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            }
    }
    pub fn input(&self) -> Option<&DocumentInput> { self.state.input.as_deref() }
    pub fn track(&self, uid: &Uid) -> Option<&Arc<RawTrack>> { self.state.tracks.get(uid) }
    pub fn tracks(&self) -> impl Iterator<Item = &Arc<RawTrack>> { self.state.tracks.values() }
    pub fn track_order(&self) -> &[Uid] { &self.state.order }
    pub(super) fn pattern_source(&self) -> Option<&PatternSource> { self.state.pattern_source.as_deref() }
    pub fn label(&self, key: &LabelKey) -> Option<&DeclaredLabel> { self.state.labels.get(key) }
    pub fn labels(&self) -> impl Iterator<Item = &DeclaredLabel> { self.state.labels.values() }
    /// More than one UID means the label is ambiguous and an edit must reject it.
    pub fn track_uids_for_label(&self, key: &LabelKey) -> &[Uid] { self.state.label_tracks.get(key).map_or(&[], Vec::as_slice) }
    /// Tracks that count as original for validation and creation: the active marker base.
    pub(crate) fn base_tracks(&self) -> &[RawTrack] {
        match &self.state.marker_base {
            Some(base) => base.tracks(),
            None => self.state.input.as_ref().map_or(&[], |input| &input.tracks),
        }
    }
    pub(crate) fn base_nodes_prefix(&self) -> &[u8] {
        match &self.state.marker_base {
            Some(base) => base.nodes_prefix(),
            None => self.state.input.as_ref().map_or(&[], |input| &input.nodes_prefix),
        }
    }
    pub(crate) fn base_channels_prefix(&self) -> &[u8] {
        match &self.state.marker_base {
            Some(base) => base.channels_prefix(),
            None => self.state.input.as_ref().map_or(&[], |input| &input.channels_prefix),
        }
    }
    pub(crate) fn active_marker_base(&self) -> Option<Arc<MarkerBase>> { self.state.marker_base.clone() }
    pub(crate) fn replaced_bases(&self) -> Vec<Arc<MarkerBase>> {
        self.state.marker_bases.lock().map(|bases| bases.clone()).unwrap_or_default()
    }
    pub(crate) fn has_replaced_base(&self) -> bool { !self.replaced_bases().is_empty() }
    pub(crate) fn created_uids(&self) -> HashSet<Uid> {
        self.state.created_uids.lock().map(|uids| uids.clone()).unwrap_or_default()
    }
    pub(crate) fn is_c3d_lineage(&self) -> bool { self.state.origins.is_some() }
    pub(crate) fn frame_rate(&self) -> Option<f64> { self.state.pattern_source.as_ref().map(|source| source.fps) }
    pub fn first_points(&self) -> Option<crate::takm::FirstPoints> {
        self.state.first_points.lock().ok().and_then(|points| *points)
    }
}

/// An open document, independent of `ViewData` and its analog attachment. Cloning is O(1).
#[derive(Clone, Debug)]
pub struct EditDocument {
    /// Native input and last output must follow the document through undo and reopen.
    pub c3d: Option<Arc<std::sync::Mutex<crate::c3d::Opened>>>,
    id: DocumentId,
    source_path: PathBuf,
    save_path: Option<PathBuf>,
    current: Arc<State>,
    saved: Arc<State>,
}
impl EditDocument {
    /// Does not read or copy a file. Install verified records later on a worker.
    pub fn unloaded(source_path: PathBuf) -> Self {
        let state = Arc::new(State { created_groups: Default::default(), origins: None, definition_prefix: None, first_points: Default::default(), revision: next_revision(), input: None, tracks: HashMap::new(), labels: HashMap::new(), label_tracks: HashMap::new(), order: Arc::from([]), pattern_source: None, marker_base: None, marker_bases: Default::default(), created_uids: Default::default() });
        Self { c3d: None, id: DocumentId(NEXT_DOCUMENT.fetch_add(1, Ordering::Relaxed)), source_path, save_path: None, current: state.clone(), saved: state }
    }
    pub fn id(&self) -> DocumentId { self.id }
    pub fn source_path(&self) -> &Path { &self.source_path }
    pub fn save_path(&self) -> Option<&Path> { self.save_path.as_deref() }
    pub fn revision(&self) -> Revision { self.current.revision }
    pub fn saved_revision(&self) -> Revision { self.saved.revision }
    pub fn is_dirty(&self) -> bool { self.current.revision != self.saved.revision }
    pub fn snapshot(&self) -> DocumentSnapshot { DocumentSnapshot { id: self.id, state: self.current.clone() } }
    pub fn saved_snapshot(&self) -> DocumentSnapshot { DocumentSnapshot { id: self.id, state: self.saved.clone() } }
    pub fn first_points(&self) -> Option<crate::takm::FirstPoints> {
        self.current.first_points.lock().ok().and_then(|points| *points)
    }

    /// Convenience for worker-side setup. Do not scan input on the drawing thread.
    pub fn install_input(&mut self, expected: Revision, input: DocumentInput) -> Result<(), EditError> {
        self.install_prepared(expected, PreparedInput::new(input)?)
    }
    /// Install a worker-validated input in O(1), provided the document has not changed.
    pub fn install_prepared(&mut self, expected: Revision, prepared: PreparedInput) -> Result<(), EditError> {
        if self.revision() != expected { return Err(EditError::StaleRevision); }
        if self.current.input.is_some() { return Err(EditError::AlreadyLoaded); }
        if prepared.source_path.as_ref().is_some_and(|path| path != &self.source_path) { return Err(EditError::WrongDocument); }
        let state = Arc::new(State { created_groups: Default::default(), origins: (self.c3d.is_some() || crate::c3d::command::is_c3d(&self.source_path)).then(Default::default), definition_prefix: None, first_points: Arc::new(std::sync::Mutex::new(prepared.first_points)), revision: expected, input: Some(prepared.input), tracks: prepared.tracks, labels: prepared.labels, label_tracks: prepared.label_tracks, order: prepared.order, pattern_source: prepared.pattern_source, marker_base: None, marker_bases: Default::default(), created_uids: Default::default() });
        self.current = state.clone();
        self.saved = state;
        Ok(())
    }
    /// Publish one already prepared edit or its inverse in O(1). A stale result changes nothing.
    pub fn apply(&mut self, patch: &EditPatch, redo: bool) -> Result<(), EditError> {
        if self.id != patch.id { return Err(EditError::WrongDocument); }
        let (from, to) = if redo { (&patch.before, &patch.after) } else { (&patch.after, &patch.before) };
        if self.revision() != from.revision { return Err(EditError::StaleRevision); }
        if redo {
            let after = DocumentSnapshot { id: self.id, state: to.clone() };
            if let Ok(mut uids) = to.created_uids.lock() {
                for change in patch.changes.iter() {
                    if change.before.is_none() && change.after.is_some()
                        && !after.base_tracks().iter().any(|track| track.uid == change.uid) {
                        uids.insert(change.uid);
                    }
                }
            }
        }
        self.current = to.clone();
        Ok(())
    }
    /// Record the snapshot actually written, even if a newer edit exists. The newer edit remains dirty.
    pub fn mark_saved(&mut self, written: &DocumentSnapshot, path: PathBuf) -> Result<(), EditError> {
        if written.id != self.id { return Err(EditError::WrongDocument); }
        // A C3D can copy the retained source bytes before any marker edit.
        if !written.is_loaded() && !((self.c3d.is_some() || crate::c3d::command::is_c3d(&self.source_path))
            && (crate::c3d::command::is_c3d(&path) || crate::takm::is_takm_path(&path)) && Arc::ptr_eq(&written.state, &self.current)) {
            return Err(EditError::NotLoaded);
        }
        self.saved = written.state.clone();
        self.save_path = Some(path);
        Ok(())
    }
    /// Record the first points of the file now on disk; all snapshots of this document share them.
    pub fn set_first_points(&mut self, first_points: Option<crate::takm::FirstPoints>) {
        for state in [&self.current, &self.saved] {
            if let Ok(mut points) = state.first_points.lock() { *points = first_points; }
        }
    }
    /// Discard unsaved changes. The caller must also remove this document's discarded history.
    pub fn discard_unsaved(&mut self) { self.current = self.saved.clone(); }
}

fn validate_track(track: &RawTrack, first: u32, last: u32) -> Result<(), EditError> {
    let mut previous = None;
    for sample in track.samples.iter() {
        let frame = sample.frame();
        if frame < first || frame > last || previous.is_some_and(|p| frame <= p) { return Err(EditError::InvalidFrameOrder); }
        previous = Some(frame);
    }
    Ok(())
}

fn index_label_tracks(tracks: &HashMap<Uid, Arc<RawTrack>>) -> HashMap<LabelKey, Vec<Uid>> {
    let mut result: HashMap<LabelKey, Vec<Uid>> = HashMap::new();
    for track in tracks.values() {
        if let Some(key) = track.label { result.entry(key).or_default().push(track.uid); }
    }
    for ids in result.values_mut() { ids.sort_unstable(); }
    result
}

fn changes_fit_range(before: Option<&RawTrack>, after: Option<&RawTrack>, range: AffectedFrames) -> bool {
    let left = before.map_or(&[][..], |t| &t.samples);
    let right = after.map_or(&[][..], |t| &t.samples);
    let (mut i, mut j) = (0, 0);
    while i < left.len() || j < right.len() {
        let a = left.get(i).map(|s| s.frame());
        let b = right.get(j).map(|s| s.frame());
        let frame = match (a, b) {
            (Some(x), Some(y)) if x == y => { let changed = left[i] != right[j]; i += 1; j += 1; if !changed { continue; } x }
            (Some(x), Some(y)) if x < y => { i += 1; x }
            (Some(_), Some(y)) => { j += 1; y }
            (Some(x), None) => { i += 1; x }
            (None, Some(y)) => { j += 1; y }
            (None, None) => break,
        };
        if frame < range.first || frame > range.last { return false; }
    }
    true
}

/// An atomic transaction, prepared off the UI thread. Both immutable states share unchanged tracks.
#[derive(Clone, Debug)]
pub struct EditPatch {
    id: DocumentId,
    before: Arc<State>,
    after: Arc<State>,
    pub changes: Arc<[TrackChange]>,
    pub selection_before: EditSelection,
    pub selection_after: EditSelection,
    pub affected: AffectedFrames,
    pub result: EditResult,
}
impl EditPatch {
    /// The staged append changes declarations alone. Keep assignment changes in source-first order.
    pub(super) fn start_before_definition(&mut self, original: &DocumentSnapshot) {
        debug_assert_eq!(self.id, original.id);
        debug_assert_eq!(self.before.revision, original.revision());
        self.before = original.state.clone();
    }

    /// Fold validated consecutive row edits. Keep the final state including declaration changes.
    pub(super) fn start_at(&mut self, start: &DocumentSnapshot, selected: EditSelection, touched: BTreeSet<Uid>) {
        debug_assert_eq!(self.id, start.id);
        self.before = start.state.clone();
        self.selection_before = selected;
        self.changes = touched.into_iter().filter_map(|uid| {
            let before = self.before.tracks.get(&uid).cloned();
            let after = self.after.tracks.get(&uid).cloned();
            (before != after).then_some(TrackChange { uid, before, after })
        }).collect::<Vec<_>>().into();
        self.result.tracks = self.changes.len();
    }

    pub fn prepare(snapshot: &DocumentSnapshot, changes: Vec<TrackChange>, selection_before: EditSelection, selection_after: EditSelection, affected: AffectedFrames, result: EditResult) -> Result<Self, EditError> {
        let input = snapshot.input().ok_or(EditError::NotLoaded)?;
        if affected.first > affected.last || affected.first < input.first_frame || affected.last > input.last_frame { return Err(EditError::InvalidRange); }
        for name in ["Nodes.dat", "Channels.dat"] {
            if input.streams.iter().filter(|s| s.name == name).count() > 1 { return Err(EditError::UnsupportedLayout); }
        }
        let unverified = changes.iter().filter(|change| {
            [&change.before, &change.after].into_iter().flatten().any(|t| !t.records.serialization_verified)
        }).count();
        if unverified > 0 { return Err(EditError::UnverifiedMarkers(unverified)); }
        let mut tracks = snapshot.state.tracks.clone();
        let mut order = snapshot.state.order.to_vec();
        let mut touched = HashSet::new();
        let mut changed = false;
        for change in &changes {
            if !touched.insert(change.uid) { return Err(EditError::DuplicateUid); }
            if tracks.get(&change.uid) != change.before.as_ref() { return Err(EditError::BeforeMismatch); }
            for track in [&change.before, &change.after].into_iter().flatten() {
                if track.uid != change.uid { return Err(EditError::BeforeMismatch); }
                validate_track(track, input.first_frame, input.last_frame)?;
            }
            if let (Some(before), Some(after)) = (&change.before, &change.after) {
                if before.name != after.name || before.label != after.label || before.records != after.records {
                    return Err(EditError::UnsupportedLayout);
                }
            }
            if let (None, Some(after)) = (&change.before, &change.after) {
                if let Some(key) = after.label {
                    if !snapshot.state.labels.contains_key(&key) { return Err(EditError::MissingDeclaration); }
                    if tracks.values().any(|track| track.label == Some(key)) { return Err(EditError::AmbiguousLabel); }
                }
            }
            if change.before.is_some() && change.after.is_none() && snapshot.base_tracks().iter().any(|t| t.uid == change.uid) {
                return Err(EditError::UnsupportedLayout);
            }
            if !changes_fit_range(change.before.as_deref(), change.after.as_deref(), affected) { return Err(EditError::InvalidRange); }
            if change.before != change.after { changed = true; }
            match &change.after {
                Some(track) => { if change.before.is_none() { order.push(change.uid); } tracks.insert(change.uid, track.clone()); },
                None => { tracks.remove(&change.uid); order.retain(|uid| *uid != change.uid); }
            }
        }
        if !changed { return Err(EditError::NoChange); }
        let label_tracks = index_label_tracks(&tracks);
        let mut origins = snapshot.state.origins.clone();
        if let Some(map) = origins.as_mut().filter(|m| !m.is_empty()) {
            Arc::make_mut(map).retain(|(uid, frame), _| {
                if !touched.contains(uid) || *frame < affected.first || *frame > affected.last { return true; }
                let sample = |t: &Arc<RawTrack>| t.samples.binary_search_by_key(frame, |s| s.frame()).ok().map(|i| t.samples[i]);
                tracks.get(uid).and_then(sample).is_some_and(|s| snapshot.track(uid).and_then(sample) == Some(s))
            });
        }
        let after = Arc::new(State { created_groups: snapshot.state.created_groups.clone(), origins: origins, definition_prefix: snapshot.state.definition_prefix.clone(), first_points: snapshot.state.first_points.clone(), revision: next_revision(), input: snapshot.state.input.clone(), tracks, labels: snapshot.state.labels.clone(), label_tracks, order: order.into(), pattern_source: snapshot.state.pattern_source.clone(), marker_base: snapshot.state.marker_base.clone(), marker_bases: snapshot.state.marker_bases.clone(), created_uids: snapshot.state.created_uids.clone() });
        Ok(Self { id: snapshot.id, before: snapshot.state.clone(), after, changes: changes.into(), selection_before, selection_after, affected, result })
    }
    /// Install a new marker base as one undo state, sharing unchanged document records.
    pub(super) fn with_marker_base(
        snapshot: &DocumentSnapshot,
        tracks: Vec<RawTrack>,
        base: MarkerBase,
        definition_prefix: Option<Arc<[u8]>>,
        selection_before: EditSelection,
        selection_after: EditSelection,
        affected: AffectedFrames,
        result: EditResult,
    ) -> Result<Self, EditError> {
        let mut track_map = HashMap::with_capacity(tracks.len());
        let mut order = Vec::with_capacity(tracks.len());
        for track in tracks {
            if track_map.insert(track.uid, Arc::new(track.clone())).is_some() { return Err(EditError::DuplicateUid); }
            order.push(track.uid);
        }
        let label_tracks = index_label_tracks(&track_map);
        let base = Arc::new(base);
        if let Ok(mut bases) = snapshot.state.marker_bases.lock() {
            if !bases.iter().any(|known| known == &base) { bases.push(base.clone()); }
        }
        let after = Arc::new(State {
            created_groups: snapshot.state.created_groups.clone(),
            origins: snapshot.state.origins.clone(),
            definition_prefix,
            first_points: snapshot.state.first_points.clone(),
            revision: next_revision(),
            input: snapshot.state.input.clone(),
            tracks: track_map,
            labels: snapshot.state.labels.clone(),
            label_tracks,
            order: order.clone().into(),
            pattern_source: snapshot.state.pattern_source.clone(),
            marker_base: Some(base),
            marker_bases: snapshot.state.marker_bases.clone(),
            created_uids: snapshot.state.created_uids.clone(),
        });
        let mut changes = Vec::new();
        let mut seen = HashSet::new();
        for uid in snapshot.state.order.iter().copied().chain(order.iter().copied()) {
            if !seen.insert(uid) { continue; }
            let before = snapshot.state.tracks.get(&uid).cloned();
            let after_track = after.tracks.get(&uid).cloned();
            if before != after_track { changes.push(TrackChange { uid, before, after: after_track }); }
        }
        Ok(Self { id: snapshot.id, before: snapshot.state.clone(), after, changes: changes.into(),
            selection_before, selection_after, affected, result })
    }
    pub fn document_id(&self) -> DocumentId { self.id }
    pub fn before_revision(&self) -> Revision { self.before.revision }

    /// Record actual operations, including ties where XYZ cannot identify a donor.
    pub(crate) fn with_transfers(mut self, moves: impl FnOnce(&[TrackChange]) -> Vec<(Uid, Uid, u32)>) -> Self {
        if let Some(before) = &self.before.origins {
            let after = Arc::make_mut(&mut self.after);
            let map = Arc::make_mut(after.origins.as_mut().expect("same document"));
            for (from, to, frame) in moves(&self.changes) {
                let origin = before.get(&(from, frame)).copied().unwrap_or(from);
                if origin == to { map.remove(&(to, frame)); }
                else { map.insert((to, frame), origin); }
            }
        }
        self
    }
    pub fn after_revision(&self) -> Revision { self.after.revision }
    pub fn before_snapshot(&self) -> DocumentSnapshot { DocumentSnapshot { id: self.id, state: self.before.clone() } }
    pub fn after_snapshot(&self) -> DocumentSnapshot { DocumentSnapshot { id: self.id, state: self.after.clone() } }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn uid(n: u8) -> Uid { [n; 16] }
    fn track(n: u8, frames: &[u32]) -> RawTrack {
        RawTrack {
            uid: uid(n), name: format!("M{n}"), label: None,
            records: RecordBytes { node: Arc::from([n, 1]), translation_header: Arc::from([n, 2]), serialization_verified: true },
            samples: frames.iter().map(|&f| RawSample::new(f, [f32::from_bits(0x7fc0_1234), -0.0, f as f32])).collect::<Vec<_>>().into(),
        }
    }
    fn input() -> DocumentInput {
        DocumentInput { streams: vec![StreamRef { index: 4, name: "Unknown.dat".into() }, StreamRef { index: 7, name: "Unknown.dat".into() }].into(), nodes_prefix: Arc::from([1, 2]), channels_prefix: Arc::from([3, 4]), tracks: vec![track(1, &[1, 3]), track(2, &[2])], labels: vec![DeclaredLabel { key: LabelKey { parent: uid(7), slot: -2 }, name: "same".into() }, DeclaredLabel { key: LabelKey { parent: uid(8), slot: -2 }, name: "same".into() }], first_frame: 0, last_frame: 10 }
    }
    fn document() -> EditDocument {
        let mut d = EditDocument::unloaded("a.tak".into());
        d.install_input(d.revision(), input()).unwrap();
        d
    }
    fn patch(s: &DocumentSnapshot, uid: Uid, frames: &[u32]) -> EditPatch {
        let before = s.track(&uid).unwrap().clone();
        let mut after = (*before).clone();
        after.samples = frames.iter().map(|&f| RawSample::new(f, [1.0, 2.0, 3.0])).collect::<Vec<_>>().into();
        EditPatch::prepare(s, vec![TrackChange { uid, before: Some(before), after: Some(Arc::new(after)) }], EditSelection::default(), EditSelection::default(), AffectedFrames { first: 0, last: 10 }, EditResult::default()).unwrap()
    }
    #[test]
    fn raw_samples_identity_and_input_are_preserved() {
        let d = document();
        let s = d.snapshot();
        assert_eq!(s.track(&uid(1)).unwrap().samples[0].xyz()[0].to_bits(), 0x7fc0_1234);
        assert_eq!(s.track(&uid(1)).unwrap().samples[0].xyz()[1].to_bits(), (-0.0f32).to_bits());
        assert_eq!(s.input().unwrap().streams.iter().map(|s| s.index).collect::<Vec<_>>(), vec![4, 7]);
        assert_eq!(s.labels().count(), 2);
        assert_eq!(s.label(&LabelKey { parent: uid(8), slot: -2 }).unwrap().name, "same");
        assert!(!d.is_dirty());
    }
    #[test]
    fn patches_are_atomic_stale_safe_and_share_untouched_tracks() {
        let mut d = document();
        let initial = d.snapshot();
        let p = patch(&initial, uid(1), &[1, 2, 3]);
        let competing = patch(&initial, uid(2), &[2, 4]);
        assert!(Arc::ptr_eq(initial.track(&uid(2)).unwrap(), p.after_snapshot().track(&uid(2)).unwrap()));
        d.apply(&p, true).unwrap();
        assert!(d.is_dirty());
        assert_eq!(d.apply(&competing, true), Err(EditError::StaleRevision));
        assert_eq!(d.snapshot().track(&uid(2)).unwrap().samples.len(), 1);
        d.apply(&p, false).unwrap();
        assert!(!d.is_dirty());
        assert_eq!(d.snapshot().track(&uid(1)).unwrap().samples, initial.track(&uid(1)).unwrap().samples);
        d.apply(&p, true).unwrap();
        assert_eq!(d.revision(), p.after_revision());
        let mut another = document();
        assert_eq!(another.apply(&p, true), Err(EditError::WrongDocument));
    }
    #[test]
    fn savepoint_tracks_written_revision_across_later_edits_and_discard() {
        let mut d = document();
        let p = patch(&d.snapshot(), uid(1), &[1, 2, 3]);
        d.apply(&p, true).unwrap();
        let written = d.snapshot();
        let p2 = patch(&written, uid(2), &[2, 4]);
        d.apply(&p2, true).unwrap();
        d.mark_saved(&written, "a.takm".into()).unwrap();
        assert!(d.is_dirty());
        assert_eq!(d.save_path(), Some(Path::new("a.takm")));
        d.apply(&p2, false).unwrap();
        assert!(!d.is_dirty());
        d.apply(&p, false).unwrap();
        assert!(d.is_dirty());
        d.discard_unsaved();
        assert_eq!(d.revision(), written.revision());
        assert!(!d.is_dirty());
    }
    #[test]
    fn rejects_bad_input_and_bad_patches_before_publication() {
        let mut d = EditDocument::unloaded("a.tak".into());
        let rev = d.revision();
        let mut invalid = input();
        invalid.tracks[0] = track(1, &[3, 3]);
        assert_eq!(d.install_input(rev, invalid), Err(EditError::InvalidFrameOrder));
        assert!(!d.snapshot().is_loaded());
        let mut duplicate = input();
        duplicate.tracks.push(track(1, &[]));
        assert_eq!(d.install_input(rev, duplicate), Err(EditError::DuplicateUid));
        let mut duplicate = input();
        duplicate.labels.push(duplicate.labels[0].clone());
        assert_eq!(d.install_input(rev, duplicate), Err(EditError::DuplicateLabel));
        d.install_input(rev, input()).unwrap();
        let s = d.snapshot();
        let old = s.track(&uid(1)).unwrap().clone();
        let mut unsupported = (*old).clone();
        unsupported.records.serialization_verified = false;
        let change = TrackChange { uid: uid(1), before: Some(old.clone()), after: Some(Arc::new(unsupported)) };
        let prepare = |c| EditPatch::prepare(&s, c, EditSelection::default(), EditSelection::default(), AffectedFrames { first: 0, last: 10 }, EditResult::default());
        assert_eq!(prepare(vec![change]).unwrap_err(), EditError::UnverifiedMarkers(1));
        assert!(matches!(prepare(vec![TrackChange { uid: uid(1), before: Some(old.clone()), after: Some(old) }]), Err(EditError::NoChange)));
        let before = s.track(&uid(1)).unwrap().clone();
        let mut outside = (*before).clone();
        outside.samples = vec![RawSample::new(1, [0.0; 3]), RawSample::new(3, [0.0; 3])].into();
        assert!(matches!(EditPatch::prepare(&s, vec![TrackChange { uid: uid(1), before: Some(before), after: Some(Arc::new(outside)) }], EditSelection::default(), EditSelection::default(), AffectedFrames { first: 1, last: 1 }, EditResult::default()), Err(EditError::InvalidRange)));
        assert_eq!(d.revision(), rev);
    }
    #[test]
    fn new_tracks_require_declared_identity_and_keep_creation_order() {
        let mut d = document();
        let initial = d.snapshot();
        let mut created = track(3, &[2]);
        created.label = Some(LabelKey { parent: uid(9), slot: 1 });
        let prepare = |snapshot: &DocumentSnapshot, t: RawTrack| EditPatch::prepare(snapshot, vec![TrackChange { uid: t.uid, before: None, after: Some(Arc::new(t)) }], EditSelection::default(), EditSelection::default(), AffectedFrames { first: 0, last: 10 }, EditResult::default());
        assert!(matches!(prepare(&initial, created.clone()), Err(EditError::MissingDeclaration)));
        created.label = Some(LabelKey { parent: uid(7), slot: -2 });
        let p = prepare(&initial, created).unwrap();
        d.apply(&p, true).unwrap();
        assert_eq!(d.snapshot().track_order(), &[uid(1), uid(2), uid(3)]);
        assert_eq!(d.snapshot().track_uids_for_label(&LabelKey { parent: uid(7), slot: -2 }), &[uid(3)]);
        let mut duplicate = track(4, &[4]);
        duplicate.label = Some(LabelKey { parent: uid(7), slot: -2 });
        assert!(matches!(prepare(&d.snapshot(), duplicate), Err(EditError::AmbiguousLabel)));
        d.apply(&p, false).unwrap();
        assert_eq!(d.snapshot().track_order(), &[uid(1), uid(2)]);
    }
    #[test]
    fn created_uids_are_recorded_only_when_applied() {
        let mut d = document();
        let initial = d.snapshot();
        let mut created = track(3, &[2]);
        created.label = Some(LabelKey { parent: uid(7), slot: -2 });
        let prepare = |snapshot: &DocumentSnapshot, t: RawTrack| EditPatch::prepare(snapshot,
            vec![TrackChange { uid: t.uid, before: None, after: Some(Arc::new(t)) }],
            EditSelection::default(), EditSelection::default(),
            AffectedFrames { first: 0, last: 10 }, EditResult::default()).unwrap();
        let p = prepare(&initial, created.clone());
        assert!(!initial.created_uids().contains(&uid(3)));
        let q = patch(&initial, uid(1), &[1, 2, 3]);
        d.apply(&q, true).unwrap();
        assert_eq!(d.apply(&p, true).unwrap_err(), EditError::StaleRevision);
        assert!(!d.snapshot().created_uids().contains(&uid(3)));
        let mut other = document();
        let p2 = prepare(&other.snapshot(), created);
        other.apply(&p2, true).unwrap();
        assert!(other.snapshot().created_uids().contains(&uid(3)));
        other.apply(&p2, false).unwrap();
        assert!(other.snapshot().created_uids().contains(&uid(3)));
        other.apply(&p2, true).unwrap();
        assert!(other.snapshot().created_uids().contains(&uid(3)));
    }
}

#[cfg(test)]
mod left_out_tests {
    use super::{left_out_text, LeftOut};

    #[test]
    fn names_and_frames_come_first_and_the_count_covers_the_rest() {
        let part = |name, a, b, reason| LeftOut { name, frames: Some((a, b)), reason };
        let parts = [part("LTHI", 54, 99, "ends"), part("RTHI", 7, 7, "long"), part("LTHI", 120, 130, "ends"), part("C7", 1, 2, "ends")];
        let (short, full) = left_out_text(&parts, "구간");
        assert_eq!(short, " · LTHI 54–99, LTHI 120–130: ends · RTHI 7: long · 외 1구간");
        assert_eq!(full, "LTHI 54–99: ends\nRTHI 7: long\nLTHI 120–130: ends\nC7 1–2: ends");
        assert_eq!(left_out_text(&[], "구간"), (String::new(), String::new()));
        let many: Vec<_> = (0..191).map(|i| part("A", i, i, "ends")).collect();
        let (short, full) = left_out_text(&many, "구간");
        assert!(short.ends_with(" · 외 188구간") && full.lines().count() == 31 && full.ends_with("외 161구간"));
    }
}
