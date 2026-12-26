//! Static sizing and marker-driven display pose. All lengths are in metres.
use super::{HelperJoint, Layer, Model, Pose, joint_width, landmark, math::*};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};

pub(super) const HEAD: [&str; 4] = ["LFHD", "RFHD", "LBHD", "RBHD"];

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Sample {
    pub markers: BTreeMap<String, [f64; 3]>,
    pub centres: BTreeMap<String, [f64; 3]>,
    /// Rotation matrices in row order, columns left/up/front.
    pub axes: BTreeMap<String, [[f64; 3]; 3]>,
}
#[derive(Clone, Default, Deserialize, Serialize)]
pub struct MarkerAttachment {
    pub local: [f64; 3],
}
#[derive(Clone, Default, Deserialize, Serialize)]
pub struct Skeleton {
    /// Motive local coordinates after parity correction (as in extract_people.py).
    pub markers: BTreeMap<String, MarkerAttachment>,
    pub offsets: BTreeMap<String, [f64; 3]>,
}
#[derive(Clone, Deserialize)]
struct AxisSpec {
    dof: Vec<(String, V)>,
    ease: Option<Ease>,
}
#[derive(Clone, Deserialize)]
struct Ease {
    of: String,
    share: f64,
}
#[derive(Clone, Deserialize)]
struct RigSpec {
    joints: BTreeMap<String, AxisSpec>,
    clavicle: V,
    fingers: BTreeMap<String, [f64; 4]>,
}

#[derive(Clone)]
struct World {
    r: Vec<M>,
    t: Vec<V>,
}
struct RibSamples {
    vertices: Vec<u32>,
    triangles: Vec<[usize; 3]>,
}
impl RibSamples {
    fn new(ribs: &[[u32; 3]]) -> Self {
        let mut vertices: Vec<_> = ribs.iter().flatten().copied().collect();
        vertices.sort_unstable();
        vertices.dedup();
        let triangles = ribs
            .iter()
            .map(|r| r.map(|v| vertices.binary_search(&v).unwrap()))
            .collect();
        Self {
            vertices,
            triangles,
        }
    }
}
#[derive(Clone)]
pub struct Fitted {
    pub pose: Pose,
    pub stretch: Vec<f32>,
    /// Signed relative path length changes, in percent. Missing or unsupported paths are None.
    pub stretch_percent: Vec<Option<f32>>,
    /// Joint positions and local turns for numeric comparison.
    pub places: Vec<[f64; 3]>,
    pub turns: Vec<[[f64; 3]; 3]>,
    pub head_beyond_neck_m: f64,
    seed: landmark::Seed,
}

/// Supporting points are selected on the immutable originals. A synthetic point
/// never becomes a donor. All three donors must be measured through both edges.
pub fn bridge(tracks: &[Vec<Option<[f64; 3]>>], max_gap: usize) -> Vec<Vec<Option<[f64; 3]>>> {
    let mut out = tracks.to_vec();
    let mut ranking = crate::geom::GapDonors::new(tracks.len());
    for (i, track) in tracks.iter().enumerate() {
        let mut f = 0;
        while f < track.len() {
            if track[f].is_some() {
                f += 1;
                continue;
            }
            let start = f;
            while f < track.len() && track[f].is_none() {
                f += 1;
            }
            let Some((a, b, donors)) = ranking.select(
                tracks,
                i,
                &(start..f),
                max_gap,
                |track, span| track.get(span).is_some_and(|x| x.iter().all(Option::is_some)),
                |x, y| (V(x.unwrap()) - V(y.unwrap())).norm(),
            ) else {
                continue;
            };
            if donors.len() < 3 {
                continue;
            }
            let (pa, pb) = (V(track[a].unwrap()), V(track[b].unwrap()));
            let centre = |k: usize| mean(donors.iter().map(|&j| V(tracks[j][k].unwrap())));
            let (oa, ob) = (pa - centre(a), pb - centre(b));
            for k in start..b {
                let t = (k - a) as f64 / (b - a) as f64;
                out[i][k] = Some((centre(k) + oa * (1. - t) + ob * t).0);
            }
        }
    }
    out
}

