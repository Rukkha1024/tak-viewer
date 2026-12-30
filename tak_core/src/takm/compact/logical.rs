//! The hybrid parts contain a reversible split of the sealed layout-1 image.
//! Opening the manifest needs neither recovery bytes nor any device samples.

use super::buffer;
use super::first::{State, Track};
use crate::tak::nodes::DeviceNode;
use crate::tak::{MarkerMetadata, MetadataOrder};
use crate::takm::{err, v2, Result, TakError};
use memchr::memmem;
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

const LIMIT: usize = 1 << 30;
const MAX_RECORDS: usize = 1_000_000;
type Uid = [u8; 16];

pub(crate) struct Layout {
    pub(crate) start: u32,
    pub(crate) stop: u32,
    pub(crate) first: u32,
    pub(crate) rate: f64,
    pub(crate) specs: Vec<(usize, usize)>,
    pub(crate) roles: Vec<String>,
    pub(crate) runs: Vec<Vec<(u32, u32)>>,
    stream_ids: [usize; 3],
    streams: usize,
    nodes: Vec<u8>,
    metadata: Vec<u8>,
    prefix: [u8; 10],
    records: Vec<Record>,
    channel_bytes: usize,
    storage_only: bool,
    marker_metadata: MarkerMetadata,
    devices: Vec<DeviceNode>,
}

struct Record {
    head: Vec<u8>,
    marker: Option<(Uid, Option<u32>)>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Role {
    Spatial,
    Plates,
    Analog,
}

type Descriptor = (usize, usize, Role, bool);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Info {
    start: u32,
    stop: u32,
    first: u32,
    preview_stride: u32,
    stream_ids: [usize; 3],
    streams: usize,
    #[serde(deserialize_with = "descriptors")]
    records: Vec<Descriptor>,
}

// A small, untrusted JSON record can claim an enormous number of samples.
// Cap the inventory during parsing and check sample budgets independently.
fn descriptors<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Vec<Descriptor>, D::Error> {
    use serde::de::{Error, SeqAccess, Visitor};
    struct Records;
    impl<'de> Visitor<'de> for Records {
        type Value = Vec<Descriptor>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("hybrid channel descriptors")
        }
        fn visit_seq<S: SeqAccess<'de>>(
            self,
            mut seq: S,
        ) -> std::result::Result<Self::Value, S::Error> {
            let mut out = Vec::new();
            while let Some(row) = seq.next_element()? {
                if out.len() == MAX_RECORDS {
                    return Err(S::Error::custom("too many channels"));
                }
                out.try_reserve(1).map_err(S::Error::custom)?;
                out.push(row);
            }
            Ok(out)
        }
    }
    d.deserialize_seq(Records)
}

fn json<T: serde::de::DeserializeOwned>(raw: &[u8]) -> Result<T> {
    if raw.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return err("expected JSON object");
    }
    serde_json::from_slice(raw).map_err(|e| TakError(e.to_string()))
}

fn copy<T: Copy>(s: &[T]) -> Result<Vec<T>> {
    let mut v = buffer(s.len())?;
    v.extend_from_slice(s);
    Ok(v)
}

struct Input<'a>(&'a [u8]);

impl<'a> Input<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (bytes, rest) = self
            .0
            .split_at_checked(n)
            .ok_or_else(|| TakError("truncated hybrid record".into()))?;
        self.0 = rest;
        Ok(bytes)
    }

    fn field<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.take(N)?
            .try_into()
            .map_err(|_| TakError("short field".into()))
    }

    fn size(&mut self) -> Result<usize> {
        usize::try_from(u64::from_le_bytes(self.field()?))
            .map_err(|_| TakError("size overflow".into()))
    }

    fn text(&mut self) -> Result<String> {
        let n = usize::from(u16::from_le_bytes(self.field()?));
        let mut words = Vec::new();
        words
            .try_reserve_exact(n)
            .map_err(|e| TakError(e.to_string()))?;
        for b in self.take(2 * n)?.chunks_exact(2) {
            words.push(u16::from_le_bytes([b[0], b[1]]));
        }
        String::from_utf16(&words).map_err(|e| TakError(e.to_string()))
    }

    fn finish(self) -> Result<()> {
        if !self.0.is_empty() {
            return err("unexpected bytes in hybrid record");
        }
        Ok(())
    }
}

fn channel(head: &[u8], width: usize, rows: usize) -> Result<(Uid, String)> {
    let mut input = Input(head);
    let n = usize::from(u16::from_le_bytes(input.field()?));
    let dim = match input.take(n)? {
        b"FloatChannel" => 1,
        b"Vector3fChannel" => 3,
        b"QuaternionChannel" => 4,
        b"Float16Channel"
        | b"class MoCapCore::cChannel<struct MoCapCore::sArrayChannelValues<float,16> >" => 16,
        _ => return err("unknown hybrid channel type"),
    };
    if width != dim + 1 || input.field::<1>()? != [4] {
        return err("channel width or version");
    }
    let name = input.text()?;
    let uid = input.field()?;
    input.take(4 * dim)?;
    if u32::from_le_bytes(input.field()?) as usize != rows {
        return err("channel row count");
    }
    input.finish()?;
    Ok((uid, name))
}

