//! The frozen Astra name-based engine. Reconstruct from nearby observed markers
//! and virtual pivots measured from this take.
use super::super::{finite, math::*, rows::Rows, Gap, Mat3, Packet, Point, MISSING};
use super::names::{astra_neighbours, JointKind, Names};
use super::numeric::*;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, OnceLock};

type Pose = (Point, Mat3);
type Descriptor = [Point; 8];

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct BasisKey {
    donors: [usize; 3],
    query: (usize, usize),
    calibration: Vec<usize>,
}

type BasisEntry = Arc<OnceLock<Arc<[Pose]>>>;

#[derive(Default)]
pub(super) struct BasisCache {
    entries: Mutex<(usize, BTreeMap<BasisKey, BasisEntry>)>,
}

impl BasisCache {
    fn poses(
        &self, donors: [usize; 3], gap: Gap, calibration: &[usize], points: &[Vec<Point>],
    ) -> Arc<[Pose]> {
        let [a, b, c] = donors;
        let compute = || Arc::from(frames(&points[a], &points[b], &points[c]));
        let key = BasisKey { donors, query: (gap.first, gap.stop), calibration: calibration.to_vec() };
        let entry = {
            let mut cache = self.entries.lock().unwrap();
            if let Some(entry) = cache.1.get(&key) {
                Some(entry.clone())
            } else if cache.0 + points[a].len() <= 32_768 {
                let entry = Arc::new(OnceLock::new());
                cache.0 += points[a].len();
                cache.1.insert(key, entry.clone());
                Some(entry)
            } else {
                None
            }
        };
        entry.map_or_else(compute, |entry| entry.get_or_init(compute).clone())
    }
}

#[inline]
fn distance(a: Point, b: Point) -> f64 {
    let d = sub(a, b);
    dot(d, d)
}

fn nearest(
    query: &Descriptor, descriptors: &[Descriptor], good: &[(usize, Point)],
    scratch: &mut Vec<(f64, Point)>,
) -> Option<[(f64, Point); 5]> {
    // Six candidates expose ties at the fifth/sixth boundary. All distances
    // are sums of nonnegative terms, in the original left-to-right order.
    let mut best = [(f64::INFINITY, MISSING); 6];
    for &(row, y) in good {
        let cal = &descriptors[row];
        let prefix = distance(query[0], cal[0]) + distance(query[1], cal[1])
            + distance(query[2], cal[2]);
        if prefix > best[5].0 {
            continue;
        }
        let d = query[3..].iter().zip(&cal[3..])
            .fold(prefix, |total, (&a, &b)| total + distance(a, b));
        if d < best[5].0 {
            let position = best.partition_point(|(other, _)| *other <= d);
            best.copy_within(position..5, position + 1);
            best[position] = (d, y);
        }
    }
    if best[..5].iter().zip(&best[1..]).all(|(a, b)| a.0 < b.0) {
        return Some(best[..5].try_into().unwrap());
    }
    // The reference uses an unstable partition before its stable five-row
    // sort. Replay that partition on the original list when ties may matter.
    scratch.clear();
    scratch.extend(good.iter().map(|&(row, y)| {
        let d = query.iter().zip(&descriptors[row]).map(|(&a, &b)| distance(a, b)).sum();
        (d, y)
    }));
    scratch.select_nth_unstable_by(4, |a, b| a.0.total_cmp(&b.0));
    let (cutoff, offset) = scratch[4];
    if scratch[5..].iter().any(|&(distance, _)| distance == cutoff)
        && scratch.iter().any(|&(distance, other)| distance == cutoff && other != offset)
    {
        return None;
    }
    scratch[..5].sort_by(|a, b| a.0.total_cmp(&b.0));
    Some(scratch[..5].try_into().unwrap())
}

fn local(point: Point, (origin, basis): Pose) -> Point {
    matvec(transpose(basis), sub(point, origin))
}

fn world(point: Point, (origin, basis): Pose) -> Point {
    add(origin, matvec(basis, point))
}

fn frames(a: &[Point], b: &[Point], c: &[Point]) -> Vec<Pose> {
    a.iter()
        .zip(b)
        .zip(c)
        .map(|((&a, &b), &c)| (a, basis(a, b, c, 1e-8, 1e-8)))
        .collect()
}

