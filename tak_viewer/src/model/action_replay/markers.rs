//! Content-addressed sparse samples shared by edits and history replay.
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use tak_core::edit::{DocumentId, EditPatch, RawSample, RawTrack};
use tak_core::tak::{MarkerKind, Take, Trajectory, Uid};
const LIMIT: usize = 8 * 1024 * 1024;
const BLOCK: usize = 60 * 1024;
type Blocks = BTreeMap<String, Vec<String>>;

#[derive(Default)]
pub(crate) struct Archive {
    docs: HashMap<DocumentId, usize>,
    stored: HashMap<usize, HashSet<String>>,
    used: usize,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Track {
    pub uid: Uid,
    pub name: String,
    label: Option<(Uid, i32)>,
    pub key: String,
}
fn key(name: &str, samples: impl ExactSizeIterator<Item = RawSample>) -> String {
    super::marker_digest([Some((name, samples.map(|s| (s.frame(), s.xyz()))))])
}
impl Track {
    pub(crate) fn new(t: &RawTrack) -> Self {
        Self {
            uid: t.uid,
            name: t.name.clone(),
            label: t.label.map(|k| (k.parent, k.slot)),
            key: key(&t.name, t.samples.iter().copied()),
        }
    }
    pub(crate) fn present(t: &Trajectory) -> Self {
        Self {
            name: t.name.clone(), uid: t.uid,
            label: t.parent_uid.filter(|p| *p != [0;16]).zip(t.slot),
            key: super::marker_digest([Some((&*t.name, t.frames.iter().copied().zip(t.xyz.iter().copied())))]),
        }
    }
    pub(crate) fn fingerprint(order: &[Self]) -> String {
        use sha2::{Digest, Sha256};
        format!("{:x}", Sha256::digest(serde_json::to_vec(order).unwrap()))
    }
    pub fn resolve(&self, take: &Take, blocks: &HashMap<&str, &[String]>) -> Option<Trajectory> {
        if let Some(t) = take.trajectories.iter().find(|t| t.uid == self.uid) {
            let label = t.parent_uid.filter(|p| *p != [0; 16]).zip(t.slot);
            if label == self.label
                && t.name == self.name
                && self.key
                    == super::marker_digest([Some((
                        t.name.as_str(),
                        t.frames.iter().copied().zip(t.xyz.iter().copied()),
                    ))])
            {
                return Some(t.clone());
            }
        }
        let bytes = unpack(blocks.get(self.key.as_str())?)?;
        let samples = bytes.chunks_exact(16).map(|c| RawSample(c.try_into().unwrap()));
        if self.key != key(&self.name, samples.clone()) {
            return None;
        }
        let (frames, xyz): (Vec<_>, Vec<_>) = samples.map(|s| (s.frame(), s.xyz())).unzip();
        if frames.windows(2).any(|w| w[0] >= w[1])
            || frames
                .iter()
                .any(|&f| !(take.start_frame..=take.end_frame).contains(&(f as i64)))
        {
            return None;
        }
        let (parent, slot) = self.label.unwrap_or_default();
        let asset = take.assets.iter().any(|a| a.uid == parent);
        let kind = if self.label.is_none() {
            MarkerKind::Unlabeled
        } else if !asset {
            MarkerKind::OtherParent
        } else if slot > 0 {
            MarkerKind::Template
        } else {
            MarkerKind::SkeletonExtra
        };
        Some(Trajectory {
            uid: self.uid,
            name: self.name.clone(),
            parent_uid: Some(parent),
            slot: Some(slot),
            slot_raw: Some(slot as u32),
            kind,
            asset_uid: asset.then_some(parent),
            frames: frames.into(),
            xyz: xyz.into(),
            raw16_sha256: String::new(),
            lenient_membership: false,
        })
    }
}

// Separate the byte planes of wrapping differences. Preserve signed zero.
pub(crate) fn pack(samples: &[RawSample]) -> Option<Vec<String>> {
    let mut bytes = vec![0; samples.len() * 16];
    let mut prev = [0u32; 4];
    for (i, s) in samples.iter().enumerate() {
        for (j, word) in s.0.chunks_exact(4).enumerate() {
            let x = u32::from_le_bytes(word.try_into().unwrap());
            for (k, b) in x.wrapping_sub(prev[j]).to_le_bytes().into_iter().enumerate() {
                bytes[(4 * j + k) * samples.len() + i] = b;
            }
            prev[j] = x;
        }
    }
    let packed = zstd::bulk::compress(&bytes, 1).ok()?;
    Some(packed.chunks(BLOCK / 4 * 3).map(|b| STANDARD.encode(b)).collect())
}
fn unpack(parts: &[String]) -> Option<Vec<u8>> {
    if parts.iter().any(|s| s.len() > BLOCK) || parts.iter().map(String::len).sum::<usize>() > LIMIT {
        return None;
    }
    let packed = STANDARD.decode(parts.concat()).ok()?;
    let size = usize::try_from(zstd::zstd_safe::get_frame_content_size(&packed).ok()??).ok()?;
    if size % 16 != 0 || size > 128 * 1024 * 1024 {
        return None;
    }
    let bytes = zstd::bulk::decompress(&packed, size).ok()?;
    if bytes.len() != size {
        return None;
    }
    let mut out = Vec::with_capacity(size);
    let mut prev = [0u32; 4];
    for i in 0..size / 16 {
        for (j, x) in prev.iter_mut().enumerate() {
            let d = std::array::from_fn(|k| bytes[(4 * j + k) * (size / 16) + i]);
            *x = x.wrapping_add(u32::from_le_bytes(d));
            out.extend(x.to_le_bytes());
        }
    }
    Some(out)
}

pub(crate) type Labels = Vec<(Uid, i32, String)>;

pub(crate) fn labels(snapshot: &tak_core::edit::DocumentSnapshot) -> Labels {
    let mut labels: Labels = snapshot.labels().map(|l| (l.key.parent,l.key.slot,l.name.clone())).collect();
    labels.sort_unstable();
    labels
}

pub(crate) fn result_digest(tracks: &[Option<Track>], labels: &Labels) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(serde_json::to_vec(&(tracks,labels)).unwrap()))
}

