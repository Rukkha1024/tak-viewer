use super::super::math::{
    add, chol_apply, chol_factor, cross, det, dot, eye, matmul, matvec, norm, scale, sub, svd3, transpose,
};
use super::super::{finite, Mat3, Packet, Point, MISSING};
use super::super::rows::Rows;
use super::{median, median_point, CAL_ROWS, EPS, JOINT_ROWS, NOISE};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

const TAPER_SECONDS: f64 = 0.12;
const MOTION_SECONDS: f64 = 0.025;
const LOCAL_CENTRES: usize = 18;
const LOCAL_NEIGHBORS: usize = 80;

pub(super) struct Calibration<'a> {
    pub(super) p: &'a Packet,
    pub(super) visible: &'a [Rows],
    pub(super) target: usize,
    pub(super) rows: &'a Rows,
    pub(super) first: usize,
    pub(super) masks: std::slice::ChunksExact<'a, bool>,
    pub(super) fits: &'a FitCache,
}

impl Calibration<'_> {
    pub(super) fn evaluate(
        &self,
        query: &[usize],
        ids: &[usize],
        rigid: bool,
    ) -> (Vec<[[Point; 3]; 2]>, f64) {
        let p = self.p;
        let target = self.target;
        let stop = self.first + self.masks.len();
        let joint = ids.iter().fold(self.rows.clone(), |joint, &id| joint.overlap(&self.visible[id]));
        if joint.is_empty() {
            return (vec![[[MISSING; 3]; 2]; query.len()], f64::NAN);
        }
        let mut ends = joint.before(self.first, 1);
        ends.extend(joint.after(stop, 1));
        let mut cal = joint.spaced(CAL_ROWS);
        cal.extend_from_slice(&ends);
        cal.sort_unstable();
        cal.dedup();
        let read: Vec<_> = query.iter().chain(&ends).copied().collect();
        let points = |rows: &[usize]| -> Vec<Vec<Point>> {
            rows.iter()
                .map(|&row| ids.iter().map(|&j| p.at(row, j)).collect())
                .collect()
        };
        let pts = points(&cal);
        let now = points(&read);
        let y: Vec<_> = cal.iter().map(|&row| p.at(row, target)).collect();
        let offsets: Vec<_> = y.iter().zip(&pts).map(|(&y, p)| sub(y, p[0])).collect();
        let offset = median_point(&offsets);
        let mut raw = vec![[MISSING; 3]; now.len()];
        let shapes = (!rigid).then(|| (relative_shapes(&pts), relative_shapes(&now)));

        if ids.len() == 1 {
            for (out, point) in raw.iter_mut().zip(&now) {
                *out = [add(point[0], offset); 3];
            }
        } else if rigid {
            let base = &pts[pts.len() / 2];
            let local_samples: Vec<_> = pts
                .iter()
                .zip(&y)
                .map(|(sample, &y)| matvec(rotation(base, sample), sub(y, mean_point(sample))))
                .collect();
            let local = median_point(&local_samples);
            for (out, sample) in raw.iter_mut().zip(&now) {
                out[0] = add(
                    mean_point(sample),
                    matvec(transpose(rotation(base, sample)), local),
                );
            }
        } else if let Some((x, q)) = &shapes {
            let fit = self.fits.get(ids, &cal, false, x);
            let fit = fit.get().expect("donor fit initialized");
            let global = fit.global.predict(&offsets, q.iter(), q.len());
            let local = fit.local_predict(x, &offsets, q, &global);
            for (i, out) in raw.iter_mut().enumerate() {
                out[0] = add(now[i][0], global[i]);
                out[1] = add(now[i][0], local[i]);
            }
        }
        if let Some((x, q)) = shapes {
            let mut motion_samples = Vec::new();
            let mut motion_targets = Vec::new();
            let mut motion_rows = Vec::new();
            for (i, &frame) in cal.iter().enumerate() {
                if let Some(feature) = self.motion(frame, ids, &x[i]) {
                    motion_samples.push(feature);
                    motion_targets.push(offsets[i]);
                    motion_rows.push(frame);
                }
            }
            for out in &mut raw {
                out[2] = out[1];
            }
            if motion_samples.len() >= JOINT_ROWS {
                let mut motion_output = Vec::new();
                let mut motion_query = Vec::new();
                for (i, &frame) in read.iter().enumerate() {
                    if let Some(feature) = self.motion(frame, ids, &q[i]) {
                        motion_output.push(i);
                        motion_query.push(feature);
                    }
                }
                if !motion_query.is_empty() {
                    let fit = self.fits.get(ids, &motion_rows, true, &motion_samples);
                    let fit = fit.get().expect("donor fit initialized");
                    let global = fit.global.predict(&motion_targets, motion_query.iter(), motion_query.len());
                    let local = fit.local_predict(&motion_samples, &motion_targets, &motion_query, &global);
                    for (i, prediction) in motion_output.into_iter().zip(local) {
                        raw[i][2] = add(now[i][0], prediction);
                    }
                }
            }
        }

        let residuals: Vec<_> = ends
            .iter()
            .zip(&raw[query.len()..])
            .map(|(&row, prediction)| prediction.map(|x| sub(p.at(row, target), x)))
            .collect();
        let mut linear = Vec::with_capacity(query.len());
        let mut tapered = Vec::with_capacity(query.len());
        let mut result = Vec::with_capacity(query.len());
        for (i, &row) in query.iter().enumerate() {
            let mut distances = [0.0; 2];
            for (distance, &end) in distances.iter_mut().zip(&ends) {
                *distance = row.abs_diff(end) as f64;
            }
            let mut weight = [1.0, 0.0];
            if ends.len() == 2 {
                let [dl, dr] = distances;
                weight = [dr / (dl + dr), dl / (dl + dr)];
            }
            let mut taper = [0.0; 2];
            for (j, &d) in distances[..ends.len()].iter().enumerate() {
                taper[j] = weight[j] * (-d / (p.fps * TAPER_SECONDS)).exp();
            }
            let mut points = [raw[i]; 2];
            for (join, weights) in [weight, taper].into_iter().enumerate() {
                for (method, point) in points[join].iter_mut().enumerate() {
                    let change = residuals
                        .iter()
                        .zip(weights)
                        .fold([0.0; 3], |sum, (delta, weight)| {
                            add(sum, scale(delta[method], weight))
                        });
                    *point = add(*point, change);
                }
            }
            linear.push(weight);
            tapered.push(taper);
            result.push(points);
        }
        if rigid && ids.len() == 2 {
            let base: Vec<_> = result.iter().map(|v| v[0][0]).collect();
            let aligned = pair_transport(p, target, ids, &ends, query, &linear, &base);
            for (i, point) in aligned.into_iter().enumerate() {
                let strength = tapered[i].iter().sum();
                result[i][0][0] = point;
                result[i][1][0] = add(raw[i][0], scale(sub(point, raw[i][0]), strength));
            }
        }
        let mut scatter = median(offsets.iter().map(|&v| norm(sub(v, offset))).collect());
        if cal.len() == 1 {
            scatter = scatter.max(norm(offsets[0]));
        }
        (result, scatter)
    }

    fn motion(&self, frame: usize, ids: &[usize], shape: &[f64]) -> Option<Vec<f64>> {
        let p = self.p;
        let lag = ((MOTION_SECONDS * p.fps).round_ties_even() as usize).max(1);
        let before = frame.checked_sub(lag)?;
        let after = frame.checked_add(lag)?;
        if after >= p.frames {
            return None;
        }
        let mut feature = shape.to_vec();
        for neighbor in [before, after] {
            let mask = neighbor
                .checked_sub(self.first)
                .and_then(|i| self.masks.clone().nth(i));
            for &j in ids {
                let measured = p.at(neighbor, j);
                if !finite(measured) || mask.is_some_and(|row| !row[j]) {
                    return None;
                }
                feature.extend(sub(measured, p.at(frame, j)));
            }
        }
        Some(feature)
    }
}

