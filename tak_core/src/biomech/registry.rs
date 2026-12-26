//! Inventory for discovery and compute dispatch.

use super::model::{SegmentId, Side};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VariableGroup {
    CenterOfMass,
    SegmentCentroid,
    VirtualMedial,
    CenterOfPressure,
    JointAngle,
    JointCenter,
    SegmentPose,
    GroundReactionForce,
    FreeMoment,
}

impl VariableGroup {
    /// Stable machine name used in command output and `--vars GROUP`.
    /// Adding a group means adding its row here, next to the enum.
    pub const fn id(self) -> &'static str {
        match self {
            Self::CenterOfMass => "center_of_mass",
            Self::SegmentCentroid => "segment_centroid",
            Self::VirtualMedial => "virtual_medial",
            Self::CenterOfPressure => "center_of_pressure",
            Self::JointAngle => "joint_angle",
            Self::JointCenter => "joint_center",
            Self::SegmentPose => "segment_pose",
            Self::GroundReactionForce => "ground_reaction_force",
            Self::FreeMoment => "free_moment",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Requirements {
    pub forceplate: bool,
    pub static_trial: bool,
    pub model: bool,
    pub body_mass: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlateScope {
    PerPlate,
    Combined,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlateProduct {
    CopLab,
    CopFloor,
    Force,
    FreeMoment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComputeKey {
    Plate(PlateScope, PlateProduct),
    Model(ModelProduct),
    Angle(Side, AngleJoint),
    JointCenter,
    SegmentPose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AngleJoint {
    Hip,
    Knee,
    Ankle,
}

impl AngleJoint {
    pub(super) const ALL: [Self; 3] = [Self::Hip, Self::Knee, Self::Ankle];

    pub(super) fn segments(self, side: Side) -> (SegmentId, SegmentId) {
        use SegmentId::*;
        let [thigh, shank, foot] = match side {
            Side::Left => [LeftThigh, LeftShank, LeftFoot],
            Side::Right => [RightThigh, RightShank, RightFoot],
        };
        match self {
            Self::Hip => (thigh, Pelvis),
            Self::Knee => (shank, thigh),
            Self::Ankle => (foot, shank),
        }
    }

    pub(super) fn component_signs(self, side: Side) -> [i8; 3] {
        // The model axes give negative raw X when the shank flexes at the knee.
        // Hip flexion and ankle dorsiflexion already increase raw X.
        let x = if self == Self::Knee { -1 } else { 1 };
        let yz = side.sign() as i8;
        [x, yz, yz]
    }
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct AngleDefinition {
    pub moving_segment: SegmentId,
    pub reference_segment: SegmentId,
    pub decomposition_order: &'static str,
    pub component_signs: [i8; 3],
    pub joint_center_id: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelProduct {
    Position,
    Velocity,
    Acceleration,
    SegmentCentroid,
    VirtualMedial,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VariableSpec {
    pub id: &'static str,
    pub group: VariableGroup,
    pub label: &'static str,
    pub unit: &'static str,
    pub components: &'static [&'static str],
    pub requires: Requirements,
    pub compute: ComputeKey,
}

impl VariableSpec {
    /// A viewer can discover variables through this inventory and hide dependencies.
    pub fn is_visible(self) -> bool {
        self.compute != ComputeKey::Model(ModelProduct::VirtualMedial)
    }

    pub fn angle_definition(self) -> Option<AngleDefinition> {
        let ComputeKey::Angle(side, joint) = self.compute else {
            return None;
        };
        let (moving_segment, reference_segment) = joint.segments(side);
        Some(AngleDefinition {
            moving_segment,
            reference_segment,
            decomposition_order: "Rx·Ry·Rz",
            component_signs: joint.component_signs(side),
            joint_center_id: self.id.strip_prefix("joint.").expect("registered angle ID"),
        })
    }

    pub fn component_units(self) -> Option<&'static [&'static str]> {
        (self.compute == ComputeKey::SegmentPose).then_some(POSE_UNITS)
    }
}

const PLATE: Requirements = Requirements {
    forceplate: true,
    static_trial: false,
    model: false,
    body_mass: false,
};
const MODEL: Requirements = Requirements {
    forceplate: false,
    static_trial: true,
    model: true,
    body_mass: false,
};
const XYZ: &[&str] = &["X", "Y", "Z"];
const POSE_COMPONENTS: &[&str] = &[
    "origin_X",
    "origin_Y",
    "origin_Z",
    "axis_X_X",
    "axis_X_Y",
    "axis_X_Z",
    "axis_Y_X",
    "axis_Y_Y",
    "axis_Y_Z",
    "axis_Z_X",
    "axis_Z_Y",
    "axis_Z_Z",
    "proximal_X",
    "proximal_Y",
    "proximal_Z",
    "distal_X",
    "distal_Y",
    "distal_Z",
];
const POSE_UNITS: &[&str] = &[
    "m", "m", "m", "1", "1", "1", "1", "1", "1", "1", "1", "1", "m", "m", "m", "m", "m", "m",
];

const fn angle(
    id: &'static str,
    label: &'static str,
    side: Side,
    joint: AngleJoint,
) -> VariableSpec {
    VariableSpec {
        id,
        group: VariableGroup::JointAngle,
        label,
        unit: "deg",
        components: XYZ,
        requires: MODEL,
        compute: ComputeKey::Angle(side, joint),
    }
}

pub static VARIABLES: &[VariableSpec] = &[
    VariableSpec {
        id: "plate.cop.lab",
        group: VariableGroup::CenterOfPressure,
        label: "Plate center of pressure",
        unit: "m",
        components: &["X", "Y", "Z"],
        requires: PLATE,
        compute: ComputeKey::Plate(PlateScope::PerPlate, PlateProduct::CopLab),
    },
    VariableSpec {
        id: "plate.cop.floor",
        group: VariableGroup::CenterOfPressure,
        label: "Plate center of pressure on the floor",
        unit: "m",
        components: &["x", "y"],
        requires: PLATE,
        compute: ComputeKey::Plate(PlateScope::PerPlate, PlateProduct::CopFloor),
    },
    VariableSpec {
        id: "plate.grf",
        group: VariableGroup::GroundReactionForce,
        label: "Plate ground reaction force",
        unit: "N",
        components: &["Fx", "Fy", "Fz"],
        requires: PLATE,
        compute: ComputeKey::Plate(PlateScope::PerPlate, PlateProduct::Force),
    },
    VariableSpec {
        id: "plate.free_moment",
        group: VariableGroup::FreeMoment,
        label: "Plate free moment",
        unit: "N·m",
        components: &["Mx", "My", "Mz"],
        requires: PLATE,
        compute: ComputeKey::Plate(PlateScope::PerPlate, PlateProduct::FreeMoment),
    },
    VariableSpec {
        id: "combined.cop.lab",
        group: VariableGroup::CenterOfPressure,
        label: "Combined center of pressure",
        unit: "m",
        components: &["X", "Y", "Z"],
        requires: PLATE,
        compute: ComputeKey::Plate(PlateScope::Combined, PlateProduct::CopLab),
    },
    VariableSpec {
        id: "combined.cop.floor",
        group: VariableGroup::CenterOfPressure,
        label: "Combined center of pressure on the floor",
        unit: "m",
        components: &["x", "y"],
        requires: PLATE,
        compute: ComputeKey::Plate(PlateScope::Combined, PlateProduct::CopFloor),
    },
    VariableSpec {
        id: "combined.grf",
        group: VariableGroup::GroundReactionForce,
        label: "Combined ground reaction force",
        unit: "N",
        components: &["Fx", "Fy", "Fz"],
        requires: PLATE,
        compute: ComputeKey::Plate(PlateScope::Combined, PlateProduct::Force),
    },
    VariableSpec {
        id: "combined.free_moment",
        group: VariableGroup::FreeMoment,
        label: "Combined free moment",
        unit: "N·m",
        components: &["Mx", "My", "Mz"],
        requires: PLATE,
        compute: ComputeKey::Plate(PlateScope::Combined, PlateProduct::FreeMoment),
    },
    VariableSpec {
        id: "model.com.position",
        group: VariableGroup::CenterOfMass,
        label: "Center of mass",
        unit: "m",
        components: XYZ,
        requires: MODEL,
        compute: ComputeKey::Model(ModelProduct::Position),
    },
    VariableSpec {
        id: "model.com.velocity",
        group: VariableGroup::CenterOfMass,
        label: "Center of mass velocity",
        unit: "m/s",
        components: XYZ,
        requires: MODEL,
        compute: ComputeKey::Model(ModelProduct::Velocity),
    },
    VariableSpec {
        id: "model.com.acceleration",
        group: VariableGroup::CenterOfMass,
        label: "Center of mass acceleration",
        unit: "m/s²",
        components: XYZ,
        requires: MODEL,
        compute: ComputeKey::Model(ModelProduct::Acceleration),
    },
    VariableSpec {
        id: "model.segment.centroid",
        group: VariableGroup::SegmentCentroid,
        label: "Segment center of mass",
        unit: "m",
        components: XYZ,
        requires: MODEL,
        compute: ComputeKey::Model(ModelProduct::SegmentCentroid),
    },
    VariableSpec {
        id: "model.joint.medial",
        group: VariableGroup::VirtualMedial,
        label: "Virtual medial point",
        unit: "m",
        components: XYZ,
        requires: MODEL,
        compute: ComputeKey::Model(ModelProduct::VirtualMedial),
    },
    angle(
        "joint.hip.left",
        "Left hip angle",
        Side::Left,
        AngleJoint::Hip,
    ),
    angle(
        "joint.hip.right",
        "Right hip angle",
        Side::Right,
        AngleJoint::Hip,
    ),
    angle(
        "joint.knee.left",
        "Left knee angle",
        Side::Left,
        AngleJoint::Knee,
    ),
    angle(
        "joint.knee.right",
        "Right knee angle",
        Side::Right,
        AngleJoint::Knee,
    ),
    angle(
        "joint.ankle.left",
        "Left ankle angle",
        Side::Left,
        AngleJoint::Ankle,
    ),
    angle(
        "joint.ankle.right",
        "Right ankle angle",
        Side::Right,
        AngleJoint::Ankle,
    ),
    VariableSpec {
        id: "model.joint.center",
        group: VariableGroup::JointCenter,
        label: "Joint center",
        unit: "m",
        components: XYZ,
        requires: MODEL,
        compute: ComputeKey::JointCenter,
    },
    VariableSpec {
        id: "model.segment.pose",
        group: VariableGroup::SegmentPose,
        label: "Segment pose",
        unit: "mixed",
        components: POSE_COMPONENTS,
        requires: MODEL,
        compute: ComputeKey::SegmentPose,
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn registered_ids_are_unique_and_have_component_names() {
        let ids: HashSet<_> = VARIABLES.iter().map(|spec| spec.id).collect();
        assert_eq!(ids.len(), VARIABLES.len());
        for spec in VARIABLES {
            match spec.compute {
                ComputeKey::Plate(_, product) => {
                    assert_eq!(
                        spec.components.len(),
                        if product == PlateProduct::CopFloor {
                            2
                        } else {
                            3
                        }
                    );
                    assert_eq!(spec.requires, PLATE);
                    assert!(spec.is_visible());
                }
                ComputeKey::Model(product) => {
                    assert_eq!(spec.components, XYZ);
                    assert_eq!(spec.requires, MODEL);
                    assert_eq!(spec.is_visible(), product != ModelProduct::VirtualMedial);
                }
                ComputeKey::Angle(_, _) => {
                    assert_eq!(spec.components, XYZ);
                    assert_eq!(spec.unit, "deg");
                    assert_eq!(spec.requires, MODEL);
                    assert!(spec.is_visible());
                }
                ComputeKey::JointCenter => {
                    assert_eq!(spec.components, XYZ);
                    assert_eq!(spec.unit, "m");
                    assert!(spec.is_visible());
                }
                ComputeKey::SegmentPose => {
                    assert_eq!(spec.components.len(), 18);
                    assert_eq!(spec.component_units().unwrap().len(), 18);
                    assert!(spec.is_visible());
                }
            }
        }
    }
}
