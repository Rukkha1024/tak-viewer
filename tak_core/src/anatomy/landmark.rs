//! Static geometry and frame-by-frame marker attachment fit.
mod data;

use super::{
    Model,
    fit::{HEAD, Sample, head_fit_points},
    landmark_math::{self as lm, Mat3, Scalar, Vec3},
    math::{M, V, align, basis, mean},
};
use data::{FOOT, LOWER, MALLEOLUS, MID, Mark, PELVIS, UPPER};
use std::{array::from_fn, collections::BTreeMap, ops::Range};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anatomy::fit::{Skeleton, Subject};

    #[test]
    fn smooth_foot_motion_does_not_flip() {
        let mut standing = Sample::default();
        for (side, sign) in [("R", -1.), ("L", 1.)] {
            for (name, [x, y, z]) in [
                ("ASI", [0.14, 0.98, 0.09]),
                ("PSI", [0.11, 0.98, -0.08]),
                ("KNE", [0.15, 0.50, 0.]),
                ("ANK", [0.13, 0.10, 0.]),
                ("HEE", [0.09, 0.03, -0.04]),
                ("TOE", [0.09, 0.03, 0.17]),
            ] {
                standing.markers.insert(format!("{side}{name}"), [sign * x, y, z]);
            }
        }
        let subject = Subject::new(
            Model::bundled().unwrap(),
            standing.clone(),
            Skeleton::default(),
            None,
            None,
            None,
            true,
        )
        .unwrap();
        let foot = subject
            .model
            .joints
            .iter()
            .position(|j| j.name == "foot_r")
            .unwrap();
        let knee = V([-0.09, 0.50, 0.]);
        let ankle = V([-0.09, 0.10, 0.]);
        let moved = knee + M::rot(X * (15. * DEG)) * (ankle - knee) + V([0.02, 0., 0.]);
        let frame = |pitch: f64| {
            let mut frame = standing.clone();
            let rotation = M::rot(UP * (30. * DEG))
                * M::rot(Z * (10. * DEG))
                * M::rot(X * (pitch * DEG));
            for name in ["RANK", "RHEE", "RTOE"] {
                let point = V(standing.markers[name]);
                frame.markers.insert(name.into(), (moved + rotation * (point - ankle)).0);
            }
            frame
        };
        let first = subject.pose(&frame(-32.));
        let second = subject.pose(&frame(-31.));
        let change = (M(first.turns[foot]).tr() * M(second.turns[foot])).log().norm() / DEG;
        assert!(
            change < 20.,
            "one degree of pitch produced {change} degrees of rotation"
        );
        assert_eq!(
            subject.pose_seeded(&frame(-31.), Some(&first)).pose.matrices,
            second.pose.matrices
        );
    }
}

pub(super) use data::width_landmark;

const DEG: f64 = std::f64::consts::PI / 180.;
const UP: V = V([0., 1., 0.]);
const X: V = V([1., 0., 0.]);
const Z: V = V([0., 0., 1.]);
const STATURE: f64 = 1.716;
const BMI: f64 = 22.;
const PRONE: f64 = 72. * DEG;
const MARKER_RADIUS: f64 = 0.007;
const NODES: usize = 26;
const TRUNK: usize = 6;
const HEAD_NODE: usize = 9;
const ARM: usize = 10;
const LEG: usize = 15;
const NODE_NAMES: [&str; NODES] = [
    "root",
    "pelvis",
    "spine_01",
    "spine_02",
    "spine_03",
    "spine_04",
    "spine_05",
    "neck_01",
    "neck_02",
    "head",
    "scapula_r",
    "upper_arm_r",
    "forearm_r",
    "radius_r",
    "hand_r",
    "thigh_r",
    "shin_r",
    "foot_r",
    "scapula_l",
    "upper_arm_l",
    "forearm_l",
    "radius_l",
    "hand_l",
    "thigh_l",
    "shin_l",
    "foot_l",
];
const PARENTS: [usize; NODES] = [
    0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 6, 10, 11, 12, 13, 1, 15, 16, 6, 18, 19, 20, 21, 1, 23, 24,
];

// Static parameters precede the pose: body log scale, fourteen measured size
// priors, four side differences, girth, shoulder offsets and marker offsets.
const SIZE_PRIORS: [(f64, f64); 14] = [
    (1., 0.05),
    (1., 0.04),
    (1., 0.05),
    (1.05, 0.05),
    (1.03, 0.04),
    (0.93, 0.08),
    (1., 0.10),
    (1.10, 0.08),
    (0.955, 0.04),
    (0.945, 0.04),
    (1.16, 0.04),
    (0.945, 0.035),
    (1.11, 0.04),
    (1.10, 0.05),
];
const FORE_GIRTH: usize = 19;
const SHOULDER_UP: usize = 20;
const SHOULDER_FRONT: usize = 21;
const PELVIS_UP: usize = 22;
const KNEE_UP: usize = 23;
const ROOT_TURN: usize = 24;
const ROOT_PLACE: usize = 27;
const SPINE_START: usize = 30;
const NECK_START: usize = 45;
const ARMS_START: usize = 54;
const PARAMS: usize = 94;
type Xs<D> = [D; PARAMS];
type Sizes<D> = ([Mat3<D>; NODES], [Vec3<D>; NODES]);
type Observed = BTreeMap<String, [f64; 3]>;

#[derive(Clone, Copy)]
struct Side(usize);
impl Side {
    const BOTH: [Self; 2] = [Self(0), Self(1)];
    fn sign(self) -> f64 {
        if self.0 == 0 { -1. } else { 1. }
    }
    fn suffix(self) -> &'static str {
        if self.0 == 0 { "r" } else { "l" }
    }
    fn label(self, kind: &str) -> String {
        self.suffix().to_ascii_uppercase() + kind
    }
    fn names(self, kinds: &[&str]) -> Vec<String> {
        kinds.iter().map(|n| self.label(n)).collect()
    }
    fn flip(self, mut point: V) -> V {
        point.0[0] *= -self.sign();
        point
    }
    fn arm(self) -> usize {
        ARM + 8 * self.0
    }
    fn leg(self) -> usize {
        LEG + 8 * self.0
    }
    fn arm_params(self) -> Range<usize> {
        let start = ARMS_START + 20 * self.0;
        start..start + 11
    }
    fn leg_params(self) -> Range<usize> {
        let start = self.arm_params().end;
        start..start + 9
    }
}

#[derive(Clone, Copy)]
struct Geometry {
    rest: [V; NODES],
    rig: [usize; NODES],
    // Flexion, supination, wrist flexion/deviation, shin flexion/rotation.
    axes: [[V; 6]; 2],
    arm_up: [V; 2],
    elbow_side: [V; 2],
}

#[derive(Clone, Copy)]
struct Rule {
    body_log: f64,
    leg: f64,
    foot_log: f64,
    breadth: f64,
    girth: f64,
    widths: [Option<f64>; 4],
}