pub(super) fn mean_point(points: &[Point]) -> Point {
    scale(
        points.iter().copied().fold([0.0; 3], add),
        1.0 / points.len() as f64,
    )
}

fn rotation(base: &[Point], points: &[Point]) -> Mat3 {
    // Row-vector rotation from the base pose to the queried donor pose.
    let b = mean_point(base);
    let p = mean_point(points);
    let mut covariance = [[0.0; 3]; 3];
    for (&x, &y) in base.iter().zip(points) {
        let x = sub(x, b);
        let y = sub(y, p);
        for i in 0..3 {
            for j in 0..3 {
                covariance[i][j] += x[i] * y[j];
            }
        }
    }
    let (mut u, s, vt) = svd3(covariance);
    if s[1] > EPS {
        if det(matmul(u, vt)) < 0.0 {
            for row in &mut u {
                row[2] = -row[2];
            }
        }
        return matmul(u, vt);
    }
    let mut dist = -1.0;
    let mut pair = (0, 0);
    for (i, &a) in base.iter().enumerate() {
        for (j, &b) in base.iter().enumerate() {
            let distance = norm(sub(b, a));
            if distance > dist {
                dist = distance;
                pair = (i, j);
            }
        }
    }
    let src = sub(base[pair.1], base[pair.0]);
    let dst = sub(points[pair.1], points[pair.0]);
    let src_len = norm(src);
    let dst_len = norm(dst);
    if src_len <= EPS || dst_len <= EPS {
        return eye();
    }
    let a = scale(src, 1.0 / src_len);
    let b = scale(dst, 1.0 / dst_len);
    let c = dot(a, b).clamp(-1.0, 1.0);
    let identity = eye();
    if 1.0 + c <= EPS {
        let axis = (0..3)
            .min_by(|&i, &j| a[i].abs().total_cmp(&a[j].abs()))
            .unwrap();
        let v = cross(a, identity[axis]);
        let v = scale(v, 1.0 / norm(v));
        return std::array::from_fn(|i| {
            std::array::from_fn(|j| 2.0 * v[i] * v[j] - identity[i][j])
        });
    }
    let [x, y, z] = cross(a, b);
    let skew = [[0.0, -z, y], [z, 0.0, -x], [-y, x, 0.0]];
    let square = matmul(skew, skew);
    std::array::from_fn(|i| {
        std::array::from_fn(|j| identity[i][j] - skew[i][j] + square[i][j] / (1.0 + c))
    })
}

