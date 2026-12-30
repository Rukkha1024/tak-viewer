//! Lossless USTAR encoding of the sealed logical layout 1 body.
use super::{err, v2, Index, Result, TakError, HEADER_LEN};
use crate::tak::{channels, metadata, nodes, Uid};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::io::{self, Seek, SeekFrom, Write};

const BLOCK: usize = 512;
pub(crate) const MAX_LOGICAL: usize = 1 << 30;
pub(crate) const MAX_JOURNAL: usize = 64 << 20;
const PREVIEW_STRIDE: u32 = 8;
pub(super) const END: [u8; 2 * BLOCK] = [0; 2 * BLOCK];

pub(crate) struct Written {
    pub size: u64,
    pub fixed_identity: u64,
}

pub(crate) struct Logical<'a> {
    pub raw: &'a [u8],
    pub table_at: usize,
    pub table_end: usize,
    pub table: Value,
    pub index: Index,
}

impl<'a> Logical<'a> {
    pub(crate) fn parse(raw: &'a [u8]) -> Result<Self> {
        if raw.len() > MAX_LOGICAL || raw.len() < HEADER_LEN as usize {
            return err("TAKM logical body is outside the supported size");
        }
        let (index, table, table_at) = v2::legacy_table(raw)?;
        Ok(Self { raw, table_at, table_end: index.fixed_len as usize, table, index })
    }

    pub(crate) fn stream(&self, row: &super::Stream) -> &'a [u8] {
        &self.raw[row.offset as usize..(row.offset + row.size) as usize]
    }
}

pub(crate) struct DeviceParts {
    pub(super) plates: Vec<u8>,
    pub(super) expanded: usize,
    pub(super) analog: Vec<u8>,
}

struct Member {
    kind: &'static str,
    name: &'static str,
    codec: &'static str,
    expanded: usize,
    packed: Vec<u8>,
}

fn zstd(kind: &'static str, name: &'static str, codec: &'static str, raw: &[u8]) -> Result<Member> {
    let mut writer = zstd::stream::Encoder::new(Vec::new(), 3)?;
    writer.include_checksum(true)?;
    writer.set_pledged_src_size(Some(raw.len() as u64))?;
    writer.write_all(raw)?;
    Ok(Member {
        kind,
        name,
        codec,
        expanded: raw.len(),
        packed: writer.finish()?,
    })
}

pub(super) fn put_blob(out: &mut Vec<u8>, bytes: &[u8]) -> Result<()> {
    let size = 8 + bytes.len();
    if out.len().saturating_add(size) > MAX_LOGICAL {
        return err("TAKM expanded member exceeds the size limit");
    }
    out.try_reserve(size)
        .map_err(|e| TakError(format!("TAKM member allocation: {e}")))?;
    out.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}

fn blobs(parts: impl IntoIterator<Item = impl AsRef<[u8]>>) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    for part in parts {
        put_blob(&mut bytes, part.as_ref())?;
    }
    Ok(bytes)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Spatial,
    Plates,
    Analog,
}

impl Role {
    fn name(self) -> &'static str {
        match self {
            Self::Spatial => "spatial",
            Self::Plates => "plates",
            Self::Analog => "analog",
        }
    }
}

struct Record<'a> {
    raw: &'a [u8],
    head: &'a [u8],
    width: usize,
    count: usize,
    role: Role,
    marker: bool,
}

impl<'a> Record<'a> {
    fn rows(&self) -> impl Iterator<Item = &'a [u8]> {
        self.raw.chunks_exact(self.width * 4)
    }
}

struct Hybrid<'a> {
    start: i64,
    stop: i64,
    first: i64,
    stream_ids: [usize; 3],
    nodes: &'a [u8],
    meta: &'a [u8],
    channels: &'a [u8],
    records: Vec<Record<'a>>,
}

/// Expanded compact-profile ingredients built from the logical body.
pub(crate) struct CompactParts {
    pub(crate) manifest: Vec<u8>,
    pub(crate) presence: Vec<u8>,
    pub(crate) recovery: Vec<u8>,
    pub(crate) channels: Vec<Vec<u32>>,
}

impl CompactParts {
    pub(crate) fn layout(&self) -> Result<super::compact::Layout> {
        super::compact::Layout::parse(&self.manifest, &self.presence)
    }

    pub(crate) fn present(&self) -> Result<super::compact::State> {
        self.layout()?.present(&self.channels)
    }
}