pub fn stretch_intensity(ratio: f64) -> f32 {
    ((ratio - 1.045) / (1.2 - 1.045)).clamp(0., 1.) as f32
}

pub struct Subject {
    pub model: Arc<Model>,
    pub lower_only: bool,
    pub low_pelvis: bool,
    pub wrong_order: Vec<(&'static str, &'static str)>,
    fit: landmark::Fit,
    spec: RigSpec,
    index: BTreeMap<String, usize>,
    rest: Vec<V>,
    scales: Vec<M>,
    positions: Vec<V>,
    helpers: Vec<Option<HelperJoint>>,
    ribs: Vec<RibSamples>,
    static_lengths: Vec<f64>,
    standing: Option<Fitted>,
}

impl Subject {
    pub fn new(
        model: Model,
        standing: Sample,
        _skeleton: Skeleton,
        mass: Option<f64>,
        _knee_width: Option<f64>,
        _ankle_width: Option<f64>,
        lower_only: bool,
    ) -> Result<Self, String> {
        let spec: RigSpec =
            serde_json::from_str(include_str!("../../assets/anatomy_calibration.json"))
                .map_err(|e| e.to_string())?;
        let index: BTreeMap<_, _> = model
            .joints
            .iter()
            .enumerate()
            .map(|(i, j)| (j.name.clone(), i))
            .collect();
        if !spec.joints.keys().all(|n| index.contains_key(n)) {
            return Err("해부 모델의 관절 정보가 부족해요.".into());
        }
        let fit = landmark::Fit::new(&model, standing, mass, lower_only, |joint, dof| {
            spec.joints
                .get(joint)?
                .dof
                .iter()
                .find(|(key, _)| key == dof)
                .map(|(_, axis)| *axis)
        })?;
        let rest: Vec<_> = model.joints.iter().map(|j| V::from(j.position)).collect();
        let helpers: Vec<_> = model
            .joints
            .iter()
            .map(|j| {
                j.helper.or_else(|| {
                    let ease = spec.joints.get(&j.name)?.ease.as_ref()?;
                    Some(HelperJoint {
                        source: index[&ease.of] as u16,
                        share: ease.share,
                    })
                })
            })
            .collect();
        let ribs = model
            .blades
            .iter()
            .map(|b| RibSamples::new(&b.ribs))
            .collect();
        let (mut scales, mut shifts) = fit.rig_scales(&model);
        for (j, helper) in helpers.iter().enumerate() {
            if let Some(h) = helper {
                let source = h.source as usize;
                let p = model.joints[source].parent.unwrap_or(h.source) as usize;
                scales[j] = scales[p] * (1. - h.share) + scales[source] * h.share;
                shifts[j] = shifts[source];
            }
        }
        let mut positions = rest.clone();
        for (j, joint) in model.joints.iter().enumerate() {
            if let Some(p) = joint.parent {
                let p = p as usize;
                positions[j] = positions[p] + scales[p] * (rest[j] - rest[p]);
            }
        }
        for (p, d) in positions.iter_mut().zip(shifts) {
            *p = *p + d;
        }
        let mut x = Self {
            model: Arc::new(model),
            lower_only,
            low_pelvis: fit.low_pelvis,
            wrong_order: fit.wrong_order.clone(),
            fit,
            spec,
            index,
            rest,
            scales,
            positions,
            helpers,
            ribs,
            static_lengths: vec![],
            standing: None,
        };
        let state = x.fit.standing_state();
        let (q, world, visible) = x.world(&state);
        x.bake_model();
        let uncorrected = Pose {
            matrices: x.matrices(&world),
            visible: visible.clone(),
        };
        let model = Arc::make_mut(&mut x.model);
        let width =
            joint_width::apply_widths(model, &x.rest, &x.positions, &x.scales, x.fit.widths());
        let thicker =
            width.thickness_from_static(model, &uncorrected, &x.fit.standing_sample().markers);
        width.apply_thickness(model, thicker);
        x.static_lengths = x.path_lengths(&q, &world, &visible);
        x.standing = Some(x.finish_pose(q, world, visible, state));
        Ok(x)
    }