fn presence_runs(raw: &[u8], rows: usize, bounds: Option<(u32, u32)>) -> Result<Vec<(u32, u32)>> {
    if raw.len() % 8 != 0 || raw.len() / 8 > rows {
        return err("invalid run lengths");
    }
    let runs = || {
        raw.chunks_exact(8).map(|b| {
            (
                u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                u32::from_le_bytes([b[4], b[5], b[6], b[7]]),
            )
        })
    };
    let mut remaining = rows;
    let mut previous = None;
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (frame, n) in runs() {
        if n == 0 {
            return err("zero run");
        }
        let last = frame
            .checked_add(n - 1)
            .ok_or_else(|| TakError("frame overflow".into()))?;
        if previous.is_some_and(|p| p >= frame) || bounds.is_some_and(|(lo, hi)| frame < lo || last > hi) {
            return err("invalid frame range or run order");
        }
        remaining = remaining
            .checked_sub(n as usize)
            .ok_or_else(|| TakError("run count overflow".into()))?;
        previous = Some(last);
        if let Some(last_run) = out.last_mut() {
            if last_run.0.checked_add(last_run.1) == Some(frame) {
                last_run.1 = last_run.1.checked_add(n).ok_or_else(|| TakError("run count overflow".into()))?;
                continue;
            }
        }
        out.push((frame, n));
    }
    if remaining != 0 {
        return err("short presence record");
    }
    Ok(out)
}

#[cfg(test)]
fn presence(raw: &[u8], rows: usize, bounds: Option<(u32, u32)>) -> Result<Vec<u32>> {
    let mut frames = buffer(rows)?;
    for (frame, n) in presence_runs(raw, rows, bounds)? {
        frames.extend((0..n).map(|i| frame + i));
    }
    Ok(frames)
}

fn clock_props(props: &[(String, String)], start: u32, stop: u32) -> Result<f64> {
    let field = |key: &str| {
        props
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
            .ok_or_else(|| TakError(format!("missing metadata clock: {key}")))
    };
    let lo = crate::tak::metadata::python_int(field("StartFrame")?)
        .map_err(|_| TakError("invalid start frame".into()))?;
    let hi = crate::tak::metadata::python_int(field("EndFrame")?)
        .map_err(|_| TakError("invalid end frame".into()))?;
    let rate = field("FrameRate")?
        .trim()
        .parse::<f64>()
        .map_err(|_| TakError("invalid frame rate".into()))?;
    if lo != i64::from(start)
        || hi != i64::from(stop)
        || !rate.is_finite()
        || rate <= 0.0
    {
        return err("metadata clock disagrees with manifest");
    }
    Ok(rate)
}

fn clock(metadata: &[u8], start: u32, stop: u32) -> Result<f64> {
    // Same MetaData parser as the ordinary hybrid layout.
    let props = crate::tak::metadata::parse_properties(metadata)?;
    clock_props(&props, start, stop)
}

#[derive(Deserialize)]
struct Node {
    properties: Vec<Property>,
}

#[derive(Deserialize)]
struct Property {
    name: String,
    value: Option<Value>,
}

fn marker_number(node: &Node, tail: &[u8]) -> Result<Option<u32>> {
    let mut names = node.properties.iter().filter(|p| p.name == "NodeName");
    let mut name = names.next().and_then(|p| p.value.as_ref());
    let mut duplicate_node_name = false;
    for p in names {
        duplicate_node_name = true;
        name = p.value.as_ref();
    }
    crate::tak::nodes::marker_number(name, duplicate_node_name, tail).map_err(TakError)
}

fn is_plate(node: &Node) -> Result<bool> {
    let mut kind = None;
    let mut corners = false;
    for p in &node.properties {
        if p.name == "DeviceNode_DeviceType" {
            let v = p
                .value
                .as_ref()
                .ok_or_else(|| TakError("missing device type".into()))?;
            kind = match (v.as_str(), v.as_u64()) {
                (Some("1"), _) | (_, Some(1)) => Some(false),
                (Some("2"), _) | (_, Some(2)) => Some(true),
                _ => return err("unknown device type"),
            };
        }
        corners |= p.name.starts_with("DeviceNode_Corner");
    }
    if kind != Some(corners) {
        return err("ambiguous device type");
    }
    Ok(corners)
}

struct Inventory {
    markers: HashMap<Uid, Option<u32>>,
    devices: HashMap<Uid, bool>,
    seen: HashSet<Uid>,
    group: Option<(Uid, usize)>,
    storage_only: bool,
}

