//! Compact profile server support: fetch packed slices, rebuild changed parts in
//! Rust, and commit them through the server without server-side codecs.
use super::{
    source_identity, CancelToken, RemoteSession, RemoteSource, RemoteWriteOutcome, Result,
};
use crate::edit::DocumentSnapshot;
use crate::takm::compact;
use crate::takm::v2::{self, Decoder, Limits};
use crate::takm::v2_write::{self, Logical};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub(crate) const FIRST_POINTS_ERROR: &str =
    "첫 마커 위치를 지킬 수 없어 저장하지 않았어요. 파일은 그대로예요.";

/// Facts kept from the compact open packet for later saves and progress writes.
pub(crate) struct CompactContext {
    pub(crate) catalog: Vec<u8>,
    pub(crate) old_marker_channels: Arc<[u8]>,
    pub(crate) fixed_len: u64,
}

impl CompactContext {
    pub(crate) fn new(catalog: Vec<u8>, old_marker_channels: Arc<[u8]>, fixed_len: u64) -> Self {
        Self { catalog, old_marker_channels, fixed_len }
    }
    pub(crate) fn flag_only() -> Self {
        Self { catalog: Vec::new(), old_marker_channels: Arc::from([]), fixed_len: 0 }
    }
    fn has_catalog(&self) -> bool { !self.catalog.is_empty() }
    fn has_marker_channels(&self) -> bool { !self.old_marker_channels.is_empty() }
}

impl std::fmt::Debug for CompactContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompactContext")
            .field("catalog", &self.catalog.len())
            .field("old_marker_channels", &self.old_marker_channels.len())
            .field("fixed_len", &self.fixed_len)
            .finish()
    }
}

struct OldCompact {
    catalog_bytes: Vec<u8>,
    catalog: compact::Catalog,
    old_logical: Vec<u8>,
    old_present: compact::State,
    old_full_channels: Vec<u8>,
    old_nodes: Vec<u8>,
    old_marker_channels: Vec<u8>,
    plates: Vec<u8>,
    analog: Vec<u8>,
    first_points: Option<Vec<u8>>,
}

fn sha_hex(bytes: &[u8]) -> String { format!("{:x}", Sha256::digest(bytes)) }

fn span(size: usize) -> usize { 512 + size.div_ceil(512) * 512 }

fn expand(packed: &[u8], size: usize) -> Result<Vec<u8>> {
    v2::expand_frame(packed, size).map_err(|_| "Invalid compact Zstandard slice".into())
}

fn words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .chunks_exact(4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .collect()
}

fn descriptors(catalog: &compact::Catalog) -> [&compact::Descriptor; 9] {
    [
        &catalog.parts.manifest,
        &catalog.parts.presence,
        &catalog.parts.first,
        &catalog.parts.preview,
        &catalog.parts.exact,
        &catalog.parts.plates,
        &catalog.parts.analog,
        &catalog.parts.recovery,
        &catalog.parts.first_points,
    ]
}

fn unique_stream<'a>(logical: &'a Logical<'a>, name: &str) -> Result<&'a [u8]> {
    let mut found = logical.index.streams.iter().filter(|row| row.name == name);
    let row = found.next().ok_or_else(|| format!("Missing compact logical stream: {name}"))?;
    if found.next().is_some() {
        return Err("Unsupported TAKM stream layout".into());
    }
    Ok(logical.stream(row))
}

fn fill_spatial_channels(
    spatial_ids: &[usize],
    marker_channels: &[u8],
    channels: &mut [Vec<u32>],
) -> Result<()> {
    let records = crate::tak::channels::iter_channel_inventory(marker_channels)
        .map_err(|e| e.to_string())?;
    if records.len() != spatial_ids.len() {
        return Err("Compact spatial channel count differs from manifest".into());
    }
    for (&index, record) in spatial_ids.iter().zip(&records) {
        channels[index] = words(&marker_channels[record.data_start..record.data_end]);
    }
    Ok(())
}

fn marker_channel_bytes(
    layout: &compact::Layout,
    all_channels: &[u8],
    records: &[crate::tak::channels::ChannelRecord],
) -> Result<Vec<u8>> {
    let spatial: Vec<&crate::tak::channels::ChannelRecord> = layout
        .roles
        .iter()
        .zip(records)
        .filter_map(|(role, record)| (role == "spatial").then_some(record))
        .collect();
    let mut out = crate::tak::channels::CHANNELS_HEADER.to_vec();
    out.extend_from_slice(&(spatial.len() as u32).to_le_bytes());
    for record in spatial {
        out.extend_from_slice(&all_channels[record.start..record.end]);
    }
    Ok(out)
}

fn merge_channels(old_full: &[u8], new_marker: &[u8]) -> Result<Vec<u8>> {
    let old_records = crate::tak::channels::iter_channel_inventory(old_full)
        .map_err(|e| e.to_string())?;
    let new_records = crate::tak::channels::iter_channel_inventory(new_marker)
        .map_err(|e| e.to_string())?;
    let is_marker = |record: &crate::tak::channels::ChannelRecord| {
        record.kind == "Vector3fChannel" && record.name == "Translation"
    };
    let mut replacements: HashMap<(crate::tak::Uid, String), &[u8]> = HashMap::new();
    for record in &new_records {
        if replacements
            .insert((record.uid, record.name.clone()), &new_marker[record.start..record.end])
            .is_some()
        {
            return Err("Duplicate patch channel".into());
        }
    }
    let old_keys: HashSet<(crate::tak::Uid, String)> = old_records
        .iter()
        .map(|record| (record.uid, record.name.clone()))
        .collect();
    let old_marker: HashSet<(crate::tak::Uid, String)> = old_records
        .iter()
        .filter(|record| is_marker(record))
        .map(|record| (record.uid, record.name.clone()))
        .collect();
    let mut out = old_full.get(..10).ok_or("Short channels stream")?.to_vec();
    let mut count = 0u32;
    for record in &old_records {
        let key = (record.uid, record.name.clone());
        if old_marker.contains(&key) {
            if let Some(bytes) = replacements.get(&key) {
                out.extend_from_slice(bytes);
                count += 1;
            }
        } else {
            out.extend_from_slice(&old_full[record.start..record.end]);
            count += 1;
        }
    }
    for record in &new_records {
        let key = (record.uid, record.name.clone());
        if !old_keys.contains(&key) {
            out.extend_from_slice(&new_marker[record.start..record.end]);
            count += 1;
        }
    }
    out[6..10].copy_from_slice(&count.to_le_bytes());
    Ok(out)
}

