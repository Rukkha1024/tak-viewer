//! Map editable trajectories to the immutable Pattern Based packet and publish one patch.
use super::pattern::{self, composition, Gap, Kind, Observed, Packet};
use super::{
    changed_text, packed, AffectedFrames, DocumentSnapshot, EditError, EditPatch, EditResult, FillOutcome,
    FillRequest, FillSkip, RawSample, TrackChange,
};
use std::sync::{Arc, Mutex};

fn observed(sample: &RawSample) -> bool {
    pattern::finite(sample.xyz().map(f64::from))
}

fn long_names<'a>(input: &'a DocumentSnapshot, packet: &Packet) -> Option<Vec<Option<&'a str>>> {
    let source = input.pattern_source()?;
    if source.conventional_39.is_empty() { return None; }
    let mut parent = None;
    let mut names = Vec::with_capacity(packet.kinds.len());
    for (uid, kind) in input.track_order().iter().zip(&packet.kinds) {
        if *kind != Kind::Set {
            names.push(None);
            continue;
        }
        let track = input.track(uid).expect("track order points to a track");
        let uid = track.label.expect("set track has structural membership").parent;
        if parent.is_some_and(|parent| parent != uid) || !source.conventional_39.contains(&uid) {
            return None;
        }
        parent = Some(uid);
        names.push(Some(track.name.as_str()));
    }
    Some(names)
}

struct CompositionInput {
    declaration: Option<String>,
    uids: Vec<String>,
    names: Vec<String>,
    set_names: Vec<Option<String>>,
    segments: Vec<Option<String>>,
    links: Vec<[String; 2]>,
}

impl CompositionInput {
    fn new(input: &DocumentSnapshot, packet: &Packet) -> Self {
        let source = input.pattern_source().expect("packet has Pattern Based metadata");
        let declaration = match source.assets.as_slice() {
            [asset] => asset.declaration.clone(),
            [] if !source.conventional_39.is_empty() => Some(pattern::long::DECLARATION.into()),
            _ => None,
        };
        let uids = input.track_order().iter().map(crate::tak::uid_hex).collect();
        let mut out = Self {
            declaration, uids, names: Vec::new(), set_names: Vec::new(), segments: Vec::new(), links: Vec::new(),
        };
        let joint = |id, number| format!("{}:{number}", crate::tak::uid_hex(id));
        for asset in &source.assets {
            out.links.extend(asset.links.iter().map(|&(a, b)| [joint(&asset.uid, a), joint(&asset.uid, b)]));
        }
        for (uid, kind) in input.track_order().iter().zip(&packet.kinds) {
            let track = input.track(uid).expect("track order points to a track");
            let name = track.name.rsplit(':').next().unwrap_or("").trim();
            out.names.push(if *kind == Kind::Unlabeled { String::new() } else { name.to_owned() });
            out.set_names.push((*kind == Kind::Set).then(|| name.to_owned()));
            let segment = if *kind == Kind::Set {
                track.label.and_then(|label| {
                    let asset = source.assets.iter().find(|a| a.uid == label.parent)?;
                    let (_, id) = asset.marker_joints.iter().find(|m| m.0 == label.slot)?;
                    Some(joint(&asset.uid, *id))
                })
            } else { None };
            out.segments.push(segment);
        }
        out
    }

    fn metadata(&self, range: std::ops::Range<usize>) -> composition::Metadata<'_> {
        composition::Metadata {
            uids: &self.uids, names: &self.names, segments: &self.segments, links: &self.links,
            declaration: self.declaration.as_deref(), set_names: &self.set_names, range,
        }
    }
}

/// A whole-take cache tied to the exact immutable observation snapshot.
pub struct PreparedPattern {
    source: DocumentSnapshot,
    packet: Packet,
    observed: Observed,
    long: Option<Box<pattern::long::PreparedLong>>,
    composition_input: CompositionInput,
    composition_cache: composition::PreparedComposition,
    uid_order: Option<Vec<usize>>,
    additions: Mutex<Vec<Vec<RawSample>>>,
    workspace_bytes: usize,
}