#[test]
fn z4_result_identity() {
    let hash = |p,s| result_digest(&[Some(Track { uid:[1;16], name:"A".into(),
        key:"samples".into(), label:Some(([p;16],s)) })], &vec![]);
    assert_ne!(hash(1,2),hash(2,2));
    assert_ne!(hash(1,2),hash(1,3));
    let empty = |name: &str| result_digest(&[], &vec![([1;16],1,name.to_owned())]);
    assert_ne!(empty("A"),empty("B"));
}

// Keep name order and exact RGB bits even when the recording is opened
// against a file saved before or after a definition change.
#[derive(Deserialize, Serialize)]
pub(crate) struct GroupRow(
    pub Uid, pub Vec<(String, u32)>, pub Vec<(u32, [u32; 3])>,
    // Earlier recordings could only edit existing groups. Read their name from the take.
    #[serde(default)] pub Option<String>,
);
pub(crate) type GroupRows = Vec<GroupRow>;

fn groups(snapshot: &tak_core::edit::DocumentSnapshot) -> Option<GroupRows> {
    Some(snapshot.definition_groups().ok()?.into_iter().map(|g| GroupRow(
        g.uid, g.labels, g.member_rgb.into_iter().map(|(slot, rgb)| (slot, rgb.map(f32::to_bits))).collect(),
        Some(g.name),
    )).collect())
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Entry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_groups: Option<GroupRows>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Option<GroupRows>,
    #[serde(default)]
    pub labels: Labels,
    pub doc: usize,
    pub start: Option<Vec<Track>>,
    pub delta: Vec<(Option<Track>, Option<Track>, Option<usize>)>,
    pub images: Blocks,
    pub omitted: Vec<String>,
}

impl Archive {
    pub(crate) fn record(&mut self, patch: &EditPatch, undo: bool) -> Value {
        let mut from = patch.before_snapshot();
        let mut to = patch.after_snapshot();
        if undo {
            std::mem::swap(&mut from, &mut to);
        }
        let next = self.docs.len();
        let first = !self.docs.contains_key(&patch.document_id());
        let doc = *self.docs.entry(patch.document_id()).or_insert(next);
        let mut candidates = BTreeMap::new();
        let start = first.then(|| {
            let original: HashMap<_, _> = from
                .input()
                .into_iter()
                .flat_map(|i| &i.tracks)
                .map(|t| (t.uid, t))
                .collect();
            from.track_order()
                .iter()
                .filter_map(|id| from.track(id))
                .map(|t| {
                    let track = Track::new(t);
                    if original
                        .get(&t.uid)
                        .is_none_or(|o| o.name != t.name || o.samples != t.samples || o.label != t.label)
                    {
                        candidates.insert(track.key.clone(), t.clone());
                    }
                    track
                })
                .collect::<Vec<_>>()
        });
        let positions: HashMap<_, _> = to.track_order().iter().enumerate().map(|(i, id)| (*id, i)).collect();
        let delta: Vec<_> = patch
            .changes
            .iter()
            .map(|c| {
                let mut describe = |t: &std::sync::Arc<RawTrack>| {
                    let track = Track::new(t);
                    candidates.insert(track.key.clone(), t.clone());
                    track
                };
                (
                    from.track(&c.uid).map(&mut describe),
                    to.track(&c.uid).map(&mut describe),
                    positions.get(&c.uid).copied(),
                )
            })
            .collect();
        let stored = self.stored.entry(doc).or_default();
        candidates.retain(|key, _| !stored.contains(key));
        let mut images = Blocks::new();
        let mut omitted = Vec::new();
        let mut cost = 0;
        for (key, t) in &candidates {
            let parts = pack(&t.samples);
            cost += parts.as_ref().map_or(LIMIT + 1, |p| {
                p.iter().map(String::len).sum::<usize>() + p.len() * 3 + key.len() + 6
            });
            if self.used + cost > LIMIT {
                omitted = candidates.values().map(|t| t.name.clone()).collect();
                omitted.sort();
                omitted.dedup();
                images.clear();
                break;
            }
            images.insert(key.clone(), parts.unwrap());
        }
        if omitted.is_empty() {
            self.used += cost;
            stored.extend(images.keys().cloned());
        }
        let after = labels(&to);
        let mut row = json!({"doc":doc,"start":start,"delta":delta,"images":images,"omitted":omitted,"labels":after});
        if first { row["start_groups"] = json!(groups(&from)); }
        if labels(&from) != after { row["groups"] = json!(groups(&to)); }
        row
    }
}