fn logical_marker_save(old: &OldCompact, new_nodes: &[u8], new_channels: &[u8]) -> Result<Vec<u8>> {
    let logical = Logical::parse(&old.old_logical).map_err(|e| e.to_string())?;
    let rows = logical
        .table
        .get("streams")
        .and_then(Value::as_array)
        .ok_or("Invalid logical stream table")?;
    let names: Vec<&str> = rows
        .iter()
        .map(|row| row["name"].as_str().ok_or_else(|| "Invalid logical stream name".to_string()))
        .collect::<Result<Vec<&str>>>()?;
    let unique = |name: &str| -> Result<usize> {
        let mut hits = names.iter().enumerate().filter(|(_, n)| **n == name);
        let index = hits.next().map(|(i, _)| i).ok_or("Missing compact logical stream")?;
        if hits.next().is_some() {
            return Err("Unsupported TAKM stream layout".into());
        }
        Ok(index)
    };
    let nodes_index = unique("Nodes.dat")?;
    let channels_index = unique("Channels.dat")?;
    let _ = unique("MetaData.dat")?;
    let mut cursor = 64u64;
    for row in &logical.index.streams {
        if row.offset != cursor {
            return Err("Unsupported TAKM stream layout".into());
        }
        cursor = cursor.checked_add(row.size).ok_or("Invalid TAKM stream size")?;
    }
    let mut entries = Vec::with_capacity(rows.len());
    let mut streams = Vec::with_capacity(rows.len());
    let mut offset = 64u64;
    for (i, row) in rows.iter().enumerate() {
        let name = names[i];
        let index = row["index"].clone();
        let bytes = if i == nodes_index {
            new_nodes.to_vec()
        } else if i == channels_index {
            new_channels.to_vec()
        } else {
            let start = row["offset"].as_u64().ok_or("Invalid logical stream offset")? as usize;
            let size = row["size"].as_u64().ok_or("Invalid logical stream size")? as usize;
            old.old_logical
                .get(start..start.checked_add(size).ok_or("Invalid logical stream size")?)
                .ok_or("Logical stream outside body")?
                .to_vec()
        };
        let digest = sha_hex(&bytes);
        entries.push(json!({
            "name": name, "index": index, "offset": offset, "size": bytes.len(), "sha256": digest
        }));
        offset = offset.checked_add(bytes.len() as u64).ok_or("Invalid TAKM stream size")?;
        streams.push(bytes);
    }
    let mut table = logical.table.clone();
    table["streams"] = Value::Array(entries);
    let table_bytes = serde_json::to_vec(&table).map_err(|e| e.to_string())?;
    let fixed = offset.checked_add(table_bytes.len() as u64).ok_or("Invalid TAKM fixed length")?;
    let mut header = [0u8; 64];
    header[..8].copy_from_slice(b"TAKM-2\r\n");
    header[8..12].copy_from_slice(&1u32.to_le_bytes());
    header[16..24].copy_from_slice(&offset.to_le_bytes());
    header[24..32].copy_from_slice(&(table_bytes.len() as u64).to_le_bytes());
    header[32..40].copy_from_slice(&fixed.to_le_bytes());
    let mut out = Vec::new();
    out.extend_from_slice(&header);
    for bytes in &streams { out.extend_from_slice(bytes); }
    out.extend_from_slice(&table_bytes);
    let seal = Sha256::digest(&out);
    out.extend_from_slice(&seal);
    Ok(out)
}