#[derive(Clone)]
struct Local {
    name: String,
    points: Vec<(usize, f64, V)>,
}

#[derive(Clone, Copy)]
struct Targets {
    pelvis: M,
    hip: [V; 2],
    knee: [V; 2],
    ankle: [V; 2],
    side: [V; 2],
}

#[derive(Clone, Copy)]
// Keep the playback API independent of the current pose solver.
pub(super) struct Seed;

pub(super) struct State {
    pub rotations: [M; NODES],
    pub root: V,
    pub visible: [bool; NODES],
    pub head_slide: V,
    pub seed: Seed,
}

pub(super) struct Fit {
    geometry: Geometry,
    rule: Rule,
    lower_only: bool,
    standing: Sample,
    static_x: Xs<f64>,
    static_base: [M; NODES],
    standing_ankle: [M; 2],
    static_scale: [M; NODES],
    static_place: [V; NODES],
    local: Vec<Local>,
    marks: Vec<Mark>,
    groups: Vec<Vec<String>>,
    pub low_pelvis: bool,
    pub wrong_order: Vec<(&'static str, &'static str)>,
}

fn p(markers: &Observed, name: &str) -> V {
    V(markers[name])
}
fn average(a: V, b: V) -> V {
    (a + b) * 0.5
}
fn rigid(a: &[V], b: &[V]) -> (M, V) {
    let rotation = align(a, b);
    let translation = mean(b.iter().copied()) - rotation * mean(a.iter().copied());
    (rotation, translation)
}
fn present(markers: &Observed, name: &str) -> bool {
    markers.get(name).is_some_and(|v| V(*v).finite())
}
fn v3<D: Scalar>(x: &Xs<D>, start: usize) -> Vec3<D> {
    Vec3(from_fn(|i| x[start + i]))
}
fn set3(x: &mut Xs<f64>, start: usize, value: V) {
    x[start..start + 3].copy_from_slice(&value.0);
}
fn penalty<D: Scalar>(residual: &mut Vec<D>, value: Vec3<D>, spread: f64) {
    residual.extend(value.0.map(|v| v / D::c(spread)));
}
fn all_present(markers: &Observed, names: &[&str]) -> bool {
    names.iter().all(|n| present(markers, n))
}

impl Geometry {
    fn new(model: &Model, axis: impl Fn(&str, &str) -> Option<V>) -> Result<Self, String> {
        let mut rig = [0; NODES];
        for (i, name) in NODE_NAMES.iter().enumerate() {
            rig[i] = model
                .joints
                .iter()
                .position(|joint| joint.name == *name)
                .ok_or_else(|| format!("해부 모델에 {name} 관절이 없어요."))?;
        }
        let rest = rig.map(|j| V::from(model.joints[j].position));
        let mut axes = [[V::ZERO; 6]; 2];
        for side in Side::BOTH {
            for (i, (joint, dof)) in [
                ("forearm", "flexion"),
                ("radius", "supination"),
                ("hand", "flexion"),
                ("hand", "deviation"),
                ("shin", "flexion"),
                ("shin", "rotation"),
            ]
            .into_iter()
            .enumerate()
            {
                let name = format!("{joint}_{}", side.suffix());
                axes[side.0][i] = axis(&name, dof)
                    .ok_or_else(|| format!("해부 모델에 {name} 회전축이 없어요."))?
                    .unit();
            }
        }
        let arm_up = from_fn(|i| {
            let arm = Side(i).arm();
            (rest[arm + 1] - rest[arm + 2]).unit()
        });
        let elbow_side = from_fn(|i| {
            let (outer, inner, _) = width_landmark("ELB").unwrap();
            let across = Side(i).flip(outer - inner);
            (across - arm_up[i] * across.dot(arm_up[i])).unit()
        });
        Ok(Self {
            rest,
            rig,
            axes,
            arm_up,
            elbow_side,
        })
    }

    fn sizes<D: Scalar>(&self, x: &Xs<D>, rule: Rule, head: f64) -> Sizes<D> {
        let body = x[0].exp();
        let s: [D; 14] = from_fn(|i| body * D::c(SIZE_PRIORS[i].0) * x[i + 1].exp());
        let [
            pw,
            ph,
            pd,
            ll,
            lc,
            dc,
            sw,
            neck,
            thigh,
            shank,
            foot,
            upper,
            forearm,
            hand,
        ] = s;
        let wc = body * (x[6] * D::c(0.5)).exp();
        let girth = D::c(rule.girth) * body;
        let neck_width = (girth + D::c(head)) * D::c(0.5);
        let mut scale = [Mat3::id(); NODES];
        scale[0] = Mat3::diag([pw, ph, pd]);
        scale[1] = scale[0];
        for (node, part) in [0.25, 0.5, 0.75].into_iter().enumerate() {
            let blend = |a, b| a * D::c(1. - part) + b * D::c(part);
            scale[node + 2] = Mat3::diag([blend(pw, wc), ll, blend(pd, dc)]);
        }
        scale[5] = Mat3::diag([wc, lc, dc]);
        scale[6] = scale[5];
        scale[7] = Mat3::diag([neck_width, neck, neck_width]);
        scale[8] = scale[7];
        scale[9] = Mat3::diag([D::c(head); 3]);
        let limb = |direction: V, length, width| {
            let a = Vec3::c(direction.unit());
            Mat3::diag([width; 3]) + Mat3::outer(a, a) * (length - width)
        };
        for side in Side::BOTH {
            let a = side.arm();
            let l = side.leg();
            let asymmetric = |index: usize| (D::c(side.sign()) * x[15 + index]).exp();
            let wrist = data::wrist_mid(side) - self.rest[a + 2];
            scale[a] = Mat3::diag([sw, lc, dc]);
            scale[a + 1] = limb(
                self.rest[a + 2] - self.rest[a + 1],
                upper * asymmetric(2),
                girth,
            );
            scale[a + 2] = limb(wrist, forearm * asymmetric(3), girth * x[FORE_GIRTH].exp());
            scale[a + 3] = scale[a + 2];
            scale[a + 4] = Mat3::diag([hand; 3]);
            scale[l] = limb(
                self.rest[l + 1] - self.rest[l],
                thigh * asymmetric(0),
                girth,
            );
            scale[l + 1] = limb(
                self.rest[l + 2] - self.rest[l + 1],
                shank * asymmetric(1),
                girth,
            );
            let e = Vec3::c(side.flip(V([0.973, 0., 0.230])).unit());
            scale[l + 2] =
                Mat3::diag([foot, body, foot]) + Mat3::outer(e, e) * (D::c(rule.breadth) - foot);
        }
        let mut positions = [Vec3::zero(); NODES];
        positions[0] = Vec3::c(self.rest[0]);
        for j in 1..NODES {
            let p = PARENTS[j];
            positions[j] = positions[p] + scale[p] * Vec3::c(self.rest[j] - self.rest[p]);
        }
        for side in Side::BOTH {
            let offset = Vec3([D::c(0.), x[SHOULDER_UP], x[SHOULDER_FRONT]]);
            for j in side.arm()..side.leg() {
                positions[j] = positions[j] + offset;
            }
        }
        (scale, positions)
    }