impl<'a> Hybrid<'a> {
    fn parse(logical: &Logical<'a>) -> Result<Self> {
        let stream_id = |name| {
            logical
                .index
                .streams
                .iter()
                .rposition(|s| s.name == name)
                .ok_or_else(|| TakError(format!("Missing TAKM {name}")))
        };
        let stream_ids = [
            stream_id("Nodes.dat")?,
            stream_id("MetaData.dat")?,
            stream_id("Channels.dat")?,
        ];
        let [nodes, meta, channels] = stream_ids.map(|i| logical.stream(&logical.index.streams[i]));
        let props = metadata::parse_properties(meta)?;
        let frame = |key: &str| {
            let (_, value) = props
                .iter()
                .find(|(k, _)| k == key)
                .ok_or_else(|| TakError(format!("Missing TAKM {key}")))?;
            metadata::python_int(value)
        };
        let (start, stop) = (frame("StartFrame")?, frame("EndFrame")?);
        if start < 0
            || stop < start
            || stop > u32::MAX.into()
            || stop - start + 1 > (MAX_LOGICAL / 4) as i64
        {
            return err("Unsupported TAKM frame extent");
        }
        let assets = nodes::skeleton_asset_set(nodes)?;
        let marker_uids: HashSet<_> = nodes::parse_marker_nodes(nodes, &assets)?
            .into_iter()
            .map(|marker| marker.uid)
            .collect();
        let devices: HashMap<_, _> = nodes::analog_device_nodes(nodes)?
            .into_iter()
            .map(|device| (device.uid, device.forceplate))
            .collect();

        let mut seen = HashSet::new();
        let mut group: Option<(Uid, i64)> = None;
        let mut records = Vec::new();
        let mut first = None;
        for row in channels::iter_channel_inventory(channels)? {
            let device = devices.get(&row.uid).copied();
            let role = if let Some(suffix) = row.name.strip_prefix("AnalogChannel") {
                let plate =
                    device.ok_or_else(|| TakError("Analog channel has no device node".into()))?;
                let lane = metadata::python_int(suffix)?;
                if lane == 0 && seen.insert(row.uid) {
                    group = Some((row.uid, 0));
                }
                if group != Some((row.uid, lane)) || lane < 0 {
                    return err("Ambiguous analog channel group");
                }
                group = Some((
                    row.uid,
                    lane.checked_add(1)
                        .ok_or_else(|| TakError("Analog channel index overflow".into()))?,
                ));
                if plate {
                    Role::Plates
                } else {
                    Role::Analog
                }
            } else if device.is_some() {
                return err("Unrecognized device channel");
            } else {
                Role::Spatial
            };
            let record = Record {
                raw: &channels[row.data_start..row.data_end],
                head: &channels[row.start..row.data_start],
                width: row.dim() + 1,
                count: row.n_samples,
                role,
                marker: role == Role::Spatial
                    && row.name == "Translation"
                    && marker_uids.contains(&row.uid),
            };
            if record.marker {
                if let Some(sample) = record.rows().next() {
                    let frame = i64::from(word(sample, 0));
                    first = Some(first.map_or(frame, |old: i64| old.min(frame)));
                }
            }
            records.push(record);
        }
        if devices
            .iter()
            .any(|(uid, plate)| *plate && !seen.contains(uid))
        {
            return err("Forceplate node has no matching analog device");
        }
        let first = first.unwrap_or(start);
        if first < start || first > stop {
            return err("TAKM first marker lies outside the take");
        }
        Ok(Self {
            start,
            stop,
            first,
            stream_ids,
            nodes,
            meta,
            channels,
            records,
        })
    }

    fn compact_parts(&self, logical: &Logical<'a>) -> Result<CompactParts> {
        let info = serde_json::to_vec(&json!({
            "start": self.start, "stop": self.stop, "first": self.first, "preview_stride": PREVIEW_STRIDE,
            "records": self.records.iter().map(|r| json!([r.width, r.count, r.role.name(), r.marker])).collect::<Vec<_>>(),
            "stream_ids": self.stream_ids, "streams": logical.index.streams.len(),
        })).map_err(|e| TakError(e.to_string()))?;
        let headers = blobs(self.records.iter().map(|r| r.head))?;
        let manifest = blobs([
            info.as_slice(),
            self.nodes,
            self.meta,
            &self.channels[..10],
            &headers,
        ])?;
        let mut presence = Vec::new();
        for record in self.records.iter().filter(|r| r.role == Role::Spatial) {
            let mut runs = Vec::new();
            let mut start = 0u32;
            let mut count = 0u32;
            for row in record.rows() {
                let frame = word(row, 0);
                if record.marker && !(self.start..=self.stop).contains(&i64::from(frame)) {
                    return err("Spatial marker frame lies outside the take");
                }
                match start.checked_add(count) {
                    Some(end) if count == 0 || frame > end => {
                        put_run(&mut runs, start, count);
                        start = frame;
                        count = 1;
                    }
                    Some(end) if frame == end => count += 1,
                    _ => return err("Spatial frames do not increase"),
                }
            }
            put_run(&mut runs, start, count);
            put_blob(&mut presence, &runs)?;
        }
        let channels = self
            .records
            .iter()
            .map(|r| {
                r.raw
                    .chunks_exact(4)
                    .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                    .collect::<Vec<u32>>()
            })
            .collect();
        let mut ordered: Vec<_> = logical.index.streams.iter().collect();
        ordered.sort_by_key(|s| s.offset);
        let mut cursor = HEADER_LEN as usize;
        let mut gaps = Vec::new();
        for stream in ordered {
            let gap = logical
                .raw
                .get(cursor..stream.offset as usize)
                .ok_or_else(|| TakError("Overlapping logical TAKM streams".into()))?;
            put_blob(&mut gaps, gap)?;
            cursor = (stream.offset + stream.size) as usize;
        }
        put_blob(&mut gaps, &logical.raw[cursor..logical.table_at])?;
        let mut recovery = blobs([
            &logical.raw[..HEADER_LEN as usize],
            &logical.raw[logical.table_at..logical.table_end],
            &logical.raw[logical.table_end..],
            gaps.as_slice(),
        ])?;
        for (i, stream) in logical.index.streams.iter().enumerate() {
            if !self.stream_ids.contains(&i) {
                put_blob(&mut recovery, logical.stream(stream))?;
            }
        }
        Ok(CompactParts { manifest, presence, recovery, channels })
    }

