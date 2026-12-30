//! TAKM marker saves. Run all functions in this module on a worker thread.
use super::{DocumentSnapshot, EditError, PreparedInput, Revision};
use crate::{comments, tak, takm};
use crate::tak::Uid;
use crate::file_stamp;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

mod streaming;
#[cfg(test)]
mod definition_tests;
#[cfg(test)]
mod reuse_tests;
#[cfg(test)]
mod timing_probe;
mod progress;
mod recordings;
pub use recordings::{remove_recordings, restore_recordings, Refused, Removed, Swapped};
pub use progress::{save_bound_progress, save_progress, ProgressSaved, ProgressSource};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(1);
fn error(e: impl std::fmt::Display) -> EditError { EditError::Other(e.to_string()) }
fn conflict() -> EditError { EditError::FileChangedOnDisk }
fn journal_too_long() -> EditError { error("TAKM Comment journal exceeds the byte limit") }
/// A compact save that cannot keep its first points leaves the file unchanged.
pub(super) const FIRST_POINTS_UNSAVED: &str = "첫 마커 위치를 지킬 수 없어 저장하지 않았어요. 파일은 그대로예요.";
pub(super) fn first_points_error() -> EditError { error(FIRST_POINTS_UNSAVED) }

pub(super) fn journal_start(len: u64, fixed: u64) -> Result<u64, EditError> {
    let start = takm::v2_write::comment_header(fixed);
    if len.checked_sub(start).ok_or_else(conflict)? > takm::v2_write::MAX_JOURNAL as u64 {
        return Err(journal_too_long());
    }
    Ok(start)
}

pub(super) fn source_error(reason: EditError) -> EditError {
    if reason == journal_too_long() { reason } else { conflict() }
}

/// Selectively read streams + layout fingerprint captured on a worker. Deferred payloads
/// are verified during v1 save passthrough. For v2, use the verified archive seal.
/// Comment-only appends do not change a TAKM version; other changes do. A missing target is
/// a version too. Capture before loading, and compare again after loading, on a worker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileVersion { path: PathBuf, digest: Option<[u8; 32]> }
impl FileVersion {
    /// Create-only callers pin the parent and keep the final component literal.
    /// Never adopt an existing destination's digest, even if it appears later.
    pub fn vacant(path: &Path) -> Result<Self, EditError> {
        let parent = path.parent().ok_or(EditError::UnsupportedLayout)?;
        let name = path.file_name().ok_or(EditError::UnsupportedLayout)?;
        let candidate = takm::canonical_target(parent).map_err(error)?.join(name);
        match std::fs::symlink_metadata(&candidate) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self { path: candidate, digest: None }),
            Ok(_) => Err(error("이미 쓰고 있는 이름이에요. 새 파일 이름을 지정해 주세요.")),
            Err(e) => Err(error(e)),
        }
    }

    pub fn capture(path: &Path) -> Result<Self, EditError> {
        let path = takm::canonical_target(path).map_err(error)?;
        let digest = match File::open(&path) {
            Ok(file) => {
                let len = file.metadata().map_err(error)?.len();
                if takm::v2::is_archive(&file, len).map_err(error)? {
                    let archive = takm::v2::Archive::open(&file, len).map_err(error)?;
                    Some(archive.verify_seal().map_err(error)?.1)
                } else {
                    Some(super::source::Source::read(&path)?.digest(&path)?)
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(error(e)),
        };
        Ok(Self { path, digest })
    }
    /// Decode the exact streams checked against the prepared (or last saved) document.
    pub(crate) fn export_streams<R>(&self, file: &File, decode: impl FnOnce(usize, &[u8], &[u8], &[u8]) -> tak::Result<R>) -> Result<R, EditError> {
        let len = file.metadata().map_err(error)?.len();
        if takm::v2::is_archive(file, len).map_err(error)? {
            let mut archive = takm::v2::Archive::open(file, len).map_err(error)?;
            if Some(archive.verify_for_save().map_err(error)?.1) != self.digest { return Err(conflict()); }
            return archive.with_streams(decode).map_err(error);
        }
        let mut source = super::source::Source::load_open(file, None, false, None)?;
        if Some(source.digest_using(|| file.metadata())?) != self.digest { return Err(conflict()); }
        // Preparation skips device payloads. Fill only those holes from this handle.
        for stream in &mut source.streams {
            for &(start, end) in &stream.deferred {
                let bytes = stream.map.read(file, start, end).map_err(error)?;
                stream.bytes[start as usize..end as usize].copy_from_slice(&bytes);
            }
        }
        if source.seal.is_some() { source.verify_resident()?; }
        decode(len as usize, &source.unique("Nodes.dat")?.bytes, &source.unique("Channels.dat")?.bytes,
            &source.unique("MetaData.dat")?.bytes).map_err(error)
    }

    pub fn exists(&self) -> bool { self.digest.is_some() }
    pub fn path(&self) -> &Path { &self.path }
    pub(super) fn same_content(&self, other: &Self) -> bool { self.digest.is_some() && self.digest == other.digest }

    pub(super) fn from_edit_source(path: PathBuf, source: &super::source::Source) -> Result<Self, EditError> {
        let digest = Some(match source.archive_digest {
            Some(seal) => seal,
            None => source.digest(&path)?,
        });
        Ok(Self { path, digest })
    }
}

/// Worker snapshot of the name confirmed for Save As, before waiting for an
/// earlier save. FileVersion alone deliberately allows Comment-only changes.
#[derive(Clone, Debug)]
pub struct DestinationCheck {
    version: FileVersion,
    guard: Option<[u8; 32]>,
}

impl DestinationCheck {
    pub fn capture(path: &Path) -> Result<Self, EditError> {
        let resolved = takm::canonical_target(path).map_err(error)?;
        let file = match File::open(&resolved) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self { version: FileVersion::vacant(path)?, guard: None });
            }
            Err(e) => return Err(error(e)),
        };
        let before = file_stamp::of(&file.metadata().map_err(error)?);
        let number = file_stamp::number(&file).map_err(error)?;
        let (digest, seal, start) = if takm::v2::is_archive(&file, before.0).map_err(error)? {
            let archive = takm::v2::Archive::open(&file, before.0).map_err(error)?;
            let (fixed, seal) = archive.verify_seal().map_err(error)?;
            let start = journal_start(before.0, fixed)?;
            (seal, seal, Some(start))
        } else {
            let source = super::source::Source::read_for_save(&resolved)?;
            let digest = source.digest(&resolved)?;
            (digest, source.seal.unwrap_or(digest), source.seal.map(|_| source.tail_start))
        };
        let guard = journal_guard(file, seal, start)?;
        let current = File::open(path).map_err(|_| conflict())?;
        if file_stamp::number(&current).map_err(error)? != number
            || file_stamp::of(&current.metadata().map_err(error)?) != before {
            return Err(conflict());
        }
        Ok(Self { version: FileVersion { path: resolved, digest: Some(digest) }, guard: Some(guard) })
    }

    pub fn version(&self) -> &FileVersion { &self.version }
}