    fn turns<D: Scalar>(&self, x: &Xs<D>, base: &[M; NODES]) -> [Mat3<D>; NODES] {
        let mut r = [Mat3::id(); NODES];
        r[0] = Mat3::c(base[0]) * Mat3::rot(v3(x, ROOT_TURN));
        r[1] = r[0];
        for (j, p) in (2..ARM).zip((SPINE_START..ARMS_START).step_by(3)) {
            r[j] = r[PARENTS[j]] * Mat3::rot(v3(x, p));
        }
        for side in Side::BOTH {
            self.arm_turns(&mut r, x, base, side);
            self.leg_turns(&mut r, x, base, side);
        }
        r
    }

    fn arm_turns<D: Scalar>(
        &self,
        r: &mut [Mat3<D>; NODES],
        x: &Xs<D>,
        base: &[M; NODES],
        side: Side,
    ) {
        let (a, p) = (side.arm(), side.arm_params().start);
        let [fore, sup, hand, dev, ..] = self.axes[side.0];
        let around = |axis, index: usize| Mat3::axis(axis, x[index]);
        r[a] = r[TRUNK] * Mat3::rot(v3(x, p));
        r[a + 1] = Mat3::c(base[a + 1]) * Mat3::rot(v3(x, p + 3));
        r[a + 2] = r[a + 1] * around(Z * side.sign(), p + 7) * around(fore, p + 6);
        r[a + 3] = r[a + 2] * around(sup, p + 8);
        r[a + 4] = r[a + 3] * around(hand, p + 9) * around(dev, p + 10);
    }

    fn leg_turns<D: Scalar>(
        &self,
        r: &mut [Mat3<D>; NODES],
        x: &Xs<D>,
        base: &[M; NODES],
        side: Side,
    ) {
        let (l, q) = (side.leg(), side.leg_params().start);
        let [.., shin, tw] = self.axes[side.0];
        let around = |axis, index: usize| Mat3::axis(axis, x[index]);
        r[l] = Mat3::c(base[l]) * Mat3::rot(v3(x, q));
        r[l + 1] = r[l] * around(shin, q + 3) * around(tw, q + 4) * around(Z, q + 5);
        r[l + 2] = Mat3::c(base[l + 2]) * Mat3::rot(v3(x, q + 6));
    }

    fn places<D: Scalar>(
        &self,
        x: &Xs<D>,
        r: &[Mat3<D>; NODES],
        p: &[Vec3<D>; NODES],
    ) -> [Vec3<D>; NODES] {
        let mut t = [Vec3::zero(); NODES];
        t[0] = v3(x, ROOT_PLACE);
        for j in 1..NODES {
            let i = PARENTS[j];
            t[j] = t[i] + r[i] * (p[j] - p[i]);
        }
        t
    }

    fn rest_mark<D: Scalar>(
        &self,
        m: &Mark,
        scales: &Sizes<D>,
        width: [Option<f64>; 4],
    ) -> Vec3<D> {
        let (s, p) = scales;
        let mut v = Vec3::zero();
        for &(j, w) in &m.weights {
            v = v + (s[j] * Vec3::c(m.point - self.rest[j]) + p[j]) * D::c(w);
        }
        if let Some((i, across, _)) = m.width {
            if let Some(desired) = width[i] {
                let d = s[m.weights[0].0] * Vec3::c(across);
                v = v + d * ((D::c(desired) / d.norm().max(1e-10) - D::c(1.)) * D::c(0.5));
            }
        }
        v
    }
}

impl Rule {
    fn new(m: &Observed, mass: Option<f64>, lower_only: bool) -> Result<Self, String> {
        let y = |n| p(m, n).0[1];
        let low = ["LTOE", "RTOE", "LHEE", "RHEE"]
            .into_iter()
            .map(y)
            .fold(f64::INFINITY, f64::min);
        let floor = if (0. ..=0.080).contains(&low) {
            0.
        } else {
            low - 0.030
        };
        let both = |a: &str, b: &str| {
            Side::BOTH
                .into_iter()
                .map(|s| (p(m, &s.label(a)) - p(m, &s.label(b))).norm())
                .sum::<f64>()
                * 0.5
        };
        let marker_leg = both("ASI", "ANK");
        let h = if lower_only {
            2. * marker_leg / 1.04
        } else {
            HEAD.into_iter().map(y).fold(f64::NEG_INFINITY, f64::max) - floor
        };
        let stature = 1.04 * h;
        if !(0.8..=2.5).contains(&stature) {
            return Err("정적 촬영에서 키를 구할 수 없어요.".into());
        }
        let leg = if lower_only {
            marker_leg
        } else {
            (0.965 * marker_leg + 0.594 * (y("C7") - floor)) * 0.5
        };
        let foot = (0.65 * both("HEE", "TOE") + 0.083 * h - 0.022) / 0.2187;
        let lean = |kg: f64, h: f64| 9270. * kg / (6680. + 216. * kg / h.powi(2));
        let girth = mass.filter(|x| (15. ..=300.).contains(x)).map_or(1., |kg| {
            (lean(kg, stature) / lean(BMI * STATURE.powi(2), STATURE) * STATURE / stature)
                .sqrt()
                .clamp(0.90, 1.25)
                / (stature / STATURE)
        });
        Ok(Self {
            body_log: (stature / STATURE).ln(),
            leg,
            foot_log: foot.max(0.1).ln(),
            breadth: (0.093 - 0.008) / 0.077,
            girth,
            widths: [
                Some(0.104),
                Some(0.045 * h),
                (!lower_only).then_some(0.055 * h),
                (!lower_only).then(|| 0.012 + 0.55 * both("WRA", "WRB")),
            ],
        })
    }
}

impl Targets {
    // These anatomical axes only seed the fit and resolve the thigh's rotation.
    // Fitted joint places come from the sized rig.
    fn new(m: &Observed, still: &Observed) -> Self {
        let o = average(p(still, "LASI"), p(still, "RASI"));
        let left = (p(still, "LASI") - p(still, "RASI")).unit();
        let up = (o - average(p(still, "LPSI"), p(still, "RPSI")))
            .cross(left)
            .unit();
        let a = M::cols(left, up, left.cross(up));
        let w = (p(still, "LASI") - p(still, "RASI")).norm();
        let (r, t) = rigid(&PELVIS.map(|n| p(still, n)), &PELVIS.map(|n| p(m, n)));
        let line = r * left;
        let side = from_fn(|i| {
            let names = FOOT.map(|n| Side(i).label(n));
            let f = align(
                &names.each_ref().map(|n| p(still, n)),
                &names.each_ref().map(|n| p(m, n)),
            ) * left;
            if line.dot(f) >= 0.5 {
                (line + f).unit()
            } else {
                line
            }
        });
        Self {
            pelvis: r * a,
            hip: from_fn(|i| r * (o + a * (V([Side(i).sign() * 0.36, -0.30, -0.19]) * w)) + t),
            knee: from_fn(|i| p(m, &Side(i).label("KNE")) - side[i] * (Side(i).sign() * 0.070)),
            ankle: from_fn(|i| p(m, &Side(i).label("ANK")) - side[i] * (Side(i).sign() * 0.050)),
            side,
        }
    }
}

