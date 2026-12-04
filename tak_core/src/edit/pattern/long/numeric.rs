use super::super::{math::*, Mat3, Point, MISSING};

pub(super) fn f32_point(p: Point) -> Point {
    p.map(|x| f64::from(x as f32))
}

// NumPy operates in input dtype for the triangle's query basis and guard distances.
pub(super) fn sub32(a: Point, b: Point) -> Point {
    f32_point(sub(a, b))
}

pub(super) fn norm32(a: Point) -> f32 {
    let [x, y, z] = a.map(|v| v as f32);
    (x * x + y * y + z * z).sqrt()
}

pub(super) fn cross32(a: Point, b: Point) -> Point {
    let [x, y, z] = a.map(|v| v as f32);
    let [u, v, w] = b.map(|v| v as f32);
    [y * w - z * v, z * u - x * w, x * v - y * u].map(f64::from)
}

pub(super) fn quantile(mut values: Vec<f64>, fraction: f64) -> f64 {
    values.retain(|v| !v.is_nan());
    quantile_finite_order(&mut values, fraction)
}

pub(super) fn spread(values: &mut Vec<f64>) -> f64 {
    values.retain(|v| !v.is_nan());
    let upper = quantile_finite_order(values, 0.9);
    upper - quantile_finite_order(values, 0.1)
}

// Select the same adjacent order statistics as a total sort, including
// signed zero and infinity, and keep the reference interpolation order.
fn quantile_finite_order(values: &mut [f64], fraction: f64) -> f64 {
    if values.is_empty() {
        return f64::NAN;
    }
    let index = (values.len() - 1) as f64 * fraction;
    let part = index.fract();
    let (_, lo, greater) = values.select_nth_unstable_by(index as usize, f64::total_cmp);
    let lo = *lo;
    let hi = if part == 0.0 {
        lo
    } else {
        *greater.iter().min_by(|a, b| a.total_cmp(b)).unwrap()
    };
    if part < 0.5 {
        lo + (hi - lo) * part
    } else {
        hi - (hi - lo) * (1.0 - part)
    }
}

pub(super) fn median(values: Vec<f64>) -> f64 {
    quantile(values, 0.5)
}

pub(super) fn median_point(values: &[Point]) -> Point {
    std::array::from_fn(|axis| median(values.iter().map(|p| p[axis]).collect()))
}

pub(super) fn sample(rows: &[usize], limit: usize) -> Vec<usize> {
    if rows.len() <= limit {
        return rows.to_vec();
    }
    if limit <= 1 {
        return rows.iter().copied().take(limit).collect();
    }
    let step = (rows.len() - 1) as f64 / (limit - 1) as f64;
    (0..limit)
        .map(|i| {
            if i == limit - 1 {
                rows[rows.len() - 1]
            } else {
                rows[(step * i as f64) as usize]
            }
        })
        .collect()
}

pub(super) fn basis(a: Point, b: Point, c: Point, edge_min: f64, height_min: f64) -> Mat3 {
    let x = sub(b, a);
    let length = norm(x);
    if !(length > edge_min) {
        return [MISSING; 3];
    }
    let x = x.map(|v| v / length);
    let z = cross(x, sub(c, a));
    let height = norm(z);
    // The first direction is also the frozen trial-acceptance signal.
    // Preserve it even when the full basis cannot place a point.
    let z = if height > height_min { z.map(|v| v / height) } else { MISSING };
    transpose([x, cross(z, x), z])
}

pub(in crate::edit::pattern) fn triangle32(a: Point, b: Point, c: Point) -> Mat3 {
    let x = sub32(b, a);
    let length = norm32(x);
    if !(length > 1e-6) {
        return [MISSING; 3];
    }
    let x = x.map(|v| f64::from(v as f32 / length));
    let z = cross32(x, sub32(c, a));
    let height = norm32(z);
    if !(height > 0.008) {
        return [MISSING; 3];
    }
    let z = z.map(|v| f64::from(v as f32 / height));
    transpose([x, cross32(z, x), z])
}

pub(super) fn rotation(cov: Mat3) -> Mat3 {
    rotation_with_rank(cov).0
}

pub(super) fn rotation_with_rank(cov: Mat3) -> (Mat3, bool) {
    let (mut u, singular, vt) = super::sol_svd::decompose(cov);
    let rank_deficient = singular[1] <= singular[0] * f64::EPSILON;
    let r = matmul(u, vt);
    let r = if det(r) < 0.0 {
        for row in &mut u {
            row[2] = -row[2];
        }
        matmul(u, vt)
    } else {
        r
    };
    (r, rank_deficient)
}

pub(super) fn outer(a: Point, b: Point) -> Mat3 {
    a.map(|x| scale(b, x))
}

pub(super) fn matrix_add(a: Mat3, b: Mat3) -> Mat3 {
    std::array::from_fn(|i| add(a[i], b[i]))
}

pub(super) fn matrix_scale(a: Mat3, w: f64) -> Mat3 {
    a.map(|row| scale(row, w))
}

/// Symmetric eigensystem for the 3- and 6-column joint normal matrices.
/// The result contains increasing eigenvalues and corresponding column vectors.
pub(super) fn eigen<const N: usize>(mut matrix: [[f64; N]; N]) -> ([f64; N], [[f64; N]; N]) {
    let mut vectors: [[f64; N]; N] =
        std::array::from_fn(|i| std::array::from_fn(|j| f64::from(i == j)));
    for _ in 0..40 {
        let mut changed = false;
        let tolerance = (0..N).map(|i| matrix[i][i].abs()).fold(0.0, f64::max) * f64::EPSILON;
        for i in 0..N {
            for j in i + 1..N {
                let off = matrix[i][j];
                if off.abs() <= tolerance {
                    continue;
                }
                changed = true;
                let tau = (matrix[j][j] - matrix[i][i]) / (2.0 * off);
                let t = tau.signum() / (tau.abs() + tau.hypot(1.0));
                let cos = (1.0 + t * t).sqrt().recip();
                let sin = t * cos;
                matrix[i][i] -= t * off;
                matrix[j][j] += t * off;
                matrix[i][j] = 0.0;
                matrix[j][i] = 0.0;
                for k in 0..N {
                    if k != i && k != j {
                        let x = cos * matrix[k][i] - sin * matrix[k][j];
                        let y = sin * matrix[k][i] + cos * matrix[k][j];
                        matrix[k][i] = x;
                        matrix[i][k] = x;
                        matrix[k][j] = y;
                        matrix[j][k] = y;
                    }
                    let x = cos * vectors[k][i] - sin * vectors[k][j];
                    let y = sin * vectors[k][i] + cos * vectors[k][j];
                    vectors[k][i] = x;
                    vectors[k][j] = y;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let mut order: [usize; N] = std::array::from_fn(|i| i);
    order.sort_by(|&a, &b| matrix[a][a].total_cmp(&matrix[b][b]));
    (
        order.map(|i| matrix[i][i]),
        order.map(|i| vectors.map(|v| v[i])),
    )
}

pub(super) fn solve_positive<const N: usize>(
    matrix: [[f64; N]; N],
    rhs: [f64; N],
) -> Option<[f64; N]> {
    let a = matrix.into_iter().map(|row| row.to_vec()).collect();
    let b = rhs.into_iter().map(|x| [x, 0.0, 0.0]).collect();
    Some(
        chol_solve(a, b)?
            .into_iter()
            .map(|p| p[0])
            .collect::<Vec<_>>()
            .try_into()
            .ok()?,
    )
}