    fn i(&self, name: &str) -> usize {
        self.index[name]
    }

    fn world(&self, state: &landmark::State) -> (Vec<M>, World, Vec<bool>) {
        let mut q = vec![M::ID; self.positions.len()];
        let mut visible = vec![false; self.positions.len()];
        for ((j, turn), show) in self
            .fit
            .rig_indices()
            .into_iter()
            .zip(landmark::local_turns(state))
            .zip(state.visible)
        {
            q[j] = turn;
            visible[j] = show;
        }
        for (s, sign) in [("r", 1.), ("l", -1.)] {
            let bone = self.i(&format!("clavicle_{s}"));
            let blade = self.i(&format!("scapula_{s}"));
            let toes = self.i(&format!("toes_{s}"));
            let foot = self.i(&format!("foot_{s}"));
            let mut point = self.spec.clavicle;
            point.0[0] *= sign;
            point = self.positions[bone] + self.scales[bone] * (point - self.rest[bone]);
            let moved = q[blade] * (point - self.positions[blade]) + self.positions[blade];
            q[bone] = arc(point - self.positions[bone], moved - self.positions[bone]);
            visible[bone] = visible[blade];
            visible[toes] = visible[foot];
        }
        for (j, helper) in self.helpers.iter().enumerate() {
            if let Some(h) = helper {
                q[j] = q[h.source as usize].share(h.share);
                visible[j] = visible[h.source as usize];
            }
        }
        for (j, bone) in self.model.joints.iter().enumerate() {
            if matches!(
                bone.name.split('_').next(),
                Some("index" | "middle" | "ring" | "little" | "thumb")
            ) {
                visible[j] = bone.parent.is_some_and(|p| visible[p as usize]);
            }
            if let Some(&r) = self.spec.fingers.get(&bone.name) {
                q[j] = M::from_quat(r);
            }
        }
        let mut r = vec![M::ID; q.len()];
        let mut t = vec![V::ZERO; q.len()];
        for (j, bone) in self.model.joints.iter().enumerate() {
            if let Some(p) = bone.parent {
                let p = p as usize;
                r[j] = r[p] * q[j];
                t[j] = t[p] + r[p] * (self.positions[j] - self.positions[p]);
            } else {
                r[j] = q[j];
                t[j] = state.root;
            }
        }
        let head = self.i("head");
        t[head] = t[head] + state.head_slide;
        (q, World { r, t }, visible)
    }

    pub fn pose(&self, f: &Sample) -> Fitted {
        self.pose_seeded(f, None)
    }

    pub fn pose_seeded(&self, f: &Sample, previous: Option<&Fitted>) -> Fitted {
        self.pose_seeded_profiled(f, previous, || {})
    }

    /// Mark the boundary between the fit and the display-pose finishing work.
    pub fn pose_seeded_profiled(
        &self,
        f: &Sample,
        previous: Option<&Fitted>,
        fitted: impl FnOnce(),
    ) -> Fitted {
        let state = self.fit.pose(f, previous.map(|p| &p.seed));
        fitted();
        let (q, world, visible) = self.world(&state);
        self.finish_pose(q, world, visible, state)
    }

    /// Diagnostic callers with a previous observation can build its seed here.
    pub fn pose_after(&self, f: &Sample, previous: Option<&Sample>) -> Fitted {
        let previous = previous.map(|p| self.pose(p));
        self.pose_seeded(f, previous.as_ref())
    }

