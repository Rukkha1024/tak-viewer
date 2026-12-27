//! Static-only joint width and limb thickness deformation.

use super::{
    landmark::width_landmark,
    math::{M, V},
    Layer, Model, Pose, Vertex,
};
use std::collections::BTreeMap;

const WIDTHS: [(&str, &str, [f64; 2], &[&str]); 4] = [
    (
        "KNE",
        "thigh",
        [0.085, 0.075],
        &["thigh", "shin", "kneecap", "tract"],
    ),
    ("ANK", "shin", [0.075, 0.040], &["shin", "foot"]),
    (
        "ELB",
        "upper_arm",
        [0.070, 0.060],
        &["upper_arm", "forearm", "radius"],
    ),
    (
        "WRA",
        "radius",
        [0.055, 0.030],
        &["forearm", "radius", "hand"],
    ),
];
const THICKNESS: [(&str, &str, &str, usize, f64); 3] = [
    ("THI", "thigh", "shin", 0, 0.075),
    ("TIB", "shin", "foot", 0, 0.050),
    ("UPA", "upper_arm", "forearm", 2, 0.045),
];
const ELBOW_FLESH: f64 = 0.0045;
const SURFACE_OFFSET: f64 = 0.012;
const THICKNESS_LIMITS: (f64, f64) = (-0.008, 0.025);
const SIDES: [&str; 2] = ["_r", "_l"];

#[derive(Clone, Copy)]
struct CrossSection {
    center: V,
    across: V,
    width: f64,
}

struct JointBand {
    section: CrossSection,
    reach: [f64; 2],
    target: f64,
    thin: f64,
    joints: u128,
}

impl JointBand {
    fn apply(&self, v: &mut Vertex) {
        let p = V::from(v.position);
        let delta = p - self.section.center;
        let q = delta.dot(self.section.across);
        let up = delta.0[1] - q * self.section.across.0[1];
        let height = self.reach[usize::from(up <= 0.)];
        if up.abs() >= height || q.abs() >= 0.12 {
            return;
        }
        let share = influence(v, self.joints) * bump(up / height);
        if share == 0. {
            return;
        }
        let half = self.section.width * 0.5;
        let movement = share * (self.target / self.section.width - 1.) * q.clamp(-half, half);
        let over = q.signum() * ((q + movement).abs() - self.target * 0.5).max(0.);
        v.position = (p + self.section.across * (movement - share * self.thin * over)).f32();
    }
}

struct LimbBand {
    top: V,
    down: V,
    inverse_length_squared: f64,
    across: V,
    half: f64,
    joints: u128,
}

impl LimbBand {
    fn apply(&self, v: &mut Vertex, thickness: f64) {
        let share = influence(v, self.joints);
        if share == 0. {
            return;
        }
        let p = V::from(v.position);
        let delta = p - self.top;
        let u = delta.dot(self.down) * self.inverse_length_squared;
        if u <= 0. || u >= 1. {
            return;
        }
        let across = (delta - self.down * u).dot(self.across);
        let shift = share * thickness * bump(2. * u - 1.) * (across / self.half).clamp(-1., 1.);
        v.position = (p + self.across * shift).f32();
    }
}

fn bump(x: f64) -> f64 {
    (1. - x * x).powi(2)
}

fn joint(model: &Model, kind: &str, suffix: &str) -> Option<usize> {
    model.joints.iter().position(|joint| {
        joint
            .name
            .strip_suffix(suffix)
            .is_some_and(|name| name == kind)
    })
}

fn joint_mask(model: &Model, kinds: &[&str], suffix: &str) -> u128 {
    model.joints.iter().enumerate().fold(0, |mask, (i, joint)| {
        let Some(name) = joint.name.strip_suffix(suffix) else {
            return mask;
        };
        let name = name.split_once("_ease").map_or(name, |(base, _)| base);
        let base = name.split_once("_share").map_or(name, |(base, _)| base);
        if kinds.contains(&base) {
            mask | (1 << i)
        } else {
            mask
        }
    })
}

fn influence(vertex: &Vertex, joints: u128) -> f64 {
    vertex
        .joints
        .into_iter()
        .zip(vertex.weights)
        .filter(|&(j, _)| joints & (1 << j) != 0)
        .map(|(_, w)| f64::from(w))
        .sum()
}

fn cross_section(
    index: usize,
    side: usize,
    (outer, inner, _): (V, V, f64),
    rest: &[V],
    positions: &[V],
    scales: &[M],
) -> Option<CrossSection> {
    let at = |mut point: V| {
        if side == 1 {
            point.0[0] = -point.0[0];
        }
        scales[index] * (point - rest[index]) + positions[index]
    };
    let (outer, inner) = (at(outer), at(inner));
    let across = outer - inner;
    let width = across.norm();
    (width > 1e-9).then(|| CrossSection {
        center: (outer + inner) * 0.5,
        across: across / width,
        width,
    })
}

pub(super) struct WidthShape {
    limbs: [[Option<LimbBand>; 2]; 3],
}