/// Call after the storage writer has removed private fields. Preserve the
/// logical sequence number and timestamp. Fragments are transport only.
#[allow(dead_code)]
pub(crate) fn split_row(row: Value) -> Vec<Value> {
    use sha2::{Digest, Sha256};
    let raw = row.to_string();
    if raw.len() <= BLOCK {
        return vec![row];
    }
    let hash = format!("{:x}", Sha256::digest(raw.as_bytes()));
    let mut pieces = Vec::new();
    let mut tail = raw.as_str();
    while !tail.is_empty() {
        let mut end = tail.len().min(BLOCK - 512);
        loop {
            while !tail.is_char_boundary(end) { end -= 1; }
            let bytes = serde_json::to_string(&tail[..end]).unwrap().len();
            if bytes < BLOCK - 256 { break; }
            end = end * (BLOCK - 512) / bytes;
        }
        pieces.push(&tail[..end]);
        tail = &tail[end..];
    }
    let count = pieces.len();
    pieces.into_iter().enumerate().map(|(index, data)| json!({
        "kind":"marker_part", "seq":row["seq"], "elapsed_ms":row["elapsed_ms"],
        "index":index, "count":count, "hash":hash, "data":data,
    })).collect()
}

#[derive(Default)]
pub(crate) struct Join {
    pending: Option<(u64, u64, usize, usize, String, String)>,
    lost: usize,
    rejecting: bool,
}

impl Join {
    pub fn push(&mut self, row: Value) -> Option<Value> {
        let part = row["kind"] == "marker_part";
        // A repeated index zero within the same sequence corrupts one edit.
        // A fresh sequence can start immediately after an unfinished group.
        let new_group = row["index"] == 0 && self.pending.as_ref().is_none_or(|p| row["seq"] != p.0);
        if !part || new_group {
            self.lost += usize::from(self.pending.take().is_some());
            self.rejecting = false;
        }
        if !part { return Some(row); }
        if self.rejecting { return None; }
        match self.append(&row) {
            Ok(value) => value,
            Err(()) => {
                self.lost += 1;
                self.rejecting = true;
                self.pending = None;
                None
            }
        }
    }

    pub fn missing(&self) -> usize { self.lost + usize::from(self.pending.is_some()) }

    #[cfg(test)]
    pub fn incomplete(&self) -> bool { self.missing() != 0 }

    fn append(&mut self, row: &Value) -> Result<Option<Value>, ()> {
        use sha2::{Digest, Sha256};
        let seq = row["seq"].as_u64().ok_or(())?;
        let ms = row["elapsed_ms"].as_u64().ok_or(())?;
        let n = usize::try_from(row["count"].as_u64().ok_or(())?).map_err(|_| ())?;
        let i = usize::try_from(row["index"].as_u64().ok_or(())?).map_err(|_| ())?;
        let hash = row["hash"].as_str().ok_or(())?;
        if hash.len() != 64 || n > 2 * LIMIT { return Err(()); }
        if i == 0 && self.pending.is_none() {
            self.pending = Some((seq, ms, n, 0, hash.to_owned(), String::new()));
        }
        let (id, time, count, next, expected, raw) = self.pending.as_mut().ok_or(())?;
        if seq != *id || ms != *time || n != *count || i != *next || i >= n || hash != expected.as_str() {
            return Err(());
        }
        let piece = row["data"].as_str().ok_or(())?;
        if piece.len() > BLOCK || raw.len() + piece.len() > 2 * LIMIT { return Err(()); }
        raw.push_str(piece);
        *next += 1;
        if *next < n { return Ok(None); }
        if format!("{:x}", Sha256::digest(raw.as_bytes())) != hash { return Err(()); }
        let full: Value = serde_json::from_str(raw).map_err(|_| ())?;
        if full["kind"] == "marker_part" || full["seq"] != seq || full["elapsed_ms"] != row["elapsed_ms"] { return Err(()); }
        self.pending = None;
        Ok(Some(full))
    }
}

