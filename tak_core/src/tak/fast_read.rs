//! Markers-first TAK read for the viewer (goal: markers on screen within 0.3 s, files up to
//! 500 MB, also from the WSL share).
//!
//! Stage 1 (`read_take_fast`): positional reads of only what the markers need: the container
//! header, FAT, directory, `MetaData.dat`, `Nodes.dat` and the non-analog records of
//! `Channels.dat` (marker channels). Big ranges are read by several threads. The camera track
//! (`DeviceData/Track 0.trk`) and analog sample payloads are not read. The bytes go into a sparse
//! copy of the file (zero pages cost nothing until written), so the container is parsed by the
//! same `Container` code as `read_take`; the marker channels are decoded by the same
//! `channels` code from a stream that holds only the non-analog records.
//! Stage 2: `AnalogJob::split` separates structurally identified forceplates from deferred
//! non-plate channels. Each job reads only its devices on a background thread. An unsplit
//! `AnalogJob::run` reconstructs the whole stream for the complete dump/check path.
//! Stage 1 + stage 2 = `read_take` (checked: `--dump-fast` == `--dump`).
//! Anything unexpected (other container layout, unknown channel record, ...) -> `read_take`.
//! Read-only like `read_take`: fails if the file size or modification time changes.
//! A `.takm` (`crate::takm`) goes the same way: its stream table says where each stream lies
//! (one piece of the file instead of a sector chain, `StreamMap::flat`), then the same walk and
//! decode. A `.takm` may grow at its end (Comment tail), so for it the check is only that the
//! file is not shorter than its fixed part.

use crate::file_stamp::{self, FileStamp};
use crate::takm::v2::{self, AnalogKind, Archive, Decoder};

use super::channels::{decode_header, device_groups, Header, HeaderError, Numbering, CHANNELS_HEADER};
use super::container::{follow, sparse_fat, u16_at, u32_at, words, Container, MAGIC};
use super::nodes::{device_of_channels, shared_uid};
use super::{decode_analog, decode_markers, decode_markers_prepared, err, AnalogChannel, AnalogDevice, Result, Take, Uid};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Largest single positional read; big ranges are cut into pieces of this size.
const CHUNK: usize = 2 << 20;
/// Maximum single-file read width; extra readers share a process-wide budget.
const THREADS: usize = 8;
/// Every supported kind has at least this many header bytes, even with an empty property:
/// uint16 type length + FloatChannel (12) + version/name length (3) + UID (16) + f32/count (8).
const MIN_HEADER: u64 = 41;
/// Stage 1 result.
pub struct FastRead {
    /// Markers, assets, plates' geometry, label groups, and header-only analog device manifest.
    pub take: Take,
    /// Stage 2 work; None when the analog part is already in `take` (full-read fallback).
    pub analog: Option<AnalogJob>,
    /// Why the whole file was read at once, analog included. None: read in parts.
    pub fallback: Option<String>,
    /// Stage timings in ms (for `--bench`).
    pub times: Vec<(&'static str, f64)>,
    /// Compact first-points facts from the catalog; None for old files.
    pub first_points: Option<crate::takm::FirstPoints>,
}

/// Data available before exact motion in a local hybrid TAKM2.
pub struct LocalStage<'a> {
    pub take: Take,
    pub kind: LocalStageKind,
    pub first_frame: u32,
    /// Physical immutable prefix length used by Comment labels for this open.
    pub fixed_len: u64,
    /// Compact first-points facts from the catalog; None for old files.
    pub first_points: Option<crate::takm::FirstPoints>,
    pub decoder: &'a Decoder,
    pub comments: &'a crate::comments::Parsed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalStageKind {
    FirstPose,
    Preview,
}

/// Whether the local preview view will be seen before exact motion arrives.
/// `bytes_left` = decoded exact motion bytes still to read; `bytes_read` = decoded first and
/// preview motion bytes read so far; `elapsed` = reader time used for them.
pub fn preview_is_useful(bytes_left: u64, bytes_read: u64, elapsed: std::time::Duration) -> bool {
    const MIN_BYTES: u64 = 64 * 1024;
    const MIN_TIME: std::time::Duration = std::time::Duration::from_micros(100);
    const LARGE_BYTES: u64 = 4 * 1024 * 1024;
    const MIN_PREVIEW_SECS: f64 = 0.050;
    const FALLBACK_RATE: f64 = 100_000_000.0;
    if bytes_read < MIN_BYTES || elapsed < MIN_TIME {
        return bytes_left >= LARGE_BYTES;
    }
    let rate = bytes_read as f64 / elapsed.as_secs_f64();
    let expected = bytes_left as f64 / rate + bytes_left as f64 / FALLBACK_RATE;
    expected >= MIN_PREVIEW_SECS
}