/// A previously captured file that can no longer be read or verified is also a conflict.
fn check_version(path: &Path, expected: &FileVersion) -> Result<(), EditError> {
    let current = if expected.exists() { FileVersion::capture(path) } else { FileVersion::vacant(path) };
    match current {
        Ok(current) if current == *expected => Ok(()),
        _ => Err(conflict()),
    }
}
struct HashWriter<'a>(&'a mut Sha256);
impl Write for HashWriter<'_> {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { self.0.update(b); Ok(b.len()) }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}

/// Choose a first default destination. Existing siblings and open documents are never
/// overwritten. A protected source requires the caller to ask for a permitted Save As path.
pub fn default_destination(source: &Path, open_documents: &[PathBuf]) -> Result<PathBuf, EditError> {
    if source.to_string_lossy().contains("://") { return Err(error("원격 파일은 저장할 수 없어요")); }
    if takm::is_takm_path(source) {
        if takm::in_input(source) { return Err(error("input/ 보호: 다른 이름으로 저장해야 해요")); }
        return takm::canonical_target(source).map_err(error);
    }
    if !tak::is_take_path(source) { return Err(error("TAK 또는 TAKM 파일이 아니에요")); }
    let initial = takm::path_for(source, None);
    if takm::in_input(&initial) { return Err(error("input/ 보호: 다른 이름으로 저장해야 해요")); }
    let occupied = |p: &Path| -> Result<bool, EditError> {
        let canonical = takm::canonical_target(p).map_err(error)?;
        Ok(p.exists() || open_documents.iter().any(|o| takm::canonical_target(o).ok().as_ref() == Some(&canonical)))
    };
    if !occupied(&initial)? { return Ok(initial); }
    let stem = source.file_stem().ok_or_else(|| error("파일 이름이 없어요"))?.to_string_lossy();
    for n in 0u32.. {
        let suffix = if n == 0 { "_edited".to_owned() } else { format!("_edited_{n}") };
        let candidate = source.with_file_name(format!("{stem}{suffix}.takm"));
        if !occupied(&candidate)? { return Ok(candidate); }
    }
    Err(error("저장 이름을 만들 수 없어요"))
}

#[derive(Clone, Debug)]
pub struct SaveRequest {
    pub snapshot: DocumentSnapshot,
    pub source: PathBuf,
    pub destination: PathBuf,
    /// Version captured before/after loading, or returned by the previous successful save.
    pub expected_source: FileVersion,
    /// Version at destination selection; use an absent version for a new path.
    pub expected_destination: FileVersion,
}
#[derive(Clone, Debug)]
pub struct SaveOutcome {
    pub destination: PathBuf,
    pub written_revision: Revision,
    pub fixed_len: u64,
    pub version: FileVersion,
}
/// Only mark the written snapshot saved after success, even if newer edits exist.
#[derive(Clone, Copy, Debug, Default)]
pub struct TakmSave;

/// Where the records that marker edits do not hold come from.
pub enum Records<'a> {
    /// The source file, plus Comments that could not be written to it.
    File(&'a [comments::Event]),
    /// Same source and Comment rules as File. A matching layout 2 copy can
    /// supply the decoded streams after the on-disk body passes verification.
    Prepared(&'a super::rescue::Rescue, &'a [comments::Event]),
    /// Memory only: the source is gone or holds something else. With the Comments as shown.
    Memory(&'a super::rescue::Rescue, &'a [comments::Comment]),
}

impl TakmSave {
    /// A save that nothing can stop, with the records of the source file and no waiting Comments.
    pub fn save(&self, request: SaveRequest) -> Result<SaveOutcome, EditError> {
        save_inner(request, &Records::File(&[]), |_| Ok(()))
    }

    /// Abort before replacement when a viewer discards a pending save.
    pub fn save_cancellable(&self, request: SaveRequest, records: &Records<'_>, cancelled: &AtomicBool) -> Result<SaveOutcome, EditError> {
        self.save_with_recovery(request, records, cancelled).map(|(saved, _)| saved)
    }

