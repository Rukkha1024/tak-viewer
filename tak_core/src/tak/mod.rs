//! Read-only `.tak` reader. Port of the lenient Python path
//! (`scripts/marker_store_remote.py`, `src/container.py`, `src/skeleton.py`,
//! `src/records.py`, `scripts/analyze_gait_forceplate.py`, `scripts/export_forceplate_inputs.py`).
//! Never writes. Byte layout notes: `docs/FORMAT_NOTES.md` (observed, not a vendor spec).
//!
//! CONTRACT shared with `view_data` and the viewer: the public types below. Internals live in the submodules.

pub mod channels;
pub mod container;
pub mod fast_read;
pub mod metadata;
pub mod progress;
pub mod nodes;
pub mod skeleton;

use crate::file_stamp;
use crate::shared_vec::SharedVec;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};

pub type Uid = [u8; 16];

pub fn uid_hex(uid: &Uid) -> String {
    container::hex(uid)
}

#[derive(Debug)]
pub struct TakError(pub String);

impl fmt::Display for TakError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TakError {}

impl From<std::io::Error> for TakError {
    fn from(e: std::io::Error) -> Self {
        TakError(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, TakError>;

pub(crate) fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(TakError(msg.into()))
}

/// Structural marker role (`src/skeleton.py` `marker_membership`). Never from names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MarkerKind {
    /// Skeleton asset parent, signed slot > 0: Motive marker-set marker.
    Template,
    /// Skeleton asset parent, signed slot <= 0.
    SkeletonExtra,
    /// Non-zero parent that is not a Skeleton asset (LabelGroup / RigidBody member).
    OtherParent,
    /// Parent UID all zeros.
    Unlabeled,
    /// Marker node trailer profile not recognized (`metadata_reason` in Python).
    Unknown,
}

impl MarkerKind {
    /// Same strings as the Python reader's `kind` field (`None` -> "unknown").
    pub fn as_str(self) -> &'static str {
        match self {
            MarkerKind::Template => "template",
            MarkerKind::SkeletonExtra => "skeleton_extra",
            MarkerKind::OtherParent => "other_parent",
            MarkerKind::Unlabeled => "unlabeled",
            MarkerKind::Unknown => "unknown",
        }
    }
}

/// One Marker node + its Translation channel, in channel order (Python `traj_idx`).
#[derive(Clone, Debug)]
pub struct Trajectory {
    pub uid: Uid,
    pub name: String,
    pub parent_uid: Option<Uid>,
    pub slot_raw: Option<u32>,
    pub slot: Option<i32>,
    pub kind: MarkerKind,
    /// Skeleton asset UID when the parent is a Skeleton asset.
    pub asset_uid: Option<Uid>,
    /// Absolute frame numbers, strictly increasing, inside [start_frame, end_frame].
    pub frames: SharedVec<u32>,
    /// Same length as `frames`. Original float32 values.
    pub xyz: SharedVec<[f32; 3]>,
    /// Hex SHA-256 of the original sample bytes (n * 16 bytes `<Ifff`); verification only.
    pub raw16_sha256: String,
    /// true = parent/slot/kind come from the viewer-only lenient trailer profile
    /// (`nodes::lenient_memberships`); the Python reader calls this marker "unknown" and the
    /// `--dump` output keeps that strict view.
    pub lenient_membership: bool,
}

#[derive(Clone, Debug)]
pub struct Joint {
    pub id: u32,
    /// 0 = root.
    pub parent: u32,
    /// Fixed offset from the parent joint, as stored (no parity inference applied).
    pub offset: [f32; 3],
}

#[derive(Clone, Debug)]
pub struct Constraint {
    pub joint_id: u32,
    pub slot_raw: u32,
    pub slot: i32,
    pub name: String,
    /// Local position in the joint frame, as stored (no parity inference applied).
    pub local: [f32; 3],
    pub enabled: bool,
    /// true = primary constraint, false = secondary.
    pub primary: bool,
}

#[derive(Clone, Debug)]
pub struct SkeletonModel {
    /// Signed primary slots in the asset's stored display order.
    pub inventory: Vec<i32>,
    pub serialization_version: u32,
    pub template_code: u32,
    pub joints: Vec<Joint>,
    pub constraints: Vec<Constraint>,
}

/// Motive on-screen line between two marker-set markers of one asset.
#[derive(Clone, Debug)]
pub struct MarkerStick {
    pub slot_a: u32,
    pub slot_b: u32,
    pub rgb: [f32; 3],
}

#[derive(Clone, Debug)]
pub struct SkeletonAsset {
    pub uid: Uid,
    /// NodeName.
    pub name: String,
    /// `SkeletonMarkersetName`, e.g. "Conventional Full Body (39)".
    pub markerset_name: Option<String>,
    /// None when SKL profile unsupported or parse failed (reason pushed to `Take::warnings`).
    pub model: Option<SkeletonModel>,
    /// Validated SKL when the normal model rejects duplicate recorded slots. Used only by slot comparison.
    pub slot_comparison_model: Option<SkeletonModel>,
    /// Empty when the file has zero sticks or they could not be read.
    pub sticks: Vec<MarkerStick>,
    /// Per-marker display colors after the stick table, keyed by signed slot, only when the
    /// layout is confirmed structurally; otherwise empty.
    pub marker_colors: Vec<(i32, [f32; 3])>,
}

