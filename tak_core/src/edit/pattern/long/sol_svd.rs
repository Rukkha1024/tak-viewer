//! The 3×3 path of LAPACK DGESDD used by NumPy for Sol.
//!
//! The upper bidiagonal reduction, bidiagonal QR, and two-by-two solver
//! specialize DGEBD2, DBDSQR and DLASV2 to this fixed shape. The reduction
//! uses the short-vector operation order of the frozen OpenBLAS build.
//! See LICENSE-LAPACK in the repository root.

use super::super::{math::*, Mat3, Point};

const EPS: f64 = f64::EPSILON * 0.5;
const TOL: f64 = 1.095_806_699_004_200_4e-14;
const SAFE_MAX: f64 = 8.988_465_674_311_58e307;

fn squared(x: f64) -> f64 {
    x * x
}

fn round_shift(x: u128, shift: u32) -> u128 {
    if shift == 0 {
        return x;
    }
    let head = x >> shift;
    let halfway = 1 << (shift - 1);
    let tail = x & ((1 << shift) - 1);
    head + u128::from(tail > halfway || (tail == halfway && head & 1 == 1))
}

fn to_extended(x: u128, power: i32) -> (u128, i32) {
    let shift = 64 - x.leading_zeros() as i32;
    if shift <= 0 {
        return (x << -shift, power + shift);
    }
    let significand = round_shift(x, shift as u32);
    if significand == 1 << 64 {
        (significand >> 1, power + shift + 1)
    } else {
        (significand, power + shift)
    }
}

fn extended_square(x: f64) -> (u128, i32) {
    let bits = x.to_bits() & !(1 << 63);
    let exponent = (bits >> 52) as i32;
    let mantissa = (bits & ((1 << 52) - 1)) | if exponent == 0 { 0 } else { 1 << 52 };
    let power = exponent.max(1) - 1075;
    to_extended(u128::from(mantissa) * u128::from(mantissa), 2 * power)
}

/// The frozen norm kernel accumulates and square-roots in 64-bit-significand
/// arithmetic before storing an f64. Integer significands reproduce that
/// rounding on both x86 and ARM without changing the thread's FP environment.
fn norm_pair(x: f64, y: f64) -> f64 {
    if x == 0.0 || y == 0.0 {
        return x.abs().max(y.abs());
    }
    let (mut a, mut b) = (extended_square(x), extended_square(y));
    if a.1 < b.1 {
        std::mem::swap(&mut a, &mut b);
    }
    let shift = a.1 - b.1;
    let (mantissa, power) = if shift > 64 {
        a
    } else {
        to_extended((a.0 << shift) + b.0, b.1)
    };
    let shift = 63 + i32::from(power & 1 == 0);
    let radicand = mantissa << shift;
    let root = radicand.isqrt();
    let rounded = root + u128::from(radicand - root * root > root);
    let power = (power - shift) / 2;
    if power >= -1022 {
        rounded as f64 * f64::from_bits(((1023 + power) as u64) << 52)
    } else {
        (rounded as f64 * f64::MIN_POSITIVE) * 2.0_f64.powi(power + 1022)
    }
}

fn hypot_scaled(x: f64, y: f64) -> f64 {
    let large = x.abs().max(y.abs());
    if large == 0.0 {
        0.0
    } else {
        large * (1.0 + squared(x.abs().min(y.abs()) / large)).sqrt()
    }
}

#[derive(Clone, Copy)]
struct Reflector {
    beta: f64,
    tau: f64,
    tail: [f64; 2],
}

impl Reflector {
    fn new(mut alpha: f64, mut tail: [f64; 2]) -> Self {
        let mut length = norm_pair(tail[0], tail[1]);
        if length == 0.0 {
            return Self {
                beta: alpha,
                tau: 0.0,
                tail,
            };
        }
        let mut beta = -hypot_scaled(alpha, length).copysign(alpha);
        let small = f64::MIN_POSITIVE / EPS;
        let scale = if beta.abs() < small { small } else { 1.0 };
        if scale != 1.0 {
            let factor = scale.recip();
            alpha *= factor;
            tail = tail.map(|v| v * factor);
            length = norm_pair(tail[0], tail[1]);
            beta = -hypot_scaled(alpha, length).copysign(alpha);
        }
        let tau = (beta - alpha) / beta;
        let factor = (alpha - beta).recip();
        Self {
            beta: beta * scale,
            tau,
            tail: tail.map(|v| v * factor),
        }
    }

    fn apply_left(self, mut v: Point, start: usize) -> Point {
        if self.tau == 0.0 {
            return v;
        }
        let [x, y] = self.tail;
        if start == 0 {
            let weighted = y.mul_add(v[2], 1.0_f64.mul_add(v[0], x * v[1]));
            let s = -self.tau * weighted;
            v = [v[0] + s, x.mul_add(s, v[1]), y.mul_add(s, v[2])];
        } else {
            let s = -self.tau * (v[1] + x * v[2]);
            v[1] += s;
            v[2] = x.mul_add(s, v[2]);
        }
        v
    }
}