    pub fn standing_pose(&self) -> &Fitted {
        self.standing.as_ref().expect("sized subject")
    }

    pub fn body_scale(&self) -> f64 {
        self.scales[self.i("pelvis")].0[1][1]
    }

    #[doc(hidden)]
    pub fn standing_sample(&self) -> &Sample {
        self.fit.standing_sample()
    }

    #[doc(hidden)]
    pub fn head_check_points(&self) -> [[f64; 3]; 4] {
        let origin = self.positions[self.i("head")];
        HEAD.map(|name| self.fit.attachment(name).map_or(origin, |p| origin + p).0)
    }

    /// Posed bone landmark and fitted marker attachment, in right/left heel-toe order.
    pub fn foot_check_points(&self, fitted: &Fitted) -> [Option<[[f64; 3]; 2]>; 4] {
        std::array::from_fn(|i| {
            let (label, foot) = if i < 2 {
                ("R", "foot_r")
            } else {
                ("L", "foot_l")
            };
            let j = self.i(foot);
            if !fitted.pose.visible[j] {
                return None;
            }
            let marker = format!("{label}{}", if i % 2 == 0 { "HEE" } else { "TOE" });
            let rest = self.fit.bone_point(&marker)?;
            let attached = self.positions[j] + self.fit.attachment(&marker)?;
            let apply = |p: V| {
                fitted.pose.matrices[j].map(|row| {
                    f64::from(row[0]) * p.0[0]
                        + f64::from(row[1]) * p.0[1]
                        + f64::from(row[2]) * p.0[2]
                        + f64::from(row[3])
                })
            };
            Some([apply(rest), apply(attached)])
        })
    }

    fn matrices(&self, world: &World) -> Vec<[[f32; 4]; 3]> {
        world
            .r
            .iter()
            .zip(&world.t)
            .zip(&self.positions)
            .map(|((&r, &t), &p)| {
                let d = t - r * p;
                std::array::from_fn(|i| {
                    [
                        r.0[i][0] as f32,
                        r.0[i][1] as f32,
                        r.0[i][2] as f32,
                        d.0[i] as f32,
                    ]
                })
            })
            .collect()
    }