/// Open a local TAKM2 in display order, then return exact markers and the deferred
/// analog job. The publisher can return an error to cancel before the next read.
/// Existing TAK, v1 and opaque-v1 use their normal exact open with no previews.
pub fn read_take_staged(
    path: &Path,
    sha: bool,
    publish: impl FnMut(LocalStage<'_>) -> Result<()>,
) -> Result<FastRead> {
    read_take_staged_inner(path, sha, publish, false, || Ok(()))
}

/// Local display open: like `read_take_staged`, but the preview view is built and published
/// only when `preview_is_useful` expects exact motion at least 50 ms away. Every preview byte
/// is still checked and reused by exact motion. `poll` runs at the skipped preview boundary.
pub fn read_take_staged_local(
    path: &Path,
    sha: bool,
    publish: impl FnMut(LocalStage<'_>) -> Result<()>,
    poll: impl FnMut() -> Result<()>,
) -> Result<FastRead> {
    read_take_staged_inner(path, sha, publish, true, poll)
}

/// Local display open using the file handle and parsed archive already open by the caller.
/// The first identity is read fresh before any stage is published.
pub fn read_take_staged_local_opened(
    path: &Path,
    file: &File,
    archive: &Archive<'_>,
    sha: bool,
    publish: impl FnMut(LocalStage<'_>) -> Result<()>,
    poll: impl FnMut() -> Result<()>,
) -> Result<FastRead> {
    if v2::is_opaque(archive.catalog_bytes())? {
        return read_take_fast(path, sha);
    }
    let t0 = Instant::now();
    let identity = read_count::scope(read_count::Tag::Open, || archive.fixed_identity())?;
    read_take_staged_opened(path, file, archive, identity, sha, publish, true, poll, t0)
}

fn read_take_staged_inner(
    path: &Path,
    sha: bool,
    publish: impl FnMut(LocalStage<'_>) -> Result<()>,
    local: bool,
    poll: impl FnMut() -> Result<()>,
) -> Result<FastRead> {
    if !crate::takm::is_takm_path(path) {
        return read_take_fast(path, sha);
    }
    let t0 = Instant::now();
    let file = read_count::scope(read_count::Tag::Open, || open_local(path))?;
    let len = file.metadata()?.len();
    if !read_count::scope(read_count::Tag::Open, || v2::is_archive(&file, len))? {
        return read_take_fast(path, sha);
    }
    let archive = read_count::scope(read_count::Tag::Open, || Archive::open(&file, len))?;
    if v2::is_opaque(archive.catalog_bytes())? {
        return read_take_fast(path, sha);
    }
    let identity = read_count::scope(read_count::Tag::Open, || archive.fixed_identity())?;
    read_take_staged_opened(path, &file, &archive, identity, sha, publish, local, poll, t0)
}

#[allow(clippy::too_many_arguments)]
fn read_take_staged_opened(
    path: &Path,
    file: &File,
    archive: &Archive<'_>,
    identity: (u64, [u8; 32]),
    sha: bool,
    mut publish: impl FnMut(LocalStage<'_>) -> Result<()>,
    local: bool,
    mut poll: impl FnMut() -> Result<()>,
    t0: Instant,
) -> Result<FastRead> {
    let len = file.metadata()?.len();
    let mut decoder = archive.decoder()?;
    let first_points = archive.first_points_facts()?;
    let member = |name: &str| archive.member(name);
    let read_comments = || archive.journal().map(|j| crate::takm::parse_journal_comments(&j).0);
    // Overlap journal authentication with the first pose. Publish both together.
    let (first, comments) = if len.saturating_sub(identity.0) > 256 * 1024 {
        std::thread::scope(|scope| -> Result<_> {
            let reading = std::thread::Builder::new().spawn_scoped(scope, read_comments)?;
            let first = decoder.first_take(path, len as usize, member)?;
            let comments = reading.join().map_err(|_| crate::tak::TakError("메모를 읽지 못했어요.".into()))??;
            Ok((first, comments))
        })?
    } else {
        (decoder.first_take(path, len as usize, member)?, read_comments()?)
    };
    check_packed_identity_opened(path, file, archive, identity)?;
    let reader_elapsed = t0.elapsed();
    let start_frame = u32::try_from(first.start_frame).ok();
    publish(LocalStage {
        take: first, kind: LocalStageKind::FirstPose, first_frame: decoder.first_frame(),
        fixed_len: identity.0, first_points,
        decoder: &decoder, comments: &comments,
    })?;
    read_count::mark(file, read_count::Mark::Still);
    let preview_started = Instant::now();
    let channels = decoder.preview_channels(member)?;
    let preview_useful = if local {
        match start_frame.and_then(|start| local_motion_bytes(&decoder, start)) {
            Some((bytes_left, bytes_read)) => {
                preview_is_useful(bytes_left, bytes_read, reader_elapsed + preview_started.elapsed())
            }
            None => true,
        }
    } else {
        true
    };
    if preview_useful {
        let preview = decode_markers_prepared(
            path, len as usize, decoder.nodes(), &channels, false, decoder.marker_metadata(),
        )?;
        check_packed_identity_opened(path, file, archive, identity)?;
        publish(LocalStage {
            take: preview, kind: LocalStageKind::Preview, first_frame: decoder.first_frame(),
            fixed_len: identity.0, first_points,
            decoder: &decoder, comments: &comments,
        })?;
    } else {
        check_packed_identity_opened(path, file, archive, identity)?;
        poll()?;
    }
    let result = finish_packed_markers(
        path, len, archive, decoder, sha, t0, identity,
        || check_packed_identity_opened(path, file, archive, identity),
    );
    read_count::mark(file, read_count::Mark::Exact);
    result
}

/// Decoded motion row bytes of first and preview samples already read, and of exact samples
/// still to read. Uses the same split as `takm::v2::Motion::count`.
fn local_motion_bytes(decoder: &Decoder, start_frame: u32) -> Option<(u64, u64)> {
    const STRIDE: u32 = 8;
    let first_frame = decoder.first_frame();
    let (mut read, mut left) = (0u64, 0u64);
    for (head, runs) in decoder.spatial_presence() {
        let header = decode_header(head).ok()?;
        let row = (header.dim as u64 + 1) * 4;
        let total: u64 = runs.iter().map(|&(_, n)| u64::from(n)).sum();
        let first = u64::from(runs.iter().any(|&(lo, n)| first_frame >= lo && first_frame - lo < n));
        let stride_preview: u64 = runs
            .iter()
            .map(|&(lo, n)| {
                let skip = (STRIDE + start_frame % STRIDE - lo % STRIDE) % STRIDE;
                u64::from(n.saturating_sub(skip).div_ceil(STRIDE))
            })
            .sum();
        let preview = stride_preview
            .checked_sub(first * u64::from(first_frame % STRIDE == start_frame % STRIDE))?;
        let exact = total.checked_sub(first)?.checked_sub(preview)?;
        read = read.checked_add(first.checked_add(preview)?.checked_mul(row)?)?;
        left = left.checked_add(exact.checked_mul(row)?)?;
    }
    Some((left, read))
}

/// Stage 2: the analog records of `Channels.dat`.
pub struct AnalogJob {
    path: PathBuf,
    packed: Option<Arc<PackedAnalog>>,
    before: FileStamp,
    /// `.takm`: the file may grow (Comment tail); `before.0` is the least length it must keep.
    grows: bool,
    map: StreamMap,
    /// Non-analog parts already read in stage 1 (stream offset, bytes), incl. the 10-byte header.
    kept: Vec<(u64, Vec<u8>)>,
    /// Analog record ranges [start, end) in the stream, ascending.
    analog: Vec<(u64, u64)>,
    records: Arc<Vec<Record>>,
    manifest: Vec<AnalogDevice>,
    /// Channel-record indices for each device, in original channel order.
    device_records: Arc<Vec<Vec<usize>>>,
    plate_devices: Option<Vec<usize>>,
    fallback: Option<String>,
    /// None = unchanged complete decode (the `--dump-fast` path).
    selected: Option<Vec<usize>>,
    indices: Vec<usize>,
}

struct PackedAnalog {
    identity: (u64, [u8; 32]),
    decoder: Decoder,
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

/// A `.takm` may grow by Comments while it is read, a `.tak` may not change at all.
fn unchanged(path: &Path, before: FileStamp, grows: bool) -> Result<()> {
    let now = file_stamp::at(path)?;
    if grows {
        if now.0 < before.0 {
            return err(".takm became shorter than its fixed part while reading");
        }
    } else if now != before {
        return err("TAK changed during marker extraction");
    }
    Ok(())
}

/// Stage 1. `sha`: also compute each trajectory's `raw16_sha256` (only `--dump` needs it).
/// Falls back to the full `read_take` (analog included, `analog` None) when the file does not
/// have the expected layout; the result is then exactly `read_take`'s.
/// A `.takm` path (`crate::takm::is_takm_path`) is read through its stream table.
pub fn read_take_fast(path: &Path, sha: bool) -> Result<FastRead> {
    read_take_fast_with_fallback(path, sha, |reason| {
        eprintln!("selective analog fallback ({}): {reason}", path.display());
    })
}

pub(crate) fn read_take_fast_with_fallback(
    path: &Path, sha: bool, on_fallback: impl FnOnce(String),
) -> Result<FastRead> {
    let t0 = Instant::now();
    if crate::c3d::uses_c3d(path) {
        return Ok(FastRead { take: crate::c3d::read(path)?, analog: None, fallback: None, times: vec![("C3D", ms(t0))], first_points: None });
    }
    let first = if crate::takm::is_takm_path(path) { markers_first_takm(path, sha) } else { markers_first(path, sha) };
    match first {
        Ok(Some(read)) => Ok(read),
        fallback => {
            let reason = match fallback {
                Err(e) => e.to_string(),
                _ => "unsupported container or marker layout".into(),
            };
            on_fallback(reason.clone());
            let take = super::read_take(path)?;
            Ok(FastRead {
                take,
                analog: None,
                fallback: Some(reason),
                times: vec![("full read (fallback)", ms(t0))],
                first_points: None,
            })
        }
    }
}

/// Recover original streams after a full-read fallback. The biomechanics adapter
/// still checks plate/channel identity by UID.
pub(crate) fn biomech_full_plate_streams(path: &Path) -> Result<(Vec<u8>, Vec<u8>)> {
    let file = File::open(path)?;
    let before = file_stamp::of(&file.metadata()?);
    let len = before.0;
    let is_takm = crate::takm::is_takm_path(path);
    let missing = || super::TakError("Nodes.dat or Channels.dat is missing".into());
    let result = if is_takm && v2::is_archive(&file, len)? {
        let data = Archive::open(&file, len)?.restore()?;
        let index = v2::legacy_index(&data)?;
        let get = |name| -> Result<Vec<u8>> {
            let stream = index.last(name).ok_or_else(missing)?;
            Ok(data[stream.offset as usize..(stream.offset + stream.size) as usize].to_vec())
        };
        (get("Nodes.dat")?, get("Channels.dat")?)
    } else if is_takm {
        let index = crate::takm::read_index(&file, len)?;
        let get = |name| -> Result<Vec<u8>> {
            let stream = index.last(name).ok_or_else(missing)?;
            let mut data = vec![0; stream.size as usize];
            read_exact_at(&file, &mut data, stream.offset)?;
            Ok(data)
        };
        (get("Nodes.dat")?, get("Channels.dat")?)
    } else {
        let streams = Container::file_streams(&file, len)?;
        let get = |name| {
            let (_, map) = streams.iter().rfind(|(key, _)| key == name).ok_or_else(missing)?;
            map.read(&file, 0, map.len)
        };
        (get("Nodes.dat")?, get("Channels.dat")?)
    };
    unchanged(path, before, is_takm)?;
    Ok(result)
}

/// Refresh demand-only analog work after saving a `.takm`. Rewriting marker streams can
/// move both the channel stream and its records, invalidating every previously deferred job.
/// Read only the current stream table, device nodes and channel headers; marker, forceplate
/// and other analog sample payloads are skipped. Call on the save worker, replacing the old
/// deferred job. `None` means no non-forceplate devices remain. Ambiguous layout is an error;
/// this function never calls the full reader or starts an analog sample read.
pub fn deferred_job_after_save(path: &Path) -> Result<Option<AnalogJob>> {
    if !crate::takm::is_takm_path(path) {
        return err("deferred analog metadata refresh requires a .takm file");
    }
    let file = File::open(path)?;
    let len = file.metadata()?.len();
    if v2::is_archive(&file, len)? {
        let archive = Archive::open(&file, len)?;
        if v2::is_opaque(archive.catalog_bytes())? {
            return Ok(None);
        }
        let decoder = archive.analog_decoder()?;
        let typed = decoder.devices().to_vec();
        let identity = archive.fixed_identity()?;
        let job = packed_job(path, decoder, &typed, identity, || {
            check_packed_identity(path, identity)
        })?;
        return Ok(job.split().1);
    }
    let index = crate::takm::read_index(&file, len)?;
    let (Some(nodes), Some(channels)) = (index.unique("Nodes.dat"), index.unique("Channels.dat")) else {
        return err("deferred analog metadata refresh requires unique Nodes.dat and Channels.dat streams");
    };
    if nodes.offset < channels.offset + channels.size && channels.offset < nodes.offset + nodes.size {
        return err("deferred analog metadata streams overlap");
    }
    let size = usize::try_from(nodes.size).map_err(|_| super::TakError("device metadata is too large".into()))?;
    let mut bytes = vec![0u8; size];
    read_exact_at(&file, &mut bytes, nodes.offset)?;
    let typed = super::nodes::analog_device_nodes(&bytes)?;
    let device_uids = typed.iter().map(|device| device.uid).collect();
    let map = StreamMap { sector: 0, chain: Vec::new(), len: channels.size, flat: Some(channels.offset) };
    let Some(walked) = walk_channel_records(&file, &map, &device_uids, None, false)? else {
        return err("unsupported channel layout during deferred analog metadata refresh");
    };
    let (manifest, device_records) = device_manifest(&walked.records)?;
    let plates = selective_layout_for_nodes(&typed, &walked.records, &device_records)?;
    let before = (index.tail_start(), None);
    unchanged(path, before, true)?;
    let indices = (0..manifest.len()).collect();
    let job = AnalogJob {
        path: path.to_path_buf(), packed: None, before, grows: true, map,
        kept: Vec::new(), analog: Vec::new(), records: Arc::new(walked.records), manifest,
        device_records: Arc::new(device_records), plate_devices: Some(plates), fallback: None,
        selected: None, indices,
    };
    Ok(job.split().1)
}

impl AnalogJob {
    /// Immutable archive identity retained with deferred device data.
    pub fn packed_identity(&self) -> Option<(u64, [u8; 32])> {
        self.packed.as_ref().map(|packed| packed.identity)
    }

    /// Device positions loaded by this job. Indices remain stable through both stages.
    pub fn device_indices(&self) -> &[usize] {
        &self.indices
    }

    /// Forceplate geometry index -> analog device index, established by structural UID.
    pub fn plate_devices(&self) -> Option<&[usize]> {
        self.plate_devices.as_deref()
    }

    /// Exact plate records with the original node descriptors. Keep the structural
    /// device mapping established at open and leave other analog payloads deferred.
    pub(crate) fn biomech_plate_streams(&self) -> Result<(Vec<u8>, Vec<u8>)> {
        let plates = self.plate_devices().ok_or_else(|| {
            super::TakError("Forceplate channel mapping is unavailable".into())
        })?;
        unchanged(&self.path, self.before, self.grows)?;
        let file = File::open(&self.path)?;
        let len = file.metadata()?.len();
        if let Some(packed) = &self.packed {
            let archive = Archive::open(&file, len)?;
            if archive.fixed_identity()? != packed.identity {
                return err("TAKM2 changed before reading forceplate data");
            }
            let channels = packed.decoder.analog_channels(AnalogKind::Plates, |name| archive.member(name))?;
            check_packed_identity(&self.path, packed.identity)?;
            return Ok((packed.decoder.nodes().to_vec(), channels));
        }

        let nodes = if self.grows {
            let index = crate::takm::read_index(&file, len)?;
            let stream = index.unique("Nodes.dat").ok_or_else(|| {
                super::TakError("Expected one Nodes.dat stream".into())
            })?;
            let mut nodes = vec![0; stream.size as usize];
            read_exact_at(&file, &mut nodes, stream.offset)?;
            nodes
        } else {
            let streams = Container::file_streams(&file, len)?;
            let (_, map) = streams.iter().rfind(|(name, _)| name == "Nodes.dat").ok_or_else(|| {
                super::TakError("Nodes.dat is missing".into())
            })?;
            map.read(&file, 0, map.len)?
        };
        let records: Vec<_> = plates.iter().flat_map(|&index| &self.device_records[index]).collect();
        let mut channels = CHANNELS_HEADER.to_vec();
        channels.extend_from_slice(&(records.len() as u32).to_le_bytes());
        for &index in records {
            let record = &self.records[index];
            channels.extend(self.map.read(&file, record.start, record.end)?);
        }
        unchanged(&self.path, self.before, self.grows)?;
        Ok((nodes, channels))
    }

    /// Why selective reading was disabled; report this when starting the full fallback.
    pub fn fallback_reason(&self) -> Option<&str> {
        self.fallback.as_deref()
    }

    /// Split normal viewer opening into forceplates and one owned, deferred non-plate job.
    /// Ambiguous files keep the previous full analog read. The unsplit job's `run` always
    /// decodes the entire original stream, preserving dump parity and validation.
    pub fn split(mut self) -> (Self, Option<Self>) {
        if self.selected.is_some() {
            return (self, None);
        }
        let Some(plates) = self.plate_devices.clone() else { return (self, None) };
        let lazy: Vec<usize> = (0..self.manifest.len()).filter(|i| !plates.contains(i)).collect();
        self.kept.clear();
        self.analog.clear();
        self.indices = plates;
        self.selected = Some(self.indices.clone());
        let deferred = if lazy.is_empty() {
            None
        } else {
            Some(Self {
                path: self.path.clone(),
                packed: self.packed.clone(),
                before: self.before,
                grows: self.grows,
                map: self.map.clone(),
                kept: Vec::new(),
                analog: Vec::new(),
                records: Arc::clone(&self.records),
                manifest: self.manifest.clone(),
                device_records: Arc::clone(&self.device_records),
                plate_devices: self.plate_devices.clone(),
                fallback: None,
                selected: Some(lazy.clone()),
                indices: lazy,
            })
        };
        (self, deferred)
    }

    /// Full job: identical to `read_take`. Split job: all device headers in original order,
    /// with samples filled only for `device_indices()` (all other channels remain empty).
    /// Split jobs return an error for invalid device data; full jobs keep legacy warnings.
    pub fn run(self) -> Result<(Vec<AnalogDevice>, Option<String>)> {
        if let Some(packed) = &self.packed {
            return self.run_packed(packed);
        }
        unchanged(&self.path, self.before, self.grows)?;
        let file = File::open(&self.path)?;
        if let Some(indices) = &self.selected {
            let mut manifest = self.manifest;
            for &di in indices {
                let records = &self.device_records[di];
                let mut stream = CHANNELS_HEADER.to_vec();
                stream.extend_from_slice(&(records.len() as u32).to_le_bytes());
                for &ri in records {
                    let record = &self.records[ri];
                    stream.extend(self.map.read(&file, record.start, record.end)?);
                }
                let (mut decoded, warning) = decode_analog(&stream);
                if warning.is_some() || decoded.len() != 1 {
                    unchanged(&self.path, self.before, self.grows)?;
                    return err(warning.unwrap_or_else(|| "analog device decode count changed".into()));
                }
                manifest[di] = decoded.remove(0);
            }
            unchanged(&self.path, self.before, self.grows)?;
            return Ok((manifest, None));
        }
        let mut full = vec![0u8; self.map.len as usize];
        for (off, bytes) in &self.kept {
            full[*off as usize..*off as usize + bytes.len()].copy_from_slice(bytes);
        }
        let mut jobs = Vec::new();
        let mut rest: &mut [u8] = &mut full;
        let mut base = 0u64;
        for &(a, b) in &self.analog {
            let (_, r) = std::mem::take(&mut rest).split_at_mut((a - base) as usize);
            let (mut mid, r) = r.split_at_mut((b - a) as usize);
            for (off, n) in self.map.pieces(a, b) {
                let (piece, m) = std::mem::take(&mut mid).split_at_mut(n);
                jobs.push((off, piece));
                mid = m;
            }
            rest = r;
            base = b;
        }
        read_parallel(&file, jobs)?;
        unchanged(&self.path, self.before, self.grows)?;
        Ok(decode_analog(&full))
    }
}

/// `Ok(None)` = not the expected layout (caller falls back to `read_take`).
fn markers_first(path: &Path, sha: bool) -> Result<Option<FastRead>> {
    let t0 = Instant::now();
    let before = file_stamp::at(path)?;
    let len = before.0;
    let file = File::open(path)?;
    if len < 512 {
        return Ok(None);
    }
    // Container skeleton into a sparse copy of the file.
    let mut img = vec![0u8; len as usize];
    read_exact_at(&file, &mut img[..512], 0)?;
    if img[..8] != MAGIC {
        return Ok(None);
    }
    let Ok((ss, fat_sectors)) = sparse_fat(&img) else { return Ok(None) };
    fill(&file, &mut img, ss, &fat_sectors)?;
    let mut fat = Vec::new();
    for &s in &fat_sectors {
        let off = (s as u64 + 1) * ss;
        if off >= len {
            return Ok(None);
        }
        let end = (off + ss).min(len) as usize;
        fat.extend(words(&img[off as usize..end]));
    }
    let dir = follow(&fat, u32_at(&img, 48)?);
    fill(&file, &mut img, ss, &dir)?;
    let mut small = follow(&fat, u32_at(&img, 60)?);
    if let Some(&first) = dir.first() {
        let root = (first as u64 + 1) * ss;
        if root + 128 <= len {
            small.extend(follow(&fat, u32_at(&img, root as usize + 116)?));
        }
    }
    fill(&file, &mut img, ss, &small)?;

    // Directory with the same parser as `read_take`; each wanted stream must appear once.
    let (nodes_i, meta_i, chan_i, chan_chain, more) = {
        let c = Container::parse(&img)?;
        let streams = c.streams()?;
        let find = |name: &str| {
            let mut hits = streams.iter().filter(|(p, _)| p == name).map(|(_, i)| *i);
            match (hits.next(), hits.next()) {
                (Some(i), None) => Some(i),
                _ => None,
            }
        };
        let (Some(n), Some(m), Some(ch)) = (find("Nodes.dat"), find("MetaData.dat"), find("Channels.dat")) else {
            return Ok(None);
        };
        if c.entries[ch].size < c.cutoff as u64 {
            return Ok(None);
        }
        let mut more = Vec::new();
        for i in [n, m] {
            if c.entries[i].size >= c.cutoff as u64 {
                more.extend(c.stream_chain(i)?);
            }
        }
        (n, m, ch, c.stream_chain(ch)?, more)
    };
    fill(&file, &mut img, ss, &more)?;
    let (nodes, meta, chan_len) = {
        let c = Container::parse(&img)?;
        (c.read_stream(nodes_i)?, c.read_stream(meta_i)?, c.entries[chan_i].size)
    };
    drop(img);
    let map = StreamMap {
        sector: ss,
        chain: chan_chain,
        len: chan_len,
        flat: None,
    };
    let t_container = ms(t0);
    markers_from(path, &file, (before, false), len, &nodes, &meta, map, t_container, sha)
}

/// `.takm` stage 1: the stream table gives where `Nodes.dat`, `MetaData.dat` and
/// `Channels.dat` lie (each once, else `Ok(None)` = full read); then as for a TAK.
fn markers_first_takm(path: &Path, sha: bool) -> Result<Option<FastRead>> {
    let t0 = Instant::now();
    let len = std::fs::metadata(path)?.len();
    let file = open_local(path)?;
    if v2::is_archive(&file, len)? {
        let archive = Archive::open(&file, len)?;
        if v2::is_opaque(archive.catalog_bytes())? {
            return Ok(None);
        }
        let identity = archive.fixed_identity()?;
        let decoder = archive.decoder()?;
        return finish_packed_markers(
            path, len, &archive, decoder, sha, t0, identity,
            || check_packed_identity_opened(path, &file, &archive, identity),
        )
        .map(Some);
    }
    let index = crate::takm::read_index(&file, len)?;
    let (Some(n), Some(m), Some(ch)) = (index.unique("Nodes.dat"), index.unique("MetaData.dat"), index.unique("Channels.dat"))
    else {
        return Ok(None);
    };
    let mut nodes = vec![0u8; n.size as usize];
    let mut meta = vec![0u8; m.size as usize];
    read_parallel(&file, vec![(n.offset, &mut nodes[..]), (m.offset, &mut meta[..])])?;
    let map = StreamMap {
        sector: 0,
        chain: Vec::new(),
        len: ch.size,
        flat: Some(ch.offset),
    };
    let t_container = ms(t0);
    markers_from(path, &file, ((index.tail_start(), None), true), len, &nodes, &meta, map, t_container, sha)
}

#[allow(clippy::too_many_arguments)]
fn finish_packed_markers(
    path: &Path, len: u64, archive: &Archive<'_>, mut decoder: Decoder, sha: bool, start: Instant,
    identity: (u64, [u8; 32]),
    check: impl FnOnce() -> Result<()>,
) -> Result<FastRead> {
    let channels = decoder.exact_channels(|name| archive.member(name))?;
    let first_points = archive.first_points_facts()?;
    let mut take = decode_markers_prepared(
        path, len as usize, decoder.nodes(), &channels, sha, decoder.marker_metadata(),
    )?;
    let typed = decoder.devices().to_vec();
    let job = packed_job(path, decoder, &typed, identity, check)?;
    fill_device_metadata(&mut take, &typed, &job.records, &job.device_records, true);
    take.analog = job.manifest.clone();
    Ok(FastRead {
        take, analog: Some(job), fallback: None, times: vec![("TAKM2 exact markers", ms(start))],
        first_points,
    })
}

/// The rest of stage 1, the same for a TAK and a `.takm`: walk `Channels.dat` (`map`), decode
/// the markers, prepare stage 2. `guard` = (stat before, `.takm` that may grow); `len` = the
/// file size when reading started.
#[allow(clippy::too_many_arguments)]
fn markers_from(
    path: &Path,
    file: &File,
    guard: (FileStamp, bool),
    len: u64,
    nodes: &[u8],
    meta: &[u8],
    map: StreamMap,
    t_container: f64,
    sha: bool,
) -> Result<Option<FastRead>> {
    let (before, grows) = guard;
    let t1 = Instant::now();
    // Validate structural device metadata before reading any channel payload. A registry
    // error must never turn device channels into marker data through a name-only guess.
    let typed = super::nodes::analog_device_nodes(nodes)?;
    let device_uids = typed.iter().map(|n| n.uid).collect();
    let tail_plan = marker_tail_plan(nodes, &typed)?;
    let Some(walked) = walk_channels(file, &map, &device_uids, tail_plan.as_ref())? else {
        return Ok(None);
    };
    let t_channels = ms(t1);
    let bulk_ms = walked.bulk_ms;

    // Stage-1 stream: the header with the non-analog record count, then those records in order.
    let t2 = Instant::now();
    let keep: Vec<(u64, u64)> = walked.records.iter().filter(|r| !r.analog).map(|r| (r.start, r.end)).collect();
    let mut stream = Vec::with_capacity(10 + keep.iter().map(|(a, b)| (b - a) as usize).sum::<usize>());
    stream.extend_from_slice(&CHANNELS_HEADER);
    stream.extend_from_slice(&(keep.len() as u32).to_le_bytes());
    for &(a, b) in &keep {
        let Some((off, bytes)) = walked.kept.iter().find(|(o, v)| *o <= a && b <= *o + v.len() as u64) else {
            return Ok(None);
        };
        stream.extend_from_slice(&bytes[(a - off) as usize..(b - off) as usize]);
    }
    let mut take = decode_markers(path, len as usize, nodes, &stream, meta, sha)?;
    unchanged(path, before, grows)?;
    let t_decode = ms(t2);

    let analog = walked.records.iter().filter(|r| r.analog).map(|r| (r.start, r.end)).collect();
    let (manifest, device_records) = device_manifest(&walked.records).unwrap_or_default();
    let layout = matched_layout(&typed, &walked.records, &device_records);
    // A silent plate needs a full analog job. The other devices have still
    // passed the UID, channel count and grouping checks.
    fill_device_metadata(&mut take, &typed, &walked.records, &device_records, layout.is_ok());
    let (plate_devices, fallback) = match layout.and_then(complete_layout) {
        Ok(plates) => (Some(plates), None),
        Err(e) => (None, Some(e.0)),
    };
    // Headers alone are safe to publish; full `run` still reproduces the original decode.
    take.analog = manifest.clone();
    let indices = (0..manifest.len()).collect();
    let job = AnalogJob {
        path: path.to_path_buf(), packed: None, before, grows, map, kept: walked.kept, analog,
        records: Arc::new(walked.records), manifest,
        device_records: Arc::new(device_records), plate_devices, fallback,
        selected: None, indices,
    };
    let times = vec![
        ("container", t_container),
        ("record heads", t_channels - bulk_ms),
        ("marker bytes", bulk_ms),
        ("markers", t_decode),
    ];
    Ok(Some(FastRead {
        take,
        analog: Some(job),
        fallback: None,
        times,
        first_points: None,
    }))
}

fn fill_device_metadata(
    take: &mut Take,
    typed: &[super::nodes::DeviceNode],
    records: &[Record],
    device_records: &[Vec<usize>],
    validated: bool,
) {
    let node = |rows: &[usize]| device_of_channels(typed, rows.iter().map(|&ri| records[ri].uid));
    // The selective layout has already checked declared counts and unique UIDs.
    take.device_sampling = device_records.iter().map(|rows| {
        node(rows).filter(|_| validated)?.sampling_within(rows.iter().map(|&ri| records[ri].dim))
    }).collect();
    take.device_names = device_records.iter().map(|rows| node(rows)?.name.clone()).collect();
    if validated {
        for (index, rows) in device_records.iter().enumerate() {
            if let Some(device) = node(rows) { device.bind_plate(&mut take.plates, index); }
        }
    }
}

fn packed_job(
    path: &Path, mut decoder: Decoder,
    typed: &[super::nodes::DeviceNode],
    identity: (u64, [u8; 32]),
    check: impl FnOnce() -> Result<()>,
) -> Result<AnalogJob> {
    let device_uids = typed.iter().map(|device| device.uid).collect();
    let records = decoder.record_heads().filter_map(|(head, role)| role.map(|role| (head, role)))
        .map(|(head, role)| {
            let header = decode_header(head).map_err(|_| super::TakError("Invalid TAKM2 analog record header".into()))?;
            let record = channel_record(0, header, &device_uids);
            let expected = typed.iter().find(|n| n.uid == record.uid)
                .map(|n| if n.forceplate { AnalogKind::Plates } else { AnalogKind::Other });
            if expected != Some(role) {
                return err("TAKM2 analog device differs from its manifest");
            }
            Ok(record)
        }).collect::<Result<Vec<_>>>()?;
    let (manifest, device_records) = device_manifest(&records)?;
    let plates = selective_layout_for_nodes(typed, &records, &device_records)?;
    check()?;
    decoder.clear_motion();
    decoder.clear_parsed_metadata();
    Ok(AnalogJob {
        path: path.to_path_buf(),
        packed: Some(Arc::new(PackedAnalog { identity, decoder })),
        before: (0, None),
        grows: true,
        map: StreamMap { sector: 0, chain: Vec::new(), len: 0, flat: None },
        kept: Vec::new(),
        analog: Vec::new(),
        records: Arc::new(records),
        device_records: Arc::new(device_records),
        indices: (0..manifest.len()).collect(),
        manifest,
        plate_devices: Some(plates),
        fallback: None,
        selected: None,
    })
}

fn check_packed_identity(path: &Path, expected: (u64, [u8; 32])) -> Result<()> {
    read_count::scope(read_count::Tag::Identity, || {
        let file = open_local(path)?;
        let archive = Archive::open(&file, file.metadata()?.len())?;
        if archive.fixed_identity()? != expected {
            return err("TAKM2 changed during staged read");
        }
        Ok(())
    })
}

/// Fresh identity check on an open handle: the path must still name the same file, the file
/// must still reach the end of the seal member, and the seal bytes are read again from disk,
/// never from the parsed directory.
fn check_packed_identity_opened(
    path: &Path,
    file: &File,
    archive: &Archive<'_>,
    expected: (u64, [u8; 32]),
) -> Result<()> {
    read_count::scope(read_count::Tag::Identity, || {
        let current = open_local(path)?;
        if file_stamp::number(&current)? != file_stamp::number(file)? {
            return err("TAKM2 changed during staged read");
        }
        let fixed = archive.fixed_len();
        if file.metadata()?.len() < crate::takm::v2_write::comment_header(fixed) {
            return err("TAKM2 changed during staged read");
        }
        let mut seal = [0u8; 32];
        read_exact_at(file, &mut seal, fixed + v2::BLOCK as u64)?;
        if (fixed, seal) != expected {
            return err("TAKM2 changed during staged read");
        }
        Ok(())
    })
}

impl AnalogJob {
    fn run_packed(&self, packed: &PackedAnalog) -> Result<(Vec<AnalogDevice>, Option<String>)> {
        let file = File::open(&self.path)?;
        let archive = Archive::open(&file, file.metadata()?.len())?;
        if archive.fixed_identity()? != packed.identity {
            return err("TAKM2 changed before analog read");
        }
        let mut result = self.manifest.clone();
        if self.indices.is_empty() {
            return Ok((result, None));
        }
        let kind = match self.selected {
            None => AnalogKind::All,
            Some(_) if self.plate_devices.as_deref() == Some(&self.indices) => AnalogKind::Plates,
            Some(_) => AnalogKind::Other,
        };
        let stream = packed.decoder.analog_channels(kind, |name| archive.member(name))?;
        let (devices, warning) = decode_analog(&stream);
        check_packed_identity(&self.path, packed.identity)?;
        if self.selected.is_none() {
            return Ok((devices, warning));
        }
        if warning.is_some() || devices.len() != self.indices.len() {
            return err(warning.unwrap_or_else(|| "TAKM2 analog device count changed".into()));
        }
        let mut indices = self.indices.clone();
        indices.sort_unstable();
        for (di, device) in indices.into_iter().zip(devices) {
            result[di] = device;
        }
        Ok((result, None))
    }
}

#[derive(Clone, Debug)]
struct Record {
    start: u64,
    end: u64,
    #[cfg_attr(not(test), allow(dead_code))]
    data_start: u64,
    analog: bool,
    name: String,
    kind: String,
    uid: Uid,
    dim: usize,
}

struct Walked {
    records: Vec<Record>,
    kept: Vec<(u64, Vec<u8>)>,
    bulk_ms: f64,
}

fn device_manifest(records: &[Record]) -> Result<(Vec<AnalogDevice>, Vec<Vec<usize>>)> {
    // A single device's channels must have unambiguous consecutive structural indices.
    let analog = records.iter().enumerate().filter(|(_, r)| r.analog).map(|(ri, r)| (ri, r.name.as_str()));
    let device_records = device_groups(analog, Numbering::Consecutive)?;
    let empty = |&ri: &usize| AnalogChannel {
        name: records[ri].name.clone(),
        kind: records[ri].kind.clone(),
        dim: records[ri].dim,
        frames: Vec::new().into(),
        values: Vec::new().into(),
    };
    let devices = device_records.iter().map(|rows| AnalogDevice { channels: rows.iter().map(empty).collect() }).collect();
    Ok((devices, device_records))
}

#[cfg(test)]
fn selective_layout(nodes: &[u8], records: &[Record], devices: &[Vec<usize>]) -> Result<Vec<usize>> {
    selective_layout_for_nodes(&super::nodes::analog_device_nodes(nodes)?, records, devices)
}

fn selective_layout_for_nodes(typed: &[super::nodes::DeviceNode], records: &[Record], devices: &[Vec<usize>]) -> Result<Vec<usize>> {
    matched_layout(typed, records, devices).and_then(complete_layout)
}

fn matched_layout(typed: &[super::nodes::DeviceNode], records: &[Record], devices: &[Vec<usize>]) -> Result<Vec<usize>> {
    if records.iter().any(|r| typed.iter().any(|n| n.uid == r.uid) && !r.name.starts_with("AnalogChannel")) {
        return err("unsupported structural device channel property; full analog read required");
    }
    if records.iter().any(|r| r.analog) && devices.is_empty() {
        return err("analog device headers cannot be grouped unambiguously");
    }
    let mut plate_devices = vec![usize::MAX; typed.iter().filter(|n| n.forceplate).count()];
    let mut used = std::collections::HashSet::new();
    for (di, rows) in devices.iter().enumerate() {
        let Some(uid) = shared_uid(rows.iter().map(|&ri| records[ri].uid)).filter(|&uid| used.insert(uid)) else {
            return err("inconsistent or reused analog channel device UID");
        };
        let Some(node) = typed.iter().find(|n| n.uid == uid) else {
            return err("analog channel UID has no recognized structural device node");
        };
        if node.channel_count.is_some_and(|n| n != rows.len()) {
            return err("structural device channel count disagrees with channel records");
        }
        if let Some(pi) = node.plate {
            plate_devices[pi] = di;
        }
    }
    Ok(plate_devices)
}

fn complete_layout(plate_devices: Vec<usize>) -> Result<Vec<usize>> {
    if plate_devices.contains(&usize::MAX) {
        return err("forceplate geometry has no analog channel device UID match");
    }
    Ok(plate_devices)
}

/// Independent node metadata permits one bulk read after every device's declared channels
/// has been seen and the remaining record count is exactly the remaining marker UID count.
struct MarkerTailPlan {
    channels: std::collections::HashMap<Uid, usize>,
    markers: std::collections::HashSet<Uid>,
}

fn marker_tail_plan(nodes: &[u8], devices: &[super::nodes::DeviceNode]) -> Result<Option<MarkerTailPlan>> {
    let Some(channels) = devices.iter().map(|d| d.channel_count.map(|n| (d.uid,n))).collect::<Option<_>>() else { return Ok(None) };
    // This proof needs framed marker UIDs only. Decode/validate JSON and classify each
    // marker once, later in decode_markers, rather than doing it twice before readiness.
    let mut records=Vec::new();
    for sig in super::nodes::MARKER_SIGNATURES {
        records.extend(super::container::find_all(nodes,sig,0).into_iter().map(|at|(at,sig.len())));
    }
    records.sort_unstable();records.dedup();
    let mut markers=std::collections::HashSet::new();
    for &(at,sig_len) in &records {
        let chars=u16_at(nodes,at+sig_len)? as usize;
        let Some(end)=(at+sig_len+2).checked_add(chars*2) else {return Ok(None)};
        let Some(tail)=nodes.get(end..end+35) else {return Ok(None)};
        if tail[..19]!=super::nodes::MARKER_PREFIX {return Ok(None);}
        if !markers.insert(super::container::uid_from(&tail[19..35])) {return err("duplicate marker UID prevents proving a marker-only suffix");}
    }
    Ok((!markers.is_empty()).then_some(MarkerTailPlan { channels, markers }))
}

fn channel_record(pos: u64, header: Header, devices: &std::collections::HashSet<Uid>) -> Record {
    let data_start = pos + header.len as u64;
    Record {
        start: pos,
        end: data_start + header.data_len(false),
        data_start,
        analog: header.name.starts_with("AnalogChannel") || devices.contains(&header.uid),
        name: header.name,
        kind: header.kind,
        uid: header.uid,
        dim: header.dim,
    }
}

fn validate_marker_tail(bytes: &[u8], start: u64, count: usize, mut markers: std::collections::HashSet<Uid>, devices: &std::collections::HashSet<Uid>) -> Result<Vec<Record>> {
    let mut records = Vec::with_capacity(count);
    let mut pos = 0usize;
    for _ in 0..count {
        let Some(remaining) = bytes.get(pos..) else { return err("marker suffix record extends past stream") };
        let header = decode_header(remaining).map_err(|_| super::TakError("invalid marker suffix record header".into()))?;
        let r = channel_record(start + pos as u64, header, devices);
        if r.analog || r.kind != "Vector3fChannel" || r.name != "Translation" || !markers.remove(&r.uid) {
            return err("marker suffix disagrees with device counts or marker UID inventory; full analog read required");
        }
        pos = usize::try_from(r.end - start).map_err(|_| super::TakError("marker suffix length overflow".into()))?;
        if pos > bytes.len() { return err("truncated marker suffix samples") }
        records.push(r);
    }
    if pos != bytes.len() || !markers.is_empty() { return err("marker suffix record count or marker UID inventory mismatch") }
    Ok(records)
}

enum HeaderUse {
    Display,
    Edit,
}

/// Never prefetch samples. A header may end immediately after the shortest probe.
fn read_header(file: &File, map: &StreamMap, pos: u64, policy: HeaderUse) -> Result<(Header, Vec<u8>)> {
    if pos + MIN_HEADER > map.len {
        return err(match policy {
            HeaderUse::Display => "channel record is shorter than every supported header",
            HeaderUse::Edit => "short editable channel header",
        });
    }
    let mut bytes = map.read(file, pos, pos + MIN_HEADER)?;
    loop {
        match decode_header(&bytes) {
            Ok(header) => return Ok((header, bytes)),
            Err(HeaderError::Need(n, _)) if pos + n as u64 <= map.len => {
                bytes.extend(map.read(file, pos + bytes.len() as u64, pos + n as u64)?);
            }
            Err(error) => return err(match (policy, error) {
                (HeaderUse::Edit, _) => "unsupported editable channel layout",
                (_, HeaderError::Invalid(_)) => "unsupported structural channel type or malformed channel record header",
                (_, HeaderError::Need(..)) => "truncated channel record header",
            }),
        }
    }
}

/// Walk the records by their declared lengths, reading only record headers plus the
/// non-analog records (the analog data is skipped). `None` = unexpected layout.
fn walk_channels(file: &File, map: &StreamMap, device_uids: &std::collections::HashSet<Uid>, tail_plan: Option<&MarkerTailPlan>) -> Result<Option<Walked>> {
    walk_channel_records(file, map, device_uids, tail_plan, true)
}

/// Shared header walk. Post-save refresh skips every sample payload, including marker
/// samples, so it cannot use the marker-only suffix optimization or retained marker runs.
fn walk_channel_records(file: &File, map: &StreamMap, device_uids: &std::collections::HashSet<Uid>, tail_plan: Option<&MarkerTailPlan>, marker_payloads: bool) -> Result<Option<Walked>> {
    let len = map.len;
    if len < 10 {
        return Ok(None);
    }
    let header = map.read(file, 0, 10)?;
    if header[..6] != CHANNELS_HEADER {
        return Ok(None);
    }
    let count = u32::from_le_bytes([header[6], header[7], header[8], header[9]]) as usize;
    let mut records = Vec::new();
    let mut kept = vec![(0, header)];
    let mut ranges: Vec<(u64, u64)> = Vec::new();
    let mut pos = 10u64;
    let mut bulk_ms = 0.0;
    let mut device_seen: std::collections::HashMap<Uid, usize> = std::collections::HashMap::new();
    let mut marker_seen = std::collections::HashSet::new();
    let mut counts_valid = true;
    // Read only exactly requested header bytes. A fixed 4 KiB probe can include samples
    // even for the very first analog channel, and a bulk tail may contain later analogs.
    while records.len() < count {
        let (header, _) = read_header(file, map, pos, HeaderUse::Display)?;
        let record = channel_record(pos, header, device_uids);
        let end = record.end;
        if end > len { return Ok(None); }
        if let Some(plan) = tail_plan.filter(|_| marker_payloads) {
            let counts_complete = counts_valid && plan.channels.iter().all(|(uid,n)| device_seen.get(uid).copied().unwrap_or(0) == *n);
            if counts_complete && record.kind == "Vector3fChannel" && record.name == "Translation"
                && !record.analog && plan.markers.contains(&record.uid) && !marker_seen.contains(&record.uid)
                && count - records.len() == plan.markers.len() - marker_seen.len() {
                let remaining_markers = plan.markers.difference(&marker_seen).copied().collect();
                let t = Instant::now();
                let tail = map.read(file, pos, len)?;
                bulk_ms += ms(t);
                let suffix = validate_marker_tail(&tail,pos,count-records.len(),remaining_markers,device_uids)?;
                records.extend(suffix);
                kept.push((pos,tail));
                pos = len;
                break;
            }
            if record.analog {
                let seen = device_seen.entry(record.uid).or_default();
                if !plan.channels.contains_key(&record.uid) || record.name != format!("AnalogChannel{seen}") { counts_valid = false; }
                *seen += 1;
            } else if plan.markers.contains(&record.uid) && record.kind == "Vector3fChannel" && record.name == "Translation" {
                if !marker_seen.insert(record.uid) { counts_valid = false; }
            }
        }
        if marker_payloads && !record.analog {
            match ranges.last_mut() {
                Some((_, b)) if *b == pos => *b = end,
                _ => ranges.push((pos, end)),
            }
        }
        records.push(record);
        pos = end;
    }
    if pos != len { return Ok(None); }
    // Non-analog runs before the counted/validated suffix retain exact boundary proofs.
    // Without independent device counts, a large marker run never permits a bulk tail.
    for (a, b) in ranges {
        let t = Instant::now();
        kept.push((a, map.read(file, a, b)?));
        bulk_ms += ms(t);
    }
    Ok(Some(Walked { records, kept, bulk_ms }))
}

/// Sparse original channel stream for editing. Unopened non-forceplate samples remain zero
/// placeholders; callers must copy those ranges from the source rather than serialize zeros.
pub(crate) fn edit_channels(file: &File, map: &StreamMap, nodes: &[u8]) -> Result<(Vec<u8>, Vec<(u64,u64)>)> {
    // Editing is stricter than the display fallback: only proven marker/plate samples
    // may be read. Unknown device/asset payloads are opaque passthrough as well.
    let typed = super::nodes::analog_device_nodes(nodes).unwrap_or_default();
    let markers: std::collections::HashSet<_> = super::nodes::property_records(nodes, &super::nodes::MARKER_SIGNATURES)?.iter().map(|r|r.uid).collect();
    let devices = typed.iter().map(|n| n.uid).collect();
    let head = map.read(file, 0, 10)?;
    if head[..6] != CHANNELS_HEADER {return err("unsupported editable channel header");}
    let count = u32::from_le_bytes(head[6..10].try_into().unwrap());
    let mut bytes = vec![0; map.len as usize]; bytes[..10].copy_from_slice(&head);
    let mut deferred = Vec::new(); let mut pos=10;
    for _ in 0..count {
        let (header, h) = read_header(file, map, pos, HeaderUse::Edit)?;
        let rec = channel_record(pos, header, &devices);
        if rec.end>map.len {return err("short editable channel payload");}
        bytes[pos as usize..rec.data_start as usize].copy_from_slice(&h);
        let marker=markers.contains(&rec.uid) && rec.kind=="Vector3fChannel" && rec.name=="Translation";
        let plate=typed.iter().any(|n|n.uid==rec.uid && n.forceplate);
        if marker || plate {
            let data=map.read(file,rec.data_start,rec.end)?;
            bytes[rec.data_start as usize..rec.end as usize].copy_from_slice(&data);
        }else if rec.data_start<rec.end {deferred.push((rec.data_start,rec.end));}
        pos=rec.end;
    }
    if pos!=map.len {return err("editable channel record count mismatch");}
    Ok((bytes, deferred))
}

/// Where a stream lies in the file: a regular container stream = its sectors in order (from
/// `Container::stream_chain`); a `.takm` stream = one piece starting at `flat`.
#[derive(Clone)]
pub(crate) struct StreamMap {
    pub(crate) sector: u64,
    pub(crate) chain: Vec<u32>,
    pub(crate) len: u64,
    /// `.takm`: file offset of the stream's first byte (`sector` / `chain` unused).
    pub(crate) flat: Option<u64>,
}

impl StreamMap {
    /// Visit a stream in logical byte order using caller-owned scratch space.
    pub(crate) fn visit(&self, file: &File, buf: &mut [u8], mut consume: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
        for (mut offset, mut remaining) in self.pieces(0, self.len) {
            while remaining > 0 {
                let n = remaining.min(buf.len());
                read_exact_at(file, &mut buf[..n], offset)?;
                consume(&buf[..n])?;
                offset += n as u64;
                remaining -= n;
            }
        }
        Ok(())
    }

    /// Stream bytes [a, b) as file pieces (file offset, length): consecutive sectors merged,
    /// pieces at most `CHUNK` long.
    pub(crate) fn pieces(&self, a: u64, b: u64) -> Vec<(u64, usize)> {
        let mut out: Vec<(u64, usize)> = Vec::new();
        let mut pos = a;
        if let Some(base) = self.flat {
            while pos < b {
                let n = (b - pos).min(CHUNK as u64);
                out.push((base + pos, n as usize));
                pos += n;
            }
            return out;
        }
        let ss = self.sector;
        while pos < b {
            let within = pos % ss;
            let n = (ss - within).min(b - pos);
            let off = (self.chain[(pos / ss) as usize] as u64 + 1) * ss + within;
            match out.last_mut() {
                Some((o, l)) if *o + *l as u64 == off && *l + n as usize <= CHUNK => *l += n as usize,
                _ => out.push((off, n as usize)),
            }
            pos += n;
        }
        out
    }

    /// Stream bytes [a, b), read by several threads when big.
    pub(crate) fn read(&self, file: &File, a: u64, b: u64) -> Result<Vec<u8>> {
        let mut buf = vec![0u8; (b - a) as usize];
        let mut jobs = Vec::new();
        let mut rest: &mut [u8] = &mut buf;
        for (off, n) in self.pieces(a, b) {
            let (piece, r) = std::mem::take(&mut rest).split_at_mut(n);
            jobs.push((off, piece));
            rest = r;
        }
        read_parallel(file, jobs)?;
        Ok(buf)
    }
}

/// Read whole sectors into the sparse file copy (sectors past the end are left out).
fn fill(file: &File, img: &mut [u8], ss: u64, sectors: &[u32]) -> Result<()> {
    let len = img.len() as u64;
    let mut sorted: Vec<u64> = sectors.iter().map(|&s| (s as u64 + 1) * ss).filter(|&o| o < len).collect();
    sorted.sort_unstable();
    sorted.dedup();
    let mut ranges: Vec<(u64, u64)> = Vec::new();
    for o in sorted {
        let e = (o + ss).min(len);
        match ranges.last_mut() {
            Some((s, last)) if *last == o && e - *s <= CHUNK as u64 => *last = e,
            _ => ranges.push((o, e)),
        }
    }
    let mut jobs = Vec::new();
    let mut rest: &mut [u8] = img;
    let mut base = 0u64;
    for (a, b) in ranges {
        let (_, r) = std::mem::take(&mut rest).split_at_mut((a - base) as usize);
        let (piece, r) = r.split_at_mut((b - a) as usize);
        jobs.push((a, piece));
        rest = r;
        base = b;
    }
    read_parallel(file, jobs)
}

/// Positional read of exactly `buf.len()` bytes (no shared file cursor, safe across threads).
pub(crate) fn read_exact_at(file: &File, mut buf: &mut [u8], mut off: u64) -> Result<()> {
    #[cfg(test)]
    read_trace::record(file, off, buf.len());
    read_count::record_read(file, off, buf.len());
    while !buf.is_empty() {
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_read(file, buf, off)?;
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::read_at(file, buf, off)?;
        if n == 0 {
            return err("file is shorter than its container says");
        }
        buf = &mut std::mem::take(&mut buf)[n..];
        off += n as u64;
    }
    Ok(())
}

/// Open a file for reading. Test builds count this open with positional reads.
pub fn open_local(path: &Path) -> std::io::Result<File> {
    let file = File::open(path)?;
    read_count::record_open(&file);
    Ok(file)
}

/// Read jobs on the caller plus available helpers; another file never makes this wait.
fn read_parallel(file: &File, jobs: Vec<(u64, &mut [u8])>) -> Result<()> {
    if jobs.len() <= 1 {
        for (off, buf) in jobs {
            read_exact_at(file, buf, off)?;
        }
        return Ok(());
    }
    let helpers = crate::par::io_helpers(THREADS.min(jobs.len()) - 1);
    if helpers.len() == 0 {
        for (off, buf) in jobs { read_exact_at(file, buf, off)?; }
        return Ok(());
    }
    let queue = Mutex::new(jobs.into_iter());
    let failed = Mutex::new(None);
    let work = || loop {
        let job = queue.lock().map(|mut q| q.next()).unwrap_or(None);
        let Some((off, buf)) = job else { break };
        if let Err(e) = read_exact_at(file, buf, off) {
            if let Ok(mut f) = failed.lock() { f.get_or_insert(e); }
            break;
        }
    };
    std::thread::scope(|s| {
        for _ in 0..helpers.len() { s.spawn(&work); }
        work();
    });
    drop(helpers);
    match failed.into_inner().ok().flatten() {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

/// Test-only counter of positional reads and opens for one local open. Released builds use the
/// no-op module below, so the counter and its calls cost nothing there.
#[cfg(any(test, feature = "test-support"))]
pub mod read_count {
    use super::*;
    use std::cell::Cell;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Which part of the open a counted read or open belongs to.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
    pub enum Tag {
        Rest,
        Observe,
        C3d,
        Open,
        Identity,
        CommentLabel,
    }

    /// Milestones in the staged local open.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Mark {
        Still,
        Exact,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Event {
        Read(Tag, u64, u64),
        Open(Tag),
        Mark(Mark),
    }

    /// Positional reads and opens counted so far.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Counts {
        pub reads: usize,
        pub opens: usize,
    }

    impl Counts {
        fn add(&mut self, event: Event) {
            match event {
                Event::Read(..) => self.reads += 1,
                Event::Open(_) => self.opens += 1,
                Event::Mark(_) => {}
            }
        }
    }

    type Key = (u64, u64);
    type Log = Arc<Mutex<Vec<Event>>>;
    static ACTIVE: Mutex<Vec<(Key, Log)>> = Mutex::new(Vec::new());
    static ACTIVE_TRACES: AtomicUsize = AtomicUsize::new(0);
    static HOOKS: Mutex<Vec<Option<(Key, Mark, Box<dyn FnOnce() + Send>)>>> = Mutex::new(Vec::new());

    thread_local! {
        static CURRENT: Cell<Tag> = const { Cell::new(Tag::Rest) };
    }

    /// Run `f` with reads and opens counted under `tag`.
    pub fn scope<T>(tag: Tag, f: impl FnOnce() -> T) -> T {
        let old = CURRENT.with(|current| current.replace(tag));
        let result = f();
        CURRENT.with(|current| current.set(old));
        result
    }

    fn current() -> Tag {
        CURRENT.with(|current| current.get())
    }

    fn key(file: &File) -> Option<Key> {
        file_stamp::number(file).ok()
    }

    fn push(key: Key, event: Event) {
        let active = ACTIVE.lock().unwrap();
        for (_, log) in active.iter().filter(|(k, _)| *k == key) {
            log.lock().unwrap().push(event);
        }
    }

    pub fn record_read(file: &File, off: u64, len: usize) {
        if ACTIVE_TRACES.load(Ordering::Relaxed) == 0 {
            return;
        }
        if let Some(key) = key(file) {
            push(key, Event::Read(current(), off, len as u64));
        }
    }

    pub fn record_open(file: &File) {
        if ACTIVE_TRACES.load(Ordering::Relaxed) == 0 {
            return;
        }
        if let Some(key) = key(file) {
            push(key, Event::Open(current()));
        }
    }

    /// Record a milestone for `file` and run hooks registered for it.
    pub fn mark(file: &File, mark: Mark) {
        let Some(key) = key(file) else { return };
        if ACTIVE_TRACES.load(Ordering::Relaxed) > 0 {
            push(key, Event::Mark(mark));
        }
        let mut taken = Vec::new();
        {
            let mut hooks = HOOKS.lock().unwrap();
            for slot in hooks.iter_mut() {
                if slot.as_ref().is_some_and(|(k, m, _)| *k == key && *m == mark) {
                    if let Some((_, _, hook)) = slot.take() {
                        taken.push(hook);
                    }
                }
            }
            hooks.retain(|slot| slot.is_some());
        }
        for hook in taken {
            hook();
        }
    }

    /// Run `f` when `mark` is reached for `file` (test hook for one open).
    pub fn on_mark(file: &File, mark: Mark, f: impl FnOnce() + Send + 'static) {
        if let Some(key) = key(file) {
            HOOKS.lock().unwrap().push(Some((key, mark, Box::new(f))));
        }
    }

    /// Counters for one file while a trace is active.
    pub struct Trace {
        key: Key,
        log: Log,
    }

    pub fn start(file: &File) -> Trace {
        let key = key(file).expect("trace file identity");
        let log = Arc::new(Mutex::new(Vec::new()));
        ACTIVE.lock().unwrap().push((key, log.clone()));
        ACTIVE_TRACES.fetch_add(1, Ordering::Relaxed);
        Trace { key, log }
    }

    pub fn stop(trace: &Trace) {
        let mut removed = 0usize;
        ACTIVE.lock().unwrap().retain(|(k, log)| {
            let drop = *k == trace.key && Arc::ptr_eq(log, &trace.log);
            removed += usize::from(drop);
            !drop
        });
        ACTIVE_TRACES.fetch_sub(removed, Ordering::Relaxed);
    }

    impl Trace {
        fn events(&self) -> Vec<Event> {
            self.log.lock().unwrap().clone()
        }

        fn before_events(&self, mark: Mark) -> Vec<Event> {
            let events = self.events();
            let end = events.iter().position(|event| *event == Event::Mark(mark))
                .unwrap_or_else(|| panic!("mark {mark:?} was not reached"));
            events[..end].to_vec()
        }

        /// Reads and opens before `mark` (the mark itself is not counted).
        pub fn before(&self, mark: Mark) -> Counts {
            let mut counts = Counts::default();
            for event in self.before_events(mark) {
                counts.add(event);
            }
            counts
        }

        pub fn tags_before(&self, mark: Mark) -> BTreeMap<Tag, Counts> {
            let mut tags = BTreeMap::new();
            for event in self.before_events(mark) {
                let tag = match event {
                    Event::Read(tag, ..) | Event::Open(tag) => tag,
                    Event::Mark(_) => continue,
                };
                tags.entry(tag).or_insert_with(Counts::default).add(event);
            }
            tags
        }

        /// File ranges of positional reads before `mark`.
        pub fn reads_before(&self, mark: Mark) -> Vec<(u64, u64)> {
            self.before_events(mark)
                .into_iter()
                .filter_map(|event| match event {
                    Event::Read(_, off, len) => Some((off, off + len)),
                    _ => None,
                })
                .collect()
        }

        /// Reads and opens over the whole trace.
        pub fn all(&self) -> Counts {
            let mut counts = Counts::default();
            for event in self.events() {
                counts.add(event);
            }
            counts
        }

        pub fn tags(&self) -> BTreeMap<Tag, Counts> {
            let mut tags = BTreeMap::new();
            for event in self.events() {
                let tag = match event {
                    Event::Read(tag, ..) | Event::Open(tag) => tag,
                    Event::Mark(_) => continue,
                };
                tags.entry(tag).or_insert_with(Counts::default).add(event);
            }
            tags
        }

        /// File ranges of all positional reads in the trace.
        pub fn reads(&self) -> Vec<(u64, u64)> {
            self.events()
                .into_iter()
                .filter_map(|event| match event {
                    Event::Read(_, off, len) => Some((off, off + len)),
                    _ => None,
                })
                .collect()
        }
    }
}

/// Released builds: no counter, no thread-local state, no cost.
#[cfg(not(any(test, feature = "test-support")))]
#[allow(dead_code)]
pub(crate) mod read_count {
    use super::*;
    #[derive(Clone, Copy)]
    pub(crate) enum Tag {
        Rest,
        Observe,
        C3d,
        Open,
        Identity,
        CommentLabel,
    }
    #[derive(Clone, Copy)]
    pub(crate) enum Mark {
        Still,
        Exact,
    }
    #[inline(always)]
    pub(crate) fn scope<T>(_tag: Tag, f: impl FnOnce() -> T) -> T {
        f()
    }
    #[inline(always)]
    pub(crate) fn mark(_file: &File, _mark: Mark) {}
    #[inline(always)]
    pub(crate) fn record_read(_file: &File, _off: u64, _len: usize) {}
    #[inline(always)]
    pub(crate) fn record_open(_file: &File) {}
}

/// Test instrumentation records actual positional-read requests, including parallel reads.
/// Registering by native file identity lets handles/stages share a trace without conflating
/// separate copies that happen to have identical lengths and modification timestamps.
#[cfg(test)]
pub(crate) mod read_trace {
    use super::*;
    type Key = (u64, u64);
    type Ranges = Arc<Mutex<Vec<(u64, u64)>>>;
    static ACTIVE: Mutex<Vec<(Key, Ranges)>> = Mutex::new(Vec::new());
    use crate::file_stamp::number as identity;
    pub fn start(file: &File) -> Ranges {
        let ranges = Arc::new(Mutex::new(Vec::new()));
        ACTIVE.lock().unwrap().push((identity(file).expect("trace file identity"), ranges.clone()));
        ranges
    }
    pub fn record(file: &File, off: u64, n: usize) {
        let key = identity(file).expect("trace read file identity");
        for (_, ranges) in ACTIVE.lock().unwrap().iter().filter(|(k, _)| *k == key) {
            ranges.lock().unwrap().push((off, off + n as u64));
        }
    }
    pub fn stop(ranges: &Ranges) {
        ACTIVE.lock().unwrap().retain(|(_, r)| !Arc::ptr_eq(r, ranges));
    }
}

#[cfg(test)]
pub(crate) mod tests;
