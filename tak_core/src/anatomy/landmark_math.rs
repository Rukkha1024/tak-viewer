//! Forward derivatives of the landmark residuals and the damped solver.
use super::math::{M, V};
use std::array::from_fn;
use std::ops::{Add, Div, Mul, Neg, Sub};

pub(super) trait Scalar:
    Copy
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Div<Output = Self>
    + Neg<Output = Self>
{
    fn c(value: f64) -> Self;
    fn value(self) -> f64;
    fn sqrt(self) -> Self;
    fn exp(self) -> Self;
    fn sin(self) -> Self;
    fn cos(self) -> Self;
    fn acos(self) -> Self;
    fn atan2(self, x: Self) -> Self;
    fn abs(self) -> Self {
        if self.value() < 0. { -self } else { self }
    }
    fn clamp(self, low: f64, high: f64) -> Self {
        if self.value() < low {
            Self::c(low)
        } else if self.value() > high {
            Self::c(high)
        } else {
            self
        }
    }
    fn min(self, limit: f64) -> Self {
        self.clamp(f64::NEG_INFINITY, limit)
    }
    fn max(self, limit: f64) -> Self {
        self.clamp(limit, f64::INFINITY)
    }
}

impl Scalar for f64 {
    fn c(value: f64) -> Self {
        value
    }
    fn value(self) -> f64 {
        self
    }
    fn sqrt(self) -> Self {
        self.sqrt()
    }
    fn exp(self) -> Self {
        self.exp()
    }
    fn sin(self) -> Self {
        self.sin()
    }
    fn cos(self) -> Self {
        self.cos()
    }
    fn acos(self) -> Self {
        self.acos()
    }
    fn atan2(self, x: Self) -> Self {
        self.atan2(x)
    }
}

pub(super) const WIDTH: usize = 16;

#[derive(Clone, Copy)]
pub(super) struct Jet {
    pub value: f64,
    pub slope: [f64; WIDTH],
}

impl Jet {
    fn chain(self, value: f64, derivative: f64) -> Self {
        Self {
            value,
            slope: self.slope.map(|x| x * derivative),
        }
    }
}

impl Scalar for Jet {
    fn c(value: f64) -> Self {
        Self {
            value,
            slope: [0.; WIDTH],
        }
    }
    fn value(self) -> f64 {
        self.value
    }
    fn sqrt(self) -> Self {
        let root = self.value.sqrt();
        self.chain(root, if root > 1e-15 { 0.5 / root } else { 0. })
    }
    fn exp(self) -> Self {
        let exp = self.value.exp();
        self.chain(exp, exp)
    }
    fn sin(self) -> Self {
        self.chain(self.value.sin(), self.value.cos())
    }
    fn cos(self) -> Self {
        self.chain(self.value.cos(), -self.value.sin())
    }
    fn acos(self) -> Self {
        let value = self.value.clamp(-1., 1.);
        self.chain(value.acos(), -1. / (1. - value * value).max(1e-16).sqrt())
    }
    fn atan2(self, x: Self) -> Self {
        let denom = (x.value * x.value + self.value * self.value).max(1e-24);
        Self {
            value: self.value.atan2(x.value),
            slope: from_fn(|i| (x.value * self.slope[i] - self.value * x.slope[i]) / denom),
        }
    }
}

