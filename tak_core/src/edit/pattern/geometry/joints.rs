use super::*;

type Six = [f64; 6];
type Matrix = [Six; 6];

// Eigenvalues of X'X are the squared singular values of the stacked joint equations.
// Its orthonormal eigenvectors define the same regularization along hinge directions.
fn symmetric_eigen(mut a: Matrix) -> (Six, Matrix) {
    let mut v: Matrix = std::array::from_fn(|i| std::array::from_fn(|j| f64::from(i == j)));
    for _ in 0..32 {
        let mut changed = false;
        for p in 0..6 {
            for q in p + 1..6 {
                let off = a[p][q];
                if off.abs() <= 1e-15 * (a[p][p].abs() + a[q][q].abs()).max(1e-25) {
                    continue;
                }
                changed = true;
                let tau = (a[q][q] - a[p][p]) / (2.0 * off);
                let t = 1.0_f64.copysign(tau) / (tau.abs() + tau.hypot(1.0));
                let c = 1.0 / t.hypot(1.0);
                let s = t * c;
                a[p][p] -= t * off;
                a[q][q] += t * off;
                a[p][q] = 0.0;
                a[q][p] = 0.0;
                for i in 0..6 {
                    if i != p && i != q {
                        let (x, y) = (a[i][p], a[i][q]);
                        a[i][p] = c * x - s * y;
                        a[p][i] = a[i][p];
                        a[i][q] = s * x + c * y;
                        a[q][i] = a[i][q];
                    }
                    let (x, y) = (v[i][p], v[i][q]);
                    v[i][p] = c * x - s * y;
                    v[i][q] = s * x + c * y;
                }
            }
        }
        if !changed {
            break;
        }
    }
    (std::array::from_fn(|i| a[i][i]), v)
}

fn solve_six(mut a: Matrix, mut rhs: Six) -> Option<Six> {
    for i in 0..6 {
        let pivot = (i..6).max_by(|&j, &k| a[j][i].abs().total_cmp(&a[k][i].abs()))?;
        if a[pivot][i].abs() < 1e-15 {
            return None;
        }
        a.swap(i, pivot);
        rhs.swap(i, pivot);
        for j in i + 1..6 {
            let factor = a[j][i] / a[i][i];
            for k in i + 1..6 {
                a[j][k] -= factor * a[i][k];
            }
            rhs[j] -= factor * rhs[i];
        }
    }
    for i in (0..6).rev() {
        rhs[i] = (rhs[i] - (i + 1..6).map(|k| a[i][k] * rhs[k]).sum::<f64>()) / a[i][i];
    }
    Some(rhs)
}

struct Equation {
    rows: [Six; 3],
    y: Point,
}

fn add_equation(matrix: &mut Matrix, rhs: &mut Six, eq: &Equation, weight: f64) {
    for (row, &y) in eq.rows.iter().zip(eq.y.iter()) {
        for i in 0..6 {
            let w = weight * row[i];
            rhs[i] += w * y;
            for j in 0..6 {
                matrix[i][j] += w * row[j];
            }
        }
    }
}

pub(super) struct Joint {
    pub left: usize,
    pub right: usize,
    pub centers: [Point; 2],
    pub error: f64,
}

