//! Complete storage reader/writer for the compact profile.
use super::first::{self, fingerprint, Origin, State};
use super::logical::Layout;
use super::{buffer, devices, spatial, unpack_zstd, LIMIT};
use crate::takm::{err, v2, v2_write, Result, TakError};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

pub(crate) const PROFILE: &str = "hybrid-compact-fp-v1";
const JOURNAL: usize = 64 << 20;
const CATALOG: usize = 16384;
pub(crate) const KEYS: [&str; 9] = [
    "manifest",
    "presence",
    "first",
    "preview",
    "exact",
    "plates",
    "analog",
    "recovery",
    "first_points",
];
const COUNT: usize = KEYS.len();
const TAGS: [&str; COUNT] = [
    "zstd", "zstd", "pco", "pco", "pco", "dev6", "dev6", "zstd", "fp2",
];

#[derive(Serialize, Deserialize)]
pub(crate) struct Descriptor(
    pub(crate) String,
    pub(crate) usize,
    pub(crate) usize,
    pub(crate) String,
);

/// Uncompressed, ordered inputs to the hybrid writer. The tail starts with the
/// USTAR comments.csv header and includes all append members and final padding.
pub(crate) struct Document {
    pub(crate) manifest: Vec<u8>,
    pub(crate) presence: Vec<u8>,
    pub(crate) recovery: Vec<u8>,
    pub(crate) channels: Vec<Vec<u32>>,
    pub(crate) tail: Vec<u8>,
    pub(crate) first: State,
    pub(crate) origin: Origin,
}

impl Document {
    pub(crate) fn logical_bytes(&self) -> Result<Vec<u8>> {
        Layout::parse(&self.manifest, &self.presence)?.logical(&self.recovery, &self.channels)
    }

    pub(crate) fn present(&self) -> Result<State> {
        Layout::parse(&self.manifest, &self.presence)?.present(&self.channels)
    }