impl Add for Jet {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self {
            value: self.value + rhs.value,
            slope: from_fn(|i| self.slope[i] + rhs.slope[i]),
        }
    }
}
impl Sub for Jet {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self {
            value: self.value - rhs.value,
            slope: from_fn(|i| self.slope[i] - rhs.slope[i]),
        }
    }
}
impl Mul for Jet {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        Self {
            value: self.value * rhs.value,
            slope: from_fn(|i| self.slope[i] * rhs.value + self.value * rhs.slope[i]),
        }
    }
}
impl Div for Jet {
    type Output = Self;
    fn div(self, rhs: Self) -> Self {
        let value = self.value / rhs.value;
        Self {
            value,
            slope: from_fn(|i| (self.slope[i] - value * rhs.slope[i]) / rhs.value),
        }
    }
}
impl Neg for Jet {
    type Output = Self;
    fn neg(self) -> Self {
        self.chain(-self.value, -1.)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Vec3<D>(pub [D; 3]);
impl<D: Scalar> Vec3<D> {
    pub fn c(v: V) -> Self {
        Self(v.0.map(D::c))
    }
    pub fn zero() -> Self {
        Self([D::c(0.); 3])
    }
    pub fn dot(self, b: Self) -> D {
        self.0[0] * b.0[0] + self.0[1] * b.0[1] + self.0[2] * b.0[2]
    }
    pub fn norm(self) -> D {
        self.dot(self).sqrt()
    }
}

impl<D: Scalar> Add for Vec3<D> {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self(from_fn(|i| self.0[i] + b.0[i]))
    }
}
impl<D: Scalar> Sub for Vec3<D> {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        Self(from_fn(|i| self.0[i] - b.0[i]))
    }
}
impl<D: Scalar> Mul<D> for Vec3<D> {
    type Output = Self;
    fn mul(self, b: D) -> Self {
        Self(self.0.map(|a| a * b))
    }
}

#[derive(Clone, Copy)]
pub(super) struct Mat3<D>(pub [[D; 3]; 3]);
impl<D: Scalar> Mat3<D> {
    pub fn c(m: M) -> Self {
        Self(m.0.map(|r| r.map(D::c)))
    }
    pub fn id() -> Self {
        Self::c(M::ID)
    }
    pub fn diag(a: [D; 3]) -> Self {
        Self(from_fn(|i| {
            from_fn(|j| if i == j { a[i] } else { D::c(0.) })
        }))
    }
    pub fn tr(self) -> Self {
        Self(from_fn(|i| from_fn(|j| self.0[j][i])))
    }
    pub fn col(self, i: usize) -> Vec3<D> {
        Vec3(from_fn(|j| self.0[j][i]))
    }
    pub fn outer(a: Vec3<D>, b: Vec3<D>) -> Self {
        Self(from_fn(|i| from_fn(|j| a.0[i] * b.0[j])))
    }
    pub fn rot(v: Vec3<D>) -> Self {
        let [x, y, z] = v.0;
        let zero = D::c(0.);
        let skew = Self([[zero, -z, y], [z, zero, -x], [-y, x, zero]]);
        let a2 = v.dot(v);
        let (sinc, cosc) = if a2.value() > 1e-8 {
            let a = a2.sqrt();
            (a.sin() / a, (D::c(1.) - a.cos()) / a2)
        } else {
            (
                D::c(1.) - a2 / D::c(6.) + a2 * a2 / D::c(120.),
                D::c(0.5) - a2 / D::c(24.) + a2 * a2 / D::c(720.),
            )
        };
        let diagonal = D::c(1.) - a2 * cosc;
        Self::diag([diagonal; 3]) + skew * sinc + Self::outer(v, v) * cosc
    }
    pub fn axis(axis: V, angle: D) -> Self {
        let [x, y, z] = axis.0.map(D::c);
        let zero = D::c(0.);
        let sin = angle.sin();
        let cos = angle.cos();
        let skew = Self([[zero, -z, y], [z, zero, -x], [-y, x, zero]]);
        Self::diag([cos; 3])
            + skew * sin
            + Self::outer(Vec3([x, y, z]), Vec3([x, y, z])) * (D::c(1.) - cos)
    }
}
impl<D: Scalar> Add for Mat3<D> {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self(from_fn(|i| (Vec3(self.0[i]) + Vec3(b.0[i])).0))
    }
}
impl<D: Scalar> Mul<D> for Mat3<D> {
    type Output = Self;
    fn mul(self, b: D) -> Self {
        Self(self.0.map(|r| (Vec3(r) * b).0))
    }
}
impl<D: Scalar> Mul<Vec3<D>> for Mat3<D> {
    type Output = Vec3<D>;
    fn mul(self, b: Vec3<D>) -> Vec3<D> {
        Vec3(self.0.map(|r| Vec3(r).dot(b)))
    }
}
impl<D: Scalar> Mul for Mat3<D> {
    type Output = Self;
    fn mul(self, b: Self) -> Self {
        Self(from_fn(|i| from_fn(|j| Vec3(self.0[i]).dot(b.col(j)))))
    }
}