/// The position changes match the prototype's rest-shape pass. Keep the already sized normals.
/// Widths are knee, ankle, elbow and wrist in metres. An unavailable rule skips that joint.
pub(super) fn apply_widths(
    model: &mut Model,
    rest: &[V],
    positions: &[V],
    scales: &[M],
    widths: [Option<f64>; 4],
) -> WidthShape {
    let scale = joint(model, "pelvis", "").map_or(1., |i| scales[i].0[1][1]);
    let sections: [[Option<CrossSection>; 2]; 4] = std::array::from_fn(|kind| {
        std::array::from_fn(|side| {
            let (marker, bone, ..) = WIDTHS[kind];
            let index = joint(model, bone, SIDES[side])?;
            cross_section(
                index,
                side,
                width_landmark(marker)?,
                rest,
                positions,
                scales,
            )
        })
    });
    for (kind, &(marker, bone, reach, parts)) in WIDTHS.iter().enumerate() {
        let Some(target) = widths[kind].filter(|&w| w.is_finite() && w > 0.) else {
            continue;
        };
        let thin = if marker == "ELB" {
            joint(model, bone, SIDES[0])
                .zip(width_landmark(marker))
                .map_or(0., |(right, (_, _, cover))| {
                    1. - (ELBOW_FLESH / (cover * scales[right].0[0][0]).max(1e-6)).min(1.)
                })
        } else {
            0.
        };
        for (side, suffix) in SIDES.into_iter().enumerate() {
            let Some(section) = sections[kind][side] else {
                continue;
            };
            let band = JointBand {
                section,
                reach: reach.map(|value| value * scale),
                target,
                thin,
                joints: joint_mask(model, parts, suffix),
            };
            for vertex in &mut model.vertices {
                band.apply(vertex);
            }
        }
    }
    let limbs = std::array::from_fn(|kind| {
        std::array::from_fn(|side| {
            let (_, upper, lower, section, half) = THICKNESS[kind];
            let suffix = SIDES[side];
            let top = positions[joint(model, upper, suffix)?];
            let down = positions[joint(model, lower, suffix)?] - top;
            let length_squared = down.dot(down);
            (length_squared > 1e-12).then_some(LimbBand {
                top,
                down,
                inverse_length_squared: 1. / length_squared,
                across: sections[section][side]?.across,
                half: half * scale,
                joints: joint_mask(model, &[upper], suffix),
            })
        })
    });
    WidthShape { limbs }
}

impl WidthShape {
    /// Measure rider marker height on the width-adjusted standing surface.
    pub(super) fn thickness_from_static(
        &self,
        model: &Model,
        pose: &Pose,
        markers: &BTreeMap<String, [f64; 3]>,
    ) -> [f64; 3] {
        let mut queries = Vec::new();
        for (kind, (marker, ..)) in THICKNESS.iter().enumerate() {
            let points = ["L", "R"].map(|side| markers.get(&format!("{side}{marker}")).copied());
            if let [Some(left), Some(right)] = points {
                let (left, right) = (V(left), V(right));
                if left.finite() && right.finite() {
                    queries.push((kind, SurfaceQuery::new(left), SurfaceQuery::new(right)));
                }
            }
        }
        let mut thickness = [0.; 3];
        if queries.is_empty() {
            return thickness;
        }
        let vertices: Vec<_> = model
            .vertices
            .iter()
            .map(|v| posed_vertex(v, pose))
            .collect();
        for tri in model.indices.chunks_exact(3) {
            let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| vertices[i as usize]);
            let (Some(a), Some(b), Some(c)) = (a, b, c) else {
                continue;
            };
            for (_, left, right) in &mut queries {
                left.include([a, b, c]);
                right.include([a, b, c]);
            }
        }
        for (kind, left, right) in queries {
            let average = (left.signed_distance() + right.signed_distance()) * 0.5;
            if average.is_finite() {
                let delta =
                    (average - SURFACE_OFFSET).clamp(THICKNESS_LIMITS.0, THICKNESS_LIMITS.1);
                // The prototype records thickness to one tenth of a millimetre.
                thickness[kind] = (delta * 10_000.).round_ties_even() / 10_000.;
            }
        }
        thickness
    }

    /// Apply thigh, shin and upper-arm thickness to muscle and connective layers only.
    pub(super) fn apply_thickness(&self, model: &mut Model, thickness: [f64; 3]) {
        let soft: Vec<_> = model
            .cells
            .iter()
            .map(|owner| {
                owner.is_some_and(|i| {
                    matches!(
                        model.structures[i].layer,
                        Layer::Muscles | Layer::Connective
                    )
                })
            })
            .collect();
        for (sides, amount) in self.limbs.iter().zip(thickness) {
            if amount == 0. {
                continue;
            }
            for band in sides.iter().flatten() {
                for vertex in &mut model.vertices {
                    if soft[vertex.structure as usize] {
                        band.apply(vertex, amount);
                    }
                }
            }
        }
    }
}

