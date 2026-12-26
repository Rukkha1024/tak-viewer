//! Model center of mass and related point-rate biomechanics products.

use super::derivative::central_difference_f64;
use super::inputs::{SampleClock, Series};
use super::model::{lab_to_tak, Joint, SegmentId, Side, TrackedModel, PROFILE};
use super::registry::{ComputeKey, ModelProduct, VariableSpec, VARIABLES};

const MISSING: [f64; 3] = [f64::NAN; 3];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointOwner {
    Model,
    Segment(SegmentId),
    Medial(Side, Joint),
}

#[derive(Clone, Debug)]
pub struct PointSeries {
    /// C3D LAB positions or vectors, in double precision for reference comparisons.
    /// Each missing row is three NaNs. The TAK series carries the shared clock.
    pub reference_lab: Vec<[f64; 3]>,
    pub tak: Series,
}

#[derive(Clone, Debug)]
pub struct PointVariable {
    pub spec: &'static VariableSpec,
    pub owner: PointOwner,
    /// An error gives the missing calibration reason. Within a series, invalid rows are gaps.
    pub series: Result<PointSeries, String>,
}

fn point_series(clock: SampleClock, mut reference_lab: Vec<[f64; 3]>) -> PointSeries {
    let mut tak = Series::with_capacity(clock, 3, reference_lab.len());
    for values in &mut reference_lab {
        if !values.iter().all(|value| value.is_finite()) {
            *values = MISSING;
        }
        tak.push(&lab_to_tak(*values));
    }
    PointSeries { reference_lab, tak }
}

fn position(model: &TrackedModel<'_>) -> Vec<[f64; 3]> {
    let total = PROFILE
        .iter()
        .map(|segment| segment.mass_fraction)
        .sum::<f64>();
    (0..model.frame_count())
        .map(|index| {
            PROFILE
                .iter()
                .try_fold([0.; 3], |mut sum, segment| {
                    let centroid = model.centroid_lab(segment.id, index)?;
                    for (value, component) in sum.iter_mut().zip(centroid) {
                        *value += segment.mass_fraction * component;
                    }
                    Some(sum)
                })
                .map_or(MISSING, |sum| sum.map(|value| value / total))
        })
        .collect()
}

/// Compute registered products on the walking point clock. Use `spec.is_visible()`
/// when presenting results. Segment centroids are optional and medial points are internal.
pub fn compute(
    model: &TrackedModel<'_>,
    include_segment_centroids: bool,
) -> Result<Vec<PointVariable>, String> {
    use ModelProduct::*;
    let clock = model.clock;
    let ready = match model.calibration.whole_body_unavailable() {
        Some(reason) => Err(reason),
        None => PROFILE
            .iter()
            .try_for_each(|seg| model.calibration.segment_ready(seg.id)),
    };
    let mut arrays = if ready.is_ok() {
        let position = position(model);
        let velocity = central_difference_f64(&position, clock.rate_hz, true)?;
        let acceleration = central_difference_f64(&velocity, clock.rate_hz, false)?;
        [position, velocity, acceleration]
    } else {
        Default::default()
    };
    let mut variables = Vec::new();
    for spec in VARIABLES {
        let ComputeKey::Model(product) = spec.compute else {
            continue;
        };
        match product {
            Position | Velocity | Acceleration => {
                let index = match product {
                    Position => 0,
                    Velocity => 1,
                    _ => 2,
                };
                let series = ready
                    .map_err(String::from)
                    .map(|()| point_series(clock, std::mem::take(&mut arrays[index])));
                variables.push(PointVariable {
                    spec,
                    owner: PointOwner::Model,
                    series,
                });
            }
            SegmentCentroid if include_segment_centroids => {
                for segment in PROFILE {
                    let id = segment.id;
                    let series = model
                        .calibration
                        .segment_ready(id)
                        .map_err(String::from)
                        .map(|()| {
                            point_series(
                                clock,
                                (0..model.frame_count())
                                    .map(|index| model.centroid_lab(id, index).unwrap_or(MISSING))
                                    .collect(),
                            )
                        });
                    variables.push(PointVariable {
                        spec,
                        owner: PointOwner::Segment(id),
                        series,
                    });
                }
            }
            SegmentCentroid => {}
            VirtualMedial => {
                for side in Side::ALL {
                    for joint in Joint::ALL {
                        let series = model
                            .calibration
                            .medial_source(side, joint)
                            .map_err(String::from)
                            .map(|_| {
                                point_series(
                                    clock,
                                    (0..model.frame_count())
                                        .map(|index| {
                                            model
                                                .virtual_medial_lab(side, joint, index)
                                                .unwrap_or(MISSING)
                                        })
                                        .collect(),
                                )
                            });
                        variables.push(PointVariable {
                            spec,
                            owner: PointOwner::Medial(side, joint),
                            series,
                        });
                    }
                }
            }
        }
    }
    Ok(variables)
}