fn fit(
    left: &[Pose],
    right: &[Pose],
    lcheck: &[Pose],
    rcheck: &[Pose],
) -> Option<([Point; 2], f64, f64)> {
    let common: Vec<_> = left
        .iter()
        .zip(right)
        .filter(|(l, r)| l.direct && r.direct)
        .collect();
    let check: Vec<_> = lcheck
        .iter()
        .zip(rcheck)
        .filter(|(l, r)| l.direct && r.direct)
        .collect();
    if common.len() < 24 || check.len() < 6 {
        return None;
    }
    let separation = quantile(
        common
            .iter()
            .map(|(a, b)| norm(sub(a.shift, b.shift)))
            .collect(),
        0.5,
    );
    if !(0.015..=0.72).contains(&separation) {
        return None;
    }
    let equations: Vec<_> = common
        .iter()
        .map(|(a, b)| Equation {
            rows: std::array::from_fn(|c| {
                [
                    a.rotation[0][c],
                    a.rotation[1][c],
                    a.rotation[2][c],
                    -b.rotation[0][c],
                    -b.rotation[1][c],
                    -b.rotation[2][c],
                ]
            }),
            y: sub(b.shift, a.shift),
        })
        .collect();
    let mut gram = [[0.0; 6]; 6];
    let mut xy = [0.0; 6];
    for eq in &equations {
        add_equation(&mut gram, &mut xy, eq, 1.0);
    }
    let (lambdas, v) = symmetric_eigen(gram);
    let n = common.len() as f64;
    let mut sorted = lambdas;
    sorted.sort_unstable_by(f64::total_cmp);
    if sorted[1] < 0.042_f64.powi(2) * n {
        return None;
    }
    let seed_a = center(
        &common
            .iter()
            .map(|(a, b)| rotate(scale(sub(b.shift, a.shift), 0.5), transpose(a.rotation)))
            .collect::<Vec<_>>(),
    );
    let seed_b = center(
        &common
            .iter()
            .map(|(a, b)| rotate(scale(sub(a.shift, b.shift), 0.5), transpose(b.rotation)))
            .collect::<Vec<_>>(),
    );
    let seed = [
        seed_a[0], seed_a[1], seed_a[2], seed_b[0], seed_b[1], seed_b[2],
    ];
    let penalty = lambdas.map(|l| n * (0.052_f64.powi(2) - l / n).max(0.00005));
    let reg: Matrix = std::array::from_fn(|i| {
        std::array::from_fn(|j| (0..6).map(|k| v[i][k] * penalty[k] * v[j][k]).sum())
    });
    let reg_rhs: Six = reg.map(|row| row.iter().zip(seed).map(|(a, b)| a * b).sum());
    let mut weights = vec![1.0; common.len()];
    let mut solution = seed;
    for _ in 0..3 {
        let mut matrix = reg;
        let mut rhs = reg_rhs;
        for (eq, &weight) in equations.iter().zip(&weights) {
            add_equation(&mut matrix, &mut rhs, eq, weight);
        }
        solution = solve_six(matrix, rhs)?;
        for (eq, w) in equations.iter().zip(&mut weights) {
            let predicted = eq
                .rows
                .map(|row| row.iter().zip(solution).map(|(a, b)| a * b).sum());
            *w = (0.012 / norm(sub(predicted, eq.y)).max(1e-10)).min(1.0);
        }
    }
    let [ax, ay, az, bx, by, bz] = solution;
    let (ca, cb) = ([ax, ay, az], [bx, by, bz]);
    if norm(ca).max(norm(cb)) > 0.55_f64.min(0.10 + 1.3 * separation) {
        return None;
    }
    let error = quantile(
        check
            .iter()
            .map(|(a, b)| norm(sub(a.world(ca), b.world(cb))))
            .collect(),
        0.8,
    );
    if error > 0.022_f64.min(0.007 + 0.035 * separation) {
        return None;
    }
    let relative: Vec<_> = check.iter().map(|(a, b)| a.local(b.shift)).collect();
    let median = center(&relative);
    let baseline = quantile(
        relative.iter().map(|&r| norm(sub(r, median))).collect(),
        0.8,
    );
    (error <= 0.82 * baseline + 0.0007).then_some(([ca, cb], error, separation))
}

pub(super) fn make(poses: &[Vec<Pose>], checks: &[Vec<Pose>]) -> Vec<Joint> {
    let mut candidates = Vec::new();
    for i in 0..poses.len() {
        for j in 0..i {
            if let Some((centers, error, separation)) =
                fit(&poses[i], &poses[j], &checks[i], &checks[j])
            {
                candidates.push((
                    error + 0.017 * separation,
                    Joint {
                        left: i,
                        right: j,
                        centers,
                        error,
                    },
                ));
            }
        }
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut roots: Vec<_> = (0..poses.len()).collect();
    let mut joints = Vec::new();
    for (_, joint) in candidates {
        let (a, b) = (roots[joint.left], roots[joint.right]);
        if a != b {
            for id in &mut roots {
                if *id == a {
                    *id = b;
                }
            }
            joints.push(joint);
        }
    }
    joints
}