fn functional_joint(
    target: &[Point],
    poses: &[Pose],
    kind: JointKind,
) -> Option<(Vec<Point>, Option<Vec<Point>>)> {
    let x: Vec<_> = target
        .iter()
        .zip(poses)
        .map(|(&p, &pose)| local(p, pose))
        .filter(|p| finite(*p))
        .collect();
    if x.len() < 9 {
        return None;
    }
    let mean = scale(x.iter().copied().fold([0.0; 3], add), 1.0 / x.len() as f64);
    let mut cov = [[0.0; 3]; 3];
    let mut rhs = [0.0; 3];
    for &point in &x {
        let d = sub(point, mean);
        cov = matrix_add(cov, outer(d, d));
        rhs = add(rhs, scale(d, dot(d, d) / 2.0));
    }
    let trace: f64 = (0..3).map(|i| cov[i][i]).sum();
    if trace < 1e-9 {
        return None;
    }
    let regularized = std::array::from_fn(|i| {
        std::array::from_fn(|j| cov[i][j] + if i == j { 0.015 * trace } else { 0.0 })
    });
    let center = add(mean, solve_positive(regularized, rhs)?);
    let pivot = poses.iter().map(|&pose| world(center, pose)).collect();
    let (values, axes) = eigen(cov);
    let axis =
        (kind != JointKind::Ball && values[0] < 0.15 * values[1] && values[1] > 0.005 * trace)
            .then(|| {
                let axis = axes[0];
                let main = (1..3).fold(0, |i, j| if axis[j].abs() > axis[i].abs() { j } else { i });
                let radius = median(x.iter().map(|&p| norm(sub(p, center))).collect());
                let along = add(
                    center,
                    scale(axis, if axis[main] > 0.0 { radius } else { -radius }),
                );
                poses.iter().map(|&pose| world(along, pose)).collect()
            });
    Some((pivot, axis))
}

