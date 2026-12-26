//! Point statistics, feature distances and small linear systems for same-take fits.
use super::{Mat3, Point};

pub(super) use crate::geom::vec3d::{add, cross, dot, norm, scale, sub};

pub(super) fn mean_with_count(points: impl Iterator<Item = Point>, count: usize) -> Point {
    scale(points.fold([0.0; 3], add), 1.0 / count as f64)
}

pub(super) fn mean_point(points: &[Point]) -> Point {
    mean_with_count(points.iter().copied(), points.len())
}

pub(super) fn squared_distance(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}

pub(super) fn center_residual(points: &[Point], q: f64) -> (Point, f64) {
    let median = super::geometry::center(points);
    let distances = points.iter().map(|&p| norm(sub(p, median))).collect();
    (median, super::geometry::quantile(distances, q))
}

pub(super) fn eye() -> Mat3 {
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
}

pub(super) fn transpose(a: Mat3) -> Mat3 {
    std::array::from_fn(|i| std::array::from_fn(|j| a[j][i]))
}

pub(super) fn matvec(a: Mat3, b: Point) -> Point {
    a.map(|row| dot(row, b))
}

pub(super) fn matmul(a: Mat3, b: Mat3) -> Mat3 {
    let columns = transpose(b);
    a.map(|row| columns.map(|col| dot(row, col)))
}

pub(super) fn det(a: Mat3) -> f64 {
    dot(a[0], cross(a[1], a[2]))
}

/// One-sided Jacobi SVD. Operate on A directly to preserve the small singular values
/// that decide whether a recorded donor cloud fixes all axes of rotation.
pub(super) fn svd3(a: Mat3) -> (Mat3, Point, Mat3) {
    let mut columns = transpose(a);
    let mut right = eye();
    for _ in 0..16 {
        let mut changed = false;
        for (i, j) in [(0, 1), (0, 2), (1, 2)] {
            let a = dot(columns[i], columns[i]);
            let b = dot(columns[j], columns[j]);
            let c = dot(columns[i], columns[j]);
            if c.abs() <= f64::EPSILON * (a * b).sqrt() {
                continue;
            }
            let tau = (b - a) / (2.0 * c);
            let t = tau.signum() / (tau.abs() + tau.hypot(1.0));
            let cos = (1.0 + t * t).sqrt().recip();
            let sin = t * cos;
            for matrix in [&mut columns, &mut right] {
                let (left, right) = (matrix[i], matrix[j]);
                matrix[i] = sub(scale(left, cos), scale(right, sin));
                matrix[j] = add(scale(left, sin), scale(right, cos));
            }
            changed = true;
        }
        if !changed {
            break;
        }
    }
    let lengths = columns.map(norm);
    let mut order = [0, 1, 2];
    order.sort_by(|&a, &b| lengths[b].total_cmp(&lengths[a]));
    let singular = order.map(|i| lengths[i]);
    let mut left = eye();
    for (i, &j) in order.iter().enumerate() {
        if singular[i] > singular[0] * f64::EPSILON {
            left[i] = scale(columns[j], singular[i].recip());
            continue;
        }
        // Complete an orthonormal basis in the null space.
        left[i] = eye()
            .into_iter()
            .map(|mut candidate| {
                for &axis in &left[..i] {
                    candidate = sub(candidate, scale(axis, dot(candidate, axis)));
                }
                candidate
            })
            .max_by(|&a, &b| dot(a, a).total_cmp(&dot(b, b)))
            .unwrap();
        left[i] = scale(left[i], norm(left[i]).recip());
    }
    (transpose(left), singular, order.map(|j| right[j]))
}

/// Solve an SPD system with three right-hand sides. Only the lower triangle is read.
pub(super) fn chol_factor(mut a: Vec<Vec<f64>>) -> Option<Vec<Vec<f64>>> {
    for i in 0..a.len() {
        let (head, tail) = a.split_at_mut(i + 1);
        let pivot = &mut head[i];
        let residual = pivot[i];
        if !residual.is_finite() || residual <= 0.0 {
            return None;
        }
        let diagonal = residual.sqrt();
        pivot[i] = diagonal;
        // Mirror the new column in the unused upper triangle so the trailing
        // update walks contiguous slices. Each cell receives the same products
        // in the same order as the row-by-row factorization.
        for (slot, row) in pivot[i + 1..].iter_mut().zip(tail.iter_mut()) {
            *slot = row[i] / diagonal;
            row[i] = *slot;
        }
        for (offset, row) in tail.iter_mut().enumerate() {
            let scale = row[i];
            let stop = i + 2 + offset;
            for (value, &factor) in row[i + 1..stop].iter_mut().zip(&pivot[i + 1..stop]) {
                *value -= scale * factor;
            }
        }
    }
    Some(a)
}