impl PreparedPattern {
    /// Bound dense whole-take grids and visibility runs independently
    /// from the smaller set calibration and pair tables.
    pub fn fits(frames: usize, tracks: usize) -> bool {
        const MAX_CELLS: usize = 2_500_000;
        (1..=128).contains(&tracks) && frames <= MAX_CELLS / tracks
    }

    pub fn new(input: &DocumentSnapshot) -> Result<Option<Self>, EditError> {
        Self::build(input, None)
    }

    /// Reprepare on the worker, retaining tables whose coordinate inputs are unchanged.
    pub fn refresh(self, input: &DocumentSnapshot) -> Result<Option<Self>, EditError> {
        if self.matches(input) { return Ok(Some(self)); }
        Self::build(input, Some(self))
    }

    fn build(input: &DocumentSnapshot, previous: Option<Self>) -> Result<Option<Self>, EditError> {
        let (frames, _) = observations(input)?;
        if !Self::fits(frames, input.track_order().len()) {
            return Ok(None);
        }
        let packet = packet(input, frames)?;
        let previous = previous.filter(|old| {
            old.source.shares_pattern_input(input)
                && old.source.track_order() == input.track_order()
                && input.track_order().iter().all(|uid| {
                    let (a, b) = (old.source.track(uid).unwrap(), input.track(uid).unwrap());
                    a.label == b.label && a.name == b.name
                })
        });
        let mut prior_long = None;
        let mut prior_pairs = None;
        let mut unchanged = Vec::new();
        let mut observed = if let Some(old) = previous {
            unchanged = input.track_order().iter().map(|uid| {
                Arc::ptr_eq(&old.source.track(uid).unwrap().samples, &input.track(uid).unwrap().samples)
            }).collect();
            prior_long = old.long;
            prior_pairs = Some(old.composition_cache);
            Observed::refresh(&packet, old.observed, &unchanged)
        } else {
            Observed::prepare(&packet)
        };
        let uid_order = pattern::uid_order(input.track_order());
        if let Some(columns) = uid_order.as_deref().and_then(|order| pattern::ordered_set_columns(&packet, order)) {
            observed.prepare_ordered_set(&packet, columns);
        }
        observed.prepare_extended_targets(&packet, uid_order.as_deref());
        let long = long_names(input, &packet).and_then(|names| {
            observed.prepare_long(&packet, Some(pattern::long::DECLARATION), &names,
                prior_long.as_deref().map(|prior| (prior, unchanged.as_slice())))
                .map(Box::new)
        });
        let composition_input = CompositionInput::new(input, &packet);
        let composition_cache = composition::PreparedComposition::new(&packet, &composition_input.metadata(0..frames), &observed,
            prior_pairs.as_ref().map(|old| (old, unchanged.as_slice())));
        let mut workspace_bytes = observed.prepare_query_workspace(&packet);
        let additions: Vec<_> = (0..packet.kinds.len()).map(|track| {
            let slots = (frames - observed.observed_count(track)).min(3000);
            let mut buffer = vec![RawSample::new(u32::MAX, [f32::NAN; 3]); slots];
            workspace_bytes += buffer.capacity() * std::mem::size_of::<RawSample>();
            buffer.clear();
            buffer
        }).collect();
        crate::par::prepare_workers();
        Ok(Some(Self {
            source: input.clone(), packet, observed, long, composition_input, composition_cache, uid_order,
            additions: Mutex::new(additions), workspace_bytes,
        }))
    }

    pub fn matches(&self, input: &DocumentSnapshot) -> bool {
        self.source.same_observations(input)
    }

    /// Size of the bilateral cache, excluding observations shared with the incumbent.
    pub fn long_cache_bytes(&self) -> usize {
        std::mem::size_of_val(&self.long) + self.long.as_deref().map_or(0, pattern::long::PreparedLong::retained_bytes)
    }

    pub fn workspace_bytes(&self) -> usize { self.workspace_bytes }

    pub fn composition_cache_bytes(&self) -> usize { self.composition_cache.bytes() }
}

#[cfg(test)]
mod tests {
    use super::PreparedPattern;

    #[test]
    fn preparation_admits_long_gate_take_under_the_cell_budget() {
        assert!(PreparedPattern::fits(35_322, 65));
        assert!(PreparedPattern::fits(38_461, 65));
        assert!(!PreparedPattern::fits(38_462, 65));
        assert!(!PreparedPattern::fits(1, 129));
    }
}