    fn finish_pose(
        &self,
        q: Vec<M>,
        w: World,
        mut visible: Vec<bool>,
        state: landmark::State,
    ) -> Fitted {
        let mut matrices = self.matrices(&w);
        for (i, matrix) in matrices.iter_mut().enumerate() {
            if !matrix.iter().flatten().all(|x| x.is_finite()) {
                visible[i] = false;
                *matrix = [[1., 0., 0., 0.], [0., 1., 0., 0.], [0., 0., 1., 0.]];
            }
        }
        // A blade correction is a local mesh motion about the shoulder. Keep the
        // fitted joints and all descendant transforms at their marker-driven pose.
        for (blade, ribs) in self.model.blades.iter().zip(&self.ribs) {
            let (j, shoulder) = (blade.joint, blade.about_joint);
            if !visible[j] || !visible[shoulder] {
                continue;
            }
            let at = w.t[shoulder];
            let axes = M(blade.axes) * w.r[j].tr();
            let project = |i| axes * (self.skin_point(i, &w) - at);
            let plate: Vec<_> = blade.points.iter().copied().map(project).collect();
            let mut rib: Vec<_> = ribs.vertices.iter().copied().map(project).collect();
            for &[a, b, c] in &ribs.triangles {
                rib.push((rib[a] + rib[b] + rib[c]) / 3.);
            }
            let angle = blade_angle(&plate, &rib);
            let (inward, up, back) = (V(axes.0[0]), V(axes.0[1]), V(axes.0[2]));
            let mut turn = M::rot(up * angle);
            if (turn * inward - inward).dot(back) < 0. {
                turn = turn.tr();
            }
            let rotation = turn * w.r[j];
            let shift = at + turn * (w.t[j] - at) - rotation * self.positions[j];
            matrices[j] = std::array::from_fn(|k| {
                [
                    rotation.0[k][0] as f32,
                    rotation.0[k][1] as f32,
                    rotation.0[k][2] as f32,
                    shift.0[k] as f32,
                ]
            });
        }
        let lengths = self.path_lengths(&q, &w, &visible);
        let stretch_percent = lengths
            .iter()
            .zip(&self.static_lengths)
            .zip(&self.model.structures)
            .map(|((v, base), structure)| {
                // Toe axes stay in their standing pose. These paths have no measured motion.
                let foot_only = structure.attachments.iter().all(|a| {
                    let joint = &self.model.joints[a.joint as usize].name;
                    joint.starts_with("foot_") || joint.starts_with("toes_")
                });
                (!foot_only && *base > 1e-8 && v.is_finite())
                    .then(|| ((v / base - 1.) * 100.) as f32)
            })
            .collect();
        let stretch = lengths
            .iter()
            .zip(&self.static_lengths)
            .map(|(v, base)| {
                if *base > 1e-8 && v.is_finite() {
                    stretch_intensity(v / base)
                } else {
                    0.
                }
            })
            .collect();
        Fitted {
            pose: Pose { matrices, visible },
            stretch,
            stretch_percent,
            places: w.t.iter().map(|v| v.0).collect(),
            turns: q.iter().map(|r| r.0).collect(),
            head_beyond_neck_m: state.head_slide.norm(),
            seed: state.seed,
        }
    }
    fn skin_point(&self, vertex: u32, world: &World) -> V {
        let v = self.model.vertices[vertex as usize];
        let p = V::from(v.position);
        v.joints
            .iter()
            .zip(v.weights)
            .fold(V::ZERO, |sum, (&j, weight)| {
                let j = j as usize;
                sum + (world.r[j] * (p - self.positions[j]) + world.t[j]) * weight as f64
            })
    }
    fn bake_model(&mut self) {
        let model = Arc::make_mut(&mut self.model);
        let inverse: Vec<_> = self.scales.iter().map(|s| s.inverse().tr()).collect();
        for v in &mut model.vertices {
            let (p, n) = (V::from(v.position), V::from(v.normal));
            let (mut pos, mut norm) = (V::ZERO, V::ZERO);
            for (&j, w) in v.joints.iter().zip(v.weights) {
                let j = j as usize;
                let w = w as f64;
                pos = pos + (self.scales[j] * (p - self.rest[j]) + self.positions[j]) * w;
                norm = norm + inverse[j] * n * w;
            }
            v.position = pos.f32();
            v.normal = norm.unit().f32();
        }
        for s in &mut model.structures {
            let mut previous = None;
            for a in &mut s.attachments {
                let j = a.joint as usize;
                let raw = V::from(a.offset);
                let unshifted = self.scales[j] * raw;
                let at = self.positions[j] + unshifted;
                if let Some(o) = previous {
                    for w in &mut a.wraps {
                        let c = self.positions[w.joint as usize];
                        let d: V = at - o;
                        let away = o + d * ((c - o).dot(d) / d.dot(d).max(1e-12)).clamp(0., 1.) - c;
                        let radius = away
                            .norm()
                            .min(0.9 * (o - c).norm())
                            .min(0.9 * (at - c).norm());
                        w.radius = if radius >= 0.005 { radius as f32 } else { 0. };
                        w.side = ((o - c).unit() + (at - c).unit()).unit().f32();
                    }
                }
                previous = Some(at);
                a.offset = unshifted.f32();
            }
        }
        for (j, p) in model.joints.iter_mut().zip(&self.positions) {
            j.position = p.f32();
        }
    }
    fn path_lengths(&self, q: &[M], w: &World, visible: &[bool]) -> Vec<f64> {
        self.model
            .structures
            .iter()
            .map(|s| {
                if s.layer != Layer::Muscles
                    || !self.model.lower_cells[s.cell as usize]
                    || s.attachments.len() < 2
                    || s.attachments.iter().any(|a| {
                        !visible[a.joint as usize]
                            || a.wraps.iter().any(|w| !visible[w.joint as usize])
                    })
                {
                    return f64::NAN;
                }
                let mut total = 0.;
                let mut previous = None;
                for a in &s.attachments {
                    let j = a.joint as usize;
                    let pt = w.t[j] + w.r[j] * V::from(a.offset);
                    if let Some(p) = previous {
                        let straight = (pt - p).norm();
                        total += straight;
                        for wrap in &a.wraps {
                            if wrap.radius <= 0. {
                                continue;
                            }
                            let k = wrap.joint as usize;
                            let parent = self.model.joints[k].parent.map_or(k, |p| p as usize);
                            let side = w.r[parent] * q[k].share(0.5) * V::from(wrap.side);
                            total += wrapped(p, pt, w.t[k], wrap.radius as f64, side) - straight;
                        }
                    }
                    previous = Some(pt);
                }
                total
            })
            .collect()
    }
}

