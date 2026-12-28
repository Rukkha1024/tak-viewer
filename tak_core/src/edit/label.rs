//! Label sample moves. Operations prepare one atomic patch on a worker thread.
use super::{
    AffectedFrames, DocumentId, DocumentSnapshot, EditError, EditPatch, EditResult, EditSelection,
    left_out_text, LabelKey, LeftOut, RawSample, RawTrack, RecordBytes, TrackChange,
};
use crate::tak::{channels, nodes, skeleton, Uid};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Select an inclusive range or grow a fragment from the current sample.
#[derive(Clone, Debug)]
pub enum LabelScope {
    SelectedOrAll { range: Option<(u32, u32)> },
    FragmentSpike { max_gap: u32, max_spike_mm: u32, display_mm_per_unit: f64 },
}
impl Default for LabelScope {
    fn default() -> Self {
        Self::SelectedOrAll { range: None }
    }
}

#[derive(Clone, Debug)]
pub struct LabelRequest {
    pub source: Uid,
    pub target: LabelKey,
    pub current_frame: u32,
    pub scope: LabelScope,
    pub backward: bool,
    pub forward: bool,
    pub increment: bool,
    /// Visible list order, left column top-to-bottom then right. The caller may prefix a
    /// hidden current target so a successful increment enters the first visible result.
    pub visible_labels: Vec<LabelKey>,
    pub selection: EditSelection,
}
#[derive(Clone, Debug)]
pub struct UnlabelRequest {
    pub tracks: Vec<Uid>,
    pub current_frame: u32,
    pub scope: LabelScope,
    pub backward: bool,
    pub forward: bool,
    pub selection: EditSelection,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IncrementResult {
    NotApplied,
    Disabled,
    Next(LabelKey),
    NoNextLabel,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SkipReason {
    MissingTrack,
    NotLabeled,
    NoSamplesInScope,
}
impl SkipReason {
    pub fn message_ko(&self) -> &'static str {
        match self {
            Self::MissingTrack => "선택한 마커가 없어요.",
            Self::NotLabeled => "이미 이름이 없는 마커예요.",
            Self::NoSamplesInScope => "선택한 범위에 점이 없어요.",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SkippedTrack {
    pub uid: Uid,
    pub reason: SkipReason,
}
/// Retains skipped-track reasons even if every track was skipped and no patch exists.
#[derive(Clone, Debug)]
pub struct LabelOutcome {
    pub patch: Option<EditPatch>,
    pub increment: IncrementResult,
    pub skipped: Vec<SkippedTrack>,
    pub already_assigned: bool,
}

/// No wrap; duplicate identities or an absent current identity are an invalid visible list.
pub fn next_label_in_order(
    order: &[LabelKey],
    current: LabelKey,
) -> Result<Option<LabelKey>, EditError> {
    let mut seen = HashSet::new();
    if order.iter().any(|key| !seen.insert(*key)) {
        return Err(EditError::AmbiguousLabel);
    }
    let at = order
        .iter()
        .position(|key| *key == current)
        .ok_or_else(|| EditError::Other("선택한 라벨이 현재 목록에 없어요.".into()))?;
    Ok(order.get(at + 1).copied())
}

/// Proof for creating nodes, obtained off-thread from this document's exact original streams.
/// Phase 1 retains record fragments but does not retain or prove the complete node suffix, so
/// creation is refused unless the caller supplies and validates both complete source streams.
#[derive(Clone, Copy)]
pub struct VerifiedCreation<'a> {
    document_id: DocumentId,
    nodes: &'a [u8],
    channels: &'a [u8],
}

/// Original streams retained by the background worker for later creation proofs. Keep these
/// with the loaded document: a TAKM source can change after a save, while the immutable input
/// still describes the first loaded records. Reading never writes to the source.
pub struct CreationStreams {
    nodes: Vec<u8>,
    channels: Vec<u8>,
}
impl CreationStreams {
    /// Retain server-verified marker streams without calling local filesystem APIs.
    pub fn from_streams(nodes: Vec<u8>, channels: Vec<u8>) -> Self { Self { nodes, channels } }

    pub(super) fn nodes(&self) -> &[u8] { &self.nodes }
    pub(super) fn channels(&self) -> &[u8] { &self.channels }

    pub fn read_from_path(path: &Path) -> Result<Self, EditError> {
        let mut source = super::source::Source::read(path)?;
        let ni = source.streams.iter().position(|s|s.name=="Nodes.dat").ok_or(EditError::UnsupportedLayout)?;
        let ci = source.streams.iter().position(|s|s.name=="Channels.dat").ok_or(EditError::UnsupportedLayout)?;
        let nodes = std::mem::take(&mut source.streams[ni].bytes);
        let channels = std::mem::take(&mut source.streams[ci].bytes);
        Ok(Self { nodes, channels })
    }
    pub fn verify<'a>(
        &'a self,
        snapshot: &DocumentSnapshot,
    ) -> Result<VerifiedCreation<'a>, EditError> {
        VerifiedCreation::from_source_streams(snapshot, &self.nodes, &self.channels)
    }
}

/// Short and full text for tracks an edit left out.
pub fn skipped_tracks_text(input: &DocumentSnapshot, skipped: &[SkippedTrack]) -> (String, String) {
    let parts: Vec<_> = skipped.iter().map(|skip| LeftOut {
        name: input.track(&skip.uid).map_or("", |t| t.name.as_str()),
        frames: None,
        reason: skip.reason.message_ko(),
    }).collect();
    left_out_text(&parts, "개")
}

fn other(message: &str) -> EditError {
    EditError::Other(message.into())
}
fn strict_track(track: &RawTrack) -> Result<(), EditError> {
    if !track.records.serialization_verified || track.uid == [0; 16] {
        return Err(EditError::UnsupportedLayout);
    }
    let raw = &track.records.node;
    if raw.len() < 10 + 68 || !raw.starts_with(b"\x06\x00Marker") {
        return Err(EditError::UnsupportedLayout);
    }
    let chars = u16::from_le_bytes([raw[8], raw[9]]) as usize;
    let end = 10usize
        .checked_add(chars.checked_mul(2).ok_or(EditError::UnsupportedLayout)?)
        .ok_or(EditError::UnsupportedLayout)?;
    if end.checked_add(68) != Some(raw.len()) {
        return Err(EditError::UnsupportedLayout);
    }
    let tail = &raw[end..];
    if tail[19..35] != track.uid {
        return Err(EditError::UnsupportedLayout);
    }
    let (parent, slot) = nodes::marker_trailer_membership(tail).ok_or(EditError::UnsupportedLayout)?;
    let slot = slot as i32;
    if (parent == [0; 16] && (slot != 0 || track.label.is_some()))
        || (parent != [0; 16] && track.label != Some(LabelKey { parent, slot }))
    {
        return Err(EditError::UnsupportedLayout);
    }
    let words: Vec<u16> = raw[10..end]
        .chunks_exact(2)
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect();
    let json = String::from_utf16(&words).map_err(|_| EditError::UnsupportedLayout)?;
    let obj: serde_json::Value =
        serde_json::from_str(&json).map_err(|_| EditError::UnsupportedLayout)?;
    let props = obj
        .get("properties")
        .and_then(|v| v.as_array())
        .ok_or(EditError::UnsupportedLayout)?;
    let names: Vec<_> = props
        .iter()
        .filter(|p| p.get("name").and_then(|v| v.as_str()) == Some("NodeName"))
        .collect();
    if names.len() != 1
        || names[0].get("value").and_then(|v| v.as_str()) != Some(track.name.as_str())
    {
        return Err(EditError::UnsupportedLayout);
    }
    let header = &track.records.translation_header;
    let at = channels::TRANSLATION.len();
    if header.len() != at + 32
        || !header.starts_with(channels::TRANSLATION)
        || header[at..at + 16] != track.uid
        || header[at + 16..at + 28] != [0; 12]
    {
        return Err(EditError::UnsupportedLayout);
    }
    Ok(())
}

fn verify_edit_tracks<'a>(tracks: impl IntoIterator<Item = &'a RawTrack>) -> Result<(), EditError> {
    let unverified = tracks.into_iter().filter(|t| strict_track(t).is_err()).count();
    if unverified > 0 { return Err(EditError::UnverifiedMarkers(unverified)); }
    Ok(())
}