pub(super) fn solve<const N: usize>(
    mut x: [f64; N],
    active: &[usize],
    rounds: usize,
    values: impl Fn(&[f64; N]) -> Vec<f64>,
    derivative: impl Fn(&[Jet; N]) -> Vec<Jet>,
) -> ([f64; N], f64) {
    let mut residual = values(&x);
    let mut cost = residual.iter().map(|r| r * r).sum::<f64>();
    let n = active.len();
    let m = residual.len();
    let mut jac = vec![0.; n * m];
    let mut normal = vec![0.; n * n];
    let mut rhs = vec![0.; n];
    let mut decomposition = vec![0.; n * n];
    let mut step = vec![0.; n];
    let mut damping = 1e-3;
    for _ in 0..rounds {
        for (batch, indices) in active.chunks(WIDTH).enumerate() {
            let mut vars = x.map(Jet::c);
            for (col, &i) in indices.iter().enumerate() {
                vars[i].slope[col] = 1.;
            }
            for (row, value) in derivative(&vars).iter().enumerate() {
                for (col, &slope) in value.slope[..indices.len()].iter().enumerate() {
                    jac[(batch * WIDTH + col) * m + row] = slope;
                }
            }
        }
        for (i, row) in jac.chunks_exact(m).enumerate() {
            for (j, col) in jac.chunks_exact(m).take(i + 1).enumerate() {
                normal[i * n + j] = row.iter().zip(col).map(|(a, b)| a * b).sum();
            }
            rhs[i] = -row.iter().zip(&residual).map(|(a, b)| a * b).sum::<f64>();
        }
        let mut accepted = false;
        for _ in 0..8 {
            decomposition.copy_from_slice(&normal);
            for i in 0..n {
                decomposition[i * n + i] += damping * (normal[i * n + i] + 1e-9);
            }
            step.copy_from_slice(&rhs);
            if cholesky(&mut decomposition, &mut step) {
                let mut trial = x;
                for (&i, &step) in active.iter().zip(&step) {
                    trial[i] += step;
                }
                let rr = values(&trial);
                let cc = rr.iter().map(|r| r * r).sum::<f64>();
                if cc < cost {
                    let gain = cost - cc;
                    x = trial;
                    residual = rr;
                    cost = cc;
                    damping = (damping / 5.).max(1e-9);
                    if gain < 1e-9 * cost.max(1e-9) {
                        return (x, cost);
                    }
                    accepted = true;
                    break;
                }
            }
            damping *= 5.;
        }
        if !accepted {
            break;
        }
    }
    (x, cost)
}

fn cholesky(a: &mut [f64], b: &mut [f64]) -> bool {
    let n = b.len();
    for i in 0..n {
        for j in 0..=i {
            let v = a[i * n + j] - (0..j).map(|k| a[i * n + k] * a[j * n + k]).sum::<f64>();
            a[i * n + j] = if i == j {
                if v <= 0. || !v.is_finite() {
                    return false;
                }
                v.sqrt()
            } else {
                v / a[j * n + j]
            };
        }
        b[i] = (b[i] - (0..i).map(|k| a[i * n + k] * b[k]).sum::<f64>()) / a[i * n + i];
    }
    for i in (0..n).rev() {
        b[i] = (b[i] - (i + 1..n).map(|k| a[k * n + i] * b[k]).sum::<f64>()) / a[i * n + i];
    }
    true
}
