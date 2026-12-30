//! Replace all marker tracks of an open document by marker points from a source.
use super::label::{new_track, new_uid, strict_track, CreationStreams, VerifiedCreation};
use super::{
    AffectedFrames, DocumentSnapshot, EditError, EditPatch, EditResult, EditSelection, MarkerBase,
    PreparedInput, RawSample,
};
use crate::tak::{self, Uid};
use crate::takm;
use std::collections::HashSet;
use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReconstructRefusal {
    NotLoaded,
    NotRawTak,
    UnsupportedOpen,
    FrameRateUnknown,
    FrameRateDiffers,
    NoCommonFrames,
    UnsupportedRawLayout,
    UnverifiedRawMarkers(usize),
    RawRead(String),
    Cancelled,
    TrackLengthsDiffer,
    FramesNotRising,
    NonFinitePosition,
    NoTracks,
    InvalidUnlabeledNumber,
}

impl fmt::Display for ReconstructRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotLoaded => f.write_str("파일을 먼저 열어 주세요."),
            Self::NotRawTak => f.write_str("원본은 .tak 파일이어야 해요."),
            Self::UnsupportedOpen => f.write_str("이 파일의 마커는 원본으로 되돌릴 수 없어요."),
            Self::FrameRateUnknown => f.write_str("파일의 프레임 속도를 확인할 수 없어요."),
            Self::FrameRateDiffers => f.write_str("원본과 프레임 속도가 달라 되돌릴 수 없어요."),
            Self::NoCommonFrames => f.write_str("원본과 겹치는 프레임이 없어 되돌릴 수 없어요."),
            Self::UnsupportedRawLayout => f.write_str("원본 마커 기록의 형식을 읽을 수 없어 되돌릴 수 없어요."),
            Self::UnverifiedRawMarkers(count) => write!(f, "원본 마커 기록 {count}개를 확인할 수 없어 되돌릴 수 없어요."),
            Self::RawRead(reason) => write!(f, "원본 파일을 읽지 못했어요. ({reason})"),
            Self::Cancelled => f.write_str("취소했어요."),
            Self::TrackLengthsDiffer => f.write_str("점의 개수와 프레임 개수가 달라요."),
            Self::FramesNotRising => f.write_str("프레임 번호가 커지는 순서가 아니에요."),
            Self::NonFinitePosition => f.write_str("점 위치 값이 올바르지 않아요."),
            Self::NoTracks => f.write_str("바꿀 마커가 없어요."),
            Self::InvalidUnlabeledNumber => f.write_str("마커 번호를 확인할 수 없어요."),
        }
    }
}
impl std::error::Error for ReconstructRefusal {}

/// One marker track of a source, in the file's own coordinates and units.
#[derive(Clone, Debug, PartialEq)]
pub struct ReconstructTrack {
    /// Digits after `Unlabeled ` to keep that name; None gets the next unused number.
    pub number: Option<String>,
    pub uid: Option<Uid>,
    pub frames: Vec<u32>,
    pub positions: Vec<[f32; 3]>,
}

/// Points for replacing every marker track of an open document.
#[derive(Clone, Debug, PartialEq)]
pub struct ReconstructInput {
    pub first_frame: u32,
    pub last_frame: u32,
    pub frame_rate: Option<f64>,
    pub tracks: Vec<ReconstructTrack>,
}

/// One prepared reconstruct result. `patch` is None when the document already matches.
#[derive(Debug)]
pub struct ReconstructOutcome {
    pub patch: Option<EditPatch>,
    pub result: EditResult,
}

fn changed_count(bytes: &mut [u8], at: usize, delta: i64) -> Result<(), ReconstructRefusal> {
    let count = bytes.get_mut(at..at + 4).ok_or(ReconstructRefusal::UnsupportedOpen)?;
    let original = u32::from_le_bytes(count.try_into().map_err(|_| ReconstructRefusal::UnsupportedOpen)?) as i64;
    let value = u32::try_from(original + delta).map_err(|_| ReconstructRefusal::UnsupportedOpen)?;
    count.copy_from_slice(&value.to_le_bytes());
    Ok(())
}

fn unlabeled_number_name(name: &str) -> bool {
    name.strip_prefix("Unlabeled ").is_some_and(|number| {
        !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
    })
}