fn logical_progress(old: &OldCompact, before: Option<i64>, after: Option<i64>) -> Result<Vec<u8>> {
    let logical = Logical::parse(&old.old_logical).map_err(|e| e.to_string())?;
    let rows = logical
        .table
        .get("streams")
        .and_then(Value::as_array)
        .ok_or("Invalid logical stream table")?;
    let names: Vec<&str> = rows
        .iter()
        .map(|row| row["name"].as_str().ok_or_else(|| "Invalid logical stream name".to_string()))
        .collect::<Result<Vec<&str>>>()?;
    let mut hits = names.iter().enumerate().filter(|(_, n)| **n == "MetaData.dat");
    let meta_index = hits.next().map(|(i, _)| i).ok_or("Missing MetaData.dat")?;
    if hits.next().is_some() {
        return Err("Missing, oversized or ambiguous metadata stream".into());
    }
    let meta_row = &logical.index.streams[meta_index];
    if meta_row.size > 256 << 10 {
        return Err("Metadata exceeds progress budget".into());
    }
    let meta_start = meta_row.offset as usize;
    let meta_size = meta_row.size as usize;
    let old_meta = old
        .old_logical
        .get(meta_start..meta_start + meta_size)
        .ok_or("Metadata outside body")?;
    let new_meta = crate::tak::metadata::patch_progress(old_meta, before, after)
        .map_err(|e| format!("source_changed: {e}"))?;
    let mut order: Vec<usize> = (0..logical.index.streams.len()).collect();
    order.sort_by_key(|&i| logical.index.streams[i].offset);
    let mut table = logical.table.clone();
    let rows = table["streams"].as_array_mut().ok_or("Invalid logical stream table")?;
    let mut shift: i64 = 0;
    let mut changed_table = false;
    let mut out = Vec::new();
    out.extend_from_slice(&old.old_logical[..64]);
    let mut cursor = 64u64;
    for i in order {
        let stream = &logical.index.streams[i];
        let start = stream.offset;
        if start < cursor {
            return Err("Overlapping or unordered TAKM streams".into());
        }
        out.extend_from_slice(&old.old_logical[cursor as usize..start as usize]);
        let size = stream.size;
        let old_bytes = &old.old_logical[start as usize..(start + size) as usize];
        let data: &[u8] = if i == meta_index { &new_meta } else { old_bytes };
        let new_start = start.checked_add_signed(shift).ok_or("Invalid TAKM extent")?;
        let row = &mut rows[i];
        if new_start != start {
            row["offset"] = json!(new_start);
            changed_table = true;
        }
        if i == meta_index {
            if data.len() as u64 != size {
                row["size"] = json!(data.len());
                changed_table = true;
            }
            if row.get("sha256").is_some() {
                row["sha256"] = json!(sha_hex(data));
                changed_table = true;
            }
        }
        shift += data.len() as i64 - size as i64;
        out.extend_from_slice(data);
        cursor = start + size;
    }
    let old_table_at = logical.table_at as u64;
    if cursor > old_table_at {
        return Err("Overlapping or unordered TAKM streams".into());
    }
    out.extend_from_slice(&old.old_logical[cursor as usize..old_table_at as usize]);
    let new_table_at = old_table_at.checked_add_signed(shift).ok_or("Invalid TAKM extent")?;
    let table_bytes = if changed_table {
        serde_json::to_vec(&table).map_err(|e| e.to_string())?
    } else {
        old.old_logical[logical.table_at..logical.table_end].to_vec()
    };
    let fixed = new_table_at
        .checked_add(table_bytes.len() as u64)
        .ok_or("Invalid TAKM fixed length")?;
    out[16..24].copy_from_slice(&new_table_at.to_le_bytes());
    out[24..32].copy_from_slice(&(table_bytes.len() as u64).to_le_bytes());
    out[32..40].copy_from_slice(&fixed.to_le_bytes());
    out.extend_from_slice(&table_bytes);
    let seal = Sha256::digest(&out);
    out.extend_from_slice(&seal);
    Ok(out)
}

fn compress(raw: &[u8]) -> Result<Vec<u8>> {
    let make = |level: i32| -> Result<Vec<u8>> {
        let mut encoder = zstd::bulk::Compressor::new(level).map_err(|e| e.to_string())?;
        encoder.include_checksum(true).map_err(|e| e.to_string())?;
        encoder.compress(raw).map_err(|e| e.to_string())
    };
    let low = make(3)?;
    let high = make(19)?;
    Ok(if high.len() < low.len() { high } else { low })
}

fn ustar_member<'a>(bytes: &'a [u8], at: usize) -> Result<(String, &'a [u8], usize)> {
    let header = bytes.get(at..at + 512).ok_or("Truncated compact archive")?;
    let name_end = header[..100].iter().position(|&b| b == 0).unwrap_or(100);
    let name = std::str::from_utf8(&header[..name_end])
        .map_err(|_| "Invalid USTAR name")?
        .to_owned();
    let field = header[124..136]
        .iter()
        .copied()
        .skip_while(|b| *b == b' ' || *b == 0)
        .take_while(|b| (b'0'..=b'7').contains(b))
        .fold(0usize, |n, b| n * 8 + usize::from(b - b'0'));
    let data = at + 512;
    let end = data
        .checked_add(field)
        .filter(|&end| end <= bytes.len())
        .ok_or("Truncated compact archive")?;
    let next = at + 512 + field.div_ceil(512) * 512;
    if next > bytes.len() {
        return Err("Truncated compact archive".into());
    }
    Ok((name, &bytes[data..end], next))
}

fn split_encoded(encoded: &[u8]) -> Result<(Vec<u8>, [Vec<u8>; 9])> {
    let (first, catalog, next) = ustar_member(encoded, 0)?;
    if first != "takm.json" {
        return Err("Encoded compact catalog missing".into());
    }
    let (second, bundle, _) = ustar_member(encoded, next)?;
    if second != "compact.bin" {
        return Err("Encoded compact bundle missing".into());
    }
    let catalog = catalog.to_vec();
    let parsed = compact::parse_catalog(&catalog).map_err(|e| e.to_string())?;
    let desc = descriptors(&parsed);
    let mut slices: [Vec<u8>; 9] = std::array::from_fn(|_| Vec::new());
    let mut at = 0usize;
    for (i, item) in desc.iter().enumerate() {
        let end = at
            .checked_add(item.1)
            .filter(|&end| end <= bundle.len())
            .ok_or("Encoded compact bundle length mismatch")?;
        slices[i] = bundle[at..end].to_vec();
        at = end;
    }
    if at != bundle.len() {
        return Err("Encoded compact bundle length mismatch".into());
    }
    Ok((catalog, slices))
}

