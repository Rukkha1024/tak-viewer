//! Small double precision geometry for the anatomy fit.
use crate::geom::vec3d;
use std::ops::{Add, Div, Mul, Neg, Sub};

#[derive(Clone, Copy, Debug, Default, serde::Deserialize, serde::Serialize)]
pub(super) struct V(pub [f64; 3]);
impl V {
    pub const ZERO: Self = Self([0.; 3]);
    pub fn dot(self, b: Self) -> f64 {
        vec3d::dot_sum(self.0, b.0)
    }
    pub fn cross(self, b: Self) -> Self {
        Self(vec3d::cross(self.0, b.0))
    }
    pub fn norm(self) -> f64 {
        self.dot(self).sqrt()
    }
    pub fn unit(self) -> Self {
        self / self.norm().max(1e-15)
    }
    pub fn finite(self) -> bool {
        vec3d::finite(self.0)
    }
    pub fn f32(self) -> [f32; 3] {
        self.0.map(|x| x as f32)
    }
}
impl From<[f32; 3]> for V {
    fn from(a: [f32; 3]) -> Self {
        Self(a.map(f64::from))
    }
}
impl Add for V {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self(vec3d::add(self.0, b.0))
    }
}
impl Sub for V {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        Self(vec3d::sub(self.0, b.0))
    }
}
impl Neg for V {
    type Output = Self;
    fn neg(self) -> Self {
        self * -1.
    }
}
impl Mul<f64> for V {
    type Output = Self;
    fn mul(self, b: f64) -> Self {
        Self(vec3d::scale(self.0, b))
    }
}
impl Div<f64> for V {
    type Output = Self;
    fn div(self, b: f64) -> Self {
        self * (1. / b)
    }
}

#[derive(Clone, Copy, Debug, serde::Deserialize, serde::Serialize)]
pub(super) struct M(pub [[f64; 3]; 3]);
impl M {
    pub const ID: Self = Self([[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]);
    pub fn diag(v: [f64; 3]) -> Self {
        Self(std::array::from_fn(|i| {
            std::array::from_fn(|j| if i == j { v[i] } else { 0. })
        }))
    }
    pub fn scale(s: f64) -> Self {
        Self::diag([s; 3])
    }
    pub fn tr(self) -> Self {
        Self(std::array::from_fn(|i| {
            std::array::from_fn(|j| self.0[j][i])
        }))
    }
    pub fn col(self, i: usize) -> V {
        V(self.tr().0[i])
    }
    pub fn cols(x: V, y: V, z: V) -> Self {
        Self([x.0, y.0, z.0]).tr()
    }
    pub fn outer(a: V, b: V) -> Self {
        Self(a.0.map(|x| (b * x).0))
    }
    pub fn inverse(self) -> Self {
        let [a, b, c] = self.0.map(V);
        let d = a.dot(b.cross(c));
        Self::cols(b.cross(c) / d, c.cross(a) / d, a.cross(b) / d)
    }
    pub fn rot(v: V) -> Self {
        let angle = v.norm();
        if angle < 1e-15 {
            return Self::ID;
        }
        let u = v / angle;
        let [x, y, z] = u.0;
        let (s, c) = angle.sin_cos();
        Self::scale(c)
            + Self::outer(u, u) * (1. - c)
            + Self([[0., -z, y], [z, 0., -x], [-y, x, 0.]]) * s
    }
    pub fn log(self) -> V {
        let a = self.0;
        let angle = ((a[0][0] + a[1][1] + a[2][2] - 1.) / 2.)
            .clamp(-1., 1.)
            .acos();
        let vec = V([a[2][1] - a[1][2], a[0][2] - a[2][0], a[1][0] - a[0][1]]);
        if angle < 1e-7 {
            return vec * 0.5;
        }
        if angle > std::f64::consts::PI - 1e-5 {
            let i = (0..3).max_by(|&i, &j| a[i][i].total_cmp(&a[j][j])).unwrap();
            let axis = V(std::array::from_fn(|j| {
                a[j][i] + if i == j { 1. } else { 0. }
            }))
            .unit();
            return axis * angle * if axis.dot(vec) < 0. { -1. } else { 1. };
        }
        vec * (angle / (2. * angle.sin()))
    }
    pub fn share(self, p: f64) -> Self {
        Self::rot(self.log() * p)
    }
    pub fn from_quat([x, y, z, w]: [f64; 4]) -> Self {
        let v = V([x, y, z]);
        Self::rot(v.unit() * (2. * v.norm().atan2(w)))
    }
}
impl Add for M {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self(std::array::from_fn(|i| (V(self.0[i]) + V(b.0[i])).0))
    }
}
impl Mul<f64> for M {
    type Output = Self;
    fn mul(self, b: f64) -> Self {
        Self(self.0.map(|r| (V(r) * b).0))
    }
}
impl Mul<V> for M {
    type Output = V;
    fn mul(self, b: V) -> V {
        V(self.0.map(|r| V(r).dot(b)))
    }
}
impl Mul<M> for M {
    type Output = M;
    fn mul(self, b: M) -> M {
        M(std::array::from_fn(|i| {
            std::array::from_fn(|j| V(self.0[i]).dot(b.col(j)))
        }))
    }
}

