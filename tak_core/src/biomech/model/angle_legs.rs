//! Leg frames for joint angles, joint centers and exported poses, from the official set only.
//!
//! The set has one marker at each knee and ankle, on the outside, so nothing in it measures how
//! the thigh and the shank turn about their long axis. THI and TIB sit on skin that slides around
//! the bone and have no part here. The side axis of both is the middle of two directions that are
//! seen: the pelvis line, and the same line of the static carried on by the foot. The joint
//! centers lie inward of KNE and ANK along it. X (bend) comes out well, Y and Z rest on this
//! assumption. The COM profile in the parent module keeps the approved gait template.

use super::geometry::{along, noncollinear, V};
use super::{
    leg, Joint, ModelCalibration, Pose, SegmentId, Side, StaticMarkers, TrackedModel, TrackingPoint,
};
use SegmentId::{LeftFoot, Pelvis, RightFoot};

/// Half a usual knee and ankle width with markers. X hardly depends on it, because a wider joint
/// moves its center along the axis it bends about.
const INWARD_M: [f64; 2] = [0.070, 0.050];

/// Cosine of 60 degrees. A foot whose side axis lies further off the pelvis line than any leg
/// turns has a wrong marker, in lab takes mostly ANK on the inner ankle.
const FOOT_LIMIT: f64 = 0.5;

pub(super) struct AngleLeg {
    /// The pelvis line of the static in the axes of the pelvis and of the foot.
    side_in_pelvis: V,
    side_in_foot: V,
    /// ANK, HEE and TOE in the axes of the static shank. So the static ankle reads zero.
    pub foot: Vec<(TrackingPoint, V)>,
    /// Ankle center in the same axes.
    pub ankle_in_foot: V,
}

pub(super) type AngleLegs = [Result<AngleLeg, String>; 2];

/// One value per frame, `None` where nothing tells it.
type Column = Vec<Option<V>>;

pub(super) const fn foot(side: Side) -> SegmentId {
    match side {
        Side::Left => LeftFoot,
        Side::Right => RightFoot,
    }
}

fn center(lateral: V, joint: Joint, side: Side, right: V) -> V {
    lateral - right * (side.sign() * INWARD_M[joint as usize])
}

pub(super) fn calibrate(model: &ModelCalibration, markers: &StaticMarkers<'_>) -> AngleLegs {
    Side::ALL.map(|side| {
        calibrate_leg(side, model, markers).map_err(|reason| format!("{side:?} leg: {reason}"))
    })
}

fn calibrate_leg(
    side: Side,
    model: &ModelCalibration,
    markers: &StaticMarkers<'_>,
) -> Result<AngleLeg, String> {
    let pelvis = model.segment(Pelvis)?.geometry.pose;
    let right = V(pelvis.axes_lab[0]);
    let [knee, ankle] = Joint::ALL.map(|joint| {
        let lateral = markers.point(joint.lateral_marker(side))?;
        Ok::<_, String>(center(lateral, joint, side, right))
    });
    let (knee, ankle) = (knee?, ankle?);
    let shank = along(knee, ankle, right).ok_or("Degenerate static angle geometry.")?;
    let l = leg(side);
    let foot = [l.ankle, l.heel, l.toe]
        .into_iter()
        .map(|role| {
            Ok((
                TrackingPoint::Marker(role),
                shank.local(markers.point(role)?),
            ))
        })
        .collect::<Result<Vec<_>, String>>()?;
    if !noncollinear(&foot.iter().map(|&(_, local)| local).collect::<Vec<_>>()) {
        return Err("Need three noncollinear static foot points.".into());
    }
    Ok(AngleLeg {
        side_in_pelvis: pelvis.local_direction(right),
        side_in_foot: shank.local_direction(right),
        foot,
        ankle_in_foot: shank.local(ankle),
    })
}

/// Thigh and shank frames from the tracked pelvis and feet. `joints` arrives with KNE and ANK and
/// leaves with the knee and ankle centers.
pub(super) fn follow(
    tracked: &mut TrackedModel<'_>,
    cancelled: &dyn Fn() -> bool,
) -> Result<(), String> {
    let calibration = tracked.calibration;
    for side in Side::ALL {
        let Ok(calibrated) = &calibration.angle_legs[side as usize] else {
            continue;
        };
        let l = leg(side);
        for (index, right) in side_axis(tracked, side, calibrated).into_iter().enumerate() {
            if cancelled() {
                return Err("Tracking was cancelled.".into());
            }
            let hip = tracked.hip_center_lab(side, index).map(V);
            let joints = &mut tracked.joints[index][side as usize];
            for joint in Joint::ALL {
                let place = &mut joints[joint as usize];
                *place = place
                    .zip(right)
                    .map(|(lateral, right)| center(lateral, joint, side, right));
            }
            let [knee, ankle] = *joints;
            let frame = |start: Option<V>, end: Option<V>| along(start?, end?, right?);
            let poses = &mut tracked.angle_frames[index];
            poses[l.thigh as usize] = frame(hip, knee);
            poses[l.shank as usize] = frame(knee, ankle);
        }
    }
    Ok(())
}

/// The rightward axis of thigh and shank on every frame that shows the pelvis or the foot. A foot
/// beyond `FOOT_LIMIT` counts as hidden here. The foot's own pose and the ankle keep it.
fn side_axis(tracked: &TrackedModel<'_>, side: Side, leg: &AngleLeg) -> Column {
    let around = [(Pelvis, leg.side_in_pelvis), (foot(side), leg.side_in_foot)];
    let seen: Column = (0..tracked.frame_count())
        .map(|index| {
            let [pelvis, foot] = around
                .map(|(segment, local)| Some(tracked.angle_pose(segment, index)?.direction(local)));
            let (pelvis, foot) = (pelvis?, foot?);
            (pelvis.dot(foot) >= FOOT_LIMIT).then_some(pelvis + foot)?.unit()
        })
        .collect();
    let mut axes = seen.clone();
    for (segment, still) in around {
        carry(&seen, &mut axes, still, |index| {
            tracked.angle_pose(segment, index)
        });
    }
    axes
}

/// Fill frames where the pelvis or the foot is hidden from the one that is seen. The axis keeps
/// its direction in the axes of that pose, and goes there in a straight line from where it was
/// last known to where it is known next. Before the first and after the last time it stays put.
/// Never known, it has the direction of the static. So no gap changes the method and no angle
/// steps, however long it is.
fn carry(seen: &Column, axes: &mut Column, still: V, around: impl Fn(usize) -> Option<Pose>) {
    let mut before: Option<(usize, V)> = None;
    let mut open = 0;
    for index in 0..=seen.len() {
        let after = match seen.get(index) {
            Some(axis) => {
                let Some((axis, pose)) = axis.and_then(|axis| Some((axis, around(index)?))) else {
                    continue;
                };
                Some((index, pose.local_direction(axis)))
            }
            None => None,
        };
        for (hidden, axis) in axes.iter_mut().enumerate().take(index).skip(open) {
            if axis.is_some() {
                continue;
            }
            let local = match (before, after) {
                (Some((a, from)), Some((b, to))) => {
                    from + (to - from) * ((hidden - a) as f64 / (b - a) as f64)
                }
                (Some((_, local)), None) | (None, Some((_, local))) => local,
                (None, None) => still,
            };
            *axis = around(hidden).and_then(|pose| pose.direction(local).unit());
        }
        before = after;
        open = index + 1;
    }
}