    fn encode(&self, logical: &Logical<'a>, devices: Option<DeviceParts>) -> Result<Vec<Member>> {
        let parts = self.compact_parts(logical)?;
        let spatial = || self.records.iter().filter(|r| r.role == Role::Spatial);
        let first_frame = self.first as u32;
        let is_first = |frame| frame == first_frame;
        let is_preview = |frame| {
            !is_first(frame) && frame % PREVIEW_STRIDE == self.start as u32 % PREVIEW_STRIDE
        };
        let mut members = vec![
            zstd("manifest", "manifest.bin.zst", "zstd", &parts.manifest)?,
            zstd("presence", "presence.bin.zst", "zstd", &parts.presence)?,
        ];
        for (kind, name, select) in [
            (
                "first",
                "first.pco.parts",
                &is_first as &dyn Fn(u32) -> bool,
            ),
            ("preview", "preview.pco.parts", &is_preview),
            ("exact", "exact.pco.parts", &|frame| {
                !is_first(frame) && !is_preview(frame)
            }),
        ] {
            members.push(pco(kind, name, spatial(), select, false)?);
        }
        if let Some(devices) = devices {
            members.push(Member { kind: "plates", name: "plates.xor.zst", codec: "xor-zstd",
                expanded: devices.expanded, packed: devices.plates });
            members.push(Member { kind: "analog", name: "analog.pco.parts", codec: "pco",
                expanded: 0, packed: devices.analog });
        } else {
            let plate_bytes = xor_plates(self.records.iter().filter(|r| r.role == Role::Plates));
            members.push(zstd("plates", "plates.xor.zst", "xor-zstd", &plate_bytes)?);
            members.push(pco("analog", "analog.pco.parts",
                self.records.iter().filter(|r| r.role == Role::Analog), |_| true, true)?);
        }
        members.push(zstd("recovery", "recovery.bin.zst", "zstd", &parts.recovery)?);
        Ok(members)
    }
}

pub(crate) fn compact_parts(fixed: &[u8]) -> Result<CompactParts> {
    let logical = Logical::parse(fixed)?;
    let hybrid = Hybrid::parse(&logical)?;
    hybrid.compact_parts(&logical)
}