pub(super) fn chol_apply(a: &[Vec<f64>], mut b: Vec<Point>) -> Vec<Point> {
    for i in 0..a.len() {
        for j in 0..i {
            b[i] = sub(b[i], scale(b[j], a[i][j]));
        }
        b[i] = scale(b[i], a[i][i].recip());
    }
    for i in (0..a.len()).rev() {
        for j in i + 1..a.len() {
            b[i] = sub(b[i], scale(b[j], a[j][i]));
        }
        b[i] = scale(b[i], a[i][i].recip());
    }
    b
}

pub(super) fn chol_solve(a: Vec<Vec<f64>>, b: Vec<Point>) -> Option<Vec<Point>> {
    Some(chol_apply(&chol_factor(a)?, b))
}

pub(super) fn ridge(x: &[Vec<f64>], y: &[Point], penalty: f64) -> Option<Vec<Point>> {
    let width = x.first()?.len();
    let mut gram = vec![vec![0.0; width]; width];
    let mut rhs = vec![[0.0; 3]; width];
    for (row, &output) in x.iter().zip(y) {
        for (i, &value) in row.iter().enumerate() {
            rhs[i] = add(rhs[i], scale(output, value));
            for (j, &other) in row[..=i].iter().enumerate() {
                gram[i][j] += value * other;
            }
        }
    }
    for (i, row) in gram.iter_mut().enumerate() {
        row[i] += penalty;
    }
    chol_solve(gram, rhs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pattern_statistics_preserve_order_and_shorter_feature_width() {
        let points = [[1e16, 5.0, -0.0], [1.0, 0.0, -0.0], [-1e16, 0.0, -0.0]];
        let mean = mean_point(&points);
        assert_eq!(mean.map(f64::to_bits), [0.0, 5.0 * (1.0 / 3.0), 0.0].map(f64::to_bits));
        assert!(mean_point(&[]).iter().all(|x| x.is_nan()));
        assert_eq!(squared_distance(&[2.0, 7.0], &[5.0]), 9.0);
        assert_eq!(squared_distance(&[], &[5.0]).to_bits(), std::iter::empty::<f64>().sum::<f64>().to_bits());
        let line = [[0.0; 3], [1.0, 0.0, 0.0], [4.0, 0.0, 0.0]];
        assert_eq!(center_residual(&line, 0.5), (line[1], 1.0));
        assert_eq!(center_residual(&line, 0.75), (line[1], 2.0));
        assert_eq!(center_residual(&line, 0.8), (line[1], 2.2));
    }

    #[test]
    fn contiguous_cholesky_accumulates_each_cell_in_original_order() {
        let n = 61;
        let mut matrix = vec![vec![0.0; n]; n];
        for (i, row) in matrix.iter_mut().enumerate() {
            for (j, cell) in row[..=i].iter_mut().enumerate() {
                *cell = if j == i { 30.0 } else { ((i * 13 + j * 7) as f64).cos() };
            }
        }
        let mut original = matrix.clone();
        for i in 0..n {
            for j in 0..=i {
                let mut residual = original[i][j];
                for k in 0..j {
                    residual -= original[i][k] * original[j][k];
                }
                original[i][j] = if i == j { residual.sqrt() } else { residual / original[j][j] };
            }
        }
        let factored = chol_factor(matrix).unwrap();
        for (i, (before, after)) in original.iter().zip(&factored).enumerate() {
            for (&a, &b) in before[..=i].iter().zip(&after[..=i]) {
                assert_eq!(a.to_bits(), b.to_bits());
            }
        }
    }

    #[test]
    fn svd_reconstructs_full_and_rank_deficient_matrices() {
        for matrix in [
            [[1.0, 3.0, 2.0], [-2.0, 6.0, 5.0], [0.0, -1.0, 2.0]],
            [[1.0, 3.0, 2.0], [2.0, 6.0, 4.0], [0.0, -1.0, 2.0]],
            [[1.0, 3.0, 2.0], [2.0, 6.0, 4.0], [0.0; 3]],
            [[0.0; 3]; 3],
        ] {
            let (u, sigma, vt) = svd3(matrix);
            let scaled = std::array::from_fn(|i| scale(vt[i], sigma[i]));
            for (actual, expected) in matmul(u, scaled).into_iter().zip(matrix) {
                assert!(norm(sub(actual, expected)) < 1e-12);
            }
            assert!((det(u).abs() - 1.0).abs() < 1e-12);
            assert!((det(vt).abs() - 1.0).abs() < 1e-12);
        }
    }
}