fn pair_transport(
    p: &Packet,
    target: usize,
    ids: &[usize],
    ends: &[usize],
    query: &[usize],
    weights: &[[f64; 2]],
    base: &[Point],
) -> Vec<Point> {
    let Some(&left) = ends.first() else {
        return base.to_vec();
    };
    let flank = |row| [p.at(row, ids[0]), p.at(row, ids[1])];
    let left_pose = flank(left);
    let left_offset = sub(p.at(left, target), mean_point(&left_pose));
    let right = ends.get(1).map(|&row| {
        let pose = flank(row);
        (pose, sub(p.at(row, target), mean_point(&pose)))
    });
    query
        .iter()
        .zip(weights)
        .zip(base)
        .map(|((&row, weight), &fallback)| {
            let now = flank(row);
            let centre = mean_point(&now);
            let l = matvec(transpose(rotation(&left_pose, &now)), left_offset);
            let Some((right_pose, right_offset)) = right else {
                return add(centre, l);
            };
            let v = sub(now[1], now[0]);
            let axis = scale(v, 1.0 / norm(v).max(EPS));
            let r = matvec(transpose(rotation(&right_pose, &now)), right_offset);
            let (zl, zr) = (dot(l, axis), dot(r, axis));
            let (rl, rr) = (sub(l, scale(axis, zl)), sub(r, scale(axis, zr)));
            let (nl, nr) = (norm(rl), norm(rr));
            let theta = dot(axis, cross(rl, rr)).atan2(dot(rl, rr));
            if nl <= EPS
                || nr <= EPS
                || (theta.abs() - std::f64::consts::PI).abs() <= EPS
                || norm(axis) <= 0.5
            {
                return fallback;
            }
            let w = weight[1];
            let direction = scale(rl, 1.0 / nl);
            let (sin, cos) = (w * theta).sin_cos();
            let turned = add(scale(direction, cos), scale(cross(axis, direction), sin));
            add(
                add(centre, scale(axis, (1.0 - w) * zl + w * zr)),
                scale(turned, (1.0 - w) * nl + w * nr),
            )
        })
        .collect()
}