pub(super) fn head_fit_points(model: &Model, joint: usize) -> Vec<(V, V)> {
    let mut points = Vec::new();
    let mut sample = |triangle: [[f32; 3]; 3]| {
        let [a, b, c] = triangle.map(V::from);
        let normal = (b - a).cross(c - a).unit();
        if normal.norm() < 0.5 {
            return;
        }
        for i in 0..=6 {
            for k in 0..=6 - i {
                points.push((
                    (a * i as f64 + b * k as f64 + c * (6 - i - k) as f64) / 6.,
                    normal,
                ));
            }
        }
    };
    if !model.head_fit_triangles.is_empty() {
        for &triangle in &model.head_fit_triangles {
            sample(triangle);
        }
    } else {
        // Legacy ANATOMY1 uses the original author's display mesh itself.
        for triangle in model.indices.chunks_exact(3) {
            let vertices =
                [triangle[0], triangle[1], triangle[2]].map(|i| &model.vertices[i as usize]);
            let Some(owner) = model.cells[vertices[0].structure as usize] else {
                continue;
            };
            if model.structures[owner].layer != Layer::Shell
                || vertices.iter().any(|v| {
                    v.joints
                        .iter()
                        .zip(v.weights)
                        .filter(|(j, _)| **j as usize == joint)
                        .map(|(_, weight)| weight)
                        .sum::<f32>()
                        <= 0.99
                })
            {
                continue;
            }
            sample(vertices.map(|v| v.position));
        }
    }
    points
}