/// Physical compact tail: the base comments member and the two end blocks.
pub(crate) fn compact_tail(tail: &[u8]) -> Result<Vec<u8>> {
    check_append_size(0, tail.len())?;
    let mut out = Vec::new();
    member(&mut out, "comments.csv", tail)?;
    out.extend_from_slice(&END);
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Form {
    Ordinary,
    Compact,
}

pub(crate) struct Converted {
    pub(crate) written: Written,
    pub(crate) form: Form,
}

/// Conversion writes the compact profile only when the take fits the hybrid
/// layout, has no zero-UID marker, and the complete file is smaller than the
/// ordinary archive. A compact file that fails the reader's own check is
/// replaced by the ordinary archive.
pub(crate) fn write_conversion(out: &mut std::fs::File, fixed: &[u8], tail: &[u8]) -> Result<Converted> {
    write_conversion_with(out, fixed, tail, |file, len| {
        super::validate_v2_write(file, len, fixed, tail)?;
        super::validate_compact_conversion(file, len, fixed)
    })
}

fn write_conversion_with(
    out: &mut std::fs::File,
    fixed: &[u8],
    tail: &[u8],
    check: impl Fn(&std::fs::File, u64) -> Result<()>,
) -> Result<Converted> {
    let ordinary = archive(out, fixed, tail)?;
    let compact = (|| -> Result<Option<super::compact::Encoded>> {
        let parts = compact_parts(fixed)?;
        if parts.layout()?.storage_only() {
            return Ok(None);
        }
        let first = parts.present()?;
        let tail = compact_tail(tail)?;
        let doc = super::compact::Document {
            manifest: parts.manifest,
            presence: parts.presence,
            recovery: parts.recovery,
            channels: parts.channels,
            tail,
            first,
            origin: super::compact::Origin::Imported,
        };
        super::compact::encode_with(&doc, &super::compact::Reuse::default()).map(Some)
    })();
    if let Ok(Some(encoded)) = compact {
        if (encoded.bytes.len() as u64) < ordinary.size {
            let size = encoded.bytes.len() as u64;
            out.set_len(0)?;
            out.seek(SeekFrom::Start(0))?;
            out.write_all(&encoded.bytes)?;
            if check(&*out, size).is_ok() {
                return Ok(Converted {
                    written: Written { size, fixed_identity: encoded.fixed_identity },
                    form: Form::Compact,
                });
            }
            out.set_len(0)?;
            out.seek(SeekFrom::Start(0))?;
            let ordinary = archive(out, fixed, tail)?;
            return Ok(Converted { written: ordinary, form: Form::Ordinary });
        }
    }
    Ok(Converted { written: ordinary, form: Form::Ordinary })
}

fn word(row: &[u8], lane: usize) -> u32 {
    u32::from_le_bytes(row[4 * lane..4 * lane + 4].try_into().unwrap())
}

fn put_run(out: &mut Vec<u8>, start: u32, count: u32) {
    if count != 0 {
        out.extend_from_slice(&start.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
    }
}

fn pco<'a>(
    kind: &'static str,
    name: &'static str,
    records: impl Iterator<Item = &'a Record<'a>>,
    select: impl Fn(u32) -> bool,
    include_frames: bool,
) -> Result<Member> {
    fn compress<T: pco::data_types::Number>(lane: &[T]) -> Result<Vec<u8>> {
        if lane.is_empty() {
            return Ok(Vec::new());
        }
        let config = pco::ChunkConfig::default().with_compression_level(8);
        pco::standalone::simple_compress(lane, &config)
            .map_err(|e| TakError(format!("TAKM PCo: {e}")))
    }
    let mut frames = Vec::new();
    let mut values = Vec::new();
    for record in records {
        let selected: Vec<_> = record.rows().filter(|row| select(word(row, 0))).collect();
        if include_frames {
            frames.extend(selected.iter().map(|row| word(row, 0)));
        }
        for lane in 1..record.width {
            values.extend(selected.iter().map(|row| f32::from_bits(word(row, lane))));
        }
    }
    let mut packed = Vec::new();
    if include_frames {
        put_blob(&mut packed, &compress(&frames)?)?;
    }
    put_blob(&mut packed, &compress(&values)?)?;
    Ok(Member {
        kind,
        name,
        codec: "pco",
        expanded: 0,
        packed,
    })
}

fn xor_plates<'a>(records: impl Iterator<Item = &'a Record<'a>>) -> Vec<u8> {
    let mut words = Vec::new();
    for record in records {
        for lane in 0..record.width {
            let mut previous = 0;
            for row in record.rows() {
                let bits = word(row, lane);
                words.push((bits ^ previous).to_le_bytes());
                previous = bits;
            }
        }
    }
    (0..4)
        .flat_map(|byte| words.iter().map(move |word| word[byte]))
        .collect()
}

fn padded(size: usize) -> usize {
    size.next_multiple_of(BLOCK)
}

pub(super) fn span(size: usize) -> usize {
    BLOCK + padded(size)
}

pub(super) fn member(out: &mut impl Write, name: &str, data: &[u8]) -> Result<()> {
    let mut header = tar::Header::new_ustar();
    header.set_path(name)?;
    header.set_mode(0o644);
    header.set_uid(0);
    header.set_gid(0);
    header.set_mtime(0);
    header.set_size(data.len() as u64);
    header.set_entry_type(tar::EntryType::Regular);
    header.set_cksum();
    out.write_all(header.as_bytes())?;
    out.write_all(data)?;
    out.write_all(&END[..padded(data.len()) - data.len()])?;
    Ok(())
}

fn catalog(
    parts: &[Member],
    opaque: bool,
    comment_header: usize,
    comment_len: usize,
) -> Result<Vec<u8>> {
    let mut value = json!({
        "takm": 2,
        "parts": parts.iter().map(|m| (
            m.kind.to_owned(), json!([m.name, m.codec, m.expanded, format!("{:x}", Sha256::digest(&m.packed))])
        )).collect::<serde_json::Map<_, _>>(),
        "tar_comment_header": format!("{comment_header:012}"),
        "tar_comment_size": comment_len,
    });
    if opaque {
        value["profile"] = "opaque-v1".into();
    }
    serde_json::to_vec(&value).map_err(|e| TakError(e.to_string()))
}

struct DigestWriter<'a, W> {
    out: &'a mut W,
    hash: Sha256,
}

impl<W: Write> Write for DigestWriter<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.out.write_all(bytes)?;
        self.hash.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

pub(crate) fn archive(out: &mut impl Write, fixed: &[u8], tail: &[u8]) -> Result<Written> {
    archive_with_devices(out, fixed, tail, None)
}

