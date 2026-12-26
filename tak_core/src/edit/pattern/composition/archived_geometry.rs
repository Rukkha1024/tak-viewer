//! Rigid and two-reference geometry from the released 0.82.1 fill.
use crate::geom::vec3d::{add, cross, dot_sum as dot, finite, sub};

fn unit(v: [f64; 3], reason: &'static str) -> Result<[f64; 3], &'static str> {
    let size = dot(v, v).sqrt();
    if !size.is_finite() || size <= 1e-12 {
        return Err(reason);
    }
    Ok(v.map(|x| x / size))
}
fn pair_center(pair: &[[f64; 3]]) -> [f64; 3] {
    add(pair[0], pair[1]).map(|value| value / 2.0)
}
fn pair_axis(pair: &[[f64; 3]]) -> Result<[f64; 3], &'static str> {
    unit(
        sub(pair[1], pair[0]),
        "coincident references: two-reference line has no direction",
    )
}
/// Column-vector, right-hand axis-angle rotation; matches candidates.py::axis_rotation.
fn axis_rotated(axis: [f64; 3], angle: f64, p: [f64; 3]) -> Result<[f64; 3], &'static str> {
    let [x, y, z] = unit(axis, "zero or nonfinite direction")?;
    let skew = [[0.0, -z, y], [z, 0.0, -x], [-y, x, 0.0]];
    let (sin, cos) = angle.sin_cos();
    let rotation: [[f64; 3]; 3] = std::array::from_fn(|i| {
        std::array::from_fn(|j| {
            let square: f64 = (0..3).map(|k| skew[i][k] * skew[k][j]).sum();
            let identity = if i == j { 1.0 } else { 0.0 };
            identity + sin * skew[i][j] + (1.0 - cos) * square
        })
    });
    Ok(rotation.map(|row| dot(row, p)))
}
fn minimal_pair_predict(
    reference: &[[f64; 3]],
    observed: &[[f64; 3]],
    target: [f64; 3],
) -> Result<[f64; 3], &'static str> {
    let (a, b) = (pair_axis(reference)?, pair_axis(observed)?);
    let normal = cross(a, b);
    let sin_angle = dot(normal, normal).sqrt();
    let cos_angle = dot(a, b).clamp(-1.0, 1.0);
    let ca = pair_center(reference);
    let offset = sub(target, ca);
    let rotated = if sin_angle <= 1e-12 {
        if cos_angle < 0.0 {
            return Err("antiparallel references: shortest arc has no unique axis");
        }
        offset
    } else {
        axis_rotated(
            normal.map(|x| x / sin_angle),
            sin_angle.atan2(cos_angle),
            offset,
        )?
    };
    let cb = pair_center(observed);
    Ok(add(cb, rotated))
}
/// Exact two-reference policy from methods/candidates.py::predict_gap(twist_blend).
/// Both endpoint offsets use direct shortest arcs, then axial position, radius and
/// the shortest signed radial angle are blended. Ambiguous geometry skips the gap.
pub(super) fn twist_predict(
    left: &[[f64; 3]],
    current: &[[f64; 3]],
    right: &[[f64; 3]],
    ltarget: [f64; 3],
    rtarget: [f64; 3],
    weight: f64,
) -> Result<[f64; 3], &'static str> {
    let lpred = minimal_pair_predict(left, current, ltarget)?;
    let rpred = minimal_pair_predict(right, current, rtarget)?;
    let center = pair_center(current);
    let axis = pair_axis(current)?;
    let loff = sub(lpred, center);
    let roff = sub(rpred, center);
    let (lz, rz) = (dot(loff, axis), dot(roff, axis));
    let lr = std::array::from_fn(|i| loff[i] - lz * axis[i]);
    let rr = std::array::from_fn(|i| roff[i] - rz * axis[i]);
    let (lsize, rsize) = (dot(lr, lr).sqrt(), dot(rr, rr).sqrt());
    if lsize.min(rsize) <= 1e-12 {
        return Err("twist angle undefined for on-axis target");
    }
    let theta = dot(axis, cross(lr, rr)).atan2(dot(lr, rr));
    if (theta.abs() - std::f64::consts::PI).abs() <= 1e-12 {
        return Err("180 degree endpoint twist has ambiguous branch");
    }
    let radial = axis_rotated(axis, weight * theta, lr.map(|x| x / lsize))?;
    let axial = (1.0 - weight) * lz + weight * rz;
    let radius = (1.0 - weight) * lsize + weight * rsize;
    Ok(std::array::from_fn(|i| {
        center[i] + axial * axis[i] + radius * radial[i]
    }))
}

