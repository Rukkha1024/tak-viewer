use crate::geom::vec3d;
use std::ops::{Add, Mul, Sub};

const RANK_RTOL: f64 = 1e-12;

#[derive(Clone, Copy, Debug, Default)]
pub(in crate::biomech) struct V(pub [f64; 3]);

impl V {
    pub fn dot(self, rhs: Self) -> f64 {
        vec3d::dot_sum(self.0, rhs.0)
    }

    pub fn cross(self, rhs: Self) -> Self {
        Self(vec3d::cross(self.0, rhs.0))
    }

    pub fn norm(self) -> f64 {
        self.dot(self).sqrt()
    }

    pub fn unit(self) -> Option<Self> {
        let size = self.norm();
        (size.is_finite() && size > 1e-12).then(|| self * size.recip())
    }

    pub fn horizontal(self) -> Self {
        let [x, y, _] = self.0;
        Self([x, y, 0.])
    }

    pub fn finite(self) -> bool {
        vec3d::finite(self.0)
    }
}

impl Add for V {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self(vec3d::add(self.0, rhs.0))
    }
}

impl Sub for V {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self(vec3d::sub(self.0, rhs.0))
    }
}

impl Mul<f64> for V {
    type Output = Self;
    fn mul(self, scalar: f64) -> Self {
        Self(vec3d::scale(self.0, scalar))
    }
}

const IDENTITY: [V; 3] = [V([1., 0., 0.]), V([0., 1., 0.]), V([0., 0., 1.])];

fn rotate(axes: [V; 3], [x, y, z]: [f64; 3]) -> V {
    axes[0] * x + axes[1] * y + axes[2] * z
}

#[derive(Clone, Copy, Debug)]
pub struct Pose {
    pub origin_lab: [f64; 3],
    /// Column vectors of the segment's local axes, expressed in LAB.
    pub axes_lab: [[f64; 3]; 3],
}

impl Pose {
    pub(super) fn new(origin: V, axes: [V; 3]) -> Self {
        Self {
            origin_lab: origin.0,
            axes_lab: axes.map(|axis| axis.0),
        }
    }

    pub fn transform(self, local: [f64; 3]) -> [f64; 3] {
        (V(self.origin_lab) + rotate(self.axes_lab.map(V), local)).0
    }

    pub(super) fn local(self, lab: V) -> V {
        V(self
            .axes_lab
            .map(|axis| V(axis).dot(lab - V(self.origin_lab))))
    }

    /// A direction of the local axes in LAB.
    pub(super) fn direction(self, local: V) -> V {
        rotate(self.axes_lab.map(V), local.0)
    }

    pub(super) fn local_direction(self, lab: V) -> V {
        V(self.axes_lab.map(|axis| V(axis).dot(lab)))
    }
}

/// Largest triangle area over squared point-set diameter.
pub(super) fn conditioning(points: &[V]) -> f64 {
    let mut spread: f64 = 0.;
    let mut area: f64 = 0.;
    for (i, &a) in points.iter().enumerate() {
        for (j, &b) in points.iter().enumerate().skip(i + 1) {
            let edge = b - a;
            spread = spread.max(edge.dot(edge));
            for &c in &points[j + 1..] {
                area = area.max(edge.cross(c - a).norm());
            }
        }
    }
    if spread > 0. {
        area / spread
    } else {
        0.
    }
}

pub(super) fn noncollinear(points: &[V]) -> bool {
    conditioning(points) > RANK_RTOL
}