    pub fn save_with_recovery(&self, request: SaveRequest, records: &Records<'_>, cancelled: &AtomicBool)
        -> Result<(SaveOutcome, super::rescue::Rescue), EditError> {
        save_verified(request, records, None, |_| check_cancelled(cancelled))
    }

    pub fn save_with_target_check(&self, request: SaveRequest, records: &Records<'_>, cancelled: &AtomicBool, check: &DestinationCheck)
        -> Result<(SaveOutcome, super::rescue::Rescue), EditError> {
        save_verified(request, records, Some(check), |_| check_cancelled(cancelled))
    }
}

fn check_cancelled(cancelled: &AtomicBool) -> Result<(), EditError> {
    if cancelled.load(Ordering::Acquire) { Err(error("Save cancelled")) } else { Ok(()) }
}

#[cfg(test)]
struct SourceStream { name: String, index: usize, bytes: Vec<u8> }
#[cfg(test)]
struct SourceData { streams: Vec<SourceStream>, table: Value, tail: Vec<u8> }
#[cfg(test)]
fn source_data(path: &Path) -> Result<SourceData, EditError> {
    let raw = std::fs::read(path).map_err(error)?;
    if takm::is_takm_path(path) {
        let file = File::open(path).map_err(error)?;
        if takm::v2::is_archive(&file, raw.len() as u64).map_err(error)? {
            let (fixed, tail, _) = takm::restore_for_write(&file, raw.len() as u64).map_err(error)?;
            let logical = takm::v2_write::Logical::parse(&fixed).map_err(error)?;
            let streams = logical.index.streams.iter().map(|row| SourceStream {
                name: row.name.clone(), index: row.index, bytes: logical.stream(row).to_vec(),
            }).collect();
            return Ok(SourceData { streams, table: logical.table, tail });
        }
        let index = takm::read_index_path(path).map_err(error)?;
        let table_offset = u64::from_le_bytes(raw[16..24].try_into().map_err(error)?) as usize;
        let fixed = usize::try_from(index.fixed_len).map_err(error)?;
        let table: Value = serde_json::from_slice(raw.get(table_offset..fixed).ok_or(EditError::UnsupportedLayout)?).map_err(error)?;
        let mut streams = Vec::new();
        for s in index.streams {
            let a = usize::try_from(s.offset).map_err(error)?;
            let b = a.checked_add(usize::try_from(s.size).map_err(error)?).ok_or(EditError::UnsupportedLayout)?;
            streams.push(SourceStream { name: s.name, index: s.index, bytes: raw.get(a..b).ok_or(EditError::UnsupportedLayout)?.to_vec() });
        }
        let tail_start = fixed.checked_add(takm::SEAL_LEN as usize).ok_or(EditError::UnsupportedLayout)?;
        Ok(SourceData { streams, table, tail: raw.get(tail_start..).ok_or(EditError::UnsupportedLayout)?.to_vec() })
    } else if tak::is_take_path(path) {
        let c = tak::container::Container::parse(&raw).map_err(error)?;
        let entries = c.streams().map_err(error)?;
        let mut streams = Vec::new();
        let mut dropped = Vec::new();
        for (index, (name, entry)) in entries.iter().enumerate() {
            let bytes = c.read_stream(*entry).map_err(error)?;
            if name == takm::CAMERA_STREAM {
                dropped.push(json!({"name": name, "index": index, "size": bytes.len(), "sha256": format!("{:x}", Sha256::digest(&bytes))}));
            } else { streams.push(SourceStream { name: name.clone(), index, bytes }); }
        }
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let made_at = comments::iso_time(comments::civil_from_unix(secs), 0);
        let table = json!({"format":"takm", "layout":takm::LAYOUT,
            "made_by":format!("tak_viewer {}", env!("CARGO_PKG_VERSION")), "made_at":made_at,
            "source":{"name":name, "size":raw.len(), "sha256":format!("{:x}", Sha256::digest(&raw))},
            "streams":[], "dropped":dropped});
        let mut tail = comments::header_line().into_bytes();
        if let Some(parsed) = comments::read(&comments::path_for(path)).map_err(error)? {
            for e in parsed.events { tail.extend_from_slice(comments::encode(&e).as_bytes()); }
        }
        Ok(SourceData { streams, table, tail })
    } else { Err(error("원본이 TAK 또는 TAKM이 아니에요")) }
}

/// Obtain the exact original streams needed by `VerifiedCreation`. Capture and retain the
/// source version before/after loading the editable document; do not substitute a later save.
pub fn read_creation_streams(path: &Path, expected: &FileVersion) -> Result<(Vec<u8>, Vec<u8>), EditError> {
    let path = takm::canonical_target(path).map_err(error)?;
    let _guard = if takm::is_takm_path(&path) && !takm::in_input(&path) {
        Some(takm::lock_path(&path).map_err(error)?)
    } else { None };
    if FileVersion::capture(&path)? != *expected { return Err(conflict()); }
    let data = super::source::Source::read(&path)?;
    let nodes = data.unique("Nodes.dat")?.bytes.clone();
    let channels = data.unique("Channels.dat")?.bytes.clone();
    if FileVersion::capture(&path)? != *expected { return Err(conflict()); }
    Ok((nodes, channels))
}

#[cfg(test)]
fn unique_stream(streams: &[SourceStream], name: &str) -> Result<usize, EditError> {
    let mut found = streams.iter().enumerate().filter(|(_, s)| s.name == name);
    let i = found.next().ok_or(EditError::UnsupportedLayout)?.0;
    if found.next().is_some() { return Err(EditError::UnsupportedLayout); }
    Ok(i)
}
fn change_count(bytes: &mut [u8], at: usize, delta: i64) -> Result<(), EditError> {
    let count = bytes.get_mut(at..at + 4).ok_or(EditError::UnsupportedLayout)?;
    let original = u32::from_le_bytes(count.try_into().map_err(error)?) as i64;
    let value = u32::try_from(original + delta).map_err(error)?;
    count.copy_from_slice(&value.to_le_bytes());
    Ok(())
}

// Check both sides against the original, including when a save already contains
// edits now undone. Only this document's generated headers may follow the prefix.
fn definition_parents(snapshot: &DocumentSnapshot, src: &[u8], dst: &[u8])
    -> Result<(HashSet<tak::Uid>, i64, i64), EditError>
{
    snapshot.input().ok_or(EditError::NotLoaded)?;
    let base = snapshot.base_nodes_prefix();
    if dst.get(..5) != base.get(..5) { return Err(conflict()); }
    if src.get(5..) == base.get(5..) && dst == base {
        return Ok((HashSet::new(), 0, 0));
    }
    let tables = |b: &[u8]| tak::nodes::collect_groups(b, |g,r| (g.uid,r)).map_err(error);
    let original = tables(base)?;
    let check = |bytes: &[u8]| {
        let rows = tables(bytes)?;
        if rows.len() < original.len() { return Err(conflict()); }
        let mut index = HashMap::new();
        let (mut i,mut j) = (5,5);
        for ((uid,x),(other,y)) in original.iter().zip(&rows) {
            if uid != other || base.get(i..x.start) != bytes.get(j..y.start) { return Err(conflict()); }
            (i,j) = (x.end,y.end);
            if index.insert(*uid, y.clone()).is_some() { return Err(conflict()); }
        }
        let tail = base.get(i..).ok_or_else(conflict)?;
        if !bytes.get(j..).is_some_and(|b| b.starts_with(tail)) { return Err(conflict()); }
        j += tail.len();
        for (uid,y) in &rows[original.len()..] {
            let header = snapshot.created_group(*uid).ok_or_else(conflict)?;
            if bytes.get(j..y.start) != Some(header.as_ref()) || index.insert(*uid,y.clone()).is_some() {
                return Err(conflict());
            }
            j = y.end;
        }
        if j != bytes.len() { return Err(conflict()); }
        Ok(index)
    };
    let a = check(src)?;
    let b = check(dst)?;
    let parents = a.keys().chain(b.keys()).copied().filter(|uid|
        a.get(uid).map(|x| &src[x.clone()]) != b.get(uid).map(|y| &dst[y.clone()])
    ).collect();
    Ok((parents, (a.len() - original.len()) as i64, (b.len() - original.len()) as i64))
}

// Count from the immutable active base, independent of deltas used to write the file.
pub(super) fn verify_counts(base_nodes: &[u8], base_channels: &[u8], base_tracks: usize,
    nodes: &[u8], channels: &[u8], tracks: usize, groups_added: i64) -> Result<(), EditError>
{
    let delta = tracks as i64 - base_tracks as i64;
    for (base, actual, at, change) in [
        (base_nodes, nodes, 1, delta + groups_added),
        (base_channels, channels, 6, delta),
    ] {
        let mut expected = base.get(..at + 4).ok_or_else(conflict)?.to_vec();
        change_count(&mut expected, at, change)?;
        if !actual.starts_with(&expected) { return Err(conflict()); }
    }
    Ok(())
}

// After a save and undo, either side may have the original JSON escaping.
// Compare both records with only the editable fields replaced by common values.
fn verify_definition_node(node: &tak::nodes::MarkerNode, raw: &[u8], target: &super::RawTrack) -> Result<(), EditError> {
    let mut disk = target.clone();
    disk.name.clone_from(&node.name);
    disk.label = node.parent.zip(node.slot).and_then(|(parent,slot)| {
        (parent != [0;16]).then_some(super::LabelKey { parent, slot })
    });
    disk.records.node = raw.into();
    let normalize = |t: &super::RawTrack| super::label::renamed_node(t, "Marker", t.uid, [0;16], 0);
    if normalize(&disk)? != normalize(target)? { return Err(conflict()); }
    Ok(())
}

struct BaseCandidate<'a> {
    tracks: &'a [super::RawTrack],
    active: bool,
}

fn marker_span(nodes: &[u8], prop: &tak::nodes::PropRecord) -> Result<(usize, usize), EditError> {
    let end = prop.end.checked_add(68).ok_or(EditError::UnsupportedLayout)?;
    if prop.start > end || end > nodes.len() { return Err(EditError::UnsupportedLayout); }
    Ok((prop.start, end))
}

// A source marker set that is not the active base must belong to a base this document
// registered. Superseded bases may carry saved definition-only node changes.
fn source_matches_base(candidate: &BaseCandidate<'_>, parsed: &[tak::nodes::MarkerNode],
    spans: &[(usize, usize)], nodes: &[u8], created: &HashSet<Uid>) -> bool
{
    let mut seen = HashSet::new();
    for (node, &(start, end)) in parsed.iter().zip(spans) {
        let raw = &nodes[start..end];
        if let Some(base) = candidate.tracks.iter().find(|track| track.uid == node.uid) {
            if !seen.insert(node.uid) { return false; }
            if raw != base.records.node.as_ref() {
                if candidate.active || !base.records.serialization_verified { return false; }
                if verify_definition_node(node, raw, base).is_err() { return false; }
            }
        } else if !created.contains(&node.uid) {
            return false;
        }
    }
    seen.len() == candidate.tracks.len()
}

fn output_track_safe(track: &super::RawTrack, bases: &[BaseCandidate<'_>]) -> bool {
    if super::label::strict_track(track).is_ok() { return true; }
    bases.iter().any(|base| base.tracks.iter().any(|old| {
        old.uid == track.uid && old.name == track.name && old.label == track.label
            && old.records == track.records && old.samples == track.samples
    }))
}

/// Whether a kept channel belongs to `uid` or names it. Samples are no names: the short id of a
/// recorded marker occurs in device data by chance.
fn used_by_channel<'a>(records: impl IntoIterator<Item = &'a tak::channels::ChannelRecord>, channels: &[u8], uid: &Uid) -> bool {
    records.into_iter().any(|rec| rec.uid == *uid || channels[rec.start..rec.data_start].windows(16).any(|w| w == uid))
}

/// Rewrite verified declarations, linked nodes and marker Translation records.
pub(crate) fn serialize_markers(snapshot: &DocumentSnapshot, nodes: &[u8], channels: &[u8]) -> Result<(Vec<u8>, Vec<u8>), EditError> {
    let input = snapshot.input().ok_or(EditError::NotLoaded)?;
    if nodes.len() < 5 || channels.len() < 10 { return Err(EditError::UnsupportedLayout); }
    let assets = tak::nodes::skeleton_asset_set(nodes).map_err(error)?;
    let parsed = tak::nodes::parse_marker_nodes(nodes, &assets).map_err(error)?;
    let props = tak::nodes::property_records(nodes, &tak::nodes::MARKER_SIGNATURES).map_err(error)?;
    if parsed.len() != props.len() || props.is_empty() { return Err(EditError::UnsupportedLayout); }
    let base_tracks = snapshot.base_tracks();
    let original: HashMap<_, _> = base_tracks.iter().map(|t| (t.uid, t)).collect();
    if original.len() != base_tracks.len() { return Err(EditError::DuplicateUid); }
    let mut present = HashSet::new();
    for node in &parsed { if !present.insert(node.uid) { return Err(EditError::DuplicateUid); } }
    let prefix_end = props[0].start;
    let prefix = snapshot.definition_prefix().unwrap_or(snapshot.base_nodes_prefix());
    if prefix.len() < 5 { return Err(EditError::UnsupportedLayout); }
    let (parents, old_sets, new_sets) = definition_parents(snapshot, &nodes[..prefix_end], prefix)?;
    verify_counts(snapshot.base_nodes_prefix(), snapshot.base_channels_prefix(), base_tracks.len(),
        nodes, channels, parsed.len(), old_sets)?;
    let spans = props.iter().map(|prop| marker_span(nodes, prop)).collect::<Result<Vec<_>, _>>()?;
    let mut previous_end = prefix_end;
    for &(start, end) in &spans {
        if start < previous_end { return Err(EditError::UnsupportedLayout); }
        previous_end = end;
    }
    let source_uids: HashSet<Uid> = parsed.iter().map(|node| node.uid).collect();
    // An ordinary document always keeps the original checks. Only a replaced marker base
    // may rebuild the marker set from a source that matches a registered base.
    let (base_missing, node_conflict, order_differs) = if snapshot.has_replaced_base() {
        let base_order: Vec<Uid> = base_tracks.iter().map(|track| track.uid).collect();
        let source_base_order: Vec<Uid> = parsed.iter().map(|node| node.uid)
            .filter(|uid| original.contains_key(uid)).collect();
        let base_missing = base_order.iter().any(|uid| !source_uids.contains(uid));
        let mut node_conflict = false;
        for (node, &(start, end)) in parsed.iter().zip(&spans) {
            let Some(t) = original.get(&node.uid) else { continue };
            let raw = &nodes[start..end];
            if t.records.serialization_verified && raw != t.records.node.as_ref() {
                let allowed = node.parent.is_some_and(|p| parents.contains(&p))
                    || t.label.is_some_and(|k| parents.contains(&k.parent));
                if !allowed { node_conflict = true; }
            }
        }
        let order_differs = !base_missing && source_base_order != base_order;
        (base_missing, node_conflict, order_differs)
    } else {
        (false, false, false)
    };
    if base_missing || node_conflict || order_differs {
        let replaced = snapshot.replaced_bases();
        let active_replaced = snapshot.active_marker_base();
        let mut candidates = Vec::with_capacity(1 + replaced.len());
        candidates.push(BaseCandidate { tracks: &input.tracks, active: active_replaced.is_none() });
        for base in &replaced {
            let active = active_replaced.as_ref().is_some_and(|active| Arc::ptr_eq(active, base));
            candidates.push(BaseCandidate { tracks: base.tracks(), active });
        }
        let created = snapshot.created_uids();
        if !candidates.iter().any(|candidate| source_matches_base(candidate, &parsed, &spans, nodes, &created)) {
            return Err(conflict());
        }
        for uid in snapshot.track_order() {
            let track = snapshot.track(uid).ok_or(EditError::UnsupportedLayout)?;
            if !output_track_safe(track, &candidates) { return Err(EditError::UnsupportedLayout); }
        }
        let mut gaps = Vec::new();
        let mut cursor = prefix_end;
        for &(start, end) in &spans {
            if start > cursor { gaps.extend_from_slice(&nodes[cursor..start]); }
            cursor = end;
        }
        let tail = &nodes[cursor..];
        let mut new_nodes = Vec::with_capacity(nodes.len());
        new_nodes.extend_from_slice(&nodes[..5]);
        new_nodes.extend_from_slice(&prefix[5..]);
        for uid in snapshot.track_order() {
            let track = snapshot.track(uid).ok_or(EditError::UnsupportedLayout)?;
            new_nodes.extend_from_slice(&track.records.node);
        }
        new_nodes.extend_from_slice(&gaps);
        new_nodes.extend_from_slice(tail);
        let inventory = tak::channels::iter_channel_inventory(channels).map_err(error)?;
        let mut rebuilt = channels[..10].to_vec();
        let mut seen_source = HashSet::new();
        for rec in &inventory {
            if source_uids.contains(&rec.uid) {
                if !seen_source.insert(rec.uid) || rec.kind != "Vector3fChannel" || rec.name != "Translation"
                    || rec.default(channels) != [0u8; 12] {
                    return Err(EditError::UnsupportedLayout);
                }
            } else {
                rebuilt.extend_from_slice(&channels[rec.start..rec.end]);
            }
        }
        if seen_source.len() != source_uids.len() { return Err(EditError::UnsupportedLayout); }
        let kept: Vec<_> = inventory.iter().filter(|rec| !source_uids.contains(&rec.uid)).collect();
        for uid in snapshot.track_order() {
            let track = snapshot.track(uid).ok_or(EditError::UnsupportedLayout)?;
            if track.uid == [0; 16] || track.records.node.is_empty() || track.records.translation_header.len() < 4
                || prefix.windows(16).any(|w| w == track.uid)
                || gaps.windows(16).any(|w| w == track.uid)
                || tail.windows(16).any(|w| w == track.uid)
                || used_by_channel(kept.iter().copied(), channels, &track.uid) {
                return Err(EditError::UnsupportedLayout);
            }
        }
        let track_count = snapshot.track_order().len() as i64;
        let source_count = parsed.len() as i64;
        for uid in snapshot.track_order() {
            let track = snapshot.track(uid).ok_or(EditError::UnsupportedLayout)?;
            let h = &track.records.translation_header;
            rebuilt.extend_from_slice(&h[..h.len() - 4]);
            rebuilt.extend_from_slice(&u32::try_from(track.samples.len()).map_err(error)?.to_le_bytes());
            for s in track.samples.iter() { rebuilt.extend_from_slice(&s.0); }
        }
        change_count(&mut new_nodes, 1, track_count - source_count + new_sets - old_sets)?;
        change_count(&mut rebuilt, 6, track_count - source_count)?;
        return Ok((new_nodes, rebuilt));
    }
    let mut removals = Vec::new();
    let mut replacements = Vec::new();
    let mut last_end = 0;
    for (i, node) in parsed.iter().enumerate() {
        let (start, end) = spans[i];
        last_end = end;
        let Some(t) = snapshot.track(&node.uid) else {
            if original.contains_key(&node.uid) { return Err(EditError::UnsupportedLayout); }
            // This node was written during this editing session and has since been undone or
            // emptied. The source version is checked before serialization and replacement.
            removals.push((start, end));
            continue;
        };
        let raw = &nodes[start..end];
        if t.records.serialization_verified && raw != t.records.node.as_ref() {
            if !node.parent.is_some_and(|p| parents.contains(&p))
                && !t.label.is_some_and(|k| parents.contains(&k.parent)) { return Err(conflict()); }
            verify_definition_node(node, raw, t)?;
            replacements.push((start, end, t.records.node.as_ref()));
        }
    }
    if original.keys().any(|uid| !present.contains(uid)) { return Err(conflict()); }
    let inventory = tak::channels::iter_channel_inventory(channels).map_err(error)?;
    let new_tracks: Vec<_> = snapshot.track_order().iter().filter_map(|uid| (!present.contains(uid)).then(|| snapshot.track(uid)).flatten()).collect();
    for t in &new_tracks {
        if !t.records.serialization_verified || t.uid == [0; 16] || t.records.node.is_empty()
            || nodes.windows(16).any(|w| w == t.uid) || used_by_channel(&inventory, channels, &t.uid) {
            return Err(EditError::UnsupportedLayout);
        }
    }
    let mut new_nodes = Vec::with_capacity(nodes.len());
    let mut cursor = 0;
    if !parents.is_empty() {
        new_nodes.extend_from_slice(&nodes[..5]);
        new_nodes.extend_from_slice(&prefix[5..]);
        cursor = prefix_end;
    }
    replacements.extend(removals.iter().map(|&(a,b)| (a,b,&[][..])));
    replacements.sort_unstable_by_key(|r| r.0);
    for (a,b,bytes) in replacements {
        new_nodes.extend_from_slice(&nodes[cursor..a]);
        new_nodes.extend_from_slice(bytes);
        cursor = b;
    }
    new_nodes.extend_from_slice(&nodes[cursor..last_end]);
    let appended: Vec<u8> = new_tracks.iter().flat_map(|t| t.records.node.iter().copied()).collect();
    new_nodes.extend(appended);
    new_nodes.extend_from_slice(&nodes[last_end..]);
    change_count(&mut new_nodes, 1, new_tracks.len() as i64 - removals.len() as i64 + new_sets - old_sets)?;

    let mut rebuilt = channels[..10].to_vec();
    let mut seen = HashSet::new();
    for rec in &inventory {
        if present.contains(&rec.uid) && rec.kind == "Vector3fChannel" && rec.name == "Translation" {
            if !seen.insert(rec.uid) { return Err(EditError::UnsupportedLayout); }
            if let Some(t) = snapshot.track(&rec.uid) {
                let header = &channels[rec.start..rec.data_start];
                if header.len() < 4 || t.records.translation_header.len() != header.len()
                    || t.records.translation_header[..header.len()-4] != header[..header.len()-4] { return Err(conflict()); }
                rebuilt.extend_from_slice(&header[..header.len()-4]);
                rebuilt.extend_from_slice(&u32::try_from(t.samples.len()).map_err(error)?.to_le_bytes());
                for s in t.samples.iter() { rebuilt.extend_from_slice(&s.0); }
            }
        } else {
            // Analog and all other non-marker records remain opaque, including records the
            // viewer has never opened. Saving must not depend on decoded display samples.
            rebuilt.extend_from_slice(&channels[rec.start..rec.end]);
        }
    }
    if seen != present { return Err(EditError::UnsupportedLayout); }
    for t in &new_tracks {
        let h = &t.records.translation_header;
        if h.len() < 4 { return Err(EditError::UnsupportedLayout); }
        rebuilt.extend_from_slice(&h[..h.len()-4]);
        rebuilt.extend_from_slice(&u32::try_from(t.samples.len()).map_err(error)?.to_le_bytes());
        for s in t.samples.iter() { rebuilt.extend_from_slice(&s.0); }
    }
    change_count(&mut rebuilt, 6, new_tracks.len() as i64 - removals.len() as i64)?;
    Ok((new_nodes, rebuilt))
}

#[cfg(test)]
fn write_takm(file: &mut File, source: &mut SourceData, inject: &mut impl FnMut(&str) -> Result<(), EditError>) -> Result<u64, EditError> {
    let mut offset = takm::HEADER_LEN;
    let mut entries = Vec::new();
    for s in &source.streams {
        entries.push(json!({"name":s.name, "index":s.index, "offset":offset, "size":s.bytes.len()}));
        offset = offset.checked_add(s.bytes.len() as u64).ok_or(EditError::UnsupportedLayout)?;
    }
    source.table.as_object_mut().ok_or(EditError::UnsupportedLayout)?.insert("streams".into(), entries.into());
    let table = serde_json::to_vec(&source.table).map_err(error)?;
    let fixed = offset.checked_add(table.len() as u64).ok_or(EditError::UnsupportedLayout)?;
    let mut header = [0u8; takm::HEADER_LEN as usize];
    header[..8].copy_from_slice(&takm::MAGIC);
    header[8..12].copy_from_slice(&takm::LAYOUT.to_le_bytes());
    header[16..24].copy_from_slice(&offset.to_le_bytes());
    header[24..32].copy_from_slice(&(table.len() as u64).to_le_bytes());
    header[32..40].copy_from_slice(&fixed.to_le_bytes());
    let mut h = Sha256::new();
    for (i, bytes) in std::iter::once(header.as_slice()).chain(source.streams.iter().map(|s| s.bytes.as_slice())).chain(std::iter::once(table.as_slice())).enumerate() {
        file.write_all(bytes).map_err(error)?;
        h.update(bytes);
        if i == 0 { inject("during_write")?; }
    }
    file.write_all(&h.finalize()).map_err(error)?;
    file.write_all(&source.tail).map_err(error)?;
    file.flush().map_err(error)?;
    file.sync_all().map_err(error)?;
    Ok(fixed)
}
// Bind the raw journal (including a torn suffix) to the checked body version.
fn journal_guard(mut file: File, digest: [u8;32], start: Option<u64>) -> Result<[u8;32], EditError> {
    let mut hash = Sha256::new();
    hash.update(digest);
    if let Some(offset) = start {
        file.seek(SeekFrom::Start(offset)).map_err(error)?;
        std::io::copy(&mut std::io::BufReader::with_capacity(512*1024, file), &mut HashWriter(&mut hash)).map_err(error)?;
    }
    Ok(hash.finalize().into())
}

fn checked_guard(path: &Path, expected: &FileVersion) -> Result<Option<[u8;32]>, EditError> {
    if !expected.exists() {
        check_version(path, expected)?;
        return Ok(None);
    }
    let captured = DestinationCheck::capture(path).map_err(source_error)?;
    if captured.version != *expected { return Err(conflict()); }
    Ok(captured.guard)
}

// The path may have been replaced while the old handle was being hashed. Read
// the stored seal and the entire raw journal together from the current file.
fn recheck_journal(path: &Path, (fixed, seal): (u64, [u8;32]), guard: Option<[u8;32]>) -> Result<(), EditError> {
    let file = File::open(path).map_err(|_| conflict())?;
    let (offset, at) = if takm::v2::is_archive(&file, fixed).map_err(error)? {
        (fixed + takm::v2::BLOCK as u64, journal_start(file.metadata().map_err(error)?.len(), fixed)?)
    } else { (fixed, fixed + takm::SEAL_LEN) };
    let mut stored = [0;32];
    tak::fast_read::read_exact_at(&file, &mut stored, offset).map_err(|_| conflict())?;
    if stored != seal || Some(journal_guard(file, seal, Some(at))?) != guard { return Err(conflict()); }
    Ok(())
}

// Once bound to the edit version, the original seal covers even deferred samples.
fn recheck(path: &Path, expected: &FileVersion, guard: Option<[u8;32]>) -> Result<(), EditError> {
    if takm::is_takm_path(&expected.path) {
        return recheck_journal(path, takm::verify_fixed_seal(path).map_err(|_| conflict())?, guard);
    }
    if checked_guard(path, expected)? != guard { return Err(conflict()); }
    Ok(())
}
/// Plain Korean for a failed final replace; the system text stays at the end for support.
fn replace_error(e: std::io::Error) -> EditError {
    if e.kind() == std::io::ErrorKind::PermissionDenied {
        error(format!("새 내용으로 파일을 바꾸지 못했어요. 다른 프로그램이 이 파일을 쓰고 있거나 이 폴더에 쓸 수 없어요. 파일은 그대로예요. ({e})"))
    } else { error(format!("새 내용으로 파일을 바꾸지 못했어요. 파일은 그대로예요. ({e})")) }
}
struct Temp(PathBuf);
impl Drop for Temp { fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); } }
// Both writers own their temporary file, even on a failed recheck. Only the
// caller decides when to back up, sync the directory and restore on failure.
fn save_temp(path: &Path, suffix: &str) -> Result<(Temp, PathBuf, File), EditError> {
    new_temp(path, suffix).map_err(error)
}
fn new_temp(path: &Path, suffix: &str) -> std::io::Result<(Temp, PathBuf, File)> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    loop {
        let id = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let stem = format!(".{name}.{}.{id}{suffix}", std::process::id());
        let tmp = path.with_file_name(format!("{stem}.tmp.takm"));
        match OpenOptions::new().read(true).write(true).create_new(true).open(&tmp) {
            Ok(file) => return Ok((Temp(tmp), path.with_file_name(format!("{stem}.backup")), file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}
fn backup_destination(source: &Path, path: PathBuf) -> Result<Temp, EditError> {
    match std::fs::hard_link(source, &path) {
        Ok(()) => Ok(Temp(path)),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(error(e)),
        Err(_) => {
            // Some filesystems cannot make hard links. A synced independent copy still lets
            // a failed post-replace directory sync restore the complete old destination.
            let mut source = File::open(source).map_err(error)?;
            let mut target = OpenOptions::new().write(true).create_new(true).open(&path).map_err(error)?;
            let guard = Temp(path);
            #[cfg(unix)]
            target.set_permissions(source.metadata().map_err(error)?.permissions()).map_err(error)?;
            let copied = std::io::copy(&mut source, &mut target).and_then(|_| target.sync_all());
            drop(target);
            copied.map_err(error)?;
            Ok(guard)
        }
    }
}
fn save_inner(request: SaveRequest, records: &Records<'_>, inject: impl FnMut(&str) -> Result<(), EditError>) -> Result<SaveOutcome, EditError> {
    save_verified(request, records, None, inject).map(|(saved, _)| saved)
}

fn save_verified(request: SaveRequest, records: &Records<'_>, target: Option<&DestinationCheck>,
                 mut inject: impl FnMut(&str) -> Result<(), EditError>)
    -> Result<(SaveOutcome, super::rescue::Rescue), EditError> {
    if !request.snapshot.is_loaded() { return Err(EditError::NotLoaded); }
    if request.source.to_string_lossy().contains("://") || request.destination.to_string_lossy().contains("://") { return Err(error("원격 파일은 저장할 수 없어요")); }
    let creating = !request.expected_destination.exists();
    if creating { check_version(&request.destination, &request.expected_destination)?; }
    if !takm::is_takm_path(&request.destination) || takm::in_input(&request.destination) { return Err(error("input/ 밖의 TAKM으로 저장해야 해요")); }
    let source_path = takm::canonical_target(&request.source).map_err(error)?;
    let destination = if creating { request.expected_destination.path().to_owned() }
        else { takm::canonical_target(&request.destination).map_err(error)? };
    if !takm::is_takm_path(&destination) || takm::in_input(&destination) { return Err(error("안전하지 않은 저장 경로예요")); }
    let rescue = match records { Records::Memory(rescue, list) => Some((*rescue, *list)), _ => None };
    // The name now belongs to another recording or version. Never replace that.
    if rescue.is_some() && source_path == destination && destination.exists() { return Err(conflict()); }
    if source_path == destination && tak::is_take_path(&source_path) { return Err(error("원본 TAK를 덮어쓸 수 없어요")); }
    // Wait before taking path locks: registered writer threads may need those locks in order
    // to finish events queued before this save. No UI thread may call this function.
    if tak::is_take_path(&source_path) {
        let csv = comments::path_for(&source_path);
        comments::drain_shared_writers(&[&source_path, &destination, &csv]).map_err(error)?;
    } else {
        comments::drain_shared_writers(&[&source_path, &destination]).map_err(error)?;
    }
    inject("after_drain")?;
    let mut paths = vec![destination.clone()];
    if takm::is_takm_path(&source_path) && !takm::in_input(&source_path) && source_path != destination { paths.push(source_path.clone()); }
    if tak::is_take_path(&source_path) {
        let csv = comments::path_for(&source_path);
        if !takm::in_input(&csv) { paths.push(takm::canonical_target(&csv).map_err(error)?); }
    }
    paths.sort(); paths.dedup();
    let _locks: Vec<_> = paths.iter().map(|p| takm::lock_path(p).map_err(error)).collect::<Result<_, _>>()?;
    inject("after_locks")?;
    // Save As must notice an append even during the first source read. For
    // an in-place save the source read itself captures the journal we copy.
    let shared = rescue.is_none() && source_path == destination;
    if destination != request.expected_destination.path { return Err(conflict()); }
    if target.is_some_and(|t| t.version != request.expected_destination) { return Err(conflict()); }
    let dest_before = if shared {
        if request.expected_destination != request.expected_source { return Err(conflict()); }
        None
    } else {
        let guard = checked_guard(&destination, &request.expected_destination)?;
        if target.is_some_and(|t| t.guard != guard) { return Err(conflict()); }
        guard
    };
    let (mut data, source_before) = match rescue {
        Some((rescue, list)) => {
            let mut data = streaming::Data::from_memory(rescue, list, &request.snapshot)?;
            recordings::follow_file(&mut data, rescue, list);
            (data, None)
        }
        None => {
            let mut source = match records {
                Records::Prepared(copy, _) if copy.version() == &request.expected_source
                    && copy.source.archive_digest.is_some() && source_path == copy.version().path() => {
                    let source = super::source::Source::read_prepared_archive(&source_path, copy).map_err(source_error)?;
                    #[cfg(test)]
                    inject("after_reuse")?;
                    source
                }
                _ => super::source::Source::read_for_save(&source_path).map_err(source_error)?,
            };
            let version = FileVersion::from_edit_source(source_path.clone(), &source)?;
            if version != request.expected_source { return Err(conflict()); }
            if source.seal.is_some() && source.len <= super::source::SAVE_READ_LIMIT {
                for stream in &mut source.streams { stream.deferred.clear(); }
            }
            let data = streaming::Data::read(&source_path, &request.snapshot, source)?;
            let digest = data.source.seal.or(version.digest).ok_or_else(conflict)?;
            let guard = data.source.journal_guard.unwrap_or_else(|| {
                let mut hash = Sha256::new().chain_update(digest);
                if data.source.seal.is_some() { hash.update(&data.tail); }
                hash.finalize().into()
            });
            (data, Some(guard))
        }
    };
    let dest_before = if shared { source_before } else { dest_before };
    let save_v2 = !shared || data.source.archive_digest.is_some();
    if let Records::File(events) | Records::Prepared(_, events) = records { data.add_comments(events); }
    inject("before_write")?;
    let (tmp, backup_path, mut file) = save_temp(&destination, "")?;
    #[cfg(unix)]
    if !creating {
        file.set_permissions(destination.metadata().map_err(|_| conflict())?.permissions()).map_err(error)?;
    }
    let written = inject("after_create").and_then(|()| data.write(&mut file, save_v2, &mut inject));
    drop(file);
    let fixed_len = written?;
    inject("after_write")?;
    let (actual, samples) = data.validate(&tmp.0, &request.snapshot)?;
    let written_guard = match actual.journal_guard {
        Some(guard) => guard,
        None => Sha256::new().chain_update(actual.seal.ok_or_else(conflict)?)
            .chain_update(&data.tail).finalize().into(),
    };
    drop(data); // Windows Z: cannot replace an open file.
    let version = FileVersion::from_edit_source(destination.clone(), &actual)?;
    let mut recovery = super::rescue::Rescue::new(&tmp.0, actual, version.clone())?.with_samples(samples);
    recovery.name = destination.file_name().unwrap_or_default().to_string_lossy().into_owned();
    inject("after_validate")?;
    #[cfg(unix)]
    let parent_dir = File::open(destination.parent().ok_or(EditError::UnsupportedLayout)?).map_err(error)?;
    // Keep an independently named link to the old inode until directory sync succeeds, so an
    // injected or actual sync failure can restore the old destination under the same lock.
    let backup = if creating { None } else { Some(backup_destination(&destination, backup_path)?) };
    inject("before_replace")?;
    if takm::canonical_target(&destination).map_err(error)? != destination
        || (rescue.is_none() && takm::canonical_target(&source_path).map_err(error)? != source_path) {
        return Err(conflict());
    }
    let target_body = if let Some(old) = &backup {
        if !same_file::is_same_file(&old.0, &destination).unwrap_or(false) {
            recheck(&old.0, &request.expected_destination, dest_before)?;
        }
        Some(takm::verify_fixed_seal(&destination).map_err(|_| conflict())?)
    } else { None };
    // Validation supplied the edit and recovery records. Check the physical
    // bytes again without restoring, decompressing or trusting cached members.
    recheck(&tmp.0, &version, Some(written_guard))?;
    // Save As must still see the source used above, including its last
    // incomplete Comment, even if it changed during temporary-file validation.
    if !shared && rescue.is_none() {
        recheck(&source_path, &request.expected_source, source_before)?;
    }
    if let Some(body) = target_body {
        recheck_journal(&destination, body, dest_before)?;
        std::fs::rename(&tmp.0, &destination).map_err(replace_error)?;
    } else {
        // Atomic create-if-absent; never use a replacing rename for a new destination.
        check_version(&request.destination, &request.expected_destination)?;
        takm::place_new(&tmp.0, &destination).map_err(error)?;
    }
    #[cfg(feature = "test-support")]
    use crate::test_support::{reach_save_point, SavePoint};
    #[cfg(feature = "test-support")]
    reach_save_point(&destination, SavePoint::Visible);
    let synced = inject("after_replace").and_then(|()| {
        #[cfg(feature = "test-support")]
        reach_save_point(&destination, SavePoint::Accepted);
        #[cfg(unix)]
        parent_dir.sync_all().map_err(error)?;
        #[cfg(feature = "test-support")]
        reach_save_point(&destination, SavePoint::Synced);
        Ok(())
    });
    if let Err(sync_error) = synced {
        let restored = if let Some(old) = &backup { std::fs::rename(&old.0, &destination) }
                       else { std::fs::remove_file(&destination) };
        if let Err(restore_error) = restored {
            // Keep the old inode under its backup name if rollback itself failed.
            let location = backup.as_ref().map(|old| old.0.display().to_string());
            if let Some(old) = backup { std::mem::forget(old); }
            return Err(error(format!("저장 후 복구 실패: {sync_error}; {restore_error}; 이전 파일 보관 위치: {}", location.as_deref().unwrap_or("없음"))));
        }
        #[cfg(unix)]
        let _ = parent_dir.sync_all();
        return Err(sync_error);
    }
    Ok((SaveOutcome { destination, written_revision: request.snapshot.revision(), fixed_len, version }, recovery))
}

#[cfg(test)]
mod compact_edge_tests {
    use super::*;
    use crate::edit::label::CreationStreams;
    use crate::edit::reconstruct::fixture;
    use crate::takm;
    use crate::test_support::TempDir;

    fn open_doc_full(path: &Path) -> (crate::edit::EditDocument, FileVersion, Arc<CreationStreams>) {
        let (prepared, version, rescue, _) = PreparedInput::read_local_edit_with_check(
            path, takm::canonical_target(path).unwrap(), false).unwrap();
        let mut doc = crate::edit::EditDocument::unloaded(path.to_path_buf());
        doc.install_prepared(doc.revision(), prepared).unwrap();
        (doc, version, rescue.creation().clone())
    }

    fn open_doc(path: &Path) -> (crate::edit::EditDocument, FileVersion) {
        let (doc, version, _creation) = open_doc_full(path);
        (doc, version)
    }

    fn compact_named(dir: &TempDir, name: &str) -> PathBuf {
        let tak = dir.join("named.tak");
        let tracks = vec![
            fixture::track("LASI", 100, Some(fixture::ASSET), 1, fixture::frames(0..=119, 10.0)),
            fixture::track("OLD1", 101, Some(fixture::GROUP), 0, fixture::frames(0..=119, 20.0)),
            fixture::track("Unlabeled 7", 102, None, 0, fixture::frames(0..=119, 30.0)),
        ];
        let raw = fixture::build_tak(100.0, 0, 119, true,
            &[("OpenSet", fixture::GROUP, &[("OLD1", 1), ("OLD2", 2)])], &tracks, true);
        std::fs::write(&tak, &raw).unwrap();
        let path = dir.join(name);
        let made = takm::convert(&tak, Some(dir)).unwrap().out;
        std::fs::rename(&made, &path).unwrap();
        assert!(takm::first_points(&path, &AtomicBool::new(false)).unwrap().is_some(), "compact");
        path
    }

    #[test]
    fn compact_marker_save_after_torn_comment_member_succeeds() {
        let dir = TempDir::new("save_compact_torn");
        let path = compact_named(&dir, "torn.takm");
        let bytes = std::fs::read(&path).unwrap();
        let file = File::open(&path).unwrap();
        let len = file.metadata().unwrap().len();
        let archive = takm::v2::Archive::open(&file, len).unwrap();
        let journal = archive.journal().unwrap();
        let torn_at = journal.append_offset as usize;
        drop(archive);
        let mut torn = bytes.clone();
        torn.truncate(torn_at);
        torn.extend_from_slice(&[0x41; 200]);
        std::fs::write(&path, &torn).unwrap();
        let (mut doc, version) = open_doc(&path);
        crate::edit::shift_first_sample(&mut doc, 1.0);
        let snapshot = doc.snapshot();
        TakmSave.save_cancellable(SaveRequest {
            snapshot, source: path.clone(), destination: path.clone(),
            expected_source: version.clone(), expected_destination: version,
        }, &Records::File(&[]), &AtomicBool::new(false)).unwrap();
        assert!(takm::verify_fixed(&path).is_ok());
    }

    fn zero_marker_uid_tak(dir: &TempDir) -> PathBuf {
        let tak = dir.join("zero.tak");
        let tracks = vec![
            fixture::track("Zero", 0, None, 0, fixture::frames(0..=119, 10.0)),
            fixture::track("OLD1", 101, Some(fixture::GROUP), 0, fixture::frames(0..=119, 20.0)),
            fixture::track("OLD2", 102, Some(fixture::GROUP), 1, fixture::frames(0..=119, 30.0)),
        ];
        let raw = fixture::build_tak(100.0, 0, 119, true,
            &[("OpenSet", fixture::GROUP, &[("OLD1", 1), ("OLD2", 2)])], &tracks, true);
        std::fs::write(&tak, &raw).unwrap();
        tak
    }

    #[test]
    fn zero_marker_uid_take_converts_to_ordinary_and_refuses_update() {
        let dir = TempDir::new("save_zero_marker");
        let tak = zero_marker_uid_tak(&dir);
        let path = takm::convert(&tak, Some(&dir)).unwrap().out;
        let file = File::open(&path).unwrap();
        let len = file.metadata().unwrap().len();
        let archive = takm::v2::Archive::open(&file, len).unwrap();
        assert!(!takm::v2::is_compact_catalog(archive.catalog_bytes()), "ordinary form");
        assert!(takm::first_points(&path, &AtomicBool::new(false)).unwrap().is_none(), "not compact");
        let before = std::fs::read(&path).unwrap();
        assert_eq!(takm::update_form(&path, true, &AtomicBool::new(false), None),
            takm::UpdateOutcome::Refused(takm::UpdateRefusal::ZeroMarker));
        assert_eq!(std::fs::read(&path).unwrap(), before, "dry run leaves the file");
        assert_eq!(takm::update_form(&path, false, &AtomicBool::new(false), None),
            takm::UpdateOutcome::Refused(takm::UpdateRefusal::ZeroMarker));
        assert_eq!(std::fs::read(&path).unwrap(), before, "refusal leaves the file");
    }

    #[test]
    fn zero_marker_uid_ordinary_file_takes_a_marker_edit_and_save() {
        let dir = TempDir::new("save_zero_marker_edit");
        let tak = zero_marker_uid_tak(&dir);
        let path = takm::convert(&tak, Some(&dir)).unwrap().out;
        let (mut doc, version, creation) = open_doc_full(&path);
        crate::edit::batch::apply_rows(&mut doc, br#"[{"op":"rename","target":"OLD1","name":"LEFT"}]"#,
            &creation, 1.0).unwrap();
        let snapshot = doc.snapshot();
        TakmSave.save_cancellable(SaveRequest {
            snapshot, source: path.clone(), destination: path.clone(),
            expected_source: version.clone(), expected_destination: version,
        }, &Records::File(&[]), &AtomicBool::new(false)).unwrap();
        assert!(takm::verify_fixed(&path).is_ok());
        let take = crate::tak::read_take(&path).unwrap();
        assert!(take.trajectories.iter().any(|t| t.name == "LEFT"), "renamed marker reads back");
    }

}

#[cfg(test)]
pub(crate) mod tests;