impl SkeletonModel {
    fn is_legacy_full_body(&self) -> bool {
        (self.serialization_version, self.template_code) == skeleton::LEGACY_FULL_BODY_PROFILE
    }
}

impl SkeletonAsset {
    /// SKL models available to existing labeling and slot comparison logic.
    /// The legacy full-body profile supplies display sticks and reader diagnostics only.
    pub fn labeling_model(&self) -> Option<&SkeletonModel> {
        self.model.as_ref().filter(|m| !m.is_legacy_full_body())
    }
}

#[derive(Clone, Debug)]
pub struct LabelGroup {
    pub uid: Uid,
    pub name: String,
    /// (label name, label index == slot)
    pub labels: Vec<(String, u32)>,
    /// (slot, rgb)
    pub member_rgb: Vec<(u32, [f32; 3])>,
}

#[derive(Clone, Debug, Default)]
pub struct ForcePlate {
    pub name: String,
    /// `DeviceNode_Corner 0..3`, as stored.
    pub corners: [[f32; 3]; 4],
    pub order: Option<u32>,
    pub arrow_size: Option<f32>,
    pub minimum_force: Option<f32>,
    /// Device position proven by channel UIDs for all display paths.
    pub device: Option<usize>,
    /// This device also has trusted force units, orientation and origin.
    pub can_draw_arrow: bool,
}

#[derive(Clone, Debug)]
pub struct AnalogChannel {
    /// e.g. "AnalogChannel2".
    pub name: String,
    /// Channel type string as stored.
    pub kind: String,
    /// Floats per sample (1 or 16 observed).
    pub dim: usize,
    pub frames: SharedVec<u32>,
    /// `frames.len() * dim` values, row-major.
    pub values: SharedVec<f32>,
}

/// A device = consecutive analog channels starting at `AnalogChannel0`
/// (`scripts/export_forceplate_inputs.py` `analog_devices`).
#[derive(Clone, Debug)]
pub struct AnalogDevice {
    pub channels: Vec<AnalogChannel>,
}

/// Declared device sampling, joined to channel headers by structural UID. The storage
/// width (`AnalogChannel::dim`) is a capacity, not the number of valid samples.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DeviceSampling {
    pub rate_hz: f64,
    pub samples_per_frame: usize,
}

#[derive(Clone, Debug)]
pub struct Take {
    pub path: PathBuf,
    pub file_size: u64,
    /// MetaData properties, file order.
    pub metadata: Vec<(String, String)>,
    /// MetaData `FrameRate`; 0.0 (with a warning) when missing or unparsable.
    pub frame_rate: f64,
    pub start_frame: i64,
    pub end_frame: i64,
    pub trajectories: Vec<Trajectory>,
    pub assets: Vec<SkeletonAsset>,
    pub label_groups: Vec<LabelGroup>,
    /// The file holds label groups that could not be read. label_groups is empty then.
    pub label_groups_unread: bool,
    pub plates: Vec<ForcePlate>,
    pub analog: Vec<AnalogDevice>,
    /// Same device order as `analog`; None when the stored sampling cannot be proven.
    pub device_sampling: Vec<Option<DeviceSampling>>,
    /// Recorded NodeName joined by structural UID; no serial exposed by this reader.
    pub device_names: Vec<Option<String>>,
    /// Non-fatal problems (unsupported SKL, unreadable sticks, analog parse issue...).
    pub warnings: Vec<String>,
}

impl Take {
    pub fn meta(&self, key: &str) -> Option<&str> {
        self.metadata.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    pub fn frame_count(&self) -> usize {
        (self.end_frame - self.start_frame + 1).max(0) as usize
    }
}

/// `.tak` extension (any case). Outputs (PNG, JSON) must never use these paths.
pub fn is_take_path(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("tak"))
}

/// Repository root above `p`: the folder with `AGENTS.md` that also holds one in its `apps`
/// folder, or a folder whose `.tak-viewer-root` file says exactly `tak-viewer` and a line end.
/// Its `input/` is protected. Reads the disk: not for the drawing thread.
pub fn repo_root(p: &Path) -> Option<PathBuf> {
    p.ancestors().find(|d| {
        (d.join("AGENTS.md").is_file() && d.join("apps").join("AGENTS.md").is_file())
            || std::fs::read(d.join(".tak-viewer-root")).is_ok_and(|bytes| bytes == b"tak-viewer\n")
    }).map(Path::to_path_buf)
}

/// `p` is the repository's `input/` folder (under `root`) or inside it. Originals live there;
/// the app writes nothing there (captures, comment files).
pub fn in_repo_input(p: &Path, root: &Path) -> bool {
    let norm = |p: &Path| p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase();
    let input = norm(&root.join("input"));
    let p = norm(p);
    p == input || p.starts_with(&(input + "\\"))
}

/// Read a `.tak` read-only. Fails if the file changes (size / mtime) while reading.
/// A `.takm` path goes to `crate::takm::read_take` (same `Take` as the TAK it was made from).
pub fn read_take(path: &Path) -> Result<Take> {
    if crate::c3d::uses_c3d(path) { return crate::c3d::read(path); }
    with_streams(path, |size, nodes, channels, meta| decode_streams(path, size, nodes, channels, meta))
}