impl<'a> VerifiedCreation<'a> {
    /// Prove marker-node suffix, complete channel inventory, original raw records and counts.
    /// Reuse across revisions of the same document; validation is against the immutable input.
    pub fn from_source_streams(
        snapshot: &DocumentSnapshot,
        node_bytes: &'a [u8],
        channel_bytes: &'a [u8],
    ) -> Result<Self, EditError> {
        let input = snapshot.input().ok_or(EditError::NotLoaded)?;
        for name in ["Nodes.dat", "Channels.dat"] {
            if input.streams.iter().filter(|s| s.name == name).count() != 1 {
                return Err(EditError::UnsupportedLayout);
            }
        }
        if node_bytes.len() < 5
            || node_bytes[0] != 2
            || !node_bytes.starts_with(&input.nodes_prefix)
            || !channel_bytes.starts_with(&input.channels_prefix)
            || channel_bytes.len() < 10
        {
            return Err(EditError::UnsupportedLayout);
        }
        let node_count = u32::from_le_bytes(node_bytes[1..5].try_into().unwrap());
        let channel_count = u32::from_le_bytes(channel_bytes[6..10].try_into().unwrap());
        if (node_count as usize) < input.tracks.len()
            || (channel_count as usize) < input.tracks.len()
            || node_count == u32::MAX
            || channel_count == u32::MAX
        {
            return Err(EditError::UnsupportedLayout);
        }
        let originals: HashMap<Uid, &RawTrack> = input.tracks.iter().map(|t| (t.uid, t)).collect();
        if originals.len() != input.tracks.len() {
            return Err(EditError::DuplicateUid);
        }
        verify_edit_tracks(&input.tracks)?;
        let mut pos = input.nodes_prefix.len();
        let mut seen = HashSet::new();
        while pos < node_bytes.len() {
            if !node_bytes[pos..].starts_with(b"\x06\x00Marker") || node_bytes.len() - pos < 10 {
                return Err(EditError::UnsupportedLayout);
            }
            let chars = u16::from_le_bytes([node_bytes[pos + 8], node_bytes[pos + 9]]) as usize;
            let end = pos
                .checked_add(10 + chars * 2 + 68)
                .ok_or(EditError::UnsupportedLayout)?;
            if end > node_bytes.len() {
                return Err(EditError::UnsupportedLayout);
            }
            let uid: Uid = node_bytes[end - 49..end - 33].try_into().unwrap();
            let track = originals.get(&uid).ok_or(EditError::UnsupportedLayout)?;
            if !seen.insert(uid) || &node_bytes[pos..end] != track.records.node.as_ref() {
                return Err(EditError::UnsupportedLayout);
            }
            pos = end;
        }
        if seen.len() != originals.len() {
            return Err(EditError::UnsupportedLayout);
        }
        let inventory = channels::iter_channel_inventory(channel_bytes)
            .map_err(|_| EditError::UnsupportedLayout)?;
        let mut seen_channels = HashSet::new();
        for record in inventory {
            if let Some(track) = originals.get(&record.uid) {
                if !seen_channels.insert(record.uid)
                    || record.kind != "Vector3fChannel"
                    || record.name != "Translation"
                    || channel_bytes[record.start..record.data_start]
                        != *track.records.translation_header
                    || record.n_samples != track.samples.len()
                    || !channel_bytes[record.data_start..record.data_end]
                        .chunks_exact(16)
                        .zip(track.samples.iter())
                        .all(|(a, b)| a == b.0)
                {
                    return Err(EditError::UnsupportedLayout);
                }
            }
        }
        if seen_channels.len() != originals.len() {
            return Err(EditError::UnsupportedLayout);
        }
        Ok(Self {
            document_id: snapshot.document_id(),
            nodes: node_bytes,
            channels: channel_bytes,
        })
    }
    fn check_document(&self, input: &DocumentSnapshot, additional: usize) -> Result<(), EditError> {
        if input.document_id() != self.document_id {
            return Err(EditError::WrongDocument);
        }
        let original = input.input().ok_or(EditError::NotLoaded)?;
        let created = input
            .track_order()
            .len()
            .checked_sub(original.tracks.len())
            .ok_or(EditError::UnsupportedLayout)?;
        let count = created
            .checked_add(additional)
            .ok_or(EditError::UnsupportedLayout)?;
        for (bytes, at) in [(self.nodes, 1usize), (self.channels, 6usize)] {
            let n = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
            if u32::try_from(count)
                .ok()
                .and_then(|c| n.checked_add(c))
                .is_none()
            {
                return Err(EditError::UnsupportedLayout);
            }
        }
        Ok(())
    }
}