pub(super) fn basis(x: V, y: V) -> M {
    let y = y.unit();
    let x = (x - y * x.dot(y)).unit();
    M::cols(x, y, x.cross(y))
}
pub(super) fn mean(values: impl IntoIterator<Item = V>) -> V {
    let (sum, n) = values
        .into_iter()
        .fold((V::ZERO, 0), |(sum, n), v| (sum + v, n + 1));
    sum / n.max(1) as f64
}
pub(super) fn arc(a: V, b: V) -> M {
    let (a, b) = (a.unit(), b.unit());
    let axis = a.cross(b);
    let s = axis.norm();
    if s < 1e-12 {
        M::ID
    } else {
        M::rot(axis / s * s.atan2(a.dot(b)))
    }
}

// Fit proper rotation of centered point sets using Horn's symmetric quaternion matrix.
pub(super) fn align(a: &[V], b: &[V]) -> M {
    let (am, bm) = (mean(a.iter().copied()), mean(b.iter().copied()));
    let mut h = [[0.; 3]; 3];
    for (&a, &b) in a.iter().zip(b) {
        for (i, row) in h.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v += (a - am).0[i] * (b - bm).0[j];
            }
        }
    }
    let [[xx, xy, xz], [yx, yy, yz], [zx, zy, zz]] = h;
    let mut q = [
        [xx + yy + zz, yz - zy, zx - xz, xy - yx],
        [yz - zy, xx - yy - zz, xy + yx, zx + xz],
        [zx - xz, xy + yx, yy - xx - zz, yz + zy],
        [xy - yx, zx + xz, yz + zy, zz - xx - yy],
    ];
    let mut v = [[0.; 4]; 4];
    for i in 0..4 {
        v[i][i] = 1.;
    }
    for _ in 0..16 {
        for i in 0..4 {
            for j in i + 1..4 {
                if q[i][j].abs() < 1e-16 {
                    continue;
                }
                let t = 0.5 * (2. * q[i][j]).atan2(q[j][j] - q[i][i]);
                let (s, c) = t.sin_cos();
                for row in &mut q {
                    let (a, b) = (row[i], row[j]);
                    row[i] = c * a - s * b;
                    row[j] = s * a + c * b;
                }
                for k in 0..4 {
                    let (a, b) = (q[i][k], q[j][k]);
                    q[i][k] = c * a - s * b;
                    q[j][k] = s * a + c * b;
                }
                for row in &mut v {
                    let (a, b) = (row[i], row[j]);
                    row[i] = c * a - s * b;
                    row[j] = s * a + c * b;
                }
            }
        }
    }
    let i = (0..4).max_by(|&i, &j| q[i][i].total_cmp(&q[j][j])).unwrap();
    M::from_quat([v[1][i], v[2][i], v[3][i], v[0][i]])
}