/// `use_streams(file size, Nodes.dat, Channels.dat, MetaData.dat)` of a `.tak` or `.takm`. Fails if
/// the file changes (size / mtime) while reading.
pub(crate) fn with_streams<R>(path: &Path, use_streams: impl FnOnce(usize, &[u8], &[u8], &[u8]) -> Result<R>) -> Result<R> {
    use std::io::Read;
    if crate::takm::is_takm_path(path) {
        return crate::takm::with_streams(path, use_streams);
    }
    let before = file_stamp::at(path)?;
    let mut data = Vec::with_capacity(before.0 as usize);
    std::fs::File::open(path)?.read_to_end(&mut data)?;
    let result = with_data_streams(&data, use_streams)?;
    if file_stamp::at(path)? != before {
        return err("TAK changed during marker extraction");
    }
    Ok(result)
}

/// `scripts/marker_store_remote.py` `read_take` / `decode_marker_streams` plus the optional
/// display parts (skeleton, LabelGroups, plates, analog), which only add warnings on failure.
#[cfg(test)]
fn decode(path: &Path, data: &[u8]) -> Result<Take> {
    with_data_streams(data, |size, nodes, channels, meta| decode_streams(path, size, nodes, channels, meta))
}

pub(crate) fn with_data_streams<R>(data: &[u8], use_streams: impl FnOnce(usize, &[u8], &[u8], &[u8]) -> Result<R>) -> Result<R> {
    let container = container::Container::parse(data)?;
    let streams = container.read_named(&["Nodes.dat", "Channels.dat", "MetaData.dat"])?;
    let get = |name: &str| streams.iter().find(|(p, _)| p == name).map(|(_, raw)| raw.as_slice());
    let (Some(nodes), Some(channels), Some(meta)) = (get("Nodes.dat"), get("Channels.dat"), get("MetaData.dat"))
    else {
        return err("Required marker streams missing");
    };
    use_streams(data.len(), nodes, channels, meta)
}

/// The three marker-layer streams -> `Take`: markers, then the analog devices.
pub(crate) fn decode_streams(path: &Path, file_size: usize, nodes: &[u8], channels: &[u8], meta: &[u8]) -> Result<Take> {
    let mut take = decode_markers(path, file_size, nodes, channels, meta, true)?;
    let (analog, warning) = decode_analog(channels);
    take.analog = analog;
    fill_device_headers(&mut take, nodes, channels);
    take.warnings.extend(warning);
    Ok(take)
}

/// Share UID proof across full reads and remote manifests. Never infer force
/// direction from the position of a device in a list.
pub(crate) fn fill_device_headers(take: &mut Take, nodes: &[u8], channels: &[u8]) {
    let Ok(devices) = DeviceHeaders::read(nodes, channels) else { return };
    take.device_names = devices.names();
    let Ok(sampling) = devices.sampling() else { return };
    take.device_sampling = sampling;
    for (index, group) in devices.groups.iter().enumerate() {
        if let Some(node) = devices.node(group) {
            node.bind_plate(&mut take.plates, index);
        }
    }
}

/// Devices as channel headers and nodes describe them. No sample is read.
struct DeviceHeaders {
    nodes: Vec<nodes::DeviceNode>,
    inventory: Vec<channels::ChannelRecord>,
    /// Inventory indices of each device's channels.
    groups: Vec<Vec<usize>>,
}

impl DeviceHeaders {
    fn read(nodes: &[u8], channels: &[u8]) -> Result<Self> {
        let nodes = nodes::analog_device_nodes(nodes)?;
        let inventory = channels::iter_channel_inventory(channels)?;
        let groups = channels::inventory_groups(&inventory, channels::Numbering::FirstOnly)?;
        Ok(Self { nodes, inventory, groups })
    }

    fn node(&self, group: &[usize]) -> Option<&nodes::DeviceNode> {
        nodes::device_of_channels(&self.nodes, group.iter().map(|&i| self.inventory[i].uid))
    }

    fn names(&self) -> Vec<Option<String>> {
        self.groups.iter().map(|group| self.node(group)?.name.clone()).collect()
    }

    fn sampling(&self) -> Result<Vec<Option<DeviceSampling>>> {
        let unique: HashSet<_> = self.groups.iter().map(|group| self.inventory[group[0]].uid).collect();
        if unique.len() != self.groups.len() { return err("reused analog channel device UID"); }
        Ok(self.groups.iter().map(|group| {
            let node = self.node(group)?;
            let numbered = group.iter().enumerate().all(|(n, &i)| self.inventory[i].name == format!("AnalogChannel{n}"));
            if !numbered || node.channel_count.is_some_and(|n| n != group.len()) { return None; }
            node.sampling_within(group.iter().map(|&i| self.inventory[i].dim()))
        }).collect())
    }
}

/// A still has at most one 16-byte sample per marker. Up to 256 trajectories (4096 coordinate
/// bytes) are cheaper on the caller than on helper threads; `view_data` uses the same still limit.
pub(crate) const SMALL_STILL_MAX_TRACKS: usize = 256;

fn decode_width(rows: &[channels::MarkerRow]) -> usize {
    let still = rows.iter().all(|row| row.data_end - row.data_start <= 16);
    if still && rows.len() <= SMALL_STILL_MAX_TRACKS { 1 } else { crate::par::threads() }
}