impl Fit {
    pub fn new(
        model: &Model,
        mut standing: Sample,
        mass: Option<f64>,
        lower_only: bool,
        axis: impl Fn(&str, &str) -> Option<V>,
    ) -> Result<Self, String> {
        standing.markers.retain(|_, p| V(*p).finite());
        let marks = data::landmarks(lower_only);
        if !all_present(&standing.markers, &PELVIS)
            || Side::BOTH.into_iter().any(|s| {
                s.names(&LOWER)
                    .iter()
                    .any(|n| !present(&standing.markers, n))
            })
        {
            return Err("정적 촬영의 골반이나 다리 점이 부족해요.".into());
        }
        if marks.iter().any(|m| !present(&standing.markers, &m.name))
            || (!lower_only && !all_present(&standing.markers, &HEAD))
        {
            return Err("정적 촬영의 윗몸 점이 부족해요.".into());
        }
        let geometry = Geometry::new(model, axis)?;
        let rule = Rule::new(&standing.markers, mass, lower_only)?;
        let (head_scale, head_points) = if lower_only {
            (1., [V::ZERO; 4])
        } else {
            size_head(model, geometry.rig[HEAD_NODE], &standing.markers)
        };
        let mut fit = Self {
            geometry,
            rule,
            lower_only,
            standing,
            static_x: [0.; PARAMS],
            static_base: [M::ID; NODES],
            standing_ankle: [M::ID; 2],
            static_scale: [M::ID; NODES],
            static_place: [V::ZERO; NODES],
            local: Vec::new(),
            marks,
            groups: data::group_names(),
            low_pelvis: false,
            wrong_order: Vec::new(),
        };
        let m = &fit.standing.markers;
        let targets = Targets::new(m, m);
        let base = fit.bases(m, targets);
        let mut x = fit.start(m, targets);
        x[0] = rule.body_log;
        set3(
            &mut x,
            ROOT_PLACE,
            average(targets.hip[0], targets.hip[1])
                - targets.pelvis * average(geometry.rest[LEG], geometry.rest[LEG + 8]),
        );
        let active: Vec<_> = (0..PARAMS)
            .filter(|i| {
                !lower_only
                    || (*i < ROOT_TURN
                        || (ROOT_TURN..SPINE_START).contains(i)
                        || Side::BOTH.into_iter().any(|s| s.leg_params().contains(i)))
            })
            .collect();
        let solve = |x, active: &[usize], rounds| {
            lm::solve(
                x,
                active,
                rounds,
                |x| fit.static_residual(x, &base, &targets, head_scale, &head_points),
                |x| fit.static_residual(x, &base, &targets, head_scale, &head_points),
            )
        };
        x = solve(x, &active, 25).0;
        if !lower_only {
            for side in Side::BOTH {
                x = fit.best_arm(x, side, 25, solve);
            }
        }
        let (x, cost) = solve(x, &active, 150);
        if !cost.is_finite() || !x.iter().all(|v| v.is_finite()) {
            return Err("정적 촬영의 자세를 구할 수 없어요.".into());
        }
        let sizes = geometry.sizes(&x, rule, head_scale);
        let r = geometry.turns(&x, &base);
        let t = geometry.places(&x, &r, &sizes.1);
        let mut local = Vec::new();
        for mark in &fit.marks {
            let rest_mark = geometry.rest_mark(mark, &sizes, rule.widths);
            let mut predicted = Vec3::zero();
            for &(j, w) in &mark.weights {
                predicted = predicted + (r[j] * (rest_mark - sizes.1[j]) + t[j]) * w;
            }
            let miss = Vec3::c(p(m, &mark.name)) - predicted;
            let points = mark
                .weights
                .iter()
                .map(|&(j, w)| (j, w, V((rest_mark - sizes.1[j] + r[j].tr() * miss).0)))
                .collect();
            local.push(Local {
                name: mark.name.clone(),
                points,
            });
        }
        if !lower_only {
            for name in HEAD {
                let at = r[HEAD_NODE].tr() * (Vec3::c(p(m, name)) - t[HEAD_NODE]);
                local.push(Local {
                    name: name.into(),
                    points: vec![(HEAD_NODE, 1., V(at.0))],
                });
            }
            let center_height =
                |n: &str| average(p(m, &Side(0).label(n)), p(m, &Side(1).label(n))).0[1];
            let ankle = center_height("ANK");
            fit.low_pelvis = (center_height("ASI") - ankle) / (p(m, "C7").0[1] - ankle) < 0.600;
        }
        fit.wrong_order = wrong_order(m);
        fit.local = local;
        fit.static_x = x;
        fit.static_base = base;
        fit.standing_ankle = Side::BOTH.map(|s| {
            let shin = s.leg() + 1;
            M((r[shin].tr() * r[shin + 1]).0)
        });
        fit.static_scale = sizes.0.map(|s| M(s.0));
        fit.static_place = sizes.1.map(|p| V(p.0));
        Ok(fit)
    }

    pub fn standing_sample(&self) -> &Sample {
        &self.standing
    }
    pub fn widths(&self) -> [Option<f64>; 4] {
        self.rule.widths
    }
    pub fn rig_indices(&self) -> [usize; NODES] {
        self.geometry.rig
    }

    pub fn rig_scales(&self, model: &Model) -> (Vec<M>, Vec<V>) {
        let mut scales = vec![M::ID; model.joints.len()];
        let mut shifts = vec![V::ZERO; model.joints.len()];
        for (&j, &s) in self.geometry.rig.iter().zip(&self.static_scale) {
            scales[j] = s;
        }
        for (j, joint) in model.joints.iter().enumerate() {
            for side in Side::BOTH {
                if !joint.name.ends_with(&format!("_{}", side.suffix())) {
                    continue;
                }
                let kind = joint.name.split('_').next().unwrap();
                let a = side.arm();
                if kind == "toes" {
                    scales[j] = self.static_scale[side.leg() + 2];
                }
                if kind == "clavicle" {
                    scales[j] = self.static_scale[a];
                }
                if matches!(kind, "index" | "middle" | "ring" | "little" | "thumb") {
                    scales[j] = self.static_scale[a + 4];
                }
                if matches!(
                    kind,
                    "clavicle"
                        | "scapula"
                        | "upper"
                        | "forearm"
                        | "radius"
                        | "hand"
                        | "index"
                        | "middle"
                        | "ring"
                        | "little"
                        | "thumb"
                ) {
                    shifts[j] = V([
                        0.,
                        self.static_x[SHOULDER_UP],
                        self.static_x[SHOULDER_FRONT],
                    ]);
                }
            }
        }
        (scales, shifts)
    }