    /// The intake rule is external. Never reinterpret an imported baseline.
    pub(crate) fn recorded(&self) -> Result<&State> {
        if self.origin != Origin::Recorded {
            return err("no verified recording in this layer");
        }
        Ok(&self.first)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Parts {
    pub(crate) manifest: Descriptor,
    pub(crate) presence: Descriptor,
    pub(crate) first: Descriptor,
    pub(crate) preview: Descriptor,
    pub(crate) exact: Descriptor,
    pub(crate) plates: Descriptor,
    pub(crate) analog: Descriptor,
    pub(crate) recovery: Descriptor,
    pub(crate) first_points: Descriptor,
}

impl Parts {
    fn each(&self) -> [&Descriptor; COUNT] {
        [
            &self.manifest,
            &self.presence,
            &self.first,
            &self.preview,
            &self.exact,
            &self.plates,
            &self.analog,
            &self.recovery,
            &self.first_points,
        ]
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCatalog {
    takm: u32,
    profile: String,
    origin: u8,
    first_points_origin: Option<u8>,
    parts: Parts,
    tar_comment_header: String,
    tar_comment_size: usize,
}

#[derive(Serialize)]
pub(crate) struct Catalog {
    takm: u32,
    profile: String,
    pub(crate) origin: u8,
    pub(crate) first_points_origin: u8,
    pub(crate) parts: Parts,
    pub(crate) tar_comment_header: String,
    pub(crate) tar_comment_size: usize,
}

fn lower_hex_digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn parse_catalog_with(raw: &[u8], prototype: bool) -> Result<Catalog> {
    if raw.len() > CATALOG {
        return err("TAKM2 compact catalog is too large");
    }
    let parsed: RawCatalog = serde_json::from_slice(raw).map_err(|e| TakError(e.to_string()))?;
    if parsed.takm != 2 || parsed.profile != PROFILE {
        return err("unknown compact profile");
    }
    let first_points_origin = match parsed.first_points_origin {
        Some(value) => value,
        None if prototype => parsed.origin,
        None => return err("TAKM2 compact catalog lacks first_points_origin"),
    };
    if !matches!(parsed.origin, 1 | 2) {
        return err("invalid compact origin");
    }
    if first_points_origin != parsed.origin {
        return err("compact catalog origin mismatch");
    }
    for (i, Descriptor(tag, packed, expanded, digest)) in
        parsed.parts.each().into_iter().enumerate()
    {
        let valid = tag == TAGS[i]
            || (i == 3 && tag == "axis")
            || (i == 4 && matches!(tag.as_bytes(), [b'd' | b'g', b'1'..=b'6']));
        if !valid
            || *packed > LIMIT
            || *expanded > LIMIT
            || (tag != "zstd" && *expanded != 0)
            || !lower_hex_digest(digest)
        {
            return err(format!("invalid descriptor or digest at slice {i}"));
        }
    }
    Ok(Catalog {
        takm: parsed.takm,
        profile: parsed.profile,
        origin: parsed.origin,
        first_points_origin,
        parts: parsed.parts,
        tar_comment_header: parsed.tar_comment_header,
        tar_comment_size: parsed.tar_comment_size,
    })
}

/// Strictly parse a compact catalog from its raw `takm.json` member bytes.
pub(crate) fn parse_catalog(raw: &[u8]) -> Result<Catalog> {
    parse_catalog_with(raw, false)
}

fn sha(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

fn entry<'a>(src: &mut &'a [u8], maximum: usize) -> Result<(String, &'a [u8])> {
    let head: &[u8; v2::BLOCK] = src
        .get(..v2::BLOCK)
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| TakError("short USTAR header".into()))?;
    let (name, extent) = v2::tar_header(head, 0, src.len() as u64)?;
    if extent.size > maximum as u64 {
        return err("member size limit");
    }
    let size = extent.size as usize;
    let padded = extent.next as usize;
    let data_at = extent.header as usize + v2::BLOCK;
    let data_end = data_at
        .checked_add(size)
        .ok_or_else(|| TakError("truncated USTAR".into()))?;
    if data_end > padded {
        return err("truncated USTAR");
    }
    let payload = &src[data_at..data_end];
    if src[data_end..padded].iter().any(|&x| x != 0) {
        return err("nonzero padding");
    }
    *src = &src[padded..];
    Ok((name, payload))
}

fn named<'a>(src: &mut &'a [u8], name: &str, max: usize) -> Result<&'a [u8]> {
    let (found, payload) = entry(src, max)?;
    if found != name {
        return err(format!("expected {name}"));
    }
    Ok(payload)
}

fn event_ordinal(name: &str, payload: &[u8]) -> Option<u64> {
    let (ordinal, digest) = name.strip_prefix("comments/")?.strip_suffix(".csv")?.split_once('-')?;
    if ordinal.len() != 16 || !ordinal.bytes().all(|b| b.is_ascii_digit()) || digest != sha(payload) {
        return None;
    }
    ordinal.parse().ok()
}

fn journal(mut tail: &[u8]) -> Result<usize> {
    if tail.len() > JOURNAL {
        return err("invalid journal extent");
    }
    let n = named(&mut tail, "comments.csv", JOURNAL)?.len();
    let mut ordinal = 1u64;
    loop {
        if tail.iter().all(|&b| b == 0) {
            break;
        }
        let mut candidate = tail;
        let parsed = entry(&mut candidate, JOURNAL)
            .ok()
            .and_then(|(name, payload)| event_ordinal(&name, payload));
        match parsed {
            Some(number) => {
                if number != ordinal {
                    return err("TAKM2 Comment member ordinal is out of sequence");
                }
                ordinal += 1;
                tail = candidate;
            }
            None => {
                // A valid later member establishes corruption before the final append.
                let later = (v2::BLOCK..tail.len()).step_by(v2::BLOCK).any(|offset| {
                    let mut probe = &tail[offset..];
                    entry(&mut probe, JOURNAL)
                        .is_ok_and(|(name, payload)| event_ordinal(&name, payload).is_some())
                });
                if later {
                    return err("TAKM2 Comment damage precedes a later committed member");
                }
                break;
            }
        }
    }
    Ok(n)
}

fn check_state(layout: &Layout, p: &State, f: &State, origin: Origin) -> Result<()> {
    if !matches!(origin, Origin::Recorded | Origin::Imported) {
        return err("unknown origin");
    }
    if layout.storage_only() {
        if origin != Origin::Imported || fingerprint(f)? != fingerprint(p)? {
            return err("zero UID is storage only");
        }
    } else {
        for state in [p, f] {
            let mut used = HashSet::new();
            used.try_reserve(state.tracks.len())
                .map_err(|e| TakError(e.to_string()))?;
            for id in state.tracks.iter().filter_map(|t| t.uid) {
                if id == [0; 16] || !used.insert(id) {
                    return err("invalid or repeated marker UID");
                }
            }
        }
    }
    Ok(())
}

fn expand(raw: &[u8], len: usize) -> Result<Vec<u8>> {
    unpack_zstd(raw, Some(len), len)
}

/// Strictly verify the whole file, including both seals, all nine slices,
/// every member of the original journal and both in-memory marker states.
pub(crate) fn decode(data: &[u8]) -> Result<Document> {
    decode_with(data, false)
}

#[cfg(test)]
pub(crate) fn decode_prototype(data: &[u8]) -> Result<Document> {
    decode_with(data, true)
}

fn decode_with(data: &[u8], prototype: bool) -> Result<Document> {
    if data.len() > 2 * LIMIT {
        return err("archive too large");
    }
    let mut tail = data;
    let cat = parse_catalog_with(named(&mut tail, "takm.json", CATALOG)?, prototype)?;
    let origin = match cat.origin {
        1 => Origin::Recorded,
        2 => Origin::Imported,
        _ => return err("invalid compact origin"),
    };
    let mut body = named(&mut tail, "compact.bin", LIMIT)?;
    let fixed = data.len() - tail.len();
    let seal = named(&mut tail, "seal.sha256", 32)?;
    if fixed > LIMIT
        || seal != Sha256::digest(&data[..fixed]).as_slice()
        || cat.tar_comment_header != format!("{:012}", data.len() - tail.len())
        || cat.tar_comment_size != journal(tail)?
    {
        return err("compact seal or journal framing");
    }
    let p = cat.parts;
    let fields = p.each();
    let mut raw = [&[][..]; COUNT];
    for (i, Descriptor(_, n, _, h)) in fields.iter().enumerate() {
        let (part, next) = body
            .split_at_checked(*n)
            .ok_or_else(|| TakError("slice range exceeds bundle".into()))?;
        if *h != sha(part) {
            return err(format!("invalid descriptor or digest at slice {i}"));
        }
        raw[i] = part;
        body = next;
    }
    if !body.is_empty() || raw[8].get(10) != Some(&cat.origin) {
        return err("unexpected compact bytes or origin mismatch");
    }
    if raw[8].get(10) != Some(&cat.first_points_origin) {
        return err("compact catalog origin mismatch");
    }
    let manifest = expand(raw[0], fields[0].2)?;
    let presence = expand(raw[1], fields[1].2)?;
    let layout = Layout::parse(&manifest, &presence)?;
    let mut channels =
        spatial::decode(&layout, raw[2], &fields[3].0, raw[3], &fields[4].0, raw[4])?;
    let current = layout.present(&channels)?;
    let first = first::decode(raw[8], &current)?;
    check_state(&layout, &current, &first, origin)?;
    if layout.storage_only() && raw[8].get(9) != Some(&0) {
        return err("expected storage-only snapshot");
    }
    for (role, part) in [("plates", raw[5]), ("analog", raw[6])] {
        let ids = indices(&layout, role);
        let specs: Vec<_> = ids.iter().map(|&i| layout.specs[i]).collect();
        let values = devices::decode(role, &specs, part, 1)?;
        let mut words = values.as_slice();
        for (&i, &(width, n)) in ids.iter().zip(&specs) {
            let count = width
                .checked_mul(n)
                .ok_or_else(|| TakError("wrong device length".into()))?;
            let (lane, rest) = words
                .split_at_checked(count)
                .ok_or_else(|| TakError("wrong device length".into()))?;
            channels[i] = lane.to_vec();
            words = rest;
        }
        if !words.is_empty() {
            return err("trailing device words");
        }
    }
    let recovery = expand(raw[7], fields[7].2)?;
    layout.logical(&recovery, &channels)?;
    Ok(Document {
        manifest,
        presence,
        recovery,
        channels,
        tail: tail.to_vec(),
        first,
        origin,
    })
}

fn indices(layout: &Layout, role: &str) -> Vec<usize> {
    layout
        .roles
        .iter()
        .enumerate()
        .filter_map(|(i, r)| (r == role).then_some(i))
        .collect()
}

fn compress(data: &[u8]) -> Result<Vec<u8>> {
    let make = |level| -> Result<Vec<u8>> {
        let mut enc = zstd::bulk::Compressor::new(level).map_err(|e| TakError(e.to_string()))?;
        enc.include_checksum(true)
            .map_err(|e| TakError(e.to_string()))?;
        enc.compress(data).map_err(|e| TakError(e.to_string()))
    };
    let low = make(3)?;
    let high = make(19)?;
    Ok(if high.len() < low.len() { high } else { low })
}

/// Complete archive bytes and the seal header offset used by Comment labels.
pub(crate) struct Encoded {
    pub(crate) bytes: Vec<u8>,
    pub(crate) fixed_identity: u64,
}

/// Packed slices and a pre-encoded first-points member reused by a save.
#[derive(Default)]
pub(crate) struct Reuse<'a> {
    pub(crate) first_points: Option<&'a [u8]>,
    pub(crate) plates: Option<&'a [u8]>,
    pub(crate) analog: Option<&'a [u8]>,
    pub(crate) presence: Option<&'a [u8]>,
    pub(crate) first: Option<&'a [u8]>,
    pub(crate) preview: Option<(&'a str, &'a [u8])>,
    pub(crate) exact: Option<(&'a str, &'a [u8])>,
}