type DecodedRow = (Vec<u32>, Vec<[f32; 3]>, String);

/// Decode samples for `rows`: width 1 maps on the caller, any other width on `par_map`'s threads.
fn decode_rows(channels: &[u8], rows: &[channels::MarkerRow], sha: bool, width: usize) -> Vec<DecodedRow> {
    if width == 1 {
        crate::par::par_map_at_most(rows, 1, |row| decode_row(channels, row, sha))
    } else {
        crate::par::par_map(rows, |row| decode_row(channels, row, sha))
    }
}

fn decode_row(channels: &[u8], row: &channels::MarkerRow, sha: bool) -> DecodedRow {
    let raw16 = &channels[row.data_start..row.data_end];
    let (frames, xyz) = channels::decode_samples(raw16);
    (frames, xyz, if sha { container::sha256_hex(raw16) } else { String::new() })
}

/// Everything except the analog devices (`analog` empty). `channels` may hold only the
/// non-analog records (`fast_read`). `sha`: fill `Trajectory::raw16_sha256` (for `--dump`).
pub(crate) fn decode_markers(
    path: &Path,
    file_size: usize,
    nodes: &[u8],
    channels: &[u8],
    meta: &[u8],
    sha: bool,
) -> Result<Take> {
    let parsed = parse_marker_metadata(nodes, meta, MetadataOrder::PropsFirst)?;
    decode_markers_inner(path, file_size, nodes, channels, sha, None, &parsed)
}

/// Same result as `decode_markers` with metadata parsed once for the whole open.
pub(crate) fn decode_markers_prepared(
    path: &Path,
    file_size: usize,
    nodes: &[u8],
    channels: &[u8],
    sha: bool,
    parsed: &MarkerMetadata,
) -> Result<Take> {
    decode_markers_inner(path, file_size, nodes, channels, sha, None, parsed)
}

/// Decode with an explicit worker width. Tests compare both ends on the same input.
#[cfg(test)]
pub(crate) fn decode_markers_at_width(
    path: &Path,
    file_size: usize,
    nodes: &[u8],
    channels: &[u8],
    meta: &[u8],
    sha: bool,
    width: usize,
) -> Result<Take> {
    let parsed = parse_marker_metadata(nodes, meta, MetadataOrder::PropsFirst)?;
    decode_markers_inner(path, file_size, nodes, channels, sha, Some(width), &parsed)
}

/// Parsed marker metadata reused within one open. `props` keeps MetaData file order; `assets`
/// and `markers` are the strict node parse results. Raw node bytes stay with the caller.
#[derive(Debug, Default)]
pub(crate) struct MarkerMetadata {
    pub(crate) props: Vec<(String, String)>,
    pub(crate) assets: HashSet<Uid>,
    pub(crate) markers: Vec<nodes::MarkerNode>,
    /// Per-marker compact number validation in marker record order.
    pub(crate) marker_numbers: Vec<nodes::MarkerNumber>,
}

/// Refusal precedence differs between the manifest reader (markers before properties) and
/// `decode_markers` (properties before markers). Both orders share this parse code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MetadataOrder {
    PropsFirst,
    MarkersFirst,
}