fn build_catalog(
    old_catalog: &[u8],
    desc: &[compact::Descriptor; 9],
    base_size: usize,
) -> Result<(Vec<u8>, u64)> {
    let old: Value = serde_json::from_slice(old_catalog).map_err(|e| e.to_string())?;
    let origin = old["origin"].clone();
    let first_points_origin = old["first_points_origin"].clone();
    let parts = json!({
        "manifest": [desc[0].0.clone(), desc[0].1, desc[0].2, desc[0].3.clone()],
        "presence": [desc[1].0.clone(), desc[1].1, desc[1].2, desc[1].3.clone()],
        "first": [desc[2].0.clone(), desc[2].1, desc[2].2, desc[2].3.clone()],
        "preview": [desc[3].0.clone(), desc[3].1, desc[3].2, desc[3].3.clone()],
        "exact": [desc[4].0.clone(), desc[4].1, desc[4].2, desc[4].3.clone()],
        "plates": [desc[5].0.clone(), desc[5].1, desc[5].2, desc[5].3.clone()],
        "analog": [desc[6].0.clone(), desc[6].1, desc[6].2, desc[6].3.clone()],
        "recovery": [desc[7].0.clone(), desc[7].1, desc[7].2, desc[7].3.clone()],
        "first_points": [desc[8].0.clone(), desc[8].1, desc[8].2, desc[8].3.clone()],
    });
    let mut catalog = json!({
        "takm": 2,
        "profile": compact::PROFILE,
        "origin": origin,
        "first_points_origin": first_points_origin,
        "parts": parts,
        "tar_comment_header": "000000000000",
        "tar_comment_size": base_size,
    });
    let placeholder = serde_json::to_vec(&catalog).map_err(|e| e.to_string())?;
    let bundle: usize = desc.iter().map(|d| d.1).sum();
    let fixed = span(placeholder.len())
        .checked_add(span(bundle))
        .ok_or("Oversize compact profile")?;
    catalog["tar_comment_header"] = json!(format!("{:012}", fixed + 1024));
    let bytes = serde_json::to_vec(&catalog).map_err(|e| e.to_string())?;
    if bytes.len() != placeholder.len() {
        return Err("Unstable compact header".into());
    }
    Ok((bytes, fixed as u64))
}

impl RemoteSession {
    pub(crate) fn compact_save_patch(
        &mut self,
        source: &RemoteSource,
        snapshot: Option<&DocumentSnapshot>,
        new_parts: Option<(&[u8], &[u8])>,
        events: &[crate::comments::Event],
        destination: Option<&str>,
        command: bool,
        cancel: &CancelToken,
    ) -> Result<std::result::Result<RemoteWriteOutcome, String>> {
        let events = events
            .iter()
            .map(crate::comments::encode)
            .collect::<String>()
            .into_bytes();
        let old = self.load_old_compact(source, true, cancel)?;
        let (new_nodes, new_channels) = if let Some(snapshot) = snapshot {
            let (nodes, marker_channels) =
                crate::edit::save::serialize_markers(snapshot, &old.old_nodes, &old.old_marker_channels)
                    .map_err(|e| e.to_string())?;
            (nodes, merge_channels(&old.old_full_channels, &marker_channels)?)
        } else if let Some((nodes, marker_channels)) = new_parts {
            if nodes.is_empty() && marker_channels.is_empty() {
                (old.old_nodes.clone(), old.old_full_channels.clone())
            } else {
                (nodes.to_vec(), merge_channels(&old.old_full_channels, marker_channels)?)
            }
        } else {
            (old.old_nodes.clone(), old.old_full_channels.clone())
        };
        let new_logical = logical_marker_save(&old, &new_nodes, &new_channels)?;
        let parts = v2_write::compact_parts(&new_logical).map_err(|e| e.to_string())?;
        let new_present = parts.present().map_err(|e| e.to_string())?;
        let first_points = old.first_points.as_ref().ok_or(FIRST_POINTS_ERROR)?;
        let (first, new_first_points) =
            compact::rebase_with_first(first_points, &old.old_present, &new_present)
                .map_err(|_| FIRST_POINTS_ERROR.to_string())?;
        let origin = match old.catalog.origin {
            1 => compact::Origin::Recorded,
            2 => compact::Origin::Imported,
            _ => return Err("invalid compact origin".into()),
        };
        let tail = v2_write::compact_tail(&[]).map_err(|e| e.to_string())?;
        let doc = compact::Document {
            manifest: parts.manifest,
            presence: parts.presence,
            recovery: parts.recovery,
            channels: parts.channels,
            tail,
            first,
            origin,
        };
        let reuse = compact::Reuse {
            first_points: Some(new_first_points.as_slice()),
            plates: Some(old.plates.as_slice()),
            analog: Some(old.analog.as_slice()),
            ..Default::default()
        };
        let encoded = compact::encode_with(&doc, &reuse).map_err(|e| e.to_string())?;
        let (catalog, new_slices) = split_encoded(&encoded.bytes)?;
        let new_catalog = compact::parse_catalog(&catalog).map_err(|e| e.to_string())?;
        let changed = changed_slices(&old, &new_catalog, &new_slices);
        self.compact_commit(source, destination, &changed, &events, command, cancel)
    }