// Quadratic plate surface and a local Gaussian interpolation of the residual.
// Points and rib samples are in the blade's inward/up/back coordinates (metres).
fn blade_angle(plate: &[V], ribs: &[V]) -> f64 {
    const ROOM: f64 = 0.0025;
    const SIGMA: f64 = 0.007;
    let form = |p: V| {
        let x = p.0[0] / 0.1;
        let y = p.0[1] / 0.1;
        [1., x, y, x * x, y * y, x * y]
    };
    let mut a = [[0.; 7]; 6];
    for &p in plate {
        let row = form(p);
        for i in 0..6 {
            for j in 0..6 {
                a[i][j] += row[i] * row[j];
            }
            a[i][6] += row[i] * p.0[2];
        }
    }
    for i in 0..6 {
        let pivot = (i..6)
            .max_by(|&j, &k| a[j][i].abs().total_cmp(&a[k][i].abs()))
            .unwrap();
        a.swap(i, pivot);
        let d = a[i][i];
        if d.abs() < 1e-12 {
            return 0.;
        }
        for j in i..7 {
            a[i][j] /= d;
        }
        for k in i + 1..6 {
            let f = a[k][i];
            for j in i..7 {
                a[k][j] -= f * a[i][j];
            }
        }
    }
    let mut bend = [0.; 6];
    for i in (0..6).rev() {
        bend[i] = a[i][6] - (i + 1..6).map(|j| a[i][j] * bend[j]).sum::<f64>();
    }
    let surface = |p| form(p).iter().zip(bend).map(|(x, b)| x * b).sum::<f64>();
    let residual: Vec<_> = plate.iter().map(|&p| p.0[2] - surface(p)).collect();
    let distance = |p: V, q: V| (q.0[0] - p.0[0]).powi(2) + (q.0[1] - p.0[1]).powi(2);
    let mut angle = 0_f64;
    for &q in ribs {
        let near = plate
            .iter()
            .map(|&p| distance(p, q))
            .fold(f64::INFINITY, f64::min);
        if near >= 0.018_f64.powi(2) {
            continue;
        }
        let x = ((near.sqrt() - 0.008) / 0.010).clamp(0., 1.);
        let inside = 1. - x * x * (3. - 2. * x);
        let (mut weighted, mut total) = (0., 0.);
        for (&p, r) in plate.iter().zip(&residual) {
            let weight = (-0.5 * distance(p, q) / SIGMA.powi(2)).exp() + 1e-9;
            weighted += weight * r;
            total += weight;
        }
        let front = surface(q) + weighted / total;
        angle = angle.max((q.0[2] - front + ROOM) * inside / q.0[0].max(0.045));
    }
    angle.clamp(0., 9_f64.to_radians())
}

#[cfg(test)]
#[test]
fn shoulder_blade_clears_only_near_ribs() {
    let mut plate = Vec::new();
    for x in [0.09, 0.10, 0.11] {
        for y in [-0.01, 0., 0.01] {
            plate.push(V([x, y, 0.]));
        }
    }
    assert!((blade_angle(&plate, &[V([0.1, 0., 0.005])]) - 0.075).abs() < 1e-12);
    assert_eq!(blade_angle(&plate, &[V([0.1, 0.1, 0.2])]), 0.);
    assert_eq!(
        blade_angle(&plate, &[V([0.1, 0., 0.2])]),
        9_f64.to_radians()
    );
}

#[cfg(test)]
#[test]
fn head_sizing_keeps_the_author_surface_when_display_mesh_changes() {
    let mut model = Model::bundled().unwrap();
    let joint = model.joints.iter().position(|j| j.name == "head").unwrap();
    assert!(!model.head_fit_triangles.is_empty());
    let original = head_fit_points(&model, joint);
    assert!(!original.is_empty());
    for vertex in &mut model.vertices {
        vertex.position = [0.; 3];
    }
    let changed = head_fit_points(&model, joint);
    assert_eq!(changed.len(), original.len());
    assert!(
        original
            .iter()
            .zip(&changed)
            .all(|((a, n), (b, m))| a.0 == b.0 && n.0 == m.0)
    );
}

fn wrapped(p: V, q: V, c: V, r: f64, side: V) -> f64 {
    let (a, b) = ((p - c).norm(), (q - c).norm());
    if a.min(b) < 1e-9 {
        return (q - p).norm();
    }
    let r = r.min(a).min(b);
    let (u, v) = ((p - c) / a, (q - c) / b);
    let angle = |a: V, b: V| a.dot(b).clamp(-1., 1.).acos();
    let short = angle(u, v);
    let via = angle(u, side) + angle(side, v);
    let middle = (u + v).norm();
    let towards = if middle > 1e-12 {
        (u + v).dot(side) / middle
    } else {
        0.
    };
    let angle = short + ((0.1 - towards) / 0.2).clamp(0., 1.) * (via - short);
    let touching = (r / a).min(1.).acos() + (r / b).min(1.).acos();
    if angle <= touching {
        (a * a + b * b - 2. * a * b * angle.cos()).max(0.).sqrt()
    } else {
        (a * a - r * r).max(0.).sqrt() + (b * b - r * r).max(0.).sqrt() + r * (angle - touching)
    }
}