/// Horn proper rigid transform; same degeneracy rule and Jacobi sweep as `trajectory.py`.
pub(super) fn rigid_predict(
    reference: &[[f64; 3]],
    observed: &[[f64; 3]],
    target: [f64; 3],
) -> Result<[f64; 3], &'static str> {
    if reference.len() != observed.len() || reference.len() < 3 {
        return Err("rigid fit needs at least three references");
    }
    let center = |p: &[[f64; 3]]| -> ([f64; 3], [[f64; 3]; 4]) {
        let mean = std::array::from_fn(|i| p.iter().map(|v| v[i]).sum::<f64>() / p.len() as f64);
        let mut points = [[0.0; 3]; 4];
        for (point, value) in points.iter_mut().zip(p) {
            *point = sub(*value, mean);
        }
        (mean, points)
    };
    let (ca, a) = center(reference);
    let (cb, b) = center(observed);
    let (a, b) = (&a[..reference.len()], &b[..observed.len()]);
    for cloud in [a, b] {
        let scale = cloud
            .iter()
            .map(|&p| dot(p, p))
            .fold(0.0_f64, f64::max);
        let mut best = 0.0_f64;
        for p in cloud.iter() {
            for q in cloud.iter() {
                let normal = cross(*p, *q);
                best = best.max(dot(normal, normal));
            }
        }
        if scale == 0.0 || best <= scale * scale * 1e-12 || !scale.is_finite() || !best.is_finite()
        {
            return Err("rigid reference geometry is collinear or degenerate");
        }
    }
    let s: [[f64; 3]; 3] = std::array::from_fn(|i| {
        std::array::from_fn(|j| a.iter().zip(b).map(|(p, q)| p[i] * q[j]).sum())
    });
    let [[xx, xy, xz], [yx, yy, yz], [zx, zy, zz]] = s;
    let mut m = [
        [xx + yy + zz, yz - zy, zx - xz, xy - yx],
        [yz - zy, xx - yy - zz, xy + yx, zx + xz],
        [zx - xz, xy + yx, -xx + yy - zz, yz + zy],
        [xy - yx, zx + xz, yz + zy, -xx - yy + zz],
    ];
    let mut eig: [[f64; 4]; 4] =
        std::array::from_fn(|i| std::array::from_fn(|j| if i == j { 1.0 } else { 0.0 }));
    for _ in 0..80 {
        let (mut p, mut q) = (0, 1);
        for i in 0..4 {
            for j in i + 1..4 {
                if m[i][j].abs() > m[p][q].abs() {
                    (p, q) = (i, j);
                }
            }
        }
        let scale = (0..4).map(|i| m[i][i].abs()).fold(1e-300_f64, f64::max);
        if m[p][q].abs() <= 1e-14 * scale {
            break;
        }
        let angle = 0.5 * (2.0 * m[p][q]).atan2(m[q][q] - m[p][p]);
        let (si, co) = angle.sin_cos();
        let (pp, qq, pq) = (m[p][p], m[q][q], m[p][q]);
        for i in 0..4 {
            if i != p && i != q {
                let (ip, iq) = (m[i][p], m[i][q]);
                m[i][p] = co * ip - si * iq;
                m[p][i] = m[i][p];
                m[i][q] = si * ip + co * iq;
                m[q][i] = m[i][q];
            }
            let (vp, vq) = (eig[i][p], eig[i][q]);
            eig[i][p] = co * vp - si * vq;
            eig[i][q] = si * vp + co * vq;
        }
        m[p][p] = co * co * pp - 2.0 * co * si * pq + si * si * qq;
        m[q][q] = si * si * pp + 2.0 * co * si * pq + co * co * qq;
        m[p][q] = 0.0;
        m[q][p] = 0.0;
    }
    let mut index = 0;
    for i in 1..4 {
        if m[i][i] > m[index][index] {
            index = i;
        }
    }
    let [w, x, y, z] = std::array::from_fn(|i| eig[i][index]);
    let rot = [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - z * w),
            2.0 * (x * z + y * w),
        ],
        [
            2.0 * (x * y + z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - x * w),
        ],
        [
            2.0 * (x * z - y * w),
            2.0 * (y * z + x * w),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ];
    let offset = sub(target, ca);
    let out = add(cb, rot.map(|row| dot(row, offset)));
    if finite(out) {
        Ok(out)
    } else {
        Err("non-finite rigid result")
    }
}