    pub(crate) fn compact_progress(
        &mut self,
        source: &RemoteSource,
        before: Option<i64>,
        after: Option<i64>,
        cancel: &CancelToken,
    ) -> Result<RemoteWriteOutcome> {
        let old = self.load_old_compact(source, false, cancel)?;
        let new_logical = logical_progress(&old, before, after)?;
        let parts = v2_write::compact_parts(&new_logical).map_err(|e| e.to_string())?;
        let manifest = compress(&parts.manifest)?;
        let recovery = compress(&parts.recovery)?;
        let old_desc = descriptors(&old.catalog);
        let mut desc: [compact::Descriptor; 9] = std::array::from_fn(|i| {
            compact::Descriptor(
                old_desc[i].0.clone(),
                old_desc[i].1,
                old_desc[i].2,
                old_desc[i].3.clone(),
            )
        });
        let mut changed = Vec::new();
        if manifest.len() != old_desc[0].1 || sha_hex(&manifest) != old_desc[0].3 {
            desc[0] = compact::Descriptor(
                "zstd".into(), manifest.len(), parts.manifest.len(), sha_hex(&manifest),
            );
            changed.push(("manifest".to_string(), manifest, "zstd".to_string(), parts.manifest.len()));
        }
        if recovery.len() != old_desc[7].1 || sha_hex(&recovery) != old_desc[7].3 {
            desc[7] = compact::Descriptor(
                "zstd".into(), recovery.len(), parts.recovery.len(), sha_hex(&recovery),
            );
            changed.push(("recovery".to_string(), recovery, "zstd".to_string(), parts.recovery.len()));
        }
        let result = self.compact_commit(source, None, &changed, &[], false, cancel)?;
        let mut outcome = result?;
        if !outcome.existing {
            let (catalog, fixed) =
                build_catalog(&old.catalog_bytes, &desc, old.catalog.tar_comment_size)?;
            if fixed != outcome.fixed_len {
                return Err("Invalid compact progress fixed length".into());
            }
            outcome.source.compact = Some(Arc::new(CompactContext::new(
                catalog,
                Arc::from(old.old_marker_channels),
                fixed,
            )));
        }
        Ok(outcome)
    }

    fn compact_commit(
        &mut self,
        source: &RemoteSource,
        destination: Option<&str>,
        changed: &[(String, Vec<u8>, String, usize)],
        events: &[u8],
        command: bool,
        cancel: &CancelToken,
    ) -> Result<std::result::Result<RemoteWriteOutcome, String>> {
        if source.host != self.host {
            return Err("Remote source belongs to another SSH host".into());
        }
        let maximum = self.config.maximum_payload_bytes;
        let total = changed
            .iter()
            .try_fold(events.len(), |n, (_, bytes, _, _)| n.checked_add(bytes.len()))
            .filter(|n| *n <= maximum)
            .ok_or("payload_too_large: SSH edit patch exceeds payload limit")?;
        let _ = total;
        let parts: Vec<Value> = changed
            .iter()
            .map(|(key, bytes, codec, expanded)| {
                json!([key, bytes.len(), codec, expanded, sha_hex(bytes)])
            })
            .collect();
        let mut begin = json!({
            "op": "compact_begin",
            "archive_ranges": 3,
            "path": source.path,
            "expected_identity": source.identity,
            "max_bytes": maximum,
            "parts": parts,
            "events_length": events.len(),
        });
        if let Some(destination) = destination {
            begin["destination"] = json!(destination);
        }
        self.transport.request(begin, cancel)?;
        let mut payload: Vec<&[u8]> = changed.iter().map(|(_, bytes, _, _)| bytes.as_slice()).collect();
        if !events.is_empty() {
            payload.push(events);
        }
        const CHUNK: usize = 128 << 10;
        for (part, bytes) in payload.iter().enumerate() {
            for (index, chunk) in bytes.chunks(CHUNK).enumerate() {
                let mut hex = String::with_capacity(chunk.len() * 2);
                const DIGITS: &[u8] = b"0123456789abcdef";
                for byte in chunk {
                    hex.push(DIGITS[(byte >> 4) as usize] as char);
                    hex.push(DIGITS[(byte & 15) as usize] as char);
                }
                self.transport.request(
                    json!({
                        "op": "compact_chunk",
                        "archive_ranges": 3,
                        "path": source.path,
                        "expected_identity": source.identity,
                        "max_bytes": maximum,
                        "part": part,
                        "offset": index * CHUNK,
                        "hex": hex,
                    }),
                    cancel,
                )?;
            }
        }
        let mut save = json!({
            "op": "compact_save",
            "archive_ranges": 3,
            "path": source.path,
            "expected_identity": source.identity,
            "max_bytes": maximum,
        });
        if let Some(destination) = destination {
            save["destination"] = json!(destination);
        }
        if command {
            save["verify_published"] = json!(true);
        }
        let (header, blocks) = match self.transport.request(save, cancel) {
            Ok(frame) => frame,
            Err(error) => return Ok(Err(error)),
        };
        if !blocks.is_empty() || header["verified"] != true {
            return Ok(Err("Remote write was not verified".into()));
        }
        let path = match header["path"].as_str() {
            Some(path) => path.to_owned(),
            None => return Ok(Err("Invalid remote write path".into())),
        };
        let identity = match source_identity(&header) {
            Ok(identity) => identity,
            Err(error) => return Ok(Err(error)),
        };
        let compact = header["compact"] == true;
        let remote_source = RemoteSource {
            host: self.host.clone(),
            path: path.clone(),
            identity,
            compact: compact.then(|| Arc::new(CompactContext::flag_only())),
        };
        let number = |key: &str| -> Result<u64> {
            header[key]
                .as_u64()
                .ok_or_else(|| format!("Invalid remote write {key}"))
        };
        let outcome = match (
            number("source_bytes"),
            number("output_bytes"),
            number("fixed_len"),
            header["existing"].as_bool(),
        ) {
            (Ok(source_bytes), Ok(output_bytes), Ok(fixed_len), Some(existing)) => RemoteWriteOutcome {
                source: remote_source,
                path,
                source_bytes,
                output_bytes,
                fixed_len,
                existing,
                imported_comments: header["imported_comments"].as_u64().unwrap_or(0),
            },
            _ => return Ok(Err("Invalid remote write response".into())),
        };
        Ok(Ok(outcome))
    }

