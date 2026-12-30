//! TAKM layout 2: seekable USTAR and lossless packed channel stages.

use pco::standalone::{DecompressorItem, FileDecompressor};
use serde::Deserialize;
use std::{collections::HashSet, fs::File};

use super::*;
use crate::tak::{channels, metadata};

pub(crate) const BLOCK: usize = 512;
const LIMIT: usize = 1 << 30;
const CATALOG_LIMIT: usize = 16 << 10;
const FRONT: usize = 64 << 10;
const JOURNAL_LIMIT: usize = 64 << 20;
const STRIDE: u32 = 8;
const CATALOG: &str = "takm.json";
const SEAL: &str = "seal.sha256";
const BASE: &str = "comments.csv";
const PARTS: [(&str, &str, &str); 8] = [
    ("manifest", "manifest.bin.zst", "zstd"),
    ("presence", "presence.bin.zst", "zstd"),
    ("first", "first.pco.parts", "pco"),
    ("preview", "preview.pco.parts", "pco"),
    ("exact", "exact.pco.parts", "pco"),
    ("plates", "plates.xor.zst", "xor-zstd"),
    ("analog", "analog.pco.parts", "pco"),
    ("recovery", "recovery.bin.zst", "zstd"),
];

/// Independent ceilings for packed member bytes and expanded data.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub packed: usize,
    pub expanded: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            packed: LIMIT,
            expanded: LIMIT,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