fn relative_shapes(poses: &[Vec<Point>]) -> Vec<Vec<f64>> {
    poses
        .iter()
        .map(|points| {
            points[1..]
                .iter()
                .flat_map(|&v| sub(v, points[0]))
                .collect()
        })
        .collect()
}

struct AffineDesign {
    mean: Vec<f64>,
    centered: Vec<Vec<f64>>,
    factor: Option<Vec<Vec<f64>>>,
}

impl AffineDesign {
    fn new<'a>(rows: impl Iterator<Item = &'a Vec<f64>> + Clone, width: usize, count: usize) -> Self {
        let mut mean = vec![0.0; width];
        for row in rows.clone() {
            for (sum, value) in mean.iter_mut().zip(row) {
                *sum += value;
            }
        }
        mean.iter_mut().for_each(|v| *v /= count as f64);
        let centered: Vec<Vec<_>> = rows
            .map(|row| row.iter().zip(&mean).map(|(v, m)| v - m).collect())
            .collect();
        let mut gram = vec![vec![0.0; width]; width];
        for row in &centered {
            for (i, &value) in row.iter().enumerate() {
                for (j, &other) in row[..=i].iter().enumerate() {
                    gram[i][j] += value * other;
                }
            }
        }
        for (i, row) in gram.iter_mut().enumerate() {
            row[i] += count as f64 * NOISE.powi(2);
        }
        Self { mean, centered, factor: chol_factor(gram) }
    }

    fn predict<'a>(&self, y: &[Point], query: impl Iterator<Item = &'a Vec<f64>>, count: usize) -> Vec<Point> {
        let Some(factor) = &self.factor else { return vec![MISSING; count]; };
        let mean = mean_point(y);
        let mut rhs = vec![[0.0; 3]; self.mean.len()];
        for (row, &output) in self.centered.iter().zip(y) {
            let output = sub(output, mean);
            for (sum, &value) in rhs.iter_mut().zip(row) {
                *sum = add(*sum, scale(output, value));
            }
        }
        let coef = chol_apply(factor, rhs);
        query.map(|row| {
            row.iter()
                .zip(&self.mean)
                .zip(&coef)
                .fold(mean, |sum, ((v, m), &b)| add(sum, scale(b, v - m)))
        }).collect()
    }
}

fn shape_distance(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(u, v)| (u - v).powi(2)).sum()
}

#[derive(PartialEq, Eq, Hash)]
struct FitKey {
    donors: Vec<usize>,
    rows: Vec<usize>,
    lagged: bool,
}

#[derive(Default)]
pub(super) struct FitCache(Mutex<HashMap<FitKey, Arc<OnceLock<FitDesign>>>>);

impl FitCache {
    fn get(&self, ids: &[usize], rows: &[usize], lagged: bool, x: &[Vec<f64>]) -> Arc<OnceLock<FitDesign>> {
        // One cache per action and coordinate grid. Motion rows already exclude
        // every training frame with a hidden lagged donor in this rehearsal.
        let key = FitKey { donors: ids.to_vec(), rows: rows.to_vec(), lagged };
        let entry = {
            let mut entries = self.0.lock().unwrap();
            if entries.len() < 16 || entries.contains_key(&key) {
                entries.entry(key).or_default().clone()
            } else {
                Arc::default()
            }
        };
        entry.get_or_init(|| FitDesign::new(x));
        entry
    }
}

struct LocalDesign {
    rows: Vec<usize>,
    affine: AffineDesign,
}

struct FitDesign {
    global: AffineDesign,
    centres: Vec<(usize, OnceLock<LocalDesign>)>,
}