/// The position of one vertex with the same rest vertices and joint weights as the draw path.
pub(super) fn posed_vertex(vertex: &Vertex, pose: &Pose) -> Option<V> {
    let p = V::from(vertex.position);
    let mut position = V::ZERO;
    for (joint, weight) in vertex.joints.into_iter().zip(vertex.weights) {
        if weight <= 0. {
            continue;
        }
        let joint = usize::from(joint);
        if !*pose.visible.get(joint)? {
            return None;
        }
        let take = |[x, y, z, t]: [f32; 4]| V::from([x, y, z]).dot(p) + f64::from(t);
        position = position + V(pose.matrices[joint].map(take)) * f64::from(weight);
    }
    Some(position)
}

pub(super) fn nearest_on_triangle(point: V, [a, b, c]: [V; 3]) -> V {
    let (ab, ac) = (b - a, c - a);
    let normal = ab.cross(ac);
    let normal_squared = normal.dot(normal);
    if normal_squared > 1e-18 {
        let along_normal = (point - a).dot(normal) / normal_squared;
        let plane = point - normal * along_normal;
        let relative = plane - a;
        let v = relative.cross(ac).dot(normal);
        let w = ab.cross(relative).dot(normal);
        if v >= 0. && w >= 0. && v + w <= normal_squared {
            return plane;
        }
    }
    let mut nearest = a;
    let mut smallest = (a - point).dot(a - point);
    for (start, end) in [(a, b), (b, c), (c, a)] {
        let direction = end - start;
        let t =
            ((point - start).dot(direction) / direction.dot(direction).max(1e-18)).clamp(0., 1.);
        let candidate = start + direction * t;
        let delta = candidate - point;
        let distance = delta.dot(delta);
        if distance < smallest {
            nearest = candidate;
            smallest = distance;
        }
    }
    nearest
}

struct SurfaceQuery {
    point: V,
    distance_squared: f64,
    solid_angle: f64,
}

impl SurfaceQuery {
    fn new(point: V) -> Self {
        Self {
            point,
            distance_squared: f64::INFINITY,
            solid_angle: 0.,
        }
    }

    fn include(&mut self, triangle: [V; 3]) {
        let [a, b, c] = triangle.map(|v| v - self.point);
        let (la, lb, lc) = (a.norm(), b.norm(), c.norm());
        let numerator = a.dot(b.cross(c));
        let denominator = la * lb * lc + a.dot(b) * lc + b.dot(c) * la + c.dot(a) * lb;
        self.solid_angle += 2. * numerator.atan2(denominator);
        let lower_bound = (0..3)
            .map(|axis| {
                let lo = a.0[axis].min(b.0[axis]).min(c.0[axis]);
                let hi = a.0[axis].max(b.0[axis]).max(c.0[axis]);
                lo.max(-hi).max(0.).powi(2)
            })
            .sum::<f64>();
        if lower_bound <= self.distance_squared {
            let nearest = nearest_on_triangle(V::ZERO, [a, b, c]);
            self.distance_squared = self.distance_squared.min(nearest.dot(nearest));
        }
    }

    fn signed_distance(&self) -> f64 {
        let distance = self.distance_squared.sqrt();
        if self.solid_angle > 2. * std::f64::consts::PI {
            -distance
        } else {
            distance
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anatomy_width_moves_bone_edges_without_stretching_flesh() {
        let band = JointBand {
            section: CrossSection {
                center: V::ZERO,
                across: V([1., 0., 0.]),
                width: 0.08,
            },
            reach: [0.085, 0.075],
            target: 0.104,
            thin: 0.,
            joints: 1,
        };
        let mut vertex = Vertex {
            position: [0.06, 0., 0.],
            normal: [0., 0., 1.],
            structure: 0,
            open: 0.,
            seam: 0.,
            firm: 0.,
            part: 0,
            joints: [0; 4],
            weights: [1., 0., 0., 0.],
            inner_thigh: [0.; 2],
            level: 0.,
        };
        band.apply(&mut vertex);
        assert!((vertex.position[0] - 0.072).abs() < 1e-7);
        assert_eq!(vertex.normal, [0., 0., 1.]);
        vertex.position = [0.06, 0.085, 0.];
        band.apply(&mut vertex);
        assert_eq!(vertex.position, [0.06, 0.085, 0.]);
    }

    #[test]
    fn anatomy_surface_distance_handles_faces_edges_and_degenerate_triangles() {
        let a = V::ZERO;
        let b = V([1., 0., 0.]);
        let c = V([0., 1., 0.]);
        let project = |p| nearest_on_triangle(V(p), [a, b, c]).0;
        assert_eq!(project([0.25, 0.25, 5.]), [0.25, 0.25, 0.]);
        assert_eq!(project([0.75, 0.75, 5.]), [0.5, 0.5, 0.]);
        assert_eq!(
            nearest_on_triangle(V([0.5, 2., 0.]), [a, b, b]).0,
            [0.5, 0., 0.]
        );
    }
}