/// Read a raw `.tak` into the plain input. Reads the file; run on a worker.
pub fn read_reconstruct_input(path: &Path, cancelled: &AtomicBool) -> Result<ReconstructInput, ReconstructRefusal> {
    if cancelled.load(Ordering::Acquire) { return Err(ReconstructRefusal::Cancelled); }
    if !tak::is_take_path(path) || takm::is_takm_path(path) || crate::c3d::uses_c3d(path) {
        return Err(ReconstructRefusal::NotRawTak);
    }
    let read = PreparedInput::read_from_path(path);
    if cancelled.load(Ordering::Acquire) { return Err(ReconstructRefusal::Cancelled); }
    let (raw_input, raw_take) = read.map_err(|error| match error {
        EditError::DuplicateUid | EditError::InvalidRange | EditError::InvalidFrameOrder | EditError::UnsupportedLayout =>
            ReconstructRefusal::UnsupportedRawLayout,
        other => ReconstructRefusal::RawRead(other.to_string()),
    })?;
    let input = raw_input.document_input();
    let mut unverified = 0usize;
    let mut tracks = Vec::with_capacity(input.tracks.len());
    for (index, track) in input.tracks.iter().enumerate() {
        if index % 64 == 0 && cancelled.load(Ordering::Acquire) { return Err(ReconstructRefusal::Cancelled); }
        if !track.samples.is_empty() && strict_track(track).is_err() {
            unverified += 1;
            continue;
        }
        let number = if track.label.is_none() && unlabeled_number_name(&track.name) {
            Some(track.name.strip_prefix("Unlabeled ").expect("checked prefix").to_owned())
        } else {
            None
        };
        tracks.push(ReconstructTrack {
            number,
            uid: Some(track.uid),
            frames: track.samples.iter().map(|sample| sample.frame()).collect(),
            positions: track.samples.iter().map(|sample| sample.xyz()).collect(),
        });
    }
    if cancelled.load(Ordering::Acquire) { return Err(ReconstructRefusal::Cancelled); }
    if unverified > 0 { return Err(ReconstructRefusal::UnverifiedRawMarkers(unverified)); }
    Ok(ReconstructInput {
        first_frame: input.first_frame,
        last_frame: input.last_frame,
        frame_rate: Some(raw_take.frame_rate),
        tracks,
    })
}

/// Replace every marker track with points from `input`. Reads no file.
pub fn reconstruct(
    snapshot: &DocumentSnapshot,
    input: &ReconstructInput,
    creation: &CreationStreams,
    cancelled: &AtomicBool,
) -> Result<ReconstructOutcome, ReconstructRefusal> {
    reconstruct_with_selection(snapshot, input, creation, EditSelection::default(), cancelled)
}

