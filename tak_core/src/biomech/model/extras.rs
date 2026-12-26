//! Use static geometry to propose segments and match additional walking points.

use std::collections::{BTreeMap, HashMap};

use serde::Serialize;

use crate::tak::{uid_hex, Trajectory};

use super::super::roles::{frames_present, BoundRoles};
use super::geometry::{fit, V};
use super::{
    collect_tracking, sample_in_lab, static_median, Cursor, ModelCalibration, MotionPoint,
    SegmentId, Side, StaticMarkers, TrackedModel, TrackingPoint, PROFILE, SEGMENT_COUNT,
};

const MAX_DISTANCE_MM: f64 = 50.;
const MIN_SEPARATION_MM: f64 = 3.;

impl SegmentId {
    fn label(self) -> &'static str {
        use SegmentId::*;
        match self {
            Head => "head",
            Thorax => "thorax",
            Pelvis => "pelvis",
            LeftThigh => "left_thigh",
            RightThigh => "right_thigh",
            LeftShank => "left_shank",
            RightShank => "right_shank",
            LeftFoot => "left_foot",
            RightFoot => "right_foot",
        }
    }

    pub(super) fn side(self) -> Option<Side> {
        use SegmentId::*;
        match self {
            LeftThigh | LeftShank | LeftFoot => Some(Side::Left),
            RightThigh | RightShank | RightFoot => Some(Side::Right),
            Head | Thorax | Pelvis => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExtraAssignments(BTreeMap<String, SegmentId>);

impl ExtraAssignments {
    pub fn insert(&mut self, name: &str, segment: &str) -> Result<(), String> {
        if name.trim().is_empty() {
            return Err("--extra-segment에 추가 마커 이름을 써 주세요.".into());
        }
        let segment = PROFILE
            .iter()
            .map(|spec| spec.id)
            .find(|id| id.label() == segment)
            .ok_or_else(|| {
                let valid: Vec<_> = PROFILE.iter().map(|spec| spec.id.label()).collect();
                format!(
                    "분절 이름을 찾을 수 없어요. ({segment}) {}",
                    valid.join(", ")
                )
            })?;
        match self.0.entry(name.to_owned()) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(segment);
                Ok(())
            }
            _ => Err(format!("추가 마커 {name:?}의 분절을 두 번 지정했어요.")),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct SegmentDistance {
    pub segment: SegmentId,
    pub distance_mm: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct StaticExtra {
    pub name: String,
    pub uid: String,
    pub parent_uid: Option<String>,
    pub slot: Option<i32>,
    pub frames_present: usize,
    pub suggestion: Option<SegmentDistance>,
    pub runner_up: Option<SegmentDistance>,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct WalkingExtra {
    pub name: String,
    pub uid: String,
    pub parent_uid: Option<String>,
    pub slot: Option<i32>,
    pub frames_present: usize,
    pub static_uid: Option<String>,
    pub static_name: Option<String>,
    pub suggestion: Option<SegmentDistance>,
    pub runner_up: Option<SegmentDistance>,
    pub match_median_distance_mm: Option<f64>,
    pub match_runner_up_median_distance_mm: Option<f64>,
    pub matched_frames: usize,
    pub chosen_segment: Option<SegmentId>,
    pub local_offset_m: Option<[f64; 3]>,
    pub frames_used: usize,
    pub reason: Option<String>,
}

#[derive(Default)]
pub(super) struct ExtraReport {
    pub rows: Vec<WalkingExtra>,
    pub assignment_issues: BTreeMap<String, String>,
}

pub(super) struct StaticPoint {
    row: usize,
    xyz: V,
    segment: SegmentId,
    local: V,
}

fn line_distance(point: V, start: V, end: V) -> Option<f64> {
    let along = end - start;
    let squared = along.dot(along);
    let delta = point - start;
    (squared > 1e-12).then(|| {
        let weight = (delta.dot(along) / squared).clamp(0., 1.);
        (delta - along * weight).norm() * 1000.
    })
}

pub(super) fn calibrate(
    model: &ModelCalibration,
    markers: &StaticMarkers<'_>,
) -> (Vec<StaticExtra>, Vec<StaticPoint>) {
    let mut rows = Vec::new();
    let mut points = Vec::new();
    let pelvis = model
        .segment(SegmentId::Pelvis)
        .ok()
        .map(|s| s.geometry.pose);
    for track in markers
        .bound
        .take
        .trajectories
        .iter()
        .filter(|t| markers.bound.is_extra(t))
    {
        let mut row = StaticExtra {
            name: track.name.clone(),
            uid: uid_hex(&track.uid),
            parent_uid: track.parent_uid.as_ref().map(uid_hex),
            slot: track.slot,
            frames_present: frames_present(track),
            suggestion: None,
            runner_up: None,
            reason: None,
        };
        let geometry = || -> Result<_, &str> {
            if markers.bound.belongs_to_other_skeleton(track) {
                return Err("This extra belongs to a different Skeleton asset.");
            }
            let xyz = static_median(track).ok_or("No finite static samples.")?;
            let side = pelvis.map(|pose| {
                if pose.local(xyz).0[0] < 0. {
                    Side::Left
                } else {
                    Side::Right
                }
            });
            let mut ranked: Vec<_> = PROFILE
                .iter()
                .filter_map(|spec| {
                    if spec
                        .id
                        .side()
                        .is_some_and(|leg_side| side != Some(leg_side))
                    {
                        return None;
                    }
                    let shape = &model.segment(spec.id).ok()?.geometry;
                    let distance_mm = line_distance(xyz, V(shape.pose.origin_lab), shape.distal)?;
                    Some(SegmentDistance {
                        segment: spec.id,
                        distance_mm,
                    })
                })
                .collect();
            ranked.sort_by(|a, b| {
                a.distance_mm
                    .total_cmp(&b.distance_mm)
                    .then(a.segment.cmp(&b.segment))
            });
            if ranked.is_empty() {
                return Err("No usable static segment line.");
            }
            Ok((xyz, ranked.into_iter()))
        };
        match geometry() {
            Ok((xyz, mut ranked)) => {
                let best = ranked.next().expect("a ranked segment");
                let segment = best.segment;
                let local = model
                    .segment(segment)
                    .expect("a calibrated segment")
                    .geometry
                    .pose
                    .local(xyz);
                points.push(StaticPoint {
                    row: rows.len(),
                    xyz,
                    segment,
                    local,
                });
                row.suggestion = Some(best);
                row.runner_up = ranked.next();
            }
            Err(reason) => row.reason = Some(reason.into()),
        }
        rows.push(row);
    }
    (rows, points)
}

fn walking_rows<'a>(
    bindings: &BoundRoles<'a>,
    assignments: &ExtraAssignments,
    unavailable: &str,
) -> (ExtraReport, Vec<&'a Trajectory>) {
    let tracks: Vec<_> = bindings
        .take
        .trajectories
        .iter()
        .filter(|t| bindings.is_extra(t))
        .collect();
    let mut counts = HashMap::new();
    for track in &tracks {
        *counts.entry(track.name.as_str()).or_insert(0) += 1;
    }
    let mut report = ExtraReport::default();
    for name in assignments.0.keys() {
        let reason = match counts.get(name.as_str()).copied().unwrap_or(0) {
            0 => "No walking extra has this display name.",
            1 => continue,
            _ => "More than one walking extra has this display name.",
        };
        report.assignment_issues.insert(name.clone(), reason.into());
    }
    for track in &tracks {
        let choice = assignments.0.get(&track.name).copied();
        let reason = report
            .assignment_issues
            .get(&track.name)
            .map_or_else(|| unavailable.to_owned(), Clone::clone);
        report.rows.push(WalkingExtra {
            name: track.name.clone(),
            uid: uid_hex(&track.uid),
            parent_uid: track.parent_uid.as_ref().map(uid_hex),
            slot: track.slot,
            frames_present: frames_present(track),
            static_uid: None,
            static_name: None,
            suggestion: None,
            runner_up: None,
            match_median_distance_mm: None,
            match_runner_up_median_distance_mm: None,
            matched_frames: 0,
            chosen_segment: choice,
            local_offset_m: None,
            frames_used: 0,
            reason: Some(reason),
        });
    }
    (report, tracks)
}

pub(super) fn unavailable(
    bindings: &BoundRoles<'_>,
    assignments: &ExtraAssignments,
    reason: &str,
) -> ExtraReport {
    walking_rows(bindings, assignments, reason).0
}

struct Distance {
    index: usize,
    median: f64,
    frames: usize,
}

pub(super) struct Assigned<'a> {
    row: usize,
    segment: SegmentId,
    local: V,
    track: &'a Trajectory,
}

pub(super) fn associate<'a>(
    model: &TrackedModel<'_>,
    bindings: &BoundRoles<'a>,
) -> (ExtraReport, Vec<Assigned<'a>>) {
    let calibration = model.calibration;
    let (mut report, tracks) = walking_rows(
        bindings,
        &calibration.inputs.extra_segments,
        "No walking samples overlap a predicted static extra.",
    );
    let mut by_track: Vec<Vec<Distance>> = (0..tracks.len()).map(|_| Vec::new()).collect();
    let mut by_static = Vec::with_capacity(calibration.extra_points.len());
    let mut distances = Vec::new();
    for (point_index, point) in calibration.extra_points.iter().enumerate() {
        let predicted: Vec<_> = model
            .frames
            .iter()
            .map(|frame| frame[point.segment as usize].map(|pose| V(pose.transform(point.local.0))))
            .collect();
        let mut ranked = Vec::new();
        for (index, track) in tracks.iter().enumerate() {
            if bindings.belongs_to_other_skeleton(track) {
                continue;
            }
            distances.clear();
            for (sample, &frame) in track.frames.iter().enumerate() {
                let frame = usize::try_from(i64::from(frame) - model.clock.first_frame).ok();
                let prediction = frame
                    .and_then(|frame| predicted.get(frame))
                    .copied()
                    .flatten();
                if let (Some(expected), Some(observed)) = (prediction, sample_in_lab(track, sample))
                {
                    distances.push((expected - observed).norm() * 1000.);
                }
            }
            if !distances.is_empty() {
                distances.sort_unstable_by(f64::total_cmp);
                let frames = distances.len();
                let median = (distances[(frames - 1) / 2] + distances[frames / 2]) * 0.5;
                ranked.push(Distance {
                    index,
                    median,
                    frames,
                });
                by_track[index].push(Distance {
                    index: point_index,
                    median,
                    frames,
                });
            }
        }
        ranked.sort_by(|a, b| a.median.total_cmp(&b.median));
        by_static.push(ranked);
    }
    let mut assigned = Vec::new();
    for (index, (track, mut ranked)) in tracks.into_iter().zip(by_track).enumerate() {
        let row = &mut report.rows[index];
        if bindings.belongs_to_other_skeleton(track) {
            row.reason = Some("This extra belongs to a different Skeleton asset.".into());
            continue;
        }
        ranked.sort_by(|a, b| a.median.total_cmp(&b.median));
        let Some(best) = ranked.first() else { continue };
        let reverse = &by_static[best.index];
        row.match_median_distance_mm = Some(best.median);
        row.match_runner_up_median_distance_mm = ranked.get(1).map(|second| second.median);
        row.matched_frames = best.frames;
        if best.median > MAX_DISTANCE_MM {
            row.reason = Some("The closest static extra is more than 50 mm away.".into());
            continue;
        }
        if ranked
            .get(1)
            .is_some_and(|second| second.median - best.median < MIN_SEPARATION_MM)
            || reverse[0].index != index
            || reverse
                .get(1)
                .is_some_and(|second| second.median - best.median < MIN_SEPARATION_MM)
        {
            row.reason = Some("Static-to-walking extra correspondence is ambiguous.".into());
            continue;
        }
        let point = &calibration.extra_points[best.index];
        let still = &calibration.markers.static_extras[point.row];
        row.static_uid = Some(still.uid.clone());
        row.static_name = Some(still.name.clone());
        row.suggestion = still.suggestion.clone();
        row.runner_up = still.runner_up.clone();
        row.reason = None;
        let Some(segment) = row.chosen_segment else {
            continue;
        };
        if let Some(reason) = report.assignment_issues.get(&row.name) {
            row.reason = Some(reason.clone());
            continue;
        }
        match calibration.segment(segment) {
            Ok(target) => {
                if target.tracking.iter().any(|(source, _)| {
                    matches!(source, TrackingPoint::Marker(role) if
                        bindings.get(*role).track().is_some_and(|bound| bound.uid == track.uid))
                }) {
                    row.reason = Some(
                        "This point is already bound to a tracking role on the chosen segment."
                            .into(),
                    );
                    continue;
                }
                let local = target.geometry.pose.local(point.xyz);
                row.local_offset_m = Some(local.0);
                assigned.push(Assigned {
                    row: index,
                    segment,
                    local,
                    track,
                });
            }
            Err(reason) => row.reason = Some(reason.into()),
        }
    }
    (report, assigned)
}

pub(super) fn refit(
    tracked: &mut TrackedModel<'_>,
    assigned: Vec<Assigned<'_>>,
    cursors: &mut [Cursor<'_>],
    points: &[Vec<(MotionPoint, V)>; SEGMENT_COUNT],
    first: u32,
) {
    if assigned.is_empty() {
        return;
    }
    let mut by_segment: [Vec<_>; SEGMENT_COUNT] = std::array::from_fn(|_| Vec::new());
    for point in assigned {
        by_segment[point.segment as usize].push((point.row, point.local, Cursor::new(point.track)));
    }
    for cursor in &mut *cursors {
        cursor.index = 0;
    }
    let mut current = vec![None; cursors.len()];
    let mut local = Vec::new();
    let mut observed = Vec::new();
    let mut used = Vec::new();
    for (index, poses) in tracked.frames.iter_mut().enumerate() {
        let frame = first + index as u32;
        let baseline = *poses;
        for (value, cursor) in current.iter_mut().zip(&mut *cursors) {
            *value = cursor.at(frame);
        }
        for (index, extras) in by_segment
            .iter_mut()
            .enumerate()
            .filter(|(_, extras)| !extras.is_empty())
        {
            collect_tracking(
                &points[index],
                &current,
                &baseline,
                &mut local,
                &mut observed,
            );
            used.clear();
            for (row, position, cursor) in extras {
                if let Some(sample) = cursor.at(frame) {
                    used.push(*row);
                    local.push(*position);
                    observed.push(sample);
                }
            }
            if !used.is_empty() {
                if let Some(pose) = fit(&local, &observed) {
                    poses[index] = Some(pose);
                    for &row in &used {
                        tracked.extra_report.rows[row].frames_used += 1;
                    }
                }
            }
        }
    }
    for row in &mut tracked.extra_report.rows {
        if row.local_offset_m.is_some() && row.frames_used == 0 {
            row.reason =
                Some("The assigned point did not contribute to a valid segment fit.".into());
        }
    }
}