    pub fn attachment(&self, name: &str) -> Option<V> {
        self.local
            .iter()
            .find(|m| m.name == name)
            .map(|m| m.points[0].2)
    }
    pub fn bone_point(&self, name: &str) -> Option<V> {
        let sizes = (
            self.static_scale.map(Mat3::c),
            self.static_place.map(Vec3::c),
        );
        self.marks.iter().find(|m| m.name == name).map(|m| {
            V(self
                .geometry
                .rest_mark::<f64>(m, &sizes, self.rule.widths)
                .0)
        })
    }

    fn bases(&self, m: &Observed, c: Targets) -> [M; NODES] {
        let mut base = [M::ID; NODES];
        base[0] = c.pelvis;
        for s in Side::BOTH {
            let (i, l, a) = (s.0, s.leg(), s.arm());
            let at = &self.geometry.rest;
            base[l] = basis(c.side[i], c.hip[i] - c.knee[i]) * basis(X, at[l] - at[l + 1]).tr();
            let foot = FOOT.map(|n| s.label(n));
            let own = foot
                .each_ref()
                .map(|n| self.marks.iter().find(|m| m.name == *n).unwrap().point);
            base[l + 2] = align(&own, &foot.each_ref().map(|n| p(m, n)));
            if !self.lower_only {
                let (upper, fore) = arm_vectors(m, s);
                let side = upper.unit().cross(fore.unit()) + c.pelvis.col(0) * 0.35;
                base[a + 1] = basis(side, upper) * basis(X, at[a + 1] - at[a + 2]).tr();
            }
        }
        base
    }

    fn start(&self, m: &Observed, c: Targets) -> Xs<f64> {
        let mut x = [0.; PARAMS];
        for side in Side::BOTH {
            let i = side.0;
            let (shank, thigh) = (c.knee[i] - c.ankle[i], c.hip[i] - c.knee[i]);
            x[side.leg_params().start + 3] =
                thigh.cross(shank).dot(c.side[i]).atan2(shank.dot(thigh));
            if !self.lower_only {
                let (upper, fore) = arm_vectors(m, side);
                let a = side.arm_params().start;
                x[a + 6] = upper.unit().dot(fore.unit()).clamp(-1., 1.).acos();
                x[a + 8] = -PRONE;
            }
        }
        x
    }

    fn static_residual<D: Scalar>(
        &self,
        x: &Xs<D>,
        base: &[M; NODES],
        c: &Targets,
        head_scale: f64,
        head_points: &[V; 4],
    ) -> Vec<D> {
        let m = &self.standing.markers;
        let g = &self.geometry;
        let sizes = g.sizes(x, self.rule, head_scale);
        let (scales, positions) = &sizes;
        let r = g.turns(x, base);
        let t = g.places(x, &r, positions);
        let mut out = Vec::with_capacity(206);
        for mark in &self.marks {
            let [usual, outward, along, across] = mark.layer.map(D::c);
            let v = g.rest_mark(mark, &sizes, self.rule.widths);
            let mut predicted = Vec3::zero();
            for &(j, w) in &mark.weights {
                predicted = predicted + (r[j] * (v - positions[j]) + t[j]) * D::c(w);
            }
            let e =
                (r[mark.main] * Mat3::c(mark.axes)).tr() * (Vec3::c(p(m, &mark.name)) - predicted);
            let surface = e.0[0] - D::c(mark.cover) * scales[mark.main].0[0][0];
            let offset = match mark.kind {
                "ASI" | "PSI" => x[PELVIS_UP],
                "KNE" => x[KNEE_UP],
                _ => D::c(0.),
            };
            let out_rule = mark
                .width
                .map_or((surface - usual) / outward, |(_, _, width)| {
                    (e.0[0] - D::c(MARKER_RADIUS + width)) / D::c(0.004)
                });
            out.extend([
                out_rule,
                (e.0[1] - D::c(mark.along) - offset) / along,
                e.0[2] / across,
                (surface - D::c(MARKER_RADIUS)).min(0.) / D::c(0.001),
            ]);
        }
        if !self.lower_only {
            for (name, &at) in HEAD.into_iter().zip(head_points) {
                let delta = t[HEAD_NODE] + r[HEAD_NODE] * Vec3::c(at) - Vec3::c(p(m, name));
                penalty(&mut out, delta, 0.004);
            }
        }
        for (i, usual, spread, limit) in [
            (PELVIS_UP, 0.020, 0.060, 0.130),
            (KNEE_UP, 0.004, 0.012, 0.050),
        ] {
            let u = x[i] - D::c(usual);
            out.extend([
                u / D::c(spread),
                (u.abs() - D::c(limit)).max(0.) / D::c(0.001),
            ]);
        }
        let leg = Side::BOTH.into_iter().fold(D::c(0.), |sum, side| {
            let j = side.leg() + 1;
            let ankle = scales[j] * Vec3::c(side.flip(MALLEOLUS) - g.rest[j]) + positions[j];
            let asi_name = side.label("ASI");
            let asi = self.marks.iter().find(|m| m.name == asi_name).unwrap();
            sum + (g.rest_mark(asi, &sizes, self.rule.widths) - ankle).norm() * D::c(0.5)
        });
        out.extend([
            (x[0] - D::c(self.rule.body_log)) / D::c(0.005),
            (leg - D::c(self.rule.leg)) / D::c(if self.lower_only { 0.002 } else { 0.027 }),
            (x[0] + D::c(SIZE_PRIORS[10].0.ln()) + x[11] - D::c(self.rule.foot_log)) / D::c(0.01),
            x[FORE_GIRTH] / D::c(0.08),
            (x[SHOULDER_UP] - D::c(0.010)) / D::c(0.012),
            (x[SHOULDER_FRONT] + D::c(0.008)) / D::c(0.015),
        ]);
        for (i, &(_, spread)) in SIZE_PRIORS.iter().enumerate() {
            out.push(x[i + 1] / D::c(spread));
        }
        out.extend(x[15..19].iter().map(|&v| v / D::c(0.01)));
        self.stance(&mut out, x, &r, c, None);
        out
    }