#[cfg(test)]
thread_local! {
    static MARKER_METADATA_PARSE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static DEVICE_NODE_PARSE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_parse_counts() {
    MARKER_METADATA_PARSE_CALLS.with(|calls| calls.set(0));
    DEVICE_NODE_PARSE_CALLS.with(|calls| calls.set(0));
}

/// `(marker metadata parses, device node parses)` on this thread since reset.
#[cfg(test)]
pub(crate) fn parse_counts() -> (usize, usize) {
    (
        MARKER_METADATA_PARSE_CALLS.with(|calls| calls.get()),
        DEVICE_NODE_PARSE_CALLS.with(|calls| calls.get()),
    )
}

pub(crate) fn parse_marker_metadata(
    nodes: &[u8],
    meta: &[u8],
    order: MetadataOrder,
) -> Result<MarkerMetadata> {
    #[cfg(test)]
    MARKER_METADATA_PARSE_CALLS.with(|calls| calls.set(calls.get() + 1));
    match order {
        MetadataOrder::PropsFirst => {
            let props = metadata::parse_properties(meta)?;
            let assets = nodes::skeleton_asset_set(nodes)?;
            let parsed = nodes::parse_marker_nodes_with_numbers(nodes, &assets)?;
            Ok(MarkerMetadata { props, assets, markers: parsed.nodes, marker_numbers: parsed.numbers })
        }
        MetadataOrder::MarkersFirst => {
            let assets = nodes::skeleton_asset_set(nodes)?;
            let parsed = nodes::parse_marker_nodes_with_numbers(nodes, &assets)?;
            let props = metadata::parse_properties(meta)?;
            Ok(MarkerMetadata { props, assets, markers: parsed.nodes, marker_numbers: parsed.numbers })
        }
    }
}

pub(crate) fn parse_device_nodes(nodes: &[u8]) -> Result<Vec<nodes::DeviceNode>> {
    #[cfg(test)]
    DEVICE_NODE_PARSE_CALLS.with(|calls| calls.set(calls.get() + 1));
    nodes::analog_device_nodes(nodes)
}

fn decode_markers_inner(
    path: &Path,
    file_size: usize,
    nodes: &[u8],
    channels: &[u8],
    sha: bool,
    forced_width: Option<usize>,
    parsed: &MarkerMetadata,
) -> Result<Take> {
    let metadata_props = &parsed.props;
    let lookup = |key: &str| metadata_props.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
    let asset_set = &parsed.assets;
    let markers = &parsed.markers;
    let frame = |key: &str| match lookup(key) {
        Some(v) => metadata::python_int(v),
        None => err(format!("Metadata {key} missing")),
    };
    let start_frame = frame("StartFrame")?;
    let end_frame = frame("EndFrame")?;
    let rows = channels::read_marker_channels(channels, markers, start_frame, end_frame, asset_set)?;

    let mut warnings = Vec::new();
    let frame_rate = match lookup("FrameRate").map(metadata::python_float) {
        Some(Ok(rate)) => rate,
        Some(Err(e)) => {
            warnings.push(format!("FrameRate unreadable ({e}); frame_rate set to 0"));
            0.0
        }
        None => {
            warnings.push("FrameRate missing; frame_rate set to 0".to_string());
            0.0
        }
    };
    let width = forced_width.unwrap_or_else(|| decode_width(&rows));
    let decoded = decode_rows(channels, &rows, sha, width);
    let mut trajectories: Vec<Trajectory> = rows
        .into_iter()
        .zip(decoded)
        .map(|(row, (frames, xyz, raw16_sha256))| {
            let n = row.node;
            Trajectory {
                uid: n.uid,
                name: n.name,
                parent_uid: n.parent,
                slot_raw: n.slot_raw,
                slot: n.slot,
                kind: n.kind,
                asset_uid: n.asset_uid,
                frames: frames.into(),
                xyz: xyz.into(),
                raw16_sha256,
                lenient_membership: false,
            }
        })
        .collect();
    let assets = skeleton::read_assets(nodes, &trajectories, &mut warnings);
    apply_lenient_memberships(nodes, asset_set, &assets, &mut trajectories);
    let (label_groups, label_groups_unread) = match nodes::label_groups(nodes) {
        Ok(groups) => (groups, false),
        Err(e) => {
            warnings.push(format!("label groups not loaded: {e}"));
            (Vec::new(), true)
        }
    };
    let plates = match nodes::extract_plates(nodes) {
        Ok((plates, notes)) => {
            warnings.extend(notes.into_iter().map(|n| format!("plates: {n}")));
            plates
        }
        Err(e) => {
            warnings.push(format!("force plates not loaded: {e}"));
            Vec::new()
        }
    };
    Ok(Take {
        path: path.to_path_buf(),
        file_size: file_size as u64,
        metadata: parsed.props.clone(),
        frame_rate,
        start_frame,
        end_frame,
        trajectories,
        assets,
        label_groups,
        label_groups_unread,
        plates,
        analog: Vec::new(),
        device_sampling: Vec::new(),
        device_names: Vec::new(),
        warnings,
    })
}

/// Analog devices of a whole `Channels.dat`, or the warning `read_take` gives when they
/// cannot be read (pushed last, after the other warnings).
pub(crate) fn decode_analog(channels: &[u8]) -> (Vec<AnalogDevice>, Option<String>) {
    match channels::iter_channel_inventory(channels).and_then(|inventory| channels::analog_devices(channels, &inventory)) {
        Ok(devices) => (devices, None),
        Err(e) => (Vec::new(), Some(format!("analog channels not loaded: {e}"))),
    }
}

#[cfg(test)]
thread_local! { static LENIENT_PARSE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

/// Viewer-only: fill the membership of `Unknown` markers from the lenient trailer profile
/// (`nodes::lenient_memberships`). Runs after the skeleton read, so the Python-compared parts
/// (assets, sticks) see the strict view. A template candidate is accepted only when its
/// (asset, slot) is used by no other template marker and, when a labeling model is available, the
/// slot is one of its constraints; otherwise the marker stays `Unknown`.
fn apply_lenient_memberships(
    nodes: &[u8],
    asset_set: &HashSet<Uid>,
    assets: &[SkeletonAsset],
    trajectories: &mut [Trajectory],
) {
    if !trajectories.iter().any(|t| t.kind == MarkerKind::Unknown) { return; }
    #[cfg(test)]
    LENIENT_PARSE_CALLS.with(|calls| calls.set(calls.get() + 1));
    let Ok(found) = nodes::lenient_memberships(nodes) else { return };
    if found.is_empty() {
        return;
    }
    let candidates: Vec<(usize, Uid, u32, MarkerKind)> = trajectories
        .iter()
        .enumerate()
        .filter(|(_, t)| t.kind == MarkerKind::Unknown)
        .filter_map(|(i, t)| {
            let &(parent, slot_raw) = found.get(&t.uid)?;
            Some((i, parent, slot_raw, nodes::classify(parent, slot_raw as i32, asset_set)))
        })
        .collect();
    let mut template_use: HashMap<(Uid, i32), usize> = HashMap::new();
    for t in trajectories.iter().filter(|t| t.kind == MarkerKind::Template) {
        if let (Some(a), Some(s)) = (t.asset_uid, t.slot) {
            *template_use.entry((a, s)).or_default() += 1;
        }
    }
    for &(_, parent, slot_raw, kind) in &candidates {
        if kind == MarkerKind::Template {
            *template_use.entry((parent, slot_raw as i32)).or_default() += 1;
        }
    }
    for (i, parent, slot_raw, kind) in candidates {
        let slot = slot_raw as i32;
        if kind == MarkerKind::Template {
            let listed = assets
                .iter()
                .find(|a| a.uid == parent)
                .and_then(SkeletonAsset::labeling_model)
                .map_or(true, |m| m.constraints.iter().any(|c| c.slot == slot));
            if !listed || template_use.get(&(parent, slot)) != Some(&1) {
                continue;
            }
        }
        let t = &mut trajectories[i];
        t.kind = kind;
        t.parent_uid = Some(parent);
        t.slot_raw = Some(slot_raw);
        t.slot = Some(slot);
        t.asset_uid = asset_set.contains(&parent).then_some(parent);
        t.lenient_membership = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nodes::tests::node;
    use nodes::{MARKER_SIGNATURES, SKELETON_SIGNATURES};

    fn unknown(uid: u8) -> Trajectory {
        Trajectory {
            uid: [uid; 16],
            name: String::new(),
            parent_uid: None,
            slot_raw: None,
            slot: None,
            kind: MarkerKind::Unknown,
            asset_uid: None,
            frames: vec![].into(),
            xyz: vec![].into(),
            raw16_sha256: String::new(),
            lenient_membership: false,
        }
    }

    /// Copy-file trailer variant: counter 2 instead of 1.
    fn variant(name: &str, uid: u8, parent: Uid, slot: u32) -> Vec<u8> {
        let mut n = node(MARKER_SIGNATURES[0], name, [uid; 16], parent, slot);
        let m = n.len() - 33;
        n[m + 5..m + 9].copy_from_slice(&2u32.to_le_bytes());
        n
    }

    #[test]
    fn take_path_covers_tak_only() {
        assert!(is_take_path(Path::new("a.TAK")) && is_take_path(Path::new("dir/b.tak")));
        assert!(!is_take_path(Path::new("c.tak.json")) && !is_take_path(Path::new("d.png")));
    }

    #[test]
    fn lenient_parser_is_skipped_only_when_every_kind_is_known() {
        let mut trajectories = vec![unknown(1), unknown(2)];
        trajectories[0].kind = MarkerKind::Unlabeled;
        trajectories[1].kind = MarkerKind::Template;
        let before = LENIENT_PARSE_CALLS.with(|calls| calls.get());
        apply_lenient_memberships(&[], &HashSet::new(), &[], &mut trajectories);
        assert_eq!(LENIENT_PARSE_CALLS.with(|calls| calls.get()), before);
        assert_eq!(trajectories.iter().map(|t| t.kind).collect::<Vec<_>>(), [MarkerKind::Unlabeled, MarkerKind::Template]);
        trajectories[0].kind = MarkerKind::Unknown;
        apply_lenient_memberships(&[], &HashSet::new(), &[], &mut trajectories);
        assert_eq!(LENIENT_PARSE_CALLS.with(|calls| calls.get()), before + 1);
        assert_eq!(trajectories[0].kind, MarkerKind::Unknown);
    }

    #[test]
    fn lenient_membership_fills_unknown_and_rejects_duplicate_template_slots() {
        let asset = [7u8; 16];
        let mut raw = vec![2u8, 0, 0, 0, 0];
        raw.extend(node(SKELETON_SIGNATURES[0], "Subject", asset, [0; 16], 0));
        raw.extend(variant("A", 1, asset, 1));
        raw.extend(variant("B", 2, asset, 2));
        raw.extend(variant("C", 3, asset, 2)); // same slot as B: both stay unknown
        raw.extend(variant("U", 4, [0; 16], 0));
        let set = HashSet::from([asset]);
        let mut ts = vec![unknown(1), unknown(2), unknown(3), unknown(4)];
        apply_lenient_memberships(&raw, &set, &[], &mut ts);
        let kinds: Vec<MarkerKind> = ts.iter().map(|t| t.kind).collect();
        assert_eq!(kinds, [MarkerKind::Template, MarkerKind::Unknown, MarkerKind::Unknown, MarkerKind::Unlabeled]);
        assert!(ts[0].lenient_membership && ts[3].lenient_membership);
        assert!(!ts[1].lenient_membership && !ts[2].lenient_membership);
        assert_eq!((ts[0].asset_uid, ts[0].slot, ts[0].parent_uid), (Some(asset), Some(1), Some(asset)));
        assert_eq!(ts[3].asset_uid, None);
    }

    fn malformed_label_groups_take() -> (Vec<u8>, Vec<u8>) {
        let raw = crate::sample_tak::sample_tak_for_definitions();
        let old = crate::sample_tak::definition_group(&[("Empty", 1), ("A", 2), ("B", 3)]);
        let mut record = crate::sample_tak::definition_group(
            &[("Empty", 1), ("A", 2), ("B", 3), ("C", 4), ("D", 5)],
        );
        // The display header and member count follow the label table: make the last label
        // index and its member slot skip from 4 to 6.
        let header = record
            .windows(9)
            .position(|w| w == &[1, 0, 0, 0, 0, 5, 0, 0, 0][..])
            .unwrap();
        record[header - 4..header].copy_from_slice(&6u32.to_le_bytes());
        let slot = record.len() - 16;
        record[slot..slot + 4].copy_from_slice(&6u32.to_le_bytes());
        let c = container::Container::parse(&raw).unwrap();
        let mut streams = Vec::new();
        let mut nodes = Vec::new();
        for (name, entry) in c.streams().unwrap() {
            let mut bytes = c.read_stream(entry).unwrap();
            if name == "Nodes.dat" {
                assert_eq!(&bytes[5..5 + old.len()], old.as_slice());
                bytes.splice(5..5 + old.len(), record.iter().copied());
                nodes = bytes.clone();
            }
            streams.push((name, bytes));
        }
        let owned: Vec<(&str, Vec<u8>)> = streams.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
        (crate::sample_tak::cfb(&owned), nodes)
    }

    #[test]
    fn label_groups_unread_is_true_when_set_table_is_malformed() {
        let (raw, nodes) = malformed_label_groups_take();
        assert!(nodes::label_groups(&nodes).is_err());
        let dir = crate::test_support::TempDir::new("label_groups_unread");
        let path = dir.join("damaged.tak");
        std::fs::write(&path, raw).unwrap();
        let take = read_take(&path).unwrap();
        assert!(take.label_groups.is_empty());
        assert!(take.label_groups_unread);
        for (name, raw, groups) in [
            ("no_sets.tak", crate::sample_tak::sample_tak_for_label_walk(), 0),
            ("normal.tak", crate::sample_tak::sample_tak_for_definitions(), 1),
        ] {
            let path = dir.join(name);
            std::fs::write(&path, raw).unwrap();
            let take = read_take(&path).unwrap();
            assert_eq!(take.label_groups.len(), groups, "{name}");
            assert!(!take.label_groups_unread, "{name}");
        }
    }

    #[test]
    fn still_decode_width_uses_caller_only_for_small_stills() {
        let row = |samples: usize| channels::MarkerRow {
            node: nodes::MarkerNode {
                uid: [1; 16],
                name: "M".into(),
                parent: None,
                slot_raw: None,
                slot: None,
                kind: MarkerKind::Unlabeled,
                asset_uid: None,
                descriptor_sha256: String::new(),
            },
            data_start: 0,
            data_end: samples * 16,
        };
        let width = |tracks: usize, samples: usize| decode_width(&vec![row(samples); tracks]);
        assert_eq!(width(0, 0), 1);
        assert_eq!(width(4, 0), 1);
        assert_eq!(width(4, 1), 1);
        assert_eq!(width(256, 1), 1);
        assert_eq!(width(257, 1), crate::par::threads());
        assert_eq!(width(4, 2), crate::par::threads());
    }

    fn extract_streams(raw: &[u8]) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let container = container::Container::parse(raw).unwrap();
        let list = container.read_named(&["Nodes.dat", "Channels.dat", "MetaData.dat"]).unwrap();
        let get = |name: &str| list.iter().find(|(n, _)| n.as_str() == name).unwrap().1.clone();
        (get("Nodes.dat"), get("Channels.dat"), get("MetaData.dat"))
    }

    fn replace_utf16(bytes: &mut Vec<u8>, old: &str, new: &str) {
        let old = nodes::utf16(old);
        let new = nodes::utf16(new);
        assert_eq!(old.len(), new.len(), "same-length UTF-16 replacement");
        let at = bytes.windows(old.len()).position(|w| w == old).expect("UTF-16 pattern");
        bytes[at..at + old.len()].copy_from_slice(&new);
    }

    fn assert_prepared_equivalent(nodes: &[u8], channels: &[u8], meta: &[u8], context: &str) {
        let path = Path::new("fixture.tak");
        let ordinary = decode_markers(path, 0, nodes, channels, meta, true).unwrap();
        reset_parse_counts();
        let parsed = parse_marker_metadata(nodes, meta, MetadataOrder::PropsFirst).unwrap();
        assert_eq!(parse_counts(), (1, 0), "{context}: metadata parsed once");
        let prepared = decode_markers_prepared(path, 0, nodes, channels, true, &parsed).unwrap();
        assert_eq!(parse_counts(), (1, 0), "{context}: prepared decode parses no metadata");
        assert_eq!(prepared.metadata, ordinary.metadata, "{context}: metadata");
        assert_eq!(prepared.frame_rate.to_bits(), ordinary.frame_rate.to_bits(), "{context}: frame_rate");
        assert_eq!((prepared.start_frame, prepared.end_frame), (ordinary.start_frame, ordinary.end_frame), "{context}: frame range");
        assert_eq!(prepared.warnings, ordinary.warnings, "{context}: warnings");
        assert_eq!(prepared.label_groups_unread, ordinary.label_groups_unread, "{context}: label_groups_unread");
        assert!(prepared.analog.is_empty() && prepared.device_names.is_empty() && prepared.device_sampling.is_empty());
        assert_eq!(prepared.trajectories.len(), ordinary.trajectories.len(), "{context}: trajectory count");
        for (a, b) in prepared.trajectories.iter().zip(&ordinary.trajectories) {
            assert_eq!(
                (a.uid, &a.name, a.parent_uid, a.slot_raw, a.slot, a.kind, a.asset_uid, a.lenient_membership),
                (b.uid, &b.name, b.parent_uid, b.slot_raw, b.slot, b.kind, b.asset_uid, b.lenient_membership),
                "{context}: trajectory identity"
            );
            assert_eq!(a.frames.as_slice(), b.frames.as_slice(), "{context}: frames {}", a.name);
            let bits = |xyz: &crate::shared_vec::SharedVec<[f32; 3]>| xyz.iter()
                .map(|v| [v[0].to_bits(), v[1].to_bits(), v[2].to_bits()])
                .collect::<Vec<_>>();
            assert_eq!(bits(&a.xyz), bits(&b.xyz), "{context}: xyz {}", a.name);
            assert_eq!(a.raw16_sha256, b.raw16_sha256, "{context}: sha {}", a.name);
        }
        assert_eq!(format!("{:?}", prepared.assets), format!("{:?}", ordinary.assets), "{context}: assets");
        assert_eq!(format!("{:?}", prepared.label_groups), format!("{:?}", ordinary.label_groups), "{context}: label_groups");
        assert_eq!(format!("{:?}", prepared.plates), format!("{:?}", ordinary.plates), "{context}: plates");
    }

    #[test]
    fn parse_marker_metadata_preserves_error_order_for_each_caller() {
        let bad_nodes = vec![0u8; 8];
        let bad_meta = b"nothing here".to_vec();
        assert_eq!(nodes::parse_marker_nodes(&bad_nodes, &HashSet::new()).unwrap_err().0, "No Marker nodes found");
        assert_eq!(metadata::parse_properties(&bad_meta).unwrap_err().0, "Metadata XML missing");
        assert_eq!(
            decode_markers(Path::new("bad.tak"), 0, &bad_nodes, &[], &bad_meta, false).unwrap_err().0,
            "Metadata XML missing"
        );
        assert_eq!(parse_marker_metadata(&bad_nodes, &bad_meta, MetadataOrder::PropsFirst).unwrap_err().0, "Metadata XML missing");
        assert_eq!(parse_marker_metadata(&bad_nodes, &bad_meta, MetadataOrder::MarkersFirst).unwrap_err().0, "No Marker nodes found");
        let (valid_nodes, _, valid_meta) = extract_streams(&crate::sample_tak::sample_tak_for_label_assignments());
        for order in [MetadataOrder::PropsFirst, MetadataOrder::MarkersFirst] {
            assert_eq!(parse_marker_metadata(&valid_nodes, &bad_meta, order).unwrap_err().0, "Metadata XML missing");
            assert_eq!(parse_marker_metadata(&bad_nodes, &valid_meta, order).unwrap_err().0, "No Marker nodes found");
        }
    }

    #[test]
    fn decode_markers_prepared_matches_decode_markers_warnings_and_refusals() {
        let (nodes_b, channels_b, meta_b) = extract_streams(&crate::sample_tak::sample_tak_for_definitions());
        assert_prepared_equivalent(&nodes_b, &channels_b, &meta_b, "definitions");
        let (nodes_a, channels_a, meta_a) = extract_streams(&crate::sample_tak::sample_tak_for_label_assignments());
        assert_prepared_equivalent(&nodes_a, &channels_a, &meta_a, "labels");
        let mut missing_rate = meta_a.clone();
        replace_utf16(&mut missing_rate, "<name>FrameRate</name>", "<name>FrameRatX</name>");
        assert_prepared_equivalent(&nodes_a, &channels_a, &missing_rate, "missing rate");
        let mut bad_rate = meta_a.clone();
        replace_utf16(&mut bad_rate, "<name>FrameRate</name><value>100</value>", "<name>FrameRate</name><value>abc</value>");
        assert_prepared_equivalent(&nodes_a, &channels_a, &bad_rate, "bad rate");
        let (raw_groups, _) = malformed_label_groups_take();
        let (nodes_g, channels_g, meta_g) = extract_streams(&raw_groups);
        assert_prepared_equivalent(&nodes_g, &channels_g, &meta_g, "malformed label groups");
        let plate_text = "{\n    \"properties\": [oops";
        let mut framed = (plate_text.encode_utf16().count() as u16).to_le_bytes().to_vec();
        framed.extend(nodes::utf16(plate_text));
        let mut nodes_plate = nodes_a.clone();
        nodes_plate.extend(framed);
        assert_prepared_equivalent(&nodes_plate, &channels_a, &meta_a, "malformed plate json");
        let mut bad_bounds = meta_a.clone();
        replace_utf16(&mut bad_bounds, "<name>StartFrame</name>", "<name>StartFramX</name>");
        let ordinary = decode_markers(Path::new("fixture.tak"), 0, &nodes_a, &channels_a, &bad_bounds, true).unwrap_err().to_string();
        assert_eq!(ordinary, "Metadata StartFrame missing");
        let parsed = parse_marker_metadata(&nodes_a, &bad_bounds, MetadataOrder::PropsFirst).unwrap();
        let prepared = decode_markers_prepared(Path::new("fixture.tak"), 0, &nodes_a, &channels_a, true, &parsed).unwrap_err().to_string();
        assert_eq!(prepared, ordinary);
    }
}
