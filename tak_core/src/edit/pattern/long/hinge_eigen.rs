//! Small symmetric eigensolver with the orientation convention of NumPy's
//! LAPACK call. Sol uses the signed end of a hinge axis as a point constraint.
//! The sign of an otherwise equivalent eigenvector changes that constraint.
//!
//! Lower-triangle Householder reduction and implicit shifted QL/QR follow
//! LAPACK DSYTD2, DSTEQR and DLAEV2. See LICENSE-LAPACK in this directory.

const N: usize = 6;
type Vector = [f64; N];
type Matrix = [Vector; N];

fn identity() -> Matrix {
    std::array::from_fn(|i| std::array::from_fn(|j| f64::from(i == j)))
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn reduce(mut a: Matrix) -> (Vector, Vector, Matrix) {
    let mut q = identity();
    let mut e = [0.0; N];
    for col in 0..N - 1 {
        let start = col + 1;
        let alpha = a[start][col];
        let tail = (start + 1..N).fold(0.0_f64, |len, i| len.hypot(a[i][col]));
        if tail == 0.0 {
            e[col] = alpha;
            continue;
        }
        let beta = -alpha.hypot(tail).copysign(alpha);
        e[col] = beta;
        let tau = (beta - alpha) / beta;
        let mut v = [0.0; N];
        v[start] = 1.0;
        for i in start + 1..N {
            v[i] = a[i][col] / (alpha - beta);
        }
        let mut w = a.map(|row| tau * dot(&row[start..], &v[start..]));
        let correction = -0.5 * tau * dot(&w[start..], &v[start..]);
        for i in start..N {
            w[i] += correction * v[i];
        }
        for i in start..N {
            for j in start..=i {
                a[i][j] -= v[i] * w[j] + w[i] * v[j];
                a[j][i] = a[i][j];
            }
        }
        for row in &mut q {
            let projection = tau * dot(&row[start..], &v[start..]);
            for i in start..N {
                row[i] -= projection * v[i];
            }
        }
    }
    (std::array::from_fn(|i| a[i][i]), e, q)
}

fn columns(q: &mut Matrix, a: usize, b: usize, cos: f64, sin: f64) {
    for row in q {
        let (x, y) = (row[a], row[b]);
        row[a] = cos * x + sin * y;
        row[b] = cos * y - sin * x;
    }
}

fn diagonal_pair(d: &mut Vector, e: &mut Vector, q: &mut Matrix, i: usize) {
    let (a, b, c) = (d[i], e[i], d[i + 1]);
    let trace = a + c;
    let difference = a - c;
    let off = b + b;
    let radius = difference.hypot(off);
    let top = 0.5 * (trace + if trace < 0.0 { -radius } else { radius });
    let (big, small) = if a.abs() > c.abs() { (a, c) } else { (c, a) };
    let bottom = if trace == 0.0 {
        -0.5 * radius
    } else {
        (big / top) * small - (b / top) * b
    };
    let slope = difference + if difference < 0.0 { -radius } else { radius };
    let (mut cos, mut sin) = if slope.abs() > off.abs() {
        let ratio = -off / slope;
        let sin = (1.0 + ratio * ratio).sqrt().recip();
        (ratio * sin, sin)
    } else if off == 0.0 {
        (1.0, 0.0)
    } else {
        let ratio = -slope / off;
        let cos = (1.0 + ratio * ratio).sqrt().recip();
        (cos, ratio * cos)
    };
    if (trace >= 0.0) == (difference >= 0.0) {
        (cos, sin) = (-sin, cos);
    }
    columns(q, i, i + 1, cos, sin);
    d[i] = top;
    d[i + 1] = bottom;
    e[i] = 0.0;
}

fn givens(f: f64, g: f64) -> (f64, f64, f64) {
    if g == 0.0 {
        return (1.0, 0.0, f);
    }
    if f == 0.0 {
        return (0.0, 1.0_f64.copysign(g), g.abs());
    }
    let r = f.hypot(g).copysign(f);
    (f / r, g / r, r)
}

fn diagonalize(d: &mut Vector, e: &mut Vector, q: &mut Matrix) -> Option<()> {
    let eps = f64::EPSILON / 2.0;
    let mut begin = 0;
    let mut iterations = 0;
    while begin < N {
        let end = (begin..N - 1)
            .find(|&i| e[i].abs() <= d[i].abs().sqrt() * d[i + 1].abs().sqrt() * eps)
            .unwrap_or(N - 1);
        e[end] = 0.0;
        let forward = d[begin].abs() <= d[end].abs();
        // Express either sweep with logical indices that start at the
        // diagonal entry nearest zero. Rotations keep the physical ordering.
        let at = |i: usize| if forward { begin + i } else { end - i };
        let edge = |i| at(i).min(at(i + 1));
        let size = end - begin + 1;
        let mut lo = 0;
        while lo < size {
            let hi = (lo..size - 1)
                .find(|&i| {
                    let threshold =
                        eps * eps * d[at(i)].abs() * d[at(i + 1)].abs() + f64::MIN_POSITIVE;
                    e[edge(i)] * e[edge(i)] <= threshold
                })
                .unwrap_or(size - 1);
            if hi < size - 1 {
                e[edge(hi)] = 0.0;
            }
            if lo == hi {
                lo += 1;
                continue;
            }
            if hi - lo == 1 {
                diagonal_pair(d, e, q, edge(lo));
                lo += 2;
                continue;
            }
            iterations += 1;
            if iterations > 30 * N {
                return None;
            }
            let start = d[at(lo)];
            let off = e[edge(lo)];
            let shift = (d[at(lo + 1)] - start) / (2.0 * off);
            let mut g = d[at(hi)] - start + off / (shift + shift.hypot(1.0).copysign(shift));
            let (mut cos, mut sin, mut correction) = (1.0, 1.0, 0.0);
            for i in (lo..hi).rev() {
                let f = sin * e[edge(i)];
                let b = cos * e[edge(i)];
                let radius;
                (cos, sin, radius) = givens(g, f);
                if i + 1 != hi {
                    e[edge(i + 1)] = radius;
                }
                let next = d[at(i + 1)] - correction;
                let r = (d[at(i)] - next) * sin + 2.0 * cos * b;
                correction = sin * r;
                d[at(i + 1)] = next + correction;
                g = cos * r - b;
                columns(q, at(i), at(i + 1), cos, -sin);
            }
            d[at(lo)] -= correction;
            e[edge(lo)] = g;
        }
        begin = end + 1;
    }
    Some(())
}

pub(super) fn lowest(a: Matrix) -> Option<(f64, f64, Vector)> {
    let (mut d, mut e, mut q) = reduce(a);
    diagonalize(&mut d, &mut e, &mut q)?;
    let mut order: [usize; N] = std::array::from_fn(|i| i);
    order.sort_by(|&a, &b| d[a].total_cmp(&d[b]));
    Some((d[order[0]], d[order[1]], q.map(|row| row[order[0]])))
}