/// Write from supplied logical ingredients. Without reuse every payload is
/// compressed again from the decoded channels and first state.
pub(crate) fn encode(doc: &Document) -> Result<Vec<u8>> {
    encode_with(doc, &Reuse::default()).map(|encoded| encoded.bytes)
}

pub(crate) fn encode_with(doc: &Document, reuse: &Reuse<'_>) -> Result<Encoded> {
    let layout = Layout::parse(&doc.manifest, &doc.presence)?;
    layout.logical(&doc.recovery, &doc.channels)?;
    let current = layout.present(&doc.channels)?;
    check_state(&layout, &current, &doc.first, doc.origin)?;
    let base = journal(&doc.tail)?;
    let (initial, preview_tag, preview, exact_tag, exact): (Vec<u8>, String, Vec<u8>, String, Vec<u8>) =
        match (reuse.first, reuse.preview, reuse.exact) {
            (Some(first), Some((preview_tag, preview)), Some((exact_tag, exact))) => {
                let tag_ok = |tag: &str, preview: bool| {
                    if preview {
                        tag == "pco" || tag == "axis"
                    } else {
                        tag == "pco" || matches!(tag.as_bytes(), [b'd' | b'g', b'1'..=b'6'])
                    }
                };
                if !tag_ok(preview_tag, true) || !tag_ok(exact_tag, false) {
                    return err("invalid reused spatial tag");
                }
                (first.to_vec(), preview_tag.to_owned(), preview.to_vec(), exact_tag.to_owned(), exact.to_vec())
            }
            (None, None, None) => spatial::encode(&layout, &doc.channels)?,
            _ => return err("incomplete spatial reuse"),
        };
    let presence = match reuse.presence {
        Some(bytes) => {
            if unpack_zstd(bytes, Some(doc.presence.len()), LIMIT)? != doc.presence {
                return err("reused presence differs from the document");
            }
            bytes.to_vec()
        }
        None => compress(&doc.presence)?,
    };
    let device = |role: &str, reused: Option<&[u8]>| -> Result<Vec<u8>> {
        if let Some(bytes) = reused {
            return Ok(bytes.to_vec());
        }
        let ids = indices(&layout, role);
        let specs: Vec<_> = ids.iter().map(|&i| layout.specs[i]).collect();
        let rows: Vec<_> = ids.iter().map(|&i| doc.channels[i].clone()).collect();
        devices::encode(role, &rows, &specs)
    };
    let layer = match reuse.first_points {
        Some(bytes) => {
            let origin = match bytes.get(10).copied() {
                Some(1) => Origin::Recorded,
                Some(2) => Origin::Imported,
                _ => return err("invalid first-point member"),
            };
            if origin != doc.origin {
                return err("first-point origin changed");
            }
            let first = first::decode(bytes, &current)?;
            if first::fingerprint(&first)? != first::fingerprint(&doc.first)? {
                return err("first-point fingerprint changed");
            }
            bytes.to_vec()
        }
        None => first::encode(&doc.first, &current, doc.origin)?,
    };
    let mut tags = TAGS;
    tags[3] = &preview_tag;
    tags[4] = &exact_tag;
    let raw = [
        compress(&doc.manifest)?,
        presence,
        initial,
        preview,
        exact,
        device("plates", reuse.plates)?,
        device("analog", reuse.analog)?,
        compress(&doc.recovery)?,
        layer,
    ];
    let expanded = [
        doc.manifest.len(),
        doc.presence.len(),
        0,
        0,
        0,
        0,
        0,
        doc.recovery.len(),
        0,
    ];
    let desc = |i: usize| Descriptor(tags[i].to_owned(), raw[i].len(), expanded[i], sha(&raw[i]));
    let parts = Parts {
        manifest: desc(0),
        presence: desc(1),
        first: desc(2),
        preview: desc(3),
        exact: desc(4),
        plates: desc(5),
        analog: desc(6),
        recovery: desc(7),
        first_points: desc(8),
    };
    let mut cat = Catalog {
        takm: 2,
        profile: PROFILE.into(),
        origin: doc.origin as u8,
        first_points_origin: doc.origin as u8,
        parts,
        tar_comment_header: "000000000000".into(),
        tar_comment_size: base,
    };
    let packed = raw
        .iter()
        .try_fold(0usize, |s, p| {
            s.checked_add(p.len()).filter(|n| *n <= LIMIT)
        })
        .ok_or_else(|| TakError("oversize compact data".into()))?;
    let size = serde_json::to_vec(&cat)
        .map_err(|e| TakError(e.to_string()))?
        .len();
    let fixed = v2_write::span(size)
        .checked_add(v2_write::span(packed))
        .ok_or_else(|| TakError("oversize compact profile".into()))?;
    if fixed > LIMIT || size > CATALOG {
        return err("oversize compact profile");
    }
    cat.tar_comment_header = format!("{:012}", fixed + 1024);
    let catalog = serde_json::to_vec(&cat).map_err(|e| TakError(e.to_string()))?;
    if catalog.len() != size {
        return err("unstable compact header");
    }
    let mut bundle = buffer(packed)?;
    for part in &raw {
        bundle.extend_from_slice(part);
    }
    let total = fixed
        .checked_add(1024)
        .and_then(|v| v.checked_add(doc.tail.len()))
        .ok_or_else(|| TakError("oversize compact profile".into()))?;
    let mut out = buffer(total)?;
    v2_write::member(&mut out, "takm.json", &catalog)?;
    v2_write::member(&mut out, "compact.bin", &bundle)?;
    if out.len() != fixed {
        return err("unstable compact header");
    }
    let seal = Sha256::digest(&out);
    v2_write::member(&mut out, "seal.sha256", &seal)?;
    out.extend_from_slice(&doc.tail);
    Ok(Encoded { bytes: out, fixed_identity: fixed as u64 })
}

#[cfg(test)]
mod tests {
    use super::super::plate;
    use super::*;
    use super::first::Track;
    use base64::{engine::general_purpose::STANDARD, Engine};
    use serde_json::json;

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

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

