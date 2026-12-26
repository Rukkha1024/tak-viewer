//! Joint angles for the viewer's graphs, from a walking take and the calibration of its static.
//! The caller keeps the calibration, so an edit repeats only tracking and angles.

use std::borrow::Cow;

use crate::tak::{Take, Uid};
use crate::view_data::detect_unit_scale;

use super::inputs::{BiomechInputs, Series};
use super::model::{ModelCalibration, WalkingMarkers};
use super::registry::ComputeKey;
use super::{angles, display_com};

/// Why there are no angles. Each has one short text in the viewer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    NoSkeleton,
    MultipleSkeletons,
    /// The static has no Skeleton that fits the walking one.
    StaticSkeleton,
    /// The static is of another person or day.
    StaticMismatch,
    /// The static lacks a marker of the pelvis or of this leg.
    StaticMarkers,
    /// No frame shows every marker of this joint.
    NeverComplete,
    /// The walking markers cannot be followed, for example two tracks with one label.
    Markers,
}

/// A static calibrated for one Skeleton of one walking take.
pub struct Calibration(ModelCalibration);

/// X, Y and Z in degrees with the signs of the registry, on the walking take's frames.
/// `[side][joint]`: left, right and hip, knee, ankle.
pub struct DisplayAngles {
    pub joints: [[Result<Series, Unavailable>; 3]; 2],
}

/// `scale` maps the stored walking coordinates to metres, as the viewer shows them.
pub fn calibrate(walking: &Take, selected: Option<Uid>, scale: f32, still: &Take) -> Result<Calibration, Unavailable> {
    let inputs = inputs(walking, selected)?;
    let (walking, still) = (metres(walking, scale), metres(still, detect_unit_scale(still)));
    let walking = WalkingMarkers::new(&walking, &inputs);
    if walking.profile_reason().is_some() {
        return Err(Unavailable::NoSkeleton);
    }
    let calibration = walking.calibrate_static(&still, Default::default()).map_err(|_| Unavailable::StaticSkeleton)?;
    walking.match_static(&calibration).map_err(|_| Unavailable::StaticMismatch)?;
    Ok(Calibration(calibration))
}

/// Whether the walking take has a Skeleton to follow at all. Without one no static helps.
pub fn usable(take: &Take, selected: Option<Uid>) -> Result<(), Unavailable> {
    let inputs = inputs(take, selected)?;
    match WalkingMarkers::new(take, &inputs).profile_reason() {
        Some(_) => Err(Unavailable::NoSkeleton),
        None => Ok(()),
    }
}

fn inputs(take: &Take, selected: Option<Uid>) -> Result<BiomechInputs, Unavailable> {
    let skeleton = display_com::requested_skeleton(take, selected).map_err(|reason| match reason {
        display_com::Unavailable::MultipleSkeletons => Unavailable::MultipleSkeletons,
        _ => Unavailable::NoSkeleton,
    })?;
    Ok(BiomechInputs { skeleton, ..Default::default() })
}

/// The rigid fits compare lengths of two takes, so both have to be in metres.
fn metres(take: &Take, scale: f32) -> Cow<'_, Take> {
    if scale == 1.0 {
        return Cow::Borrowed(take);
    }
    let mut take = take.clone();
    for track in &mut take.trajectories {
        track.xyz = track.xyz.iter().map(|xyz| xyz.map(|value| value * scale)).collect::<Vec<_>>().into();
    }
    Cow::Owned(take)
}

/// `None`: cancelled.
pub fn display_angles(
    take: &Take,
    selected: Option<Uid>,
    scale: f32,
    calibration: &Calibration,
    cancelled: &dyn Fn() -> bool,
) -> Option<Result<DisplayAngles, Unavailable>> {
    let inputs = match inputs(take, selected) {
        Ok(inputs) => inputs,
        Err(reason) => return Some(Err(reason)),
    };
    let take = metres(take, scale);
    let model = match WalkingMarkers::new(&take, &inputs).track_angles(&calibration.0, cancelled) {
        Ok(model) => model,
        Err(_) if cancelled() => return None,
        Err(_) => return Some(Err(Unavailable::Markers)),
    };
    let mut joints = [const { [const { Err(Unavailable::StaticMarkers) }; 3] }; 2];
    for variable in angles::compute_with_geometry(&model, &[]).angles {
        let ComputeKey::Angle(side, joint) = variable.spec.compute else { continue };
        joints[side as usize][joint as usize] = match variable.series {
            Ok(series) if series.public.valid.contains(&true) => Ok(series.public),
            Ok(_) => Err(Unavailable::NeverComplete),
            Err(_) => Err(Unavailable::StaticMarkers),
        };
    }
    (!cancelled()).then_some(Ok(DisplayAngles { joints }))
}

#[cfg(test)]
mod tests;