pub(crate) fn archive_with_devices(out: &mut impl Write, fixed: &[u8], tail: &[u8],
                                   devices: Option<DeviceParts>) -> Result<Written> {
    check_append_size(0, tail.len())?;
    let logical = Logical::parse(fixed)?;
    let hybrid = Hybrid::parse(&logical).and_then(|recipe| recipe.encode(&logical, devices));
    let opaque = hybrid.is_err();
    let parts = match hybrid {
        Ok(parts) => parts,
        Err(_) => vec![zstd("recovery", "recovery.bin.zst", "zstd", fixed)?],
    };
    let placeholder = catalog(&parts, opaque, 0, tail.len())?;
    let fixed_identity =
        span(placeholder.len()) + parts.iter().map(|m| span(m.packed.len())).sum::<usize>();
    if fixed_identity > MAX_LOGICAL {
        return err("TAKM archive exceeds the fixed-body byte limit");
    }
    let comment_header = fixed_identity + span(32);
    let catalog = catalog(&parts, opaque, comment_header, tail.len())?;
    if catalog.len() != placeholder.len() {
        return err("TAKM catalog offset exceeds its field width");
    }
    finish(out, tail, &catalog, fixed_identity, parts.iter().map(|p| (p.name, p.packed.as_slice())))
}

pub(super) fn motion(out: &mut impl Write, image: &[u8], source: &super::Source,
                     progress: Option<i64>, tail: &[u8]) -> Result<Written> {
    check_append_size(0, tail.len())?;
    let mut value = json!({"takm":2,"profile":"c3d-v1","source":source,
        "parts":{"motion":["motion.c3d","raw",image.len(),super::sha256_hex(image)]},
        "tar_comment_size":tail.len()});
    if let Some(p) = progress { value["progress"] = json!(p); }
    let catalog = serde_json::to_vec(&value).map_err(|e| TakError(e.to_string()))?;
    let fixed = span(catalog.len()) + span(image.len());
    if fixed > MAX_LOGICAL { return err("C3D 파일이 너무 커요."); }
    finish(out, tail, &catalog, fixed, [("motion.c3d", image)])
}

/// Seal the same members again around a base journal of another size.
pub(super) fn with_journal(out: &mut impl Write, catalog: &mut Value, tail: &[u8],
                           parts: &[(String, Vec<u8>)]) -> Result<()> {
    check_append_size(0, tail.len())?;
    let bytes = |catalog: &Value| serde_json::to_vec(catalog).map_err(|e| TakError(e.to_string()));
    for (key, value) in [("tar_comment_size", json!(tail.len())), ("tar_comment_header", json!(format!("{:012}", 0)))] {
        if catalog.get(key).is_some() { catalog[key] = value; }
    }
    let fixed = span(bytes(catalog)?.len()) + parts.iter().map(|(_, b)| span(b.len())).sum::<usize>();
    if catalog.get("tar_comment_header").is_some() {
        catalog["tar_comment_header"] = json!(format!("{:012}", comment_header(fixed as u64)));
    }
    finish(out, tail, &bytes(catalog)?, fixed, parts.iter().map(|(name, b)| (name.as_str(), b.as_slice())))?;
    Ok(())
}

fn finish<'a>(out: &mut impl Write, tail: &[u8], catalog: &[u8], fixed_identity: usize,
              parts: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Result<Written> {
    let comment_header = fixed_identity + span(32);
    let mut writer = DigestWriter {
        out,
        hash: Sha256::new(),
    };
    member(&mut writer, "takm.json", &catalog)?;
    #[cfg(test)]
    crate::edit::save::tests::attack_tests::archive_stage("archive_header");
    for (name, bytes) in parts {
        member(&mut writer, name, bytes)?;
    }
    let seal = writer.hash.finalize();
    member(out, "seal.sha256", &seal)?;
    #[cfg(test)]
    crate::edit::save::tests::attack_tests::archive_stage("archive_seal");
    member(out, "comments.csv", tail)?;
    out.write_all(&END)?;
    Ok(Written {
        size: (comment_header + span(tail.len()) + END.len()) as u64,
        fixed_identity: fixed_identity as u64,
    })
}

pub(crate) fn comment_header(fixed_identity: u64) -> u64 {
    fixed_identity + span(32) as u64
}

pub(super) fn check_append_size(used: u64, bytes: usize) -> Result<()> {
    if bytes > MAX_JOURNAL || used + (span(bytes) + END.len()) as u64 > MAX_JOURNAL as u64 {
        return err("TAKM Comment journal exceeds the byte limit");
    }
    Ok(())
}

/// Both appends replace the same terminal zero blocks. Each has its own header and padding.
pub(crate) fn check_change_size(used: u64, forward: usize, inverse: usize) -> Result<()> {
    check_append_size(used, forward)?;
    check_append_size(used + span(forward) as u64, inverse)
}