fn upper_bidiagonal(mut a: Mat3) -> (Point, [f64; 2], [Reflector; 2], Reflector) {
    let first = Reflector::new(a[0][0], [a[1][0], a[2][0]]);
    for col in [1, 2] {
        let v = first.apply_left([a[0][col], a[1][col], a[2][col]], 0);
        for row in 0..3 {
            a[row][col] = v[row];
        }
    }
    let right = Reflector::new(a[0][1], [a[0][2], 0.0]);
    if right.tau != 0.0 {
        let x = right.tail[0];
        let adjust = -right.tau * x;
        for row in &mut a[1..] {
            let sum = x.mul_add(row[2], row[1]);
            row[1] = sum.mul_add(-right.tau, row[1]);
            row[2] = sum.mul_add(adjust, row[2]);
        }
    }
    let second = Reflector::new(a[1][1], [a[2][1], 0.0]);
    let last = second.apply_left([0.0, a[1][2], a[2][2]], 1);
    (
        [first.beta, second.beta, last[2]],
        [right.beta, last[1]],
        [first, second],
        right,
    )
}

#[derive(Clone, Copy)]
struct Rotation {
    cosine: f64,
    sine: f64,
}

impl Rotation {
    fn new(cosine: f64, sine: f64) -> Self {
        Self { cosine, sine }
    }

    fn apply(self, vectors: &mut Mat3, index: usize) {
        let [x, y] = [vectors[index], vectors[index + 1]];
        vectors[index] = add(scale(x, self.cosine), scale(y, self.sine));
        vectors[index + 1] = sub(scale(y, self.cosine), scale(x, self.sine));
    }
}

fn givens(f: f64, g: f64) -> (Rotation, f64) {
    if g == 0.0 {
        return (Rotation::new(1.0, 0.0), f);
    }
    if f == 0.0 {
        return (Rotation::new(0.0, 1.0_f64.copysign(g)), g.abs());
    }
    let low = 1.491_668_146_240_041_3e-154;
    let high = 6.703_903_964_971_299e153;
    let scale = if f.abs().min(g.abs()) > low && f.abs().max(g.abs()) < high {
        1.0
    } else {
        f.abs().max(g.abs()).clamp(f64::MIN_POSITIVE, SAFE_MAX)
    };
    let (f, g) = (f / scale, g / scale);
    let length = (squared(f) + squared(g)).sqrt().copysign(f);
    (Rotation::new(f / length, g / length), length * scale)
}

fn sign(x: f64) -> f64 {
    1.0_f64.copysign(x)
}

fn two_by_two(f: f64, g: f64, h: f64) -> (f64, f64, Rotation, Rotation) {
    let swap = h.abs() > f.abs();
    let (a, b) = if swap { (h, f) } else { (f, h) };
    let (u, v, w) = (a.abs(), b.abs(), g.abs());
    let (s, t, left, right) = if w == 0.0 {
        (u, v, Rotation::new(1.0, 0.0), Rotation::new(1.0, 0.0))
    } else if w > u && u / w < EPS {
        let small = if v > 1.0 { u / (w / v) } else { (u / w) * v };
        (
            w,
            small,
            Rotation::new(1.0, b / g),
            Rotation::new(a / g, 1.0),
        )
    } else {
        let delta = u - v;
        let l = if delta == u { 1.0 } else { delta / u };
        let m = g / a;
        let t = 2.0 - l;
        let mm = squared(m);
        let s = (squared(t) + mm).sqrt();
        let r = if l == 0.0 {
            m.abs()
        } else {
            (squared(l) + mm).sqrt()
        };
        let z = 0.5 * (s + r);
        let tangent = if mm == 0.0 {
            if l == 0.0 {
                2.0 * sign(a) * sign(g)
            } else {
                g / delta.copysign(a) + m / t
            }
        } else {
            (m / (s + t) + m / (r + l)) * (1.0 + z)
        };
        let length = (squared(tangent) + 4.0).sqrt();
        let (cr, sr) = (2.0 / length, tangent / length);
        (
            u * z,
            v / z,
            Rotation::new((cr + sr * m) / z, (b / a) * sr / z),
            Rotation::new(cr, sr),
        )
    };
    let (left, right) = if swap {
        (
            Rotation::new(right.sine, right.cosine),
            Rotation::new(left.sine, left.cosine),
        )
    } else {
        (left, right)
    };
    let orientation = if w > u {
        sign(right.sine) * sign(left.cosine) * sign(g)
    } else if swap {
        sign(right.sine) * sign(left.sine) * sign(h)
    } else {
        sign(right.cosine) * sign(left.cosine) * sign(f)
    };
    (
        s.copysign(orientation),
        t.copysign(orientation * sign(f) * sign(h)),
        left,
        right,
    )
}