fn wide(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

impl Inventory {
    fn from_parsed(metadata: &MarkerMetadata, devices: &[DeviceNode], nodes: &[u8]) -> Result<Self> {
        if metadata.markers.len().saturating_add(devices.len()) > MAX_RECORDS {
            return err("too many nodes");
        }
        let mut markers = HashMap::new();
        for entry in &metadata.marker_numbers {
            let number = entry.number.clone().map_err(TakError)?;
            if markers.insert(entry.uid, number).is_some() {
                return err("duplicate marker UID");
            }
        }
        let mut device_map = HashMap::new();
        for device in devices {
            if device.uid == [0; 16]
                || markers.contains_key(&device.uid)
                || device_map.insert(device.uid, device.forceplate).is_some()
            {
                return err("ambiguous device UID");
            }
        }
        if markers.is_empty() {
            return err("no marker nodes");
        }
        let storage_only = markers.contains_key(&[0; 16]);
        if storage_only && memmem::find(nodes, &wide("Unlabeled ")).is_some() {
            return err("cannot assign numbers to a zero-UID import");
        }
        Ok(Self {
            markers,
            devices: device_map,
            seen: HashSet::new(),
            group: None,
            storage_only,
        })
    }

    fn parse(nodes: &[u8]) -> Result<Self> {
        let mut markers = HashMap::new();
        let mut devices = HashMap::new();
        let class = b"class MoCapCore::cDeviceNode<float,16>";
        let mut device = (class.len() as u16).to_le_bytes().to_vec();
        device.extend_from_slice(class);
        let tokens = [wide("DeviceNode_DeviceType"), wide("DeviceNode_Corner")];
        let mut covered = [0usize; 2];
        for (signature, marker) in [
            (b"\x06\x00Marker".as_slice(), true),
            (b"\x06\x00M\x00a\x00r\x00k\x00e\x00r\x00", true),
            (b"\x0a\x00ForcePlate", false),
            (
                b"\x0a\x00F\x00o\x00r\x00c\x00e\x00P\x00l\x00a\x00t\x00e\x00",
                false,
            ),
            (device.as_slice(), false),
        ] {
            for at in memmem::find_iter(nodes, signature) {
                if markers.len() + devices.len() >= MAX_RECORDS {
                    return err("too many nodes");
                }
                let mut input = Input(&nodes[at + signature.len()..]);
                let text = input.text()?;
                let node: Node = json(text.as_bytes())?;
                let tail = input.0;
                let uid: Uid = input.take(19).and_then(|_| input.field())?;
                if marker {
                    let number = marker_number(&node, tail)?;
                    if markers.insert(uid, number).is_some() {
                        return err("duplicate marker UID");
                    }
                } else {
                    if uid == [0; 16]
                        || markers.contains_key(&uid)
                        || devices.insert(uid, is_plate(&node)?).is_some()
                    {
                        return err("ambiguous device UID");
                    }
                    let start = at + signature.len() + 2;
                    let end = nodes.len() - tail.len();
                    let props = nodes
                        .get(start..end)
                        .ok_or_else(|| TakError("invalid device record".into()))?;
                    for (i, token) in tokens.iter().enumerate() {
                        covered[i] += memmem::find_iter(props, token).count();
                    }
                }
            }
        }
        for (i, token) in tokens.iter().enumerate() {
            if memmem::find_iter(nodes, token).count() != covered[i] {
                return err("unrecognized device record");
            }
        }
        if markers.is_empty() {
            return err("no marker nodes");
        }
        let storage_only = markers.contains_key(&[0; 16]);
        if storage_only && memmem::find(nodes, &wide("Unlabeled ")).is_some() {
            return err("cannot assign numbers to a zero-UID import");
        }
        Ok(Self {
            markers,
            devices,
            seen: HashSet::new(),
            group: None,
            storage_only,
        })
    }

    fn link(
        &mut self,
        uid: Uid,
        name: &str,
        width: usize,
        role: Role,
        marker: bool,
    ) -> Result<(&'static str, Option<(Uid, Option<u32>)>)> {
        if let Some(suffix) = name.strip_prefix("AnalogChannel") {
            let plate = *self
                .devices
                .get(&uid)
                .ok_or_else(|| TakError("missing device UID".into()))?;
            let lane = suffix
                .trim()
                .parse::<usize>()
                .map_err(|_| TakError("bad analog lane".into()))?;
            if lane == 0 && self.seen.insert(uid) {
                self.group = Some((uid, 0));
            }
            if self.group != Some((uid, lane))
                || marker
                || !matches!((plate, role), (true, Role::Plates) | (false, Role::Analog))
            {
                return err("invalid device group or role");
            }
            self.group = Some((
                uid,
                lane.checked_add(1)
                    .ok_or_else(|| TakError("lane overflow".into()))?,
            ));
            return Ok((if plate { "plates" } else { "analog" }, None));
        }
        if !matches!(role, Role::Spatial) || self.devices.contains_key(&uid) {
            return err("invalid spatial role");
        }
        if let Some(&number) = self.markers.get(&uid) {
            if name == "Translation" {
                if !marker || width != 4 || !self.seen.insert(uid) {
                    return err("ambiguous marker channel");
                }
                let number = if self.storage_only { None } else { number };
                return Ok(("spatial", Some((uid, number))));
            }
            // The storage-only fallback follows the hybrid Translation flags.
            if !self.storage_only {
                return err("non-Translation channel with marker UID");
            }
        }
        if marker {
            return err("unknown marker UID");
        }
        Ok(("spatial", None))
    }

    fn finish(self) -> Result<()> {
        if self.markers.keys().any(|uid| !self.seen.contains(uid))
            || self
                .devices
                .iter()
                .any(|(uid, &plate)| plate && !self.seen.contains(uid))
        {
            return err("missing marker or force plate channel");
        }
        Ok(())
    }
}

#[derive(Deserialize)]
struct Table {
    streams: Vec<Stream>,
    #[serde(default)]
    dropped: Vec<Stream>,
}

#[derive(Deserialize)]
struct Stream {
    name: String,
    index: u64,
    size: usize,
    offset: Option<usize>,
}

impl Layout {
    pub(crate) fn parse(manifest: &[u8], presence_bytes: &[u8]) -> Result<Self> {
        Self::parse_mode(manifest, presence_bytes, false)
    }

    /// Reader path: parse marker/device metadata once and derive the inventory from it.
    pub(crate) fn parse_reader(manifest: &[u8], presence_bytes: &[u8]) -> Result<Self> {
        Self::parse_mode(manifest, presence_bytes, true)
    }

    fn parse_mode(manifest: &[u8], presence_bytes: &[u8], reader: bool) -> Result<Self> {
        if manifest.len() > LIMIT || presence_bytes.len() > LIMIT {
            return err("hybrid part exceeds limit");
        }
        let parts = v2::blobs(manifest, 5)?;
        let info: Info = json(parts[0])?;
        let nodes = parts[1];
        let metadata = parts[2];
        let prefix: [u8; 10] = parts[3]
            .try_into()
            .map_err(|_| TakError("channel prefix length".into()))?;
        let [a, b, c] = info.stream_ids;
        let count = info.records.len();
        if !(info.start..=info.stop).contains(&info.first)
            || info.preview_stride != 8
            || !(3..=MAX_RECORDS).contains(&info.streams)
            || a == b
            || a == c
            || b == c
            || a.max(b).max(c) >= info.streams
            || prefix[..6] != [0xf3, 0x0a, 0x39, 0x4c, 2, 0]
            || prefix[6..] != (count as u32).to_le_bytes()
        {
            return err("invalid hybrid manifest");
        }
        let heads = v2::blobs(parts[4], count)?;
        let (rate, mut ids, marker_metadata, devices) = if reader {
            let parsed = crate::tak::parse_marker_metadata(nodes, metadata, MetadataOrder::MarkersFirst)?;
            let devices = crate::tak::parse_device_nodes(nodes)?;
            let rate = clock_props(&parsed.props, info.start, info.stop)?;
            let ids = Inventory::from_parsed(&parsed, &devices, nodes)?;
            (rate, ids, parsed, devices)
        } else {
            let rate = clock(metadata, info.start, info.stop)?;
            let ids = Inventory::parse(nodes)?;
            (rate, ids, MarkerMetadata::default(), Vec::new())
        };
        let max_channels = LIMIT
            .checked_sub(nodes.len())
            .and_then(|n| n.checked_sub(metadata.len()))
            .ok_or_else(|| TakError("hybrid channel budget exceeded".into()))?;
        let mut layout = Self {
            start: info.start,
            stop: info.stop,
            first: info.first,
            rate,
            specs: buffer(count)?,
            roles: buffer(count)?,
            runs: buffer(count)?,
            stream_ids: info.stream_ids,
            streams: info.streams,
            nodes: copy(nodes)?,
            metadata: copy(metadata)?,
            prefix,
            records: buffer(count)?,
            channel_bytes: prefix.len(),
            storage_only: ids.storage_only,
            marker_metadata,
            devices,
        };
        let spatial_count = info
            .records
            .iter()
            .filter(|(_, _, role, _)| matches!(role, Role::Spatial))
            .count();
        let runs = v2::blobs(presence_bytes, spatial_count)?;
        let mut runs = runs.into_iter();
        let mut first = None;
        for (&(width, rows, role, is_marker), head) in info.records.iter().zip(heads) {
            let (uid, name) = channel(head, width, rows)?;
            layout.channel_bytes = rows
                .checked_mul(4 * width)
                .and_then(|n| n.checked_add(head.len()))
                .and_then(|n| n.checked_add(layout.channel_bytes))
                .filter(|&n| n <= max_channels)
                .ok_or_else(|| TakError("hybrid channel budget exceeded".into()))?;
            let (role, marker) = ids.link(uid, &name, width, role, is_marker)?;
            let record_runs = if role == "spatial" {
                let bounds = is_marker.then_some((info.start, info.stop));
                let run_blob = runs
                    .next()
                    .ok_or_else(|| TakError("missing presence record".into()))?;
                presence_runs(run_blob, rows, bounds)?
            } else {
                Vec::new()
            };
            if let (true, Some(&(f, _))) = (is_marker, record_runs.first()) {
                first = Some(first.map_or(f, |old: u32| old.min(f)));
            }
            layout.specs.push((width, rows));
            layout.roles.push(role.to_owned());
            layout.runs.push(record_runs);
            layout.records.push(Record {
                head: copy(head)?,
                marker,
            });
        }
        if runs.next().is_some() {
            return err("unexpected presence records");
        }
        ids.finish()?;
        if first.unwrap_or(info.start) != info.first {
            return err("first marker frame disagrees with manifest");
        }
        Ok(layout)
    }

    /// A legacy import with a zero marker UID can be measured and preserved
    /// but must never be used to authorize a reset to recorded points.
    pub(crate) fn storage_only(&self) -> bool {
        self.storage_only
    }

    pub(crate) fn stream_ids(&self) -> [usize; 3] {
        self.stream_ids
    }

    pub(crate) fn streams(&self) -> usize {
        self.streams
    }

    pub(crate) fn take_nodes(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.nodes)
    }

    pub(crate) fn take_metadata(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.metadata)
    }

    pub(crate) fn take_marker_metadata(&mut self) -> MarkerMetadata {
        std::mem::take(&mut self.marker_metadata)
    }

    pub(crate) fn take_devices(&mut self) -> Vec<DeviceNode> {
        std::mem::take(&mut self.devices)
    }

    pub(crate) fn prefix(&self) -> [u8; 10] {
        self.prefix
    }

    pub(crate) fn channel_bytes(&self) -> usize {
        self.channel_bytes
    }

    pub(crate) fn record_count(&self) -> usize {
        self.records.len()
    }

    pub(crate) fn record_head(&self, index: usize) -> &[u8] {
        &self.records[index].head
    }

    pub(crate) fn record_is_marker(&self, index: usize) -> bool {
        self.records[index].marker.is_some()
    }

    pub(crate) fn role_indices(&self, role: &str) -> Vec<usize> {
        self.roles
            .iter()
            .enumerate()
            .filter_map(|(i, name)| (name == role).then_some(i))
            .collect()
    }

    /// Full frame lists for callers that need them (writer and full decode).
    pub(crate) fn expanded_frames(&self) -> Result<Vec<Vec<u32>>> {
        let mut out = buffer(self.runs.len())?;
        for runs in &self.runs {
            let total = runs
                .iter()
                .try_fold(0usize, |sum, &(_, n)| sum.checked_add(n as usize))
                .ok_or_else(|| TakError("run count overflow".into()))?;
            let mut frames = buffer(total)?;
            for &(lo, n) in runs {
                for off in 0..n {
                    frames.push(lo.checked_add(off).ok_or_else(|| TakError("frame overflow".into()))?);
                }
            }
            out.push(frames);
        }
        Ok(out)
    }

    pub(crate) fn present(&self, channels: &[Vec<u32>]) -> Result<State> {
        if channels.len() != self.records.len() || self.runs.len() != channels.len() {
            return err("channel count mismatch");
        }
        let marker_count = self.records.iter().filter(|r| r.marker.is_some()).count();
        let mut tracks = buffer(marker_count)?;
        for (i, rec) in self.records.iter().enumerate() {
            let Some((uid, number)) = rec.marker else {
                continue;
            };
            let runs = &self.runs[i];
            let count = runs
                .iter()
                .try_fold(0usize, |sum, &(_, n)| sum.checked_add(n as usize))
                .ok_or_else(|| TakError("marker row count mismatch".into()))?;
            let expected = count
                .checked_mul(4)
                .ok_or_else(|| TakError("marker row count mismatch".into()))?;
            if channels[i].len() != expected {
                return err("marker row count mismatch");
            }
            let mut frames = buffer(count)?;
            let mut xyz = buffer(count)?;
            let mut rows = channels[i].chunks_exact(4);
            for &(lo, n) in runs {
                for off in 0..n {
                    let frame = lo.checked_add(off).ok_or_else(|| TakError("frame overflow".into()))?;
                    let row = rows.next().ok_or_else(|| TakError("marker row count mismatch".into()))?;
                    if row[0] != frame || row[1..].iter().any(|v| v & 0x7fff_ffff == 0x7f80_0000) {
                        return err("wrong marker frame or infinite coordinate");
                    }
                    frames.push(frame);
                    xyz.push([row[1], row[2], row[3]].map(f32::from_bits));
                }
            }
            if rows.next().is_some() {
                return err("marker row count mismatch");
            }
            tracks.push(Track {
                uid: Some(uid),
                number,
                frames,
                xyz,
            });
        }
        Ok(State {
            start: self.start,
            stop: self.stop,
            rate: self.rate,
            tracks,
        })
    }

    /// Marker state from a complete `Channels.dat` stream in manifest order.
    pub(crate) fn present_bytes(&self, channels: &[u8]) -> Result<State> {
        let inventory = crate::tak::channels::iter_channel_inventory(channels)?;
        if inventory.len() != self.records.len() {
            return err("channel count mismatch");
        }
        let marker_count = self.records.iter().filter(|r| r.marker.is_some()).count();
        let mut tracks = buffer(marker_count)?;
        for (i, rec) in self.records.iter().enumerate() {
            let Some((uid, number)) = rec.marker else {
                continue;
            };
            let channel = &inventory[i];
            if channel.uid != uid
                || channel.kind != "Vector3fChannel"
                || channel.name != "Translation"
                || channel.dim() != 3
            {
                return err("marker row count mismatch");
            }
            let runs = &self.runs[i];
            let count = runs
                .iter()
                .try_fold(0usize, |sum, &(_, n)| sum.checked_add(n as usize))
                .ok_or_else(|| TakError("marker row count mismatch".into()))?;
            if channel.n_samples != count {
                return err("marker row count mismatch");
            }
            let data = channels
                .get(channel.data_start..channel.data_end)
                .ok_or_else(|| TakError("marker row count mismatch".into()))?;
            let mut frames = buffer(count)?;
            let mut xyz = buffer(count)?;
            let mut at = 0usize;
            for &(lo, n) in runs {
                for off in 0..n {
                    let frame = lo
                        .checked_add(off)
                        .ok_or_else(|| TakError("frame overflow".into()))?;
                    let row = data
                        .get(at..at + 16)
                        .ok_or_else(|| TakError("marker row count mismatch".into()))?;
                    let row_frame = u32::from_le_bytes([row[0], row[1], row[2], row[3]]);
                    let lanes = [
                        u32::from_le_bytes([row[4], row[5], row[6], row[7]]),
                        u32::from_le_bytes([row[8], row[9], row[10], row[11]]),
                        u32::from_le_bytes([row[12], row[13], row[14], row[15]]),
                    ];
                    if row_frame != frame || lanes.iter().any(|v| v & 0x7fff_ffff == 0x7f80_0000) {
                        return err("wrong marker frame or infinite coordinate");
                    }
                    frames.push(frame);
                    xyz.push(lanes.map(f32::from_bits));
                    at += 16;
                }
            }
            if at != data.len() {
                return err("marker row count mismatch");
            }
            tracks.push(Track {
                uid: Some(uid),
                number,
                frames,
                xyz,
            });
        }
        Ok(State {
            start: self.start,
            stop: self.stop,
            rate: self.rate,
            tracks,
        })
    }

    fn check_table(&self, table: &Table, table_at: usize) -> Result<()> {
        let rows = &table.streams;
        if rows.len() != self.streams || table.dropped.len() > MAX_RECORDS - self.streams {
            return err("recovery stream count mismatch");
        }
        let mut seen = HashSet::new();
        seen.try_reserve(rows.len() + table.dropped.len())
            .map_err(|e| TakError(e.to_string()))?;
        for row in rows.iter().chain(&table.dropped) {
            if row.size > 2 << 30 || !seen.insert(row.index) {
                return err("invalid stream size or duplicate source ordinal");
            }
        }
        for row in rows {
            let offset = row
                .offset
                .ok_or_else(|| TakError("missing stream offset".into()))?;
            if offset < 64 || offset > table_at || row.size > table_at - offset {
                return err("stream outside layout-1 body");
            }
        }
        let names = ["Nodes.dat", "MetaData.dat", "Channels.dat"];
        for (name, id) in names.into_iter().zip(self.stream_ids) {
            // Duplicate names survive in the table. The last occurrence is
            // the one selected by the viewer and the hybrid writer.
            if rows.iter().rposition(|s| s.name == name) != Some(id) {
                return err(format!("incorrect recovery stream ID for {name}"));
            }
        }
        Ok(())
    }

    fn check_channels(&self, channels: &[Vec<u32>]) -> Result<()> {
        if channels.len() != self.records.len()
            || self.specs.len() != channels.len()
            || self.runs.len() != channels.len()
        {
            return err("recovery channel count mismatch");
        }
        let mut size = self.prefix.len();
        for (i, words) in channels.iter().enumerate() {
            let (width, rows) = self.specs[i];
            if width == 0 || width.checked_mul(rows) != Some(words.len()) {
                return err("recovery channel shape mismatch");
            }
            size = words
                .len()
                .checked_mul(4)
                .and_then(|n| n.checked_add(self.records[i].head.len()))
                .and_then(|n| n.checked_add(size))
                .ok_or_else(|| TakError("channel size overflow".into()))?;
            if !self.runs[i].is_empty() {
                let mut frames = words.iter().step_by(width);
                for &(lo, n) in &self.runs[i] {
                    for off in 0..n {
                        let expected = lo.checked_add(off).ok_or_else(|| TakError("frame overflow".into()))?;
                        if frames.next() != Some(&expected) {
                            return err("spatial channel frames disagree with presence");
                        }
                    }
                }
                if frames.next().is_some() {
                    return err("spatial channel frames disagree with presence");
                }
            }
        }
        if size != self.channel_bytes {
            return err("recovery channel size mismatch");
        }
        Ok(())
    }

    pub(super) fn logical(&self, recovery: &[u8], channels: &[Vec<u32>]) -> Result<Vec<u8>> {
        if recovery.len() > LIMIT {
            return err("oversize recovery member");
        }
        let count = self
            .streams
            .checked_add(1)
            .ok_or_else(|| TakError("recovery stream count mismatch".into()))?;
        let parts = v2::blobs(recovery, count)?;
        let header = parts[0];
        let raw_table = parts[1];
        let seal = parts[2];
        if header.len() != 64
            || seal.len() != 32
            || !header.starts_with(b"TAKM-2\r\n\x01\x00\x00\x00")
        {
            return err("invalid layout-1 header or seal length");
        }
        let mut sizes = Input(&header[16..40]);
        let table_at = sizes.size()?;
        let table_size = sizes.size()?;
        let fixed = sizes.size()?;
        if table_at < header.len()
            || table_size > 16 << 20
            || table_size != raw_table.len()
            || table_at.checked_add(table_size) != Some(fixed)
            || fixed > LIMIT - seal.len()
        {
            return err("layout-1 table outside logical body");
        }
        let table: Table = json(raw_table)?;
        self.check_table(&table, table_at)?;
        self.check_channels(channels)?;

        // Opaque payloads follow table order. Gaps follow physical offsets.
        // Validate both sequences completely before reserving the output.
        let [nodes, meta, data] = self.stream_ids;
        let mut payloads = buffer(self.streams)?;
        let mut opaque = parts[4..].iter();
        for (i, row) in table.streams.iter().enumerate() {
            let bytes = if i == nodes {
                self.nodes.as_slice()
            } else if i == meta {
                self.metadata.as_slice()
            } else if i == data {
                &[]
            } else {
                *opaque
                    .next()
                    .ok_or_else(|| TakError("missing opaque stream".into()))?
            };
            let size = if i == data {
                self.channel_bytes
            } else {
                bytes.len()
            };
            if size != row.size {
                return err("recovery stream length mismatch");
            }
            payloads.push(bytes);
        }
        if opaque.next().is_some() {
            return err("unexpected opaque stream bytes");
        }
        let gaps = v2::blobs(parts[3], count)?;
        let mut order = buffer(self.streams)?;
        order.extend(0..self.streams);
        order.sort_unstable_by_key(|&i| (table.streams[i].offset, i));
        let mut before = buffer(self.streams)?;
        let mut cursor = header.len();
        for (slot, &i) in order.iter().enumerate() {
            let gap = gaps[slot];
            let row = &table.streams[i];
            if cursor.checked_add(gap.len()) != row.offset {
                return err("recovery stream overlap or gap mismatch");
            }
            before.push(gap);
            cursor = cursor
                .checked_add(gap.len())
                .and_then(|n| n.checked_add(row.size))
                .ok_or_else(|| TakError("recovery offset overflow".into()))?;
        }
        let tail = gaps[self.streams];
        if cursor.checked_add(tail.len()) != Some(table_at) {
            return err("invalid final recovery gap");
        }
        let total = fixed
            .checked_add(seal.len())
            .ok_or_else(|| TakError("layout-1 size overflow".into()))?;
        let mut out = buffer(total)?;
        out.extend_from_slice(header);
        for (i, gap) in order.into_iter().zip(before) {
            out.extend_from_slice(gap);
            if i == data {
                out.extend_from_slice(&self.prefix);
                for (record, words) in self.records.iter().zip(channels) {
                    out.extend_from_slice(&record.head);
                    for word in words {
                        out.extend_from_slice(&word.to_le_bytes());
                    }
                }
            } else {
                out.extend_from_slice(payloads[i]);
            }
        }
        out.extend_from_slice(tail);
        out.extend_from_slice(raw_table);
        if out.len() != fixed || Sha256::digest(&out).as_slice() != seal {
            return err("layout-1 logical seal mismatch");
        }
        out.extend_from_slice(seal);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pack(parts: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        for p in parts {
            out.extend_from_slice(&(p.len() as u64).to_le_bytes());
            out.extend_from_slice(p);
        }
        out
    }

    fn text(s: &str) -> Vec<u8> {
        let mut v = (s.encode_utf16().count() as u16).to_le_bytes().to_vec();
        v.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
        v
    }

    fn marker(uid: u8, name: &str, bound: bool) -> Vec<u8> {
        let mut v = if bound {
            text("Marker")
        } else {
            b"\x06\0Marker".to_vec()
        };
        v.extend(text(
            &json!({"properties": [{"name": "NodeName", "value": name}]}).to_string(),
        ));
        let mut tail = [0; 68];
        tail[16..19].copy_from_slice(&[0x4b, 0x7d, 5]);
        tail[19..35].fill(uid);
        tail[35] = 6;
        tail[36..40].copy_from_slice(&0.01f32.to_le_bytes());
        tail[48] = u8::from(bound);
        v.extend(tail);
        v
    }

    fn head(uid: u8, rows: u32) -> Vec<u8> {
        let mut v = b"\x0f\0Vector3fChannel\x04".to_vec();
        v.extend(text("Translation"));
        v.extend([uid; 16]);
        v.extend([0; 12]);
        v.extend(rows.to_le_bytes());
        v
    }

    fn words(values: &[u32]) -> Vec<u8> {
        values.iter().copied().flat_map(u32::to_le_bytes).collect()
    }

    #[test]
    fn exact_markers_and_noncontiguous_layout_one() {
        let info = json!({
            "start": 4, "stop": 8, "first": 7, "preview_stride": 8,
            "stream_ids": [2, 3, 1], "streams": 4,
            "records": [[4, 1, "spatial", true], [4, 0, "spatial", true]]
        })
        .to_string();
        let mut nodes = marker(8, "Unlabeled 29", true);
        nodes.extend(marker(7, "Unlabeled 000", false));
        let mut meta = vec![0x61, 0x0c, 0xc9, 0x70, 5];
        meta.extend(text(
            r#"<properties>
        <property name="StartFrame" value="4"/>
        <property name="EndFrame" value="8"/>
        <property><name>FrameRate</name><value>119.88</value></property>
        </properties>"#,
        ));
        let prefix = [0xf3, 0x0a, 0x39, 0x4c, 2, 0, 2, 0, 0, 0];
        let (a, b) = (head(7, 1), head(8, 0));
        let manifest = pack(&[info.as_bytes(), &nodes, &meta, &prefix, &pack(&[&a, &b])]);
        let runs = pack(&[&words(&[7, 1]), &[]]);
        let layout = Layout::parse(&manifest, &runs).unwrap();
        assert!(!layout.storage_only());
        let mut channels = vec![vec![7, 0x8000_0000, 0x7f80_0001, 0], vec![]];
        let state = layout.present(&channels).unwrap();
        assert_eq!(state.rate, 119.88);
        assert_eq!(state.tracks[0].uid, Some([7; 16]));
        assert_eq!(state.tracks[0].number, Some(0));
        assert_eq!(
            state.tracks[0].xyz[0].map(f32::to_bits),
            [channels[0][1], channels[0][2], channels[0][3]]
        );
        assert_eq!(state.tracks[1].number, None);
        assert!(state.tracks[1].xyz.is_empty());
        assert!(Layout::parse(&manifest, &pack(&[&words(&[6, 1]), &[]])).is_err());
        assert!(Layout::parse(&manifest, &runs[..runs.len() - 1]).is_err());

        // First table entry has a shadowed name. Store it last in physical order.
        let stream = [prefix.to_vec(), a, words(&channels[0]), b].concat();
        let opaque = b"old nodes";
        let names = ["Nodes.dat", "Channels.dat", "Nodes.dat", "MetaData.dat"];
        let payloads = [opaque.as_slice(), &stream, &nodes, &meta];
        let gaps: [&[u8]; 5] = [b"x", b"", b"y", b"z", b"!"];
        let mut body = vec![0; 64];
        let mut rows = vec![json!(null); 4];
        for (i, gap) in [3, 2, 1, 0].into_iter().zip(gaps) {
            body.extend_from_slice(gap);
            rows[i] =
                json!({"name":names[i], "index":i, "offset":body.len(), "size":payloads[i].len()});
            body.extend_from_slice(payloads[i]);
        }
        body.extend_from_slice(gaps[4]);
        let table = json!({"streams": rows}).to_string();
        let at = body.len();
        body[..12].copy_from_slice(b"TAKM-2\r\n\x01\0\0\0");
        for (i, n) in [at, table.len(), at + table.len()].into_iter().enumerate() {
            body[16 + i * 8..24 + i * 8].copy_from_slice(&(n as u64).to_le_bytes());
        }
        body.extend_from_slice(table.as_bytes());
        let seal = Sha256::digest(&body);
        let recovery = pack(&[&body[..64], table.as_bytes(), &seal, &pack(&gaps), opaque]);
        body.extend_from_slice(&seal);
        assert_eq!(layout.logical(&recovery, &channels).unwrap(), body);
        let mut bad = recovery.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert!(layout.logical(&bad, &channels).is_err());
        channels[0][1] = 0x7f80_0000;
        assert!(layout.present(&channels).is_err());
        assert!(layout.logical(&recovery, &channels).is_err());
    }

    #[test]
    fn uid_and_run_limits() {
        let zero = marker(0, "fixed", false);
        assert!(Inventory::parse(&zero).unwrap().storage_only);
        assert!(Inventory::parse(&marker(0, "Unlabeled 1", false)).is_err());
        assert!(Inventory::parse(&[zero.clone(), zero].concat()).is_err());
        assert!(Inventory::parse(&marker(1, "Unlabeled 4294967296", false)).is_err());
        assert_eq!(
            presence(&words(&[u32::MAX, 1]), 1, None).unwrap(),
            vec![u32::MAX]
        );
        assert!(presence(&words(&[u32::MAX, 2]), 2, None).is_err());
        assert!(presence(&words(&[3, 3, 5, 1]), 4, None).is_err());
        assert!(presence(&words(&[3, 0]), 1, None).is_err());
    }
}