    fn compact_parts(
        &mut self,
        source: &RemoteSource,
        kinds: &[&str],
        cancel: &CancelToken,
    ) -> Result<(Vec<u8>, HashMap<String, Vec<u8>>, u64)> {
        if source.host != self.host {
            return Err("Remote source belongs to another SSH host".into());
        }
        let request = json!({
            "op": "compact_parts",
            "archive_ranges": 3,
            "path": source.path,
            "expected_identity": source.identity,
            "max_bytes": self.config.maximum_payload_bytes,
            "kinds": kinds,
        });
        let (header, blocks) = self.transport.request(request, cancel)?;
        if source_identity(&header)? != source.identity {
            return Err("source_changed: compact parts belong to another open".into());
        }
        if header["compact"] != true {
            return Err("Invalid compact parts response".into());
        }
        let fixed_len = header["fixed_len"].as_u64().ok_or("Invalid compact fixed length")?;
        if blocks.len() != kinds.len() + 1 {
            return Err("Invalid compact parts block count".into());
        }
        let catalog = blocks[0].clone();
        let parsed = compact::parse_catalog(&catalog).map_err(|e| e.to_string())?;
        let desc = descriptors(&parsed);
        let mut slices = HashMap::new();
        for (i, &kind) in kinds.iter().enumerate() {
            let index = compact::KEYS
                .iter()
                .position(|key| *key == kind)
                .ok_or("Invalid compact slice key")?;
            let bytes = blocks[i + 1].clone();
            if bytes.len() != desc[index].1 || sha_hex(&bytes) != desc[index].3 {
                return Err(format!("Invalid compact slice from server: {kind}"));
            }
            slices.insert(kind.to_owned(), bytes);
        }
        Ok((catalog, slices, fixed_len))
    }

    fn load_old_compact(
        &mut self,
        source: &RemoteSource,
        need_first_points: bool,
        cancel: &CancelToken,
    ) -> Result<OldCompact> {
        let context = source.compact_context().cloned();
        let use_context = context
            .as_ref()
            .is_some_and(|context| context.has_catalog() && context.has_marker_channels());
        let mut kinds: Vec<&str> = if use_context {
            vec!["manifest", "presence", "recovery", "plates", "analog"]
        } else {
            vec!["manifest", "presence", "first", "preview", "exact", "plates", "analog", "recovery"]
        };
        if need_first_points {
            kinds.push("first_points");
        }
        let (catalog_bytes, mut parts, fixed_len) = self.compact_parts(source, &kinds, cancel)?;
        let catalog = compact::parse_catalog(&catalog_bytes).map_err(|e| e.to_string())?;
        if let Some(context) = context.as_ref().filter(|context| context.has_catalog()) {
            let same = serde_json::from_slice::<Value>(&context.catalog).ok()
                == serde_json::from_slice::<Value>(&catalog_bytes).ok();
            if !same {
                return Err("source_changed: compact catalog changed".into());
            }
        }
        if catalog.origin != 1 && catalog.origin != 2 {
            return Err("invalid compact origin".into());
        }
        if catalog.first_points_origin != catalog.origin {
            return Err("compact catalog origin mismatch".into());
        }
        let header_offset: u64 = catalog
            .tar_comment_header
            .parse()
            .map_err(|_| "Invalid compact Comment offset")?;
        if header_offset != fixed_len.checked_add(1024).ok_or("Invalid compact fixed length")? {
            return Err("compact catalog Comment offset differs".into());
        }
        let manifest_packed = parts.remove("manifest").ok_or("Missing compact manifest")?;
        let presence_packed = parts.remove("presence").ok_or("Missing compact presence")?;
        let recovery_packed = parts.remove("recovery").ok_or("Missing compact recovery")?;
        let plates = parts.remove("plates").ok_or("Missing compact plates")?;
        let analog = parts.remove("analog").ok_or("Missing compact analog")?;
        let manifest = expand(&manifest_packed, catalog.parts.manifest.2)?;
        let presence = expand(&presence_packed, catalog.parts.presence.2)?;
        let layout = compact::Layout::parse(&manifest, &presence).map_err(|e| e.to_string())?;
        let mut channels = vec![Vec::new(); layout.specs.len()];
        let spatial_ids = layout.role_indices("spatial");
        let (old_marker_channels, all_channels) =
            if let Some(context) = context.as_ref().filter(|context| context.has_marker_channels()) {
                let bytes = context.old_marker_channels.to_vec();
                fill_spatial_channels(&spatial_ids, &bytes, &mut channels)?;
                (bytes, None)
            } else {
                let members: RefCell<HashMap<&str, Vec<u8>>> = RefCell::new(HashMap::from([
                    ("manifest", manifest_packed),
                    ("presence", presence_packed),
                    ("first", parts.remove("first").ok_or("Missing compact first")?),
                    ("preview", parts.remove("preview").ok_or("Missing compact preview")?),
                    ("exact", parts.remove("exact").ok_or("Missing compact exact")?),
                    ("plates", plates.clone()),
                    ("analog", analog.clone()),
                ]));
                let mut lookup = |name: &str| -> crate::tak::Result<Vec<u8>> {
                    members
                        .borrow_mut()
                        .remove(name)
                        .ok_or_else(|| crate::tak::TakError(format!("Missing compact member: {name}")))
                };
                let mut decoder = Decoder::read(&catalog_bytes, Limits::default(), &mut lookup)
                    .map_err(|e| e.to_string())?;
                let all = decoder
                    .all_channels(&mut lookup)
                    .map_err(|e| e.to_string())?;
                let records = crate::tak::channels::iter_channel_inventory(&all)
                    .map_err(|e| e.to_string())?;
                if records.len() != layout.specs.len() {
                    return Err("Compact channel count differs from manifest".into());
                }
                for (i, record) in records.iter().enumerate() {
                    channels[i] = words(&all[record.data_start..record.data_end]);
                }
                let marker = marker_channel_bytes(&layout, &all, &records)?;
                (marker, Some(all))
            };
        // The Decoder path above already decoded every channel, including devices.
        if all_channels.is_none() {
            for (role, packed) in [("plates", &plates), ("analog", &analog)] {
                let ids = layout.role_indices(role);
                let specs: Vec<(usize, usize)> = ids.iter().map(|&i| layout.specs[i]).collect();
                let values = compact::decode_devices(role, &specs, packed, 1)
                    .map_err(|e| e.to_string())?;
                let mut at = 0usize;
                for (index, &(width, count)) in ids.iter().zip(&specs) {
                    let n = width.checked_mul(count).ok_or("device size overflow")?;
                    let words = values.get(at..at + n).ok_or("device words shorter than manifest")?;
                    channels[*index] = words.to_vec();
                    at += n;
                }
                if at != values.len() {
                    return Err("trailing device words".into());
                }
            }
        }
        let recovery = expand(&recovery_packed, catalog.parts.recovery.2)?;
        let old_logical = compact::logical_bytes(&layout, &recovery, &channels).map_err(|e| e.to_string())?;
        let old_present = layout.present(&channels).map_err(|e| e.to_string())?;
        let logical = Logical::parse(&old_logical).map_err(|e| e.to_string())?;
        let old_full_channels = match all_channels {
            Some(all) => {
                let stream = unique_stream(&logical, "Channels.dat")?;
                if stream == all.as_slice() { all } else { stream.to_vec() }
            }
            None => unique_stream(&logical, "Channels.dat")?.to_vec(),
        };
        let old_nodes = unique_stream(&logical, "Nodes.dat")?.to_vec();
        let _ = unique_stream(&logical, "MetaData.dat")?;
        let first_points = if need_first_points {
            let fp = parts.remove("first_points").ok_or("Missing compact first-points member")?;
            if fp.get(10) != Some(&catalog.origin)
                || fp.get(10) != Some(&catalog.first_points_origin)
            {
                return Err(FIRST_POINTS_ERROR.into());
            }
            compact::decode_first(&fp, &old_present)
                .map_err(|_| FIRST_POINTS_ERROR.to_string())?;
            Some(fp)
        } else {
            None
        };
        Ok(OldCompact {
            catalog_bytes,
            catalog,
            old_logical,
            old_present,
            old_full_channels,
            old_nodes,
            old_marker_channels,
            plates,
            analog,
            first_points,
        })
    }