    fn marker_node(uid: [u8; 16], name: &str) -> Vec<u8> {
        let mut v = b"\x06\0Marker".to_vec();
        let props = json!({"properties": [{"name": "NodeName", "value": name}]});
        v.extend(text(&props.to_string()));
        let mut tail = [0u8; 68];
        tail[16..19].copy_from_slice(&[0x4b, 0x7d, 5]);
        tail[19..35].copy_from_slice(&uid);
        tail[35] = 6;
        tail[36..40].copy_from_slice(&0.01f32.to_le_bytes());
        v.extend(tail);
        v
    }

    fn device_node(uid: [u8; 16], plate: bool) -> Vec<u8> {
        let class = b"class MoCapCore::cDeviceNode<float,16>";
        let mut v = (class.len() as u16).to_le_bytes().to_vec();
        v.extend_from_slice(class);
        let mut props = vec![json!({"name": "DeviceNode_DeviceType", "value": if plate { 2 } else { 1 }})];
        if plate {
            props.push(json!({"name": "DeviceNode_Corner0", "value": 1}));
        }
        v.extend(text(&json!({"properties": props}).to_string()));
        let mut tail = [0u8; 68];
        tail[16..19].copy_from_slice(&[0x4b, 0x7d, 5]);
        tail[19..35].copy_from_slice(&uid);
        tail[35] = 6;
        tail[36..40].copy_from_slice(&0.01f32.to_le_bytes());
        v.extend(tail);
        v
    }

    fn channel_head(kind: &str, name: &str, uid: [u8; 16], rows: u32) -> Vec<u8> {
        let dim = match kind {
            "FloatChannel" => 1,
            "Vector3fChannel" => 3,
            "QuaternionChannel" => 4,
            "Float16Channel" => 16,
            _ => panic!("unknown test channel kind"),
        };
        let mut v = (kind.len() as u16).to_le_bytes().to_vec();
        v.extend_from_slice(kind.as_bytes());
        v.push(4);
        v.extend(text(name));
        v.extend_from_slice(&uid);
        v.extend(vec![0u8; 4 * dim]);
        v.extend_from_slice(&rows.to_le_bytes());
        v
    }