pub(super) fn reconstruct(
    packet: &Packet,
    gap: Gap,
    names: &Names,
    recorded: &Rows,
    bases: &BasisCache,
    tied_frames: &mut usize,
    collinear_pose_rows: Option<&mut usize>,
) -> Vec<Point> {
    let mut result = vec![MISSING; gap.len()];
    if recorded.len() < 12 {
        return result;
    }
    let t = gap.track;
    let tag = names.astra(t);
    let calibration = recorded.linspace(150);
    let query: Vec<_> = (gap.first..gap.stop).collect();
    let sample_gap = sample(&query, 48);
    let coverage = |rows: &[usize], track| {
        rows.iter()
            .filter(|&&f| finite(packet.at(f, track)))
            .count() as f64
            / rows.len() as f64
    };
    let near = astra_neighbours(tag);
    let next: BTreeSet<_> = near
        .keys()
        .flat_map(|peer| astra_neighbours(peer).into_keys())
        .collect();
    let mut order: Vec<_> = names
        .tracks
        .iter()
        .copied()
        .filter(|&i| {
            let bone = names.astra(i);
            i != t
                && (bone == tag || near.contains_key(bone) || next.contains(bone))
                && coverage(&calibration, i) > 0.78
                && coverage(&sample_gap, i) > 0.65
        })
        .collect();
    if order.len() < 3 {
        return result;
    }
    let n = calibration.len();
    let target: Vec<_> = calibration.iter().map(|&f| packet.at(f, t)).collect();
    let mut points = vec![Vec::new(); packet.tracks()];
    let mut med = vec![f64::NAN; packet.tracks()];
    for &i in &order {
        points[i] = calibration
            .iter()
            .chain(&query)
            .map(|&f| packet.at(f, i))
            .collect();
        med[i] = median(
            points[i]
                .iter()
                .zip(&target)
                .map(|(&p, &y)| norm(sub(p, y)))
                .collect(),
        );
    }
    let tier = |i| {
        if names.astra(i) == tag {
            0
        } else if near.contains_key(names.astra(i)) {
            1
        } else {
            2
        }
    };
    order.sort_by(|&i, &j| {
        tier(i)
            .cmp(&tier(j))
            .then(med[i].total_cmp(&med[j]))
            .then(names.name(i).cmp(names.name(j)))
    });
    let mut anchors: Vec<_> = order
        .iter()
        .filter(|&&i| tier(i) == 0)
        .map(|&i| &points[i])
        .collect();
    let mut pivots = Vec::new();
    let mut axes = Vec::new();
    for (&peer, &kind) in &near {
        let members: Vec<_> = order
            .iter()
            .copied()
            .filter(|&i| names.astra(i) == peer)
            .collect();
        if members.is_empty() {
            continue;
        }
        let neighbours = astra_neighbours(peer);
        let second = order.iter().copied().filter(|&i| {
            let bone = names.astra(i);
            bone != tag && bone != peer && neighbours.contains_key(bone)
        });
        let triangle: Vec<_> = members.into_iter().chain(second).take(3).collect();
        if let &[a, b, c] = triangle.as_slice() {
            let poses = bases.poses([a, b, c], gap, &calibration, &points);
            if let Some((pivot, axis)) = functional_joint(&target, &poses, kind) {
                pivots.push(pivot);
                axes.extend(axis);
            }
        }
    }
    if pivots.len() >= 2 {
        let delta: Vec<_> = pivots[1]
            .iter()
            .zip(&pivots[0])
            .map(|(&b, &a)| sub(b, a))
            .collect();
        let length = median(delta[..n].iter().copied().map(norm).collect());
        if length.is_finite() {
            pivots[1] = pivots[0]
                .iter()
                .zip(delta)
                .map(|(&origin, d)| {
                    let distance = norm(d);
                    if distance > 1e-8 {
                        add(origin, scale(d, length / distance))
                    } else {
                        MISSING
                    }
                })
                .collect();
        }
    }
    anchors.extend(&pivots);
    anchors.extend(&axes);
    anchors.extend(order.iter().filter(|&&i| tier(i) != 0).map(|&i| &points[i]));
    let mut poses = None;
    'search: for j in 1..anchors.len().saturating_sub(1) {
        for k in j + 1..anchors.len() {
            let trial = frames(anchors[0], anchors[j], anchors[k]);
            let valid = |pose: &Pose| pose.1[0][0].is_finite();
            if trial[..n].iter().filter(|p| valid(p)).count() >= 9 && trial[n..].iter().any(valid) {
                poses = Some(trial);
                break 'search;
            }
        }
    }
    let Some(poses) = poses else {
        return result;
    };
    if let Some(rows) = collinear_pose_rows {
        *rows += poses.iter().filter(|(_, axes)| {
            axes[0][0].is_finite() && !finite(axes[1])
        }).count();
    }
    let descriptors: Vec<_> = poses
        .iter()
        .enumerate()
        .map(|(i, &pose)| {
            let mut descriptor = [[0.0; 3]; 8];
            for (&track, field) in order.iter().zip(&mut descriptor) {
                *field = local(points[track][i], pose);
            }
            descriptor
        })
        .collect();
    let usable = |row: usize| descriptors[row].iter().copied().all(finite);
    let good: Vec<_> = target
        .iter()
        .enumerate()
        .filter_map(|(i, &y)| {
            let y = local(y, poses[i]);
            (usable(i) && finite(y)).then_some((i, y))
        })
        .collect();
    if good.len() < 9 {
        return result;
    }
    // The calibration set is capped at 150 rows. Scan it for the exact five
    // nearest descriptors, then apply the same inverse-squared-distance fit.
    let mut distances = Vec::new();
    for (index, out) in result.iter_mut().enumerate() {
        let row = n + index;
        if !usable(row) {
            continue;
        }
        let mut mean = [0.0; 3];
        let mut mass = 0.0;
        let Some(neighbours) = nearest(&descriptors[row], &descriptors, &good, &mut distances) else {
            *tied_frames += 1;
            continue;
        };
        for (d, y) in neighbours {
            let weight = 1.0 / (d + 1e-8);
            mean = add(mean, scale(y, weight));
            mass += weight;
        }
        *out = f32_point(world(scale(mean, 1.0 / mass), poses[row]));
    }
    result
}

#[cfg(test)]
mod nearest_tests {
    use super::*;

    #[test]
    fn collinear_trial_keeps_first_axis_and_cannot_place() {
        let a = [0.0; 3];
        let b = [1.0, 0.0, 0.0];
        let basis = basis(a, b, [2.0, 0.0, 0.0], 1e-8, 1e-8);
        assert_eq!(basis[0][0], 1.0);
        assert!(!finite(local(b, (a, basis))));
    }

    #[test]
    fn tied_cutoff_with_different_offsets_is_unavailable() {
        let query = [[0.0; 3]; 8];
        let descriptors: Vec<_> = (0..32).map(|i| [[(i % 4) as f64, 0.0, 0.0]; 8]).collect();
        let good: Vec<_> = (0..32).map(|i| (i, [i as f64; 3])).collect();
        assert!(nearest(&query, &descriptors, &good, &mut Vec::new()).is_none());
        let same: Vec<_> = good.iter().map(|&(row, _)| (row, [1.0; 3])).collect();
        assert_eq!(nearest(&query, &descriptors, &same, &mut Vec::new()), Some([(0.0, [1.0; 3]); 5]));
    }
}
