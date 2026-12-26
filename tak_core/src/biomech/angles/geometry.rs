use super::{AngleVariable, METHOD};
use crate::biomech::inputs::{
    Provenance, RateSeries, SampleClock, Series, VariableOwner, VariableResult, VariableSeries,
};
use crate::biomech::model::{SegmentId, Side, TrackedModel};
use crate::biomech::registry::{AngleJoint, ComputeKey, VariableSpec, VARIABLES};

#[derive(Clone, Copy)]
enum Source {
    Center(Side, AngleJoint, &'static str),
    Segment(SegmentId),
}

impl Source {
    fn owner(self) -> VariableOwner {
        match self {
            Self::Center(_, _, id) => VariableOwner::JointCenter(id),
            Self::Segment(segment) => VariableOwner::Segment(segment),
        }
    }

    fn used_by(self, side: Side, joint: AngleJoint) -> bool {
        let (moving, reference) = joint.segments(side);
        match self.owner() {
            VariableOwner::Segment(segment) => segment == moving || segment == reference,
            _ => matches!(self, Self::Center(s, j, _) if s == side && j == joint),
        }
    }
}

fn sources(spec: &VariableSpec) -> Vec<Source> {
    match spec.compute {
        ComputeKey::JointCenter => VARIABLES
            .iter()
            .filter_map(|angle| {
                let ComputeKey::Angle(side, joint) = angle.compute else {
                    return None;
                };
                Some(Source::Center(
                    side,
                    joint,
                    angle.angle_definition()?.joint_center_id,
                ))
            })
            .collect(),
        ComputeKey::SegmentPose => std::iter::once(SegmentId::Pelvis)
            .chain(
                Side::ALL
                    .into_iter()
                    .flat_map(|side| AngleJoint::ALL.map(|joint| joint.segments(side).0)),
            )
            .map(Source::Segment)
            .collect(),
        _ => Vec::new(),
    }
}

fn selected_geometry<'a>(
    selected: &'a [&VariableSpec],
) -> impl Iterator<Item = &'static VariableSpec> + 'a {
    VARIABLES.iter().filter(|spec| {
        matches!(
            spec.compute,
            ComputeKey::JointCenter | ComputeKey::SegmentPose
        ) && selected.iter().any(|selected| selected.id == spec.id)
    })
}

fn result(
    spec: &'static VariableSpec,
    source: Source,
    series: Result<Series<f64>, String>,
) -> VariableResult<f64> {
    VariableResult {
        spec,
        owner: source.owner(),
        provenance: Provenance {
            method: METHOD,
            plates: [].into(),
        },
        series: series.map(|point| VariableSeries {
            reference: RateSeries::point_only(point),
            tak: None,
        }),
    }
}

pub(crate) fn unavailable_geometry(
    selected: &[&VariableSpec],
    reason: impl Fn(&VariableSpec) -> String,
) -> Vec<VariableResult<f64>> {
    selected_geometry(selected)
        .flat_map(|spec| {
            let reason = reason(spec);
            sources(spec)
                .into_iter()
                .map(move |source| result(spec, source, Err(reason.clone())))
        })
        .collect()
}

pub(super) fn angle_bit(side: Side, joint: AngleJoint) -> u8 {
    1 << (side as usize * AngleJoint::ALL.len() + joint as usize)
}

pub(super) struct Track {
    source: Source,
    consumers: u8,
    pub(super) result: VariableResult<f64>,
}

pub(super) fn tracks(
    selected: &[&VariableSpec],
    clock: SampleClock,
    count: usize,
    angles: &[(AngleVariable, Side, AngleJoint)],
) -> Vec<Track> {
    let mut tracks = Vec::new();
    for spec in selected_geometry(selected) {
        for source in sources(spec) {
            let mut consumers = 0;
            let mut reason = None;
            for (angle, side, joint) in angles {
                if source.used_by(*side, *joint) {
                    match &angle.series {
                        Ok(_) => consumers |= angle_bit(*side, *joint),
                        Err(error) => {
                            reason.get_or_insert(error);
                        }
                    }
                }
            }
            let series = if consumers == 0 {
                Err(reason.expect("geometry has an angle consumer").clone())
            } else {
                Ok(Series::with_capacity(clock, spec.components.len(), count))
            };
            tracks.push(Track {
                source,
                consumers,
                result: result(spec, source, series),
            });
        }
    }
    tracks
}

impl Track {
    pub(super) fn append(&mut self, model: &TrackedModel<'_>, index: usize, valid: u8) {
        let Ok(series) = &mut self.result.series else {
            return;
        };
        let series = &mut series.reference.point;
        let active = valid & self.consumers != 0;
        match self.source {
            Source::Center(side, joint, _) => {
                let center = if active {
                    match joint {
                        AngleJoint::Hip => model.hip_center_lab(side, index),
                        AngleJoint::Knee | AngleJoint::Ankle => {
                            model.angle_distal_lab(joint.segments(side).1, index)
                        }
                    }
                } else {
                    None
                };
                series.push_row(&center.unwrap_or([f64::NAN; 3]), f64::NAN);
            }
            Source::Segment(segment) => {
                let values = model
                    .angle_pose(segment, index)
                    .filter(|_| active)
                    .and_then(|pose| {
                        let [x, y, z] = pose.axes_lab;
                        let origin = pose.origin_lab;
                        let distal = model.angle_distal_lab(segment, index)?;
                        Some([origin, x, y, z, origin, distal])
                    });
                let missing = [f64::NAN; 18];
                series.push_row(
                    values
                        .as_ref()
                        .map_or(&missing[..], |row| row.as_flattened()),
                    f64::NAN,
                );
            }
        }
    }
}