    /// Fetch compact first points on the worker and decode them against the saved state.
    pub fn first_points(
        &mut self,
        source: &RemoteSource,
        cancel: &CancelToken,
    ) -> Result<Option<(crate::edit::ReconstructInput, crate::takm::FirstPointsOrigin)>> {
        if !source.is_compact() {
            return Ok(None);
        }
        let old = self.load_old_compact(source, true, cancel)?;
        let packed = old.first_points.as_ref().ok_or("Missing compact first-points member")?;
        let first = compact::decode_first(packed, &old.old_present)
            .map_err(|_| FIRST_POINTS_ERROR.to_string())?;
        let origin = match old.catalog.origin {
            1 => crate::takm::FirstPointsOrigin::Recorded,
            2 => crate::takm::FirstPointsOrigin::Imported,
            _ => return Err("invalid compact origin".into()),
        };
        let tracks = first
            .tracks
            .into_iter()
            .map(|track| crate::edit::ReconstructTrack {
                number: track.number.map(|number| number.to_string()),
                uid: track.uid,
                frames: track.frames,
                positions: track.xyz,
            })
            .collect();
        Ok(Some((
            crate::edit::ReconstructInput {
                first_frame: first.start,
                last_frame: first.stop,
                frame_rate: Some(first.rate),
                tracks,
            },
            origin,
        )))
    }
}

