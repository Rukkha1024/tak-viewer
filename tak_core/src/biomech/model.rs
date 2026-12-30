//! Fixed nine-segment gait profile for COM, and the leg frames for joint angles.
//! Positions use the reference C3D LAB axes.

mod angle_legs;
mod extras;
pub(super) mod geometry;
mod medial;
mod walking;

use std::collections::HashMap;
use std::path::PathBuf;

use serde::Serialize;

use crate::tak::{Take, Trajectory, Uid};

use super::inputs::{
    resolve_measurement, BiomechInputs, InputSource, ResolvedInput, ResolvedMeasurements,
    SampleClock, StaticMeasurements,
};
use super::profile::{self, ProfileReport, Selection, LOWER_BODY_16, UPPER_BODY_MISSING};
use super::roles::{
    frames_present, Binding, BoundRoles, Designations, MarkerBinding, MarkerReport, MarkerSource,
    Role,
};
use super::static_find::session_key;
use angle_legs::{AngleLeg, AngleLegs};
pub use extras::{ExtraAssignments, StaticExtra, WalkingExtra};
pub use geometry::Pose;
use geometry::{fit, frustum_fraction, lateral_distal, noncollinear, pelvis, sagittal_joints, V};
use medial::{find_medial_points, MedialPoint};
pub(super) use walking::point_clock;
pub use walking::WalkingMarkers;
use Role::*;

const SEGMENT_COUNT: usize = 9;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Left = 0,
    Right = 1,
}