    fn stance<D: Scalar>(
        &self,
        out: &mut Vec<D>,
        x: &Xs<D>,
        r: &[Mat3<D>; NODES],
        c: &Targets,
        block: Option<Block>,
    ) {
        let still = block.is_none();
        let prior = |i: usize| {
            if still {
                D::c(0.)
            } else {
                D::c(self.static_x[i])
            }
        };
        if !self.lower_only {
            let (own, step) = if still { (8., 6.) } else { (20., 10.) };
            for a in 0..3 {
                for (range, own, step, includes) in [
                    (
                        SPINE_START..NECK_START,
                        own,
                        step,
                        matches!(block, None | Some(Block::Spine)),
                    ),
                    (
                        NECK_START..ARMS_START,
                        25.,
                        12.,
                        matches!(block, None | Some(Block::Neck)),
                    ),
                ] {
                    if !includes {
                        continue;
                    }
                    let v: Vec<_> = range.skip(a).step_by(3).map(|i| x[i] - prior(i)).collect();
                    out.extend(v.iter().map(|&p| p / D::c(own * DEG)));
                    out.extend(v.windows(2).map(|a| (a[0] - a[1]) / D::c(step * DEG)));
                }
            }
        }
        for s in Side::BOTH {
            let (a, l, p, q) = (s.arm(), s.leg(), s.arm_params().start, s.leg_params().start);
            if !self.lower_only
                && (matches!(block, None | Some(Block::Spine))
                    || matches!(block, Some(Block::Arm(side)) if side.0 == s.0))
            {
                let sign = -s.sign();
                let arm_up = r[a + 1] * Vec3::c(self.geometry.arm_up[s.0]);
                let lift = arm_up.dot(r[TRUNK].col(1)).clamp(-1., 1.).acos() - D::c(30. * DEG);
                let bias = D::c(sign / 3.) * lift.max(0.);
                penalty(
                    out,
                    v3(x, p) - Vec3([D::c(0.), D::c(0.), bias]),
                    if still { 12. * DEG } else { 7. * DEG },
                );
                let chest = r[TRUNK].tr();
                let d = (chest * arm_up) * D::c(-1.);
                let [dx, dy, dz] = d.0;
                let own_side = chest * (r[a + 1] * Vec3::c(self.geometry.elbow_side[s.0]));
                let k = (D::c(1.) - dy).max(0.1);
                let swing = Vec3([D::c(1.) - dx * dx / k, dx, -dx * dz / k]) * D::c(-sign);
                penalty(
                    out,
                    own_side - swing,
                    if still { 15. * DEG } else { 40. * DEG },
                );
                let carrying = if still { D::c(12. * DEG) } else { prior(p + 7) };
                out.extend([
                    (x[p + 8] + D::c(PRONE)) / D::c(if still { 15. * DEG } else { 25. * DEG }),
                    x[p + 6].min(0.) / D::c(if still { 4. * DEG } else { 1. * DEG }),
                    (x[p + 7] - carrying) / D::c(if still { 5. * DEG } else { 2. * DEG }),
                    x[p + 9] / D::c(40. * DEG),
                    x[p + 10] / D::c(25. * DEG),
                ]);
                if !still {
                    // An unconstrained wrist can turn the hand around to reach FIN.
                    out.extend([
                        (x[p + 9] - prior(p + 9)) / D::c(12. * DEG),
                        (x[p + 10] - prior(p + 10)) / D::c(10. * DEG),
                    ]);
                }
            }
            if !still && !matches!(block, Some(Block::Leg(side)) if side.0 == s.0) {
                continue;
            }
            penalty(
                out,
                r[l].col(0) - Vec3::c(c.side[s.0]),
                if still { 6. * DEG } else { 10. * DEG },
            );
            out.extend([
                (x[q + 4] - prior(q + 4)) / D::c(8. * DEG),
                (x[q + 5] - prior(q + 5)) / D::c(4. * DEG),
            ]);
            let ankle = r[l + 1].tr() * r[l + 2];
            if still {
                out.extend([
                    ankle.0[0][2].atan2(ankle.0[2][2]) / D::c(15. * DEG),
                    ankle.0[1][0].atan2(ankle.0[0][0]) / D::c(10. * DEG),
                ]);
            } else {
                // Leave the observed walking range free, including flexion around X.
                let delta = Mat3::c(self.standing_ankle[s.0].tr()) * ankle;
                // Compare the ankle axes directly. Signed Euler angles wrap at
                // half a turn and can give the solver two different minima.
                let axis = delta.col(0);
                out.extend([
                    (axis.0[2].abs() - D::c((20. * DEG).sin())).max(0.) / D::c(0.15),
                    (axis.0[1].abs() - D::c((42. * DEG).sin())).max(0.) / D::c(0.15),
                    (D::c((45. * DEG).cos()) - axis.0[0]).max(0.) / D::c(0.35),
                ]);
            }
        }
    }

    fn best_arm(
        &self,
        x: Xs<f64>,
        side: Side,
        rounds: usize,
        solve: impl Fn(Xs<f64>, &[usize], usize) -> (Xs<f64>, f64),
    ) -> Xs<f64> {
        let p = side.arm_params().start;
        let active: Vec<_> = side.arm_params().collect();
        let start = M::rot(V(v3(&x, p + 3).0));
        let mut best = (x, f64::INFINITY);
        for degrees in [0., 90., 180., 270.] {
            let mut y = x;
            set3(&mut y, p, V::ZERO);
            y[p + 8] = -PRONE;
            y[p + 9] = 0.;
            y[p + 10] = 0.;
            let roll = M::rot(self.geometry.arm_up[side.0] * (degrees * DEG));
            set3(&mut y, p + 3, (start * roll).log());
            let trial = solve(y, &active, rounds);
            if trial.1 < best.1 {
                best = trial;
            }
        }
        best.0
    }

    pub fn standing_state(&self) -> State {
        self.state(
            self.static_x,
            &self.static_base,
            &self.standing.markers,
            V::ZERO,
        )
    }

    fn filled(&self, observed: &Observed) -> Observed {
        let mut m = observed.clone();
        m.retain(|_, p| V(*p).finite());
        for missing in self
            .local
            .iter()
            .filter(|local| !present(observed, &local.name))
        {
            let group = self
                .groups
                .iter()
                .find(|g| g.contains(&missing.name))
                .unwrap();
            let (a, b): (Vec<_>, Vec<_>) = group
                .iter()
                .filter(|n| present(&m, n))
                .map(|n| (p(&self.standing.markers, n), p(&m, n)))
                .unzip();
            let (r, t) = if a.is_empty() {
                (M::ID, V::ZERO)
            } else {
                rigid(&a, &b)
            };
            m.insert(
                missing.name.clone(),
                (r * p(&self.standing.markers, &missing.name) + t).0,
            );
        }
        m
    }