impl FitDesign {
    fn new(x: &[Vec<f64>]) -> Self {
        let centres = local_centres(x).into_iter().map(|row| (row, OnceLock::new())).collect();
        Self { global: AffineDesign::new(x.iter(), x[0].len(), x.len()), centres }
    }

    fn local_predict(&self, x: &[Vec<f64>], y: &[Point], query: &[Vec<f64>], global: &[Point]) -> Vec<Point> {
        if self.centres.is_empty() {
            return global.to_vec();
        }
        let uses = centre_uses(x, &self.centres, query);
        let mut result = vec![[0.0; 3]; query.len()];
        for ((centre, local), outputs) in self.centres.iter().zip(uses) {
            if outputs.is_empty() {
                continue;
            }
            let local = local.get_or_init(|| local_design(x, *centre));
            let ys: Vec<_> = local.rows.iter().map(|&row| y[row]).collect();
            let qs = outputs.iter().map(|&(i, _)| &query[i]);
            let values = local.affine.predict(&ys, qs, outputs.len());
            for ((i, weight), value) in outputs.into_iter().zip(values) {
                result[i] = add(result[i], scale(value, weight));
            }
        }
        result
    }
}

fn local_centres(x: &[Vec<f64>]) -> Vec<usize> {
    if x.len() <= LOCAL_NEIGHBORS {
        return Vec::new();
    }
    // Farthest-first centres cover recorded donor shapes. Every query uses
    // the three nearest local fits, weighted in donor-shape space.
    let first = x.len() / 2;
    let mut centres = vec![first];
    let mut nearest: Vec<_> = x.iter().map(|row| shape_distance(row, &x[first])).collect();
    for _ in 1..LOCAL_CENTRES {
        let j = (0..nearest.len())
            .max_by(|&i, &j| nearest[i].total_cmp(&nearest[j]).then(j.cmp(&i)))
            .unwrap();
        if nearest[j] <= EPS.powi(2) {
            break;
        }
        centres.push(j);
        for (closest, row) in nearest.iter_mut().zip(x) {
            *closest = closest.min(shape_distance(row, &x[j]));
        }
    }
    centres
}

fn centre_uses(x: &[Vec<f64>], centres: &[(usize, OnceLock<LocalDesign>)], query: &[Vec<f64>]) -> Vec<Vec<(usize, f64)>> {
    let mut uses = vec![Vec::new(); centres.len()];
    for (i, q) in query.iter().enumerate() {
        let mut best = [(0, 0.0f64); 3];
        let mut count = 0;
        for (j, &(centre, _)) in centres.iter().enumerate() {
            let distance = shape_distance(q, &x[centre]);
            let at = best[..count].partition_point(|&(_, d)| d.total_cmp(&distance).is_le());
            if at < best.len() {
                let end = count.min(best.len() - 1);
                best.copy_within(at..end, at + 1);
                best[at] = (j, distance);
                count = (count + 1).min(best.len());
            }
        }
        let distances = &mut best[..count];
        for (_, d) in distances.iter_mut() {
            *d = (*d / x[0].len() as f64 + NOISE.powi(2)).powf(-1.5);
        }
        let sum: f64 = distances.iter().map(|(_, w)| w).sum();
        for &(j, w) in distances.iter() {
            uses[j].push((i, w / sum));
        }
    }
    uses
}

fn local_design(x: &[Vec<f64>], centre: usize) -> LocalDesign {
    let mut near: Vec<_> = x.iter().enumerate()
        .map(|(i, row)| (i, shape_distance(row, &x[centre])))
        .collect();
    let by_distance_and_row = |a: &(usize, f64), b: &(usize, f64)| {
        a.1.total_cmp(&b.1).then_with(|| a.0.cmp(&b.0))
    };
    near.select_nth_unstable_by(LOCAL_NEIGHBORS, by_distance_and_row);
    near.truncate(LOCAL_NEIGHBORS);
    near.sort_unstable_by(by_distance_and_row);
    let rows: Vec<_> = near.into_iter().map(|(i, _)| i).collect();
    let affine = AffineDesign::new(rows.iter().map(|&i| &x[i]), x[0].len(), rows.len());
    LocalDesign { rows, affine }
}