fn observations(input: &DocumentSnapshot) -> Result<(usize, u64), EditError> {
    let doc = input.input().ok_or(EditError::NotLoaded)?;
    let first = u64::from(doc.first_frame);
    let end = u64::from(doc.last_frame) + 1;
    Ok((usize::try_from(end - first).map_err(|_| EditError::InvalidRange)?, first))
}

fn packet(input: &DocumentSnapshot, frames: usize) -> Result<Packet, EditError> {
    let source = input.pattern_source()
        .filter(|source| source.fps.is_finite() && source.fps > 0.0)
        .ok_or_else(|| EditError::Other("Pattern Based requires a valid frame rate".into()))?;
    let first_frame = u64::from(input.input().ok_or(EditError::NotLoaded)?.first_frame);
    let tracks = input.track_order();
    let cells = frames.checked_mul(tracks.len()).ok_or(EditError::InvalidRange)?;
    let mut points = Vec::new();
    points.try_reserve_exact(cells)
        .map_err(|_| EditError::Other("Pattern Based could not allocate observations".into()))?;
    points.resize(cells, [f64::NAN; 3]);
    let kinds = tracks.iter().enumerate().map(|(i, uid)| {
        let track = input.track(uid).expect("track order points to a track");
        for sample in track.samples.iter().filter(|sample| observed(sample)) {
            let row = (u64::from(sample.frame()) - first_frame) as usize;
            points[row * tracks.len() + i] = sample.xyz().map(f64::from);
        }
        match track.label {
            Some(label) if label.slot > 0 && source.skeletons.contains(&label.parent) => Kind::Set,
            Some(_) => Kind::Additional,
            None => Kind::Unlabeled,
        }
    }).collect();
    Ok(Packet {
        points: Arc::new(points), frames, kinds, fps: source.fps, gaps: Vec::new(), selected: Vec::new(),
    })
}