fn small_singular(f: f64, g: f64, h: f64) -> f64 {
    let high = f.abs().max(h.abs());
    let low = f.abs().min(h.abs());
    let g = g.abs();
    if low == 0.0 {
        return 0.0;
    }
    let plus = 1.0 + low / high;
    let minus = (high - low) / high;
    if g < high {
        let ratio = squared(g / high);
        low * (2.0 / ((squared(plus) + ratio).sqrt() + (squared(minus) + ratio).sqrt()))
    } else {
        let ratio = high / g;
        if ratio == 0.0 {
            return low * high / g;
        }
        let c =
            ((1.0 + squared(plus * ratio)).sqrt() + (1.0 + squared(minus * ratio)).sqrt()).recip();
        2.0 * ((low * c) * ratio)
    }
}

struct Bidiagonal {
    d: Point,
    e: [f64; 2],
    left_rows: Mat3,
    right_rows: Mat3,
}

impl Bidiagonal {
    fn swap(&mut self, i: usize, j: usize) {
        self.d.swap(i, j);
        self.left_rows.swap(i, j);
        self.right_rows.swap(i, j);
    }

    // Reversing and transposing keeps upper bidiagonal form. A forward sweep
    // on the reversed form applies the same rotations as a backward sweep.
    fn reverse(&mut self) {
        self.d.reverse();
        self.e.reverse();
        std::mem::swap(&mut self.left_rows, &mut self.right_rows);
        self.left_rows.reverse();
        self.right_rows.reverse();
    }

    fn rotate(&mut self, i: usize, left: Rotation, right: Rotation) {
        left.apply(&mut self.left_rows, i);
        right.apply(&mut self.right_rows, i);
    }

    fn two(&mut self, i: usize) {
        if self.e[i] != 0.0 {
            let (s, t, l, r) = two_by_two(self.d[i], self.e[i], self.d[i + 1]);
            self.d[i] = s;
            self.d[i + 1] = t;
            self.rotate(i, l, r);
        }
    }

    fn sweep(&mut self, shift: f64) {
        let mut right = Rotation::new(1.0, 0.0);
        let mut left = right;
        if shift == 0.0 {
            for i in 0..2 {
                let (r, hyp) = givens(self.d[i] * right.cosine, self.e[i]);
                if i == 1 {
                    self.e[0] = left.sine * hyp;
                }
                right = r;
                (left, self.d[i]) = givens(left.cosine * hyp, self.d[i + 1] * right.sine);
                self.rotate(i, left, right);
            }
            let h = self.d[2] * right.cosine;
            self.d[2] = h * left.cosine;
            self.e[1] = h * left.sine;
        } else {
            let mut f = (self.d[0].abs() - shift) * (sign(self.d[0]) + shift / self.d[0]);
            let mut g = self.e[0];
            for i in 0..2 {
                let (r, hyp) = givens(f, g);
                if i == 1 {
                    self.e[0] = hyp;
                }
                f = r.cosine * self.d[i] + r.sine * self.e[i];
                self.e[i] = r.cosine * self.e[i] - r.sine * self.d[i];
                g = r.sine * self.d[i + 1];
                self.d[i + 1] *= r.cosine;
                let (l, hyp) = givens(f, g);
                self.d[i] = hyp;
                f = l.cosine * self.e[i] + l.sine * self.d[i + 1];
                self.d[i + 1] = l.cosine * self.d[i + 1] - l.sine * self.e[i];
                if i == 0 {
                    g = l.sine * self.e[1];
                    self.e[1] *= l.cosine;
                }
                self.rotate(i, l, r);
            }
            self.e[1] = f;
        }
    }

    fn diagonalize(&mut self) -> bool {
        let lower = self.d[0].abs();
        let mut mu = lower;
        let mut bound = lower;
        for i in 0..2 {
            if mu == 0.0 {
                break;
            }
            mu = self.d[i + 1].abs() * (mu / (mu + self.e[i].abs()));
            bound = bound.min(mu);
        }
        let threshold = (TOL * (bound / 3.0_f64.sqrt())).max(54.0 * f64::MIN_POSITIVE);
        let backward = self.d[0].abs() < self.d[2].abs();
        for _ in 0..27 {
            if let Some(i) = self.e.iter().rposition(|e| e.abs() <= threshold) {
                if self.e[1 - i].abs() > threshold {
                    self.two(1 - i);
                }
                self.order();
                return true;
            }
            if backward {
                self.reverse();
            }
            let min = self.relative_convergence();
            if let Some(min) = min {
                let max = self
                    .d
                    .into_iter()
                    .chain(self.e)
                    .map(f64::abs)
                    .fold(0.0, f64::max);
                let shift = if 3.0 * TOL * (min / max) <= EPS.max(0.01 * TOL) {
                    0.0
                } else {
                    let s = small_singular(self.d[1], self.e[1], self.d[2]);
                    if self.d[0] != 0.0 && squared(s / self.d[0]) < EPS {
                        0.0
                    } else {
                        s
                    }
                };
                self.sweep(shift);
                if self.e[1].abs() <= threshold {
                    self.e[1] = 0.0;
                }
            }
            if backward {
                self.reverse();
            }
        }
        false
    }