fn changed_slices(
    old: &OldCompact,
    new_catalog: &compact::Catalog,
    new_slices: &[Vec<u8>; 9],
) -> Vec<(String, Vec<u8>, String, usize)> {
    let old_desc = descriptors(&old.catalog);
    let new_desc = descriptors(new_catalog);
    let mut changed = Vec::new();
    for (i, key) in compact::KEYS.iter().enumerate() {
        let digest = sha_hex(&new_slices[i]);
        if digest == old_desc[i].3 && new_slices[i].len() == old_desc[i].1 {
            continue;
        }
        changed.push((
            (*key).to_string(),
            new_slices[i].clone(),
            new_desc[i].0.clone(),
            new_desc[i].2,
        ));
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tak::channels::{iter_channel_inventory, CHANNELS_HEADER};

    const ROTATION_UID: [u8; 16] = [12; 16];

    fn rotation_record(frames: u32) -> Vec<u8> {
        let kind = b"QuaternionChannel";
        let mut out = (kind.len() as u16).to_le_bytes().to_vec();
        out.extend_from_slice(kind);
        out.push(4);
        let name: Vec<u16> = "Rotation".encode_utf16().collect();
        out.extend((name.len() as u16).to_le_bytes());
        for unit in name { out.extend(unit.to_le_bytes()); }
        out.extend(ROTATION_UID);
        let identity: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
        for value in identity { out.extend(value.to_le_bytes()); }
        out.extend(frames.to_le_bytes());
        for frame in 0..frames {
            out.extend(frame.to_le_bytes());
            for value in identity { out.extend(value.to_le_bytes()); }
        }
        out
    }

    // compact_pair_take with a rigid body Rotation channel. Rotation and devices precede
    // the marker suffix so the channel reader accepts the foreign channel; the minimal
    // two-marker node header gives marker editing a base prefix to check against.
    fn rotation_compact_archive() -> Vec<u8> {
        let pair = crate::takm::v2::compact_pair_take(30);
        let container = crate::tak::container::Container::parse(&pair).unwrap();
        let mut streams = Vec::new();
        for (name, entry) in container.streams().unwrap() {
            let mut bytes = container.read_stream(entry).unwrap();
            if name == "Nodes.dat" {
                let mut nodes = vec![2, 2, 0, 0, 0];
                nodes.extend_from_slice(&bytes);
                bytes = nodes;
            } else if name == "Channels.dat" {
                let records = iter_channel_inventory(&bytes).unwrap();
                let mut rebuilt = CHANNELS_HEADER.to_vec();
                rebuilt.extend(((records.len() + 1) as u32).to_le_bytes());
                rebuilt.extend(rotation_record(30));
                for record in records.iter().filter(|r| r.name.starts_with("AnalogChannel")) {
                    rebuilt.extend_from_slice(&bytes[record.start..record.end]);
                }
                for record in records.iter().filter(|r| !r.name.starts_with("AnalogChannel")) {
                    rebuilt.extend_from_slice(&bytes[record.start..record.end]);
                }
                bytes = rebuilt;
            }
            streams.push((name, bytes));
        }
        let refs: Vec<(&str, Vec<u8>)> = streams.iter().map(|(n, b)| (n.as_str(), b.clone())).collect();
        let raw = crate::sample_tak::cfb(&refs);
        let mut legacy = Vec::new();
        crate::takm::write(&mut legacy, &raw, "rotation.tak", "test").unwrap();
        let mut hybrid = Vec::new();
        crate::takm::write_v2_from_v1(&mut hybrid, &legacy).unwrap();
        crate::takm::v2::compact_from_hybrid(&hybrid, crate::takm::FirstPointsOrigin::Recorded).unwrap()
    }

    fn saved_channel_stream(path: &std::path::Path) -> Vec<u8> {
        let file = std::fs::File::open(path).unwrap();
        let len = file.metadata().unwrap().len();
        let archive = crate::takm::v2::Archive::open(&file, len).unwrap();
        let fixed = archive.restore().unwrap();
        let logical = Logical::parse(&fixed).unwrap();
        let row = logical.index.streams.iter().find(|row| row.name == "Channels.dat").unwrap();
        logical.stream(row).to_vec()
    }

    fn saved_channels(path: &std::path::Path) -> Vec<(String, [u8; 16], Vec<u8>)> {
        let bytes = saved_channel_stream(path);
        iter_channel_inventory(&bytes).unwrap().into_iter()
            .map(|r| (r.name, r.uid, bytes[r.start..r.end].to_vec()))
            .collect()
    }

    fn open_compact_doc(path: &std::path::Path, loaded: &crate::remote::RemoteTake) -> crate::edit::EditDocument {
        let (prepared, _) = loaded.edit_streams.prepare(path, loaded.take.file_size as usize).unwrap();
        let mut doc = crate::edit::EditDocument::unloaded(path.to_path_buf());
        doc.install_prepared(doc.revision(), prepared).unwrap();
        doc
    }

    #[test]
    fn compact_save_keeps_rotation_and_device_channels_once() {
        let dir = crate::test_support::TempDir::new("compact_merge_channels");
        let cancel = CancelToken::default();
        for command_parts in [false, true] {
            let path = dir.join(if command_parts { "parts.takm" } else { "window.takm" });
            std::fs::write(&path, rotation_compact_archive()).unwrap();
            let before = saved_channels(&path);
            assert_eq!(before.iter().filter(|(name, _, _)| name == "Rotation").count(), 1);
            assert_eq!(before.iter().filter(|(name, _, _)| name.starts_with("AnalogChannel")).count(), 8);
            let before_non_marker: Vec<_> = before.iter().filter(|(name, _, _)| name != "Translation").cloned().collect();
            let full = saved_channel_stream(&path);
            assert_eq!(merge_channels(&full, &full).unwrap(), full, "a full patch must not duplicate old channels");
            let mut remote = RemoteSession::local_for_test("");
            let loaded = remote.open(path.to_str().unwrap(), &cancel).unwrap();
            let mut doc = open_compact_doc(&path, &loaded);
            crate::edit::shift_first_sample(&mut doc, 0.125);
            let state = doc.snapshot();
            if command_parts {
                let (nodes, channels) = loaded.edit_streams.serialize(&state).unwrap();
                remote.save_patch_parts(&loaded.source, &nodes, &channels, &[], &cancel).unwrap();
            } else {
                remote.save_patch(&loaded.source, &state, &loaded.edit_streams, &[], &cancel).unwrap();
            }
            let after = saved_channels(&path);
            let names: Vec<&str> = after.iter().map(|(name, _, _)| name.as_str()).collect();
            assert_eq!(names.iter().filter(|&&name| name == "Rotation").count(), 1,
                "command_parts={command_parts}: {names:?}");
            assert_eq!(names.iter().filter(|&&name| name.starts_with("AnalogChannel")).count(), 8,
                "command_parts={command_parts}: {names:?}");
            assert_eq!(after.len(), before.len(), "command_parts={command_parts}: {names:?}");
            let after_non_marker: Vec<_> = after.iter().filter(|(name, _, _)| name != "Translation").cloned().collect();
            assert_eq!(after_non_marker, before_non_marker, "command_parts={command_parts}");
            let mut reopened_session = RemoteSession::local_for_test("");
            let reopened = reopened_session.open(path.to_str().unwrap(), &cancel).unwrap();
            assert_eq!(reopened.take.trajectories.len(), 2);
            let reopened_channels = iter_channel_inventory(&reopened.edit_streams.channels).unwrap();
            assert_eq!(reopened_channels.iter().filter(|r| r.name == "Rotation").count(), 1);
            assert_eq!(reopened_channels.len(), 3);
        }
    }
}