    pub fn pose(&self, frame: &Sample, _prev: Option<&Seed>) -> State {
        let observed = &frame.markers;
        let m = self.filled(observed);
        let c = Targets::new(&m, &self.standing.markers);
        let mut base = self.bases(&m, c);
        let (r0, t0) = rigid(
            &PELVIS.map(|n| self.attachment(n).unwrap()),
            &PELVIS.map(|n| p(&m, n)),
        );
        base[0] = r0;
        let mut x = self.static_x;
        let start = self.start(&m, c);
        set3(&mut x, ROOT_TURN, V::ZERO);
        set3(
            &mut x,
            ROOT_PLACE,
            t0 - r0 * (self.static_place[1] - self.static_place[0]),
        );
        for side in Side::BOTH {
            let (a, l) = (side.arm_params().start, side.leg_params().start);
            set3(&mut x, a + 3, V::ZERO);
            set3(&mut x, l, V::ZERO);
            set3(&mut x, l + 6, V::ZERO);
            x[l + 3] = start[l + 3];
            x[a + 6] = start[a + 6];
        }
        let fit = |x, active: &[usize], rounds, names: &[&str], target: Option<(M, V)>| {
            let r = self.geometry.turns(&x, &base);
            let t = self
                .geometry
                .places(&x, &r, &self.static_place.map(Vec3::c));
            let input = Motion {
                base: &base,
                targets: &c,
                block: Block::for_params(active[0]),
                initial_turns: r.map(|r| M(r.0)),
                initial_places: t.map(|t| V(t.0)),
                observed: names
                    .iter()
                    .filter_map(|&n| {
                        if !present(observed, n) {
                            return None;
                        }
                        let local = self.local.iter().find(|a| a.name == n)?;
                        Some((local, p(observed, n)))
                    })
                    .collect(),
                head: target,
            };
            lm::solve(
                x,
                active,
                rounds,
                |x| self.motion_residual(x, &input),
                |x| self.motion_residual(x, &input),
            )
        };
        let mut head_slide = V::ZERO;
        if !self.lower_only {
            if MID.iter().any(|n| present(observed, n)) {
                x = fit(
                    x,
                    &(SPINE_START..NECK_START).collect::<Vec<_>>(),
                    60,
                    &MID,
                    None,
                )
                .0;
            }
            if all_present(observed, &HEAD) {
                let (h, th) = rigid(
                    &HEAD.map(|n| self.attachment(n).unwrap()),
                    &HEAD.map(|n| p(&m, n)),
                );
                let parent = self.geometry.turns(&x, &base);
                let third = (M(parent[TRUNK].0).tr() * h).log() / 3.;
                for start in (NECK_START..ARMS_START).step_by(3) {
                    set3(&mut x, start, third);
                }
                x = fit(
                    x,
                    &(NECK_START..ARMS_START).collect::<Vec<_>>(),
                    60,
                    &["C7"],
                    Some((h, th)),
                )
                .0;
                let r = self.geometry.turns(&x, &base);
                set3(
                    &mut x,
                    NECK_START + 6,
                    (M(r[HEAD_NODE - 1].0).tr() * h).log(),
                );
                let places = self
                    .geometry
                    .places(&x, &r, &self.static_place.map(Vec3::c));
                head_slide = th - V(places[HEAD_NODE].0);
            }
        }
        for side in Side::BOTH {
            let names = LOWER.map(|n| side.label(n));
            let names = names.each_ref().map(String::as_str);
            if all_present(observed, &names) {
                let active: Vec<_> = side.leg_params().collect();
                let mut best = fit(x, &active, 60, &names, None);
                // A cost of nine corresponds to 15 mm of combined marker
                // error at the 5 mm fit scale, including the stance terms.
                if best.1 > 9. {
                    // ANK rides on the shin. Express it in the standing foot axes
                    // before using the three observed points to seed the foot.
                    let shin = side.leg() + 1;
                    let ankle = self.attachment(names[1]).unwrap()
                        - (self.static_place[shin + 1] - self.static_place[shin]);
                    let own = [
                        self.standing_ankle[side.0].tr() * ankle,
                        self.attachment(names[2]).unwrap(),
                        self.attachment(names[3]).unwrap(),
                    ];
                    let turn = align(&own, &FOOT.map(|n| p(observed, &side.label(n))));
                    set3(&mut x, active[6], (base[shin + 1].tr() * turn).log());
                    let alternative = fit(x, &active, 60, &names, None);
                    if alternative.1 < best.1 {
                        best = alternative;
                    }
                }
                x = best.0;
            }
            if !self.lower_only {
                let names = UPPER.map(|n| side.label(n));
                let names = names.each_ref().map(String::as_str);
                if !all_present(observed, &names) {
                    continue;
                }
                x = self.best_arm(x, side, 60, |x, ids, rounds| {
                    fit(x, ids, rounds, &names, None)
                });
            }
        }
        self.state(x, &base, observed, head_slide)
    }

    fn motion_residual<D: Scalar>(&self, x: &Xs<D>, input: &Motion<'_>) -> Vec<D> {
        let g = &self.geometry;
        let mut r = input.initial_turns.map(Mat3::c);
        let mut t = input.initial_places.map(Vec3::c);
        let moving = match input.block {
            Block::Spine | Block::Neck => {
                let moving = if matches!(input.block, Block::Spine) {
                    2..8
                } else {
                    7..10
                };
                for j in moving.clone() {
                    r[j] = r[PARENTS[j]] * Mat3::rot(v3(x, SPINE_START + (j - 2) * 3));
                }
                moving
            }
            Block::Arm(side) => {
                g.arm_turns(&mut r, x, input.base, side);
                side.arm()..side.leg()
            }
            Block::Leg(side) => {
                g.leg_turns(&mut r, x, input.base, side);
                side.leg()..side.leg() + 3
            }
        };
        for j in moving {
            let p = PARENTS[j];
            t[j] = t[p] + r[p] * Vec3::c(self.static_place[j] - self.static_place[p]);
        }
        let mut out = Vec::with_capacity(40);
        for &(mark, observed) in &input.observed {
            let prediction = self.predicted(mark, &r, &t);
            penalty(
                &mut out,
                prediction - Vec3::c(observed),
                if input.head.is_some() { 0.001 } else { 0.005 },
            );
        }
        if let Some((target, place)) = input.head {
            penalty(&mut out, t[HEAD_NODE] - Vec3::c(place), 0.005);
            for (row, expected) in r[HEAD_NODE].0.into_iter().zip(target.0) {
                for (value, expected) in row.into_iter().zip(expected) {
                    out.push((value - D::c(expected)) / D::c(0.5 * DEG));
                }
            }
        }
        self.stance(&mut out, x, &r, input.targets, Some(input.block));
        out
    }

    fn predicted<D: Scalar>(
        &self,
        mark: &Local,
        r: &[Mat3<D>; NODES],
        t: &[Vec3<D>; NODES],
    ) -> Vec3<D> {
        mark.points.iter().fold(Vec3::zero(), |v, &(j, w, at)| {
            v + (r[j] * Vec3::c(at) + t[j]) * D::c(w)
        })
    }