enum Profile {
    #[default]
    Hybrid,
    OpaqueV1,
    #[serde(rename = "hybrid-compact-fp-v1")]
    HybridCompactFpV1,
    #[serde(rename = "c3d-v1")]
    C3d,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HybridParts {
    manifest: Descriptor,
    presence: Descriptor,
    first: Descriptor,
    preview: Descriptor,
    exact: Descriptor,
    plates: Descriptor,
    analog: Descriptor,
    recovery: Descriptor,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpaqueParts {
    recovery: Descriptor,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Parts {
    Hybrid(Box<HybridParts>),
    Opaque(OpaqueParts),
    Motion { motion: Descriptor },
}

#[derive(Deserialize)]
struct Descriptor(String, String, usize, String);

#[derive(Deserialize)]
struct LegacyCatalog {
    takm: u32,
    #[serde(default)]
    profile: Profile,
    parts: Parts,
    source: Option<super::Source>,
    progress: Option<i64>,
    tar_comment_header: Option<String>,
    tar_comment_size: Option<u64>,
}

impl LegacyCatalog {
    fn parse(raw: &[u8]) -> Result<Self> {
        if raw.len() > CATALOG_LIMIT {
            return err("TAKM2 catalog is too large");
        }
        let catalog: Self = serde_json::from_slice(raw).map_err(invalid)?;
        if catalog.takm != 2
            || (catalog.profile == Profile::Hybrid) != matches!(catalog.parts, Parts::Hybrid(_))
            || (catalog.profile == Profile::C3d) != matches!(catalog.parts, Parts::Motion { .. })
            || (catalog.profile == Profile::C3d && catalog.source.as_ref().is_none_or(|s|
                !lower_hex_digest(&s.sha256) || s.name.contains(['/', '\\', ':'])
                || !crate::c3d::command::is_c3d(Path::new(&s.name))))
        {
            return err("Invalid TAKM2 version or profile");
        }
        for (i, part) in catalog.parts().iter().enumerate() {
            if let Some(Descriptor(name, codec, expanded, sha)) = part {
                let (_, expected_name, expected_codec) = if catalog.profile == Profile::C3d {
                    ("motion", "motion.c3d", "raw")
                } else { PARTS[i] };
                if name != expected_name
                    || codec != expected_codec
                    || (codec == "pco" && *expanded != 0)
                    || !lower_hex_digest(sha)
                {
                    return err("Invalid TAKM2 part descriptor");
                }
            }
        }
        Ok(catalog)
    }

    fn parts(&self) -> [Option<&Descriptor>; 8] {
        match &self.parts {
            Parts::Hybrid(p) => [
                Some(&p.manifest),
                Some(&p.presence),
                Some(&p.first),
                Some(&p.preview),
                Some(&p.exact),
                Some(&p.plates),
                Some(&p.analog),
                Some(&p.recovery),
            ],
            Parts::Opaque(p) => [None, None, None, None, None, None, None, Some(&p.recovery)],
            Parts::Motion { motion } => [Some(motion), None, None, None, None, None, None, None],
        }
    }

}

pub(crate) type MemberInput<'a> = dyn FnMut(&str) -> Result<Vec<u8>> + 'a;

/// Descriptor facts shared by legacy and compact catalogs.
#[derive(Clone, Copy)]
struct PartInfo<'a> {
    name: &'a str,
    expanded: usize,
    packed: Option<usize>,
    digest: &'a str,
}

struct Catalog {
    profile: Profile,
    legacy: Option<LegacyCatalog>,
    compact: Option<compact::Catalog>,
}

impl Catalog {
    fn parse(raw: &[u8]) -> Result<Self> {
        if raw.len() > CATALOG_LIMIT {
            return err("TAKM2 catalog is too large");
        }
        match LegacyCatalog::parse(raw) {
            Ok(legacy) => Ok(Self {
                profile: legacy.profile,
                legacy: Some(legacy),
                compact: None,
            }),
            Err(legacy_error) => {
                let named = raw
                    .windows(compact::PROFILE.len())
                    .any(|window| window == compact::PROFILE.as_bytes());
                if !named {
                    return Err(legacy_error);
                }
                let compact = compact::parse_catalog(raw)?;
                Ok(Self {
                    profile: Profile::HybridCompactFpV1,
                    legacy: None,
                    compact: Some(compact),
                })
            }
        }
    }

    fn is_compact(&self) -> bool {
        self.compact.is_some()
    }

    fn source(&self) -> Option<&super::Source> {
        self.legacy.as_ref().and_then(|legacy| legacy.source.as_ref())
    }

    fn progress(&self) -> Option<i64> {
        self.legacy.as_ref().and_then(|legacy| legacy.progress)
    }

    fn tar_comment_header(&self) -> Option<&str> {
        match (&self.legacy, &self.compact) {
            (Some(legacy), _) => legacy.tar_comment_header.as_deref(),
            (_, Some(compact)) => Some(compact.tar_comment_header.as_str()),
            _ => None,
        }
    }

    fn tar_comment_size(&self) -> Option<u64> {
        match (&self.legacy, &self.compact) {
            (Some(legacy), _) => legacy.tar_comment_size,
            (_, Some(compact)) => Some(compact.tar_comment_size as u64),
            _ => None,
        }
    }

    fn first_points(&self) -> Option<(u8, usize)> {
        self.compact.as_ref().map(|compact| {
            (compact.first_points_origin, compact.parts.first_points.1)
        })
    }

    fn parts(&self) -> [Option<PartInfo<'_>>; 9] {
        if let Some(compact) = &self.compact {
            let p = &compact.parts;
            [
                Some(PartInfo { name: compact::KEYS[0], expanded: p.manifest.2, packed: Some(p.manifest.1), digest: &p.manifest.3 }),
                Some(PartInfo { name: compact::KEYS[1], expanded: p.presence.2, packed: Some(p.presence.1), digest: &p.presence.3 }),
                Some(PartInfo { name: compact::KEYS[2], expanded: p.first.2, packed: Some(p.first.1), digest: &p.first.3 }),
                Some(PartInfo { name: compact::KEYS[3], expanded: p.preview.2, packed: Some(p.preview.1), digest: &p.preview.3 }),
                Some(PartInfo { name: compact::KEYS[4], expanded: p.exact.2, packed: Some(p.exact.1), digest: &p.exact.3 }),
                Some(PartInfo { name: compact::KEYS[5], expanded: p.plates.2, packed: Some(p.plates.1), digest: &p.plates.3 }),
                Some(PartInfo { name: compact::KEYS[6], expanded: p.analog.2, packed: Some(p.analog.1), digest: &p.analog.3 }),
                Some(PartInfo { name: compact::KEYS[7], expanded: p.recovery.2, packed: Some(p.recovery.1), digest: &p.recovery.3 }),
                Some(PartInfo { name: compact::KEYS[8], expanded: p.first_points.2, packed: Some(p.first_points.1), digest: &p.first_points.3 }),
            ]
        } else {
            let legacy = self.legacy.as_ref().expect("catalog kind");
            let mut out = [None; 9];
            for (i, part) in legacy.parts().into_iter().enumerate() {
                if let Some(d) = part {
                    out[i] = Some(PartInfo {
                        name: &d.0,
                        expanded: d.2,
                        packed: None,
                        digest: &d.3,
                    });
                }
            }
            out
        }
    }

    fn part(
        &self,
        index: usize,
        limits: Limits,
        member: &mut MemberInput<'_>,
    ) -> Result<(Vec<u8>, usize)> {
        let Some(info) = self.parts()[index] else {
            return err("Missing TAKM2 part");
        };
        if info.expanded > limits.expanded {
            return err("TAKM2 member exceeds expanded byte limit");
        }
        let data = member(info.name)?;
        if data.len() > limits.packed {
            return err("TAKM2 member exceeds packed byte limit");
        }
        if let Some(packed) = info.packed {
            if data.len() != packed {
                return err("Wrong packed TAKM2 member length");
            }
        }
        if sha256_hex(&data) != info.digest {
            return err(format!("TAKM2 packed SHA-256 mismatch ({})", info.name));
        }
        Ok((data, info.expanded))
    }

    fn expanded(
        &self,
        index: usize,
        limits: Limits,
        member: &mut MemberInput<'_>,
    ) -> Result<Vec<u8>> {
        let (data, size) = self.part(index, limits, member)?;
        expand_zstd(&data, size)
    }
}

fn invalid(error: impl std::fmt::Display) -> TakError {
    TakError(format!("Invalid TAKM2 data: {error}"))
}

fn lower_hex_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(crate) enum FrameError {
    FrameLength,
    Setup(std::io::Error),
    Decode(std::io::Error),
    OutputLength,
}

/// Callers check the advertised size against their own budget before expansion.
pub(crate) fn expand_frame(packed: &[u8], size: usize) -> std::result::Result<Vec<u8>, FrameError> {
    if zstd::zstd_safe::find_frame_compressed_size(packed).ok() != Some(packed.len()) {
        return Err(FrameError::FrameLength);
    }
    let mut decoder = zstd::bulk::Decompressor::new().map_err(FrameError::Setup)?;
    decoder.window_log_max(23).map_err(FrameError::Setup)?;
    let out = decoder.decompress(packed, size).map_err(FrameError::Decode)?;
    if out.len() != size {
        return Err(FrameError::OutputLength);
    }
    Ok(out)
}

fn expand_zstd(packed: &[u8], size: usize) -> Result<Vec<u8>> {
    expand_frame(packed, size).map_err(|e| match e {
        FrameError::FrameLength => TakError("Invalid TAKM2 Zstandard frame length".into()),
        FrameError::Setup(e) | FrameError::Decode(e) => invalid(e),
        FrameError::OutputLength => TakError("Wrong expanded TAKM2 member length".into()),
    })
}

pub(super) fn decode_pco<T: pco::data_types::Number + Default + Clone>(
    src: &[u8],
    count: usize,
) -> Result<Vec<T>> {
    if src.is_empty() && count == 0 {
        return Ok(Vec::new());
    }
    let (decoder, mut src) = FileDecompressor::new(src).map_err(invalid)?;
    let mut output = Vec::new();
    output.try_reserve_exact(count).map_err(invalid)?;
    loop {
        match decoder.chunk_decompressor::<T, _>(src).map_err(invalid)? {
            DecompressorItem::Chunk(mut chunk) => {
                let n = chunk.n();
                let end = output
                    .len()
                    .checked_add(n)
                    .filter(|&end| end <= count)
                    .ok_or_else(|| invalid("too many PCo words"))?;
                let start = output.len();
                output.resize(end, T::default());
                let progress = chunk.read(&mut output[start..]).map_err(invalid)?;
                if !progress.finished || progress.n_processed != n {
                    return err("Truncated TAKM2 PCo words");
                }
                src = chunk.into_src();
            }
            DecompressorItem::EndOfData(rest) => {
                if !rest.is_empty() || output.len() != count {
                    return err("Unexpected TAKM2 PCo stream length");
                }
                return Ok(output);
            }
        }
    }
}

pub(super) fn blobs(mut raw: &[u8], count: usize) -> Result<Vec<&[u8]>> {
    if count > raw.len() / 8 {
        return err("Truncated TAKM2 blob list");
    }
    let mut result = Vec::with_capacity(count);
    for _ in 0..count {
        let head = raw
            .get(..8)
            .ok_or_else(|| invalid("truncated blob length"))?;
        let size = usize::try_from(u64_le(head, 0)).map_err(invalid)?;
        let (blob, rest) = raw[8..]
            .split_at_checked(size)
            .ok_or_else(|| invalid("truncated blob"))?;
        result.push(blob);
        raw = rest;
    }
    if !raw.is_empty() {
        return err("Unexpected trailing TAKM2 blob bytes");
    }
    Ok(result)
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Role {
    Spatial,
    Plates,
    Analog,
}

#[derive(Deserialize)]
struct Info {
    start: u32,
    stop: u32,
    first: u32,
    preview_stride: u32,
    records: Vec<(usize, usize, Role, bool)>,
    stream_ids: [usize; 3],
    streams: usize,
}

struct Record {
    width: usize,
    count: usize,
    role: Role,
    marker: bool,
    head: Vec<u8>,
    runs: Vec<(u32, u32)>,
}

struct Manifest {
    info: Info,
    nodes: Vec<u8>,
    metadata: Vec<u8>,
    header: [u8; 10],
    records: Vec<Record>,
    channel_size: usize,
    marker_metadata: crate::tak::MarkerMetadata,
    devices: Vec<crate::tak::nodes::DeviceNode>,
}

impl Manifest {
    fn read(raw: &[u8], expanded: usize) -> Result<Self> {
        let parts = blobs(raw, 5)?;
        let info: Info = serde_json::from_slice(parts[0]).map_err(invalid)?;
        let header: [u8; 10] = parts[3].try_into().map_err(invalid)?;
        let stream_ids: HashSet<_> = info.stream_ids.into_iter().collect();
        if info.preview_stride != STRIDE
            || !(info.start..=info.stop).contains(&info.first)
            || u64::from(info.stop) - u64::from(info.start) + 1 > (expanded / 4) as u64
            || stream_ids.len() != 3
            || stream_ids.iter().any(|&i| i >= info.streams)
            || !header.starts_with(&channels::CHANNELS_HEADER)
            || u32_le(&header, 6) as usize != info.records.len()
        {
            return err("Invalid TAKM2 channel manifest");
        }
        let (nodes, metadata) = (parts[1].to_vec(), parts[2].to_vec());
        let heads = blobs(parts[4], info.records.len())?;
        let devices = crate::tak::parse_device_nodes(&nodes)?;
        let device_uids: HashSet<_> = devices
            .iter()
            .map(|device| (device.uid, device.forceplate))
            .collect();
        let parsed = crate::tak::parse_marker_metadata(
            &nodes,
            &metadata,
            crate::tak::MetadataOrder::MarkersFirst,
        )?;
        let marker_uids: HashSet<_> = parsed.markers.iter().map(|marker| marker.uid).collect();
        for (key, frame) in [("StartFrame", info.start), ("EndFrame", info.stop)] {
            if parsed.props
                .iter()
                .find(|(name, _)| name == key)
                .and_then(|(_, value)| metadata::python_int(value).ok())
                != Some(i64::from(frame))
            {
                return err("TAKM2 frame bounds disagree with metadata");
            }
        }

        // Validate the stored record headers with the existing channel parser.
        let mut channel_size = header.len();
        let mut records = Vec::with_capacity(heads.len());
        let mut record_bytes = header.to_vec();
        record_bytes[6..].copy_from_slice(&1u32.to_le_bytes());
        for (&(width, count, role, marker), head) in info.records.iter().zip(heads) {
            let count_at = head
                .len()
                .checked_sub(4)
                .ok_or_else(|| invalid("short channel header"))?;
            if u32_le(head, count_at) as usize != count {
                return err("TAKM2 channel header count mismatch");
            }
            record_bytes.truncate(header.len());
            record_bytes.extend_from_slice(head);
            record_bytes[header.len() + count_at..].fill(0);
            let record = channels::iter_channel_inventory(&record_bytes)?
                .pop()
                .ok_or_else(|| invalid("missing channel header"))?;
            let expected_role = if device_uids.contains(&(record.uid, true)) {
                Role::Plates
            } else if device_uids.contains(&(record.uid, false))
                || record.name.starts_with("AnalogChannel")
            {
                Role::Analog
            } else {
                Role::Spatial
            };
            let expected_marker = expected_role == Role::Spatial
                && record.name == "Translation"
                && marker_uids.contains(&record.uid);
            if width != record.dim() + 1 || role != expected_role || marker != expected_marker {
                return err("TAKM2 channel header disagrees with manifest");
            }
            channel_size = count
                .checked_mul(width * 4)
                .and_then(|bytes| bytes.checked_add(head.len()))
                .and_then(|bytes| bytes.checked_add(channel_size))
                .filter(|&bytes| bytes <= expanded)
                .ok_or_else(|| invalid("legacy channels exceed expanded byte limit"))?;
            records.push(Record {
                width,
                count,
                role,
                marker,
                head: head.to_vec(),
                runs: Vec::new(),
            });
        }
        Ok(Self {
            info,
            nodes,
            metadata,
            header,
            records,
            channel_size,
            marker_metadata: parsed,
            devices,
        })
    }

    fn read_presence(&mut self, raw: &[u8]) -> Result<()> {
        let count = self
            .records
            .iter()
            .filter(|r| r.role == Role::Spatial)
            .count();
        let mut first = None;
        for (rec, raw_runs) in self
            .records
            .iter_mut()
            .filter(|r| r.role == Role::Spatial)
            .zip(blobs(raw, count)?)
        {
            if raw_runs.len() % 8 != 0 || raw_runs.len() / 8 > rec.count {
                return err("Invalid TAKM2 presence run length");
            }
            let mut previous_end = None;
            let mut total = 0usize;
            for run in raw_runs.chunks_exact(8) {
                let (frame, n) = (u32_le(run, 0), u32_le(run, 4));
                let last = frame
                    .checked_add(n.saturating_sub(1))
                    .ok_or_else(|| invalid("presence frame overflow"))?;
                if n == 0
                    || previous_end.is_some_and(|end| end >= frame)
                    || (rec.marker && (frame < self.info.start || last > self.info.stop))
                {
                    return err("Invalid TAKM2 presence run");
                }
                total = total
                    .checked_add(n as usize)
                    .ok_or_else(|| invalid("presence count overflow"))?;
                previous_end = Some(last);
                rec.runs.push((frame, n));
                if rec.marker {
                    first = Some(first.map_or(frame, |f: u32| f.min(frame)));
                }
            }
            if total != rec.count {
                return err("TAKM2 presence count differs from channel header");
            }
        }
        if first.unwrap_or(self.info.start) != self.info.first {
            return err("TAKM2 first frame disagrees with marker presence");
        }
        Ok(())
    }
}

fn manifest_from_layout(layout: &mut compact::Layout) -> Result<Manifest> {
    let mut descriptors = Vec::with_capacity(layout.record_count());
    for index in 0..layout.record_count() {
        let (width, count) = layout.specs[index];
        let role = match layout.roles[index].as_str() {
            "spatial" => Role::Spatial,
            "plates" => Role::Plates,
            "analog" => Role::Analog,
            _ => return err("unknown channel role"),
        };
        descriptors.push((width, count, role, layout.record_is_marker(index)));
    }
    let mut records = Vec::with_capacity(descriptors.len());
    for (index, &(width, count, role, marker)) in descriptors.iter().enumerate() {
        let runs = if role == Role::Spatial {
            layout.runs[index].clone()
        } else {
            Vec::new()
        };
        records.push(Record {
            width,
            count,
            role,
            marker,
            head: layout.record_head(index).to_vec(),
            runs,
        });
    }
    let nodes = layout.take_nodes();
    let metadata = layout.take_metadata();
    let devices = layout.take_devices();
    let marker_metadata = layout.take_marker_metadata();
    Ok(Manifest {
        info: Info {
            start: layout.start,
            stop: layout.stop,
            first: layout.first,
            preview_stride: STRIDE,
            records: descriptors,
            stream_ids: layout.stream_ids(),
            streams: layout.streams(),
        },
        nodes,
        metadata,
        header: layout.prefix(),
        records,
        channel_size: layout.channel_bytes(),
        marker_metadata,
        devices,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Motion {
    First = 0,
    Preview = 1,
    Exact = 2,
}

impl Motion {
    fn class(frame: u32, info: &Info) -> Self {
        if frame == info.first {
            Self::First
        } else if frame % STRIDE == info.start % STRIDE {
            Self::Preview
        } else {
            Self::Exact
        }
    }

    fn count(self, record: &Record, info: &Info) -> usize {
        let first = usize::from(
            record
                .runs
                .iter()
                .any(|&(lo, n)| info.first >= lo && info.first - lo < n),
        );
        if self == Self::First {
            return first;
        }
        let preview: usize = record
            .runs
            .iter()
            .map(|&(lo, n)| {
                let skip = (STRIDE + info.start % STRIDE - lo % STRIDE) % STRIDE;
                n.saturating_sub(skip).div_ceil(STRIDE) as usize
            })
            .sum::<usize>()
            - first * usize::from(info.first % STRIDE == info.start % STRIDE);
        if self == Self::Preview {
            preview
        } else {
            record.count - first - preview
        }
    }

    fn frames<'a>(self, record: &'a Record, info: &'a Info) -> impl Iterator<Item = u32> + 'a {
        record.runs.iter().flat_map(move |&(lo, n)| {
            let start = match self {
                Self::First => info.first.checked_sub(lo).unwrap_or(n),
                Self::Preview => (STRIDE + info.start % STRIDE - lo % STRIDE) % STRIDE,
                Self::Exact => 0,
            };
            let step = if self == Self::Preview {
                STRIDE as usize
            } else {
                1
            };
            (start..n)
                .step_by(step)
                .map(move |offset| lo + offset)
                .take(if self == Self::First { 1 } else { usize::MAX })
                .filter(move |&frame| Self::class(frame, info) == self)
        })
    }
}

/// Analog channels selected by the original device roles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalogKind {
    Plates,
    Other,
    All,
}

/// Reads and reuses decoded motion stages from an in-memory packed-member supplier.
pub struct Decoder {
    catalog: Catalog,
    limits: Limits,
    manifest: Manifest,
    motion: [Option<Vec<Vec<u8>>>; 3],
    compact: Option<CompactState>,
}

struct CompactState {
    layout: compact::Layout,
    plan: compact::Plan,
    first_rows: Option<Vec<Vec<u8>>>,
    preview_rows: Option<Vec<Vec<u8>>>,
    preview_tag: String,
    exact_tag: String,
}

impl Decoder {
    /// Decode manifest and exact presence. Opaque layouts instead use full recovery.
    pub fn read(
        catalog: &[u8],
        limits: Limits,
        mut member: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Self> {
        let mut decoder = Self::read_manifest(catalog, limits, &mut member)?;
        if decoder.compact.is_some() {
            return Ok(decoder);
        }
        let presence_cap = decoder
            .manifest
            .records
            .iter()
            .filter(|r| r.role == Role::Spatial)
            .fold(0usize, |total, r| {
                total.saturating_add(r.count.saturating_add(1).saturating_mul(8))
            });
        let presence_limits = Limits {
            expanded: limits.expanded.min(presence_cap),
            ..limits
        };
        decoder.manifest.read_presence(&decoder.catalog.expanded(
            1,
            presence_limits,
            &mut member,
        )?)?;
        Ok(decoder)
    }

    fn read_manifest(catalog: &[u8], limits: Limits, member: &mut MemberInput<'_>) -> Result<Self> {
        let catalog = Catalog::parse(catalog)?;
        if catalog.profile == Profile::OpaqueV1 {
            return err("TAKM2 opaque-v1 uses the full-read path");
        }
        if catalog.is_compact() {
            return Self::read_compact_manifest(catalog, limits, member);
        }
        let manifest = Manifest::read(&catalog.expanded(0, limits, member)?, limits.expanded)?;
        Ok(Self {
            catalog,
            limits,
            manifest,
            motion: [None, None, None],
            compact: None,
        })
    }

    fn read_compact_manifest(
        catalog: Catalog,
        limits: Limits,
        member: &mut MemberInput<'_>,
    ) -> Result<Self> {
        let manifest_bytes = catalog.expanded(0, limits, member)?;
        let presence_cap = {
            let parts = blobs(&manifest_bytes, 5)?;
            let info: Info = serde_json::from_slice(parts[0]).map_err(invalid)?;
            info.records
                .iter()
                .filter(|(_, _, role, _)| *role == Role::Spatial)
                .fold(0usize, |total, (_, count, _, _)| {
                    total.saturating_add(count.saturating_add(1).saturating_mul(8))
                })
        };
        let presence = catalog.expanded(
            1,
            Limits { expanded: limits.expanded.min(presence_cap), ..limits },
            member,
        )?;
        let mut layout = compact::Layout::parse_reader(&manifest_bytes, &presence)?;
        let manifest = manifest_from_layout(&mut layout)?;
        let plan = compact::Plan::new(&layout)?;
        let (preview_tag, exact_tag) = {
            let compact = catalog
                .compact
                .as_ref()
                .ok_or_else(|| invalid("missing compact catalog"))?;
            (compact.parts.preview.0.clone(), compact.parts.exact.0.clone())
        };
        Ok(Self {
            catalog,
            limits,
            manifest,
            motion: [None, None, None],
            compact: Some(CompactState {
                layout,
                plan,
                first_rows: None,
                preview_rows: None,
                preview_tag,
                exact_tag,
            }),
        })
    }

    pub(crate) fn clear_motion(&mut self) {
        self.motion = [None, None, None];
        if let Some(compact) = &mut self.compact {
            compact.first_rows = None;
            compact.preview_rows = None;
        }
        for record in &mut self.manifest.records {
            record.runs = Vec::new();
        }
    }

    pub fn nodes(&self) -> &[u8] {
        &self.manifest.nodes
    }
    pub fn metadata(&self) -> &[u8] {
        &self.manifest.metadata
    }
    pub(crate) fn marker_metadata(&self) -> &crate::tak::MarkerMetadata {
        &self.manifest.marker_metadata
    }
    pub(crate) fn devices(&self) -> &[crate::tak::nodes::DeviceNode] {
        &self.manifest.devices
    }
    /// Drop derived marker/device metadata before keeping the decoder for deferred analog work.
    pub(crate) fn clear_parsed_metadata(&mut self) {
        self.manifest.marker_metadata.props.clear();
        self.manifest.marker_metadata.assets.clear();
        self.manifest.marker_metadata.markers.clear();
        self.manifest.marker_metadata.marker_numbers.clear();
        self.manifest.devices.clear();
    }
    pub fn first_frame(&self) -> u32 {
        self.manifest.info.first
    }

    /// Exact presence in spatial channel order, paired with each unmodified header.
    pub fn spatial_presence(&self) -> impl Iterator<Item = (&[u8], &[(u32, u32)])> {
        self.manifest
            .records
            .iter()
            .filter(|r| r.role == Role::Spatial)
            .map(|r| (r.head.as_slice(), r.runs.as_slice()))
    }

    pub(crate) fn record_heads(&self) -> impl Iterator<Item = (&[u8], Option<AnalogKind>)> {
        self.manifest.records.iter().map(|r| {
            let kind = match r.role {
                Role::Spatial => None,
                Role::Plates => Some(AnalogKind::Plates),
                Role::Analog => Some(AnalogKind::Other),
            };
            (r.head.as_slice(), kind)
        })
    }

    pub fn first_channels(
        &mut self,
        mut member: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        self.spatial(Motion::First, &mut member)
    }

    pub fn preview_channels(
        &mut self,
        mut member: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        self.spatial(Motion::Preview, &mut member)
    }

    pub fn exact_channels(
        &mut self,
        mut member: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        self.spatial(Motion::Exact, &mut member)
    }

    fn load_motion(&mut self, stage: Motion, member: &mut MemberInput<'_>) -> Result<()> {
        if self.motion[stage as usize].is_some() {
            return Ok(());
        }
        let (packed, _) = self.catalog.part(2 + stage as usize, self.limits, member)?;
        let records: Vec<_> = self
            .manifest
            .records
            .iter()
            .filter(|r| r.role == Role::Spatial)
            .collect();
        let info = &self.manifest.info;
        let counts: Vec<_> = records.iter().map(|r| stage.count(r, info)).collect();
        let words = counts
            .iter()
            .zip(&records)
            .map(|(&n, r)| n * (r.width - 1))
            .sum();
        let parts = blobs(&packed, 1)?;
        let values = decode_pco::<f32>(parts[0], words)?;
        let mut offset = 0;
        let rows = records
            .iter()
            .zip(counts)
            .map(|(r, n)| {
                let end = offset + n * (r.width - 1);
                let out = pco_rows(r.width, n, stage.frames(r, info), &values[offset..end]);
                offset = end;
                out
            })
            .collect::<Result<_>>()?;
        self.motion[stage as usize] = Some(rows);
        Ok(())
    }

    /// Build a compact motion stream directly from packed members without full channel arrays.
    fn compact_spatial(&mut self, through: Motion, member: &mut MemberInput<'_>) -> Result<Vec<u8>> {
        if self.compact.as_ref().is_none_or(|compact| compact.first_rows.is_none()) {
            let (packed, _) = self.catalog.part(2, self.limits, member)?;
            let compact = self.compact.as_mut().ok_or_else(|| invalid("missing compact layout"))?;
            let rows = compact::first_rows(&compact.layout, &compact.plan, &packed)?;
            compact.first_rows = Some(rows);
        }
        if through == Motion::First {
            let compact = self.compact.as_ref().ok_or_else(|| invalid("missing compact layout"))?;
            let first = compact.first_rows.as_ref().ok_or_else(|| invalid("missing first rows"))?;
            return compact::output_rows(&compact.layout, &compact.plan, first, &[], Motion::First as usize);
        }
        if self.compact.as_ref().is_none_or(|compact| compact.preview_rows.is_none()) {
            let tag = {
                let compact = self.compact.as_ref().ok_or_else(|| invalid("missing compact layout"))?;
                compact.preview_tag.clone()
            };
            let by_axis = match tag.as_str() {
                "pco" => false,
                "axis" => true,
                _ => return err("unsupported preview codec"),
            };
            let (packed, _) = self.catalog.part(3, self.limits, member)?;
            let compact = self.compact.as_mut().ok_or_else(|| invalid("missing compact layout"))?;
            let rows = compact::preview_rows(&compact.layout, &compact.plan, by_axis, &packed)?;
            compact.preview_rows = Some(rows);
        }
        if through == Motion::Preview {
            let compact = self.compact.as_ref().ok_or_else(|| invalid("missing compact layout"))?;
            let first = compact.first_rows.as_ref().ok_or_else(|| invalid("missing first rows"))?;
            let preview = compact.preview_rows.as_ref().ok_or_else(|| invalid("missing preview rows"))?;
            return compact::output_rows(&compact.layout, &compact.plan, first, preview, Motion::Preview as usize);
        }
        let tag = {
            let compact = self.compact.as_ref().ok_or_else(|| invalid("missing compact layout"))?;
            compact.exact_tag.clone()
        };
        let (packed, _) = self.catalog.part(4, self.limits, member)?;
        let compact = self.compact.as_ref().ok_or_else(|| invalid("missing compact layout"))?;
        let first = compact.first_rows.as_ref().ok_or_else(|| invalid("missing first rows"))?;
        let preview = compact.preview_rows.as_ref().ok_or_else(|| invalid("missing preview rows"))?;
        let (mut out, bases) = compact::exact_rows(&compact.layout, &compact.plan, first, preview)?;
        compact::fill_exact_rows(&compact.layout, &compact.plan, &mut out, &bases, &tag, &packed)?;
        Ok(out)
    }

    fn compact_present_bytes(&self, channels: &[u8]) -> Result<compact::State> {
        let compact = self.compact.as_ref().ok_or_else(|| invalid("missing compact layout"))?;
        compact.layout.present_bytes(channels)
    }

    fn load_spatial(&mut self, through: Motion, member: &mut MemberInput<'_>) -> Result<()> {
        for stage in [Motion::First, Motion::Preview, Motion::Exact]
            .into_iter()
            .take(through as usize + 1)
        {
            self.load_motion(stage, member)?;
        }
        Ok(())
    }

    fn spatial(&mut self, through: Motion, member: &mut MemberInput<'_>) -> Result<Vec<u8>> {
        if self.compact.is_some() {
            return self.compact_spatial(through, member);
        }
        self.load_spatial(through, member)?;
        let count = self
            .manifest
            .records
            .iter()
            .filter(|r| r.role == Role::Spatial)
            .count();
        let mut output = make_header(self.manifest.header, count);
        for (index, r) in self
            .manifest
            .records
            .iter()
            .filter(|r| r.role == Role::Spatial)
            .enumerate()
        {
            self.append_spatial(&mut output, r, index, through)?;
        }
        Ok(output)
    }

    fn append_spatial(
        &self,
        out: &mut Vec<u8>,
        r: &Record,
        index: usize,
        through: Motion,
    ) -> Result<()> {
        let width = r.width * 4;
        let records = self
            .motion
            .each_ref()
            .map(|rows| rows.as_ref().map_or(&[][..], |rows| rows[index].as_slice()));
        let size = records
            .iter()
            .take(through as usize + 1)
            .map(|r| r.len())
            .sum::<usize>();
        let count_at = r.head.len() - 4;
        out.extend_from_slice(&r.head[..count_at]);
        out.extend_from_slice(&((size / width) as u32).to_le_bytes());
        out.reserve(size);
        if through == Motion::First {
            out.extend_from_slice(records[0]);
            return Ok(());
        }
        if through == Motion::Exact {
            let mut rows = records.map(|bytes| bytes.chunks_exact(width));
            if rows.iter().any(|rows| !rows.remainder().is_empty()) {
                return err("Invalid TAKM2 motion row length");
            }
            for &(lo, n) in &r.runs {
                for offset in 0..n {
                    let frame = u32::try_from(u64::from(lo) + u64::from(offset))
                        .map_err(|_| invalid("presence frame overflow"))?;
                    let class = Motion::class(frame, &self.manifest.info) as usize;
                    let row = rows[class]
                        .next()
                        .ok_or_else(|| {
                            TakError("TAKM2 motion rows differ from presence runs".into())
                        })?;
                    out.extend_from_slice(row);
                }
            }
            if rows.iter_mut().any(|rows| rows.next().is_some()) {
                return err("TAKM2 motion rows differ from presence runs");
            }
            return Ok(());
        }
        let mut rows = records.map(|bytes| bytes.chunks_exact(width).peekable());
        // Merge the sorted still and preview streams without walking the missing frames.
        while let Some(stage) = rows
            .iter_mut()
            .take(through as usize + 1)
            .enumerate()
            .filter_map(|(i, it)| it.peek().map(|row| (i, u32_le(row, 0))))
            .min_by_key(|&(_, frame)| frame)
            .map(|(i, _)| i)
        {
            out.extend_from_slice(rows[stage].next().expect("peeked channel row"));
        }
        Ok(())
    }

    pub fn analog_channels(
        &self,
        kind: AnalogKind,
        mut member: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Vec<u8>> {
        if self.compact.is_some() {
            return self.compact_analog_channels(kind, &mut member);
        }
        let mut plates = if kind != AnalogKind::Other {
            self.analog_rows(Role::Plates, &mut member)?
        } else {
            Vec::new()
        }
        .into_iter();
        let mut analog = if kind != AnalogKind::Plates {
            self.analog_rows(Role::Analog, &mut member)?
        } else {
            Vec::new()
        }
        .into_iter();
        let mut out = make_header(self.manifest.header, plates.len() + analog.len());
        for r in &self.manifest.records {
            let payload = match r.role {
                Role::Plates => plates.next(),
                Role::Analog => analog.next(),
                Role::Spatial => None,
            };
            if let Some(bytes) = payload {
                out.extend_from_slice(&r.head);
                out.extend_from_slice(&bytes);
            }
        }
        Ok(out)
    }

    fn compact_role_values(&self, role: Role, member: &mut MemberInput<'_>) -> Result<Vec<u32>> {
        let compact = self.compact.as_ref().ok_or_else(|| invalid("missing compact layout"))?;
        let role_name = match role {
            Role::Plates => "plates",
            Role::Analog => "analog",
            Role::Spatial => return err("spatial channel is not a device"),
        };
        let ids = compact.layout.role_indices(role_name);
        let specs: Vec<(usize, usize)> = ids.iter().map(|&index| compact.layout.specs[index]).collect();
        let index = if role == Role::Plates { 5 } else { 6 };
        let (packed, _) = self.catalog.part(index, self.limits, member)?;
        compact::decode_devices(role_name, &specs, &packed, crate::par::threads())
    }

    fn compact_analog_channels(
        &self,
        kind: AnalogKind,
        member: &mut MemberInput<'_>,
    ) -> Result<Vec<u8>> {
        let compact = self.compact.as_ref().ok_or_else(|| invalid("missing compact layout"))?;
        let plates = if kind != AnalogKind::Other {
            self.compact_role_values(Role::Plates, member)?
        } else {
            Vec::new()
        };
        let analog = if kind != AnalogKind::Plates {
            self.compact_role_values(Role::Analog, member)?
        } else {
            Vec::new()
        };
        let selected = self
            .manifest
            .records
            .iter()
            .filter(|r| match kind {
                AnalogKind::Plates => r.role == Role::Plates,
                AnalogKind::Other => r.role == Role::Analog,
                AnalogKind::All => matches!(r.role, Role::Plates | Role::Analog),
            })
            .count();
        let mut out = make_header(self.manifest.header, selected);
        let (mut plates_at, mut analog_at) = (0usize, 0usize);
        for (index, record) in self.manifest.records.iter().enumerate() {
            let values = match record.role {
                Role::Plates if kind != AnalogKind::Other => (&plates, &mut plates_at),
                Role::Analog if kind != AnalogKind::Plates => (&analog, &mut analog_at),
                _ => continue,
            };
            let (words, at) = values;
            let (width, rows) = compact.layout.specs[index];
            let n = width
                .checked_mul(rows)
                .ok_or_else(|| invalid("device size overflow"))?;
            let end = at
                .checked_add(n)
                .filter(|&end| end <= words.len())
                .ok_or_else(|| invalid("device words shorter than manifest"))?;
            out.extend_from_slice(&record.head);
            append_words(&mut out, &words[*at..end]);
            *at = end;
        }
        if plates_at != plates.len() || analog_at != analog.len() {
            return err("trailing device words");
        }
        Ok(out)
    }

    fn analog_rows(&self, role: Role, member: &mut MemberInput<'_>) -> Result<Vec<Vec<u8>>> {
        let records: Vec<_> = self
            .manifest
            .records
            .iter()
            .filter(|r| r.role == role)
            .collect();
        let frames: usize = records.iter().map(|r| r.count).sum();
        let words: usize = records.iter().map(|r| r.width * r.count).sum();
        let mut offset = 0;
        if role == Role::Plates {
            let (packed, size) = self.catalog.part(5, self.limits, member)?;
            if size != words * 4 {
                return err("TAKM2 forceplate length differs from manifest");
            }
            let data = expand_zstd(&packed, size)?;
            return Ok(records
                .iter()
                .map(|r| {
                    let out = xor_rows(&data, words, offset, r.width, r.count);
                    offset += r.width * r.count;
                    out
                })
                .collect());
        }
        let (packed, _) = self.catalog.part(6, self.limits, member)?;
        let parts = blobs(&packed, 2)?;
        let frame_words = decode_pco::<u32>(parts[0], frames)?;
        let values = decode_pco::<f32>(parts[1], words - frames)?;
        let mut frame_offset = 0;
        records
            .iter()
            .map(|r| {
                let end = offset + r.count * (r.width - 1);
                let frame_end = frame_offset + r.count;
                let out = pco_rows(
                    r.width,
                    r.count,
                    frame_words[frame_offset..frame_end].iter().copied(),
                    &values[offset..end],
                );
                offset = end;
                frame_offset = frame_end;
                out
            })
            .collect()
    }

    pub(crate) fn all_channels(&mut self, member: &mut MemberInput<'_>) -> Result<Vec<u8>> {
        if self.compact.is_some() {
            return self.compact_all_channels(member);
        }
        self.load_spatial(Motion::Exact, member)?;
        let mut plates = self.analog_rows(Role::Plates, member)?.into_iter();
        let mut analog = self.analog_rows(Role::Analog, member)?.into_iter();
        let mut out = Vec::with_capacity(self.manifest.channel_size);
        out.extend_from_slice(&self.manifest.header);
        let mut index = 0;
        for r in &self.manifest.records {
            match r.role {
                Role::Spatial => {
                    self.append_spatial(&mut out, r, index, Motion::Exact)?;
                    index += 1;
                }
                Role::Plates | Role::Analog => {
                    out.extend_from_slice(&r.head);
                    out.extend_from_slice(
                        &if r.role == Role::Plates {
                            plates.next()
                        } else {
                            analog.next()
                        }
                        .ok_or_else(|| invalid("missing analog channel"))?,
                    );
                }
            }
        }
        if out.len() != self.manifest.channel_size {
            return err("Rebuilt TAKM2 channel length mismatch");
        }
        Ok(out)
    }

    /// Rebuild the whole channel stream from direct row output and device rows.
    fn compact_all_channels(&mut self, member: &mut MemberInput<'_>) -> Result<Vec<u8>> {
        let spatial = self.compact_spatial(Motion::Exact, member)?;
        let plates = self.compact_role_values(Role::Plates, member)?;
        let analog = self.compact_role_values(Role::Analog, member)?;
        let compact = self.compact.as_ref().ok_or_else(|| invalid("missing compact layout"))?;
        let layout = &compact.layout;
        let (mut plates_at, mut analog_at) = (0usize, 0usize);
        let mut out = Vec::with_capacity(self.manifest.channel_size);
        out.extend_from_slice(&make_header(self.manifest.header, self.manifest.records.len()));
        let mut spatial_at = 10usize;
        for (index, record) in self.manifest.records.iter().enumerate() {
            match record.role {
                Role::Spatial => {
                    let head = layout.record_head(index);
                    let (width, rows) = layout.specs[index];
                    let bytes = rows
                        .checked_mul(width * 4)
                        .ok_or_else(|| invalid("spatial row count overflow"))?;
                    let end = spatial_at
                        .checked_add(head.len())
                        .and_then(|at| at.checked_add(bytes))
                        .filter(|&end| end <= spatial.len())
                        .ok_or_else(|| invalid("Rebuilt TAKM2 channel length mismatch"))?;
                    out.extend_from_slice(&spatial[spatial_at..end]);
                    spatial_at = end;
                }
                Role::Plates => {
                    let (width, rows) = layout.specs[index];
                    let n = width
                        .checked_mul(rows)
                        .ok_or_else(|| invalid("device size overflow"))?;
                    let end = plates_at
                        .checked_add(n)
                        .filter(|&end| end <= plates.len())
                        .ok_or_else(|| invalid("device words shorter than manifest"))?;
                    out.extend_from_slice(&record.head);
                    append_words(&mut out, &plates[plates_at..end]);
                    plates_at = end;
                }
                Role::Analog => {
                    let (width, rows) = layout.specs[index];
                    let n = width
                        .checked_mul(rows)
                        .ok_or_else(|| invalid("device size overflow"))?;
                    let end = analog_at
                        .checked_add(n)
                        .filter(|&end| end <= analog.len())
                        .ok_or_else(|| invalid("device words shorter than manifest"))?;
                    out.extend_from_slice(&record.head);
                    append_words(&mut out, &analog[analog_at..end]);
                    analog_at = end;
                }
            }
        }
        if spatial_at != spatial.len()
            || plates_at != plates.len()
            || analog_at != analog.len()
            || out.len() != self.manifest.channel_size
        {
            return err("Rebuilt TAKM2 channel length mismatch");
        }
        Ok(out)
    }
}

fn append_words(out: &mut Vec<u8>, words: &[u32]) {
    out.reserve(words.len() * 4);
    for &word in words {
        out.extend_from_slice(&word.to_le_bytes());
    }
}

fn make_header(mut header: [u8; 10], count: usize) -> Vec<u8> {
    header[6..].copy_from_slice(&(count as u32).to_le_bytes());
    header.to_vec()
}

fn pco_rows(
    width: usize,
    count: usize,
    frames: impl Iterator<Item = u32>,
    values: &[f32],
) -> Result<Vec<u8>> {
    let mut result = Vec::with_capacity(width * count * 4);
    for (i, frame) in frames.enumerate() {
        if i >= count {
            return err("Too many TAKM2 PCo sample frames");
        }
        result.extend_from_slice(&frame.to_le_bytes());
        for lane in 0..width - 1 {
            result.extend_from_slice(&values[lane * count + i].to_bits().to_le_bytes());
        }
    }
    if result.len() != width * count * 4 {
        return err("TAKM2 PCo sample count mismatch");
    }
    Ok(result)
}

fn xor_rows(data: &[u8], plane: usize, offset: usize, width: usize, count: usize) -> Vec<u8> {
    let mut result = vec![0; width * count * 4];
    for lane in 0..width {
        let mut last = [0; 4];
        for i in 0..count {
            let word = offset + lane * count + i;
            for byte in 0..4 {
                last[byte] ^= data[byte * plane + word];
            }
            let out = (i * width + lane) * 4;
            result[out..out + 4].copy_from_slice(&last);
        }
    }
    result
}

/// Detect the opaque profile from a packed-member catalog.
pub fn is_opaque(catalog: &[u8]) -> Result<bool> {
    Ok(Catalog::parse(catalog)?.profile == Profile::OpaqueV1)
}

#[derive(Clone, Copy)]
pub(super) struct Extent {
    pub(super) header: u64,
    pub(super) size: u64,
    pub(super) next: u64,
}

impl Extent {
    fn data(self) -> u64 {
        self.header + BLOCK as u64
    }
    fn end(self) -> u64 {
        self.data() + self.size
    }
}

pub(super) fn tar_header(block: &[u8; BLOCK], offset: u64, len: u64) -> Result<(String, Extent)> {
    let header = tar::Header::from_byte_slice(block);
    if header.as_ustar().is_none()
        || !header.entry_type().is_file()
        || block[345..500].iter().any(|&b| b != 0)
        || block[124] & 0x80 != 0
    {
        return err("TAKM2 expected an ordinary USTAR member");
    }
    let checksum: u32 = block
        .iter()
        .enumerate()
        .map(|(i, &b)| {
            if (148..156).contains(&i) {
                32
            } else {
                u32::from(b)
            }
        })
        .sum();
    if header.cksum()? != checksum {
        return err("TAKM2 USTAR header checksum mismatch");
    }
    let name = header.path_bytes();
    let name = std::str::from_utf8(&name).map_err(invalid)?.to_owned();
    let size = header.entry_size()?;
    let data = offset
        .checked_add(BLOCK as u64)
        .ok_or_else(|| invalid("USTAR offset overflow"))?;
    let padded = size
        .checked_add(BLOCK as u64 - 1)
        .ok_or_else(|| invalid("USTAR size overflow"))?
        / BLOCK as u64
        * BLOCK as u64;
    let next = data
        .checked_add(padded)
        .filter(|&end| end <= len)
        .ok_or_else(|| invalid("truncated USTAR member"))?;
    Ok((
        name,
        Extent {
            header: offset,
            size,
            next,
        },
    ))
}

fn cached_range(front: &[u8], start: u64, size: usize) -> Option<&[u8]> {
    let start = usize::try_from(start).ok()?;
    front.get(start..start.checked_add(size)?)
}

fn header_block(pos: u64, front: &[u8], read: &mut ReadAt<'_>) -> Result<[u8; BLOCK]> {
    if let Some(bytes) = cached_range(front, pos, BLOCK) {
        return Ok(bytes.try_into().expect("whole USTAR block"));
    }
    let mut block = [0u8; BLOCK];
    read(&mut block, pos)?;
    Ok(block)
}

fn named_header(name: &str, pos: u64, len: u64, front: &[u8], read: &mut ReadAt<'_>) -> Result<Extent> {
    let block = header_block(pos, front, read)?;
    let (actual, extent) = tar_header(&block, pos, len)?;
    if actual != name {
        return err(format!("Unexpected TAKM2 member {actual}, expected {name}"));
    }
    Ok(extent)
}

type ReadAt<'a> = dyn FnMut(&mut [u8], u64) -> Result<()> + 'a;

fn read_slice(start: u64, size: u64, limit: usize, front: &[u8], read: &mut ReadAt<'_>) -> Result<Vec<u8>> {
    let size = usize::try_from(size).map_err(invalid)?;
    if size > limit {
        return err("TAKM2 read exceeds byte limit");
    }
    if let Some(bytes) = cached_range(front, start, size) {
        return Ok(bytes.to_vec());
    }
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size).map_err(invalid)?;
    bytes.resize(size, 0);
    read(&mut bytes, start)?;
    Ok(bytes)
}

struct Directory {
    front: Vec<u8>,
    catalog_extent: Extent,
    catalog: Vec<u8>,
    parts: [Option<Extent>; 9],
    bundle: Option<Extent>,
    seal: Extent,
    first_points: Option<super::FirstPoints>,
}

impl Directory {
    fn read(len: u64, read: &mut ReadAt<'_>) -> Result<Self> {
        let front_len = usize::try_from(len.min(FRONT as u64)).map_err(invalid)?;
        let mut front = Vec::new();
        if front_len > 0 {
            front.try_reserve_exact(front_len).map_err(invalid)?;
            front.resize(front_len, 0);
            read(&mut front, 0)?;
        }
        let catalog_extent = named_header(CATALOG, 0, len, &front, read)?;
        let catalog = read_slice(
            catalog_extent.data(),
            catalog_extent.size,
            CATALOG_LIMIT,
            &front,
            read,
        )?;
        let parsed = Catalog::parse(&catalog)?;
        let first_points = parsed.first_points().and_then(|(origin, bytes)| {
            super::FirstPointsOrigin::from_byte(origin)
                .map(|origin| super::FirstPoints { origin, bytes })
        });
        let (parts, bundle, pos) = if parsed.is_compact() {
            let bundle = named_header("compact.bin", catalog_extent.next, len, &front, read)?;
            if bundle.size > LIMIT as u64 || bundle.next > LIMIT as u64 {
                return err("TAKM2 archive exceeds fixed-body byte limit");
            }
            let mut parts = [None; 9];
            let mut at = bundle.data();
            for (i, info) in parsed.parts().into_iter().enumerate() {
                let info = info.ok_or_else(|| invalid("missing packed member"))?;
                let packed = info.packed.ok_or_else(|| invalid("missing packed size"))? as u64;
                if packed > LIMIT as u64 {
                    return err("TAKM2 archive exceeds fixed-body byte limit");
                }
                let end = at
                    .checked_add(packed)
                    .filter(|&end| end <= bundle.end())
                    .ok_or_else(|| invalid("compact bundle length mismatch"))?;
                let header = at
                    .checked_sub(BLOCK as u64)
                    .ok_or_else(|| invalid("USTAR offset overflow"))?;
                parts[i] = Some(Extent { header, size: packed, next: end });
                at = end;
            }
            if at != bundle.end() {
                return err("TAKM2 compact bundle length mismatch");
            }
            (parts, Some(bundle), bundle.next)
        } else {
            let mut pos = catalog_extent.next;
            let mut parts = [None; 9];
            for (i, info) in parsed.parts().into_iter().enumerate() {
                if let Some(info) = info {
                    let entry = named_header(info.name, pos, len, &front, read)?;
                    if entry.size > LIMIT as u64 || info.expanded > LIMIT || entry.next > LIMIT as u64 {
                        return err("TAKM2 archive exceeds fixed-body byte limit");
                    }
                    pos = entry.next;
                    parts[i] = Some(entry);
                }
            }
            (parts, None, pos)
        };
        let seal = named_header(SEAL, pos, len, &front, read)?;
        if seal.size != SEAL_LEN {
            return err("Invalid TAKM2 seal size");
        }
        // The measured catalog may label the base Comment header with a decimal offset.
        let comment_ok = match parsed.tar_comment_header() {
            Some(offset) if parsed.is_compact() => offset == format!("{:012}", seal.next),
            Some(offset) => offset.parse::<u64>().ok() == Some(seal.next),
            None => !parsed.is_compact(),
        };
        if !comment_ok {
            return err("TAKM2 catalog Comment offset disagrees with USTAR headers");
        }
        Ok(Self {
            front,
            catalog_extent,
            catalog,
            parts,
            bundle,
            seal,
            first_points,
        })
    }

    fn extent(&self, name: &str) -> Result<Extent> {
        let index = if name == "motion.c3d" {
            0
        } else if let Some(i) = PARTS.iter().position(|p| p.1 == name) {
            i
        } else if let Some(i) = compact::KEYS.iter().position(|key| *key == name) {
            i
        } else {
            return Err(invalid("unknown packed member"));
        };
        self.parts[index].ok_or_else(|| invalid("missing packed member"))
    }

    fn member(&self, name: &str, limit: usize, read: &mut ReadAt<'_>) -> Result<Vec<u8>> {
        let entry = self.extent(name)?;
        read_slice(entry.data(), entry.size, limit, &self.front, read)
    }
}

/// Packed compact parts kept for a later marker save.
pub(crate) struct CompactSourceParts {
    pub(crate) first_points: Vec<u8>,
    pub(crate) first_points_valid: bool,
    pub(crate) origin: Option<super::FirstPointsOrigin>,
    pub(crate) plates: Vec<u8>,
    pub(crate) analog: Vec<u8>,
}

/// Packed compact slices a logical rewrite reuses, with their catalog tags.
pub(crate) struct PackedCompactReuse {
    pub(crate) presence: Vec<u8>,
    pub(crate) first: Vec<u8>,
    pub(crate) preview_tag: String,
    pub(crate) preview: Vec<u8>,
    pub(crate) exact_tag: String,
    pub(crate) exact: Vec<u8>,
    pub(crate) plates: Vec<u8>,
    pub(crate) analog: Vec<u8>,
    pub(crate) first_points: Vec<u8>,
    pub(crate) origin: super::FirstPointsOrigin,
}

/// A seekable layout-2 archive. Opening scans only the catalog and fixed member headers.
pub struct Archive<'a> {
    file: &'a File,
    len: u64,
    directory: Directory,
    verified: Option<Vec<u8>>,
}

impl<'a> Archive<'a> {
    pub fn open(file: &'a File, file_len: u64) -> Result<Self> {
        let directory = Directory::read(file_len, &mut |buf, at| read_exact_at(file, buf, at))?;
        Ok(Self {
            file,
            len: file_len,
            directory,
            verified: None,
        })
    }

    pub(crate) fn motion_info(&self) -> Result<Option<(super::Source, Option<i64>)>> {
        let c = Catalog::parse(self.catalog_bytes())?;
        Ok(if c.profile == Profile::C3d { c.source().cloned().map(|s| (s, c.progress())) } else { None })
    }

    pub(crate) fn motion(&self) -> Result<Vec<u8>> {
        let c = Catalog::parse(self.catalog_bytes())?;
        if c.profile != Profile::C3d { return err("C3D를 담은 TAKM이 아니에요."); }
        self.verify_seal()?;
        let (data, size) = c.part(0, Limits::default(), &mut |name| self.member(name))?;
        if data.len() != size { return err("저장한 C3D 크기가 달라요."); }
        Ok(data)
    }

    pub fn catalog_bytes(&self) -> &[u8] {
        &self.directory.catalog
    }
    pub fn member(&self, name: &str) -> Result<Vec<u8>> {
        if let Some(bytes) = &self.verified {
            let entry = self.directory.extent(name)?;
            let size = usize::try_from(entry.size).map_err(invalid)?;
            if size > LIMIT {
                return err("TAKM2 read exceeds byte limit");
            }
            let start = usize::try_from(entry.data()).map_err(invalid)?;
            let end = start.checked_add(size).ok_or_else(|| invalid("member outside seal"))?;
            return bytes
                .get(start..end)
                .map(<[u8]>::to_vec)
                .ok_or_else(|| invalid("member outside seal"));
        }
        self.directory.member(name, LIMIT, &mut |buf, at| read_exact_at(self.file, buf, at))
    }

    /// A local marker save leaves the two device members intact. Verify their
    /// packed digests as on a normal read. The new archive still gets decoded.
    pub(crate) fn device_parts(&self, expected: [u8; 32]) -> Result<Option<super::v2_write::DeviceParts>> {
        if self.fixed_identity()?.1 != expected { return err("TAKM2 immutable SHA-256 mismatch"); }
        let catalog = Catalog::parse(self.catalog_bytes())?;
        if matches!(catalog.profile, Profile::OpaqueV1 | Profile::HybridCompactFpV1) { return Ok(None); }
        let part = |index| catalog.part(index, Limits::default(), &mut |name| self.member(name));
        let (plates, expanded) = part(5)?;
        let (analog, _) = part(6)?;
        Ok(Some(super::v2_write::DeviceParts { plates, expanded, analog }))
    }

    pub fn decoder(&self) -> Result<Decoder> {
        Decoder::read(self.catalog_bytes(), Limits::default(), |name| {
            self.member(name)
        })
    }

    pub(crate) fn analog_decoder(&self) -> Result<Decoder> {
        Decoder::read_manifest(self.catalog_bytes(), Limits::default(), &mut |name| {
            self.member(name)
        })
    }

    pub fn fixed_len(&self) -> u64 {
        self.directory.seal.header
    }

    /// Physical immutable prefix length and stored seal (without hashing the prefix).
    pub fn fixed_identity(&self) -> Result<(u64, [u8; 32])> {
        let mut seal = [0; 32];
        read_exact_at(self.file, &mut seal, self.directory.seal.data())?;
        Ok((self.fixed_len(), seal))
    }

    /// First-points facts from the catalog without reading the member.
    pub(crate) fn first_points_facts(&self) -> Result<Option<super::FirstPoints>> {
        Ok(self.directory.first_points)
    }

    /// Fully verify a compact archive and decode its first-points state.
    pub(crate) fn compact_first_points(
        &self,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Option<(compact::State, super::FirstPointsOrigin)>> {
        let catalog = Catalog::parse(self.catalog_bytes())?;
        if !catalog.is_compact() {
            return Ok(None);
        }
        let compact = catalog
            .compact
            .as_ref()
            .ok_or_else(|| invalid("missing compact catalog"))?;
        let cancelled = || err("first points read cancelled");
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return cancelled();
        }
        self.verify_seal()?;
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return cancelled();
        }
        let recovery = catalog.expanded(7, Limits::default(), &mut |name| self.member(name))?;
        let mut decoder = self.decoder()?;
        let channels = decoder.all_channels(&mut |name| self.member(name))?;
        rebuild(&decoder.manifest, &channels, &recovery)?;
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return cancelled();
        }
        let present = decoder.compact_present_bytes(&channels)?;
        let (data, _) = catalog.part(8, Limits::default(), &mut |name| self.member(name))?;
        let origin_byte = data
            .get(10)
            .copied()
            .ok_or_else(|| invalid("short first-points header"))?;
        let origin = super::FirstPointsOrigin::from_byte(origin_byte)
            .ok_or_else(|| invalid("unknown first-points origin"))?;
        if origin_byte != compact.first_points_origin || origin_byte != compact.origin {
            return err("compact catalog origin mismatch");
        }
        let first = compact::decode_first(&data, &present)?;
        if cancel.load(std::sync::atomic::Ordering::Acquire) {
            return cancelled();
        }
        Ok(Some((first, origin)))
    }

    /// Strictly read and verify the packed first-points member and its origin.
    pub(crate) fn compact_first_points_packed(
        &self,
    ) -> Result<Option<(Vec<u8>, super::FirstPointsOrigin)>> {
        let catalog = Catalog::parse(self.catalog_bytes())?;
        if !catalog.is_compact() {
            return Ok(None);
        }
        let compact = catalog
            .compact
            .as_ref()
            .ok_or_else(|| invalid("missing compact catalog"))?;
        let (data, _) = catalog.part(8, Limits::default(), &mut |name| self.member(name))?;
        let origin_byte = data
            .get(10)
            .copied()
            .ok_or_else(|| invalid("short first-points header"))?;
        let origin = super::FirstPointsOrigin::from_byte(origin_byte)
            .ok_or_else(|| invalid("unknown first-points origin"))?;
        if origin_byte != compact.first_points_origin || origin_byte != compact.origin {
            return err("compact catalog origin mismatch");
        }
        Ok(Some((data, origin)))
    }

    /// Packed device slices and first-points member for a marker save. A damaged
    /// first-points member is reported through the flag so the save can refuse
    /// with a plain reason instead of a conflict.
    pub(crate) fn compact_source_parts(&self) -> Result<Option<CompactSourceParts>> {
        let catalog = Catalog::parse(self.catalog_bytes())?;
        if !catalog.is_compact() {
            return Ok(None);
        }
        let compact = catalog
            .compact
            .as_ref()
            .ok_or_else(|| invalid("missing compact catalog"))?;
        let part = |index| catalog.part(index, Limits::default(), &mut |name| self.member(name));
        let (plates, _) = part(5)?;
        let (analog, _) = part(6)?;
        let first_points = self.member(compact::KEYS[8])?;
        let digest_ok =
            format!("{:x}", Sha256::digest(&first_points)) == compact.parts.first_points.3;
        let origin_byte = first_points.get(10).copied();
        let origin = origin_byte.and_then(super::FirstPointsOrigin::from_byte);
        let origin_ok = origin_byte == Some(compact.origin)
            && origin_byte == Some(compact.first_points_origin);
        Ok(Some(CompactSourceParts {
            first_points,
            first_points_valid: digest_ok && origin_ok && origin.is_some(),
            origin,
            plates,
            analog,
        }))
    }

    /// Read the packed compact slices reused by a logical rewrite, checking their digests.
    pub(crate) fn compact_reuse_parts(&self) -> Result<Option<PackedCompactReuse>> {
        let catalog = Catalog::parse(self.catalog_bytes())?;
        if !catalog.is_compact() {
            return Ok(None);
        }
        let compact = catalog
            .compact
            .as_ref()
            .ok_or_else(|| invalid("missing compact catalog"))?;
        let mut parts = Vec::with_capacity(7);
        for index in [1usize, 2, 3, 4, 5, 6, 8] {
            let (data, _) = catalog.part(index, Limits::default(), &mut |name| self.member(name))?;
            parts.push(data);
        }
        let origin_byte = parts[6]
            .get(10)
            .copied()
            .ok_or_else(|| invalid("short first-points header"))?;
        let origin = super::FirstPointsOrigin::from_byte(origin_byte)
            .ok_or_else(|| invalid("unknown first-points origin"))?;
        if origin_byte != compact.origin || origin_byte != compact.first_points_origin {
            return err("compact catalog origin mismatch");
        }
        let mut parts = parts.into_iter();
        let mut next = || parts.next().ok_or_else(|| invalid("missing compact part"));
        Ok(Some(PackedCompactReuse {
            presence: next()?,
            first: next()?,
            preview_tag: compact.parts.preview.0.clone(),
            preview: next()?,
            exact_tag: compact.parts.exact.0.clone(),
            exact: next()?,
            plates: next()?,
            analog: next()?,
            first_points: next()?,
            origin,
        }))
    }

    /// Validate the immutable USTAR prefix. Logical recovery separately validates the v1 seal.
    pub fn verify_seal(&self) -> Result<(u64, [u8; 32])> {
        self.verify_fixed_body(None, None)
    }

    /// Full save consumes every packed member immediately after checking the seal.
    pub(crate) fn verify_for_save(&mut self) -> Result<(u64, [u8; 32])> {
        let mut cache = Vec::new();
        let len = self.fixed_len();
        if len > 128 << 20 || cache.try_reserve_exact(len as usize).is_err() {
            return self.verify_seal();
        }
        let identity = self.verify_fixed_body(None, Some(&mut cache))?;
        self.verified = Some(cache);
        Ok(identity)
    }

    /// Check the seal and cataloged packed bytes before writing any Comment suffix.
    pub(crate) fn verify_append_body(&self) -> Result<()> {
        let catalog = Catalog::parse(self.catalog_bytes())?;
        self.verify_fixed_body(Some(&catalog), None).map(|_| ())
    }

    fn verify_fixed_body(&self, catalog: Option<&Catalog>, mut cache: Option<&mut Vec<u8>>) -> Result<(u64, [u8; 32])> {
        let (len, seal) = self.fixed_identity()?;
        let mut buf = vec![0; IO_CHUNK];
        let mut outer = Sha256::new();
        let mut pos = 0;
        let mut hash_through = |end, mut packed: Option<&mut Sha256>| {
            read_file_chunks(self.file, pos, end, &mut buf, |bytes| {
                outer.update(bytes);
                if let Some(cache) = &mut cache { cache.extend_from_slice(bytes); }
                if let Some(digest) = &mut packed {
                    digest.update(bytes);
                }
            })?;
            pos = end;
            Ok::<_, TakError>(())
        };
        let mut mismatch = None;
        if let Some(catalog) = catalog {
            for (descriptor, extent) in catalog.parts().into_iter().zip(self.directory.parts) {
                if let (Some(info), Some(extent)) = (descriptor, extent) {
                    hash_through(extent.data(), None)?;
                    let mut packed = Sha256::new();
                    hash_through(extent.end(), Some(&mut packed))?;
                    if format!("{:x}", packed.finalize()) != info.digest && mismatch.is_none() {
                        mismatch = Some(info.name.to_owned());
                    }
                }
            }
        }
        hash_through(len, None)?;
        if outer.finalize().as_slice() != seal {
            return err("TAKM2 immutable SHA-256 mismatch");
        }
        let extents = std::iter::once(self.directory.catalog_extent)
            .chain(self.directory.bundle)
            .chain(self.directory.parts.into_iter().flatten())
            .chain(std::iter::once(self.directory.seal));
        let zeros = [0; BLOCK];
        let mut padding = [0; BLOCK];
        for extent in extents {
            let n = (extent.next - extent.end()) as usize;
            if n == 0 {
                continue;
            }
            read_exact_at(self.file, &mut padding[..n], extent.end())?;
            if padding[..n] != zeros[..n] {
                return err("Invalid TAKM2 USTAR padding");
            }
        }
        if let Some(name) = mismatch {
            return err(format!("TAKM2 packed SHA-256 mismatch ({name})"));
        }
        #[cfg(test)]
        crate::edit::save::tests::after_outer_hash();
        Ok((len, seal))
    }

    /// Read the full Comment range in one positional read, then replay complete members.
    pub fn journal(&self) -> Result<Journal> {
        self.read_journal(|_| {})
    }

    pub(crate) fn read_journal(&self, inspect: impl FnOnce(&[u8])) -> Result<Journal> {
        self.read_journal_raw(inspect).map(|(journal, _)| journal)
    }

    pub(crate) fn read_journal_raw(&self, inspect: impl FnOnce(&[u8])) -> Result<(Journal, Vec<u8>)> {
        let start = self.directory.seal.next;
        let data = read_slice(start, self.len - start, JOURNAL_LIMIT, &[], &mut |buf, at| {
            read_exact_at(self.file, buf, at)
        })?;
        inspect(&data);
        let expected_base = Catalog::parse(self.catalog_bytes())?.tar_comment_size();
        Ok((parse_journal(&data, start, expected_base)?, data))
    }

    /// Journal text of the members appended since the archive had `size` bytes. None unless it ended there.
    pub(super) fn added_since(&self, size: u64) -> Result<Option<Vec<u8>>> {
        let journal = self.journal()?;
        if journal.cut { return Ok(None); }
        let end = 2 * BLOCK as u64;
        let Some(from) = size.checked_sub(end).filter(|&at| at > self.directory.seal.next) else { return Ok(None) };
        let data = read_slice(from, self.len - from, JOURNAL_LIMIT, &[], &mut |buf, at| read_exact_at(self.file, buf, at))?;
        let (mut bytes, mut pos) = (Vec::new(), 0);
        while let Ok((_, entry)) = event_at(&data, pos) {
            bytes.extend_from_slice(&data[entry.data() as usize..entry.end() as usize]);
            pos = entry.next as usize;
        }
        Ok((data.len() - pos == 2 * BLOCK && data[pos..].iter().all(|&b| b == 0)).then_some(bytes))
    }

    /// The same packed members with another journal, of which the bytes before `from` are as here.
    /// The seal covers the size of the base Comments. It stays when only later members change.
    pub(crate) fn write_with_journal(&self, out: &mut impl Write, tail: &[u8], from: usize) -> Result<()> {
        let start = self.directory.seal.next;
        let base = named_header(BASE, start, self.len, &[], &mut |buf, at| read_exact_at(self.file, buf, at))?;
        if from as u64 >= base.size {
            let mut buf = vec![0; IO_CHUNK];
            let mut wrote = Ok(());
            read_file_chunks(self.file, 0, base.next, &mut buf, |bytes| {
                if wrote.is_ok() { wrote = out.write_all(bytes); }
            })?;
            wrote?;
            return super::v2_write::append_member(out, 1, &tail[base.size as usize..]);
        }
        if Catalog::parse(self.catalog_bytes())?.is_compact() {
            return self.write_compact_with_journal(out, tail);
        }
        let mut catalog: Value = serde_json::from_slice(self.catalog_bytes()).map_err(invalid)?;
        let parts = Catalog::parse(self.catalog_bytes())?.parts().into_iter().flatten()
            .map(|part| Ok((part.name.to_owned(), self.member(part.name)?))).collect::<Result<Vec<_>>>()?;
        super::v2_write::with_journal(out, &mut catalog, tail, &parts)
    }

    /// Reseal a compact archive with a new base Comment journal. The bundle bytes stay as they are.
    fn write_compact_with_journal(&self, out: &mut impl Write, tail: &[u8]) -> Result<()> {
        super::v2_write::check_append_size(0, tail.len())?;
        let bundle_start = self.directory.catalog_extent.next;
        let bundle_end = self.directory.seal.header;
        let bundle_len = usize::try_from(
            bundle_end
                .checked_sub(bundle_start)
                .ok_or_else(|| invalid("compact bundle before catalog"))?,
        )
        .map_err(invalid)?;
        let mut bundle = vec![0u8; bundle_len];
        read_exact_at(self.file, &mut bundle, bundle_start)?;
        let mut value: Value = serde_json::from_slice(self.catalog_bytes()).map_err(invalid)?;
        value["tar_comment_size"] = json!(tail.len());
        value["tar_comment_header"] = json!("000000000000");
        let placeholder = serde_json::to_vec(&value).map_err(|e| TakError(e.to_string()))?;
        let fixed = super::v2_write::span(placeholder.len())
            .checked_add(bundle_len)
            .filter(|&size| size <= LIMIT)
            .ok_or_else(|| invalid("oversize compact profile"))?;
        value["tar_comment_header"] = json!(format!("{:012}", fixed + 1024));
        let catalog = serde_json::to_vec(&value).map_err(|e| TakError(e.to_string()))?;
        if catalog.len() != placeholder.len() {
            return err("unstable compact header");
        }
        let mut prefix = Vec::new();
        super::v2_write::member(&mut prefix, "takm.json", &catalog)?;
        prefix.extend_from_slice(&bundle);
        if prefix.len() != fixed {
            return err("unstable compact header");
        }
        let seal = Sha256::digest(&prefix);
        super::v2_write::member(&mut prefix, "seal.sha256", &seal)?;
        out.write_all(&prefix)?;
        super::v2_write::member(out, BASE, tail)?;
        super::v2_write::append_member(out, 0, &[])
    }

    /// Whether both archives hold the same packed members and the same facts about the take.
    /// verify_append_body has checked the members against these digests.
    pub(crate) fn same_body(&self, other: &Self) -> bool {
        let facts = |raw| serde_json::from_slice::<Value>(raw).ok().and_then(|mut v| {
            v.as_object_mut()?.retain(|key, _| !matches!(key.as_str(), "tar_comment_header" | "tar_comment_size"));
            Some(v)
        });
        let own = facts(self.catalog_bytes());
        own.is_some() && own == facts(other.catalog_bytes())
    }

    /// Restore the logical layout-1 header, streams, table and seal.
    pub fn restore(&self) -> Result<Vec<u8>> {
        self.verify_seal()?;
        self.restore_logical()
    }

    pub(crate) fn restore_logical(&self) -> Result<Vec<u8>> {
        let catalog = Catalog::parse(self.catalog_bytes())?;
        if catalog.profile == Profile::OpaqueV1 {
            return restore_opaque(self.catalog_bytes(), Limits::default(), |name| {
                self.member(name)
            });
        }
        let recovery = catalog.expanded(7, Limits::default(), &mut |name| self.member(name))?;
        let mut decoder = self.decoder()?;
        let channels = decoder.all_channels(&mut |name| self.member(name))?;
        rebuild(&decoder.manifest, &channels, &recovery)
    }

    /// See `tak::with_streams`.
    pub(crate) fn with_streams<R>(
        &self,
        use_streams: impl FnOnce(usize, &[u8], &[u8], &[u8]) -> Result<R>,
    ) -> Result<R> {
        if is_opaque(self.catalog_bytes())? {
            return with_legacy_streams(self.len, &self.restore()?, use_streams);
        }
        let mut decoder = self.decoder()?;
        let channels = decoder.all_channels(&mut |name| self.member(name))?;
        use_streams(self.len as usize, decoder.nodes(), &channels, decoder.metadata())
    }
}

impl Decoder {
    /// Decode a first-pose take after validating the selected compressed member.
    pub fn first_take(
        &mut self,
        path: &Path,
        file_len: usize,
        member: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Take> {
        let channels = self.first_channels(member)?;
        crate::tak::decode_markers_prepared(
            path,
            file_len,
            self.nodes(),
            &channels,
            false,
            self.marker_metadata(),
        )
    }

    /// Decode the stride-eight preview plus the original first pose.
    pub fn preview_take(
        &mut self,
        path: &Path,
        file_len: usize,
        member: impl FnMut(&str) -> Result<Vec<u8>>,
    ) -> Result<Take> {
        let channels = self.preview_channels(member)?;
        crate::tak::decode_markers_prepared(
            path,
            file_len,
            self.nodes(),
            &channels,
            false,
            self.marker_metadata(),
        )
    }
}

/// The logical legacy Comment CSV and the physical next append location.
pub struct Journal {
    pub bytes: Vec<u8>,
    pub append_offset: u64,
    pub next_ordinal: u64,
    pub cut: bool,
}

fn journal_entry(data: &[u8], at: usize) -> Result<(String, Extent)> {
    let header = data
        .get(at..at + BLOCK)
        .ok_or_else(|| invalid("short Comment header"))?;
    let (name, extent) = tar_header(
        header.try_into().expect("whole USTAR block"),
        at as u64,
        data.len() as u64,
    )?;
    if data[extent.end() as usize..extent.next as usize]
        .iter()
        .any(|&b| b != 0)
    {
        return err("Invalid TAKM2 Comment member padding");
    }
    Ok((name, extent))
}

fn event_name(name: &str) -> Option<(u64, &str)> {
    let (ordinal, digest) = name
        .strip_prefix("comments/")?
        .strip_suffix(".csv")?
        .split_once('-')?;
    if ordinal.len() != 16
        || !ordinal.bytes().all(|b| b.is_ascii_digit())
        || !lower_hex_digest(digest)
    {
        return None;
    }
    Some((ordinal.parse().ok()?, digest))
}

fn event_at(data: &[u8], at: usize) -> Result<(u64, Extent)> {
    let (name, entry) = journal_entry(data, at)?;
    let (ordinal, digest) =
        event_name(&name).ok_or_else(|| invalid("invalid Comment member name"))?;
    if sha256_hex(&data[entry.data() as usize..entry.end() as usize]) != digest {
        return err("TAKM2 Comment member SHA-256 mismatch");
    }
    Ok((ordinal, entry))
}

fn parse_journal(data: &[u8], start: u64, expected_base: Option<u64>) -> Result<Journal> {
    let (name, base) = journal_entry(data, 0)?;
    if name != BASE || expected_base.is_some_and(|size| size != base.size) {
        return err("Invalid TAKM2 base Comment member");
    }
    let mut bytes = data[base.data() as usize..base.end() as usize].to_vec();
    let mut pos = base.next as usize;
    let mut ordinal = 1u64;
    let cut = loop {
        let tail = &data[pos..];
        if tail.iter().all(|&b| b == 0) {
            break tail.len() < BLOCK * 2 || tail.len() % BLOCK != 0;
        }
        if let Ok((number, entry)) = event_at(data, pos) {
            if number != ordinal {
                return err("TAKM2 Comment member ordinal is out of sequence");
            }
            bytes.extend_from_slice(&data[entry.data() as usize..entry.end() as usize]);
            ordinal += 1;
            pos = entry.next as usize;
            continue;
        }
        // A valid later member establishes corruption before the final append.
        if (pos + BLOCK..data.len()).step_by(BLOCK).any(|offset| {
            data[offset..].starts_with(b"comments/") && event_at(data, offset).is_ok()
        }) {
            return err("TAKM2 Comment damage precedes a later committed member");
        }
        break true;
    };
    Ok(Journal {
        bytes,
        append_offset: start + pos as u64,
        next_ordinal: ordinal,
        cut,
    })
}

/// Restore an opaque-v1 payload supplied by the local archive or a relay.
pub fn restore_opaque(
    catalog: &[u8],
    limits: Limits,
    mut member: impl FnMut(&str) -> Result<Vec<u8>>,
) -> Result<Vec<u8>> {
    let catalog = Catalog::parse(catalog)?;
    if catalog.profile != Profile::OpaqueV1 {
        return err("Expected opaque-v1 TAKM2 profile");
    }
    let raw = catalog.expanded(7, limits, &mut member)?;
    legacy_index(&raw)?;
    Ok(raw)
}

pub(crate) fn legacy_index(raw: &[u8]) -> Result<Index> {
    Ok(legacy_table(raw)?.0)
}

pub(super) fn legacy_table(raw: &[u8]) -> Result<(Index, Value, usize)> {
    let (table, _, fixed) = parse_header(raw, raw.len() as u64)?;
    if fixed + SEAL_LEN != raw.len() as u64 {
        return err("Unexpected bytes after recovered TAKM1 seal");
    }
    if Sha256::digest(&raw[..fixed as usize]).as_slice() != &raw[fixed as usize..] {
        return err("Rebuilt TAKM1 SHA-256 mismatch");
    }
    let value: Value =
        serde_json::from_slice(&raw[table as usize..fixed as usize]).map_err(invalid)?;
    if raw[12..16]
        .iter()
        .chain(&raw[40..HEADER_LEN as usize])
        .any(|&b| b != 0)
        || value["format"] != "takm"
        || value["layout"] != LAYOUT
    {
        return err("Invalid rebuilt TAKM1 header or table version");
    }
    let index = decode_table(&value, table, fixed)?;
    super::validate_ledger(&index)?;
    validate_extents(&index)?;
    Ok((index, value, table as usize))
}

fn sorted_extents(index: &Index) -> Vec<usize> {
    let mut order: Vec<_> = (0..index.streams.len()).collect();
    order.sort_by_key(|&i| index.streams[i].offset);
    order
}

pub(super) fn validate_extents(index: &Index) -> Result<()> {
    let mut pos = HEADER_LEN;
    for i in sorted_extents(index) {
        let stream = &index.streams[i];
        if stream.offset < pos {
            return err("Overlapping recovered TAKM1 streams");
        }
        pos = stream.offset + stream.size;
    }
    Ok(())
}

fn rebuild(manifest: &Manifest, channels: &[u8], recovery: &[u8]) -> Result<Vec<u8>> {
    let opaque_count = manifest.info.streams - 3;
    let parts = blobs(
        recovery,
        4usize
            .checked_add(opaque_count)
            .ok_or_else(|| invalid("too many streams"))?,
    )?;
    let (header, table, seal) = (parts[0], parts[1], parts[2]);
    if header.len() != HEADER_LEN as usize || seal.len() != SEAL_LEN as usize {
        return err("Invalid recovered TAKM1 header or seal length");
    }
    let fixed = u64_le(header, 32);
    let end = fixed
        .checked_add(SEAL_LEN)
        .filter(|&end| end <= LIMIT as u64)
        .ok_or_else(|| invalid("recovered TAKM1 source exceeds byte limit"))?;
    let (table_at, table_size, _) = parse_header(header, end)?;
    if table_size != table.len() as u64 {
        return err("Recovered TAKM1 table length mismatch");
    }
    let value: Value = serde_json::from_slice(table).map_err(invalid)?;
    let index = decode_table(&value, table_at, fixed)?;
    if index.streams.len() != manifest.info.streams {
        return err("Recovered TAKM1 stream count mismatch");
    }
    validate_extents(&index)?;
    let mut streams = vec![None; index.streams.len()];
    for ((id, name), bytes) in manifest
        .info
        .stream_ids
        .into_iter()
        .zip(["Nodes.dat", "MetaData.dat", "Channels.dat"])
        .zip([
            manifest.nodes.as_slice(),
            manifest.metadata.as_slice(),
            channels,
        ])
    {
        if index.streams.iter().rposition(|s| s.name == name) != Some(id) {
            return err("TAKM2 stream ID differs from recovered TAKM1 table");
        }
        streams[id] = Some(bytes);
    }
    for (slot, bytes) in streams.iter_mut().filter(|s| s.is_none()).zip(&parts[4..]) {
        *slot = Some(bytes);
    }
    let gaps = blobs(parts[3], index.streams.len() + 1)?;
    let mut raw = Vec::new();
    raw.try_reserve_exact(end as usize).map_err(invalid)?;
    raw.extend_from_slice(header);
    for (ordinal, gap) in sorted_extents(&index).into_iter().zip(&gaps) {
        let stream = &index.streams[ordinal];
        let bytes = streams[ordinal].ok_or_else(|| invalid("missing recovered stream"))?;
        if (raw.len() as u64).checked_add(gap.len() as u64) != Some(stream.offset)
            || bytes.len() as u64 != stream.size
        {
            return err("Recovered TAKM1 stream length or gap mismatch");
        }
        raw.extend_from_slice(gap);
        raw.extend_from_slice(bytes);
    }
    let tail_gap = gaps[gaps.len() - 1];
    if (raw.len() as u64).checked_add(tail_gap.len() as u64) != Some(table_at) {
        return err("Recovered TAKM1 final gap mismatch");
    }
    raw.extend_from_slice(tail_gap);
    raw.extend_from_slice(table);
    raw.extend_from_slice(seal);
    legacy_index(&raw)?;
    Ok(raw)
}

fn with_legacy_streams<R>(
    len: u64,
    raw: &[u8],
    use_streams: impl FnOnce(usize, &[u8], &[u8], &[u8]) -> Result<R>,
) -> Result<R> {
    let index = legacy_index(raw)?;
    let get = |name: &str| -> Result<&[u8]> {
        let s = index
            .last(name)
            .ok_or_else(|| invalid("required marker streams missing"))?;
        Ok(&raw[s.offset as usize..(s.offset + s.size) as usize])
    };
    use_streams(len as usize, get("Nodes.dat")?, get("Channels.dat")?, get("MetaData.dat")?)
}

pub(crate) fn metadata_at(
    len: u64,
    limits: Limits,
    mut read: impl FnMut(&mut [u8], u64) -> Result<()>,
) -> Result<Vec<u8>> {
    let archive = Directory::read(len, &mut read)?;
    let catalog = Catalog::parse(&archive.catalog)?;
    if catalog.profile == Profile::C3d {
        return Ok(catalog.progress().map_or_else(Vec::new, |p|
            format!(r#"<properties><property name="Progress" value="{p}"/></properties>"#).into_bytes()));
    }
    let mut member = |name: &str| archive.member(name, limits.packed, &mut read);
    if catalog.profile == Profile::OpaqueV1 {
        let raw = restore_opaque(&archive.catalog, limits, member)?;
        let index = legacy_index(&raw)?;
        let s = index
            .last("MetaData.dat")
            .ok_or_else(|| invalid("missing metadata"))?;
        return Ok(raw[s.offset as usize..(s.offset + s.size) as usize].to_vec());
    }
    let raw = catalog.expanded(0, limits, &mut member)?;
    Ok(blobs(&raw, 5)?[2].to_vec())
}

pub(crate) fn has_magic(magic: &[u8]) -> bool {
    magic.starts_with(b"takm.jso")
}

pub(crate) fn is_archive(file: &File, len: u64) -> Result<bool> {
    if len < 8 {
        return Ok(false);
    }
    let mut magic = [0; 8];
    read_exact_at(file, &mut magic, 0)?;
    Ok(has_magic(&magic))
}

/// Whether catalog bytes name the compact profile.
pub(crate) fn is_compact_catalog(catalog: &[u8]) -> bool {
    #[derive(Deserialize)]
    struct Peek {
        #[serde(default)]
        profile: Option<String>,
    }
    serde_json::from_slice::<Peek>(catalog)
        .ok()
        .and_then(|peek| peek.profile)
        .is_some_and(|profile| profile == compact::PROFILE)
}

/// Test-only conversion of a hybrid archive into the compact profile.
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn compact_from_hybrid(
    bytes: &[u8],
    origin: super::FirstPointsOrigin,
) -> Result<Vec<u8>> {
    let len = bytes.len() as u64;
    let mut read = |buf: &mut [u8], at: u64| -> Result<()> {
        let start = usize::try_from(at).map_err(invalid)?;
        let end = start
            .checked_add(buf.len())
            .ok_or_else(|| invalid("read overflow"))?;
        let slice = bytes
            .get(start..end)
            .ok_or_else(|| invalid("read outside bytes"))?;
        buf.copy_from_slice(slice);
        Ok(())
    };
    let dir = Directory::read(len, &mut read)?;
    let catalog = Catalog::parse(&dir.catalog)?;
    if catalog.profile != Profile::Hybrid {
        return err("compact conversion requires a hybrid archive");
    }
    let member = |name: &str| -> Result<Vec<u8>> {
        let entry = dir.extent(name)?;
        let start = usize::try_from(entry.data()).map_err(invalid)?;
        let end = usize::try_from(entry.end()).map_err(invalid)?;
        bytes
            .get(start..end)
            .map(<[u8]>::to_vec)
            .ok_or_else(|| invalid("member outside bytes"))
    };
    let manifest = catalog.expanded(0, Limits::default(), &mut |name| member(name))?;
    let presence = catalog.expanded(1, Limits::default(), &mut |name| member(name))?;
    let recovery = catalog.expanded(7, Limits::default(), &mut |name| member(name))?;
    let mut decoder = Decoder::read(&dir.catalog, Limits::default(), |name| member(name))?;
    let channel_bytes = decoder.all_channels(&mut |name| member(name))?;
    let layout = compact::Layout::parse(&manifest, &presence)?;
    let mut at = 10usize;
    let mut channels = Vec::with_capacity(decoder.manifest.records.len());
    for record in &decoder.manifest.records {
        at = at
            .checked_add(record.head.len())
            .ok_or_else(|| invalid("channel offset overflow"))?;
        let n = record
            .width
            .checked_mul(record.count)
            .ok_or_else(|| invalid("channel size overflow"))?;
        let end = at
            .checked_add(n.checked_mul(4).ok_or_else(|| invalid("channel size overflow"))?)
            .ok_or_else(|| invalid("channel size overflow"))?;
        let raw = channel_bytes
            .get(at..end)
            .ok_or_else(|| invalid("channel bytes shorter than records"))?;
        let words = raw
            .chunks_exact(4)
            .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        channels.push(words);
        at = end;
    }
    if at != channel_bytes.len() {
        return err("channel bytes length differs from records");
    }
    let present = layout.present(&channels)?;
    let first = present.clone();
    let origin = if layout.storage_only() {
        compact::Origin::Imported
    } else {
        match origin {
            super::FirstPointsOrigin::Recorded => compact::Origin::Recorded,
            super::FirstPointsOrigin::Imported => compact::Origin::Imported,
        }
    };
    let tail_start = usize::try_from(dir.seal.next).map_err(invalid)?;
    let tail = bytes
        .get(tail_start..)
        .ok_or_else(|| invalid("tail outside bytes"))?
        .to_vec();
    let doc = compact::Document {
        manifest,
        presence,
        recovery,
        channels,
        tail,
        first,
        origin,
    };
    compact::encode(&doc)
}

/// Test-only take with two markers (gaps), a six-channel plate, a two-channel EMG and Progress.
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn compact_pair_take(frames: u32) -> Vec<u8> {
    use crate::biomech::cop::{COMPONENTS, KNOWN_POLARITY};
    let utf16 = |s: &str| s.encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>();
    let text = |buf: &mut Vec<u8>, value: &str| {
        buf.extend((value.encode_utf16().count() as u16).to_le_bytes());
        buf.extend(utf16(value));
    };
    let mut nodes = crate::sample_tak::marker_node("Unlabeled 5", 66);
    nodes.extend(crate::sample_tak::marker_node("Unlabeled 6", 67));
    let props = [
        ("NodeName", KNOWN_POLARITY[0]),
        ("DeviceNode_DeviceType", "2"),
        ("DeviceNode_Order", "1"),
        ("DeviceNode_ChannelCount", "6"),
        ("DeviceNode_Rate", "100"),
        ("DeviceNode_Multiple", "1"),
        ("DeviceNode_UseWorldOrigin", "true"),
        ("DeviceNode_ElectricalOriginOffset", "0,0,0"),
    ];
    let mut rows: Vec<_> = props
        .into_iter()
        .map(|(name, value)| serde_json::json!({"name": name, "value": value}))
        .collect();
    for (k, (dx, z)) in [(-0.2, 0.3), (-0.2, -0.3), (0.2, -0.3), (0.2, 0.3)]
        .into_iter()
        .enumerate()
    {
        rows.push(serde_json::json!({"name": format!("DeviceNode_Corner {k}"), "value": format!(" {},0,{z}", -0.4 + dx)}));
    }
    nodes.extend(b"\x0a\x00ForcePlate");
    text(&mut nodes, &format!("{{\n    \"properties\": {}}}", serde_json::to_string(&rows).unwrap()));
    nodes.extend(crate::tak::nodes::MARKER_PREFIX);
    nodes.extend([10u8; 16]);
    nodes.push(5);
    nodes.extend(1u32.to_le_bytes());
    nodes.extend(6u32.to_le_bytes());
    for (k, (label, unit)) in COMPONENTS.into_iter().enumerate() {
        nodes.extend((k as u32).to_le_bytes());
        text(&mut nodes, label);
        text(&mut nodes, unit);
        nodes.extend([0; 20]);
    }
    let emg = [
        ("NodeName", "EMG"),
        ("DeviceNode_DeviceType", "1"),
        ("DeviceNode_ChannelCount", "2"),
        ("DeviceNode_Rate", "100"),
        ("DeviceNode_Multiple", "1"),
    ];
    let emg_rows: Vec<_> = emg
        .into_iter()
        .map(|(name, value)| serde_json::json!({"name": name, "value": value}))
        .collect();
    let class = b"class MoCapCore::cDeviceNode<float,16>";
    nodes.extend((class.len() as u16).to_le_bytes());
    nodes.extend(class);
    text(&mut nodes, &format!("{{\n    \"properties\": {}\n}}", serde_json::to_string(&emg_rows).unwrap()));
    nodes.extend([0u8; 19]);
    nodes.extend([11u8; 16]);
    nodes.extend([0u8; 33]);
    let mut channels = crate::tak::channels::CHANNELS_HEADER.to_vec();
    channels.extend(10u32.to_le_bytes());
    let mut seed = 0x1234_5678_9abc_def0u64;
    let mut marker = |uid: u8, skip: [u32; 3]| -> Vec<u8> {
        let frames: Vec<u32> = (0..frames)
            .filter(|frame| !skip.contains(frame))
            .collect();
        let mut out = crate::tak::channels::TRANSLATION.to_vec();
        out.extend([uid; 16]);
        out.extend([0u8; 12]);
        out.extend((frames.len() as u32).to_le_bytes());
        for frame in frames {
            out.extend(frame.to_le_bytes());
            for _ in 0..3 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                out.extend((f32::from_bits(0x3f00_0000 | (seed as u32 & 0x007f_ffff))).to_le_bytes());
            }
        }
        out
    };
    // Recorded takes hold one marker, then the devices, then the other markers.
    channels.extend(marker(66, [4, 5, 17]));
    let analog = |name: &str, uid: crate::tak::Uid, lane: f32| -> Vec<u8> {
        let mut r = 12u16.to_le_bytes().to_vec();
        r.extend(b"FloatChannel");
        r.push(4);
        let units: Vec<u16> = name.encode_utf16().collect();
        r.extend((units.len() as u16).to_le_bytes());
        for unit in units {
            r.extend(unit.to_le_bytes());
        }
        r.extend(uid);
        r.extend([0u8; 4]);
        r.extend(frames.to_le_bytes());
        for frame in 0..frames {
            r.extend(frame.to_le_bytes());
            r.extend((frame as f32 * 0.5 + lane).to_le_bytes());
        }
        r
    };
    for k in 0..6 {
        channels.extend(analog(&format!("AnalogChannel{k}"), [10; 16], k as f32));
    }
    for k in 0..2 {
        channels.extend(analog(&format!("AnalogChannel{k}"), [11; 16], 10.0 + k as f32));
    }
    channels.extend(marker(67, [1, 9, 23]));
    let mut meta = vec![0x61, 0x0c, 0xc9, 0x70, 5];
    let xml = format!(
        "<properties><property><name>StartFrame</name><value>0</value></property>\
         <property><name>EndFrame</name><value>{}</value></property>\
         <property><name>FrameRate</name><value>100</value></property>\
         <property><name>Progress</name><value>7</value></property></properties>",
        frames - 1
    );
    meta.extend((xml.encode_utf16().count() as u16).to_le_bytes());
    meta.extend(utf16(&xml));
    crate::sample_tak::cfb(&[
        ("Nodes.dat", nodes),
        ("DeviceData/Track 0.trk", vec![7u8; 2048]),
        ("Channels.dat", channels),
        ("MetaData.dat", meta),
    ])
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn compact_pair_hybrid(frames: u32) -> Vec<u8> {
    let tak = compact_pair_take(frames);
    let mut legacy = Vec::new();
    super::write(&mut legacy, &tak, "sample.tak", "test").unwrap();
    let mut hybrid = Vec::new();
    super::write_v2_from_v1(&mut hybrid, &legacy).unwrap();
    hybrid
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn compact_pair_archive(frames: u32) -> Vec<u8> {
    let hybrid = compact_pair_hybrid(frames);
    compact_from_hybrid(&hybrid, super::FirstPointsOrigin::Recorded).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tak::fast_read::read_trace;

    fn member(dst: &mut Vec<u8>, name: &str, data: &[u8]) {
        let mut header = tar::Header::new_ustar();
        header.set_path(name).unwrap();
        header.set_size(data.len() as u64);
        header.set_entry_type(tar::EntryType::Regular);
        header.set_cksum();
        dst.extend_from_slice(header.as_bytes());
        dst.extend_from_slice(data);
        dst.resize(dst.len().next_multiple_of(BLOCK), 0);
    }

    #[test]
    fn journal_keeps_exact_csv_at_each_torn_append_boundary() {
        let base = b"base\r\n";
        let first = b"\"multiline\r\nfield\",one\r\n";
        let second = b"second member\r\n";
        let mut raw = Vec::new();
        member(&mut raw, BASE, base);
        member(
            &mut raw,
            &format!("comments/{:016}-{}.csv", 1, sha256_hex(first)),
            first,
        );
        let old_end = raw.len();
        member(
            &mut raw,
            &format!("comments/{:016}-{}.csv", 2, sha256_hex(second)),
            second,
        );
        let new_end = raw.len();
        raw.resize(new_end + 2 * BLOCK, 0);
        for n in old_end..=raw.len() {
            let journal = parse_journal(&raw[..n], 5000, Some(base.len() as u64)).unwrap();
            let bytes = if n < new_end {
                [&base[..], &first[..]].concat()
            } else {
                [&base[..], &first[..], &second[..]].concat()
            };
            assert_eq!(journal.bytes, bytes, "at byte {n}");
            assert_eq!(
                journal.append_offset as usize,
                5000 + if n < new_end { old_end } else { new_end }
            );
            assert_eq!(journal.cut, n != raw.len());
        }
        raw[3 * BLOCK] ^= 1;
        assert!(parse_journal(&raw, 5000, None).is_err());
    }

    #[test]
    fn packed_pco_keeps_float_bits_and_refuses_wrong_count_or_trailing_data() {
        let bits = [0, 0x8000_0000, 0x7fc0_1234, 0xff80_0000, 0x0000_0001];
        let values = bits.map(f32::from_bits);
        let raw = pco::standalone::simple_compress(&values, &pco::ChunkConfig::default()).unwrap();
        let restored = decode_pco::<f32>(&raw, bits.len()).unwrap();
        assert_eq!(
            restored.into_iter().map(f32::to_bits).collect::<Vec<_>>(),
            bits
        );
        assert!(decode_pco::<f32>(&raw, bits.len() - 1).is_err());
        assert!(decode_pco::<f32>(&raw, bits.len() + 1).is_err());
        let mut surplus = raw;
        surplus.push(0);
        assert!(decode_pco::<f32>(&surplus, bits.len()).is_err());
    }

    #[test]
    fn recovered_v1_accepts_sparse_ordinals_and_duplicate_names() {
        let tables = |second_index| {
            json!({
                "format": "takm", "layout": 1, "made_by": "test", "made_at": "test",
                "source": {"name":"take.tak", "size":128, "sha256":"0".repeat(64)},
                "streams": [
                    {"name":"opaque", "index":101, "offset":66, "size":1},
                    {"name":"opaque", "index":second_index, "offset":69, "size":1}
                ], "dropped": []
            })
        };
        let logical = |second_index| {
            let mut bytes = vec![0; 64];
            bytes[..8].copy_from_slice(&MAGIC);
            bytes[8..12].copy_from_slice(&LAYOUT.to_le_bytes());
            bytes.extend_from_slice(b"  x  y ");
            let off = bytes.len() as u64;
            let table = serde_json::to_vec(&tables(second_index)).unwrap();
            let fixed = off + table.len() as u64;
            bytes[16..24].copy_from_slice(&off.to_le_bytes());
            bytes[24..32].copy_from_slice(&(table.len() as u64).to_le_bytes());
            bytes[32..40].copy_from_slice(&fixed.to_le_bytes());
            bytes.extend_from_slice(&table);
            bytes.extend_from_slice(&Sha256::digest(&bytes));
            bytes
        };
        let index = legacy_index(&logical(102)).unwrap();
        assert_eq!(
            index
                .streams
                .iter()
                .map(|row| row.index)
                .collect::<Vec<_>>(),
            [101, 102]
        );
        assert_eq!(index.last("opaque").unwrap().offset, 69);
        assert!(legacy_index(&logical(101)).is_err());
    }

    fn legacy(take: &[u8]) -> Vec<u8> {
        let mut raw = Vec::new();
        crate::takm::write(&mut raw, take, "sample.tak", "test").unwrap();
        raw
    }

    const EDGE_BITS: [u32; 8] = [
        0x0000_0000,
        0x8000_0000,
        0x7fc0_1234,
        0xff80_0001,
        0x0000_0001,
        0x7f7f_ffff,
        0x8000_0000,
        0x7fc0_0000,
    ];

    fn lane_bits(lane: usize, frame: u32) -> u32 {
        EDGE_BITS[(frame as usize).wrapping_add(lane * 3) % EDGE_BITS.len()]
    }

    fn utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(|u| u.to_le_bytes()).collect()
    }

    fn test_catalog() -> Catalog {
        let part = || Descriptor("part".into(), "zstd".into(), 0, "0".repeat(64));
        Catalog {
            profile: Profile::Hybrid,
            legacy: Some(LegacyCatalog {
                takm: 2,
                profile: Profile::Hybrid,
                parts: Parts::Hybrid(Box::new(HybridParts {
                    manifest: part(),
                    presence: part(),
                    first: part(),
                    preview: part(),
                    exact: part(),
                    plates: part(),
                    analog: part(),
                    recovery: part(),
                })),
                source: None,
                progress: None,
                tar_comment_header: None,
                tar_comment_size: None,
            }),
            compact: None,
        }
    }

    fn test_record(width: usize, marker: bool, runs: &[(u32, u32)]) -> Record {
        let count = runs.iter().map(|&(_, n)| n as usize).sum();
        let mut head = vec![0x5a; 12];
        head[8..12].copy_from_slice(&(count as u32).to_le_bytes());
        Record {
            width,
            count,
            role: Role::Spatial,
            marker,
            head,
            runs: runs.to_vec(),
        }
    }

    fn spatial_rows(r: &Record, stage: Motion, info: &Info) -> Vec<u8> {
        let mut out = Vec::new();
        for frame in stage.frames(r, info) {
            out.extend_from_slice(&frame.to_le_bytes());
            for lane in 0..r.width - 1 {
                out.extend_from_slice(&lane_bits(lane, frame).to_le_bytes());
            }
        }
        out
    }

    fn test_decoder(start: u32, stop: u32, first: u32, records: Vec<Record>) -> Decoder {
        let info = Info {
            start,
            stop,
            first,
            preview_stride: STRIDE,
            records: records
                .iter()
                .map(|r| (r.width, r.count, r.role, r.marker))
                .collect(),
            stream_ids: [0, 1, 2],
            streams: 3,
        };
        let motion = [Motion::First, Motion::Preview, Motion::Exact].map(|stage| {
            Some(
                records
                    .iter()
                    .map(|r| spatial_rows(r, stage, &info))
                    .collect(),
            )
        });
        let manifest = Manifest {
            info,
            nodes: Vec::new(),
            metadata: Vec::new(),
            header: [0x33; 10],
            records,
            channel_size: 0,
            marker_metadata: crate::tak::MarkerMetadata::default(),
            devices: Vec::new(),
        };
        Decoder {
            catalog: test_catalog(),
            limits: Limits::default(),
            manifest,
            motion,
            compact: None,
        }
    }

    fn append_spatial_reference(
        decoder: &Decoder,
        out: &mut Vec<u8>,
        r: &Record,
        index: usize,
        through: Motion,
    ) {
        let width = r.width * 4;
        let records = decoder
            .motion
            .each_ref()
            .map(|rows| rows.as_ref().map_or(&[][..], |rows| rows[index].as_slice()));
        let size = records
            .iter()
            .take(through as usize + 1)
            .map(|r| r.len())
            .sum::<usize>();
        let count_at = r.head.len() - 4;
        out.extend_from_slice(&r.head[..count_at]);
        out.extend_from_slice(&((size / width) as u32).to_le_bytes());
        out.reserve(size);
        if through == Motion::First {
            out.extend_from_slice(records[0]);
            return;
        }
        let mut rows = records.map(|bytes| bytes.chunks_exact(width).peekable());
        // The old merge: take the smallest frame among the active classes.
        while let Some(stage) = rows
            .iter_mut()
            .take(through as usize + 1)
            .enumerate()
            .filter_map(|(i, it)| it.peek().map(|row| (i, u32_le(row, 0))))
            .min_by_key(|&(_, frame)| frame)
            .map(|(i, _)| i)
        {
            out.extend_from_slice(rows[stage].next().expect("peeked channel row"));
        }
    }

    fn spatial_reference(decoder: &Decoder, through: Motion) -> Vec<u8> {
        let count = decoder
            .manifest
            .records
            .iter()
            .filter(|r| r.role == Role::Spatial)
            .count();
        let mut output = make_header(decoder.manifest.header, count);
        for (index, r) in decoder
            .manifest
            .records
            .iter()
            .filter(|r| r.role == Role::Spatial)
            .enumerate()
        {
            append_spatial_reference(decoder, &mut output, r, index, through);
        }
        output
    }

    fn assert_spatial_matches_reference(decoder: &mut Decoder) {
        let expected = spatial_reference(decoder, Motion::First);
        let actual = decoder
            .first_channels(&mut |_: &str| unreachable!("preloaded motion"))
            .unwrap();
        assert_eq!(actual, expected, "first channels");
        let expected = spatial_reference(decoder, Motion::Preview);
        let actual = decoder
            .preview_channels(&mut |_: &str| unreachable!("preloaded motion"))
            .unwrap();
        assert_eq!(actual, expected, "preview channels");
        let expected = spatial_reference(decoder, Motion::Exact);
        let actual = decoder
            .exact_channels(&mut |_: &str| unreachable!("preloaded motion"))
            .unwrap();
        assert_eq!(actual, expected, "exact channels");
    }

    fn channel_record(kind: &str, name: &str, uid: u8, rows: &[(u32, Vec<u32>)]) -> Vec<u8> {
        let dim = channels::channel_dim(kind).unwrap();
        assert!(rows.iter().all(|(_, lanes)| lanes.len() == dim));
        let mut out = Vec::new();
        out.extend_from_slice(&(kind.len() as u16).to_le_bytes());
        out.extend_from_slice(kind.as_bytes());
        out.push(4);
        out.extend_from_slice(&(name.encode_utf16().count() as u16).to_le_bytes());
        out.extend_from_slice(&utf16(name));
        out.extend_from_slice(&[uid; 16]);
        out.extend_from_slice(&vec![0u8; 4 * dim]);
        out.extend_from_slice(&(rows.len() as u32).to_le_bytes());
        for (frame, lanes) in rows {
            out.extend_from_slice(&frame.to_le_bytes());
            for &bits in lanes {
                out.extend_from_slice(&bits.to_le_bytes());
            }
        }
        out
    }

    fn edge_rows(frames: &[u32], lanes: usize) -> Vec<(u32, Vec<u32>)> {
        frames
            .iter()
            .map(|&frame| {
                (
                    frame,
                    (0..lanes).map(|lane| lane_bits(lane, frame)).collect(),
                )
            })
            .collect()
    }

    fn edge_take(start: u32, stop: u32, marker_frames: &[u32]) -> Vec<u8> {
        let mut nodes = vec![2];
        nodes.extend(2u32.to_le_bytes());
        nodes.extend(crate::sample_tak::marker_node("LKNE", 66));
        nodes.extend(crate::sample_tak::marker_node("RKNE", 67));
        let mut channels_bytes = channels::CHANNELS_HEADER.to_vec();
        let records = [
            channel_record(
                "Vector3fChannel",
                "Translation",
                66,
                &edge_rows(marker_frames, 3),
            ),
            channel_record("Vector3fChannel", "Translation", 67, &[]),
            channel_record(
                "FloatChannel",
                "Other",
                99,
                &edge_rows(&[0, 1, 2, 3, u32::MAX - 1, u32::MAX], 1),
            ),
            channel_record("QuaternionChannel", "Quat", 98, &edge_rows(&[2, 3, 9, 10], 4)),
            channel_record("FloatChannel", "Last", 97, &edge_rows(&[u32::MAX], 1)),
        ];
        channels_bytes.extend((records.len() as u32).to_le_bytes());
        for record in records {
            channels_bytes.extend_from_slice(&record);
        }
        let xml = format!(
            "<properties><property><name>StartFrame</name><value>{start}</value></property>\
             <property><name>EndFrame</name><value>{stop}</value></property>\
             <property><name>FrameRate</name><value>100</value></property></properties>"
        );
        let mut meta = vec![0; 6];
        meta.extend(utf16(&xml));
        crate::sample_tak::cfb(&[
            ("Nodes.dat", nodes),
            ("Channels.dat", channels_bytes),
            ("MetaData.dat", meta),
        ])
    }

    #[test]
    fn ordered_exact_merge_matches_reference_on_edge_runs() {
        let mut decoders = vec![
            // Off-grid first frame, nonzero start, gaps, adjacent runs, empty track,
            // non-marker widths, and runs ending at u32::MAX.
            test_decoder(
                3,
                20,
                5,
                vec![
                    test_record(4, true, &[(5, 2), (7, 2), (11, 1), (13, 4), (19, 2)]),
                    test_record(4, true, &[]),
                    test_record(2, false, &[(0, 2), (2, 2), (u32::MAX - 1, 2)]),
                    test_record(5, false, &[(2, 2), (9, 2)]),
                    test_record(2, false, &[(u32::MAX, 1)]),
                ],
            ),
            // First frame on the grid.
            test_decoder(
                3,
                20,
                11,
                vec![
                    test_record(4, true, &[(11, 2), (13, 3), (19, 1)]),
                    test_record(2, false, &[(0, 1), (8, 1)]),
                ],
            ),
            // Zero start with adjacent runs.
            test_decoder(
                0,
                12,
                0,
                vec![
                    test_record(4, true, &[(0, 2), (2, 2), (8, 1), (11, 1)]),
                    test_record(5, false, &[(4, 2), (6, 2)]),
                ],
            ),
            // Empty tracks only.
            test_decoder(
                0,
                0,
                0,
                vec![test_record(4, true, &[]), test_record(2, false, &[])],
            ),
        ];
        for decoder in &mut decoders {
            assert_spatial_matches_reference(decoder);
        }
    }

    #[test]
    fn ordered_exact_merge_refuses_rows_that_do_not_match_presence() {
        let make = || {
            test_decoder(
                0,
                8,
                0,
                vec![
                    test_record(4, true, &[(0, 3)]),
                    test_record(2, false, &[(1, 2)]),
                ],
            )
        };
        // A missing row in one class.
        let mut missing = make();
        let rows = missing.motion[Motion::Exact as usize].as_mut().unwrap();
        let width = missing.manifest.records[0].width * 4;
        let len = rows[0].len();
        rows[0].truncate(len - width);
        assert!(missing
            .exact_channels(&mut |_: &str| unreachable!("preloaded motion"))
            .is_err());
        // An extra row left over after the walk.
        let mut extra = make();
        let rows = extra.motion[Motion::Exact as usize].as_mut().unwrap();
        rows[0].extend_from_slice(&[9u8; 16]);
        assert!(extra
            .exact_channels(&mut |_: &str| unreachable!("preloaded motion"))
            .is_err());
        // A row slice that is not a whole number of rows.
        let mut partial = make();
        let rows = partial.motion[Motion::Exact as usize].as_mut().unwrap();
        let len = rows[0].len();
        rows[0].truncate(len - 1);
        assert!(partial
            .exact_channels(&mut |_: &str| unreachable!("preloaded motion"))
            .is_err());
    }

    #[test]
    fn ordered_exact_merge_roundtrips_through_all_channels_and_restore() {
        let dir = crate::test_support::TempDir::new("ordered_exact_merge");
        let takes = [
            (3u32, 20u32, vec![5, 6, 7, 8, 11, 13, 14, 15, 16, 19, 20]),
            (3, 20, vec![11, 12, 13, 14, 15, 19]),
        ];
        for (n, (start, stop, marker_frames)) in takes.into_iter().enumerate() {
            let raw = legacy(&edge_take(start, stop, &marker_frames));
            let (fixed, _) = crate::takm::v2_input(&raw).unwrap();
            let path = dir.join(format!("edge-{n}.takm"));
            let mut out = std::fs::File::create(&path).unwrap();
            crate::takm::write_v2_from_v1(&mut out, &raw).unwrap();
            drop(out);
            let file = std::fs::File::open(&path).unwrap();
            let archive = Archive::open(&file, file.metadata().unwrap().len()).unwrap();
            let index = legacy_index(fixed).unwrap();
            let row = index.unique("Channels.dat").unwrap();
            let original_channels = &fixed[row.offset as usize..(row.offset + row.size) as usize];
            let mut decoder = archive.decoder().unwrap();
            let all = decoder
                .all_channels(&mut |name: &str| archive.member(name))
                .unwrap();
            assert_eq!(all, original_channels, "take {n}");
            let expected = spatial_reference(&decoder, Motion::Exact);
            let exact = decoder
                .exact_channels(|name: &str| archive.member(name))
                .unwrap();
            assert_eq!(exact, expected, "take {n}");
            assert_eq!(exact, original_channels, "take {n}");
            assert_eq!(archive.restore_logical().unwrap(), fixed, "take {n}");
        }
    }

    fn encode_blobs(parts: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        for part in parts {
            out.extend_from_slice(&(part.len() as u64).to_le_bytes());
            out.extend_from_slice(part);
        }
        out
    }

    fn encode_manifest(info: &[u8], nodes: &[u8], meta: &[u8], header: &[u8], heads: &[u8]) -> Vec<u8> {
        encode_blobs(&[info, nodes, meta, header, heads])
    }

    fn manifest_error(result: Result<Manifest>) -> String {
        match result {
            Err(error) => error.0,
            Ok(_) => panic!("expected manifest refusal"),
        }
    }

    fn device_node_bytes(uid: [u8; 16], kind: u32, name: &str) -> Vec<u8> {
        let text = utf16(&format!(
            r#"{{"properties":[{{"name":"NodeName","value":"{name}"}},{{"name":"DeviceNode_DeviceType","value":"{kind}"}}]}}"#
        ));
        let kind_name = if kind == 2 { "ForcePlate" } else { "class MoCapCore::cDeviceNode<float,16>" };
        let mut out = (kind_name.len() as u16).to_le_bytes().to_vec();
        out.extend(kind_name.as_bytes());
        out.extend(((text.len() / 2) as u16).to_le_bytes());
        out.extend(text);
        out.extend([0u8; 19]);
        out.extend(uid);
        out.extend([0u8; 33]);
        out
    }

    fn manifest_parts_from_tak(raw_tak: &[u8]) -> (Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>) {
        let container = crate::tak::container::Container::parse(raw_tak).unwrap();
        let list = container.read_named(&["Nodes.dat", "Channels.dat", "MetaData.dat"]).unwrap();
        let get = |name: &str| list.iter().find(|(n, _)| n.as_str() == name).unwrap().1.clone();
        let (nodes, channels, meta) = (get("Nodes.dat"), get("Channels.dat"), get("MetaData.dat"));
        let props = crate::tak::metadata::parse_properties(&meta).unwrap();
        let frame = |key: &str| crate::tak::metadata::python_int(
            props.iter().find(|(k, _)| k == key).unwrap().1.as_str(),
        ).unwrap() as u32;
        let (start, stop) = (frame("StartFrame"), frame("EndFrame"));
        let devices = crate::tak::parse_device_nodes(&nodes).unwrap();
        let device_uids: HashSet<_> = devices.iter().map(|d| (d.uid, d.forceplate)).collect();
        let assets = crate::tak::nodes::skeleton_asset_set(&nodes).unwrap();
        let marker_uids: HashSet<_> = crate::tak::nodes::parse_marker_nodes(&nodes, &assets)
            .unwrap().into_iter().map(|m| m.uid).collect();
        let inventory = crate::tak::channels::iter_channel_inventory(&channels).unwrap();
        let mut records = Vec::new();
        let mut heads = Vec::new();
        for row in &inventory {
            let role = if device_uids.contains(&(row.uid, true)) {
                "plates"
            } else if device_uids.contains(&(row.uid, false)) || row.name.starts_with("AnalogChannel") {
                "analog"
            } else {
                "spatial"
            };
            let marker = role == "spatial" && row.name == "Translation" && marker_uids.contains(&row.uid);
            records.push(serde_json::json!([row.dim() + 1, row.n_samples, role, marker]));
            heads.push(&channels[row.start..row.data_start]);
        }
        let header = channels[..10].to_vec();
        let info = serde_json::to_vec(&serde_json::json!({
            "start": start, "stop": stop, "first": start, "preview_stride": STRIDE,
            "records": records, "stream_ids": [0, 1, 2], "streams": 3,
        })).unwrap();
        let heads_blob = encode_blobs(&heads);
        (info, nodes, meta, header, heads_blob)
    }

    #[test]
    fn manifest_read_preserves_error_precedence_and_raw_fields() {
        let raw_tak = crate::sample_tak::reversed_plate_take(false);
        let (info, nodes, meta, header, heads) = manifest_parts_from_tak(&raw_tak);
        let valid = encode_manifest(&info, &nodes, &meta, &header, &heads);
        let manifest = Manifest::read(&valid, 1 << 20).unwrap();
        assert_eq!(manifest.nodes, nodes);
        assert_eq!(manifest.metadata, meta);
        assert_eq!(&manifest.header[..], header.as_slice());
        assert_eq!(manifest.devices.len(), 2);
        assert_eq!(manifest.marker_metadata.markers.len(), 1);
        assert_eq!(
            manifest.marker_metadata.props.iter().find(|(k, _)| k == "FrameRate").map(|(_, v)| v.as_str()),
            Some("100")
        );
        let expected_heads = blobs(&heads, manifest.records.len()).unwrap();
        assert_eq!(manifest.records.len(), expected_heads.len());
        for (record, expected) in manifest.records.iter().zip(expected_heads) {
            assert_eq!(record.head.as_slice(), expected);
        }
        let bad_device = encode_manifest(&info, &device_node_bytes([9; 16], 9, "bad"), b"nothing here", &header, &heads);
        assert_eq!(manifest_error(Manifest::read(&bad_device, 1 << 20)), "unknown structural analog device type");
        let bad_marker = encode_manifest(&info, &vec![0u8; 8], b"nothing here", &header, &heads);
        assert_eq!(manifest_error(Manifest::read(&bad_marker, 1 << 20)), "No Marker nodes found");
        let bad_props = encode_manifest(&info, &nodes, b"nothing here", &header, &heads);
        assert_eq!(manifest_error(Manifest::read(&bad_props, 1 << 20)), "Metadata XML missing");
        let mut bad_meta = meta.clone();
        let old = utf16("<name>EndFrame</name>");
        let new = utf16("<name>EndFramX</name>");
        let at = bad_meta.windows(old.len()).position(|w| w == old).unwrap();
        bad_meta[at..at + old.len()].copy_from_slice(&new);
        let bad_bounds = encode_manifest(&info, &nodes, &bad_meta, &header, &heads);
        assert_eq!(manifest_error(Manifest::read(&bad_bounds, 1 << 20)), "TAKM2 frame bounds disagree with metadata");
        let mut bad_heads = heads.clone();
        let first_head_len = u64::from_le_bytes(bad_heads[..8].try_into().unwrap()) as usize;
        let count_at = 8 + first_head_len - 4;
        bad_heads[count_at..count_at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        let bad_records = encode_manifest(&info, &nodes, &meta, &header, &bad_heads);
        assert_eq!(manifest_error(Manifest::read(&bad_records, 1 << 20)), "TAKM2 channel header count mismatch");
    }

    const FRONT_PIECE: usize = 64 << 10;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct RawMember {
        header: u64,
        data: u64,
        size: u64,
    }

    struct RawArchive {
        bytes: Vec<u8>,
        parts: [RawMember; 8],
        seal: RawMember,
    }

    fn push_member(bytes: &mut Vec<u8>, name: &str, data: &[u8]) -> RawMember {
        let header = bytes.len() as u64;
        member(bytes, name, data);
        RawMember {
            header,
            data: header + BLOCK as u64,
            size: data.len() as u64,
        }
    }

    fn raw_archive_with_seal(catalog: &[u8], parts: [&[u8]; 8], seal_data: &[u8]) -> RawArchive {
        let mut bytes = Vec::new();
        push_member(&mut bytes, CATALOG, catalog);
        let parts = std::array::from_fn(|i| push_member(&mut bytes, PARTS[i].1, parts[i]));
        let seal = push_member(&mut bytes, SEAL, seal_data);
        RawArchive { bytes, parts, seal }
    }

    fn raw_archive(catalog: &[u8], parts: [&[u8]; 8]) -> RawArchive {
        let mut bytes = Vec::new();
        push_member(&mut bytes, CATALOG, catalog);
        let part_ranges = std::array::from_fn(|i| push_member(&mut bytes, PARTS[i].1, parts[i]));
        let seal_digest = Sha256::digest(&bytes);
        let seal = push_member(&mut bytes, SEAL, &seal_digest);
        RawArchive { bytes, parts: part_ranges, seal }
    }

    fn hybrid_catalog_json() -> Vec<u8> {
        let part = |name: &str, codec: &str| json!([name, codec, 0, "0".repeat(64)]);
        serde_json::to_vec(&json!({
            "takm": 2,
            "profile": "hybrid",
            "parts": {
                "manifest": part("manifest.bin.zst", "zstd"),
                "presence": part("presence.bin.zst", "zstd"),
                "first": part("first.pco.parts", "pco"),
                "preview": part("preview.pco.parts", "pco"),
                "exact": part("exact.pco.parts", "pco"),
                "plates": part("plates.xor.zst", "xor-zstd"),
                "analog": part("analog.pco.parts", "pco"),
                "recovery": part("recovery.bin.zst", "zstd"),
            }
        }))
        .unwrap()
    }

    fn small_parts() -> [Vec<u8>; 8] {
        std::array::from_fn(|i| vec![i as u8 + 1; 64])
    }

    fn part_slices(parts: &[Vec<u8>; 8]) -> [&[u8]; 8] {
        std::array::from_fn(|i| parts[i].as_slice())
    }

    fn small_archive() -> RawArchive {
        let parts = small_parts();
        raw_archive(&hybrid_catalog_json(), part_slices(&parts))
    }

    #[test]
    fn compact_profile_matches_hybrid_logical_body_and_facts() {
        let hybrid = compact_pair_hybrid(30);
        let compact = compact_from_hybrid(&hybrid, crate::takm::FirstPointsOrigin::Recorded).unwrap();
        let dir = crate::test_support::TempDir::new("v2_compact_pair");
        let hpath = dir.join("h.takm");
        let cpath = dir.join("c.takm");
        std::fs::write(&hpath, &hybrid).unwrap();
        std::fs::write(&cpath, &compact).unwrap();
        let hfile = File::open(&hpath).unwrap();
        let cfile = File::open(&cpath).unwrap();
        let ha = Archive::open(&hfile, hybrid.len() as u64).unwrap();
        let ca = Archive::open(&cfile, compact.len() as u64).unwrap();
        assert!(ha.first_points_facts().unwrap().is_none());
        let facts = ca.first_points_facts().unwrap().expect("compact facts");
        assert_eq!(facts.origin, crate::takm::FirstPointsOrigin::Recorded);
        let directory = Directory::read(compact.len() as u64, &mut |buf, at| {
            let start = at as usize;
            buf.copy_from_slice(&compact[start..start + buf.len()]);
            Ok(())
        }).unwrap();
        assert_eq!(facts.bytes as u64, directory.parts[8].unwrap().size);
        assert_eq!(ca.restore_logical().unwrap(), ha.restore_logical().unwrap());
        ca.verify_seal().unwrap();
        ha.verify_seal().unwrap();
        let streams = |archive: &Archive<'_>| {
            let (mut nodes, mut channels, mut meta) = (Vec::new(), Vec::new(), Vec::new());
            archive.with_streams(|_, n, c, m| {
                nodes = n.to_vec();
                channels = c.to_vec();
                meta = m.to_vec();
                Ok(())
            }).unwrap();
            (nodes, channels, meta)
        };
        assert_eq!(streams(&ca), streams(&ha));
    }

    fn refusal_reads(
        dir: &crate::test_support::TempDir,
        name: &str,
        bytes: &[u8],
    ) -> (String, Vec<(u64, u64)>) {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        let file = File::open(&path).unwrap();
        let trace = read_trace::start(&file);
        let result = Archive::open(&file, bytes.len() as u64);
        let reads = trace.lock().unwrap().clone();
        read_trace::stop(&trace);
        match result {
            Err(error) => (error.0, reads),
            Ok(_) => panic!("expected refusal for {name}"),
        }
    }

    #[test]
    fn open_reads_one_bounded_front_and_far_headers_only() {
        let catalog = hybrid_catalog_json();
        let payload = |byte: u8, len: usize| vec![byte; len];
        let manifest = payload(1, 512);
        let presence = payload(2, 512);
        let first = payload(3, 512);
        let preview = payload(4, 512);
        let exact = payload(5, 70 * 1024);
        let plates = payload(6, 2048);
        let analog = payload(7, 2048);
        let recovery = payload(8, 1024);
        let raw = raw_archive(
            &catalog,
            [&manifest, &presence, &first, &preview, &exact, &plates, &analog, &recovery],
        );
        let len = raw.bytes.len() as u64;
        assert!(len > FRONT_PIECE as u64);
        for i in 0..=4 {
            assert!(raw.parts[i].header + BLOCK as u64 <= FRONT_PIECE as u64);
        }
        for i in 5..8 {
            assert!(raw.parts[i].header >= FRONT_PIECE as u64);
        }
        assert!(raw.seal.header >= FRONT_PIECE as u64);
        let dir = crate::test_support::TempDir::new("v2_front_far");
        let path = dir.join("far.takm");
        std::fs::write(&path, &raw.bytes).unwrap();
        let file = File::open(&path).unwrap();
        let trace = read_trace::start(&file);
        let archive = Archive::open(&file, len).unwrap();
        let open_reads = trace.lock().unwrap().clone();
        trace.lock().unwrap().clear();
        let manifest_bytes = archive.member("manifest.bin.zst").unwrap();
        let presence_bytes = archive.member("presence.bin.zst").unwrap();
        let front_member_reads = trace.lock().unwrap().clone();
        trace.lock().unwrap().clear();
        let plates_bytes = archive.member("plates.xor.zst").unwrap();
        let plates_reads = trace.lock().unwrap().clone();
        trace.lock().unwrap().clear();
        let exact_bytes = archive.member("exact.pco.parts").unwrap();
        let exact_reads = trace.lock().unwrap().clone();
        trace.lock().unwrap().clear();
        let identity = archive.fixed_identity().unwrap();
        let identity_reads = trace.lock().unwrap().clone();
        read_trace::stop(&trace);

        let mut expected = vec![(0, FRONT_PIECE as u64)];
        for i in 5..8 {
            expected.push((raw.parts[i].header, raw.parts[i].header + BLOCK as u64));
        }
        expected.push((raw.seal.header, raw.seal.header + BLOCK as u64));
        assert_eq!(open_reads, expected, "open reads");
        let exact_end = raw.parts[4].data + raw.parts[4].size;
        for &(lo, hi) in &open_reads {
            for member in [raw.parts[5], raw.parts[6], raw.parts[7]] {
                assert!(
                    hi <= member.data || lo >= member.data + member.size,
                    "read {lo}..{hi} overlaps deferred member"
                );
            }
            if lo >= FRONT_PIECE as u64 {
                assert_eq!(hi - lo, BLOCK as u64, "only far headers are read beyond the front");
                assert!(
                    hi <= raw.parts[4].data || lo >= exact_end,
                    "read {lo}..{hi} continues into exact payload"
                );
            }
        }
        assert_eq!(manifest_bytes, manifest);
        assert_eq!(presence_bytes, presence);
        assert!(front_member_reads.is_empty(), "front member read from disk");
        assert_eq!(plates_bytes, plates);
        assert_eq!(
            plates_reads,
            vec![(raw.parts[5].data, raw.parts[5].data + raw.parts[5].size)]
        );
        assert_eq!(exact_bytes, exact);
        assert_eq!(
            exact_reads,
            vec![(raw.parts[4].data, raw.parts[4].data + raw.parts[4].size)],
            "a member crossing the front edge is read whole from disk"
        );
        let expected_seal: [u8; 32] = Sha256::digest(&raw.bytes[..raw.seal.header as usize]).into();
        assert_eq!(identity, (raw.seal.header, expected_seal));
        assert_eq!(
            identity_reads,
            vec![(raw.seal.data, raw.seal.data + SEAL_LEN)],
            "seal is read fresh from disk"
        );
    }

    #[test]
    fn small_archive_open_reads_once_and_serves_members_from_front() {
        let raw = small_archive();
        let len = raw.bytes.len() as u64;
        assert!(len < FRONT_PIECE as u64);
        let dir = crate::test_support::TempDir::new("v2_front_small");
        let path = dir.join("small.takm");
        std::fs::write(&path, &raw.bytes).unwrap();
        let file = File::open(&path).unwrap();
        let trace = read_trace::start(&file);
        let archive = Archive::open(&file, len).unwrap();
        let open_reads = trace.lock().unwrap().clone();
        let catalog = archive.catalog_bytes().to_vec();
        let parts = small_parts();
        let members: Vec<Vec<u8>> = PARTS
            .iter()
            .map(|(_, name, _)| archive.member(name).unwrap())
            .collect();
        let member_reads = trace.lock().unwrap().clone();
        trace.lock().unwrap().clear();
        let identity = archive.fixed_identity().unwrap();
        let identity_reads = trace.lock().unwrap().clone();
        read_trace::stop(&trace);

        assert_eq!(open_reads, vec![(0, len)], "open reads the whole small file once");
        assert_eq!(catalog, hybrid_catalog_json());
        assert_eq!(members, parts);
        assert_eq!(member_reads, vec![(0, len)], "members served from the front");
        let expected_seal: [u8; 32] = Sha256::digest(&raw.bytes[..raw.seal.header as usize]).into();
        assert_eq!(identity, (raw.seal.header, expected_seal));
        assert_eq!(identity_reads, vec![(raw.seal.data, raw.seal.data + SEAL_LEN)]);
    }

    #[test]
    fn damaged_catalog_and_headers_keep_exact_refusals() {
        let dir = crate::test_support::TempDir::new("v2_front_refusals");
        let catalog = hybrid_catalog_json();
        let parts = small_parts();
        let slices = part_slices(&parts);
        let mut traces = Vec::new();
        let refusal = |name: &str, bytes: &[u8], expected: &str| {
            let (error, reads) = refusal_reads(&dir, name, bytes);
            assert_eq!(error, expected, "{name}");
            reads
        };

        let raw = raw_archive(b"{", slices);
        let reads = refusal(
            "bad_json.takm",
            &raw.bytes,
            "Invalid TAKM2 data: EOF while parsing an object at line 1 column 1",
        );
        traces.push(("bad_json", reads, vec![(0, raw.bytes.len() as u64)]));

        let bad_version = String::from_utf8(catalog.clone())
            .unwrap()
            .replace("\"takm\":2", "\"takm\":3");
        assert_ne!(bad_version.as_bytes(), catalog.as_slice());
        let raw = raw_archive(bad_version.as_bytes(), slices);
        let reads = refusal("bad_version.takm", &raw.bytes, "Invalid TAKM2 version or profile");
        traces.push(("bad_version", reads, vec![(0, raw.bytes.len() as u64)]));

        let bad_descriptor = String::from_utf8(catalog.clone())
            .unwrap()
            .replace("manifest.bin.zst", "manifest.bin.zsx");
        let raw = raw_archive(bad_descriptor.as_bytes(), slices);
        let reads = refusal("bad_descriptor.takm", &raw.bytes, "Invalid TAKM2 part descriptor");
        traces.push(("bad_descriptor", reads, vec![(0, raw.bytes.len() as u64)]));

        let big_catalog = vec![b' '; CATALOG_LIMIT + 1];
        let raw = raw_archive(&big_catalog, slices);
        let reads = refusal("big_catalog.takm", &raw.bytes, "TAKM2 read exceeds byte limit");
        traces.push(("big_catalog", reads, vec![(0, raw.bytes.len() as u64)]));

        let mut raw = raw_archive(&catalog, slices);
        raw.bytes[0] ^= 0xff;
        let reads = refusal(
            "bad_catalog_header.takm",
            &raw.bytes,
            "TAKM2 USTAR header checksum mismatch",
        );
        traces.push(("bad_catalog_header", reads, vec![(0, raw.bytes.len() as u64)]));

        let mut raw = raw_archive(&catalog, slices);
        let at = raw.parts[0].header as usize;
        raw.bytes[at] ^= 0xff;
        let reads = refusal("bad_part_header.takm", &raw.bytes, "TAKM2 USTAR header checksum mismatch");
        traces.push(("bad_part_header", reads, vec![(0, raw.bytes.len() as u64)]));

        let mut raw = raw_archive(&catalog, slices);
        raw.bytes.truncate(raw.parts[0].header as usize + 100);
        let len = raw.bytes.len() as u64;
        let reads = refusal(
            "truncated_header.takm",
            &raw.bytes,
            "file is shorter than its container says",
        );
        traces.push((
            "truncated_header",
            reads,
            vec![(0, len), (raw.parts[0].header, raw.parts[0].header + BLOCK as u64)],
        ));

        let mut raw = raw_archive(&catalog, slices);
        raw.bytes.truncate(100);
        let reads = refusal(
            "truncated_catalog_header.takm",
            &raw.bytes,
            "file is shorter than its container says",
        );
        traces.push(("truncated_catalog_header", reads, vec![(0, 100), (0, BLOCK as u64)]));

        let mut raw = raw_archive(&catalog, slices);
        raw.bytes.truncate(raw.parts[0].data as usize + 10);
        let len = raw.bytes.len() as u64;
        let reads = refusal(
            "truncated_member.takm",
            &raw.bytes,
            "Invalid TAKM2 data: truncated USTAR member",
        );
        traces.push(("truncated_member", reads, vec![(0, len)]));

        let raw = raw_archive_with_seal(&catalog, slices, &[0u8; 31]);
        let reads = refusal("bad_seal.takm", &raw.bytes, "Invalid TAKM2 seal size");
        traces.push(("bad_seal", reads, vec![(0, raw.bytes.len() as u64)]));

        let mut value: Value = serde_json::from_slice(&catalog).unwrap();
        value["tar_comment_header"] = json!("0");
        let with_offset = serde_json::to_vec(&value).unwrap();
        let raw = raw_archive(&with_offset, slices);
        let reads = refusal(
            "comment_offset.takm",
            &raw.bytes,
            "TAKM2 catalog Comment offset disagrees with USTAR headers",
        );
        traces.push(("comment_offset", reads, vec![(0, raw.bytes.len() as u64)]));

        for (name, actual, expected) in traces {
            assert_eq!(actual, expected, "{name}");
        }
    }

    #[test]
    fn metadata_at_reads_one_bounded_front_within_budget() {
        let catalog = serde_json::to_vec(&json!({
            "takm": 2,
            "profile": "c3d-v1",
            "parts": { "motion": ["motion.c3d", "raw", 6, "0".repeat(64)] },
            "source": { "name": "sample.c3d", "size": 6, "sha256": "0".repeat(64) },
            "progress": 4,
        }))
        .unwrap();
        let mut bytes = Vec::new();
        member(&mut bytes, CATALOG, &catalog);
        member(&mut bytes, "motion.c3d", b"motion");
        let seal = Sha256::digest(&bytes);
        member(&mut bytes, SEAL, &seal);
        let len = bytes.len() as u64;
        let dir = crate::test_support::TempDir::new("v2_front_metadata");
        let path = dir.join("motion.takm");
        std::fs::write(&path, &bytes).unwrap();
        let file = File::open(&path).unwrap();
        let trace = read_trace::start(&file);
        let mut budget = (0usize, 0usize);
        let result = metadata_at(
            len,
            Limits { packed: 1 << 20, expanded: 1 << 20 },
            |buf, offset| {
                budget.0 += buf.len();
                budget.1 += 1;
                assert!(budget.0 <= 1 << 20 && budget.1 <= 128, "metadata read budget");
                assert!(offset + buf.len() as u64 <= len, "metadata read outside file");
                read_exact_at(&file, buf, offset)
            },
        );
        let reads = trace.lock().unwrap().clone();
        read_trace::stop(&trace);
        assert_eq!(
            result.unwrap().as_slice(),
            &b"<properties><property name=\"Progress\" value=\"4\"/></properties>"[..]
        );
        assert_eq!(reads, vec![(0, len)]);
        assert_eq!(budget, (len as usize, 1));
    }

    #[test]
    fn verified_members_take_priority_over_front_cache() {
        use std::io::{Seek, SeekFrom, Write};
        let raw = small_archive();
        let dir = crate::test_support::TempDir::new("v2_front_verified");
        let path = dir.join("verified.takm");
        std::fs::write(&path, &raw.bytes).unwrap();
        let file = File::open(&path).unwrap();
        let mut archive = Archive::open(&file, raw.bytes.len() as u64).unwrap();
        // Change a front member on disk and refresh the seal; the open archive's front is stale.
        let mut changed = raw.bytes.clone();
        let manifest = raw.parts[0];
        changed[manifest.data as usize..(manifest.data + manifest.size) as usize].fill(0xee);
        let seal_digest = Sha256::digest(&changed[..raw.seal.header as usize]);
        changed[raw.seal.data as usize..(raw.seal.data + SEAL_LEN) as usize]
            .copy_from_slice(seal_digest.as_slice());
        let mut writer = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        writer.seek(SeekFrom::Start(0)).unwrap();
        writer.write_all(&changed).unwrap();
        writer.flush().unwrap();
        drop(writer);
        archive.verify_for_save().unwrap();
        let trace = read_trace::start(&file);
        let member = archive.member("manifest.bin.zst").unwrap();
        let reads = trace.lock().unwrap().clone();
        read_trace::stop(&trace);
        assert_eq!(member, vec![0xee; manifest.size as usize]);
        assert!(reads.is_empty(), "verified cache serves members without disk reads");
    }
}