#[test]
fn z2_fragments() {
    let row = json!({"seq":42,"elapsed_ms":15,"kind":"undo","details":"마커\"\\abc".repeat(50000)});
    let parts = split_row(row.clone());
    assert!(parts.len() > 2);
    assert!(parts.iter().all(|v| v.to_string().len() <= BLOCK));
    let mut join = Join::default();
    assert_eq!(parts.iter().cloned().filter_map(|v| join.push(v)).collect::<Vec<_>>(), [row]);
    assert!(!join.incomplete());
    for skip in 0..parts.len() {
        let mut broken = Join::default();
        for (i,p) in parts.iter().enumerate() {
            if i != skip { assert!(broken.push(p.clone()).is_none()); }
        }
        assert!(broken.incomplete());
    }
}

#[cfg(test)]
#[test]
fn z2_size_and_budget() {
    use std::sync::Arc;
    use std::time::Instant;
    use tak_core::edit::*;
    let mut packed = 0;
    let mut encoded = 0;
    let tracks = (1..=60)
        .map(|j| {
            let samples = (0..20_000)
                .map(|f| {
                    let t = f as f32 * 0.013 + j as f32;
                    RawSample::new(f, [t.sin(), (t * 1.7).cos(), (t * 0.73).sin()])
                })
                .collect::<Vec<_>>();
            let parts = pack(&samples).unwrap();
            assert!(parts.iter().all(|s| s.len() <= BLOCK));
            encoded += parts.iter().map(String::len).sum::<usize>();
            packed += STANDARD.decode(parts.concat()).unwrap().len();
            assert!(unpack(&parts)
                .unwrap()
                .chunks_exact(16)
                .eq(samples.iter().map(|s| s.0.as_slice())));
            RawTrack {
                uid: [j; 16],
                name: format!("M{j}"),
                label: None,
                samples: samples.into(),
                records: RecordBytes {
                    node: Arc::from([]),
                    translation_header: Arc::from([]),
                    serialization_verified: true,
                },
            }
        })
        .collect();
    let mut d = EditDocument::unloaded("synthetic.takm".into());
    d.install_input(
        d.revision(),
        DocumentInput {
            streams: Arc::from([]),
            nodes_prefix: Arc::from([]),
            channels_prefix: Arc::from([]),
            tracks,
            labels: Vec::new(),
            first_frame: 0,
            last_frame: 19999,
        },
    )
    .unwrap();
    let s = d.snapshot();
    let patch = |n| {
        Arc::new(
            EditPatch::prepare(
                &s,
                s.tracks()
                    .take(n)
                    .map(|before| {
                        let mut after = (**before).clone();
                        after.samples = before
                            .samples
                            .iter()
                            .map(|sample| RawSample::new(sample.frame(), sample.xyz().map(|x| x * 0.98)))
                            .collect::<Vec<_>>()
                            .into();
                        TrackChange {
                            uid: before.uid,
                            before: Some(before.clone()),
                            after: Some(Arc::new(after)),
                        }
                    })
                    .collect(),
                EditSelection::default(),
                EditSelection::default(),
                AffectedFrames { first: 0, last: 19999 },
                EditResult::default(),
            )
            .unwrap(),
        )
    };
    let large = patch(60);
    let start = Instant::now();
    for _ in 0..100000 {
        std::hint::black_box(large.clone());
    }
    let ns = start.elapsed().as_nanos() / 100000;
    let mut log = Archive::default();
    let start = Instant::now();
    let big = log.record(&large, false);
    println!(
        "Z2 raw={} packed={packed} base64={encoded} arc_ns={ns} worker_ms={} omitted={} row={}",
        60 * 20000 * 16,
        start.elapsed().as_millis(),
        big["omitted"].as_array().unwrap().len(),
        big.to_string().len()
    );
    assert!(!big["omitted"].as_array().unwrap().is_empty());
    assert_eq!(log.used, 0);
    let small = patch(1);
    let start = Instant::now();
    let one = log.record(&small, false);
    println!(
        "Z2 small bytes={} worker_us={}",
        one.to_string().len(),
        start.elapsed().as_micros()
    );
    assert!(log.used > 0 && log.used <= LIMIT);
    assert!(log.record(&small, true)["images"].as_object().unwrap().is_empty());
}