    fn kind_for(width: usize) -> &'static str {
        match width {
            2 => "FloatChannel",
            4 => "Vector3fChannel",
            5 => "QuaternionChannel",
            17 => "Float16Channel",
            _ => panic!("unsupported test channel width"),
        }
    }

    fn metadata_bytes(start: u32, stop: u32, rate: f64) -> Vec<u8> {
        let xml = format!(
            "<properties><property name=\"StartFrame\" value=\"{start}\"/><property name=\"EndFrame\" value=\"{stop}\"/><property name=\"FrameRate\" value=\"{rate}\"/></properties>"
        );
        let mut v = vec![0x61, 0x0c, 0xc9, 0x70, 5];
        v.extend(text(&xml));
        v
    }

    fn run_bytes(frames: &[u32]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < frames.len() {
            let start = frames[i];
            let mut n = 1u32;
            while i + 1 < frames.len() && frames[i + 1] == start + n {
                i += 1;
                n += 1;
            }
            out.extend_from_slice(&start.to_le_bytes());
            out.extend_from_slice(&n.to_le_bytes());
            i += 1;
        }
        out
    }

    fn tail_bytes(base: &[u8], appends: &[&[u8]]) -> Vec<u8> {
        let mut tail = Vec::new();
        v2_write::member(&mut tail, "comments.csv", base).unwrap();
        for (i, payload) in appends.iter().enumerate() {
            let name = format!("comments/{:016}-{:x}.csv", i + 1, Sha256::digest(payload));
            v2_write::member(&mut tail, &name, payload).unwrap();
        }
        tail.extend_from_slice(&[0u8; 1024]);
        tail
    }

    fn states_equal(a: &State, b: &State) -> bool {
        a.start == b.start
            && a.stop == b.stop
            && a.rate.to_bits() == b.rate.to_bits()
            && a.tracks.len() == b.tracks.len()
            && a.tracks.iter().zip(&b.tracks).all(|(x, y)| {
                x.uid == y.uid
                    && x.number == y.number
                    && x.frames == y.frames
                    && x.xyz.len() == y.xyz.len()
                    && x.xyz
                        .iter()
                        .zip(&y.xyz)
                        .all(|(p, q)| p.map(f32::to_bits) == q.map(f32::to_bits))
            })
    }

    struct MarkerSpec {
        uid: [u8; 16],
        name: String,
        frames: Vec<u32>,
        xyz: Vec<[u32; 3]>,
    }

    struct AnalogChannel {
        name: String,
        width: usize,
        words: Vec<u32>,
    }

    struct AnalogDevice {
        uid: [u8; 16],
        plate: bool,
        channels: Vec<AnalogChannel>,
    }

    struct TakeSpec {
        start: u32,
        stop: u32,
        rate: f64,
        markers: Vec<MarkerSpec>,
        devices: Vec<AnalogDevice>,
    }

    fn build(
        spec: &TakeSpec,
        first: State,
        origin: Origin,
        base: &[u8],
        appends: &[&[u8]],
    ) -> Document {
        let first_frame = spec
            .markers
            .iter()
            .filter_map(|m| m.frames.first().copied())
            .min()
            .unwrap_or(spec.start);
        let mut nodes = Vec::new();
        let mut info_records = Vec::new();
        let mut heads = Vec::new();
        let mut channels = Vec::new();
        let mut spatial_frames = Vec::new();
        for m in &spec.markers {
            nodes.extend(marker_node(m.uid, &m.name));
            let rows = m.frames.len();
            info_records.push(json!([4usize, rows, "spatial", true]));
            heads.push(channel_head("Vector3fChannel", "Translation", m.uid, rows as u32));
            let mut words = Vec::with_capacity(rows * 4);
            for (&frame, xyz) in m.frames.iter().zip(&m.xyz) {
                words.push(frame);
                words.extend_from_slice(xyz);
            }
            channels.push(words);
            spatial_frames.push(m.frames.clone());
        }
        for d in &spec.devices {
            nodes.extend(device_node(d.uid, d.plate));
            let role = if d.plate { "plates" } else { "analog" };
            for c in &d.channels {
                let rows = c.words.len() / c.width;
                assert_eq!(rows * c.width, c.words.len());
                info_records.push(json!([c.width, rows, role, false]));
                heads.push(channel_head(kind_for(c.width), &c.name, d.uid, rows as u32));
                channels.push(c.words.clone());
            }
        }
        let meta = metadata_bytes(spec.start, spec.stop, spec.rate);
        let mut prefix = [0xf3u8, 0x0a, 0x39, 0x4c, 2, 0, 0, 0, 0, 0].to_vec();
        prefix[6..].copy_from_slice(&(info_records.len() as u32).to_le_bytes());
        let info = json!({
            "start": spec.start,
            "stop": spec.stop,
            "first": first_frame,
            "preview_stride": 8,
            "records": info_records,
            "stream_ids": [0, 1, 2],
            "streams": 4,
        });
        let head_refs: Vec<&[u8]> = heads.iter().map(|h| h.as_slice()).collect();
        let info = info.to_string();
        let manifest = pack(&[
            info.as_bytes(),
            &nodes,
            &meta,
            &prefix,
            &pack(&head_refs),
        ]);
        let runs: Vec<Vec<u8>> = spatial_frames.iter().map(|f| run_bytes(f)).collect();
        let run_refs: Vec<&[u8]> = runs.iter().map(|r| r.as_slice()).collect();
        let presence = pack(&run_refs);
        let mut channel_data = prefix;
        for (head, words) in heads.iter().zip(&channels) {
            channel_data.extend_from_slice(head);
            for &word in words {
                channel_data.extend_from_slice(&word.to_le_bytes());
            }
        }
        let opaque = b"\x00\xfe\x00\x01";
        let names = ["Nodes.dat", "MetaData.dat", "Channels.dat", "Other.dat"];
        let payloads: [&[u8]; 4] = [&nodes, &meta, &channel_data, opaque];
        let order = [3usize, 2, 1, 0];
        let gaps: [&[u8]; 5] = [b"x", b"", b"yy", b"", b"z"];
        let mut body = vec![0u8; 64];
        body[..12].copy_from_slice(b"TAKM-2\r\n\x01\0\0\0");
        let mut rows = vec![json!(null); 4];
        for (idx, gap) in order.into_iter().zip(gaps[..4].iter().copied()) {
            body.extend_from_slice(gap);
            rows[idx] = json!({
                "name": names[idx], "index": idx,
                "offset": body.len(), "size": payloads[idx].len()
            });
            body.extend_from_slice(payloads[idx]);
        }
        body.extend_from_slice(gaps[4]);
        let table_at = body.len();
        let table = json!({"streams": rows}).to_string();
        let fixed = table_at + table.len();
        for (i, n) in [table_at, table.len(), fixed].into_iter().enumerate() {
            body[16 + i * 8..24 + i * 8].copy_from_slice(&(n as u64).to_le_bytes());
        }
        body.extend_from_slice(table.as_bytes());
        let seal = Sha256::digest(&body);
        let recovery = pack(&[&body[..64], table.as_bytes(), &seal, &pack(&gaps), opaque]);
        Document {
            manifest,
            presence,
            recovery,
            channels,
            tail: tail_bytes(base, appends),
            first,
            origin,
        }
    }

    fn present_state(doc: &Document) -> State {
        doc.present().unwrap()
    }

    fn split_archive(bytes: &[u8]) -> (Vec<u8>, serde_json::Value, Vec<u8>, usize) {
        let mut tail = bytes;
        let cat: serde_json::Value =
            serde_json::from_slice(named(&mut tail, "takm.json", CATALOG).unwrap()).unwrap();
        let body = named(&mut tail, "compact.bin", LIMIT).unwrap().to_vec();
        let _ = named(&mut tail, "seal.sha256", 32).unwrap();
        let tail_start = bytes.len() - tail.len();
        let comment_size = journal(&bytes[tail_start..]).unwrap();
        (body, cat["parts"].clone(), bytes[tail_start..].to_vec(), comment_size)
    }

    fn reframe(
        body: &[u8],
        parts: &serde_json::Value,
        tail: &[u8],
        comment_size: usize,
        origin: u8,
        first_points_origin: Option<u8>,
    ) -> Vec<u8> {
        let mut cat = json!({
            "takm": 2,
            "profile": PROFILE,
            "origin": origin,
            "parts": parts,
            "tar_comment_header": "000000000000",
            "tar_comment_size": comment_size,
        });
        if let Some(repeated) = first_points_origin {
            cat["first_points_origin"] = json!(repeated);
        }
        let placeholder = serde_json::to_vec(&cat).unwrap();
        let fixed = v2_write::span(placeholder.len()) + v2_write::span(body.len());
        cat["tar_comment_header"] = json!(format!("{:012}", fixed + 1024));
        let catalog = serde_json::to_vec(&cat).unwrap();
        assert_eq!(catalog.len(), placeholder.len());
        let mut out = Vec::new();
        v2_write::member(&mut out, "takm.json", &catalog).unwrap();
        v2_write::member(&mut out, "compact.bin", body).unwrap();
        assert_eq!(out.len(), fixed);
        let seal = Sha256::digest(&out);
        v2_write::member(&mut out, "seal.sha256", &seal).unwrap();
        out.extend_from_slice(tail);
        out
    }

    fn archive_extents(bytes: &[u8], parts: &serde_json::Value) -> Vec<(String, usize, usize)> {
        let mut tail = bytes;
        let _ = named(&mut tail, "takm.json", CATALOG).unwrap();
        let body_start = bytes.len() - tail.len() + v2::BLOCK;
        let body = named(&mut tail, "compact.bin", LIMIT).unwrap();
        let keys = [
            "manifest", "presence", "first", "preview", "exact", "plates", "analog",
            "recovery", "first_points",
        ];
        let mut at = 0;
        let mut out = Vec::new();
        for key in keys {
            let n = parts[key][1].as_u64().unwrap() as usize;
            out.push((key.to_owned(), body_start + at, n));
            at += n;
        }
        assert_eq!(at, body.len());
        out
    }

    #[test]
    fn archive_vector_read_and_rewrite() {
        let vector: serde_json::Value =
            serde_json::from_str(include_str!("../../../tests/data/compact/archive.json"))
                .unwrap();
        let bytes = STANDARD
            .decode(vector["archive_b64"].as_str().unwrap())
            .unwrap();
        assert_eq!(
            format!("{:x}", Sha256::digest(&bytes)),
            vector["archive_sha256"].as_str().unwrap()
        );
        let doc = decode_prototype(&bytes).unwrap();
        assert_eq!(doc.origin, Origin::Recorded);
        assert!(doc.recorded().is_ok());
        let present = doc.present().unwrap();
        let rows = vector["rows_frame_xyz_u32"].as_array().unwrap();
        assert_eq!(present.tracks.len(), 1);
        assert_eq!(present.tracks[0].frames.len(), rows.len());
        for (i, row) in rows.iter().enumerate() {
            let row = row.as_array().unwrap();
            let words: Vec<u32> = row.iter().map(|v| v.as_u64().unwrap() as u32).collect();
            assert_eq!(present.tracks[0].frames[i], words[0]);
            assert_eq!(
                present.tracks[0].xyz[i].map(f32::to_bits),
                [words[1], words[2], words[3]]
            );
        }
        assert_eq!(
            hex(&fingerprint(&doc.first).unwrap()),
            vector["first_sha256"].as_str().unwrap()
        );
        assert_eq!(
            hex(&fingerprint(&present).unwrap()),
            vector["present_sha256"].as_str().unwrap()
        );
        let logical = doc.logical_bytes().unwrap();
        assert_eq!(
            format!("{:x}", Sha256::digest(&logical)),
            vector["logical_sha256"].as_str().unwrap()
        );
        let written = encode(&doc).unwrap();
        let mut t = written.as_slice();
        let cat: serde_json::Value =
            serde_json::from_slice(named(&mut t, "takm.json", CATALOG).unwrap()).unwrap();
        assert_eq!(cat["origin"].as_u64(), Some(1));
        assert_eq!(cat["first_points_origin"].as_u64(), Some(1));
        let again = decode(&written).unwrap();
        assert_eq!(again.logical_bytes().unwrap(), logical);
        assert!(states_equal(&again.first, &doc.first));
        assert!(states_equal(&again.present().unwrap(), &present));
        assert_eq!(again.tail, doc.tail);

        let (body, parts, tail, comment_size) = split_archive(&bytes);
        for (key, at, n) in archive_extents(&bytes, &parts) {
            if n == 0 {
                continue;
            }
            let mut damaged = bytes.clone();
            damaged[at + n / 2] ^= 1;
            assert!(decode(&damaged).is_err(), "accepted damaged {key}");
        }
        let tail_start = bytes.len() - tail.len();
        assert!(decode(&bytes[..tail_start - 1]).is_err());
        assert!(decode(&reframe(&body, &parts, &tail, comment_size, 1, Some(1))).is_ok());
        assert!(decode(&reframe(&body, &parts, &tail, comment_size, 1, None)).is_err());
        assert!(decode_prototype(&reframe(&body, &parts, &tail, comment_size, 1, None)).is_ok());
        assert!(decode(&reframe(&body, &parts, &tail, comment_size, 1, Some(2))).is_err());
        assert!(decode(&reframe(&body, &parts, &tail, comment_size, 2, Some(2))).is_err());
        assert!(decode(&reframe(&body, &parts, &tail, comment_size, 2, None)).is_err());
        assert!(decode(&reframe(&body, &parts, &tail, comment_size, 2, Some(1))).is_err());
        assert!(decode(&reframe(&body, &parts, &tail, comment_size, 3, Some(3))).is_err());
    }

    fn small_take() -> (TakeSpec, State) {
        let xyz = vec![
            [0u32, 0x8000_0000, 0],
            [0x3f80_0000, 0x7fc0_0001, 0xff80_0001],
            [1, 0x8000_0001, 0x7f7f_ffff],
            [0x4000_0000, 0, 0x8000_0000],
        ];
        let frames = vec![1, 2, 5, 9];
        let spec = TakeSpec {
            start: 0,
            stop: 10,
            rate: 100.0,
            markers: vec![MarkerSpec {
                uid: [1; 16],
                name: "Unlabeled 5".into(),
                frames: frames.clone(),
                xyz: xyz.clone(),
            }],
            devices: vec![],
        };
        let first = State {
            start: spec.start,
            stop: spec.stop,
            rate: spec.rate,
            tracks: vec![Track {
                uid: Some([1; 16]),
                number: Some(5),
                frames,
                xyz: xyz.iter().map(|row| row.map(f32::from_bits)).collect(),
            }],
        };
        (spec, first)
    }

    #[test]
    fn small_archive_flip_and_cut() {
        let (spec, first) = small_take();
        let doc = build(&spec, first, Origin::Recorded, b"time,kind\r\n", &[b"@AR1,row\r\n"]);
        let present = present_state(&doc);
        let logical = doc.logical_bytes().unwrap();
        let archive = encode(&doc).unwrap();
        let decoded = decode(&archive).unwrap();
        assert_eq!(decoded.logical_bytes().unwrap(), logical);
        assert!(states_equal(&decoded.first, &doc.first));
        assert!(states_equal(&decoded.present().unwrap(), &present));
        let (_, parts, _, _) = split_archive(&archive);
        assert_eq!(parts["plates"][1].as_u64(), Some(0));
        assert_eq!(parts["analog"][1].as_u64(), Some(0));
        for i in 0..archive.len() {
            let mut bad = archive.clone();
            bad[i] ^= 1;
            if let Ok(other) = decode(&bad) {
                assert_eq!(other.logical_bytes().unwrap(), logical);
                assert!(states_equal(&other.first, &doc.first));
                assert!(states_equal(&other.present().unwrap(), &present));
            }
        }
        for cut in 0..archive.len() {
            if let Ok(other) = decode(&archive[..cut]) {
                assert_eq!(other.logical_bytes().unwrap(), logical);
                assert!(states_equal(&other.first, &doc.first));
                assert!(states_equal(&other.present().unwrap(), &present));
            }
        }
    }

    fn channel_words(rows: &[[u32; 6]]) -> Vec<AnalogChannel> {
        (0..6)
            .map(|j| {
                let mut words = Vec::with_capacity(rows.len() * 2);
                for (i, row) in rows.iter().enumerate() {
                    words.push(i as u32);
                    words.push(row[j]);
                }
                AnalogChannel {
                    name: format!("AnalogChannel{j}"),
                    width: 2,
                    words,
                }
            })
            .collect()
    }

    #[test]
    fn devices_edge_points_and_plate_families() {
        let six = plate::six_count_rows(64);
        let eight = plate::eight_count_rows(64, false);
        let conflict = plate::eight_count_rows(64, true);
        assert!(matches!(plate::pack(&six).unwrap().unwrap().0, 3 | 6));
        assert_eq!(plate::pack(&eight).unwrap().unwrap().0, 5);
        assert_eq!(plate::pack(&conflict).unwrap().unwrap().0, 4);
        let m1_frames = vec![1, 3, 4, 8, 9, 20];
        let m1_xyz = vec![
            [0u32, 0x8000_0000, 0],
            [0x7fc0_4321, 0xff80_0001, 0x8000_0000],
            [0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
            [0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
            [0x8000_0000, 0, 0x8000_0000],
            [0x7f7f_ffff, 0x0080_0000, 0x807f_ffff],
        ];
        let m3_frames = vec![4, 8, 10];
        let m3_xyz = vec![
            [0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
            [0x3f80_0000, 0x3f80_0000, 0x3f80_0000],
            [0x4040_0000, 0xbf80_0000, 0],
        ];
        let m4_frames = vec![2, 15];
        let m4_xyz = vec![[0x3e80_0000, 0xbf00_0000, 0x3f00_0000], [0, 0x8000_0000, 1]];
        let mut varying = [0u32; 4];
        varying[0] = 1;
        varying[1] = 2;
        varying[2] = 3;
        varying[3] = 4;
        let mut wide_words = Vec::new();
        for (row, &vary) in varying.iter().enumerate() {
            wide_words.push(row as u32);
            wide_words.push(vary);
            wide_words.push(0x8000_0000);
            wide_words.push(0x7fc0_0001);
            wide_words.extend(0..13u32);
        }
        let spec = TakeSpec {
            start: 0,
            stop: 20,
            rate: 119.88,
            markers: vec![
                MarkerSpec {
                    uid: [1; 16],
                    name: "Unlabeled 3".into(),
                    frames: m1_frames.clone(),
                    xyz: m1_xyz.clone(),
                },
                MarkerSpec {
                    uid: [2; 16],
                    name: "Unlabeled 0".into(),
                    frames: vec![],
                    xyz: vec![],
                },
                MarkerSpec {
                    uid: [3; 16],
                    name: "Marker A".into(),
                    frames: m3_frames.clone(),
                    xyz: m3_xyz.clone(),
                },
                MarkerSpec {
                    uid: [4; 16],
                    name: "Unlabeled 7".into(),
                    frames: m4_frames.clone(),
                    xyz: m4_xyz.clone(),
                },
            ],
            devices: vec![
                AnalogDevice {
                    uid: [0x11; 16],
                    plate: true,
                    channels: channel_words(&six),
                },
                AnalogDevice {
                    uid: [0x22; 16],
                    plate: true,
                    channels: channel_words(&eight),
                },
                AnalogDevice {
                    uid: [0x33; 16],
                    plate: true,
                    channels: channel_words(&conflict),
                },
                AnalogDevice {
                    uid: [0x44; 16],
                    plate: false,
                    channels: vec![AnalogChannel {
                        name: "AnalogChannel0".into(),
                        width: 17,
                        words: wide_words,
                    }],
                },
            ],
        };
        let mut first_xyz = m1_xyz.clone();
        first_xyz[2][0] = 0x3f80_0001;
        let first = State {
            start: spec.start,
            stop: spec.stop,
            rate: spec.rate,
            tracks: vec![
                Track {
                    uid: Some([1; 16]),
                    number: Some(3),
                    frames: m1_frames,
                    xyz: first_xyz.iter().map(|row| row.map(f32::from_bits)).collect(),
                },
                Track {
                    uid: Some([2; 16]),
                    number: Some(0),
                    frames: vec![],
                    xyz: vec![],
                },
                Track {
                    uid: Some([3; 16]),
                    number: None,
                    frames: m3_frames,
                    xyz: m3_xyz.iter().map(|row| row.map(f32::from_bits)).collect(),
                },
                Track {
                    uid: Some([4; 16]),
                    number: Some(7),
                    frames: m4_frames,
                    xyz: m4_xyz.iter().map(|row| row.map(f32::from_bits)).collect(),
                },
            ],
        };
        let doc = build(&spec, first, Origin::Recorded, b"csv\r\n", &[]);
        let present = present_state(&doc);
        let logical = doc.logical_bytes().unwrap();
        let archive = encode(&doc).unwrap();
        let decoded = decode(&archive).unwrap();
        assert_eq!(decoded.logical_bytes().unwrap(), logical);
        assert!(states_equal(&decoded.first, &doc.first));
        assert!(states_equal(&decoded.present().unwrap(), &present));
        assert_eq!(decoded.channels, doc.channels);
        assert_eq!(decoded.origin, Origin::Recorded);
        assert_eq!(decoded.tail, doc.tail);
    }

    #[test]
    fn run_ending_at_largest_u32() {
        let frames = vec![u32::MAX - 1, u32::MAX];
        let xyz = vec![
            [0u32, 0x8000_0000, 0],
            [0x3f80_0000, 0x7fc0_0001, 0xff80_0001],
        ];
        let spec = TakeSpec {
            start: 0,
            stop: u32::MAX,
            rate: 100.0,
            markers: vec![MarkerSpec {
                uid: [9; 16],
                name: "Unlabeled 9".into(),
                frames: frames.clone(),
                xyz: xyz.clone(),
            }],
            devices: vec![],
        };
        let first = State {
            start: spec.start,
            stop: spec.stop,
            rate: spec.rate,
            tracks: vec![Track {
                uid: Some([9; 16]),
                number: Some(9),
                frames: vec![u32::MAX],
                xyz: vec![xyz[1].map(f32::from_bits)],
            }],
        };
        let doc = build(&spec, first, Origin::Recorded, b"", &[]);
        let present = present_state(&doc);
        let logical = doc.logical_bytes().unwrap();
        let archive = encode(&doc).unwrap();
        let decoded = decode(&archive).unwrap();
        assert_eq!(decoded.logical_bytes().unwrap(), logical);
        assert!(states_equal(&decoded.first, &doc.first));
        assert!(states_equal(&decoded.present().unwrap(), &present));
    }

    #[test]
    fn infinity_is_refused_in_archive() {
        let (mut spec, first) = small_take();
        spec.markers[0].xyz[0][0] = 0x7f80_0000;
        let doc = build(&spec, first, Origin::Recorded, b"", &[]);
        assert!(encode(&doc).is_err());
        let (spec, first) = small_take();
        let mut bad_first = first;
        bad_first.tracks[0].xyz[0][0] = f32::from_bits(0xff80_0000);
        let doc = build(&spec, bad_first, Origin::Recorded, b"", &[]);
        assert!(encode(&doc).is_err());
    }

    #[test]
    fn two_thousand_frames_roundtrip_bit_for_bit() {
        let count = 2000u32;
        let present_frames: Vec<u32> = (0..count).collect();
        let mut present_xyz = Vec::with_capacity(count as usize);
        for i in 0..count {
            let x = 0x3f80_0000 + (i % 97);
            let y = 0xbf80_0000 + ((i * 7) % 89);
            let z = if i % 50 == 0 {
                0x8000_0000
            } else if i % 51 == 0 {
                0x7fc0_4321
            } else if i % 52 == 0 {
                0xff80_0001
            } else {
                0x3fa0_0000 + (i % 31)
            };
            present_xyz.push([x, y, z]);
        }
        let mut first_frames = Vec::new();
        let mut first_xyz = Vec::new();
        for (i, (&frame, &row)) in present_frames.iter().zip(&present_xyz).enumerate() {
            if i == 1000 {
                continue;
            }
            first_frames.push(frame);
            let mut xyz = row;
            if i % 100 == 0 {
                xyz[0] = xyz[0].wrapping_add(1);
            }
            first_xyz.push(xyz);
        }
        let spec = TakeSpec {
            start: 0,
            stop: count - 1,
            rate: 100.0,
            markers: vec![MarkerSpec {
                uid: [0x55; 16],
                name: "Unlabeled 1".into(),
                frames: present_frames.clone(),
                xyz: present_xyz.clone(),
            }],
            devices: vec![],
        };
        let first = State {
            start: spec.start,
            stop: spec.stop,
            rate: spec.rate,
            tracks: vec![
                Track {
                    uid: Some([0x55; 16]),
                    number: Some(1),
                    frames: first_frames,
                    xyz: first_xyz.iter().map(|row| row.map(f32::from_bits)).collect(),
                },
                Track {
                    uid: Some([0x66; 16]),
                    number: Some(2),
                    frames: vec![0, 500, 1999],
                    xyz: vec![0usize, 500, 1999]
                        .into_iter()
                        .map(|i| present_xyz[i].map(f32::from_bits))
                        .collect(),
                },
            ],
        };
        let doc = build(&spec, first, Origin::Recorded, b"", &[]);
        let present = present_state(&doc);
        let logical = doc.logical_bytes().unwrap();
        let archive = encode(&doc).unwrap();
        let decoded = decode(&archive).unwrap();
        assert_eq!(decoded.logical_bytes().unwrap(), logical);
        assert!(states_equal(&decoded.first, &doc.first));
        assert!(states_equal(&decoded.present().unwrap(), &present));
    }

    #[test]
    fn origin_disagreement_and_storage_only() {
        let (spec, first) = small_take();
        let doc = build(&spec, first, Origin::Recorded, b"", &[]);
        let archive = encode(&doc).unwrap();
        let (body, parts, tail, comment_size) = split_archive(&archive);
        assert!(decode(&reframe(&body, &parts, &tail, comment_size, 1, Some(1))).is_ok());
        assert!(decode(&reframe(&body, &parts, &tail, comment_size, 1, None)).is_err());
        assert!(decode_prototype(&reframe(&body, &parts, &tail, comment_size, 1, None)).is_ok());
        assert!(decode(&reframe(&body, &parts, &tail, comment_size, 1, Some(2))).is_err());
        assert!(decode(&reframe(&body, &parts, &tail, comment_size, 2, Some(2))).is_err());
        assert!(decode(&reframe(&body, &parts, &tail, comment_size, 2, None)).is_err());
        assert!(decode(&reframe(&body, &parts, &tail, comment_size, 2, Some(1))).is_err());
        assert!(decode(&reframe(&body, &parts, &tail, comment_size, 3, Some(3))).is_err());

        let frames = vec![0u32, 1];
        let xyz = vec![[0u32, 0, 0], [1, 0, 0]];
        let storage_spec = TakeSpec {
            start: 0,
            stop: 1,
            rate: 100.0,
            markers: vec![MarkerSpec {
                uid: [0; 16],
                name: "fixed".into(),
                frames: frames.clone(),
                xyz: xyz.clone(),
            }],
            devices: vec![],
        };
        let storage_first = State {
            start: 0,
            stop: 1,
            rate: 100.0,
            tracks: vec![Track {
                uid: Some([0; 16]),
                number: None,
                frames,
                xyz: xyz.iter().map(|row| row.map(f32::from_bits)).collect(),
            }],
        };
        let storage = build(&storage_spec, storage_first.clone(), Origin::Imported, b"", &[]);
        let archive = encode(&storage).unwrap();
        let decoded = decode(&archive).unwrap();
        assert_eq!(decoded.origin, Origin::Imported);
        assert!(decoded.recorded().is_err());
        assert!(states_equal(&decoded.first, &storage_first));
        let wrong = build(&storage_spec, storage_first, Origin::Recorded, b"", &[]);
        assert!(encode(&wrong).is_err());
    }

    #[test]
    fn missing_first_points_origin_is_refused() {
        let vector: serde_json::Value =
            serde_json::from_str(include_str!("../../../tests/data/compact/archive.json"))
                .unwrap();
        let bytes = STANDARD
            .decode(vector["archive_b64"].as_str().unwrap())
            .unwrap();
        let error = match decode(&bytes) {
            Err(error) => error.to_string(),
            Ok(_) => panic!("prototype vector without first_points_origin must be refused"),
        };
        assert_eq!(error, "TAKM2 compact catalog lacks first_points_origin");
        assert!(decode_prototype(&bytes).is_ok());
    }

    #[test]
    fn presence_expansion_is_capped_by_manifest() {
        let (spec, first) = small_take();
        let doc = build(&spec, first, Origin::Recorded, b"time,kind\r\n", &[]);
        let archive = encode(&doc).unwrap();
        let (body, parts, tail, comment_size) = split_archive(&archive);
        let keys = ["manifest", "presence", "first", "preview", "exact", "plates", "analog", "recovery", "first_points"];
        let mut at = 0usize;
        let mut presence_at = 0usize;
        let mut presence_len = 0usize;
        for key in keys {
            let n = parts[key][1].as_u64().unwrap() as usize;
            if key == "presence" { presence_at = at; presence_len = n; }
            at += n;
        }
        assert_eq!(at, body.len());
        let big = vec![0u8; 32 << 20];
        let mut enc = zstd::bulk::Compressor::new(3).unwrap();
        enc.include_checksum(true).unwrap();
        let packed = enc.compress(&big).unwrap();
        let mut new_body = Vec::with_capacity(body.len() - presence_len + packed.len());
        new_body.extend_from_slice(&body[..presence_at]);
        new_body.extend_from_slice(&packed);
        new_body.extend_from_slice(&body[presence_at + presence_len..]);
        let mut new_parts = parts.clone();
        new_parts["presence"] = json!(["zstd", packed.len(), big.len(), sha(&packed)]);
        let framed = reframe(&new_body, &new_parts, &tail, comment_size, 1, Some(1));
        let dir = crate::test_support::TempDir::new("review_presence_cap");
        let path = dir.join("big_presence.takm");
        std::fs::write(&path, &framed).unwrap();
        let file = std::fs::File::open(&path).unwrap();
        let archive = v2::Archive::open(&file, framed.len() as u64).unwrap();
        let error = archive.decoder().err().expect("oversized presence must be refused").to_string();
        assert!(error.contains("expanded byte limit") || error.contains("presence"),
            "unexpected refusal: {error}");
    }

}