static NEXT_UID: AtomicU64 = AtomicU64::new(1);
fn new_uid(
    proof: &VerifiedCreation<'_>,
    snapshot: &DocumentSnapshot,
    pending: &HashSet<Uid>,
) -> Uid {
    loop {
        let mut h = Sha256::new();
        h.update(format!("{:?}:{:?}", snapshot.document_id(), snapshot.revision()).as_bytes());
        h.update(std::process::id().to_le_bytes());
        h.update(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
                .to_le_bytes(),
        );
        h.update(NEXT_UID.fetch_add(1, Ordering::Relaxed).to_le_bytes());
        let digest = h.finalize();
        let mut uid: Uid = digest[..16].try_into().unwrap();
        uid[6] = (uid[6] & 0x0f) | 0x40;
        uid[8] = (uid[8] & 0x3f) | 0x80;
        if !pending.contains(&uid) && available_uid(proof, snapshot, uid) {
            return uid;
        }
    }
}

fn available_uid(proof: &VerifiedCreation<'_>, snapshot: &DocumentSnapshot, uid: Uid) -> bool {
    uid != [0; 16] && snapshot.track(&uid).is_none()
        && memchr::memmem::find(proof.nodes, &uid).is_none()
        && memchr::memmem::find(proof.channels, &uid).is_none()
        && !snapshot.definition_prefix().is_some_and(|p| memchr::memmem::find(p, &uid).is_some())
        && !snapshot.tracks().any(|t| {
            t.records.node.windows(16).any(|s| s == uid)
                || t.records.translation_header.windows(16).any(|s| s == uid)
        })
}