/// Same as `reconstruct`, carrying the caller's selection through the one undo step.
pub fn reconstruct_with_selection(
    snapshot: &DocumentSnapshot,
    input: &ReconstructInput,
    creation: &CreationStreams,
    selection: EditSelection,
    cancelled: &AtomicBool,
) -> Result<ReconstructOutcome, ReconstructRefusal> {
    if cancelled.load(Ordering::Acquire) { return Err(ReconstructRefusal::Cancelled); }
    let open = snapshot.input().ok_or(ReconstructRefusal::NotLoaded)?;
    if snapshot.is_c3d_lineage() { return Err(ReconstructRefusal::UnsupportedOpen); }
    let open_fps = snapshot.frame_rate().filter(|fps| fps.is_finite() && *fps > 0.0)
        .ok_or(ReconstructRefusal::FrameRateUnknown)?;
    if let Some(fps) = input.frame_rate {
        if !fps.is_finite() || fps <= 0.0 || open_fps.to_bits() != fps.to_bits() {
            return Err(ReconstructRefusal::FrameRateDiffers);
        }
    }
    if input.tracks.is_empty() { return Err(ReconstructRefusal::NoTracks); }
    for track in &input.tracks {
        if track.frames.len() != track.positions.len() {
            return Err(ReconstructRefusal::TrackLengthsDiffer);
        }
        if track.frames.windows(2).any(|pair| pair[1] <= pair[0]) {
            return Err(ReconstructRefusal::FramesNotRising);
        }
        // Real raw files hold no NaN rows (192 files, 24,278,856 rows counted); a gap is a missing row.
        // NaN is kept bit for bit only if it occurs; infinities are refused.
        if track.positions.iter().flatten().any(|value| value.is_infinite()) {
            return Err(ReconstructRefusal::NonFinitePosition);
        }
        if track.number.as_deref().is_some_and(|suffix| {
            suffix.is_empty() || !suffix.bytes().all(|b| b.is_ascii_digit())
        }) {
            return Err(ReconstructRefusal::InvalidUnlabeledNumber);
        }
    }
    let first = open.first_frame.max(input.first_frame);
    let last = open.last_frame.min(input.last_frame);
    if first > last { return Err(ReconstructRefusal::NoCommonFrames); }
    let mut included: Vec<(&ReconstructTrack, Vec<RawSample>)> = Vec::new();
    for track in &input.tracks {
        let samples: Vec<RawSample> = track.frames.iter().zip(&track.positions)
            .filter(|(frame, _)| first <= **frame && **frame <= last)
            .map(|(frame, xyz)| RawSample::new(*frame, *xyz))
            .collect();
        if !samples.is_empty() { included.push((track, samples)); }
    }
    if included.is_empty() { return Err(ReconstructRefusal::NoCommonFrames); }
    let donor = snapshot.base_tracks().iter().find(|track| strict_track(track).is_ok())
        .or_else(|| snapshot.tracks().map(|track| track.as_ref()).find(|track| strict_track(track).is_ok()))
        .ok_or(ReconstructRefusal::UnsupportedOpen)?;
    let mut used: HashSet<String> = included.iter()
        .filter_map(|(track, _)| track.number.as_ref().map(|suffix| format!("Unlabeled {suffix}")))
        .collect();
    let mut next = 1u64;
    let mut pending: HashSet<Uid> = HashSet::new();
    for (source, _) in &included {
        if let Some(uid) = source.uid {
            if !pending.insert(uid) { return Err(ReconstructRefusal::UnsupportedOpen); }
        }
    }
    let mut proof: Option<VerifiedCreation<'_>> = None;
    let mut tracks = Vec::with_capacity(included.len());
    for (index, (source, samples)) in included.into_iter().enumerate() {
        if index % 64 == 0 && cancelled.load(Ordering::Acquire) { return Err(ReconstructRefusal::Cancelled); }
        let name = match &source.number {
            Some(suffix) => format!("Unlabeled {suffix}"),
            None => loop {
                let candidate = format!("Unlabeled {next}");
                next += 1;
                if used.insert(candidate.clone()) { break candidate; }
            },
        };
        let uid = match source.uid {
            Some(uid) => uid,
            None => {
                if proof.is_none() {
                    proof = Some(creation.verify(snapshot).map_err(|_| ReconstructRefusal::UnsupportedOpen)?);
                }
                let uid = new_uid(proof.as_ref().expect("proof verified above"), snapshot, &pending);
                pending.insert(uid);
                uid
            }
        };
        let track = new_track(donor, uid, name, None, samples)
            .map_err(|_| ReconstructRefusal::UnsupportedOpen)?;
        strict_track(&track).map_err(|_| ReconstructRefusal::UnsupportedOpen)?;
        tracks.push(track);
    }
    let total_samples: usize = tracks.iter().map(|track| track.samples.len()).sum();
    let same = snapshot.track_order().len() == tracks.len()
        && snapshot.track_order().iter().zip(&tracks).all(|(uid, track)| *uid == track.uid
            && snapshot.track(uid).is_some_and(|old| old.name == track.name && old.label == track.label
                && old.samples == track.samples && old.records == track.records));
    let result = EditResult {
        tracks: tracks.len(),
        samples: total_samples,
        gaps: 0,
        skipped: 0,
        message: if same {
            "Reconstruct · 바꿀 내용이 없어요.".into()
        } else {
            format!("Reconstruct · {} tracks · {} samples", tracks.len(), total_samples)
        },
    };
    if same { return Ok(ReconstructOutcome { patch: None, result }); }
    let old_count = snapshot.base_tracks().len() as i64;
    let new_count = tracks.len() as i64;
    let delta = new_count - old_count;
    let open_prefix = snapshot.definition_prefix().unwrap_or_else(|| snapshot.base_nodes_prefix());
    let mut base_nodes_prefix = open_prefix.to_vec();
    changed_count(&mut base_nodes_prefix, 1, delta)?;
    let mut base_channels_prefix = snapshot.base_channels_prefix().to_vec();
    changed_count(&mut base_channels_prefix, 6, delta)?;
    let definition_prefix = snapshot.definition_prefix().map(|prefix| {
        let mut bytes = prefix.to_vec();
        changed_count(&mut bytes, 1, delta).map(|()| Arc::<[u8]>::from(bytes))
    }).transpose()?;
    let new_uids: HashSet<Uid> = tracks.iter().map(|track| track.uid).collect();
    let selected = selection.selected.iter().copied().filter(|uid| new_uids.contains(uid)).collect();
    let order: Vec<Uid> = selection.order.iter().copied().filter(|uid| new_uids.contains(uid)).collect();
    let primary = selection.primary.filter(|uid| new_uids.contains(uid)).or_else(|| order.last().copied());
    let selection_after = EditSelection { selected, order, primary, armed_label: selection.armed_label };
    let base = MarkerBase::new(tracks.clone(), base_nodes_prefix.into(), base_channels_prefix.into());
    let patch = EditPatch::with_marker_base(snapshot, tracks, base, definition_prefix,
        selection, selection_after, AffectedFrames { first: open.first_frame, last: open.last_frame }, result.clone())
        .map_err(|_| ReconstructRefusal::UnsupportedOpen)?;
    Ok(ReconstructOutcome { patch: Some(patch), result })
}

#[cfg(test)]
pub(crate) mod fixture;
#[cfg(test)]
mod tests;