pub(crate) fn append_member(out: &mut impl Write, ordinal: u64, suffix: &[u8]) -> Result<()> {
    if !suffix.is_empty() {
        let name = format!("comments/{ordinal:016}-{:x}.csv", Sha256::digest(suffix));
        member(out, &name, suffix)?;
    }
    out.write_all(&END)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{comments, edit, sample_tak, takm, test_support::TempDir};
    use std::{fs, path::Path};

    fn legacy(take: &[u8]) -> Vec<u8> {
        let mut raw = Vec::new();
        takm::write(&mut raw, take, "sample.tak", "test").unwrap();
        raw
    }

    fn write_v2(path: &Path, raw: &[u8]) {
        let mut out = fs::File::create(path).unwrap();
        takm::write_v2_from_v1(&mut out, raw).unwrap();
    }

    fn event(id: u64) -> comments::Event {
        comments::Event {
            time: "2026-01-01T00:00:00+00:00".into(),
            kind: comments::Kind::Add,
            id,
            markers: vec!["LKNE".into()],
            start: 1,
            end: 2,
            comment_type: String::new(),
            text: format!("첫 줄 {id}\n둘째 줄"),
            shown_a: "1".into(),
            shown_b: String::new(),
            file_a: "sample.takm|123".into(),
            file_b: String::new(), shown_c: String::new(), file_c: String::new(),
            operation: Some(format!("test-operation-{id}")),
            expected: None,
        }
    }

    #[test]
    fn c3d_archive_roundtrip() {
        let dir = TempDir::new("motion_roundtrip");
        let seed = dir.join("seed.bin");
        fs::write(&seed, sample_tak::sample_tak_for_label_walk()).unwrap();
        let input = dir.join("sample.c3d");
        crate::c3d::Source::read(&seed).unwrap().save(&Default::default(), &input, crate::c3d::Taken::Refuse).unwrap();
        check_motion(&input);
    }

    fn check_motion(input: &std::path::Path) {
        let before = fs::read(input).unwrap();
        let original = crate::c3d::open(input).unwrap();
        let path = takm::convert(input, None).unwrap().out;
        assert!(takm::convert(input, None).is_err());
        assert!(takm::matches_source(&path, input).unwrap());
        assert_eq!(takm::verify::verify(&path, Some(input)).verdict, takm::verify::Verdict::Identical);
        assert_eq!(takm::Motion::read(&path).unwrap().image, before);
        let mut opened = crate::c3d::open(&path).unwrap();
        assert_eq!(opened.units(), original.units());
        assert_eq!(opened.axes(), original.axes());
        crate::summary::read_summary(&path, &Default::default()).unwrap();
        let export = |p: &Path| {
            let mut data = Vec::new();
            crate::c3d::Source::read(p).unwrap().write(&Default::default(), &mut data).unwrap();
            data
        };
        assert!(export(input) == export(&path));
        let mut take = crate::tak::read_take(&path).unwrap();
        eprintln!("motion {:?} tracks={} frames={} rate={} plates={} analog={} units={:?}",
            input.file_name(), take.trajectories.len(), take.frame_count(), take.frame_rate, take.plates.len(), take.analog.len(), opened.units());
        take.path = input.into();
        take.file_size = before.len() as u64;
        assert!(format!("{take:?}") == format!("{:?}", original.take()));
        let bytes = fs::read(&path).unwrap();
        opened.save(None).unwrap();
        assert_eq!(fs::read(&path).unwrap(), bytes);
        takm::append_events(&path, &[event(1)]).unwrap();
        let tail = takm::Motion::read(&path).unwrap().tail;
        edit::save::save_progress(&path, None, Some(4), None, None).unwrap();
        assert_eq!(crate::tak::read_take(&path).unwrap().meta("Progress"), Some("4"));
        let file = fs::File::open(&path).unwrap();
        assert_eq!(crate::tak::progress::read(&file, file.metadata().unwrap().len(), || true).unwrap().0, Some(4));
        let motion = takm::Motion::read(&path).unwrap();
        assert_eq!(motion.tail, tail);
        assert_eq!(takm::read_comments(&path).unwrap().events.len(), 1);
        let clean = fs::read(&path).unwrap();
        opened.save(None).unwrap();
        assert!(fs::read(&path).unwrap() == clean);
        let copy = path.with_extension("copy.takm");
        opened.save_to(None, Some(&copy)).unwrap();
        assert!(takm::Motion::read(&copy).unwrap() == motion);
        assert_eq!(motion.image, before);
        assert_eq!(fs::read(input).unwrap(), before);
    }

    #[test]
    #[ignore = "Run with numbered local copies under tests/motion_samples"]
    fn c3d_archive_lab() {
        let dir = TempDir::new("motion_lab");
        for n in 1..=4 {
            let name = format!("{n}.c3d");
            let input = dir.join(&name);
            fs::copy(std::path::Path::new("tests/motion_samples").join(&name), &input).unwrap();
            check_motion(&input);
        }
    }

    #[test]
    fn save_device_members_are_checked_and_reused_without_changing_the_archive() {
        use crate::tak::fast_read::tests::{refresh_nodes, two_device_stream};
        let dir = TempDir::new("packed_devices");
        let path = dir.join("devices.takm");
        // The old device fixture has no typed device headers. Check the
        // opaque fallback as well as a hybrid archive with both device kinds.
        write_v2(&path, &legacy(&sample_tak::sample_tak_with_devices()));
        {
            let file = fs::File::open(&path).unwrap();
            let input = v2::Archive::open(&file, file.metadata().unwrap().len()).unwrap();
            assert!(input.device_parts(input.verify_seal().unwrap().1).unwrap().is_none());
        }
        let (marker_node, marker) = sample_tak::marker_records(0..3);
        let nodes = [refresh_nodes(), marker_node].concat();
        let mut channels = two_device_stream();
        channels[6..10].copy_from_slice(&3u32.to_le_bytes());
        channels.extend(marker);
        let mut meta = vec![0; 6];
        meta.extend(crate::tak::nodes::utf16("<properties><property><name>StartFrame</name><value>0</value></property>\
            <property><name>EndFrame</name><value>9</value></property></properties>"));
        let raw = legacy(&sample_tak::cfb(&[
            ("Nodes.dat", nodes), ("Channels.dat", channels),
            ("MetaData.dat", meta), ("DeviceData/Track 0.trk", vec![0]),
        ]));
        write_v2(&path, &raw);
        let file = fs::File::open(&path).unwrap();
        let input = v2::Archive::open(&file, file.metadata().unwrap().len()).unwrap();
        let (_, digest) = input.verify_seal().unwrap();
        assert!(input.device_parts([0; 32]).is_err());
        let parts = input.device_parts(digest).unwrap().expect("typed device fixture must use hybrid encoding");
        assert!(parts.expanded > 0 && !parts.analog.is_empty());
        let (fixed, tail) = takm::v2_input(&raw).unwrap();
        let mut copy = Vec::new();
        archive_with_devices(&mut copy, fixed, tail, Some(parts)).unwrap();
        assert_eq!(fs::read(&path).unwrap(), copy);
    }

    #[test]
    fn hybrid_and_opaque_restore_exact_logical_bytes() {
        let dir = TempDir::new("takm2_profiles");
        let mut raw = legacy(&sample_tak::sample_tak_for_label_assignments());
        raw.extend_from_slice(b"\xffpartial-comment");
        for opaque in [false, true] {
            if opaque {
                let (fixed, _) = takm::v2_input(&raw).unwrap();
                let logical = Logical::parse(fixed).unwrap();
                let channel = logical.index.unique("Channels.dat").unwrap().offset as usize;
                let seal = logical.table_end;
                // Unknown channel format with a valid v1 seal. Preserve the bytes as opaque.
                raw[channel] ^= 1;
                let digest = Sha256::digest(&raw[..seal]);
                raw[seal..seal + digest.len()].copy_from_slice(&digest);
            }
            let path = dir.join(format!("profile-{opaque}.takm"));
            write_v2(&path, &raw);
            let file = fs::File::open(&path).unwrap();
            let archive = takm::v2::Archive::open(&file, file.metadata().unwrap().len()).unwrap();
            assert_eq!(
                takm::v2::is_opaque(archive.catalog_bytes()).unwrap(),
                opaque
            );
            let (fixed, tail) = takm::v2_input(&raw).unwrap();
            assert_eq!(archive.restore().unwrap(), fixed);
            assert_eq!(archive.journal().unwrap().bytes, tail);
        }
    }

    #[test]
    fn guarded_append_repairs_final_cut_and_retries_once() {
        let dir = TempDir::new("takm2_guarded_append");
        let path = dir.join("sample.takm");
        let raw = legacy(&sample_tak::sample_tak_with_devices());
        write_v2(&path, &raw);
        let identity = takm::fixed_len(&path).unwrap();
        let first = event(1);
        let second = event(2);
        takm::append_events(&path, std::slice::from_ref(&first)).unwrap();
        let committed = fs::read(&path).unwrap();
        takm::append_events(&path, std::slice::from_ref(&second)).unwrap();
        let full = fs::read(&path).unwrap();
        let append_at = committed.len() - END.len();
        fs::write(&path, &full[..append_at + BLOCK + 24]).unwrap();
        let ids = || {
            takm::read_comments(&path)
                .unwrap()
                .events
                .iter()
                .map(|e| e.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(), [1]);
        takm::append_events(&path, &[first, second.clone()]).unwrap();
        assert_eq!(ids(), [1, 2]);
        assert_eq!(fs::read(&path).unwrap(), full);
        takm::append_events(&path, &[second]).unwrap();
        assert_eq!(fs::read(&path).unwrap(), full);
        assert_eq!(takm::fixed_len(&path).unwrap(), identity);

        let first_at = comment_header(identity) as usize + span(comments::header_line().len());
        let mut damaged = full;
        damaged[first_at + BLOCK] ^= 1;
        fs::write(&path, &damaged).unwrap();
        assert!(takm::append_events(&path, &[event(3)]).is_err());
        assert_eq!(fs::read(&path).unwrap(), damaged);
    }

    #[test]
    fn progress_save_preserves_other_streams_and_comment_bytes() {
        let dir = TempDir::new("takm2_progress");
        let path = dir.join("sample.takm");
        write_v2(&path, &legacy(&sample_tak::sample_tak_with_devices()));
        takm::append_events(&path, &[event(1)]).unwrap();
        let restore = || {
            let file = fs::File::open(&path).unwrap();
            takm::restore_for_write(&file, file.metadata().unwrap().len()).unwrap()
        };
        let (before, comments, _) = restore();
        let original = Logical::parse(&before).unwrap();
        let outcome = edit::save::save_progress(&path, None, Some(4), None, None).unwrap();
        let (after, saved_comments, identity) = restore();
        assert_eq!(outcome.fixed_len, identity);
        assert_eq!(saved_comments, comments);
        let updated = Logical::parse(&after).unwrap();
        for (old, new) in original.index.streams.iter().zip(&updated.index.streams) {
            assert_eq!((old.index, &old.name), (new.index, &new.name));
            if old.name != "MetaData.dat" {
                assert_eq!(original.stream(old), updated.stream(new));
            }
        }
        assert_eq!(
            crate::tak::read_take(&path).unwrap().meta("Progress"),
            Some("4")
        );
        edit::save::save_progress(&path, Some(4), None, None, None).unwrap();
        assert_eq!(restore().0, before);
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

    fn edge_record(kind: &str, name: &str, uid: u8, rows: &[(u32, Vec<u32>)]) -> Vec<u8> {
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

    fn edge_take(start: u32, stop: u32, marker_frames: &[u32]) -> Vec<u8> {
        let mut nodes = vec![2];
        nodes.extend(2u32.to_le_bytes());
        nodes.extend(crate::sample_tak::marker_node("LKNE", 66));
        nodes.extend(crate::sample_tak::marker_node("RKNE", 67));
        let mut channels_bytes = channels::CHANNELS_HEADER.to_vec();
        let records = [
            edge_record(
                "Vector3fChannel",
                "Translation",
                66,
                &edge_rows(marker_frames, 3),
            ),
            edge_record("Vector3fChannel", "Translation", 67, &[]),
            edge_record(
                "FloatChannel",
                "Other",
                99,
                &edge_rows(&[0, 1, 2, 3, u32::MAX - 1, u32::MAX], 1),
            ),
            edge_record("QuaternionChannel", "Quat", 98, &edge_rows(&[2, 3, 9, 10], 4)),
            edge_record("FloatChannel", "Last", 97, &edge_rows(&[u32::MAX], 1)),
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
    fn ordered_exact_merge_restores_edge_case_logical_channels() {
        let dir = TempDir::new("takm2_ordered_exact");
        let takes = [
            (3u32, 20u32, vec![5, 6, 7, 8, 11, 13, 14, 15, 16, 19, 20]),
            (3, 20, vec![11, 12, 13, 14, 15, 19]),
        ];
        for (n, (start, stop, marker_frames)) in takes.into_iter().enumerate() {
            let raw = legacy(&edge_take(start, stop, &marker_frames));
            let path = dir.join(format!("edge-{n}.takm"));
            write_v2(&path, &raw);
            let (fixed, _) = takm::v2_input(&raw).unwrap();
            let file = fs::File::open(&path).unwrap();
            let archive = v2::Archive::open(&file, file.metadata().unwrap().len()).unwrap();
            assert!(!v2::is_opaque(archive.catalog_bytes()).unwrap(), "take {n}");
            let logical = Logical::parse(fixed).unwrap();
            let channels = logical.stream(logical.index.unique("Channels.dat").unwrap());
            let mut decoder = archive.decoder().unwrap();
            let exact = decoder
                .exact_channels(|name: &str| archive.member(name))
                .unwrap();
            assert_eq!(exact, channels, "take {n}");
            assert_eq!(archive.restore_logical().unwrap(), fixed, "take {n}");
        }
    }

    #[test]
    fn conversion_falls_back_to_ordinary_when_compact_check_fails() {
        let dir = TempDir::new("takm2_conversion_fallback");
        let raw = legacy(&v2::compact_pair_take(30));
        let (fixed, tail) = takm::v2_input(&raw).unwrap();
        let create = |path: &Path| {
            fs::OpenOptions::new().read(true).write(true).create(true).truncate(true).open(path).unwrap()
        };
        let compact_path = dir.join("compact.takm");
        let mut compact_out = create(&compact_path);
        let compact = write_conversion(&mut compact_out, fixed, tail).unwrap();
        assert_eq!(compact.form, Form::Compact);
        let path = dir.join("fallback.takm");
        let mut out = create(&path);
        let converted = write_conversion_with(&mut out, fixed, tail, |_, _| err("injected check failure")).unwrap();
        assert_eq!(converted.form, Form::Ordinary);
        assert_eq!(converted.written.size, fs::metadata(&path).unwrap().len());
        let file = fs::File::open(&path).unwrap();
        let len = file.metadata().unwrap().len();
        let archive = v2::Archive::open(&file, len).unwrap();
        assert!(!v2::is_compact_catalog(archive.catalog_bytes()), "ordinary form");
        takm::validate_v2_write(&file, len, fixed, tail).unwrap();
        assert_eq!(archive.restore().unwrap(), fixed);
        assert_eq!(archive.journal().unwrap().bytes, tail);
    }
}