pub(super) fn fill(
    input: &DocumentSnapshot,
    request: &FillRequest,
    prepared: Option<&PreparedPattern>,
    mut profile: Option<&mut pattern::Profile>,
    mut patch_event: impl FnMut(bool),
) -> Result<FillOutcome, EditError> {
    input
        .pattern_source()
        .filter(|source| source.fps.is_finite() && source.fps > 0.0)
        .ok_or_else(|| EditError::Other("Pattern Based requires a valid frame rate".into()))?;
    let (lo, hi) = request.range;
    let (frames, first_frame) = observations(input)?;
    let end_frame = first_frame + frames as u64;
    let tracks = input.track_order();
    let prepared = prepared.filter(|ready| ready.matches(input));
    let mut targets = Vec::new();
    let mut gaps = Vec::new();
    let mut skipped = Vec::new();
    for (index, uid) in tracks.iter().enumerate() {
        if !request.targets.contains(uid) {
            continue;
        }
        let track = input.track(uid).expect("track order points to a track");
        targets.push(index);
        let mut record_gap = |first: u64, stop: u64| {
            if first < stop && first <= u64::from(hi) && stop > u64::from(lo) {
                let reason = if stop - first > u64::from(request.max_gap) {
                    Some("gap exceeds Max. Gap Size")
                } else if !track.records.serialization_verified {
                    Some("marker layout is not verified for editing")
                } else {
                    None
                };
                if let Some(reason) = reason {
                    skipped.push(FillSkip {
                        uid: *uid,
                        first: (first as u32).max(lo),
                        last: ((stop - 1) as u32).min(hi),
                        reason: reason.into(),
                    });
                } else {
                    gaps.push(Gap {
                        track: index,
                        first: (first - first_frame) as usize,
                        stop: (stop - first_frame) as usize,
                    });
                }
            }
        };
        if let Some(ready) = prepared {
            let mut first = first_frame;
            for run in ready.observed.visible_runs(index) {
                record_gap(first, first_frame + run.start as u64);
                first = first_frame + run.end as u64;
                if first > u64::from(hi) {
                    break;
                }
            }
            record_gap(first, end_frame);
        } else {
            let start = track.samples.partition_point(|sample| sample.frame() < lo);
            let end = track.samples.partition_point(|sample| sample.frame() <= hi);
            let mut first = track.samples[..start].iter().rfind(|sample| observed(sample))
                .map_or(first_frame, |sample| u64::from(sample.frame()) + 1);
            let after = track.samples[end..].iter().find(|sample| observed(sample))
                .map_or(end_frame, |sample| u64::from(sample.frame()));
            for stop in track.samples[start..end].iter().filter(|sample| observed(sample))
                .map(|s| u64::from(s.frame())).chain(std::iter::once(after))
            {
                record_gap(first, stop);
                first = stop + 1;
            }
        }
    }
    let mut result = EditResult::default();
    let mut workspace = prepared.and_then(|ready| ready.additions.try_lock().ok()).filter(|buffers| {
        let mut needed = vec![0; tracks.len()];
        for gap in &gaps {
            needed[gap.track] += gap.stop - gap.first;
        }
        buffers.iter().zip(needed).all(|(buffer, needed)| buffer.capacity() >= needed)
    });
    let mut local;
    let additions = if let Some(buffers) = workspace.as_deref_mut() {
        for buffer in buffers.iter_mut() { buffer.clear(); }
        buffers
    } else {
        local = vec![Vec::new(); tracks.len()];
        &mut local
    };
    let mut max_estimate: Option<(f64, usize, u32, u32)> = None;
    let mut unmeasured = 0;
    let mut refined_gaps = 0;
    let mut affected: Option<AffectedFrames> = None;

    if !gaps.is_empty() {
        let mut packet = match prepared {
            Some(prepared) => Packet {
                points: prepared.packet.points.clone(),
                frames,
                kinds: prepared.packet.kinds.clone(),
                fps: prepared.packet.fps,
                gaps: Vec::new(),
                selected: Vec::new(),
            },
            None => packet(input, frames)?,
        };
        packet.gaps = gaps;
        packet.selected = targets;
        let width = pattern::action_width();
        let cold_order;
        let order = if let Some(ready) = prepared {
            ready.uid_order.as_deref()
        } else {
            cold_order = pattern::uid_order(tracks);
            cold_order.as_deref()
        };
        let on_demand;
        let observed = match prepared {
            Some(prepared) => &prepared.observed,
            None => {
                on_demand = Observed::new(&packet);
                &on_demand
            }
        };
        let local;
        let source = if let Some(ready) = prepared { &ready.composition_input } else {
            local = CompositionInput::new(input, &packet);
            &local
        };
        let range = (u64::from(lo) - first_frame) as usize..(u64::from(hi) + 1 - first_frame) as usize;
        let metadata = source.metadata(range);
        let solve = || {
            let mut base = pattern::solve_in_uid_order(&packet, observed, width, order, true, profile.as_deref_mut());
            let action = composition::fill_action(
                &packet, &metadata, observed, &base, width,
                prepared.and_then(|r| r.long.as_deref()), prepared.map(|r| &r.composition_cache),
            );
            let mut at = 0;
            for (&gap, output) in packet.gaps.iter().zip(&mut base) {
                let end = at + gap.stop - gap.first;
                let points = &action.final_xyz[at..end];
                let different = |a: pattern::Point, b: pattern::Point| {
                    a.map(|v| (v as f32).to_bits()) != b.map(|v| (v as f32).to_bits())
                };
                if output.xyz.iter().zip(points).any(|(&a, &b)| different(a, b)) {
                    output.error = None;
                    if pattern::long::is_long(&packet, gap) {
                        output.long_replaced = output.xyz.iter().zip(points)
                            .map(|(&a, &b)| pattern::finite(b) && different(a, b)).collect();
                    }
                }
                output.xyz.copy_from_slice(points);
                at = end;
            }
            if let Some(profile) = profile.as_deref_mut() { profile.composition = action.stages; }
            base
        };
        let predictions = if prepared.is_some() {
            crate::par::with_workers(solve)
        } else {
            let mut solve = solve;
            solve()
        };
        for (gap, prediction) in packet.gaps.iter().zip(predictions) {
            let first = (first_frame + gap.first as u64) as u32;
            let last = (first_frame + gap.stop as u64 - 1) as u32;
            let write = first.max(lo)..=last.min(hi);
            let mut count = 0;
            let mut placed_long = false;
            let mut missing_start = None;
            let mut record_missing = |first, last| skipped.push(FillSkip {
                uid: tracks[gap.track],
                first,
                last,
                reason: "no measured marker relation for some frames".into(),
            });
            for frame in write.clone() {
                let point = prediction.xyz[(frame - first) as usize];
                let Ok(sample) = packed(frame, point) else {
                    missing_start.get_or_insert(frame);
                    continue;
                };
                if let Some(start) = missing_start.take() {
                    record_missing(start, frame - 1);
                }
                additions[gap.track].push(sample);
                placed_long |= prediction.long_replaced.get((frame - first) as usize) == Some(&true);
                let range = affected.get_or_insert(AffectedFrames {
                    first: frame,
                    last: frame,
                });
                range.first = range.first.min(frame);
                range.last = range.last.max(frame);
                count += 1;
            }
            if count != 0 {
                result.gaps += 1;
                result.samples += count;
                if placed_long {
                    refined_gaps += 1;
                } else if let Some(error) = prediction.error {
                    if max_estimate.is_none_or(|known| error > known.0) {
                        max_estimate = Some((error, gap.track, *write.start(), *write.end()));
                    }
                } else {
                    unmeasured += 1;
                }
            }
            if let Some(start) = missing_start {
                record_missing(start, *write.end());
            }
        }
    }

    let patch = if let Some(affected) = affected {
        patch_event(true);
        let changes = tracks
            .iter()
            .zip(additions)
            .filter_map(|(&uid, added)| {
                if added.is_empty() {
                    return None;
                }
                let before = input.track(&uid).expect("track order points to a track");
                let mut after = (**before).clone();
                after.samples = merge_samples(&before.samples, added);
                Some(TrackChange {
                    uid,
                    before: Some(before.clone()),
                    after: Some(Arc::new(after)),
                })
            })
            .collect::<Vec<_>>();
        result.tracks = changes.len();
        result.skipped = skipped.len();
        result.message = format!(
            "Pattern Based · {} · 점 {}개 채움 · 빈 구간 {}개 남음",
            if changes.len() == 1 { changed_text(&changes) } else { format!("마커 {}개", changes.len()) },
            result.samples, result.skipped
        );
        if let Some((error, track, first, last)) = max_estimate {
            let label = if refined_gaps == 0 { "가장 큰 오차 추정" } else { "기본 채우기 오차 추정 최대" };
            result
                .message
                .push_str(&format!(" · {label} {} {first}–{last} {:.1} mm", input.track(&tracks[track]).map_or("", |t| t.name.as_str()), error * 1000.0));
        }
        if unmeasured > 0 {
            result
                .message
                .push_str(&format!(" · 오차를 추정할 수 없는 구간 {unmeasured}개"));
        }
        if refined_gaps > 0 {
            result.message.push_str(&format!(" · 긴 구간 보정으로 오차 추정을 표시하지 않은 구간 {refined_gaps}개"));
        }
        let patch = EditPatch::prepare(
            input,
            changes,
            request.selection.clone(),
            request.selection.clone(),
            affected,
            result.clone(),
        )?;
        patch_event(false);
        Some(patch)
    } else {
        result.skipped = skipped.len();
        result.message = format!(
            "Pattern Based · 채운 점 0개 · 빈 구간 {}개 남음",
            result.skipped
        );
        None
    };
    Ok(FillOutcome {
        patch,
        result,
        skipped,
    })
}

fn merge_samples(recorded: &[RawSample], added: &[RawSample]) -> Arc<[RawSample]> {
    let mut output = Vec::with_capacity(recorded.len() + added.len());
    let mut cursor = 0;
    for &sample in added {
        let count = recorded[cursor..].partition_point(|item| item.frame() < sample.frame());
        output.extend_from_slice(&recorded[cursor..cursor + count]);
        output.push(sample);
        cursor += count;
        cursor += recorded[cursor..].partition_point(|item| item.frame() == sample.frame());
    }
    output.extend_from_slice(&recorded[cursor..]);
    output.into()
}