// Find the raw JSON string token for the NodeName property's value, keeping all other bytes.
#[derive(Debug)]
struct Token {
    text: Option<String>,
    punct: u8,
    start: usize,
    end: usize,
}
fn json_tokens(text: &str) -> Result<Vec<Token>, EditError> {
    let b = text.as_bytes();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        if b[i] == b'"' {
            i += 1;
            let mut escaped = false;
            while i < b.len() {
                let c = b[i];
                i += 1;
                if escaped {
                    escaped = false;
                    continue;
                }
                if c == b'\\' {
                    escaped = true;
                } else if c == b'"' {
                    break;
                }
            }
            let s: String =
                serde_json::from_str(text.get(start..i).ok_or(EditError::UnsupportedLayout)?)
                    .map_err(|_| EditError::UnsupportedLayout)?;
            tokens.push(Token {
                text: Some(s),
                punct: 0,
                start,
                end: i,
            });
        } else if b"{}[]:,".contains(&b[i]) {
            i += 1;
            tokens.push(Token {
                text: None,
                punct: b[start],
                start,
                end: i,
            });
        } else {
            while i < b.len() && !b[i].is_ascii_whitespace() && !b"{}[]:,".contains(&b[i]) {
                i += 1;
            }
            tokens.push(Token {
                text: None,
                punct: 0,
                start,
                end: i,
            });
        }
    }
    Ok(tokens)
}
pub(super) fn renamed_node(
    donor: &RawTrack,
    name: &str,
    uid: Uid,
    parent: Uid,
    slot: i32,
) -> Result<Arc<[u8]>, EditError> {
    strict_track(donor)?;
    if donor.name == name && donor.uid == uid {
        let mut out = donor.records.node.to_vec();
        let end = out.len() - 68;
        out[end + 48..end + 64].copy_from_slice(&parent);
        out[end + 64..].copy_from_slice(&slot.to_le_bytes());
        return Ok(out.into());
    }
    if name.trim().is_empty() || name.chars().any(char::is_control) {
        return Err(other("마커 이름을 사용할 수 없어요."));
    }
    let raw = &donor.records.node;
    let end = raw.len() - 68;
    let units: Vec<u16> = raw[10..end]
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .collect();
    let text = String::from_utf16(&units).map_err(|_| EditError::UnsupportedLayout)?;
    let tokens = json_tokens(&text)?;
    let mut stack: Vec<(u8, usize)> = Vec::new();
    let mut matches = Vec::new();
    for (i, tok) in tokens.iter().enumerate() {
        match tok.punct {
            b'{' | b'[' => stack.push((tok.punct, i)),
            b'}' | b']' => {
                let (kind, start) = stack.pop().ok_or(EditError::UnsupportedLayout)?;
                if (kind, tok.punct) != (b'{', b'}') && (kind, tok.punct) != (b'[', b']') {
                    return Err(EditError::UnsupportedLayout);
                }
                if kind == b'{' {
                    let mut depth = 0i32;
                    let mut prop_name = None;
                    let mut value = None;
                    let mut j = start + 1;
                    while j < i {
                        let t = &tokens[j];
                        if depth == 0 && j + 2 < i && tokens[j + 1].punct == b':' {
                            match (t.text.as_deref(), tokens[j + 2].text.as_deref()) {
                                (Some("name"), Some(v)) => prop_name = Some(v),
                                (Some("value"), Some(v)) => {
                                    value = Some((v, tokens[j + 2].start, tokens[j + 2].end))
                                }
                                _ => {}
                            }
                        }
                        match t.punct {
                            b'{' | b'[' => depth += 1,
                            b'}' | b']' => depth -= 1,
                            _ => {}
                        }
                        j += 1;
                    }
                    if prop_name == Some("NodeName") {
                        if let Some((v, a, b)) = value {
                            if v == donor.name {
                                matches.push((a, b));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    if !stack.is_empty() || matches.len() != 1 {
        return Err(EditError::UnsupportedLayout);
    }
    let (a, b) = matches[0];
    let value = serde_json::to_string(name).map_err(|_| EditError::UnsupportedLayout)?;
    let updated = format!("{}{}{}", &text[..a], value, &text[b..]);
    let encoded: Vec<u16> = updated.encode_utf16().collect();
    let length = u16::try_from(encoded.len()).map_err(|_| EditError::UnsupportedLayout)?;
    let mut out = Vec::with_capacity(10 + encoded.len() * 2 + 68);
    out.extend_from_slice(&raw[..8]);
    out.extend_from_slice(&length.to_le_bytes());
    for word in encoded {
        out.extend_from_slice(&word.to_le_bytes());
    }
    let mut tail = raw[end..].to_vec();
    tail[19..35].copy_from_slice(&uid);
    tail[48..64].copy_from_slice(&parent);
    tail[64..68].copy_from_slice(&slot.to_le_bytes());
    out.extend_from_slice(&tail);
    Ok(out.into())
}
fn new_track(
    donor: &RawTrack,
    uid: Uid,
    name: String,
    label: Option<LabelKey>,
    samples: Vec<RawSample>,
) -> Result<RawTrack, EditError> {
    let (parent, slot) = label.map_or(([0; 16], 0), |k| (k.parent, k.slot));
    let node = renamed_node(donor, &name, uid, parent, slot)?;
    let mut header = donor.records.translation_header.to_vec();
    let at = channels::TRANSLATION.len();
    header[at..at + 16].copy_from_slice(&uid);
    header[at + 16..at + 28].fill(0);
    header[at + 28..at + 32].fill(0);
    Ok(RawTrack {
        uid,
        name,
        label,
        records: RecordBytes {
            node,
            translation_header: header.into(),
            serialization_verified: true,
        },
        samples: samples.into(),
    })
}

fn validate_scope(
    snapshot: &DocumentSnapshot,
    current: u32,
    scope: &LabelScope,
    backward: bool,
    forward: bool,
) -> Result<(), EditError> {
    let input = snapshot.input().ok_or(EditError::NotLoaded)?;
    if current < input.first_frame || current > input.last_frame {
        return Err(EditError::InvalidRange);
    }
    if !backward && !forward {
        return Err(other("앞이나 뒤 방향을 하나 이상 선택해 주세요."));
    }
    match scope {
        LabelScope::FragmentSpike { display_mm_per_unit, .. }
            if !display_mm_per_unit.is_finite() || *display_mm_per_unit <= 0.0 =>
        {
            Err(EditError::InvalidRange)
        }
        LabelScope::SelectedOrAll {
            range: Some((first, last)),
        } if first > last || *first < input.first_frame || *last > input.last_frame => {
            Err(EditError::InvalidRange)
        }
        _ => Ok(()),
    }
}
fn select_samples(
    track: &RawTrack,
    snapshot: &DocumentSnapshot,
    current: u32,
    scope: &LabelScope,
    backward: bool,
    forward: bool,
) -> Result<(Vec<RawSample>, Vec<RawSample>), EditError> {
    let input = snapshot.input().ok_or(EditError::NotLoaded)?;
    let (mut first, mut last) = match scope {
        LabelScope::SelectedOrAll { range } => {
            range.unwrap_or((input.first_frame, input.last_frame))
        }
        LabelScope::FragmentSpike { max_gap, max_spike_mm, display_mm_per_unit } => {
            let samples = &track.samples;
            let Ok(anchor) = samples.binary_search_by_key(&current, |s| s.frame()) else {
                return Ok((Vec::new(), samples.to_vec()));
            };
            let connected = |a: RawSample, b: RawSample| {
                let frames = b.frame() - a.frame();
                if frames == 0 || frames - 1 > *max_gap {
                    return false;
                }
                let distance_sq: f64 = a.xyz().into_iter().zip(b.xyz())
                    .map(|(x, y)| (f64::from(x) - f64::from(y)).powi(2))
                    .sum();
                distance_sq.sqrt() * display_mm_per_unit <= f64::from(*max_spike_mm) * f64::from(frames)
            };
            let (mut lo, mut hi) = (anchor, anchor);
            while backward && lo > 0 && connected(samples[lo - 1], samples[lo]) {
                lo -= 1;
            }
            while forward && hi + 1 < samples.len() && connected(samples[hi], samples[hi + 1]) {
                hi += 1;
            }
            (samples[lo].frame(), samples[hi].frame())
        }
    };
    if !backward {
        first = first.max(current);
    }
    if !forward {
        last = last.min(current);
    }
    let mut moved = Vec::new();
    let mut retained = Vec::with_capacity(track.samples.len());
    for &sample in track.samples.iter() {
        if first <= last && (first..=last).contains(&sample.frame()) {
            moved.push(sample);
        } else {
            retained.push(sample);
        }
    }
    Ok((moved, retained))
}
fn merge_assignment_samples(
    existing: &[RawSample],
    moved: &[RawSample],
) -> (Vec<RawSample>, Vec<RawSample>) {
    let mut result = Vec::with_capacity(existing.len() + moved.len());
    let mut displaced = Vec::new();
    let (mut a, mut b) = (0, 0);
    while a < existing.len() && b < moved.len() {
        match existing[a].frame().cmp(&moved[b].frame()) {
            std::cmp::Ordering::Less => {
                result.push(existing[a]);
                a += 1;
            }
            std::cmp::Ordering::Greater => {
                result.push(moved[b]);
                b += 1;
            }
            std::cmp::Ordering::Equal => {
                displaced.push(existing[a]);
                result.push(moved[b]);
                a += 1;
                b += 1;
            }
        }
    }
    result.extend_from_slice(&existing[a..]);
    result.extend_from_slice(&moved[b..]);
    (result, displaced)
}

fn released_name(source: &str, used_names: &HashSet<String>) -> String {
    let base = format!("FKA-{source}");
    if !used_names.contains(&base) {
        return base;
    }
    (2u64..)
        .map(|n| format!("{base} ({n})"))
        .find(|name| !used_names.contains(name))
        .expect("available marker name")
}

/// Tracks uses visible row order, independent of pick order (Live3 §6).
pub fn merge_tracks(
    editor: &LabelEditor<'_>,
    input: &DocumentSnapshot,
    selection: EditSelection,
    upper: Uid,
    range: Option<(u32, u32)>,
    up: bool,
) -> Result<EditPatch, EditError> {
    let first = input.input().ok_or(EditError::NotLoaded)?.first_frame;
    let scope = LabelScope::SelectedOrAll { range };
    validate_scope(input, first, &scope, true, true)?;
    let mut tracks = selection.selected.iter().filter_map(|uid| input.track(uid));
    let pair_error = || other("두 줄을 선택해 주세요. 한 줄 이상은 이름이 있어야 해요.");
    let a = tracks.next().ok_or_else(pair_error)?;
    let b = tracks.next().ok_or_else(pair_error)?;
    if selection.selected.len() != 2 || (a.label.is_none() && b.label.is_none())
        || !selection.selected.contains(&upper) {
        return Err(pair_error());
    }
    let named_pair = a.label.is_some() && b.label.is_some();
    let a_above = if named_pair { a.uid == upper } else { a.label.is_some() };
    let (source, dest) = if a_above == up { (b, a) } else { (a, b) };
    strict_track(source)?;
    strict_track(dest)?;
    let (moved, retained) = select_samples(source, input, first, &scope, true, true)?;
    let (Some(start), Some(end)) = (moved.first(), moved.last()) else {
        return Err(EditError::NoChange);
    };
    // Second argument wins ties. Keep destination XYZ on overlap (inferred).
    let (samples, displaced) = merge_assignment_samples(&moved, &dest.samples);
    let mut after = (**dest).clone();
    after.samples = samples.into();
    let mut changes = vec![
        source_change(input, source.clone(), retained),
        TrackChange { uid: dest.uid, before: Some(dest.clone()), after: Some(Arc::new(after)) },
    ];
    let released = displaced.len();
    if let Some(hit) = displaced.first() {
        if !named_pair {
            return Err(EditError::Other(format!("{} 프레임에 두 점이 겹쳐 합칠 수 없어요.", hit.frame())));
        }
        changes.push(editor.release_overlap(input, source, dest, displaced)?);
    }
    let count = changes.len();
    let selected = EditSelection {
        selected: [dest.uid].into(),
        order: vec![dest.uid],
        primary: Some(dest.uid),
        armed_label: selection.armed_label,
    };
    EditPatch::prepare(input, changes, selection, selected,
        AffectedFrames { first: start.frame(), last: end.frame() },
        EditResult {
            tracks: count, samples: moved.len(),
            message: format!("Merge {} · {} points to {} · {} released",
                if up { "Up" } else { "Down" }, moved.len() - released, dest.name, released),
            ..EditResult::default()
        }).map(|patch| patch.with_transfers(|changes| {
            moved.iter().map(|s| {
                let overlap = dest.samples.binary_search_by_key(&s.frame(), |p| p.frame()).is_ok();
                (source.uid, if overlap { changes[2].uid } else { dest.uid }, s.frame())
            }).collect()
        }))
}

fn source_change(input: &DocumentSnapshot, source: Arc<RawTrack>, retained: Vec<RawSample>) -> TrackChange {
    let mut after = (*source).clone();
    after.samples = retained.into();
    // Original records must survive saving. A new empty Unlabeled track can be removed.
    let remove = after.samples.is_empty() && source.label.is_none()
        && input.input().is_some_and(|original| !original.tracks.iter().any(|t| t.uid == source.uid));
    TrackChange {
        uid: source.uid,
        before: Some(source),
        after: (!remove).then(|| Arc::new(after)),
    }
}
// A malformed, provably different LabelGroup must not block creation for an unrelated parent.
// A malformed group with an unreadable identity or the requested identity remains a rejection.
fn creation_groups(
    raw: &[u8],
    target: Uid,
    target_name: Option<&str>,
) -> Result<Vec<crate::tak::LabelGroup>, EditError> {
    if let Ok(groups) = nodes::label_groups(raw) {
        return Ok(groups);
    }
    let signature = b"\x0a\x00LabelGroup";
    let starts: Vec<_> = memchr::memmem::find_iter(raw, signature).collect();
    let mut result = Vec::new();
    for (i, &start) in starts.iter().enumerate() {
        let end = starts.get(i + 1).copied().unwrap_or(raw.len());
        let chunk = &raw[start..end];
        let offset = signature.len();
        let chars = chunk
            .get(offset..offset + 2)
            .ok_or(EditError::UnsupportedLayout)?;
        let chars = u16::from_le_bytes([chars[0], chars[1]]) as usize;
        let trailer = offset
            .checked_add(2 + chars * 2)
            .ok_or(EditError::UnsupportedLayout)?;
        let prefix = chunk
            .get(trailer..trailer + 17)
            .ok_or(EditError::UnsupportedLayout)?;
        if prefix[..16] != [0; 16] || prefix[16] != 8 {
            return Err(EditError::UnsupportedLayout);
        }
        let uid: Uid = chunk
            .get(trailer + 17..trailer + 33)
            .ok_or(EditError::UnsupportedLayout)?
            .try_into()
            .map_err(|_| EditError::UnsupportedLayout)?;
        match nodes::label_groups(chunk) {
            Ok(groups) if groups.len() == 1 && groups[0].uid == uid => result.extend(groups),
            _ if uid != target => {
                if let Some(name) = target_name {
                    // Even an unrelated group with damaged display fields may declare the same
                    // name. Parse its declaration list before calling it unrelated.
                    let mut reader = crate::tak::container::Reader::new(chunk, trailer + 33)
                        .map_err(|_| EditError::UnsupportedLayout)?;
                    if reader.u32().map_err(|_| EditError::UnsupportedLayout)? != 0 {
                        return Err(EditError::UnsupportedLayout);
                    }
                    reader.text().map_err(|_| EditError::UnsupportedLayout)?;
                    let count = reader.u32().map_err(|_| EditError::UnsupportedLayout)? as usize;
                    if count > (chunk.len() - reader.pos) / 6 {
                        return Err(EditError::UnsupportedLayout);
                    }
                    for _ in 0..count {
                        let declared = reader.text().map_err(|_| EditError::UnsupportedLayout)?;
                        reader.u32().map_err(|_| EditError::UnsupportedLayout)?;
                        if declared == name {
                            return Err(EditError::AmbiguousLabel);
                        }
                    }
                }
                continue;
            }
            _ => return Err(EditError::UnsupportedLayout),
        }
    }
    Ok(result)
}

fn missing_label_donor<'a>(
    snapshot: &'a DocumentSnapshot,
    proof: &VerifiedCreation<'_>,
    target: LabelKey,
) -> Result<(&'a RawTrack, String), EditError> {
    if target.parent == [0; 16] {
        return Err(EditError::MissingDeclaration);
    }
    let declaration = snapshot
        .label(&target)
        .ok_or(EditError::MissingDeclaration)?;
    if snapshot.tracks().any(|t| t.name == declaration.name) {
        return Err(other(
            "같은 이름의 마커가 이미 있어 새 궤적을 만들 수 없어요.",
        ));
    }
    let mut warnings = Vec::new();
    let assets = skeleton::read_assets(proof.nodes, &[], &mut warnings);
    let matching_assets: Vec<_> = assets.iter().filter(|a| a.uid == target.parent).collect();
    let groups = creation_groups(
        snapshot.definition_prefix().unwrap_or(proof.nodes),
        target.parent,
        matching_assets
            .is_empty()
            .then_some(declaration.name.as_str()),
    )?;
    let matching_groups: Vec<_> = groups.iter().filter(|g| g.uid == target.parent).collect();
    if matching_groups.len() + matching_assets.len() != 1 {
        return Err(other("지원하는 고유한 라벨 소속을 확인할 수 없어요."));
    }
    if let Some(asset) = matching_assets.first() {
        let model = asset.labeling_model().ok_or(EditError::UnsupportedLayout)?;
        if target.slot == 0 {
            return Err(EditError::UnsupportedLayout);
        }
        let primary: Vec<_> = model
            .constraints
            .iter()
            .filter(|c| c.primary && c.slot == target.slot)
            .collect();
        if primary.len() != 1 || primary[0].name != declaration.name {
            return Err(EditError::MissingDeclaration);
        }
        for secondary in model
            .constraints
            .iter()
            .filter(|c| !c.primary && c.slot == target.slot)
        {
            if target.slot <= 0
                || secondary.name != primary[0].name
                || secondary.joint_id == primary[0].joint_id
            {
                return Err(EditError::UnsupportedLayout);
            }
        }
        let donor = snapshot
            .track_order()
            .iter()
            .filter_map(|id| snapshot.track(id))
            .find(|t| {
                t.label.is_some_and(|k| {
                    k.parent == target.parent
                        && ((k.slot > 0 && target.slot > 0) || (k.slot < 0 && target.slot < 0))
                }) && strict_track(t).is_ok()
            })
            .ok_or_else(|| {
                other("같은 소속과 종류의 원본 마커가 없어 새 궤적을 만들 수 없어요.")
            })?;
        return Ok((donor.as_ref(), declaration.name.clone()));
    }
    let group = matching_groups[0];
    if target.slot < 0
        || !group
            .labels
            .iter()
            .any(|(name, slot)| name == &declaration.name && *slot == target.slot as u32)
        || groups
            .iter()
            .flat_map(|g| &g.labels)
            .filter(|(name, _)| name == &declaration.name)
            .count()
            != 1
    {
        return Err(EditError::MissingDeclaration);
    }
    Ok((group_donor(snapshot)?, declaration.name.clone()))
}

fn group_donor(snapshot: &DocumentSnapshot) -> Result<&RawTrack, EditError> {
    snapshot
        .track_order()
        .iter()
        .filter_map(|id| snapshot.track(id))
        .find(|t| common_marker(t))
        .map(Arc::as_ref)
        .ok_or_else(|| other("같은 파일에 확인된 마커 기록이 없어 새 궤적을 만들 수 없어요."))
}
/// Share Unlabel's safe fallback. Preserve the collision target's trailer when it is ordinary.
fn free_template<'a>(input: &'a DocumentSnapshot, target: Option<&'a RawTrack>) -> Result<&'a RawTrack, EditError> {
    let tracks = || input.track_order().iter().filter_map(|id| input.track(id)).map(Arc::as_ref);
    tracks().find(|t| t.label.is_none() && strict_track(t).is_ok())
        .or_else(|| target.filter(|t| common_marker(t)))
        .or_else(|| tracks().find(|t| common_marker(t)))
        .ok_or_else(|| other("이름 없는 점을 만들 때 본뜰 마커 기록이 없어요."))
}

fn common_marker(t: &RawTrack) -> bool {
    marker_properties(t, false)
}

fn marker_properties(t: &RawTrack, allow_name_only: bool) -> bool {
    if strict_track(t).is_err() {
        return false;
    }
    let bytes = &t.records.node;
    let units: Vec<u16> = bytes[10..bytes.len() - 68]
        .chunks_exact(2)
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect();
    let Some(obj) = String::from_utf16(&units)
        .ok()
        .and_then(|v| serde_json::from_str::<serde_json::Value>(&v).ok())
    else {
        return false;
    };
    let Some(props) = obj.get("properties").and_then(|v| v.as_array()) else {
        return false;
    };
    (props.len() == 2 || (allow_name_only && props.len() == 1))
        && props[0].get("name").and_then(|v| v.as_str()) == Some("NodeName")
        && props[0].get("value").and_then(|v| v.as_str()) == Some(&t.name)
        && (props.len() == 1 || (props[1].get("name").and_then(|v| v.as_str()) == Some("NodeVisible")
            && props[1].get("value").and_then(|v| v.as_str()) == Some("true")))
}
fn replace_selection(selection: &mut EditSelection, old: Uid, new: Uid) {
    if selection.selected.remove(&old) && !selection.selected.insert(new) {
        // Both selected: preserve the primary point's place in the order.
        let duplicate = if selection.primary == Some(old) { new } else { old };
        selection.order.retain(|id| *id != duplicate);
    }
    if selection.primary == Some(old) {
        selection.primary = Some(new);
    }
    for id in &mut selection.order {
        if *id == old { *id = new; }
    }
}

/// Construct without proof for moves between existing trajectories. Attach verified complete
/// source streams to allow supported new trajectories. All methods run off the UI thread.
#[derive(Default)]
pub struct LabelEditor<'a> {
    creation: Option<&'a VerifiedCreation<'a>>,
    streams: Option<&'a CreationStreams>,
}
impl<'a> LabelEditor<'a> {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn with_creation(proof: &'a VerifiedCreation<'a>) -> Self {
        Self {
            creation: Some(proof),
            streams: None,
        }
    }
    /// Defer verification until this edit needs to create a trajectory.
    pub fn with_creation_streams(streams: &'a CreationStreams) -> Self {
        Self {
            creation: None,
            streams: Some(streams),
        }
    }
    fn proof(
        &self,
        input: &DocumentSnapshot,
        additional: usize,
    ) -> Result<VerifiedCreation<'a>, EditError> {
        let proof = match (self.creation, self.streams) {
            (Some(proof), _) => *proof,
            (None, Some(streams)) => streams.verify(input)?,
            _ => return Err(other("원본 기록 전체를 확인하지 않아 새 마커를 만들 수 없어요.")),
        };
        proof.check_document(input, additional)?;
        Ok(proof)
    }
    fn release_overlap(
        &self,
        input: &DocumentSnapshot,
        source: &RawTrack,
        destination: &RawTrack,
        displaced: Vec<RawSample>,
    ) -> Result<TrackChange, EditError> {
        let proof = self.proof(input, 1)?;
        let donor = free_template(input, Some(destination))?;
        let name = released_name(&source.name, &input.tracks().map(|t| t.name.clone()).collect());
        let uid = new_uid(&proof, input, &HashSet::new());
        let created = new_track(donor, uid, name, None, displaced)?;
        strict_track(&created)?;
        Ok(TrackChange { uid, before: None, after: Some(Arc::new(created)) })
    }

    pub fn label_with_outcome(
        &self,
        input: &DocumentSnapshot,
        request: &LabelRequest,
    ) -> Result<LabelOutcome, EditError> {
        self.assign(input, request, false)
    }

    /// Append a LabelGroup member and assign its first samples as one undo step.
    pub fn add_additional(
        &self,
        input: &DocumentSnapshot,
        request: &LabelRequest,
        name: &str,
    ) -> Result<EditPatch, EditError> {
        self.add_additional_in(input, request, name, None)
    }

    /// For a new set, a zero parent requests allocation. Replay supplies its recorded UID.
    pub fn add_additional_in(
        &self,
        input: &DocumentSnapshot,
        request: &LabelRequest,
        name: &str,
        new_set: Option<&str>,
    ) -> Result<EditPatch, EditError> {
        if !input.track(&request.source).is_some_and(|t| t.label.is_none()) {
            return Err(other("이름 없는 마커를 선택하세요."));
        }
        let mut request = request.clone();
        let proof;
        let editor;
        let (stage, header, assignment) = if let Some(set_name) = new_set {
            proof = self.proof(input, 1)?;
            let parent = &mut request.target.parent;
            if *parent == [0; 16] {
                *parent = new_uid(&proof, input, &HashSet::new());
            } else if !available_uid(&proof, input, *parent) {
                return Err(EditError::DuplicateUid);
            }
            let (stage, header) = input.with_empty_group(*parent, set_name)?;
            editor = LabelEditor::with_creation(&proof);
            (stage, Some(header), &editor)
        } else {
            (input.clone(), None, self)
        };
        let staged = stage.with_additional(request.target, name)?;
        request.increment = false;
        if !matches!(request.scope, LabelScope::SelectedOrAll { range: Some(_) }) {
            request.scope = LabelScope::default();
            request.forward = true;
            request.backward = true;
        }
        let mut patch = assignment.assign(&staged, &request, true)?.patch.ok_or(EditError::NoChange)?;
        patch.start_before_definition(input);
        if let Some(header) = header {
            input.remember_group(request.target.parent, header)?;
        }
        Ok(patch)
    }

    fn assign(
        &self,
        input: &DocumentSnapshot,
        request: &LabelRequest,
        additional: bool,
    ) -> Result<LabelOutcome, EditError> {
        validate_scope(
            input,
            request.current_frame,
            &request.scope,
            request.backward,
            request.forward,
        )?;
        let source = input
            .track(&request.source)
            .ok_or_else(|| other("선택한 마커가 없어요."))?
            .clone();
        if !additional && source
            .samples
            .binary_search_by_key(&request.current_frame, |s| s.frame())
            .is_err()
        {
            return Err(other("현재 프레임에 선택한 점이 없어요."));
        }
        if source.label == Some(request.target) {
            return Ok(LabelOutcome {
                patch: None,
                increment: IncrementResult::NotApplied,
                skipped: vec![],
                already_assigned: true,
            });
        }
        let destinations = input.track_uids_for_label(&request.target);
        if destinations.len() > 1 {
            return Err(EditError::AmbiguousLabel);
        }
        if destinations.is_empty() && input.label(&request.target).is_none() {
            return Err(EditError::MissingDeclaration);
        }
        verify_edit_tracks(std::iter::once(source.as_ref())
            .chain(destinations.first().and_then(|uid| input.track(uid)).map(Arc::as_ref)))?;
        let (moved, retained) = select_samples(
            &source,
            input,
            request.current_frame,
            &request.scope,
            request.backward,
            request.forward,
        )?;
        if moved.is_empty() {
            return Ok(LabelOutcome {
                patch: None,
                increment: IncrementResult::NotApplied,
                skipped: vec![],
                already_assigned: false,
            });
        }
        let increment = if request.increment {
            match next_label_in_order(&request.visible_labels, request.target)? {
                Some(next) => {
                    if input.label(&next).is_none() && input.track_uids_for_label(&next).is_empty()
                    {
                        return Err(EditError::MissingDeclaration);
                    }
                    IncrementResult::Next(next)
                }
                None => IncrementResult::NoNextLabel,
            }
        } else {
            IncrementResult::Disabled
        };
        let affected = AffectedFrames {
            first: moved[0].frame(),
            last: moved[moved.len() - 1].frame(),
        };
        let mut changes = vec![source_change(input, source.clone(), retained)];
        let mut displaced_count = 0;
        let mut collision_here = false;
        let (destination_uid, destination_name) = if let Some(uid) = destinations.first() {
            let destination = input
                .track(uid)
                .ok_or(EditError::UnsupportedLayout)?
                .clone();
            let mut after = (*destination).clone();
            let (samples, displaced) = merge_assignment_samples(&destination.samples, &moved);
            after.samples = samples.into();
            displaced_count = displaced.len();
            collision_here = displaced.binary_search_by_key(&request.current_frame, |s| s.frame()).is_ok();
            if !displaced.is_empty() {
                changes.push(self.release_overlap(input, &source, &destination, displaced)?);
            }
            changes.push(TrackChange {
                uid: *uid,
                before: Some(destination.clone()),
                after: Some(Arc::new(after)),
            });
            (*uid, destination.name.clone())
        } else {
            let proof = self.proof(input, 1)?;
            let (donor, name) = if additional {
                // Staging already proved the exact parent, fresh slot and local name.
                let label = input.label(&request.target).ok_or(EditError::MissingDeclaration)?;
                let donor = if marker_properties(&source, true) { source.as_ref() } else { group_donor(input)? };
                (donor, label.name.clone())
            } else {
                missing_label_donor(input, &proof, request.target)?
            };
            let uid = new_uid(&proof, input, &HashSet::new());
            let created = new_track(
                donor,
                uid,
                name.clone(),
                Some(request.target),
                moved.clone(),
            )?;
            strict_track(&created)?;
            changes.push(TrackChange {
                uid,
                before: None,
                after: Some(Arc::new(created)),
            });
            (uid, name)
        };
        let mut selection_after = request.selection.clone();
        if additional {
            selection_after.selected = [destination_uid].into();
            selection_after.order = vec![destination_uid];
            selection_after.primary = Some(destination_uid);
        } else if collision_here && source.label.is_some() {
            // The scene counts present picks, but keeps the clicked name through its gap.
            selection_after.selected = [request.source].into();
            selection_after.order = vec![request.source];
            selection_after.primary = Some(request.source);
        } else {
            replace_selection(&mut selection_after, request.source, destination_uid);
        }
        selection_after.armed_label = Some(match increment {
            IncrementResult::Next(key) => key,
            _ => request.target,
        });
        let mut message = format!(
            "Label · {destination_name} · {}–{} · {} frames relabeled · {displaced_count} to Unlabeled",
            affected.first,
            affected.last,
            moved.len()
        );
        if increment == IncrementResult::NoNextLabel {
            message.push_str(" · No next label");
        }
        let result = EditResult {
            tracks: 1,
            samples: moved.len(),
            message,
            ..EditResult::default()
        };
        let patch = EditPatch::prepare(
            input,
            changes,
            request.selection.clone(),
            selection_after,
            affected,
            result,
        )?.with_transfers(|changes| {
            let mut moves: Vec<_> = moved.iter().map(|s| (source.uid, destination_uid, s.frame())).collect();
            if displaced_count > 0 {
                let free = changes[1].after.as_ref().expect("released overlap");
                moves.extend(free.samples.iter().map(|s| (destination_uid, free.uid, s.frame())));
            }
            moves
        });
        Ok(LabelOutcome {
            patch: Some(patch),
            increment,
            skipped: vec![],
            already_assigned: false,
        })
    }
    pub fn unlabel_with_outcome(
        &self,
        input: &DocumentSnapshot,
        request: &UnlabelRequest,
    ) -> Result<LabelOutcome, EditError> {
        validate_scope(
            input,
            request.current_frame,
            &request.scope,
            request.backward,
            request.forward,
        )?;
        let mut seen = HashSet::new();
        let mut skipped = Vec::new();
        let mut work = Vec::new();
        for &uid in &request.tracks {
            if !seen.insert(uid) {
                continue;
            }
            let Some(track) = input.track(&uid).cloned() else {
                skipped.push(SkippedTrack {
                    uid,
                    reason: SkipReason::MissingTrack,
                });
                continue;
            };
            if track.label.is_none() {
                skipped.push(SkippedTrack {
                    uid,
                    reason: SkipReason::NotLabeled,
                });
                continue;
            }
            let (moved, retained) = select_samples(
                &track,
                input,
                request.current_frame,
                &request.scope,
                request.backward,
                request.forward,
            )?;
            if moved.is_empty() {
                skipped.push(SkippedTrack {
                    uid,
                    reason: SkipReason::NoSamplesInScope,
                });
                continue;
            }
            work.push((track, moved, retained));
        }
        if work.is_empty() {
            return Ok(LabelOutcome {
                patch: None,
                increment: IncrementResult::NotApplied,
                skipped,
                already_assigned: false,
            });
        }
        verify_edit_tracks(work.iter().map(|(track, _, _)| track.as_ref()))?;
        let proof = self.proof(input, work.len())?;
        let donor = free_template(input, None)?;
        let mut used_names: HashSet<String> = input.tracks().map(|t| t.name.clone()).collect();
        let mut pending = HashSet::new();
        let mut changes = Vec::with_capacity(work.len() * 2);
        let mut first = u32::MAX;
        let mut last = 0;
        let mut samples = 0;
        for (source, moved, retained) in work {
            first = first.min(moved[0].frame());
            last = last.max(moved[moved.len() - 1].frame());
            samples += moved.len();
            let name = released_name(&source.name, &used_names);
            used_names.insert(name.clone());
            let uid = new_uid(&proof, input, &pending);
            pending.insert(uid);
            let created = new_track(donor, uid, name, None, moved)?;
            strict_track(&created)?;
            let mut after = (*source).clone();
            after.samples = retained.into();
            changes.push(TrackChange {
                uid: source.uid,
                before: Some(source.clone()),
                after: Some(Arc::new(after)),
            });
            changes.push(TrackChange {
                uid,
                before: None,
                after: Some(Arc::new(created)),
            });
        }
        // Each released marker is a changed row and a new free row.
        let released = match changes.first().and_then(|c| c.before.as_ref()) {
            Some(track) if pending.len() == 1 => track.name.clone(),
            _ => format!("{} tracks", pending.len()),
        };
        let message = format!(
            "Unlabel · {released} · {samples} samples · {} skipped{}",
            skipped.len(),
            skipped_tracks_text(input, &skipped).0
        );
        let result = EditResult {
            tracks: pending.len(),
            samples,
            skipped: skipped.len(),
            message,
            ..EditResult::default()
        };
        let patch = EditPatch::prepare(
            input,
            changes,
            request.selection.clone(),
            request.selection.clone(),
            AffectedFrames { first, last },
            result,
        )?.with_transfers(|changes| {
            let mut moves = Vec::new();
            for pair in changes.chunks_exact(2) {
                let free = pair[1].after.as_ref().expect("released track");
                moves.extend(free.samples.iter().map(|s| (pair[0].uid, free.uid, s.frame())));
            }
            moves
        });
        Ok(LabelOutcome {
            patch: Some(patch),
            increment: IncrementResult::NotApplied,
            skipped,
            already_assigned: false,
        })
    }

    /// `label_with_outcome` without the skip reasons and the increment result.
    pub fn label(
        &self,
        input: &DocumentSnapshot,
        request: &LabelRequest,
    ) -> Result<Option<EditPatch>, EditError> {
        Ok(self.label_with_outcome(input, request)?.patch)
    }
    /// `unlabel_with_outcome` without the skip reasons.
    pub fn unlabel(
        &self,
        input: &DocumentSnapshot,
        request: &UnlabelRequest,
    ) -> Result<Option<EditPatch>, EditError> {
        Ok(self.unlabel_with_outcome(input, request)?.patch)
    }
}

#[cfg(test)]
mod assignment_tests;

#[cfg(test)]
mod tests;
#[cfg(all(test, feature = "private-tests"))]
mod private_tests;
