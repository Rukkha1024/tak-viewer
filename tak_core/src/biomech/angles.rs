//! Visual3D joint angles from the pelvis and the leg frames of the official marker set.

use super::inputs::{SampleClock, Series, VariableResult};
use super::model::geometry::V;
use super::model::{Side, TrackedModel};
use super::registry::{AngleJoint, ComputeKey, VariableSpec, VARIABLES};
use super::turn_speed::Collector;

mod geometry;
pub(crate) use geometry::unavailable_geometry;

pub const METHOD: &str = "visual3d/joint-angle-xyz/2342969/official-set-legs";

type Axes = [V; 3]; // X, Y, Z columns in LAB
pub(super) type Rotation = [[f64; 3]; 3]; // Rows of parent transpose times child
type Degrees = [f64; 3];

pub struct AngleVariable {
    pub spec: &'static VariableSpec,
    pub series: Result<AngleSeries, String>,
    pub missing: MissingMarkers,
}

/// The markers without which a joint has no angle, frame by frame. The calculation fills it where
/// it finds no angle.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MissingMarkers {
    /// First frame and track names of each stretch with the same missing markers, in frame order.
    pub stretches: Vec<(i64, Vec<String>)>,
}

impl MissingMarkers {
    /// Empty: the frame has an angle, or none for another reason. A binary search, so a long take
    /// costs a drawn frame a few comparisons.
    pub fn at(&self, frame: i64) -> &[String] {
        let next = self.stretches.partition_point(|(first, _)| *first <= frame);
        next.checked_sub(1).map_or(&[], |at| &self.stretches[at].1)
    }
}

pub struct AngleSeries {
    pub public: Series,
    pub raw: Series,
}

pub struct AngleOutput {
    pub angles: Vec<AngleVariable>,
    pub geometry: Vec<VariableResult<f64>>,
}

impl AngleSeries {
    fn new(clock: SampleClock, samples: usize) -> Self {
        Self {
            public: Series::with_capacity(clock, 3, samples),
            raw: Series::with_capacity(clock, 3, samples),
        }
    }
}

#[inline]
pub(super) fn relative_rotation(reference: Axes, moving: Axes) -> Rotation {
    reference.map(|axis| moving.map(|v| axis.dot(v)))
}

#[cfg(test)]
fn relative_degrees(reference: Axes, moving: Axes) -> Degrees {
    degrees(relative_rotation(reference, moving))
}

#[inline]
fn degrees(r: Rotation) -> Degrees {
    // CLI_anything calls scipy's intrinsic XYZ extraction on this relative rotation.
    let cos_y = r[0][0].hypot(r[0][1]);
    let y = r[0][2].atan2(cos_y);
    let (x, z) = if cos_y <= 1e-7 {
        // The equivalent singular representation retains X and sets Z to zero.
        (r[2][1].atan2(r[1][1]), 0.)
    } else {
        ((-r[1][2]).atan2(r[2][2]), (-r[0][1]).atan2(r[0][0]))
    };
    [x.to_degrees(), y.to_degrees(), z.to_degrees()]
}

fn public_signs(side: Side, joint: AngleJoint, mut values: Degrees) -> Degrees {
    for (value, sign) in values.iter_mut().zip(joint.component_signs(side)) {
        *value *= f64::from(sign);
    }
    values
}

fn append_angles(series: &mut AngleSeries, side: Side, joint: AngleJoint, raw: Option<Degrees>) {
    series
        .raw
        .push(&raw.map_or([f32::NAN; 3], |row| row.map(|v| v as f32)));
    append_public(&mut series.public, side, joint, raw);
}

#[inline]
fn append_public(series: &mut Series, side: Side, joint: AngleJoint, raw: Option<Degrees>) {
    series.push(&raw.map_or([f32::NAN; 3], |row| {
        public_signs(side, joint, row).map(|v| v as f32)
    }));
}

/// Use the complete model clock. Geometry and angles share the same angle poses.
pub(crate) fn compute_with_geometry(
    model: &TrackedModel<'_>,
    selected: &[&VariableSpec],
) -> AngleOutput {
    compute::<false>(model, selected, || false, None)
        .expect("uninterruptible angle calculation")
}

/// Display uses only signed curves. Leave the CLI's raw series unallocated.
pub(super) fn compute_display(
    model: &TrackedModel<'_>,
    cancelled: &dyn Fn() -> bool,
    speeds: Option<&mut Collector>,
) -> Option<AngleOutput> {
    compute::<true>(model, &[], cancelled, speeds)
}

/// Collect relative rotations alongside the curves only for Joint Bars.
fn compute<const DISPLAY: bool>(
    model: &TrackedModel<'_>,
    selected: &[&VariableSpec],
    cancelled: impl Fn() -> bool,
    mut speeds: Option<&mut Collector>,
) -> Option<AngleOutput> {
    let clock = model.clock;
    let count = model.frame_count();
    let mut outputs: Vec<_> = VARIABLES
        .iter()
        .filter_map(|spec| {
            let ComputeKey::Angle(side, joint) = spec.compute else {
                return None;
            };
            let (moving, reference) = joint.segments(side);
            let series = model
                .calibration
                .angle_segment_ready(reference)
                .and_then(|()| model.calibration.angle_segment_ready(moving))
                .map(|()| if DISPLAY {
                    AngleSeries {
                        public: Series::with_capacity(clock, 3, count),
                        raw: Series::with_capacity(clock, 3, 0),
                    }
                } else {
                    AngleSeries::new(clock, count)
                })
                .map_err(str::to_owned);
            Some((AngleVariable { spec, series, missing: MissingMarkers::default() }, side, joint))
        })
        .collect();
    let mut missing_before = vec![0; outputs.len()];
    let mut geometry = geometry::tracks(selected, clock, count, &outputs);
    for index in 0..count {
        if cancelled() {
            return None;
        }
        let mut valid = 0;
        if let Some(collector) = speeds.as_deref_mut() {
            collector.upper(model, index);
        }
        for ((output, side, joint), before) in outputs.iter_mut().zip(&mut missing_before) {
            if let Ok(series) = &mut output.series {
                let (moving, reference) = joint.segments(*side);
                let poses = model
                    .angle_pose(reference, index)
                    .zip(model.angle_pose(moving, index));
                let rotation = poses.map(|(reference, moving)| {
                    relative_rotation(reference.axes_lab.map(V), moving.axes_lab.map(V))
                });
                if let Some(collector) = speeds.as_deref_mut() {
                    collector.push(index, *side, *joint, rotation);
                }
                let missing = match rotation {
                    Some(_) => 0,
                    None => model.missing_markers(reference, index) | model.missing_markers(moving, index),
                };
                if missing != *before {
                    *before = missing;
                    let frame = clock.first_frame + index as i64;
                    output.missing.stretches.push((frame, model.marker_names(missing)));
                }
                let raw = rotation.map(degrees);
                if DISPLAY {
                    append_public(&mut series.public, *side, *joint, raw);
                } else {
                    append_angles(series, *side, *joint, raw);
                    if raw.is_some() {
                        valid |= geometry::angle_bit(*side, *joint);
                    }
                }
            }
        }
        if !DISPLAY {
            for track in &mut geometry {
                track.append(model, index, valid);
            }
        }
    }
    Some(AngleOutput {
        angles: outputs.into_iter().map(|(output, ..)| output).collect(),
        geometry: geometry.into_iter().map(|track| track.result).collect(),
    })
}

#[cfg(test)]
mod tests;