    fn relative_convergence(&mut self) -> Option<f64> {
        if self.e[1].abs() <= TOL * self.d[2].abs() {
            self.e[1] = 0.0;
            return None;
        }
        let mut mu = self.d[0].abs();
        let mut bound = mu;
        for i in 0..2 {
            let edge = self.e[i].abs();
            if edge <= TOL * mu {
                self.e[i] = 0.0;
                return None;
            }
            mu = self.d[i + 1].abs() * (mu / (mu + edge));
            bound = bound.min(mu);
        }
        Some(bound)
    }

    fn order(&mut self) {
        for i in 0..3 {
            if self.d[i] < 0.0 {
                self.d[i] = -self.d[i];
                self.right_rows[i] = scale(self.right_rows[i], -1.0);
            }
        }
        // Match the three selection sorts of DBDSQR, DLASDQ and DBDSDC,
        // including their tie orders when multiple singular values are zero.
        for end in (1..=2).rev() {
            let i = (0..=end).fold(0, |min, i| if self.d[i] <= self.d[min] { i } else { min });
            self.swap(i, end);
        }
        for start in 0..2 {
            let i = (start..3).fold(
                start,
                |min, i| if self.d[i] < self.d[min] { i } else { min },
            );
            self.swap(i, start);
        }
        for start in 0..2 {
            let i = (start..3).fold(
                start,
                |max, i| if self.d[i] > self.d[max] { i } else { max },
            );
            self.swap(i, start);
        }
    }
}

pub(super) fn decompose(a: Mat3) -> (Mat3, Point, Mat3) {
    let (d, e, [first, second], right) = upper_bidiagonal(a);
    let mut b = Bidiagonal {
        d,
        e,
        left_rows: eye(),
        right_rows: eye(),
    };
    if !b.diagonalize() {
        return svd3(a);
    }
    let u = transpose(
        b.left_rows
            .map(|v| first.apply_left(second.apply_left(v, 1), 0)),
    );
    let vt = b.right_rows.map(|v| right.apply_left(v, 1));
    (u, b.d, vt)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_norm_rounds_like_the_reference() {
        assert_eq!(
            norm_pair(0.5991518378102496, -0.215596401426908).to_bits(),
            0x3fe46058df10420e
        );
        assert_eq!(norm_pair(0.0, -2.0), 2.0);
    }

    #[test]
    fn proper_rotation_matches_numpy_for_full_and_weak_support() {
        let matrices = [
            (
                [
                    [0.31, 0.05, -0.4],
                    [-0.11, 0.022, -0.2],
                    [0.032, 0.24, -1.4],
                ],
                [
                    [0.8990705222343162, -0.3361520397584978, -0.2804888629081646],
                    [
                        -0.4153271025427252,
                        -0.8575210730307946,
                        -0.3035803142523894,
                    ],
                    [-0.1384759688277305, 0.3894347384021053, -0.9105849716434518],
                ],
            ),
            (
                [
                    [0.006913, 9.982e-12, -3.689e-11],
                    [-0.006021, -8.694000000000002e-12, 3.213e-11],
                    [0.036572, 5.2808e-11, -1.9516e-10],
                ],
                [
                    [0.18335171984241644, 0.6975436581959815, -0.6926867919495769],
                    [-0.15969343491806995, 0.7164073017092013, 0.6791602056229515],
                    [
                        0.9699897698815676,
                        -0.01390765862069092,
                        0.24274765365867934,
                    ],
                ],
            ),
            (
                [
                    [0.0775, 0.0, 0.0],
                    [-0.04836, -0.0, -0.0],
                    [0.043399999999999994, 0.0, 0.0],
                ],
                [
                    [0.766294549023941, 0.4781677985909393, -0.429124947453407],
                    [-0.4781677985909393, 0.8705513507157373, 0.11617186474228702],
                    [0.429124947453407, 0.11617186474228701, 0.8957431983082039],
                ],
            ),
        ];
        for (cov, expected) in matrices {
            let actual = super::super::numeric::rotation(cov);
            for i in 0..3 {
                assert!(norm(sub(actual[i], expected[i])) < 1e-12, "{actual:?}");
            }
        }
        assert_eq!(super::super::numeric::rotation([[0.0; 3]; 3]), eye());
    }
}