    fn state(&self, x: Xs<f64>, base: &[M; NODES], m: &Observed, head_slide: V) -> State {
        let rotations = self.geometry.turns(&x, base).map(|r| M(r.0));
        let mut visible = [false; NODES];
        let hip = all_present(m, &PELVIS);
        let chest = hip && !self.lower_only && all_present(m, &MID);
        visible[..2].fill(hip);
        visible[2..7].fill(chest || (hip && self.lower_only));
        visible[7..9].fill(chest && all_present(m, &HEAD));
        visible[HEAD_NODE] = !self.lower_only && all_present(m, &HEAD);
        for side in Side::BOTH {
            let (a, l) = (side.arm(), side.leg());
            visible[l..l + 3].fill(hip && side.names(&LOWER).iter().all(|n| present(m, n)));
            visible[a..l].fill(chest && side.names(&UPPER).iter().all(|n| present(m, n)));
        }
        State {
            rotations,
            root: V(v3(&x, ROOT_PLACE).0),
            visible,
            head_slide,
            seed: Seed,
        }
    }
}

struct Motion<'a> {
    base: &'a [M; NODES],
    targets: &'a Targets,
    block: Block,
    initial_turns: [M; NODES],
    initial_places: [V; NODES],
    observed: Vec<(&'a Local, V)>,
    head: Option<(M, V)>,
}

#[derive(Clone, Copy)]
enum Block {
    Spine,
    Neck,
    Arm(Side),
    Leg(Side),
}

impl Block {
    fn for_params(first: usize) -> Self {
        match first {
            SPINE_START => Self::Spine,
            NECK_START => Self::Neck,
            _ => {
                let side = Side(usize::from(first >= Side(1).arm_params().start));
                if first == side.arm_params().start {
                    Self::Arm(side)
                } else {
                    Self::Leg(side)
                }
            }
        }
    }
}

// Core rotations are relative to the original joints before rig helper turns.
pub(super) fn local_turns(state: &State) -> [M; NODES] {
    from_fn(|j| {
        if j == 0 {
            state.rotations[0]
        } else {
            state.rotations[PARENTS[j]].tr() * state.rotations[j]
        }
    })
}

fn arm_vectors(m: &Observed, side: Side) -> (V, V) {
    let at = |n| p(m, &side.label(n));
    (
        at("SHO") - at("ELB"),
        at("ELB") - average(at("WRA"), at("WRB")),
    )
}

fn wrong_order(m: &Observed) -> Vec<(&'static str, &'static str)> {
    let mut answers = Vec::new();
    let front = Side::BOTH.into_iter().fold(V::ZERO, |total, s| {
        total + p(m, &s.label("TOE")) - p(m, &s.label("HEE"))
    });
    let front = V([front.0[0], 0., front.0[2]]).unit();
    let left = UP.cross(front);
    for (pairs, direction) in [
        (
            &[
                ("LASI", "LPSI"),
                ("LFHD", "LBHD"),
                ("RASI", "RPSI"),
                ("RFHD", "RBHD"),
                ("CLAV", "C7"),
            ][..],
            front,
        ),
        (
            &[
                ("LASI", "RASI"),
                ("LPSI", "RPSI"),
                ("LSHO", "RSHO"),
                ("LFHD", "RFHD"),
                ("LBHD", "RBHD"),
                ("LELB", "RELB"),
                ("LKNE", "RKNE"),
                ("LANK", "RANK"),
            ][..],
            left,
        ),
        (&[("CLAV", "STRN"), ("C7", "T10")][..], UP),
    ] {
        for &(a, b) in pairs {
            if present(m, a) && present(m, b) && (p(m, a) - p(m, b)).dot(direction) < 0. {
                answers.push((a, b));
            }
        }
    }
    answers
}

fn size_head(model: &Model, head: usize, m: &Observed) -> (f64, [V; 4]) {
    let points = HEAD.map(|n| p(m, n));
    let left = points[0] + points[2] - points[1] - points[3];
    let axes = basis(V([left.0[0], 0., left.0[2]]), UP);
    let center = mean(points);
    let shape = points.map(|p| axes.tr() * (p - center));
    let joint = V::from(model.joints[head].position);
    let mut surface = head_fit_points(model, head);
    let start = [1.560, 0.084, 1.];
    if surface.is_empty() {
        return (1., shape.map(|p| p + V([0., start[0], start[1]]) - joint));
    }
    order_surface(&mut surface, 0);
    let (x, _) = lm::solve(
        start,
        &[0, 1, 2],
        30,
        |x| head_residual(x, &surface, &shape, joint),
        |x| {
            // The closest sampled surface changes branch at a seam. Match the
            // prototype's one-sided step for this one-time shell calculation.
            let at = x.map(|v| v.value);
            let base = head_residual(&at, &surface, &shape, joint);
            let steps: [_; 3] = from_fn(|i| {
                let mut offset = at;
                offset[i] += 1e-6;
                head_residual(&offset, &surface, &shape, joint)
            });
            base.iter()
                .enumerate()
                .map(|(row, &value)| {
                    let mut result = lm::Jet::c(value);
                    for (column, step) in steps.iter().enumerate() {
                        result.slope[column] = (step[row] - value) / 1e-6;
                    }
                    result
                })
                .collect()
        },
    );
    (
        x[2].clamp(0.85, 1.15),
        shape.map(|p| p + V([0., x[0], x[1]]) - joint),
    )
}

fn head_residual(x: &[f64; 3], surface: &[(V, V)], shape: &[V; 4], joint: V) -> Vec<f64> {
    let [y, z, k] = *x;
    let mut out = Vec::with_capacity(6);
    for &p in shape {
        let at = (p + V([0., y, z]) - joint) / k + joint;
        let mut closest = (f64::INFINITY, surface[0]);
        nearest_surface(surface, at, 0, &mut closest);
        let (distance_squared, (point, normal)) = closest;
        let sign = (at - point).dot(normal);
        let signed_distance = if sign == 0. {
            0.
        } else {
            distance_squared.sqrt().copysign(sign)
        };
        out.push((k * signed_distance - 0.010) / 0.003);
    }
    out.extend([(y - 1.560) / 0.010, (k - 1.) / 0.04]);
    out
}

fn order_surface(points: &mut [(V, V)], axis: usize) {
    if points.len() < 2 {
        return;
    }
    let (left, _, right) =
        points.select_nth_unstable_by(points.len() / 2, |a, b| a.0.0[axis].total_cmp(&b.0.0[axis]));
    let next = (axis + 1) % 3;
    order_surface(left, next);
    order_surface(right, next);
}

fn nearest_surface(points: &[(V, V)], q: V, axis: usize, closest: &mut (f64, (V, V))) {
    if points.is_empty() {
        return;
    }
    let (left, middle) = points.split_at(points.len() / 2);
    let (point, right) = middle.split_first().unwrap();
    let d = q - point.0;
    let dist = d.dot(d);
    if dist < closest.0 {
        *closest = (dist, *point);
    }
    let next = (axis + 1) % 3;
    let (near, far) = if d.0[axis] < 0. {
        (left, right)
    } else {
        (right, left)
    };
    nearest_surface(near, q, next, closest);
    if d.0[axis].powi(2) <= closest.0 {
        nearest_surface(far, q, next, closest);
    }
}