impl Side {
    pub(super) const ALL: [Self; 2] = [Self::Left, Self::Right];
    pub(super) const fn sign(self) -> f64 {
        match self {
            Self::Left => -1.,
            Self::Right => 1.,
        }
    }
    const fn other(self) -> Self {
        match self {
            Self::Left => Self::Right,
            Self::Right => Self::Left,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Joint {
    Knee,
    Ankle,
}

impl Joint {
    pub(super) const ALL: [Self; 2] = [Self::Knee, Self::Ankle];

    pub(super) const fn segment(self, side: Side) -> SegmentId {
        match self {
            Self::Knee => leg(side).thigh,
            Self::Ankle => leg(side).shank,
        }
    }

    fn lateral_marker(self, side: Side) -> Role {
        match self {
            Self::Knee => leg(side).knee,
            Self::Ankle => leg(side).ankle,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentId {
    Head,
    Thorax,
    Pelvis,
    RightThigh,
    LeftThigh,
    RightShank,
    LeftShank,
    RightFoot,
    LeftFoot,
}

#[derive(Clone, Copy, Debug)]
enum TrackingPoint {
    Marker(Role),
    Hip(Side),
    Distal(SegmentId),
}

use TrackingPoint::{Distal, Hip, Marker};

#[derive(Clone, Copy, Debug)]
pub(super) struct SegmentSpec {
    pub(super) id: SegmentId,
    pub(super) mass_fraction: f64,
    tracking: &'static [TrackingPoint],
}

use SegmentId::{
    Head, LeftFoot, LeftShank, LeftThigh, Pelvis, RightFoot, RightShank, RightThigh, Thorax,
};

// Dependency order: RPV -> hips -> thighs -> knee centers -> shanks -> ankle centers -> feet.
pub(super) const PROFILE: [SegmentSpec; SEGMENT_COUNT] = [
    SegmentSpec {
        id: Head,
        mass_fraction: 0.081,
        tracking: &[Marker(LBHD), Marker(LFHD), Marker(RBHD), Marker(RFHD)],
    },
    SegmentSpec {
        id: Thorax,
        mass_fraction: 0.355,
        tracking: &[Marker(C7), Marker(CLAV), Marker(STRN), Marker(T10)],
    },
    SegmentSpec {
        id: Pelvis,
        mass_fraction: 0.142,
        tracking: &[Marker(LASI), Marker(LPSI), Marker(RASI), Marker(RPSI)],
    },
    SegmentSpec {
        id: RightThigh,
        mass_fraction: 0.100,
        tracking: &[Hip(Side::Right), Marker(RKNE), Marker(RTHI)],
    },
    SegmentSpec {
        id: LeftThigh,
        mass_fraction: 0.100,
        tracking: &[Hip(Side::Left), Marker(LKNE), Marker(LTHI)],
    },
    SegmentSpec {
        id: RightShank,
        mass_fraction: 0.0465,
        tracking: &[Distal(RightThigh), Marker(RANK), Marker(RTIB)],
    },
    SegmentSpec {
        id: LeftShank,
        mass_fraction: 0.0465,
        tracking: &[Distal(LeftThigh), Marker(LANK), Marker(LTIB)],
    },
    SegmentSpec {
        id: RightFoot,
        mass_fraction: 0.0145,
        tracking: &[Distal(RightShank), Marker(RANK), Marker(RHEE), Marker(RTOE)],
    },
    SegmentSpec {
        id: LeftFoot,
        mass_fraction: 0.0145,
        tracking: &[Distal(LeftShank), Marker(LANK), Marker(LHEE), Marker(LTOE)],
    },
];

#[derive(Clone, Copy)]
pub(super) struct Leg {
    thigh: SegmentId,
    shank: SegmentId,
    pub(super) knee: Role,
    pub(super) ankle: Role,
    thigh_marker: Role,
    shank_marker: Role,
    pub(super) heel: Role,
    pub(super) toe: Role,
}

pub(super) const fn leg(side: Side) -> Leg {
    match side {
        Side::Left => Leg {
            thigh: LeftThigh,
            shank: LeftShank,
            knee: LKNE,
            ankle: LANK,
            thigh_marker: LTHI,
            shank_marker: LTIB,
            heel: LHEE,
            toe: LTOE,
        },
        Side::Right => Leg {
            thigh: RightThigh,
            shank: RightShank,
            knee: RKNE,
            ankle: RANK,
            thigh_marker: RTHI,
            shank_marker: RTIB,
            heel: RHEE,
            toe: RTOE,
        },
    }
}

pub(super) fn tak_to_lab([x, y, z]: [f32; 3]) -> [f64; 3] {
    [x.into(), -f64::from(z), y.into()]
}

pub(super) fn lab_to_tak([x, y, z]: [f64; 3]) -> [f32; 3] {
    [x as f32, z as f32, -y as f32]
}

fn finite_samples(track: &Trajectory) -> impl Iterator<Item = V> + '_ {
    track
        .xyz
        .iter()
        .map(|&p| V(tak_to_lab(p)))
        .filter(|p| p.finite())
}

fn static_mean(track: &Trajectory) -> Option<V> {
    let (sum, count) =
        finite_samples(track).fold((V::default(), 0u64), |(sum, n), p| (sum + p, n + 1));
    (count > 0).then(|| sum * (count as f64).recip())
}

fn static_median(track: &Trajectory) -> Option<V> {
    let points: Vec<_> = finite_samples(track).collect();
    if points.is_empty() {
        return None;
    }
    let mut axis = Vec::with_capacity(points.len());
    Some(V(std::array::from_fn(|i| {
        axis.clear();
        axis.extend(points.iter().map(|p| p.0[i]));
        axis.sort_unstable_by(f64::total_cmp);
        (axis[(axis.len() - 1) / 2] + axis[axis.len() / 2]) * 0.5
    })))
}

struct StaticMarkers<'a> {
    bound: BoundRoles<'a>,
    designations: &'a Designations,
    means: Vec<Option<V>>,
}

impl<'a> StaticMarkers<'a> {
    fn new(bound: BoundRoles<'a>, designations: &'a Designations) -> Self {
        let means = Role::ALL
            .iter()
            .map(|&role| bound.get(role).track().and_then(static_mean))
            .collect();
        Self {
            bound,
            designations,
            means,
        }
    }

    fn point(&self, role: Role) -> Result<V, String> {
        let id = role.spec().id;
        if let Some(reason) = self.bound.reason(role, self.designations) {
            return Err(reason);
        }
        self.means[role as usize].ok_or_else(|| {
            if let Some(name) = self.designations.get(role) {
                format!(
                    "No finite samples for designated role {id} ({name:?}) in {}.",
                    self.bound.take.path.display()
                )
            } else {
                format!("Missing finite static Skeleton template marker {id}.")
            }
        })
    }

    fn midpoint(&self, a: Role, b: Role) -> Result<V, String> {
        Ok((self.point(a)? + self.point(b)?) * 0.5)
    }

    fn record(&self, medial: &[[Result<MedialPoint, String>; 2]; 2]) -> MarkerReport {
        let mut report = MarkerReport::default();
        report.static_profile = Some(self.bound.profile_report.clone());
        for &role in Role::ALL {
            let row = report.row(role);
            row.designated_display_name = self.designations.get(role).map(str::to_owned);
            row.static_slot_default = self.bound.slot_default(role);
            if role.spec().default_display_name.is_none() {
                continue;
            }
            row.static_source = Some(if self.designations.get(role).is_some() {
                MarkerSource::Designated
            } else {
                MarkerSource::Default
            });
            record_static_track(row, self.bound.get(role).track());
            row.static_reason = self
                .bound
                .reason(role, self.designations)
                .or_else(|| self.point(role).err());
        }
        for side in Side::ALL {
            for joint in Joint::ALL {
                let role = Role::medial(side, joint);
                let row = report.row(role);
                let designated = self.designations.get(role).is_some();
                row.static_source = Some(if designated {
                    MarkerSource::Designated
                } else {
                    MarkerSource::StaticGeometry
                });
                let measured = &medial[side as usize][joint as usize];
                let track = if designated {
                    self.bound.get(role).track()
                } else {
                    measured.as_ref().ok().and_then(|point| {
                        self.bound
                            .take
                            .trajectories
                            .iter()
                            .find(|track| track.uid == point.uid)
                    })
                };
                record_static_track(row, track);
                if let Ok(point) = measured {
                    if !(20. ..=250.).contains(&point.width_mm) {
                        row.warning = Some(format!(
                            "{}: designated static medial width {:.2} mm is outside 20–250 mm.",
                            role.spec().id,
                            point.width_mm
                        ));
                    }
                }
                row.static_reason = measured.as_ref().err().cloned();
            }
        }
        report
    }
}

fn record_static_track(row: &mut MarkerBinding, track: Option<&Trajectory>) {
    if let Some(track) = track {
        row.static_display_name = Some(track.name.clone());
        row.static_uid = Some(crate::tak::uid_hex(&track.uid));
        row.static_frames_present = frames_present(track);
    }
}

struct SegmentGeometry {
    pose: Pose,
    distal: V,
    centroid_local: V,
}

impl SegmentGeometry {
    fn from_distal(pose: Pose, distal: V, fraction: f64) -> Self {
        Self {
            pose,
            distal,
            centroid_local: pose.local(distal) * fraction,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MedialSource {
    Static(Uid),
    TypedWidth,
}

enum CalibratedMedial {
    Static { uid: Uid, local: V },
    Typed { offset_m: f64 },
}

struct CalibratedSegment {
    geometry: SegmentGeometry,
    tracking: Vec<(TrackingPoint, V)>,
}

pub struct ModelCalibration {
    pub static_path: PathBuf,
    pub measurements: ResolvedMeasurements,
    pub markers: MarkerReport,
    pub(super) inputs: BiomechInputs,
    set_name: &'static str,
    asset_name: String,
    extra_points: Vec<extras::StaticPoint>,
    /// COM segments of the approved gait template.
    segments: [Result<CalibratedSegment, String>; SEGMENT_COUNT],
    /// Left and right leg for joint angles, from the official set only.
    angle_legs: AngleLegs,
    asis_width: Result<f64, String>,
    medial: [[Result<CalibratedMedial, String>; 2]; 2],
}

impl ModelCalibration {
    fn match_walking(&self, walking: &BoundRoles<'_>, manual: bool) -> Result<&'static str, String> {
        let selected = walking.selected.ok_or_else(|| {
            walking
                .profile_report
                .reason
                .clone()
                .expect("selection refused")
        })?;
        if self.set_name != selected.profile.name {
            return Err(format!(
                "Walking asset {:?} uses {}, but static asset {:?} uses {}.",
                selected.asset.name, selected.profile.name, self.asset_name, self.set_name
            ));
        }
        if manual {
            return Ok("manual_static");
        }
        match (
            session_key(&walking.take.path),
            session_key(&self.static_path),
        ) {
            (Some(walk), Some(still)) if walk == still => Ok("same_filename_subject_day_and_set"),
            (Some(walk), Some(still)) => Err(format!(
                "Walking subject/day {} {} differs from static subject/day {} {}.",
                walk.1, walk.0, still.1, still.0
            )),
            _ if !self.asset_name.trim().is_empty() && self.asset_name == selected.asset.name => {
                Ok("same_skeleton_asset_name_and_set")
            }
            _ => Err(format!(
                "Cannot match static subject and day. Walking asset {:?}, static asset {:?}.",
                selected.asset.name, self.asset_name
            )),
        }
    }

    pub(super) fn whole_body_unavailable(&self) -> Option<&'static str> {
        (self.set_name == LOWER_BODY_16).then_some(UPPER_BODY_MISSING)
    }

    fn segment(&self, id: SegmentId) -> Result<&CalibratedSegment, &str> {
        self.segments[id as usize].as_ref().map_err(String::as_str)
    }

    pub fn segment_ready(&self, id: SegmentId) -> Result<(), &str> {
        self.segment(id).map(|_| ())
    }

    fn angle_leg(&self, id: SegmentId) -> Option<Result<&AngleLeg, &str>> {
        id.side()
            .map(|side| self.angle_legs[side as usize].as_ref().map_err(String::as_str))
    }

    /// The pelvis is common to COM and angles. The legs have their own angle frames.
    pub fn angle_segment_ready(&self, id: SegmentId) -> Result<(), &str> {
        match self.angle_leg(id) {
            Some(segment) => segment.map(|_| ()),
            None => self.segment_ready(id),
        }
    }

    pub fn medial_source(&self, side: Side, joint: Joint) -> Result<MedialSource, &str> {
        self.medial[side as usize][joint as usize]
            .as_ref()
            .map(|point| match *point {
                CalibratedMedial::Static { uid, .. } => MedialSource::Static(uid),
                CalibratedMedial::Typed { .. } => MedialSource::TypedWidth,
            })
            .map_err(String::as_str)
    }

    fn hip_local(&self, side: Side) -> Result<[f64; 3], String> {
        let width = *self.asis_width.as_ref().map_err(Clone::clone)?;
        Ok([side.sign() * 0.36 * width, -0.19 * width, -0.30 * width])
    }

    fn static_point(&self, point: TrackingPoint, markers: &StaticMarkers<'_>) -> Result<V, String> {
        match point {
            Marker(name) => markers.point(name),
            Hip(side) => {
                let pelvis = self.segment(Pelvis)?.geometry.pose;
                Ok(V(pelvis.transform(self.hip_local(side)?)))
            }
            Distal(segment) => Ok(self.segment(segment)?.geometry.distal),
        }
    }

    fn width(&self, side: Side, joint: Joint) -> &super::inputs::ResolvedInput<f64> {
        let widths = match joint {
            Joint::Knee => &self.measurements.knee_width_mm,
            Joint::Ankle => &self.measurements.ankle_width_mm,
        };
        &widths[side as usize]
    }

    fn radius(&self, side: Side, joint: Joint) -> Result<f64, String> {
        self.width(side, joint)
            .value
            .as_ref()
            .map(|width| width * 0.0005)
            .map_err(Clone::clone)
    }
}

fn geometry(
    id: SegmentId,
    markers: &StaticMarkers<'_>,
    model: &ModelCalibration,
) -> Result<SegmentGeometry, String> {
    let degenerate = "Degenerate static segment geometry.";
    let point = |name| markers.point(name);
    let center = |a, b| markers.midpoint(a, b);
    match id {
        Head => {
            let front = center(RFHD, LFHD)?;
            let distal = (front + center(RBHD, LBHD)?) * 0.5;
            let (pose, _) =
                lateral_distal(front, distal, center(RFHD, RBHD)?, -1., 0.).ok_or(degenerate)?;
            let [x, y, z] = pose.axes_lab.map(V);
            // Authored axes are AP=+Z and axial=+Y.
            let pose = Pose::new(front, [x * -1., z, y]);
            Ok(SegmentGeometry::from_distal(pose, distal, 1.))
        }
        Thorax => {
            let proximal = center(CLAV, C7)?;
            let distal = center(STRN, T10)?;
            let pose =
                sagittal_joints(proximal, distal, center(CLAV, STRN)?, 1.).ok_or(degenerate)?;
            let radius = (point(RSHO)? - point(LSHO)?).norm() * 0.5;
            Ok(SegmentGeometry::from_distal(
                pose,
                distal,
                frustum_fraction(radius, radius),
            ))
        }
        Pelvis => {
            let pose = pelvis(point(RASI)?, point(LASI)?, center(RPSI, LPSI)?).ok_or(degenerate)?;
            let &width = model.asis_width.as_ref().map_err(Clone::clone)?;
            let distal = V(pose.transform([0., 0., -0.5 * width]));
            Ok(SegmentGeometry::from_distal(pose, distal, 0.5))
        }
        _ => {
            let side = match id {
                LeftThigh | LeftShank | LeftFoot => Side::Left,
                _ => Side::Right,
            };
            let l = leg(side);
            if id == l.thigh {
                let proximal = model.static_point(Hip(side), markers)?;
                let distal_radius = model.radius(side, Joint::Knee)?;
                let proximal_radius = 0.36 * model.asis_width.as_ref().map_err(Clone::clone)?;
                let (pose, distal) = lateral_distal(
                    proximal,
                    point(l.knee)?,
                    point(l.thigh_marker)?,
                    side.sign(),
                    distal_radius,
                )
                .ok_or(degenerate)?;
                Ok(SegmentGeometry::from_distal(
                    pose,
                    distal,
                    frustum_fraction(proximal_radius, distal_radius),
                ))
            } else if id == l.shank {
                let proximal = model.static_point(Distal(l.thigh), markers)?;
                let proximal_radius = model.radius(side, Joint::Knee)?;
                let distal_radius = model.radius(side, Joint::Ankle)?;
                let (pose, distal) = lateral_distal(
                    proximal,
                    point(l.ankle)?,
                    point(l.shank_marker)?,
                    side.sign(),
                    distal_radius,
                )
                .ok_or(degenerate)?;
                Ok(SegmentGeometry::from_distal(
                    pose,
                    distal,
                    frustum_fraction(proximal_radius, distal_radius),
                ))
            } else {
                let proximal = model.static_point(Distal(l.shank), markers)?;
                let distal = point(l.toe)?;
                let pose =
                    sagittal_joints(proximal, distal, point(l.heel)?, -1.).ok_or(degenerate)?;
                let [x, y, z] = pose.axes_lab.map(V);
                // Authored foot axes are AP=+Z and axial=-Y.
                let pose = Pose::new(proximal, [x, z * -1., y]);
                let radius = model.radius(side, Joint::Ankle)?;
                Ok(SegmentGeometry::from_distal(
                    pose,
                    distal,
                    frustum_fraction(radius, radius),
                ))
            }
        }
    }
}

fn calibrate_segment(
    spec: SegmentSpec,
    markers: &StaticMarkers<'_>,
    calibration: &ModelCalibration,
) -> Result<CalibratedSegment, String> {
    let geometry = geometry(spec.id, markers, calibration)?;
    let mut tracking = Vec::with_capacity(spec.tracking.len());
    for &point in spec.tracking {
        if let Marker(role) = point {
            if markers.designations.get(role).is_none()
                && matches!(markers.bound.get(role), Binding::Ambiguous)
            {
                return Err(markers.point(role).unwrap_err());
            }
        }
        if let Ok(position) = calibration.static_point(point, markers) {
            tracking.push((point, geometry.pose.local(position)));
        }
    }
    let local: Vec<_> = tracking.iter().map(|&(_, local)| local).collect();
    if !noncollinear(&local) {
        return Err("Need at least three noncollinear static tracking points.".into());
    }
    Ok(CalibratedSegment { geometry, tracking })
}

/// Calibrate over finite samples from the loaded static. Supply subject metrics
/// only when their values and units are established by the caller.
pub fn calibrate(
    static_take: &Take,
    typed: &BiomechInputs,
    static_metrics: StaticMeasurements,
) -> Result<ModelCalibration, String> {
    calibrate_using(static_take, typed, static_metrics, Selection::Walking(None))
        .map_err(|report| report.reason.expect("selection refused"))
}

fn calibrate_using(
    static_take: &Take,
    typed: &BiomechInputs,
    static_metrics: StaticMeasurements,
    selection: Selection<'_>,
) -> Result<ModelCalibration, ProfileReport> {
    let (selected, report) = profile::select(static_take, selection);
    let Some(selected) = selected else {
        return Err(report);
    };
    let bound = BoundRoles::new(static_take, &typed.markers, (Some(selected), report));
    let markers = StaticMarkers::new(bound, &typed.markers);
    let medial = find_medial_points(static_take, &markers);
    let widths = |joint: Joint, typed_widths: [Option<f64>; 2], name| {
        Side::ALL.map(|side| {
            let index = side as usize;
            let derived = medial[index][joint as usize]
                .as_ref()
                .map(|point| point.width_mm)
                .map_err(String::as_str);
            let designated = typed.markers.get(Role::medial(side, joint)).is_some();
            if let (None, true, Ok(width)) = (typed_widths[index], designated, derived) {
                return ResolvedInput {
                    source: InputSource::FromStatic,
                    value: Ok(width),
                };
            }
            let name = format!("{side:?} {name}");
            resolve_measurement(&name, typed_widths[index], derived)
        })
    };
    let unavailable = "Segment calibration unavailable.";
    let mut result = ModelCalibration {
        static_path: static_take.path.clone(),
        markers: markers.record(&medial),
        inputs: typed.clone(),
        set_name: selected.profile.name,
        asset_name: selected.asset.name.clone(),
        extra_points: Vec::new(),
        measurements: ResolvedMeasurements {
            knee_width_mm: widths(Joint::Knee, typed.knee_width_mm, "knee width"),
            ankle_width_mm: widths(Joint::Ankle, typed.ankle_width_mm, "ankle width"),
            body_mass_kg: resolve_measurement(
                "body mass",
                typed.body_mass_kg,
                static_metrics
                    .body_mass_kg
                    .ok_or("No verified static body mass."),
            ),
            height_m: resolve_measurement(
                "height",
                typed.height_m,
                static_metrics.height_m.ok_or("No verified static height."),
            ),
        },
        segments: std::array::from_fn(|_| Err(unavailable.into())),
        angle_legs: std::array::from_fn(|_| Err(unavailable.into())),
        asis_width: (|| Ok((markers.point(RASI)? - markers.point(LASI)?).norm()))(),
        medial: std::array::from_fn(|_| std::array::from_fn(|_| Err(unavailable.into()))),
    };
    for spec in PROFILE {
        if result.whole_body_unavailable().is_some() && matches!(spec.id, Head | Thorax) {
            result.segments[spec.id as usize] = Err(UPPER_BODY_MISSING.into());
            continue;
        }
        result.segments[spec.id as usize] = calibrate_segment(spec, &markers, &result)
            .map_err(|reason| format!("{:?}: {reason}", spec.id));
    }
    result.medial = Side::ALL.map(|side| {
        Joint::ALL.map(|joint| {
            calibrate_medial(&result, side, joint, &medial[side as usize][joint as usize])
        })
    });
    result.angle_legs = angle_legs::calibrate(&result, &markers);
    (result.markers.static_extras, result.extra_points) = extras::calibrate(&result, &markers);
    Ok(result)
}

fn calibrate_medial(
    model: &ModelCalibration,
    side: Side,
    joint: Joint,
    measured: &Result<MedialPoint, String>,
) -> Result<CalibratedMedial, String> {
    let segment = model.segment(joint.segment(side))?;
    let width = model.width(side, joint);
    match measured {
        Ok(point) => Ok(CalibratedMedial::Static {
            uid: point.uid,
            local: segment.geometry.pose.local(point.xyz),
        }),
        Err(_) if width.source == InputSource::Typed => Ok(CalibratedMedial::Typed {
            offset_m: -2. * side.sign() * model.radius(side, joint)?,
        }),
        Err(reason) => Err(reason.clone()),
    }
}

pub struct TrackedModel<'a> {
    pub clock: SampleClock,
    pub calibration: &'a ModelCalibration,
    /// COM poses. An extra point can refit its chosen segment here.
    frames: Vec<[Option<Pose>; SEGMENT_COUNT]>,
    /// Pelvis and `angle_legs` poses. Head and thorax stay empty.
    angle_frames: Vec<[Option<Pose>; SEGMENT_COUNT]>,
    /// Knee and ankle centers of the angle legs, by side.
    joints: Vec<[[Option<V>; 2]; 2]>,
    angle_markers: AngleMarkers,
    extra_report: extras::ExtraReport,
    /// Shared buffers of the walking lateral markers used by typed-width fallbacks.
    typed_laterals: [[Option<Trajectory>; 2]; 2],
}

/// Which markers the angle frames were made from, and on which frames they were seen. One bit for
/// each of `names`.
struct AngleMarkers {
    names: Vec<String>,
    /// What each angle segment takes from markers itself.
    used: [u64; SEGMENT_COUNT],
    seen: Vec<u64>,
}

fn marker_bits(points: &[(MotionPoint, V)]) -> u64 {
    points.iter().fold(0, |bits, (point, _)| match point {
        MotionPoint::Marker(index) => bits | 1 << index,
        MotionPoint::Landmark(..) => bits,
    })
}

impl TrackedModel<'_> {
    /// Markers whose absence on this frame leaves the segment without an angle pose, as bits for
    /// `marker_names`. None of them when the pose is there or fails for another reason. A thigh
    /// starts at the hip, which the pelvis carries. The side axis of a shank needs the pelvis or
    /// the foot: the other segment of the knee or ankle names those.
    pub(super) fn missing_markers(&self, segment: SegmentId, index: usize) -> u64 {
        if self.angle_pose(segment, index).is_some() {
            return 0;
        }
        let markers = &self.angle_markers;
        let own = markers.used[segment as usize] & !markers.seen.get(index).copied().unwrap_or(!0);
        match segment {
            LeftThigh | RightThigh => own | self.missing_markers(Pelvis, index),
            _ => own,
        }
    }

    /// Track names of these markers, from the pelvis down.
    pub(super) fn marker_names(&self, bits: u64) -> Vec<String> {
        let names = self.angle_markers.names.iter().enumerate();
        names.filter(|(index, _)| bits & 1 << index != 0).map(|(_, name)| name.clone()).collect()
    }

    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    /// COM pose. Frame index is relative to `clock.first_frame`; gaps return None.
    pub fn pose(&self, segment: SegmentId, index: usize) -> Option<Pose> {
        self.frames.get(index)?[segment as usize]
    }

    /// Pose for joint angles. A foot is the virtual foot. Same index as `pose`.
    pub fn angle_pose(&self, segment: SegmentId, index: usize) -> Option<Pose> {
        self.angle_frames.get(index)?[segment as usize]
    }

    pub(crate) fn hip_center_lab(&self, side: Side, index: usize) -> Option<[f64; 3]> {
        let local = self.calibration.hip_local(side).ok()?;
        Some(self.angle_pose(Pelvis, index)?.transform(local))
    }

    /// Distal endpoint of an angle segment.
    pub(crate) fn angle_distal_lab(&self, segment: SegmentId, index: usize) -> Option<[f64; 3]> {
        let pose = self.angle_pose(segment, index)?;
        let local = match self.calibration.angle_leg(segment) {
            Some(calibrated) => {
                let side = segment.side()?;
                let joints = self.joints[index][side as usize];
                match segment {
                    LeftThigh | RightThigh => return Some(joints[Joint::Knee as usize]?.0),
                    LeftShank | RightShank => return Some(joints[Joint::Ankle as usize]?.0),
                    _ => calibrated.ok()?.ankle_in_foot,
                }
            }
            None => {
                let geometry = &self.calibration.segment(segment).ok()?.geometry;
                geometry.pose.local(geometry.distal)
            }
        };
        Some(pose.transform(local.0))
    }

    pub fn centroid_lab(&self, segment: SegmentId, index: usize) -> Option<[f64; 3]> {
        let calibrated = self.calibration.segment(segment).ok()?;
        Some(
            self.pose(segment, index)?
                .transform(calibrated.geometry.centroid_local.0),
        )
    }

    pub fn virtual_medial_lab(&self, side: Side, joint: Joint, index: usize) -> Option<[f64; 3]> {
        let pose = self.pose(joint.segment(side), index)?;
        let point = self.calibration.medial[side as usize][joint as usize]
            .as_ref()
            .ok()?;
        match *point {
            CalibratedMedial::Static { local, .. } => Some(pose.transform(local.0)),
            CalibratedMedial::Typed { offset_m } => {
                let track = self.typed_laterals[side as usize][joint as usize].as_ref()?;
                let frame = self
                    .clock
                    .first_frame
                    .checked_add(i64::try_from(index).ok()?)?;
                let sample = track
                    .frames
                    .binary_search(&u32::try_from(frame).ok()?)
                    .ok()?;
                let lateral = sample_in_lab(track, sample)?;
                Some((lateral + V(pose.axes_lab[0]) * offset_m).0)
            }
        }
    }
}

fn sample_in_lab(track: &Trajectory, index: usize) -> Option<V> {
    let point = V(tak_to_lab(*track.xyz.get(index)?));
    point.finite().then_some(point)
}

pub(super) struct Cursor<'a> {
    track: &'a Trajectory,
    index: usize,
}

impl<'a> Cursor<'a> {
    pub(super) fn new(track: &'a Trajectory) -> Self {
        Self { track, index: 0 }
    }

    pub(super) fn at(&mut self, frame: u32) -> Option<V> {
        let frames = &self.track.frames;
        while frames.get(self.index).is_some_and(|&sample| sample < frame) {
            self.index += 1;
        }
        if frames.get(self.index) != Some(&frame) {
            return None;
        }
        sample_in_lab(self.track, self.index)
    }
}

#[derive(Clone, Copy)]
enum MotionPoint {
    Marker(usize),
    Landmark(SegmentId, V),
}

/// Track segments on the absolute walking take clock. Missing frames are never filled.
pub fn track<'a>(
    calibration: &'a ModelCalibration,
    take: &Take,
) -> Result<TrackedModel<'a>, String> {
    WalkingMarkers::new(take, &calibration.inputs).track(calibration)
}

/// What a tracked model is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fits {
    /// COM segments with their extra points, and the angle legs.
    Everything,
    /// Pelvis and angle legs. Head, trunk, COM legs and extra points never enter an angle.
    Angles,
    /// Same angle legs plus the original head and thorax fits, without extra points.
    Bars,
}

fn track_bound<'a>(
    calibration: &'a ModelCalibration,
    bindings: &BoundRoles<'_>,
    fits: Fits,
    manual: bool,
    cancelled: &dyn Fn() -> bool,
) -> Result<TrackedModel<'a>, String> {
    let fitted = |spec: &SegmentSpec| {
        fits == Fits::Everything || spec.id == Pelvis
            || (fits == Fits::Bars && matches!(spec.id, Head | Thorax))
    };
    let take = bindings.take;
    calibration.match_walking(bindings, manual)?;
    let (clock, first, last, count) = point_clock(take)?;
    let mut cursors = Vec::new();
    let mut indices = HashMap::new();
    let mut bind = |tracking: &[(TrackingPoint, V)], optional: bool| -> Result<Vec<(MotionPoint, V)>, String> {
        let mut points = Vec::with_capacity(tracking.len());
        for &(role, local) in tracking {
            let point = match role {
                Marker(role) => {
                    let track = match bindings.get(role) {
                        Binding::Track(track) => track,
                        // Bars can still use the other three unambiguous upper markers.
                        Binding::Ambiguous if optional => continue,
                        Binding::Ambiguous if calibration.inputs.markers.get(role).is_none() => {
                            return Err(bindings
                                .reason(role, &calibration.inputs.markers)
                                .expect("ambiguous slot"));
                        }
                        _ => continue,
                    };
                    let index = *indices.entry(role).or_insert_with(|| {
                        cursors.push(Cursor::new(track));
                        cursors.len() - 1
                    });
                    MotionPoint::Marker(index)
                }
                Hip(side) => MotionPoint::Landmark(Pelvis, V(calibration.hip_local(side)?)),
                Distal(id) => {
                    let geometry = &calibration.segment(id)?.geometry;
                    MotionPoint::Landmark(id, geometry.pose.local(geometry.distal))
                }
            };
            points.push((point, local));
        }
        Ok(points)
    };
    let mut motion_points: [Vec<(MotionPoint, V)>; SEGMENT_COUNT] =
        std::array::from_fn(|_| Vec::new());
    for spec in PROFILE.into_iter().filter(fitted) {
        if let Ok(calibrated) = calibration.segment(spec.id) {
            let optional = fits == Fits::Bars && matches!(spec.id, Head | Thorax);
            motion_points[spec.id as usize] = bind(&calibrated.tracking, optional)?;
        }
    }
    let mut angle_points = Vec::with_capacity(calibration.angle_legs.len());
    for (side, calibrated) in Side::ALL.into_iter().zip(&calibration.angle_legs) {
        if let Ok(calibrated) = calibrated {
            let mut laterals = [None; 2];
            for joint in Joint::ALL {
                let lateral = Marker(joint.lateral_marker(side));
                laterals[joint as usize] = bind(&[(lateral, V::default())], false)?.pop();
            }
            angle_points.push((side, bind(&calibrated.foot, false)?, laterals));
        }
    }
    // Every role is bound once, so there are fewer cursors than bits.
    let mut angle_markers = AngleMarkers {
        names: cursors.iter().map(|cursor| cursor.track.name.clone()).collect(),
        used: [0; SEGMENT_COUNT],
        seen: Vec::new(),
    };
    angle_markers.used[Pelvis as usize] = marker_bits(&motion_points[Pelvis as usize]);
    for (side, foot, laterals) in &angle_points {
        let [knee, ankle] = laterals.map(|point| marker_bits(point.as_slice()));
        let l = leg(*side);
        angle_markers.used[l.thigh as usize] = knee;
        angle_markers.used[l.shank as usize] = knee | ankle;
        angle_markers.used[angle_legs::foot(*side) as usize] = marker_bits(foot);
    }
    let typed_laterals = Side::ALL.map(|side| {
        Joint::ALL.map(|joint| {
            if calibration.medial_source(side, joint) == Ok(MedialSource::TypedWidth) {
                bindings.get(joint.lateral_marker(side)).track().cloned()
            } else {
                None
            }
        })
    });
    let (mut frames, mut angle_frames, mut joints) = (Vec::new(), Vec::new(), Vec::new());
    for poses in [&mut frames, &mut angle_frames] {
        poses
            .try_reserve_exact(count)
            .map_err(|_| "Cannot allocate walking segment poses.")?;
    }
    joints
        .try_reserve_exact(count)
        .map_err(|_| "Cannot allocate walking joint centers.")?;
    angle_markers
        .seen
        .try_reserve_exact(count)
        .map_err(|_| "Cannot allocate walking marker frames.")?;
    let mut current = vec![None; cursors.len()];
    let mut local = Vec::with_capacity(4);
    let mut observed = Vec::with_capacity(4);
    for frame in first..=last {
        if cancelled() {
            return Err("Tracking was cancelled.".into());
        }
        let mut seen = 0;
        for (index, (value, cursor)) in current.iter_mut().zip(&mut cursors).enumerate() {
            *value = cursor.at(frame);
            seen |= u64::from(value.is_some()) << index;
        }
        angle_markers.seen.push(seen);
        let mut poses: [Option<Pose>; SEGMENT_COUNT] = [None; SEGMENT_COUNT];
        for spec in PROFILE.into_iter().filter(fitted) {
            collect_tracking(
                &motion_points[spec.id as usize],
                &current,
                &poses,
                &mut local,
                &mut observed,
            );
            poses[spec.id as usize] = fit(&local, &observed);
        }
        let mut angle_poses = [None; SEGMENT_COUNT];
        angle_poses[Pelvis as usize] = poses[Pelvis as usize];
        let mut lateral_points = [[None; 2]; 2];
        for (side, foot, laterals) in &angle_points {
            collect_tracking(foot, &current, &poses, &mut local, &mut observed);
            angle_poses[angle_legs::foot(*side) as usize] = fit(&local, &observed);
            lateral_points[*side as usize] = laterals.map(|point| match point {
                Some((MotionPoint::Marker(cursor), _)) => current[cursor],
                _ => None,
            });
        }
        frames.push(poses);
        angle_frames.push(angle_poses);
        joints.push(lateral_points);
    }
    let mut tracked = TrackedModel {
        clock,
        calibration,
        frames,
        angle_frames,
        joints,
        angle_markers,
        extra_report: extras::ExtraReport::default(),
        typed_laterals,
    };
    angle_legs::follow(&mut tracked, cancelled)?;
    if fits != Fits::Everything {
        return Ok(tracked);
    }
    let (report, assigned) = extras::associate(&tracked, bindings);
    tracked.extra_report = report;
    extras::refit(&mut tracked, assigned, &mut cursors, &motion_points, first);
    Ok(tracked)
}

fn collect_tracking(
    points: &[(MotionPoint, V)],
    current: &[Option<V>],
    poses: &[Option<Pose>; SEGMENT_COUNT],
    local: &mut Vec<V>,
    observed: &mut Vec<V>,
) {
    local.clear();
    observed.clear();
    for &(point, position) in points {
        let point = match point {
            MotionPoint::Marker(i) => current[i],
            MotionPoint::Landmark(parent, offset) => {
                poses[parent as usize].map(|p| V(p.transform(offset.0)))
            }
        };
        if let Some(point) = point {
            local.push(position);
            observed.push(point);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