/// Equal-weight Kabsch. Factor the centered cross-covariance by one-sided
/// Jacobi sweeps. Cross the two dominant singular axes in each basis to give
/// det(R)=+1, including for a reflected observation and a rank-two triangle.
pub(super) fn fit(local: &[V], observed: &[V]) -> Option<Pose> {
    if local.len() != observed.len() || !noncollinear(local) || !noncollinear(observed) {
        return None;
    }
    let mean = |points: &[V]| {
        points.iter().copied().fold(V::default(), Add::add) * (points.len() as f64).recip()
    };
    let (center, target) = (mean(local), mean(observed));
    let mut covariance = [V::default(); 3];
    for (&a, &b) in local.iter().zip(observed) {
        for (column, component) in covariance.iter_mut().zip((b - target).0) {
            *column = *column + (a - center) * component;
        }
    }
    let right = orthogonalize_columns(&mut covariance);
    let mut order = [0, 1, 2];
    order.sort_unstable_by(|&a, &b| {
        covariance[b]
            .dot(covariance[b])
            .total_cmp(&covariance[a].dot(covariance[a]))
    });
    let [i, j, _] = order;
    let (u_length, v_length) = (covariance[i].norm(), covariance[j].norm());
    if u_length == 0. || v_length == 0. {
        return None;
    }
    let u = covariance[i] * u_length.recip();
    let w = u.cross(covariance[j] * v_length.recip()).unit()?;
    let (x, y) = (right[i], right[j]);
    let axes = IDENTITY.map(|axis| {
        rotate(
            [x, y, x.cross(y)],
            [axis.dot(u), axis.dot(w.cross(u)), axis.dot(w)],
        )
    });
    Some(Pose::new(target - rotate(axes, center.0), axes))
}

fn orthogonalize_columns(columns: &mut [V; 3]) -> [V; 3] {
    let mut right = IDENTITY;
    for _ in 0..24 {
        let mut changed = false;
        for (i, j) in [(0, 1), (0, 2), (1, 2)] {
            let (a, b) = (columns[i], columns[j]);
            let (aa, bb, ab) = (a.dot(a), b.dot(b), a.dot(b));
            if ab.abs() <= f64::EPSILON * aa.sqrt() * bb.sqrt() {
                continue;
            }
            let tau = (bb - aa) / (2. * ab);
            let tangent = tau.signum() / (tau.abs() + tau.hypot(1.));
            let cosine = (1. + tangent * tangent).sqrt().recip();
            let sine = tangent * cosine;
            columns[i] = a * cosine - b * sine;
            columns[j] = a * sine + b * cosine;
            let (a, b) = (right[i], right[j]);
            right[i] = a * cosine - b * sine;
            right[j] = a * sine + b * cosine;
            changed = true;
        }
        if !changed {
            break;
        }
    }
    right
}

pub(super) fn pelvis(asis_right: V, asis_left: V, sacrum: V) -> Option<Pose> {
    let origin = (asis_right + asis_left) * 0.5;
    let x = (asis_right - asis_left).unit()?;
    let z = x.cross(origin - sacrum).unit()?;
    Some(Pose::new(origin, [x, z.cross(x), z]))
}

pub(super) fn frustum_fraction(proximal: f64, distal: f64) -> f64 {
    let a = proximal * proximal;
    let b = proximal * distal;
    let c = distal * distal;
    let sum = a + b + c;
    if sum == 0. {
        0.5
    } else {
        (a + 2. * b + 3. * c) / (4. * sum)
    }
}

/// Frontal plane from a proximal joint, distal border and lateral point.
pub(super) fn lateral_distal(
    proximal: V,
    border: V,
    lateral: V,
    side: f64,
    radius: f64,
) -> Option<(Pose, V)> {
    let span = border - proximal;
    let direction = span.unit()?;
    let extra = lateral - proximal;
    let hint = (extra - direction * extra.dot(direction)).unit()? * side;
    let ratio = side * radius / span.norm();
    if ratio.abs() >= 1. {
        return None;
    }
    let x = hint * (1. - ratio * ratio).sqrt() + direction * ratio;
    let distal = border - x * (side * radius);
    let z = (proximal - distal).unit()?;
    let y = z.cross(x).unit()?;
    Some((Pose::new(proximal, [y.cross(z), y, z]), distal))
}

/// Z from the distal to the proximal joint center, X the rightward axis made square to it.
pub(super) fn along(proximal: V, distal: V, right: V) -> Option<Pose> {
    let z = (proximal - distal).unit()?;
    let x = (right - z * right.dot(z)).unit()?;
    Some(Pose::new(proximal, [x, z.cross(x), z]))
}

/// Joint centers and an extra point specifying the sagittal plane.
pub(super) fn sagittal_joints(proximal: V, distal: V, extra: V, plane_sign: f64) -> Option<Pose> {
    let z = (proximal - distal).unit()?;
    let extra = extra - proximal;
    let y = (extra - z * extra.dot(z)).unit()? * plane_sign;
    Some(Pose::new(proximal, [y.cross(z), y, z]))
}
